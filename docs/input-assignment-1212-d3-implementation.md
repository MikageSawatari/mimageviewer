# §1.1212 D3 実装引き継ぎ

実装済み、コンパイル・ビルド・試験・独立レビュー・実機確認は未実施。
利用者の指示により cargo は最後の fmt 一回だけ。製品 exe の起動、他モデルへの依頼、git の変更操作はしない。

## 決めごとの対応

1. §19 の11名を登録した。全て既定キー無し・Press。Grid 7、FsCommon 3、FsImage 1。物理キーは consume_action_no_repeat、割り当ては既存の反復可否に接続。
2. canonical に既存8 ID への対を追加。旧設定・既定リングを変更しない。従来のリング割り当て表示用の逆引きも同じ canonical 表を参照。
3. execute_ring_command_key_action が既存 ID を解決し、apply_ring_action の既存本体を一度呼ぶ。終了・閉じる・★固定の実装を複製しない。
   ★固定は snapshot_button_disabled_reason → toggle_snapshot をそのまま共有する。
   最小化は既存の HWND / viewport の所有者解決を使う。試験時だけ OS の最小化を行わず viewport 命令を確認する。
4. 一覧・画像・egui動画・native動画・音楽・音声モードへ接続。物理キーは同画面の既存 owner / IME / モーダル / 更新待ちの受付を使う。
   既存リングの受付を変更しない。ページ一覧・編集には action_screens と既存の画面受付によって接続しない。
5. egui の選択キーは既存の描画面と viewport が一致する窓だけで受ける。native も App 到着後に同じ consumer へ渡す。上下・左右・Enter・Esc を既存 PadAction consumer へ送る。
   先にバッチを取り出し、繰り返し・release も後方へ残さない。Win32 edge は既存 claim_local_key で同時に消費する。
   開くバッチは handle_gamepad_start で消費し、同じ Enter で決まらない。IME 変換中は受けない。
   ページ送り事前処理の前にも受付を置き、移動と閉じる結果を既存 finisher へ渡す。新しい状態・画面・マウス選択はない。
   egui と native の案内文は同じ FAVORITE_PICKER_HELP 定数にした。
6. keymap-spec・既定ini・パリティ文書・アーキテクチャ・§19・マニュアルを更新。CHANGELOG は未変更。
7. 公開 Press 検査を695→706に更新。全て旧 ID に揃うため canonical 後の Key 本体の集合は一覧155 / 画像186 / 動画84のまま。
   A2/A3/A4 の網羅表にもその理由を記録。リング分類、AI一覧の試験と検索説明を更新。UI 名は既存リングと同じで「お気に入り巡回」も維持。
8. スクリプトの許可表は変更せず、追加11件を含まない検査を追加した。
9. 下記の回帰試験を追加した。全件未実行、所要時間未計測。行列は11操作ごとに分割した。

## 前提の照合・native 動画の結論

8種類のリング入口と handle_gamepad_start / dispatch_gamepad_favorite_picker_button は正本どおり。
お気に入りの確定は AddressBarNav を返すので、キーの入口でも返却先を残す必要があった。既存 FsKeyAction.mouse_nav と root の keyboard_nav に合流させた。
MainEmbedded の選択画面は ROOT に描かれる。独立 viewport の ID と区別し、既存 viewer_chrome_surface で受け取り先を決めた。

native 動画の選択キーも接続済み (追加差分はコンパイル・試験待ち)。設計担当の追加判断に従い、presenter は変更せず、App に届いたキーだけを割り当て解決前に受ける。
ヘルプ・シーク表示・クリックで開いた左右パネルが Esc を先取りした場合は、それが先に閉じ、次の Esc で選択画面を閉じる。
決定の移動は mouse_ring_nav へ返す。confirm_gamepad_favorite_picker → try_close_fullscreen はパッドと全く同じ経路。
即時終了と遷移中の TerminalClose は既存処理が所有し、追加の close_owner は作らない。egui backdrop は転送・固定 Esc より前に消費する。

## 追加した試験

`src/app/gamepad_input/d3_tests.rs` (Windows の headless 試験):

- `d3_names_context_defaults_and_legacy_round_trip`
- `d3_key_and_assignment_call_one_shared_body::d3_minimize`
- 同 `d3_close` / `d3_quit` / `d3_lock` / `d3_top` / `d3_bottom` / `d3_favorite`
- 同 `d3_fs_minimize` / `d3_fs_quit` / `d3_fs_favorite` / `d3_zoom`
- `d3_window_commands_are_requests_without_moving_windows`
- `d3_picker_keys_share_pad_selection_and_claim_repeats`
- `d3_picker_tabs_confirm_and_arrow_assignment_precedence`
- `d3_picker_other_viewport_and_ime_do_not_receive_keys`
- `d3_grid_physical_press_repeat_and_modal_admission`
- `d3_all_eleven_bindings_claim_hold_without_reexecution`
- `d3_fullscreen_edit_screen_rejects_new_press_actions`

`src/operation_customize_agent/tests.rs`:

- `d3_operations_catalog_lists_unbound_actions_and_picker_search`

行列はキー・Key割り当て・既存リングの本体呼出しを一度ずつ比較する。終了・閉じる・最小化は実ウィンドウを動かさず命令を確認する。
native 選択キーの試験を検収後の追加指示で記述した (未実行)。ページ一覧・編集の全画面分は実行先表の拒否を検査し、編集の物理入口は隠蔽加工で確認する試験を記述した。

## 未確認・引き継ぎ

- コンパイル、上記試験、既存回帰試験、グリフ検査、実機での HWND / F12 の最小化を実行していない。
- native 配送は接続済み。presenter の Esc 先取りを維持する仕様以外に判断待ちはない。
- 並行担当との統合では assigned_route.rs・assigned_action.rs・assigned_*.rs・gamepad_input.rs の小さな差分を照合すること。
- detached の接続記録は detached-rework-plan.md に追記。独立レビューを受けたとは記録していない。

## 変更したファイル

- `docs/architecture-overview.md`
- `docs/detached-rework-plan.md`
- `docs/input-assignment-1212-a2-actions.md`
- `docs/input-assignment-1212-a3-actions.md`
- `docs/input-assignment-1212-a4-actions.md`
- `docs/input-assignment-1212-d3-implementation.md`
- `docs/input-assignment-unify-1212-plan.md`
- `docs/keymap-spec.md`
- `docs/keymap.ini.default`
- `docs/ring-keyaction-parity.md`
- `htdocs/mimageviewer/manual/settings.html`
- `htdocs/mimageviewer/manual/shortcuts.html`
- `src/app.rs`
- `src/app/assigned_action.rs`
- `src/app/assigned_video_action.rs`
- `src/app/gamepad_input.rs`
- `src/app/gamepad_input/d3_tests.rs`
- `src/app/native_video.rs`
- `src/app/search_nav_entry_inventory_tests.rs`
- `src/app/update_phases.rs`
- `src/assigned_route.rs`
- `src/assigned_route/input_assignment_1212.rs`
- `src/keymap.rs`
- `src/operation_customize_agent/tests.rs`
- `src/ring_shortcut.rs`
- `src/ui_fullscreen.rs`
- `src/ui_fullscreen/favorite_picker_key_tests.rs`
- `src/ui_fullscreen/arrow_owner.rs`
- `src/ui_fullscreen/assigned_image_action.rs`
- `src/ui_fullscreen/assigned_video_action.rs`

確認実績: `cargo fmt` を1回実行し終了コード0。`git diff --check` は問題なし。コンパイル・試験・ビルド・レビューは未実施。

## 検収後の追加4点 (今回差分、試験・レビュー未実施)

- 11キーの分類は対応する RingActionId::assignment_category を直接使う。表示名・保存ID・既定は変更しない。
- 製品コード名は execute_ring_command_key_action / handle_favorite_picker_keys / take_favorite_picker_keys / FAVORITE_PICKER_HELP に改名。
- 案内文は「左右:タブ切替  上下:選択  A/Enter:移動  B/Start/Esc:閉じる」で両描画が共用。
- 追加試験: d3_assignment_categories_match_legacy_ring_commands。
- 追加試験: d3_native_picker_directions_share_pad_and_block_background::{d3_up,d3_down,d3_left,d3_right}。
- 追加試験: d3_native_picker_confirm_and_cancel_share_pad_close_and_navigation。
- 追加試験: d3_native_picker_opening_enter_repeat_does_not_confirm。
- 追加試験: d3_native_picker_detached_confirmation_keeps_pad_terminal_close_owner (gamepad_input.rs)。
- 追加試験: d3_native_backdrop_picker_claims_keys_before_forwarding_and_fixed_escape (src/ui_fullscreen/favorite_picker_key_tests.rs)。
- すべて未実行、所要時間未計測。最終 cargo fmt 一回以外の cargo は実行しない。

今回の確認実績: cargo fmt を1回実行し終了コード0。git diff --check は問題なし。追加差分のコンパイル・試験・レビュー・実機確認は未実施。

今回変更したファイル (改名の呼び出し先を含む):

- `docs/architecture-overview.md`
- `docs/detached-rework-plan.md`
- `docs/input-assignment-1212-d3-implementation.md`
- `docs/input-assignment-unify-1212-plan.md`
- `docs/keymap-spec.md`
- `htdocs/mimageviewer/manual/settings.html`
- `htdocs/mimageviewer/manual/shortcuts.html`
- `src/app.rs`
- `src/app/assigned_action.rs`
- `src/app/assigned_video_action.rs`
- `src/app/gamepad_input.rs`
- `src/app/gamepad_input/d3_tests.rs`
- `src/app/native_video.rs`
- `src/app/update_phases.rs`
- `src/assigned_route.rs`
- `src/keymap.rs`
- `src/ui_fullscreen.rs`
- `src/ui_fullscreen/assigned_image_action.rs`
- `src/ui_fullscreen/assigned_video_action.rs`
- `src/ui_fullscreen/favorite_picker_key_tests.rs`
