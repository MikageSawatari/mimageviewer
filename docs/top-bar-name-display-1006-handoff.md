# §1.1006 実装・共有 runner 引き継ぎ

2026-12-06 実装、2026-12-07 追補。正本は [設計 r2](top-bar-name-display-1006-plan.md)。この記録は実装と未実施の検証対象だけを扱う。

## 変更ファイル

| ファイル | 要点 |
| --- | --- |
| `src/settings.rs` | `TopBarNameDisplay` の 3 候補・Unknown、既定値、sanitize、手書き default、永続化の回帰 |
| `src/settings_transfer.rs` | 転送分類、非既定 fixture、未知値拒否、書き出しキー数 188 → 189 |
| `src/settings_transfer/stage1.rs` | 3 候補と表示名、行数 247 → 248 |
| `src/ui_dialogs/preferences/pages.rs` | ComboBox、対象と passive の例外の説明。追補でラベル先行の折り返し行・幅指定・選択文の省略へ変更 |
| `src/ui_dialogs/preferences/search_index.rs` | 検索 anchor とキーワード、検索回帰 |
| `src/ui_dialogs/preferences.rs` | 共通 snapshot fixture、環境設定の実 OK / Cancel・保存・本番描画入口までの回帰。追補で狭幅の配置回帰を追加 |
| `src/lib.rs` | integration snapshot fixture の再公開 |
| `src/ui_fullscreen/draw_icons.rs` | item / 論理 source から full / short を一度に作る純関数 |
| `src/ui_fullscreen.rs` | frame / 相方の運搬、pass 開始時の選択、単ページ hover、passive hover、既存 fixture の追加フィールド・引数。追補でテスト専用の描画・選択入口を撤去 |
| `src/ui_fullscreen/top_bar_name_tests.rs` | 文字列・面別選択・F11 境界・描画 / hover / 狭幅・passive の回帰。追補で本番の ROOT / immediate child を動かす入力・描画 fixture を共有 |
| `src/ui_fullscreen/depth_panel_tests.rs` | 追補: `draw_bar` の `show_full_path=true` 引数を追従。既存の期待は維持 |
| `src/ui_fullscreen/depth_slideshow_tests.rs` | 追補: `assert_panorama_hover_bar_hides_playback` の同引数を追従。既存の期待は維持 |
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
共有 runner の 1673 件中 2 件失敗への追補後は、まず次の 3 件を再実行する。
最初の 2 件は失敗したテスト、最後の 1 件は同じ `TopBarNameViewer` を使う環境設定の回帰。

```text
-E 'test(/all_settings_fields_are_classified|top_bar_name_f11_keeps_pass_selection_until_next_pass_in_both_directions|top_bar_name_display_preferences_ok_updates_bar_cancel_preserves_and_db_roundtrips/)'
```

2026-12-07 の追補は、まず次の lib filter を使う（引数追従した既存の深度 HUD fixture を含む）。

```text
-E 'test(/top_bar_name|depth_panel_tests::|depth_slideshow_tests::/)'
```

関連 lib の入口は次の filter。共有 fixture に触れた既存テストも含め、初回はこの範囲を使う。

```text
-E 'test(/top_bar_name|location_display_|spread_top_bar|settings_transfer::|still_window_mode_key_tests::|viewer_context_registry::|ui_fullscreen::tests::|ui_fullscreen::specified_scale_consumer_tests::|ui_fullscreen::overlay_navigation_tests::|ui_dialogs::preferences::search_index::tests::/)'
```

統合テストの対象は `--test integration` の次の filter。

```text
-E 'test(/ui_snapshot::top_bar_name_display_preferences_/)'
```

共有 runner が新規 PNG 2 枚を生成したとの統括の報告があり、2026-12-07 の着手時に未コミットの 2 ファイルを確認した。
統括が狭幅画像でラベルの縦崩れを観測したため renderer を修正した。実装担当は PNG を編集・削除していない。
その後、統括から関連 1673 件中 1671 件成功・2 件失敗、snapshot 2 枚は再生成・目視で問題なしとの報告を受けた。
この再追補は設定行の描画を変えず、PNG は変更しない。実装担当によるテスト実行・画像の目視ではない。
既存の閲覧表示ページ全体を描く fixture についても、今回の行追加による差分を確認する。
interactive 実機検証・検証バイナリは今回の実装担当の実行範囲に含めていない。

## 追加したテストの完全名

```text
settings::tests::top_bar_name_display_defaults_unknown_and_json_roundtrip
settings::tests::top_bar_name_display_db_missing_unknown_and_roundtrip
settings_transfer::tests::top_bar_name_display_transfer_and_stage1_choices_validate_all_modes
ui_dialogs::preferences::tests::top_bar_name_display_preferences_ok_updates_bar_cancel_preserves_and_db_roundtrips
ui_dialogs::preferences::tests::top_bar_name_display_preferences_narrow_rows_keep_label_and_combo_single_line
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

## 2026-12-07 の通しテスト・引数監査・狭幅の追補

設計 r2 と製品の表示選択の位置は変えない。今回の変更ファイルは `src/ui_fullscreen.rs`、
`src/ui_fullscreen/top_bar_name_tests.rs`、`src/ui_fullscreen/depth_panel_tests.rs`、
`src/ui_fullscreen/depth_slideshow_tests.rs`、`src/ui_dialogs/preferences.rs`、
`src/ui_dialogs/preferences/pages.rs` とこの引き継ぎ文書。

通しテストが通る本番経路は次のとおり。

```text
環境設定の実 UI 編集 → OK / Cancel（破棄して閉じる）
  → App::render_fullscreen_viewport
  → App::render_fullscreen_viewport_with_outcome
  → pass 開始時の embedded / top_bar_name_shows_full_path
  → 実際の ROOT または show_viewport_immediate の child pass
  → App::draw_fs_hover_bar（本番呼び出しの show_full_path）
  → App::draw_fs_top_bar_page_infos → 出力された上部バーの Text shape
```

`draw_top_bar_name_for_test` は撤去した。共有 fixture `TopBarNameViewer` は入力の配送と paint の採取だけを行い、
表示選択を計算しない。環境設定の回帰は、初期 full → ファイル名のみを編集して OK → short を検査し、
その後 full への編集を Cancel → short を維持することを、同じ App と本番描画入口で検査する。
DB の保存・items generation 維持も引き続き検査する。

F11 の回帰も同じ本番入口を使い、実際の `egui::Event::Key(F11)` を表示中の viewport に配送する。
`handle_fs_key_input` / `handle_fs_key_input_with_operation` が実効 `FsToggleWindowMode` を受け、
`toggle_egui_viewer_window_mode_for_input` → `toggle_still_window_mode` で切り替える。
ウィンドウ → 全画面は受付 pass が short・次が full、全画面 → ウィンドウは受付 pass が full・次が short。
切替後の presentation と embedded の値も検査する。テスト側が先取りした表示 bool や直接の toggle 呼び出しは使わない。
egui の immediate renderer は専用テスト thread だけに置き、ROOT / child は headless な pass で、実製品の窓を開かない。
`max_passes=1` は受付 pass と次の宛先 pass の出力を別々に観測するための fixture 条件で、製品設定は変えない。

既存の引数だけ追従したテストの完全名（共有 helper の利用者）は次のとおり。期待は変えていない。

```text
ui_fullscreen::depth_panel_tests::depth_panel_bar_presence_active_geometry_and_pointer_requests
ui_fullscreen::depth_panel_tests::depth_panel_bar_and_keys_share_saved_toggle_and_close_preserves_preference
ui_fullscreen::depth_panel_tests::depth_panel_hidden_next_frame_routes_old_body_to_mouse_follow_and_ctrl_focus
ui_fullscreen::depth_panel_tests::depth_panel_bar_snapshot_visible_and_hidden
ui_fullscreen::depth_slideshow_tests::gpu_tests::depth_slideshow_hud_exposes_play_but_keeps_overflow_hidden
```

`rg` で `src`・`tests`・`crates` の Rust ファイルを横断し、呼び出しと構造体リテラルをすべて列挙した。
ソース上の引数の数も確認し、`draw_fs_hover_bar` の本番 1 + テスト 5 の呼び出しすべてが 73 引数、
`draw_fs_top_bar_page_infos` が 8、`compute_top_bar_location_text` が 3 であることを照合した。
frame state 9 / page info 5 / snapshot 29 / deferred view 2 の計 45 リテラルは新しい文字列フィールドを持つ。
これは静的な照合で、コンパイル・実行による確認ではない。

狭幅 renderer は既存のサムネイル名設定・GPU 設定の行と同じく `horizontal_wrapped` 内で先に label を置き、
`from_id_salt` + `labelled_by` で ComboBox と結ぶ。幅は本文幅以下の 260pt、選択文は Truncate とし、
収まらない行はコントロールを次の行へ折り返す。新しい配置回帰は 3 値 × 2 幅で label / combo の高さを
通常の 1 行 ComboBox と比較し、左右の収まり・非重複を検査する。

snapshot の 300pt は、通常の環境設定の最小ウィンドウより狭い stress 条件である。
`PREFERENCES_MIN_WIDTH=624`、左ツリー 180pt・間隔 8pt なので、右領域は margin / scrollbar 前で 436pt。
実本文はさらに Window margin と常設 scrollbar の分だけ狭くなる。追加回帰のもう一方は、この 436pt に
製品の Window frame と scrollbar を適用して最小窓の本文を模す。300pt の定義はそのまま維持する。

## 1673 件の runner 結果後の再追補

統括の実行報告では、`settings_transfer::tests::all_settings_fields_are_classified` は分類数が
期待 552 に対して実際 553、F11 の回帰は fixture の `embedded pass must paint ROOT` で失敗した。
ほかの 1671 件は成功との報告。今回変更したファイルは `src/settings_transfer.rs`、
`src/ui_fullscreen/top_bar_name_tests.rs` とこの引き継ぎ文書のみ。

- 設定分類: §1.1006 の export 対象 1 件を反映して総数を 553、reason=None を 191 に更新し、コメントにも §1.1006 を記載。
  reason=Some は 362、wire key 数は 189 のまま。macro の一覧をソース上で数え直すと
  export 188 + group 3 + exclude 362 = 553、reason=None は 188 + 3、wire は 188 + 合成キー 1 になる。
- F11 fixture: 「embedded なら child callback が無い」という前提が誤りだった。
  本番の `render_fullscreen_viewport_with_outcome` は `src/ui_fullscreen.rs:32344` で ROOT を描いた後、
  既存の専用 viewport があれば `:32351` の `hide_embedded_still_viewport_if_shown` を呼ぶ。
  同関数の `:34942` の `show_viewport_immediate` は Visible(false) を配送するための空の callback で、バーは描かない。
  したがって全画面 → ウィンドウの次の pass にも ROOT の描画はあるが、同じ pass に旧 child の callback もある。
- fixture は pass 開始時に既存の hide 条件を読み、必要なときだけ空の child callback があること、
  その viewport ID が旧 fullscreen と一致すること、上部バーの文字が無いこと、最後に旧 viewport が非表示になることを検査する。
  名前は引き続き ROOT の出力から採取し、fullscreen pass は実 child の出力から採取する。
  受付 pass は以前の表示、次の pass は新しい表示という既存の文字列 assertion は変更していない。
  描画の無い pass を飛ばす処理・待機・追加フレームは入れていない。

変更したテストの完全名は次の 2 件。同じ fixture を使う環境設定の回帰も、上記 filter で再確認する。

```text
settings_transfer::tests::all_settings_fields_are_classified
ui_fullscreen::top_bar_name_tests::top_bar_name_f11_keeps_pass_selection_until_next_pass_in_both_directions
```

製品の表示選択・F11 処理・viewport の寿命や隠す処理は変更していない。この再追補も実行による確認は共有 runner の担当。

## 設計との差・判断・別件

- 振る舞いは設計 r2（作業中の追補を含む）に従う。PDF / EPUB の短い表示は `Page N`、読込中は full、passive の表示はファイル名のまま。
- folder が空または leaf と無関係な一覧の full は、item のフルパスになる。既存の basename だけの表示から変わる意図した修正。
- 描画行の共通 helper は純粋な paint / hover の回帰に使う。環境設定の通し回帰と F11 境界の回帰は、追補により本番の描画入口全体を通す。
- `apply_detached_viewer_borderless_target` は pass 中に applied 値を書き換えるが、既存の interlude がその pass のバー描画前に return する。新しい状態・装飾手順は追加していない。
- §1.344 の `resolved_still_chrome()` は引き続き上部バー直前で解くため、F11 受付フレームで描画先と食い違い得る。今回は未修正。
- `docs/top-bar-name-display-1006-plan.md`、`docs/next-release-backlog.md`、`docs/name-part-1000-plan.md` に作業中の別セッションの変更を確認した。実装担当はこれらを編集・復元していない。

## 実行した検査

- `cargo fmt`（引数なし）: 終了コード 0。
- `python scripts/check_ui_glyphs.py`: `ok: no dangerous glyphs found in UI strings.`、終了コード 0。
- `git diff --check`: 終了コード 0。
- cargo のビルド・テスト・check・clippy、実製品の起動、検証バイナリのビルド、commit / branch の変更は未実施。
