# 実装指示書: §1.975 付箋ボード P2c-1 — board スレッドの骨組み・サービス・準備 worker・終了処理・ホットキーの登録

作成: 2026-12-03 / ClaudeCode (設計担当)。実装担当: Codex `gpt-6.1-sol` / high。
ブランチ: `claude/fusen-975-impl` (P0・P1a・P1b・P2a は実装とレビュー済み)。

P2c を 2 つに分ける。**P2c-1 (この指示書)** は `src/ref_board/` の実行時の部品と、プロセスの寿命・ホットキーの送信のための App への最小の配線。
**P2c-2 (後の指示書)** は App の UI (「付箋にする」の受付と捕捉、`KeyAction`、右クリック、ツールメニュー、ボードの管理ダイアログ、通知の表示、環境設定の登録結果の表示、トレイの項目)。
**P2b (スパイクの後)** は付箋の窓そのもの (描画・入力・ドロップ・貼り付け)。

## 最初に読むもの

1. `CLAUDE.md` と `AGENTS.md` (特に「バグ修正の一般原則」「設計の簡素化」「まれな失敗は既定で割り切る」「並行処理」「UI スレッドで同期 I/O をしない」)。
2. 設計書 `docs/reference-board-975-plan.md` の §5 (特に §5.2・§5.3「起動・起床・終了の契約」)、§6.1 (宛先と寿命)、§9.3 (メニューの窓と前面・メニューと手の操作の所有・送信・登録・結果の表示)、§10、§14、§14.1 の「App とつなぐ段階への申し送り」、§14.2。
3. 既存の部品: `src/ref_board/board_state.rs` (reducer。`Command` / `Event` / `Effect`)、`store_worker.rs`、`store.rs`、`hotkey.rs`、`hotkey_preferences.rs`、`model.rs`。
4. 前例: `src/clipboard_capture/popup.rs` (専用スレッドの USER32 窓)、`src/depth_export.rs` の `DepthExportProcessOwner` / `DepthExportWorkers` と `src/lib.rs` の `depth_export_owner` (終了の分担)、`src/tray.rs` (トレイのスレッド)、`src/materializer.rs` の `EditRenderer` (P0)。

## 作るもの

### 1. `RefBoardService` (`src/ref_board/service.rs`)

- App が 1 つ持ち、clone できる送り口。`send(ServiceCommand)` は**待たない**。board スレッドが未起動なら起動を始めてから channel に入れる (§5.3「送り口は 1 つ」)。
- `ServiceCommand` は App・トレイ側の語彙 (表示 / 隠す / 切り替え、ボードの切り替え、操作の状態、ボードの作成・名前の変更・削除、常に手前、ホットキーの設定の適用、画像を置く)。board の中で reducer の `Command` か store への直接の要求 (名前の変更・常に手前のように表示状態に関わらないもの) に変換する。
- `snapshot() -> Arc<RefBoardSnapshot>`: board が差し替えで公開する最新の状態 (ボードの一覧 [ID・名前・常に手前]、表示状態、操作の状態、ホットキーの登録結果 [操作ごとに、そのときのキーと成否]、利用できる / このセッションでは使えない / 変更を止めている)。App は読むだけで写しを持たない。未起動の間は「未読み込み」を表す値を返す。
- 通知: board → App は mpsc と repaint の要求 (`egui::Context` は App 側から後で設定できる形)。種類は reducer の `Notification`、ホットキーの登録失敗、使えなくなった、変更を止めた。App 側の表示は P2c-2。P2c-1 では App は毎フレーム受け取ってログに残すだけでよい。
- `retire()`: すべての clone に効く受付の停止と、準備中の取り込み要求の取消。UI の pass から呼んでも待たない (`DepthExportWorkers::retire` と同じ考え方)。

### 2. board スレッド (`src/ref_board/board_thread.rs` など)

- Per-Monitor V2 (`SetThreadDpiAwarenessContext`)、`OleInitialize` で STA (drop target の登録は P2b)。
- 最初に **message-only の制御窓** (`HWND_MESSAGE`) を作ってからハンドルを公開する。起床は制御窓への `PostMessageW` だけ (`PostThreadMessageW` を使わない)。起動直後と起床のたびに channel を空になるまで処理する。
- **前面化できるメニュー用の top-level 窓** (`WS_POPUP`、`WS_EX_TOOLWINDOW`、見えない大きさ) を 1 つ持つ。
- 起動時に store worker へ `LoadSummary` を送り、応答で `BoardState::new` を作る (DB を UI スレッドで開かない)。store の応答は channel + 制御窓への `PostMessageW` で受ける。
- reducer の `Effect` を実行する部分を作る:
  - store に関わる効果 (`SaveDisplay` / `SaveMode` / `CreateWorkspace` / `DeleteWorkspace` / `LoadBoard` / `SavePlacement` / `SaveView` / `SaveCrop` / `RemoveItem`) は store worker へ送り、応答を reducer の `Event` にして戻す。
  - `PreparePlacement` / `CancelPreparation` は準備 worker へ。`Notify` は App への通知へ。`DispatchDeferred` は reducer のコメントどおり 1 件ずつ再投入する。
  - **付箋の窓に関わる効果** (`CloseAllItems` / `CreateWindows` / `CreateItemWindow` / `ApplyMode` / `SetWindow` / `PreviewCrop` / `RebaseDrag` / `AcquireCapture` / `ReleaseCapture` / `ApplyView` / `OpenMenu(Item)` / `CloseMenu(Item)`) は trait (例: `ItemWindowHost`) へ渡す。P2c-1 の実装は窓を持たない空の実装でよい (P2b で本物に差し替える)。テスト用の記録する実装も作る。
- **ホットキーのメニュー** (`OpenMenu(Hotkey)`): そのときの前面の窓を覚え、メニュー用の窓を `SetForegroundWindow` してから `TrackPopupMenu` (`TPM_RETURNCMD`) を出す。項目は「付箋を隠す / 出す (&H)」「見るだけにする / 動かせるようにする (&M)」とボードの一覧 (先頭 9 つに &1〜&9。今のボードに印)。ボードが無いときは「ボードがありません」の無効な項目。
  閉じた後、**メニュー用の窓がまだ前面で、覚えた窓がまだ有効なときだけ** 1 回だけ前面を戻す (再試行しない)。選ばれた項目を reducer の `Command` に、閉じたことを `Event::MenuClosed` にする。
  - **`TrackPopupMenu` の modal loop の中でも制御窓のメッセージは処理される** (起床・store の応答・`WM_HOTKEY`)。modal loop の中で reducer の状態を借用したままにしない。メニューは「状態を確定して保存した後」に、処理の最上位から開く (再入しても状態の借用が衝突しない形にする)。メニューを出している間の扱い (残す・`EndMenu` で閉じてから処理する) は reducer の `ModalState` に従い、board 側で別の判断を足さない。
- **ホットキーの登録** (§9.3): `ServiceCommand` でホットキーの設定 (`Settings.ref_board_hotkeys` の値、または有効な `Hotkey` の組) を受けたら、古い登録をすべて `UnregisterHotKey` してから、有効な操作ごとに `RegisterHotKey(制御窓, id, mods | MOD_NOREPEAT, vk)` で登録する。値と検証は `hotkey.rs` のものを使う (規則を 2 か所に書かない)。
  結果 (操作ごとの成否とそのときのキー) を snapshot に載せる。失敗したら `GetLastError` をログに残し、App へ通知する (原因の区別はしない。再試行しない)。
  `WM_HOTKEY` はメニューのキーなら `Command::MenuKey`、直接のキーなら `Command::Direct(..)`。
  テストのために OS の登録は trait で差し替えられるようにする (テストで本物の `RegisterHotKey` を呼ばない)。
- Win32 の callback (`WndProc`) の本体は `catch_unwind` で包む。panic を受けたら board スレッドは終わり、App に「このセッションでは付箋ボードを使えません」と通知し、snapshot をその状態にする。自動で再起動しない。以後の `send` は受け付けない (待たない)。

### 3. 準備 worker (`src/ref_board/prepare_worker.rs`)

- 1 本、受付順 (FIFO)。初めて画像を置くときに起動する。`PreparePlacement(AcceptedPlacement)` と、App が捕捉した素材 (P2c-2 で作る) を受け取り、`materializer::EditRenderer::render` で画素を作る (見開きは既存の Ctrl+E・コピーと同じ結合)。
  素材の型はこの段で定義する (例: ページごとの `MaterializeSource`・`MaterializePageEdits`・PDF の長辺・RAW の明るさと、見開きかどうか・元の場所の表示用の文字列)。**`EditRenderer` の実際の引数をコードで確かめ、合わない点は推測せず報告する**。
- `CancelPreparation` で、受付済みと処理中の要求をすべて取り消す (世代で判定し、`ensure_current` で処理中も止まる)。取り消した要求は何も置かない。
- 結果の RGBA は**上限のない channel にためない** (P1a の申し送り): 準備 worker は 1 件ずつ board へ渡し、store が受け取るまで次の結果を出さない形にする (例: 容量 1 の channel、または store の応答を待ってから次へ)。board はそれを宛先と一緒に `AddItem` として store へ送り、応答を `Event::Added` にする。
- 動画・音声は受け付けない (App 側で出さないが、来たら拒否の通知)。

### 4. store の補足 (P1a の申し送り)

- `AddItem` で、**容量を超える画像は WebP の符号化の前に断る** (今は拒否される画像も先に符号化している)。ハッシュの計算と同じ画像の重複の判定は符号化の前にできるはず。保存の形・規則は変えない。既存の store のテストを壊さない。

### 5. プロセスの寿命 (`RefBoardProcessOwner`)

- `src/lib.rs` の `run` が持つ (`depth_export_owner` と同じ位置で作り、同じ位置で `shutdown_and_join`)。store worker・board スレッド・準備 worker の join handle を持つ。
- 起動時に store worker を起こす。**board スレッドを起動時に起こすのは、保存された表示状態が `Shown(ws)` のとき、または有効なホットキーが 1 つでもあるときだけ** (§5.3)。表示状態は UI スレッドで DB を開かずに知る必要があるので、store worker への 1 回の要求で判断する (UI スレッドで待たない。判断して board を起こす処理は store の応答を受けた側で行う)。それ以外は最初の `send` で起動する。
- 終了の順序 (§10): App の `on_exit` (と Drop) は `RefBoardService::retire()` だけ。`run_native` が戻った後で、owner が board スレッドを止める (reducer の `Command::Shutdown` を通し、進行中の操作の取消・付箋の破棄・`CancelPreparation`・`DrainStoreAndStop`) → board を join → 準備 worker を止めて join → store worker が受け付け済みの書き込みを書き終えて join。UI の pass の中では待たない。

### 6. App への最小の配線

- App に `RefBoardService` を持たせる (lib.rs から渡す。App の生成の経路とテスト用の生成の経路の両方。テストでは board を起動しない形にする)。
- `on_exit` で `retire()`。毎フレーム通知を受け取ってログに残す (表示は P2c-2)。
- **ホットキーの設定の送信**: `Settings` の確定 (起動時の読み込み、環境設定の OK = `apply_preferences_dialog`、設定の取り込み、MCP の設定変更) のたびに、付箋ボードのホットキーの設定を `send` で送る。これらが同じ反映の経路を通るかをコードで確かめ、通るならその 1 か所で送る。通らないなら経路ごとに送らず、報告する。
  設定がすべて「なし」で board が未起動なら、送るだけで board を起動しない (§9.3)。
- トレイの項目・UI は P2c-2。

## 守ること

- **付箋の窓・描画・ドロップ・貼り付けは作らない** (P2b)。`KeyAction`・メニュー・ダイアログ・トレイの項目も作らない (P2c-2)。
- `src/ref_board/mod.rs` の `#![allow(dead_code)]` は、まだ呼び出し元の無い部品があるので残してよい。ただし今回つないだ部品のために増やさない。
- 状態の決定は reducer に集める (P1b の 2〜4 回目のレビューの教訓: 表示状態を 2 か所で決めない)。board 側で reducer の判断を上書きする分岐を足さない。reducer に足りない遷移があれば、reducer に足してテストを書く。
- まれな失敗 (DB の書き込み失敗・panic) は既定の割り切り (ログ + 通知、再試行や多段の回復を作らない)。
- UI スレッドで DB・画像の符号化・`join` をしない。`try_lock` → sleep の再試行ループを書かない。
- **cargo のビルド・テストは実行しない**。`cargo fmt` (引数なし) だけは実行してよい。コミットはしない。
- 自分で受けていないレビューの結果 (「独立レビュー ACCEPT」など) を文書に書かない。
- 指示と食い違う前提をコードで見つけたら、推測で進めずに止めて報告する。

## テスト (追加する。実行は設計担当)

1. service: 未起動で `send` すると起動が始まり、起動前に送ったコマンドが失われない。`retire` の後の `send` は受け付けない。panic の後は「使えない」になる。
2. board の効果の実行: 記録する `ItemWindowHost` と、実際の store worker (一時ファイルの DB) で、表示 → 切り替え → 隠すの流れが store に正しく保存され、窓の効果が期待どおりの順に出る。古い ticket の読み込みの応答が捨てられる。
3. ホットキー: 差し替えた登録で、設定のたびに古い登録が全部外れてから新しい設定が登録される。失敗が snapshot と通知に出る。すべて「なし」なら何も登録しない。メニュー表示中のメニューのキー・直接のキー・終了が reducer の決まりどおりに処理される (メニューの modal loop は差し替えて試す)。
4. メニューの項目の組み立て (純粋な関数): 表示状態・操作の状態・ボードの数 (0・1・9・10 以上) ごとの項目と &キーと、選んだ項目から `Command` への対応。
5. 準備 worker: 受付順、`CancelPreparation` で処理中と受付済みが置かれない、結果がためられない (1 件ずつ)。`EditRenderer` は差し替えて試してよい。
6. store: 容量を超える追加が符号化の前に断られる (符号化が呼ばれないことを確かめられる形で)。
7. 終了: 受け付け済みの書き込み (ドラッグの確定・画像の追加の直後) が `shutdown_and_join` の後に DB に残る。準備中の要求は置かれない。
8. App: 起動時と環境設定の OK でホットキーの設定が送られる。すべて「なし」なら board を起動しない。

## 完了の報告に書くこと

- 変更・追加したファイル、公開した型と関数 (P2c-2 が使うもの: `ServiceCommand`、`RefBoardSnapshot`、通知の型、素材の型)。
- 設計担当が流すテストの filter (lib の nextest)。Win32 の窓を作るテストがあれば、その名前。
- 指示と食い違った点・判断に迷った点・P2c-2 / P2b への申し送り。
- 設計書 §5.3・§9.3・§10 と `docs/async-architecture.md` (付箋ボードの worker の節) を実装に合わせて更新すること (公開文書 htdocs は変えない)。
