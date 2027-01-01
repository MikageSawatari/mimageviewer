# ネイティブ依存物の管理 (vendor / PDFium / ONNX Runtime / Susie / FFmpeg / LibRaw / VST3)

> この文書は 2026-10-15 に CLAUDE.md から移した節をそのまま収めたもの。本文中に残る「本書」は移動前の CLAUDE.md を指す。移した節の行き先一覧は [claude-code-notes.md](claude-code-notes.md) の「移した節の行き先」表を参照。

## vendor/ 一括セットアップ (新規 clone / vendor/ 消失時の復旧)

`vendor/` の DLL / SDK / モデル等は `.gitignore` 対象。ローカル patch 用の Rust crate は
ソースを git で追跡する（`libmimalloc-sys` 等）。
新規 clone した直後や、誤って `vendor/` を消してしまった場合は、ビルド前に必要
ファイルを揃え直す必要がある。`build.rs` が起動時に必須ファイルの存在を検証して
復旧手順付きでエラーを出すので、**何が足りないかは cargo build のエラーで分かる**。

### ワンコマンドで揃える

```bash
bash scripts/bootstrap-vendor.sh           # 不足分と固定モデルの不一致を復旧
bash scripts/bootstrap-vendor.sh --force   # 既存ファイルも再取得 (デバッグ用)
```

上の bash はエージェント自身が実行するセットアップ手順であり、利用者へ渡すコマンドではない。
このスクリプトは以下を順に実行する:

1. `setup-pdfium.sh` — `vendor/pdfium/bin/pdfium.dll` を取得
2. `setup-libraw.sh` — `vendor/libraw/` に LibRaw 0.22.3 と zlib 1.3.1 のソース、`VERSION` を取得
3. `setup-libavif.sh` — `vendor/libavif/` に libavif / dav1d / libyuv の静的ライブラリ・ヘッダ・notice・`VERSION` を作成
4. `setup-ort.sh` — `vendor/ort/onnxruntime*.dll` と再頒布用 `DirectML.dll`・ライセンスを取得
5. `setup-ffmpeg.sh` — `vendor/ffmpeg/{bin,include,lib}/` を取得
6. `setup-susie-worker.sh` — `vendor/susie-worker/mimageviewer-susie32.exe` を再ビルド
7. `setup-twemoji.sh` — `vendor/twemoji/svg/*.svg` を取得 (注釈スタンプの絵文字。
   build.rs が exe へ `include_bytes!` で同梱。未配置でもビルドは通るがスタンプは無効)
8. `vendor/models/*.onnx` を `C:\home\mimageviewer_vendor_backup\models\` から実ファイルで copy
   (`MIV_MODEL_BACKUP` で復旧元を指定可能)。高画質用 4 本は配布物に含まれないが開発・テスト・資産作成用に残す。
   ただし YuNet (`face_detection_yunet_2026may.onnx`) は OpenCV Zoo から直接取得し、
   固定 SHA-256 を検証する。既存ファイルを使うときも検証する。MIT 本文の正本は
   追跡対象の `YUNET-LICENSE.txt` で、bootstrap が `vendor/models/` にもコピーする。
9. VLM worker が無ければ `C:\home\mimageviewer_vendor_backup\vlm-worker\mimageviewer-vlm.exe` を
   一時候補へ実ファイルでコピーし、現ソースの identity と一致してから `vendor/vlm-worker/` へ公開する。
   バックアップの欠落・不一致では配置せず、固定版ソースのセットアップ手順を案内する。

### bootstrap で取れないもの

- **`vendor/miv-sound/`**: 上流の無改変配布物を取得して代用しない。
  `scripts/build-miv-sound.ps1` による候補のビルド→確認→明示承認、または承認済みの
  `C:\home\mimageviewer_vendor_backup\miv-sound-<ver>\artifact\` から実体を戻す。
  固定値は `config/miv-sound.rs`、検査用manifestと通知は `third_party/miv-sound/<ver>/`。
  詳細は [mIV Sound のビルド](miv-sound-build.md)。

- **`vendor/vst3-host/mimageviewer-vst3-host.exe`**: VST3 SDK の DL が ~490 MB と
  大きいので bootstrap には含めていない。以下のいずれかで配置する:
  - **既存ビルド済み exe をコピー** (推奨): 別 worktree やバックアップに残っている
    `mimageviewer-vst3-host.exe` と必須の `vcrt/` (公式CRT4本) を
    `vendor/vst3-host/` に実ファイルでコピーする。現ソースidentityが一致する成果物のみ再利用可。
    SDK不要だが、exe単体のコピーではhostを直接起動できない
  - **CMake で再ビルド**:
    ```bash
    bash scripts/setup-vst3-sdk.sh
    cmake -S crates/vst3-host -B crates/vst3-host/build -G "Visual Studio 18 2026" -A x64
    cmake --build crates/vst3-host/build --config Release
    ```
    CMake target は `vendor/vst3-host/mimageviewer-vst3-host.exe` へ直接出力するので
    `build/Release/` からの手動 cp は不要。詳細は下の「VST3 host bridge 管理」節を参照。
    ⚠ **古い別 worktree の exe を流用しないこと**: `crates/vst3-host/` の C++ ソース
    (`protocol.h` 含む) は頻繁に変わる。IPC プロトコルが現行 Rust 側とずれた exe を
    使うと bridge が起動直後にクラッシュし、VST3 有効時に動画再生が「激重」になる
    (2026-05-14 実害)。バージョンが合うか不明なら必ず再ビルドする。
- **TensorRT pack** (`vendor/tensorrt-cache/`): 開発時には不要。pack 配布作業時
  だけ `scripts/setup-tensorrt-pack.ps1` を回す

### 消えると再取得できないもの — ツリー外バックアップ必須

`bootstrap-vendor.sh` で再取得できる物 (pdfium / libraw / ort / ffmpeg / susie) と違い、
**以下は失うと復旧手段が限られる / 無い**:

- **`vendor/models/*.onnx`** — 固定の原本をツリー外バックアップから戻す。
  高画質用 4 本は追加取得へ移したので、新しい本体を起動しても `models\` へ展開されない。
  バックアップが無い場合は、取得済みの高画質モデルの組の実ファイルから戻し、
  `tools/hq_model/build_hq_addon.py` と登録表の bytes / SHA-256 で照合する。変換して代用しない。
  [来歴と未確認事項](hq-model-provenance.md) と [作成手順](../tools/hq_model/README.md) を参照。
  YuNet だけは例外で、`bootstrap-vendor.sh` の固定ハッシュ検証付き取得で復旧できる。
- **`vendor/vst3-host/mimageviewer-vst3-host.exe`** — 再ビルドには VST3 SDK
  (~490 MB) + cmake が要る。古い exe の流用は上記の通り不可。
- **`vendor/vlm-worker/mimageviewer-vlm.exe`** — 現ソースと一致する exe は CMake / Vulkan SDK
  なしで再利用できる。失った場合はまず上記バックアップから検証付きで復旧する。
  バックアップが無ければ、固定版ソースを取得して再ビルドする (下の「ローカル AI 説明文 worker」)。

そのため `vendor/models/`・`vendor/vst3-host/`・`vendor/vlm-worker/` は**リポジトリツリー
(`C:\home\mimageviewer` 配下) の外**へコピーを置く。現在のバックアップ先:

```
C:\home\mimageviewer_vendor_backup\
  ├ models\        (*.onnx 一式)
  ├ vst3-host\     (mimageviewer-vst3-host.exe と vcrt\ の公式CRT4本)
  └ vlm-worker\    (mimageviewer-vlm.exe)
```

- **定期ジョブは不要**。`vendor/` の中身は静的なので、モデル追加や vst3-host を
  再ビルドした**ときだけ**バックアップを取り直す。hostはexeと `vcrt/` を含む
  ディレクトリ全体を `C:\home\mimageviewer_vendor_backup\vst3-host` へ実ファイルでコピーする。
- **復旧手順**: `vendor/` 消失時、`bootstrap-vendor.sh` でモデルを固定値照合付きで戻した後に
  `cp -r C:/home/mimageviewer_vendor_backup/vst3-host vendor/` で host を埋め戻す。
- **背景**: worktree junction 事故 ([git-workflow.md](git-workflow.md) 参照) で `vendor/` は
  2026-05 に複数回全消失している。再取得可能な物は bootstrap で戻るが、models は
  戻らないため、この外部バックアップが最後の砦になる。

### Real-CUGAN の Slice 版 (§1.1210)

同梱版は MIT ライセンスの Real-CUGAN の改変版。DirectML が負の幅の Pad に
ゼロを返すため、切り抜き5か所を Slice に置換し、不要ノードを削除した。重みは変更しない。
出荷ファイルを作る唯一の経路は `scripts/patch_realcugan_onnx.py INPUT OUTPUT`。
`.pth` は保管されておらず、`convert_realcugan_to_onnx.py` の再エクスポート品で代用しない。
再現環境は onnx 1.21.0 / protobuf 7.34.1 (検証は ORT CPU 1.24.4)。
モデルは修正前後とも縦・横が偶数の入力だけを受け付ける。
原本は v0.6.0 以来 `models/realcugan_4x_conservative.onnx` に Git LFS で追跡されており、
下表の原本 SHA-256 と同じ。このファイルを INPUT に使えるが、`vendor/` へそのままコピーしない。

| ファイル | bytes | SHA-256 |
| --- | ---: | --- |
| 原本 (負の Pad) | 5,655,602 | `c2b0dce466dc845d8953ab3d8a0bb358b6febaa3885a528043f1ae61e5c36741` |
| 同梱 Slice 版 | 5,649,435 | `479e71ae87f5cdb4510b132e915674f29f4c1170fd40f154c4e5dfe7d75b8196` |

統合時は原本を `C:/home/mimageviewer_vendor_backup/models/realcugan_4x_conservative.original-pad.onnx` として保持し、
修正版を `C:/home/mimageviewer_vendor_backup/models/realcugan_4x_conservative.onnx` へ配置する
(`MIV_MODEL_BACKUP` 指定時はそのフォルダを使う)。
復旧は `bash scripts/bootstrap-vendor.sh`。同梱4モデルの固定値は
`src/ai/embedded_model_pins.rs` が正本で、既存ファイルが違えば検証済みの控えから置き換える。
控えも違えばコピーせずエラーにする。Real-CUGAN の控えの再作成は次のとおり。

```bash
python scripts/patch_realcugan_onnx.py "${MIV_MODEL_BACKUP:-C:/home/mimageviewer_vendor_backup/models}/realcugan_4x_conservative.original-pad.onnx" "${MIV_MODEL_BACKUP:-C:/home/mimageviewer_vendor_backup/models}/realcugan_4x_conservative.onnx"
bash scripts/bootstrap-vendor.sh
python scripts/patch_realcugan_onnx.py --check-pads vendor/models/*.onnx
```

`MIV_MODEL_BACKUP` は既定のツリー外バックアップの `models`、または指定した復旧元を使う。
固定値更新前には必ず `--check-pads <file>` で計算された Pad 幅を CPU 評価する。
旧インストールのモデルはサイズが異なるため、既存の展開処理で置き換わる。
TensorRT の既存エンジンの計測はプロセス内経路だけで、worker 経路は未確認 (§1.1210 担当)。
公開済みの Real-CUGAN のエンジンは `trt_engine_table` の固定値で検証されるので、そのまま再梱包できる。
今後エンジンを作り直すときは新モデルから作り、`trt_engine_table` も更新する。旧モデルで作った
build-summary は、`build_trt_pack` が埋め込み ONNX と照合して不一致にする。

### MI-GAN の抽出版 (§1.1214)

作者の ONNX 変換物は uint8 の `image` / `mask`（可変サイズ）を受け取り、内部でリサイズ・正規化・合成する。
mIV の `ui_erase.rs` / `edit_source.rs` は float の `input` [1,4,512,512] → `output` [1,3,512,512] を渡すため、
ラッパーを外して generator だけを抽出し、入出力名を合わせる。重みの内容は旧同梱版と同じで、製品側の前後処理は変えない。
出荷ファイルを作る唯一の経路は `scripts/extract_migan_core.py INPUT OUTPUT`。
再現環境は onnx 1.21.0 / protobuf 7.34.1。入力・出力の SHA-256 が違えば書き込まず終了する。

- 上流: [Picsart-AI-Research/MI-GAN](https://github.com/Picsart-AI-Research/MI-GAN)、重みは `LICENSE-WEIGHTS` の MIT。
- 作者の変換物: [andraniksargsyan/migan の migan.onnx](https://huggingface.co/andraniksargsyan/migan)。
- 旧同梱版の取得元: [lxfater/inpaint-web](https://huggingface.co/lxfater/inpaint-web)。

| ファイル | bytes | SHA-256 |
| --- | ---: | --- |
| 作者の変換物 (入力) | 29,546,882 | `593eba0b7e04730f1b61c0a3cbca68d97d8d6a7ff5c6a44a7b9d7fcd880fc5ae` |
| 抽出 generator (同梱) | 29,542,969 | `9cad7dd327ce07f0f5b16126f946a4555e3a663d8b7dd11e5112b3fe9a3d93c9` |
| 旧同梱版 (lxfater) | 29,541,096 | `bb7189b2523b8485d9dd6baa2e7e8bccce4493760daa33ffcd432f667945bf62` |

統合担当が行う配置手順（抽出スクリプトは配置しない）:

1. 控えの `models/`（既定 `C:/home/mimageviewer_vendor_backup/models`、`MIV_MODEL_BACKUP` 指定時はそのフォルダ）で、
   旧版を `migan.original-lxfater.onnx`、取得した作者の変換物を `migan.upstream-andraniksargsyan.onnx` として保持し、上表と照合する。
2. 下のコマンドで抽出版を作り、控えの `migan.onnx` に配置し、`--check-pads` で Pad 幅を確かめる。
3. `bash scripts/bootstrap-vendor.sh` で vendor を戻す。`src/ai/embedded_model_pins.rs` の pin を読み、
   控えも違えばコピーせずエラーになる。bootstrap 自体の変更は不要。

```bash
python scripts/extract_migan_core.py "${MIV_MODEL_BACKUP:-C:/home/mimageviewer_vendor_backup/models}/migan.upstream-andraniksargsyan.onnx" "${MIV_MODEL_BACKUP:-C:/home/mimageviewer_vendor_backup/models}/migan.onnx"
python scripts/patch_realcugan_onnx.py --check-pads "${MIV_MODEL_BACKUP:-C:/home/mimageviewer_vendor_backup/models}/migan.onnx"
```

Git LFS の `models/migan.onnx` は作者の変換物 (上表の入力、`593eba0b…`) で、`extract_migan_core.py` の INPUT に使える。
同梱するのは抽出版なので、そのまま `vendor/` へコピーしてはいけない (サイズが違い、pin の照合で止まる)。
2026-12-24 より前の履歴の `models/migan.onnx` は旧同梱版 (lxfater)。履歴は書き換えない。
通常版の展開済みモデルはサイズが違うため既存の展開処理で置き換わる。portable は新しい同梱ファイルを使う。
旧同梱版と抽出版の比較 (管理者が合成入力 36 件で実施、onnxruntime 1.24.4): CPU・DirectML とも出力差 0、非有限値なし。
時間の中央値は DirectML で旧 17.2 ms / 新 17.7 ms (RTX 4090、2026-12-24)。製品の画面での確認ではない。
MI-GAN は TensorRT 設定でも本体プロセスの DirectML で実行し、worker は拒否するため、エンジンの再作成・再取得は不要。
realesr-general-x4v3 (BSD-3-Clause)・Real-CUGAN (MIT)・MI-GAN (MIT) の全文・著作権表記と変更内容はルートの `AI-MODELS-LICENSE.txt` に収録し、
配布物とアプリの「バージョン情報」から確認できる。

### 前提環境変数 / ツール

- `gh` (GitHub CLI) 認証済み — pdfium / ffmpeg の release 取得に必要
- `rustup target add i686-pc-windows-msvc` 済み — susie 32bit ワーカービルド
- `LIBCLANG_PATH` 環境変数登録済み — FFmpeg の bindgen 用 (下の「FFmpeg LGPL DLL
  管理」節に詳細)
- `cmake` + Visual Studio 2026 (18) BuildTools + NASM — TurboJPEG / vst3-host ビルド
- `unzip`, `tar`, `curl` — setup スクリプト群が使う
- `python` — bootstrap のモデル固定値表の読み取り、モデル修正・検査に必要

### Windows SDK FXC (ビルド時の shader コンパイラ)

Windows 向け `build.rs` は動画 native presenter と静止画 NIS / Anime4K VL の
DXBC を生成するため、Windows 10/11 SDK の x64 `fxc.exe` を必要とする。
`MIV_FXC_PATH`、`WindowsSdkVerBinPath/x64`、`Program Files (x86)/Windows Kits/10/bin`
の版別 `x64`、PATH の順に探す。見つからなければビルドを止め、SDK の
Desktop C++ tools の導入か `MIV_FXC_PATH` の指定を案内する。実行時には FXC を追加配布しない。

動画は従来の naga 27 / SM5.0 / `/O3` のまま。静止画は wgpu-hal と同じ
naga 30.0.1 (`naga_wgpu` 別名、完全版固定) / SM5.1 / `/Ges` / 既定 O1 で生成する。
静止画には DEBUG 用の `/Zi /Od` 版も埋め込み、root egui-wgpu と同じ
`InstanceFlags::from_build_config().with_env()` で選ぶ (`WGPU_DEBUG` を含む)。
生成物は `OUT_DIR` に置き `include_bytes!` で内包する。Windows 以外では FXC を要求せず WGSL を使う。
生成契約と wgpu 更新時の検証は [表示パイプライン §2.4.1](display-pipeline.md#241-フルスクリーン静止画の-gpu-lanczos3-縮小標準拡大と選択式拡大) を参照。

## mimalloc の一時 vendor（§1.666）

`mimalloc` 0.1.52 → `libmimalloc-sys` 0.1.49 の v3 C ソースだけを、上流無改変の
mimalloc v3.5.3 に置き換える。root の `[patch.crates-io]` から
`vendor/libmimalloc-sys` を参照し、アロケータの選択・feature・環境変数は変えない。
取得元、checksum、FFI の調整、終了時不具合の根拠、検証の限界は
[PATCHES.md](../vendor/libmimalloc-sys/PATCHES.md) を正本とする。
公式ラッパーが mimalloc v3.4.1 以上を同梱したら、一時 vendor を撤去して公式版へ戻す。
`scripts/check-dependency-updates.ps1` の自動表でラッパーの更新を確認する。

## PDFium 管理

PDF サポートは PDFium ライブラリ (Google Chrome の PDF エンジン) を使用する。
DLL は exe に `include_bytes!` で埋め込まれ、初回起動時に
`%APPDATA%\mimageviewer\pdfium.dll` に展開される。

### マルチプロセス並列レンダリング

PDFium はスレッドセーフではないため、マルチプロセスで並列化している。
`mimageviewer.exe --pdf-worker` で起動したワーカープロセス (設定 3〜10、既定 5) が
各自独立に PDFium を初期化し、stdin/stdout バイナリプロトコルでメインプロセスと通信する。
ワーカーは GUI を持たず、メインプロセス終了時に自動終了する。
設定値は App 起動時に static snapshot へ 1 回だけ固定し、pool の遅延初期化時には
`Settings` を読み直さない。このため変更は、最初に PDF を開いた時期にかかわらず次回起動から有効。

### セットアップ

```bash
bash scripts/setup-pdfium.sh        # DLL をダウンロード (vendor/pdfium/bin/pdfium.dll)
bash scripts/setup-pdfium.sh check  # 新しいバージョンの有無を確認
```

- **ソース**: [bblanchon/pdfium-binaries](https://github.com/bblanchon/pdfium-binaries)
  (毎週月曜に Chromium 最新版から自動ビルド)
- **アセット**: `pdfium-win-x64.tgz` (V8 なし版、軽量)
- **現在のバージョン**: `chromium/8230` (`162.0.8230.0`、2026-12-24 更新)。
  `vendor/pdfium/VERSION` と資産照合・hash は [更新記録](dependency-update-20261224.md) を参照
  (前回の 8206 は [2026-12-14 の記録](dependency-update-20261214.md))

### リリース前チェック (必須)

**リリースビルドの前に必ず以下を確認すること:**

1. `bash scripts/setup-pdfium.sh check` を実行し、新しいバージョンがないか確認
2. 新しいバージョンがある場合は `bash scripts/setup-pdfium.sh` で更新
3. 更新した資産からライセンス全文を作り直し、検査する (利用者へも PowerShell で渡せる):

   ```powershell
   python scripts/generate-pdfium-license.py
   python scripts/generate-pdfium-license.py --check
   ```

   `PDFIUM-LICENSE.txt` の差分で、同梱版・内部部品の増減・ライセンスと著作権表記の変化を確認する。
   内部部品のライセンスで「配布文書に帰属文を書く」条件が増えていないか確認する (現在は FreeType と IJG)。
   形式の正本はこのスクリプトだけ。`LICENSE`、`licenses/pdfium.txt`、残りのファイル名順に全文を連結し、
   freetype の Latin-1 を UTF-8 (BOM なし) へ変換、改行は既存の `LIBAVIF-LICENSE.txt` と同じ LF に揃える。
   HTML で配られるライセンス (`rust-library.html`) は文字だけに直し、同じ本文が何度も出る所は、2 回目から「(same text as: 最初に出た所の名前)」とだけ書く (2026-12-24、8230 から)。
   Windows の現行メモ帳でも読める。行末空白・末尾空白行は削らず、最終改行が無い本文には改行を補い、
   各節の後に区切り用の空行を1行加える。`--check` は改行形式だけを無視して全体を照合する。
   About の `pdfium_notices_match_all_vendor_files_and_version` テストが同じ検査モードを実行し、
   版・見出し・ファイルの増減・本文が一致しなければ再生成コマンド付きで失敗する (Python 必須)。
4. About の PDFium の行と内部部品を含む全文、`installer/mimageviewer.iss` と
   `scripts/build-portable.ps1` の配布リストを確認し、installer / portable のルートに
   `PDFIUM-LICENSE.txt` が入ることを確認する。単体 exe 版は core の About に全文を埋め込む。
5. 更新後は PDF の表示が正常か動作確認してからリリース

## ONNX Runtime 管理

AI 機能 (アップスケール・ノイズ除去・消しゴム) は ONNX Runtime + DirectML EP を
使用する。`ort` クレートの `load-dynamic` 機能で、メイン exe は静的リンクせず、起動時に
`%APPDATA%\mimageviewer\onnxruntime.dll` を動的ロードする。DLL は PDFium と同様
`include_bytes!` で exe に埋め込み、process 共通 AI runtime 初期化 worker が APPDATA へ展開する。

`onnxruntime.dll` は Microsoft の動的 CRT build なので、公式 VC/Redist 由来の
`msvcp140.dll` / `msvcp140_1.dll` / `vcruntime140.dll` / `vcruntime140_1.dll` を
app-local 配置する。単体 launcher は versioned runtime directory へ hash 検証付きで展開し、
portable / 開発 build は exe 隣へ loose 配置する。利用者による追加セットアップは不要。
由来、版、署名、hash の正本は `vendor/vcrt/provenance.json` とし、native dependency 更新時は
`scripts/check-vcrt-pe-dependencies.ps1` を通して4本を一体更新する。

GUI process の ORT constructor は process 共通 `AiRuntimeInitOwner` だけが worker 上で一度実行する。
App / Remote / materializer は同じ Ready / Failed terminal snapshot を使い、UI thread は待たない。
`ort` 2.0.0-rc.15 は upstream `17ed727` 相当の修正を含むため、ローカルforkは使用しない。
dynamic load / export / C API version の初期化失敗を ORT API に再入せず
`LoadDynamicError` として返す。環境は `build()` で生成し、同じprocess共通の初期化結果に
保持して各 `Session::builder(&environment)` へ渡す。

### ORT の telemetry 設定

2026-12-07 の利用者決定により、ORT の telemetry は無効にする。
本体系列の environment の生成は `ai::runtime::build_ort_environment` に集約し、最後の
`builder.with_telemetry(false).build()` で明示的に設定する。
DirectML / CPU、TensorRT pack、TRT 推論 worker・builder、本体の Rust 開発ツール、
vendor DLL を直接使うテストもこの生成口を通る。portable も設定は同じ。
ログの logger と Warning / Verbose の選択は従来の共通生成口の規則を維持する。
本体へ依存しない独立 workspace member `tools/local_adjust_lab` は
`ensure_lab_ort_loaded` の 1 箇所で `with_telemetry(false)` を付けてから build する。
workspace の ORT 依存は本体とこの crate の 2 つで、環境生成もこの 2 つの生成口を使う。

ローカルの ort 2.0.0-rc.15 のソースでは、builder の既定は `telemetry: true`。
`build()` は true なら `EnableTelemetryEvents`、false なら `DisableTelemetryEvents` を呼ぶ。
内部の bool は非公開なので、回帰テストは生成箇所の棚卸しと本体の共通生成口への接続、
false を指定してから build することをソースで検査する。設定の削除・true への変更・
共通口の迂回・独立 crate の停止設定の削除・新しい生成箇所の追加を検出する改変テストも併設する
(今回の実行は未実施)。走査はリポジトリルートから行い、tools、scripts、root 直下を含む
Rust / Python ソースを対象とする。vendor / target / build、仮想環境、生成物や link は除く。
ソース検査は Rust の完全な意味解析ではなく、現在使用する API の表記と参照数を対象とする。
別名 import やマクロ等へ生成方法を変えるときは、検査の棚卸しも更新する。

別の Python ORT を使う開発用スクリプトも、各 `import onnxruntime as ort` の直後に
`ort.disable_telemetry_events()` を呼び、セッション生成前に停止する。
対象は scripts/ の 2 本 (autotag-eval/run_tagger.py と patch_realcugan_onnx.py)、tools/detector_probe の 1 本、tools/mangajanai_model の 1 本、
tools/depth_spike の 4 本、tools/depth_model の 1 本 (9 ファイル・10 import・直接の session 生成 8 箇所)。
直接 session を作らず run_compare 経由で使うスクリプトも含め、各停止を外す改変をソース検査が拒否する。
これは ORT の telemetry events の設定であり、DirectML 自体や OS・他の依存物を含めた
すべての通信の不在を検証したものではない。`privacy.html` の変更判断は統括に残す。

### セットアップ

```bash
bash scripts/setup-ort.sh           # 既定バージョン (1.24.4) をダウンロード
bash scripts/setup-ort.sh 1.24.4     # バージョン指定
```

- **ソース**: NuGet `Microsoft.ML.OnnxRuntime.DirectML` (Microsoft 公式ビルド)
- **CDN**: `https://globalcdn.nuget.org/packages/microsoft.ml.onnxruntime.directml.<VERSION>.nupkg`
- **現在のバージョン**: `vendor/ort/VERSION` を参照

### バージョン互換性

`ort-sys::ORT_API_VERSION`（`ort::MINOR_VERSION`）は選択した `api-*` featureで決まる。
`load-dynamic` は DLL のminor版がこの値より小さいと `BadVersion` で拒否する。
ort更新時は既定featureだけで判断せず、workspace全体のfeature統合とDLLのAPI互換性を確認する。

- ort 2.0.0-rc.15: 全consumerで `default-features = false` と `api-24` を指定。
  DirectML 1.24.4 と TensorRT pack の GPU 1.24.2 はともに API 24 を満たす。
- rc.15既定の `api-31` は入れない。`api-25` 以上と `download-binaries` が
  `cargo tree -e features -i ort --workspace --locked --offline` に入らないことを確認する。
- `download-binaries` / `tls-native` / `copy-dylibs` は使用せず、DLLは既存のvendor管理を続ける。
  2026-10-28 の入力hash・検証結果は [依存物更新記録の段B](dependency-update-20261028.md#dependency-stage-b) を参照。

### DirectML.dll について

OS 同梱版の古さに依存しないよう、NuGet `Microsoft.AI.DirectML` **1.15.4** の
`bin/x64-win/DirectML.dll` を同梱する (§1.1015、実装済み・レビューとテストは未実施)。
これは ORT `Microsoft.ML.OnnxRuntime.DirectML` 1.24.4 の NuGet 依存版。
RTX 4070 SUPER の報告では DirectML の登録が DXGI_ERROR_UNSUPPORTED で失敗して
CPU へ移行したが、報告者の DLL の版は未確認で、OS 版の古さが原因とは確定していない。

- **非ポータブル (インストーラ版・単体 exe 版)**: core に `include_bytes!` で埋め込み、
  共通 AI 初期化 worker が `onnxruntime.dll`・`onnxruntime_providers_shared.dll` と
  同じ `data_dir` に展開してから `ort::init_from` を呼ぶ。既定は
  `%APPDATA%\mimageviewer\`、`--data-dir` 指定時はその場所。
- **ポータブル**: 3 本とも exe の隣に loose 配置し、読み込み前に存在を確認する。
- **読み込みの優先**: 統括の同じ vendor ORT を使った確認では、DirectML は EP 登録時に
  遅延読み込みされ、ORT と同じフォルダの DLL が System32 より優先された。
  この確認と製品差分の検証は区別する。今回追加した子プロセステストは同梱あり／なしを別々に検査する (未実行)。
- **TensorRT**: pack の ORT は別物で DirectML を使わない。pack 不在・DLL 読み込み失敗は
  共通の DirectML 前処理へ合流する。ORT 読み込み成功後の environment build 失敗は
  既存どおりエラーで終了し、異なる DLL で再初期化しない。
- **更新・手置き DLL**: 既存 `extract_embedded_file` と `.sha256` サイドカーを使う。
  ファイルのサイズまたは記録ハッシュが異なると埋め込み版へ上書きする。サイドカーが無ければ
  ファイルをハッシュ照合する。同サイズの DLL だけを差し替えて古いサイドカーを残した場合の
  改変検出は、この共通方式の対象外。展開失敗は既存の初期化失敗のログ・通知へ返す。

取得・復旧は `bash scripts/setup-ort.sh`。`DIRECTML_VERSION` と固定 SHA512 を持ち、
nupkg の SHA512 を照合した後に DLL と `LICENSE.txt` / `ThirdPartyNotices.txt` を
`vendor/ort/DirectML-LICENSE.txt` / `DirectML-ThirdPartyNotices.txt` へ配置する。
版の記録は `vendor/ort/DIRECTML_VERSION` (ORT の版は従来の `VERSION`)。
bootstrap は ORT、DirectML、通知、版ファイルの全セットがあることを確認する。
SHA512 の照合には Git Bash / MSYS2 の `openssl` を使う。

**ORT 更新時は必ずその NuGet の Microsoft.AI.DirectML 依存版を確認する**。
DirectML の版を変えるときは setup の版・取得元・固定 SHA512 を合わせ、展開した x64 DLL の
版・Microsoft の署名・SHA256・ライセンス／第三者通知を照合する。
1.15.4 の DLL は 18,527,776 バイト、SHA256
`9c9e6d822561c6c41b90e6994b3e8857cf1d66dbfb1e0c4c799c7c89b4e92da1`。
Microsoft の署名を維持し、mIV の署名で再署名しない。release の vendor/ort 全体と
portable のパッケージ全体は PE gate の対象なので、DirectML も Microsoft 署名を検査する。

ライセンスと第三者通知はインストーラ・portable に同梱し、単体 exe を含む全構成の
「バージョン情報」で全文を表示する。アプリに組み込んで配布し、DLL 単体で配布しない。
ライセンスのデータ収集条項に対する公開文言の判断は統括へ引き継ぐ。

## Susie 32bit ワーカー管理

Susie 画像プラグイン (`.spi`, 32bit DLL) は 64bit メインプロセスから直接ロードできないため、
`mimageviewer-susie32.exe` という 32bit のワーカープロセスを子プロセスとして起動して使う。

### exe 埋め込み + APPDATA 展開方式 (PDFium と同じパターン)

- 32bit ワーカーは `include_bytes!` でメインの `mimageviewer.exe` に埋め込む。
- 初回起動時に `%APPDATA%\mimageviewer\mimageviewer-susie32.exe` に展開される。
- インストール先 (`Program Files`) には追加ファイルを置かない。
- 展開時のサイズ一致チェックで、同一バイナリなら書き戻しをスキップ。

### セットアップ (メインビルド前に必須)

```bash
bash scripts/setup-susie-worker.sh
# 内部で以下を実行:
#   cargo build --release --target i686-pc-windows-msvc -p mimageviewer-susie32
#   cp target/i686-pc-windows-msvc/release/mimageviewer-susie32.exe vendor/susie-worker/
```

- 前提: `rustup target add i686-pc-windows-msvc` 済みであること。
- 出力: `vendor/susie-worker/mimageviewer-susie32.exe` (.gitignore)。
- メイン exe のリリースビルド前には **必ず** 実行する。未実行だとコンパイル時に
  `include_bytes!` が失敗する。

## FFmpeg LGPL DLL 管理

動画インライン再生 (フルスクリーンで MP4 / MKV / MOV / AVI / WMV / MPG / MPEG /
HEVC / AV1 を再生する) のために、FFmpeg の **LGPL shared build** を vendor に置く。

⚠️ **配布形態はランチャー方式**。製品 (release / dev-runtime 等) の `ffmpeg-the-third` は MSVC import library 経由で
通常リンクされ、Windows ローダが exe ロード時 (= Rust コードが走るより前) に DLL を
解決するため、PDFium / ONNX Runtime のような「include_bytes! → APPDATA 展開」方式は
直接の本体には適用できない (ローダの解決タイミングに間に合わない)。当時の rustc 経由の
link.exe では `/DELAYLOAD` の Delay Import Directory が空だったが、現在の rust-lld では動作する。
`build.rs` は Windows ターゲットで出力 profile ディレクトリ名が `debug` のときだけ、FFmpeg 6 DLL と
一部のシステム DLL を遅延読み込みにして、テストごとのプロセス固定費を減らす。
FFmpeg の vendor `.lib` は MinGW 長形式のため `/DELAYLOAD` だけでは通常 import に残る。
debug では DLL の export から短形式 `.lib` を `OUT_DIR` 内に生成して優先し、生成失敗はビルドエラーにする（vendor 原本は変更しない）。
製品は通常 import とランチャーの配置を維持し、FFmpeg DLL の欠落時に exe ロード自体が失敗する
挙動は変えない。debug では最初の呼び出し時に標準検索順で DLL を探すため、テスト用 DLL は
引き続き `setup-test-dlls.ps1` で `target/debug/` (Cargo / nextest が PATH に加える場所) に置く。
FFmpeg のモジュールが読み込み済みである必要がある処理は `ffmpeg_loader::ensure_modules_loaded` を通す。
debug では標準検索順の `LoadLibraryW` で6本を読み込み、DLL 欠落を遅延ロードの SEH ではなく Err として返す。
成功・失敗を一度だけ保持し、`init()` と fingerprint の入口でもこの保証を使う。参照はプロセス終了まで保持する。
設計と計測は [test-speed-report.md](test-speed-report.md) を参照。

そこで **launcher が core・remote service・EPUB converter・MCP adapter・music-video editor・browser native host・FFmpeg DLL・VC runtime・mIV Sound bundle を内包する構成**で「単体 exe 配布」を実現している:

```
配布する mimageviewer.exe (= ランチャー、crates/launcher/ が生成)
├── include_bytes! で内包:
│   ├── mimageviewer-core.exe   (本体、ffmpeg-the-third を import library リンク)
│   ├── mimageviewer-remote.exe (本体と remote-ipc protocol version を共有、Web UI 資産も内包)
│   ├── mimageviewer-epub-pdf.exe (EPUB → PDF 変換器)
│   ├── mimageviewer-mcp.exe     (AI 連携の stdio adapter、console subsystem / CRT 静的リンク)
│   ├── mimageviewer-musicvideo.exe (音楽ビデオエディタ)
│   ├── mimageviewer-browser-host.exe (ブラウザ native host)
│   ├── effetune/mIV Sound.vst3/ (全体を同梱。版と入力一覧は config/miv-sound.rs と承認 manifest が正本)
│   ├── app-local VC runtime 4 DLL (Microsoft 署名を保持)
│   ├── avcodec-61.dll
│   ├── avformat-61.dll
│   ├── avutil-59.dll
│   ├── avfilter-10.dll
│   ├── swscale-8.dll
│   └── swresample-5.dll
└── 起動時の動作:
    1. %APPDATA%\mimageviewer\runtime\<version>\ に上記 exe / DLL と app-local VC runtime を展開
       (版別 SHA-256 sidecar で照合し、不一致なら atomic replace)
       EffeTune は同ディレクトリ下の不変世代へ全hash検証して公開し、atomic更新するのはcurrent pointerだけ。
       一覧・サイズ・更新時刻・作成時刻とstampが一致すれば再hash／write lockなし。修復失敗もcore起動を継続。
    2. std::process::Command で mimageviewer-core.exe を spawn (引数 forward)
    3. core が使用中lockを引き継いだ通知後にランチャー終了 (coreの通常終了は待たない)
```

ランチャーは **FFmpeg API を一切呼ばない** ので Windows ローダの DLL 解決問題に
直撃しない。core を spawn する時点で展開済み DLL が同じディレクトリにあるので、
Windows の DLL 検索順 (exe 同居が最優先) で確実に解決される。

先頭引数が `--mcp` の時は MCP exe だけを展開し、標準入出力を継承して起動する。
core/EffeTune の準備や activate はせず、子の終了まで runtime lease と MCP marker を保持する。

**バージョン別 runtime ディレクトリ**: `runtime\<version>\` のように分けることで、
古い core / remote / EPUB worker / MCP / editor / browser-host が走行中に新ランチャーが上書きしようとして file lock で失敗する事象を回避
(Codex レビュー助言)。core の起動完了・初回描画後、短命の背景 worker が現在実行中の
`CARGO_PKG_VERSION` と使用中lockで保護された版を残し、他の版を best-effort 削除する。
coreはexeの版directoryと固定EffeTune世代のshared leaseを寿命中保持し、launcherもcoreへの
引き渡しまで保持する。清掃はcandidateのexclusive leaseと抽出／公開lockを非blocking取得し、
削除完了まで保持する。cooperative lockは削除対象外の `runtime/.locks/` に置き、微小なfileを永久保持する。
launcherは版directoryを作る前に外側版leaseを取得する。旧launcherのpublisher互換用lockも併用する。
workerが実行中process画像を一度だけ列挙し、候補内の画像があれば旧版も
保持する。同版の別coreが存在する間は全旧EffeTune世代を保守的に保持する。未知の名前と再解析ポイントは
残し、削除失敗はログだけで次回起動へ回す。ダウングレード時には新しい版も削除対象となり、
その版を再び起動すると launcher が再展開する。portable は清掃しない。

**ビルド順序**: cargo は同一ワークスペース内 bin の依存順序を表現できないので
`scripts/build-release.{sh,ps1}` が 7 段階に分けて呼ぶ:
1. `cargo build --release --bin mimageviewer-core` → 本体生成 (package `mimageviewer` 内の bin なので `-p` 不要)
2. `cargo build --release -p mimageviewer-remote --bin mimageviewer-remote --features embedded-web-assets`
   → Web UI 資産を内包した remote service 生成
3. `cargo build --release -p epub-pdf-worker --bin mimageviewer-epub-pdf` → EPUB converter 生成
4. `cargo build --release -p mimageviewer-mcp --bin mimageviewer-mcp` → MCP adapter 生成
5. `cargo build --release -p musicvideo-editor --bin mimageviewer-musicvideo` → 音楽ビデオエディタ生成
6. `cargo build --release -p mimageviewer-browser-host --bin mimageviewer-browser-host` → ブラウザ native host 生成
7. `cargo build --release -p mimageviewer-launcher --bin mimageviewer` → ランチャー生成 (core + remote + EPUB worker + MCP + editor + browser-host + EffeTune bundle 等を include_bytes!)。**bare `cargo build --release --bin mimageviewer` は失敗する** (`no bin target named mimageviewer in default-run packages`。`mimageviewer` bin は package `mimageviewer-launcher` にあり workspace default-members 外なので `-p` 必須)

ラッパーは 7 つの cargo 呼び出しすべてで `CARGO_INCREMENTAL=0` を明示する。`Cargo.toml` の
release profile はローカル rebuild 高速化のため `incremental = true` だが、ThinLTO +
rust-lld で stale incremental object が残ると `fast_image_resize` などの SIMD symbol が
release link 時に未解決になることがあるため、配布ビルドは安定優先で incremental を切る。

`cargo build --release` を直接打つ場合は ① → ② → ③ → ④ → ⑤ → ⑥ → ⑦ の順で 7 回打つこと。
ランチャー側 build.rs は Cargo の `OUT_DIR` の形を検査し、その profile と同じ出力 tree の `release` から core / remote / EPUB worker / MCP / editor / browser-host の 6 本を参照する（debug の launcher テストも release 6 本を使う）。子へ差し込まれた `CARGO_TARGET_DIR` や既定値の推測は使わず、想定外の `OUT_DIR` は明示的に失敗する。通常構成では `target/release` となる。wrapper は metadata の `target_directory` と `build_directory` を固定出力先と照合し、`build.build-dir` による分離も開始前に拒否する。
無ければ復旧手順付きで止まる。音響調整も `vendor/miv-sound/VERSION` と
`mIV Sound.vst3/` を必須検証する（固定値は `config/miv-sound.rs`）。`MIMV_EFFETUNE_DIR` で staging root を指定できる。
承認済み入力は `third_party/miv-sound/<ver>/manifest.sha256` の全エントリと照合する。
mIV Sound の正本は [派生版計画](effetune-fork-plan.md)（名前・クレジット §2、保存先・初回コピー §4〜5、配布 §7、説明書 §10）。
候補のビルド・検証・明示承認は [mIV Sound のビルド](miv-sound-build.md) を参照。
公開説明書は `VERSION` の派生版 URL と `DOCS_VERSION` の上流 snapshot を区別し、
生成器・訂正ルールのテストと `--check` を通す。旧 EffeTune URL の301と sitemap を一緒に公開する。
`build-miv-sound.ps1 -Approve -Candidate <ID>` だけが通知・manifest・provenanceと vendor 原本を更新し、
`C:\home\mimageviewer_vendor_backup\miv-sound-<ver>\` に承認物そのものを保存する。
未コミット差分・submodule のずれはビルド前に拒否し、承認前に同じ候補の ctest 成功記録を要求する。
配布署名時は build-dist.ps1 が bundle を target にコピーして PE を署名し、埋め込み元を指定する
(vendor 原本は変更しない)。

release wrapper の出力先と launcher の埋込入力は `<repo>\target\release` の6本に固定する。
browser-host は画像デコード・egui・本体 crate に依存しない軽量な companion。
launcher の通常の展開に含め、インストーラでの native host 登録は行わない。
登録は環境設定の明示操作で `browser-host/<世代>/` へ exe と `config.json` を配置する。
この登録世代は runtime cleanup の対象外。portable ZIP にも exe を同梱するが、登録は無効。
追加 Cargo 引数は停止/build 前に allow-list で検査する (`--features`、feature/lock/offline の指定、
verbose/jobs の指定だけ。正確な一覧は `mcp-integration-plan.md` §15.8)。
各 build の `compiler-artifact.executable` も固定出力と照合し、環境変数や Cargo 設定で出力が
変わった場合は署名/launcher build/内包へ進めない。診断は `json-render-diagnostics` で人が読める形を保つ。
Bash 版の artifact JSON 検査は Python 3 (`scripts/check-cargo-build-output.py`、標準ライブラリのみ) を使う。
PowerShell 版は `ConvertFrom-Json` を使う。

**配布物**:
- 単体 exe 版: `mimageviewer.exe` 1 ファイル (内包する core + remote + EPUB worker + MCP + editor + browser-host + DLL + EffeTune bundle を含む)
- インストーラ版: `mImageViewer_setup.exe` (Inno Setup が同じランチャーを配置)
- どちらも初回起動時に APPDATA に展開、2 回目以降は展開済みなのでスキップして高速

### セットアップ (メインビルド前に必須)

```bash
bash scripts/setup-ffmpeg.sh           # BtbN の n7.1 系・最新の版付き LGPL shared build を取得
bash scripts/setup-ffmpeg.sh check     # 新しい版付きビルドがあるか確認のみ
```

`check` は資産名の major・minor・patch（省略時は 0）・コミット数を数値で比較し、手元が新しい場合も `Up to date.` とする。
取得時も同じ比較で格下げを拒否し、数値が同じで名前が異なる場合や解析不能の場合は失敗する（意図的な入れ直しは `vendor/ffmpeg/VERSION` を削除して再実行）。

- 取得元: [BtbN/FFmpeg-Builds](https://github.com/BtbN/FFmpeg-Builds/releases)
  の `ffmpeg-n7.1*-win64-lgpl-shared-7.1.zip`
  - ローリング `latest` release の `...-latest-...zip` は使わない。日付付き `autobuild-*`
    release にある commit hash 込みの版付き資産だけを選び、`vendor/ffmpeg/VERSION` に記録する
- 出力先:
  - `vendor/ffmpeg/bin/{avcodec,avformat,avutil,avfilter,swscale,swresample}-*.dll`
    — launcher の `include_bytes!` で `mimageviewer.exe` に埋め込み
  - `vendor/ffmpeg/include/`, `vendor/ffmpeg/lib/`
    — `ffmpeg-the-third` の build.rs が `FFMPEG_DIR` 経由で参照
    (`.cargo/config.toml` に `FFMPEG_DIR=vendor/ffmpeg` を設定済み)
  - `vendor/ffmpeg/LICENSE.txt` — LGPLv3-or-later の本文
- 前提: `gh` (GitHub CLI), `unzip`, `curl` が PATH にあること。
  さらに `ffmpeg-sys-the-third` のビルドに **libclang (LLVM/Clang)** が必要。
  Visual Studio Installer の「C++ Clang コンパイラ」コンポーネントを入れるか、
  独立した [LLVM インストーラ](https://github.com/llvm/llvm-project/releases) を使う。
- **環境変数 `LIBCLANG_PATH` を必ず永続登録すること** (一度だけでよい):
  ```powershell
  [Environment]::SetEnvironmentVariable(
      "LIBCLANG_PATH",
      "C:\Program Files (x86)\Microsoft Visual Studio\18\BuildTools\VC\Tools\Llvm\x64\bin",
      "User"
  )
  ```
  パスは VS のエディションによって変わる: `Microsoft Visual Studio\<バージョン>\<エディション>\VC\Tools\Llvm\x64\bin\libclang.dll` を `find`/`Get-ChildItem -Recurse` で探して使う。
  登録後は **PowerShell を開き直す** (現セッションだけ反映するなら `$env:LIBCLANG_PATH = "..."`)。
  未設定だと `cargo build` が `Cannot find clang: 'clang.dll', 'libclang.dll'` で失敗する。
- 新しい worktree で初めて並列ビルドするとき、`ffmpeg-sys-the-third` のビルドスクリプトが libclang の stack overflow
  (`thread 'main' has overflowed its stack`) か `0xc0000005` で落ちることがある。観測は 2026-10-25 (infra-1427-512) と
  2026-11-21 (typing-832) の 2 回で、原因はまだ分かっていない。`cargo test --no-run -p ffmpeg-sys-the-third` で
  ffmpeg-sys だけを先にビルドしてから、もう一度流すと通る (重いビルドは共有 runner 経由で流す)。

### バージョンを上げる場合

FFmpeg メジャーが上がると DLL のメジャー番号が変わる (例: 7.x の `avcodec-61.dll` →
8.x の `avcodec-62.dll`)。以下を **すべて** 揃えて変更する
(ほかに `rg avcodec-61` で出る launcher・scripts の箇所も同じ名前にする):

- `scripts/setup-ffmpeg.sh` の `ASSET_GLOB` (例: `ffmpeg-n8.0*-win64-lgpl-shared-8.0.zip`)
- `src/video/ffmpeg_loader.rs` の `REQUIRED_DLLS` 配列のファイル名
- `build.rs` の `vendor/ffmpeg/bin/avcodec-XX.dll` 等のチェックパス
- `build.rs` の `DEBUG_DELAY_LOAD_DLLS` (debug の `/DELAYLOAD:avcodec-XX.dll` 等。DLL 名一致が必須)
- `build/ffmpeg_delay_imports.rs` の `LIBRARIES` (debug で短形式 import library を作る DLL 名。古い名前のままだと debug ビルドが止まる)

### 動作確認

リリースビルド成果物:
```
target/release/mimageviewer.exe          # 配布用 (ランチャー、~365MB)
target/release/mimageviewer-core.exe     # 本体 (内包される実体、単体では起動不可)
target/release/mimageviewer-mcp.exe      # AI 連携の stdio adapter (launcher 内包)
target/release/mimageviewer-musicvideo.exe # 音楽ビデオエディタ (launcher 内包)
target/release/mimageviewer-browser-host.exe # ブラウザ native host (launcher 内包)
```

`mimageviewer.exe` をダブルクリックすると:
1. `%APPDATA%\mimageviewer\runtime\<CARGO_PKG_VERSION>\` に core／remote／EPUB worker／MCP／editor／browser-host、FFmpeg 6 DLL、VC runtime 4 DLL を展開・検証。mIV Sound は前述の承認 manifest と世代公開の契約に従う
2. core が spawn されて自身のウィンドウを開く
3. 動画フォルダで動画をダブルクリック → フルスクリーンでインライン再生開始

2 回目以降は既存資産のサイズと SHA-256 sidecar を照合して再利用する。EPUB worker、MCP、editor、browser-host、CRT は内容 hash も毎回確認する。mIV Sound の世代検証は前述の契約に従う。

### 開発時に core を直接起動したいとき

ランチャー経由ではなく `target/release/mimageviewer-core.exe` を直接実行したい場合
(デバッガアタッチ等)、FFmpeg DLL を手動でコピーする:
```powershell
Copy-Item vendor/ffmpeg/bin/*.dll target/release/
```
core 側はその時点で同居 DLL を直接使う (APPDATA 展開はランチャー専属の責務)。

### LGPL ライセンス対応 (リリース時に必須)

mIV 自身は MIT、FFmpeg は LGPLv3-or-later。**動的リンク** (DLL を別ファイルとして配布し
`LoadLibrary` する形式) なら互換。`include_bytes!` で exe に埋め込んでも、最終的に
APPDATA の DLL ファイルとして展開されるので動的リンクとして扱える。

リリース前に以下を確認・更新する:

1. **ソフトウェア情報 (環境設定 → ヘルプ)** に LGPL 通知を追記。
   通知文面の canonical 版は `docs/ffmpeg-lgpl-source-distribution.md` の
   "Notice Template" を参照する。
2. **mikage.to に LGPL 対応ソース tarball を配置**: BtbN はリリースタグではなく
   **特定 commit** からビルドするので、タグの tarball では対応ソースにならない。
   `vendor/ffmpeg/VERSION` の `g<hash>` から GitHub の commit アーカイブを取得し、
   `htdocs/mimageviewer/ffmpeg-<BUILD-ID>-source.tar.gz` として転載する
   (手順と検証は `docs/ffmpeg-lgpl-source-distribution.md` の "Corresponding Source")。
   現行 BtbN build は外部ライブラリを DLL 内に含むため、詳細は同ドキュメントと
   `scripts/collect-ffmpeg-lgpl-info.ps1` の出力で確認する。
2.5. **製品ページの FFmpeg 節を同時に更新**: `htdocs/mimageviewer/index.html` の
   「サードパーティ ソフトウェア（FFmpeg / LGPL）」は手書きなので自動追随しない。
   バージョン・対応ソースリンクを新 BUILD-ID に更新し、旧版は「以前のバージョン向けの
   対応ソース」へ移す。アプリ内表記は `build.rs` が `vendor/ffmpeg/VERSION` から
   焼き込むので手当て不要 (2 箇所で運用が違う点に注意)。
3. **DLL ファイル名を改変しない**: `avcodec-61.dll` 等のオリジナル名のまま展開する。
4. **`installer/readme.txt` (Vector 同梱用)** にも LGPL 注記を 1 行追加。
5. **GPL build を絶対に使わない**: BtbN の `*-gpl-shared-*` や gyan.dev の
   "release-essentials" を使うと mIV 全体が GPL 汚染される。`setup-ffmpeg.sh` は
   `*-lgpl-shared-*` のみを取りに行くようになっている。

### Codec 対応範囲

LGPL build には以下が含まれる (主要なもののみ):

| コーデック | 対応 | 出元 |
| --- | --- | --- |
| H.264 / AVC | ✓ | OpenH264 (Cisco) を内蔵 |
| HEVC / H.265 | ✓ | LGPL 互換の libdav1d + 内蔵デコーダ |
| AV1 | ✓ | libdav1d |
| VP9 | ✓ | libvpx |
| MPEG-2 / MPEG-4 / MJPEG / WMV / VC-1 | ✓ | FFmpeg 内蔵 |
| AAC / MP3 / Opus / FLAC / Vorbis / AC-3 / DTS | ✓ | FFmpeg 内蔵 |

x264 / x265 (エンコーダ) は GPL なので含まれない (mIV はデコードしか使わないので無問題)。

### テスト

統合テスト (`tests/susie_integration.rs`) は `MIV_SUSIE_WORKER` 環境変数で
ワーカー exe のパスを直接指定できる。`setup-susie-worker.sh` を走らせて
`vendor/susie-worker/` に配置済みであれば、テストは自動でそれを拾う。

## LibRaw ソース・ライセンス管理

RAW は LibRaw 0.22.3 を CDDL-1.0 で静的リンクする。zlib 1.3.1 と既存の
libjpeg-turbo 静的ライブラリを使い、新しい DLL / exe は追加しない。
エージェント用セットアップは `bash scripts/setup-libraw.sh`（bootstrap に含む）、
更新確認は `bash scripts/setup-libraw.sh check`。この bash 手順は利用者には渡さない。
`vendor/libraw/VERSION` はセットアップが生成し、`build.rs` が `MIV_LIBRAW_BUILD_ID` に
焼き込んでアプリ内の同梱版と対応ソース URL を揃える。欠落・不正なら復旧手順付きで失敗する。

- tracked notice はルートの `LIBRAW-LICENSE.txt` / `ZLIB-LICENSE.txt` /
  `LIBJPEG-TURBO-LICENSE.txt`。installer / portable の双方へ同梱する。
  3 本とも root ファイルから `include_str!` で本体へ埋め込み、バージョン情報で全文を表示する。
  単体 exe 版でも全文と IJG 帰属文を読めることを維持する。
- LibRaw 本体は無改変の公式 tarball、shim は本リポジトリの MIT コード。
- 対応ソースは [docs/libraw-source-distribution.md](libraw-source-distribution.md) に従って
  SHA-256 を照合し、mikage.to へ配置する。tarball は git に入れず、`.sha256` を追跡する。
- LibRaw 更新時はソース・checksum・notice・製品ページの同梱版とリンクを同時に更新し、
  古い配布版の対応ソースと追跡済み `.sha256`、製品ページの旧版リンクも残す。

## VST3 host bridge 管理 (v0.9.0+)

動画音声に VST3 プラグインを挿入する機能 (LUFS 測定 / EQ / 等) のために、
**C++ で書かれた bridge プロセス** (`mimageviewer-vst3-host.exe`) を別途配置する。
詳細は [docs/vst3-integration.md](vst3-integration.md) を参照。

VST3 SDK は **MIT ライセンス化されている** (3.8.0、2025-10-20 以降) ので mIV (MIT) と
互換。bridge ビルド成果物は通常の `include_bytes!` で本体に内包する (PDFium / Susie ワーカーと
同じパターン)。

Windows SDK hosting moduleのMIT原文を `crates/vst3-host/src/sdk/` に保持し、UTF-8 pathを
明示的にUTF-16へ変換するwide API版を保守する。process全体のACPは変更しない。
2026-10-03 v4.3.0 release check: pluginが観測するmodule／CRT load pathは、通常絶対pathが
260 UTF-16単位未満かつ同一pathへの正規化round-tripが成立する場合だけ通常Win32形式にする。
末尾dot／spaceやDOS device名、正規化差分／失敗、260以上は拡張形式を維持する (Codex P2/P3 対応)。
UNC namespace markerは大小文字を区別しない。host内FS検査は拡張形式を維持する。
`GetModuleFileNameW`が保持する `\\?\` とpluginが付加する `/` の組合せによるEffeTune missing-assetsを避ける。
2026-10-02 R2ではhost PE内の `MIV_VST3_HOST_SOURCE_SHA256:` markerを、CMakeLists／include／src／testsの
現ソースhashと照合する。2026-10-12の音響調整窓対応では `src/*.rc`、baseの `assets/icon.ico`、
専用 `assets/effetune.ico`、再生成用 `scripts/generate-effetune-icon.py` も対象に含める。
APPDATA等から旧hostをimportするfallbackはない。
identityは `scripts/vst3-host-identity.ps1` に計算を一本化し、CMakeも同scriptの
`-HashSourceRoot` を使う。text対象のCRLFだけをbyte単位でLFへ正規化し、他のbyteは保持する。
二つのiconはbinaryのままraw SHA256を取り、host source rootからの相対名を使う。
generatorは他のtextと同じLF正規化で検証する。`python scripts/generate-effetune-icon.py --check` で
追跡ICOが再生成結果と一致することを確認できる（Pillowが必要、取得をbuildで行わない）。
ordinal順のslash相対名と各SHA256を `name:hash\n` としてUTF-8/BOMなしで連結しSHA256化する。
Gitの改行変換によるLF／CRLF checkout差を無視するが、未コミットのソース変更は検知する。
SDK欠落時や `-SkipVst3Bridge` は現ソースと一致するvendor hostのみ再利用可能。不一致／欠落は復旧案内付きで停止する。
build-release／build-distの署名前・core埋込前と、非portable coreのbare cargo release buildにも同じgateを通す。
ポータブル版も `build-portable.ps1` の build／copy 前に同じ identity gate を通す (`-SkipBuild` でも省略しない)。
`dev-runtime` もrelease継承profileのためこのgate対象。host変更時は先にCMakeで再buildする。
再build成果物のSHA256／sizeを記録し、内側hostの署名→core→launcherの順で埋め込む。

### セットアップ (メインビルド前に必須)

```bash
# 1. VST3 SDK を vendor/vst3sdk/ に取得 (~490 MB)
bash scripts/setup-vst3-sdk.sh

# 2. CMake で C++ bridge をビルド
cmake -S crates/vst3-host -B crates/vst3-host/build -G "Visual Studio 18 2026" -A x64
cmake --build crates/vst3-host/build --config Release
# → vendor/vst3-host/mimageviewer-vst3-host.exe と vendor/vst3-host/vcrt/ の公式CRT4本
```

- 前提:
  - Visual Studio 2026 (18) BuildTools (MSVC C++ デスクトップ開発ワークロード)
  - CMake 3.20+
  - 採用 SDK は `v3.8.1_build_84`。最低互換条件は MIT 化された 3.8.0 のまま。
  - identity対象のソース・RC・共有iconの変更時、およびSDK更新時に再ビルドする。
    SDK自体はsource identityに含まれないため、marker一致だけでSDK版を判別しない
- CMakeは `vendor/vcrt/` の公式 `vcruntime140.dll` / `vcruntime140_1.dll` /
  `msvcp140.dll` / `msvcp140_1.dll` を `vendor/vst3-host/vcrt/` へcopy-if-differentで配置する。
  hostが再リンク不要でも配置targetは実行される。正本が欠けた場合は復旧案内付きでbuildを停止する。
  コピーはMicrosoft署名を保持し、mIVとして再署名しない。CRTをhost直下には置かない。
  testerと `test-full.ps1` 内の直接起動テストはこのvendor exeと隣の `vcrt/` を使うので、
  full gateの前にこのCMake build（または現ソース一致のexe＋CRTセットの復元）を済ませる。
  `test-full.ps1`／`build-dist.ps1` はテスト前に非起動preflightでCRT4本と正本の完全一致を検査し、
  欠落／破損ならCMake buildまたはセット全体の復元を案内して停止する。
  `build-dev.ps1` のcoreは公式CRTを埋め込み、通常の抽出経路で同じ `vcrt/` layoutを作る。
  v5 のポータブル版は host を exe 隣、公式 CRT 4 本を `vcrt/` に loose 同梱する。
  host の System32／同梱4本の一括選択はそのまま使う。本体用の exe 隣 CRT 4 本も残す。
  配布時は host と mIV Sound のプラグイン PE を署名し、CRT は Microsoft 署名を保持する。
  portable の PE gate は host・プラグインと `vcrt/` の4本も検査する。
- 出力: `vendor/vst3-host/mimageviewer-vst3-host.exe` と `vcrt/` (.gitignore)。
  メイン exe のリリースビルド時に `include_bytes!` で内包される
- 動作確認用: `crates/vst3-host-tester/` (Rust 単独 GUI exe)。本体に依存せずに
  プラグインのロード / GUI / 音声パススルーをテストできる。`cargo run -p vst3-host-tester`

### ライセンス対応 (リリース時)

VST3 SDK 3.8.0+ は MIT 単一ライセンスなので、**追加の法務作業は不要**。
ただし以下を環境設定→ヘルプの「ソフトウェア情報」と `installer/readme.txt` に追記する:

```
This software supports VST3 plugins via the Steinberg VST3 SDK
(https://github.com/steinbergmedia/vst3sdk) under the MIT License.
```

**VST トレードマークについての採用方針**: VST3 プラグインへの対応を文字で説明し、
VST のロゴは使用しない。名称の文字表記も商標ガイドラインの対象となり得るため、
文字表記によってガイドラインを回避できるとは扱わない。この記録は採用した表記方針を
示すもので、ガイドラインへの適合や商標侵害の有無を断定するものではない。

## ローカル AI 説明文・文字起こし worker

`crates/vlm-worker` は llama.cpp b12032 (commit
`dde879bc4f954b809892fd0d660515f42536394a`) の ggml / llama / mtmd と
whisper.cpp v1.9.5 と MSVC CRT を静的リンクする。whisper は llama.cpp の ggml を共有し、
自前の ggml を追加しない。`vendor/llama.cpp` と `vendor/whisper.cpp` は変更しない。
現ソースの identity と一致する `vendor/vlm-worker/mimageviewer-vlm.exe` があれば、
`build-vlm-worker.ps1` は CMake の探索・実行をせず再利用する。CMake / Vulkan SDK / llama.cpp のソースは不要。
worker が欠落していれば、まず `bootstrap-vendor.sh` または次の PowerShell でバックアップを復旧する。

```powershell
.\scripts\vlm-worker-identity.ps1 -RestoreBackupRepo .
```

バックアップは `C:\home\mimageviewer_vendor_backup\vlm-worker\mimageviewer-vlm.exe`。
候補を一時ファイルへコピーして identity を検証した後だけ公開し、不一致・欠落では配置しない。
既存の vendor worker は上書きしない。モデルや通常 profile の実行ファイルからは取り込まない。

バックアップで復旧できない場合は `scripts/setup-llama-cpp.ps1` が、固定 commit の GitHub ZIP を
SHA-256 照合後に staging へ安全に展開し、欠落している `vendor/llama.cpp` に公開する。
取得用 ZIP の SHA-256 は `d705712976fc…9751` に固定した (2026-11-03、展開した中身が worker を作った `vendor/llama.cpp` と一致することを確認)。
GitHub が archive を作り直して hash が変わった場合は、取得を止めて照合し直す。
既存 source tree を削除・置換せず、archive の traversal・絶対パス・リンク・Windows 名の別名・重複を拒否する。
この段階では worker やモデルを起動しない。

文字起こしを含む combined worker の再ビルドには、`scripts/setup-whisper-cpp.ps1` で
固定 v1.9.5 の GitHub tag ZIP を取得する。SHA-256 は
`7a7a73071939f16bc028ad2f713f16f26e37afb6cc155d0f19e3d65705d2b1d9`。
同じ staging・安全な展開・検証後の no-overwrite 公開を使い、既存の `vendor/whisper.cpp` を置換しない。
現 identity の worker exe があれば、両方のソースと SDK は再利用に不要。

**worker のソース (`crates/vlm-worker`) を変えたブランチを master へ取り込んだら、そのブランチで作った
`mimageviewer-vlm.exe` を、master の `vendor\vlm-worker\` とバックアップ
(`C:\home\mimageviewer_vendor_backup\vlm-worker\`) の両方へ実ファイルでコピーし直す。**
コピーの後に `.\scripts\vlm-worker-identity.ps1 -ValidateRepo .` が通ることを確かめる。
これを忘れると、master の build-dev・リリースビルドが identity の検査で止まり、バックアップからの復旧でも
直らない (2026-11-17、文字起こし T1 の取り込みの後に §1.767 の作業ツリーで発生)。
バックアップには署名なしの原本を置く。配布物の署名は `build-release.ps1 -Sign` が内包の前に行う。

実際に C++ の変更で再ビルドする場合だけ Vulkan SDK `C:\VulkanSDK\1.4.363.0` と
Visual Studio 18 2026 の C++ build tools / CMake が必要。リポジトリルートで実行する。

```powershell
$env:MSBUILDDISABLENODEREUSE = '1'
$env:VULKAN_SDK = 'C:\VulkanSDK\1.4.363.0'
.\scripts\build-vlm-worker.ps1 -Rebuild
```

深い worktree ではビルドのパスが 260 文字を超え、FileTracker の FTK1011 で止まる。その場合は
`cmake -S crates\vlm-worker -B <短いフォルダ> -G 'Visual Studio 18 2026' -A x64 -DVLM_REFERENCE_TOOLS=OFF` の後に
`cmake --build <短いフォルダ> --config Release --target mimageviewer-vlm` で作る (出力先は同じ)。最後に `-ValidateRepo` を通す。
出力は `vendor/vlm-worker/mimageviewer-vlm.exe`。通常の build helper は missing / stale のときだけ再ビルドする。
`-Rebuild` は明示的な再ビルド、`-SkipBuild` は検査のみで、不一致でも再ビルドしない。
不足時の Cargo build は復旧案内付きで停止する。詳細な固定条件・CTest は
[worker README](../crates/vlm-worker/README.md) を参照。
C++ 変更後は関連 CTest と identity 検査を通し、exe を上記 backup へ**実ファイルで**コピーし直す。
通常の変更ごとに新しい SDK やソースを取り直す必要はない。

通常版は core に worker を内包し、worker スレッドで
`<data_dir>/vlm/workers/<exe の SHA256>/mimageviewer-vlm.exe` に展開する。
VST3 と同じ regular-file 検査・全バイト照合・一時ファイルからの置換を使い、
reparse point を拒否し、旧版は残す。portable は exe の隣に配置する。
`MIV_VLM_WORKER` による上書きは debug build だけで有効。

source identity は `tools/source-identity.ps1` で計算した hash を
`MIV_VLM_SOURCE_SHA256:` marker として PE に 1 つ焼き込む。
`scripts/vlm-worker-identity.ps1` は実行せずに marker の個数と現ソースとの一致を検査する。
release Cargo (portable を含む)・build-release の署名前と core 内包前・
build-portable のコピー前すべてで検査し、`-SkipBuild` の再利用でも省略しない。
build-release / build-portable は内包・コピー前に build helper を呼ぶ。一致する worker は再利用し、missing / stale の場合だけ build する。
署名時は通常版が内包前に vendor exe を署名し、portable はコピー後の PE 一覧に含めて署名・検証する。
protocol 2 の hello では DB と同じ整数の `prompt_version=1` も照合し、実行時には source identity を比較しない。
文字起こしは同じ exe の `--asr-serve`、protocol 1、`settings_version=1` で独立に起動する。
GPU の一覧は共用し、ASR はソフトウェア以外の Vulkan GPU (内蔵を含む) を使い、VRAM の下限を設けない。
同じ LUID の行は Dozen 以外を優先し、なお複数なら全行の PCI ID と名前が一致する場合だけ先頭を代表にする。
LUID 指定では代表を確定できなければ停止し、一覧でも代表以外・確定不能な行は利用不可にする。
空 LUID は従来の専用メモリ最大を選び、同じ LUID に Dozen 以外があればその先頭を使う。見つかった装置とドライバは stderr (本体のログ) に 1 行ずつ残し、画面の文言には出さない。
VLM のGPU選択条件は変えない。初回統合と whisper/llama/ggml の更新では両方の役割を回帰確認する。
非起動の回帰検査は `powershell -NoProfile -File scripts/test-vlm-worker-identity.ps1`。

root の `VLM-WORKER-LICENSE.txt` を about の全文表示と portable の loose file に使う。
llama.cpp / ggml / libmtmd / whisper.cpp の MIT に加え、現 CMake 構成で有効な
llamafile (Mozilla MIT)、rotate-bits、xxHash、JSON for Modern C++、stb_image、miniaudio、
SHA の public-domain 表記、SDK の Vulkan / SPIR-V header の MIT 表記を含む。
`GGML_LLAMAFILE=ON`、`MTMD_VIDEO=OFF` (subprocess header は未使用)、Vulkan loader は
OS / driver 側の依存で再配布しない。native / SDK 更新時はリンク対象と header 内の著作権・許諾文も照合し、
この notice を更新する。追加ダウンロードするモデルの Apache 2.0 LICENSE / NOTICE は別に保持する。

## libavif / dav1d / libyuv の静的リンク（§1.407）

AVIF は libavif 1.4.2、dav1d 1.5.3、libyuv
`644251f252a84bf8ce91ff0aca86a9b16b069ab8` を使用する。
libavif 自身の LocalDav1d / LocalLibyuv の固定組合せで、ライセンスは順に
BSD-2-Clause（同梱第三者 notice も全文を保持）、BSD-2-Clause、BSD-3-Clause。

エージェント用 `bash scripts/setup-libavif.sh` が checksum / commit を照合し、
MSVC x64・static CRT `/MT` で `vendor/libavif/{include,lib,licenses,VERSION}` を生成する。
bootstrap は毎回setupを呼び、`--force`も伝える。setupはVERSION一致と出力7ファイル
（header・lib3本・license3本）すべての存在でskipを判定する。meson / ninja / NASM は
vendor 内の専用 tools に配置し、システムへは追加しない。
Cargo は依存の C ビルドを行わず、`crates/libavif-sys` の小さな C shim だけを cc でビルドする。
欠落・版違いは復旧コマンドを付けて停止する。新しい DLL / exe は追加しない。
ソースとツールは再取得できるため、ツリー外バックアップは不要。

更新時は `bash scripts/setup-libavif.sh check` で上流を確認し、setup の版・hash・
組合せ、libavif-sys の期待 VERSION、設計書を合わせて更新する。
`--force` で再構築し、AVIF fixture テストと decode / link 検査を行う。
ルートの `LIBAVIF-LICENSE.txt` / `DAV1D-LICENSE.txt` / `LIBYUV-LICENSE.txt` は
vendor/licenses のバイトをそのままコピーし、`.gitattributes -text` で保持する。
about の全文表示と同梱版、installer / portable の配布リストも更新する。
ソース再配布義務はない。
