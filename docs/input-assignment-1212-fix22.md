# §1.1212 サブ PC の失敗 22 件への修正 (2026-12-24)

対象: `claude/input-assign-1212-fix22`、開始時 `cef48fd5b`。失敗ログは利用者指定の `c2err.txt` (試験した版 `8d5318f42`)。
設計 §4・§5・§15・§16、現在の製品コード、関連する master のコードを照合した。
分類は全件 **試験** (準備・期待・観測器)。製品の実行動作・受付・所有者述語は変更していない。
以下はソースの照合結果であり、修正後の実行成功を示すものではない。

| 番号 | 判断と根拠 | 変更 |
| --- | --- | --- |
| 1 | 試験。§16.3 の統合で `FsOpenFolderInExplorer` が `ImageOpenFolder` に対応する。保存 ID は残るが、キーの無いリング専用操作ではなくなった。`assigned_route.rs` の `canonical`・`row_key` が根拠。 | `assigned_route/input_assignment_1212.rs` のリング専用期待から `image_open_folder` だけ除去。 |
| 2 | 試験。D2 はスタックの代表画像パス、PDF のページ名を説明へ追記している。短いメニュー名との完全一致は成立しない。`keymap.rs` の `description` と `compact_key_action_label`、`context_menu_model.rs` のメニュー名を照合。 | `keymap.rs` の copy 試験で GridCopyPath・GridCopyFileName・FsCopyFileName の完全な説明を検査。加えて短い操作名とメニュー名の一致も検査。context・既定・独立上書きの検査は維持。 |
| 3 | 試験。現在の失敗箇所の編集は `mouse.screen.erase.back = key:EraseConfirm`。これは押下操作で C2b に実行先があり、§4 では拒否対象ではない。D2 の `FsOpenFolderInExplorer` も画像で許可され、既存 ID へ揃う。 | `operation_customize_agent.rs` で両操作の受付と返る保存値を明示検査。拒否例は本当にキー専用の `ErasePreviewHold` に変更。編集共通ジェスチャへの EraseConfirm 拒否は引き続き別試験で検査。 |
| 4 | 試験。AI の `Slot::open_choices` / `choices_with_screens` と画面の `operation_customize/candidates.rs` はともに `RingActionId::label_for_context` を使う。製品名は §16.3 の「このフォルダをエクスプローラで開く」。 | `agent_choices_v650.json` の該当 3 候補名を更新。閉じた候補の試験には共通ラベル関数・KeyAction の説明との一致も追加。preferences は編集していない。 |
| 5 | 試験。`get_operations_with_screens` の検索は名前と `menu_search_alias` を含めて語ごとの AND。代表画像パス等の別名も検索対象になる。 | `operation_customize_agent/tests.rs` で、Grid 条件を維持し、各語がラベルまたはメニュー別名に含まれることを検査。 |
| 6～10 | 試験の観測器。比較は `arrow_action_state_allowed != expected` のときに落ちる。`queried=false, expected=false` でも製品の受け手が true なら失敗する。F1 の受け手は `consume_context_shortcuts_help_action` だが、そこだけ `arrow_query_probe` に未登録だった。§15 の help 優先は正しく、native 用 helper は既に登録済み。 | `keymap.rs` の egui help 問い合わせ先頭へ test 限定の記録を追加。分類表・期待値・実行受付は変更していない。 |
| 11 | 試験。`assigned_route::resolve` は追加画面の未指定 Back/Forward を NoAction にする。一方 `resolve_input_origin` は直接の旧 mouse-button 呼び出しと案内に画像 profile を維持する。master でも直呼びは許可された ImagePageOverview を実行できる。Browser の Back/Forward は追加画面の明示欄が無ければ配送されない。§5.2 の入口差を一律に扱っていた。 | `assigned_c1.rs` で解決値、直呼びの案内、Browser 配送を分けて完全に期待。未指定・なし・明示・閉じた画面の組み合わせは削減せず維持。 |
| 12・13 | 試験。製品 `run_assigned_action` は受付後に対象 viewport へ repaint を要求する。ヘッドレス root pass では show tree にない子が終了時に除かれるので、FullOutput の HashMap に子が常在する前提は誤り。 | `assigned_c1.rs` で実際の repaint 要求を egui の observer で観測。対象窓・遅延ゼロを検査し、拒否時には対象要求が無いことも検査。操作の効果と text/popup/modal の全条件は維持。 |
| 14 (p14／15 の元) | 試験。SnsSplitExecute の全 7 入口は同じ本体へ届くが、ready が全画面へ入れた未レンダリングの enabled 補正レイヤーで `ensure_export_local_adjust_ready` が停止する。`LocalEffect::None` でも enabled・opacity が有効なら同じ準備契約になる。 | `assigned_edit_action_tests.rs` の Crop/SnsSplit の ready に不要な補正レイヤーを入れない。全 7 入口の「効果あり」とキー一致の検査を維持。 |
| 14′ (D2 検索) | 試験。query / key / actions の同時指定は API が拒否する契約。別名の検索と action 絞り込みを同時に送っていた。 | `operation_customize_agent/tests.rs` で query のみを問い合わせ、返った行から目的 action を探す。期待する行の存在と保存済み Explorer 入力の逆引き検査は維持。 |
| 16～19 | 試験。発売済み `handle_erase_paint` / conceal と現行 `prepare_edit_key_pass` は、描画中に押したプレビューを BlockedUntilRelease にする。キー状態 helper は App の当該 pass の keyboard owner が未確定なら fail-closed。試験は所有者の確定を省いていた。 | `assigned_edit_action_tests.rs` のプレビュー押下・保持・解放 pass で、製品と同じく `keyboard_owner_for_pass` を先に呼ぶ。BlockedUntilRelease と解放後 Released、7 入口・repeat の比較をそのまま維持。 |
| 20 | 試験。master の Crop Enter は `finish_export_crop_drag(Execute)` → モードを抜ける → 通常書き出し。SNS もドラッグを確定後に専用書き出しを試みる。ドラッグ中であること自体は拒否理由ではない。失敗は 14 と同じ未レンダリング補正レイヤーの準備。 | 同じ ready 修正。ダイアログが開く、drag が消える、crop の確定矩形を維持、全 7 入口がキーと一致、を維持。SNS 成功時は発売済みと同じくモードが終了する期待に訂正し、分割枠と source_size がダイアログへ移ることを追加検査。 |
| 21 | 試験。`build_active_context_for_test` は別窓を構築するが、`with_window_context_for_test` はサービス用一時投影で前面所有者を変えない。追加画面の受付が所有者不一致で成立していなかった。 | test 限定の `mount_foreground_context_for_test` で既存の通常 mount を使って前面にする。別窓として準備し、既存の Extra1 → 閉じる経路で navigation accepted、Closed、閉じる所有者 1 件、既存 batch への合流を検査。 |
| 22 | 試験。製品 `page_edit_tools_owned_by_projected_context` は前面 ID と projected ID の一致を要求する。サービス投影を前面と扱わないのが正しい。 | 同じ前面 mount を使う。対象 viewport で Undo を実行。本体側への入れ子投影はサービス用のまま拒否を検査し、別窓の mask/undo/redo と本体のページ・画素不変を維持。最後に main を通常 mount へ戻す。 |

detached の準備変更は `detached-rework-plan.md` §11 に記録。共有の試験 helper を変えることで既存テスト全体の所有原則を緩めることはせず、対象 2 本だけで前面 mount を指定した。
同種の古い Explorer 候補名 3 箇所、コピー説明 3 操作、プレビューの押下・保持・解放、Crop と SNS の両実行先を確認して修正した。

コード行の索引 (修正後。すべてリポジトリ相対。preferences は参照のみ):

| 番号 | 判断の根拠になる製品コード | 修正した試験コード |
| --- | --- | --- |
| 1 | `src/assigned_route.rs:1192`、`:1470` | `src/assigned_route/input_assignment_1212.rs:816` |
| 2 | `src/keymap.rs:6575`、`:6753`、`:9284`、`src/context_menu_model.rs:253` | `src/keymap.rs:15226` |
| 3 | `src/assigned_route.rs:851`、`:950`、`:1192`、`src/ui_fullscreen/assigned_edit_action.rs:132` | `src/operation_customize_agent.rs:1401`、`:1441` |
| 4 | `src/operation_customize_agent.rs:115`、`:394`、`src/ring_shortcut.rs:2276`、`src/ui_dialogs/preferences/operation_customize/candidates.rs:245` | `src/operation_customize_agent.rs:1507`、`tests/fixtures/input_assignment_1212/agent_choices_v650.json:275`、`:437`、`:711` |
| 5 | `src/operation_customize_agent.rs:1134`、`src/keymap.rs:5209` | `src/operation_customize_agent/tests.rs:907` |
| 6～10 | `src/ui_fullscreen.rs:37559`、`:40253`、`src/ui_fullscreen/arrow_owner.rs:1833` | `src/keymap.rs:10557` (test 限定の観測追加) |
| 11 | `src/assigned_route.rs:1642`、`src/app/gamepad_input.rs:3006`、`:3162`、`src/ui_fullscreen/assigned_navigation.rs:139` | `src/app/gamepad_input/overview_viewer_chrome_tests/assigned_c1.rs:323` |
| 12・13 | `src/app/assigned_action.rs:853`、`vendor/egui/src/context.rs:132`、`:3659` | `src/app/gamepad_input/overview_viewer_chrome_tests/assigned_c1.rs:1068`、`:1123` |
| 14 (p14) | `src/ui_fullscreen.rs:66646`、`src/app.rs:96499` | `src/ui_fullscreen/assigned_edit_action_tests.rs:171` |
| 14′ | `src/operation_customize_agent.rs:1064` の問い合わせ検証、`crates/agent-ipc/src/operations_types.rs:79` の query / key / actions の排他 | `src/operation_customize_agent/tests.rs:1161` |
| 16～19 | `src/ui_erase.rs:1823`、`src/ui_fullscreen/assigned_edit_action.rs:33`、`src/edit_preview.rs:20`、`src/keyboard_input.rs:882` | `src/ui_fullscreen/assigned_edit_action_tests.rs:1294`、`:1374`、`:1399` |
| 20 | `src/ui_crop.rs:418`、`src/ui_sns_split.rs:913`、`src/ui_fullscreen.rs:66399`、`:66646` | `src/ui_fullscreen/assigned_edit_action_tests.rs:171`、`:1433`、`:1509` |
| 21 | `src/app/viewer_context_registry.rs:1677`、`:7514`、`:7562`、`src/ui_fullscreen/assigned_navigation.rs:98` | `src/app/viewer_context_registry.rs:7503`、`src/ui_fullscreen/assigned_edit_action_tests.rs:1559` |
| 22 | `src/app/viewer_context_registry.rs:1677`、`:7514`、`:7562` | `src/app/viewer_context_registry.rs:7503`、`src/ui_fullscreen/assigned_edit_action_tests.rs:824`、`:662` |

検証: `cargo fmt` を 1 回実行、終了コード 0。`git diff --check` も終了コード 0。
コンパイル・試験・製品 exe の起動は未実行 (利用者指定)。git は参照のみ。他モデルへの依頼なし。preferences の差分なし。
