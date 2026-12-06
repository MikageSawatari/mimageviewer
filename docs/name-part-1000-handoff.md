# §1.1000 実装引き継ぎ (2026-12-07)

対象: `G:\home\mimageviewer-ui5150`、`ui-requests-5150`。正本は [設計 r2](name-part-1000-plan.md)。
実装差分・テスト定義・文書更新を作成済み。Rust のコンパイル・自動テストと実機の検収は未完了。
利用者指示に従い cargo の build / test / check / clippy、製品 exe 起動、commit・ブランチ操作は行っていない。

以下は初回実装の記録。commit `24c127034` 後の修正と runner 用 filter は末尾の「追補」を参照。

## 変更ファイルと要点

| ファイル | 要点 |
| --- | --- |
| `src/ui_dialogs/name_part.rs` (新規) | 名前・語・操作可否の snapshot、char 範囲の選択正本、読み取り専用 TextEdit、filtered focus、語だけの縦スクロール、検索3種／コピー／タグへの受け渡し、純描画 snapshot fixture |
| `src/ui_dialogs/name_part/tests.rs` (新規) | headless App の実キー・クリック・ドラッグ・AccessKit Focus による17件 |
| `src/ui_dialogs/name_part/layout_tests.rs` (新規) | 語の区切り／UTF-8範囲／語行の条件の3件、1093×614・100%/200%配置と実クリック／語の末尾到達の2件 |
| `src/app.rs` | `Option<NamePartDialog>` の追加・初期化、`"name_part"` のモーダル登録 |
| `src/app/search_request.rs` | 共通入口判定後のキー helper 呼出し、テスト用の実 keyboard dispatcher facade |
| `src/app/update_phases.rs` | ダイアログ描画の接続 |
| `src/app/search_nav_entry_inventory_tests.rs` | 新キーの網羅的意味分類 |
| `src/ui_dialogs/mod.rs` | モジュール・型と snapshot fixture の公開 |
| `src/lib.rs` | integration snapshot 用の純描画 fixture を公開 |
| `src/ime_focus.rs` | raw TextEdit の理由付き allowlist（「読み取り専用・文字入力なし」） |
| `src/keymap.rs`、`docs/keymap.ini.default` | `GridUseNamePart` の全要素・Grid/Press・既定未割当・INI roundtrip |
| `src/context_menu_model.rs`、`src/ui_dialogs/context_menu.rs` | 「名前で検索」の直後の入口・stable ID・ALL末尾・Root・編集/preview/native/egui網羅、menu owner を閉じた後の共通入口 |
| `tests/ui_snapshot.rs` | `name_part_dialog_small_screen` の1枚を定義（PNG未生成） |
| `htdocs/mimageviewer/manual/grid.html`、`search.html`、`tags.html`、`shortcuts.html` | 一覧の右クリック・部分選択・検索は入力だけ・コピー・タグの本人確定・既定未割当・対象制限 |
| `htdocs/mimageviewer/index.html` | 検索紹介から説明へのリンク、カード本文を短く置換 |
| `docs/spec.md`、`docs/keymap-spec.md`、`docs/key-customization-impl-plan.md` | 仕様と固定の局所入力（Esc/Enter/文字選択） |
| `docs/search-architecture.md`、`docs/search-from-item-plan.md`、`docs/item-kind-capability-matrix.md`、`docs/README.md` | 所有・既存入口への受け渡し・対象種別・設計索引 |
| `docs/name-part-1000-plan.md`、`docs/next-release-backlog.md` | 実装状況とフォーカス適用時点の補足。設計時のレビュー・調査記録は保持 |
| `docs/ui-snapshot-policy.md` | 新しい1枚と小画面回帰、PNGの共有runner引き継ぎ |
| `docs/name-part-1000-handoff.md` (本書、新規) | 同じ完了内容・完全なテスト名・filter・未確認範囲 |

検索は `open_search_with_text` で既存欄の下書きに入れるだけ。コピーは `ctx.copy_text` と通知。
タグは owner の世代・context・選択・チェック無しを確認して既存ダイアログを開いた後、入力欄へ入れる。
タグの作成・付与を自動確定しない。新しい永続データ・設定・DBは追加していない。

## 追加・変更したテストの完全名

追加は lib 28件、integration 1件。既存2件を拡張。

```text
ui_dialogs::name_part::tests::name_part_helper_snapshots_name_parts_availability_and_selects_all_on_first_draw
ui_dialogs::name_part::tests::name_part_rebound_grid_key_opens_the_same_captured_dialog
ui_dialogs::name_part::tests::name_part_rebound_key_respects_text_ime_modal_pane_and_grid_entry_ownership
ui_dialogs::name_part::tests::name_part_helper_rejects_ineligible_views_items_and_nonroot_viewport
ui_dialogs::name_part::tests::name_part_actual_word_click_survives_frames_and_hands_each_search_a_draft_only
ui_dialogs::name_part::tests::name_part_actual_word_click_survives_frames_and_copies_only_the_word
ui_dialogs::name_part::tests::name_part_actual_word_click_prefills_existing_tag_dialog_for_captured_item_only
ui_dialogs::name_part::tests::name_part_tag_click_rejects_each_stale_owner_boundary
ui_dialogs::name_part::tests::name_part_virtual_image_disables_tag_but_still_allows_copy
ui_dialogs::name_part::tests::name_part_actual_field_click_collapses_selection_and_disables_all_five_actions
ui_dialogs::name_part::tests::name_part_modal_blocks_grid_keys_enter_and_escape_without_underlying_action
ui_dialogs::name_part::tests::name_part_close_button_discards_selection_without_any_handoff
ui_dialogs::name_part::tests::name_part_unavailable_search_targets_are_snapshotted_and_disabled
ui_dialogs::name_part::tests::name_part_immediate_arrows_after_open_and_word_click_keep_field_focus_and_apply
ui_dialogs::name_part::tests::name_part_actual_drag_then_immediate_copy_uses_post_pointer_selection
ui_dialogs::name_part::tests::name_part_enter_on_a_focused_action_does_not_activate_it
ui_dialogs::name_part::tests::name_part_plain_arrows_immediately_after_open_word_click_field_click_and_drag_stay_in_field
ui_dialogs::name_part::layout_tests::name_part_tokenizer_covers_delimiters_duplicates_numbers_and_middle_dot
ui_dialogs::name_part::layout_tests::name_part_unicode_ranges_are_char_based_and_preserve_first_occurrence
ui_dialogs::name_part::layout_tests::name_part_word_row_is_hidden_only_for_one_whole_name_word
ui_dialogs::name_part::layout_tests::name_part_small_screen_long_names_keep_every_control_visible_and_clickable
ui_dialogs::name_part::layout_tests::name_part_many_words_scroll_to_last_word_without_moving_fixed_controls
context_menu_model::tests::use_name_part_preserves_admission_and_empty_name_reason
context_menu_model::tests::use_name_part_has_stable_root_id_and_independent_layout
context_menu_model::tests::use_name_part_preview_offers_only_supported_single_grid_items
ui_dialogs::context_menu::search_by_name_menu_tests::use_name_part_native_menu_retires_owner_before_opening_the_dialog
ui_dialogs::context_menu::search_by_name_menu_tests::use_name_part_egui_menu_click_retires_owner_and_opens_the_dialog
ui_dialogs::context_menu::search_by_name_menu_tests::use_name_part_empty_name_is_disabled_and_does_not_open_a_dialog
ui_snapshot::name_part_dialog_small_screen
```

既存テストの拡張:

```text
keymap::tests::unassigned_grid_actions_roundtrip_ini_and_settings
ui_dialogs::context_menu::search_by_name_menu_tests::search_name_app_menu_filters_item_kinds_and_rejects_excluded_entry_contexts
```

新キーに伴い、既存の `app::search_nav_entry_inventory_tests::` の網羅的分類にも追加。
既存の keymap inventory・既定INI一致・menu preview全項目網羅・IME raw allowlist は以下のfilterに含める。

関連する既存の検査の完全名:

```text
keymap::tests::all_actions_inventory_matches_key_action_enum
keymap::tests::bundled_keymap_default_matches_generated_reference
context_menu_model::tests::preview_scenarios_cover_every_configurable_item_through_the_production_builder
ime_focus::tests::raw_text_edits_are_ime_aware_or_explicitly_exempt
app::search_nav_entry_inventory_tests::search_nav_inventory_key_and_menu_registries_have_explicit_policies
app::search_nav_entry_inventory_tests::search_nav_inventory_key_input_partitions_cover_all_independent_actions_once
```

## 共有 runner へ渡す nextest filter

本セッションでは実行していない。まず lib の新規・変更と関連回帰:

```powershell
cargo nextest run -p mimageviewer --lib --no-fail-fast --no-tests fail -E 'test(name_part) | test(use_name_part) | test(search_name_) | test(search_by_name_) | test(keymap::tests::unassigned_grid_actions_roundtrip_ini_and_settings) | test(keymap::tests::all_actions_inventory_matches_key_action_enum) | test(keymap::tests::bundled_keymap_default_matches_generated_reference) | test(context_menu_model::tests::preview_scenarios_cover_every_configurable_item_through_the_production_builder) | test(ime_focus::tests::raw_text_edits_are_ime_aware_or_explicitly_exempt) | test(app::search_nav_entry_inventory_tests::)'
```

integration は次の1件。既存 nextest の `ui_snapshot::` 規則で GPU group の対象になる。

```powershell
cargo nextest run -p mimageviewer --test integration --no-fail-fast --no-tests fail -E 'test(=ui_snapshot::name_part_dialog_small_screen)'
```

PNGは定義だけで、`tests/snapshots/name_part_dialog_small_screen.png` は未作成。
共有 runner で対象1件に `UPDATE_SNAPSHOTS=1` を設定して生成し、文字の欠け・語・選択表示・全操作・×を目視後、
同変数を外した通常比較を行う。lib全件／full gateが必要な場合は既存の台帳再利用と
`scripts/test-lib-full.ps1`／`scripts/test-full.ps1` の規則に従う。

## 設計との差と判断

- 操作・対象・区切り文字・Enterを既定操作にしない仕様は r2 どおり。語の意味を推定しない。
- 語ボタンの `focus_request` は欄の後に発生するため、次の描画へ残さず同じ描画の末尾で適用・消費する。
  次の begin-pass の矢印を欄へ届けるための実装上の補足で、選択の正本や追加状態は変えない（設計 §8 に記録）。
- egui の通常クリック・ドラッグ経路も focus filter を初期化するため、欄に focus がある描画で矢印filterを維持する。
  選択は描画後の `state.cursor.char_range()` だけから同期する。修正経路を即時無修飾矢印で回帰対象にした。
- タグの可否は設計 §3.5 に従う開いた時点の `Result` をダイアログ内に保持。Appに増やした状態は指定のOption一つ。
- 実装担当が作業中に自分で行った静的な確認 (正式の独立レビューではない) で、通常 pointer 後の矢印 filter 初期化と、テストの unsafe API 呼び出しを直した。
  正式の独立レビュー (実装者とは別の Sol / xhigh) はこの後に統括側で行う。

## 検証と未確認の点

- 実施: `cargo fmt`（引数なし）、`git diff --check`、`python scripts/check_ui_glyphs.py`、
  `python scripts/check_site_cards.py`、追加マニュアルリンクのアンカー照合と静的inventory確認。
  fmt・差分検査は成功、危険なグリフ0件、カード59件・上限超過0件、追加リンク4件のアンカー一致。
  新ダイアログの22テスト（App17＋単体/配置5）の完全名と本書の記載も静的照合済み。
- 未実施: Rustコンパイル・lib/integrationテスト実行、snapshot PNG生成・目視・通常比較、検証用バイナリ作成、
  実Windows／実IME／nativeメニューの実行時確認。禁止されたcargo実行や製品exe起動で代替確認はしていない。
- テスト定義が満たす範囲と、runnerが実行して成功した証拠は区別する。設定・DB・通常プロファイルを変更する試験は行っていない。
- commit・ブランチ操作・pushは行っていない。

## 追補: 24c127034 後のコンパイルエラー・保存済みメニュー配置の修正

利用者から共有 runner の lib テストのビルドで E0609 が出たとの報告、および独立レビュー P2 の指摘を受けた。
この追補の修正後のビルド・テストと再レビューは未実施で、成功・ACCEPT の結果は記録しない。

### 変更と根拠

- `src/ui_dialogs/name_part/tests.rs:88`: 存在しない `RawInput.modifiers` への代入を削除。
  `Event::ModifiersChanged(modifiers)` をキー列の前に置き、既存の press/release の `Event::Key.modifiers` も保持する。
  `src/app/tests/edit_history_1681.rs:19`、`src/ui_dialogs/mangajanai_addon/tests.rs:431` と同じ入力方法。
  `vendor/egui/src/data/input/raw_input.rs:18` の構造体とイベントの定義を確認した。
  `rg`（複数行を含む検索）で `src/`・`tests/`・`crates/` を調べ、同じ直接代入は当該1箇所だけだった。
- `src/context_menu_model.rs:2062`・`:2295`: 保存済み Root 順がある場合は新しい `UseNamePart` スロットを末尾に置く。
  保存順がない場合は従来の設計どおり「名前で検索」の直下へ置く。共通の並べ替え・非表示処理は変更しない。
  根拠は `resolved_order`（同 `:371`、未保存の新IDはcanonicalの位置へ残す）と、
  `CreateMusicVideo` の ID／スロットの末尾追加規則（同 `:2283`、既存回帰 `:2755`）。
  途中に新スロットを足すと `apply_context_menu_layout` の静的項目の詰め直し（同 `:1626`）で
  固定枠の前後に入る既存項目が変わることを、作成側で解消した。既存の挿入規則に沿う修正で、新しい移行処理や保存データは加えない。
- `src/context_menu_model.rs:3296`: 旧 Root 保存順・逆順・ごみ箱を先頭にした順と、既存項目の表示／非表示を組み合わせた回帰を追加。
  `GridImageWithDynamicApps` の新項目が存在しない列を基準に、新項目を表示／非表示にした列から当該項目だけ除いた
  **メニューの木全体**を比較する。旧項目の順序・固定枠に対する位置・区切り・関連付けの子項目・可否が変わらないことを検査する。
- `docs/name-part-1000-plan.md` §8: 既定位置と保存済み Root 順での配置を補足。本書も更新。

### テストの完全名と runner filter

追加:

```text
context_menu_model::tests::use_name_part_legacy_saved_orders_preserve_existing_items_and_fixed_dynamic_groups
```

修正したキー入力 helper を使う既存テストは、本書の初回一覧の
`ui_dialogs::name_part::tests::` の17件すべて。名前の変更はない。
修飾キーの入力確認で特に重要な完全名は次の3件。

```text
ui_dialogs::name_part::tests::name_part_rebound_grid_key_opens_the_same_captured_dialog
ui_dialogs::name_part::tests::name_part_rebound_key_respects_text_ime_modal_pane_and_grid_entry_ownership
ui_dialogs::name_part::tests::name_part_immediate_arrows_after_open_and_word_click_keep_field_focus_and_apply
```

共有 runner 用（本セッションでは実行しない）:

```powershell
cargo nextest run -p mimageviewer --lib --no-fail-fast --no-tests fail -E 'test(ui_dialogs::name_part::) | test(context_menu_model::tests::) | test(ui_dialogs::context_menu::search_by_name_menu_tests::)'
cargo nextest run -p mimageviewer --test integration --no-fail-fast --no-tests fail -E 'test(=ui_snapshot::name_part_dialog_small_screen)'
```

今回の追加で初回からの追加定義は lib 29件、integration 1件。
新項目の既定位置・見た目は変えないため PNG 定義は変更していない。
作業開始時から `tests/snapshots/name_part_dialog_small_screen.png` が未追跡で存在した。生成・比較結果は未確認で、ファイルは変更していない。

### 今回の検証範囲

`cargo fmt`（引数なし）と `git diff --check` は成功。Rust の build / test / check / clippy、
製品 exe 起動、commit・ブランチ操作は行っていない。修正後のコンパイル・テスト実行と独立した再レビューは共有 runner／統括へ引き継ぐ。
