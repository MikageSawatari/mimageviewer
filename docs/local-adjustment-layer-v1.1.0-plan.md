# v1.1.0 画像補正・補正レイヤー計画

Status: 実装済み機能の現行仕様 + 実装前の設計経緯
Date: 2026-05-31

> **現況 (2026-07)**
>
> - **コードで実装確認済み**: 複数補正レイヤー、9 mask variant、107 effect
>   (`LocalEffect` は `None` 込み 108 variant)、非同期合成、Undo / Redo、ページ単位 DB、
>   サイドカー、永続 edit preview、独立 crop、capture / export 連携。
> - **現行の正本**: 処理順は §3、データモデルは §4.1、永続化は §7、cache 境界は §8。
> - **未実装**: `local-adjust-ui` の共通 crate 化。これは現行機能の動作要件ではない。
> - **手動検証**: §11.1 の実機チェックを完了した記録は本書から確認できないため未確認。
> - **既知の実装未達**: layer bypass / prefix preview cache の viewer context ownership は
>   [v2.8.1 S1 監査](review-v2.8.1/s1-local-adjust.md)に記録済み。通常の local / conceal
>   materialization は worker 化・context ownership 済みだが、この preview lane の注記は残す。

## マスクの自動検出（§1.914 段 2、実装・検証状況は §23）

共通の [自動検出…] は同梱 YuNet と追加の Ultralytics detect / segment を使い、`effective_local_mask_edit_target` で解決した
手動ベース / 追加 / 削除マスクへ楕円または矩形を足す（既定は楕円、余白 15%、詳細の閾値 0.6）。
箱の余白は検出した幅・高さの指定 % を各辺の外側へ足す。輪郭に沿う場合は、長辺の指定割合（既定 0.6%、最小 2px）で
太らせたパッチ範囲を alpha 1.0 として足す。`alpha_mut()` はパッチのループ外で 1 回だけ呼ぶ。
Raster → RasterVector 変換、未作成の追加 / 削除マスクの準備、パッチ書き込みと図形の末尾追加を 1 回の Undo に含める。
ビットマップの下地 → 図形の作成順は維持するので、既存の消去図形と重なる輪郭は抜けたままになる。
設定は消しゴム・隠蔽加工と共有し、入力は `current_local_adjust_source_pixels` を使う。
開始時の `PageEditOwner` と文書を捕捉し、受信時は最新受付済み文書も含めて一致を確かめる。
有効な結果だけを既存の `set_local_adjust_layers_for_target_with_undo` に 1 回渡し、既存 worker で保存・再計算する。
1 件以上を採用したときは、手描き・バケツと同様に選択マスク表示を ON に戻す。
0 件・取消・照合不一致では、表示が OFF なら OFF のまま維持する。
削除マスクへの追加は効果を除く範囲を広げる。0 件・取消・不一致では空マスクの作成や Raster の変換も行わない。
検出中は両パネルとキャンバスの新規操作を止め、被写体マスク・LUT の生成待ち中は開始しない。
詳細と未実施の検証は [自動検出計画 §4.3・§6・§7・§23](auto-conceal-detection-plan.md) を参照。

## 編集ツールの入場排他（§1.915、2026-12-05）

同じ pass の Ctrl+G と Ctrl+M / Ctrl+T によるモードの重なりに対応した。
既存のモードフィールドから `active_page_edit_tool() -> Option<PageEditTool>` を読み、
`page_edit_tool_entry_allowed` で「他ツールが有効なら拒否」をキー・補正パネル・各 `enter_*` で共有する。
bundle と交換されるのは `local_adjust_mode` だけで、他の 5 モードは foreground 所有の App 状態である。
隠蔽加工の完了、補正レイヤー描画後の `EnterConceal` の両経路、元画像準備後の再開でも同じ判断を行う。
見開きのページ切替は同じツールのまま再入場するため許可する。待つ worker 自体はモードを予約しない。
簡素化の検討: フラグ自体の enum 化は context bundle の交換へ広がるため行わず、判断だけを 1 箇所へ集約した。
新しい待ち状態やモーダル化を加えず、従来の操作順・ページ切替・表示を保つ。
実装は fix-915-edit-mode-exclusion、未取り込み。`src/app/tests.rs` の `section1915_*` 7 件を追加し、
ビルド・テストの実行での確認は設計担当が行う。

## 1. 実装前の背景 (設計経緯)

v1.0.0 後の拡張候補として、自動検出によるマスク生成を検証したが、局部検出はイラストで
見逃しが多く、検出範囲も実際の隠蔽用途には広すぎる傾向があった。検出が外れると事故に
直結するため、v1.1.0 の主軸としては慎重に扱う。

一方で、実際の利用フィードバックでは画像補正、背景ぼかし、キャラクター強調、液タブでの
細かな編集支援が好意的に受け止められている。画像補正は検出と違い、効果が合わなければ
戻せる非破壊処理なので、投資対効果を読みやすい。

v1.1.0 では次の 3 本をまとめて進める。

- 全体画像補正の強化
- マスク作成・調整機能の強化
- マスクを使った補正レイヤーの導入

## 2. 初期目標とスコープ (実装前の設計経緯)

### 2.1 ユーザー価値

- AI イラストや写真を、mIV 内で閲覧から軽い仕上げまで進められるようにする。
- 背景だけぼかす、背景だけ彩度やコントラストを落とす、キャラクターだけ明るくする、のような
  実用的な編集を、外部ペイントソフトなしで行えるようにする。
- 既存の消しゴム / 隠蔽加工マスク UI を、選択範囲作成の基盤として再利用する。
- 自動検出に頼りすぎず、ユーザーが意図した狭い範囲を安全に調整できるようにする。

### 2.2 v1.1.0 の範囲

- 全体補正に、明瞭度 / 柔らかさ系の補正を追加する。
- 必要ならトーンカーブの最小構成を追加する。
- 消しゴム / 隠蔽加工と共通で使えるマスク調整機能を強化する。
- 新しい「補正レイヤー」を追加し、1 レイヤーにつき 1 つの加工を適用できるようにする。
- 補正レイヤーごとに、マスク反転、フェザー、拡張 / 縮小、透明度を持てるようにする。
- マスクの生成元を増やし、手描き / ポリゴンだけでなく、グラデーション、輝度・カラー範囲、
  被写体選択、色差 / 境界ベースの領域分割を扱える設計にする。

### 2.3 v1.1.0 ではやらないこと

- Luminar Neo 相当の総合 AI 写真編集ソフトを目指さない。
- 自動局部検出や顔検出を、v1.1.0 の中心機能にしない。
- ポストフィルタの順序を大きく変更しない。
- フィルタスタックを 1 レイヤー内に複数持たせる高度なノード構造は作らない。
- 画像ファイルを直接上書きする破壊的編集は行わない。書き出しは既存の export 経路に寄せる。
- パイプライン途中で画像サイズを変える crop / 水平補正は、座標系への影響が大きいため
  v1.1.0 の中核には含めない。crop はまず最後段の preview / export crop として扱う案を検討する。

## 3. 処理順序

現行実装は source 解像度の edit pipeline と、表示用 final pipeline を分離する。
crop はどちらの cache key にも入らず、通常表示では暗転 overlay、capture / export では
最終段の実切り出しとして扱う。

```
raw decode
  -> erase
  -> local-adjust x N
  -> conceal
  -> edit_result_cache[EditResultKey]
  -> 色調補正 (AdjustParams)
  -> final AI
  -> smart sharpen
  -> colorize
  -> Creative LUT
  -> post-filter
  -> final_composite_cache[FinalCompositeKey]
  -> 通常表示 (crop は暗転 overlay のみ)
  -> capture / export の最終段で crop
```

`EditResultKey` は idx / source generation / erase mask generation / local generation /
conceal mask generation / conceal generation を持ち、crop を持たない。crop 変更では edit / final AI /
final composite を保持し、crop 済み下地・注釈を保存する永続 edit preview WebP だけを失効する。

グリッドは raw thumbnail に加えて、erase / local-adjust / conceal と crop、注釈を反映した
永続 edit preview を優先表示できる。表示 final pipeline の colorize / Creative LUT /
post-filter は edit preview には焼き込まない。詳細は
[display-pipeline.md](display-pipeline.md) と
[preset-and-adjustment.md](preset-and-adjustment.md) を正本とする。

## 4. 補正レイヤー

補正レイヤーは、マスクと加工内容を 1 セットにした非破壊レイヤーである。
UI 上の呼称は「補正レイヤー」とする。
プロトタイプ UI では、左パネルに処理順の切替、レイヤー一覧、選択レイヤーの加工内容を置き、
右パネルをマスク生成 / 調整 / 手動マスクツールに分ける。筆サイズなど頻繁に触る
ツールパラメータが、レイヤー一覧の下に沈まない配置を優先する。切り取りは補正レイヤーには
混ぜず、最後段の専用パネルとして扱う。

効果側に「中心」「光源位置」「効果中心」のような画像空間の位置パラメータを持つ場合は、
スライダーだけでなくキャンバス上のドラッグハンドルを標準で用意する。ハンドル表示は
`画像ハンドルを表示` で切り替え、スライダーは精密調整・数値確認用として残す。
この表示切替は、効果パネル冒頭ではなく、対象になる中心 X/Y・光源 X/Y などの
画像空間パラメータの直前に置く。ハンドルで動かすものと数値スライダーを同じ視線の
まとまりに入れ、効果ごとの差を作らない。線形 / 円形グラデーションやチルトシフト範囲の
ように専用ハンドル系があるものは、効果中心ハンドルには混ぜず、その専用操作を維持する。

### 4.1 基本モデル

現行の serialization model は `crates/local-adjust-core/src/lib.rs` の型を正本とする。
レイヤー自身に UUID は持たず、ページごとの順序付き `Vec<LocalAdjustmentLayer>` として保存する。

```rust
pub struct LocalAdjustmentLayer {
    pub name: String,
    pub enabled: bool,
    pub opacity: f32,
    pub mask: LocalMask,
    pub manual_override: ManualMaskOverride,
    pub mask_inverted: bool,
    pub mask_expand_px: f32,
    pub mask_feather_px: f32,
    pub mask_before_effect: bool,
    pub mask_after_effect: bool,
    pub effect: LocalEffect,
}

pub enum LocalMask {
    Full,
    Raster(RasterMask),
    RasterVector(RasterVectorMask),
    LinearGradient(LinearGradientMask),
    RadialGradient(RadialGradientMask),
    LumaRange(RangeMask),
    ColorRange(ColorRangeMask),
    Subject(SubjectMask),
    Segmentation(RegionMask),
}
```

`LocalEffect` は `None` を含む 108 variant、実効果は 107 種。`Repair` を含む現行一覧は
[local-adjust-filter-candidates.md](local-adjust-filter-candidates.md) の実装済み棚卸しを参照する。
1 レイヤーにつき effect は 1 つで、複数効果は複数レイヤーとして順に合成する。

#### 初期データモデル案 (未採用)

以下の UUID 付きレイヤー、縮小版 effect enum、6 系統にまとめた mask enum は実装前の案であり、
現行の serialization や DB schema には使用しない。

```rust
struct LocalAdjustmentLayer {
    id: Uuid,
    name: String,
    enabled: bool,
    opacity: f32,
    mask: LocalMask,
    manual_override: ManualMaskOverride,
    mask_inverted: bool,
    mask_expand_px: f32,
    mask_feather_px: f32,
    mask_before_effect: bool, // true=マスク範囲だけを効果の入力にする
    mask_after_effect: bool,  // true=効果結果をマスクで切り取る
    effect: LocalEffect,
}
```

```rust
enum LocalEffect {
    None,
    Tone(LocalToneParams),
    Curve(LocalCurveParams),
    Blur(LocalBlurParams),
    SoftFocus(LocalSoftFocusParams),
    Mosaic(LocalMosaicParams),
    Sharpen(LocalSharpenParams),
    Look(LocalLookParams),
    Bloom(LocalBloomParams),
    Vignette(LocalVignetteParams),
    FilmGrain(LocalFilmGrainParams),
    ChromaticAberration(LocalChromaticAberrationParams),
    Defringe(LocalDefringeParams),
    ScanlineGlitch(LocalScanlineGlitchParams),
    Vhs(LocalVhsParams),
    DataMosh(LocalDataMoshParams),
    PixelSort(LocalPixelSortParams),
    OldFilm(LocalOldFilmParams),
    WaterCaustics(LocalWaterCausticsParams),
    ParticleOverlay(LocalParticleOverlayParams),
    Aurora(LocalAuroraParams),
    LightLeak(LocalLightLeakParams),
    BacklightHaze(LocalBacklightHazeParams),
    Halftone(LocalHalftoneParams),
    ScreenTone(LocalScreenToneParams),
    ColorHalftone(LocalColorHalftoneParams),
    CmykPlateShift(LocalCmykPlateShiftParams),
    Lithograph(LocalLithographParams),
    Engraving(LocalEngravingParams),
    NewspaperPrint(LocalNewspaperPrintParams),
    Textureizer(LocalTextureizerParams),
    EdgePreservingSmooth(LocalEdgeSmoothParams),
}
```

v1.1.0 の初期実装では、1 レイヤーにつき 1 つの `LocalEffect` のみを持つ。
複数効果を重ねたい場合は、同じマスクを複製して複数レイヤーとして重ねる。

`LocalMask` は「最終的に 0.0..1.0 のマスク alpha を返すもの」として抽象化する。
合成処理は生成元を知らず、反転 / 拡張縮小 / フェザー / 透明度を共通に適用する。

```rust
enum LocalMask {
    RasterVector(RasterVectorMask), // 手動マスク: bitmap strokes + editable objects
    LinearGradient(GradientMask),
    RadialGradient(GradientMask),
    Range(RangeMask),
    Subject(RasterMask),       // 被写体 / 背景の1枚マット
    Segmentation(RegionMask),  // 色分け領域候補 + 個別ON/OFF
}

struct ManualMaskOverride {
    add: Option<RasterVectorMask>,      // 2値。該当ピクセルを alpha=1.0 に上書き
    subtract: Option<RasterVectorMask>, // 2値。該当ピクセルを alpha=0.0 に上書き
}
```

初期実装では、合成器を単純に保つため、各マスク生成元から一時的な raster alpha mask を作って
既存のマスク合成に流す。グラデーションや範囲マスクの編集パラメータは保持するが、ぼかしや
補正そのものは raster alpha mask だけを見て動く。

自動生成、範囲、グラデーション系マスクは「初期選択」として使い、そのソフトな情報を破壊しない。
手修正は、各レイヤーに共通の `manual_override.add` / `manual_override.subtract` として持つ。
合成時は base mask を評価した後、追加マスクで alpha=1.0、削除マスクで alpha=0.0 に上書きし、
その後に反転、拡張 / 縮小、フェザー、不透明度を適用する。これにより、円形グラデーションや
被写体マットの滑らかな alpha を維持しつつ、ピクセル単位の追加 / 削除を2値マスクで軽く保存できる。
レイヤーは効果計算前 / 効果計算後のどちらでマスクを使うかを個別に切り替えられる。
既存互換の基本形は `mask_before_effect=false` / `mask_after_effect=true`。風、ブルーム、
ネオングロー、光芒、クロス光など、マスク内の素材から外側へ広がる効果は
`mask_before_effect=true` / `mask_after_effect=false` をデフォルトにする。波形ゆがみなど
対象内に収めたい変形は、必要に応じて両方 ON にできる。
プレビューでは、追加マスク / 削除マスクの両パネルを閉じているときは最終マスクを選択中の
ベース色で表示する。追加マスク編集中は削除マスクを無視した base mask をベース色、
操作中の追加マスクを編集色で表示する。削除マスク編集中は base mask + 追加マスクをベース色、
操作中の削除マスクを編集色で表示する。
これにより、最終 alpha が 0 になる削除マスクも編集対象として視認できるようにする。
マスク生成 / 編集が行われた場合は、ユーザーが見落とさないよう `選択マスク表示` を自動で ON にする。
UI では非手動マスクの追加 / 削除マスクパネルを初期非表示にし、ユーザーが `追加マスク` または
`削除マスク` を押した時だけ、その下に手描きツール群と編集説明を展開する。同じボタンをもう一度
押すと閉じる。閉じている間は補正用の空マスクを生成せず、ベースマスクの設定 UI と効果設定だけを
見せる。

複数のレイヤー効果へ同じマスクを適用したい場合は、レイヤー複製後に加工内容だけを変更する。
追加 / 削除マスクで部分的な手修正ができるため、別レイヤーからマスクだけをコピーする専用 UI は
初期実装から外す。

### 4.2 マスク反転

各レイヤーに `mask_inverted` を持たせる。

用途:

- キャラクターを囲んで、反転して背景だけぼかす。
- 背景を選んで、反転してキャラクターだけ明るくする。
- 既存マスクを複製し、片方は内側、片方は外側の補正に使う。

反転は保存マスク自体を書き換えず、合成時の評価だけを反転する。これにより、反転 ON/OFF を
切り替えてもマスク編集履歴や形状データが壊れない。

### 4.3 マスク調整

レイヤーごとに以下を持たせる。

| 項目 | 目的 |
| --- | --- |
| `mask_expand_px` | マスクを外側へ広げる / 内側へ縮める。負値で縮小 |
| `mask_feather_px` | 境界をぼかして補正の段差を減らす |
| `opacity` | 効果全体の強さを下げる |

マスク調整は元マスクを破壊せず、合成時に一時マスクとして計算する。

### 4.4 マスク生成元

補正レイヤーの価値を上げるため、マスクは複数の生成元を持てるようにする。

| 生成元 | 優先度 | 用途 | 実装メモ |
| --- | --- | --- | --- |
| 手動マスク | 高 | 狭い範囲を意図通りに選ぶ | 既存の消しゴム / 隠蔽加工と同等のブラシ、囲み、直線、縦線、横線、矩形、楕円、選択ハンドル、Undo を持つ |
| 線形グラデーション | 高 | 上下・左右だけ暗くする、背景をなだらかに落とす | パラメータ評価だけで軽い |
| 円形 / 楕円グラデーション | 高 | 主役のスポット強調、周辺だけぼかす | 中心 / 横半径 / 縦半径 / feather を編集 |
| 輝度範囲 | 中 | ハイライトだけ、暗部だけを補正 | flood fill しないので暴走しにくい |
| カラー範囲 | 中 | 特定色だけ彩度や色相を調整 | スポイト + 許容幅 + feather |
| 被写体選択 | 中-高 | 背景ぼかし、キャラクター強調 | 任意モデルを追加 DL。被写体 / 背景の1枚マットとして扱う |
| 領域分割 | 中-高 | 髪、服、小物などを候補領域から個別選択 | 色差 / 境界 / 連結領域のクラシック分割。SAM / SAM2 系の AI 領域分割は検証の結果 v1.1.0 では見送り |

輝度 / カラー範囲マスクは Photoshop の Magic Wand のように連結領域を広げるのではなく、
画像全体に対して条件を評価する。ユーザーが嫌う「意図せず遠くまで広がる」挙動を避け、
閾値と feather で結果を予測しやすくする。

### 4.5 被写体選択と領域分割

被写体選択と領域分割は、UI と内部データの両方で分ける。

被写体選択は、U²-Netp / BiRefNet / IS-Net-Anime のような foreground/background matte
モデルを使い、被写体 / 背景の 1 枚マスクを生成する。背景を加工したい場合はマスク反転で扱う。

領域分割は、細かい候補領域を境界表示し、ユーザーがクリック / ドラッグで個別に ON/OFF する
ためのマスクである。生成直後は未選択にし、未選択候補はアニメーションする境界線だけを表示する。
選択した領域だけを選択中のマスクカラー + 明るい境界として表示する。初期実装ではモデル追加なしで、色差、境界線、連結領域から候補を作る。
被写体選択マスクがある場合は、その内側または背景だけを分割できる。被写体選択 / 領域分割
レイヤーを追加した直後は、右パネルの生成ボタン待ちに見えないよう、デフォルト設定で 1 回だけ
自動生成を開始する。領域分割の初回自動生成は画像全体を対象にする。

導入方針:

- モデルは本体に同梱しない。TensorRT 追加パックと同じ感覚で、必要なユーザーだけが追加で
  ダウンロードする。
- 被写体選択の採用候補はライセンス、モデルサイズ、ONNX / DirectML での実行可否、AI イラストでの精度を
  個別に確認してから決める。
- 生成結果は通常のマスクとして保存し、ユーザーが候補領域の ON/OFF、ブラシ、境界吸着、
  拡張 / 縮小、スムーズで手修正できるようにする。
- モデルが foreground matte だけを返す場合でも、「前景」「背景」の 2 値として使い、背景ぼかし
  プリセットに接続できる。

SAM / SAM2 系の AI 領域分割は `local_adjust_lab` で検証したが、promptable object mask
generator の出力をユーザーが期待する髪 / 服 / 小物などの意味単位へ安定して変換できず、
過分割や細かい破片が目立った。v1.1.0 では領域分割への AI 導入を見送り、クラシック分割と
手動補正をチューニングする。詳細は [archive/ai/ai-region-segmentation-retrospective.md](archive/ai/ai-region-segmentation-retrospective.md) を参照。

## 5. v1.1.0 の初期効果候補 (実装前の設計経緯)

### 5.1 全体画像補正に追加する候補

| 機能 | 優先度 | メモ |
| --- | --- | --- |
| 明瞭度 / 柔らかさ | 高 | 正負 1 スライダーにする。正で局所コントラスト増、負で柔らかくする |
| ソフトフォーカス | 高 | AI イラストでは明瞭度を上げるより、背景や全体を柔らかくする需要がありそう |
| ハイライト / シャドウ | 高 | トーンカーブより触りやすい定番補正。白飛び抑制、暗部持ち上げに使う |
| トーンカーブ | 中-高 | 最大の空白。まずは RGB 共通カーブから始め、チャンネル別は後続でもよい |
| 自然な彩度 | 中 | 彩度を上げても肌色や強い色が破綻しにくい補正 |
| かすみ除去 | 中 | 写真向け。AI イラストでは使いどころを見て優先度を調整する |
| HSL / 色相別補正 | 中 | 強力だが UI が増えるため、補正レイヤー安定後でもよい |
| tint / スポイト WB | 低-中 | 写真向け。AI イラスト中心なら優先度は少し下げる |

### 5.2 補正レイヤーに入れる候補

v1.1.0 の最小構成:

- 効果なし: レイヤー作成直後の初期値。まずマスクを作り、後から効果を選ぶ
- 色調補正: 明るさ / コントラスト / ガンマ / 彩度 / 色温度
- ぼかし: Gaussian blur
- ソフトフォーカス: 明部にじみ + blend
- モザイク: 既存隠蔽加工の処理を再利用

追加候補:

- トーンカーブ
- 明瞭度 / 柔らかさ
- ハイライト / シャドウ
- シャープ
- HSL
- Look / LUT
- Glow / Bloom
- ビネット
- フィルム粒子 / ノイズ追加
- 色収差
- ハーフトーン / 漫画調 / 印刷風 / スクリーントーン
- エッジ保持ぼかし / 滑らか化

モザイクは隠蔽加工にも存在するが、補正レイヤーにも置けるようにすると「最終隠蔽」と
「作品づくりのための加工」を同じレイヤー UI で扱える。ただし、公開用の確実な隠蔽処理は
引き続き最後段の隠蔽加工を推奨する。

背景ぼかしでは、マスク境界付近で前景色が背景側の blur に混ざる halo / edge bleed が出る
可能性がある。MVP では feather とマスク縮小で緩和する。必要になれば、前景側を簡易 inpaint
または edge-aware sampling で埋めてから背景をぼかす方式を検討する。

### 5.3 サムネイル非反映の仕上げ系レイヤー

全体画像補正はサムネイルにも反映されるため、重い処理や見た目が大きく変わる演出は入れにくい。
一方で、補正レイヤーはサムネイルへ反映しない前提にできるため、書き出し前の仕上げとして
重めの効果も扱える。全体にかけたい場合は、マスク種類を「全体」にする。

| 効果 | 優先度 | 用途 | 実装メモ |
| --- | --- | --- | --- |
| Look / LUT | 高 | 夕焼け風、夜景風、明るい日光、フィルム風などのルック適用 | まず内蔵プリセット + 強度。将来 `.cube` 読み込み |
| Glow / Bloom | 高 | 光源、髪、瞳、背景の明部を柔らかくにじませる | 明度閾値 + blur + screen/add blend |
| ビネット | 高 | 周辺を暗く / 明るくして視線誘導 | 専用効果にすると円形マスクより手早い |
| フィルム粒子 / ノイズ追加 | 中-高 | AI 絵のつるっとした質感を軽く崩す | seed 固定で再現性を持たせる |
| Orton / Soft Glow | 中 | 写真・イラストの柔らかい仕上げ | SoftFocus と近いがルック寄り |
| 色収差 / ライトリーク / 逆光ヘイズ | 中 | レンズ・フィルム・大気系の演出を範囲付きで使う | `LightLeak` は位置ハンドル、光色、範囲、ヘイズ、漏れ筋を持つローカル光漏れ、`BacklightHaze` は光源位置、光色、範囲、ヘイズ、グロー、影持ち上げを持つ逆光・空気感フィルタとして追加 |
| ハーフトーン / 漫画調 / 印刷風 / スクリーントーン | 中 | ポストフィルタ的な見た目を範囲・強度付きで使う | `Halftone` は簡易網点、`ScreenTone` は網点 / 線 / カケアミ、`ColorHalftone` は CMYK 4版ドット、`CmykPlateShift` は版ズレ、`Lithograph` は2色スポットインクの版画風、`Engraving` は線彫り/クロスハッチの古典挿絵風、`NewspaperPrint` は古新聞/古印刷物風、`Textureizer` は紙目 / キャンバス / リネン質感を持つ印刷・紙質系フィルタ |
| エッジ保持ぼかし / 滑らか化 | 中 | 背景なじませ、美肌、ノイズ感の低減 | bilateral / guided filter 系。重いので worker 前提 |

Look / LUT は「プリセット名 + 強度 + 適用色空間」を持つ。内蔵プリセットは、最初は少数に絞る。

- 夕焼け風
- 夜景風
- 明るい日光
- 淡色
- 寒色
- 暖色
- レトロ / フィルム風

外部 LUT 読み込みは、v1.1.0 の後半または次フェーズで `.cube` を候補にする。ライセンス上、
同梱 LUT は自作または配布許諾が明確なものに限定する。

## 6. 初期 UI 案 (実装前の設計経緯)

### 6.1 全体補正パネル

既存の画像補正パネルはそのまま維持し、次を追加する。

- 明瞭度 / 柔らかさスライダー
- ソフトフォーカススライダー、またはポストフィルタではない実用補正としてのソフトフォーカス
- トーンカーブを追加する場合は、折りたたみセクションか別ダイアログにする

ポストフィルタは現状の位置に残す。v1.1.0 では、ポストフィルタを最終書き出し用の本格的な
カラーグレーディング機能として扱わない。

### 6.2 補正レイヤーパネル

フルスクリーンの補正パネルから「補正」へ入れるようにする。

UI の基本構成:

- レイヤー一覧
- 新規レイヤー作成
- 表示 ON/OFF
- マスク編集ボタン
- マスク生成元の選択
- マスク反転チェック
- フェザー / 拡張縮小 / 透明度
- 効果種別の選択
- 効果ごとのパラメータ
- レイヤー複製 / 削除 / 上下移動

最初の体験は次の流れにする。

1. 「補正レイヤーを追加」
2. 空レイヤー (`手動マスク + 効果なし`) が作成される
3. マスクを作成または編集
4. 効果を選ぶ: ぼかし / ソフトフォーカス / 色調補正 / モザイク / Look / Bloom など
5. 必要なら「マスク反転」を ON
6. 強さやフェザーを調整

マスク生成元の UI は、最初は次の選択肢にする。

- 手描き / ポリゴン
- 線形グラデーション
- 円形グラデーション
- 輝度範囲
- カラー範囲
- 被写体選択
- 領域分割

被写体選択は、モデル未導入時は「モデルを追加」導線を表示する。モデルが入っている場合は
被写体 / 背景の 1 枚マットを生成し、反転や追加 / 削除マスクで調整する。

領域分割は、色差 / 境界 / 連結領域から候補領域を生成する。生成直後は未選択にし、
境界だけを表示して、クリック / ドラッグで複数領域を統合する。

背景ぼかしプリセットは、導入バリアを下げるためのショートカットとして用意する。

```
背景ぼかし:
  セグメンテーションまたは手動マスク
  -> マスク反転
  -> Blur レイヤー
  -> feather / shrink の初期値を設定
```

### 6.3 マスク編集ツール

`mask_lab` と `local_adjust_lab` で試している方向を、本体のマスク編集に戻す。

補正レイヤーでは、マスク生成元の 1 つとして「手動マスク」を持つ。この手動マスクは
試作専用の別物にせず、既存の消しゴム / 隠蔽加工のマスクツールと同等の操作体系に揃える。
後で本体へ統合するときは、消しゴム / 隠蔽加工側をこの共通手動マスク部品へ差し替えられる
構成を前提にする。

優先度高:

- バケツ
  - `K` で選択し、画像上の明示クリック 1 回だけで描画 / 消去する。ドラッグ中の連続適用は行わない
  - 「範囲の基準」は「画像の色」(既定) /「描いたマスク」。各ツールの `App` セッション内で保持し、
    設定 DB やプリセットには保存しない。「画像の色」は開始色との最大チャンネル差が許容値以下の
    画素を対象にする。「描いたマスク」では書込み対象の alpha を `>= 0.5` で 2 値化し、
    Shape を作成順に加算 / 減算した結果が書込値と異なる画素を対象にする。
    描画時は既存マスク、消去時はマスクのない部分が壁になる
  - 手動のベース / 追加 / 削除マスクのうち、現在の書込み対象そのものを参照する。
    他のマスクとの合成結果やレイヤーの反転フラグは参照しない。クリック画素が既に書込値と同じなら
    マスクと履歴を変更せず理由を表示する。閉じていない範囲は画像端まで到達し得る
  - 「塗る範囲」は全体 / 隣接のみ / 長方形 / 楕円 / 円。長方形 / 楕円 / 円は開始点から
    4 近傍で連結する範囲を求め、背景の外部接続は 8 近傍で判定する。region 面積に対する
    個々の穴の比率が「隙間の許容」以下のものだけを埋め、開始点を含み範囲内に収まる最大面積の選択図形へ整形する。
    重なり部分で複数候補が成立する場合は面積が大きい方を選ぶ
  - 図形が退化して成立しない場合は変更せず、整形前の選択範囲を黄色で約 1 秒表示して案内する
  - 両基準で同じ領域決定処理を使い、漏れ止めは全体以外、「はみ出し」は全 5 モードで有効。
    「隙間の許容」(0..=50%、既定 10%、0 は穴埋めなし) は図形 3 モードだけで有効
  - 色差許容値は境界筆の `local_adjust_edge_brush_tolerance` と共用する。どちらも開始色との
    最大チャンネル差を表し、同じレイヤー編集内に同義の値を 2 つ置かない。
    「描いたマスク」では色差許容値だけを無効化し、値は保持する
  - 書込みは対象の alpha 本体だけに行い、図形は変更しない。「画像の色」では図形を障壁にしない。
    `subtract` Shape 内を塗っても合成時に再び抜け、`add` Shape 自体はバケツで消せない。
    1 回の適用は Undo 1 手とし、保存形式は変えない
- クリックで点を置くポリゴン選択
  - ビットマップ系の範囲選択として扱い、クリックで頂点追加、始点付近クリック、右クリック、
    または Enter で確定、Esc でキャンセル、Ctrl+Z で頂点を 1 つ戻す
  - 消しゴム / 隠蔽加工 / `local_adjust_lab` で同じ操作感に揃える
- マスクの拡張 / 縮小 / スムーズ
  - `local_adjust_lab` では手動マスクのビットマップ本体に対する `拡張 +1`、
    `縮小 -1`、`スムーズ` ボタンとして試す。レイヤー側の非破壊 `mask_expand_px` /
    `mask_feather_px` とは別に、手修正用の破壊的な編集操作として扱う
- 境界で止まりやすいブラシ
  - 初期実装は `local_adjust_lab` の `境界筆 [A]` として、ストローク開始点の色に近い
    ピクセルだけをブラシ円内で塗る方式にする。全画面 flood fill は行わず、影響範囲を
    ブラシ周辺に閉じる
  - ブラシ円内で開始点から連結している近似色だけを塗り、画像エッジを通行止めとして扱う。
    近似色が境界の向こう側にあっても、連結していなければ塗らない
  - 内部描線などが境界判定されて塗り漏れる場合に備え、`Ctrl` 押下中は境界判定なしの
    通常筆として動かす。`Ctrl` 押下中でも境界の強調表示は維持し、抜けた箇所を確認しながら
    通常筆で補えるようにする
  - `境界線を含む` オプションを持たせる。オンのときは、境界筆で塗れた領域に接している
    検出境界だけを少し追加 / 除外する。ブラシ円内の境界を一括処理する独立ツールより、
    操作対象を予測しやすくする
- ラフに置いた線や点の境界吸着
  - 多角形ツールではクリック候補点を常時表示する。`Ctrl` 押下中は候補点自体を
    近傍の強い境界へ吸着し、クリック前に追加位置を確認できるようにする
  - 吸着半径は画像ピクセルではなく画面 px として扱う。ズーム時に探索範囲が画面上で
    不自然に膨らまないよう、内部で画像座標へ換算してから探索する
  - 吸着候補は境界強度だけでなくカーソルからの距離も強く評価する。遠い強境界へ
    飛ぶより、カーソル近傍の十分な境界を優先する
  - mIV 本体の画像フルスクリーンでは `Shift` 押しっぱなしがルーペなので、
    境界吸着 / 境界強調のモディファイヤは `Ctrl` を基本にする
- 境界候補の表示と補完
  - エッジ勾配だけでなく、周囲より暗い線 / 周囲より明るい線の内部も境界候補に含める。
    黒髪に白線、明るい髪に濃い線など、線色の方向が逆でも拾えるようにする
  - `Ctrl` 押下中は同じエッジ判定を画像上に強調表示し、どの境界が対象になるか
    事前に確認できるようにする
  - 強調表示は水色固定にせず、画像色に埋もれにくいマゼンタ〜黄色系のアニメーション色と
    暗色下地で表示する
  - 検出境界に 1〜2px 程度の小さい途切れがある場合は、`境界ギャップ補完` で穴埋めして
    連続した境界として扱う
  - `境界追加` / `境界除外` の独立ツールは試作上の検証用に留め、通常 UI からは外す。
    追加 / 除外の使い分けは、境界筆の描画 / 消去と `境界線を含む` オプションに寄せる
- 隙間補完ブラシ
  - `隙間補完 [G]` として、左右または上下を既存マスクに挟まれた細い未塗り部分を
    指定幅内で補完する。境界筆で残る数 px の空白を手早く埋めるための補助ツール

ビットマップマスクの破壊的な調整は、別見出しにせずビットマップツール直下へ置く。
`1px 拡張` / `1px 縮小` は、粗く塗った後に少し太らせて手で削る用途があるため残す。
`スムーズ` は 2 値マスクの方針と重なるので削除し、境界を柔らかくする用途は
レイヤー側の非破壊 `ぼかし境界` に統一する。
AI イラストでは、線にグラデーションが入る、線色が均一でない、塗りと線の明度差が小さい、
内部描写が境界に見える、といった条件が重なりやすい。このため、決定的アルゴリズムだけで
常に「意図した線」だけを精密に拾うのは難しい。境界筆は精度を上げ続けるより、境界表示、
通常筆への一時切り替え、隙間補完、`境界線を含む` のような予測しやすい手修正導線を重視する。
境界筆側は境界近傍の余白を取りすぎないよう、エッジ判定そのものの画素だけを通行止めにして、
境界ぎりぎりまで塗れる方向に調整する。

レイヤー追加時にマスク種類を選ぶ。追加後にマスク種類を変更したい場合は、右パネルの
`マスク種類変更` から専用ダイアログを開き、加工内容を残したままベースマスクだけを置き換える。
既存の追加 / 削除マスクが予告なく消える事故を避けるため、変更ダイアログの下部に
`追加/削除マスクを保持する` チェックボックスを表示し、デフォルトで ON にする。
追加ダイアログとマスク種類変更ダイアログは画面中央付近に表示し、主パネルや右パネルの裏に潜らないようにする。

`元画像表示` と `選択マスク表示` は確認頻度が高いため、補正パネルでは処理順の下に置き、
試作では `Q` / `W` をショートカットにする。切り取りパネルではマスク表示切替は出さず、
crop 外の暗転を常時表示する。3 種類程度のマスクカラープリセットは `表示:` 行の右側に
小さいボタンとして置き、ピンク系の画像でも見分けやすい色へ切り替えられるようにする。
選択中レイヤーの寄与を確認するため、`Ctrl+Shift` 押下中は全レイヤー反映済み結果から
選択中レイヤーだけを一時的に除外したプレビューを表示する。`Ctrl` 単体の元画像プレビューとは
別用途で、前後のレイヤーや重ね順は維持したまま比較できるようにする。
レイヤーは一覧上で一時的に有効 / 無効を切り替えられるようにする。
Undo / Redo は `Ctrl+Z` / `Ctrl+Y` / `Ctrl+Shift+Z` をサポートする。
大きい画像ではビットマップマスクのスナップショットが重くなるため、Undo / Redo の保持数は
画像サイズに応じて制限する。境界検出は合成画像の単体テストで、黒線 / 白線 / 小さい検出穴の
補完を検証し、境界筆の `境界線を含む` が線幅の数倍に太る退行を防ぐ。
試作 UI は、左パネルを「選択と一覧」、右パネルを「選んだもののパラメータ」に分ける。
左パネルには処理順、補正パネル用の表示切替、レイヤー一覧、
加工内容の種類、手動マスクのツール選択を置く。レイヤー名編集や選択中レイヤーの個別ブロックは置かず、
有効 / 無効はレイヤーカード左上のチェックボックスで扱う。右パネルには筆サイズ、境界しきい値、
マスク反転 / 不透明度 / 拡張 / フェザー、
グラデーション / 範囲マスクの数値、加工内容のスライダーを置く。
左右パネル内は控えめな左アクセント線で分類し、背景色は変えずに作業領域を見分けやすくする。
加工内容は黄、追加 / 削除マスクやマスク設定は緑、描画ツールは青、それ以外の操作は灰色を基調にする。
レイヤー一覧は有効チェック、マスクサムネイル、マスク種類、加工内容を表示し、
スクロールせずに対象レイヤーを選び直せるようにする。

補正レイヤーのモザイクは、既存の隠蔽加工と文言・考え方を揃える。タイルサイズは
長辺比率 / 固定 px の 2 モードを持ち、プリセットは長辺比率 0.5 倍 / 1 倍 / 2 倍を
起点にする。境界処理は隠蔽加工と同じく、`マスクを含むタイルを不透明で描画` /
`マスクを含むタイルをマスクの割合に応じた不透明度で描画` / `マスクの形に沿って描画`
を選べるようにする。`マスクを含むタイルを不透明で描画` では、タイル境界を維持するため
補正レイヤー側でもマスク外へモザイクが広がる専用合成を使う。

1792x2304 程度の画像でも操作追従を優先するため、ドラッグ中は補正の最終結果レンダーを
開始しない。マスクプレビューのフル解像度テクスチャ更新も一定間隔で間引き、ポインタ操作が
止まってから高精度表示へ追いつかせる。
最終結果レンダーの再チェックは 90ms 程度でよいが、筆のマスクプレビュー更新は 60fps を狙える
16ms 程度の間隔に分ける。両者を同じ throttle 値にしない。
通常筆、境界筆、隙間補完は、前回ポインタ位置から現在位置までをブラシサイズに応じた間隔で
補間してスタンプする。高速ドラッグ時に円形スタンプが飛び飛びになるのを避けつつ、
境界筆では 1 フレームあたりの補間数に上限を設けて応答なしを防ぐ。
素早い円描画では入力点同士が遠く、直線補間だけだと多角形状になりやすいため、
直近 3 点を使った Catmull-Rom 補間でストロークを滑らかにする。
通常筆は円内判定を全ピクセルで行わず、行ごとの塗り範囲に変換して処理する。複数スタンプを
1 入力イベント内で処理した場合も、`dirty` 通知とプレビュー更新要求は最後にまとめる。
ライブストローク表示は、実際に確定したマスクと見分けにくくなるため採用しない。
境界筆は、ツール選択時または `Ctrl` 境界表示時に、現在のしきい値に対応したフル解像度の
境界マップを準備して使い回す。しきい値やギャップ補完を変更した場合は再生成する。
性能調査は大量ログではなく、準備時間やマスク更新時間のような小さい計測値をステータス表示や
開発用表示へ出す方針にする。原因を絞るまではログを常時吐かない。
筆のカクつき調査では、`target/local_adjust_lab_perf.log` に 1 秒ごとの統計を出す。
ログはフレームごとの全イベントではなく、`input/frame`、`stamps/frame`、
`input_gap_px_max`、ブラシ処理時間、マスク評価 / テクスチャ更新時間、再合成時間の集計にする。
また、同一フレーム内に届いた `PointerMoved` を処理し、1 フレーム 1 点だけでストロークを
作らないようにする。

§1.679（v4.11.0）の入力境界は `app/canvas_gesture.rs` で共通化する。
補正・消しゴム・隠蔽の各 canvas は集約された down/released フラグではなく、
所有 viewport の press→各 move→release を順に扱う。release 自身の座標を更新してから
1 gesture を確定するため、中間 move pass の無いクリック／ドラッグも取りこぼさない。
バケツ・スポイト・多角形頂点は各 press ごとに処理する。既存の編集 document・Undo・
保存と再合成の owner は維持し、入力 transport へ文書 payload を複製しない。

マスクプレビューは 1 枚のフル解像度テクスチャを毎回更新せず、256px 程度のタイルに分ける。
筆ストロークでは変更範囲にかかるタイルだけを更新し、全画面の `texture.set` による 20〜50ms
級の停滞を避ける。
高速ストローク時は、外接矩形に含まれる全タイルではなく、実際にブラシが触れたタイル集合だけを
更新する。ログには `mask_tiles/update` を出し、タイル更新数と `mask_texture_ms` の相関を見る。
さらに、手動マスクで `拡張/縮小` と `ぼかし境界` が 0 の場合は、フル解像度の
`evaluate_layer_mask` を通さず、変更タイルだけをレイヤーの `RasterVectorMask` から直接評価する。
これにより筆ドラッグ中の固定 10ms 程度のマスク評価コストを避ける。

AI 自動検出よりも、ユーザーの意図した範囲を狭く安全に作れることを優先する。
セグメンテーションは「自動で完璧に確定する」機能ではなく、マスク作成の出発点として扱う。

## 7. 現行の永続化

### 7.0 mIV 本体統合時の最小方針

本体統合では、中央 DB を authoritative にする。フォルダ移動時の復元用バックアップとして、
既存の `mimageviewer.dat` に `local_adjust_layers` と `export_crop` を追加し、
`adjustment.db` / `mask.db` / `conceal.db` と同じサイドカー同期に載せる。

- 保存先: `%APPDATA%/mimageviewer/local_adjust.db`
- 最後段 crop 保存先: `%APPDATA%/mimageviewer/export_crop.db`
- サイドカー: フォルダ単位 `mimageviewer.dat` の各エントリに `local_adjust_layers` を保存する。
- crop サイドカー: 同じエントリに `export_crop` を保存する。
- キー規則: `App::page_path_key` と同じ正規化済み page key
- 対象: 通常画像 / ZIP 内画像 / PDF ページ
- サムネイル: raw thumbnail と永続 edit preview を分離する。edit preview は
  erase / local-adjust / conceal / crop / 注釈を反映し、未生成・失効中は raw とバッジへ fallback する。
- stale 中の表示: 古い補正レイヤー結果を残さず、補正レイヤー抜きの現在ベース画像を即時表示する。

現在の mIV 本体 UI は、フルスクリーン左パネルのヘッダーに
`消しゴム -> 補正レイヤー -> 隠蔽加工 -> 切り取り -> エクスポート` の順でアイコンを並べ、
補正レイヤーアイコンから、消しゴム / 隠蔽加工と同じ右上 `×` 付きの
独立左パネルを開く。切り取りアイコンは crop モードの独立左パネルを開き、エクスポート
アイコンは `Ctrl+E` と同じ別ダイアログへ合流する (crop とエクスポートは別機能)。
補正レイヤーは `local_adjust_lab` と同じく、左パネルにレイヤー一覧 /
効果選択 / 手描きツール選択、右パネルにツール設定 / マスク設定 / 効果パラメータを置く。
効果ごとの詳細パラメータ編集、マスク編集、レイヤー並べ替え、
Undo / Redo、独立した切り取り (crop) モードまで本体へ接続済み。
プレビューは自動反映し、手動プレビュー用アイコンは置かない。

画像単位 `.miv` サイドカー案は `local_adjust_lab` の検証用に残し、本体では既存の
フォルダ単位 `mimageviewer.dat` を使う。中央 DB に既に補正レイヤーがある場合、サイドカーからの
インポートでは上書きしない。

現行の中央 DB と crop DB:

- `local_adjust_db.rs`
- `%APPDATA%/mimageviewer/local_adjust.db`
- `export_crop.rs`
- `%APPDATA%/mimageviewer/export_crop.db`

`local_adjust.db` はレイヤーごとの行ではなく、ページ単位の JSON 配列を保存する:

```sql
CREATE TABLE local_adjust_pages (
    page_path   TEXT PRIMARY KEY,
    layers_json TEXT NOT NULL,
    updated_at  INTEGER NOT NULL DEFAULT (unixepoch())
);
```

`page_path` の正規化は `adjustment_db::normalize_path` と同じ規則に揃える。
ZIP / PDF ページのキーも既存のページキー生成に合わせる。

`layers_json` はページの順序付き `Vec<LocalAdjustmentLayer>` 全体を serialize する。
空配列は行削除として扱う。中央 DB を authoritative とし、DB に行がない場合だけ
`mimageviewer.dat` の `local_adjust_layers` から import するため、既存 DB をサイドカーで
上書きしない。

フォルダ load / rehydrate では exact page key の存在集合 (`local_adjust_pages`) だけを取得し、
巨大になり得る `layers_json` は UI thread で読まない。表示、補正レイヤーパネル入場、
capture / export など実体が必要になったとき、`maybe_start_local_adjust_render*` が DB path /
page key を `local-adjust-render` worker へ渡す。worker が `LocalAdjustDb` を read-only で開き、
1 ページ分の JSON load / deserialize、mask resize、source 解像度 compose まで行う。UI は
request / generation が現在値と一致する結果だけを cache へ入れ、GPU upload を律速する。

サイドカーバックアップ `mimageviewer.dat` には `local_adjust_layers` 配列と `export_crop` を保存する。
`local_adjust_lab` の `foo.png.miv` 形式は検証用で、本体の正式保存形式ではない。

## 8. 現行のキャッシュ境界

source 解像度の edit chain は次の ownership を持つ:

```
raw fs_cache
  -> erase_result_cache
  -> local_adjust_cache
  -> conceal_cache
  -> edit_result_cache[EditResultKey]
```

全体色調 / final AI / smart sharpen / colorize / Creative LUT / post-filter はこの後の
`final_composite_cache` 側で適用する。したがって local-adjust の入力へ adjustment / AI の
表示結果を戻してはならない。

```
local adjust source:
  erase_result_cache > fs_cache

conceal source:
  local_adjust_cache > erase_result_cache > fs_cache

normal display:
  final_composite_cache > edit_result_cache > fs_cache
```

`local_adjust_cache` は非同期 worker で生成する。補正レイヤーが存在するが cache が未生成、
stale、または worker 実行中の場合、表示は `local adjust source` の現在ベース画像へ戻す。
これによりパラメータ変更後に古い補正レイヤー結果が画面へ残る混乱を避け、入力操作と
パネル描画を止めずに最新結果だけを遅延反映する。

### 8.1 無効化

| 変更 | edit chain | final pipeline | 永続 edit preview |
| --- | --- | --- | --- |
| raw 入力 / 消しゴム変更 | 該当 idx の erase 以降を失効 | 該当 idx を失効 | 非同期削除 |
| 補正レイヤー変更 | erase は保持、local / conceal / edit を失効 | 該当 idx を失効 | 非同期削除 |
| 隠蔽マスク変更 | erase / local は保持、conceal / edit を失効 | 該当 idx を失効 | 非同期削除 |
| 隠蔽パラメータ変更 | local まで保持、全 idx の edit を失効 | 全 idx を失効 | 対象 preview を失効 |
| 全体補正 / AI / final effect 変更 | **保持** | 必要な final 段だけ失効 | 色調 preview だけを必要に応じ再生成 |
| crop 変更 | **保持** | **保持** | crop 済み preview だけ非同期削除・再生成 |
| 回転変更 | **保持** | **保持** | 保持 |

`EditResultKey` に crop は含めない。最後段 crop は `local_adjust_cache` / `conceal_cache` /
`edit_result_cache` / final AI / final composite の内部画像を変えず、通常表示の overlay と
capture / export の切り出し範囲だけを変える。

通常の local / conceal materialization は、`ViewerContextBundle` 所有の
`local_adjust_pending[idx]` と対応 cache に閉じる。bundle swap / park では pending も一緒に移動し、
context の invalidation / drop はその context の token だけを cancel する。別 context の read-only
close で sibling の materialization を失効させてはならない。

一方、layer bypass / prefix preview の cache と pending はまだこの bundle ownership に入っていない。
この残件は [v2.8.1 S1 監査](review-v2.8.1/s1-local-adjust.md)に記録しており、通常
materialization の解消を理由に注記を外さない。

## 9. パフォーマンス方針

色調補正は LUT で軽いが、複数レイヤー・フェザー・ぼかし・ソフトフォーカスはフル解像度では
重くなる。UI 応答性を守るため、次を基本にする。

- レイヤー効果はマスクの bbox と効果半径ぶんだけ処理する。
- ぼかしやソフトフォーカスは separable blur を使う。
- Look / LUT、Bloom、粒子、ハーフトーン、スクリーントーン、エッジ保持ぼかしなどの仕上げ系は、全体画像補正ではなく
  補正レイヤー側へ置く。サムネイルには反映せず、表示 / 書き出し用の worker で処理する。
- UI 操作自体を妨げないことを優先する。表示への反映が数百ミリ秒遅れることは許容し、
  操作中の入力、ドラッグ、パネル描画を止めない。
- 高速化のためにパイプラインを過度に複雑化しない。まずは「シンプルな再計算 + 非同期化 +
  古い結果の破棄」で成立させる。
- 全体補正のドラッグ中は、重い補正レイヤーと隠蔽加工の再合成を debounce し、release または
  短い idle 後に最新パラメータだけを再合成する。必要なら暫定表示は上流補正のみでよい。
- 表示 / edit assembly 用のレイヤー合成は効果の軽重にかかわらず `local-adjust-render` worker で
  実行し、lazy DB / JSON load も同じ worker 境界へ置く。UI スレッドは poll / stale 検証と
  1 フレーム 1 枚の GPU upload だけを行う。
- worker の結果には generation を持たせ、古い合成結果が遅れて返ってきても採用しない。
- パラメータ変更で新しい generation が発生した場合、実行中 worker にはキャンセルフラグを立てる。
  generation 破棄は古い結果の採用防止、キャンセルはメディアンなど重い効果の待ち時間削減として
  別に扱う。行単位や layer 単位で進められる重い効果は、処理ループ内でもキャンセルを確認する。
  現行 materialization は専用の進捗率 state を持たず、cat=&quot;edit_materialize&quot; の stage 別 perf
  event (`db_read` / `decode` / `raster` / `compose` / `upload`) で時間を追跡する。
- 再合成や反映待ちは、ステータス文字列だけでなく左パネル上部の常時見えるインジケータで示す。
  `再合成中`、`反映待ち`、`マスク更新`、`最新` を色付きの `●` で表示し、処理遅延が仕様通りで
  あることをユーザーがすぐ判断できるようにする。
- 右側のレイヤーパネルに `選択レイヤーまでプレビュー` を用意する。オンの間は表示用再合成を
  選択レイヤーまでで止め、後続の重いレイヤーを一時的に省略して調整できるようにする。
  保存時はこのプレビュー制限を使わず、全レイヤーで再合成して書き出す。
- PDF ズーム再レンダリングや AI アップスケールでソース解像度が変わる場合、マスクを一度だけ
  ソース解像度へリスケールする。

## 10. 実装フェーズ (完了までの設計経緯)

### mIV 本体統合タスクリスト

本体統合は、実機試験前に戻しやすい小コミットへ分けて進める。

1. 統合方針とプレビュー仕様を docs に明文化する。
2. mIV 本体に `local-adjust-core` 依存と `local_adjust_db` の最小永続化を追加する。
3. `App` 状態に補正レイヤー保持・読込・保存・バッジ用集合を追加する。
4. `local_adjust_cache` と世代管理を追加し、stale 中は下位レイヤーを即時表示する。
5. 補正レイヤー合成 worker を追加し、キャンセルと古い結果破棄を実装する。
6. `resolve_fs_processed_texture` と隠蔽加工の入力解決に `local_adjust_cache` を組み込む。
7. UI を追加する。レイヤー一覧、追加 / 削除 / ON-OFF、効果選択、主要パラメータ編集を含める。
8. マスク最小対応を追加する。最初は安全な Full / 既存マスク UI に接続しやすい範囲から始める。
9. Undo / Redo とキャッシュ無効化ルールを補正レイヤー操作へ接続する。
10. Ctrl+E 書き出しと pipeline debug に補正レイヤー段を追加する。
11. perf 計測、ユニットテスト、必要な実機試験項目を追加する。
12. 後続として `local-adjust-ui` 共通化の要否を判断する。

### Phase 1: 全体補正の拡張

- `AdjustParams` に明瞭度 / 柔らかさ、必要ならソフトフォーカスを追加。
- ハイライト / シャドウ補正を追加する。
- `apply_adjustments_fast` に実装。
- 補正パネルにスライダーを追加。
- サムネイル補正にも乗るよう `is_color_identity()` を更新。

### Phase 2: マスク機能強化

- `mask_lab` のクリックポリゴン、境界吸着、境界停止ブラシ、境界追加 / 除去ブラシを評価。
  最終 UI では追加 / 除去の独立ツールを境界筆オプションへ統合する。
- 本体の消しゴム / 隠蔽加工の共通マスク UI へ移植する。
- 拡張 / 縮小 / スムーズを本体 UI に追加する。
- 線形 / 円形グラデーションマスクを追加する。
- 輝度 / カラー範囲マスクを追加する。

### Phase 3: 補正レイヤーの最小実装

- `local_adjust_db.rs` を追加。
- `LocalAdjustmentLayer` / `LocalEffect` を定義。
- `local_adjust_cache` を追加。
- 効果なし、色調補正、ぼかし、ソフトフォーカスの 4 効果を実装。
- マスク反転、フェザー、拡張 / 縮小、透明度を実装。
- フルスクリーン UI にレイヤー一覧と編集 UI を追加。

### Phase 3b: 仕上げ系レイヤー効果

サムネイルに反映しない補正レイヤー側へ、重めの仕上げ効果を追加する。

- Look / LUT: 内蔵プリセット + 強度。外部 `.cube` は後続候補
- Glow / Bloom
- ビネット
- フィルム粒子 / ノイズ追加
- Orton / Soft Glow
- 色収差
- ハーフトーン / 漫画調 / 印刷風 / スクリーントーン
- エッジ保持ぼかし / 滑らか化

実装順は、見た目の価値が分かりやすく実装リスクが低いものから始める。
推奨順は Look / LUT、Bloom、ビネット、フィルム粒子、色収差、ハーフトーン、
エッジ保持ぼかし。

プロトタイプでは `local-adjust-core` と `local_adjust_lab` に、内蔵 Look、Bloom、
ビネット、フィルム粒子、色収差、ハーフトーン、スクリーントーン、カラーハーフトーン、テクスチャライザ、エッジ保持ぼかし、Orton / Soft Glow を追加済み。
Orton / Soft Glow は Soft Focus と Bloom とは別に、ボケコピーの明るさ、コントラスト、彩度を調整できるルック寄りの専用効果として扱う。

### Phase 4: 被写体選択 / 領域分割マスクの検証

- 被写体選択は foreground matte 型モデルを追加ダウンロード方式で検証する。
- 候補モデルのライセンス、サイズ、ONNX / DirectML 実行可否を確認する。
- 領域分割は色差 / 境界 / 連結領域のクラシック方式を AI イラストでチューニングする。
- AI / SAM 系の複数候補型領域分割は、実験結果が弱かったため v1.1.0 では採用しない。
- 生成結果は通常マスクへ変換し、追加 / 削除マスクで手修正できるようにする。

### Phase 5: 書き出し連携と polish

- Ctrl+E 書き出しが補正レイヤーを含むようにする。
- Undo / Redo に補正レイヤー操作を乗せる。
- レイヤー複製、上下移動、名前変更、ON/OFF を整える。
- 必要ならスロットやプリセットを追加する。

### Phase 5b: 切り取り (crop) モード — 独立モード化 (2026-06-05 実装)

当初は「エクスポートパネルに統合された最後段 crop」として実装したが、消しゴム / 隠蔽加工と
同じ **独立した overlay 編集モード** に作り変えた (`export_crop_mode` フラグ + `ui_crop.rs`)。
crop は **エクスポートとは別機能** で、エクスポートダイアログには crop UI を持たせない。

- crop rect を source image coordinate (`export_crop.db` + `mimageviewer.dat`) に保存する。
- **独立アイコン**: 補正パネルヘッダーの 5 つ目アイコン「切り取り」(`draw_crop_icon`) から
  `enter_export_crop_mode` で入る。消しゴみ (E) / 隠蔽 (Ctrl+M) と同じ作法で、見開き double
  からは Single へ pivot し、Esc / close で復元する。当面ホットキーは付けない (アイコンのみ)。
- **表示は crop 外暗転 overlay のみ** (`draw_export_crop_overlay`)。crop モード中はハンドル +
  暗転、モード外でも crop を持つページは暗転枠を表示する (`export_crop_mode || has_crop`)。
  内部画像サイズ・表示 UV は変えない (UV rect での実切り出しはしない方針)。
- 実際の切り出しは **Ctrl+S コピー / Ctrl+E 書き出しの最終段**で `crop_color_image` により行う。
- `local_adjust_cache` / `conceal_cache` / `edit_result_cache` / final AI / final composite は
  crop 変更で破棄しない。永続 edit preview WebP だけを失効・再生成する。
- 切り取りパネル (`draw_crop_panel`): 比率 (自由 / 現在比率 / 1:1 / 4:3 / 3:4 / 16:9 / 9:16)、
  有効化・解除、X / Y / W / H 数値入力、画像内ドラッグでの crop rect 作成 / ハンドル編集。
  全体サイズと同じ crop rect は切り取りなしとして扱う。
- 途中 crop や水平補正、見開き左右ページ個別の crop 編集 (export 側は対応済み) は将来課題。
- **エクスポート側**: Ctrl+E はエクスポート専用 (ダイアログ直行)。crop UI は持たず、代わりに
  出力ダウンスケール (`ExportScale`: そのまま / 1/2 / 1/4 / **長辺 px 指定**) を持つ。長辺 px
  指定は AI アップスケールの巨大サイズを一定上限へ収める用途で、長辺が指定値を超えるときだけ
  等比縮小しアップスケールはしない。

### crop / ジオメトリ案の比較 (実装前の設計経緯)

以下は実装前に比較した案である。現行実装は案 B を基礎に、通常表示を暗転 overlay、
実切り出しを capture / export の最終出力段とした。例示した当時の pipeline 順は現行仕様では
ないため、処理順は §3 を正本とする。途中 crop と水平補正だけが将来候補として残る。

crop は投稿前の軽い仕上げとして価値が高い。特に Look / Bloom / 粒子などの仕上げ系レイヤーを
整備すると、「最後に構図を詰めたい」需要が強くなる。

ただし、crop は画像サイズと座標系を変えるため、補正レイヤーより影響範囲が大きい。

#### 案 A: パイプライン途中に crop を入れる

例:

```text
元画像
  -> AI denoise / upscale
  -> 全体画像補正
  -> ポストフィルタ
  -> 消しゴム / 補完
  -> crop
  -> 補正レイヤー x N
  -> 隠蔽加工
  -> 表示 / 書き出し
```

利点:

- crop 後の画面だけを見ながら、補正や隠蔽加工を作れる。
- crop 後解像度で重い補正を走らせられる。

問題:

- crop 変更時に、補正マスク、グラデーション、セグメンテーション結果、隠蔽マスクを再投影する
  必要がある。
- crop 前に作った消しゴムマスクと、crop 後に作る補正 / 隠蔽マスクで座標系が分かれる。
- DB 保存、サイドカー、Undo、キャッシュキーに crop transform を含める必要がある。
- crop を後から広げた場合、crop 外に存在しなかった downstream マスクをどう扱うか判断が必要。
- ZIP / PDF ページ、見開き、比較表示、右 Ctrl 元画像プレビューの扱いが複雑になる。

途中 crop は柔軟だが、v1.1.0 の実装量としては重い。やるなら、全マスクと表示座標を
「source image coordinate + transform」で扱う共通座標変換層を先に作る必要がある。

#### 案 B: 最後段の非破壊 crop にする

例:

```text
元画像
  -> AI denoise / upscale
  -> 全体画像補正
  -> ポストフィルタ
  -> 消しゴム / 補完
  -> 補正レイヤー x N
  -> 隠蔽加工
  -> crop
  -> 表示 / 書き出し
```

利点:

- crop 直前まで内部画像サイズを変えないため、既存パイプライン、マスク DB、隠蔽加工、cache の影響が
  最小になる。
- crop rect は source image coordinate の矩形として保存すればよい。
- crop 変更時も upstream の補正やマスクを再計算・再投影しなくてよい。
- 表示時は crop overlay / crop preview、書き出し時は最後に切り出し、という単純な実装にできる。

問題:

- crop 後の構図だけを見ながらマスク編集したい場合、UI 上は crop 外を隠す preview 表示が必要。
- crop 後解像度で重い補正を軽くするメリットは得られない。
- crop 外にある隠蔽加工や補正も内部的には計算されるため、処理効率だけ見れば無駄がある。

#### 案 C: 破壊的 crop ツールとして別画像保存

利点:

- 実装が最も単純。
- crop 後の画像を新しい入力として扱えるため、既存 pipeline への影響はほぼない。

問題:

- 作業が分断される。
- crop 前に行った補正やマスクを再利用しづらい。
- ユーザー体験としては、軽い仕上げ用途には不便。

#### 当時の推奨と採用結果

案 B の「最後段の非破壊 crop」を採用した。

- 内部パイプラインの解像度は最後まで変えない。
- crop rect は source image coordinate で保存する。
- 切り取りパネル表示中は crop 外を常に暗くし、crop 範囲を確認しながら調整できるようにする。
- 書き出し時は隠蔽加工まで反映した最終画像に crop を適用する。
- crop 外を暗くする overlay を実装した。crop 内だけへズームする preview mode は採用していない。

この形なら、パイプライン途中で解像度が変わらないため、v1.1.0 の補正レイヤー実装を
大きく複雑化せずに crop 需要へ応えられる。将来、crop 後解像度での編集や水平補正まで
扱いたくなった段階で、案 A の transform layer 方式を検討する。

## 11. 検証項目

- 全体補正のみの既存画像が v1.0.0 と同じ順序で表示される。
- 消しゴム結果の上に補正が乗る。
- 補正の上に隠蔽加工が乗る。
- マスク反転 ON/OFF で保存マスク自体は変化しない。
- 補正を変更すると `conceal_cache` も更新される。
- 大きい画像でスライダー操作中に UI が固まらない。
- ZIP / PDF ページでもキー生成と保存が既存補正と同じ規則になる。
- 右 Ctrl の元画像プレビューで、補正レイヤーも一時的に外れる。
- 書き出し結果が表示結果と一致する。
- crop を変更しても `local_adjust_cache` / `conceal_cache` は破棄されず、
  crop 外暗転 overlay と書き出し範囲だけが変わる。
- crop を持つページでも、内部マスク座標は source image coordinate のまま扱える。

### 11.1 mIV 最小統合の手動実機試験チェック (実施状況未確認)

2026-06-03 時点の mIV 本体統合では、`local_adjust_lab` の効果ピッカー、効果パラメータ UI、
マスク種別 UI、グラデーション/カラー/手描き/効果位置ハンドルの主要キャンバス操作、
Undo / Redo を本体へ移植済み。2026-06-05 に切り取り (crop) を独立モード化した。
フルスクリーン左パネルの補正レイヤー / 切り取り / エクスポートアイコンから縦通しを確認する。

- 左パネルヘッダーのアイコンが、左から
  `消しゴム -> 補正レイヤー -> 隠蔽加工 -> 切り取り -> エクスポート` の順に並ぶ。
- 補正レイヤーアイコンで右上 `×` 付きの独立左パネルと右ツールパネルが開き、
  `×` または `Esc` で閉じられる。
- 切り取りアイコンで crop モードの独立左パネルが開き、比率 / X・Y・W・H / ハンドルドラッグで
  crop rect を編集できる。crop 外が暗転し、Esc で抜けると通常表示にも暗転枠が残る。
- エクスポートアイコン / `Ctrl+E` でエクスポートダイアログが開く (crop UI は無く、
  出力ダウンスケールに長辺 px 指定を持つ)。
- 補正レイヤーパネルの効果検索で、効果名・短縮名・説明文をキーワード絞り込みしながら
  全 `LocalEffect` を追加できる。
- 選択レイヤーの効果パラメータ UI から、コピー/ペースト/リセット、スポイト、位置ハンドル表示、
  3D LUT 読み込みを操作できる。
- レイヤー行の `↑` / `↓` で順序を入れ替えられる。
- マスク種別を `全体` / `手動` / `線形` / `円形` / `輝度` / `カラー` /
  `被写体` / `領域` に切り替えられる。
- `被写体` マスクでは U²-Netp の生成 / 再生成、被写体選択 / 背景選択、輪郭補正を操作できる。
- `領域` マスクでは画像全体 / 被写体内 / 背景のクラシック領域分割を非同期生成し、
  生成後に画像上クリックで領域を追加 / 解除できる。
- 画像上ドラッグで線形/円形グラデーション、効果中心ハンドル、手描き `RasterVector` マスクを編集できる。
  手描きマスクでは、筆、バケツ、境界筆、隙間補完、囲み、多角形、直線、縦線、横線、矩形、楕円を作成できる。
  選択ツールでは図形マスクを選択し、図形本体やハンドルをドラッグして位置/サイズを調整できる。
  非手動マスクでは、追加/削除マスクを開いたときだけ手描きブラシが有効になる。
- カラー範囲、選択色、RGB パラメータのスポイトは画像クリックで対象色を拾える。
- 追加直後は古い補正レイヤー結果を残さず、一度下位画像で表示された後、非同期完了で
  補正レイヤー結果へ差し替わる。
- ON/OFF、削除、全削除が DB に保存され、フォルダを開き直してもレイヤー一覧と `局`
  バッジが復元される。永続 edit preview が有効なら補正レイヤー結果を反映した preview が
  復元され、未生成・失効中は raw thumbnail とバッジへ fallback する。
- 消しゴムマスクがあるページでは、消しゴム結果が揃ってから補正レイヤーが乗る。
- 隠蔽加工マスクがあるページでは、補正レイヤー結果の上に隠蔽加工が乗る。
- 右 Ctrl 元画像プレビューでは補正レイヤー結果も一時的に外れる。
- Ctrl+E / キャプチャ保存は、補正レイヤーが有効な場合 `local_adjust_cache` 完了後だけ
  実行でき、下位画像を誤って保存しない。
- 最後段 crop が有効なページでは、通常表示に crop 外暗転 overlay が出て、Ctrl+S コピー/保存と
  Ctrl+E エクスポートの最終段で切り出される。crop 変更では `local_adjust_cache` /
  `conceal_cache` は破棄されない。
- `Ctrl+Alt+Shift+D` の pipeline debug 出力に `56_local_adjust_source_current`、
  `57_local_adjust_recomputed`、`58_local_adjust_current` が含まれる。
- Ctrl+Z / Ctrl+Y でレイヤー追加/削除、パラメータ編集、キャンバス編集、LUT 読み込みが戻る。
- 現時点の意図的な未実装: `local-adjust-ui` 共通 crate 化。

## 12. 初期優先順位 (実装前の設計経緯)

最初に作る価値が高い組み合わせ:

1. 明瞭度 / 柔らかさ
2. ハイライト / シャドウ
3. クリックポリゴン + マスク拡張 / 縮小 / スムーズ
4. グラデーションマスク
5. 補正レイヤー: ぼかし + マスク反転
6. 補正レイヤー: 色調補正
7. 補正レイヤー: ソフトフォーカス
8. 輝度 / カラー範囲マスク
9. 被写体選択 / クラシック領域分割マスクの検証
10. トーンカーブ
11. Look / LUT
12. Glow / Bloom
13. ビネット
14. フィルム粒子 / ノイズ追加
15. 色収差 / ハーフトーン / スクリーントーン / エッジ保持ぼかし
16. 最後段 crop preview / export crop

この順なら、今回のフィードバックにあった「背景をぼかしてキャラクターを強調する」用途に
早く到達でき、同時に v1.1.0 の基盤としてマスク強化と補正強化を自然につなげられる。

## 13. プロトタイプ実装 (本体統合前の設計経緯)

本体統合前の検証用として、以下を追加した。

| パス | 役割 |
| --- | --- |
| `crates/local-adjust-core/` | mIV 本体と試作ツールの両方から呼べる補正レイヤー合成 core |
| `tools/local_adjust_lab/` | JPEG / PNG 1 枚を D&D または CLI 指定で読み込み、補正レイヤーを試す軽量アプリ |

`local-adjust-core` の境界は次の形に固定する。

```text
RGBA image + ordered LocalAdjustmentLayer list -> same-size RGBA image
```

初期実装済み:

- 複数補正レイヤー
- マスク反転 / 拡張縮小 / フェザー / 透明度
- マスク生成元: Full / Raster / Linear Gradient / Radial Gradient / Luma Range / Color Range / Subject / Segmentation
- `local_adjust_lab` の被写体選択は、任意配置の `tools/local_adjust_lab/models/u2netp.onnx`
  を使って U²-Netp の被写体 / 背景マスクを worker thread で生成する初期実装まで接続済み。
  mIV 本体では `vendor/models/u2netp.onnx` を既存 AI モデル管理に追加し、
  `%APPDATA%/mimageviewer/models/u2netp.onnx` へ展開して CPU 強制ロードで推論する。
  新規生成 / 再生成にはモデルが必要だが、生成済みマスクは `.miv` sidecar に保存されるため、
  モデル未配置環境でも読み込み、編集、適用は継続できる。生成結果は `Subject(SubjectMask)`
  として保持し、背景選択はマスク反転で扱う。
  `SubjectMask` は現在の alpha に加えて生成直後の soft matte も保持し、切り抜き向け整形の
  `マスクを整形` チェックが ON のときだけ、しきい値 / 収縮拡張 / 境界なめらかスライダーで
  その元 matte から現在 alpha を再生成する。OFF に戻すと元 matte へ復帰する
- `local_adjust_lab` の領域分割は、色差 / 境界 / 連結領域による候補生成を worker thread で行う。
  mIV 本体にも同じクラシック分割を移植し、補正レイヤーパネルから非同期生成できる。
  生成結果は `Segmentation(RegionMask)` として保持し、生成直後は未選択にする。未選択候補は
  アニメーションする境界線だけで表示し、クリック / ドラッグで個別に選択 / 解除できる。
  被写体選択マスクがある場合は、被写体内または背景だけを領域分割できる。
  境界線などで未所属になった内部ピクセルは近い領域へ割り当て、隣接領域を複数選んだときに
  マスクの隙間が残りにくいようにする
- `local_adjust_lab` では、外部 SAM 候補マスク読み込みと SAM2 Hiera Tiny 直接実行の
  試験経路をいったん実装したが、AI イラストで期待する意味単位の領域分割にならなかったため
  削除した。失敗内容と再導入条件は [archive/ai/ai-region-segmentation-retrospective.md](archive/ai/ai-region-segmentation-retrospective.md)
  に残す
- 効果: Tone (自然な彩度・tint を含む) / Tone Curve / RGB Curve / Color Balance / Photo Filter /
  3-way Color Grading / Selective Color / Part Color / Channel Mixer / Monochrome Mixer / Color Mixer / Clarity / Highlights-Shadows /
  Texture / HighPass / FrequencySeparation / Blur / Motion Blur / Wind / SpeedLines / Tilt Shift / Lens Blur / Radial Blur / WaveDistortion / HeatHaze / PinchSpherize / Twirl / PolarCoordinates / GlassDisplacement / LensCorrection / LineExtract / ColorTrace / ArtisticMedia / BrushStroke / Cutout / ToonShade / Emboss / PixelStylize / Solarize / GlowingEdges / OilPaint / Soft Focus / Orton / Mosaic / Sharpen(radius/threshold) / SmartSharpen(edge-aware) / HSL / Dehaze / Look / 3D LUT / Posterize / RetroPalette / CRT Display / Threshold / Invert / Duotone / Equalize / Gradient Map / ColorFill / Frame / OutlineStroke / RimLight / ContactShadow / ColorOverlay / NeonGlow / DiffuseGlow / Bloom / Halation / ColorDodgeGlow / GodRays / LensFlare / Anamorphic Flare / LightLeak / BacklightHaze / CloudFog / WaterCaustics / ParticleOverlay / Aurora / Spotlight /
  Vignette / Film Grain / Chromatic Aberration / Anaglyph 3D / Defringe / Scanline Glitch / VHS / DataMosh / Pixel Sort / Old Film / Halftone / ScreenTone / ColorHalftone / CmykPlateShift / Lithograph / Engraving / NewspaperPrint / Textureizer / Cross-Star Glow /
  Edge-preserving Smooth / Median
- 3D LUT は `.cube` の `LUT_3D_SIZE` / `DOMAIN_MIN` / `DOMAIN_MAX` / `LUT_3D_INPUT_RANGE` を読み取り、RGB 3D table
  をレイヤー設定に保持する。ファイル読み込みは worker thread で行い、UI スレッドでは重い I/O
  をしない。設定保存時は LUT データも含まれるため、外部 LUT ファイルが移動しても効果は再現できるが、
  大きな LUT では sidecar が大きくなる点に注意する
- `local_adjust_lab` には自作の小さな `.cube` サンプル LUT を `tools/local_adjust_lab/sample_luts/`
  に置き、LUT 読み込みと強度調整をすぐ試せるようにする
- Selective Color は、対象色相スライダーに加えて画像上クリックのスポイトで対象色相を設定できるようにする
- 加工内容はプルダウンではなく、左パネルの現在効果表示 + `効果選択` ボタンで扱う。
  `効果選択` はグループ別のダイアログを開き、効果ボタンのホバーで説明を表示する。
  グループは効果数の増加に合わせ、色調補正 / 色変換・ルック / ぼかし・フォーカス /
  シャープ・ディテール / 変形・歪み / 表現・絵画調 / 光・雰囲気などへ細分化する。
  フィルタ数が増えても選びやすくするため、詳細方針は [local-adjust-filter-candidates.md](local-adjust-filter-candidates.md)
  の UI 方針に合わせる
- 各効果は選択直後になるべく無加工になる default とする。実用値は「プリセット」ボタンで投入し、
  個別のスライダーやプリセットで調整する。加工内容が効果なしの間はリセットを出さず、
  効果選択後だけ「リセット」で default に戻せるようにする
- Look は未選択状態を `選択してください` として持ち、強度の default は 1.0 にする。
  これにより、効果選択直後は見た目を変えず、夕焼けなどのプリセットを選んだ時点で
  すぐ効果が出るようにする
- ColorFill も未選択状態を `選択してください` として持ち、不透明度 default は 1.0 にする。
  これにより、効果選択直後は見た目を変えず、単色 / 線形 / 円形の形状を選んだ時点で
  すぐ塗りつぶし結果を確認できる
- Tone Curve はまず RGB 共通の固定 5 点カーブ + プレビューで実装し、チャンネル別カーブは後続候補。
  Dehaze は Dark Channel Prior の考え方を軽量化し、白っぽさ低減と局所コントラスト寄りの仕上げ効果として扱う。
  Cross-Star Glow は明部抽出 + 方向性の減衰ブラーで、光線本数と回転角を指定できる
  クロス/斜め X 字/6本/8本のレンズフィルター風の光条を生成する。白くなりすぎないよう
  明部しきい値は高めを基本にし、0.990 以上も微調整できるようにする
- `local_adjust_lab` 側で非同期再合成 + generation による古い結果破棄
- 最後段 crop preview / export crop を `local_adjust_lab` に追加。crop rect は source image
  coordinate で保持し、上流の補正レイヤーやマスク座標は変えず、保存時に最終結果だけを
  切り出す。試作 UI では切り取り専用パネル、crop 外を暗くする overlay、編集ハンドル、
  比率選択、数値入力を持つ
- `local_adjust_lab` の左パネルは mIV 本体の処理順検証として、消しゴム / 補正レイヤー /
  隠蔽加工 / 切り取り / 保存を切り替える。消しゴムと隠蔽加工はラボのコンパイル時間と
  検証範囲を抑えるため、実処理なしのダミーパネルに留める
- 読み込み直後は補正レイヤーを作らず、未加工状態から開始する
- レイヤー追加は効果種類を先に選ばせず、追加ダイアログのマスク種類ボタンを押した時点で
  選んだマスク種類 + `効果なし` の空レイヤーを作る。全体にかける仕上げ系フィルタを
  すぐ追加できるよう、`全体` を先頭に置く。ユーザーは範囲を作ってから加工内容を選び、
  試し替えできるようにする
- 適用後にマスクだけを差し替えたい場合は、右パネルの `マスク種類変更` からマスク種類を選ぶ。
  加工内容、効果パラメータ、マスク反転、不透明度、拡張 / フェザー、前後マスク設定は保持し、
  変更ダイアログ下部の `追加/削除マスクを保持する` が ON の場合は手動の追加 / 削除マスクも保持する
- 右パネルの `加工パラメータ` 見出し横に `コピー` / `ペースト` / `リセット` を置き、複数レイヤーへ
  同じ効果種類とパラメータを複製できるようにする。ペースト先の効果種類が変わる場合は、
  その効果の標準の前後マスク設定を適用する。同じ効果種類へのペーストでは前後マスク設定を維持する
- `全体` マスクは通常表示ではキャンバス上でベースマスクを塗りつぶし表示しない。全体に
  適用されることはレイヤー行とマスク設定で示す。`全体` では追加マスクは意味を持たないため
  追加マスクボタンを出さず、削除マスクだけを利用できるようにする。削除マスク編集中は
  全体ベースを薄く表示した上で編集対象を強調し、削除マスクが入った通常表示では
  最終マスクを表示する
- `local_adjust_lab` は上部メニューバーの `読み込み` から画像を開ける。直近 20 件の読み込み履歴を
  保存し、履歴項目を選ぶだけで再度開けるようにする
- レイヤー削除などの単発 UI 操作後も follow-up repaint を要求し、次入力を待たずに再合成する
- 線形 / 円形グラデーションは手動マスク内のオブジェクトではなく、独立した mask source として扱う。
  選択後の初回ドラッグで生成し、キャンバス上の線・ハンドルで編集できる
- スポイトは手動マスクのツールではなく、カラー範囲 mask source の対象色を画像クリックで取得する操作とする
- 手動マスクは、ブラシ、バケツ、境界筆、境界線を含むオプション、囲み、多角形、直線、縦線、横線、矩形、楕円、選択、ハンドル編集、Ctrl+Z、
  Delete による選択オブジェクト削除、矢印キー移動、`[` / `]` 回転を `local_adjust_lab` へ移植中
- 多角形は、クリックで頂点を置き、始点付近クリック、右クリック、または Enter で確定する
  ビットマップ範囲選択として、消しゴム / 隠蔽加工 / `local_adjust_lab` に実装する。
  共通化の第一段階として、本体側は
  `manual_mask_tools` の頂点追加 / 確定判定ヘルパーを消しゴム・隠蔽加工の双方から呼ぶ
- パネルは既存の消しゴム / 隠蔽加工に寄せ、描画 / 消去、ビットマップ、オブジェクトの区分で
  操作できるようにする
- `local_adjust_lab` のパネルは本体と同じく画像上の `Area + Frame::popup` として表示する。
  画像のパン / ズームを入れ、大きい画像でも実際の編集感に近い状態で手動マスクを検証する
- 表示補助のモディファイヤは本体操作に寄せる。`Ctrl` 押下中は元画像を一時表示、
  `Ctrl+Shift` 押下中は選択中レイヤーだけを除外した最終結果を一時表示、
  効果パラメータを変更したときは結果確認を優先してマスク preview を自動で OFF にし、
  `Alt` 押下中はマスク preview の表示状態を一時反転する。`Shift` 押下中はカーソル周辺のルーペを出す
- 試作段階では、セグメンテーションなど新しいマスク種類より先に、既存の消しゴム / 隠蔽加工と
  同等の手動マスク操作を完成させる。ここが共通部品化できると、後から直線囲みや境界補助を
  消しゴム / 隠蔽加工にも反映しやすい
- `*_local_adjust.png` 書き出し

起動:

```powershell
cargo run -p local_adjust_lab -- path\to\image.png
```

この段階では、既存の消しゴム / 隠蔽加工マスク DB とは接続しない。
マスクのコピーや既存機能への新マスク種類追加も行わず、補正レイヤー独立のマスクとして
操作感と効果の品質を検証する。

ただし、マスク UI の仕様は本体とずれないようにする。手動マスクは、補正レイヤー専用の
実装として閉じ込めず、消しゴム / 隠蔽加工でも置き換え可能な共通部品として育てる。
具体的には、bitmap alpha、編集可能オブジェクト、Undo snapshot、選択 / ハンドル編集の境界を
本体状態から独立させ、`local_adjust_lab` と mIV 本体の双方から同じ engine を呼べる形にする。
これにより、試作で調整した操作感を本体統合時に作り直す手戻りを避ける。
