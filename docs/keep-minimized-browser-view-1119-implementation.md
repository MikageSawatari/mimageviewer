# §1.1119 実装引き継ぎ (2026-12-20)

1〜4を実装。設計からの仕様変更なし。背景rectは設計担当の範囲外判断どおり不変。
今回の指示により cargo (fmtを含む)・ビルド・実機・コミット・他agent依頼は未実施。
実装の独立レビュー結果は未取得。テストの成功は主張しない。

## §3.4 の入口の分類

検索: `open_preferences_request`、`open_preferences_page`、`show_preferences = true`、
`show_favorites_editor = true` (src全体。テストを含む検索から呼び元を分類)。

| 呼び元 | 分類・処置 |
|---|---|
| ui_adjustment_panel.rs: 漫画エンジン設定・モデル管理 | 閲覧の入力。request_main_window_dialog_from_viewer成功後に前面化 |
| ui_metadata_panel.rs: お気に入り編集 | 閲覧の入力。同じ受付から前面化 |
| main_window_dialog.rs: Preferences／FavoritesEditor | 上記共通受付。Refusedでは前面化しない |
| ui_dialogs/context_menu.rs: OpenExternalToolSettings | native／eguiの共通dispatch。open_preferences_request成功後に前面化。閉じる規則不変 |
| app.rs: GridOpenPreferences の2か所 | 一覧のキー、範囲外 |
| app/saved_group_actions.rs: GridManageFavorites | 一覧のキー、範囲外 |
| gamepad_input.rs: Grid の設定操作 | 一覧のゲームパッド、範囲外 |
| ui_main.rs: メニュー・お気に入り管理・場所のファイル種類設定 | 一覧のUI、閲覧窓の入口ではない |
| ui_dialogs/preferences.rs: open_preferences_page→request、設定内の遷移 | 受付本体／既存ダイアログ内、範囲外 |
| ui_dialogs/preferences/transfer.rs | 設定の取り込み・テスト、範囲外 |
| ui_dialogs/file_organize.rs | 整理ダイアログから設定、範囲外 |
| ui_dialogs/omitted_entries.rs | 省略した項目ダイアログから設定、範囲外 |
| ui_dialogs/user_upscale_models.rs・tagger_addon.rs・hq_model_addon.rs | 管理／取得ダイアログ内・テスト、範囲外 |
| remote_ipc/service.rs | Remote、範囲外 |
| app/update_phases.rs | test-script のsmoke入口、範囲外 |
| その他の検索結果 (app/agent_*、browser_integration/tests、ui_flipbook/tests、global_search_ui/everything/shortcut、modal_backdrop、caption_job、auto_tag_job、sana_colorize_addon、favorites_editor等) | テスト用の状態準備・回帰、範囲外 |

追加の閲覧入力の入口は見つからなかった。トレイ同期は既存の
foreground_main_context_dialog ROOT腕に残し、新受付には足していない。

## 追加テスト (すべて未実行)

本体filter: `section1119_`。

- section1119_restore_policy_table
- section1119_seed_rect_and_dpi_table
- section1119_placement_priority_requested_saved_default
- section1119_root_dialog_activation_linked_and_projected_context
- section1119_external_tools_native_and_egui_admission
- section1119_dialog_close_order_preserves_captured_minimize_return
- section1119_opened_close_viewer_keeps_focus_handoff
- section1119_failed_close_handoff_does_not_refocus_or_reactivate

vendor eframe filter: `section1119_`。

- section1119_pass_tree_uses_native_immediate_descendants
- section1119_direct_and_promoted_requests_share_throttle_policy
- section1119_wgpu_full_pass_sleep_follows_native_descendants
- section1119_glow_full_pass_sleep_follows_native_descendants

vendorはworkspace外のpackage `eframe`。設計担当の実行コマンド:

```powershell
cargo test --manifest-path vendor/eframe/Cargo.toml --no-default-features --features default_fonts,wgpu --lib section1119_
cargo test --manifest-path vendor/eframe/Cargo.toml --no-default-features --features default_fonts,glow --lib section1119_
```

本体の既存 `section1129_main_dialog_from_viewer` はctx引数への追従だけ。
既存の期待値・assertは削除・弱体化していない。
既存filter `browser818_presentation`・`browser818_close_policy`・`section1463_`・
`section1129_`・`window_activation`・`detached_window_geometry`、本体lib全件と両vendor構成全件は
設計担当で実行する。実機確認は設計§7に残る。

## 検証からの修正 (2026-12-20)

設計担当の実行結果（修正前）: vendor eframeのwgpu／glow lib全件成功。
本体の指定filterは516件中514件成功、2件失敗（うち1件はassert後のtexture dropでabort）。
この結果は設計担当の観測であり、下記修正後の再実行は未実施。

- 2件の原因はテストfixture。close_grid_driverがimmediate子のRawInputを作る際、
  ROOTのViewportInfoをdefaultへ置換し、最小化情報を消していた。
  panelの受付からexternal_view_main_return_nowが読む子のctxではROOT.minimizedがNoneとなり、
  Keep判定でnative前面化のScopeに届かなかった。Scopeのスレッド範囲や製品の受付処理の誤りではない。
  fixtureで現在のROOT metadataを子の入力へ引き継ぐよう修正した。
- 新規テストの出力はassertより前にtextures_delta.clear()し、panic時の二重panicを防ぐ。
  前面化1回・Focus handoff等の期待値は維持した。
- vendorの実装不備を修正。pass自身の窓無し・対応表にWindowId無し・running無しは
  旧動作どおり間引かず眠らない。子孫のHWND無しは可視根拠にしない。
  両backendのFull終端もWindowId対応表を使って予約側とそろえた。
  共通の木・両backendのsleep回帰へ窓無し／対応無しを追加し、schedulerへ
  `section1119_missing_pass_window_preserves_unthrottled_policy`を追加した。

今回もcargo・fmt・ビルド・テスト・コミット・他agent依頼は行っていない。
