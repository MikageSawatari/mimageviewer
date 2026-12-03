# 実装指示書: §1.975 付箋ボード P2b — 付箋の窓 (契約・描画・入力・ドロップ・貼り付け)

作成: 2026-12-03 / ClaudeCode (設計担当)。実装担当: Codex `gpt-6.1-sol` / high。
ブランチ: `claude/fusen-975-impl`。P2c-1 (`b6714bfec`) と P2c-2 (`5e6d89271` + `780ed48a4`) はどちらも独立レビュー ACCEPT 済み。

第 2 版 (2026-12-03): 第 1 版 (`1043388ea`) への実装前の設計レビュー (Codex `gpt-6.1-sol` / xhigh、REJECT、11 件) を受けて、
入力の所有・再入・生成と破棄・描画状態の共通の契約を **P2b-0** として先に確定する形に改めた。各単位は P2b-0 の契約を使うだけにする。
第 3 版 (2026-12-03): 第 2 回の設計レビュー (REJECT、6 件) を受けて、効果が同期的に生んだ window のイベントの扱い、capture の token を取得ごとに、外部からの取り込みの表示元の照合、z の採番を store に一本化、常に手前の適用の対象、ドロップの許す効果の条件を直した。
第 4 版 (2026-12-03): 第 3 回 (REJECT、3 件) を受けて、配置の保存を窓の変更の後の継続で作る形、前面化を常に store へ送る形、`hWndInsertAfter` の向きを直した。
第 5 版 (2026-12-03): 第 4 回 (ACCEPT WITH CHANGES、1 件) を受けて、切り抜きの確定の継続が `SaveCrop` を出す形にした。

| 単位 | 中身 | 本物の窓 |
| --- | --- | --- |
| **P2b-0** | reducer・driver・store・adapter の契約 (表示中の付箋の情報、入力の意図、capture の token、効果の実行中の保留とメニューの区間、効果の約束、z の割り当て、表示用の素材の要求の流れ、コピーの予約、受付の問い合わせ) | なし (headless でテスト) |
| **P2b-1** | 付箋の窓を出す・閉じる・動かす、DComp + D2D の描画、表示用の素材、モードと常に手前、DPI、付箋ボード側の通知の窓 | あり |
| **P2b-2** | 動かせる状態のマウス・キー、切り抜きの編集の画面、付箋の右クリックメニュー、複製・コピー・前面化の native 側 | あり |
| **P2b-3** | エクスプローラーからのドロップ、付箋での Ctrl+V | あり |

**実装担当には単位を 1 つずつ渡す** (依頼文で指定する)。単位ごとに実装 → ビルド・テスト (設計担当) → 独立レビューを回す。指定されていない単位は作らない。

## 最初に読むもの

1. `CLAUDE.md` と `AGENTS.md` (「バグ修正の一般原則」「設計の簡素化」「まれな失敗は既定で割り切る」「UI スレッドで同期 I/O をしない」「並行処理」、Detached viewer リワーク中のルール)。
2. 設計書 `docs/reference-board-975-plan.md`: §5.2 (特に 5.2-6 の `Gesture` と capture の順序)、§5.3 (部品と所有、起床と panic)、§5.5 (描画とメモリ)、§6.2、§7、§8、§9.1、§9.3 (メニューと手の操作の所有)、§11、§11.1、§14、§14.3 (P2c-1 の申し送り)、§15.1 (スパイクの結果)。
3. P2c-1 の部品: `src/ref_board/board_state.rs` (reducer)、`board_driver.rs` (本番の drive / execute、`open_menu`)、`board_thread.rs` (`ItemWindowHost`・`ScreenSource`・`execute_store_effect`・`prepared`・`MenuMessageFilter`)、`board_native.rs`、`geometry.rs`、`store.rs` / `store_worker.rs`、`prepare_worker.rs`、`service.rs`、`hotkey_runtime.rs`。
4. スパイクの試作 `src/bin/ref_board_probe/` (`render.rs`・`host.rs`・`drop_target.rs`)。**API の手順を確かめるために読むのはよいが、製品のコードから参照・共有しない** (§14.3)。
5. 前例: `src/clipboard_capture/popup.rs` (前面を奪わない native の小窓)、`src/clipboard_capture/data.rs` / `native.rs`、`src/ui_dialogs/context_menu.rs` の `bump_clipboard_seq` / `set_image_to_clipboard` / `copy_image_to_clipboard`。

## 全単位に共通の原則

- **決めるのは reducer だけ**。native 側 (窓・入力・ドロップ・メニュー) は「起きたこと・利用者の意図」を `Command` / `Event` にして渡し、`Effect` を実行するだけ。
  native 側で Gesture・view・z・モード・受付の可否を別に持って判断しない。新しい値の計算 (回転後の view、ホイール後の倍率、ドラッグ後の矩形など) も reducer が自分の状態から行う。
- 同期の返り値が必要な callback (`WM_SETCURSOR`、`IDropTarget::DragEnter` / `DragOver`、`WM_NCHITTEST` を使う場合) は、reducer の**読み取り専用の問い合わせ** (P2b-0 の 8) だけで答え、状態は変えない。
- 窓のサイズの正本は `geometry::window_geometry(size, view, origin, scale)` の 1 つ。native 側で別の式を書かない。
- Win32 の callback (`WndProc`、`IDropTarget`、hook) は本体を `catch_unwind` で包み、panic は既存の利用不能・終了の経路へ渡す。
- ログには Win32 のエラー番号を必ず残し、文字列は UTF-8 で書く (§15.1)。
- まれな失敗 (描画デバイスの作成の失敗・`DXGI_ERROR_DEVICE_REMOVED`・DB の失敗) は割り切る: ログ + 通知。描画デバイスを失ったら、表示のオフ → オンと同じ既存の経路で 1 回だけ作り直し、それも失敗したらそのセッションは付箋を描けないと通知する。再試行の繰り返しは作らない。
- UI スレッド (App) の処理は増やさない (P2b-1 の「メインが見えているか」の 1 値の書き込みを除く)。
- 文言は `python scripts/check_ui_glyphs.py` を通る文字だけ。公開文書 (htdocs) は変えない (P3 でまとめて書く)。
- **cargo のビルド・テスト・check は実行しない**。`cargo fmt` (引数なし) だけ実行してよい。コミットしない。PNG を作らない。製品の exe を起動しない。
- 自分で受けていないレビューの結果を文書に書かない。指示と食い違う前提をコードで見つけたら、推測で埋めずに止めて報告する。
- 実装の記録は設計書の新しい節に書く: §14.5 (P2b-0)、§14.6 (P2b-1)、§14.7 (P2b-2)、§14.8 (P2b-3)。ファイル・公開 API・設計担当が実行するテストの filter・申し送り。

## P2b-0: 契約 (reducer・driver・store・adapter)

本物の窓・GPU・デスクトップの入力に触れない。既存の記録 host・差し替えた `ScreenSource` / `MenuLoop` と、**本番の `Driver::drive` / `execute`** を通すテストで検査する。

### 1. 表示中の付箋の情報を reducer が持つ

- reducer は表示済みのボードの付箋ごとに `ShownItem { id, image_hash, image_size, window: WindowGeometry, placement: Placement, view: ItemView, z }` を持つ
  (読み込み・追加・複製の行から作り、`CloseAllItems` で空にする)。今の窓の矩形 (`window`) と保存する配置 (`placement`) を分ける (§11)。
- store の `LoadItems` の結果に画像の幅・高さを含める (`items` と `images` の JOIN。スキーマは変えない)。
  `AddItem` と `DuplicateItem` の応答も、窓を作るのに必要な行 (配置・view・z・画像の寸法) を返す。
- adapter が持つ「読み込み行は ticket ごと」(§14.3) の仕組みに、追加・複製の行も載せる: reducer が採用したとき (`CreateItemWindow` を出したとき) にだけ host へ渡し、
  メニューで遅延した応答・再投入・不採用 (宛先が表示中でない・ticket が古い) のいずれでも行と関連の資源を確実に解放する。

### 2. 入力は「意図」で渡す

native は値を計算せず、次のような意図を渡す (名前は実装で決めてよい)。reducer が `ShownItem` と `Gesture` から新しい値を求める。

| 意図 | reducer の処理 |
| --- | --- |
| `PointerDown { item, point, button, modifiers, double_click }` | 当たり判定 (geometry の純粋な関数: 辺・角の拡大縮小 / 中の移動 / 切り抜き中の枠の中・辺・外) で `Moving` / `Resizing` / 切り抜きの枠のドラッグを開始し、押した位置・つかんだ辺を `Gesture` に記録する。中ボタンは `ResetActualSize` 相当、ダブルクリックは切り抜き中の確定 |
| `PointerMove { point }` / `PointerUp` | 記録した基準から新しい矩形・切り抜き範囲を求める (`DragTo` / `CropTo` を native が作らない) |
| `Wheel { item, notches, point, ctrl }` | ホイールはカーソル中心の約 10% / ノッチの拡大縮小 (確定として保存)、Ctrl は不透明度 5% 刻み |
| `Key { item, key, modifiers }` (付箋の固定入力) | 矢印・回転・反転・切り抜き・コピー・外す・Enter / Esc を reducer が解釈する (§9.1)。表は P2b-2 で使う |
| `Raise(item)` | 前面化 (下の 6) |
| `ItemMenu { item, point }` | 付箋の右クリックメニュー (下の 4) |
| `Duplicate(item)` / `CopyItem(item)` / メニューの各項目 | 下の 6・7 |

- 連続した操作 (回転を 2 回、不透明度を何ノッチか) は、reducer が自分の最新の view から順に計算するので取りこぼさない。テストで確かめる。
- `DpiChanged { item, suggested, monitor }` も event で渡す。画像の寸法・view は event に載せず、reducer が `ShownItem` から取る (古い payload で上書きしない)。

### 3. capture の token

- **capture を取得するたびに**新しい `CaptureToken` を割り当て、`AcquireCapture { item, token }` で host に渡す。`Moving` / `Resizing` は Gesture が、
  `Cropping` は枠のドラッグ (`drag`) が token を持つ (切り抜きの編集の中で枠のドラッグを何度も行うので、編集全体の 1 つの token にしない)。解放 (`ReleaseCapture`) でその所有を終える。
- host は今持っている capture の token を覚え、`WM_CAPTURECHANGED` を受けたら `Event::CaptureLost { token }` (そのとき覚えていた token) を渡す。
- reducer は、token が今 capture を所有している Gesture / 枠のドラッグの token と一致する `CaptureLost` だけを「予期しない喪失」として扱い、それ以外は捨てる。
  これで「`PointerUp(A)` → `ReleaseCapture` → (FIFO の) `BeginResize(B)` → A の古い `CaptureLost`」の順でも B は取り消されない。
- 本番の driver を通して上の順序と、「同じ切り抜きの編集の中で続けて行った 2 回の枠のドラッグ」(1 回目の遅れた `CaptureLost` が 2 回目を取り消さない) のテストを置く
  (既存の `deferred_replay_preserves_each_capture_transition_boundary` は callback をその場で reducer に渡すので、この保証の代わりにならない)。

### 4. 効果の実行中の保留と、メニューの区間

- driver は、効果を実行している間、window procedure・hook・channel から来た入力を**保留の FIFO** に積み、実行が終わってから受付順に処理する。window procedure が engine・host を再入して借用することはない。
- **効果の実行が同期的に生んだ window のイベントは、その効果の結果として扱う**。`SetWindowPos` の中で届く `WM_DPICHANGED`、`ReleaseCapture` の中で届く `WM_CAPTURECHANGED` など、
  効果の実行中に host が受けた window のイベントは FIFO の末尾ではなく効果の結果の一覧に集め、その効果の実行が終わって借用を放した後、**次の外部入力より先に** reducer に渡す
  (既存の `CollectArrangement` → `prepend_deferred` と同じ形)。これで「`PointerMove` の `SetWindow` で DPI が変わり、待っていた `PointerUp` が古いモニター・倍率で保存する」順序が起きない。
  本番の driver で、Move・Up が待っている間に Move の `SetWindow` が `DpiChanged` を生む順序のテストを置く。
- **配置を保存する窓の変更は、窓を変えた後で保存の値を作る**: 今の `CommitPlacement` と引き寄せ / 集めるは `SetWindow` と古い矩形の `SavePlacement` を同時に出すので、
  `SetWindow` が同期的に DPI の変化を生むと、保存の値が古いまま実行される。これを改め、reducer は `SetWindow` と継続の効果 (例: `CollectPlacement(item)`) だけを出す。
  driver は効果の結果のイベント → 継続の順に reducer へ渡し、継続では driver が今の窓の矩形のモニターを `ScreenSource` で求めて `Command::SaveCurrentPlacement { item, monitor }` にし、
  reducer が `ShownItem` の最終の窓とそのモニターから `SavePlacement` を作る (既存の `CollectArrangement` と同じ形)。
  ドラッグの確定 (`PointerUp`)・矢印・ホイール・中クリック・切り抜きの確定・引き寄せ / 集めるのすべてをこの形に揃える。
  継続は保存の種別を持つ: 配置だけ (`SavePlacement`)、(中クリックは今どおり、配置の継続と不透明度の `SetView` の 2 つ)、切り抜きの確定
  (効果の結果を処理した後の配置と確定した view から、既存の `SaveCrop` → store の `UpdateCrop` で 1 回の書き込み)。
  切り抜きの確定の `SetWindow` が DPI の変化を生んだ場合に、再読み込みで切り抜きの範囲と配置の両方が戻ることをテストする。
  DPI の違うモニターへの矢印の移動・集めるで、最終の窓と保存した配置が一致することを本番の driver でテストする。
- **ネイティブのメニュー (ホットキーのメニューと付箋の右クリックメニュー) は、通常の効果とは別の区間**にする。`OpenMenu(owner)` は driver の共通経路 (Platform) で扱い、
  engine・host の借用をすべて放し、保留を解いた状態で modal loop に入る (その間の入力は通常どおり driver に届き、reducer の `ModalState` がコマンドを `MenuClosed` まで遅延させる。
  メニューのキー・直接のホットキー・終了は既存どおり `EndMenu` してから処理)。今 `OpenMenu(Item)` / `CloseMenu(Item)` が汎用の `host.effect()` に落ちている経路をやめ、両方のメニューを同じ経路にする。
- メニューで選ばれた項目のコマンドは、メニュー中に遅延したイベントを追い越さない順序で処理する (既存のホットキーのメニューの順序に揃え、付箋のメニューも同じにする)。
- **外部からの取り込みは、表示元を付けて reducer が照合する** (待ち列の位置で宛先を保証しようとしない。今は receiver・`Engine::pending`・`ModalState::deferred` に別々の待ち列があるため):
  - ドロップ・貼り付けで作る `Place` は、受け付けた時点に表示していたボードと表示の ticket (`origin: { workspace, ticket }`) を持つ。
    reducer は、`origin` が今の表示済みのボード・ticket と一致するときだけ `AcceptedPlacement` を確定し、違えば置かずに「受け付けられません」を通知する
    (ドロップの途中にボードを切り替えた場合などの、利用者の操作が重なったときの結果)。
  - ドロップの `GetData` (他プロセスの COM 呼び出しの間に message が pump される) の間は、engine・host の借用を持たない。その間に届いた入力は通常どおり処理されてよい (宛先は上の照合で守る)。
  - 貼り付けは、`Key(Ctrl+V)` を reducer が受け付けた時点で要求 ID・`origin`・位置を固定した効果 (例: `ReadClipboard { request, origin, position }`) を出し、
    driver が効果の実行の中でクリップボードを読む (クリップボードの読み取りは message を pump しない)。
  - メニューを開いている間 (`ModalState` が `Open` / `Closing`) と、保留中のコマンドがある間は、§8 の問い合わせが「受け付けない」を返し、ドロップを始めさせない。
- テスト: 効果の実行中に積んだ入力の順序、効果の結果のイベントの扱い、メニュー中の再入 (両方のメニュー)、メニューの選択と遅延イベントの順序、
  ドロップより前に届いていた `Switch` と、`GetData` の途中に届いた `Switch` のそれぞれで、`Place` が元のボードにも別のボードにも置かれず通知されること。

### 5. 効果の約束 (保存と native への適用を分ける)

- 保存の効果と native への適用の効果を別にする。今 `execute_store_effect` が消費して host に届かない `SetTopmost` と `RemoveItem` を分ける:
  - 常に手前: 保存 `SaveTopmost { workspace, topmost }` は指定のボードに行い、native への適用 `ApplyTopmost(bool)` は**そのボードが表示中のときだけ** reducer が出す
    (管理画面は表示中でないボードの設定も変えられる。A を表示中に B の設定を変えても A の窓は変わらないことをテストする)。
  - 外す: `RemoveItem` (store) と `CloseItem(item)` (host。窓を壊し、その画像を使う付箋が無くなれば表示用の素材も解放)。
- `CreateWindows` / `CreateItemWindow` は、作るときのモード (動かせる / 見るだけ) と常に手前を持つ (起動時の復元で `ViewOnly` のボードを出す場合も、窓は最初から見るだけのスタイルで作る)。
- view の変更で窓の大きさが変わる場合 (非正方形の 90 度回転、切り抜きを戻す) は、reducer が geometry から新しい窓を求めて `SetWindow` も出す。回転では左上の位置を保ち、配置の列は保存しない (§11 の既存の規則)。
- 切り抜きの編集は描画の状態を明示する: 開始で `BeginCropPreview { item, crop }`、範囲の変更で `PreviewCrop`、確定・取消で `EndCropPreview { item, view }` (取消は元の view) と `SetWindow`。
  host は `EndCropPreview` で通常の描画へ戻る。
- 付箋を出す効果 (`CreateWindows`・引き寄せ / 集めるの `SetWindow` の後) で、常に手前のボードなら host が `HWND_TOPMOST` を 1 回付け直す (§15.1)。これは host の実装規則として P2b-1 で行う。

### 6. z の割り当て・前面化・複製

- **z の採番は store だけが行う** (store worker の受付順が唯一の順序): 追加・複製・前面化のいずれも、store が transaction の中で「そのボードの最大の z + 1」を割り当てて応答で返す
  (今の `prepared()` は要求 ID を z にしており、再起動後の z 順と整合しない)。
- 前面化 `Raise(item)`: reducer は**常に** `RaiseItem(item)` を store へ出す (reducer の側で「既に一番上」と判断して省かない。応答待ちの前面化と競合するため)。
  store がその時点の確定順で既に一番上なら z を変えずにそのまま返す。reducer は応答 `Raised { item, z }` で `ShownItem` の z を更新し、`ApplyZOrder(item)` を出す。
- host は窓を作るとき・`ApplyZOrder` のとき、その窓を**確定した z 順の位置**に置く。`SetWindowPos` の `hWndInsertAfter` は「置く窓の**直上**に来る窓」なので、
  z が 1 つ上の窓を指定し、一番上なら `HWND_TOPMOST` (常に手前のボード) / `HWND_TOP` (それ以外) を使う (`SWP_NOACTIVATE`)。
  常に手前の付け直し (§15.1) は、z の低い窓から順に `HWND_TOPMOST` をかけて、付け直した後も z 順が保たれるようにする。
- store の応答は受付順に届くので、表示の順と保存の順が一致する。「追加が処理待ちの間に前面化を 2 回」「A の前面化の応答が届く前に B を前面化」(最後にクリックした B が一番上に残る) のテストと、
  記録用の native の層で常に手前の付け直しの後も z 順が保たれることのテストを置く。
- 複製 `Duplicate(item)`: store が複製の行を作り、元の位置から 24 logical px (配置の DPI で換算) ずらし、上の規則で z を割り当てる。応答の行で窓を作る (宛先が表示済みのときだけ)。

### 7. コピーの予約

- `CopyItem(item)` を reducer が受け付けた時点で (切り抜きの編集中・見るだけは拒否。変更停止の間も可。読み取りだけなので)、driver が既存の共通のクリップボードの世代 (`bump_clipboard_seq` を crate 内へ公開して使う) を予約し、
  `{ image_hash, view, seq }` を要求に固定する。store worker が「デコード + 範囲・回転・反転の適用」をした RGBA を作り、短い worker スレッドで `set_image_to_clipboard(img, seq)` を呼ぶ。
- 表示用の素材の世代とは別にする。ボードを切り替えた後に、今の付箋へ読み替えない (固定した画像と view を使う)。後から本体側でコピーした場合は、本体側が勝つ (古い seq の board のコピーは書かない)。

### 8. 読み取り専用の問い合わせ

- `cursor_for(item, point) -> CursorKind` (辺・角・中・切り抜きの各部) と `accepts_external_input(kind) -> Option<Origin>` (表示済み・動かせる・Idle・変更可能・メニューが開いていない・保留中のコマンドが無いときに、今の表示元を返す) を reducer に置く。
  effect の実行中で借用できない場合は「矢印 / 受け付けない」を返す。これらは状態を変えず、最終の受付は通常のコマンドで reducer が決める。

### 9. 表示用の素材の要求の流れ

- 表示用のデコードは **未回収を 1 件まで**にする。表示に必要で未読み込みのハッシュは小さな待ち行列 (ハッシュだけ) に持ち、応答を受け取ってから次を store worker へ送る (大きな RGBA が回収待ちで積み上がらない)。
- 表示用のデコードは専用の応答経路にし、`{ 表示の世代, hash }` を照合する。世代が違う・その画像を使う付箋がもう無い応答は捨てる。
  `CloseAllItems` で世代を進め、待ち行列を空にする。
- **壊れた BLOB・デコードの失敗は、その画像の「画像を読めません」表示に限る** (今の `Engine::reply` の読み取り応答に流すと、デコードの失敗で付箋ボード全体が止まるので、その経路を通さない)。
- 長辺が描画デバイスの上限 (`GetMaximumBitmapSize`) と 8192 の小さい方を超える場合の縮小は store worker で行う (要求に長辺の上限を渡す)。
- 合計の上限: 追加時の検査と**同じ定数**を使う (今 `src/ui_dialogs/ref_board.rs` にある `DISPLAY_BUDGET_BYTES` を `src/ref_board/` へ移し、App と board の両方が使う)。
  z 順の下から同じ画像を 1 回だけ数え、上限に収まる分だけ読み込み、残りの付箋は「画像が多すぎます」(デコードしない)。純粋な関数にする。

### 10. P2b-0 のテスト (追加する。実行は設計担当)

上の各項に書いたもののほか:
意図から求める値 (ドラッグ・リサイズの縦横比・ホイールの中心・連続した回転と不透明度・矢印)、当たり判定の境界 (DPI 換算)、`SetView` での `SetWindow` (非正方形の回転・切り抜きを戻す)、
切り抜きの preview の開始・確定・取消の効果の並び、`CloseItem` / `ApplyTopmost` / 生成時のモードと常に手前、z の割り当て (追加・複製・前面化がすべて store の採番、追加の処理待ち中の前面化、再読み込み後の順序)、複製のずらし、
追加・複製の行の寿命 (遅延・再投入・不採用で解放)、表示用のデコードの未回収 1 件・世代・使われなくなった画像・失敗の画像単位の扱い・上限、コピーの seq の予約時点と後続の本体コピーに負けること。

## P2b-1: 付箋の窓と描画

### 1. 窓

- `ItemWindowHost` の Windows の実装 (例: `src/ref_board/item_host.rs`、描画は `item_render.rs`) を作り、`board_native.rs` の空の host と置き換える。headless / テストの経路は今の空の host・記録 host のまま。
- 付箋は owner なしの `WS_POPUP`、`WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP`、ボードが常に手前なら `WS_EX_TOPMOST`。見るだけでは `WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE` を足す (§8、スパイク S1 で付け外しの往復を確認済み)。
- 効果の実行: `CreateWindows` / `CreateItemWindow` (z 順に下から、`SW_SHOWNOACTIVATE`、生成時のモード・常に手前、常に手前なら `HWND_TOPMOST` を 1 回)、`CloseAllItems` (窓と表示用の素材をすべて解放)、`CloseItem`、
  `SetWindow` (`SWP_NOACTIVATE | SWP_NOZORDER` と描画面の大きさ・再描画。引き寄せ・集めるの後は常に手前を 1 回付け直す)、`ApplyMode` (拡張スタイルの付け外しと `SWP_FRAMECHANGED`)、`ApplyTopmost`、`ApplyZOrder`、
  `ApplyView` / 切り抜きの preview の各効果 (再描画)。
- `current_windows`: host が最後に適用した矩形と倍率を z 順で返す。
- `WM_DPICHANGED`: `Event::DpiChanged` を driver へ渡す (P2b-0 の 4 の保留の FIFO を通る。推奨矩形の適用は reducer の `SetWindow`)。
- `WM_SETCURSOR` は P2b-0 の 8 の問い合わせで答える (P2b-1 では矢印だけでもよい。P2b-2 で使う)。

### 2. 描画 (§5.5 (b) DirectComposition + Direct2D)

- 描画デバイス (D3D11 → DXGI → D2D device / device context、DComp device) は board スレッドで、付箋を初めて出すときに作る (§5.3)。以後は付箋が無くなっても持ち続ける。
- 付箋ごとに DComp の target・visual・surface を持つ。表示用の素材の crop を回転・反転して窓の大きさへ拡大縮小し、不透明度を掛ける。補間は D2D の高品質な補間 (実装時に選んで記録)。
- 切り抜きの preview: 元画像の全体を表示し、範囲の外を暗くして枠を描く (§7)。見た目は P2b-1 では最小限 (P2b-2 で操作と一緒に整える)。
- 素材の状態ごとの表示: 読み込み中 (薄い灰色)、「画像を読めません」、「画像が多すぎます」。文字は DirectWrite (`windows` crate の feature が足りなければ Cargo.toml に足す)。
- 表示用の素材はハッシュごとに 1 つの D2D ビットマップを共有する。要求・世代・上限は P2b-0 の 9 に従う。

### 3. 付箋ボード側の通知の窓

- 前面を奪わない native の小窓を 1 つ持つ (`WS_POPUP | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TRANSPARENT`、`SW_SHOWNOACTIVATE`)。新しい通知は前の通知を置き換え、数秒で消える (`SetTimer`)。
  描画は GDI でも D2D でもよい (前例は `clipboard_capture/popup.rs`)。暗い背景・明るい文字の固定でよい。
- 出す通知:
  1. **画面外の付箋** (`OffscreenItems { count }`、§11.1): マウスのあるモニターに「画面外に付箋が N 枚あります。付箋ボードのメニュー (<メニューのキー>) から引き寄せられます」。
     メニューのキーは board が持つホットキーの登録状態から取る (「なし」・登録失敗のときは「ツールの付箋ボード」から、と書く)。
  2. **「見るだけ」にした直後** (§8): 表示中の付箋の 1 つの近く (無ければマウスのモニター) に「見るだけにしました。戻すには <メニューのキー> または <直接のキー>」。
     ホットキーが未割り当て・登録失敗ならトレイ・メインのツールメニューからの戻し方と、環境設定の「付箋ボード」でキーを設定できることを書く。
  3. **それ以外の利用者向けの通知** (容量の超過・宛先が無い・受け付けられない・作成の失敗・ホットキーの登録失敗・使えない・変更停止・準備の失敗・配置の失敗・メニューの失敗):
     **メインが見えていないときだけ**ここにも出す。App への送信は今どおり行い、App はメインが見えていればトースト、見えていなければログだけ (今の `poll_ref_board_notifications` の動作のまま)。
- 「メインが見えているか」: App は `poll_ref_board_notifications` で求めている `visible` の値を、`RefBoardService` の 1 つの `AtomicBool` に毎フレーム書く (書き手は App だけ、読み手は board だけ)。
  値は最新とは限らない (トレイに隠した直後のフレームなど) が、まれに両方に出る・どちらにも出ない (ログには残る) 程度なので割り切る。
- **通知の文言の持ち主は 1 つにする**: `src/ui_dialogs/ref_board.rs` の `notification_text` の文言を `src/ref_board/` (例: `RefBoardNotification::message()`) へ移し、App のトーストと board の通知の窓の両方がそれを使う。

### 4. P2b-1 のテスト

native の薄い層の外に純粋な部分を切り出して検査する: 効果から native の操作の列への対応 (記録用の窓の層で: 生成時のスタイル・常に手前の付け直しの時点・`CloseItem` で最後の参照の素材の解放)、
通知の振り分け (メインが見えている / いない、画面外と見るだけは常に通知の窓)、通知の文言の単一の持ち主、画面外の通知のキーの名前 (メニューのキーがある / なし / 登録失敗)。

## P2b-2: 動かせる状態の入力・切り抜き・右クリックメニュー (native 側)

P2b-0 の意図・問い合わせ・メニューの区間を使う。reducer の新しい判断は原則として P2b-0 で済ませ、足りなければ止めて報告する。

- マウス: `WM_LBUTTONDOWN` / `WM_MOUSEMOVE` / `WM_LBUTTONUP` / `WM_MBUTTONDOWN` / `WM_LBUTTONDBLCLK` (窓のクラスに `CS_DBLCLKS`) / `WM_MOUSEWHEEL` を意図にする。
  左クリックで `Raise`。辺・角の上ではサイズ変更のカーソル (`WM_SETCURSOR` を P2b-0 の `cursor_for` で。窓の標準の見た目)。透明な部分も付箋の入力 (§15.1)。
- キー (§9.1、動かせる状態だけ): 矢印 / Shift+矢印、1 / 2 (左右 90 度)、3 / 4 (左右反転 / 上下反転)、C (切り抜き)、Ctrl+C (コピー)、Delete (外す。確認なし)、切り抜き中の Enter / Esc。Ctrl+V は P2b-3。
  付箋の中の操作は付箋ボード専用の固定入力で、`KeyAction` に入れない (§9.1)。**`docs/keymap-spec.md` の「固定入力 / KeyAction 対象外の整理」に、付箋の固定入力とその理由を記録する**。
- 切り抜きの編集の画面 (§7): 範囲の外を暗くし、枠と辺・角のつまみを描く。全体が作業領域からはみ出す場合に一時的に縮める表示は reducer の矩形に従う (この一時的な矩形は保存しない)。
- 付箋の右クリックメニュー: 切り抜く・切り抜きを戻す・左へ回転・右へ回転・左右反転・上下反転・不透明度 (100 / 75 / 50 / 25%)・複製・コピー・外す・常に手前 (ボードの属性)・見るだけにする・ボードの切り替え (一覧)・付箋ボードを隠す。
  `ItemMenu` → reducer の `OpenMenu(Item)` → P2b-0 の 4 の共通経路で `TrackPopupMenu` と `MenuMessageFilter` を対で使う (§15.1 S3)。項目の一覧は reducer の状態から純粋な関数で作る。
- テスト: 窓のメッセージから意図への対応 (純粋な関数で)、付箋メニューの項目と表示条件と `Command` の対応、メニュー中の再入 (本番の driver)、コピーの画素 (範囲・回転・反転の適用。store worker 側)。

## P2b-3: ドロップと貼り付け (§6.2)

- **ドロップ**: 付箋の窓ごとに `RegisterDragDrop` (board スレッドは STA、`OleInitialize` 済み)。`IDataObject` は board スレッドの外へ出さない。
  - `DragEnter` / `DragOver` / `Drop`: `accepts_external_input(Drop)` (P2b-0 の 8) が表示元を返し、`CF_HDROP` があり、**送り手が許す効果 (`*pdwEffect`) に `DROPEFFECT_COPY` が含まれる**ときだけ `DROPEFFECT_COPY`、それ以外は `DROPEFFECT_NONE`。
    見るだけの間は窓がクリック透過なので、ドロップは下のアプリへ届く (§15.1 S4、これで正しい)。
  - `Drop`: engine・host の借用を持たずに `GetData` でパスを取り出し、画像ファイルごとに `Command::Place` (`PlaceSource::Drop`、`PlacePosition::Drop { point, monitor }`、`Drop` の入口で取った表示元 `origin`) を送る。最終の受付は reducer の照合 (P2b-0 の 4)。
    複数のファイルは少しずつずらす。フォルダ・ZIP・PDF・動画・非対応のファイルは置かず、理由を通知する (1 回のドロップで 1 回)。
  - **デコードは準備 worker で行う**。設計書 §6.2 は「store worker が読む」と書いていたが、`PlacementMaterial` を受ける準備 worker が FIFO・世代の取消・store への受け渡しの ACK を既に持つので、
    そこへ「ファイル」の素材を足す (store worker は保存する画像の符号化・復号と DB の読み書きを担当するまま)。デコーダは既存のクリップボードへのコピーと同じ `image_decode::decode` (RAW は準備 worker の RAW の文脈)。
    設計書 §6.2 をこの判断に合わせて直す。
- **貼り付け** (付箋で Ctrl+V): P2b-0 の 4 の `ReadClipboard` 効果の実行の中で、再試行しない有界の読み取り (クリップボードを 1 回だけ開き、PNG / DIBV5 / DIB のバイト列を上限つきで読む) を行う。
  既存の `clipboard_capture::native::read_manual` は worker 用の sleep の再試行を含むので board スレッドでは使わない。読み取りの部分を共有できるよう小さな関数に切り出す。
  バイト列を「クリップボード」の素材として準備 worker へ渡し、RGBA を返す内部の helper で復号する (`clipboard_capture::data::decode_image` は PNG を持つ `CapturedImage` を返すので、
  その内側の形式の優先順・サイズの上限・監視の除外の規則を保ったまま RGBA を返す helper を切り出し、既存の取り込み用の wrapper はそれを使う形にする)。開けなかった・画像が無いときは通知する。
  置く位置はマウスの位置 (`PlacePosition::Drop` と同じ意味)。切り抜き中・見るだけ・変更停止では reducer が拒否する。
- **置く位置を作業領域に収める**: 今の `prepared()` はドロップの位置へ左上を無条件に置くので、画面の右下・複数ファイルのずらしで作業領域からはみ出す。
  保存後の寸法と倍率から求めた窓全体を、ずらしの後で対象のモニターの作業領域に収める純粋な関数を足す (§11.1 の「受付時のモニターの作業領域の中に置く」)。
- `PlacementMaterial` に「ファイル」「クリップボード」を足す形 (enum にする等) は実装で決め、既存の一覧・全画面からの素材の経路と取消・ACK を変えない。
- ブラウザからの URL のドロップは扱わない (§6.2)。
- テスト: 受け入れの判定 (拡張子・フォルダ・ZIP/PDF/動画の除外と通知の回数、送り手が COPY を許さない場合)、表示元の照合 (P2b-0 のテストを本物の素材で)、複数ファイルのずらしと作業領域への収め、
  準備 worker の新しい素材 (差し替えたデコーダで、取消・ACK・受付順が既存の素材と同じ)、貼り付けの PNG / DIB の復号 helper の共有と既存の取り込みの挙動が変わらないこと。

## 実機確認 (P2b-3 の後、設計担当が利用者に頼む)

利用者のローカルの画面で通常の検証用ビルド (`build-dev.ps1`) を使う。配置・ドラッグの追従 (§15.1 の申し送り。引っかかる場合は perf で原因を分ける)・拡大縮小・回転・切り抜き・見るだけの往復・
常に手前・ボードの切り替え・再起動後の復元・画面外の通知と引き寄せ・DPI の違うモニター (あれば)・ドロップ・貼り付け・コピー。

## 完了の報告に書くこと

- 実装した単位、変更・追加したファイル、設計担当が実行するテストの filter、`Cargo.toml` の feature の追加の有無。
- 設計書に書いた節 (§14.5〜§14.8) と §6.2 の修正。
- 指示と食い違った点・判断に迷った点・次の単位への申し送り。
