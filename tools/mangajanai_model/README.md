# MangaJaNai 追加モデルの資産作成

モデルと TensorRT エンジンの配布資産を作る開発用の道具。Python の資産作成は公開処理・製品の起動・ネットワーク取得を行わない。
`compare_upscale.py` と `make_compare_html.py` は別の評価用の道具である。

## ONNX モデル

Python 3.10以降と `requirements.txt` の依存物を使う。元アーカイブと2つのLICENSEは
[設計書 §4.3](../../docs/mangajanai-925-plan.md#43-結果-2026-11-28利用者の了承を得て実施) の固定値と照合する。
14個のモデルの名前・大きさ・sha256、通常ファイルであることを確かめ、ONNXのバイト列は変更しない。
出力先は新規または空のディレクトリにする。出力は14個のONNX、2つのLICENSE、NOTICE、indexの18ファイル。
アプリ内の取得対象はindexを除いた17ファイルで、全ファイルのlicense文字列に来歴を記す。

```powershell
python -m pip install -r .\tools\mangajanai_model\requirements.txt
python .\tools\mangajanai_model\build_mangajanai_addon.py --archive 'G:\home\mimageviewer-mangajanai-assets\v1\download\MangaJaNai_V1_ONNX_fp16.7z' --license '<現在のLICENSEのパス>' --tag-license '<タグ1.0.0のLICENSEのパス>' --output .\target\mangajanai-addon
python .\tools\mangajanai_model\build_mangajanai_addon.py --verify-assets .\target\mangajanai-addon
python -m unittest discover -s .\tools\mangajanai_model -p test_build_mangajanai_addon.py
```

単体テストは `tempfile.TemporaryDirectory` に小さな偽の7zを作り、固定値をテスト内だけで差し替える。
実モデルは使わない。Python 3.13のWindows版で管理された実行環境からtempfileにアクセスできない場合は、
通常の共有runnerで上のコマンドを実行する。

公開前の配置はmImageViewerを閉じてから、明示した試験用データフォルダへ行う。
既存のMangaJaNaiディレクトリがある場合は上書きしない。削除予約の印を解除する処理も行わない。

```powershell
.\scripts\install-local-mangajanai-addon.ps1 -Source .\target\mangajanai-addon -DataDir .\target\mangajanai-test-data
```

計測は、具体モデルとONNXのパスを組にした `--model-path MODEL=PATH` を繰り返して指定する。
`--models` に指定したMangaJaNaiにもそれぞれ明示パスが必要。アドオンの走査・削除・予約印には触れない。
`bench_ai` は既存どおり `dev-tools` feature付きで作る開発用バイナリである。

```powershell
.\target\release\bench_ai.exe --image '<入力画像のパス>' --model-path 'mangajanai_2x_1200p=G:\models\2x_MangaJaNai_1200p_V1_ESRGAN_70k_fp16.onnx' --runs 3
```

このセッションでは製品・計測バイナリの起動とRustのビルド・テストは行わず、共有runnerへ引き継ぐ。
Releaseの作成・公開手順は [公開チェックリスト](../../docs/release-checklist.md#白黒漫画モデルの公開初回モデル更新時) を参照する。

## TensorRT エンジンの配布資産

[設計 §3・§6・§7.5](../../docs/mangajanai-trt-948-plan.md) の別アドオン `mangajanai-trt-v1` を作る。
元の `mangajanai-model-v1` は変更しない。作業フォルダと取得キャッシュは repository の外に置き、
`setup-tensorrt-pack.ps1` の `-TargetDir` と `-CacheDir` を必ず明示する。
`-TargetDir` を省略すると実データの `%APPDATA%\mimageviewer\tensorrt` に書き込むため、この作業では省略しない。
setup は NVIDIA / NuGet から取得する。builder resource を含む DLL と取得キャッシュ、エンジンの作業物、
summary、ログは repository・本体・ポータブル zip・Store 配布物・高速化パックに含めない。

以下は公開担当が実施する手順。エンジン作成は RTX 4090 の隔離環境で行い、製品 exe / worker は使わない。
作成候補の `engines` と資産出力の `release` は新規または空にする。計測には別のキャッシュを使い、候補を書き換えない。

```powershell
$trtWork = 'G:\home\mimageviewer-mangajanai-assets\trt-build'
.\scripts\setup-tensorrt-pack.ps1 -TargetDir "$trtWork\data\tensorrt" -CacheDir "$trtWork\cache"
cargo build --release --features dev-tools --bin build_mangajanai_trt
.\target\release\build_mangajanai_trt.exe --data-dir "$trtWork\data" --onnx-dir '<検証済みの14個のONNXのフォルダ>' --out "$trtWork\engines"
python .\tools\mangajanai_model\build_mangajanai_trt_addon.py --engines "$trtWork\engines" --license '<現在のLICENSEのパス>' --tag-license '<タグ1.0.0のLICENSEのパス>' --output "$trtWork\release"
python .\tools\mangajanai_model\build_mangajanai_trt_addon.py --verify-assets "$trtWork\release"
python -I -m unittest discover -s .\tools\mangajanai_model -p test_build_mangajanai_trt_addon.py
```

`--engines` は `build-summary.json` とエンジン・profile を置いた `build_mangajanai_trt` の出力先。
builder の `--tile` は廃止し、具体モデルから 2 倍 512 / 4 倍 256 を決める。summary は全体の `tile` を持たず、`models` の各行に `tile` を記す。
14 種の元 ONNX の名前・bytes・sha256、engine/profile の固定対応表、実ファイルの bytes/sha256、
FP16・各モデル行のタイル (2 倍 512 / 4 倍 256)・AMPERE_PLUS・builder opt level 3・pack v3 の版を照合してから資産を作る。旧形式の summary は拒否する。
作者の 2 つの LICENSE も ONNX アドオンと同じ固定値に照合する。
出力は改名・変更しないエンジン 14 個と profile 14 個、`LICENSE`、`LICENSE-1.0.0`、`NOTICE`、
`mangajanai-trt-index.json` の **32 ファイル** (index の取得対象は 31 ファイル)。
ONNX、DLL、`build-summary.json` は出力に入れない。`--verify-assets` は資産の集合と index の構成・bytes/sha256 を検査し、
生成時と同じ LICENSE / NOTICE も照合する。

NOTICE には作者とライセンスの来歴、元アーカイブと 14 個の元 ONNX の sha256 と各エンジンの対応、
TensorRT / ORT の版・FP16・入力 (2 倍は `1x3x512x512`、4 倍は `1x3x256x256`)・対象 GPU、再学習・重みの変更なしと計算精度の差を記す。
NVIDIA については TensorRT で生成し実行には NVIDIA の条件で配布される高速化パックが要る事実だけを記す。
`NOTICE-NVIDIA.txt` や mIV 側の追加ライセンス・利用制限は加えない。

公開前の local HTTP による取得から表示までの確認と、公開後の再取得は
[エンジン公開チェックリスト](../../docs/release-checklist.md#白黒漫画モデルの-tensorrt-エンジンの公開初回エンジン更新時) に従う。
Release は利用者の了承後に公開担当が作成する。Python テストは偽の小さな資産を一時フォルダに作り、GPU・実モデルを使わない。

## 推論の回帰テスト用 fixture

推論分岐の回帰テスト用の合成モデルは `src/ai/upscale/fixtures/resize_{fp16,f32}_{2x,4x}.onnx` の4個。
学習済み重みや実画像は含まず、fp16は各412 bytes、f32は各319 bytesである。
RGB 3チャンネル・動的な高さと幅の入力をnearestで2倍または4倍にするだけのグラフで、opsetは17、IRは8。
fp16モデルの入出力はFLOAT16のまま、CPUで確実に扱えるようResizeの前後にFLOAT32へのCastとFLOAT16へのCastを置く。
以下の道具で作成した。生成時にONNXの構造検査を行い、推論は行わない。

```powershell
python -m pip install onnx==1.21.0
python .\tools\mangajanai_model\generate_inference_fixtures.py
```

libの `ai::upscale::mangajanai_cpu_tests` は既存runtimeテストと同じくテスト子プロセスへORTのグローバル状態を隔離し、
`vendor/ort/onnxruntime.dll` を `ort::init_from` で直接ロードしてCPU EPだけを登録する。
製品のdata_dir・DLL展開・GPU EPは使わず、既存のGPUテストグループの対象外とする。
セッションの入力型は製品と共通のキャッシュ項目の生成処理でONNXから読み取る。
入力変換・出力抽出・実タイル推論でfp16の丸めとf32の値・借用を検査し、実際の倍率検出と `SCALE_CACHE` も検査する。
セッションを解放した後の再取得が成功することと、4モデルの倍率が別々に残ることを確かめる。
