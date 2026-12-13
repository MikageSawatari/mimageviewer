# 高画質モードの追加モデルの資産作成

Python の標準ライブラリだけを使う。ネットワーク、製品起動、変換、原本の変更は行わない。
ファイルの表は `src/ai/model_catalog.rs` の `HqPack` / `HqPackExtra` 行を読む。
追加の公式モデルを足すときは登録表へ行を足す。取得物の ID と、旧 4 本の検証記録の ID は別。

```powershell
python tools/hq_model/build_hq_addon.py --output target/hq-addon
python tools/hq_model/build_hq_addon.py --verify-assets target/hq-addon
python -m unittest discover -s tools/hq_model -p "test_*.py"
```

空の出力先へ ONNX 5 本・`hq-model-index.json`・`LICENSE`・`NOTICE` の 8 資産を作る。
作成前に vendor 原本のサイズと SHA-256 をコードの表と照合し、作成後にも全資産を照合する。
本体・portable・TensorRT pack へこの組を入れない。公開は統括と利用者が別途行う。
タグ案は `hq-model-v1`、prerelease、latest にしない。公開済み資産を上書き・削除しない。
§1.1072 の追加モデルと同時に初出荷する条件は登録表計画 §7.3 を参照。

## 来歴と公開前の未確認事項

[調査記録](../../docs/hq-model-provenance.md) と NOTICE が正本。
既定の原文は、統括が利用者の了承を得て用意した `realesrgan-LICENSE.txt`。
1,519 bytes、SHA-256 `4a699ec4863d96a91fc265948a0c90033f7e8735d515524dcf3444736406e0c2`、
BSD 3-Clause、Copyright (c) 2021, Xintao Wang。builder は原文の大きさと SHA-256 も固定照合する。
`--realesrgan-license` は同じ原文の別の場所を指定する場合に使える。別の内容は受け付けない。
2026-12-13 に `target/hq-addon` の8資産を生成し、`--verify-assets` を通した。公開は行っていない。
生成先が既存の非空フォルダなら停止するので、作り直しは別の空の出力先を使う。
来歴の未確認箇所も公開前に統括が確認する。旧4本は上流から変更なしと断定しない。
2xNomosUni は作者の ONNX の無変更コピーで、NOTICE にその違いを示す。

## 高画質の試験用モデルの準備

`prepare_test_models.py` は登録表の旧 `HqPack` 4行だけを読み、全原本の大きさ・SHA-256 を
確認してから、マーカーのある使い捨てのフォルダの下だけへコピーする。実プロファイルを原本にも保存先にも使わない。
`HqPackExtra` は旧4本の準備には含めない。

```powershell
python -B tools/hq_model/prepare_test_models.py --source vendor/models --check-only
# 実際の製品起動は別途承認された検証で行う。以下はその準備コマンド。
.\scripts\prepare-portable-smoke.ps1 -TestScript -WithHqModels
```

`page-turn-smoke.ps1` は高画質の overlay のときだけ、既定の `vendor/models` または
`-HqModelsSource` のキットの写しを検査し、使い捨て data_dir の models に置く。
portable exe の場合は、上の `-WithHqModels` で exe 隣の models を準備しておく。
通常の portable-smoke 準備は追加モデル無しのままにし、取得の画面を検証できる。
独立 CLI の bench・compare・TRT smoke は明示 data_dir で1回検証するため、キットの旧4本の写しをそのまま使える。
GUI の TRT 子と `--tensorrt-build` は記録を書かず、メタデータで解決する。

スクリプトの保存先は共通 helper で最初の書き込み・削除・起動より前に正規化し、APPDATA 配下と reparse point を拒否する。
正しい任意の試験用フォルダも受け付ける。Python の helper 呼出しには `-B` を付け、検査だけの実行でもソース側へキャッシュを書かない。
`scripts/test-hq-model-test-assets.ps1` は使い捨てのフォルダと仮の APPDATA で、入口からの早期拒否・junction 拒否・キャッシュ無しを検証する。
原文 LICENSE は `.gitattributes` の `-text`、NOTICE は `text eol=lf` で、新しい checkout のバイト列も固定する。
