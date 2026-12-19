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
  (e1940617b) の前の Stage 5 で、pump から 8 ms ごとに `WindowFromPoint` を呼ぶ形が UI の固まりと
  同時に起き、差し戻された (固まりの原因はその時点で確定していない)。以後 `docs/video-architecture.md` が
  「cursor ownership 判定には同期 hit-test を使わず、`WindowFromPoint` / `SendMessage` はこの経路へ導入しない」
  と決めている。この決まりを破ってまで使う理由が無い (OS の離脱通知で同じ問いに答えられる)。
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
**`WM_CAPTURECHANGED` で `lParam` (捕捉を得る窓) が NULL のとき** (= 自分の `ReleaseCapture`) だけ、
今の `CaptureLost` の送信と後始末 (合成のボタン離し) の後に、自分の HWND の `TrackMouseEvent(TME_LEAVE)` を張り直す。

- `WM_CANCELMODE` は捕捉解除の完了通知ではなく、捕捉していなくても届く。これは今の意味 (候補の無効化) の
  `CursorOwnership(Canceled)` を送り、`WM_CANCELMODE` の処理の中では張り直さない。後続の `DefWindowProcW` が
  捕捉を外せば、その `WM_CAPTURECHANGED` (lParam NULL) の処理では張り直すが、候補はもう無いので reducer は
  `Unknown` のまま (`Canceled` → `CaptureLost` で候補は復活しない)。
- `WM_CAPTURECHANGED` で `lParam` が NULL でない (別の窓へ捕捉が移った) ときも `Canceled` を送り、張り直さない。
  移った先が自分の presenter / HUD なら、その窓の押下・移動が候補を作る。

- カーソルがその窓の上に無ければ、OS は直ちに `WM_MOUSELEAVE` を post する (TRACKMOUSEEVENT の仕様)。
  これが既存の `CursorOwnership(Leave)` になり、持ち主は (A) の `Unknown` へ進む。OS は window region
  (`SetWindowRgn`) と z 順を自分で判断するので、VST の編集画面の上で離した場合も正しく離脱になる。
- 上にあれば何も来ない。次の `WM_MOUSEMOVE` (OS が region・捕捉の変化で送る位置不変の移動を含む) で確定する。
- 張り直しに失敗したら `CursorOwnership(TrackingFailed)` を送る (既存の `WM_MOUSEMOVE` と同じ扱い)。
- HUD の `mouse_tracking` の鏡は、張り直しの成否に合わせる (今は後始末で `false` にするだけで、OS 側の
  登録は残っていることが記録で見えている: 捕捉解除後に HUD の移動が無いまま `Leave` が届いた)。
- HUD の `WM_MOUSELEAVE` は今も egui へ流さない (cursor の持ち主の edge だけ送る)。張り直しで
  「捕捉の喪失が `MouseLeave` を作らない」という HUD の決まりは崩れない。presenter の `WM_MOUSELEAVE` は
  今も汎用の `MouseLeave` を流す (App の操作状態の解除にも使う) が、overlay の受け手の扱いを §4.3 で変える。
- 既存の追跡とのぶつかり: presenter は `WM_MOUSEMOVE` ごとに `TrackMouseEvent` を呼び、HUD は鏡の
  `mouse_tracking` で二重登録を避けている。同じ HWND への登録のやり直しは OS 上は 1 つの登録のままで、
  取消 (`TME_CANCEL`) はどこにも無い。張り直しは HUD では鏡を立て、presenter は今と同じ素の呼び出し。
  OS が追跡するのはカーソルの下の窓 1 つなので、上に無い窓を張り直すと直ちに離脱が来るだけで、
  もう一方の窓の登録を壊さない。登録の成功は追跡の継続の証明ではないので、状態の終わりは
  離脱通知か次の移動に任せる。

### 4.2 routing の状態を増やす

`CursorRoutingState` に `ReleasedPresenter` / `ReleasedHud` を足す。意味は「この窓が捕捉を外し、
離脱の追跡を張り直した。カーソルはまだこの窓の上にあり得るが、確定していない」。

`reduce_cursor_routing_batch` の規則:

- `local_capture` が `Some(src)` なら `Captured(src)` (今と同じ)。
- `Move(X)` と `Explicit{establishes_target:true}`(X) は X を確定の候補にする (今と同じ)。
- `CaptureLost(X)` は、その時点の候補の窓が X のとき、候補を「X、未確定 (Released)」にし、sequence を進める。
  候補が別の窓なら何もしない。**今のように X を無効にしない。**
- `Leave(X)` / `TrackingFailed(X)` / `Canceled(X)` は、候補が X ならそれを消す (今の `CaptureLost` の無効化と同じ意味。
  Released でも同じ)。
- `Captured(S)` のまま drain が終わり、`local_capture=None` で、S の `CaptureLost` も新しい移動も無い
  (捕捉が edge 無しで消えた) ときは `Unknown` (今と同じ)。
- 最後に、候補が確定なら `Presenter`/`Hud`、未確定なら `Released*`、無ければ `Unknown`。
- タッチの `Cancel` は今は `CaptureLost` に写しているが、これは捕捉の解除ではなく stream の取消なので、
  `Canceled` に写し、今の無効化の意味を保つ。
- 状態は 1 つの enum なので、presenter と HUD が同時に Released になることは無い (候補は常に 1 つ)。
  `ReleasedHud` の間の presenter の離脱は候補に触れず、`ReleasedPresenter` の間の HUD の離脱も同じ。

同じ drain で押して離した場合 (`[down establishing, up, CaptureLost]`、開始は `Hud`) も `ReleasedHud`
になる (今は `Unknown`)。

### 4.3 観測を型で渡す

`CursorInputOwnership` を 3 値にする: `Unknown` / `Released` / `Owned`。

- `CursorRoutingState::input_ownership()` は `Released*` に `Released` を返す。
- auto-hide の reducer (`CursorAutoHideReducer`) と `apply_cursor_icon` の門は `Owned` のときだけ
  カーソルを書く。`Released` は今の `Unknown` と同じ扱い (隠さない・書かない・外部の `WM_SETCURSOR` に任せる)。
- `NativeWindowObservation.cursor_input_owned: bool` を型 (`cursor_input: CursorInputOwnership`) に替える。
  - `cursor_polling_tick` は 3 通りに分ける (`in_range` は離脱だけでなく合成の移動と HUD の前面化にも
    使われているため)。

    | 観測 | client rect の内側 | 外側 |
    | --- | --- | --- |
    | `Owned` | 今どおり (合成の移動・activation zone での前面化) | 何もしない (今の「合成の離脱 → 受け手が無視」と同じ結果。暗い HUD では今も `pointer_pos=None` で合成の離脱が出ない) |
    | `Released` | 今のポインタ位置を保って何もしない (合成の移動も前面化も離脱もしない) | ポインタを消す |
    | `Unknown` | ポインタを消す (今どおり) | ポインタを消す (今どおり) |

  - polling がポインタを消すときは、汎用の `MouseLeave` を overlay に積むのをやめ、polling 専用の消去を呼ぶ。
    中身は今の汎用 `MouseLeave` が overlay でしている処理を全部含む: `speed_wheel_remainder = 0`、
    `raw_hover_pos=None` (暗い HUD の実座標)、`pointer_pos=None`・`PointerGone`・`dirty`。消すかどうかは上の表
    だけで決まり、消す対象の有無は `pointer_pos` だけでなく `raw_hover_pos` も見る (暗い HUD では
    `pointer_pos=None` が通常の状態のため)。
  - 汎用の `MouseLeave` (presenter の本物の `WM_MOUSELEAVE`) の overlay の受け手: `has_hud` のときは
    `cursor_input != Unknown` (Owned か Released) なら無視する。この判定は暗い HUD の早期 return
    (`hud_dimmed_suppresses_overlay_pointer_event`) と `speed_wheel_remainder` のリセットより前に置く。HUD がある間のポインタの消去は、持ち主の
    確定結果を読む polling に任せる。`has_hud` でないとき (HUD の窓が無い経路) は今どおり受け取る。
    App への転送 (`src/app/native_video.rs` の操作状態の解除) は変えない。
  - render が古い観測を読む順序 (HUD の移動と presenter の離脱が同じ drain で、render が観測の更新前に
    presenter の離脱を受ける) は今の presenter⇄HUD の受け渡しにもある既存の競争で、この直しでは
    増えも減りもしない (観測が `Unknown` のときだけ消す点は今と同じ)。v6.4 の範囲外とする。
- health の記録 (`native_window_health.rs`) は bool の `Owned` を保ちつつ、ログに型の値を出す。

### 4.4 状態の組み合わせ

`Released` は、OS の離脱通知 (上に無ければ直ちに来る) か、次の移動で終わる。新しい時間・猶予・再試行は無い。
公開仕様は捕捉解除の後の位置不変の移動の必着までは保証しないが、サブ PC2 の記録 (24 試行) では、離した後
毎回、位置不変の `WM_MOUSEMOVE` が HUD か presenter に届いている (pump の観測の記録の間隔で 26〜36 ms 後。
wndproc の受信時刻そのものではない。`panel-lines-D1.txt` 25・28・43 行など)。
届かずにカーソルが静止したまま窓の上にある間は `Released` が続き、カーソルは隠れない (今の `Unknown` と同じ)。
動かせば確定する。

遷移では `Released` も今の `Unknown` への初期化に含まれる (`native_window_pump.rs` の
`reset_cursor_for_transition` は `cursor_routing` を丸ごと `Unknown` にする)。呼ばれる所: 開く (`PumpCommand::Open`)、
置き場所の切り替え (全画面を抜ける・F12・音声モードへの切り替えを含む `PumpCommand::Switch`)、隠す
(`PumpCommand::Visibility`)、公開の世代の切り替え (`publish_host`。同じ置き場所での動画の切り替え `SwitchSource` は HWND と epoch を使い続けるので通らず、`Released` は OS の離脱通知か次の移動で抜ける)、窓を壊す (`destroy_host`)、
窓を失う (`remove_lost_host`)、終了 (`begin_shutdown`)。古い epoch / generation の出来事は今どおり採らない。

| 状況 | 今 | 新 |
| --- | --- | --- |
| HUD のパネルで押して離し、カーソルは HUD の上 | Unknown → 合成の離脱 → パネルが閉じ得る | ReleasedHud → 合成の離脱なし → 次の移動で Hud |
| HUD で押して presenter の上で離す | Unknown → presenter の移動で Presenter | ReleasedHud → HUD の離脱通知で Unknown → presenter の移動で Presenter |
| HUD で押して rect の外・別モニタで離す | Unknown → 合成の離脱 | ReleasedHud → HUD の離脱通知で Unknown。rect の外の判定でも合成の離脱 |
| HUD で押して VST の編集画面の上で離す | Unknown、カーソルを書かない | ReleasedHud (書かない) → HUD の離脱通知で Unknown |
| presenter のドラッグを離す | Unknown | ReleasedPresenter → 上なら次の移動で Presenter、HUD の上なら presenter の離脱で Unknown → HUD の移動で Hud |
| 張り直しに失敗 | — | TrackingFailed で Unknown (今の Unknown と同じ) |
| WM_CANCELMODE | 候補を無効化して Unknown | 同じ (`Canceled`)。張り直さない |
| 捕捉が別の窓へ移る (`lParam` が NULL でない) | Unknown | 同じ (`Canceled`)。移った先の自分の窓は押下・移動で候補になる |
| presenter の離脱が `ReleasedHud` の間に届く | — | reducer は `ReleasedHud` のまま、overlay も無視する |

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
- 観測を受け渡す所 (`src/video/mod.rs` の `window_observation` の受け渡し) と、汎用の `MouseLeave` を
  App で使う所 (`src/app/native_video.rs`、変えない) を確認する。
- `docs/video-architecture.md`: native presenter の「カーソル auto-hide、input ownership」の節で、
  「capture 喪失で `Unknown` に戻し」を新しい規則に書き換え、`Released` の意味、polling の 3 通り、
  `WindowFromPoint` を使わずに OS の離脱通知に答えさせる理由を書き足す。

F12 の別ウィンドウ・複数ウィンドウの動画も同じ pump と wndproc を使う。detached の述語・viewport 経路
そのものには触れない (pump の cursor routing と native window の wndproc だけ)。

## 6. テスト

- reducer (純粋関数): 観測された batch (`CapturedHud` + `[Hud up, Hud CaptureLost]`) → `ReleasedHud`。
  presenter の両順 (今の `self_release_capture_returns_to_unknown_...` を置き換え) → `ReleasedPresenter`。
  同じ drain の押して離す → `ReleasedHud`。`Released` + `Move(S)` → S、`Move(他)` → 他、`Leave(S)` / `TrackingFailed(S)` →
  `Unknown`、`Leave(他)` → `Released` のまま。`CaptureLost` の後の `TrackingFailed` → `Unknown`。
  edge 無しで捕捉が消える → `Unknown`。`Canceled` (タッチの取消・`WM_CANCELMODE`・別の窓への移転) → 今どおり無効化。
  今の `external_capture_loss_without_local_capture_returns_to_unknown` は、`Canceled` を使う形に書き換え、
  `CaptureLost` だけなら `ReleasedHud` になることを別のテストにする。既存の双方向の zero-delta handoff の
  テスト (hidden と活動の時刻を保つ) は変えずに通す。
- auto-hide reducer: `Released` ではカーソルを書かず隠さない。`Released` → `Owned` で今の `Unknown` → `Owned` と同じ復帰。
- render (handler-level): `cursor_polling_tick` が §4.3 の表どおりに動く。特に `Released` + 内側で、
  ポインタを消さず、合成の移動も HUD の前面化 (activation zone の中でも) も起こさない。`Unknown` + 内側では
  消す (今の挙動)。`Released` + 外側では消す。`Owned` + 外側では消さない。汎用の `MouseLeave` は has_hud で
  `Owned` / `Released` なら無視、`Unknown` なら消す、has_hud でなければ今どおり消す。HUD が暗いときの
  `raw_hover_pos` の扱い: `pointer_pos=None, raw_hover_pos=Some` から polling が消し、その後の暗転解除で古い hover が
  戻らない。速度ボタンのホイールの端数: `+90 → polling の消去 → 同じボタンへ戻る → +30` で速度が変わらない。可能なら、ラッチが `PointerMissing` で落ちない
  ことまで (左パネルを開いた overlay で、観測を `Released` にして tick を回す)。
- wndproc (handler-level): presenter・HUD の `WM_CAPTURECHANGED` (`lParam` NULL) が `CaptureLost` の後に
  離脱の追跡を張り直す (HUD の鏡が true)、失敗時に `TrackingFailed` を送る。`lParam` が NULL でないときと
  `WM_CANCELMODE` は `Canceled` を送り張り直さない。実 HWND の基盤 (`hud_window.rs` のテスト) を使う。
- pump の写し替え (`cursor_routing_event_for_epoch`): タッチの Cancel が `Canceled` になる。

まれな失敗は割り切り (ログ + 既存の Unknown への倒し)。v6.4 に入れる (2026-12-19 利用者決定) ため、
直すのはふつうの操作で起きる P1・P2 だけにする。まれな組み合わせと P3 は割り切り、レビューで出たら
この節に書き足す。

実装レビュー (Astra・agy とも ACCEPT) で出た P3 と、割り切った扱い:

- 保留された非表示 (`deferred_visibility`): `z_order_recovery_permitted` が false の間に隠す要求が来ると、先に
  初期化してから非表示を保留する。その間のクリックの離しで `Released`(または `Owned`) になると、遅れて
  適用される非表示は初期化しない。今の `Owned` が残る隙間と同じで、`Released` はカーソルを書かないので
  今より悪くならない。次の移動か離脱で抜ける (agy)。
- reducer は入力が sequence の昇順であることに頼る。本番の唯一の呼び出し元 (`NativeWindowEventReceiver::drain`) が
  並べ替えている (agy)。
- health の stall / quarantine の記録 (`format_snapshot`) は bool のままで、`Released` と `Unknown` を区別しない。
  3 値は `MIV_CURSOR_DEBUG` のログに出る (agy)。
- presenter の張り直しのテストは、wndproc の正常系では edge だけを見て、失敗系は張り直しの関数を直接呼ぶ。
  HUD と同じ handler 単位のテストは後日 (Astra)。
- pump は drain に cursor の出来事が 1 つも無いと reducer を呼ばないので、通知も入力も無いまま捕捉が消えると
  次の出来事まで `Captured*` が残る。今からある挙動 (Astra)。

## 7. 実機での確かめ

サブ PC2 に §1.1164 と同じ手順 (`brief-1164.md`) を、直したビルドで頼む。24 試行で閉じないこと、
presenter の上・rect の外・VST の編集画面の上で離したときにカーソルとホバーが今どおり戻ること。
