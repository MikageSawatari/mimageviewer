# §1.1113 付箋の画像への書き込み (丸・四角・文字・消しゴム) — 設計

作成: 2026-12-16 / ClaudeCode (設計担当)。状態: **設計第 3 版 (設計レビューの記録は §14)、実装済み・ビルドとテストと実装の独立レビューは未実施 (§15)**。
バックログ: [next-release-backlog.md §1.1113](next-release-backlog.md)。土台: [付箋ボードの設計](reference-board-975-plan.md)。

**実行時の挙動について、この文書の中に設計担当の観測はない** (製品バイナリは起動していない)。
コードに関する記述は、2026-12-16 の master (9b8c1577c) を読んだもの。

---

## 1. 要望と範囲

- 要望 (利用者、SNS の要望から): ゲームの攻略マップの画像を並べ、取ったアイテムに印を付けて、すぐ保存したい。
  付箋の画像にホバーすると小さな道具の帯が出て、そのアイコンから丸・四角・文字を書き込める。フルスクリーンのテキスト注釈ほどの機能は要らない。
- 入れるもの: **丸・四角・文字・消しゴム** (印を 1 つずつ消す)、項目メニューの「最後の書き込みを消す」「書き込みをすべて消す」、ボード側での自動保存。
- 書き込みは**付箋ごとに重ねる層**として `ref_board.db` に持つ。元の画像ファイルも、ボードに保存した画像 (`images.webp`) も変えない。
- 後回し (§10): 線・矢印・手描きのペン・色と太さの選択・チェック印のスタンプ・書き込みの移動と編集・書き込み込みのコピー / 保存 (書き出し)。

## 2. 他のツールの調べ (2026-12-16、公式ヘルプ等を Web で読んだだけ。どのアプリも実機では確かめていない)

| ツール | すぐ使える道具 | 消し方 | 保存 |
| --- | --- | --- | --- |
| Zoom の画面共有の Annotate | 文字・描画 (線・矢印・図形)・スタンプ (チェック・星)・消しゴム・書式 | 取り消し / やり直し・消しゴム・全消去 | 手動で PNG / PDF |
| Teams の共有中の注釈 | ペン (既定は赤) ほか | 自分の注釈を消す | 再開すると前回分が残る |
| Snipping Tool | ペン・蛍光ペン・図形 (四角・楕円・線・矢印)・消しゴム。書き込み用の文字は無い | 取り消し・消しゴム | 未確認 |
| Snipaste / PixPin (貼り付け画像) | 四角・楕円・矢印・折れ線・鉛筆・文字・消しゴムほか | 取り消し・消しゴム (PixPin は全消去も) | 未確認 |
| ShareX のエディタ | 四角・楕円・線・矢印・自由線・文字・吹き出し・連番ほか | 取り消し | 手動 |
| Discord | 画面共有への描き込みの公式機能は見当たらない。描画は Activity のホワイトボード | — | — |

出典: Zoom <https://support.zoom.com/hc/en/article?id=zm_kb&sysparm_article=KB0067931>、
Teams <https://support.microsoft.com/office/use-annotation-while-sharing-your-screen-in-microsoft-teams-876ba527-7112-437e-b410-5aec7363c473>、
Snipping Tool <https://support.microsoft.com/instantanswers/671b2932-1274-452a-905b-f7ed3c7d8818>、
PixPin <https://pixpin.com/docs/mark/base-use>、ShareX <https://getsharex.com/docs/image-editor>、
Discord <https://support-apps.discord.com/hc/en-us/articles/26502097657879-Jamspace-Whiteboard-FAQ>。

判断:

- 丸・四角・文字・赤 1 色は、印付けの最小限として足りる。「取った」の印は丸 1 つで付けられる。手描きのペンは丸でほぼ代わりになる。
- ほぼ全部にあるのは手描きのペンと消しゴム。この用途では**消しゴムのほうが欠けると困る**。印は自動保存で日をまたいで溜まり、
  「最後を消す」だけでは前の日の付け間違いを消せず、全部消すしか手がなくなるため。消しゴムは「印をクリックして 1 つ消す」だけにすれば小さく作れるので入れる。
- チェック印のスタンプは Zoom にしかなく、色の選択は全部にあるが初版で必須ではない。矢印は印付けの用途では優先度が低い。

## 3. 書き込みの持ち方

### 3.1 値

色・太さの保存と文字の大きさの選択は [§1.1117 の設計](ref-board-mark-styles-1117-plan.md) で追加する (JSON は `v:1` のまま、省略できる `c` / `w` を追加し、以下の固定値の記述を拡張する)。

```text
Mark = Ellipse { rect: NormRect }        // 丸。rect に内接する楕円
     | Box     { rect: NormRect }        // 四角
     | Text    { at: NormPoint, size: f32, text: String }
```

- 座標は crop と同じ**正規化した元画像の座標 (回転・反転の前)**。回転・反転・切り抜き・拡大縮小に自動で追従する。
  切り抜きの外の書き込みは消さずに残し、窓の外なので見えないだけ (切り抜きを戻すとまた見える)。
- 丸・四角の rect は、回転 (90 度単位) と反転のあとも軸にそろった矩形のまま。描画は rect を画面の矩形へ写して描く。
- 文字の `at` は文字の箱の左上の点。回転・反転しても**文字は常に正立**で、写した点から右下へ描く (文字を回転させない)。
  `size` は文字の高さを**元画像の px** で持つ。付箋を拡大すると文字も大きくなる (地図の場所の名札として地図と一緒に拡大縮小する)。
  作るときの値は「画面で 16 論理 px」を、そのときの表示倍率で元画像の px に直したもの。描くときの最小は 8 物理 px。
- 線の太さは保存しない。描くときに画面で 3 論理 px (DPI に合わせる) に固定する。拡大縮小しても線は細くならない。
- 色は保存しない。赤 1 色 (sRGB `#E5262E`) に固定し、下に白い縁 (線は 1.5 倍幅の白、文字は白の 1 px のふちどり) を敷いて、暗い地図でも明るい地図でも読めるようにする。
  将来色を選べるようにするときは、値に色を足し、形式の版を上げる (§3.2)。
- 上限: 1 枚の付箋につき 300 個。文字は改行なし・NUL なし・100 UTF-16 単位まで。上限に届いたら新しい書き込みを受け付けず、既存の `InputRejected` の通知を出す。

### 3.2 保存 (永続データ・スキーマ変更)

**対象はリリース済み** (付箋ボードは v6.0.0 から出荷、`ref_board.db` の `user_version` は 2)。CLAUDE.md「永続データ・スキーマ変更時の判断」に従い、版の確認と移行を入れる。

- `items` に `marks TEXT NOT NULL DEFAULT ''` を足す。`''` は書き込みなし。中身は JSON `{"v":1,"m":[...]}`
  (`{"k":"e","l":..,"t":..,"r":..,"b":..}` / `{"k":"r",...}` / `{"k":"t","x":..,"y":..,"s":..,"text":".."}`)。
  付箋ごとの小さな一覧で、付箋を開くときに一緒に読むだけなので、別の表にせず memo と同じく列にする (読み書きの経路と transaction が memo と同じ形で済む)。
- 版 2 → 3: `ALTER TABLE items ADD COLUMN marks ...` と `PRAGMA user_version=3` を 1 つの transaction で行う (memo の 1 → 2 と同じ形)。
  1 は 1 → 2 → 3 を順に行う。新規の DB は 3 で作る。読み取り専用の事前検査と開いた後の検査は 0〜3 を許す。4 以上は従来どおり書き換えず、そのセッションは使えないと通知する。
- **古い版 (v6.0〜v6.2) で開き直したとき**: 古い版は 3 を「新しい版が作った DB」として扱い、書き換えずに「付箋ボードを使えない」と通知する (v6.0.0 からある既存の処理)。
  データは残り、v6.3 以降に戻せばそのまま使える。版を上げずに列だけ足して古い版でも開けるようにする案は採らない
  (版の番号で形を判断する今の決まりを崩し、古い版の複製が書き込みを落とす等の食い違いが出るため)。
- 書き込みの保存は専用の `UPDATE items SET marks=?1,updated_ms=?2 WHERE id=?3` (`SaveMarks`)。その付箋の一覧をまるごと書く (付箋 1 行の 1 列。ボード全体は書き直さない)。
  遅れて届く位置・表示・切り抜きの保存は marks を書かない。複製は memo と同じく marks も写す。付箋を外すと行ごと消える。
- 読み込み: 形式が読めない・版 `v` が 1 でない・値が範囲外のときは、memo の検査と同じく**その行を不正として扱う** (既存の不正な行の扱いに乗せる)。
  既存の扱いでは、不正な行が 1 つあると**そのボードの一覧の読み込み全体が失敗**する (`store.rs` の一覧読み込み)。
  mIV が書くのは検査済みの値だけなので、起きるのは DB を外から書き換えたときだけ (まれな失敗として割り切る)。
- 移行は段を順に進める形にする (開いた時点の `version` を 1 回読んで分岐する今の形のままだと、1 → 2 の後の 2 → 3 が走らない)。

## 4. 道具の帯

- **画像の上端の内側**に重ねて描く (付箋の DComp の描画に足す)。新しい窓は作らない。
  画像の外 (上) に別の窓を出す案は採らない。画像から帯へポインタが移るときに付箋の Leave が起き、ホバーの持ち主が 2 つの窓にまたがって、
  ちらつき・帯へ届かない・消えるまでの猶予といった状態の組み合わせが増えるため (CLAUDE.md「状態の組み合わせを減らす」)。
- ボタンは 4 つ: **丸・四角・文字・消しゴム**。アイコンは D2D の図形で描く (楕円の輪郭・四角の輪郭・「A」の字・消しゴムの形)。
  絵文字や環境依存の記号は使わない。各 22 論理 px 四方、間 2 px、余白 3 px、背景は暗色の半透明の角丸 (メモと同じ `0x2b2b2b`、不透明度 85%)、
  選んでいる道具は明るい色で塗って示す。
- 位置: 横は中央、縦は「上の辺のつかみ幅 (`GripMetrics`) + 4 論理 px」の下。辺・角のつかみ (拡大縮小・Ctrl+ドラッグの切り抜き) と重ならない。
  帯の外枠が画像の内側 (左右の角の帯の内側、上のつかみの下、下に 24 論理 px 以上の余り) に収まらない小さな付箋では帯を出さず、項目メニュー (§5.5) だけで使う。
- 帯の位置と大きさは、窓の矩形・DPI・`GripMetrics` だけから決める純粋な関数 1 つ (`marks::toolbar_layout`) で求め、**描画と当たり判定の両方がこれを使う**。
- 出すとき: 「動かせる」状態で、ポインタが乗っている付箋 (今のホバーの二重枠と同じ条件) で、手の操作が `Idle` のとき。
  および書き込み中 (`Marking`、§5) の付箋では、ポインタが外れていても出したまま、選んでいる道具を示す。
  見るだけ・移動中・拡大縮小中・切り抜き中・メニューやメモの編集中・変更の受付の停止中は出さない。
- reducer に帯の表示の導出 (`toolbar_presentation() -> Option<(ItemId, ToolbarView)>`) を足し、**その値全体**が変化したときだけ
  `SetToolbar { item, toolbar: Option<ToolbarView> }` を出す (`SetBorder` と同じ所で)。対象の付箋が同じでも、Idle → 移動では帯が消え、
  Idle → 書き込み中や道具の切り替えでは帯の中身が変わるため、枠の対象 ID だけを比べない。
  書き込み中は、ポインタの観測 (`pointer.item`) が消されても手の操作の持ち主から導く。ポインタの観測 (`PointerObserved`) を Idle だけで受ける今の決まりは変えない。
  `ToolbarView` は選んでいる道具 (`Option<Tool>`) だけを持ち、位置は描画側で `toolbar_layout` から求める。
- `toolbar_layout` には、描画と当たり判定で**同じ窓の物理矩形・DPI・`GripMetrics`** を渡す。描画側は適用済みの物理矩形 (`item_host` の applied rect) を使うので、
  入力側も同じ整数化の規則にそろえる。帯の背景・余白を含む全域で、カーソルは矢印、押しても図形の操作・移動に落ちない。
- 帯の上ではカーソルを矢印にし、端のヒント (「Ctrl+ドラッグ: 切り抜き」) を出さない。書き込み中の画像の上では十字にする。

## 5. 操作

### 5.1 書き込み中の状態

手の操作に 1 つ足す (§5.2-6 の「進行中の手の操作は全体で最大 1 つ」を保つ):

```text
Gesture::Marking { item, tool: Tool, drag: Option<MarkDrag> }
Tool = Ellipse | Box | Text | Eraser
MarkDrag { token: CaptureToken, anchor: NormPoint, current: NormPoint, physical_anchor: Point, physical_current: Point }
```

- **切り抜きの編集 (`Cropping`) と同じ「編集の区間」として扱う**。今のコードが `Gesture::Cropping` で分けている受付
  (`press_admission` の有効化・前面化、ほかの付箋の押下・項目メニューの拒否、貼り付け・ドロップの拒否、`pointer_presentation`、
  `reduce` のポインタの再照合、`cancel_gesture`、DPI の変更、見るだけ・隠す・切り替え・削除・終了の先の取消) は、
  `Marking` も同じ側に入れる。分け方を 1 か所の helper (`edit_session_item()` など) にまとめ、書き漏らしを避ける。
- ただし `Cropping` の分岐を機械的に全部置き換えない (第 1 回レビュー)。分け方:
  - 共通 helper へ: 編集対象だけの項目メニュー・有効化 / Raise・Move の受付 (`board_input.rs` の press admission と pointer_move の対象の絞り)、
    編集の終了後のポインタの再照合・観測の消去・枠の対象の導出 (`board_state.rs` の `reduce` と `pointer_presentation`)。
  - `Marking` 専用の分岐: カーソル (十字)、capture、押下 (図形・文字・消しゴム)、Move (プレビュー)、キー (Esc だけ)。切り抜きの枠の操作・Enter の確定は継承しない。
  - 切り抜き専用のまま: `BeginCrop` / `CropTo` / `ConfirmCrop` などの命令と、DPI の変更での切り抜き専用の窓の復元。DPI の変更では書き込み中を取り消してから通常の `dpi_changed` に進む。
  - コピー (Ctrl+C・メニュー): 切り抜き中は禁止だが、書き込み中は表示の範囲を変えないので**許す** (今までどおり書き込みを含めない画像)。
  - `can_edit()` は `Idle` だけのまま。書き込み中の新しい操作は専用の分岐で受ける。付箋を外す (Delete・メニュー) は今の「手の操作中は拒否」のまま。
    「削除で取り消す」はボードの削除のこと。
- 違い: 書き込み中は窓の位置・大きさ・表示を変えない (切り抜きのような一時的な全体表示はしない)。そのため取消で窓を戻す処理は無く、
  取消は「描いている途中の 1 つを捨てて `Idle` に戻る」だけ。**確定済みの書き込みは取消でも残る** (1 つずつ確定のたびに保存済み)。

### 5.2 入り方と出方

- 入る: `Idle` でホバー中の付箋の帯の丸・四角・文字・消しゴムを左クリック (押下は今の共通の受付で有効化・前面化される。キーはこの付箋に来る)。
  または項目メニューの「書き込み」から選ぶ (切り抜きと同じく Raise → 入る → `FocusItem`)。
- 帯で別の道具を押す → 道具を替える。選んでいる道具をもう一度押す → 出る。
- 出る: <kbd>Esc</kbd> (書き込み中の付箋)、選んでいる道具を押す、書き込み中の付箋の右クリック (項目メニューを開く前に出る。切り抜きと同じ)、
  §5.2-6 の「まず取り消す」場面 (隠す・切り替え・見るだけ・削除・終了・DPI の変更)、変更の受付の停止。
- 書き込み中に mIV 以外の窓を触っても出ない (切り抜きの編集と同じ)。戻ってきたとき帯に選んでいる道具が見えている。

### 5.3 丸・四角

- 画像の上 (帯の外) で左を押すと capture を取り、ドラッグで箱を作る (途中は `PreviewMark` で描くだけ、保存しない)。
- 離したとき: **離した位置の画面座標 (`PointerReleased` の point) から終点を求める**。今の左 UP の経路は位置を捨てて `PointerUp` にするので、
  書き込み中の左 UP だけは位置を持ったまま確定へ進める (途中の Move が無く、押した所と違う所で離す場合も同じ)。移動・拡大縮小の確定経路は変えない。
- 押した点と現在の点の物理座標の差が縦横とも 4 論理 px 未満なら**クリック**とみなし、押した点を中心に画面で 28 論理 px の丸 / 四角を置く (地図に印を付けるのは主にクリック)。
  それ以外は終点を今の切り抜きの範囲へ収めてからドラッグの箱を使い、**各軸が 4 論理 px (かつ元画像 1 px) に満たなければ、その軸だけ中心を保って広げる** (横だけ・縦だけのドラッグで高さ / 幅 0 にしない)。
  各軸の大きさの上限は今の切り抜きの幅・高さ。最後に箱を今の切り抜きの範囲 (元画像の `[0,1]` の内側) へ平行移動で収める (見えない場所に新しく書き込まない)。
  プレビューにも同じ規則を使う。要求した軸の長さが切り抜きの長さ以上ならその軸は切り抜きの両端をそのまま使い、浮動小数の減算で clamp の上下限を逆転させない。
- 確定ごとに `ApplyMarks` (描画) と `SaveMarks` (保存) を出す。書き込み中のまま、続けて次の印を付けられる。
- capture を予期せず失ったら、描いていた 1 つを捨てる (書き込み中のまま)。左のダブルクリックの 2 回目を無視するのは丸・四角だけとする (2 つ目を作らない)。帯・文字・消しゴムは通常の押下として扱う。
- 正円・正方形にそろえる Shift などの修飾キーは付けない (後回し)。

### 5.4 文字

- 文字の道具で画像の上を左クリックすると、**書き込み中を出て (`Idle`)**、その点にメモと同じ EDIT の入力欄を開く。
  文字は 1 回ごとに道具を選び直す。入力欄はメモの編集と同じモーダル (`ModalState::Reject(MemoEdit)`) なので、
  書き込み中と入力中を重ねる組み合わせを作らないため。
- 入力は**メモの編集の経路をそのまま使う** (`memo::Edit` に「何を編集するか」の `target: Memo | TextMark { at, size }` を足す)。
  IME は EDIT の既定の処理に任せ、変換中の Enter / Esc は EDIT に渡す (メモと同じ)。
  TextMark の 1 行 EDIT では、変換中でない Enter / Esc の `WM_CHAR` (`\r` / 0x1B) も消費する。メモの複数行 EDIT は従来のままとする。
  違いは 3 つだけ: 1 行の EDIT (改行なし)、**Enter 単独で確定** (メモは Ctrl+Enter)、入力欄の位置と幅 (押した点の右下、幅は画面で 200 論理 px を作業領域に収める。TextMark の入力欄の寸法とフォントは作成時・再同期時とも押した点の画面の monitor.dpi で求める。メモの入力欄は従来の画像の DPI のまま)。
  `target` で分ける場所 (第 1 回レビューの照合): 確定の処理 (`finish_memo`: 文字は空なら何も足さない・メモは空なら消す、上限と保存先)、
  EDIT の作成 (`memo_native` の高さ・style・上限・Enter の判定)、`item_host` の作成時と再同期の両方の位置 (今は `frame.memo` と画像の rect を渡している)、
  `board_driver` の作業領域 (画像が複数の画面にまたがるときは、押した点のある画面の作業領域に収める)。
  focus の喪失・欄外の押下で確定、Esc で取消、空なら何も作らない (メモと同じ)。上限 100 UTF-16 単位は `EM_SETLIMITTEXT`。
- 確定すると `Mark::Text` を足して `ApplyMarks` と `SaveMarks`。既存の文字の書き直しはしない (消しゴムで消して書き直す)。
  帯の選択と文字を置く押下では、共通の pointer_down が出した Raise を使い、開始処理で重ねない。メニューからの開始は開始処理で 1 回 Raise する。

### 5.5 消す

- 消しゴムの道具で画像の上を左クリックすると、その点に当たる書き込みのうち**いちばん新しい 1 つ**を消して保存する。書き込み中のまま続けて消せる。
- 当たり判定は**最後に描いた形**で行う。文字の箱は DirectWrite の実測でしか分からず、文字数からの推測では日本語・絵文字・フォントの代替で描画とずれるため (第 1 回レビュー)。
  - 描画の側 (item host) が、書き込みごとに描いた窓の座標の形 (丸・四角の矩形、文字の実測の箱。最小 8 物理 px と client clip を反映) を `DrawnMarks` として持つ。
  - reducer は押下で `Effect::HitMark { item, point, revision }` を出す。Driver はメモの `CollectMemoText` と同じく**同期で終わる**効果として、
    `DrawnMarks` に純粋な当たり判定 `marks::hit(drawn, point, tolerance) -> Option<index>` を掛け、`Event::MarkHit { item, revision, index }` を返す。
  - `revision` は付箋ごとの書き込みの一覧の版 (変えるたびに 1 増やす)。reducer が持ち、`ApplyMarks { item, marks, revision }` で描画の側へ渡す。
    描画の側は `DrawnMarks` に**それを描いたときの版** (`drawn_revision`) を一緒に持つ (第 2 回レビュー)。
  - Driver は入力を処理してから描くので、消した直後の再描画の前に次のクリックが並ぶことがある。そのため描画の側は、
    `HitMark` の `revision` と `drawn_revision` が違えば当たりを探さず `index: None` を返す (古い形の番号を今の一覧に当てない)。
  - reducer は、書き込み中で同じ付箋、応答の `revision` が今の版と同じときだけ、その 1 つを消して `ApplyMarks` / `SaveMarks` を出す。
    違えば何もしない。描かれていない (読み込み中等) なら `index: None`。素早い 2 回目のクリックが無視されることがあるが、もう一度押せばよい (割り切り)。
  - 判定の規則 (純粋関数、テストでは形を注入する): 白い縁を含む描画範囲が client clip と交わらない形は除く。丸・四角は線の周り ±6 論理 px (楕円は輪郭までのユークリッド距離)、小さい (画面で 40 論理 px 未満の) ものは中まで。文字は箱。
    重なりは新しいものが先。切り抜きの端を新しい輪郭として判定しない (形は切り抜かずにそのまま、clip の外は当たらない)。何にも当たらなければ何もしない。
- 項目メニューに「書き込み」の子メニューを置く: 丸で印を付ける / 四角で印を付ける / 文字を書く / 消しゴム / (区切り) / 最後の書き込みを消す / 書き込みをすべて消す。
  後ろの 2 つは書き込みが 1 つ以上のときだけ有効。すべて消すは確認なし (メモを消すと同じ)。メニューは帯を出せない小さな付箋の入口も兼ねる。
- 取り消し (Ctrl+Z) とやり直しは作らない。消しゴムと「最後の書き込みを消す」で足りるとみる (後回し)。

### 5.6 キー

- 新しいキーは足さない。書き込み中の <kbd>Esc</kbd> と、文字の入力欄の Enter / Esc だけ。
  付箋の中の入力は付箋ボード専用の固定入力で `KeyAction` に入れない決まり ([付箋の設計 §9.1](reference-board-975-plan.md#91-付箋の固定入力-動かせる状態)) なので、
  [keymap-spec.md](keymap-spec.md) の付箋の固定入力の行に追記する。帯の道具に専用キーは付けない (後回し)。

## 6. 描画

- `render_plan` に純粋な描画命令を足す (`MarkOp::Ellipse / Box / Text`、帯の `ToolbarOp`)。書き込みは画像の写し方 (`plan.source` と `plan.transform`) と同じ写像で
  窓の座標へ直し、窓の大きさの中で描く (はみ出しは既存の client clip で切れる)。切り抜きの編集中の全体表示でも同じ写像で正しい位置に出る。
- 写像は**往復できる 1 組の関数**にまとめる: 元画像の正規化座標 ⇄ `plan.source` の中の単位座標 ⇄ `plan.transform` ⇄ 窓の座標。
  押下の点から元画像の座標を求める入力側もこれを使う。既存の `geometry::source_point` は切り抜きの編集の全体表示専用で、切り抜き済みの通常の付箋には使えない。
- 文字の大きさ・既定の丸の大きさの換算には、**元画像の寸法** (`ShownItem.image_size`) を使う。worker が縮めた表示用の bitmap の寸法は使わない。
- 既存の書き込みは、切り抜きとの交わりに置き換えずにそのまま描いて clip で切る。
- 順番: 画像 → 書き込み → 切り抜きの枠とホバーの二重枠 (既存) → 帯。不透明度は付箋全体に 1 回掛かる (既存の DComp の効果)。
- 文字は DirectWrite の `Yu Gothic UI` の太字、大きさは `size × 表示倍率`。文字の配置は毎回作ってよい (300 個までなので小さい)。
  `board_perf` に描画の区間を 1 つ足し、書き込みが多いときの描画時間を perf ログで見られるようにする。
- 見るだけの間も書き込みは表示する (帯は出さない)。
- Ctrl+C の「コピー」とメニューの「コピー」は今までどおり**書き込みを含めない**画像をコピーする (書き出しは後回し)。

## 7. 所有と経路 (既存の持ち主を崩さない)

| 何 | 持ち主 | 経路 |
| --- | --- | --- |
| 確定済みの書き込みの一覧 | reducer の `ShownItem.marks` | `Loaded` の `ItemRow.marks` から作る |
| 描くための写し | item window の model (`WindowModel`) | `ApplyMarks { item, marks }` / `PreviewMark { item, mark }` → `Redraw` |
| 帯の表示 | reducer の判定 → `SetToolbar` | 窓の model が持ち、描画は `toolbar_layout` から |
| 保存 | store worker | `SaveMarks { item, marks }` → `Store::update_marks`。受付順 |
| 文字の下書き | EDIT だけ (メモと同じ) | `MemoFinished` → reducer が `Mark::Text` を足す |
| 描いた形 (消しゴムの当たり判定用) | item host (描画の側) | 描画のたびに作り直す。`HitMark` → 同期で `MarkHit` を返す。reducer は revision を照合して消すかを決める |

- すべて board スレッドの中。App・egui・detached・viewport には触れない。設定 (`Settings`) にも足さない。
- 変更の受付が止まっている (`ChangeState::Stopped`) ときは入れない・帯を出さない (`edits_available` に乗る)。

## 8. 設計の簡素化で採った手 (CLAUDE.md「状態の組み合わせを減らす」)

- 書き込み中を `Cropping` と同じ「編集の区間」の側に入れ、受付の分け方を新しく作らない。ほかの付箋の操作・貼り付け・ドロップは区間中は受け付けない。
- 文字は書き込み中を出てからメモの編集のモーダルに乗せ、「書き込み中 × 入力中」を作らない。
- 帯は画像の窓の中に描き、別の窓を作らない (ホバーが 2 つの窓にまたがらない)。
- 確定のたびに 1 つずつ保存し、「描いた途中」を保存しない (保存の時点は操作の確定時だけ、の既存の規則)。取消で消えるのは描いている途中の 1 つだけ。
- 色・太さは保存しない固定値にし、値の形を小さくする。
- 採らなかった手: 書き込み中に別の付箋を押したら出てその押下を通常どおり扱う案 (取消と通常の押下を同じ入力で続けて扱う組み合わせが増える)。

## 9. まれな失敗は割り切る

まれな失敗は割り切り (ログ + 通知)。保存の失敗は既存の「変更の受付を止める」(付箋の設計 §14) に乗せ、書き込み専用の回復は作らない。
読めない marks は §3.2 のとおり既存の不正な行の扱い。

## 10. 後回し

このうち色・太さの選択と文字の大きさは [§1.1117 の設計](ref-board-mark-styles-1117-plan.md) で実装する。

線・矢印・手描きのペン・蛍光ペン、色と太さの選択、チェック印などのスタンプ・連番、書き込みの選択・移動・大きさの変更・文字の書き直し、
取り消し / やり直し (Ctrl+Z)、正円・正方形にそろえる修飾キー、帯の道具の専用キーとホバーの説明、書き込み込みのコピー・ファイルへの保存、元画像への焼き込み、
見るだけの間の書き込み。

## 11. テスト (実装で足す。名前は目安)

- `store`: 2 → 3 の移行で既存の行・memo を保ち marks が `''` になる。1 → 3。新規は 3。4 は書き換えない。遅れた位置・表示・切り抜きの保存が marks を消さない。複製が写す。不正な marks の行が不正扱い。
- `marks` (純粋): JSON の往復、上限、範囲外・NaN の拒否、回転 4 通り × 反転 × 切り抜きでの写像 (丸の箱・文字の点)、クリックの既定の大きさ、切り抜き範囲への収め方、消しゴムの当たり判定、`toolbar_layout` の収まり判定。
- `board_state` (reducer): 帯のクリックで入る / 替える / 出る、Esc・右クリック・隠す・切り替え・見るだけ・削除・DPI での取消と確定済みの保持、
  クリックとドラッグの確定で `ApplyMarks` + `SaveMarks`、capture の喪失、ほかの付箋の押下・メニュー・貼り付け・ドロップの拒否、
  文字で `Idle` へ出てメモの経路が `TextMark` で開く、Enter 単独の確定、空の文字、上限、変更停止中の拒否。
  横だけ・縦だけ・逆向き・切り抜きの端のドラッグ、Move の無い Down → 別の位置の UP、`MarkHit` の revision の不一致、
  消した直後の再描画の前に並んだ 2 回目の `HitMark` が古い形を使わない (Driver の契約テスト)、書き込み中のコピーの許可、帯の表示の値の変化 (Idle → 移動・道具の切り替え)。
- `render_plan`: 書き込みと帯の命令の順番と座標。
- Driver の契約テスト (`board_memo_contract_tests` と同じ形): 文字の入力欄の開閉と確定が本番の Driver を通る。

関連テストの filter の目安: `test(/ref_board::/)`。lib 全件は流さない (共有の土台は変えない)。

## 12. 文書の更新 (実装と同時)

付箋の設計 ([reference-board-975-plan.md](reference-board-975-plan.md)) の §9.1 の表・§14 の版の記述、[keymap-spec.md](keymap-spec.md) の付箋の固定入力の行、
マニュアル [ref-board.html](../htdocs/mimageviewer/manual/ref-board.html)、バックログ §1.1113。製品ページのカードは版の公開時に統括が判断する。

## 13. 実機で確かめること (未確認)

帯の見た目と大きさ、高 DPI と混在 DPI、ホバーで出し消しするときのちらつき、IME での文字の入力 (変換中の Enter / Esc、確定)、
文字の大きさと読みやすさ、書き込みが多いときの描画の速さ、v6.2 で v6.3 の DB を開いたときの通知。

## 14. 独立レビューの記録

### 第 1 回 (2026-12-16、Codex `gpt-6.1-sol` / xhigh / read-only、第 1 版 5bc9ef347 に対して)

判定 ACCEPT_WITH_CHANGES。P1 なし。P2 3 件をすべて第 2 版に反映した:

1. 横だけ・縦だけのドラッグで高さ / 幅 0 の箱になり `NormRect::is_valid` を満たさない → 各軸の最小と、切り抜きの範囲への収め方を §5.3 に定義。
2. 左 UP の位置を今の経路 (`PointerReleased` → `PointerUp`) が捨てる → 書き込み中の左 UP は離した位置で確定 (§5.3)。
3. 文字の消しゴムの判定に描画の実測が要るのに経路が無い → 描画の側が描いた形を持ち、同期で終わる効果で当たりを返す (§5.5)。

照合の結果として §3.2 (移行の段・不正な行の扱い)、§4 (帯の表示の比較の単位・同じ物理矩形)、§5.1 (`Cropping` の分岐の分け方・コピーを許す・`can_edit` は Idle のまま)、
§5.4 (`target` で分ける場所)、§6 (往復の写像・元画像の寸法) を追記した。保存の形 (列 + JSON)・版の移行・旧版での拒否・メモの入力欄の使い回し・帯の構成は妥当との判定。

### 第 2 回 (2026-12-16、同じ Codex セッションを継続、第 2 版 f3aec8eb4 に対して)

判定 ACCEPT_WITH_CHANGES。§5.3 の 2 件と照合の追記は閉じた。P2 1 件: 当たり判定に使う描いた形の一覧そのものの版を照合しないと、
削除と次の問い合わせが再描画の前に並んだとき古い番号を今の一覧へ当て得る → `drawn_revision` を持たせ、不一致なら当たりを返さない契約を §5.5 に追加 (第 3 版)。

### 第 3 回 (2026-12-16、同じセッション、第 3 版 a437ae5f7 に対して)

判定 ACCEPT。

### 独立実装レビュー (2026-12-16、記録は設計担当 ClaudeCode)

実装担当は Codex `gpt-6.1-sol` / high。指摘への対応の中身は §15.5〜§15.7。

- 1 回目 (f1ff97e35 に対して、3 者並行):
  - Codex `gpt-6.1-sol` / xhigh: ACCEPT、指摘 0。
  - Codex `gpt-6.3-astra` / high: REJECT (P1 1・P2 3・P3 3)。
  - agy (`gemini-4-neon-high`): REJECT (P1 1・P2 2・P3 2)。
  - 合わせて 10 件。設計担当がコードで確かめ、すべて正しかった。P1 は切り抜き済みの画像で `clamp` の上限が下限を割る panic で、Astra と agy の両方が挙げた。
- 2 回目以降は、利用者の判断で独立レビューの担当を `gpt-6.3-astra` / high に替えた (agy は付けない)。
  - 2 回目 (e2715fc56): ACCEPT_WITH_CHANGES (P2 2・P3 1。1 回目の 2 件の残り、楕円の距離の桁落ち、境界に接するだけの四角)。
  - 3 回目 (f1cef42e5): ACCEPT_WITH_CHANGES (P2 1・P3 1。どちらも境界ちょうどの上の浮動小数の誤差)。
  - 3 回目の後、境界の比較を 1 つの許容誤差 `BOUNDARY_EPS` に揃えた (§15.7)。重大度は統括の決めた区切りで扱った: 境界ちょうど (1 px 未満) の上の誤差だけで変わるものは P3 で受け入れを妨げず、P2 以上は通常の操作で見て分かる誤りだけ。
  - 4 回目 (b16decd7a): ACCEPT、指摘 0。

## 15. 実装記録 (2026-12-16、Codex)

**ビルド・テスト・独立レビューは未実施 (設計担当が行う)**。実機の挙動は未確認。
cargo (build / check / test / fmt / clippy)・rustfmt・製品バイナリの起動・ネットワーク・コミット・ブランチ操作は行っていない。
静的な検査として UI glyph lint と git diff --check を実施した。実行時の証拠ではない。

### 15.1 前提と実装の細部

指定の前提はコードで照合し、設計との矛盾は見つからなかった。付箋の入力は native HWND → item_input → board reducer で、本体の KeyAction は通らない。
通常の左 UP は PointerReleased の位置を捨てて PointerUp にする経路を保ち、Marking だけは受信した UP の位置で終点を求める。
メモは Reject(MemoEdit) と同期の CollectMemoText → MemoFinished で終わる。その経路に TextMark target を載せ、HitMark も Driver の同期の effect_results に MarkHit を返す。

- marks.rs は JSON の読み書き・検査、往復の写像、図形の箱、帯の位置、描いた形の当たり判定を持つ。NormPoint は既存の Point の別名。
  永続値の点・矩形は元画像の [0,1]、文字の size は正の有限な f32 (元画像 px)。矩形は幅・高さが正でなければ受け付けない。
  クリック判定には押した点と現在の点の物理座標を使う。ドラッグの箱は current を crop 内へ収めてから計算し、最小寸法の調整後に crop へ収める。
- board_marks.rs に Marking 専用の操作を分けた。edit_session_item は切り抜きと書き込みの編集対象だけを返す。
  共通の受付・ポインタの再照合にはこの helper、図形の入力・capture・Esc には専用分岐、切り抜き命令と切り抜きの DPI 復元には従来の分岐を使う。
  can_edit は Idle 限定のまま。コピーは従来の画像だけを渡し、Marking 中も許す。
- 入力の帯と座標変換は draw_batch::physical と同じ整数化を使う。帯の値は対象 ID と選択道具の全体を比較する。
  道具だけを替えるときは同じ付箋への SetToolbar を 1 回出す。背景と余白への押下も通常の移動へ落とさない。
- 保存は schema 3。新規は memo と marks の列を持ち、既存は 1 → 2 → 3 を順に進める。
  SaveMarks は専用 UPDATE と store worker の FIFO を通る。複製も marks を写す。既存の位置・view・crop・memo の UPDATE は marks に触れない。
- render_plan の MarkOp / ToolbarOp / DecorationOp を native 描画と純粋なテストで共用する。
  画像 → 書き込み → 既存の枠 → 帯の順。文字は元画像寸法に基づく倍率で、最小 8 物理 px、Yu Gothic UI 太字、正立。
  marks_paint は書き込みと帯を含む装飾の描画区間を 1 回集計する。
- item host の DrawnMarks は描画成功時にだけ入れ替え、形の index・client clip・DPI・描いた時の revision を持つ。
  文字の箱は DirectWrite の metrics と白い縁から作る。HitMark は描画の revision が一致しなければ index を返さない。
  reducer も所有者・道具・revision・index を検査する。headless の Driver 契約テストは文字の実測箱を注入し、文字数からは推測しない。
- memo::Edit に target を追加した。EDIT の作成時と再同期に同じ位置 helper を使い、TextMark は 1 行・100 UTF-16 単位・Enter 単独で確定。
  Driver は文字を押した点の monitor、メモは適用済み画像 rect の monitor を解決する。IME の既定処理と session 付きの終端は維持する。

設計書の機能・所有・受付方針からの逸脱はない。再試行や書き込み専用の回復は追加していない。

### 15.2 変更したファイル

- 新規: src/ref_board/marks.rs、board_marks.rs、board_marks_tests.rs、board_marks_contract_tests.rs。
- 保存・値: model.rs、store.rs、store_worker.rs。
- 操作・効果: board_state.rs、board_input.rs、board_item_menu.rs、board_driver.rs、board_thread.rs、notices.rs。
- 描画: render_plan.rs、item_render.rs、item_window.rs、item_host.rs、draw_batch.rs、board_perf.rs。
- 文字: memo.rs、memo_native.rs。登録: mod.rs。
- 既存テストの列 / 帯の効果 / 描画の記録: board_state_tests.rs、board_contract_tests.rs、display_materials.rs、store.rs、item_window.rs、board_item_menu.rs。
- 文書: 本書、reference-board-975-plan.md §9.1 / §14、keymap-spec.md の固定入力、next-release-backlog.md §1.1113、マニュアル ref-board.html。

### 15.3 追加・修正したテストの完全名 (未実行)

共有 fixture に新しい列を追加しただけの既存テストは個別列挙せず、追加または期待値を修正したテストを列挙する。

```text
ref_board::marks::tests::json_roundtrip_limits_and_invalid_values
ref_board::marks::tests::source_client_roundtrip_all_rotations_flips_and_crops
ref_board::marks::tests::click_axis_minimum_reverse_and_outside_drags_fit_crop
ref_board::marks::tests::toolbar_shared_layout_reserves_grips_and_rejects_small_images
ref_board::marks::tests::hit_uses_drawn_shapes_newest_first_clip_and_drawn_revision
ref_board::board_state::tests::marks::toolbar_click_enters_switches_exits_and_background_never_starts_a_drag
ref_board::board_state::tests::marks::mark_release_uses_up_position_without_move_and_commits_each_shape_once
ref_board::board_state::tests::marks::cropped_rotated_marks_use_the_same_rounded_window_map_for_press_and_release
ref_board::board_state::tests::marks::mark_capture_loss_discards_only_preview_and_lifecycle_cancels_the_session
ref_board::board_state::tests::marks::marking_rejects_other_items_new_edits_paste_drop_but_allows_copy
ref_board::board_state::tests::marks::text_exits_marking_into_memo_target_and_empty_invalid_limit_and_stop_are_rejected
ref_board::board_state::tests::marks::mark_hit_checks_owner_tool_revision_and_deletes_only_the_returned_index
ref_board::board_thread::driver::contracts::marks::text_mark_edit_uses_production_driver_commit_focus_outside_empty_and_cancel_paths
ref_board::board_thread::driver::contracts::marks::text_editor_creation_and_resync_use_clicked_monitor_work_area
ref_board::board_thread::driver::contracts::marks::eraser_second_queued_click_cannot_use_shapes_from_before_the_first_deletion
ref_board::board_thread::driver::contracts::marks::eraser_uses_injected_measured_text_bounds_and_clipped_shape_not_character_count
ref_board::board_thread::driver::contracts::marks::item_menu_mark_tools_and_clear_commands_are_enabled_from_current_marks
ref_board::board_thread::driver::contracts::marks::marks_remain_in_view_only_and_roundtrip_hide_reload_and_duplicate
ref_board::memo::tests::text_mark_target_uses_single_line_limit_enter_and_transformed_anchor
ref_board::render_plan::tests::marks_follow_cropped_source_and_draw_before_overlays_then_toolbar
ref_board::store::tests::marks_migration_preserves_memo_and_dedicated_writes_survive_late_geometry_saves
ref_board::store::tests::invalid_marks_reject_the_board_load_and_invalid_writes_leave_saved_marks
ref_board::store::tests::memo_migration_preserves_trial_items_and_dedicated_writes_survive_late_geometry_saves
ref_board::store::tests::new_database_has_version_incremental_vacuum_wal_and_foreign_keys
ref_board::store::tests::unknown_version_preserves_original_bytes_schema_rows_and_pragmas
ref_board::board_state::tests::hover_observation_owns_border_hint_and_ignores_late_leave_and_unchanged_moves
```

関連 filter は test(/ref_board::/)。実装担当では実行していない。

### 15.4 引き継ぎと未確認

設計担当で rustfmt、コンパイル、上記と既存 ref_board の回帰テスト、実装の独立レビューを行う。
型・可視性・cfg・import・enum の分岐はコード読みで照合したが、コンパイラでは未確認。
特に Windows の DirectWrite / D2D 呼出し、Memo target 追加後の native EDIT の style と高さ・位置、共有 recording host に追加した描画と当たり判定の型はコンパイル時の点検対象。

実機での帯の見た目、ホバーの出し消し、混在 DPI、IME、文字の読める大きさ、300 個の描画時間、旧版で schema 3 を開いたときの通知は §13 とともに未確認。
検証用バイナリは作っていない。設計担当のビルドと自動検証の後に扱う。


### 15.5 独立実装レビュー 1 回目の指摘への対応 (2026-12-16)

設計担当が独立実装レビュー 1 回目の指摘をコードで照合した旨を受領し、以下を修正した。判定は記載しない。
設計担当からの証跡: 修正前 f1ff97e35 は ref_board:: の 544 件成功、src/ref_board に新しい警告なし。
今回の修正のビルド・テスト・独立レビューは未実施 (設計担当が行う)。rustfmt も未実施。実機の挙動は未確認。

1. marks::shape は要求長が軸全体以上なら (low, high) を返し、残る clamp の上限にも max(low) を適用する。0.1..1.0 / 0.1..0.7 をテストに追加。
2. current を crop へ収めてから箱を作り、窓外のドラッグで anchor 側の辺を移さない。左右上下と回転・反転の組をテストに追加。
3. 消しゴムは白い縁を含む描画範囲と clip の交差を先に検査し、完全に隠れた新しい形が古い可視の形を遮らないようにした。
4. MarkDrag に physical_anchor / physical_current を追加し、4 論理 px の境界を物理座標の差で判定する。3 / 4 / 5 px と開始位置を変えるテストを追加。
5. ダブルクリックの 2 回目の拒否は丸・四角だけに限定した。帯の切り替え・終了と消しゴムの削除のテストを追加・修正。
6. memo::Target::editor_dpi を native と recording host で共用し、TextMark は作成時・再同期時とも monitor.dpi を使う。メモは画像の DPI を使う。混在 DPI のテストは両時点の幅を検査する。
7. 楕円は輪郭への距離を単調な方程式の二分法で求める (軸上は別式)。膨張した楕円での代用をやめ、横長・縦長の両端近くの距離をテストに追加。
8. 押下で Raise 済みの入口を明示し、帯の選択と文字編集の開始で Raise を重ねない。メニューの入口は Raise する。Driver の worker 要求数で各 1 回を検査するテストを追加。
9. TextMark の非変換中の Enter / Esc の WM_CHAR を消費する。変換中とメモの EDIT は既定処理へ渡す。純粋な判定のテストを追加。
10. recording host は mark_preview も描画命令に渡して記録する。本番 Driver の Down → Move → Move → UP / capture 喪失で、Frame と描画命令の座標の変化、未確定時の DB の不変、終了時のプレビュー消去を検査するテストを追加。

変更: marks.rs、board_marks.rs、board_input.rs、memo.rs、memo_native.rs、item_host.rs、board_contract_tests.rs、board_marks_contract_tests.rs、本書。
今回の追加・修正テストの完全名 (未実行):

```text
ref_board::marks::review_tests::fractional_crop_full_and_outside_drags_and_oversized_click_never_invert_clamp
ref_board::marks::review_tests::outside_endpoints_preserve_anchor_edges_for_rotations_and_flips
ref_board::marks::review_tests::click_boundary_uses_physical_deltas_at_different_origins
ref_board::marks::review_tests::hidden_new_outline_does_not_mask_visible_old_outline
ref_board::marks::review_tests::thin_ellipse_distance_accepts_six_pixels_near_both_tips
ref_board::marks::tests::click_axis_minimum_reverse_and_outside_drags_fit_crop
ref_board::memo::tests::text_mark_char_suppression_and_editor_dpi_leave_memo_and_ime_unchanged
ref_board::board_thread::driver::contracts::marks::text_editor_creation_and_resync_use_clicked_monitor_work_area
ref_board::board_thread::driver::contracts::marks::eraser_second_queued_click_cannot_use_shapes_from_before_the_first_deletion
ref_board::board_thread::driver::contracts::marks::driver_moves_preview_without_saving_then_release_or_capture_loss_clears_it
ref_board::board_thread::driver::contracts::marks::pointer_toolbar_double_clicks_and_text_and_menu_entry_raise_once
```

ビルド時の重点: MarkDrag の追加フィールドの初期化、EDITOR の作成時と再同期時の DPI の可視範囲、Windows の WM_CHAR 分岐。実機の警告音・IME と混在 DPI の見た目は未確認。


### 15.6 独立実装レビュー 2 回目の指摘への対応 (2026-12-16)

対象 e2715fc56 の指摘 3 件について、設計担当がコードで照合した旨を受領して修正した。
設計担当から、旧式の距離計算は Python でも、中心の本来の距離 9 px に対して 5.0625 px になるとの共有があった。実装担当による実行結果ではない。
今回のビルド・テスト・rustfmt・独立レビューは未実施 (設計担当が行う)。実機の挙動は未確認。cargo・コミット・内部の helper レビューは行っていない。

1. ellipse_distance の二分法は u = t + b² へ変数を替えた。分母は短軸側が u、長軸側が u + (a-b)(a+b) とし、解の近くの桁落ちを避ける。半径 0 は線分または点への距離、円は中心への距離と半径の差で計算する。100×100 px の (25,14) → (75,32) を shape → client_rect → hit_revision に通す回帰テストと、退化した楕円・軸近傍の距離のテストを追加した。
2. 四角の内側が clip を覆うかは、半開の contains ではなく上下左右を等号込みで直接比較する。楕円は白い縁までの距離が半幅と等しいだけでは可視としない。四角と楕円で、clip 全体を囲んで接するだけ・わずかに描かれる・完全に隠れる、の 3 状態を検査するテストを追加した。
3. 物理座標の境界テストに幅 400 px・開始 112 px を追加した。reducer にも Down (112,100) → Move なし → UP (116,100) を追加し、28 px のクリック図形ではなく 4 px のドラッグ図形を確定することを検査する。

変更ファイル: src/ref_board/marks.rs、src/ref_board/board_marks_tests.rs、本書。
追加・修正テストの完全名 (すべて未実行):

```text
ref_board::marks::review_tests::integer_drag_ellipse_center_roundtrip_stays_outside_eraser_tolerance
ref_board::marks::review_tests::degenerate_ellipse_distance_is_distance_to_segment_or_point
ref_board::marks::review_tests::enclosing_outline_contact_is_hidden_but_positive_clip_overlap_is_visible
ref_board::marks::review_tests::click_boundary_uses_physical_deltas_at_different_origins
ref_board::board_state::tests::marks::four_pixel_release_without_move_is_drag_at_rounding_sensitive_origin
```

未確認: 今回の型・コンパイル・自動テスト、実機での消しゴムの挙動。静的な差分検査のみ実施。


### 15.7 独立実装レビュー 3 回目の指摘への対応 (2026-12-16)

対象 f1cef42e5 の指摘 2 件について、設計担当から Python による同じ式の計算結果 (2.2499999999999942 / 6.000000000000002) とともに共有を受けて修正した。実装担当による実行結果ではない。判定は記載しない。
今回のビルド・テスト・rustfmt・独立レビューは未実施 (設計担当が行う)。実機の挙動は未確認。cargo・コミット・内部の helper レビューは行っていない。

共通の規則:

- marks.rs の BOUNDARY_EPS = 1e-6 は DPI に依存しない物理 client px の許容誤差。保存する正規化座標の検査には使わない。
- 消しゴムの当たりは距離 <= tolerance + EPS として境界を含む。四角の outer は EPS を含む包含、inner は EPS 分以上内側への侵入だけを除外する。文字の箱も同じ包含を使う。
- 可視判定は距離 < half - EPS として、白い縁が clip にちょうど接するだけを除く。四角の inner による clip 全体の包含と、外側の描画範囲の重なりにも同じ定数を使う。楕円・円でもこの規則を共用する。
- 小さい形の 40 論理 px 未満の判定は threshold - EPS 未満に揃える。楕円の内側の境界は物理 px の距離による許容を共用する。
- native client の外へ判定を広げないため、clip の点の所有と帯の矩形は従来の半開区間のまま。これは形の境界の許容とは別の窓の所有規則。

1. 円でない楕円の可視判定に上の規則を適用した。指定の矩形 (-40.25,-45,384,216) / clip (0,0,304,126) と、隅を基準とする拡大縮小で接触距離を 0.01 px ずつ両側へ動かす回帰テストを追加した。hit_revision まで通し、接触と完全に隠れた形を除外する。
2. 軸を入れ替えた後の x == 0.0 は (y-b).abs() を返す。水平・垂直両方向の短軸の両側で、6 px ちょうどと EPS 内は当たり、6 + 0.01 px は外れることを検査するテストを追加した。

四角の inner / outer と small の境界、四角と円の clip 接触・EPS 内の微小な重なり・0.01 px の重なりもテストに追加した。
変更ファイル: src/ref_board/marks.rs、本書。
追加テストの完全名 (すべて未実行):

```text
ref_board::marks::review_tests::noncircular_ellipse_clip_contact_uses_shared_physical_boundary_allowance
ref_board::marks::review_tests::minor_axis_six_pixel_boundary_hits_in_both_orientations
ref_board::marks::review_tests::eraser_box_inner_outer_and_small_boundaries_share_the_allowance
ref_board::marks::review_tests::ink_clip_overlap_requires_more_than_the_allowance_for_box_and_circle
```

未確認: 今回の型・コンパイル・自動テスト、実機での消しゴムの操作感。静的な差分検査のみ実施。
