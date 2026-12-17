# §1.1122 標準のモデルをすべて TensorRT で動かす — 設計

状態: **設計の初版 (R0)。独立設計レビュー前。** 起票は [next-release-backlog.md §1.1122](next-release-backlog.md)。収録予定は v6.4。

- 前提として読む設計: [tensorrt-pack-distribution.md](tensorrt-pack-distribution.md)、[licensing-tensorrt.md](licensing-tensorrt.md)、
  [mangajanai-trt-948-plan.md](mangajanai-trt-948-plan.md) (エンジンの作り方・S0 の成立条件・配布の検証の手本)、
  [native-dependencies.md](native-dependencies.md)、[archive/ai/tensorrt-batching-feasibility.md](archive/ai/tensorrt-batching-feasibility.md) (高速汎用を外した経緯)。
- 本書の事実文の出どころは (a) コードの参照、(b) 観測者つきの計測・記録、(c)「未確認」の 3 つだけ。
  エージェントは製品の exe を起動していない。計測は開発用の `bench_ai.exe` (`--features dev-tools`) を隔離フォルダで動かしたもの。
- **配り方の前提 (利用者の方針、2026-12-17、統括経由)**: 「2 つのパックに分けず、前のパックの更新版として、全標準アップスケールモデルが入った
  TensorRT パックを出す」。2 つのエンジンだけを別に配る案は採らない。MangaJaNai の TensorRT エンジンはライセンスの都合で別のアドオン
  (`mangajanai-trt-v1`) のままにし、このパックに混ぜない。

---

## 0. 要約

1. 対象は `trt_worker: false` の標準のモデル 2 つ: 「高速汎用」(`realesr_general_v3`、4 倍、DirectML / TensorRT のタイル 512) と
   「写真 (2 倍)」(`nomosuni_2x`、§1.1072、v6.3 で追加、TensorRT のタイル 256)。どちらも今は TensorRT を選んでいても本体の DirectML で動く
   (`runtime.rs` の `create_session` はメインプロセスが常に DirectML、`trt_model_source.rs` の `for_route` が worker の対象外とする)。
2. エンジンは今のパックと同じ作り方 (AMPERE_PLUS のハードウェア互換・FP16・builder opt level 3・本体と同じ EP の設定)。**S0 は通過** (§1):
   配布の 17 DLL だけで読み込め、全ノードが TensorRT、同じタイルでの DirectML との差は最大 5 (0〜255)。エンジンが無いときは約 3 秒で失敗し、何も書かない。
   速さはまだ測っていない (§6.2)。
3. **配り方: パックの版 (`EXPECTED_TRT_PACK_VERSION = 3`) は上げない。ランタイムの DLL 17 個は変えず、エンジンの zip だけを 7 モデル入りに改めた
   新しいタグ (例 `trt-pack-v3-r2`) を出す**。既存の 5 個のエンジンは公開済みの zip の中身をバイト単位でそのまま入れる。
   v6.4 の取得先をこのタグに変える。公開済みの `trt-pack-v3` は残し、変えない (v6.3 の取得先)。
4. v6.3 で今のパックを入れている人は、v6.4 に上げても**何もしなくてよい** (5 モデルは今までどおり TensorRT、2 つは今までどおり DirectML)。
   環境設定の TensorRT の欄に「パックの更新 (約 156 MB)」の案内とボタンを出す。押すと既存の取得の画面で更新する。DLL は手元のものと
   SHA-256 が一致するので取得を省き、実際に取るのはエンジンの zip だけ (§3)。
5. **worker に回すかは「その種類のエンジンのファイルがあるか」で決める** (固定のファイル名の表をコードに持つ。7 種で 1 つの述語)。
   エンジンが無ければ worker を起動せず DirectML (今の v6.3 と同じ動き)。エンジンが無いのに worker で作り直しを試みて失敗する経路を作らない。
6. 大きさ: エンジンの zip が 約 110 MB → 約 156 MB、パック全体が 約 2.16 GB → 約 2.21 GB (§4)。ライセンス: §5 (**利用者の判断が要る**)。GPU で行うことと時間: §6。

---

## 1. 変換と推論の確認 (S0)

### 1.1 方法

- 隔離フォルダ `G:\home\mimageviewer-trt1122-assets\` (エージェントのツールから作成。`%APPDATA%\mimageviewer` は読み取りだけ):
  - `data-full\` = builder resource を含む全 40 DLL (§1.948 の `data-full\tensorrt` の複製)。エンジンを作る。
  - `data-runtime\` = 配布の 17 DLL + `INSTALL_OK` だけ (§1.948 の `data-runtime\tensorrt` の複製)。エンジンは `data-full` で作ったものの複製。
  - `data-dml\` = DirectML 用。
  - 3 つとも、モデルは利用者の手元の高画質の追加モデル (`addons\hq-models\packs\hq-model-v1`、カタログの SHA-256 と同じもの) と
    `realesr_general_x4v3.onnx` の複製。ONNX は `data-full` と `data-runtime` で別のフォルダ (同じファイル名) に置く。
- 入力 (公開されている 360 度の写真のサンプルを切り出したもの 2 枚・イラスト 1 枚・小さい写真 1 枚。設計担当が中身を見て選んだ):
  `photo_alma_1920x1080` / `photo_psv_1280x720` / `illust_960x600` / `photo_small_300x200` (タイルより小さい)。
- 道具: `bench_ai --backend tensorrt --legacy-direct-trt` (プロセス内の TensorRT、worker なし) と `bench_ai --backend directml`。
  GPU の処理は `run-heavy.ps1 -Gpu -Priority next` 経由 (GPU の使用率の関門 60%、利用者の普段のアプリと GPU を共有した状態)。
- **速さは測っていない**。共有した GPU の下の時間は設計書の数値に使わない (利用者の方針 2026-12-17、統括経由)。速さは §6.2 で、
  空いたメイン PC かサブ PC2 で測る。
- 成立条件 (§1.948 §4.3 の 1〜4 と同じ): (1) 配布の 17 DLL だけでエンジンがデシリアライズされる、(2) 全ノードが TensorRT の EP、
  (3) 推論の前後でエンジンのフォルダが変わらない、(4) エンジンが無いときは短時間で失敗を返し、フォルダに何も書かない。

### 1.2 結果 (2026-12-17、メイン PC RTX 4090、実行と集計: ClaudeCode。製品の exe は起動していない)

1. **作成**: 2 つとも作成できた。どちらもエンジン 1 つ (グラフの分割なし、`All nodes placed on [TensorrtExecutionProvider]. Number of nodes: 1`) と
   42 bytes の `.profile` (形が動的なモデル)。profile の形は高速汎用が 512、写真 (2 倍) が 256 (ORT の詳細ログの `SerializeProfileV2`)。
   作成から 1 回の推論までの時間は 68 秒・83 秒 (共有の GPU の下の目安)。

   | モデル | エンジン | bytes | sha256 |
   | --- | --- | ---: | --- |
   | `realesr_general_v3` | `TensorrtExecutionProvider_TRTKernel_graph_main_graph_17743400742132924805_0_0_fp16_sm80+.engine` | 4,015,052 | `7f13a673…` |
   | 〃 | `…_17743400742132924805_0_0_fp16_sm80+.profile` | 42 | `a8b7197d…` |
   | `nomosuni_2x` | `TensorrtExecutionProvider_TRTKernel_graph_main_graph_4512576452533796509_0_0_fp16_sm80+.engine` | 80,667,180 | `b73e0f4d…` |
   | 〃 | `…_4512576452533796509_0_0_fp16_sm80+.profile` | 42 | `d1cfb669…` |

   これは S0 の候補。配布するエンジンは段 3 で、段 1 の道具が空のフォルダに作り直したものにする (名前は同じになる見込み。bytes は作り直しで
   変わり得るので、表には名前だけを固定する、§2.2)。
2. **配布の 17 DLL だけの環境** (`data-runtime`、ONNX は作成時と別のフォルダ):
   1. 2 つのエンジンと profile が `[TensorRT EP] DeSerialized <data-runtime>\tensorrt-engines\<kind>\…` でデシリアライズされた。満たす。
   2. 2 つとも全ノードが TensorRT の EP。満たす。
   3. 4 枚の推論の前後で、エンジンのフォルダの 4 ファイルの sha256 と一覧が同じ。満たす。
   4. エンジンを外すと、空のフォルダで高速汎用 約 2.7 秒・写真 (2 倍) 約 3.0 秒で
      `Unable to load library: nvinfer_builder_resource_sm89_10.dll` → `TensorRT EP failed to create engine from network` の失敗を返した。
      フォルダは作られる (`register_tensorrt_eps` の `create_dir_all`) が空のまま。満たす (作り直しには成功しない)。
3. **タイルより小さい画像** (300×200): 2 つとも通った (端のゼロ詰めで形は profile のまま)。
4. **出力の差** (0〜255、画素ごとの RGB の差。DirectML は本体と同じ DirectML の経路):

   | モデル | 比べたもの | 平均 | 最大 | 差 > 8 の画素 |
   | --- | --- | ---: | ---: | ---: |
   | 高速汎用 | TensorRT 512 と DirectML 512 (どちらも今の既定) | 0.074〜0.089 | 2〜5 | 0% |
   | 写真 (2 倍) | TensorRT 256 と DirectML 256 | 0.229〜0.268 | 2〜5 | 0% |
   | 写真 (2 倍) | TensorRT 256 と DirectML 192 (どちらも今の既定) | 0.346〜1.155 | 14〜51 | 0.001〜0.605% |

   TensorRT (FP16) そのものの差はとても小さい。写真 (2 倍) の既定どうしの差は、タイルの大きさが違うため (継ぎ目の位置と端の扱いが変わる)。
   今の 5 つのモデルも DirectML 192 / TensorRT 256 で同じ性質を持つ。差の最も大きい所 (草地、差 37) の拡大の切り出しを設計担当が見た範囲では
   見分けがつかなかった (`G:\home\mimageviewer-trt1122-assets\s0\crops\`)。**タイルは今のカタログの値のまま変えない**。

**関門 S0: 通過** (成立条件 1〜4 を満たし、出力の差は丸め程度)。速さの関門は §6.2。

---

## 2. アプリの中の経路

### 2.1 カタログ

- `model_catalog.rs` の 2 つを `trt_worker: true` にする。`TRT_WORKER_MODELS` は 5 → 7。`TRT_WORKER_MODEL_KINDS` (パックに入るモデルの正本、
  `build_trt_pack` が必須のエンジンをここから取る) も 7 になる。
- タイルは今の値 (高速汎用 512 / 512 / 512、写真 (2 倍) 192 / 256 / 192) のまま (§1.2 の 4)。エンジンの profile はこの TensorRT の値で作る。

### 2.2 経路の述語 (エンジンのファイルの有無)

- 今: 組み込みのモデルは `TrtModelSource::for_route` が `model_uses_trt_worker(kind)` (カタログのフラグ) だけで worker の対象にする。パックが Valid なら
  エンジンがあるという前提で、エンジンの有無は見ていない (コード)。
- v6.4 で 2 つを対象に加えると、v6.3 のパック (5 個のエンジン) のまま v6.4 に上げた人では、2 つのエンジンが無いまま worker に回る。
  §1.948 の S0 では、エンジンが無いと `nvinfer_builder_resource_*` が無いため作成に失敗して約 2.5 秒で終わった (MangaJaNai での観測、ClaudeCode)。
  その後はタイルごとの DirectML への切り替え (T51) と通知になり、**要求のたびに失敗の時間と通知が出る**。これは v6.3 より悪い。
- **決定案: 組み込みの 7 種それぞれについて、エンジン (と、形が動的なモデルは `.profile`) の固定のファイル名をコードの表に持つ。
  worker の対象にするのは「カタログが `trt_worker` で、かつ `tensorrt-engines/<kind>/` に表のファイルがある」ときだけ**。
  - 表の名前は ORT がモデルのファイル名・グラフ・ORT / TensorRT / CUDA の版から決める (§1.948 §1)。既存の 5 個は公開済みの zip の名前、
    新しい 2 個は S0 で作った名前。`build_trt_pack` は zip に入れる名前が表と一致しなければ失敗にする (MangaJaNai の `ENGINES` の表と同じ考え方)。
  - 5 種にも同じ述語を当てる (述語を 1 つにする)。5 種で動きが変わるのは、利用者がエンジンのフォルダを消した場合だけ
    (今: worker で失敗してからタイルごとに DirectML。v6.4: 最初から DirectML)。
  - 判定はファイルの有無 (stat) だけで、ハッシュは見ない (信頼の起点は取得時の SHA-256 の検証、今と同じ)。
  - **どのスレッドで判定するか**: `for_route` は `request_route` (AI の要求のスレッド) と `route_generation` から呼ばれる。実装担当は
    `route_generation` の呼び出し元を列挙し、UI スレッドから同期で届かないことを確かめる。届くなら、判定の結果を lifecycle の起動時
    (`run_attempt` の `pack_status` と同じ箇所、または AI の要求のスレッドで最初に 1 回) に取って持つ形にし、UI スレッドで stat しない。
  - 判定の結果を「失敗したら次回から外す」状態として持たない。グローバルな登録表も作らない (§1.948 §4.2 と同じ)。
- ほかの分岐は変えない: MangaJaNai はアドオンの snapshot から source を作る今の経路のまま (`TrtModelSource::MangaJaNai`)。
  利用者が追加したモデル (DirectML / CPU のみ) は対象外のまま。

### 2.3 worker と本体

- worker の `LoadModel` は今の組み込みの経路 (`TrtModelSource::Builtin`、`ModelManager::model_path`) をそのまま使う。
  写真 (2 倍) は高画質の追加モデル (`HqPackExtra`、取得したパックの場合だけ解決される) の ONNX を読む。高画質の追加モデルが無ければ
  モデル自体を選べない (今と同じ)。エンジンだけあってモデルが無い組み合わせは、worker でモデルの解決に失敗する前に、本体の選択の段で起きない。
  実装担当はこの前提を確かめる。
- 入出力は f32 のまま (2 つのモデルの入出力は Fp32、カタログ)。worker のプロトコルは変えない。
- `--tensorrt-build` (製品の exe) の `supports_model` はカタログの `trt_worker` を見るので、自動で 2 つも作れるようになる
  (パックの作り直し・DLL の trim の再検証の手順で使う)。メイン PC ではこの経路は使わず、開発用の exe で作る (§6)。

### 2.4 UI・公開文書

- `pages.rs` の「※「高速汎用」と 2 倍の写真モデルは TensorRT を選択しても DirectML で動作します。」は、パックのエンジンの有無で出し分ける
  (更新前: 「パックを更新すると TensorRT で動きます」、更新後: 出さない)。
- `tensorrt-pack-distribution.md` の「`realesr_general_v3` を含めない理由」の節と `--tensorrt-build` のループ、`tensorrt_pack.rs` の v3 の説明、
  `build_trt_pack.rs` の除外のコメントと `DYNAMIC_SHAPE_MODELS` / `FIXED_SHAPE_MODELS` を改める。
- マニュアル (`settings.html` の AI バックエンド)・製品ページに版固有の説明は書かない。大きさの表記 (「約 1.97 GB」等、`pages.rs` と取得の画面)
  は §4 の実測で直す。更新履歴の文案は統括へ渡す。

---

## 3. 配り方

### 3.1 版をどこで上げるか

| 案 | 内容 | v6.3 のパックの人 | 判断 |
| --- | --- | --- | --- |
| A. `EXPECTED_TRT_PACK_VERSION` を 4 にする | パック全体の版を上げる | v6.4 に上げた時点で `Stale` になり、**5 モデルも含めて TensorRT が止まり DirectML になる**。取り直すまで遅くなる | 採らない (通常の使い方の退行) |
| **B. 版は 3 のまま、エンジンの zip だけ改める (推奨)** | DLL・ORT / TensorRT / CUDA の版は同じ。新しいタグにエンジン 7 個入りの zip と新しい manifest | 何もしなくても今までどおり。更新すると 2 つも TensorRT | 採る |
| C. 2 つのエンジンだけ別に配る | 別アドオンなど | | 利用者の方針で採らない |

- 案 B が成り立つ条件: エンジンはパックの ORT / TensorRT / CUDA の版に縛られる (§1.948 §2.2) が、DLL を変えないので版は同じ。S0 で、
  配布の 17 DLL の環境で新しい 2 つのエンジンがデシリアライズされることを確かめる (§1)。
- 新しいタグ: `trt-pack-v3-r2` (仮。prerelease、latest にしない、`trt-pack-v3` と同じ形)。資産は `trt-pack-v3` の 21 個と同じ名前で、
  DLL 17 個・`LICENSE-onnxruntime.txt` は**同じバイト列**、`engines-ampere_plus.zip` と `manifest.json` と NOTICE (§5) だけが変わる。
  公開済みの資産は上書きしない (`trt-pack-v3` はそのまま)。
- アプリ: `DEFAULT_PACK_BASE_URL` を新しいタグにする。`INSTALL_OK` の形は変えない (`version: 3`)。v6.4 の判定は §2.2 のファイルの有無だけなので、
  `INSTALL_OK` に新しい項目は要らない。

### 3.2 v6.3 で今のパックを入れている人が v6.4 で何をするか

- **何もしなければ**: パックは `Valid` のまま。5 モデルは今までどおり TensorRT、2 つはエンジンが無いので DirectML (v6.3 と同じ)。
  worker を 2 つのために起動することもない (§2.2)。
- **案内**: 環境設定の AI の TensorRT の欄に「パックの更新があります。更新すると「高速汎用」と「写真 (2 倍)」も TensorRT で動きます (約 156 MB)」と
  「パックを更新」のボタンを出す (条件: パックが Valid で、7 種のどれかのエンジンが無い)。**自動では取得しない**。起動時の通知やトーストは出さない
  (案。出すなら一度だけの表示の記録が増える。§7 Q2)。
- **更新の操作**: ボタンで今の取得の画面 (`trt_install.rs`) を開く。中身は新規の取得と同じ処理 (`tensorrt_installer.rs`):
  1. manifest を新しいタグから取る。
  2. 各ファイルは既存の SHA-256 が一致すれば取得を省く (`download_and_verify` の (1)、コード)。DLL 17 個 (約 2.05 GB) は一致するので、
     **実際に取るのはエンジンの zip だけ** (§4)。手元の DLL のハッシュの計算に時間がかかる (約 2 GB を読む。未計測)。
  3. zip を展開し (`extract_engine_zip`)、`INSTALL_OK` を書き直す。
- **更新中・更新後の worker**: 新規の取得は今も「完了後の TensorRT の有効化は再起動」の作り (`preferences.rs` の取得の要求のコメント)。
  更新は**削除と同じ手順で worker を止めてから**始め (`uninstall_trt_pack_now` の lifecycle の retire と同じ待ち。ファイルは消さない)、
  取得の画面を閉じた後は**再起動するまで DirectML** とする。理由: 取得は最初に `INSTALL_OK` を消し、エンジンのファイルを置き換える
  (`extract_engine_zip` は既存のファイルを消して rename する)。worker が動いたまま置き換えると、使用中のファイルの削除の失敗・
  `INSTALL_OK` の無い間の起動の失敗などの組み合わせが出る。止めてから行い、再起動で反映すれば、この組み合わせを扱わなくてよい
  (CLAUDE.md の「状態の組み合わせを減らす」)。費用は、更新の操作から再起動までの間 AI が DirectML になることだけ。
- 更新に失敗したとき (まれな失敗): 今の取得と同じく `INSTALL_OK` が無い状態で終わり、パックは `Missing` になる。取得の画面のエラーと、
  もう一度取得すれば続きから再開する今の仕組みで閉じる (既定の割り切り)。

### 3.3 v6.3 のアプリが新しいパックに触れたとき

- v6.3 の取得先は `trt-pack-v3` に固定 (`DEFAULT_PACK_BASE_URL`、リリースビルドは環境変数の上書きを無視する)。v6.3 が新しいタグを取ることは無い。
- v6.4 で更新したパックのまま v6.3 に戻した場合: `INSTALL_OK` は `version: 3` で v6.3 も `Valid`。v6.3 は 2 つを worker に回さない
  (カタログが false) ので、増えた 2 つのフォルダは使われないだけ。5 個のエンジンは同じバイト列。v6.3 の削除はフォルダごと消す (今と同じ)。
  壊れる経路は無い (コードから。実機では未確認)。
- 新しい manifest の形は `trt-pack-v3` と同じ (`manifest_format: 3`、`engines` の 1 項目)。v6.3 のパーサが仮に読んでも受理する形にする。

---

## 4. 大きさ

- 今の `engines-ampere_plus.zip` は 109,933,471 bytes (中身 9 ファイル 235,575,636 bytes、公開済みの資産と手元の `dist\trt-pack-v3` で一致、
  `gh release view` による)。パック全体はおよそ 2.16 GB (tensorrt-pack-distribution.md)。
- 増える分 (S0 の候補のエンジン): 中身 84,682,316 bytes (高速汎用 4.0 MB、写真 (2 倍) 80.7 MB)。公開済みの zip の 9 ファイルとこの 4 ファイルを
  Deflate の level 3 で試しにまとめると **155,947,651 bytes** (今の zip より +46,014,180 bytes、約 +44 MiB。中身は 320,257,952 bytes)。
  圧縮は Python の zipfile による試算で、`build_trt_pack` (Rust の zip crate、level 3) の値とは少し違い得る。
- パック全体: 約 2.16 GB → 約 2.21 GB (+2%)。新規に取る人の増え方はこれだけ。
- v6.3 のパックの人の更新で取るのは**新しい zip 全体 約 156 MB** (5 個の分を含む)。DLL は取らない (§3.2)。差分だけの zip にすると
  「パックの更新版」の形が 2 つの zip に分かれるので、採らない。
- 展開後のエンジンのフォルダ: 235.6 MB → 320.3 MB。パックのフォルダに残る zip も 110 MB → 156 MB (今の作りでは展開後も zip を残す。コード)。
- v6.3 のパックの人の更新で取るのは新しい zip 全体 (5 個の分も含む)。差分だけの zip にすると「パックの更新版」の形が 2 つの zip に分かれるので、採らない。

---

## 5. ライセンス (利用者の判断が要る)

- 高速汎用: Real-ESRGAN (Xintao Wang)、BSD-3-Clause。今のパックの x4plus・anime6b と同じ作者・ライセンス。
- 写真 (2 倍): 2xNomosUni_esrgan_multijpg (Philip Hofmann / Phhofm)、CC BY 4.0。今のパックのノイズ除去 (1xDeJPG_realplksr_otf、同じ作者・同じライセンス)
  と同じ扱いになる。高画質の追加モデルの NOTICE は「Changes: none」と書いている (ONNX は作者の配布物のまま)。
- エンジンは ONNX を TensorRT で変換したもの。MangaJaNai では利用者が「CC 2(a)(4) の技術的な変更として扱い、NOTICE に変換したことと内容を書く」と
  決めた (§1.948 §6)。
- **今のパックの不足 (既存の事項)**: パックの `NOTICE-NVIDIA.txt` はエンジンの元のモデルの名前を並べるだけで、BSD-3-Clause の著作権表示の再掲、
  CC BY 4.0 の作者・ライセンス・変更の表示が無い (`build_trt_pack.rs` の `NOTICE_NVIDIA`)。写真 (2 倍) を足すと、同じ不足が 1 つ増える。
- 提案 (判断は利用者): 新しいタグに `NOTICE-models.txt` を足し、7 つの元のモデルの作者・ライセンス・出どころと「TensorRT のエンジンに変換した
  (TensorRT 10.16.1.11、ONNX Runtime 1.24.2、FP16、sm80 以上のハードウェア互換、入力の形)。重みは学習し直していない」を書く。
  BSD-3-Clause・MIT・WTFPL の全文と CC BY 4.0 の URL を `LICENSE-models.txt` に入れる (高画質の追加モデルの `LICENSE` と同じ文)。
  エンジンの再配布そのものの NVIDIA 側の扱いは今のパックのエンジンと同じ (SLA に明示が無い状態のまま、§1.948 §6.1)。
- `NOTICE-models.txt` を足すと manifest の `notices` が 2 → 3 になる。v6.3 のアプリはこのタグを読まないので影響しない (§3.3)。

---

## 6. GPU で行うことと時間

### 6.1 メイン PC (60% の関門の下でよいもの)

| 何を | 道具 | 時間の目安 |
| --- | --- | --- |
| S0 (済み): 2 つのエンジンの作成、配布の 17 DLL での成立条件、出力の差 | `bench_ai` (プロセス内) | 作成 約 1〜1.5 分 × 2、確認 約 1 分 |
| 段 3: 配布するエンジンを段 1 の道具で空のフォルダに作り直す | 段 1 の開発用の exe | 約 3 分 |
| 段 3: worker 経由で正しく動くか (全タイルの経路が `trt`、`trt_fallback_dml` が 0、出力が S0 と同程度) | `bench_ai --backend tensorrt` (worker = 隔離 data dir の `mimageviewer-core.exe`、§1.948 §7.3 と同じ承認の形) | 数分 |
| 段 3: 取得から展開までの検証 (ローカルの HTTP サーバー、隔離 data dir、DLL の取得が省かれること) | 開発用の取得の道具 (`test_trt_install` 等) | DLL のハッシュの計算 (約 2 GB) と zip の展開で数分 (未計測) |
| 関連する GPU テスト | `run-heavy -Gpu` の nextest | 数分 |

### 6.2 速さの計測 (60% の関門の下では測らない)

- 測るもの: worker 経由の TensorRT と DirectML の比 (2 モデル × 入力 4 枚、warmup 1・runs 3)。特に高速汎用は 2026-05 に worker 経由で
  DirectML とほぼ互角〜遅いとされたので (§7 Q3)、ここで決める。
- 場所: (a) 利用者にアプリを止めてもらい空いたメイン PC、または (b) サブ PC2 (RTX 3080 Laptop、Ampere)。**段 3 の前に統括へ、どちらにするかと
  要るもの (コマンド・エンジン・入力の画像) を知らせる**。(b) なら Ampere でエンジンが読めることの確認も同時に済む。
- RTX 3080 Laptop (サブ PC2) での取得から表示までの確認は、どちらの場合も統括へ依頼する。

---

## 7. 統括・利用者に確かめること

- Q1 ライセンス (§5): `NOTICE-models.txt` / `LICENSE-models.txt` を足すか。足すなら文面。
- Q2 案内: 環境設定の欄だけでよいか、起動時に一度だけ知らせるか。
- Q3 高速汎用の速さ: 2026-05 の計測では worker 経由で DirectML とほぼ互角〜遅い (1920×1080 で 0.91 倍、archive の記録)。§6.2 の計測で
  DirectML より明らかに速くならなければ、高速汎用を対象に入れるかを利用者に確かめる (入れないなら zip にも入れない)。
  なお高速汎用は軽量モードの既定のモデル (カタログの `auto_light`)。対象に入れると、軽量モードだけを使う人でも TensorRT のときは worker
  (別プロセス、CUDA の文脈の分の VRAM) が起動するようになる。
- Q4 速さの計測の場所 (§6.2): (a) 空いたメイン PC か (b) サブ PC2 か。

---

## 8. 段の分け方

### 段 1 (実装: Codex) — 道具だけ。製品の挙動は変えない

- 開発用のエンジン作成の道具 (`build_mangajanai_trt`) を、組み込みの 7 種も作れるように広げる (または同じ中身を共有する新しい bin。
  名前は実装担当が決める)。§1.948 §2.3 の検査 (空の出力先・新しいエンジンがちょうど 1 つ・profile 0 か 1・既存のファイルの変化は失敗・
  EP の設定は本体と同じ関数・summary の JSON) をそのまま当てる。組み込みのモデルは `ModelManager` の解決ではなく `--onnx-dir` の明示の
  ONNX (カタログのファイル名と SHA-256 が一致するものだけ) を読む。
- `build_trt_pack`:
  - 入力のエンジンのフォルダ (`--engines-dir`、省略時は今と同じ data dir) と出力先 (`--out`、例 `dist/trt-pack-v3-r2/`) を受け取る。
  - 7 種の固定の名前の表 (§2.2、段 2 と同じ定数) と zip に入れる名前が一致しなければ失敗。既存の 5 種は**公開済みの v3 の zip の中身と
    bytes / sha256 が一致**しなければ失敗 (表に bytes / sha256 も持つ)。
  - DLL 17 個と `LICENSE-onnxruntime.txt` は、`--same-runtime-as <v3 の manifest.json>` で指定した manifest の bytes / sha256 と一致しなければ失敗
    (DLL を変えない、の機械的な保証)。
  - `pack_version` は 3 のまま。`NOTICE-models.txt` / `LICENSE-models.txt` は Q1 の決定に従う (決まるまで段 1 には入れない)。
  - `DYNAMIC_SHAPE_MODELS` / `FIXED_SHAPE_MODELS` に 2 つ (動的) を足す。
- テスト: 偽のフォルダで、名前の表との照合・既存 5 種の bytes の照合・DLL の照合・`pack_version`・zip の中身を検査する。

### 段 2 (実装: Codex) — アプリ

- カタログ (§2.1)、経路の述語と名前の表 (§2.2)、取得先のタグ (§3.1)、更新の案内と操作 (§3.2)、UI の文言・大きさの表記 (§2.4)、
  関連する設計文書・マニュアルの更新。
- テスト: 経路の述語 (7 種 × エンジンの有無 × パックの状態 × バックエンド)、エンジンが無い 2 種で worker を起動しないこと
  (`request_route` が `model outside pack` 相当で DirectML を返し、lifecycle が Starting にならない)、`TRT_WORKER_MODEL_KINDS` と
  名前の表とカタログの一致、更新の操作が worker を止めてから取得を始めること、更新の案内の出る条件、v6.3 の `INSTALL_OK` での `Valid`。
  `model_catalog.rs` の既存のテスト (`trt_worker` の期待値、`nomosuni_catalog_contract_and_automatic_exclusion` の `!entry.trt_worker`) を改める。

### 段 3 (ClaudeCode) — エンジンと配布物 (公開はしない)

- 段 1 の道具で 2 つのエンジンを空のフォルダに作る。名前が表と一致することを確かめる。
- 公開済みの v3 の zip の 9 ファイルとあわせて `build_trt_pack` で `dist/trt-pack-v3-r2/` を作る。
- §6.1 の確認と、§6.2 の速さの計測 (統括経由)。サブ PC2 の確認 (統括経由)。
- `tensorrt-pack-distribution.md` に r2 の作り方と公開の手順を書く (公開は利用者の了承の後、公開担当)。

### 公開 (利用者の了承の後、統括)

- タグ `trt-pack-v3-r2` (仮) の Release を作り、`dist/trt-pack-v3-r2/` の 21 個 (+ Q1 で足すファイル) を上げる。
- 公開の後、公開 URL の manifest の `pack_version` と zip の sha256 を確かめる。v6.4 の公開より前に上げる (v6.4 の取得先になるため)。
