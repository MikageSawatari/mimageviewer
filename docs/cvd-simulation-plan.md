# 色覚の多様性の見え方シミュレーション (§1.931) — 調査と設計

- 状態: **調査・設計 (2026-11-28)。実装は未着手、利用者の判断待ち**。v5.9.0 の次が目安。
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
  かける場所は、補正パイプラインではなく**窓の描画の最後** (egui の描画を一度別のテクスチャへ描き、
  画面へ写すときに色を変える 1 pass)。動画の native presenter だけは別の描画なので、
  既存の動画の色の段 (`video_grade.hlsl`) の最後に同じ行列を足す。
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
- 青錐体 1 色覚は定まった生理モデルが無いので入れない。
- 判断 6 は、3 型を Brettel にするこの案でよいか (Machado の 3 型の表は DaltonLens が不正確と注記している)。

### 3.4 数値の出所とライセンス

- Machado 2009 の表: 論文の公開ページ (https://www.inf.ufrgs.br/~oliveira/pubs_files/CVD_Simulation/CVD_Simulation.html)
  の Table 1。ページにライセンスの記載は無い。論文が公開した数値データで、Chromium (BSD 系)・Firefox (MPL)・
  DaltonLens (MIT) が論文を引用して使っている。mIV でもソースのコメントと第三者表記に論文の引用を残す
  (法的な判断ではない。気になる場合は判断を利用者に仰ぐ)。
- Brettel 1997 の 3 型の前計算値: libDaltonLens (https://github.com/DaltonLens/libDaltonLens、Public domain / Unlicense)。
  導出は DaltonLens-Python (MIT) でも確かめられる。実装時はテストで論文の手順から再計算し、値の一致を確かめる。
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
  egui の窓の描画には含まれない。色の段 `VideoGradePipeline` は、補正が 1 つでも有効なときだけ
  作られる全画面 pass で、色調と Creative LUT をかける。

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
| 書き出し・コピー・Ctrl+E・キャプチャ | 入る (補正と同じ合成順) | 表示 cache を使うキャプチャには入り得る。Ctrl+E には入らない。経路ごとに外す判断が要る | 入らない | 入らない (窓の描画にしか無い) |
| サムネイル・一覧 | 入らない (LUT はサムネイル対象外) | 入らない | 入らない | **入る** (窓全体) |
| 全画面の静止画・見開き・連結 | 入る | 入る | paint の入口ごとに対応 (単頁・見開き・連結・遷移・holdover・detached snapshot・backstop) | 入る (1 か所) |
| 比較 (ピン・ワイプ・差分)・360°・3D 写真・魚眼 | 比較の両側は各ページの補正次第。360° settle 等は既存の規則 | final を使う経路だけ | callback 所有の経路 (比較・パノラマ) は別対応 | 入る |
| ZIP/PDF | 通常のページと同じ | 同じ | 同じ | 区別なし |
| 動画 | 動画の補正にも LUT がある (`video_adjustments`) ので選べる。ただし静止画とは別の設定 | 別途 | 別途 | native presenter の色の段に同じ行列を足す (§5.4) |
| 補正パイプラインの位置 | カラー化の後・ポストフィルタの前 (LUT の位置)。**ポストフィルタより前**になる | 最後 | 最後 | 最後 (UI も含めて最後) |
| GPU シェーダか | 静止画は CPU (17³ 表)、動画は GPU | CPU。切り替えのたびに final composite を作り直し、カラー化等の重い段も走る | GPU | GPU (全画面 1 pass、ON の間だけ) |
| cache・世代・先読み | LUT の既存の扱いに乗る | `FinalCompositeKey` に入れる。切り替えで先読み済みの完成画像がすべて外れ、holdover・nav lock と組み合わさる | resampler cache の key に入れる | **関わらない** |
| 消しゴム・隠蔽・分析中 | `post_filter_bypassed` で外れる | バイパスとの組み合わせを決める必要 | 同左 | 編集中も効く (編集の見やすさより「見え方の確認」を優先。必要なら OFF にする) |
| 複数ウィンドウ・F12 | ページごと | context ごとの cache | context ごと | 全窓で同じ 1 つの状態 (窓ごとの状態は持たない) |
| Remote | Remote も Creative LUT を適用するので、そのページは Remote でも変わる | 入らない | 入らない | 入らない (PC の窓だけ) |
| MCP | 補正の一部として扱われる | 設定を足すなら持ち運び表に分類 | 同左 | 同左 (対象外に分類、§5.6) |
| 精度 | 17³ の表の補間。適用量は sRGB 上の線形混合で、程度の近似になる | 正確 | 正確 | 正確 |
| 規模 | 小 (組み込み LUT の追加 + テスト) | 中〜大 (cache 規則の追加) | 大 (paint 入口の数) | 中 (vendor の描画 1 か所 + 動画シェーダ + UI + KeyAction)。vendor を変えるので全件テストの対象 |

### 5.3 推奨: 案 B3

**表示だけの校正**として、窓の描画の最後にかける。

1. **状態**: アプリ全体で 1 つ。
   - 型: オフ / 1 型 / 2 型 / 3 型 / 1 色覚。程度: 10〜100% (10% 刻み、1 色覚では使わない)。
   - 型と程度は `Settings` に保存する (次に ON にしたときに同じ設定で始まる)。
   - **ON/OFF は保存しない**。起動時は必ずオフ。色がおかしいと思ったら実は ON だった、を避ける。
   - ON の間は窓の隅に小さな表示 (例: 「色覚シミュレーション: 2 型 100%」) を常に出す。
     利用者が補正の結果と取り違えないため。この表示自体もシミュレーションの対象になるが問題ない。
2. **操作**:
   - 静止画の左パネル (画像補正パネル) のフィルタ欄に「色覚シミュレーション (表示のみ)」の欄を置く。
     「縮小時のなめらかさ」と同じ全体設定の扱いで、ページの補正ではないことを欄の中に書く
     (「保存・書き出し・コピーには含まれません」)。
   - `KeyAction` を足す: `ViewCvdSimToggle` (ON/OFF、最後に選んだ型で)、`ViewCvdSimCycle`
     (オフ → 1 型 → 2 型 → 3 型 → 1 色覚 → オフ)、型ごとの直接指定 (既定キーなし)。文脈は `Global`
     (一覧でも全画面でも使う)。既定キーは実装時に既存の既定と競合しないものを検査して決め、
     利用者に確認する。native 動画の全画面でも presenter から転送する。
   - 動画の左パネルにも同じ欄を出すかは判断 3。
3. **比較**: 第 1 段はトグルキーで切り替えて見比べる (Chrome・Photoshop と同じく、並べて表示はしない)。
   並べて表示 (窓の左右で切り替える等) は需要が出てから。既存の比較 (ピン・ワイプ・差分) とは独立で、
   比較の両側に同じシミュレーションがかかる。
4. **かける場所**: §5.4。
5. **保存・書き出し**: 入らない。キャプチャ・Ctrl+E・コピー・製本・Remote・サムネイルの保存物は
   変わらない (窓の描画にしか無いため、外す処理も不要)。

### 5.4 描画の変更 (案 B3 の中身)

- `vendor/egui-wgpu` の `paint_and_update_textures_impl` で、シミュレーションが ON の viewport は
  egui を surface ではなく**同じ寸法・形式の中間テクスチャ**へ描き、全画面三角形の pass で surface へ
  写しながら色を変える。OFF のときは今と同じく surface へ直接描く (追加の費用なし)。
- 色の変換は fragment shader で、`sRGB → 線形 → 行列 (§3.3 の 2 行列 + 法線で選ぶ) → 0〜1 に切り詰め → sRGB`。
  1 色覚は線形の BT.709 輝度 (Y = 0.2126R + 0.7152G + 0.0722B) を 3 チャンネルへ入れる行列にする。
  行列は App 側で型と程度から作り、uniform で渡す (型による分岐をシェーダに持たない)。
  alpha は変えずにそのまま写す (透過の窓があるかは実装時にコードで確かめる)。
- 中間テクスチャは viewport ごとに持ち、寸法変更で作り直し、OFF にしたら解放する。4K で約 33 MB。
- 既存のスクリーンショットの経路 (`CaptureState`) との関係: スクリーンショットは**シミュレーション前**の
  画像を返す (テストのスクリプト用。製品の機能では使っていない)。実装時に両方が同じフレームで
  要求された場合の順序を 1 か所で決める。
- MSAA の resolve 先を中間テクスチャにする (mIV が MSAA を使う場合)。
- `presented_pass` (提示した pass 番号の記録) と frame 診断は、surface への提示の後に従来どおり進める。
- 動画: `VideoGradePipeline` の pixel shader の最後に同じ行列の段を足す。シミュレーションが ON なら
  他の補正が無くても色の段を作る (今の「補正が 1 つでも有効なとき」の条件に加える)。
  動画の HUD (presenter が別の egui context で描く) にはかからなくてよい。
- 窓ごとの状態は持たないので、detached viewer の述語・viewport の振り分けには触れない
  (CLAUDE.md の detached リワーク中のルールの対象外。描画器がすべての viewport に同じ uniform を使う)。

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
2. **シミュレーション結果を画像として保存・書き出ししたい需要はあるか**。あるなら案 A
   (組み込み LUT の追加) を別に小さく足す。無ければ作らない。
3. **動画にもかけるか**。かけるなら native presenter の色の段に足す (規模は小さい)。動画の左パネルにも
   同じ欄を出すかも合わせて決める。キーでの切り替えは動画でも効くようにする。
4. **起動時は必ずオフ、ON の間は隅に表示**、でよいか (型と程度は保存する)。
5. **既定のショートカット**: 実装時に空いているキーを検査して候補を出す。トグル 1 つに既定キーを付け、
   型の循環と直接指定は既定キーなし、でよいか。
6. **3 型 (T) を Machado のままにするか、Brettel 1997 にするか** (§3 の比較を受けて)。

## 7. 実装の段と検証 (案 B3 の場合)

| 段 | 内容 | 検証 |
| --- | --- | --- |
| 1 | 行列の生成 (`cvd_sim` モジュール): 型・程度 → 3×3。Machado の表の補間、1 色覚の輝度 | 程度 0% で単位行列、100% で論文の表と一致、10% 刻みの中間の補間、白・黒・灰色が変わらないこと |
| 2 | vendor egui-wgpu の中間テクスチャと変換 pass | WGSL の結果と CPU の参照関数の一致 (GPU テストの group)。OFF で今と同じ画素 (既存のスナップショット) |
| 3 | 設定・UI (フィルタ欄)・`KeyAction` (`ini_name` / `context` / `trigger` / `default_chords` / `ALL_ACTIONS` / `docs/keymap.ini.default`)・隅の表示 | keymap の既存の検査 (競合・一覧)、設定の持ち運び表の分類テスト、UI のスナップショット (フィルタ欄の見た目が変わるので更新)、1093×614 で欄が収まること |
| 4 | 動画 (判断 3 が「かける」の場合) | grade シェーダの参照一致、ON で色の段が作られること |
| 5 | 文書: マニュアル・製品ページ・keymap-spec・display-pipeline・preset-and-adjustment | `python scripts/check_ui_glyphs.py`、`python scripts/check_site_cards.py` |

- vendor の egui-wgpu を変えるので、ブランチでも本体 lib 全件を流す (CLAUDE.md「テストの段階分け」の例外)。
- 実機の確認 (利用者): 一覧・全画面・見開き・動画で ON/OFF、窓の寸法変更、F12 の別ウィンドウ、
  ON のまま全画面を閉じる・開く、起動し直すとオフであること。
- まれな失敗は既定の割り切り (ログ + 通知)。中間テクスチャを作れないときは、シミュレーションを
  オフにして通知する。

## 8. 公開文書の言い回し (案)

- 機能名は「色覚シミュレーション」。説明は処理内容で書き、医学的な判定や「〜に見えます」の断定は避ける
  (例: 「1 型・2 型・3 型の色覚や、色の区別がつきにくい場合の見え方を、表示だけで再現します。
  見え方には個人差があり、目安としてお使いください」)。
- 「色盲」「色弱」は使わず、「色覚の多様性」「〜型の色覚」とする。

## 9. 独立レビューの記録

<!-- REVIEW_LOG -->
