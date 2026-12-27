# 第5段の修正と検証引き継ぎ

対象先頭: `f0b5fac26`。コンパイル・試験・製品起動・画像生成・独立再レビューは実施していない。`python scripts/check_ui_glyphs.py` は終了コード0（危険なUI記号なし）。Gitへの書き込み・他モデルへの依頼は行っていない。

## 設計の変更

A・B: `OperationEdit::Assignment`、`Drawn`、`OperationAssignmentEditor/Target/Tab`、候補対象のRegisteredを廃止。操作を選ぶ先は `Input` と選択画面の投影だけにした。編集共通には形を持つ。管理からの操作選択は通常候補を折り畳み外へ表示する。新しい描き取りは入力を選ぶだけで、候補を押すまで下書きへ書かない。未登録表示は選択中だけ。後続の同形行は移動・削除だけで、先頭に移すと通常候補から操作を選べる。

C: 候補の検索と分類は入力の選択先を変えない。Filtersの一括比較で終了する途中の所有者は、キー編集・取り込み・確認・描き取りだけになった。

D: 旧所有型と分岐、レコーダーの未使用action、描画経路の未使用capture引数、pagesの不要importを削除。残るキー編集の検査はkey_action()に移した。

## 指摘と試験

| 指摘 | 変更した場所 | 追加・更新した試験 |
| --- | --- | --- |
| P1-1 | edit.rs、model.rs、by_input.rs。登録行の添字を候補所有者にしない。後続重複行の選択を廃止 | stage5_shadowed_gesture_has_only_move_and_delete_until_it_is_first、stage5_edit_common_management_search_and_candidate_keep_the_same_shape |
| P2-1 | by_input.rs。管理から形＋画面を選び、通常候補を折り畳み外へ | stage5_management_selection_search_and_grouped_switch_use_only_the_selected_shape |
| P2-2 | by_input.rs、controls.rs。None行の描き直しを無効にし理由を表示。完了側でもNone行を更新しない | stage5_none_gesture_redraw_is_disabled_with_its_reason |
| P2-3 | controls.rs、by_input.rs、model.rs、mod.rs、candidates.rs。Drawnを廃止し通常入力を選ぶ。描いた形の候補・復帰・共通の案内へ | stage5_recording_selects_an_unregistered_input_and_leaving_discards_it、stage5_recording_search_and_candidate_register_only_on_the_ordinary_write_path、stage5_recording_reset_uses_the_drawn_shape_and_keeps_the_original_button、stage5_recording_an_existing_shape_selects_it_without_adding_a_duplicate、stage5_operation_recording_uses_the_normal_grouped_candidates |
| P2-4 | by_operation.rs、controls.rs、edit.rs。移動を決めたら元の欄の描画を終了し、新しい相手のキー所有者を閉じない | real_dialog_conflict_banner_filter_and_peer_navigation（実際に一覧へ絞り、移動先のkey_actionまで検査） |
| P2-5 | render_core.rs、overlay_draw.rs、gamepad_input.rs。型でnativeの通常ピッカーとジェスチャを区別。通常は16／32文字の発売済み表示 | native_favorite_name_and_path_keep_the_shipped_character_limits |
| P2-6 | tests.rs。空欄のまま候補を探さずF24を実入力。個別の場所名と詳細だけの語を実検索 | stage4_key_candidate_search_includes_the_individual_edit_mode_and_details |
| P2-7 | ring_shortcut.rs。現行共有読込直後に5・6・8動作と操作を検査。連続方向の圧縮を明記した期待値と設定全体を比較後、旧版整理を複製へ適用 | eight_motion_gestures_roundtrip_and_legacy_four_motion_cleanup_is_local |
| P3 行ID | cache.rs。件数一致で旧内容を位置へ上書きする経路を削除 | stage5_shape_reset_preserves_the_other_three_registration_ids（ほかの3方向のIDを照合）、stage4_identical_duplicate_removal_keeps_the_survivors_identity（既存） |
| P3 毎フレームの複製 | edit.rs、by_input.rs。Drawn判定とOperationEdit全体の複製を削除し、enum全体のCloneも外した | stage2_l_unchanged_actual_frames_rebuild_nothing（既存）、上記の描き取り遷移試験 |
| P3 図の検証順 | edit.rs。結合候補を検証してから欄へ反映。失敗時は入力・設定とも保持 | stage5_diagram_validation_preserves_the_buffer_before_rejecting_a_modified_hold_key、stage4_diagram_append_uses_the_buffer_and_preserves_invalid_text（既存） |
| P3 無効理由のホバー | candidates.rs。無効部品にon_disabled_hover_text | stage5_disabled_candidate_reason_appears_on_hover |
| P3 図の説明 | controls.rs。通常とキー置換編集中で手順を切り替える | stage4_actual_candidate_search_closes_key_buffer_without_writing（通常説明→実際の候補で編集開始→編集説明→検索で編集終了・設定不変） |

## 古い試験との対応

- `stage4_actual_registered_to_grouped_candidate_switch_clears_the_owner` → `stage5_management_selection_search_and_grouped_switch_use_only_the_selected_shape`。廃止した所有者の有無の代わりに、管理・検索・実候補による変更先と、まとめて設定の確認を調べる。
- `stage4_unassigned_recording_is_discarded_on_destination_change` → `stage5_recording_selects_an_unregistered_input_and_leaving_discards_it`。直接Drawnを調べる代わりに、実描画からの選択、左の未登録表示、別入力での消滅、設定不変を調べる。
- `stage1_actual_registered_gesture_candidates_do_not_use_grouped_permission` は同名を維持し、管理→選択→実検索に変更。無効候補と書込直前の拒否は残した。
- `behavior_and_edit_common_controls_remain_reachable_from_real_renderers` はNone行の描き直し無効を検査し、実操作の行を先頭へ戻してから、従来の描き直し・親停止・削除を検査する。
- `stage4_actual_recorder_blocks_parent_delete_and_keeps_duplicate_identity` は描き直し可能な実操作の行を用い、親停止と残存行IDの検査を残した。
- その他の旧assignment()検査は、削除した型の投影を経由せずkey_action()を同じ期待値と比較する。

設計書「単位 B 第5段」とui-parity.mdへ、状態を減らした理由、先頭行の扱い、表示の変更、試験の置換を記載した。未修正として残した指摘はない。確認の結果を意味するものではなく、試験の実行結果は依頼者の検証待ち。


## 第6段の訂正（先頭9bba167d6、検証待ち）

| 指摘 | 変更した場所 | 試験・確認 |
| --- | --- | --- |
| P1-1 | by_input.rsのキー編集呼出しと2要素タプル | 全変更ファイルの引数・タプル・match・借用を静的照合。コンパイル未実施 |
| P2-1 | mod.rs / controls.rs / by_operation.rs。Assignに操作と対象を保持し、形メニューと同じproposeへ送る | stage6_operation_recording_single_screen_confirms_cancels_and_keeps_other_screens / stage6_operation_recording_multiple_screens_keep_the_decided_action_and_targets |
| P2-2 | key_status.rs / by_operation.rs。open_peerによる移動結果で旧描画を終了 | stage2_j_screen_script_links_to_the_common_owner（検索・キー編集中・移動先key_actionを追加） |
| P2-3 | controls.rs。描き直しは重複先でも操作を保持して更新。隠れる警告を追加 | stage6_redraw_keeps_its_action_even_when_the_new_shape_is_shadowed |
| P3 行ID | model.rsの下書き書き込み境界でReplace/Remove、確認承認も同じ境界 | stage6_candidate_change_keeps_both_duplicate_registration_ids（通常・編集共通） |
| P3 パターン列挙 | by_input.rs。Arcを参照して列挙、未登録形の補完と判定は選択入力だけ | 既存の無変更フレーム再構築検査と未登録形の離脱試験を維持 |
| P3 なし | candidates.rs / model.rs。未登録形は無効と理由。継承ボタン・リングは維持 | stage6_unregistered_shape_disables_none_but_inherited_buttons_keep_it |
| P3 未適用文字 | tests.rs。実際の置換ボタンでF24を欄へ入れてから検索 | stage4_actual_candidate_search_closes_key_buffer_without_writing |
| P3 一覧選択 | tests.rs。Buttonの役割でポップアップ選択肢を特定しfilter_screenを検査 | real_dialog_conflict_banner_filter_and_peer_navigation |

第5段のstage5_operation_recording_uses_the_normal_grouped_candidatesは誤った対象拡張を固定していたため、上記の単一画面・複数画面の2試験に置換した。入力側からの新規描き取りと操作側の割り当て済み操作からの描き取りは、完了先を区別する。先頭のBOMは削除した。コンパイル・試験・実機・独立再レビューは未実施。


静的照合の範囲（第6段）: by_input.rsはcommand_editor_for_actionの5引数、(action, notices)の2要素、候補書込の3引数、Arcの所有と選択値の借用を照合。by_operation.rs / key_status.rsは移動のbool返値と各描画停止、Assignの操作・画面の組を照合。controls.rs / mod.rsはAssignの全生成・全match、既存行の更新先とキャッシュ更新時の借用を照合。candidates.rsは無効Responseの所有と入力への共有借用を照合。model.rsは候補対象3種・入力の各分岐、行ID特定後に参照を残さないこと、設定更新後にbindingを所有してキャッシュへ渡すこと、Proposalの部分moveと残存フィールドの借用を照合。tests.rsは各呼出し・tuple・enum構築、state()から取った参照の最後の使用と次の可変アクセス、実際のeguiのButton / CheckBox役割を照合した。これはコンパイル結果の代用ではない。

§1.1319 で旧い操作カスタマイズの場面を消した。ここに記した旧い場面・計測・試験名は当時の記録で、現在の検査の一覧ではない。
