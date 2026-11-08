# S1a 実装指示: 試験実行の終了証跡と判定器

2026-11-08、設計担当 ClaudeCode Opus 5.5 → 実装担当 Codex GPT-6.1 Sol / high。
正本の設計は [nightly-combination-test-plan.md](nightly-combination-test-plan.md) (R3、独立設計レビュー ACCEPT)。
この指示はその §12 の **S1a** だけを扱う。作業ブランチ `nightly-s1a-exit-evidence` (master から分岐済み)。

## 1. 背景 (コードで確認済み)

- `src/lib.rs` の scripted run の正常終了は `finish_logs()` → `test_script::exit_after_run_native()` の順。
  `exit_after_run_native` (src/test_script.rs 付近 5705) は logger の受け付けが閉じた後に
  `[test-script] shutdown path=run-native-return` を書くので、この行は保存されない。
- 終了 watchdog (`arm_shutdown_watchdog`、同 5006) は 6 秒後に `forced-watchdog` を log して
  `std::process::exit(exit_code)` する。exit code は確定済みの script 結果なので、強制終了でも 0 になり得る。
- このため外の runner は「正常終了」「終了処理の固まりによる強制終了」「証跡の欠落」を区別できない。

## 2. 作るもの

### 2.1 製品側 (`test-script` feature と `windows` のときだけ。通常ビルドの挙動は一切変えない)

1. **終了記録ファイル** `<--test-evidence-dir>/exit-record.json` を、process が終わる直前に**同期の std::fs で**書く
   (logger を経由しない)。中身 (schema 1):
   - `schema`: 1
   - `path`: `"run-native-return"` / `"forced-watchdog"` / `"watchdog-spawn-failed"`
   - `exit_code`: process に渡す exit code
   - `finished_kind`: `"Success"` / `"ScriptFailure"` / `"EnvironmentFailure"`、確定していなければ `null`
   - `trigger`: watchdog の trigger 文字列 (`close-request` など)。run-native-return では `null`
   - `pid`、`written_at_utc` (RFC 3339)
2. **先に書いた方だけが有効** (main thread の正常終了と watchdog thread が競合しても 1 つだけ)。
   process 内の atomic flag と、ファイルの排他作成 (一時ファイル → 原子的な rename、既にあれば上書きしない) の両方で守る。
3. 書く場所: `exit_after_run_native` の `process::exit` 直前、watchdog thread の `process::exit` 直前、
   watchdog spawn 失敗の `process::exit` 直前。evidence dir は起動時に分かっている (`src/lib.rs` の
   `test_evidence_dir`) ので、static に保存して使う。
4. 書き込みに失敗しても exit code は変えずに終わる (ファイルが無いことを runner が「環境失敗」と判定する)。
   再試行しない。
5. 既存の `run-native-return` の log 行は、`finish_logs()` の**前**に出すよう順序を直す (補助の証跡として残す)。
   ファイルが正本で、log 行は補助。
6. ファイルを書く処理は `process::exit` から切り離した関数にし、unit test で次を確かめる:
   JSON の形、先勝ち (2 回目の書き込みが既存ファイルを変えない)、書き込み先が無いときに panic しないこと。

### 2.2 runner 側の判定器 (PowerShell 5.1、ASCII のみ)

`scripts/combo/` を新設する。Sandbox 内には Python が無いので PowerShell で書く。

1. `scripts/combo/Judge.ps1` (dot-source して使う関数群):
   - `Get-ComboRunFacts -DataDir <dir> -EvidenceDir <dir> -ExitCode <int64> -KilledByRunner <bool> -DumpDir <dir>`:
     試行 1 回分の事実を集める。`exit-record.json` (無ければ null、壊れていれば「壊れている」と記録)、
     `<DataDir>\logs\panic.log` と `.bak` の panic 記録の有無と件数、`UI THREAD HANG suspected` の有無、
     `<DumpDir>` の dump の有無。panic 記録の切り出し方は既存の `scripts/check-panic-log.ps1` と揃える
     (共通化できるなら関数を切り出して両方から使う。check-panic-log.ps1 の挙動は変えない)。
   - `Get-ComboVerdict -Facts <obj>`: 設計 §6.3 の表を**上から順に**当てはめ、最初に当たった行を返す。
     返り値は verdict (`Crash` / `Failure` / `ShutdownHang` / `Environment` / `Success`) と理由の配列、原の exit code。
     1. Crash: dump がある、または runner が kill しておらず exit code が 0 / 1 / 2 以外 (原値を保持。例 0xC0000005)
     2. Failure: 新しい panic 記録、HANG 記録、runner の timeout kill、exit 1
     3. ShutdownHang: `exit-record.json` の path が `forced-watchdog` (script 自体の成否は理由に残す)
     4. Environment: exit 2、または 1〜3 に当たらず `exit-record.json` が無い・壊れている・path が想定外
     5. Success: 上のどれにも当たらず、`finished_kind=Success`・exit 0・path `run-native-return` がそろう
     runner の timeout kill は exit code が runner 由来なので、1 の「0/1/2 以外」には数えない (dump があれば 1)。
     panic が既知 (`docs/panic-acknowledged.tsv` にある) かどうかは verdict を変えず、理由に `known` として付けるだけ。
2. `scripts/combo/test-judge.ps1`: 非対話のテスト。実アプリは起動しない。
   - verdict の各行と、行どうしが重なる組み合わせ (成功の 3 条件 + 新しい panic、forced-watchdog + exit 1、
     timeout kill + dump、exit-record 無し + 0xC0000005 など) を偽の facts で確かめる
   - `Get-ComboRunFacts` を一時フォルダの偽の panic.log・exit-record.json・dump で確かめる
   - 失敗があれば exit 1、全部通れば exit 0

## 3. やらないこと

- 通常ビルド・`portable` だけのビルドの挙動を変えない。
- 終了処理そのもの (GPU teardown の固まり) を直そうとしない。証跡を残すだけ。
- `ui-smoke.ps1` の判定は今回変えない (S1 で共通化を検討する)。
- 実アプリの起動・Sandbox の操作はしない。

## 4. 確認

- `cargo fmt` (引数なし)
- `cargo check -p mimageviewer --bin mimageviewer-core --features portable,test-script`
- `cargo check -p mimageviewer --bin mimageviewer-core` (通常ビルドが壊れていないこと)
- 追加・変更した unit test: `cargo nextest run -p mimageviewer --lib --features test-script -E 'test(/test_script/)'`
  (feature 付きで nextest が通らない場合は、その理由を報告して `cargo test` の filter 付きで代える)
- `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\combo\test-judge.ps1`
- 新しい .ps1 が ASCII のみであること

主要な前提がコードと食い違っていたら、勝手に設計を変えずに報告する。区切りで止めず、上の確認まで終えてから
変更ファイル・テスト結果・残った懸念を報告する。コミットはしない (設計担当が検収後にコミットする)。
