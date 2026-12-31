# A3 image Key action inventory

`image_keys()` enumerates user-facing Press actions from `action_screens` and the
actual Image `canonical` result. Existing aliases are excluded only when that
alias executes on Image; the presence of a canonical match arm is insufficient.
`assigned_image_inventory_uses_actual_screen_canonical_results` checks this document.
The source-derived inventory contains 194 operations: 155 use existing bodies;
39 use extracted bodies (22 extracted families, with shared geometry/admission helpers).
The authoritative Rust enumeration and tests have been written, not executed.

`run_assigned_action` receives Image inputs. BeforeRender uses the existing
fullscreen finisher; DrawOwned widens the existing script-slot path and its
pass-local additional-slot storage. Every assigned input keeps its recognition
lightweight identity (destination, generation, current index/key, configuration,
and the at-most-two displayed pages with index/key and left/right roles). Queries
at recognition and execution are pure (`&self`); no whole-item snapshot is taken.
Scripts alone retain the one-script-per-pass rule. No input survives the owning pass.
Every later Key uses `fs_frame_navigation_accepted`, including inherited frame and
continuation acceptance. This also applies to A4 video/music inputs.
The existing prefix resolver and per-feature predicates are shared with keys;
script allowlist/eligibility remains at the script entry. The old shared body returns Unknown for assignment-only actions; only the assignment entry uses the extended body. Animation playback is
rejected for stills. Video is connected by A4; overview and inherited edit Key inputs remain closed.
`NEW_ASSIGNMENT_SCREENS` remains empty; settings/candidates are not opened.

| KeyAction ini name | Body | Implementation |
| --- | --- | --- |
| `FsCopyEditBundle` | `execute_d2_key_action` | existing menu dispatcher (D2) |
| `FsPasteEditBundle` | `execute_d2_key_action` | existing menu dispatcher (D2) |
| `ToggleAlwaysOnTop` | `toggle_always_on_top` | existing |
| `ToggleOtherMediaPlayback` | `toggle_other_media_playback` | existing |
| `ViewCvdSimToggle` | `execute_cvd_sim_action` | existing |
| `ViewCvdSimCycle` | `execute_cvd_sim_action` | existing |
| `ViewCvdSimProtan` | `execute_cvd_sim_action` | existing |
| `ViewCvdSimDeutan` | `execute_cvd_sim_action` | existing |
| `ViewCvdSimTritan` | `execute_cvd_sim_action` | existing |
| `ViewCvdSimAchromat` | `execute_cvd_sim_action` | existing |
| `ClearVideoMediaMemory` | `execute_saved_position_clear` | existing |
| `ClearBookResumePositions` | `execute_saved_position_clear` | existing |
| `RatingItem1` | `apply_fullscreen_shared_rating_edit` | existing |
| `RatingItem2` | `apply_fullscreen_shared_rating_edit` | existing |
| `RatingItem3` | `apply_fullscreen_shared_rating_edit` | existing |
| `RatingItem4` | `apply_fullscreen_shared_rating_edit` | existing |
| `RatingItem5` | `apply_fullscreen_shared_rating_edit` | existing |
| `RatingItemClear` | `apply_fullscreen_shared_rating_edit` | existing |
| `RatingItemStepUp` | `apply_fullscreen_shared_rating_edit` | existing |
| `RatingItemStepDown` | `apply_fullscreen_shared_rating_edit` | existing |
| `RatingContainer1` | `apply_fullscreen_shared_rating_edit` | existing |
| `RatingContainer2` | `apply_fullscreen_shared_rating_edit` | existing |
| `RatingContainer3` | `apply_fullscreen_shared_rating_edit` | existing |
| `RatingContainer4` | `apply_fullscreen_shared_rating_edit` | existing |
| `RatingContainer5` | `apply_fullscreen_shared_rating_edit` | existing |
| `RatingContainerClear` | `apply_fullscreen_shared_rating_edit` | existing |
| `RatingContainerStepUp` | `apply_fullscreen_shared_rating_edit` | existing |
| `RatingContainerStepDown` | `apply_fullscreen_shared_rating_edit` | existing |
| `RatingBookPreferred1` | `apply_fullscreen_shared_rating_edit` | existing |
| `RatingBookPreferred2` | `apply_fullscreen_shared_rating_edit` | existing |
| `RatingBookPreferred3` | `apply_fullscreen_shared_rating_edit` | existing |
| `RatingBookPreferred4` | `apply_fullscreen_shared_rating_edit` | existing |
| `RatingBookPreferred5` | `apply_fullscreen_shared_rating_edit` | existing |
| `RatingBookPreferredClear` | `apply_fullscreen_shared_rating_edit` | existing |
| `RatingBookPreferredStepUp` | `apply_fullscreen_shared_rating_edit` | existing |
| `RatingBookPreferredStepDown` | `apply_fullscreen_shared_rating_edit` | existing |
| `UndoLastAction` | `execute_meta_history_action` | existing |
| `HelpShowContextShortcuts` | `open_image_shortcuts_help` | extracted |
| `FsSiblingPrevLast` | `apply_fullscreen_shared_key_action (existing branch)` | existing |
| `FsListOrderPrevLast` | `apply_fullscreen_shared_key_action (existing branch)` | existing |
| `FsPagePrev` | `apply_fullscreen_shared_key_action (existing branch)` | existing |
| `FsPageNext` | `apply_fullscreen_shared_key_action (existing branch)` | existing |
| `FsFixedJumpPrev` | `apply_image_fixed_jump_no_rtl_key` | extracted |
| `FsFixedJumpNext` | `apply_image_fixed_jump_no_rtl_key` | extracted |
| `FsFixedJumpPrevNoRtl` | `apply_image_fixed_jump_no_rtl_key` | extracted |
| `FsFixedJumpNextNoRtl` | `apply_image_fixed_jump_no_rtl_key` | extracted |
| `FsPageJumpBackSmall` | `apply_fullscreen_shared_key_action` | shared page jump |
| `FsPageJumpForwardSmall` | `apply_fullscreen_shared_key_action` | shared page jump |
| `FsPageJumpBackMedium` | `apply_fullscreen_shared_key_action` | shared page jump |
| `FsPageJumpForwardMedium` | `apply_fullscreen_shared_key_action` | shared page jump |
| `FsPageJumpBackLarge` | `apply_fullscreen_shared_key_action` | shared page jump |
| `FsPageJumpForwardLarge` | `apply_fullscreen_shared_key_action` | shared page jump |
| `FsStackJumpPrev` | `apply_image_stack_jump_with` | extracted |
| `FsStackJumpNext` | `apply_image_stack_jump_with` | extracted |
| `FsContinuousScrollForward` | `scroll_vertical_reading_by / image_continuous_page_step` | existing |
| `FsContinuousScrollBack` | `scroll_vertical_reading_by / image_continuous_page_step` | existing |
| `FsTogglePageAfterCoverAlone` | `apply_image_after_cover_key` | extracted |
| `FsToggleLastPageAlone` | `apply_image_last_alone_key` | extracted |
| `FsSeekStripToggle` | `toggle_still_seek_strip_visible` | existing |
| `FsSpaceCheck` | `apply_image_check_key` | extracted |
| `FsRefBoardPlaceImage` | `execute_copy_key_action` | existing |
| `FsCopyExif` | `copy_current_exif_to_clipboard` | existing |
| `FsCompareCycle` | `toggle_compare_pinned_view` | existing |
| `FsCompareWipe` | `toggle_compare_wipe_mode` | existing |
| `FsCompareDiff` | `toggle_compare_diff_mode` | existing |
| `FsImageAnalysis` | `apply_image_analysis_key` | extracted |
| `FsDepthParallax` | `toggle_depth_parallax` | existing |
| `FsFisheyeIn` | `apply_image_fisheye_key` | extracted |
| `FsFisheyeOut` | `apply_image_fisheye_key` | extracted |
| `FsPlaneTiltReset` | `reset_plane_tilt` | existing |
| `FsNavigatorToggle` | `set_fullscreen_navigator_visible` | existing |
| `FsPageTurnAnimationToggle` | `toggle_page_turn_animation` | existing |
| `FsLoupeLockToggle` | `apply_image_analysis_grid_key / toggle_fs_loupe_lock` | extracted |
| `FsEraseMode` | `apply_image_erase_key` | extracted |
| `FsLocalAdjustMode` | `apply_image_local_adjust_key` | extracted |
| `FsConcealMode` | `apply_image_conceal_key` | extracted |
| `FsTextMode` | `apply_image_text_key` | extracted |
| `FsSnsSplitMode` | `apply_image_sns_split_key` | extracted |
| `FsBookBookmark` | `add_current_book_bookmark` | existing |
| `FsSpreadSingle` | `apply_fullscreen_shared_spread_actions` | existing |
| `FsViewSpread` | `apply_fullscreen_shared_spread_actions` | existing |
| `FsViewLandscapeSplit` | `apply_fullscreen_shared_spread_actions` | existing |
| `FsSpreadLtr` | `apply_fullscreen_shared_spread_actions` | existing |
| `FsSpreadLtrCover` | `apply_fullscreen_shared_spread_actions` | existing |
| `FsSpreadRtl` | `apply_fullscreen_shared_spread_actions` | existing |
| `FsSpreadRtlCover` | `apply_fullscreen_shared_spread_actions` | existing |
| `FsSpreadSplitLtr` | `apply_fullscreen_shared_spread_actions` | existing |
| `FsSpreadSplitRtl` | `apply_fullscreen_shared_spread_actions` | existing |
| `FsReadingFlowCycle` | `apply_image_reading_flow_key` | extracted |
| `FsReadingDirectionToggle` | `set_reading_direction_for_fullscreen` | existing |
| `FsZoomIn` | `apply_fs_key_zoom_step` | existing |
| `FsZoomOut` | `apply_fs_key_zoom_step` | existing |
| `FsPageNScrollNext` | `apply_fs_page_scroll_key` | existing |
| `FsPageNScrollPrev` | `apply_fs_page_scroll_key` | existing |
| `FsPageScrollUp` | `apply_fs_page_scroll_key` | existing |
| `FsPageScrollDown` | `apply_fs_page_scroll_key` | existing |
| `FsPageScrollLeft` | `apply_fs_page_scroll_key` | existing |
| `FsPageScrollRight` | `apply_fs_page_scroll_key` | existing |
| `FsPageScrollOrTurnNext` | `fs_page_scroll_or_turn_key (press kind)` | existing |
| `FsPageScrollOrTurnPrev` | `fs_page_scroll_or_turn_key (press kind)` | existing |
| `FsAiModelNext` | `apply_image_ai_cycle_key` | extracted |
| `FsAiModelPrev` | `apply_image_ai_cycle_key` | extracted |
| `FsAiModelReset` | `reset_fullscreen_ai_models` | existing |
| `FsMangaScopeCycle` | `apply_manga_key_action` | existing |
| `FsMangaScaleCycle` | `apply_manga_key_action` | existing |
| `FsAiModelAuto` | `apply_fullscreen_ai_model_selection` | existing |
| `FsAiModelRealEsrganX4Plus` | `apply_fullscreen_ai_model_selection` | existing |
| `FsAiModelRealEsrganAnime6B` | `apply_fullscreen_ai_model_selection` | existing |
| `FsAiModelRealCugan4x` | `apply_fullscreen_ai_model_selection` | existing |
| `FsAiModelNmkdSiax4x` | `apply_fullscreen_ai_model_selection` | existing |
| `FsAiModelRealEsrGeneralV3` | `apply_fullscreen_ai_model_selection` | existing |
| `FsDenoiseCycle` | `apply_image_denoise_key` | extracted |
| `FsPostFilterNext` | `apply_image_filter_cycle_key` | extracted |
| `FsPostFilterPrev` | `apply_image_filter_cycle_key` | extracted |
| `FsPostFilterReset` | `apply_image_filter_cycle_key` | extracted |
| `FsPostFilterNearest` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterUpscaleSharp` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterUpscaleAnime` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterUpscalePixelArt` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterCrtSimple` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterCrtFull` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterCrtArcade` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterDither1bit` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterGameBoy` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterPc98` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterGameGear` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterFamicom` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterMegaDrive` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterMsx2Plus` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterSfc` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterComboFamicomCrt` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterComboPc98Crt` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterComboMsx2PlusCrt` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterComboMegaDriveCrt` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterComboSfcCrt` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterSepia` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterMonoNeutral` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterMonoCool` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterMonoWarm` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterWarmTone` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterCoolTone` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterTealOrange` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterKodakPortra` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterFujiVelvia` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterBleachBypass` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterCrossProcess` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterVintage` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterFilmGrain` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterVignette` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterLightLeak` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterSoftFocus` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterHalftone` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterOilPaint` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterSketch` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterPseudoColor4` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterPseudoColorSkin` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsPostFilterSharpen` | `apply_fullscreen_post_filter_selection / apply_fullscreen_colorize_selection` | existing |
| `FsAdjustSlot1` | `apply_slot_to_shortcut_pages` | existing |
| `FsAdjustSlot2` | `apply_slot_to_shortcut_pages` | existing |
| `FsAdjustSlot3` | `apply_slot_to_shortcut_pages` | existing |
| `FsAdjustSlot4` | `apply_slot_to_shortcut_pages` | existing |
| `FsAdjustSlot5` | `apply_slot_to_shortcut_pages` | existing |
| `FsAdjustSlot6` | `apply_slot_to_shortcut_pages` | existing |
| `FsAdjustSlot7` | `apply_slot_to_shortcut_pages` | existing |
| `FsAdjustSlot8` | `apply_slot_to_shortcut_pages` | existing |
| `FsAdjustSlot9` | `apply_slot_to_shortcut_pages` | existing |
| `FsAdjustSlot10` | `apply_slot_to_shortcut_pages` | existing |
| `FsAdjustSlotDefault1` | `apply_image_default_slot_key` | extracted |
| `FsAdjustSlotDefault2` | `apply_image_default_slot_key` | extracted |
| `FsAdjustSlotDefault3` | `apply_image_default_slot_key` | extracted |
| `FsAdjustSlotDefault4` | `apply_image_default_slot_key` | extracted |
| `FsAdjustSlotDefault5` | `apply_image_default_slot_key` | extracted |
| `FsAdjustSlotDefault6` | `apply_image_default_slot_key` | extracted |
| `FsAdjustSlotDefault7` | `apply_image_default_slot_key` | extracted |
| `FsAdjustSlotDefault8` | `apply_image_default_slot_key` | extracted |
| `FsAdjustSlotDefault9` | `apply_image_default_slot_key` | extracted |
| `FsAdjustSlotDefault10` | `apply_image_default_slot_key` | extracted |
| `FsAdjustCopyGlobalDefaultToFavorite` | `apply_image_copy_default_key` | extracted |
| `FsClearAdjust` | `clear_shortcut_page_params` | existing |
| `FsApplyErase1` | `apply_slot_in_viewing_mode` | existing |
| `FsApplyErase2` | `apply_slot_in_viewing_mode` | existing |
| `FsApplyConceal1` | `apply_conceal_slot_in_viewing_mode` | existing |
| `FsApplyConceal2` | `apply_conceal_slot_in_viewing_mode` | existing |
| `FsDeleteEraseMask` | `delete_erase_mask_in_viewing_mode / delete_conceal_mask_in_viewing_mode` | existing |
| `FsDeleteConcealMask` | `delete_erase_mask_in_viewing_mode / delete_conceal_mask_in_viewing_mode` | existing |
| `FsBackToList` | `apply_fullscreen_shared_key_action (existing branch)` | existing |
| `FsDisplayMirrorToggle` | `toggle_display_mirror` | existing |
| `FsListOrderPrev` | `apply_fullscreen_shared_key_action (existing branch)` | existing |
| `FsListOrderNext` | `apply_fullscreen_shared_key_action (existing branch)` | existing |
| `FsPanorama` | `toggle_panorama_mode` | existing |
| `FsPanoramaProjection` | `apply_image_projection_key` | extracted |
| `FsResetView` | `reset_fs_view_for_input` | extracted |
| `VideoPlayPause` | `FsCacheEntry::toggle_animation` | existing |
| `FsExport` | `open_export_dialog_for_current` | existing |

Input attribution uses only `gamepad_operation_for_navigation(ctx)`: the existing
pad dispatch scope supplies its ID; mouse buttons, rings, gestures, Browser and
parked commands outside that scope use None. No raw-event matching or new records.
Repeats rejected by policy are dropped before capturing the assignment identity.
Popup admission uses the keymap owner helper and each operation's existing predicates.
Comparison failures are collected with action and entry names before failing.
`FsBackToList` remains available through front menus, as on the key path.
Erase reports continuous-reading unavailability before tool/animation admission;
the other editing actions retain their existing tool-first ordering.
Rejected pointer assignments keep the focused overflow panel open, preserving
the widget being edited; physical keys retain their earlier menu-dismissal prelude.
Slideshow settings focus remains terminal on both paths.
`FsPageNext` and `FsPagePrev` are Image Key targets. Their initial effects are
compared with the key handler, and Browser repeats are tested as logical held
deliveries separately from the keymap's OS-held/released-repeat tests. Production
repeat handling is unchanged. Scroll-or-turn retains its event-kind comparison.
Deferred-wheel rejection shows a warning only for scripts; assigned inputs only log.
The generic right-drag wrapper has only Grid/native-Video production callers;
Image uses the render-owner request path or the mounted parked before-render path.

## Written tests (not executed)

`src/ui_fullscreen/assigned_image_action_tests.rs`:

- `assigned_image_inventory_uses_actual_screen_canonical_results`
- `assigned_image_table_has_no_unknown_execution_body`
- `assigned_image_after_delivery_effects_match_physical_key_handler`
- `assigned_image_text_ime_modal_edit_and_overview_reject_all_image_keys`
- `assigned_image_same_pass_inputs_do_not_repeat_or_replace_earlier_navigation`
- `assigned_image_recognition_identity_expires_before_owner_execution`
- `assigned_image_representatives_have_observable_page_value_and_target_effects`
- `assigned_image_browser_repeats_match_event_based_keys_in_the_same_context`
- `assigned_image_browser_page_repeats_are_logical_held_deliveries`
- `assigned_image_depth_admission_and_effects_match_the_key_handler`
- `assigned_image_animation_play_pause_rejects_stills_and_toggles_only_its_page`
- `assigned_image_connection_includes_video_and_keeps_inherited_surfaces_closed`
- `assigned_image_scroll_or_turn_browser_repeat_does_not_turn_again_at_the_edge`
- `assigned_image_scripts_keep_their_duplicate_limit_without_limiting_key_inputs`
- `assigned_image_script_entry_does_not_execute_assignment_only_bodies`
- `assigned_image_prior_navigation_blocks_every_later_key_body`
- `assigned_image_popup_owner_admission_matches_key_for_zoom_and_mirror`
- `assigned_image_split_navigation_keeps_its_composition_through_final_dispatch`
- `assigned_image_identity_is_bounded_to_the_current_page_and_configuration`
- `assigned_image_rotation_spread_and_fit_popups_match_key_effects`
- `assigned_image_continuous_edit_notices_match_key_before_adjustment_and_animation_gates`
- `assigned_image_rejected_pointer_keeps_focused_overflow_panel`
- `assigned_image_deferred_wheel_rejection_logs_without_script_notice`

`src/app/assigned_image_window_tests.rs`:

- `assigned_image_real_keyboard_mouse_browser_middle_ring_gesture_and_pad_entries`
- `assigned_image_root_keyboard_and_before_render_assignment_finish_one_navigation`
- `assigned_image_parked_command_executes_once_only_in_its_validated_mounted_window`
- `assigned_image_closed_parked_window_discards_its_recognized_command`

`src/app/gamepad_input.rs`:

- `assigned_image_inputs_use_only_the_existing_pad_dispatch_identity`

A3 second-review regressions (written, not executed):

- `assigned_viewer_frame_and_continuation_alone_block_every_later_key_body`
- `assigned_image_partner_only_changes_invalidate_adjustment_without_mutating_identity_queries`
- `assigned_video_and_music_identity_contains_only_the_single_display_unit`

The scroll fixtures share `in_page_scroll::handler_tests::paint/seed` and assert
`fs_scroll_layout_matches(ctx)` immediately before their input.

D3 の追加11キーは全て既存 ID に canonical 化するため、この表の Key(..) 本体の集合・件数は変わらない。一覧7・画像4・動画3の対応は設計書 §19 と keymap-spec.md に記録。公開 Press 操作の総数は712。

現行の公開 Press 操作の総数は725 (§1.1377)。
