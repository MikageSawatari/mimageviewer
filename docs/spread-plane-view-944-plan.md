# 見開きを 1 枚の板にして魚眼・傾けで扱う (§1.944) — 設計書

- 対象: backlog §1.944 (5ch >>934)。見開きの 2 ページ表示を、平面画像の魚眼ズーム・3D 傾け (§1.917・§1.819、
  正本 [fisheye-plane-view-plan.md](fisheye-plane-view-plan.md)) で扱えるようにする。AI 深度の 3D 写真の見開き対応は対象外。
- ブランチ / worktree: `spread-plane-944` / `G:\home\mimageviewer-spread944` (基点 master `fa7b27413`)。
- 役割 (AGENTS.md): 設計・作業指示・検収 = ClaudeCode Opus 5.5 / high、実装 = Codex GPT-6.1 Sol / high、
  独立レビュー = 実装者とは別の GPT-6.1 Sol / xhigh。
- 状態: **設計の初版 (独立設計レビュー前)**。実装・実機確認は未着手。
- 観測の出どころ: この文書の「今の作り」はコードの読み取りだけによる (master `fa7b27413`)。製品の起動・計測はしていない。

## 0. 利用者の決定

| 論点 | 決定 |
| --- | --- |
| 方式 (利用者の提案、2026-11-30 の返信と統括の依頼) | 操作を始めるとき、見開き全体を **GPU 上で 1 枚のテクスチャに合成**し、既存の回転・魚眼の描画へ渡す。縦横比を保って **長辺 8192px 以内**、デバイスの上限も守る。小さい画像を上限まで拡大しない。画面に見えている範囲のキャプチャではなく見開き全体を素材にする。元画像と通常の見開き表示の品質は変えない。準備できるまでは通常の見開きを表示する |
| §12 の 4 点 | **未決 (統括経由で利用者へ確認する)**。実装担当への指示は、決定を受けてから出す |

## 1. 範囲

含める:

- 見開き (`SpreadPair::Double`) の静止画 2 ページの全画面表示での、Ctrl+Shift+ホイールの魚眼・Shift+左ドラッグのレンズ移動・
  Ctrl+Shift+左ドラッグの傾け・`FsFisheyeIn/Out`・`FsPlaneTiltReset`・魚眼中の Ctrl+S / 画像のコピー / Ctrl+E。
  MainWindow (一覧の中の閲覧)・Fullscreen・F12 の窓・独立窓のどれでも、その viewer context の中で使える (単ページと同じ)。
- 末尾に添えた表紙 (`FrontCoverSupplement`) を含む見開き。2D が `Double` として描いているので、そのまま板に含める。
- (§12 の決定 1 が A の場合) 白紙の相方を持つ単ページ (`SingletonSpreadPlacement::LeftWhite / RightWhite`)。

含めない (理由):

| 項目 | 理由 |
| --- | --- |
| 連結読み・横長 1 枚の左右分割 (slice) の 2 枚組 | 連結は表示単位が可変。slice は今の単ページの魚眼で扱えている |
| 片側が動画・音声・アニメーション | 単ページと同じく弾く (毎フレームの合成し直しになる) |
| Z の全画面ズーム中・ページの寸法が未確定の見開き | 2D も特別な配置 (Z の gap 拡大・左右等分の仮配置) を使い、板の幾何が決まらない。入口で弾くか、2D で描く (§4) |
| 3D 写真 (深度) の見開き | 別機能。§1.944 の約束の外 |

## 2. 今の作り (コード確認、master `fa7b27413`)

単ページの魚眼 (§1.917) の作りは正本の §3〜§6・§16〜§19 と [表示パイプライン](display-pipeline.md) の PlaneView 節にある。ここでは見開きに関わる事実だけを書く。

- **入口**: `App::plane_view_entry_allowed` (src/app/plane_view.rs:271) が `resolve_visible_spread_pair(idx)` の `Double` を
  `PlaneViewEntryBlock::Spread` で弾く (同 288)。
- **見開きの組**: `SpreadPair::Double { left, right }` (ui_fullscreen.rs:12240) は **画面の左右順**の idx だけを持つ。
  役割 (`Navigation` / `FrontCoverSupplement`) は `SpreadDisplayComposition` (18126) にある。
  `resolve_visible_spread_pair` (35165) は直前に描いた `fullscreen_page_layout.spread_pair()` を優先する。
- **見開きの描画**: `draw_fs_spread_with_placement` (55433〜56659)。ページごとに素材を独立に選び
  (`resolve_fs_processed_material` 13952 → `fullscreen_paint_payload_for_page`、片側はサムネイルの代役もあり 56672)、
  ページごとに resampler (Lanczos 等) を通して (`prepare_fs_spread_page` 56921)、egui のメッシュで描く (`paint_flat_page_at_crop_phase`)。
- **見開きの幾何**: 表示単位から 1 つの `fit_scale` (`resolve_paged_auto_fit` 10834、ページ間隔ぶんを画面幅から引く) を決め、
  `fit_scale × fs_zoom` と `fs_pan` を **表示単位全体**に掛ける (`resolve_layout` 55883 → `layout_spread_page_rects` 11341)。
  そこからページごとに `DisplayedImageTransform` を作る (`spread_page_transform`、canonical_demand.rs:208)。
  - 高さ揃え: 原寸 (Original) 以外のフィットでは低いページを高いページの高さへ揃える (`spread_should_match_page_heights` 10859)。
  - 90 度回転はページごと。表示トリム・内容の外枠 (content bbox) は回転していないページにだけ効き、
    「見える範囲を中央に置き、ページ全体の矩形はその背後」に置く。
  - **ページ間隔** `spread_page_gap_px` (上限 200) は物理画素へ丸めた **画面上の一定の幅** (55792)。
    Z の全画面ズームの確定中だけは倍率に比例させる (55876、合成した確定表示と一致させるため)。
  - `align_spread_pages_for_gap` (11158) が内側の辺を物理画素へ寄せ、間隔をちょうどにする。
  - **自由回転は見開きに効かない**: ページの変換は `free_rotation_rad: 0` (56768)、Ctrl+ドラッグの回転も見開きでは無効 (45023)。
  - パンの制限は両ページの変換から (`draw_pan_correction`、pan_bounds.rs:15)。
  - 寸法が片側でも不明なら、画面を左右に等分する仮配置で描き `fullscreen_page_layout` を消す (56539)。
- **記録**: `fullscreen_page_layout` は `Spread` の種類でページごとの変換と間隔を持つ (`push_spread_occurrence`)。
  単ページの魚眼が覆う計算に使う `PlaneCoverRecord` (displayed_image_transform.rs:1176) は単ページの公開 (`publish_single`) だけが置く。
- **片側だけ読み込み済み**: ページ送りの待ちの間は前の表示単位を描く (全ページがそろうまで `Awaiting`)。
  待ちの外で片側の素材が無いときは、その側に「読込中...」を描き、もう片側だけを出す (56521)。
- **白紙の相方**: `SpreadPair::Single` のまま `SingletonSpread` の配置で描き、白い矩形を `rect_filled` で塗る。
  **単ページの魚眼の分岐はこの白紙を描かない** (ui_fullscreen.rs:49515 の PlaneView 分岐は return し、白紙は else 側 49641 だけで描く)。
  したがって今は、白紙の相方を持つページで魚眼に入ると白紙が消える (コードから。画面での確認はしていない)。
- **出力の見開き**: Ctrl+S・Ctrl+E・編集後のコピーは、ページごとの画素を worker で CPU 合成する
  (`capture::combine_spread_rgba` 659 など。間隔なし・高さ揃えなし)。画面と同じ GPU の合成は無い。
- **GPU の合成の道具**: `gpu_color_copy::ColorMipCopier` (src/gpu_color_copy.rs) は「元全体 → 先全体」の blit と mip 生成だけで、
  先の部分範囲・UV の窓は持たない。`PlaneRendererCache::copy` は同じ大きさの写しを作る。

## 3. 方式 — 「表示単位の板」

見開きの 2 ページ (と間隔) を 1 枚の **板** とみなす。板は軸に平行な長方形で、自由回転は 0 (見開きの今の規則のまま)。
板の上に、ページごとの **見える範囲** (support) が長方形で並ぶ。板の色は 1 枚の合成テクスチャ (以下 **合成面**) に持つ。

魚眼・傾けの shader (`PLANE_SHADER`) は、今は「画面の点 → 2D の逆写像 (paint 矩形・90 度回転・crop・coverage) → 素材の UV」をたどる。
板では 2D の逆写像を「画面の点 → 板の UV」の恒等に近い写像に置き換え、90 度回転・トリム・coverage は**合成のときに**焼き込む。
これで shader の魚眼・傾けの式 (§5.1・§18.2) と、余白なし・覆う・固定の計算 (§16・§17・§19) を、ほぼそのまま板に使える。

### 3.1 板の幾何 (`PlaneBoardGeometry`)

板の単位は **板の高さを 1** とする正規化の座標 (板の幅 = 縦横比)。値は純粋な不変の値とする。

```rust
/// 2D の見開きの 1 回の描画から作る、倍率・pan に依らない板の形。
pub(crate) struct PlaneBoardGeometry {
    /// 板の外枠 (高さ 1)。左右のページの見える範囲と間隔をちょうど含む。
    size: Vec2,
    /// 画面の左から順。白紙の相方 (§12 の決定 1) は Slot::White。
    slots: ArrayVec<PlaneBoardSlot, 2>,
}
pub(crate) struct PlaneBoardSlot {
    kind: PlaneBoardSlotKind,          // Page { occurrence } | White
    /// 板の上のこのページの全体の矩形 (90 度回転後、トリム前。トリムの外は板の外へはみ出してよい)。
    full: Rect,
    /// 板の上の見える範囲 (トリム・content bbox・素材の coverage ∩ sampler_roi の交わり)。shader の有効範囲。
    support: Rect,
    /// ページの写像: 板の点 → in_uv (full の中の 0..1) → 90 度回転 → crop → source UV。
    rotation: Rotation, crop: Rect,
}
```

- **作り方**: 2D の見開きの描画が、その pass に実際に解決した **ページごとの変換** (`DisplayedImageTransform`) と素材の記述から作る。
  2D の各ページの `paint_rect`・`full_image_rect`・`uv_rect`・回転と、素材の coverage / sampler_roi を、
  板の外枠の左上を原点・板の高さで割った座標へ写す。新しい配置の式を書かない (2D の resolver の出力を写すだけ)。
- **ページ間隔**: 板の上の間隔は、その描画の物理画素の間隔を、その描画の板の高さ (物理画素) で割った**比**として入る。
  魚眼の間は板の一部として倍率とともに拡大・縮小する (§12 の決定 2 が A の場合)。入った瞬間は 2D と同じ幅に見える。
- 原寸 (Original) で高さが違うページは、板の外枠を両ページの外接矩形とし、空いた所は `support` の外 (背景が見える)。
- 白紙の相方 (決定 1 が A): 2D の `white_companion_rect` と同じ矩形を `Slot::White` の `full = support` として持つ。

### 3.2 板の配置 (倍率と pan から画面の矩形へ)

板の画面上の矩形は、2D の見開きの配置の式 (`resolve_layout` 55883 の `center = image_rect.center() + pan − content_center_offset × scale`、
`scale = fit_scale × zoom`) を、**間隔を板の比で持つ形**にして解く。

- `fit_scale` と `content_center_offset` は今の pass の 2D の入力 (canvas・`pixels_per_point`・フィットの設定と制限・間隔の設定) から 2D と同じ関数で求める。
  魚眼専用の fit を作らない。
- 板の画面上の大きさは `scale × (板の幅・高さ)`。間隔の比が板に入っているので、`zoom` と `pan` に対して **板は剛体の拡大と平行移動**になる。
  したがって、単ページの「連続の配置」(`RectPixelFit::Proportional`) と同じく、覆う計算の「レンズの中心の下の板の点を固定する pan」が閉じた式で決まる。
- 物理画素への寄せ (`align_spread_pages_for_gap`) は板では行わない。入った瞬間の差は 1 物理画素未満 (§9 の既知の差)。
- 純粋な関数 `resolve_plane_board_placement(board, pass_inputs, zoom, pan) -> PlaneBoardTransform` を 1 つ作り、描画・覆う計算・予測・実適用が同じものを呼ぶ。

`PlaneBoardTransform` は板の画面上の矩形と、それを `DisplayedImageTransform` と同じ口 (`screen_to_source_normalized` /
`source_normalized_to_screen` / `paint_quad`) で扱える最小の値。単ページの計算 (`plane_effective_quad`・`PlaneCoverInput::cover` など) は、
「単ページの変換」と「板の変換」の 2 通りを持つ 1 つの型 (enum) で受け取り、関数を 2 本に分けない。

### 3.3 有効四角形 `Q` (余白なし・覆う計算)

- 単ページの `Q` は「描く素材の paint 四角形 ∩ coverage ∩ material_source」(§16.2)。板の `Q` は
  **「両スロットの `support` の縦の共通範囲 × 左のスロットの左端から右のスロットの右端まで」** の長方形とする。
- 間隔 (背) は `Q` の中にあるが、2D でも常に見えている帯なので「余白」とは扱わない。高さ揃えのある通常のフィットでは、間隔以外に空きは無い。
- 原寸で高さが違うときは、縦の共通範囲だけを `Q` にするので、`Auto` の余白なしは空いた角を画面に入れない。
- 16 個の不等式・80° の上限・覆う 2 段・固定 (`Locked`)・傾けの規則は `Q` を差し替えるだけで、式は変えない。

## 4. 状態と入口

### 4.1 表示単位の identity

`PlaneViewAnchor` に表示単位の identity を足す。

```rust
pub(crate) struct PlaneViewAnchor {
    fs_idx, item, items_generation, slice,     // 今のまま
    unit: PlaneUnitIdentity,
}
pub(crate) enum PlaneUnitIdentity {
    Single,
    /// 画面の左右順の idx・item identity・役割。白紙の相方は White。
    Board([PlaneSlotIdentity; 2]),
}
```

- 照合 (`plane_view_may_continue` の 2 か所、ホイールの実適用ループの segment 間) は今のまま anchor の一致で行う。
  ページ送り・単ページ ↔ 見開きの切り替え・ずらし・表紙の扱いの変更・左右の入れ替わりで anchor が変わり、PlaneView は終わる (単ページと同じ寿命)。
- 「今の anchor」を作る関数は、2D がその pass に使う表示単位 (`resolve_visible_spread_pair` と `SpreadDisplayComposition`) から 1 か所で作る。

### 4.2 入口条件

`plane_view_entry_allowed` の `Spread` の拒否を外し、**表示単位の全ページ**に今の単ページの条件 (静止画・アニメーションでない) を課す。
それ以外の条件 (連結読み・GPU・編集系・表示トリムの編集・補正パネル・分析・比較・Z・紙めくり・3D / 360) は今のまま。

- 片側が動画・音声: `NotImage`。片側がアニメーション: `Animation`。理由の文言は「見開きの片側が…」と分かる形にする (実装担当が既存の文言に合わせて決め、§13 に書く)。
- Z の全画面ズームは今も `ZoomMode` で弾く (板の配置は Z の gap 拡大を扱わない)。
- 寸法が不明 (2D が左右等分の仮配置で描いた) 見開きは、板の記録 (§4.3) が作られないので、ホイールの量はその frame で使わない (今の「記録が無い」と同じ扱い)。

### 4.3 板の記録 (覆う計算・入場の入力)

単ページの `PlaneCoverRecord` と同じく、2D・魚眼どちらで描いた frame でも、見開きの公開時に **板の記録**を `fullscreen_page_layout` に置く。

- 中身: anchor (表示単位を含む)、`PlaneBoardGeometry`、**その描画の間隔の比** (2D で描いた frame は実測、魚眼で描いた frame は状態の固定値)。
- ホイールの予測より前に、記録と今の pass の条件から `PlaneCoverInput` (板の版) を確定し、`FsWheelFrameProposal` に持たせる (単ページと同じ経路)。
  記録が無ければその frame の Ctrl+Shift の量を使わない (§16.3 と同じ)。

### 4.4 状態

- `PlaneViewState` に **板の間隔の比** `board_gap_ratio: Option<f32>` を足す。PlaneView を作る時点 (ホイール・キーの入場、傾けの入場) で、
  直前の板の記録の比を写して固定し、PlaneView の間は変えない。単ページでは `None`。
  - 理由: 2D の間隔は画面上で一定なので、倍率から比を毎回作ると、魚眼の途中の作り直し (§5.3) で間隔が跳ねる。入った瞬間に固定すれば、入場で跳ねず、以後は板として一緒に動く。
  - 間隔の設定を魚眼中に変えた場合も比は変えない (抜けて入り直すと新しい間隔になる)。
- 傾けの入場 (Ctrl+Shift+左ドラッグ) も、板の記録が無ければ始めない。
- 合成面は単ページの写しと同じく `PlaneColorPhase` の `Arc<PlaneMaterial>` として持つ (`PlaneMaterial` の写しが合成面、記述が板の幾何)。
  context ごと・不変・`Arc`。新しい置き場 (App の bool / Option、viewer context の退避項目) は足さない。

## 5. 合成

### 5.1 いつ作るか

- 見開きの描画で、`plane_view_may_continue` を通った後、**resampler の準備より前**に採用を決める (単ページの PlaneView・3D 写真と同じ位置)。
  採用した frame は、両ページの resampler (Lanczos 等) を通さない。
- 合成面の鍵 = 表示単位の identity + 各スロットの (素材の `TextureId` と記述、板の上の `full` / `support` / 回転 / crop) + 板の外枠 + 合成面の寸法。
  鍵が直前の合成面と同じならそれで描く。違えば作り直す。単ページの「写しを共有して記述だけ替える」区別は作らない (板では記述の変化が配置の変化になるため、常に作り直す)。
- 作るのは、表示単位の **全スロットの素材が renderer に登録済み** の frame だけ。登録待ちが片側でもあれば、単ページの `Pending` と同じ扱い:
  所有 viewport の次の pass を要求し、前の合成面があり、その板の配置枠が今の板の配置枠と各辺 1/64 物理画素以内で一致すれば前の合成面で描き、
  一致しなければ (または前が無ければ) その frame は **通常の見開き (2D)** で描く。PlaneView は続ける。
- 片側がサムネイルの代役・Provisional の素材なら、その素材で合成する (2D が選んだ素材をそのまま使う。単ページと同じ)。完成した素材が来れば鍵が変わって作り直す。
- 片側の素材が無い (「読込中」を描く frame)・元の `TextureHandle` が無い (`NativeOnly` 等)・ページ送りの待ちで前の表示単位を描く frame は 2D で描き、PlaneView は続ける (ページ送りなら §4.1 で終わる)。

### 5.2 寸法

`resolve_board_composite_size(board, slots, device_limits) -> [u32; 2]` を 1 つ作る。

- 密度 `σ` (合成面の画素 / 板の単位) = `min(σ_page_max, 8192 / 長辺, device_max / 長辺)`。
  `σ_page_max` は各スロットの素材が板の上で持つ画素密度 (素材のテクセル数 / support の大きさ) の大きいほう。白紙は密度を持たない。
  小さい画像を上限まで拡大しないのはこの最初の項による。
- 寸法 = `ceil(板の外枠 × σ)`、各辺 1 以上。8192 と `max_texture_dimension_2d` の小さいほうを超えない。

### 5.3 描き方 (GPU だけ、待たない)

- 合成面: `Rgba8Unorm`、mip 付き、`TEXTURE_BINDING | RENDER_ATTACHMENT` (今の `copy_color` と同じ形)。透明で clear する。
- 各スロットを、合成面の中のそのスロットの範囲へ 1 回の描画で書く。fragment は「合成面の画素 → 板の点 → in_uv → 90 度回転 → crop → source UV → 素材の UV」を、
  `PLANE_SHADER` の 6・7 と**同じ式** (自由回転 0) でたどる。WGSL は既存の関数を共有するか、同じ式を 1 か所に置いて両方から使う (式を 2 つ書かない)。
  - **縮小のエイリアスを抑える**: 素材の 1 画素が合成面で 1 画素より小さくなる (8192 の上限で縮める) ときは、縮小率に応じた箱形の多点 (各軸 `ceil(縮小率)` 点、上限 8) で平均する。
    素材の mip の有無に依らない同じ規則にする。
  - **mip の縁のにじみを防ぐ**: 各スロットの書く範囲を `support` より外へ、隣のスロットとの中間線と板の外周まで延ばし、そこは `support` の端の色で埋める
    (in_uv を support の範囲へ clamp する)。延ばした所は shader の有効範囲の外なので見えないが、低い mip で透明が混ざって縁が欠けるのを防ぐ。
  - 白紙は不透明の白で塗る。
- その後 `MipmapGenerator` で mip を作る (今の写しと同じ)。encode・submit だけで、UI スレッドは GPU の完了を待たない。同じ queue の順序で、同じ frame の描画が合成面を読む。
- CPU への readback、UI スレッドでの画像の展開・縮小は足さない。素材は 2D が選んだ GPU のテクスチャだけを使う。
- `perf::event("plane_view", "board_compose")`: CPU 側の時間 (確保・encode・submit)、寸法、bytes、作り直しの理由 (初回 / 素材 / 配置 / 寸法)。

### 5.4 寿命と VRAM

- 合成面は `PlaneGpuCopy` と同じ RAII の会計 (`PlaneAllocation`) に入れる。状態・callback・snapshot・出力の要求が持つ間だけ生きる。
- 作り直しの間は旧い合成面を持つ snapshot / callback が残るので、**一時的に 2 世代**になる。8192×8192 の合成面は mip 込み約 341MiB なので、
  最大で約 682MiB に、2D の左右の素材 (表示テクスチャ) が別に加わる。これは割り切らず、§10 の実機確認で実寸・ピークを測る。
- 魚眼を抜けたら (`set_fs_exclusive_view`) 状態の `Arc` が落ち、残りは callback・出力の要求が落ちた時点で解放される (単ページと同じ)。

## 6. 描画

- shader は 1 本のまま。板では uniform を次のように渡す:
  `paint` = 板の画面上の矩形 (物理画素)、`frame` = その中心、自由回転 0 (`cos = 1, sin = 0`)、`crop` = `[0,1]²`、回転 0、`coverage` = `[0,1]²`、`material` = `[0,1]²`。
- **有効範囲を 2 つの長方形で表す uniform を足す**: `slot_a`・`slot_b` (板の UV での `support`)。有効の条件に `inside(in_uv, slot_a) || inside(in_uv, slot_b)` を足す。
  単ページでは両方 `[0,1]²` (今と同じ結果)。uniform は末尾に足し、既存の 16 個の index を変えない。CPU 参照式 (`camera_point` / `texture_point`) も同じに直す。
- 下地 (透過の市松・単色) と背景は今の式のまま。市松の原点は板の左上 (§9 の既知の差)。
- 描いた frame の記録:
  - `last_drawn` は今どおり実際に描いた snapshot (合成面の `Arc` と uniform)。2D で描いた frame は `None`。
  - `fullscreen_page_layout` は `Spread` の種類で、**板の配置から求めた各ページの変換**を公開する (ページの大きさは 2D と同じ倍率、間隔は板の比)。
    `resolve_visible_spread_pair` は今どおり `Double` を返す。パンの制限・クリックの当たり・ナビゲータ等の既存の読み手はこれを使う。
  - PDF の需要: 今の見開きの需要 (指定倍率はページごとの `layout_full_image_rect`、それ以外は表示領域) をそのまま使う。
    板の各ページの大きさは 2D と同じなので、需要は変わらない。前の合成面で描いた frame の扱いは単ページの §5.2 の規則に合わせる (需要は今の素材の配置から)。
  - 初期配置の確定: 見開きの 2D と同じ確定の経路に、実際に描いた素材の material kind (両スロット) を渡す。
- 2D の `paint_image_underlay`・白紙の `rect_filled` は、板で描いた frame では描かない (shader が描く)。

## 7. 出力 (Ctrl+S・画像のコピー・Ctrl+E)

単ページの魚眼と同じ: `last_drawn` の snapshot をそのまま `PlaneFrameRequest` に渡し、既存の worker で描いて読み戻す。
出力の範囲は canvas。末尾に添えた表紙も、見えているとおりに入る (通常の見開きの出力が添えた表紙を除くのとは違う。魚眼の出力は「見えているとおりの絵」のため)。
出力の寸法の resolver・Ctrl+E の追加縮小を通さない規則・名前の `_fisheye` は今のまま。

## 8. ほかの機能との関係

| 相手 | 見開きの板の魚眼中 |
| --- | --- |
| ズーム・パン・ドラッグ・キー・ピンチ | 単ページの §4.3 と同じ (`fs_zoom` / `fs_pan` を共用)。自由回転は見開きでは今も無効 |
| ページ送り・単ページ ↔ 見開き・ずらし・表紙の扱い | anchor が変わり終わる (§4.1) |
| 片側の素材の差し替え (PDF の再ラスタ・RAW の現像・補正・AI の完了、サムネイル → 完成) | 合成し直す (§5.1)。登録待ちは前の合成面か 2D |
| F11・F12・fork・live pass の引き渡し・park・terminal close・scoped mount | 単ページと同じ (`retire_exclusive_view_for_owner_change` の既存の経路) |
| 同じ renderer を共有する 2 つの窓の魚眼 | 合成面は context ごとの `Arc`。互いの状態・資源を変えない |
| 紙めくり・スライドショー・範囲コピー | 単ページと同じ (紙めくりの対象外、スライドショーは次のページで終わる、範囲コピーは弾く) |
| mIV Remote・MCP・操作のスクリプト | 端末ローカルの見た目だけで、共有する状態を変えないので対象外 (単ページと同じ) |

### 8.1 別ウィンドウ (detached) — リワーク中の規則との関係

状態は既存の `FsExclusiveView::PlaneView` の中 (anchor・`board_gap_ratio`・合成面の `Arc`) に置き、viewer context の退避項目・App の bool / Option を足さない。
detached の述語・viewport の経路・入力の配送・終了の経路は変えない。変更は「既存の持ち主の中の値を増やし、既存の見開きの描画に採用の分岐を 1 つ足す」ことに限る。
CLAUDE.md の手順どおり、独立設計レビューと実装レビューで「症状への対処ではなく構造上の追加」であることへの合意を取り、[detached-rework-plan.md](detached-rework-plan.md) §11 に記録する。

## 9. 既知の差 (2D の見開きと比べて)

- 入った瞬間: ページの縁は 2D の物理画素への寄せ (`align_spread_pages_for_gap`) が無い分、1 物理画素未満ずれ得る。
  見た目は resampler (Lanczos 等) を通らない三線形の標本になる (単ページの魚眼と同じ)。
- 間隔は魚眼の間、板とともに拡大・縮小する (決定 2 が A の場合)。
- 透過の市松の原点は板の左上。2D の右ページは自分の左上を原点にするので、右ページの市松の位相が変わり得る。
- 8192 の上限で縮めた合成面は、大きく拡大すると元画像より粗い (§12 の決定 3 の案内)。

## 10. 負荷と実機確認 (サブ PC へ依頼する)

- 1 画素の shader の負荷は単ページと同じ (uniform の比較が 2 つ増えるだけ)。
- 合成は作り直しのたびに、合成面の確保・2 スロットの描画・mip の生成。8192×8192 の合成面は mip 込み約 341MiB。
- 測ること: 高解像度の見開き (8192 の上限に当たるもの・当たらないもの、PDF・RAW を含む) で、入場の最初の frame の時間、
  `plane_view/board_compose` の CPU 時間、操作中の描画時間、作り直しの頻度 (PDF の拡大中)、VRAM の実寸とピーク (2 世代の重なり)。
- 見た目: 左右の読む方向・ページサイズの違い (原寸を含む)・回転・トリム・補正・AI、通常ズーム / パン / リセット、ページ切り替え、
  片側だけ読み込みが遅い場合、F12・独立窓、キャプチャ・コピー・書き出しが画面と一致すること。単ページの魚眼と 3D 写真が変わらないこと。

## 11. 設計の簡素化の検討 (CLAUDE.md「状態の組み合わせを減らす」)

| 検討 | 判断 |
| --- | --- |
| 左右 2 枚のテクスチャを shader で別々に標本する (アトラス・2 bind) | 採らない。shader の 2D 逆写像が 2 本になり、余白なし・覆う計算の `Q` も 2 つの変換を扱う必要が出る。合成面にすれば単ページの計算に 1 つの長方形で乗る |
| 間隔を画面上で一定に保つ | 採らない (決定 2 の推奨)。板が剛体でなくなり、覆う計算の閉じた式が使えない |
| 間隔の比を毎 frame の倍率から作る | 採らない。作り直しのたびに間隔が跳ねる。入場で 1 回固定する |
| 合成の準備中にモーダル・待ちを入れる | 入れない。準備中は通常の見開きを描き、PlaneView の状態は変えない (単ページの登録待ちと同じ) |
| 記述だけの変化で合成面を共有する | しない。板では常に作り直す (分岐を 1 つ減らす。合成は GPU だけで軽い) |
| 片側だけ作り直す (部分更新) | しない。合成面は不変の `Arc` にし、毎回全体を作る (2 世代の VRAM は §10 で測る) |
| 白紙の相方を単ページの経路で別に描く | 採らない (決定 1 が A の場合)。板のスロットの 1 種類にすれば、覆う計算・出力が同じ経路になる |
| Z の全画面ズームの見開き | 入口で弾く (今のまま)。Z の gap 拡大と板の比の組み合わせを作らない |

まれな失敗 (合成面の確保の失敗など) は既定の割り切り: ログ + 通知で魚眼を終える。再試行しない。
通常の準備待ち (登録待ち・片側の読み込み) はまれな失敗ではなく §5.1 の規則で扱う。

## 12. 利用者に決めてもらう点 (統括経由)

1. **白紙の相方 (単ページ + 白紙) も板にするか**
   - A (推奨): 板のスロットに白紙を含める。今は魚眼に入ると白紙が消える (§2、コードから) のが直り、2 ページの見開きと同じ見え方・出力になる。単ページ + 白紙も合成の経路を通る (8192 の上限が掛かる)。
   - B: 今回は 2 ページの見開きだけ。白紙の件は別項目に分ける。
2. **ページ間隔の見え方**
   - A (推奨): 魚眼に入った瞬間は今と同じ幅。魚眼の間は板の一部として、拡大すると間隔も広がる (Z の全画面ズームの確定表示と同じ考え方)。
   - B: 拡大しても画面上で一定の幅。左右を別々の素材として描く必要があり、shader と余白なしの計算が大きくなる。
3. **縮小したことの案内**
   - A (推奨): 合成面を 8192 の上限で縮めたときだけ、入るたびに一時通知 (例:「見開きを長辺 8192px に縮めて表示しています。大きく拡大すると細部が粗くなります」) を出し、マニュアルにも書く。
   - B: 通知は出さず、マニュアルだけに書く。
4. **末尾に添えた表紙を魚眼の出力に入れるか**
   - A (推奨): 入れる (魚眼の出力は「見えているとおりの絵」)。
   - B: 入れない (通常の見開きの出力と同じく除く。その場合、画面と出力が食い違う)。

## 13. 実装記録

(実装担当が書く。設計との差分、入口の文言、`PlaneCoverInput` の型の形、変更ファイル、テストの対応表)

## 14. テスト

- **板の幾何**: 2D の左右の変換から作る板の `full` / `support` / 間隔の比が、2D の描画の矩形と一致すること
  (LTR / RTL、高さ揃えあり / 原寸で高さが違う、90 度回転の組み合わせ、表示トリム・content bbox、部分素材の coverage、白紙の相方)。
- **板の配置**: 間隔の比が入った板が `zoom` / `pan` に対して剛体であること。入場の倍率で、板の各ページの矩形が 2D の矩形と 1 物理画素未満で一致すること。
  予測と実適用が同じ `PlaneCoverInput` を使うこと。記録が無い frame で量を使わないこと。
- **`Q`**: 高さ揃えのある見開きで `Q` = 板の外枠、原寸で高さが違うときは縦の共通範囲。`Auto` で空いた角を画面に入れないこと。覆う 2 段・分割と合算の一致を板でも確かめる。
- **合成 (GPU、`test-group gpu`)**: 合成面の画素が、CPU 参照式でたどった素材の色と一致すること (回転・crop・coverage・白紙)。
  縮小時の箱形の平均。延ばした縁の色が support の端の色であること。寸法の resolver が 8192 とデバイスの上限を守り、小さい素材を拡大しないこと。
- **shader**: naga の parse / validate。単ページで `slot_a = slot_b = [0,1]²` のとき今の結果と一致すること (回帰)。板の間隔・空いた角が背景になること。
- **状態**: 単ページ ↔ 見開き・ずらし・表紙の扱いの変更・左右の入れ替わりで終わること。`board_gap_ratio` が入場で固定され、合成し直しで変わらないこと。
  傾けの入場が板の記録の無い frame で始まらないこと。
- **準備待ち**: 片側の登録待ちで、前の合成面 (配置枠が一致) か 2D で描き、次の pass を要求すること。片側の読み込み中・`NativeOnly` で 2D、PlaneView は続くこと。
  2D で描いた frame で `last_drawn = None`、出力しないこと。
- **作り直し**: 片側の素材の差し替えで鍵が変わり作り直すこと。鍵が同じ frame で作り直さないこと (perf の回数で確かめる)。
- **資源**: 同じ renderer を共有する 2 つの context が同時に板の魚眼を持ち、互いを変えないこと (sibling context 不変)。2 世代の会計が重ならないこと。終了後の解放。
- **入口**: 片側が動画・音声・アニメーションで弾くこと。Z・連結読みで弾くこと。今の単ページの入口の条件が変わらないこと。
- **出力**: 板の snapshot からの Ctrl+S・コピー・Ctrl+E の画素が画面の uniform と同じ式であること (添えた表紙を含む場合を含む)。
- 既存の単ページの魚眼・傾け・3D 写真のテストを弱めない。

## 15. 文書

- この設計書、[fisheye-plane-view-plan.md](fisheye-plane-view-plan.md) の §1 の「含めない」表から見開きを外す注記、
  [display-pipeline.md](display-pipeline.md) の PlaneView 節、[ui-responsiveness.md](ui-responsiveness.md) の魚眼の節 (合成の計装)、
  マニュアル (魚眼の説明に見開き)、CHANGELOG の下書き、[detached-rework-plan.md](detached-rework-plan.md) §11 の記録。

## 16. 独立設計レビュー

(未実施)
