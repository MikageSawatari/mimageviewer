# D1 r4・C r3 対応（試験未実行）

基準 HEAD `108dae176`。レビュー全文と実コードを確認した。製品側は指定された test-only 関数の可視性以外、変更していない。

| 指摘 | 変更場所・検査 |
| --- | --- |
| A P1 | `native_video.rs` の `dispatch_native_video_key_event` を `pub(crate)` に変更。`cfg(all(test, windows))` は維持 |
| A P2 タイル | `tile_handler_part` を結果比較へ変更。6操作×egui/native の12組を維持し、速度・音声モード・再生要求 (intent)・音量・回転・★とタイルカーソルを比較。音声モードへ移る操作とタイルからの再生は既存本体がタイルを閉じる結果も検査。6分割 |
| 全操作比較 | `query_inventory_part` の期待値から製品の `action_screens` 呼び出しを撤去。問い合わせのみの操作と理由を test 内の固定表へ明記し、それ以外は問い合わせと受付の一致を要求。動画での FsZoomMode の参照は画像ズームのラッチを畳むためで、受付ではないことも表へ追加 |
| A P2 スライダー | `slider_part` で Win32 edge を `set_test_frame` に実際に用意し、pressed/down と Win32 edge の成立を検査してから比較。共通時刻 helper により描画した前フレームから時刻を進める |
| B P2 Tab 解放 | `pointer_frame` と他の pass を共通の時刻 helper へ。押下・Undo・継続・解放が別時刻となり、Tab 解放を再処理できる準備に変更 |
| B P2 TextEditState | 製品は変更しない。`assigned_pad_live_text_focus_changes_and_retirement_need_no_owner_record` の TextEdit とボタンに別の明示的 ID を設定。同じ自動 ID の種類を入れ替える製品の具体例は見つからなかった |
| B P3 | `assigned_c2b_after_canvas_home_end_end_the_old_page` は3件へ増やした後に page identity を再構築。F12 編集／close fixture の差し替えも再構築。A2/A4 の直接 items 置換 fixture にも同じ準備を補完。A3 ready は既に再構築済み |

独立した分類表の検査:

- 既存 `assigned_image_inventory_uses_actual_screen_canonical_results` が A3 文書の184操作と照合する。
- A4 文書に記載された名前の検査は実コードに見つからなかったため、`assigned_video_inventory_uses_actual_screen_canonical_results` を追加し、A4 文書の83操作と集合を照合する。製品の分類が変わって文書とずれたら失敗する。
- D1 の問い合わせ比較はこの分類表の照合とは別に行い、製品の分類関数を期待値に使わない。

時刻の共通 helper は `lib.rs` の cfg(test) `test_ui` の `run_1212_pass`・`run_1212_ui`・`begin_1212_pass`（すべて cfg(test)）。明示された時刻は維持し、None の場合だけ直前の egui 入力時刻から 1/60 秒進める。新しい製品状態や待ちはない。C1 親 fixture、D1、C2b と関連 A2〜A4 の試験を横断して適用した。

画像一覧の準備は、C1 の96件への更新・親 configure、C2b ready／F12／Home-End、D1 route fixture、A3 ready、A4 native ready／sibling、A2 の直接置換を確認した。C1 の configure と A3 ready は既に index を再構築していた。D1 の媒体種別・パス差し替えにも再構築を補った。空の fixture から直接 items を設定する場合も同様に準備する。

型・引数・可視性・cfg は静的に確認した。コンパイル・試験・60秒以内の計測・実機は未実施。`cargo fmt` は1回実行し、rustfmt が試験内2箇所の行末空白を残して終了1となった。その空白は手で除去し、再実行はしていない。修正後の `git diff --check` は終了0。新しい ACCEPT の判定は受けていない。

## Audit 4: reviewed tests (all parts of each in_parts group)

- `src/ui_fullscreen/arrow_owner.rs`
  - `arrow_owner_1212_candidates (all parts)`
  - `arrow_owner_1212_image_rotation_page_and_scrub_beat_fixed_navigation (all parts)`
  - `arrow_owner_1212_slider_focus_from_previous_pass_keeps_value_page_rotation_and_undo (all parts)`
  - `arrow_owner_1212_egui_video_audio_mode_and_music_volume_replace_seek (all parts)`
  - `arrow_owner_1212_state_conditions_have_both_outcomes_and_hold_ignores_owner`
  - `arrow_owner_1212_real_modal_blocks_rotation_and_fixed_navigation (all parts)`
  - `arrow_owner_1212_exit_share_still_uses_raw_reserved_conflicts`
  - `arrow_owner_1212_shift_and_rtl_fixed_results_match_without_an_owner (all parts)`
  - `arrow_owner_1212_receivers (all parts)`
  - `arrow_owner_1212_absent_and_shifted_edges_do_not_query_owners`
  - `arrow_owner_1212_animation_hold_uses_key_admission`
  - `arrow_owner_1212_close_suppression_uses_key_admission`
  - `arrow_owner_1212_egui_undo_reaches_real_history_handler_before_seek`
  - `arrow_owner_1212_music_non_receivers_retain_the_fixed_seek (all parts)`
  - `arrow_owner_1212_continuous_binding_and_fixed_down_are_exclusive (all parts)`
  - `arrow_owner_1212_overview_input_owners_are_checked_only_for_real_input (all parts)`
  - `arrow_owner_1212_audio_file_toggle_has_a_receiver_and_no_repeat_fallthrough`
  - `arrow_owner_1212_no_repeat_claims_repeats_on_arrows_and_other_keys (all parts)`
  - `arrow_owner_1212_egui_tile_cursor_keeps_priority_over_late_volume`
  - `arrow_owner_1212_tile_priority_matches_each_handler_order (all parts)`
  - `arrow_owner_1212_all_classifications_match_physical_queries (all parts)`
  - `arrow_owner_1212_vst_volume_and_audio_page_receivers (all parts)`
  - `arrow_owner_1212_close_stage_and_physical_hold (all parts)`
  - `arrow_owner_1212_edit_nudges_keep_priority (all parts)`
  - `arrow_owner_1212_overview_preserves_its_own_arrows (all parts)`
  - `arrow_owner_1212_audio_help_uses_the_same_six_receivers`

- `src/ui_fullscreen/assigned_edit_action_tests.rs`
  - `assigned_c2b_all_table_actions_match_initial_key_across_six_inputs_parts (all parts)`
  - `assigned_c2b_table_covers_63_editor_press_actions`
  - `assigned_c2b_stale_surface_text_ime_and_modal_are_rejected_parts (all parts)`
  - `assigned_c2b_absent_none_explicit_gesture_two_levels_and_closed_gate`
  - `assigned_c2b_polygon_vertex_undo_and_drawing_keep_keyboard_history_boundaries`
  - `assigned_c2b_local_polygon_press_before_own_gesture_in_same_or_separate_pass`
  - `assigned_c2b_detached_editor_only_changes_the_foreground_mask_and_history`
  - `assigned_c2b_three_strokes_undo_once_per_mouse_press_without_page_navigation`
  - `assigned_c2b_recognized_gesture_does_not_follow_a_different_editor`
  - `assigned_c2b_focused_button_undo_matches_keys_through_browser_and_xbutton`
  - `assigned_c2b_none_and_rejected_navigation_keep_physical_key_processing`
  - `assigned_c2b_navigation_returns_location_and_ends_old_frame`
  - `assigned_c2b_front_surfaces_reject_background_editor_key`
  - `assigned_c2b_closed_editor_origin_never_falls_back_to_erase_common_route`
  - `assigned_c2b_brush_preview_repeat_parts (all parts)`
  - `assigned_c2b_crop_and_sns_execute_during_real_handle_drag_match_keys`
  - `assigned_c2b_sns_rotation_refusal_matches_keys_without_export`
  - `assigned_c2b_detached_close_result_rejoins_existing_close_dispatch`
  - `assigned_c2b_executed_undo_and_independent_physical_key_both_run`
  - `assigned_c2b_text_finish_respects_open_editor_dialog_then_commits_once`
  - `assigned_c2b_after_canvas_home_end_end_the_old_page`

- `src/app/gamepad_input/overview_viewer_chrome_tests/assigned_c1.rs`
  - `assigned_c1_document_matches_route_table`
  - `assigned_c1_all_actions_all_entries_match_initial_key_and_have_an_effect_parts (all parts)`
  - `assigned_c1_owner_and_browser_repeat_follow_overview_keys_parts (all parts)`
  - `assigned_c1_absent_none_explicit_and_closed_fields_agree_with_guides`
  - `assigned_c1_gesture_none_match_shadows_only_that_pattern`
  - `assigned_c1_closed_and_unavailable_actions_never_reach_background_image`
  - `assigned_c1_mounted_window_changes_only_its_own_overview`
  - `assigned_c1_front_menu_and_seek_strip_match_the_key_receivers_parts (all parts)`
  - `assigned_c1_xbutton_and_browser_same_pass_coalesce_with_forward_precedence`
  - `assigned_added_screens_browser_root_then_viewer_preserves_or_discards_at_receiver`
  - `assigned_c1_owner_resolution_retains_origin_and_drops_closed_overview_command`
  - `assigned_c1_parked_owner_screen_is_read_without_mounting`
  - `assigned_c1_navigation_repeat_has_a_positive_acceptance_path`
  - `assigned_c1_duplicate_rows_keep_their_ids_and_legacy_key_is_not_none`
  - `assigned_c1_edge_noop_is_an_executed_outcome_without_rejection_log`
  - `assigned_pad_target_owner_parts (all parts)`
  - `assigned_edit_guide_and_result_share_own_unavailability_but_keep_common_labels`
  - `assigned_pad_live_text_focus_changes_and_retirement_need_no_owner_record`

- `src/ui_fullscreen/assigned_image_action_tests.rs`
  - `assigned_image_inventory_uses_actual_screen_canonical_results`
  - `assigned_image_table_has_no_unknown_execution_body`
  - `assigned_image_after_delivery_effects_match_physical_key_handler (all parts)`
  - `assigned_image_text_ime_modal_edit_and_overview_reject_all_image_keys (all parts)`
  - `assigned_image_same_pass_inputs_do_not_repeat_or_replace_earlier_navigation`
  - `assigned_image_recognition_identity_expires_before_owner_execution`
  - `assigned_image_representatives_have_observable_page_value_and_target_effects`
  - `assigned_image_browser_repeats_match_event_based_keys_in_the_same_context (all parts)`
  - `assigned_image_browser_page_repeats_are_logical_held_deliveries`
  - `assigned_image_depth_admission_and_effects_match_the_key_handler (all parts)`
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
  - `assigned_viewer_frame_and_continuation_alone_block_every_later_key_body`
  - `assigned_image_partner_only_changes_invalidate_adjustment_without_mutating_identity_queries`
  - `assigned_video_and_music_identity_contains_only_the_single_display_unit`
  - `assigned_viewer_surface_is_fixed_and_queued_surface_changes_are_discarded`

- `src/ui_fullscreen/assigned_video_action_tests.rs`
  - `assigned_video_egui_table_never_returns_unknown_for_any_surface`
  - `assigned_video_egui_common_effects_match_first_key_and_have_observable_effect`
  - `assigned_video_music_rejects_video_only_tools_and_preserves_no_repeat_policy`
  - `assigned_video_egui_text_ime_modal_front_menu_and_normalize_matrix_matches_key_handler (all parts)`
  - `assigned_video_music_browser_repeats_share_context_with_first_press`
  - `assigned_video_mode_identity_expires_without_index_or_path_change`
  - `assigned_video_body_inventory_is_checked_before_runtime_owner_rejection`
  - `assigned_video_audio_mode_enter_changes_state_and_reports_rebase (all parts)`
  - `assigned_video_audio_mode_exit_reports_rebase`
  - `assigned_video_public_keyboard_buttons_browser_middle_ring_gesture_and_pad_match_table_effects (all parts)`
  - `assigned_video_public_pad_and_pointer_representatives_have_positive_effects_once`
  - `assigned_video_overview_and_edit_inheritance_cannot_execute_public_key_assignments`
  - `assigned_video_public_browser_repeat_uses_one_context_and_surface_policy`
  - `assigned_video_egui_right_drag_defers_video_to_the_native_owner`
  - `assigned_video_public_pad_navigation_and_close_match_the_finished_key_owner`
  - `assigned_video_egui_projection_browser_repeat_uses_the_physical_image_body`
  - `assigned_video_context_menu_rejects_panorama_without_image_fallthrough`
  - `assigned_video_window_mode_is_no_repeat_on_both_egui_surfaces`
  - `assigned_video_inventory_uses_actual_screen_canonical_results`

- `src/app/assigned_video_action_tests.rs`
  - `assigned_native_audio_mode_enter_from_key_and_assignment (all parts)`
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
  - `assigned_native_public_table_effects_and_requests_match_keys_without_seek_hold (all parts)`
  - `assigned_native_public_text_modal_tile_and_inherited_overview_do_not_leak`
  - `assigned_native_public_legacy_browser_close_keeps_navigation_only_result`
  - `assigned_native_public_preparation_transition_and_terminal_close_admission`
  - `assigned_native_source_swap_pending_drain_uses_native_surface_and_snapshot`
  - `assigned_native_pending_drain_key_and_browser_use_same_source_and_target`
  - `assigned_native_public_music_vst_keeps_existing_pointer_and_browser_ingress_closed`
  - `assigned_native_public_video_audio_vst_toggle_uses_existing_exception`
  - `assigned_native_help_request_is_observed_for_each_public_entry_and_vst_shell`
  - `assigned_native_rejected_body_preserves_hud_activity_request`
  - `assigned_native_canonical_table_never_returns_detached_close_owner`
  - `assigned_native_browser_ingress_overrides_hidden_presenter_once_and_restores_surface`

- `src/app/assigned_action_tests.rs`
  - `assigned_grid_table_has_no_unknown_execution_body`
  - `assigned_grid_key_handler_parity_for_selection_files_search_and_dialogs (all parts)`
  - `assigned_grid_text_ime_modal_ownership_rejects_only_key_actions`
  - `assigned_grid_browser_repeat_matches_key_no_repeat_policy`
  - `assigned_grid_refresh_conditional_admission_matches_keyboard`
  - `assigned_grid_closed_reader_removes_key_before_dispatch`
  - `assigned_grid_help_opens_and_noncanonical_script_is_rejected`
  - `assigned_grid_refresh_handler_matches_ring_execution`
  - `assigned_grid_bookmark_delete_resolves_the_same_targets`
  - `assigned_grid_after_delivery_admission_matches_handlers (all parts)`
  - `assigned_grid_runtime_admission_keeps_other_screens_disconnected_and_names_keys`
  - `assigned_grid_main_viewer_admission_matches_key_phase_including_f12`
  - `assigned_runtime_legacy_checks_are_unchanged`
  - `assigned_grid_inventory_uses_screen_canonical_results`
  - `assigned_grid_real_entry_boundaries_preserve_delivery_rules`
  - `assigned_grid_undo_focused_ui_and_rejected_bodies`
  - `assigned_grid_everything_refusal_preserves_notice_and_owner_gate`
  - `assigned_grid_retained_modal_owner_blocks_undo_and_everything`
  - `assigned_grid_empty_projection_and_external_player_refusal_propagate`
  - `assigned_grid_manual_order_unavailable_is_rejected`

- `src/app/assigned_image_window_tests.rs`
  - `assigned_image_real_keyboard_mouse_browser_middle_ring_gesture_and_pad_entries`
  - `assigned_image_root_keyboard_and_before_render_assignment_finish_one_navigation`
  - `arrow_owner_1212_root_real_modal_blocks_rotation_and_fixed_page_turn`
  - `assigned_image_parked_command_executes_once_only_in_its_validated_mounted_window`
  - `assigned_image_closed_parked_window_discards_its_recognized_command`

- `src/app/gamepad_input.rs`: shared `fixture`, `configure_page_count`, `frame_with_viewer_area`, `gamepad_frame`; all `overview_viewer_chrome_tests` callers now use advancing pass time.
- `src/ui_fullscreen/in_page_scroll/handler_tests.rs`: `arrow_owner_1212_scroll_handler_owns_down_instead_of_fixed_page_turn`; shared `run_in_viewport` now advances time for seed/draw/input passes.
- `src/ui_dialogs/context_shortcuts.rs`: `arrow_owner_1212_default_image_and_egui_video_fixed_rows_stay_grouped`; `assert_default_heading` now advances time between the image/video draws. `arrow_owner_1212_default_help_uses_pre_d1_arrow_text` / `arrow_owner_1212_help_uses_actual_image_state` do not run multiple input passes.
- `src/keymap.rs`: `arrow_owner_1212_gate_accepts_only_unconsumed_same_viewport_win32_arrows` uses one pass, with the Win32 edge staged by `set_test_frame_for_viewport`; no repeated None-time pass.
- `src/app/native_video.rs`: all `arrow_owner_1212_native_tests` use direct native event dispatch; no repeating RawInput passes.
  - `arrow_owner_1212_native_volume_and_repeat_priority_do_not_fall_into_seek (all parts)`
  - `arrow_owner_1212_native_rating_repeat_keeps_priority_over_volume_and_seek (all parts)`
  - `arrow_owner_1212_native_default_help_rows_and_tile_priority_are_preserved`
  - `arrow_owner_1212_native_collection_resolution_checks_the_mounted_index`
  - `arrow_owner_1212_native_tile_cursor_keeps_priority_over_late_volume`
- `src/video/native_presenter/left_panel_lock_tests.rs`: `arrow_owner_1212_native_fixed_help_heading_is_unchanged` uses existing `render_logical_once`, whose RawInput supplies elapsed time. No change needed.

## Audit 6: reviewed item-list / source replacements (including shared fixtures)

- `src/ui_fullscreen/arrow_owner.rs`
  - `route_fixture`
  - `media_volume_part`

- `src/ui_fullscreen/assigned_edit_action_tests.rs`
  - `ready`
  - `assigned_c2b_detached_editor_only_changes_the_foreground_mask_and_history`
  - `assigned_c2b_detached_close_result_rejoins_existing_close_dispatch`
  - `assigned_c2b_after_canvas_home_end_end_the_old_page`

- `src/app/gamepad_input/overview_viewer_chrome_tests/assigned_c1.rs`
  - `assigned_pad_key_uses_target_owner_and_repaints_fullscreen_and_f12`

- `src/ui_fullscreen/assigned_image_action_tests.rs`
  - `ready`
  - `assigned_image_identity_is_bounded_to_the_current_page_and_configuration`
  - `assigned_viewer_frame_and_continuation_alone_block_every_later_key_body`
  - `assigned_image_partner_only_changes_invalidate_adjustment_without_mutating_identity_queries`
  - `assigned_video_and_music_identity_contains_only_the_single_display_unit`
  - `assigned_viewer_surface_is_fixed_and_queued_surface_changes_are_discarded`

- `src/ui_fullscreen/assigned_video_action_tests.rs`
  - `fixture`
  - `assigned_video_overview_and_edit_inheritance_cannot_execute_public_key_assignments`

- `src/app/assigned_video_action_tests.rs`
  - `ready`
  - `assigned_native_public_text_modal_tile_and_inherited_overview_do_not_leak`
  - `assigned_native_public_legacy_browser_close_keeps_navigation_only_result`

- `src/app/assigned_action_tests.rs`
  - `assigned_grid_bookmark_delete_resolves_the_same_targets`
  - `grid_after_delivery_admission`
  - `assigned_grid_main_viewer_admission_matches_key_phase_including_f12`
  - `assigned_grid_real_entry_boundaries_preserve_delivery_rules`
  - `assigned_grid_empty_projection_and_external_player_refusal_propagate`

- `src/app/assigned_image_window_tests.rs`
  - `configure`

- `src/ui_dialogs/context_shortcuts.rs`
  - `arrow_owner_1212_default_image_and_egui_video_fixed_rows_stay_grouped`

- `src/app/gamepad_input.rs`: `configure_page_count` (C1's 96-page setup), already rebuilds the index; `c1_prepare` increments items_generation before calling it.
- Shared one-page F12 `configure` and direct A2/A4 replacements now rebuild the index. A3 `ready` and C2b `ready` already did; their deliberate page-identity invalidation assertions remain intact.
