# A4 Video Key action inventory

The source-derived Video/Press/user-facing inventory has 83 actions after per-screen
canonicalization. `assigned_video_inventory_uses_actual_screen_canonical_results`
independently enumerates the actual Rust table for all assignment inputs and checks
these rows. Tests are written, not executed.

Video audio mode uses the EguiMusic column. Native shells use native admission;
rotation, frame-step, video adjustment, seek strip and other video-only operations
remain rejected in music. An audio-file audio-mode assignment is rejected by VideoFile
while the physical key is consumed without switching (same observable no-op).
The native Undo key has no dispatcher branch and is rejected.

Native target accounting: 63 operations use execution parts moved from native key
branches (38 ordinary operations, 24 ratings, one panel operation), 18 call existing
entries directly (six CVD, ten adjustment slots, two frozen list-order operations),
one opens help through the new presenter command, and one has no native key body.
Egui extracts five body families (perf, Anime4K, scale, track, projection); other
rows use existing entries or explicitly reject a surface that has no key body.

Video routes are Connected, including Video's location route. The A3 temporary
Video-closed expectation is updated by the design owner's explicit decision;
page overview and the six inherited edit routes remain closed to Key actions.
NEW_ASSIGNMENT_SCREENS stays empty. Public ingress comparison tests are written,
not executed. Undo retains MusicOnly: native video has no key branch and the UI
says it is unavailable in video, so the assignment rejects egui video too even
though its physical handler can reach handle_meta_undo_keys (design decision).

| Operation | Native body | Egui video body | Music / video audio mode body |
| --- | --- | --- | --- |
| `ToggleAlwaysOnTop` | toggle_always_on_top | toggle_always_on_top | toggle_always_on_top |
| `ViewCvdSimToggle` | execute_cvd_sim_action | execute_cvd_sim_action | execute_cvd_sim_action |
| `ViewCvdSimCycle` | execute_cvd_sim_action | execute_cvd_sim_action | execute_cvd_sim_action |
| `ViewCvdSimProtan` | execute_cvd_sim_action | execute_cvd_sim_action | execute_cvd_sim_action |
| `ViewCvdSimDeutan` | execute_cvd_sim_action | execute_cvd_sim_action | execute_cvd_sim_action |
| `ViewCvdSimTritan` | execute_cvd_sim_action | execute_cvd_sim_action | execute_cvd_sim_action |
| `ViewCvdSimAchromat` | execute_cvd_sim_action | execute_cvd_sim_action | execute_cvd_sim_action |
| `ClearVideoMediaMemory` | execute_saved_position_clear | execute_saved_position_clear | execute_saved_position_clear |
| `ClearBookResumePositions` | execute_saved_position_clear | execute_saved_position_clear | execute_saved_position_clear |
| `RatingItem1` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit |
| `RatingItem2` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit |
| `RatingItem3` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit |
| `RatingItem4` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit |
| `RatingItem5` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit |
| `RatingItemClear` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit |
| `RatingItemStepUp` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit |
| `RatingItemStepDown` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit |
| `RatingContainer1` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit |
| `RatingContainer2` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit |
| `RatingContainer3` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit |
| `RatingContainer4` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit |
| `RatingContainer5` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit |
| `RatingContainerClear` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit |
| `RatingContainerStepUp` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit |
| `RatingContainerStepDown` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit |
| `RatingBookPreferred1` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit |
| `RatingBookPreferred2` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit |
| `RatingBookPreferred3` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit |
| `RatingBookPreferred4` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit |
| `RatingBookPreferred5` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit |
| `RatingBookPreferredClear` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit |
| `RatingBookPreferredStepUp` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit |
| `RatingBookPreferredStepDown` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit |
| `UndoLastAction` | Rejected (no native key branch) | Rejected (MusicOnly conflicts with egui key reachability) | edit_history_key_permit / execute_meta_history_action |
| `HelpShowContextShortcuts` | OpenShortcutHelp / can_open_shortcut_help | open_image_shortcuts_help | open_image_shortcuts_help |
| `VideoSeekStart` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) |
| `VideoFrameStepBack` | execute_native_video_resolved_action | player.step_frame | Rejected (video only) |
| `VideoFrameStepForward` | execute_native_video_resolved_action | player.step_frame | Rejected (video only) |
| `VideoVolumeUp` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) |
| `VideoVolumeDown` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) |
| `VideoNextFile` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) |
| `VideoPrevFile` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) |
| `VideoAudioEffectsToggle` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) |
| `VideoAbRepeat` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) |
| `VideoAbRepeatSetStart` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) |
| `VideoAbRepeatSetEnd` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) |
| `VideoAbRepeatClear` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) |
| `VideoSpeedUp` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) |
| `VideoSpeedDown` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) |
| `VideoSpeedReset` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) |
| `VideoSpeedCycle` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) |
| `VideoRotateCw` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | Rejected (video only) |
| `VideoRotateCcw` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | Rejected (video only) |
| `VideoPerfOverlay` | execute_native_video_resolved_action | apply_egui_video_extra_key | Rejected (video only) |
| `VideoSeekStripCycle` | execute_native_video_resolved_action | apply_video_seek_strip_action / sync_native_video_seek_strip | Rejected (video only) |
| `VideoSeekStripToggle` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | Rejected (video only) |
| `VideoSeekStripNone` | execute_native_video_resolved_action | apply_video_seek_strip_action / sync_native_video_seek_strip | Rejected (video only) |
| `VideoSeekStripThumbnails` | execute_native_video_resolved_action | apply_video_seek_strip_action / sync_native_video_seek_strip | Rejected (video only) |
| `VideoSeekStripWaveform` | execute_native_video_resolved_action | apply_video_seek_strip_action / sync_native_video_seek_strip | Rejected (video only) |
| `VideoScaleFilterNext` | execute_native_video_resolved_action | apply_egui_video_extra_key | Rejected (video only) |
| `VideoAnime4kRemeasure` | execute_native_video_resolved_action | apply_egui_video_extra_key | Rejected (video only) |
| `VideoAdjustSlot1` | dispatch_video_adjust_slot_key | dispatch_video_adjust_slot_key | Rejected (video only) |
| `VideoAdjustSlot2` | dispatch_video_adjust_slot_key | dispatch_video_adjust_slot_key | Rejected (video only) |
| `VideoAdjustSlot3` | dispatch_video_adjust_slot_key | dispatch_video_adjust_slot_key | Rejected (video only) |
| `VideoAdjustSlot4` | dispatch_video_adjust_slot_key | dispatch_video_adjust_slot_key | Rejected (video only) |
| `VideoAdjustSlot5` | dispatch_video_adjust_slot_key | dispatch_video_adjust_slot_key | Rejected (video only) |
| `VideoAdjustSlot6` | dispatch_video_adjust_slot_key | dispatch_video_adjust_slot_key | Rejected (video only) |
| `VideoAdjustSlot7` | dispatch_video_adjust_slot_key | dispatch_video_adjust_slot_key | Rejected (video only) |
| `VideoAdjustSlot8` | dispatch_video_adjust_slot_key | dispatch_video_adjust_slot_key | Rejected (video only) |
| `VideoAdjustSlot9` | dispatch_video_adjust_slot_key | dispatch_video_adjust_slot_key | Rejected (video only) |
| `VideoAdjustSlot10` | dispatch_video_adjust_slot_key | dispatch_video_adjust_slot_key | Rejected (video only) |
| `VideoToggleAudioMode` | execute_native_video_resolved_action | toggle_video_audio_mode | toggle_video_audio_mode (video audio mode); Rejected (audio file) |
| `VideoNextAudioTrack` | execute_native_video_resolved_action | apply_egui_video_next_audio_track | apply_egui_video_next_audio_track |
| `FsToggleMetadata` | execute_native_video_metadata_key | Rejected (native owns panel) | apply_fullscreen_shared_key_action |
| `FsBackToList` | execute_native_video_resolved_action | apply_fullscreen_shared_key_action | apply_fullscreen_shared_key_action |
| `FsDisplayMirrorToggle` | execute_native_video_resolved_action | apply_assigned_image_key_body | Rejected (video only) |
| `FsJumpFirst` | execute_native_video_resolved_action | apply_fullscreen_shared_key_action | apply_fullscreen_shared_key_action |
| `FsJumpLast` | execute_native_video_resolved_action | apply_fullscreen_shared_key_action | apply_fullscreen_shared_key_action |
| `FsListOrderPrev` | handle_fullscreen_list_order_nav_context | apply_fullscreen_shared_key_action | apply_fullscreen_shared_key_action |
| `FsListOrderNext` | handle_fullscreen_list_order_nav_context | apply_fullscreen_shared_key_action | apply_fullscreen_shared_key_action |
| `FsPanorama` | execute_native_video_resolved_action | toggle_native_video_display_mode_for_input | Rejected (video only) |
| `FsPanoramaProjection` | execute_native_video_resolved_action | apply_egui_video_projection_key | Rejected (video only) |
| `VideoPlayPause` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) |

## Written tests (not executed)

`src/assigned_route/input_assignment_a4.rs`:

- `assigned_video_inventory_uses_actual_screen_canonical_results`

`src/app/assigned_video_action_tests.rs`:

- `assigned_native_representative_resolved_effects_match_physical_keys`
- `assigned_native_repeat_policy_matches_physical_branch_admission`
- `assigned_native_video_table_has_no_unknown_resolved_body`
- `assigned_native_presenter_text_and_modal_owners_reject_before_effects`
- `assigned_native_normalize_and_music_vst_admission_matches_key_owner`
- `assigned_native_detached_close_owner_is_returned_once_for_the_mounted_window`
- `assigned_native_audio_vst_toggle_exits_the_same_shell_as_key`
- `assigned_native_tile_play_failure_is_rejected_without_a_second_execution`
- `assigned_native_public_mouse_browser_middle_ring_gesture_pad_effects_match_keys`
- `assigned_native_public_browser_repeats_match_native_key_policy`
- `assigned_native_public_table_effects_and_requests_match_keys_without_seek_hold`
- `assigned_native_public_text_modal_tile_and_inherited_overview_do_not_leak`
- `assigned_native_public_browser_close_returns_the_mounted_owner_once`
- `assigned_native_public_preparation_transition_and_terminal_close_admission`
- `assigned_native_source_swap_origin_events_do_not_mutate_replacement`
- `assigned_native_public_music_vst_keeps_existing_pointer_and_browser_ingress_closed`
- `assigned_native_public_video_audio_vst_toggle_uses_existing_exception`

`src/ui_fullscreen/assigned_video_action_tests.rs`:

- `assigned_video_egui_table_never_returns_unknown_for_any_surface`
- `assigned_video_egui_common_effects_match_first_key_and_have_observable_effect`
- `assigned_video_music_rejects_video_only_tools_and_preserves_no_repeat_policy`
- `assigned_video_egui_text_ime_modal_and_normalize_matrix_matches_key_handler`
- `assigned_video_music_browser_repeats_share_context_with_first_press`
- `assigned_video_mode_identity_expires_without_index_or_path_change`
- `assigned_video_body_inventory_is_checked_before_runtime_owner_rejection`
- `assigned_video_public_keyboard_buttons_browser_middle_ring_gesture_and_pad_match_table_effects`
- `assigned_video_public_pad_and_pointer_representatives_have_positive_effects_once`
- `assigned_video_overview_and_edit_inheritance_cannot_execute_public_key_assignments`
- `assigned_video_public_browser_repeat_uses_one_context_and_surface_policy`
- `assigned_video_egui_right_drag_defers_video_to_the_native_owner`
- `assigned_video_public_pad_navigation_and_close_match_the_finished_key_owner`

`src/video/native_presenter/left_panel_lock_tests.rs`:

- `assigned_video_help_opens_without_toggling_and_uses_presenter_admission`

