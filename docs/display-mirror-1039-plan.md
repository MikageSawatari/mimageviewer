# 左右反転表示と動画の回転 (§1.1039) 設計

- 状態: 設計 r1 (2026-12-10、ClaudeCode Opus 5.5)。独立レビュー待ち。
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
  viewer context ごとには持たない (context の切り替え・退役で状態を移す処理を作らないため。CLAUDE.md「設計の簡素化」)。
- 読み手は `App::display_mirror_for_view(...)` のような helper 1 つから引く。描画・入力・presenter への送信は
  すべてこの helper の値を使い、別の場所で `bool` を複製しない。

### 2.1 一時的に反転しない表示 (状態は ON のまま)

次の表示は、反転の状態が ON でも反転せずに描く。状態は変えず、抜けると反転表示に戻る。

| 表示 | 理由 |
| --- | --- |
| 編集ツールがキャンバスを持つ間 (`page_edit_tool_owns_canvas()` = 消しゴム・隠蔽加工・テキスト注釈・補正レイヤー・切り取り・SNS 分割) | 元画像の座標で塗る・切る操作なので、反転した見た目で操作すると左右を取り違える。編集の写像・独自の写像 (`local_adjust_drawn_norm_to_screen` など) を反転に対応させる組み合わせを持たない |
| 360 度表示 (画像・動画) | 球面への投影を左右反転すると方位の意味が変わる。投影 shader に別の写像を足さない |
| 比較表示 (ワイプ・差分・並べる・固定) | 2 枚の位置合わせ用の表示で、独自の描画経路。反転すると比較の意味が崩れる |
| 魚眼・板の傾け (PlaneView)、3D 写真 (Depth) | 独自 shader の `rotate_uv` を持つ。v6.0.0 では反転を足さない (将来の拡張点として記録) |

編集ツールに入ったときに反転が ON なら、既存の一時通知で「編集中は左右反転せずに表示します」を 1 回出す
(入る経路が共通の 1 か所にまとまっている場合だけ。まとまっていなければ通知は出さず、マニュアルに書く)。

## 3. 画像の反転: 描いた矩形の中で横に反転する

### 3.1 定義

反転は、**各ページの描画矩形 (paint rect) の中で、表示座標の横方向に鏡像にする**ことと定義する。

- 表示の幾何の正本 `DisplayedImageTransform` (src/displayed_image_transform.rs) に `mirror_x: bool` を入力として足す。
  `DisplayedImageTransformInput` と `DisplayedImageGeometryInput` の両方に必須フィールドとして持たせ (既定値を作らない)、
  全ての生成箇所でコンパイルが通らなくなる形にする。生成箇所は、§3.3 の表のとおり明示的に値を入れる。
- 位置・大きさは一切変えない。paint rect・hit rect・fit・trim の content bbox・パン・ズーム・自由回転・
  物理ピクセル整列・ページ間隔は、反転の有無で同じ値になる。変わるのは
  1. paint rect に貼る UV (矩形の左右の UV を入れ替える)
  2. screen ↔ source の写像 (paint rect 内の正規化横座標 `x` を `1 - x` にしてから既存の写像を通す)
  の 2 つだけ。
- 合成順: source → 90 度単位の回転 (`rotation_db`) → trim の切り出し → **矩形内の左右反転** → 自由回転 (画面上で回す) → ズーム / パン。
  自由回転は paint の頂点位置を回すので、反転した絵をそのまま回す。利用者が画面上で右に回せば画面上で右に回る。

この定義にした理由:

- パン・ズームは画面座標で持っているので、反転しても入力処理 (ホイールのカーソル中心ズーム・ドラッグ・
  §1.834 のドラッグ範囲・ページ内スクロール) を一切変えなくてよい。
- 見開き・連結読みでは、各ページがそれぞれの枠の中で反転し、**ページの並び (読む方向) は変わらない**。
- 分割ページ (`page_split.rs`) の左右の半分の選び方は、反転前の表示座標のままでよい (どの半分を何ページ目に出すかは変わらず、出した半分が反転する)。
- trim で一部だけ出している画像も、同じ位置に反転した中身が出る (反転で位置が飛ばない)。

### 3.2 実装の要点

- `forward_uv` / `inverse_uv` / `rotate_bbox_to_*` / `rotated_size` は回転専用のまま変えない (bbox・寸法・page split が回転だけに依存し続けるため)。
- 反転を入れる場所は `DisplayedImageGeometry` が UV と写像を作る所だけにする:
  `from_resolved_rect` の `uv_rect` から作る頂点 UV (`paint_texture` の四隅、`source_region_texture_quad`・`material_quad`・
  `paint_material_texture`・`paint_source_coverage_texture`)、`screen_to_source_normalized` / `source_normalized_to_screen`
  と、それを使う `screen_to_source`・`source_to_screen`・`contains_screen`・`pan_to_center_source_normalized`・
  `visible_source_uv_rect`・`visible_region_request*`。可視領域 (GPU Lanczos の ROI、PDF の原寸描き直しの範囲) は
  反転しても「見えている source の範囲」が正しく出ること (反転で左右が入れ替わった範囲を要求しない) をテストで固定する。
- 頂点の並び (winding) が反転で逆になる箇所は、egui の mesh では向きを問わないが、四隅を画面順に並べ直す既存処理
  (`page_turn.rs` の material quad の並べ替え、`PageCropPaint::from_screen_corners`) が反転後も正しい順を得ることを確認する。
- `ResolvedZTransform` (Z ズーム) も同じ geometry を通るので同じ規則になる。照準・カーソル系は表示座標なので変えない。

### 3.3 生成箇所ごとの値

| 生成箇所 (調査時点の行) | `mirror_x` |
| --- | --- |
| 通常の単ページ (`ui_fullscreen.rs` の `draw_fs_image_with_initial_placement` 系)、見開き・連結読み (`fs_spread_page_transform_input`)、Z ズーム、紙めくり、holdover / captured の再投影、ナビゲータの縮小図、類似プレビュー以外の閲覧表示 | `display_mirror_for_view` の値 (編集ツール中・§2.1 の表示中は false) |
| F12 の別ウィンドウ・always-new 窓の画像 (`detached` の snapshot、`app.rs` の `detached_image_snapshot_*`、`ui_fullscreen.rs` の detached snapshot) | 同じ helper の値 (§6) |
| 比較 (`Rotation::None` で作る箇所)、360 度、類似プレビュー | false |
| 書き出し・エクスポート (`app/depth_export.rs`、書き出し用の `export_input`)、キャプチャの出力画素 | false (出力は常に元の向き) |
| キャプチャ範囲の選択 (`ui_fullscreen.rs` の capture region) | 範囲を選ぶ写像は**表示と同じ値**を使う (反転して見えている所を選んだら、その source 範囲を取る)。出力画素は反転しない |
| `canonical_demand.rs` (寸法の需要だけ) | false (寸法は反転で変わらないので値は影響しない。明示のため false) |

holdover・captured layout は、描いた frame の `mirror_x` を一緒に保持する (切り替え直後の 1 frame だけ古い向きで出ないように、
capture したときの値ではなく「その frame で描く値」を使うか、反転の切り替えで holdover を作り直すかを実装で決め、テストで固定する)。

### 3.4 ほかの表示部品

- ルーペ: 今は回転・自由回転のとき表示しない。反転は対応する: ルーペが貼る source 範囲の UV の左右を入れ替え、
  ルーペの中身を画面の見た目と一致させる (回転のときの既存の非表示は変えない)。
- ピクセルグリッド: 線は左右対称なので変えない。
- ナビゲータの縮小図: 本体の transform から作っているので同じ値で反転する。ナビゲータのクリック・ドラッグも同じ写像を通る。
- 一覧のサムネイル・ページ一覧・詳細のツールチップ・シークバーのプレビュー・補正パネルの小さなサムネイル: 反転しない
  (閲覧画面の表示状態であって、一覧の見た目は変えない。調査で `DisplayedImageTransform` を使っていないことを確認済み)。
- mIV Remote: 反転しない (本体の画面の表示状態であり、Remote の端末側には持ち込まない)。

## 4. 動画の反転と回転

### 4.1 向きの合成

動画は decoded pixel を符号化時の向きのまま持ち、`VideoOrientation` (src/video/display_metadata.rs、8 通り) を
presenter が表示に合成している ([video-architecture.md](video-architecture.md#表示行列-回転反転-補正))。
ここへ利用者の指定を合成する:

```
実効の向き = ストリームの向き (表示行列) → 利用者の回転 (rotation_db、時計回り) → 利用者の左右反転 (画面の横方向)
```

- `VideoOrientation` に合成の helper (`then(self, next)` のような名前) と、画面の横反転・時計回り 90 度を表す定数を足す。
  行ベクトル規約 (`x' = x*M11 + y*M21`) に注意し、8×8 の合成表をテストで固定する (調査メモ: この規約では
  `new(0, true)` は上下反転、左右反転は `new(180, true)`)。
- presenter (`NativeRenderCore`) に `user_orientation` を持たせ、フレームの向きを読む 3 か所
  (`present`、`video_scale_preparation_plan`、`copy_frame_into_backbuffer`) を `effective_orientation(frame)` の 1 helper に通す。
  下流 (DComp の transform、resample shader の `inverse_orientation_mapping`、surface 寸法、準備のキャッシュ鍵) は既に 8 通りを扱う。
- UI から presenter への経路は、既存の `SetVideoZoomState` と同じ形の新しい command (`SetVideoUserOrientation`) にする。
  `native_command_latest_slot` (最新値だけ残す)、初期 command、frame visual command の router、
  `NativeFrameRefreshPresenter`、presenter 作り直し時の再送 (`cur_video_zoom_state` の隣) に登録する。
  一時停止中も、既存の visual command と同じく今のフレームを描き直す。
- UI 側の拡大表示の幾何 (`VideoZoomSourceGeometry::new`、`app/native_video.rs` の info.orientation を使う所) と、
  見開き・タイルの縦横判定 (`fs_cache_entry_page_dims` 等) は実効の向きを使う。ただしタイルのセル比率は §4.4 のとおり。
- 360 度表示中の動画は利用者の向きを合成しない (§2.1)。presenter が 360 度の経路のときは `user_orientation` を無視するか、
  App が IDENTITY を送る。どちらにするかは実装で 1 つに決める (二重に判定しない)。

### 4.2 動画の回転の保存先 (リリース済みのデータ)

- 動画の回転は、**既に `rotation_db` に保存されている**。`rotation_key_for_idx` は `GridItem::Video` に実パスのキーを返し
  (「旧実装との互換: 動画サムネの回転キー」)、一覧の右クリック「左に回転 / 右に回転」で書かれ、一覧のサムネイルはこの回転で描かれている
  (`app/cover_rotation.rs`、`app/grid_paint.rs`)。再生画面だけがこの値を無視している。
- したがって**スキーマ・キー・保存形式は変えない**。マイグレーションは不要。動画の回転は今の `rotate_image_cw` / `rotate_image_ccw` /
  `apply_rotation` をそのまま使い、再生中の動画の idx の `get_rotation(idx)` を presenter へ送るだけにする。
- **意味の変化 (利用者への確認事項、§8)**: 既に一覧で動画のサムネイルを回していた利用者は、更新後は再生画面も同じ向きで回る。
  サムネイルと再生の向きがそろう変化で、推奨は「そろえる」(更新履歴に書く)。
- 回転を変えたとき、拡大表示 (V) 中なら拡大表示をリセットする (90 度で縦横が入れ替わり、拡大の中心の意味が変わるため。
  組み合わせを持たない)。反転の切り替えでは拡大表示を保つ (画面座標の拡大範囲をそのまま反転した映像に当てる。画像のパンと同じ扱い)。

### 4.3 動画の回転の操作

- 画像の `FsRotateCw` (R) / `FsRotateCcw` (L) は `FsImage` の文脈で、動画では L が `VideoLoop` (ループ) に使われている。
  `FsRotateCcw` を動画でも効かせると既定キーが衝突する。
- 推奨: `FsVideo` の文脈に `VideoRotateCw` (既定 R) と `VideoRotateCcw` (既定 Shift+R) を足す。R・Shift+R は動画の文脈・
  全画面共通・Global で空いている (調査時点)。処理は画像と同じ `rotate_image_cw` / `rotate_image_ccw`。
  native 動画のウィンドウでは `FsVideo` の action は既存の経路で App へ転送される。
- 画像の `FsRotateCw` / `FsRotateCcw` は動画の全画面では処理しない (`!is_video_fs` で抑止)。今は egui 側にキーが来たとき
  動画でも回転を保存してしまうが、再生には効かない状態だった。
- 全画面の右クリックメニュー (`context_menu_model.rs` の `can_rotate`) の Fullscreen 面に動画を加え、キー表記は動画の action から作る。
- ゲームパッドの選択リングは既存の回転項目の振る舞いに従う (動画で回転を呼ぶ経路は `rotate_image_*` なので、そのまま効く。
  動画を対象外にしている判定があれば、ほかの回転経路と揃える)。

### 4.4 動画で反映しないもの (v6.0.0)

- シークバーのプレビュー・動画タイル (S) のサムネイル: ストリームの向きだけで作った RGBA を表示しており、利用者の回転・反転は反映しない。
  再生画面だけが回る・反転する。将来の拡張点として記録する (サムネイルの再生成ではなく、描くときに UV で回す形が候補)。
- 動画の静止画キャプチャ (Ctrl+S・本への追加): ファイルを開き直してストリームの向きだけを当てる。利用者の回転・反転は入れない
  (画像の書き出しと同じく「出力は元の向き」。ただし回転は画像のキャプチャ・コピーで回転を反映するかの既存規則に合わせるかを実装時に確認し、
  合わない場合は統括へ返す)。
- mIV Remote の動画配信: 変えない。

## 5. 操作の置き場所

### 5.1 キー

- `KeyAction::FsDisplayMirrorToggle` (ini 名 `FsDisplayMirrorToggle`、説明「画像・動画を左右反転して表示する」)。
  文脈 `FsCommon`、Press、**既定キーなし**。`ini_name()` / `context()` / `trigger()` / `default_chords()` / `ALL_ACTIONS` /
  `docs/keymap.ini.default` / native 動画のヘルプ一覧 (`native_video_help_includes_row` は FsCommon を含む規則で出るか確認) を揃える。
- 静止画の全画面・native 動画・F12 の別ウィンドウで受け付ける。IME・文字入力のフォーカス・モーダルでは既存の規則で抑止される。
  ページ一覧 (L2) の許可リストには入れない (一覧の見た目は反転しないため)。
- `VideoRotateCw` / `VideoRotateCcw` は §4.3。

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

- 画像: detached の snapshot も `DisplayedImageTransform` の入力を作っているため、`mirror_x` の必須化でコンパイルが通らなくなる。
  同じ helper の値を入れる。detached 用の新しい bool・状態・時間窓・placement の経路は作らない (憲法 §2 の 3・4・5)。
  これは表示の幾何の入力を 1 つ増やす構造的な変更で、症状パッチではない。CLAUDE.md の条件 (双方のレビューで「構造的修正である」ことに合意、
  §11 へ記録) に従い、実装レビューでこの主張への合意を取り、`docs/detached-rework-plan.md` §11 へ記録する。
- 動画: detached も同じ `NativeRenderCore` を使い、作り直し時の再送に `SetVideoUserOrientation` を足せば同じく効く。detached 固有の処理は足さない。
- タイトル: **F12 の別ウィンドウのタイトルは変えない** (推奨)。detached のタイトルには配送を調べる計装 (`probe_detached_window_title`) が
  残っており、組み立て・配送の経路が調査中のため。F12 の別ウィンドウには全画面と同じ一時通知を出す。統括の判断を求める (§8)。

## 7. テスト

| 種類 | 内容 |
| --- | --- |
| 状態遷移 | 起動時 OFF、トグルで ON/OFF、保存されない (設定の保存・読み込みで値が出ない)、編集ツール中・360・比較・PlaneView・Depth で描く値が false になり、抜けると true に戻る |
| keymap / handler | `FsDisplayMirrorToggle` の ini 名・文脈・既定なし・`ALL_ACTIONS`・ini 既定ファイルの一致。全画面の handler と native 動画のキー転送でトグルされる。`VideoRotateCw/Ccw` の既定キー (R / Shift+R)、`VideoLoop` (L) と衝突しない。動画の全画面で `FsRotateCw/Ccw` が処理されない |
| 幾何 | 反転で paint rect・hit rect・fit・パンが変わらない。四隅の UV が左右で入れ替わる。screen→source→screen の往復。回転 0/90/180/270 × 反転 × 自由回転 × trim bbox × 見開きの左右の枠で、画面上の点が想定の source 点に写る。可視領域の要求 (ROI) が反転しても見えている範囲を指す |
| 動画の向き | `VideoOrientation` の合成表 (8×8)、左右反転・時計回り 90 度の定数の行列、presenter の `effective_orientation` が 3 か所で同じ値になる、command の latest slot と作り直し時の再送、一時停止中の描き直し、360 の経路で利用者の向きが入らない |
| 表示 | `main_window_title` の文字列 (反転 ON・閲覧中だけ付く、インデックス更新中との並び)、一覧から開いた直後だけ通知が出る (閲覧中の移動では出ない)、切り替えの通知、ウィンドウ表示では通知が出ない |
| メニュー | 「…」パネルの項目数と順 (`fs_overflow_panel_body_row_count` を含む)、右クリックメニューの項目 (画像・動画、全画面の面だけ)、動画の回転項目が全画面の動画に出る |
| スナップショット | 「…」パネル・動画の「…」ポップアップのスナップショットがあれば更新し、目で確かめる |

## 8. 統括・利用者の判断が要る点 (推奨付き)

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
