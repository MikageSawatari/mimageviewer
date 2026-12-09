# Sol の設計レビュー原文 (修正 4、2026-12-05、xhigh)

判定: **ACCEPT WITH CHANGES**。worker化とpremultiplyの移動は妥当ですが、所有境界とperf集計について、実装前に以下を確定してください。P1はありません。

- **P2 — `PasteState::InFlight`では、detachした読み取りスレッドを最大1本に制限できません。**  
  [指示書:34](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/docs/brief-fusen-975-fix4-board-thread-work.md:34)、[board_state.rs:915](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/board_state.rs:915)。  
  取消はPasteStateをIdleへ戻しますが、実行中の`GetClipboardData`は止まりません。切替・再貼り付けを繰り返すと、古いスレッドを残して新しいスレッドを起動できます。本体の手動取り込みは、スレッドが戻るまで`manual_busy`を保持するため、同じ形ではありません。  
  **直し方:** 論理的な貼り付け状態とは別に、実読み取りを所有する単一のRAII permitを設ける。取消では解放せず、読み取りスレッドの終了でだけ解放する。占有中の開始要求は保留せず、既存の失敗通知＋PasteFinishedで閉じる、と§7に明記してください。boardでのjoinや待機は不要です。

- **P2 — 完了時のrequest ID一致だけでは、失効済み結果の通知を防げません。**  
  [指示書:51](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/docs/brief-fusen-975-fix4-board-thread-work.md:51)、[prepare_worker.rs:194](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/prepare_worker.rs:194)、[board_state.rs:1989](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/board_state.rs:1989)。  
  `retire()`は資源を失効させてから、ロック外のcallbackでPasteFinishedを送ります。その間はreducerに古いIDが残るので、先に届いた読み取り失敗を通知してしまいます。  
  また、成功結果のID確認後に`place_material`へ渡しても、配置FIFOの前に切替が処理され得ます。現在の最終受付は、取消済みの貼り付けにもInputRejectedを通知します。  
  **直し方:** 完了結果に既存のgeneration／取消tokenを伴わせ、Driverでも現在性を確認する。さらに、最終`Place`では「PasteのIDが既に終了している」を先に無通知で捨てる。現行要求に対する正当な配置拒否とは分けてください。旧IDの終了処理で新しい要求の資源を解放しない規則は維持します。

- **P2 — 「見るだけ」は現在の貼り付け取消入口ではありません。**  
  [指示書:89](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/docs/brief-fusen-975-fix4-board-thread-work.md:89)、[board_state.rs:1491](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/board_state.rs:1491)。  
  `SetMode(ViewOnly)`が取り消すのはgestureだけです。読み取り結果が戻る前にMovableへ戻せば、同じ要求は引き続き有効です。  
  **直し方:** §2の「規則を変えない」を優先し、見るだけを取消テストから外してください。見るだけのままなら既存の最終受付で拒否、Movableへ戻れば継続する規則です。見るだけでも取消にしたい場合は、別の明示的な仕様変更として扱う必要があります。

- **P2 — Driver単位の集計では、毎Moveのログ出力を避けられません。**  
  [指示書:76](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/docs/brief-fusen-975-fix4-board-thread-work.md:76)、[board_driver.rs:388](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/board_driver.rs:388)、[notice_native.rs:713](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/notice_native.rs:713)。  
  通常はMoveごとのdispatchで`drive()`が完了するため、1束1イベントでも毎Moveになります。通知のWM_PAINTはDriverの外でも走ります。`perf::event`は呼出側でJSON構築・シリアライズも行います。  
  **直し方:** 高頻度処理はboardスレッド共通の固定時間窓、例えば1秒で集計する。件数・合計・最大を保持し、perf有効時だけタイマーで出力、通常終了時に端数を出す方式が明確です。計測値による抑制は不要です。COM／USER32呼出中は集計用の借用を保持せず、戻ってから数値を加算してください。

§7には、次の形を推奨します。

1. **読み取りはPrepareWorkerと分離する。** 短命スレッド＋単一permitを採用し、prepare FIFOのACK待ちに載せない。detachは可とし、終了時にも読み取りをjoinしない。強制停止や他スレッドからのCloseClipboardは行わない。
2. **workerは結果の送信だけを行う。** `Rc<Driver>`・HWND所有者・platformを渡さない。返信口はWeakまたは送信専用の型にし、取り消された読み取りがShared全体やegui Contextを保持し続けることを避ける。
3. **既存のSTA前提を維持する。** worker内に、STA初期化→1回の`read_image_once`→STA解放という専用入口を置く。`read_manual`は再試行とsleepがあるため流用しない。ClipboardGuard・GlobalLockの解放までworker内で完結させ、返すのは所有済みbytesだけにする。[Win32の取得データの所有規則](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getclipboarddata)、[OLE初期化と解放の対応](https://learn.microsoft.com/en-us/windows/win32/api/ole2/nf-ole2-oleinitialize)
4. **完了は通常の`Input::ClipboardRead`経路へ統一する。** 成功データはPreparationControlだけが強参照を持ち、キューには既存のWeak materialを渡す。request・origin・受付位置・通知元を維持する。起動失敗・読み取り失敗・panicも同じ終端経路へ送り、失効済みなら通知しない。native読み取り中にepoch／admissionのロックを保持しない。
5. **premultiply専用型を採用する。** 実際の要求名は`Request::DecodeDisplay`です。縮小後にBGRA premultiplyを行い、実寸法・hash・専用pixelsを返す。`DecodedImage`／コピー用RGBAの意味は変えない。新しいVec型では`width × height × 4`の長さとpitchも検証し、uploadは変換せずCreateBitmapする。既存の単一display要求・generation・元画像寸法による予算は維持する。
6. **perfは低頻度イベントと固定時間集計を分ける。** worker読み取り、premultiply、bitmap upload、device生成、窓作成束、dropの各COM操作、notice showは個別計測。描画・surface再作成・notice paintは時間窓へ集計する。新しいヒント窓のfont計測・paintも表と計測対象へ追加する。無効時は時計取得・extras構築前に終了する。
7. **テストは並びを明示して制御する。** fakeはcompletionを保存して任意の時点で返せるようにし、本番Driverを通す。実入力・sleep・実時間判定には依存しない。

§4には、特に以下を追加してください。

- 取消後も旧読み取りを止めたまま、新しい要求でスレッド数が増えないこと。
- retireで資源失効済み、PasteFinished未処理の間に届く失敗。
- 成功完了→切替→最終Placeの順でも、付箋・通知が増えないこと。
- 旧成功／旧失敗が、新しいIDのbytesやPasteStateを消さないこと。
- メニュー中の完了、起動失敗、受信先消滅後の資源解放。
- 実store応答の半透明画素と、コピー用RGBAが変わらないこと。
- 複数回のdriveとDriver外のpaintが同じ集計窓に入り、終了時に端数が出ること。時計と出力先は注入して検査すること。

ファイル変更・cargo実行は行っていません。