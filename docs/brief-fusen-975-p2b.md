# 実装指示書: §1.975 付箋ボード P2b — 付箋の窓 (描画・入力・ドロップ・貼り付け)

作成: 2026-12-03 / ClaudeCode (設計担当)。実装担当: Codex `gpt-6.1-sol` / high。
ブランチ: `claude/fusen-975-impl`。P2c-1 (`b6714bfec`) と P2c-2 (`5e6d89271` + `780ed48a4`) はどちらも独立レビュー ACCEPT 済み。

P2b は大きいので 3 つの単位に分け、**単位ごとに実装 → ビルド・テスト (設計担当) → 独立レビュー**を回す。

| 単位 | 中身 |
| --- | --- |
| **P2b-1** | 付箋の窓を出す・閉じる・動かす (効果の実行)、DComp + D2D の描画、表示用の素材の読み込みと共有、モード (動かせる / 見るだけ) と常に手前、DPI、`current_windows`、付箋ボード側の通知の窓 |
| **P2b-2** | 動かせる状態の入力 (マウス・キー)、切り抜きの編集の画面、付箋の右クリックメニュー、複製・コピー・前面化 |
| **P2b-3** | エクスプローラーからのドロップ、付箋での Ctrl+V |

この文書は 3 単位の設計をまとめて書く。**実装担当には単位を 1 つずつ渡す** (どの単位を実装するかは依頼文で指定する)。指定されていない単位は作らない。

## 最初に読むもの

1. `CLAUDE.md` と `AGENTS.md` (「バグ修正の一般原則」「設計の簡素化」「まれな失敗は既定で割り切る」「UI スレッドで同期 I/O をしない」「並行処理」、Detached viewer リワーク中のルール)。
2. 設計書 `docs/reference-board-975-plan.md`: §5.2 (状態の組み合わせを減らす手。特に 5.2-6 の `Gesture` と capture の順序)、§5.3 (部品と所有、起床と panic の契約)、§5.5 (描画とメモリ)、§6.2、§7、§8、§9.1、§9.3 (メニューと手の操作の所有)、§11、§11.1、§14、§14.3 (P2c-1 の申し送り)、§15.1 (スパイクの結果と判断)。
3. P2c-1 の部品: `src/ref_board/board_thread.rs` (`ItemWindowHost`、`ScreenSource`、`OffscreenNotices`、`MenuMessageFilter`)、`board_driver.rs` (本番の drive / execute)、`board_native.rs` (制御窓・メニュー窓・STA・Per-Monitor V2・callback の panic 境界)、`board_state.rs` (reducer の `Command` / `Event` / `Effect` / `Gesture`)、`geometry.rs`、`store_worker.rs` / `store.rs`、`prepare_worker.rs`、`service.rs`。
4. スパイクの試作 `src/bin/ref_board_probe/` (`render.rs` の DComp + D2D の手順、`host.rs` の拡張スタイルの付け外し、`drop_target.rs`)。**読んで API の手順を確かめるのはよいが、製品のコードから参照・共有しない** (製品の実装は `src/ref_board/` に書く。§14.3)。
5. 前例: `src/clipboard_capture/popup.rs` (前面を奪わない native の小窓)、`src/clipboard_capture/data.rs` (`decode_image` / `decode_capture_dib`)、`src/clipboard_capture/native.rs` (クリップボードの読み取り)、`src/ui_dialogs/context_menu.rs` の `copy_image_to_clipboard` / `set_image_to_clipboard` (クリップボードへの書き込みと世代)。

## 全単位に共通の原則

- **決めるのは reducer だけ**。窓・入力・ドロップの native 側は「起きたこと」を `Command` / `Event` にして driver へ渡し、`Effect` を実行するだけにする。
  native 側で状態 (Gesture・モード・切り抜き中か等) を別に持って判断しない。受け付けるかの判断は reducer の共通入口 (変更停止の判定を含む) を通す。
- **window procedure から engine を再入して借用しない**。driver が効果を実行している最中 (`SetWindowPos` などで同期的に届くメッセージ) に生じた入力は、
  board スレッドの 1 本の FIFO に積み、今の実行が終わってから driver が順に処理する。既存のメニューの遅延 (`DispatchDeferred`) と同じ考え方で、
  入口を 1 つにする。`WM_DPICHANGED` もこの FIFO を通す (推奨矩形の適用は reducer の `SetWindow` で行う。窓のハンドラ内で直接 `SetWindowPos` しない)。
- 窓のサイズの正本は 1 つ: `geometry::window_geometry(size, view, origin, scale)`。native 側で別の式を書かない。
- Win32 の callback (`WndProc`、`IDropTarget`、hook) は既存と同じく本体を `catch_unwind` で包み、panic は既存の利用不能・終了の経路へ渡す。
- ログには Win32 のエラー番号を必ず残し、文字列は UTF-8 で書く (§15.1)。
- まれな失敗 (デバイスの作成・再作成の失敗、`DXGI_ERROR_DEVICE_REMOVED` 等) は割り切る: ログ + 通知。
  描画デバイスを失ったら、表示中の付箋を閉じて作り直す (表示のオフ → オンと同じ既存の経路) を 1 回だけ試み、それも失敗したらそのセッションは付箋を描けないと通知する。再試行の繰り返しは作らない。
- UI スレッド (App) の処理は増やさない (下の P2b-1 の「メインが見えているか」の 1 値の書き込みを除く)。
- 文言は `python scripts/check_ui_glyphs.py` を通る文字だけ。公開文書 (htdocs) は変えない (P3 でまとめて書く)。
- **cargo のビルド・テスト・check は実行しない**。`cargo fmt` (引数なし) だけ実行してよい。コミットしない。PNG を作らない。製品の exe を起動しない。
- 自分で受けていないレビューの結果を文書に書かない。指示と食い違う前提をコードで見つけたら、推測で埋めずに止めて報告する。
- 実装の記録は設計書の新しい節 §14.5 (P2b-1)、§14.6 (P2b-2)、§14.7 (P2b-3) に書く (ファイル・公開 API・設計担当が実行するテストの filter・申し送り)。

## P2b-1: 付箋の窓と描画

### 1. 窓

- `ItemWindowHost` の Windows の実装 (例: `src/ref_board/item_host.rs`、描画は `item_render.rs`) を作り、`board_native.rs` の空の host と置き換える。
  headless / テストの経路は今の空の host・記録 host のまま。
- 付箋は owner なしの `WS_POPUP`、`WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP`、ボードが「常に手前」なら `WS_EX_TOPMOST`。
  見るだけの間は `WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE` を足す (§8、スパイク S1 で付け外しの往復を確認済み)。
- 効果の実行:
  - `CreateWindows` / `CreateItemWindow`: 行の z 順 (store の `ORDER BY z,id`) に下から作り、`SW_SHOWNOACTIVATE` で出す。
    作った直後、ボードが「常に手前」なら `SetWindowPos(HWND_TOPMOST, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)` を 1 回かける (§15.1。再試行・定期的な出し直しはしない)。
  - `CloseAllItems`: すべての付箋の窓・DComp の対象・visual を壊し、**表示用の素材 (D2D のビットマップ) もすべて解放する** (§5.5「表示中のボードの分だけ持つ」)。
  - `SetWindow`: `SetWindowPos(..., SWP_NOACTIVATE | SWP_NOZORDER)` と、描画面の大きさの変更・再描画。引き寄せ・集める (§11.1) の後も、「常に手前」なら上と同じ `HWND_TOPMOST` を 1 回かける。
  - `ApplyMode`: 全付箋の拡張スタイルの付け外し (`SetWindowPos(SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE)`)。
  - `SetTopmost`: 表示中の付箋の `HWND_TOPMOST` / `HWND_NOTOPMOST` (`SWP_NOACTIVATE`)。
  - `ApplyView` / `PreviewCrop` / `RebaseDrag`: 再描画 (窓の大きさが変わる場合は reducer が別に出す `SetWindow` に従う。出ていないなら reducer の側を確かめて報告する)。
- `current_windows`: host が最後に適用した矩形と倍率を、安定した順 (z 順) で返す。
- `WM_DPICHANGED`: `Event::DpiChanged { item, size, view, suggested, monitor }` を FIFO 経由で reducer へ渡す (§11 の DPI の規則は reducer が持つ)。
- 窓のサイズに画像の寸法が要る。**store の `LoadItems` の結果に画像の幅・高さを含める** (`items` と `images` の JOIN。スキーマは変えない。`ItemRow` に `image_size` を足すか、読み込み結果の型を分ける)。
  追加 (`Added`) と複製の応答でも、窓を作るのに必要な行 (配置・view・z・画像の寸法) を adapter が受け取れるようにする。
  adapter は既存の「読み込み行は ticket ごとに adapter が持つ」(§14.3) と同じ形で、reducer が `CreateItemWindow` を出したときにだけ host へ渡す。

### 2. 描画 (§5.5 (b) DirectComposition + Direct2D)

- 描画デバイス (D3D11 → DXGI → D2D device / device context、DComp device) は board スレッドで、**付箋を初めて出すときに作る** (§5.3)。以後は付箋が無くなっても持ち続けてよい (再作成の組み合わせを作らない)。
- 付箋ごとに DComp の target・visual・surface を持つ。描画内容: 表示用の素材の「見せている範囲」(crop) を回転・反転して窓の大きさへ拡大縮小し、付箋の不透明度を掛ける。
  補間は縮小・拡大とも D2D の高品質な補間 (`D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC` 等。実装時に選んで記録)。
- 切り抜きの編集中 (`PreviewCrop`): 元画像の全体を表示し、切り抜き範囲の外を暗くして、範囲を枠で示す (§7)。枠の見た目は P2b-1 では最小限 (P2b-2 で操作と一緒に整える)。
- 素材の状態ごとの表示: 読み込み中 (何も描かない、または薄い灰色)、**「画像を読めません」**(BLOB が無い・壊れている。§14 の割り切り。行は消さない)、**「画像が多すぎます」**(下の上限)。文字は DirectWrite で描く (`windows` crate の feature が足りなければ Cargo.toml に足す)。

### 3. 表示用の素材 (§5.5「メモリ」)

- **画像のハッシュごとに 1 つ**の D2D ビットマップを作り、同じ画像の付箋で共有する。
- 読み込み: host は、表示中のボードで必要なハッシュのうち未読み込み・未要求のものだけ、store worker へ `DecodeImage` を送る (ハッシュごとに 1 回)。
  デコードは store worker で行い (board / UI スレッドでデコードしない)、board は受け取った RGBA をビットマップにするだけ。
  長辺が描画デバイスの上限 (`GetMaximumBitmapSize`) と 8192 の小さい方を超える場合の縮小も store worker で行う (`DecodeImage` に長辺の上限を渡す)。
- **表示の世代**: `CloseAllItems` のたびに host の世代を進め、要求に世代を付ける。応答の世代が今のものと違えば捨てる (隠した・切り替えた後に古い画像を作らない)。
  同じ世代でも、そのハッシュを使う付箋がもう無ければ捨てる。
- **合計の上限**: 表示用の素材の合計に上限を置く (追加時の store の検査と**同じ定数**。今は `src/ui_dialogs/ref_board.rs` の `DISPLAY_BUDGET_BYTES` = 2 GiB にあるので、`src/ref_board/` へ移して App と board の両方がそれを使う)。
  既存のボードが上限を超えている場合 (§5.5) は、z 順の下から、同じ画像を 1 回だけ数えて上限に収まる分だけ読み込み、残りの付箋は「画像が多すぎます」を表示する (デコードもしない)。
  判定は純粋な関数にしてテストする。実行時の空きメモリでは変えない。

### 4. 付箋ボード側の通知の窓

- 前面を奪わない native の小窓を 1 つ持つ (`WS_POPUP | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TRANSPARENT`、`SW_SHOWNOACTIVATE`)。
  新しい通知は前の通知を置き換え、数秒で消える (`SetTimer`)。描画は GDI でも D2D でもよい (前例は `clipboard_capture/popup.rs`)。配色は暗い背景・明るい文字の固定でよい。
- 出す通知:
  1. **画面外の付箋** (`OffscreenItems { count }`、§11.1): マウスのあるモニターの作業領域に出す。「画面外に付箋が N 枚あります。付箋ボードのメニュー (<メニューのキー>) から引き寄せられます」。
     メニューのキーは board が持つホットキーの登録状態から取る (メニューのキーが「なし」・登録できていないときは「ツールの付箋ボード」から、と書く)。
  2. **「見るだけ」にした直後** (§8): 付箋の近く (表示中の付箋のうち 1 つの近く、または付箋が無ければマウスのモニター) に「見るだけにしました。戻すには <メニューのキー> または <直接のキー>」。
     ホットキーが未割り当て・登録できていない場合は、トレイ・メインのツールメニューからの戻し方と、環境設定の「付箋ボード」でキーを設定できることを書く。
  3. **それ以外の利用者向けの通知** (容量の超過・宛先が無い・受け付けられない・作成の失敗・ホットキーの登録失敗・使えない・変更停止・準備の失敗・配置の失敗・メニューの失敗): **メインが見えていないときだけ**ここに出す (見えていれば今どおり App のトースト。§9.3)。
- 「メインが見えているか」: App は `poll_ref_board_notifications` で求めている `visible` の値を、`RefBoardService` の 1 つの `AtomicBool` に毎フレーム書く (書き手は App だけ、読み手は board だけ)。
  board は 3 の通知を App へ送るとき (ログと、メインが見えるようになった後のトーストのため、今どおり送る) にこの値を読み、偽なら自分の通知の窓にも出す。
  値は最新とは限らない (トレイに隠した直後のフレームなど) が、まれに「両方に出る / 復帰後にトーストだけ出る」程度なので割り切る。
- **通知の文言の持ち主は 1 つにする**: 今 `src/ui_dialogs/ref_board.rs` の `notification_text` にある文言を `src/ref_board/` (例: `service.rs` の `RefBoardNotification::message()`) へ移し、App のトーストと board の通知の窓の両方がそれを使う。

### 5. P2b-1 のテスト (追加する。実行は設計担当)

本物の窓・GPU・デスクトップの入力を使わないテストにする。native の薄い層の外に純粋な部分を切り出して検査する。

1. 素材の要求: 同じハッシュは 1 回だけ要求、世代の違う応答・使われなくなったハッシュの応答を捨てる、`CloseAllItems` で全解放 (記録用の素材の型で)。
2. 合計の上限: z 順・同じ画像を 1 回だけ数える・上限ちょうど・超えた付箋の印、上限の定数が追加時の検査と同じであること。
3. 再入しない入力: 効果の実行中に積んだ `DpiChanged` 等が、実行の後に受付順で reducer へ届くこと (本番の driver と差し替えた host で)。
4. `LoadItems` の画像の寸法 (store のテスト)、追加・複製の応答から作る窓の行。
5. 通知の振り分け: メインが見えている / いないで、通知の窓に出す / 出さない。画面外と見るだけの通知は常に通知の窓。文言が 1 か所から取られること。
6. 画面外の通知のキーの名前: メニューのキーがある / なし / 登録失敗。

## P2b-2: 動かせる状態の入力・切り抜き・右クリックメニュー

### 1. マウス (§9.1)

- 当たり判定: 辺・角から数 logical px (実装で決めて記録。DPI 換算) は拡大縮小、それ以外は移動。透明な部分も付箋の入力 (§15.1)。
  辺・角の上ではサイズ変更のカーソル (`WM_SETCURSOR`) を出す (窓の標準の見た目)。
- 左ボタンを押す → `BeginMove` / `BeginResize` (reducer が `AcquireCapture` を出す) → 移動中は `DragTo` → 離す → `ReleasePointer` (先に状態を遷移させてから `ReleaseCapture`。§5.2-6)。
  `WM_CAPTURECHANGED` は常に `Event::CaptureLost` として渡し、自分で放した場合に何もしないのは reducer の責任にする。
- 拡大縮小は縦横比を保つ。ホイールはカーソル位置を中心に 1 ノッチ約 10% (ノッチごとに `CommitPlacement`)。Ctrl+ホイールは不透明度 5% 刻み (`SetView`)。中クリックは `ResetActualSize`。
  ホイールの式・リサイズの式は geometry の純粋な関数にしてテストする。
- 左クリックした付箋を前面へ: `Command::Raise(item)` (新設) → reducer が z を決めて `SetZ` の保存と z 順の変更の効果を出す。

### 2. キー (§9.1、動かせる状態だけ)

矢印 / Shift+矢印 (1 / 10 px、`CommitPlacement`)、1 / 2 (左右 90 度)、3 / 4 (左右反転 / 上下反転)、C (切り抜き)、Ctrl+C (コピー)、Delete (外す。確認なし)。
Ctrl+V は P2b-3。付箋の中の操作は付箋ボード専用の固定入力で、`KeyAction` に入れない (§9.1)。**`docs/keymap-spec.md` の「固定入力 / KeyAction 対象外の整理」に、付箋の固定入力とその理由を記録する**。

### 3. 切り抜きの編集 (§7)

- C または右クリックメニューの「切り抜く」→ `BeginCrop`。窓は元画像の全体を同じ倍率で表示 (作業領域からはみ出すなら収まるまで一時的に縮める。この一時的な矩形は保存しない)。
- 枠の中のドラッグで移動、辺・角で大きさ、枠の外のドラッグで新しい範囲 (`BeginCropDrag` / `CropTo` / `ReleasePointer`)。Enter または枠の中のダブルクリックで `ConfirmCrop`、Esc で `CancelGesture`。
- 画面の座標 ↔ 正規化座標 (回転・反転の前の元画像基準) の変換は geometry の純粋な関数にしてテストする (回転 4 通り × 反転の組み合わせ)。
- 確定後、範囲が画面上の同じ位置に残るように置く計算は reducer / geometry の既存のものを使う (無ければ報告)。

### 4. 付箋の右クリックメニュー (§9.1、§9.3)

- 項目: 切り抜く・切り抜きを戻す・左へ回転・右へ回転・左右反転・上下反転・不透明度 (100 / 75 / 50 / 25%)・複製・コピー・外す・常に手前 (ボードの属性)・見るだけにする・ボードの切り替え (一覧)・付箋ボードを隠す。
- `Command::ItemMenu(item)` → reducer の `OpenMenu(Item)` → `TrackPopupMenu` を **`MenuMessageFilter` と対で**使う (メニュー中の付箋ボードのホットキーは `EndMenu` してから処理。§15.1 S3、§14.3)。
  選ばれた項目は通常の `Command` にして、`MenuClosed` の後に reducer へ渡す (既存のホットキーのメニューと同じ順序)。native modal loop は同時に 1 つ (§9.3)。

### 5. 複製・コピー・外す

- 複製: `Command::Duplicate(item)` (新設) → store の `DuplicateItem` → 応答で窓を作る (表示済みの宛先だけ)。複製した付箋は元と完全に重ならないよう、少しずらして置く (ずらし幅は 24 logical px を目安に、store の複製か reducer で決めて記録)。
- コピー (Ctrl+C / メニュー): 見えている範囲 (crop・回転・反転を適用、不透明度は掛けない) の画像をクリップボードへ。
  `Command::CopyItem(item)` (新設、読み取りだけ。切り抜きの編集中は拒否) → store worker で「デコード + 範囲・回転・反転の適用」をした RGBA を作る → 既存の `set_image_to_clipboard` (世代つき) を短い worker スレッドで呼ぶ (既存の `copy_image_to_clipboard` と同じ流儀。board スレッドで大きな DIB を作らない)。
- 外す (Delete / メニュー): 既存の `RemoveItem`。

### 6. P2b-2 のテスト

当たり判定・リサイズ・ホイールの式、画面 ↔ 正規化座標の変換 (回転 × 反転)、`Raise` / `Duplicate` / `CopyItem` の reducer の許可と拒否 (見るだけ・切り抜き中・変更停止。コピーは変更停止でも可)、
付箋メニューの項目と `Command` の対応・メニュー中の再入 (既存の `board_driver_tests` の流儀)、複製のずらし、コピーの画素 (範囲・回転・反転の適用)。

## P2b-3: ドロップと貼り付け (§6.2)

- **ドロップ**: 付箋の窓ごとに `RegisterDragDrop` (board スレッドは STA、`OleInitialize` 済み)。`IDataObject` は board スレッドの外へ出さず、`CF_HDROP` のパスだけを取り出す。
  - `DragEnter` / `DragOver`: 画像ファイル (mIV の通常の画像デコーダが扱う拡張子) が 1 つ以上あれば `DROPEFFECT_COPY`、無ければ `DROPEFFECT_NONE`。
    受け付けるかの最終判断は reducer (見るだけ・切り抜き中・変更停止で拒否)。見るだけの間は窓がクリック透過なのでドロップは下のアプリへ届く (§15.1 S4、これで正しい)。
  - `Drop`: 画像ファイルごとに `Command::Place` (`PlaceSource::Drop`、`PlacePosition::Drop { point, monitor }`)。複数のファイルは少しずつずらして置く。
    フォルダ・ZIP・PDF・動画・非対応のファイルは置かず、理由を通知する (1 回のドロップで 1 回)。
  - **デコードは準備 worker で行う** (設計書 §6.2 は「store worker が読む」と書いていたが、`PlacementMaterial` を受ける準備 worker が既に FIFO・世代の取消・store への受け渡しの ACK を持つので、そこへ「ファイル」の素材を足す。store worker は DB の読み書きだけに保つ)。
    デコーダは既存のクリップボードへのコピーと同じ `image_decode::decode` (RAW は準備 worker の RAW の文脈)。設計書 §6.2 をこの判断に合わせて直す。
- **貼り付け** (付箋で Ctrl+V): board スレッドでクリップボードの画像の形式 (PNG / DIBV5 / DIB) のバイト列を読み (`clipboard_capture/native.rs` の読み取りを board スレッドから使えるか確かめる)、
  バイト列を「クリップボード」の素材として準備 worker へ渡し、`clipboard_capture::data::decode_image` で RGBA にする (DIB の解釈を共有する。§6.2)。置く位置はマウスの位置 (`PlacePosition::Drop` と同じ意味)。
  画像が無ければ通知する。切り抜きの編集中・見るだけ・変更停止では reducer が拒否する。
- `PlacementMaterial` に「ファイル」「クリップボード」を足す形 (enum にする等) は実装で決め、既存の一覧・全画面からの素材の経路と取消・ACK を変えない。
- ブラウザからの URL のドロップは扱わない (§6.2)。

### P2b-3 のテスト

ドロップの受け入れ判定 (拡張子・フォルダ・ZIP/PDF/動画の除外と通知の回数)、reducer の拒否 (見るだけ・切り抜き中・変更停止)、複数ファイルのずらし、
準備 worker の新しい素材 (差し替えたデコーダで、取消・ACK・受付順が既存の素材と同じ)、貼り付けの PNG / DIB の経路 (`decode_image` の共有)。

## 実機確認 (P2b-3 の後、設計担当が利用者に頼む)

利用者のローカルの画面で通常の検証用ビルド (`build-dev.ps1`) を使う。配置・ドラッグの追従 (§15.1 の申し送り。引っかかる場合は perf で原因を分ける)・拡大縮小・回転・切り抜き・見るだけの往復・
常に手前・ボードの切り替え・再起動後の復元・画面外の通知と引き寄せ・DPI の違うモニター (あれば)・ドロップ・貼り付け・コピー。

## 完了の報告に書くこと

- 実装した単位、変更・追加したファイル、設計担当が実行するテストの filter、`Cargo.toml` の feature の追加の有無。
- 設計書に書いた節 (§14.5〜§14.7) と §6.2 の修正。
- 指示と食い違った点・判断に迷った点・次の単位への申し送り。
