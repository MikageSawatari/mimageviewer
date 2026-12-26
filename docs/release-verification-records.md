# リリース前確認の記録

各リリースで実際に取った perf smoke / idle health / bench / 依存確認の結果を、版ごとに
残す。**次に何かが遅くなったときの比較対象**がここにある。手順そのものは
`CLAUDE.md` の「リリース手順チェックリスト」と [release-operations.md](release-operations.md) が正本で、
このファイルは測定値と、そのとき気づいたことだけを持つ。

[next-release-backlog.md](next-release-backlog.md) から分離した (2026-08-16)。バックログは
未着手の作業候補だけを置く場所で、済んだ測定の記録が混ざると残件が読み取りにくくなるため。

新しい版の記録は**このファイルの先頭側 (新しい順)** に足す。

---

## v6.7.0 (公開準備中)

- **リピートの区間・波形の表示位置・一覧の目印 (§1.1290・§1.1295・§1.1296、サブ PC2 の Claude、2026-12-26、master `a5d5fc7cc` の dev 版 v670-p)**: B1〜B5・C1〜C6・D1〜D3・E1 の 15 項目がすべて期待どおり。
  - リピートは、チャプターとブックマークの区間・音声モード・F12 の別ウィンドウのどれでも、それぞれ 60 秒以上で 1 つ前の区間へ移らなかった。
  - 依頼文と違う形: C4 は「音声: 一覧から開く」を「続きから」にして確かめた (既定は先頭から)。波形の上のホイールは前後のファイルへ移るので、C3・C6 はスクロールバーで動かした。D3 はテーマ (ライト・ダーク) × 文字のコントラスト (標準・強め) の 4 通りで、Windows 側のハイコントラストは見ていない。
  - 区間の境目の直後 (0.067 秒後) の写真では、まだ前の行が目立っていた。次の写真では切り替わっていた。
  - 手順の外の気づき: 音楽を F12 で別ウィンドウにすると波形が 0:00 に戻る (§1.1325)、動画の全画面からの F12 で別ウィンドウがメインの窓の後ろに隠れる (§1.1286)。
  - 音声モード中の F12 (§1.1326、対応なしで閉じた): 切り替えないのは v6.6.0 からの意図した動き。追加の確認で、「音声モードを終了してから別ウィンドウ表示に切り替えてください」の案内が、全画面と別ウィンドウの両方で右上に約 2.4 秒出た (サブ PC2 の Claude の観測)。このときログは `NeverDrawn(NoDrawingPass)` と残るので、ログだけで「出ていない」と判断しない。
  - 報告書は `C:\home\mimageviewer-subpc\v670-p\results\subpc2\report.md`。
- **コレクションの参照の重なり・替わった中身・保存スロットの列 (§1.1228・§1.1225・§1.1269、サブ PC の Claude、2026-12-26、master `a5d5fc7cc` の dev 版 v670-q)**: A1〜A4・B1〜B4・C1〜C3 がすべて期待どおり。
  - §1.1228: ファイルとフォルダのどちらでも 1 つにまとまり、知らせが出て、「見つかりません」は残らない。起動し直しても同じ。v6.6.0 で残した失敗は、新しい版の最初の起動で知らせが 1 回出て片づき、登録は減らず、次の起動では出ない。
  - §1.1225: 別のフォルダにいる間に同じ名前・同じ大きさで替えた PDF・画像 (AI 拡大)・ZIP (AI 拡大) は、最初の写真から新しい中身。替えていない画像は、拡大した絵がすぐ出る。比べた v6.6.0 では、PDF の 2・3 ページ目に古い中身が残って出た。録画はしておらず、写真の間の一瞬は見ていない。
  - §1.1269: 表示倍率 100%・150% とも、スクロールバーは保存ボタンに重ならず、7 文字の名前も欠けない。
  - 手順の外の気づき: 狭い窓で上のバーの文字が左に切れる (§1.1324)。報告書は `C:\home\mimageviewer-subpc\v670-q\results\subpc\report.md`。
- **リピートの区間・波形の表示位置・一覧の目印 (§1.1290・§1.1295・§1.1296、2026-12-26)**: 関連テスト 2,141 件が成功。直しを外すと §1.1290 で 7 件、音声トラックの件で 1 件が落ちることも確かめた。独立レビュー (Astra) の再確認は REJECT で、P3 (トラック変更で波形の位置が戻る) は直し、P2 (長さの分からないファイルで、まだ解析していない先へシークすると解析済みの最後の行に寄る) は統括の判断で既知の制限にした。3 回目の確認は受けていない。実機は下の v670-p。
- **名前の変更でコレクションの参照が重なったとき、1 つにまとめる (§1.1228、2026-12-26)**: 設計は [collection-rename-merge-plan.md](collection-rename-merge-plan.md)。関連テスト 2,163 件が成功 (このうち §1.1228 用は 26 件)。独立レビュー (Astra) は 4 回目で ACCEPT。登録が消える・別のファイルを指す場面が見つかり、「関係する登録がすべて名前を変える前からあるときだけまとめる。それ以外で重なったら何も変えない」に絞った。実機は下の v670-q (本の並べ替えは、本棚の場所が試験用に分かれないため見ていない)。
- **パスワード付き PDF を開けなかったとき、元の PDF のパスワードを替えない (§1.1258、2026-12-26)**: 別ウィンドウのコレクションから移る経路。検索の見直しの枝の `9406ac4ee` (独立レビュー Astra ACCEPT) を master へ移した。関連テスト 192 件が成功し、直しの前後を見る新しい 2 件を含む。master の `--tests` のビルドと警告の確認も通過。**実機では誰も確かめていない** (読み直しを待つ間に別の復元が始まるという、狙って起こしにくい条件のため)。
- **本棚の本に動画を置く (§1.1200)、段階 1 (サブ PC2 の Claude、2026-12-24、`c8d0e67e3` の dev 版 v670-a)**: A〜D のすべてが読みどおり。番号の振り直しの後も、★・タグ・続きの位置が正しい動画に付いてきた。ファイルの消失・中身の変化なし。報告書は `C:\home\mimageviewer-subpc\v670-a\results\subpc2\report.md`。
- **同、書き出し先の本・ページ数・動画だけの本の絵 (サブ PC2 の Claude、2026-12-25、`09d6db0b3` の dev 版 v670-c)**: A〜E をすべて実施し、違う 2 (「書き出し先の本」の一覧が 2 回目から窓の裏に出て選べない、パラパラ再生を本へ書き出した完了の文字が「保存しました」)。気づきとして「3 / 5」でもシークバーのつまみが右端。構成の開き直しと置き換えはすべて読みどおり。材料 9 ファイルの SHA-256 は前後で同じ、ログに ERROR・panic なし。報告書は `C:\home\mimageviewer-subpc\v670-c\results\subpc2\report.md`。
- **同、上の 3 点の直しの再確認 (サブ PC2 の Claude、2026-12-25 3:04〜3:12、`db8e9b098` の dev 版 v670-c2)**: A・C・D のすべての番号が読みどおり。一覧と右クリックメニューは、2 回目、書き出した後、開き直した後、開いたまま窓を右へ 100 px 動かした後も手前に出て選べた (両方のツール)。完了の文字は「書き出して本に追加しました」。「3 / 5」のつまみは中央、右の端を押すと 3 ページ目で中央。画像だけのフォルダは今までどおり。材料 9 ファイルの SHA-256 は前後で同じ、ログに ERROR・panic なし。報告書は `C:\home\mimageviewer-subpc\v670-c2\results\subpc2\report.md`。
  - 見ていない: 窓の縦の移動と大きさの変更、一覧のキー操作、100% 以外の表示倍率。Remote のシークバーの直し (`941d1072b`) はこの版に入っておらず、実際のブラウザでは未確認。

- **検索しても別ウィンドウが閉じないこと (§1.1287、サブ PC2 の Claude、2026-12-25)**: 直す前は、v6.6.0 が 6 回とも残り、開発版 `b2430bdec` が 6 回とも閉じた (`v670-g\results\subpc2\report-5.md`)。直した master `3f19f429d` の dev 版 v670-i では 6 回とも残り、中身は v6.6.0 と同じく結果の先頭に替わった。0 件の検索でも 2 回とも残り、見た目は v6.6.0 と同じ (黒い「読込中...」のまま。§1.1288 に登録)。ログの `page=` は 10 回とも `None`、ERROR・panic なし。報告書は `C:\home\mimageviewer-subpc\v670-i\results\subpc2\report.md`。
  - 自動の確認: 関連テスト 938 件が成功、新しい 3 件は直しを外すと落ちる。独立レビュー (Sol / xhigh) は ACCEPT。直しは `6f9424fa5`。原因は §1.1198 で足した控えが、今の一覧に無い行も控えていたこと。

- **本体の全件テスト (master `91b1570c6`、2026-12-26 06:01)**: 29,808 件すべて成功 (1,677 秒、572 件 skip)。§1.1200・§1.1198・§1.1287・§1.1212・§1.1249・§1.1308・§1.1317・§1.1263 が入っている。§1.1315 はまだ入っていない。その前の 2 回は、本体のテストが始まる前に登録漏れで止まった (監査の一覧に `ContextRef::assignment_screen` が無い、消した旧画面のテストの名前が `.config` に残っていた)。
- **AI モデルを自動で外す (§1.1308、サブ PC の Claude、2026-12-26、RTX 4060 Ti)**: 本体の専用 GPU メモリは、AI を使った後 2,966 MiB → 6 分後 590 MiB (DirectML)、1,388 MiB と別プロセス 363 MiB → 831 MiB と別プロセスなし (TensorRT)。トレイに入れて約 30 秒後も同じ値まで下がった。戻した後の拡大は 1.4〜1.6 秒 (ログ)。報告書は `C:\home\mimageviewer-subpc\vram1308\results\after\report.md`。
- **動画でのマウスの戻る・進む (§1.1317、サブ PC2 の Claude、2026-12-26、master `b2e5bd9ff` の dev 版 v670-m)**: 動画・音楽・画像とも 1 回ですぐ閉じて移った先の一覧が出た。F12 の別ウィンドウでは「切り離した別ウィンドウではフォルダ移動しません」と出て、再生は続く。報告書は `C:\home\mimageviewer-subpc\v670-m\results\report.md`。
- **シークバーの上のホイール (§1.1263、同じ版と報告書)**: 動画・F12・音楽・mIV の倍率 150% で、向き・幅・両端・Shift・Ctrl・クリックでの移動が読みどおり。設定は動画を開き直さずに効く。a_4min.mp3 の速い 60 ノッチは、最初の 1 往復だけ 295 px、後の 11 往復は 300 px (原因は未確認)。カーソルだけが消えた後のホイールは、バーの上ではカーソルが消えないため試せなかった。リモートデスクトップごしに手元のカーソルの絵が付いてくるかは未確認。
  - 手順の外で見つかった、音楽・画像から動画へ移るとタスクバーが残る件は v6.6.0 でも同じ (v670-n、§1.1309)。

## v6.6.0 (公開作業 2026-12-24)

- **公開の日**: 土曜 (12-26) の予定を、利用者の判断で 12-24 の夜へ早めた (「リリースに向けた準備を進め、今晩くらいに公開できそうにみえます」)。更新履歴は 12-24 に利用者が承認 (スタック表示の 1 件は、利用者の指摘で「前から ON のまま」と分かり、知らせだけの変更に書き直した)。
- **依存**: 上げていない。`check-dependency-updates.ps1` (12-24) で FFmpeg・LibRaw・ONNX Runtime・DirectML・VST3 SDK・Rust は最新。PDFium は chromium/8230 が出ている (手元は 8206)、egui 一式 0.38.1・クレート 36 件・mIV Sound の上流 v0.23.0 とともに公開日には上げず見送り。
- **panic.log**: `check-panic-log.ps1` は 18 種 55 件すべてに処理が記録済みで OK。
- **「マニュアルに質問」の別名**: 38 節を作り直し、残りは 0 件 (`887216773`)。
- **自動テスト (途中)**: master の lib 全件 (`f0e545d10`、2026-12-23) 28,145 件成功・204 件 skip (1,456 秒)。実行中に docs だけのコミットが入ったので、使い回し用の成功記録は残っていない (製品とテストのソースは同じ)。この後に入る §1.1222 などの分は、取り込み後にもう一度流す。
- **確認 1-A (サブ PC の Claude、2026-12-23、master `32327fae0` の dev 版)**: 期待どおり 19、違う 1、確かめられない 1。落ちた・固まったことは無し。音は聞いていない。報告書は `C:\home\mimageviewer-subpc\v660-a\results\subpc\report.md`。
  - 期待どおり: 確認の窓 (§1.1136〜§1.1139)、「なし」の説明 (§1.1158)、復元の窓の高さ (§1.1196)、音楽の VST の画面からの戻り (§1.1161)、カメラの拡大率の入力 (§1.1163)。
  - 違う 1: 「操作カスタマイズ」の窓は Esc で閉じない。コードにこの窓を Esc で閉じる処理は無く、v6.5.0 も同じなので、退行ではなく依頼文の期待の誤り (統括のコードの読み)。
  - 確かめられない 1: F11 の窓の中の表示では、音楽の画面に VST のボタンが無かった。
  - 手順の外で見つけた 2 件は §1.1221。拡大率のつまみを 1 回のドラッグで 1.000 まで下げて戻すと位置が中央のままなのは、つまみのドラッグでは前からの動き (§1.1163 の設計どおり)。
- **確認 1-B (サブ PC2 の Claude、2026-12-23、master `bd7347080` の dev 版)**: 手順 14 個のうち期待どおり 13、違う 1。落ちた・固まったことは無し。元の画像 46 枚は変化なし。報告書は `C:\home\mimageviewer-subpc\v660-a\results\subpc2\report.md`。
  - 期待どおり: 混ぜ具合のドラッグ中に白黒 0 コマ (§1.1194)、横連結・縦連結・見開きで読込中・白黒 0 コマ (§1.1195)、正常な画像では崩れのお知らせが出ない (§1.1201、判定 39 回すべて suspect=0)。
  - 違う 1: 明るさのドラッグでは白黒が一瞬出る。§1.1194 の対象外で、§1.1222 に起票。
- **確認 2-B (サブ PC2 の Claude、2026-12-23、master `bd7347080` の dev 版)**: 手順 14 個すべて期待どおり。落ちた・固まったことは無し。素材 56 個は変化なし。報告書は `C:\home\mimageviewer-subpc\v660-b\results\subpc2\report.md`。
  - 「漫画 (トーン保持)」(§1.1210、DirectML): 輪郭と斜めの線がなめらかで、画素を並べた形ではない。崩れのお知らせは出ず、判定 9 回すべて suspect=0。別のモデルから戻しても前のモデルの絵のままにならない。
  - 切り取りの外の暗い表示 (§1.1213): 左の欄を開いても、明るさの変更・拡大縮小・F12 の別ウィンドウでも、外側が明るくなったコマは 0。枠は 1 本。書き出した画像に暗い部分は写らない。
  - 手順の外の気づき 2 件は §1.1223。
- **確認 2-A (サブ PC の Claude、2026-12-23、master `bd7347080` の dev 版)**: 期待どおり 29、違う 2、確かめられない 1 (タッチ)。落ちた・固まったことは無し。音は聞いていない。報告書は `C:\home\mimageviewer-subpc\v660-b\results\subpc\report.md`。
  - 期待どおり: 画像色の絞り込みと★・並べ替え、スタック表示の継続 (§1.1206)、ボタンの名前と窓の前後 (§1.1202)、隠れたページがある本の並べ替え (§1.1208 (1)、試験用の本棚で実際のファイル名まで)、音楽の画面のクリック (§1.1211)。
  - 違う 1: 動画の音声モードで、右の情報の欄の固定が効かない。鍵は閉じた絵になるが、カーソルを離すと欄が消え、波形も狭くならない。前からある不具合で (コードの読み)、§1.1148 で一緒に直す。
  - 違う 2: 操作バーのボタンの間のクリックでは再生が切り替わらない。設計とマニュアルどおりで、依頼文の期待の誤り。
- **確認 3-A (サブ PC の Claude、2026-12-23、master `f0e545d10` の dev 版)**: 期待どおり 14、違う 1、確かめられない 0。音は聞いていない。報告書は `C:\home\mimageviewer-subpc\v660-c\results\subpc\report.md`。
  - 期待どおり: 環境設定・操作カスタマイズなどの窓の高さが変わらない (§1.1207)、ブックマークが 0 件のときのアドレス欄と画質の見本 (§1.1206)、結合の知らせが約 3.7 秒でクリックで開ける (§1.1208)、復元の日時と設定の検索 (§1.1204)。追加モデルの窓は AI 説明文・AI タグ付け・文字起こしの 3 つを見た (奥行きと AI 着色は見ていない)。
  - 違う 1: 「画像フォルダを ZIP に変換」の窓の外を押すと操作できなくなる。v4.7.0 からある不具合で (コードの読み)、§1.1224 に起票。
- **確認 4-B (サブ PC2 の Claude、2026-12-23、master `c5fe8db51` の dev 版)**: 手順 14 個すべて期待どおり。落ちた・固まったことは無し。素材 49 個は変化なし。報告書は `C:\home\mimageviewer-subpc\v660-d\results\subpc2\report.md`。
  - AI 着色のページで明るさ・コントラスト・ガンマ・彩度・色温度・黒点・白点・中間点・自動補正を動かしても、白黒 0 コマ (§1.1222、毎秒約 15 枚の取り込み)。1 ページ・横連結・縦連結・AI 拡大との組み合わせ・カラー化なし・階調カラー化で確認。
  - 手順の外の気づき: 連結表示の隣のページに前の明るさの絵が一瞬出る件と、進み具合の表示が残る件は §1.1226。彩度が効かないのは、色調の後の明るさに色を乗せる設計のとおりで、依頼文の期待の誤り (統括の設計書の読み)。
  - 着色モデルは確認 1-B で mIV が取得したファイルを写して使ったので、取得の画面は見ていない。
- **確認 5-A (サブ PC の Claude、2026-12-23、master `ed3d19d40` の dev 版)**: 左の欄の固定 (§1.1148) の画像・本・音楽。期待どおり 9、違う 1、確かめられない 0。落ちた記録は無し。音は聞いていない。報告書は `C:\home\mimageviewer-subpc\v660-e\results\subpc\report.md`。
  - 幅 807 で左右とも固定すると、画像も音楽も左の固定だけが外れ、右だけが場所を取る。左を呼び出すと、画像も音楽も上に重なる。狭い窓の見た目は利用者が了承 (2026-12-23、「動きが揃っているのであればこの挙動で問題ないと思います。」)。
  - 違う 1: ブックマークの名前の保存・削除の直後に、一覧全体が約 0.06 秒「0 件・読み込み中…」になる (5 回中 5 回)。全消去と読み直しは v6.5.0 のコードにもある (統括のコードの読み)。v6.5.0 でも同じ (サブ PC の Claude の見比べ、`subpc-cmp\report.md`)。§1.1234。
  - 気づき: 音楽で左を固定すると「末尾です」の案内の左側が欄に隠れる (幅 807)。固定で新しく起こるので v6.6 で直す。右だけが場所を取るときの時刻の欠け、窓の幅を変えている間の波形、動画へ移るときのデスクトップとタスクバーは、v6.5.0 でも同じ (§1.1234)。
- **確認 5-B (サブ PC2 の Claude、2026-12-23、master `ed3d19d40` の dev 版)**: 左の欄の固定 (§1.1148) の動画・音声モード・別ウィンドウ・タッチ。11 項目のうち期待どおり 8、違う 3。落ちた・固まったことは無し。素材 28 個は変化なし。音は聞いていない。タッチは合成タッチ。360 度の動画と、F12 で作った窓での独立は見ていない。報告書は `C:\home\mimageviewer-subpc\v660-e\results\subpc2\report.md`。
  - 狭い窓での動きは画像・音楽と同じ (左の固定だけが外れ、呼び出すと映像に重なる)。Esc は左の欄だけを閉じる (2/2、入力先の窓へ送る道具で)。
  - 違う: 両側固定の ↑ で映像が一瞬右端まで広がる。窓の右枠をつかんでいる間、右の欄が消える。動画と音楽で、取っ手と鍵がタップ 1 回で決まらない。音楽で外側のタップで欄が閉じない。気づき: シークストリップの後に固定した欄が伸びて鍵を隠す。v6.5.0 での見比べ (同じ観測者、`results\subpc2-cmp\report.md`) では、動画の左の鍵のタップを除いてどれも v6.5.0 でも同じだったので、§1.1237 に起票。音楽の余白のタップが前後の曲への移動から再生・停止に変わったのは、§1.1211 の意図した変更。動画の左の鍵のタップ (70 ms で 0/4) は確認中。 同じ観測者の測り直し (`v660-e\results\subpc2-key\report.md`、合成タッチ 70 ms): 左の鍵 11/14、右の鍵 8/8。左は「時々効かない」で、原因は調査中。
- **自動テスト (途中)**: master の lib 全件 (`ed3d19d40`、2026-12-23) 28,265 件のうち 28,263 件成功、2 件失敗、204 件 skip (1,436 秒)。失敗は §1.1148 に合わせたテストの更新漏れ (環境設定の見本画像の文言、全画面のコピーの試験の準備。統括のコードの読み)。直しの取り込みの後に流し直す。
- **確認 6 の A (サブ PC2 の Claude、2026-12-23、master `26f889039` の dev 版)**: 「画像フォルダを ZIP に変換」の窓 (§1.1224) は 4 手順とも期待どおり。変換の前・変換中・結果の画面で窓の外をクリックしても、取消・×・閉じるが効き、変換も終わる。前の版 (v6.5.0) では R10 で 2/2 操作できなくなっていた。Esc と窓のドラッグは試していない。報告書は `C:\home\mimageviewer-subpc\v660-f\results\subpc2\report.md`。原因は、透明な幕と窓が同じ段にあり、押した幕が窓の上へ上がること。幕の層に窓を `set_sublayer` で結び付けて直した (v4.7.0 からの不具合)。
  - 続き (同じ版): 音量のノーマライズ (§1.1229) は、4 時間の音声と 3 時間の動画で、測定中に一時停止すると測定の後も止まったまま、OFF にしても止まったまま、止めなければ再生が続く。音は聞いていない。カメラの位置の欄 (§1.1221 (1)) は `0.7` が途中で変わらず、Enter で範囲の上限 0.6154、`0.45` はそのまま、つまみは端で止まる。
  - パスワード付き PDF (§1.1230): 開き直してすぐスクロールしても失敗のまま残るページは無し (3 回)。再起動の後の★の一覧で 2 冊とも表示され、全画面でも続けて送れた (一覧のサムネイルは前の保存分の可能性がある)。
  - 違う 1: フォルダの一覧で、最後に開いていない PDF の絵が出ない。前からの不具合で §1.1244 に起票。
- **タッチの直しの確認 (サブ PC2 の Claude、2026-12-24、`claude/touch-tap-1247` `a0f1368c9` の dev 版)**: §1.1247。左の鍵のタップは、マウスが画面の中央で 10/10、鍵の上で 10/10、再生中 6/6 (前の版は中央で 0/10)。マウスのクリックと操作バーの表示も期待どおり。合成タッチ 70 ms で、指では試していない。報告書は `C:\home\mimageviewer-subpc\v660-1247\results\subpc2\report.md`。
- **確認 9 (サブ PC2 の Claude、2026-12-24、master `2e8a711ad` の dev 版)**: 22 項目のうち期待どおり 14、条件つき 1、未実施 7 (B のパスワード付き PDF §1.1244・§1.1242。パスワードの入力に利用者の返事が要るため)。音は聞いていない。報告書は `C:\home\mimageviewer-subpc\v660-i\results\subpc2\report.md`。
  - 欄を固定したままのシーク (§1.1253): 両方固定で、載せて動かす 211 コマと、つまんで動かす 361 コマのすべてで欄が残り、映像の左右の端も動かない。片側だけの固定・端のピンとブックマーク・別ウィンドウも期待どおり。条件つきの 1 件は、ストリップの画像の無い端で見本が出ないこと (前の版 `fbd423511` も同じ)。
  - 気づき: 一時停止中に欄の固定を切り替えると、次のシークで映像が 1〜2 コマ黒くなる。つまむ操作では今の版 5/5、前の版 0/5。矢印キーでは今の版 3/6、前の版 4/5。再生中につまむと 23 回で 0 回。元の現象は前の版にもある。原因は調査中 (§1.1253 の担当)。後で §1.1257 として直した (確認 10)。
  - 名前を変えた後の復元 (§1.1227)、「全解除」(§1.1255)、ライセンスの全文と消しゴム (§1.1214) は期待どおり。全文の枠が低いのは §1.1256。消しゴムの跡に薄い模様が残るが、新旧のモデルの出力は合成入力 36 件で同じ (担当の実行)。
- **確認 9 の B (サブ PC2 の Claude、2026-12-24、master `2e8a711ad` の dev 版)**: パスワード付き PDF (§1.1244・§1.1242)。7 項目とも期待どおり (各 1 回)。これで確認 9 は全項目が済んだ。報告書は確認 9 と同じ `report.md`。
  - 保存した 2 冊の絵が両方出て、起動し直しても残る。固定した絵も出る。「正しくありません」は、間違えた値を入れたときと、保存済みが外れたときだけ出る。別の PDF を取り消して戻っても、「保存しない」で開いた PDF の続きを読める。120 冊の一覧を送っても止まらない。
  - 気づき: 「保存しない」で開いた本と、開いていない本は、絵が出てもページ数が出ない。保存した本には出る (§1.1261)。
  - §1.1244 で変えなかったこと (前からある、コードの読み): 履歴とコレクションからの入力の間違いでは「正しくありません」が出ない。保存の鍵がドライブ文字を含まないので、別ドライブの同じパスの PDF は同じ保存値になる。MCP の一覧 (`src/agent_ipc/folder.rs`) は PDF のページ数を出す時に `password_required` を見ない。
- **確認 10 (サブ PC2 の Claude、2026-12-24、`claude/video-swap-wait-1257` `9dc0e6a2d` の dev 版)**: §1.1257。一時停止中に欄の固定を切り替えた後の最初のシークで、映像が消えたコマは、矢印キー 10 回・つまむ 10 回とも 0 (直す前は 20/20)。再生中の切り替えと別ウィンドウとの行き来でも 0。毎秒約 32 枚の録画なので、これより短い消えは見分けられない。報告書は `C:\home\mimageviewer-subpc\v660-k\results\subpc2\report.md`。
- **確認 11 (サブ PC2 の Claude、2026-12-24、`claude/detached-archive-dialog-1259` `c16f43d2e` の dev 版)**: §1.1259。「複数ウィンドウ」で未変換の 7z を開くと、変換の確認・変換中・エラーの窓が別ウィンドウの中に 1 つ出て、どの閉じ方も期待どおり (前の版 `2e8a711ad` では 3/3 で出ない)。見ていないのは、パスワードの窓、変換中の「キャンセル」、別ウィンドウを複数開いた場合。報告書は `C:\home\mimageviewer-subpc\v660-m\results\subpc2\report.md`。
  - 気づき: 7z の変換中の窓が「0%」のままになる件と、エラーの英語の文は §1.1260。
- **取り込み (2026-12-24)**: §1.1257 と §1.1259 を利用者の了承で v6.6 に入れ、master に取り込んだ (`5632aaa1b`)。
- **自動テスト**: 直しがそろった master の lib 全件 (`5942e91c4`、2026-12-24) 28,438 件すべて成功、206 件 skip (1,391 秒)。実行中に docs だけのコミットが入ったので、使い回し用の成功記録は残っていない (製品とテストのソースは同じ)。前の回 (`fbd423511`、28,381 件) で失敗した `history_parent_1473::section1473_image_book` は、この回と、その 39 件だけの 4 回の流し直しで成功した。前の回の失敗の原因は確かめていない。
- **1 回目の配布ビルドの検査 (`0a3bc6243`、2026-12-24)**: cargo check・clippy・warning の検査は成功。全体テスト 31,014 件のうち 31,012 件成功、2 件失敗、170 件 skip。失敗は「新機能の紹介」の暗い配色の見本画像の更新漏れで、画像を更新した後は 48 / 48 件成功 (`f148b9658`)。途中で止まって流れなかった doc テストと、同梱している egui・epaint・egui-winit・egui-wgpu・eframe のテストは別に流し、すべて成功。
- **test-script 版の lib 全件 (`f148b9658`、2026-12-24)**: 28,682 件のうち 28,681 件成功、1 件失敗、163 件 skip (1,579 秒)。失敗は `ai_colorize_exact_material_observers_hash_once_with_many_stale_entries` で、診断用のビルドだけにある確認の計算が 1 回増えるため (60 回中 60 回同じ結果、通常のビルドでは成功)。製品の不具合ではなく、公開の後にテストの期待を直す。
- **1 つ目の候補 (`f148b9658`、配布しない)**: インストーラと単体 exe 版まで作って署名し、ポータブル版の署名で SimplySign の期限切れにより停止。その後 §1.1264 を足すことにしたので、作り直す。
- **ReleaseChecks (1 つ目の候補のキット `relcheck-f148b9658-20261224-023148`)**: サブ PC は事前確認で NOT_READY (Claude の窓が前面でなかった)。サブ PC2 (ノート PC) の run `release-checks-20261224-025348-a3d7b6f2` は FAIL: 7 項目 PASS、perf-cached は PASS_WITH_WARNINGS、perf-uncached の最初の描画の間隔が 639 ms で上限 500 ms を超過、複数ウィンドウの 2 項目は未実施。公開済みの v6.5.0 のキットも同じノート PC で FAIL (perf-cached 647 ms) だったので、v6.6.0 で新しく起きたものではない。合否はサブ PC での結果で決める。
- **確認 12 (サブ PC2 の Claude、2026-12-24、報告書は `C:\home\mimageviewer-subpc\v660-n\results\subpc2\report.md`)**: §1.1259 の続き。別ウィンドウで開いたパスワード付き RAR の入力の窓は 1 回だけ出て、キャンセルと Esc で閉じる。パスワード付き 7z は「対応していません」と出る。変換中のキャンセルは約 0.14 秒で閉じる。進み具合は増える。2 冊開くと、2 つ目の別ウィンドウにだけ出る。パスワードの入力そのものは未確認。
- **§1.1264 を追加 (2026-12-24、利用者決定「固まる問題はv6.6で治したいと思います」)**: 検索欄に文字があり × ボタンが出ている間、毎フレーム egui の Context を読む処理の中で、もう一度同じ Context を読んでいた (`src/ui_history_field.rs`)。別のスレッドが描き直しを頼むのと重なると、互いに待って固まる。v6.0.0〜v6.5.0 に入っていた。テスト中に見つけた失敗から、コードを読んで見つけたもので、その失敗がこの行によるものかは確かめていない。利用者からの報告を探してはいない。窓の番号を先に読む形に直し、同じ形をソースから探す見張りのテストを広げた (`c3d358ec7`)。Astra と agy のレビューはどちらも ACCEPT。
- **公開の対象 (2 つ目の候補、`54dec879a`)**: 1 つ目の候補 `f148b9658` に §1.1264 を足したもの。§1.1264 の関連テスト 424 件成功 (`c3d358ec7`)、Astra・agy とも ACCEPT。1 つ目の候補のインストーラ (SHA-256 `ca3d2699…`) は配布しない。
- **自動テスト (`54dec879a`、12-24 15:36〜16:29)**: `test-full.ps1` 成功。workspace 31,014 件成功・170 件 skip (2,051 秒)、vendor の egui 297・epaint 112・egui-winit 86・egui-wgpu 58・eframe 70 (1 件 skip) と 72、clippy・警告の検査・portable の確認・viewer context の監査も通過。
- **ReleaseChecks (サブ PC、`54dec879a`)**: 1 回目 (キット `relcheck-54dec879a-20261224-063624`、run `release-checks-20261224-100424-a868fd0e`) は FAIL。perf-cached の 170.0 ms の間隔が「説明の付かないもの」に数えられた。原因は判定スクリプトの丸め (0.807 - 0.806 が 2 進小数で 0.001 を超える) で、製品側の問題ではない。判定に 1e-9 の余裕を足し (`fix/relcheck-first-frame-rounding` の `0a9f0364e`、解析のテスト 119 件成功、Astra はこの行の直しを妥当と判断)、判定の 2 ファイルだけを替えたキット `relcheck-54dec879a-20261224-102323` (manifest `e1b1ecd151a9059378e5528aefb1dd1acaf0b1ee1eb13f863c6efb708fb52803`) で流し直した。run `release-checks-20261224-102554-d55500c7` は **PASS_WITH_WARNINGS** (EXIT 0)。perf の 163.0 / 166.0 ms は既知の起動時の間隔、複数ウィンドウの 2 項目は PASS。判定スクリプトの残りの境界 (709 行目ほか) は公開の後に直して master へ入れる。
- **署名・成果物** (入力 `54dec879a`、`build-dist.ps1 -SkipRustTests -PreserveRuntime -SkipVst3Bridge`、12-24 19:04〜20:07、exit 0): PE の依存とアイコンの検査 PASS。単体 exe・setup.exe・core・remote の署名は Valid でタイムスタンプあり、ポータブル版の PE 28 本もすべて Valid。SHA-256 は `mimageviewer.exe` `aecb0e555792e5580867ab35d3367e16200b47e8031f4a3395da7a71dff98941`、`mImageViewer_setup.exe` (183,993,616 bytes) `1720ffdc237d187672096f56b2a6210b5ff779cfa94cfa7135d05ab6d065ab22`、`mImageViewer_portable_v6.6.0.zip` `0a40ae11b78365b05ecc982fda9eed8c9a9f30e2a879d0e05ca4933b88fc9f4c`、`mImageViewer_installer_v6.6.0.zip` (183.5 MB) `4cac7d4a1e829ab9bd975c20d9466f64524a7def0fd48b6d3afaf94b608708b8`。
- **VirusTotal**: 省略。VST3 host と mIV Sound は変更なし。再署名のみ。
- **確認 12 の残り (サブ PC2 の Claude、12-24 夜、master `5632aaa1b`)**: パスワード付き RAR に間違ったパスワードを入れると窓に残って「パスワードが正しくありません」と出る。続けて正しい値を入れると同じ別ウィンドウで開き、開き直しでは聞かれない。すべて読みどおり。
- **インストーラの確認 (利用者、12-24 夜)**: 起動と版・左パネルの固定・シーク中のパネルと映像の大きさ・検索欄・音楽のクリック・「全解除」は「１～６は大丈夫そうです」。「複数ウィンドウ」で変換が要る書庫を開く項目は「未確認ですが大丈夫だと思う」(サブ PC2 の確認は済み)。気づいた点は §1.1269 (前の版からの問題、v6.7)。
- **公開 (2026-12-24 夜、利用者の了承「１～６は大丈夫そうです。７は未確認ですが大丈夫だと思うので、公開を進めてください。」)**: タグ `v6.6.0` と `main` を 1 回の push で `54dec879a` へ (配布ビルドの入力と同じ)。GitHub の CI は success。リリースの下書きを作っている途中で、利用者の「すいません、公開すこしまってください」により止めた (この時点でタグと main は送り済み、リリースは下書きのままで利用者には見えていない)。約 1 時間後の「公開を再開」で、残りの単体 exe を足し、資産 4 点の大きさ・digest と本文が手元と一致するのを照合してから公開した。`releases/latest` は v6.6.0、ダウンロード 3 点は 200 でサイズ一致。
- **mikage.to**: `deploy-site.ps1 -Apply` で 24 ファイル、サーバ側のハッシュ一致。`verify-site.py` は 447 件中 446 件一致 (残りは想定どおりの `.htaccess` の 403)。
- **Microsoft Store**: setup.exe を R2 `https://dl.mikage.jp/mimageviewer/v6.6.0/mImageViewer_setup.exe` に置き、200・サイズ・SHA-256 の一致を確認。6.5.0 が審査中のため、**6.6.0 の申請は見送り** (利用者 2026-12-24:「MS Storeは前のがまだレビュー中なので今回はスキップします」)。
- **Vector**: `mImageViewer_installer_v6.6.0.zip` (183.5 MB) を利用者が申請済み (12-24)。
- **X**: 告知を利用者が投稿済み (12-24)。

## v6.5.0 (公開作業 2026-12-22)

- **対象**: マニュアルに質問する (§1.1124)・AI 着色 V6 (§1.1156)・先頭から前の本へ戻る (§1.1069)・動画のサムネイルのホバー再生 (§1.1079)・閲覧の窓の間もメインを最小化のまま (§1.1119)・音声の全曲解析の負荷 (§1.1162)・ほか §1.1165〜§1.1169 と「このページの色味」の行の修正 (CHANGELOG の v6.5.0、利用者が 12-22 に承認)。
- **配布ビルドの入力**: master `a2053c3b7` (作り直し。ビルドは `ce72716a6` で始め、その後のコミットは docs の 1 件だけ)。1 回目の配布ビルド (`1e336898f`、下の「1 回目の配布ビルド」) の上に、利用者がインストーラ版で見つけた「マニュアルに質問」の窓が縦に伸び続ける件の直し (`6f64cf25a`、Astra 2 回目 ACCEPT) だけを足した。§1.1194 (AI 着色の最終段のドラッグのちらつき) も一度取り込んだ (`300e496e1`) が、2 回目の配布ビルドの lib 全件で 9 件失敗したため、利用者の判断 (「ではv6から外してリリースしようとおもいます。作り直しをお願いします。」) で取り消した (`a84d2d76f`)。§1.1194 は v6.6 へ。`1e336898f` との差は `src/ui_dialogs/help_ask.rs` とスナップショット 2 枚と docs だけ。
- **依存**: 上げていない。`check-dependency-updates.ps1` (12-22) で FFmpeg・LibRaw・ONNX Runtime・DirectML・VST3 SDK・Rust は最新。PDFium は chromium/8218 が出ている (手元は 8206)、egui 一式 0.38.1・クレート 32 件・mIV Sound の上流 v0.23.0 とともに公開日には上げず見送り。Cargo.lock は v6.4.0 から差あり (機能追加に伴うもの)。VST3 host は v6.4.0 から変更なし (`git diff v6.4.0 HEAD -- crates/vst3-host` は空)。
- **panic.log**: `check-panic-log.ps1` は 18 種 55 件すべてに処理が記録済みで OK。
- **ReleaseChecks (サブ PC の Claude が実行、2026-12-16 の常設の了承)**: 作り直しの版のキット `relcheck-a2053c3b7-20261222-130610` (manifest `401b1c7f902909fdb460ec3c26b4a6173cc884c29122afa23c2a4556b08b64bb`)。診断ビルドは `ce72716a6` で作り、キットは `a2053c3b7` (差は docs の 1 件だけ) で作った。キットの source fingerprint (`42fe37d0…a067`) は診断ビルドと一致 (サブ PC の Claude の確認、メイン PC で `git diff --stat ce72716a6 a2053c3b7` は `docs/next-release-backlog.md` だけ)。事前確認 READY、本番 run `release-checks-20261222-130752-9e58f16e` は PASS_WITH_WARNINGS (終了コード 0)、メイン PC の `Receive-ReleaseCheckResult.ps1` で照合済み。perf 以外の 7 ケース PASS (トレイを閉じるケースは 0.20/s・0.13/s)。perf の 2 ケースは p95 32.0 ms、100 ms 超の gap は known-startup-first-frame の 1 件ずつ、説明のつかない gap 0。pre_grid の p50/p95/max は cached 0.169 / 0.219 / 1.250 ms、uncached 0.169 / 0.216 / 3.380 ms。警告は drawn <16 ms の比率 (これまでと同じ)。途中の `6f64cf25a` のキット `relcheck-6f64cf25a-20261222-113539` も PASS_WITH_WARNINGS だったが、その版は §1.1194 を含むため採らない。
- **自動テスト**: 作り直しの配布ビルドの test-full (`ce72716a6`) は workspace 30,468 件成功・167 件 skip (1,858 秒)、ほかの群も全成功、警告の検査も通過 (基準より 14 件減)。2 回目の配布ビルド (`6f64cf25a`、§1.1194 入り) の test-full は 30,480 件成功・9 件失敗 (`pipeline_cache_refactor_tests` 7 件・`prepare_boundary_tests` 1 件・`retained_material_entry_tests` 1 件、どれも §1.1194 由来。カラー化の担当が §1.1194 のブランチ単体でも同じ 9 件の失敗を確かめた) で止まった。
- **署名・成果物** (`build-dist.ps1 -PreserveRuntime -SkipVst3Bridge`、2026-12-23 00:08 完了、利用者が SimplySign にログインし直した): 単体 exe・setup.exe・portable の exe は Authenticode の署名が Valid でタイムスタンプ付き。PE 依存の閉包 (vcrt-pe、portable 36・installer 1) と app icon の検査、vst3-identity の照合も通過。ProductVersion 6.5.0.0。SHA-256: `mimageviewer.exe` `344b6e0a998a804a43453419317011a5411b7e3db2414daada3695da0b21fc69` (539,732,568 bytes)、`mImageViewer_setup.exe` `813dc4fd35a04b3a5bfac8291f70cd4e7a51e1279b8799e6421f5a8173942101` (176,230,232)、`mImageViewer_portable_v6.5.0.zip` `af48ed6cc2cc72f37a606310fd5263842022879b0aa48249b4f005e9c4d8783e` (206,943,631)、`mImageViewer_installer_v6.5.0.zip` (Vector 用、setup.exe + readme.txt) `1702c9b18b84f7f53a088982c0277de6003ad4cf734e8b756e5acaecbcbf6645` (175,765,712)。公開日は利用者の判断で 12-22 のまま (「では22日のままで出すことにしましょう」)。
- **VirusTotal**: 省略。VST3 host は変更なし (`-SkipVst3Bridge`、vst3-identity の照合を通過)。再署名のみ。
- **1 回目の配布ビルド (取り下げ)**: 入力 `1e336898f`、2026-12-22 16:18 完了。ReleaseChecks はキット `relcheck-dc8e49fd0-20261222-014655` (run `release-checks-20261222-034110-30d9962f`、PASS_WITH_WARNINGS)。test-full は 30,464 件成功・167 件 skip。利用者がインストーラ版で「マニュアルに質問」の窓がマウスを動かすたびに縦に伸びる件を見つけ (12-22)、作り直した。当時の記録: キット `relcheck-dc8e49fd0-20261222-014655` (manifest `fb79bd27217e2fc7b48bbce64d9eab0ff82c18b82490085d1e3b1934ef58ff17`)。キットを作る前に、relcheck root の `vendor\vlm-worker\mimageviewer-vlm.exe` が古く `prepare-portable-smoke.ps1` が止まったため、メイン PC の vendor の現行品に入れ替えた。1 回目の事前確認は NOT_READY (サブ PC の Claude の報告: エクスプローラーの「システム トレイ オーバーフロー ウィンドウ」が前面を取り続けた)。利用者がサブ PC で通知を止めて小窓を閉じ、サブ PC の Claude に直接「閉じた。流して」と伝えて 2 回目を流した。事前確認 READY。本番 run `release-checks-20261222-034110-30d9962f` は PASS_WITH_WARNINGS (終了コード 0)、メイン PC の `Receive-ReleaseCheckResult.ps1` で照合済み。perf 以外の 7 ケース PASS (更新の頻度 0/s、トレイを閉じるケースは 0.33/s・0.20/s)。perf の 2 ケースは p95 32.0 ms、100 ms 超の gap は起動直後の最初のフレームの 1 件ずつ (known-startup-first-frame、上限 500 ms 以内)、説明のつかない gap 0。pre_grid の p50/p95/max は cached 0.168 / 0.218 / 10.518 ms、uncached 0.167 / 0.213 / 2.552 ms。警告は drawn <16 ms の比率 0% (これまでと同じ)。cached の pre_grid の最大 10.518 ms は 12-21 の `daf80a15c` (1.2675 ms) より大きい (サブ PC の Claude の報告、p50・p95 は同じくらいで判定には響かない、原因は未調査)。 / test-script 版の lib 全件 (`dc8e49fd0`) 28,132 件成功・160 件 skip (1,464 秒)。`1e336898f` で警告の検査 OK (57 件) と `numeric_input_tests` 6 件成功。配布ビルドの test-full (`1e336898f`) は workspace 30,464 件成功・167 件 skip (1,735 秒)、ほかの群も全成功。1 回目の build-dist は test-full の警告の検査 (増加 1 件) で止まり、上の修正の後に流し直した。 / (`build-dist.ps1 -PreserveRuntime -SkipVst3Bridge`、2026-12-22 16:18 完了、利用者が SimplySign にログイン): 単体 exe と setup.exe は Authenticode の署名が Valid。PE 依存の閉包 (vcrt-pe、portable 36・installer 1) と app icon の検査、vst3-identity の照合も通過。ProductVersion 6.5.0.0。SHA-256: `mimageviewer.exe` `88d344f7f62ef9188f6510fd9888ee1fbf6987814fa6042e2353f76557b36d68` (539,714,136 bytes)、`mImageViewer_setup.exe` `603ca07300661456a122f6c8f5073022cbd43f645fb26fc2d06d0792cbcb908a` (176,193,912)、`mImageViewer_portable_v6.5.0.zip` `a0065c574c452f545dc412cc2e53b7ccddca4447d5dcfb3ad248ea984e7dd7f0` (206,969,550)、`mImageViewer_installer_v6.5.0.zip` (Vector 用、setup.exe + readme.txt) `d158cfbcc25b11672413257ee4c489e064c04d734f95d617ad93cac35fc84375` (175,729,047)。
- **確認**: 利用者がインストーラ版で確認 (2026-12-23、利用者の言葉: 「マニュアル動作大丈夫そうです。カラー化も想定通りですね。リリースをお願いします。」)。インストール後の初回の起動で、ランチャーが `runtime\6.5.0\mimageviewer-mcp.exe` を書き出せず「アクセスが拒否されました (os error 5)」が出た (利用者の報告)。1 回目の配布ビルドの同じ版の `mimageviewer-mcp.exe` が、利用者の Codex のデスクトップアプリの MCP の接続で動いていたため (プロセスの親は `codex.exe` → `mimageviewer.exe --mcp`)。同じ版番号で入れ直したときだけ起き、版が上がる通常の更新では別のフォルダになる。
- **公開 (2026-12-23 未明、公開日の表記は利用者の判断で 12-22 のまま)**: タグ `v6.5.0` と `main` を 1 回の push で `863f2ef7b` へ (`a2053c3b7` の後は記録の docs の 1 コミットだけ)。push 前の検査 (fmt) は通過。GitHub Release v6.5.0 を公開し、latest。本文は CHANGELOG の v6.5.0 (5,534 バイト)。添付 4 点の大きさは成果物と一致。`releases/latest/download/` の DL 3 点は 200 で大きさ一致。
- **mikage.to**: `htdocs/mimageviewer/sozai/` に、どのページにも使っていない元のスクリーンショット 15 枚が入っていて、deploy-site が新しいファイルとして上げようとした。上げずに、git の HEAD を書き出した場所 (15 枚を除く) から `deploy-site.ps1 -Apply` を流した (28 ファイル、サーバ側の SHA-256 一致)。`verify-site.py` は 432 件中 431 件 OK (`.htaccess` の 403 は想定どおり)。15 枚は利用者の判断 (「もう不要なファイルです」) で repo から消した (`40b2d02bc`)。
- **Microsoft Store**: 6.5.0 を申請する (利用者「MS Store も前のレビューが通っていたので更新したいとおもいます」)。Store 用 setup.exe を R2 `https://dl.mikage.jp/mimageviewer/v6.5.0/mImageViewer_setup.exe` に配置 (200・大きさ一致・配信 sha256 一致)。Windows Sandbox での起動確認をサブ PC に依頼した。 パッケージの検証が終わり、**利用者が申請を提出済み (2026-12-23 夜)**。審査の結果待ち。
- **Vector**: `mImageViewer_installer_v6.5.0.zip` (176 MB、200 MB 以下なので直接アップロード) を利用者がアップロードする (12-23 未明は Vector がメンテナンス中のため、後日)。**申請済み (利用者、2026-12-23 夜「Vectorの申請が終わりました」)**。

## v6.4.0 (公開作業 2026-12-20)

- **対象**: ループアニメーション (§1.1094)・音声の出力先と WASAPI 排他・エフェクトの一時解除・A-B リピート・動画の操作行の「…」メニュー・進み具合の表示・クリックで再生の設定・付箋の書き方・標準モデルの TensorRT 化・マニュアルの目次・不具合の修正 12 件 (CHANGELOG の v6.4.0、利用者が 12-20 に承認、TensorRT パックの更新の補足を利用者の指示で追加)。
- **配布ビルドの入力**: master `c8340853b`。`6e8335fd2` (ループアニメーションの追加修正の取り込み・版番号 6.4.0・サイトマップ 229 URL) の上に、build-dist の警告の検査で止まったループアニメーションのテストのコードの警告 7 件 (使っていない import・何もしない `drop`・古い関数の呼び方) を直した 1 コミット。製品のコードは `6e8335fd2` と同じ。
- **依存**: 上げていない。`check-dependency-updates.ps1` で PDFium・FFmpeg・LibRaw・ONNX Runtime・DirectML は最新。egui 一式 0.38.1・クレート 28 件・mIV Sound の上流 v0.23.0 は公開日に上げず見送り。Cargo.lock は v6.3.0 から差あり (機能追加に伴うクレートの追加・入れ替え、新しい版の 15 件)。VST3 host は v6.3.0 から変更なし (`git diff v6.3.0 HEAD -- crates/vst3-host` は空)。
- **panic.log**: `check-panic-log.ps1` は 18 種 55 件すべてに処理が記録済みで OK。
- **自動テスト**: master の lib 全件 (`6e8335fd2`) 27,513 件成功・154 件 skip (1,521 秒)。test-script 版の lib 全件 (`6e8335fd2`) 27,698 件成功・154 件 skip (1,470 秒)。`c8340853b` で警告の検査 OK (62 件) と `ui_loop_anim::` 272 件成功。配布ビルドの test-full (`c8340853b`) は workspace 29,975 件成功・161 件 skip、ほかの群も全成功。1 回目の build-dist は test-full の警告の検査 (増加 7 件) で止まり、上の修正の後に流し直した。
- **ReleaseChecks (サブ PC の Claude が実行、2026-12-16 の常設の了承)**: 1 回目のキット `relcheck-6e8335fd2-20261220-024717` は事前確認が NOT_READY (サブ PC の Claude の報告: Adobe Creative Cloud Desktop が前面を取り続け、mIV の窓が 20 秒前面にならなかった)。本番は流さず、入力が `c8340853b` に変わったのでキットを作り直した。2 回目のキット `relcheck-c8340853b-20261220-053527` (manifest `73e9e93eef7c20bcc46ca795235572689a319dafff61133092780caf6b09f2b0`、scripts `5f5384e5f`) は、利用者が Creative Cloud の窓をよけてから送った (利用者の言葉「よけたので送って」)。事前確認 READY。本番 run `release-checks-20261220-055223-dabf5e93` は PASS_WITH_WARNINGS (終了コード 0)、メイン PC の `Receive-ReleaseCheckResult.ps1` で照合済み。7 ケース PASS。perf の 2 ケースは 256 フォルダ・Ctrl+Down 5 回・検索が完了、100 ms 超の gap 0 件、pre_grid の p95 は 0.332 / 0.348 ms。警告は drawn <16 ms の比率 0% (p95 32〜33 ms、これまでと同じ)。
- **署名・成果物** (`build-dist.ps1 -PreserveRuntime -SkipVst3Bridge`、2026-12-20 14:30 完了、利用者が SimplySign にログインして依頼「今SimplySignログインしたので、ビルドおねがいします」): 単体 exe と setup.exe は Authenticode の署名が Valid。portable の中の exe・DLL も署名済み。PE 依存の閉包 (vcrt-pe、portable 36・installer 1) と app icon の検査、vst3-identity の照合も通過。ProductVersion 6.4.0.0。SHA-256: `mimageviewer.exe` `2e51c5a5e5cb6107c7e6bc70963eb07284dcba94df8d80d5560f209c28f7a419` (547,157,080 bytes)、`mImageViewer_setup.exe` `f44be23fea0df6720491cbf80682cbf4e50b4692993b37993e739159082e67f7` (183,230,120)、`mImageViewer_portable_v6.4.0.zip` `c0e7a50bcb92bc4b89d1ad3053f806fbb459cc91e5994225759be7f79e5b1cc1` (205,952,203)、`mImageViewer_installer_v6.4.0.zip` (Vector 用、setup.exe + readme.txt) `c83f2bba5a396c770e9b4a6193b4334e84139908ece94f2ccd5f69de7be62b10` (182,767,663)。
- **VirusTotal**: 省略。VST3 host は変更なし (`-SkipVst3Bridge`、vst3-identity の照合を通過)。再署名のみ。
- **確認**: 利用者がインストーラ版で確認 (2026-12-20、利用者の言葉: 「インストール試しましたが大丈夫そうです。公開を進めてください。」)。
- **公開 (2026-12-20)**: タグ `v6.4.0` と `main` を 1 回の push で `22ef22758` へ (`c8340853b` の後は docs の 2 コミットだけ)。push 前の検査 (fmt) は通過。GitHub Release v6.4.0 を公開し、latest。本文は CHANGELOG の v6.4.0 の節 (5,266 bytes、8 KB 以内なので短縮版は作らない)。資産 4 点の digest が手元の SHA-256 と一致。`releases/latest/download/` の 3 点は 200・大きさ一致。mikage.to に 44 ファイルを反映 (サーバ側の SHA-256 一致、新規は `manual/loop-animation.html`)、verify-site 456/457 (`.htaccess` の 403 のみ)。製品ページは v6.4.0・2026-12-20。
- **Microsoft Store**: 利用者の判断待ち (区切りの良い版で申請。6.3.0 は 12-17 に申請済み)。
- **Vector**: `mImageViewer_installer_v6.4.0.zip` (174 MB、200 MB 以下なので直接アップロード) を利用者がアップロードする。

## v6.3.0 (公開作業 2026-12-16〜17)

- **対象**: 付箋ボードの画像への書き込み (§1.1113)・数値欄の打ちかけの値 (§1.1031)・AI アップスケールのモデルの初回取得と持ち込み (§1.1051・§1.1072・§1.1073)・書庫の自動キャッシュ (§1.1078、§1.1065 も)・外部アプリへ戻る (§1.463)・アニメーション WebP の先行再生 (§1.1082)・Remote の読んだ位置 (§1.1084)・動画のホイールのシーク (§1.1098)・タグの折り返し (§1.1095)・AI 状態の枠 (§1.1086)・runtime の掃除 (§1.1081 の残り)・小さな不具合 6 件 (§1.1017・1019・246・640・1011・1013)・依存の更新 (§1.1070・§1.1071) (CHANGELOG の v6.3.0)。
- **配布ビルドの入力**: master `a30195f84` (環境設定の窓がユーザーモデルの画面の下で薄くなる件の取り込み)。その後のコミットは docs だけ。
- **依存**: 上げた (§1.1070: PDFium 8179→8206・Rust 1.100.1・クレート 60+3 件、§1.1071: egui 一式 0.37→0.38)。`git diff --quiet v6.2.0 a30195f84 -- Cargo.lock rust-toolchain.toml .cargo` が差ありのため、上流の確認を省かずに全部流した: setup-pdfium check (8206 最新)・generate-pdfium-license --check (一致)・setup-ffmpeg check (DLL の ProductVersion n7.1.5-16-g9a4bb2c579-20260816 が VERSION・製品ページと一致、ソースの sha256 も一致)・setup-libraw check (0.22.3、ソースの sha256 一致)・setup-libavif check (1.4.2 / dav1d 1.5.3 最新)。Susie の worker を作り直した。ONNX Runtime の確認 OK。VST3 host は v6.2.0 から変更なし。サイトマップは最新 (228 URL)。
- **panic.log**: `check-panic-log.ps1` は 18 種 55 件すべてに処理が記録済みで OK。
- **自動テスト**: test-script 版の lib 全件 (`a30195f84`) を 2 回流し、どちらも 26,567 件中 1 件だけ落ちた。1 回目は `app::tests::audio_favsearch_sidecar_tests::favorite_search_worker_installs_sources_before_loading_and_requeries_on_refresh` の TIMEOUT (単体で 30 回連続成功)、2 回目は `app::archive_inner_book_s2::section1675_inner_resume_fence_across_composition_wait` の FAIL (0.387 秒、単体で 40 回連続成功、時機に依存する既知の fixture)。それぞれ他方の回では成功。利用者の判断でまれな失敗として扱い、§1.1123 (v6.4) に起票。配布ビルドの test-full は workspace 28,802 件成功・157 件 skip、ほかの群も全成功。
- **ReleaseChecks (サブ PC の Claude が実行、利用者了承「サブPCでReleaseChecks流してOKです」)**: キット `relcheck-a30195f84-20261216-132341` (manifest `be69ddfad9dab0dec5b594494d87d0ffd48d99f9e3024920b30dcb23b21e71d4`)。事前確認 READY。本番 run `release-checks-20261216-134427-669c5242` は PASS_WITH_WARNINGS (終了コード 0)、メイン PC の `Receive-ReleaseCheckResult.ps1` で照合済み。7 ケース PASS。perf の 2 ケースは 256 フォルダ・Ctrl+Down 5 回・検索が完了、100 ms 超の gap 0 件、pre_grid の p95 は 0.348 / 0.342 ms。警告は drawn <16 ms の比率 0% (p95 32〜33 ms、これまでと同じ)。
- **署名・成果物** (`build-dist.ps1 -PreserveRuntime -SkipVst3Bridge`、2026-12-17 01:21 完了、利用者了承「はい。ビルドを初めてください」): 単体 exe・setup.exe・portable の exe は Authenticode の署名が Valid でタイムスタンプ付き。portable の中の exe・DLL もすべて Valid。PE 依存の閉包 (vcrt-pe) と app icon の検査も通過。ProductVersion 6.3.0。ライセンスの文書 7 点 (PDFium・LibRaw・zlib・libjpeg-turbo・libavif・dav1d・libyuv) は portable にあり、インストーラの設定にも 7 点。SHA-256: `mimageviewer.exe` `78a532fb115e72efe1fc88aff45f7d672ab7640999b7462367992285c9a964ab` (523,096,664 bytes)、`mImageViewer_setup.exe` `72e49ac783660d988d8ac8254cf342aba66c2566a8a48922dc8ae66c399f110d` (167,173,104)、`mImageViewer_portable_v6.3.0.zip` `81f5aa43c6d5c8ea2204269915c502d9959acced791b309853080ffd66ea835d` (204,667,143)、Vector 用 `mImageViewer_installer_v6.3.0.zip` `54d3601ebe1824436bccd7e2d0b965df9c61a5766d3c0d55d72436e410b84f3c` (166,706,281)。
- **VirusTotal**: 省略。VST3 host は変更なし (`git diff v6.2.0 HEAD -- crates/vst3-host` は空、`-SkipVst3Bridge`、build-dist の vst3-identity の照合を通過)、mIV Sound は 0.19.0-miv.1 のまま (vendor は 11-26 から不変)。再署名のみ。
- **確認**: 利用者がインストーラ版で確認 (2026-12-17、利用者の言葉: 「インストール大丈夫そうです。公開を進めてください。」)。
- **公開 (2026-12-17)**: タグ `v6.3.0` と `main` を 1 回の push で `4e6f6dda5` へ。push 前の検査は利用者の判断で省いた (`PUSH_SKIP_CHECKS=1`、利用者の言葉「はい、検査を省いてpushしてください」。製品のコードは build-dist の入力と同じで、整形とポータブル版のコンパイルは取り込みと build-dist で通過済み。clippy と警告の増加の検査は公開の後に master で流す)。GitHub Release v6.3.0 を公開し、latest。資産 4 点の digest が手元の SHA-256 と一致。`releases/latest/download/` の 3 点は 200・大きさ一致。mikage.to に 29 ファイルを反映 (サーバ側の SHA-256 一致)、verify-site 452/453 (`.htaccess` の 403 のみ)。bash から deploy-site を流すと `sozai/` の日本語名の 15 枚が「new」と出たが、文字化けによる誤りで、PowerShell から流すと出ない (サーバには既にある)。
- **省いた検査を公開の後に master で流した結果 (2026-12-17)**: ポータブル版の `cargo check` は成功。`cargo clippy --all-targets` は deny の lint `char_indices_as_byte_indices` で 7 件のエラー (`src/ui_main.rs` の §1.1031 のテスト、文字の位置をバイトの位置に使う書き方)。警告の検査は増加 7 件 (`src/remote_ipc/container.rs` の §1.246 で使われなくなった関数 6 件、`src/ui_fullscreen/page_turn/input_regression_tests.rs` の `turning` 1 件、どちらも `dead_code`)。どれもテストのコードか使われない関数で、製品の挙動には関わらない。v6.4 の開発中に `fix/clippy-v630` で直す (push 前の検査は同日に test-full へ移したので、直さないと次の全体のテストが止まる)。
- **Microsoft Store**: 6.3.0 を申請する (6.2.0 はパッケージの検証まで済んでいたが、利用者の判断で 6.3.0 で申請)。Store 用 setup.exe を R2 `https://dl.mikage.jp/mimageviewer/v6.3.0/mImageViewer_setup.exe` に配置 (200・大きさ一致・配信 sha256 一致)。クリーンな Windows での起動確認 (サブ PC の Claude が Windows Sandbox で、v6.2.0 と同じ wsb の版だけを変えて実行、2026-12-17 01:41〜01:50): install exit 0 (約 17 秒)、1 回目 300 秒・2 回目 120 秒とも窓が出て一覧のまま、responding=False 0 回、panic 無し。v6.2.0 との違いは 2 回目の起動の `update_check: failed: ... releases/latest: status code 403` の 1 行 (理由はログから分からず、起動と一覧には影響なし)。Sandbox は閉じた。結果は `C:\home\mimageviewer-subpc\store630\results\`。パッケージの検証は利用者が開始 (12-17 未明)、終わったら利用者が申請する。X の告知は利用者が投稿済み。
- **Vector**: `mImageViewer_installer_v6.3.0.zip` を利用者がアップロードする (12-17 未明は Vector がメンテナンス中のため朝に)。

## v6.2.0 (公開作業 2026-12-14)

- **対象**: 操作の一覧を割り当てのある項目だけに絞る (§1.1042 の方針 1)・履歴の行ごとの × (§1.1074)・AI 着色の GPU メモリの目安と GPU メモリ不足の通知 (§1.1058)・「続きから」が効かない移動 (§1.1053)・動画の再生中に専用 GPU メモリが増え続ける (§1.1075)・本の移動の不具合 4 件 (§1.1064〜1067)・データフォルダより上のジャンクションで追加モデルが使えない (§1.1081) (CHANGELOG の v6.2.0)。
- **配布ビルドの入力**: master `37bc37dfd`。製品のコードは `d33b8e0ca` (版上げ `efebcb6bf`・サイトマップ `d33b8e0ca`) と同じで、`37bc37dfd` は ReleaseChecks の閾値の変更 (scripts と docs) だけ。
- **依存**: 上げない (利用者決定。PDFium・Rust・通常のクレートは §1.1070、egui 0.38 は §1.1071 で v6.2 の公開の後)。
- **panic.log**: `check-panic-log.ps1` は 18 種 55 件すべてに処理が記録済みで OK (2026-12-14)。
- **整形・警告**: `cargo fmt --all --check` OK。警告の増加は push 前の検査で確かめる。
- **自動テスト**: test-script 版の lib 全件 (`d33b8e0ca`) 25,896 件成功・130 件 skip (1,133 秒)。配布ビルドの test-full も通過 (workspace 28,083 件成功・137 件 skip、ほかの群も全成功)。
- **ReleaseChecks (サブ PC 担当がターミナル パネルから実行)**: 3 本流した。
  - 1 本目: キット `relcheck-d33b8e0ca-20261214-025016` (manifest `aa9cce92…6169`、利用者了承「先にリリースチェックお願いします」)。最初の事前確認は NOT_READY (サブ PC で Eagle が前面。利用者がサブ PC の会話で Eagle と Adobe の終了を指示)。流し直した本番 run `release-checks-20261214-043356-b9fb2eb5` は FAIL (終了コード 1)、`Receive-ReleaseCheckResult.ps1` で照合済み。perf の 2 ケースだけが raw `pre_grid.total_ms` p95 0.346 / 0.371 ms で、当時の閾値 0.3 ms を超えた。ほかの 7 ケースは PASS。段ごとの内訳では facet_filter_bar だけが v6.1 の記録より伸びていたが、`render_facet_filter_bar` は v6.1.0 から変更が無い。
  - 2 本目 (比較): v6.1.0 のキット `relcheck-b8e4bcb4b-20261212-143059` を同じ日に流し直した (利用者了承「リリースチェックの比較をお願いします」)。run `release-checks-20261214-060712-4bc13a93` も同じ 2 ケースが FAIL (p95 0.347 / 0.361 ms、12-12 の同じキットは PASS)。コードの差ではなく、サブ PC の日ごとの揺れと判断した。
  - 閾値の変更: 利用者の判断 (「閾値がシビアすぎるようでしたら緩める形で良さそうです」) で、p95 の上限を 0.3 ms から 0.5 ms に緩めた (`37bc37dfd`)。この閾値が見つけたい同期 I/O の退行は数 ms 単位のため。
  - 3 本目: 新しいキット `relcheck-37bc37dfd-20261214-113129` (manifest `681d11a1b8cde2b90eb89d69398f2b3b6bd9ee4e6257f929326da8fc72c891e0`、利用者了承「流してよい」。統括との会話で出た了承で、サブ PC の会話での直接の了承ではない)。事前確認 READY。本番 run `release-checks-20261214-113437-cb8492a1` は PASS_WITH_WARNINGS (終了コード 0)、`Receive-ReleaseCheckResult.ps1` で照合済み。静止中の 5 ケースは PASS。perf の 2 ケースは 256 フォルダ・Ctrl+Down 5 回・検索が完了、100 ms 超の gap 0 件、pre_grid の p95 は 0.352 / 0.353 ms。警告は drawn <16 ms の比率 0% (p95 32〜33 ms、これまでのサブ PC の記録と同じ傾向)。
- **署名・成果物** (`build-dist.ps1 -PreserveRuntime -SkipVst3Bridge`、2026-12-14 20:30 完了。1 回目は SimplySign のログインが切れていて、署名の事前確認で clean の前に止まった): 単体 exe・setup.exe・portable の exe は Authenticode の署名が Valid でタイムスタンプ付き。portable の中の exe・DLL もすべて Valid。PE 依存の閉包 (vcrt-pe) と app icon の検査も通過。ProductVersion 6.2.0。SHA-256: `mimageviewer.exe` `9046e2dcc1cf636f81799f1be517134ab7e885e40b8440a4898f1da303d5cfa4` (654,100,568 bytes)、`mImageViewer_setup.exe` `c3f4ae3e65f908c5cd4bf960b3e5017fbbaab63390d25320b95addc1c27486b9` (286,997,208)、`mImageViewer_portable_v6.2.0.zip` `f59e7f76bc0fce009c1b3fb07d38d198a94e2d0e19a86702ad760d859c274ab5` (340,977,337)。
- **VirusTotal**: 省略。VST3 host と mIV Sound は変更なし (`git diff v6.1.0..37bc37dfd -- crates/vst3-host vendor` は空、再署名のみ)。
- **確認**: 利用者がインストーラ版で確認 (2026-12-14、利用者の言葉: 「確認した」)。
- **公開 (2026-12-14)**: 利用者了承「公開してよい」。公開日を 12-16 から 12-14 へ直した (`dfbab3e72`、CHANGELOG・製品ページ 2 か所・マニュアルの更新履歴)。タグ `v6.2.0` と `main` を 1 回の push で `dfbab3e72` へ (push 前の検査を通過)。GitHub Release v6.2.0 を公開し、latest。資産 4 点の digest が手元の SHA-256 と一致 (Vector 用 zip `491038ced4111d0800e1023f6d2e20034fc1f3553e600ca04d843a99c18fc15d`、286,566,447 bytes)。`releases/latest/download/` の 3 点は 200・大きさ一致。mikage.to に 9 ファイルを反映 (サーバ側の SHA-256 一致)、verify-site 449/450 (`.htaccess` の 403 のみ)。
- **Microsoft Store**: 6.2.0 を申請する (6.1.0 は審査を通過、利用者の言葉「MS Storeレビュー通っていましたので、今回はMS Storeも更新したいとおもいます」)。Store 用 setup.exe を R2 `https://dl.mikage.jp/mimageviewer/v6.2.0/mImageViewer_setup.exe` に配置 (200・大きさ一致・配信 sha256 一致)。クリーンな Windows での起動確認 (サブ PC の Claude が Windows Sandbox で、v6.1.0 と同じ wsb の版だけを変えて実行、2026-12-14 21:19〜21:28): install exit 0 (約 26 秒)、1 回目 300 秒・2 回目 120 秒とも窓が出て一覧のまま、responding=False 0 回、panic 無し。Sandbox は閉じた。結果は `C:\home\mimageviewer-subpc\store620\results\`。Partner Center でのパッケージの更新は利用者が進めている。
- **Vector・X**: Vector の申請と X の告知は利用者が実施 (2026-12-14、利用者の言葉: 「Vector申請しました。」「Xもポストしました。」)。Vector は 200 MB を超えるとダウンロード依頼での申請になり、それ以下なら直接アップロードできる (利用者)。今回の zip は 286,566,447 bytes。

## v6.1.0 (2026-12-13)

- **対象**: 一覧の表示順で前の本を末尾から開く・操作のスクリプトの本移動 (§1.1040)・スタック表示の全画面送りの順 (§1.1045)・本移動の不整合 (§1.1047)・検索欄のカーソル (§1.1048)・警告の片付け (§1.1049)・閉じたときのページ一覧の一瞬の表示 (§1.1052)・AI 着色の案内と待ちの表示 (§1.1055〜1057)・変換した書庫の保存先 (§1.1014)・別ウィンドウの動画の描き続け (§1.1060)・性能ログの世代交代 (§1.1061)・複数ウィンドウで次の PDF へ移ると窓が閉じる (§1.1062)・キャッシュ削除の文言 (§1.1063) (CHANGELOG の v6.1.0)。
- **配布ビルドの入力**: master `b8e4bcb4b` (版上げ `70745efda`・サイトマップ `b8e4bcb4b`)。この記録は配布ビルドの前後の文書だけのコミット (`664cc96cd` とその次)。
- **依存**: 上げない (利用者決定 2026-12-12「v6.2 に起票」。PDFium 8206・Rust 1.100.1・通常のクレート 58 件は §1.1070、egui 0.38 は §1.1071、mIV Sound の上流 v0.21.0 は派生版の作業)。FFmpeg・LibRaw・libavif・ONNX Runtime 1.24.4・DirectML 1.15.4・VST3 SDK・tantivy・unrar・mimalloc は最新。
- **panic.log**: `check-panic-log.ps1` は 18 種 55 件すべてに処理が記録済みで OK。
- **整形・警告**: `cargo fmt --all --check` OK。警告の検査 72 件 (基準どおり、`b8e4bcb4b`)。起動時の What's New の snapshot は更新なしで合格 (操作・既定の変更が無いので version highlights は足さない)。
- **自動テスト**: test-script 版の lib 全件 (`b8e4bcb4b`) 25,766 件成功・130 件 skip (1,229 秒)。配布ビルドの test-full も通過 (workspace 27,949 件成功・137 件 skip、ほかの群も全成功)。
- **ReleaseChecks (サブ PC 担当がターミナル パネルから実行、利用者了承 2026-12-12「流してよい」)**: キット `relcheck-b8e4bcb4b-20261212-143059` (manifest `84bb639c…821e`)。事前確認 READY。本番 run `release-checks-20261212-144503-77928bc2` は PASS_WITH_WARNINGS (終了コード 0)、`Receive-ReleaseCheckResult.ps1` で照合済み。静止中の 5 ケースは PASS。perf の 2 ケースは 256 フォルダ・Ctrl+Down 5 回・検索が完了、100 ms 超の gap 0 件、警告は drawn <16 ms の比率 0% (p95 32 ms、これまでのサブ PC の記録と同じ傾向)。
- **署名・成果物** (`build-dist.ps1 -PreserveRuntime -SkipVst3Bridge`、2026-12-13 01:40 完了): 単体exe・setup.exe・portable の exe は `signtool verify /pa` 成功。portable の各 PE も build-dist が署名と検証を実施 (検証 20 件・エラー 0)、PE 依存の閉包 (vcrt-pe) と app icon の検査も通過。ProductVersion 6.1.0。SHA-256: `mimageviewer.exe` `cc646dbd87d3a33f8ba8d556c7dee89c8143ead2c33be4069339a39574646bd2` (654,119,000 bytes)、`mImageViewer_setup.exe` `c2cf970777dfec5f084a0e187ade021afe8ef32b00fa4565873c116c267faf0b` (287,130,408)、`mImageViewer_portable_v6.1.0.zip` `eef08354e105890c9cfd8ffd073ff22fd393d1d2835c4cca8e9c4b552b01fddb` (340,654,885)。
- **VirusTotal**: 省略。VST3 host と mIV Sound は v5.14.0 から変更なし (`git diff v6.0.0..HEAD -- crates/vst3-host vendor` は空、再署名のみ)。
- **確認**: 利用者がインストーラ版で確認 (2026-12-13、利用者の言葉: 「確認した」)。
- **公開後 (2026-12-13)**: タグ `v6.1.0` と `main` を 1 回の push で `c21084c37` へ (push 前の検査を通過、利用者了承「公開してよい」)。GitHub Release v6.1.0 を公開し、資産 4 点の digest が手元の SHA-256 と一致・latest・CI 成功 (Vector 用 zip `1798024c…b124a8`、286,700,140 bytes)。`releases/latest/download/` の 3 点は 200・大きさ一致。mikage.to に 27 ファイルを反映 (利用者了承「反映してよい」、サーバ側の SHA-256 一致)、verify-site 448/449 (`.htaccess` の 403 のみ)。Vector 申請と X の告知は利用者が実施 (利用者の言葉: 「XポストとVector申請しました。」)。X の告知の形式 (2 件のスレッド・1 件目に `#mImageViewer`) を手順 19.5 に書いた (`570014770`)。
- **Microsoft Store**: 6.1.0 を申請する (v5.17.0 は審査を通って公開済み、v6.0.0 は申請を見送り)。Store 用 setup.exe を R2 `https://dl.mikage.jp/mimageviewer/v6.1.0/mImageViewer_setup.exe` に配置 (200・大きさ一致・配信 sha256 一致)。利用者が Partner Center でパッケージ URL を差し替え、Package validation を開始 (2026-12-13、利用者の言葉: 「Package validation を開始しました」)。クリーンな Windows での起動確認 (サブ PC の Claude が Windows Sandbox で、v5.15.0 と同じ wsb の版だけを変えて実行、2026-12-13 10:44〜10:52): install exit 0 (約 23 秒)、1 回目 300 秒・2 回目 120 秒とも窓が出て一覧のまま、responding=False 0 回、panic 無し。Sandbox は閉じた (vmmemWindowsSandbox 無し)。結果は `C:\home\mimageviewer-subpc\store610\results\`。

## v6.0.0 (2026-12-11)

- **対象**: 付箋ボード・AI 着色 (Sana)・左右反転表示・再生中の回転・絞り込みの「ページ数」・場所欄のドライブ移動・検索欄の × ほか (CHANGELOG の v6.0.0)。公開日を 12-11 へ前倒し (利用者決定)。
- **配布ビルドの入力**: master `3f0b68a45` (版上げ `b877e20fa`・サイトマップ `793ab4497`・日付と What's New の snapshot の更新の後)。この記録と `docs/panic-acknowledged.tsv` は配布ビルドの後の文書だけのコミット。
- **依存**: 上げない (egui 0.38・PDFium 8206・Rust 1.100.1・mIV Sound の上流 v0.21.0・通常のクレートの小さな更新 47 件は見送り)。FFmpeg・LibRaw・libavif・ONNX Runtime 1.24.4・DirectML 1.15.4・VST3 SDK・tantivy は最新。v5.17.0 から Cargo.lock は workspace の版番号だけ。VST3 host・Susie worker のソースは変更なし (`-SkipVst3Bridge`、Susie は作り直さず 12-10 の exe のまま。`setup-susie-worker.sh` は i686 target 未導入で止まる)。検索 UI は変わったが tantivy の索引・照会には触れていないので bench は省略。
- **panic.log**: 新しい 1 種 (`vendor\egui-wgpu\src\renderer.rs:1126` staging buffer の作成失敗、2026-12-09 22:06:41) を `external` と判断。同じ秒に別のアプリ (TotalMixFX) も NVIDIA の `nvwgf2umx.dll` 32.0.16.2101 の中で 0xc0000005 で落ちており、GPU ドライバ側の障害と見た。以後 `check-panic-log.ps1` exit 0 (18 種)。`cargo fmt --all --check` 成功、CI 直近 5 件成功。
- **自動テスト**: test-script 版の lib 全件 (`3f0b68a45`) は 1 回目 25,625 件成功・1 件 timeout。timeout の `app::collection_navigation::tests::changed_manual_wrap_replaces_queued_input_from_the_pending_native_landing` はテスト本体が「ok、0.25 秒」と出力した後にプロセスが終了せず 300 秒に達した (終了処理での停止)。単独の stress 40 回は全成功、直近 40 回の全件の記録にこの形は無い。2 回目の全件は 25,626 件すべて成功・130 件対象外 (1,088 秒)。配布ビルドの test-full も通過。
- **ReleaseChecks (サブ PC 担当がターミナル パネルから実行、利用者了承 2026-12-11「サブPCでReleaseCheckながしてOKです」)**: キット `relcheck-3f0b68a45-20261211-051533` (manifest `db6cb800…bde0`)。本番 run `release-checks-20261211-060044-5365ece6` は **PASS_WITH_WARNINGS (exit 0)**、7 ケース PASS・2 ケース PASS_WITH_WARNINGS。警告は perf cached / uncached の drawn <16 ms (RDP、従来どおり WARN のみ)。pre_grid raw p95 は 0.242 / 0.251 ms (p50 0.174 / 0.177) で基準 0.3 ms 以内に戻った。100 ms 超 0 件、unexplained 0 件。メイン PC の `Receive-ReleaseCheckResult.ps1` の照合でも同じ判定。
  - 途中でサブ PC の実行が止まった。Windows Update の再起動の確認画面が前面にあり、Claude アプリの許可待ちが見えていなかった (観測者: 利用者)。利用者が再開した。
- **署名・成果物** (`build-dist.ps1 -PreserveRuntime -SkipVst3Bridge`、2026-12-11 18:08 完了): 単体exe・setup.exe・portable の exe は `signtool verify /pa` 成功。portable の各 PE も build-dist が署名と検証を実施、PE 依存の閉包 (vcrt-pe: portable 36 PE・installer 1 PE) と app icon の検査も通過。ProductVersion 6.0.0。SHA-256: `mimageviewer.exe` `1bf21794a9e0f1965f22f0431531a25e411dea62f22656baff5b6893f69e17e6` (654,010,968 bytes)、`mImageViewer_setup.exe` `bd444c7ac1b3b5cee37b50384ecd03bf33bc2f28d3341ef03f1e5b8b15ac71af` (287,226,416)、`mImageViewer_portable_v6.0.0.zip` `1637420223a7003ad8f4a7f73270f7219401f8cb74cd2683aa451e8820628b45` (340,947,585)。
- **VirusTotal**: 省略。VST3 host と mIV Sound は v5.14.0 から変更なし (再署名のみ)。
- **確認**: 利用者がインストーラ版で確認 (2026-12-11、利用者の言葉: 「確認しました」「それ以外は良さそうです」)。検索欄の × と履歴の ▼ でカーソルが指の形にならず押せる範囲が分かりにくい点は §1.1048 として v6.1 へ。

## v5.17.0 (2026-12-09)

- **対象**: §1.1028 (AI タグを 1 ファイル 1 行で持つ形への作り替えと、初回起動の変換)・§1.1032 (タグビューの検索を入力が約 0.3 秒止まってから行う)・§1.984 の続き (動画アップスケールの Input changed)・§1.1030 (UnifyZip の末尾 NUL 付き ZIP 名)・バージョン情報と製品ページの #mImageViewer の投稿のお願い。§1.1026 は入れず v6.0.0 へ延期 (利用者 2026-12-09。3 件のうち使っていない語の一覧は §1.1028 で消えた)。
- **配布ビルドの入力**: master `a233557a2` (版上げ `9092c640c` とサイトマップの再生成の後)。
- **依存**: 上げない。v5.16.0 から Cargo.lock・`rust-toolchain.toml`・`.cargo` の差分なし (workspace の版番号を除く)。VST3 host・mIV Sound の変更なし (`-SkipVst3Bridge`)。tantivy の検索には触れていないので bench は省略。
- **panic.log**: 54 件 17 種すべて disposition あり (`check-panic-log.ps1` exit 0)。`cargo fmt --all --check` 成功。
- **自動テスト**: 本体 lib 全件 (master `751558788`) 24,185 件成功・126 件対象外。test-script 版の lib 全件 (`a233557a2`) 24,369 件成功・126 件対象外 (1,065 秒)。配布ビルドの test-full (`a233557a2`) は通過して配布物の作成まで完了。
- **ReleaseChecks (サブ PC 担当がターミナル パネルから実行、利用者了承 2026-12-09「サブPCで実行OK」、事前確認 1 回・本番 1 回・再試行なし)**: キット `relcheck-a233557a2-20261209-100109` (manifest `456334d9…6a58696`)。**FAIL (exit 1)、利用者の判断で理由付きの FAIL として配布へ進めた** (利用者の言葉: 「理由付きで進めてください」)。
  - 始める前にサブ PC の Claude セッションでターミナル パネルのツールが使えなくなっていた。利用者が Claude アプリを再起動し Remote Control を ON にした後に戻った (観測者: サブ PC 担当)。
  - 事前確認 READY (RDP、1920×1200、DPI 96)。本番 run `release-checks-20261209-100333-55ad00e7`: perf cached / uncached の raw pre_grid p95 が 0.342 / 0.348 ms (p50 0.182 / 0.186) で基準 0.3 ms を超えた。ほかの 7 ケース PASS。100 ms 超 0 件、unexplained 0 件。drawn <16 ms は従来どおり WARN のみ (RDP)。メイン PC の `Receive-ReleaseCheckResult.ps1` の照合でも同じ FAIL。
  - 判断: v5.16.0 (0.342 / 0.350 ms) とほぼ同じで、比較の基準 (前の版のキット c651f3293 の 0.364 / 0.360 ms) より小さい。今回の版での悪化は無い。サブ PC の何が変わったかは引き続き未調査。
- **署名・成果物** (`build-dist.ps1 -PreserveRuntime -SkipVst3Bridge`、2026-12-09 20:45 完了): 単体exe・setup.exe・portable の exe は `signtool verify /pa` 成功。portable の各 PE も build-dist が署名と検証を実施、PE 依存の閉包 (vcrt-pe: portable 36 PE・installer 1 PE) と app icon の検査も通過。ProductVersion 5.17.0。SHA-256: `mimageviewer.exe` `52b137e8ab84bf73eefcf26bcf9b6b2efd237e63dd04e4c7312bf288f015fada` (651,047,000 bytes)、`mImageViewer_setup.exe` `f5dd099e403a5839b0de844840f65f3be049bade8dde476e0abcfafd3f80a98a` (286,489,544)、`mImageViewer_portable_v5.17.0.zip` `57d30ac705690cb1c805e2e413e8f2649886619cc536ad73a37b36c49af1354e` (340,576,866)、`mImageViewer_installer_v5.17.0.zip` `16f4954c1cfacdbe2f4cea69ed91c5b776cbfbef82ef375d3cdb2b62cb56fba2` (286,059,065)。
- **VirusTotal**: 省略。VST3 host と mIV Sound は v5.14.0 から変更なし (再署名のみ)。
- **確認**: 利用者がインストーラ版で確認 (2026-12-09 夜、利用者の言葉: 「確認しました」)。§1.1032 の実機の確認はこれが初めて。
- **公開** (2026-12-09 夜): タグ `v5.17.0` = `4dfb77ff0` (`a233557a2` に検証記録の文書だけを足したもの)。`git push origin v5.17.0 master:main` (pre-push の検査通過)。GitHub Release を latest で作成、本文は CHANGELOG の節、4 点の digest は上の SHA-256 と一致、`releases/latest/download/` の 3 点は 200。mikage.to は `deploy-site.ps1 -Apply` で 8 ファイル (サーバ側の SHA-256 一致、反映後の差分 0)、`verify-site.py` は 431 件中 430 件 OK (`.htaccess` の 403 のみ)。Bash から dry run を流すと日本語名の素材 15 件が new と出るが、文字コードの見え方の違いで、PowerShell からは出ない。
- **Microsoft Store**: 出す (利用者 2026-12-09「パッケージ検証がおわったところで未送信でしたので、今回更新して送信しようとおもいます」。v5.16.0 の検証済みで未送信の申請を v5.17.0 に差し替える)。`upload-store-installer.ps1 -Version 5.17.0` で `https://dl.mikage.jp/mimageviewer/v5.17.0/mImageViewer_setup.exe` に上げ、200・リダイレクトなし・サイズ・SHA-256 の一致を確かめた。Partner Center の差し替えと送信は利用者。Vector の申請も利用者 (同日)。

## v5.16.0 (2026-12-09)

- **対象**: §1.1023 (末尾から次のフォルダ・本へ進む)・§1.1022 (AI タグの検索の一覧の使い回しと入力途中の検索の停止)・§1.1021 (場所欄のメニューのサブメニューの行の説明)。
- **配布ビルドの入力**: master `49987a57d` (版上げ `4564e8c52`・サイトマップ `5c9f1178d` の後、バックログの文書 §1.1029 の 2 commit だけ。製品のコードは `5c9f1178d` と同じ)。
- **依存**: 今回も上げない (egui 0.38・PDFium 8193・Rust 1.100.1・mIV Sound の上流 v0.21.0 は見送り)。v5.15.0 から Cargo.lock は workspace の版番号だけ、vendor のソースは `vendor/egui` の `containers/tooltip.rs`・`response.rs` と `PATCHES.md` だけ (§1.1021)。VST3 host・Susie の変更なし (`-SkipVst3Bridge`)。
- **panic.log**: 54 件 17 種すべて disposition あり (`check-panic-log.ps1` exit 0)。CI は緑。既知の問題は変更なし。
- **自動テスト**: test-script 版の lib 全件 (`49987a57d`) は 24,300 件成功・121 件対象外 (1,169 秒)。実行中に §1.1029 の文書の commit が入ったため receipt は記録されなかったが、変わったのは文書だけなので結果は有効と判断した。配布ビルドの test-full (`49987a57d`) は通過して配布物の作成まで完了 (件数はターミナルの表示から流れて残っていない。途中の表示で 26,475 件中 25,264 件まで失敗なし)。版上げのとき、起動時の「重要な変更点」のスナップショット 2 枚を先に更新して目視した (v5.15.0 の漏れの再発なし)。
- **ReleaseChecks (サブ PC 担当がターミナル パネルから実行)**: キット `relcheck-49987a57d-20261208-153628` (manifest `b44a14df…91c0`)、利用者の了承「夜間試験は今回はとめて、リリースを優先」(事前確認 1 回・本番 1 回・再試行なし。夜間試験のタスク `mIV Nightly S1` は利用者が無効にした)。**FAIL (exit 1)、利用者の判断で理由付きの FAIL として配布へ進めた** (利用者の言葉: 「理由付きで進める」)。
  - 開始前の確認で、前面が管理者の PowerShell の窓 (利用者が夜間試験を止めたときの窓) で止めた。利用者が閉じた後、前面は Claude アプリ。負荷 19・8・14%。
  - 事前確認 READY (RDP、1920×1200、DPI 96)。本番 run `release-checks-20261208-154640-14b737a9`: perf cached / uncached の raw pre_grid p95 が 0.342 / 0.350 ms (p50 0.183 / 0.188) で基準 0.3 ms を超えた。ほかの 7 ケース PASS。100 ms 超 0 件、unexplained 0 件。drawn <16 ms は従来どおり WARN のみ (RDP)。メイン PC の `Receive-ReleaseCheckResult.ps1` の照合でも同じ FAIL。
  - 判断: v5.14.0 の記録で決めた比較の基準 (前の版のキット c651f3293 の 0.364 / 0.360 ms) と v5.15.0 (0.356 / 0.361 ms) より少し小さく、今回の版での悪化は無い。サブ PC の何が変わったかは引き続き未調査。
- **署名・成果物** (`build-dist.ps1 -PreserveRuntime -SkipVst3Bridge`、2026-12-09 01:56 完了): 単体exe・setup.exe・portable の exe は `signtool verify /pa` 成功。portable の各 PE も build-dist が署名と検証を実施、PE 依存の閉包 (vcrt-pe: portable 36 PE・installer 1 PE) と app icon の検査も通過。ProductVersion 5.16.0。SHA-256: `mimageviewer.exe` `806119fdca49d18e3ed18a9c80d0050dee34ce58344b3acd4f8a2aa24f07dae6` (651,587,160 bytes)、`mImageViewer_setup.exe` `e685d59b168c9499f3bfa352493dbe358f880f89ab445669423272fbd8444a7d` (286,603,120)、`mImageViewer_portable_v5.16.0.zip` `04889ce86c9d08214f7223e2e53b1bdfee5af89f8c81de5c83852f06808ad391` (340,616,147)、`mImageViewer_installer_v5.16.0.zip` `9fe026ffa769bcd82e178734ec779d78052301f75bc373f30c0eb756d984c940` (286,171,729)。
- **VirusTotal**: 省略。VST3 host と mIV Sound は v5.14.0 から変更なし (再署名のみ)。
- **確認**: 利用者がインストーラ版で確認 (2026-12-09 朝、利用者の言葉: 「インストーラ確認しました。公開作業をお願いします。」)。
- **公開** (2026-12-09): 最初の push は pre-push の warning gate で止まった (§1.1022 の test からだけ呼ばれる `PreparedTagViewResult::prepare` の dead_code が 1 件増えた)。配布物は `49987a57d` から作って署名済みなので製品のコードは変えず、warning の基準に受け入れて理由をコミットした (`cfccf0292`。master で `#[cfg(test)]` に移して基準から外すのは残件)。タグ `v5.16.0` = `cfccf0292` (`49987a57d` から製品のコード・Cargo・vendor・installer の差分なし)。`git push origin v5.16.0 master:main` (pre-push の検査通過)。GitHub Release を latest で作成、本文は CHANGELOG の節 (1,197 bytes)、4 点の digest は上の SHA-256 と一致、`releases/latest/download/` の 3 点は 200 でサイズ一致。mikage.to は `deploy-site.ps1 -Apply` で 6 ファイル (サーバ側の SHA-256 一致)、`verify-site.py` は 431 件中 430 件 OK (`.htaccess` の 403 のみ)。
- **Microsoft Store**: 今回は出さない (利用者「今回は出さない」)。
- **Vector・X**: 利用者が Vector へ申請し、X に告知を投稿 (2026-12-09、利用者の言葉: 「Vector申請、Xポストしました。」)。

---

## v5.15.0 (2026-12-08)

- **対象**: §1.999 (場所欄の階層ボタンと階層メニュー)・§1.1000 (「名前の一部を使う…」)・§1.1006 (上の帯の名前の表示 3 択)・§1.1015 (再頒布用 DirectML 1.15.4 の同梱と ONNX Runtime の利用状況の送信の停止)・§1.1004 (自動の縦横比の高速化)・§1.916 (4K の黒画面の短縮)・§1.984 / §1.1001 (動画アップスケールの失敗の詳細・MJPEG・同じ名前の作業フォルダ)・§1.1007 (パラパラ再生の書き出しダイアログを動かせる)・§1.1005 (RAR・7z・LZH の Ctrl+E の保存先と本棚の中への書き出しの拒否)・§1.418 (書庫のような名前のフォルダ)・§1.897 (ページ送りのキー)・§1.728 (大きさを変える角)。内部だけの変更は §1.988・§1.1010。
- **配布ビルドの入力**: master `49142226d` (版上げ `11c613d93`・サイトマップ `3b165fc75` の後、起動時の「重要な変更点」のスナップショット 2 枚の更新 `63a908e0a` とチェックリストの 1 行だけ。製品のコードは `3b165fc75` と同じ)。
- **依存**: 今回も上げない (egui 0.38・PDFium 8193・Rust 1.100.1・mIV Sound の上流は見送り、AVIF は最新)。v5.14.0 から Cargo.lock は workspace の版番号だけ、vendor のソースは `vendor/egui` の `menu.rs`・`window.rs` だけ。VST3 host・Susie の変更なし (`-SkipVst3Bridge`)。DirectML.dll は再頒布用 1.15.4 を新たに同梱 (SHA-256 `9C9E6D82…2DA1`、Microsoft の署名、`vendor/ort/DIRECTML_VERSION` = 1.15.4)。
- **panic.log**: 54 件 17 種すべて disposition あり。CI は緑。既知の問題は変更なし。
- **自動テスト**: test-script 版の lib 全件は 24,252 件成功・118 件対象外 (1,072 秒、receipt `target/test-lib-full/4eb22778…json`)。配布ビルドの test-full は 1 回目 (`3b165fc75`) が 26,427 件中 1 件失敗で止まった。`ui_snapshot::startup_dialogs_small_viewport` で、版上げで v5.15.0 の「重要な変更点」を足したのに、起動時ダイアログのスナップショットを更新していなかった (版上げの手順の漏れ。チェックリストに追記 `49142226d`)。2 枚を更新し、目視で 4 項目の表示を確かめた (`63a908e0a`)。2 回目 (`49142226d`) は全体テストを通過して配布物の作成まで完了 (件数はターミナルの表示から消えて残っていない)。
- **ReleaseChecks (サブ PC 担当がターミナル パネルから実行)**: キット `relcheck-3b165fc75-20261208-014229` (manifest `fb1d9988…f39d`)、利用者の了承「今サブ PC で流す」(事前確認 1 回・本番 1 回・再試行なし)。**FAIL (exit 1)、利用者の判断で理由付きの FAIL として配布へ進めた** (利用者の言葉: 「理由付きで進める」)。
  - 1 回目の開始前の確認で、Adobe Desktop Service (12-06 18:30 から動作) が前面かつ CPU を 1 コアぶん使い、負荷 39・31・49% で止めた。利用者がサブ PC 担当へ直接「まだいたら、終了させてしまって問題ありません」と伝え、サブ PC 担当がそのプロセスだけを終了。負荷 1・0・7%、前面は Claude アプリ。
  - 事前確認 READY (RDP、1920×1200、DPI 96)。本番 run `release-checks-20261208-015124-c754d286`: perf cached / uncached の raw pre_grid p95 が 0.356 / 0.361 ms (p50 0.185 / 0.187) で基準 0.3 ms を超えた。ほかの 7 ケース PASS。100 ms 超 0 件、unexplained 0 件。drawn <16 ms は従来どおり WARN のみ (RDP)。メイン PC の `Receive-ReleaseCheckResult.ps1` の照合でも同じ FAIL。
  - 判断: v5.14.0 の記録で決めた比較の基準 (12-06 10:38 に前の版のキット c651f3293 を流した 0.364 / 0.360 ms) とほぼ同じで、今回の版での悪化は無い。同じキットが 12-04 には 0.220 / 0.221 ms (画面は今と同じ 1920×1200) だったので、12-04〜12-06 10:38 の間にサブ PC の何かが変わった。Adobe Desktop Service が動き始めたのはその後で、止めた今回も 0.36 ms なので原因ではない。画面の大きさでもない。何が変わったかは未調査。
- **署名・成果物** (`build-dist.ps1 -PreserveRuntime -SkipVst3Bridge`、2026-12-08 13:36 完了): 単体exe・setup.exe・portable の exe は `signtool verify /pa` 成功。portable の各 PE も build-dist が署名と検証を実施、PE 依存の閉包 (vcrt-pe) と app icon の検査も通過。SHA-256: `mimageviewer.exe` `167d839b59caeea20c51f37b58466bd6dcc1aef2854e1fe94523c622f55daeff` (651,704,920 bytes)、`mImageViewer_setup.exe` `b546f675dae06aa72c609f5e92b61cd04de3866e76b873d1f4a6a85abeced6f9` (286,622,952)、`mImageViewer_portable_v5.15.0.zip` `62849a6e75a863b54862e6e797fcc1f4e98eb9c4e1b16ffa9c2aaa765e8840d6` (340,786,081)、`mImageViewer_installer_v5.15.0.zip` `f34ddefdd440a4cd024ee995fe97a934d67fcb69f350b0d295a5c00033d35b5b` (286,191,424)。
- **VirusTotal**: 省略。VST3 host と mIV Sound は v5.14.0 から変更なし (再署名のみ)。
- **確認**: 利用者がインストーラ版で確認 (2026-12-08 夕方、利用者の言葉: 「インストーラ確認しました。大丈夫そうです。公開作業をお願いします。」)。
- **Microsoft Store**: 今回は出す (利用者「前回のレビューが通っていたので申請しようと思います」)。`upload-store-installer.ps1 -Version 5.15.0` で R2 に配置 (`https://dl.mikage.jp/mimageviewer/v5.15.0/mImageViewer_setup.exe`、200・リダイレクトなし・サイズと SHA-256 一致)。プロパティは変えない (privacy.html の URL は同じで内容は公開済み、インストールと起動の仕方は変わらない)。利用者が Partner Center でパッケージ URL を差し替え、Package validation を開始 (2026-12-08)。クリーンな Windows での起動確認 (サブ PC の Claude が Windows Sandbox で、v5.12.0 と同じ wsb の版だけを変えて実行): install exit 0 (約 25 秒)、1 回目 300 秒・2 回目 120 秒とも窓が出て一覧のまま、responding=False 0 回、panic 無し。Sandbox は閉じた (vmmemWindowsSandbox 無し)。結果は `C:\home\mimageviewer-subpc\store5150\results\`。
- **公開** (2026-12-08): タグ `v5.15.0` = `1546aacec` (インストーラ版の確認の記録の commit)。`git push origin v5.15.0 master:main` (pre-push の検査通過)。GitHub Release を latest で作成、本文は CHANGELOG の節 (4,664 bytes)、4 点の digest は上の SHA-256 と一致、`releases/latest/download/` の 3 点は 200 でサイズ一致。mikage.to は `deploy-site.ps1 -Apply` で 13 ファイル (サーバ側の SHA-256 一致)、`verify-site.py` は 431 件中 430 件 OK (`.htaccess` の 403 のみ)。

---

## v5.14.0 (2026-12-06)

- **対象**: §1.995 (チェックした画像のパラパラ再生、MP4・GIF の書き出し、AI 拡大)・§1.794 (未変換の EPUB の表紙サムネイル)・§1.1002 (3D パネルの表示切替ボタン)・§1.998 (サムネイルの下の画像のファイル名)・タグの絞り込みの並び順・「重なる本」の高速化・§1.941 (フォルダツリーの ▶)・§1.938 (複数ウィンドウの「一覧を開く」)・透明のコピー・MCP のタグのエラー・§1.723 (Esc の重複警告)・§1.991 ほか不具合の修正 (§1.872/§1.430・§1.896・§1.901・§1.748・表紙の切り出し)・§1.984 修正 A (動画アップスケールの古い途中データ)・§1.996 段1/段2 (警告の整理)
- **配布ビルドの入力**: master `24da7b3f8` (版上げ `37e92f200`・サイトマップ `571d37104` の後、`.config/nextest.toml` の 1 行の修正だけ。製品のコードは `571d37104` と同じ)。
- **依存**: 今回も上げない (v5.13.0 と同じ候補)。v5.13.0 から Cargo.lock は workspace の版番号だけ、vendor は `vendor/egui/src/memory/mod.rs` の `request_focus_with_filter` の追加 (§1.748) だけ。VST3 host の変更なし (`-SkipVst3Bridge`)。
- **panic.log**: 54 件 17 種すべて disposition あり (`check-panic-log.ps1` exit 0)。
- **自動テスト**: master の lib 全件は `d8f2d8136` で 23,695 件成功 (UI スナップショット 293 件も成功)。配布ビルドの test-full は 1 回目 (`571d37104`) が 26,049 件中 4 件失敗で止まった。2 件は §1.996 の Codex P3 対応 (`44a7347bc`) が、共有の UI harness の GPU テストの gpu group の指定を lib 側の module 名 (`test_ui_harness`) だけにし、統合テスト側の名前 (`test_ui`) が外れていたもの (本体 lib の全件は統合テストを含まないので出なかった)。両方の名前に当たるよう直した (`24da7b3f8`)。残り 2 件は fixture の準備 (フォルダの並び順の DB) の 10 秒待ちの時間切れで、単独の再実行では 2 件とも成功した。2 回目 (`24da7b3f8`) は 26,049 件すべて成功・125 件対象外 (ほか vendor の crate なども成功)。test-script 版の lib 全件 (`24da7b3f8`) は 23,885 件成功・1 件失敗・118 件対象外 (1,088 秒)。失敗の 1 件 `app::context_state_tests::egui037_continuation_context_state_real_logic_preserves_unadopted_owner_results` は assertion ではなくプロセスのアクセス違反 (0xc0000005、6.2 秒) で、単独で 5 回・同じモジュール 4 件をまとめて 1 回流し直してすべて成功 (各 1 秒未満)。テスト実行体の間欠的なアクセス違反 (メモ `reference_ui_snapshot_wgpu_crash`) と同じ形と判断し、公開へ進めた。
- **ReleaseChecks (サブ PC 担当がターミナル パネルから実行)**: キット `relcheck-571d37104-20261206-084211` (manifest `56467ca3…de10e`)。**2 回とも FAIL (exit 1)、利用者の判断で理由付きの FAIL として記録して配布へ進めた** (利用者の言葉: 「リリースはこのまま進めてしまおうとおもいます。仮に不具合で多少遅くなったとしても軽微な範囲と認識しています」)。
  - 1 回目 (利用者了承 2026-12-06「今の master で始める」、run `release-checks-20261206-084935-57bc7fd4`): 事前確認は Claude アプリの吹き出しと残った枠で NOT_READY になり、利用者が閉じて Creative Cloud を終了した後に READY。本番は perf cached / uncached の raw pre_grid p95 が 0.332 / 0.345 ms で基準 0.3 ms を超えた。ほかの 7 ケース PASS。
  - 2 回目 (利用者がサブ PC を再起動、「1回再起動しましょうか？ 並行で確認する」、run `release-checks-20261206-101554-ab9bd35a`): 再起動直後は負荷 14→19→26% で止め、利用者が Creative Cloud・Notion などを終了した後 1〜6%。事前確認はタスクバーが前面で NOT_READY、利用者が Claude アプリをクリックした後に READY。本番は pre_grid p95 0.357 / 0.362 ms (p50 0.190 / 0.184) で同じ FAIL、ほか 7 ケース PASS。drawn <16 ms は従来どおり WARN のみ (RDP、p95 32〜33 ms)。100 ms 超 0 件。
  - 中身: 増えたのは pre_grid のうち絞り込みバー (`facet_filter_bar_ms`) だけ。12-04 (c651f3293) と比べて p10・p25 は同じで、上半分だけが広がった (1 回目)。閉じた状態の絞り込みバーの描画コードは v5.13.0 から変わっていない (タグの並び順の変更はメニューを開いたときだけ動く)。一方で今回のコードと関係しない GPU の送信 (p95 0.30→0.53 ms)・表示 (0.40→0.70 ms)・tessellate (0.17→0.24 ms)・裏のデコード (2.1→2.5 ms) も遅い側に寄っていた。このサブ PC の過去の値は 0.17〜0.28 ms (11-22〜12-04)。利用者向けの影響は 1 フレームあたり p50 で約 0.03 ms、p95 で約 0.1 ms (16.7 ms の 1% 未満)。
  - 切り分け: 前の版のキット (relcheck-c651f3293) を同じサブ PC の状態で流し直す比較を、公開と並行して依頼した (利用者了承「前回のキットで比べ直しを進めたい」)。結果は **前の版でも FAIL** (run `release-checks-20261206-103838-0bf992b4`、事前確認 READY、pre_grid p95 0.364 / 0.360 ms、p50 0.185 / 0.187、ほか 7 ケース PASS)。今回の版の 2 回目 (0.357 / 0.362) とほぼ同じで、悪化はコードではなくサブ PC の状態の変化と判断した (何が変わったかは未調査。12-04 の後の再起動・RDP・ドライバ・Windows Update など)。次回からこのサブ PC の基準の比較には、今日の前の版の値を使う。
- **署名・成果物** (`build-dist.ps1 -PreserveRuntime -SkipVst3Bridge`、2026-12-06 19:50 完了): 単体exe・setup.exe・portable の exe の署名は有効 (Open Source Developer Taku Sano、Certum のタイムスタンプあり)。SHA-256: `mimageviewer.exe` `2a12e309dabb2c59a4dde59e2250a08126a1d94bf3c704484e5b8003b5170194` (632,192,088 bytes)、`mImageViewer_setup.exe` `a3a53db8f6ad89fa8534a071f070d6041d8031646cc645082cd60932ce5f8713` (277,607,784)、`mImageViewer_portable_v5.14.0.zip` `e34b26c0c41d77a79dde7608a560d0467a80d6b8fd36c5a72db62d33225fd0e0` (331,252,345)、`mImageViewer_installer_v5.14.0.zip` `90302c013ac23e0a2e26744f7758ac1efb0c1ce43befb93b21681c6695bb8999` (277,180,588)。
- **VirusTotal**: 省略。VST3 host と mIV Sound は v5.13.0 から変更なし (再署名のみ)。
- **確認**: 利用者がインストーラ版で確認 (2026-12-06): パラパラ再生の書き出し、3D パネルのボタン、サムネイルの下のファイル名。書き出しダイアログが動かせない・大きさを変えられない点は v5.15.0 で直す (§1.1007)。
- **Microsoft Store**: 今回は出さない (v5.12.0 がまだ審査中)。
- **公開** (2026-12-06): タグ `v5.14.0` = `1fb9a279d` (検証記録の commit)。`git push origin v5.14.0 master:main` (pre-push の検査通過)。GitHub Release を latest で作成、本文は CHANGELOG の節 (8,071 bytes)、4 点の digest は上の SHA-256 と一致、`releases/latest/download/` の 3 点は 200 でサイズ一致。mikage.to は `deploy-site.ps1 -Apply` で 17 ファイル (サーバ側の SHA-256 一致)、`verify-site.py` は 431 件中 430 件 OK (`.htaccess` の 403 のみ)。

---

## v5.13.0 (2026-12-04)

- **対象**: §1.978/§1.979/§1.990 (AI タグ付け・説明文のフォルダ再帰と速さ)・§1.944 (見開きの魚眼と傾け)・§1.873 (フォルダのサムネイルに最大 4 枚)・§1.970 (アイコンの色)・§1.985/§1.986 (余白色の分離、シークバー横のページ数の位置)・§1.957 (MCP で動画・画像のメタ情報)・§1.945 (`s.container.rating`)・§1.951/§1.952 (AI のモデルの重さと GPU の表示、読み込んだままにする数)・§1.980/§1.981/§1.982・§1.984 (動画アップスケールのセグメント計画不一致)・§1.994 (サブ展開とスマートフォルダの走査が操作中に止まる)。基盤は §1.983 (配布ビルド中もインストール版を使える)・§1.972・§1.973。更新履歴は利用者承認済み (2026-12-04「更新履歴はこの内容で大丈夫です」)。CHANGELOG の節は約 7.8 KB で、そのまま Release の本文にする。
- **配布ビルドの入力**: master `c651f3293` (版上げ `2990f2f24` とサイトマップ)。
- **依存**: 今回も上げない (egui 0.38・PDFium 8193・Rust 1.100.1・mIV Sound の元 EffeTune v0.20.0・通常のクレートの小さな更新 20 件。v5.12.0 と同じ候補)。FFmpeg・LibRaw・ONNX Runtime 1.24.4・VST3 SDK・tantivy は最新。v5.12.0 から Cargo.lock は workspace の版番号だけ、vendor は `vendor/eframe/src/native_window_input.rs` の 3 行だけ。VST3 host・Susie worker の変更なし (`-SkipVst3Bridge`)。検索の索引と照会の処理 (`src/search_*`・`global_search.rs` など) は変わっておらず、bench は対象外。
- **panic.log**: 54 件 17 種すべて disposition あり (`check-panic-log.ps1` exit 0)。
- **整形**: `cargo fmt --all --check` は `c651f3293` で通過。viewer context 監査は test-full の冒頭で通過。
- **自動テスト**: test-script 版の lib 全件は `c651f3293` で 23,430 件成功・117 件対象外 (1,110 秒)。配布ビルドの test-full は `c651f3293` で 25,554 件成功・124 件対象外 (ほか vendor の crate など 6 組もすべて成功)。master の lib 全件は `7c8bb0f06` で 23,246 件成功。
- **ReleaseChecks (サブ PC 担当がターミナル パネルから実行、利用者了承 2026-12-04「サブPCで流してOK」)**: キット `relcheck-c651f3293-20261204-091122` (manifest `ab997f68…94c9`)、run `release-checks-20261204-091444-c0ee234b`。PASS_WITH_WARNINGS (exit 0)。サブ PC の画面は今回から 1920×1200 (RDP、96 DPI)。idle 5 ケースすべて PASS (CPU 1 コア比 0.002〜0.005)。perf cached / uncached は、起動の最初の描画の既知の間 (159 / 181 ms、上限 500 ms) と、16 ms 未満の描画の割合が目標の 97% を下回ったこと (WARN のみ、p95 32 ms、RDP) だけ。pre_grid p95 0.22 ms。`Receive-ReleaseCheckResult` で照合した。
- **§1.983 の初回の実地**: 最初の build-dist は、利用者が起動していた repo 内の dev-runtime の mIV (8 プロセス) を開始時の検査で見つけ、何も消さずに止まった (期待どおり)。閉じてもらった後の build-dist は、インストール版 v5.12.0 (AI アプリが MCP 用に起動した 4 つ) を動かしたまま最後まで通り、終了後もそれらは動いていた。
- **署名・成果物** (`build-dist.ps1 -PreserveRuntime -SkipVst3Bridge`、2026-12-04 19:45 完了): 単体exe・setup.exe・portable の exe の署名は有効 (Open Source Developer Taku Sano、タイムスタンプあり)。SHA-256: `mimageviewer.exe` `bd73ceca9e775d0e34dde2b02f85126fa99bb9e5923a0e6cc7d80b93fa6e838b` (631,455,832 bytes)、`mImageViewer_setup.exe` `79c1bbcd1f8460cfa3d6fe8b3dabd29e9f86b0beeed6a2541f0c3f0ad4a04062` (277,565,056)、`mImageViewer_portable_v5.13.0.zip` `19e0ac729ab483eb74b14110630065d00d22423b2d04e4bd3501c979c270eae8` (330,799,395)、`mImageViewer_installer_v5.13.0.zip` `a8063da2b6615677a94f83d0aa94ac5e95e40ff80eadb08dcf7f96579d85c7d0` (277,137,912)。
- **VirusTotal**: 省略。VST3 host と mIV Sound は v5.12.0 から変更なし (再署名のみ)。
- **確認**: 利用者がインストーラ版で確認 (2026-12-04)。MCP で動画のメタ情報が取れることも利用者が確認 (「MCPで動画メタデータをとれることも確認できました」)。
- **Microsoft Store**: 今回は出さない (利用者判断 2026-12-04、前回の v5.12.0 がまだ審査中のため)。
- **公開** (2026-12-04): タグ `v5.13.0` = `dda5b660b` (この記録の commit)。`git push origin v5.13.0 master:main` (pre-push の fmt・clippy 通過)。GitHub Release を latest で作成、本文は CHANGELOG の節 (7,754 bytes)、4 点の digest は上の SHA-256 と一致、`releases/latest/download/` の 3 点は 200 でサイズ一致。mikage.to は `deploy-site.ps1 -Apply` で 23 ファイル (サーバ側の SHA-256 一致)、`verify-site.py` は 431 件中 430 件 OK (`.htaccess` の 403 のみ)。Vector は利用者が申請。

---

## v5.12.0 (2026-12-03)

- **対象**: §1.977 (白黒漫画モデルの濃淡の自動補正)・§1.969 (白黒漫画モデルのサイズ上限)・§1.976 (内容の区分のプルダウン)・§1.965 (AI のタグの日本語名。公開前に crescent 系 3 語の直し漏れも直した)・§1.978a (本でないフォルダが区分で隠れない)・§1.953/§1.956 (「メタデータを整理…」でフォルダごと無くなった行)・§1.955 (補正パネルのボタンの位置)・§1.958 (本のページの標準)・§1.974 (全画像を揃える の Undo)・§1.960 (閲覧履歴の閲覧位置)・§1.962 (リングピッカー)。基盤は §1.967 (App の大きな状態を Box へ)・§1.963 (サブ PC で全件テスト)。更新履歴は利用者承認済み (2026-12-03「この案で OK」)。CHANGELOG の節は約 4.4 KB で、そのまま Release の本文にする。当初 12-04 公開の予定を、利用者の判断で 12-03 夜に前倒しした (「可能なら前倒しで今晩リリースできれば」)。
- **配布ビルドの入力**: master `de73d0f48` (`53fe57c2f` の辞書の直しの後、文書だけのコミット 1 つ)。
- **依存**: 今回も上げない (egui 0.38・PDFium 8193・Rust 1.100.1・mIV Sound の元 EffeTune v0.20.0・通常のクレートの小さな更新 16 件。v5.11.0 と同じ候補)。FFmpeg・LibRaw・ONNX Runtime 1.24.4・VST3 SDK・tantivy は最新。Susie の 32bit worker は、Rust 1.100.0 に i686 の target が無く作り直せないため、v5.0.0 からソースが変わっていないことを確かめて vendor の exe を使った。vendor の exe の SHA-256 は v5.11.0 の記録 (`529d8553…`) と違う (`df71aca2…`) が、build-release が署名ごとに vendor の exe を上書きで署名し直すため (12-02 18:41 の v5.11.0 の署名)。署名は有効。VST3 host・検索の索引・vendor の変更なし (`-SkipVst3Bridge`、bench は対象外)。
- **panic.log**: 54 件 17 種すべて disposition あり (`check-panic-log.ps1` exit 0)。
- **自動テスト**: master の lib 全件は `6ecdf1129` で 22,891 件成功。test-script 版の lib 全件は `ea0cffdea` で 23,075 件成功 (その後の差分は辞書 3 語と文書だけ。辞書の関連テスト 176 件成功)。配布ビルドの test-full は `de73d0f48` で 25,182 件成功・122 件対象外。途中、§1.969 の取り込みで viewer context 監査の登録漏れ (4569d6a90) とテスト 2 件の前提の古さ (6846b9400) が見つかり、直した (製品のコードの変更なし)。
- **ReleaseChecks (サブ PC 担当がターミナル パネルから実行、利用者了承 2026-12-03「サブPCでながしてOKです」)**: キット `relcheck-de73d0f48-20261203-044425` (manifest `41647d07…`)、run `release-checks-20261203-044713-35ce4674`。PASS_WITH_WARNINGS (exit 0)。idle 5 ケースすべて PASS (CPU 1 コア比 0.001〜0.007)。perf cached / uncached は、起動の最初の描画の既知の間 (149 / 151 ms、上限 500 ms、2026-10-11 受け入れ済み) と、16 ms 未満の描画の割合が目標の 97% を下回ったこと (WARN のみ、p95 32 ms、RDP) だけ。`Receive-ReleaseCheckResult` で照合した。
- **署名・成果物** (`build-dist.ps1 -PreserveRuntime -SkipVst3Bridge`、2026-12-03 14:56 完了): 単体exe・setup.exe・core の署名は有効 (Open Source Developer Taku Sano)。SHA-256: `mimageviewer.exe` `8142c608915f12d9c8e4a1cb7b59f2ea8ac69887099f1f53df541988bf0ffe0d` (629,214,296 bytes)、`mImageViewer_setup.exe` `4d1d21ee2ca7defe70bfa2e2d06611d0f6a319f3de03d264cc5d1230e787741c` (277,070,936)、`mImageViewer_portable_v5.12.0.zip` `135704bea3a88cd54b8fd4164585e39f59967930e67d5094e58ca13011ec4583` (330,201,105)、`mImageViewer_installer_v5.12.0.zip` `9496e58795f6c1e0644b6206483551861b76a04f305b09cfd2610430cb89a80d` (276,643,670)。
- **VirusTotal**: 省略。VST3 host と mIV Sound は v5.11.0 から変更なし (再署名のみ)。
- **公開 (2026-12-03 19 時台、利用者「公開作業をお願いします」)**: タグ `v5.12.0` は文書だけのコミット `f66902181` (この記録) に付け、`git push origin v5.12.0 master:main` の 1 回で push した (pre-push の検査は通過)。GitHub Release は CHANGELOG の節 (4,346 バイト) を本文にして latest で公開し、4 つの添付の digest が上の SHA-256 と一致すること、`releases/latest/download/` の 3 つが 200 で新しい大きさを返すことを確かめた。サイトは `deploy-site.ps1 -Apply` で 19 ファイルを上げ (サーバ側の SHA-256 一致)、`verify-site.py` は 431 中 430 OK (`.htaccess` の 403 だけ、想定どおり)。Store 用のインストーラは `https://dl.mikage.jp/mimageviewer/v5.12.0/mImageViewer_setup.exe` (`upload-store-installer.ps1`、200・リダイレクトなし・配信された中身の SHA-256 一致)。Store は v5.11.0 の申請を使わず、v5.12.0 で申請する (利用者、内容の区分のツールバーの変更が使い勝手に関わるため)。
- **確認**: サブ PC (補正パネルと「メタデータを整理…」、§1.953〜§1.958・§1.974) とサブ PC2 (§1.969・§1.977・§1.976・§1.965 と §1.978a) で、v5.12.0 候補 `0167e15ec` の build-dev を確かめた (観測者はそれぞれの PC の Claude)。依頼文の期待の誤り 3 点 (全画面のページ移動で Undo が消える仕様など) は、コードで仕様どおりと確かめた。見つかったリリース済みの挙動 2 点は §1.981・§1.982 に、表示の改善は §1.980 に起票した。利用者がメイン PC のインストーラ版で、重要な変更点の画面・内容の区分の絞り込み・白黒漫画モデル・ゲームパッドのリングピッカー (§1.962) を確かめた (「意図した動きになっていました。問題なさそうです」)。

## v5.11.0 (2026-12-02)

- **対象**: §1.946 (AI でタグを付ける)・§1.948 (白黒漫画モデルの TensorRT エンジン)・§1.939 (操作スクリプトの画面ごとのキー)・§1.959 (見開きでの補正のショートカット)・§1.947・§1.949。更新履歴は利用者承認済み (2026-12-02「更新履歴の内容は問題ないと思います。すすめてください」)。CHANGELOG の節は 3,906 バイトで、そのまま Release の本文にした。
- **配布ビルドの入力**: master `ef3ae49dc`。最初の配布ビルドは `c6698e8a3` で作ったが、利用者がインストーラ版の確認で Ctrl+T の「一覧▼」が小さい窓からはみ出すのを見つけ (AI タグの区分が画面外になる)、「直してから公開」の判断で §1.946 の修正 `ef3ae49dc` を入れて作り直した。タグ `v5.11.0` はその後の文書だけのコミット `2d784d462` (バックログ §1.971) に付けた。
- **依存**: 今回は上げない (egui 0.38・PDFium 8193・Rust 1.100.1・mIV Sound の元 EffeTune v0.20.0・通常のクレートの小さな更新 11 件)。Susie の 32bit worker は Rust 1.100.0 に i686 の target が入っておらず作り直せなかったため、v5.0.0 から元のコードが変わっていないことを確かめて vendor の exe (`529d8553…`) を使った。ONNX Runtime 1.24.4 の配置は確認済み。
- **自動テスト**: test-script 版の lib 全件は `ef3ae49dc` で 22,927 件すべて成功。途中で見つかった `typing_ctrl_t_zero` の失敗は、§1.946 で辞書が後から使えるようになったときにタグの表示を閉じていた本物の不具合で、`c6698e8a3` で直した (独立レビュー ACCEPT)。配布ビルドの test-full は `ef3ae49dc` で 25,035 件成功・120 件対象外 (`c6698e8a3` の 1 回目は 25,028 件成功、成果物は使っていない)。
- **ReleaseChecks (サブ PC 担当がターミナル パネルから実行、利用者了承 2026-12-02「流してよい」)**: キット `relcheck-c6698e8a3-20261202-035333` (run `release-checks-20261202-035642-70e2f9a1`) と、作り直した後のキット `relcheck-ef3ae49dc-20261202-080246` (run `release-checks-20261202-080506-d6f2e1f5`)。どちらも PASS_WITH_WARNINGS で、警告は起動の最初の描画の既知の間 (2026-10-11 に利用者が受け入れ済み、最大 500 ms) と、16 ms 未満の描画の割合が目標の 97% を下回ったこと (WARN のみ) だけ。`Receive-ReleaseCheckResult` で照合した。
- **署名・成果物** (`build-dist.ps1 -SkipVst3Bridge`、2026-12-02 19:17 完了、全 PE / VC runtime gate 通過): 単体exe・setup.exe・core を `signtool verify /pa` で確認。SHA-256: `mimageviewer.exe` `462d11067225782f15c6a94a9a4ec89e55f9d3d1694a419df2938b274f46e9e8` (629,282,904 bytes)、`mImageViewer_setup.exe` `ef4780f00595b0e1a503f14d341f84ff1b2fae55fba1c984da21242477630019` (277,046,744)、`mImageViewer_portable_v5.11.0.zip` `205729e44453c8561e2565dc508920dab2777e461f5855673e959d4b3de41af7` (330,005,073)、`mImageViewer_installer_v5.11.0.zip` `38ea59aabe74495e44ba78a24345a78c1cd8ba6b522561147af2b104ee8fcb58` (276,619,377)。
- **VirusTotal**: 省略。VST3 host (`a149e9e3…`) と mIV Sound は v5.10.1 から変更なし (再署名のみ)。
- **白黒漫画モデルの TensorRT エンジン**: アドオン `mangajanai-trt-v1` を GitHub Release の prerelease (latest にしない) として先に公開した (利用者「TensorRTバックエンドは今すぐ公開して問題ありません」)。32 ファイル・1,134,317,933 bytes で、全ファイルの digest が手元と一致。
- **確認**: 各項目はサブ PC・サブ PC2 で確認済み (§1.939・§1.947・§1.949・§1.959・§1.946・§1.948、観測者はそれぞれの PC の Claude)。利用者がメイン PC のインストーラ版で、AI でタグを付ける・白黒漫画モデルの TensorRT を確かめた (「タグ、TensorRTでの白黒漫画アップスケールも問題なさそう」)。作り直した後の「一覧▼」についての個別の返答は記録していない。統括が利用者のログで、TensorRT の経路 (`TRT route wait: 93.4 ms -> trt (attached)`) と、約 1630×2376 の 2 倍が 16 ページ平均 0.92 秒であることを確かめた。例外の記録は無かった。
- **公開 (2026-12-02 夜、利用者の合図「公開して」)**: タグ `v5.11.0` を `2d784d462` に付け、`git push origin v5.11.0 master:main` で GitHub `main` を `079658a16` から同期。GitHub Release に 4 つの成果物を添付し、digest が手元と一致、latest が v5.11.0、`releases/latest/download/` の 3 つが 200 でサイズ一致。サイトは `deploy-site.ps1 -Apply` で 25 ファイルを上げ、`verify-site.py` は 425 件中 424 件が一致 (`.htaccess` の 403 は想定どおり)。
- **配布チャネル (利用者)**: Vector は申請済み、X の告知も投稿済み。Microsoft Store は、前回の審査に通っていたので今回は更新する (利用者)。Store 用のインストーラを `https://dl.mikage.jp/mimageviewer/v5.11.0/mImageViewer_setup.exe` に置き (`upload-store-installer.ps1`、200・リダイレクトなし・配信された中身の SHA-256 一致)、認定の注意事項は `dist/store-notes-v5110.txt`。2026-12-02 夜に利用者が Partner Center で Package validation を実行中。サブ PC の Sandbox での起動確認 (`store5110`、run `v5.11.0-20261202-194013`、観測者: サブ PC の Claude) は、install exit=0、1 回目・2 回目とも窓が出て応答し続け (responding=False 0 回)、panic なし。Sandbox は閉じた。
- **後始末 (2026-12-02 夜、利用者了承「両方やって」)**: 本体の incremental 67 GB を削除。出荷した 6 項目をバックログから削除 (`dcca0622a`)。§1.946・§1.947・§1.948・§1.949・§1.959 のセッションをアーカイブし、その worktree 5 個 (`.claude\worktrees\`、アーカイブ後も残っていた) と `G:\home\mimageviewer-script-screen-939` を `safe-worktree-remove.ps1` で撤去した (`headtrack-3d-ba41c5` は `Filename too long` で止まったので、reparse point が無いことを確かめて `cmd /c rmdir /s /q "\\?\<フォルダ>"` で残りを消し `git worktree prune`)。ブランチ `script-screen-939` は削除、アーカイブしたセッションのブランチは再開用に残した。C の空きは 499 GB → 874 GB。§1.961 のセッションと worktree は、push 前の検査の導入まで残す。

## v5.10.1 (2026-12-01)

- **対象**: §1.950 だけ (v5.10.0 のタグ `54d5f5102` から切ったブランチ `fix-950-ai-first-request` で開発。master の新しい作業は入れない)。(1) TensorRT のモデルは起動直後の 1 枚目も TensorRT の準備を待つ、(2) DirectML は性能優先の GPU を使い選んだ GPU をログに出す、(A) 白黒漫画モデルの DirectML のセッションは最大 2 個、ORT の警告をログに残す。
- **更新履歴は利用者承認済み (2026-12-01)**。日付は公開日に入れる。本文:

```
### v5.10.1 (2026-12-0X)

- TensorRT を使う設定で、起動して最初の AI アップスケールだけが DirectML で処理され、環境によっては終わらないように見えた問題を修正しました。最初の 1 枚から、TensorRT の準備ができるのを待って処理します。
- 白黒漫画モデルを使うと、ページの高さに合わせて読み込んだモデルが残り続け、GPU のメモリを使い続けていた問題を修正しました。白黒漫画モデルは使った順に 2 つまで残し、それより前のものは解放します。
- DirectML で AI を動かすとき、性能の高い GPU を選ぶようにしました。選んだ GPU はログに記録します。
```

- **配布ビルドの入力**: ブランチ `fix-950-ai-first-request` の `2eba61b19` (v5.10.0 のタグ `54d5f5102` + §1.950 の修正 `e71faf21d` まで + 設計の記録 + 版番号・更新履歴・既知の問題・サイトマップ)。作業ツリーは `C:\home\mimageviewer\.claude\worktrees\happy-gagarin-e0bd8f`。既知の問題のページに、v5.10.1 でも直らない §1.947 (★固定の PDF を Esc で閉じられない) と §1.949 (A/B が無反応) を「次のバージョンで修正します」として足した。
- **テスト (2026-12-01 夜、すべて `run-heavy.ps1` 経由)**: `build-release.ps1 -SkipVst3Bridge` (20:09〜20:31)、test-script 版の lib 全件 22,564 件成功 (20:42〜21:11)、MangaJaNai の実モデル 14 個の倍率テスト (`--run-ignored only`、`MIV_TEST_MANGAJANAI_DIR`) 成功、`build-dist.ps1 -SkipVst3Bridge` の全体テスト 24,684 件成功 (crate 群も成功)。ReleaseChecks は利用者の判断で省いた (AI の経路だけの変更で、サブ PC で個別に確認済み)。依存の確認も v5.10.0 と同じなので省いた。
- **署名・成果物** (build-dist 22:57 完了、全 PE / VC runtime gate 通過): 単体exe・setup.exe・ポータブル版の mimageviewer.exe を `signtool verify /pa /v` で確認 (Open Source Developer Taku Sano、タイムスタンプあり)。Vector 用 zip は手順 11 どおり `Compress-Archive` で別に作った。sha256: 単体exe `5f689409de9a74ce59376b9009224ddef4f5b960827859c0af6983bd15169ac2` (625,478,232 bytes)、setup.exe `0dece31078c74f63fab2302c83953d9749a21635ef520b55c855191253f3a256` (276,387,848 bytes)、ポータブル版 zip `2426f443364995a7b34ace70c6cc8a5d6fbcb8299e5bdcaa22150a6fbf34f08c` (329,059,148 bytes)、Vector 用 zip `ecc612cb68fd750a6c4a44714281697d4866fd8849032eef6a13e7f56bf6d0af` (275,960,326 bytes)。
- **VirusTotal**: 省略。VST3 host (`-SkipVst3Bridge`、vendor の実体は本体の checkout と同じ) と mIV Sound は v5.10.0 から変更なし (再署名のみ)。
- **サブ PC の確認 (修正版の dev-runtime ビルド `e71faf21d`、観測者: サブ PC の Claude、RTX 4060 Ti 16 GB)**: TensorRT の起動直後の 1 枚目が TRT で処理された (待ち 90〜99 ms、写真 (質感保持) 約 11 秒 → 約 5 秒)。DirectML の GPU はソフトウェアのアダプタを除いて RTX 4060 Ti を選んだ。白黒漫画モデルの GPU メモリの最大は 8.8 GB → 4.2 GB。
- **公開 (2026-12-01 23:28〜23:31、利用者の合図「今夜公開でお願いします」)**: 利用者がインストーラ版で確かめた (「いつもと同じくらい」)。統括がログで、`runtime\5.10.1` で動き、TensorRT の 1 枚目が `TRT route wait: 151.8 ms -> trt (attached)` で TensorRT に回ったこと、DirectML が RTX 4090 を選びソフトウェアのアダプタを除いたこと、エラーが無いことを確かめた。日付を 2026-12-01 に直し (`887b1e13c`)、テストのファイル `tests/test_tile_blend.rs` の整形を直して (`af1692a72`、製品の exe に入らない)、タグ `v5.10.1` を `af1692a72` に付けた。ビルドの入力 `2eba61b19` との差は、日付 3 ファイルとこのテストのファイルだけ。push の前の検査は、`.claude\worktrees\` では `cargo fmt --all` がワークスペースを取り違えて失敗し、本体の作業場所から push すると master を検査して長くかかったため、利用者の了承で `PUSH_SKIP_CHECKS=1` で push した (中身の整形は、変えた Rust のファイルを `rustfmt --check` で確かめた。§1.961)。GitHub `main` は動かしていない (v5.10.1 のブランチは master と別の流れ。master へ取り込んだ後に同期する)。GitHub Release に CHANGELOG の節 (715 バイト) と 4 点を添付し、digest が上の sha256 と一致、`releases/latest` が v5.10.1、`releases/latest/download/` の 3 点が 200 でサイズ一致。mikage.to は v5.10.1 のブランチの作業ツリーから `deploy-site.ps1 -Apply` で 6 ファイル (製品ページ・adjustment・changelog・known-issues・settings・sitemap) を上げた。作業ツリーの改行コードが本体と違い、変えていないファイルまで差分に出たので、各ファイルの改行コードを本体の作業場所 (今のサイトの元) に合わせてから上げた。`verify-site.py` は 411 件中 410 件一致 (`.htaccess` の 403 のみ)。
- **公開の後**: Vector 申請済み・X の告知済み (利用者)。5ch への返信は利用者が別のセッションで進める。v5.10.1 のタグを master に取り込んだ (`7a5984a75`)。GitHub `main` は、v5.10.1 のタグが master と別の流れにあるため強制 push が要るので動かさず、**v5.11.0 の公開まで v5.10.0 の時点 (`079658a16`) のまま置く** (利用者 2026-12-01)。v5.11.0 のタグは v5.10.1 を含む master の上に付くので、そのときに強制なしで進める。

## v5.10.0 (2026-12-01)

- **対象**: §1.925 (白黒漫画モデル MangaJaNai と色味の許容量)・§1.931 (色覚シミュレーション)・§1.926 (AI アップスケールの CPU 側の高速化)・§1.927・§1.913・§1.935・§1.936・§1.937・§1.940・§1.943・§1.933・§1.934・§1.869・§1.923・§1.921、§1.916 は計測だけ。§1.934 以外はサブ PC かサブ PC2 で確認済み (§1.934 は実機で確かめる手段が無い)。更新履歴は利用者承認済み (15 項目、4,413 バイトで短縮版なし)。
- **配布ビルドの入力**: master `54d5f5102`。ReleaseChecks のキットは `ac23cec6a` で作った。間の差分は、バックログ・設計の文書と、起動時の「重要な変更点」のスナップショット画像 2 枚 (`tests/snapshots/startup_whats_new_*.png`) だけで、製品のコードは変わらない。
- **依存**: PDFium 8179・FFmpeg n7.1.5-16・LibRaw 0.22.3・libavif 1.4.2・ONNX Runtime DirectML 1.24.4 は最新。Rust 1.100.0 (1.100.1 あり)・mIV Sound の元 (EffeTune v0.19.0、v0.20.0 あり)・通常のクレートの小さな更新 10 件は今回は上げない。記録済みのクラッシュは 17 種すべて扱い済み。`cargo fmt --all --check` 成功、viewer_context_audit (テスト 69 件と本体の監査) 成功。
- **自動テスト**: master `e106359ef` の lib 全件 22,342 件成功。test-script の lib 全件は `e106359ef` と `ac23cec6a` でそれぞれ 22,504 件中 1 件失敗 (前者は §1.865、後者は §1.814 (i) の動画の EOF のテスト。どちらも単独で流し直して全成功)。配布ビルドの全体テストは、1 回目が起動時の「重要な変更点」のスナップショット 2 枚の差で失敗 (v5.10.0 の項目を足したため。新しい画像を目で確かめて更新、`54d5f5102`)、2 回目で 24,624 件成功。1 回目の `build-dist.ps1` の起動は、利用者のインストール版 mIV が起動中で、最初の確認で止まった (利用者が終了してやり直し)。
- **ReleaseChecks (サブ PC 担当がターミナル パネルから実行、利用者了承 2026-11-30 23:3x「流してよい」、事前確認 1 回と本番 1 回)**: キット `relcheck-ac23cec6a-20261130-144030` (manifest SHA-256 `0095323cffffddb144442ea9c9a48e2389af66a7835e24c217684470e4eb4a12`)、run `release-checks-20261130-150548-776951e3`。事前確認 READY。本番 EXIT=0 の **PASS_WITH_WARNINGS**、`Receive-ReleaseCheckResult.ps1` の照合も同じ。idle 5 ケースはすべて PASS。perf-cached / perf-uncached は描けたフレームの 16 ms 未満の割合が 0% (p95 約 32 ms) の WARN だけで、100 ms 超の止まりは 0 件、`pre_grid` の p95 は 0.26 / 0.28 ms。サブ PC の夜間試験 (01:05) は利用者の希望でこの間止め、終わった後に戻した。依頼文を `\\tsclient` から直接読ませたため、サブ PC で許可の確認が出て止まり、利用者が許可した (雛形に「C: へコピーしてから読む」を足した、`a846ee5b8`)。
- **署名・成果物**: `build-dist.ps1 -SkipVst3Bridge` (02:01 完了、全 PE / VC runtime gate 通過)。単体exe・setup.exe・ポータブル版の mimageviewer.exe を `signtool verify /pa /v` で確認 (Open Source Developer Taku Sano、タイムスタンプあり)。sha256: 単体exe `eb20994152cfa3643833a1c62a4f83a5d4add041da4d9eb06537e0a742c9b78c` (625,461,336 bytes)、setup.exe `40a1adffc128f4bb12871295e62fc4b2518befca420e5bdc02e5e46c250fbe7b` (276,271,184 bytes)、ポータブル版 zip `af2a877e1bf4e5b42b2457323654f970526fd2671df78a428e9e11ae92e8789e` (329,282,681 bytes)、Vector 用 zip `e754520a43a1e902fd6cf61075844aa3e6b77b562ce1e030a85b2567ee8d4d0c` (275,843,670 bytes)。
- **VirusTotal**: 省略。VST3 host (`a149e9e3…`) と mIV Sound は v5.9.0 から変更なし (再署名のみ)。
- **利用者の実機確認 (インストーラ版、メイン PC、2026-12-01 午前)**: v5.9.0 の上から入れ、依頼した 1〜3 (起動時の「重要な変更点」に v5.10.0 が出る、白黒漫画モデル、色覚シミュレーションの Ctrl+Alt+V) は問題ないと利用者が確認した。確認中に、★固定の一覧から開いた PDF を全画面の Esc / × で閉じられない件を利用者が見つけた。利用者が v5.9.0 でも同じになることを確かめ、「ページを直接開く」が ON のときだけ起きると観察した。退行ではないので、v5.10.0 では直さずに公開する (§1.947、次の版で優先)。同じ日に利用者が見つけた A/B ボタンの無反応 (記憶した場所が消えて親が残るとき) も v5.9.0 から同じコードで、サブ PC2 の比較 (観測者: サブ PC2 の Claude) でもフォルダが在るときは両版に違いがなかったので、直さずに公開する (§1.949、次の版)。
- **公開 (2026-12-01 昼、利用者の合図「公開をお願いします」)**: タグ `v5.10.0` を `54d5f5102` に付けて push、GitHub `main` を `079658a16` (文書だけの追加) へ同期。GitHub Release に CHANGELOG の節 (4,388 バイト) を本文として 4 点を添付し、各 asset の digest が上の sha256 と一致、`releases/latest` が v5.10.0、`releases/latest/download/` の setup.exe・単体exe・ポータブル版 zip が 200 でサイズ一致。mikage.to は `deploy-site.ps1 -Apply` で 10 ファイル (製品ページ・マニュアル 7 ページ・privacy・sitemap) を上げてサーバ側の SHA-256 が一致、`verify-site.py` は 424 件中 423 件一致 (残りは想定どおりの `.htaccess` の 403)。
- **配布チャネル (利用者)**: Vector は申請済み。Microsoft Store は前の申請がまだ審査中のため、今回は出さない。X の告知は投稿済み。
- **後始末**: 本体の incremental 67 GB を削除。取り込み済みで未コミットの変更が無い worktree 9 個を撤去した (利用者了承)。`.claude\worktrees\` の 7 個は登録が外れて中身も消えたが、待機中のセッションが作業場所にしているため空のフォルダが残る。G: の 2 個 (`fix933`・`script927`) はフォルダごと消え、ブランチも削除した。

## v5.6.0 (2026-11-23)

- **対象**: §1.827 (ツリーの仮想化)・§1.828・§1.834・§1.835 / §1.838・§1.839・§1.840・§1.842・§1.844・§1.849・§1.850・§1.851・§1.855・§1.856・§1.818 (ブラウザ連携の本体側。拡張機能は未公開)・§1.858 A。どれもサブ PC かサブ PC2 で確認済み。更新履歴は利用者承認済み (16 項目、7,959 バイトで短縮版なし)。既知の問題から絞り込みの範囲指定の節を外した。「重要な変更点」の登録はなし (操作・既定の変更がないため)。マニュアルの左のリンク一覧に「ブラウザ連携」を全 35 ページそろえた。
- **配布ビルドの入力**: master `77d160498`。ReleaseChecks のキットは `1af9508e1` で作った。間の差分は、バックログの文書 (§1.865) とキットを作る道具の修正 (`77d160498`、ブラウザ連携の exe の照合を足した。製品のコードは変わらない) だけ。
- **依存**: PDFium 8165・FFmpeg n7.1.5-16・LibRaw 0.22.3・libavif 1.4.2・ONNX Runtime DirectML 1.24.4・Rust 1.100.0 はどれも最新。通常のクレートの小さな更新 14 件と mIV Sound の元 (EffeTune v0.19.0) は今回は上げない。記録済みのクラッシュは 17 種すべて扱い済み。`cargo fmt --check` 成功。
- **自動テスト**: master `d3858cfc1` の lib 全件 19,890 件成功。test-script の lib 全件は `b00613feb` で 20,050 件中 1 件失敗 (§1.865、並列のときだけ落ちるテスト。単独 5 回は全成功)、配布の入力 `77d160498` で 20,050 件すべて成功。配布ビルドの全体テストは 22,068 件成功。1 回目の `build-dist.ps1` は、全体テストの前提の `target\release\mimageviewer-browser-host.exe` が無く (今回初めて加わった exe)、テストの前のビルドで止まった。その exe だけを先に作って流し直した。
- **ReleaseChecks (サブ PC 担当がターミナル パネルから実行、利用者了承 2026-11-23 午前、事前確認 1 回と本番 1 回)**: キット `relcheck-1af9508e1-20261123-012334` (manifest SHA-256 `bd59de57ae560ea39c25b0dbeef5e298b2b638f2c7c131d9b9cb698953f824d7`)、run `release-checks-20261123-012604-a077d1e4`。事前確認 READY。本番は **FAIL (exit 1)**、`Receive-ReleaseCheckResult.ps1` の照合も FAIL / 1。idle 5 ケース PASS (CPU 1 コア比 0.002〜0.005、測定区間の frame 0)。perf cached は PASS_WITH_WARNINGS (起動の最初の frame の gap 442 ms、上限 500 ms。drawn <16 ms 0%、p95 32.6 ms、pre_grid raw p95 0.20 ms)。**perf uncached は FAIL**: 起動直後の frame 1→2 が 504 ms で上限 500 ms を超え、unexplained に分類された (ほかの数値は 256 folder load・Ctrl+Down 5・検索完了、drawn <16 ms 0%、p95 32.0 ms、pre_grid raw p95 0.21 ms)。統括が同じログを判定に上限 505 ms で通すと known-startup-first-frame になり、上限以外の条件は満たしていた。同じサブ PC の v5.5.1 は 461・451 ms。**利用者の判断で、理由付きの FAIL として記録して配布へ進めた** (利用者の言葉: 「理由付きで進める」)。続きは §1.866。キットを作る道具がブラウザ連携の exe の照合に追いついておらず、キットを作る前の検査で止まったので直した (`77d160498`、`test-release-check-safety.ps1` 成功)。
- **署名・成果物**: `build-dist.ps1 -SkipVst3Bridge` (11:32 完了、全 PE / VC runtime gate 通過)。単体exe・setup.exe・ポータブル版の mimageviewer.exe と mimageviewer-browser-host.exe・mimageviewer-vst3-host.exe を `signtool verify /pa /v` で確認した (Open Source Developer Taku Sano、RFC3161 timestamp あり)。sha256: 単体exe `31db2b6ffd9d8c2054ad7fc33f0f06b843aa15510a5386f0077d1cc7df89292f` (610,025,560 B)・setup.exe `6b17de4bcca40b1eb823573b232746020a46d8625974014de1c6a030a46370df` (273,791,952 B)・Vector zip `9cc7809c2d073573b18b9073238d70c815c1bfb7a264394fb360fa6e00539831` (273,363,432 B)・ポータブル zip `ab97a1846d15ac05286cb0298052c59c8ee98b8b67d17465df2a26af8c3316d1` (325,657,917 B)。
- **VirusTotal (2026-11-23、送信は利用者の了承のうえ利用者が実行、結果は ClaudeCode が結果ページで確認)**: 新しく加わった `mimageviewer-browser-host.exe` (署名済み、814,680 bytes) sha256 `809a7c76aea8290b28e5d8f794e906a876797c6d88dfdf8a9693c59e0593425e` — 0/71、Google・Microsoft とも Undetected。https://www.virustotal.com/gui/file/809a7c76aea8290b28e5d8f794e906a876797c6d88dfdf8a9693c59e0593425e 。VST3 host と mIV Sound は v5.4.0 から変更なし (再署名のみ) なので省略。
- **利用者の実機確認 (インストーラ版、メイン PC)**: v5.5.1 の上から入れて起動。ツリーの表示が軽くなったこと、ブラウザ連携の設定項目を利用者が確認した。起動時に「前回の終了について」が出たが、前日 (11-22) 19:06〜19:10 ごろに前の版の画面が止まったまま終わった記録によるもので、今回のインストールとは関係しない (統括がログで確認、§1.867)。「重要な変更点」は登録していないので出ない (今の作りどおり)。

## v5.5.1 (2026-11-22)

- **対象**: §1.836 だけ (一覧からフォルダツリーへのドラッグで、移動のときも「＋ コピー」と表示される件。v5.5.0 の §1.464 の不具合)。配布ビルドの入力・タグ v5.5.1・main はどれも master `aa6f06685`。利用者決定 (2026-11-21): v5.5.1 は §1.836 だけ。更新履歴は利用者承認済み (短縮版なし)。既知の問題からツリーのドラッグの節を外した。
- **CI 相当**: push 後の CI (main `aa6f06685`) は成功。
- **自動テスト**: `aa6f06685` の lib 全件 19,381 件成功、test-script の lib 全件 19,537 件成功。配布ビルドの全体テストは 3 回目で 21,505 件成功。2 回目は `app::tests::still_window_mode_key_tests::remote_acquire_cancels_archive_open_before_direct_or_converted_completion` と `remote_acquire_cancels_main_epub_modal_before_published_completion` の 2 件が失敗した。同じソースの lib 全件 2 本では通っているので、負荷で落ちるテストと判断して流し直した (§1.847)。1 回目は、別の worktree の dev core が起動中だったため、開始前に止まった。
- **署名・成果物**: 3 回目の `build-dist.ps1 -SkipVst3Bridge` は、ポータブル版の署名で `No certificates were found` になり止まった (SimplySign のセッション切れの見込み、未確認)。利用者が SimplySign にログインし直した後、同じソースで `-SkipRustTests` を付けて署名とパッケージだけをやり直した (09:46 完了、全 PE / VC runtime gate 通過)。単体exe・setup.exe・ポータブル版の mimageviewer.exe を `signtool verify /pa /v` で確認した (Open Source Developer Taku Sano、RFC3161 timestamp あり)。sha256: 単体exe `3b093217c71f496b8b894f3f065cb157eb680fa88cc9fd70b1ccd02e74f2f607` (609,352,280 B)・setup.exe `5bad37b45ccf45bba5b1a0d998f82c9e71dda1a8c360f5532b1d71dc14829cc0` (273,499,168 B)・Vector zip `2191f55d164c1e3f08067c3e4cbea0644466279a6963c311ef107f7ccfa4c91c`・ポータブル zip `21d74db11c66632e01ef56bad88f68e9d99ccc29f9a7c619862c86aeed3d9b0d` (325,018,408 B)。
- **VirusTotal**: 省略。VST3 host と mIV Sound は v5.4.0 から変更なし (再署名のみ)。
- **ReleaseChecks (サブ PC 担当がターミナル パネルから実行、利用者了承 2026-11-21 22:33)**: 1 回目はキット `relcheck-c54ecfd7e-20261121-171651` (manifest SHA-256 `7a42bd3b22877d1d75b0e0f8af8a96d98cb02cdbbb998438b687ccf5f79136c6`)。診断 artifact = `aa6f06685` + `30dbcfc43` (`c54ecfd7e`)。違いは test-script feature の中の観測と台本、それに製品の完了条件の関数への切り出し (挙動不変、独立レビューで同値と確認)。配布物には切り出しを含まない。run `release-checks-20261121-220921-45d79cbd` は **SKIPPED** (2026-11-22 07:09〜07:12、観測者はサブ PC 担当。戻った結果はメイン PC の照合でも SKIPPED)。seed-profile・seed-perf-cached は PASS。static-foreground の実要求が 256 px で、前提の 374±8 にならず環境不成立、後の 6 ケースは未実行。原因はサブ PC が 96 DPI (100%) で、374 px は 150% DPI の窓 1328×900・7 列を前提にした値だったため (試験の作りの問題で、製品の不具合ではない)。static のケースの窓・列数を DPI の表から選ぶよう試験側を直した (`ba843eaec` + `8f580f973`、artifact は `c54ecfd7e` のまま)。2 回目はキット `relcheck-c54ecfd7e-20261121-225440` (manifest SHA-256 `bd459b91b993811938f7e97a6894909308e6ed64fd9c567d65fe190b0ef38c3f`、利用者了承 2026-11-22 09:20 頃「ReleaseCheckをサブPCで実行をお願いします。」)。事前確認は READY、run `release-checks-20261122-002308-42a02bd8` は **FAIL** (2026-11-22 09:23〜09:24、観測者はサブ PC 担当。メイン PC の照合でも FAIL)。seed-profile の台本が、検索の前に mIV の窓の前面を 20 秒取り戻せずに止まり、7 ケースは未実行。前面を取った窓は記録に残っていない。前面が取れないことは設計上は環境不成立 (SKIPPED) だが、台本から環境不成立を出す手段が無く FAIL として数えられた (試験側の問題で、製品の不具合ではない)。表の修正は効いていた (seed の static の要求が 373 px)。 前面の記録と分類を足した (`9a7b711b4`、artifact を `99c0eea48` に作り直し)。3 回目はキット `relcheck-99c0eea48-20261122-014708` (manifest SHA-256 `ef841d872b9a720065bb3331027428cbc7b62468c7dd9ece09001d986f74d22c`、利用者了承 2026-11-22 10:51 頃)。事前確認は READY、run `release-checks-20261122-023742-299451f6` は **FAIL** (観測者はサブ PC 担当。メイン PC の照合でも FAIL)。seed の 2 つと static-foreground は PASS。static-background が待機の入口で止まり、後の 5 ケースは未実行。前面の記録では、前面は mIV 自身の別の窓 (winit の内部の窓) に移っていて、他のプロセスではなかった。原因は、試験側が root の窓を Process.MainWindowHandle で取り違え、winit の内部の窓へ前面化を要求していたこと (推定)。mIV が知らせる root の窓だけを使うよう直した (`3f60030ce`、artifact を `fd6f3abf4` に作り直し)。4 回目はキット `relcheck-fd6f3abf4-20261122-035048` (manifest SHA-256 `65367d1cb1edadfd7ad4c03e6cd0a7351f27542b0e72093dbd67c6a3232c893d`、利用者了承 2026-11-22 12:57 頃「サブPCは今何かのテストを進めているようです。空き次第ReleaseCheckも流して問題ありません。」)。事前確認は READY、run `release-checks-20261122-042738-1a29230b` は **PASS_WITH_WARNINGS** (2026-11-22 13:28 頃、観測者はサブ PC 担当。メイン PC の照合でも PASS_WITH_WARNINGS / exit 0)。9 ケースとも PASS、perf の 2 つだけが PASS_WITH_WARNINGS。警告は、起動の最初の frame の gap (461・451 ms、上限 500 ms、利用者了承 2026-10-11) と、drawn <16 ms の割合 0% (p95 32〜33 ms。RDP の描画の間隔によると見ている、未確認) で、どちらも判定を変えない WARN。前面の記録では、どのケースでも内部の窓が前面になった行は無い。v5.5.1 の公開は ReleaseChecks を待たずに進める (利用者の決定)。サブ PC (RTX 4060 Ti、1920×1080、RDP) の数値は、サブ PC の記録どうしでだけ比べ、メイン PC の記録とは比べない。
- **サブ PC の確認 (観測者はサブ PC 担当、2026-11-21 22:11〜22:19、v5.5.0 + `833e7c7b5`)**: 移動は「→ (フォルダ名) へ移動」、Ctrl では「＋ (フォルダ名) へコピー」と表示され、表示と結果は全回で一致した。落とせない行は禁止の印。一覧の空白が「＋ コピー」のままになる件は §1.844 (v5.6.0)。
- **実機確認 (利用者、インストール版)**: インストーラでの確認を依頼した後、利用者から「公開へ進める」の返事 (2026-11-22)。
- **公開 (2026-11-22 09:56)**: GitHub Release v5.5.1 (latest)、資産 4 点のサイズが手元と一致。`releases/latest/download/` の 3 点は 200 で、サイズも一致。mikage.to へ 3 ファイルを反映 (製品ページ・更新履歴・既知の問題。サーバ側 SHA-256 一致、verify-site 405/406 = `.htaccess` の 403 のみ)。
- **Vector・MS Store**: v5.5.1 も申請しない (利用者決定 2026-11-22「今回も見送る」)。

## v5.5.0 (2026-11-21)

- **対象**: 配布ビルドの入力は master `e0506e420` (製品コードは Ctrl+S / Ctrl+T の修正を取り込んだ `120ff61fb` と同じ、以降は版番号・文書・リリース用スクリプトの自己検査のみ)。タグ v5.5.0・main は `36d603f3e` (入力との差は更新履歴の文言・既知の問題・サイトマップだけ)。v5.4.0 以降の §1.816・§1.476・§1.462・§1.740・§1.464 (+§1.821)・§1.762・§1.822・§1.823〜1.826・§1.827 候補 F・§1.830、Ctrl+S / Ctrl+T の入力不能の修正 (ブランチ favsearch-typing-investigation)、テスト基盤の §1.817・§1.814 (g)。§1.818 は見送り (次版)。利用者決定で予定 (11-23) を前倒し。更新履歴は利用者承認済み (7,641 バイト、短縮版なし)。「重要な変更点」に Ctrl+T の欄を空にしたときの動きの変更を必読、長さの並べ替え・ツリーへのドラッグを目玉で追加。
- **依存物**: `check-dependency-updates.ps1` で PDFium・FFmpeg・LibRaw・ONNX Runtime・Rust・egui は最新。普通の crate 7 個と EffeTune Mixwright v0.19.0 は今回は上げない。
- **CI 相当**: `cargo fmt --check` 成功。push 後の CI (main `36d603f3e`) は成功。
- **自動テスト**: master `575633638` の lib 全件 19,324 件成功、test-script の lib 全件 19,480 件成功。配布ビルドの全体テスト 21,448 件成功 (1 回目は mIV のインストール版が起動中で開始前に停止、2 回目は全体テストの後に `test-release-build-safety.ps1` が 78681129f 由来の偽 cargo の不足で失敗し `febf32a8f` / `e0506e420` で修正 (Codex 実装、Sol xhigh レビューの P2 を対応、もう 1 件の P2 は配布に使わない計測用の検査で次版)、3 回目で全段通過)。
- **ReleaseChecks (9.6 / 9.7)**: **公開前には実施していない** (統括の手順漏れ。公開後に判明)。公開後に流し始めたが、ビルドの後に計測が急に始まる形を避けたいという利用者の判断で、ビルドの途中で止めた (計測は未開始)。利用者決定 (2026-11-21): ReleaseChecks をサブ PC で流せるようにしてから、次回から公開前にサブ PC で行う。公開後にサブ PC で v5.5.0 のキットを 3 回試みたが、試験側の問題で本番が成立しなかった (1 回目: 試験用ビルドが証拠フォルダの場所をビルド時の root で確かめるため、キットの置き場所が合わず mIV の起動前に停止。2 回目: 応答しない「設定」アプリの窓が前面に残り、事前確認が NOT_READY。3 回目: 事前確認は READY、本番の seed の検査が「seed search expected hit set not proven」で SKIPPED。台本が検索の結果を一覧へ入りきる前に読んでいた試験側の不具合)。v5.5.0 では流し直さず、v5.5.1 の ReleaseChecks で代えた。bench (9.5) は検索の索引・照会を変えていないため省略。
- **panic.log**: 54 件 17 種すべて disposition あり。製品ページのカード 53 件は上限内。
- **署名・成果物**: `build-dist.ps1 -SkipVst3Bridge` (署名あり)。単体exe・setup.exe・ポータブル版の mimageviewer.exe を `signtool verify /pa` で確認 (exit 0、Open Source Developer Taku Sano、timestamp あり)。全 PE / VC runtime gate 通過。sha256: 単体exe `aafc41f6e4f4be866df9308f3bf5a4ebfc311f2710f00bf3a6ed6d2b25956b43` (609,343,576 B)・setup.exe `10ea7e997426330d30fcfd7024393d85f6ff0bb5644f6806df215836e61a0b4a` (273,477,592 B)・Vector zip `656ba3b0eb6ae9333b5fd86ff37f57d57ad6eeab5a674e0cd73766b975e41bba`・ポータブル zip `4e2ff2d69540ba4a92d8100744cbccaa747f8feba0d9555b212a073dbc528829`。
- **VirusTotal**: 省略。VST3 host と mIV Sound は v5.4.0 から変更なし (再署名のみ)。
- **実機確認 (利用者、インストール版)**: 問題なし (2026-11-21)。
- **サブ PC の確認 (観測者はサブ PC 担当、master `120ff61fb` の build-dev)**: Ctrl+S / Ctrl+T (v5.4.0・修正前は入力できず、修正後は英字・IME とも入力できた)・§1.823〜1.826 (軽微 2)・§1.476 (軽微 2、v5.4.0 から)・§1.762 (軽微 2: 範囲指定で 1 文字目でメニューが閉じる件は既知の問題に掲載し更新履歴から文言を外した)・§1.816 PDF / NIS / Anime4K (問題なし)・§1.462 (軽微 2、以前から)。§1.464 の確認は公開後に届き、ツリーへのドラッグが移動でも「＋ コピー」と表示される件を §1.836 として v5.5.1 で直す (利用者決定、既知の問題に掲載)。§1.830・§1.740 は公開後に確認。
- **公開 (2026-11-21 15:12)**: GitHub Release v5.5.0 (latest)、資産 4 点のサイズが手元と一致、`releases/latest/download/` の 3 点は 200・サイズ一致。mikage.to 反映 26 ファイル (サーバ側 SHA-256 一致、verify-site 405/406 = `.htaccess` の 403 のみ)。
- **Vector・MS Store**: v5.5.0 は申請しない (利用者決定 2026-11-21: 3 連休中で、連休中に次の版も出す予定のため)。

## v5.4.0 (2026-11-19)

- **対象**: 配布ビルドの入力は master `89bf322a8` (製品コードは §1.815 を取り込んだ `4ac4227ca` と同じ、以降は文書のみ)。タグ v5.4.0・main は `7e32884d1` (入力との差はバックログの記録だけ)。v5.3.0 以降の §1.474・§1.771・§1.778・§1.763・§1.791・§1.795・§1.776 案 B・§1.805・§1.808・§1.802〜§1.807・§1.810・§1.811・§1.815 ほか。§1.809 は見送り (利用者)。
- **依存物**: `check-dependency-updates.ps1` で PDFium・Rust・EffeTune Mixwright・crate 67 個に更新あり。利用者の判断で今回は上げない (§1.816 へ)。FFmpeg は手元の n7.1.5-16 のほうが新しく、検査の表示は名前の比較による誤り。LibRaw・libavif・ONNX Runtime は最新。
- **CI 相当**: §1.803 で撤去した `invalidate_converted_archive_sources_in_parked_contexts` の許可一覧の登録が viewer_context_audit の A4 に当たり、外した (`ff5b18777`)。push 後の CI (main `7e32884d1`) は成功。
- **自動テスト**: master の test-full (`256b29527`) 本体 21,112 件成功。test-script の lib 全件は、§1.474 の K キーの分岐の漏れでコンパイルできず `4735863b8` で直した後、19,160 件中 19,159 件成功 (EPUB の 1 件は負荷時だけ失敗、§1.814 d)。1 回目の配布ビルドの全体テストは全件成功。§1.815 を取り込んだ後の配布ビルドは、os error 1455 で 1 回、負荷時だけ落ちるテストで 2 回 (§1.814 e・f) 止まり、利用者の了承 (2026-11-19「省いて作る」) で `-SkipRustTests` を使った。§1.815 のブランチは lib 全件 19,007 件成功、落ちた各テストは単独の繰り返しで成功。
- **ReleaseChecks (ClaudeCode がターミナル パネルから実行、利用者了承 2026-11-19、first-ai あり)**: `release-checks-20261119-080539-b5f71841` は PASS_WITH_WARNINGS。idle 5 ケースすべて PASS (CPU 1 コア比 0.6% 以下、測定中の描画 0 フレーム)。perf-cached は drawn 16ms 未満 98.35%・max 62ms、perf-uncached は 99.35%・max 35ms。pre_grid p95 0.111 / 0.116ms。first-ai は drawn 8/10 (80%) で目標 97% 未満の警告だけ、100ms 超 0。§1.809 の担当の GPU 計測 (17:15:53〜17:16:26) は診断ビルドの作成中で、測定区間とは重なっていない。
- **panic.log**: 54 件 17 種すべて disposition あり。製品ページのカード 53 件は上限内。マニュアルのサイドバーは全ページ 34。
- **署名・成果物**: `build-dist.ps1 -SkipVst3Bridge -SkipRustTests` (署名あり)。単体exe・setup.exe・ポータブル版の mimageviewer.exe を `signtool verify /pa` で確認 (exit 0、Open Source Developer Taku Sano、timestamp あり)。全 PE / VC runtime gate 通過。sha256: 単体exe `8f02a7a6e677512ad12325a60560c1b38117042d09c3de226854ded94c6783cc` (607,192,152 B)・setup.exe `4564946dfae7382b47d6e5d6d2331f2f2c5c8ee9118062e17b7169ca0da76ad5` (273,402,872 B)・Vector zip `f37f148819aec588eee37dff508319e4ae160f39e27696ccbb56abfc53d42364`・ポータブル zip `dfc63da78246bf74d654609118e5e963337000be7dd5bcd47ec65185963e636c`。
- **VirusTotal**: 省略。VST3 host は C++ を変えず作り直していない (`-SkipVst3Bridge`)、mIV Sound は v5.3.0 と同じ 0.17.0-miv.1。中身は前回検査の版と同じ (再署名のみ)。
- **実機確認 (利用者、インストール版)**: 1 回目のビルドで、窓の閲覧表示 + 上下 HUD・ストリップ固定のときページ内スクロール (上下キー・ホイール・K/J) が動かないことを利用者が発見 (§1.815、原因は表示領域の 1/32 point の丸めの食い違い)。修正後のビルドで利用者が確認し問題なし。サブ PC の確認 (§1.802・§1.804・§1.806・§1.807・§1.810・§1.811、観測者はサブ PC 担当) は master 入りの各項目に記録。
- **公開 (2026-11-19 夜)**: GitHub Release v5.4.0 (latest)、資産 4 点の sha256 が手元と一致、`releases/latest/download/` の 3 点は 200・サイズ一致。mikage.to 反映 11 ファイル (サーバ側 SHA-256 一致、verify-site 405/406 = `.htaccess` の 403 のみ)。
- **Vector**: 利用者が申請 (2026-11-19)。
- **MS Store**: v5.3.0 の再申請が同日に公開された (winget で v5.3.0・sha256 `de314428…3587` を確認)。v5.4.0 はプロパティの修正 (サポートの連絡先が `http://` + メールアドレスの形で開けない) と一緒に申請する (利用者 2026-11-19)。setup.exe を R2 `https://dl.mikage.jp/mimageviewer/v5.4.0/mImageViewer_setup.exe` に配置 (200・サイズと配信 sha256 一致)。Sandbox の起動確認は利用者の判断で省略したが、中止の連絡の前に自動試験が終わっていた (サブ PC、観測者はサブ PC 担当、`C:\miv-sandbox\results\v5.4.0-20261119-225645`): インストール exit 0、初回・2 回目とも窓が出て応答なし 0 件。参考 (サブ PC 担当がログから、未調査): 待機中に描画を再開した回数が初回 6 回・2 回目 1 回で、v5.3.0 の初回 1 回より多い。認定の注意事項は `dist/store-notes-v540.txt` (1,992 字、v5.3.0 版の文字化けしていた「起動中…」「開始」を直した)。
- **X**: 告知を利用者が投稿 (2 件のスレッド)。

## v5.3.0 (2026-11-17)

- **対象**: master `23b60a1b1` (配布ビルドの入力、タグ v5.3.0)。v5.2.1 以降の文字起こし T1・T2、§1.789 (AI アプリ連携中の更新)・§1.769・§1.755 (mIV Sound 0.17.0-miv.1)・§1.767 第 2 段・§1.800 (本を閉じるときのもたつき)・§1.776 案 A・§1.796 (見開きのまま 1 ページ送る)・§1.745/§1.747・§1.773b ほか。更新履歴は利用者承認済み (8,053 バイト、短縮版なし)。「重要な変更点」に §1.745 (動かした画像のクリックで送らない) を必読、文字起こしと 1 ページ送りを目玉で追加。依存の更新は見送り (利用者決定)。既知の問題は変更なし。
- **CI 相当**: §1.767 第 2 段の `replace_mounted_detached_window_binding` が viewer_context_audit の A4 に当たり、許可一覧に登録 (`ade93d03d`)。push 後の CI (main) は成功。
- **自動テスト**: 1 回目の配布ビルドは全体テストの 2 件で停止。(1) launcher の `real_core_source_and_installer_keep_legacy_base_names` が、§1.789 A-1 で `installer/launcher_swap.iss` へ移した名前を古い場所で探していた。(2) 起動時の「重要な変更点」のスナップショット 2 枚 (v5.3.0 の項目を足したための想定どおりの変化。目視で確認して更新)。どちらも §1.789 の master 取り込み後に全体テストを流していなかったため (`23b60a1b1`)。やり直した配布ビルド内の全体テスト 20,639 件成功 (87 skip、再試行なし) と vendor・doc が成功。
- **ReleaseChecks (ClaudeCode が実行、利用者了承 2026-11-17、first-ai なし)**: 1 回目 `release-checks-20261117-091124-3d7204a8` は裏のプロセスから前面を取れず環境で停止。利用者の指示でターミナル パネルから回し直した `release-checks-20261117-091650-6be1ac21` で seed・idle 5・perf 2 が PASS。idle は CPU 1 コア比 0.5% 以下・測定中の描画 0 フレーム。perf-cached は drawn 16ms 未満 99.67%・max 40ms、perf-uncached は 99.01%・max 53ms。pre_grid p95 0.117 / 0.119ms。100ms 超 0。
- **bench**: 10 クエリすべて OK (文字起こしで索引の形式が変わったため実施)。
- **panic.log**: 54 件 17 種すべて disposition あり (`check-panic-log.ps1` exit 0)。製品ページのカード 53 件は上限内。
- **署名・成果物**: `build-dist.ps1 -SkipVst3Bridge` (署名あり)。単体exe・setup.exe・ポータブル版の mimageviewer.exe を `signtool verify /pa` で確認 (exit 0)。全 PE / VC runtime gate 通過。sha256: 単体exe `d4d0c88f8042428fee4cd93cd0e30cc74c0137f684310681d56da6347826e4ff` (603,867,224 bytes)、setup.exe `de31442806d7c9cb73a611afb25e5063ea624215c734c266d6a3d27caee03587` (273,135,400 bytes)、portable zip `3e74294a3dd9ee271d7de860b8bc6779ba553745517b11a274d84884acff006a` (323,847,626 bytes)、Vector zip `f13a3e0583cf6fdce139cddab49f22c038a0a82b71e220ceab9017571acf1550` (272,706,274 bytes)。
- **VirusTotal (2026-11-17、送信は利用者の了承のうえ利用者が実行、結果は ClaudeCode が結果ページで確認)**: `effetune/mIV Sound.vst3/Contents/x86_64-win/mIV Sound.vst3` (8,318,040 bytes、0.17.0-miv.1) sha256 `cd41ed82d465fd466b07f7b5162e01e850fde593229ba72b1e258642075a3364` — 0/71、Google・Microsoft とも Undetected。https://www.virustotal.com/gui/file/cd41ed82d465fd466b07f7b5162e01e850fde593229ba72b1e258642075a3364 。VST3 host は vendor の実体が前回と同じ (`194ddc8d…`) で再署名のみのため送っていない (チェックリスト 12.6)。
- **実機確認 (利用者、インストール版、2026-11-17)**: 確認 4 項目 (§1.776・§1.800・§1.745・§1.773b) は期待どおり。本を閉じたとき 1 回ひっかかりを感じた。perf ログ (統括が解析): 本を閉じて一覧へ戻る 4 回中 3 回は 10〜12 ms で §1.800 の止まりは出ていない。残る 1 回の 345 ms は AI 高画質化の最中の close で、v5.2.1 と推定される前日の session にも同じ形があり (§1.801)、今回の版の変更ではない。最初の全画面の 907 ms は「アニメ拡大」の初回作成 864 ms (§1.776 の案 B の範囲)。2.9 秒・1.7 秒の区間は右クリックメニューを開いていた時間。
- **公開 (2026-11-17 夜)**: GitHub Release v5.3.0 (タグ・main = `23b60a1b1`、main は 08cca1eca から fast-forward)、資産 4 点の sha256 が手元と一致・latest。mikage.to 反映 158 ファイル (mIV Sound 0.17 の説明書と `.htaccess` の許可一覧を含む)、verify-site 405/406 (`.htaccess` の 403 のみ)、DL 3 点 200・サイズ一致。Vector 申請は利用者が実施。
- **MS Store**: setup.exe を R2 `https://dl.mikage.jp/mimageviewer/v5.3.0/mImageViewer_setup.exe` に配置 (200・サイズと配信 sha256 一致)。サブ PC の Windows Sandbox (GPU なし、依頼 69、観測者はサブ PC 担当。統括が watch.txt と画像を確認) で Store と同じ引数のインストール exit 0、初回 180 秒・2 回目 92 秒とも応答なしは 0 件で、初回設定の付いたメイン窓が描かれた。認定の注意事項は文字起こしの任意ダウンロードを足した版に差し替え (1,957 字)。Package validation 中 (利用者の報告)。

## v5.2.1 (2026-11-15)

- **対象**: ブランチ `release-5.2.1` の `be26f0088` (配布ビルドの入力、タグ v5.2.1)。v5.2.0 の後の文書 (`230228e25`) を基点に、§1.773 (表紙の自動切り出し: 綴じ方向の専用設定・画像フォルダの本・寸法の型・高さ全体・本文の保存回転・判定の理由の表示)・§1.775 (SNS 分割を 20 枚まで)・入力履歴のポップアップの配色・動画の時刻原点 (開始時刻が 0 でない MPEG)・環境設定「お気に入りごとに表示状態を記憶する」の配置を載せた修正版。master には v5.3.0 向けの未出荷の変更があるため、master からは出さなかった。更新履歴は利用者承認済み (4,955 バイト、短縮版なし)。「重要な変更点」に綴じ方向の専用設定を必読で追加 (起動時の 2 枚のスナップショットを更新、1093×614 で閉じる操作が見えることを目視)。既知の問題に「本文のページを回転した後も、自動切り出しの結果が前のまま残る」を追加 (次の版で直す)。
- **取り込み**: §1.773 と配置の修正がともに環境設定のサムネイルのページを変えていて、`preferences_favorite_view_state_dark.png` がぶつかった。取り込んだコードで作り直しても変わらなかったので、配置の修正側の画像を使った。§1.773 の `CatalogDb::save` の引数追加に `tests/catalog_integration.rs` が追従しておらず、配布ビルドの全体テストのビルドで止まった (§1.773 側の検証は lib と UI スナップショットだけだった)。既定値を渡す形に直した (`be26f0088`)。
- **実機確認**: §1.773 は利用者が実データで一覧と確認用ビルドを見て「この状態でリリース」と判断。§1.775 は利用者が X で 13 分割を確認。履歴のポップアップの配色は利用者が確認。時刻原点と配置の修正はサブ PC 担当が確認。配布物はインストール版を利用者が入れて確認 (問題なし)。
- **自動テスト**: 配布ビルド内の全体テスト 19,858 件成功 (82 skip、再試行なし) と vendor・doc が成功。test-script feature の lib 全件 17,940 件成功 (76 skip)。UI スナップショット 258 件成功。`cargo fmt --all --check` と `viewer_context_audit` (テスト 69 件・実行) は手元で成功 (リリースブランチは CI 対象外)。
- **ReleaseChecks**: 利用者の判断で省いた (v5.2.0 から 2 日で、一覧の描画と読み込みの経路は表紙の自動切り出し以外を変えていないため)。
- **依存**: v5.2.0 と同じ (同版で確認済み、再実行なし)。VST3 host の実行ファイルは v5.2.0 のビルドと同じ (vendor の sha256 先頭 `f66929ccbdf95314`)、mIV Sound は 0.15.0-miv.7 のまま。中身が変わっていないので VirusTotal は送っていない (チェックリスト 12.6)。
- **panic.log**: 54 件 17 種すべて disposition あり (`check-panic-log.ps1` exit 0)。製品ページのカード 53 件は上限内。マニュアルのサイドバーは全ページ 34。
- **署名・成果物**: `build-dist.ps1 -SkipVst3Bridge` (署名あり)。単体exe・setup.exe・ポータブル版の mimageviewer.exe を `signtool verify /pa /v` で確認 (Open Source Developer Taku Sano、タイムスタンプあり、exit 0)。ポータブル版の PE 26 個がすべて有効な署名。全 PE / VC runtime gate 通過。sha256: 単体exe `0dbc1f26bd665f67eeae232e343b1fad7acc59bcf58e39cd118875dfb891cc73` (593,026,136 bytes)、setup.exe `566786871773da089683733064c808ab9fa6cbf6032654da62b08c34550ccea4` (269,412,344 bytes)、portable zip `866e8c6d794f49a2de78692fc507903c6ccc878f4abbdfaacda165571e4eba9a` (318,032,253 bytes)、Vector zip `964558b37668fd9a63429d816d459ee1c74c9643abe9b87603dd5a80f50b297a` (268,981,905 bytes)。
- **配布ビルドで止まった点**: (1) 利用者の確認用の dev core が普段のデータで動いていた (利用者が終了)。(2) 新しい worktree で release の 5 本が無く、全体テストの launcher build が止まった (`build-release.ps1` で先に作った)。(3) 上の結合テスト。
- **インストーラ**: AI アプリが MCP を使っている間は、インストーラが「AI アプリを終了してから」で止まる (仕様)。利用者は Claude を再起動して入れた。AI 連携中でも更新できるようにする設計を別セッションで検討中。
- **公開後 (2026-11-15 夜)**: GitHub Release v5.2.1 (タグ・main = `be26f0088`、main は 403725b81 から fast-forward)、資産 4 点の sha256 が手元と一致・latest。mikage.to 反映 11 ファイル (sitemap.xml を含む)、verify-site 390/391 (`.htaccess` の 403 のみ)、DL 3 点 200・サイズ一致。v5.2.1 の worktree は htdocs が CRLF で checkout されていて、そのままでは中身の同じページまで差分になった。前回反映したファイル (C:\home\mimageviewer の作業ツリー) と同じ bytes に揃えてから上げた。 Vector 申請・X 告知 (2 件のスレッド) は利用者が実施。MS Store は v5.2.0 がまだ審査中のため今回は更新しない (利用者判断)。

## v5.2.0 (2026-11-13)

- **対象**: master `43f174e3f` (配布ビルドの入力)。v5.1.0 以降の §1.718・§1.732・§1.733・§1.751〜§1.753・§1.754 (PDFium)・§1.756・§1.759・§1.764 (手動・自動の表紙範囲、回転は §1.773 で次の版)・§1.766・§1.767 第 1 段・§1.770・§1.682/§1.688・§1.690 (名前で検索とタイトル表示の修正)・ツリーのクリックで中央へ寄せない・履歴の消去 2 種の割り当て・§1.483 (ReleaseChecks の台本)。更新履歴は利用者承認済み (8,121 バイト、短縮版なし)。公開前に `bd417429d` (監査の許可一覧と記録のみ、製品コードの変更なし) を追加。さらに利用者の判断で §1.764 の UI 修正 (メニューの位置・ダイアログのボタンを下端へ・画像の周りの余白、`0a10f19b2`) を取り込み、master `e74bed0f7` で配布ビルドを作り直した (以下の配布ビルド・署名・成果物はこの作り直し後のもの)。
- **サブ PC の実機確認 (サブ PC 担当の観測)**: 依頼 37 (§1.755、次の次の版へ)・38 (§1.770)・39 (§1.767 第 2 段、次の版へ)・40 (§1.769、次の版へ)・41 (§1.764)・48 (§1.764 の UI 修正。開き直したときの大きさは §1.777 で次の版へ)・42/42b (§1.682)・43/44 (§1.690)・45 (ツリーのクリック)・46/47 (履歴の消去)。取り込んだ項目はすべて期待どおり、または既存の作り・手順書の想定違いと判断。
- **CI 相当**: `cargo fmt --all --check` 成功。`viewer_context_audit` は §1.718 の `evict_legacy_cover_thumbnails` が A4 違反 → 許可一覧に登録 (`bd417429d`、独立 Sol / xhigh が構造的な変更に同意)、テスト 69 件・実行とも成功。
- **自動テスト**: 作り直した配布ビルド内の全体テスト 19,672 件成功 (再試行なし。作り直す前は 19,664 件成功)。test-script feature の lib 全件 17,747 件成功。master の lib 全件は負荷時に `section1375_large_physical_scan_10k_100k` が 600 秒で時間切れになることがあり (単独では約 110 秒、§1.765 に記録)、配布ビルド内では成功。UI スナップショット 257 件成功 (v5.2.0 の「重要な変更点」で 2 枚を更新、1093×614 で閉じる操作が見えることを目視)。
- **ReleaseChecks (ClaudeCode が実行、利用者了承 2026-11-13、`-IncludeFirstAi` 付き)**: 1 回目 `release-checks-20261113-042713-611ed898` は static-background の開始時に前面の窓の不一致 (環境) で停止、自動再試行なし。利用者が窓を最小化・通知を止めて 2 回目 `release-checks-20261113-050011-2e1435fd` (`-SkipBuild`、同じ診断 artifact)。
  - seed・idle 5・perf 2 は PASS。idle の CPU 1 コア比 0.001〜0.004、測定中の描画 0 フレーム。perf-cached は drawn 16ms 未満 302/303 (99.67%)・p95 10ms・max 27ms、perf-uncached は 303/304・p95 10ms・max 26ms。pre_grid raw p95 0.084 / 0.090ms。100ms 超 0。
  - **first-ai は FAIL (既知として出荷、利用者決定)**: §1.483 の台本修正で初めて最後まで走り、最初に全画面を開いた直後の全画面 viewport の 2 コマ目で 490ms (`immediate_viewport run=487ms`、AI の action の前)。10-29 の run でも同じ場所で 544ms あり、今回の版の変更ではない。§1.776 に記録。
- **bench**: 検索の採点・索引のコード、toolchain、tantivy に変更がないため実施していない。
- **依存**: PDFium (chromium/8152 が出ているが今回 8138 へ上げたばかり)・Rust 1.100・mIV Sound 上流 v0.17.0 は次の版以降 (利用者了承)。ほかは最新か通常の crate の小更新のみ。
- **panic.log**: 54 件 17 種すべて disposition あり (`check-panic-log.ps1` exit 0)。
- **署名・成果物**: `build-dist.ps1 -SkipVst3Bridge` (署名あり)。単体exe・setup.exe の署名が有効なこと (Open Source Developer Taku Sano、タイムスタンプあり)、ポータブル版の exe・DLL 27 個がすべて署名済みで有効なことを確認。sha256: 単体exe `f8ecffb6c886244cadbfac7f2a65fe0122cebb116cc8155be6b7d5bf35cb130b` (593,435,224 bytes)、setup.exe `99e21570f6d7b0e6425be0cb9b3aafbbabe854a4406d45377db5edc3efdc33a4` (269,492,776 bytes)、portable zip `79077f8d1210e285d3bbc558da69d9f30525985e242f614557d64560688df5b4` (317,886,560 bytes)、Vector zip `8df68825c789b7986ff18937423f7e6d7cf90302f9a3a65de2f4dd11740ec3cb` (269,062,221 bytes)。作り直す前の成果物 (単体exe `a2cb0f59…` など) は公開していない。
- **VirusTotal (2026-11-13、送信は利用者の了承のうえ利用者が実行、結果は ClaudeCode が結果ページで確認)**: 下の 2 件は作り直す前の成果物で確認したもの。作り直した後は、どちらも中身が同じで署名だけが付け直されている (大きさは同じ、sha256 は vst3 host `9a86d46dede544a516a0175bf0f2c326ada1dec3079c538f0bc49536c86f44b6`、mIV Sound `cbb187555102e9056461c8218b6424c07679a491990fd4ef10130cddd1debf96`)。中身が変わったときだけ確認する方針 (checklist 12.6、利用者決定 2026-11-13) により、送り直していない。
  - `mimageviewer-vst3-host.exe` (1,239,128 bytes) sha256 `958840b3e0fc5d8e883036c2e08416869730af98f9f22705a9f1c0ce215ba431` — 0/71、Google・Microsoft とも Undetected。https://www.virustotal.com/gui/file/958840b3e0fc5d8e883036c2e08416869730af98f9f22705a9f1c0ce215ba431
  - `effetune/mIV Sound.vst3/Contents/x86_64-win/mIV Sound.vst3` (5,894,232 bytes) sha256 `caaa4591b37c7f572381e3b6b28e9f4eff78afac22dfb947af590d0d34e73a35` — 0/71、Google・Microsoft とも Undetected。https://www.virustotal.com/gui/file/caaa4591b37c7f572381e3b6b28e9f4eff78afac22dfb947af590d0d34e73a35
  - 次回からは中身が変わったときだけ検査する (利用者決定、チェックリスト 12.6 を更新)。
- **公開後 (2026-11-13 夜)**: GitHub Release v5.2.0 (タグ・main = `81777f69d`)、資産 4 点の sha256 が手元と一致・latest・CI 緑。mikage.to 反映 19 ファイル + sitemap.xml、verify-site 403/404 (`.htaccess` の 403 のみ)、DL 3 点 200・サイズ一致。sitemap.xml はサイト直下のフォルダが別アカウントの持ち物で tar の削除→作成が失敗したため、`deploy-site.ps1` の展開を `--overwrite` (既存ファイルへ上書き) に直して上げた (これまでの手作業の scp 上書きが不要になる)。プライバシーポリシーの英語版に「撮影地点を地図で開く」が抜けていたので追記して反映 (`36d899b28`)。Vector 申請は利用者が実施。Store 用 setup.exe を R2 `https://dl.mikage.jp/mimageviewer/v5.2.0/mImageViewer_setup.exe` に配置 (HTTP 200・サイズと配信 sha256 一致)。認定の注意事項は審査手順に関わる変更がないため前のまま。Package validation は 11-14 に合格し、利用者が審査へ送信した (利用者の報告)。

## v5.1.0 (2026-11-10)

- **対象**: master `abdce7690` (配布ビルドの入力)。v5.0.0 以降の 3D 写真 (depth-parallax)、§1.452・§1.675/§1.676・§1.691・§1.697・§1.726・§1.731・§1.735・§1.741・§1.750 と、一覧の行が窓より高いときの表示位置の修正。更新履歴 (4,782 バイト、8 KB 以内なので短縮版なし) と「重要な変更点」の must_read (書庫内フォルダの直接表示) は利用者承認済み。
- **CI 相当**: `viewer_context_audit` を手元で実行し、3D 写真 stage B (`dee2fd1ec`) が足した、どこからも呼ばれていない `ViewerContextBundle::panorama_state` で A4 違反 1 件。`#[cfg(test)]` を付けて解消 (`be455e281`、Codex 実装、GPT-6.1 Sol / xhigh 独立レビュー ACCEPT)。違反 0、`cargo fmt --all --check` 成功。CI 自体は v5.0.0 以降 push していないので未実行。
- **自動テスト**: 配布ビルド内の全体テスト 19,123 件成功 (slow 10 件、再試行なし)。test-script feature の lib 全件 17,214 件成功。1 回目の配布ビルドは `startup_dialogs_small_viewport` のスナップショット不一致で止まった (v5.1.0 の「重要な変更点」を足したための想定どおりの変化)。PNG 2 枚を目視で確かめて更新 (`abdce7690`) し、配布ビルドをやり直した。
- **ReleaseChecks (ClaudeCode が実行、利用者了承 2026-11-10、`-IncludeFirstAi` 付き)**: run `release-checks-20261110-041427-f8b7e465`。AI / GPU 経路 (3D 写真の深度モデル・§1.726 の描画素材の種類) を変えたため first-ai を含めた。
  - seed 2・idle 5・perf 2 は PASS。idle は CPU 1 コア比 0.003〜0.009、測定中の描画 0 フレーム。perf-cached は drawn 16ms 未満 303/304 (99.67%)・p95 12ms・max 38ms、perf-uncached は 304/305 (99.67%)・p95 12ms・max 28ms。pre_grid raw p95 0.108ms。100ms 超の gap / update 0。
  - **first-ai は FAIL (既知のテスト台本の不具合 §1.483、AI 未計測)**: 10-29 と同じく、台本が全画面を開いた後に AI の action をメイン窓へ送り、main focus guard が全画面を閉じて「actual isolated AI inference did not complete」で 180 秒後に停止。モデルは DirectML で読み込めている。AI アップスケールの推論コードは v5.0.0 から変わっていない (変更は深度モデルの種類の追加と §1.726 の素材の種類だけ)。代わりの根拠: 同じ AI コードを含むビルドで、利用者が 2026-11-10 朝に AI アップスケール + 見開きの実機確認 (§1.750) を行い、問題を報告していない。
- **bench**: 検索の採点・索引のコードと toolchain・tantivy に変更がないため実施していない (§1.741 は検索結果のサムネイルの保存先だけの変更)。
- **依存**: crate の patch 対象 (egui 系・tantivy・mimalloc・unrar)・LibRaw・LibAVIF・ONNX Runtime・VST3 SDK・Rust は最新。PDFium (chromium/8138)・EffeTune 上流 v0.17.0 は新版があるが、公開直前のため上げず次の版以降で検討。FFmpeg は従来どおりの誤検知 (同梱 n7.1.5-16 の方が新しい)。VST3 host と Susie worker のソースは v5.0.0 から変更なし (`-SkipVst3Bridge`)。
- **panic.log**: 54 件 17 種すべて disposition あり (`check-panic-log.ps1` exit 0)。
- **署名・成果物**: `build-dist.ps1 -PreserveRuntime -SkipVst3Bridge` (署名あり) で単体exe / setup.exe / portable zip を生成。3 つの mimageviewer.exe / setup.exe を `signtool verify /pa /v` で確認 (Open Source Developer Taku Sano、Certum Timestamp 2026)。Vector 用 `mImageViewer_installer_v5.1.0.zip` を作成 (setup.exe + readme.txt)。
- **VirusTotal (2026-11-10、送信は利用者の了承のうえ利用者が実行)**:
  - `mimageviewer-vst3-host.exe` (署名済み、1,239,128 bytes) sha256 `99ffe3610db7b96e66a4951c8d650f46f9d6c77e9226a1bdc3c887532ff7fdf3` — 0/71 (利用者の結果ページの写しで確認)。https://www.virustotal.com/gui/file/99ffe3610db7b96e66a4951c8d650f46f9d6c77e9226a1bdc3c887532ff7fdf3
  - `effetune/mIV Sound.vst3/Contents/x86_64-win/mIV Sound.vst3` (DLL、署名済み、5,894,232 bytes) sha256 `30ea45a2c684822014981507f9d56eb3fdd4835ef1514318c9822c026f708a32` — 0/71 (同上)。https://www.virustotal.com/gui/file/30ea45a2c684822014981507f9d56eb3fdd4835ef1514318c9822c026f708a32
  - Google・Microsoft の行: 両ファイルとも Google・Microsoft は Undetected (利用者が結果ページで確認、2026-11-10)。
- **公開後 (2026-11-10 夜)**: GitHub Release v5.1.0 (タグ・main = `fa614117a`)、資産 4 点のサイズ一致・latest・CI 緑。mikage.to 反映 154 ファイル + sitemap.xml (権限の都合で scp 上書き)、verify-site は `.htaccess` の 403 のみ、DL 3 点 200・サイズ一致。§1.737 の旧 URL (版付き sound / effetune) はすべて 1 回の 301 で固定 URL の 200 に着き、canonical は自分自身、公開中の sitemap に版付き URL 0 件。Vector 申請・X 告知は利用者が実施。
- **Store 用インストーラ**: R2 `https://dl.mikage.jp/mimageviewer/v5.1.0/mImageViewer_setup.exe` (269,205,720 bytes、sha256 `ccb25d5adde6189e4c825196421f50b0f4cd8cba56123278e4b219c835294c1f`) に配置し、200・転送なし・配信内容の sha256 一致を `upload-store-installer.ps1` で確認。
- **Store 申請前の Sandbox 起動確認 (サブ PC 依頼 29、vGPU=Disable、`/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP-`、観測者はサブ PC 担当、取得は利用者)**: R2 から取得した setup.exe (sha256 一致・署名 Valid) で install exit 0 (約 26 秒)。初回 180 秒・2 回目 90 秒とも responding=False 0 件、タイトル「Desktop - mimageviewer」、初回設定の窓を表示。描画は Microsoft Basic Render Driver。ERROR / WARN / panic・Application Hang / WER なし。結果は `C:\miv-subpc\results-29\`。vGPU=Enable (§1.736) は今回行っていない。
- **Store 更新申請**: 2026-11-10 に利用者が Partner Center でパッケージ URL を R2 の v5.1.0 へ差し替え、Package validation を開始 (利用者の報告)。検証には毎回数時間かかるため、審査への送信は検証の合格後 (11-11 の見込み)。「プロパティ」の認定の注意事項は前のまま (審査手順に関わる変更なし)。

## v5.0.0 (2026-11-07)

- **対象**: master `d073af54a` (配布ビルドの入力)。v4.11.0 以降の v5 系 (MCP・AI 説明文・mIV Sound・音楽ビデオ) と §1.681〜§1.730 の修正。更新履歴は利用者承認済み (`3bb93924e`)、アプリ内通知用の短縮版 `docs/release-body-v5.0.0.md` (5.2 KB) も承認済み。
- **自動テスト**: 配布ビルド内の全体テスト 18,611 件成功 (vendor crate 分も全件成功)。test-script feature の lib 全件 16,715 件成功。初回は 1 件が失敗したが、原因はテストの fixture がホストの TEMP の深さに依存していたことで、`d073af54a` で fixture を直した (製品コードは不変。Codex 実装、xhigh 独立レビュー ACCEPT)。CI と同じ `cargo fmt --check`・viewer context 監査は手元で成功 (master は公開前に未 push のため GitHub CI の記録なし)。
- **ReleaseChecks (ClaudeCode が実行、利用者了承 2026-11-07)**: run `release-checks-20261107-121602-52b1e351`、9 件すべて PASS、警告なし。AI アップスケール経路の変更がないため `-IncludeFirstAi` なし。perf-cached / perf-uncached とも drawn 16ms 未満 99.7% (n=301/302、p95 11ms、max 50/53ms)、pre_grid p95 0.09ms。idle 5 件とも測定中の描画 0 フレーム、CPU 1 コア比 1% 未満。
- **bench**: `bench_search --docs 50000` で回帰なし。`rare_jp_and` +42% / +0.07ms は NOISE 判定、baseline は更新していない。
- **依存**: crate の patch 対象 (egui 系・tantivy・mimalloc・unrar)・LibRaw・ONNX Runtime・VST3 SDK・Rust は最新。PDFium (chromium/8138)・FFmpeg・EffeTune 上流 v0.17.0 は新版があるが、公開直前のため上げず v5.0.x 以降で検討。
- **panic.log**: 17 種すべて disposition あり。新しい 1 種 (accesskit_windows subclass.rs:109、2026-11-06、OS が ERROR_NOT_ENOUGH_MEMORY を返したのを依存側が unwrap) は external として記録 (`80ae99ea7`)。
- **署名・成果物**: `build-dist.ps1` (署名あり) で単体exe / setup.exe / portable zip を生成。単体exe / setup.exe / portable の mimageviewer.exe を `signtool verify /pa /v` で確認 (Open Source Developer Taku Sano、Certum Timestamp 2026、エラー 0)。Vector 用 `mImageViewer_installer_v5.0.0.zip` を作成。
- **VirusTotal (2026-11-07、送信は利用者の了承のうえ利用者が実行、判定は ClaudeCode が結果ページで確認)**:
  - `mimageviewer-vst3-host.exe` (署名済み、1,239,128 bytes) sha256 `5a49e23068609082085452f46f8497cc61d826749dfa216e61b76975c69007bf` — 0/65、Google・Microsoft とも Undetected。https://www.virustotal.com/gui/file/5a49e23068609082085452f46f8497cc61d826749dfa216e61b76975c69007bf
  - `effetune/mIV Sound.vst3/Contents/x86_64-win/mIV Sound.vst3` (DLL、署名済み、5,894,232 bytes) sha256 `25c94c8274e75c26f2c878ca4dd2a26171c1036d2e4ac07069954bc7349bfc4f` — 初回 0/62 で Google が Timeout、Reanalyze 後 0/71、Google・Microsoft とも Undetected。https://www.virustotal.com/gui/file/25c94c8274e75c26f2c878ca4dd2a26171c1036d2e4ac07069954bc7349bfc4f
- **公開後 (2026-11-07 夜)**: GitHub Release v5.0.0 (タグ・main = `446c59562`)、資産 4 点のサイズ一致・latest・CI 緑。mikage.to 反映 183 ファイル + sitemap.xml (権限の都合で scp 上書き)、verify-site 404/405 (.htaccess の 403 のみ)、DL 3 点 200・サイズ一致。ポータブル zip の Chrome ダウンロードでブロックなし (利用者が確認)。Vector 申請・X 告知は利用者が実施。Store 用 setup.exe を R2 `https://dl.mikage.jp/mimageviewer/v5.0.0/mImageViewer_setup.exe` に配置 (配信 sha256 一致)。Store の認定の注意事項・掲載文・Vector の説明文を v5 向けに更新。
- **Store 申請前の Sandbox 起動確認 (サブ PC、観測者はサブ PC 担当、`/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP-`)**:
  - 依頼 19 (vGPU=Enable、`C:\miv-sandbox\results\v5.0.0-20261107-233449`): install exit 0、起動から約 8 秒で Sandbox のゲスト Windows が bugcheck 0x3B (SYSTEM_SERVICE_EXCEPTION、0xC0000005) で停止。mIV の窓の有無は記録できず。10-25 の v4.8.1 は同じ wsb で完走していた。原因は未特定 (§1.736)。
  - 依頼 19b (vGPU=Disable、`C:\miv-sandbox\results\v5.0.0-20261107-235218`): install exit 0、初回 183 秒・2 回目 91 秒とも responding=True、タイトル「Desktop - mimageviewer」、初回設定の窓を表示。描画は Microsoft Basic Render Driver (Dx12)。ERROR / WARN / panic なし。

## v4.11.0 (2026-11-02)

- **対象**: master `2322f5a2c` (リリース用ブランチ `release-4.11.0` を、利用者の更新履歴承認後に merge)。v4.10.2 以降の §1.482・§1.663・§1.668・§1.669・§1.670・§1.671・§1.672・§1.673・§1.674・§1.677・§1.679・§1.680 と、バケツの「範囲の基準」ボタンの統一。各項目とも独立レビュー ACCEPT。
- **自動テスト**: 版上げ前の master `06f94d2a4` で lib 全件 15,474 件成功、ui_snapshot 218 件成功。配布ビルド (`build-dist.ps1 -SkipVst3Bridge`、VST3 host は v4.10.2 から変更なし) の全体テストで workspace 16,879 件成功 (77 skip、slow 9 件) と vendor・doc が成功。再試行なし。
- **ReleaseChecks (ClaudeCode が実行、利用者了承 2026-11-02)**: run `release-checks-20261102-002328-d3975711`、PASS_WITH_WARNINGS。AI 経路の変更がないため `-IncludeFirstAi` なし。idle 5 ケース PASS (CPU 1 コア比 0.003〜0.009、測定区間の frame 0)。perf cached / uncached とも 256 folder load・Ctrl+Down 5・検索完了、描画 frame の 16ms 未満 99.67% / 98.68%、p95 13 / 14ms、pre_grid raw p95 0.088 / 0.094ms。100ms 超の間隔は各 1 件で、どちらも測定操作前の起動直後 frame 1→2 (107 / 113ms、既知形・上限 500ms、2026-10-11 利用者了承) で警告として残る。unexplained 0 件。
- **実アプリ確認 (メイン PC、ClaudeCode が隔離データ `data-qa` で dev-runtime build を操作)**: §1.677 種類アイコン、§1.680 素早いダブルクリック (全画面から戻った直後を含む)、§1.679 バケツの素早いクリックと Ctrl+Z、バケツのボタン統一、§1.668 コレクションの参照 (読み取りだけで約 0.07ms、Auto 方針で DB を作らない) が期待どおり。図形の Ctrl+Z が効かなかった件は、パネルのボタンに入力先があると keymap が Ctrl+Z を抑止する以前からの制限で、§1.681 に起票。
- **実アプリ確認 (サブ PC、サブ PC 担当が操作)**: 依頼 1 (§1.669〜§1.674) は全項目期待どおり。配布物 (署名済みポータブル版) での依頼 2 は、種類アイコン・ファイル名の表示幅・コレクションのサムネイル保存・補正の素早いクリックと図形・バケツのボタン・強制終了のあとの報告・配布物の基本 (署名・版・各形式の表示と再生) が期待どおり。期待と違ったのは「開いた直後、同じ位置のダブルクリックが無視される」1 件で、依頼 3 で v4.10.2 と比べたところ v4.10.2 でも起き (回数は v4.10.2 のほうが多い)、退行ではないと判断して §1.685 に起票した。同時に気づいた点 (バージョン情報のライセンス欄の「?」、コレクションの ZIP / PDF のサムネイルを開くたびに作り直して保存し直すログ、強制終了の報告の最終記録時刻が起動直後のまま、選択中の情報吹き出しが下の段の種類アイコンに重なる) は公開を止める内容ではないとした。メイン PC での版比較は、computer-use が mIV ポータブル版の窓を前面と認識せず (前面を Explorer と判定、画面写真が暗いまま) 中止した。
- **依存**: FFmpeg は手元が新しい (候補は旧版)、crate の小更新は見送り、AVIF・PDFium は最新、VST3 host は v4.10.2 から変更なし。EffeTune 上流 v0.16.0 は v5 側で扱う。
- **panic.log**: 16 種すべて disposition あり。
- **署名・成果物**: 単体exe / setup.exe / portable の mimageviewer.exe を `signtool verify /pa` で確認 (Open Source Developer Taku Sano、Certum Timestamp 2026、exit 0)。全 PE / VC runtime gate 通過 (portable 22 PE、installer)。setup.exe 256,395,552 bytes、SHA-256 `C038B7674C0586C9D2D25A9B08B6924032CE2BC5695D5046D3A2AD2BAA0CF15A`。portable zip 265.5 MB、Vector zip 作成済み。CHANGELOG の節は 3,603 bytes で短縮版不要。

---

## v4.10.2 (2026-10-31)

- **対象**: ブランチ `release-4.10.2` の `68226ebc7` (配布ビルド)。v4.10.1 (`57e572874`) を基点に、修正 2 件だけを載せた修正版。master には v4.11.0 向けの未出荷の変更があるため、master からは出さなかった。修正は mimalloc を 3.3.2 から 3.5.3 へ更新 (§1.666、5ch >>655・657・672 の突然終了の対策。`libmimalloc-sys` 0.1.49 を vendor し、同梱の v3 を上流無改変の 3.5.3 に差し替え、`[patch.crates-io]` で選ぶ) と、Everything 検索結果から直接ページ表示した本の閉じる帰路 (§1.664、5ch >>671)。どちらも独立レビュー ACCEPT。ビルドは G: の worktree `G:\home\mimageviewer-everything-1664` で行った (本体の作業ツリーは別セッションが master へコミット中だったため)。
- **mimalloc の確認**: 配布物の core (単体exe・portable) に、3.5.3 で増えた option 名 `collect_merges_stats` の文字列があり、v4.10.0 の配布物には無いことを確認。lib テスト `allocator_tests::linked_mimalloc_is_v3_5_3` がリンクされた `mi_version()` = 30503 を検査。落ちる箇所そのもの (スレッド終了後の再入) の再現試験は無く、利用者環境で終了が止まるかは未確認。
- **自動テスト**: 配布ビルドの全体テストで workspace 16,481 件成功 (70 skip) と vendor・doc が成功。1 回目は `smart_folder_transition_tests::smart_zip_adoption_retires_*` の 2 件が補助関数の 10 秒期限 (`listing identity preparation did not settle`) で失敗した。同じ時間帯に別セッション (MCP 試験実装) のビルドが重なり、テスト自体が 23 秒かかっていた。単独では 3 回とも 1 秒未満で成功し、2 回目の配布ビルドでは全件成功。`test-script` feature の lib テストは 15,238 件成功 (66 skip)。既定 feature の lib 全件では、ページめくりのテスト 4 件が並列負荷で失敗 (単独・モジュール単位では成功、§1.447 に比較を記録: v4.10.1 でも 5 回中 2 回失敗する既知の不安定)。`cargo fmt --all --check` と `viewer_context_audit` は手元で成功 (リリースブランチは CI 対象外)。
- **ReleaseChecks (ClaudeCode が実行、利用者了承)**: run `release-checks-20261031-100434-4e7887d3`、全項目 PASS。AI 経路の変更がないため `-IncludeFirstAi` なし。idle 5 ケース PASS (CPU 1 コア比 0.005〜0.009、測定区間の frame 0)。perf cached / uncached とも 256 folder load・Ctrl+Down 5・検索完了、描画 frame の 16ms 未満 99.67% / 99.67%、p95 11 / 12ms、pre_grid raw p95 0.092 / 0.090ms、100ms 超の間隔 0 件 (起動直後の frame 1→2 も 100ms 未満で、§1.667 の判定ずれは起きなかった)。アロケータ変更後も v4.10.1 と同じ水準。メモリ使用量の比較 (3.5.3 で purge の既定待ちが 1 秒→4 秒) は ReleaseChecks の対象外で未測定。
- **依存**: mimalloc 以外は v4.10.1 と同じ (同日の v4.10.1 で `check-dependency-updates.ps1` 実施済み、再実行なし)。
- **panic.log**: 53 件 16 種すべて disposition あり (`check-panic-log.ps1` exit 0)。製品ページのカード 49 件は上限内。更新履歴ページは生成スクリプトの出力と一致。既知の問題ページは変更なし。
- **署名**: 単体exe / setup.exe / portable の mimageviewer.exe を `signtool verify /pa /v` で確認 (Open Source Developer Taku Sano、Certum の RFC3161 タイムスタンプ、exit 0)。全 PE / VC runtime gate 通過。
- **portable smoke (ClaudeCode が実施)**: `D:\miv-portable-smoke-v4102` に展開して起動。exe の隣に `data\` を作成、`%APPDATA%\mimageviewer\settings.db` は変わらず。1 回目は初回設定のダイアログ (`first_setup`) が閉じる要求を保持して終了せず (v4.10.1 と同じ形)、強制終了した。2 回目は WM_CLOSE で終了コード 0。`native-exception.log` は空。
- **実機確認**: §1.664・§1.666 とも自動テストとコード確認だけで、実アプリでは未確認。

---

## v4.10.1 (2026-10-31)

- **対象**: master `ae64ebc79` (配布ビルド)。修正は 5ch >>661 の一覧位置 (§1.488)、閲覧履歴の「親へ」(§1.473)、フォルダツリー幅 (§1.472)、ページ一覧の操作名 (§1.662)。依存物・検索・VST3・Susie の変更なし。
- **自動テスト**: 配布ビルドの全体テストで workspace 16,467 件成功 (70 skip) と vendor egui 系・doc が成功。`test-script` feature の lib テストは 15,224 件成功 (66 skip。実行中に別セッションが文書をコミットしたため成功記録の再利用登録はなし)。
- **ReleaseChecks (ClaudeCode が実行、利用者了承)**: 1 回目 `release-checks-20261031-013001-1965e4d8` は seed の起動で mIV の窓を前面にできず停止 (環境不成立、各ケース未実行)。利用者の再了承で 2 回目 `release-checks-20261031-014232-5895a34d` を実行。AI 経路の変更がないため `-IncludeFirstAi` なし。
  idle 5 ケース PASS (CPU 1 コア比 0.006〜0.009、測定区間の frame 0)。perf uncached は PASS_WITH_WARNINGS: 256 folder load・Ctrl+Down 5・検索完了、描画 frame の 16ms 未満 99.67%、pre_grid raw p95 0.087ms、100ms 超は既知の起動直後 frame 1→2 (120ms、上限 500ms、2026-10-11 利用者了承済みの警告) だけ。
  **perf cached は FAIL (判定スクリプトの不具合、利用者判断で理由つき FAIL として記録し配布へ進めた)**: 数値は描画 frame の 16ms 未満 99.67%、pre_grid raw p95 0.089ms、100ms 超は起動直後の frame 1→2 (112ms) の 1 件だけ。これが既知の形と判定されなかったのは、初期化完了 (`indexer_manager_new`、`t`=0.824) が frame 1 の update 終了 (0.8235728) の 1ms 以内で、1ms 丸めの perf 時刻では順序を示せなかったため。最初の測定操作より前で、今回の修正経路とは関係しない。判定の修正は §1.667。
- **依存**: `check-dependency-updates.ps1` は FFmpeg の従来どおりの誤検知 (同梱 n7.1.5-16 の方が新しい)、EffeTune Mixwright v0.16.0 の公開、一般クレート 12 件の小更新。修正版のため上げずに出荷。PDFium 8125・ONNX Runtime 1.24.4・LibRaw 0.22.3・VST3 SDK・Rust 1.99.1 は最新。
- **panic.log**: 53 件 16 種すべて disposition あり (`check-panic-log.ps1` exit 0)。CI は直近 push 分まで緑。
- **署名**: 単体exe / setup.exe / portable の mimageviewer.exe を `signtool verify /pa` で確認 (Open Source Developer Taku Sano、Certum の RFC3161 タイムスタンプ、exit 0)。全 PE / VC runtime gate 通過。
- **portable smoke (ClaudeCode が実施)**: `D:\miv-portable-smoke-v4101` に展開して起動。exe の隣に `data\` を作成、`%APPDATA%\mimageviewer\settings.db` は変わらず。展開直後の 1 回目は画面の準備に約 12 秒 (ログの 2.99s→12.14s が無音、原因未確認) かかり、最初の WM_CLOSE では終了せず 2 回目で終了。2 回目の起動は約 1 秒で応答し、WM_CLOSE で終了コード 0。
- **実機確認**: §1.488 (一覧位置) は master 取り込み後に ClaudeCode が隔離データの dev-runtime を操作して確認 (マウス・キー・合成タッチ。記録はバックログ §1.488)。§1.473・§1.472・§1.662 は自動テストとコード確認だけで、実アプリでは未確認。

---

## v4.10.0 (2026-10-30)

- **対象**: master `e127d9a23` (配布ビルド)。ReleaseChecks は `c95205fce` (その後の差分は起動時の「重要な変更点」の snapshot 更新だけ)。
- **自動テスト**: 配布ビルドの全体テストで workspace 16,301 件成功 (69 skip) と vendor egui 系・doc が成功。1 回目は起動時の「重要な変更点」の snapshot 更新漏れ 1 件で停止 (`e127d9a23` で更新)。`test-script` feature の lib テストは 15,047 件成功 (1 回目は §1.652 の test-only キー Tab / Space の match 漏れでコンパイル失敗、`45366aff5` で修正)。
  事前の test-full では AI 結合テスト 5 件が `onnxruntime.dll extract: アクセスが拒否されました` で失敗した。原因は起動中のインストール版 v4.9.0 が `%APPDATA%\mimageviewer\onnxruntime.dll` (1.24.2) を使用中で、テストが 1.24.4 で上書きできなかったこと (製品の不具合ではない)。インストール版を終了した配布ビルドでは成功。
- **ReleaseChecks (ClaudeCode が実行、利用者了承)**: run `release-checks-20261029-161208-c3ed5627`、`-IncludeFirstAi` 付き。1 回目は利用者の操作で前面が外れ SKIPPED (環境不成立) のため `-SkipBuild` でやり直した。
  idle 5 ケース PASS (CPU 1 コア比 0.005〜0.016、測定区間の frame 0)。perf cached / uncached とも 256 folder load・Ctrl+Down 5・検索完了で PASS_WITH_WARNINGS: 描画 frame の 16ms 未満 99.67% / 99.33%、pre_grid raw p95 0.10 / 0.10ms、100ms 超は既知の起動直後の frame 1→2 だけ (124 / 116ms、上限 500ms、2026-10-11 利用者了承済みの警告)。
  **first-ai は FAIL (テスト台本の不具合、AI 未計測)**: 台本が全画面を開いた後に AI モデル切替の action を root (メイン窓) へ focus して送るため、既存の main focus guard (2026-07 から) が全画面を閉じ、AI ジョブが取り消されて「推論が完了しない」になった。ポータブル版は ORT 1.24.4 の DirectML でモデルを読み込めている。初回 AI 中のフレームの滑らかさは未計測。代わりの根拠: 5ch >>655 の調査で ORT 1.24.4 の実 GPU 推論 10 回が正常終了、依存物更新時と今回の配布ビルドの AI 結合テストが成功。台本の修正は §1.483。
- **依存**: ONNX Runtime 1.24.4 (ort rc.15)、PDFium 8125、LibRaw 0.22.3、tantivy 0.27.0 (score 収集を 0.26 の buffer 方式へ戻す MIV 改変)、EffeTune Mixwright v0.15.0、VST3 SDK 3.8.1、Rust 1.99.1 (§1.460、記録は [依存物の更新 2026-10-28](dependency-update-20261028.md))。検索 bench は依存物更新時に profile をそろえて測定済み (0.26 比 +5%、baseline 比較成功)、その後に検索コードの変更なし。`check-dependency-updates.ps1` は FFmpeg の従来どおりの誤検知 (同梱 n7.1.5-16 の方が新しい) と一般クレート 1 件だけ。
- **panic.log**: 53 件 16 種すべて disposition あり (`check-panic-log.ps1` exit 0)。
- **CI 相当**: `viewer_context_audit` を手元で実行し、§1.216 の public fn の登録漏れ 1 件を修正 (`e7f17e16c`)、違反 0。
- **署名**: 単体exe / setup.exe / portable の mimageviewer.exe を `signtool verify /pa /v` で確認 (Open Source Developer Taku Sano、RFC3161)。全 PE / VC runtime gate 通過。
- **portable smoke (ClaudeCode が実施)**: `D:\miv-portable-smoke-v4100` に展開して起動。応答あり、exe の隣に `data\` を作成、`%APPDATA%\mimageviewer\settings.db` は変わらず、WM_CLOSE で正常終了。
- **当日の実機確認 (利用者)**: ワイプ比較、問題の動画でのデインターレース、Ctrl+Space ズームの感度、消しゴムの Tab プレビュー、キーズーム (テンキーは利用者の割り当てが優先)、ページめくり中の編集反映 (素早い連打では着地後に反映、仕様)。

---

## v4.7.0 (2026-10-15)

- **対象**: 最終の配布ビルドは master `bf6b36993` (2026-10-15 23:55)。ReleaseChecks は `ad36b5606` で実施。その後に入った製品コードは、公開前に利用者実機で見つかったクラッシュの修正 C1 (`6c6c27fc8`、検索結果から別窓再生中に検索を閉じると plan_promote の assert で終了。§1.375 由来の v4.7.0 退行)、HUD 前面化の自己循環を止める修正 (`812ae722d`)、裏で準備中のページの AI 補完通知を出さない修正 (`b726eba70`)、空いた側を黒い紙でめくるページめくり (`ad36b5606` 以前)。ReleaseChecks は C1・HUD の後に `a00f863cf` で再実施 (run `release-checks-20261015-150147-c2c64337`、**PASS_WITH_WARNINGS**): idle 5 ケース PASS (CPU 1 コア比 0.003〜0.006)、perf cached / uncached とも 16ms 未満 99.67%、pre_grid raw p95 0.077ms、100ms 超は既知の起動直後の frame 1→2 だけ (222 / 225ms、上限 500ms、測定操作前、2026-10-11 利用者了承済みの警告)。
- **公開前の追加確認 (ClaudeCode が実施)**: 配布物のポータブル版を `D:\miv-portable-smoke-v470b` に展開し、「動画を別ウィンドウで開く」設定で Ctrl+R (Everything) の `pikasonic` の結果から動画を別窓再生 → 検索を × で閉じる。promote 1 回、panic 0、再生継続、応答あり。修正版の dev build でも、別窓再生中のメイン移動 → 元フォルダへの外部追加で落ちず・読み直しなし、メイン側の追加は自動反映を確認 (隔離データ)。
- **配布ビルドの全体テスト**: 最終回は 72 本 0 失敗 (lib 13,219 passed)。それまでの回で、負荷時だけ落ちるテストを 3 件直した (`3bedcd0a5` リモート AI ジョブの待ち 1 秒→10 秒、`bf6b36993` 類似検索の通知の取り違え、`fdffa62a7` Remote 見開き受付の data-dir 隔離)。いずれも製品コードの変更なし。
- **依存**: PDFium を `chromium/8086` から **`chromium/8100` へ更新**。tantivy を 0.26.1 から **0.26.2 へ更新** (vendor 上に upstream 差分を適用、ローカル patch のファイルは無変更)。
  LibRaw 0.22.2・EffeTune v0.13.0 は最新。FFmpeg は従来と同じ誤検知 (`n7.1.5-12` を「新版」と表示、同梱 `n7.1.5-16` の方が新しい)。
  見送り (egui 0.36 と一緒に次の次の版で): ONNX Runtime 1.24.4 (TensorRT パックの版固定・VC runtime gate と連動)、ort rc.14、VST3 SDK 3.8.1、Rust 1.99、一般クレート 155 件。
- **検索 bench**: tantivy 更新のため実施。初回は他の作業ツリーのビルドと重なり 5 クエリが閾値超え。同じ負荷条件で 0.26.1 / 0.26.2 を交互に測り直すと、0.26.2 は回帰なし (大半のクエリで速い)。負荷時の値で baseline は更新していない。
- **自動テスト**: 配布ビルドの全体テストで 72 本 0 失敗 (lib 13,201 passed)。1 回目は 2 件で停止: 「重要な変更点」への v4.7.0 追加による起動画面 snapshot の更新漏れ (`044fbab7d`) と、Remote の見開き受付テストの data-dir 隔離漏れ (`fdffa62a7`、製品影響なし)。
- **ReleaseChecks (ClaudeCode が実行、利用者了承)**: run `release-checks-20261015-041146-6821b7a2` で **PASS / 警告なし**。1 回目は利用者が PC 操作中で前面化できず SKIPPED (環境不成立)。
  idle 5 ケースとも CPU 1 コア比 0.003〜0.005、測定区間の frame 0。perf cached / uncached とも 256 folder load・Ctrl+Down 5・検索完了、描画 frame の 16ms 未満 99.67%、pre_grid raw p95 0.07ms、100ms 超 0 件。AI は未実施 (AI 経路の変更なし)。
- **panic.log**: 52 件 15 種すべて disposition あり (`check-panic-log.ps1` exit 0)。
- **署名**: 単体exe / setup.exe / portable の mimageviewer.exe を `signtool verify /pa /v` で確認 (Open Source Developer Taku Sano、Certum チェーン、RFC3161)。全 PE / VC runtime gate 通過。
- **portable smoke (ClaudeCode が実施)**: `D:\miv-portable-smoke-v470` に展開して起動。応答・`data\` 生成・APPDATA の設定が変わらないこと・終了を確認。初回は利用者が別調査で起動していた別の portable に二重起動の転送をして終了 (`second-instance-activation`、想定どおり)。
- **当日の実機確認 (利用者)**: 本の構成の見開きキー、ページめくり (空いた側を黒い紙でめくる)。余り単ページの位置と解除確認ダイアログは ClaudeCode が隔離データで確認。

## §1.361 Phase 4 初回隔離 run（2026-10-11 JST、同日調査）

- **対象・出所**: 利用者が報告した了承済みの初回 run
  `C:\home\mimageviewer\target\ui-smoke\runs\release-checks-20261010-151540-f99fc454`。
  run-id の日付・時刻は UTC（2026-10-10 15:15:40）、日本時間では2026-10-11 00:15:40。
  本調査では既存の `seed-profile/mimageviewer.log` と `release-record.md` を読み取り、アプリを再実行していない。
- **未完了**: seed のログは `runner start failed: screenshot directory must be one run below ...ui-smoke-runs`
  による EnvironmentFailure / 2 を記録。元の release-record は seed FAIL / application exit code 1 と記録しており、
  process ExitCode 取得の修正前の結果なので一致しない。元証跡を変更せず、suite PASS／採用証拠として使わない。
- **環境注記（Remote IPC）**: 同じログの起動時 t=0.052s に、共有
  `\\.\pipe\mimageviewer-remote-thumbnail` の作成拒否（access denied / OS error 5）がある。
  常駐インストール版が存在する条件と `FILE_FLAG_FIRST_PIPE_INSTANCE` の同名二重起動拒否に一致する。
  source inspection では pipe 作成は Remote worker 起動より前で、失敗時は listener／service を作らず、
  ローカル操作 phase を維持する（`src/remote_ipc/pipe.rs`、`src/lib.rs`、`src/remote_ipc/ui.rs`）。
  seed／idle 5ケース／perf 2ケース／任意の first-AI はアプリ内 test-script queue と exact PID／HWND の
  観測を使い、Remote IPC・Remote service・既存インスタンスへの open 転送を使わない。
  このエラー自体は対象ケースの操作や必須証拠を妨げない。起動時の一回の診断で、idle の log 増加測定前に出る。
  Remote worker 不在と常駐版の同時稼働は環境条件として残し、配布版の厳密性能／Remote 動作の証明には使わない。
  診断の除外、pipe 分離、retry、既存インスタンス停止は追加していない。
- **修正後**: 非対話チェックの結果は `target/F-phase4-fix-msg.txt` に引き継ぐ。
  修正後の実アプリ run、各3回の成立率／閾値、tray 旧版FAIL／修正版PASS の採用証拠は未取得。

## v4.5.0 (2026-10-09)

- **対象**: 配布ビルドは master `16524e981`。その後のコミットはバックログ (§1.360) とこの記録だけで、コードは配布ビルドと同一。
- **依存**: PDFium `chromium/8086`・LibRaw 0.22.2 とも最新。FFmpeg は `setup-ffmpeg.sh check` が `n7.1.5-12` を「新版」と出すが、同梱の `n7.1.5-16` の方が新しく更新なし (従来と同じ誤検知)。
- **自動テスト**: `test-full.ps1 -SuppressCrashDialogs` で **12,636 passed / 0 failed** (64 suites)。配布ビルドは同一ソースのため `build-dist.ps1 -SkipRustTests`。
  VST3 host はソース変更があったため再ビルドし、identity `a5bd01e9…` を確認。ツリー外バックアップも差し替え (旧は `.before-v450.exe`)。全 PE / VC runtime gate 通過。
  開発中の lib 全体実行で、負荷時だけ落ちて単独再実行で通る動画 EOF ループ試験を観測。全体ゲートでは発生せず。
- **署名**: 単体exe / setup.exe / portable の mimageviewer.exe を `signtool verify /pa` で確認 (Taku Sano 名義、RFC3161)。
- **portable smoke**: `D:\miv-portable-smoke-v450` に展開して起動。応答・`data\` 生成・APPDATA 非接触・終了を確認 (ClaudeCode が実施)。
- **panic.log**: 52 件 15 種すべて disposition あり (`check-panic-log.ps1` exit 0)。CI は 10/07 から viewer context 監査で赤、修正 `a03777b0f` は公開時の push で反映。
- **idle health (配布ビルドの core、利用者が実施)**: `static-foreground` / `static-background` / `video-pin-background` (`<動画フォルダの親>`) とも **PASS**。
  測定区間の perf event 0 件 (完全 sleep)、CPU 1 コア比 0.0062 / 0.0104 / 0.0094。video-pin は準備中に `idle_upgrade_ineligible` 2 件で条件成立。
  `tray-residency` は **FAIL** (`<生成画像のフォルダ>`、CPU 0.44、フォルダのタイルを再投入し続ける)。v4.4.0 から入った退行ではなく既存の欠陥 (Codex 調査) で、
  v4.4.0 は別フォルダ (キャッシュ済み) で測っていたため出なかったと見ている。利用者判断で出荷し、次の版で優先して直す (backlog §1.360)。
- **perf smoke (利用者が操作)**: 2,642 フレーム。直前が `request_repaint` の描画フレーム 1,271 件中 **98.0% が 16ms 未満** (v4.4.0 は 98.4%)。
  `ui.pre_grid_breakdown` total p50 0.04ms / p95 0.12ms / max 7.4ms。100ms 超の間隔 21 件のうち 19 件は `none` / `request_repaint_after_idle_upgrade` (正常)。
  残る 2 件: (1) 起動直後 t=2.3s の 591ms は初期フォルダの同期読み込み (`lf_scan` 572ms、522 フォルダ、`pre_scanned=false`)。tail は `none` だが update 自体が 578ms。
  起動時の初期フォルダ読み込みは従来から UI スレッドで行っている (v4.4.0 の「起動直後 1 件」と同じ種類)。(2) t=10.4s の 518ms は `request_repaint_after_ai_upscale` で
  `fullscreen_viewport` 500ms。v4.4.0 の初回 AI アップスケール開始時の 529ms と同じ形 (GPU 競合と推定、未確認)。
- **検索 bench**: 全文索引に触れていないため未実施。

## v4.4.0 (2026-10-07)

- **対象**: master `7f922b612` (配布ビルド後の追加コミットは docs / htdocs のみ。コードは配布ビルドと同一)。
- **依存**: PDFium を `chromium/8076` から **`chromium/8086` へ更新** (利用者が更新後の確認ビルドで PDF 表示を確認)。
  FFmpeg は `setup-ffmpeg.sh check` が `n7.1.5-12` を「新版」と出すが、同梱の `n7.1.5-16` の方が新しく更新なし (従来と同じ誤検知)。
  LibRaw 0.22.2 は最新。対応ソース tarball は SHA-256 照合済みで htdocs に配置 (mikage.to への公開は利用者)。
- **自動テスト**: `build-dist.ps1 -SkipVst3Bridge` の全体テストで **12,116 passed / 0 failed / 58 ignored** (63 suites)。
  VST3 host は現ソースの identity (`b981fb61…`) と一致を確認して再利用。全 PE / VC runtime gate 通過。
  開発中の lib 全体実行で、負荷時だけ落ちて単独再実行で通る 2 件を観測 (`indexer_manager::…supervisor_watcher…`、
  `similar_index::…cannot_reuse_old_marker`)。配布ビルドの全体テストでは発生せず。
- **署名**: 単体exe / setup.exe / portable の mimageviewer.exe を `signtool verify /pa` で確認 (Taku Sano 名義、RFC3161)。
- **portable smoke**: `D:\` に展開して起動。応答・`data\` 生成・APPDATA 非接触・終了を確認 (ClaudeCode が実施、
  利用者の実アプリ試験許可の範囲)。EffeTune は portable 非同梱のため BundleMissing (仕様)。
- **実機 (利用者)**: §1.335、§1.328 (ZIP と ★3 一覧 → フォルダの ← 復帰)、最終確認ビルドで PDF と通常操作。
  初回設定の小画面: サブ PC の Windows Sandbox 1093×614 で、修正版は見出しと「開始」が表示、v4.3.0 は表示されない。
- **ui-smoke**: RatingFolderBack (600 行・10 列) のツールバー 6 ケース PASS。キー系は前面を取れず SKIPPED。
- **panic.log**: 52 件 15 種すべて disposition あり (`check-panic-log.ps1` exit 0)。CI は最終 push 時に確認する。
- **idle health (配布ビルドの core、利用者が実施)**: `static-foreground` / `static-background` / `tray-residency` とも **PASS**。
  測定区間の perf event 0 件 (完全 sleep)、CPU 1 コア比 0.0125 / 0.0083 / 0.0042、`tray-residency` は `8/0 visible`。
  `video-pin-background` は未実施 (waiver): v4.3.0 からアイドル高画質化 (`idle_upgrade`) のコードに差分なし。
- **perf smoke (利用者が操作)**: 5,392 フレーム。直前が `request_repaint` の描画フレーム 2,417 件中 **98.4% が 16ms 未満**。
  `ui.pre_grid_breakdown` total p50 0.04ms / p95 0.09ms / max 1.66ms。100ms 超の間隔 32 件のうち 30 件は `none` /
  `request_repaint_after_idle_upgrade` (正常)、1 件は起動直後。残る 1 件は 7.5s の 529ms で直前が
  `request_repaint_after_ai_upscale`、内訳は `fs_render_breakdown.viewport_render_ms` 508ms (同期 I/O の段ではない)。
  直後に AI のタイル推論が始まっており、初回 AI アップスケール開始時の GPU 競合と推定 (未確認)。AI のコードは v4.3.0 から変更なし。
  v4.3.0 でも同じかは比較していない。
- **見送り**: 案A 段2 (初期フォルダの UI スレッド外化) はリリース後。§1.339 (★一覧の絞り込みが → で ZIP に残る) は次版。

## v4.2.0 (2026-09-29)

- **依存**: PDFium `chromium/8066` (最新)。FFmpeg は `setup-ffmpeg.sh check` が `n7.1.5-12` を「新版」と出すが、
  現行 `n7.1.5-16` より古い (v3.4.0 と同じ誤検知)。DLL は v4.1.0 と同一で更新なし。ONNX Runtime / Susie / VST3 bridge は
  v4.1.0 から変更なし (`-SkipVst3Bridge`)。`check-panic-log.ps1`: 52 件 15 種すべて disposition あり。
- **CI**: この版の公開準備中に ubuntu の非 Windows cfg job を**廃止** (利用者判断、backlog §1.302)。残る fmt / viewer context audit は
  master / main とも success。audit は EPUB / フォルダ履歴で増えた registry API の A4 allowlist 登録漏れで一度赤 (`aaa92558f` で登録)。
- **Rust テスト**: 配布ビルド内の全体テストで **10,688 件通過 / 失敗 0** (`be04889d4`)。
- **ui-smoke (使い捨て portable)**: 7 本すべて PASS。AlwaysOnTop は 2 つの理由で落ちた:
  (1) 別ウィンドウは読み込み中の枠とページ表示で 2 回フォーカスを取り、smoke が 1 回目の後に root へ戻って OS の Right キーを
  送っていた → 待ち合わせを「ページ描画済みかつ前面」まで延ばして 4 回連続 PASS (backlog §1.303)。
  (2) Claude デスクトップのウィンドウが同じモニターで smoke の座標に重なり、実ポインタ / キーが届かなかった → 別モニターへ移して解消。
  **smoke 中は Claude のウィンドウを別モニターに置く。**
- **idle health (配布ビルドの core)**: `static-foreground` / `static-background` / `tray-residency` の 3 シナリオとも **PASS**。
  全区間で perf event 0 件 (完全 sleep)、CPU 1 コア比 0.0062 / 0.0062 / 0.0187、`tray-residency` は `8/0 visible`。
  `video-pin-background` は未実施 (waiver): v4.1.0 からアイドル高画質化 (`idle_upgrade`) のコードに差分なし。
- **perf smoke**: 3,563 フレーム、16ms 以上 189 件、ログは `target/release-verification/v4.2.0-perf_smoke-perf_events.jsonl`。
  直前が `request_repaint` の描画中フレームは n=1,696 で **16ms 未満 96.6%、p95 12ms、max 133ms**。
  `pre_grid_breakdown.total_ms` は **p50 0.062 / p95 0.131 / max 2.81ms**。100ms 超 36 件の内訳は `none` 15、
  `request_repaint_after_idle_upgrade` 14、`request_repaint_after_ai_upscale` 1、起動直後 1、`request_repaint` 5。
  その 5 件はフルスクリーン viewport の `setup_ms` 96〜120ms (2 件)、初回フォルダの `thumbnail_polls_ms` 94ms (1 件)、
  コレクションを開いたフレーム (read_lease の `active_ms` 92ms は lease の存続期間で UI 停止時間ではない、1 件) など。
  **説明のつかない 100ms 超は 0 件。**
- **配布物の確認で見つかったリリース阻害 (修正済み)**: 利用者がポータブル版 (空の data) で、一覧で PDF のサムネイルを作ってから
  その PDF を開くと、ページのサムネイルが永久に「読込中」。キャッシュ済み PDF の即時表示 (§12) で、ページ数の照合成功時に
  採用処理をやり直して thumbnail worker を止めていた (`b5e3c2340`、独立レビュー 3 回で ACCEPT、`76926e007`)。
  普段の環境はページのサムネイルがキャッシュ済みで表に出なかった。**空の data での配布物確認が捕まえた。**
  修正後の配布ビルドで利用者が PDF と動画を確認。

---

## v3.4.0 (2026-09-01)

- **依存**: PDFium を `chromium/8021` → **`chromium/8035` へ更新**。FFmpeg は
  `setup-ffmpeg.sh check` が「新版あり」と言うが**誤検知**で、提示された
  `n7.1.5-12-g1fdbca85aa` は現行 `n7.1.5-16-g9a4bb2c579` より**古い** (12 < 16、
  文字列比較のため)。DLL の ProductVersion は `n7.1.5-16-g9a4bb2c579-20260816` で
  `vendor/ffmpeg/VERSION` と一致しており、LGPL 対応ソースのズレも無し。更新不要。
  VST3 bridge は C++ ソースが 2026-05-16 から変更無しで再ビルド不要 (`-SkipVst3Bridge`)。
  Susie ワーカーは再ビルド済み (ソース変更無し)。
- **非 Windows ビルド**: `check-non-windows-shadow.ps1` で **PASS**。
  master は未 push だったので GitHub Actions は前版のまま = このローカル検査が代替。
- **Rust テスト**: `test-full.ps1` で **7,846 件通過 / 失敗 0**。
- **idle health**: `static-foreground` / `static-background` / `tray-residency` の
  **3 シナリオとも PASS**。全区間で perf event 0 件 (完全 sleep)、CPU 1 コア比は
  0.0062 / 0.0083 / 0.0167。`tray-residency` は `8/0 visible`。
  **`video-pin-background` は未実施** — 動画を代表画像に固定したフォルダを用意できず。
  この版はアイドル高画質化の経路に触れていないため waiver とした。
- **perf smoke**: フレーム 5,112 / 16ms 以上のギャップ 94 件 /
  ギャップ p50 27ms・p95 314ms・max 483ms。
  **100ms を超えた 15 件はすべて説明が付いた**: `request_repaint_after_idle_upgrade`
  11 件 (実測ギャップが `idle_upgrade_delay_ms` 222〜447ms と整合)、`none` 3 件 (就寝)、
  最初の `tail_repaint` より前 1 件 (起動直後の `load_folder_end=145.6ms`)。
  **それ以外の 100ms 超は 0 件。**
  `pre_grid_breakdown.total_ms` は **p50 0.129 / p95 0.183ms** (健全基準 0.3ms 以下)。
  max 37.98ms は `Ctrl+G` で検索バーを初めて開いた 1 フレームの
  `global_search_bar_ms=37.75` のみで、2 番目は同じ場所の 2.30ms。

- **v3.3.1 が「次版から見る」とした「描画中のみの比率」は取れなかった。**
  perf smoke の解析後にアプリを再度動かしたため、同じ `perf_events.jsonl` に別セッションが
  追記され、`analyze_perf.py` が見た 5,112 フレームの区間を後から復元できなくなった
  (先頭 5,112 件で切っても件数が合わない)。
  **次版からは、smoke 直後に perf log を版名付きでコピーしてから解析する。**

### この版の test gate が見つけたもの

- **`FtsWriterDispatcher` の起床通知取りこぼし (2026-04-22 混入、v2.x から出荷済み)**。
  test gate が `ingest_worker::tests::cancel_mid_ingest_flushes_partial_and_returns_cancelled`
  で 47 分ハング。**プロセスが生きているうちに cdb で両スレッドのスタックを採取**して確定
  (テスト側 = `Drop` → `JoinHandle::join`、dispatcher = `Condvar::wait`)。
  `Drop` が停止フラグを Mutex の**外**で立ててから notify していたため、dispatcher が
  「述語を確認したが wait に入る前」の窓に落ちると通知が失われる。フラグを `Queue` の
  フィールドへ移して構造的に解消 (`e935c79b`)。本番では最後の `Arc` が落ちる場所
  = 終了時に踏み得るので、「アプリが終了しきらない」症状として出ていた可能性がある。
- **`rotation_db` / `book_resume_db` のテスト分離不備** (`af60acff`)。
  data_dir の test override を自分で張らず、同時に走る別テストのガードへ相乗りしていた。
  ガードが先に落ちると temp dir ごと消えて `CannotOpen`。他 worktree で cargo が 4 本
  走っている負荷下で初めて出た。**他 5 ファイルはガードを張っており、この 2 件だけ。**

---

## v3.3.1 (2026-08-30)

- **依存**: PDFium `chromium/8021` は最新で更新なし。**FFmpeg を
  `n7.1.5-12-g1fdbca85aa` → `n7.1.5-16-g9a4bb2c579` へ更新した** (v3.3.0 では見送った差分)。
  4 コミットのうち 2 件が H.264 のフレームスレッド同期の修正
  (`h264_direct` の colocated field pair 待ち合わせ、`pthread_frame` の side data 同期) で、
  デコーダの正しさに関わるため取った。DLL 名は不変 (`avcodec-61` 等) なので
  `ffmpeg_loader.rs` / `build.rs` の変更なし。更新前の DLL ProductVersion は
  `vendor/ffmpeg/VERSION` と一致していて腐っていなかった。対応ソースは commit 指定で取得し、
  sha256 をツリー外バックアップと照合済み。VST3 bridge / Susie は C++ / Rust ソースに
  変更が無いので再ビルド不要。
- **非 Windows ビルド**: `check-non-windows-shadow.ps1` で **PASS** (エラー 0)。
- **Rust テスト**: lib 6,742 + 統合 18 本 + UI スナップショット 43、すべて緑。
- **idle health**: 4 シナリオとも **PASS**。全区間で perf event 0 件 (完全 sleep)。
  CPU 1 コア比は 0.0104〜0.0344。`video-pin-background` は
  `idle_upgrade_ineligible=1` / `matched=31` でセットアップ成立を確認。
  `tray-residency` は `8/0 visible` (全ウィンドウ非表示)。
- **perf smoke**: 2 回取った。**どちらも 100ms 超のギャップに説明のつかないものは 0 件。**

  | | フレーム | 区間 | 16ms 未満 (全体) | 16ms 未満 (描画中のみ) | 描画中 p95 / max |
  | --- | --- | --- | --- | --- | --- |
  | 1 回目 (動画サムネの多いフォルダ) | 3,236 | 46.0s | 89.6% | 75.6% | 23 / 47ms |
  | 2 回目 (キャッシュ済みフォルダ) | 834 | 11.2s | 91.4% | **92.4%** | 17 / **25ms** |

  - 100ms 超の内訳は両方とも `none` (就寝) / `request_repaint_after_idle_upgrade`
    (予定どおりの遅延 wake。実測ギャップが `idle_upgrade_delay_ms` と整合) /
    最初の `tail_repaint` より前、のみ。
  - `pre_grid_breakdown.total_ms` は **p95 0.2〜0.3ms**。1 回目の max 42ms は
    Ctrl+G で検索バーを開いた 1 フレームの `global_search_bar_ms` のみで、他は 0.5ms 以下。
  - 1 回目が重いのはサムネイル処理と重なるフレーム (402 枚で 69.7%) に集中しており、
    その回は 46 秒で **6,961 件**の thumb イベントが出ていた (2 回目は 2,070 件)。

- **この版で分かったこと: 「16ms 未満が 97% 以上」という目安は、セッションの長さと
  内容が揃っていないと比較に使えない。**
  この比率は**正しい就寝をヒッチとして数える**ので、短い・暇なセッションほど悪化する。
  実際 2 回目 (11 秒) は健全そのものなのに 91.4% で、v3.3.0 の 97.3% (4,708 フレーム) と
  並べると退行に見えた。並べてよいのは **`request_repaint` が直前にある「実際に描いている
  フレーム」だけに絞った比率**で、こちらは 2 回目 92.4% / 最大 25ms と明確に健全。
  次版からは全体比率ではなくこちらを見る。

## v3.3.0 (2026-08-29)

- **依存**: PDFium `chromium/8021` は最新で更新なし。FFmpeg は現行
  `n7.1.5-12-g1fdbca85aa` に対し `n7.1.5-16-g9a4bb2c579` が出ていたが**更新しない判断**
  (同じ 7.1.5 系で 4 コミット差、DLL 名も不変。更新すると LGPL 対応ソースの再配置と
  製品ページ改訂、動画再生の再確認が付く)。DLL の ProductVersion は `vendor/ffmpeg/VERSION`
  と一致していて腐っていない。VST3 bridge は C++ 最終変更 2026-05-16 に対し exe が
  08-23 ビルドなので再ビルド不要 (`-SkipVst3Bridge`)。
- **Rust 全体テスト**: `test-full.ps1` で **7,604 passed / 0 failed** (exit 0)。
- **idle health**: 4 シナリオ (`static-foreground` / `static-background` /
  `video-pin-background` / `tray-residency`) とも **PASS** (利用者実施)。個々の数値は
  この記録には残していない。
- **perf smoke**: 4,708 フレーム中、間隔 16ms 以上が 126 件 = **16ms 未満が 97.3%**
  (v3.1.0 の 97.74% / v2.9.1 の 97.7% と同等)。100ms 超は 24 件:
  - `action: none` (入力待ちで就寝) **16 件** — 正常
  - `request_repaint_after_idle_upgrade` **5 件** — 正常。実測ギャップが
    `idle_upgrade_delay_ms` とほぼ一致 (418.9ms / 433.8ms など)
  - `request_repaint` **2 件** — 原因特定済み。t=1.18s の 178ms は
    プロセス最初の保存に伴う世代ローテ (`sli_settings_save` 129ms)、t=2.39s の 488ms は
    PDF サムネイル生成中 (1 ページの `render_ms` 408ms)。perf_smoke 自身が
    「PDF cold open 等が紐付いていれば許容」としている類型
  - 最初の `tail_repaint` より前 1 件
  - **説明のつかない UI スレッド同期 I/O は無し。**
- **この版で新たに分かったこと (次版対象、§1.0b / §1.0c)**:
  - `Settings::save()` が**フォルダ移動 1 回ごとに 43〜61ms**。38 回の移動で計 1.8 秒。
    原因は `settings.db` が 36.7 MB で、その 98% が VST3 状態 BLOB (`vst3_plugins` 7 行
    32.04 MB + `vst3_chain_slots` 2 行 4.16 MB、他すべてで 0.2 MB)。**行自体は
    ハッシュ比較で書き直していない**が、そこへ至る clone 2 回・JSON 値構築・ハッシュに
    43ms を払っている。**v3.2.0 に同じコードがあり退行ではない。**
  - 合成データでの `save_full` 実測は既定設定 1.3ms / +500 resume positions 2.2ms /
    +1MB VST3 状態 17.4ms、`rotate_backups` 10 世代 6.9ms、`Settings::clone` 34µs。
    **実機の 43ms を 30 倍過小評価していた。** 次に同種を測るときは実機の settings.db で測る。
  - `settings.db*` が **124 ファイル・2,980 MB** (`preupgrade` 36 個 1,053 MB /
    隔離 22 個 775 MB / その他 55 個 748 MB / `bak1..10` 367 MB / main 37 MB)。
- **補正マスクの圧縮 (R-07 判断材料)**: release ビルド実測で `encode_alpha` は
  0.8MP 2.4ms / 3MP 8.1ms / 12MP 33ms / **24MP 70.6ms**。v3.2.0 の形式 (素の JSON 数値配列)
  は同条件で 11.9 / 49.4 / 195 / **410ms** なので、**v3.3.0 の codec 変更が 5.8 倍速く・
  600 分の 1 の大きさにした後の値**。マスクは画像原寸 (`local_adjust_image_dims`)。
  レイヤー文書の 1 複製は 3MP 3.5ms / 12MP 14.3ms / **24MP 27.7ms (96 MB)**。
- **Remote の寸法 probe (R-23 判断材料)**: `page_dims_without_catalog` はローカル SSD で
  初回 454µs/件・キャッシュ後 23µs/件。1,000 件で 0.45 秒、10,000 件で 4.5 秒。
  open のコストが支配的なので HDD / NAS では 1 件 1〜10ms に伸びる。
- **配布物の回帰チェック**: `dumpbin /dependents` で launcher / core / remote / portable の
  4 本とも `VCRUNTIME140.dll` / `MSVCP140.dll` **なし**。`signtool verify /pa` で単体exe /
  setup.exe / portable の 3 本とも VALID + RFC3161 タイムスタンプ、チェーンは
  `Certum Trusted Network CA → CA 2 → Certum Code Signing 2021 CA → Open Source Developer Taku Sano`。
- **検索 bench**: 全文索引に触れていないため未実施。

## v3.1.0 (2026-08-16)

- **依存**: PDFium `chromium/7988` / FFmpeg `n7.1.5-12-g1fdbca85aa` とも更新なし。DLL の
  ProductVersion が `vendor/ffmpeg/VERSION` と一致、LGPL 対応ソースの差し替え不要。
- **idle health**: `static-foreground` / `static-background` とも **PASS**。どちらも測定 15 秒の
  区間で perf event 0 件 = 完全 sleep。CPU one-core ratio は 0.0052 / 0.0156、perf ログ増加 0 バイト、
  通常ログ増加 312 / 186 バイト。
  - `video-pin-background` は**未実施**。`-TargetKey` に渡せる「動画を代表画像に固定した
    フォルダ」を用意しなかったため。この版はアイドル高画質化の経路に触れていないので waiver。
    §5.4 (evidence 窓が狭い) が片付けば準備の負担も下がる。
- **perf smoke**: 6060 フレーム中、間隔 16ms 以上が 137 件 = **16ms 未満が 97.74%**
  (v2.9.1 の 97.7% と同等)。100ms 超は 28 件で、内訳は `action: none` (入力待ちで就寝) 5、
  `request_repaint_after_idle_upgrade` (予定どおりの遅延起床) 5、`request_repaint_after_ai_upscale` 4、
  `request_repaint` 13、起動直後 1。
  - `request_repaint` の 13 件は全て t=15〜21 秒のフルスクリーン中。`fullscreen_viewport_ms`
    98〜133ms / `background_polls_ms` 26〜68ms に対し、**描画クロージャ本体
    (`fs_viewport_breakdown` の `central_ms` / `closure_ms`) は 1ms 前後**。時間は viewport の
    present とバックグラウンド結果の取り込み (テクスチャアップロード) にあり、AI アップスケール中の
    設計どおりのコスト。UI スレッド同期 I/O の追加ではない。
- **検索 bench**: 全文索引に触れていないため未実施。

## v2.13.0 (2026-08-11)

- **依存**: PDFium `chromium/7988` / FFmpeg `n7.1.5-12-g1fdbca85aa` とも最新で更新なし。
  DLL の ProductVersion `n7.1.5-12-g1fdbca85aa-20260803` が `vendor/ffmpeg/VERSION` と一致。
  LGPL 対応ソースの差し替え不要。VST3 bridge は C++ 最終変更 2026-08-01 / exe ビルド
  2026-08-06 なので再ビルド不要 (`-SkipVst3Bridge`)。Susie ワーカーは再ビルドした。
  - ⚠ `setup-pdfium.sh check` は「新しいバージョンあり」と誤検知する。`vendor/pdfium/VERSION`
    が無い環境では現行版を「未インストール」と読むため。**DLL の FileVersion で判定する**
    (`153.0.7988.0` = `chromium/7988`)。FFmpeg の VERSION 腐りと同じ型。
- **CI**: master success (run 31402289417)。ubuntu の `cargo check` を含む。
  今サイクルの 114 commit が初めて CI を通った。タッチ対応は `#[cfg(windows)]` の塊なので
  ここが最大の未検証点だったが、漏れは無かった。
- **署名 / 依存 DLL**: 配布 4 種すべて `Certum Trusted Network CA` + RFC3161 タイムスタンプ。
  `dumpbin /dependents` で launcher / core / portable / susie32 とも
  `VCRUNTIME140.dll` / `MSVCP140.dll` なし。
- **idle health**: `static-foreground` / `static-background` とも PASS。
  測定窓は perf event 0 件・perf log 増加 0 バイト (完全 sleep)、CPU one-core ratio
  0.0219 / 0.0115。
  - **1 回目の `static-foreground` は FAIL (35 fps) だったが退行ではない**。起動から約 2 分の
    時点で、索引作成が進行中かつお気に入り編集ダイアログを開いたまま測っていた。
    同ダイアログは進捗を流すため 100ms ごとに repaint を要求する既存仕様
    ([favorites_editor.rs](../src/ui_dialogs/favorites_editor.rs) の live 更新)。
    ダイアログを閉じて測り直すと 0 フレーム。**「過去 3 回は 0 フレーム」という比較だけで
    退行と断定してはいけない**。アプリが busy でなかったことを先に確認する。
  - `video-pin-background` は **§5.4 の既知のゲート欠陥で不成立**。証拠窓が測定区間そのもの
    (t=352.4-367.4) になり、対象キーの thumbnail work は t=337.5 で 15 秒前に終わっていた
    (`matched=0`)。加えて操作側の誤りもあり、ピン留めフォルダの**中**を表示していたため
    マッチしたのは個々の動画ファイル (`from_cache=false` = アイドル高画質化の候補外) で、
    フォルダタイル (`dir::<path>`) ではなかった。**waiver とする**根拠は、
    v2.13.0 が `idle_upgrade` を含む行を 1 行も変更していないこと
    (`git log -S "idle_upgrade" v2.12.0..HEAD -- src/` が 0 件)、および測定区間自体は
    完全 sleep (CPU 0.0052) だったこと。セッションログは
    `target/idle-health/v2.13.0-idle-health-session.jsonl` に退避済み。
- **perf smoke**: frame 4476、16ms 超のギャップ 132 件 (97.05% が 16ms 未満)。
  **件数ではなく直前の `ui.tail_repaint.action` で判定**した結果:
  - 100ms 超は 18 件。うち 11 件が `none` (repaint 未要求 = 入力待ちで就寝)、
    6 件が `request_repaint_after_idle_upgrade` で `idle_upgrade_delay_ms` がギャップ長と
    一致 (予定どおりの起床)
  - **`request_repaint` が立っていた 100ms 超は 1 件のみ**: 起動直後 t=1.109s の 198ms
    (`reasons=['requested_nonempty']` = サムネイル要求中)。今サイクルの新経路とは無関係
  - 100ms 超の件数は v2.12.0 の 53 件・v2.9.1 の 24 件より少ない
- **検索 bench**: 全文索引に触れていないため未実施。

## v2.12.0 (2026-08-06)

§5.5 の「記録が残らない」を繰り返さないための実測記録。

- **依存**: PDFium `chromium/7988` / FFmpeg `n7.1.5-12-g1fdbca85aa` とも最新。DLL の
  ProductVersion `n7.1.5-12-g1fdbca85aa-20260803` が `vendor/ffmpeg/VERSION` と一致。
  PDFium MAJOR 152 → 153 の実機確認 (通常 / パスワード付き PDF、動画 / 音声) 済み。
- **CI**: master / main とも success (run 31021319941 / 31021332945)。ubuntu の
  `cargo check` を含む。今サイクルの 32 commit が初めて CI を通った。
- **idle health**: `static-foreground` / `static-background` とも PASS。CPU one-core ratio
  0.0073 / 0.0083、測定窓は perf event 0 件 (完全 sleep)。`video-pin-background` は
  条件を満たすフォルダを用意しなかったため未実施。アイドル高画質化経路は今サイクルで
  触っていないので waiver とする。
- **perf smoke**: frame 7968、16ms 超のギャップ 1376 件。**件数ではなく直前の
  `ui.tail_repaint.action` で判定**した結果:
  - 16-100ms 帯 1323 件のうち **1259 件が `none`** (repaint 未要求 = 入力待ちで就寝)。
    p50 85ms は Ctrl+↓ 連打時のキー間隔そのもの
  - 100ms 超 53 件のうち 42 件が `none`、7 件が `request_repaint_after_idle_upgrade`
    (予定どおりの起床)。最大の 33.7s / 30.3s / 20.1s / 19.6s は idle health の測定窓
  - **`request_repaint` が立っていた 100ms 超は 3 件のみ**: 起動直後 356ms、
    PDF を含むフォルダ読み込み 585ms + 106ms (`load_folder_end=55ms` +
    thumb decode + `pdf/pool_promote_visible`)。今サイクルの新経路とは無関係
  - ⚠ 同一フォルダでの v2.11.0 基準値は未取得なので「悪化していない」とは言えない。
    次サイクルで PDF フォルダの folder-load ギャップを基準値化するか判断する
- **検索 bench**: 全文索引に触れていないため未実施 (ファイル名フィルターは一覧の絞り込み)。

## v2.9.1 (2026-07-30) — perf smoke を最終 tree で取れていない

- 出典: v2.9.1 出荷後の他セッションレビュー (2026-08-01、ClaudeCode)。本セッションで確認済み。
- 何が起きたか: perf smoke の記録は 2026-07-31 の tree のものしか無く (`17231956` は
  CLAUDE.md の判定基準を書き足した commit で、計測そのものではない)、**8/1 に入った構造変更の
  後に取り直した記録が見当たらない**。対象の変更は入力所有権 (`56db11bc` / `596bb65d`)、
  `FsPageLoadState` (`9590b661`)、health watchdog (`2c11e4cd`)。
- ずれている扱い: idle-health 側は §5.4 の waiver を「未実測部分を明示する」形に書き直したのに、
  perf smoke 側は同じ扱いになっていない。CLAUDE.md Phase 2 の 9.6 は「UI 周り / I/O 経路に
  変更を入れたリリースで実施」なので `FsPageLoadState` はまさに対象。
- 対応 (どちらか):
  1. v2.9.1 の tree で perf smoke を取り直す。**PDF フルスクリーンでの計測を含める**
     (§1.39-2 の毎フレーム経路がそこにしか出ない)。
  2. 取らない判断を §5.4 と同じ形で明文化する (何が未実測かを書く)。
- 規模 / 優先度: Small / P2 (プロセス)。次版のリリース前確認までに片付ける。

---
