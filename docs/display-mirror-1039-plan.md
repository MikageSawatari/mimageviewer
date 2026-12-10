# 左右反転表示と動画の回転 (§1.1039) 設計

- 状態: 設計 r4 (2026-12-10、ClaudeCode Opus 5.5)。r1〜r3 は独立レビュー (Sol xhigh) で REJECT (r1: P1×6・P2×2・P3×1、r2: P1×4・P2×2、r3: P1×1・P2×1・P3×1)、r4 で全件に対応。紙めくりの制限 (§2.1) は統括の仮決定・利用者の確認待ち。
- 版: v6.0.0 に間に合えば入れる (利用者 2026-12-10「v6 に間に合えば」)。締め切りは 12-12 (土) 昼の実装レビュー ACCEPT。
- バックログ: [next-release-backlog.md §1.1039](next-release-backlog.md)
- 関連: [display-pipeline.md §2.4](display-pipeline.md#24-変換の合成順序)、[video-architecture.md 表示行列](video-architecture.md#表示行列-回転反転-補正)、
  [keymap-spec.md](keymap-spec.md)、[detached-rework-plan.md §2](detached-rework-plan.md#2-憲法-全ステージ共通の不変条件禁止事項-️-最重要)

## 1. 目的と範囲

5ch 新スレ >>86 の「画像や動画を左右反転して表示できるか」への対応。ダンスを動画で覚える、
描いた絵の左右のバランスを確かめる、などの用途 (利用者判断 2026-12-10)。あわせて、スマホで向きを
間違えて撮った動画を 90 度ずつ回せるようにする。

- **左右反転** (以下「反転」): 画像と動画の閲覧画面で、元ファイルを書き換えずに表示だけを左右反転する。
- **動画の回転**: 画像の右回転・左回転と同じ考え方で、動画も 90 度ずつ回し、ファイルごとに覚える。
- 上下反転は作らない (180 度回転 + 左右反転で同じ見た目になるため)。

反転するのは画像・映像だけ。文字・HUD・メニュー・ページの並び (読む方向) は反転しない。

## 2. 状態の所有 (1 か所)

- `App` が表示専用の状態 `DisplayMirror` (中身は `bool` 1 つ、型で包む) を 1 つだけ持つ。
  名前の例: `App::display_mirror: crate::display_mirror::DisplayMirror`。
- **保存しない**。起動時は常に OFF。設定ファイル・DB・セッション復元・操作スクリプトの保存対象に入れない。
- ON の間は、どの画像・動画も、どの閲覧ウィンドウ (メイン・F12 の別ウィンドウ・always-new 窓) でも反転して表示する。
  例外は F12 の非アクティブ窓の凍結した画像で、凍結した時点の向きのまま描き、その窓を操作すると今の向きになる (§6)。
  viewer context ごとには持たない (context の切り替え・退役で状態を移す処理を作らないため。CLAUDE.md「設計の簡素化」)。
- 読み手は `App::display_mirror_for_view(...)` のような helper 1 つから引く。描画・入力・presenter への送信は
  すべてこの helper の値を使い、別の場所で `bool` を複製しない。

### 2.1 一時的に反転しない表示 (状態は ON のまま)

次の表示は、反転の状態が ON でも反転せずに描く。状態は変えず、抜けると反転表示に戻る。
判定は helper `App::display_mirror_effective_for(context の事実)` の 1 か所にまとめ、描画・入力・準備 (canonical demand)・
presenter への送信が同じ答えを使う。窓ごとの判定はその窓の context の事実 (編集ツール・比較・360 等) で行う。

| 表示 | 理由 |
| --- | --- |
| 編集ツールがキャンバスを持つ間 (`page_edit_tool_owns_canvas()` = 消しゴム・隠蔽加工・テキスト注釈・補正レイヤー・切り取り・SNS 分割) | 元画像の座標で塗る・切る操作なので、反転した見た目で操作すると左右を取り違える。編集の写像・独自の写像 (`local_adjust_drawn_norm_to_screen` など) を反転に対応させる組み合わせを持たない |
| 360 度表示 (画像・動画) | 球面への投影を左右反転すると方位の意味が変わる。投影 shader に別の写像を足さない |
| 比較表示 (ワイプ・差分・並べる・固定) | 2 枚の位置合わせ用の表示で、独自の描画経路。反転すると比較の意味が崩れる |
| 魚眼・板の傾け (PlaneView)、3D 写真 (Depth) | 独自 shader の `rotate_uv` を持つ。v6.0.0 では反転を足さない (将来の拡張点として記録) |

**紙めくり (ページめくりのアニメーション) は、反転が効いている間は使わない** (r2、状態の組み合わせを減らすため。
**仮決定 (統括、2026-12-10)・利用者の確認待ち**: 利用者が外出中のため統括が仮に決定。既存の使い方は変わらず
(反転を OFF にすれば元どおり)、新機能の範囲を狭めるだけという判断。利用者の確認で違う判断が出たら、紙めくりにも反転を通す設計に戻す)。

- 判定は 1 つの述語 `page_turn_allowed_with_display_mirror()` (反転が効いていない) にまとめ、次の 2 か所で使う:
  1. `page_turn_view_eligible` (src/ui_fullscreen/page_turn.rs)。自由回転中に紙めくりを使わない既存の扱いと同じ位置・同じ形。
  2. **保持素材の採用境界** (`page_turn_held_resource` と、旧ページの transform を写す `page_turn_bind_prepared`)。
     アニメーション設定が OFF の `Completing` は適格判定を通らないため、ここにも同じ述語を置く (レビュー r2 の指摘 1)。
     反転が効いている frame では保持素材を採用せず、通常の素材の選択へ進む。
- めくりの途中 (`Turning` / `Offered` / 設定 OFF の `Completing`) で反転を切り替えた場合は、適格でなくなったとき・保持素材を
  採用しないときの既存の取消・確定の経路に乗せ、新しい取消処理は作らない。この 3 状態からの切り替えを回帰試験にする。
- これで紙めくりの保持素材・`canonical_source_uv`・`same_page_turn_view` に反転を持ち込む組み合わせが無くなる。
  反転中は紙めくりの先読み需要 (`collect_canonical_demand`) も `Ineligible` になる。
- 紙めくりの設定は変えない。反転を OFF にすれば元どおり使える。

編集ツールに入ったときに反転が ON なら、既存の一時通知で「編集中は左右反転せずに表示します」を 1 回出す
(入る経路が共通の 1 か所にまとまっている場合だけ。まとまっていなければ通知は出さず、マニュアルに書く)。

## 3. 画像の反転: 描いた矩形の中心線で鏡に映す

### 3.1 定義 (r2 で写像として定義し直した)

反転は、**各ページの描画矩形 (paint rect) の縦の中心線を軸にした、画面の平面の鏡映**と定義する。

- 鏡映 `M_a(x, y) = (2a - x, y)`。軸 `a` は、そのページの paint rect の左右端の平均 (`(paint_rect.left + paint_rect.right) / 2`)。
  `full_image_rect` の中心ではない (trim で一部だけ描くときに、描いた矩形がその場で鏡に映るようにするため)。
- 合成順: source → 90 度単位の回転 (`rotation_db`) → trim の切り出しと配置 → **鏡映 `M_a`** → 自由回転 (画面上で回す) → 描画。
  ズーム・パンは配置 (paint rect の位置と大きさ) に含まれ、反転では変わらない。
- paint rect・hit rect・fit・trim の content bbox・パン・ズーム・自由回転・物理ピクセル整列・ページ間隔は、反転の有無で同じ値になる
  (paint rect は `M_a` で自分自身へ写る)。
- 変わるのは頂点の位置の写像だけ: source 上の点 (または source 範囲の四隅) から画面の点を作るとき、自由回転の前に `M_a` を通す。
  画面の点から source を求めるときは、自由回転を戻した後に `M_a` を通す (`M_a` は自分自身の逆)。
  頂点ごとの UV は今と同じ値のままにし、位置だけを鏡映する (UV の入れ替えで表すと、部分的にしか素材が無い coverage・可視領域の
  切り出しで左右が合わなくなるため。位置の写像なら部分素材も正しい場所へ写る)。
- 頂点の並び (winding) は逆になる。egui の mesh は向きを問わない。四隅を「画面上の順」として扱う既存処理は §3.2 で列挙して確認する。

この定義の利点:

- パン・ズームは画面座標で持っているので、反転しても入力処理 (ホイールのカーソル中心ズーム・ドラッグ・§1.834 のドラッグ範囲・
  ページ内スクロール) を一切変えなくてよい。
- 見開き・連結読みでは、各ページがそれぞれの枠の中で反転し、**ページの並び (読む方向) は変わらない**。
- 分割ページ (`page_split.rs`) の左右の半分の選び方は回転だけで決まったまま (どの半分を何ページ目に出すかは変わらず、出した半分が反転する)。
- 可視領域 (GPU Lanczos の ROI、PDF の原寸描き直しの範囲) は「`M_a` で戻した画面の clip に写る source の範囲」になる。
  paint rect の外へはみ出した部分を左右逆に要求しない。

### 3.2 実装の要点

- `DisplayedImageTransformInput` と `DisplayedImageGeometryInput` に必須の `mirror_x: bool` を足し (既定値を作らない)、
  geometry には**有効かどうかの `mirror_x` だけを保持する。軸は保持せず、使うたびに現在の paint rect から導く**
  (r3、レビュー r2 の指摘 6。`translated_by` のように resolve 後に矩形を動かす操作があり、軸を保持すると移動のたびに
  更新が要るため。見開きの間隔合わせで横に Δ 動かしたページでも、軸は動かした後の paint rect の中心になる)。
- geometry を通らない自由関数に渡す鏡映は、軸を明示した小さな型 (例: `DisplayMirror { axis_x: f32 }` を `Option`) にし、
  呼び出し側が「その描画の paint rect の中心」を渡す。
- `forward_uv` / `inverse_uv` / `rotate_bbox_to_*` / `rotated_size` / `unrotated_size_px` は回転専用のまま変えない。
- 鏡映を通すのは、geometry が画面の点を作る・読む関数だけ: `screen_to_source_normalized` / `source_normalized_to_screen`
  と、それを使う `screen_to_source`・`source_to_screen`・`contains_screen`・`pan_to_center_source_normalized`・
  `visible_source_uv_rect`・`visible_region_request*`、頂点を作る `paint_texture`・`source_region_texture_quad`・`material_quad`・
  `paint_material_texture`・`paint_source_coverage_texture`。
- **geometry を通さず `full_image_rect` / `rotation` / `free_rotation_rad` を直接受け取って描く自由関数・API**
  (`displayed_image_transform::paint_source_coverage_texture`、`gpu_lanczos.rs` の 2 つの `paint_source_region`、ほかに見つかったもの) は、
  鏡映 (`Option<DisplayMirror>`) を必須の引数に足し、呼び出し側が明示的に渡す。網羅はコンパイルで強制する
  (必須フィールド化だけでは網羅にならないため。レビュー r1 の指摘 5)。
- 実装の最初に、`DisplayedImageTransform` / geometry / 画面の頂点を作る関数を呼ぶ全ての本番の箇所を `rg` で列挙し、
  「その frame の入力から作る」「保持した transform を再利用する」「鏡映を受けない (比較・360・書き出し等)」の 3 つに分けた台帳を
  実装記録 (§10) に残す。

### 3.3 保持した transform の再束縛 (r2、レビュー r1 の指摘 3)

前の frame で作った transform を描き直しに使う箇所 (holdover・captured layout・白紙 companion 付きの captured・
PlaneView の `..accepted.input`・類似の保持) は、**その frame の実効の反転で鏡映を作り直してから**描く。
F12 の非アクティブ窓の凍結した画は例外で、§6 のとおり凍結した時点の向きのまま描く。

- geometry に `with_display_mirror(mirror_x: bool)` を 1 つ用意し、保持した transform を使う境界で必ず通す。
  軸は保持している paint rect から導く (§3.2。位置・大きさは保持したものをそのまま使う)。
- 保持の同一性の比較 (captured layout の再利用条件など) に反転を含めるかは、再束縛で描き直せるなら含めない
  (位置・大きさは反転で変わらないため)。
- **例外: 紙めくりの保持素材** (r4、レビュー r3 の指摘 1)。紙めくりの仕上げ (`Completing`) は、反転 ON で描いた通常ページも
  `refresh_page_turn_completion_pages` で `Completing.incoming` に記録し、`page_turn_bind_prepared` は旧 transform ごと写す。
  反転を OFF に戻した直後にこれを採用すると、反転した向きのまま再採用される。そこで `same_page_turn_view`
  (src/ui_fullscreen/page_turn/binding.rs) に `mirror_x` の一致を足し、保持した transform と今回の transform の `mirror_x` が
  違えば保持素材を採用しない (既存の不一致のときの経路に乗る)。§2.1 の「反転中は使わない」と合わせて、紙めくりは
  反転の向きが変わった保持を決して再採用しない。
- 反転の切り替え・除外表示への出入りでは、保持を捨てる・作り直す処理を足さない (再束縛で同じ frame から正しく描けるため)。

### 3.4 生成箇所ごとの値

| 生成箇所 | `mirror_x` |
| --- | --- |
| 通常の単ページ、見開き・連結読み (`fs_spread_page_transform_input`)、Z ズーム、ナビゲータの縮小図、holdover / captured の再束縛 | `display_mirror_effective_for` の値 |
| **`canonical_demand.rs` (次ページの GPU 準備・準備完了の判定に使う可視 ROI)** | **実描画と同じ値** (r1 の分類を訂正。レビュー r1 の指摘 4。片側だけ clip される見開きで、実描画と準備の ROI・準備キーが一致することをテストで固定する) |
| F12 の別ウィンドウ・always-new 窓の画像: アクティブな窓の通常描画、および snapshot を作る時点 | その窓の所有 context の事実で決めた同じ helper の値 (§6) |
| F12 の非アクティブ窓の凍結した画の描画 (`paint_source_region` の直接描画) | snapshot に記録した値 (作った時点の実効値。素材・ROI と対になる描画時点の記録で、第二の操作状態ではない。§6) |
| 比較 (`Rotation::None` で作る箇所)、360 度、PlaneView・Depth の独自経路、類似プレビュー | false |
| 書き出し・エクスポート (`app/depth_export.rs`、書き出し用の `export_input`)、キャプチャの出力画素 | false (出力は常に元の向き) |
| キャプチャ範囲の選択 (capture region) | 範囲を選ぶ写像は**表示と同じ値** (反転して見えている所を選んだら、その source 範囲を取る)。出力画素は反転しない |

### 3.5 ほかの表示部品

- ルーペ (r2、レビュー r1 の指摘 6): 今は回転・自由回転のとき表示しない (変えない)。反転は対応する。
  **ルーペ全体の矩形の縦の中心線を軸に、ルーペの中身 (画像部分の配置と背景の位置の両方) を鏡映する**。
  中心の点は画面上のカーソルの下の source 点 (§3.1 の写像で求める) とする。画像の左右端・画像の外・部分的な素材で、
  画素の位置と背景の位置が画面の見た目と一致することをテストで確かめる。
- ピクセルグリッド: 線は左右対称なので変えない。
- ナビゲータの縮小図: 本体の transform から作っているので同じ値で反転する。ナビゲータのクリック・ドラッグも同じ写像を通る。
- 一覧のサムネイル・ページ一覧・詳細のツールチップ・シークバーのプレビュー・補正パネルの小さなサムネイル: 反転しない
  (閲覧画面の表示状態であって、一覧の見た目は変えない。調査で `DisplayedImageTransform` を使っていないことを確認済み)。
- mIV Remote: 反転しない (本体の画面の表示状態であり、Remote の端末側には持ち込まない)。

## 4. 動画の反転と回転

### 4.1 向きの合成と、presenter の中の所有

動画は decoded pixel を符号化時の向きのまま持ち、`VideoOrientation` (src/video/display_metadata.rs、8 通り) を
presenter が表示に合成している ([video-architecture.md](video-architecture.md#表示行列-回転反転-補正))。
ここへ利用者の指定を合成する:

```
実効の向き = ストリームの向き (表示行列) → 利用者の回転 (rotation_db、時計回り) → 利用者の左右反転 (画面の横方向)
```

- `VideoOrientation` に合成の helper (`then(self, next)` のような名前) と、画面の横反転 (`new(180, true)`)・
  時計回り 90 度を表す定数を足す。行ベクトル規約 (`x' = x*M11 + y*M21`) で、8×8 の合成表をテストで固定する。
- **presenter (`NativeRenderCore`) が持つ値を 3 つに分ける** (r2、レビュー r1 の指摘 1):
  1. `stream_orientation`: ストリームの向き (今の `self.orientation`)。`set_video_geometry`・フレームの `frame.orientation`・
     作り直し時の再適用は、**この生の値だけ**を書く。合成済みの値をここへ書かない (再合成しない保存契約)。
  2. `source_user_rotation`: その source の利用者の回転 (§4.2)。
  3. `display_mirror`: 利用者の反転の要求値 (§4.3。360 度表示中も保持する)。実効値は `effective_orientation` が決める。
- 向きを使う全ての箇所は `effective_orientation(stream)` の 1 helper を通す: `present` (7052 付近)、`present_reusing_surface` の比較、
  surface swap、`video_scale_preparation_plan`、`copy_frame_into_backbuffer`、`set_video_geometry` が transform を更新する箇所、
  presenter 作り直し時の初期化。360 度の経路では利用者の回転・反転を合成しない (helper の中で 1 か所で判定する)。
  下流 (DComp の transform、resample shader の `inverse_orientation_mapping`、surface 寸法、準備のキャッシュ鍵) は既に 8 通りを扱う。
- `self.orientation` を直接読む箇所が残らないことを `rg` で確かめ、実装記録の台帳に載せる。
- **利用者の指定だけが変わったときの更新の契約** (r3、レビュー r2 の指摘 3): `source_user_rotation` / `display_mirror` の setter は、
  変更前と変更後の `effective_orientation(stream_orientation)` を比べ、違えば次を起こす。
  1. LegacySource (DComp が向きを担う経路) では DComp の transform を作り直して commit する (`update_video_visual_transform` 相当)。
     `present_reusing_surface` の「geometry の差があれば transform を更新」の比較は、両辺とも現在の利用者の指定で合成した値になり
     差が消えるので、それに頼らない。
  2. DisplayResolved (resample shader が向きを担う経路) では、準備のキャッシュ鍵が実効の向きを含むので、既存の
     visual command と同じく準備を捨てて (`invalidate_preparation_and_keep_desired` / `discard_prepared_video_scale_settings`) 描き直す。
  3. 一時停止中・再生中のどちらでも、既存の visual command (`SetVideoZoomState` 等、`frame_refresh::handle_native_frame_visual_command`) と
     同じく今のフレームを描き直す。surface の寸法が変わる (90 度の回転で縦横が入れ替わる) ときは、既存の surface swap の経路に乗る。
  新しい pending の印は作らない。
- UI 側の拡大表示の幾何 (`VideoZoomSourceGeometry::new`、`app/native_video.rs` の `info.orientation` を使う所) と、
  見開き・ページ寸法の判定 (`fs_cache_entry_page_dims` 等) は、App 側で同じ合成 helper から作った実効の向きを使う。

### 4.2 動画の回転: source に結び付けて配送する (r2、レビュー r1 の指摘 2)

- 保存先は**既存の `rotation_db` の動画の行** (`rotation_key_for_idx` が `GridItem::Video` に実パスのキーを返す、
  一覧の右クリック「右に回転」で書かれ、一覧のサムネイルはこの値で描かれている)。スキーマ・キー・形式は変えず、マイグレーションは不要。
  利用者の決定 (§8) で、既に回していた動画は再生も同じ向きで回る。
- **回転は source の属性として、source を採用する時点の情報に載せる**:
  通常の open の初期情報、`SwitchSourcePayload` (fast-swap、`src/app/native_video.rs` の fast-swap 入口)、遅延切り替えの入口
  (`native_video.rs` 4150 付近) の全てに `user_rotation` を足す。presenter は source を採用した時点で `source_user_rotation` を確定する。
  これで新しい source の最初のフレームから正しい回転が当たり、前の source の回転が 1 frame でも残らない。
- 再生中に回転を変えた (R / Shift+R、メニュー) ときは、`SetVideoSourceRotation { source_epoch, rotation }` を送る。presenter は
  `source_epoch` が今の source と一致するときだけ採用する (切り替え直後に古い source 宛ての値が新しい source に当たらない)。
  最新値 slot は「同じ source_epoch の前の値だけを置き換える」か、epoch 付きで最新 1 件にする (実装で既存の slot 規則に合わせて 1 つに決める)。
- presenter の作り直し時は、今の source の `source_user_rotation` をそのまま引き継ぐ (再送ではなく、作り直しの初期化に含める)。
- 回転を変えたとき、拡大表示 (V) 中なら拡大表示をリセットする (90 度で縦横が入れ替わり、拡大の中心の意味が変わるため。組み合わせを持たない)。

### 4.3 動画の反転: 全窓へ同じ値を配送する (r2、レビュー r1 の指摘 7)

- 反転は source に依存しない。`SetVideoDisplayMirror(bool)` を最新値 slot の command として足し、初期 command・frame visual command の router・
  `NativeFrameRefreshPresenter`・作り直し時の再送 (`cur_video_zoom_state` の隣) に登録する。
- 切り替えたとき、App は**全ての context の live / parked の動画出力**へ送る (既存の全 context を巡回する同期経路、
  `app/native_video.rs` 9597 付近と同じ形)。**送る値は利用者の要求値 (反転の状態そのもの) で、360 度の除外は presenter の
  `effective_orientation` の 1 か所だけで行う** (r3、レビュー r2 の指摘 2。App 側でも除外すると、360 度表示中に切り替えたときに
  presenter に古い値が残り、360 度を抜けても反転が戻らない)。動画には編集ツール・比較の除外は無い。
- 動画の「…」ポップアップのチェック表示は、既存の別ウィンドウ表示の行と同じく App から presenter への metadata で渡す (9694 付近の形)。
- 反転の切り替えでは拡大表示を保つ (画面座標の拡大範囲をそのまま反転した映像に当てる。画像のパンと同じ扱い)。

### 4.4 動画の回転の操作

- 画像の `FsRotateCw` (R) / `FsRotateCcw` (L) は `FsImage` の文脈で、動画では L が `VideoLoop` (ループ) に使われている。
- `FsVideo` の文脈に `VideoRotateCw` (既定 R) と `VideoRotateCcw` (既定 Shift+R) を足す (利用者決定 §8)。
  処理は画像と同じ `rotate_image_cw` / `rotate_image_ccw` (+ §4.2 の配送)。native 動画のウィンドウでは `FsVideo` の action は既存の経路で App へ転送される。
  キーの衝突検査のテストで、FsVideo・FsCommon・Global・全画面のほかの文脈と R / Shift+R がぶつからないことを確かめる。
- 画像の `FsRotateCw` / `FsRotateCcw` は動画の全画面では処理しない (`!is_video_fs` で抑止。今は egui 側にキーが来たとき
  動画でも回転を保存していたが、再生には効かなかった)。
- 全画面の右クリックメニュー (`context_menu_model.rs` の `can_rotate`) の Fullscreen 面に動画を加え、キー表記は動画の action から作る。
- ゲームパッドの選択リングの回転は、今は画像の全画面だけで実行される (`gamepad_input.rs` 9344 付近)。v6.0.0 では動画へ広げない。

### 4.5 動画で反映しないもの (v6.0.0、利用者決定 §8)

- シークバーのプレビュー・動画タイル (S) のサムネイル: ストリームの向きだけで作った RGBA を表示しており、利用者の回転・反転は反映しない。
  再生画面だけが回る・反転する。将来の拡張点として記録する (サムネイルの再生成ではなく、描くときに回す形が候補)。
- 動画の静止画キャプチャ (Ctrl+S・本への追加): ファイルを開き直してストリームの向きだけを当てる。利用者の反転は入れない。
  利用者の回転を入れるかは、画像のキャプチャ・コピーが回転を反映するかの既存規則を実装時に確認し、合わない場合は統括へ返す。
- mIV Remote の動画配信: 変えない。

### 4.6 実装の段階 (締め切りへの備え)

段 1 = 反転 (画像・動画とも、§2・§3・§4.1 の 3 値の分離と `display_mirror`、§4.3、§5)。段 2 = 動画の回転 (§4.2・§4.4)。
段 1 を先に仕上げてテストを通し、段 2 を続ける。段 2 が 12-12 昼の ACCEPT に間に合わない見込みになったら、
段 1 だけを v6.0.0 の候補として統括へ渡し、段 2 は v6.1 に回すかを統括へ相談する (利用者は v6.0.0 に入れると決めているため、勝手に外さない)。

## 5. 操作の置き場所

### 5.1 キー

- `KeyAction::FsDisplayMirrorToggle` (ini 名 `FsDisplayMirrorToggle`、説明「画像・動画を左右反転して表示する」)。
  文脈 `FsCommon`、Press、**既定キーなし**。`ini_name()` / `context()` / `trigger()` / `default_chords()` / `ALL_ACTIONS` /
  `docs/keymap.ini.default` / native 動画のヘルプ一覧 (`native_video_help_includes_row` の既定分岐は Rating・FsVideo だけなので、明示的に足す) を揃える。
- 静止画の全画面・native 動画・F12 の別ウィンドウで受け付ける。IME・文字入力のフォーカス・モーダルでは既存の規則で抑止される。
  ページ一覧 (L2) の許可リストには入れない (一覧の見た目は反転しないため)。
- `VideoRotateCw` / `VideoRotateCcw` は §4.4。

### 5.2 メニュー (利用者指示 2026-12-10: 左パネルには置かない。画面上の操作から見つけられる場所、第一候補は「…」)

| 場所 | 項目 | 実装 |
| --- | --- | --- |
| 静止画の全画面の「…」(その他の機能) パネル | 「左右反転」(ON のときチェック) | `FullscreenOverflowItemId` に `DisplayMirror` を 1 つ足す (保存されない enum。`fixed_order` の末尾の「別ウィンドウ表示」の前など、表示系の近く) |
| 動画の HUD の「…」(その他の機能) ポップアップ | 「左右反転」(ON のときチェック) | 既存の別ウィンドウ表示の行と同じ形の行を 1 つ足し、`NativeOverlayCommand::ToggleDisplayMirror` を App へ送る |
| 全画面の右クリックメニュー (画像・動画とも) | 「左右反転して表示」(ON のときチェック) | `MenuCommand` に 1 項目足す。キー表記は割り当てがあるときだけ付く既存の `with_key` |

左パネル (補正・フィルタ) には置かない。補正のパネルは元画像の加工の設定で、表示状態の切り替えとは意味が違うため。

### 5.3 反転中であることの表示 (利用者指示 2026-12-10)

常時の印は出さない (動画に集中できないため)。新しい描き手・タイマーは作らず、既存の一時通知 (`show_feedback_toast` 系、
時間は [通知時間ポリシー](notification-duration-policy.md)) とタイトルバーの既存の組み立てだけを使う。

| 画面 | 出すもの |
| --- | --- |
| 全画面 (画像・動画) | (1) 一覧から画像・動画を開いた直後、反転が ON なら一時通知「左右反転で表示しています」。(2) 反転を切り替えたとき「左右反転: オン」/「左右反転: オフ」 |
| ウィンドウ表示 (F11 で全画面でない閲覧) | メインウィンドウのタイトルの末尾に「(左右反転)」を付ける。一時通知は出さない (切り替えたときも出さない。タイトルと絵そのものが変わるため) |
| F12 の別ウィンドウ | 全画面と同じ一時通知 (§6) |

- タイトルは `main_window_title` (src/app.rs) の 1 か所に引数を足して組み立てる。付けるのは反転が ON で、メインウィンドウが
  画像・動画の閲覧を表示しているときだけ (一覧だけのときは付けない)。今の「(インデックス更新中)」と並べる順は
  「場所 - mimageviewer (左右反転)  (インデックス更新中)」のように 1 関数の中で決める。全画面のときもタイトル文字列は同じ規則で作る
  (見えないだけ。タスクバーには出る)。
- ページ送り・次の動画への移動のたびには出さない。理由: 全画面で読み進める・動画を続けて見る間ずっと通知が出続けてうるさく、
  反転は利用者が自分で入れた状態で、開いた直後に 1 回知らせれば足りるため (利用者 2026-12-10)。
- 「一覧から開いた直後」は、一覧 (グリッド) から閲覧へ入る 1 つの入口 (全画面を開く処理の、閲覧していなかった状態からの遷移) で判定する。
  閲覧中の移動・フォルダの前後移動・閲覧中の本の切り替えでは出さない。

## 6. F12 の別ウィンドウ (detached) と凍結ルール

- 画像: detached の snapshot も `DisplayedImageTransform` の入力を作り、非アクティブ窓は `paint_source_region` を直接呼ぶ。
  どちらも §3.2 の必須の引数・必須フィールドでコンパイルが通らなくなる。値は「snapshot を作る時点は所有 context の実効値
  (`display_mirror_effective_for`)、凍結した画を描くときは snapshot に記録した値、アクティブになって通常描画へ戻ったら現在の値」。
  detached 用の新しい bool・状態・時間窓・placement の経路・viewport の作り直し・キャッシュの一括破棄は作らない (憲法 §2 の 2〜5)。
- **非アクティブ窓の凍結した画は、凍結した時点の向きのまま描く** (r3、レビュー r2 の指摘 5)。凍結した画は、フォーカスが
  ほかの窓へ移った時点 (`take_detached_snapshot_for_activation`) に、所有 context がその時点の ROI で素材を準備して焼いたもの。
  凍結した窓だけ反転の切り替えに追従させるには、所有 context で新しい ROI の素材を準備し直す境界が要り、組み合わせが増える。
  そこで snapshot は作った時点の `mirror_x` を記録し、描くときもその値を使う (再束縛しない)。窓がアクティブになれば通常の描画に戻り、
  その時点の向きで描かれる。snapshot を作り直す既存の契機 (大きさの変更など) があれば、そのときの向きで作られる。
  マニュアルには「別ウィンドウで表示中の画像は、そのウィンドウを次に操作したときに反映されます」と書く
  (動画はすべてのウィンドウですぐ反映されるので含めない)。
- 反転の切り替えで、表示中の全 viewport の再描画を要求する (色覚シミュレーションの切り替えと同じ `request_repaint_of` の巡回)。
  アクティブな窓・メインは次の frame から新しい向きで描く。
- 動画: detached も同じ `NativeRenderCore` を使う。§4.3 の全 context への送信と作り直し時の再送で効く。detached 固有の処理は足さない。
- タイトル: **F12 の別ウィンドウのタイトルは変えない** (利用者決定 §8)。detached のタイトルには配送を調べる計装
  (`probe_detached_window_title`) が残っているため。F12 の別ウィンドウには全画面と同じ一時通知を出す。
- **凍結ルールの合意 (着手前、r2)**: 「共通の表示の幾何と、既存の context の投影の境界に、反転を必須の入力として足す変更は、
  症状パッチではなく構造的な変更である」。設計担当 (ClaudeCode) は合意。設計レビュー r1 (Sol xhigh) もこの主張に同意
  (「共通幾何と既存の context 投影境界を拡張する変更は、症状パッチではなく構造変更であるという主張に同意」)。
  実装の中で `docs/detached-rework-plan.md` §11 へ、触れた範囲 (snapshot の入力、非アクティブ窓の直接描画の引数、再束縛、
  動画出力への送信) と判断理由を記録する。実装レビューでも、実装がこの範囲に収まっていることを確かめる。

## 7. テスト

各試験の名前に `display_mirror_1039` (段 2 は `video_rotation_1039`) を含め、filter で流せるようにする。

| 種類 | 内容 |
| --- | --- |
| 状態遷移 | 起動時 OFF、トグルで ON/OFF、保存されない (設定の保存・読み込みで値が出ない)、編集ツール・360・比較・PlaneView・Depth で実効値が false、抜けると true。紙めくりの適格判定が反転中は偽。編集ツールへの出入り・holdover をまたいだ切り替えで、その frame の実効値で描かれる |
| keymap / handler | `FsDisplayMirrorToggle` の ini 名・文脈・既定なし・`ALL_ACTIONS`・ini 既定ファイルの一致。全画面の handler と native 動画のキー転送でトグルされる。native 動画のヘルプ一覧に出る (明示追加)。`VideoRotateCw/Ccw` の既定キー (R / Shift+R) が FsVideo・FsCommon・Global・全画面のほかの文脈と衝突しない (衝突検査のテスト)。動画の全画面で `FsRotateCw/Ccw` が処理されない |
| 幾何 (期待座標で固定) | 非対称な source の点・bbox・clip に対して、**往復ではなく期待する画面座標・source 座標を直接書く** (独立した誤りが往復で相殺されないように)。回転 0/90/180/270 × 反転 × 自由回転 × trim bbox × 見開きの左右の枠 × 分割ページ。paint rect・hit rect・fit・パンが反転で変わらない。可視 ROI (GPU Lanczos)・canonical demand の ROI と準備キーが、片側だけ clip される見開きで実描画と一致する。部分 coverage の描画位置 |
| 再束縛 | holdover・captured (白紙 companion 付きを含む) で、切り替え後の最初の frame から新しい反転で描かれる。見開きで `translated_by` で動かしたページの軸が動かした後の paint rect の中心になる (期待座標)。F12 の非アクティブ窓の凍結した画は凍結した時点の向きのまま描かれ、アクティブにすると今の向きになる |
| 紙めくり | 反転中は `page_turn_view_eligible` が偽、保持素材を採用しない、**設定 OFF の `Completing` → 反転 ON の通常ページが記録される → completion の退役前に反転 OFF、の往復で反転した保持が再採用されない** (`same_page_turn_view` の `mirror_x` 比較)、`collect_canonical_demand` が `Ineligible`。`Turning` / `Offered` / 設定 OFF の `Completing` の各状態から反転を切り替えると既存の取消・確定に乗る。canonical demand の ROI の幾何は紙めくりと切り離した純粋な幾何テストで、実描画と一致することを確かめる |
| ルーペ | 画像の中央・左右端・画像外・部分素材で、ルーペの中の画素と背景の位置が画面の見た目と一致する |
| 動画の向き | `VideoOrientation` の合成表 (8×8)、横反転・時計回り 90 度の定数の行列、`effective_orientation` が全ての読み取り箇所で同じ値、`set_video_geometry` と後着の VideoInfo が利用者の指定を消さない、利用者の指定だけの変更で LegacySource の DComp transform が更新される (surface 寸法が変わらない場合、一時停止中・再生中の両方)、DisplayResolved で準備が捨てられ描き直される、presenter 作り直しで値が残る、360 の経路で利用者の指定が入らず、360 度表示中に切り替えて抜けると反転が効く、全 context (複数窓) へ送られる |
| 動画の回転の配送 (段 2) | 回転の違う動画間の通常 open・fast-swap・遅延切り替えで、新しい source の最初のフレームから正しい回転。古い `source_epoch` 宛ての回転が新 source に当たらない。一時停止 + 後着 VideoInfo + presenter 作り直し |
| 表示 | `main_window_title` の文字列 (反転 ON・閲覧中だけ付く、インデックス更新中との並び)、一覧から開いた直後だけ通知が出る (閲覧中の移動では出ない)、切り替えの通知、ウィンドウ表示では通知が出ない |
| メニュー | 「…」パネルの項目数と順 (`fs_overflow_panel_body_row_count` を含む)、右クリックメニューの項目 (画像・動画、全画面の面だけ)、動画の回転項目が全画面の動画に出る、動画の「…」ポップアップの行とチェック |
| スナップショット | 「…」パネル・動画の「…」ポップアップのスナップショットがあれば更新し、目で確かめる |

検証の担当と完了条件:

- 実装担当 (Codex) は cargo を流さない。設計担当が共有 runner (`run-heavy.ps1`) で関連テスト (上の filter・変更したモジュールのテスト・
  keymap・context menu・ui_snapshot) を流す。表示の幾何と複数ウィンドウの共通部分を変えるので、ブランチの最後に本体 lib 全件
  (`test-lib-full.ps1`、`-FullTest`) も 1 回流す (CLAUDE.md「テストの段階分け」の共有の土台の例外)。
- `build-dev.ps1 -PreserveRuntime` で検証用バイナリを作り、利用者の実機確認の手順 (画像の単ページ・見開き・trim・自由回転・ルーペ・
  F12、動画の反転・回転・一時停止中の切り替え・拡大表示・360 で反転しないこと) を統括へ渡す。エージェントは製品バイナリを起動しない。
- 完了条件: 関連テストと lib 全件が成功、実装の独立レビュー (Sol xhigh) が ACCEPT。実機確認は利用者 (未確認と明記して渡す)。

## 8. 統括・利用者の判断 (2026-12-10 決定済み)

**利用者の決定 (2026-12-10、統括経由・選択肢で回答): 下の 5 つとも推奨どおり。**
動画の回転は v6.0.0 に入れ、一覧でサムネイルを回していた動画は再生も同じ向きで回る (更新履歴に書く)。
回転キーは R / Shift+R。F12 では一時表示を出しタイトルは変えない。編集ツール・360 度・比較・魚眼・3D 写真では反転しない。
シークバーのプレビューと動画タイルのサムネイルは、v6 では回転も反転もしない。
R / Shift+R が FsVideo のほかの action・全画面のほかの文脈と衝突しないことは、keymap の衝突検査のテストで確かめる (統括の指示)。

以下は決定前に出した論点と推奨 (記録として残す)。

1. **動画の回転を v6.0.0 に入れるか**: 推奨は入れる。保存先が既にリリース済みで、キー・保存の新設が要らず、presenter の向きの合成は反転と同じ経路のため。
2. **既存の動画サムネイルの回転を再生にも効かせるか**: 推奨は効かせる (サムネイルと再生の向きがそろう)。一覧で回したことがある利用者は再生も回る。更新履歴に書く。
3. **動画の回転のキー**: 推奨は `VideoRotateCw` = R、`VideoRotateCcw` = Shift+R (L はループと衝突)。
4. **F12 の別ウィンドウのタイトル**: 推奨は変えない (§6)。一時通知で知らせる。
5. **反転しない表示 (§2.1)**: 推奨のとおり、編集ツール中・360・比較・魚眼/板の傾け・3D 写真は反転せずに描く。

## 9. まれな失敗の扱い

反転は保存しない表示状態なので、保存の失敗は起きない。動画の回転の保存は既存の `apply_rotation` の失敗の扱い (DB 障害時もセッション中は表示を更新) をそのまま使う。
まれな失敗は既定の割り切り (ログ + 通知) とし、新しい回復処理は作らない。

## 10. 実装記録

(実装後に追記する)
