# TensorRT 高速化パックの配布手順 (mikage 用 runbook)

mImageViewer の TensorRT 機能を有効化するためのパック (約 2.36 GB、十進) を mikage 機で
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
# 標準7モデル。作成時間は未計測。
foreach ($kind in @(
  "realesr_general_v3",
  "realesrgan_x4plus",
  "realesrgan_anime6b",
  "realcugan_4x",
  "nmkd_siax_4x",
  "denoise_realplksr",
  "nomosuni_2x"
)) {
  .\target\release\mimageviewer.exe --tensorrt-build $kind
}
```

### 標準7種と旧パックの扱い

`realesr_general_v3` と `nomosuni_2x` も作成対象。旧パックで高速汎用を外した判断の履歴は
`docs/archive/ai/tensorrt-batching-feasibility.md` を参照。現在の経路はカタログの能力と、
`INSTALL_OK` の `engine_set`・固定名のファイルが決める。旧5種のファイルは公開済みのものをそのまま収録する。
配布は `pack_version: 3` / `engine_set: 2`、新しいタグ `trt-pack-v3-r2`。旧タグは上書きしない。
標準パックにMangaJaNaiは含めない。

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
含む。ただし scripts/trim_dlls_v2.sh のモデル一覧は古いまま (旧6種) で、写真2倍を含まない。今回DLLは変えないためスクリプトの更新・再trimは行わない。次のDLL更新時は標準7種へ改めて再検証すること。

## 4. r2 の配布物を作る手順

**段 3 で記入 (設計担当)。** 作成の正本は [§1.1122 の段 3](trt-all-standard-1122-plan.md#段-3-claudecode--エンジンと配布物-公開はしない)。
DLL 17 本と ORT ライセンスは公開済み v3 と同じバイト列。標準7種の engine/profile 13個、
4文書 (NOTICE-NVIDIA / LICENSE-onnxruntime / NOTICE-models / LICENSE-models)、manifest を揃える。
新規取得は2,356,905,336 bytes (約2.36 GB)、更新はzip 150,700,903 bytes + 変更文書3個 (約151 MB)。

## 5. r2 の隔離した取得・更新の確認

**段 3 で記入 (設計担当)。** `probe_trt_pack` の明示した隔離先とループバックの取得元を使う。
通常の `%APPDATA%` を退避・編集したり、製品 exe を起動する旧手順は使わない。

## 6. r2 の公開手順

**段 3 で記入 (設計担当)。** 公開は利用者の了承後に公開担当が行う。
`scripts/upload-trt-pack.ps1` は `trt-pack-v3-r2` / 23資産、prerelease / latest=false。
公開済みの `trt-pack-v3` とその資産は変更しない。

## 7. 公開後の確認

**段 3 で記入 (設計担当)。** 公開したmanifest・zipを別の空の場所へ取り直して照合する。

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
2. `mimageviewer.exe --tensorrt-build <kind>` で標準7モデルの engine 全部 build
3. `cargo build --release --features dev-tools --bin bench_ai` (= 最新ビルドで bench_ai を作る)
4. `bash scripts/trim_dlls_v2.sh` を実行 (= v2 系、`session_run min < 200ms`
   閾値で TRT 経路を保証する判定。実行前に旧6種のモデル一覧・古いbench出力への依存を改める。
   `/tmp/trim_dlls_v2/result.txt` に結果)
5. `result.txt` の REMOVABLE 一覧を `build_trt_pack.rs::REMOVABLE_DLLS` に反映。
   provider DLL の hard import が変わっていたら `PROVIDER_DLL_IMPORTS` も更新
   (= `dumpbin /dependents` で再確認)
6. mIV 再ビルド → 本書 §4 〜 §6 を実施

**注意**: v1 系のスクリプト (`trim_dlls.sh` / `trim_dlls_round2.sh` /
`trim_dlls_multi.sh`) は session_run 閾値判定がなく、CPU silent fallback を
見逃す可能性があるため使わない。trim_dlls_v2.sh のみを使うこと。
