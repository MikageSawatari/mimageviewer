**判定: ACCEPT WITH CHANGES**

対象をClipboard／Captureに限定し、prepare workerで履歴を保存する方向は妥当です。ただし、画素の共有、取消との境界、設定の適用経路を実装前に確定してください。

1. **P2: 元画素を共有するには、storeへの受け渡しも変更が必要です。**  
   [指示書:74](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/docs/brief-fusen-975-image-history.md:74)、[prepare_worker.rs:244](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/prepare_worker.rs:244)、[store.rs:319](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/store.rs:319)

   現在は元サイズの`RgbaImage`を所有権ごとdeliverし、store workerで8192へ縮小します。prepare側だけArc化しても、既存の消費型APIへ渡すために全画素を複製すると、指示書の意図を満たしません。Clipboardの展開上限はRGBAで1GiBです。

   **直し方:** PreparedPlacementからStore Requestまで、読み取り専用の`Arc<RgbaImage>`を共有できる契約にしてください。store側は小さい画像を借用し、大きい場合だけ縮小画像を作ります。PNGはファイルへ直接エンコードし、巨大なPNG VecやRGB変換用の全画素コピーを追加しない形を推します。

2. **P2: 履歴保存の成立点と、既存の取消チェックの関係が未定義です。**  
   [指示書:75](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/docs/brief-fusen-975-image-history.md:75)、[prepare_worker.rs:451](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/prepare_worker.rs:451)

   現在はrender後にもtokenと資源の生存を検査し、失効していれば結果を捨てます。「展開成功後は取消されても保存」とするなら、単にdeliver後へ保存を足すだけでは、成功と取消の競合を定義できません。

   **直し方:** 「展開成功を、現在のtokenの下で採用した点」を履歴保存の成立点にしてください。その短い判定中に履歴jobを作り、I/Oはロックの外で行います。成立後の履歴jobは配置tokenから独立させ、配置が取り消されても保存します。成立前の取消では保存しません。

   順序は **deliver → 履歴保存 → 既存ACK待ち → 次のjob** を推します。ACKが先に届いても、保存中は次を開始しません。履歴jobにACK senderを複製せず、Clipboard読み取り／画面取得のpermitもディスク保存まで延長しないことが必要です。

3. **P2: Appでのknown folder直接照会と、未解決をNoneにする扱いは避けてください。**  
   [指示書:78](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/docs/brief-fusen-975-image-history.md:78)、[capture.rs:212](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/capture.rs:212)、[clipboard_capture/mod.rs:128](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/clipboard_capture/mod.rs:128)

   `capture::default_output_dir()`はShellのknown folder照会へ到達します。既存のClipboard側は非同期に解決し、Appはキャッシュを読む構造です。また、未解決を「無効」のNoneとして送ると、既定で有効なのに最初の貼り付けが保存されない経路になります。

   **直し方:** Appではキャッシュ参照だけにし、既存の非同期解決方式を利用してください。jobには`Default / Explicit(path)`という保存先指定を固定して持たせ、未解決と無効を区別します。既定保存先の解決待ちは保存worker側だけで行い、貼り付けの受付やAppを待たせない形にしてください。

4. **P2: 設定コマンドの追加だけでは、Dormantと受付時の固定を守れません。**  
   [指示書:77](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/docs/brief-fusen-975-image-history.md:77)、[service.rs:446](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/service.rs:446)、[service.rs:458](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/service.rs:458)

   現在、Dormantを起動させずに設定だけ更新する特別扱いはApplyHotkeysにあります。通常のコマンドとしてApplyHistoryを追加すると、既定で有効な履歴設定を適用するだけでboardが起動します。

   また、PrepareJob作成時に保存先を読むだけでは、Clipboardの非同期読み取り中に設定が変わった場合、Ctrl+V受付時の値を保持できません。

   **直し方:** 履歴設定も非起動の設定更新として扱い、初期設定をboard起動前に渡してください。保存先・有効無効・日時・種類は、Ctrl+V受付時、Captureでは範囲確定時に固定し、読み取り結果・Place・prepareまで同じmetadataを運びます。MCP・設定復元も共通の適用経路を通してください。

5. **P3: FIFOを占有する費用は、大きい画像だけに限定できません。**  
   [指示書:73](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/docs/brief-fusen-975-image-history.md:73)

   通常サイズでも保存先が遅ければ、後続のClipboardだけでなく、Edited・File・drop検査も待ちます。deliver後に保存することで、そのjobのstore依頼は先行できますが、後続処理への影響は残ります。

   **直し方:** 「まれな大きい画像だけ」という限定を外し、同じFIFOを使う費用として記録してください。状態を増やさない初版としては同じworker案を推しますが、通常操作の遅延を許容する判断と計測対象は明記すべきです。

§3.2の置き換えなしrenameは妥当です。[MoveFileExWの契約](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-movefileexw)とも整合します。既存の`persist_noclobber`方式を利用すれば、独自のWin32処理を増やさずに済みます。

§9には、次を確定事項として書くことを提案します。

- **対象:** Clipboardと、確定したCaptureの選択範囲だけ。Edited／File／Duplicateは対象外とする。これは§1の列挙に合致するため、追加確認は不要です。ただし「Editedから同一の編集結果を必ず再現できる」という説明は避けてください。取得済みの全画面や、メニューで不採用になったsnapshotは保存しません。
- **所有と上限:** 履歴jobはworker内で成立させ、キュー中のmaterialは既存のWeakを維持する。元RGBAは一つを共有し、次の展開へ進むには履歴処理とACKの両方を終える。既存の入力・展開上限、縮小画像、エンコーダ作業領域を含む最大保持量を記録する。PNGをメモリ上へ丸ごと作らない。
- **取消:** 履歴成立前の取消は保存しない。成立後は配置の取消・storeの通常拒否と独立して一度保存を試す。履歴エラーをPreparedPlacementの失敗やChangesStoppedへ変換せず、付箋側の結果は維持する。
- **日時:** 受付時に固定した同じ日時から月フォルダとファイル名を作る。書込み時の時刻を取り直さない。
- **公開:** 保存先の月フォルダ内に、ジョブ専用の一意な`.part`を作る。PNGのfinishと書込みエラーを確認してから、置き換えなしで公開する。衝突時だけ同じ一時ファイルで次の番号を試す。削除対象は自分が作った一時ファイルだけとする。
- **一時ファイルの分離:** Clipboard取り込みの清掃対象と混ざらない履歴専用prefixを使う。同じ保存先が設定されても、互いの処理中ファイルを消さないようにする。
- **失敗:** ログ＋board通知を一度。再試行・巻戻し・履歴の自動削除は追加しない。終了後に通知先がなくなった場合も、復旧待ちの仕組みは足さない。
- **設定と場所▼:** `RefBoardPreferences`へのdraft拡張に賛成です。OKで履歴設定も適用し、キャンセルでは適用しません。場所▼は有効かつ保存先が解決済みの場合にメイン専用列へ追加し、Remote共通列を変えません。
- **フォルダを開く:** 現行Clipboardと同じ、workerで存在確認してから開く方式を使う。フォルダを作成する`capture::open_output_dir_async()`は流用しない。

追加テストは、次を含めてください。

- 保存先を変更する前にCtrl+Vを受理し、読み取り／prepareを止めてから再開しても旧保存先・旧日時になる。
- 履歴成立点の前後それぞれの取消、ACKと保存完了の両順序、保存中のretire。
- 保存を止めてもboardの操作が処理でき、次のprepareは進まない。tokenのロックをI/O中に保持しない。
- 元画像の共有と解放、8192超の履歴PNGと縮小された付箋、透明の保持。
- 同名ファイルの保護、月をまたぐ待機、PNG末尾の書込み失敗、公開失敗、他機能の`.part`との分離。
- 全ホットキー無効・Hiddenのまま履歴設定を適用してもDormantを維持する。
- 未解決／存在しない保存先での設定画面・場所▼、Remote列の不変。

ファイル変更・cargo実行は行っていません。