# §1.975 付箋ボード (旧称: 資料ボード) — 画像をフレームレスの窓でデスクトップに置き、ワークスペースとして保存・切り替える

作成: 2026-12-02 / ClaudeCode (設計担当)。状態: **設計確定 (第 9 版、独立レビュー第 9 回で設計全体 ACCEPT、利用者への質問はすべて回答済み)。実装は P0 から。実装は v5.12.0 より後の版**。
バックログ: [next-release-backlog.md §1.975](next-release-backlog.md)。

この文書は利用者の要望・他アプリの調査・mIV の今の作りを踏まえた設計案である。
**実行時の挙動について、この文書の中に設計担当の観測はない** (製品バイナリは起動していない)。
OS の挙動に関する記述は Microsoft の文書からの推論であり、未確認のものは §15 のスパイクで確かめる。

---

## 1. 要望 (利用者、2026-12-02)

- PureRef のように、画像をフレームレスの窓で、デスクトップの任意の場所 (サブモニターなど) に置きたい。
- 表示する内容はワークスペースとして保存し、切り替えたい。例: ゲーム A とゲーム B を遊ぶとき、それぞれの資料をサブモニターに出す。
- 画像の一部を切り抜いて (crop) 置きたい。必要に応じてワークスペースを切り替えたり、表示をオフにしたりしたい。
- PureRef 以外の似たアプリの機能と操作もよく調べてから設計したい。

## 2. 他アプリの調査 (要約)

2026-12-02 に各アプリの公式サイト・マニュアル・GitHub の README とソース・changelog を Web で読んだ
(ダウンロード・インストールはしていない。どのアプリも実機では確かめていない。下の記述はすべて出典ページの記載)。
調査メモの全文はセッションの共有ノート (`ref-board-975-research-pureref.md` / `ref-board-975-research-alternatives.md`) にある。

### 2.1 3 つの系統

| 系統 | 代表 | 1 つの窓が表すもの |
| --- | --- | --- |
| 画面ピン型 | Snipaste、PixPin、ShareX の Pin to screen、Kuadro | **1 画像 = 枠なしの窓 1 つ**。デスクトップにばらまく |
| キャンバス型 | PureRef、BeeRef、LumaRef | **1 窓 = 広いキャンバス**。その中に画像を並べる |
| 窓の操作ツール | PowerToys (Crop And Lock / Always On Top / Workspaces)、OnTopReplica、DeskPins | 既存の窓を最前面にする・切り抜く・配置を保存する |

利用者の要望 (枠なしの窓をデスクトップの好きな場所に置き、ボードで切り替える) にいちばん近いのは、
画面ピン型の Snipaste と PixPin の「画像グループ」。PureRef はキャンバス型で、ボードに近い仕組みは
「.pur を開き直す」「別の窓で開く」だけだった。

### 2.2 アプリごとの要点

| アプリ | 要点 | 出典 |
| --- | --- | --- |
| PureRef 2.1 | 1 窓 = 1 シーン (.pur)。Overlay mode (Ctrl+Y) で背景なしの浮いた表示。切り抜きは非破壊 (C+ドラッグ、Ctrl+Shift+C で戻す)。回転 Ctrl+ドラッグ、拡大 Ctrl+Alt+ドラッグ、反転 Alt+Shift+H/V。画像ごとの不透明度、グレースケール (Alt+G)、最前面 (Ctrl+Shift+A)、クリック透過 (Ctrl+T)、窓・キャンバス・アイテムのロック。どの操作もシステム全体のホットキーにできるが既定は無し。画像は .pur に埋め込み (既定)、5 分ごとの自動保存。前回のシーンを起動時に開く設定は既定 Off。窓の位置を .pur に持つかは文書に記載なし | [Handbook](https://www.pureref.com/handbook/)、[全ショートカット](https://www.pureref.com/handbook/shortcuts/all-shortcuts/)、[保存と読み込み](https://www.pureref.com/handbook/saveload/)、[設定](https://pureref.com/handbook/settings/)、[changelog](https://pureref.com/changelog.php) |
| Snipaste | 1 画像 = 1 窓。ホイールで拡大、Ctrl+ホイールで不透明度、中クリックで 100% に戻す、1〜4 で回転・反転。**Shift+F3 で全部隠す / 出す (閉じるとは別)**。クリック透過は画像ごとに X、グローバルキーでカーソル下を切り替え、下に何もなければ全部の透過を解除。**画像グループ**を Ctrl+F3 で切り替え、コマンドラインで名前指定の切り替えも可。v2.10.4 から、画面構成の変更で画面外に出た画像を自動では動かさず、トレイの「画面外の画像を戻す」で呼び戻す。異 DPI 画面間の移動・画面の切断でのクラッシュ修正が繰り返し入っている | [Getting Started](https://github.com/Snipaste/feedback/wiki/Getting-Started)、[Command-Line Options](https://github.com/Snipaste/feedback/wiki/Command-Line-Options)、[Changelog](https://github.com/Snipaste/feedback/wiki/Changelog) |
| PixPin | 1 画像 = 1 窓。最前面の切り替え T (最前面でないピンはタスクバーに出る)、ロック L、マウス透過 (透過中は既定で 50% 不透明)、透明部分だけ透過する設定。**ピングループ**: グループごとに表示中のピンと履歴を別に持ち、Ctrl+` を押したまま巡回して離すと確定 (Alt+Tab 方式)。名前と色、削除時に別グループへ移す。起動時に閉じていないピンを復元 (既定 ON、現在のグループだけ)。表示範囲の切り出し (サムネイルモード) と、破壊的な切り抜き (元に戻せない) を分けている | [基本操作](https://pixpin.com/docs/pin/base-use)、[画像ピン](https://pixpin.com/docs/pin/image)、[ピングループ](https://pixpin.com/docs/pin/pin-group) |
| ShareX Pin to screen | 1 画像 = 1 窓。ホイールで拡大、Ctrl+ホイールで不透明度、中クリックで 100%、矢印で 1px / Shift+矢印で 10px、右クリックで閉じる。保存・グループはない。操作の型は Snipaste・PixPin と共通で、事実上の慣習 | [Pin to screen](https://getsharex.com/docs/pin-to-screen) |
| BeeRef (GPL) | キャンバス型。保存ファイル `.bee` は SQLite で、画像を埋め込む。切り抜きは元画像を持ったまま矩形 `[x,y,w,h]` を保存する非破壊方式。位置・重なり順・拡大率・回転・反転・不透明度・グレースケールを画像ごとに保存 | [README](https://github.com/rbreu/beeref)、[items.py](https://github.com/rbreu/beeref/blob/main/beeref/items.py) |
| PowerToys | Crop And Lock: 他の窓の一部を静止画・ライブ表示で別窓にする (保存なし)。Always On Top: 最前面の窓を色付きの枠で示す。Workspaces: 今の窓の配置を名前付きで保存し、ショートカットやコマンドラインから開く | [Crop And Lock](https://learn.microsoft.com/en-us/windows/powertoys/crop-and-lock)、[Always On Top](https://learn.microsoft.com/en-us/windows/powertoys/always-on-top)、[Workspaces](https://learn.microsoft.com/en-us/windows/powertoys/workspaces) |
| Kuadro | 「窓をいくつでも開いて並べ、配置を保存する」形で要望に近いが、公式サイトに接続できず、情報は古い二次情報だけ | [AlternativeTo](https://alternativeto.net/software/kuadro/about) (二次情報) |

### 2.3 設計に取り入れるもの・取り入れないもの

| 取り入れる | 出どころ | この設計での扱い |
| --- | --- | --- |
| 1 画像 = 1 枠なしの窓 | Snipaste・PixPin・ShareX | 付箋 (§3)。キャンバス型は後の段階の候補 |
| ボード (グループ) を切り替えると、今の窓が片付いて別の組が出る | Snipaste・PixPin | `Empty | Hidden(ws) | Shown(ws)` の 1 つの値、切り替えは閉じて作り直す (§5.2) |
| 「全部隠す」は「閉じる」と別の操作 | Snipaste | 表示のオン/オフ。隠してもボードの中身は変わらない |
| 起動時に前回の表示を戻す (現在の組だけ) | PixPin | §10 |
| 非破壊の切り抜き (元画像 + 矩形) | PureRef・BeeRef | §7。PixPin の破壊的な切り抜きは採らない |
| ホイール = 拡大、Ctrl+ホイール = 不透明度、中クリック = 元に戻す、矢印 = 1px / Shift+矢印 = 10px、1〜4 = 回転・反転 | ShareX・Snipaste・PixPin で共通 | 付箋の固定入力 (§9.1) |
| クリック透過を戻す入口を、付箋の外に必ず置く | Snipaste (グローバルキーで全部の透過を解除) | 見るだけの解除の入口 (§8) |
| 画面外に出た窓を勝手に動かさない | Snipaste v2.10.4 | 保存した位置は書き換えず、見えない窓だけ一時的に主モニターへ置く (§11) |
| 名前付きの配置の保存と、外からの呼び出し | PowerToys Workspaces・Snipaste のコマンドライン | 名前付きボード。コマンドラインからの切り替えは後の段階 |

| 取り入れない | 理由 |
| --- | --- |
| 他の窓のライブ表示の切り抜き (PowerToys Crop And Lock、PixPin のウィンドウピン) | 要望は画像の資料。ライブ表示は相手のアプリに依存し、保存もできない (PixPin でも保存対象外) |
| 破壊的な切り抜き (PixPin) | 元に戻せない。資料の範囲を後で広げられない |
| 右クリックで閉じる (ShareX)、ダブルクリックで閉じる (Snipaste) | 右クリックはメニューに使う。誤操作で資料が消えないようにする |
| 付箋ごとのクリック透過・ロック (Snipaste・PixPin・PureRef) | 状態の組み合わせを増やす。付箋ボード全体の「見るだけ」1 つにまとめる (§5.2-2) |

## 3. 用語 (利用者決定 2026-12-02)

| 用語 | 意味 |
| --- | --- |
| 付箋ボード | この機能全体の名前。メニューは「ツール → 付箋ボード」 |
| 付箋 | 1 枚の画像 (またはその切り抜き) を表示する、フレームレスの窓 1 つ。一覧・全画面の「付箋にする」で作る |
| ボード | 名前の付いた付箋の集まり (他アプリの「グループ」「ワークスペース」に当たる)。付箋の位置・大きさ・切り抜き・回転・不透明度を含む。「ボードを切り替え」で入れ替える |
| 表示中のボード | 今デスクトップに出ているボード。**同時に出すのは 1 つだけ** (§5.2) |
| 動かせる / 見るだけ | 付箋ボード全体の操作の状態。「動かせる」は移動・切り抜きができる。「見るだけ」はクリックが下の窓へ通り抜け、付箋は操作を受けず前面にもならない (§8) |

内部の識別子 (`ref_board.db`、`RefBoardService`、`workspace_id` など) は文書の第 4 版までの名前のまま残してよい。実装の P0 で揃えるかを決める。

## 4. 機能の範囲 (段階)

### 段階 B1 (最初に出す範囲)

- 付箋: フレームレス・常に手前 (ボードごとの設定)・移動・拡大縮小・回転 (90 度単位)・反転・不透明度・切り抜き (非破壊)・複製・ボードから外す。
- 取り込み: mIV の一覧・全画面から「付箋にする」(既存の「編集を反映した画像をコピー」と同じ画像)、付箋へのファイルのドロップ、付箋での Ctrl+V。
- ボード: 作成・名前の変更・削除・切り替え・表示のオン/オフ・「動かせる」/「見るだけ」の切り替え。
  入口はメインの「ツール」メニューの「付箋ボード」と、付箋の右クリックメニュー。
- OS 全体のホットキー: 付箋ボードのメニューを出すキー (既定で割り当て) と、各操作を直接実行するキー (既定なし) (§9.3)。
- 保存: 操作の確定ごとに自動保存。次回起動時に前回の表示状態を常に戻す。

### 段階 B2 以降 (候補。B1 の利用を見て決める)

| 候補 | 出どころ |
| --- | --- |
| ボードを Alt+Tab 方式で巡回して切り替える | PixPin |
| 全画面の表示から範囲を選んで、その部分だけを置く | (mIV 独自) |
| 画面の範囲を取り込んで置く | Snipaste・PixPin・ShareX |
| グレースケール表示、色の取得 | PureRef・BeeRef・PixPin |
| 付箋から「mIV で元の画像を開く」 | (mIV 独自) |
| 小さく畳む表示、複数の付箋をまとめて操作・整列 | Snipaste・ShareX・BeeRef |
| コマンドラインからボードを切り替える | Snipaste・PowerToys Workspaces |
| 1 つの窓の中に複数の画像を並べるキャンバス型の窓 | PureRef・BeeRef |
| MCP から一覧・切り替え・画像を置く | (mIV 独自) |

## 5. 全体の構造

### 5.1 窓の作り方の選択

| 案 | 内容 | 判断 |
| --- | --- | --- |
| A. egui の viewport | App が付箋ごとに `ViewportBuilder` を登録する | **採らない**。複数ウィンドウの仕組みはリワーク中で凍結ルールがある ([detached-rework-plan.md §2](detached-rework-plan.md#2-憲法-全ステージ共通の不変条件禁止事項-️-最重要))。付箋は ViewerContext と無関係なのに、viewport の登録・HWND の対応・入力の所有を detached と共有することになる。付箋の描画・入力を App の pass (メインがトレイに隠れている間は、要求済みの repaint を scheduler が間隔を空けて消化する特殊な経路。`src/tray.rs` 冒頭) に結び付ける理由もない |
| **B. 専用スレッドが所有するネイティブ窓 (同じプロセス内)** | 付箋は App の描画ループから独立した USER32 スレッドが作り・動かし・壊す。App とはチャネルだけでつながる | **採る**。クリップボード取り込みの小窓 (`src/clipboard_capture/popup.rs`、[clipboard-capture-plan.md §6](clipboard-capture-plan.md#6-右下の小窓) の「egui の viewport にはしない」) が同じ形の前例。デコーダ・補正結果の合成など本体の機能をそのまま使える。動画 pump (`src/video/native_window_pump.rs`) の HWND 所有と描画の分離・状態機械は付箋には不要で、持ち込まない |
| C. 別プロセス | `mimageviewer-core.exe` を別モードで起動し、付箋だけを持つ | B1 では採らない。mIV を終了しても付箋を残せる利点はあるが、起動・終了の管理、プロセス間通信、二重起動の判定、更新時に実行中の exe を置き換えられない問題 (インストーラ・自動更新の手順への波及) を増やす。Q4 の答えが「mIV を閉じても残したい」で、かつ §10 の「付箋が出ている間はトレイへ」で足りない場合だけ再検討する |

### 5.2 状態の組み合わせを減らすために採った手 (CLAUDE.md「設計の簡素化」)

1. **表示するボードは同時に 1 つだけ**。状態は `Empty | Hidden(ws) | Shown(ws)` の 1 つの値
   (`Empty` はボードが 1 つも無い状態。`Hidden(ws)` は隠しているが、次に出す先 `ws` を覚えている状態)。
   切り替えは「今の付箋をすべて閉じ、新しいボードの付箋を作る」だけにする (閉じて作り直す)。
   2 つのボードを重ねて出す、ボードをまたいで窓を移す、といった組み合わせを作らない。
   `Shown(ws)` には「読み込み中 (`Loading(ticket)`)」と「表示済み」の段がある。表示の切り替え・隠す・削除のたびに ticket を進め、
   ticket が今のものと違う読み込みの応答は捨てる (古い読み込みが新しい表示や配置を上書きしない)。
   ボードの ID は再利用しない (`AUTOINCREMENT`、§14)。削除した ID と後で作った ID を取り違えない。
2. **操作の状態 (「動かせる」/「見るだけ」) は付箋ボード全体で 1 つ**。ボードごとにも付箋ごとにも持たない。
   同時に出すボードは 1 つなので、ボードごとに持っても利用者に見える違いはなく、切り替えたときに
   「見るだけのはずが動かせる状態で出た」という組み合わせだけが増える。付箋ごとのロック・クリック透過も作らない。
   「常に手前」はボードの属性 (Q8)。不透明度は付箋ごとの値であり、状態ではない。
3. **付箋の画像は取り込んだ時点の複製** (スナップショット)。元ファイルの移動・削除・改名・補正のやり直しに追従しない。
   ZIP / PDF / RAW / 補正 / AI 処理の結果も、取り込んだ時点で 1 枚の画像になり、付箋ボード側は保存済みの画像を表示するだけになる。
   これにより STORES (改名・削除の追従)、仮想フォルダ、ViewerContext への依存がなくなる。
4. **保存の時点は操作の確定時だけ** (ドラッグを離した、メニューを選んだ、切り抜きを確定した)。ドラッグ中の途中経過は保存しない。
   保存の要求は store worker 1 本が受付順に処理し、通常の終了では受け付け済みの要求をすべて書き終えてからプロセスを終える (§10)。
5. **永続データの所有者は 1 つ** (`ref_board.db` と store worker)。表示状態・ボード一覧も `Settings` に重ねて持たない。
   環境設定ダイアログは OK で `Settings` を全体差し替えし、ダイアログ外の項目は `overwrite_non_preferences_from` で最新へ移す仕組み
   (`src/settings.rs`) なので、ここに付箋ボードの状態を足すと写しの食い違いの入口が増える。
6. **進行中の手の操作は付箋ボード全体で最大 1 つ**: `Gesture = Idle | Moving(item) | Resizing(item) | Cropping { item, drag: Option<CropDrag> }`。
   切り抜きは「編集の区間 (`Cropping`)」と、その中の「枠のドラッグ (`drag`)」を分ける。
   - 表示のオン/オフ・切り替え・見るだけへの切り替え・削除・終了は、**まず進行中の操作を取り消してから**行う (保存しない、capture を放す)。
   - DPI の変更: `Cropping` は取り消す (座標の基準の付け替えを作らない)。`Moving` / `Resizing` は取り消さず、OS の推奨矩形を新しい基準にして続ける (§11)。
   - マウスの capture: 通常の確定 (ボタンを離した) では、**先に状態を遷移させてから** `ReleaseCapture` する。そのため自分で放したときの
     `WM_CAPTURECHANGED` は、すでに遷移済みの状態に対して何もしない。予期しない capture の喪失 (他の窓に奪われた) だけが取消になる:
     `Moving` / `Resizing` は開始前の矩形に戻し、`Cropping` の中の枠のドラッグはそのドラッグだけを開始前に戻す (切り抜きの編集は続く)。
   - 切り抜きの編集中は、他の窓の操作・貼り付け・ドロップを受け付けない。

### 5.3 部品と所有

```
App (UI スレッド)
  └─ RefBoardService            … App が 1 つ持つ。コマンドの送り口と、最新の一覧スナップショットの受け口だけ
        │  cmd: channel + 制御窓への PostMessageW で board を起こす (App・tray → board)
        │  snapshot: Arc<RefBoardSnapshot> を差し替え公開 (board → App、待たない)
        │  event: 通知・エラー (board → App、mpsc + request_repaint)
        ▼
  board スレッド (USER32 owner、STA) … 付箋の HWND・描画デバイス・表示中ボードの実行時状態・Gesture をすべて所有
        │  store 要求 (board → store)  /  store 応答 (store → board: channel + 制御窓への PostMessageW)
        ▼
  store worker (1 本)            … ref_board.db の唯一の読み書き手。画像のデコード・エンコードもここ
  取り込みの準備 worker (1 本、FIFO) … §6.1 の素材の読み込みと合成。結果は「受付時に決めた宛先」と一緒に board へ送る

RefBoardProcessOwner (lib.rs の run が持つ)  … board スレッド・store worker・準備 worker の join handle を持ち、終了時に順に止める (§10)
```

- App は HWND に触らない。付箋の生成・移動・破棄はすべて board スレッドの中で起きる。
- board スレッドは App の状態 (ViewerContext、items、Settings) を読まない。必要な値はコマンドに入れて渡す。
- 付箋は **owner なしの top-level 窓** (`WS_POPUP`)。メインの最小化・トレイ格納・全画面・detached に連動しない。
  タスクバーには出さない (`WS_EX_TOOLWINDOW`)。窓が多いボードでタスクバーが埋まるのを避ける。

#### 起動・起床・終了の契約

- 起動時、App は store worker を起こし、store worker が DB を開いて表示状態を 1 回読む (DB の cold open を UI スレッドで行わない。[ui-responsiveness.md §4](ui-responsiveness.md))。
  表示状態が `Shown(ws)` のとき、または有効な OS 全体のホットキーが 1 つでもあるとき (メニューのキーは既定で割り当てるので、通常はこちら) に board スレッドを起動する。
  それ以外は、利用者が付箋ボードを初めて操作したときに起動する。board スレッドは起動しても、付箋を出すまでは制御窓とメニュー用の窓だけを持つ。
  描画デバイス・準備 worker は付箋を初めて出す・置くときに作る。store worker は起動時の 1 回の読み取りのために常に起動する。
- **送り口は 1 つ**: App・トレイ・store 応答のどれも `RefBoardService::send` (clone 可能) を使う。`send` は board スレッドが未起動なら起動を始め
  (待たない)、コマンドを channel に入れる。トレイのスレッドも App を経由せずにこれを呼ぶ。トレイの callback は送るだけで、結果を待たない。
- board スレッドは最初に **message-only の制御窓** (`HWND_MESSAGE`) を作ってからハンドルを公開する。起床は制御窓への `PostMessageW` で行う。
  スレッドへの `PostThreadMessageW` は、右クリックメニュー (`TrackPopupMenu`) などの native modal loop の間に失われうるので使わない
  ([PostThreadMessageW の注意](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-postthreadmessagew))。
  OS 全体のホットキーもこの制御窓に登録する。起動直後と、起床のたびに channel を空になるまで処理する (公開前に届いたコマンドも失わない)。
  付箋の移動・拡大縮小は自前の capture で行い、OS の移動・サイズ変更の modal loop (`HTCAPTION` 等) は使わない。
- board スレッドは自分で `OleInitialize` して STA になり、ドロップの受け口 (`RegisterDragDrop`) を持つ。
  `IDataObject` などの COM のオブジェクトは board スレッドの外へ渡さず、取り出したパス・画素だけを worker へ渡す。
- 最後の付箋が閉じても board スレッドは終わらない (`Hidden` / `Empty` でも、次の操作とホットキーを受ける)。終わるのは mIV の終了時だけ。
- panic: Win32 の callback (`WndProc`、OLE の drop target) は Rust の panic を外へ出せない ABI なので、callback の本体をそれぞれ `catch_unwind` で包む。
  panic を受けたら board スレッドは付箋を壊して終わり、App に「このセッションでは付箋ボードを使えません」と通知する。自動で再起動しない。
  store worker の panic も同じく機能停止と通知だけにする。保証の範囲は「付箋ボードだけが止まり、本体は動き続ける」まで。

### 5.4 ボードの管理の入口

- **作成・名前の変更・削除はメインの「ツール」→「付箋ボード」からだけ**行う (egui のダイアログ。名前の入力は `crate::ime_focus` の helper と
  `dialog_enter_pressed` / `dialog_escape_pressed` を使い、`common_modal_dialog_open` に登録する。§13 の通り、この登録は既存の detached 窓の起動可否にも効く)。
  App は board スレッドが公開する最新の `RefBoardSnapshot` (ボードの一覧・表示状態・操作の状態) を読んでメニューを描き、
  変更はコマンドで送る。App 側にボードの一覧の写しを持たない。
  メニューの追加は `MenuCommandId` の一覧、`ui_tools_menu` の group / draw、実行の dispatch まで揃える。
- 付箋の右クリックメニューからは、ボードの**切り替え**と表示のオン/オフ・「見るだけ」の切り替えだけを行う (名前の入力を board スレッドで作らない)。
- 削除は確認を出す。**選択中のボード (`Shown(A)` / `Hidden(A)` の A) を削除したら、残りの先頭のボードの `Hidden`** にする (無ければ `Empty`)。
  選択中でないボードの削除は、今の状態を変えない。
- `Empty` から管理画面で最初のボードを作ったら `Hidden(new)` にする (空のボードを出しても何も見えないため)。
  `Empty` で「付箋にする」を受け付けたときは「ボード 1」を作って `Shown` にする (§6.1)。
- ボードの並び順は作成順。並べ替えは B1 では作らない。

### 5.5 描画 (スパイク S1 で決める)

付箋に必要なのは、画像の一部 (切り抜き) を回転・反転して窓の大きさへ拡大縮小し、不透明度を掛けて表示することだけ。

| 方式 | 長所 | 短所 |
| --- | --- | --- |
| (a) `WS_EX_LAYERED` + `UpdateLayeredWindow` (CPU で拡大縮小した premultiplied BGRA) | 透過・クリック透過・不透明度が OS の標準の組み合わせ。D3D 不要 | 大きな窓のリサイズ中に CPU の拡大縮小が追いつかない恐れ。高品質な縮小を worker に出すと「途中は粗い画」の 2 段構えになる |
| (b) DirectComposition + Direct2D (`WS_EX_NOREDIRECTIONBITMAP`) | GPU で拡大縮小・不透明度。リサイズ中も 1 段で滑らか。mIV は動画で DComp を使っている | DComp の描画先が layered window であることは Microsoft の文書で許容されているが、`WS_EX_NOREDIRECTIONBITMAP` を含む組み合わせでのクリック透過は未確認 |

推奨は (b)。S1 で確かめ、成立しなければ (a)。

#### メモリ

- 表示用の素材 (GPU のビットマップ、または (a) の CPU 画素) は **画像のハッシュごとに 1 つ**作り、同じ画像を使う付箋で共有する。
- **表示中のボードの分だけ**持つ。隠す・切り替えたら解放する。隠したボードの展開済みの画素を持ち続けない。
- 表示用の素材の長辺は、描画デバイスの上限 (`ID2D1RenderTarget::GetMaximumBitmapSize` 等で実行時に取得) と 8192 px の小さい方までに縮める
  (保存した画像は縮めない。表示倍率を上げたときに 8192 を超える細部は粗くなる)。8192² の RGBA で 256 MiB。
- **合計の上限**: 1 つのボードの表示用の素材の合計に上限 (仮に 2 GiB、実装時に代表的な使い方で測って決める) を置く。
  **検査は store worker が追加の transaction の中で、宛先のボードのすべての item を基準に (同じ画像は 1 回だけ数えて) 行う**。
  表示中・非表示・読み込み中・連続した追加のどの経路でも同じ規則になる。超えるときは**置かずに理由を通知する** (保存もしない)。
  これは通常の受付の拒否であり、書き込みの失敗ではない (§14 の「変更の受付を止める」は発動しない)。
  実行時の空きメモリでは判断を変えない (内容だけで決まる)。
  既存のボードが上限を超えている場合 (上限の値を下げた版で開いた等) は、上限に収まる分だけ表示し、残りは「画像が多すぎます」の印を出す。
- これらは board スレッドが所有し、App の `fs_upload_backlog` やテクスチャ予算とは別に数える。

## 6. 画像の取り込み

### 6.1 mIV の一覧・全画面から「付箋にする」

- **画像の作り方**: 合成は既存の「編集を反映した画像をコピー」・Ctrl+E と同じ合成器 (`decode_output_page` → `render_export_composite_owned`) を使い、
  出力先をクリップボードではなく付箋ボードにする。見開きは既存のコピーと同じく 1 枚に結合する。
  - **焼き込む段は、既存のコピーと同じ設定 `Settings.bake_stage_clipboard`** に従う。利用者が「編集まで」を選んでいれば、AI 処理・表示用の補正は含まない。
    「今見えているものと同じ」とは限らないので、UI の文言もそう書かない (「編集を反映した画像を置く」)。
  - 透明: クリップボード向けの最後の下地色の合成 (`flattened_rgba`) は行わない。ただし **実際に AI 拡大が適用された場合は、
    拡大の入力の前に背景色が合成される** (`src/ai/final_pipeline.rs` の `final_ai_input` は拡大モデルがあるときだけ合成する) ので透明は残らない。
    ノイズ除去だけの場合、AI を含む段を選んでいても寸法の条件などで AI が実行されなかった場合、AI を含まない段では透明が残る (見開きの結合も透明を保つ)。
    B1 では AI 拡大の結果を透明のまま置く経路は作らない。
  - 編集モード・補正パネルが開いている間の拒否、消しゴム補完の完了待ちの拒否は既存のコピーと同じ条件にする。
- **UI スレッドでの準備は、外部ツールへの受け渡し (§1.329) の境界に揃える**。
  既存のコピーの準備 (`App::prepare_edited_clipboard_pages` → `book_baked_edit_snapshot`) は、隠蔽加工・消しゴムのマスク、補正レイヤー、
  注釈を DB から読む処理を UI スレッドで行い得る (`src/ui_fullscreen.rs` の `book_baked_edit_snapshot`、`src/conceal_db.rs`) ので、そのまま新しい入口から呼ばない。
  外部ツールへの受け渡しは、すでに UI と worker の境界を持つ ([ui-responsiveness.md §2.1.1](ui-responsiveness.md#211-外部受け渡し実体化-worker)、
  `src/external_tool.rs` の `ExternalRequestSnapshots`、`src/materializer.rs`)。付箋ボードはこの境界と**同じ分担・同じ時点の意味**を使う。

  | UI スレッドが受付時に捕捉するもの | worker が読む・決めるもの (読んだ時点の保存済みの値) |
  | --- | --- |
  | ページの source、PDF パスワード、ページの有効な補正値、焼き込む段、RAW の設定、隠蔽加工の設定、LUT の一覧、AI の材料、注釈の基準寸法 | 回転、消しゴム、補正レイヤー、隠蔽加工のマスク、注釈の本文、crop、フォント (必要な場合はページ個別の補正値も DB から) |

  - 時点の意味: 上の右の列は、context にロード済みでも捕捉せず、**worker が DB から読んだ時点の保存済みの値**を使う (外部ツールへの受け渡しと同じ。
    受付の直後に保存した回転・crop・マスクの変更が入ることがある)。受付時点の値を優先する追加の捕捉は作らない。
  - 共有する helper の「焼き込む段」は引数にする (外部ツール用は `bake_stage_external_tool`、付箋ボード用は `bake_stage_clipboard`)。
    付箋ボードの段が AI を含むときは、その段に応じて AI の材料を捕捉する。
  - worker 側は、素材の読み込みと画素の出力 (`render_materialize_page` → 単ページは `compose_book_page_for_materialization`、
    見開きは `combine_spread_color_images`。Ctrl+E と同じ内部の合成器) を共有し、外部ツール用の一時ファイル・generation・起動の ACK は持ち込まない。
    DB の read-only 接続は worker 自身が開くので、UI スレッドの DB I/O は増えない。
  - F12 の窓からの操作も、既存の描画と同じく、その窓の context が mount されている間に捕捉する。新しい context の切り替えは足さない。worker は App を参照しない。
  - **既存の「編集を反映した画像をコピー」は載せ替えない** (時点の意味が変わり、`edited_clipboard_copy_tests.rs` が保証する「準備後の crop の変更が旧要求に入らない」を保てなくなるため)。
    コピーの UI スレッドでの DB 読み出しは今からある課題として別のバックログ項目にする。
  - 実装の最初の単位 (P0) で、外部ツールへの受け渡しの捕捉の型のうちどれを共有するかをコードで確定し、その単位だけで独立レビューを受ける。
    P0 の共通入口は `materializer::EditRenderer::render` とし、既存の `MaterializeSource`・
    `MaterializePageEdits`・`PageEditContext` をそのまま使う。焼き込む段は `PageEditContext::stage`、
    RAW 明るさと PDF 長辺は `render` の引数で渡し、戻り値は `ColorImage` と AI 結果を持つ
    `MaterializedPixels` とする。部品は遅延 read-only DB 接続と RAW decode 文脈だけを所有し、
    継続確認は呼び出し側の関数で行う。外部ツールは cache 判定前の読み込み済み編集と
    stamp に使った EPUB read target を内部経路へ渡し、読み直しや確認位置の変更を避ける。
    P0 のビルド・テストは設計担当の共有ランナーで行い、付箋ボード側の呼び出しは後続段階とする。
- **宛先と寿命 (要求ごとの相関)**: 既存のコピーは新しい要求で古い要求を取り消す (最後の 1 件だけ) が、付箋ボードでは**連続して置いた分をすべて置く**。
  準備は 1 本の worker が受付順に処理する (並列に大きなバッファを積み上げない)。
  - board スレッドが要求を受け付けた時点で、要求 ID・置き先のボード・置く位置を決めて捕捉する。
    受付時の表示状態が `Hidden(ws)` / `Empty` なら、その時点で `Shown(ws)` にする (`Empty` なら「ボード 1」を作って表示する)。
  - 準備の結果は、受付時に決めた宛先へ届く。store worker が `items` へ追加する (宛先のボードが削除済みなら外部キーで追加されず、捨てて終わる。
    ID は再利用しないので、後で作った別のボードへ入ることはない)。
  - 追加の応答を受けた board は、宛先が「表示済み」のときだけ窓を作る。宛先が表示中でなければ保存だけで窓は作らない。隠している間に届いても再表示しない。
    宛先が「読み込み中」なら応答を捨てる (store は受付順に処理するので、読み込みより先に受け付けた追加は読み込み結果に含まれ、後に受け付けた追加は読み込みの応答より後に届く)。
  - mIV の終了時、**準備中の要求は取り消す** (置かない)。**store worker が受け付けた書き込みは書き終える** (§10)。
- 入口: 一覧の右クリック、全画面の右クリック、`KeyAction` (既定キーなし。§9.2)。
- 置く位置: 受付時にマウスカーソルがあるモニターの作業領域の中央。大きさは作業領域の 1/3 に収まる大きさ (元の大きさより大きくはしない)。
- 動画・音声: B1 では対象外 (メニューに出さない)。静止画・ZIP/PDF のページ・RAW は対象。

### 6.2 付箋へのドロップ・貼り付け

- エクスプローラーからの画像ファイルのドロップ: board スレッドの drop target が受け、パスだけを store worker へ渡し、store worker が mIV の通常の画像デコーダで読む。
  ドロップした位置に置く (宛先はドロップした時点の表示中のボード。§6.1 と同じ相関)。フォルダ・ZIP・PDF・動画のドロップは B1 では受け付けない (理由を通知する)。
- 付箋で Ctrl+V: クリップボードの画像 (DIB / PNG) を取り込む。DIB の解釈はクリップボード取り込み (`clipboard_capture/data.rs`) と共有する。
- **見るだけの間はドロップを受け付けない** (drop target の受け口で拒否する)。切り抜きの編集中もドロップ・貼り付けを受け付けない。
- ブラウザからの画像のドロップ (URL) は B1 では扱わない (通信を伴うため。§12 のプライバシーの記述を変えずに済む)。

### 6.3 保存する画像

- 取り込んだ画像は可逆の WebP に符号化し、**`ref_board.db` の中に BLOB として保存する** (内容のハッシュで重複を除く)。
  画像ファイルを別に置かないので、「行はあるが画像ファイルが無い」という 2 か所の食い違いが起きない。
- ハッシュの入力は、符号化前の画素 (幅・高さ・RGBA の並び) にする。符号化器の版で同じ画像が別物にならないようにする。
- 寸法の上限: **長辺 8192 px** (利用者決定 2026-12-02、Q11。mIV の表示の raster の上限 8192 と同じ。[display-pipeline.md](display-pipeline.md) の 8192 clamp)。超える画像は 8192 px に縮めて保存する。
  保存の上限と §5.5 の表示用の素材の上限が同じ値になるので、表示のための縮小は描画デバイスの上限が 8192 より小さい場合だけ起きる。
  **縮小は後から戻せない**ので、Q11 で利用者に確認する。符号化器は既存の出力と同じものを使う (実装時に確定)。
- 元の場所 (パス・ページ番号) は表示用の情報として保存するだけで、読み直しには使わない。
- 非破壊の切り抜きなので、**切り抜いて見えていない部分も DB に残る**。元ファイルの削除や設定のリセットでも消えない。マニュアルに書く (§12)。

## 7. 切り抜き・回転・不透明度

- 付箋は常に「見せている範囲の画像全体」と同じ形をしている (窓の中で画像を動かすパン・余白はない)。
  窓の大きさ = 見せている範囲 × 表示倍率。これにより「窓の大きさ」と「画像の表示倍率・位置」を別々に持たない。
- **切り抜きは非破壊** (PureRef・BeeRef と同じ)。保存した画像はそのままで、付箋ごとに「元画像のどの範囲を見せるか」を
  正規化座標 (回転・反転の前の元画像基準) で持つ。「切り抜きを戻す」でいつでも全体に戻せる。
- 切り抜きの操作 (動かせる状態だけ):
  1. 右クリックメニューの「切り抜く」または <kbd>C</kbd> で、その付箋が切り抜きの編集に入る (`Gesture::Cropping`)。
     窓は一時的に元画像の全体を同じ倍率で表示し、今の範囲を枠で示す (全体が作業領域からはみ出すなら、作業領域に収まるまで一時的に縮める)。
     この一時的な表示の位置・大きさは保存しない (§11 の「保存する配置」と「今の窓の矩形」の区別)。
  2. 枠の中のドラッグで移動、辺・角のドラッグで大きさを変える。枠の外のドラッグで新しい範囲を作る。
  3. <kbd>Enter</kbd> (または枠の中のダブルクリック) で確定。窓は確定した範囲の形に戻り、**範囲が画面上の同じ位置に残る**ように置く。
     表示倍率は切り抜きに入る前の倍率に戻す (一時的に縮めた倍率は使わない)。確定で保存する値は、切り抜き範囲と、範囲を同じ位置に残すための位置。
  4. <kbd>Esc</kbd> で取消。入る前の窓の矩形に戻す。§5.2-6 の「まず取り消す」場面 (隠す・切り替え・見るだけへの切り替え・削除・終了・DPI の変更) でも取消になる。
     予期しない capture の喪失は、枠のドラッグだけを戻し、切り抜きの編集は続く (§5.2-6)。
  5. 切り抜きの編集中は、その窓でも他の窓でも移動・回転・削除・貼り付け・ドロップを受け付けない (§5.2-6)。
- 同じ画像から別の範囲を切り抜いた付箋を複数作れる (「複製」してから切り抜く)。画像は重複保存しない。
- 回転は 90 度単位 (左右)、反転は左右・上下。自由角度の回転は B1 では行わない (窓が矩形のまま、角の透明な余白を作らないため)。
- 不透明度は窓ごとの値 (10〜100%、Ctrl+ホイールで 5% 刻み)。見るだけの間も同じ値で表示する。

## 8. 「動かせる」と「見るだけ」

| | 動かせる状態 | 見るだけ |
| --- | --- | --- |
| マウス | 移動・拡大縮小・右クリックメニュー・切り抜き | **クリックは下の窓へ通り抜ける** (`WS_EX_LAYERED | WS_EX_TRANSPARENT`) |
| 前面化 | クリックした付箋が前面になり、キーを受ける | 前面にならない (`WS_EX_NOACTIVATE`)。ゲームなどのフォーカスを奪わない |
| ドロップ | 受け付ける | 受け付けない |
| 戻す入口 | — | 付箋ボードのホットキーのメニュー (§9.3)、直接のホットキー (割り当てた場合)、メインのメニュー、トレイのメニュー (トレイ常駐時) |

- 付箋を出す・動かす (表示のオン・切り替え・起動時の復元・画面外からの一時的な置き直し) ときは、どちらのモードでも前面化しない
  (`SW_SHOWNOACTIVATE`、位置の変更は `SWP_NOACTIVATE`)。ゲームなど、今前面にあるアプリのフォーカスを付箋ボードの操作で奪わない。
- 「動かせる」→「見るだけ」の切り替えでは、先に進行中の操作を取り消す (§5.2-6)。

「見るだけ」は「ゲーム中に資料を見るだけ」の状態。付箋を誤ってクリックしてゲームのフォーカスが外れるのを防ぐ。
見るだけの間は付箋をクリックできないので、解除の入口を付箋の外に必ず置く。
「見るだけ」にした直後は、付箋の近くに前面を奪わない短い通知を出し、戻し方 (ホットキーの名前、またはトレイ) をその場で示す。
初めて「見るだけ」にしたとき、ホットキーが未割り当て・登録できなかった場合は、通知でその旨と環境設定の場所を案内する。

## 9. 入力 (keymap)

### 9.1 付箋の固定入力 (動かせる状態)

ShareX・Snipaste・PixPin で共通の型 (§2.3) に合わせる。

| 入力 | 動作 |
| --- | --- |
| 左ドラッグ | 窓を移動 |
| 辺・角のドラッグ | 縦横比を保って拡大縮小 |
| ホイール | カーソル位置を中心に拡大縮小 (1 ノッチ約 10%) |
| <kbd>Ctrl</kbd>+ホイール | 不透明度 (5% 刻み) |
| 中クリック | 表示倍率 100% (画像の 1 px = 画面の 1 物理 px)・不透明度 100% に戻す |
| 矢印 / <kbd>Shift</kbd>+矢印 | 1 px / 10 px 移動 |
| <kbd>1</kbd> / <kbd>2</kbd> | 左 / 右へ 90 度回転 |
| <kbd>3</kbd> / <kbd>4</kbd> | 左右反転 / 上下反転 |
| <kbd>C</kbd> | 切り抜きの編集 (§7) |
| <kbd>Ctrl</kbd>+<kbd>C</kbd> | 見えている範囲の画像をクリップボードへコピー |
| <kbd>Ctrl</kbd>+<kbd>V</kbd> | クリップボードの画像を新しい付箋として置く |
| <kbd>Delete</kbd> | この付箋をボードから外す (確認なし。どのボードからも使われなくなった画像は DB からも消える) |
| 右クリック | メニュー (切り抜く・切り抜きを戻す・回転・反転・不透明度・複製・コピー・外す・常に手前・見るだけにする・ボードの切り替え・付箋ボードを隠す) |

- 右クリックとダブルクリックには「閉じる」を割り当てない (§2.3)。
- **付箋の中の操作は、付箋ボード専用の固定入力** とし、`KeyAction` に入れない。
  付箋は egui の窓ではなく、本体の keymap の配送経路 (egui の入力・native video の VK 判定) を通らない。
  音楽ビデオエディタ (別 exe) と同じく、付箋の固定入力として [keymap-spec.md](keymap-spec.md) に理由とともに記録する。
  見るだけの間は付箋は入力を受けない (§8)。

### 9.2 本体側の入口とホットキー

- **mIV 本体側の入口は `KeyAction`** にする (既定キーなし)。`KeyAction::context()` は 1 つの `KeyContext` を返すので、既存のコピーと同じく面ごとに分ける。
  - `GridRefBoardPlaceImage` (一覧で選んだ画像を付箋にする、`Grid`)
  - `FsRefBoardPlaceImage` (全画面の画像を付箋にする、`FsImage`。動画・音声・ページ一覧へは配送しない)
  - 表示 / 隠す・見るだけの切り替えは、mIV の中だけで効く `Global` の `KeyAction` を別に作らない。§9.3 の OS 全体のホットキーは mIV が前面のときも効くので、
    同じ操作の割り当てを 2 か所に持たない。
  - `ini_name()` / `context()` / `trigger()` / `default_chords()` / `ALL_ACTIONS` / 呼び出し側 helper / `docs/keymap.ini.default` を揃える。
- OS 全体のホットキーは §9.3。

### 9.3 OS 全体のホットキー (利用者決定 2026-12-02)

mIV が前面でなくても (ゲームの最中など) 効くキー。2 種類を用意する。

| 種類 | 既定 | 押したときの動作 |
| --- | --- | --- |
| **付箋ボードのメニュー** | **<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Alt</kbd>+<kbd>Z</kbd>** (利用者決定 2026-12-03、Q14。修飾キーを全部押し、キーボードの端の Z なので位置で覚えられる。調べた範囲で重なりが見つからなかった) | マウスの位置に小さなメニューを出す: 付箋を隠す / 出す (<kbd>H</kbd>)、見るだけにする / 動かせるようにする (<kbd>M</kbd>)、ボードの一覧 (<kbd>1</kbd>〜<kbd>9</kbd> で選ぶ)。1 文字キーで選べるので、慣れれば「ホットキー → H」の 2 打で操作できる |
| **直接のホットキー** | **割り当てなし** | 付箋を出す / 隠す、見るだけ / 動かせるを切り替える、次のボード、前のボード。メニューを出さずにすぐ実行する。**前面のアプリからフォーカスを奪わない** |

#### メニューの窓と前面
- メニューは前面化が必要なので、出している間は前面のアプリからフォーカスが移る。排他的な全画面のゲームはフォーカスの移動で最小化されることがあるので、
  そうしたゲームでは直接のホットキーを使ってもらう (マニュアルと設定欄の説明に書く)。
- board スレッドは、制御窓 (message-only。前面にできない) とは別に、**前面化できるメニュー用の top-level 窓** (`WS_POPUP`、`WS_EX_TOOLWINDOW`、
  見えない大きさ) を 1 つ持つ。`WM_HOTKEY` を受けたら、そのときの前面の窓を覚え、メニュー用の窓を `SetForegroundWindow` してから `TrackPopupMenu` を出す
  (ホットキーの処理の中では前面化が許される)。`Empty` / `Hidden` / 見るだけの間も同じ窓を使う。
- メニューを閉じた後、**メニュー用の窓がまだ前面で、覚えた窓がまだ有効なときだけ** 1 回だけ前面を戻す。外側のクリックや Alt+Tab で利用者が別の窓を選んで
  閉じた場合は、その選択を取り消さない。戻せなくても再試行しない。

#### メニューと手の操作の所有
- 付箋ボードの native modal loop (ホットキーのメニュー・付箋の右クリックメニュー) は**同時に 1 つだけ**。開く前に進行中の手の操作 (`Gesture`) を取り消して capture を放す。
- メニューを出している間に届いたコマンドは channel に残し、メニューが閉じてから処理する。ただし、メニューのキーをもう一度押した・直接のホットキー・
  終了の要求は、`EndMenu` でメニューを先に閉じてから通常の状態遷移へ渡す。メニューを重ねて出さない。

#### 設定の置き場所 (利用者決定 2026-12-03)
- **ホットキーは「操作カスタマイズ」(keymap) に入れず、環境設定の「付箋ボード」の専用の設定にする**。
  mIV の外でも効くキーは、mIV の中の操作 (`KeyAction`) とは入力の経路も意味も違うため。`KeyAction` / `KeyContext` は追加しない。
  [keymap-spec.md](keymap-spec.md) の「固定入力 / KeyAction 対象外の整理」に、OS 全体のホットキーを専用の設定にした理由を記録する。
- 値は `Settings` の付箋ボード用の項目 (5 つの操作それぞれの「なし / 修飾キー + キー」) に持つ。ほかの環境設定と同じく、OK で確定し、
  `settings.db` に保存し、環境設定の書き出し・取り込み・復元の対象にする (未リリースの新しい項目なので移行は不要。欠けていれば既定値)。
- **入力の欄はキーを押して記録する形にしない**。Ctrl / Shift / Alt のチェックと、キーの選択 (一覧から選ぶ) で指定する。
  キーを押して記録する形だと、登録中のホットキーを押したときに OS に取られて記録できず、メニューが出てしまう。選ぶ形ならこの問題が起きないので、
  設定中にホットキーの登録を一時的に外す仕組みも作らない。
- **選べるキー (B1)**: Ctrl / Shift / Alt の組み合わせ (Win キーは選べない。`RegisterHotKey` の文書が Windows キーを含むショートカットは OS の予約としており、
  Windows は版ごとに Win の組み合わせを足している。例: Win+M = すべて最小化、Win+Shift+M = 戻す、Win+Alt+M = マイクの切り替え。[Windows のショートカット一覧](https://support.microsoft.com/en-us/help/12445/windows-keyboard-shortcuts)) と、英字 A〜Z、上段の数字 0〜9 (修飾キーが 1 つ以上必要)、F1〜F11・F13〜F24 (修飾なしでも可)。
  **F12 は修飾の有無にかかわらず選べない** (OS の予約)。記号・JIS 固有のキー・テンキー・Enter などは選べない (配列で意味が変わる、同じ VK に複数の物理キーが当たるため)。
- **有効な設定値は「なし」か、上の規則を満たす組み合わせだけ**とする (型: `なし | (修飾キーの組, キー)`、検証の関数を 1 つ持つ)。
  - 環境設定の画面: 英数字を選んでいる間は、最後に残った修飾キーのチェックを外せない。修飾キーが無い状態で英数字に切り替えたら Ctrl を付ける。
  - 設定の取り込み (`settings_transfer`): 既存の値の検証に同じ関数を加え、規則に合わない値は取り込まない (既存の検証の失敗と同じ扱い)。
    書き出しの分類 (`settings_transfer` の網羅的な分類) に、付箋ボードのホットキーを環境設定の項目として明示的に加える。
  - MCP の設定変更 (`set_settings`): 既存の `stage1_validate` で同じ関数を使って拒否する。通常の環境設定の確定 (`apply_preferences_dialog`) と同じ経路を通る。
  - `settings.db` から読んだ値が規則に合わない (手で編集した等のまれな場合): その操作は「なし」として扱い、ログに残す。保存値は書き換えない。
  - 重複・競合の検出はしない (§9.3「競合は検出しない」)。
- `Settings` の全体差し替え: ホットキーは環境設定が編集する値なので、`overwrite_non_preferences_from` の移送対象に加えない。board は登録の結果を公開するだけで、設定値を書き戻さない。
- 設定の世代の復元は、既存どおり mIV の終了後の次回起動で反映される。起動時にも同じ送信の処理を呼ぶので、復元した設定もそこで登録される。

#### P2a の設定側の実装 (2026-12-03)

- `Settings.ref_board_hotkeys` は `menu` / `toggle_display` / `toggle_mode` / `next_board` / `previous_board` の文字列を持つ JSON オブジェクトとして、既存の `settings_kv` に保存する。`none` や `Ctrl+Shift+Alt+Z` など、解析・検証と既定値は `hotkey.rs` に集約したまま使う。未リリースなので移行なし。
- 保存用の `StoredHotkey` は元の JSON を保持し、不正な値を読み込んだらログへ記録する。有効値の取得時だけその操作を `Hotkey::None` として扱い、単なる画面の表示や別の設定の保存では元の値を書き換えない。取り込み・MCP は同じ解析と検証で項目全体を拒否する。
- 「起動と連携 → タスクトレイ常駐」の次に「付箋ボード」を配置。修飾キーと一覧による 5 行の編集・検索を追加。`overwrite_non_preferences_from` の移送対象にはしない。
- 転送の環境設定分類を共用し、MCP の既存 `stage1_validate` → `apply_preferences_dialog` を使う。新しい値型の Stage1 表示用の trait 実装は追加するが、独立した検証経路は作らない。
- 追加テストの filter は lib の `ref_board_hotkeys`。関連する既存の網羅性・所有境界テストは `settings_transfer::` と `ui_dialogs::preferences::search_index::tests::`。integration の `ui_snapshot::ref_board_hotkeys_preferences_light` / `ui_snapshot::ref_board_hotkeys_preferences_dark` は `UPDATE_SNAPSHOTS=1` で初回 PNG を作り、目視確認する。
- 実装担当は指示に従い cargo のビルド・テストと PNG の作成・更新を実行しない。独立レビューとテストの実行は設計担当へ引き継ぐ。OS への登録、board / App の配線、登録結果の表示はこの段階に含めない。

#### 競合は検出しない (利用者決定 2026-12-03)
- **付箋ボードのホットキーは mIV の操作 (操作カスタマイズの割り当て) より優先する**。OS 全体のホットキーは mIV が前面のときも OS に先に取られるので、
  同じキーを mIV の操作にも割り当てていると、その操作は動かなくなる。**この競合を mIV は検出・警告しない**。
  付箋ボードのホットキーには普段使わない修飾キーの組み合わせを選ぶ前提で、競合を避けるのは利用者に任せる (マニュアルと設定欄の説明に書く)。
- 付箋ボードのホットキー同士で同じキーを選んだ場合も検出しない。登録は 1 つ目だけが成功し、2 つ目は「登録できません」になる (下の通知)。
- 他のアプリが同じキーを使っている場合: そのアプリより先に mIV が登録していれば mIV が取り、他のアプリが先に登録していれば「登録できません」になる。
  他のアプリの中だけのショートカット (Word の脚注の挿入など) は、mIV のホットキーに取られて使えなくなる。これも設定欄の説明に書く。

#### 送信・登録・結果の表示
- App は、`Settings` の確定 (起動時の読み込み・環境設定の OK・設定の取り込みと復元・MCP の設定変更。すべて同じ反映の経路) のたびに、
  付箋ボードのホットキーの設定を `RefBoardService::send` で board へ送る。設定がすべて「なし」で board が未起動なら、送るだけで board を起動しない。
- 登録の状態は board が所有する。新しい設定を受けたら、古い登録をすべて `UnregisterHotKey` してから新しい設定を `RegisterHotKey` (`MOD_NOREPEAT`) で登録する。
- 結果 (操作ごとの登録の成否と、そのときのキー) は board の公開 snapshot に載せる。環境設定の「付箋ボード」は、今の設定のキーと一致する結果だけを表示する。
- 登録に失敗したときは、**前面を奪わない通知** (メインが見えていればそのトースト、見えていなければ付箋ボードの通知) で知らせ、設定欄に「登録できません」と出し、
  実際のエラーをログに残す (他のアプリが使用中・予約キー・自分の重複などを区別して表示はしない)。起動時の失敗も同じ。再試行しない。
- 既定の割り当てを持つのはメニューの 1 つだけ。直接のホットキーは、フォーカスを奪われると困るゲームのために利用者が選んで割り当てる。

## 10. 寿命・トレイ・終了

- **通常の終了の順序** (既存の `DepthExportProcessOwner` と同じ分担、`src/depth_export.rs`):
  1. App の `on_exit` (と Drop) は、すべての送り口に効く**受付の停止**と、**準備中の取り込み要求の取消** (置かない) だけを行う。保存の完了を待たない。
  2. `run_native` が戻った後の外側の終了処理 (`src/lib.rs`、`depth_export_owner.shutdown_and_join` と同じ位置) で、`RefBoardProcessOwner` が
     board スレッドを止める (進行中のドラッグ・切り抜きは取り消し、付箋を壊す) → 準備 worker を止める → store worker が
     **受け付け済みの書き込みをすべて書き終えて**から終わる (join)。UI の pass の中では待たない。
  3. これはまれな失敗への備えではなく、「ドラッグを離した直後に終了した」という通常の操作で配置を失わないための順序である。
     再試行や終了をまたぐ回復は作らない。App が結果を回収することを終了の条件にしない。
- 次回の起動では、前回の表示状態が `Shown(ws)` ならそのボードを表示する。設定は設けない (Q5)。
- メインをトレイに格納しても付箋はそのまま (owner なしの窓なので)。
- メインの窓を閉じたときにプロセスが終わる設定 (トレイ常駐 OFF) では、付箋も消える。
  付箋が出ている間はメインを閉じてもトレイへ格納する案があるが、既存の「閉じる」の挙動を変えるので Q4 で決める。
- トレイのメニュー (トレイ常駐時) に「付箋ボードを表示 / 隠す」「動かせるようにする」を加える。トレイのスレッドは App を経由せず、
  `RefBoardService::send` (clone) から board へ直接送る (メインが隠れている間も遅れない。board が未起動ならここで起動が始まる。§5.3)。
  ボードの一覧はトレイに出さない (トレイのメニューは今は固定の 3 項目で、動的な一覧を作る仕組みがない)。

## 11. 複数モニター・DPI

- board スレッドは Per-Monitor V2 で動く (窓を作る前に `SetThreadDpiAwarenessContext`、クリップボード取り込みの小窓と同じ)。
- **「保存する配置」と「今の窓の矩形」を分ける**。
  - 保存する配置: 左上の位置 (仮想デスクトップの物理 px)、表示倍率 (画像 1 px あたりの物理 px)、そのときのモニターの識別 (デバイス名と作業領域) と DPI。
    窓の大きさは「切り抜き範囲 × 表示倍率」から求め、別に保存しない (大きさの正本を 1 つにする)。
  - 今の窓の矩形: 保存する配置から求めるが、画面外からの一時的な置き直し・切り抜き中の全体表示では一時的に違う値になる。
  - **保存する配置が変わるのは、利用者の操作の確定 (移動・拡大縮小・切り抜き・中クリック) だけ**。不透明度・回転などの変更は、その列だけを保存し、配置の列を書かない。
- 復元時は**保存した物理 px の位置と倍率をそのまま使う** (同じ画面構成なら同じ見え方)。
  保存した矩形がどのモニターの作業領域とも重ならない窓 (モニターを外した等) だけ、**主モニターの作業領域に一時的に置く**。
  保存した配置は書き換えず、利用者がその窓を動かしたときに初めて新しい配置を保存する。
  モニターを戻してから表示し直す (切り替え・隠して出す・再起動) と元の位置に出る
  (Snipaste が v2.10.4 で「画面外の画像を自動で動かさない」に変えた理由と同じ。§2.2)。
  モニター構成ごとに位置を覚える仕組みは作らない。
- 表示中にモニターが外れた (`WM_DISPLAYCHANGE`) ときも同じ規則で、見えなくなった窓だけを一時的に置き直す。
- 付箋を DPI の違うモニターへ動かしたときは、OS が示す矩形 (`WM_DPICHANGED` の推奨矩形) を今の窓の矩形として使い、見た目の大きさを保つ。
  利用者のドラッグ中に起きた DPI の変更では、ドラッグを取り消さず、推奨矩形を新しい基準にして続け、確定で新しい配置 (新しいモニター・DPI・倍率) として保存する。
  切り抜きの編集中に DPI が変わったら、切り抜きを取り消してから通常の DPI の処理をする (座標の基準の付け替えを作らない。§5.2-6)。

## 12. ほかの機能への波及

| 対象 | 扱い |
| --- | --- |
| detached viewer / 複数ウィンドウ | 付箋は ViewerContext・`DetachedWindowManager`・egui viewport・`native_window_input` の対応表のどれにも登録しない。管理ダイアログの `common_modal_dialog_open` への登録だけが detached の起動可否に効く (§13) |
| 「編集を反映した画像をコピー」 | 変更しない。合成器だけを共有する。コピーの準備が UI スレッドで DB を読む点は今からある課題として別のバックログ項目にする (§6.1) |
| 外部ツールへの受け渡し (`materializer.rs`) | 素材の読み込みと画素の出力を共有できる形に切り出す (焼き込む段を引数に)。外部ツールの挙動は変えない。P0 で独立レビュー |
| mIV Remote | B1 では対象外。Remote の IPC 版・Web 資産の版は変えない |
| MCP | B1 では対象外。後で「ボードの一覧・切り替え・画像を置く」の道具を足す余地だけ残す |
| STORES (改名・削除の追従)・メタ情報の転送・自動 sidecar | 対象外。付箋ボードは取り込み時の複製を持つので、元ファイルの変化に追従しない (§5.2-3) |
| 設定のリセット・環境設定の書き出し | 対象外 (コレクションと同じく利用者のデータとして扱い、設定のリセットで消さない) |
| データの削除 (環境設定の各種クリア) | 「付箋ボードのデータを削除」を B1 で用意するかは実装時に決める。どのボードからも使われなくなった画像は store worker が消す |
| 製品ページの「安心して使えます」・`privacy.html` | 通信はない。**端末内に保存されるデータに `ref_board.db` (取り込んだ画像の複製を含む) を追記する** |
| マニュアル | 取り込んだ画像は複製として保存されること、切り抜いて見えていない部分も残ること、元ファイルの削除・設定のリセットでは消えないこと、どこからも使われなくなった画像は消えて戻せないこと、バックアップは **mIV を完全に終了してから** (トレイ格納ではなく) `ref_board.db` をコピーすることを書く |
| keymap-spec・architecture-overview の永続化ストア一覧・製品ページ | 実装と同時に更新する |

## 13. detached リワークの凍結ルールとの関係

第 1 版は「detached の述語・viewport 経路に触れない」と書いたが、独立レビューの指摘で範囲を限定した。正しい主張は次のとおり。

- 付箋は egui の viewport ではなく、ViewerContext を持たず、`DetachedWindowManager` の状態遷移・HWND の登録・placement・
  `native_window_input` の対応に参加しない。viewport の生成も変えない。
- **ただし、ボードの管理ダイアログを `common_modal_dialog_open` に登録すると、既存の detached 窓の起動可否
  (`src/ui_fullscreen.rs` の `activation_blocked`) にも効く**。これは「モーダルの間は背面の窓を起動しない」という既存の入力所有の境界に
  新しいモーダルを登録する**構造的な追加**であり、症状パッチではない (ClaudeCode・Codex Sol の両方がこの判断に合意。§18)。
  実装時に [detached-rework-plan.md §11](detached-rework-plan.md#11-リワーク外からの変更記録) へ記録する。
- F12 の窓からの「付箋にする」は、既存の描画と同じく、その窓の context が mount されている間に捕捉する。新しい context の切り替えや HWND の同定は足さない。
- 憲法の各項 (rect 一致捕捉・host_lost・App の detached 用 bool・placement の新しい保存先・時間窓) に当たる変更はない。
  付箋の位置は付箋ボード自身の保存先 (`ref_board.db`) に持つが、これは detached の placement とは無関係な別の窓の位置である。

## 14. 永続データ

- 新しい保存先 `ref_board.db` (data-dir 直下)。**未リリースの新しい保存先なので移行は不要**。`PRAGMA user_version = 1` で版を持つ。
  - 版の確認: `user_version` が 0 (新規) なら表を作って 1 にする。1 ならそのまま使う。**それ以外 (新しい版の mIV が作った等) なら書き換えず、
    読み取りもせず、そのセッションは付箋ボードを使えないと通知する** (原本を残す)。
  - `auto_vacuum = INCREMENTAL` は**表を作る前に**設定する。画像を消したあとに store worker が `PRAGMA incremental_vacuum(N)` で上限付きで領域を返す。
- 表 (案):
  - `workspaces(id INTEGER PRIMARY KEY AUTOINCREMENT, name, sort_order, topmost, created_ms, updated_ms)` … ID は再利用しない (§5.2-1)
  - `images(hash TEXT PRIMARY KEY, width, height, has_alpha, webp BLOB, source_label, created_ms)`
  - `items(id INTEGER PRIMARY KEY, workspace_id REFERENCES workspaces(id) ON DELETE CASCADE, image_hash REFERENCES images(hash),
    x, y, scale, monitor_device, monitor_work_rect, dpi, rotation, flip_h, flip_v, crop_l, crop_t, crop_r, crop_b, opacity, z, created_ms, updated_ms)`
  - `state(key PRIMARY KEY, value)` … 表示・選択の希望 (`empty` / `hidden:<id>` / `shown:<id>`)、操作の状態 (動かせる / 見るだけ)
  - `PRAGMA foreign_keys = ON`。
- **保存した表示値は「選択の希望」であり、ボードの有無を保証する値ではない**。
  未回収の作成応答を残して終了すると、ボードが存在していても `empty` が保存される場合がある。
  `Store::load_summary` は、同じ読み込み transaction のボード一覧に対して次の規則で補正して返す (**DB は書き換えない**):
  - `Shown(ws)` / `Hidden(ws)` の `ws` が存在するなら、表示 / 非表示を含めてそのまま返す。
  - 選択が無い、存在しない ID を指す、欠落・未知の保存値を既定の `Empty` として読んだ場合は、
    ボードがあれば `ORDER BY sort_order,id` の先頭の `Hidden`、無ければ `Empty` を返す。
  - reducer の初期値には、この補正済み snapshot の表示値と一覧を一緒に渡す。
    起動時の `Empty` はボードが無い場合だけとなる。未回収の作成応答の待ち合わせは行わない。
  - **表示状態の書き込みの所有者は reducer だけ**。store の `create_workspace` / `delete_workspace` は表示状態を決めず、
    `state.display_state` を書き換えない。作成・削除後の選択は reducer が決め、`SaveDisplay` を store worker の
    `SetDisplayState` / `Store::set_display_state` で実行する (新規 DB の初期値 `empty` の表作成を除く)。
  - `Summary.display_state` は `DisplayRestore::Stored(value) / Corrected(value)` とし、解決済みの値と起動時の保存義務を 1 つの値で渡す。
    `load_summary` 自体は書かない。補正済みの場合だけ、reducer の `new` が初期効果として `SaveDisplay` を 1 回返す。
    初期効果は次のコマンドを受け付ける前に実行する。保存値と一致している場合は初期化で保存を出さない。
    欠落・未知値・表記の差も含め、保存した文字列と補正後の正規表記が違う場合は `Corrected` とする。
- **transaction の単位**:
  - 画像を置く: 合計の上限の検査 (§5.5)、`images` への追加 (同じハッシュがあれば追加しない)、`items` への追加を 1 つの transaction で行う。
  - 付箋を外す: `items` の削除と、その画像がどの `items` からも参照されなくなった場合の `images` の削除を 1 つの transaction で行う。
  - ボードの削除: `workspaces` の削除 (items は cascade) と、参照されなくなった `images` の削除を 1 つの transaction で行う。
    表示状態の保存は reducer の別の `SaveDisplay` 要求だけで行い、この transaction には含めない。
  - 「参照されていない」の判定は、**表示中か否かに関係なく、すべてのボードの `items`** を基準にする (SQL の `NOT EXISTS`)。
  - 変更は行・列の単位で書く。**ボード全体を書き直す保存はしない** (読めなかった行を含まない写しで上書きしないため)。
- 書き込みは store worker 1 本が受付順に行う。UI スレッド・board スレッドは待たない (終了時の drain だけは §10)。

### まれな失敗は割り切る (CLAUDE.md「まれな失敗は既定で割り切る」)

まれな失敗は割り切り (ログ + 通知)。具体的には:

- DB を開けない・読めない・版が違う: 原本を残し、そのセッションは付箋ボードを使えないと通知する。勝手に作り直さない。
- 書き込みの失敗: ログと通知。再試行しない。**そのセッションは付箋ボードの変更の受付を止める** (表示・隠す・切り替えだけはできる)。
  既存の DB の内容と、表示中の付箋はそのまま。commit 済みの内容は残る。失敗した操作と、通知の時点で書き込み待ちだった操作の保存は保証されない。
  失敗の後も操作を続けられるようにすると、たとえばボードの作成の失敗の後に続く画像の追加も保存されないなど、失われる範囲を説明しきれないため。
  この割り切りで足りるかは Q12 で利用者に確認する (利用者が作ったデータに関わるため)。
- 画像の BLOB が読めない付箋: 窓は出し、「画像を読めません」を表示する。行を消さない。
- board スレッド・store worker が落ちた: そのセッションは付箋ボードを使えないと通知する。自動で再起動しない (§5.3)。

### 14.1 P1a の実装記録 (2026-12-03、対象テスト 27 件成功、独立レビュー ACCEPT)

`src/ref_board/` に保存層だけを追加した。App・board スレッド・UI・Settings・materializer からの
呼び出しはまだ無い。`src/lib.rs` の変更はモジュール登録 1 行だけ。未リリースのため移行なし。
以下は P1a 実装時の記録。作成・削除時の store の自動選択と対応テストは、第 4 回の確認レビュー修正 (§14.2) で置き換えた。

| ファイル | crate 内に公開する型・関数 |
| --- | --- |
| `mod.rs` | `model` / `image_codec` / `store` / `store_worker` の登録 |
| `model.rs` | `WorkspaceId`、`ItemId`、`ImageHash` (小文字 hex の Display / FromStr)、`DisplayState`、`OperationMode`、`Placement`、`Rotation90` (TryFrom)、`NormRect`、`ItemView`、`Workspace`、`ItemRow`、`ImageMeta`、追加用の `NewItem`、BLOB と metadata の `StoredImage`、一覧の `Summary`。`Placement` / `NormRect` / `ItemView` に `is_valid` |
| `image_codec.rs` | `MAX_LONG_EDGE`、`image_hash`、`limit_long_edge`、`encode_lossless_webp`、`decode_webp`、`prepare_image` |
| `store.rs` | `DB_NAME`、`StoreError`、`StoreResult`、`AddItemResult`、`Store::{open, open_at, load_summary, load_items, load_image, create_workspace, rename_workspace, set_topmost, delete_workspace, add_item, duplicate_item, remove_item, update_placement, update_view, set_z, set_display_state, set_operation_mode}` |
| `store_worker.rs` | `Request` / `Response`、`DecodedImage`、`WorkerError` / `WorkerResult`、`StoreWorker::{start, start_at, client, shutdown_and_join}`、clone 可能な `StoreClient::{send, retire}` |

設計との対応:

- §5.4: 最初の管理作成は `Hidden(new)`。選択中の削除は残りの作成順の先頭の `Hidden`、最後なら `Empty`。選択外の削除は表示状態を変えない。
- §5.5: 追加 transaction 内で宛先の全 item に対する画像の `EXISTS` を使い、ハッシュごとに `width * height * 4` を 1 回数える。`OverBudget` / `WorkspaceMissing` は通常の結果で変更停止にしない。
- §6.3: 所有権を渡された RGBA を worker 内で長辺 8192 へ縮小し、寸法の little-endian u32 と RGBA を SHA-256 に入力、lossless WebP を保存する。`LoadImage` は BLOB、`DecodeImage` は worker で復号した RGBA を返す。
- §10: sender を共通の受付 lock 内だけに置き、`retire` で全 clone の受付を止める。受信側は切断後も FIFO の残りを処理し、外側の owner が join する。応答の回収・ACK を終了条件にしない。
- §11 / §14: 配置と view と z はそれぞれの列だけを更新する。`monitor_work_rect` は `[left,top,right,bottom]` の JSON TEXT。操作の状態は `movable` / `view_only`。
- §14: 既存ファイルを最初に read-only で版検査し、未知版には read/write 接続・WAL 設定を行わない。新規は表作成前に INCREMENTAL を設定。画像の掃除は全ボードの参照を基準に同一 transaction で行い、削除後の領域返却は最大 128 ページ。DB 書き込み失敗後は `ChangesStopped` を返し、読み取りだけ続ける。符号化・入力検証の失敗は DB 書き込み失敗と区別する。panic 後は `Unavailable` を返し続ける。

追加テスト (設計担当が共有ランナーで実行し 27 件成功。DB fixture は一時ディレクトリだけを使用):

- `model::tests::hash_text_is_canonical_lowercase`
- `model::tests::normalized_crop_rejects_empty_outside_and_nonfinite_bounds`
- `image_codec::tests::hash_includes_dimensions_and_pixels`
- `image_codec::tests::long_edge_limit_only_shrinks_above_8192_and_preserves_aspect`
- `image_codec::tests::lossless_webp_roundtrip_preserves_alpha`
- `store::tests::new_database_has_version_incremental_vacuum_wal_and_foreign_keys`
- `store::tests::unknown_version_preserves_original_bytes_schema_rows_and_pragmas`
- `store::tests::workspace_ids_never_reused_and_deleted_destination_writes_nothing`
- `store::tests::delete_selected_shown_or_hidden_selects_first_remaining_hidden`
- `store::tests::delete_unselected_workspace_preserves_display_state`
- `store::tests::image_gc_uses_all_boards_and_last_item_removes_image`
- `store::tests::budget_counts_unique_board_images_and_refusal_is_atomic`
- `store::tests::placement_view_and_z_updates_preserve_other_columns`
- `store::tests::unknown_state_values_use_defaults_without_rewriting`
- `store::tests::failed_item_insert_rolls_back_new_image`
- `store::tests::failed_workspace_delete_rolls_back_items_images_and_state`
- `store::tests::workspace_properties_and_mode_roundtrip_after_reopen`
- `store_worker::tests::requests_execute_fifo_and_shutdown_drains_accepted_writes`
- `store_worker::tests::retire_stops_all_clones_but_keeps_accepted_requests`
- `store_worker::tests::write_failure_stops_queued_changes_but_reads_continue`
- `store_worker::tests::normal_add_refusals_do_not_stop_changes`
- `store_worker::tests::reply_is_sent_before_wake_and_disconnected_recipients_do_not_block_drain`
- `store_worker::tests::panic_disables_session_and_replies_to_remaining_requests`
- `store_worker::tests::open_panic_and_wake_panic_disable_session_without_restart`
- `store_worker::tests::unknown_version_is_typed_and_preserved_by_worker`
- `store_worker::tests::open_failure_is_reported_without_recreating_path`
- `store_worker::tests::image_prepare_and_decode_run_through_worker`

設計担当が実行する filter (各名前には先頭に `ref_board::` が付く):

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(/ref_board::/)'
```

実装者は指示に従い `cargo fmt` だけを実行し、cargo のビルド・テスト、アプリの起動、コミットは行わない。
指示と衝突する既存コードの前提は見つかっていない。上の TEXT 表現、内部 API の返却型、縮小フィルタ
(`fast_resize` の Lanczos3)、領域返却のページ数は P1a の実装上の選択である。

P1a の独立レビュー (2026-12-03、Codex `gpt-6.1-sol` / xhigh / read-only、実装者とは別のセッション、`5bc3b4f5f` に対して): **ACCEPT** (P1・P2 なし)。
App とつなぐ段階 (P2 以降) への申し送り:

- 画像の RGBA を上限のない channel にためない (準備の worker から store worker へは 1 件ずつ渡す)。ボードの容量を超える画像は、符号化の前に断れるようにする (今は拒否される画像も先に符号化する)。
- 任意のテストの補強 (P3): 未知の版の保持を、WAL 形式の DB (checkpoint 前の WAL に未知の `user_version` がある場合を含む) でも確かめる。

### 14.2 P1b の実装記録 (2026-12-03、ref_board のテストすべて成功、独立レビュー 5 回目で ACCEPT)

純粋な reducer・幾何・ホットキーの値とテストを追加した。App・Win32・UI・Settings・DB の
呼び出しと board スレッドの接続は無い。P1a の保存用 `model::DisplayState` は変更せず、
`board_state::RuntimeDisplayState` が `Shown { workspace, phase: Loading(ticket) | Ready }` を持ち、
`saved()` で保存用に投影する。§5.2 の単一表示・単一 Gesture・単一 modal owner を採り、
メニュー中の割り込みの組み合わせは `Open / Closing` と終了通知で除く。時間窓は使わない。

実装の一覧 (いずれも crate 内向け):

| ファイル | 公開した型・関数 |
| --- | --- |
| `src/ref_board/board_state.rs` | `Ticket`、`ShownPhase`、`RuntimeDisplayState` (`saved` / `selected`)、`Monitor` (`work_area`)、`Drag`、`CropDrag`、`CropEdit`、`Gesture`、`MenuOwner`、`ModalState`、`RequestId`、`PlaceSource`、`PlacePosition`、`PlaceRequest`、`AcceptedPlacement`、`CreationReason`、`AddResult`、`DirectHotkey`、`Command`、`Event`、`Notification`、`Effect`、`RunState`、`BoardState` (`new` / `reduce` / `display` / `mode` / `gesture` / `modal` / `run_state` / `workspaces`)、`Transition` |
| `src/ref_board/board_state_tests.rs` | reducer の状態遷移テスト (公開 API なし) |
| `src/ref_board/model.rs` | `DisplayRestore::{Stored, Corrected}` と `resolved`。`Summary.display_state` に補正結果と起動時の保存義務を持たせる |
| `src/ref_board/geometry.rs` | `Point`、`Rect` (`is_valid` / `overlaps`)、`ImageSize`、`WindowGeometry` (`is_valid`)、`CropSession`。`transformed_bounds` / `window_geometry` / `initial_placement` / `zoom_at` / `wheel_zoom` / `actual_size` / `wheel_opacity` / `enter_crop` / `commit_crop` / `cancel_crop` / `relocate_offscreen` / `dpi_changed` |
| `src/ref_board/hotkey.rs` | `Key` (`ALL` / `virtual_key` / `is_function`、Display / FromStr)、`Modifiers` (`NONE` / `new` / `ctrl` / `shift` / `alt`)、`Hotkey` (`registration`、Display / FromStr)、`HotkeyError`、`validate`、`Hotkeys` (Default / `any_enabled`) |
| `src/ref_board/mod.rs` | `board_state` / `geometry` / `hotkey` の登録とモジュール説明 |

reducer が所有する状態:

- 表示: `Empty / Hidden(ws) / Shown { workspace, phase }`。読み込み応答は現在の `Loading(ticket)` と宛先の両方が一致するときだけ採用する。
- 操作モード: P1a の `OperationMode::Movable / ViewOnly`。
- 手の操作: `Idle / Moving(Drag) / Resizing(Drag) / Cropping { edit, drag: Option<CropDrag> }`。
  開始前と現在の窓の矩形を保持するが、保存する配置を途中で更新しない。
- native modal loop: `None / Open { owner, deferred } / Closing { owner, deferred }`。
  owner は `Hotkey / Item(id)`。終了待ち中の繰り返しのキーで `CloseMenu` を重ねない。
- 初回の配置用ボード作成: 内部 `CreationState::Idle / Placing { ticket, intent, requests }`。
  連続要求はすべて保持し、作成応答で宛先を同じ作成 ID に束縛する。
  `DisplayIntent::Show / Hide` に最新の表示意図を保持し、Hide の後に Place を受けた場合は表示する。
- 終了: `Running / Stopped`。停止後の応答・入力を無視する。
- 作成順のボード ID 一覧と単調増加 ticket。選択外ボードの削除は現在の `Loading` の ticket を差し替えない。
- 表示の保存: 初期値は `load_summary` の `DisplayRestore` から復元し、`Corrected` なら初期効果で 1 回保存する。以後は `reduce` がイベント処理前後の保存用の値を比較し、
  変わったら効果の末尾に必ず `SaveDisplay` を出す。作成・削除の暗黙の保存処理には依存しない。

効果の一覧 (実行するのは後続段階の adapter):

- 表示: `CloseAllItems`、`LoadBoard`、`CreateWindows`、`CreateItemWindow`、`SaveDisplay`。
- モード・ボード管理・取り込み: `ApplyMode`、`SaveMode`、`CreateWorkspace`、`DeleteWorkspace`、`PreparePlacement`、`Notify`。
- 一時表示・手の操作: `SetWindow`、`PreviewCrop`、`RebaseDrag`、`AcquireCapture`、`ReleaseCapture`。
- メニュー: `OpenMenu`、`CloseMenu`、`DispatchDeferred`。
- 確定時の保存: `SavePlacement`、`ApplyView`、`SaveView`、`SaveCrop`、`RemoveItem`。
  view だけの変更に配置の値は含めない。切り抜きの確定は view と配置を一緒に引き渡す。
- 終了: `CancelPreparation`、`DrainStoreAndStop` (受付済みの store 書き込みを取り消さない)。

adapter の契約・実装上の判断:

- **必ず返された状態を先に据え、効果を順番に実行する**。`ReleaseCapture` の同期通知は遷移後の状態が受ける。
  `MenuClosed` が返す `DispatchDeferred` は、新しい channel コマンドより先に、一件ごとの `reduce` → 状態の設置 → 効果の実行で配送する。
  複数イベントを先に reduce して効果だけをまとめると、古い capture 解放が後の Gesture を取り消すため禁止。
- `PlaceRequest::id` は service 内で一意にし、受付時の位置・モニターと `AcceptedPlacement` の宛先を準備・追加応答まで変えずに運ぶ。
  Loaded/Added の画像・行の payload は adapter が所有し、reducer は ID の採否だけを決める。
  App から置く要求は「見るだけ」でも受ける。切り抜き中の付箋への貼り付け・ドロップは拒否する。
- 変換順は元画像の軸で反転してから時計回りに回転。切り抜き確定時の「同じ位置」は変換後の枠の左上を基準とする。
  一時縮小から元の倍率に戻すときに両辺を同時には固定できないため、この点を固定する。
  編集へ入るときは旧枠の左上を合わせ、その位置から作業領域の四辺までの余裕で一時倍率を求める。
  左上を固定したまま全画像が収まる正の倍率が存在しない場合だけ、作業領域に収まる倍率・原点へ移す。
  この場合の一時移動・縮小は保存しない。取消は元の矩形へ戻す。
- DPI は推奨矩形をそのまま採用し、回転・切り抜き後の画像幅で倍率を求める (OS の高さの丸め差を許す)。
  移動・サイズ変更中は `RebaseDrag` でポインターの基準も更新する。DPI・画面外の一時移動では配置を保存しない。
- ホットキーの保存表記は `none` または `Ctrl+Shift+Alt+Z` 形式。数字は上段と明示する `D0`〜`D9`。
  修飾順の違いは読めるが、書き出しは Ctrl → Shift → Alt に統一。大小文字違い・空白・重複修飾・対象外のキーは拒否する。
- 指示と衝突する P1a の前提は見つかっていない。Settings の保存・転送、実登録、スレッドの起床、画像の画素、store の終了 drain の実動作は P1b の接続対象外。

設計節と当初追加したテストの対応 (各名前の前に `ref_board::` が付く。初版の 37 件は設計担当が共有ランナーで実行し成功。以下は修正後の名前で、今回の修正後は未実行):

| 設計節 | テスト名 (`board_state::tests::` から) |
| --- | --- |
| §5.2-1・§5.3 表示・復元 | `display_switch_hide_and_restore_close_then_load_with_new_tickets` |
| §5.2-1・§6.1 相関 | `stale_a_b_a_loads_and_adds_during_loading_are_discarded`、`add_reply_uses_accepted_destination_after_switch_or_hide_without_reshowing`、`multiple_placements_keep_every_request_and_ready_reply_creates_each_window`、`hidden_placement_shows_at_acceptance_but_not_on_later_reply`、`deleted_destination_replies_are_discarded_and_live_refusals_notify` |
| §5.4・§6.1 作成・削除 | `empty_placement_creates_board_one_once_then_shows_and_prepares_all`、`hide_during_initial_creation_prevents_reshow_and_creation_failure_can_be_retried`、`management_creation_and_selected_or_unselected_deletion_follow_store_order`、`unselected_delete_keeps_current_loading_ticket_and_hidden_load_never_reopens` |
| §5.2-6・§7・§8 Gesture | `hide_switch_view_only_delete_shutdown_and_menu_cancel_each_gesture_before_effects`、`one_gesture_and_crop_blocks_other_items_mutations_paste_and_drop`、`view_only_rejects_paste_drop_and_item_operations_but_main_can_place`、`normal_drag_commit_saves_once_and_own_capture_changed_is_noop`、`unexpected_capture_loss_restores_move_resize_and_only_active_crop_drag`、`crop_drag_release_preserves_edit_and_confirm_is_only_crop_save`、`drop_captures_position_and_monitor_and_main_place_does_not_interrupt_crop` |
| §5.2-6・§11 DPI | `dpi_rebases_move_resize_and_commits_new_monitor_but_cancels_crop_first` |
| §9.3 modal 所有 | `menus_defer_commands_and_store_replies_until_matching_close`、`menu_key_direct_hotkeys_and_shutdown_close_menu_before_processing`、`closing_menu_emits_end_once_and_replays_fifo_across_another_menu`、`deferred_replay_preserves_each_capture_transition_boundary` |
| §9.1・§11 保存の列 | `view_changes_never_save_placement_and_middle_click_commits_both` |
| §5.3・§6.1・§10 終了 | `shutdown_cancels_preparation_drains_accepted_writes_and_ignores_late_events` |

幾何 (`geometry::tests::` から、§6.1・§7・§9.1・§11):

- `quarter_turns_swap_dimensions_and_flips_precede_rotation`
- `initial_size_fits_one_third_and_never_upscales`
- `wheel_preserves_cursor_source_point_and_middle_resets_scale_and_opacity`
- `crop_entry_preserves_frame_and_cancel_restores_original`
- `crop_commit_preserves_frame_origin_and_restores_scale_for_all_transforms`
- `offscreen_relocation_is_temporary_and_partial_overlap_stays`
- `dpi_uses_exact_suggested_rect_and_rotated_crop_width`
- `invalid_geometry_is_rejected`

ホットキー (`hotkey::tests::` から、§9.3・§16):

- `defaults_assign_only_ctrl_shift_alt_z_menu`
- `validation_requires_modifiers_only_for_letters_and_digits`
- `registration_maps_native_numbers_and_always_disables_repeat`
- `all_allowed_keys_and_modifier_combinations_roundtrip`
- `invalid_text_reserved_and_layout_dependent_keys_are_rejected`

設計担当の実行用 filter (既存の P1a も含む):

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(/ref_board::/)'
```

実装担当は指示に従って `cargo fmt` のみを実行する。ビルド・テスト・アプリ起動・コミットは行わない。
初版 (`e63eb41fc`) の ref_board 計 64 件の成功は設計担当が報告。以下の修正後のビルド・テスト・再レビュー・検収は未確認。

#### P1b 独立レビュー指摘への修正 (2026-12-03、64090e392 に反映。以下は実装時の記録)

別担当の独立レビューで出た 4 件と推奨 1 件を、設計担当の確認と修正方針に従って対応した。
Win32・App・Settings・DB の呼び出しや保存用の型は変更していない。

1. **削除要求時に宛先を失効させる (P2、§5.4・§6.1)**。
   `DeleteWorkspace` の受付時に ID を一覧から外し、選択中なら残りの先頭の `Hidden`、無ければ `Empty` にする。
   初期一覧は store の `ORDER BY sort_order,id` 順を受け取り、作成応答は FIFO 順に末尾へ追加し、削除は `retain` で順序を保つ。
   表示入口はこの一覧にある ID だけを受ける。Place は更新済みの選択に束縛し、削除済み宛先への追加応答は
   `Added / WorkspaceMissing / OverBudget` のどれでも捨てる。存続中の宛先の通常拒否だけ通知する。
   `WorkspaceDeleted` は確認だけとし、応答内の古い一覧で後の削除・作成・選択・読み込み ticket を上書きしない。
   受付時に無効な組み合わせを除けるため、削除中の状態は追加していない。
   追加テスト (`board_state::tests::`):
   `delete_request_retires_selected_board_before_reply`、
   `delete_last_board_rejects_old_display_and_placement_destination_before_reply`、
   `delete_confirmations_cannot_restore_removed_boards_or_reset_later_selection`。
   既存の `management_creation_and_selected_or_unselected_deletion_follow_store_order` を受付時の遷移と順序の検証へ更新し、
   `deleted_destination_and_budget_refusals_only_notify` は `deleted_destination_replies_are_discarded_and_live_refusals_notify` へ改名・更新した。
2. **切り抜き開始時の原点を考慮して倍率を求める (P2、§7)**。
   旧範囲の左上から四辺までの利用可能距離を、それぞれ全画像の左・右・上・下に必要な長さで割り、
   その最小値と元の倍率の小さい方を一時倍率にする。正の倍率で固定できない場合だけ位置をずらす。
   幅 800 / crop 0.25〜0.75 / x=100 の例は一時倍率 0.5 となり、無変更の確定で元の矩形と倍率へ戻す。
   追加テスト (`geometry::tests::`):
   `crop_entry_near_left_edge_reduces_scale_before_moving_frame`、
   `unchanged_crop_at_all_screen_edges_restores_rect_and_scale_with_rotation_and_flips`、
   `crop_entry_moves_only_when_no_positive_anchored_scale_can_fit`。
   左・右・上・下の各端、全 4 回転、左右・上下反転の全 4 組を計算で検証する。
3. **初回作成待ちの最新の表示意図を保持する (P2、§6.1)**。
   `CreationState::Placing` に内部 enum `DisplayIntent::Show / Hide` を持たせ、Hide は Hide、Place は Show にする。
   Show と表示トグルも同じ意図を更新する。作成応答の相関には ticket を使うが、表示可否には ticket の新旧を流用しない。
   作成応答では意図に従って表示 / Hidden を選び、どちらでも保留要求をすべて同じ新ボードへ送る。
   追加テスト (`board_state::tests::`):
   `initial_creation_place_hide_place_shows_and_preserves_both_requests`、
   `pending_creation_show_and_toggle_use_latest_display_intent`。
   Place①→Hide→Place② と Place①→Hide の両方、および Show / トグルの同等入口を検証する。
4. **極小 crop の寸法と計算結果を検証する (P3、§7・§11)**。
   幅・高さは反転前の差から計算し、回転の原点も左右 / 上下の元の境界から求める。
   反転後の境界の差や、大きな座標から極小の幅を引く計算で寸法を失わない。
   変換後の矩形、DPI・画面外の一時配置の計算結果は有限かつ寸法・倍率が正である場合だけ返す。
   追加テスト (`geometry::tests::`):
   `tiny_crops_keep_positive_dimensions_through_flips_and_rotation`、
   `geometry_rejects_overflowed_or_underflowed_scale_and_rect`。
   全回転・反転、最小の正の f64 を含む crop、倍率の無限大・ゼロと寸法の underflow を検証する。
5. **実行時の型名を明示 (推奨)**。
   `board_state::DisplayState` を `RuntimeDisplayState` に改名し、保存用 `model::DisplayState` と違って
   読み込み ticket を所有することを型の直前に 1 行で記載した。

新規テストは 10 件 (P1b 全体 47 件、P1a を含む ref_board 全体 74 件)。追加・更新したテストは実装担当では実行していない。
設計担当は上の `cargo nextest run -p mimageviewer --lib -E 'test(/ref_board::/)'` で実行する。
実装担当の確認は `cargo fmt` と差分の点検まで。今回の修正に対する独立レビューの判定は別担当が行う。

#### P1b 確認レビューの表示保存不整合への修正 (2026-12-03、未コミット・ビルドとテスト未実行)

`64090e392` の確認レビューで、未回収の管理作成応答がある場合に実行時の選択と保存値が食い違う P2 を、
設計担当が確認した。`[A], Hidden(A)` から `CreateWorkspace(B) → DeleteWorkspace(A) → Hide` を受けた後、
B の作成応答で `Empty → Hidden(B)` へ移る経路に `SaveDisplay` が無かった。

表示状態の書き換え経路 (表示・切り替え・隠す・読み込み応答・選択中の削除・管理作成応答・配置用作成応答) を洗い出した。
保存効果の不足は選択中の削除と管理作成応答にあり、保存効果の生成を各 handler から `reduce` の出口へ集約した。
不変条件は **イベント処理前後で `display().saved()` が変わったら、末尾に必ず `SaveDisplay` を 1 件出す**。
先行する作成・削除の store 側の暗黙の状態更新より後に明示保存する。投影が変わらない `Loading → Ready`、
同じボードの再読み込み、作成待ちの表示意図だけの変更、古い応答では保存を出さない。
初期 snapshot は読み込み時に選択の希望を補正した値から復元する。第 4 回の修正により、補正があれば reducer が初期効果として 1 回保存する (下記)。Deleting の状態は追加していない。

テスト用 `assert_display_save` helper は、初期 snapshot の保存値を起点に、効果列の最後の `SaveDisplay` を追い、
イベントごとの実行時の投影値との一致を検査する。既存の board_state の全イベント配送を `reduce_checked` に通して
帰納的な 1 ステップの一致を検査し、次の新規テストでは保存値をイベント列全体にわたって引き継ぐ。

- `board_state::tests::late_management_creation_after_delete_and_hide_saves_selected_board`:
  報告の入力列と遅い作成・削除応答でイベントごとの一致を検査する。保存効果は `Empty` → `Hidden(B)` の順となり、
  最後の保存値と実行時の状態が両方 `Hidden(B)` になる。
- `board_state::tests::display_save_effects_follow_projection_changes_in_major_event_sequences`:
  既存テストの主要な入力列 (表示・読み込み・配置・隠す・切り替え・選択外 / 選択中の削除、
  初回の Place① → Hide → Place② → 作成応答、隠したままの作成応答) を通し、各イベント後の最後の保存値を検査する。
  投影が変わったイベントだけ保存が 1 件、かつ末尾に出ることも検査する。

新規テストは 2 件 (P1b 全体 49 件、P1a を含む ref_board 全体 76 件)。実装担当はビルド・テスト・コミットを行わない。
並行作業の `Cargo.toml` と `src/bin/ref_board_probe.rs`・その下位モジュールは変更せず、整形は変更した reducer とテストだけに
`rustfmt --edition 2024 src/ref_board/board_state.rs src/ref_board/board_state_tests.rs` を直接実行する。
設計担当の実行用 filter は従来と同じ:

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(/ref_board::/)'
```

今回の変更後のビルド・テスト・独立レビューの判定は未確認。

#### P1b 第 3 回の確認レビュー: 通常終了時の選択の希望 (2026-12-03、以下は第 3 回の実装時の記録)

未回収の作成応答があるまま `[A], Hidden(A) → CreateWorkspace(B) → DeleteWorkspace(A) → Shutdown` を受けると、
store が B を作り、A を削除して `Hidden(B)` にした後、reducer の `SaveDisplay(Empty)` が保存される P2 を設計担当が確認した。
終了した reducer は作成応答を採用しないので、応答時の明示保存だけでは閉じられなかった。

§14 のとおり保存値を「選択の希望」とし、存在との整合は読み込み snapshot で決める。
`store.rs` に内部関数 `resolve_display_state` を追加し、`load_summary` と `delete_workspace` で共有した。
存在する選択は表示 / 非表示を維持し、それ以外は作成順の先頭の `Hidden`、ボード無しなら `Empty` を返す。
読み込みは同じ transaction の中で補正し、DB の保存値を書き換えない。削除の自動遷移はこの関数の結果を保存する。

`BoardState::new` は渡された値から初期化する作りを維持し、引数とコメントに補正済みの表示値を渡す契約を明示した。
store の返値を実際に渡すテストで、補正後の `Hidden(B)` は非表示、存在する `Shown(ws)` は読み込み中として起動することと、
初期化による `SaveDisplay` が無いことを検査する。応答の待ち合わせ・Deleting 状態・Win32 / App の接続は追加していない。

追加テスト (`store::tests::`):

- `shutdown_before_creation_reply_resolves_fifo_saved_empty_to_remaining_board`:
  reducer に報告の入力列を渡し、作成応答を捨てたまま、受け付けた効果を一時 DB の store へ FIFO で適用する。
  生の保存値が `Empty` のままでも、再オープン後の `load_summary` とその snapshot から作る reducer は `Hidden(B)` になることを検査する。
- `summary_resolves_empty_missing_and_unknown_selection_without_rewriting`:
  ボード有り / 無しのそれぞれで、empty・存在しない shown / hidden・未知値・キー欠落を検査する。
  ボード有りでは `sort_order` の優先と `id` の同順位の順を検査する。SQLite の `query_only=ON` で読み込み中の書き込みを禁止し、
  保存値が補正前の値のままであることも検査する。
- `summary_preserves_existing_shown_or_hidden_selection_without_rewriting`:
  存在する先頭以外の選択の shown / hidden と操作モードを保持し、補正済み snapshot からの初期化と保存値の非更新を検査する。

新規テストは 3 件 (ref_board 全体 79 件)。実装担当では実行していない。
変更した `store.rs` と `board_state.rs` だけ `rustfmt --edition 2024` で整形する。ビルド・テスト・アプリ起動・コミットは行わない。
設計担当の実行用 filter は従来と同じ:

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(/ref_board::/)'
```

今回の変更後のビルド・テスト・独立レビューの判定は未確認。

#### P1b 第 4 回の確認レビュー: 表示状態の書き込みを reducer に集約 (2026-12-03、未コミット・ビルドとテスト未実行)

B が存在し、生の保存値が `Empty` のとき、読み込みは `Hidden(B)` を返すが、管理作成 C が生の `Empty` を見て
`Hidden(C)` を書く P2 を設計担当が確認した。選択を決める書き込みを store と reducer がそれぞれ持っていたことが原因で、
§14 の所有規則に一本化した。store の作成・削除から表示行の更新を取り除き、解決関数は読み込みだけで使う。
表作成時の既定値以外、表示状態を書く store の入口は `set_display_state` だけとなり、reducer の `SaveDisplay` を実行する。

従来の初期化は補正後の値しか受け取らず、保存義務を判定できなかったため、pure model に enum
`DisplayRestore::Stored(DisplayState) / Corrected(DisplayState)` を追加した。`Summary.display_state` と `BoardState::new` は
この型を使う。既存の 3 引数の初期化の形は維持し、追加の bool・pending・応答待ちは作らない。
保存した文字列と補正後の正規表記を比較し、異なる場合だけ `Corrected` を返す。
読み込みは常に非更新で、reducer が `Corrected` を受けた初期効果に `SaveDisplay` を 1 件加える。
既存の保存値と一致する `Stored` は保存不要。初期効果を実行してから次のコマンドを受ける。

第 1〜3 回の削除応答待ち・作成応答前の終了・各イベントの保存効果の回帰テストは残した。
既存の純粋なイベントテストの初期 fixture は `DisplayRestore::Stored` を明示する helper を使い、
store の補正テストは読み込みが書かないことに加えて、reducer の初期保存効果を検査するよう更新した。

追加テスト:

- `store::tests::corrected_startup_then_management_creation_preserves_original_selection_on_reload`:
  生の `Empty` と B がある DB を読み、起動時の `SaveDisplay(Hidden(B))` を実行する。
  C の管理作成とその応答の後も実行時・保存値・再読み込みが B を選び、再起動時の追加保存が不要になることを検査する。
- `store::tests::create_and_delete_workspaces_never_write_display_state`:
  表示行の INSERT / UPDATE / DELETE を SQLite trigger で拒否し、Empty / Hidden / Shown の各値で作成・選択中削除・最後の削除が成功し、
  生の保存値が一切変わらないことを検査する。
- `board_state::tests::startup_correction_emits_one_save_then_events_keep_the_single_writer_invariant`:
  補正された Empty / Hidden / Shown の初期化で一回だけ保存を出し、次のイベントでも従来の保存効果の不変条件が成り立つことを検査する。

方針に合わせて書き換えた P1a のテスト:

- `delete_selected_shown_or_hidden_selects_first_remaining_hidden` →
  `delete_selected_keeps_preference_while_summary_resolves_remaining_board`。
  選択の移動を store の書き込みで行う旧期待を除き、削除後も生の保存値は不変、読み込みだけが残りの先頭 / Empty を返すことを検査する。
- `failed_workspace_delete_rolls_back_items_images_and_state` →
  `failed_workspace_delete_rolls_back_items_and_images_without_touching_display`。
  表示行を書かない削除では state 更新の失敗を注入できないため、画像行の削除失敗を注入する。
  workspace・cascade した item・画像の rollback と、生の表示保存値の不変を引き続き検査する。

新規テストは 3 件。第 1〜3 回の回帰テストは維持した。実装担当では実行していない。
変更した ref_board のファイルだけ `rustfmt --edition 2024` で整形する。cargo・ビルド・テスト・コミットは実行しない。
settings・preferences・ui_snapshot・Win32・App の変更は無い。設計担当の実行用 filter:

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(/ref_board::/)'
```

今回の変更後のビルド・テスト・独立レビューの判定は未確認。

P1b の独立レビュー (2026-12-03、Codex `gpt-6.1-sol` / xhigh / read-only、実装者とは別のセッション): 1 回目 REJECT (削除の応答待ち・画面端の切り抜き・作成待ちの表示の意図・極小の crop)、
2〜4 回目 REJECT (いずれも作成・削除と表示状態の保存の組み合わせによる、実行時と保存値の食い違い)、5 回目 **ACCEPT** (`7c6daa248`)。
2〜4 回目は同じ原因 (表示状態を store と reducer の 2 か所で決めていた) だったので、4 回目の修正で**表示状態を書くのは reducer の `SaveDisplay` だけ**にし、
store は行の変更と読み込み時の正しだけを行う形に改めた (§14)。

## 15. 実装前のスパイク (未確認事項)

| ID | 確かめること | 判断 |
| --- | --- | --- |
| S1 | DComp + D2D の付箋で、(1) 透明な画素、(2) `WS_EX_LAYERED | WS_EX_TRANSPARENT` (+ `WS_EX_NOREDIRECTIONBITMAP`) によるクリック透過、(3) 動かせる → 見るだけ → 動かせるの往復で拡張スタイルを付け外ししても描画とクリック透過が保たれること、(4) `WS_EX_NOACTIVATE` と `SW_SHOWNOACTIVATE` / `SWP_NOACTIVATE` でどの位置変更でも前面にならないこと、(5) DPI の違うモニター間の移動と、切り抜き中の DPI 変更の取消、(6) `GetMaximumBitmapSize` の値 | 成立すれば §5.5 (b)、しなければ (a) |
| S2 | owner なしの `WS_EX_TOPMOST` の窓が、ボーダーレスのゲーム (別モニター) の手前に出続けるか。排他的全画面のゲームを同じモニターに出したときの挙動 | 分けて観測し、排他的全画面の手前に出し続けることは保証しない。出なくても再試行の raise で補わない。既知の制限としてマニュアルに書く |
| S3 | `RegisterHotKey` (board の制御窓) を board スレッドで登録し、メニュー用の窓の前面化と前面の戻し (`Empty` / `Hidden` / 見るだけの間、Esc・外側のクリック・Alt+Tab で閉じたとき、続けて開いたとき)、ゲームが前面のとき・メインが隠れているときに届くか。登録の競合、解除、`MOD_NOREPEAT` | Q6 が「入れる」の場合だけ |
| S4 | board スレッドの drop target (STA、`OleInitialize`) がエクスプローラーからのドロップを受けられるか。見るだけの間に拒否できるか | 必須 |

スパイクは使い捨ての試作 (`src/bin/` の probe) で行い、製品の mIV は起動しない。実機での確認は利用者またはサブ PC で行う。

## 16. 検証計画 (実装時)

- store: 作成・保存・読み込みの往復、版の確認 (0 → 1、1、未知の版で書かない)、読めない DB で原本を変えないこと、
  transaction の単位ごとの参照の整合、全ボードを基準にした画像の削除、BLOB が欠けた行を消さないこと。
- board の状態 (純粋な reducer のテスト): `Empty / Hidden / Shown` の切り替えで付箋が全部閉じて作り直されること、
  `Gesture` が最大 1 つで、隠す・切り替え・見るだけへの切り替え・削除・終了で取り消されること、DPI の変更では `Cropping` だけが取り消され
  `Moving` / `Resizing` は続くこと、予期しない capture の喪失では移動・拡大縮小は開始前に戻り切り抜きは枠のドラッグだけが戻ること、
  切り抜き中・見るだけのドロップと貼り付けの拒否。
- 取り込みの相関: 置いた直後の切り替え・削除・隠す・A → B → A の連続切り替え・「A へ置く → A を削除 → 新しいボードを作る」で、
  結果が受付時の宛先にだけ届き、削除した宛先の分は新しいボードへ入らないこと。読み込み中に届いた追加の応答で窓が二重にならないこと。
  古い ticket の読み込みの応答が捨てられること。連続して置いた分がすべて残ること。
- 起床: 起動前に送ったコマンド、右クリックメニュー表示中に送ったコマンドが失われないこと。トレイからの最初の操作で board が起動すること。
- Gesture: 異 DPI のモニターへのドラッグが取り消されずに確定で保存されること。自分で capture を放したときに切り抜きの編集が終わらないこと。
- 合計の上限: 上限を超える追加が保存されずに通知されること。
- 終了: ドラッグを離した直後・画像を置いた直後の終了で、受け付け済みの書き込みが DB に残ること。準備中の要求は置かれないこと。
- 取り込みの画素: 既存の「編集を反映した画像をコピー」と同じ画素になること (既存テスト `edited_clipboard_pixels_match_ctrl_e_and_batch_for_each_stage_single_and_spread` と同じ形)。
  透明なし・部分的な透明・AI 拡大あり (透明が残らない)・ノイズ除去だけ (透明が残る)・見開きの各場合。既存のコピーのテストは変更しない。
- keymap: 一覧・全画面の「付箋にする」の `KeyAction` 2 つの一覧・ini 名・context・既定なし。
- ホットキーの設定: 既定 (メニューだけ割り当て)、選べるキーの一覧 (F12・記号・テンキー・Win が無いこと)、`Settings` の保存・読み込み・書き出し・取り込みの往復。
- ホットキーの寿命: 設定の確定のたびに古い登録が外れて新しい設定が登録されること。今の設定のキーと違う結果が表示されないこと。設定がすべて「なし」なら board を起動しないこと。
  メニュー表示中のメニューのキー・直接のホットキー・終了で、メニューが閉じてから処理されること。メニューを開くと進行中の手の操作が取り消されること。
- 実機: サブ PC で、配置・切り抜き・見るだけ・ボードの切り替え・再起動後の復元・モニター構成の変更。

## 17. 利用者への質問

推奨を先に書く。答えによって変わる節を右に示す。

| # | 質問 | 選択肢 (推奨が先) | 影響する節 |
| --- | --- | --- | --- |
| Q1 | 機能の名前 | 「資料ボード」/ 「ピン留め」/ ほかの名前 | 全体・UI 文言 |
| Q2 | 窓の型 | **1 画像 = 1 枠なしの窓** (Snipaste・PixPin 型) / 1 窓の中に複数の画像を並べるキャンバス型 (PureRef 型) を B1 から | §3・§4・§7 |
| Q3 | 資料ボードに置く画像 | **置いた時点の複製を mIV の中に保存** (元ファイルを移動・削除しても残る。ZIP・PDF・補正の結果もそのまま。その分ディスクを使う) / 元ファイルを参照する (容量は増えないが、移動・削除・改名で表示できなくなる。ZIP・PDF・補正の結果は扱いが複雑になる) | §5.2-3・§6・§14 |
| Q4 | 資料窓を出したまま mIV の窓を閉じたとき (トレイ常駐が OFF の場合) | **mIV と一緒に資料窓も閉じ、次に mIV を起動したときに戻す** (今の「閉じる」の挙動を変えない) / 資料窓が出ている間は、閉じてもトレイへ格納する / mIV を閉じても資料窓だけ残す (別プロセスになり、作りと更新の手順が重くなる) | §5.1・§10 |
| Q5 | 起動時に前回の表示を戻すか | **常に戻す (設定なし)** / 設定で選べるようにする / 戻さない | §10 |
| Q6 | OS 全体のホットキー (mIV が前面でなくても効くキー。表示 / 隠す、固定の解除) を最初の版に入れるか | **入れる。ただし既定は未割り当てで、利用者が割り当てたときだけ有効** / 後の版にする | §8・§9.2・§15 S3 |
| Q7 | 固定モード (クリックが通り抜ける) を解除する入口 | **メインのメニュー + トレイのメニュー (+ Q6 のホットキー)** で足りる / 資料窓にマウスを載せて一定時間待つと一時的に解除、のような別の入口も欲しい | §8 |
| Q8 | 「常に手前」の単位 | **ワークスペースごと** / 資料窓ごと (PixPin 型。状態の組み合わせが増える) | §5.2・§8 |
| Q9 | 一覧・全画面から置く画像 | **既存の「編集を反映した画像をコピー」と同じ焼き込む段・同じ合成** (コピーの「焼き込む段」の設定に従う。資料ボードではクリップボード向けの最後の下地色の合成はせず、透明を残す。ただし実際に AI 拡大が適用された画像は透明が残らない) / 元画像そのまま / 置くときに選ぶ / 資料ボード専用の焼き込む段の設定を設ける | §6.1 |
| Q10 | <kbd>Delete</kbd> で資料窓を外すときの確認 | **確認しない** (ワークスペースの削除だけ確認する) / 毎回確認する / 確認せず、直前に外した 1 つを戻せるようにする | §9.1 |
| Q11 | 長辺の上限を超える画像を置くとき | **上限に縮めて保存する** (縮小は後から戻せない) / 置かずに理由を通知する。→ 回答: 縮めてよい、上限は 8192 px | §6.3 |
| Q12 | 資料ボードの保存に失敗したとき (まれ) | **通知して、そのセッションは資料ボードの変更を止める** (表示・隠す・切り替えはできる。保存済みの内容は残るが、失敗した操作と書き込み待ちだった操作は保存されないことがある) / 通知して、そのまま操作を続けられる (失敗の後の操作も保存されないことがある) | §14 |
| Q14 | 付箋ボードのメニューのキーの既定 (OS 全体のキーは、Word などほかのアプリの同じキーの操作も横取りする) | **<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Alt</kbd>+<kbd>M</kbd>** (M = mIV。Windows の標準の一覧に無く、mIV の既定の割り当てにも無い。Ctrl+M は mIV の隠蔽加工モード、Win+M は OS が使用) / <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Alt</kbd>+<kbd>F</kbd> (DataGrip と重なる) / <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>F</kbd> (Word の脚注の挿入と重なる) | §9.3 |
| Q13 | 1 つのワークスペースに置ける画像の量 | **表示用の素材の合計に上限 (仮に 2 GiB) を置き、超える追加は置かずに通知する** / 上限を置かない (ゲームと同時に使うと GPU メモリが足りなくなることがある) | §5.5 |

### 17.1 利用者の回答 (2026-12-02)

| # | 回答 |
| --- | --- |
| Q1 (1 回目) | 名前の候補の提案を求められた |
| Q2〜Q4 | 推奨どおり (1 画像 = 1 窓、置いた時点の複製を保存、mIV を閉じたら資料窓も閉じて次の起動で戻す) |
| Q5 | 推奨どおり (起動時に前回の表示を常に戻す。設定なし) |
| Q1 (2 回目、決定) | **付箋ボード** (1 枚 = 付箋、集まり = ボード)。利用者の案「付箋」と「ボード切り替えが分かりやすい」を合わせた |
| Q6 | **最初の版に入れる**。ホットキー 1 つで小さなメニューを出す形、**既定で割り当てる**。加えて、フォーカスを奪うと困るゲーム (全画面表示のアプリなど) のために、各操作を直接実行するホットキーを**既定なし**で操作カスタマイズから割り当てられるようにする (§9.3) |
| Q14 (2026-12-03) | メニューのキーの既定は **Ctrl+Shift+Alt+Z** (最初は Ctrl+Shift+Alt+M と決めたが、第 8 回のレビューで Premiere の「すべてのマーカーを消去」と重なると分かり、利用者が変更)。Ctrl+Shift+Alt+英字を主要なアプリの公式の一覧で調べた結果 (共有ノート `ref-board-975-hotkey-conflicts.md`): N 7 件、H 7 件、M 6 件、F 3 件、Q・Z 0 件 (調べた範囲で見つからなかっただけで、空いている証明ではない)。どの文字も Lightroom Classic・After Effects・Illustrator のどれかとは重なりやすい |
| Q6 追補 (2026-12-03) | ホットキーは操作カスタマイズではなく**専用の設定**にする。**mIV の操作より優先し、競合は検出しない** (普段使わない修飾キーの組み合わせを選ぶ前提で、競合は利用者の責任) |
| Q7 | 操作の状態の名前は **「見るだけ」/「動かせる」**。戻す入口はホットキーのメニュー・直接のホットキー・メインのメニュー・トレイ (§8)。マウスを載せて待つと一時的に解除する入口は作らない |
| Q8〜Q10 | 推奨どおり (常に手前はワークスペースごと、コピーと同じ焼き込みの段、Delete は確認しない) |
| Q11 | 縮めてよい。**上限は mIV と同じ 8192 px** (§6.3 を変更) |
| Q12・Q13 | 推奨どおり (保存に失敗したらそのセッションは変更を止める、合計の上限を置き超える追加は置かない) |

## 18. 独立レビューの記録

### 第 1 回 (2026-12-02、Codex `gpt-6.1-sol` / xhigh / read-only、第 1 版 `70d903041` に対して)

判定: **ACCEPT WITH CHANGES**。専用スレッド・単一の store・取り込み時の複製という基本構造は妥当、P1 を解消してから実装へ。
「detached の述語・viewport 経路に全く影響しない」という断定には**同意しない** (管理ダイアログの modal 登録が detached の起動可否に効く)。
その登録は症状パッチではなく構造的な追加と判断。

| 指摘 | 内容 | 対応 (第 2 版) |
| --- | --- | --- |
| P1-1 | `flattened_rgba` を省いても AI 処理の入力で背景が合成され透明は残らない。準備は `bake_stage_clipboard` に従うので「今見えているもの」とは限らない | コードで確認 (`src/ai/final_pipeline.rs` の `final_ai_input`、`src/ui_fullscreen.rs` の `bake_stage_clipboard`)。§6.1 を「コピーと同じ段・AI では透明なし」に改め、Q9 を改訂 |
| P1-2 | 非同期の取り込み結果の宛先と採用条件がない。既存コピーの「最後の 1 件だけ」を流用すると連続して置いた分が欠ける | §6.1 に要求ごとの相関 (受付時に宛先を決める、削除済みなら捨てる、非表示なら保存だけ) を追加。§16 に検証 |
| P1-3 | 「確定時に保存済み」は、待たない書き込みでは成り立たない。通常の終了で失う | §10 に終了の順序 (受付を閉じる → 取消 → board 終了 → store の drain) を追加。§5.2-4 を改訂 |
| P1-4 | 既存の準備は UI スレッドで DB 読み出しに到達する | コードで確認 (`book_baked_edit_snapshot` が `conceal_db` 等を読む)。§6.1 に準備の分割を追加し、既存のコピーも載せ替える |
| P2-5 | `Off | Shown` では隠した後の戻り先が無い。起動の判断に DB の読みが要る | `Empty | Hidden(ws) | Shown(ws)` に改め、起動は store worker の読みで決める (§5.2-1・§5.3)。操作の状態を全体で 1 つと明記 |
| P2-6 | 起床・初期化前の要求・終了・panic・OLE の契約が無い | §5.3「起動・起床・終了の契約」を追加 |
| P2-7 | 切り抜き・ドラッグの終端が一部しか無い | §5.2-6 の `Gesture` 1 つにまとめ、取消の場面を列挙。§7・§11 に反映 |
| P2-8 | 1 つの `KeyAction` に 2 つの context は指定できない | コードで確認 (`KeyAction::context()` は単一)。§9.2 を `Grid` / `FsImage` に分割 |
| P2-9 | 凍結ルールが完全に非該当とは言えない | §13 を改訂 (構造的な追加として記録する) |
| P2-10 | 16384 は一律の上限でも予算でもない | §5.5 にメモリの方針、§6.3 に保存の上限 16383 と Q11 |
| P2-11 | transaction・参照の整合・GC の範囲・版の確認・vacuum が未定義 | §14 に追加 |
| P2-12 | 保存する配置と一時的な矩形の境界がない | §11 で分けた |
| P3-13 | 保存とプライバシーの説明 | §12 のマニュアルの行、Q11・Q12 を追加 |

### 第 2 回 (2026-12-02、同じ Codex セッションを継続、第 2 版 `710a3e718` に対して)

判定: **ACCEPT WITH CHANGES**。基本構造は支持。P1 (素材の snapshot・宛先の identity・Gesture の遷移) を直すまでは実装開始不可。
§13 の限定した主張 (modal 登録は既存の入力所有の境界への構造的な追加で、症状パッチではない) は**確認された**。
第 1 回の指摘の状態: P2-8・P2-9・P2-11 は resolved、ほかは partly (下の今回の指摘へ引き継ぎ)。

| 指摘 | 内容 | 対応 (第 3 版) |
| --- | --- | --- |
| P1-1 | ページのキーと存在の印だけでは既存のコピーの捕捉 (補正レイヤー・注釈・crop・LUT・隠蔽設定・PDF パスワード等) を代替できない。後から DB を読むと受付後の編集が入り、既存のコピーの「準備後の crop の変更が旧要求に入らない」を保てない | 外部ツールへの受け渡し (§1.329) が同じ境界を既に持つことをコードで確認 (`src/external_tool.rs` の `ExternalRequestSnapshots`、ui-responsiveness §2.1.1)。§6.1 をその境界と時点の意味に揃え、**既存のコピーは載せ替えない**。共有する型は P0 で確定し単独でレビュー |
| P1-2 | `INTEGER PRIMARY KEY` は削除した最大 ID を再利用し、削除した宛先と新しい宛先を取り違える。読み込みの応答にも採用条件が必要 | `AUTOINCREMENT` (§14)、読み込みの ticket (§5.2-1)、読み込み中の追加応答の扱い (§6.1) |
| P1-3 | DPI の変更で全 Gesture を取り消すと異 DPI へのドラッグが途切れる。自分で放した capture でも `WM_CAPTURECHANGED` が来る | §5.2-6 を改訂 (DPI は Cropping だけ取消、状態を先に遷移させてから放す、予期しない喪失だけ取消、切り抜きの区間と枠のドラッグを分ける) |
| P2-4 | 未起動の board へのトレイからの送信、native modal loop で失われる `PostThreadMessageW` | §5.3 (送り口を 1 つにして未起動なら起動、message-only の制御窓へ `PostMessageW`、ホットキーも制御窓、OS の移動の modal loop は使わない) |
| P2-5 | `Hidden(A)` の削除、`Empty` からの最初の作成 | §5.4 |
| P2-6 | 取消と drain の境界、join の owner | §10 (`RefBoardProcessOwner`、`DepthExportProcessOwner` と同じ分担)、§6.1 |
| P2-7 | 「失われるのは 1 回だけ」は保証できない | §14 と Q12 の推奨を「変更の受付を止める」に変更 |
| P2-8 | 合計の資源量と準備の並列数が無制限 | §5.5 の合計上限、§6.1 の準備 worker 1 本、Q13 |
| P2-9 | 稼働中の DB のコピーは一貫しない | §12 (完全に終了してからコピー) |
| P3-10 | 透明が失われる条件の書き方が広すぎる | §6.1・Q9・§16 を「実際に AI 拡大が適用された場合」に |

### 第 3 回 (2026-12-02、同じ Codex セッションを継続、第 3 版 `9dbea4e94` に対して)

判定: **ACCEPT WITH CHANGES** (新しい P1 なし、P2 が 2 件、P3 が 2 件)。
第 2 回の指摘の状態: P1-2・P1-3・P2-4・P2-5・P2-6・P2-7・P2-9・P3-10 は resolved、P1-1・P2-8 は partly (下の今回の指摘へ)。
外部ツールの境界を資料ボードへ再利用することは**実現可能** (`render_materialize_page` は `ColorImage` を返し、Ctrl+E と同じ内部の合成器に届く。
DB の read-only 接続は worker が開くので UI スレッドの DB I/O は増えない) と確認された。§13 の限定した主張にも引き続き同意。

| 指摘 | 内容 | 対応 (第 4 版) |
| --- | --- | --- |
| P2-1 | 外部ツールの経路は crop・回転・注釈などを context から捕捉せず worker が DB から読む。設計書の「context の素材は受付時点」はコードと一致しない。焼き込む段は外部ツール用の設定を使っている | コードで確認 (`src/materializer.rs` が回転・消しゴム・補正レイヤー・隠蔽・注釈・crop を DB から読む)。§6.1 に分担の表を置き、右の列は worker が読んだ時点の値と明記。焼き込む段を引数にし AI の材料を段に応じて捕捉 |
| P2-2 | 合計の上限が表示中のワークスペースにしか効かず、非表示の宛先への追加を保存前に拒否できない | §5.5・§14: store の追加の transaction の中で、宛先の全 item を基準に検査。通常の受付の拒否として扱う |
| P3-3 | 古い記述 (`hWnd = NULL`、コピーの載せ替え、§16 の Gesture、常駐の資源) | 修正 |
| P3-4 | 「失われるのは失敗した操作だけ」は限定しすぎ | §14・Q12 を「commit 済みは残る、失敗した操作と書き込み待ちの操作は保証しない」に |

### 第 4 回 (2026-12-02、同じ Codex セッションを継続、第 4 版 `bfffb7f66` に対して、第 3 回の 4 件の確認だけ)

判定: **ACCEPT**。P2-1・P2-2・P3-3・P3-4 はすべて resolved、差分で新たに入った設計上の問題はなし。
外部ツールの既存の挙動を保ったまま素材の読み込みと画素の出力を共有する単位 **P0 の実装に着手してよい**。実装後の独立レビューで共有境界を確かめる。

設計担当 (ClaudeCode) は各回の指摘を該当コードで確かめてから反映した。実装の開始は §17 の利用者の回答の後とする。

### 第 5 回 (2026-12-03、同じ Codex セッションを継続、名前の変更と §9.3 を加えた第 5 版 `c41228af2` に対して)

判定: **ACCEPT WITH CHANGES** (新しい P1 なし)。名前の変更と保存の上限 8192 px に問題なし。`GlobalHotkey` を設定上の分類として加え、実行を board に渡す構造は妥当。
新しい割り当てを強制的に拒否する判断も妥当。P0 の着手判定は変わらない。

| 指摘 | 内容 | 対応 (第 6 版) |
| --- | --- | --- |
| P2-1 | 既定 Ctrl+Alt+F は Word の脚注の挿入を横取りする (登録の競合として検出されない)。一部の配列では AltGr = Ctrl+Alt | Q14 を未決定に戻し、候補と横取りの説明を付けて利用者に確認 |
| P2-2 | 今の `Chord` は Win を表せない。Enter / テンキー Enter など同じ VK の物理キーを区別できない | コードで確認 (`Chord::Key` は ctrl / shift / alt だけ)。§9.3 に割り当てられるキーの集合 (Win・記号・テンキーを除外、F12 は修飾付きも除外) |
| P2-3 | 今の Hard 競合も警告で、文脈の重なりは画面の所属で判断。強制拒否には共通の検証と全経路への適用が要る。新しい既定と既存の割り当ての重なり | コードで確認。§9.3 に共通の検証関数 (OK・取り込み・復元・MCP)、既存の割り当てを優先する規則 |
| P2-4 | 登録済みのキーは OS が先に取るので、操作カスタマイズで記録できない | 画面を開いている間は登録を外し、OK / 取消で確定分を登録 |
| P2-5 | message-only の制御窓は前面にできない。前面の戻しを無条件にすると利用者の選択を取り消す | メニュー用の top-level 窓、戻すのは条件付きで 1 回 |
| P2-6 | メニューと `Gesture`・modal loop の所有 | modal loop は 1 つ、開く前に取消、表示中のコマンドは閉じてから (メニューのキー・直接のキー・終了は `EndMenu`) |
| P2-7 | 送信・登録・結果の表示の非同期の契約 | 実効の割り当てに版、全経路から同じ送信、board が登録を所有し旧登録を解除、版の一致する結果だけ表示 |
| P3-8 | 登録の失敗を一律「他のアプリが使用中」とするのは不正確 | 「登録できません」+ ログ |
| P3-9 | 旧記述 | §9.2・S1・§16・§17.1 を修正 |

### 第 6 回 (2026-12-03、同じ Codex セッションを継続、第 6 版 `91d485943` に対して、第 5 回の確認)

判定: **ACCEPT WITH CHANGES** (新しい P1 / P2 なし)。P2-1〜P2-3・P2-5〜P2-7・P3-8・P3-9 は resolved。

| 指摘 | 内容 | 対応 (第 7 版) |
| --- | --- | --- |
| P2-4 (未解消) | 一時的に外す送信の直後に入力すると、まだ OS に取られうる。外し終わる前に記録を始めない契約が要る | §9.3: board が適用済みを公開し、確認するまで「押して入力」を無効 (`keyboard_capture_blocked` に接続) |
| P3 (新規) | 登録の失敗の通知が抜け、起動時の失敗に気づけない | §9.3: 前面を奪わない通知を戻した |

Q14 の候補の既知の重なり (Codex の調べ、公式のショートカット一覧): Ctrl+Shift+Alt+F = DataGrip のデータベース全文検索、Ctrl+Alt+F = Word の脚注の挿入、
Ctrl+Shift+F11 = Word のフィールドのロック解除。Ctrl+Alt 系は配列によって AltGr の文字入力とも重なりうる。Microsoft 日本語 IME の公式一覧には 3 候補と同じ割り当てはない。

### 第 7 回 (2026-12-03、同じ Codex セッションを継続、第 7 版 `7b7fa05f0` に対して、第 6 回の確認)

判定: **ACCEPT (設計全体)**。P2-4・P3 は resolved、差分で新たに入った問題はなし。Q14 の既定のキーは利用者の判断として残す。

### 第 8 版の簡素化 (2026-12-03、利用者の指示)

利用者の指示で、ホットキーを操作カスタマイズ (keymap) から外し、環境設定の専用の設定にした。競合は検出しない。
これにより、第 5〜6 回の指摘への対応のうち、`GlobalHotkey` の文脈の追加、強制拒否の共通の検証関数 (取り込み・復元・MCP への適用)、
新しい既定と既存の割り当ての優先の規則、操作カスタマイズ中の登録の一時解除と「外し終わるまで記録しない」は**不要になり削除した**。
キーを押して記録する欄をやめ、修飾キーのチェックとキーの選択にしたことで、記録中に OS にキーを取られる問題そのものが起きない。
残したもの: 選べるキーの集合、board が登録を所有し旧登録を解除する手順、結果の snapshot、登録の失敗の通知、メニューの窓と前面、メニューと手の操作の所有。

### 第 8 回 (2026-12-03、同じ Codex セッションを継続、ホットキーを専用の設定にした第 8 版 `01a040197` に対して)

判定: **ACCEPT WITH CHANGES** (新しい P1 なし、P2 が 1 件)。keymap の仕組みの撤去は整合している。`Settings` に置くことは、
全体差し替え (`overwrite_non_preferences_from` に加えない)・設定の転送 (分類と値の検証を明示的に加える)・MCP (`set_settings` は `apply_preferences_dialog` を通る) と両立する。

| 指摘 | 内容 | 対応 (第 9 版) |
| --- | --- | --- |
| P2 | 選ぶ形の画面だけでは「英数字には修飾キーが必要」を守れない (修飾を全部外す、取り込み・MCP は画面を通らない) | §9.3: 有効な値を型と 1 つの検証の関数で定義し、画面・取り込み・MCP・DB の読み込みのすべてで使う |

Ctrl+Shift+Alt+M の既知の重なり: Premiere (すべてのマーカーを消去)、Excel の Python の結果表示の切り替え。利用者の「競合は利用者の責任」の決定と整合するので、既定は変えない。

### 第 9 回 (2026-12-03、同じ Codex セッションを継続、第 9 版 `9c4181a38` に対して、第 8 回の確認)

判定: **ACCEPT (設計全体)**。第 8 回の P2 は resolved、差分で新たに入った問題はなし。
