# §1.1319 段 1 の作業記録 (2026-12-26)

正本は [redesign-1319.md](redesign-1319.md)。段2以降は実装していない。関連テスト 3,020 件と画像の比較 93 件は成功 (2026-12-26)。変異試験・実装レビュー・実機は、この記録の時点では未実施。

## 保存境界の入口

| 入口 | 境界への経路・今回の扱い |
| --- | --- |
| 起動時の設定読み込み | `Settings::load` → `Settings::sanitize` → `RingShortcutSettings::sanitize_with_screens` |
| 旧JSONの取り込み・DBへの変換 | `migrate_from_settings_json` → `apply_load_time_migrations` → 同じ境界。実際の変換の試験を追加 |
| 全設定のバックアップ・復元 | 保存されたDBを保ち、復元後の `Settings::load` で同じ境界。実際の復元と読み込みの試験を追加 |
| バックアップから操作設定だけを取り出す | `load_operation_customize_in_dir` は読み込み境界を通っていなかったため、同じ `sanitize` を追加 |
| 操作設定の取り込み前バックアップ | 既存の `to_json` で保存し、共有ファイルの `parse_json` で同じ境界。生のバックアップは書き換えない |
| `.mivkeys.json` | `parse_json_with_screens` → 同じ境界。重複と既知の「なし」の破棄は置き換え件数に含めない。検証で「なし」になった行は通知の比較だけ位置を保ち、後ろの行まで置き換えに数えない |
| AI連携 | `prepare_edits_with_screens` の検証で同じ境界。重複は「同じ形が 2 回あります」で断る。基本3画面・編集共通の「なし」は行なしとして受け、前後の表示・readbackも行なし |
| 画面の保存 | 既存の `apply_operation_customize_bundle_with_screens` → 同じ境界。描いてOKを押す試験と、1形だけ変更して保存する試験を追加 |
| 既定値・戻す操作 | 既定の形と初期値は境界の不変条件を満たす。プロフィール復帰はその既定値を使い、画面の保存で同じ境界を通る。旧い画面の書き込みは変更しない |
| 環境設定の可搬取り込み | `settings_transfer` は `ring_shortcuts` を対象にしていないため、この割り当ての入口にはならない |

## 新しく利用できる関数

| 関数 | 役割 |
| --- | --- |
| `RingShortcutSettings::retain_first_gesture_rows` | 保存先ごとに有効な形を正規化し、保存順の先頭だけを残す。既存の無効形の検証は後段へ残す |
| `RingShortcutSettings::remove_empty_gesture_rows` | 基本3画面・編集共通だけから「なし」の行を除く。境界では操作検証後に呼ぶ |
| `compare_mouse_gesture_patterns` | 動作数、上・下・左・右の固定の表示順を比較する |
| `change::Input::kind` | 入力の種類を既存の割り当て受付へ渡す |
| `change::saved_value` | 保存先ごとの未設定・なし・操作を読む |
| `change::saved_values_equal` | 保存値を比べ、同じ保存先の古い別名は既存のcanonicalと同じ扱いにする |
| `change::inherited` | 独自値を除いた写しをresolveし、引き継ぎ元の結果を得る |
| `change::calculate` | 指定・なし・引き継ぎ・まとめて・描き直し・削除・全画面の既定復帰を写しへ計算し、保存先の差と引き継いだ画面の差を型で返す |
| `change::gesture_patterns` | 全保存先と既定値の形の和を固定順で返す |
| `change::key_addition` | 既存の解析・競合判定で、外せる正確な相手と外せない理由を計算する |
| `change::add_key` | キー追加と任意の相手からの解除を、全部成功する写しとして返す |
| `change::remove_key` | キーの×・外すを同じ書き込み検証で計算する |

新しい計算は `change.rs` に分けた。保存値の読取りを表示の働く操作と混ぜない。失敗時は元の設定を変更しない。旧い画面からはまだ呼ばず、段4で外す予定のモジュール単位のdead_code許可だけを付けた。保存スキーマ・resolve・assigned_route・配送は変更していない。

## 追加した試験

### `src/ring_shortcut/redesign_1319_tests.rs`

- `redesign_1319_released_first_match_order_and_no_action_survive_every_screen`
- `redesign_1319_added_destinations_keep_first_none_and_independent_owners`
- `redesign_1319_missing_right_drag_materializes_legacy_fallback_without_changing_runtime_modes`
- `redesign_1319_display_order_is_count_then_up_down_left_right`
- `redesign_1319_settings_migration_and_db_read_keep_released_first_match`
- `redesign_1319_default_and_reset_profiles_are_already_boundary_fixed_points`
- `redesign_1319_legacy_json_import_migrates_before_writing_its_database`

### `src/ui_dialogs/preferences/operation_customize/change/tests.rs`

- `redesign_1319_change_table_covers_every_destination_input_and_inheritance`
- `redesign_1319_saved_identity_distinguishes_inheritance_but_preserves_old_aliases`
- `redesign_1319_gesture_redraw_delete_and_occupied_none_are_atomic_and_ordered`
- `redesign_1319_group_changes_report_inherited_effects_and_leave_other_inputs_untouched`
- `redesign_1319_left_patterns_union_defaults_and_all_saved_destinations_in_fixed_order`
- `redesign_1319_key_add_remove_and_peer_removal_are_atomic_and_use_exact_owners`
- `redesign_1319_key_duplicate_peer_removal_preserves_other_keys`（仕上げで、重複を読み飛ばし残りを保つ検査へ変更）
- `redesign_1319_key_policies_invalid_saved_text_and_modifier_cross_use_the_existing_writer`
- `redesign_1319_reserved_keys_are_warnings_and_partial_owners_are_not_removed`

### `src/operation_customize_share.rs`

- `redesign_1319_shared_file_discards_shadowed_and_empty_rows_without_replacement_warnings`

### `src/operation_customize_agent/tests.rs`

- `redesign_1319_agent_rejects_duplicate_shapes_and_accepts_base_none_as_absence`

### `src/settings_restore.rs`

- `redesign_1319_backup_extraction_and_import_backup_use_the_same_boundary`
- `redesign_1319_full_restore_is_normalized_on_the_real_settings_load`

### `src/ui_dialogs/preferences/operation_customize/tests.rs`

- `redesign_1319_real_dialog_save_and_one_other_shape_preserve_released_first_matches`

### `src/app/gamepad_input/overview_viewer_chrome_tests/assigned_c1.rs`

- `redesign_1319_runtime_gesture_matching_keeps_the_released_action_on_all_screens`
- `redesign_1319_sorted_drag_guide_retains_origins_and_finds_selection_after_sorting`

## 既存試験の変更理由

| 試験 | 理由 |
| --- | --- |
| `right_drag_modes_inherit_legacy_toggle_until_configured` | 新しいDefaultは明示的な未使用なので、古いフラグの試験は欄が無いJSONから作る |
| `clean_install_defaults_acknowledge_mouse_navigation_without_changing_legacy_serde` | 読んだ直後のNoneは残ることを検査し、境界を通した後の既定値との一致を見る |
| `sanitize_clears_unknown_and_wrong_context_actions` | 使えない形の「なし」行は消えるため、行の不在と働く操作がなしであることを見る |
| `next_input_candidates_and_saved_assignments_keep_context_and_defaults` | 既定の↑と重なる準備をやめ、別の形へ操作を保存して全部が残る意図を保つ |
| `input_assignment_1212_screen_gesture_unknown_direction_does_not_shadow` | 基本プロフィールの先頭の「なし」が後続を抑えた後、境界で両方が消えることへ変更。追加画面の無効行を捨てる検査は保つ |
| `input_assignment_1212_screen_gesture_array_row_does_not_shadow` | 基本プロフィールの「なし」は境界で消える。追加画面の有効な行が残る検査は保つ |
| `unedited_ok_keeps_saved_operation_values_with_closed_and_released_screens` | 実際の開く前と同じ読み込み境界を通した設定で、変更なし保存を比べる |
| `operations_all_slot_kinds_and_duplicate_gestures_round_trip_public_values` → `operations_all_slot_kinds_round_trip_after_the_load_boundary` | 重複を持つ生の設定は先に読み込み境界を通す。各種類の変更とundoの一致、先頭のなしが後続を動かさない検査は保つ |
| `operations_every_slot_restores_public_values_and_null_resets_to_its_default` | AIは重複を断るので、変更用の値を1行の有効な操作にする。全スロットの復元とnullによる既定復帰は保つ |
| `assigned_c1_gesture_none_match_shadows_only_that_pattern` / `assigned_c1_duplicate_rows_keep_their_ids_and_legacy_key_is_not_none` | 案内用の行が所有元との組になったため、組から操作を読む。実行の先頭優先を調べる生の重複は残す |

試験の削除はない。旧い画面の重複表示・重複を扱う処理・直接下書きを作る試験は段4まで残す。未知の右ドラッグ値だけを直していた内部関数は、4値を取得関数の答えで確定する処理にまとめた。

## 前提との違い・保留

- 編集画面のRingShortcutは、現在もsanitizeでDisabledになる。読み込み前の取得関数の答えそのものとは一致しない既存の例外で、編集画面にリングが無いという実行上の意味は変えない。取得関数や配送は変更していない。
- バックアップから操作設定だけを取り出す入口は、従来Settings::loadを通らず、生のDBを読んでいた。
- コンパイル、試験、指定された5種類の変異、実機での保存前後の操作は未実施。段2以降と実装レビューは実施していない。

## 変更ファイル

- `docs/input-assignment-1212/redesign-1319-stage1.md`
- `docs/input-assignment-1212/ui-parity.md`
- `src/app/agent_operations_tests.rs`
- `src/app/gamepad_input.rs`
- `src/app/gamepad_input/overview_viewer_chrome_tests/assigned_c1.rs`
- `src/assigned_route/input_assignment_1212.rs`
- `src/operation_customize_agent.rs`
- `src/operation_customize_agent/tests.rs`
- `src/operation_customize_share.rs`
- `src/ring_shortcut.rs`
- `src/ring_shortcut/redesign_1319_tests.rs`
- `src/settings_restore.rs`
- `src/ui_dialogs/preferences/operation_customize/change.rs`
- `src/ui_dialogs/preferences/operation_customize/change/tests.rs`
- `src/ui_dialogs/preferences/operation_customize/mod.rs`
- `src/ui_dialogs/preferences/operation_customize/tests.rs`

## 関連試験15件の修正 (設計・検収担当の 1 回目の試験)

設計・検収担当が流した関連3,020件で15件が失敗。ビルドは通過し、警告の増加はなかった。直した後は3,020件すべて成功。ログの各panicと、製品のsanitize・受付・予算の検査・実際のOKボタンを読んで分類した。今回の変更は試験の材料・手順・期待だけで、製品の受付や保存境界は変更していない。画像の既存変更は触らない。

| 失敗した試験 | 判定と変更理由 |
| --- | --- |
| `agent_operations_oversized_before_after_and_conflicts_refuse_before_commit` | 試験。異なる有効512行で大きすぎる前後の値を作る。4MiBの公開フレーム上限内で、実際の変更行が12,000文字を超えることと、大きすぎるという拒否理由を検査。保存・公開なしと競合によるページ超過の検査も維持。 |
| `input_assignment_1212_v650_fixtures_and_old_reader` | 試験。保存順up/down/upの先頭upと間のdownだけが残ることへ変更。他の保存値・順を全比較し、凍結した旧読み手の検査は維持。 |
| `operations_every_slot_restores_public_values_and_null_resets_to_its_default` | 試験。固定のCopyFilesをやめ、各スロットのchoicesから有効な操作を選んでassignでassert。全スロットのundoとnull復帰は維持。 |
| `operations_single_oversized_gesture_becomes_too_long_without_losing_other_slots` | 試験。なしの同形行でなく、正規化済みで異なる8動作512行を使用。値だけで12,000文字を超えることを先に検査し、TooLong・他スロット・ページ予算の検査は維持。 |
| `redesign_1319_shared_file_discards_shadowed_and_empty_rows_without_replacement_warnings` | 試験。共通材料のCopyFilesは動画で使えず、製品がなしへ整理するのが正しい。動画はVideoLoop/VideoMute、他の保存先はCopyFiles/MinimizeWindowとし、保存先ごとの受付をassert。4保存先すべての残る行・順・先頭なし/未知/使用不可・3行・同一操作重複の検査を保つ。 |
| `redesign_1319_legacy_json_import_migrates_before_writing_its_database` | 試験。共通材料のCopyFilesは動画で使えず、製品がなしへ整理するのが正しい。動画はVideoLoop/VideoMute、他の保存先はCopyFiles/MinimizeWindowとし、保存先ごとの受付をassert。4保存先すべての残る行・順・先頭なし/未知/使用不可・3行・同一操作重複の検査を保つ。 |
| `redesign_1319_released_first_match_order_and_no_action_survive_every_screen` | 試験。共通材料のCopyFilesは動画で使えず、製品がなしへ整理するのが正しい。動画はVideoLoop/VideoMute、他の保存先はCopyFiles/MinimizeWindowとし、保存先ごとの受付をassert。4保存先すべての残る行・順・先頭なし/未知/使用不可・3行・同一操作重複の検査を保つ。 |
| `redesign_1319_settings_migration_and_db_read_keep_released_first_match` | 試験。共通材料のCopyFilesは動画で使えず、製品がなしへ整理するのが正しい。動画はVideoLoop/VideoMute、他の保存先はCopyFiles/MinimizeWindowとし、保存先ごとの受付をassert。4保存先すべての残る行・順・先頭なし/未知/使用不可・3行・同一操作重複の検査を保つ。 |
| `eight_motion_gestures_roundtrip_and_legacy_four_motion_cleanup_is_local` | 試験。正規化で同形になる後続URDLは消える。先頭と5〜8動作の他の行を順も含め全比較。旧読み手が重複2行を保つ検査は残す。 |
| `redesign_1319_backup_extraction_and_import_backup_use_the_same_boundary` | 試験。共通材料のCopyFilesは動画で使えず、製品がなしへ整理するのが正しい。動画はVideoLoop/VideoMute、他の保存先はCopyFiles/MinimizeWindowとし、保存先ごとの受付をassert。4保存先すべての残る行・順・先頭なし/未知/使用不可・3行・同一操作重複の検査を保つ。 |
| `redesign_1319_full_restore_is_normalized_on_the_real_settings_load` | 試験。共通材料のCopyFilesは動画で使えず、製品がなしへ整理するのが正しい。動画はVideoLoop/VideoMute、他の保存先はCopyFiles/MinimizeWindowとし、保存先ごとの受付をassert。4保存先すべての残る行・順・先頭なし/未知/使用不可・3行・同一操作重複の検査を保つ。 |
| `redesign_1319_change_table_covers_every_destination_input_and_inheritance` | 試験。全画面・入力の組を減らさず、受付表で使える操作2つを選び材料の所でassert。保存先以外の不変・なしで引き継ぎが復活しない検査を維持。 |
| `redesign_1319_group_changes_report_inherited_effects_and_leave_other_inputs_untouched` | 試験。動画ではCopyFilesを受け付けないため、3画面で使えるMinimizeWindowに変更。3保存先とページ一覧の引き継ぎの差を引き続き検査。 |
| `redesign_1319_saved_identity_distinguishes_inheritance_but_preserves_old_aliases` | 試験。画像とページ一覧で本当に選べる操作を受付表から選ぶ。旧別名の保持と、同じ実行結果でも独自保存値は別という検査を維持。 |
| `redesign_1319_real_dialog_save_and_one_other_shape_preserve_released_first_matches` | 試験。確認窓・幅の問題ではなく、実際のボタン名は前後に空白のある `  OK  `。本物の保存経路と保存前後の不変検査はそのまま。 |

大きさの材料は4×3^7 = 8,748通りの正規化済み8動作から512形を使う。試験補助で形の一意性とsanitize後の全行一致をassertする。公開のフレーム上限4MiBの内側で、大きすぎる応答を引き続き作れる。試験の削除・改名はない。

## 実装レビュー指摘 0 の修正 (未検証)

段2のファイルは追加していない。今回の段1修正の対象は次の7ファイルで、別コミット用のまとまりとする。

- `src/operation_customize_share.rs`: ジェスチャの置換は保存先と正規化した形で数える。無効な形1行は1件、操作の置換・使用不可で消える行も1件。重複・既知の基本プロフィールのなしは0件。他の設定は従来の構造比較を使い、なしの仮置きは廃止。
- `src/settings_restore.rs`: バックアップ抽出時の先行sanitizeを外す。共有ファイルとバックアップが同件数になる試験を追加。
- `src/ui_dialogs/settings_restore.rs`: 通常の取り込みと比較用の前世代の両方がnormalize_operation_bundleを通る。試験の共用のため関数をcrate内へ公開。
- `src/ring_shortcut/redesign_1319_tests.rs`: v6.6.0の実装を参照し、独立した判定は4動作・この材料の公開済み操作だけとする。公開版で保存できる行の試験と、開発版の5〜8動作・key:保持の試験を分離。
- `src/ui_dialogs/preferences/operation_customize/tests.rs`: 生の重複・基本画面のなしを持つ下書きを実際にOKで保存する検査を既存試験へ追加。
- `src/ui_dialogs/preferences/operation_customize/change/tests.rs`: ページ一覧と消しゴムの元の形がなしでも描き直し先へ移り、順と操作が残る検査を既存試験へ追加。
- この作業記録。

追加試験: `gesture_warning_counts_follow_destination_and_shape_in_files_and_backups`、`redesign_1319_publicly_savable_four_stroke_rows_keep_the_released_first_match`、`redesign_1319_development_eight_strokes_and_key_ids_survive_independently_of_released_oracle`。前者は基本画面と追加画面で、無効形・未知操作・使えない操作の直後の正常行を数えないことと、バックアップの警告の一致を調べる。

ビルド・試験・変異試験は未実施。段2の参考画像8枚は読み取れた。段2の実装・試験・画像場面は未追加。

§1.1319 で旧い画面の場面を消した。この文書中の旧い画面・試験の名前は当時の記録で、現在の実行の一覧ではない。
