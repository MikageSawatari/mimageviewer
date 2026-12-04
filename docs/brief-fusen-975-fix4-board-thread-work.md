# 指示書: 付箋ボード 修正 4 — board スレッドの同期処理を減らし、残りを perf で見えるようにする (§1.975)

設計担当: ClaudeCode Opus 5.5 / high。実装: Codex gpt-6.1-sol / high。独立レビュー: 別の Sol / xhigh。
正本: [reference-board-975-plan.md](reference-board-975-plan.md) §14.12 の「board スレッドの同期処理」表 (1〜10)。
§7 は設計レビュー後に設計担当が書く。**実装は §7 を優先する**。

## 1. 目的

board スレッド (STA、USER32 の付箋窓・通知窓・ヒント窓を持つ) で、利用者の入力処理を止め得る処理を減らす。
残す処理は時間を perf ログで見えるようにする。応答性の改善であって、既知の不具合の修正ではない (時間は測っていない)。

1. **Ctrl+V のクリップボード読み取りを worker へ出す** (表の 1)。今は `Driver` の `Effect::ReadClipboard` で
   `BoardPlatform::read_clipboard` → `clipboard_capture::read_image_once()` を board スレッドで同期に呼ぶ。
   コピー元が遅延描画 (delayed rendering) だと、GetClipboardData がコピー元の応答を待つ。
2. **表示用画素の premultiply を store worker へ出す** (表の 2)。今は `item_render.rs::Device::upload` が
   全画素を `premultiply_bgra` で変換してから CreateBitmap する。CreateBitmap は D2D の device context を持つ board スレッドに残す。
3. **残す処理に perf::event を置く** (表の 3〜10、および 1・2 の新しい worker 側)。

## 2. 変えないこと

- reducer (`BoardState`) が唯一の状態の所有者。貼り付けの受付・取消・終了 (`PasteState`, `Event::PasteFinished`) の規則は変えない。
- `PreparationControl` の `begin_clipboard` / `store_clipboard` / `release_clipboard` / `cancel` が貼り付けの資源を持つ形は変えない
  (`PastePayload::Reading` はすでに「読んでいる途中」を表している)。
- ドロップの OLE 処理 (`IDataObject::GetData`・QueryGetData・ReleaseStgMedium) は board スレッドに残す (OLE の取り決め)。
- 描画 (BeginDraw・EndDraw・DComp Commit)・Device::new・サーフェス作成・窓作成・通知のフォントと DrawText は board スレッドに残す。
- 読み取りの意味 (`read_image_once` の分類: ファイルが画像より先、画像形式が無ければエラー、1 回の bounded open で再試行なし) は変えない。
- ファイル I/O・DB を board スレッドで行わない、worker の完了を board スレッドで待たない、という既存の規則。
- まれな失敗は割り切る (CLAUDE.md)。スレッドの起動失敗・読み取り失敗はログ + 既存の通知 (`PreparationFailed`) + `PasteFinished` で閉じ、再試行・待機を足さない。

## 3. 設計の論点と設計担当の案

### 3.1 どのスレッドで読むか
案: **貼り付け 1 件ごとに短命のスレッドを 1 本起動する** (本体の `ClipboardCapture::manual_capture` の
`clipboard-capture-manual` と同じ形)。reducer が同時に 1 件しか受け付けない (`PasteState::InFlight`) ので、本数は最大 1 本。
スレッドは STA を初期化して (`native::read_manual` が使っている `Sta::new` と同じ扱い) `read_image_once` 相当を 1 回呼ぶ。

`PrepareWorker` の FIFO に載せない理由: FIFO は前のジョブの store ACK を待つことがあり (`fifo_waits_for_store_ack_before_rendering_next_result`)、
ファイルの取り込み中に貼り付けると読み取りが遅れ、その間にクリップボードの中身が変わり得る。

スレッドは join しない (detach)。終了時に遅延描画のコピー元を待って終了が止まらないようにするため。
スレッドが持つのは `PreparationControl` と `RefBoardService` (の enqueue 口) の clone だけ。

### 3.2 結果の戻し方と、遅れた結果が状態を足さないこと
worker 側:
1. 読み取り成功 → `preparation.store_clipboard(id, bytes)`。epoch lock の下で、同じ id が `Reading` のときだけ受け付ける。
   取消・release 後なら `None` が返り、bytes は worker 上で捨てる。
2. `service.enqueue(Input::ClipboardRead { request: PlaceRequest, result })` で board スレッドへ戻す
   (`Input::DropPathsReady` と同じ経路)。`result` は `Ok(PlacementMaterial)` / `Err(String)` / 「受け付けられなかった」。

board スレッド側 (`Driver`):
- reducer の `paste_request()` が `request.id` と一致するときだけ、成功なら今の `place_material(request, material)`、
  失敗なら今と同じログ + `PreparationFailed` 通知 + `PasteFinished`。
- 一致しなければ何もしない (ログ 1 行のみ)。bytes の解放は `release_clipboard` / `cancel` が既に行っているか、
  worker が `store_clipboard` の `None` で捨てている。**遅れた結果で、付箋・通知・資源を足さない**。
- 「受け付けられなかった」(store が None) は、reducer が既に終了しているはず。終了していなければ `PasteFinished` を出す。

### 3.3 platform の境界
`BoardPlatform::read_clipboard` (同期で結果を返す) を、読み取りを**始めるだけ**の口に変える
(例: `start_clipboard_read(request, completion)`)。本番は 3.1 のスレッド、テストの fake は
同じ completion 経路 (`Input::ClipboardRead`) で結果を返す。テストでも同期の近道を作らない。

### 3.4 premultiply の移動
- store worker の `Request::DisplayImage` の処理 (`limit_long_edge` の後) で premultiply 済み BGRA に変換し、
  表示専用の型 (例: `DisplayPixels { hash, width, height, bgra_premultiplied: Vec<u8> }`) で返す。
  `Response::DisplayImage(Option<DisplayPixels>)`。
- `DecodedImage` は他の用途 (`Request::DecodeImage`・コピー) に残し、意味を変えない。
- `Device::upload` は `DisplayPixels` を受け取り、変換せずに CreateBitmap する。寸法・hash の検査は残す。
- 既存の `upload_conversion_premultiplies_alpha_and_swaps_only_color_axes` は変換関数の移動先でのテストにする。

### 3.5 perf::event
カテゴリは `ref_board`。perf が無効なら `perf::is_enabled()` だけで終わり、時刻の取得・文字列の組み立てをしない。

- 回数の少ない処理は 1 回 1 イベント: クリップボード読み取り (worker、ms と結果の種類)、premultiply (store worker、ms と画素数)、
  CreateBitmap、Device::new、窓の作成の束 (CreateWindows 等の合計と窓の数)、ドロップの GetData / QueryGetData / ReleaseStgMedium / パス取り出し、
  通知の show (フォント作成と計測)。
- 毎フレームの処理 (BeginDraw・EndDraw・Commit・サーフェスの作り直し、通知の paint) は、**Driver の 1 回の処理の束ごとに 1 イベント**へ集計する
  (段ごとの回数・合計 ms・最大 ms)。ドラッグ中に毎 Move で行を書かない。
- しきい値で出力を抑えない (抑制条件を調べたい信号に依存させない)。

### 3.6 表の記録
計画書 §14.12 の表 (1〜10) の「扱い」を、実施結果に合わせて書き換える。
残した処理は、残した理由 (OLE の取り決め、窓を持つスレッドでの描画、D2D の device context) を 1 行ずつ残す。
新しい perf の kind 名の一覧を計画書に書く。

## 4. テスト

- reducer + 本番 `Driver` + fake platform で:
  - 貼り付けの成功: `Input::ClipboardRead` が届いてから付箋が 1 枚増える (読み取り開始の時点では増えない)。
  - 遅れた成功: 読み取り中に取消 (ボード切り替え・削除・見るだけ・retire など、既存の `cancel_paste` の入口のどれか) → 結果が届いても付箋・通知が増えず、bytes が残らない (`clipboard_bytes_for_test` が None)。
  - 遅れた失敗: 取消後の `Err` で通知が出ない。
  - 読み取り中の 2 回目の Ctrl+V は今と同じく無視。
  - スレッド起動失敗 (fake で失敗を返す) → 通知 + `PasteFinished`、資源が残らない。
- store worker: `DisplayImage` の応答が premultiply 済みで、透明・半透明・不透明の画素の値が今の `premultiply_bgra` と同じ。
- `Device::upload` が変換しないこと (ソース検査か、変換関数を呼ばないことの検査)。
- perf: 有効時に kind が出ること、無効時に何も組み立てないこと (既存の perf のテスト方式に合わせる)。

## 5. 実装担当への制約

- cargo は `cargo fmt` (引数なし) だけ。check / test / build は設計担当が run-heavy で流す。コミットしない。
- テストで使う型・関数が private でないか、削除・改名されていないか、cfg の条件を grep で確かめる。
- 指示の前提がコードと食い違えば、実装せずに報告する。
- 最終回答: 変更ファイル、各論点への対応、追加テスト名、nextest の filter、計画書の更新箇所。

## 6. 範囲外

- 本体 (App) のクリップボード取り込み (`ClipboardCapture`) の変更。
- ドロップ・描画の worker 化。
- 実機での時間計測 (perf を置くまで)。

## 7. 設計レビュー後の確定事項

Sol の設計レビュー (2026-12-05、xhigh) は ACCEPT WITH CHANGES (P2 4 件、P1 なし)。設計担当がコードで確かめ、4 件とも採用した。
**§3・§4 と食い違う箇所は、ここを優先する。**

1. **読み取りは PrepareWorker と分ける。** 短命スレッドに加え、実際の読み取りを持つ **単一の RAII permit** を設ける
   (P2: `PasteState::InFlight` は取消で Idle に戻るが、実行中の GetClipboardData は止まらないので、本数を限れない)。
   permit は取消では解放せず、読み取りスレッドが終わったときだけ解放する。
   permit が占有中の開始要求は保留しない。既存の失敗通知 (`PreparationFailed`) と `PasteFinished` で閉じる。
   detach は可。終了時も読み取りを join しない。強制停止や、他スレッドからの CloseClipboard はしない。
2. **worker は結果を送るだけ。** `Rc<Driver>`・HWND の所有者・platform を渡さない。返信口は Weak か送信専用の型にし、
   取り消された読み取りが Shared 全体や egui Context を持ち続けないようにする。
3. **STA の前提は今のまま。** worker の中に「STA 初期化 → `read_image_once` を 1 回 → STA 解放」の専用の入口を置く。
   `read_manual` は再試行と sleep を持つので流用しない。ClipboardGuard・GlobalLock の解放は worker の中で終え、返すのは所有済みの bytes だけ。
4. **完了は `Input::ClipboardRead` 1 本にまとめる。** 成功のデータは `PreparationControl` だけが強参照を持ち、キューには既存の Weak material を渡す。
   request・origin・受付位置・通知元を保つ。起動失敗・読み取り失敗・panic も同じ終端経路へ送る。
   native の読み取り中に epoch / admission のロックを持たない。
   **現在性** (P2: retire は資源を失効させてから、ロックの外の callback で PasteFinished を送る。その間 reducer には古い ID が残る):
   完了には既存の generation / 取消 token を付け、Driver でも現在性を確かめる。失効済みなら通知しない。
   さらに最終の `Place` で「Paste の ID がすでに終わっている」場合は、通知せずに先に捨てる。
   今の要求に対する正当な配置拒否 (InputRejected) とは分ける。古い ID の終了処理で新しい要求の資源を解放しない規則は保つ。
5. **見るだけは取消の入口ではない** (P2)。`SetMode(ViewOnly)` が取り消すのは gesture だけ。
   見るだけのまま結果が届けば既存の最終受付で拒否し、Movable に戻っていれば続ける。§4 の取消テストから「見るだけ」を外す。仕様は変えない。
6. **premultiply 専用の型。** 実際の要求名は `Request::DecodeDisplay`。縮小の後に BGRA premultiply し、実寸法・hash・専用 pixels を返す。
   `DecodedImage` / コピー用 RGBA の意味は変えない。新しい型では `width × height × 4` の長さと pitch を検査し、upload は変換せずに CreateBitmap する。
   既存の単一 display 要求・generation・元画像寸法による予算は保つ。
7. **perf は低頻度と固定時間窓の集計に分ける** (P2: 通常は Move ごとの dispatch で drive が終わるので、束ごとでも毎 Move になる。
   通知の WM_PAINT は Driver の外でも走る)。
   - 個別に計測: worker の読み取り、premultiply、bitmap upload、device の生成、窓作成の束、ドロップの各 COM 操作、通知の show。
   - board スレッド共通の **1 秒の固定時間窓** で集計 (段ごとの回数・合計・最大): 描画 (BeginDraw・EndDraw・Commit)、サーフェスの作り直し、通知の paint、
     **ヒント窓のフォント計測と paint** (表に追加)。perf が有効なときだけタイマーで出力し、通常終了時に端数を出す。計測値で出力を抑えない。
     COM / USER32 の呼び出し中は集計用の借用を持たず、戻ってから加算する。
   - perf が無効なら、時計の取得・extras の組み立ての前に終える。
8. **テストは順序を明示して制御する。** fake は completion を保存して任意の時点で返せるようにし、本番 Driver を通す。実入力・sleep・実時間に頼らない。
   §4 に加えて:
   - 取消後も古い読み取りを止めたまま、新しい要求でスレッドが増えない (permit 占有 → 失敗通知 + PasteFinished)。
   - retire で資源が失効し、PasteFinished がまだ処理されていない間に届く失敗で、通知が出ない。
   - 成功の完了 → 切り替え → 最終 Place の順でも、付箋・通知が増えない。
   - 古い成功 / 古い失敗が、新しい ID の bytes や PasteState を消さない。
   - メニュー中の完了、起動失敗、受信先が消えた後の資源の解放。
   - 実 store の応答で半透明の画素が今の変換と同じ値になり、コピー用 RGBA は変わらない。
   - 複数回の drive と Driver 外の paint が同じ集計窓に入り、終了時に端数が出る (時計と出力先は注入して検査する)。
