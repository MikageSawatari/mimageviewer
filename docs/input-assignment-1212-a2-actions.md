# A2 grid Key action inventory

Source of truth: `grid_keys()` enumerates `action_screens` and the actual per-screen
`canonical` result (not the existence of a canonical match arm).
`assigned_grid_inventory_uses_screen_canonical_results` compares this table with that
runtime enumeration, including the total of 156 user-facing Grid Press operations
(150 from A2 and five D2 menu commands).
The test is written but has not been executed here.

Runtime uses `runtime_action_allowed` unchanged. The six-input exhaustive comparison
is an after-delivery admission test, not a proof of physical ingress. Browser repeats
are prepared by an initial pass in the same Context and checked after egui normalization.
Separate entry tests preserve tree-focused Back/Forward and refresh-time Middle suppression.
Representative effects inspect IDs, resolved paths, ratings/preset values for selected or
checked indices 2 and 3, deletion targets, cut requests, reload and external-tool requests.
Copy records use the resolved context-menu target; external records are captured after
the production enumerator resolves locators, before any external launch.
Modal parity fixtures set both App state and ownership. Retained modal ownership and
late popups are tested separately, including Undo and Everything.
Desktop HWND/IME/hardware checks and test execution remain pending.

| KeyAction ini name | Body family | Shared body |
| --- | --- | --- |
| `GridOpenFolderInExplorer` | `ContextCommand` | shared menu target and dispatcher (D2) |
| `GridJumpToFolder` | `ContextCommand` | shared menu target; returns typed navigation (D2) |
| `GridJumpToBookFolder` | `ContextCommand` | shared menu target; returns typed navigation (D2) |
| `GridCopyEditBundle` | `ContextCommand` | shared menu target and dispatcher (D2) |
| `GridPasteEditBundle` | `ContextCommand` | shared menu target, clipboard admission and dispatcher (D2) |
| `GlobalLocalSearch` | `Search` | existing function |
| `GlobalFavSearch` | `Search` | existing function |
| `GlobalMetadataSearch` | `Search` | existing function |
| `GlobalEverythingSearch` | `Search` | existing function |
| `GlobalOpenFolder` | `OpenFolder` | extracted |
| `GridFavoritePrev` | `Location` | existing function |
| `GridFavoriteNext` | `Location` | existing function |
| `GridManageFavorites` | `Saved` | existing function |
| `GridOpenActiveBook` | `Saved` | existing function |
| `GridManageBooks` | `Saved` | existing function |
| `GridOpenCollectionTarget` | `Saved` | existing function |
| `GridManageCollections` | `Saved` | existing function |
| `GridOpenCurrentDriveRoot` | `Location` | existing function |
| `GridSwitchDriveC` | `Location` | existing function |
| `GridSwitchDriveD` | `Location` | existing function |
| `GridSwitchDriveE` | `Location` | existing function |
| `GridSwitchDriveF` | `Location` | existing function |
| `GridSwitchDriveG` | `Location` | existing function |
| `GridSwitchDriveH` | `Location` | existing function |
| `GridSwitchDriveI` | `Location` | existing function |
| `GridSwitchDriveJ` | `Location` | existing function |
| `GridSwitchDriveK` | `Location` | existing function |
| `GridSwitchDriveL` | `Location` | existing function |
| `GridSwitchDriveM` | `Location` | existing function |
| `GridSwitchDriveN` | `Location` | existing function |
| `GridSwitchDriveO` | `Location` | existing function |
| `GridSwitchDriveP` | `Location` | existing function |
| `GridSwitchDriveQ` | `Location` | existing function |
| `GridSwitchDriveR` | `Location` | existing function |
| `GridSwitchDriveS` | `Location` | existing function |
| `GridSwitchDriveT` | `Location` | existing function |
| `GridSwitchDriveU` | `Location` | existing function |
| `GridSwitchDriveV` | `Location` | existing function |
| `GridSwitchDriveW` | `Location` | existing function |
| `GridSwitchDriveX` | `Location` | existing function |
| `GridSwitchDriveY` | `Location` | existing function |
| `GridSwitchDriveZ` | `Location` | existing function |
| `GridTogglePinnedTag1` | `Existing` | existing function |
| `GridTogglePinnedTag2` | `Existing` | existing function |
| `GridTogglePinnedTag3` | `Existing` | existing function |
| `GridTogglePinnedTag4` | `Existing` | existing function |
| `GridTogglePinnedTag5` | `Existing` | existing function |
| `GridTogglePinnedTag6` | `Existing` | existing function |
| `GridTogglePinnedTag7` | `Existing` | existing function |
| `GridTogglePinnedTag8` | `Existing` | existing function |
| `GridTogglePinnedTag9` | `Existing` | existing function |
| `GridTogglePinnedTag10` | `Existing` | existing function |
| `GridTogglePinnedTag11` | `Existing` | existing function |
| `GridTogglePinnedTag12` | `Existing` | existing function |
| `GridTogglePinnedTag13` | `Existing` | existing function |
| `GridTogglePinnedTag14` | `Existing` | existing function |
| `GridTogglePinnedTag15` | `Existing` | existing function |
| `GridTogglePinnedTag16` | `Existing` | existing function |
| `GridTogglePinnedTag17` | `Existing` | existing function |
| `GridTogglePinnedTag18` | `Existing` | existing function |
| `GridTogglePinnedTag19` | `Existing` | existing function |
| `GridTogglePinnedTag20` | `Existing` | existing function |
| `ExternalToolPicker` | `ExternalPicker` | existing function |
| `ExternalTool1` | `ExternalSlot` | extracted |
| `ExternalTool2` | `ExternalSlot` | extracted |
| `ExternalTool3` | `ExternalSlot` | extracted |
| `ExternalTool4` | `ExternalSlot` | extracted |
| `ExternalTool5` | `ExternalSlot` | extracted |
| `ExternalTool6` | `ExternalSlot` | extracted |
| `ExternalTool7` | `ExternalSlot` | extracted |
| `ExternalTool8` | `ExternalSlot` | extracted |
| `ExternalTool9` | `ExternalSlot` | extracted |
| `ExternalTool10` | `ExternalSlot` | extracted |
| `ExternalToolForContainer` | `ContainerPicker` | existing function |
| `GridDeselect` | `Deselect` | existing function |
| `GridCutFiles` | `Cut` | existing function |
| `GridSearchNameEverything` | `NameSearch` | extracted |
| `GridSearchNameMetadata` | `NameSearch` | extracted |
| `GridSearchNameLocal` | `NameSearch` | extracted |
| `GridUseNamePart` | `NamePart` | extracted |
| `GridHelpAskManual` | `HelpAsk` | existing function |
| `GridRefBoardPlaceImage` | `RefBoard` | existing function |
| `GridDelete` | `Delete` | extracted |
| `GridRename` | `Rename` | existing function |
| `GridReload` | `Reload` | existing function |
| `GridOpenSelected` | `Existing` | existing function |
| `GridOpenExternalPlayer` | `ExternalPlayer` | existing function |
| `GridPagePrev` | `Page` | extracted |
| `GridPageNext` | `Page` | extracted |
| `GridToggleFolderTreePane` | `Pane` | existing function |
| `GridToggleStackMode` | `Stack` | existing function |
| `GridEnterFolderManualOrder` | `ManualOrder` | existing function |
| `GridConvertEpubToPdf` | `Convert` | existing function |
| `GridTagApply` | `TagApply` | existing function |
| `GridTagView` | `TagView` | existing function |
| `GridRotateCw` | `Rotate` | extracted |
| `GridRotateCcw` | `Rotate` | extracted |
| `GridComparePin` | `Compare` | existing function |
| `GridExportSelection` | `Export` | existing function |
| `grid_combine_selection` | `Combine` | existing function |
| `grid_flipbook` | `Flipbook` | existing function |
| `grid_combine_reopen` | `CombineReopen` | existing function |
| `GridAdjustSlot1` | `Adjust` | extracted |
| `GridAdjustSlot2` | `Adjust` | extracted |
| `GridAdjustSlot3` | `Adjust` | extracted |
| `GridAdjustSlot4` | `Adjust` | extracted |
| `GridAdjustSlot5` | `Adjust` | extracted |
| `GridAdjustSlot6` | `Adjust` | extracted |
| `GridAdjustSlot7` | `Adjust` | extracted |
| `GridAdjustSlot8` | `Adjust` | extracted |
| `GridAdjustSlot9` | `Adjust` | extracted |
| `GridAdjustSlot10` | `Adjust` | extracted |
| `GridClearAdjust` | `ClearAdjust` | extracted |
| `GridApplyErase1` | `Erase` | existing function |
| `GridApplyErase2` | `Erase` | existing function |
| `GridApplyConceal1` | `Conceal` | existing function |
| `GridApplyConceal2` | `Conceal` | existing function |
| `GridDeleteEraseMask` | `DeleteErase` | existing function |
| `GridDeleteConcealMask` | `DeleteConceal` | existing function |
| `ToggleAlwaysOnTop` | `AlwaysOnTop` | existing function |
| `ToggleOtherMediaPlayback` | `SharedMedia` | existing function |
| `ViewCvdSimToggle` | `Cvd` | existing function |
| `ViewCvdSimCycle` | `Cvd` | existing function |
| `ViewCvdSimProtan` | `Cvd` | existing function |
| `ViewCvdSimDeutan` | `Cvd` | existing function |
| `ViewCvdSimTritan` | `Cvd` | existing function |
| `ViewCvdSimAchromat` | `Cvd` | existing function |
| `ClearVideoMediaMemory` | `ClearPosition` | existing function |
| `ClearBookResumePositions` | `ClearPosition` | existing function |
| `RatingItem1` | `Existing` | existing function |
| `RatingItem2` | `Existing` | existing function |
| `RatingItem3` | `Existing` | existing function |
| `RatingItem4` | `Existing` | existing function |
| `RatingItem5` | `Existing` | existing function |
| `RatingItemClear` | `Existing` | existing function |
| `RatingItemStepUp` | `Existing` | existing function |
| `RatingItemStepDown` | `Existing` | existing function |
| `RatingContainer1` | `Existing` | existing function |
| `RatingContainer2` | `Existing` | existing function |
| `RatingContainer3` | `Existing` | existing function |
| `RatingContainer4` | `Existing` | existing function |
| `RatingContainer5` | `Existing` | existing function |
| `RatingContainerClear` | `Existing` | existing function |
| `RatingContainerStepUp` | `Existing` | existing function |
| `RatingContainerStepDown` | `Existing` | existing function |
| `RatingBookPreferred1` | `Existing` | existing function |
| `RatingBookPreferred2` | `Existing` | existing function |
| `RatingBookPreferred3` | `Existing` | existing function |
| `RatingBookPreferred4` | `Existing` | existing function |
| `RatingBookPreferred5` | `Existing` | existing function |
| `RatingBookPreferredClear` | `Existing` | existing function |
| `RatingBookPreferredStepUp` | `Existing` | existing function |
| `RatingBookPreferredStepDown` | `Existing` | existing function |
| `UndoLastAction` | `Undo` | extracted |
| `HelpShowContextShortcuts` | `Help` | existing function |
| `ToggleDetachedViewerMode` | `DetachedMode` | existing function |

D3 の追加11キーは全て既存 ID に canonical 化するため、この表の Key(..) 本体の集合・件数は変わらない。一覧7・画像4・動画3の対応は設計書 §19 と keymap-spec.md に記録。公開 Press 操作の総数は712。

現行の公開 Press 操作の総数は725 (§1.1377)。
