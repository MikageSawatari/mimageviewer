# S1 夜間試験の実行・引き継ぎ

実装範囲は [S1 brief](nightly-s1-first-loop-brief.md)。設計の正本は
[夜間組み合わせ試験計画](nightly-combination-test-plan.md) §4.6・§5・§6.3・§12。
S0 キット、既存 Judge、製品コード、ui-smoke 本体は変更していない。
この実装の非対話検査は実アプリや Sandbox の実行結果には読み替えない。

## ファイルと配置

| ファイル | 役割 |
| --- | --- |
| `scripts/combo/stage-nightly-kit.ps1` | メイン PC で portable-test-script manifest と core hash を照合し、fixture を Python で生成してキットを作る。既存の出力先は上書きしない |
| `scripts/combo/Nightly.ps1` | キットの全ファイル照合、reparse 拒否、コピー、時間枠、WSB XML、VM 生存・wsb 停止、Windows 引数引用、heartbeat 期限判定、イベント回収、summary/report の共通関数。dot-source だけでは何も起動しない |
| `scripts/combo/combo-host.ps1` | サブ PC の 1 batch。キット選択、作業用コピー、Sandbox 起動と待機、結果回収と報告 |
| `scripts/combo/register-nightly-task.ps1` | 現在の利用者の Interactive タスクを毎日 01:05 に登録、解除、状態表示。自動昇格はしない |
| `scripts/combo/runner/combo-logon.ps1` | Sandbox の固定 path とキットを検査し、WER LocalDumps を設定。heartbeat を別 process で先に隠し起動し、runner を最小化起動 |
| `scripts/combo/runner/combo-runner.ps1` | ケース順序・期限・使い捨て領域を所有し、直接起動した process handle から終了値を取得して既存 Judge で判定。異常終了後は batch を打ち切る |
| `scripts/combo/runner/combo-heartbeat.ps1` | 隠し窓で 2 秒ごとの heartbeat、10 秒ごとのログ・evidence の写しを mapped out に保存。done.txt が無いまま共通の guest 期限に達すれば理由を記録し、guest を強制 shutdown |
| `scripts/combo/runner/Desktop.ps1` | ui-smoke の入力 desktop 検査と同じ比較を行い、取得できた値とエラーを保持 |
| `scripts/combo/test-nightly.ps1` | 偽の executable・結果フォルダによる非対話テスト。staging の Python fixture 生成まで確認 |

キットは `build/`、`runner/`、`cases/multi-window-stills/`、`scripts/`、`docs/`、
`build-repo-root.txt`、`combo-kit.marker`、`kit.json` を含む。
`kit.json` の schema は 1。作成 UTC、キットのソース commit と dirty の有無、ビルドの
`source_head`・`core_sha256`、ケース順序、相対パスと SHA-256 の一覧を保存する。
自己参照となる `kit.json` 自身を除く全ファイルを列挙し、改変・欠落・余分なファイルを拒否する。
署名や不正な作成者の認証を行う形式ではない。

## メイン PC でキットを作る

既存の `target\portable-smoke-package` が必要。通常版の executable は使えない。
リポジトリルートで以下を実行する。この手順はアプリを起動しない。
Package・BuildRepoRoot を省いた場合は、PowerShell 5.1 の `-File` 起動でも本体でスクリプトの位置から解決する。

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\combo\stage-nightly-kit.ps1 -Destination C:\miv-sandbox\nightly-kit
```

`build-repo-root.txt` はビルド時の `CARGO_MANIFEST_DIR` でなければならない。
既定はこのスクリプトを置いた worktree の絶対パス。
**別の場所で作った package を持ってきた場合**は、元のビルド場所を明示する。
既存の build manifest はこのパスを持たないので、スクリプトからの自動確認はできない。

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\combo\stage-nightly-kit.ps1 -Destination C:\miv-sandbox\nightly-kit -BuildRepoRoot G:\home\mimageviewer-nightly
```

出力先が既にある場合は、新しい名前を指定する。コピー失敗等で残った未完成のキットは
drop へ渡さない。build を更新していなくても、キットのソース commit とビルド commit は
別々に記録される。キット作成はコミット済みソースから行い、`source_dirty=false` を確認する。

## サブ PC で昼間にコピー → 1 回実行 → タスク登録

以下は **サブ PC 担当が利用者に実行時間を確認してから**行う。
エージェントはこの実装作業で Sandbox の起動もタスク登録も行わない。

最初にサブ PC の PowerShell で CLI の有無と一覧の結果を記録する。この 2 コマンドは Sandbox を起動しない。

```powershell
New-Item -ItemType Directory -Path C:\miv-combo -Force | Out-Null
Get-Command wsb -ErrorAction Continue 2>&1 | Out-String | Set-Content -LiteralPath C:\miv-combo\wsb-preflight.txt -Encoding UTF8
if (Get-Command wsb -CommandType Application -ErrorAction SilentlyContinue) {
    wsb list 2>&1 | Out-String | Add-Content -LiteralPath C:\miv-combo\wsb-preflight.txt -Encoding UTF8
    "wsb list exit=$LASTEXITCODE" | Add-Content -LiteralPath C:\miv-combo\wsb-preflight.txt -Encoding UTF8
} else {
    'wsb is unavailable on this OS; host-side VM stop cannot be requested.' | Add-Content -LiteralPath C:\miv-combo\wsb-preflight.txt -Encoding UTF8
}
```

`wsb` の `list` / `stop --id` は [Microsoft の CLI リファレンス](https://learn.microsoft.com/en-us/windows/security/application-security/application-isolation/windows-sandbox/windows-sandbox-cli)を参照。
CLI が無い OS でも、その事実を結果とともに設計担当へ渡す。別の VM 停止方法へ自動的に切り替えない。

1. 完成した `C:\miv-sandbox\nightly-kit` フォルダを、サブ PC の
   `C:\miv-combo\drop\nightly-kit-20261108` へコピーする。ネットワーク共有は不要で、
   了承済みの手動転送でよい。コピー中にタスクを動かさない。
   今後共有を作る場合も `C:\miv-combo\drop` と `results` の配置を維持する。
2. サブ PC の PowerShell で、同じキットのホスト用スクリプトを固定の場所へ置く。
   将来更新するときも、ホストが停止している昼間にこの 3 ファイルを同時に更新する。

   ```powershell
   $kit = 'C:\miv-combo\drop\nightly-kit-20261108'
   New-Item -ItemType Directory -Path C:\miv-combo\host -Force | Out-Null
   foreach ($name in @('Nightly.ps1', 'combo-host.ps1', 'register-nightly-task.ps1')) {
       Copy-Item -LiteralPath (Join-Path $kit "scripts\combo\$name") -Destination C:\miv-combo\host -Force
   }
   Set-Location C:\miv-combo\host
   powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\combo-host.ps1 -RunNow
   $LASTEXITCODE
   $stamp = (Get-Content -LiteralPath C:\miv-combo\results\latest.txt).Trim()
   Get-Content -LiteralPath "C:\miv-combo\results\$stamp\report.txt" -Encoding UTF8
   ```

   `-RunNow` は時間枠の検査だけを省く。batch 上限 30 分、各試行 180 秒、
   hash・reparse・Sandbox busy・guest desktop の検査はそのまま。
   batch 期限は開始 + BatchMinutes とし、時間枠の終わりから後始末予算を差し引く制限は適用しない。
   既存の Sandbox は先に利用者が閉じる。ホストは busy の Sandbox を止めない。
3. 一周した結果を確認してから、同じサブ PC の利用者で登録する。

   ```powershell
   powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\register-nightly-task.ps1 -Action Register
   powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\register-nightly-task.ps1 -Action Status
   ```

   毎日 01:05、ログオン中のみ、同時実行 IgnoreNew。既定の時間枠は 01:00〜07:00、
   タスクの上限は起動時刻から枠の終わりまで (既定 5 時間 55 分)。電源プラン・wake・自動ログオン・共有・firewall は変更しない。
   タスクの引数は Windows の引用規則で 1 引数ずつ引用する。`-Root C:\miv-combo\` のような末尾の `\` も保持する。
   権限不足なら説明して停止するので、必要な場合だけ利用者自身が管理者 PowerShell で再実行する。
   解除は以下。

   ```powershell
   powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\register-nightly-task.ps1 -Action Unregister
   ```

ロック中・RDP 切断中の成立は未確認のまま。最初の夜間結果の
`summary.json` の `trials[].desktop_preflight` と `guest/machine.txt` を確認する。
desktop が不一致・取得不可なら、その試行を Environment とし、アプリは起動しない。
試行中の desktop 切替を修復・再試行する仕組みは持たない。

## 結果の読み方

`drop` の直下にある `kit.json` を持つディレクトリのうち、最終更新 UTC が最新のものを選ぶ
(同時刻は名前の降順)。最新のキットが不正なら終了し、古いものへ戻さない。
検証後は `work/<stamp>-Disable-<id>/in` へコピーして再検証し、このコピーだけを read-only map する。
出力は同じ作業フォルダの `out`。入力と出力以外を map せず、Networking・Clipboard・vGPU は Disable、
メモリは 8192 MB 固定。

`results/latest.txt` が最新の stamp を指す。
`results/<stamp>/report.txt` は短い人向け報告、`summary.json` はホストが確定した batch の結果。
元の runner 出力は `guest/summary.json` を含む `guest/` に保持し、ホストの結果で書き換えない。
`guest/trials/<番号>-multi-window-stills/` に data・evidence・dump・実行時の fixture と設定が入る。
`exit_record`、原の `exit_code`、exit-record と dump の数、desktop 観測値、machine.txt の内容を
summary に記録する。ホストのイベントは `host-events.txt`、終了要求は summary の `cleanup` に保存。
異常が VM 自体の停止なら `SANDBOX GONE`、WER id 1001 に ContainerCrashDump があれば
`GUEST KERNEL CRASH` と出し、mIV の process crash とは区別する。

通常の夜間実行は、時間枠に batch の上限と固定 5 分の後始末予算が両方入る場合だけ始める。
batch 期限は `min(開始 + BatchMinutes, 時間枠の終わり - 5 分)`。
5 分には、90 秒の待機、wsb stop、回収を含む。既定の枠では 06:25 が 30 分 batch の最終受付。
01:05 の起動では BatchMinutes=350 が上限で、354 は予算不足のため開始しない。
タスクの実行時間上限は時間枠の終わりのままにする。

ホストは guest 期限 `GuestDeadlineUtc = batch 期限 - 60 秒` を .wsb から LogonCommand に渡す。
LogonCommand は同じ値を runner と heartbeat の両方に渡す。
runner はこの guest 期限までに case timeout + 45 秒の回収余裕が入る場合だけ試行を受け付け、
準備後の起動直前にも同じ条件を確認する。heartbeat は runner より先に別 process で起動し、
done.txt が無いままこの guest 期限に達すれば、理由を `heartbeat.txt` に書いて
`shutdown.exe /s /t 0 /f` を 1 回実行する。guest 内でさらに 60 秒を差し引くことはない。
batch と guest の期限は `host-config.json` に記録する。

VM の生存に使うのは `vmmemWindowsSandbox` のみ。done.txt が無いまま VM が消えた場合は、
heartbeat に `GUEST DEADLINE SHUTDOWN` があれば、batch 期限の前後を問わず `batch-timeout` とし、
summary と report の理由に `guest self-shutdown at guest deadline` を出す。
この記録が無ければ `sandbox-gone`。起動後 120 秒以内に VM が一度も観測されなかった場合も、
自己停止記録が無ければ `sandbox-gone` とする。猶予待機中に消えた場合も同じ分類を使う。

ホストは `Get-Command wsb.exe` で CLI を探し、起動前の `wsb list` を記録する。
今回の guest が mapped out へ最初に書く `logon.txt` をホストが観測した時点で、
再び `wsb list` を 1 回取得する。起動前には無かった ID がちょうど 1 個ある場合だけ、
この batch の所有する ID として保存する。VM が見えるだけでは ID を確定しない。
以前の stopped ID は選ばず、ゼロ・複数・一覧取得失敗なら ID 不明として記録する。
印が出ない場合も所有未確認のままにし、他の手動起動を停止対象にしない。生の出力・終了値・選んだ ID は
`sandbox-control.json` と `summary.json` の cleanup に保存する。
所有を確認した時点で、同じ Windows session の `WindowsSandbox`・`WindowsSandboxClient`・
`WindowsSandboxRemoteSession` の PID と StartTime (UTC) も記録する。

batch-timeout では guest 自己停止のため、期限から最大 90 秒間だけ VM の消失を待つ。
その後、記録した ID がある場合だけ `wsb stop --id <id>` を 1 回実行する。
CLI 不在・ID 不明・stop 失敗は cleanup と report に明示し、別の VM 停止手段へ切り替えない。
**所有を確認できなかった batch は、wsb stop も窓の taskkill も行わない。**
所有を確認できた batch に限り、最後に記録した PID と StartTime が両方とも現在の process と
一致するものへ `taskkill /PID <pid> /F` で終了要求する。子 process へ広げる `/T` は付けない。
所有確認後に開かれた別の窓、PID 再利用による StartTime 不一致、StartTime 取得不能は終了せず、
`client-skipped` として理由を cleanup と report に出す。
これは残った窓・エラーダイアログの後始末であり、VM 停止の代用とはしない。
各要求の対象・終了値・出力を記録し、VM が残っていれば従来どおり報告する。
再起動・再試行・2 回目の待機はしない。実 VM とダイアログが片付くかはサブ PC の実機確認対象。

ホストの終了コード 0 は「判定済みの試行を含む batch が完了、または異常試行後に打ち切って結果を回収」。
試行が Failure・Crash・Environment でも、この条件なら 0。
時間枠外、予算不足、busy、bad-kit、VM 消失、timeout、runner 異常、回収失敗は非 0。
コピー失敗等はログと報告に残して停止し、作業フォルダは残す。古い結果の自動削除は行わない。

## 設計との対応・残る確認

- ui-smoke の fixture 生成器・rhai は元ファイルを使用し、7 項目の override を移した。
  入力 desktop の session・thread/input/foreground desktop・foreground PID/session の検査も移植した。
  失敗時の部分的な観測値と取得エラーも保存する。
- 設計 §5.1 はログオン条件を S0 のロック・切断確認後に決める記述だが、S1 brief の明示指定を優先し、
  未確認のまま Interactive を実装した。設計書は書き換えていない。
- 設計 §5.2 の ui-smoke との共通関数化は行わず、既存 ui-smoke を変えずに同じ preflight 条件を移植した。
  S1 用の共通処理は Nightly.ps1 にまとめた。S0 は引き続き既存ファイルのまま。
- 設計 §12 の「人の操作なしに一晩で結果が戻る」は、サブ PC の初回実行・タスク実行の観測待ち。
  実装と非対話テスト完了を、この受け入れ条件の達成とはしない。

## 非対話テスト

リポジトリルートで実行する。製品 build や実 UI 検査は不要。

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\combo\test-nightly.ps1
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\combo\test-judge.ps1
```

test-nightly は時間枠・日跨ぎ・残り予算、キット作成と全ファイル照合、WSB XML、desktop 条件、
偽結果の report/summary、代役を使ったホストの起動拒否・回収・終了コード、PS 5.1 parse と ASCII を検査する。
レビュー後の回帰として、heartbeat の自己停止境界、wsb による VM 停止と CLI 不在・ID 取得不能・
stop 失敗時の記録、一度だけの猶予待機、実際の PowerShell 子 process での引数の往復も検査する。
2 回目のレビュー後は、guest の印が無い手動起動との競合、印の遅延到着、guest 共通期限と受付の関係、
期限前後の自己停止の分類、後始末予算を含む BatchMinutes=354 の境界も検査する。
3 回目のレビュー後は、A の所有確認後に開かれた B の窓を閉じず A だけを閉じることと、
PID 再利用による StartTime 不一致を記録して taskkill を省くことも検査する。
既定引数の回帰では、別の作業ディレクトリからの `-File` 子 process で staging の既定値解決関数を確認し、
stage 本体も Package / BuildRepoRoot を省いて既存出力先の検査まで到達することを確認する。
register は HostScript を省いた Status のみを実行し、タスクは登録しない。
Judge の AckFile は別の配置へコピーして dot-source し、直接・入れ子スコープ・CommandInfo 経由の
3 通りで既定の acknowledgement 表を読めることを検査する。scripts/combo 全体の param 既定値も AST で監査する。
テストで作る text の `mimageviewer.exe` は起動しない。

2026-11-08 の Windows PowerShell 5.1 で `test-nightly.ps1` 178 件、
既存 `test-judge.ps1` 156 件を確認し、いずれも PASS。
製品起動・Sandbox 起動・タスク登録は行っていない。

同日の独立レビュー P1/P2 修正後は `test-nightly.ps1` 317 件、`test-judge.ps1` 156 件が PASS。
VM と wsb・taskkill は代役、heartbeat は純粋な判定関数で検証し、shutdown は実行していない。
Windows 引数の往復だけは実際の PowerShell 子 process で受信値を確認した。

独立レビュー 2 回目の 4 件を修正後は `test-nightly.ps1` 480 件、`test-judge.ps1` 156 件が PASS。
製品・Sandbox・タスク登録・shutdown は引き続き実行していない。

独立レビュー 3 回目の P2 修正後は `test-nightly.ps1` 547 件、`test-judge.ps1` 156 件が PASS。
所有確認後の別クライアント追加と PID 再利用は代役で検証し、実際の taskkill は実行していない。

PowerShell 5.1 の script param 既定値修正後は `test-nightly.ps1` 566 件、`test-judge.ps1` 161 件が PASS。
stage / register の位置依存の既定値は本体で解決する。Judge の関数 param の AckFile は、
上記 3 通りの呼び出しで定義元を参照すると確認できたため変更していない。
scripts/combo 全体で、これ以外の PSScriptRoot / MyInvocation を使う param 既定値は無い。
