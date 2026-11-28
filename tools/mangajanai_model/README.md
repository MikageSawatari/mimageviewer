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
Releaseの作成・公開手順の追加は段Cで行う。
