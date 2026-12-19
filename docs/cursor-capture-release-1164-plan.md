# §1.1164 捕捉を外した直後のポインタの持ち主 (設計)

状態: 設計 (2026-12-19)。正本の不具合は `docs/next-release-backlog.md` §1.1164。

## 1. 観測と経路

観測者: サブ PC2 の Claude (記録入りの確認用ビルド `diag/1164-panel-close` @ 042a4e245、
`C:\home\mimageviewer-subpc\diag1164\results\`)。24 試行中 11 回、動画の全画面で左パネルの
文字起こしの行を押して離すと、カーソルがパネルの中にあるのにパネルが閉じた。閉じた 11 回はすべて同じ順番だった。

1. 押すと HUD が捕捉する。pump の batch は `Explicit{establishes_target:true}` で `CapturedHud`。
2. 離すと HUD の wndproc が `ReleaseCapture` し、`WM_CAPTURECHANGED` で `CursorOwnership(CaptureLost)` を送る。
   同じ drain の batch は `[Hud Explicit{establishes_target:false}, Hud CaptureLost]`、`local_capture=None`。
   `reduce_cursor_routing_batch` は `current.is_captured() && routed の sequence == 0` の分岐で `Unknown` を返す
   (`src/video/native_cursor.rs`)。
3. pump の観測 (`observe_window`) は `cursor_input_owned=false` を出す。render の `cursor_polling_tick`
   (`src/video/native_presenter/render_core.rs`) は `in_range = cursor_input_owned && client rect の内側` なので、
   カーソルが (150,202) で内側にあっても範囲外として合成の `MouseLeave` を流す。受け手
   (`NativeEvent::MouseLeave`) も `has_hud && cursor_input_owned` のときだけ無視するので素通りし、
   `pointer_pos=None` → 左パネルのラッチが `PointerMissing` で落ちる → HUD の region が 0 になる。
4. 20〜40 ms 後、region が変わったため OS が presenter へ位置不変の `WM_MOUSEMOVE` を送り、持ち主は
   `Presenter` に戻る。しかしパネルはもう閉じている。閉じたり閉じなかったりするのは、render の 50 ms 周期の
   確認がこの「不明」の間に当たるかどうかの競争。

## 2. 壊れている前提

`CursorRoutingState::Unknown` に次の 2 つが混ざっている。

- (A) カーソルが presenter・HUD のどちらの上にも無い (OS の `WM_MOUSELEAVE` で分かった、追跡に失敗した、
  遷移の直後でまだ何も来ていない)。
- (B) 自分の窓が捕捉を外した直後で、カーソルはまだその窓の上にあり得る。次の移動か離脱の通知を待っている。

さらに観測は bool (`cursor_input_owned`) に潰れていて、render は (B) を「外へ出た」と読む。

## 3. 採らない手

- **`WindowFromPoint` で捕捉の解除時にカーソルの下の窓を決める (候補 a の素直な形)。** 2026-08-02
  (e1940617b) に、pump から `WindowFromPoint` を呼ぶと別プロセスの VST の編集画面へ `WM_NCHITTEST` を
  同期で送り UI が固まった経緯があり、`docs/video-architecture.md` が「cursor ownership 判定には同期
  hit-test を使わず、`WindowFromPoint` / `SendMessage` はこの経路へ導入しない」と決めている。
  client rect の幾何で決める手も、同じ rect の上に VST の編集画面が乗る場合に誤る (同じ経緯)。
- **捕捉を外した窓をそのまま「持ち主」に戻す (`CapturedHud` → `Hud`)。** カーソルが外部の窓の上で
  離された場合 (VST の編集画面の上でドラッグを終えた等)、OS の離脱通知が届くまでの 1 drain の間、
  離しの `Explicit` が活動として扱われ `SetCursor` が走り、外部の窓のカーソルを上書きする。
  「持ち主を失ったら書かない」という既存の決まりに反する。
- 猶予の時間・遅延・再試行・パネル側でラッチを保つ手 (症状パッチ)。

## 4. 設計

捕捉を外した直後を独立した状態 (B) として表し、その状態の終わりを OS の離脱通知と次の移動に決めさせる。
同期の hit-test は使わない。

### 4.1 OS に「その窓の上に無い」を答えさせる

presenter (`src/video/native_window.rs`) と HUD (`src/video/native_window_host/hud_window.rs`) の
`WM_CAPTURECHANGED | WM_CANCELMODE` で、今の `CaptureLost` の送信と後始末 (合成のボタン離し) の後に、
自分の HWND の `TrackMouseEvent(TME_LEAVE)` を張り直す。

- カーソルがその窓の上に無ければ、OS は直ちに `WM_MOUSELEAVE` を post する (TRACKMOUSEEVENT の仕様)。
  これが既存の `CursorOwnership(Leave)` になり、持ち主は (A) の `Unknown` へ進む。OS は window region
  (`SetWindowRgn`) と z 順を自分で判断するので、VST の編集画面の上で離した場合も正しく離脱になる。
- 上にあれば何も来ない。次の `WM_MOUSEMOVE` (OS が region・捕捉の変化で送る位置不変の移動を含む) で確定する。
- 張り直しに失敗したら `CursorOwnership(TrackingFailed)` を送る (既存の `WM_MOUSEMOVE` と同じ扱い)。
- HUD の `mouse_tracking` の鏡は、張り直しの成否に合わせる (今は後始末で `false` にするだけで、OS 側の
  登録は残っていることが記録で見えている: 捕捉解除後に HUD の移動が無いまま `Leave` が届いた)。
- HUD の `WM_MOUSELEAVE` は今も egui へ流さない (cursor の持ち主の edge だけ送る)。張り直しで
  「捕捉の喪失が `MouseLeave` を作らない」という HUD の決まりは崩れない。presenter の `WM_MOUSELEAVE` は
  今も egui へ汎用の `MouseLeave` を流すが、それは今の (A) の経路と同じ。

### 4.2 routing の状態を増やす

`CursorRoutingState` に `ReleasedPresenter` / `ReleasedHud` を足す。意味は「この窓が捕捉を外し、
離脱の追跡を張り直した。カーソルはまだこの窓の上にあり得るが、確定していない」。

`reduce_cursor_routing_batch` の規則:

- `local_capture` が `Some(src)` なら `Captured(src)` (今と同じ)。
- `Move(X)` と `Explicit{establishes_target:true}`(X) は X を確定の候補にする (今と同じ)。
- `CaptureLost(X)` は、その時点の候補の窓が X のとき、候補を「X、未確定 (Released)」にし、sequence を進める。
  候補が別の窓なら何もしない。**今のように X を無効にしない。**
- `Leave(X)` / `TrackingFailed(X)` は、候補が X ならそれを消す (今と同じ。Released でも同じ)。
- `Captured(S)` のまま drain が終わり、`local_capture=None` で、S の `CaptureLost` も新しい移動も無い
  (捕捉が edge 無しで消えた) ときは `Unknown` (今と同じ)。
- 最後に、候補が確定なら `Presenter`/`Hud`、未確定なら `Released*`、無ければ `Unknown`。
- タッチの `Cancel` は今は `CaptureLost` に写しているが、これは捕捉の解除ではなく stream の取消なので、
  新しい種類 (例: `TouchCanceled`) に分け、今の無効化の意味 (候補が X なら消す) を保つ。

同じ drain で押して離した場合 (`[down establishing, up, CaptureLost]`、開始は `Hud`) も `ReleasedHud`
になる (今は `Unknown`)。

### 4.3 観測を型で渡す

`CursorInputOwnership` を 3 値にする: `Unknown` / `Released` / `Owned`。

- `CursorRoutingState::input_ownership()` は `Released*` に `Released` を返す。
- auto-hide の reducer (`CursorAutoHideReducer`) と `apply_cursor_icon` の門は `Owned` のときだけ
  カーソルを書く。`Released` は今の `Unknown` と同じ扱い (隠さない・書かない・外部の `WM_SETCURSOR` に任せる)。
- `NativeWindowObservation.cursor_input_owned: bool` を型 (`cursor_input: CursorInputOwnership`) に替える。
  - `cursor_polling_tick`: `in_range = cursor_input != Unknown && client rect の内側`。`Released` で内側なら
    合成の離脱を流さない。外側なら今どおり流す。
  - `NativeEvent::MouseLeave` の受け手: 無視するのは今どおり `has_hud && cursor_input == Owned` のときだけ。
    `Released` で届いた離脱 (rect の外側への合成の離脱、presenter の本物の `WM_MOUSELEAVE`) は受け取る。
- health の記録 (`native_window_health.rs`) は bool の `Owned` を保ちつつ、ログに型の値を出す。

### 4.4 状態の組み合わせ

`Released` は、OS の離脱通知 (上に無ければ直ちに来る) か、次の移動で必ず終わる。カーソルが動かず
窓の上にあり続ける間だけ続き、その間は実際に窓の上にある。新しい時間・猶予・再試行は無い。

| 状況 | 今 | 新 |
| --- | --- | --- |
| HUD のパネルで押して離し、カーソルは HUD の上 | Unknown → 合成の離脱 → パネルが閉じ得る | ReleasedHud → 合成の離脱なし → 次の移動で Hud |
| HUD で押して presenter の上で離す | Unknown → presenter の移動で Presenter | ReleasedHud → HUD の離脱通知で Unknown → presenter の移動で Presenter |
| HUD で押して rect の外・別モニタで離す | Unknown → 合成の離脱 | ReleasedHud → HUD の離脱通知で Unknown。rect の外の判定でも合成の離脱 |
| HUD で押して VST の編集画面の上で離す | Unknown、カーソルを書かない | ReleasedHud (書かない) → HUD の離脱通知で Unknown |
| presenter のドラッグを離す | Unknown | ReleasedPresenter → 上なら次の移動で Presenter、HUD の上なら presenter の離脱で Unknown → HUD の移動で Hud |
| 張り直しに失敗 | — | TrackingFailed で Unknown (今の Unknown と同じ) |
| WM_CANCELMODE (捕捉していない) | 候補を無効化して Unknown | 候補を Released にして張り直す。上なら次の移動で確定、無ければ離脱で Unknown |

## 5. 触る所 (同型の入口)

- `src/video/native_cursor.rs`: 状態・reducer・`CursorInputOwnership`・auto-hide reducer。
- `src/video/native_window_pump.rs`: `cursor_routing_event_for_epoch` (タッチの Cancel の写し替え)、
  `observe_window`、`apply_cursor_icon` の門。
- `src/video/native_window_host.rs`: `NativeWindowObservation`。
- `src/video/native_window.rs` / `src/video/native_window_host/hud_window.rs`: `WM_CAPTURECHANGED | WM_CANCELMODE`
  の張り直し。
- `src/video/native_presenter/render_core.rs`: `cursor_polling_tick` の `in_range`、`MouseLeave` の受け手、
  `window_observation` を使う他の所 (全部を列挙して型に合わせる)。
- `src/video/native_window_health.rs`: 記録。
- `docs/video-architecture.md`: 「capture 喪失で `Unknown` に戻し」を新しい規則に書き換える。

F12 の別ウィンドウ・複数ウィンドウの動画も同じ pump と wndproc を使う。detached の述語・viewport 経路
そのものには触れない (pump の cursor routing と native window の wndproc だけ)。

## 6. テスト

- reducer (純粋関数): 観測された batch (`CapturedHud` + `[Hud up, Hud CaptureLost]`) → `ReleasedHud`。
  presenter の両順 (今の `self_release_capture_returns_to_unknown_...` を置き換え) → `ReleasedPresenter`。
  同じ drain の押して離す → `ReleasedHud`。`Released` + `Move(S)` → S、`Move(他)` → 他、`Leave(S)` / `TrackingFailed(S)` →
  `Unknown`、`Leave(他)` → `Released` のまま。`CaptureLost` の後の `TrackingFailed` → `Unknown`。
  edge 無しで捕捉が消える → `Unknown`。タッチの取消 → 今どおり無効化。
- auto-hide reducer: `Released` ではカーソルを書かず隠さない。`Released` → `Owned` で今の `Unknown` → `Owned` と同じ復帰。
- render (handler-level): `cursor_polling_tick` が、`Released` + 内側 + overlay にポインタありで `MouseLeave`
  を積まない、`Unknown` + 内側では積む (今の挙動)、`Released` + 外側では積む。`MouseLeave` の受け手が
  `Released` で `pointer_pos` を消す、`Owned` で無視する。可能なら、ラッチが `PointerMissing` で落ちない
  ことまで (左パネルを開いた overlay で、観測を `Released` にして tick を回す)。
- wndproc (handler-level): presenter・HUD の `WM_CAPTURECHANGED` / `WM_CANCELMODE` が `CaptureLost` の後に
  離脱の追跡を張り直す (HUD の鏡が true)、失敗時に `TrackingFailed` を送る。実 HWND のテストの仕組みがあればそれを使う。

まれな失敗は割り切り (ログ + 既存の Unknown への倒し)。v6.4 に入れる (2026-12-19 利用者決定) ため、
直すのはふつうの操作で起きる P1・P2 だけにする。まれな組み合わせと P3 は割り切り、レビューで出たら
この節に書き足す。

## 7. 実機での確かめ

サブ PC2 に §1.1164 と同じ手順 (`brief-1164.md`) を、直したビルドで頼む。24 試行で閉じないこと、
presenter の上・rect の外・VST の編集画面の上で離したときにカーソルとホバーが今どおり戻ること。
