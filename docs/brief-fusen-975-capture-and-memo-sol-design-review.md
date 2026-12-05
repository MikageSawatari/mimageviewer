# Sol の設計レビュー原文 (範囲の取り込み・メモ、2026-12-05、xhigh)

**判定: ACCEPT WITH CHANGES**

A/B とも実現可能ですが、以下の所有・受付・native入力の契約を §9 で確定してから実装してください。P1 はありません。

1. **P2: Aの受付規則に、両立しない二つの前提があります。**  
   [指示書:50](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/docs/brief-fusen-975-capture-and-memo.md:50)、[board_input.rs:137](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/board_input.rs:137)、[board_state.rs:1997](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/board_state.rs:1997)

   既存の「付箋にする」は、隠れたボードを表示し、ボードがなければ作成できます。一方、`accepts_external_input` は「表示準備済み・動かせる・Idle」だけを受け付けます。そのまま流用すると、指示書が求める隠れた状態からの取り込みができません。

   **修正案:** 新規追加として既存のMain側Place規則にそろえることを推します。ただし、取得開始時に選択先とセッションを固定し、途中の外部Switch／Hide等では取消にします。画素が戻った時点の「現在のボード」へ無条件に入れ直してはいけません。非表示・ボードなし・ViewOnly・変更停止の受付表を一つ作り、メニューと直接ホットキーで共有してください。

2. **P2: 成功時の画素の寿命が、Weak materialと矛盾しています。**  
   [指示書:98](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/docs/brief-fusen-975-capture-and-memo.md:98)、[指示書:105](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/docs/brief-fusen-975-capture-and-memo.md:105)、[prepare_worker.rs:123](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/prepare_worker.rs:123)

   「モーダル終了で画素を捨てる」を確定時にも適用すると、キューで待つ `Capture(Weak)` が画素を取得できません。また、現在の単一資源はClipboard専用で、既存pasteが進行中にそのまま再利用すると `begin_clipboard` のassertと衝突します。

   **修正案:** 取消時は解放、確定時は選択した画素の所有をPreparationControlへ移譲、と区別してください。資源はClipboard／Captureを型で区別した一つの所有枠とし、競合時の受付もreducerが決めます。取得workerには修正4と同様の実処理permit・Weak返信口・現在性tokenを使い、取消だけでpermitを解放しないこと。全モニター分の画素と作業用コピーについても、確保前のサイズ検査と合計上限が必要です。

3. **P2: 新しいモーダルは、現在のメニューモーダルと同じ配送では実装できません。**  
   [指示書:25](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/docs/brief-fusen-975-capture-and-memo.md:25)、[board_state.rs:1258](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/board_state.rs:1258)、[board_state.rs:800](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/board_state.rs:800)

   現在はメニュー中の入力をdeferredへ保存し、終了後に再実行します。新モーダルで同じことをすると、編集中に拒否したはずの操作が後で動きます。逆に一律に捨てると、開始前に受理済みのpaste・準備結果・Added等まで失います。adapterのmaterial／row保持も現在のメニューdeferredを参照しています。

   **修正案:** メニュー、新規ユーザー入力を拒否するCapture／MemoEditを型で分けてください。その上で、受理済み処理の継続・保存済みの応答・外部からの終了を別扱いにします。保持する応答は既存FIFOとadapterの保持規則に乗せ、外部取消で失効した結果だけを破棄してください。通知・ヒントはnative側でも独立して入力を処理するため、Capture中は実際に隠す必要があります。

4. **P2: owned windowだけでは、付箋同士の確定Z順を保証できません。**  
   [指示書:140](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/docs/brief-fusen-975-capture-and-memo.md:140)、[window_order.rs:12](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/window_order.rs:12)

   OSが保証するのは「メモが自分の所有者より上」という関係です。「下位の付箋のメモが、上位の別の付箋より下」や、画像とメモの隣接までは保証しません。メモは別の付箋と重なれます。また、topmost解除にはowner側への伝播もあります。[Microsoftの所有窓仕様](https://learn.microsoft.com/en-us/windows/win32/winmsg/window-features)、[SetWindowPos仕様](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowpos)

   **修正案:** storeのzはItemId単位のまま、nativeでは画像＋メモを一組として順序を展開してください。Create・Raise・Focus・NormalBand・topmost再適用・BringToFrontを同じ組の規則に乗せます。メモ自身のZ変更も通知／ヒントの置き直し契約に含めてください。「window_orderへ足さなくてよい」という断定は削除が必要です。

5. **P2: 「欄外クリックでfocus喪失→確定」は、現在のactivation規則では成立しない経路があります。**  
   [指示書:158](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/docs/brief-fusen-975-capture-and-memo.md:158)、[board_input.rs:110](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/board_input.rs:110)、[item_host.rs:608](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/item_host.rs:608)

   モーダル中の画像窓は `MA_NOACTIVATE` になります。別の付箋をクリックしてもEDITがfocusを失わず、確定しない場合があります。さらに、外部取消による破棄でもfocus喪失が発生するため、単純なEN_KILLFOCUS処理では取消が保存に化けます。

   **修正案:** 欄外クリックの確定をreducerの明示的な入力として扱い、その入力をドラッグ等へ再配送しない契約にしてください。編集ごとのセッションIDを付け、取消状態を先に確定してからnative窓を閉じます。focus通知はenqueue/postだけにし、WndProc内からその場で保存・破棄・再有効化を実行しないこと。現在の `dispatch_event` はinlineでdriveするので、そのまま使うのも不適切です。[WM_KILLFOCUSの制約](https://learn.microsoft.com/en-us/windows/win32/desktop/inputdev/wm-killfocus)

   EDITのIME対応自体は妥当ですが、変換中のEnter／Escを確定・取消で奪わない規則も必要です。focus喪失時の本文取得はEDITの既定処理後に行い、IME未確定文字列をどう確定するかを明記してください。

6. **P3: PNG化は既存の保存経路には不要です。**  
   [指示書:99](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/docs/brief-fusen-975-capture-and-memo.md:99)、[image_codec.rs:62](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/image_codec.rs:62)

   既存経路はRGBAを受け取り、store側でlossless WebPへ変換します。PNGを挟むと、圧縮・展開・一時バッファが増えます。

   **修正案:** Capture materialからworkerで切り出し・BGRA→RGBAを行い、既存のPreparedPlacementへ直接渡してください。Clipboardの型へ合わせるためのPNG化は避けるべきです。

§9には、上記に加えて次を確定事項として書くことを提案します。

- **取得時点:** 直接ホットキーは、前面化やoverlay表示より前に取得する。メニュー前取得の案1は、通常メニューへの遅延を実測して利用者が許容した場合だけ採用する。現段階で無条件採用は認められません。初期化・最初のフレーム待ち・GPUからの読出しに数msという保証はありません。60Hzの1周期だけでも16.7ms、4K画面2枚のBGRAは約63.3MiBです。「押した瞬間」は「UIを出す前に取得した最初のフレーム」と表現してください。複数出力の取得時刻も同期しません。[AcquireNextFrame](https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_2/nf-dxgi1_2-idxgioutputduplication-acquirenextframe)、[DuplicateOutput](https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_2/nf-dxgi1_2-idxgioutput1-duplicateoutput)
- **取得方式:** B1はDesktop Duplicationを推します。D3Dデバイスはadapter単位、duplicationはoutput単位。worker内で作成・取得・解放し、boardへ渡すのは所有されたCPU画素だけにします。有限の取得期限、rotation、RowPitch、負座標を扱い、失敗時の別方式への自動フォールバックは足しません。
- **HDR:** BGRA8へ限定する方針は許容できます。ただし、形式変換が正確なSDR tone mappingを保証するわけではありません。「HDRの色・明るさは保証しない」と明記し、返された形式を検査してください。FP16等の読替えは禁止です。[DuplicateOutput1の形式契約](https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_5/nf-dxgi1_5-idxgioutput5-duplicateoutput1)
- **座標とoverlay:** 取得には作業領域でなくモニター全面の物理rectが必要です。現行Monitorは`rcWork`だけなので、capture用の出力情報を別に持たせます。overlayは静止画を一度準備して再利用するGDI方式が単純です。選択状態・capture tokenはreducer所有、nativeは座標等の事実だけを送ります。表示構成変更では取消にします。
- **配置:** ExactRectを追加し、初期縮小・clampを通さない方針は妥当です。ただし8192縮小後は縦横の丸めが入り、一つのscaleでは元の幅・高さを同時に完全一致させられません。既存の等方scaleを維持し、丸め誤差を許容する契約にしてください。
- **メモ窓:** 画像のowned popupにできます。画像側のDComp／`WS_EX_NOREDIRECTIONBITMAP`は所有関係を妨げません。GDIメモ窓へそのstyleをコピーしないこと。表示時は常にlayered・クリック透過・NOACTIVATEとし、編集時だけ入力可能にすると状態が減ります。位置は適用済み画像rectから導出し、本文・幅・DPIが変わった時だけ再計測します。ちらつき修正後の確定点に追従処理をまとめ、毎Moveの全文計測は避けます。
- **編集開始:** メニューのprevious復帰・hide後に、Raise→編集窓表示→編集窓の前面化→EDITへのSetFocusを行います。本文の編集中コピーはEDITに任せ、reducerには編集セッションと確定済み本文だけを持たせます。上限はUnicode EDITのUTF-16単位として明記してください。
- **DB:** 1→2のALTERに賛成です。`memo TEXT NOT NULL DEFAULT ''` とし、ALTERとuser_version更新を同じstore-workerトランザクションに入れます。readonlyの版検査も2を許可し、未知版の原本保持を維持します。これは試用データ保持のための一段の移行です。メモ更新は専用SQLとし、遅いview／placement保存で本文を上書きしないこと。複製にも本文を含めます。[SQLite ADD COLUMN](https://sqlite.org/lang_altertable.html)

テスト計画には、**既存pasteとの競合と取消後も生きるworker、取得／メニュー中の遅延応答、同じitemで編集を開き直した後の古いfocus通知、外部取消とfocus喪失の両順序、画像＋メモの組としてのZ順、8192を割り切れない寸法**を追加してください。Driverの本番executeと資源管理を通し、単なるeffect列の比較で終わらせないことが必要です。実機では取得遅延、ゲーム、HDR、回転画面、IME、owned窓のZ順を別途確認します。

ファイル変更・cargo実行は行っていません。ちらつき修正は§7の確定契約を前提にしています。