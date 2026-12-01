# S2a 実装指示: test-script の観測の追加 (段階 2)

2026-11-10、設計担当 ClaudeCode Opus 5.5 → 実装担当 Codex GPT-6.1 Sol / high。
正本の設計は [nightly-s2a-observation-design.md](nightly-s2a-observation-design.md)
(R3 ACCEPT WITH CHANGES 反映済み、段階 1 の棚卸し表と §3.3.2 の判断はレビュー ACCEPT)。
**設計書を全部読んでから始める。** 作業ブランチ `nightly-s1a-exit-evidence` (worktree `G:\home\mimageviewer-nightly`)。

## 1. 作るもの

設計書 §3.1〜§3.6 をそのまま実装する。要点:

1. 操作番号: worker が `run_action`・`tap_key`・`click_widget` ごとに番号を振る。`last_op()` を足す。
   UI 側で「処理済み」を記録し、snapshot に連続番号 `ops_done` を出す (§3.1)。
2. 末尾の公開: root の update の最後の文で丸ごと公開する。`publish_seq`・`publish_phase`。同じ ROOT の pass 番号
   (`cumulative_pass_nr_for(ROOT)`)・同じ表示面・同じページの部分観測を結合する。builder の既定値で producer の
   観測を上書きしない (§3.2)。末尾の位置より後に同じ pass で状態を変える処理が無いことを確かめ、テストの
   コメントに書く。
3. 表示面の観測: `blockers` (§3.3.1 の表の P/G のうち、v1 の 23 action と 2 つの表示面に関わるもの。E と D は
   入れない)、`page_load`、`items_error`、`input_idle`、`foreground`、`view` (実効の `reading_flow` を含む)。
   読み元は表の field と副作用の無い accessor と同じ pass の producer 観測だけ (§3.3.2 の 4)。
4. 描画の結果: 各ページの採取点で `{identity, kind, ops_done_at_draw}` を採り、集約点で frame ごとに
   `{unit, pages, ops_done_at_draw}` を 1 件にまとめて表示面の最新の 1 件を公開する。holdover と構成本の
   mode 切替の旧表示 (`checking_mode_surface`) は `unit = holdover`。`FsPageLoadState` から逆算しない (§3.4)。
5. 表示面 identity を観測専用に新設 (root の context・viewport・HWND・backend token)。通常のフルスクリーン
   viewport の描画を表示面の描画として受け付ける。既存の `Root` identity と action routing は変えない。
   `click_widget` は ROOT の表示面だけで、通常のフルスクリーンへ出したら script の失敗にする (§1)。
6. trace: canonical evidence dir の `trace.jsonl`、worker が送信前に write + flush、確かめた段階だけを書く、
   `wait_done(op, timeout_ms)`、`trace(map)`、失敗と 16 MiB 超えは `InterruptState::fail` で exit 2 (§3.6)。

## 2. 守ること

- すべて `test-script` feature の中。通常ビルドの挙動・性能は変えない。`cfg` の外に置くのは、feature 無しでも
  コンパイルが通るための最小限だけ。
- **detached の述語・activation・viewport lifecycle・routing を変えない** (CLAUDE.md の凍結)。変える必要が出たら
  止めて報告する。
- 観測のために mount・drain・poll・ensure・再描画の要求・入力の consume をしない。状態を変える helper を呼ばない
  (棚卸し表の「読取」欄の注意)。製品側に新しい pending の所有者を作らない。
- 既存の snapshot の項目と意味は変えない。既存の Rhai 関数の戻り値も変えない。
- まれな失敗は割り切る (ログ + 報告 + 停止)。再試行・多段の回復は作らない。
- UI スレッドで同期 I/O をしない (trace は worker だけが書く)。

## 3. テスト

設計書 §5 と、§6 の後の「追加のテスト (R2 レビュー)」をすべて cargo test で書く。実アプリ・Sandbox は起動しない。
既存の型のテスト (ts の `local_runtime`・`runner_bridge`・`window_snapshot`・`content_proof`、
test_script_support.rs の at-rest context のテスト) に倣う。加えて:

- v1 の 23 action が ROOT 表示面と通常フルスクリーン表示面の両方で consumer に届く handler-level のテスト
  (§3.3.2 の 5)。届かない組み合わせがあれば、テストで固定せずに報告する。
- 既存の script (`scripts/` の `snapshot_frame` を使うもの、`page-turn/selftest.rhai` など fullscreen 入力観測を
  待つもの) が、末尾の公開の後も同じ意味で動くことを確かめるテスト、またはその根拠の報告。

実行するコマンド (CLAUDE.md の「開発中のビルド・テスト選択」):

```powershell
cargo check -p mimageviewer --bin mimageviewer-core --features test-script
cargo nextest run -p mimageviewer --lib --features test-script -E 'test(/test_script/)'
.\scripts\test-focused.ps1
```

最後に `.\scripts\test-lib-full.ps1` を 1 回 (本体 lib 全件)。feature の付け方は既存の test-script のビルド
(`scripts/prepare-portable-smoke.ps1 -TestScript`) と CI の設定に合わせる。コミット前に `cargo fmt` (引数なし)。

## 4. 進め方

- 区切りごとにコミットしてよい。ただし G: の worktree では Codex は commit できないので、コミットは
  設計担当が行う (変更は作業ツリーに残す)。
- 設計書と実装が食い違う・設計どおりでは実装できない箇所は、設計書を直さずに報告する。
- 最後に、変えたファイルと役割、テストの結果 (コマンドと件数)、既存 script への影響の確認結果、設計書と
  食い違った点を日本語で報告する。
