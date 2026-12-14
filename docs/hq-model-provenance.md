# §1.1051 高画質用 4 本の来歴調査 (2026-12-13)

実装担当の自己確認。外部取得・製品起動は行っていない。git 履歴・既存スクリプト・About・
この作業ツリーの `vendor/models` の読取りだけで調べた。元ファイルの取得履歴が無い所は推測で埋めない。

| モデル | 作者・ライセンス (About/登録表) | 記録された入手元・版・元ファイル | 変換・未確認事項 |
| --- | --- | --- | --- |
| x4plus | Xintao / BSD-3-Clause | `530db4de6:src/ai/model_manager.rs` の `https://huggingface.co/OwlMaster/AllFilesRope/resolve/main/RealESRGAN_x4plus.fp16.onnx` | 固定 revision は未確認。現在のファイルは opset 14、producer pytorch 2.1.2、重みの Constant は FP16、入出力 FP32。mIV が取得後に変換したかは未確認 |
| Anime 6B | Xintao / BSD-3-Clause | `scripts/convert_anime6b_to_onnx.py` の `https://github.com/xinntao/Real-ESRGAN/releases/download/v0.2.2.4/RealESRGAN_x4plus_anime_6B.pth` | mIV の自前 ONNX 変換という履歴の注記あり。RRDBNet 6 block、params_ema / params、opset 17、動的寸法、dynamo=False。現在の producer は pytorch 2.11.0、重みと入出力 FP32。元 pth の hash・実行した環境と手順の全記録・現在の bytes と変換実行の直接の対応は未確認 |
| NMKD-Siax | Nmkd / WTFPL | `86d9f649c` が `4x_NMKD-Siax_200k.onnx` を追加。モデルの名前は 4x-NMKD-Siax-200k | 作者の配布 URL・元の取得ファイル・固定版・変換元と実行履歴は未確認。producer pytorch 2.2.2、opset 17、重みと入出力 FP32 |
| DeJPG | Phhofm / CC-BY-4.0 | `005da0baa:src/ai/model_manager.rs` の `https://github.com/Phhofm/models/releases/download/1xDeJPG_realplksr_otf/1xDeJPG_realplksr_otf_fp32_fullyoptimized.onnx` | 配布名を `dejpg_realplksr_otf.onnx` としている。現在の producer pytorch 2.2.2、opset 17、重みと入出力 FP32、形状用 INT64。取得後に内容を変換したかは未確認 |

ONNX の観測は Python の `onnx.load(..., load_external_data=False)` によるメタデータ・
initializer・Constant の型の読取りで、推論ではない。x4plus の Constant は FLOAT16 794 個、FLOAT 4 個。
Anime 6B の initializer は FLOAT 192 個、NMKD は FLOAT 702 個、DeJPG は FLOAT 342 個・INT64 10 個。

`scripts/convert-models-to-fp16.py` (`f3dd93a48`、修正 `25c5d1513`) は 4 本を対象に含むが、
存在だけでは現在のファイルに適用した証拠にならない。手順は `keep_io_types=True`、
`disable_shape_infer=True`、Resize のパラメーターを作る node を FP32 に保ち、
元を `.fp32.onnx` へ退避して保存するもの。**追加モデルの作成では実行しない**。
この道具を実行して出来た物をそのまま配ると固定 hash と TensorRT の対応が変わる。

同梱開始: x4plus・Anime 6B・DeJPG は `1980908c2` (2026-04-15)、NMKD は同日の `86d9f649c`。
設計書 §7.1 の「4 つは 1980908c2 以降」は大枠の説明で、NMKD を実際に加えた commit は後者。
保存済みの AI 機能モードも旧モデルもリリース済みのデータとして扱い、値のキーを変えず旧ファイルを読むだけにする。

## 公開資産の固定値

コードの正本は `src/ai/model_catalog.rs`。下表は 2026-12-13 の実ファイルから自己確認した値。

| ファイル | bytes | SHA-256 |
| --- | ---: | --- |
| realesrgan_x4plus.onnx | 33,606,180 | 0a06c68f463a14bf5563b78d77d61ba4394024e148383c4308d6d3783eac2dc5 |
| realesrgan_x4plus_anime_6b.onnx | 17,939,969 | 407dcced349e1ca397b28b86d1c866344f4a5fa3b0ec15503500dae83233caf8 |
| 4x_NMKD-Siax_200k.onnx | 71,636,302 | 0e090d7dba554acc00b2c8fdf0524b9b8acd52de5daada4aba7f5c4ec50dcd78 |
| dejpg_realplksr_otf.onnx | 29,620,809 | 70832d4536202d7e83603debb7b3e47a798553f0b534e708a498a23939c905b2 |
| LICENSE | 1,857 | 87a356f28ae63b2609739cccd1d34867a8d5fc33b7ff59db7b1f411243901da2 |
| NOTICE | 3,268 | d48785e148f5b0c4f9f6aad137da0ab7d771077ba741c430c5006c5e0290e032 |
| hq-model-index.json | 1,493 | d1696342b1e6a3cebe6db62dd46a71f0aa28c36e4f8da14e0ddf6681067d7ff7 |

モデル合計 152,803,260 bytes (145.72 MiB)。他に `hq-model-index.json`・`LICENSE`・`NOTICE` が必要。
タグ案 `hq-model-v1`。作成は [作成ツール](../tools/hq_model/README.md) のコマンド。
`target/hq-addon` に7資産を生成し、`--verify-assets` で照合済み (実装担当の自己確認、未公開)。
NOTICE の原本は `tools/hq_model/NOTICE`。公開前に未確認の来歴を統括が確認する。

**LICENSE 原文の解消**: 初回調査では見つからなかったが、統括が利用者の了承を得て
`tools/hq_model/realesrgan-LICENSE.txt` を用意した。1,519 bytes、SHA-256
`4a699ec4863d96a91fc265948a0c90033f7e8735d515524dcf3444736406e0c2`。
BSD 3-Clause、Copyright (c) 2021, Xintao Wang。builder はこれを既定の入力として大きさと SHA-256 を照合し、全文を載せる。
`--realesrgan-license` に別の場所を指定しても同じ固定値で照合する。
WTFPL と CC-BY-4.0 の表示は既存 About を根拠とする。特に DeJPG の変更の有無は完全には確認できていないので、
NOTICE に確認済みの改名、今回の無変換コピー、過去の変更の有無は未確認、と明記する。
この記録はライセンス条件の確認済み・公開可能との判定ではない。
