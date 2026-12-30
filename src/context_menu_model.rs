//! Right-click menu definition shared by the native Win32 and egui renderers.
//!
//! This module owns only pure data and predicates. Callers snapshot any App state
//! (pin state, associated applications, clipboard availability, and view flags)
//! before calling [`build_context_menu`].

use crate::external_tool::ExternalToolId;
use crate::grid_item::{GridItem, checked_virtual_selection_message};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContextMenuParentId {
    Root,
    OpenWith,
    SearchByName,
}

impl ContextMenuParentId {
    pub const ALL: &'static [Self] = &[Self::Root, Self::OpenWith, Self::SearchByName];

    pub const fn stable_name(self) -> &'static str {
        match self {
            Self::Root => "Root",
            Self::OpenWith => "OpenWith",
            Self::SearchByName => "SearchByName",
        }
    }

    pub fn parse_stable_name(name: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|parent| parent.stable_name() == name)
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Root => "最上位の項目",
            Self::OpenWith => "「アプリケーションで開く…」内の項目",
            Self::SearchByName => "「名前で検索」内の項目",
        }
    }
}

/// 右クリックメニューで利用者が表示・順序を設定できる静的項目の永続 ID。
///
/// 表示名や実行時 payload には依存しない。外部ツール、関連付けアプリ、
/// Open With サブメニュー、Windows Shell は固定枠であり、この catalog へ含めない。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContextMenuItemId {
    CutFiles,
    CopyFiles,
    OrganizeFiles,
    CombineSelection,
    Flipbook,
    LoopAnimation,
    CombineReopen,
    LoopAnimationReopen,
    CreateAiCaptions,
    DeleteAiCaptions,
    CreateAutoTags,
    DeleteAutoTags,
    CreateTranscripts,
    DeleteTranscripts,
    ConvertImageFolderToZip,
    NewFolder,
    Paste,
    Rename,
    CopyRepresentativePath,
    CopyPath,
    CopyFileName,
    CopyPageName,
    CopyImageToClipboard,
    CopyEditedImageToClipboard,
    RefBoardPlaceImage,
    CopyEditBundle,
    PasteEditBundle,
    BulkPasteEditBundle,
    ResetPageEdits,
    OpenContainerAsPage,
    OpenContainerAsList,
    JumpToFolder,
    JumpToBookFolder,
    RotateLeft,
    RotateRight,
    ToggleDisplayMirror,
    SetCurrentVideoFrameThumbnail,
    ToggleRepresentativeThumb,
    OpenFolderInExplorer,
    OpenExternalToolSettings,
    MoveToRecycleBin,
    RemoveFromCollection,
    RemoveMissingFromCollection,
    RemoveReadingHistory,
    Deselect,
    CreateMusicVideo,
    SearchByName,
    SearchByNameEverything,
    SearchByNameMetadata,
    SearchByNameLocal,
    UseNamePart,
}

impl ContextMenuItemId {
    pub const ALL: &'static [Self] = &[
        Self::CutFiles,
        Self::CopyFiles,
        Self::OrganizeFiles,
        Self::CombineSelection,
        Self::Flipbook,
        Self::LoopAnimation,
        Self::CombineReopen,
        Self::LoopAnimationReopen,
        Self::CreateAiCaptions,
        Self::DeleteAiCaptions,
        Self::CreateAutoTags,
        Self::DeleteAutoTags,
        Self::CreateTranscripts,
        Self::DeleteTranscripts,
        Self::ConvertImageFolderToZip,
        Self::NewFolder,
        Self::Paste,
        Self::Rename,
        Self::CopyRepresentativePath,
        Self::CopyPath,
        Self::CopyFileName,
        Self::CopyPageName,
        Self::CopyImageToClipboard,
        Self::CopyEditedImageToClipboard,
        Self::RefBoardPlaceImage,
        Self::CopyEditBundle,
        Self::PasteEditBundle,
        Self::BulkPasteEditBundle,
        Self::ResetPageEdits,
        Self::OpenContainerAsPage,
        Self::OpenContainerAsList,
        Self::JumpToFolder,
        Self::JumpToBookFolder,
        Self::RotateLeft,
        Self::RotateRight,
        Self::ToggleDisplayMirror,
        Self::SetCurrentVideoFrameThumbnail,
        Self::ToggleRepresentativeThumb,
        Self::OpenFolderInExplorer,
        Self::OpenExternalToolSettings,
        Self::MoveToRecycleBin,
        Self::RemoveFromCollection,
        Self::RemoveMissingFromCollection,
        Self::RemoveReadingHistory,
        Self::Deselect,
        Self::CreateMusicVideo,
        Self::SearchByName,
        Self::SearchByNameEverything,
        Self::SearchByNameMetadata,
        Self::SearchByNameLocal,
        Self::UseNamePart,
    ];

    pub const fn stable_name(self) -> &'static str {
        match self {
            Self::CutFiles => "CutFiles",
            Self::CopyFiles => "CopyFiles",
            Self::OrganizeFiles => "OrganizeFiles",
            Self::CombineSelection => "CombineSelection",
            Self::Flipbook => "Flipbook",
            Self::LoopAnimation => "LoopAnimation",
            Self::CombineReopen => "CombineReopen",
            Self::LoopAnimationReopen => "LoopAnimationReopen",
            Self::CreateAiCaptions => "CreateAiCaptions",
            Self::DeleteAiCaptions => "DeleteAiCaptions",
            Self::CreateAutoTags => "CreateAutoTags",
            Self::DeleteAutoTags => "DeleteAutoTags",
            Self::CreateTranscripts => "CreateTranscripts",
            Self::DeleteTranscripts => "DeleteTranscripts",
            Self::ConvertImageFolderToZip => "ConvertImageFolderToZip",
            Self::NewFolder => "NewFolder",
            Self::Paste => "Paste",
            Self::Rename => "Rename",
            Self::CopyRepresentativePath => "CopyRepresentativePath",
            Self::CopyPath => "CopyPath",
            Self::CopyFileName => "CopyFileName",
            Self::CopyPageName => "CopyPageName",
            Self::CopyImageToClipboard => "CopyImageToClipboard",
            Self::CopyEditedImageToClipboard => "CopyEditedImageToClipboard",
            Self::RefBoardPlaceImage => "RefBoardPlaceImage",
            Self::CopyEditBundle => "CopyEditBundle",
            Self::PasteEditBundle => "PasteEditBundle",
            Self::BulkPasteEditBundle => "BulkPasteEditBundle",
            Self::ResetPageEdits => "ResetPageEdits",
            Self::OpenContainerAsPage => "OpenContainerAsPage",
            Self::OpenContainerAsList => "OpenContainerAsList",
            Self::JumpToFolder => "JumpToFolder",
            Self::JumpToBookFolder => "JumpToBookFolder",
            Self::RotateLeft => "RotateLeft",
            Self::RotateRight => "RotateRight",
            Self::ToggleDisplayMirror => "ToggleDisplayMirror",
            Self::SetCurrentVideoFrameThumbnail => "SetCurrentVideoFrameThumbnail",
            Self::CreateMusicVideo => "CreateMusicVideo",
            Self::ToggleRepresentativeThumb => "ToggleRepresentativeThumb",
            Self::OpenFolderInExplorer => "OpenFolderInExplorer",
            Self::OpenExternalToolSettings => "OpenExternalToolSettings",
            Self::MoveToRecycleBin => "MoveToRecycleBin",
            Self::RemoveFromCollection => "RemoveFromCollection",
            Self::RemoveMissingFromCollection => "RemoveMissingFromCollection",
            Self::RemoveReadingHistory => "RemoveReadingHistory",
            Self::Deselect => "Deselect",
            Self::SearchByName => "SearchByName",
            Self::SearchByNameEverything => "SearchByNameEverything",
            Self::SearchByNameMetadata => "SearchByNameMetadata",
            Self::SearchByNameLocal => "SearchByNameLocal",
            Self::UseNamePart => "UseNamePart",
        }
    }

    pub fn parse_stable_name(name: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|item| item.stable_name() == name)
    }

    pub const fn parent(self) -> ContextMenuParentId {
        match self {
            Self::OpenExternalToolSettings => ContextMenuParentId::OpenWith,
            Self::SearchByNameEverything | Self::SearchByNameMetadata | Self::SearchByNameLocal => {
                ContextMenuParentId::SearchByName
            }
            _ => ContextMenuParentId::Root,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::CutFiles => "切り取り",
            Self::CopyFiles => "コピー",
            Self::OrganizeFiles => "ファイル整理先…",
            Self::CombineSelection => "画像を結合...",
            Self::Flipbook => "パラパラ再生...",
            Self::LoopAnimation => "ループアニメーションを作る...",
            Self::CombineReopen => "結合をやり直す...",
            Self::LoopAnimationReopen => "この構成で元の画像を開く...",
            Self::CreateAiCaptions => "AI 説明文を作る",
            Self::DeleteAiCaptions => "AI 説明文を削除",
            Self::CreateAutoTags => "AI でタグを付ける",
            Self::DeleteAutoTags => "AI が付けたタグを消す",
            Self::CreateTranscripts => "文字起こしを作る",
            Self::DeleteTranscripts => "文字起こしを削除",
            Self::ConvertImageFolderToZip => "ZIP に変換…",
            Self::NewFolder => "新しいフォルダ…",
            Self::Paste => "貼り付け",
            Self::Rename => "名前の変更…",
            Self::CopyRepresentativePath => "代表画像のパスをコピー",
            Self::CopyPath => "パスをコピー",
            Self::CopyFileName => "ファイル名をコピー",
            Self::CopyPageName => "ページ名をコピー",
            Self::CopyImageToClipboard => "画像をクリップボードにコピー",
            Self::CopyEditedImageToClipboard => "編集を反映した画像をコピー",
            Self::RefBoardPlaceImage => "付箋にする",
            Self::CopyEditBundle => "編集内容をコピー",
            Self::PasteEditBundle => "編集内容を貼り付け",
            Self::BulkPasteEditBundle => "編集内容をまとめて貼り付け",
            Self::ResetPageEdits => "編集内容をリセット…",
            Self::OpenContainerAsPage => "ページを開く",
            Self::OpenContainerAsList => "一覧を開く",
            Self::JumpToFolder => "フォルダに移動",
            Self::JumpToBookFolder => "この本のフォルダに移動",
            Self::RotateLeft => "左に回転",
            Self::RotateRight => "右に回転",
            Self::ToggleDisplayMirror => "左右反転して表示",
            Self::SetCurrentVideoFrameThumbnail => "現在のフレームを動画サムネに設定",
            Self::CreateMusicVideo => "音楽ビデオを作成",
            Self::ToggleRepresentativeThumb => "代表サムネに固定 / 解除",
            Self::OpenFolderInExplorer => "このフォルダをエクスプローラで開く",
            Self::OpenExternalToolSettings => "外部ツールの設定…",
            Self::MoveToRecycleBin => "ゴミ箱へ移動 (タグ・評価も整理)",
            Self::RemoveFromCollection => "コレクションから外す",
            Self::RemoveMissingFromCollection => "見つからない項目をすべて外す…",
            Self::RemoveReadingHistory => "履歴から削除",
            Self::Deselect => "選択解除",
            Self::SearchByName => "名前で検索",
            Self::SearchByNameEverything => "Everything で探す",
            Self::SearchByNameMetadata => "アイテム検索で探す",
            Self::SearchByNameLocal => "この場所で絞り込む",
            Self::UseNamePart => "名前の一部を使う…",
        }
    }

    fn from_command(command: &MenuCommand) -> Option<Self> {
        Some(match command {
            MenuCommand::NewFolder => Self::NewFolder,
            MenuCommand::Paste => Self::Paste,
            MenuCommand::Rename => Self::Rename,
            MenuCommand::CutFiles => Self::CutFiles,
            MenuCommand::CopyFiles => Self::CopyFiles,
            MenuCommand::OrganizeFiles => Self::OrganizeFiles,
            MenuCommand::CombineSelection => Self::CombineSelection,
            MenuCommand::Flipbook => Self::Flipbook,
            MenuCommand::LoopAnimation => Self::LoopAnimation,
            MenuCommand::CombineReopen => Self::CombineReopen,
            MenuCommand::LoopAnimationReopen => Self::LoopAnimationReopen,
            MenuCommand::CreateAiCaptions => Self::CreateAiCaptions,
            MenuCommand::DeleteAiCaptions => Self::DeleteAiCaptions,
            MenuCommand::CreateAutoTags => Self::CreateAutoTags,
            MenuCommand::DeleteAutoTags => Self::DeleteAutoTags,
            MenuCommand::CreateTranscripts => Self::CreateTranscripts,
            MenuCommand::DeleteTranscripts => Self::DeleteTranscripts,
            MenuCommand::ConvertImageFolderToZip => Self::ConvertImageFolderToZip,
            MenuCommand::CopyPath => Self::CopyPath,
            MenuCommand::CopyFileName => Self::CopyFileName,
            MenuCommand::CopyPageName => Self::CopyPageName,
            MenuCommand::CopyRepresentativePath => Self::CopyRepresentativePath,
            MenuCommand::CopyImageToClipboard => Self::CopyImageToClipboard,
            MenuCommand::CopyEditedImageToClipboard => Self::CopyEditedImageToClipboard,
            MenuCommand::RefBoardPlaceImage => Self::RefBoardPlaceImage,
            MenuCommand::CopyEditBundle => Self::CopyEditBundle,
            MenuCommand::PasteEditBundle => Self::PasteEditBundle,
            MenuCommand::BulkPasteEditBundle => Self::BulkPasteEditBundle,
            MenuCommand::ResetPageEdits => Self::ResetPageEdits,
            MenuCommand::JumpToFolder => Self::JumpToFolder,
            MenuCommand::JumpToBookFolder => Self::JumpToBookFolder,
            MenuCommand::OpenContainerAsPage => Self::OpenContainerAsPage,
            MenuCommand::OpenContainerAsList => Self::OpenContainerAsList,
            MenuCommand::RotateLeft => Self::RotateLeft,
            MenuCommand::RotateRight => Self::RotateRight,
            MenuCommand::ToggleDisplayMirror => Self::ToggleDisplayMirror,
            MenuCommand::ToggleRepresentativeThumb => Self::ToggleRepresentativeThumb,
            MenuCommand::SetCurrentVideoFrameThumbnail => Self::SetCurrentVideoFrameThumbnail,
            MenuCommand::CreateMusicVideo => Self::CreateMusicVideo,
            MenuCommand::OpenFolderInExplorer => Self::OpenFolderInExplorer,
            MenuCommand::OpenExternalToolSettings => Self::OpenExternalToolSettings,
            MenuCommand::MoveToRecycleBin => Self::MoveToRecycleBin,
            MenuCommand::RemoveFromCollection => Self::RemoveFromCollection,
            MenuCommand::RemoveMissingFromCollection => Self::RemoveMissingFromCollection,
            MenuCommand::Deselect => Self::Deselect,
            MenuCommand::RemoveReadingHistory => Self::RemoveReadingHistory,
            MenuCommand::SearchByNameEverything => Self::SearchByNameEverything,
            MenuCommand::SearchByNameMetadata => Self::SearchByNameMetadata,
            MenuCommand::SearchByNameLocal => Self::SearchByNameLocal,
            MenuCommand::UseNamePart => Self::UseNamePart,
            MenuCommand::EditBookComposition
            | MenuCommand::SpecifyCoverCrop
            | MenuCommand::ConvertEpubToPdf
            | MenuCommand::ScriptSlot(_)
            | MenuCommand::ExternalTool(_)
            | MenuCommand::OpenWithAssociation { .. } => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextMenuOrderSettings {
    pub parent: String,
    #[serde(default)]
    pub items: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContextMenuSeparatorBefore {
    #[default]
    Inherit,
    Present,
    Absent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextMenuSeparatorSettings {
    pub item: String,
    #[serde(default)]
    pub before: ContextMenuSeparatorBefore,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextMenuLayoutSettings {
    #[serde(default)]
    pub order: Vec<ContextMenuOrderSettings>,
    #[serde(default)]
    pub hidden_items: Vec<String>,
    #[serde(default)]
    pub separators: Vec<ContextMenuSeparatorSettings>,
}

impl ContextMenuLayoutSettings {
    pub fn canonical_order(parent: ContextMenuParentId) -> Vec<ContextMenuItemId> {
        ContextMenuItemId::ALL
            .iter()
            .copied()
            .filter(|item| item.parent() == parent)
            .collect()
    }

    pub fn resolved_order(&self, parent: ContextMenuParentId) -> Vec<ContextMenuItemId> {
        let mut resolved = Self::canonical_order(parent);
        let Some(saved) = self
            .order
            .iter()
            .find(|order| ContextMenuParentId::parse_stable_name(&order.parent) == Some(parent))
        else {
            return resolved;
        };
        let mut explicit = Vec::new();
        for name in &saved.items {
            let Some(item) = ContextMenuItemId::parse_stable_name(name) else {
                continue;
            };
            if item.parent() == parent && !explicit.contains(&item) {
                explicit.push(item);
            }
        }
        if explicit.is_empty() {
            return resolved;
        }

        // 既知 ID が canonical 配列で占める slot だけを、保存済み順で置き換える。
        // これなら既存 ID の相対順を維持しつつ、将来追加された ID は既定位置に残る。
        let explicit_slots: Vec<_> = resolved
            .iter()
            .enumerate()
            .filter_map(|(index, item)| explicit.contains(item).then_some(index))
            .collect();
        for (slot, item) in explicit_slots.into_iter().zip(explicit) {
            resolved[slot] = item;
        }
        resolved
    }

    pub fn has_explicit_order(&self, parent: ContextMenuParentId) -> bool {
        self.order.iter().any(|order| {
            ContextMenuParentId::parse_stable_name(&order.parent) == Some(parent)
                && order.items.iter().any(|name| {
                    ContextMenuItemId::parse_stable_name(name)
                        .is_some_and(|item| item.parent() == parent)
                })
        })
    }

    pub fn is_visible(&self, item: ContextMenuItemId) -> bool {
        !self.hidden_items.iter().any(|name| {
            ContextMenuItemId::parse_stable_name(name).is_some_and(|hidden| hidden == item)
        })
    }

    pub fn set_order(&mut self, parent: ContextMenuParentId, items: &[ContextMenuItemId]) {
        self.order
            .retain(|entry| ContextMenuParentId::parse_stable_name(&entry.parent) != Some(parent));
        self.order.push(ContextMenuOrderSettings {
            parent: parent.stable_name().to_string(),
            items: items
                .iter()
                .copied()
                .filter(|item| item.parent() == parent)
                .map(|item| item.stable_name().to_string())
                .collect(),
        });
    }

    pub fn set_visible(&mut self, item: ContextMenuItemId, visible: bool) {
        self.hidden_items.retain(|name| {
            ContextMenuItemId::parse_stable_name(name).is_none_or(|hidden| hidden != item)
        });
        if !visible {
            self.hidden_items.push(item.stable_name().to_string());
        }
    }

    pub fn separator_before(&self, item: ContextMenuItemId) -> ContextMenuSeparatorBefore {
        self.separators
            .iter()
            .find_map(|entry| {
                (ContextMenuItemId::parse_stable_name(&entry.item) == Some(item))
                    .then_some(entry.before)
            })
            .unwrap_or_default()
    }

    pub fn set_separator_before(
        &mut self,
        item: ContextMenuItemId,
        before: ContextMenuSeparatorBefore,
    ) {
        self.separators.retain(|entry| {
            ContextMenuItemId::parse_stable_name(&entry.item).is_none_or(|saved| saved != item)
        });
        if before != ContextMenuSeparatorBefore::Inherit {
            self.separators.push(ContextMenuSeparatorSettings {
                item: item.stable_name().to_string(),
                before,
            });
        }
    }

    pub fn show_all(&mut self) {
        self.hidden_items.clear();
    }

    /// 明示した区切り線だけを既定へ戻す。表示/順序の設定は維持する。
    pub(crate) fn reset_separators(&mut self) {
        self.separators.clear();
    }
}

/// 環境設定で右クリックメニューの表示差を確認する、固定の代表場面。
///
/// 実行中の App state や OS の関連付けを読まず、[`build_context_menu`] と同じ
/// capability predicate を純粋な fixture へ適用する。場面の選択自体は保存しない。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(crate) enum ContextMenuPreviewScenario {
    #[default]
    GridImage,
    GridImageWithDynamicApps,
    GridFolderBackground,
    GridZipReadingHistory,
    GridSearchImage,
    GridPdfPage,
    GridStack,
    GridCheckedRealFiles,
    GridCollectionItem,
    GridCollectionPlaceholder,
    FullscreenImage,
    FullscreenVideo,
    GridAudio,
    FullscreenAudio,
}

impl ContextMenuPreviewScenario {
    pub(crate) const ALL: &'static [Self] = &[
        Self::GridImage,
        Self::GridImageWithDynamicApps,
        Self::GridFolderBackground,
        Self::GridZipReadingHistory,
        Self::GridSearchImage,
        Self::GridPdfPage,
        Self::GridStack,
        Self::GridCheckedRealFiles,
        Self::GridCollectionItem,
        Self::GridCollectionPlaceholder,
        Self::FullscreenImage,
        Self::FullscreenVideo,
        Self::GridAudio,
        Self::FullscreenAudio,
    ];

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::GridImage => "一覧：画像ファイル",
            Self::GridImageWithDynamicApps => {
                "一覧：画像ファイル（外部ツール1件・関連付けアプリ1件）"
            }
            Self::GridFolderBackground => "一覧：通常フォルダの余白",
            Self::GridZipReadingHistory => "一覧：ZIP本体（閲覧履歴）",
            Self::GridSearchImage => "一覧：画像ファイル（検索結果）",
            Self::GridPdfPage => "一覧：PDF内ページ",
            Self::GridStack => "一覧：スタック",
            Self::GridCheckedRealFiles => "一覧：複数の実ファイルを選択",
            Self::GridCollectionItem => "一覧：コレクションの項目",
            Self::GridCollectionPlaceholder => "一覧：コレクションの見つからない項目",
            Self::FullscreenImage => "フルスクリーン：画像",
            Self::FullscreenVideo => "フルスクリーン：動画",
            Self::GridAudio => "一覧：音声ファイル",
            Self::FullscreenAudio => "フルスクリーン：音声",
        }
    }

    pub(crate) const fn condition_note(self) -> &'static str {
        match self {
            Self::GridImageWithDynamicApps => {
                "確認用の固定条件として、登録済み外部ツール1件と関連付けアプリ1件を含めます。"
            }
            _ => "確認用の固定条件では、登録済み外部ツールと関連付けアプリを含めません。",
        }
    }

    fn input(self, layout: ContextMenuLayoutSettings) -> ContextMenuInput {
        let (kind, surface) = match self {
            Self::GridImage | Self::GridImageWithDynamicApps | Self::GridSearchImage => {
                (ContextMenuItemKind::Image, ContextMenuSurface::Grid)
            }
            Self::GridFolderBackground => (ContextMenuItemKind::Folder, ContextMenuSurface::Grid),
            Self::GridZipReadingHistory => (ContextMenuItemKind::ZipFile, ContextMenuSurface::Grid),
            Self::GridPdfPage => (ContextMenuItemKind::PdfPage, ContextMenuSurface::Grid),
            Self::GridStack => (ContextMenuItemKind::Stack, ContextMenuSurface::Grid),
            Self::GridCheckedRealFiles | Self::GridCollectionItem => {
                (ContextMenuItemKind::Image, ContextMenuSurface::Grid)
            }
            Self::GridCollectionPlaceholder => (
                ContextMenuItemKind::CollectionPlaceholder,
                ContextMenuSurface::Grid,
            ),
            Self::FullscreenImage => (ContextMenuItemKind::Image, ContextMenuSurface::Fullscreen),
            Self::FullscreenVideo => (ContextMenuItemKind::Video, ContextMenuSurface::Fullscreen),
            Self::GridAudio => (ContextMenuItemKind::Audio, ContextMenuSurface::Grid),
            Self::FullscreenAudio => (ContextMenuItemKind::Audio, ContextMenuSurface::Fullscreen),
        };
        let is_folder_context = self == Self::GridFolderBackground;
        let has_checked = self == Self::GridCheckedRealFiles;
        let collection_reference = if matches!(
            self,
            Self::GridCollectionItem | Self::GridCollectionPlaceholder
        ) {
            CollectionReferenceAvailability::Ready
        } else {
            CollectionReferenceAvailability::NotCollectionRoot
        };
        let in_search = self == Self::GridSearchImage;
        let reading_history = self == Self::GridZipReadingHistory;
        let normal_pin = matches!(
            self,
            Self::GridImage | Self::GridImageWithDynamicApps | Self::FullscreenImage
        );
        let has_dynamic_apps = self == Self::GridImageWithDynamicApps;
        ContextMenuInput {
            kind,
            surface,
            plane_view_copy: false,
            display_mirror: false,
            is_folder_context,
            has_checked,
            has_epub_target: false,
            checked_count: usize::from(has_checked) * 2,
            checked_file_operation_selection: if has_checked {
                CheckedFileOperationSelection::RealOnly
            } else {
                CheckedFileOperationSelection::Empty
            },
            can_use_folder_commands: is_folder_context,
            combine_target_count: if matches!(
                kind,
                ContextMenuItemKind::Image
                    | ContextMenuItemKind::ZipImage
                    | ContextMenuItemKind::PdfPage
                    | ContextMenuItemKind::Stack
            ) {
                if has_checked { 2 } else { 1 }
            } else {
                0
            },
            flipbook_target_count: if matches!(
                kind,
                ContextMenuItemKind::Image
                    | ContextMenuItemKind::ZipImage
                    | ContextMenuItemKind::PdfPage
                    | ContextMenuItemKind::Stack
            ) {
                if has_checked { 2 } else { 1 }
            } else {
                0
            },
            loop_anim_disabled_reason: if surface == ContextMenuSurface::Fullscreen {
                Some("一覧の準備中です".into())
            } else if is_folder_context || has_checked {
                Some("1 枚の画像を選んでください".into())
            } else if !matches!(
                kind,
                ContextMenuItemKind::Image
                    | ContextMenuItemKind::ZipImage
                    | ContextMenuItemKind::PdfPage
            ) {
                Some("1 枚の静止画を選んでください".into())
            } else {
                None
            },
            flipbook_disabled_reason: (!has_checked).then(|| "2 枚以上選んでください".into()),
            combine_disabled_reason: (!matches!(
                kind,
                ContextMenuItemKind::Image
                    | ContextMenuItemKind::ZipImage
                    | ContextMenuItemKind::PdfPage
                    | ContextMenuItemKind::Stack
            ))
            .then(|| "選択の中に結合できる画像・ページがありません".into()),
            // Preview recipe-bearing output images (including a loop-animation GIF)
            // without reading either real recipe index.
            loop_anim_reopen_visible: surface == ContextMenuSurface::Grid
                && kind == ContextMenuItemKind::Image
                && !has_checked,
            loop_anim_reopen_disabled_reason: None,
            combine_reopen_visible: surface == ContextMenuSurface::Grid
                && kind == ContextMenuItemKind::Image
                && !has_checked,
            combine_reopen_disabled_reason: None,
            caption_creation_disabled_reason: (!matches!(
                kind,
                ContextMenuItemKind::Image
                    | ContextMenuItemKind::Folder
                    | ContextMenuItemKind::ZipFile
                    | ContextMenuItemKind::PdfFile
                    | ContextMenuItemKind::ConvertibleArchive
            ))
            .then(|| CAPTION_NO_TARGET_REASON.into()),
            caption_deletion_disabled_reason: (!matches!(
                kind,
                ContextMenuItemKind::Image
                    | ContextMenuItemKind::Folder
                    | ContextMenuItemKind::ZipFile
                    | ContextMenuItemKind::PdfFile
                    | ContextMenuItemKind::ConvertibleArchive
            ))
            .then(|| CAPTION_DELETE_NO_TARGET_REASON.into()),
            auto_tag_creation_disabled_reason: (!matches!(
                kind,
                ContextMenuItemKind::Image
                    | ContextMenuItemKind::Folder
                    | ContextMenuItemKind::ZipFile
                    | ContextMenuItemKind::PdfFile
                    | ContextMenuItemKind::ConvertibleArchive
            ))
            .then(|| AUTO_TAG_NO_TARGET_REASON.into()),
            auto_tag_deletion_disabled_reason: (!matches!(
                kind,
                ContextMenuItemKind::Image
                    | ContextMenuItemKind::Folder
                    | ContextMenuItemKind::ZipFile
                    | ContextMenuItemKind::PdfFile
                    | ContextMenuItemKind::ConvertibleArchive
            ))
            .then(|| AUTO_TAG_DELETE_NO_TARGET_REASON.into()),
            transcript_creation_disabled_reason: (!matches!(
                kind,
                ContextMenuItemKind::Video | ContextMenuItemKind::Audio
            ))
            .then(|| TRANSCRIPT_NO_TARGET_REASON.into()),
            transcript_deletion_disabled_reason: (!matches!(
                kind,
                ContextMenuItemKind::Video | ContextMenuItemKind::Audio
            ))
            .then(|| TRANSCRIPT_NO_TARGET_REASON.into()),
            can_paste_edit_bundle: true,
            has_explorer_folder: true,
            collection_reference,
            collection_missing_removal: if self == Self::GridCollectionPlaceholder {
                CollectionMissingRemovalAvailability::Ready { count: 2 }
            } else {
                CollectionMissingRemovalAvailability::NotOffered
            },
            collection_jump: None,
            use_name_part: (surface == ContextMenuSurface::Grid
                && !is_folder_context
                && !has_checked
                && !reading_history
                && !matches!(
                    kind,
                    ContextMenuItemKind::PdfPage
                        | ContextMenuItemKind::Stack
                        | ContextMenuItemKind::CollectionPlaceholder
                ))
            .then_some(Ok(())),
            search_by_name: (surface == ContextMenuSurface::Grid
                && !is_folder_context
                && !has_checked
                && !reading_history
                && !matches!(
                    kind,
                    ContextMenuItemKind::PdfPage | ContextMenuItemKind::Stack
                ))
            .then_some(SearchByNameAvailability {
                everything: Ok(()),
                metadata: Ok(()),
                local: if in_search {
                    Err("検索結果ではこの場所の絞り込みを使えません")
                } else {
                    Ok(())
                },
            }),
            view: ContextMenuViewFlags {
                mixed_folder_listing: in_search || reading_history,
                search: in_search,
                reading_history,
                ..ContextMenuViewFlags::default()
            },
            pin: normal_pin.then(|| ContextMenuActionState {
                label: "📌 代表サムネに固定".to_string(),
                enabled: true,
                disabled_reason: None,
            }),
            external_tools: has_dynamic_apps
                .then(|| ExternalToolMenuEntry {
                    tool_id: ExternalToolId(1),
                    label: "登録済み外部ツール（確認用）".to_string(),
                    enabled: true,
                    disabled_reason: None,
                })
                .into_iter()
                .collect(),
            associated_apps: has_dynamic_apps
                .then(|| AssociatedAppMenuEntry {
                    display_name: "関連付けアプリ（確認用）".to_string(),
                    handler_id: "context-menu-preview".to_string(),
                    is_recommended: true,
                })
                .into_iter()
                .collect(),
            shortcuts: ContextMenuShortcutLabels::default(),
            layout,
        }
    }
}

/// 選択した代表場面における、静的項目の実表示状態。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContextMenuPreviewItemState {
    /// capability-filtered tree に存在しない。
    Unavailable,
    /// 場面には存在するが、利用者の項目表示設定で隠れている。
    Hidden,
    /// 同階層の先頭なので、最終 normalize 後に直前の線を置けない。
    First,
    /// 項目が描画され、直前の線の有無を変更できる。
    Available { separator_before: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContextMenuPreview {
    states: Vec<(ContextMenuItemId, ContextMenuPreviewItemState)>,
    available_scenarios: Vec<(ContextMenuItemId, Vec<ContextMenuPreviewScenario>)>,
}

impl ContextMenuPreview {
    pub(crate) fn state(&self, item: ContextMenuItemId) -> ContextMenuPreviewItemState {
        self.states
            .iter()
            .find_map(|(candidate, state)| (*candidate == item).then_some(*state))
            .unwrap_or(ContextMenuPreviewItemState::Unavailable)
    }

    /// 項目表示を ON にしたとき、production builder が項目を含める固定確認場面。
    pub(crate) fn available_scenarios(
        &self,
        item: ContextMenuItemId,
    ) -> &[ContextMenuPreviewScenario] {
        self.available_scenarios
            .iter()
            .find_map(|(candidate, scenarios)| (*candidate == item).then_some(scenarios.as_slice()))
            .unwrap_or(&[])
    }
}

#[derive(Debug, Clone, Copy)]
struct RenderedPreviewItem {
    first: bool,
    separator_before: bool,
}

fn collect_rendered_preview_items(
    nodes: &[MenuNode],
    parent: ContextMenuParentId,
    out: &mut Vec<(ContextMenuItemId, RenderedPreviewItem)>,
) {
    let mut saw_content = false;
    let mut separator_before = false;
    for node in nodes {
        match node {
            MenuNode::Separator => separator_before = true,
            MenuNode::Item { command, .. } => {
                if let Some(item) = ContextMenuItemId::from_command(command)
                    && item.parent() == parent
                {
                    out.push((
                        item,
                        RenderedPreviewItem {
                            first: !saw_content,
                            separator_before,
                        },
                    ));
                }
                saw_content = true;
                separator_before = false;
            }
            MenuNode::Submenu { children, .. } => {
                let child_parent = match menu_node_layout_id(node) {
                    LayoutUnitId::Configurable(item) => {
                        debug_assert_eq!(item.parent(), parent);
                        out.push((
                            item,
                            RenderedPreviewItem {
                                first: !saw_content,
                                separator_before,
                            },
                        ));
                        Some(ContextMenuParentId::SearchByName)
                    }
                    LayoutUnitId::Fixed(ContextMenuFixedSlotId::OpenWithSubmenu) => {
                        Some(ContextMenuParentId::OpenWith)
                    }
                    _ => None,
                };
                if let Some(child_parent) = child_parent {
                    collect_rendered_preview_items(children, child_parent, out);
                }
                saw_content = true;
                separator_before = false;
            }
        }
    }
}

fn rendered_preview_items(nodes: &[MenuNode]) -> Vec<(ContextMenuItemId, RenderedPreviewItem)> {
    let mut out = Vec::new();
    collect_rendered_preview_items(nodes, ContextMenuParentId::Root, &mut out);
    out
}

/// 選択場面を production menu builder へ通し、最終描画 tree の区切り線を返す。
///
/// capability 判定もここで共有し、設定 UI 側へ item-kind predicate を複製しない。
pub(crate) fn context_menu_layout_preview(
    scenario: ContextMenuPreviewScenario,
    layout: &ContextMenuLayoutSettings,
) -> ContextMenuPreview {
    let rendered = rendered_preview_items(&build_context_menu(&scenario.input(layout.clone())));
    let mut all_visible_layout = layout.clone();
    all_visible_layout.show_all();
    let scenario_capabilities: Vec<_> = ContextMenuPreviewScenario::ALL
        .iter()
        .copied()
        .map(|candidate| {
            (
                candidate,
                rendered_preview_items(&build_context_menu(
                    &candidate.input(all_visible_layout.clone()),
                )),
            )
        })
        .collect();
    let capability = scenario_capabilities
        .iter()
        .find_map(|(candidate, items)| (*candidate == scenario).then_some(items.as_slice()))
        .unwrap_or(&[]);

    let states = ContextMenuItemId::ALL
        .iter()
        .copied()
        .map(|item| {
            let state = if !capability.iter().any(|(candidate, _)| *candidate == item) {
                ContextMenuPreviewItemState::Unavailable
            } else if !layout.is_visible(item)
                || (item.parent() == ContextMenuParentId::SearchByName
                    && !layout.is_visible(ContextMenuItemId::SearchByName))
                || (item == ContextMenuItemId::SearchByName
                    && !ContextMenuLayoutSettings::canonical_order(
                        ContextMenuParentId::SearchByName,
                    )
                    .iter()
                    .any(|child| layout.is_visible(*child)))
            {
                ContextMenuPreviewItemState::Hidden
            } else if let Some((_, rendered)) =
                rendered.iter().find(|(candidate, _)| *candidate == item)
            {
                if rendered.first {
                    ContextMenuPreviewItemState::First
                } else {
                    ContextMenuPreviewItemState::Available {
                        separator_before: rendered.separator_before,
                    }
                }
            } else {
                debug_assert!(false, "visible capability item missing from resolved menu");
                ContextMenuPreviewItemState::Unavailable
            };
            (item, state)
        })
        .collect();
    let available_scenarios = ContextMenuItemId::ALL
        .iter()
        .copied()
        .map(|item| {
            let scenarios = scenario_capabilities
                .iter()
                .filter_map(|(scenario, items)| {
                    items
                        .iter()
                        .any(|(candidate, _)| *candidate == item)
                        .then_some(*scenario)
                })
                .collect();
            (item, scenarios)
        })
        .collect();
    ContextMenuPreview {
        states,
        available_scenarios,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuNode {
    Item {
        command: MenuCommand,
        label: String,
        enabled: bool,
        disabled_reason: Option<String>,
    },
    Submenu {
        label: String,
        children: Vec<MenuNode>,
    },
    Separator,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuCommand {
    /// Session display operation; its visibility and order use the shared menu layout.
    ToggleDisplayMirror,
    /// A named operation-script slot. Its label is supplied by the loaded script.
    ScriptSlot(u8),
    /// Context-menu-only representative operation; deliberately has no key binding.
    SpecifyCoverCrop,
    /// Dynamic current-book operation; it has no application key binding.
    EditBookComposition,
    ConvertEpubToPdf,
    NewFolder,
    Paste,
    Rename,
    CutFiles,
    CopyFiles,
    OrganizeFiles,
    CombineSelection,
    Flipbook,
    LoopAnimation,
    CombineReopen,
    LoopAnimationReopen,
    CreateAiCaptions,
    DeleteAiCaptions,
    CreateAutoTags,
    DeleteAutoTags,
    CreateTranscripts,
    DeleteTranscripts,
    ConvertImageFolderToZip,
    CopyPath,
    CopyFileName,
    CopyPageName,
    CopyRepresentativePath,
    CopyImageToClipboard,
    CopyEditedImageToClipboard,
    RefBoardPlaceImage,
    CopyEditBundle,
    PasteEditBundle,
    BulkPasteEditBundle,
    ResetPageEdits,
    JumpToFolder,
    JumpToBookFolder,
    OpenContainerAsPage,
    OpenContainerAsList,
    RotateLeft,
    RotateRight,
    ToggleRepresentativeThumb,
    SetCurrentVideoFrameThumbnail,
    /// Context-menu-only operation for a single real audio file; no key binding.
    CreateMusicVideo,
    OpenFolderInExplorer,
    ExternalTool(ExternalToolId),
    OpenWithAssociation {
        display_name: String,
        handler_id: String,
    },
    OpenExternalToolSettings,
    MoveToRecycleBin,
    RemoveFromCollection,
    RemoveMissingFromCollection,
    Deselect,
    RemoveReadingHistory,
    SearchByNameEverything,
    SearchByNameMetadata,
    SearchByNameLocal,
    UseNamePart,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextMenuSurface {
    Grid,
    Fullscreen,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CheckedFileOperationSelection {
    #[default]
    Empty,
    RealOnly,
    VirtualOnly,
    Mixed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextMenuItemKind {
    Folder,
    Image,
    Video,
    Audio,
    ZipFile,
    PdfFile,
    ConvertibleArchive,
    ZipImage,
    PdfPage,
    Stack,
    ZipDir,
    SearchContainer,
    CollectionPlaceholder,
}

impl ContextMenuItemKind {
    pub fn from_grid_item(item: &GridItem) -> Self {
        match item {
            GridItem::Folder(_) => Self::Folder,
            GridItem::Image(_) => Self::Image,
            GridItem::Video(_) => Self::Video,
            GridItem::Audio(_) => Self::Audio,
            GridItem::ZipFile(_) => Self::ZipFile,
            GridItem::PdfFile(_) => Self::PdfFile,
            GridItem::ConvertibleArchive { .. } => Self::ConvertibleArchive,
            GridItem::ZipImage { .. } => Self::ZipImage,
            GridItem::PdfPage { .. } => Self::PdfPage,
            GridItem::Stack { .. } => Self::Stack,
            GridItem::ZipDir { .. } => Self::ZipDir,
            GridItem::SearchContainer { .. } => Self::SearchContainer,
            GridItem::CollectionPlaceholder { .. } => Self::CollectionPlaceholder,
        }
    }

    fn is_real_item(self) -> bool {
        matches!(
            self,
            Self::Folder
                | Self::Image
                | Self::Video
                | Self::Audio
                | Self::ZipFile
                | Self::PdfFile
                | Self::ConvertibleArchive
        )
    }

    fn has_file_name(self) -> bool {
        self.is_real_item() || matches!(self, Self::ZipImage | Self::CollectionPlaceholder)
    }

    fn supports_page_edits(self) -> bool {
        matches!(self, Self::Image | Self::ZipImage | Self::PdfPage)
    }

    fn supports_container_open(self) -> bool {
        matches!(
            self,
            Self::ZipFile | Self::PdfFile | Self::ConvertibleArchive
        )
    }

    fn supports_open_with(self) -> bool {
        matches!(
            self,
            Self::Image
                | Self::Video
                | Self::Audio
                | Self::ZipFile
                | Self::PdfFile
                | Self::ConvertibleArchive
                | Self::ZipImage
                | Self::PdfPage
                | Self::Stack
        )
    }

    fn supports_delete(self) -> bool {
        self.is_real_item()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ContextMenuViewFlags {
    /// A directly opened compiled book, never an extracted search surface.
    pub compiled_book: bool,
    pub mixed_folder_listing: bool,
    pub search: bool,
    pub tag: bool,
    pub rating: bool,
    pub reading_history: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextMenuActionState {
    pub label: String,
    pub enabled: bool,
    pub disabled_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalToolMenuEntry {
    pub tool_id: ExternalToolId,
    pub label: String,
    pub enabled: bool,
    pub disabled_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssociatedAppMenuEntry {
    pub display_name: String,
    pub handler_id: String,
    /// Windows が「おすすめ」に分類しているか。区切り線を入れる位置を決めるだけで、
    /// 候補を絞る条件には使わない。
    pub is_recommended: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextMenuInput {
    pub kind: ContextMenuItemKind,
    pub surface: ContextMenuSurface,
    /// Fullscreen copy uses the validated PlaneView frame instead of a source file.
    pub plane_view_copy: bool,
    /// Requested display state, including modes that temporarily suppress mirroring.
    pub display_mirror: bool,
    pub is_folder_context: bool,
    pub has_checked: bool,
    pub has_epub_target: bool,
    pub checked_count: usize,
    pub checked_file_operation_selection: CheckedFileOperationSelection,
    pub can_use_folder_commands: bool,
    /// Count-only eligibility after stack expansion, capped at 101 (>100).
    pub combine_target_count: usize,
    /// Computed from the same effective selection/direct-folder targets as admission.
    pub combine_disabled_reason: Option<String>,
    /// Static-image frames after stack expansion, capped at 1001 (>1000).
    pub flipbook_target_count: usize,
    pub flipbook_disabled_reason: Option<String>,
    pub loop_anim_disabled_reason: Option<String>,
    /// Single MP4/GIF output with a recipe (or index not loaded yet).
    pub loop_anim_reopen_visible: bool,
    pub loop_anim_reopen_disabled_reason: Option<String>,
    /// Single output image with a recipe in the index (or index not loaded yet).
    pub combine_reopen_visible: bool,
    pub combine_reopen_disabled_reason: Option<String>,
    pub caption_creation_disabled_reason: Option<String>,
    pub caption_deletion_disabled_reason: Option<String>,
    pub auto_tag_creation_disabled_reason: Option<String>,
    pub auto_tag_deletion_disabled_reason: Option<String>,
    pub transcript_creation_disabled_reason: Option<String>,
    pub transcript_deletion_disabled_reason: Option<String>,
    pub can_paste_edit_bundle: bool,
    pub has_explorer_folder: bool,
    /// Collection root の参照解除権限。元ファイル操作は独立した対象を持つ。
    pub collection_reference: CollectionReferenceAvailability,
    /// Prepared snapshot の全登録を対象にした、見つからない参照の一括解除。
    pub collection_missing_removal: CollectionMissingRemovalAvailability,
    /// Collection root の元の場所への移動。参照解除とは別の可否を持つ。
    pub collection_jump: Option<ContextMenuActionState>,
    /// Shared App entry predicate admits the item; each destination keeps its own reason.
    pub search_by_name: Option<SearchByNameAvailability>,
    /// Same item entry predicate as name search; empty names retain their reason.
    pub use_name_part: Option<Result<(), &'static str>>,
    pub view: ContextMenuViewFlags,
    pub pin: Option<ContextMenuActionState>,
    pub external_tools: Vec<ExternalToolMenuEntry>,
    pub associated_apps: Vec<AssociatedAppMenuEntry>,
    pub shortcuts: ContextMenuShortcutLabels,
    pub layout: ContextMenuLayoutSettings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchByNameAvailability {
    pub everything: Result<(), &'static str>,
    pub metadata: Result<(), &'static str>,
    pub local: Result<(), &'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CollectionReferenceAvailability {
    NotCollectionRoot,
    Ready,
    Unavailable(String),
}

impl CollectionReferenceAvailability {
    fn is_collection_root(&self) -> bool {
        !matches!(self, Self::NotCollectionRoot)
    }

    fn remove_node(&self, label: impl Into<String>) -> Option<MenuNode> {
        let label = label.into();
        match self {
            Self::NotCollectionRoot => None,
            Self::Ready => Some(item(MenuCommand::RemoveFromCollection, label)),
            Self::Unavailable(reason) => Some(MenuNode::Item {
                command: MenuCommand::RemoveFromCollection,
                label,
                enabled: false,
                disabled_reason: Some(reason.clone()),
            }),
        }
    }
}

/// App が確定した受付結果の、描画に必要な情報だけを保持する。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CollectionMissingRemovalAvailability {
    NotOffered,
    Ready {
        count: usize,
    },
    Unavailable {
        count: Option<usize>,
        reason: &'static str,
    },
}

impl CollectionMissingRemovalAvailability {
    fn remove_node(self) -> Option<MenuNode> {
        let (count, enabled, disabled_reason) = match self {
            Self::NotOffered => return None,
            Self::Ready { count } => (Some(count), true, None),
            Self::Unavailable { count, reason } => (count, false, Some(reason.to_owned())),
        };
        let label = match count {
            Some(count) => format!("見つからない項目をすべて外す… ({count}件)"),
            None => "見つからない項目をすべて外す…".to_owned(),
        };
        Some(MenuNode::Item {
            command: MenuCommand::RemoveMissingFromCollection,
            label,
            enabled,
            disabled_reason,
        })
    }
}

/// メニューに併記するキーの表示。**実際の割り当てから作った文字列**を呼び出し側が入れる。
///
/// 既定キーをこのモジュール内へ書き直すと、操作カスタマイズで割り当てを変えたり解除したり
/// しても以前のキーが出続ける。native / egui の両描画がこの 1 つのモデルを見るので、
/// 書き直した瞬間に両方へ同じずれが固定される (v3.5.0 レビュー F16)。
///
/// `None` は「そのキーは割り当てられていない」= 併記しない。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContextMenuShortcutLabels {
    pub cut: Option<String>,
    pub copy: Option<String>,
    pub organize: Option<String>,
    pub combine: Option<String>,
    pub flipbook: Option<String>,
    pub combine_reopen: Option<String>,
    pub rotate_left: Option<String>,
    pub rotate_right: Option<String>,
    pub display_mirror: Option<String>,
    pub deselect: Option<String>,
}

/// `label` に、割り当てがあるときだけ ` (キー)` を足す。
pub(crate) fn with_key(label: &str, key: Option<&String>) -> String {
    match key {
        Some(key) => format!("{label} ({key})"),
        None => label.to_string(),
    }
}

fn item(command: MenuCommand, label: impl Into<String>) -> MenuNode {
    MenuNode::Item {
        command,
        label: label.into(),
        enabled: true,
        disabled_reason: None,
    }
}

fn state_item(command: MenuCommand, state: ContextMenuActionState) -> MenuNode {
    MenuNode::Item {
        command,
        label: state.label,
        enabled: state.enabled,
        disabled_reason: state.disabled_reason,
    }
}

fn push_group(nodes: &mut Vec<MenuNode>, group: impl IntoIterator<Item = MenuNode>) {
    let mut group: Vec<_> = group.into_iter().collect();
    if group.is_empty() {
        return;
    }
    if !nodes.is_empty() {
        nodes.push(MenuNode::Separator);
    }
    nodes.append(&mut group);
}

/// Dynamic script entries are shared by the native and egui menu renderers.
/// Keep them outside the saved static-item layout, like the script's slot names.
pub(crate) fn append_script_slot_menu(
    nodes: &mut Vec<MenuNode>,
    slots: impl IntoIterator<Item = (u8, String)>,
) {
    let children: Vec<_> = slots
        .into_iter()
        .filter(|(_, label)| !label.trim().is_empty())
        .map(|(slot, label)| {
            item(
                MenuCommand::ScriptSlot(slot),
                format!("スクリプト操作 {slot}: {label}"),
            )
        })
        .collect();
    if !children.is_empty() {
        push_group(
            nodes,
            [MenuNode::Submenu {
                label: "スクリプト".to_owned(),
                children,
            }],
        );
    }
}

pub(crate) const CAPTION_NO_TARGET_REASON: &str = "AI 説明文を作れる画像ファイルや本がありません。書庫内の画像・フォルダ、本のページ、動画・音声などは対象外です";

pub(crate) const CAPTION_DELETE_NO_TARGET_REASON: &str = "AI 説明文を削除できる画像ファイルや本がありません。書庫内の画像・フォルダ、本のページ、動画・音声などは対象外です";

pub(crate) const AUTO_TAG_NO_TARGET_REASON: &str = "AI でタグを付けられる画像ファイルや本がありません。書庫内の画像・フォルダ、本のページ、動画・音声などは対象外です";
pub(crate) const AUTO_TAG_DELETE_NO_TARGET_REASON: &str = "AI が付けたタグを消せる画像ファイルや本がありません。書庫内の画像・フォルダ、本のページ、動画・音声などは対象外です";

fn auto_tag_node(input: &ContextMenuInput, delete: bool) -> MenuNode {
    let reason = if delete {
        &input.auto_tag_deletion_disabled_reason
    } else {
        &input.auto_tag_creation_disabled_reason
    };
    MenuNode::Item {
        command: if delete {
            MenuCommand::DeleteAutoTags
        } else {
            MenuCommand::CreateAutoTags
        },
        label: if delete {
            "AI が付けたタグを消す"
        } else {
            "AI でタグを付ける"
        }
        .into(),
        enabled: reason.is_none(),
        disabled_reason: reason.clone(),
    }
}

fn caption_deletion_node(input: &ContextMenuInput) -> MenuNode {
    MenuNode::Item {
        command: MenuCommand::DeleteAiCaptions,
        label: "AI 説明文を削除".into(),
        enabled: input.caption_deletion_disabled_reason.is_none(),
        disabled_reason: input.caption_deletion_disabled_reason.clone(),
    }
}

pub(crate) const TRANSCRIPT_NO_TARGET_REASON: &str =
    "文字起こしの対象となる動画・音声ファイルがありません。書庫内の項目は対象外です";

fn transcript_node(input: &ContextMenuInput, delete: bool) -> MenuNode {
    let reason = if delete {
        &input.transcript_deletion_disabled_reason
    } else {
        &input.transcript_creation_disabled_reason
    };
    MenuNode::Item {
        command: if delete {
            MenuCommand::DeleteTranscripts
        } else {
            MenuCommand::CreateTranscripts
        },
        label: if delete {
            "文字起こしを削除"
        } else {
            "文字起こしを作る"
        }
        .into(),
        enabled: reason.is_none(),
        disabled_reason: reason.clone(),
    }
}

fn caption_creation_node(input: &ContextMenuInput, label: &str) -> MenuNode {
    MenuNode::Item {
        command: MenuCommand::CreateAiCaptions,
        label: label.into(),
        enabled: input.caption_creation_disabled_reason.is_none(),
        disabled_reason: input.caption_creation_disabled_reason.clone(),
    }
}

fn external_tool_nodes(entries: &[ExternalToolMenuEntry]) -> Vec<MenuNode> {
    entries
        .iter()
        .map(|entry| MenuNode::Item {
            command: MenuCommand::ExternalTool(entry.tool_id),
            label: entry.label.clone(),
            enabled: entry.enabled,
            disabled_reason: entry.disabled_reason.clone(),
        })
        .collect()
}

fn open_with_submenu(input: &ContextMenuInput) -> Option<MenuNode> {
    if !input.kind.supports_open_with() {
        return None;
    }
    // Windows の「プログラムから開く」と同じく、おすすめとその他を区切って見せる。
    // 一覧は絞らない (絞ると OS に出るアプリが mIV に出ないことになる) が、
    // 区切りが無いと利用者にはどこまでがおすすめか分からない (2026-09-01 指摘)。
    let mut children = Vec::new();
    let mut previous_recommended: Option<bool> = None;
    for app in &input.associated_apps {
        if previous_recommended == Some(true) && !app.is_recommended {
            children.push(MenuNode::Separator);
        }
        previous_recommended = Some(app.is_recommended);
        children.push(item(
            MenuCommand::OpenWithAssociation {
                display_name: app.display_name.clone(),
                handler_id: app.handler_id.clone(),
            },
            app.display_name.clone(),
        ));
    }
    push_group(
        &mut children,
        [item(
            MenuCommand::OpenExternalToolSettings,
            "外部ツールの設定…",
        )],
    );
    Some(MenuNode::Submenu {
        label: "アプリケーションで開く…".to_string(),
        children,
    })
}

fn search_by_name_submenu(input: &ContextMenuInput) -> Option<MenuNode> {
    if input.surface != ContextMenuSurface::Grid || input.is_folder_context {
        return None;
    }
    let availability = input.search_by_name?;
    let children = [
        (MenuCommand::SearchByNameEverything, availability.everything),
        (MenuCommand::SearchByNameMetadata, availability.metadata),
        (MenuCommand::SearchByNameLocal, availability.local),
    ]
    .into_iter()
    .map(|(command, available)| MenuNode::Item {
        label: ContextMenuItemId::from_command(&command)
            .expect("search destination has a static ID")
            .label()
            .into(),
        command,
        enabled: available.is_ok(),
        disabled_reason: available.err().map(str::to_owned),
    })
    .collect();
    Some(MenuNode::Submenu {
        label: ContextMenuItemId::SearchByName.label().into(),
        children,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ContextMenuFixedSlotId {
    ExternalTools,
    OpenWithSubmenu,
    ConvertSubmenu,
    OpenWithAssociations,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LayoutUnitId {
    Configurable(ContextMenuItemId),
    Fixed(ContextMenuFixedSlotId),
}

#[derive(Debug)]
struct LayoutUnit {
    id: LayoutUnitId,
    section: usize,
    last_section: usize,
    nodes: Vec<MenuNode>,
}

fn menu_node_layout_id(node: &MenuNode) -> LayoutUnitId {
    match node {
        MenuNode::Item {
            command: MenuCommand::ExternalTool(_),
            ..
        } => LayoutUnitId::Fixed(ContextMenuFixedSlotId::ExternalTools),
        MenuNode::Item {
            command: MenuCommand::OpenWithAssociation { .. },
            ..
        } => LayoutUnitId::Fixed(ContextMenuFixedSlotId::OpenWithAssociations),
        MenuNode::Item { command, .. } => LayoutUnitId::Configurable(
            ContextMenuItemId::from_command(command).expect("static context-menu command"),
        ),
        MenuNode::Submenu { children, .. }
            if children.iter().any(|child| {
                matches!(
                    child,
                    MenuNode::Item {
                        command: MenuCommand::SearchByNameEverything
                            | MenuCommand::SearchByNameMetadata
                            | MenuCommand::SearchByNameLocal,
                        ..
                    }
                )
            }) =>
        {
            LayoutUnitId::Configurable(ContextMenuItemId::SearchByName)
        }
        MenuNode::Submenu { children, .. }
            if children.iter().any(|child| {
                matches!(
                    child,
                    MenuNode::Item {
                        command: MenuCommand::ConvertEpubToPdf,
                        ..
                    }
                )
            }) =>
        {
            LayoutUnitId::Fixed(ContextMenuFixedSlotId::ConvertSubmenu)
        }
        MenuNode::Submenu { .. } => LayoutUnitId::Fixed(ContextMenuFixedSlotId::OpenWithSubmenu),
        MenuNode::Separator => unreachable!("separators are handled before unit classification"),
    }
}

/// Capability-filtered tree と保存済み layout の積を、renderer 共通の MenuNode 列へ解決する。
fn apply_context_menu_layout(
    nodes: Vec<MenuNode>,
    parent: ContextMenuParentId,
    settings: &ContextMenuLayoutSettings,
) -> Vec<MenuNode> {
    let nodes = normalize_menu(nodes);
    let mut units: Vec<LayoutUnit> = Vec::new();
    let mut section = 0usize;
    for node in nodes {
        if matches!(node, MenuNode::Separator) {
            section += 1;
            continue;
        }
        let id = menu_node_layout_id(&node);
        if let LayoutUnitId::Configurable(item) = id {
            debug_assert_eq!(item.parent(), parent);
        }
        if let Some(existing) = units.iter_mut().find(|unit| unit.id == id) {
            // Fixed dynamic groups can contain their own separators (associated apps:
            // recommended / others). Keep that internal structure inside the fixed slot.
            if existing.last_section != section {
                existing.nodes.push(MenuNode::Separator);
            }
            existing.nodes.push(node);
            existing.last_section = section;
        } else {
            units.push(LayoutUnit {
                id,
                section,
                last_section: section,
                nodes: vec![node],
            });
        }
    }

    if settings.has_explicit_order(parent) {
        let order = settings.resolved_order(parent);
        let mut configurable: Vec<_> = units
            .iter()
            .filter_map(|unit| match unit.id {
                LayoutUnitId::Configurable(item) => Some((
                    order
                        .iter()
                        .position(|candidate| *candidate == item)
                        .unwrap_or(usize::MAX),
                    item,
                    unit.nodes.clone(),
                )),
                LayoutUnitId::Fixed(_) => None,
            })
            .collect();
        configurable.sort_by_key(|(rank, _, _)| *rank);
        let mut configurable = configurable
            .into_iter()
            .map(|(_, item, nodes)| (item, nodes));
        for unit in &mut units {
            if matches!(unit.id, LayoutUnitId::Configurable(_)) {
                let (item, nodes) = configurable.next().expect("same configurable unit count");
                unit.id = LayoutUnitId::Configurable(item);
                unit.nodes = nodes;
            }
        }
    }

    // Resolve every admitted static slot before hiding its assigned item. Removing
    // slots first would move unrelated items across the fixed dynamic groups.
    units.retain(|unit| match unit.id {
        LayoutUnitId::Configurable(item) => settings.is_visible(item),
        LayoutUnitId::Fixed(_) => true,
    });

    let mut resolved = Vec::new();
    let mut previous_section = None;
    for unit in units {
        let child_parent = match unit.id {
            LayoutUnitId::Configurable(ContextMenuItemId::SearchByName) => {
                Some(ContextMenuParentId::SearchByName)
            }
            LayoutUnitId::Fixed(ContextMenuFixedSlotId::OpenWithSubmenu) => {
                Some(ContextMenuParentId::OpenWith)
            }
            _ => None,
        };
        // Preserve parent slots through ordering, then remove empty submenus
        // before they can publish a separator or become the previous section.
        let nodes = normalize_menu(
            unit.nodes
                .into_iter()
                .map(|node| match (node, child_parent) {
                    (MenuNode::Submenu { label, children }, Some(child_parent)) => {
                        MenuNode::Submenu {
                            label,
                            children: apply_context_menu_layout(children, child_parent, settings),
                        }
                    }
                    (node, _) => node,
                })
                .collect(),
        );
        if nodes.is_empty() {
            continue;
        }
        let inherited_separator = previous_section.is_some_and(|previous| previous != unit.section);
        let separator_before = match unit.id {
            LayoutUnitId::Configurable(item) => match settings.separator_before(item) {
                ContextMenuSeparatorBefore::Inherit => inherited_separator,
                ContextMenuSeparatorBefore::Present => true,
                ContextMenuSeparatorBefore::Absent => false,
            },
            LayoutUnitId::Fixed(_) => inherited_separator,
        };
        if separator_before {
            resolved.push(MenuNode::Separator);
        }
        previous_section = Some(unit.section);
        resolved.extend(nodes);
    }
    normalize_menu(resolved)
}

/// Build the complete mIV context-menu tree from an immutable snapshot.
fn epub_convert_submenu() -> MenuNode {
    MenuNode::Submenu {
        label: "変換".into(),
        children: vec![item(MenuCommand::ConvertEpubToPdf, "PDF ファイルに変換")],
    }
}

/// Resolve the copy entries offered by the item menu, independently of menu layout.
/// Shortcuts use this same eligibility and the page/representative label aliases.
pub(crate) fn item_copy_command(
    kind: ContextMenuItemKind,
    has_checked: bool,
    requested: MenuCommand,
) -> Option<MenuCommand> {
    use MenuCommand::*;
    match requested {
        CopyFiles if has_checked || kind.is_real_item() => Some(CopyFiles),
        CopyPath if kind == ContextMenuItemKind::Stack && !has_checked => {
            Some(CopyRepresentativePath)
        }
        CopyPath => Some(CopyPath),
        CopyFileName if !has_checked && kind.has_file_name() => Some(CopyFileName),
        CopyFileName if !has_checked && kind == ContextMenuItemKind::PdfPage => Some(CopyPageName),
        CopyImageToClipboard
            if !has_checked
                && matches!(
                    kind,
                    ContextMenuItemKind::Image | ContextMenuItemKind::ZipImage
                ) =>
        {
            Some(CopyImageToClipboard)
        }
        CopyEditedImageToClipboard if !has_checked && kind.supports_page_edits() => {
            Some(CopyEditedImageToClipboard)
        }
        RefBoardPlaceImage if !has_checked && kind.supports_page_edits() => {
            Some(RefBoardPlaceImage)
        }
        _ => None,
    }
}

/// PlaneView also renders PDF pages; ordinary source-image copy keeps its eligibility.
pub(crate) fn surface_item_copy_command(
    kind: ContextMenuItemKind,
    has_checked: bool,
    surface: ContextMenuSurface,
    plane_view_copy: bool,
    requested: MenuCommand,
) -> Option<MenuCommand> {
    if requested == MenuCommand::CopyImageToClipboard
        && surface == ContextMenuSurface::Fullscreen
        && plane_view_copy
        && !has_checked
        && matches!(
            kind,
            ContextMenuItemKind::Image
                | ContextMenuItemKind::ZipImage
                | ContextMenuItemKind::PdfPage
        )
    {
        return Some(requested);
    }
    item_copy_command(kind, has_checked, requested)
}

fn combine_node(input: &ContextMenuInput) -> MenuNode {
    MenuNode::Item {
        command: MenuCommand::CombineSelection,
        label: with_key("画像を結合...", input.shortcuts.combine.as_ref()),
        enabled: input.combine_disabled_reason.is_none(),
        disabled_reason: input.combine_disabled_reason.clone(),
    }
}

fn loop_anim_node(input: &ContextMenuInput) -> MenuNode {
    MenuNode::Item {
        command: MenuCommand::LoopAnimation,
        label: ContextMenuItemId::LoopAnimation.label().into(),
        enabled: input.loop_anim_disabled_reason.is_none(),
        disabled_reason: input.loop_anim_disabled_reason.clone(),
    }
}

fn flipbook_node(input: &ContextMenuInput) -> MenuNode {
    MenuNode::Item {
        command: MenuCommand::Flipbook,
        label: with_key("パラパラ再生...", input.shortcuts.flipbook.as_ref()),
        enabled: input.flipbook_disabled_reason.is_none(),
        disabled_reason: input.flipbook_disabled_reason.clone(),
    }
}

fn loop_anim_reopen_node(input: &ContextMenuInput) -> MenuNode {
    MenuNode::Item {
        command: MenuCommand::LoopAnimationReopen,
        label: ContextMenuItemId::LoopAnimationReopen.label().into(),
        enabled: input.loop_anim_reopen_disabled_reason.is_none(),
        disabled_reason: input.loop_anim_reopen_disabled_reason.clone(),
    }
}

fn combine_reopen_node(input: &ContextMenuInput) -> MenuNode {
    MenuNode::Item {
        command: MenuCommand::CombineReopen,
        label: with_key("結合をやり直す...", input.shortcuts.combine_reopen.as_ref()),
        enabled: input.combine_reopen_disabled_reason.is_none(),
        disabled_reason: input.combine_reopen_disabled_reason.clone(),
    }
}

pub(crate) fn context_folder_jump_commands(
    kind: ContextMenuItemKind,
    surface: ContextMenuSurface,
    mixed_folder_listing: bool,
    reading_history: bool,
    is_folder_context: bool,
    collection_root_grid: bool,
    compiled_book: bool,
) -> (bool, bool) {
    let history_book = reading_history
        && matches!(
            kind,
            ContextMenuItemKind::Folder
                | ContextMenuItemKind::ZipFile
                | ContextMenuItemKind::PdfFile
                | ContextMenuItemKind::ConvertibleArchive
        );
    let can_jump_to_folder = !history_book
        && ((compiled_book
            && surface == ContextMenuSurface::Grid
            && !is_folder_context
            && matches!(
                kind,
                ContextMenuItemKind::Image | ContextMenuItemKind::Video
            ))
            || (mixed_folder_listing || collection_root_grid)
                && !is_folder_context
                && (matches!(
                    kind,
                    ContextMenuItemKind::Folder
                        | ContextMenuItemKind::Image
                        | ContextMenuItemKind::Video
                        | ContextMenuItemKind::Audio
                        | ContextMenuItemKind::ZipFile
                        | ContextMenuItemKind::PdfFile
                        | ContextMenuItemKind::ConvertibleArchive
                        | ContextMenuItemKind::SearchContainer
                ) || collection_root_grid
                    && kind == ContextMenuItemKind::CollectionPlaceholder));
    let can_jump_to_book =
        surface == ContextMenuSurface::Grid && history_book && !is_folder_context;
    (can_jump_to_folder, can_jump_to_book)
}
pub(crate) const EDIT_BUNDLE_CLIPBOARD_EMPTY_MESSAGE: &str = "コピーされた編集内容がありません";
pub(crate) fn context_edit_bundle_available(kind: ContextMenuItemKind, has_checked: bool) -> bool {
    !has_checked && kind.supports_page_edits()
}
pub fn build_context_menu(input: &ContextMenuInput) -> Vec<MenuNode> {
    let mut nodes = Vec::new();

    if input.has_checked {
        let file_clipboard_enabled =
            input.checked_file_operation_selection == CheckedFileOperationSelection::RealOnly;
        let cut_label = format!("切り取り [{}件]", input.checked_count);
        let copy_label = format!("コピー [{}件]", input.checked_count);
        let file_clipboard_disabled_reason = if file_clipboard_enabled {
            None
        } else {
            Some(checked_virtual_selection_message("コピー / カット"))
        };
        push_group(
            &mut nodes,
            [
                MenuNode::Item {
                    command: MenuCommand::CutFiles,
                    label: with_key(&cut_label, input.shortcuts.cut.as_ref()),
                    enabled: file_clipboard_enabled,
                    disabled_reason: file_clipboard_disabled_reason.clone(),
                },
                MenuNode::Item {
                    command: MenuCommand::CopyFiles,
                    label: with_key(&copy_label, input.shortcuts.copy.as_ref()),
                    enabled: file_clipboard_enabled,
                    disabled_reason: file_clipboard_disabled_reason,
                },
            ],
        );
        if input.surface == ContextMenuSurface::Grid && !input.is_folder_context {
            let mut organize_group = vec![item(
                MenuCommand::OrganizeFiles,
                with_key("ファイル整理先…", input.shortcuts.organize.as_ref()),
            )];
            if input.combine_target_count > 0 {
                organize_group.push(combine_node(input));
            }
            if input.flipbook_target_count > 0 {
                organize_group.push(flipbook_node(input));
            }
            organize_group.push(loop_anim_node(input));
            if input.combine_reopen_visible {
                organize_group.push(combine_reopen_node(input));
            }
            if input.loop_anim_reopen_visible {
                organize_group.push(loop_anim_reopen_node(input));
            }
            push_group(&mut nodes, organize_group);
        }

        if input.surface == ContextMenuSurface::Grid {
            push_group(
                &mut nodes,
                [
                    caption_creation_node(input, "AI 説明文を作る"),
                    caption_deletion_node(input),
                    auto_tag_node(input, false),
                    auto_tag_node(input, true),
                    transcript_node(input, false),
                    transcript_node(input, true),
                ],
            );
        }

        push_group(
            &mut nodes,
            [item(
                MenuCommand::CopyPath,
                format!("選択項目のパスをコピー [{}件]", input.checked_count),
            )],
        );
        if input.surface == ContextMenuSurface::Grid {
            if let Some(remove) = input
                .collection_reference
                .remove_node(format!("コレクションから外す [{}件]", input.checked_count))
            {
                push_group(&mut nodes, [remove]);
            }
            push_group(
                &mut nodes,
                [
                    item(
                        MenuCommand::RotateLeft,
                        with_key("左に回転", input.shortcuts.rotate_left.as_ref()),
                    ),
                    item(
                        MenuCommand::RotateRight,
                        with_key("右に回転", input.shortcuts.rotate_right.as_ref()),
                    ),
                ],
            );
        }
        if input.surface == ContextMenuSurface::Grid {
            if input.has_epub_target {
                push_group(&mut nodes, [epub_convert_submenu()]);
            }
            // 対象外 (動画 / 音声 / フォルダ) が混じっていても出す。回転と同じで、
            // 選択の中身ではなく操作の有無で決める。実際に何件へ効くかは確認
            // ダイアログが「対象 N 件 / 対象外 M 件」として出す。
            push_group(
                &mut nodes,
                [
                    MenuNode::Item {
                        command: MenuCommand::BulkPasteEditBundle,
                        label: format!("編集内容をまとめて貼り付け [{}件]", input.checked_count),
                        enabled: input.can_paste_edit_bundle,
                        disabled_reason: (!input.can_paste_edit_bundle)
                            .then(|| EDIT_BUNDLE_CLIPBOARD_EMPTY_MESSAGE.to_string()),
                    },
                    item(
                        MenuCommand::ResetPageEdits,
                        format!("編集内容をリセット… [{}件]", input.checked_count),
                    ),
                ],
            );
        }
        if input.has_explorer_folder {
            push_group(
                &mut nodes,
                [item(
                    MenuCommand::OpenFolderInExplorer,
                    "このフォルダをエクスプローラで開く",
                )],
            );
        }
        push_group(&mut nodes, external_tool_nodes(&input.external_tools));
        if let Some(open_with) = open_with_submenu(input) {
            push_group(&mut nodes, [open_with]);
        }
        if input.surface == ContextMenuSurface::Grid {
            let delete_label = if input.collection_reference.is_collection_root() {
                format!(
                    "元ファイルをゴミ箱へ移動 (タグ・評価も整理) [{}件]",
                    input.checked_count
                )
            } else {
                format!(
                    "ゴミ箱へ移動 (タグ・評価も整理) [{}件]",
                    input.checked_count
                )
            };
            push_group(
                &mut nodes,
                [item(MenuCommand::MoveToRecycleBin, delete_label)],
            );
        }
        if input.surface == ContextMenuSurface::Grid {
            push_group(
                &mut nodes,
                [item(
                    MenuCommand::Deselect,
                    with_key("選択解除", input.shortcuts.deselect.as_ref()),
                )],
            );
        }
        return apply_context_menu_layout(nodes, ContextMenuParentId::Root, &input.layout);
    }

    if !input.is_folder_context
        && item_copy_command(input.kind, false, MenuCommand::CopyFiles).is_some()
    {
        push_group(
            &mut nodes,
            [
                item(
                    MenuCommand::CutFiles,
                    with_key("切り取り", input.shortcuts.cut.as_ref()),
                ),
                item(
                    MenuCommand::CopyFiles,
                    with_key("コピー", input.shortcuts.copy.as_ref()),
                ),
            ],
        );
    }

    if input.surface == ContextMenuSurface::Grid && !input.is_folder_context {
        let mut organize_group = vec![item(
            MenuCommand::OrganizeFiles,
            with_key("ファイル整理先…", input.shortcuts.organize.as_ref()),
        )];
        if input.combine_target_count > 0 {
            organize_group.push(combine_node(input));
        }
        if input.flipbook_target_count > 0 {
            organize_group.push(flipbook_node(input));
        }
        organize_group.push(loop_anim_node(input));
        if input.combine_reopen_visible {
            organize_group.push(combine_reopen_node(input));
        }
        if input.loop_anim_reopen_visible {
            organize_group.push(loop_anim_reopen_node(input));
        }
        push_group(&mut nodes, organize_group);
    }

    if input.surface == ContextMenuSurface::Grid {
        push_group(
            &mut nodes,
            [
                caption_creation_node(input, "AI 説明文を作る"),
                caption_deletion_node(input),
                auto_tag_node(input, false),
                auto_tag_node(input, true),
                transcript_node(input, false),
                transcript_node(input, true),
            ],
        );
    }

    if input.is_folder_context && input.can_use_folder_commands {
        push_group(
            &mut nodes,
            [
                item(MenuCommand::NewFolder, "新しいフォルダ…"),
                item(MenuCommand::Paste, "貼り付け"),
            ],
        );
    }

    if !input.is_folder_context && input.kind.is_real_item() {
        push_group(&mut nodes, [item(MenuCommand::Rename, "名前の変更…")]);
    }

    let mut copy_group = Vec::new();
    if item_copy_command(input.kind, false, MenuCommand::CopyPath)
        == Some(MenuCommand::CopyRepresentativePath)
    {
        copy_group.push(item(
            MenuCommand::CopyRepresentativePath,
            "代表画像のパスをコピー",
        ));
    } else {
        copy_group.push(item(
            MenuCommand::CopyPath,
            if input.is_folder_context {
                "このフォルダのパスをコピー"
            } else {
                "パスをコピー"
            },
        ));
    }
    if item_copy_command(input.kind, false, MenuCommand::CopyFileName)
        == Some(MenuCommand::CopyFileName)
        && !input.is_folder_context
    {
        copy_group.push(item(MenuCommand::CopyFileName, "ファイル名をコピー"));
    } else if item_copy_command(input.kind, false, MenuCommand::CopyFileName)
        == Some(MenuCommand::CopyPageName)
    {
        copy_group.push(item(MenuCommand::CopyPageName, "ページ名をコピー"));
    }
    if surface_item_copy_command(
        input.kind,
        false,
        input.surface,
        input.plane_view_copy,
        MenuCommand::CopyImageToClipboard,
    )
    .is_some()
    {
        copy_group.push(item(
            MenuCommand::CopyImageToClipboard,
            "画像をクリップボードにコピー",
        ));
    }
    if item_copy_command(input.kind, false, MenuCommand::CopyEditedImageToClipboard).is_some() {
        copy_group.push(item(
            MenuCommand::CopyEditedImageToClipboard,
            "編集を反映した画像をコピー",
        ));
    }
    if item_copy_command(input.kind, false, MenuCommand::RefBoardPlaceImage).is_some() {
        copy_group.push(item(MenuCommand::RefBoardPlaceImage, "付箋にする"));
    }
    if context_edit_bundle_available(input.kind, input.has_checked) {
        copy_group.push(item(MenuCommand::CopyEditBundle, "編集内容をコピー"));
        copy_group.push(MenuNode::Item {
            command: MenuCommand::PasteEditBundle,
            label: "編集内容を貼り付け".to_string(),
            enabled: input.can_paste_edit_bundle,
            disabled_reason: (!input.can_paste_edit_bundle)
                .then(|| EDIT_BUNDLE_CLIPBOARD_EMPTY_MESSAGE.to_string()),
        });
    }
    push_group(&mut nodes, copy_group);
    if let Some(search_by_name) = search_by_name_submenu(input) {
        push_group(&mut nodes, [search_by_name]);
    }
    let mut name_part = if input.surface == ContextMenuSurface::Grid
        && !input.is_folder_context
        && let Some(availability) = input.use_name_part
    {
        Some(MenuNode::Item {
            command: MenuCommand::UseNamePart,
            label: ContextMenuItemId::UseNamePart.label().into(),
            enabled: availability.is_ok(),
            disabled_reason: availability.err().map(str::to_owned),
        })
    } else {
        None
    };
    if !input.layout.has_explicit_order(ContextMenuParentId::Root) {
        // Without a saved order, show the entry directly below name search.
        nodes.extend(name_part.take());
    }

    if input.kind.supports_page_edits() {
        // コピー系とは別グループにして、消す操作を並びで見分けられるようにする。
        push_group(
            &mut nodes,
            [item(MenuCommand::ResetPageEdits, "編集内容をリセット…")],
        );
    }

    if input.surface == ContextMenuSurface::Grid && input.kind.supports_container_open() {
        push_group(
            &mut nodes,
            [
                item(MenuCommand::OpenContainerAsPage, "ページを開く"),
                item(MenuCommand::OpenContainerAsList, "一覧を開く"),
            ],
        );
    }
    if input.surface == ContextMenuSurface::Grid && input.kind == ContextMenuItemKind::ZipDir {
        push_group(
            &mut nodes,
            [item(MenuCommand::OpenContainerAsList, "一覧を開く")],
        );
    }
    if input.surface == ContextMenuSurface::Grid && input.kind == ContextMenuItemKind::Folder {
        push_group(
            &mut nodes,
            [item(MenuCommand::ConvertImageFolderToZip, "ZIP に変換…")],
        );
    }
    if input.surface == ContextMenuSurface::Grid && input.has_epub_target {
        push_group(&mut nodes, [epub_convert_submenu()]);
    }

    let collection_root_grid = input.surface == ContextMenuSurface::Grid
        && input.collection_reference.is_collection_root();
    let (can_jump_to_folder, can_jump_to_book) = context_folder_jump_commands(
        input.kind,
        input.surface,
        input.view.mixed_folder_listing,
        input.view.reading_history,
        input.is_folder_context,
        collection_root_grid,
        input.view.compiled_book,
    );
    let mut navigation_group = Vec::new();
    if can_jump_to_folder {
        let label = if collection_root_grid
            || input.view.compiled_book && !input.view.mixed_folder_listing
        {
            "元の場所へ移動"
        } else {
            "フォルダに移動"
        };
        navigation_group.push(match &input.collection_reference {
            CollectionReferenceAvailability::Unavailable(reason) if collection_root_grid => {
                MenuNode::Item {
                    command: MenuCommand::JumpToFolder,
                    label: label.to_owned(),
                    enabled: false,
                    disabled_reason: Some(reason.clone()),
                }
            }
            _ if collection_root_grid => {
                let state = input.collection_jump.as_ref();
                MenuNode::Item {
                    command: MenuCommand::JumpToFolder,
                    label: label.to_owned(),
                    enabled: state.is_none_or(|state| state.enabled),
                    disabled_reason: state.and_then(|state| state.disabled_reason.clone()),
                }
            }
            _ => item(MenuCommand::JumpToFolder, label),
        });
    }
    if can_jump_to_book {
        navigation_group.push(item(
            MenuCommand::JumpToBookFolder,
            "この本のフォルダに移動",
        ));
    }
    push_group(&mut nodes, navigation_group);

    let can_rotate = match input.surface {
        ContextMenuSurface::Grid => matches!(
            input.kind,
            ContextMenuItemKind::Image
                | ContextMenuItemKind::Video
                | ContextMenuItemKind::Audio
                | ContextMenuItemKind::ZipImage
                | ContextMenuItemKind::PdfPage
        ),
        ContextMenuSurface::Fullscreen => matches!(
            input.kind,
            ContextMenuItemKind::Image
                | ContextMenuItemKind::Video
                | ContextMenuItemKind::ZipImage
                | ContextMenuItemKind::PdfPage
        ),
    };
    if can_rotate {
        push_group(
            &mut nodes,
            [
                item(
                    MenuCommand::RotateLeft,
                    with_key("左に回転", input.shortcuts.rotate_left.as_ref()),
                ),
                item(
                    MenuCommand::RotateRight,
                    with_key("右に回転", input.shortcuts.rotate_right.as_ref()),
                ),
            ],
        );
    }

    if input.surface == ContextMenuSurface::Fullscreen
        && matches!(
            input.kind,
            ContextMenuItemKind::Image
                | ContextMenuItemKind::ZipImage
                | ContextMenuItemKind::PdfPage
                | ContextMenuItemKind::Video
        )
    {
        let label = if input.display_mirror {
            "✓ 左右反転して表示"
        } else {
            "左右反転して表示"
        };
        push_group(
            &mut nodes,
            [item(
                MenuCommand::ToggleDisplayMirror,
                with_key(label, input.shortcuts.display_mirror.as_ref()),
            )],
        );
    }

    if input.surface == ContextMenuSurface::Fullscreen && input.kind == ContextMenuItemKind::Video {
        push_group(
            &mut nodes,
            [item(
                MenuCommand::SetCurrentVideoFrameThumbnail,
                "📌 現在のフレームを動画サムネに設定",
            )],
        );
    } else if !input.view.search
        && !input.view.tag
        && !input.view.rating
        && !input.view.reading_history
        && let Some(pin) = input.pin.clone()
    {
        push_group(
            &mut nodes,
            [state_item(MenuCommand::ToggleRepresentativeThumb, pin)],
        );
    }

    if input.has_explorer_folder {
        push_group(
            &mut nodes,
            [item(
                MenuCommand::OpenFolderInExplorer,
                "このフォルダをエクスプローラで開く",
            )],
        );
    }

    push_group(&mut nodes, external_tool_nodes(&input.external_tools));
    if let Some(open_with) = open_with_submenu(input) {
        push_group(&mut nodes, [open_with]);
    }

    if input.surface == ContextMenuSurface::Grid && !input.is_folder_context {
        if let Some(remove) = input
            .collection_reference
            .remove_node("コレクションから外す")
        {
            let mut removals = vec![remove];
            if input.kind == ContextMenuItemKind::CollectionPlaceholder
                && let Some(missing) = input.collection_missing_removal.remove_node()
            {
                removals.push(missing);
            }
            push_group(&mut nodes, removals);
        }
    }

    if input.surface == ContextMenuSurface::Grid
        && !input.is_folder_context
        && input.kind.supports_delete()
    {
        push_group(
            &mut nodes,
            [item(
                MenuCommand::MoveToRecycleBin,
                if input.collection_reference.is_collection_root() {
                    "元ファイルをゴミ箱へ移動 (タグ・評価も整理)"
                } else {
                    "ゴミ箱へ移動 (タグ・評価も整理)"
                },
            )],
        );
    }

    if input.surface == ContextMenuSurface::Grid
        && input.view.reading_history
        && !input.is_folder_context
    {
        push_group(
            &mut nodes,
            [item(MenuCommand::RemoveReadingHistory, "履歴から削除")],
        );
    }

    // Append both this item and its catalog ID. For layouts saved before it
    // existed, sorting must leave every old slot (including dynamic groups)
    // intact, even when the user moved or hid other static items.
    if input.kind == ContextMenuItemKind::Audio && !input.is_folder_context {
        push_group(
            &mut nodes,
            [item(MenuCommand::CreateMusicVideo, "音楽ビデオを作成")],
        );
    }

    // Its catalog ID is appended too. As with CreateMusicVideo above, a saved
    // order needs an appended slot so no old item crosses a fixed dynamic group.
    nodes.extend(name_part);
    apply_context_menu_layout(nodes, ContextMenuParentId::Root, &input.layout)
}

/// Remove empty submenus and collapse leading, trailing, and repeated separators.
pub fn normalize_menu(nodes: Vec<MenuNode>) -> Vec<MenuNode> {
    let mut normalized = Vec::new();
    for node in nodes {
        let node = match node {
            MenuNode::Submenu { label, children } => {
                let children = normalize_menu(children);
                if children.is_empty() {
                    continue;
                }
                MenuNode::Submenu { label, children }
            }
            other => other,
        };
        if matches!(node, MenuNode::Separator)
            && (normalized.is_empty() || matches!(normalized.last(), Some(MenuNode::Separator)))
        {
            continue;
        }
        normalized.push(node);
    }
    if matches!(normalized.last(), Some(MenuNode::Separator)) {
        normalized.pop();
    }
    normalized
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_rotation_1039_fullscreen_menu_reuses_rotation_catalog_and_customization() {
        let mut video = input(ContextMenuItemKind::Video, ContextMenuSurface::Fullscreen);
        let nodes = build_context_menu(&video);
        assert_eq!(
            command_state(&nodes, MenuCommand::RotateLeft).unwrap().0,
            "左に回転 (Shift+R)"
        );
        assert_eq!(
            command_state(&nodes, MenuCommand::RotateRight).unwrap().0,
            "右に回転 (R)"
        );
        let ids = root_layout_ids(&nodes);
        let slot = ids
            .iter()
            .position(|id| *id == ContextMenuItemId::RotateLeft)
            .unwrap();
        assert_eq!(
            &ids[slot..slot + 3],
            &[
                ContextMenuItemId::RotateLeft,
                ContextMenuItemId::RotateRight,
                ContextMenuItemId::ToggleDisplayMirror
            ]
        );
        video
            .layout
            .set_visible(ContextMenuItemId::RotateLeft, false);
        let nodes = build_context_menu(&video);
        assert!(command_state(&nodes, MenuCommand::RotateLeft).is_none());
        assert!(command_state(&nodes, MenuCommand::RotateRight).is_some());
        assert!(
            command_state(
                &build_context_menu(&input(
                    ContextMenuItemKind::Audio,
                    ContextMenuSurface::Fullscreen
                )),
                MenuCommand::RotateRight
            )
            .is_none()
        );
        for surface in [ContextMenuSurface::Grid, ContextMenuSurface::Fullscreen] {
            let image = build_context_menu(&input(ContextMenuItemKind::Image, surface));
            assert_eq!(
                command_state(&image, MenuCommand::RotateLeft).unwrap().0,
                "左に回転 (L)"
            );
            assert_eq!(
                command_state(&image, MenuCommand::RotateRight).unwrap().0,
                "右に回転 (R)"
            );
        }
    }

    #[test]
    fn display_mirror_1039_menu_is_fullscreen_image_and_video_only() {
        for kind in [
            ContextMenuItemKind::Image,
            ContextMenuItemKind::ZipImage,
            ContextMenuItemKind::PdfPage,
            ContextMenuItemKind::Video,
            ContextMenuItemKind::Audio,
            ContextMenuItemKind::Folder,
            ContextMenuItemKind::ZipFile,
            ContextMenuItemKind::PdfFile,
            ContextMenuItemKind::Stack,
        ] {
            for surface in [ContextMenuSurface::Grid, ContextMenuSurface::Fullscreen] {
                let mut case = input(kind, surface);
                case.has_checked = false;
                let shown =
                    command_state(&build_context_menu(&case), MenuCommand::ToggleDisplayMirror);
                let expected = surface == ContextMenuSurface::Fullscreen
                    && matches!(
                        kind,
                        ContextMenuItemKind::Image
                            | ContextMenuItemKind::ZipImage
                            | ContextMenuItemKind::PdfPage
                            | ContextMenuItemKind::Video
                    );
                assert_eq!(shown.is_some(), expected, "{kind:?} / {surface:?}");
                if let Some((label, enabled, reason)) = shown {
                    assert_eq!(label, "左右反転して表示");
                    assert!(enabled);
                    assert_eq!(reason, None);
                }
            }
        }
    }

    #[test]
    fn display_mirror_1039_menu_check_and_shortcut_follow_requested_state() {
        for kind in [ContextMenuItemKind::Image, ContextMenuItemKind::Video] {
            let mut case = input(kind, ContextMenuSurface::Fullscreen);
            case.display_mirror = true;
            case.shortcuts.display_mirror = Some("F16".into());
            let shown = command_state(&build_context_menu(&case), MenuCommand::ToggleDisplayMirror)
                .expect("mirror row");
            assert_eq!(shown.0, "✓ 左右反転して表示 (F16)");
            case.display_mirror = false;
            let shown = command_state(&build_context_menu(&case), MenuCommand::ToggleDisplayMirror)
                .expect("mirror row");
            assert_eq!(shown.0, "左右反転して表示 (F16)");
        }
    }

    #[test]
    fn display_mirror_1039_menu_catalog_uses_the_slot_after_rotation() {
        let id = ContextMenuItemId::ToggleDisplayMirror;
        assert_eq!(id.stable_name(), "ToggleDisplayMirror");
        assert_eq!(
            ContextMenuItemId::parse_stable_name(id.stable_name()),
            Some(id)
        );
        assert_eq!(
            ContextMenuItemId::from_command(&MenuCommand::ToggleDisplayMirror),
            Some(id)
        );
        assert_eq!(id.parent(), ContextMenuParentId::Root);
        assert_eq!(id.label(), "左右反転して表示");
        let order = ContextMenuLayoutSettings::canonical_order(ContextMenuParentId::Root);
        let slot = order.iter().position(|candidate| *candidate == id).unwrap();
        assert_eq!(order[slot - 1], ContextMenuItemId::RotateRight);
        assert_eq!(
            order[slot + 1],
            ContextMenuItemId::SetCurrentVideoFrameThumbnail
        );

        for scenario in [
            ContextMenuPreviewScenario::FullscreenImage,
            ContextMenuPreviewScenario::FullscreenVideo,
        ] {
            assert!(matches!(
                context_menu_layout_preview(scenario, &ContextMenuLayoutSettings::default())
                    .state(id),
                ContextMenuPreviewItemState::Available { .. }
            ));
        }
        assert_eq!(
            context_menu_layout_preview(
                ContextMenuPreviewScenario::GridImage,
                &ContextMenuLayoutSettings::default()
            )
            .state(id),
            ContextMenuPreviewItemState::Unavailable
        );
    }

    #[test]
    fn display_mirror_1039_legacy_menu_layout_inserts_default_slot_and_preserves_saved_ids() {
        let id = ContextMenuItemId::ToggleDisplayMirror;
        let canonical = ContextMenuLayoutSettings::canonical_order(ContextMenuParentId::Root);
        let slot = canonical
            .iter()
            .position(|candidate| *candidate == id)
            .unwrap();
        let old: Vec<_> = canonical
            .iter()
            .copied()
            .filter(|candidate| *candidate != id)
            .collect();
        let mut reversed = old.clone();
        reversed.reverse();
        for saved in [old.clone(), reversed] {
            let mut layout = ContextMenuLayoutSettings::default();
            layout.set_order(ContextMenuParentId::Root, &saved);
            layout.set_visible(ContextMenuItemId::CopyFileName, false);
            layout.set_separator_before(
                ContextMenuItemId::RotateRight,
                ContextMenuSeparatorBefore::Absent,
            );
            let json = serde_json::to_string(&layout).unwrap();
            assert!(
                !json.contains(id.stable_name()),
                "fixture must have no new ID"
            );
            let restored: ContextMenuLayoutSettings = serde_json::from_str(&json).unwrap();
            assert_eq!(restored, layout);
            let resolved = restored.resolved_order(ContextMenuParentId::Root);
            assert_eq!(resolved[slot], id);
            assert_eq!(
                resolved
                    .into_iter()
                    .filter(|candidate| *candidate != id)
                    .collect::<Vec<_>>(),
                saved
            );
            assert!(restored.is_visible(id));
            assert!(!restored.is_visible(ContextMenuItemId::CopyFileName));
            assert_eq!(
                restored.separator_before(ContextMenuItemId::RotateRight),
                ContextMenuSeparatorBefore::Absent
            );
            assert_eq!(
                serde_json::to_string(&restored).unwrap(),
                json,
                "resolving must not rewrite stored settings"
            );
        }

        let mut layout = ContextMenuLayoutSettings::default();
        layout.set_order(ContextMenuParentId::Root, &old);
        for kind in [
            ContextMenuItemKind::Image,
            ContextMenuItemKind::ZipImage,
            ContextMenuItemKind::PdfPage,
            ContextMenuItemKind::Video,
        ] {
            let mut case = input(kind, ContextMenuSurface::Fullscreen);
            let expected = build_context_menu(&case);
            case.layout = layout.clone();
            assert_eq!(
                build_context_menu(&case),
                expected,
                "old default order: {kind:?}"
            );
        }
    }

    #[test]
    fn display_mirror_1039_menu_custom_order_visibility_and_separator_roundtrip() {
        let id = ContextMenuItemId::ToggleDisplayMirror;
        let mut layout = ContextMenuLayoutSettings::default();
        let mut order = layout.resolved_order(ContextMenuParentId::Root);
        order.retain(|candidate| *candidate != id);
        order.insert(0, id);
        layout.set_order(ContextMenuParentId::Root, &order);
        layout.set_separator_before(id, ContextMenuSeparatorBefore::Absent);
        let restored: ContextMenuLayoutSettings =
            serde_json::from_str(&serde_json::to_string(&layout).unwrap()).unwrap();
        assert_eq!(restored, layout);
        for kind in [
            ContextMenuItemKind::Image,
            ContextMenuItemKind::ZipImage,
            ContextMenuItemKind::PdfPage,
            ContextMenuItemKind::Video,
        ] {
            let mut case = input(kind, ContextMenuSurface::Fullscreen);
            case.layout = restored.clone();
            let visible = build_context_menu(&case);
            assert_eq!(root_layout_ids(&visible).first(), Some(&id));
            case.layout.set_visible(id, false);
            let hidden: ContextMenuLayoutSettings =
                serde_json::from_str(&serde_json::to_string(&case.layout).unwrap()).unwrap();
            case.layout = hidden;
            assert!(
                command_state(&build_context_menu(&case), MenuCommand::ToggleDisplayMirror)
                    .is_none()
            );
            assert_eq!(
                context_menu_layout_preview(
                    ContextMenuPreviewScenario::FullscreenImage,
                    &case.layout
                )
                .state(id),
                ContextMenuPreviewItemState::Hidden
            );
            case.layout.show_all();
            assert_eq!(build_context_menu(&case), visible);
        }
    }

    #[test]
    fn image_combine_reopen_context_uses_index_snapshot_and_busy_reason() {
        let id = ContextMenuItemId::CombineReopen;
        assert_eq!(
            ContextMenuItemId::parse_stable_name(id.stable_name()),
            Some(id)
        );
        assert_eq!(id.label(), "結合をやり直す...");
        for surface in [ContextMenuSurface::Grid, ContextMenuSurface::Fullscreen] {
            for checked in [false, true] {
                for visible in [false, true] {
                    for reason in [None, Some("結合の操作中です"), Some("エクスポート中です")]
                    {
                        let mut case = input(ContextMenuItemKind::Image, surface);
                        case.has_checked = checked;
                        case.checked_count = usize::from(checked);
                        case.combine_reopen_visible = visible;
                        case.combine_reopen_disabled_reason = reason.map(str::to_owned);
                        let shown = build_context_menu(&case);
                        let state = command_state(&shown, MenuCommand::CombineReopen);
                        if surface == ContextMenuSurface::Grid && visible {
                            let (label, enabled, actual) = state.unwrap();
                            assert_eq!(label, "結合をやり直す...");
                            assert_eq!(enabled, reason.is_none());
                            assert_eq!(actual.as_deref(), reason);
                            let ids = root_layout_ids(&shown);
                            let combine = ids
                                .iter()
                                .position(|item| *item == ContextMenuItemId::CombineSelection)
                                .unwrap();
                            assert_eq!(ids[combine + 1], ContextMenuItemId::Flipbook);
                            assert_eq!(ids[combine + 2], ContextMenuItemId::LoopAnimation);
                            assert_eq!(ids[combine + 3], id);
                        } else {
                            assert!(state.is_none());
                        }
                        case.is_folder_context = true;
                        assert!(
                            command_state(&build_context_menu(&case), MenuCommand::CombineReopen)
                                .is_none()
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn image_combine_reopen_canonical_slot_custom_order_and_visibility() {
        let id = ContextMenuItemId::CombineReopen;
        let canonical = ContextMenuLayoutSettings::canonical_order(ContextMenuParentId::Root);
        let slot = canonical.iter().position(|item| *item == id).unwrap();
        assert_eq!(canonical[slot - 1], ContextMenuItemId::LoopAnimation);
        assert_eq!(canonical[slot + 1], ContextMenuItemId::LoopAnimationReopen);
        let mut old = canonical
            .iter()
            .copied()
            .filter(|item| *item != id)
            .collect::<Vec<_>>();
        old.reverse();
        let mut case = input(ContextMenuItemKind::Image, ContextMenuSurface::Grid);
        case.combine_reopen_visible = true;
        case.layout.set_order(ContextMenuParentId::Root, &old);
        let resolved = case.layout.resolved_order(ContextMenuParentId::Root);
        assert_eq!(resolved[slot], id);
        assert_eq!(
            resolved
                .into_iter()
                .filter(|item| *item != id)
                .collect::<Vec<_>>(),
            old
        );
        let mut custom = canonical;
        custom.remove(slot);
        custom.insert(0, id);
        case.layout.set_order(ContextMenuParentId::Root, &custom);
        case.shortcuts.combine_reopen = Some("Ctrl+Shift+J".into());
        let shown = build_context_menu(&case);
        assert_eq!(root_layout_ids(&shown)[0], id);
        assert_eq!(
            command_state(&shown, MenuCommand::CombineReopen).unwrap().0,
            "結合をやり直す... (Ctrl+Shift+J)"
        );
        case.layout.set_visible(id, false);
        assert!(command_state(&build_context_menu(&case), MenuCommand::CombineReopen).is_none());
    }

    #[test]
    fn loop_anim_insertion_preserves_saved_custom_order_and_existing_item_settings() {
        let parent = ContextMenuParentId::Root;
        let id = ContextMenuItemId::LoopAnimation;
        let canonical = ContextMenuLayoutSettings::canonical_order(parent);
        let slot = canonical.iter().position(|item| *item == id).unwrap();
        assert_eq!(
            &canonical[slot - 2..=slot + 2],
            &[
                ContextMenuItemId::CombineSelection,
                ContextMenuItemId::Flipbook,
                id,
                ContextMenuItemId::CombineReopen,
                ContextMenuItemId::LoopAnimationReopen,
            ]
        );
        let old: Vec<_> = canonical
            .iter()
            .copied()
            .filter(|item| *item != id)
            .collect();
        let mut custom = old.clone();
        custom.reverse();
        for order in [old, custom] {
            let mut layout = ContextMenuLayoutSettings::default();
            layout.set_order(parent, &order);
            layout.set_visible(ContextMenuItemId::DeleteAiCaptions, false);
            layout.set_separator_before(
                ContextMenuItemId::CreateAiCaptions,
                ContextMenuSeparatorBefore::Present,
            );
            layout.set_separator_before(
                ContextMenuItemId::CombineReopen,
                ContextMenuSeparatorBefore::Absent,
            );
            let saved = serde_json::to_string(&layout).unwrap();
            let restored: ContextMenuLayoutSettings = serde_json::from_str(&saved).unwrap();
            let resolved = restored.resolved_order(parent);
            assert_eq!(
                resolved[slot], id,
                "only the new item takes its canonical slot"
            );
            assert_eq!(
                resolved
                    .into_iter()
                    .filter(|item| *item != id)
                    .collect::<Vec<_>>(),
                order
            );
            assert_eq!(
                restored.separator_before(ContextMenuItemId::CreateAiCaptions),
                ContextMenuSeparatorBefore::Present
            );
            assert_eq!(
                restored.separator_before(ContextMenuItemId::CombineReopen),
                ContextMenuSeparatorBefore::Absent
            );
            let mut case = ContextMenuPreviewScenario::GridImageWithDynamicApps.input(restored);
            case.combine_reopen_visible = true;
            let shown = build_context_menu(&case);
            let ids = root_layout_ids(&shown);
            let expected_known: Vec<_> = order
                .iter()
                .copied()
                .filter(|item| ids.contains(item))
                .collect();
            assert_eq!(
                ids.iter()
                    .copied()
                    .filter(|item| *item != id)
                    .collect::<Vec<_>>(),
                expected_known
            );
            assert!(ids.contains(&ContextMenuItemId::CreateAiCaptions));
            assert!(ids.contains(&ContextMenuItemId::CombineReopen));
            assert!(!ids.contains(&ContextMenuItemId::DeleteAiCaptions));
            assert_eq!(
                serde_json::to_string(&case.layout).unwrap(),
                saved,
                "rendering must not rewrite saved layout"
            );
            case.layout.set_visible(id, false);
            let hidden = build_context_menu(&case);
            let without_new = normalize_menu(
                shown
                    .into_iter()
                    .filter(|node| {
                        !matches!(
                            node,
                            MenuNode::Item {
                                command: MenuCommand::LoopAnimation,
                                ..
                            }
                        )
                    })
                    .collect(),
            );
            assert_eq!(
                hidden, without_new,
                "hiding the new slot preserves existing sections and dynamic groups"
            );
        }
    }

    #[test]
    fn loop_anim_reopen_menu_uses_index_snapshot_and_preserves_saved_custom_layouts() {
        let id = ContextMenuItemId::LoopAnimationReopen;
        let parent = ContextMenuParentId::Root;
        let canonical = ContextMenuLayoutSettings::canonical_order(parent);
        let slot = canonical.iter().position(|item| *item == id).unwrap();
        assert_eq!(canonical[slot - 1], ContextMenuItemId::CombineReopen);
        assert_eq!(canonical[slot + 1], ContextMenuItemId::CreateAiCaptions);
        let mut old: Vec<_> = canonical
            .iter()
            .copied()
            .filter(|item| *item != id)
            .collect();
        old.reverse();
        let mut case = input(ContextMenuItemKind::Video, ContextMenuSurface::Grid);
        case.layout.set_order(parent, &old);
        let resolved = case.layout.resolved_order(parent);
        assert_eq!(resolved[slot], id);
        assert_eq!(
            resolved
                .into_iter()
                .filter(|item| *item != id)
                .collect::<Vec<_>>(),
            old
        );
        let mut custom = canonical;
        custom.remove(slot);
        custom.insert(0, id);
        case.layout.set_order(parent, &custom);
        case.loop_anim_reopen_visible = true;
        assert_eq!(root_layout_ids(&build_context_menu(&case))[0], id);
        for visible in [false, true] {
            for reason in [None, Some("前の処理を終わらせています")] {
                case.loop_anim_reopen_visible = visible;
                case.loop_anim_reopen_disabled_reason = reason.map(str::to_owned);
                let nodes = build_context_menu(&case);
                let command = command_state(&nodes, MenuCommand::LoopAnimationReopen);
                assert_eq!(command.is_some(), visible);
                if let Some((label, enabled, disabled)) = command {
                    assert_eq!(label, "この構成で元の画像を開く...");
                    assert_eq!(enabled, reason.is_none());
                    assert_eq!(disabled, reason.map(str::to_owned));
                }
            }
        }
        case.loop_anim_reopen_visible = true;
        case.layout.set_visible(id, false);
        assert!(
            command_state(&build_context_menu(&case), MenuCommand::LoopAnimationReopen).is_none()
        );
    }

    #[test]
    fn loop_anim_preview_matches_grid_admission_conditions_and_reasons() {
        for &scenario in ContextMenuPreviewScenario::ALL {
            let expected = match scenario {
                ContextMenuPreviewScenario::GridImage
                | ContextMenuPreviewScenario::GridImageWithDynamicApps
                | ContextMenuPreviewScenario::GridSearchImage
                | ContextMenuPreviewScenario::GridPdfPage
                | ContextMenuPreviewScenario::GridCollectionItem => None,
                ContextMenuPreviewScenario::GridFolderBackground
                | ContextMenuPreviewScenario::GridCheckedRealFiles => {
                    Some("1 枚の画像を選んでください")
                }
                ContextMenuPreviewScenario::GridZipReadingHistory
                | ContextMenuPreviewScenario::GridStack
                | ContextMenuPreviewScenario::GridCollectionPlaceholder
                | ContextMenuPreviewScenario::GridAudio => Some("1 枚の静止画を選んでください"),
                ContextMenuPreviewScenario::FullscreenImage
                | ContextMenuPreviewScenario::FullscreenVideo
                | ContextMenuPreviewScenario::FullscreenAudio => Some("一覧の準備中です"),
            };
            let case = scenario.input(ContextMenuLayoutSettings::default());
            assert_eq!(
                case.loop_anim_disabled_reason.as_deref(),
                expected,
                "{scenario:?}"
            );
            let nodes = build_context_menu(&case);
            let command = command_state(&nodes, MenuCommand::LoopAnimation);
            if case.surface == ContextMenuSurface::Fullscreen || case.is_folder_context {
                assert!(command.is_none(), "{scenario:?}");
            } else {
                let (_, enabled, reason) = command.unwrap();
                assert_eq!(enabled, expected.is_none(), "{scenario:?}");
                assert_eq!(reason.as_deref(), expected, "{scenario:?}");
            }
        }
    }

    #[test]
    fn loop_anim_context_entry_follows_flipbook_and_keeps_disabled_reason() {
        for kind in [
            ContextMenuItemKind::Image,
            ContextMenuItemKind::ZipImage,
            ContextMenuItemKind::PdfPage,
            ContextMenuItemKind::Video,
            ContextMenuItemKind::Folder,
            ContextMenuItemKind::Stack,
        ] {
            for reason in [
                None,
                Some("1 枚の画像を選んでください"),
                Some("リモート接続中は使えません"),
                Some("マスクを作っています。終わってから開いてください"),
            ] {
                let mut case = input(kind, ContextMenuSurface::Grid);
                case.loop_anim_disabled_reason = reason.map(str::to_owned);
                let nodes = build_context_menu(&case);
                let (label, enabled, actual) =
                    command_state(&nodes, MenuCommand::LoopAnimation).unwrap();
                assert_eq!(label, "ループアニメーションを作る...");
                assert_eq!(enabled, reason.is_none());
                assert_eq!(actual.as_deref(), reason);
                if case.flipbook_target_count > 0 {
                    let ids = root_layout_ids(&nodes);
                    let slot = ids
                        .iter()
                        .position(|id| *id == ContextMenuItemId::Flipbook)
                        .unwrap();
                    assert_eq!(ids[slot + 1], ContextMenuItemId::LoopAnimation);
                }
                case.surface = ContextMenuSurface::Fullscreen;
                assert!(
                    command_state(&build_context_menu(&case), MenuCommand::LoopAnimation).is_none()
                );
            }
        }
    }

    #[test]
    fn flipbook_context_entry_uses_shared_count_reason_and_shortcut() {
        for (count, reason) in [
            (0, Some("2 枚以上選んでください")),
            (1, Some("2 枚以上選んでください")),
            (2, None),
            (1000, None),
            (1001, Some("1000 枚まで")),
        ] {
            for checked in [false, true] {
                for surface in [ContextMenuSurface::Grid, ContextMenuSurface::Fullscreen] {
                    let mut case = input(ContextMenuItemKind::Image, surface);
                    case.has_checked = checked;
                    case.checked_count = usize::from(checked) * count;
                    case.flipbook_target_count = count;
                    case.flipbook_disabled_reason = reason.map(str::to_owned);
                    case.shortcuts.flipbook = Some("Alt+F".into());
                    let shown = build_context_menu(&case);
                    let state = command_state(&shown, MenuCommand::Flipbook);
                    if surface == ContextMenuSurface::Fullscreen || count == 0 {
                        assert!(state.is_none());
                    } else {
                        let (label, enabled, actual) = state.unwrap();
                        assert_eq!(label, "パラパラ再生... (Alt+F)");
                        assert_eq!(enabled, reason.is_none());
                        assert_eq!(actual.as_deref(), reason);
                        let ids = root_layout_ids(&shown);
                        let combine = ids
                            .iter()
                            .position(|id| *id == ContextMenuItemId::CombineSelection)
                            .unwrap();
                        assert_eq!(ids[combine + 1], ContextMenuItemId::Flipbook);
                    }
                    case.is_folder_context = true;
                    assert!(
                        command_state(&build_context_menu(&case), MenuCommand::Flipbook).is_none()
                    );
                }
            }
        }
        // Checked images can make a menu eligible even if the clicked item is a video.
        let mut mixed = input(ContextMenuItemKind::Video, ContextMenuSurface::Grid);
        mixed.has_checked = true;
        mixed.checked_count = 3;
        mixed.flipbook_target_count = 2;
        mixed.flipbook_disabled_reason = None;
        assert!(
            command_state(&build_context_menu(&mixed), MenuCommand::Flipbook)
                .unwrap()
                .1
        );
        mixed.flipbook_target_count = 0;
        assert!(command_state(&build_context_menu(&mixed), MenuCommand::Flipbook).is_none());
    }

    #[test]
    fn flipbook_context_entry_keeps_canonical_slot_and_obeys_layout() {
        let id = ContextMenuItemId::Flipbook;
        assert_eq!(ContextMenuItemId::parse_stable_name("Flipbook"), Some(id));
        assert_eq!(id.label(), "パラパラ再生...");
        let canonical = ContextMenuLayoutSettings::canonical_order(ContextMenuParentId::Root);
        let slot = canonical
            .iter()
            .position(|candidate| *candidate == id)
            .unwrap();
        assert_eq!(canonical[slot - 1], ContextMenuItemId::CombineSelection);
        assert_eq!(canonical[slot + 1], ContextMenuItemId::LoopAnimation);
        let saved: Vec<_> = canonical
            .iter()
            .copied()
            .filter(|candidate| *candidate != id)
            .collect();
        let mut case = input(ContextMenuItemKind::Image, ContextMenuSurface::Grid);
        case.layout.set_order(ContextMenuParentId::Root, &saved);
        assert_eq!(
            case.layout.resolved_order(ContextMenuParentId::Root)[slot],
            id
        );
        let mut custom = canonical;
        custom.remove(slot);
        custom.insert(0, id);
        case.layout.set_order(ContextMenuParentId::Root, &custom);
        assert_eq!(root_layout_ids(&build_context_menu(&case))[0], id);
        case.layout.set_visible(id, false);
        assert!(command_state(&build_context_menu(&case), MenuCommand::Flipbook).is_none());
    }

    #[test]
    fn image_combine_context_entry_is_grid_only_with_shared_disabled_reason() {
        for (count, reason) in [
            (0, Some("対象なし")),
            (1, None),
            (100, None),
            (101, Some("100 枚まで")),
        ] {
            for surface in [ContextMenuSurface::Grid, ContextMenuSurface::Fullscreen] {
                let mut input = input(ContextMenuItemKind::Image, surface);
                input.combine_target_count = count;
                input.combine_disabled_reason = reason.map(str::to_owned);
                let state =
                    command_state(&build_context_menu(&input), MenuCommand::CombineSelection);
                if surface == ContextMenuSurface::Fullscreen || count == 0 {
                    assert!(state.is_none());
                } else {
                    let (label, enabled, actual) = state.unwrap();
                    assert_eq!(label, "画像を結合...");
                    assert_eq!(enabled, reason.is_none(), "count={count}");
                    assert_eq!(actual.as_deref(), reason);
                }
            }
        }
        let id = ContextMenuItemId::CombineSelection;
        assert_eq!(
            ContextMenuItemId::parse_stable_name(id.stable_name()),
            Some(id)
        );
        assert_eq!(id.label(), "画像を結合...");
    }

    #[test]
    fn image_combine_context_visibility_uses_eligible_selection_not_clicked_kind() {
        for kind in [
            ContextMenuItemKind::Image,
            ContextMenuItemKind::ZipImage,
            ContextMenuItemKind::PdfPage,
            ContextMenuItemKind::Stack,
            ContextMenuItemKind::Folder,
            ContextMenuItemKind::Video,
            ContextMenuItemKind::Audio,
            ContextMenuItemKind::ZipFile,
            ContextMenuItemKind::PdfFile,
            ContextMenuItemKind::ConvertibleArchive,
            ContextMenuItemKind::ZipDir,
            ContextMenuItemKind::SearchContainer,
            ContextMenuItemKind::CollectionPlaceholder,
        ] {
            let mut case = input(kind, ContextMenuSurface::Grid);
            let eligible = matches!(
                kind,
                ContextMenuItemKind::Image
                    | ContextMenuItemKind::ZipImage
                    | ContextMenuItemKind::PdfPage
                    | ContextMenuItemKind::Stack
            );
            assert_eq!(
                command_state(&build_context_menu(&case), MenuCommand::CombineSelection).is_some(),
                eligible,
                "{kind:?}"
            );
            // A mixed checked selection can contain an image even when the
            // clicked item itself is ineligible. The snapshot count is decisive.
            case.has_checked = true;
            case.checked_count = 2;
            case.combine_target_count = 1;
            case.combine_disabled_reason = None;
            assert!(
                command_state(&build_context_menu(&case), MenuCommand::CombineSelection).is_some()
            );
            case.combine_target_count = 0;
            assert!(
                command_state(&build_context_menu(&case), MenuCommand::CombineSelection).is_none()
            );
            case.combine_target_count = 1;
            case.is_folder_context = true;
            assert!(
                command_state(&build_context_menu(&case), MenuCommand::CombineSelection).is_none()
            );
        }
    }

    #[test]
    fn image_combine_uses_canonical_organize_slot_for_saved_and_custom_layouts() {
        let id = ContextMenuItemId::CombineSelection;
        let canonical = ContextMenuLayoutSettings::canonical_order(ContextMenuParentId::Root);
        let slot = canonical.iter().position(|item| *item == id).unwrap();
        assert_eq!(canonical[slot - 1], ContextMenuItemId::OrganizeFiles);
        assert_eq!(canonical[slot + 1], ContextMenuItemId::Flipbook);
        let old: Vec<_> = canonical
            .iter()
            .copied()
            .filter(|item| *item != id)
            .collect();
        let mut reversed = old.clone();
        reversed.reverse();
        let mut layouts = vec![ContextMenuLayoutSettings::default()];
        for saved in [old, reversed] {
            let mut layout = ContextMenuLayoutSettings::default();
            layout.set_order(ContextMenuParentId::Root, &saved);
            let resolved = layout.resolved_order(ContextMenuParentId::Root);
            assert_eq!(resolved[slot], id);
            assert_eq!(
                resolved
                    .into_iter()
                    .filter(|item| *item != id)
                    .collect::<Vec<_>>(),
                saved
            );
            layouts.push(layout);
        }
        for layout in layouts {
            for scenario in ContextMenuPreviewScenario::ALL {
                let mut case = scenario.input(layout.clone());
                let shown = build_context_menu(&case);
                let offered = case.surface == ContextMenuSurface::Grid
                    && !case.is_folder_context
                    && case.combine_target_count > 0;
                assert_eq!(
                    root_layout_ids(&shown).contains(&id),
                    offered,
                    "{scenario:?}"
                );
                case.layout.set_visible(id, false);
                let hidden = build_context_menu(&case);
                let without_combine = normalize_menu(
                    shown
                        .into_iter()
                        .filter(|node| {
                            !matches!(
                                node,
                                MenuNode::Item {
                                    command: MenuCommand::CombineSelection,
                                    ..
                                }
                            )
                        })
                        .collect(),
                );
                assert_eq!(
                    hidden, without_combine,
                    "{scenario:?}: existing sections and dynamic groups"
                );
            }
        }
        for scenario in [
            ContextMenuPreviewScenario::GridImage,
            ContextMenuPreviewScenario::GridCheckedRealFiles,
            ContextMenuPreviewScenario::GridPdfPage,
        ] {
            let case = scenario.input(ContextMenuLayoutSettings::default());
            let ids = root_layout_ids(&build_context_menu(&case));
            let organize = ids
                .iter()
                .position(|item| *item == ContextMenuItemId::OrganizeFiles)
                .unwrap();
            assert_eq!(ids[organize + 1], id);
            let caption_offset = 4
                + usize::from(case.combine_reopen_visible)
                + usize::from(case.loop_anim_reopen_visible);
            assert_eq!(
                ids[organize + caption_offset],
                ContextMenuItemId::CreateAiCaptions
            );
        }
        let background = ContextMenuPreviewScenario::GridFolderBackground
            .input(ContextMenuLayoutSettings::default());
        let ids = root_layout_ids(&build_context_menu(&background));
        assert_eq!(ids[0], ContextMenuItemId::CreateAiCaptions);
        assert!(!ids.contains(&id));
        let mut custom = canonical;
        custom.remove(slot);
        custom.insert(0, id);
        let mut case =
            ContextMenuPreviewScenario::GridImage.input(ContextMenuLayoutSettings::default());
        case.layout.set_order(ContextMenuParentId::Root, &custom);
        assert_eq!(root_layout_ids(&build_context_menu(&case))[0], id);
    }

    #[test]
    fn script_slot_menu_contains_only_named_slots_and_keeps_slot_numbers() {
        let mut nodes = vec![item(MenuCommand::CopyPath, "既存の操作")];
        append_script_slot_menu(
            &mut nodes,
            [
                (1, "最初の操作".into()),
                (2, "".into()),
                (9, "末尾へ".into()),
            ],
        );
        assert_eq!(nodes[0], item(MenuCommand::CopyPath, "既存の操作"));
        assert_eq!(nodes[1], MenuNode::Separator);
        assert_eq!(
            nodes[2],
            MenuNode::Submenu {
                label: "スクリプト".into(),
                children: vec![
                    item(MenuCommand::ScriptSlot(1), "スクリプト操作 1: 最初の操作"),
                    item(MenuCommand::ScriptSlot(9), "スクリプト操作 9: 末尾へ"),
                ],
            }
        );
        assert!(ContextMenuItemId::from_command(&MenuCommand::ScriptSlot(9)).is_none());

        let before = nodes.clone();
        append_script_slot_menu(&mut nodes, [(3, "  ".into())]);
        assert_eq!(nodes, before);
        let mut empty = Vec::new();
        append_script_slot_menu(&mut empty, []);
        assert!(empty.is_empty());
    }

    #[test]
    fn context_menu_musicvideo_only_single_real_audio_on_both_surfaces() {
        for surface in [ContextMenuSurface::Grid, ContextMenuSurface::Fullscreen] {
            for kind in [
                ContextMenuItemKind::Audio,
                ContextMenuItemKind::Image,
                ContextMenuItemKind::Video,
                ContextMenuItemKind::Folder,
                ContextMenuItemKind::ZipFile,
                ContextMenuItemKind::PdfFile,
                ContextMenuItemKind::ConvertibleArchive,
                ContextMenuItemKind::ZipImage,
                ContextMenuItemKind::PdfPage,
                ContextMenuItemKind::Stack,
                ContextMenuItemKind::ZipDir,
                ContextMenuItemKind::SearchContainer,
                ContextMenuItemKind::CollectionPlaceholder,
            ] {
                for (checked, folder) in [(false, false), (true, false), (false, true)] {
                    let mut input = input(kind, surface);
                    input.has_checked = checked;
                    input.checked_count = if checked { 2 } else { 0 };
                    input.is_folder_context = folder;
                    let state =
                        command_state(&build_context_menu(&input), MenuCommand::CreateMusicVideo);
                    assert_eq!(
                        state.is_some(),
                        kind == ContextMenuItemKind::Audio && !checked && !folder,
                        "{surface:?} {kind:?} checked={checked} folder={folder}"
                    );
                    if let Some((label, enabled, reason)) = state {
                        assert_eq!(label, "音楽ビデオを作成");
                        assert!(enabled);
                        assert!(reason.is_none());
                    }
                }
            }
        }
    }

    #[test]
    fn context_menu_musicvideo_saved_order_and_hidden_preserve_existing_items() {
        let id = ContextMenuItemId::CreateMusicVideo;
        assert_eq!(
            ContextMenuItemId::parse_stable_name("CreateMusicVideo"),
            Some(id)
        );
        assert_eq!(id.label(), "音楽ビデオを作成");
        assert_eq!(id.parent(), ContextMenuParentId::Root);
        let canonical = ContextMenuLayoutSettings::canonical_order(ContextMenuParentId::Root);
        let old: Vec<_> = canonical
            .iter()
            .copied()
            .filter(|item| *item != id)
            .collect();
        let mut trash_first = old.clone();
        trash_first.retain(|item| *item != ContextMenuItemId::MoveToRecycleBin);
        trash_first.insert(0, ContextMenuItemId::MoveToRecycleBin);
        let mut reversed = old.clone();
        reversed.reverse();
        let mut orders = vec![trash_first, old.clone(), reversed];
        for index in 0..old.len() {
            for front in [true, false] {
                let mut order = old.clone();
                let item = order.remove(index);
                if front {
                    order.insert(0, item);
                } else {
                    order.push(item);
                }
                if !orders.contains(&order) {
                    orders.push(order);
                }
            }
        }
        for old_order in orders {
            let mut layout = ContextMenuLayoutSettings::default();
            layout.set_order(ContextMenuParentId::Root, &old_order);
            let resolved = layout.resolved_order(ContextMenuParentId::Root);
            assert_eq!(
                resolved
                    .iter()
                    .copied()
                    .filter(|item| *item != id)
                    .collect::<Vec<_>>(),
                old_order
            );
            assert_eq!(
                resolved.iter().position(|item| *item == id),
                canonical.iter().position(|item| *item == id)
            );
            for surface in [ContextMenuSurface::Grid, ContextMenuSurface::Fullscreen] {
                for visibility in 0..3 {
                    let mut input = input(ContextMenuItemKind::Audio, surface);
                    input.has_explorer_folder = true;
                    input.pin = Some(ContextMenuActionState {
                        label: "existing pin".into(),
                        enabled: true,
                        disabled_reason: None,
                    });
                    input.external_tools = vec![
                        ExternalToolMenuEntry {
                            tool_id: ExternalToolId(7),
                            label: "existing tool".into(),
                            enabled: true,
                            disabled_reason: None,
                        },
                        ExternalToolMenuEntry {
                            tool_id: ExternalToolId(8),
                            label: "existing disabled tool".into(),
                            enabled: false,
                            disabled_reason: Some("existing reason".into()),
                        },
                    ];
                    input.associated_apps = vec![
                        AssociatedAppMenuEntry {
                            display_name: "recommended app".into(),
                            handler_id: "recommended".into(),
                            is_recommended: true,
                        },
                        AssociatedAppMenuEntry {
                            display_name: "other app".into(),
                            handler_id: "other".into(),
                            is_recommended: false,
                        },
                    ];
                    input.layout = layout.clone();
                    input
                        .layout
                        .set_visible(ContextMenuItemId::OpenFolderInExplorer, visibility != 0);
                    input.layout.set_visible(
                        ContextMenuItemId::ToggleRepresentativeThumb,
                        visibility == 2,
                    );
                    let shown = build_context_menu(&input);
                    assert!(command_state(&shown, MenuCommand::CreateMusicVideo).is_some());
                    input.layout.set_visible(id, false);
                    let hidden = build_context_menu(&input);
                    assert!(command_state(&hidden, MenuCommand::CreateMusicVideo).is_none());
                    let without_new = normalize_menu(
                        shown
                            .into_iter()
                            .filter(|node| {
                                !matches!(
                                    node,
                                    MenuNode::Item {
                                        command: MenuCommand::CreateMusicVideo,
                                        ..
                                    }
                                )
                            })
                            .collect(),
                    );
                    assert_eq!(
                        hidden, without_new,
                        "order={old_order:?}, surface={surface:?}, visibility={visibility}"
                    );
                    assert!(
                        command_state(&hidden, MenuCommand::ExternalTool(ExternalToolId(7)))
                            .is_some()
                    );
                }
            }
        }
    }

    fn input(kind: ContextMenuItemKind, surface: ContextMenuSurface) -> ContextMenuInput {
        ContextMenuInput {
            kind,
            surface,
            plane_view_copy: false,
            display_mirror: false,
            is_folder_context: false,
            has_checked: false,
            has_epub_target: false,
            checked_count: 0,
            checked_file_operation_selection: CheckedFileOperationSelection::Empty,
            can_use_folder_commands: false,
            combine_target_count: usize::from(matches!(
                kind,
                ContextMenuItemKind::Image
                    | ContextMenuItemKind::ZipImage
                    | ContextMenuItemKind::PdfPage
                    | ContextMenuItemKind::Stack
            )),
            flipbook_target_count: usize::from(matches!(
                kind,
                ContextMenuItemKind::Image
                    | ContextMenuItemKind::ZipImage
                    | ContextMenuItemKind::PdfPage
                    | ContextMenuItemKind::Stack
            )),
            loop_anim_disabled_reason: None,
            flipbook_disabled_reason: Some("2 枚以上選んでください".into()),
            combine_disabled_reason: (!matches!(
                kind,
                ContextMenuItemKind::Image
                    | ContextMenuItemKind::ZipImage
                    | ContextMenuItemKind::PdfPage
                    | ContextMenuItemKind::Stack
            ))
            .then(|| "選択の中に結合できる画像・ページがありません".into()),
            loop_anim_reopen_visible: false,
            loop_anim_reopen_disabled_reason: None,
            combine_reopen_visible: false,
            combine_reopen_disabled_reason: None,
            caption_creation_disabled_reason: (!matches!(
                kind,
                ContextMenuItemKind::Image
                    | ContextMenuItemKind::Folder
                    | ContextMenuItemKind::ZipFile
                    | ContextMenuItemKind::PdfFile
                    | ContextMenuItemKind::ConvertibleArchive
            ))
            .then(|| CAPTION_NO_TARGET_REASON.into()),
            caption_deletion_disabled_reason: (!matches!(
                kind,
                ContextMenuItemKind::Image
                    | ContextMenuItemKind::Folder
                    | ContextMenuItemKind::ZipFile
                    | ContextMenuItemKind::PdfFile
                    | ContextMenuItemKind::ConvertibleArchive
            ))
            .then(|| CAPTION_DELETE_NO_TARGET_REASON.into()),
            auto_tag_creation_disabled_reason: (!matches!(
                kind,
                ContextMenuItemKind::Image
                    | ContextMenuItemKind::Folder
                    | ContextMenuItemKind::ZipFile
                    | ContextMenuItemKind::PdfFile
                    | ContextMenuItemKind::ConvertibleArchive
            ))
            .then(|| AUTO_TAG_NO_TARGET_REASON.into()),
            auto_tag_deletion_disabled_reason: (!matches!(
                kind,
                ContextMenuItemKind::Image
                    | ContextMenuItemKind::Folder
                    | ContextMenuItemKind::ZipFile
                    | ContextMenuItemKind::PdfFile
                    | ContextMenuItemKind::ConvertibleArchive
            ))
            .then(|| AUTO_TAG_DELETE_NO_TARGET_REASON.into()),
            transcript_creation_disabled_reason: (!matches!(
                kind,
                ContextMenuItemKind::Video | ContextMenuItemKind::Audio
            ))
            .then(|| TRANSCRIPT_NO_TARGET_REASON.into()),
            transcript_deletion_disabled_reason: (!matches!(
                kind,
                ContextMenuItemKind::Video | ContextMenuItemKind::Audio
            ))
            .then(|| TRANSCRIPT_NO_TARGET_REASON.into()),
            can_paste_edit_bundle: false,
            has_explorer_folder: false,
            collection_reference: CollectionReferenceAvailability::NotCollectionRoot,
            collection_missing_removal: CollectionMissingRemovalAvailability::NotOffered,
            collection_jump: None,
            search_by_name: None,
            use_name_part: None,
            view: ContextMenuViewFlags::default(),
            pin: None,
            external_tools: Vec::new(),
            associated_apps: Vec::new(),
            // 既存の期待値と揃うよう、既定の割り当てを解決した結果を渡す。
            shortcuts: ContextMenuShortcutLabels {
                cut: (surface == ContextMenuSurface::Grid).then(|| "Ctrl+X".to_string()),
                copy: (surface == ContextMenuSurface::Grid).then(|| "Ctrl+C".to_string()),
                combine: None,
                flipbook: None,
                combine_reopen: None,
                organize: None,
                rotate_left: Some(
                    if kind == ContextMenuItemKind::Video
                        && surface == ContextMenuSurface::Fullscreen
                    {
                        "Shift+R"
                    } else {
                        "L"
                    }
                    .to_string(),
                ),
                rotate_right: Some("R".to_string()),
                display_mirror: None,
                deselect: Some("Ctrl+D".to_string()),
            },
            layout: ContextMenuLayoutSettings::default(),
        }
    }

    #[test]
    fn section1938_zipdir_offers_only_list_and_archives_offer_both_open_modes() {
        for kind in [
            ContextMenuItemKind::ZipDir,
            ContextMenuItemKind::ZipFile,
            ContextMenuItemKind::PdfFile,
            ContextMenuItemKind::ConvertibleArchive,
        ] {
            for surface in [ContextMenuSurface::Grid, ContextMenuSurface::Fullscreen] {
                let nodes = build_context_menu(&input(kind, surface));
                assert_eq!(
                    command_state(&nodes, MenuCommand::OpenContainerAsList).is_some(),
                    surface == ContextMenuSurface::Grid,
                );
                assert_eq!(
                    command_state(&nodes, MenuCommand::OpenContainerAsPage).is_some(),
                    surface == ContextMenuSurface::Grid && kind != ContextMenuItemKind::ZipDir,
                );
            }
        }
    }

    #[test]
    fn plane_copy_pdf_eligibility_is_limited_to_the_fullscreen_snapshot() {
        for kind in [
            ContextMenuItemKind::Image,
            ContextMenuItemKind::ZipImage,
            ContextMenuItemKind::PdfPage,
            ContextMenuItemKind::Video,
            ContextMenuItemKind::Stack,
        ] {
            for surface in [ContextMenuSurface::Grid, ContextMenuSurface::Fullscreen] {
                for plane_view_copy in [false, true] {
                    for checked in [false, true] {
                        let mut snapshot = input(kind, surface);
                        snapshot.plane_view_copy = plane_view_copy;
                        snapshot.has_checked = checked;
                        snapshot.checked_count = usize::from(checked);
                        let expected = !checked
                            && (matches!(
                                kind,
                                ContextMenuItemKind::Image | ContextMenuItemKind::ZipImage
                            ) || (kind == ContextMenuItemKind::PdfPage
                                && surface == ContextMenuSurface::Fullscreen
                                && plane_view_copy));
                        assert_eq!(
                            surface_item_copy_command(
                                kind,
                                checked,
                                surface,
                                plane_view_copy,
                                MenuCommand::CopyImageToClipboard
                            )
                            .is_some(),
                            expected
                        );
                        assert_eq!(
                            command_state(
                                &build_context_menu(&snapshot),
                                MenuCommand::CopyImageToClipboard
                            )
                            .is_some(),
                            expected
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn copy_action_eligibility_matches_the_menu_for_every_item_kind() {
        use ContextMenuItemKind::*;
        for kind in [
            Folder,
            Image,
            Video,
            Audio,
            ZipFile,
            PdfFile,
            ConvertibleArchive,
            ZipImage,
            PdfPage,
            Stack,
            ZipDir,
            SearchContainer,
            CollectionPlaceholder,
        ] {
            for surface in [ContextMenuSurface::Grid, ContextMenuSurface::Fullscreen] {
                for checked in [false, true] {
                    let mut snapshot = input(kind, surface);
                    snapshot.has_checked = checked;
                    snapshot.checked_count = usize::from(checked);
                    let nodes = build_context_menu(&snapshot);
                    for requested in [
                        MenuCommand::CopyFiles,
                        MenuCommand::CopyPath,
                        MenuCommand::CopyFileName,
                        MenuCommand::CopyImageToClipboard,
                        MenuCommand::CopyEditedImageToClipboard,
                    ] {
                        let resolved = item_copy_command(kind, checked, requested.clone());
                        if let Some(command) = resolved {
                            assert!(
                                command_state(&nodes, command.clone()).is_some(),
                                "{kind:?}/{surface:?}/checked={checked}: {command:?}"
                            );
                        } else {
                            assert!(
                                command_state(&nodes, requested.clone()).is_none(),
                                "{kind:?}/{surface:?}/checked={checked}: {requested:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn epub_grid_context_menu_has_pdf_conversion_submenu() {
        let mut epub = input(ContextMenuItemKind::PdfFile, ContextMenuSurface::Grid);
        epub.has_epub_target = true;
        let nodes = build_context_menu(&epub);
        assert!(nodes.iter().any(|node| matches!(node, MenuNode::Submenu { label, children } if label == "変換" && children.iter().any(|child| matches!(child, MenuNode::Item { command: MenuCommand::ConvertEpubToPdf, .. })))));
        epub.has_epub_target = false;
        assert!(
            !build_context_menu(&epub)
                .iter()
                .any(|node| matches!(node, MenuNode::Submenu { label, .. } if label == "変換"))
        );
    }

    fn labels(nodes: &[MenuNode]) -> Vec<String> {
        let mut out = Vec::new();
        fn visit(nodes: &[MenuNode], out: &mut Vec<String>) {
            for node in nodes {
                match node {
                    MenuNode::Item { label, .. } => out.push(label.clone()),
                    MenuNode::Submenu {
                        label, children, ..
                    } => {
                        out.push(label.clone());
                        visit(children, out);
                    }
                    MenuNode::Separator => {}
                }
            }
        }
        visit(nodes, &mut out);
        out
    }

    fn command_state(
        nodes: &[MenuNode],
        expected: MenuCommand,
    ) -> Option<(String, bool, Option<String>)> {
        for node in nodes {
            match node {
                MenuNode::Item {
                    command,
                    label,
                    enabled,
                    disabled_reason,
                } if *command == expected => {
                    return Some((label.clone(), *enabled, disabled_reason.clone()));
                }
                MenuNode::Submenu { children, .. } => {
                    if let Some(found) = command_state(children, expected.clone()) {
                        return Some(found);
                    }
                }
                _ => {}
            }
        }
        None
    }

    fn root_layout_ids(nodes: &[MenuNode]) -> Vec<ContextMenuItemId> {
        nodes
            .iter()
            .filter_map(|node| match node {
                MenuNode::Separator => None,
                _ => match menu_node_layout_id(node) {
                    LayoutUnitId::Configurable(item) => Some(item),
                    LayoutUnitId::Fixed(_) => None,
                },
            })
            .collect()
    }

    fn menu_shape(nodes: &[MenuNode]) -> Vec<String> {
        nodes
            .iter()
            .map(|node| match node {
                MenuNode::Separator => "|".to_string(),
                MenuNode::Item { command, .. } => ContextMenuItemId::from_command(command)
                    .map(|id| id.stable_name().to_string())
                    .unwrap_or_else(|| match command {
                        MenuCommand::ExternalTool(_) => "<external-tools>".to_string(),
                        MenuCommand::OpenWithAssociation { .. } => "<associated-apps>".to_string(),
                        _ => unreachable!(),
                    }),
                MenuNode::Submenu { children, .. } => {
                    format!("<open-with>[{}]", menu_shape(children).join(","))
                }
            })
            .collect()
    }

    #[test]
    fn preview_scenarios_cover_every_configurable_item_through_the_production_builder() {
        let layout = ContextMenuLayoutSettings::default();
        let uncovered: Vec<_> = ContextMenuItemId::ALL
            .iter()
            .copied()
            .filter(|item| {
                !ContextMenuPreviewScenario::ALL
                    .iter()
                    .copied()
                    .any(|scenario| {
                        !matches!(
                            context_menu_layout_preview(scenario, &layout).state(*item),
                            ContextMenuPreviewItemState::Unavailable
                        )
                    })
            })
            .collect();
        assert!(
            uncovered.is_empty(),
            "uncovered stable items: {uncovered:?}"
        );
    }

    fn ready_search_by_name() -> SearchByNameAvailability {
        SearchByNameAvailability {
            everything: Ok(()),
            metadata: Ok(()),
            local: Ok(()),
        }
    }

    #[test]
    fn use_name_part_preserves_admission_and_empty_name_reason() {
        let mut case = input(ContextMenuItemKind::Image, ContextMenuSurface::Grid);
        assert!(command_state(&build_context_menu(&case), MenuCommand::UseNamePart).is_none());
        case.use_name_part = Some(Ok(()));
        assert_eq!(
            command_state(&build_context_menu(&case), MenuCommand::UseNamePart),
            Some(("名前の一部を使う…".into(), true, None))
        );
        case.use_name_part = Some(Err("名前が空のため使えません"));
        assert_eq!(
            command_state(&build_context_menu(&case), MenuCommand::UseNamePart),
            Some((
                "名前の一部を使う…".into(),
                false,
                Some("名前が空のため使えません".into())
            ))
        );
        for exclusion in 0..3 {
            case.has_checked = exclusion == 0;
            case.is_folder_context = exclusion == 1;
            case.surface = if exclusion == 2 {
                ContextMenuSurface::Fullscreen
            } else {
                ContextMenuSurface::Grid
            };
            assert!(command_state(&build_context_menu(&case), MenuCommand::UseNamePart).is_none());
        }
    }

    #[test]
    fn use_name_part_has_stable_root_id_and_independent_layout() {
        let id = ContextMenuItemId::UseNamePart;
        assert_eq!(ContextMenuItemId::ALL.last(), Some(&id));
        assert_eq!(
            ContextMenuItemId::parse_stable_name("UseNamePart"),
            Some(id)
        );
        assert_eq!(id.parent(), ContextMenuParentId::Root);
        let mut case =
            ContextMenuPreviewScenario::GridImage.input(ContextMenuLayoutSettings::default());
        let ids = root_layout_ids(&build_context_menu(&case));
        let search_position = ids
            .iter()
            .position(|id| *id == ContextMenuItemId::SearchByName)
            .unwrap();
        assert_eq!(ids[search_position + 1], id);
        case.layout
            .set_visible(ContextMenuItemId::SearchByName, false);
        assert!(command_state(&build_context_menu(&case), MenuCommand::UseNamePart).is_some());
        let mut order = case.layout.resolved_order(ContextMenuParentId::Root);
        order.retain(|candidate| *candidate != id);
        order.insert(0, id);
        case.layout.set_order(ContextMenuParentId::Root, &order);
        assert_eq!(root_layout_ids(&build_context_menu(&case))[0], id);
        case.layout.set_visible(id, false);
        assert!(command_state(&build_context_menu(&case), MenuCommand::UseNamePart).is_none());
        assert_eq!(
            context_menu_layout_preview(ContextMenuPreviewScenario::GridImage, &case.layout)
                .state(id),
            ContextMenuPreviewItemState::Hidden
        );
    }

    #[test]
    fn use_name_part_legacy_saved_orders_preserve_existing_items_and_fixed_dynamic_groups() {
        let id = ContextMenuItemId::UseNamePart;
        let old: Vec<_> = ContextMenuLayoutSettings::canonical_order(ContextMenuParentId::Root)
            .into_iter()
            .filter(|item| *item != id)
            .collect();
        let mut reversed = old.clone();
        reversed.reverse();
        let mut trash_first = old.clone();
        trash_first.retain(|item| *item != ContextMenuItemId::MoveToRecycleBin);
        trash_first.insert(0, ContextMenuItemId::MoveToRecycleBin);
        for order in [old.clone(), reversed, trash_first] {
            for hide_old in [false, true] {
                let mut layout = ContextMenuLayoutSettings::default();
                layout.set_order(ContextMenuParentId::Root, &order);
                // Keep a genuinely old saved list; do not resolve and re-save the new ID.
                assert!(
                    !layout.order[0]
                        .items
                        .iter()
                        .any(|name| name == id.stable_name())
                );
                layout.set_visible(ContextMenuItemId::CopyFileName, !hide_old);
                layout.set_visible(ContextMenuItemId::ResetPageEdits, !hide_old);
                let mut case = ContextMenuPreviewScenario::GridImageWithDynamicApps.input(layout);
                assert!(!case.external_tools.is_empty() && !case.associated_apps.is_empty());
                case.use_name_part = None;
                let before = build_context_menu(&case);
                if order == old && !hide_old {
                    let search = before
                        .iter()
                        .position(|node| {
                            !matches!(node, MenuNode::Separator)
                                && menu_node_layout_id(node)
                                    == LayoutUnitId::Configurable(ContextMenuItemId::SearchByName)
                        })
                        .unwrap();
                    for fixed in [
                        ContextMenuFixedSlotId::ExternalTools,
                        ContextMenuFixedSlotId::OpenWithSubmenu,
                    ] {
                        let position = before
                            .iter()
                            .position(|node| {
                                !matches!(node, MenuNode::Separator)
                                    && menu_node_layout_id(node) == LayoutUnitId::Fixed(fixed)
                            })
                            .unwrap();
                        assert!(position < search, "legacy name search follows {fixed:?}");
                    }
                }
                for show_new in [true, false] {
                    case.use_name_part = Some(Ok(()));
                    case.layout.set_visible(id, show_new);
                    let after = build_context_menu(&case);
                    assert_eq!(
                        command_state(&after, MenuCommand::UseNamePart).is_some(),
                        show_new
                    );
                    let without_new = normalize_menu(
                        after
                            .into_iter()
                            .filter(|node| {
                                !matches!(
                                    node,
                                    MenuNode::Item {
                                        command: MenuCommand::UseNamePart,
                                        ..
                                    }
                                )
                            })
                            .collect(),
                    );
                    // Compare the entire tree: static order, dynamic-slot positions,
                    // association children, separators, availability and reasons.
                    assert_eq!(
                        without_new, before,
                        "order={order:?}, hide_old={hide_old}, show_new={show_new}"
                    );
                }
            }
        }
    }

    #[test]
    fn use_name_part_preview_offers_only_supported_single_grid_items() {
        for scenario in ContextMenuPreviewScenario::ALL {
            let expected = matches!(
                scenario,
                ContextMenuPreviewScenario::GridImage
                    | ContextMenuPreviewScenario::GridImageWithDynamicApps
                    | ContextMenuPreviewScenario::GridSearchImage
                    | ContextMenuPreviewScenario::GridCollectionItem
                    | ContextMenuPreviewScenario::GridAudio
            );
            let case = scenario.input(ContextMenuLayoutSettings::default());
            assert_eq!(
                command_state(&build_context_menu(&case), MenuCommand::UseNamePart).is_some(),
                expected,
                "{scenario:?}"
            );
        }
    }

    #[test]
    fn search_by_name_uses_the_admitted_snapshot_only_for_single_grid_items() {
        let commands = [
            MenuCommand::SearchByNameEverything,
            MenuCommand::SearchByNameMetadata,
            MenuCommand::SearchByNameLocal,
        ];
        for kind in [
            ContextMenuItemKind::Folder,
            ContextMenuItemKind::Image,
            ContextMenuItemKind::Video,
            ContextMenuItemKind::Audio,
            ContextMenuItemKind::ZipFile,
            ContextMenuItemKind::PdfFile,
            ContextMenuItemKind::ConvertibleArchive,
            ContextMenuItemKind::ZipImage,
            ContextMenuItemKind::ZipDir,
            ContextMenuItemKind::SearchContainer,
        ] {
            let mut case = input(kind, ContextMenuSurface::Grid);
            case.search_by_name = Some(ready_search_by_name());
            let nodes = build_context_menu(&case);
            for command in &commands {
                assert!(
                    command_state(&nodes, command.clone()).unwrap().1,
                    "{kind:?}"
                );
            }
            assert!(root_layout_ids(&nodes).contains(&ContextMenuItemId::SearchByName));
        }

        // App owns kind/context admission. Rejected kinds arrive without a snapshot.
        for kind in [
            ContextMenuItemKind::PdfPage,
            ContextMenuItemKind::Stack,
            ContextMenuItemKind::CollectionPlaceholder,
        ] {
            let nodes = build_context_menu(&input(kind, ContextMenuSurface::Grid));
            assert!(command_state(&nodes, commands[0].clone()).is_none());
        }
        let mut case = input(ContextMenuItemKind::Image, ContextMenuSurface::Grid);
        for excluded in 0..4 {
            case.search_by_name = Some(ready_search_by_name());
            case.has_checked = excluded == 0;
            case.is_folder_context = excluded == 1;
            case.surface = if excluded == 2 {
                ContextMenuSurface::Fullscreen
            } else {
                ContextMenuSurface::Grid
            };
            if excluded == 3 {
                case.search_by_name = None;
            }
            let nodes = build_context_menu(&case);
            for command in &commands {
                assert!(command_state(&nodes, command.clone()).is_none());
            }
        }
    }

    #[test]
    fn search_by_name_preserves_each_destination_disabled_reason() {
        let mut case = input(ContextMenuItemKind::Image, ContextMenuSurface::Grid);
        case.search_by_name = Some(SearchByNameAvailability {
            everything: Err("Everything を利用できません"),
            metadata: Ok(()),
            local: Err("検索結果では使えません"),
        });
        let nodes = build_context_menu(&case);
        assert_eq!(
            command_state(&nodes, MenuCommand::SearchByNameEverything),
            Some((
                "Everything で探す".into(),
                false,
                Some("Everything を利用できません".into())
            ))
        );
        assert_eq!(
            command_state(&nodes, MenuCommand::SearchByNameMetadata),
            Some(("アイテム検索で探す".into(), true, None))
        );
        assert_eq!(
            command_state(&nodes, MenuCommand::SearchByNameLocal),
            Some((
                "この場所で絞り込む".into(),
                false,
                Some("検索結果では使えません".into())
            ))
        );
        case.search_by_name = Some(SearchByNameAvailability {
            everything: Err("検索に使える名前がありません"),
            metadata: Err("検索に使える名前がありません"),
            local: Err("検索に使える名前がありません"),
        });
        let nodes = build_context_menu(&case);
        for command in [
            MenuCommand::SearchByNameEverything,
            MenuCommand::SearchByNameMetadata,
            MenuCommand::SearchByNameLocal,
        ] {
            let (_, enabled, reason) = command_state(&nodes, command).unwrap();
            assert!(!enabled);
            assert_eq!(reason.as_deref(), Some("検索に使える名前がありません"));
        }
    }

    #[test]
    fn search_by_name_parent_and_children_have_independent_layout_and_preview() {
        use ContextMenuItemId::{
            SearchByName, SearchByNameEverything, SearchByNameLocal, SearchByNameMetadata,
        };
        let mut case =
            ContextMenuPreviewScenario::GridImage.input(ContextMenuLayoutSettings::default());
        assert_eq!(SearchByName.parent(), ContextMenuParentId::Root);
        for id in [
            SearchByNameEverything,
            SearchByNameMetadata,
            SearchByNameLocal,
        ] {
            assert_eq!(id.parent(), ContextMenuParentId::SearchByName);
            assert_eq!(
                ContextMenuItemId::parse_stable_name(id.stable_name()),
                Some(id)
            );
        }
        assert_eq!(
            ContextMenuParentId::parse_stable_name("SearchByName"),
            Some(ContextMenuParentId::SearchByName)
        );
        let root_ids = root_layout_ids(&build_context_menu(&case));
        assert_eq!(
            root_ids.iter().position(|id| *id == SearchByName),
            root_ids
                .iter()
                .position(|id| *id == ContextMenuItemId::PasteEditBundle)
                .map(|position| position + 1)
        );
        case.layout.set_order(
            ContextMenuParentId::SearchByName,
            &[
                SearchByNameLocal,
                SearchByNameEverything,
                SearchByNameMetadata,
            ],
        );
        case.layout
            .set_separator_before(SearchByNameEverything, ContextMenuSeparatorBefore::Present);
        let mut root_order = case.layout.resolved_order(ContextMenuParentId::Root);
        root_order.retain(|id| *id != SearchByName);
        root_order.insert(0, SearchByName);
        case.layout
            .set_order(ContextMenuParentId::Root, &root_order);
        let nodes = build_context_menu(&case);
        assert_eq!(root_layout_ids(&nodes)[0], SearchByName);
        let MenuNode::Submenu { children, .. } = &nodes[0] else {
            panic!("search submenu moves as its own configurable root item");
        };
        assert_eq!(
            menu_shape(children),
            [
                "SearchByNameLocal",
                "|",
                "SearchByNameEverything",
                "SearchByNameMetadata"
            ]
        );
        let preview =
            context_menu_layout_preview(ContextMenuPreviewScenario::GridImage, &case.layout);
        assert_eq!(
            preview.state(SearchByName),
            ContextMenuPreviewItemState::First
        );
        assert_eq!(
            preview.state(SearchByNameLocal),
            ContextMenuPreviewItemState::First
        );
        assert_eq!(
            preview.state(SearchByNameEverything),
            ContextMenuPreviewItemState::Available {
                separator_before: true
            }
        );
        case.layout.set_visible(SearchByName, false);
        let preview =
            context_menu_layout_preview(ContextMenuPreviewScenario::GridImage, &case.layout);
        for id in [
            SearchByName,
            SearchByNameEverything,
            SearchByNameMetadata,
            SearchByNameLocal,
        ] {
            assert_eq!(preview.state(id), ContextMenuPreviewItemState::Hidden);
        }
        assert!(
            command_state(&build_context_menu(&case), MenuCommand::SearchByNameLocal).is_none()
        );
        case.layout.set_visible(SearchByName, true);
        for id in [
            SearchByNameEverything,
            SearchByNameMetadata,
            SearchByNameLocal,
        ] {
            case.layout.set_visible(id, false);
        }
        let preview =
            context_menu_layout_preview(ContextMenuPreviewScenario::GridImage, &case.layout);
        assert_eq!(
            preview.state(SearchByName),
            ContextMenuPreviewItemState::Hidden
        );
        assert!(!root_layout_ids(&build_context_menu(&case)).contains(&SearchByName));
        case.layout.set_visible(SearchByNameLocal, true);
        assert!(
            command_state(&build_context_menu(&case), MenuCommand::SearchByNameLocal).is_some()
        );
    }

    #[test]
    fn preview_distinguishes_file_background_search_history_and_dynamic_app_conditions() {
        let layout = ContextMenuLayoutSettings::default();
        let image_preview =
            context_menu_layout_preview(ContextMenuPreviewScenario::GridImage, &layout);
        assert_eq!(
            image_preview.state(ContextMenuItemId::NewFolder),
            ContextMenuPreviewItemState::Unavailable
        );
        assert_eq!(
            image_preview.available_scenarios(ContextMenuItemId::NewFolder),
            &[ContextMenuPreviewScenario::GridFolderBackground],
            "an unavailable row names the exact production-builder scene where it appears"
        );
        assert!(!matches!(
            context_menu_layout_preview(ContextMenuPreviewScenario::GridFolderBackground, &layout)
                .state(ContextMenuItemId::NewFolder),
            ContextMenuPreviewItemState::Unavailable
        ));
        assert!(!matches!(
            context_menu_layout_preview(ContextMenuPreviewScenario::GridSearchImage, &layout)
                .state(ContextMenuItemId::JumpToFolder),
            ContextMenuPreviewItemState::Unavailable
        ));
        assert!(!matches!(
            context_menu_layout_preview(ContextMenuPreviewScenario::GridZipReadingHistory, &layout)
                .state(ContextMenuItemId::RemoveReadingHistory),
            ContextMenuPreviewItemState::Unavailable
        ));
        assert_eq!(
            context_menu_layout_preview(ContextMenuPreviewScenario::GridImage, &layout)
                .state(ContextMenuItemId::OpenExternalToolSettings),
            ContextMenuPreviewItemState::First
        );
        assert_eq!(
            context_menu_layout_preview(
                ContextMenuPreviewScenario::GridImageWithDynamicApps,
                &layout
            )
            .state(ContextMenuItemId::OpenExternalToolSettings),
            ContextMenuPreviewItemState::Available {
                separator_before: true
            }
        );
    }

    #[test]
    fn preview_marks_hidden_and_normalized_leading_items_without_mutating_settings() {
        let mut layout = ContextMenuLayoutSettings::default();
        layout.set_separator_before(
            ContextMenuItemId::CutFiles,
            ContextMenuSeparatorBefore::Present,
        );
        let before = layout.clone();
        assert_eq!(
            context_menu_layout_preview(ContextMenuPreviewScenario::GridImage, &layout)
                .state(ContextMenuItemId::CutFiles),
            ContextMenuPreviewItemState::First,
            "a requested leading separator is normalized away"
        );
        assert_eq!(layout, before, "preview must be read-only");

        layout.set_visible(ContextMenuItemId::CopyFiles, false);
        let preview = context_menu_layout_preview(ContextMenuPreviewScenario::GridImage, &layout);
        assert_eq!(
            preview.state(ContextMenuItemId::CopyFiles),
            ContextMenuPreviewItemState::Hidden
        );
        assert!(
            preview
                .available_scenarios(ContextMenuItemId::CopyFiles)
                .contains(&ContextMenuPreviewScenario::GridImage),
            "hidden rows keep capability-derived scene guidance"
        );
    }

    /// キー併記は snapshot が渡した**実際の割り当て**をそのまま出す。
    ///
    /// 既定キーをモデル内へ書いていたので、操作カスタマイズで割り当てを変えても
    /// native / egui の両メニューに以前のキーが出ていた (F16)。
    #[test]
    fn the_menu_shows_the_key_that_is_actually_assigned() {
        let mut input = input(ContextMenuItemKind::Image, ContextMenuSurface::Grid);
        input.has_checked = true;
        input.checked_count = 2;
        input.checked_file_operation_selection = CheckedFileOperationSelection::RealOnly;
        input.shortcuts = ContextMenuShortcutLabels {
            cut: Some("Alt+X".to_string()),
            copy: Some("Alt+C".to_string()),
            combine: None,
            flipbook: None,
            combine_reopen: None,
            organize: None,
            rotate_left: Some("Shift+F1".to_string()),
            rotate_right: Some("Shift+F2".to_string()),
            display_mirror: None,
            deselect: Some("Alt+Q".to_string()),
        };

        let shown = labels(&build_context_menu(&input));

        assert!(
            shown.contains(&"左に回転 (Shift+F1)".to_string()),
            "{shown:?}"
        );
        assert!(
            shown.contains(&"右に回転 (Shift+F2)".to_string()),
            "{shown:?}"
        );
        assert!(shown.contains(&"選択解除 (Alt+Q)".to_string()), "{shown:?}");
        assert!(
            shown.contains(&"切り取り [2件] (Alt+X)".to_string()),
            "{shown:?}"
        );
        assert!(
            shown.contains(&"コピー [2件] (Alt+C)".to_string()),
            "{shown:?}"
        );
        assert!(
            !shown.iter().any(|label| label.contains("(L)")
                || label.contains("(R)")
                || label.contains("(Ctrl+D)")),
            "既定キーが残っている: {shown:?}"
        );
    }

    /// 割り当てを解除したら、括弧ごと出さない (存在しないキーを案内しない)。
    #[test]
    fn the_menu_drops_the_suffix_when_the_action_has_no_key() {
        let mut input = input(ContextMenuItemKind::Image, ContextMenuSurface::Grid);
        input.has_checked = true;
        input.checked_count = 2;
        input.checked_file_operation_selection = CheckedFileOperationSelection::RealOnly;
        input.shortcuts = ContextMenuShortcutLabels::default();

        let shown = labels(&build_context_menu(&input));

        assert!(shown.contains(&"左に回転".to_string()), "{shown:?}");
        assert!(shown.contains(&"右に回転".to_string()), "{shown:?}");
        assert!(shown.contains(&"選択解除".to_string()), "{shown:?}");
        assert!(shown.contains(&"切り取り [2件]".to_string()), "{shown:?}");
        assert!(shown.contains(&"コピー [2件]".to_string()), "{shown:?}");
    }

    fn assert_labels(input: ContextMenuInput, expected: &[&str]) {
        assert_eq!(
            labels(&build_context_menu(&input)),
            expected
                .iter()
                .map(|label| (*label).to_string())
                .collect::<Vec<_>>(),
            "kind={:?}, surface={:?}, checked={}",
            input.kind,
            input.surface,
            input.has_checked
        );
    }

    #[test]
    fn every_grid_item_kind_has_a_stable_single_item_label_set() {
        let cases = [
            (
                ContextMenuItemKind::Image,
                &[
                    "切り取り (Ctrl+X)",
                    "コピー (Ctrl+C)",
                    "ファイル整理先…",
                    "画像を結合...",
                    "パラパラ再生...",
                    "ループアニメーションを作る...",
                    "AI 説明文を作る",
                    "AI 説明文を削除",
                    "AI でタグを付ける",
                    "AI が付けたタグを消す",
                    "文字起こしを作る",
                    "文字起こしを削除",
                    "名前の変更…",
                    "パスをコピー",
                    "ファイル名をコピー",
                    "画像をクリップボードにコピー",
                    "編集を反映した画像をコピー",
                    "付箋にする",
                    "編集内容をコピー",
                    "編集内容を貼り付け",
                    "編集内容をリセット…",
                    "左に回転 (L)",
                    "右に回転 (R)",
                    "アプリケーションで開く…",
                    "外部ツールの設定…",
                    "ゴミ箱へ移動 (タグ・評価も整理)",
                ][..],
            ),
            (
                ContextMenuItemKind::Video,
                &[
                    "切り取り (Ctrl+X)",
                    "コピー (Ctrl+C)",
                    "ファイル整理先…",
                    "ループアニメーションを作る...",
                    "AI 説明文を作る",
                    "AI 説明文を削除",
                    "AI でタグを付ける",
                    "AI が付けたタグを消す",
                    "文字起こしを作る",
                    "文字起こしを削除",
                    "名前の変更…",
                    "パスをコピー",
                    "ファイル名をコピー",
                    "左に回転 (L)",
                    "右に回転 (R)",
                    "アプリケーションで開く…",
                    "外部ツールの設定…",
                    "ゴミ箱へ移動 (タグ・評価も整理)",
                ][..],
            ),
            (
                ContextMenuItemKind::Audio,
                &[
                    "切り取り (Ctrl+X)",
                    "コピー (Ctrl+C)",
                    "ファイル整理先…",
                    "ループアニメーションを作る...",
                    "AI 説明文を作る",
                    "AI 説明文を削除",
                    "AI でタグを付ける",
                    "AI が付けたタグを消す",
                    "文字起こしを作る",
                    "文字起こしを削除",
                    "名前の変更…",
                    "パスをコピー",
                    "ファイル名をコピー",
                    "左に回転 (L)",
                    "右に回転 (R)",
                    "アプリケーションで開く…",
                    "外部ツールの設定…",
                    "ゴミ箱へ移動 (タグ・評価も整理)",
                    "音楽ビデオを作成",
                ][..],
            ),
            (
                ContextMenuItemKind::Folder,
                &[
                    "切り取り (Ctrl+X)",
                    "コピー (Ctrl+C)",
                    "ファイル整理先…",
                    "ループアニメーションを作る...",
                    "AI 説明文を作る",
                    "AI 説明文を削除",
                    "AI でタグを付ける",
                    "AI が付けたタグを消す",
                    "文字起こしを作る",
                    "文字起こしを削除",
                    "名前の変更…",
                    "パスをコピー",
                    "ファイル名をコピー",
                    "ZIP に変換…",
                    "ゴミ箱へ移動 (タグ・評価も整理)",
                ][..],
            ),
            (
                ContextMenuItemKind::ZipFile,
                &[
                    "切り取り (Ctrl+X)",
                    "コピー (Ctrl+C)",
                    "ファイル整理先…",
                    "ループアニメーションを作る...",
                    "AI 説明文を作る",
                    "AI 説明文を削除",
                    "AI でタグを付ける",
                    "AI が付けたタグを消す",
                    "文字起こしを作る",
                    "文字起こしを削除",
                    "名前の変更…",
                    "パスをコピー",
                    "ファイル名をコピー",
                    "ページを開く",
                    "一覧を開く",
                    "アプリケーションで開く…",
                    "外部ツールの設定…",
                    "ゴミ箱へ移動 (タグ・評価も整理)",
                ][..],
            ),
            (
                ContextMenuItemKind::PdfFile,
                &[
                    "切り取り (Ctrl+X)",
                    "コピー (Ctrl+C)",
                    "ファイル整理先…",
                    "ループアニメーションを作る...",
                    "AI 説明文を作る",
                    "AI 説明文を削除",
                    "AI でタグを付ける",
                    "AI が付けたタグを消す",
                    "文字起こしを作る",
                    "文字起こしを削除",
                    "名前の変更…",
                    "パスをコピー",
                    "ファイル名をコピー",
                    "ページを開く",
                    "一覧を開く",
                    "アプリケーションで開く…",
                    "外部ツールの設定…",
                    "ゴミ箱へ移動 (タグ・評価も整理)",
                ][..],
            ),
            (
                ContextMenuItemKind::ConvertibleArchive,
                &[
                    "切り取り (Ctrl+X)",
                    "コピー (Ctrl+C)",
                    "ファイル整理先…",
                    "ループアニメーションを作る...",
                    "AI 説明文を作る",
                    "AI 説明文を削除",
                    "AI でタグを付ける",
                    "AI が付けたタグを消す",
                    "文字起こしを作る",
                    "文字起こしを削除",
                    "名前の変更…",
                    "パスをコピー",
                    "ファイル名をコピー",
                    "ページを開く",
                    "一覧を開く",
                    "アプリケーションで開く…",
                    "外部ツールの設定…",
                    "ゴミ箱へ移動 (タグ・評価も整理)",
                ][..],
            ),
            (
                ContextMenuItemKind::ZipImage,
                &[
                    "ファイル整理先…",
                    "画像を結合...",
                    "パラパラ再生...",
                    "ループアニメーションを作る...",
                    "AI 説明文を作る",
                    "AI 説明文を削除",
                    "AI でタグを付ける",
                    "AI が付けたタグを消す",
                    "文字起こしを作る",
                    "文字起こしを削除",
                    "パスをコピー",
                    "ファイル名をコピー",
                    "画像をクリップボードにコピー",
                    "編集を反映した画像をコピー",
                    "付箋にする",
                    "編集内容をコピー",
                    "編集内容を貼り付け",
                    "編集内容をリセット…",
                    "左に回転 (L)",
                    "右に回転 (R)",
                    "アプリケーションで開く…",
                    "外部ツールの設定…",
                ][..],
            ),
            (
                ContextMenuItemKind::PdfPage,
                &[
                    "ファイル整理先…",
                    "画像を結合...",
                    "パラパラ再生...",
                    "ループアニメーションを作る...",
                    "AI 説明文を作る",
                    "AI 説明文を削除",
                    "AI でタグを付ける",
                    "AI が付けたタグを消す",
                    "文字起こしを作る",
                    "文字起こしを削除",
                    "パスをコピー",
                    "ページ名をコピー",
                    "編集を反映した画像をコピー",
                    "付箋にする",
                    "編集内容をコピー",
                    "編集内容を貼り付け",
                    "編集内容をリセット…",
                    "左に回転 (L)",
                    "右に回転 (R)",
                    "アプリケーションで開く…",
                    "外部ツールの設定…",
                ][..],
            ),
            (
                ContextMenuItemKind::Stack,
                &[
                    "ファイル整理先…",
                    "画像を結合...",
                    "パラパラ再生...",
                    "ループアニメーションを作る...",
                    "AI 説明文を作る",
                    "AI 説明文を削除",
                    "AI でタグを付ける",
                    "AI が付けたタグを消す",
                    "文字起こしを作る",
                    "文字起こしを削除",
                    "代表画像のパスをコピー",
                    "アプリケーションで開く…",
                    "外部ツールの設定…",
                ][..],
            ),
            (
                ContextMenuItemKind::ZipDir,
                &[
                    "ファイル整理先…",
                    "ループアニメーションを作る...",
                    "AI 説明文を作る",
                    "AI 説明文を削除",
                    "AI でタグを付ける",
                    "AI が付けたタグを消す",
                    "文字起こしを作る",
                    "文字起こしを削除",
                    "パスをコピー",
                    "一覧を開く",
                ][..],
            ),
            (
                ContextMenuItemKind::SearchContainer,
                &[
                    "ファイル整理先…",
                    "ループアニメーションを作る...",
                    "AI 説明文を作る",
                    "AI 説明文を削除",
                    "AI でタグを付ける",
                    "AI が付けたタグを消す",
                    "文字起こしを作る",
                    "文字起こしを削除",
                    "パスをコピー",
                ][..],
            ),
        ];
        for (kind, expected) in cases {
            assert_labels(input(kind, ContextMenuSurface::Grid), expected);
        }
    }

    #[test]
    fn every_image_page_kind_has_a_stable_fullscreen_label_set() {
        for (kind, expected) in [
            (
                ContextMenuItemKind::Image,
                &[
                    "切り取り",
                    "コピー",
                    "名前の変更…",
                    "パスをコピー",
                    "ファイル名をコピー",
                    "画像をクリップボードにコピー",
                    "編集を反映した画像をコピー",
                    "付箋にする",
                    "編集内容をコピー",
                    "編集内容を貼り付け",
                    "編集内容をリセット…",
                    "左に回転 (L)",
                    "右に回転 (R)",
                    "左右反転して表示",
                    "アプリケーションで開く…",
                    "外部ツールの設定…",
                ][..],
            ),
            (
                ContextMenuItemKind::ZipImage,
                &[
                    "パスをコピー",
                    "ファイル名をコピー",
                    "画像をクリップボードにコピー",
                    "編集を反映した画像をコピー",
                    "付箋にする",
                    "編集内容をコピー",
                    "編集内容を貼り付け",
                    "編集内容をリセット…",
                    "左に回転 (L)",
                    "右に回転 (R)",
                    "左右反転して表示",
                    "アプリケーションで開く…",
                    "外部ツールの設定…",
                ][..],
            ),
            (
                ContextMenuItemKind::PdfPage,
                &[
                    "パスをコピー",
                    "ページ名をコピー",
                    "編集を反映した画像をコピー",
                    "付箋にする",
                    "編集内容をコピー",
                    "編集内容を貼り付け",
                    "編集内容をリセット…",
                    "左に回転 (L)",
                    "右に回転 (R)",
                    "左右反転して表示",
                    "アプリケーションで開く…",
                    "外部ツールの設定…",
                ][..],
            ),
            (
                ContextMenuItemKind::Video,
                &[
                    "切り取り",
                    "コピー",
                    "名前の変更…",
                    "パスをコピー",
                    "ファイル名をコピー",
                    "左に回転 (Shift+R)",
                    "右に回転 (R)",
                    "左右反転して表示",
                    "📌 現在のフレームを動画サムネに設定",
                    "アプリケーションで開く…",
                    "外部ツールの設定…",
                ][..],
            ),
        ] {
            assert_labels(input(kind, ContextMenuSurface::Fullscreen), expected);
        }
    }

    #[test]
    fn ref_board_place_entry_is_only_offered_for_single_images_on_each_surface() {
        for kind in [
            ContextMenuItemKind::Image,
            ContextMenuItemKind::ZipImage,
            ContextMenuItemKind::PdfPage,
            ContextMenuItemKind::Video,
            ContextMenuItemKind::Audio,
            ContextMenuItemKind::Folder,
            ContextMenuItemKind::ZipFile,
            ContextMenuItemKind::PdfFile,
            ContextMenuItemKind::ConvertibleArchive,
            ContextMenuItemKind::Stack,
            ContextMenuItemKind::ZipDir,
            ContextMenuItemKind::SearchContainer,
            ContextMenuItemKind::CollectionPlaceholder,
        ] {
            for surface in [ContextMenuSurface::Grid, ContextMenuSurface::Fullscreen] {
                for checked in [false, true] {
                    let mut case = input(kind, surface);
                    case.has_checked = checked;
                    case.checked_count = usize::from(checked);
                    let actual = labels(&build_context_menu(&case));
                    let expected = !checked
                        && matches!(
                            kind,
                            ContextMenuItemKind::Image
                                | ContextMenuItemKind::ZipImage
                                | ContextMenuItemKind::PdfPage
                        );
                    assert_eq!(
                        actual
                            .iter()
                            .filter(|label| label.as_str() == "付箋にする")
                            .count(),
                        usize::from(expected),
                        "{kind:?}/{surface:?}/checked={checked}"
                    );
                    if expected {
                        let copy = actual
                            .iter()
                            .position(|label| label == "編集を反映した画像をコピー")
                            .unwrap();
                        assert_eq!(actual[copy + 1], "付箋にする");
                    }
                }
            }
        }
    }

    #[test]
    fn surface_and_virtual_page_rotation_are_intentional() {
        let video_fs = labels(&build_context_menu(&input(
            ContextMenuItemKind::Video,
            ContextMenuSurface::Fullscreen,
        )));
        assert!(video_fs.contains(&"📌 現在のフレームを動画サムネに設定".to_string()));
        assert!(video_fs.contains(&"左に回転 (Shift+R)".to_string()));
        assert!(video_fs.contains(&"右に回転 (R)".to_string()));
        assert!(!video_fs.contains(&"左に回転 (L)".to_string()));

        for kind in [ContextMenuItemKind::ZipImage, ContextMenuItemKind::PdfPage] {
            for surface in [ContextMenuSurface::Grid, ContextMenuSurface::Fullscreen] {
                let actual = labels(&build_context_menu(&input(kind, surface)));
                assert!(actual.contains(&"左に回転 (L)".to_string()));
                assert!(actual.contains(&"右に回転 (R)".to_string()));
            }
        }
    }

    /// 貼り付け系は単一も一括も「コピー済みの編集内容があるか」だけで決まる。
    /// 片方だけ理由なしで灰色になると、なぜ押せないのかが入口ごとに変わる。
    #[test]
    fn both_paste_entries_share_one_reason_for_being_unavailable() {
        for (mut case, label) in [
            (
                input(ContextMenuItemKind::Image, ContextMenuSurface::Grid),
                "編集内容を貼り付け",
            ),
            (
                {
                    let mut checked = input(ContextMenuItemKind::Image, ContextMenuSurface::Grid);
                    checked.has_checked = true;
                    checked.checked_count = 3;
                    checked.checked_file_operation_selection =
                        CheckedFileOperationSelection::RealOnly;
                    checked
                },
                "編集内容をまとめて貼り付け [3件]",
            ),
        ] {
            case.can_paste_edit_bundle = false;
            let node = build_context_menu(&case)
                .into_iter()
                .find(|node| matches!(node, MenuNode::Item { label: found, .. } if found == label))
                .unwrap_or_else(|| panic!("{label} が出ていない"));
            let MenuNode::Item {
                enabled,
                disabled_reason,
                ..
            } = node
            else {
                panic!("{label} は Item のはず");
            };
            assert!(!enabled, "{label}: クリップボードが空なら押せない");
            assert_eq!(
                disabled_reason.as_deref(),
                Some("コピーされた編集内容がありません"),
                "{label}: 理由は入口によらず同じ"
            );
        }
    }

    /// リセットは単一 (カーソル) でもチェック複数でも同じ入口を通る。ページ編集を
    /// 持てない種別には出さない。
    #[test]
    fn reset_is_offered_for_page_items_on_both_surfaces_and_for_a_checked_set() {
        for kind in [
            ContextMenuItemKind::Image,
            ContextMenuItemKind::ZipImage,
            ContextMenuItemKind::PdfPage,
        ] {
            for surface in [ContextMenuSurface::Grid, ContextMenuSurface::Fullscreen] {
                assert!(
                    labels(&build_context_menu(&input(kind, surface)))
                        .contains(&"編集内容をリセット…".to_string()),
                    "kind={kind:?}, surface={surface:?}"
                );
            }
        }
        for kind in [
            ContextMenuItemKind::Video,
            ContextMenuItemKind::Audio,
            ContextMenuItemKind::Folder,
            ContextMenuItemKind::ZipFile,
            ContextMenuItemKind::PdfFile,
            ContextMenuItemKind::Stack,
        ] {
            assert!(
                !labels(&build_context_menu(&input(kind, ContextMenuSurface::Grid)))
                    .contains(&"編集内容をリセット…".to_string()),
                "kind={kind:?} はページ編集を持たない"
            );
        }

        let mut checked = input(ContextMenuItemKind::Image, ContextMenuSurface::Grid);
        checked.has_checked = true;
        checked.checked_count = 4;
        checked.checked_file_operation_selection = CheckedFileOperationSelection::RealOnly;
        assert!(
            labels(&build_context_menu(&checked))
                .contains(&"編集内容をリセット… [4件]".to_string())
        );
    }

    #[test]
    fn checked_virtual_mix_displays_the_full_selection_count() {
        let mut mixed = input(ContextMenuItemKind::ZipImage, ContextMenuSurface::Grid);
        mixed.has_checked = true;
        mixed.checked_count = 5;
        mixed.checked_file_operation_selection = CheckedFileOperationSelection::Mixed;
        assert_labels(
            mixed,
            &[
                "切り取り [5件] (Ctrl+X)",
                "コピー [5件] (Ctrl+C)",
                "ファイル整理先…",
                "画像を結合...",
                "パラパラ再生...",
                "ループアニメーションを作る...",
                "AI 説明文を作る",
                "AI 説明文を削除",
                "AI でタグを付ける",
                "AI が付けたタグを消す",
                "文字起こしを作る",
                "文字起こしを削除",
                "選択項目のパスをコピー [5件]",
                "左に回転 (L)",
                "右に回転 (R)",
                "編集内容をまとめて貼り付け [5件]",
                "編集内容をリセット… [5件]",
                "アプリケーションで開く…",
                "外部ツールの設定…",
                "ゴミ箱へ移動 (タグ・評価も整理) [5件]",
                "選択解除 (Ctrl+D)",
            ],
        );
    }

    #[test]
    fn real_single_items_offer_file_cut_and_copy_first_on_both_surfaces() {
        let real_kinds = [
            ContextMenuItemKind::Image,
            ContextMenuItemKind::Video,
            ContextMenuItemKind::Audio,
            ContextMenuItemKind::Folder,
            ContextMenuItemKind::ZipFile,
            ContextMenuItemKind::PdfFile,
            ContextMenuItemKind::ConvertibleArchive,
        ];
        for kind in real_kinds {
            for surface in [ContextMenuSurface::Grid, ContextMenuSurface::Fullscreen] {
                let nodes = build_context_menu(&input(kind, surface));
                let expected_labels = if surface == ContextMenuSurface::Grid {
                    ["切り取り (Ctrl+X)", "コピー (Ctrl+C)"]
                } else {
                    ["切り取り", "コピー"]
                };
                for (index, (command, label)) in [
                    (MenuCommand::CutFiles, expected_labels[0]),
                    (MenuCommand::CopyFiles, expected_labels[1]),
                ]
                .into_iter()
                .enumerate()
                {
                    assert_eq!(
                        nodes.get(index),
                        Some(&MenuNode::Item {
                            command,
                            label: label.to_string(),
                            enabled: true,
                            disabled_reason: None,
                        }),
                        "kind={kind:?}, surface={surface:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn checked_cut_and_copy_use_count_and_real_virtual_classification() {
        let mut real = input(ContextMenuItemKind::Image, ContextMenuSurface::Grid);
        real.has_checked = true;
        real.checked_count = 3;
        real.checked_file_operation_selection = CheckedFileOperationSelection::RealOnly;
        for (command, expected_label) in [
            (MenuCommand::CutFiles, "切り取り [3件] (Ctrl+X)"),
            (MenuCommand::CopyFiles, "コピー [3件] (Ctrl+C)"),
        ] {
            assert_eq!(
                command_state(&build_context_menu(&real), command),
                Some((expected_label.to_string(), true, None))
            );
        }

        let reason = checked_virtual_selection_message("コピー / カット");
        for selection in [
            CheckedFileOperationSelection::Mixed,
            CheckedFileOperationSelection::VirtualOnly,
        ] {
            let mut unavailable = real.clone();
            unavailable.checked_file_operation_selection = selection;
            for command in [MenuCommand::CutFiles, MenuCommand::CopyFiles] {
                let (_, enabled, disabled_reason) =
                    command_state(&build_context_menu(&unavailable), command).unwrap();
                assert!(!enabled, "selection={selection:?}");
                assert_eq!(disabled_reason.as_deref(), Some(reason.as_str()));
            }
        }
    }

    #[test]
    fn virtual_single_items_and_folder_background_hide_file_cut_and_copy() {
        for kind in [
            ContextMenuItemKind::ZipImage,
            ContextMenuItemKind::PdfPage,
            ContextMenuItemKind::ZipDir,
            ContextMenuItemKind::Stack,
            ContextMenuItemKind::SearchContainer,
        ] {
            let nodes = build_context_menu(&input(kind, ContextMenuSurface::Grid));
            assert!(command_state(&nodes, MenuCommand::CutFiles).is_none());
            assert!(command_state(&nodes, MenuCommand::CopyFiles).is_none());
        }

        let mut background = input(ContextMenuItemKind::Folder, ContextMenuSurface::Grid);
        background.is_folder_context = true;
        background.can_use_folder_commands = true;
        let nodes = build_context_menu(&background);
        assert!(command_state(&nodes, MenuCommand::CutFiles).is_none());
        assert!(command_state(&nodes, MenuCommand::CopyFiles).is_none());
        assert!(command_state(&nodes, MenuCommand::Paste).is_some());
    }

    #[test]
    fn view_flags_control_search_history_and_pin_entries() {
        let mut search = input(
            ContextMenuItemKind::SearchContainer,
            ContextMenuSurface::Grid,
        );
        search.view.mixed_folder_listing = true;
        assert!(labels(&build_context_menu(&search)).contains(&"フォルダに移動".to_string()));

        let mut history = input(ContextMenuItemKind::ZipFile, ContextMenuSurface::Grid);
        history.view.reading_history = true;
        let actual = labels(&build_context_menu(&history));
        assert!(actual.contains(&"この本のフォルダに移動".to_string()));
        assert!(actual.contains(&"履歴から削除".to_string()));

        let mut pin = input(ContextMenuItemKind::Image, ContextMenuSurface::Grid);
        pin.pin = Some(ContextMenuActionState {
            label: "📌 代表サムネに固定".to_string(),
            enabled: true,
            disabled_reason: None,
        });
        assert!(labels(&build_context_menu(&pin)).contains(&"📌 代表サムネに固定".to_string()));
        for excluded in ["search", "tag", "rating", "history"] {
            let mut excluded_pin = pin.clone();
            match excluded {
                "search" => excluded_pin.view.search = true,
                "tag" => excluded_pin.view.tag = true,
                "rating" => excluded_pin.view.rating = true,
                "history" => excluded_pin.view.reading_history = true,
                _ => unreachable!(),
            }
            assert!(
                !labels(&build_context_menu(&excluded_pin))
                    .contains(&"📌 代表サムネに固定".to_string()),
                "pin must be hidden in {excluded} view"
            );
        }
    }

    #[test]
    fn section1415_folder_jump_labels_by_listing_kind_and_surface() {
        use ContextMenuItemKind::*;
        use ContextMenuSurface::*;
        for listing in [
            "ordinary",
            "search",
            "rating",
            "history",
            "smart",
            "expansion",
            "collection",
            "compiled",
        ] {
            for kind in [
                Folder,
                Image,
                Video,
                Audio,
                ZipFile,
                PdfFile,
                ConvertibleArchive,
                SearchContainer,
                ZipImage,
                PdfPage,
                ZipDir,
                Stack,
                CollectionPlaceholder,
            ] {
                for surface in [Grid, Fullscreen] {
                    let mut snapshot = input(kind, surface);
                    snapshot.view.mixed_folder_listing = matches!(
                        listing,
                        "search" | "rating" | "history" | "smart" | "expansion"
                    );
                    snapshot.view.reading_history = listing == "history";
                    snapshot.view.rating = listing == "rating";
                    snapshot.view.search = listing == "search";
                    snapshot.view.compiled_book = listing == "compiled";
                    if listing == "collection" {
                        snapshot.collection_reference = CollectionReferenceAvailability::Ready;
                    }
                    let real = matches!(
                        kind,
                        Folder
                            | Image
                            | Video
                            | Audio
                            | ZipFile
                            | PdfFile
                            | ConvertibleArchive
                            | SearchContainer
                    );
                    let history_book = listing == "history"
                        && matches!(kind, Folder | ZipFile | PdfFile | ConvertibleArchive);
                    let expected = if history_book {
                        (surface == Grid).then_some("この本のフォルダに移動")
                    } else if listing == "collection"
                        && surface == Grid
                        && (real || kind == CollectionPlaceholder)
                        || listing == "compiled" && surface == Grid && matches!(kind, Image | Video)
                    {
                        Some("元の場所へ移動")
                    } else if snapshot.view.mixed_folder_listing && real {
                        Some("フォルダに移動")
                    } else {
                        None
                    };
                    let nodes = build_context_menu(&snapshot);
                    let actual: Vec<_> = [MenuCommand::JumpToFolder, MenuCommand::JumpToBookFolder]
                        .into_iter()
                        .filter_map(|command| {
                            command_state(&nodes, command).map(|(label, _, _)| label)
                        })
                        .collect();
                    assert_eq!(
                        actual,
                        expected.into_iter().map(str::to_owned).collect::<Vec<_>>(),
                        "{listing}/{kind:?}/{surface:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn major_kind_surface_checked_matrix_is_normalized_and_contains_no_removed_entries() {
        let kinds = [
            ContextMenuItemKind::Image,
            ContextMenuItemKind::Video,
            ContextMenuItemKind::Audio,
            ContextMenuItemKind::Folder,
            ContextMenuItemKind::ZipFile,
            ContextMenuItemKind::PdfFile,
            ContextMenuItemKind::ConvertibleArchive,
            ContextMenuItemKind::ZipImage,
            ContextMenuItemKind::PdfPage,
            ContextMenuItemKind::Stack,
            ContextMenuItemKind::ZipDir,
            ContextMenuItemKind::SearchContainer,
        ];
        for kind in kinds {
            for surface in [ContextMenuSurface::Grid, ContextMenuSurface::Fullscreen] {
                for has_checked in [false, true] {
                    if has_checked && surface == ContextMenuSurface::Fullscreen {
                        continue;
                    }
                    let mut case = input(kind, surface);
                    case.has_checked = has_checked;
                    case.checked_count = usize::from(has_checked) * 3;
                    if has_checked {
                        case.checked_file_operation_selection = if kind.is_real_item() {
                            CheckedFileOperationSelection::RealOnly
                        } else {
                            CheckedFileOperationSelection::VirtualOnly
                        };
                    }
                    let nodes = build_context_menu(&case);
                    assert_eq!(nodes, normalize_menu(nodes.clone()));
                    let actual = labels(&nodes);
                    assert!(!actual.iter().any(|label| label.contains("旧XMP")));
                    assert!(!actual.iter().any(|label| label.contains("最近使った")));
                }
            }
        }
    }

    #[test]
    fn folder_background_and_open_with_tree_use_unified_ellipsis() {
        let mut folder = input(ContextMenuItemKind::Folder, ContextMenuSurface::Grid);
        folder.is_folder_context = true;
        folder.can_use_folder_commands = true;
        assert_labels(
            folder,
            &[
                "AI 説明文を作る",
                "AI 説明文を削除",
                "AI でタグを付ける",
                "AI が付けたタグを消す",
                "文字起こしを作る",
                "文字起こしを削除",
                "新しいフォルダ…",
                "貼り付け",
                "このフォルダのパスをコピー",
                "ZIP に変換…",
            ],
        );

        let image = labels(&build_context_menu(&input(
            ContextMenuItemKind::Image,
            ContextMenuSurface::Grid,
        )));
        assert!(image.contains(&"名前の変更…".to_string()));
        assert!(!image.contains(&"アプリケーションを追加…".to_string()));
        assert!(image.contains(&"外部ツールの設定…".to_string()));
    }

    #[test]
    fn removed_entries_never_appear() {
        for kind in [
            ContextMenuItemKind::Image,
            ContextMenuItemKind::Video,
            ContextMenuItemKind::ZipImage,
            ContextMenuItemKind::PdfPage,
        ] {
            let actual = labels(&build_context_menu(&input(kind, ContextMenuSurface::Grid)));
            assert!(!actual.iter().any(|label| label.contains("最近使った")));
            assert!(!actual.iter().any(|label| label.contains("旧XMP")));
            assert!(
                !actual
                    .iter()
                    .any(|label| label.contains("アプリケーションを追加"))
            );
        }
    }

    #[test]
    fn normalization_removes_empty_submenus_and_bad_separators() {
        let nodes = normalize_menu(vec![
            MenuNode::Separator,
            MenuNode::Submenu {
                label: "empty".to_string(),
                children: vec![MenuNode::Separator],
            },
            item(MenuCommand::CopyPath, "copy"),
            MenuNode::Separator,
            MenuNode::Separator,
        ]);
        assert_eq!(nodes, vec![item(MenuCommand::CopyPath, "copy")]);
    }

    #[test]
    fn default_layout_preserves_the_capability_filtered_tree_exactly() {
        let raw = vec![
            item(MenuCommand::CutFiles, "cut"),
            item(MenuCommand::CopyFiles, "copy"),
            MenuNode::Separator,
            item(MenuCommand::Rename, "rename"),
        ];
        assert_eq!(
            apply_context_menu_layout(
                raw.clone(),
                ContextMenuParentId::Root,
                &ContextMenuLayoutSettings::default()
            ),
            raw
        );
    }

    #[test]
    fn hiding_a_reordered_leaf_or_submenu_keeps_other_items_across_fixed_groups() {
        for (id, node) in [
            (
                ContextMenuItemId::CreateMusicVideo,
                item(MenuCommand::CreateMusicVideo, "musicvideo"),
            ),
            (
                ContextMenuItemId::SearchByName,
                MenuNode::Submenu {
                    label: ContextMenuItemId::SearchByName.label().into(),
                    children: vec![item(MenuCommand::SearchByNameEverything, "search")],
                },
            ),
        ] {
            let raw = vec![
                item(MenuCommand::CutFiles, "cut"),
                item(MenuCommand::CopyFiles, "copy"),
                MenuNode::Separator,
                item(MenuCommand::ExternalTool(ExternalToolId(1)), "tool"),
                MenuNode::Separator,
                MenuNode::Submenu {
                    label: "アプリケーションで開く…".into(),
                    children: vec![item(MenuCommand::OpenExternalToolSettings, "settings")],
                },
                MenuNode::Separator,
                node,
            ];
            let mut layout = ContextMenuLayoutSettings::default();
            let mut order = layout.resolved_order(ContextMenuParentId::Root);
            order.retain(|candidate| *candidate != id);
            order.insert(0, id);
            layout.set_order(ContextMenuParentId::Root, &order);
            let shown = apply_context_menu_layout(raw.clone(), ContextMenuParentId::Root, &layout);
            let without_item = normalize_menu(
                shown
                    .into_iter()
                    .filter(|node| {
                        matches!(node, MenuNode::Separator)
                            || menu_node_layout_id(node) != LayoutUnitId::Configurable(id)
                    })
                    .collect(),
            );
            layout.set_visible(id, false);
            let hidden = apply_context_menu_layout(raw.clone(), ContextMenuParentId::Root, &layout);
            assert_eq!(
                hidden, without_item,
                "hiding {id:?} must not move another item"
            );
            assert_eq!(
                labels(&hidden),
                ["cut", "tool", "アプリケーションで開く…", "settings", "copy"]
            );

            if id == ContextMenuItemId::SearchByName {
                layout.set_visible(id, true);
                layout.set_visible(ContextMenuItemId::SearchByNameEverything, false);
                assert_eq!(
                    apply_context_menu_layout(raw, ContextMenuParentId::Root, &layout),
                    hidden,
                    "hiding all children must preserve the same fixed-group anchors"
                );
            }
        }
    }

    #[test]
    fn empty_submenus_do_not_publish_separator_overrides_or_section_state() {
        for before in [
            ContextMenuSeparatorBefore::Present,
            ContextMenuSeparatorBefore::Absent,
        ] {
            let mut raw = vec![item(MenuCommand::CutFiles, "cut")];
            if before == ContextMenuSeparatorBefore::Absent {
                raw.push(MenuNode::Separator);
            }
            raw.extend([
                MenuNode::Submenu {
                    label: ContextMenuItemId::SearchByName.label().into(),
                    children: vec![item(MenuCommand::SearchByNameEverything, "search")],
                },
                item(MenuCommand::CopyFiles, "copy"),
            ]);
            let mut layout = ContextMenuLayoutSettings::default();
            layout.set_separator_before(ContextMenuItemId::SearchByName, before);
            layout.set_visible(ContextMenuItemId::SearchByNameEverything, false);
            let empty_submenu =
                apply_context_menu_layout(raw.clone(), ContextMenuParentId::Root, &layout);
            assert_eq!(
                menu_shape(&empty_submenu),
                if before == ContextMenuSeparatorBefore::Present {
                    vec!["CutFiles", "CopyFiles"]
                } else {
                    vec!["CutFiles", "|", "CopyFiles"]
                },
                "{before:?} belongs to the removed submenu, not the next visible item"
            );
            layout.set_visible(ContextMenuItemId::SearchByName, false);
            layout.set_visible(ContextMenuItemId::SearchByNameEverything, true);
            assert_eq!(
                empty_submenu,
                apply_context_menu_layout(raw, ContextMenuParentId::Root, &layout),
                "hiding all children and hiding their parent must resolve equally"
            );
        }
    }

    #[test]
    fn separator_settings_missing_from_older_json_default_to_inherit() {
        let layout: ContextMenuLayoutSettings =
            serde_json::from_str(r#"{"order":[],"hidden_items":[]}"#).unwrap();
        assert!(layout.separators.is_empty());
        assert_eq!(
            layout.separator_before(ContextMenuItemId::CopyFiles),
            ContextMenuSeparatorBefore::Inherit
        );
    }

    #[test]
    fn default_layout_preserves_representative_menu_sections_exactly() {
        let grid_image =
            build_context_menu(&input(ContextMenuItemKind::Image, ContextMenuSurface::Grid));
        let fullscreen_video = build_context_menu(&input(
            ContextMenuItemKind::Video,
            ContextMenuSurface::Fullscreen,
        ));
        let mut checked = input(ContextMenuItemKind::Image, ContextMenuSurface::Grid);
        checked.has_checked = true;
        checked.checked_count = 2;
        checked.checked_file_operation_selection = CheckedFileOperationSelection::RealOnly;

        assert_eq!(
            menu_shape(&grid_image),
            [
                "CutFiles",
                "CopyFiles",
                "|",
                "OrganizeFiles",
                "CombineSelection",
                "Flipbook",
                "LoopAnimation",
                "|",
                "CreateAiCaptions",
                "DeleteAiCaptions",
                "CreateAutoTags",
                "DeleteAutoTags",
                "CreateTranscripts",
                "DeleteTranscripts",
                "|",
                "Rename",
                "|",
                "CopyPath",
                "CopyFileName",
                "CopyImageToClipboard",
                "CopyEditedImageToClipboard",
                "RefBoardPlaceImage",
                "CopyEditBundle",
                "PasteEditBundle",
                "|",
                "ResetPageEdits",
                "|",
                "RotateLeft",
                "RotateRight",
                "|",
                "<open-with>[OpenExternalToolSettings]",
                "|",
                "MoveToRecycleBin",
            ]
        );
        assert_eq!(
            menu_shape(&fullscreen_video),
            [
                "CutFiles",
                "CopyFiles",
                "|",
                "Rename",
                "|",
                "CopyPath",
                "CopyFileName",
                "|",
                "RotateLeft",
                "RotateRight",
                "|",
                "ToggleDisplayMirror",
                "|",
                "SetCurrentVideoFrameThumbnail",
                "|",
                "<open-with>[OpenExternalToolSettings]",
            ]
        );
        assert_eq!(
            menu_shape(&build_context_menu(&checked)),
            [
                "CutFiles",
                "CopyFiles",
                "|",
                "OrganizeFiles",
                "CombineSelection",
                "Flipbook",
                "LoopAnimation",
                "|",
                "CreateAiCaptions",
                "DeleteAiCaptions",
                "CreateAutoTags",
                "DeleteAutoTags",
                "CreateTranscripts",
                "DeleteTranscripts",
                "|",
                "CopyPath",
                "|",
                "RotateLeft",
                "RotateRight",
                "|",
                "BulkPasteEditBundle",
                "ResetPageEdits",
                "|",
                "<open-with>[OpenExternalToolSettings]",
                "|",
                "MoveToRecycleBin",
                "|",
                "Deselect",
            ]
        );
    }

    #[test]
    fn collection_root_lists_reference_remove_before_explicit_source_delete() {
        let mut collection = input(ContextMenuItemKind::Image, ContextMenuSurface::Grid);
        collection.collection_reference = CollectionReferenceAvailability::Ready;
        let nodes = build_context_menu(&collection);
        let commands = menu_shape(&nodes);
        let remove = commands
            .iter()
            .position(|command| *command == "RemoveFromCollection")
            .expect("reference remove command");
        let source_delete = commands
            .iter()
            .position(|command| *command == "MoveToRecycleBin")
            .expect("source delete command");
        assert!(remove < source_delete);
        assert!(nodes.iter().any(|node| matches!(
            node,
            MenuNode::Item {
                command: MenuCommand::MoveToRecycleBin,
                label,
                ..
            } if label == "元ファイルをゴミ箱へ移動 (タグ・評価も整理)"
        )));

        collection.has_checked = true;
        collection.checked_count = 2;
        collection.checked_file_operation_selection = CheckedFileOperationSelection::RealOnly;
        let nodes = build_context_menu(&collection);
        assert!(nodes.iter().any(|node| matches!(
            node,
            MenuNode::Item {
                command: MenuCommand::MoveToRecycleBin,
                label,
                ..
            } if label == "元ファイルをゴミ箱へ移動 (タグ・評価も整理) [2件]"
        )));
    }

    #[test]
    fn origin1345_book_menu_is_enabled_only_for_single_grid_image_or_video() {
        for kind in [ContextMenuItemKind::Image, ContextMenuItemKind::Video] {
            let mut book = input(kind, ContextMenuSurface::Grid);
            book.view.compiled_book = true;
            let nodes = build_context_menu(&book);
            let (label, enabled, reason) =
                command_state(&nodes, MenuCommand::JumpToFolder).unwrap();
            assert_eq!(label, "元の場所へ移動");
            assert!(enabled && reason.is_none());
            book.has_checked = true;
            book.checked_count = 1;
            assert!(command_state(&build_context_menu(&book), MenuCommand::JumpToFolder).is_none());
            book.has_checked = false;
            book.surface = ContextMenuSurface::Fullscreen;
            assert!(command_state(&build_context_menu(&book), MenuCommand::JumpToFolder).is_none());
            book.surface = ContextMenuSurface::Grid;
            book.is_folder_context = true;
            assert!(command_state(&build_context_menu(&book), MenuCommand::JumpToFolder).is_none());
        }
        for kind in [
            ContextMenuItemKind::Folder,
            ContextMenuItemKind::Audio,
            ContextMenuItemKind::ZipImage,
        ] {
            let mut book = input(kind, ContextMenuSurface::Grid);
            book.view.compiled_book = true;
            assert!(command_state(&build_context_menu(&book), MenuCommand::JumpToFolder).is_none());
        }
    }

    #[test]
    fn origin1345_search_and_ordinary_folder_keep_existing_menu() {
        let mut ordinary = input(ContextMenuItemKind::Image, ContextMenuSurface::Grid);
        assert!(command_state(&build_context_menu(&ordinary), MenuCommand::JumpToFolder).is_none());
        ordinary.view.mixed_folder_listing = true;
        let nodes = build_context_menu(&ordinary);
        let (label, enabled, _) = command_state(&nodes, MenuCommand::JumpToFolder).unwrap();
        assert_eq!(label, "フォルダに移動");
        assert!(enabled);
    }

    #[test]
    fn collection_root_location_jump_is_scoped_and_disabled_when_binding_is_unavailable() {
        let mut collection = input(ContextMenuItemKind::Folder, ContextMenuSurface::Grid);
        collection.collection_reference = CollectionReferenceAvailability::Ready;
        let nodes = build_context_menu(&collection);
        let (label, enabled, reason) =
            command_state(&nodes, MenuCommand::JumpToFolder).expect("collection location jump");
        assert_eq!(label, "元の場所へ移動");
        assert!(enabled);
        assert!(reason.is_none());

        collection.collection_jump = Some(ContextMenuActionState {
            label: "元の場所へ移動".into(),
            enabled: false,
            disabled_reason: Some("更新中".into()),
        });
        let nodes = build_context_menu(&collection);
        let (_, enabled, reason) = command_state(&nodes, MenuCommand::JumpToFolder).unwrap();
        assert!(!enabled);
        assert_eq!(reason.as_deref(), Some("更新中"));
        assert!(
            command_state(&nodes, MenuCommand::RemoveFromCollection)
                .is_some_and(|(_, enabled, _)| enabled)
        );

        collection.collection_reference =
            CollectionReferenceAvailability::Unavailable("一覧を更新中".into());
        let nodes = build_context_menu(&collection);
        let (_, enabled, reason) = command_state(&nodes, MenuCommand::JumpToFolder).unwrap();
        assert!(!enabled);
        assert_eq!(reason.as_deref(), Some("一覧を更新中"));

        collection.collection_reference = CollectionReferenceAvailability::NotCollectionRoot;
        assert!(
            command_state(&build_context_menu(&collection), MenuCommand::JumpToFolder).is_none()
        );

        let mut fullscreen = input(ContextMenuItemKind::Image, ContextMenuSurface::Fullscreen);
        fullscreen.collection_reference = CollectionReferenceAvailability::Ready;
        assert!(
            command_state(&build_context_menu(&fullscreen), MenuCommand::JumpToFolder).is_none(),
            "fullscreen does not dispatch a collection location jump"
        );
    }

    #[test]
    fn collection_placeholder_exposes_only_the_collection_location_jump() {
        let mut placeholder = input(
            ContextMenuItemKind::CollectionPlaceholder,
            ContextMenuSurface::Grid,
        );
        placeholder.collection_reference = CollectionReferenceAvailability::Ready;
        let nodes = build_context_menu(&placeholder);
        assert!(command_state(&nodes, MenuCommand::JumpToFolder).is_some());
        for forbidden in [
            MenuCommand::CutFiles,
            MenuCommand::CopyFiles,
            MenuCommand::Rename,
            MenuCommand::MoveToRecycleBin,
        ] {
            assert!(
                command_state(&nodes, forbidden.clone()).is_none(),
                "placeholder unexpectedly enabled {forbidden:?}"
            );
        }
        assert!(
            !nodes
                .iter()
                .any(|node| matches!(node, MenuNode::Submenu { .. }))
        );

        placeholder.collection_reference = CollectionReferenceAvailability::NotCollectionRoot;
        assert!(
            command_state(&build_context_menu(&placeholder), MenuCommand::JumpToFolder).is_none()
        );
    }

    #[test]
    fn collection_missing_removal_is_only_offered_for_single_root_placeholder() {
        let mut placeholder = input(
            ContextMenuItemKind::CollectionPlaceholder,
            ContextMenuSurface::Grid,
        );
        placeholder.collection_reference = CollectionReferenceAvailability::Ready;
        placeholder.collection_missing_removal =
            CollectionMissingRemovalAvailability::Ready { count: 12 };
        let nodes = build_context_menu(&placeholder);
        let (label, enabled, reason) =
            command_state(&nodes, MenuCommand::RemoveMissingFromCollection).unwrap();
        assert_eq!(label, "見つからない項目をすべて外す… (12件)");
        assert!(enabled);
        assert!(reason.is_none());
        let shape = menu_shape(&nodes);
        let remove = shape
            .iter()
            .position(|name| name == "RemoveFromCollection")
            .unwrap();
        assert_eq!(shape[remove + 1], "RemoveMissingFromCollection");

        for case in 0..5 {
            let mut excluded = placeholder.clone();
            match case {
                0 => excluded.has_checked = true,
                1 => excluded.kind = ContextMenuItemKind::Image,
                2 => excluded.surface = ContextMenuSurface::Fullscreen,
                3 => {
                    excluded.collection_reference =
                        CollectionReferenceAvailability::NotCollectionRoot
                }
                4 => excluded.is_folder_context = true,
                _ => unreachable!(),
            }
            assert!(
                command_state(
                    &build_context_menu(&excluded),
                    MenuCommand::RemoveMissingFromCollection
                )
                .is_none(),
                "case {case}"
            );
        }
    }

    #[test]
    fn collection_missing_removal_keeps_unavailable_count_and_reason() {
        let mut placeholder = input(
            ContextMenuItemKind::CollectionPlaceholder,
            ContextMenuSurface::Grid,
        );
        placeholder.collection_reference =
            CollectionReferenceAvailability::Unavailable("一覧を更新中".into());
        for (count, reason, expected_label) in [
            (None, "一覧を更新中", "見つからない項目をすべて外す…"),
            (
                Some(0),
                "見つからない項目はありません",
                "見つからない項目をすべて外す… (0件)",
            ),
            (
                Some(3),
                "コレクションを現在編集できません",
                "見つからない項目をすべて外す… (3件)",
            ),
        ] {
            placeholder.collection_missing_removal =
                CollectionMissingRemovalAvailability::Unavailable { count, reason };
            let nodes = build_context_menu(&placeholder);
            let (label, enabled, actual_reason) =
                command_state(&nodes, MenuCommand::RemoveMissingFromCollection).unwrap();
            assert_eq!(label, expected_label);
            assert!(!enabled);
            assert_eq!(actual_reason.as_deref(), Some(reason));
        }
        placeholder.collection_missing_removal = CollectionMissingRemovalAvailability::NotOffered;
        assert!(
            command_state(
                &build_context_menu(&placeholder),
                MenuCommand::RemoveMissingFromCollection
            )
            .is_none()
        );
    }

    #[test]
    fn unavailable_collection_reference_keeps_disabled_remove_with_reason() {
        let reason = "コレクション一覧を更新中のため、登録解除できません";
        let mut collection = input(ContextMenuItemKind::Image, ContextMenuSurface::Grid);
        collection.collection_reference =
            CollectionReferenceAvailability::Unavailable(reason.into());
        for checked in [false, true] {
            collection.has_checked = checked;
            collection.checked_count = if checked { 2 } else { 0 };
            collection.checked_file_operation_selection = if checked {
                CheckedFileOperationSelection::RealOnly
            } else {
                CheckedFileOperationSelection::Empty
            };
            let nodes = build_context_menu(&collection);
            let (label, enabled, disabled_reason) =
                command_state(&nodes, MenuCommand::RemoveFromCollection).unwrap();
            assert_eq!(
                label,
                if checked {
                    "コレクションから外す [2件]"
                } else {
                    "コレクションから外す"
                }
            );
            assert!(!enabled);
            assert_eq!(disabled_reason.as_deref(), Some(reason));
            let (delete_label, delete_enabled, _) =
                command_state(&nodes, MenuCommand::MoveToRecycleBin).unwrap();
            assert!(delete_label.starts_with("元ファイルをゴミ箱へ移動"));
            assert!(delete_enabled);
        }
        collection.collection_reference = CollectionReferenceAvailability::NotCollectionRoot;
        assert!(
            command_state(
                &build_context_menu(&collection),
                MenuCommand::RemoveFromCollection
            )
            .is_none()
        );
    }

    #[test]
    fn missing_catalog_items_keep_their_canonical_slots_without_reordering_known_ids() {
        let canonical = ContextMenuLayoutSettings::canonical_order(ContextMenuParentId::Root);
        let mut saved: Vec<_> = canonical
            .iter()
            .copied()
            .filter(|item| *item != ContextMenuItemId::OrganizeFiles)
            .collect();
        saved.swap(0, 1);
        let settings = ContextMenuLayoutSettings {
            order: vec![ContextMenuOrderSettings {
                parent: "Root".to_string(),
                items: saved
                    .iter()
                    .map(|item| item.stable_name().to_string())
                    .chain([
                        "FutureItem".to_string(),
                        ContextMenuItemId::CopyFiles.stable_name().to_string(),
                        "OpenWithAssociations".to_string(),
                    ])
                    .collect(),
            }],
            hidden_items: Vec::new(),
            separators: Vec::new(),
        };

        let resolved = settings.resolved_order(ContextMenuParentId::Root);
        assert_eq!(resolved[0], ContextMenuItemId::CopyFiles);
        assert_eq!(resolved[1], ContextMenuItemId::CutFiles);
        assert_eq!(resolved[2], ContextMenuItemId::OrganizeFiles);
        let known_without_new: Vec<_> = resolved
            .iter()
            .copied()
            .filter(|item| *item != ContextMenuItemId::OrganizeFiles)
            .collect();
        assert_eq!(known_without_new, saved);
    }

    #[test]
    fn auto_tag_commands_follow_caption_pair_on_grid_and_preserve_disabled_reasons() {
        for scenario in ContextMenuPreviewScenario::ALL {
            let mut case = scenario.input(ContextMenuLayoutSettings::default());
            for reason in [None, Some("処理の終了を待ってください".to_owned())] {
                case.auto_tag_creation_disabled_reason = reason.clone();
                case.auto_tag_deletion_disabled_reason = reason.clone();
                let nodes = build_context_menu(&case);
                for (command, id) in [
                    (
                        MenuCommand::CreateAutoTags,
                        ContextMenuItemId::CreateAutoTags,
                    ),
                    (
                        MenuCommand::DeleteAutoTags,
                        ContextMenuItemId::DeleteAutoTags,
                    ),
                ] {
                    let state = command_state(&nodes, command);
                    assert_eq!(
                        state.is_some(),
                        case.surface == ContextMenuSurface::Grid,
                        "{scenario:?}"
                    );
                    if let Some(state) = state {
                        assert_eq!(state, (id.label().into(), reason.is_none(), reason.clone()));
                    }
                    assert_eq!(
                        ContextMenuItemId::parse_stable_name(id.stable_name()),
                        Some(id)
                    );
                }
                if case.surface == ContextMenuSurface::Grid {
                    let shape = menu_shape(&nodes);
                    let slot = shape
                        .iter()
                        .position(|name| name == "DeleteAiCaptions")
                        .unwrap();
                    assert_eq!(
                        &shape[slot + 1..slot + 3],
                        &["CreateAutoTags", "DeleteAutoTags"]
                    );
                }
            }
        }
    }

    #[test]
    fn auto_tag_commands_are_added_to_saved_layout_and_can_be_hidden() {
        let canonical = ContextMenuLayoutSettings::canonical_order(ContextMenuParentId::Root);
        let new = [
            ContextMenuItemId::CreateAutoTags,
            ContextMenuItemId::DeleteAutoTags,
        ];
        let old: Vec<_> = canonical
            .iter()
            .copied()
            .filter(|id| !new.contains(id))
            .collect();
        let mut case =
            ContextMenuPreviewScenario::GridImage.input(ContextMenuLayoutSettings::default());
        case.layout.set_order(ContextMenuParentId::Root, &old);
        assert_eq!(
            case.layout.resolved_order(ContextMenuParentId::Root),
            canonical
        );
        for id in new {
            case.layout.set_visible(id, false);
        }
        let ids = root_layout_ids(&build_context_menu(&case));
        assert!(!ids.iter().any(|id| new.contains(id)));
        assert!(ids.contains(&ContextMenuItemId::CreateAiCaptions));
    }

    #[test]
    fn ai_caption_deletion_is_grid_only_immediately_after_creation_and_preserves_reason() {
        let id = ContextMenuItemId::DeleteAiCaptions;
        assert!(ContextMenuItemId::ALL.contains(&id));
        assert_eq!(id.stable_name(), "DeleteAiCaptions");
        assert_eq!(
            ContextMenuItemId::parse_stable_name("DeleteAiCaptions"),
            Some(id)
        );
        assert_eq!(
            ContextMenuItemId::from_command(&MenuCommand::DeleteAiCaptions),
            Some(id)
        );
        assert_eq!(id.parent(), ContextMenuParentId::Root);
        for background in [false, true] {
            for checked in [false, true] {
                let mut case = input(ContextMenuItemKind::Image, ContextMenuSurface::Grid);
                case.is_folder_context = background;
                case.has_checked = checked;
                case.checked_count = usize::from(checked) * 2;
                for reason in [None, Some("AI 説明文の削除を処理しています".to_owned())]
                {
                    case.caption_deletion_disabled_reason = reason.clone();
                    let nodes = build_context_menu(&case);
                    let shape = menu_shape(&nodes);
                    let slot = shape
                        .iter()
                        .position(|name| name == "CreateAiCaptions")
                        .unwrap();
                    assert_eq!(shape[slot + 1], "DeleteAiCaptions");
                    assert_eq!(
                        command_state(&nodes, MenuCommand::DeleteAiCaptions),
                        Some((id.label().into(), reason.is_none(), reason))
                    );
                }
                case.layout.set_visible(id, false);
                assert!(
                    command_state(&build_context_menu(&case), MenuCommand::DeleteAiCaptions)
                        .is_none()
                );
                case.layout.set_visible(id, true);
                case.surface = ContextMenuSurface::Fullscreen;
                assert!(
                    command_state(&build_context_menu(&case), MenuCommand::DeleteAiCaptions)
                        .is_none()
                );
            }
        }
    }

    #[test]
    fn ai_caption_deletion_uses_canonical_slot_for_saved_and_custom_layouts() {
        let id = ContextMenuItemId::DeleteAiCaptions;
        let canonical = ContextMenuLayoutSettings::canonical_order(ContextMenuParentId::Root);
        let slot = canonical
            .iter()
            .position(|candidate| *candidate == id)
            .unwrap();
        assert_eq!(canonical[slot - 1], ContextMenuItemId::CreateAiCaptions);
        let mut saved: Vec<_> = canonical
            .iter()
            .copied()
            .filter(|candidate| *candidate != id)
            .collect();
        let mut case = input(ContextMenuItemKind::Image, ContextMenuSurface::Grid);
        for custom in [false, true] {
            if custom {
                saved.reverse();
            }
            case.layout.set_order(ContextMenuParentId::Root, &saved);
            let resolved = case.layout.resolved_order(ContextMenuParentId::Root);
            assert_eq!(resolved[slot], id);
            assert_eq!(
                resolved
                    .into_iter()
                    .filter(|candidate| *candidate != id)
                    .collect::<Vec<_>>(),
                saved
            );
            let nodes = build_context_menu(&case);
            assert!(root_layout_ids(&nodes).contains(&id));
        }
        let mut custom = canonical;
        custom.remove(slot);
        custom.insert(0, id);
        case.layout.set_order(ContextMenuParentId::Root, &custom);
        for background in [false, true] {
            case.is_folder_context = background;
            assert_eq!(root_layout_ids(&build_context_menu(&case))[0], id);
        }
    }

    #[test]
    fn transcript_commands_are_grid_only_and_keep_disabled_reason_and_custom_visibility() {
        for kind in [
            ContextMenuItemKind::Video,
            ContextMenuItemKind::Audio,
            ContextMenuItemKind::Image,
        ] {
            let mut case = input(kind, ContextMenuSurface::Grid);
            for (command, id) in [
                (
                    MenuCommand::CreateTranscripts,
                    ContextMenuItemId::CreateTranscripts,
                ),
                (
                    MenuCommand::DeleteTranscripts,
                    ContextMenuItemId::DeleteTranscripts,
                ),
            ] {
                let reason = (kind == ContextMenuItemKind::Image)
                    .then(|| TRANSCRIPT_NO_TARGET_REASON.to_owned());
                assert_eq!(
                    command_state(&build_context_menu(&case), command.clone()),
                    Some((id.label().into(), reason.is_none(), reason))
                );
                case.layout.set_visible(id, false);
                assert!(command_state(&build_context_menu(&case), command.clone()).is_none());
                case.layout.set_visible(id, true);
                case.surface = ContextMenuSurface::Fullscreen;
                assert!(command_state(&build_context_menu(&case), command).is_none());
                case.surface = ContextMenuSurface::Grid;
            }
        }
    }

    #[test]
    fn ai_caption_creation_is_a_configurable_grid_only_command_including_background() {
        let id = ContextMenuItemId::CreateAiCaptions;
        assert!(ContextMenuItemId::ALL.contains(&id));
        assert_eq!(id.stable_name(), "CreateAiCaptions");
        assert_eq!(
            ContextMenuItemId::parse_stable_name(id.stable_name()),
            Some(id)
        );
        assert_eq!(id.parent(), ContextMenuParentId::Root);
        assert_eq!(id.label(), "AI 説明文を作る");
        assert_eq!(
            ContextMenuItemId::from_command(&MenuCommand::CreateAiCaptions),
            Some(id)
        );

        for surface in [ContextMenuSurface::Grid, ContextMenuSurface::Fullscreen] {
            for kind in [
                ContextMenuItemKind::Folder,
                ContextMenuItemKind::Image,
                ContextMenuItemKind::Video,
                ContextMenuItemKind::Audio,
                ContextMenuItemKind::ZipFile,
                ContextMenuItemKind::PdfFile,
                ContextMenuItemKind::ConvertibleArchive,
                ContextMenuItemKind::ZipImage,
                ContextMenuItemKind::PdfPage,
                ContextMenuItemKind::Stack,
                ContextMenuItemKind::ZipDir,
                ContextMenuItemKind::SearchContainer,
                ContextMenuItemKind::CollectionPlaceholder,
            ] {
                for (has_checked, is_folder_context) in
                    [(false, false), (true, false), (false, true)]
                {
                    let mut case = input(kind, surface);
                    case.has_checked = has_checked;
                    case.is_folder_context = is_folder_context;
                    case.checked_count = usize::from(has_checked) * 2;
                    let nodes = build_context_menu(&case);
                    let state = command_state(&nodes, MenuCommand::CreateAiCaptions);
                    assert_eq!(state.is_some(), surface == ContextMenuSurface::Grid);
                    if let Some((label, enabled, reason)) = state {
                        assert_eq!(label, id.label());
                        assert_eq!(enabled, case.caption_creation_disabled_reason.is_none());
                        assert_eq!(reason, case.caption_creation_disabled_reason);
                    }
                    case.layout.set_visible(id, false);
                    assert!(
                        command_state(&build_context_menu(&case), MenuCommand::CreateAiCaptions)
                            .is_none()
                    );
                }
            }
        }
    }

    #[test]
    fn ai_caption_creation_uses_its_canonical_slot_in_saved_and_custom_layouts() {
        let id = ContextMenuItemId::CreateAiCaptions;
        let canonical = ContextMenuLayoutSettings::canonical_order(ContextMenuParentId::Root);
        let slot = canonical
            .iter()
            .position(|candidate| *candidate == id)
            .unwrap();
        assert_eq!(canonical[slot - 1], ContextMenuItemId::LoopAnimationReopen);
        let old_order: Vec<_> = canonical
            .iter()
            .copied()
            .filter(|candidate| *candidate != id)
            .collect();
        let mut case = input(ContextMenuItemKind::Image, ContextMenuSurface::Grid);
        case.layout.set_order(ContextMenuParentId::Root, &old_order);
        assert_eq!(
            case.layout.resolved_order(ContextMenuParentId::Root)[slot],
            id
        );
        let ids = root_layout_ids(&build_context_menu(&case));
        let organize_slot = ids
            .iter()
            .position(|candidate| *candidate == ContextMenuItemId::OrganizeFiles)
            .unwrap();
        assert_eq!(ids[organize_slot + 1], ContextMenuItemId::CombineSelection);
        assert_eq!(ids[organize_slot + 2], ContextMenuItemId::Flipbook);
        assert_eq!(ids[organize_slot + 3], ContextMenuItemId::LoopAnimation);
        assert_eq!(ids[organize_slot + 4], id);

        let mut custom = canonical;
        custom.remove(slot);
        custom.insert(0, id);
        case.layout.set_order(ContextMenuParentId::Root, &custom);
        assert_eq!(root_layout_ids(&build_context_menu(&case))[0], id);
        case.is_folder_context = true;
        case.can_use_folder_commands = true;
        assert_eq!(root_layout_ids(&build_context_menu(&case))[0], id);
    }

    #[test]
    fn edited_image_copy_has_a_stable_catalog_identity_and_only_supports_image_pages() {
        let id = ContextMenuItemId::CopyEditedImageToClipboard;
        assert!(ContextMenuItemId::ALL.contains(&id));
        assert_eq!(id.stable_name(), "CopyEditedImageToClipboard");
        assert_eq!(
            ContextMenuItemId::parse_stable_name(id.stable_name()),
            Some(id)
        );
        assert_eq!(id.label(), "編集を反映した画像をコピー");
        assert_eq!(
            ContextMenuItemId::from_command(&MenuCommand::CopyEditedImageToClipboard),
            Some(id)
        );
        for surface in [ContextMenuSurface::Grid, ContextMenuSurface::Fullscreen] {
            for kind in [
                ContextMenuItemKind::Image,
                ContextMenuItemKind::ZipImage,
                ContextMenuItemKind::PdfPage,
                ContextMenuItemKind::Stack,
                ContextMenuItemKind::Folder,
                ContextMenuItemKind::ZipFile,
                ContextMenuItemKind::PdfFile,
                ContextMenuItemKind::Video,
                ContextMenuItemKind::Audio,
            ] {
                let nodes = build_context_menu(&input(kind, surface));
                let state = command_state(&nodes, MenuCommand::CopyEditedImageToClipboard);
                assert_eq!(
                    state.is_some(),
                    matches!(
                        kind,
                        ContextMenuItemKind::Image
                            | ContextMenuItemKind::ZipImage
                            | ContextMenuItemKind::PdfPage
                    ),
                    "{kind:?} / {surface:?}"
                );
                if let Some((label, enabled, reason)) = state {
                    assert_eq!(label, id.label());
                    assert!(enabled);
                    assert_eq!(reason, None);
                }
            }
        }
    }

    #[test]
    fn edited_image_copy_is_inserted_at_its_default_slot_into_an_older_saved_layout() {
        let canonical = ContextMenuLayoutSettings::canonical_order(ContextMenuParentId::Root);
        let new_id = ContextMenuItemId::CopyEditedImageToClipboard;
        let new_slot = canonical.iter().position(|id| *id == new_id).unwrap();
        assert_eq!(
            canonical[new_slot - 1],
            ContextMenuItemId::CopyImageToClipboard
        );
        let mut old_order: Vec<_> = canonical
            .iter()
            .copied()
            .filter(|id| *id != new_id)
            .collect();
        old_order.swap(0, 1);
        let mut layout = ContextMenuLayoutSettings::default();
        layout.set_order(ContextMenuParentId::Root, &old_order);
        let resolved = layout.resolved_order(ContextMenuParentId::Root);
        assert_eq!(resolved[new_slot], new_id);
        assert_eq!(
            resolved
                .iter()
                .copied()
                .filter(|id| *id != new_id)
                .collect::<Vec<_>>(),
            old_order
        );
        for surface in [ContextMenuSurface::Grid, ContextMenuSurface::Fullscreen] {
            let mut case = input(ContextMenuItemKind::Image, surface);
            case.layout = layout.clone();
            let nodes = build_context_menu(&case);
            let ids = root_layout_ids(&nodes);
            let copy_slot = ids
                .iter()
                .position(|id| *id == ContextMenuItemId::CopyImageToClipboard)
                .unwrap();
            assert_eq!(ids[copy_slot + 1], new_id);
            case.layout.set_visible(new_id, false);
            assert!(
                command_state(
                    &build_context_menu(&case),
                    MenuCommand::CopyEditedImageToClipboard
                )
                .is_none()
            );
        }
    }

    #[test]
    fn custom_layout_reorders_only_available_items_on_grid_and_fullscreen() {
        let mut layout = ContextMenuLayoutSettings::default();
        let mut order = layout.resolved_order(ContextMenuParentId::Root);
        let right = order
            .iter()
            .position(|item| *item == ContextMenuItemId::RotateRight)
            .unwrap();
        let rotate_right = order.remove(right);
        order.insert(0, rotate_right);
        layout.set_order(ContextMenuParentId::Root, &order);
        layout.set_visible(ContextMenuItemId::CopyPath, false);

        for surface in [ContextMenuSurface::Grid, ContextMenuSurface::Fullscreen] {
            let mut case = input(ContextMenuItemKind::Image, surface);
            case.layout = layout.clone();
            let nodes = build_context_menu(&case);
            let ids = root_layout_ids(&nodes);
            assert_eq!(ids.first(), Some(&ContextMenuItemId::RotateRight));
            assert!(!ids.contains(&ContextMenuItemId::CopyPath));
            assert!(ids.contains(&ContextMenuItemId::RotateLeft));
            assert!(
                !ids.contains(&ContextMenuItemId::NewFolder),
                "layout must not resurrect an unavailable capability: {ids:?}"
            );
        }
    }

    #[test]
    fn explicit_separator_override_follows_the_actual_item_through_reordering() {
        let raw = vec![
            item(MenuCommand::CutFiles, "cut"),
            item(MenuCommand::CopyFiles, "copy"),
            MenuNode::Separator,
            item(MenuCommand::Rename, "rename"),
        ];
        let mut layout = ContextMenuLayoutSettings::default();
        let mut order = layout.resolved_order(ContextMenuParentId::Root);
        let rename = order
            .iter()
            .position(|item| *item == ContextMenuItemId::Rename)
            .unwrap();
        let rename = order.remove(rename);
        order.insert(0, rename);
        layout.set_order(ContextMenuParentId::Root, &order);
        layout.set_separator_before(
            ContextMenuItemId::CutFiles,
            ContextMenuSeparatorBefore::Present,
        );
        layout.set_separator_before(
            ContextMenuItemId::CopyFiles,
            ContextMenuSeparatorBefore::Absent,
        );

        assert_eq!(
            menu_shape(&apply_context_menu_layout(
                raw,
                ContextMenuParentId::Root,
                &layout,
            )),
            ["Rename", "|", "CutFiles", "CopyFiles"],
            "the explicit boundary belongs to the moved item while the inherited boundary belongs to the destination slot"
        );
    }

    #[test]
    fn unavailable_or_hidden_separator_targets_do_not_create_bad_boundaries() {
        let raw = vec![
            item(MenuCommand::CutFiles, "cut"),
            MenuNode::Separator,
            item(MenuCommand::Rename, "rename"),
        ];
        let mut layout = ContextMenuLayoutSettings::default();
        layout.set_separator_before(
            ContextMenuItemId::CopyFiles,
            ContextMenuSeparatorBefore::Present,
        );
        layout.set_separator_before(
            ContextMenuItemId::CutFiles,
            ContextMenuSeparatorBefore::Present,
        );
        layout.set_visible(ContextMenuItemId::CutFiles, false);

        let nodes = apply_context_menu_layout(raw, ContextMenuParentId::Root, &layout);
        assert_eq!(menu_shape(&nodes), ["Rename"]);
        assert_eq!(nodes, normalize_menu(nodes.clone()));
    }

    #[test]
    fn dynamic_groups_keep_their_fixed_slots_and_internal_order() {
        let mut case = input(ContextMenuItemKind::Image, ContextMenuSurface::Grid);
        case.external_tools = vec![
            ExternalToolMenuEntry {
                tool_id: ExternalToolId(10),
                label: "tool-a".to_string(),
                enabled: true,
                disabled_reason: None,
            },
            ExternalToolMenuEntry {
                tool_id: ExternalToolId(11),
                label: "tool-b".to_string(),
                enabled: true,
                disabled_reason: None,
            },
        ];
        case.associated_apps = vec![
            AssociatedAppMenuEntry {
                display_name: "recommended".to_string(),
                handler_id: "recommended.app".to_string(),
                is_recommended: true,
            },
            AssociatedAppMenuEntry {
                display_name: "other".to_string(),
                handler_id: "other.app".to_string(),
                is_recommended: false,
            },
        ];
        let default_nodes = build_context_menu(&case);
        let default_labels = labels(&default_nodes);
        let fixed_positions = |labels: &[String]| {
            ["tool-a", "tool-b", "アプリケーションで開く…"]
                .map(|needle| labels.iter().position(|label| label == needle).unwrap())
        };

        let mut order = case.layout.resolved_order(ContextMenuParentId::Root);
        let rotate = order
            .iter()
            .position(|item| *item == ContextMenuItemId::RotateRight)
            .unwrap();
        let rotate = order.remove(rotate);
        order.insert(0, rotate);
        case.layout.set_order(ContextMenuParentId::Root, &order);
        case.layout.set_separator_before(
            ContextMenuItemId::RotateRight,
            ContextMenuSeparatorBefore::Present,
        );

        let nodes = build_context_menu(&case);
        let shown = labels(&nodes);
        assert_eq!(fixed_positions(&shown), fixed_positions(&default_labels));
        assert!(
            shown.windows(2).any(|pair| pair == ["tool-a", "tool-b"]),
            "external tools keep runtime order: {shown:?}"
        );
        let MenuNode::Submenu { children, .. } = nodes
            .iter()
            .find(|node| matches!(node, MenuNode::Submenu { .. }))
            .unwrap()
        else {
            unreachable!()
        };
        assert_eq!(
            labels(children),
            ["recommended", "other", "外部ツールの設定…"]
        );
        assert_eq!(
            children
                .iter()
                .filter(|node| matches!(node, MenuNode::Separator))
                .count(),
            2,
            "recommended/other/settings boundaries stay inside the fixed submenu"
        );
    }

    #[test]
    fn fixed_dynamic_groups_are_not_configurable_or_hidden_by_old_or_unknown_ids() {
        let mut case = input(ContextMenuItemKind::Image, ContextMenuSurface::Grid);
        case.associated_apps = vec![AssociatedAppMenuEntry {
            display_name: "viewer".to_string(),
            handler_id: "viewer.app".to_string(),
            is_recommended: true,
        }];
        case.layout.hidden_items.extend([
            "ExternalTools".to_string(),
            "OpenWithAssociations".to_string(),
            "OpenWithSubmenu".to_string(),
        ]);
        case.layout
            .set_visible(ContextMenuItemId::OpenExternalToolSettings, false);

        let nodes = build_context_menu(&case);
        let MenuNode::Submenu { children, .. } = nodes
            .iter()
            .find(|node| matches!(node, MenuNode::Submenu { .. }))
            .expect("fixed Open With slot remains while an association is available")
        else {
            unreachable!()
        };
        assert!(
            labels(children).contains(&"viewer".to_string()),
            "dynamic association cannot be hidden by settings: {nodes:?}"
        );
        assert_eq!(nodes, normalize_menu(nodes.clone()));
    }
    crate::test_parts::in_parts!(d2_shared_admission_matches_frozen_menu_conditions=>d2_admission_part [p0 p1 p2 p3]);
    fn d2_admission_part(part: usize, parts: usize) {
        use ContextMenuItemKind::*;
        let mut failures = Vec::new();
        for kind in crate::test_parts::rows_of(
            [
                Folder,
                Image,
                Video,
                Audio,
                ZipFile,
                PdfFile,
                ConvertibleArchive,
                ZipImage,
                PdfPage,
                Stack,
                ZipDir,
                SearchContainer,
                CollectionPlaceholder,
            ],
            part,
            parts,
        ) {
            for surface in [ContextMenuSurface::Grid, ContextMenuSurface::Fullscreen] {
                for checked in [false, true] {
                    for search in [false, true] {
                        for history in [false, true] {
                            for explorer in [false, true] {
                                for clipboard in [false, true] {
                                    let mut snapshot = input(kind, surface);
                                    snapshot.has_checked = checked;
                                    snapshot.checked_count = usize::from(checked);
                                    snapshot.view.mixed_folder_listing = search;
                                    snapshot.view.reading_history = history;
                                    snapshot.has_explorer_folder = explorer;
                                    snapshot.can_paste_edit_bundle = clipboard;
                                    let nodes = build_context_menu(&snapshot);
                                    // Expected menu admission, independent of the shared predicates.
                                    let edits =
                                        !checked && matches!(kind, Image | ZipImage | PdfPage);
                                    let history_book = history
                                        && matches!(
                                            kind,
                                            Folder | ZipFile | PdfFile | ConvertibleArchive
                                        );
                                    let jump = search
                                        && !history_book
                                        && matches!(
                                            kind,
                                            Folder
                                                | Image
                                                | Video
                                                | Audio
                                                | ZipFile
                                                | PdfFile
                                                | ConvertibleArchive
                                                | SearchContainer
                                        );
                                    let book = surface == ContextMenuSurface::Grid
                                        && history
                                        && matches!(
                                            kind,
                                            Folder | ZipFile | PdfFile | ConvertibleArchive
                                        );
                                    if context_edit_bundle_available(kind, checked) != edits
                                        || context_folder_jump_commands(
                                            kind, surface, search, history, false, false, false,
                                        ) != (jump, book)
                                    {
                                        failures.push(format!(
                                            "{kind:?}/{surface:?}: extracted admission changed"
                                        ));
                                    }
                                    for (command, expected) in [
                                        (MenuCommand::OpenFolderInExplorer, explorer),
                                        (MenuCommand::CopyEditBundle, edits),
                                        (MenuCommand::PasteEditBundle, edits),
                                        (MenuCommand::JumpToFolder, !checked && jump),
                                        (MenuCommand::JumpToBookFolder, !checked && book),
                                    ] {
                                        let state = command_state(&nodes, command.clone());
                                        if state.is_some() != expected {
                                            failures.push(format!("{kind:?}/{surface:?}/checked={checked}/search={search}/history={history}/{command:?}: {state:?} != {expected}"));
                                        }
                                        if command == MenuCommand::PasteEditBundle {
                                            if let Some((_, enabled, reason)) = state {
                                                if enabled != clipboard
                                                    || reason.is_some() == clipboard
                                                {
                                                    failures.push(format!("{kind:?}/{surface:?}: paste admission/reason"));
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
