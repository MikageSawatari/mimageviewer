# 指示書: 付箋の切り抜きドラッグ中のちらつき (§1.975)

設計担当: ClaudeCode Opus 5.5 / high。実装: Codex gpt-6.1-sol / high。独立レビュー: 別の Sol / xhigh。
§7 は設計レビューの後に設計担当が書く。**実装は §7 を優先する**。

## 1. 観測

利用者の報告 (試用版 eed75c30b、2026-12-05 夜、統括経由):
「cropでドラッグする際、中身がちらつきます」。

- 修正の依頼は利用者から。
- Ctrl+端ドラッグと C の切り抜き編集のどちらで起きたかは、まだ聞いていない。
- 通常の大きさ変更 (Ctrl なし) でちらつくかも、まだ聞いていない。
- エージェント自身の観測はない。

## 2. 原因 (設計担当のコード確認。実行時の観測ではない)

### 2.1 1 回の Move で 2 回描いて 2 回 commit し、途中の 1 回が「新しい切り抜きを古い窓の大きさへ引き伸ばした絵」になっている (確定)

Ctrl+端ドラッグの Move (`board_input.rs` の `Gesture::Resizing(drag, ResizeKind::Crop { .. })`) は、次の順で effect を出す。

1. `Effect::ApplyView { crop: 新 }`
2. `Command::DragTo(window: 新)` → `Effect::SetWindow`

`Driver::execute` は effect を 1 つずつ host へ渡し、`NativeItemHost::effect_with` → `ItemWindowModel::effect` → `run` で、その場で native 操作を行う。

- `ApplyView` → `WindowOp::Redraw`
  → `draw`: 窓はまだ**古い大きさ**、view は**新しい切り抜き**。
  `render_plan` は切り抜き範囲を surface 全体へ写すので、新しい切り抜きが古い窓の大きさへ引き伸ばされる。
  → `EndDraw` → **`Commit` 1 回目**
- `SetWindow` → `WindowOp::SetWindow` (SetWindowPos) → `WindowOp::Redraw`
  → `draw`: 新しい大きさなので `new_surface` で surface を作り直し → **`Commit` 2 回目**

1 回目と 2 回目の間には、SetWindowPos と surface の作り直しが挟まる。
その間に DWM の合成フレームが来ると、1 回目の歪んだ絵が見える。
C の切り抜き編集のドラッグ (`CropTo` → `PreviewCrop` → `Redraw` だけで、窓は変えない) にはこの形がない。

同じ形 (1 つの論理変更を複数の effect に分け、effect ごとに描いて commit する) は、ほかにもある:

| 入口 | 順序 | 途中の絵 |
| --- | --- | --- |
| `Command::BeginCrop` (C 編集の開始) | `BeginCropPreview` → Redraw (古い窓に画像全体の preview) → `SetWindow` → Redraw | 画像全体が切り抜きの窓へ縮む |
| `Command::ConfirmCrop` (C 編集の確定) | `SetWindow` → Redraw (新しい窓に preview のまま) → `EndCropPreview` → Redraw | preview が新しい窓へ縮む |
| C 編集の取消 (`cancel_gesture`) | `EndCropPreview` → Redraw (editor の窓に元の view) → `SetWindow` → Redraw | 元の切り抜きが editor の大きさへ伸びる |
| Ctrl 切り抜きの取消 / capture 喪失 (`restore_drag` with crop) | `ApplyView` → Redraw → `SetWindow` → Redraw | 同上 |
| `Command::SetView` (回転・反転で窓の形が変わる) | `SetWindow` → Redraw (古い view を新しい形へ) → `ApplyView` → Redraw | 90 度回転で縦横が引き伸ばされる |

### 2.2 窓の位置・大きさの変更と DComp の中身の更新が、DWM 上で同じフレームに揃う保証はない (未確認・残る可能性)

SetWindowPos は win32k → DWM の経路で、DComp の commit は別の経路で DWM に届く。
新しい大きさの中身は、surface の作り直しと描画を終えてから届く。
そのため 2.1 を直した後も、窓の形が変わる操作では 1 フレームずれる可能性がある。
特に左辺・上辺で原点が動く場合、ずれた 1 フレームでは画像が動いて見える。
通常の大きさ変更 (Ctrl なし) も、窓の形を変える操作なので同じ条件にある。
ただし利用者からの報告はない (聞いていない)。

## 3. 方針

### 3.1 描画を「1 回の処理の束につき、付箋 1 枚 1 回」にする (2.1 の構造修正)

host の `WindowOp::Redraw` をその場で描かず、**dirty な付箋の集合**に入れる。
Driver の 1 回の処理の束の終わりに 1 回だけ描いて commit する。
束の終わりとは、`drive` の loop がキューを空にして抜ける時点。
同期で戻る DPI の結果など、`effect_results` も処理し終えた後である。

- `SetWindow`・`Style`・`Position` などの窓の操作は、今までどおりその場で行う。
  描画だけを束の最後へ回すので、描画は必ず最終の窓の大きさ・最終の view / preview で行われる。
- 2.1 の表のすべての入口が、同じ仕組みで 1 回の描画になる。
  入口ごとの並べ替えや、効果を合成する専用の effect は作らない (1 つの確定時点に揃える)。
- `Create` の直後の描画、素材の準備完了 (`material`)、`refresh_windows` など、Driver の外から host の ops を走らせる経路も列挙する。
  どの経路も、dirty を描く時点 (flush) を必ず通すようにする。
  flush を通らない経路が残ると、描き忘れになる。
- Move が続けてキューに溜まっていれば、途中の Move は描かれず、最後の状態だけを描く。
- 描画の失敗の扱い (`record` → HostFailure) は今と同じ。

### 3.2 surface を毎 Move 作り直さない (2.2 のずれを小さくする。採否は設計レビューで決める)

今は大きさが変わるたびに `new_surface` で DComp surface を作り直している。
`IDCompositionVirtualSurface::Resize` を使うか、余裕を持った大きさの surface を使い、必要な範囲だけ描く案がある。
作り直しを減らすと、中身が新しい窓の大きさに追いつくまでの時間が短くなる。
ただし DWM 上の同期を保証するものではない。

### 3.3 採らない案: ドラッグ中は窓を固定し、中身の見せる範囲だけ変える (統括の案)

押した時に窓を「画像全体 (同じ倍率)」へ 1 回広げ、ドラッグ中は窓を固定して DComp の中の見せる範囲だけを変え、離した時に 1 回だけ窓を切り抜きに合わせる案。
2.2 のずれは、押す・離すの 2 回に減る。
ただし設計担当は、今は採らない。理由:

- 倍率を保ったまま画像全体へ広げると、拡大した付箋では窓が画面や surface の上限 (`maximum_bitmap_size`) を超える。
  画面で切ると、別の画面へ広げたときに見えない範囲が出る。
  広げた窓が別の画面にまたがると、DPI の変更がドラッグ中に起きる。
- 押す・離すの 2 回には、2.2 と同じ 1 フレームのずれが残る。
  窓の原点が大きく動く (切り抜きの位置 → 画像全体の位置) ので、1 回のずれは今の 1 Move のずれより大きく見えうる。
- ドラッグ中は「窓の形 = 画像の形」(§7 の前提) が崩れる。
  hover 枠・ヒント・hit test・メモを付箋の下に同じ幅で出す将来案と、ドラッグ中だけ別の規則が要る。
  状態の組み合わせが増える。

3.1 (と、採れば 3.2) の後に利用者の実機で確かめ、Ctrl 切り抜きの左辺・上辺でまだ目立つ場合に限って、改めて検討する。
その場合は利用者への質問を 1 つに絞る。「Ctrl なしの左辺・上辺の大きさ変更でもちらつくか」で、2.2 が見えているかを切り分ける。

## 4. テスト

- host の model / recording テストで:
  - Ctrl 切り抜きの 1 回の Move の後、Redraw は 1 回、窓の操作の後に、最終の大きさ・最終の crop で描かれる。
  - 2.1 の表の各入口 (BeginCrop・ConfirmCrop・C 編集の取消・Ctrl 切り抜きの取消・SetView の 90 度回転) でも、描画は 1 回、最終の状態で行われる。
  - 複数の Move をまとめて処理した場合も、描画は 1 回。
  - Driver の外の経路 (素材の準備完了・Create・refresh_windows) でも、描き忘れがない。
  - 同期の DPI の結果で窓がさらに変わった場合も、描画は最終の窓の大きさで 1 回。
- 実際の DWM 上の見え方は、自動テストにしない (利用者の実機確認)。

## 5. 実装担当への制約

- cargo は `cargo fmt` (引数なし) だけ。コミットしない。
- テストで使う型・関数が private でないか、名前が変わっていないか、cfg の条件、Win32 定数の import を grep で確かめる。
- 遅延・再試行・追加の再描画・`DwmFlush` で待つだけ、などの症状パッチは入れない。
- 指示の前提がコードと食い違えば、実装せずに報告する。
- 最終回答: 変更ファイル、§7 の各項目への対応、追加テスト名、nextest の filter、計画書の更新箇所 (§14.16 を新しく足す)。

## 6. 範囲外

- 3.3 の「ドラッグ中は窓を固定する」案。
- 「画面の一部を取り込んで付箋にする」「付箋のメモ」(統括が仕様を詰めてから別に送る)。

## 7. 設計レビュー後の確定事項

Sol の設計レビュー (2026-12-05、xhigh) は ACCEPT WITH CHANGES (P2 3 件、P3 1 件)。設計担当がコードで確かめ、全部採用した。
Sol は §2.1 の経路を確認した (試用版 eed75c30b と HEAD で同じ)。
不整合な中間描画があることは確定しているが、利用者の報告との因果関係は未確認。
**§3・§4 と食い違う箇所は、ここを優先する。**

1. **dirty の所有者は host の描画側 1 つ。**
   - 持つのは ItemId だけ。flush の時点で、最新の view / preview / border と、適用済みの物理寸法を読む。
   - CloseItem・CloseAllItems・ResetRenderer では、対応する dirty を描かずに捨てる。
   - 実際の型名は `WindowModel`。
2. **描画を確定する点は 3 つ。**
   1. 通常のキューを空にしたとき
   2. **メニューに入る直前** (P2: gesture の取消の描画を dirty に回したまま TrackPopupMenu に入ると、外側の drive が終わらず、メニューの間ずっと取消前の絵が残る)
   3. **初回の Show の直前** (P2: 今は Create の中で初期描画を終えてから Show している。描画を後に回すと、描いていない窓を先に出す)

   「drive 1 回につき 1 回」ではなく、「**描画を確定する点ごとに 1 回**」と定義する。
   Show / Position / topmost の再適用の既存の順序は変えない。
   WM_PAINT やタイマーで flush を足さない。
   メニューの中で再入した drive も flush できる形を保つ。外側の drive の終わりだけを待つ depth / driving フラグは足さない。
3. **通常の flush は共通の executor を通す** (P2: `executing`、HostFailure の回収、effect_results の先行処理は `execute` にある。drive の末尾で host を直接 flush すると、この仕組みから外れる)。
   - 専用の Action などで共通の executor を通す。engine の借用を外し、`executing = true` で描く。
   - 同期の結果 (DPI) と HostFailure を回収する。結果が新しい dirty を作ったら処理を続け、安定してから戻る。
   - stop / panic / cleanup では、残った dirty を無理に描かずに捨てる。
   - 既存の作り直しの経路のほかに、再試行は足さない。
   - WndProc から engine / host を借り直さない契約は保つ。
4. **描画と Commit を分ける。**
   各 dirty の付箋を 1 回ずつ描き、全部の surface の EndDraw が済んでから、共有の DComp device へ 1 回だけ Commit する。
   同じ device の保留中の変更は 1 つのトランザクションになるので、境界をここにそろえる。
5. **変えないもの**: surface の方式・gesture・座標・capture・保存の規則。
   Win32 の rect と DComp の同時反映までは保証しない (§2.2 は残り得る)。
6. **§3.2 (surface を作り直さない) は今回は見送る。**
   まず確定している中間描画を除き、既存の perf で surface の作成時間と見え方を確かめてから判断する。
7. **§3.3 は採らない (確定)。** 主な理由は、一時的に画像全体の大きさの HWND を使うと、hit test・DPI・表示の形の規則が増え、押す・離すのずれも残ること。
   surface の上限は理由にしない (`SurfacePlan` が描画面を上限へ縮めている)。
8. **§2.1 の表に足す入口** (P3): `ResetCrop`、`ResetActualSize`、DPI による C 編集の取消。
   SetBorder と画像の更新が同じ束で重なる場合も、まとめる対象。
   `material` は Driver の Action / `sync_materials` を通って実行される。
   `refresh_windows` は rect と画面を問い合わせるだけで、host の描画 ops は実行しない。
   Driver の外で host を直接操作するのは cleanup の CloseAllItems だけで、ここでは描かずに捨てる。
9. **テストは本番の Driver と、共有の描画をまとめる処理を通す。**
   effect の列だけでなく、flush のときの実際の描画の snapshot と、Commit の順序を記録して検査する。
   - §2.1 の表の各入口 (8 で足した入口を含む)
   - メニューの開始時点で、取消後の絵になっている
   - 初回の描画 → Show の順
   - material の完了
   - 複数の Move
   - 同期の DPI
   - flush 中の再入
   - 描画の失敗の既存経路
   - dirty の後の Close / stop

   即時描画に戻すと、途中の snapshot か描画回数で落ちる構成にする。
