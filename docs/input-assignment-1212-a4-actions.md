# A4 Video Key action inventory

The source-derived Video/Press/user-facing inventory has 98 actions after per-screen
canonicalization. `assigned_video_inventory_uses_actual_screen_canonical_results`
independently enumerates the actual Rust table for all assignment inputs and checks
these rows. Tests are written, not executed.

Video audio mode uses the EguiMusic column. Native shells use native admission;
rotation, frame-step, video adjustment, seek strip and other video-only operations
remain rejected in music. An audio-file audio-mode assignment is rejected by VideoFile
while the physical key is consumed without switching (same observable no-op).
The native Undo key has no dispatcher branch and is rejected.

Original A4 native target accounting: 70 operations use execution parts moved from native key
branches (45 ordinary operations, 24 ratings, one panel operation), 18 call existing
entries directly (six CVD, ten adjustment slots, two frozen list-order operations),
one opens help through the new presenter command, one has no native key body, and
one D2 operation calls the shared menu target and dispatcher.
The two fine playback speed actions added in §1.1438 C use the existing speed dispatcher.
Egui extracts four body families (perf, Anime4K, scale, track); other
rows use existing entries or explicitly reject a surface that has no key body.

Video routes are Connected, including Video's location route. The A3 temporary
Video-closed expectation is updated by the design owner's explicit decision;
page overview and the six inherited edit routes remain closed to Key actions.
NEW_ASSIGNMENT_SCREENS stays empty. Public ingress comparison tests are written,
not executed. Undo retains MusicOnly: native video has no key branch and the UI
says it is unavailable in video, so the assignment rejects egui video too even
though its physical handler can reach handle_meta_undo_keys (design decision).

| Operation | Native body | Egui video body | Music / video audio mode body | Egui video / music conditions |
| --- | --- | --- | --- | --- |
| `FsOpenFolderInExplorer` | execute_d2_key_action | execute_d2_key_action | execute_d2_key_action | Common owner; no context menu or media editor/modal; no-repeat (D2) |
| `ToggleAlwaysOnTop` | toggle_always_on_top | toggle_always_on_top | toggle_always_on_top | Common owner; before music editor gate; no-repeat |
| `ToggleOtherMediaPlayback` | toggle_other_media_playback | toggle_other_media_playback | toggle_other_media_playback | Common owner; rejected by music editors and modals; no-repeat |
| `ViewCvdSimToggle` | execute_cvd_sim_action | execute_cvd_sim_action | execute_cvd_sim_action | Common owner; before music editor gate; no-repeat |
| `ViewCvdSimCycle` | execute_cvd_sim_action | execute_cvd_sim_action | execute_cvd_sim_action | Common owner; before music editor gate; no-repeat |
| `ViewCvdSimProtan` | execute_cvd_sim_action | execute_cvd_sim_action | execute_cvd_sim_action | Common owner; before music editor gate; no-repeat |
| `ViewCvdSimDeutan` | execute_cvd_sim_action | execute_cvd_sim_action | execute_cvd_sim_action | Common owner; before music editor gate; no-repeat |
| `ViewCvdSimTritan` | execute_cvd_sim_action | execute_cvd_sim_action | execute_cvd_sim_action | Common owner; before music editor gate; no-repeat |
| `ViewCvdSimAchromat` | execute_cvd_sim_action | execute_cvd_sim_action | execute_cvd_sim_action | Common owner; before music editor gate; no-repeat |
| `ClearVideoMediaMemory` | execute_saved_position_clear | execute_saved_position_clear | execute_saved_position_clear | Common owner; before music editor gate; no-repeat |
| `ClearBookResumePositions` | execute_saved_position_clear | execute_saved_position_clear | execute_saved_position_clear | Common owner; before music editor gate; no-repeat |
| `RatingItem1` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit | Common owner |
| `RatingItem2` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit | Common owner |
| `RatingItem3` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit | Common owner |
| `RatingItem4` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit | Common owner |
| `RatingItem5` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit | Common owner |
| `RatingItemClear` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit | Common owner |
| `RatingItemStepUp` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit | Common owner |
| `RatingItemStepDown` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit | Common owner |
| `RatingContainer1` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit | Common owner |
| `RatingContainer2` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit | Common owner |
| `RatingContainer3` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit | Common owner |
| `RatingContainer4` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit | Common owner |
| `RatingContainer5` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit | Common owner |
| `RatingContainerClear` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit | Common owner |
| `RatingContainerStepUp` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit | Common owner |
| `RatingContainerStepDown` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit | Common owner |
| `RatingBookPreferred1` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit | Common owner |
| `RatingBookPreferred2` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit | Common owner |
| `RatingBookPreferred3` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit | Common owner |
| `RatingBookPreferred4` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit | Common owner |
| `RatingBookPreferred5` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit | Common owner |
| `RatingBookPreferredClear` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit | Common owner |
| `RatingBookPreferredStepUp` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit | Common owner |
| `RatingBookPreferredStepDown` | execute_native_video_rating_key | apply_fullscreen_shared_rating_edit | apply_fullscreen_shared_rating_edit | Common owner |
| `UndoLastAction` | Rejected (no native key branch) | Rejected (MusicOnly conflicts with egui key reachability) | edit_history_key_permit / execute_meta_history_action | MusicOnly; edit_history_key_permit (FocusedUi exception) |
| `HelpShowContextShortcuts` | OpenShortcutHelp / can_open_shortcut_help | open_image_shortcuts_help | open_image_shortcuts_help | Common owner; !music editor, !context menu; no-repeat |
| `VideoSeekStart` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) | Common owner; video: !context menu; music: !wants, !bookmark modal, !normalize, !editor |
| `VideoFrameStepBack` | execute_native_video_resolved_action | player.step_frame | Rejected (video only) | Video only; common owner, !context menu |
| `VideoFrameStepForward` | execute_native_video_resolved_action | player.step_frame | Rejected (video only) | Video only; common owner, !context menu |
| `VideoFrameJumpBackSmall` | execute_native_video_resolved_action | step_video_frames / player.step_frames | Rejected (video only) | Video only; common owner, !context menu |
| `VideoFrameJumpForwardSmall` | execute_native_video_resolved_action | step_video_frames / player.step_frames | Rejected (video only) | Video only; common owner, !context menu |
| `VideoFrameJumpBackMedium` | execute_native_video_resolved_action | step_video_frames / player.step_frames | Rejected (video only) | Video only; common owner, !context menu |
| `VideoFrameJumpForwardMedium` | execute_native_video_resolved_action | step_video_frames / player.step_frames | Rejected (video only) | Video only; common owner, !context menu |
| `VideoFrameJumpBackLarge` | execute_native_video_resolved_action | step_video_frames / player.step_frames | Rejected (video only) | Video only; common owner, !context menu |
| `VideoFrameJumpForwardLarge` | execute_native_video_resolved_action | step_video_frames / player.step_frames | Rejected (video only) | Video only; common owner, !context menu |
| `VideoVolumeUp` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) | Common owner; video: !context menu; music: !wants, !bookmark modal, !normalize, !editor |
| `VideoVolumeDown` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) | Common owner; video: !context menu; music: !wants, !bookmark modal, !normalize, !editor |
| `VideoNextFile` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) | Common owner; !front menu, !music editor; shared music normalize-navigation exception |
| `VideoPrevFile` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) | Common owner; !front menu, !music editor; shared music normalize-navigation exception |
| `VideoAudioEffectsToggle` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) | Common owner; video: !context menu; music: !wants, !bookmark modal, !normalize, !editor; no-repeat |
| `VideoNormalizeToggle` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) | Same owner as FX; !normalize modal; no-repeat |
| `VideoPartVolumeToggle` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) | Same owner as Norm; preparation off only; no-repeat |
| `VideoAbRepeat` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) | Common owner; video: !context menu; music: !wants, !bookmark modal, !normalize, !editor; no-repeat |
| `VideoAbRepeatSetStart` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) | Common owner; video: !context menu; music: !wants, !bookmark modal, !normalize, !editor; no-repeat |
| `VideoAbRepeatSetEnd` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) | Common owner; video: !context menu; music: !wants, !bookmark modal, !normalize, !editor; no-repeat |
| `VideoAbRepeatClear` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) | Common owner; video: !context menu; music: !wants, !bookmark modal, !normalize, !editor; no-repeat |
| `VideoSpeedUp` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) | !context menu, !wants, !normalize, !hidden presenter; music also !VST; no-repeat |
| `VideoSpeedDown` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) | !context menu, !wants, !normalize, !hidden presenter; music also !VST; no-repeat |
| `VideoSpeedFineUp` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) | !context menu, !wants, !normalize, !hidden presenter; music also !VST; no-repeat |
| `VideoSpeedFineDown` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) | !context menu, !wants, !normalize, !hidden presenter; music also !VST; no-repeat |
| `VideoSpeedReset` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) | !context menu, !wants, !normalize, !hidden presenter; music also !VST; no-repeat |
| `VideoSpeedCycle` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) | !context menu, !wants, !normalize, !hidden presenter; music also !VST; no-repeat |
| `VideoRotateCw` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | Rejected (video only) | Video only; !context menu, !wants, !normalize, !hidden presenter; no-repeat |
| `VideoRotateCcw` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | Rejected (video only) | Video only; !context menu, !wants, !normalize, !hidden presenter; no-repeat |
| `VideoPerfOverlay` | execute_native_video_resolved_action | apply_egui_video_extra_key | Rejected (video only) | Video only; common owner, !context menu |
| `VideoSeekStripCycle` | execute_native_video_resolved_action | apply_video_seek_strip_action / sync_native_video_seek_strip | Rejected (video only) | Video only; common owner, !context menu |
| `VideoSeekStripToggle` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | Rejected (video only) | Video only; common owner, !context menu |
| `VideoSeekStripNone` | execute_native_video_resolved_action | apply_video_seek_strip_action / sync_native_video_seek_strip | Rejected (video only) | Video only; common owner, !context menu |
| `VideoSeekStripThumbnails` | execute_native_video_resolved_action | apply_video_seek_strip_action / sync_native_video_seek_strip | Rejected (video only) | Video only; common owner, !context menu |
| `VideoSeekStripWaveform` | execute_native_video_resolved_action | apply_video_seek_strip_action / sync_native_video_seek_strip | Rejected (video only) | Video only; common owner, !context menu |
| `VideoTimelineRangeNarrower` | apply_video_timeline_range_action | apply_video_timeline_range_action | step_music_timeline_row_secs | Always; common owner; no-repeat; music: !text/IME, !modal, !context menu, !bookmark, !normalize; video: owning open window range, !VST |
| `VideoTimelineRangeWider` | apply_video_timeline_range_action | apply_video_timeline_range_action | step_music_timeline_row_secs | Always; common owner; no-repeat; music: !text/IME, !modal, !context menu, !bookmark, !normalize; video: owning open window range, !VST |
| `VideoScaleFilterNext` | execute_native_video_resolved_action | apply_egui_video_extra_key | Rejected (video only) | Video only; common owner, !context menu |
| `VideoAnime4kRemeasure` | execute_native_video_resolved_action | apply_egui_video_extra_key | Rejected (video only) | Video only; common owner, !context menu |
| `VideoAdjustSlot1` | dispatch_video_adjust_slot_key | dispatch_video_adjust_slot_key | Rejected (video only) | Video only; !context menu, !wants, !normalize, !hidden presenter; no-repeat |
| `VideoAdjustSlot2` | dispatch_video_adjust_slot_key | dispatch_video_adjust_slot_key | Rejected (video only) | Video only; !context menu, !wants, !normalize, !hidden presenter; no-repeat |
| `VideoAdjustSlot3` | dispatch_video_adjust_slot_key | dispatch_video_adjust_slot_key | Rejected (video only) | Video only; !context menu, !wants, !normalize, !hidden presenter; no-repeat |
| `VideoAdjustSlot4` | dispatch_video_adjust_slot_key | dispatch_video_adjust_slot_key | Rejected (video only) | Video only; !context menu, !wants, !normalize, !hidden presenter; no-repeat |
| `VideoAdjustSlot5` | dispatch_video_adjust_slot_key | dispatch_video_adjust_slot_key | Rejected (video only) | Video only; !context menu, !wants, !normalize, !hidden presenter; no-repeat |
| `VideoAdjustSlot6` | dispatch_video_adjust_slot_key | dispatch_video_adjust_slot_key | Rejected (video only) | Video only; !context menu, !wants, !normalize, !hidden presenter; no-repeat |
| `VideoAdjustSlot7` | dispatch_video_adjust_slot_key | dispatch_video_adjust_slot_key | Rejected (video only) | Video only; !context menu, !wants, !normalize, !hidden presenter; no-repeat |
| `VideoAdjustSlot8` | dispatch_video_adjust_slot_key | dispatch_video_adjust_slot_key | Rejected (video only) | Video only; !context menu, !wants, !normalize, !hidden presenter; no-repeat |
| `VideoAdjustSlot9` | dispatch_video_adjust_slot_key | dispatch_video_adjust_slot_key | Rejected (video only) | Video only; !context menu, !wants, !normalize, !hidden presenter; no-repeat |
| `VideoAdjustSlot10` | dispatch_video_adjust_slot_key | dispatch_video_adjust_slot_key | Rejected (video only) | Video only; !context menu, !wants, !normalize, !hidden presenter; no-repeat |
| `VideoToggleAudioMode` | execute_native_video_resolved_action | toggle_video_audio_mode | toggle_video_audio_mode (video audio mode); Rejected (audio file) | !context menu, !wants, !normalize; no-repeat; VideoFile (reject audio file) |
| `VideoNextAudioTrack` | execute_native_video_resolved_action | apply_egui_video_next_audio_track | apply_egui_video_next_audio_track | !context menu, !wants, !normalize; no-repeat |
| `FsToggleMetadata` | execute_native_video_metadata_key | Rejected (native owns panel) | apply_fullscreen_shared_key_action | EguiSidePanelOwner (music only); no-repeat |
| `FsBackToList` | execute_native_video_resolved_action | apply_fullscreen_shared_key_action | apply_fullscreen_shared_key_action | Common owner; !music editor; front menu allowed |
| `FsDisplayMirrorToggle` | execute_native_video_resolved_action | apply_assigned_image_key_body | Rejected (video only) | Video only; !wants, !context menu; no-repeat |
| `FsJumpFirst` | execute_native_video_resolved_action | apply_fullscreen_shared_key_action | apply_fullscreen_shared_key_action | Common owner; !front menu, !music editor |
| `FsJumpLast` | execute_native_video_resolved_action | apply_fullscreen_shared_key_action | apply_fullscreen_shared_key_action | Common owner; !front menu, !music editor |
| `FsListOrderPrev` | handle_fullscreen_list_order_nav_context | apply_fullscreen_shared_key_action | apply_fullscreen_shared_key_action | Common owner; !front menu, !music editor |
| `FsListOrderNext` | handle_fullscreen_list_order_nav_context | apply_fullscreen_shared_key_action | apply_fullscreen_shared_key_action | Common owner; !front menu, !music editor |
| `FsPanorama` | execute_native_video_resolved_action | toggle_native_video_display_mode_for_input | Rejected (video only) | Video only; !context menu, !wants, !normalize; no-repeat; reject image fallback |
| `FsPanoramaProjection` | execute_native_video_resolved_action | is_panorama_mode_active / apply_image_projection_key | Rejected (video only) | Video only; common owner, active panorama; repeat allowed; physical image projection body |
| `FsResetView` | execute_native_video_resolved_action / reset_fs_view_for_input | reset_fs_view_for_input | Rejected (video only) | Video only; !context menu, !wants, !normalize; no-repeat; nothing to reset is a no-op |
| `VideoPlayPause` | execute_native_video_resolved_action | execute_video_key_action (EguiVideo) | execute_video_key_action (EguiMusic) | Common owner; video: !context menu; music: !wants, !bookmark modal, !normalize, !editor |

Common owner means the existing keymap owner and IME predicates, rather than a
blanket popup/text rule. `wants` is the physical handler's wants-keyboard predicate.
VideoPlayPause uses the ordinary contextual row: egui video adds no generic wants
gate; music retains its wants/bookmark/editor/modal checks. Native uses its
presenter snapshot, preferring the owning pending output during source replacement.

AssignedSurface is fixed once at ingress (Image / EguiVideo / Music / NativeVideo).
Draw-owned requests compare the current surface and light identity immediately
before execution; a changed surface is logged and discarded, never reclassified.
Native window and pending-drain ingress explicitly own NativeVideo. Wrappers that
discard draw requests execute viewer Key actions BeforeRender.

Image and Video LegacyLocation are Connected. Opened-screen mouse validation,
persistence and runtime use the same route table; closed-screen legacy behavior is
unchanged. Browser A6/A7 retain the 48c24aa2c navigation-only wrapper for legacy IDs.
None of the 97 canonical Key actions returns DetachedCloseOwner; the separate
legacy close ID remains the responsibility of browse-nav-bundle.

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
- `assigned_native_public_legacy_browser_close_keeps_navigation_only_result`
- `assigned_native_public_preparation_transition_and_terminal_close_admission`
- `assigned_native_source_swap_pending_drain_uses_native_surface_and_snapshot`
- `assigned_native_public_music_vst_keeps_existing_pointer_and_browser_ingress_closed`
- `assigned_native_public_video_audio_vst_toggle_uses_existing_exception`

`src/ui_fullscreen/assigned_video_action_tests.rs`:

- `assigned_video_egui_table_never_returns_unknown_for_any_surface`
- `assigned_video_egui_common_effects_match_first_key_and_have_observable_effect`
- `assigned_video_music_rejects_video_only_tools_and_preserves_no_repeat_policy`
- `assigned_video_egui_text_ime_modal_front_menu_and_normalize_matrix_matches_key_handler`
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


Additional review regressions (written, not executed):

- `assigned_viewer_surface_is_fixed_and_queued_surface_changes_are_discarded`
- `assigned_opened_viewer_location_buttons_retain_and_produce_navigation_requests`
- `assigned_native_pending_drain_key_and_browser_use_same_source_and_target`
- `assigned_native_help_request_is_observed_for_each_public_entry_and_vst_shell`
- `assigned_native_rejected_body_preserves_hud_activity_request`
- `assigned_native_canonical_table_never_returns_detached_close_owner`
- `assigned_video_egui_projection_browser_repeat_uses_the_physical_image_body`
- `assigned_video_context_menu_rejects_panorama_without_image_fallthrough`
- `assigned_video_window_mode_is_no_repeat_on_both_egui_surfaces`

- `assigned_native_browser_ingress_overrides_hidden_presenter_once_and_restores_surface`

D3 の追加11キーは全て既存 ID に canonical 化するため、この表の Key(..) 本体の集合・件数は変わらない。一覧7・画像4・動画3の対応は設計書 §19 と keymap-spec.md に記録。公開 Press 操作の総数は712。

§1.1297 source inventory (tests not executed in this implementation session): public Press 715;
Video canonical Key rows 93; Settings fields 579. Export wire 205 / anchors 78 / MCP rows 265 unchanged.
`VideoSeekStripWaveform` occurrences audited: enum/ALL_ACTIONS, category, ini name,
label, context, trigger, default chords, Video screen classification, search navigation inventory,
native resolution/dispatch/body and egui body are paired with the new range actions.
The five `VIDEO_SEEK_STRIP_ACTIONS`, requested-view reducer and reopen-span contract
remain display-mode operations; range actions use their own executor. VideoOnly condition,
its explicit expected list and egui_video_only_key intentionally exclude range actions, because
music receives them. Existing physical egui mode consumer keeps the five-action list; the new
no-repeat consumer calls the same executor as assignments. Script permissions and RingActionId
remain unchanged. 音楽の行長読み出しと印の row_secs は同じ Settings getter を使う。

現行の公開 Press 操作の総数は725 (§1.1377)。
