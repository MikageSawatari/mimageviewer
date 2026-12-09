# 指示書: 付箋の Ctrl+端ドラッグの切り抜き・端のヒント・マウスを乗せたときの枠 (§1.975)

利用者の要望 (2026-12-04、試用版を使って):

> ・画像を修飾キー＋マウス操作でcropしたいです。Purerefにはそのような機能があり、画像のうち残したい部分だけにカットしてデスクトップ上に置くことができたと思います。また、可能であればホバーしてマウスカーソルがリサイズの形にかわったときに、そのそばに修飾キーのヘルプを出したいです。
> ・周囲が白い画像などだと、画像の境界がわかりません。サイズ変更などをするときに戸惑います。動かせる状態のときは、画像の上にホバーすると、その付箋の周囲にボーダーを表示できるでしょうか？

利用者の選択: 修飾キーは **Ctrl** (「Ctrlでおねがいします。」)。

## 1. 変えること

### 1.1 Ctrl+端ドラッグで切り抜く (動かせる状態だけ)
- 付箋の端・角 (`geometry::Hit::Edge`) で **Ctrl を押しながら左ボタンを押す** と、大きさ変更 (`Gesture::Resizing`、縦横比を保つ) ではなく
  **見せる範囲を変える** 操作になる。ドラッグしている辺 (角なら 2 辺) だけが動き、反対の辺と **画像の画面上の位置・表示倍率は動かない**
  (画像の上で窓の縁を動かして、見える部分を狭める / 広げる感覚)。縦横比は保たない (切り抜きなので自由)。
- 外側へドラッグすると元画像の範囲まで広げられる (元画像の外へは出ない)。小さくする側は最小の大きさで止める (既存の切り抜きの最小値・窓の最小値に揃える)。
- 切り抜きは非破壊で、既存の C キーの切り抜きと同じ `view.crop` (回転・反転の前の元画像基準の正規化座標) を変える。回転・反転していても、
  画面上で動かした辺に対応する元画像の辺が動くこと。「切り抜きを戻す」で全体に戻せる (既存のまま)。
- 確定は左ボタンを離したとき。保存は既存の切り抜き確定と同じく、crop と位置を一緒に保存する (`CollectPlacement(Crop)` 相当)。
  Esc・capture の喪失・隠す・見るだけへの切り替え・削除・終了では、既存の gesture と同じ規則で取り消す (押す前の crop と窓に戻す)。
- 押した後に Ctrl を離しても、その操作は切り抜きのまま (押した時点の修飾キーで決める)。Ctrl を押さずに端を押したときは従来どおりの大きさ変更。
- 内側 (`Hit::Inside`) の Ctrl+押しは従来どおり移動 (今回は変えない)。C キーの切り抜きの編集中 (`Gesture::Cropping`) は今の規則のまま。

### 1.2 端の上のヒント
- 動かせる状態で、カーソルが付箋の端・角にあり大きさ変更の形のカーソルが出ている間、カーソルのそばに小さな説明を出す:
  「Ctrl+ドラッグ: 切り抜き」(文言は短く。UI 文言のグリフ規則に従う)。
- ヒントは前面を奪わず (`WS_EX_NOACTIVATE`)、クリックを受けない (`WS_EX_TRANSPARENT`、マウスを通す)。カーソルから少しずらして置き、作業領域の外にはみ出さない。
- 消すとき: 端から外れた・付箋の外へ出た・押して gesture が始まった・見るだけ / 隠す / ボード切り替え / 切り抜きの編集開始。
- 出すまでの待ち時間を入れるかは設計レビューで決める (入れるなら OS のツールチップの表示遅延に合わせ、独自の値を作らない)。

### 1.3 マウスを乗せたときの枠 (動かせる状態だけ)
- 動かせる状態で、カーソルが付箋の上にある間、その付箋の周りに細い枠を描く。移動・大きさ変更・Ctrl の切り抜きの最中も、その付箋に枠を出す。
- 白い画像でも黒い画像でも見えるよう、明るい線と暗い線を重ねた枠 (既存の切り抜きの枠と同じ描き方・色の考え方に揃える)。太さは DPI に合わせる。
- 見るだけの状態では出さない (見るだけの付箋はマウスを受けないので、そもそも乗ったことが分からない)。
- 枠は表示だけの一時的な状態で、保存しない。

## 2. 前提として確かめたこと (設計担当、コード読み)

- 付箋の入力は `item_host.rs` の窓手続きから `Driver` → reducer (`board_input.rs`) へ。`pointer_down` は `modifiers` を受け取るが今は使っていない (`_modifiers`)。
  端の判定は `geometry::hit_test` → `Hit::Edge { left, right, top, bottom }`、端なら `Gesture::Resizing`、内側なら `Gesture::Moving`。
- カーソルの形は `WM_SETCURSOR` → `Driver::cursor_for` → reducer の `cursor_for` → `CursorKind`。
- 描画は `item_render.rs` (D2D)。切り抜きの編集では `RenderPlan::crop_overlay` の Shade / Outline / Foreground の描画手順を既に持つ。
- 切り抜きの座標変換は `geometry::source_point` / `crop_frame` など。C キーの切り抜きの確定 (`ConfirmCrop`) は、範囲を画面上の同じ位置に残す位置計算と保存を持つ。
- ドラッグの開始にしきい値は無い (押した直後から Moving / Resizing)。今回はこの規則を変えない。

## 3. 設計の論点 (Sol の設計レビューで確かめてほしい)

1. **状態**: 新しい gesture (例: `Gesture::EdgeCropping(Drag + 押した時点の crop)`) を足すか、`Resizing` に「切り抜き」の種類を持たせるか。
   既存の Moving / Resizing / Cropping の取消・capture・保存の規則をそのまま使える形を選ぶ。
2. **座標**: 画面上の辺の移動量を、回転・反転・表示倍率を通して `view.crop` の変化へ変える計算を、純粋関数 1 か所に置く (C キーの切り抜きの計算と共有できるか)。
   窓の矩形は「新しい crop × 同じ倍率」で、反対の辺が動かない位置。DPI の違うモニターへまたがる場合は、既存の Resizing と同じ扱い。
3. **hover の所有**: hover 中の付箋 (枠を描く対象) とヒントの表示を、reducer の 1 つの状態 (例: `hover: Option<ItemId>` と、端にいるか) にまとめ、
   native は `WM_MOUSEMOVE` + `TrackMouseEvent(TME_LEAVE)` → `WM_MOUSELEAVE` を事象として送るだけにする。見るだけ / 隠す / 切り替え / 付箋の削除で hover を消す。
   描画は hover が変わった付箋だけ描き直す。
4. **ヒントの窓**: 通知窓 (`notice_native.rs`) とは別の、board スレッドの小さな GDI の窓にするか、Windows のツールチップ (TTF_TRACK) を使うか。
   状態の組み合わせを減らす観点で、単純な方を選ぶ。通知窓と同時に出たときの重なり (通知は付箋より上に保つ規則がある) も決める。
5. **Ctrl を押したときのカーソル**: 端の上で Ctrl を押した / 離したときにカーソルの形を変えるか (WM_SETCURSOR はキーだけでは来ない)。
   変えるなら最小の仕組みで。変えないなら、ヒントの文言で足りるとする。
6. **キーの記録**: 付箋の固定入力 (`docs/keymap-spec.md` の付箋ボードの節、設計書 §9.1 の表) に「Ctrl+端ドラッグ」を足す。`KeyAction` には入れない (付箋の固定入力の既存方針)。

## 4. テスト (実装担当が足す。ビルド・テストは設計担当が run-heavy で行う)

- reducer: Ctrl+端の押しで切り抜きの gesture になり、Ctrl なしは Resizing のまま。内側の Ctrl+押しは Moving のまま。
- 座標: 4 辺・4 角、回転 0/90/180/270、左右・上下反転の組み合わせで、動かした画面上の辺に対応する元画像の辺だけが動き、反対の辺・倍率が変わらない。
  元画像の外へ出ない、最小の大きさで止まる。
- 確定で crop と位置を一緒に保存する。取消 (Esc・capture の喪失・見るだけ・隠す・削除) で押す前の crop と窓に戻る。
- hover: 動かせる状態で乗ると枠が描かれ、離れると消える。見るだけ・隠す・切り替え・削除で消える。gesture 中は対象の付箋に枠。描画の操作列 (recording tests) で枠を検査。
- ヒント: 端に乗ると出る・外れると消える・押すと消える・見るだけ / 隠すで消える。前面を奪わず、クリックを受けない (窓のスタイルの検査)。

## 5. 文書
- 設計書 `docs/reference-board-975-plan.md` の §7 (切り抜き)・§8 (動かせる / 見るだけ)・§9.1 (固定入力の表) と、実装記録 (§14 の新しい節)。
- `docs/keymap-spec.md` の付箋ボードの固定入力。
- 試用版の手順書 (`C:\home\mimageviewer-trial\README.md`) は設計担当が更新する。

## 6. 決まり
- 実装担当は `cargo fmt` (引数なし) 以外の cargo を実行しない。コミットしない。cargo を流せないので、型・可視性・呼び出しの取りこぼしを grep と読みで確かめる。
- 受けていないレビューを文書に「ACCEPT」と書かない。
- まれな失敗は既定で割り切る (ログ + 再試行しない)。

## 7. Sol の設計レビュー (2026-12-04、ACCEPT WITH CHANGES、P1 なし) を受けた確定事項

§1〜§4 と食い違う所は、この節を優先する。下の「Sol の指摘 (原文)」も実装の契約として読むこと。

1. **状態**: `Resizing` に型付きの種類 (通常 / 切り抜き) を持たせる。C キーの `Cropping` には入れない。capture token・取消・終了処理は通常のドラッグと共有。
   切り抜きの種類だけ、開始時の crop (取消用 snapshot) と DPI 再基準化用の crop を持つ。確定時だけ `CollectPlacement(Crop)`、途中・取消では保存しない。
2. **取消 (P2)**: 今は Moving / Resizing 中のキーは `can_edit()` で拒否され、Esc は取消にならない。Esc は Idle 限定のキー受付より前で処理し、
   取消では crop・窓・monitor を共通経路で戻す。capture の喪失では他の窓の capture を解放しない。ドラッグ中の個別 `RemoveItem` は今も拒否されるので、
   「削除で取消」はボード削除など受理される操作に限って書く。
3. **座標**: `geometry.rs` に純粋関数として集約。`source_point` は全画像プレビュー基準なので、`reset_crop` 相当で同じ位置・倍率の全画像矩形を導いてから逆変換し、
   元画像の軸で辺を更新する。この関数を C キーの切り抜きと共有する (`enter_crop` の作業領域への縮小と `ConfirmCrop` の倍率の復元は共有しない)。
   新しい窓の原点 = 旧原点 + (B1.xy − B0.xy) × scale (B0 / B1 は旧・新 crop の `transformed_bounds`)。DPI 変更時は既存の Resizing と同じく suggested 矩形を採用し、
   窓・anchor に加えて基準の crop も現在値へ更新する (取消用 snapshot は保つ)。「倍率は変わらない」は同じ DPI の区間の規則と書く。
4. **下限 (P3)**: 純粋関数の中で明示する。元画像 1 px と表示 1 物理 px を基準にし、全画像でも表示 1 px に満たない軸は全画像を上限として優先する。
   窓だけを後から広げて crop との対応を崩さない。既存の小さい crop を、押しただけで変えない。
5. **hover (P2)**: `PointerMove` / `Leave` に ItemId を付ける。Leave は現在の対象と一致したときだけ解除する。ドラッグ中の枠は gesture の対象から導き、Leave では消さない。
   メニュー中の hover は保留せず捨てる。メニュー終了・capture 終了・取消の後は、窓操作が終わってからポインター位置と配送先を 1 回取得して照合し直す。
   reducer のポインターの観測 1 つから、枠の対象・端にいるか・ヒントを導く (別々の bool を持たない)。描き直しは枠の対象が変わった旧・新の付箋だけ。変化のない Move では描き直さない。
   ChangesStopped・描画停止・C キーの切り抜きの開始もヒントを消す対象に含める。
6. **ヒントの窓 (P2)**: board スレッドの小さな GDI 窓 1 つ、すぐ出す (待ち時間なし)。`WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW` と
   `SetLayeredWindowAttributes` でクリックを通す。通知の寿命・クリックの状態は共有しない。固定文言の計測・フォント作成を Move ごとに行わない。
   見えている重ね表示の置き直しは「ヒント → 通知」の順にまとめ、付箋の既存の Z 変更経路とヒントの表示から呼ぶ。ヒント自身の Z 変更で再帰させない。
7. **カーソル**: Ctrl だけでは変えない。既存の辺・角のカーソルとヒントで足りるとし、操作の種類は押した時点で決める。
8. **枠の描画**: 切り抜きの編集の `preview` は流用しない (全画像表示・shade・ハンドルまで有効になる)。独立した二重の線として既存の描画操作に足す。
9. **テストの追加**: Sol の指摘 (原文) の §4 への追加項目をすべて入れる。別アプリへのクリック透過・実際の DPI での表示は実機確認の項目に残す。

### Sol の指摘 (原文)

判定: **ACCEPT WITH CHANGES**。既存の仕組みを共有できる要望ですが、以下を指示書で確定してから実装するのが妥当です。P1はありません。

- **P2 — 取消を「既存と同じ」とするだけではEscとcrop復元が成立しません。**  
  [指示書:20](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/docs/brief-fusen-975-ctrl-crop-hover.md:20)、[board_input.rs:485](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/board_input.rs:485)、[board_state.rs:883](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/board_state.rs:883)。  
  現状、Moving／Resizing中のキーは`can_edit()`で拒否され、Escは取消になりません。また、通常ドラッグの取消は窓とmonitorだけを戻します。  
  **修正案:** `Resizing`に型付きの種類を持たせ、切り抜きの場合だけ開始時cropとDPI再基準化用cropを保持する。EscはIdle限定のキー受付より前で処理し、取消ではcrop・窓・monitorを共通経路で復元する。capture喪失では他の窓のcaptureを解放しない。なお、ドラッグ中の個別`RemoveItem`は現状拒否されるため、「削除」は受理されるボード削除等と区別して記述してください。

- **P2 — hoverには対象IDと終了後の再照合が必要です。**  
  [指示書:52](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/docs/brief-fusen-975-ctrl-crop-hover.md:52)、[item_input.rs:149](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/item_input.rs:149)。  
  現在の`PointerMove`には座標しかありません。これでは重なった付箋の対象を確定できず、AからBへ移った後のAのLeaveでBの枠を消す実装にもなり得ます。capture中の配送先も、実際のhover対象とは一致しません。  
  **修正案:** Move／LeaveにItemIdを付け、Leaveは現在の対象と一致した場合だけ解除する。ドラッグ中の枠はgesture対象から導き、Leaveでは消さない。メニュー中のhoverは保留せず破棄し、メニュー終了・capture終了・取消後には、窓操作が終わってからポインター位置と配送先を一度取得して再照合する。ChangesStopped・描画停止・C編集開始もヒント解除の対象に含めてください。

- **P2 — ヒントのクリック透過と通知との重なりをnative契約に加える必要があります。**  
  [指示書:27](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/docs/brief-fusen-975-ctrl-crop-hover.md:27)、[item_host.rs:553](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/item_host.rs:553)。  
  `WS_EX_TRANSPARENT`単独はクリック透過の保証ではありません。また、現在の置き直しは付箋のZ変更から通知だけを対象にしており、新しいヒント窓の表示は通りません。  
  **修正案:** GDI窓なら`WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`と`SetLayeredWindowAttributes`を使用する。可視オーバーレイの置き直しは「ヒント→通知」の順にまとめ、付箋の既存Z変更経路とヒント表示から呼ぶ。ヒント自身のZ変更で再帰させない。[Microsoftのlayered window仕様](https://learn.microsoft.com/en-us/windows/win32/winmsg/window-features#layered-windows)

- **P3 — 「既存の最小値」は一つではありません。**  
  [指示書:16](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/docs/brief-fusen-975-ctrl-crop-hover.md:16)、[board_input.rs:381](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/board_input.rs:381)、[item_host.rs:378](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/item_host.rs:378)。  
  C編集の辺ドラッグは元画像1px、通常リサイズは表示1px、native窓は丸め後に最低1pxです。  
  **修正案:** Ctrl切り抜きの下限を純粋関数内で明示してください。元画像1pxと表示1物理pxを基準とし、全画像でも表示1pxに満たない軸は全画像の上限を優先する。窓だけ後から広げてcropとの対応を崩さず、既存の小さいcropも押しただけでは変化させない規則が必要です。

§3の論点は、次の形を推奨します。

| 論点 | 決定案 |
|---|---|
| 1. 状態 | **Resizingの種類**にする。C編集の`Cropping`へ入れず、capture token・取消・終了処理を通常ドラッグと共有する。確定時だけ`CollectPlacement(Crop)`、途中・取消では保存しない。 |
| 2. 座標 | `geometry.rs`へ集約する。旧・新cropの`transformed_bounds`をB₀／B₁とすると、新しい窓の原点は旧原点＋`(B₁.xy−B₀.xy)×scale`。これで画像位置と反対辺を固定できる。 |
| 3. hover | reducerのポインター観測一つから、枠対象・端判定・ヒントを導く。別々のhover／hint表示boolを持たない。再描画は枠対象が変わった旧・新の付箋だけ。 |
| 4. ヒント窓 | **boardスレッドの小さなGDI窓一つ、即時表示**。通知の寿命・クリック状態を共有しない。固定文言の計測・font生成を毎Moveで行わない。 |
| 5. カーソル | **Ctrlだけでは変えない**。既存の辺・角カーソルとヒントを使い、操作種類は押下時に固定する。キー監視や追加状態が不要になる。 |
| 6. キー記録 | 指示書どおり固定入力へ追加し、`KeyAction`には追加しない。 |

座標共有には注意があります。[`source_point`](C:/home/mimageviewer/.claude/worktrees/ref-board-975-da6088/src/ref_board/geometry.rs:180)は**全画像プレビュー基準**です。通常の切り抜き済み窓を直接渡せません。`reset_crop`相当で同じ位置・倍率の全画像矩形を導いてから逆変換し、元画像軸で辺を更新する純粋関数をC編集と共有してください。`enter_crop`の作業領域への縮小や、`ConfirmCrop`の倍率復元は共有対象にしません。

DPI変更時は既存Resizing同様にsuggested矩形を採用し、窓・anchorに加えて**基準cropも現在値へ更新**します。開始時の取消用snapshotは保持します。「倍率固定」は同一DPI区間の規則と明記するのが適切です。

枠は`preview`を流用せず、独立した二重strokeとして既存の描画操作へ追加してください。`preview`を使うと全画像表示・shade・ハンドルまで有効になります。

§4には、次を追加してください。

- 入力変換→本番`Driver::drive/execute`を通すCtrl判定、途中のCtrl変更、Esc、古いcapture tokenの検査。
- `SetWindow`中の同期DPI通知→再基準化→確定／取消、最終状態からのcrop・配置の同時保存。
- 切り抜き済み画像からの拡張、負座標、低倍率、全画像より小さい表示軸、押して離すだけの場合。
- A→B→遅れたAのLeave、メニュー中のMove、終了後にマウスを動かさない場合。変更のないMoveで付箋を再描画しないこと。
- 枠を出しても画像のsource cropが変わらず、shade・ハンドル・素材再読込が増えないこと。
- ヒント→通知の置き直し順と非有効化。別アプリへのクリック透過・実DPIでの表示は実機確認項目に残すこと。

ファイル変更・cargo実行は行っていません。
