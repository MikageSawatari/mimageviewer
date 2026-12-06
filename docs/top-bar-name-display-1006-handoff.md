# §1.1006 実装・共有 runner 引き継ぎ

2026-12-06。正本は [設計 r2](top-bar-name-display-1006-plan.md)。この記録は実装と未実施の検証対象だけを扱う。

## 変更ファイル

| ファイル | 要点 |
| --- | --- |
| `src/settings.rs` | `TopBarNameDisplay` の 3 候補・Unknown、既定値、sanitize、手書き default、永続化の回帰 |
| `src/settings_transfer.rs` | 転送分類、非既定 fixture、未知値拒否、書き出しキー数 188 → 189 |
| `src/settings_transfer/stage1.rs` | 3 候補と表示名、行数 247 → 248 |
| `src/ui_dialogs/preferences/pages.rs` | ComboBox、対象と passive の例外の説明 |
| `src/ui_dialogs/preferences/search_index.rs` | 検索 anchor とキーワード、検索回帰 |
| `src/ui_dialogs/preferences.rs` | 共通 snapshot fixture、環境設定の実 OK / Cancel・保存・バー描画の回帰 |
| `src/lib.rs` | integration snapshot fixture の再公開 |
| `src/ui_fullscreen/draw_icons.rs` | item / 論理 source から full / short を一度に作る純関数 |
| `src/ui_fullscreen.rs` | frame / 相方の運搬、pass 開始時の選択、単ページ hover、passive hover、既存 fixture の追加フィールド・引数 |
| `src/ui_fullscreen/top_bar_name_tests.rs` | 文字列・面別選択・F11 境界・描画 / hover / 狭幅・passive の回帰 |
| `src/app.rs` | passive snapshot の 3 builder・Clone・deferred view で full を運搬 |
| `src/app/tests.rs` | snapshot の回帰、既存 snapshot literal のフィールド追従 |
| `src/app/viewer_context_registry.rs` | 共有テスト用 snapshot fixture のフィールド追従 |
| `src/ui_fullscreen/overlay_navigation_tests.rs` | 共有 frame fixture のフィールド追従 |
| `tests/ui_snapshot.rs` | 設定行の明暗・狭幅の 2 定義 |
| `htdocs/mimageviewer/manual/settings.html` | 3 択、hover、F12 / F11、passive 等の対象範囲 |
| `htdocs/mimageviewer/manual/fullscreen.html` | 上部バーの説明と設定項目へのリンク |
| `docs/display-pipeline.md` | 名前生成・運搬・描画先選択の境界 |
| `docs/spec.md` | 名前表示の振る舞いと設定仕様 |
| `docs/detached-rework-plan.md` §11 | 触れた範囲・変えないもの・回帰名のみ |

## runner の選択

実装担当は cargo のビルド・check・clippy・テストを一切実行していない。
関連 lib の入口は次の filter。共有 fixture に触れた既存テストも含め、初回はこの範囲を使う。

```text
-E 'test(/top_bar_name|location_display_|spread_top_bar|settings_transfer::|still_window_mode_key_tests::|viewer_context_registry::|ui_fullscreen::tests::|ui_fullscreen::specified_scale_consumer_tests::|ui_fullscreen::overlay_navigation_tests::|ui_dialogs::preferences::search_index::tests::/)'
```

統合テストの対象は `--test integration` の次の filter。

```text
-E 'test(/ui_snapshot::top_bar_name_display_preferences_/)'
```

新規 PNG は未生成。共有 runner で `UPDATE_SNAPSHOTS=1` により生成し、明暗・長い選択肢・狭幅の説明の折り返しを目視した後、更新指定なしで比較する。
既存の閲覧表示ページ全体を描く fixture についても、今回の行追加による差分を確認する。
interactive 実機検証・検証バイナリは今回の実装担当の実行範囲に含めていない。

## 追加したテストの完全名

```text
settings::tests::top_bar_name_display_defaults_unknown_and_json_roundtrip
settings::tests::top_bar_name_display_db_missing_unknown_and_roundtrip
settings_transfer::tests::top_bar_name_display_transfer_and_stage1_choices_validate_all_modes
ui_dialogs::preferences::tests::top_bar_name_display_preferences_ok_updates_bar_cancel_preserves_and_db_roundtrips
ui_dialogs::preferences::search_index::tests::top_bar_name_display_search_reaches_its_anchor
ui_fullscreen::top_bar_name_tests::top_bar_name_policy_covers_all_modes_and_surfaces
ui_fullscreen::top_bar_name_tests::top_bar_name_logical_paths_cover_nested_zip_epub_japanese_and_media
ui_fullscreen::top_bar_name_tests::top_bar_name_single_and_spread_draw_short_and_hover_full_with_info
ui_fullscreen::top_bar_name_tests::top_bar_name_hover_stays_left_of_buttons_at_narrow_widths
ui_fullscreen::top_bar_name_tests::top_bar_name_f11_keeps_pass_selection_until_next_pass_in_both_directions
ui_fullscreen::top_bar_name_tests::top_bar_name_active_detached_and_main_resolve_own_surface
ui_fullscreen::top_bar_name_tests::top_bar_name_frame_partner_and_loading_keep_full_and_short
ui_fullscreen::top_bar_name_tests::top_bar_name_passive_bar_keeps_short_and_hover_full_with_dimensions
app::tests::still_window_mode_key_tests::top_bar_name_passive_snapshot_clone_and_deferred_keep_both_names
ui_snapshot::top_bar_name_display_preferences_light_full
ui_snapshot::top_bar_name_display_preferences_dark_window_narrow
```

## 既存テストの変更

次の 7 件は新しい純関数の引数と full / short に追従した。先頭 5 件の full の期待は維持し、short の検査を加えた。
末尾 2 件は folder が空でも item のフルパスを使う設計 §3.2 に従い、旧名
`location_display_empty_base_falls_back_to_filename` / `location_display_empty_base_zip_falls_back_to_entry`
から改名して期待を変更した。ZIP でも書庫の場所を落とさない。既存テストの削除・弱体化は行っていない。

```text
ui_fullscreen::tests::location_display_regular_image_joins_folder_and_filename
ui_fullscreen::tests::location_display_regular_image_handles_trailing_separator
ui_fullscreen::tests::location_display_zip_image_uses_arrow_separator
ui_fullscreen::tests::location_display_pdf_page_shows_page_number
ui_fullscreen::tests::location_display_uses_override_path_for_converted_archives
ui_fullscreen::tests::location_display_empty_base_keeps_item_full_path
ui_fullscreen::tests::location_display_empty_base_zip_keeps_archive_and_entry
```

次は設定数・転送候補の追加に追従したもの。

```text
settings_transfer::tests::all_settings_fields_are_classified
settings_transfer::tests::bad_items_skip_without_echo_or_default_substitution
settings_transfer::stage1::tests::stage1_has_every_export_key_and_unique_keys_and_real_anchors
```

次は既存の期待を変えず、snapshot / frame literal の文字列フィールドだけを追加した直接のテスト。

```text
ui_fullscreen::tests::frozen_direct_rotated_trim_uses_the_underlay_quad_and_trimmed_uv
ui_fullscreen::tests::navigator_consumption_still_updates_side_panel_hover_latches
ui_fullscreen::tests::continuous_touch_drag_keeps_terminal_delta_and_next_tap_while_mouse_stays_unchanged
ui_fullscreen::tests::touch_panel_dismiss_release_clears_suppression_and_next_drags_pan
ui_fullscreen::tests::fullscreen_right_drag_left_cancel_consumes_release_and_keeps_normal_click
ui_fullscreen::tests::spread_top_bar_keeps_ai_model_for_both_page_rows
app::tests::still_window_mode_key_tests::ensure_window_id_rejects_id_of_parked_window
app::tests::still_window_mode_key_tests::parked_live_activation_clears_ghost_linked_session
app::tests::still_window_mode_key_tests::delete_closes_parked_live_media_window_and_purges_resume
app::tests::still_window_mode_key_tests::removed_path_release_closes_only_matching_still_windows
app::tests::still_window_mode_key_tests::rename_completion_rehydrates_matching_parked_bundle
app::tests::still_window_mode_key_tests::parked_live_music_window_blocks_music_state_clear_on_non_media_open
app::tests::still_window_mode_key_tests::parked_live_media_context_owns_video_polling
app::tests::still_window_mode_key_tests::parked_live_still_context_does_not_steal_main_video_polling
app::tests::still_window_mode_key_tests::passive_detached_book_window_reactivation_reopens_descriptor_in_active_context
app::tests::still_window_mode_key_tests::reactivating_passive_detached_book_preserves_current_active_window_placement
app::tests::still_window_mode_key_tests::reactivating_independent_pdf_keeps_detached_context_out_of_embedded_mode
app::tests::still_window_mode_key_tests::detached_runtime_placement_tracks_park_resume_park
app::tests::still_window_mode_key_tests::initial_placement_detached_resume_restored_zero_pan_explicitly_clears_request
app::tests::still_window_mode_key_tests::parked_live_audio_window_is_identified_for_minimal_live_display
app::tests::still_window_mode_key_tests::detached_mode_change_closes_active_passive_and_parked_live_music
app::tests::still_window_mode_key_tests::activating_parked_live_media_restores_video_session
app::tests::still_window_mode_key_tests::activating_parked_live_media_closes_linked_active_window_in_off_mode
app::tests::still_window_mode_key_tests::new_media_open_closes_existing_parked_live_window
app::tests::still_window_mode_key_tests::parked_live_poll_preserves_user_continuous_mode
app::tests::still_window_mode_key_tests::parked_live_native_activation_waits_until_passive_render_handoff
app::tests::still_window_mode_key_tests::parked_hwnd_liveness_recreation_returns_to_activatable_parked
app::tests::still_window_mode_key_tests::deferred_activation_queues_until_next_root_frame
app::tests::still_window_mode_key_tests::deferred_placement_event_rejects_default_geometry_on_app_side
```

共有 helper の変更は `app::tests::contextless_test_window`、
`app::viewer_context_registry` の `App::push_window_context_for_test`、
`ui_fullscreen::tests::{navigator_test_frame_state, fullscreen_top_bar_render_for_test, spread_popup_test_frame}`、
`ui_fullscreen::specified_scale_consumer_tests::fit_popup_frame_with_input`、
`ui_fullscreen::overlay_navigation_tests::frame`。追加フィールドまたは `show_full_path=true` の引数だけに追従し、既存の期待は維持した。

## 設計との差・判断・別件

- 振る舞いは設計 r2（作業中の追補を含む）に従う。PDF / EPUB の短い表示は `Page N`、読込中は full、passive の表示はファイル名のまま。
- folder が空または leaf と無関係な一覧の full は、item のフルパスになる。既存の basename だけの表示から変わる意図した修正。
- 描画行を共通 helper へ切り出し、製品と同じ paint / hover を headless 回帰で使う。環境設定の回帰用の接続だけは cfg(test)。
- `apply_detached_viewer_borderless_target` は pass 中に applied 値を書き換えるが、既存の interlude がその pass のバー描画前に return する。新しい状態・装飾手順は追加していない。
- §1.344 の `resolved_still_chrome()` は引き続き上部バー直前で解くため、F11 受付フレームで描画先と食い違い得る。今回は未修正。
- `docs/top-bar-name-display-1006-plan.md`、`docs/next-release-backlog.md`、`docs/name-part-1000-plan.md` に作業中の別セッションの変更を確認した。実装担当はこれらを編集・復元していない。

## 実行した検査

- `cargo fmt`（引数なし）: 終了コード 0。
- `python scripts/check_ui_glyphs.py`: `ok: no dangerous glyphs found in UI strings.`、終了コード 0。
- `git diff --check`: 終了コード 0。
- cargo のビルド・テスト・check・clippy、実製品の起動、検証バイナリのビルド、commit / branch の変更は未実施。
