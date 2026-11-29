# MangaJaNai 追加モデルの資産作成

段Aの開発用の道具。公開処理・製品の起動・ネットワーク取得は行わない。
`compare_upscale.py` と `make_compare_html.py` は別の評価用の道具である。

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
.\target\release\bench_ai.exe --image '<入力画像のパス>' --model-path 'mangajanai_2x_1200p=G:\models\2x_MangaJaNai_1200p_V1_ESRGAN_70k_fp16.onnx' --tile-size 192 --runs 3
```

このセッションでは製品・計測バイナリの起動とRustのビルド・テストは行わず、共有runnerへ引き継ぐ。
Releaseの作成・公開手順は [公開チェックリスト](../../docs/release-checklist.md#白黒漫画モデルの公開初回モデル更新時) を参照する。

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
