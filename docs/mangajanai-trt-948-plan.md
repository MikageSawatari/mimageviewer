# §1.948 MangaJaNai (白黒漫画モデル) を TensorRT で動かす — 設計

状態: **設計案 R0 (2026-12-01、独立設計レビュー前)**。方式は利用者が選んだ案 (a)「事前に作ったエンジンを MangaJaNai 側のアドオンに入れて配る」。
収録予定は v5.11.0。起票は [next-release-backlog.md §1.948](next-release-backlog.md)。

- 前提として読む設計: [mangajanai-925-plan.md](mangajanai-925-plan.md) (アドオン `mangajanai-model-v1`、ライセンスの来歴、§2.4・§5.5)、
  [upscale-speed-926-plan.md](upscale-speed-926-plan.md) (TensorRT worker の内訳、段 3)、[tensorrt-worker-design.md](tensorrt-worker-design.md)、
  [tensorrt-pack-distribution.md](tensorrt-pack-distribution.md)、[licensing-tensorrt.md](licensing-tensorrt.md)。
- 本書の事実文の出どころは (a) コードの参照、(b) 既存の設計書・計測記録 (観測者つき)、(c)「未確認」の 3 つだけ。
  **実行時の挙動・速度について、エージェント自身の観測はまだ無い** (§7 の S0 で計測する)。

---

## 0. 要約

1. **エンジンは今の高速化パックと同じ作り方にする**: メイン PC (RTX 4090) で、ハードウェア互換 (AMPERE_PLUS、sm80 以上) ・FP16・
   builder opt level 3・タイル 256 で作る (`runtime.rs` の `register_tensorrt_eps` と同じ設定)。RTX 30 / 40 / 50 で動き、
   それ以外 (RTX 20 以前・AMD・Intel) は今と同じ DirectML。今のパックも sm80 以上だけに入る (`tensorrt_installer.rs` の `pick_engine_pack`)。
2. **エンジンは TensorRT パックの版 (v3: ORT 1.24.2 / TensorRT 10.16.1.11 / CUDA 12.9) に縛られる**。版は配布物の `model_id` に入れ、
   アプリが期待する値と一致しないエンジンは使わない (DirectML に戻る)。パックの版を上げるときは、エンジンも作り直して新しいタグで出す。
3. **配布は新しい別のアドオン** (タグ `mangajanai-trt-v1`、prerelease、`AddonKind::MangaJaNaiTrt`、保存先 `<data_dir>/addons/mangajanai-trt/`)。
   MangaJaNai 本体 (`mangajanai-model-v1`) は変えず、上書きしない。DirectML の利用者はエンジン (推定 約 1.1 GB) を取得しなくてよい。
4. **14 個すべてをエンジンにする (推奨、利用者の確認待ち)**。入力の形は高さの帯に関係なく `[1, 3, 256, 256]` の 1 種 (タイルの大きさ)。
5. **worker の通信は f32 のまま**。fp16 への変換は worker の中で行う。worker の `LoadModel` は、MangaJaNai だけ本体から
   検証済みのパス (ONNX とエンジンのフォルダ) を受け取る。
6. **TensorRT に回すかは、要求の受付時に取った MangaJaNai の snapshot だけで決める** (エンジンの導入状態を snapshot に入れる)。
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
  `%APPDATA%` に固定で展開するので、`-TargetDir` を足す)。作業フォルダは `G:\home\mimageviewer-mangajanai-assets\trt-build\`
  (`data\tensorrt\` に builder resource を含む全 DLL、約 6.7 GB)。NVIDIA と NuGet の公開配布から約 3.2 GB を取得する (今のスクリプトの取得元と同じ)。
- **ビルドは開発用の別 exe** (`src/bin/build_mangajanai_trt.rs`、`bench_ai` と同じく配布物に入らない) で行う。製品の exe
  (`--tensorrt-build`) は使わない。メイン PC で製品の exe を起動しない決まりがあるため (統括の指示)。中身:
  1. `--data-dir <隔離>`・`--onnx-dir <作者の ONNX 14 個>`・`--out <フォルダ>` を受け取る。
  2. TensorRT の EP の設定は本体と**同じ関数**を使う (`register_tensorrt_eps` の値を共有。別に書き写さない)。
  3. 14 種それぞれについて、セッションを作り `[1, 3, 256, 256]` の fp16 のゼロで 1 回推論し、エンジンを作り切る (今の `warmup_input_shape` と同じ考え方)。
  4. 1 モデルにつきエンジンがちょうど 1 つ (グラフが TensorRT で分割されていない) と `.profile` があること、ファイル名が 14 種で重ならないことを確かめる。
  5. 結果 (種類 → ファイル名・bytes・sha256、元の ONNX の sha256、各版) を JSON に書く。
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
  `mangajanai-trt-index.json`、`LICENSE`・`LICENSE-1.0.0` (作者の 2 つ、本体のアドオンと同じファイル)、`NOTICE` (§6)、
  NVIDIA の通知 (`NOTICE-NVIDIA.txt`、扱いは §6 と §9 Q1)。
- **名前と種類の対応表はコードに持つ** (本体のアドオンの `MODELS` と同じ)。ORT の付ける名前は版で決まるので、表は S0 の結果から作って
  コミットする。index のエンジンの名前の集合が表と一致しなければ検証で失敗にする。信頼の起点は今のアドオンと同じく index の bytes / sha256。
- 1 ファイルの上限・合計の上限は S0 の実測から決める (今の MangaJaNai は 64 MB / 512 MB で、エンジンは入らない)。GitHub の 1 ファイル 2 GiB には余裕がある見込み。

### 3.2 どのモデルをエンジンにするか

- **推奨: 14 個すべて** (2 倍・4 倍 × 7 高さ)。理由: 4 倍は 2 倍よりずっと遅く (作者のリリースノート)、TensorRT が最も効く場面になる。
  2 倍だけにすると「この倍率だけ速い」の表が増え、案内も分かれる。
- 代案: 2 倍の 7 個だけ (約 0.55 GB と推定)。倍率の自動は元の高さ 1080px 以上で 2 倍 ([mangajanai-925-plan.md](mangajanai-925-plan.md) §6.2) なので、
  作者が想定する 1200〜2048px の原稿は 2 倍だけで足りる。**大きさの判断は利用者に確かめる** (§9 Q2、S0 の実測を添える)。
- 帯ごとの入力の形: 全部 `[1, 3, 256, 256]` (fp16)。帯はモデル (重み) を選ぶだけで、TensorRT へ渡す形はタイルの大きさで決まる
  (`upscale.rs` の `model_tile_size` で TensorRT は 256、端はゼロ詰め)。出力は 2 倍が `[1, 3, 512, 512]`、4 倍が `[1, 3, 1024, 1024]`。
- タイルを 256 以外にするかは S0 で 256 と 512 を測って決める (今の他のモデルは 256 が最速だった、`model_tile_size` のコメント)。
  変えるなら `model_tile_size` に MangaJaNai の TensorRT の行を足し、エンジンもその形で作る。

---

## 4. アプリの中の経路

### 4.1 エンジンが使われる条件 (1 か所で判定)

要求の受付時に取る MangaJaNai の snapshot に、エンジンの状態を入れる (`InstalledModels` に `trt_engines: Option<...>` のような形。形は実装担当が決めてよい)。
**MangaJaNai の具体モデル k を worker に回すのは、次の全部が成り立つときだけ**:

1. snapshot が Installed (本体の 14 個が揃っている)。
2. snapshot のエンジンの状態が「使える」(エンジンの index の `model_id` が期待値と一致し、ファイルが揃い、削除予約が無い)。
3. TensorRT のパックが Valid で、TensorRT の worker が Attached (今の `route_or_begin` の判定と同じ)。

どれかが欠ければ今と同じ DirectML。判定の入力は snapshot と lifecycle の状態だけにする。**グローバルな登録表や「失敗したら次回から外す」状態は作らない**。

- `TRT_WORKER_MODEL_KINDS` (パックに入るモデルの正本、`build_trt_pack` が必須のエンジンをここから取る) には**足さない**。MangaJaNai 用の別の判定を置く。
- `route_generation(kind)` も同じ判定に揃える。リモートの結果の鍵が使っている (`remote_ipc/container.rs` の `trt_route_generation(kind).digest_bytes()`)。
  ここに snapshot が届かない場合の扱いは実装担当が経路を調べて決め、本書に記録する。
- 実装担当は着手前に `model_uses_trt_worker`・`TRT_WORKER_MODEL_KINDS`・`is_mangajanai`・`trt_route_or_begin`・`trt_route_generation`・
  `register_eps` の呼び出し元を grep で列挙し、漏れを確かめる。

### 4.2 worker

- `LoadModel` に MangaJaNai 用の形を足す: 種類・ONNX のパス・エンジンのフォルダ (snapshot の検証済みの値)。worker は MangaJaNai のとき
  `ModelManager` を使わない。それ以外の種類の `LoadModel` は今のまま。今の明示の拒否 (`handle_load_model`) は「パスの無い MangaJaNai の LoadModel」の拒否に変える。
- worker での EP の設定は今と同じ値で、**キャッシュのフォルダだけ** MangaJaNai のエンジンのフォルダにする。ORT がエンジンを作り直そうとした場合
  (版・形が合わない) は builder resource が無いので失敗する見込みで、そのタイルは今の仕組みで DirectML に落ちる (`upscale.rs` の
  `trt_fallback_dml`)。この場合の追加の対処はしない (§8)。
- **通信は f32 のまま** (共有メモリの byte 数の検査も今のまま)。worker の中で、セッションの入力の要素型 (`with_typed_session` が渡す) が fp16 なら
  f32 → f16、出力を f16 → f32 にする。本体側の DirectML 経路の変換 (`tile_input_tensor` / `tile_output_tensor`) と同じ関数を使う。
- `--tensorrt-build` の拒否は残す (製品の exe ではエンジンを作らない。作るのは §2.3 の開発用 exe)。

### 4.3 倍率の検出・本体側のセッション

- 今は倍率の検出を本体の DirectML のセッションで行う (`detect_scale_factor` のコメント「Scale detection always uses the local session」)。
  worker に回す MangaJaNai でも本体に DirectML のセッションを読み込むかを実装担当が確かめる。読み込むなら、その時間と VRAM を計測 (§7) に含める。
  MangaJaNai は倍率が種類で決まっている (2 倍 / 4 倍) ので、検出を省けるなら省く (結果は今の検出と同じ値になることをテストで固定する)。

### 4.4 結果の鍵

- 結果の鍵 (`hash_adjust_color_ai_params`) にはエンジンの状態を**入れない**。DirectML と TensorRT の出力の差は FP16 の丸め程度
  (`runtime.rs` の `TRT_FP16` のコメントの記録) で、今の他のモデルもバックエンドを鍵に入れていない。エンジンを入れた直後も、表示済みの
  DirectML の結果をそのまま使う。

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
  結果を 1 つの snapshot にまとめる (エンジンだけの別の snapshot を作らない)。
- 自動では取得しない。取得の完了でエンジンを自動に有効化するのは条件 (§4.1) が揃うからで、別の操作は要らない。
- リモート (mIV Remote) からは取得させない (本体の MangaJaNai と同じ)。
- 公開文書: マニュアルの AI アップスケールの頁に「TensorRT を使っているときは、白黒漫画モデル用のエンジンを追加できる」を足す。版固有・実装用語は書かない。
  プライバシーの「ネットワーク通信」は「追加のモデルを GitHub Releases から取得する」という今の書き方に入るかを確かめる。

---

## 6. ライセンスと表示

- エンジンは作者の ONNX を TensorRT で変換したもので、**mIV が作った変換物を再配布する**ことになる。[mangajanai-925-plan.md](mangajanai-925-plan.md) §2.4 は
  「入力形の固定・グラフの書き換えなどをファイルとして配るなら、NOTICE に変更内容を書き、利用者に諮る」と決めている。ここがその場面にあたる。
- 非営利の照合 (無料・費用の経路なし・Store も無料・広告なし) は §1.925 と同じ ([mangajanai-925-plan.md](mangajanai-925-plan.md) §2.3)。エンジンも本体の配布物・Store の配布物・
  高速化パックに入れない。
- NOTICE の案 (英語、利用者の判断 §9 Q1 の後に確定):

```text
MangaJaNai V1 TensorRT engines (for mImageViewer's TensorRT acceleration pack v3)
Source models: MangaJaNai V1 ONNX fp16 by the-database
  https://github.com/the-database/MangaJaNai (release 1.0.0,
  MangaJaNai_V1_ONNX_fp16.7z, sha256 2c3809d7...ba27ab)
Modification: mImageViewer converted each ONNX file into a TensorRT engine
  (TensorRT 10.16.1.11, ONNX Runtime 1.24.2, FP16, hardware-compatible mode
  for compute capability 8.0 and later, input 1x3x256x256). The network
  weights were not retrained or otherwise changed; numerical precision of the
  computation may differ from the original files. SHA-256 values of the source
  files and the engines are listed in mangajanai-trt-index.json.
License history of the source models (the author's repository):
  (same as the MangaJaNai model pack NOTICE)
Provided "as is", without warranties.
```

- 未決 (§9 Q1): (1) 変換を「技術的な変更」(CC 2(a)(4)、翻案物ではない) と扱うか、翻案物として mIV の寄与に付けるライセンスを決めるか。
  (2) 今のパックの NVIDIA の通知はエンジンについて「mImageViewer での利用に限る」「リバースエンジニアリングの禁止」を書いている。CC BY-NC 2(a)(5)(B)
  (受け手に追加の制限を課さない) と BY-NC-SA 3(b)(3) (翻案物に追加の条件を課さない) との関係。**本書は決めない。**

---

## 7. 段の分け方と計測

### 7.1 段 1 (実装: Codex) — 道具だけ。製品の挙動は変えない

- `setup-tensorrt-pack.ps1` に `-TargetDir` (省略時は今と同じ `%APPDATA%`)。ASCII のみ。
- 開発用 exe `build_mangajanai_trt` (§2.3)。`bench_ai --legacy-direct-trt` で MangaJaNai をプロセス内の TensorRT で動かせるようにする
  (今は `register_eps` で DirectML に落ちる)。製品の経路 (`register_eps` の本体側・worker・`--tensorrt-build`) は変えない。
- テスト: 道具の引数の検査、エンジンの数・名前の重なりの検査 (偽のフォルダで)。

### 7.2 S0 (エージェントがメイン PC で行う。製品の exe は起動しない)

隔離フォルダ (`G:\home\mimageviewer-mangajanai-assets\trt-build\`) で:

1. 全 DLL を展開し、`build_mangajanai_trt` で 14 種のエンジンを作る。作成時間・エンジンの bytes・グラフの分割の有無を記録する。
2. **builder resource の無い環境で作り直されないこと**: 別の隔離フォルダに、パック v3 の配布 17 個だけ (`licensing-tensorrt.md` の REQUIRED) を置き、
   ONNX を**別のフォルダ**に置いて (ファイル名は同じ) `bench_ai --legacy-direct-trt` で読み込み、キャッシュが使われる (新しいファイルができない・
   読み込みが数秒以内) ことを確かめる。
3. 速度 (`bench_ai`、warmup 1・runs 3、同じ PC・同じ入力): DirectML と TensorRT (プロセス内)、入力の高さ 1200px と 2048px、2 倍と 4 倍、
   入力は §1.925 の比較で使った利用者の白黒ページ (高さを縮小したもの)。タイル 256 と 512。VRAM (可能なら `nvidia-smi` の値)。
4. 出力の差 (DirectML と TensorRT の画素の差の最大・平均)。

**関門**: S0 の結果 (速度の比、エンジンの合計の大きさ) を統括へ報告し、§9 Q2 の判断を得てから段 2 に進む。速くならない
(例: 1.3 倍未満) なら止めて報告する。

### 7.3 worker 経由の計測

- worker 経由 (`bench_ai --backend tensorrt`) は `mimageviewer-core.exe` を worker として起動する。メイン PC での製品の exe の起動にあたるので、
  **統括の可否を待つ** (隔離した `--data-dir`、画面なし)。不可ならサブ PC2 (RTX 3080 Laptop) で同じキットを流してもらう
  ([upscale-speed-926-bench.md](upscale-speed-926-bench.md) と同じ形)。worker の通信の上乗せは §1.926 の記録で 1 タイル約 7 ms。

### 7.4 段 2 (実装: Codex) — アプリ

§3〜§5 の全部: `AddonKind::MangaJaNaiTrt`、index の検証と対応表、snapshot への統合、§4.1 の判定、worker の `LoadModel` と fp16 の変換、
削除の連動、アドオン一覧・補正パネルの案内・取得の画面、文書 (本書・[mangajanai-925-plan.md](mangajanai-925-plan.md) §5.5・
[tensorrt-worker-design.md](tensorrt-worker-design.md)・[preset-and-adjustment.md](preset-and-adjustment.md)・マニュアル・
[release-checklist.md](release-checklist.md) の追加モデルの公開の節・[tensorrt-pack-distribution.md](tensorrt-pack-distribution.md) の版上げの項目)。

### 7.5 段 3 — 公開の準備

`build_mangajanai_trt_addon.py` とその単体テスト、release-checklist の手順。Release の作成は利用者の了承を得て公開担当 (統括) が行う。

---

## 8. 状態の組み合わせを減らす検討・まれな失敗の割り切り

| 手 | 採否 | 理由 |
| --- | --- | --- |
| エンジンを事前に作って配る (利用者の PC で作らない) | **採用** (利用者決定) | 作成中の待ち・作成中の表示・作成中は DirectML か、の組み合わせが無くなる |
| GPU 世代ごとに作らず AMPERE_PLUS の 1 組 | **採用** | 世代 × 版の組み合わせを作らない。費用は 5〜9% の速度 |
| 版を `model_id` に入れ、合わなければ使わない | **採用** | 版の比較・移行の処理を作らない。index の検証 1 か所 |
| 本体のアドオンと別のアドオンにする | **採用** | DirectML の利用者の取得を増やさない。代わりに「本体だけ」「両方」の 2 状態が増えるが、使うかの判定は §4.1 の 1 か所 |
| 本体の削除でエンジンにも削除の印 | **採用** | 「エンジンだけ残る」を作らない |
| 2 倍だけをエンジンにする | **不採用 (推奨)** | 倍率ごとに速さが変わる表が増える。大きさは利用者に確かめる |
| エンジンの状態を snapshot に入れ、受付時に 1 回だけ読む | **採用** | 要求の途中で経路が変わらない。取得・削除の後の失効処理が要らない |
| エンジンの状態を結果の鍵に入れない | **採用** | バックエンドの差は丸め程度。context ごとの失効を作らない |
| worker での失敗を覚えて次回から外す | **作らない** | 状態が増える。失敗は今の仕組みでそのタイルから DirectML に落ちる。版の検査で通常は起きない |
| エンジンの取得をモーダルにする | **不採用** | 取得中は「未導入」で、完了の 1 点で変わる (本体と同じ) |
| エンジンの導入後に再起動を求める | **不採用** | §4.1 の判定が snapshot で閉じているので要らない |

まれな失敗は割り切り (ログ + 通知 [+ もう一度追加])。取得の失敗・sha256 の不一致・ディスクフルは今のアドオンと同じ。ORT がエンジンを作り直そうとして
失敗する場合 (版・形の不一致、ドライバーが古いなど) は、そのタイルから DirectML に落ちる今の仕組みとログだけにする。

---

## 9. 利用者・統括に確かめること

| # | 内容 | 推奨 | 相手 |
| --- | --- | --- | --- |
| Q1 | エンジン (変換物) の再配布の表示: (1) 変換を「技術的な変更」として NOTICE に変更内容を書く扱いでよいか。翻案物として扱い mIV の寄与にライセンス (例: CC BY-NC-SA 4.0) を付けるか。(2) NVIDIA の通知の「mImageViewer での利用に限る」等をこのアドオンにも付けるか (CC の「追加の制限を課さない」との関係) | (1) 技術的な変更として変更内容を表示する。(2) 判断材料を示して利用者に決めてもらう (推奨は付けない形を NVIDIA の条件と照らして検討、だが本書は決めない) | 利用者 (統括経由) |
| Q2 | パックの大きさ: 14 個すべて (推定 約 1.1 GB) か 2 倍の 7 個 (約 0.55 GB) か | 14 個 (S0 の実測を添えて確認) | 利用者 (統括経由) |
| Q3 | worker 経由の計測で、メイン PC で `mimageviewer-core.exe` を画面なしの worker として隔離 data dir で起動してよいか | 不可ならサブ PC2 | 統括 |
| Q4 | S0 のための NVIDIA / NuGet の公開配布の取得 (約 3.2 GB、G: に置く) | 実施する | 統括 (報告のみ) |

---

## 10. 独立レビューの記録

(未実施)
