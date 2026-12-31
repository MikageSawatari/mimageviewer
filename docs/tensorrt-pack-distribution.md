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

作成の正本は [§1.1122 の段 3](trt-all-standard-1122-plan.md#段-3-claudecode--エンジンと配布物-公開はしない)。
2026-12-17〜18 に設計担当 (ClaudeCode) がメイン PC (RTX 4090) で、次の手順で作った。大きな成果物は C: に置かない (作業場所は例として `G:\home\mimageviewer-trt1122-assets`、以下 `<A>`)。
ビルドの出力先も C: を避けて `CARGO_TARGET_DIR` を G: にした。GPU を使う手順は重い処理の共有の待ち行列 (`run-heavy.ps1 -Gpu`) を通す。

1. **新しい 2 種のエンジンを空のフォルダに作る**。`<A>\data-full` は builder_resource を含む全 DLL と標準のモデルを入れた作業用の data dir (通常の `%APPDATA%` ではない)。

   ```powershell
   cargo build --release --features dev-tools --bin build_mangajanai_trt
   <target>\release\build_mangajanai_trt.exe --data-dir <A>\data-full --onnx-dir <A>\s3\onnx `
     --out <A>\s3\engines --models realesr_general_v3,nomosuni_2x
   ```

   `--out` は新しいか空のフォルダだけを受け付ける。出力は `realesr_general_v3/` と `nomosuni_2x/` の `.engine`・`.profile` の 4 ファイルと `build-summary.json`
   (2026-12-17 の作成: 高速汎用 3,909,852 bytes・36.6 秒、写真 2 倍 80,669,124 bytes・43.3 秒)。名前は `trt_engine_table.rs` の固定の表と同じ。
2. **13 ファイルを 1 つのフォルダに揃える**。公開済みの `trt-pack-v3` の `engines-ampere_plus.zip` (9 ファイル) を `<A>\s3\engines-all` に展開し、1 の 4 ファイルを足す。
   既存の 9 ファイルはバイト単位で公開済みのものと同じにする (作り直さない)。
3. **配布物を作る**。DLL 17 本と ORT のライセンスは公開済みの v3 と同じバイト列であることを `--same-runtime-as` で照らす。

   ```powershell
   cargo build --release --features pack-build-tools --bin build_trt_pack
   <target>\release\build_trt_pack.exe --pack-dir <A>\data-runtime\tensorrt --engines-dir <A>\s3\engines-all `
     --same-runtime-as <repo>\dist\trt-pack-v3\manifest.json --build-summary <A>\s3\engines\build-summary.json `
     --out <A>\s3\dist\trt-pack-v3-r2
   ```

   出力は 23 資産: DLL 17、`engines-ampere_plus.zip` (13 ファイル、注釈なし)、4 文書 (NOTICE-NVIDIA / LICENSE-onnxruntime / NOTICE-models / LICENSE-models)、`manifest.json`
   (`engine_set: 2`)。vcrt-pe の検査も通ること。
4. **最終の zip を確かめる**。17 DLL だけの隔離した data dir に r2 の zip を展開し、`bench_ai --backend tensorrt --legacy-direct-trt --ort-verbose` で 7 種 × 2 枚を流す。
   13 ファイルがすべて読み込まれ、すべてのノードが TensorRT に置かれ、エンジンのフォルダが変わらないこと (正しさだけ。速さはここで測らない)。

2026-12-17 の作成結果 (観測: ClaudeCode): zip 150,700,903 bytes (sha256 `b1528b87f13a32a50ae19d636c2f97c9b84c8cfdd5e15e703543db983f3edeac`)、
新規取得の合計 2,356,905,336 bytes (約 2.36 GB)、更新は zip と変わった文書 3 つで約 151 MB。

## 5. r2 の隔離した取得・更新の確認

`probe_trt_pack` (dev-tools) を、明示した隔離先とループバックの取得元で使う。通常の `%APPDATA%` を退避・編集したり、製品 exe を起動したりしない。
`--data-dir` は通常のデータの場所・その中・リパースポイントを断り、`--base-url` は `http://127.0.0.1:<port>/` だけを受け付ける。

```powershell
cargo build --release --features dev-tools --bin probe_trt_pack
python -m http.server 18731 --bind 127.0.0.1 --directory <repo>\dist\trt-pack-v3
python -m http.server 18732 --bind 127.0.0.1 --directory <A>\s3\dist\trt-pack-v3-r2
<target>\release\probe_trt_pack.exe --data-dir <A>\s3\e2e\e1 --base-url http://127.0.0.1:18732/ --mode install
<target>\release\probe_trt_pack.exe --data-dir <A>\s3\e2e\e2 --base-url http://127.0.0.1:18731/ --mode install
<target>\release\probe_trt_pack.exe --data-dir <A>\s3\e2e\e2 --base-url http://127.0.0.1:18732/ --mode update --cancel-after-ms 1500
<target>\release\probe_trt_pack.exe --data-dir <A>\s3\e2e\e2 --base-url http://127.0.0.1:18732/ --mode update
```

見ること: 新規の取得で `INSTALL_OK` が `engine_set: 2`・エンジン 13 ファイル。v3 からの更新で、r2 の配信に DLL の要求が無いこと、既存の 9 ファイルが sha で変わらないこと、
キャンセルの後も `engine_set` が古いままでパックが Valid のこと、もう一度の更新が `manifest.json` だけで終わること。

2026-12-18 の結果 (観測: ClaudeCode、メイン PC、上のとおり): すべて期待どおり。キャンセルの時点で取得は終わっていたため、次の更新は sha 付きの途中のファイルを使い、
`manifest.json` だけを取得した。新規の取得と更新の結果のエンジンは同じ 13 ファイル。

続けて、新規の取得で作った環境の写し (隔離した data dir) で、worker 経由の経路を確かめる。`bench_ai --backend tensorrt --data-dir <隔離先>` は同じフォルダの
`mimageviewer-core.exe` を画面なしの worker として起動する。bench の JSON で全タイルの経路が `trt`、`trt_fallback_dml` が 0、エラーが空であること、
worker の data dir が隔離先であること、エンジンのフォルダが変わらないこと、終わった後に worker のプロセスが残らないことを見る。

2026-12-18 の結果 (観測: ClaudeCode、メイン PC、`74d826e9c` の release、標準 7 種 × 2 枚): 14 件すべて全タイル `trt` (高速汎用は 6・4 タイル、写真 2 倍は 24・15 タイル)、
落ち 0、エラー無し。worker の data dir は隔離先、エンジンのフォルダは変わらず、プロセスは残っていない。速さはここでは測らない (サブ PC・サブ PC2 で測る)。

## 6. r2 の公開手順

**公開は利用者の了承後に公開担当が行う。** 公開済みの `trt-pack-v3` とその資産は変更しない。

1. 4 の出力を、リポジトリの `dist\trt-pack-v3-r2` に写す (`upload-trt-pack.ps1` はこの場所を固定で読む)。写した後、23 ファイルの sha256 が `manifest.json` と一致することを確かめる。
2. `.\scripts\upload-trt-pack.ps1` を実行する。タグ `trt-pack-v3-r2` が (下書きを含めて) どのリリースにも無いことを全ページで確かめ、あれば止まる。
   下書き・prerelease・`--latest=false` で 23 資産を上げる。
3. GitHub の画面で下書きの資産が 23 個そろっていることを見てから公開する (prerelease のまま、latest にしない)。

## 7. 公開後の確認

公開した `manifest.json`・`engines-ampere_plus.zip`・4 文書を、別の空のフォルダへ GitHub から取り直し、4 の出力と sha256 を照らす。
さらに、取り直した 23 資産のフォルダを 5 と同じく `127.0.0.1` で配り、新しい隔離先へ `probe_trt_pack --mode install` を 1 回行い、`engine_set: 2`・13 ファイルになることを確かめる
(`probe_trt_pack` はループバックの取得元だけを受け付ける)。

2026-12-18 の公開 (利用者の了承「trt-pack の公開OKです。」の後、この会話の中で本人が「Publish it」と確認。作業と観測: ClaudeCode):
<https://github.com/MikageSawatari/mimageviewer/releases/tag/trt-pack-v3-r2> (prerelease、latest ではない。タグは `main` に付けた。
latest は v6.3.0 のまま)。下書きの 23 資産は大きさと GitHub の sha256 が手元と一致。公開後に 23 資産をすべて取り直し、4 の出力と
sha256 がすべて一致。取り直したものを 127.0.0.1 で配った新規の取得は、`engine_set: 2`・エンジン 13 ファイル・パック Valid。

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

## パック削除と再導入 (§1.1445)

環境設定の削除では retire barrier の後に、`tensorrt` 内の導入の印、配布ファイルとその途中データだけを削除する。
旧式の `<名前>.partial` と現行の `<名前>.<16桁の16進>.partial` が対象。未知のファイル・ディレクトリと根の junction は残す。
`manifest.json` は通信で読み、保存しないので削除対象にしない。変換結果の `tensorrt-engines` は従来どおり中身ごと削除する。
部品の削除に失敗しても変換結果の削除は行う。

配布物の名前を変更・追加する時は `src/ai/tensorrt_pack.rs` の `PACK_ASSETS` と
`scripts/upload-trt-pack.ps1` の `$Assets` を同時に更新し、実際に配布していた旧名は `PACK_ASSETS` に残す。開発用 setup スクリプトが置く配布外の DLL は削除対象に含めない。
配布一覧の一致テストが `manifest.json` を除いた名前を照合する。詳細は [§1.1445 の設計](addon-removal-1445-plan.md)。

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
