# §1.1312 実装引き継ぎ

基点 `3cf8e24c9`。設計書を全文読み、現行コードを確認して実装した。前提との相違なし。
実装担当は Rust 試験・コンパイル・製品 exe の起動をしていない。試験とレビューの結果は末尾の「検証とレビュー」。

## 変更ファイルと理由

| ファイル | 理由 |
|---|---|
| `docs/input-assignment-1212-a3-actions.md` | 仕様・操作表・設定転送の説明と件数 |
| `docs/keymap-spec.md` | 仕様・操作表・設定転送の説明と件数 |
| `docs/keymap.ini.default` | 仕様・操作表・設定転送の説明と件数 |
| `docs/operation-script-plan.md` | 仕様・操作表・設定転送の説明と件数 |
| `docs/settings-export-import-plan.md` | 仕様・操作表・設定転送の説明と件数 |
| `docs/spec.md` | 仕様・操作表・設定転送の説明と件数 |
| `htdocs/mimageviewer/manual/fullscreen.html` | 操作・設定・スクリプトの利用案内。既定キーなし、RTL 非反転を記載 |
| `htdocs/mimageviewer/manual/operation-script.html` | 操作・設定・スクリプトの利用案内。既定キーなし、RTL 非反転を記載 |
| `htdocs/mimageviewer/manual/settings.html` | 操作・設定・スクリプトの利用案内。既定キーなし、RTL 非反転を記載 |
| `htdocs/mimageviewer/manual/shortcuts.html` | 操作・設定・スクリプトの利用案内。既定キーなし、RTL 非反転を記載 |
| `src/app/search_nav_entry_inventory_tests.rs` | 操作の棚卸し・件数、実入力・共有実行・優先順の回帰試験 |
| `src/app/tests/dialog_stability/cases_preferences.rs` | 設定欄の dialog_stability 登録。SpreadMode の小・中・大は occurrence 0 |
| `src/assigned_route.rs` | 画像だけの操作として登録 |
| `src/assigned_route/input_assignment_1212.rs` | 共通ターゲット計算・画像キー受付・スクリプト実行・前面メニューの移動拒否 |
| `src/keymap.rs` | 6操作のメタデータ・方向と段・配列形式の物理受け口を確認する試験 |
| `src/operation_script/contract.rs` | B / IMAGE の許可表と、末尾1回・イベント不可の試験 |
| `src/settings.rs` | 3設定の既定値、単一の使用時丸め、DB・欠落・保存値保持の試験 |
| `src/settings_transfer.rs` | 3項目の転送・範囲・MCP・アンカー。全582 / 元210 / 除外372、wire208 / anchor81 / MCP268 |
| `src/settings_transfer/stage1.rs` | 3項目の転送・範囲・MCP・アンカー。全582 / 元210 / 除外372、wire208 / anchor81 / MCP268 |
| `src/ui_dialogs/preferences/operation_customize_commit_tests.rs` | 実部品の編集→確定→保存→割り当て実行、範囲丸めと編集中の右欄の位置を検査する試験 |
| `src/ui_dialogs/preferences/pages.rs` | ページ移動の3欄。動画の欄と最大表示幅の計算を共用、標準 DragValue の丸め |
| `src/ui_dialogs/preferences/search_index.rs` | 設定検索のアンカー・検索語・検索試験 |
| `src/ui_fullscreen.rs` | 共通ターゲット計算・画像キー受付・スクリプト実行・前面メニューの移動拒否 |
| `src/ui_fullscreen/arrow_owner.rs` | 画像で受ける。音声の audio_file_page_key へは追加しない |
| `src/ui_fullscreen/assigned_image_action.rs` | 割り当て実行と移動分類、既存と共用の端の知らせ |
| `src/ui_fullscreen/assigned_image_action_tests.rs` | 操作の棚卸し・件数、実入力・共有実行・優先順の回帰試験 |

## 足した試験

- `page_jump_1312_contract_and_image_consume_route`
- `page_jump_1312_settings_defaults_clamp_and_kv_roundtrip`
- `page_jump_1312_transfer_and_range_rejection`
- `page_jump_1312_search_aliases`
- `page_jump_1312_out_of_range_draft_shows_the_count_in_use_and_edits_clamp`
- `page_jump_1312_edit_ok_save_and_assigned_execute`
- `page_jump_1312_key_assignments_script_rtl_amount_and_edges`
- `page_jump_1312_legacy_shared_key_wins_press_and_repeat`
- `page_jump_1312_mixed_images_spread_continuous_media_and_menu`
- `page_jump_1312_gamepad_assignment_moves_the_image`
- `page_jump_1312_script_navigation_contract`
- 既存 dialog_stability の SpreadMode 登録へ3欄追加。

## FsFixedJumpNext / FsFixedJumpNextNoRtl の棚卸し

- keymap enum・ALL_ACTIONS・分類・ini名・description・context・trigger・既定キーへ追加。
  既存既定キーの試験は維持し、画像 Press の一覧へ追加。新操作の配列を回す consume は
  `page_jump_1312_contract_and_image_consume_route` で明示して検査する。
  native 動画受け口の試験には画像専用操作を足さない。
- assigned_route と search_nav_entry_inventory_tests は画像操作として追加。
- assigned_image_action の本体と image_action_is_navigation に追加。
- ui_fullscreen の collector は既存操作を先に消費し、新操作を後に消費する。
  消費は `handle_fs_key_input` の最後。同じコマで既存の移動 (ページ送り・破棄した反復・固定ジャンプ・
  スタック・Home/End・ページ内スクロールなど) を受けた場合は新操作を実行しない。移動ではない操作とキーを重ね、
  1 コマに押下と反復が両方届いた場合は、既存の 2 操作を重ねた時と同じ扱いにする。
  移動 ID は page_turn_navigation_key_operation を使い、既存のページめくり待ちへ渡す。
- apply_fullscreen_shared_key_action と execute_fullscreen_script_action の前面メニュー拒否一覧へ追加。
  新操作は固定枚数を共通計算へ渡し、端の知らせも apply_image_jump_target で既存と共用。
- arrow_owner の画像側へ追加。audio_file_page_key には入れない。
  NoRtl の連結読み拒否には追加しない。既存の固定キー・RTL・連結スクロールの試験は維持する。
- operation_script contract の B / IMAGE へ追加。WheelPairActionId は変更しない。
- preferences の既存ジャンプ説明と旧操作のキー表示はそのまま。3欄は直後へ追加。

## 件数と未確認

ソースの ALL_ACTIONS / trigger / 公開条件から Press 721、画像の操作表193行、
Settings 型582フィールドを数えた。転送表は通常・prefs export が207、group元3、
除外372。書き出す元210、wireは207+group1=208。
アンカー81、MCP268 (既存表に3項目追加)。動画93は維持する。

windows.rs・vendor・next-release-backlog は未変更。

## 検証とレビュー (2026-12-28)

- 関連する試験 (lib) 5,511 件がすべて成功 (2026-12-29、`37d3b403e`)。全件は統合の後に流す。
- `operation_screen_*` の基準画像 30 枚を更新した。違いは件数 (606 → 614、§1.1297 の 2 操作と §1.1312 の 6 操作) と、
  行が増えた分のスクロールバーの位置だけ。
- 設定の 3 欄は暗い配色の 100% と 200% で並びと折り返しを見た。明るい配色は見ていない。
- 独立レビュー (Sol / xhigh、agy) は 1 回目が両方 REVISE、直した後の再確認が agy ACCEPT、Sol REVISE (P2 1 件)。
  その 1 件 (egui 動画でファイル移動より範囲の操作が先に受ける) は、§1.1297 の受け口を 1 か所にまとめて直した。
- その直しだけの Sol の再確認は REVISE (P2: Home / End より範囲の操作が先に受ける)。範囲の操作を native・egui とも
  今ある操作の一番最後で受ける形にし、操作の一覧から相手を作って回す試験を足した
  (`timeline_range_all_*`・`page_jump_all_image_peers`)。
  この試験は、時間の 95% 以上が行ごとの App の作り直しだったので、1 件の中で App を使い回す (2026-12-29)。
  前の行の状態が残って失敗を隠さないように、受けなかったキーは新しい App でも受けないこと、
  新しい操作だけを付けたときは毎行受けることを確かめる。
- 最後の再確認 (2026-12-29) も Sol の判定は REVISE (P2: 同じキーを両方に付け、1 コマに 2 回押すと両方動く)。
  統括の判断で既知の点として残した。内容は [キー仕様](keymap-spec.md) の §1.1297 の節。
- 実機は未確認。
