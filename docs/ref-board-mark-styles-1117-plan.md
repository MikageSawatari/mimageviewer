# §1.1117 付箋の書き込みの色・線の太さ・文字の大きさ — 設計

作成: 2026-12-17 / ClaudeCode (設計担当)。状態: **v6.4 は第 3 版の範囲 (§1〜§5・§6 以降、設計レビュー ACCEPT) で実装する** (2026-12-17 利用者決定「では案3にしようと思います。」)。
**§5A (付箋の上の外の帯) は v6.4 に入れず、[§1.1131](next-release-backlog.md) へ分けた** (外のタイトルバーとホバー中の情報の表示。§5A 第 6 版とレビュー 4〜6 回目の記録は §5A・§13 に残し、§1.1131 の土台にする)。
バックログ: [next-release-backlog.md §1.1117](next-release-backlog.md)。土台: [§1.1113 の書き込みの設計](ref-board-marks-1113-plan.md)。

**実行時の挙動について、この文書の中に設計担当の観測はない** (製品バイナリは起動していない)。
コードに関する記述は、2026-12-17 の master (5087b3155) を読んだもの。

---

## 1. 要望と範囲

- 要望 (利用者の言葉): 「色や線の太さ、フォントサイズも選べると良さそうでしょうか（あらかじめ設定した何種類から選ぶような形で）」。
- 入れるもの: これから置く書き込みの**色** (丸・四角・文字)、**線の太さ** (丸・四角)、**文字の大きさ** (文字) を、決めた数種類から選ぶ。
  選ぶ場所は道具の帯 (§1.1113 §4) と右クリックの「書き込み」。
- 入れないもの: 自由な色・数値の入力、置いた書き込みの色・太さの変更 (書き込みの選択・編集は §1.1113 §10 のとおり後回し)、新しいキー。

## 2. 選べる値 (2026-12-17 利用者決定)

| 種類 | 選択肢 (案) | 既定 |
| --- | --- | --- |
| 色 (6) | 赤 `#E5262E`・青 `#1E6FE0`・緑 `#1FA33A`・黄 `#F5C400`・白 `#FFFFFF`・黒 `#1A1A1A` | 赤 (v6.3 の固定色) |
| 線の太さ (3) | 細い 2・ふつう 3・太い 5 (論理 px、画面で固定) | ふつう 3 (v6.3 の固定値) |
| 文字の大きさ (3) | 小 12・中 16・大 24 (置くときの画面の論理 px) | 中 16 (v6.3 の固定値) |

- **利用者の決定 (2026-12-17、統括経由)**: 帯に「書き方」を足す案 A (利用者の言葉「1.1117ですが、案Aがよさそうです。」)。
  あわせて要望 (利用者の言葉):「付箋の上にスペースがある場合、付箋の外側にアイコンをだせないでしょうか。現状でも付箋の上の中央はしは書き込みできない状態なので、その解消にもなると思います。付箋がスクリーン上部の場合は今のように内側に潜り込むようにできますか？」→ §5A。
- (第 3 版の時点の判断の材料) 丸・四角・文字を選んでいる書き込み中、帯の右に「書き方」のボタンの分 (26×28 論理 px) だけ帯が広がり、そこへは書き込めなくなる (§5)。
  避ける案は「帯には足さず、右クリックの『書き込み』だけで選ぶ」(帯の範囲は今とまったく同じ、選ぶ手間は増える)。設計担当の推しは帯に足す案。
- **利用者の決定 (2026-12-17、統括経由、利用者の言葉「了解です」)**: 下の 3 点を案のとおりとする。(1) 色 6・線の太さ 3・文字の大きさ 3 と既定、黄と白には暗い縁を自動で付ける。(2) 選んだ値は mIV を終えるまで覚え、次の起動で既定に戻す (§4)。(3) DB の形式の版は上げず、JSON に省略できる鍵を足す (§3 の v6.3 へ戻したときの割り切り)。
- 既定はどれも v6.3 の固定値と同じにする。今の使い方は何も変わらない (選ばなければ v6.3 と同じ書き込みになる)。
- 縁: v6.3 は白い縁 (線は 1.5 倍幅の白、文字は 1 px のふちどり)。白・黄の書き込みでは白い縁が読みにくいので、**縁の色を書き込みの色から決める**:
  相対輝度 (sRGB → 線形の重み付き和) が 0.5 を超える色は暗い縁 (`#1A1A1A`)、それ以外は白。表に依らず色の値だけから決める純粋関数 `marks::halo_for(color)` にする。
  6 色では黄 (約 0.59)・白が暗い縁、ほかは白い縁。
- 文字の大きさは、今と同じく「画面の論理 px を、置くときの表示倍率で元画像の px に直した値」を保存する (`Mark::Text.size`、保存形式は変わらない)。選んだ段の数は保存しない。

## 3. 保存 (リリース済みのデータ)

**対象はリリース済み** (`items.marks` は v6.3.0 で出荷)。CLAUDE.md「永続データ・スキーマ変更時の判断」に従う。

- DB のスキーマは**変えない** (`user_version` は 3 のまま、移行の段は足さない)。変わるのは `items.marks` の JSON の中身だけ。
- JSON の版 `v` は **1 のまま**にし、各書き込みに**省略できる鍵**を足す:
  - `"c": "#RRGGBB"` (丸・四角・文字)。大文字・小文字の 16 進 6 桁。
  - `"w": <数>` (丸・四角だけ)。線の太さの論理 px。有限で 1 以上 12 以下。
  - 鍵が**無い**ときは v6.3 の値 (`#E5262E` / 3)。**v6.3 の書き込みはそのまま v6.3 の見た目で読める**。鍵があって値が `null` のときは不正 (鍵の無いときと区別する)。
  - 鍵の無いときの値は `LEGACY_COLOR` / `LEGACY_WIDTH` の定数とし、UI の既定 (`MarkStyle::default()`) とは別に置く (今は同じ値。将来 UI の既定を変えても v6.3 の書き込みの見た目は変わらない。第 2 版、レビュー確認事項)。
  - 書くときは丸・四角に `c` と `w`、文字に `c` を毎回書く (既定と同じ値でも省かない。将来既定を変えても置いた書き込みの見た目が変わらない)。
  - 値の検査は**範囲で**行い、選択肢の表との一致は求めない (将来の版が選択肢を足しても、範囲内なら読める)。
    `c` の形が違う・`w` が範囲外・数でない、は今と同じく「その書き込みは不正」= その行が不正 (§1.1113 §3.2 の既存の扱い)。文字に `w` があっても無視する。
- 版を 2 に上げない理由: v6.3 の読み込みは `v != 1` を不正とし、不正な行が 1 つあると**そのボードの一覧の読み込み全体が失敗**する (`store.rs`)。
  版を上げると、v6.4 で色を付けた後に v6.3 へ戻した利用者は、そのボードを開けなくなる。
  鍵の追加なら、v6.3 の読み込みは知らない鍵を見ない (`from_json` は鍵を名指しで読むだけ) ので、**v6.3 でも色を除いた赤い書き込みとして開ける**。
- v6.3 へ戻した後の割り切り: v6.3 でその付箋の書き込みを変える (置く・消す) と、v6.3 は `c`/`w` を書かないので、その付箋の書き込みは赤・ふつうに戻る。
  v6.3 で付箋を複製すると、複製先の書き込みも赤・ふつうになる (原本は残る。文字の大きさは残る。第 2 版、レビュー P3-5)。ほかの付箋・書き込みは変わらない。新しい版を古い版に戻す使い方は通常の使い方ではないとみて、これで割り切る (ボードが開けなくなるよりよい)。2026-12-17 に利用者が了承。

## 4. 値の形

```text
Mark = Ellipse { rect, color: MarkColor, width: f32 }
     | Box     { rect, color: MarkColor, width: f32 }
     | Text    { at, size, text, color: MarkColor }
MarkColor = 0xRRGGBB (u32 の新しい型。描画では sRGB として扱う)
MarkStyle { color: MarkColor, width: f32, text_size: f32 }   // これから置く書き込みの書き方
```

- 選択肢の表は `marks` に 1 か所だけ置く (`COLORS: [(MarkColor, &str); 6]`、`WIDTHS: [(f32, &str); 3]`、`TEXT_SIZES: [(f32, &str); 3]`)。帯とメニューの両方がこの表を使う。
- `MarkStyle` の持ち主は reducer (`BoardState`)。**ボード全体で 1 つ** (付箋ごと・道具ごとではない。線の太さと文字の大きさは別の値なので、丸と文字を行き来しても互いに変わらない)。
- 保持の期間 (2026-12-17 利用者決定): mIV を終えるまで覚え、次の起動では既定に戻る。設定 (`Settings`) にも `ref_board.db` にも保存しない
  (`ref_board.db` に持つならスキーマの変更と移行が要る。設定に持つなら §1.1113 §7「設定に足さない」を変える)。
- 選んだ書き方は**これから置く書き込みだけ**に使う。置いた書き込み・描いている途中のプレビューの扱い:
  - プレビュー (`PreviewMark`) は今の `MarkStyle` で描く。描いている途中に帯で色を替えることは、捕捉中に帯を押せないので起きない。
  - 丸・四角は確定のときの `MarkStyle` の色・太さを書き込みに写す。
  - 文字は、置く点をクリックした時点の色と大きさを `memo::Target::TextMark { at, size, color }` に写す (入力中は書き込み中を出ているので帯は無い。入力中にメニューで変えても、その文字には効かない)。

## 5. 帯

- 1 段目 (道具 4 つ、100×28 論理 px) は今のまま。ホバーだけ (`Idle`) のとき・消しゴムを選んでいるときは今とまったく同じ帯を出す。
- **2 段目は開いたときだけ出す** (第 2 版。設計レビュー 1 回目 P2: 常に 2 段目を出すと、今は書き込める画像の上端の範囲が帯に変わり、そこに丸・文字を置けなくなるため)。
  - 丸・四角・文字を選んでいる書き込み中は、1 段目の右に間 4 px を空けて「書き方」のボタン (22 論理 px、今の色の塗りの丸に縁を付けた見本) を 1 つ足す。
  - **道具 4 つのボタンの矩形は、ホバー・書き込み中・2 段目を開いた間・消しゴムのどれでも今と同じ** (今の 100 px の帯を横の中央に置いた位置。第 3 版、レビュー 2 回目 P2-1)。
    同じ場所を続けて押して「入る → 出る」とする今の操作が変わらない。「書き方」のボタンは今の帯の右端の外へ足し、外枠だけを右へ 26 px 広げる (幅 126、3 + 94 + 4 + 22 + 3)。
  - 広げた 26×28 論理 px は、丸・四角・文字を選んでいる書き込み中だけ帯になり、そこへは書き込めない (今は書き込める。**利用者の判断待ち**、§2 の末尾)。
  - 「書き方」を押すと 2 段目が開き、もう一度押すと閉じる。**2 段目で値を選んでも閉じない** (第 3 版、レビュー 2 回目 P2-2: 選ぶと閉じる形では、ダブルクリックの 2 回目が閉じた後の画像に届き、文字の道具では入力欄が開くため。色と大きさを続けて選べる)。
    閉じるのは「書き方」の再押下・道具の切り替え・書き込み中を出るとき (Esc・同じ道具・右クリック・DPI の変更・取消の場面すべて) だけ。
    開いている間は 226×54 の外枠の全体が帯 (1 段目の左右の空きも帯の背景で、押しても書き込みにならない)。外枠の外は今と同じく書き込める。
  - 開閉の状態は `Gesture::Marking` に `style_open: bool` として持ち、書き込み中を出れば消える (別の持ち主を作らない)。図形の確定・capture の喪失・道具を替えない再構築など、
    `Marking` を作り直す経路はすべて `style_open` を引き継ぐ。道具の切り替えだけが `false` にする (第 3 版、レビュー 2 回目 P3-5)。
  - 2 段目: 色 6 つ (塗りの丸の見本) → 間 8 px → 大きさ 3 つ。大きさは、丸・四角では線の太さ (横線の見本を 3 種の太さで今の色と縁で描く)、文字では文字の大きさ (「A」を 3 種の大きさで描く)。
    各ボタン 22 論理 px 四方、間 2 px、余白 3 px。2 段目の幅は 6×22 + 5×2 + 8 + 3×22 + 2×2 + 2×3 = 226 論理 px。
  - 開いている間の外枠は 2 段を囲む 1 つの角丸 (幅 226、高さ 28 + 26)。外枠と 2 段目は今の 100 px の帯と同じ中心で横にそろえる (道具 4 つの位置は動かない)。選んでいる色・大きさは選んでいる道具と同じく明るい地で示す。開いている間は「書き方」も明るい地で示す。
  - 見本は暗い帯の上でも見えるように、色の見本の丸に対照の細い輪郭 (縁と同じ規則、`halo_for` の色) を付ける。線の見本も書き込みと同じ縁付きで描く (第 2 版、レビュー P3-4)。
- 位置と大きさは今と同じく `toolbar_layout` 1 つで求め、描画と当たり判定の両方が使う。引数は `ToolbarView` (道具・開閉) から決まる:
  - 「書き方」のボタンは、**開いたときの 2 段の外枠も**今の収まりの規則 (左右の角のつかみの内側・上のつかみの下・下に 24 論理 px 以上の余り) に収まるときだけ出す。
    ボタンがあるのに開けない、という組み合わせを作らない。収まらなければ今の 1 段目 (4 つ) だけで、書き方は右クリックの「書き込み」で選ぶ。1 段目も収まらなければ帯を出さない (今と同じ)。
  - 開いている間に**書き込み中のまま**窓の大きさが変わって収まらなくなったときは、2 段目とボタンを描かず当たりも無い (`toolbar_layout` が出さない)。`style_open` はそのまま残ってよい (描画と当たりが同じ関数から決まるので食い違わない)。
    DPI の変更は今どおり書き込み中を出る (`style_open` も消える、書き方の値は残る)。
- 当たり判定は `ToolbarLayout::hit(point) -> Option<ToolbarHit>`、`ToolbarHit = Tool(Tool) | StyleButton | Color(usize) | Size(usize) | Background`。
  外枠の中は今と同じく、どこを押しても図形の操作・移動に落ちない (隙間・余白も)。
- 受付の条件 (第 2 版、レビュー P3-2): 帯の「書き方」・2 段目の押下は、その付箋の `Marking { drag: None, .. }` での左押下だけ (道具の切り替えと同じ条件)。描いている途中 (capture 中) は受けない。
  2 段目の押下では `MarkStyle` を変える。色は `color`、大きさは選んでいる道具が丸・四角なら `width`、文字なら `text_size`。同じ値を押したときは何も変わらない。ダブルクリックの 2 回目も通常の押下として扱う (2 段目は開いたままなので、同じ値の押下で何も変わらない)。
- `ToolbarView` に `style: MarkStyle` と `style_open: bool` を足す (どちらも、変わらなければ `SetToolbar` は出ない)。帯の表示の値の全体を比べて変わったときだけ `SetToolbar` を出す今の決まり (§1.1113 §4) に乗るので、色を替える・開閉すると帯が描き直される。
  `MarkStyle` は `f32` を含むので比較は `PartialEq` (表の値だけが入る)。`ToolbarView` の `Eq` は外す。

## 5A. (v6.4 では実装しない。§1.1131 へ分けた) 帯の置き場所: 付箋の上の外側、入らなければ内側 (第 4 版で追加、第 5 版で改訂。利用者の要望)

### 5A.1 決め方 (1 か所)

- 帯の置き場所は `Outside` (付箋の上の外) か `Inside` (今の位置) の 2 つ。**決めるのは純粋関数 `marks::toolbar_layout` 1 つ**で、
  入力は付箋の物理矩形 (`draw_batch::physical` で整数化した値)・DPI・`GripMetrics`・付箋のある画面の作業領域・`ToolbarView`。
  出力の `ToolbarLayout` (画面の物理座標の外枠・各ボタンの矩形・置き場所) を、**reducer の当たり判定・ホバーの判定と、帯の描画 (内は付箋の DComp、外は帯の窓) の両方が使う**。
- `Outside` にする条件: **開いたときの 2 段の外枠** (226×54 論理 px を整数化) を、付箋の上の辺に**すき間なく接して**上に置き、横は付箋の中心にそろえた矩形が、
  付箋のある画面の作業領域に収まり、かつ**同じボードの表示中のほかの付箋の画像の矩形のどれとも重ならない**こと。
  ほかの付箋は **z 順に依らず**重なりだけで見る (第 6 版。利用者の言葉「付箋の上にスペースがある場合」に合わせ、上に別の付箋があれば内に置く。
  外の帯がほかの付箋を覆うと、その付箋へのクリック・ホイール・ドロップが届かなくなるため。レビュー 5 回目 P2-3)。
  z 順を条件に入れないので、道具の押下の前面化で置き場所は変わらない (第 5 版、レビュー 4 回目 P2-2)。ほかの付箋のメモは条件に入れない
  (メモの高さは描く側の実測で reducer は持たない。メモはクリックを透過する表示なので、外の帯が出ている間に隠れるだけで操作は遮らない)。
- 条件は「開いた 2 段」で判定し、**道具・開閉・前面化では置き場所が変わらない** (道具 4 つの位置が動かない。§5 の固定の規則を外でも保つ)。
  置き場所が変わるのは、その付箋の矩形・DPI・作業領域、ほかの付箋の矩形 (表示・移動・拡大縮小・外す・追加) が変わったときだけ。
  同じ DPI のまま作業領域だけが変わった (`MonitorsResolved` で画面の情報が変わった) ときも計算し直す。書き込み中は、その付箋の大きさは変わらず、ほかの付箋は動かせず、DPI の変更は書き込み中を出る。
  書き込み中に作業領域だけが変わって外の 2 段が収まらなくなったときは、内に移る (`toolbar_layout` の値が変わるので帯の値も変わる。道具 4 つの位置は内の位置に移る。まれな画面の構成の変更なので割り切る)。
- `Outside` の並び: 1 段目 (道具 4 つ、「書き方」) の下の辺を整数化した付箋の上の辺に一致させ、2 段目はその上 (外側) に開く。
  道具 4 つの横の位置は付箋の中心にそろえた今の 100 px の帯と同じ。外では付箋の幅の制約は無いので、**小さい付箋でも 1 段目・「書き方」・2 段目をすべて出せる**。
- `Inside` は第 3 版の §5 のまま (今の位置。2 段目は下へ開く。2 段が収まらなければ「書き方」を出さない。1 段目も収まらなければ帯を出さない)。

### 5A.2 描き方: 内は今のまま、外だけ帯の窓 (第 5 版、レビュー 4 回目の推奨)

- `Inside` は**今と同じく付箋の DComp に描く** (不透明度・描画順・付箋の窓の有効化・ドロップの範囲が v6.3 のまま)。
- `Outside` だけ、**付箋の窓とは別の小さな窓** (帯の窓) に描く。描く命令は同じ `ToolbarOp` を帯の窓の座標へずらしたもの。帯の窓は付箋の不透明度を受けない (背景は今どおり 85% の暗色)。
  帯の窓は付箋 1 枚に 1 つ、item host が付箋の窓と一緒に作り・壊す (`WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`、透過にしない、`CS_DBLCLKS`、カーソルは矢印)。
  帯の窓は **owner を持たない独立の窓**とする (owner の topmost・最小化に連動させず、z 順はすべて下の規則で明示的に決める)。
  帯の窓の `WM_MOUSEMOVE` ごとに、帯の窓自身にも `TrackMouseEvent(TME_LEAVE)` を登録する (付箋の窓と同じ。帯 → デスクトップの Leave を得る。レビュー 5 回目 P3-4)。
  帯の窓の位置・大きさは `ToolbarLayout` の外枠そのもの (閉じているときは 1 段目、開いているときは 2 段の外枠)。帯の窓自身の `WM_DPICHANGED` は付箋の変更として扱わない (位置と大きさは効果で決める)。
- z 順: 帯の窓は、**出すとき・位置や大きさを変えるとき・付箋の並びを適用した後 (前面化・並び替え・「常に手前」の切り替え) に、帯の窓だけを**、
  付箋のボードが「常に手前」なら `HWND_TOPMOST`、そうでなければ `HWND_TOP` に `SWP_NOACTIVATE` で置く。付箋・メモの窓の z 順は動かさない (レビュー 4 回目 P2-4)。
  「常に手前」を**解除**するときは、付箋・メモに `HWND_NOTOPMOST` を掛ける今の処理と同じ所で、帯の窓にも (隠れていても) `HWND_NOTOPMOST` を掛ける。
  出すときも、そのときの「常に手前」に合わせて置く (`HWND_TOP` だけでは topmost の窓は通常の帯域へ戻らないため。レビュー 5 回目 P2-2)。
  置き直す契機には `FocusItem` とメモの作り直し (`restore_pair`) も含める (帯の窓のあとに通知を上に保つ)。
  その後で、今の通知を最上位に保つ処理 (`keep_notice_on_top`) を呼ぶ。こうして帯の窓は、ほかの付箋・メモに隠れない (ほかの付箋の上に重なることはある。帯が出ている間だけで、帯の下のその付箋の範囲は押せない)。
  「常に手前」でないボードでは、ほかのアプリを前面にすれば帯の窓もそのアプリの下になる (今の付箋と同じ)。

### 5A.3 帯の窓の入力

- 帯の窓の押下は、**帯の押下として**専用の命令で渡す: `Command::ToolbarPress { item, point, button, double_click }` (点は画面の物理座標)。
  reducer は今の帯の当たり判定 (`toolbar_at`、同じ `ToolbarLayout`) で受け、**今の帯の外枠の外の点は何もしない** (古い入力や隠れかけの帯の押下が、画像の上の書き込み・移動に落ちない)。
  左の押下は今の帯の押下と同じ処理 (道具・書き方・色・大きさ・背景)。
  右の押下は、外枠の中であることを確かめたうえで**今の付箋の右 DOWN の採用処理に合流**させる (前面化と押下の記録)。今の右クリックは DOWN で記録し UP で一度だけ消費してメニューを開くので、
  帯の窓の**離すは、すべてのボタンで今の `PointerReleased { item, point, button }` として渡す** (画像で押して帯で離す・帯で押して画像で離す、のどちらでも今の右クリックが成り立つ。
  書き込み中を出るのは今のメニューの開始の所。レビュー 5 回目 P2-1)。左の離すも同じ命令で渡す (帯の左の押下は capture を取らないので今の解放処理で何も起きない)。
- **有効化**: 帯の窓は focus を取らないので、受け付けた帯の窓の押下では、今の付箋の押下と同じく付箋の窓を有効化する効果 (`FocusItem`、と前面化) を出す。
  ほかのアプリから戻って帯の窓だけを押した後でも、<kbd>Esc</kbd> は付箋に届く (レビュー 4 回目 P2-5)。
- 帯の窓の移動は `PointerMove { item, point }`、Leave は `PointerLeave(item)` (5A.4)。ホイールは何もしない (外の帯の上にはホイールで拡大縮小する画像が無い)。
  図形を描いている間の capture は今どおり付箋の窓が持つ (帯の窓の上を通っても付箋の窓に届く)。帯の窓は capture を取らない。ドロップは登録しない (外の帯は画像の外)。
- Driver の `item_for_window` は帯の窓もその付箋に対応させる (ポインタの調査で使う)。

### 5A.4 ホバーが外の帯へ移っても切れない (第 5 版、レビュー 4 回目 P1)

- Idle のホバーの判定を 1 つの述語にまとめる: 「ポインタの付箋が `item`、かつ点が**付箋の画像の矩形の中**か、**その付箋の `Outside` の帯の外枠の中**」。
  帯の外枠は、表示の有無に依らない候補の配置 (`toolbar_layout` を `ToolbarView { selected: None, .. }` で求めた値) から取る。
  `toolbar_presentation` (帯)・`pointer_presentation` (ホバーの二重枠) の両方がこの述語を使う。外の帯の上では端のヒント (「Ctrl+ドラッグ: 切り抜き」) を出さない。
- `PointerLeave(item)` は、ホバー中の付箋が `item` なら**ホバーを消さずにポインタの調査 (`CollectPointer`) を出す**だけにする。
  調査 (`GetCursorPos` + `WindowFromPoint` + `item_for_window`) は帯の窓を付箋と同じ付箋と見なし、点は画面座標のままなので上の述語で外の帯の中と判定される。
  付箋 ⇄ 帯の窓の移動ではホバーは変わらず、`SetToolbar` も出ない (消えてまた出る、のちらつきが無い)。外 (デスクトップ・ほかのアプリ・ほかの付箋) へ出たときは調査の結果でホバーが消える・移る。
  遅れて届いた Leave は、今と同じくホバー中の付箋と違えば何もしない。調査の失敗 (まれ) はログだけで、ホバーは次の入力まで今の値のまま (割り切り)。
- 書き込み中は今どおりポインタが外れても帯を出したまま (ホバーに依らない)。調査の結果は今どおり `Idle` でだけ受ける。
- **書き込み中を出て、メニューを開かずに Idle に戻る押下** (帯の選んでいる道具) は、その押下の `(item, point)` を Idle のホバーの観測として置いてから帯の表示を決める。
  右クリックで出るときは今どおりメニューを開き、メニューの後は今のポインタの調査に任せる。
  帯の上で道具を押して出たとき、帯が一度消えてから調査することにならない (レビュー 4 回目 P2-3)。
  押下でない終了 (<kbd>Esc</kbd>・取消の場面) は今どおり観測を消して調査する。カーソルが外の帯の上にあれば、帯は消え、付箋の画像へ動かすとまた出る (割り切り。内の帯では今と同じく消えない)。

### 5A.5 帯の表示の値

- `SetToolbar { item, toolbar: Option<(ToolbarView, ToolbarLayout)> }` にし、reducer が `toolbar_layout` で求めた値を**そのまま**渡す。帯は渡された外枠・矩形で描く (内は付箋の DComp、外は帯の窓)。
  reducer の当たり判定も同じ関数・同じ入力から求めるので、描く位置と押せる位置が食い違わない。値の全体 (付箋・道具・書き方・開閉・配置と矩形) が変わったときだけ出す今の決まりは変えない。内 ⇄ 外が変わったときは、前の描き先 (付箋の DComp の帯・帯の窓) を消す。

### 5A.6 場面ごとの扱い

| 場面 | 扱い |
| --- | --- |
| 付箋が画面の上端に近い・左右の端で開いた 2 段が作業領域からはみ出す | `Inside` (今の位置) |
| 外の帯の場所にほかの付箋がある | `Inside` (z 順に依らない) |
| 外の帯の場所にほかの付箋のメモがある | `Outside` のまま。帯が出ている間だけメモが隠れる (メモはクリックを透過するので操作は遮らない) |
| 小さい付箋 | 外に入れば `Outside` で全部出す。入らなければ今どおり (内に入らなければ帯なし、メニューで選ぶ) |
| 移動・拡大縮小のドラッグ中、切り抜き中、メニュー・メモの編集中、見るだけ、変更の停止中 | 今どおり帯を出さない (帯の窓を隠す) |
| Idle のホイールの拡大縮小・回転 | 付箋の矩形が変わるたびに置き場所を計算し直す (外 ⇄ 内が切り替わることがある) |
| 書き込み中 | 置き場所は変わらない (大きさは変わらず、DPI の変更は書き込み中を出る) |
| ボードを隠す・切り替える・付箋を外す | 帯の窓も隠れる・壊れる (帯の値が `None`、付箋の窓と一緒に壊す) |

### 5A.7 §1.1113 §4 の判断との関係

§1.1113 §4 は「画像の外に別の窓を出す案は採らない (ホバーが 2 つの窓にまたがり、ちらつき・届かない・猶予の状態が増える)」とした。
本書は、猶予や遅延を足さずに 5A.4 の規則 (ホバーの述語を 1 つにし、Leave は調査に任せ、調査は帯の窓を付箋と同じに数える) で解く。
帯の窓は付箋の入力に変えて渡すだけで、帯の窓だけの状態 (独自のホバー・押下の状態) を持たない。内の帯は v6.3 の描き方のまま。

### 5A.8 テスト (§10 に追加)

- `toolbar_layout`: 外 / 内の判定 (作業領域の上端・左右端の境界、負の座標、96/120/144 DPI)、外の 1 段目の下の辺が整数化した付箋の上の辺と一致、ほかの付箋の有無で変わらない、
  外でも内でも道具 4 つの矩形が道具・開閉で変わらない、外の 2 段目は上へ・内の 2 段目は下へ、小さい付箋の外、
  ほかの付箋と重なれば内 (上下どちらの z 順でも同じ)・接するだけなら外、同じ DPI で作業領域だけが変わる。
- reducer: 実際の画像の外の座標で、Move (画像) → Leave → 調査 (帯の窓 = 同じ付箋、外の帯の中の点) → Move (帯の窓) で帯と二重枠が消えず `SetToolbar` が出ない。
  帯の窓 → 画像、帯の窓 → 別の付箋、帯の窓 → デスクトップ (帯が消える)、遅れた Leave。外の帯の上で端のヒントが出ない。
  `ToolbarPress` の左 (道具・書き方・色・大きさ・背景)・右 (書き込み中を出てメニュー)・外枠の外の点 (何もしない、書き込みにならない)・ダブルクリック、受け付けた押下で `FocusItem`。
  帯の選んでいる道具で出ると帯が消えずに Idle の帯になる。前面化の応答を 2 回の押下の間に挟んでも置き場所が変わらない。外の帯のとき、今は帯だった付箋の上端の中央に書き込める。
  右クリック: 画像で押して帯で離す・帯で押して画像で離す・帯の中で押して離す・対応する押下の無い UP・メニュー中の遅れた採用。
  同じ付箋・同じ道具で矩形だけが変わると `SetToolbar` が出る、外 ⇄ 内の切り替えで前の描き先が消える。
- Driver の契約テスト: `item_for_window` が帯の窓を付箋に対応させる、帯の窓の位置が `SetToolbar` の外枠と一致する、付箋の破棄で帯の窓も壊れる、
  前面化・並び替え・`FocusItem`・メモの作り直し・「常に手前」の両方向の後に帯の窓が置き直され付箋の z 順は変わらない、
  隠れている間に「常に手前」を ON → OFF → 再表示しても帯の窓が topmost に残らない、通知が帯の窓の上に残る、内の帯は付箋の描画に残る、帯の窓の Leave の追跡 (再入場の後の離脱、帯の Move が付箋の Leave より先に届く順序)。

## 6. 右クリックの「書き込み」

今の子メニュー (丸 / 四角 / 文字 / 消しゴム / 区切り / 最後を消す / すべて消す) の、道具と区切りの間に 3 つの子メニューを足す:

```text
丸で印を付ける / 四角で印を付ける / 文字を書く / 消しゴム
(区切り)
色 ▸           赤 / 青 / 緑 / 黄 / 白 / 黒        (今の色に印)
線の太さ ▸     細い / ふつう / 太い                (今の太さに印)
文字の大きさ ▸ 小 / 中 / 大                        (今の大きさに印)
(区切り)
最後の書き込みを消す / 書き込みをすべて消す
```

- 命令は `Command::SetMarkStyle(MarkStyleChoice)` (`Color(i) | Width(i) | TextSize(i)`、表の番号)。受付の時点で番号を表に照らし、範囲外は捨てる。
- 有効の条件は道具の項目と同じ (`editable`)。採用の時点でも `can_edit()` かつモーダルでないことを確かめ、満たさなければ捨てる (開いた時点と採用の時点で状態が違い得るため。第 2 版、レビュー P3-2)。
  値の適用は帯の 2 段目と同じ 1 つの関数にまとめる。文字の入力中は既存のモーダルが命令を拒否するので、入力中の文字はクリックの時点の色・大きさで確定する。新しい命令は `notices.rs` の命令の網羅の match にも足す。メニューは書き込み中には開かない (右クリックで書き込み中を出てから開く) ので、選ぶと `Idle` のまま書き方だけが変わる。
- メニューの id: 色 211〜216、線の太さ 221〜223、文字の大きさ 231〜233 (今の 201〜206・101〜104・1〜14・1000〜 と重ならない)。

## 7. 描画と消しゴム

- `MarkOp` に色と太さを足す (`Ellipse / Box { index, rect, color, width }`、`Text { .., color }`)。`render_plan` は書き込みの値をそのまま渡す。
- `item_render` は**保存から読んだ任意の RGB** に対応する。brush は 1 つの solid color brush を `SetColor` で色を替えて使い回すか、描くたびに作る (実装の判断。固定の 6 色だけを作り置く形にはしない。第 2 版、レビュー P3-4)。
  線の太さは `width × DPI / 96`、縁は今と同じ 1.5 倍幅。文字の縁は今と同じ 1 px。`mark_red` の固定の brush はやめる。
- 消しゴムの当たり判定の「白い縁を含む描画範囲が clip と交わらない形は除く」(§1.1113 §5.5) は、**その書き込みの太さ**から描画範囲を求める
  (今は `2.25 × unit` 固定の所を、`DrawnShape` に描いた太さを持たせ `0.75 × width × unit` にする)。輪郭の当たりの許容は `max(6, 0.75 × width) × unit` にする
  (今の選択肢では太い 5 px でも 3.75 < 6 で今と同じ。保存で許す幅 12 の縁 9 px も当たるようにする。第 2 版、レビュー P3-3)。
- 帯の 2 段目の見本は `ToolbarOp` に足す (`Swatch { rect, color }`、`LineSample { rect, color, width }`、文字の見本は今の「A」の線を大きさ別に縮めて使う)。

## 8. 所有と経路 (§1.1113 §7 への追加)

| 何 | 持ち主 | 経路 |
| --- | --- | --- |
| これから置く書き方 (`MarkStyle`) | reducer | 帯の 2 段目・メニューの `SetMarkStyle` で変える。`ToolbarView.style` で帯へ |
| 書き込みごとの色・太さ | reducer の `ShownItem.marks` | 確定時に `MarkStyle` から写す。保存・描画は今の `SaveMarks` / `ApplyMarks` |

すべて board スレッドの中。App・egui・detached・viewport・Remote・MCP には触れない (付箋の書き込みは外から読まない)。

## 9. 設計の簡素化 (CLAUDE.md「状態の組み合わせを減らす」)

- 書き方はボード全体で 1 つ、これから置く書き込みだけに効く。置いた書き込みの書き換えを作らないので、選択・編集の状態が増えない。
- 2 段目は書き込み中だけ出す。ホバーの帯の大きさと出し消しの条件は変わらない。
- 文字は置く点のクリックで書き方を写し、入力中の変更を効かせない (入力欄のモーダル中に値が変わる組み合わせを作らない)。
- DB のスキーマを変えず、JSON の鍵を足すだけにする (移行の段と旧版での失敗を作らない)。
- まれな失敗は割り切り (ログ + 通知)。保存の失敗は今の「変更の受付を止める」に乗る。

## 10. テスト (実装で足す。名前は目安)

- `marks` (純粋):
  - **後方互換**: v6.3 の形の JSON (`c`/`w` の無い丸・四角・文字。v6.3 のテストが書いた文字列をそのまま固定値で置く) を読むと、赤 `#E5262E`・太さ 3 になる。
  - 色・太さ付きの往復。書いた JSON が `"v":1` のままで、v6.3 の鍵 (`k`/`l`/`t`/`r`/`b`/`x`/`y`/`s`/`text`) を全部持つ (v6.3 の読み込みが読める形)。
  - 不正: `c` が `"red"`・`"#E5262"`・`"E5262E"`・数・`null`、`w` が 0・13・文字列・`null` → 不正。文字の `w` は無視。表に無い正常な色 (`#123456`)・幅 (7.5) は往復できる。
  - `halo_for`: 6 色の縁の色 (黄・白は暗い縁、ほかは白)。
  - `toolbar_layout`: 2 段目の有無 (道具ごと、収まりの境界)、`hit` が色・大きさ・道具・背景を返す、描画の命令と当たり判定が同じ矩形を使う。
- `store`: v6.3 の形の `marks` を持つ行 (スキーマ 3) を読み、既定の色・太さで読める。色付きの書き込みの保存と再読み込み。
- `board_state` (reducer): 2 段目の色・大きさの押下で書き方が変わり書き込み中のまま・`SetToolbar` が 1 回、同じ値では出ない。
  丸・四角の確定とプレビューが今の書き方を使う。文字のクリックで `TextMark` に色と大きさが写り、入力中のメニューの変更が効かない。
  道具を替えても書き方が残る (線の太さと文字の大きさは別)。「書き方」の開閉 (押すと開く・もう一度押す・道具を替える・出る・取消の場面で閉じる・値を選んでも閉じない)、開いている間の画像の上の押下が書き込みになる、
  描いている途中 (capture 中) の帯の押下を受けない、消しゴムでは「書き方」が無い、開いた 2 段が収まらない付箋ではボタンが無い。
  **今の帯の外・開いた 2 段の内側の点** (例: 300×180 px の付箋の (150, 50)) に、閉じているときは今どおり書き込める。
  - 道具 4 つの矩形がホバー・書き込み中・開いた間・消しゴムで同じ。各ボタンの中央を続けて押すと「入る → 出る」になる。色・大きさのダブルクリックで入力欄が開かない (文字の道具)。
  - `SetToolbar` は書き方の値と開閉のどちらかが変わったときだけ 1 回、両方とも変わらず、対象の付箋・帯の表示の有無・選んでいる道具も同じなら 0 回。図形の確定・capture の喪失で `style_open` が保たれ、道具の切り替え・DPI の変更で消える。
  メニューの印が今の書き方を示し、`SetMarkStyle` で変わる・範囲外の番号は捨てる。
- `render_plan`: 書き込みの色・太さが `MarkOp` に渡る。帯の 2 段目の命令の順番と座標。
- 消しゴム: 太さ 5・12 の形の可視判定と当たりが描いた太さを使う。細い線が clip の外に完全に隠れる場合は当たらない。
- 同型の経路: 既定でない書き方の書き込みで、複製・最後を消す・すべて消す・見るだけ・隠して再表示・DPI の変更・capture の喪失のあとも色・太さが保たれる。テスト用の描画の host にも色・太さを渡す。

関連テストの filter の目安: `test(/ref_board::/)`。lib 全件は流さない (共有の土台は変えない)。

## 11. 文書の更新 (実装と同時)

マニュアル [ref-board.html](../htdocs/mimageviewer/manual/ref-board.html) の書き込みの節、[§1.1113 の設計](ref-board-marks-1113-plan.md) の §3.1・§10 から本書への参照、
バックログ §1.1117。キーは足さないので keymap は変えない。

## 12. 実機で確かめること (2026-12-19 にサブ PC で一部を確認、§15。v6.3 へ戻す確認はしていない)

2 段目の見た目と大きさ、6 色の読みやすさ (明るい地図・暗い地図での縁)、太い線と大きい文字の見え方、v6.3 へ戻したときに色付きのボードが開けること。

## 13. 独立レビューの記録

### 第 1 回 (2026-12-17、Codex `gpt-6.3-astra` / high / read-only、第 1 版 d607d368c に対して)

判定 ACCEPT_WITH_CHANGES。P1 なし。保存の形 (v1 のまま省略できる鍵)・`MarkStyle` の単一の持ち主・`ToolbarView` の比較・文字の写し・メニューの id は妥当との判定。
指摘はすべてコードで確かめて正しく、第 2 版に反映した:

- P2-1: 常に出す 2 段目が、今は書き込める画像の上端の範囲をふさぐ → 2 段目を「書き方」のボタンで開閉する形に変更 (§5)。
- P3-2: 書き方の変更の受付の条件を入口ごとに明記 (帯は `drag: None`、メニューは採用時の `can_edit()`、`notices.rs` の網羅) (§5・§6)。
- P3-3: 保存で許す幅 12 と消しゴムの許容の不一致 → 可視の半幅と当たりの許容を太さから求める (§7)。
- P3-4: 黒の見本が暗い帯に埋もれる・固定 6 色の brush では保存の任意の RGB を描けない → 見本に輪郭、brush は任意の RGB (§5・§7)。
- P3-5: v6.3 での複製の制限の追記、同型の経路と `null` の試験 (§3・§10)。

### 第 2 回 (2026-12-17、同じ Codex セッションを継続、第 2 版 828b62801 に対して)

判定 ACCEPT_WITH_CHANGES。1 回目の P3-2〜5 は閉じた。指摘はコードで確かめて正しく、第 3 版に反映した:

- P2-1: 帯の幅を 126 にして中央にそろえると道具 4 つが左へ 13 px ずれ、同じ場所の再押下が別の道具になる → 道具 4 つの矩形を全状態で固定し、外枠だけ右へ広げる。
- P2-2: 値を選ぶと閉じる形では、ダブルクリックの 2 回目が画像に届き、文字の道具で入力欄が開く → 値を選んでも閉じない。
- P2-3: 閉じているときも書き込み中は帯が 26 px 広がり、今は書き込める点が帯になる → 利用者の判断に回す (§2)。
- P3-4: 同じ値で `SetToolbar` が出ない、の試験の条件 → 値と開閉の両方が変わらないとき 0 回。
- P3-5: DPI の変更は書き込み中を出る、`Marking` を作り直す経路の `style_open` の扱い → §5 に明記。

### 第 3 回 (2026-12-17、同じセッション、第 3 版 922883ad4 に対して)

判定 ACCEPT。P1・P2 なし。帯に足す案・メニューだけの案のどちらも設計として採用できる、との判定。メニューだけの案では `style_open`・`ToolbarView` の拡張・`ToolbarHit`・`ToolbarOp` の追加を省き、`MarkStyle`・メニューの命令・保存・描画・消しゴムは共通。
P3 2 件 (`SetToolbar` の回数の試験の条件、開いた間の外枠の当たりの範囲) は文言として反映した。

### 第 4 回 (2026-12-17、同じセッション、第 4 版 b55c6d85a に対して)

判定 REJECT (§5A のみ。第 3 版までの書式・保存の ACCEPT は維持)。指摘はコードで確かめて正しく、第 5 版で §5A を書き直した:

- P1: Idle の帯・二重枠の判定が画像の外の点を外と見るので、外の帯へ動くと消える → ホバーの述語を「画像の中か外の帯の外枠の中」の 1 つにまとめ、候補の配置は表示の有無に依らず求める (§5A.4)。
- P2-2: z 順を外の条件に入れると、道具の押下の前面化で内 → 外に変わる → ほかの付箋を条件から外し、帯の窓を上に置く (§5A.1・§5A.2)。
- P2-3: 書き込み中を出ると帯を隠してから調査するので、帯の上で出ると帯が消える → 出る押下の点を Idle の観測として置く (§5A.4)。
- P2-4: メモ窓・ホバーだけの表示での並べ直し → 帯の窓だけを上に置き、付箋・メモの z 順を動かさない (§5A.2)。
- P2-5: 帯の窓の押下で付箋が有効化されない・内の帯がドロップの範囲を覆う → 受け付けた押下で `FocusItem`、内の帯は付箋の DComp のまま (§5A.2・§5A.3)。
- P3-6: 整数化・帯の窓の DPI・差分比較 → §5A.1・§5A.2・§5A.5。
- 構造の推奨「内は既存の DComp、外だけ別窓」を採った。

### 第 5 回 (2026-12-17、同じセッション、第 5 版 eb16318c9 に対して)

判定 ACCEPT_WITH_CHANGES。内は既存の DComp・外だけ別窓、ホバーの述語の統一、前面化で配置が変わらない、出る押下の観測の保持は妥当との判定。指摘はコードで確かめて正しく、第 6 版に反映した:

- P2-1: 帯の窓の離すを捨てると今の右クリック (DOWN で記録・UP でメニュー) が壊れる → 右の押下は今の右 DOWN の採用に合流、離すは全ボタン `PointerReleased` で渡す (§5A.3)。
- P2-2: `HWND_TOP` では topmost の解除で帯の窓が最前面に残り得る → owner を持たない独立の窓、解除時に `HWND_NOTOPMOST`、`FocusItem`・`restore_pair` でも置き直す (§5A.2)。
- P2-3: 外の帯が隣の付箋を覆いクリック等を遮る → 利用者の言葉「付箋の上にスペースがある場合」に合わせ、ほかの付箋と重なれば z 順に依らず内に置く (§5A.1)。利用者の判断に回す必要のない、退行を避ける側の選択として設計担当が決めた。
- P3-4: 帯の窓自身の `TrackMouseEvent` → §5A.2。
- P3-5: 配置・矩形だけの変更の `SetToolbar`、作業領域だけの変更 → §5A.1・§5A.5・§5A.8。

### 第 6 回 (2026-12-17、同じセッション、第 6 版 e3d1f11be に対して)

判定 ACCEPT_WITH_CHANGES。第 5 回の P2 3 件は解消、構造の再変更は不要との判定。残りの指摘 (未反映):

- P2-1: Windows の「ホイールをフォーカス先へ送る」設定では、外の帯の上のホイールが、帯の押下で有効化したフォーカス中の付箋に届き、画像の外の座標でも拡大縮小・不透明度の変更をする → 表示中の外の外枠の上のホイールは付箋側に届いても無効にする。
- P3-2: 解像度を変えない作業領域だけの変更 (`WM_SETTINGCHANGE` の作業領域) を、今は画面の再取得の入口が拾わない。
- P3-3: `SetToolbar` は再描画の予約だけなので、帯の窓を隠すのが描画まで遅れると、Esc の後の調査がまだある帯の窓を拾う → 外の帯の撤去は効果の適用時に即時。
- P3-4: 第 5 版以前の記述の残り (入力の一覧・重なりの表・発行 0 回の条件ほか)。

統括の指示 (「6 回目が ACCEPT にならなかったら止めて報告」、別の窓にしたことで直すたびに別の組み合わせが出ているため) により、ここで改訂を止めた。
外の帯の比較の材料 (別窓・付箋の窓を広げる・v6.4 では入れない) は統括へ報告した。

## 14. 実装記録

2026-12-17。§1〜§5・§6 以降の第 3 版の範囲を実装。§5A は実装していない。

### 前提の照合と実装

- 開始時は指定どおり `claude/objective-brahmagupta-6a3118` / `e204e3895`、差分なし。編集はこの worktree のみ。
- `Mark`、名指しで鍵を読む JSON、固定の赤・幅 3、文字の配置時の倍率換算、`Gesture::Marking` の再構築 (確定・release_pointer・capture_lost)、DPI 変更の取消をコードで確認した。設計と異なる前提は見つからなかった。
- `ToolbarView` 全体の比較による `SetToolbar`、帯の左押下経路、メニューの子メニュー、文字の既存モーダルと確定経路、保存・複製経路も確認した。recording host は `item_host.rs` でなく `board_contract_tests.rs` に実装されているため、こちらを更新した (入口のファイル位置の補足、設計の変更なし)。
- 選択肢は `marks` の表に集約し、帯とメニューは同じ `apply_mark_style` を使う。メニュー命令は採用時の `can_edit()` とモーダルを確認し、帯は所有付箋の左押下・drag なしだけを受け付ける。範囲外の番号は無視する。
- これから置く値は `BoardState.mark_style`、開閉は `Gesture::Marking.style_open` が持つ。文字の色・大きさは配置時に `TextMark` に写す。設定や DB に選択中の値を保存しない。
- JSON の版 1 / DB の版 3 を維持。欠落だけを legacy 定数へ読み替え、明示 null は拒否する。任意 RGB と範囲内の幅を保存・描画する。描画は可変色の brush 2 個 (本文と縁) を使い回す。
- 内側の帯の道具の位置を固定し、収まる場合だけ右に書き方ボタンを足す。開いた間は 226×54 全体を帯として扱う。値を選んでも閉じず、確定・capture 喪失は開閉を引き継ぐ。
- 消しゴムには描いた幅を渡し、可視判定と輪郭の許容を幅から求める。既定以外の書き込みの複製・再表示・見るだけは既存 driver 契約テストも拡張した。
- 実装上の設計逸脱なし。新しいキー・worker・再試行・回復処理なし。マニュアルとバックログは担当外として編集していない。

### 変更ファイル

- `src/ref_board/board_contract_tests.rs`
- `src/ref_board/board_input.rs`
- `src/ref_board/board_item_menu.rs`
- `src/ref_board/board_marks.rs`
- `src/ref_board/board_marks_contract_tests.rs`
- `src/ref_board/board_marks_tests.rs`
- `src/ref_board/board_state.rs`
- `src/ref_board/item_render.rs`
- `src/ref_board/marks.rs`
- `src/ref_board/memo.rs`
- `src/ref_board/notices.rs`
- `src/ref_board/render_plan.rs`
- `src/ref_board/store.rs`
- `src/ref_board/mark_styles_tests.rs`
- `docs/ref-board-mark-styles-1117-plan.md` (本節)
- `docs/ref-board-marks-1113-plan.md` (§3.1 / §10 の参照)

### 追加・修正したテストの完全名

以下は実行結果ではなく、共有 runner への引き継ぎ用一覧。型の拡張に伴う既存 fixture / match の更新も含む。
recording host の変更は `board_driver::contracts` 全体にも共通する。

- `ref_board::board_state::item_menu::tests::style_submenus_project_shared_options_checks_and_commands`
- `ref_board::board_driver::contracts::marks::text_mark_edit_uses_production_driver_commit_focus_outside_empty_and_cancel_paths`
- `ref_board::board_driver::contracts::marks::driver_moves_preview_without_saving_then_release_or_capture_loss_clears_it`
- `ref_board::board_driver::contracts::marks::pointer_toolbar_double_clicks_and_text_and_menu_entry_raise_once`
- `ref_board::board_driver::contracts::marks::marks_remain_in_view_only_and_roundtrip_hide_reload_and_duplicate`
- `ref_board::board_state::tests::marks::style_toolbar_values_toggle_and_capture_preserve_open_without_redundant_effects`
- `ref_board::board_state::tests::marks::style_toolbar_fixed_buttons_toggle_each_tool_and_closed_image_point_accepts_ink`
- `ref_board::board_state::tests::marks::text_style_double_clicks_stay_in_toolbar_and_click_captures_color_and_size`
- `ref_board::board_state::tests::marks::style_commands_reject_invalid_indices_stale_modes_and_active_sessions`
- `ref_board::board_state::tests::marks::styled_marks_and_session_values_survive_lifecycle_and_deletion_paths`
- `ref_board::board_state::tests::marks::toolbar_click_enters_switches_exits_and_background_never_starts_a_drag`
- `ref_board::board_state::tests::marks::mark_release_uses_up_position_without_move_and_commits_each_shape_once`
- `ref_board::board_state::tests::marks::four_pixel_release_without_move_is_drag_at_rounding_sensitive_origin`
- `ref_board::board_state::tests::marks::cropped_rotated_marks_use_the_same_rounded_window_map_for_press_and_release`
- `ref_board::board_state::tests::marks::text_exits_marking_into_memo_target_and_empty_invalid_limit_and_stop_are_rejected`
- `ref_board::board_state::tests::marks::mark_hit_checks_owner_tool_revision_and_deletes_only_the_returned_index`
- `ref_board::marks::review_tests::fractional_crop_full_and_outside_drags_and_oversized_click_never_invert_clamp`
- `ref_board::marks::review_tests::outside_endpoints_preserve_anchor_edges_for_rotations_and_flips`
- `ref_board::marks::review_tests::click_boundary_uses_physical_deltas_at_different_origins`
- `ref_board::marks::review_tests::integer_drag_ellipse_center_roundtrip_stays_outside_eraser_tolerance`
- `ref_board::marks::review_tests::enclosing_outline_contact_is_hidden_but_positive_clip_overlap_is_visible`
- `ref_board::marks::review_tests::hidden_new_outline_does_not_mask_visible_old_outline`
- `ref_board::marks::review_tests::thin_ellipse_distance_accepts_six_pixels_near_both_tips`
- `ref_board::marks::review_tests::noncircular_ellipse_clip_contact_uses_shared_physical_boundary_allowance`
- `ref_board::marks::review_tests::minor_axis_six_pixel_boundary_hits_in_both_orientations`
- `ref_board::marks::review_tests::eraser_box_inner_outer_and_small_boundaries_share_the_allowance`
- `ref_board::marks::tests::json_roundtrip_limits_and_invalid_values`
- `ref_board::marks::tests::click_axis_minimum_reverse_and_outside_drags_fit_crop`
- `ref_board::marks::tests::toolbar_shared_layout_reserves_grips_and_rejects_small_images`
- `ref_board::marks::tests::hit_uses_drawn_shapes_newest_first_clip_and_drawn_revision`
- `ref_board::memo::tests::text_mark_char_suppression_and_editor_dpi_leave_memo_and_ime_unchanged`
- `ref_board::memo::tests::text_mark_target_uses_single_line_limit_enter_and_transformed_anchor`
- `ref_board::render_plan::tests::styled_mark_ops_and_toolbar_samples_share_values_order_and_layout`
- `ref_board::render_plan::tests::marks_follow_cropped_source_and_draw_before_overlays_then_toolbar`
- `ref_board::store::tests::marks_migration_preserves_memo_and_dedicated_writes_survive_late_geometry_saves`
- `ref_board::store::tests::invalid_marks_reject_the_board_load_and_invalid_writes_leave_saved_marks`
- `ref_board::store::tests::legacy_v3_marks_load_and_styled_marks_save_reload_duplicate`
- `ref_board::marks::styles_tests::legacy_json_and_arbitrary_styles_roundtrip_keep_v1_keys`
- `ref_board::marks::styles_tests::present_null_malformed_and_out_of_range_styles_are_rejected`
- `ref_board::marks::styles_tests::halo_uses_luminance_for_presets_and_arbitrary_rgb`
- `ref_board::marks::styles_tests::toolbar_layout_keeps_tools_fixed_and_hits_whole_open_frame`
- `ref_board::marks::styles_tests::eraser_visibility_and_tolerance_use_each_outline_width`

### 検証と未確認の点

- `python scripts/check_ui_glyphs.py`: 成功 (危険な UI グリフ 0)。`git diff --check` で空白エラーなし。
- 利用者の指示に従い cargo・rustfmt は実行していない。ビルド・テスト実行・整形は設計担当の共有 runner で未確認。テストの成功を主張するものではない。
- Windows ネイティブの brush / DirectWrite の実描画、開いた帯の見た目・縁・DPI 別表示は未確認。製品バイナリの起動・外部ファイルの取得・コミット・ブランチ切り替えはしていない。
- Native の付箋描画なので、PNG の生成を行わず、共通の描画命令・順序・座標・値を headless テストに追加した。実描画の確認は設計担当へ引き継ぐ。

### 独立レビュー指摘の修正 (159c4bce1 に対して、2026-12-17)

- Astra P3-1: 帯の収まりと当たりを描画と同じ原点ゼロの物理クライアント座標で計算する。スクリーンの入力点は整数化した窓の左上を引いて変換し、`toolbar_at` は layout でなく `ToolbarHit` を返す。128 DPI・幅 343/344/345・原点 0/640/-640 の描画と当たりの一致、道具 4 つ、書き方の押下が文字入力にならない回帰を追加。
- Astra P3-2: 純粋テストと store の旧 JSON 読み込みで赤を `MarkColor(0xE5262E)`、幅を 3.0 と直接比較し、書き出した `c` / `w` も `#E5262E` / 3 と検査する。
- Astra P3-3: clip の外 3 px に右端がある丸・四角で、幅 2/3 は不可視・消去不可、幅 5 は可視・消去可能を検査する。recording host に実際に幅 5 が渡り消去できる契約テストも追加。
- agy P3 (選択表示): 開いている書き方ボタンへ `Selected` を出す。§5 に指定の 1 文を追記し、開閉とプリセットの色・線幅・文字サイズの選択背景の回帰を追加。
- agy P3 (RGB 範囲): `MarkColor(0x1000000)` の丸・四角・文字を、それぞれ `valid` と `to_json` が拒否する回帰を追加。
- 追加テスト: `ref_board::board_state::tests::marks::toolbar_render_and_screen_input_agree_at_128_dpi_fit_boundary`、`ref_board::marks::styles_tests::width_five_halo_is_visible_and_erasable_three_pixels_outside_clip`、`ref_board::board_driver::contracts::marks::eraser_removes_width_five_mark_through_recording_host`、`ref_board::render_plan::tests::open_style_button_and_preset_choices_have_selected_backgrounds`、`ref_board::marks::styles_tests::colors_above_rgb_range_reject_all_mark_variants`。既存の `ref_board::marks::styles_tests::legacy_json_and_arbitrary_styles_roundtrip_keep_v1_keys` と `ref_board::store::tests::legacy_v3_marks_load_and_styled_marks_save_reload_duplicate` を強化。
- 変更は `src/ref_board/` の `board_marks.rs`・`board_input.rs`・`board_marks_tests.rs`・`render_plan.rs`・`mark_styles_tests.rs`・`store.rs`・`board_marks_contract_tests.rs` と本書 §5 の指定文・§14 のみ。cargo・ビルド・テスト・rustfmt・コミットは実行していない。追加した試験の成否と実描画は未確認。

## 15. サブ PC の実機確認 (2026-12-19)

- 観測者: **サブ PC の Claude** (写真とその拡大、2026-12-19 01:07〜01:33 JST、画面 1920×1200、DPI 96)。ビルドは master cf91a20cd の dev-runtime (core の SHA-256 `8F1F3B22…E984`)。依頼文と結果は `C:\home\mimageviewer-subpc\v640o\1117\` (`brief-subpc-1117.md`・`results\report-1117.md`・写真・ログ・`ref_board.db`)。
- 素材は設計担当が作った合成の PNG 3 枚 (明るい灰色 `#EDEDED`・暗い紺 `#1E2630` の 1000×700 と、灰色の 240×180。方眼と英字のラベルだけ)。
- 結果 (報告から): 25 手順中 20 行が一致。次は期待どおりと報告された: 書き方のボタンの出方と閉じ方 (値を選んでも開いたまま・道具の切り替え・再押下・Esc で閉じる)、線の太さと文字の大きさが別の値、付箋を替えても書き方が続く、右クリックの「書き込み」の印、最後の書き込みを消すと最後の 1 つだけが消えて書き方は変わらない、消しゴムと小さな付箋で「書き方」が出ない、小さな付箋でも右クリックから色を選べる、終了と再起動で書き込みが残り書き方は 赤・ふつう・中 に戻る、複製で書き込みが写る。黄・白の暗い縁は明るい地の上で見えた (10・11)。ログに `[RefBoard]` のエラーは無い。
- **保存された値** (設計担当が `results\ref_board.db` を読み取り専用で開いて読んだ。`user_version` 3、JSON は `"v":1`): 明るい付箋は 赤の丸 `w` 3 (手順 4)・黄の四角 `w` 2 (10)・白の四角 `w` 3 (11)・緑の文字「ABC」`s` 43.75 (12)・赤の丸 `w` 3 (17) の 5 つ。7 の青い太い丸は 18 の消しゴムで消えて無い。暗い付箋は黒の文字「xyz」`s` 21.875 (13) だけで、14 の黄の丸は 15 の「最後の書き込みを消す」で消えて無い。小さな付箋は緑の丸 `w` 3 (20)。複製 (24) は元と同じ 5 つ。文字の `s` は、置いたときの付箋の表示倍率 0.5486 で 24 ÷ 0.5486 = 43.75 (大)・12 ÷ 0.5486 = 21.875 (小) となり、選んだ大きさと合う。色はすべて `c` に、丸・四角の太さはすべて `w` に書かれている。どれも手順どおり。
- **縁の色を写真で判断できなかった 5 行** (4・7・12・17 は明るい地の上の白い縁、14 は暗い地の上の暗い縁): 縁は保存せず、描くときに書き込みの色から `marks::halo_for` で決める (§2)。保存された色は上のとおり手順どおり (赤・青・緑は白い縁、黄は暗い縁になる色)。`halo_for` の 6 色の結果はテスト `ref_board::marks::styles_tests::halo_uses_luminance_for_presets_and_arbitrary_rgb` で固定してある。写真の画素も見た (設計担当、縮小された写真なので参考): 7 では青い線の脇に地 (237) より明るい画素があり、14 では黄の線の脇に地より暗い画素があって、それぞれ白い縁・暗い縁と矛盾しない。ただし縁そのものを見た人はいないので、この 5 行の縁の色は**未確認**のままとする。見分けられなかったのは、地の色を縁の色に近く選んだ素材の問題 (白い縁と `#EDEDED`、暗い縁 `#1A1A1A` と `#1E2630`)。確かめ直すなら、中間の灰色の地で撮る。
- 確かめていないこと: v6.3 へ戻したときに色付きのボードが開けること (§3。読み込みの形はテスト `ref_board::store::tests::legacy_v3_marks_load_and_styled_marks_save_reload_duplicate` と同じ鍵の読み方による判断だけ)、DPI 96 以外での見た目。
- **期待にない事として報告された 2 件** (どちらも §1.1117 で生じたものではない。コードで判断):
  - 文字の入力欄の右端が付箋の外へはみ出す (12): 入力欄の位置と幅は §1.1113 の設計 (§4 の 3 つの違いの 1 つ「押した点の右下、幅は画面で 200 論理 px を作業領域に収める」) のとおりで、付箋の幅には合わせない。`memo::editor_image` の幅 `200 × dpi / 96` は v6.3.0 と master で同じで、§1.1117 は `Target::TextMark` に色を足しただけ (v6.3.0 からの memo.rs の差分はこの 1 行とテストだけ)。
  - 複製が元のすぐ右下に重なって出る (24): `store.rs` の複製は v6.3.0 から元の位置に 24 論理 px (DPI 換算) ずつ右下へずらして置く。§1.1117 では変えていない。
