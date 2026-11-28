# 色覚の多様性の見え方シミュレーション (§1.931) — 調査と設計

- 状態: **調査・設計 (2026-11-28)。独立レビュー R1・R2 (ACCEPT with changes) を反映済み、R2 の反映分は未レビュー。仕様は 2026-11-28 に利用者の委任で決定 (§6.1)。実装は未着手**。v5.9.0 の次が目安。native 動画の出力経路と配送の表は、実装の前に足して再レビューを受ける。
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
| (3) native 動画の映像と背景色 (D3D11) | 動画のフレームと、映像の外の背景色の surface | 映像は**表示解像度の映像が確定した後** (grade → パノラマ / リサンプルの後) の最後の pass。背景色は変換した色で塗る |

- (1) と (2) の変換 pass は `vendor/egui-wgpu` に 1 つの関数として置き、両方から呼ぶ (同じ WGSL)。
  (3) は同じ式の HLSL。CPU の参照関数 (§7 段 1) と 3 つの結果を一致させる。
- HUD の部品 (ボタン・文字) も含めて全部変換する。画像だけを選んで除外する規則は作らない
  (除外を作ると、タイルやプレビューのような画像まで漏れる)。

#### 5.4.1 状態の受け渡し

- **持ち主は App の 1 か所** (`CvdSimState`: 型・程度・ON/OFF)。毎フレーム、変換の snapshot
  (2 行列 + 法線、OFF なら無し) を作る。
- (1) へは `egui::Context` の data (`presented_pass` が使っているのと同じ仕組み) に snapshot を置き、
  `Painter` が paint のたびに読む。eframe の公開 API は増やさない。
- 状態が変わったら、**全 viewport に再描画を要求**する (休止中の別ウィンドウも含む)。
- (2)(3) へは、`SetVideoGrade` とは**別の命令** (例: `SetDisplayColorTransform`) で渡す (R2 レビュー)。
  - 理由: 今の送信側 (`src/app/native_video.rs` の `sync_native_video_grade`) は前面の `fullscreen_idx` の
    プレイヤーだけを更新する。停止中の再提示の判定 (`src/video/mod.rs`) は補正と LUT の差分だけを見ており、
    同じ判定に混ぜると grade 用の準備済み拡縮状態の失効まで起きる。CVD はリサンプルの後なので、
    拡縮の準備を失効させる必要は無い。
  - 送り先: **存在するすべての native output** (別 context のプレイヤーを含む。
    `src/app/viewer_context_registry.rs` が持つ一覧から)。新しく作る output は作成時に現在の snapshot を受け取る。
  - 受け取った presenter は、snapshot が変わったときだけ、停止中でも最後のフレームと overlay を描き直す。
    grade の snapshot を送り直しても CVD は変わらない (別の命令なので、互いに上書きしない)。
  - 実装の前に、この配送と描き直しの経路を (3) の出力経路の表 (§5.4.3) と合わせて本書へ足し、
    再レビューを受ける。
- 画像の cache・世代・保存には何も渡さない (変換は描画器の中だけ)。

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
- MSAA を使う場合は、resolve 先を中間テクスチャにする。
- **中間テクスチャの寿命**: viewport ごとに持つ。寸法の変更で作り直す。OFF にした時、viewport を
  削除した時、surface を作り直した時、既存の GC で viewport が消えた時に解放する。
- 作れなかったときは、既定の割り切り (ログ + 通知) でシミュレーションをオフに戻す。

#### 5.4.3 (3) 動画の映像

- 今の順序は `grade (色調・Creative LUT) → パノラマ / リサンプル (Lanczos・Anime4K など) → 表示`
  (`render_core.rs`)。変換は非線形 (復号・半平面の選択・切り詰め) なので、補間の前後で入れ替えられない。
  したがって**リサンプルの後、表示へ出す最後の pass** に入れる。色調・Creative LUT の位置は変えない。
- 映像を表示解像度にしないで出す経路 (直接コピー、DComp に拡縮を任せる経路、パノラマ) が残っている場合、
  ON の間は表示解像度で mIV が最後の pass を描く経路に寄せる。経路の棚卸しと「1 回だけかける条件」は
  実装の前に `render_core.rs` から表にして本書へ足す (§7 段 4)。
- grade の pipeline は初期化時に作られている (`render_core.rs` の `VideoGradePipeline::new`)。
  §4.3 の「補正が有効なときだけ作られる」は誤りで、R1 で訂正した。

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
7. **native 動画の半透明の部分の近似** (§5.4): surface ごとに変換するので、HUD の半透明の背景が映像に
   重なる所などはわずかに厳密な結果と違う。この近似でよいか (推奨は「よい」。厳密にする方法が無い)。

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
| 7 | **native 動画の半透明の部分は surface ごとの変換の近似でよい** | 合成後の画素を mIV が読めず、厳密にする方法が無い。差が出るのは半透明の HUD が映像に重なる所だけ |

仕様の補足 (調べた製品との違いを含む):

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
