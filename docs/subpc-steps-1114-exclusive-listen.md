# サブ PC 確認依頼: WASAPI 排他の音を、直す前と後で聞き比べる (§1.1114、2026-12-17 下書き)

承認・許可の前は subpc-test-brief.md の「承認と許可を待つとき」を守る。許可が要りそうなコマンドは、mIV のデスクトップへ移る前に済ませる。

> **統括へ (送る前に埋める):** `<<…>>` の箇所を埋める。「後」のビルドの置き場所
> (`\\tsclient\C\home\mimageviewer-subpc\v640-1114-listen\app-after`)、その `COMMIT.txt` の 1 行目と core の SHA-256。
> 「前」は前回の確認で使ったビルド (`C:\miv-subpc-test\app`、master @ 33be1d9d4) をそのまま使う。サブ PC に残っていなければ、
> 前回の置き場所 `\\tsclient\C\home\mimageviewer-subpc\v640-1114\app` から写し直す。
> **聞くのは利用者です。** 利用者がサブ PC の近くで、RME Babyface Pro の出力 (ヘッドホンかスピーカー) を聞ける時間に送る。

メイン PC の §1.1114 担当からの依頼です。前回の確認で、RME Babyface Pro を WASAPI 排他で鳴らすと、再生の位置が実時間の約 0.86 倍で
進みました (ログ)。mIV が機器へ渡す音の量が足りず、音が途切れて聞こえている見込みです。この直しを入れたビルド (「後」) と、
前回のビルド (「前」) で、同じ音を聞き比べます。

- **音を聞くのは利用者です。** サブ PC の Claude は操作と記録を行い、利用者が聞いた結果を利用者の言葉のまま記録します。
- 所要は約 30 分です (利用者が聞く時間は、そのうち約 10 分)。

## 守ること

- この依頼文は `\\tsclient` から直接読まず、1 の `Copy-Item` で `C:` へ写してから読んでください。
- `subpc-test-brief.md` の決まりを守ってください。指定のビルドは、使い捨ての `--data-dir` を付けてだけ起動します。mIV と Claude アプリは別の仮想デスクトップに置き、承認を待つときの手順も守ります。インストール版の mIV と `%APPDATA%\mimageviewer` は使いません。
- `--data-dir` は「前」が `C:\miv-test-v5\v640\r1114l\data-before`、「後」が `C:\miv-test-v5\v640\r1114l\data-after` です。書き込んでよい場所は `C:\miv-test-v5\v640\r1114l\` の中だけです。
- **キー入力は、送る前に写真で対象の窓が前面にあることを確かめてください。** 送ってよいキーは `Space` だけです (一時停止と再生)。ほかの操作はクリックで行います。Backspace・Delete・Esc・Enter は送らないでください。
- 確認の画面が出たら、Enter で確定しないでください。写真に撮ってから、ボタンをクリックするか、止めて報告してください。
- 画面操作の許可が断られた試験対象は、自作のマウス操作で操作してよい (2026-12-15 利用者決定)。対象は、この依頼で起動した mIV の窓だけです。
- **RME の設定・TotalMix・Windows のサウンドの設定は変えません** (見るだけ)。RME は前回の後の状態 (44100 Hz、Internal、1024 Samples) のままで聞きます。
- ASIO と ASIO4ALL は使いません。ReleaseChecks は回しません。
- 報告では、利用者が聞いたこと (利用者の言葉)、Claude が見たこと、ログから読んだことを分けて書いてください。

### 排他で機器を握っている間の注意 (承認の音)

mIV が排他で Babyface を握っている間は、ほかのアプリの音がその機器から出ません。承認の手順の音が Babyface から鳴る設定なら、利用者に聞こえません。
画面操作の承認は 1 の終わりに全部まとめてもらい、途中で新しい承認が要るときは、先に mIV の窓を閉じてください。

## 0. 最初に返してほしいこと

この依頼を受けられる状態で、利用者がサブ PC の近くで聞ける状態なら、「受け取りました」を返して 1 へ進んでください。

## 1. 準備 (Claude のデスクトップで行う)

前回の mIV が残っていないことを先に確かめてください (`Get-Process mimageviewer-core -ErrorAction SilentlyContinue`)。

```powershell
$src = '\\tsclient\C\home\mimageviewer-subpc\v640-1114-listen'
New-Item -ItemType Directory -Force C:\miv-test-v5\v640\r1114l\results | Out-Null
Copy-Item "$src\subpc-steps-1114-exclusive-listen.md" C:\miv-test-v5\v640\r1114l\brief.md -Force
robocopy "$src\app-after" C:\miv-subpc-test\app-after /MIR /R:1 /W:1
Get-Content C:\miv-subpc-test\app\COMMIT.txt -TotalCount 1
Get-Content C:\miv-subpc-test\app-after\COMMIT.txt -TotalCount 1
(Get-FileHash C:\miv-subpc-test\app-after\mimageviewer-core.exe -Algorithm SHA256).Hash
Get-ChildItem C:\miv-test-v5\v640\r1114\media | Select-Object Name, Length
```

- 「前」の `COMMIT.txt` の 1 行目が `master @ 33be1d9d4` で始まること、「後」が `<<後の COMMIT.txt の 1 行目>>`、SHA-256 が `<<後の core の SHA-256>>` であることを確かめてください。違えば止めて報告してください。
- 試験の音と動画は前回の `C:\miv-test-v5\v640\r1114\media\` を使います (`tone-44100.flac`・`video-tone.mp4`)。無ければ止めて報告してください。
- RME の Fireface USB Settings を開いて写真に撮り (`before-rme.png`)、Sample Rate が 44100 Hz であることを確かめてください (変えません)。
- 画面操作の承認を、ここで全部まとめてもらってください。

## 2. 「前」で聞く (所要 約 10 分)

1. mIV のデスクトップへ移ったことを確かめてから、「前」を起動します。

   ```powershell
   $p = Start-Process -PassThru -FilePath C:\miv-subpc-test\app\mimageviewer-core.exe -ArgumentList 'C:\miv-test-v5\v640\r1114\media','--data-dir','C:\miv-test-v5\v640\r1114l\data-before'
   $p.Id
   ```

   「設定」のメニュー →「環境設定…」の検索欄に `性能ログ` と入れ、「性能ログを記録する (次回起動から有効)」をオンにして OK を押します (この `data-before` では初めてなので要ります)。

2. 環境設定の検索欄に `音声の出力` と入れて開く「音声の出力」の段で、「WASAPI 排他」、出力機器「スピーカー (RME Babyface Pro)」、サンプルレート「機器の既定」を選んで OK を押し、mIV の窓を閉じ、同じコマンドで起動し直します (性能ログとサンプルレートは次の起動から効くため)。
3. 一覧の `tone-44100.flac` のサムネイルをダブルクリックで開きます。状態行が「出力: WASAPI 排他 / スピーカー (RME Babyface Pro) / 44.1 kHz …」であることを写真に撮ります (`before-1-output.png`)。
4. **利用者に 20 秒ほど聞いてもらいます。** 聞いてほしいこと: 1 kHz の連続した「ピー」という音が、なめらかに続くか。途切れ・プツプツ・ジリジリ・ブザーのような濁りがあるか。利用者の言葉をそのまま記録してください。
5. 同時に、mIV の再生の位置を 0:00 から写真で 2 回撮ります (再生を始めた直後と、ストップウォッチ等で実時間 30 秒たった時点)。`before-2-pos-a.png`・`before-2-pos-b.png`。撮った時刻 (実時間) も書いてください。
6. 「Windows の共有」に切り替えて OK を押し (方式は次に開くメディアから効く)、`tone-44100.flac` を開き直し、同じく 20 秒聞いてもらいます。状態行の写真 `before-3-shared.png`。排他のときとの違いを利用者の言葉で記録します。
7. 余裕があれば `video-tone.mp4` を排他で開き (環境設定を「WASAPI 排他」に戻して開き直す)、映像の動きと 440 Hz の音を 20 秒見て聞いてもらいます (映像が遅く見えるか、音が途切れるか)。
8. mIV の窓を閉じ、`C:\miv-test-v5\v640\r1114l\data-before\logs\perf_events.jsonl` を `results\perf-before.jsonl` に、同じ所の `mimageviewer.log` を `results\miv-log-before.log` に写します。

## 3. 「後」で聞く (所要 約 10 分)

2 と同じ手順を、「後」のビルドと `data-after` で行います。写真とログの名前は `before-` を `after-` に替えてください。

```powershell
$p = Start-Process -PassThru -FilePath C:\miv-subpc-test\app-after\mimageviewer-core.exe -ArgumentList 'C:\miv-test-v5\v640\r1114\media','--data-dir','C:\miv-test-v5\v640\r1114l\data-after'
$p.Id
```

- 4 で、利用者に「前」と比べてどうか (なめらか・同じ・悪い) も聞いてください。
- 6 の共有は、「後」でも「前」と同じに聞こえるはずです (共有の経路は変えていません)。

## 4. 元に戻す

- mIV が残っていないこと (`Get-Process mimageviewer-core` が何も出さない)。
- RME の設定を写真に撮り (`after-rme.png`)、1 の `before-rme.png` と同じであること (変えていないはず)。

## 5. 報告

`C:\miv-test-v5\v640\r1114l\results\report-1114-listen.md` に、2・3 の結果を並べて書き、写真とログを同じフォルダへ置いてください。共有フォルダに写せる場合は `\\tsclient\C\home\mimageviewer-subpc\v640-1114-listen\results\` へ写してください。

- 利用者が聞いたこと (前・後・共有、利用者の言葉のまま)。
- 位置の進み (写真の 2 点と実時間)。
- 状態行の写真。
- 確かめていないこと。
