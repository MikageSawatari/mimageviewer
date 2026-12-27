# §1.1319 段4 (4a・4b とも関連テスト・画像は成功、実機は未確認)

## 画像後の11点の修正 (未検証)

- `screen/input_windows.rs`: 右ドラッグのボタンを実測して列幅を共用。窓にも表見出しを出し、線を見出しの下へ移す。
- `screen/settings_page.rs`: 無効時の一覧の説明を同じ高さで切り替え、普通の大きさの説明・警告、8ptの区切り、戻す範囲の列を追加。
  ホイールの部品は旧側から新側へ写し、見える小見出しだけ短くした。読み上げ名・値の持ち主・旧側は変えない。
- `screen/windows.rs`: 確認表の1列目は最長の名前の幅、上限は半分。既定の空キーは「なし」。
- 移行用の印は「キー」の件数に数えない。印だけ違う時も全体を戻す対象で、キーだけの戻しは上書きが無ければ無効。
  従来のキーのみの `overrides.clear()` と、全体の `OperationCustomizeBundle::defaults().apply_to()` の範囲を維持。
- `screen/tests_settings.rs`: 列の始まり・説明切替の高さ・ゲームパッド警告・戻す範囲の左端・確認表の名前と「なし」・移行印の扱いの5試験を追加。
  設計担当の `click!` と既存試験の検査は保持。ビルド・試験・画像生成は未実施。

## 旧試験の仕分け

この一覧はソース中のテスト関数・ケース名を列挙した4bの削除計画。実行結果や受入を示すものではない。「代わる」の行の細かな補助検査は4bの変更時に新側との差分を必ず照合する。今は1件も削除しない。

| 名前 | 仕分け | 理由・移植先 |
|---|---|---|
| src/keymap.rs:15654 `plane_tilt_reset_is_exposed_and_rebindable_through_operations_api` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/operation_customize_agent.rs:1417 `input_assignment_1212_edit_common_reverse_lookup` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/operation_customize_agent.rs:1450 `input_assignment_1212_ai_end_to_end` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/operation_customize_agent.rs:1501 `input_assignment_1212_open_gesture_structure_and_edit_common` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ring_shortcut.rs:4510 `eight_motion_gestures_roundtrip_and_legacy_four_motion_cleanup_is_local` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ring_shortcut.rs:5103 `settings_dialog_actions_round_trip_and_are_grid_only` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/settings_restore.rs:1679 `tools_menu_v411_generation_import_uses_shared_migration_without_changing_source` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/settings_restore.rs:1705 `load_operation_customize_extracts_three_fields_from_generation` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/settings_restore.rs:1735 `load_operation_customize_rejects_corrupted_generation_without_touching_main` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/settings_restore.rs:1759 `before_import_backup_is_valid_bundle_and_retention_is_bounded` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/settings_restore.rs:1971 `redesign_1319_backup_extraction_and_import_backup_use_the_same_boundary` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/settings_restore.rs:2030 `gesture_warning_counts_follow_destination_and_shape_in_files_and_backups` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_main_context_dialog_tests.rs:4 `section11018_toolbar_context_management_buttons_obey_dialog_admission` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/app/agent_operations_tests.rs:43 `agent_operations_commit_updates_effective_keys_saves_once_and_publishes_readable_undo` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/app/agent_operations_tests.rs:160 `agent_operations_refuse_permission_startup_all_drafts_modals_and_remote_without_changes` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/app/agent_operations_tests.rs:256 `agent_operations_reads_live_assignments_during_drafts_and_dialog_reopens_with_new_values` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/app/agent_operations_tests.rs:471 `agent_operations_oversized_before_after_and_conflicts_refuse_before_commit` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/app/agent_operations_tests.rs:606 `agent_operations_mouse_migration_prompt_commits_live_values_without_a_stale_draft` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/app/agent_settings_tests.rs:144 `preferences_operation_customize_primary_click_agent_set_settings_survives_ok` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/app/assigned_action_tests.rs:431 `assigned_grid_closed_reader_removes_key_before_dispatch` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/app/assigned_location_action_tests.rs:9 `assigned_opened_viewer_location_buttons_retain_and_produce_navigation_requests` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/assigned_route/input_assignment_1212.rs:404 `input_assignment_1212_v650_fixtures_and_old_reader` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/assigned_route/input_assignment_1212.rs:622 `input_assignment_1212_inherited_unavailable_messages` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/assigned_route/input_assignment_1212.rs:924 `input_assignment_1212_screens_reading_and_warning_compatibility` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/assigned_route/input_assignment_1212.rs:962 `input_assignment_1212_edit_common_and_alias_warnings` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/operation_customize_agent/tests.rs:434 `operations_keys_validate_trigger_shapes_names_and_array_limits` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/measured_footer.rs:187 `preferences_operations_smart_folder_and_board_settings_forty_passes` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences.rs:5741 `section1202_inline_operation_editor_reopens_inside_parent_and_receives_input` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences.rs:7757 `file_organize_destinations_input_validation` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/context_menu/dialog_entry_tests.rs:175 `section11018_fullscreen_fallback_rejects_settings_without_closing_viewer` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/context_menu/dialog_entry_tests.rs:209 `section11018_detached_context_settings_rejects_without_changing_owner` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/child_confirmation_tests.rs:168 `preferences_page_confirmations_block_parent_and_escape_preserves_dirty_draft` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/child_confirmation_tests.rs:196 `preferences_discard_children_restore_title_close_and_ok_without_applying` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/child_confirmation_tests.rs:283 `preferences_stacked_page_confirmations_escape_only_closes_top_child` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/child_confirmation_tests.rs:296 `preferences_child_combo_popup_survives_later_blocking_passes` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/child_confirmation_tests.rs:355 `preferences_page_confirmation_backdrops_light` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/child_confirmation_tests.rs:372 `operation_customize_always_reopens_on_the_first_tab` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/footer_state_tests.rs:82 `preferences_footer_changes_in_body_pass_through_real_window` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/footer_state_tests.rs:87 `operation_footer_changes_in_body_pass_through_real_window` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/footer_state_tests.rs:92 `operation_footer_measurement_is_read_only_and_reset_click_is_delivered_once` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/footer_state_tests.rs:165 `operation_footer_keeps_geometry_through_capture_cancel_errors_and_completion_at_all_sizes` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/footer_state_tests.rs:295 `operation_input_capture_cancel_is_a_visible_notice_and_rejection_remains_an_error` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize_commit_tests.rs:12 `seekbar_wheel_both_dialog_commits_publish_policy_to_open_video` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize_commit_tests.rs:74 `seekbar_wheel_edit_commit_and_cursor_effect_in_both_dialogs` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize_commit_tests.rs:144 `seekbar_wheel_pair_merges_independently_from_ring_and_normal_wheel` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize_commit_tests.rs:214 `seekbar_wheel_preferences_video_snapshot_dark` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize_commit_tests.rs:219 `seekbar_wheel_operation_behavior_snapshot_dark` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize_commit_tests.rs:225 `preferences_operation_customize_commit_covers_every_bundle_setting` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize_commit_tests.rs:285 `preferences_operation_customize_external_bundle_survives_untouched_ok` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize_commit_tests.rs:308 `preferences_operation_customize_external_bundle_closes_without_discard_prompt` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize_commit_tests.rs:323 `preferences_operation_customize_local_wheel_edit_keeps_external_ring_changes` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize_commit_tests.rs:343 `preferences_operation_customize_edited_groups_win_over_external_bundle` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize_commit_tests.rs:366 `preferences_operation_customize_gamepad_disabled_survives_ok` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize_commit_tests.rs:381 `preferences_operation_customize_primary_click_live_change_survives_ok` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize_commit_tests.rs:402 `preferences_operation_customize_primary_click_resolves_all_session_values` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/search_index.rs:2494 `index_entries_are_unique_valid_and_placed_in_pages` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/transfer.rs:440 `preferences_operation_customize_primary_click_import_survives_ok` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/transfer.rs:445 `preferences_operation_customize_primary_click_import_wins_after_live_changes` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/transfer.rs:482 `preferences_operation_customize_primary_click_import_survives_untouched_operation_ok` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/transfer.rs:498 `preferences_operation_customize_primary_click_import_closes_without_discard_prompt` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/transfer.rs:1090 `preferences_transfer_modal_preserves_operation_key_capture_and_resumes_after_close` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/transfer.rs:1515 `preferences_transfer_busy_background_menu_and_toolbar_pointer_handlers` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/by_operation.rs:1875 `screen_checkbox_keeps_key_draft_capture_messages_bindings_and_position` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:61 `stage10_operation_gesture_none_is_painted_once_only_when_both_sources_are_empty` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_input_redraw_moves_explicit_none_and_refuses_collisions`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:106 `stage10_candidate_filters_precede_the_uninterrupted_none_and_action_rows` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_input_action_pick_four_uses_cancel_and_commit`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:144 `stage10_key_assignment_text_columns_are_left_aligned_and_remove_is_small` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_key_capture_text_policy_and_peer_checkbox_are_transactional`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:213 `stage10_ring_overview_pairs_have_identical_painted_top_edges` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:238 `menu_names_and_legacy_favorite_name_find_current_command_rows` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:337 `d2_eight_new_actions_have_catalog_candidates_categories_and_one_owner` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:413 `arrow_owner_1212_editor_distinguishes_notice_from_conflict` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:504 `conflict_wording_and_details_use_screen_terms_without_duplicate_prefixes` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:540 `keyboard_overlap_summary_keeps_five_operation_rows_and_fixed_peer_name` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:619 `editor_assignment_guidance_uses_body_font_and_weak_color` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:805 `stage3_reason_menu_stays_before_the_virtual_candidates` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_input_action_pick_four_uses_cancel_and_commit`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:818 `stage3_recording_duplicates_use_the_added_screen_profile` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:853 `stage3_actual_recorder_accepts_eight_motions_and_reports_the_ninth` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:962 `fixed_editor_keeps_a_nonnegative_viewport_with_no_assignment_screens` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:981 `stage3_all_scenes_keep_the_real_dialog_width_at_three_sizes` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:985 `stage3_width_small` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:989 `stage3_width_200_percent` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:1045 `stage3_actual_ring_overview_switches_the_selected_direction` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:1074 `stage3_long_key_is_available_in_real_five_columns_and_editor` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_key_capture_text_policy_and_peer_checkbox_are_transactional`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:1127 `stage2_f_screen_restore_keeps_other_screens_and_edit_common` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:1180 `stage2_g_share_requires_clean_draft_and_closes_parent` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:1212 `stage2_h_empty_gestures_keep_screen_tools_and_common_entry` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_input_redraw_moves_explicit_none_and_refuses_collisions`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:1266 `stage2_h_key_candidate_filter_and_clear_use_actual_controls` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_key_capture_text_policy_and_peer_checkbox_are_transactional`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:1293 `stage2_i_unavailable_saved_assignment_can_be_removed` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:1324 `stage2_j_screen_script_links_to_the_common_owner` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:1378 `stage2_k_gesture_identity_survives_reorder_and_count_changes` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_input_redraw_moves_explicit_none_and_refuses_collisions`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:1411 `stage2_l_unchanged_actual_frames_rebuild_nothing` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:1466 `stage9_idle_dialog_requests_no_repaint_at_normal_and_smallest_sizes` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:1521 `stage2_i_screen_and_input_filters_use_the_same_assignment` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:1549 `stage2_m_add_shape_menu_keeps_recording_first_and_reachable` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:1579 `stage1_actual_key_editor_close_apply_and_restore_end_the_owner` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_key_capture_text_policy_and_peer_checkbox_are_transactional`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:1642 `stage1_actual_input_replacement_capture_keeps_the_slot_and_stops_on_text_focus` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:1706 `stage1_actual_registered_gesture_candidates_do_not_use_grouped_permission` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_input_redraw_moves_explicit_none_and_refuses_collisions`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:1765 `stage1_actual_gesture_cross_removes_one_row_after_showing_its_successor` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_input_redraw_moves_explicit_none_and_refuses_collisions`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:1827 `stage1_actual_restore_key_refuses_a_fourth_binding_and_names_the_action` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_key_capture_text_policy_and_peer_checkbox_are_transactional`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:1866 `stage1_actual_modifier_hold_has_no_diagram_addition` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:1896 `section1202_actual_gesture_recorder_reopens_above_parent_and_receives_close` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_input_redraw_moves_explicit_none_and_refuses_collisions`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:1973 `current_rows_keep_lazy_tooltips_and_accessible_full_descriptions` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:2039 `current_key_chips_keep_all_five_long_chords_on_one_line` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:2100 `conflict_chip_text_and_frame_use_theme_warning_without_losing_selection_text` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:2146 `real_dialog_conflict_banner_filter_and_peer_navigation` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:2231 `real_dialog_raw_overrides_filter_and_default_button` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:2300 `real_dialog_key_candidates_report_assigned_replace_and_free` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:2376 `current_script_slots_select_exact_context_through_real_candidates` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:2462 `current_page_overview_row_keeps_toggle_name_description_and_search_aliases` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:2506 `real_dialog_assigned_checkbox_and_key_search_are_read_only` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:2593 `current_input_sources_remain_visible_when_ring_pad_or_gesture_mode_is_disabled` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:2638 `current_catalog_projects_every_native_key_binding_and_all_input_sources` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:2758 `current_native_alias_contracts_keep_contexts_and_shared_descriptions` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:2955 `current_catalog_order_and_cache_follow_assignments_without_losing_old_snapshot` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:3034 `gesture_heading_confirmation_and_reset_identify_input_kind` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:3071 `grouped_candidates_use_common_value_and_assign_image_candidate_to_all_screens` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:3175 `confirmation_does_not_move_dialog_footer_in_either_tab` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:3227 `all_unchanged_reasons_fit_confirmation_column_at_default_width` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:3310 `escape_cancels_only_pending_assignment_and_is_inert_without_one` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:3361 `cancel_pending_assignment_closes_clean_draft_and_preserves_dirty_draft_until_discard` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:3416 `escape_does_not_cancel_pending_assignment_behind_restore_or_capture` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:3467 `different_screen_values_have_independent_cross_buttons` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:3500 `held_operation_keeps_all_input_rows_with_reasons` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:3520 `tab_buttons_keep_each_view_destination_and_cancel_transient_inputs` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:3570 `grouped_row_is_a_full_width_selected_hit_target` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:3602 `reset_key_button_removes_default_equivalent_records` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:3635 `gesture_cross_deletes_legacy_row_but_keeps_inherited_none` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:3677 `comboboxes_have_role_specific_spoken_names_without_visible_labels` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:3723 `closed_screens_preserve_legacy_candidates_and_draft` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:3754 `unedited_ok_keeps_saved_operation_values_with_closed_and_released_screens` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:3776 `behavior_and_edit_common_controls_remain_reachable_from_real_renderers` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:3875 `proposal_does_not_edit_until_accepted_and_cancel_preserves_every_field` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:3911 `grouped_admission_preserves_unusable_screens_and_predicts_image_inheritance` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:3935 `common_values_use_canonical_meanings_and_detect_differences` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:3954 `inheritance_explicit_none_and_own_value_round_trip_through_settings_db` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:3993 `all_actions_have_known_categories_and_hidden_reasons_stay_hidden` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:4010 `every_action_on_a_conflicting_key_and_each_script_scope_remains_independent` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:4040 `all_twenty_script_slots_in_four_scopes_are_individually_editable` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:4070 `gesture_duplicate_first_match_and_scoped_reset_preserve_other_inputs` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:4108 `clicking_search_add_replace_ok_reloads_db_and_cancel_prompts` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:4193 `filter_combo_galleys_are_complete_and_controls_are_centered` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:4280 `selected_cells_use_selection_foreground_for_suffixes_and_key_frames` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:4320 `assignment_names_and_inline_conditions_are_literal_and_screen_scoped` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:4344 `pending_input_assignment_disables_ok_without_discarding_draft` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:4396 `painted_row_stride_last_row_and_header_alignment` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:4485 `closing_key_editor_changing_operation_and_input_cancel_capture` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:4535 `confirmation_heading_change_and_actions_are_visible_at_both_sizes` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:4612 `clear_empties_only_the_search_texts` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:4654 `drawing_each_tab_preserves_settings_and_cancel_closes_without_discard` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:4703 `revealing_last_operation_settles_and_keeps_the_last_row_visible` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:4766 `a_filter_which_hides_the_chosen_operation_closes_its_editor` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:4812 `hidden_selection_consumes_reveal_and_leaves_the_list_scrollable` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:4880 `zoom_candidates_keep_all_six_actual_contexts_and_tooltips` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_input_action_pick_four_uses_cancel_and_commit`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:4922 `current_filters_combine_each_context_name_with_case_insensitive_key_text` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:5083 `every_selectable_screen_action_has_exactly_one_catalog_row` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:5087 `persisted_buttons_have_one_independently_declared_owner` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:5091 `persisted_ring_has_one_independently_declared_owner` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:5096 `shared_collection_and_copy_assignments_have_only_their_semantic_owner` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:5152 `operation_scrollbar_drag_keeps_its_position_on_following_frames` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:5209 `hover808_page_render_refreshes_cache_on_next_frame` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:5335 `stage7_added_screen_none_hides_the_shape_it_inherits` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:5368 `stage4_none_keeps_the_first_duplicate_and_never_appends_an_empty_binding` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:5400 `stage4_diagram_append_uses_the_buffer_and_preserves_invalid_text` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:5419 `stage4_grouped_none_preview_matches_the_preserved_first_rows` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:5472 `stage4_identical_duplicate_removal_keeps_the_survivors_identity` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:5495 `stage4_retained_non_candidates_survive_unrelated_edit_ok_and_reload` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_input_action_pick_four_uses_cancel_and_commit`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:5564 `stage5_management_selection_search_and_grouped_switch_use_only_the_selected_shape` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:5651 `stage4_actual_candidate_search_applies_valid_buffer_and_keeps_invalid_buffer` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_input_action_pick_four_uses_cancel_and_commit`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:5761 `stage5_recording_selects_an_unregistered_input_and_leaving_discards_it` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:5810 `stage4_many_key_losses_keep_the_small_dialog_footer_visible` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_key_capture_text_policy_and_peer_checkbox_are_transactional`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:5863 `stage4_key_candidate_search_includes_the_individual_edit_mode_and_details` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_key_capture_text_policy_and_peer_checkbox_are_transactional`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:5888 `stage4_multi_destination_duplicate_notice_names_every_matching_screen` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:5910 `stage4_actual_recorder_blocks_parent_delete_and_keeps_duplicate_identity` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:5982 `stage5_shadowed_gesture_has_only_move_and_delete_until_it_is_first` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_input_redraw_moves_explicit_none_and_refuses_collisions`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:6058 `stage5_edit_common_management_search_and_candidate_keep_the_same_shape` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_input_action_pick_four_uses_cancel_and_commit`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:6118 `stage5_recording_search_and_candidate_register_only_on_the_ordinary_write_path` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_input_action_pick_four_uses_cancel_and_commit`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:6218 `stage5_recording_reset_uses_the_drawn_shape_and_keeps_the_original_button` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_settings_reset_cancel_and_accept_use_the_preview`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:6256 `stage5_recording_an_existing_shape_selects_it_without_adding_a_duplicate` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:6294 `stage5_none_gesture_redraw_is_disabled_with_its_reason` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_input_redraw_moves_explicit_none_and_refuses_collisions`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:6331 `stage5_diagram_validation_preserves_the_buffer_before_rejecting_a_modified_hold_key` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_key_capture_text_policy_and_peer_checkbox_are_transactional`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:6408 `stage5_shape_reset_preserves_the_other_three_registration_ids` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_settings_reset_cancel_and_accept_use_the_preview`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:6446 `stage6_operation_recording_single_screen_confirms_cancels_and_keeps_other_screens` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:6450 `stage6_operation_recording_multiple_screens_keep_the_decided_action_and_targets` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:6582 `stage5_disabled_candidate_reason_appears_on_hover` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_input_action_pick_four_uses_cancel_and_commit`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:6646 `stage6_redraw_keeps_its_action_even_when_the_new_shape_is_shadowed` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:6696 `stage6_candidate_change_keeps_both_duplicate_registration_ids` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_input_action_pick_four_uses_cancel_and_commit`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:6765 `stage6_unregistered_shape_disables_none_but_inherited_buttons_keep_it` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:6831 `fixed_editor_keeps_pressed_controls_list_and_footer_in_place` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:6941 `stable_gamepad_preview_wraps_without_widening_its_window` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:7008 `candidate_order_freezes_the_initial_current_until_the_destination_changes` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_input_action_pick_four_uses_cancel_and_commit`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:7119 `stable_screen_restore_reserves_the_disabled_row` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:7154 `stable_conflict_filter_keeps_its_rect_and_its_neighbours` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:7198 `stable_recorder_notices_keep_the_reset_button_and_window_in_place` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:7254 `reserved_editor_keeps_clicked_top_middle_bottom_and_partial_rows_in_place` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:7378 `conflict_peer_navigation_still_reveals_a_row_outside_the_reserved_list` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:7436 `candidate_order_survives_confirmation_accept_and_cancel_for_screen_and_group` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_input_action_pick_four_uses_cancel_and_commit`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:7536 `operation_reset_confirmation_is_modal_visible_and_cancels_without_writing` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:7608 `inline_key_fields_and_pinned_actions_are_visible_without_scrolling` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_key_capture_text_policy_and_peer_checkbox_are_transactional`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:7695 `input_changes_clear_candidate_filters_but_screen_changes_and_reselection_keep_them` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:7741 `grouped_duplicate_candidates_include_their_owner_place_in_accessible_names` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:7768 `unified_candidate_label_is_found_by_both_current_and_legacy_names` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:7802 `selectable_candidate_accessible_names_are_unique_on_every_screen_and_input` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:7848 `crop_screen_and_edit_right_click_explanations_match_the_selected_mode` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:7887 `favorite_native_row_reports_only_edit_screens_instead_of_image` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:7938 `selecting_another_keyboard_input_clears_only_candidate_search_filters` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:7963 `unsupported_saved_native_row_keeps_its_legacy_place_label` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:7986 `select_all_is_found_by_description_and_compact_name_in_both_assignment_tabs` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:8027 `grouped_alias_candidates_share_one_row_current_marker_and_canonical_writes` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:8151 `legacy_v660_and_shared_alias_assignments_survive_unedited_ok_and_keep_resolved_routes` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:8287 `capture_and_remove_buttons_and_pinned_actions_stay_fixed_through_wait_cancel_notice_and_error` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:8358 `removing_a_key_without_a_prior_capture_moves_nothing` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:8404 `history_names_match_across_primary_grouped_and_left_summary_and_keep_legacy_search` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:8493 `command_editor_screen_choices_follow_keys_and_notices_and_keep_key_assignments` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:8599 `command_editor_warning_moves_only_following_screen_and_mouse_rows` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:8705 `screen_choices_are_hidden_for_script_rows_that_delegate_mouse_assignments` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:8729 `taller_operation_dialog_has_bounded_initial_height_and_stable_tabs_and_row_budgets` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:8800 `default_selected_editor_fits_one_conflict_without_inner_scrolling` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:8845 `resizing_operation_dialog_gives_all_extra_height_to_list_and_keeps_footer_visible` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:8903 `selecting_each_editor_kind_keeps_the_exact_initial_window_rect_at_fractional_scales` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:8963 `switching_tabs_keeps_the_exact_window_rect_at_fractional_scales` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:8997 `default_targets_remove_exactly_the_two_non_usual_primary_screen_pairs` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:9083 `condition_usual_content_classification_lists_every_condition` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:9097 `adding_video_play_pause_uses_video_by_default_and_shows_animation_when_image_is_checked` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:9210 `typing_operation_key_field_copy_matches_a_directly_bound_field` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:9380 `add_menu_clicking_current_text_and_input_name_assigns_all_seven_screen_input_combinations` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:9508 `add_menu_current_text_requests_confirmation_or_reports_already_assigned_without_writing` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:9592 `animated_operation_tabs_keep_the_exact_window_rect_with_uneven_frame_times` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:9677 `behavior_content_keeps_the_same_width_with_and_without_a_vertical_bar` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:9727 `operation_scroll_style_has_fixed_solid_sized_floating_bars` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:9749 `input_right_pane_stays_within_its_frame_at_the_wide_layout_boundary` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:9807 `default_input_selector_rows_are_not_elided_in_the_real_dialog` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:9891 `add_menus_use_fixed_content_width_and_stay_stable_for_twelve_frames` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:10034 `replacement_confirmation_uses_inline_conditions_without_nested_parentheses` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:10149 `ux_right_drag_all_screens_and_modes_change_only_the_matching_draft_and_keep_geometry` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_settings_choices_write_only_the_target`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:10252 `ux_right_drag_status_exists_in_management_common_and_operation_entries_without_clearing_keys` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_key_capture_text_policy_and_peer_checkbox_are_transactional`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:10308 `ux_screen_input_restore_preserves_every_other_input_and_screen` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:10436 `ux_bulk_restore_buttons_keep_the_existing_screen_reset_results` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_settings_reset_cancel_and_accept_use_the_preview`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:10515 `ux_confirmation_buttons_follow_the_table_and_remain_visible_in_both_tabs` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:10600 `ux_grouped_ring_names_values_and_accessibility_use_the_grouped_target` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:10618 `ux_registering_an_assignment_does_not_enable_right_drag` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_settings_choices_write_only_the_target`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:10660 `ux_ring_status_switches_only_its_selected_context_and_keeps_the_next_row_fixed` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:10721 `ux_keyboard_filter_and_restore_use_screen_wording_in_the_real_dialog` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_key_capture_text_policy_and_peer_checkbox_are_transactional`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:10736 `ux_mixed_right_drag_status_reports_partial_availability_and_switches_independently` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_settings_choices_write_only_the_target`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:10808 `ux_compact_right_drag_setting_and_status_share_the_assignment_value_row` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_settings_choices_write_only_the_target`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:10859 `ux_target_checks_leave_existing_assignments_and_editor_fixed` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:10899 `ux_target_edit_only_saved_assignments_are_visible_without_selected_targets` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:10914 `ux_target_empty_selection_disables_candidates_and_recording` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_input_action_pick_four_uses_cancel_and_commit`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:10934 `ux_target_single_eligible_screen_is_always_the_destination` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:10949 `ux_target_unavailable_kind_reason_is_not_a_wrong_screen_message` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:10956 `ux_target_assignment_writes_only_the_checked_screens` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:10999 `ux_target_check_keeps_menu_open_and_candidate_and_window_rects_fixed` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_input_action_pick_four_uses_cancel_and_commit`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:11030 `ux_target_selecting_a_different_operation_resets_menu_choices` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_settings_reset_cancel_and_accept_use_the_preview`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:11069 `ux_target_small_menus_reach_both_screen_choices_and_last_candidate` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_input_action_pick_four_uses_cancel_and_commit`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:11155 `ux_family_table_covers_every_numbered_sequence_and_candidate_owner` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_input_action_pick_four_uses_cancel_and_commit`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:11201 `ux_family_arrangement_preserves_members_and_other_rows` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:11229 `ux_family_actual_dialog_expands_collapses_keeps_selection_and_draft_and_resets_on_reopen` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_settings_reset_cancel_and_accept_use_the_preview`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:11287 `ux_family_filters_unfold_and_peer_reveal_opens_before_scrolling` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:11334 `ux_family_both_candidate_views_expand_and_allow_numbered_operations` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_input_action_pick_four_uses_cancel_and_commit`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:11402 `ux_height_normal_and_key_editor_preserve_screen_specific_row_budgets` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_key_capture_text_policy_and_peer_checkbox_are_transactional`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:11465 `ux_height_recorded_gesture_shows_disabled_drag_guidance_in_the_first_return_frame` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_input_redraw_moves_explicit_none_and_refuses_collisions`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:11507 `ux_family_summary_counts_conflicts_and_four_filters_use_real_controls` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:11585 `ux_keyedit_pending_chord_survives_the_displayed_cross_in_both_tabs` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_key_capture_text_policy_and_peer_checkbox_are_transactional`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:11627 `ux_keyedit_candidate_append_preserves_the_just_finished_chords` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_key_capture_text_policy_and_peer_checkbox_are_transactional`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:11661 `ux_keyedit_opening_another_editor_preserves_the_finished_keys_and_initializes_its_fields` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_key_capture_text_policy_and_peer_checkbox_are_transactional`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:11731 `keyedit_reopening_reads_the_revision_written_during_the_same_render` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:11759 `ux_keyedit_all_eight_leave_routes_apply_valid_inputs_and_stop_at_the_invalid_field` | 消す | 廃止が決まった途中編集・離脱時反映・並べ替えの旧仕様を検査している。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:11903 `ux_keyedit_cancel_and_window_close_confirm_while_parent_escape_preserves_the_draft` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_key_capture_text_policy_and_peer_checkbox_are_transactional`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:11991 `ux_keyedit_unchanged_inputs_do_not_add_overrides_and_reset_ignores_the_buffer` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_key_capture_text_policy_and_peer_checkbox_are_transactional`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:12042 `ux_record_titles_and_new_shape_selection_preserve_the_destination` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:12085 `ux_record_assign_title_lists_all_checked_screens_and_redraw_names_its_screen` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:12121 `ux_record_duplicate_notice_names_only_the_destination_screens` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:12161 `ux_peer_removes_only_the_exact_peer_chord_and_preserves_the_current_buffer` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:12244 `ux_peer_reserved_and_nonowning_partial_overlap_do_not_offer_removal` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:12270 `ux_family_selecting_inside_an_open_candidate_family_keeps_the_row_position` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_input_action_pick_four_uses_cancel_and_commit`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:12326 `ux_family_four_script_candidate_headers_show_distinct_owner_places` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_input_action_pick_four_uses_cancel_and_commit`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:12410 `ux_keyedit_valid_tab_change_disables_share_until_the_draft_is_discarded` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_key_capture_text_policy_and_peer_checkbox_are_transactional`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:12448 `ux_keyedit_input_target_and_keyboard_capture_changes_share_finish_validation` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_key_capture_text_policy_and_peer_checkbox_are_transactional`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:12505 `ux_right_drag_grouped_buttons_wrap_and_reserved_messages_keep_the_parent_fixed` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_settings_choices_write_only_the_target`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:12598 `ux_right_drag_rows_reserve_the_painted_button_height_and_normal_spacing` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_settings_choices_write_only_the_target`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:12675 `ux_target_menu_actions_keep_normal_frames_and_screen_choices_are_left_aligned` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:12813 `ux_keyedit_parse_and_validation_errors_are_japanese_in_both_places` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_key_capture_text_policy_and_peer_checkbox_are_transactional`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:12898 `ux_operation_status_scene_shows_both_gesture_and_ring_states` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_input_redraw_moves_explicit_none_and_refuses_collisions`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:12949 `ux_registered_shape_selector_keeps_its_name_and_height_across_screens` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:12999 `ux_footer_key_restore_finishes_valid_fields_and_stops_on_invalid_fields` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_key_capture_text_policy_and_peer_checkbox_are_transactional`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:13041 `ux_unavailable_inherited_assignments_do_not_offer_crosses_or_drag_status` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:13090 `ux_family_selection_is_only_on_closed_headers_and_search_removes_indentation` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:13157 `ux_saved_invalid_key_stays_open_with_a_focused_reason_after_diagram_add` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_key_capture_text_policy_and_peer_checkbox_are_transactional`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:13198 `ux_partial_overlap_notice_does_not_offer_removal_of_an_unowned_chord` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:13258 `ux_right_drag_three_choices_round_trip_without_moving_the_window_or_candidates` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_input_action_pick_four_uses_cancel_and_commit`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:13384 `ux_assignment_availability_covers_every_screen_mode_and_pad_state` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:13407 `ux_script_overlap_uses_dispatch_order_and_refuses_a_third_operation_or_fixed_key` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_key_capture_text_policy_and_peer_checkbox_are_transactional`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:13460 `ux_removing_the_last_peer_key_names_the_operation_in_the_notice` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_key_capture_text_policy_and_peer_checkbox_are_transactional`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:13478 `ux_right_drag_edit_ring_is_disabled_and_current_choice_does_not_write` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_settings_choices_write_only_the_target`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:13508 `ux_script_overlap_checks_default_third_bindings_too` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:13529 `ux_inactive_table_updates_without_rebuilding_cached_rows` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:13563 `ux_mixed_active_cells_keep_two_colors_and_truncate_inside_the_cell_on_selected_rows` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:13610 `ux_script_overlap_message_is_shown_once_in_each_assignment_view` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:13634 `ux_empty_assignment_segment_cell_paints_the_existing_dash` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:13648 `ux_global_script_pair_uses_contextual_names_without_a_leading_screen` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:13671 `ux_overlap_explanation_follows_the_last_peer_row` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:13692 `ux_input_overlap_message_only_describes_the_visible_chord` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:13716 `ux_preview_overlap_text_follows_the_draft_and_invalid_input_uses_saved_fallback` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:13773 `ux_compact_drag_columns_align_with_assignments_and_stay_fixed_for_three_contexts` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:13855 `ux_peer_notice_names_the_source_and_lists_remaining_keys_in_order` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_key_capture_text_policy_and_peer_checkbox_are_transactional`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:13897 `ux_edit_ring_never_shows_the_gamepad_disabled_guidance` | 新しい側の試験で代わる | 窓単位の契約へ移す。移植先 `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`。この試験だけで旧補助検査の全てを代替できるとは未判定 (4b前に照合が必要)。 |
| src/ui_dialogs/preferences/operation_customize/tests.rs:13918 `redesign_1319_real_dialog_save_and_one_other_shape_preserve_released_first_matches` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/global_search_ui/everything/shortcut.rs:610 `everything_refusal_respects_modal_text_foreign_scope_and_rebinding` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/app/tests/direct_navigation_worker_scan.rs:938 `direct_navigation_worker_block_reason_keeps_non_item_shortcuts_available` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/app/tests/dialog_stability/animated.rs:243 `dialog_stability_selftest_opening_plan_coverage` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/app/tests/dialog_stability/execution.rs:559 `dialog_stability_selftest_width_screen_partitions` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/app/tests/dialog_stability/execution.rs:651 `dialog_stability_selftest_full_animation_screens` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/app/tests/dialog_stability/runtime_rules.rs:359 `optional_operation_rows_have_a_required_owner_and_a_bounded_vocabulary` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/app/tests/dialog_stability/runtime_rules.rs:404 `dialog_stability_operation_screen_modal_ownership` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/app/tests/dialog_stability/runtime_rules.rs:409 `dialog_stability_operation_screen_layout_contract` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/app/tests/dialog_stability/runtime_rules.rs:414 `dialog_stability_operation_screen_input_contract` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/app/tests/typing/inventory.rs:1024 `typing_operation_screen_fields` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/app/tests/typing/inventory.rs:1029 `typing_operation_screen_input_fields` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/app/tests/dialog_stability/cases_preferences/assignments.rs:37 `dialog_stability_operation_customize_mouse_recorder` | 残す (名前や部品を直すだけ) | 純計算・保存・配送または他ダイアログの契約を維持。旧状態への参照があれば準備だけを移す。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_assignments_change` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_assignments_change_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_browse` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_browse_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_conflict` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_conflict_only` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_conflict_only_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_conflict_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/mod.rs `operation_customize_dialog_v2` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_discard` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences/operation.rs `operation_customize_discard_changes_confirm` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_discard_confirm` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_family_toggle` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_family_toggle_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_input_button` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_input_button_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_input_choose` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_input_choose_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_input_edit_common` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_input_edit_common_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_input_gamepad` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_input_gamepad_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_input_gesture` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_input_gesture_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_input_gestures` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_input_gestures_repeated` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_input_gestures_repeated_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_input_gestures_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_input_group_confirm` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_input_group_confirm_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_input_keyboard` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_input_keyboard_candidates` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_input_keyboard_candidates_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_input_keyboard_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_input_ring` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_input_ring_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_input_screens` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_input_screens_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_input_switch` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_input_switch_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_key_edit` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_key_edit_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_key_notice` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_key_notice_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_mouse_recorder` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_recorder_recorded` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_recorder_recorded_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_recorder_rerecord` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_recorder_rerecord_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_replace_confirm` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_replace_confirm_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_reset_confirm` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/construction_sites.rs `operation_customize_right_drag_choices` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/construction_sites.rs `operation_customize_right_drag_edit_choices` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/construction_sites.rs `operation_customize_right_drag_image_choices` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_select_rows` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_select_rows_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_selected` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_selected_ring` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_selected_ring_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_selected_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_settings` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_settings_reset` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_settings_reset_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_settings_right_drag` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_settings_right_drag_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_settings_share_blocked` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_settings_share_blocked_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_settings_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_target_menu` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_target_menu_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/execution.rs `operation_customize_width_` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_width_candidates` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_width_candidates_100` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_width_candidates_125` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_width_candidates_170` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_width_candidates_200` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_width_candidates_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_width_commands` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_width_commands_100` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_width_commands_125` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_width_commands_170` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_width_commands_200` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_width_commands_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/animated.rs `operation_customize_width_fresh` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_width_fresh_110` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_width_fresh_125` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_width_fresh_130` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_width_fresh_150` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_width_fresh_170` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_width_fresh_200` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_width_fresh_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_width_narrow` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_width_narrow_125` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_width_narrow_130` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/animated.rs `operation_customize_width_tabs` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_width_tabs_100` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_width_tabs_110` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_width_tabs_125` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_width_tabs_130` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_width_tabs_150` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_width_tabs_170` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_width_tabs_200` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| src/app/tests/dialog_stability/cases_preferences.rs `operation_customize_width_tabs_small` | 新しい側の試験で代わる | `dialog_stability_operation_screen_modal_ownership` / `dialog_stability_operation_screen_input_contract`。各phaseの追加検査との照合は未完了。 |
| tests/ui_snapshot.rs `input_back_screens_dark` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `input_gestures_long_dark` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `input_gestures_repeated_dark` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_behavior_dark` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_family_candidates` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_family_closed` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_family_conflict` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_family_open` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_family_small` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_height_keys` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_height_keys_small` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_height_recorded` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_input_back_dark` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_input_back_light` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_input_different_200` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_input_different_dark` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_input_different_small` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_input_gestures_dark` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_input_grouped_dark` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_input_keys_dark` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_input_ring_dark` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_keyedit_error` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_operation_conflict_dark` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_operation_many_dark` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_operation_opened_dark` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_operation_replace_200` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_operation_replace_dark` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_operation_replace_small` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_operation_unassigned_200` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_operation_unassigned_dark` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_operation_unassigned_light` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_operation_unassigned_small` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_peer_conflict` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_peer_removed` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_record_grouped` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_target_assignments` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_ux_gesture_disabled` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_ux_gesture_ring` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_ux_inactive_no_pad` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_ux_inactive_table` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_ux_inactive_table_light` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_ux_inactive_table_small` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_ux_long_confirmation` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_ux_operation_status` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_ux_right_drag_choice` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_ux_right_drag_choice_small` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_ux_ring_pad` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_customize_ux_script_overlap` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |
| tests/ui_snapshot.rs `operation_video_dark` | 新しい側の試験で代わる | `operation_screen_settings_dark` / `operation_screen_input_gesture_dark` ほか新しい用途別の画像。各画像内容との1対1照合は未完了。 |

| tests/ui_snapshot.rs `operation_customize_gesture_add_menu_dark` | 新しい側の試験で代わる | `operation_screen_button_linked_dark` / `operation_screen_input_gesture_dark`。旧メニューの配置は廃止。 |
| tests/ui_snapshot.rs `operation_customize_target_menus` | 新しい側の試験で代わる | `operation_screen_button_linked_dark` / `operation_screen_input_gesture_dark`。旧メニューの配置は廃止。 |

## §11の不足

1〜9の新側試験はscreen/tests.rs・tests_stage3.rs・tests_settings.rsにあるが、4bでAppの実際の保存・破棄・共有を接続した経路 (1)、外部保存の調停と最小化/終了 (3)、全追加画面の全升のUI横断 (4)、読み込み変異の実行確認 (5)、Appを含む共通モーダルの全一覧と実IME (7・9)、配送との固定順の実機照合 (8) は未実施/未接続。6は段1の読み込み試験を残す。新しい画面に同じ検査があると断定して旧試験を消さない。

## 消える製品コードと残す共有部品

- by_input.rs / by_operation.rs / behavior.rs / edit.rs は旧画面・途中編集の所有者。4bでscreenへ置換。model/change/row_owner/route/candidatesの純計算は新側参照を残す。
- PreferencesStateのoperation_tab、operation_view、operation_edit、command_edit_*、入力待ちとconfirm用の欄は新State/SmallWindowへ。for_commitの保存用下書きはそのまま残す。
- OperationEditとGestureRecorder/Confirmation、RowMutationは旧画面の削除後に参照を0にして消す。以下はcontrolsの静的文字参照数 (定義を除き、試験も含む)。実行時の呼び出し数ではない。

| controls関数 | 参照数 | 内訳 | 方針 | 参照元 |
|---|---:|---|---|---|
| `page_operation_behavior` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/behavior.rs:4 |
| `page_right_drag_modes` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/behavior.rs:7 |
| `page_gamepad_device` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/behavior.rs:14 |
| `draw_video_normal_wheel_action_settings` | 4 | 新側 1 / 他 2 | 残す | src/ui_dialogs/preferences/operation_customize_commit_tests.rs:86, src/ui_dialogs/preferences/pages.rs:5766, src/ui_dialogs/preferences/operation_customize/controls.rs:200, src/ui_dialogs/preferences/operation_customize/screen/settings_page.rs:236 |
| `page_mouse_buttons` | 4 | 新側 0 / 他 3 | 残す | src/ui_dialogs/preferences.rs:11926, src/ui_dialogs/preferences/operation_customize_commit_tests.rs:88, src/ui_dialogs/preferences/operation_customize_commit_tests.rs:205, src/ui_dialogs/preferences/operation_customize/behavior.rs:11 |
| `assignments_have_values` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:331 |
| `key_action_context_label` | 5 | 新側 1 / 他 0 | 残す | src/ui_dialogs/preferences/operation_customize/controls.rs:225, src/ui_dialogs/preferences/operation_customize/controls.rs:952, src/ui_dialogs/preferences/operation_customize/controls.rs:1034, src/ui_dialogs/preferences/operation_customize/controls.rs:2177, src/ui_dialogs/preferences/operation_customize/screen/input.rs:558 |
| `contextual_key_action_label` | 31 | 新側 8 / 他 1 | 残す | src/ui_dialogs/preferences/pages.rs:11512, src/ui_dialogs/preferences/operation_customize/controls.rs:1280, src/ui_dialogs/preferences/operation_customize/controls.rs:1383, src/ui_dialogs/preferences/operation_customize/key_status.rs:82, src/ui_dialogs/preferences/operation_customize/key_status.rs:114, src/ui_dialogs/preferences/operation_customize/key_status.rs:188, src/ui_dialogs/preferences/operation_customize/tests.rs:2205, src/ui_dialogs/preferences/operation_customize/tests.rs:7408, src/ui_dialogs/preferences/operation_customize/tests.rs:11679, src/ui_dialogs/preferences/operation_customize/tests.rs:11791, src/ui_dialogs/preferences/operation_customize/tests.rs:12186, src/ui_dialogs/preferences/operation_customize/tests.rs:13237, src/ui_dialogs/preferences/operation_customize/tests.rs:13426, src/ui_dialogs/preferences/operation_customize/tests.rs:13473, src/ui_dialogs/preferences/operation_customize/tests.rs:13623, src/ui_dialogs/preferences/operation_customize/tests.rs:13667, src/ui_dialogs/preferences/operation_customize/tests.rs:13678, src/ui_dialogs/preferences/operation_customize/tests.rs:13688, src/ui_dialogs/preferences/operation_customize/tests.rs:13710, src/ui_dialogs/preferences/operation_customize/tests.rs:13738, src/ui_dialogs/preferences/operation_customize/tests.rs:13742, src/ui_dialogs/preferences/operation_customize/tests.rs:13873, src/ui_dialogs/preferences/operation_customize/tests.rs:13881, src/ui_dialogs/preferences/operation_customize/screen/action_pick.rs:166, src/ui_dialogs/preferences/operation_customize/screen/action_pick.rs:171, src/ui_dialogs/preferences/operation_customize/screen/detail.rs:191, src/ui_dialogs/preferences/operation_customize/screen/key_pick.rs:303, src/ui_dialogs/preferences/operation_customize/screen/key_pick.rs:320, src/ui_dialogs/preferences/operation_customize/screen/key_pick.rs:355, src/ui_dialogs/preferences/operation_customize/screen/tests.rs:739, src/ui_dialogs/preferences/operation_customize/screen/tests_stage3.rs:715 |
| `key_action_detail_label` | 9 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/by_operation.rs:620, src/ui_dialogs/preferences/operation_customize/controls.rs:246, src/ui_dialogs/preferences/operation_customize/controls.rs:249, src/ui_dialogs/preferences/operation_customize/controls.rs:2176, src/ui_dialogs/preferences/operation_customize/tests.rs:2000, src/ui_dialogs/preferences/operation_customize/tests.rs:2033, src/ui_dialogs/preferences/operation_customize/tests.rs:2494, src/ui_dialogs/preferences/operation_customize/tests.rs:2501, src/ui_dialogs/preferences/operation_customize/tests.rs:2926 |
| `ring_action_detail_label` | 6 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/by_operation.rs:361, src/ui_dialogs/preferences/operation_customize/by_operation.rs:622, src/ui_dialogs/preferences/operation_customize/candidates.rs:521, src/ui_dialogs/preferences/operation_customize/tests.rs:2495, src/ui_dialogs/preferences/operation_customize/tests.rs:2925, src/ui_dialogs/preferences/operation_customize/tests.rs:6641 |
| `assignment_text_width` | 2 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:298, src/ui_dialogs/preferences/operation_customize/controls.rs:307 |
| `assignment_values_width` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:309 |
| `assignment_summary_width` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:322 |
| `assignment_summary` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:1040 |
| `assignment_summary_with_measured_width` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:319 |
| `draw_mouse_gesture_recorder_dialog` | 4 | 新側 0 / 他 1 | 残す | src/ui_dialogs/preferences.rs:5070, src/ui_dialogs/preferences/operation_customize/snapshots.rs:549, src/ui_dialogs/preferences/operation_customize/tests.rs:3788, src/ui_dialogs/preferences/operation_customize/tests.rs:7213 |
| `update_mouse_gesture_recording` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:418 |
| `mouse_gesture_duplicate_label` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/tests.rs:4079 |
| `key_assignment_context_filters` | 2 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/candidates.rs:567, src/ui_dialogs/preferences/operation_customize/candidates.rs:587 |
| `close_assignment_editors` | 4 | 新側 0 / 他 1 | 残す | src/ui_dialogs/preferences/pages.rs:12157, src/ui_dialogs/preferences/operation_customize/controls.rs:1208, src/ui_dialogs/preferences/operation_customize/controls.rs:1222, src/ui_dialogs/preferences/operation_customize/controls.rs:1225 |
| `keyboard_chord_picker` | 3 | 新側 0 / 他 1 | 残す | src/ui_dialogs/preferences/pages.rs:11905, src/ui_dialogs/preferences/operation_customize/by_input.rs:1162, src/ui_dialogs/preferences/operation_customize/by_operation.rs:1118 |
| `draw_keyboard_picker_rows` | 3 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:593, src/ui_dialogs/preferences/operation_customize/controls.rs:603, src/ui_dialogs/preferences/operation_customize/controls.rs:609 |
| `keyboard_picker_main_rows` | 6 | 新側 2 / 他 3 | 残す | src/ui_dialogs/preferences/pages.rs:11589, src/ui_dialogs/preferences/pages.rs:11913, src/ui_dialogs/preferences/pages.rs:12172, src/ui_dialogs/preferences/operation_customize/controls.rs:592, src/ui_dialogs/preferences/operation_customize/screen/key_pick.rs:147, src/ui_dialogs/preferences/operation_customize/screen/tests.rs:1342 |
| `keyboard_picker_navigation_rows` | 6 | 新側 3 / 他 2 | 残す | src/ui_dialogs/preferences/pages.rs:11591, src/ui_dialogs/preferences/pages.rs:11915, src/ui_dialogs/preferences/operation_customize/controls.rs:602, src/ui_dialogs/preferences/operation_customize/screen/key_pick.rs:177, src/ui_dialogs/preferences/operation_customize/screen/snapshots.rs:92, src/ui_dialogs/preferences/operation_customize/screen/tests.rs:1344 |
| `keyboard_picker_numpad_rows` | 5 | 新側 2 / 他 2 | 残す | src/ui_dialogs/preferences/pages.rs:11592, src/ui_dialogs/preferences/pages.rs:11916, src/ui_dialogs/preferences/operation_customize/controls.rs:608, src/ui_dialogs/preferences/operation_customize/screen/key_pick.rs:213, src/ui_dialogs/preferences/operation_customize/screen/tests.rs:1345 |
| `keyboard_picker_cell_width` | 2 | 新側 0 / 他 1 | 残す | src/ui_dialogs/preferences/pages.rs:12200, src/ui_dialogs/preferences/operation_customize/controls.rs:634 |
| `keyboard_picker_label_width` | 4 | 新側 0 / 他 1 | 残す | src/ui_dialogs/preferences/pages.rs:12175, src/ui_dialogs/preferences/operation_customize/controls.rs:646, src/ui_dialogs/preferences/operation_customize/controls.rs:659, src/ui_dialogs/preferences/operation_customize/controls.rs:845 |
| `command_row_tooltip` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/by_operation.rs:625 |
| `cached_keyboard_chord_tooltip` | 10 | 新側 0 / 他 9 | 残す | src/ui_dialogs/preferences/pages.rs:11615, src/ui_dialogs/preferences/pages.rs:11619, src/ui_dialogs/preferences/pages.rs:11635, src/ui_dialogs/preferences/pages.rs:11644, src/ui_dialogs/preferences/pages.rs:11653, src/ui_dialogs/preferences/pages.rs:11668, src/ui_dialogs/preferences/pages.rs:11684, src/ui_dialogs/preferences/pages.rs:11685, src/ui_dialogs/preferences/pages.rs:11700, src/ui_dialogs/preferences/operation_customize/controls.rs:639 |
| `keyboard_chord_tooltip` | 9 | 新側 0 / 他 6 | 残す | src/ui_dialogs/preferences/pages.rs:11614, src/ui_dialogs/preferences/pages.rs:11656, src/ui_dialogs/preferences/pages.rs:11699, src/ui_dialogs/preferences/pages.rs:11923, src/ui_dialogs/preferences/pages.rs:11970, src/ui_dialogs/preferences/pages.rs:11993, src/ui_dialogs/preferences/operation_customize/controls.rs:920, src/ui_dialogs/preferences/operation_customize/tests.rs:2452, src/ui_dialogs/preferences/operation_customize/tests.rs:4912 |
| `assign_keyboard_picker_chord` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:642 |
| `actions_for_chord` | 7 | 新側 3 / 他 0 | 残す | src/ui_dialogs/preferences/operation_customize/by_input.rs:1202, src/ui_dialogs/preferences/operation_customize/tests.rs:4025, src/ui_dialogs/preferences/operation_customize/tests.rs:4030, src/ui_dialogs/preferences/operation_customize/tests.rs:4037, src/ui_dialogs/preferences/operation_customize/screen/input.rs:519, src/ui_dialogs/preferences/operation_customize/screen/key_pick.rs:350, src/ui_dialogs/preferences/operation_customize/screen/state.rs:319 |
| `right_drag_context_for_ring_context` | 8 | 新側 0 / 他 1 | 残す | src/ui_dialogs/preferences/pages.rs:11575, src/ui_dialogs/preferences/operation_customize/by_input.rs:466, src/ui_dialogs/preferences/operation_customize/model.rs:81, src/ui_dialogs/preferences/operation_customize/model.rs:96, src/ui_dialogs/preferences/operation_customize/model.rs:547, src/ui_dialogs/preferences/operation_customize/model.rs:702, src/ui_dialogs/preferences/operation_customize/model.rs:826, src/ui_dialogs/preferences/operation_customize/tests.rs:3743 |
| `raw_overridden_actions` | 4 | 新側 0 / 他 2 | 残す | src/ui_dialogs/preferences/pages.rs:11745, src/ui_dialogs/preferences/pages.rs:11764, src/ui_dialogs/preferences/operation_customize/by_operation.rs:331, src/ui_dialogs/preferences/operation_customize/tests.rs:2254 |
| `command_editor_for_action` | 2 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/by_input.rs:1190, src/ui_dialogs/preferences/operation_customize/tests.rs:450 |
| `command_editor_fields` | 2 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/by_operation.rs:1106, src/ui_dialogs/preferences/operation_customize/controls.rs:1056 |
| `command_editor_buttons` | 2 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/by_operation.rs:740, src/ui_dialogs/preferences/operation_customize/controls.rs:1057 |
| `command_editor_conflicts` | 2 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/by_operation.rs:1138, src/ui_dialogs/preferences/operation_customize/controls.rs:1059 |
| `command_chord_input_width` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:1090 |
| `command_input_matches_chord` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:1146 |
| `preview_command_editor_conflicts` | 3 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:1079, src/ui_dialogs/preferences/operation_customize/controls.rs:1254, src/ui_dialogs/preferences/operation_customize/key_status.rs:233 |
| `command_slot_message` | 6 | 新側 1 / 他 0 | 残す | src/ui_dialogs/preferences/operation_customize/by_input.rs:1228, src/ui_dialogs/preferences/operation_customize/controls.rs:1178, src/ui_dialogs/preferences/operation_customize/controls.rs:1406, src/ui_dialogs/preferences/operation_customize/key_status.rs:245, src/ui_dialogs/preferences/operation_customize/tests.rs:430, src/ui_dialogs/preferences/operation_customize/screen/state.rs:324 |
| `command_slot_conflict_label` | 2 | 新側 0 / 他 2 | 残す | src/ui_dialogs/preferences/pages.rs:11505, src/ui_dialogs/preferences/pages.rs:11514 |
| `modifier_hold_command_editor` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:1077 |
| `modifier_hold_editor_choice` | 3 | 新側 0 / 他 1 | 残す | src/ui_dialogs/preferences/pages.rs:11527, src/ui_dialogs/preferences/operation_customize/controls.rs:1414, src/ui_dialogs/preferences/operation_customize/controls.rs:1419 |
| `set_single_command_chord_input` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:1416 |
| `select_command_action` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:1284 |
| `ensure_command_editor_loaded` | 4 | 新側 0 / 他 2 | 残す | src/ui_dialogs/preferences/pages.rs:12055, src/ui_dialogs/preferences/pages.rs:12092, src/ui_dialogs/preferences/operation_customize/controls.rs:1026, src/ui_dialogs/preferences/operation_customize/controls.rs:1070 |
| `apply_command_editor` | 7 | 新側 0 / 他 5 | 残す | src/ui_dialogs/preferences/pages.rs:11638, src/ui_dialogs/preferences/pages.rs:11840, src/ui_dialogs/preferences/pages.rs:12058, src/ui_dialogs/preferences/pages.rs:12118, src/ui_dialogs/preferences/pages.rs:12155, src/ui_dialogs/preferences/operation_customize/controls.rs:1206, src/ui_dialogs/preferences/operation_customize/tests.rs:5273 |
| `parse_command_chord_inputs_for_editor` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:1328 |
| `key_input_error_message` | 12 | 新側 5 / 他 0 | 残す | src/ui_dialogs/preferences/operation_customize/controls.rs:1174, src/ui_dialogs/preferences/operation_customize/controls.rs:1540, src/ui_dialogs/preferences/operation_customize/controls.rs:1584, src/ui_dialogs/preferences/operation_customize/controls.rs:1623, src/ui_dialogs/preferences/operation_customize/tests.rs:12829, src/ui_dialogs/preferences/operation_customize/tests.rs:12834, src/ui_dialogs/preferences/operation_customize/tests.rs:12875, src/ui_dialogs/preferences/operation_customize/screen/action_pick.rs:148, src/ui_dialogs/preferences/operation_customize/screen/key_pick.rs:5, src/ui_dialogs/preferences/operation_customize/screen/key_pick.rs:6, src/ui_dialogs/preferences/operation_customize/screen/key_pick.rs:359, src/ui_dialogs/preferences/operation_customize/screen/windows.rs:812 |
| `parse_command_chord_inputs_indexed` | 3 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:1495, src/ui_dialogs/preferences/operation_customize/edit.rs:108, src/ui_dialogs/preferences/operation_customize/edit.rs:245 |
| `poll_command_chord_capture` | 3 | 新側 1 / 他 1 | 残す | src/ui_dialogs/preferences/pages.rs:12111, src/ui_dialogs/preferences/operation_customize/edit.rs:188, src/ui_dialogs/preferences/operation_customize/screen/windows.rs:111 |
| `is_win32_modifier_key` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:1565 |
| `binding_conflict_kind_label` | 9 | 新側 4 / 他 0 | 残す | src/ui_dialogs/preferences/operation_customize/by_input.rs:1254, src/ui_dialogs/preferences/operation_customize/by_input.rs:1305, src/ui_dialogs/preferences/operation_customize/controls.rs:1271, src/ui_dialogs/preferences/operation_customize/key_status.rs:258, src/ui_dialogs/preferences/operation_customize/tests.rs:513, src/ui_dialogs/preferences/operation_customize/screen/detail.rs:159, src/ui_dialogs/preferences/operation_customize/screen/input.rs:551, src/ui_dialogs/preferences/operation_customize/screen/key_pick.rs:302, src/ui_dialogs/preferences/operation_customize/screen/tests_stage3.rs:680 |
| `binding_conflict_kind_help` | 5 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/by_input.rs:1306, src/ui_dialogs/preferences/operation_customize/by_input.rs:1335, src/ui_dialogs/preferences/operation_customize/controls.rs:1272, src/ui_dialogs/preferences/operation_customize/key_status.rs:262, src/ui_dialogs/preferences/operation_customize/tests.rs:514 |
| `key_trigger_label` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:1035 |
| `right_drag_mode_combo` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:50 |
| `viewer_short_right_click_combo` | 2 | 新側 1 / 他 0 | 残す | src/ui_dialogs/preferences/operation_customize/controls.rs:53, src/ui_dialogs/preferences/operation_customize/screen/input_windows.rs:154 |
| `gamepad_layout_preview` | 2 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/by_input.rs:433, src/ui_dialogs/preferences/operation_customize/tests.rs:6958 |
| `gamepad_layout_contents` | 2 | 新側 1 / 他 0 | 残す | src/ui_dialogs/preferences/operation_customize/controls.rs:1749, src/ui_dialogs/preferences/operation_customize/screen/input.rs:252 |
| `gamepad_preview_navigation` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:1766 |
| `gamepad_preview_picker` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:1767 |
| `gamepad_preview_actions` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:1768 |
| `gamepad_fixed_button_label` | 10 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:1779, src/ui_dialogs/preferences/operation_customize/controls.rs:1785, src/ui_dialogs/preferences/operation_customize/controls.rs:1797, src/ui_dialogs/preferences/operation_customize/controls.rs:1803, src/ui_dialogs/preferences/operation_customize/controls.rs:1828, src/ui_dialogs/preferences/operation_customize/controls.rs:1834, src/ui_dialogs/preferences/operation_customize/controls.rs:1841, src/ui_dialogs/preferences/operation_customize/controls.rs:1848, src/ui_dialogs/preferences/operation_customize/controls.rs:1854, src/ui_dialogs/preferences/operation_customize/controls.rs:1860 |
| `gamepad_button_label` | 6 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:1869, src/ui_dialogs/preferences/operation_customize/controls.rs:1884, src/ui_dialogs/preferences/operation_customize/controls.rs:1910, src/ui_dialogs/preferences/operation_customize/controls.rs:1912, src/ui_dialogs/preferences/operation_customize/controls.rs:1914, src/ui_dialogs/preferences/operation_customize/controls.rs:1917 |
| `gamepad_dpad_preview` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:1792 |
| `gamepad_direction_tooltip` | 4 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:1910, src/ui_dialogs/preferences/operation_customize/controls.rs:1912, src/ui_dialogs/preferences/operation_customize/controls.rs:1914, src/ui_dialogs/preferences/operation_customize/controls.rs:1917 |
| `gamepad_left_trigger_label` | 2 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:1782, src/ui_dialogs/preferences/operation_customize/tests.rs:6974 |
| `gamepad_right_trigger_label` | 2 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:1831, src/ui_dialogs/preferences/operation_customize/tests.rs:6981 |
| `gamepad_trigger_tooltip` | 2 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:1783, src/ui_dialogs/preferences/operation_customize/controls.rs:1832 |
| `gamepad_select_label` | 2 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:1800, src/ui_dialogs/preferences/operation_customize/tests.rs:6977 |
| `gamepad_select_tooltip` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:1801 |
| `gamepad_y_label` | 2 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:1844, src/ui_dialogs/preferences/operation_customize/tests.rs:6989 |
| `gamepad_y_tooltip` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:1845 |
| `gamepad_a_label` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:1863 |
| `gamepad_a_tooltip` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:1864 |
| `gamepad_b_label` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:1857 |
| `gamepad_b_tooltip` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:1858 |
| `gamepad_right_stick_tooltip` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:1873 |
| `recording_duplicate_label` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:448 |
| `finish_recording` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:494 |
| `command_matches_query` | 3 | 新側 1 / 他 0 | 残す | src/ui_dialogs/preferences/operation_customize/by_operation.rs:354, src/ui_dialogs/preferences/operation_customize/candidates.rs:634, src/ui_dialogs/preferences/operation_customize/screen/table.rs:105 |
| `recording_will_be_shadowed` | 1 | 新側 0 / 他 0 | 旧側削除後に参照0を確認して削除候補 | src/ui_dialogs/preferences/operation_customize/controls.rs:451 |

## 呼び出し側の切り替え順 (4b)

1. preferences.rs の show_operation_customize_dialog と開く入口をscreen::showへ。PreferencesStateの新Stateを初回生成し、設定下書きを一つにする。
2. child_blocks_parent / 共通モーダル一覧 / dialog_stability construction・inventoryの旧分類をSmallWindowに合わせる。
3. Outcome::Saveは今のapply・sanitize・保存・外部変更との調停へ、Discardは下書き破棄へ、Shareは既存の共有ウィンドウへ。保存処理をscreenに移さない。
4. キー/メニュー検索の開く入口、固定トレイのカスタマイズ入口、operation_customize_agentのMCP案内、公開する操作/部品名・ヘルプ索引を新しいタブ名へ。検索索引はマニュアル改稿後に生成。
5. 旧画面の試験と画像を上表で照合してから削除。呼び出し元0を確認して旧状態と描画関数を削除。nextest・construction・runtime・typing・viewer_context_auditの一覧を最後に更新。

## 追加内容

settings_page.rsは設定1〜7を縦1本に追加。右ドラッグは窓と共通のright_drag_table。ResetDraftが戻した後のSettingsと表を所有する。全体はメニューの2つを保ち、件数表にも含めない。画面ごとの旧一括戻しは設計どおり追加せず、選んだ入力の戻しへ統合。旧い機能と試験の削除はしていない。

仕分け表の行数: 472。これは削除計画の候補一覧で、移植先との全検査の個別照合は未完了。したがって4bでそのまま一括削除してはならない。

### 呼び出し側の具体的な足場

- preferences.rs: show_operation_customize_dialog (4965行付近)、draw_operation_customize_footer、破棄・既定戻しの確認、open_operation_customize_share_dialog。applyの境界は既存のまま接続。
- app.rs: show_operation_customize / operation_customize_state / show_operation_customize_discard_confirm。screen::Stateへ移す前に他の共通モーダル判定から参照を除く。
- keymap.rs: GridOpenOperationCustomize のCommandSpecとmenu/search、ring_shortcut.rs: OpenOperationCustomize の開く配送。保存IDと実行の配送は変えず入口だけ接続。
- operation_customize_agent.rs: 操作名・候補・readbackは既存計算を残し、画面を案内する文字だけ新しいタブ名と照合。typing/inventory.rsの旧キー欄・候補欄、construction/runtimeとnextestの旧名前の一覧を更新。

Bの表は472行、controlsの静的呼び出し構文は84関数。旧試験の全補助検査と移植先の一対一照合、MCP/トレイ/検索索引の全入口の個別関数までの追跡は未完了。この計画を4bでの削除承認としては扱わない。

既定戻しの2つの結果は表のキャッシュ更新時にだけ計算する。押せるか・確認・実行は同じArc<ResetDraft>を使い、毎コマ割り当てを集計し直さない。

新規の画面試験はtests_settings.rsの9本。追加先の表示は最大の文で段数を測って高さだけを先に確保し、文の自然幅は維持する。戻るボタンを足す前後のページ一覧の実効操作と、入力を選び替えた際の表・決定の矩形も見る。ビルド、試験、画像生成は未実施。下絵b2-settings.pngは読み取りで参照した。

### 旧描画・状態の名前の一覧

| ファイル | 関数/型 | 4bでの扱い |
|---|---|---|
| src/ui_dialogs/preferences/operation_customize/by_input.rs | `fn patterns` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_input.rs | `fn cached_patterns` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_input.rs | `fn summary` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_input.rs | `fn summary_uncached` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_input.rs | `fn draw` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_input.rs | `fn screen_restore` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_input.rs | `fn ring_picker` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_input.rs | `fn selector` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_input.rs | `fn record` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_input.rs | `fn record_for` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_input.rs | `fn right` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_input.rs | `fn screen_gestures` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_input.rs | `fn screen_row` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_input.rs | `fn gesture_profile` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_input.rs | `enum GestureRowAction` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_input.rs | `struct GestureColumns` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_input.rs | `fn gesture_row_height` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_input.rs | `fn gesture_cell` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_input.rs | `fn gesture_row` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_input.rs | `fn key_assignment_cell` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_input.rs | `fn keyboard` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_input.rs | `fn key_assignments` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_input.rs | `fn ring_target` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_input.rs | `fn ring_description` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_input.rs | `fn ring_overview` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_input.rs | `fn unregistered_selection` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_input.rs | `fn is_unregistered` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_input.rs | `fn selection_label` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_operation.rs | `struct Rows` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_operation.rs | `struct InputGroup` | 新側に直接参照4か所。純計算として移設して参照を変える。 |
| src/ui_dialogs/preferences/operation_customize/by_operation.rs | `fn input_label` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_operation.rs | `fn group_values` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_operation.rs | `fn group_parts` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_operation.rs | `struct Row` | 新側に直接参照5か所。純計算として移設して参照を変える。 |
| src/ui_dialogs/preferences/operation_customize/by_operation.rs | `fn matches` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_operation.rs | `fn visible_assignment` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_operation.rs | `fn build` | 新側に直接参照1か所。純計算として移設して参照を変える。 |
| src/ui_dialogs/preferences/operation_customize/by_operation.rs | `fn draw` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_operation.rs | `fn action` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_operation.rs | `fn select_targets` | 新側に直接参照1か所。純計算として移設して参照を変える。 |
| src/ui_dialogs/preferences/operation_customize/by_operation.rs | `fn filters` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_operation.rs | `fn editor` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_operation.rs | `fn assignment_rows` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_operation.rs | `struct EditColumns` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/by_operation.rs | `fn edit_row` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/behavior.rs | `fn draw` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/edit.rs | `struct KeyEdit` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/edit.rs | `enum OperationEdit` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/edit.rs | `fn close_edit` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/edit.rs | `fn show_key_input_error` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/edit.rs | `fn finish_key_edit` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/edit.rs | `fn open_key_edit` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/edit.rs | `fn open_selected_key_edit` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/edit.rs | `fn capture` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/edit.rs | `fn switch_candidate_target` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/edit.rs | `fn append_diagram_chord` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/edit.rs | `struct Filters` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/edit.rs | `fn clear_candidate_filters` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |
| src/ui_dialogs/preferences/operation_customize/edit.rs | `fn set_candidate_key` | 旧描画とともに削除候補。共有経路からの間接参照を4bで照合。 |

| PreferencesStateの欄 | 4bでの扱い |
|---|---|
| `operation_script_view: operation_script::OperationScriptView,` | 新State/SmallWindowの所有者に対応させ、他のページの参照を残す欄は分離する。 |
| `operation_script_committed_enabled: bool,` | 新State/SmallWindowの所有者に対応させ、他のページの参照を残す欄は分離する。 |
| `operation_script_actions: operation_script::Actions,` | 新State/SmallWindowの所有者に対応させ、他のページの参照を残す欄は分離する。 |
| `command_edit_error: Option<String>,` | 新State/SmallWindowの所有者に対応させ、他のページの参照を残す欄は分離する。 |
| `command_edit_notice: Option<String>,` | 新State/SmallWindowの所有者に対応させ、他のページの参照を残す欄は分離する。 |
| `operation_tab: OperationCustomizeTab,` | 新State/SmallWindowの所有者に対応させ、他のページの参照を残す欄は分離する。 |
| `operation_edit: operation_customize::OperationEdit,` | 新State/SmallWindowの所有者に対応させ、他のページの参照を残す欄は分離する。 |
| `operation_view: operation_customize::View,` | 新State/SmallWindowの所有者に対応させ、他のページの参照を残す欄は分離する。 |
| `operation_assignment_keyboard_context: Option<crate::keymap::KeyContext>,` | 新State/SmallWindowの所有者に対応させ、他のページの参照を残す欄は分離する。 |
| `operation_keyboard_ctrl: bool,` | 新State/SmallWindowの所有者に対応させ、他のページの参照を残す欄は分離する。 |
| `operation_keyboard_shift: bool,` | 新State/SmallWindowの所有者に対応させ、他のページの参照を残す欄は分離する。 |
| `operation_keyboard_alt: bool,` | 新State/SmallWindowの所有者に対応させ、他のページの参照を残す欄は分離する。 |

## 4aの検証 (2026-12-27)

上の「未実施」は書いた時点の状態。コミット直前の作業ツリーで、関連テスト (操作カスタマイズ・部品の一覧・`dialog_stability`) 869件と、新しい画面の画像85件がすべて成功。旧試験の仕分け表は機械的な列挙で、削除の根拠にはしない。旧試験だけが守っていた約束は別の読み取り調査で洗い、4bで試験を足してから消す。


## 段4bの未完記録 (2026-12-27、未検証)

この差分ではAppの切り替え・旧コードの削除には到達していない。4b完了の記録ではない。
現状の持ち主は引き続き `App.operation_customize_state -> PreferencesState -> 旧OperationEdit/View`。
新画面は試験・画像からのみ呼び、その小さい窓は `screen::State.small`。

実装した部分:
- `app/main_drop.rs`: 表示中のGridFilesとGrid/TreeのFolderTransferを受け口で断る。
- `screen/input.rs`: 選んだキーだけの優先説明を既存のキャッシュから表示。重なりの種類の説明をhoverへ追加。
- `screen/detail.rs`: 重なりの種類の説明をhoverへ追加。
- `screen/table.rs`: 可視行だけ、詳しい説明・場所・4種類の割り当てをhoverと読み上げに追加。
- 新試験: `operation_screen_blocks_grid_and_folder_drops_until_closed`、
  `operation_screen_input_script_priority_is_specific_to_the_selected_chord`、
  `operation_screen_rows_expose_full_descriptions_and_all_four_assignments`。

削除ファイル0、削除試験0、画像場面削除0、PNG削除予定なし。旧計測はそのまま。
未実施: App切替、PreferencesStateの集約、共有/復元より前の入力所有と層の統合、共通モーダル表の整理、
旧側とdead_code許可の撤去、audit表11項目の試験移植、App保存/DB/配送の回帰試験、
dialog_stabilityの作り直し、既知許容とnextest/viewer_context_audit等の名前一覧の整理。
旧試験の期待は変更していない。ビルド・試験・画像生成は未実施。


## 段4b-1 App接続 (2026-12-27、未検証)

持ち主: App.operation_customize_state → PreferencesState.operation_screen → SmallWindow。
Appは保存・破棄・共有への結果だけを受け、保存時の外部変更との合わせは従来のoperation_customize_edited_bundleを使う。
State::newは初期値の写しと空のcacheを作り、一覧は最初の描画まで作らない。旧状態・実装は次の削除段のため残す。
製品に外部の閉じる要求が無いためAppのrequest_closeを削除。画面の破棄ボタンはscreen::request_closeを使う。既存の子の下書きは未決定ならSettingsに未書き込みなので、外部の閉じる要求で捨ててDiscard確認へ置き換える。
draft_changedの比較を削除し、State::dirtyだけを使う。環境設定所有のメニューはこの破棄判定に含めず、保存の合わせ方も変えない。
AppがIMEと復元・環境設定の子窓の受付を判定して1つのboolを渡す。背景は既存の共通モーダル表と覆うAreaで止める。この画面専用の背景Ui不可視化はしない。
共通モーダル表はshow_operation_customizeのみ。MiddleのAreaとForegroundのModalを使い、後で描く復元・通知を覆わない。

移植: section1202_inline_operation_editor_reopens_inside_parent_and_receives_input → operation_screen_key_picker_reopens_and_receives_input_through_app。
child_confirmationの破棄・タブ再開、primary_clickの保存/破棄、normal_wheelの取消/再開は新しい部品名・Stateを使う。
transfer・commit・agent・旧試験/安定性場面中の削除フラグ参照をSmallWindowへの参照に変更。
削除試験: operation_footer_changes_in_body_pass_through_real_window、operation_footer_keeps_geometry_through_capture_cancel_errors_and_completion_at_all_sizes、operation_input_capture_cancel_is_a_visible_notice_and_rejection_remains_an_error。
理由: 廃止したMeasuredFooterや旧InputCaptureの通知を実Windowで動かす試験で、新画面にはその部品が無い。環境設定のfooter試験と旧footerの純計測試験は残す。
追加: operation_screen_app_ime_preedit_does_not_accept_or_cancel_the_small_window。
ビルド・試験は未実施。旧コード削除と残る旧画面の試験の全面移植・新回帰群は後続2回の範囲。


## 2回目の差分と未完の項目 (2026-12-27、未検証)

最初の5点: 背景Uiのset_invisible/set_hiddenとApp初回request_discardを撤去。
keys_allowed=falseはTextInputを返すだけで前面窓・IMEのキーを消費しない。
復帰結果はwith_preferences_owned_settingsでメニューを保ち、比較・件数・文からメニューを除外。
operation_screen_reset_all_and_save_preserve_preferences_owned_menusを追加。
request_close_operation_customize_dialogは製品の呼び出し元が無いため削除。
transfer/commitの2試験は実際の破棄ボタンを押す形へ変更。外部closeの4組の試験は入口の廃止に合わせて削除。
キー受付: 復元は操作設定の共有画面も所有し、preferences_child_blocks_parentは環境設定から開始後も独立して残るセットアップ等の前面窓を含むため、既存の共通条件を使う。

計算の移動先: catalog.rs。Row/InputGroup、visible_assignment、一覧構築build、表示画面screens、既定の追加先select_targets。
引数はSettings/opened/filter/targetで、PreferencesStateを持たない。row_owner::stored_settingsは保存済みの所有者判定。
新画面のcache/addはこれらを直接使い、旧PreferencesStateの仮作成を撤去。旧側には従来呼び出しのための薄いアダプタが残る。

**旧側全撤去は未完。** この回の削除ファイル0、削除試験1 (operation_screen_app_close_requests_share_one_owner_for_all_four_states)。
operation_customize/tests.rsの試験は242件のまま (計算試験の全仕分けは未実施)。旧画像場面の削除とPNG削除名の一覧作成も未実施。
残存: by_input.rs / by_operation.rs / behavior.rs / edit.rs / cache.rs / snapshots.rsの旧画面実装。
controls.rs / mod.rs / right_drag.rs / key_status.rs / candidates.rs / families.rs / model.rsの旧描画・旧編集の関数、
PreferencesStateの旧operation_tab/view/edit/keyboard/command_edit/cache/revisionの欄、change.rsとscreen/mod.rsのdead_code許可。
理由: 旧側の呼び出し元と計算試験・他ページとの分離を完了していないため。これらを削除済みとは扱わない。
pages/preferences/transfer/hover計測・旧試験・旧snapshot登録・dialog_stabilityの旧場面/known許容・nextestとviewer_context_auditの名前整理も残る。
ビルド・試験・実機・画像生成は未実施。下へ操作が届くかの実行検査も未実施。


## 段4b-3 製品側の旧画面撤去 (2026-12-27、未検証)

削除ファイル (削除直前の行数):
- by_input.rs: 1,568
- by_operation.rs: 1,789
- behavior.rs: 81
- edit.rs: 325
- snapshots.rs: 551
- cache.rs: 136
- 合計6ファイル、4,450行。OperationCustomizeSnapshotの公開も削除。

mod.rsはaccess/Cell/CellKind/paint_cells/table_row/row_stepと幅・スクロールの補助だけを残す。
PreferencesStateの旧タブ・編集・一覧・キーボード修飾・誤り/通知・旧版番号/ツールチップキャッシュを撤去。
controls/candidates/model/key_status/families/right_drag/row_ownerからPreferencesStateを取る関数を撤去。
Proposal/Change/UnchangedReasonと旧書き込み・削除・復帰、旧候補順の自己試験、旧model自己試験を撤去。
候補のgrouped統合・重複名・検索語の計算試験はActionPickが使う計算なので残す。
change.rsとscreen/mod.rsのdead_code許可を削除。新画面と画像用公開はOperationScreenSnapshotだけ。

計算の行き先:
- catalog.rs: 一覧の行、所有者別の集約、保存済み値の可視性、既定の追加先。
- change.rs: 新しい側の変更・復帰・キー追加/削除。model::write_keysはその共有検証付き書き込みとして残す。
- model.rs: 入力・候補対象とresolve/引き継ぎ/共通値の読み取り。
- key_status.rs: Noticeとキーごとの優先説明。right_drag.rs: 入力の可用性/理由だけ。
- controls.rs: 新側のキー/パッド図、受付・説明と、環境設定の動画ホイール。画面や旧状態の持ち主ではない。

旧名のまま残すもの: CommandKeymapCache/command_keymapは環境設定の9か所のショートカット案内が使う。
保存済みKeymapSettingsの比較で更新し、旧operation_revisionや旧編集状態は使わない。
環境設定のEnter/Escにあったcommand_capture_waitingは旧OperationEditだけを見ていたため削除。
operation_script_*とその独立したキー取り込みは変更しない。
footer_state_testsは環境設定のCreative LUT入力待ちだけを扱い、operation: boolの枝も撤去。

迷って旧画面を残した物は無い。次回指定のtyping/construction/runtime/execution/known/animatedの文字列は今回は変更しない。
一覧用の新しい型が旧Viewを保持するつなぎも残さない。試験用のALL_SCREENSはNEW_ASSIGNMENT_SCREENSのconstへ変更。
コンパイル・試験・画像生成・実機は未実施。コンパイルの診断は設計担当へ引き継ぐ。


## 段4b・4回目: App の試験と名前の一覧 (2026-12-27、未実施)

- `cases_preferences/operation.rs`: App の入口で KeyPick、InputAdd（ボタン・方向）、GestureDraw、ActionPick、RightDrag、Confirm（外す・既定に戻す・破棄）の9場面。1600×900、1093×614、960×540（2.0）で、選択・検索・誤りの各段の窓と決定・やめるを比較する。親の Area は既存の画面試験が担当する。
- 旧い幅専用の分割・画面群・親 Window の追跡・専用許容6つと自己試験2つを撤去。一般の削除確認の動画時間による検査と、環境設定の検査は残す。
- `screen/tests_app.rs`: 共通の App 器から実際の入口、保存、DB の読み直しまでを通す。typing と construction の一覧は現行の4入力欄と9窓へ更新。shortcut_literal の消えたパスを現行の描画へ更新。
- 新しい試験:
  - `operation_screen_app_legacy_ids_and_unreadable_keys_survive_save_and_unrelated_edit`
  - `operation_screen_app_assignments_save_reload_and_resolve`
  - `operation_screen_app_external_bundle_save_and_close_keep_untouched_groups`
  - `operation_screen_app_share_closes_parent_and_its_draft`
  - `operation_screen_app_ime_parent_and_small_window_keep_their_owner`
  - `operation_screen_app_transfer_three_phases_preserve_capture_and_resume_after_close`
  - `operation_screen_app_symbol_twins_remove_and_add_only_the_chosen_chord`
  - `operation_screen_app_japanese_vk_bb_round_trips_every_modifier_combination`
  - `operation_screen_app_all_key_diagnostics_are_japanese`
  - `operation_screen_app_filters_match_names_descriptions_places_aliases_and_lowercase_keys`
  - `operation_screen_app_wheel_widgets_save_reload_and_drive_seek_pixels`
  - `operation_screen_app_idle_tabs_and_small_windows_do_not_request_continuous_repaint`
  - `operation_screen_app_text_entry_matches_a_direct_field_each_frame`
  - `operation_screen_app_cover_blocks_real_grid_pointer_wheel_and_navigation`

- 追加しなかった既存検査: `operation_customize_always_reopens_on_the_first_tab`、`operation_screen_app_ime_preedit_does_not_accept_or_cancel_the_small_window`、`operation_screen_blocks_grid_and_folder_drops_until_closed`、`operation_screen_input_script_priority_is_specific_to_the_selected_chord`、`operation_screen_rows_expose_full_descriptions_and_all_four_assignments`。三者の保存の合わせ方は `preferences_operation_customize_external_bundle_survives_untouched_ok`、`preferences_operation_customize_external_bundle_closes_without_discard_prompt`、`preferences_operation_customize_local_wheel_edit_keeps_external_ring_changes`、`preferences_operation_customize_edited_groups_win_over_external_bundle` も残す。
- 読み取った制限: 同じ種類を外部と下書きの両方で変えた場合は、今までどおり下書きの種類全体が優先され、外部の同じ種類の追加が残らない場合がある。製品は変更していない。実行結果・所要時間・実機の IME は未実施。

旧い試験の仕分け表に挙げた名前は削除の記録であり、実行対象の一覧ではない。4回目の名前の照合では、対象にした旧い6ファイルから消えた231件について、`.config` と `scripts` に試験名の残りは無かった。ほかの文書の過去の計測は書き換えず、場面を消した旨を1行追記した。

新しい安定性の試験は `dialog_stability_operation_screen_` に `key` / `button` / `direction` / `gesture` / `action` / `right_drag` / `remove` / `reset` / `discard` を続けた9件。場面の固定の集合は `dialog_stability_operation_screen_small_window_inventory_is_exact`、4入力欄の集合は `typing_operation_screen_inventory_names_every_current_input_once` が担当する。

## 段4b の結果 (2026-12-27)

- 関連テスト 2785 件・画像 127 件がすべて成功、viewer_context_audit も成功。実機は未確認。上の「未実施」は書いた時点の記録。
- 最初の流しで落ちた 17 件はどれも試験側 (本棚の場所を渡していない、初回設定の窓が重なる、変化の目印が無い、消えた文字列の許可が残っている等) で、製品側は直していない。
- 安定性の場面の段は 2 つ (選んだ後・別の値) に減らした。中身の変わらない確認 3 つ (外す・既定に戻す・破棄) には段が無い。
- 設定の取り込みの説明の窓では、試験から Enter を送らない (本物のファイル選択が開き、人を待って止まる)。
- 外側の変更が残らない場合がある件は v6.6.0 と同じ動きで、§1.1340 としてバックログに載った。


## 段5・1回目 (未検証)

- 候補と親の検索語・説明・別名・画面名・リング名を controls の語彙へ集約し、候補では構築時に保存する。前後の空白を無視する。
- 番号の行の説明を1回にし重なりを保つ。キーの結果の競合・誤りは詳細と同じ警告色、選んだキーに重なりが無い時の知らせは、別のキーの重なりにかかわらず普通の色。
- 受付の理由を具体的に表示し、同じ理由は1回。キー図の色と説明は、画面のキャッシュを作る時に一度だけ作ったキー別の操作一覧を読む（段5・3回目でHashSetを置き換え）。並びはKeyAction::all()順。hoverと読み上げは同じ関数を使い、全操作の再走査をしない。窓が持つのはArcの参照だけ。表の全文には画面ごとの非動作理由を含める。表の描画用の色・幅・並びは変更しない。
- 取り込み待ち（指摘7）はこの回では見送り（段5・2回目で、処理中の開く要求を断る形に変更して実装）。閉じる時は SettingsRestoreState の置き換えで受信口を破棄し、処理中は poll が50msの再描画を予約する。読み込み・比較・書き出しも同じ受信口で待てる。ただし update_phases.rs では操作画面の後に復元窓を描き、PreparedApply の完了側とそのworkerには再描画要求がない。受信したフレームで先に操作画面を待機させると、次の描画を保証できない。新しい待機を入れる前提が足りないため、製品とchannel試験は今回足していない。完了時の再描画の扱いを決めてから実装する。
- 試験（実行は未実施）:
  - `operation_screen_candidate_vocabulary_and_trim_match_the_parent_search`
  - `operation_screen_family_description_keeps_conflict_and_assignment_details`
  - `operation_screen_key_result_paints_conflicts_and_errors_in_warning_color`
  - `operation_screen_held_input_reason_is_specific_and_painted_once`
  - `operation_screen_diagram_descriptions_follow_modifiers_and_empty_keys`
  - `operation_screen_mixed_assignment_full_text_names_inactive_screens_and_reasons`
  - `operation_screen_raw_changed_keys_filter_restores_only_its_operation`
  - `operation_screen_grouped_aliases_mark_old_and_new_values_and_write_canonical_ids`
  - `operation_screen_direct_unavailable_saved_button_can_be_removed`
  - `operation_screen_play_pause_default_and_manual_image_condition_survive_decision`
  - `operation_screen_unchanged_frames_reuse_rows_conflicts_and_keymap`
  - `operation_screen_plain_arrow_notice_keeps_ordinary_text_color`

コンパイル・試験・画像生成・実機は未実施。保存・実行の変更と新しい永続状態はない。


## 段5・2回目 (未検証)

- 右ドラッグ開始位置のチェックを「一覧: リングやジェスチャの操作を、右ドラッグを始めた所のファイルに行う」、有効時の説明を「(オフのときは、選択中のファイルに行います)」へ変更。MCP の項目名と試験の文字もそろえた。有効条件・保存項目・既定・無効時の文は変更しない。
- `operation_screen_settings_grid_explanation_keeps_its_height_when_enabled_changes` に1093×614と960×540（2.0）で全文の描画・クリップ・クリック範囲と変更値の検査を追加。`select_grid_option_label_describes_the_operation_target` で案内の項目名を見る。
- 操作設定の処理中で下書きが無い時は、開く要求を取り消し、既存の警告を1回だけ出す。状態や再描画の予約は追加しない。`operation_screen_processing_rejects_open_once_and_reopens_after_apply_or_close` は拒否・PreparedApply の反映後の再試行・Escで閉じ受信口を捨てた後の再試行をAppの入口で見る。
- 終了経路: 通常の閉じる/Esc、復元結果の回復可能な失敗で閉じる、成功/終了失敗から終了、Remoteの終了はSettingsRestoreStateを初期値へ置き換える。開き直す入口も受信口を破棄する。環境設定取り込み完了（preferences/transfer.rs）は受信口を直接消さないが、操作処理中は取り込み入口が無効で、取り込み中は親が無効になるため同時開始できない。テストによるflagの直接変更は製品の終了経路に含めない。この経路は変更しない。
- Enabled/Disabled を使う4試験だけに、egui-winit の実入力を再現する旨の `expect(deprecated)` を付けた。

コンパイル・試験・画像生成・実機は未実施。指定済みのspec・keymap-spec・redesign本体・マニュアル、過去の変更履歴は変更しない。


段5・3回目（未検証）: `used` は `key_owners: Arc<HashMap<Chord, Vec<KeyAction>>>` に置き換え、別の所有物は足さない。色はキーの有無、説明は値の一覧から作る。従来と同じく、利用者向けでない操作は説明には含めない。選んだ1キーの結果などの逆引きはそのまま。`operation_screen_diagram_descriptions_follow_modifiers_and_empty_keys` を、0件・1件・複数件・順序・hoverとの一致・繰り返し描画でのmap/keymapのArc同一性まで拡張した。`operation_screen_unchanged_frames_reuse_rows_conflicts_and_keymap` にもmapの同一性を含めた。コンパイル・試験は未実施。

## 段5 のコードの結果 (2026-12-27)

- 関連テスト 2799 件・画像 127 件がすべて成功。実機は未確認。上の「未検証」「未実施」は書いた時点の記録。
- 画像の変化は 13 枚で、キーの重なり・使えないキーの文の警告色と、右ドラッグ開始時の選択の文言だけ。
- 流して見つかった製品側の誤りは 1 件: 同じ操作の別のキーに重なりがあると、関係のない矢印の説明まで警告色になっていた。色分けを無くした。
- §1.1340 は「操作の設定の処理中は開かずに知らせを出す」形で防いだ。新しい状態は足していない。

## 仕上げのレビューで直したこと

- A・B: `row_owner::resolved_target` へ保存元からの行の所有者計算を集約。呼び出しはcatalog::build、stored_settingsのボタン・リング・ジェスチャ、gesture::occupied。候補のtarget/acceptsは従来どおり表示先。共通の実行可否はcommon_execution、引き継ぎ名はinherited_labelへ集約し、入力の表・結果・候補で共用。
- C: 同じ系列か同じ操作かの比較で、選択の保持と色を統一。絞り込みで消えた候補・特別行はキーの下書きごと選択を消す。
- D: 実効キーの読取りで重複を飛ばし、remove_keyは残る実効キーを書くだけの非失敗の関数に。blocked_peerとKeyError::Peerを削除。既存の重複相手の試験は成功して残りを保つ検査へ改名。
- E・F: 描き直しは形の変更と保存先ごとの操作を表示。入れ替えの案内は占有時だけ。左の要約は追加画面・共通の保存値も反映し、選択中の未登録の形も名前の幅へ含む。外す確認は連動する画面を含み、リング追加は高さ550へ。Unselectedは削除。
- G〜J: ジェスチャの順番を無視する比較、条件の注記、修飾つきEnterの取り込み、Inspectのcache逆引き、働いていない割り当ての絞り込み。条件は730pt未満の入力表ではhover・読み上げへ回す。描画用cacheの既存の破棄経路で用途の変更を反映。
- 試験: `operation_screen_review_` で始まるinherited_owner、common_names、filtered_choices、duplicate_keys、restore_gesture_order、saved_conditions、modified_enter、redraw、summaryの9本を追加。PageLinkの既存試験は、未選択もLinkedという設計へ更新。
- 検収で足した直し: 詳細の行は理由だけでなく条件も同じ画面だけをまとめる (画像と動画に同じ操作がある時に、画像だけの条件が動画にも付いていた)。修飾つき Enter は Enter のイベント自身の修飾キーで判定する。使われなくなった model::gesture_rows と controls::right_drag_context_for_ring_context を削除。
- 結果: 関連テスト 2809 件・画像 127 件が成功。画像は 23 枚が変わり、画像と同じ編集画面の表示、未選択の時の「画像 (ページ一覧も同じ)」、リングの 8 方向が収まる高さ、保存後の条件の文によるもの。実機では未確認。

## 再確認のレビューで直したこと

- 候補の系列計算をRow.ownerへ統一。保持・色・番号で共用し、同一操作の行を選択色で優先する。選んだ系列は1回だけ求め、全候補の文字列や割り当ては再計算しない。
- 実際に画像を引き継ぐ編集画面だけで6画面のまとめを判断。
- キーの取り込み時に修飾キーを同期し、Enterより前の通常キーを優先。
- 編集共通に保存されているが誰も引き継がない操作を、既存のcatalog計算で保存元の行として残す。空の影響画面を持つ共通行の名前・理由・×・inactiveを扱い、screens[0]を除去。共通の理由は入力側と共用。
- 画面の絞り込みにInputGroup.screensの割り当てを含める。K2（表示と結果の一致）に沿う。
- `operation_screen_recheck_` の native_families、mixed_image_inheritance、inspect、shadowed_common、screen_filter の5試験を追加。既存の番号変更試験は保存まで通す形へ変更。
- 検収で足した直し: `Chord::key_modifiers` を crate 内へ公開。試験は、同時のキーを同じコマへ入れる・候補の検索語を操作の名前にする・編集画面でも使える操作 (右に90度回転) を使う形へ直した。編集画面に個別に付けた画像の操作は、回転のように画面ごとのキーの持ち主が異なる時は別の行になる。「フォルダ履歴を戻る」のように持ち主が共通なら同じ行に混ざる。試験は両方の保存値からホイールクリックの行を求める。
- 結果: 関連テストと画像 127 件が成功し、変わった画像は無い。実機では未確認。

再確認の追補: 候補の保持・色はvisible/specialから選ぶ1行に統一しexact_visibleを削除。Windowsの取り込みは最初の非繰り返しだけを採用し、決定用のEnterの情報も同じ列から読む。修飾キーは解除時も保持状態を更新し、新しい押下だけで選び直す。編集共通の補足に保存元・理由を表示し、短い理由を同じ関数とnote_widthへ追加。
試験: mixed_image_inheritanceの材料をGridHistoryBackとImageRotateRightの両方にし、ホイールクリックで行を限定。直接作ったRowと誤った説明を削除。`operation_screen_recheck_current_number_never_represents_a_different_selection`、`operation_screen_recheck_windows_capture_uses_first_nonrepeat_edge_and_native_order`（Windows限定）、`operation_screen_recheck_modifier_releases_preserve_the_chord_until_a_new_press`、`operation_screen_recheck_shadowed_common_description_names_the_source_and_reason`を追加。既存の編集共通の描画試験は狭い時の理由へ期待を更新。

mov77の置き換え: mov76で足したenter_facts・capture_modifiers・capture_modifier、controlsのpoll_command_chord_capture・CommandChordCapture・is_win32_modifier_keyを削除し、screen/key_press.rsのPress作成と純粋なdecideへ統一。KeyPick.egui_heldだけを追加し、egui列作成側が終了時の修飾状態で更新。選択中の組modifiersは離しでは変更しない。
Windowsの通常押下が無い時だけegui通常キーを補い、修飾押下はWindows列だけを使う。採用後は両列の通常押下・繰り返しを取り除くため、補った同じ押下を次のコマへ保持しない。eguiの修飾差もegui_held更新で二重計上しない。A・D・Eの製品・試験は維持。
試験: key_press/tests.rsへdecideの全用途の順序表、egui変換表、Windows変換表、コマをまたぐ解除の4試験を追加。eguiイベントには右左の区別が無いため、右Ctrlの名前は純粋な表とWindowsの表・窓で見る。対象外キーの元の文は経路別のまま、表では断りという結果と修飾状態を照合。窓のWindows入力試験と修飾解除試験は残す。表と重なるoperation_screen_review_modified_enter_and_simultaneous_key_edges_are_capturedとoperation_screen_recheck_inspect_keeps_simultaneous_chords_and_earlier_key_winsは削除。RawInput.modifiersの4か所をModifiersChangedへ修正。

検収の追補: KeyPick Capture以外へ足したnative_enterを削除し、Enterはegui eventsだけへ復帰。復帰表の空の現在値を「なし」にし、読める同値の上書きは表・件数から除いて写しへ残す。Inspectの案内と文字欄の読み上げ名を用途別に。右修飾はKeyEdgeの共通VK＋extended/scan_codeをmodifier1か所で判定（既存の左右復号関数は無し。メッセージ復号のkey_edge_from_messageは非公開なので、試験は同じフィールドの列から行う）。選択色の試験の使用中番号は20へ変更。
追加試験: operation_screen_settings_reset_omits_inert_keys_and_names_empty_and_unreadable_values、operation_screen_recheck_inspect_and_assign_prompts_name_their_purpose、operation_screen_recheck_native_modifier_sides_follow_message_fields_and_altgr。窓の右Ctrlも共通VK＋extendedに更新。

結果 (2026-12-28): 関連テスト 2827 件が成功し、画像 127 件に変わったものは無い。独立レビューは Astra の再確認 (REVISE、P2 3・P3 2) と、その直しへの Sol / xhigh の確認 (REVISE、P2 1・P3 1) までで終え、最後の直し (右の修飾キー、既定へ戻す窓、案内の文) は設計担当が差分とテストで検収した。実機は、直す前の `d9be05d5c` で確認 A が期待どおり 44・違う 1 (再生速度の件で割り当ての外)。直した版は未確認。
