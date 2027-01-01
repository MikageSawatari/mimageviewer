# パート別の音量 (§1.1406) の追加モデル

変換済みの ONNX と、付ける文書・一覧 (index) を、GitHub Release に置く形にそろえる。
**「歌だけ」は 2026-12-31、「4 パート」は 2027-01-01 に公開済み。公開したファイルは上書きも削除もせず、直す時は新しいタグにする。** ここの道具は通信しない。モデルも実行しない。
設計は [stem-separation-1406-plan.md](../../docs/stem-separation-1406-plan.md) §3、変換の経緯は [調査](../../docs/stem-separation-1406-research.md)。

## 置く物

2 つの分け方は別々の Release にする。使う方だけを取得するため。どちらも prerelease とし、latest にしない。

| | 歌だけ | 4 パート |
| --- | --- | --- |
| タグ | `stem-vocal-model-v1` | `stem-four-model-v1` |
| model_id | `stem-vocal-v1` | `stem-four-v1` |
| モデル | `mel_band_roformer_vocals_fp16.onnx` | `stem_fission_v1_small_fp16.onnx` |
| 大きさ | 459,887,393 byte | 909,972,511 byte |
| SHA-256 | `c765251826d2e0d9ffd5d68c1940b4c126c4142d678593b03ba74b752da6bf56` | `4f1baa6320dd1b0504ed82e0490ec24818b3b52c3d7d16756a71fc792d82265a` |
| 文書 | `LICENSE`・`NOTICE` | `LICENSE`・`LICENSE_PupuM2D`・`NOTICE` |
| 一覧 | `stem-vocal-model-index.json` | `stem-four-model-index.json` |
| 資産の数 | 4 | 5 |

- 1 つのファイルが 2 GiB より小さいので、分割しない (`parts` は空)
- index の `license` は、全部の行で `MIT`。`LICENSE_PupuM2D` の `kind` は `license`
- 文書の原本は `vocal/` と `four/`。`four/` の LICENSE 2 つは、配布元のリポジトリ (commit `68b464ecb92f6d6b60747e52a46279b77e401db5`) と同じバイト。
  `vocal/LICENSE` は、配布元に LICENSE ファイルが無いので、MIT の本文に「著作権者の行が無い」という断りを付けた物

## 変換した物の出どころ

担当がメイン PC で 2026-12-29〜30 に変換した。どちらも `scripts/stem-separation-1406/export_onnx.py` で、fp16・`--norm safe`・`--slices 4`・opset 18。

| | 変換した物の場所 | 元のファイル |
| --- | --- | --- |
| 歌だけ | `G:\home\miv-stem-fission\onnx\kim-fp16-safe-s4\model.onnx` | `MelBandRoformer.ckpt` (SHA-256 は `vocal/NOTICE`) |
| 4 パート | `G:\home\miv-stem-fission\onnx-fixed\small-fp16-safe-s4\model.onnx` | `stem-fission-v1-Small-*.pt` 2 つ (SHA-256 は `four/NOTICE`) |

- `onnx\small-fp16-safe-s4` は、入力の順を直す前の古い版。**使わない**
- 中を調べて、ユーザー名・手元のパスが入っていないこと、重みが全部 fp16 であることを確かめた (2026-12-30、担当)
- 聴き比べの道具と、段階 1a・2a の Rust の比較に使ったのは、この 2 つと同じファイル

## 作る・確かめる

`build_stem_addon.py` はモデルの大きさと SHA-256、文書のバイトを検査してから、空の出力先に Release 資産を作る。

```powershell
python tools/stem_model/build_stem_addon.py --kind vocal --model G:\home\miv-stem-fission\onnx\kim-fp16-safe-s4\model.onnx --output target/stem-vocal-addon
python tools/stem_model/build_stem_addon.py --kind four --model G:\home\miv-stem-fission\onnx-fixed\small-fp16-safe-s4\model.onnx --output target/stem-four-addon
python tools/stem_model/build_stem_addon.py --verify-assets target/stem-vocal-addon
python tools/stem_model/build_stem_addon.py --verify-assets target/stem-four-addon
```

ローカル検証用に導入する時は mIV を閉じ、明示した検証用データフォルダを指定する。
既存の追加モデルのフォルダには上書きしない。

```powershell
.\scripts\install-local-stem-addon.ps1 -Kind vocal -Source target/stem-vocal-addon -DataDir target/stem-test-data
.\scripts\install-local-stem-addon.ps1 -Kind four -Source target/stem-four-addon -DataDir target/stem-test-data
```

## 公開の前に利用者へ確かめること

1. `stem-vocal-model-v1` を公開してよいか (**了承済み・公開済み、2026-12-31**)。重みの許諾の根拠は、配布元のページの「license: mit」の 1 行だけ。著作権者の名前と、学習に使った曲の説明は無い
2. `stem-four-model-v1` を公開してよいか (**まだ聞いていない**)。コードと重みは MIT と配布元に書かれている。学習に使った曲は公開されていない

公開の記録は [release-checklist](../../docs/release-checklist.md) の「パート別の音量の追加モデルの公開」。

## 公開の手順 (了承の後、公開担当)

1. 上の `--verify-assets` を、公開する直前にもう一度流す
2. タグごとに prerelease を作り、資産を全部付ける (`gh release create <タグ> --prerelease --latest=false`)
3. 空の別のフォルダへ取り直し、同じ `--verify-assets` を流す。Releases の latest が製品の版のままであることも見る
4. 公開した資産は、上書きも削除もしない。直す時は新しいタグ (`…-v2`) にする
5. 公開した日・担当・確かめた結果を、release-checklist のこのモデルの節に書く
