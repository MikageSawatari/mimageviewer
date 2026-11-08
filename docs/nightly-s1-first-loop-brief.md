# S1 実装指示: 夜間試験の最小の一周

2026-11-08、設計担当 ClaudeCode Opus 5.5 → 実装担当 Codex GPT-6.1 Sol / high。
正本の設計は [nightly-combination-test-plan.md](nightly-combination-test-plan.md) (R3 ACCEPT、S0 の結果を記録済み)。
この指示は §12 の **S1** だけを扱う。作業ブランチ `nightly-s1a-exit-evidence` (worktree `G:\home\mimageviewer-nightly`)。
製品コード (`src/`) は変えない。変えたくなったら止めて設計担当へ返す。

## 1. 背景 (確認済みの事実)

- S0 (設計書 §12「S0 の結果」) で、サブ PC の Windows Sandbox (vGPU Disable) 内で試験用 portable ビルドが
  `--test-script` を完走し、exit 0/1/2・runner の timeout kill・`exit-record.json`・WER dump がホストへ戻ることを
  確かめた。S0 のキットは `scripts/combo/s0/` にあり、**そのまま残す** (記録として)。
- vGPU Enable は Sandbox の VM ごと止まる (§4.6)。**S1 は vGPU Disable 固定**。
- Sandbox 内の runner は昇格したまま動く (§5.2)。v1 はそれを受け入れる。
- 証跡ディレクトリはビルド時の `CARGO_MANIFEST_DIR` 直下の `target\ui-smoke-runs\<run>` (1 段) でなければ
  mIV が拒否する。ビルドが G: の worktree のときは Sandbox 内で `subst` して同じパスを作る (S0 の runner と同じ)。
- `scripts/ui-smoke.ps1` の `MultiWindowStills` (1203 行付近) が、この script の fixture と override の正本:
  - fixture: `python scripts/ui-smoke/generate_multi_window_stills_fixture.py <空のdir>` (`a-folder\` に PNG 3 枚と
    `mimageviewer.dat`、`z-zip\book.zip` と `mimageviewer.dat`)。中身はパスに依存しない。
  - override: `{"detached_viewer_open_images_in_window":true,"auto_fullscreen_image_folders":true,"default_spread_mode":"LtrCover","default_reading_flow":"Paged","singleton_spread_first_enabled":true,"singleton_spread_last_enabled":true,"sidecar_backup_enabled":true}`
  - 起動引数: `--perf-log --data-dir <data> --test-script <rhai> --test-evidence-dir <evidence> --settings-override <file> <fixture>`
  - data dir には `.disposable-smoke-data` の印 (`mimageviewer-disposable-smoke-v1;test-script=true`) が要る。
  - ui-smoke はこの scenario の起動前に入力 desktop の検査 (`Assert-UiSmokeInputDesktop`、1496 行) をしている
    (runner の session・thread desktop・input desktop・前面窓の desktop が一致するか)。runner にも同じ preflight を
    入れ、合わなければ mIV を起動せずにその試行を Environment とし、記録した値を `summary.json` に残す
    (ホストがロック中・RDP 切断中に Sandbox の中で何が見えるかの観測を兼ねる)。
- Sandbox には Python が無い。fixture は**メイン PC でキットを作るときに**生成して入れる。
- Q3 (手動の drop) と Q4 (サブ PC の共有) は了承済みだが、共有はまだ作られていない。S1 の受け渡しは
  「メイン PC でキットを作る → サブ PC 担当が昼間に `C:\miv-combo\drop\` へコピーする」とし、結果は
  `C:\miv-combo\results\` に置く。共有ができたら同じフォルダを共有するだけで済む配置にする。

## 2. 作るもの (すべて PowerShell 5.1、`.ps1` は ASCII のみ)

### 2.1 メイン PC: `scripts/combo/stage-nightly-kit.ps1`

- 入力: `target\portable-smoke-package` (manifest `.test-script-build.json` と hash を照合。S0 の stage と同じ)。
- 出力: 引数の出力先 (既定 `C:\miv-sandbox\nightly-kit`) に 1 つのキットのフォルダ。中身は
  `build\`、`runner\` (Sandbox 内で使う ps1 一式)、`cases\multi-window-stills\` (rhai・生成済み fixture・override)、
  Judge と panic の関数・`docs\panic-acknowledged.tsv`、`build-repo-root.txt`、`combo-kit.marker`、
  **`kit.json`** (schema・作成時刻・キットを作ったソースの commit・ビルドの `source_head` と `core_sha256`・
  キット内の全ファイルの相対パスと SHA-256)。
- 何も起動しない。fixture の生成に python を使うだけ。

### 2.2 サブ PC (ホスト): `scripts/combo/combo-host.ps1`

タスクスケジューラから起動される。人の操作は前提にしない。

1. **時間枠**: 既定 01:00〜07:00。枠の外なら起動しない (結果に `outside-window` を残して終わる)。昼間の確認用に
   `-RunNow` を設ける (枠の検査だけを飛ばす。サブ PC 担当が利用者に確認してから使う)。全体の期限は枠の終わり、
   batch の上限は引数 (既定 30 分) で、残りが上限より短ければ始めない。
2. **キットの検証**: `C:\miv-combo\drop\` の中で最も新しいキットを選び、`kit.json` の全 hash を照合する。
   合わなければ起動しない。照合したキットを batch 専用の作業フォルダ `C:\miv-combo\work\<stamp>\in` へコピーし、
   それを read-only で map する (drop を直接 map しない)。
3. **前提の検査**: 既に Sandbox が動いていたら (`vmmemWindowsSandbox`) 起動せず `sandbox-busy` で終わる。
4. `.wsb` を作って起動する: in は read-only、out (`work\<stamp>\out`) は書き込み可、Networking・
   ClipboardRedirection は Disable、vGPU Disable、MemoryInMB 8192、LogonCommand。
5. **待つ**: `out\done.txt` を待つ。VM の生存は `vmmemWindowsSandbox` だけで見る (エラーダイアログ中は窓の
   process が残るため、S0 で確認)。done 無しで VM が消えたら `sandbox-gone`、上限を超えたら `batch-timeout`。
   どちらの場合も Sandbox の process (`WindowsSandboxRemoteSession` などダイアログを含む) を止めて片付ける。
   止め方は確かめられる方法を 1 つ選び、何を止めたかを記録する。再試行はしない。
6. **回収**: out を `C:\miv-combo\results\<stamp>\` へコピーし、S0 の host と同じくホストのイベント
   (Application/System の警告以上と、WER id 1001 の Information) を `host-events.txt` に書く。
   WER の `ContainerCrashDump` があれば `GUEST KERNEL CRASH` として報告に出す。
7. **朝の報告**: `results\<stamp>\report.txt` (人が読む短い要約: 開始・終了時刻、キットとビルド、batch の結末、
   各試行の判定と理由、痕跡の場所) と `results\latest.txt` (最新の stamp)。
8. 終了コード: batch が最後まで動いて判定が付いたら 0 (試行の判定が Failure でも 0)。起動しなかった・
   batch が壊れた場合は 0 以外。タスクスケジューラの履歴で区別できるようにする。

### 2.3 サブ PC: `scripts/combo/register-nightly-task.ps1`

- 現在の利用者で、毎日 01:05 に `combo-host.ps1` を起動するタスクを登録する (登録・解除・状態表示を引数で)。
  ログオン条件は「ユーザーがログオンしているときのみ」(Interactive)。Sandbox は利用者のセッションで動くため。
  ロック中・RDP 切断中に動くかは S1 で観測する (S0 の未確認項目 1)。
- 同時実行は無視 (IgnoreNew)、実行時間の上限は時間枠に合わせる。電源の設定は変えない。
- 管理者権限が要るなら、その旨を出して止まる (勝手に昇格しない)。

### 2.4 Sandbox 内: `scripts/combo/runner/` (LogonCommand・heartbeat・runner)

S0 の `s0-logon.ps1` / `s0-heartbeat.ps1` / `s0-runner.ps1` をもとに作り直す。違い:

- runner の起動は、窓が前面を奪わないよう最小化で起動する (S0 で ok の終了間際に `cmd.exe` が前面になった)。
- ケースは `kit.json` に書かれた順に回す。S1 は `multi-window-stills` の 1 ケースだけ (期限は引数、既定 180 秒)。
  試行ごとに新しい data・evidence を作る。異常終了 (Crash・timeout kill・強制終了) の後はその batch の残りを
  やめる (§5.2)。
- 判定は `scripts/combo/Judge.ps1` (`Get-ComboRunFacts` / `Get-ComboVerdict`) をそのまま使う。
- `summary.json` に、試行ごとの判定・理由・exit code・exit-record・dump の数、batch の結末、vGPU の設定、
  `machine.txt` の内容 (OS の版・画面解像度・DPI・メモリ) を書く。
- Sandbox の外での起動拒否 (利用者名・キットの印・script の場所・reparse point) は S0 と同じ検査を残す。
- 最後に done.txt を書いて Sandbox を shutdown する。

### 2.5 共通部分

S0 と夜間の両方で使う関数 (`.wsb` の生成、Sandbox の生存の見方、ホストのイベントの書き出しなど) は
`scripts/combo/` に 1 か所にまとめてよい。ただし S0 のキットの挙動は変えない (S0 から使わなくてよい)。

## 3. テスト (非対話、エージェントが実行できるもの)

`scripts/combo/test-judge.ps1` と同じ形の非対話テストを足す (例 `scripts/combo/test-nightly.ps1`):

- 時間枠の判定 (枠の内・外・日付をまたぐ・残りが上限より短い)
- `kit.json` の照合 (正常・1 ファイル改変・ファイル欠落・余分なファイル)
- `.wsb` の XML の中身 (read-only の map、Networking/Clipboard/vGPU の Disable)
- `report.txt` と `summary.json` の生成 (偽の結果フォルダから: Success・Failure・sandbox-gone・batch-timeout・
  outside-window・sandbox-busy)
- 既存の `test-judge.ps1` も通ること

**mIV・Windows Sandbox・タスクスケジューラの登録はテストで起動しない** (製品バイナリの起動はエージェントに
許されていない。Sandbox の実行はサブ PC 担当が行う)。

## 4. 方針

- まれな失敗 (ディスクフル・コピー失敗など) は割り切る: ログと報告に残して止まる。再試行・多段の回復は作らない。
- 状態を増やさない: 1 晩 1 batch、Sandbox は 1 つ、異常の後はやめる。
- 設計書 §5・§12 の S1 の記述と実装が食い違ったら、設計書を直すのではなく報告に書く (設計担当が判断する)。
- コミットは区切りごとに `git commit -- <自分のパス>` で行ってよい。`cargo fmt` が要る変更は無い想定。

## 5. 報告に含めること

作ったファイルと役割、テストの結果 (コマンドと件数)、ui-smoke の追加検査を移したか、設計書と食い違った点、
サブ PC で実行するときの手順 (キットのコピー → `-RunNow` で 1 回 → タスク登録) をそのまま渡せる形で。
