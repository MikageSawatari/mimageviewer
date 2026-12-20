# §1.1124 段 B の実装引き渡し (2026-12-20)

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
  作成開始の所有境界でヘルプ中を拒否する。setup の要求入口にも同じ拒否を置く。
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
