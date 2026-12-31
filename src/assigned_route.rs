//! Pure assignment admission, persistence and inheritance. No App or runtime state.
use crate::keymap::{KeyAction, KeyTrigger, OperationScreenId as Screen};
use crate::ring_shortcut::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
/// Screens whose new assignments are offered, stored and run. Every screen ships together.
pub const NEW_ASSIGNMENT_SCREENS: &[Screen] = &[
    Screen::Grid,
    Screen::Image,
    Screen::Video,
    Screen::PageOverview,
    Screen::Erase,
    Screen::Conceal,
    Screen::Crop,
    Screen::SnsSplit,
    Screen::Text,
    Screen::LocalAdjust,
];
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssignmentInput {
    MouseButton,
    Gesture,
    Ring,
}
impl AssignmentInput {
    pub fn all() -> [Self; 3] {
        [Self::MouseButton, Self::Gesture, Self::Ring]
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteKind {
    Legacy,
    LegacyLocation,
    Grid,
    Image,
    Video,
    PageOverview,
    Erase,
    Conceal,
    Crop,
    SnsSplit,
    Text,
    LocalAdjust,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Connection {
    Connected,
    Unconnected,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Condition {
    Always,
    Animation,
    VideoOnly,
    VideoFile,
    MusicOnly,
}
impl Condition {
    /// Whether this condition works for ordinary still images or video content.
    pub fn works_for_usual_content(self) -> bool {
        match self {
            Self::Always => true,
            Self::Animation => false,
            Self::VideoOnly => true,
            Self::VideoFile => true,
            Self::MusicOnly => false,
        }
    }

    /// Compact UI wording, without nested parentheses.
    pub fn inline_message(self) -> &'static str {
        match self {
            Self::Always => "",
            Self::Animation => "アニメーション画像のとき",
            Self::MusicOnly => "音楽のとき。動画では使えません",
            Self::VideoOnly => "動画のとき。音楽では使えません",
            Self::VideoFile => "動画ファイルのとき",
        }
    }
    pub fn message(self) -> &'static str {
        match self {
            Self::Always => "",
            Self::Animation => "アニメーション画像のとき",
            Self::MusicOnly => "音楽のとき (動画では使えません)",
            Self::VideoOnly => "動画のとき (音楽では使えません)",
            Self::VideoFile => "動画ファイルのとき",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unavailable {
    Hold,
    WrongScreen(Screen),
    EditingSafety,
    Editing,
    PageOverview,
    KeyOnly,
    Unconnected,
    Unknown,
    EditRing,
    EditCommon,
    NotForEditing,
}
impl Unavailable {
    pub fn message(self) -> String {
        match self {
            Self::Hold => "押している間だけ働く操作です。キーだけで使えます".into(),
            Self::WrongScreen(s) => format!("『{}』では使えない操作です", s.label()),
            Self::EditingSafety => "編集中の誤操作を防ぐため、編集画面では選べません".into(),
            Self::Editing => "編集中は働きません".into(),
            Self::PageOverview => "ページ一覧では働きません".into(),
            Self::KeyOnly => "キーだけで使えます".into(),
            Self::Unconnected => "キーだけで使えます".into(),
            Self::Unknown => "不明な操作です".into(),
            Self::EditCommon => "編集画面で共通の欄では選べません。画面ごとの欄で選べます".into(),
            Self::NotForEditing => "編集画面では使えない操作です".into(),
            Self::EditRing => "編集画面ではリングを使えません".into(),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Route {
    pub kind: RouteKind,
    pub connection: Connection,
    pub condition: Condition,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssignedRoute {
    pub retain: bool,
    pub selectable: Result<(), Unavailable>,
    pub execution: Result<Route, Unavailable>,
}
pub fn legacy_context(s: Screen) -> RingShortcutContext {
    match s {
        Screen::Grid => RingShortcutContext::Grid,
        Screen::Video => RingShortcutContext::VideoFullscreen,
        _ => RingShortcutContext::ImageFullscreen,
    }
}
pub fn screen_for_context(c: RingShortcutContext) -> Screen {
    match c {
        RingShortcutContext::Grid => Screen::Grid,
        RingShortcutContext::ImageFullscreen => Screen::Image,
        RingShortcutContext::VideoFullscreen => Screen::Video,
    }
}
/// Key execution follows the route table independently of candidate visibility.
/// Opened location routes use that same table; other legacy IDs keep shipped checks.
pub(crate) fn runtime_action_allowed(
    action: &RingActionId,
    screen: Screen,
    input: AssignmentInput,
) -> bool {
    runtime_action_allowed_with_screens(action, screen, input, NEW_ASSIGNMENT_SCREENS)
}

pub(crate) fn runtime_action_allowed_with_screens(
    action: &RingActionId,
    screen: Screen,
    input: AssignmentInput,
    opened: &[Screen],
) -> bool {
    if matches!(action, RingActionId::Key(_))
        || (opened.contains(&screen) && action.is_location_navigation_action())
    {
        return assigned_route(action, screen, input, opened)
            .execution
            .is_ok_and(|route| route.connection == Connection::Connected);
    }
    let context = legacy_context(screen);
    match input {
        AssignmentInput::MouseButton => action.is_valid_for_mouse_button_context(context),
        AssignmentInput::Ring => action.is_valid_for_context(context),
        AssignmentInput::Gesture => action.is_valid_for_right_drag_context(if screen.is_edit() {
            RightDragContext::EditMode
        } else {
            match context {
                RingShortcutContext::Grid => RightDragContext::Grid,
                RingShortcutContext::ImageFullscreen => RightDragContext::ImageFullscreen,
                RingShortcutContext::VideoFullscreen => RightDragContext::VideoFullscreen,
            }
        }),
    }
}
pub(crate) fn screen_for_right_drag(context: RightDragContext) -> Screen {
    match context {
        RightDragContext::Grid => Screen::Grid,
        RightDragContext::ImageFullscreen => Screen::Image,
        RightDragContext::VideoFullscreen => Screen::Video,
        RightDragContext::EditMode => Screen::Erase,
    }
}

fn route_kind(s: Screen) -> RouteKind {
    match s {
        Screen::Grid => RouteKind::Grid,
        Screen::Image => RouteKind::Image,
        Screen::Video => RouteKind::Video,
        Screen::PageOverview => RouteKind::PageOverview,
        Screen::Erase => RouteKind::Erase,
        Screen::Conceal => RouteKind::Conceal,
        Screen::Crop => RouteKind::Crop,
        Screen::SnsSplit => RouteKind::SnsSplit,
        Screen::Text => RouteKind::Text,
        Screen::LocalAdjust => RouteKind::LocalAdjust,
    }
}
// Executable destinations, independently classified from the overlapping key scopes.
// Overview uses its finite handler set; edit help and SNS export are explicit exceptions.
/// Destinations of the key's own body, not aliases executable through legacy IDs.
pub(crate) fn action_screens(action: KeyAction) -> &'static [Screen] {
    use KeyAction::*;
    match action {
        GlobalLocalSearch
        | GlobalFavSearch
        | GlobalMetadataSearch
        | GlobalEverythingSearch
        | GlobalOpenFolder
        | GridScriptSlot1
        | GridScriptSlot2
        | GridScriptSlot3
        | GridScriptSlot4
        | GridScriptSlot5
        | GridScriptSlot6
        | GridScriptSlot7
        | GridScriptSlot8
        | GridScriptSlot9
        | GridScriptSlot10
        | GridScriptSlot11
        | GridScriptSlot12
        | GridScriptSlot13
        | GridScriptSlot14
        | GridScriptSlot15
        | GridScriptSlot16
        | GridScriptSlot17
        | GridScriptSlot18
        | GridScriptSlot19
        | GridScriptSlot20
        | GridFavoritePrev
        | GridFavoriteNext
        | GridManageFavorites
        | GridBookPrev
        | GridBookNext
        | GridOpenActiveBook
        | GridManageBooks
        | GridCollectionPrev
        | GridCollectionNext
        | GridOpenCollectionTarget
        | GridManageCollections
        | GridOpenFavorite1
        | GridOpenFavorite2
        | GridOpenFavorite3
        | GridOpenFavorite4
        | GridOpenFavorite5
        | GridOpenFavorite6
        | GridOpenFavorite7
        | GridOpenFavorite8
        | GridOpenFavorite9
        | GridOpenFavorite10
        | GridOpenFavorite11
        | GridOpenFavorite12
        | GridOpenFavorite13
        | GridOpenFavorite14
        | GridOpenFavorite15
        | GridOpenFavorite16
        | GridOpenFavorite17
        | GridOpenFavorite18
        | GridOpenFavorite19
        | GridOpenFavorite20
        | GridOpenBook1
        | GridOpenBook2
        | GridOpenBook3
        | GridOpenBook4
        | GridOpenBook5
        | GridOpenBook6
        | GridOpenBook7
        | GridOpenBook8
        | GridOpenBook9
        | GridOpenBook10
        | GridOpenBook11
        | GridOpenBook12
        | GridOpenBook13
        | GridOpenBook14
        | GridOpenBook15
        | GridOpenBook16
        | GridOpenBook17
        | GridOpenBook18
        | GridOpenBook19
        | GridOpenBook20
        | GridOpenCollection1
        | GridOpenCollection2
        | GridOpenCollection3
        | GridOpenCollection4
        | GridOpenCollection5
        | GridOpenCollection6
        | GridOpenCollection7
        | GridOpenCollection8
        | GridOpenCollection9
        | GridOpenCollection10
        | GridOpenCollection11
        | GridOpenCollection12
        | GridOpenCollection13
        | GridOpenCollection14
        | GridOpenCollection15
        | GridOpenCollection16
        | GridOpenCollection17
        | GridOpenCollection18
        | GridOpenCollection19
        | GridOpenCollection20
        | GridOpenDriveC
        | GridOpenDriveD
        | GridOpenDriveE
        | GridOpenDriveF
        | GridOpenDriveG
        | GridOpenDriveH
        | GridOpenDriveI
        | GridOpenDriveJ
        | GridOpenDriveK
        | GridOpenDriveL
        | GridOpenDriveM
        | GridOpenDriveN
        | GridOpenDriveO
        | GridOpenDriveP
        | GridOpenDriveQ
        | GridOpenDriveR
        | GridOpenDriveS
        | GridOpenDriveT
        | GridOpenDriveU
        | GridOpenDriveV
        | GridOpenDriveW
        | GridOpenDriveX
        | GridOpenDriveY
        | GridOpenDriveZ
        | GridOpenCurrentDriveRoot
        | GridSwitchDriveC
        | GridSwitchDriveD
        | GridSwitchDriveE
        | GridSwitchDriveF
        | GridSwitchDriveG
        | GridSwitchDriveH
        | GridSwitchDriveI
        | GridSwitchDriveJ
        | GridSwitchDriveK
        | GridSwitchDriveL
        | GridSwitchDriveM
        | GridSwitchDriveN
        | GridSwitchDriveO
        | GridSwitchDriveP
        | GridSwitchDriveQ
        | GridSwitchDriveR
        | GridSwitchDriveS
        | GridSwitchDriveT
        | GridSwitchDriveU
        | GridSwitchDriveV
        | GridSwitchDriveW
        | GridSwitchDriveX
        | GridSwitchDriveY
        | GridSwitchDriveZ
        | GridOpenLocationDriveList
        | GridOpenLocationReadingHistory
        | GridOpenLocationRating1
        | GridOpenLocationRating2
        | GridOpenLocationRating3
        | GridOpenLocationRating4
        | GridOpenLocationRating5
        | GridOpenLocationBooksRoot
        | GridOpenLocationDesktop
        | GridOpenLocationPictures
        | GridOpenLocationDownloads
        | GridClearRecentFolders
        | GridClearSearchInputHistory
        | GridClearReadingHistory
        | GridClearQuickFolderSlots
        | GridTogglePinnedTag1
        | GridTogglePinnedTag2
        | GridTogglePinnedTag3
        | GridTogglePinnedTag4
        | GridTogglePinnedTag5
        | GridTogglePinnedTag6
        | GridTogglePinnedTag7
        | GridTogglePinnedTag8
        | GridTogglePinnedTag9
        | GridTogglePinnedTag10
        | GridTogglePinnedTag11
        | GridTogglePinnedTag12
        | GridTogglePinnedTag13
        | GridTogglePinnedTag14
        | GridTogglePinnedTag15
        | GridTogglePinnedTag16
        | GridTogglePinnedTag17
        | GridTogglePinnedTag18
        | GridTogglePinnedTag19
        | GridTogglePinnedTag20
        | ExternalToolPicker
        | ExternalTool1
        | ExternalTool2
        | ExternalTool3
        | ExternalTool4
        | ExternalTool5
        | ExternalTool6
        | ExternalTool7
        | ExternalTool8
        | ExternalTool9
        | ExternalTool10
        | ExternalToolForContainer
        | GridSelectAll
        | GridDeselect
        | GridCutFiles
        | GridCopyFiles
        | GridCopyPath
        | GridCopyFileName
        | GridSearchNameEverything
        | GridSearchNameMetadata
        | GridSearchNameLocal
        | GridUseNamePart
        | GridHelpAskManual
        | GridCopyImage
        | GridCopyEditedImage
        | GridOpenFolderInExplorer
        | GridJumpToFolder
        | GridJumpToBookFolder
        | GridMinimizeWindow
        | GridCloseMainWindow
        | GridQuitApplication
        | GridToggleSnapshotLock
        | GridScrollTop
        | GridScrollBottom
        | GridOpenFavoritePicker
        | GridCopyEditBundle
        | GridPasteEditBundle
        | GridRefBoardPlaceImage
        | GridOrganizeFiles
        | GridToggleCheck
        | GridDelete
        | GridRename
        | GridReload
        | GridOpenSelected
        | GridOpenSelectedAsPage
        | GridOpenSelectedAsList
        | GridOpenExternalPlayer
        | GridParentFolder
        | GridPhysicalParentFolder
        | GridHistoryBack
        | GridHistoryForward
        | GridMoveFirst
        | GridMoveLast
        | GridPagePrev
        | GridPageNext
        | GridTreeFolderPrev
        | GridTreeFolderNext
        | GridSiblingFolderPrev
        | GridSiblingFolderNext
        | GridToggleMaximize
        | GridToggleFolderTreePane
        | GridToggleStackMode
        | GridEnterFolderManualOrder
        | GridConvertEpubToPdf
        | GridTagApply
        | GridTagView
        | GridRotateCw
        | GridRotateCcw
        | GridPin
        | GridComparePin
        | GridAddToActiveBook
        | GridAddToCollectionTarget
        | GridExportSelection
        | GridCombineSelection
        | GridFlipbook
        | GridCombineReopen
        | GridColumnCount1
        | GridColumnCount2
        | GridColumnCount3
        | GridColumnCount4
        | GridColumnCount5
        | GridColumnCount6
        | GridColumnCount7
        | GridColumnCount8
        | GridColumnCount9
        | GridColumnCount10
        | GridColumnCount11
        | GridColumnCount12
        | GridColumnCount13
        | GridColumnCount14
        | GridColumnCount15
        | GridColumnCount16
        | GridColumnCount17
        | GridColumnCount18
        | GridColumnCount19
        | GridColumnCount20
        | GridToggleDetailsView
        | GridOpenPreferences
        | GridOpenOperationCustomize
        | GridAdjustSlot1
        | GridAdjustSlot2
        | GridAdjustSlot3
        | GridAdjustSlot4
        | GridAdjustSlot5
        | GridAdjustSlot6
        | GridAdjustSlot7
        | GridAdjustSlot8
        | GridAdjustSlot9
        | GridAdjustSlot10
        | GridClearAdjust
        | GridApplyErase1
        | GridApplyErase2
        | GridApplyConceal1
        | GridApplyConceal2
        | GridDeleteEraseMask
        | GridDeleteConcealMask => &[Screen::Grid],
        ToggleDetachedViewerMode
        | ToggleAlwaysOnTop
        | ToggleOtherMediaPlayback
        | ViewCvdSimToggle
        | ViewCvdSimCycle
        | ViewCvdSimProtan
        | ViewCvdSimDeutan
        | ViewCvdSimTritan
        | ViewCvdSimAchromat => &[
            Screen::Grid,
            Screen::Image,
            Screen::Video,
            Screen::PageOverview,
        ],
        ClearVideoMediaMemory
        | ClearBookResumePositions
        | ScriptSlot1
        | ScriptSlot2
        | ScriptSlot3
        | ScriptSlot4
        | ScriptSlot5
        | ScriptSlot6
        | ScriptSlot7
        | ScriptSlot8
        | ScriptSlot9
        | ScriptSlot10
        | ScriptSlot11
        | ScriptSlot12
        | ScriptSlot13
        | ScriptSlot14
        | ScriptSlot15
        | ScriptSlot16
        | ScriptSlot17
        | ScriptSlot18
        | ScriptSlot19
        | ScriptSlot20
        | RatingItem1
        | RatingItem2
        | RatingItem3
        | RatingItem4
        | RatingItem5
        | RatingItemClear
        | RatingItemStepUp
        | RatingItemStepDown
        | RatingContainer1
        | RatingContainer2
        | RatingContainer3
        | RatingContainer4
        | RatingContainer5
        | RatingContainerClear
        | RatingContainerStepUp
        | RatingContainerStepDown
        | RatingBookPreferred1
        | RatingBookPreferred2
        | RatingBookPreferred3
        | RatingBookPreferred4
        | RatingBookPreferred5
        | RatingBookPreferredClear
        | RatingBookPreferredStepUp
        | RatingBookPreferredStepDown => &[Screen::Grid, Screen::Image, Screen::Video],
        UndoLastAction => &[
            Screen::Grid,
            Screen::Image,
            Screen::Video,
            Screen::LocalAdjust,
        ],
        HelpShowContextShortcuts => &[
            Screen::Grid,
            Screen::Image,
            Screen::Video,
            Screen::PageOverview,
            Screen::Erase,
            Screen::Conceal,
            Screen::Crop,
            Screen::SnsSplit,
            Screen::Text,
            Screen::LocalAdjust,
        ],
        FsImageScriptSlot1
        | FsImageScriptSlot2
        | FsImageScriptSlot3
        | FsImageScriptSlot4
        | FsImageScriptSlot5
        | FsImageScriptSlot6
        | FsImageScriptSlot7
        | FsImageScriptSlot8
        | FsImageScriptSlot9
        | FsImageScriptSlot10
        | FsImageScriptSlot11
        | FsImageScriptSlot12
        | FsImageScriptSlot13
        | FsImageScriptSlot14
        | FsImageScriptSlot15
        | FsImageScriptSlot16
        | FsImageScriptSlot17
        | FsImageScriptSlot18
        | FsImageScriptSlot19
        | FsImageScriptSlot20
        | FsClose
        | FsSiblingPrevLast
        | FsListOrderPrevLast
        | FsPagePrev
        | FsPageNext
        | FsFixedJumpPrev
        | FsFixedJumpNext
        | FsFixedJumpPrevNoRtl
        | FsFixedJumpNextNoRtl
        | FsPageJumpBackSmall
        | FsPageJumpForwardSmall
        | FsPageJumpBackMedium
        | FsPageJumpForwardMedium
        | FsPageJumpBackLarge
        | FsPageJumpForwardLarge
        | FsStackJumpPrev
        | FsStackJumpNext
        | FsContinuousScrollForward
        | FsContinuousScrollBack
        | FsSpreadShiftLeft
        | FsSpreadShiftRight
        | FsSpreadShiftPrev
        | FsSpreadShiftNext
        | FsSpreadStepPrev
        | FsSpreadStepNext
        | FsTogglePageAfterCoverAlone
        | FsToggleLastPageAlone
        | FsSlideshow
        | FsSeekStripToggle
        | FsSpaceCheck
        | FsCapture
        | FsAddToActiveBook
        | FsAddToCollectionTarget
        | FsCopyEditedImage
        | FsCopyEditBundle
        | FsZoomModeToggle
        | FsPasteEditBundle
        | FsRefBoardPlaceImage
        | FsCopyFiles
        | FsCopyPath
        | FsCopyFileName
        | FsCopyImage
        | FsCopyExif
        | FsCompareToggle
        | FsCompareCycle
        | FsCompareWipe
        | FsCompareDiff
        | FsRotateCw
        | FsRotateCcw
        | FsImageAnalysis
        | FsZoomMode
        | FsScrubZoomHold
        | FsDepthParallax
        | FsFisheyeIn
        | FsFisheyeOut
        | FsPlaneTiltReset
        | FsNavigatorToggle
        | FsPageTurnAnimationToggle
        | FsNavigatorHold
        | FsPixelGrid
        | FsLoupeLockToggle
        | FsLoupeHold
        | FsOriginalPreviewHold
        | FsEraseMode
        | FsLocalAdjustMode
        | FsConcealMode
        | FsTextMode
        | FsSnsSplitMode
        | FsBookBookmark
        | FsBgCycle
        | FsPin
        | FsSpreadSingle
        | FsViewSpread
        | FsViewLandscapeSplit
        | FsSpreadLtr
        | FsSpreadLtrCover
        | FsSpreadRtl
        | FsSpreadRtlCover
        | FsSpreadSplitLtr
        | FsSpreadSplitRtl
        | FsReadingFlowCycle
        | FsReadingDirectionToggle
        | FsFitModeCycle
        | FsZoomIn
        | FsZoomOut
        | FsPageNScrollNext
        | FsPageNScrollPrev
        | FsPageScrollUp
        | FsPageScrollDown
        | FsPageScrollLeft
        | FsPageScrollRight
        | FsPageScrollOrTurnNext
        | FsPageScrollOrTurnPrev
        | FsAiModelNext
        | FsAiModelPrev
        | FsAiModelReset
        | FsMangaScopeCycle
        | FsMangaScaleCycle
        | FsAiModelAuto
        | FsAiModelRealEsrganX4Plus
        | FsAiModelRealEsrganAnime6B
        | FsAiModelRealCugan4x
        | FsAiModelNmkdSiax4x
        | FsAiModelRealEsrGeneralV3
        | FsDenoiseCycle
        | FsPostFilterNext
        | FsPostFilterPrev
        | FsPostFilterReset
        | FsPostFilterNearest
        | FsPostFilterUpscaleSharp
        | FsPostFilterUpscaleAnime
        | FsPostFilterUpscalePixelArt
        | FsPostFilterCrtSimple
        | FsPostFilterCrtFull
        | FsPostFilterCrtArcade
        | FsPostFilterDither1bit
        | FsPostFilterGameBoy
        | FsPostFilterPc98
        | FsPostFilterGameGear
        | FsPostFilterFamicom
        | FsPostFilterMegaDrive
        | FsPostFilterMsx2Plus
        | FsPostFilterSfc
        | FsPostFilterComboFamicomCrt
        | FsPostFilterComboPc98Crt
        | FsPostFilterComboMsx2PlusCrt
        | FsPostFilterComboMegaDriveCrt
        | FsPostFilterComboSfcCrt
        | FsPostFilterSepia
        | FsPostFilterMonoNeutral
        | FsPostFilterMonoCool
        | FsPostFilterMonoWarm
        | FsPostFilterWarmTone
        | FsPostFilterCoolTone
        | FsPostFilterTealOrange
        | FsPostFilterKodakPortra
        | FsPostFilterFujiVelvia
        | FsPostFilterBleachBypass
        | FsPostFilterCrossProcess
        | FsPostFilterVintage
        | FsPostFilterFilmGrain
        | FsPostFilterVignette
        | FsPostFilterLightLeak
        | FsPostFilterSoftFocus
        | FsPostFilterHalftone
        | FsPostFilterOilPaint
        | FsPostFilterSketch
        | FsPostFilterPseudoColor4
        | FsPostFilterPseudoColorSkin
        | FsPostFilterSharpen
        | FsAdjustSlot1
        | FsAdjustSlot2
        | FsAdjustSlot3
        | FsAdjustSlot4
        | FsAdjustSlot5
        | FsAdjustSlot6
        | FsAdjustSlot7
        | FsAdjustSlot8
        | FsAdjustSlot9
        | FsAdjustSlot10
        | FsAdjustSlotDefault1
        | FsAdjustSlotDefault2
        | FsAdjustSlotDefault3
        | FsAdjustSlotDefault4
        | FsAdjustSlotDefault5
        | FsAdjustSlotDefault6
        | FsAdjustSlotDefault7
        | FsAdjustSlotDefault8
        | FsAdjustSlotDefault9
        | FsAdjustSlotDefault10
        | FsAdjustCopyGlobalDefaultToFavorite
        | FsClearAdjust
        | FsApplyErase1
        | FsApplyErase2
        | FsApplyConceal1
        | FsApplyConceal2
        | FsDeleteEraseMask
        | FsDeleteConcealMask => &[Screen::Image],
        FsVideoScriptSlot1
        | FsVideoScriptSlot2
        | FsVideoScriptSlot3
        | FsVideoScriptSlot4
        | FsVideoScriptSlot5
        | FsVideoScriptSlot6
        | FsVideoScriptSlot7
        | FsVideoScriptSlot8
        | FsVideoScriptSlot9
        | FsVideoScriptSlot10
        | FsVideoScriptSlot11
        | FsVideoScriptSlot12
        | FsVideoScriptSlot13
        | FsVideoScriptSlot14
        | FsVideoScriptSlot15
        | FsVideoScriptSlot16
        | FsVideoScriptSlot17
        | FsVideoScriptSlot18
        | FsVideoScriptSlot19
        | FsVideoScriptSlot20
        | VideoExternalPlayer
        | VideoCloseFullscreen
        | VideoSeekStart
        | VideoSeekBackSmall
        | VideoSeekForwardSmall
        | VideoSeekBackMedium
        | VideoSeekForwardMedium
        | VideoSeekBackLarge
        | VideoSeekForwardLarge
        | VideoFrameStepBack
        | VideoFrameStepForward
        | VideoFrameJumpBackSmall
        | VideoFrameJumpForwardSmall
        | VideoFrameJumpBackMedium
        | VideoFrameJumpForwardMedium
        | VideoFrameJumpBackLarge
        | VideoFrameJumpForwardLarge
        | VideoVolumeUp
        | VideoVolumeDown
        | VideoNextFile
        | VideoPrevFile
        | VideoMute
        | VideoAudioEffectsToggle
        | VideoNormalizeToggle
        | VideoPartVolumeToggle
        | VideoLoop
        | VideoAbRepeat
        | VideoAbRepeatSetStart
        | VideoAbRepeatSetEnd
        | VideoAbRepeatClear
        | VideoSpeedUp
        | VideoSpeedDown
        | VideoSpeedFineUp
        | VideoSpeedFineDown
        | VideoSpeedReset
        | VideoSpeedCycle
        | VideoRotateCw
        | VideoRotateCcw
        | VideoMarkerPrev
        | VideoMarkerNext
        | VideoPin
        | VideoPerfOverlay
        | VideoTileMode
        | VideoSeekStripCycle
        | VideoSeekStripToggle
        | VideoSeekStripNone
        | VideoSeekStripThumbnails
        | VideoTimelineRangeNarrower
        | VideoTimelineRangeWider
        | VideoSeekStripWaveform
        | VideoScaleFilterNext
        | VideoAnime4kRemeasure
        | VideoBookmark
        | VideoCapture
        | VideoAddToActiveBook
        | VideoAddToCollectionTarget
        | VideoCompareToggle
        | VideoCompareCycle
        | VideoCompareWipe
        | VideoCompareDiff
        | VideoAdjustSlot1
        | VideoAdjustSlot2
        | VideoAdjustSlot3
        | VideoAdjustSlot4
        | VideoAdjustSlot5
        | VideoAdjustSlot6
        | VideoAdjustSlot7
        | VideoAdjustSlot8
        | VideoAdjustSlot9
        | VideoAdjustSlot10
        | VideoToggleAudioMode
        | VideoNextAudioTrack => &[Screen::Video],
        FsToggleMetadata
        | FsOpenFolderInExplorer
        | FsMinimizeWindow
        | FsQuitApplication
        | FsOpenFavoritePicker
        | FsBackToList
        | FsDisplayMirrorToggle
        | FsJumpFirst
        | FsJumpLast
        | FsListOrderPrev
        | FsListOrderNext
        | FsPanorama
        | FsPanoramaProjection
        | FsResetView
        | VideoPlayPause => &[Screen::Image, Screen::Video],
        FsPageOverviewToggle => &[Screen::Image, Screen::PageOverview],
        FsPageOverviewConfirm
        | FsPageOverviewPagePrev
        | FsPageOverviewPageNext
        | FsPageOverviewFirst
        | FsPageOverviewLast
        | FsPageOverviewColumnsLess
        | FsPageOverviewColumnsMore => &[Screen::PageOverview],
        FsToggleWindowMode | FsCtrlNavPrev | FsCtrlNavNext | FsSiblingPrev | FsSiblingNext => {
            &[Screen::Image, Screen::Video, Screen::PageOverview]
        }
        FsExport => &[Screen::Image, Screen::SnsSplit],
        EraseConfirm | EraseConfirmPolygon | EraseRedo | EraseUndo | EraseDeleteShape
        | EraseToolSelect | EraseToolBrush | EraseToolBucket | EraseToolLasso
        | EraseToolPolygon | EraseToolVLine | EraseToolHLine | EraseToolLine | EraseToolRect
        | EraseToolEllipse | ErasePaintMode | EraseEraseMode | EraseSpacePan
        | EraseScrubZoomHold | ErasePreviewHold => &[Screen::Erase],
        ConcealExit
        | ConcealConfirmPolygon
        | ConcealRedo
        | ConcealUndo
        | ConcealDeleteShape
        | ConcealPixelGrid
        | ConcealTypeCycle
        | ConcealPreset1
        | ConcealPreset2
        | ConcealPreset3
        | ConcealPreset4
        | ConcealPaintMode
        | ConcealEraseMode
        | ConcealToolSelect
        | ConcealToolBrush
        | ConcealToolBucket
        | ConcealToolLasso
        | ConcealToolPolygon
        | ConcealToolLine
        | ConcealToolVLine
        | ConcealToolHLine
        | ConcealToolRect
        | ConcealToolEllipse
        | ConcealSpacePan
        | ConcealScrubZoomHold
        | ConcealPreviewHold => &[Screen::Conceal],
        CropForceCreateHold | CropSpacePan | CropScrubZoomHold | CropExecute => &[Screen::Crop],
        SnsSplitExecute => &[Screen::SnsSplit],
        TextConfirm | TextRedo | TextUndo | TextSpacePan | TextScrubZoomHold => &[Screen::Text],
        LaShowSource | LaShowMask | LaPaintAdd | LaPaintErase | LaToolBrush | LaToolBucket
        | LaToolEdgeBrush | LaToolGapFill | LaToolLasso | LaToolPolygon | LaToolSelect
        | LaToolLine | LaToolVLine | LaToolHLine | LaToolRect | LaToolEllipse
        | LaConfirmPolygon | LaDeleteShape | LaSpacePan | LaScrubZoomHold => &[Screen::LocalAdjust],
    }
}
/// Admission for a screen's own assignment fields (including the three original screens).
pub fn assigned_route(
    action: &RingActionId,
    screen: Screen,
    input: AssignmentInput,
    opened: &[Screen],
) -> AssignedRoute {
    route_for(action, screen, input, opened, AssignmentScope::OwnScreen)
}
/// Existing fields and values inherited by an additional screen keep their old contract.
pub fn inherited_route(
    action: &RingActionId,
    screen: Screen,
    input: AssignmentInput,
    opened: &[Screen],
) -> AssignedRoute {
    route_for(
        action,
        screen,
        input,
        opened,
        AssignmentScope::ExistingOrInherited,
    )
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssignmentScope {
    OwnScreen,
    ExistingOrInherited,
}
pub fn connection(screen: Screen, input: AssignmentInput, kind: RouteKind) -> Connection {
    match kind {
        RouteKind::Legacy => Connection::Connected,
        RouteKind::LegacyLocation
            if matches!(screen, Screen::Image | Screen::Video) || screen.is_edit() =>
        {
            Connection::Connected
        }
        RouteKind::LegacyLocation => {
            if screen.is_edit()
                || screen == Screen::PageOverview
                || (screen != Screen::Grid && input == AssignmentInput::MouseButton)
            {
                Connection::Unconnected
            } else {
                Connection::Connected
            }
        }
        RouteKind::Grid | RouteKind::PageOverview => Connection::Connected,
        RouteKind::Image if screen == Screen::Image => Connection::Connected,
        RouteKind::Video if screen == Screen::Video => Connection::Connected,
        RouteKind::Erase
        | RouteKind::Conceal
        | RouteKind::Crop
        | RouteKind::SnsSplit
        | RouteKind::Text
        | RouteKind::LocalAdjust => Connection::Connected,
        RouteKind::Image | RouteKind::Video => Connection::Unconnected,
    }
}
fn route_for(
    action: &RingActionId,
    screen: Screen,
    input: AssignmentInput,
    opened: &[Screen],
    scope: AssignmentScope,
) -> AssignedRoute {
    let deny = |reason| AssignedRoute {
        retain: false,
        selectable: Err(reason),
        execution: Err(reason),
    };
    if matches!(action, RingActionId::Unknown(_)) {
        return deny(Unavailable::Unknown);
    }
    if screen.is_edit() && input == AssignmentInput::Ring {
        return deny(Unavailable::EditRing);
    }
    if let RingActionId::Key(key) = action {
        if scope == AssignmentScope::ExistingOrInherited {
            if screen.is_edit() {
                return deny(Unavailable::Editing);
            }
            if screen == Screen::PageOverview {
                return deny(Unavailable::PageOverview);
            }
        }
        if !matches!(key.trigger(), KeyTrigger::Press) {
            return deny(Unavailable::Hold);
        }
        if !key.is_user_facing() {
            return deny(Unavailable::Unknown);
        }
        if !action_screens(*key).contains(&screen) {
            return deny(Unavailable::WrongScreen(screen));
        }
        if screen.is_edit() && input == AssignmentInput::Ring {
            return deny(Unavailable::EditRing);
        }
        let route = Route {
            kind: route_kind(screen),
            connection: connection(screen, input, route_kind(screen)),
            condition: key_condition(*key, screen),
        };
        let selectable = if !opened.contains(&screen) {
            Err(Unavailable::KeyOnly)
        } else if route.connection == Connection::Unconnected {
            Err(Unavailable::Unconnected)
        } else {
            Ok(())
        };
        return AssignedRoute {
            retain: opened.contains(&screen),
            selectable,
            execution: Ok(route),
        };
    }
    let ctx = legacy_context(screen);
    let valid = match input {
        AssignmentInput::MouseButton => {
            action.is_valid_for_mouse_button_context(ctx)
                || (opened.contains(&screen)
                    && !screen.is_edit()
                    && action.is_valid_for_context(ctx))
        }
        AssignmentInput::Gesture if screen.is_edit() => {
            action.is_valid_for_right_drag_context(RightDragContext::EditMode)
        }
        AssignmentInput::Gesture | AssignmentInput::Ring => action.is_valid_for_context(ctx),
    };
    let selectable = if screen.is_edit()
        && matches!(
            action,
            RingActionId::QuitApplication
                | RingActionId::CloseMainWindow
                | RingActionId::ImageFitModeCycle
        ) {
        Err(Unavailable::EditingSafety)
    } else if screen.is_edit() && input == AssignmentInput::Ring {
        Err(Unavailable::EditRing)
    } else if valid {
        Ok(())
    } else {
        Err(Unavailable::WrongScreen(screen))
    };
    let mut execution = if screen == Screen::PageOverview
        && action != &RingActionId::None
        && action.page_overview_key_action().is_none()
    {
        Err(Unavailable::PageOverview)
    } else if screen.is_edit()
        && (action.script_slot_key_action().is_some()
            || matches!(
                action,
                RingActionId::ImagePageOverview
                    | RingActionId::ImageSlideshow
                    | RingActionId::ImageZoomMode
                    | RingActionId::CopyEditedImage
            )
            || matches!(
                action,
                RingActionId::QuitApplication
                    | RingActionId::CloseMainWindow
                    | RingActionId::ImageFitModeCycle
            ))
    {
        Err(Unavailable::Editing)
    } else if valid {
        let kind = if action.is_location_navigation_action() {
            RouteKind::LegacyLocation
        } else {
            RouteKind::Legacy
        };
        Ok(Route {
            kind,
            connection: connection(screen, input, kind),
            condition: if screen == Screen::Video && action == &RingActionId::VideoExternalPlayer {
                Condition::VideoFile
            } else if screen == Screen::Video
                && matches!(
                    action,
                    RingActionId::VideoCapture
                        | RingActionId::PinRepresentativeThumb
                        | RingActionId::VideoTileMode
                        | RingActionId::AddToBook
                )
            {
                Condition::VideoOnly
            } else {
                Condition::Always
            },
        })
    } else {
        Err(Unavailable::WrongScreen(screen))
    };
    let own_extra = scope == AssignmentScope::OwnScreen && screen.is_added();
    if own_extra {
        if let Err(reason) = execution {
            return deny(if selectable == Err(Unavailable::EditingSafety) {
                Unavailable::EditingSafety
            } else {
                reason
            });
        }
    } else if scope == AssignmentScope::ExistingOrInherited {
        if let Ok(route) = &mut execution {
            route.connection = connection(
                screen_for_context(legacy_context(screen)),
                input,
                route.kind,
            );
        }
    }
    let selectable = if selectable.is_ok()
        && (own_extra
            || (screen != Screen::Grid
                && input == AssignmentInput::MouseButton
                && action.is_location_navigation_action()))
    {
        if execution
            .as_ref()
            .is_ok_and(|r| r.connection == Connection::Unconnected)
        {
            Err(Unavailable::Unconnected)
        } else {
            selectable
        }
    } else {
        selectable
    };
    AssignedRoute {
        retain: valid,
        selectable,
        execution,
    }
}
fn key_condition(key: KeyAction, screen: Screen) -> Condition {
    if screen == Screen::Video && key == KeyAction::UndoLastAction {
        Condition::MusicOnly
    } else if screen == Screen::Video
        && matches!(
            key,
            KeyAction::VideoExternalPlayer | KeyAction::VideoToggleAudioMode
        )
    {
        Condition::VideoFile
    } else if screen == Screen::Image && matches!(key, KeyAction::VideoPlayPause) {
        Condition::Animation
    } else if screen == Screen::Video
        && matches!(
            key,
            KeyAction::VideoCapture
                | KeyAction::VideoPin
                | KeyAction::VideoFrameStepBack
                | KeyAction::VideoFrameStepForward
                | KeyAction::VideoFrameJumpBackSmall
                | KeyAction::VideoFrameJumpForwardSmall
                | KeyAction::VideoFrameJumpBackMedium
                | KeyAction::VideoFrameJumpForwardMedium
                | KeyAction::VideoFrameJumpBackLarge
                | KeyAction::VideoFrameJumpForwardLarge
                | KeyAction::VideoTileMode
                | KeyAction::VideoRotateCw
                | KeyAction::VideoRotateCcw
                | KeyAction::VideoSeekStripToggle
                | KeyAction::VideoScaleFilterNext
                | KeyAction::VideoAnime4kRemeasure
                | KeyAction::VideoPerfOverlay
                | KeyAction::VideoAddToActiveBook
                | KeyAction::VideoSeekStripCycle
                | KeyAction::VideoSeekStripNone
                | KeyAction::VideoSeekStripThumbnails
                | KeyAction::VideoSeekStripWaveform
                | KeyAction::FsDisplayMirrorToggle
                | KeyAction::FsPanorama
                | KeyAction::FsPanoramaProjection
                | KeyAction::FsResetView
                | KeyAction::VideoAdjustSlot1
                | KeyAction::VideoAdjustSlot2
                | KeyAction::VideoAdjustSlot3
                | KeyAction::VideoAdjustSlot4
                | KeyAction::VideoAdjustSlot5
                | KeyAction::VideoAdjustSlot6
                | KeyAction::VideoAdjustSlot7
                | KeyAction::VideoAdjustSlot8
                | KeyAction::VideoAdjustSlot9
                | KeyAction::VideoAdjustSlot10
        )
    {
        Condition::VideoOnly
    } else {
        Condition::Always
    }
}
pub fn canonical(action: RingActionId, screen: Screen, input: AssignmentInput) -> RingActionId {
    let RingActionId::Key(key) = action else {
        return action;
    };
    let old = match key {
        KeyAction::GridMinimizeWindow => Some(RingActionId::MinimizeWindow),
        KeyAction::FsMinimizeWindow => Some(RingActionId::MinimizeWindow),
        KeyAction::GridCloseMainWindow => Some(RingActionId::CloseMainWindow),
        KeyAction::GridQuitApplication => Some(RingActionId::QuitApplication),
        KeyAction::FsQuitApplication => Some(RingActionId::QuitApplication),
        KeyAction::GridToggleSnapshotLock => Some(RingActionId::GridToggleSnapshotLock),
        KeyAction::GridScrollTop => Some(RingActionId::GridScrollTop),
        KeyAction::GridScrollBottom => Some(RingActionId::GridScrollBottom),
        KeyAction::GridOpenFavoritePicker => Some(RingActionId::CycleFavorite),
        KeyAction::FsOpenFavoritePicker => Some(RingActionId::CycleFavorite),
        KeyAction::FsZoomModeToggle => Some(RingActionId::ImageZoomMode),
        KeyAction::GridMoveFirst => Some(RingActionId::GridMoveFirst),
        KeyAction::GridMoveLast => Some(RingActionId::GridMoveLast),
        KeyAction::GridHistoryBack => Some(RingActionId::GridHistoryBack),
        KeyAction::GridHistoryForward => Some(RingActionId::GridHistoryForward),
        KeyAction::FsJumpFirst => Some(RingActionId::ImageHome),
        KeyAction::FsJumpLast => Some(RingActionId::ImageEnd),
        KeyAction::GridCopyFiles => Some(RingActionId::CopyFiles),
        KeyAction::FsCopyFiles => Some(RingActionId::CopyFiles),
        KeyAction::GridCopyPath => Some(RingActionId::ImageCopyPath),
        KeyAction::FsCopyPath => Some(RingActionId::ImageCopyPath),
        KeyAction::GridCopyFileName => Some(RingActionId::ImageCopyFileName),
        KeyAction::FsCopyFileName => Some(RingActionId::ImageCopyFileName),
        KeyAction::GridCopyImage => Some(RingActionId::ImageCopyToClipboard),
        KeyAction::FsCopyImage => Some(RingActionId::ImageCopyToClipboard),
        KeyAction::GridCopyEditedImage => Some(RingActionId::CopyEditedImage),
        KeyAction::FsCopyEditedImage => Some(RingActionId::CopyEditedImage),
        KeyAction::FsOpenFolderInExplorer if screen == Screen::Image => {
            Some(RingActionId::ImageOpenFolder)
        }
        KeyAction::GridParentFolder => Some(RingActionId::GridParentFolder),
        KeyAction::GridPhysicalParentFolder => Some(RingActionId::GridPhysicalParentFolder),
        KeyAction::GridTreeFolderPrev => Some(RingActionId::TreeFolderPrev),
        KeyAction::GridTreeFolderNext => Some(RingActionId::TreeFolderNext),
        KeyAction::GridSiblingFolderPrev => Some(RingActionId::SiblingFolderPrev),
        KeyAction::GridSiblingFolderNext => Some(RingActionId::SiblingFolderNext),
        KeyAction::GridToggleCheck => Some(RingActionId::GridToggleCheck),
        KeyAction::GridSelectAll => Some(RingActionId::GridSelectAll),
        KeyAction::GridOrganizeFiles => Some(RingActionId::GridOrganizeFiles),
        KeyAction::GridOpenSelectedAsPage => Some(RingActionId::GridOpenSelectedAsPage),
        KeyAction::GridOpenSelectedAsList => Some(RingActionId::GridOpenSelectedAsList),
        KeyAction::GridToggleDetailsView => Some(RingActionId::GridToggleDetails),
        KeyAction::GridOpenPreferences => Some(RingActionId::OpenPreferences),
        KeyAction::GridOpenOperationCustomize => Some(RingActionId::OpenOperationCustomize),
        KeyAction::GridClearRecentFolders => Some(RingActionId::ClearRecentFolders),
        KeyAction::GridClearSearchInputHistory => Some(RingActionId::ClearSearchInputHistory),
        KeyAction::GridClearReadingHistory => Some(RingActionId::ClearReadingHistory),
        KeyAction::GridClearQuickFolderSlots => Some(RingActionId::ClearQuickFolderSlots),
        KeyAction::GridToggleMaximize => Some(RingActionId::ToggleMaximize),
        KeyAction::GridColumnCount1 => Some(RingActionId::GridColumnCount1),
        KeyAction::GridColumnCount2 => Some(RingActionId::GridColumnCount2),
        KeyAction::GridColumnCount3 => Some(RingActionId::GridColumnCount3),
        KeyAction::GridColumnCount4 => Some(RingActionId::GridColumnCount4),
        KeyAction::GridColumnCount5 => Some(RingActionId::GridColumnCount5),
        KeyAction::GridColumnCount6 => Some(RingActionId::GridColumnCount6),
        KeyAction::GridColumnCount7 => Some(RingActionId::GridColumnCount7),
        KeyAction::GridColumnCount8 => Some(RingActionId::GridColumnCount8),
        KeyAction::GridColumnCount9 => Some(RingActionId::GridColumnCount9),
        KeyAction::GridColumnCount10 => Some(RingActionId::GridColumnCount10),
        KeyAction::GridColumnCount11 => Some(RingActionId::GridColumnCount11),
        KeyAction::GridColumnCount12 => Some(RingActionId::GridColumnCount12),
        KeyAction::GridColumnCount13 => Some(RingActionId::GridColumnCount13),
        KeyAction::GridColumnCount14 => Some(RingActionId::GridColumnCount14),
        KeyAction::GridColumnCount15 => Some(RingActionId::GridColumnCount15),
        KeyAction::GridColumnCount16 => Some(RingActionId::GridColumnCount16),
        KeyAction::GridColumnCount17 => Some(RingActionId::GridColumnCount17),
        KeyAction::GridColumnCount18 => Some(RingActionId::GridColumnCount18),
        KeyAction::GridColumnCount19 => Some(RingActionId::GridColumnCount19),
        KeyAction::GridColumnCount20 => Some(RingActionId::GridColumnCount20),
        KeyAction::FsClose => Some(RingActionId::CloseFullscreen),
        KeyAction::FsToggleMetadata => Some(RingActionId::ImageToggleMetadata),
        KeyAction::FsToggleWindowMode => Some(RingActionId::ToggleWindowMode),
        KeyAction::FsSpreadShiftLeft => Some(RingActionId::ImageSpreadShiftLeft),
        KeyAction::FsSpreadShiftRight => Some(RingActionId::ImageSpreadShiftRight),
        KeyAction::FsSpreadShiftPrev => Some(RingActionId::ImageSpreadShiftPrev),
        KeyAction::FsSpreadShiftNext => Some(RingActionId::ImageSpreadShiftNext),
        KeyAction::FsSpreadStepPrev => Some(RingActionId::ImageSpreadStepPrev),
        KeyAction::FsSpreadStepNext => Some(RingActionId::ImageSpreadStepNext),
        KeyAction::FsRotateCw => Some(RingActionId::ImageRotateRight),
        KeyAction::FsRotateCcw => Some(RingActionId::ImageRotateLeft),
        KeyAction::FsCapture => Some(RingActionId::ImageCapture),
        KeyAction::FsSlideshow => Some(RingActionId::ImageSlideshow),
        KeyAction::FsPixelGrid => Some(RingActionId::ImagePixelGrid),
        KeyAction::FsBgCycle => Some(RingActionId::ImageBackgroundCycle),
        KeyAction::FsFitModeCycle => Some(RingActionId::ImageFitModeCycle),
        KeyAction::FsCompareToggle => Some(RingActionId::ImageComparePin),
        KeyAction::VideoCapture => Some(RingActionId::VideoCapture),
        KeyAction::VideoMute => Some(RingActionId::VideoMute),
        KeyAction::VideoLoop => Some(RingActionId::VideoLoop),
        KeyAction::VideoBookmark => Some(RingActionId::VideoBookmark),
        KeyAction::VideoMarkerPrev => Some(RingActionId::VideoMarkerPrev),
        KeyAction::VideoMarkerNext => Some(RingActionId::VideoMarkerNext),
        KeyAction::VideoSeekBackSmall => Some(RingActionId::VideoSeekBackSmall),
        KeyAction::VideoSeekForwardSmall => Some(RingActionId::VideoSeekForwardSmall),
        KeyAction::VideoSeekBackMedium => Some(RingActionId::VideoSeekBackMedium),
        KeyAction::VideoSeekForwardMedium => Some(RingActionId::VideoSeekForwardMedium),
        KeyAction::VideoSeekBackLarge => Some(RingActionId::VideoSeekBackLarge),
        KeyAction::VideoSeekForwardLarge => Some(RingActionId::VideoSeekForwardLarge),
        KeyAction::VideoTileMode => Some(RingActionId::VideoTileMode),
        KeyAction::VideoExternalPlayer => Some(RingActionId::VideoExternalPlayer),
        KeyAction::VideoCloseFullscreen => Some(RingActionId::CloseFullscreen),
        KeyAction::FsCtrlNavPrev => Some(RingActionId::TreeFolderPrev),
        KeyAction::FsCtrlNavNext => Some(RingActionId::TreeFolderNext),
        KeyAction::FsSiblingPrev => Some(RingActionId::SiblingFolderPrev),
        KeyAction::FsSiblingNext => Some(RingActionId::SiblingFolderNext),
        KeyAction::GridAddToActiveBook => Some(RingActionId::AddToBook),
        KeyAction::FsAddToActiveBook => Some(RingActionId::AddToBook),
        KeyAction::VideoAddToActiveBook => Some(RingActionId::AddToBook),
        KeyAction::GridAddToCollectionTarget => Some(RingActionId::AddToCollection),
        KeyAction::FsAddToCollectionTarget => Some(RingActionId::AddToCollection),
        KeyAction::VideoAddToCollectionTarget => Some(RingActionId::AddToCollection),
        KeyAction::GridPin => Some(RingActionId::PinRepresentativeThumb),
        KeyAction::FsPin => Some(RingActionId::PinRepresentativeThumb),
        KeyAction::VideoPin => Some(RingActionId::PinRepresentativeThumb),
        KeyAction::ToggleDetachedViewerMode => Some(RingActionId::ToggleDetachedViewer),
        KeyAction::FsPageOverviewToggle => Some(RingActionId::ImagePageOverview),
        KeyAction::ScriptSlot1 => Some(RingActionId::ScriptSlot1),
        KeyAction::GridScriptSlot1 => Some(RingActionId::ScriptSlot1),
        KeyAction::FsImageScriptSlot1 => Some(RingActionId::ScriptSlot1),
        KeyAction::FsVideoScriptSlot1 => Some(RingActionId::ScriptSlot1),
        KeyAction::GridOpenFavorite1 => Some(RingActionId::OpenFavorite1),
        KeyAction::GridOpenCollection1 => Some(RingActionId::OpenCollection1),
        KeyAction::GridOpenBook1 => Some(RingActionId::OpenBook1),
        KeyAction::ScriptSlot2 => Some(RingActionId::ScriptSlot2),
        KeyAction::GridScriptSlot2 => Some(RingActionId::ScriptSlot2),
        KeyAction::FsImageScriptSlot2 => Some(RingActionId::ScriptSlot2),
        KeyAction::FsVideoScriptSlot2 => Some(RingActionId::ScriptSlot2),
        KeyAction::GridOpenFavorite2 => Some(RingActionId::OpenFavorite2),
        KeyAction::GridOpenCollection2 => Some(RingActionId::OpenCollection2),
        KeyAction::GridOpenBook2 => Some(RingActionId::OpenBook2),
        KeyAction::ScriptSlot3 => Some(RingActionId::ScriptSlot3),
        KeyAction::GridScriptSlot3 => Some(RingActionId::ScriptSlot3),
        KeyAction::FsImageScriptSlot3 => Some(RingActionId::ScriptSlot3),
        KeyAction::FsVideoScriptSlot3 => Some(RingActionId::ScriptSlot3),
        KeyAction::GridOpenFavorite3 => Some(RingActionId::OpenFavorite3),
        KeyAction::GridOpenCollection3 => Some(RingActionId::OpenCollection3),
        KeyAction::GridOpenBook3 => Some(RingActionId::OpenBook3),
        KeyAction::ScriptSlot4 => Some(RingActionId::ScriptSlot4),
        KeyAction::GridScriptSlot4 => Some(RingActionId::ScriptSlot4),
        KeyAction::FsImageScriptSlot4 => Some(RingActionId::ScriptSlot4),
        KeyAction::FsVideoScriptSlot4 => Some(RingActionId::ScriptSlot4),
        KeyAction::GridOpenFavorite4 => Some(RingActionId::OpenFavorite4),
        KeyAction::GridOpenCollection4 => Some(RingActionId::OpenCollection4),
        KeyAction::GridOpenBook4 => Some(RingActionId::OpenBook4),
        KeyAction::ScriptSlot5 => Some(RingActionId::ScriptSlot5),
        KeyAction::GridScriptSlot5 => Some(RingActionId::ScriptSlot5),
        KeyAction::FsImageScriptSlot5 => Some(RingActionId::ScriptSlot5),
        KeyAction::FsVideoScriptSlot5 => Some(RingActionId::ScriptSlot5),
        KeyAction::GridOpenFavorite5 => Some(RingActionId::OpenFavorite5),
        KeyAction::GridOpenCollection5 => Some(RingActionId::OpenCollection5),
        KeyAction::GridOpenBook5 => Some(RingActionId::OpenBook5),
        KeyAction::ScriptSlot6 => Some(RingActionId::ScriptSlot6),
        KeyAction::GridScriptSlot6 => Some(RingActionId::ScriptSlot6),
        KeyAction::FsImageScriptSlot6 => Some(RingActionId::ScriptSlot6),
        KeyAction::FsVideoScriptSlot6 => Some(RingActionId::ScriptSlot6),
        KeyAction::GridOpenFavorite6 => Some(RingActionId::OpenFavorite6),
        KeyAction::GridOpenCollection6 => Some(RingActionId::OpenCollection6),
        KeyAction::GridOpenBook6 => Some(RingActionId::OpenBook6),
        KeyAction::ScriptSlot7 => Some(RingActionId::ScriptSlot7),
        KeyAction::GridScriptSlot7 => Some(RingActionId::ScriptSlot7),
        KeyAction::FsImageScriptSlot7 => Some(RingActionId::ScriptSlot7),
        KeyAction::FsVideoScriptSlot7 => Some(RingActionId::ScriptSlot7),
        KeyAction::GridOpenFavorite7 => Some(RingActionId::OpenFavorite7),
        KeyAction::GridOpenCollection7 => Some(RingActionId::OpenCollection7),
        KeyAction::GridOpenBook7 => Some(RingActionId::OpenBook7),
        KeyAction::ScriptSlot8 => Some(RingActionId::ScriptSlot8),
        KeyAction::GridScriptSlot8 => Some(RingActionId::ScriptSlot8),
        KeyAction::FsImageScriptSlot8 => Some(RingActionId::ScriptSlot8),
        KeyAction::FsVideoScriptSlot8 => Some(RingActionId::ScriptSlot8),
        KeyAction::GridOpenFavorite8 => Some(RingActionId::OpenFavorite8),
        KeyAction::GridOpenCollection8 => Some(RingActionId::OpenCollection8),
        KeyAction::GridOpenBook8 => Some(RingActionId::OpenBook8),
        KeyAction::ScriptSlot9 => Some(RingActionId::ScriptSlot9),
        KeyAction::GridScriptSlot9 => Some(RingActionId::ScriptSlot9),
        KeyAction::FsImageScriptSlot9 => Some(RingActionId::ScriptSlot9),
        KeyAction::FsVideoScriptSlot9 => Some(RingActionId::ScriptSlot9),
        KeyAction::GridOpenFavorite9 => Some(RingActionId::OpenFavorite9),
        KeyAction::GridOpenCollection9 => Some(RingActionId::OpenCollection9),
        KeyAction::GridOpenBook9 => Some(RingActionId::OpenBook9),
        KeyAction::ScriptSlot10 => Some(RingActionId::ScriptSlot10),
        KeyAction::GridScriptSlot10 => Some(RingActionId::ScriptSlot10),
        KeyAction::FsImageScriptSlot10 => Some(RingActionId::ScriptSlot10),
        KeyAction::FsVideoScriptSlot10 => Some(RingActionId::ScriptSlot10),
        KeyAction::GridOpenFavorite10 => Some(RingActionId::OpenFavorite10),
        KeyAction::GridOpenCollection10 => Some(RingActionId::OpenCollection10),
        KeyAction::GridOpenBook10 => Some(RingActionId::OpenBook10),
        KeyAction::ScriptSlot11 => Some(RingActionId::ScriptSlot11),
        KeyAction::GridScriptSlot11 => Some(RingActionId::ScriptSlot11),
        KeyAction::FsImageScriptSlot11 => Some(RingActionId::ScriptSlot11),
        KeyAction::FsVideoScriptSlot11 => Some(RingActionId::ScriptSlot11),
        KeyAction::GridOpenFavorite11 => Some(RingActionId::OpenFavorite11),
        KeyAction::GridOpenCollection11 => Some(RingActionId::OpenCollection11),
        KeyAction::GridOpenBook11 => Some(RingActionId::OpenBook11),
        KeyAction::ScriptSlot12 => Some(RingActionId::ScriptSlot12),
        KeyAction::GridScriptSlot12 => Some(RingActionId::ScriptSlot12),
        KeyAction::FsImageScriptSlot12 => Some(RingActionId::ScriptSlot12),
        KeyAction::FsVideoScriptSlot12 => Some(RingActionId::ScriptSlot12),
        KeyAction::GridOpenFavorite12 => Some(RingActionId::OpenFavorite12),
        KeyAction::GridOpenCollection12 => Some(RingActionId::OpenCollection12),
        KeyAction::GridOpenBook12 => Some(RingActionId::OpenBook12),
        KeyAction::ScriptSlot13 => Some(RingActionId::ScriptSlot13),
        KeyAction::GridScriptSlot13 => Some(RingActionId::ScriptSlot13),
        KeyAction::FsImageScriptSlot13 => Some(RingActionId::ScriptSlot13),
        KeyAction::FsVideoScriptSlot13 => Some(RingActionId::ScriptSlot13),
        KeyAction::GridOpenFavorite13 => Some(RingActionId::OpenFavorite13),
        KeyAction::GridOpenCollection13 => Some(RingActionId::OpenCollection13),
        KeyAction::GridOpenBook13 => Some(RingActionId::OpenBook13),
        KeyAction::ScriptSlot14 => Some(RingActionId::ScriptSlot14),
        KeyAction::GridScriptSlot14 => Some(RingActionId::ScriptSlot14),
        KeyAction::FsImageScriptSlot14 => Some(RingActionId::ScriptSlot14),
        KeyAction::FsVideoScriptSlot14 => Some(RingActionId::ScriptSlot14),
        KeyAction::GridOpenFavorite14 => Some(RingActionId::OpenFavorite14),
        KeyAction::GridOpenCollection14 => Some(RingActionId::OpenCollection14),
        KeyAction::GridOpenBook14 => Some(RingActionId::OpenBook14),
        KeyAction::ScriptSlot15 => Some(RingActionId::ScriptSlot15),
        KeyAction::GridScriptSlot15 => Some(RingActionId::ScriptSlot15),
        KeyAction::FsImageScriptSlot15 => Some(RingActionId::ScriptSlot15),
        KeyAction::FsVideoScriptSlot15 => Some(RingActionId::ScriptSlot15),
        KeyAction::GridOpenFavorite15 => Some(RingActionId::OpenFavorite15),
        KeyAction::GridOpenCollection15 => Some(RingActionId::OpenCollection15),
        KeyAction::GridOpenBook15 => Some(RingActionId::OpenBook15),
        KeyAction::ScriptSlot16 => Some(RingActionId::ScriptSlot16),
        KeyAction::GridScriptSlot16 => Some(RingActionId::ScriptSlot16),
        KeyAction::FsImageScriptSlot16 => Some(RingActionId::ScriptSlot16),
        KeyAction::FsVideoScriptSlot16 => Some(RingActionId::ScriptSlot16),
        KeyAction::GridOpenFavorite16 => Some(RingActionId::OpenFavorite16),
        KeyAction::GridOpenCollection16 => Some(RingActionId::OpenCollection16),
        KeyAction::GridOpenBook16 => Some(RingActionId::OpenBook16),
        KeyAction::ScriptSlot17 => Some(RingActionId::ScriptSlot17),
        KeyAction::GridScriptSlot17 => Some(RingActionId::ScriptSlot17),
        KeyAction::FsImageScriptSlot17 => Some(RingActionId::ScriptSlot17),
        KeyAction::FsVideoScriptSlot17 => Some(RingActionId::ScriptSlot17),
        KeyAction::GridOpenFavorite17 => Some(RingActionId::OpenFavorite17),
        KeyAction::GridOpenCollection17 => Some(RingActionId::OpenCollection17),
        KeyAction::GridOpenBook17 => Some(RingActionId::OpenBook17),
        KeyAction::ScriptSlot18 => Some(RingActionId::ScriptSlot18),
        KeyAction::GridScriptSlot18 => Some(RingActionId::ScriptSlot18),
        KeyAction::FsImageScriptSlot18 => Some(RingActionId::ScriptSlot18),
        KeyAction::FsVideoScriptSlot18 => Some(RingActionId::ScriptSlot18),
        KeyAction::GridOpenFavorite18 => Some(RingActionId::OpenFavorite18),
        KeyAction::GridOpenCollection18 => Some(RingActionId::OpenCollection18),
        KeyAction::GridOpenBook18 => Some(RingActionId::OpenBook18),
        KeyAction::ScriptSlot19 => Some(RingActionId::ScriptSlot19),
        KeyAction::GridScriptSlot19 => Some(RingActionId::ScriptSlot19),
        KeyAction::FsImageScriptSlot19 => Some(RingActionId::ScriptSlot19),
        KeyAction::FsVideoScriptSlot19 => Some(RingActionId::ScriptSlot19),
        KeyAction::GridOpenFavorite19 => Some(RingActionId::OpenFavorite19),
        KeyAction::GridOpenCollection19 => Some(RingActionId::OpenCollection19),
        KeyAction::GridOpenBook19 => Some(RingActionId::OpenBook19),
        KeyAction::ScriptSlot20 => Some(RingActionId::ScriptSlot20),
        KeyAction::GridScriptSlot20 => Some(RingActionId::ScriptSlot20),
        KeyAction::FsImageScriptSlot20 => Some(RingActionId::ScriptSlot20),
        KeyAction::FsVideoScriptSlot20 => Some(RingActionId::ScriptSlot20),
        KeyAction::GridOpenFavorite20 => Some(RingActionId::OpenFavorite20),
        KeyAction::GridOpenCollection20 => Some(RingActionId::OpenCollection20),
        KeyAction::GridOpenBook20 => Some(RingActionId::OpenBook20),
        KeyAction::GridOpenDriveC => Some(RingActionId::OpenDriveC),
        KeyAction::GridOpenDriveD => Some(RingActionId::OpenDriveD),
        KeyAction::GridOpenDriveE => Some(RingActionId::OpenDriveE),
        KeyAction::GridOpenDriveF => Some(RingActionId::OpenDriveF),
        KeyAction::GridOpenDriveG => Some(RingActionId::OpenDriveG),
        KeyAction::GridOpenDriveH => Some(RingActionId::OpenDriveH),
        KeyAction::GridOpenDriveI => Some(RingActionId::OpenDriveI),
        KeyAction::GridOpenDriveJ => Some(RingActionId::OpenDriveJ),
        KeyAction::GridOpenDriveK => Some(RingActionId::OpenDriveK),
        KeyAction::GridOpenDriveL => Some(RingActionId::OpenDriveL),
        KeyAction::GridOpenDriveM => Some(RingActionId::OpenDriveM),
        KeyAction::GridOpenDriveN => Some(RingActionId::OpenDriveN),
        KeyAction::GridOpenDriveO => Some(RingActionId::OpenDriveO),
        KeyAction::GridOpenDriveP => Some(RingActionId::OpenDriveP),
        KeyAction::GridOpenDriveQ => Some(RingActionId::OpenDriveQ),
        KeyAction::GridOpenDriveR => Some(RingActionId::OpenDriveR),
        KeyAction::GridOpenDriveS => Some(RingActionId::OpenDriveS),
        KeyAction::GridOpenDriveT => Some(RingActionId::OpenDriveT),
        KeyAction::GridOpenDriveU => Some(RingActionId::OpenDriveU),
        KeyAction::GridOpenDriveV => Some(RingActionId::OpenDriveV),
        KeyAction::GridOpenDriveW => Some(RingActionId::OpenDriveW),
        KeyAction::GridOpenDriveX => Some(RingActionId::OpenDriveX),
        KeyAction::GridOpenDriveY => Some(RingActionId::OpenDriveY),
        KeyAction::GridOpenDriveZ => Some(RingActionId::OpenDriveZ),
        KeyAction::GridOpenLocationDriveList => Some(RingActionId::OpenLocationDriveList),
        KeyAction::GridOpenLocationReadingHistory => Some(RingActionId::OpenLocationReadingHistory),
        KeyAction::GridOpenLocationRating1 => Some(RingActionId::OpenLocationRating1),
        KeyAction::GridOpenLocationRating2 => Some(RingActionId::OpenLocationRating2),
        KeyAction::GridOpenLocationRating3 => Some(RingActionId::OpenLocationRating3),
        KeyAction::GridOpenLocationRating4 => Some(RingActionId::OpenLocationRating4),
        KeyAction::GridOpenLocationRating5 => Some(RingActionId::OpenLocationRating5),
        KeyAction::GridOpenLocationBooksRoot => Some(RingActionId::OpenLocationBooksRoot),
        KeyAction::GridOpenLocationDesktop => Some(RingActionId::OpenLocationDesktop),
        KeyAction::GridOpenLocationPictures => Some(RingActionId::OpenLocationPictures),
        KeyAction::GridOpenLocationDownloads => Some(RingActionId::OpenLocationDownloads),
        KeyAction::GridBookPrev => Some(RingActionId::BookPrev),
        KeyAction::GridBookNext => Some(RingActionId::BookNext),
        KeyAction::GridCollectionPrev => Some(RingActionId::CollectionPrev),
        KeyAction::GridCollectionNext => Some(RingActionId::CollectionNext),
        _ => None,
    };
    let opened: Vec<_> = Screen::all().collect();
    old.filter(|a| {
        let route = assigned_route(a, screen, input, &opened);
        route.retain && route.execution.is_ok()
    })
    .unwrap_or(RingActionId::Key(key))
}
/// A logical row is its canonical ID; ImageZoomMode intentionally has no held-key alias.
pub fn row_key(action: &RingActionId, screen: Screen) -> Option<KeyAction> {
    if let RingActionId::Key(key) = action {
        return (key.is_user_facing()
            && key.trigger() == KeyTrigger::Press
            && action_screens(*key).contains(&screen))
        .then_some(*key);
    }
    KeyAction::all()
        .iter()
        .copied()
        .filter(|k| k.is_user_facing() && matches!(k.trigger(), KeyTrigger::Press))
        .filter(|k| {
            canonical(RingActionId::Key(*k), screen, AssignmentInput::Gesture) == *action
                && action_screens(*k).contains(&screen)
        })
        .min_by_key(|k| {
            use crate::keymap::KeyContext;
            let specific = match screen {
                Screen::Grid => KeyContext::Grid,
                Screen::Image => KeyContext::FsImage,
                Screen::Video => KeyContext::FsVideo,
                Screen::PageOverview => KeyContext::FsPageOverview,
                Screen::Erase => KeyContext::Erase,
                Screen::Conceal => KeyContext::Conceal,
                Screen::Crop => KeyContext::Crop,
                Screen::SnsSplit => KeyContext::SnsSplit,
                Screen::Text => KeyContext::Text,
                Screen::LocalAdjust => KeyContext::LocalAdjust,
            };
            if k.context() == specific {
                0
            } else if k.context() == KeyContext::FsCommon {
                1
            } else if k.context() == KeyContext::Global {
                2
            } else {
                3
            }
        })
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenAssignments {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub back: Option<RingActionId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forward: Option<RingActionId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub middle: Option<RingActionId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gestures: Vec<MouseGestureBinding>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub ring: BTreeMap<String, RingActionId>,
}
impl ScreenAssignments {
    pub fn is_empty(&self) -> bool {
        self.back.is_none()
            && self.forward.is_none()
            && self.middle.is_none()
            && self.gestures.is_empty()
            && self.ring.is_empty()
    }
    pub fn button_mut(&mut self, slot: MouseButtonSlot) -> &mut Option<RingActionId> {
        match slot {
            MouseButtonSlot::Back => &mut self.back,
            MouseButtonSlot::Forward => &mut self.forward,
            MouseButtonSlot::Middle => &mut self.middle,
        }
    }
}
pub fn direction_name(d: RingDirection) -> &'static str {
    match d {
        RingDirection::Up => "up",
        RingDirection::UpRight => "up_right",
        RingDirection::Right => "right",
        RingDirection::DownRight => "down_right",
        RingDirection::Down => "down",
        RingDirection::DownLeft => "down_left",
        RingDirection::Left => "left",
        RingDirection::UpLeft => "up_left",
    }
}
#[derive(Clone, Copy)]
pub enum AssignmentSlot<'a> {
    Button(MouseButtonSlot),
    Gesture(&'a [MouseGestureDirection]),
    Ring(RingDirection),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssignmentSource {
    Screen,
    Legacy,
    Image,
    EditCommon,
    NoAction,
}
/// The field that supplied the action, independent of the mounted execution surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AssignmentOrigin {
    Legacy(Screen),
    Own(Screen),
}
impl AssignmentOrigin {
    pub(crate) fn screen(self) -> Screen {
        match self {
            Self::Legacy(screen) | Self::Own(screen) => screen,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedAssignment {
    pub action: RingActionId,
    pub source: AssignmentSource,
}
impl ResolvedAssignment {
    pub fn unavailable_message(
        &self,
        screen: Screen,
        input: AssignmentInput,
        opened: &[Screen],
    ) -> Option<String> {
        let route = match self.source {
            AssignmentSource::Screen => assigned_route(&self.action, screen, input, opened),
            _ => inherited_route(&self.action, screen, input, opened),
        };
        route.execution.err().map(Unavailable::message)
    }
}
pub fn resolve(
    settings: &RingShortcutSettings,
    screen: Screen,
    slot: AssignmentSlot<'_>,
    opened: &[Screen],
) -> ResolvedAssignment {
    if opened.contains(&screen) && screen.is_added() {
        if let Some(s) = settings.screens.get(screen.name()) {
            let found = match &slot {
                AssignmentSlot::Button(b) => match b {
                    MouseButtonSlot::Back => s.back.as_ref(),
                    MouseButtonSlot::Forward => s.forward.as_ref(),
                    MouseButtonSlot::Middle => s.middle.as_ref(),
                },
                AssignmentSlot::Gesture(p) => s
                    .gestures
                    .iter()
                    .find(|b| b.pattern == *p)
                    .map(|b| &b.action),
                AssignmentSlot::Ring(_) if screen.is_edit() => None,
                AssignmentSlot::Ring(d) => s.ring.get(direction_name(*d)),
            };
            if let Some(action) = found {
                return ResolvedAssignment {
                    action: action.clone(),
                    source: AssignmentSource::Screen,
                };
            }
        }
    }
    let extra = screen.is_added();
    let source = if !extra {
        AssignmentSource::Legacy
    } else if screen.is_edit() && matches!(slot, AssignmentSlot::Gesture(_)) {
        AssignmentSource::EditCommon
    } else {
        AssignmentSource::Image
    };
    let action = match slot {
        AssignmentSlot::Button(MouseButtonSlot::Back | MouseButtonSlot::Forward) if extra => {
            return ResolvedAssignment {
                action: RingActionId::None,
                source: AssignmentSource::NoAction,
            };
        }
        AssignmentSlot::Ring(_) if screen.is_edit() => {
            return ResolvedAssignment {
                action: RingActionId::None,
                source: AssignmentSource::NoAction,
            };
        }
        AssignmentSlot::Button(b) => settings
            .mouse_button_profile(legacy_context(screen))
            .action(b),
        AssignmentSlot::Ring(d) => settings
            .profile(legacy_context(screen))
            .slots
            .get(d.slot_index())
            .cloned()
            .unwrap_or_default(),
        AssignmentSlot::Gesture(p) => settings
            .mouse_gesture_profile(if screen.is_edit() {
                RightDragContext::EditMode
            } else {
                match screen {
                    Screen::Grid => RightDragContext::Grid,
                    Screen::Video => RightDragContext::VideoFullscreen,
                    _ => RightDragContext::ImageFullscreen,
                }
            })
            .action_for_pattern(p),
    };
    ResolvedAssignment { action, source }
}
pub(crate) fn edit_common_action(action: RingActionId) -> Result<RingActionId, Unavailable> {
    if let RingActionId::Key(key) = &action {
        if key.trigger() != KeyTrigger::Press {
            return Err(Unavailable::Hold);
        }
    }
    let action = canonical(action, Screen::Image, AssignmentInput::Gesture);
    if matches!(
        action,
        RingActionId::QuitApplication
            | RingActionId::CloseMainWindow
            | RingActionId::ImageFitModeCycle
    ) {
        return Err(Unavailable::EditingSafety);
    }
    if matches!(action, RingActionId::Unknown(_))
        || matches!(&action, RingActionId::Key(key) if !key.is_user_facing())
    {
        return Err(Unavailable::Unknown);
    }
    if !matches!(action, RingActionId::Key(_))
        && action.is_valid_for_right_drag_context(RightDragContext::EditMode)
    {
        return Ok(action);
    }
    // Probe all edit screens, independently of the release gate. Unconnected is
    // an unfinished receiver, not a semantic exclusion from the screen.
    let edit_screens: Vec<_> = Screen::all().filter(|screen| screen.is_edit()).collect();
    let available_in_edit = edit_screens.iter().any(|&screen| {
        let route = assigned_route(&action, screen, AssignmentInput::Gesture, &edit_screens);
        route.selectable.is_ok()
            || (route.selectable == Err(Unavailable::Unconnected)
                && route.retain
                && route.execution.is_ok())
    });
    Err(if available_in_edit {
        Unavailable::EditCommon
    } else {
        Unavailable::NotForEditing
    })
}
pub(crate) fn canonicalize_assignments(settings: &mut RingShortcutSettings, opened: &[Screen]) {
    settings
        .screens
        .retain(|name, _| Screen::from_name(name).is_some_and(|s| opened.contains(&s)));
    for (name, data) in &mut settings.screens {
        let screen = Screen::from_name(name).unwrap();
        for a in [&mut data.back, &mut data.forward, &mut data.middle]
            .into_iter()
            .flatten()
        {
            *a = canonical(a.clone(), screen, AssignmentInput::MouseButton);
        }
        for b in &mut data.gestures {
            b.action = canonical(b.action.clone(), screen, AssignmentInput::Gesture);
        }
        for a in data.ring.values_mut() {
            *a = canonical(a.clone(), screen, AssignmentInput::Ring);
        }
    }
    for &screen in opened {
        if matches!(screen, Screen::Grid | Screen::Image | Screen::Video) {
            let c = legacy_context(screen);
            let p = settings.mouse_button_profile_mut(c);
            for a in [&mut p.back, &mut p.forward, &mut p.middle] {
                *a = canonical(a.clone(), screen, AssignmentInput::MouseButton);
            }
            for a in &mut settings.profile_mut(c).slots {
                *a = canonical(a.clone(), screen, AssignmentInput::Ring);
            }
            let drag = match screen {
                Screen::Grid => RightDragContext::Grid,
                Screen::Video => RightDragContext::VideoFullscreen,
                _ => RightDragContext::ImageFullscreen,
            };
            for b in &mut settings.mouse_gesture_profile_mut(drag).bindings {
                b.action = canonical(b.action.clone(), screen, AssignmentInput::Gesture);
            }
        }
    }
    if opened.iter().any(|s| s.is_edit()) {
        for b in &mut settings.mouse_gestures_edit.bindings {
            if let Ok(a) = edit_common_action(b.action.clone()) {
                b.action = a;
            }
        }
    }
}
fn normalize(action: &mut RingActionId, screen: Screen, input: AssignmentInput, opened: &[Screen]) {
    *action = canonical(action.clone(), screen, input);
    if !assigned_route(action, screen, input, opened).retain {
        *action = RingActionId::None;
    }
}
pub fn sanitize_open_assignments(
    settings: &mut RingShortcutSettings,
    original: &RingShortcutSettings,
    opened: &[Screen],
) {
    settings.screens = original.screens.clone();
    settings.screens.retain(|name, s| {
        let Some(screen) = Screen::from_name(name) else {
            return false;
        };
        // Grid, image and video keep their shipped fields; only added screens live here.
        if !opened.contains(&screen) || !screen.is_added() {
            return false;
        }
        for a in [&mut s.back, &mut s.forward, &mut s.middle]
            .into_iter()
            .flatten()
        {
            normalize(a, screen, AssignmentInput::MouseButton, opened);
        }
        s.gestures.retain_mut(|b| {
            let Some(p) = normalize_mouse_gesture_pattern(b.pattern.clone()) else {
                return false;
            };
            b.pattern = p;
            normalize(&mut b.action, screen, AssignmentInput::Gesture, opened);
            true
        });
        if screen.is_edit() {
            s.ring.clear();
        }
        s.ring
            .retain(|d, _| RingDirection::all().iter().any(|v| direction_name(*v) == d));
        for a in s.ring.values_mut() {
            normalize(a, screen, AssignmentInput::Ring, opened);
        }
        !s.is_empty()
    });
    for &screen in opened {
        if matches!(screen, Screen::Grid | Screen::Image | Screen::Video) {
            let c = legacy_context(screen);
            let mut buttons = original.mouse_button_profile(c).clone();
            for a in [&mut buttons.back, &mut buttons.forward, &mut buttons.middle] {
                normalize(a, screen, AssignmentInput::MouseButton, opened);
            }
            *settings.mouse_button_profile_mut(c) = buttons;
            let mut profile = original.profile(c).clone();
            profile.slots.resize(8, RingActionId::None);
            profile.slots.truncate(8);
            for a in &mut profile.slots {
                normalize(a, screen, AssignmentInput::Ring, opened);
            }
            *settings.profile_mut(c) = profile;
            let drag = match screen {
                Screen::Grid => RightDragContext::Grid,
                Screen::Video => RightDragContext::VideoFullscreen,
                _ => RightDragContext::ImageFullscreen,
            };
            let mut gestures = original.mouse_gesture_profile(drag).clone();
            gestures.bindings.retain_mut(|b| {
                let Some(p) = normalize_mouse_gesture_pattern(b.pattern.clone()) else {
                    return false;
                };
                b.pattern = p;
                normalize(&mut b.action, screen, AssignmentInput::Gesture, opened);
                true
            });
            *settings.mouse_gesture_profile_mut(drag) = gestures;
        }
    }
}
#[cfg(test)]
mod input_assignment_1212;

#[cfg(test)]
mod input_assignment_a4;

#[cfg(test)]
mod edit_legacy_audit_tests;
