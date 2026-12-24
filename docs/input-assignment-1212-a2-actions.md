# A2 grid Key action inventory

Source: `action_screens` Grid arms minus explicit `canonical` legacy-ID arms (2026-12-24).
All 149 rows are user-facing Press actions. Runtime coverage is independently enumerated by
`assigned_grid_table_has_no_unknown_execution_body`, using the actual `canonical` function for all inputs.
This source expansion was generated without building or executing Rust.

Runtime: `assigned_route::runtime_action_allowed` checks Key execution + Connected,
without consulting NEW_ASSIGNMENT_SCREENS; legacy validity methods remain unchanged.
The settings/shared readers still remove Key values for closed screens.

Coverage added (not executed): all table actions through Back/Forward/Middle,
mouse ring recognition, pad X-direction release and gesture recognition. Admission-only
handler comparisons cover ordinary input, Browser repeat, StackRefresh and tree focus;
effects are compared separately for representative operations, with checked/no-checked
and selected/no-selection cases. DirectNavigationScan/ViewOrderRefreshScan conditional
stack/manual-order admission uses the same predicate as the keyboard.
F12/main-viewer blocking has a separate key-phase versus producer comparison.
The admission capture stops before bodies: it does not prove every operation's effect,
real HWND focus, desktop input, or every asynchronous refresh owner combination.

| KeyAction | Body family | Shared body |
| --- | --- | --- |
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
| `GridCombineSelection` | `Combine` | existing function |
| `GridFlipbook` | `Flipbook` | existing function |
| `GridCombineReopen` | `CombineReopen` | existing function |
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
