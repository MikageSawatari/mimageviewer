# §1.1319 段 2 の作業記録 (2026-12-26、未検証)

正本は [redesign-1319.md](redesign-1319.md)。段1の変更とは分け、新しい画面だけを追加する。アプリからはまだ呼ばない。段3の入力ページ、段4の動きの設定と切り替えは未実装。

## ファイルと状態

`screen/mod.rs` が唯一の入口。下書きと `State` を受け、なし・保存・破棄・共有への結果を返す。`state.rs` は親の選択・絞り込み・計算のキャッシュと `SmallWindow` を持つ。小さい窓の下書きは enum の中だけで、PreferencesState や egui の一時データへ開閉を分散しない。

`table.rs` は既存の行と系列表から見える行だけ描く。`detail.rs` と `assignment.rs` はキーと保存先別の割り当て・短い理由を描く。`windows.rs` が Modal、キーの行き先、結果と決定の予約を共用し、`key_pick.rs`・`input_add.rs`・`gesture.rs` が各本文を受け持つ。

受理条件は既存の parse/binding_policy・BindingConflict・assigned_route・row_owner・select_targets に従う。`change.rs` に操作単位のキーの既定復帰だけを追加。既存の予約キーは警告であり、新しい禁止にはしない。キーを選び直す時と下書きの変更時以外に、全操作のキー・重なり・割り当てを作り直さない。

## 試験と画像

実画面の保存・取消・Esc・Enter・反復・Tab・IME、キーの書式/長押し/使用数/相手の解除、画面を選んだ追加、描き取りと入れ替え、保存元別の×、引き継ぎ停止、番号選択と相手への移動、親の入力遮断、大小の結果/決定の矩形を `screen/tests.rs` に置く。構築と入力の一覧には、新しい画面がまだAppに接続されていないことと実際の試験の入口を明記する。

`OperationScreenSnapshot` を介して `tests/ui_snapshot.rs` の `operation_screen_` から、詳細の暗/明/大小、未選択・番号・絞り込み、キー選択の各状態、3つの追加窓と確認2種を描く。PNGは生成しない。参照用の下絵は読み取りのみ。

cargoは最後のfmtのみ。コンパイル・試験・画像の生成・実機確認は未実施。段1の既存試験を消したり期待を変えたりしていない。

## 追加した試験 (すべて未実施)

- `operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft`
- `operation_screen_key_capture_text_policy_and_peer_checkbox_are_transactional`
- `operation_screen_small_windows_keep_results_actions_and_parent_fixed_at_both_sizes`
- `operation_screen_confirmation_enter_does_not_decide_and_accept_changes_only_its_destinations`
- `operation_screen_filters_clear_and_number_selection_preserve_family_ownership`
- `operation_screen_key_enter_tab_function_keys_and_repeats_have_one_owner`
- `operation_screen_key_peer_removal_reservations_and_three_key_limit_use_the_existing_policy`
- `operation_screen_ime_preedit_does_not_cancel_or_commit_a_key_draft`
- `operation_screen_input_add_is_local_until_decide_and_uses_checked_screens_only`
- `operation_screen_empty_screen_selection_and_unchanged_input_cannot_decide`
- `operation_screen_gesture_strokes_are_a_draft_and_duplicate_replacement_is_explicit`
- `operation_screen_actual_cross_removes_one_saved_owner_without_reviving_a_fallback`
- `operation_screen_multi_owner_cross_is_confirmed_and_common_gestures_have_one_cross`
- `operation_screen_number_changes_and_peer_navigation_select_the_requested_virtual_row`
- `operation_screen_removing_a_key_and_restoring_defaults_do_not_change_other_actions`
- `operation_screen_dropdown_escape_is_not_a_modal_cancel_and_the_parent_escape_is_a_noop`
- `operation_screen_opening_frame_disables_parent_and_cancel_does_not_reach_save`
- `operation_screen_changing_key_or_input_keeps_the_modal_rect_and_footer_exactly_fixed`
- `operation_screen_modifier_hold_capture_and_long_gesture_limits_do_not_write`
- `operation_screen_top_band_and_decision_rows_are_inside_both_small_viewports`
- `operation_screen_discard_confirmation_preserves_the_draft_until_explicit_decision`
- `operation_screen_all_five_filters_clear_together_and_conflicts_replace_other_filters`
- `operation_screen_image_inheritance_and_explicit_page_owner_are_distinguished_in_the_actual_detail`
- `operation_screen_ime_owns_enter_even_when_the_decision_button_has_focus`
- `operation_screen_opening_key_pick_does_not_capture_its_parent_enter_on_a_discard_pass`
- `redesign_1319_reset_action_keys_restores_only_the_named_action_and_removes_raw_overrides`
- `typing_operation_screen_fields`
- `dialog_stability_operation_screen_modal_ownership`
- `operation_screen_layout_rows_sections_and_filters_are_visible_at_all_sizes`
- `operation_screen_keyboard_keys_fit_without_overlap_at_all_sizes`
- `operation_screen_compact_windows_use_their_space_and_fitting_content_has_no_bar`
- `dialog_stability_operation_screen_layout_contract`

試験の削除・名前変更は無し。配置修正で決定ボタンの文を窓別の「追加」「外す」「捨てて閉じる」へ、番号選択の検索名を「番号」へ合わせた。割り当て・取消・入力遮断・矩形の一致の検査は維持する。`operation_screen_key_capture_text_policy_and_peer_checkbox_are_transactional` と `operation_screen_key_peer_removal_reservations_and_three_key_limit_use_the_existing_policy` は、自分にはまだ無いキーを選ぶ重なりの材料へ直したため、相手のキーをF13からF14へ合わせた。`operation_screen_number_changes_and_peer_navigation_select_the_requested_virtual_row` は、番号選択後の状態の検査を残して読み上げ名を合わせた。`operation_screen_top_band_and_decision_rows_are_inside_both_small_viewports` の決定ボタン名も「追加」へ合わせた。

## 画像用の場面 (生成は未実施)

- `operation_screen_detail_dark`
- `operation_screen_detail_light`
- `operation_screen_detail_small`
- `operation_screen_detail_200`
- `operation_screen_empty`
- `operation_screen_family`
- `operation_screen_filtered`
- `operation_screen_key_before_dark`
- `operation_screen_key_before_small`
- `operation_screen_key_unused_dark`
- `operation_screen_key_unused_small`
- `operation_screen_key_overlap_dark`
- `operation_screen_key_overlap_small`
- `operation_screen_key_fixed_dark`
- `operation_screen_key_fixed_small`
- `operation_screen_full_dark`
- `operation_screen_full_small`
- `operation_screen_button_dark`
- `operation_screen_button_small`
- `operation_screen_direction_dark`
- `operation_screen_direction_small`
- `operation_screen_draw_before_dark`
- `operation_screen_draw_before_small`
- `operation_screen_draw_after_dark`
- `operation_screen_draw_after_small`
- `operation_screen_draw_used_dark`
- `operation_screen_draw_used_small`
- `operation_screen_remove_dark`
- `operation_screen_remove_small`
- `operation_screen_discard_dark`
- `operation_screen_discard_small`
- `operation_screen_key_before_200`
- `operation_screen_key_unused_200`
- `operation_screen_key_overlap_200`
- `operation_screen_key_fixed_200`
- `operation_screen_full_200`
- `operation_screen_button_200`
- `operation_screen_direction_200`
- `operation_screen_draw_before_200`
- `operation_screen_draw_after_200`
- `operation_screen_draw_used_200`
- `operation_screen_remove_200`
- `operation_screen_discard_200`
- `operation_screen_button_after_dark`
- `operation_screen_family_light`


## 画像を受けた配置の修正 (未検証)

A1〜7: 子領域は矩形と縦配置を明示し、12ポイントの余白、絞り込みの帯、右端の区画ボタン、横に並ぶキー、番号の読み上げ名と既定復帰の無効化を実装。縦バーは幅だけ予約して必要時のみ表示する。
B1〜5: 種類別の外幅 (キー1000・ボタン/方向640・描く600・確認560まで) と高さ、18ポイントの内側余白、本文直下の結果、確認の表と入力名入り見出し、用途別の「追加」「外す」「捨てて閉じる」に変更。
C1〜4: 図を1つの基本幅で3塊に配置し、短い図中表示と元の読み上げ名を共用。使用中と選択中の配色を分け、結果の相手・チェック・案内を重複なく描く。
D1〜2・E1〜4: ボタン/方向を全面選択の表にし、描く窓は説明・枠・形・画面・結果の順にする。矢じりを拡大。
F1〜3: 割り当て絞り込みをenum化し、行の構築と描画を分離。空の検索では行ごとの検索文字列を作らない。
G1〜3: 画像用には別ウィンドウの操作を3画面へ割り当て、画像からページ一覧への引き継ぎ、キー2つ、形2つを用意。ボタン選択後と番号付きの明るい場面を追加。
H1〜6: 行数・区画の上下・見出しとボタン・絞り込み・キーの矩形・窓の占有率・不要なバーを実画面で検査する試験を追加。試験・画像生成は未実施。既存の決定ボタン名と番号の検索は新しい読み上げ名に合わせた。


確認の高さは見出し・表の行数・結果・ボタンから求め、空の本文領域を足さない。その他の窓はキー図6段、ボタン3行、方向8行と結果用の場所を基準にし、選択や誤りで変えない。窓の外側に12ポイント以上を残す。追加の配置試験は1400×900、1093×614、960×540 (2.0) を対象に、20/8/8行、区画とボタン、全キー (無効なInsert/NumLockを含む)、占有率、収まる内容のバー非表示を見る。コンパイル・試験・修正後の画像生成は未実施。

## 再生成後の追加修正 (未検証)

詳細は保存先をまとめてから理由別に分け、画面と理由を続けて折り返す。編集共通は分割しない。表の入力は画面名をホバーに残して短縮し、番号の0件を「-」にする。キー図は実寸で字を縮めて中央に描き、使用中を警告色の混色にした。追加窓の空欄、見出し線、未選択の案内、描く窓の差分の重複と高さを修正。draw_afterは新しい3動作の形にした。

IMEの2件は試験・画像の器で共有IME pluginの設置が不足していた。製品は起動時に設置するため、段3で毎コマの設置を外し、器のwith_context_setupへ移した。帯は本文が小さい窓を開いた後に描き、同じコマで無効にする。反復2件は最初の押下が無い試験を、押下→反復→離す順へ変更し、初回の正当な決定と反復を分けた。キー図は文字のgalleyまで検査。絞り込みは役割と名前で選択肢を指定する。

追加試験: `operation_screen_reason_rows_keep_saved_owners_together_and_crosses_local`、`operation_screen_family_empty_counts_and_gesture_result_lines_are_painted`。既存のキー図試験は文字の実寸と行数も検査する。明るいキー図の画像場面 `operation_screen_key_overlap_light` を追加。型の別名の利用者修正は維持し、新しい側のIdはuniqueへ変更。ビルド・試験・画像生成・Windows実IMEは未実施。

## 段2の仕上げ (未検証)

外す確認の表は、画面と操作を列幅で測った同じgalleyで描き、その行高の合計を窓と結果の高さに使う。収まる間はバーを出さず、画面で切られる時だけ本文をスクロールする。見出しと左列・詳細の重なりは、予約した幅の左端に描く共通部品へ変更。新しい画面のadd_sizedはこの3か所だけで、すべて除去した。未使用のscreen::textと確認用の固定高さの計算も削除。

画面別スクリプトの3区画を1つにし、「その行を開く」で同じ番号の全体共通を選ぶ。移動は「相手を開く」とopen_actionを共用する。絞り込み無しではクリアを無効にし、追加窓の本文と無効理由はinput_add_promptで共用する。

追加試験: operation_screen_removal_table_fits_its_rows_and_only_scrolls_when_needed (編集共通と全画面、大小と高さ不足)、operation_screen_overlap_glyphs_start_at_the_detail_left_edge (描画した文字の行ごとの左端)、operation_screen_shared_script_link_preserves_number_and_clears_filters、operation_screen_clear_filters_disabled_state_keeps_its_position。利用者が直した既存試験は残す。画像場面は増やさない。コンパイル・試験・画像再生成は未実施。

## 検証の結果 (2026-12-26)

上の節の「未検証」「未実施」は書いた時点のもの。その後、関連の試験一式 (3,061 件) と操作カスタマイズの画像の試験 (139 件) を流した。3,060 件が成功し、残り 1 件 (`operation_screen_shared_script_link_preserves_number_and_clears_filters`) は試験が選択の見方を誤っていたため直し、新しい画面の試験を流し直して成功した。画像 46 枚は管理担当が見て、利用者が主な 8 枚を見た。実際の Windows の IME と操作感は未確認。
