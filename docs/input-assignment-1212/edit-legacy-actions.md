# 編集画面の既存 ID の実行監査 (§1.1212 P2-1)

コードの読み。実機・試験は未実行。入口は `apply_own_assigned_input` (src/app/gamepad_input.rs:4492)。
編集画面の既存 ID は `row_key` (src/assigned_route.rs:1488) に編集のキー本体が無いため、
`apply_ring_action_in_phase` (src/app/gamepad_input.rs:9834) へ進む。
以下は既存 ID 全215件を明示し、各編集画面の「ボタン/ジェスチャ」を記す。
W=働く、C=条件つきで働く、D=編集中のため必ず断る、X=この入力の候補外、S=安全上の候補外。
D は画面別の新規候補から除く。編集共通ジェスチャと画像から引き継ぐ発売済みの値は保持し、理由を出す。
共通前提は、その編集画面と表示対象が有効で、入力の配送を受け付けること。
条件欄は対象なし・準備中等の通常の拒否を含む。まれな I/O 失敗は分類を変えない。
6画面とも同じ結果になるのは `is_overlay_edit_mode_active` が active_page_edit_tool の6種をまとめて見るため (src/ui_conceal.rs:119)。
画像の本体を編集のキー本体に読み替えない。編集中を理由に断る本体の条件は変更しない。

| ID | 消しゴム | 隠蔽 | 切り取り | SNS分割 | テキスト | 補正レイヤー | 条件・本体の根拠 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `none` | W/W | W/W | W/W | W/W | W/W | W/W | なしの指定: src/app/gamepad_input.rs:4502 |
| `script_slot_1` | D/D | D/D | D/D | D/D | D/D | D/D | 編集中は必ず断る: src/app/operation_script_runtime.rs:594 |
| `script_slot_2` | D/D | D/D | D/D | D/D | D/D | D/D | 編集中は必ず断る: src/app/operation_script_runtime.rs:594 |
| `script_slot_3` | D/D | D/D | D/D | D/D | D/D | D/D | 編集中は必ず断る: src/app/operation_script_runtime.rs:594 |
| `script_slot_4` | D/D | D/D | D/D | D/D | D/D | D/D | 編集中は必ず断る: src/app/operation_script_runtime.rs:594 |
| `script_slot_5` | D/D | D/D | D/D | D/D | D/D | D/D | 編集中は必ず断る: src/app/operation_script_runtime.rs:594 |
| `script_slot_6` | D/D | D/D | D/D | D/D | D/D | D/D | 編集中は必ず断る: src/app/operation_script_runtime.rs:594 |
| `script_slot_7` | D/D | D/D | D/D | D/D | D/D | D/D | 編集中は必ず断る: src/app/operation_script_runtime.rs:594 |
| `script_slot_8` | D/D | D/D | D/D | D/D | D/D | D/D | 編集中は必ず断る: src/app/operation_script_runtime.rs:594 |
| `script_slot_9` | D/D | D/D | D/D | D/D | D/D | D/D | 編集中は必ず断る: src/app/operation_script_runtime.rs:594 |
| `script_slot_10` | D/D | D/D | D/D | D/D | D/D | D/D | 編集中は必ず断る: src/app/operation_script_runtime.rs:594 |
| `script_slot_11` | D/D | D/D | D/D | D/D | D/D | D/D | 編集中は必ず断る: src/app/operation_script_runtime.rs:594 |
| `script_slot_12` | D/D | D/D | D/D | D/D | D/D | D/D | 編集中は必ず断る: src/app/operation_script_runtime.rs:594 |
| `script_slot_13` | D/D | D/D | D/D | D/D | D/D | D/D | 編集中は必ず断る: src/app/operation_script_runtime.rs:594 |
| `script_slot_14` | D/D | D/D | D/D | D/D | D/D | D/D | 編集中は必ず断る: src/app/operation_script_runtime.rs:594 |
| `script_slot_15` | D/D | D/D | D/D | D/D | D/D | D/D | 編集中は必ず断る: src/app/operation_script_runtime.rs:594 |
| `script_slot_16` | D/D | D/D | D/D | D/D | D/D | D/D | 編集中は必ず断る: src/app/operation_script_runtime.rs:594 |
| `script_slot_17` | D/D | D/D | D/D | D/D | D/D | D/D | 編集中は必ず断る: src/app/operation_script_runtime.rs:594 |
| `script_slot_18` | D/D | D/D | D/D | D/D | D/D | D/D | 編集中は必ず断る: src/app/operation_script_runtime.rs:594 |
| `script_slot_19` | D/D | D/D | D/D | D/D | D/D | D/D | 編集中は必ず断る: src/app/operation_script_runtime.rs:594 |
| `script_slot_20` | D/D | D/D | D/D | D/D | D/D | D/D | 編集中は必ず断る: src/app/operation_script_runtime.rs:594 |
| `add_to_book` | C/C | C/C | C/C | C/C | C/C | C/C | 追加先・保存先・素材が利用可能、処理中でない: src/ui_fullscreen.rs:65844 |
| `add_to_collection` | C/C | C/C | C/C | C/C | C/C | C/C | 追加先・保存先・素材が利用可能、処理中でない: src/app/gamepad_input.rs:10912 |
| `pin_representative_thumb` | C/C | C/C | C/C | C/C | C/C | C/C | 追加先・保存先・素材が利用可能、処理中でない: src/app.rs:53297 |
| `toggle_detached_viewer` | C/C | C/C | C/C | C/C | C/C | C/C | 対象窓・閉じる先が利用可能、Remote・開く処理等の拒否条件外: src/app.rs:103950 |
| `toggle_window_mode` | C/C | C/C | C/C | C/C | C/C | C/C | Windows、対象窓があり別窓切替処理中でない: src/app/gamepad_input.rs:10657 ? src/app.rs:79389 |
| `toggle_maximize` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `minimize_window` | C/C | C/C | C/C | C/C | C/C | C/C | 対象窓・閉じる先が利用可能、Remote・開く処理等の拒否条件外: src/app/gamepad_input.rs:10769 |
| `close_main_window` | S/S | S/S | S/S | S/S | S/S | S/S | 編集時の安全上の候補外: src/app/gamepad_input.rs:9362 |
| `quit_application` | S/S | S/S | S/S | S/S | S/S | S/S | 編集時の安全上の候補外: src/app/gamepad_input.rs:9362 |
| `close_fullscreen` | C/C | C/C | C/C | C/C | C/C | C/C | 対象窓・閉じる先が利用可能、Remote・開く処理等の拒否条件外: src/app/gamepad_input.rs:10684 ? src/app.rs:92178 |
| `open_preferences` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `open_operation_customize` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `clear_recent_folders` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `clear_search_input_history` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `clear_reading_history` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `clear_quick_folder_slots` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `cycle_favorite` | C/C | C/C | C/C | C/C | C/C | C/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/gamepad_input.rs:11402 |
| `open_favorite_1` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/gamepad_input.rs:9470 |
| `open_favorite_2` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/gamepad_input.rs:9470 |
| `open_favorite_3` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/gamepad_input.rs:9470 |
| `open_favorite_4` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/gamepad_input.rs:9470 |
| `open_favorite_5` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/gamepad_input.rs:9470 |
| `open_favorite_6` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/gamepad_input.rs:9470 |
| `open_favorite_7` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/gamepad_input.rs:9470 |
| `open_favorite_8` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/gamepad_input.rs:9470 |
| `open_favorite_9` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/gamepad_input.rs:9470 |
| `open_favorite_10` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/gamepad_input.rs:9470 |
| `open_favorite_11` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/gamepad_input.rs:9470 |
| `open_favorite_12` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/gamepad_input.rs:9470 |
| `open_favorite_13` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/gamepad_input.rs:9470 |
| `open_favorite_14` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/gamepad_input.rs:9470 |
| `open_favorite_15` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/gamepad_input.rs:9470 |
| `open_favorite_16` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/gamepad_input.rs:9470 |
| `open_favorite_17` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/gamepad_input.rs:9470 |
| `open_favorite_18` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/gamepad_input.rs:9470 |
| `open_favorite_19` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/gamepad_input.rs:9470 |
| `open_favorite_20` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/gamepad_input.rs:9470 |
| `open_collection_1` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_collection_2` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_collection_3` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_collection_4` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_collection_5` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_collection_6` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_collection_7` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_collection_8` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_collection_9` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_collection_10` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_collection_11` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_collection_12` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_collection_13` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_collection_14` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_collection_15` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_collection_16` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_collection_17` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_collection_18` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_collection_19` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_collection_20` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `collection_prev` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `collection_next` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_book_1` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_book_2` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_book_3` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_book_4` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_book_5` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_book_6` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_book_7` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_book_8` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_book_9` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_book_10` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_book_11` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_book_12` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_book_13` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_book_14` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_book_15` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_book_16` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_book_17` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_book_18` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_book_19` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_book_20` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `book_prev` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `book_next` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先の登録があり、snapshot・別の場所を開く処理等の拒否条件外: src/app/saved_group_actions.rs:380 ? src/app/gamepad_input.rs:9898 |
| `open_drive_c` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/drive_jump.rs:183 |
| `open_drive_d` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/drive_jump.rs:183 |
| `open_drive_e` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/drive_jump.rs:183 |
| `open_drive_f` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/drive_jump.rs:183 |
| `open_drive_g` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/drive_jump.rs:183 |
| `open_drive_h` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/drive_jump.rs:183 |
| `open_drive_i` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/drive_jump.rs:183 |
| `open_drive_j` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/drive_jump.rs:183 |
| `open_drive_k` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/drive_jump.rs:183 |
| `open_drive_l` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/drive_jump.rs:183 |
| `open_drive_m` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/drive_jump.rs:183 |
| `open_drive_n` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/drive_jump.rs:183 |
| `open_drive_o` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/drive_jump.rs:183 |
| `open_drive_p` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/drive_jump.rs:183 |
| `open_drive_q` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/drive_jump.rs:183 |
| `open_drive_r` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/drive_jump.rs:183 |
| `open_drive_s` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/drive_jump.rs:183 |
| `open_drive_t` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/drive_jump.rs:183 |
| `open_drive_u` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/drive_jump.rs:183 |
| `open_drive_v` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/drive_jump.rs:183 |
| `open_drive_w` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/drive_jump.rs:183 |
| `open_drive_x` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/drive_jump.rs:183 |
| `open_drive_y` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/drive_jump.rs:183 |
| `open_drive_z` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/drive_jump.rs:183 |
| `open_location_drive_list` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/gamepad_input.rs:9501 |
| `open_location_reading_history` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/gamepad_input.rs:9501 |
| `open_location_rating_1` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/gamepad_input.rs:9501 |
| `open_location_rating_2` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/gamepad_input.rs:9501 |
| `open_location_rating_3` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/gamepad_input.rs:9501 |
| `open_location_rating_4` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/gamepad_input.rs:9501 |
| `open_location_rating_5` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/gamepad_input.rs:9501 |
| `open_location_books_root` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/gamepad_input.rs:9501 |
| `open_location_desktop` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/gamepad_input.rs:9501 |
| `open_location_pictures` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/gamepad_input.rs:9501 |
| `open_location_downloads` | X/C | X/C | X/C | X/C | X/C | X/C | 移動先が利用可能、snapshot 等の拒否条件外: src/app/gamepad_input.rs:9501 |
| `grid_toggle_details` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_toggle_snapshot_lock` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_toggle_check` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_select_all` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_organize_files` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_open_selected_as_page` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_open_selected_as_list` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_scroll_top` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_scroll_bottom` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_move_first` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_move_last` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_column_count_1` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_column_count_2` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_column_count_3` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_column_count_4` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_column_count_5` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_column_count_6` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_column_count_7` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_column_count_8` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_column_count_9` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_column_count_10` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_column_count_11` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_column_count_12` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_column_count_13` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_column_count_14` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_column_count_15` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_column_count_16` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_column_count_17` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_column_count_18` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_column_count_19` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_column_count_20` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_history_back` | C/C | C/C | C/C | C/C | C/C | C/C | 移動先があり、開く処理・履歴移動を受け付ける状態: src/app/gamepad_input.rs:10258 |
| `grid_history_forward` | C/C | C/C | C/C | C/C | C/C | C/C | 移動先があり、開く処理・履歴移動を受け付ける状態: src/app/gamepad_input.rs:10259 |
| `grid_parent_folder` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `grid_physical_parent_folder` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `tree_folder_prev` | C/C | C/C | C/C | C/C | C/C | C/C | 移動先があり、開く処理・履歴移動を受け付ける状態: src/app/gamepad_input.rs:9652 ? src/ui_fullscreen.rs:50509 |
| `tree_folder_next` | C/C | C/C | C/C | C/C | C/C | C/C | 移動先があり、開く処理・履歴移動を受け付ける状態: src/app/gamepad_input.rs:9652 ? src/ui_fullscreen.rs:50509 |
| `sibling_folder_prev` | C/C | C/C | C/C | C/C | C/C | C/C | 移動先があり、開く処理・履歴移動を受け付ける状態: src/app/gamepad_input.rs:9652 ? src/ui_fullscreen.rs:50509 |
| `sibling_folder_next` | C/C | C/C | C/C | C/C | C/C | C/C | 移動先があり、開く処理・履歴移動を受け付ける状態: src/app/gamepad_input.rs:9652 ? src/ui_fullscreen.rs:50509 |
| `image_home` | C/C | C/C | C/C | C/C | C/C | C/C | 移動先があり、開く処理・履歴移動を受け付ける状態: src/ui_fullscreen.rs:50133 |
| `image_page_overview` | D/D | D/D | D/D | D/D | D/D | D/D | 編集中は必ず断る: src/app/page_overview.rs:223 |
| `image_end` | C/C | C/C | C/C | C/C | C/C | C/C | 移動先があり、開く処理・履歴移動を受け付ける状態: src/ui_fullscreen.rs:50133 |
| `image_spread_shift_left` | C/C | C/C | C/C | C/C | C/C | C/C | 見開きの移動先があり、ランダム再生等の拒否条件外: src/app/gamepad_input.rs:10830 ? src/ui_fullscreen.rs:36876 |
| `image_spread_shift_right` | C/C | C/C | C/C | C/C | C/C | C/C | 見開きの移動先があり、ランダム再生等の拒否条件外: src/app/gamepad_input.rs:10830 ? src/ui_fullscreen.rs:36876 |
| `image_spread_shift_prev` | C/C | C/C | C/C | C/C | C/C | C/C | 見開きの移動先があり、ランダム再生等の拒否条件外: src/app/gamepad_input.rs:10830 ? src/ui_fullscreen.rs:36876 |
| `image_spread_shift_next` | C/C | C/C | C/C | C/C | C/C | C/C | 見開きの移動先があり、ランダム再生等の拒否条件外: src/app/gamepad_input.rs:10830 ? src/ui_fullscreen.rs:36876 |
| `image_spread_step_prev` | C/C | C/C | C/C | C/C | C/C | C/C | 見開きの移動先があり、ランダム再生等の拒否条件外: src/app/gamepad_input.rs:10830 ? src/ui_fullscreen.rs:36876 |
| `image_spread_step_next` | C/C | C/C | C/C | C/C | C/C | C/C | 見開きの移動先があり、ランダム再生等の拒否条件外: src/app/gamepad_input.rs:10830 ? src/ui_fullscreen.rs:36876 |
| `image_rotate_left` | C/C | C/C | C/C | C/C | C/C | C/C | Double 見開き以外: src/app/gamepad_input.rs:10311 |
| `image_rotate_right` | C/C | C/C | C/C | C/C | C/C | C/C | Double 見開き以外: src/app/gamepad_input.rs:10311 |
| `image_capture` | C/C | C/C | C/C | C/C | C/C | C/C | 最終合成素材を利用可能、処理中でない。比較ピンは見開き外、既存ピンの解除も可: src/ui_fullscreen.rs:65075 ? src/ui_fullscreen.rs:65610 |
| `image_toggle_metadata` | W/W | W/W | W/W | W/W | W/W | W/W | 表示中のパネル・表示設定を切り替える: src/app/gamepad_input.rs:9862 |
| `image_slideshow` | D/D | D/D | D/D | D/D | D/D | D/D | 編集中は必ず断る: src/ui_fullscreen.rs:49120 |
| `image_zoom_mode` | D/D | D/D | D/D | D/D | D/D | D/D | 編集中は必ず断る: src/ui_fullscreen.rs:16332 |
| `image_pixel_grid` | W/W | W/W | W/W | W/W | W/W | W/W | 表示中のパネル・表示設定を切り替える: src/app/gamepad_input.rs:10375 |
| `image_background_cycle` | C/C | C/C | C/C | C/C | C/C | C/C | 透過画像: src/app/gamepad_input.rs:10995 |
| `image_fit_mode_cycle` | S/S | S/S | S/S | S/S | S/S | S/S | 編集時の安全上の候補外: src/app/gamepad_input.rs:9362 |
| `image_compare_pin` | C/C | C/C | C/C | C/C | C/C | C/C | 最終合成素材を利用可能、処理中でない。比較ピンは見開き外、既存ピンの解除も可: src/ui_fullscreen.rs:64775 ? src/ui_fullscreen.rs:65654 |
| `copy_files` | C/C | C/C | C/C | C/C | C/C | C/C | 対象パス・元画像・実在フォルダを利用可能: src/app/gamepad_input.rs:10034 ? src/ui_dialogs/context_menu.rs:1016 |
| `copy_edited_image` | D/D | D/D | D/D | D/D | D/D | D/D | 編集中は必ず断る: src/ui_fullscreen.rs:66538 |
| `image_copy_to_clipboard` | C/C | C/C | C/C | C/C | C/C | C/C | 対象パス・元画像・実在フォルダを利用可能: src/app/gamepad_input.rs:10034 ? src/ui_dialogs/context_menu.rs:1016 |
| `image_open_folder` | C/C | C/C | C/C | C/C | C/C | C/C | 対象パス・元画像・実在フォルダを利用可能: src/app/gamepad_input.rs:10395 |
| `image_copy_path` | C/C | C/C | C/C | C/C | C/C | C/C | 対象パス・元画像・実在フォルダを利用可能: src/app/gamepad_input.rs:10034 ? src/ui_dialogs/context_menu.rs:1016 |
| `image_copy_file_name` | C/C | C/C | C/C | C/C | C/C | C/C | 対象パス・元画像・実在フォルダを利用可能: src/app/gamepad_input.rs:10034 ? src/ui_dialogs/context_menu.rs:1016 |
| `video_capture` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `video_mute` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `video_loop` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `video_bookmark` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `video_marker_prev` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `video_marker_next` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `video_tile_mode` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `video_external_player` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `video_seek_back_small` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `video_seek_forward_small` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `video_seek_back_medium` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `video_seek_forward_medium` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `video_seek_back_large` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |
| `video_seek_forward_large` | X/X | X/X | X/X | X/X | X/X | X/X | 対象画面外: src/ring_shortcut.rs:2298 |

## ほかの画面の追跡

- ページ一覧の既存 ID は `page_overview_key_action` と実行可能集合で絞る (src/app/gamepad_input.rs:3205、src/ui_fullscreen/page_overview.rs:760、同:786)。
  画面別では None と対応する7操作だけが残り、引き継ぎの非対応値は保持する。画面の存在だけで必ず断る追加 ID はない。
- 画像・動画の既存 ID で新たに増えるのは、マウスボタンの場所移動。
  お気に入り (src/app/gamepad_input.rs:9470)、本棚・コレクション (src/app/saved_group_actions.rs:380)、
  ドライブ (src/app/drive_jump.rs:183)、場所 (src/app/gamepad_input.rs:9501) は、
  既存のリングと同じ本体へ進み、画像・動画という理由では必ず断らない。snapshot・移動先未登録等は条件つきの拒否。
- 新しい `Key` は `action_screens` → `run_assigned_action` → 画像 `run_assigned_image_action` / 動画
  `run_assigned_native_video_action` / egui動画 `apply_assigned_egui_video_action` の本体へ追跡した。
  画像のアニメーション操作、動画の video-only 操作、音楽限定 Undo、動画ファイル限定の音声表示切替は
  `key_condition` の条件付きであり、画面全体で必ず断る操作ではない (src/assigned_route.rs:1138)。
  画像の受付は src/ui_fullscreen/assigned_image_action.rs:457・同:494、egui動画は src/ui_fullscreen/assigned_video_action.rs:135、
  native 動画は src/app/assigned_video_action.rs:657。素材準備・比較・モーダル等の条件は本体のまま。
  v6.6.0 で選べた値の候補削減はしない。今回の新規候補からの追加除外は編集の3操作のみ。

## 別 viewport の入力所有者 (P2-2)

`assigned_remote_target` は実行窓と ctx の viewport の差だけを見る。Grid はメインの操作なので対象外。
画像の resolve_fs_key_surface_route / keyboard_owner_for_pass / IME / TextEdit / history permit、
ページ一覧の page_overview_key_owner_allowed / keymap owner / resolve_fs_key_surface_route、
編集の同じ所有者判定・history permit と Text/LocalAdjust の help・bucket の wants-keyboard 判定、
egui動画/音楽の wants-keyboard・音楽モーダル・前面メニュー判定は、別窓のとき対象窓の TextEdit / IME / Popup と本体の状態を見る。
native動画は native_assigned_input_blocked の対象プレイヤーの routing snapshot を引き続き見る (ctx の所有者は読まない)。
画像とegui動画の旧 remote_pad 分岐は remote_target に改名して共用した。
画像/音楽の本体に残っていた Undo の history permit と CVD の cvd_sim_shortcuts_allowed も、
対象窓の受付が終わったときは root の ctx で再判定しない。
編集で除外されていた理由はパッドの編集禁止であり、マウスへの一般化は不要。
パッド自身の配送入口で編集を除外する現行動作は維持する。
編集の prepare_edit_key_pass (物理 hold) と crop/SNS drag の終了判定は対象窓の描画パスに任せ、
root pass の入力で実行しない。キーの本体はその場で呼ぶ。既存 ID の配送、窓と世代の照合、取り出し回数は変更しない。

## 追加した回帰試験と期待

試験は追加のみ。既存の試験の期待は変更していない。パッドの既存試験は共用関数の改名に追従しただけ。
既存の egui 動画本体試験には、同じ viewport で実行する引数 false を渡した (期待はそのまま)。

- `edit_legacy_audit_covers_every_id_screen_and_pointer_input`: 215 ID × 編集6画面 × ボタン/ジェスチャ。
  現在の候補列挙と表の ID 集合も一致させ、新しい既存 ID の分類漏れを検出する。D の既存/引き継ぎ値を保持することも検査。
- `assigned_edit_rejecting_legacy_bodies_are_not_offered_or_dispatched`
  (実行名/フィルター `assigned_edit_rejecting_legacy_parts::p0`〜`p15`、16分割):
  編集拒否を持つ24操作 (スクリプト20・ページ一覧・今回の3つ) と安全上の3操作を全6画面の実入口へ送る。
  3ボタンとジェスチャの648通りで、候補から外れ、編集状態・スライドショー・ズームが変わらないことを検査。
  修正前は今回の3つに execution=Ok / selectable=Ok が返るので、候補の is_err と監査表の D の照合が失敗する。
  それぞれ本体の slideshow 編集ガード、zoom の context_ok、edited clipboard の編集ガードは変更していない。
- `assigned_parked_pointer_commands_use_target_owner`
  (実行名/フィルター `assigned_parked_pointer_target_owner_parts::p0`〜`p7`、8分割): 画像・egui動画・音楽・ページ一覧・編集6画面。
  窓へ命令を保管し、activation 後の実際の pending 取り出し入口でリング/ジェスチャを実行する。
  root の実 TextEdit フォーカス中に対象窓で受け付け、対象窓の実 TextEdit/Popup では拒否すること、二度目は取り出せないこと、
  受理時の対象窓 repaint と main/兄弟のズーム・ページ位置の不変を検査。
  Help は既存の全体共通の画面なので窓別の不変検査に使わず、表示の有無を配送結果として見る。
  画像/音楽の CVD・Undo、消しゴム/テキストの Undo、補正レイヤーの Bucket も含め、本体で root の所有者を再確認しないことを検査。
  編集リングは元から候補外で、画面照合で破棄する期待を維持する。

`cargo fmt` のみ実行し成功。追加・既存の試験、ビルド、独立レビュー、実機確認は未実施。
残る確認は追加試験のコンパイルと実行、既存パッド試験の再利用/実行、および native 動画を含む実機の所有者・IME確認。
