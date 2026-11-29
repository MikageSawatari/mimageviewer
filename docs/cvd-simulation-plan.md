# 色覚の多様性の見え方シミュレーション (§1.931) — 調査と設計

- 状態: **実装済み (2026-11-29)。設計の独立レビュー R4 ACCEPT、実装の独立レビュー ACCEPT。サブ PC 確認 (§10.10) の隅の表示の重なりと Ctrl+Alt+V の貼り付けを修正し、その独立レビュー ACCEPT (§10.11)。修正後の見え方は実機で未確認**。収録は v5.10.0 の予定 (統括)。仕様は利用者の委任で決定 (§6.1)。実装の指示書は [docs/briefs/codex-cvd-sim-931-impl-brief.md](briefs/codex-cvd-sim-931-impl-brief.md)、実機確認の手順は §11。
- 担当: 設計 = ClaudeCode Opus 5.5 / high。独立レビュー = GPT-6.1 Sol / xhigh (read-only)、記録は §9。
- 要望 (利用者): 色弱の方に画像がどう見えるかをシミュレーションしたい。LUT のプリセットでも
  作れそうだが、専用のショートカットで切り替えたい需要もありそうなので、静止画の左パネルの
  フィルタ欄に設定を置くほうがよいのでは。まず他のソフトの実装を調べる。
- 用語: 本書では「1 型 (P, protan)」「2 型 (D, deutan)」「3 型 (T, tritan)」「1 色覚
  (全色盲、achromatopsia)」を使う。「2 色覚」は該当する錐体が働かない状態、「異常 3 色覚」は
  錐体の感度がずれている状態で、程度 (重さ) がある。公開文書の言い回しは §8 で別に決める。

## 1. 結論の要約

- **推奨は案 B3**: 静止画の左パネルのフィルタ欄に「色覚シミュレーション」の設定 (型と程度) を置き、
  専用の `KeyAction` で ON/OFF する。**表示だけの校正**とし、画像の補正 (`AdjustParams`) には入れない。
  かける場所は、補正パイプラインではなく**画面へ出す直前の最後の pass**。描画器は 3 つあり
  (eframe の窓の描画、native 動画の overlay の egui、native 動画の映像)、それぞれの最後で 1 回だけかける
  (§5.4)。動画の映像はリサンプルの後にかける。
- 理由: 校正は「最終的に見えるもの」に対してかけるもので、補正のあとに来る。窓の最後でかければ、
  一覧・サムネイル・全画面・見開き・連結・ZIP/PDF・比較・360°・3D 写真のどの表示でも同じ 1 か所で効き、
  キャッシュ・世代・先読み・保存とまったく関わらない。状態は「アプリ全体で 1 つ」だけになる。
- 案 A (LUT のプリセットとして登録) は実装が最も小さく、書き出し・コピー・動画・Remote にも
  自然に乗るが、**ページの補正として保存される**ため、切り替えのたびに補正 DB・サイドカー・
  補バッジが動き、利用者の Creative LUT と枠を取り合い、ページを移ると外れる。
  「ショートカットで見え方を確かめる」用途には合わない。シミュレーション結果を**画像として保存したい**
  需要があるなら、案 A を案 B3 と別に小さく足せる (§6 の判断 2)。
- 変換は、1 型・2 型を **Machado 2009** (程度 0〜100% を 10% 刻みの表の補間)、3 型を
  **Brettel 1997** (程度は原色との線形補間)、1 色覚を線形光の輝度にする。すべて**線形 RGB** で計算する。
  詳細は §3。
- 調べた製品の多く (Photoshop・GIMP・Chrome・Firefox) も表示だけの校正で、ショートカットは
  「校正の ON/OFF」1 つ、比較は別の表示を並べる形だった。程度を連続して変えられる製品は見つからなかった (§2)。

## 2. 他のソフトの実装 (調査結果)

調査の詳細と出典は §2.2 以降。表の「表示」は表示だけの校正 (画素は変えない)、「補正」は
画像の画素を変えて保存・書き出しの対象になるもの。

調査は 2026-11-28 に Web と公開ソースを読んで行った (ClaudeCode の調査用サブエージェント)。
**対象のソフトは 1 つも起動していない**ので、実行時の見え方は誰も確認していない。
「[ソース]」はソースコードを読んで確かめたもの、「[文書]」は公式の文書、「[DL]」は DaltonLens の
第三者解析、「推定」「未確認」はそのとおり。

### 2.1 一覧

| 製品 | 変換モデル | 線形 RGB | 程度の調整 | 切り替えの場所 | ショートカット | 比較表示 | 型 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Photoshop | 非公開 (CUD と共同開発と報道)。未確認 | 未確認 | なし | **表示** (校正設定 = soft proof) | 校正の ON/OFF は Ctrl+Y。型の切り替えキーは無い | 新規ウィンドウを並べる (公式手順) | P・D の 2 色覚のみ |
| Illustrator | 同上 | 未確認 | なし | **表示** (校正設定) | 既定なし (推定) | 新規ウィンドウを並べる | P・D のみ |
| GIMP | Brettel 1997 (Vischeck の実装) [ソース] | あり (線形 float バッファ) [ソース] | なし | **表示** (Display Filters、1 つの表示だけ) | 既定なし (未確認) | 別の表示を開けば並べられる (推定) | P・D・T の 2 色覚 |
| Krita | 組み込みは見つからず。同梱の G'MIC-Qt の Color Blindness (Viénot 1999 を sRGB 用に直した行列) | G'MIC はあり [ソース] | 2 色覚と異常 3 色覚 (固定 0.6) を選ぶだけ | G'MIC は**補正** | なし | G'MIC のプレビュー (推定) | G'MIC の 8 種 |
| Chrome DevTools | Machado 2009 の程度 1.0 (小数 3 桁) [ソース]。1 色覚は Rec.709 輝度 | SVG filter の既定 (linearRGB) のまま → あり (推定) | なし | **表示** (ページ全体に CSS filter) | 既定なし (未確認) | なし | P・D・T の 2 色覚、1 色覚 (ほかにぼやけ等) |
| Firefox (アクセシビリティ検査) | Machado 2009 の程度 1.0 (小数 6 桁) [ソース]。1 色覚は Rec.601 | 未確認 | なし | **表示** (タブの描画にカラー行列) | なし | なし | P・D・T の 2 色覚、1 色覚 |
| Windows 11 カラーフィルター | **シミュレーションではない** (見分けやすくする補助) | 未確認 | 強さのスライダーは試験版で報道 (未確認) | 画面全体の表示 | Win+Ctrl+C (設定で有効にしたときだけ) | なし | 補助用の赤緑・青黄・グレースケール等 |
| Sim Daltonism (macOS) | HCIRN (Wickline の方式)。1 色覚・青錐体 1 色覚は独自の近似 [ソース] | 推定であり | なし (異常 3 色覚は内部の 0.66 に固定) | **表示** (画面上の浮動ウィンドウ) | 未確認 | 窓の内と外で比較 | P・D・T の 2 色覚と異常 3 色覚、1 色覚、青錐体 1 色覚 |
| Color Oracle | P・D は Viénot 1999、T は Brettel 1997 (GIMP 由来のコード) [ソース] | あり (ガンマ 2.2 の近似) | なし | 画面全体に一時的に (キーかクリックで消える) | Mac 版は F5・F6 が既定で変更可。Windows 版は記載なし | なし | P・D・T の 2 色覚、グレースケール |
| ImageJ / Fiji「Dichromacy」 | Brettel 1997 (Vischeck の実装) [ソース] | 一部 (ガンマ 2.0 の近似) | なし | **補正** (新しいウィンドウか上書き) | 未確認 | 新しいウィンドウに出せば並べられる | P・D・T の 2 色覚 |
| ImageJ / Fiji「Simulate Color Blindness」 | 6×6×6 の参照表の補間 [ソース] | なし | なし | **補正** (上書き) | 未確認 | なし | 9 モード (異常 3 色覚・1 色覚を含む) |
| Inkscape | 簡易な ColorMatrix (検証の弱い行列) [ソース] | なし (sRGB を指定) | なし | 図形に SVG フィルターを付ける (文書が変わる) | なし | なし | 2 色覚・異常 3 色覚・1 色覚 |
| Android 開発者オプション | SurfaceFlinger の Daltonizer。1 平面への射影 (Viénot 型) [ソース] | 線形の入力を前提 (合成側は未確認) | なし (名前は「〜色弱」でも中身は 2 色覚) | 画面全体の表示 | なし | なし | 1 型・2 型・3 型、1 色覚 (Rec.709) |
| Affinity Photo / Figma | 組み込みは見つからず (Figma はプラグイン) | - | - | - | - | - | - |

主な出典:

- Photoshop / Illustrator: Adobe の CS4 マニュアル (校正設定の Color Blindness の節) https://www.manualsdir.com/manuals/753856/adobe-indesign-cs4.html?page=479
- GIMP: https://gitlab.gnome.org/GNOME/gimp/-/raw/master/modules/display-filter-color-blind.c 、https://docs.gimp.org/2.10/en/gimp-display-filter-dialog.html
- G'MIC: https://www.gmic.eu/reference/colorblind.html 、https://raw.githubusercontent.com/GreycLab/gmic/master/src/gmic_stdlib.gmic
- Chrome: https://chromium.googlesource.com/chromium/src/+/main/third_party/blink/renderer/core/css/vision_deficiency.cc 、https://developer.chrome.com/blog/cvd
- Firefox: https://hg-edge.mozilla.org/mozilla-central/raw-file/tip/devtools/server/actors/accessibility/constants.js 、https://firefox-source-docs.mozilla.org/devtools-user/accessibility_inspector/simulation/index.html
- Windows 11: https://pureinfotech.com/enable-color-filters-windows-11/ (第三者の解説。Microsoft の公式ページは読めなかった)
- Sim Daltonism: https://github.com/michelf/sim-daltonism
- Color Oracle: https://github.com/nvkelso/color-oracle-java 、https://colororacle.org/manualmac.html
- ImageJ / Fiji: https://github.com/fiji/Dichromacy
- Inkscape: https://gitlab.com/inkscape/inkscape/-/raw/master/src/extension/internal/filter/color.h
- Android: https://android.googlesource.com/platform/frameworks/native/+/refs/heads/main/services/surfaceflinger/Effects/Daltonizer.cpp
- 解析と実装比較: https://daltonlens.org/understanding-cvd-simulation/ 、https://daltonlens.org/opensource-cvd-simulation/

### 2.2 調査から分かったこと

- **画像を見る・作る道具の多く (Photoshop・Illustrator・GIMP・Chrome・Firefox) は、表示だけの校正**にしている。
  画素を変えるのは ImageJ / Fiji と G'MIC・Inkscape のフィルターで、こちらは「結果の画像を作る」道具。
- **程度を利用者が連続して変えられる製品は見つからなかった**。異常 3 色覚を扱うものも、程度は固定
  (Sim Daltonism 0.66、G'MIC 0.6)。Machado 2009 の表は 0〜1 の程度を持つが、Chrome・Firefox は 1.0 だけを使う。
  mIV で程度を出せば、調べた中では珍しい。
- **ショートカットは「校正の ON/OFF」1 つ**が多い (Photoshop の Ctrl+Y、Color Oracle の F5)。型ごとのキーは無い。
- **並べての比較は、どれも「別のウィンドウ (表示) を開いて並べる」**で、専用の分割表示は無い。
  Sim Daltonism だけは浮動ウィンドウの内と外で見比べられる。
- **Windows・iOS・macOS の標準の色フィルターはシミュレーションではなく補助**。案 C (外部ツール) の候補は
  Color Oracle (MIT、Java、程度なし) くらいになる。
- 線形化を省く古い実装 (Inkscape・Fiji の参照表・HCIRN 系) は色が暗く出すぎる [DL]。

## 3. 変換モデルの比較 (技術的な知見)

### 3.1 処理の流れ

1. sRGB を線形 RGB へ復号する (正式な区分関数)。
2. 線形 RGB → LMS (錐体の応答) → 欠けた錐体の方向へ射影 → 線形 RGB。全体は 3×3 行列にまとめられる。
3. 程度を付けるなら、線形 RGB 上で原色と混ぜる、またはモデル自身の程度の表を使う。
4. 0〜1 に切り詰めて sRGB へ符号化する。

### 3.2 モデル

| モデル | 内容 | 向き不向き [DL] |
| --- | --- | --- |
| Brettel 1997 | LMS 上で、白黒の軸で接する 2 枚の半平面へ射影する。P・D は 475 nm と 575 nm、T は 485 nm と 660 nm を通る。どちらの半平面かは分離平面との内積の符号で選ぶ | **3 型で唯一有効**。P・D も良い |
| Viénot 1999 | P・D を 1 枚の平面に簡略化し、線形 RGB 上の 3×3 行列 1 つにした | P・D の 2 色覚で正確。3 型には不正確 |
| Machado 2009 | 錐体の感度の山の波長をずらす生理モデル。程度 0.0〜1.0 を 0.1 刻みにした 3×3 行列の表 (論文の Table 1) を公開 | **異常 3 色覚に最適**。2 色覚 (1.0) は他より検証が弱い。3 型の表は「うまく働かない」 |
| HCIRN (Wickline) | CIE uv 上の混同点を使う方法 | 検証が弱く、コードに**非商用の条件**がある。使わない |
| 簡易 ColorMatrix | 試験色 3 つから作った行列 | 使うべきでない |

DaltonLens (libDaltonLens / DaltonLens-Python) の推奨: 3 型は Brettel 1997、P・D の 2 色覚は Viénot 1999、
P・D の異常 3 色覚は Machado 2009。Brettel・Viénot の程度は線形 RGB 上で原色と線形補間する。

### 3.3 mIV で使う組み合わせ (案)

| 型 | 使うもの | 程度 |
| --- | --- | --- |
| 1 型・2 型 | **Machado 2009** | 0.1 刻みの表の隣り合う 2 行列を線形補間 (DaltonLens-Python と同じ)。100% も Machado の 1.0 (Chrome・Firefox と同じ) |
| 3 型 | **Brettel 1997** (2 行列 + 分離平面の法線、線形 RGB へ前計算した値) | 線形 RGB 上で原色と線形補間 |
| 1 色覚 | 線形 RGB の BT.709 輝度 (0.2126 / 0.7152 / 0.0722) | なし (全か無か) |

- P・D の 100% を Viénot に替えると、90% (Machado) から 100% (Viénot) で見え方が飛ぶ。調べた範囲の
  Chrome・Firefox も 1.0 に Machado を使っているので、程度の連続性を優先して Machado に統一する。
- シェーダは「2 つの行列と 1 つの法線」を uniform で受け、`dot(rgb, n) >= 0` で行列を選ぶ。P・D・1 色覚は
  2 つの行列を同じにし、法線をゼロにする。型による分岐はシェーダに持たない。
- 3 型の途中の程度 (原色との線形補間) と 1 色覚 (輝度だけ) は、生理モデルではなく近似。UI とマニュアルでは
  「目安」と書く (§8)。
- 青錐体 1 色覚は定まった生理モデルが無いので入れない。
- 判断 6 は、3 型を Brettel にするこの案でよいか (Machado の 3 型の表は DaltonLens が不正確と注記している)。

### 3.4 数値の出所とライセンス

- Machado 2009 の表: **DaltonLens-Python の `daltonlens/simulate.py` (MIT) の固定した commit から採取**し、
  MIT の表記と論文の引用 (Machado, Oliveira, Fernandes 2009, IEEE TVCG) を第三者表記とソースのコメントに残す
  (R1 レビュー: 「他製品も使っている」は採取元の利用条件の代わりにならない)。元は論文の公開ページ
  (https://www.inf.ufrgs.br/~oliveira/pubs_files/CVD_Simulation/CVD_Simulation.html) の Table 1 で、
  ページ自体にはライセンスの記載が無い。採取した commit の hash は実装時に本書へ書く。
- Brettel 1997 の 3 型の前計算値: libDaltonLens (https://github.com/DaltonLens/libDaltonLens、Public domain / Unlicense)。
  導出は DaltonLens-Python (MIT) でも確かめられる。採取した commit の hash を本書へ書き、Unlicense の旨を
  第三者表記に残す。
- **GPL のコード (GIMP・Fiji) と HCIRN のコードは写さない**。数値と方式は上の 2 つから取る。
- 程度 1.0 の値 (確認用。全表は上の出典):

```
Machado 2009 1 型 (1.0)          Machado 2009 2 型 (1.0)
 0.152286  1.052583 -0.204868     0.367322  0.860646 -0.227968
 0.114503  0.786281  0.099216     0.280085  0.672501  0.047413
-0.003882 -0.048116  1.051998    -0.011820  0.042940  0.968881

Brettel 1997 3 型 (libDaltonLens、線形 RGB)
 行列 1                          行列 2                          分離平面の法線
 1.01277  0.13548 -0.14826       0.93678  0.18979 -0.12657       0.03901 -0.02788 -0.01113
-0.01243  0.86812  0.14431       0.06154  0.81526  0.12320
 0.07589  0.80500  0.11911      -0.37562  1.12767  0.24796
```

## 4. mIV の現状 (コードと設計書から)

### 4.1 画像の補正パイプライン

[display-pipeline.md §3.0](display-pipeline.md) の順で、ページごとの `AdjustParams` から最終表示を作る:

```
raw → 消しゴム → 補正レイヤー → 隠蔽加工 → (edit_result_cache)
    → 色調補正 → final AI → スマートシャープ → カラー化 → Creative LUT → ポストフィルタ
    → (final_composite_cache) → 最終 paint (GPU Lanczos3 / NIS / Anime4K / pixel-AA)
```

- `AdjustParams` は「この画像の個別設定 > その場所の標準」の 2 段で解決し、`adjustment.db` /
  `settings.json` / サイドカーに保存する ([preset-and-adjustment.md §1](preset-and-adjustment.md))。
- Creative LUT は `AdjustParams::creative_lut` (LUT の ID と適用量) で選ぶ。組み込み 5 種は
  `BuiltinCreativeLut` (`src/creative_lut.rs`) がアプリ内で 17³ の表を生成し、静止画の CPU 経路と
  動画の D3D11 経路 (`src/video/native_presenter/grade_pipeline.rs`) が同じ表を使う。
  Remote も Creative LUT を適用する (`src/remote_ipc/container.rs` の `RemoteCreativeLutCache`)。
  サムネイルには反映しない。
- 製本・Ctrl+E・外部ツールは表示 cache を使わず、`CompositeSource` から同じ順で合成し直す
  ([display-pipeline.md §3.0](display-pipeline.md) 末尾)。`AdjustParams` に入る項目はここにも入る。
- 消しゴム・隠蔽・分析中は `post_filter_bypassed` でカラー化・Creative LUT・ポストフィルタを外す
  ([preset-and-adjustment.md §2.4](preset-and-adjustment.md))。

### 4.2 表示だけの全体設定の前例

- **縮小時のなめらかさ** (`Settings::downscale_smoothing_percent`): 補正パネルのフィルタ欄に置いた
  **全表示共通**の設定で、ページの補正ではない。最終 paint の GPU 段だけに効き、補正・AI・
  サムネイルの cache を作り直さない。環境設定の OK で巻き戻らないよう live 値を引き継ぐ
  (`src/settings.rs` の該当行)。設定の持ち運び表 (`src/settings_transfer.rs`) では
  「環境設定外で管理する表示状態」として対象外にしている。
- **元画像プレビュー** (`FsOriginalPreviewHold`、既定は右 Ctrl): 押している間だけ表示の選択を
  raw に切り替える描画の override で、DB も cache も触らない。

### 4.3 描画の土台

- 窓ごとの描画は `vendor/egui-wgpu` (mIV が手を入れた vendor 版) の
  `paint_and_update_textures_impl` (`vendor/egui-wgpu/src/winit.rs`) が surface へ描く。
- 同じ関数に、スクリーンショットのときだけ**別のテクスチャへ描いてから surface へ写す**経路
  (`CaptureState` と `texture_copy.wgsl` の全画面三角形の blit) が既にある。案 B3 はこの形を使う。
- framebuffer の形式は `Rgba8Unorm` / `Bgra8Unorm` (非 sRGB) を優先する
  (`preferred_framebuffer_format`)。egui は sRGB で符号化した値をそのまま書くので、
  写すときに sRGB → 線形 → 行列 → sRGB と戻せば線形 RGB で計算できる。
- 動画の全画面は D3D11 の native presenter が別の surface (DirectComposition) に描くので、
  egui の窓の描画には含まれない。色の段 `VideoGradePipeline` は初期化時に作られ、補正が有効なときに
  通る全画面 pass で、色調と Creative LUT をかける。その後にパノラマ / リサンプルが続く。
- 動画の HUD・タイル一覧・移動中のプレビューは、presenter が自分の egui の `Renderer::render` を直接呼んで
  描く (`render_core.rs`)。eframe の `Painter` は通らない。
- (R1 レビューで訂正: 初版は「mIV の egui の窓はすべて `Painter` を通る」「grade は補正時だけ作られる」と
  書いていたが、どちらも誤りだった。)

### 4.4 キー操作

- `KeyAction` (`src/keymap.rs`) には `Global` / `Grid` / `FsCommon` / `FsImage` / `FsVideo` などの
  文脈がある。ポストフィルタは `FsPostFilter*` (ページの補正を書き換える)、比較は
  `FsCompareToggle` / `FsCompareWipe` / `FsCompareDiff` (ピン画像との比較)。
- native 動画の全画面では、App 側の操作は presenter から転送したものだけが届く
  ([keymap-spec.md](keymap-spec.md) の `FsToggleMetadata` の行)。

## 5. 置き場所の比較

### 5.1 比べた案

| 案 | 内容 |
| --- | --- |
| **A** | Creative LUT の組み込みプリセットに「色覚 1 型」などを足すだけ。選び方・保存・適用は既存の LUT と同じ (ページの補正) |
| **B1** | フィルタ欄に専用設定 + `KeyAction`。final composite の最後 (ポストフィルタの後) に CPU で 1 段足し、cache key に含める |
| **B2** | 同上。最終 paint の GPU 段 (`FullscreenPaintResource`) で色を変える |
| **B3** | 同上。窓の描画の最後 (vendor egui-wgpu) で窓全体に 1 pass。動画は native presenter の色の段の最後 |
| **C** | mIV では作らず、画面全体にかける外部ツール (Color Oracle など) を案内する |

状態の組み合わせを減らす観点 (CLAUDE.md「設計の簡素化」) では、B3 が最も少ない。シミュレーションは
「どう見えるか」を一時的に確かめる操作なので、保存しない・ページごとにしない・窓ごとにしない、を先に決めた。

### 5.2 観点ごとの比較

| 観点 | A: LUT プリセット | B1: final の最後 (CPU) | B2: 最終 paint (GPU) | **B3: 窓の最後 (GPU)** |
| --- | --- | --- | --- | --- |
| 一時的か保存か | ページの補正として保存 (`adjustment.db`・サイドカー・補バッジ)。全ページに効かせるには「標準」を書き換える | 表示だけ (設定は全体で 1 つ) | 表示だけ | 表示だけ |
| 書き出し・コピー・Ctrl+E・キャプチャ | 静止画は入る (補正と同じ合成順)。動画のキャプチャはファイルからフレームを取って保存するので、動画の LUT は入らない | 表示 cache を使うキャプチャには入り得る。Ctrl+E には入らない。経路ごとに外す判断が要る | 入らない | 入らない (窓の描画にしか無い) |
| サムネイル・一覧 | 入らない (LUT はサムネイル対象外) | 入らない | 入らない | **入る** (窓全体) |
| 全画面の静止画・見開き・連結 | 入る | 入る | paint の入口ごとに対応 (単頁・見開き・連結・遷移・holdover・detached snapshot・backstop) | 入る (1 か所) |
| 比較 (ピン・ワイプ・差分)・360°・3D 写真・魚眼 | 比較の両側は各ページの補正次第。360° settle 等は既存の規則 | final を使う経路だけ | callback 所有の経路 (比較・パノラマ) は別対応 | 入る |
| ZIP/PDF | 通常のページと同じ | 同じ | 同じ | 区別なし |
| 動画 | 動画の補正にも LUT がある (`video_adjustments`) ので選べる。ただし静止画とは別の設定 | 別途 | 別途 | native presenter の最後の pass と、presenter の overlay (タイル・プレビュー) に同じ変換 (§5.4) |
| 補正パイプラインの位置 | カラー化の後・ポストフィルタの前 (LUT の位置)。**ポストフィルタより前**になる | 最後 | 最後 | 最後 (UI も含めて最後) |
| GPU シェーダか | 静止画は CPU (17³ 表)、動画は GPU | CPU。切り替えのたびに final composite を作り直し、カラー化等の重い段も走る | GPU | GPU (全画面 1 pass、ON の間だけ) |
| cache・世代・先読み | LUT の既存の扱いに乗る | `FinalCompositeKey` に入れる。切り替えで先読み済みの完成画像がすべて外れ、holdover・nav lock と組み合わさる | 既存の shader に組み込むなら resampler cache の key に入れる。出力の後に別 pass でかけるなら不要 | **関わらない** |
| 消しゴム・隠蔽・分析中 | `post_filter_bypassed` で外れる | バイパスとの組み合わせを決める必要 | 同左 | 編集中も効く (編集の見やすさより「見え方の確認」を優先。必要なら OFF にする) |
| 複数ウィンドウ・F12 | ページごと | context ごとの cache | context ごと | 全窓で同じ 1 つの状態 (窓ごとの状態は持たない) |
| Remote | Remote も Creative LUT を適用するので、そのページは Remote でも変わる | 入らない | 入らない | 入らない (PC の窓だけ) |
| MCP | 補正の一部として扱われる | 設定を足すなら持ち運び表に分類 | 同左 | 同左 (対象外に分類、§5.6) |
| 精度 | 17³ の表の補間。適用量は sRGB 上の線形混合で、程度の近似になる | 正確 | 正確 | 正確 |
| 規模 | 小 (組み込み LUT の追加 + テスト) | 中〜大 (cache 規則の追加) | 大 (paint 入口の数。等倍表示は元テクスチャを直接描くので新しい pass が要る) | 中 (描画器 3 つの最後の pass + UI + KeyAction)。vendor を変えるので全件テストの対象 |

### 5.3 推奨: 案 B3

**表示だけの校正**として、窓の描画の最後にかける。

1. **状態**: アプリ全体で 1 つ。
   - 型: オフ / 1 型 / 2 型 / 3 型 / 1 色覚。程度: 10〜100% (10% 刻み、1 色覚では使わない)。
   - 型と程度は `Settings` に保存する (次に ON にしたときに同じ設定で始まる)。
   - **ON/OFF は保存しない**。起動時は必ずオフ。色がおかしいと思ったら実は ON だった、を避ける。
   - ON の間は窓の隅に小さな表示 (例: 「色覚シミュレーション: 2 型 100%」) を常に出す。
     利用者が補正の結果と取り違えないため。本体の egui の窓は App が描き、native 動画の全画面は
     presenter の overlay が描く。動画の HUD を隠しているとき・タイル表示のときも出す。
     この表示自体もシミュレーションの対象になるが問題ない。
2. **操作**:
   - 静止画の左パネル (画像補正パネル) のフィルタ欄に「色覚シミュレーション (表示のみ)」の欄を置く。
     「縮小時のなめらかさ」と同じ全体設定の扱いで、ページの補正ではないことを欄の中に書く
     (「保存・書き出し・コピーには含まれません」)。
   - `KeyAction` を足す: `ViewCvdSimToggle` (ON/OFF、最後に選んだ型で)、`ViewCvdSimCycle`
     (オフ → 1 型 → 2 型 → 3 型 → 1 色覚 → オフ)、型ごとの直接指定 (既定キーなし)。受け付ける画面と
     native 動画からの転送は §5.4.6。既定キーは実装時に既存の既定と競合しないものを検査して決め、
     利用者に確認する。
   - 動画の左パネルにも同じ欄を出すかは判断 3。
3. **比較**: 第 1 段はトグルキーで切り替えて見比べる (Chrome・Photoshop と同じく、並べて表示はしない)。
   並べて表示 (窓の左右で切り替える等) は需要が出てから。既存の比較 (ピン・ワイプ・差分) とは独立で、
   比較の両側に同じシミュレーションがかかる。
4. **かける場所**: §5.4。
5. **保存・書き出し**: 入らない。キャプチャ・Ctrl+E・コピー・製本・Remote・サムネイルの保存物は
   変わらない (窓の描画にしか無いため、外す処理も不要)。

### 5.4 描画の変更 (案 B3 の中身、R2 でレビュー指摘を反映)

**適用の規則は 1 つ: 「mIV が描く surface は、OS の合成へ渡す直前に 1 回だけ変換する」**。描画器は次の 3 つで、
どれも最後の pass にだけ変換を入れる (§4.3 の描画器の棚卸しは R1 レビューで訂正した)。

- **surface ごとの変換は近似**である (R2 レビュー)。native 動画では、映像・背景色・透過の overlay が別々の
  surface で、変換の後に DirectComposition が合成する。変換は非線形なので、`F(合成(A, B))` と
  `合成(F(A), F(B))` は、半透明の部分 (HUD の半透明の背景が映像に重なる所など) で一致しない。
  不透明な所と完全に透明な所では一致する。本体の透過の窓がデスクトップに重なる所も同じ。
  合成後の画素を変換する厳密な方式は、DirectComposition の合成結果を mIV が読めないため採らず、
  近似で割り切る (判断 7)。

| 描画器 | 何を描くか | 変換を入れる場所 |
| --- | --- | --- |
| (1) eframe の `Painter` (`vendor/egui-wgpu/src/winit.rs` の `paint_and_update_textures_impl`) | 本体の窓、F12 の別ウィンドウ、全画面の静止画・音楽・ページ一覧などの egui の viewport すべて | 中間テクスチャへ描いてから surface へ写す pass |
| (2) native 動画の overlay の egui (`render_core.rs` が `Renderer::render` を直接呼ぶ) | 動画の HUD、**動画のタイル一覧、移動中の画像のプレビュー、シークの画像** | (1) と同じ変換 pass を、overlay の描画先へ写すときに使う |
| (3) native 動画の映像と背景色 (D3D11) | 動画のフレームと、映像の外の背景色の surface | 映像は **mIV 側の最後の描画の後** (grade → パノラマ / リサンプルの後) の 1 pass。V1〜V3 では DComp の拡縮の前になる (§5.4.3)。背景色は塗るときに変換する |

- (1) と (2) の変換 pass は `vendor/egui-wgpu` に 1 つの関数として置き、両方から呼ぶ (同じ WGSL)。
  (3) は同じ式の HLSL。CPU の参照関数 (§7 段 1) と 3 つの結果を一致させる。
- HUD の部品 (ボタン・文字) も含めて全部変換する。画像だけを選んで除外する規則は作らない
  (除外を作ると、タイルやプレビューのような画像まで漏れる)。

#### 5.4.1 状態の受け渡し (R3 で native 動画の配送の表を足した)

- **持ち主は App の 1 か所** (`CvdSimState`: 型・程度・ON/OFF)。変換の snapshot
  (2 行列 + 法線、OFF なら無し) は状態から作る値で、別に保存しない。
- (1) へは `egui::Context` の data (`presented_pass` が使っているのと同じ仕組み) に snapshot を置き、
  `Painter` が paint のたびに読む。eframe の公開 API は増やさない。
- 状態が変わったら、**全 viewport に再描画を要求**する (休止中の別ウィンドウも含む。eframe が渡す viewport の
  一覧から、Context のロックの外で `request_repaint_of`)。
- 画像の cache・世代・保存には何も渡さない (変換は描画器の中だけ)。

native 動画 (2)(3) への配送 (`SetVideoGrade` とは別の命令 `SetDisplayColorTransform`、R2 レビュー):

| 項目 | 今 (根拠) | CVD の扱い |
| --- | --- | --- |
| 送り元 | grade は `sync_native_video_grade` (`src/app/native_video.rs`) が前面の context の `fullscreen_idx` のプレイヤー 1 つにだけ送る。背景色は `poll_video` (`src/app.rs`) の `fs_cache` の全プレイヤーのループで毎回送り、送る側で重複を除く | **背景色と同じ形**: `poll_video` のループで全プレイヤーへ毎回渡し、プレイヤー側の atomic で重複を除いてから命令を出す |
| すべての output | `poll_video` は context ごとに呼ばれる (本体・別ウィンドウ・休止中の live context) | 上のループに足せば、全 context の全プレイヤーへ届く。別の列挙は作らない |
| プレイヤー → 出力の thread | `set_video_grade` が `command_tx.send` と `post_wake`。背景色は atomic で重複を除く。命令の latest-slot の割り当ては網羅の match (`NATIVE_COMMAND_LATEST_SLOTS = 35`) | 新しい latest-slot を足す (定数を 36 に)。送り方は背景色と同じ |
| 出力の thread の処理 | `SetVideoGrade` は描画の結果が変わると拡縮の準備を失効させる | 新しい arm は**拡縮の準備を失効させない**。presenter に snapshot を渡し、overlay を dirty にする |
| 停止中の再提示 | 背景色の arm は、変化があり (`changed`) 表示中 (Visible) なら可視のフレームを再提示する。desired の拡縮の有無は見ない (desired の条件があるのは grade の arm) | **背景色の arm と同じ形**: 変化があり表示中なら可視のフレームを再提示し、背景も塗り直す。desired の処理は既存のループに任せ、準備の状態を失効させない。Empty / Hidden では再提示しない (今と同じ) |
| overlay の停止中の描き直し | `overlay.dirty = true` で、メインループが `overlay_needs_render()` → `render_if_dirty` を呼ぶ | snapshot の変更で dirty にする (overlay のテクスチャは作り直さない。変換は描画の最後なので) |
| 新しい output の初期値 | `native_video_presenter_config` の `video_grade` が config に入り、作成時と placement の切り替えで presenter を作り直すときに適用される | config に snapshot の欄を足し、作成時と作り直しの両方で適用する |
| キー | presenter が `native_video_shortcut_action` の対象のキーを App へ転送し、App の `resolve_native_video_key_action` / `dispatch_native_video_key_event` が明示の arm で処理する (無ければ `NoMatch`) | 新しい操作を `native_video_shortcut_action` の明示の一覧に足し、resolve と dispatch の両方に arm を足す (§5.4.6) |

#### 5.4.2 (1)(2) の変換 pass

- ON の viewport は、egui を surface ではなく**同じ寸法・同じ形式の中間テクスチャ**へ描き、
  全画面三角形の pass で surface へ写しながら変換する。OFF なら今と同じく surface へ直接描く。
- **形式**: framebuffer の形式は非 sRGB (`Rgba8Unorm` / `Bgra8Unorm`) が優先だが、候補が無ければ
  先頭の形式 (sRGB 形式もあり得る) になる (`vendor/egui-wgpu/src/lib.rs` の `preferred_framebuffer_format`)。
  メモリ上の値はどちらでも sRGB で符号化された値なので、
  - 中間テクスチャは**非 sRGB の view** で読み (sRGB 形式なら `view_formats` で非 sRGB の view を許可する)、
    復号は shader で行う。
  - 書き出し先が sRGB 形式なら線形のまま書いて符号化は GPU に任せ、非 sRGB 形式なら shader で符号化する。
  - 受け入れ条件: 両方の形式で、同じ入力色が同じ出力の値になる。
- **alpha と出力の式** (R2 レビューで式を確定): 透過の窓が実在する (`src/ui_fullscreen.rs` の
  `with_transparent(true)` の viewport)。egui の framebuffer は符号化された値で premultiply した値を持つ。
  復号を `D`、符号化を `E`、変換を `F`、読んだ premultiplied の RGB を `p`、alpha を `a` とすると、
  - `a > 0`: 変換後の格納値 `p' = a × E(F(D(p / a)))`
  - `a = 0`: egui は alpha 0 で RGB が 0 でない画素を**加算の色**として使う (`vendor/egui/src/painter.rs`)。
    消さずに `p' = E(F(D(p)))` とする (加算する光の色として変換する)。
  - 出力: 非 sRGB の target なら `p'` をそのまま書く。sRGB の target なら `D(p')` を書き、符号化は GPU に任せる。
  - alpha はそのまま書く。
  - 不透明・半透明・alpha 0 で RGB あり・完全透明を、両形式で検証する。
- **capture との順序**: スクリーンショット (`CaptureState`、製品では使わずテストのスクリプト用) は
  中間テクスチャを使う形にそろえ、「egui を 1 回描く → **変換前**を readback → surface へ変換付き
  (OFF なら通常の) blit」とする。capture だけのフレームでは `presented_pass` を進めない (今と同じ)。
  readback は今 `Rgba8Unorm` / `Bgra8Unorm` 以外を拒否する (`vendor/egui-wgpu/src/capture.rs`) ので、
  sRGB の 2 形式もチャンネルの順の判定に足し、メモリ上の符号化済みの値をそのまま読む。
- mIV は MSAA を使っていない (`NativeOptions` の `multisampling` は既定の 0)。将来使う場合は resolve 先を中間テクスチャにする。
- **中間テクスチャの寿命**: viewport ごとに持つ。寸法の変更で作り直す。OFF にした時、viewport を
  削除した時、surface を作り直した時、既存の GC で viewport が消えた時に解放する。
- 作れなかったときは、既定の割り切り (ログ + 通知) でシミュレーションをオフに戻す。

#### 5.4.3 (2)(3) native 動画の出力経路 (R3 で棚卸しを足した)

棚卸しは ClaudeCode の調査用サブエージェントがコードを読んで作り、主な行を ClaudeCode が確かめた
(`copy_frame_into_backbuffer` の位置、swap chain の形式、背景色の早期 return、命令の latest-slot の数)。

- 動画の swap chain はすべて `DXGI_FORMAT_B8G8R8A8_UNORM` (非 sRGB、10 bit・FP16・HDR の swap chain は無い)。
  back buffer の usage は `DXGI_USAGE_RENDER_TARGET_OUTPUT` だけで、読み出せない。
- 映像の swap chain は `DXGI_ALPHA_MODE_IGNORE` なので、変換は不透明 RGB として扱い、alpha での割り戻し・掛け戻しはせず出力 alpha を 1 にする (egui overlay / Painter の premultiplied 式とは別)。
- 映像の back buffer へ書く処理は、すべて `copy_frame_into_backbuffer` (`render_core.rs`) に集まっている。
  `present()` の呼び出し (再生・停止中の再提示・寸法変更の後・表示の再開・grade / ズーム / パノラマ / 背景色の変更) も
  すべてここを通る。

| 経路 | 映像の元 | 拡縮 | back buffer の解像度 | back buffer へ書く最後の処理 (今) |
| --- | --- | --- | --- | --- |
| V1 拡縮を DComp に任せる + CPU + grade なし | CPU の RGBA | DComp の変換 | 元の解像度 | `UpdateSubresource` |
| V2 同 + GPU + grade なし | HW デコードの共有テクスチャ (BGRA8 に正規化済み) | DComp の変換 | 元の解像度 | `CopySubresourceRegion` |
| V3 同 + grade あり | CPU / GPU | DComp の変換 | 元の解像度 | `grade_pipeline.draw` (back buffer の RTV へ) |
| V4 表示解像度 (Lanczos3 / NIS / Nearest / Anime4K、ズーム時) | CPU / GPU (grade ありなら中間テクスチャ) | shader の resample | 表示解像度 | resample の最後の pass (枠外は背景色で塗る) |
| V5 360° | CPU / GPU | panorama shader | 表示解像度 | panorama の `draw` |
| V6 寸法変更の途中 | 今のフレーム (描画が無い間は前の提示結果) | 古い surface を DComp が一時的に拡縮 | 古い表示解像度 | 描くフレームは V1〜V5 と同じ処理。落ち着いたら再提示 |
| V7 初期の黒・surface の切り替え | なし | なし | - | `ClearRenderTargetView` の黒 |
| V8 背景色 | 単色 | なし | 窓 | `ClearRenderTargetView(背景色)`。同じ色なら早期 return する |
| V9 overlay (egui) | HUD・上下のバー・トースト・パネル・タイル一覧・タイルのサムネイル・移動中のプレビュー・シーク列のサムネイル / 波形・ホバーのサムネイル・ジャンプのサムネイル | なし | 窓 | `Renderer::render` → `queue.present`。形式は Bgra8Unorm 優先、alpha は premultiplied で DComp が合成 |
| V10 透明の cover・試験パターン | 透明 (0,0,0,0) / デバッグ時だけ | - | - | 変換不要 |

音声だけのファイル・動画→音声モード・F12 の別ウィンドウ・子ウィンドウは、同じ `NativeRenderCore` と同じ経路を使う
(placement が違うだけ)。

**決定: 「back buffer へ書く先を、ON の間だけ中間テクスチャに差し替え、最後に変換 pass で back buffer へ写す」**

- V1〜V5 の「最後の処理」は、書き先だけを back buffer と同じ寸法・形式の中間テクスチャ (SRV + RTV) に替える。
  `UpdateSubresource` / `CopySubresourceRegion` / grade の draw / resample の最後の pass / panorama の draw /
  枠外の塗り、のどれも中身は変えない。その後に**変換 pass を 1 回**だけ通して back buffer へ書く。
  挿入点は `copy_frame_into_backbuffer` の末尾の 1 か所になり、経路ごとの shader に変換を混ぜない。
- 中間テクスチャは back buffer の寸法に合わせて遅延確保し、寸法が変わったら作り直し、OFF で解放する。
  **拡縮の準備 (`VideoScalePreparationSignature` / `DisplaySurfaceRequestKey`) には CVD を入れない**。
  ON/OFF で拡縮の準備は失効しない。
- **V1〜V3 は近似**: back buffer が元の解像度で、その後に DComp が拡縮する。変換は拡縮の前になり、
  DComp の補間で色が混ざる所 (輪郭・細部・色の境目) で厳密な結果と違う。差の大きさは入力しだいで、測っていない。
  V4・V5 は拡縮の後で厳密。ON の間だけ表示解像度の経路へ寄せる案は、
  拡縮の準備と ON/OFF が絡み (準備の signature に CVD が入る)、状態の組み合わせが増えるので採らない。
  判断 7 の近似 (surface ごとの変換) に含める。
- V6 寸法変更の途中: その間も `copy_frame_into_backbuffer` を呼ぶフレームは古い surface の寸法へ今のフレームを描くので、
  その時点の CVD をかける (同じ挿入点)。描画が無い間だけ前の提示結果が残る。落ち着くのを待つ CVD 専用の条件は足さない。
  V7 の黒は変換しても黒。
- V8 背景色 (R3 レビューで不変条件を確定):
  - `canvas_background.color` と出力の thread の `cur_video_canvas_color` は、**常に変換前の元の色**を持つ。
    変換後の色が同じでも、元の色は最新に更新する。
  - 背景の surface を塗るときだけ CPU で変換する。作り直し (placement の切り替えなど) でも同じ処理を使う。
  - resample のズーム時の枠外の色 (`render_core.rs` の `outside_color`) には**元の色**を渡す。枠外は映像の最後の
    変換 pass を通るので、そこで 1 回だけ変換される (二重にしない)。
  - 背景の早期 return (`set_color` の「同じ色なら何もしない」) は、(元の色, 変換) の組で比べる。CVD が変わったら、
    元の色が同じでも塗り直す。
  - 回帰の条件: 灰色でない背景で、ON/OFF・ズーム・寸法の変更・placement の作り直し。
- V9 overlay: 本体の窓と同じ変換 pass (§5.4.2 の式) を使う。overlay を中間テクスチャへ描き、変換 pass で
  overlay の surface へ写す。overlay の surface の usage は今 `RENDER_ATTACHMENT` だけなので、中間テクスチャは
  別に持つ。テクスチャを CPU で変換し UI の色を style で変える案は、画像ごとの cache key と描き手の数が増えるので採らない。
- 画素の一致を調べる診断 (pixel probe、grade・panorama・resample がすべて無効のときだけ元と back buffer を比べる) は、
  ON の間は対象外にする。
- 新しい HLSL は `build.rs` の `compile_video_presenter_shaders` に足し、FXC で事前に compile する
  (実行時の `D3DCompile` は使わない、backlog §1.122)。
- 変換 pass は既存の copy の fence の signal より前に置き、SRV / RTV の割り当てを外す既存の規則を守る (R3 レビュー)。
- placement の作り直しでは、命令を受けた後の最新の snapshot を引き継ぐ。
- 作れなかったときは、既定の割り切り (ログ + 通知) で変換をせずに今の経路で描く。

#### 5.4.4 費用

- 中間テクスチャは 4K の窓 1 つで約 33 MB。読み書きは 1 フレームで約 66 MB、60 fps で約 4 GB/s に
  復号・符号化の演算が加わる。窓の数と動画の overlay の分だけ増える。ON の間だけで、OFF では 0。
- 計測: 4K の窓 1 つ、窓 2 つ (F12)、4K 動画 60 fps の 3 条件で、ON と OFF の frame の間隔と
  `perf::event` (変換 pass の encode の CPU 時間) を比べて本書に記録する。許容値は計測を見て利用者と決める。
- VRAM の会計: 中間テクスチャは画像の texture の予算 (fs の VRAM 上限) の外にある描画器の固定費として扱い、
  寸法と枚数を perf ログに出す。

#### 5.4.5 detached viewer の凍結ルール

- 窓ごとの状態は持たず、すべての viewport に同じ snapshot を使うので、detached viewer の述語や
  viewport の振り分けには触れない設計。ただし凍結ルールの適用は実際の変更範囲で判断する。
  実装で viewport の経路 (作成・破棄・再描画の要求) に変更が及んだら、
  [detached-rework-plan.md](detached-rework-plan.md) に記録し、ClaudeCode と Codex の双方で
  「症状パッチではない」ことに合意する。

#### 5.4.6 キー操作

- `ViewCvdSimToggle` などは `Global` / Press / キーの繰り返しなし。
- 受け付ける画面: 一覧、静止画の全画面、音楽、native 動画の全画面、ページ一覧。native 動画は
  転送する操作の許可一覧 (`src/keymap.rs` の `native_video_shortcut_action`。`FsCommon` / `FsVideo` /
  `Rating` の文脈と、一部の `Global` 操作を個別に許可している) に明示して足し、App 側の dispatch
  (`src/app/native_video.rs`) につなぐ。
- IME の変換中、文字入力の欄にフォーカスがあるとき、モーダルのダイアログ中は、他の `Global` 操作と
  同じ規則で受け付けない。

### 5.5 他の案を採らない理由

- **A (LUT プリセットだけ)**: §1 の理由。加えて、全ページに効かせるには「標準」を書き換える必要があり、
  元に戻し忘れると書き出しにも残る。サムネイルにかからない。程度は「適用量」(sRGB 上の混合) の近似になる。
- **B1 (final の最後)**: 切り替えのたびに final composite が全部外れ、カラー化・トーン変換など重い段の
  作り直しが走る。キャプチャには入り Ctrl+E には入らない、という経路ごとの食い違いを個別に決める
  必要があり、cache・先読み・holdover との組み合わせが増える。
- **B2 (最終 paint)**: paint の入口 (単頁・見開き・連結・遷移・holdover・detached snapshot・
  keep-alive backstop・比較・パノラマ・3D 写真・魚眼) の数だけ対応が要り、漏れると表示ごとに
  かかったりかからなかったりする。等倍表示は今は元テクスチャを直接描いているので、そこにも新しい pass が要る。
- **C (外部ツール)**: §2 のとおり Windows 標準の色フィルターはシミュレーションではなく、
  Color Oracle は別途の導入が要り程度を選べない。mIV の中で切り替えたい要望には合わない。
  公開文書の補足として紹介するのは可。

### 5.6 リモート・MCP への波及

- **Remote**: 案 B3 は PC の窓の描画だけなので、Remote には何も起きない。Remote の Web UI で
  同じことをするなら、ブラウザ側で CSS の `filter` (SVG の `feColorMatrix`) をかけるのが軽い
  (Chrome DevTools と同じ方式、§2)。第 1 段では作らず、要望が出たら別項目にする。
- **MCP**: 型と程度の `Settings` の項目は、設定の持ち運び表 (`settings_transfer.rs`) で
  「環境設定外で管理する表示状態」として対象外に分類する (縮小時のなめらかさと同じ)。MCP の設定の
  読み書き (§1.843) はこの表に従うので、AI からは見えない。新しい `KeyAction` は MCP のキー割り当て
  一覧 (§1.843 第 2 段) に他の操作と同じく出る。IPC 版の変更は要らない。

## 6. 利用者に判断してもらう点

1. **推奨案 B3 (表示だけ・窓全体・保存しない) でよいか**。窓全体にかけるので、一覧のサムネイルや
   パネルなどの UI の色も変わる (Chrome DevTools・Color Oracle と同じ)。画像だけにかけたい場合は
   B2 になり、規模と表示ごとの漏れの危険が大きく増える。
2. **シミュレーションの画像を保存したい需要はあるか**。次の 2 つは別物 (R2 レビュー):
   - (2a) **表示中のシミュレーションと一致する画像**を保存したい (静止画のキャプチャ・Ctrl+E・動画のフレームの
     保存に、表示と同じ変換を足す)。別の出力の設計が要る。第 1 段では作らない案を推奨。
   - (2b) **独立した LUT の補正として保存**できればよい。案 A (組み込み LUT の追加) で小さく足せる。
     ただし Creative LUT と枠を取り合い、ポストフィルタより前にかかり、途中の程度は sRGB 上の混合なので、
     表示のシミュレーションと同じ結果にはならない。
   - どちらも不要なら作らない。
3. **動画にもかけるか**。かける場合、native 動画は overlay (タイル一覧・移動中のプレビューを含む) と
   映像の最後の pass の 2 か所に入れる必要があり、映像は出力経路の棚卸しが要る (§5.4.3)。かけない場合でも、
   動画のタイル一覧とプレビューは画像なので、overlay の分はかけるのが一貫する。その場合は §5.4 の規則を
   「動画の映像を除く」に改め、隅の表示にも「動画の映像は対象外」と書く。動画の左パネルにも同じ欄を
   出すかも合わせて決める。
4. **起動時は必ずオフ、ON の間は隅に表示**、でよいか (型と程度は保存する)。
5. **既定のショートカット**: 実装時に空いているキーを検査して候補を出す。トグル 1 つに既定キーを付け、
   型の循環と直接指定は既定キーなし、でよいか。
6. **3 型 (T) は Brettel 1997 でよいか** (§3.3 の案。Machado の 3 型の表は DaltonLens が不正確と注記している)。
7. **native 動画の近似** (§5.4・§5.4.3): surface ごとに変換するので、HUD の半透明の背景が映像に
   重なる所などは厳密な結果と違う。拡縮を DComp に任せる経路 (V1〜V3) では、変換が拡縮の前になり、
   補間で色が混ざる所が違う (差の大きさは入力しだい)。この近似でよいか (推奨は「よい」)。

### 6.1 決定 (2026-11-28)

利用者の回答: 「画像・動画が確認したい対象で、UI表示まではなくてもよさそうですが、窓全体にかけるほうが
実装がしやすいでしょうか？そうであれば窓全体でも良いと思います。」「色覚シミュレーションの分野については
詳しくないので、他ソフトを参考に、いい感じの仕様で検討してもらえれば良いと考えています。」

判断 1 は利用者が「窓全体の方が作りやすいなら窓全体で」と決めた。窓全体のほうが作りやすい (画像だけにかける
B2 は paint の入口ごとに対応が要り、漏れる危険も大きい。§5.2・§5.5)。判断 2〜7 は利用者から設計担当へ委ねられ、
調査 (§2) を参考に次のとおり決めた。

| # | 決定 | 理由 |
| --- | --- | --- |
| 1 | **B3 (窓全体)** | 上のとおり。目的は画像と動画で、UI にもかかるのは作りやすさを取った結果の副作用として受け入れる。サムネイルは画像なので、かかるのはむしろ目的に合う |
| 2 | **第 1 段では保存の機能を作らない** (2a も 2b も作らない) | Photoshop・Illustrator・GIMP・Chrome・Firefox はどれも表示だけで、結果の書き出しは無い。要望が出たら、表示と一致する画像 (2a) を別項目で設計する |
| 3 | **動画にもかける** (overlay と、リサンプル後の映像・背景色)。操作の欄は第 1 段では静止画のフィルタ欄だけに置き、動画ではキーで切り替える | 利用者の確認したい対象に動画が入っている。状態はアプリ全体で 1 つなので、静止画の欄で決めた型・程度が動画にも効く。動画の左パネルに欄を足すのは要望が出てから |
| 4 | **起動時は必ずオフ、ON の間は隅に表示、型と程度は保存** | 補正の結果との取り違えを防ぐ。Color Oracle も一時的にかけて、キーやクリックで消える使い方 |
| 5 | **既定キーはトグル 1 つだけ**。型の循環と型ごとの直接指定は既定キーなし (操作のカスタマイズで割り当てられる) | Photoshop の Ctrl+Y、Color Oracle の F5 と同じく「校正の ON/OFF」1 つが一般的。キーの候補は実装時に既定の割り当てとの競合を検査して決め、利用者に知らせる |
| 6 | **3 型は Brettel 1997** | DaltonLens の推奨。Color Oracle・GIMP も 3 型に Brettel を使っている。Machado の 3 型の表は不正確と注記されている |
| 7 | **native 動画は surface ごとの変換の近似でよい** (V1〜V3 は拡縮の前の変換も含む) | 合成後の画素を mIV が読めず、厳密にする方法が無い。差が出るのは半透明の HUD が映像に重なる所と、DComp が拡縮する経路で補間により色が混ざる所 (大きさは入力しだい、未計測)。表示解像度の経路へ寄せると拡縮の準備と ON/OFF が絡むので、状態を減らすほうを取った |

仕様の補足 (調べた製品との違いを含む):

- ON の隅表示は各画面が渡す空き矩形の右下を基点に、実際に描いた HUD・パネル・表示枠を避けて上へ移す。
  viewport と描画 pass ごとの配置だけを end-pass plugin が読み、未指定なら content rect の右下に置く。
  文字は折り返さず、長い表記が収まらなければ同じラベルから作る短い表記 (例「色覚 2型 50%」) にし、
  それも収まらなければ描かない。native overlay も同じ配置関数を HUD 描画後に使い、HUD 非表示でも表示する。
- 型は 1 型 / 2 型 / 3 型 / 1 色覚の 4 つ。程度は 10〜100% (10% 刻み)、**既定は 100%** (2 色覚。Chrome・Firefox と同じ見え方)。
  1 色覚には程度を出さない。調べた中で程度を変えられる製品は無かったので、異常 3 色覚 (程度が低い場合) を確かめられるのは mIV の特長になる。
- 並べての比較は第 1 段では作らない (調べた製品も別の表示を並べる形)。トグルのキーで切り替えて見比べる。
- 青錐体 1 色覚は入れない (定まったモデルが無い)。

## 7. 実装の段と検証 (案 B3 の場合、R2 で検証を足した)

| 段 | 内容 | 検証 |
| --- | --- | --- |
| 1 | 変換の生成 (`cvd_sim` モジュール): 型・程度 → 2 行列 + 法線。Machado の表の補間、Brettel の 3 型、1 色覚の輝度。CPU の参照関数も置く | 程度 0% で単位行列、100% で採取元の表と一致、10% 刻みの中間の補間、白・黒・灰色が変わらない。Brettel の両方の半平面・境界の上の色・途中の程度。補間は切り詰めの前に行うこと |
| 2 | 描画器 (1): `Painter` の中間テクスチャと変換 pass、context の data からの受け取り、capture との順序 | `Painter` の層で検証する (既存の UI スナップショットは Harness を通り `Painter` を通らないので代わりにならない)。CPU の参照関数との一致 (GPU テストの group)、非 sRGB / sRGB の両形式、不透明・半透明・完全透明、ON × capture (readback は変換前)、surface が無いフレーム、MSAA、viewport の作成・削除と中間テクスチャの解放、OFF で今と同じ画素 |
| 3 | 設定・UI (フィルタ欄)・`KeyAction` (`ini_name` / `context` / `trigger` / `default_chords` / `ALL_ACTIONS` / `docs/keymap.ini.default`)・native 動画の転送の許可一覧・隅の表示 | keymap の既存の検査 (競合・一覧)、受け付ける画面と IME・文字入力・モーダルでの抑止の handler の検査、設定の持ち運び表の分類テスト、UI のスナップショット (フィルタ欄が変わるので更新)、1093×614 で欄が収まること、状態の変更で全 viewport へ再描画が要求されること |
| 4 | 描画器 (2)(3): native 動画の overlay と映像。実装の前に映像の出力経路の表を本書へ足す | HLSL と CPU の参照関数の一致、各経路で 1 回だけかかること、停止中の動画が状態の変更で描き直されること、新しい output が現在の状態で始まること |
| 5 | 費用の計測 (§5.4.4) と文書: マニュアル・製品ページ・keymap-spec・display-pipeline・video-architecture・preset-and-adjustment・第三者表記 | 計測値を本書へ記録、`python scripts/check_ui_glyphs.py`、`python scripts/check_site_cards.py` |

- vendor の egui-wgpu を変えるので、ブランチでも本体 lib 全件を流す (CLAUDE.md「テストの段階分け」の例外)。
  vendor の crate のテストも流す。実行は実装担当 (Codex) が重いジョブの runner 経由で行い、確認用のビルド
  (`build-dev.ps1`) は設計担当が作って利用者へ渡す。
- 実機の確認 (利用者): 一覧・全画面・見開き・動画 (タイル・HUD を隠した状態を含む) で ON/OFF、窓の寸法変更、
  F12 の別ウィンドウ、透過の窓、ON のまま全画面を閉じる・開く、起動し直すとオフであること。
- まれな失敗は既定の割り切り (ログ + 通知)。中間テクスチャを作れないときは、シミュレーションを
  オフにして通知する。

## 8. 公開文書の言い回し (案)

- 機能名は「色覚シミュレーション」。説明は処理内容で書き、医学的な判定や「〜に見えます」の断定は避ける
  (例: 「1 型・2 型・3 型の色覚や、色の区別がつきにくい場合の見え方を、表示だけで再現します。
  見え方には個人差があり、目安としてお使いください」)。
- 「色盲」「色弱」は使わず、「色覚の多様性」「〜型の色覚」とする。

## 9. 独立レビューの記録

### R1 (2026-11-28、GPT-6.1 Sol / xhigh、read-only、対象 6701c9d1a)

判定: **ACCEPT with changes**。B3 の推薦には条件付きで賛成。Machado (P・D) と Brettel (T) の併用、線形 RGB、
2 行列 + 法線の方式は妥当で、3 型の数値と符号による選択は libDaltonLens と一致する、との所見。
Creative LUT のサムネイル非適用・Remote での適用・MCP の設定の除外もコードと整合する、との所見。

| # | 重さ | 指摘 | 対応 (ClaudeCode がコードを読んで真偽を確かめた) |
| --- | --- | --- | --- |
| 1 | P2 | 動画の grade の末尾は最終表示の末尾ではない (grade → パノラマ / リサンプル → 表示)。非線形の変換は補間と入れ替えられない。grade は初期化時に作られる | 正しい (`render_core.rs` の grade → 拡縮の順、`VideoGradePipeline::new` は初期化時)。§5.4.3 で最後の pass に移し、経路の棚卸しを段 4 の前提にした。§4.3 を訂正 |
| 2 | P2 | native 動画の overlay は `Painter` を通らず、HUD だけでなくタイル一覧・プレビューの画像を描く | 正しい (`render_core.rs` が `Renderer::render` を直接呼ぶ)。描画器を 3 つに分けて表にし (§5.4)、overlay にも同じ変換を入れる。隅の表示の置き場所も足した |
| 3 | P2 | framebuffer は sRGB 形式になり得て、手動の復号・符号化が二重になる | 正しい (`preferred_framebuffer_format` は候補が無ければ先頭を返す)。§5.4.2 で形式ごとの責任を決め、両形式の一致を受け入れ条件にした |
| 4 | P2 | 透過の窓が実在し、premultiplied alpha に非線形の変換を直接かけると色が変わる | 正しい (`ui_fullscreen.rs` の `with_transparent(true)`)。§5.4.2 に unpremultiply → 変換 → premultiply と alpha = 0 の扱いを書いた |
| 5 | P2 | 全描画器への状態の受け渡し、休止中の窓・停止中の動画の再描画、native の転送の許可一覧が未設計 | 正しい (`native_video_shortcut_action` は `FsCommon` / `FsVideo` / `Rating` だけ)。§5.4.1 と §5.4.6 を足した |
| 6 | P2 | UI スナップショットは `Painter` を通らず退行を検出できない。capture の readback と blit の順序が未決定 | 正しい。§5.4.2 で「変換前を readback → 変換付き blit」と決め、§7 段 2 で `Painter` の層の検証と色モデルの境界の検証を足した |
| 7 | P3 | 費用・VRAM の見積もりと解放条件が不足 | §5.4.4 と §5.4.2 の寿命の項を足した (許容値は計測後に利用者と決める) |
| 8 | P3 | 比較表の A のキャプチャは静止画だけの話。B2 は出力後に別 pass なら cache key は不要 | 正しい。§5.2 の該当行を直した |
| 9 | P3 | 数値の採取元と第三者表記を確定する | §3.4 で、Machado は DaltonLens-Python (MIT) の固定 commit、Brettel は libDaltonLens (Unlicense) から採り、論文の引用を残すと決めた |

R1 の指摘は、構造の前提 (描画器の数・順序・形式) の誤りが中心で、案の選択 (B3) は変わらない。

### R2 (2026-11-28、同じ Codex セッションの続き、GPT-6.1 Sol / xhigh、read-only、対象 7ef7d0b85)

判定: **ACCEPT with changes**。B3 の推薦は維持可能、との所見。R1 の 2・7・9 は解消、1・3〜6 は部分解消、
8 は比較表は解消・バックログに旧説明が残存、との判定。Context の data での受け渡しと、全 viewport の再描画の
要求 (eframe が渡す viewport の一覧から、Context のロックの外で `request_repaint_of`) は実現できる、との所見。

| # | 重さ | 指摘 | 対応 (ClaudeCode がコードを読んで確かめた) |
| --- | --- | --- | --- |
| 1 | P2 | native 動画の映像と透過の overlay は変換の後に DirectComposition が合成するので「最終画素へ 1 回」にならない。背景色の surface が漏れている | 正しい。§5.4 の規則を「surface ごとに 1 回」に改め、近似であることと範囲を書き、判断 7 にした。背景色を (3) に入れた。経路の表は実装前の再レビューの対象として残す |
| 2 | P2 | gamma 空間の premultiply と sRGB target への出力の式がつながっていない。alpha 0 の RGB は egui の加算の色 | 正しい (`vendor/egui/src/painter.rs`)。§5.4.2 に式を確定して書いた |
| 3 | P2 | `SetVideoGrade` の経路は前面のプレイヤーだけを更新し、停止中の再提示の判定は補正と LUT の差分だけを見る | 正しい (`sync_native_video_grade` は `fullscreen_idx` だけ)。別の命令にし、全 output へ送り、CVD の差分で描き直す形にした (§5.4.1) |
| 4 | P2 | sRGB の形式の capture の readback に対応していない | 正しい (`capture.rs` は 2 形式以外を拒否)。§5.4.2 に足した |
| 5 | P2 | 判断 2 の「保存したければ A」は表示結果の保存と同じではない | 正しい。判断 2 を (2a) 表示と一致する画像 / (2b) 独立した LUT の補正、に分けた。判断 3 で映像を対象外にする場合の規則と表示も合わせた |
| 6 | P3 | バックログに旧説明。キーの許可一覧の説明が不正確 (一部の `Global` 操作は既に個別に許可している) | 正しい。両方直した |

残り: native 動画の出力経路の表と、配送・描き直しの経路は、実装の前に本書へ足して再レビューを受ける (§5.4.1・§5.4.3)。
それ以外の設計の判断は、利用者の判断 (§6) の後に固める。

### R3 (2026-11-28、同じセッション、対象 e3655576f。動画の出力経路と配送の表を足した版)

判定: **ACCEPT with changes**。描画先の差し替え方式は妥当 (通常の経路と surface の切り替えの経路は同じコピーの関数に集まり、
Anime4K の最後の resolve とパノラマも引数の target へ描く)。拡縮の準備の signature に CVD を入れない判断、`poll_video` での配送、
latest-slot の追加、独立の命令、overlay の dirty も成立する、との所見。着手前の必須は 1〜3 で、文書の補足・訂正で直せる、との判定。

| # | 重さ | 指摘 | 対応 |
| --- | --- | --- | --- |
| 1 | P2 | 背景色の元の色と変換後の色の持ち主が未定義。枠外の塗りが二重に変換される。違う元の色が同じ変換後の色になると最新の元の色を失う | 正しい (`render_core.rs` の `outside_color` は背景色の欄を読む)。§5.4.3 の V8 に不変条件と回帰の条件を書いた |
| 2 | P3 | 背景色の arm には desired の条件が無い (grade の arm にある) | 正しい (`video/mod.rs` の背景色の arm)。§5.4.1 の表を直した |
| 3 | P3 | 寸法変更の途中も今のフレームを古い寸法へ描く | 正しい。§5.4.3 の V6 を直した |
| 4 | P3 | V1〜V3 の差を「縁だけ・わずか」と断定できない | 直した (補間で色が混ざる所、大きさは入力しだい・未計測)。近似を採る判断自体には賛成、との所見 |

### R4 (2026-11-28、同じセッション、対象 1f445f782)

判定: **ACCEPT (実装開始可)**。R3 の必須 1〜3 と指摘 4 の反映を確認、実装を妨げる残件なし、との判定。
V6 の表の旧説明を本文に合わせる軽微な訂正を推奨 (再レビュー不要) → 表を直した。

## 10. 実装記録 (2026-11-28)

**実装担当の内部確認の記録。設計担当によるコンパイル・テスト結果と再修正は §10.6、設計担当が受領した独立実装レビューの指摘への対応は §10.7 を参照。実機確認は未実施。**
利用者の明示指示により cargo の build/test/check/clippy、commit、製品の起動は行っていない。
確認用バイナリ、GPU の実行、snapshot PNG の生成・目視、性能の実測は設計担当へ引き継ぐ。

### 10.1 初回停止と再開の許可

初回は必須の config 欄追加に伴う範囲外の既存リテラルを見つけて停止した。
途中状態は設計担当が `7322051b5` に commit・整形した。
続行指示で次の 2 ファイルについて、config の構築箇所への新しい欄の追記だけが追加許可された。
4 か所に `display_color_transform: None` を足した。それ以外の用途では変更していない。

| ファイル (開始行は作業開始時のもの) | 型 |
| --- | --- |
| `src/dcomp_presenter_test.rs:142` | `NativeRenderConfig` |
| `src/video/native_window_pump.rs:3451` | `NativeVideoOutputConfig` |
| `src/video/native_window_pump.rs:3601` | `NativeVideoOutputConfig` |
| `src/video/native_window_pump.rs:3708` | `NativeRenderConfig` |

### 10.2 採取元の確定

設計担当が固定 commit と数値を照合した (2026-11-28)。実装担当が今回新たに照合した結果とは区別する。
ソースの URL とコメントもこの revision に固定した。

- Machado 1 型・2 型: [DaltonLens-Python `daltonlens/simulate.py`](https://github.com/DaltonLens/DaltonLens-Python/blob/3cba5e6a7c8f0e8199c8f83f1afb58eb6dab7a3d/daltonlens/simulate.py)、
  commit `3cba5e6a7c8f0e8199c8f83f1afb58eb6dab7a3d` (MIT)。各 99 個の値が一致したとの設計担当の照合記録。
  `src/cvd_sim.rs` のコメントに MIT の全文と論文の引用を保持する。
- Brettel 3 型: [libDaltonLens `libDaltonLens.c`](https://github.com/DaltonLens/libDaltonLens/blob/1a01fc1bf8d8dd419af8343b80b05e98ba50a75d/libDaltonLens.c)、
  commit `1a01fc1bf8d8dd419af8343b80b05e98ba50a75d` (Unlicense)。2 行列と法線が一致したとの設計担当の照合記録。
- 公開文書と第三者表記の反映は指示書の分担どおり設計担当が行う。

### 10.3 実装と所有の境界

- `src/cvd_sim.rs`: Machado P/D 全表、Brettel T、輝度、程度の補間・正規化、CPU 参照式、不透明背景、受動の隅表示。
- 型と程度は Settings を正本とし、App 共通の `CvdSimState` は保存しない enabled だけを持つ。
  起動時は OFF。環境設定 OK の live 引継ぎと設定の持ち運び対象外分類を追加。
- App が毎フレーム Context に変換の写しを渡し、変更時は入力ロック外で全 viewport の再描画を要求する。
  end-pass plugin が各 egui viewport の右下に小さな入力非取得の表示を描く。
  フィルタ欄と Global / Press / no-repeat の 6 操作を既存の各入口へ接続する。
  CVD slider のドラッグは画像補正の drag / Undo session に混ぜず、設定の保存だけを行う。
- vendor の共用 `DisplayColorPass` は非 sRGB view で読み、unpremultiply → 復号 → 変換 → clamp →
  符号化 → premultiply を行う。alpha 0 の加算色も保持し、sRGB target は最終格納値を復号して GPU に符号化させる。
  Painter は viewport ごとの中間テクスチャを持ち、capture は変換前から読む。OFF・削除・再作成・GC で解放。
  encode 部分だけを headless でも同じ経路を通せる helper に分けた。surface 取得と present の境界は維持する。
- native は snapshot の行列と隅表示のラベルを同じ latest-slot (35、総枠数 36) に束ね、
  送信側の小さな Mutex 内で完全一致を比較する。作成時と placement 再作成時に最新値を引き継ぐ。
  既存 config helper の引数は互換を保ち、3 つの製品入口で出力生成前に App の初期 snapshot を設定する。
  V1〜V5 の出力先だけを中間テクスチャへ替え、copy fence の signal 前に 1 回変換する。
  背景の元色を保持し、ズームの枠外へは元色を渡す。overlay は vendor の共用 pass を使う。
  停止中の可視フレームも再提示し、拡縮の準備の signature と失効には CVD を入れない。
- native overlay batch の closure には変換の値を先に取り出して渡し、state の不変借用と可変借用を重ねない。
  HLSL の復号前 clamp を除き、行列変換後にだけ clamp する。映像は不透明、egui は premultiplied として扱う (§10.6)。

失敗時はログを残してそのフレームを従来経路で描き、本体へ通知して共通状態を OFF にする。
native は output 所有の失敗診断 1 件を小さな mailbox に置き、既存の全プレイヤー polling で消費する。
新しい native イベントは detached の網羅的な入力分類への追記を強いるので採らなかった。
mailbox は source の入替えで消さず、同じ output の寿命に属し、兄弟の診断を消費しない。
App は enabled のときだけ通知する。再試行・回復状態・完了待ちは追加しない。
detached の述語・viewport の振り分け・入力分類は変更していない。

### 10.4 性能の計装

`--perf-log` の既存 writer へ次を記録する。実測値はまだ採っていない。

| 描画器 | event と値 |
| --- | --- |
| Painter | `cvd_display/intermediate_allocate`, `intermediate_release`, `encode`: viewport、幅・高さ、Painter 全体の中間枚数・総 bytes、変換 pass encode の `cpu_ms` |
| native 映像 | `video_cvd/intermediate`, `intermediate_release`, `encode`: 寸法、枚数・bytes、変換 pass encode の CPU 時間 |
| native overlay | `video_cvd/overlay_intermediate`, `overlay_intermediate_release`, `overlay_encode`: 同上 |

vendor は型付き observer だけを持ち、App の `cvd_sim::install_perf_observer` が `perf::event` へ接続する。
callback は Context と renderer のロック外で呼ぶ。OFF の解放を枚数・容量 0 の記録で確認できる。
画像 texture の VRAM 予算・cache key には含めない。
4K 1 窓 / F12 の 2 窓 / 4K 動画 60 fps の ON/OFF 比較と許容値の判断は §5.4.4 のとおり設計担当・利用者が行う。

### 10.5 追加した回帰の範囲と初回の実行引継ぎ

CPU の全表・程度・中立色・Brettel の両半平面と境界・補間前 clamp の禁止・alpha 各形・背景変換、
Settings の既定/serde/sanitize/live 引継ぎ/持ち運び分類を検査する。
App は本物の一覧/画像/音楽/ページ一覧の handler、IME/文字入力/モーダル、repeat、全 viewport 再描画、
起動時 OFF、通知一回と補正不変を headless で検査する。
native は transport/latest-slot、停止中再提示、初期値と placement 配送、背景元色、overlay、拡縮準備不変を検査する。
Windows API を使う config 作成の配線と署名の不変はソースの構造 guard でも補う。

GPU テストは `gpu_tests` module に置き、既存 nextest の GPU group に所属させる。
製品 CPU 参照と実 WGSL を `cvd_sim::gpu_tests` で直接比較し、HLSL も WARP の実描画と直接比較する。
vendor 自身のテストは依存循環を避けた f64 参照式を使う。
Painter 層のテストは実 egui mesh、ON×capture、OFF、surface 無し、MSAA、viewport 削除・resize・GC・OFF 解放を通す。
公開文書・snapshot PNG は変更していない。UI snapshot の生成・目視と各テストの実行は設計担当へ引き継ぐ。
新規 snapshot テストは `ui_adjustment_panel::cvd_sim_ui_tests::gpu_tests::cvd_sim_controls_dark_snapshot`、
画像名は `cvd_sim_controls_dark`。PNG は未生成。既存のフィルタ全パネル snapshot は参照検索で見つからなかった。
既存 `image_creative_lut_popup_dark_on_light_app` は独立した LUT 部品だけを描くので、CVD 欄追加による更新対象ではない。
実コンパイル・FXC / WGSL の検証、GPU 数値一致、AccessKit 検索・実ドラッグ、native fake-player 経路は未実行であり、
構文の整形やソースの内部確認を、それらの成功証拠としては扱わない。

主な nextest filter (実行は `run-heavy.ps1` 経由の設計担当):

```text
test(cvd_sim) | test(native_cvd) | test(display_color) | test(native_command) | test(native_overlay) | test(video_scale) | test(frame_presentation) | test(all_settings_fields_are_classified) | test(all_allowed_values_roundtrip_and_all_excluded_fields_preserve) | test(bundled_keymap_default_matches_generated_reference) | test(binding_conflicts_default_scan_is_empty_without_fast_path)
```

vendor 全件: `cargo test -p egui-wgpu --features winit --lib`。
本体 lib 全件と vendor gate も、指示書と §7 に従い設計担当が実行する。

最終の軽量確認: root と vendor/egui-wgpu で引数なしの `cargo fmt` が終了コード 0、
`git diff --check` は成功、`python scripts/check_ui_glyphs.py` は危険な UI グリフ 0 件。
fmt が既存の許可範囲外 `frame_diag.rs` / `winit_tests.rs` にも整形を及ぼしたため、その整形だけを元に戻した。
最終差分は許可範囲内の 17 ファイルで、HEAD は `7322051b5` のまま。
本記録にあるテストは書いたコードの対象を示すもので、実行成功や独立レビューの記録ではない。

### 10.6 設計担当の検証後の修正 (対象 HEAD `45d79c71b`)

設計担当から、core の cargo check 成功、vendor 58/58 成功、本体関連 filter 276/279 成功の報告を受けた。
コンパイルエラー 3 件は設計担当が修正し上記 HEAD に反映済み。以下は実装担当の内部確認と修正で、再実行はしていない。

- repeat の失敗は fixture の down/up 同時配送が原因。egui は `keys_down.insert` の結果で repeat を再計算するため、
  生の `repeat=true` でも毎回解放すれば新規押下になる。テストを down → down(repeat) → up → down の列に直し、
  handler の前に egui が解決した repeat も確認する。製品の no-repeat 判定は変更しない。
- CVD 型の ComboBox に既存の accessibility helper で「色覚シミュレーションの型」と命名。
  小窓テストと snapshot テストでもこの名前で選び、アクセシビリティ検査は維持する。PNG は変更しない。
- 映像 HLSL は `DXGI_ALPHA_MODE_IGNORE` に従って alpha を無視し、出力 alpha を 1 にする。
  WARP の比較は `simulate_background_srgb8` を参照し、同じ RGB・異なる alpha でも同じ結果を要求する。
  Painter / overlay の premultiplied 式は変更しない。
- `search_nav_entry_inventory_tests::key_entry` の 6 操作は `NoLocationChange` が正しい。
  実行先は共通の表示状態・設定・通知・再描画だけを更新し、場所を開く・移動する経路を持たないため、分類は維持した。

再実行 filter: `test(cvd_sim) | test(native_cvd) | test(search_nav_inventory_key_and_menu_registries_have_explicit_policies)`。

### 10.7 独立実装レビューの指摘への対応 (開始 HEAD `f8c209461`)

設計担当から、別の Sol / xhigh による read-only の独立実装レビューの指摘を受領した。
以下はその指摘に対する実装担当の内部確認と修正記録であり、修正後の独立再レビューの成功記録ではない。
依頼時点の設計担当報告は関連 filter 279/279、vendor 58/58 成功、本体 lib 全件は実行中。
今回も実装担当は cargo の build/test/check/clippy、製品起動、commit を行わない。

- P2 (native 接続部): swap chain に依存しない実処理として、中間の確保・書き先選択、
  V1〜V5 の描画、最後の CVD pass を切り出し、本番と WARP の offscreen テストで共用する。
  CPU upload と texture copy の両入口から、grade、Nearest / Lanczos / NIS / Anime4K、
  色付きの枠外 zoom、panorama を実行する。OFF の実描画画素に CPU の不透明用参照式を
  適用した値と、ON の最終画素を比較する。中間は別色で初期化し、V4 の書き先だけが
  back buffer に戻った場合にも画素比較が失敗する入力にした。GPU 作成は `gpu_tests` 内に置く。
  本番の中間確保 → source の fence wait / shared open / keyed acquire → 描画 → probe / keyed release →
  最後の変換 → copy fence signal の順序は維持し、テスト用に source の同期や窓の所有権は切り出さない。
- 停止中の再提示は `SetDisplayColorTransform` の arm の処理を共用 handler に移し、
  GPU 操作だけを記録する presenter へ置き換えて、本物の frame / fence / retire 処理を検査する。
  拡縮の 4 準備状態 × 再生／停止 × 可視／非表示／空で、ON・程度変更・OFF と同一値の再送を通す。
  準備状態と再生状態は handler の所有範囲外に保ち、それぞれの不変と、可視時だけの再提示回数を検査する。
  抽出時に、成功時の `mark_current_visible` が `debug_assert!` の引数だけで実行されていたことも修正した。
  release でも新しい copy fence を記録してから退役を進める必要があるため、通常の文として呼び、
  結果だけを assert する。修正は CVD の arm に限る。
- P3 (Painter): 本番と offscreen テストが同じ提示完了 helper を通り、さらに既存の
  `present_if_available` を呼ぶ形にした。変換 ON／OFF の各々で、Some(frame) は present callback
  から戻った後だけ pass を更新し、capture-only の None は callback を呼ばず pass も据え置くことを対で検査する。
  TextureDelivery の submit / free、readback 要求、実 surface の取得と Queue::present の順序は維持する。

設定保存の同期呼出しを非同期化する P2 指摘は、設計担当の判断で不採用とした。
[UI 応答性文書](ui-responsiveness.md) の「操作時の設定保存は今回の明示的な例外」と同じ扱いで、
`Settings::save()` の全 writer の順序保証と最初の user save の世代管理を一緒に扱うまで個別の非同期化はしない。
既存測定は初回 8.319 ms、以後 50 回の中央値 2.111 ms / p95 3.206 ms / 最大 6.176 ms。
これは既存の隔離環境での測定であり、CVD の今回の実測値や低速ディスクの上限保証ではない。
CVD の型の確定・キーでの変更は操作時だけ保存し、程度 slider は drag 中の毎フレームではなく
`drag_stopped` または drag を伴わない値変更で保存する。設定保存の実装は変更しない。

再実行を依頼する nextest filter:

```text
本体: test(native_cvd) | test(video_scale) | test(frame_presentation)
vendor: test(/winit::gpu_tests::display_color_painter_/)
```

新しい実画素テストは `native_cvd_v1_v5_real_copy_routes_match_cpu_after_grade_resample_and_panorama`。
command の 3 テストは `test(native_cvd_command)`、提示完了の対の検査は
`display_color_painter_capture_without_surface_does_not_advance_presented_pass` で個別指定できる。
UI の見た目と snapshot PNG は変更しない。

今回の軽量確認は root と vendor/egui-wgpu の引数なし `cargo fmt` がともに終了コード 0、
`git diff --check` が成功。fmt が及ぼした範囲外の `frame_diag.rs` / `winit_tests.rs` の整形だけを
実行直前の内容へ戻し、最終差分は許可範囲内の 6 ファイルに収めた。HEAD は `f8c209461` のまま。
コンパイル・追加した回帰テストの実行と GPU の画素一致は未確認で、設計担当へ引き継ぐ。

### 10.8 §1.933 の単独修正の merge 後の CVD 回帰 (開始 HEAD `aa7a00691`)

設計担当の報告により、前回の混在した未コミット差分は戻し、§1.933 は master から分けた
`fix-933-video-visible` で別の Codex セッションが実装、独立レビュー ACCEPT 後に
`aa7a00691` で本ブランチへ merge された。修正本体は `83715d181`、テストの追補は `1f9782bea`。
単独修正の記録は [§1.933](native-video-visible-state-933.md) を参照。
以下は merge 後の実装担当の内部確認とテスト追加であり、今回のテストの実行成功や独立レビューの記録ではない。

ソースで、提示後の更新が `NativeFrameOutputContext::did_present_current_frame` に集約され、
grade / panorama / zoom / canvas と visibility のフレーム処理が `frame_refresh.rs` を通ることを確認した。
CVD の arm と `handle_native_display_color_command` は `mod.rs` に残り、同じ更新 helper を使う。
背景の元色を常に最新にする処理は canvas handler に維持されている。
assertion 内の副作用の走査は `src/debug_assert_audit.rs` に任せ、CVD 側に重複した走査は足さない。

`frame_refresh_tests.rs` の既存 Harness / FakePresenter に CVD の GPU 操作の記録だけを足し、
visibility と CVD の本番 handler を同じ frame / source / presenter で続けて通す 2 テストを追加した。

- `native_cvd_frame_refresh_paused_hide_show_then_change_updates_fence`: 停止 → 非表示 → 再表示で
  fence 9→10、その後の CVD 変更で 1 回だけ再提示して 10→11。PTS、重複 command の idle、
  置換時に保持する fence と完了値による retire も検査する。
- `native_cvd_frame_refresh_hidden_changes_stay_idle_until_show`: 非表示中の型・程度変更と OFF は提示せず、
  再表示で最新 snapshot を使って 1 回だけ提示する。再 show と同一 snapshot は再提示しない。

command・更新は通常の文で実行し、結果を通常の assertion で検査するため、debug assertions の有無に依存しない。
既存の CVD の handler / 構造検査も確認し、残る文字列検査は latest-slot と初期値 / placement 再作成の
配線を対象としていて merge 後も有効だった。旧 canvas / visibility arm 本文を前提とする検査は残っておらず、
`mod.rs` の変更は不要。製品コード・UI snapshot・vendor の変更もない。

再実行 filter (同じ filter を debug assertions 無効の構成でも依頼):

```text
-E 'test(native_cvd_frame_refresh) | test(native_cvd_command) | test(native_frame_refresh) | test(debug_assert_)'
```

今回の軽量確認は root の引数なし `cargo fmt` が終了コード 0、`git diff --check` が成功。
本作業の変更はテストと本節だけ。cargo build/test/check/clippy・製品起動・commit は行っておらず、
コンパイルと追加テストの実行結果は未確認。

### 10.9 独立の実装レビューと検証の記録 (設計担当、2026-11-28〜29)

独立の実装レビュー (GPT-6.1 Sol / xhigh、read-only、実装者とは別のセッション `01a22236`):

| 回 | 対象 | 判定 | 指摘と対応 |
| --- | --- | --- | --- |
| 1 | f8c209461 | ACCEPT with changes | P2 UI スレッドの同期の設定保存 → 不採用 (§10.7、レビュアーも 2 回目で撤回)。P2 native 動画のテストが文字列の検査だけ → WARP で実際の経路を描くテストへ。P3 capture だけのフレームのテストが提示の処理を通らない → 本番と共用に |
| 2 | e2ce977a0 | ACCEPT with changes | P2 `mark_current_visible` が `debug_assert!` の中 (既存、v3.10.0 から) → §1.933 として別ブランチで修正 |
| 3 | fd396fb67 | **ACCEPT** | 残りの指摘なし (merge の解消・CVD の hide/show のテスト・debug_assert の監査) |

§1.933 (`fix-933-video-visible`、master ce2308cfb から): 83715d181 / 1f9782bea / bf72e979f。独立レビュー
(別の Sol xhigh `01a22277`) は ACCEPT (単独の v5.9.1 候補として適合)。cvd-sim-931 へは aa7a00691 で merge。
レビューが別に挙げた既存の P2 (`AcquireSync` の timeout を成功として扱う) は master の §1.934 で追跡し、ここでは直さない。

設計担当の検証 (すべて `run-heavy.ps1` 経由):

| 対象 | 結果 |
| --- | --- |
| `cargo check -p mimageviewer --bin mimageviewer-core` | 成功 (設計担当が機械的なコンパイルエラー 3 件を修正: match の腕の型、wgpu 30 の `get_mapped_range` の Result、全 KeyAction の網羅表) |
| vendor egui-wgpu (`--features winit --lib`、nextest、GPU group の設定あり) | 58/58 成功 |
| 本体の関連 filter (CVD・動画の命令・overlay・拡縮・grade・frame_refresh・debug_assert の監査・keymap・設定の分類など) | 511/511 成功 (fd396fb67) |
| 同じ動画系の filter を debug assertions なしで | 28/28 成功 |
| UI スナップショット (`--test integration` の ui_snapshot と本の構成エディタ) | 277/277 成功。既存の画像に変化なし。新しい `cvd_sim_controls_dark.png` は設計担当が生成して目視 |
| 本体 lib 全件 (`test-lib-full.ps1`) | 22,080/22,080 成功 (fd396fb67、2026-11-29) |

途中の全件 (274a38c4f) では 22,063/22,065 で、落ちた 2 件は既存の一覧の検査 (操作名を短くする規則の回帰固定、
IME の raw TextEdit の許可一覧) への登録漏れだった。どちらもテスト側の登録で直した (e2ce977a0)。

### 10.10 サブ PC 確認の指摘への対応

サブ PC の Claude が master `eb3dbffc9` の build-dev で観測した指摘への実装。
右下の「色覚シミュレーション: 2 型 50%」が2行になり、静止画のページ番号・シーク操作、
動画の dB・操作ボタン、別ウィンドウの音量、比較ピンの表示に重なった。
一覧の「ファイル名」欄では Ctrl+Alt+V で色覚は切り替わらなかったが、貼り付けが起きた。
写真は `C:\home\mimageviewer-subpc\v5100-931\results\`。今回の実装担当は製品を起動しておらず、
以下は実装担当の内部確認であり、修正後の実機結果・テスト成功・独立レビューの記録ではない。

隅表示の原因は、他の HUD を知らない右下 anchor と、前 pass の Area 幅による自動折り返し。
native では Tooltip Area が HUD HWND の入力領域にも入るため、操作部から離す必要がある。
`cvd_sim::indicator_rect` に右下10pt・障害物との隙間6pt・上方向だけの退避を集約した。
折り返さずに実フォントで測り、`Label::Extend` と `Area::fixed_pos` で描く。
長い表記が入らなければ同じラベルから短縮表記を作り直し、それも入らなければ省略する。
失敗回復・待機・新しい viewport の振り分けは加えていない。

各描画 owner は表示条件を複写せず、その場で描いた矩形を登録する。
egui の一時データは viewport ID ごとに値を持ち、値の pass 番号が現在と一致するときだけ使う。
同一 pass の後の配置が前の配置を置き換える。全画面描画開始時に一覧の配置を置き換え、
既存の埋込全画面は一覧描画を通らない。未登録の viewport は content rect・障害物なし。

| 画面 | free | obstacles と判断 |
| --- | --- | --- |
| 静止画の全画面・別ウィンドウ | 画面全体から、実際に描いた右 metadata panel と左 adjustment panel の幅を除外 | StillSeekGeometry の panel 全体、ページ番号 pill、比較 pin、平面・360度・類似画像の navigator、AI 状態 Area、RAW/読み込み表示。追加で seek hover の予覧 bubble と矢印の8ptも避ける |
| 音楽 | 画面から表示中の左右の音楽情報・jump panel の幅を除外 | 実描画の下 HUD 全体と、再生速度 popup・音声 menu の実矩形。休止中の別ウィンドウの音楽表示も同じ描画 owner で登録 |
| 一覧 (空・絞込み0件も含む) | 下の詳細状態バー・選択情報バーが確保された後の中央 panel。サムネイルは ScrollArea の実 inner rect から floating scrollbar のレーンを除外、詳細は solid scrollbar 外の実 inner rect | 障害物なし。詳細一覧はヘッダと横 scrollbar も free の外 |
| native 動画 | overlay 全体から実描画の右 metadata panel・左 jump panel の幅を除外 | 下 HUD (シーク行・操作行・dB・Lock を含む) と seek strip、toast、hover preview、VST3 panel。追加で実描画の上バー・popup・dialog・ring 表示も避ける |
| native タイル一覧 | ヘッダーの操作ボタン左に確保する専用矩形 | タイルに重ねず、既存の title/subtitle の省略可能幅を狭めて確保する。タイル開始位置・寸法・列数・操作ボタン位置は変更しない。満杯だと成立しない空きセル探索は採用しない。ヘッダーにも入らない極小幅では描かない |
| 詳細のサムネイル予覧 viewport | 空の矩形 | 小さい画像専用表示なので隅表示を描かない。画像の色変換は維持 |

EPUB 変換は既存 viewport 内の `egui::Window` で、独立した egui viewport は無い。
tray は OS の隠し HWND とメニューで、独立した egui viewport は無い。
静止画・音楽の既存別ウィンドウは共通描画の登録を使い、detached の述語・viewport 経路は変更しない。
native は HUD の各分岐が終わった後、同じ `run_ui` の末尾で1回描き、HUD 非表示中も残す。

clipboard の原因は、egui-winit 互換として文字 X/C/V の命令判定だけ Alt を許していたこと。
文字命令を `command && !alt` とし、native bridge と Alt の扱いを揃えた。
Ctrl+V・Ctrl+Shift+V、専用 Cut/Copy/Paste、Windows の Insert/Delete 操作とその優先順位は保持。
Windows では両 bridge の違いは専用キーと Insert/Delete の対応だけになる
(winit は他 OS の command 修飾も抽象化するため `command`、native は `ctrl` を使う)。
AltGr が Ctrl+Alt として届く場合も clipboard 命令にしない。AltGr+文字キーで文字が出ない配列では、
これまで貼り付けなどになっていたものが、ならなくなる。文字配送そのものや IME、文字入力欄の
フォーカス中に色覚操作を抑止する規則は変更しない。

追加・更新した回帰は、純粋な配置の障害物なし・単体・積重ね・非描画・短縮切替、
viewport/pass 分離、全画面の実 pill/seek/pin と右情報 panel、native の下 HUD/左右 panel/タイル、
Ctrl+Alt+X/C/V と AltGr の実キー配送。全画面は1093/640相当・倍率1.0/1.5で検査するコードを追加した。
既存仕様で pill は右情報 panel または固定 seek bar と同時に出ないため、
pill+非固定 seek+pin と右情報 panel の場合を分け、可視条件を変えていない。
既存のクリック透過・HUD 非表示/タイルでも表示が残る回帰を保持した。
小さい右下 snapshot のコードは `fullscreen_cvd_indicator_corner_dark`
(`tests/snapshots/fullscreen_cvd_indicator_corner_dark.png`、420×180)。PNG生成・目視・比較は設計担当へ引き継ぐ。

軽量確認は root と vendor/egui-winit の引数なし `cargo fmt` がともに終了コード0、`git diff --check` が成功。
範囲外の整形差分は無い。指示により cargo build/test/check/clippy、検証バイナリの作成、製品起動、git commit/branch 操作は実施していない。
追加テストは未実行で、型検査・native の局所 closure の借用・snapshot 比較を含む検証は設計担当へ引き継ぐ。

#### 描画 owner の登録漏れへの追補 (2026-11-29)

以下は実装担当の内部確認。今回の修正前について、設計担当から `478a6c247` の
cargo check 成功、関連602/602・egui-ime 32/32・egui-winit 85/85・UI snapshot 278/278成功、
`fullscreen_cvd_indicator_corner_dark.png` の生成・目視済みとの報告を受けた。
前回追加した viewport/pass のテストの map 構築は、設計担当が `.into_iter().collect()` に修正した。
これらは今回の追補前の証拠であり、以下の変更後のテスト成功や型検査の証拠にはしない。

ページ一覧では共通描画から scrollbar の実領域を除いた配置を渡しておらず、右余白10ptの表示が
右端18ptの下スクロールボタンと重なり得た。画像分析と通常補正を通らない編集用パネルも、
実描画矩形の登録が抜けていた。native の再生区間バナーは下バー直上に置かれるが、障害物に入っていなかった。
640pt幅・左 jump panel・長い章/ブックマーク名の組合せで、同じ高さへ退避した隅表示と重なり得る。
各修正は表示の可否条件を増やさず、実際に描く owner が持つ矩形から配置を登録する。

全画面のモード別の棚卸し:

| 描画する画面・部品 | 登録と判断 |
| --- | --- |
| ページ一覧 (active / readonly / passive) | 共通の `draw_dark_page_overview` から、実際の `layout.viewport()` と clip rect の交差を free として公開。右18ptの scrollbar・上下矢印と上の操作列は free の外。入口ごとの述語は追加しない |
| 通常 metadata / adjustment | 前回の登録で右・左の実 panel 幅を除外済み。各タブは同じ外枠に収まるので個々の control の追加登録は不要 |
| 画像分析 | `draw_analysis_panel` が実際に塗る右 panel rect を free から除外 |
| 表示トリム / 書き出しcrop / 分割投稿 | それぞれの描画 owner の `Area::show` が返す実矩形で左幅を除外 |
| ローカル調整 | layer 一覧の左 Area と tool の右 Area の実矩形で、free の左右を除外 |
| 消しゴム / 隠蔽加工 | 消しゴムは既存 Frame の返却実矩形、隠蔽加工は Area の返却実矩形で左幅を除外 |
| テキスト・注釈編集 | 一覧の左 Area と詳細の右 Area の返却実矩形で、free の左右を除外 |
| 3D写真 | `draw_depth_parallax_panel_with_export` が返す実 Area rect で右幅を除外。mode 判定を App 側に重ねない |
| その他の操作 (overflow) | 静止画・音楽が共用する surface の実 panel rect を障害物に追加。低い画面で退避先に重なる場合も同じ関数で扱う |
| 360度パノラマ | 下中央の高画質状態 pill (切替ボタン・編集の注意を含む) と、上中央の確認 banner の描画矩形を障害物に追加。banner も低い画面では退避先と交差し得る |
| 平面ビュー / 比較 / 連結読み / 見開き | 画像の変換・比較線・ページ枠は観察対象の canvas 内容なので、その全面を障害物にはしない。操作用の既存 panel・navigator・比較pinは各描画 owner の登録を使う |
| 音楽 / navigator / AI状態 / 読み込み | 前回の左右 panel 幅除外、下 HUD・各 navigator・状態表示の実矩形登録で包含。canvas の波形・画像自体への追加登録は不要 |
| 上バー・右上toast | 上側 chrome の個別 owner 登録は省略する。Area として描く部品は後述の一括規則で扱う |

一般の移動可能な dialog はモード専用の固定左右 panel と区別し、既定の Middle も含め後述の一括規則で避ける。
この表の「登録不要」は個別 owner 登録の省略を意味する。detached の述語・viewport の振り分けは変更しない。

native の Area / painter の棚卸し:

| 部品 | 登録と判断 |
| --- | --- |
| 再生区間 banner | `native_video_now_playing_banner` の `Area::show` が返す実矩形を障害物に追加。長い章名/ブックマーク名で大きさが変わっても、その pass の値を使う |
| perf / 中央状態表示 / チェックマーク | perf が実際に塗る panel rect、状態表示 Area の実矩形、チェックマークの実描画 rect を追加。チェックマークは原点から広がる Area の allocation 全体を障害物にはしない |
| 左右 callout / touch handle | 各 owner が実描画する rect を追加。表示する条件は owner の既存分岐だけが持つ |
| normalize の進捗 | 中央の進捗 panel の実描画 rect を追加。全面の減光や入力 shield は背景/入力遮断用なので登録しない |
| 初回 touch help | 左右・中央の案内と下端スケーリング案内の `Painter::text` が返す実文字矩形を追加。全面の減光や領域の背景塗りは登録しない |
| 左補正 panel の ComboBox / タグの右クリック menu | 拡大方法・Anime4K品質・Creative LUT の popup は panel の外へ広がり得るので、今回実際に開いて描いた popup Area の完了後の実矩形を追加。タグ menu も返る実 response rect を追加。閉じた popup の古い矩形は使わない |
| 既存の上下 HUD / strip / 左右 panel / toast / hover preview / VST3 / popup・dialog / ring | 前回の draw facts・返却実矩形で包含。下 HUD 内の dB・Lock・操作ボタン・目盛りなどを重ねて個別登録する必要は無い |
| タイル/移動中previewの画像、通常背景、減光、shield | canvas/背景または入力遮断用であり、全面を障害物にすると隅表示が常に消えるため登録しない。タイルは前回の header 専用 free を維持 |
| scan_file_navigation / 汎用hover tooltip | scan の前後移動2ボタンは登録済み下 HUD 内の同じ部品なので追加不要。汎用tooltipは下記の浮動Areaの一括規則で扱う (個々の HoverTipExt / egui の owner へは登録を足さない) |

native は `run_ui` の最初に今回の配置を初期化し、実描画 owner が加えた障害物と、既存の draw facts
から得る矩形を末尾で合流する。過去 pass の値は使わず、別の context や viewport も変更しない。

追補の回帰コード (すべて今回未実行):

- `cvd_page_overview_plugin_avoids_actual_scrollbar_and_down_button_at_640pt`:
  共通ページ一覧の実描画から CVD plugin へ。640pt・LTR/RTL・入力可否・倍率1.0/1.5で下矢印を含む scrollbar と非交差。
- `cvd_indicator_real_viewer_mode_panels_publish_their_actual_bounds`:
  `render_fullscreen_viewport` の実画面入口から分析・トリム・crop・分割投稿・ローカル調整・消しゴム・隠蔽加工・注釈・overflow の
  本番の分岐を通して plugin へ。640/1093相当・倍率1.0/1.5で実 panel と非交差。テストから配置を公開しない。
- `cvd_indicator_depth_panel_owner_registers_its_painted_bounds_before_plugin`:
  展開/縮小と長い状態文字列を、実 depth panel owner から plugin へ通す。full viewer の admission は
  `wgpu_render_state` が必要なため、その条件を変えずに補完する。GPU付き全画面経路は未検証。
- `cvd_indicator_panorama_owners_register_status_button_and_confirmation_banner`:
  640×250/614で品質切替ボタン付き状態pillと確認bannerの実描画 owner から plugin へ。
  手動の配置公開は無く、パノラマ映像の GPU 経路までは通さない。
- `native_cvd_indicator_clears_long_now_playing_banner_in_real_overlay`:
  640pt・倍率1.0/1.5・長い章名/ブックマーク名・左 panel・下バー・strip無しで実 `run_ui` を通す。
  banner の実矩形と非交差で、banner を除いた旧配置なら交差する条件も検査。
- `native_cvd_real_overlay_registers_auxiliary_painted_obstacles`:
  perf・中央状態・checkmark・左右callout・touch handle・normalize進捗・初回helpの8経路を実 `run_ui` から検査。
- `native_cvd_real_overlay_registers_open_long_lut_popup`:
  実補正 panel の LUT ボタンの描画位置を押下/解放して popup を開き、長い利用者名で panel 外に広がる
  完了後の実 Area rect の登録と隅表示との非交差を、実 `run_ui` から検査。

今回も cargo (fmt を含む)・テスト実行・製品起動・PNG生成・commit/branch 操作は行っていない。
新規 fixture の型、native の popup ID と実描画の接続を含む型検査・回帰実行は設計担当へ引き継ぐ。

#### 音楽 popup と浮動 Area を一括で扱う追補

実装担当の内部確認。今回の着手前について設計担当から、cargo check 成功、関連1303件のうち
ページ一覧1件だけが矢印の文字枠の判定で失敗し、中心判定へ修正・commit後はページ一覧64/64成功、
UI snapshot 278/278成功、cargo fmt 済みとの報告を受けた。これらは以下の追補後の検証結果ではない。

音楽の速度 popup は返る実矩形を sink に捨て、音声 menu も実矩形を表示配置へ渡していなかった。
両方の描画 owner で返る矩形を `add_indicator_obstacle` に渡す。下 HUD の外へ出る表示を HUD の矩形で代用しない。

個々の登録だけでは漏れ続けるため、`cvd_sim::collect_floating_indicator_obstacles` に一括の規則を置く。
egui の end-pass plugin と native の `run_ui` 末尾が、隅表示を描く直前に同じ関数を呼ぶ。

- 現在の viewport の Area 一覧から `Middle` / `Foreground` / `Tooltip` の実矩形を取得する。
  除外は `Background`、`miv_cvd_sim_indicator` 自身、その pass に owner が `mark_indicator_surface(ctx, layer_id)`
  で明示した固定面だけ。面積の閾値は使わない。大きな操作 Window / popup も障害物とし、上に避けられなければ描かない。
  名乗りは viewport ID ごとの一時データに pass 番号と layer の集合を持ち、現在の pass と一致する場合だけ使う。
  配置の publish とは独立しているため、同 pass の別の描画 owner が free を更新しても名乗りは失われない。
- `Memory::areas().visible_layer_ids()` は前 pass と今 pass の和集合なので、それだけでは採用しない。
  同じ viewport の `Context::graphics` の当該 layer に、この pass に描いた可視の shape があることも確認する。
  `Shape::visual_bounding_rect` に `transform_after_tessellation` を適用して clip と交差し、layer の global 変換も適用する。
  Area の実矩形にも layer の global 変換を適用する。
- 根拠: 同梱 egui の `context.rs::end_pass` は毎 pass で `GraphicLayers::drain` を呼び、
  `layers.rs::drain` は全 PaintList の shape を返却出力へ移して空にする。end-pass plugin と native の末尾はその前に動くため、
  閉じた popup の前 pass の shape は残っていない。invisible/sizing pass は `Painter::add` が Noop を置き、
  `extend` は追加しないので、描画の証拠として採用しない。公開 API だけを使い、vendor の公開 API は増やさない。

上の owner 棚卸し表に対する一括規則の被覆注記:

| 既存の owner 登録・部品 | 一括の規則で覆われるか |
| --- | --- |
| Middle / Foreground / Tooltip の操作 Window、3D写真 panel、VST3、popup/menu/combo、toast、dialog、ring の Area | この pass に描かれ、固定面として名乗っていなければ大きさによらず覆われる。owner 登録も保持する (二重登録は問題ない) |
| 音楽の速度 popup・音声 menu、native の補正 ComboBox・タグ menu | 同じ条件で覆われる。音楽の2つも実矩形の owner 登録を持たせる |
| Tooltip の汎用hover tooltip | 同じ条件で新たに覆われる。表示自身は ID で除外 |
| 分析/通常panel等の直接 painter 描画、canvas上の状態pill等 | Area ではないため、一括規則では覆われない。既存 owner 登録を使う。Middle の perf Area 自体は一括対象 |
| 全面 overlay・背景 Area | 面積では分類せず、owner が固定面と名乗る場合だけ一括対象外。前面の操作 panel・文字は除外せず扱う |
| タイルの固定ヘッダー | Middle かつ明示の固定面。既存のヘッダー内専用 free を使い、Background grid より上、Foreground popup より下を維持 |

タイルのヘッダー全体は従来 Foreground だったため、そのまま一括収集するとヘッダー内の予約済み表示場所も
障害物に含まれて消えてしまう。固定 chrome の Area を Middle へ分類し直し、現在は固定面の名乗りで除外する。grid は従来から Background なので、
grid のクリックで `move_to_top` されてもヘッダーより上がらず、タイル時は perf を描かない。
個別 ID の例外追加や、Area の面積を広げて除外条件へ逃がす方式は採らない。

追加・強化した回帰コード (今回未実行):

- `cvd_floating_areas_include_all_ui_orders_and_exclude_named_surfaces_and_indicator`
- `cvd_floating_areas_ignore_closed_popup_and_invisible_sizing_pass`
- `cvd_floating_areas_are_scoped_to_the_current_viewport`
- `cvd_indicator_music_real_buttons_open_speed_and_audio_popups_without_overlap`:
  実全画面描画から実 HUD ボタンで開く。速度1093pt・音声1093/640ptで owner 登録と plugin の非交差、
  速度 popup と旧 HUD のみ配置の交差、外側クリック後の退役も検査する。
- `native_cvd_real_overlay_registers_open_long_lut_popup` を強化:
  実 popup の owner 登録を配置コピーから除き、その pass の一括規則だけで実矩形を再収集できることを検査。
- `native_cvd_tile_header_reservation_clears_controls_and_text` を強化:
  実 grid の背景押下/解放後も固定 header が上にあり、Foreground popup は一括収集されることを検査。

build/test/check/clippy・製品起動・PNG生成・commit/branch 操作は行わず、型検査と回帰実行は設計担当へ引き継ぐ。
今回の軽量確認は、許可された引数なしの root `cargo fmt` が終了コード0、`git diff --check` が成功。
範囲外の整形差分は無い。

#### 固定面を明示する規則への変更

実装担当の内部確認。今回の変更前について、設計担当から `3da14f270` の cargo check 成功、
関連1307/1307・UI snapshot 278/278成功との報告を受けた。以下の変更後の検証結果とは区別する。
旧規則は Middle の通常 Window と画面半分以上の操作 popup を見落とすため、上記の一括規則を
明示の固定面登録へ変更した。既定 Order の Window も大きな ComboBox も、面積によらず回避する。

`mark_indicator_surface` の名乗りは viewport ID と pass 番号に閉じる。次 pass に同じ layer が
描かれても、再び名乗らなければ通常の障害物に戻る。名乗りは画像や設定の永続データには保存しない。
固定面に直接描く操作部品は `add_indicator_surface_obstacle(ctx, layer_id, rect)` で同じ宣言 owner に束ねる。
これも同 pass だけ有効で、背後の画面が後から配置を publish しても、その固定面の実操作矩形は収集時に合流する。
一般の `add_indicator_obstacle` や画面の置換規則は変更しない。

| 画面・Area / layer | 名乗りと理由 |
| --- | --- |
| 一覧 CentralPanel、selection_info | Background のため名乗り不要。保存中の管理再開・チェック解除・進捗・列挙・エラー・移動待ちの前面 Area は操作/状態 UI なので名乗らない |
| 通常の全画面・別ウィンドウの canvas、音楽の背面、ページ一覧 | CentralPanel は親の layer を継承する。native viewport の root は Background だが、egui の viewport 埋め込み fallback は `Window::from_viewport` の Middle。共通の canvas owner が実 `ui.layer_id()` で名乗る。モード分岐より前なので、通常画像・音声・動画の音声モード・分析・編集・3D写真・パノラマ・比較・連結読み・ページ一覧を同じ規則で覆う。既存 free / seek / navigator 等は維持 |
| 非アクティブ別窓の固定 snapshot / parked-live 音楽、読込待ち、移動待ち holdover、backstop、viewport-enter 待ち、native 動画起動時の黒背景 | 各 CentralPanel の描画 owner も実 layer で名乗る。Background の場合は冗長だが、viewport fallback では同じ Middle の全面 Window になる。待機や表示状態の判定・viewport の振り分けは変更しない |
| 表示トリム・crop・分割投稿・ローカル調整一覧・消しゴム・隠蔽加工・注釈一覧の固定左 Area、音楽 jump Area | 実矩形で free の左端を除外する固定面として名乗る。幅ぎりぎりでは候補が panel 右端に接し、一括 obstacle の6pt拡張だけが空き側に侵入して表示を上へ押すため。操作 popup は別 Area のまま収集する |
| 右側の tool/detail/depth Area | free の右端からさらに右余白10ptがあるため、障害物の6pt拡張と交わらない。名乗らず操作 panel として収集してよい |
| 音楽 music_modal_backdrop | 暗幕の固定面として名乗る。手前の章/ブックマーク編集・一括登録 dialog は名乗らず収集する |
| content_restore_backdrop | 暗幕の固定面として名乗る。手前の編集内容復元 Window は操作 UI として収集する |
| tq_fs_overlay | A/B比較の全面 canvas として名乗る。境界線・drag handle・情報の実矩形は同 surface の障害物に束ねる。実描画順は overlay → render_grid → plugin のため、grid の publish を跨いで保持する必要がある |
| native tile header / grid、navigation preview 背景 | 表示場所の owner が持つ固定面として名乗る。header 内の予約済み free と grid Background < header Middle < popup Foreground の順序を維持 |
| native 左 panel (Jump / Transcript / Adjustment 共通) | free の左端を供給する固定面として名乗る。短縮表示幅+10ptの境界で6pt拡張が侵入する点は静止画の左 Area と同じ。右 metadata panel は10ptの右余白で離れるため名乗らない |
| native normalize shield / touch-help 背景 layer | 入力遮蔽面・暗幕として名乗る。touch-help は現在は直接 painter layer であり Area の候補ではないが、固定面の owner に分類を明記する。中央の progress Area と案内文字は既存の操作/状態障害物を維持 |
| Window、popup/menu/combo、VST3、ring、perf、status、checkmark、callout、touch handle、上下 HUD・strip | 名乗らない。大きさや Middle/Foreground/Tooltip の違いで除外しない。canvas 上の直接 painter 描画は引き続き owner が実矩形を渡す |

境界幅の名乗りは、左右の操作内容を省略するためではなく、free から既に除外済みの固定面を二重に拡張しないためのもの。
別 Area に出る menu / ComboBox を一緒に除外する ID 規則は作らない。

今回の追加・更新回帰 (実装担当では未実行):

- `cvd_indicator_default_order_window_at_bottom_right_is_avoided_by_plugin`: 右下の実 `egui::Window` の既定 Middle と旧隅位置の交差を確認し、plugin が上へ避けて表示することを検査。
- `cvd_indicator_surface_declaration_expires_at_the_next_pass`: 同じ実 Area を次 pass に名乗らず描くと障害物に戻ることを検査。
- `cvd_floating_areas_include_all_ui_orders_and_exclude_named_surfaces_and_indicator`: 旧半分以上除外の検査を更新し、Middle と半画面の Foreground は収集、明示固定面・Background・表示自身だけ除外する。
- `cvd_floating_areas_are_scoped_to_the_current_viewport`: 同じ layer ID・同じ pass 番号でも、親の名乗りが子 viewport に漏れない場合を追加。
- `cvd_actual_render_grid_keeps_indicator_visible_over_background_panels`: 空/80件・Thumbnail/Details・倍率1.0/1.5で、実 `render_grid` から plugin まで通して表示ありと実文字1行を検査。
- `cvd_indicator_avoids_real_creative_lut_popup_larger_than_half_the_viewport`: 製品と同じ Creative LUT ComboBox owner を60件の長名で実際に開き、半 viewport 以上の実 popup・旧隅位置の交差・現在の非交差または非描画を検査。
- `cvd_indicator_real_left_panels_keep_the_compact_width_boundary_at_the_bottom`: 実全画面入口の trim/erase/conceal で短縮幅ぎりぎりの左境界でも表示が下端に残ることを検査。
- `cvd_thumb_quality_surface_keeps_controls_across_the_later_real_grid_publication`: 実 TQ 比較 → 実 grid → plugin の順で、5つの操作/情報矩形が残り表示も描かれることを検査。
- `native_cvd_short_indicator_remains_visible_at_left_panel_width_boundary`: native の実左 panel の右に短縮幅+10ptを確保した実 overlay で、短縮1行と表示ありを検査。浮動 Area として戻すと配置不能になる境界も固定する。
- 既存の全画面/別窓・音楽の回帰は、十分な1093pt・1.0倍の通常状態で表示ありを明示。音楽の暗幕と手前editorの分類も検査する。
  ページ一覧は既存の640pt回帰が表示ありと実文字1行を検査している。
- `native_cvd_real_overlay_registers_auxiliary_painted_obstacles` は navigation preview の背景除外・normalize shield 除外と表示ありを追加。
  `native_cvd_tile_header_reservation_clears_controls_and_text` は同じ Middle の未宣言 Area が収集され、実 header だけ名乗りで除外されることを検査する。

build/test/check/clippy・製品起動・PNG生成・commit/branch 操作は行っていない。
今回の型検査と追加回帰の実行、実寸・実文字の確認は設計担当へ引き継ぐ。
軽量確認は引数なしの root `cargo fmt` が終了コード0、`git diff --check` が成功。
範囲外の整形差分は無い。

#### viewport 埋め込み fallback の全面 Window の名乗り漏れ

実装担当の内部確認。設計担当から `c30fb2f34` と未コミットの診断出力追加について、cargo check 成功、
関連1345件中1件失敗・UI snapshot 278/278成功との報告を受けた。失敗は
`cvd_indicator_music_real_buttons_open_speed_and_audio_popups_without_overlap` の速度 popup・1093pt幅で、
plugin の障害物に `[[0,0]-[1083,604]]` の全面 Area が加わり表示不能になったもの。

原因の owner は、同梱 egui の `Context::show_viewport_immediate` → `show_embedded_viewport` →
`Window::from_viewport` が作る Middle の Window (`Id::unique(fullscreen_viewport_id())`)。
backend に immediate viewport renderer が無い場合、または `embed_viewports` が true の場合にこの経路になる。
`CentralPanel::show_inside_dyn` は親から layer を継承するため、「CentralPanel は常に Background」という
前回の棚卸しが誤りだった。速度 popup の owner 登録自体は正しく、重複登録も今回の原因ではない。

共通全画面の CentralPanel がモード分岐前に固定面として名乗るよう修正した。
同型の owner は上表の通り、非アクティブ snapshot / parked-live 音楽、読み込み、移動待ち holdover、
backstop、メインの viewport-enter 待ち、native 起動時黒背景にもあり、それぞれの描画 owner に宣言を追加した。
音楽の音源種別・解析待ち・popup 閉鎖後・編集 modal の違いは同じ canvas owner を通り、
別窓の parked-live 音楽は別の CentralPanel owner で包含する。独立した操作 Window / popup は引き続き名乗らず収集する。
その他の全画面モードにも共通 owner を迂回する未宣言の全面 Area はコード棚卸しでは見つからなかった。

回帰コード (今回未実行):

- `cvd_indicator_music_real_buttons_open_speed_and_audio_popups_without_overlap`:
  実 fallback Window が Middle に存在し、popup 開閉の両方で障害物に含まれず、表示が描かれることを検査する。
  owner の配置へ一括収集した結果と plugin の結果は、free と障害物の集合として比較する。
  popup の二重登録を許容し、閉じた popup が一括収集にも残らないことを検査する。
  設計担当が追加した失敗時の speed・width・popup・owner・plugin の診断出力は保持した。
- `cvd_indicator_real_viewer_fallback_window_is_a_surface_across_modes`:
  実全画面入口 → 実 `Window::from_viewport` → plugin を通し、通常・分析・trim・crop・SNS分割・
  ローカル調整・消去・隠蔽・文字・overflow の10モードで全面 Window の除外と、実表示あり・文字1行・非交差を検査する。

detached の述語・viewport の振り分け、free の計算、一括収集の判定自体は変更していない。
今回の変更後の型検査・テスト実行は設計担当へ引き継ぐ。
引数なしの root `cargo fmt` は終了コード0、`git diff --check` は成功。範囲外の整形差分は無い。

### 10.11 サブ PC 指摘の対応のレビューと検証 (設計担当、2026-11-29)

指示書: [docs/briefs/codex-cvd-931-indicator-brief.md](briefs/codex-cvd-931-indicator-brief.md)。作業は master `7bac38335` に揃えた cvd-sim-931 の上。
独立の実装レビュー (GPT-6.1 Sol / xhigh、read-only、実装者とは別のセッション `01a22331`):

| 回 | 対象 | 判定 | 指摘と対応 |
| --- | --- | --- | --- |
| 1 | 26e22b331 + 478a6c247 | ACCEPT with changes | P2 ページ一覧のスクロール列、P2 画像分析・表示トリム等のパネル未登録、P2 native の再生区間バナー → 920bcf223 で各 owner から登録 |
| 2 | 920bcf223 | ACCEPT with changes | P2 音楽表示の再生速度 popup・音声 menu → 3da14f270。popup を見つけるたびに登録する形をやめ、この pass に描かれた浮いた層を一括で障害物にする決まりを置いた |
| 3 | 3da14f270 | ACCEPT with changes | P2 Order と面積による除外が既定 Order の Window と大きな popup を取りこぼす → c30fb2f34 で除外を「名乗った面」だけにした。設計担当の実行で音楽のテストが落ち (全画面の fallback Window が名乗っていなかった)、b85cc715f で直した |
| 4 | b85cc715f | **ACCEPT** | 指摘なし |

設計担当の検証 (すべて `run-heavy.ps1` 経由、b85cc715f):

| 対象 | 結果 |
| --- | --- |
| `cargo check -p mimageviewer --bin mimageviewer-core` | 成功 (途中で設計担当がテストのコンパイルエラー 1 件を修正: viewports の HashMap の作り方) |
| egui-ime / vendor egui-winit | 32/32、85/85 成功 (26e22b331) |
| 本体の関連 filter (CVD・clipboard・表示・各パネル・ページ一覧・音楽・native など) | 1346/1346 成功。途中の失敗 2 件 (ページ一覧の「↓」の文字の枠の判定 → 中心で判定、音楽の fallback Window → 名乗り) は上のとおり直した |
| UI スナップショット (`--test integration` の ui_snapshot と本の構成エディタ) | 278/278 成功。新しい `fullscreen_cvd_indicator_corner_dark.png` は設計担当が生成して目視 (1 行で、ページ番号の上に出る) |
| 本体 lib 全件 (`test-lib-full.ps1`、入力の共通部分 egui-ime を変えたため) | 22,130/22,130 成功 (b85cc715f。走行中に本書だけを編集したため、成功の再利用の記録は残っていない) |

サブ PC の追加の観測への判断 (コードの確認から。実機での裏付けは無い):

- 一時停止中に明るさを動かした直後に動画の左パネルが隠れた件: 色覚の差分は、ポインタ位置・端ホバーのラッチ・左パネルの状態に触れていない。
  ログの `request presenter recover reason=external-return` は、前面が mIV 以外へ移ってから戻ったときの前面の復旧 (`src/app/native_video.rs`)。
  端ホバーのパネルは、ポインタが外れる (MouseLeave 等) とラッチが落ち、開き直すには画面左端 5% の帯へ寄せる必要がある。
  観測 (パネルの位置に置いたままでは出ず、左端へ寄せると出た) はこの既存の動きと合う。画面を操作するツールが前面を取ったことが考えられるが、未確認。
- 一時停止中の `audio packet send still waiting` / `audio_tx send blocked`: §1.923 として別のセッションが扱っているので、ここでは扱わない。

## 11. 実機確認の手順 (案、利用者またはサブ PC)

確認用の版: `.\scripts\build-dev.ps1` の版 (dev-runtime は release を継ぐので、debug assertions なしの条件になる)。
初回のサブ PC 観測は §10.10。今回の重なり・貼り付け修正後の見え方は未確認で、以下の「期待」はコードと設計からの見込み。

| # | 操作 | 期待 |
| --- | --- | --- |
| 1 | 一覧で Ctrl+Alt+V | 窓全体 (サムネイル・パネル) の色が変わり、右下に「色覚シミュレーション: 2 型 100%」が出る。通知が出る。もう一度で元に戻る |
| 2 | 画像を全画面で開き、左パネルのフィルタ欄で型を 1 型・3 型・1 色覚に変え、程度を 50% にする | 表示がすぐ変わる。1 色覚では程度のスライダーが無効。保存・書き出し・コピーした画像には入らない (Ctrl+S で保存した画像を別のソフトで見て、色が元のままであること) |
| 3 | 見開き・連結読み・比較 (X → Shift+C のワイプ)・360° の画像で ON | どの表示でもかかる |
| 4 | F12 の別ウィンドウを出して ON/OFF | 両方の窓で同時に切り替わる |
| 5 | 動画を全画面で再生しながら ON/OFF、拡大方法を変える、ズームする | 映像・背景の余白・上下のバーやタイル一覧の画像も変わる。半透明の HUD の背景は少し違って見えてよい (近似) |
| 6 | 動画を一時停止 → Z → Z (音声モードを往復、再生しない) → 型を変える | 止まった画面がすぐ描き直される (§1.933 の修正の確認を兼ねる) |
| 7 | ON のまま窓の寸法を変える・全画面を閉じて開き直す | 表示が崩れない、かかったまま |
| 8 | mIV を終了して起動し直す | オフで始まる。左パネルの型・程度は前回の値 |
| 9 | 文字入力の欄 (検索欄など) にフォーカスがあるときに Ctrl+Alt+V | 切り替わらず、貼り付けも起きない。Ctrl+V と Ctrl+Shift+V は貼り付けになる |
| 10 | ON・2 型 50% で、静止画の全画面 (ページ番号とシークバーを出す、右の情報パネルを開く、比較ピン)、動画の全画面 (下の HUD を出す、タイル一覧、再生速度の選択を開く)、音楽表示、F12 の別ウィンドウ、窓幅を狭めた一覧 | 表示は 1 行のまま、ページ番号・ボタン・dB・音量・popup と重ならない (その上へ避ける)。入る場所が無いときは短い表記「色覚 2型 50%」になるか、表示されない |

- 型の循環・型ごとの操作は、操作カスタマイズでキーを割り当てたときだけ確かめる (既定のキーなし)。
- 性能 (§5.4.4) は perf ログで ON/OFF の frame の間隔を比べる。許容値は計測を見て利用者と決める。
