# 見開きを魚眼・傾けで扱う (§1.944) — 設計書

- 対象: backlog §1.944 (5ch >>934)。見開きの 2 ページ表示を、平面画像の魚眼ズーム・3D 傾け (§1.917・§1.819、
  正本 [fisheye-plane-view-plan.md](fisheye-plane-view-plan.md)) で扱えるようにする。AI 深度の 3D 写真の見開き対応は対象外。
- ブランチ / worktree: `spread-plane-944` / `G:\home\mimageviewer-spread944` (基点 master `fa7b27413`)。
- 役割 (AGENTS.md): 設計・作業指示・検収 = ClaudeCode Opus 5.5 / high、実装 = Codex GPT-6.1 Sol / high、
  独立レビュー = 実装者とは別の GPT-6.1 Sol / xhigh。
- 状態: **設計確定 (独立設計レビュー R5 で ACCEPT、2026-12-03)。実装中**。方式は改訂 2 (R1 の後に組み直した q の平面の 2 スロット) のまま、素材は案 Y (利用者決定)。実装・実機確認は未着手。
- 観測の出どころ: この文書の「今の作り」はコードの読み取りだけによる (master `fa7b27413`)。製品の起動・計測はしていない。
  数値の例は式からの計算。

## 0. 利用者の決定

| 論点 | 決定 |
| --- | --- |
| 当初の採用候補 (利用者の提案、統括の依頼) | 操作を始めるとき、見開き全体を **GPU 上で 1 枚のテクスチャに合成**し、既存の回転・魚眼の描画へ渡す。長辺 8192px 以内・デバイス上限を守る。小さい画像を拡大しない。見開き全体を素材にし、元の論理サイズ・座標との対応を保つ。元画像と通常の見開き表示の品質は変えない。準備できるまでは通常の見開きを表示する |
| 改訂 1 の 4 点への回答 (2026-12-03、統括経由) | 白紙の相方を含める (A)、ページ間隔を板と一緒に拡大 (A)、8192 で縮めた案内はマニュアルだけ (B)、末尾に添えた表紙を魚眼の出力に入れる (A)。**ページ間隔の回答は、R1 P1-1 (抜けるときの跳び) を説明する前のもの**なので、改訂 2 の §12 で確認し直している |
| §12 の確認し直し (2026-12-03、統括経由。跳びの例と VRAM の例を添えて確認) | **ページ間隔 = 画面上で一定** (通常の見開きと同じ。抜ける・準備待ちで跳ばない)。**素材 = 案 Y (左右を別々のテクスチャのまま、縮小なし)**。白紙を描く・添えた表紙を出力に入れるはそのまま。**8192 の案内 (マニュアルだけ) は、Y で縮小しなくなったので不要**。案 X (§5.2) は採らなかった案として残す |

## 1. 範囲

含める:

- 見開き (`SpreadPair::Double`) の静止画 2 ページの全画面表示での、Ctrl+Shift+ホイールの魚眼・Shift+左ドラッグのレンズ移動・
  Ctrl+Shift+左ドラッグの傾け・`FsFisheyeIn/Out`・`FsPlaneTiltReset`・魚眼中の Ctrl+S / 画像のコピー / Ctrl+E。
  MainWindow (一覧の中の閲覧)・Fullscreen・F12 の窓・独立窓のどれでも、その viewer context の中で使える (単ページと同じ)。
- 末尾に添えた表紙 (`FrontCoverSupplement`) を含む見開き。2D が `Double` として描いているので、そのまま 2 ページとして扱う。
- (§12 の 2 が A の場合) 白紙の相方を持つ単ページで、魚眼中も白紙を描く。単ページのまま (表示単位・自由回転・覆う計算は変えない)。

含めない (理由):

| 項目 | 理由 |
| --- | --- |
| 連結読み・横長 1 枚の左右分割 (slice) | 連結は表示単位が可変。slice は今の単ページの魚眼で扱えている |
| 片側が動画・音声・アニメーション | 単ページと同じく弾く |
| Z の全画面ズーム中 | 今も入口で弾く (Z は間隔を倍率に比例させる別の配置) |
| 寸法が片側でも未確定の見開き (2D が左右等分の仮配置で描く) | 見開きの配置の記録が作られないので、その frame の量を使わない (§4.3) |
| 3D 写真 (深度) の見開き | 別機能。§1.944 の約束の外 |

## 2. 今の作り (コード確認、master `fa7b27413`)

単ページの魚眼 (§1.917) の作りは正本の §3〜§6・§16〜§19 と [表示パイプライン](display-pipeline.md) の PlaneView 節にある。見開きに関わる事実:

- **入口**: `App::plane_view_entry_allowed` (src/app/plane_view.rs:271) が `resolve_visible_spread_pair(idx)` の `Double` を `Spread` で弾く (同 288)。
- **見開きの組**: `SpreadPair::Double { left, right }` (ui_fullscreen.rs:12240) は画面の左右順の idx だけを持つ。役割 (`Navigation` /
  `FrontCoverSupplement`) は `SpreadDisplayComposition` (18126) にある。`resolve_visible_spread_pair` (35165) は、今の idx を含んでいれば
  **直前に描いた** `fullscreen_page_layout.spread_pair()` を優先する (出力・クリック用。今の構成を表すとは限らない)。
- **見開きの描画**: `draw_fs_spread_with_placement` (55433〜56659)。ページごとに素材を独立に選び (`resolve_fs_processed_material` 13952、
  片側はサムネイルの代役もあり 56672)、ページごとに resampler を通して (`prepare_fs_spread_page` 56921)、egui のメッシュで描く。
- **見開きの幾何**: 表示単位から 1 つの `fit_scale` を決め (`resolve_paged_auto_fit` 10834、間隔ぶんを画面幅から引く)、
  `fit_scale × fs_zoom` と `fs_pan` を表示単位全体に掛ける (`resolve_layout` 55883 → `layout_spread_page_rects` 11341)。
  そこからページごとに `DisplayedImageTransform` を作る (`spread_page_transform`、canonical_demand.rs:208)。
  - 高さ揃え: 原寸以外のフィットでは全ページ矩形の高さを揃える (10859・11303)。左右別のトリムの後の見える範囲の上下端は一致しない (11320)。
  - 90 度回転はページごと。表示トリム・content bbox は回転していないページにだけ効き、見える範囲を中央に置く。
  - **ページ間隔** `spread_page_gap_px` (上限 200) は物理画素へ丸めた **画面上の一定の幅** (55792)。Z の確定中だけ倍率に比例 (55876)。
  - `align_spread_pages_for_gap` (11158) が内側の辺を物理画素へ寄せる (量子化した配置の一部)。
  - **自由回転は見開きに効かない**: ページの変換は `free_rotation_rad: 0` (56768)、Ctrl+ドラッグの回転も `Double` では無効 (45023)。
  - パンの制限は両ページの変換から (`draw_pan_correction`、pan_bounds.rs:15)。入力側の `clamp_fullscreen_pan_from_layout` は
    `spread_projected_gap_correction` で一定の間隔を前提に投影する (4027・4257、通常ホイールの予測 45537)。
  - 寸法が片側でも不明なら、画面を左右等分する仮配置で描き `fullscreen_page_layout` を消す (56539)。
- **記録**: `fullscreen_page_layout` は `Spread` の種類でページごとの変換と間隔を持つ。単ページの魚眼の覆う計算に使う `PlaneCoverRecord`
  (displayed_image_transform.rs:1176) は単ページの公開 (`publish_single`) だけが置く。PDF の需要の上書きは単ページ 1 件だけ (34159)。
- **片側だけ読み込み済み**: ページ送りの待ちの間は前の表示単位を描く。待ちの外で片側の素材が無いときは、その側に「読込中...」を描く (56521)。
- **白紙の相方**: `SpreadPair::Single` のまま `SingletonSpread` の配置で描き、実ページの paint 矩形を横へずらした画面上の矩形
  (`white_companion_rect`、4046) を `rect_filled` で白く塗る。白紙付きは単ページなので Ctrl+ドラッグの自由回転も効く (45027)。
  **単ページの魚眼の分岐は白紙を描かない** (49515 の PlaneView 分岐は return し、白紙は else 側 49641 だけ)。
  したがって今は、白紙の相方を持つページで魚眼に入ると白紙が消える (コードから。画面での確認はしていない)。
- **単ページの魚眼の shader** (`PLANE_SHADER`、plane_view_wgpu.rs:15): 画面の点 `p` → 魚眼・傾けの逆写像 → **歪める前の平らな画面の点 `q`**
  (2D の画面座標) → 2D の逆写像 (自由回転を戻す → paint 矩形の `in_uv` → 90 度回転 → crop → source UV → 素材 UV) → 標本。
- **出力の見開き**: Ctrl+S・Ctrl+E・編集後のコピーはページごとの画素を worker で CPU 合成する。画面と同じ GPU の合成は無い。

## 3. 方式 — 平らな画面で 2D の見開きの絵を再現する

### 3.1 考え方 (R1 の P1-1 を受けて組み直した)

魚眼・傾けの shader は「画面の点 `p` から、歪める前の平らな画面の点 `q` を求め、`q` に 2D なら何が描かれているかを標本する」形をしている。
したがって見開きでは、**`q` の平面で 2D の見開きの絵をそのまま再現**すればよい。2D の見開きの絵は、ページごとの変換 (自由回転 0) で描いた
2 つのページと、その間の背 (ページ間隔) からなる。各ページは、今の単ページと同じ逆写像 (paint・90 度回転・crop・coverage・素材) で表せる。

- shader は **スロット 2 つ** を持つ。各スロットのパラメータは今の単ページの uniform と同じ意味 (paint・frame・crop・coverage・material・回転)。
  `q` について両スロットの逆写像を一様に計算し、有効なスロットの色を取る。単ページはスロット 1 つ。
  - **重なりの所有を決める** (R2 P3-8): 見開きの左右は、左のスロットが `q.x < 境界` (半開区間)、右が `q.x ≥ 境界` を持つ。境界は §4.3 の関数が返す
    実際の背の左端 (間隔 0 なら共有の辺)。白紙付き単ページは **ページが白紙より前** (自由回転でページが白紙に重なる所はページ。2D も白紙を先に塗る、49648)。
  - 魚眼の係数 `k`・カメラ・傾けは `Q` から 1 回だけ求め (§7)、スロットごとの写像とは分ける。
- 左右のページの配置 (高さ揃え・間隔・トリム・回転・pan・倍率) は、**2D と同じ配置の関数を毎 frame 呼んで**決める。合成の時点で焼き込まない。
  - 間隔は 2D と同じく、歪める前の平らな画面 (`q` の平面) で一定の幅のまま (実際の画面では魚眼・傾けで歪む)。魚眼に入る・抜ける・準備待ちで 2D に戻る frame で、ページの位置が跳ばない (R1 P1-1)。
  - トリムの二重適用 (R1 P1-3) と、正規化した板からの配置の作り直し (R1 P1-2) は、この形では起きない。
- 白紙の相方 (§12 の 2 が A) は、`q` の平面の白い長方形 (2D の `white_companion_rect` と同じ画面上の矩形) として 3 つ目の描画要素にする。
  単ページの表示単位・自由回転・覆う計算は変えない。

この形にすると、当初の「見開き全体を 1 枚に合成する」は **描画の正しさには不要** になる (配置は毎 frame 2D と同じ関数で決まるため)。
素材をどう持つかは §5 で 2 案を並べ、§12 の 1 で利用者に決めてもらう。

### 3.2 スロット

```rust
/// q の平面に置く描画要素。1 frame の値 (不変)。
pub(crate) enum PlaneSlot {
    /// 今の単ページの uniform 一式と同じ意味。素材は §5 の持ち方による。
    Page { transform_params: PlanePageParams, material: PlaneSlotMaterial },
    /// 白紙の相方。q の平面の物理画素の矩形。
    White { rect: Rect },
}
```

- 見開き: `[Page(左), Page(右)]`。単ページ: `[Page]`。白紙付き単ページ: `[Page, White]`。
- shader の uniform は、今の 16 個の vec4 の後ろに 2 つ目のスロットのページの値と白紙の矩形を足す (既存の index を変えない)。
  単ページで足した値を使わないとき、結果が今と 1 ビットも変わらないこと (回帰の試験)。
- **微分は各スロットの素材 UV ごとに一様に取り**、選んだスロットの UV と微分で 1 回だけ標本する
  (`textureSampleGrad` は一様でない制御でも使える。境目をまたぐ 2×2 の微分で mip が飛ばない)。
- CPU 参照式 (`camera_point` / `texture_point`) も同じ形に直す。

## 4. 状態と入口

### 4.1 表示単位の identity (R1 P2-5)

`PlaneViewAnchor` に表示単位を持たせる。今の `slice` を含め、単ページか見開きかを 1 つの型にまとめる (別々の Option を並べない)。

```rust
pub(crate) struct PlaneViewAnchor {
    fs_idx, items_generation,               // 今のまま
    unit: PlaneUnitIdentity,
}
pub(crate) enum PlaneUnitIdentity {
    Single { item, slice },                 // 今の item・slice
    /// 画面の左右順。各スロットの idx・item identity・役割 (Navigation / FrontCoverSupplement)。
    Spread([PlaneSpreadSlotIdentity; 2]),
}
```

- **今の anchor は、今の表示単位の構成から作る**: `spread_display_composition_for_anchor(idx)` と今の見開きの mode・読む方向から、
  画面の左右順と役割を 1 か所で求める。直前に描いた表示を優先する `resolve_visible_spread_pair` は使わない (直前の組を返し得るため)。
  出力・クリックの既存の用途ではそのまま残す。
- 照合 (`plane_view_may_continue` の 2 か所、ホイールの実適用ループの segment 間) は anchor の一致で行う。ページ送り・単ページ ↔ 見開き・
  ずらし・表紙の扱い・読む方向の変更で anchor が変わり、PlaneView は終わる (単ページと同じ寿命)。
- 白紙の有無は anchor に入れない (毎 frame の配置から描く要素で、表示単位の identity ではない)。

### 4.2 入口条件

`plane_view_entry_allowed` の `Spread` の拒否を外し、**表示単位の全ページ**に今の単ページの条件 (静止画・アニメーションでない) を課す。
それ以外の条件 (連結読み・GPU・編集系・表示トリムの編集・補正パネル・分析・比較・Z・紙めくり・3D / 360) は今のまま。

- 片側が動画・音声・アニメーションの理由の文言は「見開きの片側が…」と分かる形にする (実装担当が既存の文言に合わせて決め、§13 に書く)。
- 傾けの入場 (Ctrl+Shift+左ドラッグ) も同じ入口条件を使う。見開きでは今も Ctrl+ドラッグの自由回転が無効なので、傾けと取り合わない。
- **見開きの傾けの入場にも、anchor が一致する見開きの記録 (§4.3) があることを条件にする** (R2 P2-6)。記録が無い (寸法が未確定で 2D が仮配置で描いた等) 押下は
  傾けの所有を取らない (今どおりの操作になる)。準備できていない間に傾きだけを溜める挙動は作らない。

### 4.3 見開きの配置の記録と覆う計算の入力 (R1 P1-2・P2-6)

単ページの `PlaneCoverRecord` と同じく、見開きを描いた frame (2D・魚眼どちらでも) の公開時に、**見開きの記録**を `fullscreen_page_layout` に置く。

- **記録するのは素材の側だけ** (R2 P2-3): anchor と、各ページについて **スロットの配置の基準** (2D がその slot の配置に使った候補のレイアウト寸法。
  描画がサムネイルへ fallback しても元の候補を基準にする今の規則、56248) と **実際に描いた素材の記述** (テクスチャ寸法・coverage・sampler_roi・表示の基準・material kind)。
  描画で丸めた矩形・回転・表示トリムは記録しない。
- **表示の条件は今の pass から** (R2 P2-3): 90 度回転 (ページごと)・表示トリム / content bbox (回転の状態による分岐 55525 を含む)・フィットの設定と制限・
  間隔の設定・canvas・`pixels_per_point`・今の表示単位の構成。ホイールの予測より前に、記録した素材の側と今の pass の表示の条件から
  `PlaneCoverInput` の見開きの版を組み立てて確定し、`FsWheelFrameProposal` に持たせる。実適用 (描画後の遅延適用・segment の再分割を含む) はこの値を使い、
  layout から作り直さない。記録が無い・anchor が一致しない frame は Ctrl+Shift の量を使わない (§16.3 と同じ)。
- **配置の関数を 1 つにする** (R2 P2-4): 今の `draw_fs_spread_with_placement` の中の配置 (`spread_layout_geometry` → `resolve_paged_auto_fit` →
  `resolve_layout` → `layout_spread_page_rects` → `spread_page_transform` → `align_spread_pages_for_gap`) を、値だけを受け取る純粋な関数
  `resolve_spread_page_transforms(input, placement, pixel_fit) -> SpreadPagePlacement` に括り出し、**2D の描画 (通常・captured の再描画)・魚眼の描画・
  覆う計算・予測・実適用が同じ関数を呼ぶ**。入力の型で次を分ける:
  - **表示単位の配置の基準** (slot ごとのレイアウト寸法と高さ揃えの有無)、**実際に描く素材** (contain に使うテクスチャ寸法)、
    **表示の条件** (今の pass の値、または captured の再描画なら捕捉時の値)、**配置** (`Normal { zoom, pan }` / `Z { .. }`。Z の間隔の拡大は 2D のために関数の中に残し、
    魚眼は Z を渡さない)。
  - 素材の選択・fallback・初期配置の確定 (commit) は関数の外に残す。関数は値を消費して返すだけ。
  - 戻り値 `SpreadPagePlacement` は 2 つのページの変換と、**位置合わせの後の実際の背** (左ページの paint の右端から右ページの paint の左端まで) を持つ (R2 P1-1)。
- **連続と量子化を分ける** (R2 P1-2): 今の配置には「幾何としての背の合わせ」と「物理画素への丸め」が混ざっている。
  - 幾何としての背の合わせ: contain の後の実際の paint の幅の差を補い、内側の 2 辺を `背の左端 = 見える範囲の始まり + 左の見える幅`・`背の右端 = 背の左端 + 間隔` に置く
    (`align_spread_pages_for_gap` の丸めを除いた部分)。**両方の経路で行う**。
  - 物理画素への丸め: `align_spread_pages_for_gap` の境界の `round()`、`layout_spread_page_rects` の整数倍率付近の原点の丸め (`physical_scale_is_near_integer`、11375)、
    contain・trim の物理画素への寄せ。**`RectPixelFit::Texels` だけで行い**、`pixel_fit` を原点・寸法・trim・最終の境界の全段へ通す。
  - 間隔の設定値の物理画素への丸め (`spread_gap_px`) は倍率に依らない定数なので、両方の経路で同じ値を使う。
  - こうして `Proportional` の配置は、pan について平行移動、倍率について 1 次式になる (§7 の閉じた式の前提)。量子化との差は §7 の `δ` で評価する。
- `PlaneCoverInput` は単ページと見開きの 2 通りを持つ 1 つの型 (enum) にし、覆う計算の関数を 2 本に分けない。

### 4.4 状態

- `PlaneViewState` の素材 (`PlaneColorPhase`) をスロットの組にする (§5)。今の Pending・前の素材の規則はスロットごと (§5.3)。
- 新しい置き場 (App の bool / Option、viewer context の退避項目) は足さない。R1 の改訂 1 にあった `board_gap_ratio` は不要になった。

## 5. 素材の持ち方 (§12 の 1 で決める)

### 5.1 案 Y (採用、利用者決定 2026-12-03): 左右を別々のテクスチャのまま持つ

- スロットごとに、今の単ページと同じ写し (`PlaneRendererCache::copy`、`TextureId` で照合する mip 付きの写し) を作る。
- group 0 は素材のテクスチャ 2 枚と sampler にする。単ページは **同じ写しを両方の binding に結ぶ**。
  組の bind group は、そのframe の snapshot が不変の値として持つ (renderer 共有の可変の置き場に置かない)。画面の callback と書き出しの描画は
  snapshot の組の bind group を使う (今 group 0 を直接参照している plane_view_wgpu.rs:575 と export.rs:123 の両方を直す)。
- 縮小しない。品質は単ページの魚眼と同じ。8192 の上限は掛からない (単ページの魚眼にも上限は無い)。
- VRAM は単ページの写しの 2 枚分 (各ページの表示テクスチャの約 4/3 倍ずつ)。例: 6000×8500 のページ 2 枚で、写しは計約 544MB (519MiB)。
  2D の表示テクスチャ自体は別に約 204MB (195MiB) ずつ。
- 合成の pass・縮小のフィルタ・mip のにじみの対策は要らない。

### 5.2 案 X (採らなかった案の記録): 1 枚のテクスチャ (アトラス) に並べ、長辺 8192 以内に縮める

利用者は Y を選んだ (2026-12-03)。以下は比較のための記録で、縮小の面積重みの積分と、trilinear・異方性 16 を含む標本範囲に対する余白の保証は
**未解決のまま保留** (R2 P2-7)。X を採ることになった場合は、この 2 つを定義して再レビューを受ける。

- 左右の素材テクスチャを、表示の向きに関係なく元の向きのまま横に並べた 1 枚 (以下 **アトラス**) に写す。間隔・高さ揃え・回転・トリムは入れない
  (配置は §3 のとおり毎 frame 2D の関数で決めるため)。各スロットは、アトラスの中の自分の範囲を素材として使う
  (今の `material` の uniform をその範囲へ写す。有効範囲の判定もその範囲で行う)。
- 寸法: 共通の縮小率 `λ = min(1, 8192 / 長辺, device_max / 長辺)`。小さい素材は拡大しない (`λ ≤ 1`)。
- 案 X で追加になる設計 (案 X が選ばれたら、R1 の P2-10・P3-12 に答える形で詳細を詰める):
  - 縮小の積分: アトラスの長辺は最大で `2 × device_max + 余白` なので、縮小率は最大で約 4 (device_max 16384 のとき) か 8 (32768)。
    各軸 `ceil(縮小率)` 点の bilinear で足跡全体を覆う箱形の平均にする。premultiplied の RGBA をそのまま平均し、下地を焼き込まない。
  - mip のにじみ: 2 つの範囲の間と外周に、端の色を延ばした余白を置く (余白 `2^L` 画素で mip L までは隣が混ざらない)。それより低い mip
    (ページが画面でアトラスの `1/2^L` 未満に縮む極端な縮小) では隣の範囲が混ざることを、既知の制限として書く。
  - 8192 で縮めた場合、大きく拡大すると元画像より粗い (§12 の 3 の案内)。
  - 鍵はスロットごとの `TextureId` とアトラスの寸法。記述 (coverage 等) だけの変化ではアトラスを作り直さない (単ページの規則と同じ)。
- VRAM: アトラスは最大 8192×8192 で mip 込み約 358MB (341MiB)。上の例 (6000×8500 ×2) では縮小率約 0.68、余白を除き約 254MB (242MiB)。

### 5.3 両案に共通の規則

- 採用は見開きの描画の中で、`plane_view_may_continue` を通った後、**resampler の準備より前**に決める。採用した frame は両ページの resampler を通さない。
- 写す・並べるのは、表示単位の **全ページの素材が renderer に登録済み** の frame だけ。登録待ちが片側でもあれば、単ページの `Pending` と同じく
  所有 viewport の次の pass を要求する。その frame は:
  - **全スロット**について前の素材があり、その素材自身の記述と今の frame の入力で解決した各ページの配置枠が、今の素材で解決した配置枠と
    各辺 1/64 物理画素以内で一致すれば、前の素材で魚眼のまま描く (単ページの §5.2 をスロットごとに適用。R1 P2-7)。
  - 1 つでも一致しなければ、その frame は **見開き全体を 2D** で描く (片側だけ魚眼にしない)。PlaneView は続ける。
- 片側がサムネイルの代役・Provisional の素材なら、その素材を使う (2D が選んだ素材をそのまま。単ページと同じ)。完成の素材が来れば写し直す。
- 片側の素材が無い (「読込中」)・元の `TextureHandle` が無い (`NativeOnly` 等)・ページ送りの待ちで前の表示単位を描く frame は 2D で描き、PlaneView は続ける。
- CPU への readback、UI スレッドでの画像の展開・縮小、GPU の完了待ちは足さない。写し・並べは encode・submit だけで、同じ queue の順序で同じ frame の描画が読む
  (R1 で確認: UI 中の submit の後に egui の frame の submit が続く)。
- `perf::event("plane_view", "color_copy")` (今の写し) に加え、案 X なら `plane_view/atlas_compose` (CPU 側の時間・寸法・bytes・作り直しの理由)。

### 5.4 寿命と VRAM (R1 P2-11)

- 写し・アトラスは今の `PlaneAllocation` の RAII 会計に入れる。状態・callback・snapshot・出力の要求が持つ間だけ生きる。
- 描画の更新だけなら、作り直しの間は通常 2 世代。出力の要求 (コピーは要求ごとに worker と snapshot を持つ)・複数の context を含めると
  3 世代以上になり得る (正本 §5.3 と同じ)。上限は保証しない。会計が同じ確保を重ねずに数えること、終了後に要求だけが持つ世代も数えることを試験する。
  完了待ちや回収の仕組みは足さない。実寸とピークはサブ PC で測る (§10)。

## 6. 描画

- 各ページのスロットの uniform は、今の単ページの `PlaneRenderParams::screen_with_fill_mode` と同じ値を、そのページの変換と素材の記述から作る (自由回転 0)。
- 下地 (透過の市松・単色) と背景は今の式。市松の原点は **スロットごと** にそのページの paint 矩形の左上 (2D の見開きの下地と同じ)。
- 描いた frame の記録:
  - `last_drawn` は実際に描いた snapshot (スロットの素材の `Arc` と uniform)。2D で描いた frame は `None`。
  - `fullscreen_page_layout` は `Spread` の種類で、**実際に描いた各ページの変換**を今の 2D と同じく公開する (配置の関数が同じなので 2D と同じ矩形)。
    `spread_pair()`・パンの制限・クリックの当たりなど既存の読み手は今のまま。見開きの記録 (§4.3) を同じ境界で置く。
  - PDF の需要: 今の見開きの需要 (指定倍率はページごとの `layout_full_image_rect`、それ以外は表示領域) を使う。
    前の素材で描いたスロットがある frame では、描画・配置の確定・`fullscreen_page_layout` には実際に描いた素材の変換を使い、
    **今の素材で解決した左右の需要用の配置枠**を描画の戻り値に並べて返し、需要の入口へ渡す (今の単ページ 1 件の上書きを見開きの 2 件へ広げる。R1 P2-7)。
  - 初期配置の確定: 見開きの 2D と同じ確定の経路に、実際に描いた素材の material kind (両ページ) を渡す。
- 2D の `paint_image_underlay`・白紙の `rect_filled` は、魚眼で描いた frame では描かない (shader が描く)。
- **出力 (Ctrl+S・画像のコピー・Ctrl+E)**: 単ページの魚眼と同じ。`last_drawn` の snapshot (スロットの素材の `Arc`・組の bind group・uniform) をそのまま
  `PlaneFrameRequest` に渡し、既存の worker で描いて読み戻す。出力の範囲は canvas。末尾に添えた表紙も見えているとおりに入る (利用者決定 §12 の 4)。
  出力の寸法の resolver・Ctrl+E の追加縮小を通さない規則・名前の `_fisheye` は今のまま。通常の見開きの出力 (CPU 合成) は変えない。
  (改訂 2 で書き直したときにこの段落が抜けていたので、R5 の後に改訂 1 の §7 と同じ内容を戻した。設計の変更ではない)

## 7. 余白なし・覆う計算 (R1 P1-4)

単ページの `Q` (§16.2) は「shader が色を取れる点の凸の集合」で、16 個の不等式の保証はこの前提に立つ。見開きでは背 (ページ間隔) が
2D でも常に見えている帯なので、保証を **「背を除く余白なし」** と名付け直し、次のように定める。

- 背 `G` (R2 P1-1): §4.3 の関数が返す **位置合わせの後の実際の背** (左ページの paint の右端から右ページの paint の左端まで) と、
  両ページの見える範囲 (support) の縦の共通範囲で作る長方形。連続の配置・描画の配置のどちらでも、その配置自身が返す背を使う
  (`SpreadPageDrawRects.spine` は位置合わせの前の値なので使わない)。
- paint と support を分ける: paint は 2D がそのページを描く矩形 (トリムの後の見える範囲)、support は paint ∩ 素材の coverage ∩ material_source。
  素材が完全なら support = paint。
- **`Q` の組み立て方 (`PlaneSpreadQComposition`) は、丸める前の値から 1 回だけ決める** (R3 P1・P2)。入力は各ページの素材の記述 (coverage・sampler_roi) と
  今の pass の表示の条件 (90 度回転・crop / トリム)・配置の基準 (レイアウト寸法と高さ揃え) だけで、倍率・pan・画素への丸めに依らない。
  決めた組み立て方は `PlaneCoverInput` の見開きの版に入れて確定し、連続の配置 (覆う計算・予測・実適用) と描画の配置 (`k_fill`) が **同じ組み立て方** を使う。
  - `Joined`: **両ページとも、内側の方向 (左ページは画面の右、右ページは画面の左。90 度回転では対応する source の軸と向き) で、素材の coverage ∩ material_source が
    source の外端 (UV の 0 または 1) まで届いている**とき、かつ両ページの見える範囲の縦の共通範囲が空でないとき (R4 P2)。
    `Texels` の経路はトリムの端を丸めて crop の UV も動かす (displayed_image_transform.rs:531・1915) ので、丸める前の crop の端で判定すると、
    描画では背の手前に細い欠けが残り得る (例: crop と coverage の右端がともに 0.8、描画の全体幅 12px なら、トリムの端は 10px = 0.8333 で support は 9.6px まで)。
    素材が source の外端まで届いていれば、丸めた crop の端はどの配置でも素材の中にある。判定は外端の値と **許容差なしで** 比べ、言えなければ `Joined` にしない。
    完全な素材 (coverage が全体) はトリムの有無に関係なく `Joined` になる。2D のトリムの丸めは変えない。
    1/64 物理画素の許容は前の素材の配置枠の比較 (§5.3) だけに使い、ここでは使わない。
    このとき各配置で、左の support の右端 = 左の paint の右端 = `G` の左端、右も同じなので、`Q = [左の support の左端, 右の support の右端] ×
    [両 support の上端の大きいほう, 下端の小さいほう]` は `support_左 ∪ G ∪ support_右` に含まれる凸の長方形。
  - `Only(slot)`: `Joined` でないとき。どちらのページかは、丸める前の配置の基準で測った support の面積 (倍率 1 の連続の配置での面積。どの倍率でも比は同じ)
    の大きいほう、同じなら **左** とする。`Q` はそのページの support だけ。欠けた所を背とは扱わない。
  - したがって、同じ素材と表示の条件の間は、倍率を変えても丸めが変わっても `Q` の組み立て方は変わらない。素材か表示の条件が変われば作り直す。
- 左右別のトリムで上下端がずれるときは、縦の共通範囲だけが `Q` になる (高さ揃えのある見開きでも `Q` = 外枠とは限らない)。
- レンズの中心が `G` の中にあれば中心の画素は背景になる (2D でも背が見えている所なので許す)。
- 覆う計算: 見開きは自由回転 0 なので `Q` の軸は画面の軸。各軸の `Q` の長さは **倍率の 1 次式** (ページの部分は倍率に比例、背の幅は一定) なので、
  `canvas⁺` を覆う最小の倍率は各軸の 1 次方程式で閉じた形で求まる (単ページは定数項 0 の特別な場合)。反復しない。
- レンズの中心の下の点を固定する pan (R2 P2-5): 有効な画素の有無に依らず、**canvas のどの点でも定義される**基準点の helper を 1 つ作る。
  - 縦: 両ページは表示単位の中心から縦に同じ倍率で並ぶので、縦の位置は共通の 1 次式 (表示単位の中心からの距離 / 倍率) で表す。
  - 横: `G` の左端より左は左ページの写像を外挿した座標、`G` の右端より右は右ページの写像を外挿した座標、`G` の中は **背の中心線からの画面上の距離** (倍率で変わらない)。
    `G` の中では「今の背の中心線の位置」を固定し、中心線をカーソルへ寄せない。
  - 上下の余白・原寸で空いた角・部分素材の欠けた所の上でも、同じ規則で定義される。配置関数は pan について平行移動、倍率について 1 次なので、
    固定の pan は単ページと同じ 1 回の閉じた式で決まる。左右の境界をまたぐ場合も含めて、分割と合算の一致を試験する。
- 最小の重なりの pan 制約 (§1.806) は、同じ `PlaneCoverInput` の連続の配置の両ページから、今の見開きの入力側の規則
  (`spread_projected_gap_correction` を含む) と同じ規則で求め、遷移の最後に 1 回だけ適用する。Ctrl+Shift の結果を layout で再クランプしない (R9 の境界)。
- 量子化との差の余裕 `δ` (R2 P1-2): §4.3 で連続の経路も幾何としての背の合わせを行うので、連続と量子化の差は **物理画素への丸めの段だけ**になる
  (原点の丸め・背の境界の `round()`・contain / trim の寄せ)。実装担当はこの段ごとの最大量を `Q` の各辺の法線方向で合計し、今の `f32` の予算 (§16.3) と合わせて
  見開きの `δ` を確定する (単ページの 4 物理画素で足りるか、足りなければいくつか)。根拠と試験を §13 に書く。単ページの `δ` は変えない。
  背の合わせ自体 (contain の幅差の補正) は倍率とともに増える量なので、丸めの予算に入れない (両方の経路で同じ式で行うので差にならない)。
- 白紙付き単ページの `Q` は今のまま (ページの support だけ)。白紙は描くだけで、余白なしの保証の対象に入れない。
- 固定 (`Locked`)・傾け・strength の刻みは変えない。

## 8. ほかの機能との関係

| 相手 | 見開きの魚眼中 |
| --- | --- |
| 通常のズーム・パン・ドラッグ・キー・中ボタン・スクラブ・ピンチ・ゲームパッド・bounded drag | 単ページの §4.3 と同じ (`fs_zoom` / `fs_pan` を共用)。パンの制限は今の見開きの規則のまま (配置が 2D と同じなので一定の間隔の前提も成り立つ)。自由回転は見開きでは今も無効 |
| ページ送り・単ページ ↔ 見開き・ずらし・表紙の扱い・読む方向 | anchor が変わり終わる (§4.1) |
| 片側の素材の差し替え (PDF の再ラスタ・RAW の現像・補正・AI の完了、サムネイル → 完成) | そのスロットを写し直す (案 X はアトラスを作り直す)。登録待ちは §5.3 |
| F11・F12・fork・live pass の引き渡し・park・terminal close・scoped mount | 単ページと同じ (`retire_exclusive_view_for_owner_change` の既存の経路) |
| 同じ renderer を共有する 2 つの窓の魚眼 | 素材は context ごとの `Arc`。互いの状態・資源を変えない |
| 紙めくり・スライドショー・範囲コピー | 単ページと同じ |
| mIV Remote・MCP・操作のスクリプト | 端末ローカルの見た目だけなので対象外 (単ページと同じ) |

### 8.1 単ページの前提を使っている所の洗い出し (R1 の問い 4)

実装担当は、`is_plane_view`・`FsExclusiveView::PlaneView`・`plane_view_pose`・`plane_view_anchor`・`plane_cover`・`PlaneCoverInput`・
`plane_effective_quad`・`last_drawn`・`PlaneMaterial`・`PlaneColorPhase`・`select_plane_material`・`paint_plane_view`・`plane_frame_request`・
`PlaneFillLockCandidate`、および group 0 の素材の bind group を直接参照する所 (画面の callback plane_view_wgpu.rs:575、書き出し export.rs:123) の
全出現を表にし (箇所・見開きでの扱い・理由)、§13 に置く。単ページの前提 (`fullscreen_idx` の 1 ページ・
`fs_cache` の 1 エントリ・`plane_cover` の単ページの記録) のまま見開きで誤った値を返す箇所を、この表で残らず扱う。

### 8.2 別ウィンドウ (detached) — リワーク中の規則との関係

状態は既存の `FsExclusiveView::PlaneView` の中 (anchor の表示単位・スロットの素材の `Arc`) に置き、viewer context の退避項目・App の bool / Option を足さない。
detached の述語・viewport の経路・入力の配送・終了の経路は変えない。変更は「既存の持ち主の中の値を増やし、既存の見開きの描画に採用の分岐を 1 つ足す」ことに限る。
独立設計レビュー R1 は、既存の持ち主の中の構造上の追加であることに **同意** した (§16)。ClaudeCode も同じ判断。実装レビューでも合意を確かめ、
[detached-rework-plan.md](detached-rework-plan.md) §11 に記録する。

## 9. 既知の差 (2D の見開きと比べて)

- 魚眼で描いた frame は resampler (Lanczos 等) を通らない三線形の標本になる (単ページの魚眼と同じ)。
- 魚眼の連続の配置は物理画素への寄せをしない。描画は 2D と同じ量子化した配置 (`Texels`) を使うので、描いた位置は 2D と同じ。
- 案 X で縮めた場合、大きく拡大すると元画像より粗い。
- 等立体角・`k > 0` の数値評価は、傾き恒等の単ページ (白紙付きを含む) は従来の
  `θ = 2 asin(kr/2)` → `sin θ` / `cos θ`、見開きは半角式
  `sin θ = kr sqrt(1 − (kr)²/4)`、`cos θ = 1 − (kr)²/2` を使う。
  非恒等の傾けは従来どおり表示の種類によらず半角式。
  実数では同じ逆写像でもf32の評価結果は一致を保証せず、単ページ/白紙付き単ページと見開きで
  境界の1画素のページ/背景の所属が分かれ得る。単ページの既存の画素を維持し、見開きは
  逆三角関数と三角関数の独立した近似を避けるため、この差を契約とする。
  有効領域へ許容帯・座標の丸めは加えず、各表示をそれぞれの式で検査する。
  白紙が重ならない所では単ページと白紙付き単ページの出力は同じで、画面と出力も同じsnapshotの式を使う。

## 10. 負荷と実機確認 (サブ PC へ依頼する)

- 1 画素の shader の負荷: スロット 2 つの逆写像 (三角関数は魚眼の部分で共通、2D の逆写像は 2 回) と、標本 1 回。単ページより少し重い程度。
- 測ること: 高解像度の見開き (PDF・RAW を含む。案 X なら 8192 の上限に当たるもの・当たらないもの) で、入場の最初の frame の時間、
  `plane_view/color_copy` (と `atlas_compose`) の CPU 時間、操作中の描画時間、写し直しの頻度 (PDF の拡大中)、VRAM の実寸とピーク。
- 見た目: 左右の読む方向・ページサイズの違い (原寸を含む)・回転・トリム・補正・AI、通常ズーム / パン / リセット、入る・抜ける瞬間にページが跳ばないこと、
  ページ切り替え、片側だけ読み込みが遅い場合、白紙の相方、F12・独立窓、キャプチャ・コピー・書き出しが画面と一致すること。単ページの魚眼と 3D 写真が変わらないこと。

## 11. 設計の簡素化の検討 (CLAUDE.md「状態の組み合わせを減らす」)

| 検討 | 判断 |
| --- | --- |
| 見開きを板として焼き込み、間隔を板の比で持つ (改訂 1) | 採らない (R1 P1-1)。抜ける・2D に戻る frame で間隔が戻ってページが跳ぶ。配置を毎 frame 2D と同じ関数で決めれば、跳びと板の作り直しが両方消える |
| 見開きの配置を魚眼専用に書く | 書かない。2D の配置を純粋な関数に括り出し、2D・魚眼・覆う計算・予測・実適用が同じ関数を呼ぶ |
| 単ページと見開きで覆う計算・`PlaneCoverInput` を 2 本持つ | 持たない。1 つの型の 2 通りにする |
| 片側だけ魚眼で描く frame | 作らない。全スロットがそろわなければ見開き全体を 2D |
| 白紙の相方を見開きの扱いに移す | 移さない (R1 P2-8)。単ページのまま描画要素を 1 つ足すだけ。自由回転・覆う計算・公開は今のまま |
| 状態の置き場 | `PlaneViewState` の中だけ。間隔の比などの新しい状態は持たない |
| 合成の準備中にモーダル・待ちを入れる | 入れない。準備中は通常の見開きを描き、PlaneView の状態は変えない |

まれな失敗 (写し・アトラスの確保の失敗など) は既定の割り切り: ログ + 通知で魚眼を終える。再試行しない。
通常の準備待ち (登録待ち・片側の読み込み) はまれな失敗ではなく §5.3 の規則で扱う。

## 12. 利用者に決めてもらう点 (統括経由)

**決定済み (2026-12-03)**: 1 = Y、2 = A、3 = 不要 (Y で縮小しない)、4 = A、ページ間隔 = 画面上で一定。以下は確認したときの案の記録。

1. **素材の持ち方** (§5)
   - Y (推奨): 左右を別々のテクスチャのまま持つ。縮小しないので品質は単ページの魚眼と同じ。仕組みが単純 (合成・縮小・にじみ対策が要らない)。
     VRAM は単ページの魚眼の 2 ページ分 (例: 6000×8500 のページ 2 枚で写しは計約 544MB = 519MiB)。
   - X: 当初の提案どおり 1 枚に並べ、長辺 8192 以内に縮める。大きなページの VRAM が減る (同じ例で余白を除き約 254MB = 242MiB) 代わりに、拡大すると粗くなり、
     縮小のフィルタ・にじみの対策の仕組みが加わる。
   - 見直した理由: 2D の見開きはページ間隔を画面上の一定の幅で描く。見開きを 1 枚の板に焼き込むと、魚眼の間は間隔が板とともに広がり、抜けた瞬間に
     左右のページが跳ぶ (独立レビューの指摘。例: 間隔 100px で入って 5 倍にしてから抜けると、左右が 200px ずつ動く)。配置を毎回 2D と同じ計算で決める形にすると、
     1 枚に焼き込む必要がなくなった。
2. **白紙の相方を魚眼中も描くか**
   - A (推奨): 描く。今は魚眼に入ると白紙が消える (コードから。画面では未確認)。単ページの扱い (自由回転など) は変えない。
   - B: 今回は見開きだけ。白紙の件は別項目にする。
3. **(1 で X を選んだ場合) 縮小したことの案内**
   - A (推奨): 実際に縮めたときだけ、入るたびに一時通知 (実際の寸法と、大きく拡大すると粗くなることを出す)。マニュアルにも書く。
   - B: 通知は出さず、マニュアルだけ。
4. **末尾に添えた表紙を魚眼の出力 (Ctrl+S・コピー・Ctrl+E) に入れるか**
   - A (推奨): 入れる (魚眼の出力は「見えているとおりの絵」。今の snapshot の出力と同じ考え方)。
   - B: 入れない (通常の見開きの出力と同じく除く。画面と出力が食い違う)。

R1 の改訂 1 で挙げた「ページ間隔の見え方」は、この改訂で 2D と同じ (画面上で一定) に決まり、判断は不要になった。

## 13. 実装記録

### 実装の範囲と検証の引き継ぎ (2026-12-03)

案Yを実装。以下は実装の記録であり、独立レビューや共有runnerの成功の記録ではない。
利用者の指定によりcargoのビルド・テスト・check・clippy、実アプリの起動、コミットは行わない。
最終の引数なしの `cargo fmt` は成功。`python scripts/check_ui_glyphs.py` は危険なグリフ0件、
`python scripts/check_site_cards.py` は58カード・上限超過0件、`git diff --check` は問題なし。
ビルド・全試験・実機・独立実装レビューは設計担当へ引き継ぐ。
§16と独立実装レビュー、detached §11のレビュー合意の記録は設計担当が書く。

### 配置・記録・入口・素材・出力

- `plane_view::spread::resolve_spread_page_transforms` を通常/capturedの2D、魚眼、覆う計算で共有。
  入力は `SpreadGeometryInput` (単位の配置基準、実素材の `SpreadPageInput`、passの表示条件) と
  `ResolvedDisplayPlacement` (Normal/Z)、`RectPixelFit` に分けた。素材選択・fallback・初期配置のcommitは外に残す。
  `SpreadPagePlacement` がページのtransform、位置合わせ後の背、描画用rect/offsetを返す。
  部分読み込みを維持するため `pages` の要素はOptionで、左右の寸法が揃わない仮配置では記録を公開しない。
- `PlaneUnitIdentity::{Single,Spread}`。Spreadは画面の左右順のidx・item identity・役割。
  `plane_view_anchor` は現在の `spread_display_composition_for_anchor` から作り、直前のlayoutを優先するresolverは使わない。
  元のcomposition resolverがmutableであるためanchorおよび固定候補のadapterも `&mut self` にした。
- `PlaneCoverInput::{Single,Spread}`、既存layout内の1つの `PlaneCoverRecord::{Single,Spread}`。
  Spreadの記録は未回転の配置候補寸法、実素材のlayout/source寸法と記述だけ。
  回転・trim・canvas/DPI・fit・gapは予測前の現在passから組み立て、proposalの凍結入力を実適用でも使う。
- 入口は全ページを検査する。追加の拒否文言は「見開きの片側が静止画ではないため魚眼を使えません」
  「見開きの片側がアニメーション画像のため魚眼を使えません」。傾けの押下は一致するSpread記録を必要とする。
- 素材の相互排他性は `PlaneMaterials::{Single,Spread}` を `PlaneColorPhase` が所有する形にした。
  全ページのrenderer登録を確認してから写し、Pendingは前の組全体を保持する。
  スロットごとの前素材の記述で配置枠を解き直し、全辺1/64物理画素以内が全スロットで成立するときだけ描く。
  片側なし・NativeOnly・holdoverは全体2D、last_drawnを消して古いsnapshotから出力しない。
- snapshotは左右のArcと組の不変bind groupを所有。単ページは同じ写しを両bindingに結ぶ。
  uniformの追加は既存16個の後ろの10vec4。shaderは共有cameraからqを1回求め、各素材の逆写像・微分の後、
  半開区間で選んだ側を1回sampleする。単ページの白紙はqの矩形で、実ページを優先する。
  CPU参照は既存camera/texture式と `spread_reference::sample_point` の所有判定を組み合わせる。
- 左右の実transformをSpread layoutへ公開し、両素材kindで初期配置を確定。
  現在素材のPDF需要用rectは `FsNavigatorTextureSources::pdf_demand_rects` の左右2件として描画から返す。
  Ctrl+S・コピー・Ctrl+Eは同じsnapshotを既存workerへ渡し、添えた表紙も含む。
  UIでのreadback、デコード・縮小、GPU完了待ち、追加のcontext退避項目はない。
  `plane_view/color_copy` はslotとbytesを記録し、perf extrasは有効時だけ作る。

### 設計から具体化した点

- `FsExclusiveView::PlaneView` の既存payloadをBoxにした。左右identityの拡張をinlineで持つと、
  `app::tests` のexclusive stateの128bytes上限に抵触する大きさになるため。
  Depthと同じく既存owner内だけをheapへ置き、inactiveのApp/contextを膨らませない。
  constructorは `Box<PlaneViewState>` を返し、述語・viewport・入力配送・終了経路は変更しない。
- 配置の内側では既存の2D helperを残して共通関数から呼ぶ。既存の連結読み・canonical demandの利用経路を変えず、
  helperにpixel_fitを通すvariantを追加した。旧wrapperはTexelsを渡す。
- Zの量子化経路は `gap * (total_scale / fit_scale.max(EPSILON))` の演算順も維持する。
  Proportionalは量子化を除いた1次式。通常の魚眼はZを使わない。
- topologyは丸め前の配置基準・source支持範囲から決める。面積の同点は未拡大の座標でf64比較し、
  canvas位置やgapによる差し引きの丸めでOnly側が入れ替わらないようにした。
- 既存単ページ試験のfield操作はtest限定のSingleへのDerefを使い、既存の期待値は維持する。
  本番のgeometryの利用はenumで明示的に分岐する。

### §7の余裕 δ

見開きは **δ=8物理画素**。単ページの4は変更しない。
位置合わせ前の1辺の幾何誤差の保守的な合計Eは、layout原点0.5、sampler原点0.51
(物理画素への量子化のtie bias 0.01を含む)、寸法floor/clamp1、trim/collapse1.5から **3.51**。
位置合わせ後の外側support辺は位置合わせ前の辺の線形結合になり、係数の絶対値の和が2。
背の境界のroundを0.5加えて **2E+0.5=7.52**。幾何としての幅差の補正は両経路共通なので誤差に数えない。
残り **0.48物理画素**をf32の演算の予算にする。

数値の受入候補範囲は表示の縦横比32以下、連続配置のpaint/support座標の絶対値2¹⁴物理画素以下。
この範囲を含む境界matrixと段別の丸めの試験を追加したが、**未実行でありf32の予算の受入は未確認**。
普遍的な保証とはせず、共有runnerの数値結果を設計担当が確かめる。範囲外でも同じ式を使い、描画のQからk_fillを決める。

### Texelsの2Dの一致を確かめる方法

抽出前のhelperの呼出順を独立に綴った `released_placement` を試験側に置き、抽出後との
rect・hit rect・2ページのtransform・offset・unit・実際の背・fit scale・gapを **完全一致** で比較する。
LTR/RTL相当の入替、Page/Original、高さ揃え、回転、左右のtrim、gap0/200、Z、候補とは別寸法のfallback、
capturedとして凍結した値をmatrixにした。通常/capturedの実描画の入口も同じ関数へ接続する。
既存の見開きの描画・間隔・初期配置・snapshotを更新せずに走らせ、1物理画素の差も受け入れない。
今回これらの試験を実行したという意味ではない。

### 追加試験とnextest filter

以下の試験は追加済み・未実行。GPU試験は既存 `.config/nextest.toml` の `gpu_tests::` matcherで
`test-group = gpu` に入る。filterは共有runnerへ渡す値であり、ここではcargoを実行していない。

<!-- 944-TESTS-BEGIN -->
| Test | nextest filter | Group |
| --- | --- | --- |
| `spread_plane_texels_matches_released_resolver_matrix` | `test(=plane_view::spread_tests::spread_plane_texels_matches_released_resolver_matrix)` | headless |
| `spread_plane_actual_spine_uses_aligned_paint_and_keeps_gap_constant` | `test(=plane_view::spread_tests::spread_plane_actual_spine_uses_aligned_paint_and_keeps_gap_constant)` | headless |
| `spread_plane_proportional_placement_is_affine_in_pan_and_zoom` | `test(=plane_view::spread_tests::spread_plane_proportional_placement_is_affine_in_pan_and_zoom)` | headless |
| `spread_plane_z_scales_gap_and_incomplete_material_preserves_other_page` | `test(=plane_view::spread_tests::spread_plane_z_scales_gap_and_incomplete_material_preserves_other_page)` | headless |
| `spread_plane_tiny_inner_missing_strip_is_only_at_every_scale` | `test(=plane_view::spread_tests::spread_plane_tiny_inner_missing_strip_is_only_at_every_scale)` | headless |
| `spread_plane_crop_endpoint_is_not_source_outer_edge_but_full_material_is_joined` | `test(=plane_view::spread_tests::spread_plane_crop_endpoint_is_not_source_outer_edge_but_full_material_is_joined)` | headless |
| `spread_plane_inner_source_edge_follows_quarter_turn` | `test(=plane_view::spread_tests::spread_plane_inner_source_edge_follows_quarter_turn)` | headless |
| `spread_plane_only_ties_choose_left_and_vertical_disjoint_uses_larger_support` | `test(=plane_view::spread_tests::spread_plane_only_ties_choose_left_and_vertical_disjoint_uses_larger_support)` | headless |
| `spread_plane_only_equal_area_choice_is_independent_of_canvas_gap_and_dpi` | `test(=plane_view::spread_tests::spread_plane_only_equal_area_choice_is_independent_of_canvas_gap_and_dpi)` | headless |
| `spread_plane_joined_q_is_covered_by_supports_and_actual_gap` | `test(=plane_view::spread_tests::spread_plane_joined_q_is_covered_by_supports_and_actual_gap)` | headless |
| `spread_plane_zoom_anchor_is_defined_on_pages_gap_margins_and_missing_material` | `test(=plane_view::spread_tests::spread_plane_zoom_anchor_is_defined_on_pages_gap_margins_and_missing_material)` | headless |
| `spread_plane_affine_cover_solves_fixed_gap_once_and_preserves_single_margin` | `test(=plane_view::spread_tests::spread_plane_affine_cover_solves_fixed_gap_once_and_preserves_single_margin)` | headless |
| `spread_plane_rounding_error_stays_in_spread_margin_for_all_stages` | `test(=plane_view::spread_tests::spread_plane_rounding_error_stays_in_spread_margin_for_all_stages)` | headless |
| `spread_plane_total_error_at_coordinate_and_aspect_budget` | `test(=plane_view::spread_tests::spread_plane_total_error_at_coordinate_and_aspect_budget)` | headless |
| `spread_plane_wheel_partition_uses_same_cover_and_no_layout_reclamp` | `test(=plane_view::spread_tests::spread_plane_wheel_partition_uses_same_cover_and_no_layout_reclamp)` | headless |
| `spread_plane_minimum_overlap_matches_source_uv_bounds_at_proposed_placement` | `test(=plane_view::spread_tests::spread_plane_minimum_overlap_matches_source_uv_bounds_at_proposed_placement)` | headless |
| `plane_spread_gpu_slots_match_cpu_across_spine_gap_and_output` | `test(=plane_view_wgpu::gpu_tests::plane_spread_gpu_slots_match_cpu_across_spine_gap_and_output)` | gpu |
| `plane_spread_gpu_shared_edge_uses_right_and_gradients_stay_slot_local` | `test(=plane_view_wgpu::gpu_tests::plane_spread_gpu_shared_edge_uses_right_and_gradients_stay_slot_local)` | gpu |
| `plane_single_gpu_white_companion_preserves_page_priority_and_disabled_slot` | `test(=plane_view_wgpu::gpu_tests::plane_single_gpu_white_companion_preserves_page_priority_and_disabled_slot)` | gpu |
| `plane_spread_gpu_pair_snapshots_isolate_contexts_and_retain_three_generations_once` | `test(=plane_view_wgpu::gpu_tests::plane_spread_gpu_pair_snapshots_isolate_contexts_and_retain_three_generations_once)` | gpu |
| `plane_spread_anchor_uses_current_screen_order_and_retires_the_previous_unit` | `test(=ui_fullscreen::plane_view_tests::gpu_tests::spread_input_tests::plane_spread_anchor_uses_current_screen_order_and_retires_the_previous_unit)` | gpu |
| `plane_spread_entry_checks_the_companion_animation_state` | `test(=ui_fullscreen::plane_view_tests::gpu_tests::spread_input_tests::plane_spread_entry_checks_the_companion_animation_state)` | gpu |
| `plane_spread_material_registration_wait_retains_the_entire_previous_pair` | `test(=ui_fullscreen::plane_view_tests::gpu_tests::spread_input_tests::plane_spread_material_registration_wait_retains_the_entire_previous_pair)` | gpu |
| `plane_spread_actual_paint_and_output_snapshot_keep_both_page_materials` | `test(=ui_fullscreen::plane_view_tests::gpu_tests::spread_input_tests::plane_spread_actual_paint_and_output_snapshot_keep_both_page_materials)` | gpu |
| `plane_spread_pdf_pending_pair_uses_matching_geometry_or_whole_unit_2d_and_refreshes_record` | `test(=ui_fullscreen::plane_view_tests::gpu_tests::spread_input_tests::plane_spread_pdf_pending_pair_uses_matching_geometry_or_whole_unit_2d_and_refreshes_record)` | gpu |
| `plane_spread_final_cover_supplement_is_retained_by_capture_copy_and_export` | `test(=ui_fullscreen::plane_view_tests::gpu_tests::spread_input_tests::plane_spread_final_cover_supplement_is_retained_by_capture_copy_and_export)` | gpu |
| `plane_spread_current_rotation_trim_resize_and_deferred_merge_share_frozen_cover_input` | `test(=ui_fullscreen::plane_view_tests::gpu_tests::spread_input_tests::plane_spread_current_rotation_trim_resize_and_deferred_merge_share_frozen_cover_input)` | gpu |
| `plane_spread_specified_scale_pdf_pending_demand_keeps_both_current_material_rectangles` | `test(=ui_fullscreen::plane_view_tests::gpu_tests::spread_input_tests::plane_spread_specified_scale_pdf_pending_demand_keeps_both_current_material_rectangles)` | gpu |
| `plane_spread_captured_holdover_and_missing_companion_clear_output_for_whole_unit_2d` | `test(=ui_fullscreen::plane_view_tests::gpu_tests::spread_input_tests::plane_spread_captured_holdover_and_missing_companion_clear_output_for_whole_unit_2d)` | gpu |
| `plane_spread_native_only_companion_cannot_adopt_one_page_or_keep_stale_output` | `test(=ui_fullscreen::plane_view_tests::gpu_tests::spread_input_tests::plane_spread_native_only_companion_cannot_adopt_one_page_or_keep_stale_output)` | gpu |
| `plane_white_companion_actual_paint_keeps_single_identity_cover_and_free_rotation` | `test(=ui_fullscreen::plane_view_tests::gpu_tests::spread_input_tests::plane_white_companion_actual_paint_keeps_single_identity_cover_and_free_rotation)` | gpu |
| `plane_tilt_spread_matching_record_enters_without_free_rotation` | `test(=ui_fullscreen::plane_view_tests::gpu_tests::tilt_input_tests::plane_tilt_spread_matching_record_enters_without_free_rotation)` | gpu |
<!-- 944-TESTS-END -->

既存回帰の再利用/追加確認用filter:
`test(plane_view) | test(plane_tilt) | test(plane_copy) | test(spread) | test(depth_transform) | test(depth_gpu) | test(depth_export_gpu)`。
全gateと通常/portableのビルドは設計担当のrunnerに任せる。既存の単ページ・傾け・3D写真の期待値は弱めない。

### 変更ファイル

<!-- 944-FILES-BEGIN -->
- `docs/architecture-overview.md`
- `docs/display-pipeline.md`
- `docs/fisheye-plane-view-plan.md`
- `docs/key-customization-impl-plan.md`
- `docs/keymap-spec.md`
- `docs/next-release-backlog.md`
- `docs/spread-plane-view-944-plan.md`
- `docs/ui-responsiveness.md`
- `htdocs/mimageviewer/index.html`
- `htdocs/mimageviewer/manual/fullscreen.html`
- `src/app/plane_view.rs`
- `src/displayed_image_transform.rs`
- `src/fs_exclusive_view.rs`
- `src/plane_view.rs`
- `src/plane_view/precision_tests.rs`
- `src/plane_view/revision3_tests.rs`
- `src/plane_view/revision_tests.rs`
- `src/plane_view/spread.rs`
- `src/plane_view/spread_reference.rs`
- `src/plane_view/spread_tests.rs`
- `src/plane_view/tilt_tests.rs`
- `src/plane_view_wgpu.rs`
- `src/plane_view_wgpu/export.rs`
- `src/plane_view_wgpu/gpu_tests.rs`
- `src/ui_dialogs/context_menu/plane_copy_tests.rs`
- `src/ui_fullscreen.rs`
- `src/ui_fullscreen/canonical_demand.rs`
- `src/ui_fullscreen/page_turn.rs`
- `src/ui_fullscreen/plane_view_tests.rs`
- `src/ui_fullscreen/plane_view_tests/gpu_tests/revision2_input_tests.rs`
- `src/ui_fullscreen/plane_view_tests/gpu_tests/revision_input_tests.rs`
- `src/ui_fullscreen/plane_view_tests/gpu_tests/spread_input_tests.rs`
- `src/ui_fullscreen/plane_view_tests/gpu_tests/tilt_input_tests.rs`
- `src/ui_fullscreen/plane_view_tests/gpu_tests/transition_and_click_tests.rs`
<!-- 944-FILES-END -->

### §8.1 全出現の棚卸し

対象名を部分文字列で検索し、同じfileと名前の全行をまとめた表。
長い識別子・コメント・試験内の参照も含む。`Self::PlaneView` もvariantの出現として含める。
tableの行番号は最終整形後のsourceに対応する。名前の出現全体とgroup0の直接bindの参照を次に列挙する。

扱いの分類: **A** = 現在の表示単位・全素材・snapshotへ拡張したadapter。
**B** = Single/Spreadを1つの型で持つgeometry・状態・記録。
**C** = 2スロットとsnapshotの組のbindを使う画面/出力。
**D** = 既存の占有・終了・context/入力境界を維持 (ページ数に依存せず、内部値の拡張がそのまま乗る)。
**T** = 試験/fixture (旧Singleの期待値を維持し、新しいSpreadの受入を追加)。
**U** = 名前の一部だけが一致する別機能の動画presenterのlast_drawn矩形 (PlaneViewの素材・snapshotではないため変更不要)。
`ui_fullscreen.rs` は **A/D** の内訳として、cover adapter・2D/魚眼の描画・左右需要は拡張し、
それ以外の占有抑止・zoom固定・snapshot出力の入口・所有者交代は既存の意味を維持する。

<!-- 944-INVENTORY-BEGIN -->
| Name | File | Lines (all) | Handling / reason |
| --- | --- | --- | --- |
| `FsExclusiveView::PlaneView` | `src/app/depth_view.rs` | 930, 964 | D |
| `is_plane_view` | `src/app/plane_view.rs` | 12, 90, 891, 897, 904, 906, 919, 941, 945, 949, 962, 964, 994, 996, 1000 | A |
| `FsExclusiveView::PlaneView` | `src/app/plane_view.rs` | 17, 38, 56, 72, 97, 215, 227, 231, 242, 315, 406, 450, 508, 636, 672, 718, 760, 811, 851 | A |
| `plane_view_pose` | `src/app/plane_view.rs` | 121, 198, 313, 388, 819, 854 | A |
| `plane_view_anchor` | `src/app/plane_view.rs` | 16, 37, 115, 262, 264, 266, 391, 403, 428, 759, 806 | A |
| `plane_cover` | `src/app/plane_view.rs` | 308 | A |
| `PlaneCoverInput` | `src/app/plane_view.rs` | 422 | A |
| `last_drawn` | `src/app/plane_view.rs` | 8, 21, 449, 451, 511, 740, 749, 764 | A |
| `PlaneMaterial` | `src/app/plane_view.rs` | 458, 459, 479, 481, 482, 493, 495, 496, 507, 593, 599, 600, 628, 663, 708, 709 | A |
| `PlaneColorPhase` | `src/app/plane_view.rs` | 522, 523, 524, 603, 615 | A |
| `select_plane_material` | `src/app/plane_view.rs` | 473, 480, 494, 499 | A |
| `paint_plane_view` | `src/app/plane_view.rs` | 625 | A |
| `plane_frame_request` | `src/app/plane_view.rs` | 752 | A |
| `PlaneFillLockCandidate` | `src/app/plane_view.rs` | 11, 23, 32, 46 | A |
| `plane_cover` | `src/app/tests.rs` | 4099, 4110 | T |
| `plane_cover` | `src/displayed_image_transform.rs` | 1172, 1219, 1231, 1233, 1238, 1242, 1251, 1263 | B |
| `PlaneMaterial` | `src/displayed_image_transform.rs` | 1180, 1189 | B |
| `FsExclusiveView::PlaneView` | `src/export_dialog.rs` | 530, 543, 551, 568 | D |
| `is_plane_view` | `src/fs_exclusive_view.rs` | 37 | D |
| `FsExclusiveView::PlaneView` | `src/fs_exclusive_view.rs` | 38, 43 | D |
| `PlaneCoverInput` | `src/plane_view.rs` | 297, 305, 315, 324, 842 | B |
| `plane_effective_quad` | `src/plane_view.rs` | 62, 367 | B |
| `last_drawn` | `src/plane_view.rs` | 761, 771 | B |
| `PlaneMaterial` | `src/plane_view.rs` | 64, 247, 776, 777, 778, 780, 781, 790, 791 | B |
| `PlaneColorPhase` | `src/plane_view.rs` | 760, 770, 788 | B |
| `PlaneCoverInput` | `src/plane_view/precision_tests.rs` | 17, 20, 53, 81, 119, 145, 279 | T |
| `plane_effective_quad` | `src/plane_view/precision_tests.rs` | 54 | T |
| `PlaneMaterial` | `src/plane_view/precision_tests.rs` | 11, 39 | T |
| `PlaneCoverInput` | `src/plane_view/revision3_tests.rs` | 12, 44, 179 | T |
| `plane_effective_quad` | `src/plane_view/revision3_tests.rs` | 108, 390, 524 | T |
| `PlaneCoverInput` | `src/plane_view/revision_tests.rs` | 39, 40, 71, 95, 113, 144, 610, 641 | T |
| `plane_effective_quad` | `src/plane_view/revision_tests.rs` | 145, 374, 385, 392 | T |
| `PlaneMaterial` | `src/plane_view/revision_tests.rs` | 9, 56 | T |
| `plane_effective_quad` | `src/plane_view/spread.rs` | 286, 288 | B |
| `PlaneMaterial` | `src/plane_view/spread.rs` | 8, 149, 166 | B |
| `PlaneMaterial` | `src/plane_view/spread_reference.rs` | 4, 15 | T |
| `PlaneCoverInput` | `src/plane_view/spread_tests.rs` | 510, 705, 772 | T |
| `plane_effective_quad` | `src/plane_view/spread_tests.rs` | 334, 362, 448, 559 | T |
| `group 0 / material_bind` | `src/plane_view_wgpu.rs` | 728 | C: snapshot.material_bind |
| `plane_effective_quad` | `src/plane_view_wgpu.rs` | 251 | C |
| `PlaneMaterial` | `src/plane_view_wgpu.rs` | 160, 162, 165, 173, 176, 195, 221, 425, 426, 438, 439 | C |
| `group 0 / material_bind` | `src/plane_view_wgpu/export.rs` | 123 | C: snapshot.material_bind |
| `PlaneCoverInput` | `src/plane_view_wgpu/gpu_tests.rs` | 1134 | T |
| `plane_effective_quad` | `src/plane_view_wgpu/gpu_tests.rs` | 1019, 1039, 1173, 1180 | T |
| `PlaneMaterial` | `src/plane_view_wgpu/gpu_tests.rs` | 36, 86, 88, 104, 125, 815, 865, 993, 1131, 1336 | T |
| `is_plane_view` | `src/ui_dialogs/context_menu.rs` | 995, 1683, 2240 | D |
| `FsExclusiveView::PlaneView` | `src/ui_dialogs/context_menu/plane_copy_tests.rs` | 110, 177, 220, 242, 275, 280, 299 | T |
| `plane_view_anchor` | `src/ui_dialogs/context_menu/plane_copy_tests.rs` | 105 | T |
| `last_drawn` | `src/ui_dialogs/context_menu/plane_copy_tests.rs` | 180, 220, 249, 278, 281, 300 | T |
| `is_plane_view` | `src/ui_fullscreen.rs` | 15856, 16250, 26842, 26924, 29950, 30362, 31438, 31617, 39205, 40791, 43170, 43379, 43942, 45286, 47951, 49383, 50488, 61027, 61471, 62727 | A/D (T: test modules) |
| `FsExclusiveView::PlaneView` | `src/ui_fullscreen.rs` | 45583, 45589, 45594 | A/D (T: test modules) |
| `plane_view_pose` | `src/ui_fullscreen.rs` | 39179, 44781, 45572, 45625 | A/D (T: test modules) |
| `plane_view_anchor` | `src/ui_fullscreen.rs` | 44499, 44747, 45195, 45328, 45501, 45524, 45574, 45627 | A/D (T: test modules) |
| `plane_cover` | `src/ui_fullscreen.rs` | 20814, 20852, 30423, 30717, 30786, 39172, 44442, 44450, 44504, 44704, 44782, 45316, 45325, 45485, 45528, 45613, 49745, 49746, 49759, 49811, 49822, 49830, 49897 | A/D (T: test modules) |
| `PlaneCoverInput` | `src/ui_fullscreen.rs` | 20852, 45320, 45336, 45383, 45622 | A/D (T: test modules) |
| `last_drawn` | `src/ui_fullscreen.rs` | 49385, 55697 | A/D (T: test modules) |
| `PlaneMaterial` | `src/ui_fullscreen.rs` | 45490, 45512, 57072 | A/D (T: test modules) |
| `select_plane_material` | `src/ui_fullscreen.rs` | 49575 | A/D (T: test modules) |
| `paint_plane_view` | `src/ui_fullscreen.rs` | 49737 | A/D (T: test modules) |
| `plane_frame_request` | `src/ui_fullscreen.rs` | 61473, 62729 | A/D (T: test modules) |
| `PlaneFillLockCandidate` | `src/ui_fullscreen.rs` | 20819, 20853 | A/D (T: test modules) |
| `is_plane_view` | `src/ui_fullscreen/plane_view_tests.rs` | 176, 211, 258, 287, 332, 343, 357, 378, 425, 470, 504, 506, 510, 653, 676 | T |
| `FsExclusiveView::PlaneView` | `src/ui_fullscreen/plane_view_tests.rs` | 737, 879, 938, 980, 986, 1033, 1042 | T |
| `plane_view_pose` | `src/ui_fullscreen/plane_view_tests.rs` | 66, 89, 90, 168, 239, 254, 519, 575, 603, 655, 658 | T |
| `plane_cover` | `src/ui_fullscreen/plane_view_tests.rs` | 55, 833, 888, 899 | T |
| `last_drawn` | `src/ui_fullscreen/plane_view_tests.rs` | 737, 880, 943, 983, 990, 996, 1031, 1034, 1043 | T |
| `PlaneColorPhase` | `src/ui_fullscreen/plane_view_tests.rs` | 737, 941 | T |
| `select_plane_material` | `src/ui_fullscreen/plane_view_tests.rs` | 700, 712, 728 | T |
| `plane_frame_request` | `src/ui_fullscreen/plane_view_tests.rs` | 1014, 1028, 1038, 1054 | T |
| `FsExclusiveView::PlaneView` | `src/ui_fullscreen/plane_view_tests/gpu_tests/additional_coverage.rs` | 22, 328, 350, 587 | T |
| `plane_view_pose` | `src/ui_fullscreen/plane_view_tests/gpu_tests/additional_coverage.rs` | 132, 141, 210, 238, 264, 284, 429, 560 | T |
| `plane_cover` | `src/ui_fullscreen/plane_view_tests/gpu_tests/additional_coverage.rs` | 453, 496 | T |
| `last_drawn` | `src/ui_fullscreen/plane_view_tests/gpu_tests/additional_coverage.rs` | 26 | T |
| `PlaneColorPhase` | `src/ui_fullscreen/plane_view_tests/gpu_tests/additional_coverage.rs` | 329, 351, 588 | T |
| `select_plane_material` | `src/ui_fullscreen/plane_view_tests/gpu_tests/additional_coverage.rs` | 319, 343 | T |
| `is_plane_view` | `src/ui_fullscreen/plane_view_tests/gpu_tests/revision2_input_tests.rs` | 467, 630, 638, 1026, 1059, 1267 | T |
| `FsExclusiveView::PlaneView` | `src/ui_fullscreen/plane_view_tests/gpu_tests/revision2_input_tests.rs` | 6, 11, 18, 392, 770, 909, 991, 1091 | T |
| `plane_view_pose` | `src/ui_fullscreen/plane_view_tests/gpu_tests/revision2_input_tests.rs` | 270, 272, 398, 414, 431, 434, 526, 582, 680, 692, 808, 818, 929, 998, 1006, 1010, 1030, 1076, 1127, 1179, 1259 | T |
| `plane_view_anchor` | `src/ui_fullscreen/plane_view_tests/gpu_tests/revision2_input_tests.rs` | 765 | T |
| `plane_cover` | `src/ui_fullscreen/plane_view_tests/gpu_tests/revision2_input_tests.rs` | 280, 400, 444, 1101 | T |
| `plane_effective_quad` | `src/ui_fullscreen/plane_view_tests/gpu_tests/revision2_input_tests.rs` | 285, 454 | T |
| `last_drawn` | `src/ui_fullscreen/plane_view_tests/gpu_tests/revision2_input_tests.rs` | 18, 360, 494 | T |
| `plane_frame_request` | `src/ui_fullscreen/plane_view_tests/gpu_tests/revision2_input_tests.rs` | 858 | T |
| `PlaneFillLockCandidate` | `src/ui_fullscreen/plane_view_tests/gpu_tests/revision2_input_tests.rs` | 730, 734 | T |
| `is_plane_view` | `src/ui_fullscreen/plane_view_tests/gpu_tests/revision_input_tests.rs` | 198 | T |
| `FsExclusiveView::PlaneView` | `src/ui_fullscreen/plane_view_tests/gpu_tests/revision_input_tests.rs` | 42, 297 | T |
| `plane_view_pose` | `src/ui_fullscreen/plane_view_tests/gpu_tests/revision_input_tests.rs` | 90, 172, 210 | T |
| `plane_view_anchor` | `src/ui_fullscreen/plane_view_tests/gpu_tests/revision_input_tests.rs` | 40, 287 | T |
| `plane_cover` | `src/ui_fullscreen/plane_view_tests/gpu_tests/revision_input_tests.rs` | 36, 88, 149, 159, 187, 202, 221, 240, 254, 275, 308, 324, 330, 367, 371, 381, 383, 392, 400, 414, 426, 430, 442, 454, 477, 482, 494, 510, 515 | T |
| `last_drawn` | `src/ui_fullscreen/plane_view_tests/gpu_tests/revision_input_tests.rs` | 301 | T |
| `PlaneMaterial` | `src/ui_fullscreen/plane_view_tests/gpu_tests/revision_input_tests.rs` | 6 | T |
| `is_plane_view` | `src/ui_fullscreen/plane_view_tests/gpu_tests/spread_input_tests.rs` | 82, 934, 1020 | T |
| `FsExclusiveView::PlaneView` | `src/ui_fullscreen/plane_view_tests/gpu_tests/spread_input_tests.rs` | 68, 117, 160, 178, 192, 262, 269, 311, 659, 668, 676, 711, 753, 920, 966, 981 | T |
| `plane_view_pose` | `src/ui_fullscreen/plane_view_tests/gpu_tests/spread_input_tests.rs` | 486, 530, 960 | T |
| `plane_view_anchor` | `src/ui_fullscreen/plane_view_tests/gpu_tests/spread_input_tests.rs` | 28, 57, 79, 85, 115, 191, 351, 377, 735, 872, 914, 932, 979, 1000, 1056, 1082 | T |
| `plane_cover` | `src/ui_fullscreen/plane_view_tests/gpu_tests/spread_input_tests.rs` | 325, 391, 461, 480, 505, 769 | T |
| `PlaneCoverInput` | `src/ui_fullscreen/plane_view_tests/gpu_tests/spread_input_tests.rs` | 462, 505, 770 | T |
| `last_drawn` | `src/ui_fullscreen/plane_view_tests/gpu_tests/spread_input_tests.rs` | 161, 196, 262, 274, 284, 314, 659, 668, 676, 711, 757 | T |
| `PlaneMaterial` | `src/ui_fullscreen/plane_view_tests/gpu_tests/spread_input_tests.rs` | 179 | T |
| `PlaneColorPhase` | `src/ui_fullscreen/plane_view_tests/gpu_tests/spread_input_tests.rs` | 161, 179 | T |
| `plane_frame_request` | `src/ui_fullscreen/plane_view_tests/gpu_tests/spread_input_tests.rs` | 208, 288, 359, 663, 680, 714, 898 | T |
| `is_plane_view` | `src/ui_fullscreen/plane_view_tests/gpu_tests/tilt_input_tests.rs` | 130, 147, 165, 234, 267, 294, 334, 337, 433, 495, 542, 570, 608, 619, 657, 735, 755, 917 | T |
| `FsExclusiveView::PlaneView` | `src/ui_fullscreen/plane_view_tests/gpu_tests/tilt_input_tests.rs` | 54, 60, 66, 791, 867 | T |
| `plane_view_pose` | `src/ui_fullscreen/plane_view_tests/gpu_tests/tilt_input_tests.rs` | 82, 135, 218, 270, 315, 431, 528, 566, 614, 652, 825, 835, 892 | T |
| `plane_view_anchor` | `src/ui_fullscreen/plane_view_tests/gpu_tests/tilt_input_tests.rs` | 522, 785 | T |
| `plane_cover` | `src/ui_fullscreen/plane_view_tests/gpu_tests/tilt_input_tests.rs` | 171, 523 | T |
| `last_drawn` | `src/ui_fullscreen/plane_view_tests/gpu_tests/tilt_input_tests.rs` | 69 | T |
| `plane_frame_request` | `src/ui_fullscreen/plane_view_tests/gpu_tests/tilt_input_tests.rs` | 914 | T |
| `is_plane_view` | `src/ui_fullscreen/plane_view_tests/gpu_tests/transition_and_click_tests.rs` | 140, 199, 224 | T |
| `FsExclusiveView::PlaneView` | `src/ui_fullscreen/plane_view_tests/gpu_tests/transition_and_click_tests.rs` | 48 | T |
| `plane_view_pose` | `src/ui_fullscreen/plane_view_tests/gpu_tests/transition_and_click_tests.rs` | 77, 204, 208 | T |
| `plane_view_anchor` | `src/ui_fullscreen/plane_view_tests/gpu_tests/transition_and_click_tests.rs` | 41 | T |
| `last_drawn` | `src/video/native_presenter/render_core.rs` | 2308, 2311, 2914, 2919, 2926, 2931, 2933, 2934, 2938, 2939, 2946, 2952, 2955, 2960, 2964, 4772, 4773, 4774, 4775, 4776, 4777, 4780, 4782, 4783, 4784, 4785, 4786, 4787, 11129, 11132, 11239, 11240, 11242, 11243, 11244, 11245, 11246, 11247, 11248, 11249, 11250, 11251, 11252, 11967, 11971, 12620, 12624, 12798, 12914, 13092, 13147, 13178, 13187, 13202, 13775, 13791, 13807, 13821, 13827, 13840, 13859, 13863, 13877, 13887, 13896, 13905, 13932, 13954, 14012, 14014, 14838, 14841, 14842, 14843, 14844, 14845, 14846, 14847, 14848, 14849, 14850, 14851, 14954, 14962, 14969, 14979, 15016, 15024, 15031, 15041, 15108, 15110, 15131, 15141, 15152, 15160, 15167, 15280, 15289, 15300, 15515, 15784, 16035, 16036, 16037, 16038, 16039, 16040, 16041, 16042, 16043, 16044, 16045, 16134, 16135, 16136, 16138, 16139, 16140, 16141, 16142, 16143, 16144, 16145, 16146, 16161, 16163, 17199, 17240, 17628, 17634, 17973, 18721, 21554, 21569, 21584, 21624, 21645, 21660, 21680, 21716, 21718, 21768 | U |
| `FsExclusiveView::PlaneView` | `src/vram_budget.rs` | 158, 179 | D |

Search-hit lines: 723; grouped rows: 114 (including direct group-0 binds).
<!-- 944-INVENTORY-END -->

#### §8.1 追加: 許可の投影の経路

| File / functions (定義行) | 扱い・理由 |
| --- | --- |
| `src/ui_fullscreen.rs` — `current_permitted_paged_composition`:50948, `project_permitted_paged_composition`:50956 | 現在のbase構成に現在ownerの許可を投影する共通の照会。anchor・入口・coverと描画で共有。retain/pollなし |
| `src/app/book_composition_permission.rs` — `binding_is_valid_for`:377, `current_book_presentation_target_allowed`:716, `compute_book_presentation_decision_from`:773, `decision_from_occurrences`:427 | bind後を読み取りだけで先読みする。旧bindingを読まず、未bindingのforkの写しは維持。receipt/demandを変更しない |
| `src/ui_fullscreen.rs` — `resolve_book_fullscreen_presentation`:50970, `pending_book_mode_surface`:51003 | 描画ownerがmode transitionと需要の保持を行った後、同じprojectorを使う。continuousの既存経路は維持 |
| `src/app/book_composition_permission.rs` — `retain_book_presentation_demand`:653, `bind_book_presentation_demand`:647 | 既存の需要取得・poll・世代/context不一致の退役境界。anchorからは呼ばない |
| `src/app/plane_view.rs` — `plane_view_anchor`:262, `plane_view_anchor_for_composition`:266, `plane_view_entry_allowed`:319, `plane_single_page_is_current`:294 | Singleは実際のitem、Spreadは許可後の左右のidx/item/role、無表示はUnavailable。entryは許可後のページだけを判定 |
| `src/ui_fullscreen.rs` — `plane_cover_input_for_canvas`:45316, `plane_cover_record`:45485, `publish_plane_spread_cover`:45509 | 同じ許可後のanchorを照合して記録。Singleの実ページとnavigationのidx所有者を区別し、現在passの配置を組み立てる |
| `src/ui_fullscreen.rs` — `paged_draw_materialization_demand`:50925 | 描画の前の需要も同じprojectorを使い、許可後のSingle/Spreadと一致させる |


### 関連テストの失敗 7 件の修正 (2026-12-04)

設計担当から、`214ae795f` の実装と `352e8dfa4` の型・借用エラー修正の後、共有runnerで
関連800件中793件成功・7件失敗との結果を受領した。以下はその失敗に対する実装記録であり、
独立レビューの記録ではない。こちらではcargoのビルド・テスト・check・clippyを実行しておらず、
修正後の再実行・成功判定は共有runnerへ引き継ぐ。コミットも行わない。

| 件 | 失敗した試験 (識別できる短縮名) | 判定 | 原因と修正・維持した検査 |
| --- | --- | --- | --- |
| 1 | `plane_tilt_uniform_appends_three_columns_and_does_not_change_fill_or_output_mapping` | 試験 | 16vec4の後ろに10個追加する設計への追従漏れ。長さを26へ変更し、先頭16の既存列・tilt flag・fillを従来以上に検査する。追加8個のページ値が既存の対応値と一致し、2個の有効フラグ/白紙値が0であることも検査。出力時はflagとmapping以外の全26要素を保存し、mappingの具体値も確認する |
| 2 | `spread_plane_rounding_error_stays_in_spread_margin_for_all_stages` | 試験 | 両ページへ幅/高さ0.0002の極細trimを適用したfixtureで、Texelsの1画素帯の確保とページごとのcontain/高さの差により、縦の共通範囲が空になる。固定のJoined構成でも描画QはNoneになり、Autoのk_fill=0が正しい。全ケース非空Qとしてunwrapした前提を修正。各slotのsupportがあることを確認して符号付きのQ境界4つを作り、空でもδ=8の全辺比較を続ける。空ケースは極細trim・各supportが1物理画素・共通縦範囲非正・quad=Noneを確認し、全3レンズで描画paramsまで通してfill/kが0になることを検査。ケースのskip・δ拡張はしない |
| 3 | `plane_spread_gpu_slots_match_cpu_across_spine_gap_and_output` | 実装 (数値評価) | 見開きの等立体角のcamera評価も、既存の傾け経路と同じ半角恒等式へ変更。asin→sin/cosの独立した近似を介さず、source/paintの有効性判定へ渡すqを安定して計算する。CPU参照も同じ評価条件の共有helperへ揃える。単ページ・白紙のexact-identity経路と既存の傾け経路は維持。背景/左右の画素のassert・許容値は変えず、失敗時のlens/strength/p/qを追加する。GPUの失敗画素の位置の特定と修正効果は下記のとおり再runner待ち |
| 4 | `plane_spread_captured_holdover_and_missing_companion_clear_output_for_whole_unit_2d` | 試験 | holdoverの直接passがtime=Noneでeguiのpredicted_dt(f32)を加え、その後の直接paint helperが未加算のApp counter由来のf64時刻に戻っていた。holdoverとhelperの両方をRootDepthViewerと同じcounter加算→counter/60の時計へ統一。holdover/片側欠落でlast_drawn=None・出力不可・全体2Dの検査は維持 |
| 5 | `plane_spread_current_rotation_trim_resize_and_deferred_merge_share_frozen_cover_input` | 試験 | `Context::set_pixels_per_point(1.25)` はモニターDPI変更ではなくUI zoomの予約。vendor eguiのbegin_passが次passのscreen_rectを旧viewport×旧新zoom比へ置き換えるため、参照だけが1200×760、handlerは旧1093×614の縮尺という異なるcanvasになっていた。RawInputのROOT viewportのnative_pixels_per_point=1.25を渡すfixtureへ修正し、ui.max_rect・実handler canvas・pppの完全一致を追加。凍結したrotation/trim/layout基準/material/Q構成も検査し、layoutと現在rotation/trimを書き換えてから遅延適用する検査は維持。設計§4.3・§7では同じ現在passのcanvasから作った値が正しく、製品側の凍結処理の変更は不要 |
| 6 | `plane_spread_final_cover_supplement_is_retained_by_capture_copy_and_export` | 試験 | viewerの作成後、fixtureがitemsとitems_generationを直接差し替えて旧idxの素材を残した。前回のfinal pipelineだけの退役は不十分で、a95704729の共有runnerでは799/800成功・この試験がedit_resultの旧identityで失敗したとの報告を受けた。cacheを個別に消す処置を外し、本番の軽量items置換と同じinstall_new_items→invalidate_idx_state_and_queuesをfixtureの共通入口にした。items/metadata/thumbnailsと世代の採用後、旧idxのcache・キュー・pendingをまとめて退役してから新素材をseedする。白紙fixtureも同じ入口へ揃える。debug assertと表紙の役割・snapshot・capture/export・identity終了の検査は維持。製品コードは変更しない |
| 7 | `plane_spread_pdf_pending_pair_uses_matching_geometry_or_whole_unit_2d_and_refreshes_record` | 試験 | 既定の1093×614のviewerでは新しい819px rasterが表示需要の90%を満たしており、追加要求が無いのが正常。不足する1600×1200のviewerを用意し、実targetに対して819pxが90%未満とassertした上で、現在rasterの寸法から決まる正確な(page=1,target)の要求を検査する。Pageの前素材の再利用・Originalの全体2D・次の採用時の記録更新という既存の目的も維持 |

**3の証拠の範囲**: shaderの`page_point`、CPUの`texture_point`/`spread_reference::sample_point`の
paint・crop・coverage/material・半開区間の条件は同じ意味で、報告の画素は背景との境界の食い違い。
`k=0.2100000083`、候補の画素中心`p=(23.5,24.5)`を式で計算すると、倍精度の三角式は
`q=(22.4611885127,23.9966583515)`、f32の半角式は`q=(22.4611854553,23.9966564178)`で、
どちらもページ上端24の約0.00334物理画素外にある。GPUの色`[66,0,50,255]`は左素材の上端付近と整合する。
受領ログには失敗座標がないため、この座標とasin/cos近似の対応づけは**source/数値からの推定**であり、
GPUでその位置を再観測した結果ではない。修正後の厳密な背景/ページ判定は同じGPU試験で再確認する。
半角式は実数上は既存式と同一であり、判定の許容帯や境界の移動は加えていない。

**6の再修正で確認した本番の境界**:
通常フォルダの採用は`start_loading_items`→`start_loading_items_inner`→`install_loading_items_inner`
(`src/app.rs:46195`、`46543`、`46615`)へ進み、`install_new_items_inner`でitemsを採用する
(`47057`)。その同じ採用処理内で`edit_result_cache.clear()`と
`clear_all_final_pipeline_caches(ItemsChanged)`を行い(`47328`〜`47344`)、ローカル補正/inpaintのpendingもcancelする。
したがって、この通常フォルダ採用の完了後もedit_resultが残るという根拠はなく、今回の残留はその境界を通さないfixtureによるもの。

軽量のitems置換を行う本番の`install_zip_current_level`も、`install_new_items`に続けて
`invalidate_idx_state_and_queues`を呼ぶ(`src/app.rs:43578`、`43581`)。
`install_new_items_inner`はitems/metadata/thumbnailsと世代をまとめて更新し、世代更新はFS cache/pending/backlogのownerにも反映する
(`48338`、`48200`〜`48260`)。共通idx無効化入口(`50499`)は、旧idxの要求/キュー、回転・寸法・補正・AI・
edit_result・final pipeline・FS表示cache等を退役し(`50545`〜`50568`を含む)、FS/AI/inpaint等のpendingをcancelする。
fixtureの`install_folder_pages`はこの本番で使われる2つの入口を同じ順で呼ぶ。個別cacheの列挙や世代の手動加算をfixtureに持たず、
metadata/thumbnailsの手動再構築も採用入口へ任せる。変更は表紙/白紙の2fixtureとこの記録だけで、
detachedの述語・共有cacheの所有・製品の無効化処理は変更しない。今回の再修正もcargoのビルド・テストは未実施。

**実装の同型経路の確認**: 3は画面callbackとworker出力が同じPLANE_SHADERを使うこと、
`stable_equisolid`の条件が実際の見開きまたは従来の非恒等tiltだけであることを確認。
単ページ/白紙はslots.x=0のため従来の恒等tilt経路を保ち、非恒等tiltの半角式も変更しない。
GPU試験内のcamera参照7箇所のうち実見開き2箇所を`camera_point_for_spread`へ揃え、単ページ5箇所は維持した。
等距離・立体射影、slotごとの逆写像/微分/所有、bind group、last_drawn/出力要求の寿命は変更していない。
試験fixtureの同型経路として、4の直接paint helperの呼出先、6の白紙のitems置換、
7のPage/Original両方と90%判定・PDF需要の入口も確認した。

変更ファイル: `src/plane_view/tilt_tests.rs`、`src/plane_view/spread_tests.rs`、`src/plane_view.rs`
(CPU参照)、`src/plane_view_wgpu.rs`、`src/plane_view_wgpu/gpu_tests.rs`、
`src/ui_fullscreen/plane_view_tests/gpu_tests/spread_input_tests.rs`、この文書の§13。
個別nextest filterは上の追加試験表の同名のものを使う。1の既存試験は
`test(=plane_view::tilt_tests::plane_tilt_uniform_appends_three_columns_and_does_not_change_fill_or_output_mapping)`。
製品コードを変更した3に加え、既存の単ページ/傾け/白紙と画面・出力の回帰filterも設計担当のrunnerへ引き継ぐ。
最終の引数なし`cargo fmt`と`git diff --check`は成功。修正後のcargoビルド・テストは未実施。

### 独立実装レビューの指摘への対応 (2026-12-04)

#### 許可済みの表示単位を共通にする

`current_permitted_paged_composition` をui_fullscreenの構成解決の隣に置き、
現在のbase構成と許可マスクの投影を `project_permitted_paged_composition` にまとめた。
anchor、入口、公開するSingle/Spreadの記録、cover input、描画側の
`resolve_book_fullscreen_presentation` とmaterialization需要が同じ投影を使う。
直前のlayoutからidentityを作る経路は追加しない。
Hiddenの左右どちらが残ってもSingleのitemは実際に描くページとし、
`fs_idx` は元のnavigation所有者を維持する。Singleの記録・回転/trim・singleton配置と
素材の継続判定も、navigation所有者と実際のページを区別する。
Checking/Hidden、またはNavigationが1件も残らない投影は `PlaneUnitIdentity::Unavailable`
とし、入口は既存のNotImage、前の有効なanchorとの不一致で魚眼を退役させる。
単ページの傾けにはSpreadの記録を要求しない従来の条件を保つ。

副作用を持つ `resolve_book_fullscreen_presentation` はanchorから呼ばない。
需要のretain/bind/pollとmode transitionは元の描画側の入口に残した。
新しい許可reader `current_book_presentation_target_allowed` はメモリ上のreceiptと
candidateの有無だけを読み、需要の取得・保持・poll・キャンセル・ownerのbindをしない。
構成の取得は旧anchorと同じ既存resolverを使う。navigation/topologyのmemo更新と
`spread_shift.resolve` に伴う既存の表示単位の無効化は維持し、今回追加した許可投影は読み取りだけにする。
itemsの世代/contextが変わって描画ownerのbind前の場合は、旧bindingのreceiptを読まず、
bind後と同様にreceiptなしとして判定する。未bindingのforkのAllowed/AbsentArchiveの写しは保持する。
permission不要の画像はretain前でも許可でき、PDF/ZIPの未取得receiptはCheckingになる。
このreaderは既存の判定本体を共有し、古いreceiptやdemandを実際に退役する所有境界は変えない。
bindingの有効性を `ViewerPresentationPermission::binding_is_valid_for` に集約し、`bind` の破棄条件と読み取りの参照条件で共有した (挙動・状態は維持)。直接の小試験で一致・context/世代不一致・未bindingのforkとreceipt/lifetimeの保持・退役を検査する。filter: `test(=app::book_composition_permission::tests::presentation_binding_validity_preserves_current_and_fork_receipts_and_retires_stale)` (cargoのビルド・テストは未実施)。

試験は左右Hiddenの実描画・Singleのcover/snapshot、Hiddenの動画相当の相方を入口判定から外した傾け入力、
Single↔Spreadの許可変更によるanchor変更と終了、Checking/Hiddenの入口拒否と終了を検査する。
照会の繰り返しがdemand数・pending target・Checkingのcorrelationを変えず、
描画resolverも同じ単位を不許可にすることを検査する。
旧世代Hidden画像/Allowed PDFのreceiptを残したfixtureで、現在世代の判定と旧receiptの不変性も検査する。
新しいPDF fixtureは `install_new_items` → `invalidate_idx_state_and_queues` を通し、
ready viewerの旧idx素材を退役してからPDF rasterと素材を入れる。
同型経路としてwheel/drag/click/fill-lock/outputのanchor照合、単ページと見開きの公開・採用、
通常のpermission-free画像・qualified候補・世代変更・forkの未bindingの写しを確認した。
detachedの述語・viewport・入力配送・終了経路・cacheの所有は変更していない。

**P2の新規2試験の素材登録失敗への修正 (2026-12-04)**:
判定は**試験fixtureの誤り**。両試験の `extracted_permission_spread` は、Hidden/Checkingの設定と
composition serviceの設置より前に `register_page` を呼ぶ。許可の投影による素材拒否ではない。
同helperは全itemsをPDFへ置換した後、`fullscreen_idx=Some(0)` のまま1件ずつ
合成したStaticPdfの完了を投入していた。1件目の `poll_prefetch` の採用後は
`update_prefetch_window` がまだ素材のない2件目を通常ロードする (`src/app.rs:103574`、`86825`、`86967`)。
`PdfRerenderRequestProbe` が止めるのは再レンダのdispatch (`86680`) だけで、初回ロード
(`start_fs_load_with_priority`、`85734`の別probe境界) は実在しないfixtureのPDFを読もうとする。
そのFailed完了 (`85949`) を次のpollが受け取ると、同idxのbacklogを置き換える規則
(`enqueue_fs_upload_result_for_generation`、`94156`) により、手動投入したStaticPdfを上書きできる。
その場合はraw sourceがなく、`assemble_edit_result_pixels` (`93379`) → `ensure_edit_result_pixels` →
`ensure_final_composite_texture_impl` → `ensure_final_composite_material` がNoneを返す。
受領したログには失敗時のpage番号がないため、実行中のpage番号/完了順は未観測だが、
この競合とNoneへ至る経路をコードで特定した。

fixtureの素材準備中は表示対象を持たせず (`fullscreen_idx=None`)、両ページのraster・素材の登録が
終わってから、従来どおりのExtracted/Paged/Ltr/anchor=0を公開する形へ揃えた。
各完了の採用後、初回ロードのpendingとbacklogが空で、指定した317×409のraw sourceがあることを
assertしてから、元の `register_page` を呼ぶ。タイミング待ち、再試行、Noneの許容、個別cacheの消去は足さない。
既存のHidden左右・Checking/Hidden・傾け・許可変更・旧世代receiptの検査は維持する。
同じhelperを使う許可投影5試験すべてに修正と準備条件の検査が適用される。
他の `install_pdf_page` のfixtureはページごとにitemをPDFへ変えてから投入しており、
未投入の2ページ目まで先にPDFへ変える今回の構築順とは異なることもコードで確認した。
製品の許可投影・2D/捕捉時の再描画・PDF需要・先読みの処理は変更しない。
再実行は§13の追加試験表にあるP2の5件のfilter (特に今回失敗した2件の同名filter) を用い、成功判定は共有runnerへ引き継ぐ。
この修正の変更ファイルは `src/ui_fullscreen/plane_view_tests/gpu_tests/spread_input_tests.rs` とこの文書の§13。
この修正でも引数なしの `cargo fmt` と `git diff --check` は成功。
cargoのビルド・テスト・check・clippyとコミットは行っていない。

#### 等立体角の表示の種類ごとの契約

§9に、単ページ/白紙付きの従来演算を維持し、見開きは半角式を使う契約と理由を記載した。
shader/CPUの製品の式は変更しない。新しい試験は先頭16vec4が完全に同じuniformを用意し、
canvas=144×96、中心=(72,48)、p=(23.5,24.5)、k=0.209319979のCPU参照で
従来式のq.yがページ上端24より小さく、半角式は24になることと、厳密な所属の違いを検査する。
GPUでは製品shaderを複製/書換えせず、textureを使わない独立のWGSL参照を2式それぞれに用意し、
同じ境界と隣接画素のページ/背景の所属を青成分で完全一致させる。
単ページ/白紙付きは全画素RGBA一致、境界から離れた内外はCPU/GPU・表示の種類間で一致を要求する。
GPUの三角関数の近似がCPUとbit一致することや、全adapterで表示の種類間の差が必ず現れることは要求しない。
境界の許容帯・色の許容幅を足さず、各式の契約を検査する。
画面/worker出力の共通shader、既存の非恒等tiltの半角式、等距離/立体射影は維持する。

#### 追加試験と引き継ぎ

すべて既存の `gpu_tests` 配下に置き、nextestの `test-group gpu` が適用される。

| 試験 | nextest filter |
| --- | --- |
| 左右HiddenのSingle・entry・実描画・cover/snapshot | `test(=ui_fullscreen::plane_view_tests::gpu_tests::spread_input_tests::plane_permission_projected_single_uses_visible_item_for_anchor_entry_and_actual_paint)` |
| 許可のSingle↔Spreadと前の魚眼の終了 | `test(=ui_fullscreen::plane_view_tests::gpu_tests::spread_input_tests::plane_permission_single_spread_mask_changes_retire_the_old_projection)` |
| Hiddenの相方を除いて単ページの傾けを開始 | `test(=ui_fullscreen::plane_view_tests::gpu_tests::spread_input_tests::plane_permission_hidden_animated_companion_allows_visible_single_tilt)` |
| Checking/Hiddenのanchor・入口・描画と照会の不変性 | `test(=ui_fullscreen::plane_view_tests::gpu_tests::spread_input_tests::plane_permission_checking_and_hidden_produce_no_anchor_without_mutating_permission_demand)` |
| 世代変更前のreceiptを再使用/変異しない | `test(=ui_fullscreen::plane_view_tests::gpu_tests::spread_input_tests::plane_permission_stale_generation_receipts_are_ignored_without_retaining_new_demand)` |
| 等立体角・k>0のSingle/白紙/Spreadの厳密な境界契約 | `test(=plane_view_wgpu::gpu_tests::plane_equisolid_gpu_boundary_contract_preserves_single_white_and_spread_evaluations)` |

変更ファイルは `src/app/book_composition_permission.rs`、`src/app/plane_view.rs`、
`src/plane_view.rs`、`src/ui_fullscreen.rs`、
`src/ui_fullscreen/plane_view_tests/gpu_tests/spread_input_tests.rs`、`src/plane_view_wgpu/gpu_tests.rs`、
`docs/display-pipeline.md`、この文書の§9・§13。
§8.1の全出現表を更新し、許可の投影と需要の所有境界の表を追加した。
UI文字列の変更なし。cargoのビルド・テスト・check・clippyは実行せず、共有runnerへ引き継ぐ。
既存の関連filterと許可/構成の回帰filterも、同じsourceで確認を依頼する。
許可の回帰は `test(/^app::book_composition_permission::tests::/)`、
新規の許可投影5試験は `test(/^ui_fullscreen::plane_view_tests::gpu_tests::spread_input_tests::plane_permission_/)`
でまとめて選べる。引数なしの `cargo fmt` と `git diff --check` は成功。

## 14. テスト

- **配置の関数**: 括り出した `resolve_spread_page_transforms` が、`Texels` で今の 2D の見開きの描画と同じ矩形を返すこと (LTR / RTL、高さ揃えあり / 原寸、
  90 度回転、表示トリム・content bbox、間隔 0 / 最大、Z の確定中の間隔の拡大、captured の再描画、通常の描画のサムネイルへの fallback、初期配置中の fallback)。
  2D の見開きの既存の試験・スナップショットが変わらないこと。`Proportional` で丸めの段が無く、pan について平行移動・倍率について 1 次式であること、
  返す背が位置合わせの後の paint の内側の辺と一致すること (R2 の例: 251×250 と 252×250、倍率 0.4、中心 x=500、間隔 10 で、背が描画の間隔と一致する)。
  連続と量子化の差が §7 の `δ` 以内であること (段ごとの丸めの最大量の試験)。
- **shader**: naga の parse / validate。単ページで 2 つ目のスロットと白紙を使わないとき今と同じ値。見開きで、`q` が左・右・背・外のときの色と有効性。
  境目の 2×2 で微分が飛ばないこと。CPU 参照式との一致。案 Y の 2 枚の bind (単ページのダミー) / 案 X のアトラスの範囲。
- **`Q` と覆う計算**: `Joined` の見開きで `Q` が長方形の和の中にあること、部分素材で内側がわずかでも欠ける (1/64 物理画素より細い帯を含む) ときは `Only` になり、倍率を変えても組み立て方が変わらないこと、`Only` のページの選び方が連続の配置と `Texels` の配置で同じになること (R3 の例: 原寸、倍率 0.4、左 103×99・右 100×100、左の内側 1 画素を coverage から外す)、同じ面積で左、縦の共通範囲が空のときの代わりの `Q`、crop の内側の端と coverage の端が一致するが source の外端に届かない部分素材は `Only` になること (R4 の例)、完全な素材で内側をトリムしたページは `Joined` で、`Texels` の描画でも背の手前に欠けが無いこと、
  左右別のトリムで上下端がずれるとき。覆う最小の倍率の 1 次式、レンズの中心が左・右・背のときに中心の下の点が動かないこと、分割と合算の一致、
  最小の重なりの制約を 1 回だけ適用し layout で再クランプしないこと、見開きの `δ` の総誤差の試験。
- **予測と実適用**: 同じ pass の「通常ズーム → 入場」、resize、描画後の遅延適用で、記録を取り直さず同じ `PlaneCoverInput` を使うこと。記録が無い・anchor が違う frame で量を使わないこと。
  回転・表示トリムを記録からではなく今の pass から組み立てること (前の frame の後に回転を変えた場合)。
- **基準点**: レンズの中心が左ページ・右ページ・背・上下の余白・原寸で空いた角・部分素材の欠けた所にあるとき、それぞれ定義どおりの点が動かないこと。
  背の中では中心線がカーソルへ寄らないこと。左右の境界をまたぐ分割と合算の一致。
- **重なり**: 間隔 0 で `q` がちょうど共有の辺にあるとき右のスロット、白紙付き単ページで自由回転のページが白紙に重なる所はページの色になること。
- **傾けの入場**: 見開きの記録が無い押下で傾けの所有を取らないこと。
- **identity**: 読む方向の変更・ずらし・単ページ ↔ 見開き・表紙の扱いの変更・左右の入れ替わりで終わること。直前の表示の組ではなく今の構成から anchor を作ること。
- **入る・抜ける**: 入場の frame と抜けた frame で、各ページの描画の矩形が 2D と同じであること (跳ばない)。準備待ちで 2D に戻る frame も同じ。
- **準備待ち**: 片側の登録待ちで、全スロットの前の素材の配置枠が一致すれば魚眼、1 つでも違えば見開き全体を 2D、次の pass を要求すること。片側の読み込み中・`NativeOnly` で 2D、PlaneView は続くこと。
  2D で描いた frame で `last_drawn = None`、出力しないこと。PDF の需要が今の素材の左右の配置枠から作られること。
- **資源**: スロットごとの写しの照合 (案 X はアトラスの鍵)、2 つの context が同時に見開きの魚眼を持ち互いを変えないこと、3 世代以上の保持と終了後の要求だけの保持を会計が重ねずに数えること。
- **白紙**: 白紙付き単ページの魚眼で白紙が描かれ、自由回転・覆う計算・公開 (`Single`) が今のままであること。
- **入口**: 片側が動画・音声・アニメーションで弾くこと。Z・連結読みで弾くこと。今の単ページの入口が変わらないこと。
- **出力**: 見開きの snapshot からの Ctrl+S・コピー・Ctrl+E の画素が画面の uniform と同じ式であること (添えた表紙を含む場合を含む)。
- 既存の単ページの魚眼・傾け・3D 写真のテストを弱めない。GPU を使う試験は `test-group gpu`。

## 15. 文書

この設計書、[fisheye-plane-view-plan.md](fisheye-plane-view-plan.md) §1 の「含めない」表 (見開き) への注記、[display-pipeline.md](display-pipeline.md) の PlaneView 節、
[ui-responsiveness.md](ui-responsiveness.md) の魚眼の節、マニュアル (魚眼の説明に見開き)、CHANGELOG の下書き、[detached-rework-plan.md](detached-rework-plan.md) §11 の記録。

## 16. 独立設計レビュー

### R1 (2026-12-03、GPT-6.1 Sol / xhigh / read-only、session `01a23b9e-541e-7d92-ba65-9ea8acc8bf57`、対象 `f5399dc66` = 改訂 1)

判定 REVISE。§2 の今の経路の説明はコードで確認された。同じ queue の投入順序は妥当 (UI 中の submit の後に egui の frame の submit)。
detached の憲法上は、既存の持ち主の中の構造上の追加であることに同意。指摘と改訂 2 での扱い:

| 指摘 | 扱い |
| --- | --- |
| P1-1 抜けるときに一定の間隔へ戻り、ページが跳ぶ | 方式を変更 (§3.1)。配置を毎 frame 2D と同じ関数で決め、間隔は常に画面上で一定 |
| P1-2 正規化した板から配置を作り直す基準が足りない・丸めに依存 | 板をやめた。2D の配置を純粋な関数に括り出し、記録は受理済みの素材の記述と素材から決まる入力だけ (§4.3) |
| P1-3 合成の UV 式がトリムを二重に適用する | 合成で配置を焼き込まない。各スロットは今の単ページと同じ paint・crop の逆写像 (§3.2) |
| P1-4 `Q` が背を含み、16 条件の前提が崩れる | 背 `G` を独立に定義し「背を除く余白なし」へ名付け直し、`Q ⊆ support ∪ G ∪ support` の条件と代わりの `Q` を定めた (§7) |
| P2-5 今の identity を直前の表示を優先する関数から作る循環 | 今の構成から作る (§4.1) |
| P2-6 通常ズームのパン制限が一定の間隔を前提にする | 間隔は一定のままなので前提が成り立つ。Ctrl+Shift の遷移は同じ入力の連続の配置で制約を求め、再クランプしない (§7・§8) |
| P2-7 前の合成面を外枠の一致だけで使う・PDF の需要の上書きが 1 件だけ | 前の素材の判定をスロットごと・全スロット一致に (§5.3)。需要の配置枠を左右 2 件で返す (§6) |
| P2-8 白紙付き単ページを見開きの規則へ移すと自由回転などを失う | 単ページのまま描画要素を足すだけ (§3.1・§7) |
| P2-9 密度の分母を support にすると水増し | 案 Y では縮小しない。案 X は素材のテクスチャ寸法をそのまま使う (共通の縮小率だけ) |
| P2-10 8 点までの平均では大きな縮小で箱形にならない | 案 X だけの論点。高さ揃えを焼き込まないので縮小率は最大約 4 (または 8)。`ceil(縮小率)` 点で足跡を覆う (§5.2) |
| P2-11 VRAM の 2 世代は上限ではない | 書き直した (§5.4) |
| P3-12 余白で全 mip のにじみは防げない | 案 X だけの論点。防げる範囲 (mip L まで) と既知の制限を書いた (§5.2) |

### R2 (2026-12-03、R1 と同じセッションの継続、GPT-6.1 Sol / xhigh / read-only、対象 `7c5c8cb5e` = 改訂 2)

判定 REVISE。q の平面の 2 スロット + 案 Y の方式は妥当。shader の構成 (両スロットの UV と微分を一様に計算し、明示の勾配の `textureSampleGrad` を分岐で呼ぶ) は WGSL 上成立する。
単ページは同じ写しを両 binding に結べば足りる。detached の構造上の追加であることへの同意は維持。R1 の P1-1・P1-3 は解消、P2-5・P2-6・P2-8・P2-9・P2-11 は Y の設計として解消。指摘と改訂 3 での扱い:

| 指摘 | 扱い |
| --- | --- |
| P1-1 `G` が位置合わせ前の spine で、実際の間隔と一致しない | 配置関数が位置合わせの後の実際の背を返し、`G` はそれから作る。paint と support を分けて `Q` の条件を書き直した (§4.3・§7) |
| P1-2 連続の経路が 1 次式の契約になっていない。align 全体を丸めとして外せない | 「幾何としての背の合わせ」(両経路) と「物理画素への丸め」(`Texels` だけ、全段に `pixel_fit` を通す) に分けた。`δ` は丸めの段だけで評価する (§4.3・§7) |
| P2-3 回転・表示トリムを前の frame の記録に凍結している | 記録は素材の側だけ。表示の条件は今の pass から組み立てて予測の前に確定 (§4.3) |
| P2-4 純粋関数の境界に 2D の配置の所有が定義されていない | 入力の型を「配置の基準・描く素材・表示の条件 (今 / captured)・配置 (Normal / Z)」に分け、素材の選択・fallback・commit は関数の外 (§4.3)。一致の試験を追加 (§14) |
| P2-5 レンズの中心がページにも背にも無いときの基準点 | canvas 全体で定義される基準点の helper を定めた (§7) |
| P2-6 傾けの入場が記録の条件を迂回する | 見開きの傾けの入場にも記録を条件にした (§4.2) |
| P2-7 (X 限定) 縮小・余白の問題は未解決 | X は採らなかった案として保留と明記 (§5.2)。Y の実装の阻害ではない |
| P3-8 スロットの重なりの優先 | 半開区間の所有と、ページが白紙より前の規則を書いた (§3.1)。境界の試験を追加 |
| P3-9 VRAM の単位の混在 | MB と MiB を併記して直した。間隔が一定なのは歪める前の平面であることを書いた |

### R3 (2026-12-03、同じセッションの継続、対象 `9440bfb9b` = 改訂 3)

判定 REVISE (残りは `Q` の組み立て方の 2 点だけ。方式・素材の持ち方の再設計は不要)。R2 の全指摘の解消を確認。Y の組の bind group の snapshot 所有、
単ページで同じ写しを両 binding へ結ぶこと、画面・書き出しの参照の更新は妥当。detached の構造上の追加であることへの同意は維持。

| 指摘 | 扱い |
| --- | --- |
| P1 接続の判定に 1/64 物理画素の許容を使うと、細い欠けを背として扱い、倍率で `Q` の組み立てが変わる | 接続は source の座標で許容差なしに判定し、証明できなければ `Only` へ。1/64 は前の素材の比較だけ (§7) |
| P2 代わりの `Q` のページが連続と量子化で入れ替わる | 組み立て方を丸める前の値から 1 回決めて `PlaneCoverInput` に入れ、両方の配置で共有。同じ面積なら左 (§7) |

### R4 (2026-12-03、同じセッションの継続、対象 `2dbc49dcd` = 改訂 4)

判定 REVISE。R3 の 2 点は解消。新しい P1 は無し。

| 指摘 | 扱い |
| --- | --- |
| P2 丸める前の crop の端で `Joined` を判定しても、`Texels` のトリムの丸めで描画では背の手前に欠けが残り得る | 内側の方向で素材が source の外端まで届くことを `Joined` の条件にした (§7)。試験を追加 (§14) |

### R5 (2026-12-03、同じセッションの継続、対象 `5749603c6` = 改訂 5)

指摘なし。R4 の P2 は解消、新しい P1・P2 も無し。**判定 ACCEPT (実装開始可)**。

## 17. 独立実装レビュー

実装担当 (GPT-6.1 Sol / high、session `01a23bd2-19ee-75c3-8dc5-c8d6f906b5c6`) とは別のセッションで行う。

### IR1 (2026-12-04、GPT-6.1 Sol / xhigh / read-only、session `01a23cfe-ffd0-73f2-82e1-91f7b6f7eddd`、対象 `1bc9e4642`)

判定 REJECT (P1 なし)。detached については「症状パッチではなく構造的な追加である」という主張に**同意** (既存の `FsExclusiveView`・`PlaneColorPhase`・
`fullscreen_page_layout` の内側の拡張で、述語・viewport・入力配送・終了経路を変えていない。payload の Box 化も inactive context を膨らませず、移譲・drop の経路を保つ)。

| 指摘 | 対応 |
| --- | --- |
| P2-1 anchor が表示許可の投影の前の構成から作られ、片側が Hidden のとき描画 (Single) と食い違う。傾けを開始できず、許可が変わって Single↔Spread になっても anchor が変わらない (設計担当がコードで確認) | 許可済みの構成を副作用なしで解決する `current_permitted_paged_composition` を置き、anchor・入口・記録・cover input・描画を揃えた。試験を追加 (§13) |
| P3-1 等立体角で、単ページ (白紙付きを含む) と見開きの演算が違い、境界の 1 画素が分かれ得るのに、契約と試験が無い | 演算は今のまま (単ページは従来式、見開きは半角式)。境界の画素が分かれ得ることを §9 に既知の差として書き、各式を検査する GPU 試験を追加 |

ほかに確かめられた点: `Texels` の 2D の配置は旧式と等価 (ただし下位の helper は共有しており、旧実装全体を凍結した比較ではない)。素材・出力・RAII の計上、
凍結入力・Joined / Only・δ=8 の予算、極細トリムで描画の `Q` が空になるとき Auto の `k_fill=0`、試験の修正 (期待値を弱めていない)、
UI スレッドの readback・展開・縮小・GPU の完了待ち・App の新しい状態が無いこと。

### IR2 (2026-12-04、IR1 と同じセッションの継続、read-only、対象 `bfd95baba`)

判定 **ACCEPT WITH NITS** (P1・P2 なし)。IR1 の P2-1・P3-1 は解消。detached の構造的な追加への同意は維持。
設計担当が特に頼んだ点の確認: 連続読みは入口が非 Paged を拒否し、継続の検査で終了するので、新しい resolver の投影の差が魚眼の描画へ流れる経路は無い。
`paged_draw_materialization_demand` の製品側の呼び出し元 (`prefetch_final_ai`) は、binding が一致するときと未 binding の fork で旧判定と同じ。
Checking / Hidden では anchor の unit が `Unavailable` になり、既存の `set_fs_exclusive_view(None)` で終わる。

| 指摘 | 対応 |
| --- | --- |
| P3-1 `bind` が既存 receipt を破棄する条件と、読み取りが参照できる条件が、同じ規則を 2 か所に書いている | `ViewerPresentationPermission::binding_is_valid_for` に集め、両方から使う。挙動は不変、直接の試験を 1 件追加 |
