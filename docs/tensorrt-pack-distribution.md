# TensorRT 高速化パックの配布手順 (mikage 用 runbook)

mImageViewer の TensorRT 機能を有効化するためのパック (~2.16 GB) を mikage 機で
作って GitHub Releases に上げるまでの手順。`docs/licensing-tensorrt.md` で確定した
ライセンス方針 (NVIDIA SDK SLA + supplements + ONNX Runtime MIT) と DLL 構成
(v2 trim test 確定: REQUIRED 17 個 / REMOVABLE 23 個) に従う。

## 前提

- Windows 11 + RTX 30/40/50 系 GPU (mikage 機: RTX 4090 / sm89)
- NVIDIA ドライバ (任意 CUDA 12.x 系) インストール済み
- PowerShell 5.1+ + bash (Git Bash 等)
- ディスク空き 10 GB 以上 (一時キャッシュと展開で食う)

## 1. ベースとなる NVIDIA / Microsoft 配布物の取得

```powershell
# リポジトリルートで実行
.\scripts\setup-tensorrt-pack.ps1
```

NuGet / NVIDIA developer redist URL から ORT 1.24.2 GPU + CUDA 12.9 系 + cuDNN 9.21
+ TensorRT 10.16 を `vendor/tensorrt-cache/` に取得し、必要 DLL のみを
`%APPDATA%/mimageviewer/tensorrt/` に展開する。完了で `INSTALL_OK` (JSON 版情報)
が書かれる。

`setup-tensorrt-pack.ps1` は `INSTALL_OK` を書く直前に
`scripts/check-vcrt-pe-dependencies.ps1` を実行する。pack 内の全 PE imports、machine、SHA-256 と
Microsoft ORT の署名を検査し、未知の VC runtime import や署名不正なら setup を完了扱いにしない。
VC runtime 4本は pack へ重複同梱せず、本体 core exe 隣の app-local runtime を使う。

この時点では builder_resource を含む全 ~6.7 GB が展開されている。

## 2. 全モデルの AMPERE_PLUS engine を事前ビルド

事前条件 (§1.1051): 作業機に高画質モードの追加モデルを導入しておく。
手元の旧 `models\` を使う場合は、本体を一度通常どおり起動して検証を済ませる。
`--tensorrt-build` と GUI の TRT 子プロセスは毎回メタデータで解決するだけで、ハッシュも検証記録の作成も行わない。
独立した開発 CLI (bench・compare・TRT smoke) は明示 data_dir のときに限り開始時1回の検証を行う。ベンチキットの template-data/models の写しもこの経路で認める。
未導入では案内を出して終了コード 1。モデルは以前の同梱と同じバイト列なので既存 engine の対応は変わらない。
製品起動を伴う確認は通常の実機承認・データ保護規則に従う。

```powershell
# 全 5 モデル分、シリアル実行で ~10-15 分
foreach ($kind in @(
  "realesrgan_x4plus",
  "realesrgan_anime6b",
  "realcugan_4x",
  "nmkd_siax_4x",
  "denoise_realplksr"
)) {
  .\target\release\mimageviewer.exe --tensorrt-build $kind
}
```

### `realesr_general_v3` を含めない理由 (pack v3、2026-05)

bench (RTX 4090、tile=512、1 tile/frame〜12 tile/image) で本モデルだけ
**TRT と DirectML がほぼ互角〜DirectML 微優位**となった (`docs/archive/ai/tensorrt-batching-feasibility.md`
末尾の比較表)。worker IPC overhead を払う価値が無いため、`runtime.rs::should_route_to_worker`
が本モデルを in-process DirectML へ流す設計。**`--tensorrt-build realesr_general_v3` は
no-op (= "skip" 出力して exit 0) で engine cache を作成しない**ため、上記ループに
含めていても実害は無いが、混乱を避けて削除している。

各 model に対し `%APPDATA%/mimageviewer/tensorrt-engines/<kind>/` に `.engine` +
`.profile` が出力される。`runtime.rs` の `with_engine_hw_compatible(true)` で
sm80+ 共通 (kAMPERE_PLUS) の engine になる。

リリースビルドで `cargo build --release` 済みであること。

## 3. DLL trim 検証 (定期、毎回ではない)

CUDA / cuDNN / TRT のバージョンが上がったら REMOVABLE 一覧を再検証する。最新検証は
Apr 29 の v2 trim test (`scripts/trim_dlls_v2.sh` を使用、`session_run min < 200ms`
判定で TRT 経路保証)。`build_trt_pack.rs::REMOVABLE_DLLS` に変更があったら同
スクリプトを再実行する。

**重要**: v1 (Apr 28) では `bench_ai --runs 1` の wall total emit だけで判定して
いて、ORT の silent CPU fallback を見逃した結果、配布後に worker crash が発覚。
本書末尾の検証手順 / `scripts/trim_dlls_v2.sh` は **session_run < 200ms** 判定を
含むため安全。再 trim 時は v2 系のスクリプトを必ず使うこと。

## 4. Pack 生成 (build_trt_pack)

```bash
cargo run --release --features dev-tools --bin build_trt_pack
```

pack builder は manifest 作成後に同じ全 PE gate を通し、成功した場合だけ生成完了とする。
report は `target/vcrt-pe-reports/trt-pack-v3.json` に残る。

出力:

```
dist/trt-pack-v3/
  manifest.json                       # SHA-256 一覧 + バージョン情報
  NOTICE-NVIDIA.txt                   # 同梱必須 attribution
  LICENSE-onnxruntime.txt             # ONNX Runtime MIT 全文
  cudart64_12.dll                     # 17 個の REQUIRED DLL (合計 2.05 GB)
  cublas64_12.dll
  cublasLt64_12.dll
  cudnn64_9.dll
  cudnn_graph64_9.dll
  cudnn_ops64_9.dll
  cufft64_11.dll
  nvJitLink_120_0.dll
  nvrtc64_120_0.dll
  nvrtc-builtins64_129.dll
  nvinfer_10.dll
  nvinfer_plugin_10.dll
  nvonnxparser_10.dll
  onnxruntime.dll
  onnxruntime_providers_shared.dll
  onnxruntime_providers_cuda.dll
  onnxruntime_providers_tensorrt.dll
  engines-ampere_plus.zip             # 5 モデル分の事前 build engine zip
```

ユーザー DL 量の合計は約 2.16 GB (`realesr_general_v3` 除外で v2 比 ~10-30 MB 減、
誤差レベル)。

## 5. ローカル HTTP サーバーでの E2E 動作検証

GitHub Releases にアップロードする前に、ローカルで実際の DL → 検証 → 展開 → 起動 の
全フローを通す。

```bash
# (a) HTTP サーバー起動 (dist/trt-pack-v3/ をルートにする)
cd dist/trt-pack-v3
python -m http.server 8000
# → http://127.0.0.1:8000/manifest.json で manifest が見える状態にする
```

別ターミナルで:

```powershell
# (b) %APPDATA%/mimageviewer/tensorrt/ を退避 (再現テストのため)
$pack = "$env:APPDATA\mimageviewer\tensorrt"
if (Test-Path $pack) {
  Move-Item $pack "$env:APPDATA\mimageviewer\tensorrt.bak"
}

# (c) 環境変数を設定して mImageViewer 起動
$env:MIV_TRT_PACK_BASE_URL = "http://127.0.0.1:8000"
.\target\release\mimageviewer.exe
```

mImageViewer 起動後:
1. 環境設定 → AI バックエンド → TensorRT を選択
2. 「TensorRT パックをダウンロード」ボタンを押す
3. 確認 → [開始] → プログレスバー → 完了 を観察 (約 5-10 秒、ローカルなので超高速)
4. アプリ再起動 → AI アップスケールが TensorRT 経由で動くこと確認 (`bench_ai --backend tensorrt`)

検証ポイント:
- [ ] manifest fetch エラーが出ない
- [ ] 全 21 ファイル (manifest 1 + notices 2 + DLL 17 + engine zip 1) が DL される
- [ ] SHA-256 検証が全部通る
- [ ] engine zip が `tensorrt-engines/<kind>/<file>` に正しく展開される
- [ ] `INSTALL_OK` が書かれる
- [ ] 再起動後 `tensorrt_pack::is_pack_installed()` が true
- [ ] `bench_ai --backend tensorrt --models realesrgan_anime6b` が成功

検証完了後、退避した古い pack を戻す:
```powershell
Move-Item "$env:APPDATA\mimageviewer\tensorrt.bak" "$env:APPDATA\mimageviewer\tensorrt"
$env:MIV_TRT_PACK_BASE_URL = $null
```

### キャンセル / 再開動作の確認 (任意、推奨)

Running フェーズ中に [キャンセル] を押す → 部分 DL ファイル (`*.partial`) は残る。
再度 「TensorRT パックをダウンロード」 → HTTP Range 付きで途中から再開されるか
確認 (HTTP server 側のログで `bytes=N-` を含むリクエストが見えれば OK)。

### Hash mismatch の処理確認 (任意)

`dist/trt-pack-v3/manifest.json` の中の `sha256` をわざと書き換えて HTTP サーバー
を再起動 → インストール走らせる → Error フェーズで `SHA-256 が一致しません` の
メッセージが出るか確認。

## 6. GitHub Releases へのアップロード

通常は `scripts/upload-trt-pack.ps1` を使う。この script も upload の前に dist pack の全 PE gate を
再実行するため、setup / build 後に DLL が置換された場合も公開しない。以下の `gh` 手順を手動で
行う場合も、先に同 script と同じ gate が成功していることを確認する。

```bash
# (a) タグを切る (git tag 名は manifest_format/PACK_VERSION と整合させる)
TAG="trt-pack-v3"
git tag $TAG
git push origin $TAG

# (b) gh CLI でリリースを作成 + アセットを一括アップロード
gh release create $TAG \
  --title "TensorRT acceleration pack v3 (mImageViewer)" \
  --notes-file docs/tensorrt-pack-release-notes.md \
  --prerelease \
  dist/trt-pack-v3/*
```

`--prerelease` で `latest` リリースとして見えなくする (mIV 本体のリリースタグ
v0.8.x 等が GitHub Releases の主役)。

### 1 ファイル 2 GiB 上限の確認

GitHub Releases は単一ファイルに 2 GiB 上限がある。本 pack の最大単体ファイルは
`cublasLt64_12.dll` (~638 MB) なのでマージンあり。**bump 時に超えそうになったら zip
分割を検討** (現状不要)。

### アップロード後の sanity check

```bash
# manifest が公開 URL から読めるか
curl -fsS https://github.com/MikageSawatari/mimageviewer/releases/download/$TAG/manifest.json | jq .pack_version
# → "2" が出れば OK
```

## 7. 配布完了後の本番環境テスト

mikage 機で `MIV_TRT_PACK_BASE_URL` をクリアして本番 URL から DL して動くか確認。

```powershell
$env:MIV_TRT_PACK_BASE_URL = $null
# (古い pack を退避してからインストールフローを通す)
```

## 付録: pack バージョン bump 時のチェックリスト

`PACK_VERSION` を 2 以上に上げるときは以下を同期させる:

- [ ] `src/ai/tensorrt_pack.rs::EXPECTED_TRT_PACK_VERSION`
- [ ] `src/bin/build_trt_pack.rs::PACK_VERSION`
- [ ] `src/ai/tensorrt_installer.rs::DEFAULT_PACK_BASE_URL` (タグ名 `trt-pack-vN`)
- [ ] `scripts/setup-tensorrt-pack.ps1` の各 `$*_VERSION` (CUDA / cuDNN / TRT / ORT)
- [ ] 同スクリプトの `INSTALL_OK` の `version` / `manifest_format` (`EXPECTED_TRT_PACK_VERSION` との同期テストあり)
- [ ] MangaJaNai の 14 エンジンと profile を同じ ORT / TensorRT / CUDA の組で作り直す。
  `mangajanai_trt_addon::MODEL_ID`・名前の対応表・既定の取得タグを同時に更新し、新しいタグで配布する
  (公開済み資産は上書きしない。[§1.948](mangajanai-trt-948-plan.md) §2.2・§7.2 の成立条件と §7.3 の worker の関門を再確認)。
- [ ] `docs/licensing-tensorrt.md` の対象バージョン記述
- [ ] 本書 §1〜6 のバージョン番号

## 付録: DLL trim 再検証手順 (CUDA/cuDNN/TRT 更新時)

1. `setup-tensorrt-pack.ps1` 実行 → `%APPDATA%/mimageviewer/tensorrt/` を full に
2. `mimageviewer.exe --tensorrt-build <kind>` で 6 モデル engine 全部 build
3. `cargo build --release --features dev-tools --bin bench_ai` (= 最新ビルドで bench_ai を作る)
4. `bash scripts/trim_dlls_v2.sh` を実行 (= v2 系、`session_run min < 200ms`
   閾値で TRT 経路を保証する判定。`/tmp/trim_dlls_v2/result.txt` に結果)
5. `result.txt` の REMOVABLE 一覧を `build_trt_pack.rs::REMOVABLE_DLLS` に反映。
   provider DLL の hard import が変わっていたら `PROVIDER_DLL_IMPORTS` も更新
   (= `dumpbin /dependents` で再確認)
6. mIV 再ビルド → 本書 §4 〜 §6 を実施

**注意**: v1 系のスクリプト (`trim_dlls.sh` / `trim_dlls_round2.sh` /
`trim_dlls_multi.sh`) は session_run 閾値判定がなく、CPU silent fallback を
見逃す可能性があるため使わない。trim_dlls_v2.sh のみを使うこと。
