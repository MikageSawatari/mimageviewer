# §1.999 場所の階層ボタン 実装引き継ぎ

2026-12-07 / worktree `G:\home\mimageviewer-ui5150` / branch `ui-requests-5150`。
正本 [設計 r6](breadcrumb-999-plan.md) に沿った実装を反映した。commit `144307c3b` の共有 runner コンパイルで検出した egui API 不整合の修正に続き、独立実装レビュー r1 の P2 2件を修正した。修正後のコンパイル・テスト・再レビューは確認待ち。

## 追補: 独立実装レビュー r1 の P2 2件への対応

利用者から渡された `999-impl-review-r1.md`（Sol / xhigh、総合判定 ACCEPT WITH CHANGES）を全文確認した。以下は指摘への実装修正と実装者のソース照合であり、修正後の独立レビュー結果ではない。

- **P2: フォールバック入力の編集中に TextEdit が消える。** `src/ui_main.rs` の表示判定を、開始経路によらない実フォーカスと既存 IME 復帰契約も見る形へ修正。文字列が現在のパスに一致しても入力欄を描き続ける。右クリックメニューの所有中とメニューだけを閉じる Esc も入力欄を維持し、Esc 後はフォーカスを戻す。フォールバック入力に復帰用の編集状態は作らず、従来どおり Esc／フォーカス喪失で入力文字列を戻さない。入力域から始める `address_breadcrumb_edit` の場所・世代による復帰規則は維持。
- **P2: 「…」の上下キーが仮想行の可視端を越えられない。** `src/ui_main/address_breadcrumb.rs` の `MenuScrollState` / `MenuRowNavigation` に、候補メニューと祖先メニューの ScrollArea 設定・可視端判定・キー消費・`move_focus(None)`・次 pass のフォーカス／offset を共通化。実 clip と overscan を区別し、候補メニューの Ready 採用時の一回だけの reveal も維持。「…」の状態は実 popup ID と結び付けた Context の一時データだけに持ち、閉鎖・開き直しでは捨てる。列挙や App の新しい状態は追加していない。
- `docs/breadcrumb-999-plan.md` は r6 とし、§2.1・§2.2 の入力維持／復帰規則、§2.4 の祖先メニューと共通のキー処理を更新。`docs/keymap-spec.md` の部品内固定入力にも祖先メニューを明記。

追加テストの完全名（すべて実行待ち）:

- `app::tests::address_breadcrumb_tests::fallback_matching_current_path_keeps_editor_for_more_text`
- `app::tests::address_breadcrumb_tests::fallback_matching_current_path_enter_reaches_worker_navigation`
- `app::tests::address_breadcrumb_tests::fallback_matching_path_context_menu_escape_keeps_editor`
- `app::tests::address_breadcrumb_tests::fallback_matching_path_keeps_editor_for_helper_focus_recovery`
- `app::tests::address_breadcrumb_tests::fallback_matching_path_returns_to_breadcrumbs_after_focus_ends`
- `ui_main::address_breadcrumb::tests::breadcrumb_overflow_keyboard_crosses_visible_edges_and_reopens_at_start`

入力テストは、非一致の入力欄を実クリックし、現在のパスまで1文字ずつ入力して、一致した後の pass に追加入力／Enter を配送する。メニュー Esc・復帰契約・通常の Esc／フォーカス喪失も検査。「…」のテストは80階層のうち実可視端から ↓12回・↑8回を連続入力し、各移動後のフォーカス ID と実表示域への矩形包含、Enter の選択、再オープン時の先頭表示、列挙要求が無いことを確認する。既存の候補メニューの可視端・Ready reveal・wheel 後の位置保持のテストも、同じ共通処理へ追従した。

egui API は vendor の公開定義を確認した。新たに使う `Ui::next_auto_id` は `vendor/egui/src/ui.rs:934`、popup ID／開閉照合は `vendor/egui/src/containers/popup.rs:722`・`736`、`ScrollAreaOutput` の module 公開は `vendor/egui/src/containers/mod.rs:17`、`Memory::has_focus` は `vendor/egui/src/memory/mod.rs:905`、IME 復帰契約は `crates/egui-ime/src/lib.rs:409`。共通処理の `show_rows`・`clamped_offset`・`move_focus` は既存の公開 API を再利用し、private API や非推奨 `Id::new` は使わない。警告基準ファイルは変更しない。

この追補では `cargo fmt`（引数なし）と `git diff --check` は成功。cargo のビルド・テスト・check・clippy、warning gate、製品 exe、commit は実行していない。コンパイル・テスト・修正後の独立レビューは共有 runner／統括側へ引き継ぐ。

今回の runner filter（後述の広い関連範囲も引き続き有効）:

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(ui_main::address_breadcrumb::tests::) | test(app::tests::address_breadcrumb_tests::) | test(ui_main::toolbar_bg_menu_1876_tests::) | test(ui_main::section207_tests::) | test(app::pinned_search::history_tests::) | test(app::tests::typing::)'
cargo nextest run -p mimageviewer --test integration -E 'test(ui_snapshot::folder_address_breadcrumb_light)'
```

## 追補: 共有 runner のコンパイルエラーへの対応

利用者から提示された `999-compile-errors.txt`（lib 製品コード2件、lib test計7件）を確認し、`src/ui_main/address_breadcrumb.rs` を修正した。

| 指摘 | 修正と参照した実定義 |
| --- | --- |
| private な `State::offset` の直接参照3箇所 | `clamped_offset().y` に変更。`vendor/egui/src/containers/scroll_area.rs:142` の公開 accessor を使用。`offset()` 自体も同 `167` で非推奨なので使用しない。メニューの境界内 offset を記録し、次行スクロールの基準にする。 |
| 存在しない `InputState::raw_scroll_delta` | `smooth_scroll_delta` と `events` の `MouseWheel` 残存を検査。`src/wheel_input.rs:246` の `consume_popup_wheel_input` と同じ対象に揃え、同 helper が保持する `raw.events` は未消費の判定に使わない。 |
| `Event::MouseWheel` の必須フィールド不足 | `phase: TouchPhase::Move` と `source: MouseWheelSource::Unknown` を追加。`vendor/egui/src/data/input/event.rs:199` と既存 `ui_history_field` の wheel テストに合わせた。 |
| private な `Memory::focus_direction()` | 後続 pass を進めた後の `Memory::focused()` と期待行の ID の一致に変更。公開定義は `vendor/egui/src/memory/mod.rs:910`。既存の `Response::has_focus()`・実表示域への包含・上下の連続移動の検査も維持。 |
| 存在しない `Context::run` | 公開の `run_ui`（`vendor/egui/src/context.rs:1077`）を使用。callback の root Ui を `CentralPanel::show` に渡す。 |
| 非推奨の `Id::new` | 局所的な ScrollArea の salt は `IdSalt::new`、描画と観測で共有するテストのキーは `Id::unique` に変更。根拠は `vendor/egui/src/id_salt.rs:43`、`vendor/egui/src/id.rs:91`。 |

元コミットで変更した Rust 18ファイルの追加範囲を、製品・テストともに再確認した。`git show` / `git diff` から使用する egui 型・メソッド・フィールドを抽出し、`rg` で vendor の公開定義・非推奨属性と照合した。Context / Memory / Response、ScrollArea / popup / menu、TextEdit / cursor / focus filter、InputState / Event / RawInput、viewport / widget geometry / AccessKit の入口を対象にした。Harness の `run`・`run_steps`・入力操作は egui_kittest 0.37.0 の手元のソースと既存テストを確認し、Context の API と区別した。今回の追加範囲および新規 Rust 2モジュールに、上記の問題パターンは残っていない。追加呼出しの非推奨属性の照合では、`.id(...)` は公開の TextEdit builder と AccessKit node の API であり、非推奨の Ui / UiBuilder の同名メソッドではないことも確認した。

この追補は実装中のソース照合であり、独立レビューではない。コンパイル・テスト・clippy・warning gate は実行しておらず、警告基準ファイルも変更していない。`cargo fmt` と `git diff --check` は成功。コンパイルの成否と warning gate の結果は共有 runner の再確認待ち。

この修正に直接対応する既存テストの完全名は次の3件。新しいテストは追加していない。

- `ui_main::address_breadcrumb::tests::breadcrumb_menu_adoption_reveals_current_once_then_preserves_user_scroll`
- `ui_main::address_breadcrumb::tests::breadcrumb_menu_keyboard_repeatedly_moves_past_virtualized_edges`
- `ui_main::address_breadcrumb::tests::breadcrumb_minimum_width_keeps_actual_controls_and_edit_region_inside_bar`

最初の再確認は次の filter。後述の広い関連範囲の filter も引き続き有効。

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(ui_main::address_breadcrumb::tests::) | test(app::tests::address_breadcrumb_tests::) | test(ui_main::toolbar_bg_menu_1876_tests::) | test(ui_history_field::breadcrumb_button_tests::) | test(wheel_input::tests::)'
cargo nextest run -p mimageviewer --test integration -E 'test(ui_snapshot::folder_address_breadcrumb_light)'
```

snapshot は PNG 生成・確認が未実施なら、後述の `UPDATE_SNAPSHOTS` 手順が必要。

## 変更ファイルと要点

- `src/ui_main/address_breadcrumb.rs`（新規）: Windows component による階層分割、幅配分・「…」、入力域、矢印のメニュー・サブメニュー、可視行描画・採用時の reveal・上下端のフォーカス移動。短命 `breadcrumb-scan`、列挙要求の取消・破棄、perf の2イベント、snapshot fixture。
- `src/ui_main.rs`: §2.2 の表示条件、次 pass からの編集開始、編集終了と場所・世代による復帰判定、右クリックメニューの Esc、最終階層の種別、履歴付き最小幅、`AddressBarNav::Breadcrumb`。既存の入力域上下余白のクリックも同じ編集開始へ接続。
- `src/app.rs` / `src/app/update_phases.rs`: main の一時状態2つ、ROOT 共通末尾での列挙清掃、2つの dispatch owner とその sibling match を Physical/MainWorker に統合。
- `src/folder_tree.rs`: Ctrl ナビと候補判定・同名本整理・ソートを共有する列挙。実フォルダ属性を再 syscall せず返し、パンくず側だけ隠し除外・read_dir の Err・取消を扱う。
- `crates/egui-ime/src/lib.rs` / `src/ime_focus.rs`: id 版 `request_singleline_focus_id`。既存の response 版も同じ本体を呼び、矢印保護と文字入力の契約を一緒に登録。
- `src/ui_history_field.rs`: TextEdit を作らず階層表示のまま開く履歴 ▼。上下の端停止・Enter・wheel・テーマを維持し、選択は既存の `RecentFolder` へ返す。
- `src/ui_toolbar_layout.rs`: パンくずの最小幅を外側の配置判定へ渡す入口。
- `src/lib.rs`: snapshot 用の純描画 fixture の公開。
- `src/app/tests/address_breadcrumb_tests.rs`（新規）/ `src/app/tests.rs`: 本物の App の headless 実入力・状態遷移・dispatch・種別・履歴の回帰。
- `src/app/tests/typing/mod.rs` / `dialogs.rs` / `addr_click_after_fs_close.rs`: 階層表示時は入力域をクリックし、release pass の契約と次 pass の TextEdit を分けて検査。期待を弱めず、設計どおり Address の readiness を frame 4 に変更。
- `src/app/pinned_search/history_tests.rs`: 編集中の履歴 pointer 検査は入力域から開始。未フォーカスの TextEdit の予約検査は未確定パスの説明・入力状態を明示し、元の予約保護検査を維持。
- `src/ui_main/toolbar_bg_menu_1876_tests.rs`: 階層名・矢印の右クリック、入力欄のメニュー、履歴込みの小画面・配置境界の実 geometry 検査。`src/ui_main.rs` 内の既存 full-editor 配置2件も入力域のクリックへ追従。
- `tests/ui_snapshot.rs`: `folder_address_breadcrumb_light` の定義のみ。PNG は未生成。
- `htdocs/mimageviewer/manual/grid.html` / `docs/spec.md`: 場所欄の操作説明。マニュアルにバージョン固有表記・実装用語は追加していない。
- `docs/ui-responsiveness.md` / `docs/ui-snapshot-policy.md` / `docs/architecture-overview.md` / `docs/async-architecture.md` / `docs/keymap-spec.md`: 応答性・所有境界・snapshot 引き継ぎ・固定入力の記録。
- `docs/breadcrumb-999-plan.md` / `docs/next-release-backlog.md` / 本書: 実装記録・バックログの状況と実行待ちの引き継ぎ。

## 設計との差・実装判断

- 新しい設定・永続データはない。§2.2 の4条件は維持。
- native ZIP の列挙開始は `zip_nav` を外し（`src/app.rs:42884`）、`current_folder` と `address` を ZIP のパスへ先行更新する（同 `42936`、`42941`）。設計の「読み込み中は説明文字列で自然に除外」という前提には、この経路だけ例外があった。既存 `zip_enumerate_pending.zip_path` と `current_folder` が一致する場合も仮想末端と判定することで、表示条件を足さず、拡張子・syscall・新しい状態・操作制限を使わず補完した。
- `update_zip_nav_address` の実呼出し2箇所（`src/app.rs:43641`、`44115`）は、初回採用の `install_loading_items_inner` または階層再構築の `install_new_items` を通り、共通の `install_new_items_inner` で世代が進む（同 `49003`）。同 helper 自体への編集リセットは不要。実採用と同じ順序の重なりテストを置いた。
- 履歴 ▼ は旧 TextEdit suffix と不可分だったため、階層表示専用の popup 描画入口を追加。入力の予約を作らず、旧 TextEdit の履歴経路は維持した。
- 初回実装中の別コンテキストの自己確認 (正式の独立レビューではない) で、履歴付き横間隔の予約漏れ、ZIP 待機中の末端誤判定、履歴 helper・入力域の上下余白の接続を直した。その後、統括から正式の独立実装レビュー r1 (Sol / xhigh、ACCEPT WITH CHANGES) を受領し、今回の P2 2件への対応を上の追補に記録した。修正後の独立レビュー結果は未受領。いずれもビルド・テスト・実機確認の結果ではない。

## 実施済み・未確認

- 実施済み: `cargo fmt`（引数なし）、`git diff --check`、`python scripts/check_ui_glyphs.py`（危険なグリフ0件）。
- 利用者の明示指示により、実装側では cargo の build・test・check・clippy は実行していない。初回共有 runner のコンパイル失敗への修正は上の追補に記録。修正後のコンパイルとすべてのテストの成否は再確認待ち。
- snapshot の PNG 生成・比較・目視確認は共有 runner に依頼する。
- 製品 exe は起動していない。検証バイナリも、ビルド禁止の指示に従い未作成。実機の IME・マウス・ネットワーク先の応答性は未確認。
- commit・ブランチ操作はしていない。既存 ignored の coalesced-input 2件は ignored のまま、期待は維持。

## 共有 runner 向け nextest filter

まず lib の関連範囲（列挙の共有化を含む）を確認する。以下は引き継ぐコマンドであり、この worktree で実行した記録ではない。

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(ui_main::address_breadcrumb::tests::) | test(app::tests::address_breadcrumb_tests::) | test(folder_tree::) | test(ui_history_field::) | test(app::tests::typing::) | test(ui_main::toolbar_bg_menu_1876_tests::) | test(ui_main::section207_tests::) | test(app::pinned_search::history_tests::) | test(app::tests::direct_navigation_worker_scan::) | test(ime_focus::) | test(keyboard_input::)'
cargo nextest run -p mimageviewer --test integration -E 'test(ui_snapshot::folder_address_breadcrumb_light)'
cargo nextest run -p egui-ime --lib
```

snapshot は最初に新しい baseline を生成して目視確認する必要がある。

```powershell
$env:UPDATE_SNAPSHOTS = '1'
cargo nextest run -p mimageviewer --test integration -E 'test(ui_snapshot::folder_address_breadcrumb_light)'
Remove-Item Env:UPDATE_SNAPSHOTS
```

関連テストが成功した後の共通 gate は `docs/development-build-and-test.md` の台帳と再利用条件に従う。既存 ignored の2件は上の通常 filter では実行されない。

## 追加・変更したテストの完全名

以下に追加テストと、共通 fixture の変更で追従した既存テストを列挙する。すべて実行待ち。

### 新規・階層/幅/メニュー/worker

- `ui_main::address_breadcrumb::tests::breadcrumb_new_request_enumerates_on_worker_instead_of_ui_thread`
- `ui_main::address_breadcrumb::tests::breadcrumb_segment_and_overflow_items_return_their_physical_paths`
- `ui_main::address_breadcrumb::tests::breadcrumb_menu_folder_click_navigates_and_closes_parent`
- `ui_main::address_breadcrumb::tests::breadcrumb_menu_folder_enter_navigates_instead_of_entering_submenu`
- `ui_main::address_breadcrumb::tests::breadcrumb_menu_right_arrow_opens_submenu_and_leaf_click_closes_chain`
- `ui_main::address_breadcrumb::tests::breadcrumb_menu_adopts_pending_result_without_ui_enumeration`
- `ui_main::address_breadcrumb::tests::breadcrumb_menu_loading_failure_and_empty_are_disabled_rows`
- `ui_main::address_breadcrumb::tests::breadcrumb_menu_adoption_reveals_current_once_then_preserves_user_scroll`
- `ui_main::address_breadcrumb::tests::breadcrumb_menu_keyboard_repeatedly_moves_past_virtualized_edges`
- `ui_main::address_breadcrumb::tests::breadcrumb_width_keeps_input_and_reserves_overflow_before_suffix`
- `ui_main::address_breadcrumb::tests::breadcrumb_width_all_segments_and_single_long_root`
- `ui_main::address_breadcrumb::tests::breadcrumb_minimum_width_keeps_actual_controls_and_edit_region_inside_bar`
- `ui_main::address_breadcrumb::tests::breadcrumb_components_drive_unc_verbatim_trailing_and_book_leaf`
- `ui_main::address_breadcrumb::tests::breadcrumb_cleanup_cancels_only_unseen_requests_and_drop_cancels_rest`
- `ui_main::address_breadcrumb::tests::breadcrumb_virtual_menu_repeated_keyboard_steps_cross_visible_edges`

### 新規・App実入力/採用/dispatch

- `app::tests::address_breadcrumb_tests::click_prepares_selection_then_first_text_frame_replaces_full_path`
- `app::tests::address_breadcrumb_tests::first_paste_frame_replaces_path_and_does_not_paste_into_grid`
- `app::tests::address_breadcrumb_tests::first_arrow_frame_keeps_text_focus_and_grid_selection`
- `app::tests::address_breadcrumb_tests::press_and_release_in_separate_frames_enters_only_after_release`
- `app::tests::address_breadcrumb_tests::escape_restores_original_address_and_breadcrumb_buttons`
- `app::tests::address_breadcrumb_tests::outside_click_restores_original_address_after_focus_loss`
- `app::tests::address_breadcrumb_tests::secondary_activation_enters_edit_without_opening_popup`
- `app::tests::address_breadcrumb_tests::text_context_menu_and_its_escape_keep_address_editing`
- `app::tests::address_breadcrumb_tests::accessibility_click_activates_edit_but_tab_does_not`
- `app::tests::address_breadcrumb_tests::finish_edit_preserves_new_folder_and_same_folder_generation_adoption`
- `app::tests::address_breadcrumb_tests::zip_list_adoption_keeps_new_address_when_edit_finishes`
- `app::tests::address_breadcrumb_tests::breadcrumb_dispatch_uses_address_enter_worker_route_at_both_dispatchers`
- `app::tests::address_breadcrumb_tests::enter_submits_edited_path_through_worker_without_opening_grid_image`
- `app::tests::address_breadcrumb_tests::explanatory_address_keeps_existing_text_input_operation`
- `app::tests::address_breadcrumb_tests::absent_effective_folder_and_drive_list_keep_existing_editor`
- `app::tests::address_breadcrumb_tests::adopted_directory_kind_wins_over_zip_suffix_and_conversion_uses_source_kind`
- `app::tests::address_breadcrumb_tests::drag_activation_waits_for_release_then_selects_full_path`
- `app::tests::address_breadcrumb_tests::omitted_address_pass_loses_focus_and_finishes_edit_on_return`
- `app::tests::address_breadcrumb_tests::global_local_search_and_snapshot_exclude_breadcrumbs_even_for_matching_path`
- `app::tests::address_breadcrumb_tests::empty_document_listing_keeps_final_segment_without_submenu`
- `app::tests::address_breadcrumb_tests::early_mounted_zip_pending_is_a_leaf_without_changing_display_conditions`
- `app::tests::address_breadcrumb_tests::breadcrumb_history_opens_without_edit_or_focus_reservation_and_navigates_recent`
- `app::tests::address_breadcrumb_tests::breadcrumb_input_band_padding_activates_the_editor_contract`

### 新規・列挙

- `folder_tree::breadcrumb_listing_tests::matches_ctrl_navigation_candidates_and_order_for_all_tree_sorts`
- `folder_tree::breadcrumb_listing_tests::filters_hidden_entries_without_changing_ctrl_navigation`
- `folder_tree::breadcrumb_listing_tests::missing_or_non_directory_is_error`
- `folder_tree::breadcrumb_listing_tests::cancelled_before_scan_returns_interrupted`
- `folder_tree::breadcrumb_listing_tests::cancel_during_inspection_discards_partial_listing`
- `folder_tree::breadcrumb_listing_tests::hidden_system_is_always_filtered_but_system_only_is_visible`
- `folder_tree::breadcrumb_listing_tests::directory_symlink_has_submenu`

### 新規・履歴ボタン

- `ui_history_field::breadcrumb_button_tests::breadcrumb_history_keyboard_stops_at_ends_and_enter_selects`

### 新規・背景メニュー/小画面配置

- `ui_main::toolbar_bg_menu_1876_tests::section1999_breadcrumb_compound_history_fits_small_viewport_and_layout_boundaries`
- `ui_main::toolbar_bg_menu_1876_tests::section1999_breadcrumb_segment_and_arrow_secondary_click_block_background_menu`
- `ui_main::toolbar_bg_menu_1876_tests::section1999_breadcrumb_input_context_menu_selects_full_path`

### 新規・snapshot

- `ui_snapshot::folder_address_breadcrumb_light`

### 既存・入力域クリック/既存編集/履歴予約の追従

- `app::tests::typing::typing_opening_readiness_measurement`
- `app::tests::typing::dialogs::typing_address_ascii`
- `app::tests::typing::dialogs::typing_address_zero`
- `app::tests::typing::dialogs::typing_address_ime`
- `app::tests::typing::dialogs::typing_address_unicode_text`
- `app::tests::typing::dialogs::typing_history_popup_edit_keeps_field`
- `app::tests::typing::addr_click_after_fs_close::addr_click_after_fs_close_a_coalesced_enter_does_not_open_grid`
- `app::tests::typing::addr_click_after_fs_close::addr_click_after_fs_close_a_coalesced_ctrl_a_selects_address`
- `app::tests::typing::addr_click_after_fs_close::addr_click_after_fs_close_b_first_click_uses_last_idle_toolbar_rect`
- `app::tests::typing::addr_click_after_fs_close::addr_click_after_fs_close_b_root_focus_gain_and_click_share_a_pass`
- `app::tests::typing::addr_click_after_fs_close::addr_click_after_fs_close_b_focus_gain_between_press_and_release`
- `app::tests::typing::addr_click_after_fs_close::addr_click_after_fs_close_c_next_root_pass_preserves_clicked_focus`
- `app::tests::typing::addr_click_after_fs_close::addr_click_after_fs_close_d_press_then_release_enters_address_and_preserves_focus`
- `ui_main::toolbar_bg_menu_1876_tests::section1876_row_two_address_context_menu_selects_text`
- `ui_main::section207_tests::section207_reported_controls_keep_left_input_right_order`
- `ui_main::section207_tests::section207_production_layout_all_controls_and_positions_keep_input_usable`
- `app::pinned_search::history_tests::section1756_history_pointer_folder_over_facet`
- `app::pinned_search::history_tests::section1756_history_pointer_folder_over_facet_two_frames`
- `app::pinned_search::history_tests::section1756_history_pointer_immediately_after_open`
- `app::pinned_search::history_tests::section1756_history_pointer_immediately_after_open_two_frames`
- `app::pinned_search::history_tests::section1756_history_same_pass_arrow_click_reserves_next_pass_folder_keys_before_grid`

`addr_click_after_fs_close_a_coalesced_*` の2件は既存 ignored。`addr_click_after_fs_close_d_press_then_release_enters_address_and_preserves_focus` は従来の検査を次 pass の編集開始へ追従し改名したもの。
