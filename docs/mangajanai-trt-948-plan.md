# §1.948 MangaJaNai (白黒漫画モデル) を TensorRT で動かす — 設計

状態: **実装 ACCEPT・公開前の関門を通過・資産を公開済み (2026-12-02)。** タグ `mangajanai-trt-v1` (prerelease、latest にしない、target main、32 資産 1,134,317,933 bytes。名前・大きさ・SHA-256 が手元の `release-assets-final` と一致、利用者の了承を得て統括が公開)。残りは master への取り込み (統括)。 以前: 設計 ACCEPT (2026-12-01、独立設計レビュー R3)。Q1〜Q4 は決定済み (§9)**。方式は利用者が選んだ案 (a)「事前に作ったエンジンを MangaJaNai 側のアドオンに入れて配る」。
収録予定は v5.11.0。起票は [next-release-backlog.md §1.948](next-release-backlog.md)。

- 前提として読む設計: [mangajanai-925-plan.md](mangajanai-925-plan.md) (アドオン `mangajanai-model-v1`、ライセンスの来歴、§2.4・§5.5)、
  [upscale-speed-926-plan.md](upscale-speed-926-plan.md) (TensorRT worker の内訳、段 3)、[tensorrt-worker-design.md](tensorrt-worker-design.md)、
  [tensorrt-pack-distribution.md](tensorrt-pack-distribution.md)、[licensing-tensorrt.md](licensing-tensorrt.md)。
- 本書の事実文の出どころは (a) コードの参照、(b) 既存の設計書・計測記録 (観測者つき)、(c)「未確認」の 3 つだけ。
  **実行時の挙動・速度について、エージェント自身の観測はまだ無い** (§7 の S0 で計測する)。

---

## 0. 要約

1. **エンジンは今の高速化パックと同じ作り方にする**: メイン PC (RTX 4090) で、ハードウェア互換 (AMPERE_PLUS、sm80 以上) ・FP16・
   builder opt level 3・2 倍はタイル 512、4 倍は 256 で作る (`runtime.rs` の `register_tensorrt_eps` と共通の設定)。RTX 30 / 40 / 50 で動き、
   それ以外 (RTX 20 以前・AMD・Intel) は今と同じ DirectML。今のパックも sm80 以上だけに入る (`tensorrt_installer.rs` の `pick_engine_pack`)。
2. **エンジンは TensorRT パックの版 (v3: ORT 1.24.2 / TensorRT 10.16.1.11 / CUDA 12.9) に縛られる**。版は配布物の `model_id` に入れ、
   アプリが期待する値と一致しないエンジンは使わない (DirectML に戻る)。パックの版を上げるときは、エンジンも作り直して新しいタグで出す。
3. **配布は新しい別のアドオン** (タグ `mangajanai-trt-v1`、prerelease、`AddonKind::MangaJaNaiTrt`、保存先 `<data_dir>/addons/mangajanai-trt/`)。
   MangaJaNai 本体 (`mangajanai-model-v1`) は変えず、上書きしない。DirectML の利用者はエンジン (推定 約 1.1 GB) を取得しなくてよい。
4. **14 個すべてをエンジンにする (利用者決定 2026-12-01)**。入力の形は高さの帯に関係なく、2 倍は `[1, 3, 512, 512]`、4 倍は `[1, 3, 256, 256]`。
5. **worker の通信は f32 のまま**。fp16 への変換は worker の中で行う。worker の `LoadModel` は、MangaJaNai だけ本体から
   検証済みのパス (ONNX とエンジンのフォルダ) を受け取る。
6. **TensorRT に回すかは、要求の受付時に取った MangaJaNai の 2 つの snapshot (モデル・エンジン) だけで決める** (エンジンはモデルと別の snapshot にし、本体と Remote の結果の比較を変えない)。
   取得の完了で次の要求から TensorRT になり、再起動は要らない。削除は今の MangaJaNai と同じく次回起動時。
7. ライセンス (変換物の表示と、NVIDIA の条件と CC の「追加の制限を課さない」の関係) とパックの大きさは**利用者の判断が要る** (§9)。

---

## 1. 前提 (コード・既存記録)

- MangaJaNai は v5.10.0 で出荷した。TensorRT を選んでいてもメインプロセスの DirectML で動く (`runtime.rs` の `register_eps` の
  `AiBackend::TensorRt if kind.is_mangajanai()`)。worker と `--tensorrt-build` は明示的に拒否する (`trt_worker_runtime.rs` の
  `handle_load_model`、`tensorrt_builder.rs` の `supports_model`)。
- DirectML の速さ (スクリプトでの計測、RTX 4090、mIV 本体ではない、§1.948 の記録): 2 倍で入力 1200px 約 1.2 秒、2048px 約 3.2 秒。
  同じ ESRGAN 系の Real-ESRGAN x4plus は TensorRT で DirectML の約 1.9 倍だった (v2 系の実測)。MangaJaNai で同じ比になるかは未確認。
- 今の高速化パック (v3、`EXPECTED_TRT_PACK_VERSION = 3`) は `nvinfer_builder_resource_*.dll` を配らない
  ([licensing-tensorrt.md](licensing-tensorrt.md) の結論 1)。利用者の PC ではエンジンを作れない前提で、mikage 機で作ったエンジンを
  `engines-ampere_plus.zip` で配り、`tensorrt-engines/<model>/` に展開する (`tensorrt_installer.rs` の `extract_engine_zip`)。
- メイン PC の `%APPDATA%\mimageviewer\tensorrt\INSTALL_OK` (読み取りだけ) は pack v3 の版を `ort_gpu_version 1.24.2`・`trt_version 10.16.1.11`・
  `cuda_cudart_version 12.9.79` と記録している。同じ PC のエンジンの例: `realesrgan_x4plus` (16.7M パラメータの RRDB) の `.engine` は
  80,781,548 bytes、ファイル名は `TensorrtExecutionProvider_TRTKernel_graph_main_graph_<hash>_0_0_fp16_sm80+.engine` と 42 bytes の `.profile`。
- ORT の TensorRT EP は、キャッシュのファイル名のハッシュをモデルのファイル名 (フォルダは含めない)・グラフ・ORT / TensorRT / CUDA の版
  から作る (ORT のソースの `TRTGenerateId` による。**mIV の環境での確認は S0**)。今のパックの配布が成り立っているのは、作った PC と利用者の
  PC でモデルのファイル名と版が同じだから。
- MangaJaNai のパラメータは約 16.7M で x4plus と同じ程度 ([mangajanai-925-plan.md](mangajanai-925-plan.md) §4.3 F8)。エンジン 1 つの大きさは
  x4plus と同じ 約 80 MB と見込み、14 個で 約 1.1 GB (**推定。S0 で実測**)。
- 計測の道具: `bench_ai` は MangaJaNai の明示パス (`--model-path`)・`--data-dir`・`--backend tensorrt` (worker 経由)・`--legacy-direct-trt`
  (プロセス内の TensorRT) を持つ (`src/bin/bench_ai.rs`)。worker 経由の計測は `mimageviewer-core.exe` を worker として起動する (§7.3)。

---

## 2. エンジンの作り方 (GPU 世代・版・作る場所)

### 2.1 GPU 世代

- **AMPERE_PLUS のハードウェア互換エンジン 1 組だけを作る**。今のパックと同じ判断 (+5〜9% 遅くなる代わりに RTX 30 / 40 / 50 で 1 組、
  `runtime.rs` の `TRT_HW_COMPAT` のコメントの実測)。GPU 世代ごとに作り分けない (手元で作れるのは RTX 40 系だけ、
  [upscale-speed-926-plan.md](upscale-speed-926-plan.md) 段 3)。
- 合わない GPU: TensorRT のパック自体が sm80 未満には入らないので、MangaJaNai のエンジンが使われる条件 (§4) を満たさない。今と同じ DirectML。
- 実機の確認は RTX 4090 (メイン PC、計測だけ) と RTX 3080 Laptop (サブ PC2、Ampere) で行う。RTX 50 系の確認手段は無い (今のパックと同じ)。

### 2.2 TensorRT の版

- エンジンはパック v3 の ORT・TensorRT・CUDA の版で作る。**アドオンの `model_id` に版を入れる** (例: `mangajanai-v1-fp16-trtpack3-ampere-plus`)。
  アプリはこの値を固定で持ち、index の検証で一致を求める (今の MangaJaNai の `MODEL_ID` と同じ仕組み)。新しい項目や形式の版は足さない。
- パックの版を上げる (pack v4) とき: アプリの期待値と取得先のタグを同時に変える ([tensorrt-pack-distribution.md](tensorrt-pack-distribution.md) の
  「pack バージョン bump 時のチェックリスト」に項目を足す)。古いエンジンを入れた利用者は index が合わなくなり、「版が合わない」と表示して
  DirectML に戻る (§4・§5)。
- 実行時の確認: TensorRT のパックが `PackStatus::Valid` (= INSTALL_OK の version が 3) のときだけエンジンを使う。

### 2.3 作る場所と道具

- **メイン PC の隔離したフォルダ**で作る。`%APPDATA%\mimageviewer` は使わない (利用者の実データ。今の `setup-tensorrt-pack.ps1` は
  `-TargetDir` を指定しなければ `%APPDATA%` に展開する)。取得物は `-CacheDir` で既存のキャッシュを指定できる
  (省略時は `<repo>\vendor\tensorrt-cache`)。作業フォルダは `G:\home\mimageviewer-mangajanai-assets\trt-build\`
  (`data\tensorrt\` に builder resource を含む全 DLL、約 6.7 GB)。NVIDIA と NuGet の公開配布から約 3.2 GB を取得する (今のスクリプトの取得元と同じ)。
- **ビルドは開発用の別 exe** (`src/bin/build_mangajanai_trt.rs`、`bench_ai` と同じく配布物に入らない) で行う。製品の exe
  (`--tensorrt-build`) は使わない。メイン PC で製品の exe を起動しない決まりがあるため (統括の指示)。中身:
  1. `--data-dir <隔離>`・`--onnx-dir <作者の ONNX 14 個>`・`--out <フォルダ>` を受け取る。
  2. TensorRT の EP の設定は本体と**同じ関数**を使う (`register_tensorrt_eps` の値を共有。別に書き写さない)。
  3. 14 種それぞれについて、セッションを作り、2 倍は `[1, 3, 512, 512]`、4 倍は `[1, 3, 256, 256]` の fp16 のゼロで 1 回推論し、エンジンを作り切る。
     タイルの大きさは本体と共通の `model_tile_size` から具体モデルごとに決める。
  4. 1 モデルにつき**新しくできた**エンジンがちょうど 1 つ (グラフが TensorRT で分割されていない)、`.profile` は 0 か 1 つであること、
     ファイル名が 14 種で重ならないことを確かめる (段 1 の実装指示)。既存ファイルの削除・改名・内容の変化も失敗にする。
  5. 結果 (種類 → ファイル名・bytes・sha256、元の ONNX の sha256、各版) を JSON に書く。
- `setup-tensorrt-pack.ps1` の `INSTALL_OK` は `version: 3`・`manifest_format: 3` に揃える
  (`tensorrt_pack.rs` の `EXPECTED_TRT_PACK_VERSION`。従来の `version: 1` は Stale になるため修正)。
  マーカーは BOM なしで書く (内容は ASCII。PowerShell 5.1 の `-Encoding utf8` が付ける BOM を `serde_json` は受理しない)。
  PE 依存検査の後に最後に書く順序は維持する。スクリプトの 2 つの値は `include_str!` の単体テストで runtime の定数と照合する。
- 開発用 bin は `--features dev-tools --bin build_mangajanai_trt` で明示してビルドする。`--data-dir`・`--onnx-dir`・`--out` は必須、
  `--models a,b` は `ModelKind::as_str()` の具体モデル名 (省略時は 14 種)。`--tile` は廃止し、指定されたら拒否する。既定プロファイルとその配下は拒否し、
  既存の祖先の canonical path も照合する。`--out` は未作成か空 (隠しファイルも不可)。失敗時は生成途中のファイルを残して終了コード 1、全成功で 0。
  製品 exe・worker を起動せず、ONNX を書き換えない。
- `--out/build-summary.json` の形式: 全体に `fp16`・`hardware_compatible`・`builder_optimization_level`・
  `install_ok` (マーカーの元のテキスト、無ければ null)・`created_at` (UTC ISO 8601)・`models`。
  `models` の各行は `kind`・`tile`・`onnx`・`engine`・`profile` (無ければ null)・`elapsed_ms`。全体の `tile` は持たない。
  3 つのファイル情報は `filename`・`bytes`・`sha256`。時間はセッション生成から 1 回の推論・アンロードまで。
  FP16・ハードウェア互換・opt level の値は EP と同じ定数を参照し、入力変換は本体の `tile_input_tensor` を使う。
- `bench_ai --backend tensorrt --legacy-direct-trt --model-path MODEL=ONNX --engine-dir MODEL=DIR` は指定した MangaJaNai のみ
  明示フォルダの TensorRT + CUDA セッションを使う (`--engine-dir` は繰り返し可)。指定しない MangaJaNai は従来の DirectML。
  `--engine-dir` は `--legacy-direct-trt --backend tensorrt` と具体モデルの `--model-path` が必須。
  `--ort-verbose` はプロセス内 ORT の環境・セッションのログを verbose にし、フィルターを通さず stderr に出す
  (ort rc.15 の `EnvironmentBuilder::with_logger` / `Environment::set_log_level` / `SessionBuilder::with_log_level` / `with_log_verbosity(1)`)。
  別プロセスの worker のログ設定は変更しない。bench の既存 JSON の形式は維持する。
- 配布対象は変えない。新 bin は `dev-tools` 必須で、build-release の明示した bin の列・build-dist が呼ぶ同じ列・launcher の内包対象には追加しない。
- Release の資産は `tools/mangajanai_model/build_mangajanai_trt_addon.py` (今の `build_mangajanai_addon.py` と同じ形) が上の JSON と
  エンジンから作る (§3)。公開は利用者の了承を得て公開担当が行う。

---

## 3. 配布物

### 3.1 置き場所とタグ

| 案 | 内容 | 判断 |
| --- | --- | --- |
| **別のアドオン `mangajanai-trt-v1` (推奨)** | エンジンと付属ファイルだけ。TensorRT パックと MangaJaNai が入っている人にだけ取得を出す | DirectML の利用者に 約 1.1 GB を取らせない。本体のアドオンと公開済みのタグを変えない |
| `mangajanai-model-v2` (ONNX + エンジン) | 本体を作り直す | DirectML の利用者も取得が 約 1.6 GB になる。v1 を入れた人との組み合わせも増える。採らない |
| 高速化パックに入れる | | 非営利の素材を全員が取るパックに混ぜる ([mangajanai-925-plan.md](mangajanai-925-plan.md) §2.4)。採らない |

- 資産 (平らに並べる。今のアドオンの取得はファイルごと): エンジン 14 個と `.profile` 14 個 (ORT が付けた名前のまま)、
  `mangajanai-trt-index.json`、`LICENSE`・`LICENSE-1.0.0` (作者の 2 つ、本体のアドオンと同じファイル)、`NOTICE` (§6)。
  NVIDIA の制限の通知 (`NOTICE-NVIDIA.txt`) は入れない (§6.1 の利用者の決定。NOTICE に事実の一文だけを書く)。
- **名前と種類の対応表はコードに持つ** (本体のアドオンの `MODELS` と同じ)。ORT の付ける名前は版で決まるので、表は S0 の結果から作って
  コミットする。index のエンジンの名前の集合が表と一致しなければ検証で失敗にする。信頼の起点は今のアドオンと同じく index の bytes / sha256。
- S0 の実測 (§7.2.1) に合わせ、1 ファイル 128 MiB・合計 1.25 GiB を上限にする。全 31 ファイルの名前と種類を固定し、
  エンジンは `FileKind::Model`、profile は `FileKind::Profile` とする。profile は ONNX やエンジンとしてロードするファイルではないため、
  独立した種類で取り違えを検査する。モデルと同じライセンスの来歴を持つ。

### 3.2 どのモデルをエンジンにするか

- **決定: 14 個すべて** (2 倍・4 倍 × 7 高さ。利用者 2026-12-01。S0 の実測が推定から大きく外れたら確かめ直す)。理由: 4 倍は 2 倍よりずっと遅く (作者のリリースノート)、TensorRT が最も効く場面になる。
  2 倍だけにすると「この倍率だけ速い」の表が増え、案内も分かれる。
- 代案: 2 倍の 7 個だけ (約 0.55 GB と推定)。倍率の自動は元の高さ 1080px 以上で 2 倍 ([mangajanai-925-plan.md](mangajanai-925-plan.md) §6.2) なので、
  作者が想定する 1200〜2048px の原稿は 2 倍だけで足りる。採らなかった (§9 Q2)。
- **タイルの大きさは具体モデルで固定 (利用者決定 2026-12-01、§7.3.2)**。MangaJaNai の 14 種だけを対象とし、2 倍は 512、4 倍は 256。
  DirectML・CPU・TensorRT のすべてで同じ値を使い、重なりは 32 のまま。ほかのモデルの値は変えない。
- 高さの帯はモデル (重み) を選ぶだけ。入力は 2 倍が `[1, 3, 512, 512]`、4 倍が `[1, 3, 256, 256]` (fp16)、
  端はゼロ詰め。出力はどちらも `[1, 3, 1024, 1024]`。本体・worker・builder は共通の `model_tile_size` を使う。
- 公開前の 2 倍のエンジン 7 個は 512 で作り直す。名前・profile・bytes/sha256 と固定対応表の一致は設計担当の再生成確認待ちであり、
  旧 256 の計測や資産のハッシュを新 512 の検証証拠として使わない。

---

## 4. アプリの中の経路

### 4.1 エンジンの状態は別の snapshot に持つ (R1 で改訂)

- MangaJaNai のアドオンが持つ snapshot を **2 つ**にする。走査は今の 1 つの worker が両方を行う。
  - **モデルの snapshot** (今の `mangajanai_addon::Snapshot`): 意味・generation・比較を**変えない**。結果の鍵・Remote の native key と完了の
    identity (`remote_ipc/container.rs` の `RemoteAiNativeCacheKey` / `RemoteAiResultIdentity` の `manga_snapshot`) は今のまま、これだけを見る。
  - **エンジンの snapshot** (新しい型。例: `TrtEngineSnapshot { generation, state: Checking | Usable(EngineSet) | Unusable(理由) }`):
    `EngineSet` は種類 → エンジンのフォルダ (検証済み) を持つ。モデルの snapshot の比較・generation には入れない。
- 理由 (R1 #3): モデルの snapshot に入れると、Remote は snapshot 全体を比較するので、エンジンの取得が終わっただけで進行中の結果が `Superseded` になる。
  エンジンは「何を出力するか」ではなく「どこで計算するか」なので、Remote でも経路の世代 (下の `route_generation`) の側で扱う。
- **固定の時点はモデルの snapshot が確定する時点と同じにし、2 つを 1 つの値 (例: `MangaAdmitted { models: Arc<Snapshot>, engines: Arc<TrtEngineSnapshot> }`)
  として 1 回の呼び出しで取る** (R2 #1)。入口ごとの時点 (今のコード):
  - 通常の表示・先読み: キューへ入れる前の `AdmissionSnapshot::capture` (`app.rs` の `maybe_start_final_ai` 付近)。実行要求は後で作るが、キューの項目が
    この値を運び、実行要求へそのまま渡す。
  - 本・実体化など `Preparing` を通る入口: `AdmissionSnapshot::admit()` がモデルの snapshot を返す時点。`admit()` が 2 つの組を返す形にする。
  - Remote: `remote_ai_model_epoch` を計算する前に組を取り、**同じ組**を epoch の計算と実行要求の両方に使う (epoch の後に読み直さない)。
- エンジンの snapshot が Checking のときは**待たない**。その要求は「エンジン無し」(DirectML) として扱う (モデルの `Preparing` のような待ちを足さない)。
  起動直後の数秒だけ DirectML になり得るが、結果は変わらない。
- 組の値は要求の終わりまで読み直さない。

### 4.2 経路の契約 (R1 #1 で確定)

**MangaJaNai の具体モデル k を TensorRT の対象にするのは、次の全部が成り立つときだけ**:

1. その要求のモデルの snapshot が Installed (本体の 14 個が揃っている)。
2. その要求のエンジンの snapshot が `Usable` で、k のエンジンを持つ (index の `model_id` が期待値と一致し、ファイルが揃い、削除予約が無い)。
3. TensorRT のパックが Valid で、要求されたバックエンドが TensorRT (今の lifecycle が Disabled でない)。

これを**起動の対象**とし、worker の状態で次のように分ける。2026-12-02 の master 取り込みで、
[§1.950 §5.1・§5.4](ai-first-request-950-plan.md) の利用者決定「準備を待つ」に揃える。
要求を処理する worker スレッドだけで待ち、UI は待たせない。モデルの準備より先に、一つの経路決定入口を通る。

| lifecycle | その要求の経路 |
| --- | --- |
| Eligible | 起動を一度だけ始め、接続または起動失敗まで待つ。接続したら、この要求も TensorRT |
| Starting | 起動・既存の再試行の終端を待ち、接続したら TensorRT。要求の取り消しは待機を中断するが、共通 worker の起動は止めない |
| Failed | DirectML。待った場合は、待ち時間と失敗理由を既存のログ・perf に残す |
| Disabled | DirectML。待機中に backend・pack・retire が変わった場合も現在の状態で決める |
| Attached | worker。`LoadModel` に k・ONNX のパス・エンジンのフォルダを渡す |

取り消しは接続・失敗との競合でも優先する。最初の要求だけ本体のモデル準備・推論が DirectML になる組み合わせをなくすため、
従来の「Eligible で起動を始めて当該要求は DirectML」は採らない。エンジン snapshot の Checking を待たない規則 (§4.1) はそのまま。

条件 1〜3 のどれかが欠ければ、起動もせず今と同じ DirectML。**グローバルな登録表や「失敗したら次回から外す」状態は作らない。**

受け渡しの型 (名前は実装担当が決めてよいが、次の契約は守る):

- `TrtModelSource` = 「組み込みのモデル (今の 5 種)」または「MangaJaNai { kind, onnx_path, engine_dir }」。MangaJaNai の値は**受付時の 2 つの snapshot からだけ**作る。
- 経路の入口 `AiRuntime::trt_route_or_begin` と `trt_route_generation` は、kind に加えて `Option<&TrtModelSource>` を受け取る。MangaJaNai の kind で
  source が無ければ DirectML (今の挙動)。組み込みの 5 種は source を見ずに今の判定 (`model_uses_trt_worker`) のまま。
- `PreparedModel::prepare_with_source` は受付時の組から作った source を共通の経路決定へ渡し、`TrtInferenceRoute` がその source を所有する。
  `upscale` の入口 (`upscale_to_max_dim_with_progress` ほか) は `PreparedModel` を受け取り、経路を取り直さない (§1.950 §5.6)。
  final pipeline 以外の入口 (本の書き出し・旧経路など) は、実装担当が呼び出し元を列挙し、source を渡さない入口は DirectML のままにする
  (遅くなるだけで結果は変わらない)。列挙の結果を本書に記録する。
- **診断用の作り方** (R2 #2): `bench_ai` は GUI の snapshot を持たないので、明示の ONNX のパスとエンジンのフォルダから source を作る関数を別に置く
  (ファイル名が対応表どおりか・ファイルがあるかを確かめる。アドオンの index・sha256 は見ない)。`bench_ai --backend tensorrt` で MangaJaNai を測るときは
  `--engine-dir` を**必須**にし、無ければ起動時にエラーにする (黙って DirectML で測らない)。
- `TrtWorkerPool::load_model` と `WorkerCmd::LoadModel` は MangaJaNai の形 (kind・ONNX のパス・エンジンのフォルダ) を持つ。worker のプロトコルの版の
  定数があれば上げる。
- Remote の `remote_ai_model_epoch` は、受付時の組から作った source で `trt_route_generation` を呼び、待たずに cache を照会する。
  実行後の保存キーと保持結果には、§1.950 の `FinalAiRouteGenerations` に記録した実際の経路世代を使う。
  待機中に Attached になっても照会時の世代で結果を保存しない。同じ受付時の組を epoch と実行要求へ渡し、
  `manga_snapshot` の比較は引き続きモデルの snapshot だけで行う。
- `TRT_WORKER_MODEL_KINDS` (パックに入るモデルの正本、`build_trt_pack` が必須のエンジンをここから取る) には**足さない**。
- 実装担当は着手前に `model_uses_trt_worker`・`TRT_WORKER_MODEL_KINDS`・`is_mangajanai`・`trt_route_or_begin`・`trt_route_generation`・
  `register_eps`・`upscale` の各入口の呼び出し元を grep で列挙し、漏れを確かめる。

### 4.3 worker

- worker は MangaJaNai のとき `ModelManager` を使わず、渡された ONNX のパスで読む。今の明示の拒否 (`handle_load_model`) は「パスの無い MangaJaNai の
  LoadModel」の拒否に変える。種類ごとに持つセッションは §1.950 の `ModelSessions` (pin と LRU) を通す。
- **セッションの上限は owner ごとに MangaJaNai 2 個**。本体の DirectML runtime と worker の TensorRT runtime は別々に数え、
  両方に残る場合は通常合計 4 個まで。プロセス間で共通の GPU メモリ枠・LRU・pin を作らず、§1.950 と同じ runtime 所有の上限を適用する。
  使用中は外さず、全件使用中なら一時超過を許し、lease の返却時に未使用の古いものを外す。作成前に外す順序も共通にする。
- `LoadModel` と `Infer` は同じ source の検証・セッション準備を使う。`Infer` にも受付時の source のパスを載せ、worker が
  source identity とセッションの実在を確認し、LRU で外れた場合は読み直して推論の最後まで lease を持つ。
  worker はコマンドを直列に処理し、pin の範囲は各 Infer (1 タイル)。タイル間に外れた場合は次の Infer で取り直す。
  本体側の DirectML の pin は §1.950 のとおり画像要求の全タイル・仕上げまで保持する。
  親 pool の cache は IPC の最適化にとどめ、worker のセッションが残っている証拠として使わない。
- EP の設定は今と同じ値で、**キャッシュのフォルダだけ**渡されたエンジンのフォルダにする (`register_tensorrt_eps` にフォルダを渡す形)。
- **エンジンが使われないときの終端は S0 で確かめて成立条件にする** (R1 #2)。ORT 1.24 の TensorRT EP はキャッシュが無い・形が profile の外のとき
  作成の経路に入り、成功するとキャッシュを書く (ORT のソースと文書、Codex の R1 の指摘)。今の登録は TensorRT + CUDA で、登録の失敗時は CPU で続ける
  (`runtime.rs` の `register_tensorrt_eps`)。S0 で次を確かめ、どれかが満たされなければ**段 2 に進まず設計に戻す**:
  1. 配布する 17 個の DLL だけの環境で、期待するエンジンがデシリアライズされる (ORT の詳細ログで確かめる)。
  2. 推論が TensorRT の EP で行われる (CUDA EP・CPU に流れていない。ORT の詳細ログ・プロファイルで確かめる)。
  3. 推論の前後でエンジンのフォルダの全ファイルの sha256 と一覧が変わらない。
  4. エンジンを消した場合・別の形 (例: 192) を渡した場合の終端が「短時間で失敗を返す」こと (作り直しに成功してフォルダを書き換えない、長く止まらない)。
  4 が「作り直しに成功する」なら、配布フォルダが書き換わり得るので、ORT の EP context モデル (`trt_ep_context_*`) で読み込む形などに設計を改める。
- 通信は f32 のまま (共有メモリの byte 数の検査も今のまま)。worker の中で、セッションの入力の要素型が fp16 なら f32 → f16、出力を f16 → f32 にする。
  本体の DirectML 経路の変換 (`tile_input_tensor` / `tile_output_tensor`、`upscale.rs`) と同じ関数を共有する。
- `--tensorrt-build` の拒否は残す (製品の exe ではエンジンを作らない。作るのは §2.3 の開発用 exe)。
- **読み込み・推論の失敗はログと通知** (R1 #5): MangaJaNai の worker の失敗でタイルが DirectML に落ちたとき、ログに加えて既存の lifecycle の通知の
  経路 (`WorkerNotice` の 1 枠) に「TensorRT のエンジンを使えなかったので DirectML で処理した」を出す。再試行・失敗の記憶は足さない。

### 4.4 倍率の検出・本体側のセッション

- §1.950 §5.3 の倍率表を全経路で使う。MangaJaNai は種類から 2 / 4 を決め、倍率検出の推論や `SCALE_CACHE` は使わない。
  worker 経路では本体の DirectML セッションを準備しない。DirectML の経路、または T51 のタイル失敗時に、
  `PreparedModel.path` の固定した ONNX から `acquire_model` し、要求の最後まで lease を保持する。

### 4.5 結果の鍵

- 本体の結果の鍵 (`hash_adjust_color_ai_params`) にはエンジンの状態を**入れない**。今の他のモデルもバックエンドを鍵に入れていない。
  エンジンを入れた直後も、表示済みの DirectML の結果をそのまま使う。Remote は §4.2 のとおり経路の世代で区別する (既存と同じ)。
- 出力の差 (同じタイルの大きさの DirectML と TensorRT) と継ぎ目は、§7.3 の公開前の関門で確かめる。「丸め程度」とは決め打ちしない (R1 #4)。

---

## 5. 取得・削除・表示

- **取得の入口は環境設定の AI のアドオン一覧の MangaJaNai の行だけ**。出す条件は「TensorRT のパックが Valid」かつ「MangaJaNai が Installed」。
  取得の画面は今のアドオンと同じ「ダウンロード / 今はしない」、非モーダルの進捗、`.partial` からの再開 (`src/addon.rs` の共通処理)。
- 状態の表示 (アドオン一覧): 未導入 / 導入済み / 導入済み (TensorRT を使っていないので使われません) / 版が合いません (TensorRT パックの更新に合わせて
  作り直したエンジンが必要です) / 次回起動時に削除。
- 補正パネルの白黒漫画モデルの欄に、TensorRT を使っていて本体が入りエンジンが無いときだけ 1 行の案内 (「TensorRT 用のエンジンを追加すると速くなります」と
  アドオン一覧を開くボタン) を置く。取得はアドオン一覧に集める (取得の入口を 2 か所にしない)。
- **削除は次回起動時** (本体の MangaJaNai と同じ `REMOVE_PENDING` の印)。印を置いた時点で snapshot のエンジンは「使えない」になり、次の要求から DirectML。
  **本体の削除はエンジンにも削除の印を置く** (エンジンだけ残る状態を作らない)。本体の再追加は本体の印だけ外し、エンジンはもう一度追加してもらう (印を外すだけ)。
- 起動時の走査は本体と同じく大きさと `INSTALL_OK` まで、取得・再追加の直後は sha256 まで (`Snapshot` のコメントの方針と同じ)。走査は本体の走査と同じ worker で行い、
  モデルの snapshot とエンジンの snapshot を出す (§4.1)。
- 自動では取得しない。取得の完了でエンジンが次の要求から使われるのは条件 (§4.2) が揃うからで、別の操作は要らない。
- リモート (mIV Remote) からは取得させない (本体の MangaJaNai と同じ)。
- 公開文書: マニュアルの AI アップスケールの頁に「TensorRT を使っているときは、白黒漫画モデル用のエンジンを追加できる」を足す。版固有・実装用語は書かない。
  プライバシーの「ネットワーク通信」は「追加のモデルを GitHub Releases から取得する」という今の書き方に入るかを確かめる。

---

## 6. ライセンスと表示

- エンジンは作者の ONNX を TensorRT で変換したもので、**mIV が作った変換物を再配布する**ことになる。[mangajanai-925-plan.md](mangajanai-925-plan.md) §2.4 は
  「入力形の固定・グラフの書き換えなどをファイルとして配るなら、NOTICE に変更内容を書き、利用者に諮る」と決めている。ここがその場面にあたる。
- 非営利の照合 (無料・費用の経路なし・Store も無料・広告なし) は §1.925 と同じ ([mangajanai-925-plan.md](mangajanai-925-plan.md) §2.3)。エンジンも本体の配布物・Store の配布物・
  高速化パックに入れない。
- NOTICE の案 (英語。Q1 の決定 (下と §6.1) を反映済み):

```text
MangaJaNai V1 TensorRT engines (for mImageViewer's TensorRT acceleration pack v3)
Source models: MangaJaNai V1 ONNX fp16 by the-database
  https://github.com/the-database/MangaJaNai (release 1.0.0,
  MangaJaNai_V1_ONNX_fp16.7z, sha256 2c3809d7...ba27ab)
Modification: mImageViewer converted each ONNX file into a TensorRT engine
  (TensorRT 10.16.1.11, ONNX Runtime 1.24.2, FP16, hardware-compatible mode
  for compute capability 8.0 and later, input 1x3x512x512 for 2x models and
  1x3x256x256 for 4x models). The network
  weights were not retrained or otherwise changed; numerical precision of the
  computation may differ from the original files. SHA-256 values of the 14 source
  ONNX files are listed below; those of the engines are in mangajanai-trt-index.json.
  (14 lines: <source file name>  <sha256>  ->  <engine file name>)
License history of the source models (the author's repository):
  (same as the MangaJaNai model pack NOTICE; both license texts included)
The engines were generated with NVIDIA TensorRT 10.16.1.11. Running them requires
mImageViewer's TensorRT acceleration pack, which is distributed under NVIDIA's
license terms.
Provided "as is", without warranties.
```

- **利用者の決定 (2026-12-01、統括経由)**: (1) 変換は CC 2(a)(4) の「技術的な変更」(形式の変換) として扱い、NOTICE に変換したことと内容
  (TensorRT の版・精度・入力の形・対象の GPU 世代) を書く。元の 2 つのライセンスを今までどおり併記し、mIV の寄与に別のライセンスは付けない。
  (2) 今のパックの NVIDIA の通知 (「mImageViewer での利用に限る」「リバースエンジニアリングの禁止」) は、このアドオンに**付けない**。
  条件は「NVIDIA の一次資料で、エンジンの再配布の条件に反しないことを示す。反する見込みがあれば実装の前に統括へ返す」。

### 6.1 TensorRT のライセンスの確認 (一次資料、2026-12-01)

読んだもの: <https://docs.nvidia.com/deeplearning/tensorrt/latest/reference/sla.html> (本体の SDK SLA は v. May 24, 2021、
TensorRT Supplement は v. February 25, 2021、頁の更新は Nov 18, 2026)。読み取りは web 取得の担当 (サブエージェント) が行い、引用はその報告による。

- 再配布してよい部分: Supplement の 2. "the runtime files .so and .dll"。1.1(3) は「本契約で distributable とされた部分」を、要件を満たす
  アプリケーションに組み込んで配ることを許す。
- **builder が作るエンジン (engine・plan・serialized) の再配布の条件は明示されていない**。builder が作ったファイルが distributable かどうかは書かれていない
  (SDK の内容の説明に "native API input/output files" という語はあるが、エンジンの配布には触れていない。R2 #3 で訂正)。
- 2.2: 明示に許した場合を除き、SDK のどの部分も複製・配布・改変・派生物の作成をしてはならない。3.1: SDK とその改変物・派生物の権利は NVIDIA。
  3.2: 開発者のアプリケーション (と、サンプルコードの派生物) の権利は開発者。エンジンがどちらに当たるかは書かれていない。
- 1.2 Distribution Requirements: (1) SDK の部分を超える機能があること、(2) 配布した SDK の部分はアプリだけが使うこと、(3) 通知の文
  (サンプルコードの派生物だけが対象)、(5) アプリの配布条件が本契約 (NVIDIA の知的財産の保護を含む) と整合すること。
  通知の同梱を求める条文は (3) だけで、エンジンについての通知の義務は書かれていない。

**整理 (法的な断定ではない)**: エンジンを開発者の生成物と読めば、NVIDIA の通知を付ける義務は無い。SDK の派生物と読めば、通知の有無に関係なく
再配布の許諾の範囲がはっきりしない。後者は今の高速化パックのエンジン (`engines-ampere_plus.zip`) にも同じく当てはまる、既存の未確定事項である
(パックの NOTICE は「runtime の配布の条項による」と解釈を書いているだけ、`build_trt_pack.rs` の NOTICE 文)。したがって
**「付けなくても条件に反しない」とは一次資料から示せない**。2026-12-01 にこの結果を統括へ返した。段 1 と S0 は配布を伴わないので先に進め、
アプリの実装 (段 2) と公開はこの判断の後にする。

**利用者の決定 (2026-12-01、統括経由、上の整理と「今のパックのエンジンも同じく未確定」を伝えたうえで)**: **事実だけを書く**。アドオンに制限は書かない。
NOTICE には次の趣旨の一文だけを入れる (TensorRT の版を含める):

```text
The engines were generated with NVIDIA TensorRT 10.16.1.11. Running them requires
mImageViewer's TensorRT acceleration pack, which is distributed under NVIDIA's
license terms.
```

エンジンの再配布の扱いは、今の高速化パックのエンジンと同じ (どちらも SLA に明示が無い状態のまま配る)。NVIDIA が条件を明示した場合は両方を見直す。

---

## 7. 段の分け方と計測

### 7.1 段 1 (実装: Codex) — 道具だけ。製品の挙動は変えない

- `setup-tensorrt-pack.ps1` に `-TargetDir` (省略時は今と同じ `%APPDATA%`) と `-CacheDir`。ASCII のみ。マーカーの版と BOM は §2.3 の修正。
- 開発用 exe `build_mangajanai_trt` (§2.3)。`bench_ai --legacy-direct-trt` で MangaJaNai をプロセス内の TensorRT で動かせるようにする
  (今は `register_eps` で DirectML に落ちる)。製品の経路 (`register_eps` の本体側・worker・`--tensorrt-build`) は変えない。
- テスト: 道具の引数・既定 data-dir の拒否・空の出力先・新規エンジンの数・名前の重なり・既存ファイルの変化・summary を、
  偽のフォルダで検査する。runtime の他バックエンドでの拒否と setup マーカーの版の同期も GPU なしで検査する。

### 7.2 S0 (エージェントがメイン PC で行う。製品の GUI は起動しない)

以下は当初の S0 の計測条件。DirectML 192 / TensorRT 256 の結果は履歴として残す。現在のタイル契約は §3.2、公開前の再確認は §7.3 に従う。

隔離フォルダ (`G:\home\mimageviewer-mangajanai-assets\trt-build\`) で。**配布の候補のエンジンは `build_mangajanai_trt` が空のフォルダに作ったものだけ**とし、
計測 (bench) の実行はそれぞれ別のキャッシュのフォルダを使う。動的な profile は形が増えると同じ名前のエンジンを作り直すので、計測で配布の候補を書き換えない (R1 #4)。

1. 全 DLL を展開し、`build_mangajanai_trt` で 14 種のエンジンを作る。作成時間・エンジンの bytes・グラフの分割の有無・`.profile` の有無を記録する。
2. **配布する DLL だけの環境での成立条件** (§4.3 の 1〜4): 別の隔離フォルダにパック v3 の配布 17 個だけ (`licensing-tensorrt.md` の REQUIRED) を置き、
   ONNX を**別のフォルダ** (ファイル名は同じ) に、エンジンを配布の形 (平らなフォルダ) で置く。ORT の詳細ログを有効にし、デシリアライズ・使われた EP・
   前後の sha256 と一覧、エンジンを消したとき・形 192 を渡したときの終端と時間を記録する。
3. 速さの目安 (プロセス内、`bench_ai --legacy-direct-trt`、warmup 1・runs 3、同じ PC・同じ入力): 基準は**今の既定の DirectML (タイル 192)**。
   TensorRT はタイル 256 と 512 (それぞれ別のキャッシュ)。入力の高さ 1200px と 2048px、2 倍と 4 倍。入力は §1.925 の比較で使った利用者の白黒ページを
   縮小したもの。VRAM (`nvidia-smi`)。
4. 出力の差 (DirectML 192 と TensorRT の画素の差の最大・平均) と、拡大した画像でのタイルの継ぎ目の目視用の切り出し。

**関門 S0**: 2 の成立条件を全部満たし、3 で今の DirectML より明らかに速い (目安 1.3 倍以上) こと。結果 (速度の比・エンジンの合計の大きさ・終端の挙動) を
統括へ報告してから段 2 に進む。大きさが推定 (約 1.1 GB) から大きく外れたら §9 Q2 を確かめ直す。

### 7.2.1 S0 の結果 (2026-12-01、メイン PC RTX 4090、実行と集計: ClaudeCode。製品の exe は起動していない)

道具は段 1 の `build_mangajanai_trt.exe` と `bench_ai.exe` (release、`--features dev-tools`)。隔離フォルダは `G:\home\mimageviewer-mangajanai-assets\trt-build\`
(`data-full` = builder resource を含む全 40 DLL、`data-runtime` = 配布の 17 DLL + `INSTALL_OK` だけ、`data-dml` = DirectML 用)。

1. **作成**: 14 種とも作成できた。1 モデル 49〜74 秒 (opt level 3、合計約 14 分)。どのモデルもエンジンは 1 つ (グラフの分割なし) と 34 bytes の `.profile`。
   エンジンは 71,862,124〜81,296,260 bytes、**14 個と `.profile` の合計 1,122,625,012 bytes (約 1.05 GiB)**。推定 (約 1.1 GB) どおりで、§9 Q2 の確かめ直しは要らない。
2. **配布の DLL だけの環境での成立条件** (§4.3 の 1〜4)。ONNX は作成時と別のフォルダ (同じファイル名) に置き、エンジンは平らなフォルダの複製で確かめた:
   1. ORT の詳細ログに `[TensorRT EP] DeSerialized <エンジンのフォルダ>\TensorrtExecutionProvider_..._fp16_sm80+.engine` が出た (`profile` も `DeserializeProfileV2`)。満たす。
   2. `All nodes placed on [TensorrtExecutionProvider]. Number of nodes: 1`。CUDA EP・CPU には置かれていない。満たす。
   3. 推論の前後でフォルダの 28 ファイルの sha256 と一覧が同じ。満たす。
   4. エンジンの無い空のフォルダでは約 2.5 秒、タイル 192 (profile の外) では約 3.5 秒で、`IBuilder::buildSerializedNetwork: ... Unable to load library:
      nvinfer_builder_resource_sm89_10.dll` → `TensorRT EP failed to create engine from network` の失敗を返した。空のフォルダに何も書かれず、
      形の違う側のフォルダも sha256 が変わらなかった。満たす (作り直しには成功しない。EP context の形に改める必要は無い)。
3. **速さの目安** (プロセス内の TensorRT、worker 無し。利用者の白黒ページ 3 枚、warmup 1・runs 3 の中央値、ms):

| 入力の高さ | 倍率 | DirectML (タイル 192) | TensorRT (タイル 256) | 比 |
| --- | --- | --- | --- | --- |
| 1200px | 2 倍 | 925〜997 | 468〜475 | 1.97〜2.12 |
| 1200px | 4 倍 | 1,763〜1,840 | 994〜1,049 | 1.75〜1.79 |
| 2048px | 2 倍 | 2,723〜2,794 | 1,200〜1,289 | 2.17〜2.32 |
| 2048px | 4 倍 | 5,027〜5,147 | 2,750〜2,802 | 1.79〜1.87 |

   VRAM (`nvidia-smi` の全体の使用量の最大 − 開始時): DirectML 2 倍 約 +370 MiB・4 倍 約 +920 MiB、TensorRT 2 倍 約 +500 MiB・4 倍 約 +740 MiB
   (他のプロセスの分を含む目安)。
   タイル 512 は測れなかった。bench の倍率の検出がタイルの上書きを使わず 256 で推論し、512 のエンジンの profile の外になって失敗した (道具の制約。
   段 2 で MangaJaNai の倍率の検出を省いた後に、必要なら測る)。**この時点では段 2 をタイル 256 で進めた。後の計測と利用者決定は §7.3.2。**
4. **出力の差**: DirectML (192) と TensorRT (256) の差は、3 枚中 2 枚で平均 6〜17 (0〜255)・最大 255 と大きかった。切り分けのため DirectML をタイル 256 で
   流すと、DirectML 192 と DirectML 256 の差が平均 6.2〜9.3 (画素の 19〜26% が 8 を超える)、**DirectML 256 と TensorRT 256 の差は平均 0.74〜0.92
   (8 を超える画素は 0.5〜0.9%)**。差の大半はタイルの大きさで、このモデルが灰色の部分に描く網点の位置がタイルの区切りで変わるため
   (§1.925 §4.3 の性質)。TensorRT 自体の差は小さい。拡大の切り出し (`trt-build\bench\crops\`、左 DirectML 192・右 TensorRT 256) を設計担当が見た範囲では、
   網点の細かい並びの違いだけで、継ぎ目は見えなかった。**利用者の見え方の確認は §7.3 の公開前の関門で行う**。

**関門 S0: 通過** (成立条件 1〜4 を満たし、全条件で 1.75 倍以上)。2026-12-01 に統括へ報告し、段 2 に進む。

### 7.3 worker 経由の計測 (段 2 の後、公開前の関門)

- worker 経由 (`bench_ai --backend tensorrt`) は `mimageviewer-core.exe` を画面なしの worker として起動する。統括の可 (§9 Q3) の条件で、
  メイン PC で隔離した `--data-dir` を明示して行い、終わったらプロセスが残っていないことを確かめる。
- 段 2 の実装 (worker の fp16 変換・本体側のセッションの扱いを含む) で、`bench_ai --backend tensorrt --engine-dir ...` (§4.2 の診断用の source) を使い、
  基準の DirectML (2 倍は 512、4 倍は 256) と同じタイルの TensorRT を比べ、速さ (1200px・2048px × 2 倍・4 倍)、
  VRAM (本体と worker の両方)、出力の差と継ぎ目を記録する。worker の通信の上乗せは §1.926 の記録で 1 タイル約 7 ms。
- **関門 (公開前)**: bench の JSON で**全タイルの経路が `trt`** (worker) で、`trt_fallback_dml` が 1 つも無いこと。そのうえで実際の worker 経由で今の DirectML より明らかに速く、出力の差と継ぎ目が §1.925 の評価を損なわない (目視用の切り出しを統括へ渡し、
  必要なら利用者が見る)。満たさなければ公開しない。
- Ampere (RTX 3080 Laptop) での確認は、サブ PC2 に同じキットを流してもらう ([upscale-speed-926-bench.md](upscale-speed-926-bench.md) と同じ形)。
  手順は統括へ返す。

### 7.3.1 worker 経由の計測の結果 (2026-12-01、メイン PC RTX 4090、実行と集計: ClaudeCode)

以下はタイル変更前の履歴。2 倍 512 の再生成後の worker 経由の成立・速度・出力の関門は未確認で、別途確認する (§3.2・§7.3)。

段 2 の実装 (`cd0b0b359`) の release の `bench_ai.exe` と、worker としての `mimageviewer-core.exe` (画面なし、隔離した `--data-dir`、§9 Q3 の条件)。
TensorRT 側は配布の 17 DLL だけの `data-runtime` と、配布の候補 (`engines-256`) の平らな複製のフォルダ。入力は S0 と同じ利用者の白黒ページ 3 枚、warmup 1・runs 3 の中央値 (ms)。

| 入力の高さ | 倍率 | DirectML (タイル 192) | TensorRT の worker (タイル 256) | 比 |
| --- | --- | --- | --- | --- |
| 1200px | 2 倍 | 1,089〜1,218 | 436〜489 | 2.23〜2.64 |
| 1200px | 4 倍 | 1,689〜1,801 | 997〜1,052 | 1.61〜1.81 |
| 2048px | 2 倍 | 2,704〜3,205 | 1,230〜1,426 | 1.90〜2.41 |
| 2048px | 4 倍 | 5,736〜5,877 | 2,766〜2,916 | 2.02〜2.10 |

- **経路**: bench の JSON の全タイルが `trt` (1200px は 588 タイル、2048px は 1,524 タイル)、`trt_fallback_dml` は 0、errors は空。
- **出力**: worker 経由の出力は S0 のプロセス内の TensorRT (タイル 256) と画素が完全に一致した (4 枚で最大差 0)。DirectML (192) との差は S0 §7.2.1 の 4 のとおりで、
  大半はタイルの大きさによる網点の並びの違い。
- **VRAM** (`nvidia-smi` の全体の最大 − 開始時、他のプロセスを含む目安): TensorRT の worker 約 +600〜+820 MiB、DirectML 約 +470〜+960 MiB。
- 計測の前後でエンジンのフォルダの全ファイルのハッシュは同じ。計測の後に worker のプロセスは残っていない。
- 補足: 最初の実行では worker が起動直後に終わった (`target
elease` に FFmpeg の DLL が無かったため。計測の道具の準備漏れで、製品の配布物は DLL を同梱する)。
  `scripts\setup-test-dlls.ps1 -CargoProfile release` で置いてから計測した。
- **関門 (公開前) の残り**: 出力の見え方の利用者の確認 (切り出し `G:\home\mimageviewer-mangajanai-assets\trt-build\bench\crops\`)、Ampere (サブ PC2) での確認、
  取得から表示までの実機の確認 (§7.5 の手順)。
- **見え方の利用者の確認 (2026-12-01、観測者: 利用者、`trt-build\bench\crops\` の DirectML 192 と TensorRT 256 の比較)**: 「アップスケール前にあったモヤのような部分が、
  アップスケールで軽減しむしろきれいになり、DirectML 側のみにあったもやのようなものも解消しています。問題なさそうに見えます。」 → 見え方の関門は通過。
  残りは Ampere (サブ PC2) での確認と、取得から表示までの実機の確認 (§7.5 の手順)。

### 7.3.2 タイルの大きさと「灰色のまだら」(2026-12-01、統括からの依頼。実行と集計: ClaudeCode、メイン PC RTX 4090)

**発端 (利用者の観察、2026-12-01、統括経由)**: 比較画像 `h2048_2x_0002_page_0001_left-dml192_right-trt256.png` の左 (DirectML 192) の左下と左の目のあたりに、
網点がつぶれた灰色のまだら (シミのような黒いモヤ) があり、右 (TensorRT 256) には無い。

**1. 3 枚の比較** (`G:\home\mimageviewer-mangajanai-assets\trt-build\bench\crops3\`、2048px の 2 倍、page_0001 と page_0028。`_3panel` は
DirectML 192 / DirectML 256 / TensorRT 256、`_4panel` は DirectML 512 を足したもの): 設計担当が見た範囲では、まだらは DirectML 192 だけに出て、
DirectML 256・TensorRT 256・DirectML 512 には出ていない。**計算の誤差ではなく、タイルの大きさの違い**と考えられる。根拠は、同じタイル 256 なら DirectML と
TensorRT の差は平均 1 未満 (§7.2.1 の 4) で、まだらの有無は実行環境ではなくタイルの大きさで分かれていること。モデルに一度に見える範囲 (タイル 192 なら 192×192。重なり 32 を引いた送り幅は 160)
が狭いと、網点を描くか灰色にするかの判断がタイルごとに分かれる、という統括の見立てと合う。ブロックの平均と標準偏差で「平らな灰色」の割合を数える簡単な指標では差が
出なかった (まだらは網点が薄く残った灰色で、単純な閾値では拾えない)。見え方の判断は利用者に任せる。

**2. 変更前の DirectML のタイルが 192 だった理由 (コード)**: `src/ai/upscale.rs` の `TILE_SIZE = 192` と当時の `model_tile_size` (DirectML / CPU は 192、TensorRT は 256)。
決めたのは 2026-04-27 の commit `78084ec4c` で、根拠は Real-ESRGAN anime6b (別のモデル) の大きな画像での計測「DirectML はタイル 256 で 2,696 → 3,914 ms と 1.45 倍
遅くなる」。MangaJaNai の導入 (§1.925) でもこの値をそのまま使った (§1.925 の設計は「192 のまま始め、計測して決める」としていた)。

**3. タイルごとの速さと GPU メモリ** (`bench_ai`、利用者の白黒ページ 3 枚の平均、warmup 1・runs 3。GPU メモリは Windows の性能カウンター
`GPU Process Memory(pid_*)\Dedicated Usage` で bench のプロセスだけの最大を取った。TensorRT はプロセス内 (worker 無し) で、worker の場合も同じ程度と見込む。
一部の計測は別のビルドと同時に走ったので、数 % の揺れはあり得る):

| 入力 | 倍率 | DirectML 192 | DirectML 256 | DirectML 384 | DirectML 512 | TensorRT 256 | TensorRT 512 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1200px | 2 倍 | 971 ms | 796 | 553 | **381** | 574 | **288** |
| 1200px | 4 倍 | 1,836 | **1,477** | 1,647 | 1,643 | **1,080** | 1,159 |
| 2048px | 2 倍 | 3,314 | 2,033 | 1,266 | **1,053** | 1,291 | **694** |
| 2048px | 4 倍 | 5,472 | 5,121 | 4,807 | **3,877** | 3,246 | **3,005** |
| GPU メモリ (2 倍) | | 376 MiB | 502 | 923 | 1,421 | 500 | 724 |
| GPU メモリ (4 倍) | | 922 MiB | 1,418 | 3,106 | 5,093 | 722 | 1,676 |

- **白黒漫画モデルの 2 倍は、タイルを大きくするほど速い**。DirectML 512 は 192 の 2.5〜3.1 倍で、2048px の 2 倍が 3.3 秒 → 1.05 秒になり、今の TensorRT 256 (1.29 秒) より速い。
  TensorRT も 512 で 256 の約 2 倍 (2048px の 2 倍 0.69 秒)。4 月の anime6b の結果 (DirectML は 256 で遅くなる) は、このモデルには当てはまらなかった。
- **4 倍は差が小さい**。DirectML は 1200px で 256 が最速 (192 の 1.24 倍)、2048px は 512 が最速 (1.41 倍) だが GPU メモリが 5 GiB になる。TensorRT は 256 と 512 がほぼ同じ。
- 2 倍のモデルは入力を先に半分の大きさに折りたたむ (pixel-unshuffle、§1.925 §4.3 の F5) ので、同じタイルでも 4 倍より計算が軽く、大きなタイルの不利が出にくいと考えられる (推定)。

**4. 8 GB 程度の GPU と内蔵 GPU の見込み** (推定。実機では未確認):
- 上の GPU メモリは 1 つのモデルで 1 枚を処理している間のプロセスの最大。§1.950 で白黒漫画モデルのセッションの積み上がりを最大 2 個にした (計測当時このブランチには未取り込み。2026-12-02 に §4.3 の形で統合) ので、作業領域が
  セッションごとに残るなら最大で約 2 倍になる (DirectML が作業領域を解放するかは未確認)。
- 8 GB の GPU: 2 倍のタイル 512 (1.4 GiB、2 個で約 2.8 GiB) は、サムネイル・表示のテクスチャ (数百 MB〜1 GB 程度) と合わせても収まる見込み。4 倍のタイル 512 (5 GiB) は無理が出る。
  4 倍の 384 (3.1 GiB) も 2 個で 6 GiB を超え得る。4 倍は 256 (1.4 GiB) までが安全側。
- 内蔵 GPU: 専用メモリが小さく、DirectML は共有メモリ (システムの RAM) を使う。大きなタイルは 1 回の推論が長く、メモリの帯域も狭いので、速さの向上は 4090 より
  小さいか、逆になることもあり得る (未確認)。白黒漫画モデル (ESRGAN 系、約 16.7M パラメータ) は内蔵 GPU では元々かなり遅い見込み。
- **利用者決定 (2026-12-01、統括経由)**: 白黒漫画モデルの具体 14 種だけ、2 倍は DirectML・CPU・TensorRT とも 512、4 倍は 256。重なりは 32 のまま。他のモデルのタイルは変えない。
  TensorRT の 2 倍のエンジン 7 個を 512 で作り直す (名前のハッシュはモデルのファイル名とグラフで決まり、形には依らない見込み。作り直して確かめる)。
  **エンジンは公開前なので、決まってから作り直せば公開済みの資産に影響しない。**
- この決定で DirectML / CPU の表示結果 (網点の並び・まだら) も変わる。見え方の利用者確認、再生成したエンジンの対応表・profile・bytes/sha256、
  新しい固定タイルでの worker 経由の公開前の関門は確認待ち。上の計測値を新契約の完了証拠に読み替えない。

### 7.3.3 タイルの変更と §1.950 の取り込み後の計測 (2026-12-02、メイン PC RTX 4090、実行と集計: ClaudeCode)

対象は `7748660c7` (タイル: 2 倍 512・4 倍 256、§1.950 の取り込み済み) の release の `bench_ai.exe` と worker の `mimageviewer-core.exe` (画面なし・隔離した `--data-dir`)。
エンジンは配布の候補 `engines-final` (2 倍は 512、4 倍は 256 で作り直したもの) の平らな複製。入力は利用者の白黒ページ 3 枚、warmup 1・runs 3 の中央値。

**速さ** (ms。左の列は §7.3.1 の v5.10.x の DirectML 192):

| 入力 | 倍率 | DirectML 192 (前) | DirectML (新しいタイル) | TensorRT の worker (新しいエンジン) |
| --- | --- | --- | --- | --- |
| 1200px | 2 倍 | 1,089〜1,218 | 361〜395 | 244〜271 |
| 1200px | 4 倍 | 1,689〜1,801 | 1,481〜1,515 | 969〜1,015 |
| 2048px | 2 倍 | 2,704〜3,205 | 922〜953 | 577〜594 |
| 2048px | 4 倍 | 5,736〜5,877 | 3,738〜3,802 | 2,576〜2,593 |

- 経路: DirectML の実行は全タイル `dml`、TensorRT の実行は全タイル `trt` (DirectML への落ち 0、errors 空)。2 倍は 512 になったのでタイルの数が減った (2048px で 1,524 → 372)。
- 計測の前後でエンジンのフォルダは変わらず、worker のプロセスは残っていない。

**白黒漫画モデルのセッション 2 個 (§1.950) のときの GPU メモリの最大** (Windows の性能カウンター `GPU Process Memory(pid_*)\Dedicated Usage` を、bench と
その子の worker のプロセスについて約 1 秒おきに足した最大。ページ 2 枚をモデルの順に処理。標本の間隔より短い山は取りこぼし得る):

| 組み合わせ | DirectML | TensorRT の worker (と bench) |
| --- | --- | --- |
| 2 倍 512 × 2 (1200p・2048p) | 2,704 MiB | 1,142 MiB |
| 4 倍 256 × 2 (1200p・2048p) | 2,697 MiB | 1,142 MiB |
| 混在 (2 倍 2048p・4 倍 1200p) | 2,700 MiB | 1,142 MiB |
| 2 倍 × 3 (上限の確認) | 2,704 MiB | 796 MiB (取りこぼしの可能性) |
| 4 倍 × 3 (上限の確認) | 2,697 MiB | 1,142 MiB |

- 3 個目のモデルを使っても最大は増えない (上限 2 個が効いている)。DirectML は 1 個で約 1.4 GiB (§7.3.2) で、2 個で約 2.7 GiB。TensorRT は 2 個で約 1.1 GiB。
- TensorRT を使うときは本体に白黒漫画モデルの DirectML のセッションを作らない (倍率は種類から決まり、DirectML のセッションは worker の失敗で落ちたときだけ読む)。
  worker の白黒漫画モデルも §1.950 と同じ上限 2 個 (本体と worker で別に数える)。
- 8 GB の GPU の見込み (推定、実機では未確認): DirectML の約 2.7 GiB に、表示のテクスチャとほかのモデルを足しても収まる見込み。内蔵 GPU は §7.3.2 の 4 のとおり未確認。

### 7.3.4 サブ PC2 での取得から表示までの確認 (2026-12-02、観測者: サブ PC2 の Claude、判定: ClaudeCode)

ビルド: `7748660c7` の `prepare-portable-smoke.ps1 -DebugAssertions` の portable (`mimageviewer.exe` が本体。worker も同じ exe から作られる)。GPU は RTX 3080 Laptop (Ampere)。
データは `--data-dir C:\miv-test-v5\948\data` (新しい空のフォルダ)。エンジンは同じ PC の `127.0.0.1:8765` のファイルサーバー (`serve-loopback.ps1`) から、
取得先の環境変数 `MIV_MANGAJANAI_TRT_MODEL_BASE_URL` で差し替えて取得した。TensorRT 高速化パック (2,298.8 MiB) と白黒漫画モデル (0.48 GB) は mIV の取得の画面から
既定の取得先で取得した。入力は人物の出ない合成のページ 4 枚 (コマ割り・網点・線。利用者の素材は使っていない、下の経緯)。

| 項目 | 結果 (出どころ) |
| --- | --- |
| 取得の画面 | 1.13 GB・2 つのライセンスの説明・FP16・TensorRT 10.16.1.11・RTX 30 以降・保存先が出た (サブ PC2 が見た、写真 `r6-engine-dialog*.png`)。「取得元」は既定の名前のまま表示される (差し替えは試験用の環境変数だけなので想定内) |
| 取得先の差し替え | サーバーのログに index の 200 が 2 回と 31 ファイルの 200 (`server-log.txt`、メイン PC で 33 行を確かめた) |
| 導入 | 約 15 秒で「次の処理から使えます」→「導入済みです」。**再起動なし** (サブ PC2 が見た) |
| エンジンのフォルダ | 導入直後と使用後の 34 ファイルの SHA-256 が同一 (`engines-before.csv` / `engines-after.csv`、メイン PC で diff を確かめた) |
| 補正パネルの案内 | 取得前は「TensorRT 用のエンジンを追加すると速くなります」が出て、導入後は消えた (サブ PC2 が見た) |
| 経路 | `TRT worker lifecycle start cause=LazyDemand` → `TRT route wait: 107.5 ms -> trt (attached)` (§1.950 の待ち)。`trt-worker.log` に `LoadModel mangajanai_4x_1200p: 1072 ms`・`LoadModel mangajanai_2x_1200p: 353 ms`。「TRT worker failed」「DirectML で処理しました」「panic」は無い (サブ PC2 がログから読んだ。worker のログはメイン PC でも確かめた) → **Ampere でハードウェア互換のエンジンが読め、TensorRT で処理された** |
| 見た目 | 2 倍の 1 枚目を画面に合わせた大きさで比べ、DirectML と TensorRT の差は見えない。まだら・継ぎ目は見えない (サブ PC2 が見た、`r7-compare-2x-zoom.png`)。等倍では未確認 |

待ち時間 (ログの Upscaling → Upscale complete、高さ 1200px の合成ページ、サブ PC2 がログから読んだ):

| 倍率 | DirectML | TensorRT |
| --- | --- | --- |
| 2 倍 | 1 枚目 1.3〜1.7 秒 (読み込み込み)、2 枚目 1.1 秒 | 1 枚目 1.8 秒 (LoadModel 0.35 秒込み)、2 枚目 0.8 秒 |
| 4 倍 | 1 枚目 4.7 秒 (+読み込み 0.6 秒)、2 枚目 4.2 秒 | 1 枚目 4.6 秒 (LoadModel 1.07 秒込み)、2 枚目 3.2 秒 |

- RTX 3080 Laptop では、TensorRT の利得は 4090 (§7.3.3、1.4〜1.6 倍) と同じ程度 (2 倍 1.4 倍・4 倍 1.3 倍)。
- **高さ 2048px の 2 枚は、取得の前後とも「AI 未適用: 大きさの上限」で処理されなかった**。AI アップスケールの大きさの上限の既定値が 2048×2048 未満
  (`settings.rs` の `default_ai_upscale_skip_px` = 2048) で、高さ 2048px は対象外になるため。§1.948 の前からの既定の動きで、§1.948 の不具合ではない。
  白黒漫画モデルの作者が想定する元の高さは 1200〜2048px なので、既定の上限のままでは 2048p の帯 (高さ 1985〜2047px だけが対象) がほとんど使われない。
  上限の既定値を見直すかは別件 (統括へ報告)。2048px の TensorRT の処理はメイン PC の計測 (§7.3.3) で確かめている。

経緯 (試験の素材): 最初に渡した利用者の比較用の漫画のページに成人向けの表示のある作品が含まれ、サブ PC2 の Claude が作業を断った。設計担当が中身を確かめずに渡したため。
合成のページに差し替えて確認した。渡した分の画像とその写真・サムネイルのキャッシュは、利用者の決定 (渡した分だけ消す) で統括 (メイン PC) とサブ PC2 が消した。

別件: 最初の起動は `--perf-log` 付きで、全画面を開いたときに debug_assertions の検査 (`ui_fullscreen.rs` の `FsRenderPerfRecorder::mark_at`、期待 `NativeVideoBackdrop`・
実際 `HarvestPageDims`) で落ちた。全画面の描画の計測の段の順序の検査で、§1.948 とは関係が無く、配布の release では検査が無効。`--perf-log` を外して確認した。

**判定**: 公開前の関門のうち、取得から表示まで・Ampere での読み込み・再起動なしで使われること・エンジンのフォルダが書き換わらないこと、を満たす。
見え方は利用者の確認 (§7.3.1 の末尾) で済み。残りは公開 (統括と利用者の了承の後)。

### 7.4 段 2 (実装: Codex) — アプリ

§3〜§5 の全部: `AddonKind::MangaJaNaiTrt`、index の検証と対応表、2 つ目の snapshot (§4.1)、§4.2 の経路の契約、worker の `LoadModel` と fp16 の変換、
削除の連動、アドオン一覧・補正パネルの案内・取得の画面、文書 (本書・[mangajanai-925-plan.md](mangajanai-925-plan.md) §5.5・
[tensorrt-worker-design.md](tensorrt-worker-design.md)・[preset-and-adjustment.md](preset-and-adjustment.md)・マニュアル・
[tensorrt-pack-distribution.md](tensorrt-pack-distribution.md) の版上げの項目)。release-checklist の追加モデルの公開の節は、段 2 の実装指示に従い段 3 に置く。

### 7.5 段 3 — 公開の準備

`build_mangajanai_trt_addon.py` とその単体テスト、release-checklist の手順。Release の作成は利用者の了承を得て公開担当 (統括) が行う。

- 資産作成の入口は `--engines <build_mangajanai_trt の出力先> --license <現在の LICENSE> --tag-license <1.0.0 の LICENSE> --output <新規または空の出力先>`。
  summary は入力先の `build-summary.json` を使う。`--verify-assets <資産フォルダ>` は生成済み資産を検査する専用入口とする。
- summary の 14 種の元 ONNX を既存モデル builder の固定値に照合し、engine/profile の名前はアプリの固定対応表と一致させる。
  実体の bytes/sha256 と FP16・各モデル行のタイル (2 倍 512 / 4 倍 256)・AMPERE_PLUS・opt level 3・pack v3 の版を検査する。
  全体の `tile` は使わず、各行の具体モデルに対応する値を求める。旧形式の summary は受け付けない。
  エンジン 14 個・profile 14 個・作者の 2 つの LICENSE・NOTICE の 31 ファイルを index に載せ、index を含む **32 資産**を平らに出力する。
- 元ファイルのバイト列・名前は変えず、ONNX・DLL・summary・ログを資産に含めない。NOTICE は §6 の変換内容・来歴・元 ONNX の sha256 と engine の対応を記す。
  NVIDIA については §6.1 の生成・実行条件の事実だけを記し、追加制限や `NOTICE-NVIDIA.txt` は加えない。
- 単体テストは小さな偽資産と一時フォルダを使い、実モデル・GPU・ネットワーク・製品 exe を使わない。
  コマンドは `python -I -m unittest discover -s .\tools\mangajanai_model -p test_build_mangajanai_trt_addon.py`。
- [作成手順](../tools/mangajanai_model/README.md#tensorrt-エンジンの配布資産) に隔離 setup から生成・検証までを、
  [公開チェックリスト](release-checklist.md#白黒漫画モデルの-tensorrt-エンジンの公開初回エンジン更新時) に公開前の local HTTP による取得・表示、
  利用者の了承後の prerelease 公開 (latest にしない)、公開後の空フォルダへの再取得と sha256 照合を置く。
  local HTTP の上書き変数は `src/addon.rs::AddonKind::base_url()` の実装どおり `debug_assertions` 有効時だけを対象とする。
  製品の起動・対話確認・公開は本段の道具実装では行わず、それぞれの承認と担当へ引き継ぐ。

---

## 8. 状態の組み合わせを減らす検討・まれな失敗の割り切り

| 手 | 採否 | 理由 |
| --- | --- | --- |
| エンジンを事前に作って配る (利用者の PC で作らない) | **採用** (利用者決定) | 作成中の待ち・作成中の表示・作成中は DirectML か、の組み合わせが無くなる |
| 最初の MangaJaNai の要求も共通 worker の準備を待つ | **採用** (§1.950、利用者決定を 2026-12-02 の取り込みで適用) | モデル準備前に経路を一度だけ決め、最初だけ DirectML になる組み合わせをなくす。取消・失敗・世代の扱いを §1.950 と共用する |
| GPU 世代ごとに作らず AMPERE_PLUS の 1 組 | **採用** | 世代 × 版の組み合わせを作らない。費用は 5〜9% の速度 |
| 版を `model_id` に入れ、合わなければ使わない | **採用** | 版の比較・移行の処理を作らない。index の検証 1 か所 |
| 本体のアドオンと別のアドオンにする | **採用** | DirectML の利用者の取得を増やさない。代わりに「本体だけ」「両方」の 2 状態が増えるが、使うかの判定は §4.2 の 1 か所 |
| 本体の削除でエンジンにも削除の印 | **採用** | 「エンジンだけ残る」を作らない |
| 2 倍だけをエンジンにする | **不採用 (推奨)** | 倍率ごとに速さが変わる表が増える。大きさは利用者に確かめる |
| エンジンの状態をモデルと別の snapshot にし、受付時に 1 回だけ読む (R1) | **採用** | 要求の途中で経路が変わらない。取得・削除の後の失効処理が要らない。モデルの snapshot の比較が変わらないので、Remote の進行中の結果を失効させない |
| エンジンの状態を本体の結果の鍵に入れない | **採用** | 今の他のモデルもバックエンドを鍵に入れていない。context ごとの失効を作らない。出力の差は §7.3 の関門で確かめる |
| worker での失敗を覚えて次回から外す | **作らない** | 状態が増える。失敗は今の仕組みでそのタイルから DirectML に落ちる。版の検査で通常は起きない |
| エンジンの取得をモーダルにする | **不採用** | 取得中は「未導入」で、完了の 1 点で変わる (本体と同じ) |
| エンジンの導入後に再起動を求める | **不採用** | §4.2 の判定が受付時の snapshot で閉じているので要らない |

まれな失敗は割り切り (ログ + 通知 [+ もう一度追加])。取得の失敗・sha256 の不一致・ディスクフルは今のアドオンと同じ。ORT がエンジンを読めない場合
(ドライバーが古いなど) は、そのタイルから DirectML に落ちる今の仕組みに、ログと既存の lifecycle の通知を足すだけにする (§4.3)。
作り直しの経路に入ったときの終端は S0 で確かめて成立条件にする (§4.3、仕組みで塞ぐのではなく前提の確認)。

---

## 9. 利用者・統括に確かめること

| # | 内容 | 推奨 | 相手 |
| --- | --- | --- | --- |
| Q1 | エンジン (変換物) の再配布の表示 | **決定 (利用者、12-01)**: (1) 技術的な変更として変換の内容を NOTICE に書き、元の 2 つのライセンスを併記する。(2) NVIDIA の通知は付けない。一次資料に明示が無いこと (§6.1) を伝えたうえで、制限を書かず事実の一文だけを NOTICE に書くと決めた (今のパックのエンジンと同じ扱い) | 利用者 (統括経由) |
| Q2 | パックの大きさ | **決定 (利用者、12-01)**: 14 個すべて。S0 の実測が推定から大きく外れたら確かめ直す | 利用者 (統括経由) |
| Q3 | worker 経由の計測で `mimageviewer-core.exe` を画面なしの worker として起動 | **可 (統括、12-01)**。条件: 隔離した `--data-dir` を明示する。引数なし・`%APPDATA%\mimageviewer` 向けの起動はしない。窓を出さない (出る形なら事前に統括へ)。終わったらプロセスが残っていないことを確かめる | 統括 |
| Q4 | S0 のための NVIDIA / NuGet の公開配布の取得 (約 3.2 GB) | **可 (利用者、12-01)**。G: の隔離フォルダに置き、`%APPDATA%`・システムに入れない。builder resource など再配布できないファイルが配布物・リポジトリに入らないことを確かめる | 利用者 |

---

## 10. 独立レビューの記録

### R1 (2026-12-01、対象 `e5460b6e9`、Codex gpt-6.1-sol / xhigh / read-only、MCP 無効) — 判定 REVISE

別アドオンで配る選択・f32 の共有メモリを保つ方針・`model_id` で版を固定する方針は妥当とされた。指摘と対応:

| # | 指摘 | 対応 |
| --- | --- | --- |
| P2-1 | Attached を入口の判定に使うと初回に worker を起動できない。snapshot から LoadModel までの受け渡しが未定 | §4.2 で「起動の対象」と lifecycle ごとの経路を表で確定。`TrtModelSource` を受付時の snapshot から作り、route・upscale・pool・LoadModel まで渡す契約にした |
| P2-2 | 「builder resource が無いので失敗」は保証されない。ORT は cache miss・profile 外で作成の経路に入り、成功すればキャッシュを書く。CUDA / CPU への流れもあり得る | §4.3 に S0 の成立条件 1〜4 (デシリアライズ・使われた EP・前後の sha256・cache miss と形の不一致の終端) を置き、満たさなければ段 2 に進まない。作り直しに成功するなら EP context の形へ設計を改める |
| P2-3 | snapshot に入れると Remote は snapshot 全体を比べるので、エンジンの取得だけで進行中の結果が Superseded になる | §4.1 でエンジンをモデルと別の snapshot にした。Remote は経路の世代 (既存の worker の Attached と同じ意味) で区別する |
| P2-4 | S0 の速度の関門が出荷の経路を判定できない。基準は DirectML 192、worker 経由の費用、出力の差と継ぎ目、計測がキャッシュを書き換える | §7.2 で基準を DirectML 192 にし、配布の候補と計測のキャッシュを分けた。§7.3 に worker 経由の公開前の関門 (速さ・VRAM・出力の差・継ぎ目) を置いた。§4.5 で「丸め程度」の決め打ちをやめた |
| P3-5 | エンジンの読み込みの失敗が「ログだけ」 | §4.3 で既存の lifecycle の通知の枠にも出す。再試行・記憶は足さない |
| P3-6 | 元の ONNX の sha256 を index で表せない | NOTICE に 14 行で載せる (§6 の案) |

### R2 (2026-12-01、対象 `4289ce5a8`、同じ Codex セッションの継続) — 判定 REVISE

R1 の遅延起動・Remote の比較の分離・S0 の停止条件・公開前の関門・通知・元の ONNX のハッシュは改善と評価された。指摘と対応:

| # | 指摘 | 対応 |
| --- | --- | --- |
| P2-1 | 2 つの snapshot を固定する時点が、コードの受付の時点と一致しない (通常表示・先読みは enqueue 前、本は `admit()` の完了、Remote は epoch の計算が先) | §4.1 に入口ごとの固定の時点を書き、2 つを 1 つの組として 1 回で取り、epoch の計算から推論まで同じ組を渡す契約にした。エンジンの Checking は待たずに DirectML |
| P2-2 | 公開前の bench に要る source の作り方が無い | §4.2 に明示のパスから作る診断用の関数を置き、bench の worker 計測では `--engine-dir` を必須にした。§7.3 の関門に「全タイルが `trt`、`trt_fallback_dml` が 0」を足した |
| P3-3 | SLA に output という語が無い、は不正確 | §6.1 を「エンジンの再配布の条件は明示されていない」に限定した |
| P3-4 | 資産一覧に `NOTICE-NVIDIA.txt` と「確認待ち」が残っている | 決定に合わせて削った |

### R3 (2026-12-01、対象 `a6dc69b63`、同じ Codex セッションの継続) — 判定 ACCEPT

指摘なし。R2 の 4 件は解消と評価された。S0 と公開前の関門の実測は引き続き必須。

---

### 実装の独立レビュー (Codex gpt-6.1-sol / xhigh / read-only、実装担当とは別の会話。記録は設計担当)

- **I-R1 (2026-12-01、対象 `a4bd94704..fdda41dac`) — 判定 REVISE**: P2 `build_mangajanai_trt` のテストモジュールで `ModelKind` の import が無くテストが
  コンパイルできない (設計担当が段 1 のコミットの前に未使用の import を消したため。設計担当が直した)。P3 プライバシーの頁の「端末内に保存されるデータ」に
  エンジンの保存先が無い (日英に追記)。ほかに、受付の組の引き継ぎ・組み込み 5 種の経路・Remote の比較・source を区別するセッションのキャッシュ・
  共通 worker の削除と取り消しに不具合は無いとされた。テストの弱点 (実際の enqueue・Remote の実行をまたぐ組の固定、同じ kind・別 source の交互の読み込み)
  を補うテストを足した (`cd0b0b359`)。
- **I-R2 (2026-12-01、対象 `cd0b0b359`、同じ会話の継続) — 判定 ACCEPT**: 新規の指摘なし。追加した test fixture は `#[cfg(test)]` の中に閉じている。
- **I-R3 (2026-12-02、段 3 の道具 `e7c1cb07f`) — 判定 ACCEPT-WITH-CHANGES**: P3 local HTTP の手順が release の portable では実行できない (debug_assertions の試験ビルドの作り方が無い) → `prepare-portable-smoke.ps1 -DebugAssertions` を足した。P3 §7.3.2 の「見える範囲 160」の誤り → 直した。
- **I-R4 (2026-12-02、タイルの変更 `805d35f75` と §1.950 の取り込み `7160f5061`) — 判定 ACCEPT**: 指摘なし。取り込みで §1.950・§1.948 のどちらも落ちていないこと、経路の決定が 1 回であること、両方のプロセスの pin と LRU、worker の待ちの取り消しと起動失敗、Remote の取得済みの世代を確かめたとされた。
- **I-R5 (2026-12-02、master `c7b38ffb2` (§1.946 AI 自動タグ) の取り込み `5aa548932`) — 判定 ACCEPT**: 指摘なし。`AddonKind` の Tagger と MangaJaNaiTrt の両方、取得・削除、設定・About・取得の画面、privacy (日英) に欠落なし。関連テスト 707 件成功、`App` = 109,960 bytes (< 110,000)。
- 設計担当が流したテスト: 関連の filter (MangaJaNai・TensorRT worker・final pipeline・upscale の選択・Remote の AI・アドオン・`bench_ai`・`build_mangajanai_trt`)
  296 件すべて成功 (cd0b0b359)。途中で既存の MangaJaNai のテスト 2 件が失敗し (本体とエンジンの busy の混同)、実装担当が直した (fdda41dac に含む)。

## 11. 段 2 実装の記録

2026-12-01。実装担当は利用者の指定により cargo のビルド・テスト・check・clippy、製品 exe の起動、実プロファイルへのアクセスを行っていない。
以下はソースの変更内容であり、実行時の確認結果ではない。公開前の worker 経由の関門 (§7.3) は別途必要。

- `mangajanai_trt_addon` に固定の 14 組の対応表・31 ファイルの index 契約・上限・独立した `TrtEngineSnapshot` を置く。
  `model_id` は `mangajanai-v1-fp16-trtpack3-ampere-plus`、差し替えは `MIV_MANGAJANAI_TRT_MODEL_BASE_URL`。
  profile は新しい `FileKind::Profile` (`profile`) とし、engine の `Model` と取り違えない。名前の `+` はこのアドオンだけに許可し、固定の全名で再検査する。
- 既存の MangaJaNai owner の同じ排他的 worker で両方を走査・取得・削除予約・再追加する。モデルの準備完了を先に publish し、
  エンジンの Checking を待たせない。モデルの Snapshot 自体は変更せず、エンジンの取得・削除でモデルの Arc・比較・generation を更新しない。
  本体の削除予約でエンジンも予約する。本体の再追加は本体の印だけ、エンジンの再追加はエンジンの印だけを外して照合する。
- UI と worker の組み合わせを増やさないため、取得等は同じ worker の単一 Task とし、完了通知は `MangaAddonEvent::{Models,Engines}` で対象を表す。
  専用の再構築経路・別の待機 worker・失敗を覚える表は追加しない。まれな失敗はログと通知で扱う。
  モデルの走査完了では、残りを `EngineStartup` / `EngineScan` の phase に移してからモデルを publish する。
  `is_busy` はモデルの実行中・受付済み操作、`engine_is_busy` は共有 I/O worker の占有を表す。本体の確認要求は本体の Checking だけを調べ、
  エンジンの確認要求は `request_engine_scan` に分ける。エンジンだけの Checking を理由に確定済みの本体を再走査しない。
  エンジン処理中の本体操作は `Worker::DrainingFor` の 1 件の型付き要求として受け付け、受理した時点で worker のコマンド channel に所有権を渡す。
  同じ排他 worker がエンジン I/O の完了後に次の処理を実行する。UI の完了受信は状態の切り替えだけで、別 worker の起動はしない。
  受理直後に UI を閉じても、worker は受理済みの削除予約を捨てず、両方の印を書いてから終了する。
  本体削除は依存するエンジン取得・読み取り専用走査を既存の取消 token で止める。起動時の削除処理や再追加の照合は安全な完了まで待つが、UI は待機しない。
  削除受付後は古いエンジン結果・Installed イベントを採用せず、削除予約を Usable に戻さない。通常の本体取得・再追加の後にも有効なエンジン走査結果は保つ。
  待ち行列の一般化・別 thread の同時 I/O・再試行・途中状態の復旧は追加しない。
- `MangaAdmitted` を同じロックで一度に取得する。通常表示・先読みの `maybe_start_final_ai` は enqueue 前に `snapshot_source().admitted()` で組を固定し、
  `FinalAiSelection` と `AiJob` から実行要求へそのまま渡す。本・実体化は `AdmissionSnapshot::capture` / `admit` の完了した組を使い、
  実体化の fingerprint に含めるのは従来どおりモデル側だけ。Remote は epoch より前に admit し、同じ組を選択・epoch・実行に使う。
  `RemoteAiNativeCacheKey` / `RemoteAiResultIdentity` の `manga_snapshot` にはモデル側だけを残す。
- `TrtModelSource` は組から構成し、`PreparedModel` の経路 lease から pool・LoadModel・Infer まで保持する。pool は同じ worker lock の中で source identity を検査して推論し、
  同じ種類の別要求がモデルの読み込みと推論の間にセッションを取り違えない。既存 5 種の表と build_trt_pack の必須の engine は変更しない。
  worker の protocol に版定数は無く、LoadModel に optional な 2 パスを加えた。MangaJaNai のパスの欠落・片方だけを拒否する。
- §1.950 取り込み: 起動待機・取消・準備前の経路決定を共通化し、worker の MangaJaNai も `ModelSessions` の最大 2 個を適用する (§4.2・§4.3)。
  Infer も source を運び、親 cache hit と worker の LRU 解放が同時に成立しても取り違えず読み直す。
- 倍率は §1.950 の `ModelKind::pipeline_scale` の表から決める。合成 fp16/f32 CPU fixture は入出力変換の検査として残し、
  実モデルとの倍率の一致は §1.950 の実モデルテスト (MangaJaNai は明示実行する ignored テスト) と分ける。
  main の DirectML セッションは local route または fallback で初めて読む。worker で失敗した最初のタイルも同じ受付時の ONNX で処理する。
  worker は本体と同じ `tile_input_tensor` / `tile_output_tensor` を使い、共有メモリは f32 のまま。
- 経路の入口の列挙 (§4.2):
  - 共通 final pipeline (`upscale_to_max_dim_with_progress`): 通常表示・先読み・本の書き出し・実体化・Remote が受付時の組を運ぶ。
  - `bench_ai`: worker の MangaJaNai は `--engine-dir` を必須とし、明示パスを検査する診断関数から source を作り、timings / capped timings の両入口へ渡す。
    legacy in-process は source を渡さず段 1 の直接セッションを使う。worker 用 MangaJaNai は main のモデルも先に読み込まない。
  - `upscale` 互換入口: `app.rs` の旧 AI upscale、`video/upscale/job.rs`、`compare_alpha_upscale.rs` は source を渡さない。
  - `upscale_with_progress` は denoise、`upscale_to_max_dim` は互換入口で source を渡さない。
    いずれも MangaJaNai が渡された場合は DirectML、組み込み 5 種は従来の経路。
  - `--tensorrt-build` と既存の CLI smoke の対象は広げない。パス無し MangaJaNai の拒否は残す。
- アドオンの取得入口は環境設定の同じ一覧だけ。補正パネルは一覧を開く案内だけとし、新しい同期 I/O を追加しない。
  同じ確認ダイアログの型付き対象で変換物の説明・大きさ・ライセンスを表示し、About に生成の事実を示す。
  プライバシーの任意コンポーネント取得の記述をモデルとエンジンに広げ、日本語・英語の両方を揃える。
- detached に及ぶのは共有 final AI の材料と既存のアドオンダイアログだけ。独自の predicate・viewport/focus 処理は変更しない。
  範囲と理由は [detached リワーク §11](detached-rework-plan.md#11-リワーク外からの変更記録) にも記録する。
- 未実施の検証: Rust の型・リンク・単体/回帰テスト、UI snapshot PNG、GPU/worker と実機確認。
  新しい snapshot は `mangajanai_trt_download_small_light` と `mangajanai_trt_preferences_dark`。PNG の作成・更新は設計担当が行う。
  release-checklist と Release 資産作成の道具は段 3 で扱う。

### 11.1 変更ファイル

| 範囲 | ファイル (リポジトリ相対) |
| --- | --- |
| アドオン | `src/addon.rs`、`src/mangajanai_addon.rs`、`src/mangajanai_addon/tests.rs`、`src/mangajanai_trt_addon.rs`、`src/mangajanai_trt_addon/tests.rs`、`src/lib.rs` |
| AI と worker | `src/ai/mod.rs`、`src/ai/runtime.rs`、`src/ai/trt_model_source.rs`、`src/ai/trt_worker_lifecycle.rs`、`src/ai/trt_worker_pool.rs`、`src/ai/trt_worker_proto.rs`、`src/ai/trt_worker_runtime.rs` |
| 推論と受付 | `src/ai/final_pipeline.rs`、`src/ai/upscale.rs`、`src/ai/upscale/mangajanai_cpu_tests.rs`、`src/ai/upscale_selection.rs`、`src/ai/upscale_selection/tests.rs`、`src/app.rs`、`src/app/diagnostic_checkpoint.rs`、`src/app/final_ai_status_tests.rs`、`src/books.rs`、`src/materializer.rs`、`src/remote_ipc/container.rs` |
| 診断 | `src/bin/bench_ai.rs` |
| UI | `src/ui_adjustment_panel.rs`、`src/ui_mangajanai.rs`、`src/ui_dialogs/about.rs`、`src/ui_dialogs/mangajanai_addon.rs`、`src/ui_dialogs/mangajanai_addon/tests.rs`、`src/ui_dialogs/preferences.rs`、`src/ui_dialogs/preferences/pages.rs`、`src/ui_dialogs/preferences/search_index.rs`、`src/ui_dialogs/trt_worker_notice.rs` |
| テストグループ | `.config/nextest.toml` (新しい snapshot 2 件の GPU グループ登録) |
| 内部文書 | 本書、`docs/mangajanai-925-plan.md`、`docs/tensorrt-worker-design.md`、`docs/preset-and-adjustment.md`、`docs/tensorrt-pack-distribution.md`、`docs/detached-rework-plan.md` |
| 公開文書 | `htdocs/mimageviewer/manual/adjustment.html`、`htdocs/mimageviewer/manual/settings.html`、`htdocs/mimageviewer/privacy.html` |
