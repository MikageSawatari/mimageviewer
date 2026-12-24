# §1.1212 D2 実装の引き継ぎ

## 再レビュー2への試験修正（f5ffea302 の続き）

| 指摘 | 修正 |
| --- | --- |
| P1-1 | `d2_action_tests.rs::image_bundle_part` の列挙型を `crate::settings::SpreadMode::LtrCover` と完全修飾 |
| P2-1 | LtrCover の表紙0・見開き1/2を実際の `resolve_spread_pair` で検査し、物理キー側の `handle_fs_key_input` に `is_spread_double = true` を渡す。メニュー・キー・割り当ての比較は維持 |
| P3-1 | 既存の FolderPaneState::test_tree／test_seed_listing を使い、実フォルダ tree/branch/leaf を用意。同期後に枝のカーソル・子あり・閉鎖と子の非表示を検査し、5操作それぞれで右矢印を公開の clipboard／keyboard 入口へ通した後、枝の展開・カーソル維持・子の表示と、一覧操作が漏れていないことを検査 |

移動2操作を以前の「ツリーより前でキーを消費して拒否する」配置へ戻すと、handle_keyboard 後も枝が閉じたままなので新しい展開結果の検査を満たせない。残る3操作の先取りも clipboard 入口後のキー残存検査で検出する。これは実コードの順序による確認であり、旧実装への差し戻し・mutation test の実行はしていない。

両試験ファイルの全関数を静的に確認した。`d2_action_tests.rs` の raw／grid／fullscreen／paste／image_bundle／tree／native-menu／hidden-selection の入力 pass はすべて `test_ui::run_1212_pass` を使用し、直接の run_pass／run_ui／begin_pass はない。`d2_tests.rs` は描画 pass を回さない対象・メニュー比較のみ。
RawInput の指定は focused／screen_rect／events のみで、この版の `vendor/egui/src/data/input/raw_input.rs` と一致。modifiers は Event::Key 内だけ。KeyEdge・BookmarkBrowserRow・JumpToFolderRequest の欄、LocalSearchFilter の変換、所有者・要求型の可視性／cfg、親から取り込む型と明示 import も照合し、SpreadMode 以外の未解決型・無い欄は見つからなかった。新しい FolderPaneState の型は完全修飾し、既存 test-only API の公開範囲を使用する。
製品コードは変更していない。コンパイル・試験・実機・所要時間の計測は未実施。今回の `cargo fmt` は1回だけ実行して終了0、`git diff --check` も終了0。

agy 第3意見の残件: [確認結果・変更・既存所有者問題の引き継ぎ](input-assignment-1212-d2-agy1.md)。GridPasteEditBundle は★と同じ idx_visible で非可視の対象を拒否する。旧 ImageOpenFolder と更新中の受付は維持。確認画面のコメントと試験の有効行を補正。コンパイル・試験は未実行。

## 再レビュー1への修正（cd661b388 の続き）

| 指摘 | 修正場所・試験 |
| --- | --- |
| P2-1 | `app.rs` の移動2操作をツリー処理・ツリーの早期 return の後へ移動。残る3操作も消費前に既存のツリー・一覧 owner・viewer modal の受付を確認。`grid_action_owner_allowed` を共用し、断った入力を先に消費しない。`d2_tree_arrow_reaches_tree_checkpoint_before_all_five_grid_assignments` を追加 |
| P2-2 | 移動2操作の独自の fullscreen_idx 条件を撤去し、既存の `viewer_session_blocks_main_window`・`viewer_mutation_modal_active` と一覧入力の条件へ統一。`d2_grid_menu_keyboard_and_assignment_match` に一覧5操作×ツリー／F12／modal／文字入力／しおりを追加 |
| P2-3 | native の Explorer 解決を VST の固定 Escape・音声モード解除の解決後へ移動し、VST 中も許可。既存の実行・モーダル受付は維持。`d2_explorer_fullscreen_surfaces_match_menu::vst` で実 Right・割り当て・メニューの起動引数と D1 の所有者判定を比較 |
| P2-4 | 固定 Ctrl+V の3ケースに ROOT の実 KeyEdge を `set_test_frame` で用意。Ctrl/Shift/Alt をケースに合わせ、Shell 手前の差し替えは維持 |
| P2-5 | `assigned_video_inventory_uses_actual_screen_canonical_results` の固定件数を84へ |
| P3-1 | 負けた移動は `context_folder_jump_pending()` と `folder_pane_open_pending` が共に空であることを検査。同じ要求を勝たせる対照で両方が立つことも検査 |
| D1 P2 | タイルの egui 音声モード移行行だけ、非表示の native output と試験 HWND を保持。egui 実行面・非ゼロ HWND を事前に検査。6操作×2経路は維持 |
| コンパイル | RawInput 直下の modifiers を削除し、Event::Key の modifiers は維持。D2 の追加試験の RawInput、KeyEdge、所有者・要求型、可視性・cfg を静的確認。媒体差し替えの fixture はページ識別表も更新 |

一覧の表のメニュー列は対象・コマンドを比較する列。ツリー／modal／文字入力はキーの受付で断り、メニュー対象の能力とは区別する。しおりの対象は既存 `d2_bookmark_explorer_keeps_source_folder_and_checked_rules`・`d2_bookmark_grid_accepts_only_the_explorer_command` の独立した期待と、新しいキー対割り当ての表で確認する。
指摘を不採用にしたものはない。試験・コンパイル・実機は未実施。開放定数は空で、既定キーなしと従来の固定操作を維持する。
今回の確認: `cargo fmt` を1回実行して終了0、`git diff --check` も終了0。コンパイル・試験の成功は確認していない。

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
