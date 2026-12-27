//! Ring shortcut settings and action identifiers.
//!
//! The input state machines and command execution live in later phases. This
//! module keeps the persisted action ids, context filtering, and defaults in one
//! place so preferences UI and future input dispatch use the same inventory.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui;
use serde::{Deserialize, Serialize};

pub const RING_SHORTCUT_SLOT_COUNT: usize = 8;
pub const MOUSE_FLICK_MOVE_THRESHOLD_PX: f32 = 20.0;
pub const MOUSE_FLICK_NEUTRAL_RADIUS_PX: f32 = 48.0;
pub const MOUSE_FLICK_GUIDE_DELAY_MS: u64 = 170;
pub const MOUSE_FLICK_MENU_DELAY_MS: u64 = 400;

pub fn mouse_flick_guide_delay() -> Duration {
    Duration::from_millis(MOUSE_FLICK_GUIDE_DELAY_MS)
}

pub fn mouse_flick_menu_delay() -> Duration {
    Duration::from_millis(MOUSE_FLICK_MENU_DELAY_MS)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RingShortcutContext {
    Grid,
    ImageFullscreen,
    VideoFullscreen,
}

impl RingShortcutContext {
    pub fn all() -> &'static [Self] {
        const ALL: [RingShortcutContext; 3] = [
            RingShortcutContext::Grid,
            RingShortcutContext::ImageFullscreen,
            RingShortcutContext::VideoFullscreen,
        ];
        &ALL
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Grid => crate::keymap::OperationScreenId::Grid.label(),
            Self::ImageFullscreen => crate::keymap::OperationScreenId::Image.label(),
            Self::VideoFullscreen => crate::keymap::OperationScreenId::Video.label(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RightDragContext {
    Grid,
    ImageFullscreen,
    VideoFullscreen,
    EditMode,
}

/// The input surface that started a right-button drag.
///
/// This identity is orthogonal to [`RightDragContext`]: multiple detached
/// windows can all use `ImageFullscreen`, but only one of them owns the live
/// pointer sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RightDragOwner {
    Root,
    DetachedWindow(u64),
}

impl RightDragContext {
    pub fn all() -> &'static [Self] {
        const ALL: [RightDragContext; 4] = [
            RightDragContext::Grid,
            RightDragContext::ImageFullscreen,
            RightDragContext::VideoFullscreen,
            RightDragContext::EditMode,
        ];
        &ALL
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Grid => crate::keymap::OperationScreenId::Grid.label(),
            Self::ImageFullscreen => crate::keymap::OperationScreenId::Image.label(),
            Self::VideoFullscreen => crate::keymap::OperationScreenId::Video.label(),
            Self::EditMode => "編集モード",
        }
    }

    pub fn ring_context(self) -> Option<RingShortcutContext> {
        match self {
            Self::Grid => Some(RingShortcutContext::Grid),
            Self::ImageFullscreen => Some(RingShortcutContext::ImageFullscreen),
            Self::VideoFullscreen => Some(RingShortcutContext::VideoFullscreen),
            Self::EditMode => None,
        }
    }

    pub fn gesture_action_context(self) -> RingShortcutContext {
        match self {
            Self::Grid => RingShortcutContext::Grid,
            Self::ImageFullscreen | Self::EditMode => RingShortcutContext::ImageFullscreen,
            Self::VideoFullscreen => RingShortcutContext::VideoFullscreen,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RightDragMode {
    Disabled,
    RingShortcut,
    MouseGesture,
    Unknown(String),
}

impl RightDragMode {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Disabled => "disabled",
            Self::RingShortcut => "ring_shortcut",
            Self::MouseGesture => "mouse_gesture",
            Self::Unknown(s) => s.as_str(),
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        Some(match s {
            "disabled" | "none" | "" => Self::Disabled,
            "ring_shortcut" | "ring" => Self::RingShortcut,
            "mouse_gesture" | "gesture" => Self::MouseGesture,
            _ => return None,
        })
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Disabled => "未使用",
            Self::RingShortcut => "リングショートカット",
            Self::MouseGesture => "マウスジェスチャ",
            Self::Unknown(_) => "不明な設定",
        }
    }

    pub fn effective(&self) -> Self {
        match self {
            Self::Disabled => Self::Disabled,
            Self::RingShortcut => Self::RingShortcut,
            Self::MouseGesture => Self::MouseGesture,
            Self::Unknown(_) => Self::Disabled,
        }
    }
}

impl Default for RightDragMode {
    fn default() -> Self {
        Self::Disabled
    }
}

impl Serialize for RightDragMode {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for RightDragMode {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Ok(Self::from_str(&value).unwrap_or(Self::Unknown(value)))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ViewerShortRightClickAction {
    CloseFullscreen,
    None,
    ContextMenu,
    Unknown(String),
}

impl ViewerShortRightClickAction {
    pub fn as_str(&self) -> &str {
        match self {
            Self::CloseFullscreen => "close_fullscreen",
            Self::None => "none",
            Self::ContextMenu => "context_menu",
            Self::Unknown(s) => s.as_str(),
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        Some(match s {
            "close_fullscreen" | "close" | "" => Self::CloseFullscreen,
            "none" => Self::None,
            "context_menu" | "menu" => Self::ContextMenu,
            _ => return None,
        })
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::CloseFullscreen => "フルスクリーンを閉じる",
            Self::None => "何もしない (右ドラッグ専用)",
            Self::ContextMenu => "右クリックメニューを表示",
            Self::Unknown(_) => "不明な設定",
        }
    }

    pub fn guide_hint(&self) -> &'static str {
        match self {
            Self::CloseFullscreen | Self::Unknown(_) => "短押しは閉じる",
            Self::None => "短押しは何もしない",
            Self::ContextMenu => "短押しは右クリックメニュー",
        }
    }

    pub fn effective(&self) -> Self {
        match self {
            Self::CloseFullscreen => Self::CloseFullscreen,
            Self::None => Self::None,
            Self::ContextMenu => Self::ContextMenu,
            Self::Unknown(_) => Self::CloseFullscreen,
        }
    }
}

impl Default for ViewerShortRightClickAction {
    fn default() -> Self {
        Self::ContextMenu
    }
}

impl Serialize for ViewerShortRightClickAction {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ViewerShortRightClickAction {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Ok(Self::from_str(&value).unwrap_or(Self::Unknown(value)))
    }
}
pub const MOUSE_GESTURE_MAX_STROKES: usize = 8;
pub const MOUSE_GESTURE_STEP_THRESHOLD_PX: f32 = 36.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseGestureDirection {
    Up,
    Right,
    Down,
    Left,
}

impl MouseGestureDirection {
    pub fn all() -> &'static [Self] {
        const ALL: [MouseGestureDirection; 4] = [
            MouseGestureDirection::Up,
            MouseGestureDirection::Right,
            MouseGestureDirection::Down,
            MouseGestureDirection::Left,
        ];
        &ALL
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Up => "up",
            Self::Right => "right",
            Self::Down => "down",
            Self::Left => "left",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "u" | "up" | "↑" | "上" => Self::Up,
            "r" | "right" | "→" | "右" => Self::Right,
            "d" | "down" | "↓" | "下" => Self::Down,
            "l" | "left" | "←" | "左" => Self::Left,
            _ => return None,
        })
    }

    pub fn symbol(self) -> &'static str {
        match self {
            Self::Up => "↑",
            Self::Right => "→",
            Self::Down => "↓",
            Self::Left => "←",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Up => "↑ 上",
            Self::Right => "→ 右",
            Self::Down => "↓ 下",
            Self::Left => "← 左",
        }
    }
}

pub fn mouse_gesture_direction_from_delta(delta: egui::Vec2) -> Option<MouseGestureDirection> {
    if delta.length() < MOUSE_GESTURE_STEP_THRESHOLD_PX {
        return None;
    }
    if delta.x.abs() >= delta.y.abs() {
        if delta.x >= 0.0 {
            Some(MouseGestureDirection::Right)
        } else {
            Some(MouseGestureDirection::Left)
        }
    } else if delta.y >= 0.0 {
        Some(MouseGestureDirection::Down)
    } else {
        Some(MouseGestureDirection::Up)
    }
}

impl Serialize for MouseGestureDirection {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for MouseGestureDirection {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::from_str(&value)
            .ok_or_else(|| serde::de::Error::custom("unknown mouse gesture direction"))
    }
}

pub fn format_mouse_gesture_pattern(pattern: &[MouseGestureDirection]) -> String {
    pattern
        .iter()
        .map(|d| d.symbol())
        .collect::<Vec<_>>()
        .join("")
}

pub fn parse_mouse_gesture_pattern(input: &str) -> Option<Vec<MouseGestureDirection>> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = trimmed
        .replace('＞', ">")
        .replace('，', ",")
        .replace('、', ",")
        .replace('-', " ")
        .replace('>', " ")
        .replace(',', " ")
        .replace('/', " ");
    let mut out = Vec::new();
    let tokens: Vec<&str> = normalized.split_whitespace().collect();
    if tokens.len() > 1 {
        for token in tokens {
            out.push(MouseGestureDirection::from_str(token)?);
        }
    } else if let Some(token) = tokens.first()
        && let Some(direction) = MouseGestureDirection::from_str(token)
    {
        out.push(direction);
    } else {
        for ch in normalized.chars().filter(|c| !c.is_whitespace()) {
            out.push(MouseGestureDirection::from_str(&ch.to_string())?);
        }
    }
    normalize_mouse_gesture_pattern(out)
}

/// Display order only: stroke count, then Up, Down, Left, Right.
pub fn compare_mouse_gesture_patterns(
    a: &[MouseGestureDirection],
    b: &[MouseGestureDirection],
) -> std::cmp::Ordering {
    fn rank(direction: &MouseGestureDirection) -> u8 {
        match direction {
            MouseGestureDirection::Up => 0,
            MouseGestureDirection::Down => 1,
            MouseGestureDirection::Left => 2,
            MouseGestureDirection::Right => 3,
        }
    }
    a.len()
        .cmp(&b.len())
        .then_with(|| a.iter().map(rank).cmp(b.iter().map(rank)))
}

pub fn normalize_mouse_gesture_pattern(
    pattern: Vec<MouseGestureDirection>,
) -> Option<Vec<MouseGestureDirection>> {
    let mut out = Vec::new();
    for direction in pattern {
        if out.last().copied() == Some(direction) {
            continue;
        }
        if out.len() >= MOUSE_GESTURE_MAX_STROKES {
            return None;
        }
        out.push(direction);
    }
    (!out.is_empty()).then_some(out)
}

fn deserialize_mouse_gesture_pattern<'de, D>(
    deserializer: D,
) -> Result<Vec<MouseGestureDirection>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let values = Vec::<String>::deserialize(deserializer)?;
    Ok(values
        .into_iter()
        .filter_map(|value| MouseGestureDirection::from_str(&value))
        .collect())
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct MouseGestureBinding {
    #[serde(default, deserialize_with = "deserialize_mouse_gesture_pattern")]
    pub pattern: Vec<MouseGestureDirection>,
    #[serde(default)]
    pub action: RingActionId,
}

impl MouseGestureBinding {
    pub fn new(pattern: Vec<MouseGestureDirection>, action: RingActionId) -> Self {
        Self { pattern, action }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct MouseGestureProfile {
    #[serde(default)]
    pub bindings: Vec<MouseGestureBinding>,
}

impl MouseGestureProfile {
    pub fn sanitize(&mut self, context: RightDragContext) {
        let mut sanitized = Vec::new();
        for mut binding in self.bindings.drain(..) {
            let Some(pattern) = normalize_mouse_gesture_pattern(binding.pattern) else {
                continue;
            };
            binding.pattern = pattern;
            if !binding.action.is_valid_for_right_drag_context(context) {
                binding.action = RingActionId::None;
            }
            sanitized.push(binding);
        }
        self.bindings = sanitized;
    }

    pub fn match_for_pattern(&self, pattern: &[MouseGestureDirection]) -> Option<&RingActionId> {
        self.bindings
            .iter()
            .find(|b| b.pattern == pattern)
            .map(|b| &b.action)
    }
    pub fn action_for_pattern(&self, pattern: &[MouseGestureDirection]) -> RingActionId {
        self.bindings
            .iter()
            .find(|binding| binding.pattern == pattern)
            .map(|binding| binding.action.clone())
            .unwrap_or(RingActionId::None)
    }

    pub fn binding_index_for_pattern(&self, pattern: &[MouseGestureDirection]) -> Option<usize> {
        self.bindings
            .iter()
            .position(|binding| binding.pattern == pattern)
    }
}

impl Default for MouseGestureProfile {
    fn default() -> Self {
        Self {
            bindings: Vec::new(),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RingDirection {
    Up,
    UpRight,
    Right,
    DownRight,
    Down,
    DownLeft,
    Left,
    UpLeft,
}

impl RingDirection {
    pub fn all() -> &'static [Self] {
        const ALL: [RingDirection; RING_SHORTCUT_SLOT_COUNT] = [
            RingDirection::Up,
            RingDirection::UpRight,
            RingDirection::Right,
            RingDirection::DownRight,
            RingDirection::Down,
            RingDirection::DownLeft,
            RingDirection::Left,
            RingDirection::UpLeft,
        ];
        &ALL
    }

    pub fn slot_index(self) -> usize {
        match self {
            Self::Up => 0,
            Self::UpRight => 1,
            Self::Right => 2,
            Self::DownRight => 3,
            Self::Down => 4,
            Self::DownLeft => 5,
            Self::Left => 6,
            Self::UpLeft => 7,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Up => "↑ 上",
            Self::UpRight => "↗ 右上",
            Self::Right => "→ 右",
            Self::DownRight => "↘ 右下",
            Self::Down => "↓ 下",
            Self::DownLeft => "↙ 左下",
            Self::Left => "← 左",
            Self::UpLeft => "↖ 左上",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RingActionId {
    Key(crate::keymap::KeyAction),
    None,
    ScriptSlot1,
    ScriptSlot2,
    ScriptSlot3,
    ScriptSlot4,
    ScriptSlot5,
    ScriptSlot6,
    ScriptSlot7,
    ScriptSlot8,
    ScriptSlot9,
    ScriptSlot10,
    ScriptSlot11,
    ScriptSlot12,
    ScriptSlot13,
    ScriptSlot14,
    ScriptSlot15,
    ScriptSlot16,
    ScriptSlot17,
    ScriptSlot18,
    ScriptSlot19,
    ScriptSlot20,
    AddToBook,
    AddToCollection,
    PinRepresentativeThumb,
    ToggleDetachedViewer,
    ToggleWindowMode,
    ToggleMaximize,
    MinimizeWindow,
    CloseMainWindow,
    QuitApplication,
    CloseFullscreen,
    OpenPreferences,
    OpenOperationCustomize,
    ClearRecentFolders,
    ClearSearchInputHistory,
    ClearReadingHistory,
    ClearQuickFolderSlots,
    CycleFavorite,
    OpenFavorite1,
    OpenFavorite2,
    OpenFavorite3,
    OpenFavorite4,
    OpenFavorite5,
    OpenFavorite6,
    OpenFavorite7,
    OpenFavorite8,
    OpenFavorite9,
    OpenFavorite10,
    OpenFavorite11,
    OpenFavorite12,
    OpenFavorite13,
    OpenFavorite14,
    OpenFavorite15,
    OpenFavorite16,
    OpenFavorite17,
    OpenFavorite18,
    OpenFavorite19,
    OpenFavorite20,
    OpenCollection1,
    OpenCollection2,
    OpenCollection3,
    OpenCollection4,
    OpenCollection5,
    OpenCollection6,
    OpenCollection7,
    OpenCollection8,
    OpenCollection9,
    OpenCollection10,
    OpenCollection11,
    OpenCollection12,
    OpenCollection13,
    OpenCollection14,
    OpenCollection15,
    OpenCollection16,
    OpenCollection17,
    OpenCollection18,
    OpenCollection19,
    OpenCollection20,
    CollectionPrev,
    CollectionNext,
    OpenBook1,
    OpenBook2,
    OpenBook3,
    OpenBook4,
    OpenBook5,
    OpenBook6,
    OpenBook7,
    OpenBook8,
    OpenBook9,
    OpenBook10,
    OpenBook11,
    OpenBook12,
    OpenBook13,
    OpenBook14,
    OpenBook15,
    OpenBook16,
    OpenBook17,
    OpenBook18,
    OpenBook19,
    OpenBook20,
    BookPrev,
    BookNext,
    OpenDriveC,
    OpenDriveD,
    OpenDriveE,
    OpenDriveF,
    OpenDriveG,
    OpenDriveH,
    OpenDriveI,
    OpenDriveJ,
    OpenDriveK,
    OpenDriveL,
    OpenDriveM,
    OpenDriveN,
    OpenDriveO,
    OpenDriveP,
    OpenDriveQ,
    OpenDriveR,
    OpenDriveS,
    OpenDriveT,
    OpenDriveU,
    OpenDriveV,
    OpenDriveW,
    OpenDriveX,
    OpenDriveY,
    OpenDriveZ,
    OpenLocationDriveList,
    OpenLocationReadingHistory,
    OpenLocationRating1,
    OpenLocationRating2,
    OpenLocationRating3,
    OpenLocationRating4,
    OpenLocationRating5,
    OpenLocationBooksRoot,
    OpenLocationDesktop,
    OpenLocationPictures,
    OpenLocationDownloads,
    GridToggleDetails,
    GridToggleSnapshotLock,
    GridToggleCheck,
    GridSelectAll,
    GridOrganizeFiles,
    GridOpenSelectedAsPage,
    GridOpenSelectedAsList,
    GridScrollTop,
    GridScrollBottom,
    GridMoveFirst,
    GridMoveLast,
    GridColumnCount1,
    GridColumnCount2,
    GridColumnCount3,
    GridColumnCount4,
    GridColumnCount5,
    GridColumnCount6,
    GridColumnCount7,
    GridColumnCount8,
    GridColumnCount9,
    GridColumnCount10,
    GridColumnCount11,
    GridColumnCount12,
    GridColumnCount13,
    GridColumnCount14,
    GridColumnCount15,
    GridColumnCount16,
    GridColumnCount17,
    GridColumnCount18,
    GridColumnCount19,
    GridColumnCount20,
    GridHistoryBack,
    GridHistoryForward,
    GridParentFolder,
    GridPhysicalParentFolder,
    TreeFolderPrev,
    TreeFolderNext,
    SiblingFolderPrev,
    SiblingFolderNext,
    ImageHome,
    ImagePageOverview,
    ImageEnd,
    ImageSpreadShiftLeft,
    ImageSpreadShiftRight,
    ImageSpreadShiftPrev,
    ImageSpreadShiftNext,
    ImageSpreadStepPrev,
    ImageSpreadStepNext,
    ImageRotateLeft,
    ImageRotateRight,
    ImageCapture,
    ImageToggleMetadata,
    ImageSlideshow,
    ImageZoomMode,
    ImagePixelGrid,
    ImageBackgroundCycle,
    ImageFitModeCycle,
    ImageComparePin,
    CopyFiles,
    CopyEditedImage,
    ImageCopyToClipboard,
    ImageOpenFolder,
    ImageCopyPath,
    ImageCopyFileName,
    VideoCapture,
    VideoMute,
    VideoLoop,
    VideoBookmark,
    VideoMarkerPrev,
    VideoMarkerNext,
    VideoTileMode,
    VideoExternalPlayer,
    VideoSeekBackSmall,
    VideoSeekForwardSmall,
    VideoSeekBackMedium,
    VideoSeekForwardMedium,
    VideoSeekBackLarge,
    VideoSeekForwardLarge,
    Unknown(String),
}

impl RingActionId {
    /// 操作一覧と割り当て候補で共用する分類。
    pub fn assignment_category(&self) -> &'static str {
        match self {
            Self::Key(k) => k.assignment_category(),
            Self::Unknown(_) => "表示",
            Self::None
            | Self::PinRepresentativeThumb
            | Self::GridToggleDetails
            | Self::GridToggleSnapshotLock
            | Self::GridToggleCheck
            | Self::GridSelectAll
            | Self::GridOpenSelectedAsList
            | Self::GridColumnCount1
            | Self::GridColumnCount2
            | Self::GridColumnCount3
            | Self::GridColumnCount4
            | Self::GridColumnCount5
            | Self::GridColumnCount6
            | Self::GridColumnCount7
            | Self::GridColumnCount8
            | Self::GridColumnCount9
            | Self::GridColumnCount10
            | Self::GridColumnCount11
            | Self::GridColumnCount12
            | Self::GridColumnCount13
            | Self::GridColumnCount14
            | Self::GridColumnCount15
            | Self::GridColumnCount16
            | Self::GridColumnCount17
            | Self::GridColumnCount18
            | Self::GridColumnCount19
            | Self::GridColumnCount20
            | Self::ImageHome
            | Self::ImageEnd
            | Self::ImageRotateLeft
            | Self::ImageRotateRight
            | Self::ImageCapture
            | Self::ImageToggleMetadata
            | Self::ImageSlideshow
            | Self::ImageZoomMode
            | Self::ImagePixelGrid
            | Self::ImageBackgroundCycle
            | Self::ImageFitModeCycle
            | Self::ImageComparePin => "表示",
            Self::ScriptSlot1
            | Self::ScriptSlot2
            | Self::ScriptSlot3
            | Self::ScriptSlot4
            | Self::ScriptSlot5
            | Self::ScriptSlot6
            | Self::ScriptSlot7
            | Self::ScriptSlot8
            | Self::ScriptSlot9
            | Self::ScriptSlot10
            | Self::ScriptSlot11
            | Self::ScriptSlot12
            | Self::ScriptSlot13
            | Self::ScriptSlot14
            | Self::ScriptSlot15
            | Self::ScriptSlot16
            | Self::ScriptSlot17
            | Self::ScriptSlot18
            | Self::ScriptSlot19
            | Self::ScriptSlot20 => "スクリプト",
            Self::AddToBook
            | Self::AddToCollection
            | Self::OpenCollection1
            | Self::OpenCollection2
            | Self::OpenCollection3
            | Self::OpenCollection4
            | Self::OpenCollection5
            | Self::OpenCollection6
            | Self::OpenCollection7
            | Self::OpenCollection8
            | Self::OpenCollection9
            | Self::OpenCollection10
            | Self::OpenCollection11
            | Self::OpenCollection12
            | Self::OpenCollection13
            | Self::OpenCollection14
            | Self::OpenCollection15
            | Self::OpenCollection16
            | Self::OpenCollection17
            | Self::OpenCollection18
            | Self::OpenCollection19
            | Self::OpenCollection20
            | Self::CollectionPrev
            | Self::CollectionNext
            | Self::OpenBook1
            | Self::OpenBook2
            | Self::OpenBook3
            | Self::OpenBook4
            | Self::OpenBook5
            | Self::OpenBook6
            | Self::OpenBook7
            | Self::OpenBook8
            | Self::OpenBook9
            | Self::OpenBook10
            | Self::OpenBook11
            | Self::OpenBook12
            | Self::OpenBook13
            | Self::OpenBook14
            | Self::OpenBook15
            | Self::OpenBook16
            | Self::OpenBook17
            | Self::OpenBook18
            | Self::OpenBook19
            | Self::OpenBook20
            | Self::BookPrev
            | Self::BookNext
            | Self::VideoBookmark => "本とコレクション",
            Self::ToggleDetachedViewer
            | Self::ToggleWindowMode
            | Self::ToggleMaximize
            | Self::MinimizeWindow
            | Self::CloseMainWindow
            | Self::QuitApplication
            | Self::CloseFullscreen
            | Self::OpenPreferences
            | Self::OpenOperationCustomize => "ウィンドウ",
            Self::ClearRecentFolders
            | Self::ClearSearchInputHistory
            | Self::ClearReadingHistory
            | Self::ClearQuickFolderSlots
            | Self::CycleFavorite
            | Self::OpenFavorite1
            | Self::OpenFavorite2
            | Self::OpenFavorite3
            | Self::OpenFavorite4
            | Self::OpenFavorite5
            | Self::OpenFavorite6
            | Self::OpenFavorite7
            | Self::OpenFavorite8
            | Self::OpenFavorite9
            | Self::OpenFavorite10
            | Self::OpenFavorite11
            | Self::OpenFavorite12
            | Self::OpenFavorite13
            | Self::OpenFavorite14
            | Self::OpenFavorite15
            | Self::OpenFavorite16
            | Self::OpenFavorite17
            | Self::OpenFavorite18
            | Self::OpenFavorite19
            | Self::OpenFavorite20
            | Self::OpenDriveC
            | Self::OpenDriveD
            | Self::OpenDriveE
            | Self::OpenDriveF
            | Self::OpenDriveG
            | Self::OpenDriveH
            | Self::OpenDriveI
            | Self::OpenDriveJ
            | Self::OpenDriveK
            | Self::OpenDriveL
            | Self::OpenDriveM
            | Self::OpenDriveN
            | Self::OpenDriveO
            | Self::OpenDriveP
            | Self::OpenDriveQ
            | Self::OpenDriveR
            | Self::OpenDriveS
            | Self::OpenDriveT
            | Self::OpenDriveU
            | Self::OpenDriveV
            | Self::OpenDriveW
            | Self::OpenDriveX
            | Self::OpenDriveY
            | Self::OpenDriveZ
            | Self::OpenLocationDriveList
            | Self::OpenLocationReadingHistory
            | Self::OpenLocationRating1
            | Self::OpenLocationRating2
            | Self::OpenLocationRating3
            | Self::OpenLocationRating4
            | Self::OpenLocationRating5
            | Self::OpenLocationBooksRoot
            | Self::OpenLocationDesktop
            | Self::OpenLocationPictures
            | Self::OpenLocationDownloads
            | Self::GridHistoryBack
            | Self::GridHistoryForward
            | Self::GridParentFolder
            | Self::GridPhysicalParentFolder
            | Self::TreeFolderPrev
            | Self::TreeFolderNext
            | Self::SiblingFolderPrev
            | Self::SiblingFolderNext
            | Self::ImageOpenFolder => "場所",
            Self::GridOrganizeFiles
            | Self::CopyFiles
            | Self::CopyEditedImage
            | Self::ImageCopyToClipboard
            | Self::ImageCopyPath
            | Self::ImageCopyFileName => "ファイル",
            Self::GridOpenSelectedAsPage
            | Self::GridScrollTop
            | Self::GridScrollBottom
            | Self::GridMoveFirst
            | Self::GridMoveLast
            | Self::ImagePageOverview => "移動",
            Self::ImageSpreadShiftLeft
            | Self::ImageSpreadShiftRight
            | Self::ImageSpreadShiftPrev
            | Self::ImageSpreadShiftNext
            | Self::ImageSpreadStepPrev
            | Self::ImageSpreadStepNext => "見開き",
            Self::VideoCapture
            | Self::VideoMute
            | Self::VideoLoop
            | Self::VideoMarkerPrev
            | Self::VideoMarkerNext
            | Self::VideoTileMode
            | Self::VideoExternalPlayer
            | Self::VideoSeekBackSmall
            | Self::VideoSeekForwardSmall
            | Self::VideoSeekBackMedium
            | Self::VideoSeekForwardMedium
            | Self::VideoSeekBackLarge
            | Self::VideoSeekForwardLarge => "再生",
        }
    }

    pub fn canonical(
        action: Self,
        screen: crate::keymap::OperationScreenId,
        input: crate::assigned_route::AssignmentInput,
    ) -> Self {
        crate::assigned_route::canonical(action, screen, input)
    }

    /// Only actions whose existing viewer meaning belongs to overview's executable set.
    /// ImageHome/End, slideshow, close, editing and other saved slots are never reinterpreted.
    pub fn page_overview_key_action(&self) -> Option<crate::keymap::KeyAction> {
        use crate::keymap::KeyAction;
        Some(match self {
            Self::ImagePageOverview => KeyAction::FsPageOverviewToggle,
            Self::ToggleWindowMode => KeyAction::FsToggleWindowMode,
            Self::ToggleDetachedViewer => KeyAction::ToggleDetachedViewerMode,
            Self::TreeFolderPrev => KeyAction::FsCtrlNavPrev,
            Self::TreeFolderNext => KeyAction::FsCtrlNavNext,
            Self::SiblingFolderPrev => KeyAction::FsSiblingPrev,
            Self::SiblingFolderNext => KeyAction::FsSiblingNext,
            _ => return None,
        })
    }

    pub fn is_executable_in_page_overview(&self, actions: &[crate::keymap::KeyAction]) -> bool {
        matches!(self, Self::None)
            || self
                .page_overview_key_action()
                .is_some_and(|action| actions.contains(&action))
    }

    const SCRIPT_SLOTS: &'static [(Self, &'static str, crate::keymap::KeyAction); 20] = &[
        (
            Self::ScriptSlot1,
            "script_slot_1",
            crate::keymap::KeyAction::ScriptSlot1,
        ),
        (
            Self::ScriptSlot2,
            "script_slot_2",
            crate::keymap::KeyAction::ScriptSlot2,
        ),
        (
            Self::ScriptSlot3,
            "script_slot_3",
            crate::keymap::KeyAction::ScriptSlot3,
        ),
        (
            Self::ScriptSlot4,
            "script_slot_4",
            crate::keymap::KeyAction::ScriptSlot4,
        ),
        (
            Self::ScriptSlot5,
            "script_slot_5",
            crate::keymap::KeyAction::ScriptSlot5,
        ),
        (
            Self::ScriptSlot6,
            "script_slot_6",
            crate::keymap::KeyAction::ScriptSlot6,
        ),
        (
            Self::ScriptSlot7,
            "script_slot_7",
            crate::keymap::KeyAction::ScriptSlot7,
        ),
        (
            Self::ScriptSlot8,
            "script_slot_8",
            crate::keymap::KeyAction::ScriptSlot8,
        ),
        (
            Self::ScriptSlot9,
            "script_slot_9",
            crate::keymap::KeyAction::ScriptSlot9,
        ),
        (
            Self::ScriptSlot10,
            "script_slot_10",
            crate::keymap::KeyAction::ScriptSlot10,
        ),
        (
            Self::ScriptSlot11,
            "script_slot_11",
            crate::keymap::KeyAction::ScriptSlot11,
        ),
        (
            Self::ScriptSlot12,
            "script_slot_12",
            crate::keymap::KeyAction::ScriptSlot12,
        ),
        (
            Self::ScriptSlot13,
            "script_slot_13",
            crate::keymap::KeyAction::ScriptSlot13,
        ),
        (
            Self::ScriptSlot14,
            "script_slot_14",
            crate::keymap::KeyAction::ScriptSlot14,
        ),
        (
            Self::ScriptSlot15,
            "script_slot_15",
            crate::keymap::KeyAction::ScriptSlot15,
        ),
        (
            Self::ScriptSlot16,
            "script_slot_16",
            crate::keymap::KeyAction::ScriptSlot16,
        ),
        (
            Self::ScriptSlot17,
            "script_slot_17",
            crate::keymap::KeyAction::ScriptSlot17,
        ),
        (
            Self::ScriptSlot18,
            "script_slot_18",
            crate::keymap::KeyAction::ScriptSlot18,
        ),
        (
            Self::ScriptSlot19,
            "script_slot_19",
            crate::keymap::KeyAction::ScriptSlot19,
        ),
        (
            Self::ScriptSlot20,
            "script_slot_20",
            crate::keymap::KeyAction::ScriptSlot20,
        ),
    ];

    fn script_slot_entry(&self) -> Option<(&'static str, crate::keymap::KeyAction)> {
        Self::SCRIPT_SLOTS
            .iter()
            .find(|entry| &entry.0 == self)
            .map(|entry| (entry.1, entry.2))
    }

    /// Keyboard identity for the same script slot; execution is wired in a later stage.
    pub fn script_slot_key_action(&self) -> Option<crate::keymap::KeyAction> {
        self.script_slot_entry().map(|entry| entry.1)
    }

    pub fn for_script_slot_key_action(action: crate::keymap::KeyAction) -> Option<Self> {
        Self::SCRIPT_SLOTS
            .iter()
            .find(|entry| entry.2 == action)
            .map(|entry| entry.0.clone())
    }

    const COLLECTION_SLOTS: &'static [(Self, &'static str, crate::keymap::KeyAction); 20] = &[
        (
            Self::OpenCollection1,
            "open_collection_1",
            crate::keymap::KeyAction::GridOpenCollection1,
        ),
        (
            Self::OpenCollection2,
            "open_collection_2",
            crate::keymap::KeyAction::GridOpenCollection2,
        ),
        (
            Self::OpenCollection3,
            "open_collection_3",
            crate::keymap::KeyAction::GridOpenCollection3,
        ),
        (
            Self::OpenCollection4,
            "open_collection_4",
            crate::keymap::KeyAction::GridOpenCollection4,
        ),
        (
            Self::OpenCollection5,
            "open_collection_5",
            crate::keymap::KeyAction::GridOpenCollection5,
        ),
        (
            Self::OpenCollection6,
            "open_collection_6",
            crate::keymap::KeyAction::GridOpenCollection6,
        ),
        (
            Self::OpenCollection7,
            "open_collection_7",
            crate::keymap::KeyAction::GridOpenCollection7,
        ),
        (
            Self::OpenCollection8,
            "open_collection_8",
            crate::keymap::KeyAction::GridOpenCollection8,
        ),
        (
            Self::OpenCollection9,
            "open_collection_9",
            crate::keymap::KeyAction::GridOpenCollection9,
        ),
        (
            Self::OpenCollection10,
            "open_collection_10",
            crate::keymap::KeyAction::GridOpenCollection10,
        ),
        (
            Self::OpenCollection11,
            "open_collection_11",
            crate::keymap::KeyAction::GridOpenCollection11,
        ),
        (
            Self::OpenCollection12,
            "open_collection_12",
            crate::keymap::KeyAction::GridOpenCollection12,
        ),
        (
            Self::OpenCollection13,
            "open_collection_13",
            crate::keymap::KeyAction::GridOpenCollection13,
        ),
        (
            Self::OpenCollection14,
            "open_collection_14",
            crate::keymap::KeyAction::GridOpenCollection14,
        ),
        (
            Self::OpenCollection15,
            "open_collection_15",
            crate::keymap::KeyAction::GridOpenCollection15,
        ),
        (
            Self::OpenCollection16,
            "open_collection_16",
            crate::keymap::KeyAction::GridOpenCollection16,
        ),
        (
            Self::OpenCollection17,
            "open_collection_17",
            crate::keymap::KeyAction::GridOpenCollection17,
        ),
        (
            Self::OpenCollection18,
            "open_collection_18",
            crate::keymap::KeyAction::GridOpenCollection18,
        ),
        (
            Self::OpenCollection19,
            "open_collection_19",
            crate::keymap::KeyAction::GridOpenCollection19,
        ),
        (
            Self::OpenCollection20,
            "open_collection_20",
            crate::keymap::KeyAction::GridOpenCollection20,
        ),
    ];

    const BOOK_SLOTS: &'static [(Self, &'static str, crate::keymap::KeyAction); 20] = &[
        (
            Self::OpenBook1,
            "open_book_1",
            crate::keymap::KeyAction::GridOpenBook1,
        ),
        (
            Self::OpenBook2,
            "open_book_2",
            crate::keymap::KeyAction::GridOpenBook2,
        ),
        (
            Self::OpenBook3,
            "open_book_3",
            crate::keymap::KeyAction::GridOpenBook3,
        ),
        (
            Self::OpenBook4,
            "open_book_4",
            crate::keymap::KeyAction::GridOpenBook4,
        ),
        (
            Self::OpenBook5,
            "open_book_5",
            crate::keymap::KeyAction::GridOpenBook5,
        ),
        (
            Self::OpenBook6,
            "open_book_6",
            crate::keymap::KeyAction::GridOpenBook6,
        ),
        (
            Self::OpenBook7,
            "open_book_7",
            crate::keymap::KeyAction::GridOpenBook7,
        ),
        (
            Self::OpenBook8,
            "open_book_8",
            crate::keymap::KeyAction::GridOpenBook8,
        ),
        (
            Self::OpenBook9,
            "open_book_9",
            crate::keymap::KeyAction::GridOpenBook9,
        ),
        (
            Self::OpenBook10,
            "open_book_10",
            crate::keymap::KeyAction::GridOpenBook10,
        ),
        (
            Self::OpenBook11,
            "open_book_11",
            crate::keymap::KeyAction::GridOpenBook11,
        ),
        (
            Self::OpenBook12,
            "open_book_12",
            crate::keymap::KeyAction::GridOpenBook12,
        ),
        (
            Self::OpenBook13,
            "open_book_13",
            crate::keymap::KeyAction::GridOpenBook13,
        ),
        (
            Self::OpenBook14,
            "open_book_14",
            crate::keymap::KeyAction::GridOpenBook14,
        ),
        (
            Self::OpenBook15,
            "open_book_15",
            crate::keymap::KeyAction::GridOpenBook15,
        ),
        (
            Self::OpenBook16,
            "open_book_16",
            crate::keymap::KeyAction::GridOpenBook16,
        ),
        (
            Self::OpenBook17,
            "open_book_17",
            crate::keymap::KeyAction::GridOpenBook17,
        ),
        (
            Self::OpenBook18,
            "open_book_18",
            crate::keymap::KeyAction::GridOpenBook18,
        ),
        (
            Self::OpenBook19,
            "open_book_19",
            crate::keymap::KeyAction::GridOpenBook19,
        ),
        (
            Self::OpenBook20,
            "open_book_20",
            crate::keymap::KeyAction::GridOpenBook20,
        ),
    ];

    fn saved_group_slot_entry(&self) -> Option<(&'static str, crate::keymap::KeyAction)> {
        Self::COLLECTION_SLOTS
            .iter()
            .chain(Self::BOOK_SLOTS.iter())
            .find(|entry| &entry.0 == self)
            .map(|entry| (entry.1, entry.2))
    }

    /// Reuse the existing keyboard entry point for opening a saved collection or book.
    pub fn saved_group_key_action(&self) -> Option<crate::keymap::KeyAction> {
        use crate::keymap::KeyAction;
        if let Some(entry) = self.saved_group_slot_entry() {
            return Some(entry.1);
        }
        match self {
            Self::CollectionPrev => Some(KeyAction::GridCollectionPrev),
            Self::CollectionNext => Some(KeyAction::GridCollectionNext),
            Self::BookPrev => Some(KeyAction::GridBookPrev),
            Self::BookNext => Some(KeyAction::GridBookNext),
            _ => None,
        }
    }

    pub fn for_saved_group_key_action(action: crate::keymap::KeyAction) -> Option<Self> {
        use crate::keymap::KeyAction;
        if let Some(entry) = Self::COLLECTION_SLOTS
            .iter()
            .chain(Self::BOOK_SLOTS.iter())
            .find(|entry| entry.2 == action)
        {
            return Some(entry.0.clone());
        }
        match action {
            KeyAction::GridCollectionPrev => Some(Self::CollectionPrev),
            KeyAction::GridCollectionNext => Some(Self::CollectionNext),
            KeyAction::GridBookPrev => Some(Self::BookPrev),
            KeyAction::GridBookNext => Some(Self::BookNext),
            _ => None,
        }
    }

    const FAVORITE_SLOT_STRINGS: [&'static str; 20] = [
        "open_favorite_1",
        "open_favorite_2",
        "open_favorite_3",
        "open_favorite_4",
        "open_favorite_5",
        "open_favorite_6",
        "open_favorite_7",
        "open_favorite_8",
        "open_favorite_9",
        "open_favorite_10",
        "open_favorite_11",
        "open_favorite_12",
        "open_favorite_13",
        "open_favorite_14",
        "open_favorite_15",
        "open_favorite_16",
        "open_favorite_17",
        "open_favorite_18",
        "open_favorite_19",
        "open_favorite_20",
    ];

    const FAVORITE_SLOT_LABELS: [&'static str; 20] = [
        "お気に入り 1",
        "お気に入り 2",
        "お気に入り 3",
        "お気に入り 4",
        "お気に入り 5",
        "お気に入り 6",
        "お気に入り 7",
        "お気に入り 8",
        "お気に入り 9",
        "お気に入り 10",
        "お気に入り 11",
        "お気に入り 12",
        "お気に入り 13",
        "お気に入り 14",
        "お気に入り 15",
        "お気に入り 16",
        "お気に入り 17",
        "お気に入り 18",
        "お気に入り 19",
        "お気に入り 20",
    ];

    const DRIVE_STRINGS: [&'static str; 24] = [
        "open_drive_c",
        "open_drive_d",
        "open_drive_e",
        "open_drive_f",
        "open_drive_g",
        "open_drive_h",
        "open_drive_i",
        "open_drive_j",
        "open_drive_k",
        "open_drive_l",
        "open_drive_m",
        "open_drive_n",
        "open_drive_o",
        "open_drive_p",
        "open_drive_q",
        "open_drive_r",
        "open_drive_s",
        "open_drive_t",
        "open_drive_u",
        "open_drive_v",
        "open_drive_w",
        "open_drive_x",
        "open_drive_y",
        "open_drive_z",
    ];

    const DRIVE_LABELS: [&'static str; 24] = [
        "ドライブ C:\\ のルートを開く",
        "ドライブ D:\\ のルートを開く",
        "ドライブ E:\\ のルートを開く",
        "ドライブ F:\\ のルートを開く",
        "ドライブ G:\\ のルートを開く",
        "ドライブ H:\\ のルートを開く",
        "ドライブ I:\\ のルートを開く",
        "ドライブ J:\\ のルートを開く",
        "ドライブ K:\\ のルートを開く",
        "ドライブ L:\\ のルートを開く",
        "ドライブ M:\\ のルートを開く",
        "ドライブ N:\\ のルートを開く",
        "ドライブ O:\\ のルートを開く",
        "ドライブ P:\\ のルートを開く",
        "ドライブ Q:\\ のルートを開く",
        "ドライブ R:\\ のルートを開く",
        "ドライブ S:\\ のルートを開く",
        "ドライブ T:\\ のルートを開く",
        "ドライブ U:\\ のルートを開く",
        "ドライブ V:\\ のルートを開く",
        "ドライブ W:\\ のルートを開く",
        "ドライブ X:\\ のルートを開く",
        "ドライブ Y:\\ のルートを開く",
        "ドライブ Z:\\ のルートを開く",
    ];

    pub fn favorite_slot_action(slot: usize) -> Option<Self> {
        Some(match slot {
            1 => Self::OpenFavorite1,
            2 => Self::OpenFavorite2,
            3 => Self::OpenFavorite3,
            4 => Self::OpenFavorite4,
            5 => Self::OpenFavorite5,
            6 => Self::OpenFavorite6,
            7 => Self::OpenFavorite7,
            8 => Self::OpenFavorite8,
            9 => Self::OpenFavorite9,
            10 => Self::OpenFavorite10,
            11 => Self::OpenFavorite11,
            12 => Self::OpenFavorite12,
            13 => Self::OpenFavorite13,
            14 => Self::OpenFavorite14,
            15 => Self::OpenFavorite15,
            16 => Self::OpenFavorite16,
            17 => Self::OpenFavorite17,
            18 => Self::OpenFavorite18,
            19 => Self::OpenFavorite19,
            20 => Self::OpenFavorite20,
            _ => return None,
        })
    }

    pub fn favorite_slot_number(&self) -> Option<usize> {
        match self {
            Self::OpenFavorite1 => Some(1),
            Self::OpenFavorite2 => Some(2),
            Self::OpenFavorite3 => Some(3),
            Self::OpenFavorite4 => Some(4),
            Self::OpenFavorite5 => Some(5),
            Self::OpenFavorite6 => Some(6),
            Self::OpenFavorite7 => Some(7),
            Self::OpenFavorite8 => Some(8),
            Self::OpenFavorite9 => Some(9),
            Self::OpenFavorite10 => Some(10),
            Self::OpenFavorite11 => Some(11),
            Self::OpenFavorite12 => Some(12),
            Self::OpenFavorite13 => Some(13),
            Self::OpenFavorite14 => Some(14),
            Self::OpenFavorite15 => Some(15),
            Self::OpenFavorite16 => Some(16),
            Self::OpenFavorite17 => Some(17),
            Self::OpenFavorite18 => Some(18),
            Self::OpenFavorite19 => Some(19),
            Self::OpenFavorite20 => Some(20),
            _ => None,
        }
    }

    pub fn drive_action(letter: char) -> Option<Self> {
        Some(match letter.to_ascii_uppercase() {
            'C' => Self::OpenDriveC,
            'D' => Self::OpenDriveD,
            'E' => Self::OpenDriveE,
            'F' => Self::OpenDriveF,
            'G' => Self::OpenDriveG,
            'H' => Self::OpenDriveH,
            'I' => Self::OpenDriveI,
            'J' => Self::OpenDriveJ,
            'K' => Self::OpenDriveK,
            'L' => Self::OpenDriveL,
            'M' => Self::OpenDriveM,
            'N' => Self::OpenDriveN,
            'O' => Self::OpenDriveO,
            'P' => Self::OpenDriveP,
            'Q' => Self::OpenDriveQ,
            'R' => Self::OpenDriveR,
            'S' => Self::OpenDriveS,
            'T' => Self::OpenDriveT,
            'U' => Self::OpenDriveU,
            'V' => Self::OpenDriveV,
            'W' => Self::OpenDriveW,
            'X' => Self::OpenDriveX,
            'Y' => Self::OpenDriveY,
            'Z' => Self::OpenDriveZ,
            _ => return None,
        })
    }

    pub fn drive_letter(&self) -> Option<char> {
        match self {
            Self::OpenDriveC => Some('C'),
            Self::OpenDriveD => Some('D'),
            Self::OpenDriveE => Some('E'),
            Self::OpenDriveF => Some('F'),
            Self::OpenDriveG => Some('G'),
            Self::OpenDriveH => Some('H'),
            Self::OpenDriveI => Some('I'),
            Self::OpenDriveJ => Some('J'),
            Self::OpenDriveK => Some('K'),
            Self::OpenDriveL => Some('L'),
            Self::OpenDriveM => Some('M'),
            Self::OpenDriveN => Some('N'),
            Self::OpenDriveO => Some('O'),
            Self::OpenDriveP => Some('P'),
            Self::OpenDriveQ => Some('Q'),
            Self::OpenDriveR => Some('R'),
            Self::OpenDriveS => Some('S'),
            Self::OpenDriveT => Some('T'),
            Self::OpenDriveU => Some('U'),
            Self::OpenDriveV => Some('V'),
            Self::OpenDriveW => Some('W'),
            Self::OpenDriveX => Some('X'),
            Self::OpenDriveY => Some('Y'),
            Self::OpenDriveZ => Some('Z'),
            _ => None,
        }
    }

    pub fn location_rating_stars(&self) -> Option<u8> {
        match self {
            Self::OpenLocationRating1 => Some(1),
            Self::OpenLocationRating2 => Some(2),
            Self::OpenLocationRating3 => Some(3),
            Self::OpenLocationRating4 => Some(4),
            Self::OpenLocationRating5 => Some(5),
            _ => None,
        }
    }

    pub(crate) fn is_location_navigation_action(&self) -> bool {
        self.favorite_slot_number().is_some()
            || self.saved_group_key_action().is_some()
            || self.drive_letter().is_some()
            || self.location_rating_stars().is_some()
            || matches!(
                self,
                Self::OpenLocationDriveList
                    | Self::OpenLocationReadingHistory
                    | Self::OpenLocationBooksRoot
                    | Self::OpenLocationDesktop
                    | Self::OpenLocationPictures
                    | Self::OpenLocationDownloads
            )
    }

    fn location_navigation_actions() -> Vec<Self> {
        let mut actions = Vec::with_capacity(20 + 44 + 24 + 11);
        actions.extend((1..=20).filter_map(Self::favorite_slot_action));
        actions.extend(Self::COLLECTION_SLOTS.iter().map(|entry| entry.0.clone()));
        actions.extend([Self::CollectionPrev, Self::CollectionNext]);
        actions.extend(Self::BOOK_SLOTS.iter().map(|entry| entry.0.clone()));
        actions.extend([Self::BookPrev, Self::BookNext]);
        actions.extend(('C'..='Z').filter_map(Self::drive_action));
        actions.extend([
            Self::OpenLocationDriveList,
            Self::OpenLocationReadingHistory,
            Self::OpenLocationRating1,
            Self::OpenLocationRating2,
            Self::OpenLocationRating3,
            Self::OpenLocationRating4,
            Self::OpenLocationRating5,
            Self::OpenLocationBooksRoot,
            Self::OpenLocationDesktop,
            Self::OpenLocationPictures,
            Self::OpenLocationDownloads,
        ]);
        actions
    }

    pub fn as_str(&self) -> &str {
        if let Some(entry) = self.script_slot_entry() {
            return entry.0;
        }
        if let Some(entry) = self.saved_group_slot_entry() {
            return entry.0;
        }
        if let Some(slot) = self.favorite_slot_number() {
            return Self::FAVORITE_SLOT_STRINGS[slot - 1];
        }
        if let Some(letter) = self.drive_letter() {
            return Self::DRIVE_STRINGS[(letter as u8 - b'C') as usize];
        }
        match self {
            Self::Key(action) => {
                static NAMES: std::sync::OnceLock<
                    std::collections::HashMap<crate::keymap::KeyAction, String>,
                > = std::sync::OnceLock::new();
                NAMES
                    .get_or_init(|| {
                        crate::keymap::KeyAction::all()
                            .iter()
                            .map(|&a| (a, format!("key:{}", a.ini_name())))
                            .collect()
                    })
                    .get(action)
                    .unwrap()
                    .as_str()
            }
            Self::None => "none",
            Self::AddToBook => "add_to_book",
            Self::AddToCollection => "add_to_collection",
            Self::PinRepresentativeThumb => "pin_representative_thumb",
            Self::ToggleDetachedViewer => "toggle_detached_viewer",
            Self::ToggleWindowMode => "toggle_window_mode",
            Self::ToggleMaximize => "toggle_maximize",
            Self::MinimizeWindow => "minimize_window",
            Self::CloseMainWindow => "close_main_window",
            Self::QuitApplication => "quit_application",
            Self::CloseFullscreen => "close_fullscreen",
            Self::OpenPreferences => "open_preferences",
            Self::OpenOperationCustomize => "open_operation_customize",
            Self::ClearRecentFolders => "clear_recent_folders",
            Self::ClearSearchInputHistory => "clear_search_input_history",
            Self::ClearReadingHistory => "clear_reading_history",
            Self::ClearQuickFolderSlots => "clear_quick_folder_slots",
            Self::CycleFavorite => "cycle_favorite",
            Self::CollectionPrev => "collection_prev",
            Self::CollectionNext => "collection_next",
            Self::BookPrev => "book_prev",
            Self::BookNext => "book_next",
            Self::ScriptSlot1
            | Self::ScriptSlot2
            | Self::ScriptSlot3
            | Self::ScriptSlot4
            | Self::ScriptSlot5
            | Self::ScriptSlot6
            | Self::ScriptSlot7
            | Self::ScriptSlot8
            | Self::ScriptSlot9
            | Self::ScriptSlot10
            | Self::ScriptSlot11
            | Self::ScriptSlot12
            | Self::ScriptSlot13
            | Self::ScriptSlot14
            | Self::ScriptSlot15
            | Self::ScriptSlot16
            | Self::ScriptSlot17
            | Self::ScriptSlot18
            | Self::ScriptSlot19
            | Self::ScriptSlot20
            | Self::OpenCollection1
            | Self::OpenCollection2
            | Self::OpenCollection3
            | Self::OpenCollection4
            | Self::OpenCollection5
            | Self::OpenCollection6
            | Self::OpenCollection7
            | Self::OpenCollection8
            | Self::OpenCollection9
            | Self::OpenCollection10
            | Self::OpenCollection11
            | Self::OpenCollection12
            | Self::OpenCollection13
            | Self::OpenCollection14
            | Self::OpenCollection15
            | Self::OpenCollection16
            | Self::OpenCollection17
            | Self::OpenCollection18
            | Self::OpenCollection19
            | Self::OpenCollection20
            | Self::OpenBook1
            | Self::OpenBook2
            | Self::OpenBook3
            | Self::OpenBook4
            | Self::OpenBook5
            | Self::OpenBook6
            | Self::OpenBook7
            | Self::OpenBook8
            | Self::OpenBook9
            | Self::OpenBook10
            | Self::OpenBook11
            | Self::OpenBook12
            | Self::OpenBook13
            | Self::OpenBook14
            | Self::OpenBook15
            | Self::OpenBook16
            | Self::OpenBook17
            | Self::OpenBook18
            | Self::OpenBook19
            | Self::OpenBook20
            | Self::OpenFavorite1
            | Self::OpenFavorite2
            | Self::OpenFavorite3
            | Self::OpenFavorite4
            | Self::OpenFavorite5
            | Self::OpenFavorite6
            | Self::OpenFavorite7
            | Self::OpenFavorite8
            | Self::OpenFavorite9
            | Self::OpenFavorite10
            | Self::OpenFavorite11
            | Self::OpenFavorite12
            | Self::OpenFavorite13
            | Self::OpenFavorite14
            | Self::OpenFavorite15
            | Self::OpenFavorite16
            | Self::OpenFavorite17
            | Self::OpenFavorite18
            | Self::OpenFavorite19
            | Self::OpenFavorite20
            | Self::OpenDriveC
            | Self::OpenDriveD
            | Self::OpenDriveE
            | Self::OpenDriveF
            | Self::OpenDriveG
            | Self::OpenDriveH
            | Self::OpenDriveI
            | Self::OpenDriveJ
            | Self::OpenDriveK
            | Self::OpenDriveL
            | Self::OpenDriveM
            | Self::OpenDriveN
            | Self::OpenDriveO
            | Self::OpenDriveP
            | Self::OpenDriveQ
            | Self::OpenDriveR
            | Self::OpenDriveS
            | Self::OpenDriveT
            | Self::OpenDriveU
            | Self::OpenDriveV
            | Self::OpenDriveW
            | Self::OpenDriveX
            | Self::OpenDriveY
            | Self::OpenDriveZ => unreachable!("handled by compact slot helpers"),
            Self::OpenLocationDriveList => "open_location_drive_list",
            Self::OpenLocationReadingHistory => "open_location_reading_history",
            Self::OpenLocationRating1 => "open_location_rating_1",
            Self::OpenLocationRating2 => "open_location_rating_2",
            Self::OpenLocationRating3 => "open_location_rating_3",
            Self::OpenLocationRating4 => "open_location_rating_4",
            Self::OpenLocationRating5 => "open_location_rating_5",
            Self::OpenLocationBooksRoot => "open_location_books_root",
            Self::OpenLocationDesktop => "open_location_desktop",
            Self::OpenLocationPictures => "open_location_pictures",
            Self::OpenLocationDownloads => "open_location_downloads",
            Self::GridToggleDetails => "grid_toggle_details",
            Self::GridToggleSnapshotLock => "grid_toggle_snapshot_lock",
            Self::GridToggleCheck => "grid_toggle_check",
            Self::GridSelectAll => "grid_select_all",
            Self::GridOrganizeFiles => "grid_organize_files",
            Self::GridOpenSelectedAsPage => "grid_open_selected_as_page",
            Self::GridOpenSelectedAsList => "grid_open_selected_as_list",
            Self::GridScrollTop => "grid_scroll_top",
            Self::GridScrollBottom => "grid_scroll_bottom",
            Self::GridMoveFirst => "grid_move_first",
            Self::GridMoveLast => "grid_move_last",
            Self::GridColumnCount1 => "grid_column_count_1",
            Self::GridColumnCount2 => "grid_column_count_2",
            Self::GridColumnCount3 => "grid_column_count_3",
            Self::GridColumnCount4 => "grid_column_count_4",
            Self::GridColumnCount5 => "grid_column_count_5",
            Self::GridColumnCount6 => "grid_column_count_6",
            Self::GridColumnCount7 => "grid_column_count_7",
            Self::GridColumnCount8 => "grid_column_count_8",
            Self::GridColumnCount9 => "grid_column_count_9",
            Self::GridColumnCount10 => "grid_column_count_10",
            Self::GridColumnCount11 => "grid_column_count_11",
            Self::GridColumnCount12 => "grid_column_count_12",
            Self::GridColumnCount13 => "grid_column_count_13",
            Self::GridColumnCount14 => "grid_column_count_14",
            Self::GridColumnCount15 => "grid_column_count_15",
            Self::GridColumnCount16 => "grid_column_count_16",
            Self::GridColumnCount17 => "grid_column_count_17",
            Self::GridColumnCount18 => "grid_column_count_18",
            Self::GridColumnCount19 => "grid_column_count_19",
            Self::GridColumnCount20 => "grid_column_count_20",
            Self::GridHistoryBack => "grid_history_back",
            Self::GridHistoryForward => "grid_history_forward",
            Self::GridParentFolder => "grid_parent_folder",
            Self::GridPhysicalParentFolder => "grid_physical_parent_folder",
            Self::TreeFolderPrev => "tree_folder_prev",
            Self::TreeFolderNext => "tree_folder_next",
            Self::SiblingFolderPrev => "sibling_folder_prev",
            Self::SiblingFolderNext => "sibling_folder_next",
            Self::ImageHome => "image_home",
            Self::ImagePageOverview => "image_page_overview",
            Self::ImageEnd => "image_end",
            Self::ImageSpreadShiftLeft => "image_spread_shift_left",
            Self::ImageSpreadShiftRight => "image_spread_shift_right",
            Self::ImageSpreadShiftPrev => "image_spread_shift_prev",
            Self::ImageSpreadShiftNext => "image_spread_shift_next",
            Self::ImageSpreadStepPrev => "image_spread_step_prev",
            Self::ImageSpreadStepNext => "image_spread_step_next",
            Self::ImageRotateLeft => "image_rotate_left",
            Self::ImageRotateRight => "image_rotate_right",
            Self::ImageCapture => "image_capture",
            Self::ImageToggleMetadata => "image_toggle_metadata",
            Self::ImageSlideshow => "image_slideshow",
            Self::ImageZoomMode => "image_zoom_mode",
            Self::ImagePixelGrid => "image_pixel_grid",
            Self::ImageBackgroundCycle => "image_background_cycle",
            Self::ImageFitModeCycle => "image_fit_mode_cycle",
            Self::ImageComparePin => "image_compare_pin",
            Self::CopyFiles => "copy_files",
            Self::CopyEditedImage => "copy_edited_image",
            Self::ImageCopyToClipboard => "image_copy_to_clipboard",
            Self::ImageOpenFolder => "image_open_folder",
            Self::ImageCopyPath => "image_copy_path",
            Self::ImageCopyFileName => "image_copy_file_name",
            Self::VideoCapture => "video_capture",
            Self::VideoMute => "video_mute",
            Self::VideoLoop => "video_loop",
            Self::VideoBookmark => "video_bookmark",
            Self::VideoMarkerPrev => "video_marker_prev",
            Self::VideoMarkerNext => "video_marker_next",
            Self::VideoTileMode => "video_tile_mode",
            Self::VideoExternalPlayer => "video_external_player",
            Self::VideoSeekBackSmall => "video_seek_back_small",
            Self::VideoSeekForwardSmall => "video_seek_forward_small",
            Self::VideoSeekBackMedium => "video_seek_back_medium",
            Self::VideoSeekForwardMedium => "video_seek_forward_medium",
            Self::VideoSeekBackLarge => "video_seek_back_large",
            Self::VideoSeekForwardLarge => "video_seek_forward_large",
            Self::Unknown(s) => s.as_str(),
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        if let Some(name) = s.trim().strip_prefix("key:") {
            return crate::keymap::KeyAction::parse_ini_name(name).map(Self::Key);
        }
        let key = s.trim().to_ascii_lowercase();
        if let Some(entry) = Self::SCRIPT_SLOTS
            .iter()
            .find(|entry| entry.1 == key.as_str())
        {
            return Some(entry.0.clone());
        }
        if let Some(entry) = Self::COLLECTION_SLOTS
            .iter()
            .chain(Self::BOOK_SLOTS.iter())
            .find(|entry| entry.1 == key.as_str())
        {
            return Some(entry.0.clone());
        }
        if let Some(index) = Self::FAVORITE_SLOT_STRINGS
            .iter()
            .position(|value| *value == key.as_str())
        {
            return Self::favorite_slot_action(index + 1);
        }
        if let Some(index) = Self::DRIVE_STRINGS
            .iter()
            .position(|value| *value == key.as_str())
        {
            return Self::drive_action((b'C' + index as u8) as char);
        }
        Some(match key.as_str() {
            "none" | "" => Self::None,
            "add_to_book" => Self::AddToBook,
            "add_to_collection" => Self::AddToCollection,
            "pin_representative_thumb" => Self::PinRepresentativeThumb,
            "toggle_detached_viewer" => Self::ToggleDetachedViewer,
            "toggle_window_mode" => Self::ToggleWindowMode,
            "toggle_maximize" => Self::ToggleMaximize,
            "minimize_window" => Self::MinimizeWindow,
            "close_main_window" => Self::CloseMainWindow,
            "quit_application" => Self::QuitApplication,
            "close_fullscreen" => Self::CloseFullscreen,
            "open_preferences" => Self::OpenPreferences,
            "open_operation_customize" => Self::OpenOperationCustomize,
            "clear_recent_folders" => Self::ClearRecentFolders,
            "clear_search_input_history" => Self::ClearSearchInputHistory,
            "clear_reading_history" => Self::ClearReadingHistory,
            "clear_quick_folder_slots" => Self::ClearQuickFolderSlots,
            "cycle_favorite" => Self::CycleFavorite,
            "collection_prev" => Self::CollectionPrev,
            "collection_next" => Self::CollectionNext,
            "book_prev" => Self::BookPrev,
            "book_next" => Self::BookNext,
            "open_location_drive_list" => Self::OpenLocationDriveList,
            "open_location_reading_history" => Self::OpenLocationReadingHistory,
            "open_location_rating_1" => Self::OpenLocationRating1,
            "open_location_rating_2" => Self::OpenLocationRating2,
            "open_location_rating_3" => Self::OpenLocationRating3,
            "open_location_rating_4" => Self::OpenLocationRating4,
            "open_location_rating_5" => Self::OpenLocationRating5,
            "open_location_books_root" => Self::OpenLocationBooksRoot,
            "open_location_desktop" => Self::OpenLocationDesktop,
            "open_location_pictures" => Self::OpenLocationPictures,
            "open_location_downloads" => Self::OpenLocationDownloads,
            "grid_toggle_details" => Self::GridToggleDetails,
            "grid_toggle_snapshot_lock" => Self::GridToggleSnapshotLock,
            "grid_toggle_check" => Self::GridToggleCheck,
            "grid_select_all" => Self::GridSelectAll,
            "grid_organize_files" => Self::GridOrganizeFiles,
            "grid_open_selected_as_page" => Self::GridOpenSelectedAsPage,
            "grid_open_selected_as_list" => Self::GridOpenSelectedAsList,
            "grid_scroll_top" => Self::GridScrollTop,
            "grid_scroll_bottom" => Self::GridScrollBottom,
            "grid_move_first" => Self::GridMoveFirst,
            "grid_move_last" => Self::GridMoveLast,
            "grid_column_count_1" => Self::GridColumnCount1,
            "grid_column_count_2" => Self::GridColumnCount2,
            "grid_column_count_3" => Self::GridColumnCount3,
            "grid_column_count_4" => Self::GridColumnCount4,
            "grid_column_count_5" => Self::GridColumnCount5,
            "grid_column_count_6" => Self::GridColumnCount6,
            "grid_column_count_7" => Self::GridColumnCount7,
            "grid_column_count_8" => Self::GridColumnCount8,
            "grid_column_count_9" => Self::GridColumnCount9,
            "grid_column_count_10" => Self::GridColumnCount10,
            "grid_column_count_11" => Self::GridColumnCount11,
            "grid_column_count_12" => Self::GridColumnCount12,
            "grid_column_count_13" => Self::GridColumnCount13,
            "grid_column_count_14" => Self::GridColumnCount14,
            "grid_column_count_15" => Self::GridColumnCount15,
            "grid_column_count_16" => Self::GridColumnCount16,
            "grid_column_count_17" => Self::GridColumnCount17,
            "grid_column_count_18" => Self::GridColumnCount18,
            "grid_column_count_19" => Self::GridColumnCount19,
            "grid_column_count_20" => Self::GridColumnCount20,
            "grid_history_back" => Self::GridHistoryBack,
            "grid_history_forward" => Self::GridHistoryForward,
            "grid_parent_folder" => Self::GridParentFolder,
            "grid_physical_parent_folder" => Self::GridPhysicalParentFolder,
            "tree_folder_prev" => Self::TreeFolderPrev,
            "tree_folder_next" => Self::TreeFolderNext,
            "sibling_folder_prev" => Self::SiblingFolderPrev,
            "sibling_folder_next" => Self::SiblingFolderNext,
            "image_home" => Self::ImageHome,
            "image_page_overview" => Self::ImagePageOverview,
            "image_end" => Self::ImageEnd,
            "image_spread_shift_left" => Self::ImageSpreadShiftLeft,
            "image_spread_shift_right" => Self::ImageSpreadShiftRight,
            "image_spread_shift_prev" => Self::ImageSpreadShiftPrev,
            "image_spread_shift_next" => Self::ImageSpreadShiftNext,
            "image_spread_step_prev" => Self::ImageSpreadStepPrev,
            "image_spread_step_next" => Self::ImageSpreadStepNext,
            "image_rotate_left" => Self::ImageRotateLeft,
            "image_rotate_right" => Self::ImageRotateRight,
            "image_capture" => Self::ImageCapture,
            "image_toggle_metadata" => Self::ImageToggleMetadata,
            "image_slideshow" => Self::ImageSlideshow,
            "image_zoom_mode" => Self::ImageZoomMode,
            "image_pixel_grid" => Self::ImagePixelGrid,
            "image_background_cycle" => Self::ImageBackgroundCycle,
            "image_fit_mode_cycle" => Self::ImageFitModeCycle,
            "image_compare_pin" => Self::ImageComparePin,
            "copy_files" => Self::CopyFiles,
            "copy_edited_image" => Self::CopyEditedImage,
            "image_copy_to_clipboard" => Self::ImageCopyToClipboard,
            "image_open_folder" => Self::ImageOpenFolder,
            "image_copy_path" => Self::ImageCopyPath,
            "image_copy_file_name" => Self::ImageCopyFileName,
            "video_capture" => Self::VideoCapture,
            "video_mute" => Self::VideoMute,
            "video_loop" => Self::VideoLoop,
            "video_bookmark" => Self::VideoBookmark,
            "video_marker_prev" => Self::VideoMarkerPrev,
            "video_marker_next" => Self::VideoMarkerNext,
            "video_tile_mode" => Self::VideoTileMode,
            "video_external_player" => Self::VideoExternalPlayer,
            "video_seek_back_small" => Self::VideoSeekBackSmall,
            "video_seek_forward_small" => Self::VideoSeekForwardSmall,
            "video_seek_back_medium" => Self::VideoSeekBackMedium,
            "video_seek_forward_medium" => Self::VideoSeekForwardMedium,
            "video_seek_back_large" => Self::VideoSeekBackLarge,
            "video_seek_forward_large" => Self::VideoSeekForwardLarge,
            _ => return None,
        })
    }

    pub fn label_for_context(&self, context: RingShortcutContext) -> &'static str {
        if let Some(action) = self.script_slot_key_action() {
            return action.description();
        }
        if let Some(action) = self.saved_group_key_action() {
            return action.description();
        }
        if let Some(slot) = self.favorite_slot_number() {
            return Self::FAVORITE_SLOT_LABELS[slot - 1];
        }
        if let Some(letter) = self.drive_letter() {
            return Self::DRIVE_LABELS[(letter as u8 - b'C') as usize];
        }
        if let Some(stars) = self.location_rating_stars() {
            return match stars {
                1 => "★1一覧",
                2 => "★2一覧",
                3 => "★3一覧",
                4 => "★4一覧",
                5 => "★5一覧",
                _ => unreachable!("rating stars are constrained to 1..=5"),
            };
        }
        match self {
            Self::None => "なし",
            Self::AddToBook => match context {
                RingShortcutContext::VideoFullscreen => "本棚に追加 (フレーム)",
                _ => "本棚に追加",
            },
            Self::AddToCollection => "追加先のコレクションに追加",
            Self::PinRepresentativeThumb => match context {
                RingShortcutContext::VideoFullscreen => "代表フレームにピン留め",
                _ => "代表サムネにピン留め",
            },
            Self::ToggleDetachedViewer => "別ウィンドウ ON/OFF",
            Self::ToggleWindowMode => "ウィンドウ/全画面切替",
            Self::ToggleMaximize => "ウィンドウ最大化/復元",
            Self::MinimizeWindow => "ウィンドウ最小化",
            Self::CloseMainWindow => "メインウィンドウを閉じる",
            Self::QuitApplication => "アプリを終了する",
            Self::CloseFullscreen => match context {
                RingShortcutContext::ImageFullscreen => "画像フルスクリーンを閉じる",
                RingShortcutContext::VideoFullscreen => "動画フルスクリーンを閉じる",
                RingShortcutContext::Grid => "閉じる",
            },
            Self::OpenPreferences => "環境設定を開く",
            Self::OpenOperationCustomize => "操作カスタマイズを開く",
            Self::ClearRecentFolders => "最近開いたフォルダ履歴をクリア",
            Self::ClearSearchInputHistory => "検索欄の入力履歴をすべて消去",
            Self::ClearReadingHistory => "閲覧履歴をすべてクリア",
            Self::ClearQuickFolderSlots => "A/B の記憶した場所と一覧位置をクリア",
            Self::CycleFavorite => "お気に入りを選ぶ",
            Self::CollectionPrev
            | Self::CollectionNext
            | Self::BookPrev
            | Self::BookNext
            | Self::ScriptSlot1
            | Self::ScriptSlot2
            | Self::ScriptSlot3
            | Self::ScriptSlot4
            | Self::ScriptSlot5
            | Self::ScriptSlot6
            | Self::ScriptSlot7
            | Self::ScriptSlot8
            | Self::ScriptSlot9
            | Self::ScriptSlot10
            | Self::ScriptSlot11
            | Self::ScriptSlot12
            | Self::ScriptSlot13
            | Self::ScriptSlot14
            | Self::ScriptSlot15
            | Self::ScriptSlot16
            | Self::ScriptSlot17
            | Self::ScriptSlot18
            | Self::ScriptSlot19
            | Self::ScriptSlot20
            | Self::OpenCollection1
            | Self::OpenCollection2
            | Self::OpenCollection3
            | Self::OpenCollection4
            | Self::OpenCollection5
            | Self::OpenCollection6
            | Self::OpenCollection7
            | Self::OpenCollection8
            | Self::OpenCollection9
            | Self::OpenCollection10
            | Self::OpenCollection11
            | Self::OpenCollection12
            | Self::OpenCollection13
            | Self::OpenCollection14
            | Self::OpenCollection15
            | Self::OpenCollection16
            | Self::OpenCollection17
            | Self::OpenCollection18
            | Self::OpenCollection19
            | Self::OpenCollection20
            | Self::OpenBook1
            | Self::OpenBook2
            | Self::OpenBook3
            | Self::OpenBook4
            | Self::OpenBook5
            | Self::OpenBook6
            | Self::OpenBook7
            | Self::OpenBook8
            | Self::OpenBook9
            | Self::OpenBook10
            | Self::OpenBook11
            | Self::OpenBook12
            | Self::OpenBook13
            | Self::OpenBook14
            | Self::OpenBook15
            | Self::OpenBook16
            | Self::OpenBook17
            | Self::OpenBook18
            | Self::OpenBook19
            | Self::OpenBook20
            | Self::OpenFavorite1
            | Self::OpenFavorite2
            | Self::OpenFavorite3
            | Self::OpenFavorite4
            | Self::OpenFavorite5
            | Self::OpenFavorite6
            | Self::OpenFavorite7
            | Self::OpenFavorite8
            | Self::OpenFavorite9
            | Self::OpenFavorite10
            | Self::OpenFavorite11
            | Self::OpenFavorite12
            | Self::OpenFavorite13
            | Self::OpenFavorite14
            | Self::OpenFavorite15
            | Self::OpenFavorite16
            | Self::OpenFavorite17
            | Self::OpenFavorite18
            | Self::OpenFavorite19
            | Self::OpenFavorite20
            | Self::OpenDriveC
            | Self::OpenDriveD
            | Self::OpenDriveE
            | Self::OpenDriveF
            | Self::OpenDriveG
            | Self::OpenDriveH
            | Self::OpenDriveI
            | Self::OpenDriveJ
            | Self::OpenDriveK
            | Self::OpenDriveL
            | Self::OpenDriveM
            | Self::OpenDriveN
            | Self::OpenDriveO
            | Self::OpenDriveP
            | Self::OpenDriveQ
            | Self::OpenDriveR
            | Self::OpenDriveS
            | Self::OpenDriveT
            | Self::OpenDriveU
            | Self::OpenDriveV
            | Self::OpenDriveW
            | Self::OpenDriveX
            | Self::OpenDriveY
            | Self::OpenDriveZ
            | Self::OpenLocationRating1
            | Self::OpenLocationRating2
            | Self::OpenLocationRating3
            | Self::OpenLocationRating4
            | Self::OpenLocationRating5 => unreachable!("handled by compact label helpers"),
            Self::OpenLocationDriveList => "ドライブ一覧",
            Self::OpenLocationReadingHistory => "閲覧履歴",
            Self::OpenLocationBooksRoot => "本棚フォルダ",
            Self::OpenLocationDesktop => "デスクトップ",
            Self::OpenLocationPictures => "ピクチャ",
            Self::OpenLocationDownloads => "ダウンロード",
            Self::GridToggleDetails => "表示/詳細",
            Self::GridToggleSnapshotLock => "★固定",
            Self::GridToggleCheck => "チェック ON/OFF",
            Self::GridSelectAll => "表示中を全チェック",
            Self::GridOrganizeFiles => "ファイル整理先…",
            Self::GridOpenSelectedAsPage => "ページを開く",
            Self::GridOpenSelectedAsList => "一覧を開く",
            Self::GridScrollTop => "一覧の先頭へスクロール",
            Self::GridScrollBottom => "一覧の末尾へスクロール",
            Self::GridMoveFirst => "先頭の項目へ移動 (Home)",
            Self::GridMoveLast => "末尾の項目へ移動 (End)",
            Self::GridColumnCount1 => "サムネイル 1列",
            Self::GridColumnCount2 => "サムネイル 2列",
            Self::GridColumnCount3 => "サムネイル 3列",
            Self::GridColumnCount4 => "サムネイル 4列",
            Self::GridColumnCount5 => "サムネイル 5列",
            Self::GridColumnCount6 => "サムネイル 6列",
            Self::GridColumnCount7 => "サムネイル 7列",
            Self::GridColumnCount8 => "サムネイル 8列",
            Self::GridColumnCount9 => "サムネイル 9列",
            Self::GridColumnCount10 => "サムネイル 10列",
            Self::GridColumnCount11 => "サムネイル 11列",
            Self::GridColumnCount12 => "サムネイル 12列",
            Self::GridColumnCount13 => "サムネイル 13列",
            Self::GridColumnCount14 => "サムネイル 14列",
            Self::GridColumnCount15 => "サムネイル 15列",
            Self::GridColumnCount16 => "サムネイル 16列",
            Self::GridColumnCount17 => "サムネイル 17列",
            Self::GridColumnCount18 => "サムネイル 18列",
            Self::GridColumnCount19 => "サムネイル 19列",
            Self::GridColumnCount20 => "サムネイル 20列",
            Self::GridHistoryBack => "フォルダ履歴 戻る",
            Self::GridHistoryForward => "フォルダ履歴 進む",
            Self::GridParentFolder => "親フォルダへ",
            Self::GridPhysicalParentFolder => "実際の親フォルダへ移動",
            Self::TreeFolderPrev => "ツリー順 前フォルダ",
            Self::TreeFolderNext => "ツリー順 次フォルダ",
            Self::SiblingFolderPrev => "兄弟フォルダ 前",
            Self::SiblingFolderNext => "兄弟フォルダ 次",
            Self::ImageHome => "先頭へ (Home)",
            Self::ImagePageOverview => crate::keymap::KeyAction::FsPageOverviewToggle.description(),
            Self::ImageEnd => "末尾へ (End)",
            Self::ImageSpreadShiftLeft => "見開き 1Pずらし 左",
            Self::ImageSpreadShiftRight => "見開き 1Pずらし 右",
            Self::ImageSpreadShiftPrev => "見開き 1Pずらし 前",
            Self::ImageSpreadShiftNext => "見開き 1Pずらし 次",
            Self::ImageSpreadStepPrev => "見開きのまま 1 ページ戻る",
            Self::ImageSpreadStepNext => "見開きのまま 1 ページ進む",
            Self::ImageRotateLeft => "回転 L",
            Self::ImageRotateRight => "回転 R",
            Self::ImageCapture => "キャプチャ保存",
            Self::ImageToggleMetadata => "パネル表示モード",
            Self::ImageSlideshow => "スライドショー",
            Self::ImageZoomMode => "全画面ズームモード",
            Self::ImagePixelGrid => "ピクセルグリッド",
            Self::ImageBackgroundCycle => "背景色サイクル",
            Self::ImageFitModeCycle => "ズーム/フィット方式を切り替える",
            Self::ImageComparePin => "比較ピン",
            Self::CopyFiles => "実ファイル/実フォルダをコピー",
            Self::CopyEditedImage => "編集を反映した画像をコピー",
            Self::ImageCopyToClipboard => "画像をクリップボードにコピー",
            Self::ImageOpenFolder => "このフォルダをエクスプローラで開く",
            Self::ImageCopyPath => "パスをコピー",
            Self::ImageCopyFileName => "ファイル名をコピー",
            Self::VideoCapture => "キャプチャ保存",
            Self::VideoMute => "ミュート",
            Self::VideoLoop => "ループ",
            Self::VideoBookmark => "ブックマーク追加",
            Self::VideoMarkerPrev => "前のマーカー",
            Self::VideoMarkerNext => "次のマーカー",
            Self::VideoTileMode => "タイルモード",
            Self::VideoExternalPlayer => "外部プレイヤーで開く",
            Self::VideoSeekBackSmall => "小シークで戻す",
            Self::VideoSeekForwardSmall => "小シークで進める",
            Self::VideoSeekBackMedium => "中シークで戻す",
            Self::VideoSeekForwardMedium => "中シークで進める",
            Self::VideoSeekBackLarge => "大シークで戻す",
            Self::VideoSeekForwardLarge => "大シークで進める",
            Self::Key(action) => action.description(),
            Self::Unknown(_) => "不明なアクション",
        }
    }

    pub fn is_valid_for_context(&self, context: RingShortcutContext) -> bool {
        if self.is_location_navigation_action() || self.script_slot_key_action().is_some() {
            return true;
        }
        match context {
            RingShortcutContext::Grid => matches!(
                self,
                Self::None
                    | Self::ToggleMaximize
                    | Self::MinimizeWindow
                    | Self::CloseMainWindow
                    | Self::QuitApplication
                    | Self::OpenPreferences
                    | Self::OpenOperationCustomize
                    | Self::ClearRecentFolders
                    | Self::ClearSearchInputHistory
                    | Self::ClearReadingHistory
                    | Self::ClearQuickFolderSlots
                    | Self::AddToBook
                    | Self::AddToCollection
                    | Self::PinRepresentativeThumb
                    | Self::CycleFavorite
                    | Self::GridToggleDetails
                    | Self::GridToggleSnapshotLock
                    | Self::GridToggleCheck
                    | Self::GridSelectAll
                    | Self::GridOrganizeFiles
                    | Self::GridOpenSelectedAsPage
                    | Self::GridOpenSelectedAsList
                    | Self::GridScrollTop
                    | Self::GridScrollBottom
                    | Self::GridMoveFirst
                    | Self::GridMoveLast
                    | Self::GridColumnCount1
                    | Self::GridColumnCount2
                    | Self::GridColumnCount3
                    | Self::GridColumnCount4
                    | Self::GridColumnCount5
                    | Self::GridColumnCount6
                    | Self::GridColumnCount7
                    | Self::GridColumnCount8
                    | Self::GridColumnCount9
                    | Self::GridColumnCount10
                    | Self::GridColumnCount11
                    | Self::GridColumnCount12
                    | Self::GridColumnCount13
                    | Self::GridColumnCount14
                    | Self::GridColumnCount15
                    | Self::GridColumnCount16
                    | Self::GridColumnCount17
                    | Self::GridColumnCount18
                    | Self::GridColumnCount19
                    | Self::GridColumnCount20
                    | Self::GridHistoryBack
                    | Self::GridHistoryForward
                    | Self::GridParentFolder
                    | Self::GridPhysicalParentFolder
                    | Self::TreeFolderPrev
                    | Self::TreeFolderNext
                    | Self::SiblingFolderPrev
                    | Self::SiblingFolderNext
                    | Self::CopyFiles
                    | Self::ImageCopyPath
                    | Self::ImageCopyFileName
                    | Self::ImageCopyToClipboard
                    | Self::CopyEditedImage
            ),
            RingShortcutContext::ImageFullscreen => matches!(
                self,
                Self::None
                    | Self::AddToBook
                    | Self::AddToCollection
                    | Self::PinRepresentativeThumb
                    | Self::ToggleDetachedViewer
                    | Self::ToggleWindowMode
                    | Self::MinimizeWindow
                    | Self::QuitApplication
                    | Self::CloseFullscreen
                    | Self::CycleFavorite
                    | Self::GridHistoryBack
                    | Self::GridHistoryForward
                    | Self::TreeFolderPrev
                    | Self::TreeFolderNext
                    | Self::SiblingFolderPrev
                    | Self::SiblingFolderNext
                    | Self::ImageHome
                    | Self::ImagePageOverview
                    | Self::ImageEnd
                    | Self::ImageSpreadShiftLeft
                    | Self::ImageSpreadShiftRight
                    | Self::ImageSpreadShiftPrev
                    | Self::ImageSpreadShiftNext
                    | Self::ImageSpreadStepPrev
                    | Self::ImageSpreadStepNext
                    | Self::ImageRotateLeft
                    | Self::ImageRotateRight
                    | Self::ImageCapture
                    | Self::ImageToggleMetadata
                    | Self::ImageSlideshow
                    | Self::ImageZoomMode
                    | Self::ImagePixelGrid
                    | Self::ImageBackgroundCycle
                    | Self::ImageFitModeCycle
                    | Self::ImageComparePin
                    | Self::CopyFiles
                    | Self::CopyEditedImage
                    | Self::ImageCopyToClipboard
                    | Self::ImageOpenFolder
                    | Self::ImageCopyPath
                    | Self::ImageCopyFileName
            ),
            RingShortcutContext::VideoFullscreen => matches!(
                self,
                Self::None
                    | Self::AddToBook
                    | Self::AddToCollection
                    | Self::PinRepresentativeThumb
                    | Self::ToggleDetachedViewer
                    | Self::ToggleWindowMode
                    | Self::MinimizeWindow
                    | Self::QuitApplication
                    | Self::CloseFullscreen
                    | Self::CycleFavorite
                    | Self::GridHistoryBack
                    | Self::GridHistoryForward
                    | Self::TreeFolderPrev
                    | Self::TreeFolderNext
                    | Self::SiblingFolderPrev
                    | Self::SiblingFolderNext
                    | Self::VideoCapture
                    | Self::VideoMute
                    | Self::VideoLoop
                    | Self::VideoBookmark
                    | Self::VideoMarkerPrev
                    | Self::VideoMarkerNext
                    | Self::VideoTileMode
                    | Self::VideoExternalPlayer
                    | Self::VideoSeekBackSmall
                    | Self::VideoSeekForwardSmall
                    | Self::VideoSeekBackMedium
                    | Self::VideoSeekForwardMedium
                    | Self::VideoSeekBackLarge
                    | Self::VideoSeekForwardLarge
            ),
        }
    }

    pub fn is_valid_for_mouse_button_context(&self, context: RingShortcutContext) -> bool {
        self.is_valid_for_context(context)
            && (context == RingShortcutContext::Grid || !self.is_location_navigation_action())
    }

    /// Whether this action may be selected for a physical Back / Forward / Middle button.
    ///
    /// Assignment and execution share the serialized context-validity contract. Video seek is
    /// exposed for the next-version verification build while producer provenance remains opt-in;
    /// this policy must not add route-specific filtering or erase an existing user's choice.
    pub fn is_available_for_mouse_button_assignment(&self, context: RingShortcutContext) -> bool {
        self.is_valid_for_mouse_button_context(context)
    }

    pub fn is_valid_for_right_drag_context(&self, context: RightDragContext) -> bool {
        self.is_valid_for_context(context.gesture_action_context())
            && !(context == RightDragContext::EditMode
                && matches!(
                    self,
                    Self::CloseMainWindow | Self::QuitApplication | Self::ImageFitModeCycle
                ))
    }

    pub fn available_for_context(context: RingShortcutContext) -> Vec<Self> {
        let mut actions = match context {
            RingShortcutContext::Grid => vec![
                Self::None,
                Self::ToggleMaximize,
                Self::MinimizeWindow,
                Self::CloseMainWindow,
                Self::QuitApplication,
                Self::OpenPreferences,
                Self::OpenOperationCustomize,
                Self::ClearRecentFolders,
                Self::ClearSearchInputHistory,
                Self::ClearReadingHistory,
                Self::ClearQuickFolderSlots,
                Self::AddToBook,
                Self::AddToCollection,
                Self::PinRepresentativeThumb,
                Self::CycleFavorite,
                Self::GridToggleDetails,
                Self::GridToggleSnapshotLock,
                Self::GridToggleCheck,
                Self::GridSelectAll,
                Self::GridOrganizeFiles,
                Self::GridOpenSelectedAsPage,
                Self::GridOpenSelectedAsList,
                Self::GridScrollTop,
                Self::GridScrollBottom,
                Self::GridMoveFirst,
                Self::GridMoveLast,
                Self::GridColumnCount1,
                Self::GridColumnCount2,
                Self::GridColumnCount3,
                Self::GridColumnCount4,
                Self::GridColumnCount5,
                Self::GridColumnCount6,
                Self::GridColumnCount7,
                Self::GridColumnCount8,
                Self::GridColumnCount9,
                Self::GridColumnCount10,
                Self::GridColumnCount11,
                Self::GridColumnCount12,
                Self::GridColumnCount13,
                Self::GridColumnCount14,
                Self::GridColumnCount15,
                Self::GridColumnCount16,
                Self::GridColumnCount17,
                Self::GridColumnCount18,
                Self::GridColumnCount19,
                Self::GridColumnCount20,
                Self::GridHistoryBack,
                Self::GridHistoryForward,
                Self::GridParentFolder,
                Self::GridPhysicalParentFolder,
                Self::TreeFolderPrev,
                Self::TreeFolderNext,
                Self::SiblingFolderPrev,
                Self::SiblingFolderNext,
                Self::CopyFiles,
                Self::ImageCopyPath,
                Self::ImageCopyFileName,
                Self::ImageCopyToClipboard,
                Self::CopyEditedImage,
            ],
            RingShortcutContext::ImageFullscreen => vec![
                Self::None,
                Self::AddToBook,
                Self::AddToCollection,
                Self::PinRepresentativeThumb,
                Self::ToggleWindowMode,
                Self::ToggleDetachedViewer,
                Self::MinimizeWindow,
                Self::QuitApplication,
                Self::CloseFullscreen,
                Self::CycleFavorite,
                Self::GridHistoryBack,
                Self::GridHistoryForward,
                Self::TreeFolderPrev,
                Self::TreeFolderNext,
                Self::SiblingFolderPrev,
                Self::SiblingFolderNext,
                Self::ImageHome,
                Self::ImagePageOverview,
                Self::ImageEnd,
                Self::ImageSpreadShiftLeft,
                Self::ImageSpreadShiftRight,
                Self::ImageSpreadShiftPrev,
                Self::ImageSpreadShiftNext,
                Self::ImageSpreadStepPrev,
                Self::ImageSpreadStepNext,
                Self::ImageRotateLeft,
                Self::ImageRotateRight,
                Self::ImageCapture,
                Self::ImageToggleMetadata,
                Self::ImageSlideshow,
                Self::ImageZoomMode,
                Self::ImagePixelGrid,
                Self::ImageBackgroundCycle,
                Self::ImageFitModeCycle,
                Self::ImageComparePin,
                Self::CopyFiles,
                Self::CopyEditedImage,
                Self::ImageCopyToClipboard,
                Self::ImageOpenFolder,
                Self::ImageCopyPath,
                Self::ImageCopyFileName,
            ],
            RingShortcutContext::VideoFullscreen => vec![
                Self::None,
                Self::AddToBook,
                Self::AddToCollection,
                Self::PinRepresentativeThumb,
                Self::ToggleWindowMode,
                Self::ToggleDetachedViewer,
                Self::MinimizeWindow,
                Self::QuitApplication,
                Self::CloseFullscreen,
                Self::CycleFavorite,
                Self::GridHistoryBack,
                Self::GridHistoryForward,
                Self::TreeFolderPrev,
                Self::TreeFolderNext,
                Self::SiblingFolderPrev,
                Self::SiblingFolderNext,
                Self::VideoCapture,
                Self::VideoMute,
                Self::VideoLoop,
                Self::VideoBookmark,
                Self::VideoMarkerPrev,
                Self::VideoMarkerNext,
                Self::VideoTileMode,
                Self::VideoExternalPlayer,
                Self::VideoSeekBackSmall,
                Self::VideoSeekForwardSmall,
                Self::VideoSeekBackMedium,
                Self::VideoSeekForwardMedium,
                Self::VideoSeekBackLarge,
                Self::VideoSeekForwardLarge,
            ],
        };
        actions.extend(Self::location_navigation_actions());
        actions.extend(Self::SCRIPT_SLOTS.iter().map(|entry| entry.0.clone()));
        actions
    }

    pub fn available_for_mouse_button_context(context: RingShortcutContext) -> Vec<Self> {
        Self::available_for_context(context)
            .into_iter()
            .filter(|action| action.is_available_for_mouse_button_assignment(context))
            .collect()
    }

    pub fn available_for_right_drag_context(context: RightDragContext) -> Vec<Self> {
        Self::available_for_context(context.gesture_action_context())
            .into_iter()
            .filter(|action| action.is_valid_for_right_drag_context(context))
            .collect()
    }
}

pub fn ring_bindings_for_key_action(
    action: crate::keymap::KeyAction,
) -> Vec<(RingShortcutContext, RingActionId)> {
    let mut out = Vec::new();
    if matches!(
        action,
        crate::keymap::KeyAction::GridMinimizeWindow
            | crate::keymap::KeyAction::FsMinimizeWindow
            | crate::keymap::KeyAction::GridCloseMainWindow
            | crate::keymap::KeyAction::GridQuitApplication
            | crate::keymap::KeyAction::FsQuitApplication
            | crate::keymap::KeyAction::GridToggleSnapshotLock
            | crate::keymap::KeyAction::GridScrollTop
            | crate::keymap::KeyAction::GridScrollBottom
            | crate::keymap::KeyAction::GridOpenFavoritePicker
            | crate::keymap::KeyAction::FsOpenFavoritePicker
            | crate::keymap::KeyAction::FsZoomModeToggle
    ) {
        for &context in RingShortcutContext::all() {
            let screen = match context {
                RingShortcutContext::Grid => crate::keymap::OperationScreenId::Grid,
                RingShortcutContext::ImageFullscreen => crate::keymap::OperationScreenId::Image,
                RingShortcutContext::VideoFullscreen => crate::keymap::OperationScreenId::Video,
            };
            if crate::assigned_route::action_screens(action).contains(&screen) {
                let canonical = crate::assigned_route::canonical(
                    RingActionId::Key(action),
                    screen,
                    crate::assigned_route::AssignmentInput::Ring,
                );
                push_ring_binding_if_available(&mut out, context, canonical);
            }
        }
        return out;
    }
    if action == crate::keymap::KeyAction::FsOpenFolderInExplorer {
        push_ring_binding_if_available(
            &mut out,
            RingShortcutContext::ImageFullscreen,
            RingActionId::ImageOpenFolder,
        );
        return out;
    }

    if let Some(ring_action) = RingActionId::for_script_slot_key_action(action)
        .or_else(|| RingActionId::for_saved_group_key_action(action))
    {
        for &context in RingShortcutContext::all() {
            push_ring_binding_if_available(&mut out, context, ring_action.clone());
        }
        return out;
    }
    if action == crate::keymap::KeyAction::FsPageOverviewToggle {
        push_ring_binding_if_available(
            &mut out,
            RingShortcutContext::ImageFullscreen,
            RingActionId::ImagePageOverview,
        );
        return out;
    }
    if let Some(slot) = action.favorite_slot_number()
        && let Some(ring_action) = RingActionId::favorite_slot_action(slot)
    {
        push_ring_binding_if_available(&mut out, RingShortcutContext::Grid, ring_action.clone());
        push_ring_binding_if_available(
            &mut out,
            RingShortcutContext::ImageFullscreen,
            ring_action.clone(),
        );
        push_ring_binding_if_available(&mut out, RingShortcutContext::VideoFullscreen, ring_action);
        return out;
    }
    if let Some(letter) = action.drive_letter()
        && let Some(ring_action) = RingActionId::drive_action(letter)
    {
        push_ring_binding_if_available(&mut out, RingShortcutContext::Grid, ring_action.clone());
        push_ring_binding_if_available(
            &mut out,
            RingShortcutContext::ImageFullscreen,
            ring_action.clone(),
        );
        push_ring_binding_if_available(&mut out, RingShortcutContext::VideoFullscreen, ring_action);
        return out;
    }
    if let Some(ring_action) = location_ring_action_for_key_action(action) {
        push_ring_binding_if_available(&mut out, RingShortcutContext::Grid, ring_action.clone());
        push_ring_binding_if_available(
            &mut out,
            RingShortcutContext::ImageFullscreen,
            ring_action.clone(),
        );
        push_ring_binding_if_available(&mut out, RingShortcutContext::VideoFullscreen, ring_action);
        return out;
    }

    let context = match action.context() {
        crate::keymap::KeyContext::Grid => RingShortcutContext::Grid,
        crate::keymap::KeyContext::FsImage => RingShortcutContext::ImageFullscreen,
        crate::keymap::KeyContext::FsVideo => RingShortcutContext::VideoFullscreen,
        _ => return out,
    };
    let ring_action = match action {
        crate::keymap::KeyAction::GridCopyFiles | crate::keymap::KeyAction::FsCopyFiles => {
            RingActionId::CopyFiles
        }
        crate::keymap::KeyAction::GridCopyPath | crate::keymap::KeyAction::FsCopyPath => {
            RingActionId::ImageCopyPath
        }
        crate::keymap::KeyAction::GridCopyFileName | crate::keymap::KeyAction::FsCopyFileName => {
            RingActionId::ImageCopyFileName
        }
        crate::keymap::KeyAction::GridCopyImage | crate::keymap::KeyAction::FsCopyImage => {
            RingActionId::ImageCopyToClipboard
        }
        crate::keymap::KeyAction::GridCopyEditedImage
        | crate::keymap::KeyAction::FsCopyEditedImage => RingActionId::CopyEditedImage,
        crate::keymap::KeyAction::GridParentFolder => RingActionId::GridParentFolder,
        crate::keymap::KeyAction::GridPhysicalParentFolder => {
            RingActionId::GridPhysicalParentFolder
        }
        crate::keymap::KeyAction::GridTreeFolderPrev => RingActionId::TreeFolderPrev,
        crate::keymap::KeyAction::GridTreeFolderNext => RingActionId::TreeFolderNext,
        crate::keymap::KeyAction::GridSiblingFolderPrev => RingActionId::SiblingFolderPrev,
        crate::keymap::KeyAction::GridSiblingFolderNext => RingActionId::SiblingFolderNext,
        crate::keymap::KeyAction::GridToggleCheck => RingActionId::GridToggleCheck,
        crate::keymap::KeyAction::GridSelectAll => RingActionId::GridSelectAll,
        crate::keymap::KeyAction::GridOrganizeFiles => RingActionId::GridOrganizeFiles,
        crate::keymap::KeyAction::GridOpenSelectedAsPage => RingActionId::GridOpenSelectedAsPage,
        crate::keymap::KeyAction::GridOpenSelectedAsList => RingActionId::GridOpenSelectedAsList,
        crate::keymap::KeyAction::GridToggleDetailsView => RingActionId::GridToggleDetails,
        crate::keymap::KeyAction::GridOpenPreferences => RingActionId::OpenPreferences,
        crate::keymap::KeyAction::GridOpenOperationCustomize => {
            RingActionId::OpenOperationCustomize
        }
        crate::keymap::KeyAction::GridClearRecentFolders => RingActionId::ClearRecentFolders,
        crate::keymap::KeyAction::GridClearSearchInputHistory => {
            RingActionId::ClearSearchInputHistory
        }
        crate::keymap::KeyAction::GridClearReadingHistory => RingActionId::ClearReadingHistory,
        crate::keymap::KeyAction::GridClearQuickFolderSlots => RingActionId::ClearQuickFolderSlots,
        crate::keymap::KeyAction::GridToggleMaximize => RingActionId::ToggleMaximize,
        crate::keymap::KeyAction::GridColumnCount1 => RingActionId::GridColumnCount1,
        crate::keymap::KeyAction::GridColumnCount2 => RingActionId::GridColumnCount2,
        crate::keymap::KeyAction::GridColumnCount3 => RingActionId::GridColumnCount3,
        crate::keymap::KeyAction::GridColumnCount4 => RingActionId::GridColumnCount4,
        crate::keymap::KeyAction::GridColumnCount5 => RingActionId::GridColumnCount5,
        crate::keymap::KeyAction::GridColumnCount6 => RingActionId::GridColumnCount6,
        crate::keymap::KeyAction::GridColumnCount7 => RingActionId::GridColumnCount7,
        crate::keymap::KeyAction::GridColumnCount8 => RingActionId::GridColumnCount8,
        crate::keymap::KeyAction::GridColumnCount9 => RingActionId::GridColumnCount9,
        crate::keymap::KeyAction::GridColumnCount10 => RingActionId::GridColumnCount10,
        crate::keymap::KeyAction::GridColumnCount11 => RingActionId::GridColumnCount11,
        crate::keymap::KeyAction::GridColumnCount12 => RingActionId::GridColumnCount12,
        crate::keymap::KeyAction::GridColumnCount13 => RingActionId::GridColumnCount13,
        crate::keymap::KeyAction::GridColumnCount14 => RingActionId::GridColumnCount14,
        crate::keymap::KeyAction::GridColumnCount15 => RingActionId::GridColumnCount15,
        crate::keymap::KeyAction::GridColumnCount16 => RingActionId::GridColumnCount16,
        crate::keymap::KeyAction::GridColumnCount17 => RingActionId::GridColumnCount17,
        crate::keymap::KeyAction::GridColumnCount18 => RingActionId::GridColumnCount18,
        crate::keymap::KeyAction::GridColumnCount19 => RingActionId::GridColumnCount19,
        crate::keymap::KeyAction::GridColumnCount20 => RingActionId::GridColumnCount20,
        crate::keymap::KeyAction::FsClose => RingActionId::CloseFullscreen,
        crate::keymap::KeyAction::FsToggleMetadata => RingActionId::ImageToggleMetadata,
        crate::keymap::KeyAction::FsToggleWindowMode => RingActionId::ToggleWindowMode,
        crate::keymap::KeyAction::FsSpreadShiftLeft => RingActionId::ImageSpreadShiftLeft,
        crate::keymap::KeyAction::FsSpreadShiftRight => RingActionId::ImageSpreadShiftRight,
        crate::keymap::KeyAction::FsSpreadShiftPrev => RingActionId::ImageSpreadShiftPrev,
        crate::keymap::KeyAction::FsSpreadShiftNext => RingActionId::ImageSpreadShiftNext,
        crate::keymap::KeyAction::FsSpreadStepPrev => RingActionId::ImageSpreadStepPrev,
        crate::keymap::KeyAction::FsSpreadStepNext => RingActionId::ImageSpreadStepNext,
        crate::keymap::KeyAction::FsRotateCw => RingActionId::ImageRotateRight,
        crate::keymap::KeyAction::FsRotateCcw => RingActionId::ImageRotateLeft,
        crate::keymap::KeyAction::FsCapture => RingActionId::ImageCapture,
        crate::keymap::KeyAction::FsSlideshow => RingActionId::ImageSlideshow,
        crate::keymap::KeyAction::FsZoomMode => RingActionId::ImageZoomMode,
        crate::keymap::KeyAction::FsPixelGrid => RingActionId::ImagePixelGrid,
        crate::keymap::KeyAction::FsBgCycle => RingActionId::ImageBackgroundCycle,
        crate::keymap::KeyAction::FsFitModeCycle => RingActionId::ImageFitModeCycle,
        crate::keymap::KeyAction::FsCompareToggle => RingActionId::ImageComparePin,
        crate::keymap::KeyAction::VideoCapture => RingActionId::VideoCapture,
        crate::keymap::KeyAction::VideoMute => RingActionId::VideoMute,
        crate::keymap::KeyAction::VideoLoop => RingActionId::VideoLoop,
        crate::keymap::KeyAction::VideoBookmark => RingActionId::VideoBookmark,
        crate::keymap::KeyAction::VideoMarkerPrev => RingActionId::VideoMarkerPrev,
        crate::keymap::KeyAction::VideoMarkerNext => RingActionId::VideoMarkerNext,
        crate::keymap::KeyAction::VideoSeekBackSmall => RingActionId::VideoSeekBackSmall,
        crate::keymap::KeyAction::VideoSeekForwardSmall => RingActionId::VideoSeekForwardSmall,
        crate::keymap::KeyAction::VideoSeekBackMedium => RingActionId::VideoSeekBackMedium,
        crate::keymap::KeyAction::VideoSeekForwardMedium => RingActionId::VideoSeekForwardMedium,
        crate::keymap::KeyAction::VideoSeekBackLarge => RingActionId::VideoSeekBackLarge,
        crate::keymap::KeyAction::VideoSeekForwardLarge => RingActionId::VideoSeekForwardLarge,
        crate::keymap::KeyAction::VideoTileMode => RingActionId::VideoTileMode,
        crate::keymap::KeyAction::VideoExternalPlayer => RingActionId::VideoExternalPlayer,
        crate::keymap::KeyAction::VideoCloseFullscreen => RingActionId::CloseFullscreen,
        _ => return out,
    };
    push_ring_binding_if_available(&mut out, context, ring_action);
    out
}

fn push_ring_binding_if_available(
    out: &mut Vec<(RingShortcutContext, RingActionId)>,
    context: RingShortcutContext,
    action: RingActionId,
) {
    if RingActionId::available_for_context(context).contains(&action) {
        out.push((context, action));
    }
}

fn location_ring_action_for_key_action(action: crate::keymap::KeyAction) -> Option<RingActionId> {
    Some(match action {
        crate::keymap::KeyAction::GridOpenLocationDriveList => RingActionId::OpenLocationDriveList,
        crate::keymap::KeyAction::GridOpenLocationReadingHistory => {
            RingActionId::OpenLocationReadingHistory
        }
        crate::keymap::KeyAction::GridOpenLocationRating1 => RingActionId::OpenLocationRating1,
        crate::keymap::KeyAction::GridOpenLocationRating2 => RingActionId::OpenLocationRating2,
        crate::keymap::KeyAction::GridOpenLocationRating3 => RingActionId::OpenLocationRating3,
        crate::keymap::KeyAction::GridOpenLocationRating4 => RingActionId::OpenLocationRating4,
        crate::keymap::KeyAction::GridOpenLocationRating5 => RingActionId::OpenLocationRating5,
        crate::keymap::KeyAction::GridOpenLocationBooksRoot => RingActionId::OpenLocationBooksRoot,
        crate::keymap::KeyAction::GridOpenLocationDesktop => RingActionId::OpenLocationDesktop,
        crate::keymap::KeyAction::GridOpenLocationPictures => RingActionId::OpenLocationPictures,
        crate::keymap::KeyAction::GridOpenLocationDownloads => RingActionId::OpenLocationDownloads,
        _ => return None,
    })
}

#[cfg(test)]
mod page_overview_tests {
    use super::{RingActionId, RingShortcutContext};
    use crate::keymap::{FS_PAGE_OVERVIEW_ACTION_PRIORITY, KeyAction};

    #[test]
    fn overview_ring_catalog_round_trips_and_is_image_only() {
        let action = RingActionId::ImagePageOverview;
        assert_eq!(action.as_str(), "image_page_overview");
        assert_eq!(
            serde_json::from_str::<RingActionId>(r#""image_page_overview""#).unwrap(),
            action
        );
        assert_eq!(
            RingActionId::from_str(action.as_str()),
            Some(action.clone())
        );
        assert_eq!(
            action.page_overview_key_action(),
            Some(KeyAction::FsPageOverviewToggle)
        );
        assert!(
            RingActionId::available_for_context(RingShortcutContext::ImageFullscreen)
                .contains(&action)
        );
        for context in [
            RingShortcutContext::Grid,
            RingShortcutContext::VideoFullscreen,
        ] {
            assert!(!action.is_valid_for_context(context));
            assert!(!RingActionId::available_for_context(context).contains(&action));
        }
    }

    #[test]
    fn overview_toggle_saved_assignments_keep_their_ids_after_label_change() {
        let mut settings: super::RingShortcutSettings = serde_json::from_str(r#"{
            "image": {"slots": ["image_page_overview", "none", "none", "none", "none", "none", "none", "none"]},
            "mouse_buttons_image": {"back": "image_page_overview", "forward": "none", "middle": "image_page_overview"},
            "mouse_gestures_image": {"bindings": [{"pattern": ["right"], "action": "image_page_overview"}]}
        }"#).unwrap();
        settings.sanitize();
        let action = RingActionId::ImagePageOverview;
        assert_eq!(settings.image.slots[0], action);
        assert_eq!(settings.mouse_buttons_image.back, action);
        assert_eq!(settings.mouse_buttons_image.middle, action);
        assert_eq!(settings.mouse_gestures_image.bindings[0].action, action);
        let saved = serde_json::to_string(&settings).unwrap();
        let restored: super::RingShortcutSettings = serde_json::from_str(&saved).unwrap();
        assert_eq!(restored, settings);
        assert!(saved.contains("image_page_overview"));
        assert!(!saved.contains("ページ一覧"));
    }

    #[test]
    fn overview_ring_runtime_set_does_not_reinterpret_saved_image_slots() {
        for action in [
            RingActionId::ImageHome,
            RingActionId::ImageEnd,
            RingActionId::ImageSlideshow,
            RingActionId::ImageRotateLeft,
            RingActionId::ImageFitModeCycle,
            RingActionId::CloseFullscreen,
            RingActionId::QuitApplication,
        ] {
            assert!(action.is_valid_for_context(RingShortcutContext::ImageFullscreen));
            assert!(!action.is_executable_in_page_overview(FS_PAGE_OVERVIEW_ACTION_PRIORITY));
        }
        for action in [
            RingActionId::ImagePageOverview,
            RingActionId::ToggleWindowMode,
            RingActionId::ToggleDetachedViewer,
            RingActionId::TreeFolderNext,
            RingActionId::SiblingFolderPrev,
        ] {
            assert!(action.is_executable_in_page_overview(FS_PAGE_OVERVIEW_ACTION_PRIORITY));
            assert!(!action.is_executable_in_page_overview(&[]));
        }
        assert!(RingActionId::None.is_executable_in_page_overview(&[]));
    }
}

impl Default for RingActionId {
    fn default() -> Self {
        Self::None
    }
}

impl Serialize for RingActionId {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for RingActionId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Ok(Self::from_str(&value).unwrap_or(Self::Unknown(value)))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MouseBackForwardActionId {
    None,
    FolderHistoryPrevNext,
    TreeFolderPrevNext,
    Unknown(String),
}

impl MouseBackForwardActionId {
    pub fn as_str(&self) -> &str {
        match self {
            Self::None => "none",
            Self::FolderHistoryPrevNext => "folder_history_prev_next",
            Self::TreeFolderPrevNext => "tree_folder_prev_next",
            Self::Unknown(s) => s.as_str(),
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        Some(match s {
            "none" | "" => Self::None,
            "folder_history_prev_next" => Self::FolderHistoryPrevNext,
            "tree_folder_prev_next" => Self::TreeFolderPrevNext,
            _ => return None,
        })
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::None => "未設定 (従来どおり)",
            Self::FolderHistoryPrevNext => "フォルダ履歴 戻る/進む",
            Self::TreeFolderPrevNext => "ツリー順 前/次フォルダ",
            Self::Unknown(_) => "不明な設定",
        }
    }

    pub fn effective(&self) -> Self {
        match self {
            Self::FolderHistoryPrevNext => Self::FolderHistoryPrevNext,
            Self::TreeFolderPrevNext => Self::TreeFolderPrevNext,
            Self::None | Self::Unknown(_) => Self::TreeFolderPrevNext,
        }
    }
}

impl Default for MouseBackForwardActionId {
    fn default() -> Self {
        Self::None
    }
}

impl Serialize for MouseBackForwardActionId {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for MouseBackForwardActionId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Ok(Self::from_str(&value).unwrap_or(Self::Unknown(value)))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct MouseButtonProfile {
    #[serde(default = "default_mouse_back_button_action")]
    pub back: RingActionId,
    #[serde(default = "default_mouse_forward_button_action")]
    pub forward: RingActionId,
    #[serde(default = "default_mouse_middle_button_action")]
    pub middle: RingActionId,
}

impl MouseButtonProfile {
    pub fn new(back: RingActionId, forward: RingActionId) -> Self {
        Self {
            back,
            forward,
            middle: default_mouse_middle_button_action(),
        }
    }

    pub fn action(&self, slot: MouseButtonSlot) -> RingActionId {
        match slot {
            MouseButtonSlot::Back => self.back.clone(),
            MouseButtonSlot::Forward => self.forward.clone(),
            MouseButtonSlot::Middle => self.middle.clone(),
        }
    }

    pub fn sanitize(&mut self, context: RingShortcutContext) {
        if !self.back.is_valid_for_mouse_button_context(context) {
            self.back = RingActionId::None;
        }
        if !self.forward.is_valid_for_mouse_button_context(context) {
            self.forward = RingActionId::None;
        }
        if !self.middle.is_valid_for_mouse_button_context(context) {
            self.middle = RingActionId::None;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseButtonSlot {
    Back,
    Forward,
    Middle,
}

impl MouseButtonSlot {
    pub fn label(self) -> &'static str {
        match self {
            Self::Back => "戻るボタン",
            Self::Forward => "進むボタン",
            Self::Middle => "ホイールクリック",
        }
    }

    pub fn log_name(self) -> &'static str {
        match self {
            Self::Back => "back",
            Self::Forward => "forward",
            Self::Middle => "middle",
        }
    }
}

impl Default for MouseButtonProfile {
    fn default() -> Self {
        default_mouse_button_profile()
    }
}

fn default_mouse_back_button_action() -> RingActionId {
    RingActionId::GridHistoryBack
}

fn default_mouse_forward_button_action() -> RingActionId {
    RingActionId::GridHistoryForward
}

fn default_mouse_middle_button_action() -> RingActionId {
    RingActionId::None
}

fn default_mouse_button_profile() -> MouseButtonProfile {
    MouseButtonProfile::new(
        default_mouse_back_button_action(),
        default_mouse_forward_button_action(),
    )
}

/// Action assigned to the normal wheel over the video/audio viewer after
/// higher-priority regions and display modes have declined the event.
/// Alt alone also uses its seek amount when Seek is selected.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoNormalWheelActionId {
    #[default]
    NavigateItems,
    AdjustVolume,
    Seek,
}

pub const VIDEO_NORMAL_WHEEL_SEEK_DEFAULT_SECS: u32 = 5;
pub const VIDEO_NORMAL_WHEEL_ALT_SEEK_DEFAULT_SECS: u32 = 30;

pub const SEEKBAR_WHEEL_DEFAULT_PIXELS: u32 = 5;
pub const SEEKBAR_WHEEL_MIN_PIXELS: u32 = 1;
pub const SEEKBAR_WHEEL_MAX_PIXELS: u32 = 100;

pub(crate) fn default_seekbar_wheel_reverse() -> bool {
    true
}

fn default_seekbar_wheel_pixels() -> u32 {
    SEEKBAR_WHEEL_DEFAULT_PIXELS
}

fn default_video_normal_wheel_seek_secs() -> u32 {
    VIDEO_NORMAL_WHEEL_SEEK_DEFAULT_SECS
}

fn default_video_normal_wheel_alt_seek_secs() -> u32 {
    VIDEO_NORMAL_WHEEL_ALT_SEEK_DEFAULT_SECS
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoWheelModifier {
    None,
    Alt,
}

/// The two settings dialogs commit this group as one value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoNormalWheelSettings {
    pub action: VideoNormalWheelActionId,
    pub seek_secs: u32,
    pub alt_seek_secs: u32,
}

/// Semantic action produced by a normal or Alt-only video/audio viewer wheel.
///
/// Both the native presenter and egui viewer route through this value so the
/// wheel direction cannot drift between the two input owners.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum VideoNormalWheelResolvedAction {
    NavigateDelta(i32),
    VolumeStep(i32),
    SeekSeconds(f64),
}

impl VideoNormalWheelActionId {
    pub fn label(&self) -> &'static str {
        match self {
            Self::NavigateItems => "前後のファイルへ移動",
            Self::AdjustVolume => "音量を上げる / 下げる",
            Self::Seek => "シーク (再生位置を戻す / 進める)",
        }
    }

    pub fn available() -> &'static [Self] {
        const AVAILABLE: &[VideoNormalWheelActionId] = &[
            VideoNormalWheelActionId::NavigateItems,
            VideoNormalWheelActionId::AdjustVolume,
            VideoNormalWheelActionId::Seek,
        ];
        AVAILABLE
    }
}

impl RingShortcutSettings {
    /// Shared dialog group: direction and physical pixels per notch.
    pub fn seekbar_wheel_settings(&self) -> (bool, u32) {
        (self.seekbar_wheel_reverse, self.seekbar_wheel_pixels)
    }

    pub fn set_seekbar_wheel_settings(&mut self, settings: (bool, u32)) {
        (self.seekbar_wheel_reverse, self.seekbar_wheel_pixels) = settings;
    }

    pub fn video_normal_wheel_settings(&self) -> VideoNormalWheelSettings {
        VideoNormalWheelSettings {
            action: self.video_normal_wheel_action,
            seek_secs: self.video_normal_wheel_seek_secs,
            alt_seek_secs: self.video_normal_wheel_alt_seek_secs,
        }
    }

    pub fn set_video_normal_wheel_settings(&mut self, settings: VideoNormalWheelSettings) {
        self.video_normal_wheel_action = settings.action;
        self.video_normal_wheel_seek_secs = settings.seek_secs;
        self.video_normal_wheel_alt_seek_secs = settings.alt_seek_secs;
    }

    pub fn video_normal_wheel_seek_seconds(&self, modifier: VideoWheelModifier) -> u32 {
        let seconds = match modifier {
            VideoWheelModifier::None => self.video_normal_wheel_seek_secs,
            VideoWheelModifier::Alt => self.video_normal_wheel_alt_seek_secs,
        };
        seconds.clamp(
            crate::settings::VIDEO_SEEK_SECONDS_MIN,
            crate::settings::VIDEO_SEEK_SECONDS_MAX,
        )
    }

    pub fn resolve_video_normal_wheel(
        &self,
        wheel_delta: f32,
        modifier: VideoWheelModifier,
    ) -> Option<VideoNormalWheelResolvedAction> {
        let direction = if !wheel_delta.is_finite() || wheel_delta == 0.0 {
            return None;
        } else if wheel_delta > 0.0 {
            1
        } else {
            -1
        };
        Some(match (self.video_normal_wheel_action, modifier) {
            (VideoNormalWheelActionId::Seek, _) => VideoNormalWheelResolvedAction::SeekSeconds(
                -f64::from(direction) * f64::from(self.video_normal_wheel_seek_seconds(modifier)),
            ),
            (VideoNormalWheelActionId::NavigateItems, _) | (_, VideoWheelModifier::Alt) => {
                VideoNormalWheelResolvedAction::NavigateDelta(-direction)
            }
            (VideoNormalWheelActionId::AdjustVolume, VideoWheelModifier::None) => {
                VideoNormalWheelResolvedAction::VolumeStep(direction)
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WheelPairActionId {
    None,
    FolderHistoryPrevNext,
    TreeFolderPrevNext,
    SiblingFolderPrevNext,
    PageJumpPrevNext,
    ZoomInOut,
    VideoVolumeUpDown,
    VideoMarkerPrevNext,
    Unknown(String),
}

impl WheelPairActionId {
    pub fn as_str(&self) -> &str {
        match self {
            Self::None => "none",
            Self::FolderHistoryPrevNext => "folder_history_prev_next",
            Self::TreeFolderPrevNext => "tree_folder_prev_next",
            Self::SiblingFolderPrevNext => "sibling_folder_prev_next",
            Self::PageJumpPrevNext => "page_jump_prev_next",
            Self::ZoomInOut => "zoom_in_out",
            Self::VideoVolumeUpDown => "video_volume_up_down",
            Self::VideoMarkerPrevNext => "video_marker_prev_next",
            Self::Unknown(s) => s.as_str(),
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        Some(match s {
            "none" | "" => Self::None,
            "folder_history_prev_next" => Self::FolderHistoryPrevNext,
            "tree_folder_prev_next" => Self::TreeFolderPrevNext,
            "sibling_folder_prev_next" => Self::SiblingFolderPrevNext,
            "page_jump_prev_next" => Self::PageJumpPrevNext,
            "zoom_in_out" => Self::ZoomInOut,
            "video_volume_up_down" => Self::VideoVolumeUpDown,
            "video_marker_prev_next" => Self::VideoMarkerPrevNext,
            _ => return None,
        })
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::None => "なし",
            Self::FolderHistoryPrevNext => "フォルダ履歴 戻る/進む",
            Self::TreeFolderPrevNext => "ツリー順 前/次フォルダ",
            Self::SiblingFolderPrevNext => "兄弟フォルダ 前/次",
            Self::PageJumpPrevNext => "ページジャンプ 前/次",
            Self::ZoomInOut => "ズーム イン/アウト",
            Self::VideoVolumeUpDown => "動画音量 上げる/下げる",
            Self::VideoMarkerPrevNext => "動画マーカー 前/次",
            Self::Unknown(_) => "不明な設定",
        }
    }

    pub fn available() -> &'static [Self] {
        const AVAILABLE: &[WheelPairActionId] = &[
            WheelPairActionId::None,
            WheelPairActionId::FolderHistoryPrevNext,
            WheelPairActionId::TreeFolderPrevNext,
            WheelPairActionId::SiblingFolderPrevNext,
            WheelPairActionId::PageJumpPrevNext,
            WheelPairActionId::ZoomInOut,
            WheelPairActionId::VideoVolumeUpDown,
            WheelPairActionId::VideoMarkerPrevNext,
        ];
        AVAILABLE
    }

    pub fn is_valid_for_context(&self, context: RingShortcutContext) -> bool {
        match self {
            Self::None | Self::Unknown(_) => false,
            Self::FolderHistoryPrevNext
            | Self::TreeFolderPrevNext
            | Self::SiblingFolderPrevNext => true,
            Self::PageJumpPrevNext | Self::ZoomInOut => {
                context == RingShortcutContext::ImageFullscreen
            }
            Self::VideoVolumeUpDown | Self::VideoMarkerPrevNext => {
                context == RingShortcutContext::VideoFullscreen
            }
        }
    }
}

impl Default for WheelPairActionId {
    fn default() -> Self {
        Self::None
    }
}

impl Serialize for WheelPairActionId {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for WheelPairActionId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Ok(Self::from_str(&value).unwrap_or(Self::Unknown(value)))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct RingShortcutProfile {
    #[serde(default = "default_ring_slots")]
    pub slots: Vec<RingActionId>,
}

impl RingShortcutProfile {
    pub fn new(slots: Vec<RingActionId>) -> Self {
        let mut profile = Self { slots };
        profile.ensure_slot_count();
        profile
    }

    pub fn sanitize(&mut self, context: RingShortcutContext) {
        self.ensure_slot_count();
        for action in &mut self.slots {
            if !action.is_valid_for_context(context) {
                *action = RingActionId::None;
            }
        }
    }

    fn ensure_slot_count(&mut self) {
        self.slots
            .resize(RING_SHORTCUT_SLOT_COUNT, RingActionId::None);
        self.slots.truncate(RING_SHORTCUT_SLOT_COUNT);
    }
}

impl Default for RingShortcutProfile {
    fn default() -> Self {
        Self {
            slots: default_ring_slots(),
        }
    }
}

fn deserialize_assignment_screens<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<std::collections::BTreeMap<String, crate::assigned_route::ScreenAssignments>, D::Error>
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(value
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(name, value)| {
            crate::keymap::OperationScreenId::from_name(name)?;
            let Some(fields) = value.as_object() else {
                log::warn!("Invalid assignment: {}.screen", name);
                return None;
            };
            let mut screen = crate::assigned_route::ScreenAssignments::default();
            for (field, target) in [
                ("back", &mut screen.back),
                ("forward", &mut screen.forward),
                ("middle", &mut screen.middle),
            ] {
                if let Some(value) = fields.get(field) {
                    *target =
                        read_assignment_field::<Option<RingActionId>>(name, field, value).flatten();
                }
            }
            if let Some(value) = fields.get("gestures") {
                if let Some(rows) = value.as_array() {
                    for (index, row) in rows.iter().enumerate() {
                        let field = format!("gestures[{index}]");
                        // Screen overrides must not shorten a malformed pattern into a
                        // different binding that shadows a later, valid row. The shipped
                        // common profiles keep their permissive pattern deserializer.
                        if !row.is_object() {
                            log::warn!("Invalid assignment: {}.{}", name, field);
                            continue;
                        }
                        if row
                            .get("pattern")
                            .and_then(serde_json::Value::as_array)
                            .is_some_and(|pattern| {
                                pattern.iter().any(|direction| {
                                    direction
                                        .as_str()
                                        .and_then(MouseGestureDirection::from_str)
                                        .is_none()
                                })
                            })
                        {
                            log::warn!("Invalid assignment: {}.{}", name, field);
                            continue;
                        }
                        if let Some(binding) = read_assignment_field(name, &field, row) {
                            screen.gestures.push(binding);
                        }
                    }
                } else {
                    log::warn!("Invalid assignment: {}.gestures", name);
                }
            }
            if let Some(value) = fields.get("ring") {
                if let Some(directions) = value.as_object() {
                    for &direction in RingDirection::all() {
                        let field = crate::assigned_route::direction_name(direction);
                        if let Some(value) = directions.get(field) {
                            if let Some(action) =
                                read_assignment_field(name, &format!("ring.{field}"), value)
                            {
                                screen.ring.insert(field.to_owned(), action);
                            }
                        }
                    }
                } else {
                    log::warn!("Invalid assignment: {}.ring", name);
                }
            }
            (!screen.is_empty()).then_some((name.clone(), screen))
        })
        .collect())
}
fn read_assignment_field<T: serde::de::DeserializeOwned>(
    screen: &str,
    field: &str,
    value: &serde_json::Value,
) -> Option<T> {
    match serde_json::from_value(value.clone()) {
        Ok(parsed) => Some(parsed),
        Err(_) => {
            log::warn!("Invalid assignment: {}.{}", screen, field);
            None
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct RingShortcutSettings {
    #[serde(
        default,
        deserialize_with = "deserialize_assignment_screens",
        skip_serializing_if = "std::collections::BTreeMap::is_empty"
    )]
    pub screens: std::collections::BTreeMap<String, crate::assigned_route::ScreenAssignments>,
    // Compatibility only: old builds used this as a global right-drag ring toggle.
    // Missing per-context modes inherit this value; new UI writes right_drag_*.
    #[serde(default)]
    pub mouse_flick_enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right_drag_grid: Option<RightDragMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right_drag_image: Option<RightDragMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right_drag_video: Option<RightDragMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right_drag_edit: Option<RightDragMode>,
    #[serde(default)]
    pub short_right_click_image: ViewerShortRightClickAction,
    #[serde(default)]
    pub short_right_click_video: ViewerShortRightClickAction,
    /// Select the grid item under the pointer as soon as an enabled right-drag
    /// operation starts. Defaults to false to preserve the pre-v2.6 behavior.
    #[serde(default)]
    pub select_grid_item_on_right_drag_start: bool,
    #[serde(default = "default_grid_gesture_profile")]
    pub mouse_gestures_grid: MouseGestureProfile,
    #[serde(default = "default_image_gesture_profile")]
    pub mouse_gestures_image: MouseGestureProfile,
    #[serde(default = "default_video_gesture_profile")]
    pub mouse_gestures_video: MouseGestureProfile,
    #[serde(default = "default_edit_gesture_profile")]
    pub mouse_gestures_edit: MouseGestureProfile,
    // Compatibility only: X ring/picker is always enabled. Old saved `false`
    // values are normalized during Settings::load()/sanitize().
    #[serde(default = "default_true")]
    pub gamepad_ring_enabled: bool,
    // Compatibility only: Shift/Alt wheel customization is postponed.
    #[serde(default)]
    pub shift_wheel_pair: WheelPairActionId,
    #[serde(default)]
    pub alt_wheel_pair: WheelPairActionId,
    #[serde(default)]
    pub video_normal_wheel_action: VideoNormalWheelActionId,
    #[serde(default = "default_video_normal_wheel_seek_secs")]
    pub video_normal_wheel_seek_secs: u32,
    #[serde(default = "default_video_normal_wheel_alt_seek_secs")]
    pub video_normal_wheel_alt_seek_secs: u32,
    /// Wheel-up moves left instead of right over a seek row.
    #[serde(default = "default_seekbar_wheel_reverse")]
    pub seekbar_wheel_reverse: bool,
    /// Physical pixels per notch; consumers clamp the effective width to 1..=100.
    #[serde(default = "default_seekbar_wheel_pixels")]
    pub seekbar_wheel_pixels: u32,
    #[serde(default)]
    pub mouse_back_forward_action: MouseBackForwardActionId,
    #[serde(default = "default_mouse_button_profile")]
    pub mouse_buttons_grid: MouseButtonProfile,
    #[serde(default = "default_mouse_button_profile")]
    pub mouse_buttons_image: MouseButtonProfile,
    #[serde(default = "default_mouse_button_profile")]
    pub mouse_buttons_video: MouseButtonProfile,
    #[serde(default)]
    pub mouse_nav_prompt_done: bool,
    #[serde(default)]
    pub x_picker_hint_shown: bool,
    #[serde(default = "default_true")]
    pub mouse_ring_help_visible: bool,
    #[serde(default = "default_true")]
    pub mouse_gesture_help_visible: bool,
    #[serde(default = "default_true")]
    pub mouse_gesture_result_toast_visible: bool,
    #[serde(default = "default_grid_profile")]
    pub grid: RingShortcutProfile,
    #[serde(default = "default_image_profile")]
    pub image: RingShortcutProfile,
    #[serde(default = "default_video_profile")]
    pub video: RingShortcutProfile,
}

impl RingShortcutSettings {
    /// Standard settings for a new installation or an explicit customization reset.
    /// Keep `Default` (also used by serde for missing legacy fields) unacknowledged
    /// so existing users still get the one-time mouse navigation choice.
    pub fn clean_install_defaults() -> Self {
        Self {
            mouse_nav_prompt_done: true,
            ..Self::default()
        }
    }

    /// The existing erase/conceal secondary-click admission, shared with their help.
    pub fn edit_secondary_click_allowed(&self) -> bool {
        self.right_drag_mode(RightDragContext::EditMode) != RightDragMode::MouseGesture
    }

    pub fn right_drag_mode(&self, context: RightDragContext) -> RightDragMode {
        let configured = match context {
            RightDragContext::Grid => &self.right_drag_grid,
            RightDragContext::ImageFullscreen => &self.right_drag_image,
            RightDragContext::VideoFullscreen => &self.right_drag_video,
            RightDragContext::EditMode => &self.right_drag_edit,
        };
        if let Some(mode) = configured {
            return mode.effective();
        }
        if self.mouse_flick_enabled && context.ring_context().is_some() {
            RightDragMode::RingShortcut
        } else {
            RightDragMode::Disabled
        }
    }

    pub fn set_right_drag_mode(&mut self, context: RightDragContext, mode: RightDragMode) {
        let target = match context {
            RightDragContext::Grid => &mut self.right_drag_grid,
            RightDragContext::ImageFullscreen => &mut self.right_drag_image,
            RightDragContext::VideoFullscreen => &mut self.right_drag_video,
            RightDragContext::EditMode => &mut self.right_drag_edit,
        };
        *target = Some(mode.effective());
    }

    pub fn viewer_short_right_click_action(
        &self,
        context: RightDragContext,
    ) -> Option<ViewerShortRightClickAction> {
        match context {
            RightDragContext::ImageFullscreen => Some(self.short_right_click_image.effective()),
            RightDragContext::VideoFullscreen => Some(self.short_right_click_video.effective()),
            RightDragContext::Grid | RightDragContext::EditMode => None,
        }
    }

    pub fn set_viewer_short_right_click_action(
        &mut self,
        context: RightDragContext,
        action: ViewerShortRightClickAction,
    ) {
        match context {
            RightDragContext::ImageFullscreen => {
                self.short_right_click_image = action.effective();
            }
            RightDragContext::VideoFullscreen => {
                self.short_right_click_video = action.effective();
            }
            RightDragContext::Grid | RightDragContext::EditMode => {}
        }
    }

    pub fn mouse_gesture_profile(&self, context: RightDragContext) -> &MouseGestureProfile {
        match context {
            RightDragContext::Grid => &self.mouse_gestures_grid,
            RightDragContext::ImageFullscreen => &self.mouse_gestures_image,
            RightDragContext::VideoFullscreen => &self.mouse_gestures_video,
            RightDragContext::EditMode => &self.mouse_gestures_edit,
        }
    }

    pub fn mouse_gesture_profile_mut(
        &mut self,
        context: RightDragContext,
    ) -> &mut MouseGestureProfile {
        match context {
            RightDragContext::Grid => &mut self.mouse_gestures_grid,
            RightDragContext::ImageFullscreen => &mut self.mouse_gestures_image,
            RightDragContext::VideoFullscreen => &mut self.mouse_gestures_video,
            RightDragContext::EditMode => &mut self.mouse_gestures_edit,
        }
    }

    pub fn reset_mouse_gesture_profile(&mut self, context: RightDragContext) {
        *self.mouse_gesture_profile_mut(context) = default_gesture_profile_for_context(context);
    }
    pub fn mouse_ring_enabled(&self, context: RingShortcutContext) -> bool {
        let right_drag_context = match context {
            RingShortcutContext::Grid => RightDragContext::Grid,
            RingShortcutContext::ImageFullscreen => RightDragContext::ImageFullscreen,
            RingShortcutContext::VideoFullscreen => RightDragContext::VideoFullscreen,
        };
        self.right_drag_mode(right_drag_context) == RightDragMode::RingShortcut
    }

    pub fn profile(&self, context: RingShortcutContext) -> &RingShortcutProfile {
        match context {
            RingShortcutContext::Grid => &self.grid,
            RingShortcutContext::ImageFullscreen => &self.image,
            RingShortcutContext::VideoFullscreen => &self.video,
        }
    }

    pub fn profile_mut(&mut self, context: RingShortcutContext) -> &mut RingShortcutProfile {
        match context {
            RingShortcutContext::Grid => &mut self.grid,
            RingShortcutContext::ImageFullscreen => &mut self.image,
            RingShortcutContext::VideoFullscreen => &mut self.video,
        }
    }

    pub fn reset_profile(&mut self, context: RingShortcutContext) {
        *self.profile_mut(context) = default_profile_for_context(context);
    }

    pub fn mouse_button_profile(&self, context: RingShortcutContext) -> &MouseButtonProfile {
        match context {
            RingShortcutContext::Grid => &self.mouse_buttons_grid,
            RingShortcutContext::ImageFullscreen => &self.mouse_buttons_image,
            RingShortcutContext::VideoFullscreen => &self.mouse_buttons_video,
        }
    }

    pub fn mouse_button_profile_mut(
        &mut self,
        context: RingShortcutContext,
    ) -> &mut MouseButtonProfile {
        match context {
            RingShortcutContext::Grid => &mut self.mouse_buttons_grid,
            RingShortcutContext::ImageFullscreen => &mut self.mouse_buttons_image,
            RingShortcutContext::VideoFullscreen => &mut self.mouse_buttons_video,
        }
    }

    pub fn reset_mouse_button_profile(&mut self, context: RingShortcutContext) {
        *self.mouse_button_profile_mut(context) = default_mouse_button_profile();
    }

    pub fn set_mouse_buttons_from_legacy_pair(&mut self, action: MouseBackForwardActionId) {
        let Some((back, forward)) = legacy_mouse_button_pair(action) else {
            return;
        };
        let profile = MouseButtonProfile::new(back, forward);
        self.mouse_buttons_grid = profile.clone();
        self.mouse_buttons_image = profile.clone();
        self.mouse_buttons_video = profile;
    }

    pub fn sanitize(&mut self) {
        self.sanitize_with_screens(crate::assigned_route::NEW_ASSIGNMENT_SCREENS);
    }
    /// Normalize shapes before the original snapshot: open assignments are rebuilt
    /// from that snapshot, and must never revive a shadowed second row.
    pub(crate) fn retain_first_gesture_rows(&mut self) -> Vec<(String, usize)> {
        fn retain(rows: &mut Vec<MouseGestureBinding>) -> usize {
            let mut seen = std::collections::HashSet::new();
            let mut duplicates = 0;
            rows.retain_mut(|row| {
                let Some(pattern) = normalize_mouse_gesture_pattern(row.pattern.clone()) else {
                    // Invalid rows are dropped by the existing validation below;
                    // they never claim a shape or shadow a later valid row.
                    return true;
                };
                row.pattern = pattern;
                if !seen.insert(row.pattern.clone()) {
                    duplicates += 1;
                    return false;
                }
                true
            });
            duplicates
        }
        let mut removed = Vec::new();
        for &context in RightDragContext::all() {
            let count = retain(&mut self.mouse_gesture_profile_mut(context).bindings);
            if count != 0 {
                removed.push((format!("{context:?}"), count));
            }
        }
        for (name, fields) in &mut self.screens {
            let count = retain(&mut fields.gestures);
            if count != 0 {
                removed.push((name.clone(), count));
            }
        }
        removed
    }

    /// Only the four non-inheriting profiles treat an explicit None as absence.
    /// Call after action validation, and after retaining the first row.
    pub(crate) fn remove_empty_gesture_rows(&mut self) -> Vec<(String, usize)> {
        let mut removed = Vec::new();
        for &context in RightDragContext::all() {
            let rows = &mut self.mouse_gesture_profile_mut(context).bindings;
            let before = rows.len();
            rows.retain(|row| row.action != RingActionId::None);
            if before != rows.len() {
                removed.push((format!("{context:?}"), before - rows.len()));
            }
        }
        removed
    }

    pub fn sanitize_with_screens(&mut self, opened: &[crate::keymap::OperationScreenId]) {
        let duplicates = self.retain_first_gesture_rows();
        crate::assigned_route::canonicalize_assignments(self, opened);
        let mut original = self.clone();
        self.gamepad_ring_enabled = true;
        for &context in RightDragContext::all() {
            self.set_right_drag_mode(context, self.right_drag_mode(context));
        }
        // EditMode has no ring context. Imported/shared settings must be normalized
        // here as well as in the preferences combo, otherwise right drag silently
        // stops working until that page is opened.
        if matches!(self.right_drag_edit, Some(RightDragMode::RingShortcut)) {
            self.right_drag_edit = Some(RightDragMode::Disabled);
        }
        self.short_right_click_image = self.short_right_click_image.effective();
        self.short_right_click_video = self.short_right_click_video.effective();
        self.mouse_gestures_grid.sanitize(RightDragContext::Grid);
        self.mouse_gestures_image
            .sanitize(RightDragContext::ImageFullscreen);
        self.mouse_gestures_video
            .sanitize(RightDragContext::VideoFullscreen);
        self.mouse_gestures_edit
            .sanitize(RightDragContext::EditMode);
        self.grid.sanitize(RingShortcutContext::Grid);
        self.image.sanitize(RingShortcutContext::ImageFullscreen);
        self.video.sanitize(RingShortcutContext::VideoFullscreen);
        self.mouse_buttons_grid.sanitize(RingShortcutContext::Grid);
        self.mouse_buttons_image
            .sanitize(RingShortcutContext::ImageFullscreen);
        self.mouse_buttons_video
            .sanitize(RingShortcutContext::VideoFullscreen);
        if matches!(self.shift_wheel_pair, WheelPairActionId::Unknown(_)) {
            self.shift_wheel_pair = WheelPairActionId::None;
        }
        if matches!(self.alt_wheel_pair, WheelPairActionId::Unknown(_)) {
            self.alt_wheel_pair = WheelPairActionId::None;
        }
        match self.mouse_back_forward_action.clone() {
            MouseBackForwardActionId::FolderHistoryPrevNext
            | MouseBackForwardActionId::TreeFolderPrevNext => {
                self.set_mouse_buttons_from_legacy_pair(self.mouse_back_forward_action.clone());
                original
                    .set_mouse_buttons_from_legacy_pair(original.mouse_back_forward_action.clone());
                self.mouse_back_forward_action = MouseBackForwardActionId::None;
                self.mouse_nav_prompt_done = true;
            }
            MouseBackForwardActionId::Unknown(_) => {
                self.mouse_back_forward_action = MouseBackForwardActionId::None;
            }
            MouseBackForwardActionId::None => {}
        }
        crate::assigned_route::sanitize_open_assignments(self, &original, opened);
        let empty = self.remove_empty_gesture_rows();
        let mut counts = std::collections::BTreeMap::new();
        for (destination, count) in duplicates {
            counts.entry(destination).or_insert((0, 0)).0 = count;
        }
        for (destination, count) in empty {
            counts.entry(destination).or_insert((0, 0)).1 = count;
        }
        for (destination, (duplicates, empty)) in counts {
            crate::logger::log(format!(
                "[gesture normalization] destination={destination}, duplicates={duplicates}, empty={empty}"
            ));
        }
    }
}

impl Default for RingShortcutSettings {
    fn default() -> Self {
        Self {
            screens: Default::default(),
            mouse_flick_enabled: false,
            right_drag_grid: Some(RightDragMode::Disabled),
            right_drag_image: Some(RightDragMode::Disabled),
            right_drag_video: Some(RightDragMode::Disabled),
            right_drag_edit: Some(RightDragMode::Disabled),
            short_right_click_image: ViewerShortRightClickAction::default(),
            short_right_click_video: ViewerShortRightClickAction::default(),
            select_grid_item_on_right_drag_start: false,
            mouse_gestures_grid: default_grid_gesture_profile(),
            mouse_gestures_image: default_image_gesture_profile(),
            mouse_gestures_video: default_video_gesture_profile(),
            mouse_gestures_edit: default_edit_gesture_profile(),
            gamepad_ring_enabled: true,
            shift_wheel_pair: WheelPairActionId::None,
            alt_wheel_pair: WheelPairActionId::None,
            video_normal_wheel_action: VideoNormalWheelActionId::default(),
            video_normal_wheel_seek_secs: VIDEO_NORMAL_WHEEL_SEEK_DEFAULT_SECS,
            video_normal_wheel_alt_seek_secs: VIDEO_NORMAL_WHEEL_ALT_SEEK_DEFAULT_SECS,
            seekbar_wheel_reverse: default_seekbar_wheel_reverse(),
            seekbar_wheel_pixels: SEEKBAR_WHEEL_DEFAULT_PIXELS,
            mouse_back_forward_action: MouseBackForwardActionId::None,
            mouse_buttons_grid: default_mouse_button_profile(),
            mouse_buttons_image: default_mouse_button_profile(),
            mouse_buttons_video: default_mouse_button_profile(),
            mouse_nav_prompt_done: false,
            x_picker_hint_shown: false,
            mouse_ring_help_visible: true,
            mouse_gesture_help_visible: true,
            mouse_gesture_result_toast_visible: true,
            grid: default_grid_profile(),
            image: default_image_profile(),
            video: default_video_profile(),
        }
    }
}

fn default_true() -> bool {
    true
}

pub fn legacy_mouse_button_pair(
    action: MouseBackForwardActionId,
) -> Option<(RingActionId, RingActionId)> {
    match action {
        MouseBackForwardActionId::FolderHistoryPrevNext => Some((
            RingActionId::GridHistoryBack,
            RingActionId::GridHistoryForward,
        )),
        MouseBackForwardActionId::TreeFolderPrevNext => {
            Some((RingActionId::TreeFolderPrev, RingActionId::TreeFolderNext))
        }
        MouseBackForwardActionId::None | MouseBackForwardActionId::Unknown(_) => None,
    }
}

fn default_ring_slots() -> Vec<RingActionId> {
    vec![RingActionId::None; RING_SHORTCUT_SLOT_COUNT]
}

pub fn default_profile_for_context(context: RingShortcutContext) -> RingShortcutProfile {
    match context {
        RingShortcutContext::Grid => default_grid_profile(),
        RingShortcutContext::ImageFullscreen => default_image_profile(),
        RingShortcutContext::VideoFullscreen => default_video_profile(),
    }
}

pub fn default_gesture_profile_for_context(context: RightDragContext) -> MouseGestureProfile {
    match context {
        RightDragContext::Grid => default_grid_gesture_profile(),
        RightDragContext::ImageFullscreen => default_image_gesture_profile(),
        RightDragContext::VideoFullscreen => default_video_gesture_profile(),
        RightDragContext::EditMode => default_edit_gesture_profile(),
    }
}

fn gesture_binding(pattern: &[MouseGestureDirection], action: RingActionId) -> MouseGestureBinding {
    MouseGestureBinding::new(pattern.to_vec(), action)
}

fn default_grid_gesture_profile() -> MouseGestureProfile {
    use MouseGestureDirection::*;
    MouseGestureProfile {
        bindings: vec![
            gesture_binding(&[Up], RingActionId::GridParentFolder),
            gesture_binding(&[Right], RingActionId::GridHistoryForward),
            gesture_binding(&[Down], RingActionId::PinRepresentativeThumb),
            gesture_binding(&[Left], RingActionId::GridHistoryBack),
        ],
    }
}

fn default_image_gesture_profile() -> MouseGestureProfile {
    use MouseGestureDirection::*;
    MouseGestureProfile {
        bindings: vec![
            gesture_binding(&[Up], RingActionId::ImageSlideshow),
            gesture_binding(&[Right], RingActionId::ImageRotateRight),
            gesture_binding(&[Down], RingActionId::PinRepresentativeThumb),
            gesture_binding(&[Left], RingActionId::ImageRotateLeft),
        ],
    }
}

fn default_video_gesture_profile() -> MouseGestureProfile {
    use MouseGestureDirection::*;
    MouseGestureProfile {
        bindings: vec![
            gesture_binding(&[Up], RingActionId::VideoLoop),
            gesture_binding(&[Right], RingActionId::VideoTileMode),
            gesture_binding(&[Down], RingActionId::PinRepresentativeThumb),
            gesture_binding(&[Left], RingActionId::VideoMute),
        ],
    }
}

fn default_edit_gesture_profile() -> MouseGestureProfile {
    MouseGestureProfile {
        bindings: Vec::new(),
    }
}
fn default_grid_profile() -> RingShortcutProfile {
    RingShortcutProfile::new(vec![
        RingActionId::GridParentFolder,
        RingActionId::GridToggleSnapshotLock,
        RingActionId::GridHistoryForward,
        RingActionId::GridToggleCheck,
        RingActionId::PinRepresentativeThumb,
        RingActionId::AddToBook,
        RingActionId::GridHistoryBack,
        RingActionId::GridToggleDetails,
    ])
}

fn default_image_profile() -> RingShortcutProfile {
    RingShortcutProfile::new(vec![
        RingActionId::ImageSlideshow,
        RingActionId::ImageToggleMetadata,
        RingActionId::ImageRotateRight,
        RingActionId::None,
        RingActionId::PinRepresentativeThumb,
        RingActionId::AddToBook,
        RingActionId::ImageRotateLeft,
        RingActionId::ImageCapture,
    ])
}

fn default_video_profile() -> RingShortcutProfile {
    RingShortcutProfile::new(vec![
        RingActionId::VideoLoop,
        RingActionId::VideoExternalPlayer,
        RingActionId::VideoTileMode,
        RingActionId::VideoBookmark,
        RingActionId::PinRepresentativeThumb,
        RingActionId::AddToBook,
        RingActionId::VideoMute,
        RingActionId::VideoCapture,
    ])
}

#[derive(Clone, Debug, PartialEq)]
pub enum PickerCommand {
    SetGridColumns(usize),
    SetSortOrder(crate::settings::SortOrder),
    SetThumbAspectAuto,
    SetThumbAspect(crate::settings::ThumbAspect),
    SetItemRating(u8),
    SetContainerRating(u8),
    SetSpreadMode(crate::settings::SpreadMode),
    SetReadingFlow(crate::settings::ReadingFlow),
    SetReadingDirection(crate::settings::ReadingDirection),
    SetFitMode(crate::settings::FullscreenFitMode),
    SetPostFilter(crate::adjustment::PostFilter),
    SetUpscaleModel(crate::ai::ModelKind),
    SetVideoVolume(f64),
    SetVideoPlaybackSpeed(f64),
    SetVideoContinuousMode(crate::video::VideoContinuousMode),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RingPickerRowId {
    GridColumns,
    GridSortOrder,
    GridThumbAspect,
    ItemRating,
    ContainerRating,
    SpreadMode,
    ReadingFlow,
    ReadingDirection,
    FitMode,
    PostFilter,
    UpscaleModel,
    VideoVolume,
    VideoPlaybackSpeed,
    VideoContinuousMode,
}

impl RingPickerRowId {
    pub fn label(self) -> &'static str {
        match self {
            Self::GridColumns => "列数",
            Self::GridSortOrder => "ソート",
            Self::GridThumbAspect => "サムネ比率",
            Self::ItemRating => "アイテム評価",
            Self::ContainerRating => "コンテナ評価",
            Self::SpreadMode => "見開き",
            Self::ReadingFlow => "連結方式",
            Self::ReadingDirection => "読み方向",
            Self::FitMode => "フィット",
            Self::PostFilter => "ポストフィルタ",
            Self::UpscaleModel => "アップスケール",
            Self::VideoVolume => "音量",
            Self::VideoPlaybackSpeed => "再生速度",
            Self::VideoContinuousMode => "連続再生",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RingPickerRatingTarget {
    /// Stable rating.db identity. Display indices are deliberately excluded:
    /// sort/filter/view rebuilds may rebind them while the picker stays open.
    pub path_key: String,
    pub source_path: PathBuf,
    pub meta: Option<crate::rating_db::RatingMeta>,
    /// Exact physical XMP target captured with the normal rating eligibility
    /// rules. Compiled-book pages and virtual pages keep this as `None`.
    pub xmp_target: Option<PathBuf>,
    pub before: u8,
    /// App-global rating publication generation when the picker opened. A
    /// later generation for this key proves that preview/final DB persistence
    /// succeeded even if a subsequent attempt fails.
    pub session_generation: u64,
}

/// リングを開いたときの**コンテナ評価の保存先**。
///
/// 項目評価 ([`RingPickerRatingTarget`]) と同じ理由で、表示ではなく識別子で持つ。
/// 確定のたびに「いまのフォルダ」を引き直していたので、リングを開いたまま前面の窓が
/// 変わると、別の窓のフォルダへ書き込み、Undo もそちら宛てに積んでいた
/// (v3.5.0 レビュー N01 / Q01)。
#[derive(Clone, Debug, PartialEq)]
pub struct RingPickerContainerTarget {
    pub path_key: String,
    pub source_path: PathBuf,
    pub meta: crate::rating_db::RatingMeta,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RingPickerOriginalState {
    pub grid_cols: usize,
    pub(crate) grid_sort_choice: crate::app::FolderSortChoice,
    pub thumb_aspect_auto: bool,
    pub thumb_aspect: crate::settings::ThumbAspect,
    pub item_rating_records: Vec<RingPickerRatingTarget>,
    pub container_rating: u8,
    /// リングを開いたときのコンテナ評価の保存先。書ける対象が無ければ `None`。
    pub container_rating_target: Option<RingPickerContainerTarget>,
    pub spread_mode: crate::settings::SpreadMode,
    pub reading_flow: crate::settings::ReadingFlow,
    pub reading_direction: crate::settings::ReadingDirection,
    pub fit_mode: crate::settings::FullscreenFitMode,
    pub post_filter: crate::adjustment::PostFilter,
    pub colorize: crate::colorize::ColorizeParams,
    pub upscale_model_key: Option<String>,
    pub video_volume: f64,
    pub video_playback_speed: f64,
    pub video_continuous_mode: crate::video::VideoContinuousMode,
}

/// リングを開いた時点で固定する一覧ソートの所有先。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RingPickerGridSortTarget {
    Global,
    Collection(crate::app::collection_grid::CollectionGridOrderTarget),
    Locked(crate::app::GridSortLockReason),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RingPickerPostFilterLayer {
    Page(Option<crate::adjustment::AdjustParams>),
    Favorite(uuid::Uuid, Option<crate::adjustment::AdjustParams>),
    Global(crate::adjustment::AdjustParams),
}

/// The one layer written by the first effective PostFilter preview.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RingPickerPostFilterPreviewBase {
    pub(crate) fs_idx: usize,
    pub(crate) item_key: String,
    pub(crate) layer: RingPickerPostFilterLayer,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RingPickerState {
    pub upscale_select_slots: crate::ai::upscale_slots::UpscaleSelectSlots,
    pub upscale_user_models: Vec<(String, String, bool)>,
    pub context: RingShortcutContext,
    /// リングを開いた **viewer context**。確定はここを mount した状態で行う。
    ///
    /// 画像・動画の行は「いまフルスクリーンの何番目か」を触る。確定時に引き直すと、
    /// リングを開いたまま前面の窓が変わったときに **操作していない別ウィンドウのページ**へ
    /// 保存し、表示エフェクトはその窓の変更前値まで失う (v3.5.0 レビュー S01)。
    /// 保存先を識別子で持つのは評価行 ([`RingPickerContainerTarget`]) と同じ理由。
    pub(crate) owner: crate::app::ViewerContextId,
    pub anchor: RingPickerAnchor,
    pub(crate) grid_sort_target: RingPickerGridSortTarget,
    pub original: RingPickerOriginalState,
    /// Own durable preview receipts and their candidate membership policy.
    pub(crate) preview_recipe: crate::rating_membership::RatingPreviewRecipe,
    pub(crate) rating_origin: Option<crate::rating_membership::RatingOrigin>,
    pub(crate) post_filter_preview_base: Option<Box<RingPickerPostFilterPreviewBase>>,
    pub row: usize,
    pub dirty_rows: Vec<RingPickerRowId>,
    pub x_close_armed: bool,
    pub drill: Option<PickerListState>,
    pub grid_cols: usize,
    pub(crate) grid_sort_choice: crate::app::FolderSortChoice,
    pub thumb_aspect_auto: bool,
    pub thumb_aspect: crate::settings::ThumbAspect,
    pub item_rating: u8,
    pub container_rating: u8,
    pub spread_mode: crate::settings::SpreadMode,
    pub reading_flow: crate::settings::ReadingFlow,
    pub reading_direction: crate::settings::ReadingDirection,
    pub fit_mode: crate::settings::FullscreenFitMode,
    pub post_filter: crate::adjustment::PostFilter,
    pub upscale_model_key: Option<String>,
    pub video_volume: f64,
    pub video_playback_speed: f64,
    pub video_continuous_mode: crate::video::VideoContinuousMode,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RingPickerAnchor {
    pub folder: Option<PathBuf>,
    pub item_key: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GamepadListCursor {
    pub selected: usize,
    pub scroll_top: usize,
}

impl GamepadListCursor {
    pub fn new(selected: usize) -> Self {
        Self {
            selected,
            scroll_top: selected.saturating_sub(5),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GamepadFavoritePickerTab {
    Favorites,
    SmartFolders,
}

impl GamepadFavoritePickerTab {
    pub fn label(self) -> &'static str {
        match self {
            Self::Favorites => "お気に入り",
            Self::SmartFolders => "スマートフォルダ",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FavoritePickerOwner {
    MainWindow,
    Viewer {
        context: crate::app::ViewerContextId,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GamepadFavoritePickerState {
    pub(crate) owner: FavoritePickerOwner,
    pub tab: GamepadFavoritePickerTab,
    pub favorites: GamepadListCursor,
    pub smart_folders: GamepadListCursor,
}

impl GamepadFavoritePickerState {
    pub fn active_cursor(&self) -> &GamepadListCursor {
        match self.tab {
            GamepadFavoritePickerTab::Favorites => &self.favorites,
            GamepadFavoritePickerTab::SmartFolders => &self.smart_folders,
        }
    }

    pub fn active_cursor_mut(&mut self) -> &mut GamepadListCursor {
        match self.tab {
            GamepadFavoritePickerTab::Favorites => &mut self.favorites,
            GamepadFavoritePickerTab::SmartFolders => &mut self.smart_folders,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GamepadLocationNav {
    Direct(PathBuf),
    DriveList,
    ReadingHistory,
    Bookmarks,
    RatingView(u8),
    BooksRoot,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GamepadLocationEntry {
    pub label: String,
    pub value: String,
    pub nav: GamepadLocationNav,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GamepadLocationPickerState {
    pub selected: usize,
    pub scroll_top: usize,
    pub entries: Vec<GamepadLocationEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GamepadVideoMarkerPickerState {
    pub selected: usize,
    pub scroll_top: usize,
}

impl RingPickerState {
    pub fn current_row(&self) -> usize {
        self.row
    }

    pub fn clamp_row(&mut self, row_count: usize) {
        if row_count == 0 {
            self.row = 0;
        } else if self.row >= row_count {
            self.row = row_count - 1;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickerListMode {
    RowValues(RingPickerRowId),
    PostFilterGroup,
    PostFilterItem { group: usize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PickerListState {
    pub mode: PickerListMode,
    pub selected: usize,
}

#[derive(Clone, Debug)]
pub struct MouseGestureState {
    pub owner: RightDragOwner,
    pub context: RightDragContext,
    pub start_time: Instant,
    pub start_pos: egui::Pos2,
    pub last_step_pos: egui::Pos2,
    pub current_pos: egui::Pos2,
    pub pattern: Vec<MouseGestureDirection>,
    pub armed: bool,
}

impl MouseGestureState {
    pub fn new(
        owner: RightDragOwner,
        context: RightDragContext,
        start_time: Instant,
        start_pos: egui::Pos2,
    ) -> Self {
        Self {
            owner,
            context,
            start_time,
            start_pos,
            last_step_pos: start_pos,
            current_pos: start_pos,
            pattern: Vec::new(),
            armed: false,
        }
    }

    pub fn elapsed(&self) -> Duration {
        #[cfg(all(test, windows))]
        if let Some(elapsed) =
            crate::app::native_video_context_menu_tests::frozen_press_elapsed(self.start_time)
        {
            return elapsed;
        }
        self.start_time.elapsed()
    }

    pub fn moved(&self) -> f32 {
        self.current_pos.distance(self.start_pos)
    }

    pub fn guide_visible(&self) -> bool {
        self.armed || self.elapsed() >= mouse_flick_menu_delay()
    }
}
#[derive(Clone, Debug)]
pub struct MouseFlickState {
    pub owner: RightDragOwner,
    pub context: RingShortcutContext,
    pub start_time: Instant,
    pub start_pos: egui::Pos2,
    pub current_pos: egui::Pos2,
    pub armed: bool,
}

impl MouseFlickState {
    pub fn new(
        owner: RightDragOwner,
        context: RingShortcutContext,
        start_time: Instant,
        start_pos: egui::Pos2,
    ) -> Self {
        Self {
            owner,
            context,
            start_time,
            start_pos,
            current_pos: start_pos,
            armed: false,
        }
    }

    pub fn elapsed(&self) -> Duration {
        #[cfg(all(test, windows))]
        if let Some(elapsed) =
            crate::app::native_video_context_menu_tests::frozen_press_elapsed(self.start_time)
        {
            return elapsed;
        }
        self.start_time.elapsed()
    }

    pub fn moved(&self) -> f32 {
        self.current_pos.distance(self.start_pos)
    }

    pub fn guide_visible(&self) -> bool {
        self.armed || self.elapsed() >= mouse_flick_menu_delay()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MouseFlickOutcome {
    None,
    ShortTap,
    Cancelled,
    Fired,
}

/// A completed right-drag operation whose side effects may be delayed until
/// the owning detached viewer context is mounted.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RightDragCommand {
    RingShortcut {
        context: RingShortcutContext,
        origin: crate::assigned_route::AssignmentOrigin,
        action: RingActionId,
        direction: RingDirection,
        source: &'static str,
    },
    MouseGesture {
        context: RightDragContext,
        origin: crate::assigned_route::AssignmentOrigin,
        action: RingActionId,
        pattern_label: String,
        show_result_toast: bool,
    },
    ViewerShortRightClick {
        context: RightDragContext,
        pos: egui::Pos2,
    },
}

impl RightDragCommand {
    pub(crate) fn context(&self) -> RightDragContext {
        match self {
            Self::RingShortcut { context, .. } => match context {
                RingShortcutContext::Grid => RightDragContext::Grid,
                RingShortcutContext::ImageFullscreen => RightDragContext::ImageFullscreen,
                RingShortcutContext::VideoFullscreen => RightDragContext::VideoFullscreen,
            },
            Self::MouseGesture { context, .. } | Self::ViewerShortRightClick { context, .. } => {
                *context
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RightDragRecognition {
    pub(crate) outcome: MouseFlickOutcome,
    pub(crate) command: Option<RightDragCommand>,
}

impl RightDragRecognition {
    pub(crate) fn outcome(outcome: MouseFlickOutcome) -> Self {
        Self {
            outcome,
            command: None,
        }
    }

    pub(crate) fn command(command: RightDragCommand) -> Self {
        Self {
            outcome: MouseFlickOutcome::Fired,
            command: Some(command),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eight_motion_gestures_roundtrip_and_legacy_four_motion_cleanup_is_local() {
        let mut settings = RingShortcutSettings::default();
        settings.mouse_gestures_image.bindings = ["URDL", "ULDRU", "URURUR", "URDLURDL"]
            .iter()
            .map(|p| {
                MouseGestureBinding::new(
                    parse_mouse_gesture_pattern(p).unwrap(),
                    RingActionId::CopyFiles,
                )
            })
            .collect();
        settings
            .mouse_gestures_image
            .bindings
            .push(MouseGestureBinding::new(
                vec![
                    MouseGestureDirection::Up,
                    MouseGestureDirection::Up,
                    MouseGestureDirection::Right,
                    MouseGestureDirection::Right,
                    MouseGestureDirection::Down,
                    MouseGestureDirection::Down,
                    MouseGestureDirection::Left,
                    MouseGestureDirection::Left,
                ],
                RingActionId::CopyFiles,
            ));
        let json = serde_json::to_string(&settings).unwrap();
        let restored: RingShortcutSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, settings);
        // Frozen shipped contract: compress consecutive directions before applying the four-motion limit.
        fn old_normalize(
            pattern: Vec<MouseGestureDirection>,
        ) -> Option<Vec<MouseGestureDirection>> {
            let mut out = Vec::new();
            for direction in pattern {
                if out.last() == Some(&direction) {
                    continue;
                }
                if out.len() >= 4 {
                    return None;
                }
                out.push(direction);
            }
            (!out.is_empty()).then_some(out)
        }
        let old_cleanup = |ring: &mut RingShortcutSettings| {
            ring.mouse_gestures_image.bindings.retain_mut(|b| {
                if let Some(pattern) = old_normalize(b.pattern.clone()) {
                    b.pattern = pattern;
                    true
                } else {
                    false
                }
            });
        };
        let mut old = restored.clone();
        old_cleanup(&mut old);
        assert_eq!(old.mouse_gestures_image.bindings.len(), 2);
        assert_eq!(old.mouse_buttons_grid, restored.mouse_buttons_grid);
        let mut bundle = crate::operation_customize_share::OperationCustomizeBundle::defaults();
        bundle.ring_shortcuts = restored;
        let loaded = crate::operation_customize_share::parse_json(
            &crate::operation_customize_share::to_json(&bundle).unwrap(),
        )
        .unwrap()
        .bundle;
        // Current normalization compresses repeated directions; 5..8 distinct motions survive.
        for code in ["ULDRU", "URURUR", "URDLURDL"] {
            let pattern = parse_mouse_gesture_pattern(code).unwrap();
            assert!(
                loaded
                    .ring_shortcuts
                    .mouse_gestures_image
                    .bindings
                    .iter()
                    .any(|b| b.pattern == pattern && b.action == RingActionId::CopyFiles)
            );
        }
        // Normalize the repeated direction row, then discard it because the first URDL already owns the shape.
        let mut expected_current = bundle.ring_shortcuts.clone();
        expected_current.mouse_gestures_image.bindings = ["URDL", "ULDRU", "URURUR", "URDLURDL"]
            .iter()
            .map(|p| {
                MouseGestureBinding::new(
                    parse_mouse_gesture_pattern(p).unwrap(),
                    RingActionId::CopyFiles,
                )
            })
            .collect();
        assert_eq!(loaded.ring_shortcuts, expected_current);
        let mut old_loaded = loaded.ring_shortcuts.clone();
        old_cleanup(&mut old_loaded);
        let mut expected_old = expected_current;
        expected_old.mouse_gestures_image.bindings =
            vec![old.mouse_gestures_image.bindings[0].clone()];
        assert_eq!(old_loaded, expected_old);
        assert_eq!(old.mouse_gestures_image.bindings.len(), 2); // The frozen old reader still retains both rows.
        assert_eq!(
            old.mouse_gestures_image.bindings[0],
            old.mouse_gestures_image.bindings[1]
        );
        let mut reconstructed_old = old_loaded.clone();
        reconstructed_old
            .mouse_gestures_image
            .bindings
            .push(old.mouse_gestures_image.bindings[1].clone());
        assert_eq!(reconstructed_old, old); // All other old-reader values remain identical.
        assert!(parse_mouse_gesture_pattern("URDLURDLU").is_none());
    }

    #[test]
    fn seekbar_wheel_missing_saved_setting_defaults_to_reverse() {
        let defaults = RingShortcutSettings::default();
        assert_eq!(defaults.seekbar_wheel_settings(), (true, 5));
        let mut saved = serde_json::to_value(&defaults).unwrap();
        saved
            .as_object_mut()
            .unwrap()
            .remove("seekbar_wheel_reverse");
        let loaded: RingShortcutSettings = serde_json::from_value(saved).unwrap();
        assert_eq!(loaded.seekbar_wheel_settings(), (true, 5));
        for reverse in [false, true] {
            let mut saved = serde_json::to_value(&defaults).unwrap();
            saved["seekbar_wheel_reverse"] = serde_json::json!(reverse);
            let loaded: RingShortcutSettings = serde_json::from_value(saved).unwrap();
            assert_eq!(loaded.seekbar_wheel_reverse, reverse);
        }
    }

    #[test]
    fn physical_parent_assignment_is_grid_only_and_roundtrips_without_defaults() {
        let action = RingActionId::GridPhysicalParentFolder;
        assert_eq!(action.as_str(), "grid_physical_parent_folder");
        assert_eq!(
            RingActionId::from_str(action.as_str()),
            Some(action.clone())
        );
        for &context in RingShortcutContext::all() {
            assert_eq!(
                action.is_valid_for_context(context),
                context == RingShortcutContext::Grid
            );
            assert_eq!(
                RingActionId::available_for_context(context).contains(&action),
                context == RingShortcutContext::Grid
            );
        }
        assert!(
            RingActionId::available_for_right_drag_context(RightDragContext::Grid)
                .contains(&action)
        );
        let defaults = RingShortcutSettings::default();
        assert!(!defaults.grid.slots.contains(&action));
        assert!(
            !defaults
                .mouse_gestures_grid
                .bindings
                .iter()
                .any(|binding| binding.action == action)
        );
        assert_ne!(defaults.mouse_buttons_grid.back, action);
        assert_ne!(defaults.mouse_buttons_grid.forward, action);
        assert_ne!(defaults.mouse_buttons_grid.middle, action);
        let mut settings = defaults;
        settings.profile_mut(RingShortcutContext::Grid).slots[0] = action.clone();
        settings.mouse_buttons_grid.back = action.clone();
        settings.mouse_buttons_grid.forward = action.clone();
        settings.mouse_buttons_grid.middle = action.clone();
        settings
            .mouse_gestures_grid
            .bindings
            .push(MouseGestureBinding::new(
                vec![MouseGestureDirection::Down, MouseGestureDirection::Up],
                action,
            ));
        let mut loaded: RingShortcutSettings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        loaded.sanitize();
        assert_eq!(loaded, settings);
    }

    #[test]
    fn copy_actions_are_candidates_in_grid_and_image_contexts_with_stable_ids() {
        let defaults = RingShortcutSettings::default();
        let mut settings = defaults.clone();
        let samples = [
            (RingActionId::CopyFiles, "copy_files"),
            (RingActionId::ImageCopyPath, "image_copy_path"),
            (RingActionId::ImageCopyFileName, "image_copy_file_name"),
            (
                RingActionId::ImageCopyToClipboard,
                "image_copy_to_clipboard",
            ),
            (RingActionId::CopyEditedImage, "copy_edited_image"),
        ];
        for (slot, (action, id)) in samples.into_iter().enumerate() {
            // The three image_* strings are existing saved assignment IDs.
            let saved = serde_json::json!(id);
            assert_eq!(
                serde_json::from_value::<RingActionId>(saved.clone()).unwrap(),
                action
            );
            assert_eq!(serde_json::to_value(&action).unwrap(), saved);
            assert_eq!(RingActionId::from_str(id), Some(action.clone()));
            for &context in RingShortcutContext::all() {
                let valid = context != RingShortcutContext::VideoFullscreen;
                assert_eq!(action.is_valid_for_context(context), valid);
                assert_eq!(
                    RingActionId::available_for_context(context).contains(&action),
                    valid
                );
                assert_eq!(
                    RingActionId::available_for_mouse_button_context(context).contains(&action),
                    valid
                );
                assert_eq!(action.is_valid_for_mouse_button_context(context), valid);
                assert!(!defaults.profile(context).slots.contains(&action));
                for button in [
                    MouseButtonSlot::Back,
                    MouseButtonSlot::Forward,
                    MouseButtonSlot::Middle,
                ] {
                    assert_ne!(
                        defaults.mouse_button_profile(context).action(button),
                        action
                    );
                }
                if valid {
                    settings.profile_mut(context).slots[slot] = action.clone();
                }
            }
            use MouseGestureDirection::{Down, Left, Right, Up};
            let patterns = [
                [Up, Left],
                [Up, Right],
                [Down, Left],
                [Down, Right],
                [Up, Down],
            ];
            for drag in [RightDragContext::Grid, RightDragContext::ImageFullscreen] {
                assert!(RingActionId::available_for_right_drag_context(drag).contains(&action));
                settings
                    .mouse_gesture_profile_mut(drag)
                    .bindings
                    .push(MouseGestureBinding::new(
                        patterns[slot].to_vec(),
                        action.clone(),
                    ));
            }
        }
        let mut loaded: RingShortcutSettings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        loaded.sanitize();
        assert_eq!(
            loaded, settings,
            "saved copy assignments must survive sanitize"
        );
    }

    #[test]
    fn grid_column_actions_11_to_20_are_selectable_and_roundtrip() {
        let available = RingActionId::available_for_context(RingShortcutContext::Grid);
        for cols in 11..=20 {
            let id = format!("grid_column_count_{cols}");
            let action = RingActionId::from_str(&id).expect("registered grid column action");
            assert_eq!(action.as_str(), id);
            assert!(action.is_valid_for_context(RingShortcutContext::Grid));
            assert!(available.contains(&action));
        }
    }

    #[test]
    fn clean_install_defaults_acknowledge_mouse_navigation_without_changing_legacy_serde() {
        let clean = RingShortcutSettings::clean_install_defaults();
        assert!(clean.mouse_nav_prompt_done);
        let mut legacy = RingShortcutSettings::default();
        assert!(!legacy.mouse_nav_prompt_done);
        let mut missing: RingShortcutSettings = serde_json::from_str("{}").unwrap();
        assert!(missing.right_drag_grid.is_none());
        missing.sanitize();
        assert_eq!(missing, legacy);
        legacy.mouse_nav_prompt_done = true;
        assert_eq!(clean, legacy);
        for &context in RingShortcutContext::all() {
            let buttons = clean.mouse_button_profile(context);
            assert_eq!(buttons.back, RingActionId::GridHistoryBack);
            assert_eq!(buttons.forward, RingActionId::GridHistoryForward);
            assert_eq!(buttons.middle, RingActionId::None);
        }
        let mut normalized = clean.clone();
        normalized.sanitize();
        assert_eq!(normalized, clean);
    }

    #[test]
    fn default_profiles_match_design_slots() {
        let defaults = RingShortcutSettings::default();
        assert_eq!(defaults.mouse_flick_enabled, false);
        assert!(!defaults.select_grid_item_on_right_drag_start);
        for &context in RightDragContext::all() {
            assert_eq!(defaults.right_drag_mode(context), RightDragMode::Disabled);
        }
        assert_eq!(
            defaults
                .mouse_gestures_grid
                .action_for_pattern(&[MouseGestureDirection::Up]),
            RingActionId::GridParentFolder
        );
        assert_eq!(
            defaults
                .mouse_gestures_image
                .action_for_pattern(&[MouseGestureDirection::Right]),
            RingActionId::ImageRotateRight
        );
        assert_eq!(
            defaults
                .mouse_gestures_video
                .action_for_pattern(&[MouseGestureDirection::Left]),
            RingActionId::VideoMute
        );
        assert!(defaults.mouse_gestures_edit.bindings.is_empty());
        assert_eq!(defaults.gamepad_ring_enabled, true);
        assert!(defaults.mouse_ring_help_visible);
        assert!(defaults.mouse_gesture_help_visible);
        assert!(defaults.mouse_gesture_result_toast_visible);
        assert_eq!(defaults.shift_wheel_pair, WheelPairActionId::None);
        assert_eq!(defaults.alt_wheel_pair, WheelPairActionId::None);
        assert_eq!(
            defaults.mouse_back_forward_action,
            MouseBackForwardActionId::None
        );
        for &context in RingShortcutContext::all() {
            let profile = defaults.mouse_button_profile(context);
            assert_eq!(profile.back, RingActionId::GridHistoryBack);
            assert_eq!(profile.forward, RingActionId::GridHistoryForward);
            assert_eq!(profile.middle, RingActionId::None);
        }
        assert_eq!(defaults.mouse_nav_prompt_done, false);
        assert_eq!(defaults.x_picker_hint_shown, false);
        assert_eq!(
            defaults.grid.slots[RingDirection::Up.slot_index()],
            RingActionId::GridParentFolder
        );
        assert_eq!(
            defaults.grid.slots[RingDirection::DownLeft.slot_index()],
            RingActionId::AddToBook
        );
        assert_eq!(
            defaults.grid.slots[RingDirection::DownRight.slot_index()],
            RingActionId::GridToggleCheck
        );
        assert_eq!(
            defaults.image.slots[RingDirection::Up.slot_index()],
            RingActionId::ImageSlideshow
        );
        assert_eq!(
            defaults.image.slots[RingDirection::UpRight.slot_index()],
            RingActionId::ImageToggleMetadata
        );
        assert_eq!(
            defaults.image.slots[RingDirection::DownLeft.slot_index()],
            RingActionId::AddToBook
        );
        assert_eq!(
            defaults.image.slots[RingDirection::UpLeft.slot_index()],
            RingActionId::ImageCapture
        );
        assert_eq!(
            defaults.video.slots[RingDirection::Up.slot_index()],
            RingActionId::VideoLoop
        );
        assert_eq!(
            defaults.video.slots[RingDirection::DownLeft.slot_index()],
            RingActionId::AddToBook
        );
        assert_eq!(
            defaults.video.slots[RingDirection::DownRight.slot_index()],
            RingActionId::VideoBookmark
        );
        assert_eq!(
            defaults.video.slots[RingDirection::UpLeft.slot_index()],
            RingActionId::VideoCapture
        );
    }

    #[test]
    fn missing_mouse_gesture_result_toast_setting_defaults_to_visible() {
        let mut legacy = serde_json::to_value(RingShortcutSettings::default()).unwrap();
        legacy
            .as_object_mut()
            .unwrap()
            .remove("mouse_gesture_result_toast_visible");

        let loaded: RingShortcutSettings = serde_json::from_value(legacy).unwrap();

        assert!(loaded.mouse_gesture_result_toast_visible);
    }

    #[test]
    fn mouse_gesture_patterns_parse_symbols_and_letters() {
        use MouseGestureDirection::*;
        assert_eq!(parse_mouse_gesture_pattern("↓→"), Some(vec![Down, Right]));
        assert_eq!(parse_mouse_gesture_pattern("D R"), Some(vec![Down, Right]));
        assert_eq!(parse_mouse_gesture_pattern("up"), Some(vec![Up]));
        assert_eq!(
            parse_mouse_gesture_pattern("down,right"),
            Some(vec![Down, Right])
        );
        assert_eq!(parse_mouse_gesture_pattern("↓↓→"), Some(vec![Down, Right]));
        assert_eq!(
            parse_mouse_gesture_pattern("URDL"),
            Some(vec![Up, Right, Down, Left])
        );
        assert_eq!(parse_mouse_gesture_pattern("URDLU").unwrap().len(), 5);
        assert_eq!(parse_mouse_gesture_pattern("URDLURDLU"), None);
        assert_eq!(format_mouse_gesture_pattern(&[Down, Right]), "↓→");
    }

    #[test]
    fn mouse_gesture_binding_index_requires_exact_pattern() {
        use MouseGestureDirection::*;

        let profile = MouseGestureProfile {
            bindings: vec![
                MouseGestureBinding::new(vec![Up], RingActionId::GridParentFolder),
                MouseGestureBinding::new(vec![Down, Right], RingActionId::GridToggleDetails),
            ],
        };

        assert_eq!(profile.binding_index_for_pattern(&[Up]), Some(0));
        assert_eq!(profile.binding_index_for_pattern(&[Down, Right]), Some(1));
        assert_eq!(profile.binding_index_for_pattern(&[Up, Down]), None);
        assert_eq!(profile.binding_index_for_pattern(&[]), None);
    }

    #[test]
    fn mouse_gesture_profile_ignores_unknown_directions_on_load() {
        let mut profile: MouseGestureProfile = serde_json::from_str(
            r#"{"bindings":[{"pattern":["up","future","right"],"action":"grid_parent_folder"}]}"#,
        )
        .unwrap();

        profile.sanitize(RightDragContext::Grid);

        assert_eq!(profile.bindings.len(), 1);
        assert_eq!(
            profile.bindings[0].pattern,
            vec![MouseGestureDirection::Up, MouseGestureDirection::Right]
        );
        assert_eq!(profile.bindings[0].action, RingActionId::GridParentFolder);
    }
    #[test]
    fn right_drag_modes_inherit_legacy_toggle_until_configured() {
        // Missing fields still use the released flag; Default now explicitly disables.
        let mut settings: RingShortcutSettings =
            serde_json::from_str(r#"{"mouse_flick_enabled":true}"#).unwrap();
        assert_eq!(
            settings.right_drag_mode(RightDragContext::Grid),
            RightDragMode::RingShortcut
        );
        assert_eq!(
            settings.right_drag_mode(RightDragContext::ImageFullscreen),
            RightDragMode::RingShortcut
        );
        assert_eq!(
            settings.right_drag_mode(RightDragContext::VideoFullscreen),
            RightDragMode::RingShortcut
        );
        assert_eq!(
            settings.right_drag_mode(RightDragContext::EditMode),
            RightDragMode::Disabled
        );

        settings.set_right_drag_mode(RightDragContext::Grid, RightDragMode::Disabled);
        settings.set_right_drag_mode(
            RightDragContext::ImageFullscreen,
            RightDragMode::MouseGesture,
        );
        assert_eq!(
            settings.right_drag_mode(RightDragContext::Grid),
            RightDragMode::Disabled
        );
        assert_eq!(
            settings.right_drag_mode(RightDragContext::ImageFullscreen),
            RightDragMode::MouseGesture
        );
        assert_eq!(
            settings.right_drag_mode(RightDragContext::VideoFullscreen),
            RightDragMode::RingShortcut
        );
    }

    #[test]
    fn sanitize_disables_imported_edit_mode_ring_shortcut() {
        let mut settings = RingShortcutSettings::default();
        settings.right_drag_edit = Some(RightDragMode::RingShortcut);
        settings.sanitize();
        assert_eq!(
            settings.right_drag_mode(RightDragContext::EditMode),
            RightDragMode::Disabled
        );
    }

    #[test]
    fn grid_right_drag_start_selection_setting_defaults_and_round_trips() {
        let legacy: RingShortcutSettings = serde_json::from_str("{}").unwrap();
        assert!(!legacy.select_grid_item_on_right_drag_start);

        let mut settings = RingShortcutSettings::default();
        settings.select_grid_item_on_right_drag_start = true;
        let json = serde_json::to_string(&settings).unwrap();
        let loaded: RingShortcutSettings = serde_json::from_str(&json).unwrap();
        assert!(loaded.select_grid_item_on_right_drag_start);

        let mut sanitized = loaded;
        sanitized.sanitize();
        assert!(sanitized.select_grid_item_on_right_drag_start);
    }

    #[test]
    fn viewer_short_right_click_actions_default_and_round_trip_separately() {
        let legacy: RingShortcutSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(
            legacy.viewer_short_right_click_action(RightDragContext::ImageFullscreen),
            Some(ViewerShortRightClickAction::ContextMenu)
        );
        assert_eq!(
            legacy.viewer_short_right_click_action(RightDragContext::VideoFullscreen),
            Some(ViewerShortRightClickAction::ContextMenu)
        );
        assert_eq!(
            legacy.viewer_short_right_click_action(RightDragContext::Grid),
            None
        );
        assert_eq!(
            legacy.viewer_short_right_click_action(RightDragContext::EditMode),
            None
        );

        let mut settings = RingShortcutSettings::default();
        settings.set_viewer_short_right_click_action(
            RightDragContext::ImageFullscreen,
            ViewerShortRightClickAction::None,
        );
        settings.set_viewer_short_right_click_action(
            RightDragContext::VideoFullscreen,
            ViewerShortRightClickAction::CloseFullscreen,
        );
        let json = serde_json::to_string(&settings).unwrap();
        let loaded: RingShortcutSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(
            loaded.viewer_short_right_click_action(RightDragContext::ImageFullscreen),
            Some(ViewerShortRightClickAction::None)
        );
        assert_eq!(
            loaded.viewer_short_right_click_action(RightDragContext::VideoFullscreen),
            Some(ViewerShortRightClickAction::CloseFullscreen)
        );
    }

    #[test]
    fn viewer_short_right_click_unknown_value_sanitizes_to_legacy_close() {
        let mut settings: RingShortcutSettings = serde_json::from_str(
            r#"{"short_right_click_image":"future_action","short_right_click_video":"none"}"#,
        )
        .unwrap();

        assert_eq!(
            settings.short_right_click_image,
            ViewerShortRightClickAction::Unknown("future_action".to_string())
        );
        settings.sanitize();
        assert_eq!(
            settings.short_right_click_image,
            ViewerShortRightClickAction::CloseFullscreen
        );
        assert_eq!(
            settings.short_right_click_video,
            ViewerShortRightClickAction::None
        );
    }
    #[test]
    fn toggle_maximize_action_round_trips_and_is_grid_only() {
        // as_str <-> from_str (設定永続化のラウンドトリップ)。
        assert_eq!(RingActionId::ToggleMaximize.as_str(), "toggle_maximize");
        assert_eq!(
            RingActionId::from_str("toggle_maximize"),
            Some(RingActionId::ToggleMaximize)
        );
        // グリッド (メインウィンドウ) のリング / マウスボタン両方の候補に出る。
        assert!(RingActionId::ToggleMaximize.is_valid_for_context(RingShortcutContext::Grid));
        assert!(
            RingActionId::available_for_context(RingShortcutContext::Grid)
                .contains(&RingActionId::ToggleMaximize)
        );
        // フルスクリーン (画像/動画) では最大化が無意味なので候補に出さない。
        assert!(
            !RingActionId::ToggleMaximize
                .is_valid_for_context(RingShortcutContext::ImageFullscreen)
        );
        assert!(
            !RingActionId::ToggleMaximize
                .is_valid_for_context(RingShortcutContext::VideoFullscreen)
        );
        assert_eq!(
            RingActionId::ToggleMaximize.label_for_context(RingShortcutContext::Grid),
            "ウィンドウ最大化/復元"
        );
    }

    #[test]
    fn settings_dialog_actions_round_trip_and_are_grid_only() {
        let samples = [
            (
                RingActionId::OpenPreferences,
                "open_preferences",
                "環境設定を開く",
            ),
            (
                RingActionId::OpenOperationCustomize,
                "open_operation_customize",
                "操作カスタマイズを開く",
            ),
        ];

        for (action, id, label) in samples {
            assert_eq!(action.as_str(), id);
            assert_eq!(RingActionId::from_str(id), Some(action.clone()));
            assert_eq!(action.label_for_context(RingShortcutContext::Grid), label);
            assert!(action.is_valid_for_context(RingShortcutContext::Grid));
            assert!(
                RingActionId::available_for_context(RingShortcutContext::Grid).contains(&action)
            );
            for context in [
                RingShortcutContext::ImageFullscreen,
                RingShortcutContext::VideoFullscreen,
            ] {
                assert!(!action.is_valid_for_context(context));
                assert!(!RingActionId::available_for_context(context).contains(&action));
            }
        }
    }

    #[test]
    fn collection_add_round_trips_in_all_ring_contexts() {
        let action = RingActionId::AddToCollection;
        assert_eq!(action.as_str(), "add_to_collection");
        assert_eq!(
            RingActionId::from_str("add_to_collection"),
            Some(action.clone())
        );
        for context in [
            RingShortcutContext::Grid,
            RingShortcutContext::ImageFullscreen,
            RingShortcutContext::VideoFullscreen,
        ] {
            assert!(action.is_valid_for_context(context));
            assert!(RingActionId::available_for_context(context).contains(&action));
            assert!(RingActionId::available_for_mouse_button_context(context).contains(&action));
        }
    }

    #[test]
    fn history_clear_actions_round_trip_and_are_grid_only() {
        let samples = [
            (
                RingActionId::ClearSearchInputHistory,
                "clear_search_input_history",
                "検索欄の入力履歴をすべて消去",
            ),
            (
                RingActionId::ClearReadingHistory,
                "clear_reading_history",
                "閲覧履歴をすべてクリア",
            ),
            (
                RingActionId::ClearRecentFolders,
                "clear_recent_folders",
                "最近開いたフォルダ履歴をクリア",
            ),
            (
                RingActionId::ClearQuickFolderSlots,
                "clear_quick_folder_slots",
                "A/B の記憶した場所と一覧位置をクリア",
            ),
        ];

        for (action, id, label) in samples {
            assert_eq!(action.as_str(), id);
            assert_eq!(RingActionId::from_str(id), Some(action.clone()));
            assert_eq!(action.label_for_context(RingShortcutContext::Grid), label);
            assert!(action.is_valid_for_context(RingShortcutContext::Grid));
            assert!(
                RingActionId::available_for_context(RingShortcutContext::Grid).contains(&action)
            );
            assert!(
                RingActionId::available_for_mouse_button_context(RingShortcutContext::Grid)
                    .contains(&action)
            );
            for context in [
                RingShortcutContext::ImageFullscreen,
                RingShortcutContext::VideoFullscreen,
            ] {
                assert!(!action.is_valid_for_context(context));
                assert!(!RingActionId::available_for_context(context).contains(&action));
            }
        }
    }

    #[test]
    fn minimize_window_action_round_trips_and_is_available_everywhere() {
        let action = RingActionId::MinimizeWindow;
        assert_eq!(action.as_str(), "minimize_window");
        assert_eq!(
            RingActionId::from_str("minimize_window"),
            Some(action.clone())
        );
        assert_eq!(
            action.label_for_context(RingShortcutContext::ImageFullscreen),
            "ウィンドウ最小化"
        );
        for context in [
            RingShortcutContext::Grid,
            RingShortcutContext::ImageFullscreen,
            RingShortcutContext::VideoFullscreen,
        ] {
            assert!(action.is_valid_for_context(context));
            assert!(RingActionId::available_for_context(context).contains(&action));
            assert!(action.is_valid_for_mouse_button_context(context));
        }
    }

    #[test]
    fn explicit_container_open_actions_are_grid_candidates() {
        let samples = [
            (
                RingActionId::GridOpenSelectedAsPage,
                "grid_open_selected_as_page",
                "ページを開く",
            ),
            (
                RingActionId::GridOpenSelectedAsList,
                "grid_open_selected_as_list",
                "一覧を開く",
            ),
        ];

        for (action, id, label) in samples {
            assert_eq!(action.as_str(), id);
            assert_eq!(RingActionId::from_str(id), Some(action.clone()));
            assert_eq!(action.label_for_context(RingShortcutContext::Grid), label);
            assert!(action.is_valid_for_context(RingShortcutContext::Grid));
            assert!(
                RingActionId::available_for_context(RingShortcutContext::Grid).contains(&action)
            );
            assert!(!action.is_valid_for_context(RingShortcutContext::ImageFullscreen));
            assert!(!action.is_valid_for_context(RingShortcutContext::VideoFullscreen));
        }
    }

    #[test]
    fn grid_scroll_actions_round_trip_and_are_grid_only() {
        let samples = [
            (
                RingActionId::GridScrollTop,
                "grid_scroll_top",
                "一覧の先頭へスクロール",
            ),
            (
                RingActionId::GridScrollBottom,
                "grid_scroll_bottom",
                "一覧の末尾へスクロール",
            ),
        ];

        for (action, id, label) in samples {
            assert_eq!(action.as_str(), id);
            assert_eq!(RingActionId::from_str(id), Some(action.clone()));
            assert_eq!(action.label_for_context(RingShortcutContext::Grid), label);
            assert!(action.is_valid_for_context(RingShortcutContext::Grid));
            assert!(
                RingActionId::available_for_context(RingShortcutContext::Grid).contains(&action)
            );
            assert!(
                RingActionId::available_for_mouse_button_context(RingShortcutContext::Grid)
                    .contains(&action)
            );
            for context in [
                RingShortcutContext::ImageFullscreen,
                RingShortcutContext::VideoFullscreen,
            ] {
                assert!(!action.is_valid_for_context(context));
                assert!(!RingActionId::available_for_context(context).contains(&action));
            }
        }
    }

    #[test]
    fn grid_edge_move_actions_round_trip_and_are_grid_only() {
        let samples = [
            (
                RingActionId::GridMoveFirst,
                "grid_move_first",
                "先頭の項目へ移動 (Home)",
            ),
            (
                RingActionId::GridMoveLast,
                "grid_move_last",
                "末尾の項目へ移動 (End)",
            ),
        ];

        for (action, id, label) in samples {
            assert_eq!(action.as_str(), id);
            assert_eq!(RingActionId::from_str(id), Some(action.clone()));
            assert_eq!(action.label_for_context(RingShortcutContext::Grid), label);
            assert!(action.is_valid_for_context(RingShortcutContext::Grid));
            assert!(
                RingActionId::available_for_context(RingShortcutContext::Grid).contains(&action)
            );
            assert!(
                RingActionId::available_for_mouse_button_context(RingShortcutContext::Grid)
                    .contains(&action)
            );
            for context in [
                RingShortcutContext::ImageFullscreen,
                RingShortcutContext::VideoFullscreen,
            ] {
                assert!(!action.is_valid_for_context(context));
                assert!(!RingActionId::available_for_context(context).contains(&action));
            }
        }
    }

    #[test]
    fn location_navigation_actions_round_trip_and_are_global_ring_candidates() {
        let samples = [
            (
                RingActionId::OpenFavorite1,
                "open_favorite_1",
                "お気に入り 1",
            ),
            (
                RingActionId::OpenFavorite20,
                "open_favorite_20",
                "お気に入り 20",
            ),
            (
                RingActionId::OpenDriveC,
                "open_drive_c",
                "ドライブ C:\\ のルートを開く",
            ),
            (
                RingActionId::OpenDriveZ,
                "open_drive_z",
                "ドライブ Z:\\ のルートを開く",
            ),
            (
                RingActionId::OpenLocationDriveList,
                "open_location_drive_list",
                "ドライブ一覧",
            ),
            (
                RingActionId::OpenLocationRating5,
                "open_location_rating_5",
                "★5一覧",
            ),
            (
                RingActionId::OpenLocationDownloads,
                "open_location_downloads",
                "ダウンロード",
            ),
        ];

        for (action, id, label) in samples {
            assert_eq!(action.as_str(), id);
            assert_eq!(RingActionId::from_str(id), Some(action.clone()));
            assert_eq!(action.label_for_context(RingShortcutContext::Grid), label);
            for context in [
                RingShortcutContext::Grid,
                RingShortcutContext::ImageFullscreen,
                RingShortcutContext::VideoFullscreen,
            ] {
                assert!(action.is_valid_for_context(context));
                assert!(RingActionId::available_for_context(context).contains(&action));
            }
        }

        assert_eq!(
            RingActionId::favorite_slot_action(20),
            Some(RingActionId::OpenFavorite20)
        );
        assert_eq!(
            RingActionId::OpenFavorite20.favorite_slot_number(),
            Some(20)
        );
        assert_eq!(
            RingActionId::drive_action('z'),
            Some(RingActionId::OpenDriveZ)
        );
        assert_eq!(RingActionId::OpenDriveZ.drive_letter(), Some('Z'));
    }

    #[test]
    fn mouse_flick_static_guide_waits_until_long_press() {
        let pos = egui::pos2(10.0, 20.0);
        let flick = MouseFlickState::new(
            RightDragOwner::Root,
            RingShortcutContext::ImageFullscreen,
            Instant::now() - mouse_flick_guide_delay() - Duration::from_millis(1),
            pos,
        );
        assert!(!flick.guide_visible());

        let flick = MouseFlickState::new(
            RightDragOwner::Root,
            RingShortcutContext::ImageFullscreen,
            Instant::now() - mouse_flick_menu_delay() - Duration::from_millis(1),
            pos,
        );
        assert!(flick.guide_visible());

        let mut flick = MouseFlickState::new(
            RightDragOwner::Root,
            RingShortcutContext::ImageFullscreen,
            Instant::now(),
            pos,
        );
        flick.armed = true;
        assert!(flick.guide_visible());
    }

    #[test]
    fn sanitize_clears_unknown_and_wrong_context_actions() {
        let mut settings = RingShortcutSettings::default();
        settings.grid.slots[0] = RingActionId::Unknown("future_action".to_string());
        settings.grid.slots[1] = RingActionId::ToggleWindowMode;
        settings.grid.slots[2] = RingActionId::ToggleDetachedViewer;
        settings.image.slots[1] = RingActionId::VideoCapture;
        settings.video.slots.push(RingActionId::ImageCapture);
        settings.shift_wheel_pair = WheelPairActionId::Unknown("future_wheel".to_string());
        settings.mouse_back_forward_action =
            MouseBackForwardActionId::Unknown("future_mouse_nav".to_string());
        settings.mouse_buttons_grid.back = RingActionId::Unknown("future_mouse_button".to_string());
        settings.mouse_buttons_image.forward = RingActionId::VideoCapture;
        settings.mouse_buttons_image.middle = RingActionId::OpenDriveC;
        settings.mouse_buttons_video.back = RingActionId::ImageCapture;
        settings.mouse_buttons_video.middle = RingActionId::ImageHome;
        settings.right_drag_grid = Some(RightDragMode::Unknown("future_mode".to_string()));
        settings.right_drag_image = Some(RightDragMode::MouseGesture);
        settings
            .mouse_gestures_grid
            .bindings
            .push(MouseGestureBinding::new(
                vec![
                    MouseGestureDirection::Up,
                    MouseGestureDirection::Up,
                    MouseGestureDirection::Right,
                ],
                RingActionId::VideoCapture,
            ));

        settings.sanitize();

        assert_eq!(settings.grid.slots[0], RingActionId::None);
        assert_eq!(settings.grid.slots[1], RingActionId::None);
        assert_eq!(settings.grid.slots[2], RingActionId::None);
        assert_eq!(settings.image.slots[1], RingActionId::None);
        assert_eq!(settings.video.slots.len(), RING_SHORTCUT_SLOT_COUNT);
        assert_eq!(settings.shift_wheel_pair, WheelPairActionId::None);
        assert_eq!(
            settings.mouse_back_forward_action,
            MouseBackForwardActionId::None
        );
        assert_eq!(settings.mouse_buttons_grid.back, RingActionId::None);
        assert_eq!(settings.mouse_buttons_image.forward, RingActionId::None);
        // Opening a place is a valid button action in the viewer since every screen opened.
        assert_eq!(
            settings.mouse_buttons_image.middle,
            RingActionId::OpenDriveC
        );
        assert_eq!(settings.mouse_buttons_video.back, RingActionId::None);
        assert_eq!(settings.mouse_buttons_video.middle, RingActionId::None);
        assert_eq!(
            settings.right_drag_mode(RightDragContext::Grid),
            RightDragMode::Disabled
        );
        assert_eq!(
            settings.right_drag_mode(RightDragContext::ImageFullscreen),
            RightDragMode::MouseGesture
        );
        // Unsupported first rows become None, then disappear at the boundary.
        assert!(
            !settings
                .mouse_gestures_grid
                .bindings
                .iter()
                .any(|b| b.pattern == [MouseGestureDirection::Up, MouseGestureDirection::Right])
        );
        assert_eq!(
            settings
                .mouse_gestures_grid
                .action_for_pattern(&[MouseGestureDirection::Up, MouseGestureDirection::Right,]),
            RingActionId::None
        );
    }

    #[test]
    fn fullscreen_viewer_toggles_are_available_only_in_fullscreen_contexts() {
        assert!(!RingActionId::ToggleWindowMode.is_valid_for_context(RingShortcutContext::Grid));
        assert!(
            !RingActionId::ToggleDetachedViewer.is_valid_for_context(RingShortcutContext::Grid)
        );
        assert!(
            RingActionId::ToggleWindowMode
                .is_valid_for_context(RingShortcutContext::ImageFullscreen)
        );
        assert!(
            RingActionId::ToggleDetachedViewer
                .is_valid_for_context(RingShortcutContext::ImageFullscreen)
        );
        assert!(
            RingActionId::ToggleWindowMode
                .is_valid_for_context(RingShortcutContext::VideoFullscreen)
        );
        assert!(
            RingActionId::ToggleDetachedViewer
                .is_valid_for_context(RingShortcutContext::VideoFullscreen)
        );

        assert!(
            !RingActionId::available_for_context(RingShortcutContext::Grid)
                .contains(&RingActionId::ToggleWindowMode)
        );
        assert!(
            !RingActionId::available_for_context(RingShortcutContext::Grid)
                .contains(&RingActionId::ToggleDetachedViewer)
        );
        assert!(
            RingActionId::available_for_context(RingShortcutContext::ImageFullscreen)
                .contains(&RingActionId::ToggleWindowMode)
        );
        assert!(
            RingActionId::available_for_context(RingShortcutContext::VideoFullscreen)
                .contains(&RingActionId::ToggleWindowMode)
        );
    }

    #[test]
    fn close_fullscreen_action_round_trips_and_is_fullscreen_only() {
        let action = RingActionId::CloseFullscreen;
        assert_eq!(action.as_str(), "close_fullscreen");
        assert_eq!(
            RingActionId::from_str("close_fullscreen"),
            Some(action.clone())
        );
        assert!(!action.is_valid_for_context(RingShortcutContext::Grid));
        assert!(action.is_valid_for_context(RingShortcutContext::ImageFullscreen));
        assert!(action.is_valid_for_context(RingShortcutContext::VideoFullscreen));
        assert!(!RingActionId::available_for_context(RingShortcutContext::Grid).contains(&action));
        assert!(
            RingActionId::available_for_context(RingShortcutContext::ImageFullscreen)
                .contains(&action)
        );
        assert!(
            RingActionId::available_for_context(RingShortcutContext::VideoFullscreen)
                .contains(&action)
        );
        assert_eq!(
            action.label_for_context(RingShortcutContext::ImageFullscreen),
            "画像フルスクリーンを閉じる"
        );
        assert_eq!(
            action.label_for_context(RingShortcutContext::VideoFullscreen),
            "動画フルスクリーンを閉じる"
        );
    }

    #[test]
    fn main_window_close_is_grid_only_and_application_quit_is_available_everywhere() {
        let close = RingActionId::CloseMainWindow;
        assert_eq!(close.as_str(), "close_main_window");
        assert_eq!(
            RingActionId::from_str("close_main_window"),
            Some(close.clone())
        );
        assert_eq!(
            close.label_for_context(RingShortcutContext::Grid),
            "メインウィンドウを閉じる"
        );
        assert!(close.is_valid_for_context(RingShortcutContext::Grid));
        assert!(RingActionId::available_for_context(RingShortcutContext::Grid).contains(&close));
        assert!(
            RingActionId::available_for_mouse_button_context(RingShortcutContext::Grid)
                .contains(&close)
        );
        for context in [
            RingShortcutContext::ImageFullscreen,
            RingShortcutContext::VideoFullscreen,
        ] {
            assert!(!close.is_valid_for_context(context));
            assert!(!RingActionId::available_for_context(context).contains(&close));
            assert!(!RingActionId::available_for_mouse_button_context(context).contains(&close));
        }

        let quit = RingActionId::QuitApplication;
        assert_eq!(quit.as_str(), "quit_application");
        assert_eq!(
            RingActionId::from_str("quit_application"),
            Some(quit.clone())
        );
        for context in [
            RingShortcutContext::Grid,
            RingShortcutContext::ImageFullscreen,
            RingShortcutContext::VideoFullscreen,
        ] {
            assert_eq!(quit.label_for_context(context), "アプリを終了する");
            assert!(quit.is_valid_for_context(context));
            assert!(RingActionId::available_for_context(context).contains(&quit));
            assert!(RingActionId::available_for_mouse_button_context(context).contains(&quit));
        }

        assert_ne!(RingActionId::CloseMainWindow, RingActionId::CloseFullscreen);
        assert_ne!(RingActionId::QuitApplication, RingActionId::CloseFullscreen);
    }

    #[test]
    fn application_quit_is_not_available_in_edit_mode_gestures() {
        assert!(
            !RingActionId::available_for_right_drag_context(RightDragContext::EditMode)
                .contains(&RingActionId::QuitApplication)
        );
        let mut profile = MouseGestureProfile {
            bindings: vec![gesture_binding(
                &[MouseGestureDirection::Down],
                RingActionId::QuitApplication,
            )],
        };
        profile.sanitize(RightDragContext::EditMode);
        assert_eq!(profile.bindings[0].action, RingActionId::None);
    }

    #[test]
    fn image_boundary_actions_are_available_only_for_image_fullscreen() {
        for action in [RingActionId::ImageHome, RingActionId::ImageEnd] {
            assert!(!action.is_valid_for_context(RingShortcutContext::Grid));
            assert!(action.is_valid_for_context(RingShortcutContext::ImageFullscreen));
            assert!(!action.is_valid_for_context(RingShortcutContext::VideoFullscreen));
            assert!(
                !RingActionId::available_for_context(RingShortcutContext::Grid).contains(&action)
            );
            assert!(
                RingActionId::available_for_context(RingShortcutContext::ImageFullscreen)
                    .contains(&action)
            );
            assert!(
                !RingActionId::available_for_context(RingShortcutContext::VideoFullscreen)
                    .contains(&action)
            );
        }
    }

    #[test]
    fn image_zoom_mode_action_round_trips_and_is_image_only() {
        let action = RingActionId::ImageZoomMode;
        assert_eq!(action.as_str(), "image_zoom_mode");
        assert_eq!(
            RingActionId::from_str("image_zoom_mode"),
            Some(action.clone())
        );
        assert!(!action.is_valid_for_context(RingShortcutContext::Grid));
        assert!(action.is_valid_for_context(RingShortcutContext::ImageFullscreen));
        assert!(!action.is_valid_for_context(RingShortcutContext::VideoFullscreen));
        assert!(!RingActionId::available_for_context(RingShortcutContext::Grid).contains(&action));
        assert!(
            RingActionId::available_for_context(RingShortcutContext::ImageFullscreen)
                .contains(&action)
        );
        assert!(
            !RingActionId::available_for_context(RingShortcutContext::VideoFullscreen)
                .contains(&action)
        );
        assert_eq!(
            action.label_for_context(RingShortcutContext::ImageFullscreen),
            "全画面ズームモード"
        );
    }

    #[test]
    fn mouse_button_candidates_exclude_fullscreen_location_navigation() {
        let grid = RingActionId::available_for_mouse_button_context(RingShortcutContext::Grid);
        assert!(grid.contains(&RingActionId::OpenDriveC));
        assert!(grid.contains(&RingActionId::OpenLocationRating1));
        assert!(grid.contains(&RingActionId::OpenFavorite1));

        let image =
            RingActionId::available_for_mouse_button_context(RingShortcutContext::ImageFullscreen);
        assert!(image.contains(&RingActionId::GridHistoryBack));
        assert!(image.contains(&RingActionId::ImageZoomMode));
        assert!(!image.contains(&RingActionId::OpenDriveC));
        assert!(!image.contains(&RingActionId::OpenLocationRating1));
        assert!(!image.contains(&RingActionId::OpenFavorite1));

        let video =
            RingActionId::available_for_mouse_button_context(RingShortcutContext::VideoFullscreen);
        assert!(video.contains(&RingActionId::GridHistoryForward));
        assert!(video.contains(&RingActionId::VideoMute));
        for seek in [
            RingActionId::VideoSeekBackSmall,
            RingActionId::VideoSeekForwardSmall,
            RingActionId::VideoSeekBackMedium,
            RingActionId::VideoSeekForwardMedium,
            RingActionId::VideoSeekBackLarge,
            RingActionId::VideoSeekForwardLarge,
        ] {
            assert!(video.contains(&seek));
            assert!(seek.is_valid_for_context(RingShortcutContext::VideoFullscreen));
            assert!(
                seek.is_valid_for_mouse_button_context(RingShortcutContext::VideoFullscreen),
                "serialized mouse-button value must stay valid: {}",
                seek.as_str()
            );
            assert!(
                seek.is_available_for_mouse_button_assignment(RingShortcutContext::VideoFullscreen),
                "the next-version build must offer video seek for a physical mouse button: {}",
                seek.as_str()
            );
            assert!(!seek.is_valid_for_context(RingShortcutContext::Grid));
            assert!(!seek.is_valid_for_context(RingShortcutContext::ImageFullscreen));
            assert_eq!(RingActionId::from_str(seek.as_str()), Some(seek));
        }
        assert!(!video.contains(&RingActionId::OpenDriveC));
        assert!(!video.contains(&RingActionId::OpenLocationRating1));
        assert!(!video.contains(&RingActionId::OpenFavorite1));
    }

    #[test]
    fn video_mouse_seek_values_survive_sanitize_and_serde_round_trip() {
        for (slot, seek) in [
            (MouseButtonSlot::Back, RingActionId::VideoSeekBackSmall),
            (
                MouseButtonSlot::Forward,
                RingActionId::VideoSeekForwardSmall,
            ),
            (MouseButtonSlot::Middle, RingActionId::VideoSeekBackMedium),
            (MouseButtonSlot::Back, RingActionId::VideoSeekForwardMedium),
            (MouseButtonSlot::Forward, RingActionId::VideoSeekBackLarge),
            (MouseButtonSlot::Middle, RingActionId::VideoSeekForwardLarge),
        ] {
            let mut settings = RingShortcutSettings::default();
            let profile = settings.mouse_button_profile_mut(RingShortcutContext::VideoFullscreen);
            match slot {
                MouseButtonSlot::Back => profile.back = seek.clone(),
                MouseButtonSlot::Forward => profile.forward = seek.clone(),
                MouseButtonSlot::Middle => profile.middle = seek.clone(),
            }

            settings.sanitize();
            assert_eq!(
                settings
                    .mouse_button_profile(RingShortcutContext::VideoFullscreen)
                    .action(slot),
                seek,
                "sanitize must preserve the configured value"
            );

            let json = serde_json::to_string(&settings).unwrap();
            let mut loaded: RingShortcutSettings = serde_json::from_str(&json).unwrap();
            loaded.sanitize();
            assert_eq!(
                loaded
                    .mouse_button_profile(RingShortcutContext::VideoFullscreen)
                    .action(slot),
                seek,
                "save/reopen must preserve the configured value"
            );
        }
    }

    #[test]
    fn normal_video_wheel_defaults_round_trip_and_reject_unknown_values() {
        let defaults = RingShortcutSettings::default();
        assert_eq!(
            defaults.video_normal_wheel_action,
            VideoNormalWheelActionId::NavigateItems
        );
        assert_eq!(
            serde_json::to_string(&VideoNormalWheelActionId::AdjustVolume).unwrap(),
            r#""adjust_volume""#
        );
        assert_eq!(
            serde_json::from_str::<VideoNormalWheelActionId>(r#""adjust_volume""#).unwrap(),
            VideoNormalWheelActionId::AdjustVolume
        );

        assert!(
            serde_json::from_str::<VideoNormalWheelActionId>(r#""future-wheel""#).is_err(),
            "future values must reach SettingsDb's incompatible-value protection"
        );

        let settings = RingShortcutSettings::default();
        assert_eq!(
            settings.mouse_buttons_video,
            MouseButtonProfile::new(
                RingActionId::GridHistoryBack,
                RingActionId::GridHistoryForward,
            )
        );
    }

    #[test]
    fn normal_video_wheel_seek_resolver_covers_actions_modifiers_and_invalid_deltas() {
        use VideoNormalWheelResolvedAction::{NavigateDelta, SeekSeconds, VolumeStep};
        for &action in VideoNormalWheelActionId::available() {
            let settings = RingShortcutSettings {
                video_normal_wheel_action: action,
                video_normal_wheel_seek_secs: 7,
                video_normal_wheel_alt_seek_secs: 41,
                ..Default::default()
            };
            for modifier in [VideoWheelModifier::None, VideoWheelModifier::Alt] {
                for delta in [0.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                    assert_eq!(settings.resolve_video_normal_wheel(delta, modifier), None);
                }
                for direction in [-1, 1] {
                    let expected = match (action, modifier) {
                        (VideoNormalWheelActionId::Seek, _) => SeekSeconds(
                            -f64::from(direction)
                                * f64::from(settings.video_normal_wheel_seek_seconds(modifier)),
                        ),
                        (VideoNormalWheelActionId::AdjustVolume, VideoWheelModifier::None) => {
                            VolumeStep(direction)
                        }
                        _ => NavigateDelta(-direction),
                    };
                    assert_eq!(
                        settings.resolve_video_normal_wheel(direction as f32 * 0.25, modifier),
                        Some(expected),
                        "{action:?}/{modifier:?}/{direction}"
                    );
                }
            }
        }
    }

    #[test]
    fn normal_video_wheel_seek_settings_round_trip_default_old_json_and_clamp_only_on_read() {
        let mut settings = RingShortcutSettings::default();
        let mut old = serde_json::to_value(&settings).unwrap();
        old.as_object_mut()
            .unwrap()
            .remove("video_normal_wheel_seek_secs");
        old.as_object_mut()
            .unwrap()
            .remove("video_normal_wheel_alt_seek_secs");
        let restored: RingShortcutSettings = serde_json::from_value(old).unwrap();
        assert_eq!(
            restored.video_normal_wheel_seek_secs,
            VIDEO_NORMAL_WHEEL_SEEK_DEFAULT_SECS
        );
        assert_eq!(
            restored.video_normal_wheel_alt_seek_secs,
            VIDEO_NORMAL_WHEEL_ALT_SEEK_DEFAULT_SECS
        );
        settings.set_video_normal_wheel_settings(VideoNormalWheelSettings {
            action: VideoNormalWheelActionId::Seek,
            seek_secs: 0,
            alt_seek_secs: u32::MAX,
        });
        let raw = settings.video_normal_wheel_settings();
        assert_eq!(
            settings.video_normal_wheel_seek_seconds(VideoWheelModifier::None),
            crate::settings::VIDEO_SEEK_SECONDS_MIN
        );
        assert_eq!(
            settings.video_normal_wheel_seek_seconds(VideoWheelModifier::Alt),
            crate::settings::VIDEO_SEEK_SECONDS_MAX
        );
        settings.sanitize();
        assert_eq!(settings.video_normal_wheel_settings(), raw);
        let encoded = serde_json::to_string(&settings).unwrap();
        let restored: RingShortcutSettings = serde_json::from_str(&encoded).unwrap();
        assert_eq!(restored.video_normal_wheel_settings(), raw);
        assert_eq!(
            serde_json::to_string(&VideoNormalWheelActionId::Seek).unwrap(),
            r#""seek""#
        );
    }

    #[test]
    fn normal_video_wheel_resolves_shared_navigation_and_volume_directions() {
        use VideoNormalWheelResolvedAction::{NavigateDelta, VolumeStep};

        assert_eq!(
            RingShortcutSettings {
                video_normal_wheel_action: VideoNormalWheelActionId::NavigateItems,
                ..Default::default()
            }
            .resolve_video_normal_wheel(120.0, VideoWheelModifier::None),
            Some(NavigateDelta(-1))
        );
        assert_eq!(
            RingShortcutSettings {
                video_normal_wheel_action: VideoNormalWheelActionId::NavigateItems,
                ..Default::default()
            }
            .resolve_video_normal_wheel(-120.0, VideoWheelModifier::None),
            Some(NavigateDelta(1))
        );
        assert_eq!(
            RingShortcutSettings {
                video_normal_wheel_action: VideoNormalWheelActionId::AdjustVolume,
                ..Default::default()
            }
            .resolve_video_normal_wheel(0.25, VideoWheelModifier::None),
            Some(VolumeStep(1))
        );
        assert_eq!(
            RingShortcutSettings {
                video_normal_wheel_action: VideoNormalWheelActionId::AdjustVolume,
                ..Default::default()
            }
            .resolve_video_normal_wheel(-0.25, VideoWheelModifier::None),
            Some(VolumeStep(-1))
        );
        assert_eq!(
            RingShortcutSettings {
                video_normal_wheel_action: VideoNormalWheelActionId::NavigateItems,
                ..Default::default()
            }
            .resolve_video_normal_wheel(0.0, VideoWheelModifier::None),
            None
        );
        assert_eq!(
            RingShortcutSettings {
                video_normal_wheel_action: VideoNormalWheelActionId::AdjustVolume,
                ..Default::default()
            }
            .resolve_video_normal_wheel(f32::NAN, VideoWheelModifier::None),
            None
        );
        assert_eq!(
            RingShortcutSettings {
                video_normal_wheel_action: VideoNormalWheelActionId::NavigateItems,
                ..Default::default()
            }
            .resolve_video_normal_wheel(f32::INFINITY, VideoWheelModifier::None),
            None
        );
        assert_eq!(
            RingShortcutSettings {
                video_normal_wheel_action: VideoNormalWheelActionId::AdjustVolume,
                ..Default::default()
            }
            .resolve_video_normal_wheel(f32::NEG_INFINITY, VideoWheelModifier::None),
            None
        );
    }

    #[test]
    fn image_spread_shift_actions_round_trip_and_are_image_only() {
        let samples = [
            (
                RingActionId::ImageSpreadShiftLeft,
                "image_spread_shift_left",
                "見開き 1Pずらし 左",
            ),
            (
                RingActionId::ImageSpreadShiftRight,
                "image_spread_shift_right",
                "見開き 1Pずらし 右",
            ),
            (
                RingActionId::ImageSpreadShiftPrev,
                "image_spread_shift_prev",
                "見開き 1Pずらし 前",
            ),
            (
                RingActionId::ImageSpreadShiftNext,
                "image_spread_shift_next",
                "見開き 1Pずらし 次",
            ),
        ];

        for (action, id, label) in samples {
            assert_eq!(action.as_str(), id);
            assert_eq!(RingActionId::from_str(id), Some(action.clone()));
            assert_eq!(
                action.label_for_context(RingShortcutContext::ImageFullscreen),
                label
            );
            assert!(!action.is_valid_for_context(RingShortcutContext::Grid));
            assert!(action.is_valid_for_context(RingShortcutContext::ImageFullscreen));
            assert!(!action.is_valid_for_context(RingShortcutContext::VideoFullscreen));
            assert!(
                RingActionId::available_for_context(RingShortcutContext::ImageFullscreen)
                    .contains(&action)
            );
            assert!(
                !RingActionId::available_for_context(RingShortcutContext::Grid).contains(&action)
            );
            assert!(
                !RingActionId::available_for_context(RingShortcutContext::VideoFullscreen)
                    .contains(&action)
            );
        }
    }

    #[test]
    fn sanitize_migrates_legacy_mouse_button_pair_to_profiles() {
        let mut settings = RingShortcutSettings::default();
        settings.mouse_back_forward_action = MouseBackForwardActionId::TreeFolderPrevNext;
        settings.mouse_nav_prompt_done = false;

        settings.sanitize();

        assert_eq!(
            settings.mouse_back_forward_action,
            MouseBackForwardActionId::None
        );
        assert!(settings.mouse_nav_prompt_done);
        for &context in RingShortcutContext::all() {
            let profile = settings.mouse_button_profile(context);
            assert_eq!(profile.back, RingActionId::TreeFolderPrev);
            assert_eq!(profile.forward, RingActionId::TreeFolderNext);
            assert_eq!(profile.middle, RingActionId::None);
        }
    }

    #[test]
    fn unknown_action_id_deserializes_for_later_sanitize() {
        let action: RingActionId = serde_json::from_str(r#""future_action""#).unwrap();
        assert_eq!(action, RingActionId::Unknown("future_action".to_string()));
        let wheel: WheelPairActionId = serde_json::from_str(r#""future_wheel""#).unwrap();
        assert_eq!(
            wheel,
            WheelPairActionId::Unknown("future_wheel".to_string())
        );
        let mouse_nav: MouseBackForwardActionId =
            serde_json::from_str(r#""future_mouse_nav""#).unwrap();
        assert_eq!(
            mouse_nav,
            MouseBackForwardActionId::Unknown("future_mouse_nav".to_string())
        );
    }
}

#[cfg(test)]
mod next_input_tests {
    use super::*;

    #[test]
    fn next_input_candidates_and_saved_assignments_keep_context_and_defaults() {
        let defaults = RingShortcutSettings::default();
        let mut settings = defaults.clone();
        for (id, valid_context) in [
            ("grid_organize_files", RingShortcutContext::Grid),
            ("image_fit_mode_cycle", RingShortcutContext::ImageFullscreen),
        ] {
            let action: RingActionId = serde_json::from_value(serde_json::json!(id)).unwrap();
            for &context in RingShortcutContext::all() {
                let valid = context == valid_context;
                assert_eq!(
                    action.is_valid_for_context(context),
                    valid,
                    "{id}: {context:?}"
                );
                assert_eq!(action.is_valid_for_mouse_button_context(context), valid);
                assert_eq!(
                    RingActionId::available_for_context(context).contains(&action),
                    valid
                );
                assert_eq!(
                    RingActionId::available_for_mouse_button_context(context).contains(&action),
                    valid
                );
                assert!(!defaults.profile(context).slots.contains(&action));
                for slot in [
                    MouseButtonSlot::Back,
                    MouseButtonSlot::Forward,
                    MouseButtonSlot::Middle,
                ] {
                    assert_ne!(defaults.mouse_button_profile(context).action(slot), action);
                }
            }
            assert_eq!(
                action.is_valid_for_right_drag_context(RightDragContext::EditMode),
                false
            );
            assert!(
                !RingActionId::available_for_right_drag_context(RightDragContext::EditMode)
                    .contains(&action)
            );
            settings.mouse_button_profile_mut(valid_context).back = action.clone();
            settings.mouse_button_profile_mut(valid_context).forward = action.clone();
            settings.profile_mut(valid_context).slots[0] = action.clone();
            settings.mouse_button_profile_mut(valid_context).middle = action.clone();
            let drag = if valid_context == RingShortcutContext::Grid {
                RightDragContext::Grid
            } else {
                RightDragContext::ImageFullscreen
            };
            assert!(RingActionId::available_for_right_drag_context(drag).contains(&action));
            settings
                .mouse_gesture_profile_mut(drag)
                .bindings
                .push(MouseGestureBinding::new(
                    vec![MouseGestureDirection::Up, MouseGestureDirection::Right],
                    action,
                ));
        }
        let mut loaded: RingShortcutSettings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        loaded.sanitize();
        assert_eq!(
            loaded, settings,
            "sanitize must preserve new and existing assignments"
        );
    }
}

#[cfg(test)]
mod saved_group_action_tests {
    use super::*;
    use crate::keymap::KeyAction;

    fn saved_group_cases() -> Vec<(RingActionId, String, KeyAction)> {
        let mut cases = Vec::new();
        for (group, key_group) in [("collection", "Collection"), ("book", "Book")] {
            for slot in 1..=20 {
                let id = format!("open_{group}_{slot}");
                let key_name = format!("GridOpen{key_group}{slot}");
                cases.push((
                    RingActionId::from_str(&id).unwrap(),
                    id,
                    KeyAction::from_ini_name(&key_name).unwrap(),
                ));
            }
            for (direction, key_direction) in [("prev", "Prev"), ("next", "Next")] {
                let id = format!("{group}_{direction}");
                let key_name = format!("Grid{key_group}{key_direction}");
                cases.push((
                    RingActionId::from_str(&id).unwrap(),
                    id,
                    KeyAction::from_ini_name(&key_name).unwrap(),
                ));
            }
        }
        assert_eq!(cases.len(), 44);
        cases
    }

    #[test]
    fn saved_group_actions_round_trip_and_match_existing_key_actions() {
        let cases = saved_group_cases();
        let mut ids = std::collections::BTreeSet::new();
        for (action, id, key_action) in &cases {
            assert!(ids.insert(id));
            assert_eq!(action.as_str(), id);
            assert_eq!(RingActionId::from_str(id), Some(action.clone()));
            assert_eq!(
                RingActionId::from_str(&format!("  {}  ", id.to_ascii_uppercase())),
                Some(action.clone())
            );
            assert_eq!(action.saved_group_key_action(), Some(*key_action));
            assert_eq!(
                RingActionId::for_saved_group_key_action(*key_action),
                Some(action.clone())
            );
            for &context in RingShortcutContext::all() {
                assert_eq!(action.label_for_context(context), key_action.description());
            }
            let encoded = serde_json::to_string(action).unwrap();
            assert_eq!(encoded, format!("\"{id}\""));
            assert_eq!(
                serde_json::from_str::<RingActionId>(&encoded).unwrap(),
                *action
            );
        }
        for &key_action in KeyAction::all() {
            let expected = cases
                .iter()
                .find(|entry| entry.2 == key_action)
                .map(|entry| entry.0.clone());
            assert_eq!(
                RingActionId::for_saved_group_key_action(key_action),
                expected,
                "{key_action:?}"
            );
        }
        for action in [
            RingActionId::None,
            RingActionId::OpenFavorite1,
            RingActionId::AddToBook,
        ] {
            assert_eq!(action.saved_group_key_action(), None);
        }
        for id in [
            "open_collection_0",
            "open_collection_21",
            "open_book_0",
            "open_book_21",
        ] {
            assert_eq!(RingActionId::from_str(id), None);
        }
    }

    #[test]
    fn saved_group_candidates_follow_favorites_and_share_location_context_rules() {
        let cases = saved_group_cases();
        let expected: Vec<_> = cases.iter().map(|entry| entry.0.clone()).collect();
        for &context in RingShortcutContext::all() {
            let candidates = RingActionId::available_for_context(context);
            let start = candidates
                .iter()
                .position(|action| *action == RingActionId::OpenFavorite20)
                .unwrap()
                + 1;
            assert_eq!(
                &candidates[start..start + expected.len()],
                expected.as_slice()
            );
            assert_eq!(candidates[start + expected.len()], RingActionId::OpenDriveC);
            for action in &expected {
                assert!(action.is_valid_for_context(context));
                let mouse_valid = context == RingShortcutContext::Grid;
                assert_eq!(
                    action.is_valid_for_mouse_button_context(context),
                    mouse_valid
                );
                assert_eq!(
                    RingActionId::available_for_mouse_button_context(context).contains(action),
                    mouse_valid
                );
                assert_eq!(action.page_overview_key_action(), None);
                assert!(!action.is_executable_in_page_overview(KeyAction::all()));
                assert_eq!(
                    candidates
                        .iter()
                        .filter(|candidate| *candidate == action)
                        .count(),
                    1
                );
            }
        }
        for &context in RightDragContext::all() {
            let candidates = RingActionId::available_for_right_drag_context(context);
            for action in &expected {
                assert!(action.is_valid_for_right_drag_context(context));
                assert!(candidates.contains(action));
            }
        }
    }

    #[test]
    fn saved_group_assignments_survive_settings_serde_and_sanitize_without_new_defaults() {
        let defaults = RingShortcutSettings::default();
        for (action, id, _) in saved_group_cases() {
            let mut settings = defaults.clone();
            for &context in RingShortcutContext::all() {
                assert!(!defaults.profile(context).slots.contains(&action));
                for slot in [
                    MouseButtonSlot::Back,
                    MouseButtonSlot::Forward,
                    MouseButtonSlot::Middle,
                ] {
                    assert_ne!(defaults.mouse_button_profile(context).action(slot), action);
                }
                settings.profile_mut(context).slots[0] = action.clone();
            }
            for &context in RightDragContext::all() {
                assert!(
                    !defaults
                        .mouse_gesture_profile(context)
                        .bindings
                        .iter()
                        .any(|binding| binding.action == action)
                );
                settings.mouse_gesture_profile_mut(context).bindings =
                    vec![MouseGestureBinding::new(
                        vec![MouseGestureDirection::Up],
                        action.clone(),
                    )];
            }
            let mouse = settings.mouse_button_profile_mut(RingShortcutContext::Grid);
            mouse.back = action.clone();
            mouse.forward = action.clone();
            mouse.middle = action;
            let mut loaded: RingShortcutSettings =
                serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
            loaded.sanitize();
            assert_eq!(
                loaded, settings,
                "{id}: every supported assignment must survive sanitize"
            );
        }
    }
}

#[cfg(test)]
mod script_slot_action_tests {
    use super::*;
    use crate::keymap::KeyAction;

    #[test]
    fn script_slot_actions_round_trip_and_match_global_key_actions() {
        assert_eq!(RingActionId::SCRIPT_SLOTS.len(), 20);
        for (index, (action, id, key_action)) in RingActionId::SCRIPT_SLOTS.iter().enumerate() {
            assert_eq!(*id, format!("script_slot_{}", index + 1));
            assert_eq!(key_action.ini_name(), format!("ScriptSlot{}", index + 1));
            assert_eq!(action.as_str(), *id);
            assert_eq!(RingActionId::from_str(id), Some(action.clone()));
            assert_eq!(
                serde_json::from_str::<RingActionId>(&serde_json::to_string(action).unwrap())
                    .unwrap(),
                *action
            );
            assert_eq!(action.script_slot_key_action(), Some(*key_action));
            assert_eq!(
                RingActionId::for_script_slot_key_action(*key_action),
                Some(action.clone())
            );
            for &context in RingShortcutContext::all() {
                assert_eq!(action.label_for_context(context), key_action.description());
            }
        }
        for &key_action in KeyAction::all() {
            let expected = RingActionId::SCRIPT_SLOTS
                .iter()
                .find(|entry| entry.2 == key_action)
                .map(|entry| entry.0.clone());
            assert_eq!(
                RingActionId::for_script_slot_key_action(key_action),
                expected
            );
        }
        for action in [
            RingActionId::None,
            RingActionId::OpenBook1,
            RingActionId::OpenFavorite1,
        ] {
            assert_eq!(action.script_slot_key_action(), None);
        }
        for id in ["script_slot_0", "script_slot_21"] {
            assert_eq!(RingActionId::from_str(id), None);
        }
    }

    #[test]
    fn script_slot_candidates_cover_all_assignment_contexts_but_not_page_overview() {
        for (action, _, _) in RingActionId::SCRIPT_SLOTS {
            for &context in RingShortcutContext::all() {
                assert!(action.is_valid_for_context(context));
                assert_eq!(
                    RingActionId::available_for_context(context)
                        .iter()
                        .filter(|candidate| *candidate == action)
                        .count(),
                    1
                );
                assert!(action.is_valid_for_mouse_button_context(context));
                assert!(RingActionId::available_for_mouse_button_context(context).contains(action));
            }
            for &context in RightDragContext::all() {
                assert!(action.is_valid_for_right_drag_context(context));
                assert!(RingActionId::available_for_right_drag_context(context).contains(action));
            }
            assert_eq!(action.page_overview_key_action(), None);
            assert!(!action.is_executable_in_page_overview(KeyAction::all()));
        }
    }

    #[test]
    fn script_slot_assignments_survive_settings_serde_and_sanitize_without_new_defaults() {
        let defaults = RingShortcutSettings::default();
        for (action, id, _) in RingActionId::SCRIPT_SLOTS {
            let mut settings = defaults.clone();
            for &context in RingShortcutContext::all() {
                assert!(!defaults.profile(context).slots.contains(action));
                settings.profile_mut(context).slots[0] = action.clone();
                for slot in [
                    MouseButtonSlot::Back,
                    MouseButtonSlot::Forward,
                    MouseButtonSlot::Middle,
                ] {
                    assert_ne!(defaults.mouse_button_profile(context).action(slot), *action);
                }
                let mouse = settings.mouse_button_profile_mut(context);
                mouse.back = action.clone();
                mouse.forward = action.clone();
                mouse.middle = action.clone();
            }
            for &context in RightDragContext::all() {
                assert!(
                    !defaults
                        .mouse_gesture_profile(context)
                        .bindings
                        .iter()
                        .any(|binding| binding.action == *action)
                );
                settings.mouse_gesture_profile_mut(context).bindings =
                    vec![MouseGestureBinding::new(
                        vec![MouseGestureDirection::Up],
                        action.clone(),
                    )];
            }
            let mut loaded: RingShortcutSettings =
                serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
            loaded.sanitize();
            assert_eq!(loaded, settings, "{id}");
        }
    }
}

#[cfg(test)]
pub(crate) mod redesign_1319_tests;
