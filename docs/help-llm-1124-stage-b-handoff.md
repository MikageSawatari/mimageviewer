# §1.1124 段 B の実装引き渡し (2026-12-20)

## 3回目の残件への修正 (開始 HEAD 86e62134a)

`tools/chat-reference.cpp` に既知5表記の独立検査を追加した。表記の ID は参照側で直接
llama_tokenize(add_special=false, parse_special=true) により取得し、各1トークンであることを検査する。
製品の dedicated() や語彙列挙 helper を使わず、system のみ・user のみ・両方への反復挿入で、
製品 tokenize の各 ID 数を挿入前と比較する。既存の全語彙・roundtrip の検査はそのまま残した。
既存の `chat-fixed-template-byte-token-reference` が対象で、今回の追加分は未実行。

統括から、TranscriptQueue の修正 (`1b31b2681`)、文法の正規生成 (`86e62134a`)、
追加前の実モデル参照と chat- の CTest 4件の成功が報告された。今回の作業では再実行していない。
ビルド・テスト・commit・他モデルへの依頼は行っていない。

## 2回目の指摘への修正 (開始 HEAD a8b21077e)

ビルド・テスト・モデル実行・commit・他モデルへの依頼は行っていない。

1. `crates/vlm-worker/src/chat-literal.h` を追加。読み込んだモデルの語彙を全 ID 列挙し、
   `llama_vocab_get_attr` の CONTROL / USER_DEFINED と `llama_vocab_get_text` の表記から一覧を作る。
   表記や ID の決め打ちはしない。本文で見つかった表記の先頭 UTF-8 文字を通常バイト ID に分け、
   残りから検索を再開する。1文字の専用表記・重なりも扱い、元の文字列は書き換えない。
   通常バイト ID は NORMAL / BYTE 属性の token_to_piece が1バイトの ID から取得する。
   `chat-prompt.h` の本文だけをこの処理に通し、`chat.cpp` の TextEngine が一覧をロード時に保持する。
   固定形の thinking token はそのまま専用 ID とする。入力予算は分解後の実トークン数で数える。
   `tools/chat-reference.cpp` は通常入力の参照一致に加え、語彙の全専用表記の反復と連結を検査する。
   本文に専用 ID が無く、完成 prompt の専用 ID 列が固定形のみと一致し、本文・prompt の両方を
   detokenize すると元の UTF-8 バイト列になることを調べる。
   モデル不要の `literal_partition_selftest` を `chat-selftest` と `chat-protocol-prompt-limits-seq` から呼ぶ。
   参照の検査は既存 `chat-fixed-template-byte-token-reference` が対象。すべて未実行。
2. `src/ui_dialogs/caption_job.rs` の `help_rejects_new_caption_requests_at_admission` と
   `transcript_job.rs` の `help_rejects_new_transcript_requests_at_admission` を更新。
   合成の Image / Video GridItem と選択・現在フォルダを用意し、前後とも対象が1件あること、
   ヘルプ前は受付可能で、ヘルプ後は拒否されることを対にした。既存ジョブがある場合は、
   ヘルプ前に実際の要求でキューが1件増えることも調べる。次は別パスに替えて重複除去による
   偽陽性を避け、ヘルプ中の選択・フォルダ・対象指定要求でキューが増えないことを確認する。
   fake worker の channel を使い、実ファイルの復号や実プロセスは使わない。
3. `src/help_ask_chat.rs::revision_tests::help_prepare_hello_load_failure_answers_queued_question_once`
   を更新。hello が失敗したケースで load に達したら panic する。通知を
   Ready(SearchOnly(Some(LlmFailed))) と明示で比較し、UI の poll 直後は try_recv で取り出す。

静的確認は差分とソースの確認のみ。新しいヘッダーも既存 source-identity の src/*.h 列挙対象に入る。

## 初回指摘への修正 (開始 HEAD 1f156b801)

以下は修正とテストの記述だけ。ビルド・テスト・整形・モデル・アプリの実行、コミット、他 agent への依頼は行っていない。

| 番号 | 変更ファイルと内容 | 追加・更新したテスト |
| --- | --- | --- |
| P1-1 | `ui_dialogs/caption_job.rs`・`transcript_job.rs` の start からヘルプ中の拒否を除去し、新規受付に明示。`vlm_addon.rs`・`asr_addon.rs` から実際の start/advance まで通す回帰を追加。`addon.rs` と `ai/caption_job_worker.rs`・`transcript_job_worker.rs` の test 専用差替えで、取得完了と worker を偽装する。 | `help_caption_reserved_install_starts_original_target_once`、`help_transcript_reserved_install_starts_original_target_once`、`help_rejects_new_caption_requests_at_admission`、`help_rejects_new_transcript_requests_at_admission` |
| P1-2 | `crates/vlm-worker/tools/chat-reference.cpp` に nlohmann の直接 include。直接利用する `src/chat.cpp` にも追加。他の新規 C++ は JSON 型を公開する framing.h 経由または JSON の利用なし。 | CTest の既存 reference target が対象。今回はビルドしていない。 |
| P2-3 | `tests/ui_snapshot.rs` の2ラベルの化けを修正し、TextInput の矩形も画面内か調べる。 | `help_ask_chat_small_screen` を更新 |
| P2-4 | `src/help_ask_chat.rs` の準備の直列手順を `prepare_client` にまとめ、実処理と fake が同じ終了確認を通る。 | `help_prepare_close_stops_at_each_boundary`、`help_prepare_hello_load_failure_answers_queued_question_once`、`help_close_after_terms_never_starts_answer`、`help_answer_phase_question_failures_preserve_client_fatal_retires` |
| P2-5 | `tests/support/vlm_fake_worker.rs` の chat fatal 応答に秘密の目印を含む error 詳細を追加。`ai/worker_transport.rs` の stderr 読取処理を共用関数にし、読取 thread 内で capture する検査を追加。 | `help_fatal_detail_is_not_copied_by_product_failure_path`、`chat_stderr_capture_observes_reader_thread_output`。実 worker の `chat-error-privacy` は継続利用 |
| P2-6 | `help_chat_product_eval` を `gpu_tests` 子モジュールへ移動。`ai/chat_worker.rs::load` に既存 fixture の fake 判別と GPU 所属 assert を追加。 | nextest の既存 `gpu_tests` filter に所属。通常の cargo test の評価コマンドは変更なし |
| P3-7 | `ui_dialogs/help_ask.rs` で QuestionFailed の注意と高さ予約を同じ条件で省略する。 | `help_question_failed_omits_caution_and_reserved_height` |
| P3-8 | `help_ask_chat.rs` で answer を trim し、空なら NoCitation。 | `help_blank_answer_is_no_citation_and_nonblank_is_trimmed` |
| P3-9 | `ui_dialogs/help_ask.rs` で根拠なしの文、場所、トラブルシューティング・FAQ の順にする。 | `help_declined_places_precede_troubleshooting_and_faq` |
| P3-10 | `ai/chat_worker.rs` の first_complete を ok/truncated だけで更新。 | `chat_input_too_long_keeps_first_inference_budget` |
| P3-11 | `help_ask.rs` で準備失敗ログ・Ready より先に exit を確認する。 | `help_closed_preparation_does_not_log_failure_or_emit_ready` |
| P3-12 | `chat-reference.cpp` で制御トークン表記を含む system/user の両方を製品 tokenize に渡し、固定境界以外に制御 ID が増えないことを比較する。 | 既存 `chat-fixed-template-byte-token-reference` の検査を強化 (未実行) |

### P1-1 の受付一覧

- 説明文の `request_create_ai_captions` → `caption_creation_disabled_reason` → `caption_creation_admission_reason`。
- 対象指定・フォルダ対象の合流 `request_create_ai_captions_for_targets` → 同 admission。
- モデル準備の直接入口 `request_vlm_caption_setup` → `request_vlm_caption_setup_targets`。
- 文字起こしの `request_create_transcripts` → `transcript_creation_disabled_reason`。
- モデル準備の直接入口 `request_asr_setup`。
- 既存の共通モーダル受付と文書オープン受付は引き続き使用する。

setup 入口の既存テスト `help_window_rejects_new_caption_setup_before_probe` と
`help_window_rejects_new_transcript_setup_before_probe` も対象。
予約の回帰は「取得中の対象保持 → 段 A でヘルプ成立 → 同じ窓を残して Installed を poll →
元の対象の Item が1件だけ送信」を調べる。worker は実プロセスを使わない test_channels に差し替え、
重複 start は test 専用差替えが失敗させる。

### P2-3 の文字化けの修正一覧

`tests/ui_snapshot.rs::help_ask_chat_small_screen` のボタンラベル2個。
4個の疑問符だったものを「質問する」、3個の疑問符だったものを「閉じる」に戻した。
HEAD の段 B で追加された10ファイルと、変更されたファイルを含む35パスを読み、Rust・C++・header・
Markdown・HTML の連続した疑問符と Unicode 置換文字を検索した。上記修正後に他の候補はなかった。

stderr の thread 内 capture のテストは、合成行が実際に観測されることを確かめる正の対照である。
caller thread の capture で stderr が検証できるとは扱わない。実 worker の秘密の漏れは
既存の PowerShell 検査で確認し、fake の error 詳細は製品 answer_question の失敗処理を通して確認する。

静的確認はエンコーディングの検索と `git diff --check` のみ。追加・更新したテストはすべて未実行。

開始 HEAD は `0ce585dec`。この worktree だけを編集した。設計書は変更していない。
ビルド・テスト・整形・CTest・worker・モデル・製品アプリの実行はしていない。
コミット・branch 切替・stash・reset・他 agent / モデルへの依頼もしていない。
vendor と snapshot PNG、製品ページ、privacy.html、backlog は変更していない。
他者による実装レビューはまだない。

## 変更したファイル

- `crates/vlm-worker/src/chat.cpp`、`chat-prompt.h`、`chat-protocol.h`、`chat-grammar.h`:
  text-only の推論、固定 prompt の組み立てと分割トークン化、protocol 1、seq、固定文法と上限。
  文脈8192、GPU全層、毎回 context と sampler を生成し、grammar + greedy。
  実トークン数で入力予算を判定し、本文の parse_special は false。
  chat の例外を固定文へ置換し、エンジンのログ callback も本文を stderr へ出さない。
- `crates/vlm-worker/src/main.cpp`、`CMakeLists.txt`:
  `--chat-serve` / `--chat-selftest` と CTest・開発専用 reference target の登録。
- `crates/vlm-worker/tools/chat-reference.cpp`、`tests/chat.cpp`、`tests/chat-privacy.ps1`:
  オフラインの文法生成、モデル内 template と固定形のバイト列・トークン列比較、契約・ログの検査。
- `src/ai/chat_worker.rs`、`src/ai/mod.rs`:
  既存の worker_transport、JobChild と同じ枠・I/O thread・timeout の client。
  hello 30 / load 120 / 最初の complete 120 / 以降60秒。
  type / seq / kind を検査し、質問単位の失敗と永久退役を分ける。
- `src/help_ask.rs`、`src/help_ask_chat.rs`:
  Configure::Chat の起動、共通 WorkerLifetime への公開、検索語・hybrid 検索・抜粋・答え・引用検証。
  指示文は評価スクリプトと同じ内容を Rust の1か所で所有する。
  表示用 Mode が SearchOnly(reason) / Chat を所有し、理由の別フィールドを持たない。
  JSON 不正・truncated・input_too_long は質問単位で段 A を返す。
  fatal / 通信 / 相関 / timeout は client を終了し、llm_retired を返す。
  found=false と有効引用なしを別 status とし、どちらも抜粋の場所を保持する。
- `src/addon.rs`、`src/app/help_ask.rs`、`src/ui_dialogs/vlm_addon.rs`、
  `asr_addon.rs`、`vlm_addon_unavailable.rs`:
  走査済みの判定、作成予約とパック変更の照会、窓を開く時の一度だけの判定。
  安い理由を先に調べ、該当しなければ既存 ensure_checked を使い、poll_vlm_setup から結果を渡す。
  Windows 以外は段 A。DirectML の所有者には触れていない。
- `src/ui_dialogs/caption_job.rs`、`transcript_job.rs`:
  新規作成の受付と setup の要求入口でヘルプ中を拒否する。
  受け付け済みの予約が取得完了で start_*_job に届く経路は、ヘルプ中もそのまま進める。
- `src/ui_dialogs/help_ask.rs`、`mod.rs`、`src/lib.rs`、`tests/ui_snapshot.rs`:
  答え、注意、理由、モデル設定への導線、作業中の表示と snapshot fixture。
  設定はヘルプを drop してから AiCaption を開く。段 A の renderer と既存文言は維持する。
- `src/ui_dialogs/preferences/pages.rs`:
  モデルをヘルプでも使う旨を1行追加。
- `tests/support/vlm_fake_worker.rs`:
  既存の standalone fake に chat の役割・相関・status・timeout のモードを追加。
- `crates/vlm-worker/README.md`、`docs/architecture-overview.md`、`docs/ui-responsiveness.md`、
  `htdocs/mimageviewer/manual/index.html`、`tut-ai-caption.html`:
  役割・所有・参照生成と、利用者向けの答えの条件・限界を記載。

## 設計との関係・判断

仕様変更を意図した食い違いはない。段 A と同じ session / lease / WorkerLifetime を使い、
復旧・再試行・新しい期限管理は増やしていない。場所は実際に渡した抜粋だけで、
引用済みの場所を先にし、それ以外は検索順を保持する。
抜粋の予算は Python build_context と同じく見出しを含む block の字数を加算し、
次の block が4800字を超えたら止める (区切りの改行を予算へ加算しない先例もそのまま)。
節ごとの窓は best_window(..., 1400)、その query は質問 + 検索語。

`chat-grammar.h` はまだ生成器を通していない候補である。
ユーザー指示どおり、正規の生成と参照比較は設計担当が行う。これを済ませるまでは
生成済みの文法・固定 template の参照一致・コンパイル成功を主張できない。
参照入口は候補と json_schema_to_grammar の出力が違えば失敗するので、必ず先に再生成する。

## 固定形・文法の参照を作る手順 (設計担当)

詳しいコマンドは `crates/vlm-worker/README.md` の「設計担当が行う参照生成」。

1. b12032 と VLM_REFERENCE_TOOLS=ON で chat-reference をビルドする。
2. `chat-reference.exe --grammar-header crates/vlm-worker/src/chat-grammar.h` で両文法を生成する。
3. source identity が変わるので reference と worker、chat-contract-tests を再ビルドする。
4. `chat-reference.exe <説明文と同じGGUF> <開発出力先>/chat-reference.jsonl` を実行する。
   vocab_only で template と固定形の UTF-8 バイト列・トークン列を照合し、合成入力2件の参照を保存する。
   literal の制御トークン表記と固定文法の一致も検査する。
5. CTest を実行し、更新 worker の identity 検証を行ってから Rust の検証へ進む。

source-identity.ps1 の src 全 .h/.cpp と tests 全 .cpp/.ps1 の列挙に新しい runtime とテストが入ることは
コードで確認した。生成器は開発専用 tools であり、製品の実行時には変換も Jinja も使わない。

## 追加テスト (すべて未実行)

CTest:

- `chat-protocol-prompt-limits-seq`: `crates/vlm-worker/tests/chat.cpp`。
- `chat-selftest`: `src/chat.cpp` の契約だけ。モデルの起動なし。
- `chat-error-privacy`: `tests/chat-privacy.ps1`。実 worker の不正な順序の要求、モデル読込なし。
- `chat-fixed-template-byte-token-reference`: VLM_REFERENCE_TOOLS=ON と
  MIV_CHAT_REFERENCE_MODEL 指定時だけ登録。開発専用 reference の照合。

Rust:

- `src/ai/chat_worker.rs::tests`:
  `chat_fake_correlation_and_failure_classes`、`chat_fake_hello_rejects_wrong_role_version_prompt`、
  `chat_fake_timeout_retires_without_retry`、`chat_fake_failure_diagnostics_exclude_prompt`。
  同ファイルの `timeout_phase_tests::chat_fake_hello_load_and_later_complete_timeouts_retire` も追加した。
  実モデルを使わず、既存 fake worker fixture をテスト時にコンパイルして使う。
- `src/help_ask_chat.rs::tests`:
  `help_chat_citations_filter_deduplicate_reorder_and_decline`、
  `help_chat_question_failure_preserves_client_and_fatal_retires`、
  `help_chat_excerpts_only_include_sent_places`、`help_chat_prompts_match_python_evaluation`。
- 同 `lifecycle_tests`:
  `help_chat_session_ready_once_question_failure_then_answer_and_retirement`、
  `help_chat_window_preparing_ready_working_idle_then_retired`。
- 同 `excerpt_budget_tests`:
  `help_chat_no_excerpts_never_requests_answer`、
  `help_chat_excerpt_budget_does_not_fill_with_unsent_hits`。
- `src/ui_dialogs/vlm_addon.rs`:
  `help_gpu_and_model_reasons_wait_for_scan_and_probe`、`help_caption_reservation_and_all_pack_operations`、
  `help_cheap_reasons_skip_gpu_and_scan_and_prioritize_reservation`、
  `help_window_rejects_new_caption_setup_before_probe`。
- `src/ui_dialogs/asr_addon.rs`:
  `help_asr_reservation_requires_remaining_targets`、`help_window_rejects_new_transcript_setup_before_probe`。
- `tests/ui_snapshot.rs::help_ask_chat_small_screen`: 1093×614、答え・場所・注意の1枚。
  PNG は未生成。段 A の既存 snapshot、IME・受付・close の既存回帰も設計担当の検証対象。

## 製品と同じ評価の入口

`src/help_ask_chat.rs::tests::help_chat_product_eval` は ignored。
共有の実行枠で、まず上記の worker 準備と通常検証を済ませる。

```powershell
$env:MIV_HELP_EVAL_WORKER = '<更新 worker の絶対パス>'
$env:MIV_HELP_EVAL_MODEL = '<GGUF の絶対パス>'
$env:MIV_HELP_EVAL_LUID = '<GPU LUID>'
$env:MIV_HELP_EVAL_QUESTIONS = (Resolve-Path scripts/help-llm-eval/questions.json).Path
$env:MIV_HELP_EVAL_OUT = '<まだ存在しない開発用の出力 JSONL>'
cargo test -p mimageviewer --lib help_chat_product_eval -- --ignored --nocapture
```

質問 JSON は評価スクリプトと同じ `[{id, q, ...}]`。
製品の cached_index / answer_question / ChatWorkerClient を呼び、各問の id・terms・excerpt_ids・
answer・cited・places・status・llm_retired を1行ずつ書く。通常 profile、DB、製品の窓には触れない。
出力は create_new で開き、既存ファイルは上書きしない。
status は Answer / ModelDeclined / NoCitation / NoExcerpts / QuestionFailed / SearchOnly。
引用なしとモデル自身の拒否を分けて採点できる。client が退役したら後続は製品と同じく段 A。

## 静的確認と残り

実施したのは読み取り、差分確認、`git diff --check`、`python scripts/check_ui_glyphs.py` の静的 lint。
後者は `ok: no dangerous glyphs found in UI strings.`。
PowerShell→Python の入力で新規の日本語が `?` に化けた箇所を見つけ、UTF-8 を保つ編集で修正した。

整形、コンパイル、全テスト、文法の正規生成、参照一致、snapshot 生成・目視・比較、
B1 の33問採点と B2 のGPUメモリ・応答時間の計測は未実施。
実モデルの答えの品質や8GB機の可否は結論を出していない。
