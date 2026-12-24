# §1.1212 D2 実装の引き継ぎ

基準 HEAD: `f2ff7539f`。実装・試験の記述まで。Rust のコンパイル・試験・製品の起動は未実施。
`cargo fmt` は一回実行し終了コード 0。`git diff --check` は問題なし。commit などの git の変更操作はしていない。

## §16 ごとの対応

- §16.1: 五つの操作を八つの KeyAction として登録。一覧五つ、FsCommon 一つ、FsImage 二つ。既定キーは無し。
  PDF のページ名とスタックの代表パスは既存コピー操作の説明・検索別名へ追加し、重複する操作は作っていない。
- §16.2: `context_menu/d2_action.rs` の対象計算をメニュー・キー・割り当てで共有。可否の小さな述語は `context_menu_model.rs` に置いた。
  メニューを非表示にしてもキーの可否は変わらない。空クリップボードとコレクションの拒否理由はメニューと共通。
  移動二つは `AddressBarNav::ContextJump` で対象・選択を返し、既存の調停で採用されたときだけ移動を開始する。
  一覧・画像・egui 動画・native 動画・音楽の既存入口へ接続し、ページ一覧・編集へは追加していない。
  Ctrl+V、Ctrl+Shift+V、Ctrl+Alt+V の固定貼り付けとの併発と元の消費順を維持した。
- §16.3: エクスプローラ起動を一つに統合。単一ファイルは選択付き、フォルダ自身・チェック集合・背景はフォルダのみ。
  しおりの専用メニューも同じ起動関数を使用する。画像は canonical で `ImageOpenFolder` に揃え、`image_open_folder` を保存する。
- §16.4: 下記の比較・受付・対象・引数・保存・一覧の試験を記述。行ごとの不一致を集め、最後にまとめて失敗させる。
  長い表は `test_parts` で分割した。既存の native close-owner 表も対象数を 84 に更新し、28 分割した。

`NEW_ASSIGNMENT_SCREENS` は空のまま。公開 Press 操作数は 695、canonical 後の Key 操作数は Grid 155 / Image 186 / Video 84。
前後のフォルダ・本の移動本体・分岐、スクリプトの許可範囲は変更していない。

## メニューの変更と、表の省略を補って保った条件

意図した変更は、§16.3 のファイル選択付き起動、統合した操作名、割り当てキーの表示。
対象の計算・表示する条件・有効条件は元のメニューを維持した。

- チェックが一件でも、単体の編集内容のコピー・貼り付けと二つの移動はメニューに出ないため、キーでも実行しない。一括貼り付けへは読み替えない。
- 背景とチェック集合のエクスプローラ対象は、検索結果等の制限と `current_favorite_target()` の制限をそのまま使用する。
  archive override、更新時刻なし、ZIP/PDF 列挙待ち、PDF パスワード待ち、製本の置き場所の配下、現在地なしでは対象を広げない。
- しおりは参照元一件から開くフォルダを決める専用計算を維持する。チェックの有無で一般の実フォルダ計算へ切り替えない。
  D2 の他の四操作は専用メニューに無いため実行しない。
- 移動は元の項目種別の制限を維持する。コレクションの親なし・古い対象等は既存の理由を使う。
- UI スレッドで新しいファイル存在確認は追加していない。

決めきれなかったこと、今のメニューと §16.3 を両立できなかった箇所は無い。
`docs/detached-rework-plan.md`、マニュアル本文、更新履歴は変更していない。

## 試験一覧（すべて未実行）

表を分割した試験名は prefix を記す。

- `d2_shared_admission_matches_frozen_menu_conditions`（四分割、切り出す前の条件を独立に記述）
- `d2_grid_menu_keyboard_and_assignment_match`（五分割、対象・コマンドと移動要求の destination / selection）
- `d2_grid_targets_and_menu_admission_match`（三分割、単体・チェック・背景と対象なしの制限）
- `d2_explorer_fullscreen_surfaces_match_menu`（画像・egui 動画・動画音声モード・音楽・native の五分割、実行面の assert あり）
- `d2_image_edit_bundle_menu_keyboard_assignment_match`（二分割、背後のチェックを使わない）
- `d2_losing_typed_jump_does_not_apply_selection_or_begin_navigation`
- `d2_collection_folder_jump_returns_same_owner_and_selection_before_arbitration`
- `d2_edit_paste_keeps_fixed_ctrl_v_shift_and_alt_entry`（三分割、Shell の前で差し替え）
- `d2_explorer_folder_extraction_keeps_menu_targets`
- `d2_explorer_unification_uses_exact_launch_arguments_without_shell`
- `d2_saved_explorer_spelling_and_screen_routes`
- `d2_saved_image_open_folder_all_physical_entries`（18 分割、保存読込からキー・戻る／進む・Browser・中クリック・リング・ジェスチャ・パッド）
- `d2_bookmark_explorer_keeps_source_folder_and_checked_rules`
- `d2_bookmark_grid_accepts_only_the_explorer_command`
- `d2_hidden_menu_does_not_disable_keys_and_empty_clipboard_uses_menu_reason`
- `d2_menu_shortcut_labels_follow_the_same_keymap`
- `d2_context_commands_have_unbound_press_metadata_and_only_connected_screens`
- `d2_operations_catalog_includes_all_unbound_context_commands`
- `d2_menu_search_names_and_saved_explorer_inputs_use_existing_operations`
- `d2_menu_names_find_existing_and_unified_command_rows`

既存の A2 / A3 / A4 の canonical 網羅表・配送後の受付・公開入口の表も、新しい操作を表から列挙する。
対象数を固定する検査を更新した。`operation_script_*` の期待は変更していない。
エクスプローラは試験用起動関数へ引数を渡すだけで、実際には起動しない。削除・移動・改名の Shell は呼ばない。

## 変更ファイル

追加三つの Rust ファイルと本書を含む 38 ファイル。

```text
docs/architecture-overview.md
docs/input-assignment-1212-a2-actions.md
docs/input-assignment-1212-a3-actions.md
docs/input-assignment-1212-a4-actions.md
docs/input-assignment-1212-d2-implementation.md
docs/input-assignment-unify-1212-plan.md
docs/keymap-spec.md
docs/keymap.ini.default
src/app.rs
src/app/assigned_action.rs
src/app/assigned_action_tests.rs
src/app/assigned_image_window_tests.rs
src/app/assigned_video_action.rs
src/app/assigned_video_action_tests.rs
src/app/collection_grid.rs
src/app/d2_action_tests.rs
src/app/gamepad_input.rs
src/app/native_video.rs
src/app/search_nav_entry_inventory_tests.rs
src/app/update_phases.rs
src/assigned_route.rs
src/assigned_route/input_assignment_1212.rs
src/assigned_route/input_assignment_a4.rs
src/context_menu_model.rs
src/keymap.rs
src/operation_customize_agent.rs
src/operation_customize_agent/tests.rs
src/ring_shortcut.rs
src/ui_dialogs/context_menu.rs
src/ui_dialogs/context_menu/d2_action.rs
src/ui_dialogs/context_menu/d2_tests.rs
src/ui_dialogs/preferences/pages.rs
src/ui_fullscreen.rs
src/ui_fullscreen/arrow_owner.rs
src/ui_fullscreen/assigned_image_action.rs
src/ui_fullscreen/assigned_image_action_tests.rs
src/ui_fullscreen/assigned_video_action.rs
src/ui_main.rs
```
