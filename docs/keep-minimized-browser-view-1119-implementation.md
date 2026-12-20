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

## §3.5・実装レビュー1回目の対応 (81cc00e06 に対する実装、未検証)

- §3.5の明示の一覧／移動の腕に、§3.4と同じ前面化関数を接続。
  受付判定は閉じる側が返すboolを使う。close_fullscreen_for_destinationから
  close_fullscreen_content_for_destinationの結果を伝え、入口では拒否条件を書き写さない。
  表示遷移中のTerminalCloseも受付済みのtrueなので、現在のfullscreen_idxの有無を成功判定にしない。
  ドライブ・保存したグループは既存のclose-to-completionの失敗／残存検査の後で呼ぶ。
  Appの状態・待ち・追加repaintは足さない。閉じるだけ／自動終了／普通の画像BSは不変。
- P2: 外部ツール設定のテストを本物のnative結果配送とeguiメニュークリックへ変更。
  dialog_entry拒否とpreferences-transfer保持によるopen_preferences_request拒否を分け、
  戻るclose値とnative前面化回数を検査する。
- P2: RepaintNextの判断をprivate handle_repaint_nextへ切り出し、偽WinitAppで
  schedule_repaintと両方を駆動する。親のWindowIdを問い合わせること、期限を検査。
  予約の計算・統合・schedule_redraw_requestsは不変。
- P3: 木の構造とnative読みを別closureへ分離。pass自身を1回だけ読み、
  immediateの直接の子だけnativeを読みながら再帰する。deferred・関係の無い枝は読まない。
- P3: 最小化中のnormal rect読み取り失敗に[detached-placement]のログ1行を追加。

| §3.5 入口 | 関数・呼び出し位置 (整形前) |
|---|---|
| BS コンテナのページ一覧 | handle_fs_navigation_with_render_perf内close_to_page_list腕、ui_fullscreen.rs:50293 |
| native動画 FsBackToList | native key dispatchの当該腕、native_video.rs:14101 |
| お気に入りpicker (smart folder含む) | confirm_gamepad_favorite_picker、gamepad_input.rs:6304 |
| お気に入りslot・前後 | apply_ring_favorite_slot、gamepad_input.rs:8790 (cycleもここへ) |
| 場所picker・リング | location_jump_nav、location_jump.rs:62 |
| ドライブ・今のドライブのルート | prepare_drive_jump_input、drive_jump.rs:249 |
| 保存したグループ | apply_ring_action_in_phaseのsaved_group腕、gamepad_input.rs:9203 |

表以外の同種の追加入口は見つからなかった。
§3.4と関数名を共有したまま、用途をコメントで補った。設計からの仕様変更は無い。

追加・変更テスト (未実行、filter section1119_、既存のsection1463_も再確認対象):

- section1119_back_to_list_activation_and_refused_close (追加: egui BS／native FsBackToList)
- section1119_plain_image_backspace_returns_user_owner_without_reveal (追加)
- section1119_navigation_to_main_activation_table (追加: favorite／location／drive／saved-group)
- section1463_back_to_list_and_backspace_emit_no_return_owner (既存の期待維持、前面化0回を追加)
- section1119_external_tools_native_and_egui_admission (本物の配送／クリックへ変更)
- section1119_wrapper_queries_parent_for_direct_and_promoted_repaint (vendor追加)
- section1119_pass_tree_uses_native_immediate_descendants (vendor変更:問い合わせの記録)
- section1119_missing_pass_window_preserves_unthrottled_policy (vendor API追従)

vendorはeframe package、--manifest-path vendor/eframe/Cargo.toml、--no-default-features、
--features default_fonts,wgpu または default_fonts,glow、--lib section1119_。
今回もcargo・fmt・ビルド・テスト・コミット・他agent依頼は未実施。新しいレビュー結果は未取得。

### 受付結果の所有元の修正 (検証前)

try_close_fullscreen／try_close_fullscreen_to_page_listが閉じる側の受付結果を返す。
既存のclose_fullscreen／close_fullscreen_to_page_listは返値を捨てるunitのwrapperとして保ち、
ページ一覧の準備・キャンセル・閉じる順序は維持した。
BS・native FsBackToList・お気に入りpicker／slot・場所の入口は返値だけで前面化を判断する。
ドライブ・保存したグループの完了判定と、既存テストの期待値は変更していない。
今回もcargo・fmt・テスト・ビルド・コミット・他agent依頼は未実施。

### eguiメニューのクリックfixtureの補強 (未実行)

設計担当の結果: 本体関連560件中559件成功。外部ツール設定のegui腕がclose=falseで失敗。
当該テストは.pngの関連付け一覧をWindowsから実際に列挙し、全候補の末尾の設定ボタンを
固定サイズのharnessで座標クリックしていた。kittestのNode::clickはAccessKit操作ではなく
ノードのbounds中央へのPointerMoved／press／releaseであり、ラベル検索だけでは
画面内・メニュー内にあることを保証できない。これはfixtureの環境依存の不備。
ただし、今回の失敗時のrectや関連付け件数は記録されておらず、実際に領域外だったとは未確定。

関連付けキャッシュへ既知の1件を入れ、Shell列挙に依存しないfixtureに変更した。
クリック前はharness.runでlayout／repaintを完了させ、header展開後もメニュー所有が続くこと、
設定ボタン全体がviewportとメニュー内にあること、受付状態が変わらないことを検査する。
設定の選択後は所有の消費も検査し、返るclose／環境設定の表示／前面化回数の期待は維持する。
Vecへの記録は各show_fs_context_menuの直後なので、返値を取り逃して最後のフレームだけを
見ていたわけではない。製品の選択後の閉じる判定は変更していない。
修正後のcargo／fmt／テスト／ビルドは未実施。解消確認は設計担当の再実行に残る。

## 検証とレビューの結果 (2026-12-20、設計担当が追記)

上の各節の「未実施」「未取得」は、それぞれを書いた時点の実装担当の記録。その後、設計担当が `9dfd3cbac` で
vendor eframe の lib テスト (wgpu 70 件・glow 72 件) と本体の関連 filter (562 件) を実行し、すべて成功した。
実装の独立レビュー (GPT-6.3 Astra / high) は 3 回目で ACCEPT ([設計 §11.5](keep-minimized-browser-view-1119-plan.md))。
