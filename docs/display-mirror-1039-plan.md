# 左右反転表示と動画の回転 (§1.1039) 設計

- 状態: 実装済み・独立実装レビュー r3 ACCEPT (2026-12-10、§10.12)。設計は r4 (ClaudeCode Opus 5.5)。r1〜r3 は独立レビュー (Sol xhigh) で REJECT (r1: P1×6・P2×2・P3×1、r2: P1×4・P2×2、r3: P1×1・P2×1・P3×1)、r4 で全件に対応。紙めくりの制限 (§2.1) は統括の仮決定・利用者の確認待ち。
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

### 4.5 動画の表示以外への反映 (v6.0.0、判断は §8)

- シークバーのプレビュー・動画タイル (S) のサムネイル: ストリームの向きだけで作った RGBA を表示しており、利用者の回転・反転は反映しない。
  再生画面だけが回る・反転する。将来の拡張点として記録する (サムネイルの再生成ではなく、描くときに回す形が候補)。
- 動画の静止画キャプチャ (Ctrl+S・コピー・本への追加・外部ツールへ現在フレームを渡す操作):
  回転は入れる (統括の仮決定 2026-12-10、利用者の確認待ち)。反転は入れない。
  ストリームの向き→要求時点の利用者の回転の順で出力画素に適用する。workerへ回転値を渡し、UI側に同期DB読み込みを増やさない。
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
| 静止画の全画面の「…」(その他の機能) パネル | 「左右反転」(右端に ON / OFF。隣のピクセルグリッド等の行と同じ表示。実装で ✓ 案から揃えた) | `FullscreenOverflowItemId` に `DisplayMirror` を 1 つ足す (保存されない enum。`fixed_order` の末尾の「別ウィンドウ表示」の前など、表示系の近く) |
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

## 8. 統括・利用者の判断 (2026-12-10)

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
6. **動画の静止画キャプチャの回転 (統括の仮決定 2026-12-10、利用者の確認待ち)**:
   A = 入れる。画像の通常コピー・編集付きコピー・範囲キャプチャと同じく、保存済み回転を出力へ反映する。
   合成順はstream→利用者回転。要求時点の値をworkerへ渡す。表示専用の左右反転は入れない。

## 9. まれな失敗の扱い

反転は保存しない表示状態なので、保存の失敗は起きない。動画の回転の保存は既存の `apply_rotation` の失敗の扱い (DB 障害時もセッション中は表示を更新) をそのまま使う。
まれな失敗は既定の割り切り (ログ + 通知) とし、新しい回復処理は作らない。

## 10. 実装記録

### 10.1 段1の変更 (2026-12-10)

反転の段1を実装。コレクション直下画像をF12独立窓へ新規入場する経路の初回通知は出ない
(下記10.4、既知の制限として設計担当が判断)。動画の回転 (§4.2・§4.4、VideoRotate*) は未実装で、
presenterの `source_user_rotation` はIDENTITY固定の器だけを置いた。
`App::display_mirror` は起動時OFF・非永続の唯一の操作状態。
`display_mirror_effective_for_view` は現在投影中のcontextのexclusive表示と、
foregroundが所有する編集・比較の事実から実効値を返す。
別contextを一時mountしてもforegroundの編集・比較をその窓の事実として扱わない。
動画へは要求値を送り、360の除外はpresenterの共通合成関数で行う。

- 画像: 必須 `mirror_x`、`DisplayMirrorAxis`、正逆写像・頂点・部分coverage・可視ROI、
  `with_display_mirror` 再束縛、ルーペ、紙めくりの適格/保持/bind/同一性。
- 動画: `VideoOrientation::then` と定数、raw streamと表示指定の分離、visual commandのlatest slot・
  初期適用・router・paused更新・再作成再送、全contextのlive/parkedとsource-swap pendingへの配送。
- 操作: FsCommon/Press/既定なしの `FsDisplayMirrorToggle`、native転送・ヘルプ、
  画像/動画の「…」と全画面右クリック。画像の「…」は項目12行＋構成編集1行の13行。
- 表示: メインの閲覧中だけタイトル末尾へ「(左右反転)」。F12タイトルは変更せず、
  切替と一覧からの入場に既存通知を使用。全viewportに再描画を要求する。
  入場通知は `fullscreen_idx` が空かつ既存の `fs_open_intent_from_grid` がある確定境界で判定し、
  VST初期化待ちの早期returnより前で出す。内部のフォルダ/本のclose→reopenは通知しない。

### 10.2 画像の生成・再利用台帳

実装開始時に `rg` で入力struct・transform/geometry・頂点生成・自由描画APIの呼出しを列挙した。
各生成元で必須値を明示し、struct updateによる再利用では値の継承/上書きを確認した。

| 分類 | 生成・利用箇所 | 段1の値・扱い |
| --- | --- | --- |
| frame入力 | `draw_fs_image` / selected-source、通常単ページ、Zの入力、連結読み | projected contextの実効値 |
| frame入力 | `fs_spread_page_transform_input`、`resolve_spread_page_transforms`、白紙companion配置 | 各ページの実効値を継承。ページの並びと配置は不変 |
| frame入力 | navigatorの縮小図・入力写像、capture regionの選択 | 本体の値/写像を継承。出力画素には含めない |
| frame入力 | `canonical_demand.rs` の単ページ/見開きROI | 実描画と同じhelper/幾何。反転中の紙めくり需要はIneligible |
| frame入力 | `app.rs` のsnapshot生成とROI transform | mount済み所有contextの実効値を記録 |
| 再利用 | `FsCapturedWhitePageGeometry::reprojected_real_transform`、holdover/captured layout | 保持した配置のまま現在の実効値へ再束縛 |
| 再利用 | resolved transformを使う再描画、PlaneViewの `accepted.input` | 通常描画は再束縛、PlaneView入力はfalse |
| 凍結 | `DetachedImageWindowSnapshot` / FrozenPage / Deferred view | 捕捉値を保持し、非アクティブの直接描画へ渡す。再束縛しない |
| 自由API | `ImagePaintQuad::from_rect`、`source_region_texture_quad`、自由 `paint_source_coverage_texture`、gpu_lanczosの両 `paint_source_region` | 必須の `Option<DisplayMirrorAxis>`。その描画のpaint中心から導く |
| 除外 | 比較2経路、360、PlaneView/Depth shader、類似preview、編集canvas | false / 自由APIはNone |
| 除外 | depth export、export input、SNS分割出力、clipboard/capture出力、各既存試験の基準入力 | false。元の出力契約を保つ |

`translated_by` で移した後も軸はその時点のpaint rectから導く。
部分coverageはUVを入れ替えず位置だけを鏡映する。ルーペは全体の中心で画像と背景を同時に鏡映する。
紙めくりはTurning/Offered/設定OFFのCompletingで反転ON時に保持を採らず、
ONの通常描画がcompletionに記録された後OFFへ戻っても `same_page_turn_view` の不一致で排除する。

### 10.3 presenterの向きの読み取り台帳

| 旧 `self.orientation` の用途 | 現在の境界 |
| --- | --- |
| `set_video_geometry` / frame geometry受理 | raw `stream_orientation` だけを保存。transformは実効値 |
| `present` / surface寸法判定 / fallback key | `effective_orientation(frame.orientation)` |
| `prepare_display_resources` / scale preparation plan・signature | 実効値 |
| `present_reusing_surface` のgeometry比較 | 現在指定を合成した実効値同士。保存はraw |
| surface swap / DComp transform | transformへ実効値、保存へraw |
| `copy_frame_into_backbuffer` / zoom source rect | 実効値 |
| `update_video_visual_transform` | 実効値。利用者指定だけの変更もLegacySourceでは明示commit |
| 360へ出入り | 同じhelperで利用者指定の合成を除外/復帰 |
| presenter再作成 | geometryはrawで復元し、保持していたdisplay mirror要求を再送 |
| geometryの診断ログ | raw stream値を記録 (合成済み値を再保存しない) |
| UI側拡大幾何・ページ寸法 | 共通 `effective_display_orientation` を使用 |

`self.orientation` の読み取り/書き込みは残していない。
raw streamの書き込みは `set_video_geometry`、surface再利用時、surface swap時の3境界。
表示指定はsourceに依存せず、初期configとlatest slot 36 (全37 slot) を通る。

### 10.4 設計との差・実装時の判断

- **既知の制限 (設計担当の判断、2026-12-10)**: `start_active_detached_collection_root_image` はfresh/resume共用で、
  既存 `fs_open_intent_from_grid` をfalseにして `open_fullscreen` へ入る。そのためコレクション直下の画像をF12の新しい窓で
  開いたときは、一覧からの入場の一時通知が出ない。通知を出すには通知の判定から `DetachedWindowState::Opening` / `Resuming`
  を読む新しい依存が要り、detached の凍結ルール (§6 で合意した範囲) を超える。通知は反転中であることを知らせる補助で、
  切り替えの通知・反転した絵そのものは出るため、この経路の入場通知は出さないことにした (detached リワークで入場の
  型付き事実ができたら、そこから出す)。
- 編集開始の通知は追加しなかった。6ツールの `enter_*` が別々にあり、共通のnavigation admissionは
  初期受付と非同期完了の再検査にも使うため、「入場が成功した1回」の共通境界ではない。
  §2.1の条件に従い、マニュアルへ一時的な除外を記した。
- 凍結ページの `paint_rect_norm` は元々full image rectを持ち、`uv_rect` はfull固定だった。
  trim時の鏡映軸をfull中心にしないため、既存 `uv_rect` に捕捉したtransformのtrim/split範囲を記録する。
  新しい軸/状態の保存先は足さず、直接描画でpaint rectを復元する。既存trim見開き試験のfull UV期待を
  左 `(0,0.1)–(0.8,0.9)`・右 `(0.2,0)–(1,0.8)` の具体的な範囲へ更新し、矩形/clipの検査は維持した。
- ページ寸法cacheは通常flat表示の基準寸法なので、その合成関数のpanorama引数はfalse。
  反転自体で寸法は変わらない。動画の実表示と拡大入力はそのcontextの360事実を使う。
- 「…」のチェックは既存status/metadataを使い、右クリックは共通MenuNodeの既存チェック文字形式。
  右クリック項目は永続catalogの `ContextMenuItemId::ToggleDisplayMirror` に登録し、回転の直後を既定位置とする。

### 10.5 追加・拡張した試験

すべての共通filterは `display_mirror_1039`。以下は試験定義であり、実行結果ではない。
既存画像「…」と `native_video_more_popup` のfixtureは反転項目/ONチェックを含むよう更新し、PNGは生成していない。

- `src/app/native_video.rs`: `display_mirror_1039_native_handler_and_help_use_custom_shared_action`
- `src/app/tests/display_mirror_1039.rs`: `display_mirror_1039_actual_open_notifies_grid_entry_but_not_continuation`
- `src/app/tests/display_mirror_1039.rs`: `display_mirror_1039_depth_and_plane_exclusions_restore_requested_value`
- `src/app/tests/display_mirror_1039.rs`: `display_mirror_1039_exclusive_and_edit_facts_are_explicit`
- `src/app/tests/display_mirror_1039.rs`: `display_mirror_1039_foreground_edit_and_comparison_do_not_exclude_sibling`
- `src/app/tests/display_mirror_1039.rs`: `display_mirror_1039_frozen_snapshot_keeps_capture_orientation`
- `src/app/tests/display_mirror_1039.rs`: `display_mirror_1039_global_request_reaches_each_context_output`
- `src/app/tests/display_mirror_1039.rs`: `display_mirror_1039_panorama_and_sns_exclusions_restore_requested_value`
- `src/app/tests/display_mirror_1039.rs`: `display_mirror_1039_runtime_state_exclusions_and_settings`
- `src/app/tests/display_mirror_1039.rs`: `display_mirror_1039_title_and_entry_feedback`
- `src/app/tests/display_mirror_1039.rs`: `display_mirror_1039_video_startup_wait_delivers_once_after_native_attach`
- `src/context_menu_model.rs`: `display_mirror_1039_menu_check_and_shortcut_follow_requested_state`
- `src/context_menu_model.rs`: `display_mirror_1039_menu_is_fullscreen_image_and_video_only`
- `src/displayed_image_transform.rs`: `display_mirror_1039_expected_coordinates_all_rotations_and_free_rotation`
- `src/displayed_image_transform.rs`: `display_mirror_1039_partial_coverage_and_clipped_roi_have_expected_positions`
- `src/displayed_image_transform.rs`: `display_mirror_1039_trim_split_and_translated_spread_use_current_paint_center`
- `src/gpu_lanczos.rs`: `display_mirror_1039_canonical_spread_roi_and_prepare_key_match_paint`
- `src/keymap.rs`: `display_mirror_1039_action_is_unbound_shared_fullscreen_press`
- `src/keymap.rs`: `display_mirror_1039_custom_press_is_consumed_once`
- `src/keymap.rs`: `display_mirror_1039_native_forwarding_tracks_custom_binding_and_clear`
- `src/ui_dialogs/context_menu.rs`: `display_mirror_1039_context_menu_dispatch_rejects_grid_and_audio`
- `src/ui_dialogs/context_menu.rs`: `display_mirror_1039_context_menu_dispatch_toggles_both_viewer_kinds`
- `src/ui_dialogs/context_menu.rs`: `display_mirror_1039_context_menu_reads_app_check_and_effective_shortcut`
- `src/ui_fullscreen.rs`: `display_mirror_1039_frozen_page_uses_baked_trim_axis_after_global_toggle`
- `src/ui_fullscreen.rs`: `display_mirror_1039_fullscreen_handler_consumes_custom_press_once`
- `src/ui_fullscreen.rs`: `display_mirror_1039_holdover_and_captured_white_rebind_on_first_draw`
- `src/ui_fullscreen.rs`: `display_mirror_1039_loupe_pixels_background_and_partial_material`
- `src/ui_fullscreen.rs`: `display_mirror_1039_overflow_row_order_check_and_toggle`
- `src/ui_fullscreen/canonical_demand/tests.rs`: `display_mirror_1039_canonical_demand_is_ineligible_while_mirroring`
- `src/ui_fullscreen/page_turn/display_mirror_1039_tests.rs`: `display_mirror_1039_offered_turning_and_disabled_completing_use_existing_cancellation`
- `src/video/display_metadata.rs`: `display_mirror_1039_effective_orientation_retains_stream_and_excludes_panorama`
- `src/video/display_metadata.rs`: `display_mirror_1039_orientation_composition_table_and_matrices`
- `src/video/frame_refresh_tests.rs`: `display_mirror_1039_hidden_and_panorama_requests_are_retained_without_rendering`
- `src/video/frame_refresh_tests.rs`: `display_mirror_1039_invalidates_preparation_and_applies_desired_scale_once`
- `src/video/frame_refresh_tests.rs`: `display_mirror_1039_latest_slot_and_initial_visual_routing`
- `src/video/frame_refresh_tests.rs`: `display_mirror_1039_native_initial_prime_applies_accepted_pose_geometry_and_visual_state_before_submit`
- `src/video/frame_refresh_tests.rs`: `display_mirror_1039_refreshes_paused_and_playing_frames_without_resetting_zoom`
- `src/video/mod.rs`: `display_mirror_1039_native_overlay_command_preserves_source_epoch`
- `src/video/native_presenter/render_core.rs`: `display_mirror_1039_legacy_commit_and_resolved_surface_use_one_orientation`
- `src/video/native_presenter/render_core.rs`: `display_mirror_1039_native_more_popup_row_emits_command_closes_and_fits_small_viewport`

### 10.6 この実装セッションの確認と未実施検証

実行した静的確認:

- 変更Rustファイルへの直接 `rustfmt --edition 2024` と同じファイル集合の `--check`。
- `git diff --check`。
- `python scripts/check_ui_glyphs.py` (危険なUIグリフ0)。
- `python scripts/check_site_cards.py` (60カード、上限超過0)。
- 必須入力/DTO/config/metadataの168 literalでfield欠落0、自由描画APIの19呼出しで引数数不一致0。
  `render_core.rs` の `self.orientation` 参照0、36個の割当済みcommand slotに重複なし (総枠37、追加slot36)。
- 変更Rust68ファイルの直接rustfmtチェック成功。PNG変更0。追加・拡張試験の定義は40件。

実装の独立レビュー (設計担当が依頼する Sol xhigh) はこの時点では未実施。

未実施:

- cargo build/check/test/nextest/clippy全種 (指示により実行せず)。追加試験の成功は未確認。
- 関連filter、keymap/context menu/変更module、ui_snapshot通常比較とPNG更新・目視、lib全件。
- `build-dev.ps1 -PreserveRuntime` による検証用binary、実機確認、製品起動、コミット。

設計担当への引き継ぎ: 共有runnerで関連試験とlib全件・snapshot更新/目視・検証buildを行う。
上記の既知の制限、凍結DTOの期待更新、編集通知を出さない判断を確認する。段2の動画回転はこの差分に含めない。
紙めくりの新機能範囲の制限は§2.1記載の利用者確認待ちを維持する。

### 10.7 変更ファイル一覧


- `docs/README.md`
- `docs/detached-rework-plan.md`
- `docs/display-mirror-1039-plan.md`
- `docs/display-pipeline.md`
- `docs/key-customization-impl-plan.md`
- `docs/keymap-spec.md`
- `docs/keymap.ini.default`
- `docs/video-architecture.md`
- `htdocs/mimageviewer/index.html`
- `htdocs/mimageviewer/manual/fullscreen.html`
- `htdocs/mimageviewer/manual/video.html`
- `src/app.rs`
- `src/app/depth_export.rs`
- `src/app/depth_view_tests.rs`
- `src/app/display_mirror.rs`
- `src/app/mask_detect/input_tests.rs`
- `src/app/native_video.rs`
- `src/app/page_edit_item_adoption/tests.rs`
- `src/app/page_edit_release_tests.rs`
- `src/app/raw_page_store.rs`
- `src/app/search_nav_entry_inventory_tests.rs`
- `src/app/shortcut_adjust/tests.rs`
- `src/app/tests.rs`
- `src/app/tests/display_mirror_1039.rs`
- `src/app/update_phases.rs`
- `src/app/viewer_context_registry.rs`
- `src/context_menu_model.rs`
- `src/depth_parallax_wgpu.rs`
- `src/display_mirror.rs`
- `src/displayed_image_transform.rs`
- `src/edited_clipboard_copy_tests.rs`
- `src/gpu_lanczos.rs`
- `src/keymap.rs`
- `src/lib.rs`
- `src/page_turn_animation/snapshot_tests.rs`
- `src/plane_view.rs`
- `src/plane_view/precision_tests.rs`
- `src/plane_view/revision_tests.rs`
- `src/plane_view/spread_tests.rs`
- `src/plane_view_wgpu/gpu_tests.rs`
- `src/ref_board/placement_pixels_tests.rs`
- `src/settings.rs`
- `src/ui_adjustment_panel.rs`
- `src/ui_adjustment_panel/click_timing_1679_tests.rs`
- `src/ui_adjustment_panel/shape_undo_investigation_tests.rs`
- `src/ui_crop.rs`
- `src/ui_dialogs/context_menu.rs`
- `src/ui_dialogs/preferences/pages.rs`
- `src/ui_dialogs/ref_board_tests.rs`
- `src/ui_erase.rs`
- `src/ui_fullscreen.rs`
- `src/ui_fullscreen/canonical_demand.rs`
- `src/ui_fullscreen/canonical_demand/tests.rs`
- `src/ui_fullscreen/conceal_preview_tests.rs`
- `src/ui_fullscreen/coverage_tests.rs`
- `src/ui_fullscreen/double_click_close_tests/suppression_906_tests.rs`
- `src/ui_fullscreen/in_page_scroll.rs`
- `src/ui_fullscreen/in_page_scroll/n_scroll_report_850_tests.rs`
- `src/ui_fullscreen/in_page_scroll/smooth_render_tests.rs`
- `src/ui_fullscreen/overlay_navigation_tests.rs`
- `src/ui_fullscreen/page_turn.rs`
- `src/ui_fullscreen/page_turn/binding.rs`
- `src/ui_fullscreen/page_turn/crop_binding_tests.rs`
- `src/ui_fullscreen/page_turn/display_mirror_1039_tests.rs`
- `src/ui_fullscreen/page_turn/prepare_boundary_tests.rs`
- `src/ui_fullscreen/page_turn/prepare_boundary_tests/pan_bounds_tests.rs`
- `src/ui_fullscreen/pan_bounds/projection_tests.rs`
- `src/ui_fullscreen/pan_bounds/tests.rs`
- `src/ui_fullscreen/plane_view_tests.rs`
- `src/ui_fullscreen/plane_view_tests/gpu_tests/additional_coverage.rs`
- `src/ui_fullscreen/plane_view_tests/gpu_tests/revision_input_tests.rs`
- `src/ui_fullscreen/top_bar_name_tests.rs`
- `src/ui_sns_split.rs`
- `src/ui_text.rs`
- `src/video/display_metadata.rs`
- `src/video/frame_refresh.rs`
- `src/video/frame_refresh_tests.rs`
- `src/video/mod.rs`
- `src/video/native_presenter/overlay_draw.rs`
- `src/video/native_presenter/render_core.rs`
- `src/video/native_window_pump.rs`

### 10.8 共有runnerの失敗に対する修正 (2026-12-10)

#### 受領した結果と今回の範囲

設計担当から、関連filterで1439件中7件失敗との報告を受領した。これは設計担当が実行した結果であり、
実装担当は今回もcargoを実行していない。設計担当が先に行った `open_more_popup` の重複除去、
`fs_cache.get(&0).unwrap()` への変更、検索操作の網羅matchへの `FsDisplayMirrorToggle` 追加は保持した。
コレクション直下画像の入場通知は10.4に記録された設計担当判断の既知の制限として維持する。

#### 右クリックメニューの永続catalogと期待値

失敗1の原因は、静的な反転操作を `ContextMenuItemId::from_command` でNoneにし、
固定slotへ置いていたこと。設定一覧と既定メニューのshape検査が要求する永続catalogとの対応が欠けていた。
`ContextMenuItemId::ToggleDisplayMirror` をALL・stable name・label・command対応へ登録し、固定slotを撤去した。
stable nameは `ToggleDisplayMirror`、既定位置は `RotateRight` の直後。
設定画面は既存の `resolved_order` 列挙でこの項目を表示し、移動・非表示・区切り線の編集を受け付ける。

保存形式・DBスキーマ・既存ID名・`resolved_order` の補完規則は変更していない。
新IDを含まない保存済みJSONでは、canonical配列にある新IDのslotを既定位置に残し、
既存IDのslotだけを保存済み順で置き換える従来の規則を使う。
既存項目の相対順・非表示・明示した区切り線と、読み取り後の保存内容を保持する。
旧既定順と逆順の両方、画像/ZIP画像/PDFページ/動画での反映、利用者編集後のJSON往復を試験に追加した。

期待値は次の仕様に合わせて更新した。Gridの期待値は変更していない。

- `default_layout_preserves_representative_menu_sections_exactly`: Fullscreen動画のshapeへ登録済みIDを追加。
- `every_image_page_kind_has_a_stable_fullscreen_label_set`: 画像・ZIP画像・PDFページは回転直後に反転の行、
  動画は反転の行と既存のフレームサムネ設定の行を含む。どれも実装指示の対象kindと一致する。

追加試験 (定義のみ。filterは `display_mirror_1039`):

- `display_mirror_1039_menu_catalog_uses_the_slot_after_rotation`
- `display_mirror_1039_legacy_menu_layout_inserts_default_slot_and_preserves_saved_ids`
- `display_mirror_1039_menu_custom_order_visibility_and_separator_roundtrip`
- `display_mirror_1039_menu_customization_edits_the_registered_row`

#### 「…」パネルの高さと期待値

失敗4/5の原因はproductionの行数不足ではなく、fixtureの「画面高720pt以上なら必ずFits」という古い前提だった。
productionは固定項目12＋構成編集1＝13行を数え、各行48pt・bodyのspacing.y=0、区切りはpainterで描くだけ。
本文は624pt、header44pt＋padding8pt×2でpanelは684pt。上バー44pt＋上下余白12pt×2を含む最小画面高は752pt。
720ptではpanelが上限で652ptへ縮まり、本文592ptに対して内容624ptとなる。受領ログの超過32ptと一致する。
したがってproductionの高さ式・48ptの操作領域・余白は維持した。

- harnessはproductionの高さ上限を受けたときScrolls、全内容が収まるときFitsを要求する。
  fixtureの全項目と順序が `fixed_order` に一致すること、および実content高と行予算の一致も検査する。
- `fullscreen_overflow_panel_tall_viewport_keeps_the_production_body_height` は720ptで本文592pt/Scrolls、
  752ptと800ptで本文624pt/Fitsを期待する。これは新しい行数と画面制約から決まる正しい期待値であり、Fits検査の省略ではない。
- `fullscreen_overflow_panel_snapshot_root_tall_without_scrollbar` は名前どおりスクロール不要の状態を記録するため、
  fixtureを720×800へ変更した。PNGは更新していない。
- 失敗6/7のroot / page_turn_onのPNG差分に対する追加の描画変更はしていない。
  上記tallを含む3枚のPNG更新・目視・通常比較は設計担当に引き継ぐ。

#### 設定OFFのCompletingと反転の往復

失敗3は、`draw_current` 全体を呼んだ後もCompletingが次のframeまで必ず残る、という試験の前提が誤っていた。
`submit_paged_display_unit_at_crop_phase` は先頭で `refresh_page_turn_completion_pages` を呼び、
保持と通常ページのsource/configurationが変われば同じ描画中にもCompletingを退役させる。
受理済みflatの通常の継続退役とは別の経路であり、Completingの寿命をframeだけで決める契約はない。
今回受領したpanicでどのdeactivate reasonが実行されたかは未観測のため断定していない。

`display_mirror_1039_offered_turning_and_disabled_completing_use_existing_cancellation` のstage2を次のように組み直した。

1. 設定boolの直書き＋単独cancelをやめ、本番の `adopt_page_turn_animation_settings` でOFFにする。
   `cancel_for_settings` が作るDeferredの未受理証明と `FlatCompletion::NeedFlat` を確認する。
2. 同じsourceの通常flatページを現在の反転ONで `page_turn_bind_prepared` へ通し、
   `submit_paged_display_unit` を呼ぶ。実際のrefresh/記録経路を通ってCompleting.incomingへ反転した幾何が入ることを確認する。
3. callbackの出力採用前 (`on_receipt.was_accepted() == false`) にOFFへ戻す。
   保持した同じviewなら `page_turn_prepared_held_page` がSomeになることを正対照として確認し、
   mirrorだけfalseのviewはNoneになること、実際の `page_turn_bind_prepared` がONの保持を再採用しないことを確認する。
4. OFFの通常flatを再submitし、Completing.incomingにも反転していない幾何が記録されることを確認する。

stage0/1のOffered/Turningからの通常描画による取消検査は維持した。
検査対象はframe末までの保持ではなく、設計§7の「ONの通常ページが記録された後、退役前にOFFへ戻っても反転保持を再採用しない」。
同一viewの保持採用を認める正対照があるため、mirror一致判定を外した場合にはprepare/bindの検査で失敗する。
製品側の鏡映の採用条件は既にこの要件を満たす形であり、今回の紙めくり変更は試験のみ。

#### この修正セッションで実行した静的確認と引き継ぎ

- 今回修正したRust4ファイル (`context_menu_model.rs`、`ui_dialogs/preferences/pages.rs`、
  `ui_fullscreen.rs`、`ui_fullscreen/page_turn/display_mirror_1039_tests.rs`) への直接rustfmtと `--check` は成功。
- `git diff --check` は成功。`python scripts/check_ui_glyphs.py` は危険なUIグリフ0。
- ソースの静的照合で、catalog/ALL/stable name/command対応と回転直後の位置、固定slot撤去を確認。
  `ContextMenuLayoutSettings` の保存fieldと `resolved_order` がHEADから不変であることを比較した。
  定数から13行・本文624pt・panel684pt・必要画面高752pt、および720/752/800の期待寸法を再計算した。
- 実装の独立レビュー (設計担当が依頼する Sol xhigh) はこの時点では未実施。
- cargoによるコンパイル・試験・実mutation検査・PNG生成/比較・製品起動・コミットは実施していない。
  修正後の関連filterと設定画面の新試験、3枚のPNG更新/目視/通常比較は設計担当の共有runnerへ引き継ぐ。

### 10.9 段2の実装記録 (2026-12-10)

#### 値の所有と配送の台帳

既存の `rotation_key_for_idx` / `rotate_image_cw` / `rotate_image_ccw` / `apply_rotation` を使う。
DBスキーマ・保存キー・画像の回転規則は変更していない。
`app/video_rotation.rs` は起動時に読み込まれる既存の `rotation_page_keys` を参照し、
動画のsource採用・UI幾何の参照で同期DB読み込みを増やさない。
`display_metadata::user_rotation_orientation` が `Rotation` を反転なしの時計回りの向きへ変換する。
合成順はstream → source user rotation → display mirror。360度中は後二者を除外し、要求を保持する。

| 生成・更新・再利用箇所 | 配送する値と採用点 |
|---|---|
| `app.rs` の通常open | 実際の動画パスの保存値を `NativeVideoOutputConfig.user_rotation` へ渡す |
| `native_video.rs` の直接fast-swap | targetパスの最新値を必須 `SwitchSourcePayload.user_rotation` へ渡す |
| 同ファイルの遅延切替の確定 | 保留の作成時ではなく、sourceを作って採用する時点でtargetの最新値をpayloadへ渡す |
| 動画→音声モードのpresenter生成・映像へ戻す際のfallback | 現在sourceの保存値を初期configへ渡す |
| native側の通常生成・source採用 | `PresenterSourceState.user_rotation` とpresenterの `source_user_rotation` を初期化する |
| presenter作り直し | 採用済みsourceが保持する値を `NativeRenderConfig.user_rotation` へ引き継ぐ |
| 回転ownerの変更 | `rotation_page_owner_changed` の変更キーを起点に全contextのlive/parked出力を巡回し、実際のplayerパスが一致するsourceへ各出力自身のepoch付きcommandを送る |
| 遅延切替待ちの出力 | 不変の `NativeVideoSourceSwapPending.from_path` で旧sourceを識別する。targetのlist indexに旧sourceの回転を結び付けない |
| 拡大と寸法 | 一致するsourceのnative拡大・contextの拡大状態を解除し、そのcontextのページ寸法cacheを更新。zoom source geometry・ページ寸法も同じ実効の向きを使う |

変更のない絶対角度の再指定ではownerの変更キーが空になり、送信・拡大解除は行わない。
同じファイルを別の窓で開いたsourceへも更新し、別のパスには送信も拡大解除もしない。
巡回は段1と同じ既存のcontext出力への配送であり、detached述語・viewport経路は変更していない。

#### commandの規則と表示面の境界

`SetVideoSourceRotation { source_epoch, rotation }` は既存のlatest slot方式に合わせ、
出力ごとの単一slot 37 (全38slot) で最後に送られたcommandだけを保持する。
sourceごとにslotを増やさず、routerで現在epochとの一致を確認してからsource/presenterを更新する。
初期visual command・通常router・`NativeFrameRefreshPresenter` に登録し、停止中も現在frameを描き直す。
実効値が変わる場合だけLegacySourceのtransform更新、DisplayResolvedの準備破棄を行う。
古いepochのcommandは新sourceの状態を変更しない。

source採用に手動変更用のtransform更新を流用すると、旧swapchainの画素に新sourceの回転が先に掛かる。
`SetNavigationPreview` も実描画はcommand drain後のため、同じdrain内のsource切替を必ず隠す保証はない。
このためsource採用と手動更新を分け、LegacySourceの適用済みの向きを既存のsurface content型へ持たせる。
source採用時は要求を保持し、最初の新frameで向きの違いをsurface contentの変更として検出する。
同寸法でも既存のsurface交換経路により、新しい画素とtransformを同一Commitで採用する。
resize・bars・後着VideoInfoの汎用transformも適用済みの値を使い、旧面へ新要求を漏らさない。
同sourceの手動変更では既存の現在frameの所有を使い、その面へ直接適用する。
専用のpending bool・待機・再試行・毎frameの無条件Commitは追加しない。

#### 操作・期待値と変更ファイル

`VideoRotateCw` / `VideoRotateCcw` は `FsVideo` / `Press`、既定R / Shift+R。
登録・ini・設定一覧・native転送・ヘルプ・検索操作の網羅matchへ追加した。
画像用 `FsRotateCw/Ccw` は動画で消費せず、egui/nativeとも共通の動画action処理から既存の回転保存へ渡す。
動画の全画面の右クリックには既存の `RotateLeft/RotateRight` IDを使い、動画用の実効キーを表示する。
保存済みメニューレイアウトのID・保存形式・補完規則は変更しない。
動画の「…」ポップアップとゲームパッド選択リングは拡張していない。

既存メニュー試験の動画のshape/ラベル期待値は、仕様で追加した回転2項目を含む列へ更新した。
設定画面の対象外項目を検査するfixtureは、動画でも有効になったRotateLeftから、
動画で引き続き対象外のCopyEditBundleへ変更した。対象外表示自体の検査は維持する。

変更箇所:

- `src/app.rs`、`src/app/native_video.rs`、新規 `src/app/video_rotation.rs`。
- `src/video/display_metadata.rs`、`src/video/mod.rs`、`src/video/frame_refresh.rs`、
  `src/video/native_presenter/render_core.rs`、`src/video/native_window_pump.rs`。
- `src/keymap.rs`、`src/context_menu_model.rs`、`src/ui_fullscreen.rs`、
  `src/ui_dialogs/context_menu.rs`、`src/ui_dialogs/preferences.rs`。
- `src/app/tests.rs`、`src/app/tests/startup_restore.rs`、`src/app/search_nav_entry_inventory_tests.rs`、
  新規 `src/app/tests/video_rotation_1039.rs`、新規 `src/ui_fullscreen/video_rotation_1039_tests.rs`、
  `src/video/frame_refresh_tests.rs`、`src/dcomp_presenter_test.rs` と上記ファイル内の試験。
- `docs/keymap-spec.md`、`docs/key-customization-impl-plan.md`、`docs/keymap.ini.default`、
  `docs/video-architecture.md`、本節、`htdocs/mimageviewer/manual/video.html`、
  `htdocs/mimageviewer/manual/fullscreen.html`、`htdocs/mimageviewer/index.html`。

#### 設計との差・設計担当への確認

surfaceの適用済みの向きとsource要求の分離は、§4.2の「前sourceの向きを新sourceへ残さず、
新sourceの回転も旧表示へ先に掛けない」契約を満たすための具体化。
既存のsurface交換経路を使い、通常の同source手動更新は維持する。

§4.5の整合確認では、画像の通常コピー・編集付きコピー・範囲キャプチャは保存済み回転を反映する一方、
動画キャプチャには入っていなかった。統括の仮決定 A (2026-12-10、利用者の確認待ち) を受け、
動画の静止画キャプチャにも要求時点の保存済み回転を含める実装へ変更した。具体的な入口と追加試験は本節の追補に記録する。
表示専用の左右反転は出力に含めない。

#### 追加した試験 (定義のみ)

共通filterは `video_rotation_1039`。初回に以下26件を追加し、本節末尾の追補で6件を追加した (計32件)。
幾何は往復の一致ではなく期待寸法・行列値を検査する。

- `video_rotation_1039_persisted_quarter_turns_compose_after_stream_before_mirror`
- `video_rotation_1039_paused_playing_and_late_geometry_keep_source_rotation`
- `video_rotation_1039_source_rotation_invalidates_preparation_then_renders_once`
- `video_rotation_1039_source_adoption_first_frame_and_stale_epoch_use_adopted_rotation`
- `video_rotation_1039_panorama_retains_rotation_request_and_restores_on_exit`
- `video_rotation_1039_latest_rotation_is_epoch_tagged_and_initial_visual`
- `video_rotation_1039_source_gap_edits_and_late_metadata_do_not_commit_old_pixels`
- `video_rotation_1039_initial_and_recreated_core_orientation_initialization`
- `video_rotation_1039_applied_surface_orientation_survives_source_adoption_and_layout_updates`
- `video_rotation_1039_manual_commit_publishes_applied_orientation_only_after_success`
- `video_rotation_1039_legacy_and_resolved_transform_materialize_rotation_once`
- `video_rotation_1039_rotation_db_update_reaches_same_path_contexts_and_resets_zoom`
- `video_rotation_1039_keyed_owner_clear_updates_live_rotation_without_changing_schema`
- `video_rotation_1039_deferred_output_uses_displayed_source_path_not_target_index`
- `video_rotation_1039_native_keys_update_database_deliver_and_ignore_repeat`
- `video_rotation_1039_page_dimensions_compose_sar_stream_user_rotation_and_mirror`
- `video_rotation_1039_dimension_owners_read_each_source_rotation_without_hydrating_slots`
- `video_rotation_1039_video_handler_preserves_image_rotation_edges`
- `video_rotation_1039_egui_video_keys_reach_shared_source_rotation_dispatch_once`
- `video_rotation_1039_egui_context_menu_keeps_video_rotation_edges`
- `video_rotation_1039_actions_register_defaults_ini_and_settings`
- `video_rotation_1039_defaults_pass_existing_fullscreen_conflict_detector`
- `video_rotation_1039_native_forwarding_tracks_defaults_rebinding_and_clear`
- `video_rotation_1039_fullscreen_menu_reuses_rotation_catalog_and_customization`
- `video_rotation_1039_fullscreen_menu_keeps_frame_thumbnail_and_adds_rotation`
- `video_rotation_1039_menu_labels_follow_video_bindings_without_changing_image_or_grid`

keymapの衝突検査は既存の `binding_conflicts` を使う。既定値を明示overrideして検査対象にし、
Global・FsCommon・Rating・FsVideoの競合する割当を正対照として検出する。
画像用actionとのR共有が衝突しないことと、動画で画像用actionを消費しないことは別々に検査する。
source切替・準備破棄・停止中再描画は実際の共通router/refresh経路で、通常生成/作り直し・
適用済み面・同寸法交換・Commit失敗時の所有は本番が使うpure helperで検査する。
HWND/DCompを伴う実行とsource生成から画面出力までの実機結合試験は、これらのheadless試験では未確認。

#### この段の初回で実行した静的確認と未実行の検証

- 変更したRust20ファイルへ `rustfmt --edition 2024 --config skip_children=true --check` を直接実行して成功。
  編集したファイルの整形も直接rustfmtで行った。
- `git diff --check` は成功。`python scripts/check_ui_glyphs.py` は危険なUIグリフ0。
- `python scripts/check_site_cards.py` は60枚すべて文字数上限内。
- ソースの `video_rotation_1039` 試験定義26件と本節の名前が完全に一致することをPythonで照合した。
  初回のdiffで `rotation_db.rs`・`CHANGELOG.md`・PNGが変更されていないことも確認した。
- `rg` とソース読解で初期config・source payload・作り直し・手動commandの生成と読取を列挙した。
  geometry helperの全呼出し、epoch判定後の更新、store-onlyなsource採用、
  surface交換のcopy→Commit→適用値公開の順を静的に確認した。

cargoによるコンパイル・check・test・nextest・clippy、検証バイナリのビルド、製品起動、
PNG生成/更新/比較、コミットは行っていない。
共有runnerへはまずfilter `video_rotation_1039` を引き継ぐ。
関連回帰のfilter候補は `display_mirror_1039|keymap|context_menu|frame_refresh|render_core|search_nav_entry_inventory`。
実機では回転の異なる動画間の通常open/直接切替/遅延切替での旧面保持と最初のframe、
停止中の回転・反転、360度往復、presenter作り直し、同じ動画を開いた複数窓の拡大解除を確認する必要がある。

#### 段2追補: 入力試験と動画の静止画キャプチャ (2026-12-10)

設計担当から、共有runnerの関連2374件で
`video_rotation_1039_egui_context_menu_keeps_video_rotation_edges` だけが失敗したとの報告を受領した。
原因は試験が `handle_video_input` を直接呼び、Appのpass単位の入力ownerを確立していなかったこと。
`keymap_owner_blocks_shortcuts` はowner不在を既定で拒否するため、後続の確認用 `consume_action` もfalseになる。
Rをハンドラが消費した証拠にはならない。productionの回転consumerはメニュー判定をconsumeより前に行い、
それ以外の動画consumerにR / Shift+Rの既定割当はない。

画像側は `handle_fs_key_input` の共通経路でownerを確立する。
既存の `rotation_menu_preserves_rotation_shortcuts_and_source_seek_keeps_early_return` もこの経路を使う。
同試験の回転popupはR/Lを許可し、seek popupは早期returnする。popupごとに入力規則が異なるので、
どのメニューでも画像と動画の全キーを一律に捨てるような変更はしない。
今回の動画試験は本番と同じ `keyboard_owner_for_pass` を先に呼び、Rの入力到着、
右クリックメニュー中の非回転とedge保持、閉じた後の同じキーによる回転・単独消費を検査する。
回転を抑止する製品コードと期待値は変更せず、試験の呼出し前提を修正した。

キャプチャは§4.5・§8の統括の仮決定Aを実装した (利用者の確認待ち)。
UI側の要求では、段2の起動時読み込み済み `rotation_page_keys` を参照する。
workerでstream orientationを画素化してから、画像側と共通の `capture::rotate_dynamic_image` を適用する。
回転なしでは従来の `orient_rgba` の戻り値をそのまま返し、画素・寸法・alphaを変えない。
新しいDB読み込み、左右反転の引数、workerの追加状態は持たせない。

| キャプチャの入口・利用箇所 | 要求と受け渡し |
|---|---|
| native/eguiのCtrl+S、キャプチャパレットの保存、既存ゲームパッドの保存操作 | `save_video_frame_to_file` → `video_frame_capture_request` が実際のplayerパス・PTS・保存済み回転をsnapshotし、既存save workerから必須回転引数付き `screenshot::capture_frame` を呼ぶ |
| キャプチャパレットのコピー | `copy_video_frame_to_clipboard` が同じ要求helperを使い、既存copy workerへ渡す |
| native/egui/既存ゲームパッドの本への追加 | `add_current_video_frame_to_active_book` が同じ要求helperを使い、必須 `BookPageSource::VideoFrame.user_rotation` で本workerの `write_source` へ渡す。出力済み画素へ元動画の編集を再コピーしない |
| 外部ツールへ「表示中のフレーム」を渡す | `ExternalRequestSnapshots.video_frame` が要求時点の回転を保持し、`MaterializeSource::VideoFrame.user_rotation` → materializer worker → 同じcapture helperへ渡す。準備中に回転を変更しても元の要求値を使う |
| materializerの一時出力の再利用 | `MaterializeSource` の既存Eq/Hashに回転を含め、同じパス・PTSでも異なる回転の出力を再利用しない。`Rotation` にはHashのderiveだけを追加し、DBスキーマ・保存キーは変更しない |
| 同じdecode helperを使うタスクバーのサムネイル、release-checkのピンfixture、従来のdecode試験 | 明示的に `Rotation::None` を渡し、表示補助・代表フレームの生成は従来のstreamの向きを保つ。シークpreview・タイル・Remoteの経路は変更しない |

遅延切替中などに一覧のslotが次sourceを指していても、キャプチャ要求は現在playerの実パスで回転を取得する。
要求後の回転変更でqueued workerの出力が変わることはない。
保存・コピーをモーダル化する必要はなく、要求に既存値をsnapshotして非同期処理の組合せを減らした。

この追補の変更箇所は `src/ui_fullscreen.rs`、`src/ui_fullscreen/video_rotation_1039_tests.rs`、
`src/video/screenshot.rs`、`src/books.rs`、`src/external_tool.rs`、`src/materializer.rs`、
`src/rotation_db.rs`、`src/dwm_iconic_thumbnail.rs`、`src/ref_board/prepare_worker.rs`、
`src/test_script/release_checks.rs`、本設計書、`docs/video-architecture.md`、
`htdocs/mimageviewer/manual/video.html`。後二つにもキャプチャへの回転の反映を記載した。

追加試験6件 (定義のみ、filter `video_rotation_1039`):

- `video_rotation_1039_capture_without_user_rotation_is_bit_identical`: streamの8方向について従来の出力とbyte単位で一致。
- `video_rotation_1039_capture_quarter_turns_place_asymmetric_pixels_at_expected_coordinates`: 3×2の非対称RGBA画素について90/180/270度の期待座標・寸法・alphaを検査。
- `video_rotation_1039_capture_stream_then_user_matches_screen_without_display_mirror`: streamの回転/反射8通りと利用者回転4通りで画面の実効方向と一致。streamの反射を含めることで合成順の逆転も区別。
- `video_rotation_1039_capture_request_snapshots_displayed_path_rotation_without_database_read`: 現在playerの実パス・要求時点の回転を使い、DBを読まない。
- `video_rotation_1039_external_frame_request_keeps_captured_rotation`: 外部ツールの実際のsnapshot/要求生成を通し、後の回転変更を取り込まない。
- `video_rotation_1039_materialized_frame_cache_separates_saved_rotations`: 既存動画fixtureで異なる回転の実体化出力が別になり、同じ回転の再要求は再利用される。

この追補で実行した静的確認:

- この追補のRust10ファイルを直接rustfmtで整形し、直接 `--check` が成功した。
  最後に段2全体の変更Rust28ファイルも `rustfmt --edition 2024 --config skip_children=true --check` で成功した。
- `git diff --check` は成功。`python scripts/check_ui_glyphs.py` は危険なUIグリフ0。
- Pythonでcapture APIの全8呼出しが回転引数を明示すること、段2の試験定義32件と§10.9の名前の一致を照合した。
  全repositoryのRustを `rg` で検索し、API呼出し・動画frame要求の生成/消費に追加の入口がないことも確認した。
- `rotation_db.rs` のdiffはHashのderive追加だけで、スキーマ・保存キーは不変。
  `CHANGELOG.md` とrepositoryのPNGが変更されていないことも確認した。

この追補でもcargoによるコンパイル・試験・ビルド、製品起動、PNG生成/更新/比較、コミットは未実施。
共有runnerにはまず `video_rotation_1039`、関連回帰には `screenshot|materializer|books|front_popup_input` を引き継ぐ。
利用者による仮決定Aの確認と、実機での保存・コピー・本への追加・外部ツールへのフレーム出力の確認は未実施。

### 10.10 実装レビュー r1 への対応

#### 1. 新規動画への反転通知

原因は、`open_fullscreen` でplayer作成前に通知し、nativeの配送先がないまま破棄していたこと。
通常動画の描画はegui側の通知描画へ進まないため、Appの通知呼出し履歴だけでは表示を保証できなかった。

入場の事実を運ぶため、既存のcontext所有の `fs_open_intent_from_grid` を
`FsGridOpenIntent::{None, Grid, ViewerEntry}` に置き換えた。
一覧起点と新規閲覧への入場を区別し、既存の一覧起点の条件は `is_from_grid()` で同じboolとして読む。
Appへ並列の通知bool/Optionを足さず、既存のtake/restore・contextのsnapshot/swap・cancel/closeのownerを使う。
入場の分類は従来と同じ「fullscreen_idxが空で、一覧起点のopenが受理された」境界で決める。
すでに閲覧中なら、一覧起点であっても新規入場にはしない。

| 同型の入口・終了 | 通知とopen情報の扱い |
|---|---|
| 静止画、および既存playerのある動画へ新規入場 | 従来のopen確定境界で既存通知経路を使う |
| 新しい動画の通常open | 早いegui通知を出さず、player/outputのcache採用後に `ShowToast` へ一度配送 |
| VST起動待ち | 当初はdeferred indexとAppへ戻したintentで保持していたが、終了境界が分離していたため§10.11で要求自身の所有へ修正。実loadの完了境界で配送 |
| decoder待ち・detached host待ち | `NativeVideoOpenPending.from_grid` で同じtyped intentを持ち、ready pollから通常loadへ戻す |
| source swap・動画送り・同じviewer内のopen | 新規入場ではないので通知しない。回転payloadの生成はそれぞれのsource採用境界で行う |
| 待機の取消・対象変更・close・contextの破棄 | 既存のrequest退役/resetでintentも破棄。時間待ちの再送や他contextへの通知移動を追加しない |
| 通常ウィンドウ表示・反転OFF | 既存の通知可視性条件で抑止。全画面/F12の通知方針は同じ |

起動待ち中は通知呼出し履歴を成功条件にせず、既存のdisconnected-open seamへ初期outputのreceiverを残す
`native_probe` を追加し、実際のcommand busから `ShowToast` を検査する。
起動/host/decoder待ち中に回転を変更した場合も、作成する実configが最新値を持つことを同時に検査する。
待機をモーダル化したり通知専用の復旧状態を作る必要はなく、既存openの情報を採用時点まで運ぶ形へ簡素化した。

#### 2. 動画回転のrepeat

原因はeguiの回転consumerだけが `consume_action` でrepeatを許可し、nativeの `!repeat` と異なっていたこと。
egui側を `consume_action_no_repeat` に統一した。repeat edgeは消費するが、回転・保存・配送・拡大解除は再実行しない。

同型経路は、通常/root/全画面viewportの共通 `handle_fs_key_input` → `handle_video_input`、
nativeのaction解決→dispatch、全画面右クリックのRotateLeft/Right、一覧のGridRotate、画像限定のゲームパッド回転。
nativeは既にrepeatを拒否し、メニューは単独commandを既存 `rotate_image_*` へ送り、ゲームパッドの対象は拡張しない。
画像用 `FsRotate*` の消費条件や既存画像のrepeat方針は変更しない。

handler-level試験では、実際にキーを保持してeguiがrepeatと判定する複数passを通す。
初回と離した後の再押下はDB更新とnative配送が起き、その間のrepeatでは回転値・command件数・
fixture DBの別接続の `PRAGMA data_version`・zoom状態が変わらないことを検査する。
本番に書込みカウンタを追加していない。

#### 3. source生成境界の試験

従来の通常open/fast-swap/遅延切替という試験は、同じ手製payloadを採用helperへ渡すだけで、
Appのconfig/payload生成と保留中の更新を検査していなかった。
受信側の採用・初回frame・stale epochの試験は実際の範囲に合わせた名前へ改め、疑似deferred分岐を削除した。

| 本番の生成・採用境界 | 今回の検査 |
|---|---|
| 通常openの `start_fs_load` → `build_video_player_for_open` → 実 `open_with_output_consumer` 引数 | 異なる動画の90/270度、mirrorの初期config、実outputの初期epoch=0を観測 |
| 直接fast-swapの `start_native_video_source_swap` | 実際に作る後継playerのパス・新規presenterを作らないこと、command busへ送るpayloadの最新回転・epoch・filename・preparingを観測 |
| 遅延source切替のenqueue→待機poll→確定 | 待機中は後継open/payload/epoch採番なし。待機中の90→270度変更後に実pollを進め、270度のpayloadと採番されたepochを観測 |
| 遅延source切替のtarget差替え | 最後のtargetのパス・回転だけを持つpayloadが一度生成され、古いtargetの編集が新sourceへ渡らないことを観測 |
| presenter再生成 | 本番の実 `NativeRenderConfig` 生成を `recreated_native_render_config` へ抽出。source採用とepoch付き回転編集の後、古い初期configではなく現在 `PresenterSourceState.user_rotation` から生成されることを検査 |

同型の動画→音声VSTシェル生成と映像へ戻すfallbackのconfigも列挙し、既存の現在sourceの回転初期化を維持した。
これらの実HWND attachや、再生成後の実DComp表示までを今回のheadless試験で確認したとはしていない。

open probeは既存の同じTLS owner・nested禁止・RAII resetを維持し、旧 `Vec<bool>` のAPIも互換を保つ。
SwitchSource probeは既存command busのpayloadから要約を取り、製品のpending状態は追加しない。
遅延pollはdecoder数の取得だけをreadiness引数に分けた。productionでは従来と同じatomic値を読む。
通常openのモニター照会は既存の読取経路を通し、decoder・audio・HWND/DComp生成は既存seamで切り離す。
本番source設定を作る実処理を検査し、ソース文字列の一致を試験には使わない。

#### 追加・置換した試験 (定義のみ)

filterは `display_mirror_1039|video_rotation_1039`。新規10件、既存2件を置換した。

- `display_mirror_1039_video_startup_wait_delivers_once_after_native_attach` (既存試験の置換)
- `display_mirror_1039_new_video_open_and_cached_reentry_deliver_to_native_output`
- `display_mirror_1039_deferred_open_transports_entry_until_output_adoption`
- `display_mirror_1039_cancelled_native_open_discards_the_entry_without_delivery`
- `display_mirror_1039_viewer_entry_intent_is_scoped_to_existing_open_owner`
- `video_rotation_1039_egui_video_handler_ignores_repeat_without_delivery_or_save`
- `video_rotation_1039_normal_open_builds_latest_source_config_and_initial_epoch`
- `video_rotation_1039_direct_fast_swap_builds_payload_from_latest_rotation_and_epoch`
- `video_rotation_1039_deferred_switch_reads_rotation_when_pending_source_is_adopted`
- `video_rotation_1039_superseded_pending_source_does_not_generate_old_payload`
- `video_rotation_1039_recreated_render_config_uses_adopted_and_edited_source_rotation`
- `video_rotation_1039_source_adoption_first_frame_and_stale_epoch_use_adopted_rotation` (既存試験の改名・疑似分岐除去)

変更箇所は `app/display_mirror.rs`、`app.rs`、`app/native_video.rs`、
`app/viewer_context_registry.rs`、`video/mod.rs`、`video/frame_refresh_tests.rs`、
`ui_fullscreen.rs` と対応する試験、新規 `app/native_video/video_rotation_1039_source_entry_tests.rs`。
既存のgrid入力・startup入力・関連fixtureの差分はintentの型への変換と同じboolの参照への機械的置換。
`docs/keymap-spec.md` と `docs/detached-rework-plan.md` §11にも入力規則と所有境界を記録した。

機械的置換のファイルは `filename_stack_ui.rs`、`ui_main.rs`、`app/gamepad_input.rs`、
`app/startup_ops.rs`、`app/tests.rs`、`app/book_composition_permission_tests.rs`、
`app/close_return_tests.rs`、`app/detached_media_exchange_tests.rs`、
`app/multiwindow_scenario_tests.rs`、`app/multiwindow_scenario_tests/script_927.rs`。
`false→None`、`true→Grid`、`is_from_grid(Grid/ViewerEntry)→true` の対応により、既存の条件を維持する。

#### 今回実行した静的確認と未実行の検証

- 変更したRust20ファイルを直接rustfmtで整形し、
  `rustfmt --edition 2024 --config skip_children=true --check` が成功した。
- `git diff --check` は成功。`python scripts/check_ui_glyphs.py` は危険なUIグリフ0。
- PythonでHEADから追加・改名された試験12件と本節の一覧の一致を照合した。
  新規10件・改名/置換2件、PNGと `CHANGELOG.md` の変更なし、intent fieldの旧bool定義・裸のbool代入が
  残っていないことを確認した。source読解でopen/config/payload/再生成とcancel/closeの同型経路を列挙した。

cargoによるコンパイル・check・test・nextest・clippy、ビルド、実機確認、製品起動、PNG生成/更新/比較、
コミットは実施していない。共有runnerにはまず `display_mirror_1039|video_rotation_1039`、
関連回帰には `native_video_fault_swap|keymap|frame_refresh|viewer_context_registry|context_menu` を引き継ぐ。
実機の全画面/F12新規動画入場の通知表示、キー保持、実presenter再生成後の表示は未確認。

### 10.11 実装レビュー r2 への対応

#### 原因と所有の修正

VST起動待ちは `Option<usize>` に対象を持ち、受理済みの `ViewerEntry` を
Appの `fs_open_intent_from_grid` へ戻していた。通常closeと無効要求の破棄は前者だけを消すため、
取消したopenの入場情報が後続の非grid openへ渡っていた。
decoder/host待ちの要求自身にはintentがあったが、ready時にAppへ戻してloadしていた。
その復元も別の未受理openの `Grid` を上書きし得る同型の所有分離だった。

VST要求を `DeferredMediaOpen { idx, open_intent }` にして、受理済み入場情報は要求自身で所有する。
通常video/audio open、VST再開、decoder/host再開、parkedのloadへintentを引数で直接渡す。
待機のためにAppの次open用スロットへ戻す経路をなくし、要求のtake/dropと入場情報の退役を一致させた。
新しいAppのpending fieldや通知専用状態は追加しない。loadの任意引数の `None` は既存の通常load、
`Some(intent)` は受理済み要求からのloadを表し、後者はApp側の未受理 `Grid` を消費しない。

新しいopenの受理とparkedの対象採用には、同じ `retire_mounted_deferred_media_open` を使う。
同じindexへの再openやcache hitも旧要求の置換であるため、旧VST要求とそのcontext所有のnative要求を
ここで退役させてから、新しい要求を作る。別context所有のnative要求には触れない。
cache済み音声への再openもこの共通境界へ含め、動画だけの個別cleanupを不要にした。

未受理 `Grid` の従来の保持・消費規則は変更しない。通常closeや無効要求の破棄にAppの一括resetを足していない。
既存のフォルダ内再openやparkedナビが明示していたgrid由来の解除もそのまま。
待機中の操作を制限する案は採らず、既存要求に入場情報をまとめて状態の組合せを減らした。

#### 待機要求と終了境界の台帳

`ViewerEntry` は `open_fullscreen_with_metadata_boundary_inner` がopenを受理し、
一覧起点かつ閲覧前と分類したときだけ生成する。以下は生成前の待機も含めて列挙した。

| 待機要求・経路 | 入場情報と終了境界 |
|---|---|
| VST起動待ち (動画・音声) | `DeferredMediaOpen` が所有。`prepare_viewer_presentation_close` の通常close (`release_viewer_surfaces_for_removed_paths` の削除/リネーム前closeも含む)、`take_mounted_deferred_vst3_media_open` のfullscreen/index・media種別・cache不一致破棄、新しいopenの受理、parked対象の採用で要求ごと退役 |
| VST要求のindex変更 | `remove_items_batch` と `finish_snapshot_windows_media_index_swap` で `request.remap`。対象残存ならintentを保ちindexだけ更新、対象欠落なら要求とintentを一緒に破棄 |
| decoder/host待ちのregular open | `NativeVideoOpenPending.from_grid` が所有。ready pollはintentをloadへ直接移譲。`clear_native_video_open_pending`、新しいopen/parked対象採用、待機要求の上書き、fullscreen移動・path/種別変更・cache採用のpoll破棄、host/decoder timeoutで退役 |
| native要求の別経路の終了 | `clear_mounted_native_video_pending`、`discard_parked_native_video_pending_for_window`、source-swap開始のclear、items削除、snapshot remapの対象欠落で要求ごと退役。owner不一致のpollは取消ではなく、元ownerの要求を保持 |
| contextの退避・復元・退役 | VST要求全体を既存bundleでsnapshot/swap。native要求は既存context IDで所有を判定。`close_and_retire_context` の実close、ownerのclose/discard、bundle dropで終了。兄弟contextの要求・Gridは維持 |
| 起動時のパス解決・リスト復元 | `startup_open_path`、`StartupOpenPathResolvePending`、`StartupListIntent::RestoreList` は入場の受理前で `ViewerEntry` を持たない。`finish_replaced_startup_open_pending`、`cancel_unresolved_open_for_navigation` / `for_remote_session` / 通常cancel、worker dropで終了。成功時のfile openは既存の新しいGrid要求として受理へ進む |
| sidecar復元後のfullscreen再開 | `DeferredFullscreen` は受理前のidx/item key/adoption/load契約だけを持つ。`cancel_sidecar_restore_fullscreen_reopen` とcontext/generation/item不一致で終了。既存Appの未受理Gridを待機と無関係に解除しない |
| ZIP/PDF/EPUB・変換・password・本の構築待ち | `DeferredFsReopen`、`ArchiveConvertDeferredFullscreen`、`EpubOpenRestore`、book projection/permissionは入場受理前でEntryを持たない。`retire_book_deferred_open`、`retire_book_presentation_permission`、`clear_archive_convert_deferred_fullscreen`、`cancel_archive_convert_for_navigation`、`retire_fullscreen_reopen`、conversion/passwordのowner終了が既存の取消境界。確定後のopenで初めて分類 |
| folder pane / DFS / collection / media候補解決 | target・adoption・history・generationを保持し、Entryは持たない。`cancel_pending_folder_nav`、`cancel_folder_pane_open`、`cancel_required_fullscreen_folder_open` / `supersede_required_fullscreen_folder_open`、`cancel_collection_navigation_intent`、`cancel_media_navigation_pending_for_current_context` で終了 |
| source/fast/tile swap・presenter再生成 | 既存viewer/playerの継続でEntryを持たない。source swap開始時は旧regular openをclear。既存のfault/timeout/close/target置換で各要求を退役させる規則は維持 |

生成前の要求に入場情報を複製する変更は不要と判断した。受理後に保持できる要求はVSTとregular native openに集約され、
成功はloadへの直接移譲、失敗・取消・置換は要求の終了という同じ所有規則になる。
detached述語・window割当・viewport生成/退役の条件は変更していない。
既存のindex/bool参照は型から同じ値を射影するだけで、表示条件を追加していない。

#### 追加・更新した試験 (定義のみ)

filterは `display_mirror_1039`。新規12件を追加した。
取消の再現で `fullscreen_idx = None` を直接代入せず、本番のclose・破棄・置換・remap関数を通す。
各終了後の非grid openをdisconnected native outputまで進め、command busのtoastが空であることを検査する。
別の未受理Gridがあるケースはその保持を別に検査し、意図的なgrid openを非grid扱いしない。

- `display_mirror_1039_vst_close_invalid_discard_replacement_and_removal_retire_entry`: 動画/音声、実close、削除/リネーム前のsurface解放、無効target/種別/cache、同一/別index再open、cache再open、parked対象採用、items削除。
- `display_mirror_1039_vst_terminal_boundaries_preserve_unaccepted_grid`: close・無効要求破棄と次Gridの独立性。
- `display_mirror_1039_native_terminal_boundaries_retire_entry_before_next_open`: 実close・削除/リネーム前のsurface解放・明示clear・mounted clear・path/種別/index/cache不一致・通常/parked置換・要求上書き・host/decoder timeout・items削除。
- `display_mirror_1039_native_terminal_boundaries_preserve_unaccepted_grid`: nativeのclose・clear・無効要求破棄・timeoutと次Gridの独立性。
- `display_mirror_1039_deferred_resume_does_not_consume_a_future_grid_intent`: VST/hostの成功時だけ既存Entryを一度配送し、次Gridは保持。
- `display_mirror_1039_retained_target_index_remap_preserves_the_owned_entry`: 残存する動画のindex更新後も、VST/native要求のEntryを保持して一度配送。
- `display_mirror_1039_source_swap_cancels_regular_open_with_its_entry`: 実source-swap開始時のregular要求退役。
- `display_mirror_1039_context_retirement_discards_deferred_media_entry_without_changing_sibling`: VST/native要求のcontextを実closeから退役し、兄弟要求とGridを保持。
- `display_mirror_1039_parked_native_discard_retires_only_registered_owner_entry`: 登録済み窓への破棄、別窓には非干渉。
- `display_mirror_1039_mounted_cancel_preserves_foreign_native_entry_and_sibling_vst_request`: mounted ownerだけ取消し、別contextのnative/VST要求とGridを保持。
- `display_mirror_1039_snapshot_vst_target_removal_retires_entry_and_preserves_next_grid`: snapshotの本番remap境界でVST要求の対象欠落を処理。
- `display_mirror_1039_snapshot_native_target_removal_retires_entry_and_preserves_next_grid`: snapshotの本番remap境界でnative要求の対象欠落を処理。

既存の `display_mirror_1039_cancelled_native_open_discards_the_entry_without_delivery` は実closeを通すよう変更した。
`display_mirror_1039_video_startup_wait_delivers_once_after_native_attach` の待機中の期待値は、
Appではなく要求自身がViewerEntryを所有する、という新しい所有不変条件に合わせた。
通知は従来どおりattach後一度だけであり、期待する利用者向け動作は変更していない。
既存のVST/migration/primary suppression/detached exchange fixtureは、新しい要求型の生成とidx射影、consumerの引数へ対応した。

変更箇所は `src/app.rs`、`src/app/display_mirror.rs`、`src/app/native_video.rs`、
`src/app/viewer_context_registry.rs`、`src/app/snapshot_ops.rs`、`src/ui_fullscreen.rs`、
`src/app/tests.rs`、`src/app/tests/audio_plugin_migration.rs`、`src/app/tests/display_mirror_1039.rs`、
`src/app/tests/primary_suppression_906.rs`、`src/app/detached_media_exchange_tests.rs`、
新規 `src/app/tests/display_mirror_1039_r2.rs` と `src/app/tests/display_mirror_1039_context_r2.rs`、
本設計書と `docs/detached-rework-plan.md` §11。

#### 今回実行した静的確認と未実行の検証

- 変更Rust13ファイルを直接 `rustfmt --edition 2024 --config skip_children=true` で整形し、同じ対象への `--check` が成功。
- `git diff --check` は成功。`python scripts/check_ui_glyphs.py` は危険なUIグリフ0。
- Pythonで新規試験12件と本節の一覧の一致、Appへの受理済みintent復元代入がないこと、取消試験の実close使用、PNGと `CHANGELOG.md` の変更なしを照合した。

cargoによるコンパイル・check・test・nextest・clippy、ビルド、製品起動、実機確認、PNG生成/更新、コミットは実施していない。
共有runnerには `display_mirror_1039` と、関連の `vst3|audio_plugin_migration|primary_suppression|independent_media_exchange|viewer_context_registry|snapshot|video_rotation_1039` を引き継ぐ。
新規試験は定義までで、実行結果は未確認。新しい仕様判断の依頼はない。

### 10.12 設計担当の検証と実装レビューの結果 (2026-12-10)

- 設計担当が共有 runner (`run-heavy.ps1`) で関連テストを実行した。段 1 後は 1,867 件 + native 系 477 件、段 2 後は 4,963 件、
  r1 対応後は 6,597 件、r2 対応後は 6,864 件で、いずれも全件成功 (各回のfilterは鏡映・回転・keymap・メニュー・紙めくり・
  canonical demand・presenter・frame refresh・キャプチャ・複数ウィンドウ・detached・close-return・viewer context・VST/遅延 open・起動など)。
- スナップショット 7 枚 (「…」パネル 3 枚・動画の「…」ポップアップ・右クリック設定 3 枚) を更新し、設計担当が目で確かめた。
  「…」パネルの反転の行の状態表示は、実装の ✓ から、隣の行と同じ ON / OFF へ設計担当が揃えた。
- 独立実装レビュー (GPT-6.1 Sol / xhigh、read-only、実装担当とは別のセッション): r1 REJECT (P1: 動画の入場通知が native へ届かない、
  P1: egui 経路の回転がキーリピートで繰り返す、P2: source 採用の試験が実際の入口を通らない) → `4bfd23ba8`、
  r2 REJECT (P1: VST 起動待ちの取消で ViewerEntry が残る) → `4eacafb63`、r3 **ACCEPT** (指摘なし)。
  detached の凍結ルールの構造的修正の主張には r1〜r3 で同意 (記録は `docs/detached-rework-plan.md` §11)。
- 未実施: 本体 lib 全件 (統括が v6-trial への取り込み後に実行)、検証用ビルドと利用者の実機確認 (統括の v6-trial のビルドで行う)。
- 統括の仮決定 (利用者の確認待ち): 反転中は紙めくりを使わない (§2.1)、動画の静止画キャプチャに保存済みの回転を入れる (§4.5)。

### 10.13 v6-trial の取り込み後の修正

#### 原因と修正

設計担当から、v6-trial (`c0b016e98`) の lib 全件で下記2件が失敗したとの引き継ぎを受けた。
flip 単独でも落ちていた2件であり、他機能との取り込み競合を原因とはしない。
設計担当がそれまで実行した関連 filter には、この2試験の名前が含まれていなかった。

- `ui_fullscreen::in_page_scroll::overflow_tests::reading_order_overflow_is_global_in_all_image_modes_and_closes_like_existing_panels`:
  Root 本文の期待値12が古かった。§1.1039で固定項目へ `DisplayMirror` が入り、固定12＋本の構成編集1＝13行になる。
  期待値を `FullscreenOverflowItemId::fixed_order().len() + 1` にし、反転追加のコメントを残した。
  行数helper同士の比較だけにせず、Paged / Vertical / Horizontalそれぞれの本番viewが固定項目の全件・順序を持ち、
  読み順の行が有効で、開閉が従来どおりである検査を維持・補強した。
- `ui_fullscreen::overflow_input_tests::overflow_outside_tap_dismisses_only_then_next_tap_acts_and_releases_owner`:
  外側と仮定した `(850,700)` が13行のRoot内に入った。
  `fs_overflow_panel_rect(viewport(), state)` の左に残る領域と、本番の `center_tap_rect` から3点を導く。
  `STATES` の全6状態でパネル外をassertし、本番 `classify_tap` でも領域をassertする。
  `Some(0)` は左のページ領域（このLTR fixtureの前ページ）、`Some(2)` は物理的な右半分かつ中央領域より上（次ページ）、
  `None` は覆われていない中央領域（chrome切替、ページ不変）である。
  ページ側は本番の左右→移動方向helperとも照合し、初回は閉じるだけ・次回は操作・所有の退役という元の検査を残した。

#### 小画面・倍率の検査と製品側の読解

静止画の既存 `calculated_overflow_panel_height_matches_all_states_and_scrolls_when_constrained` は
`tests/support/scroll_layout.rs` を使い、1093×614を含む4画面高・全7状態・周囲のspacing 2通りを検査していたが、
UI倍率200%は扱っていなかった。既存 `detached_overflow_last_row_scrolls_into_view_below_fixed_header` も
1093×614を扱うが100%だけだった。

後者を1093×614 / 1366×728 × UI倍率100% / 200%へ拡張し、従来の720×680も維持した。
本番 `apply_ui_scale_factor` を使うharnessを追加し、実viewport寸法×倍率が元の画面寸法に一致することを検査する。
パネル・ヘッダ・×の画面内配置、本文とヘッダの分離、実wheelで末尾に届くこと、末尾行の全体が見えること、
スクロール後も×が固定され、実pointerの押下・解放でClose要求が返ることを検査する。PNG呼出しは追加していない。

製品コードの読解では、§10.8の高さ式と本文spacing=0を維持して問題ない。
13行の本文624ptに対し、1093×614の100%ではpanel546pt・本文486pt、200%では実viewport546.5×307となり
panel239pt・本文179ptへ制限される。どちらも本文だけが `ScrollArea` でスクロールし、44ptのヘッダと×は外にある。
`draw_fs_overflow_panel_surface` はpanel/bodyの親Uiとclipを明示し、画面外へ伸ばさない。

動画の既存 `display_mirror_1039_native_more_popup_row_emits_command_closes_and_fits_small_viewport` も
1093×614だけで倍率の組み合わせがなかった。同じ2画面×2倍率へ拡張し、ON/OFF×shortcut 3通りを維持した（計24条件）。
本番の `ui_scale` と `set_os_pixels_per_point(1.0)` を通して実効pppを設定し、実viewport・popup全体・5操作行のrectと
interact_rect・見出しと注意文の描画rect/clip・HUD入力領域を検査する。
native入力helperへ渡す座標とHUDの期待矩形は、logical pointsから物理pixelへpppで変換する。
共用 `open_more_popup` のボタン座標も同じ変換に揃え、反転行のcommand一度配送とcloseに加え、再open後の外側pressでも閉じる検査を追加した。
動画側は固定5操作行（別窓・反転・デインターレース3択）と見出し・注意文の自然高が最小の実viewport546.5×307にも収まる計算で、
既存の `native_panorama_projection_popup_rect` がpopupを画面内へ寄せる。指定範囲ではScrollAreaを追加する必要はない。
今回、静止画・動画とも製品の高さ計算・操作・表示には変更を加えていない。

#### runnerへの引き継ぎ

libのnextest用filter（`-p mimageviewer --lib -E` に渡す。snapshotは更新指定なしで通常比較）:

```text
test(reading_order_overflow) | test(ui_fullscreen::overflow_input_tests::) | test(calculated_overflow_panel_height_matches_all_states_and_scrolls_when_constrained) | test(fullscreen_overflow_panel_) | test(detached_overflow_last_row_scrolls_into_view_below_fixed_header) | test(display_mirror_1039_native_more_popup) | test(native_more_popup) | test(native_video_more_popup_snapshot) | test(native_top_popups_close_on_outside_press_and_release_in_one_pass)
```

静止画の `fullscreen_overflow_panel_snapshot_*` と動画の `native_video_more_popup_snapshot` はどちらもlib内にある。
`tests/ui_snapshot.rs`（integrationの `ui_snapshot::`）には今回の「…」パネル／popupに該当する試験はないため、
該当するintegration filterはない。存在しない `ui_snapshot::fullscreen_overflow_*` 等は指定しない。

変更ファイルは `src/ui_fullscreen/in_page_scroll/overflow_tests.rs`、`src/ui_fullscreen/overflow_input_tests.rs`、
`src/ui_fullscreen.rs`（test module内だけ）、`src/video/native_presenter/render_core.rs`（test module内だけ）と本設計書。
追加分は既存4試験のassert／条件拡張であり、新しい `#[test]` は増やしていない。
静的確認として、変更Rust4ファイルへの直接 `rustfmt --edition 2024 --config skip_children=true --check`、
`git diff --check` が成功し、`python scripts/check_ui_glyphs.py` は危険なUIグリフ0だった。
コンパイル・テスト実行・ビルド・製品起動・実機確認・PNG生成/更新・コミットは実施していない。
今回の差分に対する独立レビュー結果は未受領。
