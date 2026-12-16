# §1.1031 実装の引き継ぎ (2026-12-16)

正本は [設計 v11.1](numeric-edit-normalization-1031-plan.md)。以下は初回実装の引き継ぎ。設計担当から返された検証結果と、その後の修正は末尾に追記する。実装の独立レビューは未実施。
製品起動・コミット・`cargo fmt` 以外の Cargo は実行していない。
本体 workspace と `vendor/egui` で引数なしの `cargo fmt` が成功。`git diff --check` は成功、
`python scripts/check_ui_glyphs.py` は危険なグリフ 0 件。

## 変更したファイル

| ファイル | 変更 |
| --- | --- |
| `crates/local-adjust-core/src/lib.rs` | 円形マスク・集中線/フラッシュ・輝度の編集範囲と読取正規化を共有。計算側を接続、固定点・描画の回帰 |
| `src/ui_adjustment_panel.rs` | 円形/輝度の setter 制約、キャンバス・プレビューの共有関数化、実欄・実 App の回帰 |
| `src/local_adjust_effect_ui.rs` | 集中線/フラッシュの setter 制約、後補正を撤去 |
| `src/settings.rs` | 日付・サイズ・整数の編集範囲、日付評価の sanitized、範囲/評価回帰 |
| `src/ui_main.rs` | 日付/サイズ/長さ/ページ数の setter 制約、HSL の保持値を描く共通 helper、handler 回帰 |
| `src/ui_dialogs/subfolder_expansion.rs` | 日付行の共通化、日付/サイズの相手を渡し、後補正を撤去 |
| `src/color_search.rs` | HSL 値と生成元 RGB の保持、外からの RGB 変更で再生成 |
| `src/app/subfolder_expansion.rs` | 既存の走査評価経路で持込日付・サイズが正規化される回帰のみ |
| `crates/musicvideo-core/src/model.rs` | Hz/%/手動範囲の編集範囲、swap のみの読取正規化、グラデーションの隣接範囲、core 回帰 |
| `crates/musicvideo-core/src/lib.rs` | 上記 API の公開 |
| `crates/musicvideo-core/src/spectrum.rs` | 検証・解析・校正を共通の読取正規化へ接続、狭い/絶対範囲外/逆転の回帰 |
| `crates/musicvideo-ui/src/numeric_edit.rs` (新規) | DragValue/Slider の setter helper、入力・空範囲・Undo/redo 回帰 |
| `crates/musicvideo-ui/src/modulators.rs` | Hz/%/弱い側/強い側を helper に接続、後補正を撤去 |
| `crates/musicvideo-ui/src/lib.rs` | グラデーションの隣接制約、実 renderer の行順回帰 |
| `src/ui_helpers/panel_slider/tests.rs` | 既存の再現テストを、文字列保持・相手の位置で止まる期待へ書き換え |
| `vendor/egui/src/widgets/drag_value.rs` | D8 の focus 喪失後の再解析だけを deferred 限定に変更、テスト module 宣言 |
| `vendor/egui/src/widgets/drag_value_numeric_edit_tests.rs` (新規) | D8、IME と Enter/クリック、custom parser、deferred、数値 action、idle 回帰 |
| `vendor/egui/PATCHES.md` | D8 の局所差分とテストを記録 |
| `docs/coding-conventions.md` | setter 制約、Edits/no-existing-clamp、型側の共有関数の規約 |
| `docs/numeric-edit-normalization-1031-plan.md` | 絶対範囲のコード確認結果、f32 境界の判断を追記 |
| `htdocs/mimageviewer/manual/{grid,local-adjustment,music-video}.html` | 相手を動かさず止まる操作を記載 |
| `CHANGELOG.md` | 未公開の節に 1 行 |
| 本書 | ファイル・テスト名・実行口・未検証事項の一覧 |

## 設計との差・細部の判断

- 主要な設計の変更なし。間隔は円形マスク 0.0001、集中線/フラッシュ 0.001、MV Hz 0.01・% 0.1・手動 0.001 を確認。
- D1 の絶対範囲保持に従い、集中線/フラッシュの 0.98/0.02、MV % の 99/1、手動の 0.999/0.001 も範囲へ含める。Hz 下限の rail は 24000、旧 23999 は欄の後の補正だった。
- 補正の下側の範囲は、f32 減算の丸めで読取側の加算が相手を越える場合だけ 1 ULP 下げる。
- サブ展開の日付は既存の一覧用の行を再利用する (a11y 名の区切りの `/` は省く)。HSL は従来どおり整数で保持する。
- サイズの単位変更では止めない。読む側は既存の sanitized。日付は matches_mtime で共通化し、走査は既存呼出しを利用する。

## 追加・更新したテスト (いずれも未実行)

以下は module 名と関数名。filter は module 名でも選べる。

`crates/local-adjust-core/src/lib.rs` / `numeric_pair_1031_tests`:

- `numeric_pair_1031_ranges_are_reader_fixed_points`
- `numeric_pair_1031_imported_values_preserve_rendering`

`src/ui_adjustment_panel.rs` / `numeric_pair_1031_tests`:

- `numeric_pair_1031_actual_editors_preserve_text_and_stop_at_sibling`
- `numeric_pair_1031_actual_editors_leave_imported_pairs_unchanged_when_idle`
- `numeric_pair_1031_canvas_handles_stop_at_sibling`
- `numeric_pair_1031_actual_editor_actions_and_rails_stop_at_sibling`
- `numeric_pair_1031_adjustment_undo_then_blur_preserves_redo`

`src/ui_main.rs` / `numeric_1031_filter_tests`:

- `integer_rows_keep_each_typed_prefix_and_stop_at_sibling`
- `integer_row_accesskit_and_arrow_inputs_stop_at_sibling`
- `date_components_keep_prefix_and_clamp_whole_date_in_setter`
- `size_row_converts_sibling_bytes_without_replacing_text`
- `imported_filter_values_are_not_normalized_by_drawing`
- `hsl_rows_preserve_hue_and_saturation_when_rgb_rounds_to_black`

`src/settings.rs` / `numeric_1031_filter_range_tests`:

- `size_edit_range_rounds_each_endpoint_in_its_own_unit`
- `bounded_filter_edits_are_unchanged_by_read_normalization`
- `date_evaluation_sanitizes_imported_reversed_dates`

`src/app/subfolder_expansion.rs` / `numeric_1031_scan_tests`:

- `scan_filter_uses_normalized_imported_date_and_size_ranges`

`crates/musicvideo-core/src/model.rs` / `numeric_pair_tests`:

- `modulator_edit_bounds_preserve_sibling_and_read_normalization`
- `modulator_read_normalization_only_swaps`
- `gradient_edit_bounds_include_equal_neighbors`

`crates/musicvideo-core/src/spectrum.rs` / `tests`:

- `saved_narrow_and_outside_ui_numeric_pairs_stay_valid_and_unchanged`
- `reversed_numeric_pairs_match_ordered_preview_and_calibration`
- 既存 `invalid_or_duplicate_modulators_are_rejected` は、逆転を許す仕様に合わせ、拒否例を同じ値の組へ更新。

`crates/musicvideo-ui/src/numeric_edit.rs` / `numeric_edit::tests`:

- `modulator_numeric_pair_handlers_keep_partial_text_and_stop_at_sibling`
- `pair_handlers_do_not_write_on_display_or_empty_bounds`
- `gradient_position_handler_keeps_row_identity_at_neighbor`
- `modulator_pair_arrows_accessibility_and_drags_stop_at_sibling`
- `mv_undo_restores_sibling_without_replaying_old_numeric_text_or_losing_redo`

`crates/musicvideo-ui/src/lib.rs` / `gradient_numeric_handler_tests`:

- `gradient_editor_typing_stops_at_neighbor_without_reordering_rows`

`vendor/egui/src/widgets/drag_value_numeric_edit_tests.rs` / `widgets::drag_value::numeric_edit_tests`:

- `section1031_live_blur_does_not_replay_text_after_bounds_restore`
- `section1031_deferred_blur_still_applies_text`
- `section1031_ime_commit_and_enter_still_apply_live_text`
- `section1031_ime_commit_and_click_still_apply_live_text`
- `section1031_drag_value_numeric_actions_stop_at_sibling`
- `section1031_drag_value_drawing_external_value_never_writes`

更新: `src/ui_helpers/panel_slider/tests.rs` の `panel_slider_numeric_sample_avoids_released_cross_field_normalization`。

## 設計担当が共有 runner で流すコマンド

既存の DLL/PATH/出力先の設定を使うこと。以下は実行していない。

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(numeric_pair_1031) | test(numeric_1031) | test(panel_slider_numeric_sample_avoids_released_cross_field_normalization)'
cargo test -p local-adjust-core --lib numeric_pair_1031
cargo nextest run -p musicvideo-core --lib -E 'test(numeric_pair_tests) | test(saved_narrow_and_outside_ui_numeric_pairs) | test(reversed_numeric_pairs) | test(invalid_or_duplicate_modulators)'
cargo nextest run -p musicvideo-ui --lib -E 'test(numeric_edit::tests) | test(gradient_numeric_handler_tests)'
cargo nextest run --manifest-path vendor/egui/Cargo.toml --lib -E 'test(section1031) | test(slider_tests)'
cargo test -p mimageviewer --test integration local_adjust_core_parity::
.\scripts\test-lib-full.ps1
.\scripts\test-full.ps1
```

新規の integration ファイルはない。既存 `tests/local_adjust_core_parity.rs` は `tests/integration.rs` から登録される。
D8 はアプリ全体へ効くので、本体 lib 全件と vendor の全件を含む最終 gate が必要。
Esc・閉じる・既存の履歴・§1.445 の丸めの回帰は、追加回帰と既存 suite の両方を流す。

## 同型候補と未確認

新たな候補は見つからなかった。報告済みのクロップ X/Y/W/H、MV キーフレーム時刻は未変更。
型・可視性・呼び出しはソースと rg で照合したが、Rust のコンパイル成功・テスト成功・実機挙動は未確認。
MV の入力テストは製品と同じ共通 widget と EditorState を使用し、inspector 全体への入力ではない。
グラデーションは実 renderer、補正は実欄と App の canvas/履歴を通す。
画像スナップショットの再生成・比較も共有 runner 側で未実施。

## 共有 runner の失敗 11 件への修正 (2026-12-16)

開始 HEAD は `d941cf627`、ツリー clean。設計担当から、コンパイル成功と
local-adjust-core 277 / musicvideo-core 170 / vendor egui 288 / local_adjust_core_parity 17 の成功が報告された。
これらは設計担当の実行結果であり、今回こちらでは再実行していない。

製品コードの変更はない。以下はすべてテストの前提・操作・期待の修正。

- `src/ui_adjustment_panel.rs` / `src/ui_main.rs`: §1.1031 の全日本語 UI harness に既存の `ui_fonts::configure_fonts` を設定。フォント不足 8 件を修正。併せて日付の成分ごとの setter、整数の上下限、補正の範囲・空範囲・Undo 境界の期待をソースで再照合した。
- `src/settings.rs`: ページ数 0 は既存の未指定表現なので、`Some(0)` の構造的な保持を要求していたテストを修正。正規化後の表現を厳密に比較し、実効範囲と 0/1/29/30/31/u32::MAX の評価結果も検査する。長さの `Some(0)` 保持の期待は変更しない。
- `src/ui_adjustment_panel.rs`: キャンバスへの入力は絶対の正規化位置で、半径は中心との差の絶対値だった。外側への旧 `[0,0]` は中心 `[0.5,0.5]` から距離 0.5 となり、境界へ縮める操作ではない。外側は実際の中心へ、内側は相手を越える距離 0.5 へ送る。範囲端との厳密一致に加え、中心と他軸も不変と検査する。
- `crates/musicvideo-ui/src/numeric_edit.rs`: `0.299_f32 + 0.001_f32` の境界は `0x3e999999`、十進定数 `0.3_f32` は `0x3e99999a`。許容幅を加えず、製品の範囲端との完全一致、changed、読取正規化の固定点を検査する。
- 正本へページ数の既存 0 表現と、実効値としての不変条件の補足を 1 行追記した。

再実行する filter (共有 runner の既存設定で実行):

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(ui_adjustment_panel::numeric_pair_1031_tests) | test(ui_main::numeric_1031_filter_tests) | test(settings::numeric_1031_filter_range_tests::bounded_filter_edits_are_unchanged_by_read_normalization)'
cargo nextest run -p musicvideo-ui --lib -E 'test(numeric_edit::tests::modulator_pair_arrows_accessibility_and_drags_stop_at_sibling)'
```

修正後のコンパイル・テストの再実行は設計担当へ引き継ぐ。製品起動・コミットはしない。
