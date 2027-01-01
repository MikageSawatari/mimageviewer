# サブ PC での確認手順: パート別の音量 (§1.1406)

設計は [stem-separation-1406-plan.md](stem-separation-1406-plan.md)。共通の決まりは [subpc-test-brief.md](subpc-test-brief.md)。依頼は統括が出し、exe とデータフォルダの場所、行う部を指定する。
第 1 部 = モデルの取得、第 2 部 = 「歌だけ」で実際に分けて鳴らす、第 3 部 = 「4 パート」と、分け方の切り替え、第 4 部 = 練習のページの写真、第 5 部 = master を取り込んだ版の短い通し (音を出さない)。音は自作の物だけを使い、利用者の曲は渡さない。

## 決まり (この確認だけの物)

- 「4 パート」のモデルは 2027-01-01 に公開した。第 1 部〜第 4 部は、その前の版の手順で、4 パートは画面から取らずに一式の中の物を置いている。
- 取得は mIV の画面から行う。ブラウザやコマンドで取りに行かない。mIV の取得の画面から決まった取得先で取るのは、利用者の許可が済んでいる。
- データフォルダは空の使い捨ての物を使い、`--data-dir` で渡す。
- **mIV を閉じるたびに、起動し直す前に記録を写す。** 起動すると前の記録は `mimageviewer.log.prev` へ移り、その前の回の分は消える。回ごとに `logs-1`・`logs-2` と分ける。
  ```powershell
  Copy-Item "$w\data\logs" "$w\results\logs-1" -Recurse
  ```
- 取得は約 0.46 GB。途中のデータと合わせて、データフォルダのドライブに 2 GB 以上空けておく。

## 第 1 部: 「歌だけ」のモデルを、公開した場所から取る

1. mIV を起動し、「環境設定」を開いて、左の「拡張と診断」から「パート別の音量の追加モデル」を開く。写真を撮る。
   - 期待: 「歌だけの追加モデル」と「4 パートの追加モデル」が並び、どちらも「未導入です」。この PC の GPU メモリで使えない物には理由が出て、「ダウンロード」が押せない (歌だけは 4 GB 以上、4 パートは 16 GB 以上の製品)。
   - この PC で「歌だけ」が押せなければ、理由の文を記録して、ここで止めて報告する。
2. 「歌だけ」の「ダウンロード」を押す。確認の画面の写真を撮り、「今はしない」を押す。
   - 期待: 取得するもの・大きさ・GPU メモリ・時間・ライセンス・取得元・保存先が出る。データフォルダの `addons\stem-vocal` に、モデルのファイルができていない。
3. もう一度「ダウンロード」→ 確認の画面の「ダウンロード」を押す。取得中に「キャンセル」を押す。
   - 期待: 「ダウンロードをキャンセルしました。次回は続きから取得できます。」と出る。速くて間に合わなければ「間に合わなかった」と書く。
4. 環境設定に未適用の変更が無いことを確かめ、もう一度取得を始める。取得中に、環境設定が前にある状態で Esc を 1 回送る (試験用の mIV の窓だけに送るスクリプトを使う)。
   - 期待: 環境設定だけが閉じ、取得の画面は残り、取得が続く。
5. 取得が終わるまで待つ。始めと終わりの時刻を記録し、終わりの画面の写真を撮る。
   - 期待: 「モデルを導入しました。」と出る。環境設定のページでは「導入済みです」になる。
6. 取れたファイルを調べて記録する。
   ```powershell
   Get-ChildItem -Recurse -File <データフォルダ>\addons\stem-vocal | ForEach-Object { '{0} {1} {2}' -f $_.FullName, $_.Length, (Get-FileHash $_.FullName).Hash.ToLower() }
   ```
   - 期待: `mel_band_roformer_vocals_fp16.onnx` が 459,887,393 バイトで、SHA-256 が `c765251826d2e0d9ffd5d68c1940b4c126c4142d678593b03ba74b752da6bf56`。`LICENSE` と `NOTICE` もある。
7. mIV を閉じ、同じデータフォルダで起動し直して、同じページを開く。
   - 期待: 「導入済みです」のまま。「ダウンロード」は押せない。
8. 「削除」→「削除する」を押す。
   - 期待: 「未導入です」に戻り、モデルのファイルが無くなる。残ったファイルとフォルダがあれば、名前を記録する (消さない)。
9. 「設定」のメニューから「分けた音のキャッシュ管理」を開いて閉じる。
   - 期待: 曲が 1 つも無い一覧が出る。データフォルダに `stem_cache` と `stem_cache.db` ができていない。

## 第 2 部: 「歌だけ」で実際に分けて鳴らす (約 45 分)

本物のモデルを製品の中で動かすのは、これが初めて。**目的は、分け始めてから鳴るまでが最後まで通るかと、止まる・落ちる・音がずれる物を見つけること。** 声の消え方の良し悪しは見ない (試験の曲は合成の音で、歌らしい声がほとんど入っていない)。

一式は `\\tsclient\C\home\mimageviewer-subpc\stem-1406g` の `app`・`media`・`tools`。作業フォルダは `C:\miv-test-v5\stem-1406g`。

**音の大きさは道具で測る。** `tools\peak.ps1 -Seconds 5` が、既定の再生機器に出ている音の大きさ (dB) を 5 秒読む。録音はせず、設定も変えない。ほかのアプリの音が混ざるので、音の出るアプリを閉じておく。この文書で「測る」と書いた所は、`再生中・5 秒` の 1 行を結果へ写す。

### 2.0 準備 (Claude のデスクトップで。1 つでも失敗したら止めて報告)

1. 音が鳴ることを利用者へ知らせ、返事を待つ。伝える文:「サブ PC から、小さめの試験用の音楽が、とぎれとぎれに 45 分ほど鳴ります。サブ PC の mIV と、音の出るアプリ・録音や通話のアプリを閉じてください。始めてよいですか」
2. 写して、確かめて、起動する。
   ```powershell
   $s = '\\tsclient\C\home\mimageviewer-subpc\stem-1406g'; $w = 'C:\miv-test-v5\stem-1406g'
   if (Get-Process mimageviewer,mimageviewer-core,mimageviewer-remote -ErrorAction SilentlyContinue) { throw 'mIV is running. Ask the user to close it.' }
   if (Test-Path -LiteralPath $w) { throw 'stem-1406g already exists. Report.' }
   New-Item -ItemType Directory -Force "$w\results","$w\data" | Out-Null
   foreach ($d in 'tools','app','media') { robocopy "$s\$d" "$w\$d" /E /R:1 /W:1 /NFL /NDL }
   & "$w\tools\check-app.ps1" -App "$w\app"; Get-Content "$w\app\COMMIT.txt"
   $p = Start-Process -PassThru "$w\app\mimageviewer-core.exe" -ArgumentList '--data-dir',"$w\data","$w\media"; $p.Id
   ```
3. 音量ノーマライズ (下のバーの `Norm`) はオフのままにする。mIV の音量は 0 dB のまま。

### 2.1 モデルが無い時、オフの時

1. `01-song-a.flac` を開いて再生し、測る (**この値を「もとの大きさ」とする**)。
2. 下のバーの `Part` を押す。写真を撮る。
   - 期待: 小窓が開き、「使うには、どちらかの追加モデルが必要です」と出る。オンにならない。音は途切れずに鳴り続ける。
3. 曲を閉じ、環境設定の「パート別の音量の追加モデル」から「歌だけ」を取得する (第 1 部の 3 と 5。取り消しなどの細かい確認はしない)。

### 2.2 分けて、鳴らす

1. `01-song-a.flac` を開き、30 秒の所から再生する。`Part` を押し、**押した時刻**を記録して、すぐ写真を撮る。
   - 期待: 再生が止まり、「パートに分けています…」の板が出る。進み (%) と × が見える。5 秒を過ぎると残りの秒が出る。音は鳴らない。
2. 板が消えた時刻を記録する。写真を撮り、測る。
   - 期待: **30 秒の付近の続きから**自分で再生が始まる。小窓に「この曲: 準備済み」と出て、つまみが黄色。大きさは「もとの大きさ」とほぼ同じ (±1 dB)。
3. 「歌以外」を 0% にして測る。100% に戻して、「歌」を 0% にして測る。両方を 0% にして測る。
   - 期待: 「歌以外」0% で大きく下がる (この曲は、ほとんどが歌以外に入る)。「歌」0% ではほぼ変わらない。両方 0% で無音 (`silent` が 100% に近い)。どのつまみでも、曲は止まらず、位置も飛ばない。
4. 「100% に戻す」を押して測る。
   - 期待: 2 つとも 100% になり、大きさが戻る。
5. `Part` をもう一度押して小窓を閉じ、また押して開く。小窓のチェックを外して測り、チェックを入れて測る。
   - 期待: 閉じるだけではオフにならない。オフでも、もう一度オンにした時も、大きさは同じ。**オンにし直した時は、板がほとんど出ずに続きから鳴る** (分けた物が残っているため)。
6. 「歌以外」を 0% にしたまま、曲の中の 5 か所へ続けてシークし、そのつど測る。
   - 期待: どこでも小さいまま。シークの直後に、もとの大きさの音が一瞬でも鳴ったら書く (`max` の値で分かる)。

### 2.3 次の曲・取り消し

1. 「歌以外」0%、オンのまま、次の曲 (`02-song-b.flac`) へ移る。
   - 期待: 鳴る前に板が出て、終わると**曲の頭から**鳴る。測ると小さい。
2. 前の曲へ戻る。
   - 期待: 板がほとんど出ずに鳴る。
3. `03-song-c.flac` へ移り、板が出たらすぐ × を押す。写真を撮り、測る。
   - 期待: もとの音で再生が始まる。小窓に「準備を中止: もとの音のまま」と「準備する」。つまみは灰色。
4. 「準備する」を押す。
   - 期待: 板が出て、終わると止めた所の続きから鳴り、測ると小さい。
5. `04-long-11min.flac` を開く。
   - 期待: 板は出ず、もとの音ですぐ鳴る。小窓に「10 分より長い曲: もとの音のまま」と「準備する」。
6. 「準備する」を押し、終わるまでの時間を記録する。

### 2.4 動画

1. `05-video.mp4` を開いて再生する。オンのままなら、板が出てから始まる。
   - 期待: 分けている間、映像も止まる。終わると映像と音が一緒に始まる。測ると小さい。
2. `Part` の小窓を出した写真を撮る。`Part` と `Norm` のボタンを、1 回ずつ**右クリック**する。
   - 期待: `Part` も `Norm` もオン・オフが変わらない。画面の右クリックメニューが 1 つ開くだけ (Esc で閉じる)。
   - 小窓の「パート別の音量」のチェックを外すとオフになり、もとの大きさで鳴る。`Part` を押すと、オンになって小窓が開く。
3. 上のバーのボタンで、全画面表示とウィンドウ内表示を切り替え、両方で `Part` と小窓が出るか、つまみが動くかを見る。
4. `06-video-no-audio.mp4` を開く。
   - 期待: ふつうに再生される。板は出ない。小窓に「この動画: 音声がありません」。

### 2.5 遅い速さと繰り返し

`01-song-a.flac`、オン、「歌以外」0% で行う。

1. 再生速度を 0.5 倍、0.75 倍にして、それぞれ測る。
   - 期待: 小さいまま。止まったり、とぎれたりしない。
2. 0.5 倍のまま A-B リピートを約 4 秒の幅で決め、10 回くり返す間に `peak.ps1 -Seconds 40` で測る。
   - 期待: 小さいまま。**B から A へ戻る所で、もとの大きさの音が漏れない** (`max` で分かる)。
3. 速度を 1 倍に戻し、A-B を外し、曲のループをオンにして、終わりの 5 秒前から頭へ戻るまでを測る。
   - 期待: 頭に戻っても小さいまま。

### 2.6 閉じて開き直す

1. 「歌」80%、「歌以外」35%、オンのまま mIV を閉じて、同じ引数で起動し直し、`02-song-b.flac` を開く。
   - 期待: `Part` がオンの色。板がほとんど出ずに鳴り、小窓のつまみは 80% と 35%。
2. 「設定」のメニューの「分けた音のキャッシュ管理」を開き、写真を撮る。
   - 期待: 分け終わった曲が並び、合計の大きさが出る。
3. mIV を閉じ、記録を写す。
   ```powershell
   $s = '\\tsclient\C\home\mimageviewer-subpc\stem-1406g'; $w = 'C:\miv-test-v5\stem-1406g'
   Copy-Item "$w\data\logs" "$w\results\logs-last" -Recurse
   Get-ChildItem -Recurse -File "$w\results" -Filter 'mimageviewer.log*' | Select-String -Pattern '\[stem|stem worker|panic|DirectML|device lost' | ForEach-Object { '{0}: {1}' -f $_.Path, $_.Line } | Out-File "$w\results\stem-lines.txt" -Encoding utf8
   Get-ChildItem -Recurse -File "$w\data\stem_cache" | ForEach-Object { '{0} {1}' -f $_.Name, $_.Length } | Out-File "$w\results\cache-files.txt" -Encoding utf8
   robocopy "$w\results" "$s\results" /E /R:1 /W:1 /NFL /NDL
   ```

### 第 2 部で報告すること

- 分けるのにかかった時間の表: 曲ごとに、曲の長さと、押してから鳴るまでの秒。
- 測った値を全部、手順の番号と一緒に。
- 期待と違った所を先に。**落ちた・固まった・音が出なくなった・位置がずれた時は、その場で止めて報告する** (続けて試さない)。作業フォルダは消さない。

## 第 3 部: 「4 パート」と、分け方の切り替え (約 45 分、GPU メモリ 16 GB の PC だけ)

本物の 4 パートのモデルを製品の中で動かすのは、これが初めて。第 2 部と同じ見方・同じ道具で行う。始める前の音の知らせと、mIV に文字やキーを送らない決まりも同じ。
一式は `\\tsclient\C\home\mimageviewer-subpc\stem-1406h`。作業フォルダは `C:\miv-test-v5\stem-1406h`。

### 3.0 準備 (Claude のデスクトップで。1 つでも失敗したら止めて報告)

1. 音が鳴ることを利用者へ知らせ、返事を待つ (2.0 の 1 の文)。
2. 写して、確かめて、4 パートのモデルを置く。**このモデルは (第 3 部を行った時は) 公開していないので、画面からは取れない。一式の中の物を、mIV が取得した時と同じ形で置く。**
   ```powershell
   $s = '\\tsclient\C\home\mimageviewer-subpc\stem-1406h'; $w = 'C:\miv-test-v5\stem-1406h'
   if (Get-Process mimageviewer,mimageviewer-core,mimageviewer-remote -ErrorAction SilentlyContinue) { throw 'mIV is running. Ask the user to close it.' }
   if (Test-Path -LiteralPath $w) { throw 'stem-1406h already exists. Report.' }
   New-Item -ItemType Directory -Force "$w\results","$w\data" | Out-Null
   foreach ($d in 'tools','app','media','four') { robocopy "$s\$d" "$w\$d" /E /R:1 /W:1 /NFL /NDL }
   & "$w\tools\check-app.ps1" -App "$w\app"; Get-Content "$w\app\COMMIT.txt"
   $m = "$w\four\packs\stem-four-v1\stem_fission_v1_small_fp16.onnx"
   if ((Get-FileHash $m).Hash -ne '4F1BAA6320DD1B0504ED82E0490EC24818B3B52C3D7D16756A71FC792D82265A') { throw 'The four-part model differs. Report.' }
   ```
   まだ `$w\four` を `addons` へは写さない (3.1 で、無い時の画面を先に見る)。
3. 起動する。Norm はオフ、mIV の音量は 0 dB のまま。
   ```powershell
   $p = Start-Process -PassThru "$w\app\mimageviewer-core.exe" -ArgumentList '--data-dir',"$w\data","$w\media"; $p.Id
   ```

### 3.1 モデルが無い時の小窓、片方だけある時

1. `01-song-a.flac` を開いて再生し、測る (**もとの大きさ**)。`Part` を押して小窓を出し、写真を撮る。
   - 期待: 「使うには、どちらかの追加モデルが必要です」。「歌だけ」と「4 パート」の行が並び、どちらの「取得…」も押せる見た目。音は鳴り続ける。
2. 「歌だけ」の行の「取得…」を押す。
   - 期待: 再生画面が閉じて一覧へ戻り、取得の確認が出る。
3. 確認の「ダウンロード」を押し、終わるまで待つ (約 0.46 GB、公開済み)。取得の画面を閉じ、`01-song-a.flac` を開いて `Part` を押す。
   - 期待: オンになって板が出て、分け終わると鳴る。分け方は「歌だけ」。
4. 小窓の右上の「4 パート」にマウスを乗せ、出る説明の写真を撮る。**押さない** (押すと、公開していないモデルの取得の確認が出る)。
   - 期待: 「クリックすると追加モデルの取得を確認します」。
5. mIV を閉じ、4 パートのモデルを置いて、起動し直す。
   ```powershell
   $w = 'C:\miv-test-v5\stem-1406h'
   robocopy "$w\four" "$w\data\addons\stem-four" /E /R:1 /W:1 /NFL /NDL
   $p = Start-Process -PassThru "$w\app\mimageviewer-core.exe" -ArgumentList '--data-dir',"$w\data","$w\media"; $p.Id
   ```
   環境設定の「パート別の音量の追加モデル」を開き、写真を撮る。
   - 期待: 2 つとも「導入済みです」。

### 3.2 4 パートで分けて、鳴らす

1. `01-song-a.flac` を開く。前の回のオンが残っているので、板がほとんど出ずに「歌だけ」で鳴る。30 秒の所へシークし、小窓の「4 パート」を押して、**押した時刻**を記録し、すぐ写真を撮る。
   - 期待: 板が出て、進み (%) が見える。音は鳴らない。小窓は板の間は隠れる。
2. 板が消えた時刻を記録し、写真を撮って測る。
   - 期待: 押した付近の続きから鳴る。つまみが「歌」「ドラム」「ベース」「その他」の 4 行。「この曲: 準備済み」。大きさは「もとの大きさ」とほぼ同じ (±1 dB)。
3. 4 行の S を 1 つずつオンにして測り、オフに戻す。
   - 期待: 1 つだけの音になり、ほかの 3 行に「消音中」と出る。4 つの値を表にする。曲は止まらず、位置も飛ばない。
   - シークの後は小窓が閉じていることがある。閉じたまま S の場所を押すと、画面のクリックになって再生が止まる。**押す前に小窓が見えていることを写真で確かめる。**
4. 4 行の M を 1 つずつオンにして測り、オフに戻す。その後、4 つ全部を M にして測る。
   - 期待: 全部 M で無音 (`silent` が 100% に近い)。
5. 「ドラム」を 0%、「その他」を 50% にし、曲の中の 5 か所へ続けてシークし、そのつど測る。
   - 期待: 止まらない。シークの直後に「もとの大きさ」の音が漏れない (`max`)。

### 3.3 分け方の切り替え

1. 「歌」0% のように、4 パート側で分かりやすい形にしておき、小窓の「歌だけ」を押す。
   - 期待: 板がほとんど出ずに (分けた物が残っているため) 続きから鳴る。つまみは 2 行で、**「歌だけ」で最後に使っていた値**になっている。
2. 「歌だけ」の「歌以外」を 35% にしてから、「4 パート」⇄「歌だけ」を 5 往復する。1 回ごとに、つまみの値が入れ替わらずに戻ることを見る。最後に測る。
   - 期待: 値は分け方ごとに別々に残る。止まった所の続きから鳴る。1 回の切り替えで約 0.1〜0.15 秒、音と時計が一緒に止まるので、10 回で 1〜1.5 秒遅れるのは正しい。もとの音が漏れない。
3. 一時停止のまま「4 パート」⇄「歌だけ」を 1 往復し、再生する。
   - 期待: 一時停止のまま替わり、再生を押すとその場所から鳴る。
4. まだ分けていない `03-song-c.flac` を「歌だけ」で開き、板が出ている間に × を押す。「4 パート」を押す。
   - 期待: 4 パートの板が出て、終わると鳴る。「歌だけ」へ戻すと、**もう一度板が出て分け始める** (分け方を変えるのは始め直す操作なので、× の結果は残らない。「準備する」は出ない)。

### 3.4 遅い速さと繰り返し (4 パート)

`01-song-a.flac`、4 パート、オン、「ドラム」「ベース」「その他」を 0% にして行う (大きく下がる形)。

1. 0.5 倍・0.75 倍・0.8 倍・3 倍 (画面の上限) で、それぞれ測り、6 秒あけて位置を 2 回写す。
   - 期待: 小さいまま。位置が速さのとおりに進む。
   - この形では試験の曲がほぼ無音になり、とぎれは測れない。とぎれを見る時は「ドラム」だけを 0% にして、もう一度測る (`silent` がほぼ 0%)。
2. 0.5 倍のまま A-B リピートを約 4 秒の幅で決め、10 回くり返す間に `peak.ps1 -Seconds 40` で測る。
   - 期待: B から A へ戻る所で、もとの大きさの音が漏れない (`max`)。
3. 1 倍に戻し、A-B を外し、曲のループをオンにして、終わりの 5 秒前から頭へ戻るまでを測る。

### 3.5 次の曲、動画、別の窓

1. `02-song-b.flac` へ移る。
   - 期待: 鳴る前に 4 パートの板が出て、終わると曲の頭から鳴る。
2. `05-video.mp4` を開く。板が消えたら、小窓を出した写真を撮り、測る。`Part` と `Norm` を 1 回ずつ右クリックする。
   - 期待: 小窓は 4 行で、画面からはみ出さない。右クリックでオン・オフが変わらず、画面の右クリックメニューが 1 つ開くだけ (Esc は使わず、メニューの外を押して閉じる)。
3. mIV の窓を小さくし (幅 700 くらい)、動画の下のバーの「…」の中の `Part` を押して、写真を撮る。
   - 期待: 4 行と「100% に戻す」が全部見える。
4. 窓の大きさを戻す。

### 3.6 閉じて開き直す、上限の一覧

1. 4 パートのまま、「ドラム」0%・「その他」50% にして mIV を閉じ、起動し直して `01-song-a.flac` を開く。
   - 期待: 4 パートがオンのまま、つまみも同じ値。M・S は全部外れている。板がほとんど出ずに鳴る。
2. 「設定」のメニューの「分けた音のキャッシュ管理」を開いて、写真を撮る。
   - 期待: 分けた曲と合計の大きさが出る。
3. 環境設定で「歌だけ」の追加モデルを「削除」する。`01-song-a.flac` を開き、4 パートで鳴ることを見てから、小窓の「歌だけ」にマウスを乗せる。
   - 期待: 4 パートはそのまま使える。「歌だけ」には取得の案内が出る。
4. mIV を閉じ、記録を写す。
   ```powershell
   $s = '\\tsclient\C\home\mimageviewer-subpc\stem-1406h'; $w = 'C:\miv-test-v5\stem-1406h'
   Copy-Item "$w\data\logs" "$w\results\logs-last" -Recurse
   Get-ChildItem -Recurse -File "$w\results" -Filter 'mimageviewer.log*' | Select-String -Pattern '\[stem|stem worker|panic|DirectML|device lost' | ForEach-Object { '{0}: {1}' -f $_.Path, $_.Line } | Out-File "$w\results\stem-lines.txt" -Encoding utf8
   Get-ChildItem -Recurse -File "$w\data\stem_cache" | ForEach-Object { '{0} {1}' -f $_.Name, $_.Length } | Out-File "$w\results\cache-files.txt" -Encoding utf8
   robocopy "$w\results" "$s\results" /E /R:1 /W:1 /NFL /NDL
   ```

報告することは第 2 部と同じ。時間の表は、分け方を並べて書く。

## 第 4 部: 練習のページの写真 (約 15 分)

マニュアルの `tut-practice.html` に入れる写真 2 枚。第 3 部で使った `C:\miv-test-v5\stem-1406h` をそのまま使う (モデルも分けた音も残っている)。**版を上げる時に撮る。** 画面がその後に変わっていたら、新しい app で撮り直す。
曲は自作の合成した物だけを使う。音が短い間鳴るので、先に利用者へ知らせて返事を待つ。

### 4.0 準備

1. 曲の名前が写真に出るので、読みやすい名前の写しを作って開く。もとの 6 つの曲は触らない。
   ```powershell
   $w = 'C:\miv-test-v5\stem-1406h'
   if (Get-Process mimageviewer,mimageviewer-core,mimageviewer-remote -ErrorAction SilentlyContinue) { throw 'mIV is running. Ask the user to close it.' }
   New-Item -ItemType Directory -Force "$w\photo","$w\results\photo" | Out-Null
   Copy-Item "$w\media\01-song-a.flac" "$w\photo\練習曲.flac"
   $p = Start-Process -PassThru "$w\app\mimageviewer-core.exe" -ArgumentList '--data-dir',"$w\data","$w\photo"; $p.Id
   ```
2. 環境設定の「パート別の音量の追加モデル」で「歌だけ」を取得し直す (3.6 で消したため。約 0.46 GB)。無いままだと、小窓の「歌だけ」が未取得の見た目で写る。
3. 曲を全画面で開き、`Part` をオン、分け方を「4 パート」にする。板が消えるまで待つ (約 36 秒)。「100% に戻す」を押し、Norm はオフ、mIV の音量は 0 dB。

### 4.1 写真 1: パートを消す (`tut-practice-1`)

1. 1:10 の付近へシークし、再生したまま `Part` の小窓を開く。「ベース」の **M** を押す。
2. 画面全体を撮る。
   - 写っている物: 小窓の 4 行、「ベース」だけが灰色で「消音中」、「この曲: 準備済み」、動いているスペクトラムと鍵盤。
   - 写さない物: マウスの矢印、説明の吹き出し、通知、ほかの窓。

### 4.2 写真 2: 区間を繰り返し、速度を落とす (`tut-practice-2`)

1. 小窓を閉じる。1:00 の付近で `A-B` を押し、約 10 秒後にもう一度押す。
2. 下のバーの速度のボタンを押して小窓を出し、x0.7 にする。再生したまま、画面全体を撮る。
   - 写っている物: シークバーの区間の帯と 2 本の線、光っている `A-B`、速度の小窓と x0.7、オンの色の `Part`。

### 4.3 ついでに見ること: 動画で分け方を切り替える (約 2 分)

第 3 部では、分け方の往復を曲でだけ行った。`$w\media\05-video.mp4` を開き (この動画は左上に時刻が写っている)、「4 パート」⇄「歌だけ」を 3 往復する。初めの「歌だけ」だけは板が出る。

- 期待: 切り替えのたびに絵と音が一緒に一瞬止まり、続きから一緒に動く。絵が固まらない。
- 終わりに一時停止し、左上の時刻と下のバーの時刻を 1 枚に撮る。秒が合っていればよい。

### 4.4 片付けと、写真の仕上げ

1. mIV を閉じ、写真を `$w\results\photo` に置いて、`\\tsclient\C\home\mimageviewer-subpc\stem-1406h\results\photo` へ写す。加工はしない。作業フォルダは消さない。
2. 仕上げはメイン PC で担当が行う: 画面操作の橙色の枠 (四辺 4 画素) を切り落とし、写真 2 は下側だけに切って、WebP にする。置き場所は `htdocs/mimageviewer/manual/images/`。
   写真 1 は「1. 歌や楽器を消す」の手順の後、写真 2 は「3. 速度を落とす」の後に、`tut-music.html` と同じ `figure.tut-shot` で入れる。

## 第 5 部: master を取り込んだ版の短い通し (約 30 分、音を出さない)

v6.11 に入れる版で、取り込みの後に変わった所だけを見る。**音は最初から最後まで出さない。** 聞こえ方と大きさは第 2 部・第 3 部で見たので、ここでは画面・時刻・記録で判断する。
一式は `\\tsclient\C\home\mimageviewer-subpc\stem-1406i`。作業フォルダは `C:\miv-test-v5\stem-1406i`。分け方は主に「歌だけ」を使い、「4 パート」は、公開した場所からの取得と、一度分けて鳴らす所 (5.5) だけを見る。

### 5.0 準備 (Claude のデスクトップで。1 つでも失敗したら止めて報告)

1. 写して、確かめて、第 2 部で取得した「歌だけ」のモデルを写す。
   ```powershell
   $s = '\\tsclient\C\home\mimageviewer-subpc\stem-1406i'; $w = 'C:\miv-test-v5\stem-1406i'
   if (Get-Process mimageviewer,mimageviewer-core,mimageviewer-remote -ErrorAction SilentlyContinue) { throw 'mIV is running. Ask the user to close it.' }
   if (Test-Path -LiteralPath $w) { throw 'stem-1406i already exists. Report.' }
   New-Item -ItemType Directory -Force "$w\results","$w\data\addons" | Out-Null
   foreach ($d in 'tools','app','media') { robocopy "$s\$d" "$w\$d" /E /R:1 /W:1 /NFL /NDL }
   & "$w\tools\check-app.ps1" -App "$w\app"; Get-Content "$w\app\COMMIT.txt"
   $v = 'C:\miv-test-v5\stem-1406g\data\addons\stem-vocal'
   if (Test-Path -LiteralPath $v) { robocopy $v "$w\data\addons\stem-vocal" /E /R:1 /W:1 /NFL /NDL } else { 'No vocal model. Use the download in 5.0 step 3.' }
   ```
2. **曲を開く前に、音を止める。** 引数に曲のフォルダを付けずに起動する。
   ```powershell
   $p = Start-Process -PassThru "$w\app\mimageviewer-core.exe" -ArgumentList '--data-dir',"$w\data"; $p.Id
   ```
   環境設定の「動画」で「起動直後はミュートで開始」にチェックを入れて「OK」を押し、mIV を閉じる。**この時点では、曲も動画も開かない。**
3. 曲のフォルダを付けて起動し直す。環境設定の「パート別の音量の追加モデル」で「歌だけ」が「導入済みです」になっていることを見る。「未導入です」なら、ここで取得する (約 460 MB、mIV の画面から)。
   ```powershell
   $p = Start-Process -PassThru "$w\app\mimageviewer-core.exe" -ArgumentList '--data-dir',"$w\data","$w\media"; $p.Id
   ```
4. 音の無い `06-video-no-audio.mp4` を開き、下のバーのミュートのボタンが「消している」見た目なのを写真で確かめる。違えば、曲を開かずに止めて報告する。**この後、ミュートのボタンと音量には触らない。**

### 5.1 分ける・つまみ・シーク

1. `01-song-a.flac` を開き、30 秒の所から再生する。`Part` を押した時刻と、板が消えた時刻を記録する。板の写真を撮る。
   - 期待: 板が出て再生が止まり、終わると 30 秒の付近の続きから動く。小窓に「この曲: 準備済み」、つまみは黄色。
2. 「歌」を 0%、「歌以外」を 50% にする。「歌」の M と S を 1 回ずつ入れて外す。
   - 期待: 曲が止まらず、位置も飛ばない。
3. 曲の中の 5 か所へ続けてシークする。
   - 期待: どこからでもすぐ動き出し、スペクトラムと時刻が進む。
4. `tools\peak.ps1 -Seconds 5` を 1 回だけ動かす。
   - 期待: 無音 (`silent` が 100%)。違えば、すぐ一時停止にして止めて報告する。

### 5.2 速さ・繰り返し

1. 速度を 0.75 倍、0.85 倍 (つまみで)、1.5 倍にし、6 秒あけて位置を 2 回ずつ写す。
   - 期待: 位置が速さのとおりに進む。つまみは 0.05 刻みで止まる。
2. 0.75 倍で A-B を約 4 秒の幅で決め、5 回くり返すのを見る。1 倍に戻し、A-B を外す。

### 5.3 Norm と同時に使う

1. `Part` をオンにしたまま `Norm` を押し、小窓の写真を撮る。
   - 期待: 測る板が出て、終わると止まった所の続きから動く。`Part` はオンのまま。
2. 「静かな所を持ち上げる」のつまみを真ん中の付近にする。`Part` の「歌」を 0% ⇄ 100% に 2 回動かす。
   - 期待: どちらも効いた見た目のまま、止まらない。
3. まだ測っても分けてもいない `02-song-b.flac` へ移る。
   - 期待: **音量を測る → パートに分ける、の順に**続けて板が出て、両方終わってから曲の頭で動き出す。写真を 2 枚 (それぞれの板) 撮る。
4. 前の曲へ戻り、すぐまた次の曲へ移る、を 3 回くり返す。
   - 期待: 止まったままにならない。最後の曲が自分で動き出す。
5. 曲の画面で `Norm` を右クリックする。`05-video.mp4` を開き、板が消えたら `Norm` と `Part` も 1 回ずつ右クリックする。
   - 期待: オン・オフが変わらない。画面の右クリックメニューが 1 つ開くだけ (メニューの外を押して閉じる)。
6. 動画のまま 3 か所へシークし、一時停止と再生を 1 回ずつ行う。
   - 期待: 絵が固まらず、時刻と一緒に進む。

### 5.4 分けている途中・鳴っている途中で終わる

上のバーのボタンで**ウィンドウ内表示**に切り替えてから行う (題名の帯の × が mIV を終わらせる ×。再生画面の中の × は一覧へ戻るだけ)。

1. `03-song-c.flac` を開き、板が出ている間に、題名の帯の × で mIV を終わらせる。process が無くなるまでの秒を測る。
   ```powershell
   $t = Get-Date; Wait-Process -Id $p.Id -Timeout 60; ((Get-Date) - $t).TotalSeconds
   ```
   (この行を先に動かしてから、× を押す。)
   - 期待: 10 秒以内に終わる。「問題が発生しました」などの窓が出ない。
2. 記録を写してから、起動し直す (`Start-Process` は 5.0 の 3 と同じ)。`03-song-c.flac` を開く。
   ```powershell
   Copy-Item "$w\data\logs" "$w\results\logs-1" -Recurse
   ```
   - 期待: 前回の正常終了を疑う案内が出ない。板が出て、もう一度初めから分ける。`Part` と `Norm` はオンのまま。つまみは前の値。
3. `05-video.mp4` を開き、40 秒の付近で動いている間に、題名の帯の × で終わらせる。秒を 1 と同じように測る。起動し直して、同じ動画を開く。
   - 期待: 40 秒の付近の続きから始まる (動画は、既定で続きから始まる)。板はほとんど出ない。違えば、どこから始まったかを書く。

### 5.5 「4 パート」のモデルを、公開した場所から取る (GPU メモリ 16 GB の PC だけ)

使い捨てのデータフォルダ (`$w\data`) のまま行う。**ブラウザやコマンドでは取らない。** 約 0.91 GB。データフォルダのドライブに 3 GB 以上空けておく。

1. 環境設定の「パート別の音量の追加モデル」を開き、写真を撮る。
   - 期待: 「歌だけ」は「導入済みです」、「4 パート」は「未導入です」で「ダウンロード」が押せる。
2. 「4 パート」の「ダウンロード」を押し、確認の画面の写真を撮る。
   - 期待: 大きさ 約 910 MB、GPU メモリ 16 GB 以上、MIT のライセンス、取得元 (mImageViewer の GitHub Releases)、保存先が出る。
3. 確認の画面の「ダウンロード」を押し、始めと終わりの時刻を記録する。終わりの画面の写真を撮る。
   - 期待: 「モデルを導入しました。」と出て、環境設定のページが「導入済みです」になる。
4. 取れたファイルを調べて記録する。
   ```powershell
   Get-ChildItem -Recurse -File "$w\data\addons\stem-four" | ForEach-Object { '{0} {1} {2}' -f $_.FullName, $_.Length, (Get-FileHash $_.FullName).Hash.ToLower() } | Tee-Object "$w\results\four-files.txt"
   ```
   - 期待: `stem_fission_v1_small_fp16.onnx` が 909,972,511 バイトで、SHA-256 が `4f1baa6320dd1b0504ed82e0490ec24818b3b52c3d7d16756a71fc792d82265a`。`LICENSE`・`LICENSE_PupuM2D`・`NOTICE` もある。
5. `01-song-a.flac` を開き、`Part` の小窓で「4 パート」を押す。板が消えたら写真を撮る。「ドラム」の M を 1 回入れて外し、「歌だけ」へ戻す。
   - 期待: つまみが 4 行になり、「この曲: 準備済み」。止まらない。「歌だけ」へ戻すと、板がほとんど出ずに続きから動く。

### 5.6 記録に名前が出ないこと

mIV を閉じ、記録を写して調べる。**この版から、記録の場所は `logs\v2` で、曲名やパスは番号で書かれる。**
```powershell
$s = '\\tsclient\C\home\mimageviewer-subpc\stem-1406i'; $w = 'C:\miv-test-v5\stem-1406i'
Copy-Item "$w\data\logs" "$w\results\logs-last" -Recurse
$f = Get-ChildItem -Recurse -File "$w\results\logs-1","$w\results\logs-last"
$f | Select-String -Pattern 'song-a','song-b','song-c','05-video','06-video','stem-1406i','vocals','drums','歌','ドラム' -SimpleMatch | ForEach-Object { '{0}:{1}: {2}' -f $_.Filename, $_.LineNumber, $_.Line } | Out-File "$w\results\names-in-log.txt" -Encoding utf8
$f | Select-String -Pattern '\[stem|stem |preparation|panic|DirectML|device lost' | ForEach-Object { '{0}:{1}: {2}' -f $_.Filename, $_.LineNumber, $_.Line } | Out-File "$w\results\stem-lines.txt" -Encoding utf8
(Get-Content "$w\results\names-in-log.txt" | Measure-Object -Line).Lines
robocopy "$w\results" "$s\results" /E /R:1 /W:1 /NFL /NDL
```
- 期待: `names-in-log.txt` が 0 行。行があれば、消さずにそのまま報告する。

### 第 5 部で報告すること

期待と違った所を先に。分けるのにかかった秒、終わるまでの秒 2 つ、4 パートの取得にかかった時間、写真の場所。落ちた・固まった・音が出た時は、その場で止めて報告する。作業フォルダは消さない。

## 結果に書くこと

自分で見たこと・ファイルやログから読んだこと・確かめていないことを分ける。手順ごとに、期待どおりか、違ったなら何が出たか。
GPU の名前とメモリ、取得にかかった時間、写真の場所も書く。
