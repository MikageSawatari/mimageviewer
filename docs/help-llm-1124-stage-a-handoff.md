# §1.1124 段 A の実装引き渡し (2026-12-20)

## 共有実行枠の失敗への修正 (開始 HEAD 0ce585dec)

設計担当の報告では、関連コンパイル・help-index 9件・MCP 157件・test-test-tools は成功し、
本体の関連700件中5件と snapshot 1件が失敗した。今回の修正担当は再実行していない。

1. help_root_close_releases_window_before_tray_policy の end_pass 出力を、既存の headless テストと同じく
   drop_without_applying_deltas で処理する。描画先のないテストが TexturesDelta を未処理で落としていた。
2. menu_layout_resolution_reorders_hides_and_appends_missing の期待値に HelpAskManual を追加。
   保存順・重複排除・不明/別親の項目の除外・hidden・未登録項目の定義順補完の処理は変更しない。
3. help_handler_enter_input_link_close_and_ime、help_handler_escape_closes_without_submitting、
   help_reopen_undo_cannot_restore_previous_question の context setup で configure_fonts を呼ぶ。
   IME policy だけでは日本語フォントは入らないため、name_part/fav_add の既存テストに合わせた。
4. 既存の表示ラベル「知りたいことを書いてください」を入力欄へ labelled_by で関連付ける。
   help_ask_results_small_screen に TextInput の role と名前の検査を追加。accessibility 検査は維持する。

静的な差分確認のみ。cargo・commit・他モデルへの依頼・PNG 生成は行っていない。
段 B の worktree は参照・変更していない。

## 指摘への修正 (開始 HEAD 225a78af8)

1. help_accepted_open_pending を book_structural_open_pending、saved_group_other_main_nav_pending、
   folder_pane_reclick の受付一覧、MainListRequestKind、filename_stack_ui の location_navigation_pending と照合。
   非表示 archive_convert 全体、コレクションの初回 RequestNeeded/Snapshot/Preparing (installed=None)、
   staged smart child preflight、構成許可の open_pending、BookmarkViewState::Opening、saved_group_open、
   sidecar_restore の所有、location navigation、smart_folder_transition、fs_nav_after_pdf_enumerate を追加した。
   ListOrder と共通モーダル一覧は変更していない。
   テストは rar_archive_cache_tests の help_refuses_hidden_rar_probe_then_direct_open_completes と
   ui_dialogs/archive_convert の help_refuses_hidden_rar_probe_and_preserves_password_owner。
2. search_nav_entry_inventory_tests の key_entry/menu_entry に明示で NoLocationChange を追加。
   help_manual_key_and_menu_inventory_does_not_change_location を追加した。
   KeyAction/MenuCommandId の利用箇所と網羅 match を rg で検索し、keymap の名前/context/trigger/default/全件表、
   ui_main、context_menu、ui_tools_menu、operation_script、fullscreen の部分 match と設定保存の表も確認した。
   新しい wildcard は追加していない。
3. manual/index の ask-manual をカードと既存案内の後ろへ移動。
   help-index の manual_index_cards_remain_in_overview で #0 と専用節の本文を検査する。
4. keymap.ini.default の説明を MENU_LABEL と同じ末尾の省略記号付きにした。既存生成一致テストが対象。
5. preferences/pages の ask_ai_preferences_menu_customization_lists_reorders_and_hides_command を
   HelpOpenManual → HelpAskManual → HelpAskAi の順へ更新。
6. HelpAskWindow が描画 Context を保持し、Drop で TextEditState と入力 focus を破棄。
   helper の pending focus ではなく、その窓の入力 ID だけを対象にする。
   help_reopen_undo_cannot_restore_previous_question と
   help_disconnect_and_root_close_discard_text_state_and_focus を追加。
7. Enter/Escape の handler harness に ImeInputPlugin の policy を登録。
   help_handler_enter_input_link_close_and_ime、help_handler_escape_closes_without_submitting を更新し、
   変換中 Escape では閉じず、変換終了後 Escape で閉じることを検査する。
8. Ready は Preparing/PreparingWithQuestion からだけ採用し、重複通知は reason も変更しない。
   help_duplicate_ready_preserves_reason_in_idle_and_working を追加。
9. stale=missing=0 の warning を抑止。alias_warning_only_reports_stale_or_missing を追加。
10. Drop の各区切りにテスト専用観測点を追加し、exit、sender、lease の実状態と順序を検査する。
    help_drop_requests_exit_disconnects_and_releases_remote_lease を更新。
    index factory を注入可能にし、help_session_close_before_configure_never_starts_index が呼出回数0を検査する。
    help_diagnostics_do_not_retain_question_marker は実 session に目印を通し、logger capture と perf 用項目を検査する。
    検索の通常ログは request_id と文字数のみ。
    Remote の help_admission_waits_for_remote_return_consumption_and_releases_lease に pending_local_display の単独残留を追加。
    help_admission_refuses_existing_detached_viewer を追加。
    help_root_close_releases_window_before_tray_policy を tray ON/controller あり、lease あり、checkpoint 実行まで拡張。
11. bm25_empty_and_tie_order_are_stable に同文・逆順 ID の専用 fixture を追加。
12. Python 点数/順位・hash が固定済みで通常有効なことへ README と本書を更新。
    focused filter を test(/help_/) に整理した。

上記のテストは記述・更新だけで、実行していない。cargo、commit、他モデルへの依頼は行っていない。
作業中に別名 JSON の差分が外部から現れたため、その差分を保持し、こちらでは編集していない。

対象は `claude/help-llm-1124-v65`、開始 HEAD `8d03231ae`。
実装差分であり、ビルド・テスト・整形・PNG 生成・比較は未実施。他の担当へのレビュー依頼も行っていない。
cargo、commit、branch 切替、stash、reset は実行していない。
vendor、既存 PNG、vlm-worker の C++、別名 JSON、製品ページ、privacy、backlog は変更していない。

## 実装

- `crates/help-index/{Cargo.toml,README.md,src/lib.rs,src/build.rs,src/export.rs,src/tests.rs}`:
  静的型・文字 2-gram・BM25・抜粋・切り出し・別名照合・直接 JSON 出力。
  MCP の旧 `help_build.rs` は削除し、切り出しの本体は移動前との文字列比較で同一と確認した。
  本体は別名あり、MCP は空の別名。マニュアルはディレクトリ単位で変更を監視する。
- root `Cargo.toml`・`Cargo.lock`・`build.rs` と MCP の `Cargo.toml`・`build.rs`・
  `src/help.rs`・`src/lib.rs`・`src/help_tests.rs`: 共有 API と生成物へ接続。
  lockfile は新しい path crate と依存リストだけを手で更新した。Cargo による再確認は必要。
- `src/help_ask.rs`: HelpPreparation、4状態の HelpAskPhase、HelpSession、窓の寿命。
  初回だけ session thread で検索表を作り OnceLock へ保持。検索も同じ thread。
  段 A の Configure は理由なしの SearchOnly。Chat の契約だけ用意し、client は作っていない。
- `src/ai/worker_lifetime.rs`・`src/ai/{mod.rs,caption_job_worker.rs}`:
  既存の WorkerLifetime を共有化。exit と kill handle 公開の既存規則を維持する。
- `src/app/help_ask.rs`・`src/app.rs`・`src/app/root_lifecycle.rs`:
  共通受付、モーダル2表への登録、描画、主窓の Close でトレイ判定より前に終了。
- `src/ui_dialogs/{help_ask.rs,mod.rs}`・`src/lib.rs`:
  入力・操作をスクロール外へ置く ModalWindow。IME helper、単一 submit、検索場所のリンク、fixture。
- `src/keymap.rs`・`src/ui_main.rs`・`src/app/tests/typing/inventory.rs`:
  HelpAskManual / GridHelpAskManual、Grid / Press / 既定なし、typing 除外理由。
  表示名は `help_ask::MENU_LABEL`。既存の保存済み並びは補完規則を使う。
- `src/remote_ipc/ui.rs`: 返却処理待ちの照会と、Remote 接続設定窓の受付停止。
- `scripts/test-tools-common.ps1`・`scripts/test-test-tools.ps1`:
  マニュアルと help-index の変更から MCP・共有 crate・本体ヘルプの検証を選ぶ。
- `tests/ui_snapshot.rs`: 結果のある窓を1093×614で描くテストを1枚分追加。PNG は未生成。

## 前提と判断

設計書に記載された切り出し元、モーダル2表、root lifecycle、Remote lease、activation の保留経路は現在のコードに存在した。
仕様を変更する食い違いは見つかっていない。detached の既存判定を読むだけで、述語と viewport の生成・破棄は変更していない。
Chat の LUID は既存の VLM client と同じ String とした。
段 A の準備判定はその場で SearchOnly に決まり、HelpPreparation が Configure の一度だけの転送を所有する。
まれな session の切断はログ・通知の後に閉じ、開き直す入口だけを残す。待機・retry・復旧状態は足していない。

## 受付済みの非同期処理として数えたもの

`main_list_request_pending` を抽出し、既存の ListOrder とヘルプで同じ一覧を使う。
ListOrder 側の既存の例外は変えていない。

1. フォルダツリーのペインを閉じた後の移動、グリッドのフォルダ移動。
2. startup の保留パスと未解決の open (activation、ブラウザ受け渡しを含む)。
   ListOrder が除外する、detached のしおり先を予約済みでまだ窓の無い resolver もヘルプでは待つ。
3. 親へ戻る受付済み要求、タグ検索、お気に入り検索。
4. ドライブ移動、パス分類、物理フォルダの履歴移動、レーティング一覧。
5. フォルダペインからの open、スマートフォルダの open / 準備 / 確認、コレクションの移動。
6. サブフォルダ展開の準備 / 適用 / 確認、しおりからの open。
7. PDF の列挙とパスワード、EPUB 変換、本を開く保留、sidecar 復元、ZIP 列挙。
8. reload、main context の外部再走査、現在のフォルダに対する refresh。
9. ListOrder では例外になる直接移動の走査、フォルダペインの待ち。
10. 自動全画面への継続、レーティング一覧の ZIP 内ディレクトリへの継続、全画面の遅延再開。
11. メディア移動の解決、メタデータ検索、global search の producer、スタックのスクリプト準備。

既存の `startup_notice_viewer_open` も先に使い、native media open / VST の遅延 open / presentation の遷移中を含めて、
閲覧セッションの途中は開かない。表示中のほかの modal と、変換・パスワードの modal は共通の受付で先に断る。

## Remote と入口

Remote の有効化入口は「リモート接続」窓 (`open_remote_connection_dialog`、`requested_enabled` → control.set_enabled)。
設定等からこの入口を呼ぶ場合もヘルプ中は断る。トレイに独立した server 起動経路は見つからなかった。
起動時には `lib.rs` が manager を作り、IPC の session handle を App に渡す。
ヘルプ中に新しい handle を設置して server を起動する利用者操作の経路は見つからなかった。
manager が既に受けた開始を後から実行しても、既存 handle の lease が操作権の取得を止める。

lease は段 A の全寿命で保持する。取得後に control_return_sequence と処理済み値、pending_local_display を照らす。
未処理なら lease を落として断る。閉じる順は終了要求 → command sender → lease。

| 入口 | コードで確認した関門 | 追加テスト (未実行) |
| --- | --- | --- |
| 外部起動・2つ目の起動 | activation_open_precheck / document admission、channel を保留 | help_modal_blocks_external_and_second_instance_admission、help_modal_holds_second_instance_and_browser_handoff_in_channel |
| ブラウザ連携 | 同じ activation channel と解決結果の document admission | help_modal_holds_second_instance_and_browser_handoff_in_channel |
| スライドショー・メディアの次へ | advance_slideshow / media candidate resolution の document admission | help_modal_blocks_slideshow_and_media_next_before_mutation |
| detached 再アクティブ化 | 既存 detached_activation_admission の common modal | help_modal_blocks_detached_activation_at_existing_admission |
| Remote server 設定 | 接続窓の入口と有効化要求の owner | help_modal_blocks_remote_server_ui_entry |
| root Close / トレイ | lifecycle の最初に help を drop | help_root_close_releases_window_before_tray_policy |

テスト記述は入口での拒否・channel保持・代表的な保留要求の保存を対象にする。
RAR の非表示走査を断った後の直接 open とパスワード要求の継続も追加した。
すべての非同期 producer の成功/パスワード完了を一つずつ流す網羅試験ではない。

## 文書と検証担当への引き継ぎ

architecture-overview、ui-responsiveness、keymap-spec、key-customization-impl-plan、keymap.ini.default、
ui-snapshot-policy とマニュアル index のヘルプ使用節を更新した。答えの文の説明は足していない。

静的確認は `git diff --check`、TOML の構文読取、切り出し関数の移動前後比較のみ。
コンパイル・動作・テスト成功・整形済みであることの証拠は無い。
設計担当は整形、ビルド、下記テスト、MCP の既存期待値、focused selection の PowerShell テスト、snapshot の生成・比較を行う。
既存ヘルプメニューの snapshot も比較する。検証用 binary の作成も設計担当側。

残っている作業は A0 の別名差替えと検索品質の評価、PNG 生成と全検証。
Python fixture の順位・点数は 1d3c76560、ハッシュの参照値は 225a78af8 で固定した。
`bm25_python_fixture_scores_and_ranks` は有効になっている。
旧 `export_index.py` は新しい生成物を読めないため、評価は共有 crate の `export-help-index` を使う。

## 追加テスト一覧 (すべて未実行)

- `crates/help-index/src/tests.rs`:
  - `tokens_match_python_ascii_words_and_cjk_runs`
  - `bm25_empty_and_tie_order_are_stable`
  - `bm25_python_fixture_scores_and_ranks`
  - `best_window_preserves_short_text_and_first_tie`
  - `alias_hash_input_matches_python_utf8_bytes`
  - `aliases_match_stale_missing_and_malformed`
  - `exported_body_excludes_aliases`

- `src/help_ask.rs`:
  - `help_preparation_transfers_configuration_once`
  - `help_session_configures_and_readies_exactly_once`
  - `help_fake_session_queued_submit_result_and_stale_result`
  - `help_drop_requests_exit_disconnects_and_releases_remote_lease`
  - `help_diagnostics_do_not_retain_question_marker`
  - `help_locations_named_anchor_and_numbered_page_top`
  - `help_phase_preparing_queues_once_and_ready_sends_once`
  - `help_phase_ready_idle_rejects_stale_results`
  - `help_session_close_before_configure_never_starts_index`

- `src/app/help_ask.rs`:
  - `help_modal_blocks_external_and_second_instance_admission`
  - `help_modal_holds_second_instance_and_browser_handoff_in_channel`
  - `help_modal_blocks_slideshow_and_media_next_before_mutation`
  - `help_modal_blocks_detached_activation_at_existing_admission`
  - `help_modal_blocks_remote_server_ui_entry`
  - `help_root_close_releases_window_before_tray_policy`
  - `help_admission_rejects_fullscreen_and_other_modal`
  - `help_admission_preserves_accepted_open_before_completion`
  - `help_admission_keeps_unresolved_explicit_open_request`
  - `help_refused_during_resolve_keeps_receiver_and_adopts_completion_once`
  - `help_remote_lease_refusal_does_not_create_window`
  - `help_remote_owner_refuses_window_and_window_lease_refuses_acquire`

- `src/ui_dialogs/help_ask.rs`:
  - `help_handler_enter_input_link_close_and_ime`
  - `help_handler_escape_closes_without_submitting`
  - `help_session_failure_logs_no_question_marker_and_closes`
  - `help_enter_only_submits_from_input_or_submit_button`

- `src/keymap.rs`:
  - `help_manual_action_and_menu_roundtrip_without_default_key`

- `src/remote_ipc/ui.rs`:
  - `help_admission_waits_for_remote_return_consumption_and_releases_lease`

- `tests/ui_snapshot.rs`:
  - `help_ask_results_small_screen`

