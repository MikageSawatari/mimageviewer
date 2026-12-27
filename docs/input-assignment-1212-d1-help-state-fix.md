# D1: ヘルプ表示と状態判定の分離

サブ PC t1212a13 の残り2件への対応。C4 の内容は維持。コンパイル・試験は実行していない。

- `ui_fullscreen.rs`: `fullscreen_seek_overlay_state_allowed` を抽出。従来の `fullscreen_seek_overlay_allowed` はこれと `!any_dialog_open()` の積なので、結果は同じ。
- `arrow_owner.rs`: ページ一覧・シーク一覧の状態判定は抽出した関数を使い、ダイアログ拒否は `arrow_action_owner_allowed` へ。入力を受けないヘルプ中にも割り当ての案内を保つ。
- `app/page_overview.rs`: `page_overview_unavailable_before_seek(false)` に混ざっていたリング／パッドの4種の選択ピッカーも入力所有者側へ分離。通常入口の `true` は従来どおり拒否する。`false` の呼び元は矢印の状態判定だけ。
- `operation_customize_agent/tests.rs`: FsCopyImage + Left は競合0件を検査。reserved 行の key/action/kind の検査は GridCopyImage + Left へ移し、F13/F16 の既存競合と設定を置換する検査も維持。

## 状態判定の呼び出し先の監査

| 条件・呼び出し先 | 結果 |
| --- | --- |
| scope / action_screens / audio_file_page_key / music_arrow_receiver | 静的分類・経路の条件のみ。入力所有者なし |
| fullscreen_slideshow_input_allowed | 音楽経路かだけ |
| continuous_reading_active_for_idx → continuous_reading_supported_idx → vertical_reading_supported_idx | 読み方式・分析・媒体・比較・編集・パノラマ。対応媒体は Image/ZipImage/PdfPage。ダイアログ・メニュー・フォーカスなし |
| fs_in_page_scroll_surface → fs_zoom_owner → fs_zoom_mode_engaged / is_panorama_mode_active | ページ有無・paged・ズーム状態・比較・trim・編集・範囲選択。フォーカス等なし。範囲選択はキャンバスのモードとして維持 |
| scrub_zoom_canvas_allowed → fs_music_view_active / is_overlay_edit_mode_active | 媒体・分析・音楽・ページ一覧・編集・trim の状態。入力所有者なし |
| fs_music_view_active → video_audio_vst_active_for | 媒体・ページ番号・音声モード・VST表示経路。フォーカス等なし |
| is_overlay_edit_mode_active → active_page_edit_tool | 既存6種の編集モードだけ |
| is_panorama_mode_active → detect_panorama / panorama_state | 排他的表示状態・metadata key・XMP・キャッシュの画像寸法／動画情報。入力所有者なし |
| arrow_page_overview_available → fs_navigation_sequence_blocks_new_target / page_turn_barrier_active | ナビゲーションと描画遷移の段階のみ。入力所有者なし |
| page_overview_unavailable_before_seek(false) | remote 制御段階・閲覧対象・編集／範囲選択・3D／分析／比較／パノラマは維持。4種のピッカーを true の側へ移した。既存の document modal・any_dialog・メニューは true の側だけ |
| fullscreen_seek_overlay_state_allowed | 媒体・ページデータ・編集・分析のみ。any_dialog は通常受付と arrow_action_owner_allowed に残す |
| ページ一覧のキャッシュ／has_page_strip_content、still_image_display_indices、current_reader_order、build_nav_indices、非画像数 | 世代・読み方式・閲覧順・項目分類。ダイアログ等なし |
| stack_showing_flat / fullscreen_idx / route、fs_side_panel_key_owner | 表示状態・媒体経路のみ |
| arrow_preempted_by_tile → tile_cursor_owns_direction / arrow_action_before_tile | タイル表示・方向・経路と静的な実行順のみ |

同種の古い競合期待は見つからなかった。確認した検査:

- `keymap::tests::binding_conflicts_warn_for_reserved_navigation_keys`: raw の固定競合は設計どおり維持する検査。編集の矢印／Esc。
- `keymap::arrow_owner_1212_tests::arrow_owner_1212_presentation_keeps_raw_exit_conflicts`: raw と presented を区別し、画像の矢印は置換案内、一覧は競合。
- `ui_dialogs/preferences/pages.rs` の `arrow_owner_1212_editor_distinguishes_notice_from_conflict`: 画像は警告件数に入らず、一覧は入る。
- AI 連携の `operations_conflict_kinds_match_editor_and_default_pairs_do_not_warn`: Left の reserved は GridCopyImage であり、変更不要。`operations_grid_shift_arrow_reservations_do_not_leak_to_fullscreen_screens` は画面ごとの固定操作説明の検査で、個別操作の競合とは別。

## 追加試験（未実行）

- `arrow_owner_1212_all_state_actions_ignore_open_help`: 6経路に分割。全 KeyAction の判定が、実際のヘルプ表示前後とメニュー／ピッカー表示中で一致。
- `arrow_owner_1212_help_keeps_overview_and_seek_assignments_while_open`: → のページ一覧／シーク一覧を案内し、状態の所有者は維持、実入力と通常のシーク受付は拒否。
- `arrow_owner_1212_actual_help_rows_keep_overview_and_seek_assignments`: 本物のヘルプを描画後、実際の固定行の投影が → に操作名を出し、固定移動の説明へ戻らない。
- `arrow_owner_1212_seek_state_split_preserves_existing_admission`: 媒体・対象有無・編集・分析・ダイアログの32組で旧式と同じ結果を固定。

入力時刻は既存の `test_ui::run_1212_pass` で進める。型・引数・可視性・cfg を静的確認。開放定数は空のまま。実機・新しいレビュー判定はない。

検証: `cargo fmt` は今回1回だけ実行し終了0。`git diff --check` も終了0。コンパイル・試験は指示どおり未実行。

§1.1319 で旧い画面の場面を消した。この文書中の旧い画面・試験の名前は当時の記録で、現在の実行の一覧ではない。
