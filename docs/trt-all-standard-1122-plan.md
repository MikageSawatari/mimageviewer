# §1.1122 標準のモデルをすべて TensorRT で動かす — 設計

状態: **設計 R3。独立設計レビュー (Astra) は R1〜R3 が REVISE、R4 で ACCEPT (P1・P2 なし。P3 の 3 件は下の表のとおり段 2 で扱う)。** 起票は [next-release-backlog.md §1.1122](next-release-backlog.md)。収録予定は v6.4。

- 前提として読む設計: [tensorrt-pack-distribution.md](tensorrt-pack-distribution.md)、[licensing-tensorrt.md](licensing-tensorrt.md)、
  [mangajanai-trt-948-plan.md](mangajanai-trt-948-plan.md) (エンジンの作り方・S0 の成立条件・配布の検証の手本)、
  [tensorrt-worker-lifecycle-plan.md](tensorrt-worker-lifecycle-plan.md)、[native-dependencies.md](native-dependencies.md)、
  [archive/ai/tensorrt-batching-feasibility.md](archive/ai/tensorrt-batching-feasibility.md) (高速汎用を外した経緯)。
- 本書の事実文の出どころは (a) コードの参照、(b) 観測者つきの計測・記録、(c)「未確認」の 3 つだけ。
  エージェントは製品の exe を起動していない。計測は開発用の `bench_ai.exe` (`--features dev-tools`) を隔離フォルダで動かしたもの。
- **配り方の前提 (利用者の方針、2026-12-17、統括経由)**: 「2 つのパックに分けず、前のパックの更新版として、全標準アップスケールモデルが入った
  TensorRT パックを出す」。2 つのエンジンだけを別に配る案は採らない。MangaJaNai の TensorRT エンジンはライセンスの都合で別のアドオン
  (`mangajanai-trt-v1`) のままにし、このパックに混ぜない。
- まれな失敗 (ディスクの書き込み失敗・ディスクフル・処理の途中の強制終了など) は既定の割り切り (ログ + 取得の画面のエラー表示。
  パックの更新は「もう一度更新する」で直る) とし、失敗ごとの回復の仕組みは作らない。

### R0 → R1 の主な変更

| R1 の指摘 | R1 の扱い |
| --- | --- |
| P1-1 新規の取得の完了は再起動ではなくその場の切り替え | 誤りを直した (§3.2)。新規の取得は今のまま。更新は worker を止めず再起動もしない形に改めた |
| P1-2 削除の待ちがバックエンドの切り替えをまたぐ古い pool を待たない | 更新は削除の経路を使わず、ファイルを消さない形にしたので、この経路に乗らない (§3.2)。削除そのものの既存の問題は範囲外として §9 に記録 |
| P1-3 取得の画面を閉じても取得の thread が止まるまで待たない。取得は最初に `INSTALL_OK` を消す | 更新は `INSTALL_OK` を最後に差し替えるだけにし、キャンセルで今のパックが壊れない (§3.2)。取得の画面は thread が終わるまで閉じない (新規の取得にも当てる) |
| P1-4 ファイルの有無だけでは v2 の頃の古いファイルと区別できない | `INSTALL_OK` にエンジンの組の番号 (`engine_set`) を足す (§2.2) |
| P2-1 `for_route` を lifecycle の lock の中で stat しない | 判定の結果を lifecycle の lock の外の cache に持ち、計算は UI 以外の thread (§2.2) |
| P2-2 worker でもファイルを確かめる | worker の `LoadModel` の前に確かめる (§2.3) |
| P2-3 同じ zip 名の古い `.partial` を続きとして使ってしまう | `.partial` の名前に期待する SHA-256 を入れる (§3.2) |
| P2-4 profile の外の形の確認が無い。最終の zip の検証 | S0 に追加し通過 (§1.2 の 5)。段 3 で最終の zip を検証する (§8) |
| P2-5 段 1 の `build_trt_pack` が 7 種を得られない。埋め込みの ONNX の同一性 | 固定の表から取る。埋め込みのモデルは埋め込みのバイト列の SHA-256 (§8) |
| P2-6 `test_trt_install` が本物の `INSTALL_OK` に触れ得る。`--out` の再帰削除 | 隔離の取得の確認の道具を段 2 で作る。`--out` は新規か空のフォルダだけ (§8) |
| P2-7 速さの計測の範囲。Q3 の前提との矛盾 | §6.2・§7 Q3 を改めた |
| P2-8 / P2-9 直すテスト・文書・スクリプトの一覧 | §8 に一覧を置いた |
| P3 | 大きさを十進の GB に統一 (§4)、タイルより小さい入力の記述・差の大きい画像の名前・ノイズ除去のタイル・通知の記述・重複文を直した |

### R1 → R2 の主な変更 (Astra の再レビュー R2 の指摘)

| R2 の指摘 | R2 の扱い |
| --- | --- |
| P1-1 更新の完了でも epoch を進める。`request_route` が lock の前に決めた判定を使い続ける | cache を変える操作はすべて epoch を進める。`request_route` は経路を決めるたびに `inner` を持ったまま cache を読む (§2.2) |
| P1-2 `is_finished()` は送られた進捗をすべて読んだことを保証しない。適用の後のキャンセルが成功を消す | 取得の thread の戻り値で終わりの結果 (成功・キャンセル・失敗) を渡し、必ず 1 回読む。成功の後の処理は閉じる操作と関係なく行う (§3.2) |
| P2-1 `Valid` は既存のエンジンの中身を保証しない。適用が使用中のファイルを書き換え得る | 使える種類のファイルは確かめるだけ。書けるのは使えない種類のファイルだけ (§3.2) |
| P2-2 環境設定を開き直すと古いパックの状態から取得を頼める | 取得中の要求はその場で断る。取得の thread の始めに今のパックの状態と操作の種類を照らす。完了で開いている環境設定の状態を直す (§3.2) |
| P2-3 `.partial` の名前に使う SHA-256 の検証 | 64 桁の 16 進だけを受け付け、小文字に揃える。消すのは決まった形の名前だけ (§3.2) |
| P2-4 段 3 の worker の確認の環境に `engine_set` が無い | 段 3 の worker の確認と速さの計測は、隔離の取得の確認の道具で実際に取得・更新した環境で行う (§6.1・§8) |
| P2-5 `NOTICE-NVIDIA.txt` の「runtime distribution clause に従う」という断定 | Q1 に入れた (§5・§7) |
| P3 | TensorRT の EP を登録する経路の記述、200×150 の高速汎用の比較の記述、worker のエラーの返し方、隔離の判定の共有を直した |

### R2 → R3 の主な変更 (Astra の再レビュー R3 の指摘。P1 は無し)

| R3 の指摘 | R3 の扱い |
| --- | --- |
| P2-1 新規の取得の完了の後、取得中に開き直した環境設定の OK で DirectML に戻る | 新規の取得の成功で、開いている環境設定のバックエンドの編集値も直す (利用者がその画面で変えた値は残す)。更新では直さない (§3.2) |
| P2-2 使用中のエンジンを照らす順序 (zip を取る前に zip の中身と比べている) | 確認 → zip の取得と検証 → zip の 13 ファイルと今使える種類のファイルの照合 → 適用、の順にした (§3.2) |
| P2-3 v6.3 で中断した DLL の途中のファイルが続きから使えなくなる | `common` の資産 (DLL) に限り、旧い形の `<name>.partial` を引き継ぐ (§3.2) |
| P3-1 更新のボタンの条件と完了の文言 | 条件を §3.2 に揃え、古いパックの更新とファイルの不足で案内を分けた。確認・完了の画面の文言を新規の取得と更新で分ける (§2.4・§8) |
| P3-2 コードの参照 | `bench_ai --footprint --backend tensorrt-inproc` を足し、ゼロ詰めの関数名を `extract_tile` に直した |

### R4 (ACCEPT) の P3 の扱い (段 2 で行う)

| R4 の指摘 | 扱い |
| --- | --- |
| P3-1 更新を始めるときに環境設定の編集内容を捨てない | 更新では環境設定を閉じない (§3.2) |
| P3-2 案内の出し分けに `engine_set` も要る | cache の結果に「宣言されたエンジンの組」と「使える種類」の両方を持つ (§2.2) |
| P3-3 取得するものが無いときの進捗の表示 | 取得が 0 bytes なら取得の表示を省き「エンジンを確認しています」を出す。ファイルの不足の案内は「最大 約 151 MB」(§3.2) |

---

## 0. 要約

1. 対象は `trt_worker: false` の標準のモデル 2 つ: 「高速汎用」(`realesr_general_v3`、4 倍、DirectML / TensorRT のタイル 512) と
   「写真 (2 倍)」(`nomosuni_2x`、§1.1072、v6.3 で追加、TensorRT のタイル 256)。どちらも今は TensorRT を選んでいても本体の DirectML で動く
   (本体プロセスの AI のセッションは DirectML。TensorRT の EP を登録するのは worker と、エンジンを作る経路 (`--tensorrt-build`・開発用の
   エンジン作成の道具) と開発用の `--legacy-direct-trt`・`bench_ai --footprint --backend tensorrt-inproc` だけ。
   `trt_model_source.rs` の `for_route` がカタログのフラグで worker の対象外とする。コード)。
2. エンジンは今のパックと同じ作り方 (AMPERE_PLUS のハードウェア互換・FP16・builder opt level 3・本体と同じ EP の設定)。**S0 は通過** (§1):
   配布の 17 DLL だけで読み込め、全ノードが TensorRT、同じタイルでの DirectML との差は最大 5 (0〜255)。エンジンが無いときや profile の外の形の
   ときは約 3〜4 秒で失敗し、エンジンのフォルダに何も書かない。速さはまだ測っていない (§6.2)。
3. **配り方: パックの版 (`EXPECTED_TRT_PACK_VERSION = 3`) は上げない。ランタイムの DLL 17 個は変えず、エンジンの zip を 7 モデル入りに改めた
   新しいタグ (例 `trt-pack-v3-r2`) を出す**。既存の 5 個のエンジンは公開済みの zip の中身をバイト単位でそのまま入れる。
   v6.4 の取得先をこのタグに変える。公開済みの `trt-pack-v3` は残し、変えない (v6.3 の取得先)。
4. v6.3 で今のパックを入れている人は、v6.4 に上げても**何もしなくてよい** (5 モデルは今までどおり TensorRT、2 つは今までどおり DirectML)。
   環境設定の TensorRT の欄に「パックの更新 (約 151 MB)」の案内とボタンを出す。更新は新しいファイルを足して最後に `INSTALL_OK` を差し替える
   だけで、動いている worker を止めない。途中でキャンセルしても今のパックはそのまま使える (§3.2)。
5. **worker に回すかは「`INSTALL_OK` のエンジンの組がその種類を含み、かつ固定の名前のファイルがある」で決める** (7 種で 1 つの述語、§2.2)。
   満たさなければ worker を起動せず DirectML (今の v6.3 と同じ動き)。判定の結果は lifecycle の lock の外に持ち、UI の thread で stat しない。
6. 大きさ: エンジンの zip が 約 110 MB → 約 151 MB、パック全体が 約 2.32 GB → 約 2.36 GB (§4)。ライセンス: §5 (**利用者の判断が要る**)。
   GPU で行うことと時間: §6。

---

## 1. 変換と推論の確認 (S0)

### 1.1 方法

- 隔離フォルダ `G:\home\mimageviewer-trt1122-assets\` (エージェントのツールから作成。`%APPDATA%\mimageviewer` は読み取りだけ):
  - `data-full\` = builder resource を含む全 40 DLL (§1.948 の `data-full\tensorrt` の複製)。エンジンを作る。
  - `data-runtime\` = 配布の 17 DLL + `INSTALL_OK` だけ (§1.948 の `data-runtime\tensorrt` の複製)。エンジンは `data-full` で作ったものの複製。
  - `data-dml\` = DirectML 用。
  - 3 つとも、モデルは利用者の手元の高画質の追加モデル (`addons\hq-models\packs\hq-model-v1`、カタログの SHA-256 と同じもの) と
    `realesr_general_x4v3.onnx` の複製。ONNX は `data-full` と `data-runtime` で別のフォルダ (同じファイル名) に置く。
- 入力 (公開されている 360 度の写真のサンプルを切り出したもの 2 枚・イラスト 1 枚・小さい写真 2 枚。設計担当が中身を見て選んだ):
  `photo_alma_1920x1080` / `photo_psv_1280x720` / `illust_960x600` / `photo_small_300x200` / `photo_tiny_200x150`。
- 道具: `bench_ai --backend tensorrt --legacy-direct-trt` (プロセス内の TensorRT、worker なし) と `bench_ai --backend directml`。
  GPU の処理は `run-heavy.ps1 -Gpu -Priority next` 経由 (GPU の使用率の関門 60%、利用者の普段のアプリと GPU を共有した状態)。
- **速さは測っていない**。共有した GPU の下の時間は設計書の数値に使わない (利用者の方針 2026-12-17、統括経由)。速さは §6.2 で、
  空いたメイン PC かサブ PC2 で測る。下の秒数は失敗の速さの目安で、速さの計測ではない。
- 成立条件 (§1.948 §4.3 の 1〜4 と同じ + 5): (1) 配布の 17 DLL だけでエンジンがデシリアライズされる、(2) 全ノードが TensorRT の EP、
  (3) 推論の前後でエンジンのフォルダが変わらない、(4) エンジンが無いときは短時間で失敗を返し、フォルダに何も書かない、
  (5) profile の外の形を渡したときも短時間で失敗を返し、フォルダに何も書かない。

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
   変わり得るので、新しい 2 つは表に名前だけを固定する、§2.2)。
2. **配布の 17 DLL だけの環境** (`data-runtime`、ONNX は作成時と別のフォルダ):
   1. 2 つのエンジンと profile が `[TensorRT EP] DeSerialized <data-runtime>\tensorrt-engines\<kind>\…` でデシリアライズされた。満たす。
   2. 2 つとも全ノードが TensorRT の EP。満たす。
   3. 4 枚の推論の前後で、エンジンのフォルダの 4 ファイルの sha256 と一覧が同じ。満たす。
   4. エンジンを外すと、空のフォルダで高速汎用 約 2.7 秒・写真 (2 倍) 約 3.0 秒で
      `Unable to load library: nvinfer_builder_resource_sm89_10.dll` → `TensorRT EP failed to create engine from network` の失敗を返した。
      フォルダは作られる (`register_tensorrt_eps` の `create_dir_all`) が空のまま。満たす (作り直しには成功しない)。
3. **出力の差** (0〜255、画素ごとの RGB の差。DirectML は本体と同じ DirectML の経路):

   | モデル | 比べたもの | 平均 | 最大 | 差 > 8 の画素 |
   | --- | --- | ---: | ---: | ---: |
   | 高速汎用 | TensorRT 512 と DirectML 512 (どちらも今の既定) | 0.074〜0.089 | 2〜5 | 0% |
   | 写真 (2 倍) | TensorRT 256 と DirectML 256 | 0.229〜0.268 | 2〜5 | 0% |
   | 写真 (2 倍) | TensorRT 256 と DirectML 192 (どちらも今の既定) | 0.346〜1.155 | 14〜51 | 0.001〜0.605% |

   TensorRT (FP16) そのものの差はとても小さい。写真 (2 倍) の既定どうしの差は、タイルの大きさが違うため (継ぎ目の位置と端の扱いが変わる)。
   今の 5 つのうちノイズ除去以外の 4 つも DirectML 192 / TensorRT 256 で同じ性質を持つ (ノイズ除去はどちらも 256、カタログ)。
   最大 51 は `photo_small_300x200`。設計担当が拡大して見た切り出しは `photo_psv_1280x720` の草地 (差 37) で、見分けがつかなかった
   (`G:\home\mimageviewer-trt1122-assets\s0\crops\`)。**タイルは今のカタログの値のまま変えない**。
4. **小さい入力**:
   - `photo_small_300x200`: 2 つとも通った。高速汎用では 2 辺ともタイル (512) より小さい。写真 (2 倍) では高さだけがタイル (256) より小さい。
   - `photo_tiny_200x150` (2 辺ともどちらのタイルより小さい): 2 つとも通った (端のゼロ詰めで形は profile のまま)。DirectML 256 との差は
     写真 (2 倍) が平均 0.254・最大 3、高速汎用が平均 0.082・最大 2。どちらも 1 タイルに収まるが、高速汎用は DirectML 256 と TensorRT 512 の比較で、
     入力のゼロ詰めの範囲が違う (`upscale.rs` の `extract_tile`)。観測した差は上のとおり。
5. **profile の外の形** (P2-4): `--tile-size` で高速汎用に 256、写真 (2 倍) に 192 を渡すと、エンジンはデシリアライズされた後、作り直しを試みて
   `nvinfer_builder_resource_sm89_10.dll` が無いため失敗した (約 3.7 秒・約 4.0 秒)。推論の前後でエンジンのフォルダの sha256 と一覧は同じ。
   満たす。アプリはカタログのタイルの値 (= profile の形) しか渡さないので、通常はこの経路に入らない。

**関門 S0: 通過** (成立条件 1〜5 を満たし、出力の差は丸め程度)。速さの関門は §6.2。

---

## 2. アプリの中の経路

### 2.1 カタログ

- `model_catalog.rs` の 2 つを `trt_worker: true` にする。`TRT_WORKER_MODELS` は 5 → 7。`TRT_WORKER_MODEL_KINDS` も 7 になる。
- タイルは今の値 (高速汎用 512 / 512 / 512、写真 (2 倍) 192 / 256 / 192) のまま (§1.2 の 3)。エンジンの profile はこの TensorRT の値で作る。
- カタログのフラグは「worker で動かせるモデルか」の意味だけになる。実際に worker に回すかは §2.2 の述語で決める。

### 2.2 経路の述語 (エンジンの組とファイル)

- 今: 組み込みのモデルは `TrtModelSource::for_route` が `model_uses_trt_worker(kind)` (カタログのフラグ) だけで worker の対象にする。パックが Valid なら
  エンジンがあるという前提で、エンジンの有無は見ていない (コード)。
- v6.4 で 2 つを対象に加えると、v6.3 のパック (5 個のエンジン) のまま v6.4 に上げた人では、2 つのエンジンが無いまま worker に回る。
  S0 (§1.2 の 2-4) のとおり、エンジンが無いと約 3 秒で失敗する。その後はタイルごとの DirectML への切り替え (T51) になり、要求のたびに
  失敗の時間がかかる。これは v6.3 より悪い。
- **固定の表 (段 1 で作る。段 2 と道具が同じ定数を使う)**: 組み込みの 7 種それぞれについて、エンジンのファイル名と、形が動的なモデルは
  `.profile` のファイル名。既存の 5 種は公開済みの zip の bytes と sha256 も持つ (道具の照合用)。表の名前は ORT がモデルのファイル名・グラフ・
  ORT / TensorRT / CUDA の版から決める (§1.948 §1)。`build_trt_pack` は zip に入れる名前が表と一致しなければ失敗にする
  (MangaJaNai の `ENGINES` の表と同じ考え方)。
- **エンジンの組 (`engine_set`、P1-4)**: v2 の頃のパックには高速汎用が入っていた (`tensorrt_pack.rs` の版の履歴)。v3 の取得はその古い
  フォルダを消さないので、同じ名前の古いファイルが残っている可能性を否定できない。ファイルの有無だけでは区別できないので、
  - 新しいタグの manifest の `engines[]` の項目に `engine_set: 2` を足し、取得が `INSTALL_OK` にそのまま写す。
  - アプリの固定の対応: `engine_set` が無い (今の v3 の `INSTALL_OK`) → 既存の 5 種、`2` → 7 種。知らない値 → 既存の 5 種 (ログを 1 行)。
  - `engine_set: 2` を書くのは、zip の 13 ファイルをすべて zip の中身と同じバイト列にした後だけ (§3.2)。
- **述語**: 組み込みのモデルを worker に回すのは、(1) カタログが `trt_worker`、(2) パックが Valid で `INSTALL_OK` の `engine_set` がその種類を含む、
  (3) `tensorrt-engines/<kind>/` に表のファイル (エンジンと、要るなら profile) がある、のすべてを満たすときだけ。7 種に同じ述語を当てる。
  - 5 種で動きが変わるのは、利用者がエンジンのフォルダを消した場合だけ (今: worker で失敗してからタイルごとに DirectML。v6.4: 最初から DirectML)。
  - (3) はファイルの有無 (stat) だけで、ハッシュは見ない (信頼の起点は取得時の SHA-256 の検証、今と同じ)。
- **判定の結果の置き場所と計算する thread (P2-1)**:
  - 判定の結果 (`BuiltinEngineSet`: `INSTALL_OK` で宣言されたエンジンの組と、述語を満たす種類の集合の両方。UI の案内の出し分けに組も要る、R4 P3-2) は lifecycle が持つ。ただし lifecycle の `inner` の lock の中ではなく、別の小さな
    cache (`epoch` と `Option<Arc<BuiltinEngineSet>>`) に置く。lock の順は「`inner` → cache」だけを許し、cache の lock を持ったまま `inner` を取らない。
    ファイルの読み取り (`INSTALL_OK` と最大 13 個の stat) はどの lock も持たずに行う。
  - 計算する場所 (どれも UI の thread ではない):
    1. `run_attempt` (worker の起動の task、背景 thread)。今の `pack_status` の確認と同じ所で計算し、`Attached` を公開する前に cache に入れる。
       したがって `Attached` のときは、その epoch の結果が必ず cache にある。
    2. `request_route` (AI の要求の thread)。cancel と `Disabled` / `Failed` を先に判定する。`Eligible` / `Starting` / `Attached` の
       組み込み worker 対象モデルだけ cache を読み、空なら `inner` を離して計算してから取り直す。MangaJaNai・利用者モデルの分岐ではこの計算をしない。
       `Eligible` から `Starting` に進む前に結果が分かるので、
       述語を満たさない種類で worker を起動することは無い。
    3. パックの更新の完了 (取得の thread)。`INSTALL_OK` を書いた後に計算し、App が lifecycle へ渡す (§3.2)。
  - **epoch の規則 (R2 P1-1)**: cache の中身を外から変える操作は、すべて cache の lock の中で epoch を 1 つ進める。
    - 新規の取得の完了 (`pack_installed()`)・削除の開始 (`begin_pack_uninstall()`)・削除の完了: epoch を進めて空にする。
    - `select_backend(TensorRt)` / 受理された `manual_restart` が `Starting` に移るときも、同じ `inner` の lock 内で epoch を進めて空にする。
      明示の操作では外部で入れ替わったファイルを再計算し、古い空集合で待機を抜けない。
    - 更新の完了: epoch を進め、同じ lock の中で新しい結果を入れる (空の時間を作らない)。
      `pack_updated` は `inner` → cache の順で置き換え、`inner` を離してから待機中の要求を起こす。
    - 上の 1・2 と UI の頼みの背景の計算: 計算を始める前に epoch を読み、lock の外で計算し、入れるときに epoch が同じときだけ入れる。
      違えば捨てる (更新の後に、更新の前の 5 種の結果が遅れて入ることは無い)。
  - **`request_route` の判定 (R2 P1-1)**: `inner` を取る前に決めた判定を、待ちのループの間ずっと使い続けない。`inner` を持って経路を決めるたびに
    (待ちから戻ったときを含む) 対象の状態・モデルを確認して cache の今の集合を読む (lock の順は `inner` → cache)。cache が空なら `inner` を離し、lock の外で計算して入れてから、
    最初からやり直す。すでに渡した route の lease はそのまま (今と同じ)。
  - `route_generation` (`inner` の lock の中) は cache を読むだけで計算しない。空なら組み込みのモデルを対象外として扱う。`Attached` のときは
    上の 1・3 から空にならないので、`Attached` と食い違う答えは返らない。
  - UI (環境設定の TensorRT の欄の案内・注記) は cache を読むだけ。空なら背景で計算を 1 回頼み、分かるまで案内を出さない。
  - 呼び出し元 (R1 のレビューで Astra が列挙した `request_route` / `route_generation` の呼び出し元: `app.rs`、`books.rs`、`final_pipeline.rs`、
    `video_upscale.rs`、`job.rs`、Remote の `ai_job.rs` / `container.rs`) はどれも UI の thread から同期で届かない (Astra の確認)。実装担当は
    段 2 で同じことを確かめ直す。
- 判定の結果を「失敗したら次回から外す」状態として持たない。グローバルな登録表も作らない (§1.948 §4.2 と同じ)。
- ほかの分岐は変えない: MangaJaNai はアドオンの snapshot から source を作る今の経路のまま (`TrtModelSource::MangaJaNai`)。
  利用者が追加したモデル (DirectML / CPU のみ) は対象外のまま。

### 2.3 worker と本体

- worker の `LoadModel` は今の組み込みの経路 (`TrtModelSource::Builtin`、`ModelManager::model_path`) をそのまま使う。
  写真 (2 倍) は高画質の追加モデル (`HqPackExtra`、取得したパックの場合だけ解決される) の ONNX を読む。高画質の追加モデルが無ければ
  モデル自体を選べない (今と同じ)。実装担当はこの前提を確かめる。
- **worker でもファイルを確かめる (P2-2)**: worker の組み込みのモデルの準備 (`prepare_worker_model`) で、ORT のセッションを作る前に、表のファイルが
  エンジンのフォルダにあることを確かめる。無ければ ORT に渡さず、worker の中の `AiError` の型つきの失敗 (エンジンが無い) にし、IPC では今の
  `WorkerResp::err` (`CommandRejected` の扱い) で返す。プロトコルは変えない。本体は今のタイルごとの DirectML への切り替えに乗る。
  本体の判定の後に利用者がファイルを消した場合だけの経路。セッションを作り直すとき (VRAM の解放の後など) も同じ確認を通す。
  開発用の経路 (エンジンを作る `--tensorrt-build`・段 1 の道具・`bench_ai --legacy-direct-trt`) はこの確認を通らない (エンジンを作る側のため)。
- 入出力は f32 のまま (2 つのモデルの入出力は Fp32、カタログ)。worker のプロトコルは変えない。
- `--tensorrt-build` (製品の exe) の `supports_model` はカタログの `trt_worker` を見るので、自動で 2 つも作れるようになる
  (パックの作り直し・DLL の trim の再検証の手順で使う)。メイン PC ではこの経路は使わず、開発用の exe で作る (§6)。

### 2.4 UI・公開文書

- `pages.rs` の「※「高速汎用」と 2 倍の写真モデルは TensorRT を選択しても DirectML で動作します。」は、§2.2 の結果が 7 種そろっていれば出さない。
  そろっていなければ §3.2 の案内とボタンに置き換える (条件と文言は §3.2 に 1 つにまとめる)。
- 文書・スクリプトの更新の一覧は §8 の段 2 / 段 3。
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
  配布の 17 DLL の環境で新しい 2 つのエンジンがデシリアライズされることを確かめた (§1.2 の 2)。
- 新しいタグ: `trt-pack-v3-r2` (仮。prerelease、latest にしない、`trt-pack-v3` と同じ形)。DLL 17 個・`LICENSE-onnxruntime.txt` は
  **同じバイト列**、`engines-ampere_plus.zip` と `manifest.json` と NOTICE (§5) が変わる。資産の数は今と同じ 21 個 (Q1 で 2 ファイルを足すなら 23 個)。
  公開済みの資産は上書きしない (`trt-pack-v3` はそのまま)。
- アプリ: `DEFAULT_PACK_BASE_URL` を新しいタグにする。`INSTALL_OK` は `version: 3` のまま、`engine_set` を足す (§2.2)。
  `pack_status()` は `version` しか見ず、知らない項目は無視する (コード) ので、v6.3 も新しい `INSTALL_OK` を `Valid` と読む。

### 3.2 v6.3 で今のパックを入れている人が v6.4 で何をするか

- **何もしなければ**: パックは `Valid` のまま。`engine_set` が無いので §2.2 の結果は 5 種。5 モデルは今までどおり TensorRT、2 つは DirectML
  (v6.3 と同じ)。worker を 2 つのために起動することもない。
- **案内**: 環境設定の AI の TensorRT の欄に「パックを更新」のボタンを出す。条件はパックが Valid で、§2.2 の結果が 7 種のどれかを欠くこと。文言は 2 つ:
  - `engine_set` が無い・知らない値 (古いパック): 「パックの更新があります。更新すると「高速汎用」と「写真 (2 倍)」も TensorRT で動きます (約 151 MB)」。
  - `engine_set: 2` でファイルが欠けている: 「TensorRT のエンジンのファイルが足りません。パックを更新すると直ります (最大 約 151 MB)」。
  どちらも同じ更新の処理を使う。
  - **更新のボタンは環境設定を閉じない** (R4 P3-1)。今の新規の取得の入口は `self.pref_state = None` で環境設定の編集内容を捨てる (コード) が、更新では
    開いたまま取得の画面を出し、編集内容 (バックエンドの選択を含む) を残す。
  - 進捗: 取得するものが 0 bytes (検証済みの仮のファイルを使い回すとき) なら取得の表示を省き、「エンジンを確認しています」を出す (R4 P3-3。今の画面は
    `total_bytes == 0` を「manifest を取得中」と表示する)。**自動では取得しない**。起動時の通知やトーストは
  出さない (案。§7 Q2)。今のパックが入っているときの TensorRT の欄の取得の入口は削除のボタンだけ (コード) なので、入口は更新のボタンが 1 つ増えるだけ。
- **新規の取得 (パックが無い人) は今のまま**。完了すると `activate_tensorrt_after_install` が保存されたバックエンドを TensorRT にし、
  `pack_installed()` で worker をその場で起動し直す (再起動は要らない、`trt_install.rs`。R0 の「再起動」は古いコメントを読んだ誤り)。
  新しいタグから取るので `engine_set: 2` が書かれる。
- **更新の操作**: ボタンで今の取得の画面 (`trt_install.rs`) を更新の形で開く。取得の処理 (`tensorrt_installer.rs`) に更新の形を足す:
  1. manifest を新しいタグから取る。`pack_version` が 3 で、選んだエンジンの項目が `engine_set: 2` を持つことを確かめる。
  2. **確認** (読むだけ。`INSTALL_OK` は消さない): 今のパックが `Valid` であること (更新の形、§3.2 の取得の画面の持ち主)、**今使える種類**
     (§2.2 の述語を今の `INSTALL_OK` とファイルで計算した集合)、DLL 17 個と `LICENSE-onnxruntime.txt` の手元のファイルの SHA-256 が manifest と一致すること
     (約 2.2 GB を読む。時間は未計測)。DLL が一致しなければ何も変えずにエラー (「パックを削除してから入れ直してください」)。動いている worker が
     読み込んでいる DLL を消したり置き換えたりしない。
  3. **取得と検証**: 中身が変わるファイル (エンジンの zip と、Q1 で変わる NOTICE) を、最終の名前ではなく SHA-256 を入れた仮の名前に取り、manifest の
     SHA-256 で検証する。仮の名前・最終の名前に同じ SHA-256 のファイルがすでにあれば取らずに使う。ここまではいつキャンセルしても、今のパックはそのまま使える。
  4. **照合** (読むだけ、R2 P2-1・R3 P2-2): 検証した zip の 13 ファイルの中身と、今使える種類の手元のエンジン / profile を SHA-256 で比べる
     (`Valid` は既存のエンジンの中身を保証しないため)。1 つでも違えば何も変えずに 2 と同じエラー。今使える種類が何であっても (古いパックでも、
     `engine_set: 2` でファイルが欠けていても) 同じ手順で照らす。
  5. **適用** (キャンセルを受け付けない短い段。約 85 MB の書き込みと名前の変更。4 がすべて通った後だけ): 書いてよいのは、**今使える種類に入っていない種類**
     のファイルだけ (新しい 2 種、v2 の頃の古いファイルが残る種類、ファイルが欠けて使えなくなった種類)。同じ名前・同じ SHA-256 のファイルは飛ばす。
     今使える種類のファイルは 4 で照合済みなので書かない。worker が使っているのは今使える種類だけなので、使用中のファイルは変わらない。
     次に仮の名前のファイルを最終の名前に変える。最後に `INSTALL_OK` を `engine_set: 2` で書き直す。書き直しは仮のファイルに書いてから
     名前を変えて置き換え、先に消さない (Rust の `fs::rename` は Windows で既存のファイルを置き換える。標準ライブラリの説明)。
     適用の途中で失敗したとき (まれな失敗) は `INSTALL_OK` が古いままなので §2.2 の結果は 5 種のまま。もう一度更新すれば直る。
  6. 完了: 取得の thread が §2.2 の結果を計算して終わりの結果 (成功) に入れ、App が lifecycle の cache を新しい結果に置き換える (epoch を進める)。
     **worker は止めず、起動し直さず、保存されたバックエンドも変えない**。TensorRT を選んでいて worker が動いていれば、次の要求から 2 つのモデルが worker の `LoadModel` で読まれる。
     DirectML を選んでいる人はそのまま DirectML。
- 更新で worker を止めない理由 (P1-1・P1-2): 更新は動いている worker が使うファイル (DLL と今使える種類のエンジン) を変えず、ファイルを消さない (2・4・5)。
  したがって削除の待ち (`begin_pack_uninstall` の retire の待ち) も、worker の起動し直しも要らない。止めて起動し直す案 (R0) より状態の組み合わせが少ない
  (CLAUDE.md の「状態の組み合わせを減らす」)。
- **取得の画面の持ち主 (P1-3、R2 P1-2・P2-2)**: 今は取得の画面を閉じると `TrtInstallState` を捨て、取得の thread はキャンセルの印を見て後から終わる
  (止まるまで待たない)。その間は `trt_install_state` が空なので、削除などが始まり得る。また今の `pump_progress` は 1 フレームに最大 64 件の進捗を読んだ後、
  thread が終わっていれば、まだ読んでいない `Done` が残っていても「想定外に終了」の失敗にする (`trt_install.rs`、コード)。新規の取得と更新の両方で
  次のようにする:
  - **終わりの結果は取得の thread の戻り値で渡す** (成功・キャンセル・失敗。成功には新規の取得か更新か、更新なら §2.2 の新しい結果を入れる)。
    UI は thread が終わったのを見たら、残りの進捗を読み切ってから戻り値を 1 回だけ受け取る (終わった thread を回収するだけなので UI は待たない)。
    成功か失敗かは戻り値だけで決め、進捗の `Done` / `Error` では決めない。
  - キャンセルの印を見るのは適用の前まで。適用に入った後のキャンセルの依頼は無視し、成功の結果を消さない。
  - 成功を受け取ったら、閉じる操作の有無にかかわらず、新規の取得なら今の自動の有効化 (`activate_tensorrt_after_install`)、更新なら cache の
    置き換えを行う。開いている環境設定があれば、その TensorRT の欄の状態 (パックの有無・大きさ・更新の案内) も直す。
  - **新規の取得の成功では、開いている環境設定のバックエンドの編集値も TensorRT に直す** (R3 P2-1。直さないと、取得中に開き直した環境設定で別の項目を
    変えて OK を押したとき、取得の前の DirectML が保存し直され、起動した worker も止まる)。ただし利用者がその画面でバックエンドを変えていれば
    (編集値が開いた時の値と違う)、その値を残す (`preferences.rs` の `resolve_dialog_edited_value` と同じ考え方)。更新では保存された値も編集値も変えない。
  - 実行中に閉じる操作はキャンセルの依頼にし、画面は「キャンセルしています」を出して、終わりの結果を受け取って処理し終えるまで `TrtInstallState` を
    持ち続ける。その後に閉じる。
  - `TrtInstallState` がある間の削除 (今も `uninstall_trt_pack_now` が拒否する、コード) と、取得・更新の要求は、**保留せずその場で断り、要求の印を消す**
    (ログを 1 行)。環境設定は取得中に開き直せるので、古い表示からの要求が来ても始めない。
  - 取得の thread の始めに、今のパックの状態と操作の種類を照らす (新規の取得は `Valid` でないとき、更新は `Valid` のときだけ)。合わなければ何も変えずに
    失敗 (「パックの状態が変わりました。環境設定を開き直してください」)。UI の thread で `INSTALL_OK` を読まない。
  - 取得の画面はモーダルにしない (更新中も AI は今のパックで動いてよい)。上の持ち主の規則で、取得と削除・取得どうしの重なりは起きない。
- **`.partial` の名前 (P2-3)**: 今は `<name>.partial` なので、同じ名前の zip の古い途中のファイル (前のタグのもの) を続きとして使ってしまう
  (最後の SHA-256 の検証で失敗するが、取り直しが要る)。名前に期待する SHA-256 の先頭 16 文字を入れる (`<name>.<sha16>.partial`)。
  manifest の `sha256` は 64 桁の ASCII の 16 進だけを受け付け、小文字に揃えてから使う (R2 P2-3。違えば manifest の誤りとして失敗)。
  始める前に消すのは、同じ資産の名前で `<name>.<16 桁の 16 進>.partial` の形に厳密に合い、16 桁が期待と違うファイルだけ。新規の取得と更新の両方に当てる。
  **旧い形の途中のファイルの引き継ぎ (R3 P2-3)**: v6.3 は取得をキャンセルすると `<name>.partial` を残し、次回の Range で続きを取る (コード)。v6.3 で中断して
  v6.4 で取り直す人のために、manifest の `common` の資産 (DLL。r2 でもバイト列を変えないことを `build_trt_pack --same-runtime-as` が保証する) に限り、
  新しい形の途中のファイルが無ければ旧い形の `<name>.partial` を新しい形の名前に変えて続きとして使う (最後の SHA-256 の検証は今どおり)。
  `notices` (数 KB〜数十 KB) とエンジンの zip (中身が変わる) の旧い形の途中のファイルは使わずに消す。
- 進捗の表示: 更新では DLL の確認 (読むだけ) と取得を分けて表示し、取得の進捗の分母は実際に取るファイルの合計 (約 151 MB) にする
  (今の分母は全ファイルの合計で、取得を省いたファイルの分も含む。コード)。

### 3.3 v6.3 のアプリが新しいパックに触れたとき

- v6.3 の取得先は `trt-pack-v3` に固定 (`DEFAULT_PACK_BASE_URL`、リリースビルドは環境変数の上書きを無視する)。v6.3 が新しいタグを取ることは無い。
- v6.4 で更新したパックのまま v6.3 に戻した場合: `INSTALL_OK` は `version: 3` で、v6.3 は `engine_set` を無視するので `Valid`。v6.3 は 2 つを
  worker に回さない (カタログが false) ので、増えた 2 つのフォルダは使われないだけ。5 個のエンジンは同じバイト列。v6.3 の削除はフォルダごと消す
  (今と同じ)。壊れる経路は無い (コードから。実機では未確認)。
- 新しい manifest の形は `trt-pack-v3` と同じ (`manifest_format: 3`) に、エンジンの項目の `engine_set` だけを足す。v6.3 の manifest のパーサは
  知らない項目を拒まない (`deny_unknown_fields` が無い、コード) ので、仮に読んでも受理する。

---

## 4. 大きさ

大きさは十進 (1 GB = 10^9 bytes) で書く。

**配布物の実測 (2026-12-18、設計担当がメイン PC で `build_trt_pack` を実行、段 2c の引継ぎ値):**

- 新規の取得: DLL 17 本 2,206,193,952 bytes + zip 150,700,903 bytes + 文書4個 10,481 bytes
  = **2,356,905,336 bytes、約 2.36 GB**。
- 更新: zip 150,700,903 bytes + 変更する文書3個、**約 151 MB**。
  既存の同一ファイルの再利用時は減り、すべて検証済みなら取得量は0 bytes。
- 以下の155,947,651 bytesはS0候補による旧試算。UI・案内には上の配布物の実測を用いる。

- 今の `engines-ampere_plus.zip` は 109,933,471 bytes (中身 9 ファイル 235,575,636 bytes、公開済みの資産と手元の `dist\trt-pack-v3` で一致、
  `gh release view` による)。パック全体はおよそ 2.316 GB (2.157 GiB)。
- 増える分 (S0 の候補のエンジン): 中身 84,682,316 bytes (高速汎用 4.0 MB、写真 (2 倍) 80.7 MB)。公開済みの zip の 9 ファイルとこの 4 ファイルを
  Deflate の level 3 で試しにまとめると **155,947,651 bytes** (今の zip より +46,014,180 bytes。中身は 320,257,952 bytes)。
  圧縮は Python の zipfile による試算で、`build_trt_pack` (Rust の zip crate、level 3) の値とは少し違い得る。
- パック全体: 約 2.32 GB → 約 2.36 GB (+2%)。新規に取る人の増え方はこれだけ。
- v6.3 のパックの人の更新で取るのは**新しい zip 全体 約 151 MB** (5 個の分を含む)。DLL は取らない (§3.2)。差分だけの zip にすると
  「パックの更新版」の形が 2 つの zip に分かれるので、採らない。
- 展開後のエンジンのフォルダ: 約 236 MB → 約 320 MB。パックのフォルダに残る zip も 約 110 MB → 約 151 MB (今の作りでは展開後も zip を残す。コード)。

---

## 5. ライセンス (利用者の判断が要る)

- 高速汎用: Real-ESRGAN (Xintao Wang)、BSD-3-Clause。今のパックの x4plus・anime6b と同じ作者・ライセンス。
- 写真 (2 倍): 2xNomosUni_esrgan_multijpg (Philip Hofmann / Phhofm)、CC BY 4.0。今のパックのノイズ除去 (1xDeJPG_realplksr_otf、同じ作者・同じライセンス)
  と同じ扱いになる。高画質の追加モデルの NOTICE は「Changes: none」と書いている (ONNX は作者の配布物のまま)。
- エンジンは ONNX を TensorRT で変換したもの。MangaJaNai では利用者が「CC 2(a)(4) の技術的な変更として扱い、NOTICE に変換したことと内容を書く」と
  決めた (§1.948 §6)。
- **今のパックの不足 (既存の事項)**:
  - パックの `NOTICE-NVIDIA.txt` はエンジンの元のモデルの名前を並べるだけで、BSD-3-Clause の著作権表示の再掲、CC BY 4.0 の作者・ライセンス・
    変更の表示が無い (`build_trt_pack.rs` の `NOTICE_NVIDIA`)。写真 (2 倍) を足すと、同じ不足が 1 つ増える。文面は「pack v2」と書いたまま。
  - 高画質の追加モデルの `LICENSE` に、Real-CUGAN の MIT の全文と WTFPL の全文が無い (Astra の R1 の指摘。設計担当は未確認)。
  - 公開文書の「ONNX を変換・変更せずに使用」(`htdocs/mimageviewer/index.html`、`src/ui_dialogs/about.rs`) は、エンジンを配るパックと
    合わない書き方になっている (今の 5 種でも同じ)。
- 提案 (判断は利用者): 新しいタグに `NOTICE-models.txt` を足し、7 つの元のモデルの作者・ライセンス・出どころと「TensorRT のエンジンに変換した
  (TensorRT 10.16.1.11、ONNX Runtime 1.24.2、FP16、sm80 以上のハードウェア互換、入力の形)。重みは学習し直していない」を書く。
  BSD-3-Clause・MIT・WTFPL の全文と CC BY 4.0 の URL を `LICENSE-models.txt` に入れる。`NOTICE-NVIDIA.txt` の「pack v2」を直す。
  `NOTICE-NVIDIA.txt` はエンジンについて「their distribution is governed by the TensorRT supplement's runtime distribution clause」と断定している
  (`build_trt_pack.rs` の `NOTICE_NVIDIA`)。SLA に明示が無いという上の扱いと合わないので、MangaJaNai の先例 (§1.948 §6.1) と同じく、エンジンを
  作った製品と版、実行に要るランタイムを事実として書く形に改める案を添える (判断は利用者)。
  エンジンの再配布そのものの NVIDIA 側の扱いは今のパックのエンジンと同じ (SLA に明示が無い状態のまま、§1.948 §6.1)。
- 2 ファイルを足すと manifest の `notices` が 2 → 4、資産が 21 → 23 個になる。v6.3 のアプリはこのタグを読まないので影響しない (§3.3)。

---

## 6. GPU で行うことと時間

### 6.1 メイン PC (60% の関門の下でよいもの)

| 何を | 道具 | 時間の目安 |
| --- | --- | --- |
| S0 (済み): 2 つのエンジンの作成、配布の 17 DLL での成立条件、出力の差、profile の外の形、小さい入力 | `bench_ai` (プロセス内) | 作成 約 1〜1.5 分 × 2、確認 数分 |
| 段 3: 配布するエンジンを段 1 の道具で空のフォルダに作り直す | 段 1 の開発用の exe | 約 3 分 |
| 段 3: 最終の zip を展開した配布の 17 DLL の環境で、7 種のデシリアライズ・全ノード TensorRT・エンジンのフォルダが変わらないこと (P2-4) | `bench_ai` (プロセス内) | 数分 |
| 段 3: 取得と更新の検証 (ローカルの HTTP サーバー、隔離 data dir。新規の取得、v3 → r2 の更新で DLL を取らないこと、キャンセルで今のパックが Valid のままなこと、`engine_set: 2` が書かれること) | 段 2 の隔離の取得の確認の道具 | DLL の確認 (約 2.2 GB を読む) と zip の展開で数分 (未計測) |
| 段 3: worker 経由で正しく動くか (7 種の全タイルの経路が `trt`、`trt_fallback_dml` が 0、出力が S0 と同程度)。**環境は上の取得・更新の検証で作った隔離 data dir** (`engine_set: 2` が無い `INSTALL_OK` では 2 種が対象にならないため、R2 P2-4) | `bench_ai --backend tensorrt` (worker = 隔離 data dir の `mimageviewer-core.exe`、§1.948 §7.3 と同じ承認の形) | 数分 |
| 関連する GPU テスト | `run-heavy -Gpu` の nextest | 数分 |

### 6.2 速さの計測 (60% の関門の下では測らない)

- 測るもの (P2-7。2 モデルとも、worker 経由の TensorRT と本体の DirectML):
  1. 1 枚目の時間 (worker の起動とモデルの読み込みを含む)。
  2. 定常の時間 (入力 4 枚、warmup 1・runs 3)。
  3. VRAM (worker の CUDA の文脈の分を含む)。
  4. 動画の書き出しの連続処理 (高速汎用は動画の書き出しの既定のモデル。1 本の短い動画で、フレームあたりの時間)。
- 高速汎用は 2026-05 に worker 経由で DirectML とほぼ互角〜遅いとされた (§7 Q3) ので、ここで確かめる。
- 環境は §6.1 の取得・更新の検証と同じく、隔離の取得の確認の道具で `engine_set: 2` を書いた隔離 data dir。
- 場所: サブ PC (RTX 4060 Ti) とサブ PC2 (RTX 3080 Laptop) の両方 (§7 Q4、利用者の決定)。依頼一式は段 2 の後に統括へ送る。
- RTX 3080 Laptop (サブ PC2) での取得から表示までの確認は、どちらの場合も統括へ依頼する。

---

## 7. 利用者の決定 (2026-12-17、統括経由)

利用者の言葉: 「おすすめのとおりで進めてください。ただ４については、サブPCの4060Tiでも図ってもらえますか？環境により違いがあるかもしれないので、
両方ではかっておきたいです」。

- **Q1 ライセンス (§5)**: `NOTICE-models.txt` と `LICENSE-models.txt` を足す (資産は 23 個)。文面の案は設計担当が作って統括へ送り、利用者が見る。
  `NOTICE-NVIDIA.txt` の「pack v2」と runtime distribution clause の断定、公開文書の「ONNX を変換・変更せずに使用」も、推奨どおり事実の記載に直す案を
  同じ文面の案に入れる (最終の文面は利用者の確認の後)。
  - **文面の承認 (2026-12-17、統括経由)**: 利用者の言葉「ライセンスはその文面でOKです。」。[trt-all-standard-1122-notice-draft.md](trt-all-standard-1122-notice-draft.md)
    (127d612ee) の `NOTICE-models.txt`・`LICENSE-models.txt`・`NOTICE-NVIDIA.txt` の改訂をこのまま使う。高速汎用を外す場合は `NOTICE-models.txt` の
    その 1 段を外すだけで、再確認は要らない。段 2 (`build_trt_pack` の NOTICE) でこの文面を入れる。
- **Q2 案内**: 環境設定の TensorRT の欄だけ (§3.2)。起動時の知らせは出さない。
- **Q3 高速汎用**: 速さを測ってから決める。§6.2 の計測で **DirectML より明らかに速くなければ入れず、写真 (2 倍) だけを足す**。測った結果は統括へ送り、
  利用者が確かめる。入れない場合は、固定の表から高速汎用を外し (`engine_set: 2` は 6 種)、zip は 11 ファイル、カタログの高速汎用は `trt_worker: false`
  のまま、`pages.rs` の注記は高速汎用だけについて残す。段 1・段 2 はそれまで 7 種で進め、決まった時点で表と期待値を直す。
  - **決定 (2026-12-18、統括経由): 高速汎用も入れる。** 利用者の言葉「高速汎用もTensorRTに含めてください。通常はAIアップスケールをONにしたまま
    複数画像をみるとおもいますので、1枚だけのケースは稀だと考えています。」。7 種・zip 13 ファイル・`trt-pack-v3-r2` と文言は今のまま。
    根拠の計測 (§6.2、kit-r4、観測はサブ PC = sub-PC Claude、サブ PC2 = sub-PC2 Claude): 定常で TensorRT は DirectML の 1.50〜1.79 倍速い
    (2 台・4 枚の画像のすべて)。1 枚目は worker の起動の分でほぼ同じ (約 1.1〜1.5 秒)。GPU メモリの標本の最大は TensorRT が 56〜94 MiB 多い。
    表は [trt-1122-speed-bench.md](trt-1122-speed-bench.md) の「結果 (2026-12-18)」。§6.2 の 4 (動画の書き出しの連続処理) は測っていない。
- **Q4 速さの計測の場所**: **サブ PC (RTX 4060 Ti) とサブ PC2 (RTX 3080 Laptop) の両方**で、同じ手順・同じ入力で測る。段 2 の後に、2 台分の依頼一式
  (コマンド・エンジン・入力の画像 4 枚・隔離 data dir の作り方) を揃えて統括へ送る。エンジンは**段 3 で作った配布の zip** を使う (その機械で作り直さない。
  配布の zip が Ada (4060 Ti) と Ampere (3080 Laptop) の両方で読めることの確認を兼ねる)。メイン PC では速さを測らない。

---

## 8. 段の分け方

### 段 1 (実装: Codex) — 道具と固定の表。製品の挙動は変えない

- **固定の表** (§2.2): 新しいモジュールに、組み込みの 7 種の (種類、エンジンのファイル名、profile のファイル名 (無ければ None)、既存の 5 種は
  公開済みの bytes / sha256) と、エンジンの組の対応 (`engine_set` 無し → 5 種、`2` → 7 種) を置く。段 1 ではアプリの経路から使わない。
  表と `TRT_WORKER_MODEL_KINDS` (段 1 では 5 のまま) の関係はテストで固定する (表の 5 種 = 今の 5 種)。
- **エンジン作成の道具**: 開発用の `build_mangajanai_trt` を組み込みの 7 種も作れるように広げる (または同じ中身を共有する新しい bin。名前は実装担当)。
  §1.948 §2.3 の検査 (空の出力先・新しいエンジンがちょうど 1 つ・profile 0 か 1・既存のファイルの変化は失敗・EP の設定は本体と同じ関数・
  summary の JSON) をそのまま当てる。出力は `--out/<kind>/`。
  - ONNX は `ModelManager` の解決ではなく `--onnx-dir` の明示のファイルを読み、同一性を確かめる: ダウンロードのモデルはカタログの
    `DownloadIdentity` の SHA-256、埋め込みのモデル (高速汎用・Real-CUGAN) は埋め込みのバイト列の SHA-256 と一致するものだけ (P2-5)。
  - 作ったファイルの名前が固定の表と一致しなければ失敗。
- **`build_trt_pack`**:
  - 入力のエンジンのフォルダ (`--engines-dir`) とパックのフォルダ (`--pack-dir`)、出力先 (`--out`) を受け取る。**`--out` は存在しないか空のフォルダだけ**
    (今は出力先を再帰的に消す。コード。P2-6)。
  - 必須のエンジンは `TRT_WORKER_MODEL_KINDS` ではなく固定の表の 7 種から取る (P2-5)。zip の中身はちょうど 13 ファイル (エンジン 7 + profile 6)。
    形が動的な種類は profile が必須 (P2-4)。名前が表と一致しなければ失敗。既存の 5 種は**公開済みの v3 の zip の中身と bytes / sha256 が一致**
    しなければ失敗。新しい 2 種は、エンジン作成の道具の summary の JSON (`--build-summary`) の bytes / sha256 と一致しなければ失敗 (P2-4)。
  - DLL 17 個と `LICENSE-onnxruntime.txt` は、`--same-runtime-as <v3 の manifest.json>` で指定した manifest の bytes / sha256 と一致しなければ失敗
    (DLL を変えない、の機械的な保証)。
  - `pack_version` は 3 のまま。エンジンの項目に `engine_set: 2`。NOTICE は Q1 の決定に従う (決まるまで段 1 では今の文面のまま、新しいファイルも足さない)。
  - 形が動的か固定かは固定の表の `profile_filename` (有無) を正本にし、`DYNAMIC_SHAPE_MODELS` / `FIXED_SHAPE_MODELS` は廃止する
    (実装で二重の定義をなくした。独立レビューで妥当と判断された。R0 の「2 つを足す」から変更)。
- テスト: 偽のフォルダで、名前の表との照合・13 ファイルちょうど・profile の必須・既存 5 種の bytes の照合・新しい 2 種の summary との照合・
  DLL の照合・`pack_version`・`engine_set`・`--out` が空でないときの拒否。`build_trt_pack.rs` の既存のテスト (必須のエンジンが
  `model_uses_trt_worker` の種類と一致する、の検査など) を表に合わせて改める。

### 段 2 (実装: Codex) — アプリ

- カタログ (§2.1)、固定の表を使う経路の述語・判定の結果の cache (§2.2)、worker の確認 (§2.3)、取得先のタグ・`engine_set` (§3.1)、
  更新の形の取得・取得の画面の持ち主・`.partial` の名前・進捗の分母 (§3.2)、UI の文言・大きさの表記 (§2.4)。
- **隔離の取得の確認の道具** (P2-6): 開発用 (`dev-tools`) の bin。`--data-dir` (既定の `%APPDATA%\mimageviewer` と同じなら拒否) と
  `--base-url` (`http://127.0.0.1:<port>/` だけを受け付ける) を取り、新規の取得と更新を製品と同じ関数で行う。data dir の隔離の判定は
  `build_mangajanai_trt.rs` の `isolated_data_dir` (実際の data dir を確定し、既定のプロファイルの別の表記・その下・junction も拒否する) を共有する。`test_trt_install` は `data_dir::init()` を
  呼ばず本物の `INSTALL_OK` に触れ得るので、段 3 の確認には使わない (直すか、新しい道具に置き換えるかは実装担当)。
- 取得の画面の文言 (R3 P3-1): 確認の画面と完了の画面を新規の取得と更新で分ける。新規の取得の完了は今の「TensorRT が有効になりました」、
  更新の完了は「パックを更新しました」と、TensorRT を選んでいれば 2 つのモデルも TensorRT で動くこと (保存されたバックエンドは変えない)。
  確認の画面の「インストール後、TensorRT が次回起動時から…」と `trt_install.rs` の先頭のコメントの「次回起動時から」は今の作り (その場で有効化) に合わせて直す。
- テスト (P2-8):
  - 述語: 7 種 × `engine_set` (無し / 2 / 知らない値) × ファイル (ある / エンジンが無い / profile が無い) × パックの状態 × バックエンド。
  - エンジンの組が 2 つを含まないとき、2 つで worker を起動しない (`request_route` が `model outside pack` 相当で DirectML を返し、lifecycle が
    `Starting` にならない)。`Eligible` で組み込みの worker 対象モデルの cache が空のとき、`request_route` が `inner` を離して計算し、取り直してから `Starting` への遷移を判定する (終端の状態・DirectML の利用者・組み込みでないモデルでは計算しない)。
  - cache: epoch が変わった後の古い結果を入れない。`Attached` のとき `route_generation` の答えが `request_route` と食い違わない。
    更新の完了で worker の状態と保存されたバックエンドが変わらない。lifecycle の偽の factory にエンジンの状態を注入できるようにする。
  - worker の確認: 表のファイルが無いとき、ORT のセッションを作る前に型つきの失敗を返す。
  - 取得: 更新の形で `INSTALL_OK` を始めに消さない・DLL の SHA-256 が違えば何も変えずに失敗・今使える種類のエンジンの SHA-256 が違えば何も変えずに失敗・
    適用で今使える種類のファイルを書かない・キャンセルの後も `Valid` で `engine_set` が古いまま・適用に入った後のキャンセルで成功が消えない・
    `.partial` の名前に SHA-256 が入り別の SHA-256 の途中のファイルを使わない・不正な `sha256` (短い・16 進でない) で失敗し何も消さない・
    始めの状態の照合 (新規の取得で `Valid`、更新で `Valid` でない) で失敗する・zip の照合 (4) が違えば適用に入らない・同じ SHA-256 の zip が
    すでにあれば取らない・`common` の旧い形の `<name>.partial` を続きとして使い、zip と notices の旧い形は使わずに消す。
  - 環境設定: 新規の取得中に環境設定を開き直し、取得の成功の後に別の項目を変えて OK を押しても TensorRT のまま (R3 P2-1)。その画面でバックエンドを
    変えていた場合はその値になる。更新の成功では保存された値と編集値が変わらない。更新を始める前から環境設定で TensorRT を選んで OK を押していない状態で
    更新しても、その編集内容が残る (R4 P3-1)。更新の案内の 2 つの文言の出し分け (古いパック / `engine_set: 2` でファイル不足、R4 P3-2)。
  - 取得の画面: 進捗が 64 件より多く残ったまま thread が終わっても、戻り値の成功を受け取って成功の後の処理を行う・閉じた後に成功しても成功の後の処理を行う・
    終わりの結果を処理するまで `TrtInstallState` が残り、その間の削除・取得・更新の要求はその場で断られ印が消える・成功で開いている環境設定の状態が直る。
  - cache の epoch: 5 種の計算を途中で止め、更新の完了で 7 種を入れた後に古い計算を終えても 7 種のまま (R2 P1-1)。`request_route` が待ちの間に
    cache が置き換わったとき、新しい集合で経路を決める。
  - `TRT_WORKER_MODEL_KINDS` と固定の表とカタログの一致。v6.3 の `INSTALL_OK` (`engine_set` 無し) での `Valid` と 5 種。
  - 既存のテストを改める (Astra の R1 の列挙): `model_catalog.rs` の `trt_worker` の期待値と `nomosuni_catalog_contract_and_automatic_exclusion`、
    `first_request_950_tests.rs`、`trt_worker_lifecycle.rs` のテスト、`tensorrt_builder.rs`、`mangajanai_addon/tests.rs`、`build_trt_pack.rs`、
    `bench_ai/footprint.rs`、`remote_ipc/container_route_generation_tests.rs`、`trt_model_source.rs` のテスト。
- 文書・スクリプト (P2-9): `docs/tensorrt-pack-distribution.md` (「`realesr_general_v3` を含めない理由」の節・`--tensorrt-build` のループ)、
  `docs/tensorrt-pack-release-notes.md`、`docs/release-checklist.md`、`docs/tensorrt-worker-lifecycle-plan.md`、`tensorrt_pack.rs` の版の説明、
  `build_trt_pack.rs` の除外のコメント、`tensorrt_builder.rs` のコメント、`preferences.rs` の「再起動」のコメント、`scripts/upload-trt-pack.ps1`
  (固定のタグと 21 個の資産)、`htdocs/mimageviewer/index.html` と `manual/settings.html` の TensorRT の大きさ・対象のモデルの記述
  (Q1 で決まる「変換・変更せずに使用」の文言は Q1 の後)。

### 段 3 (ClaudeCode) — エンジンと配布物 (公開はしない)

- 段 1 の道具で 2 つのエンジンを空のフォルダに作る。名前が表と一致することを確かめる。
- 公開済みの v3 の zip の 9 ファイルとあわせて `build_trt_pack` で `dist/trt-pack-v3-r2/` を作る。
- **最終の zip の検証** (P2-4): `dist/trt-pack-v3-r2/` の zip を配布の 17 DLL だけの隔離の環境に展開し、7 種すべてで §1.1 の成立条件 1〜3 を確かめる。
- §6.1 の取得・更新の検証 (隔離の取得の確認の道具) で作った環境で、worker 経由の確認を行う。
- DLL の trim の再検証 (`scripts/trim_dlls_v2.sh`、6 モデル固定・古い bench の出力の形に依存) はこの項目では行わない (DLL を変えないため)。
  `tensorrt-pack-distribution.md` の `--tensorrt-build` のループの記述を 7 種に直すときは、このスクリプトが古いままであることを書き添える。
- §6.1 の確認と、§6.2 の速さの計測 (統括経由)。サブ PC2 の確認 (統括経由)。
- `tensorrt-pack-distribution.md` に r2 の作り方と公開の手順を書く (公開は利用者の了承の後、公開担当)。

### 公開 (利用者の了承の後、統括)

- タグ `trt-pack-v3-r2` (仮) の Release を作り、`dist/trt-pack-v3-r2/` の 21 個 (Q1 で足すなら 23 個) を上げる。
- 公開の後、公開 URL から manifest と zip を取り直し、`pack_version`・`engine_set`・zip の sha256 が手元と一致することを確かめる。
  v6.4 の公開より前に上げる (v6.4 の取得先になるため)。

---

### 段 2a 実装記録 (2026-12-17、検証は設計担当の runner 待ち)

- カタログは 7 種の worker 対応能力を表し、実際の経路は `BuiltinEngineSet`
  (`engine_set` と `usable_kinds`) で判定する。固定名の stat のみで、ハッシュは読まない。
- lifecycle に独立した epoch 付き cache を置いた。`pack_updated` は取得側が計算した結果を
  置き換える公開入口で、backend / revision / pool を変更しない。UI 用の読取入口は
  `builtin_engine_set`、背景計算の依頼は `request_builtin_engine_set`。段 2b で接続する。
- `request_route` は待ちから戻るたびに cache を読み直す。空なら lock を離して計算する。
  `run_attempt` も lock 外で計算し、更新より前の結果は epoch 比較で捨てる。
- worker のセッション生成・再生成の前に固定名の engine / profile を確認し、欠ければ
  `AiError::BuiltinTrtEngineMissing` を既存の `CommandRejected` 応答へ渡す。
  開発用の in-process 経路にはこの確認を追加していない。
- 組合せ・epoch・待機中の置換・背景計算の一本化・worker の型付き失敗・Remote の経路世代の
  回帰テストを追加した。cargo / 製品 exe / bench / GPU の実行、コミットは実施していない。

### 段 2b 実装記録 (2026-12-18、cargo・実行確認は設計担当の runner 待ち)

- 取得は `start_install(target_sm_x10, InstallOperation::{Install, Update})`。
  `InstallHandle::is_finished()` は join せず終了だけを観測する。終了後も進捗が残り得る。
  段 2c は進捗を読み切り `take_result()` を一度受け取る。
  正本は thread の戻り値 `InstallOutcome::{Success, Cancelled, Failed(String)}`。
  成功は `InstallSuccess::Installed` / `Updated(BuiltinEngineSet)` で、`operation()` も提供する。
  spawn 失敗・終了済み thread・消費済みを `InstallWorker` で所有し、重複消費しない。
  旧 UI 用の `Done` / `Error` 通知は互換用に残した。これによる完了の判定は段 2c で外す。
- 更新は `CheckingRuntime` → 必要な取得だけの `ManifestFetched` / ファイル進捗 →
  `CheckingEngines` → `ApplyingUpdate`。0 bytes なら取得段のイベントを送らない。
  runtime / 使用可能な engine の照合までは既存の最終ファイルと `INSTALL_OK` を変えない。
  適用の関数は利用者のキャンセルトークンを受け取らず、使用可能な種類には書かない。
  最後の `INSTALL_OK.tmp` → `INSTALL_OK` は先に消さず `fs::rename`。
  まれな失敗はログ + 終了結果のエラー。回復処理や worker の停止・再起動を足していない。
- manifest の全資産名・SHA-256 を最初に検証する。SHA は小文字に正規化し、途中の名前は
  `<name>.<sha16>.partial`。同じ SHA の最終・途中ファイルは取得しない。
  旧形式の引継ぎは common のみ。旧形式の notices / zip は消し、他の SHA の途中ファイルは
  指定された厳密な名前だけを消す。更新の runtime 照合に失敗したときはこれも行わない。
- 取得先の定数は実際には `tensorrt_installer.rs` にある (指示の `tensorrt_pack.rs` には無い)。
  そこを `trt-pack-v3-r2` に変えた。アップロードの一覧は DLL 17 + zip 1 + manifest 1 + notices 4 = 23。
  承認済みの 2 文書のコードブロックをそのまま定数にし、NVIDIA の承認済みの箇所だけを改訂。
  `LICENSE_ONNXRUNTIME` は HEAD と同じ。既存 `check_same_runtime` は元から ORT ライセンスだけを
  照らすので実装変更不要。旧 2 notices / 新 4 notices の回帰テストを足した。
- 隔離ツールは `probe_trt_pack` (`dev-tools`)。旧 `test_trt_install` も同じ実装を include する形に
  置き換えた (`manual-e2e` から `dev-tools` に変更)。`--data-dir` / `--base-url` / `--mode` は必須。
  `build_mangajanai_trt` の隔離判定を `dev_tool_paths` に共有し、本物の既定 profile とその子を拒否する。
  portable feature では exe 隣の data も拒否する。URL は `http://127.0.0.1:<port>/` だけ。
  GPU の検出や DLL の読み込みはせず、同じ取得処理を使う。終了結果・更新後の種類・INSTALL_OK・状態を表示する。
  キャンセルは任意の `--cancel-after-ms <n>` で確認できる。取り消し・失敗は exit 1、成功は exit 0。
- 段 3 の手順: `dist/trt-pack-v3-r2/` で `python -m http.server 8000 --bind 127.0.0.1` を起動し、
  開発用 bin に `--data-dir <隔離先> --base-url http://127.0.0.1:8000/ --mode install` を渡す。
  公開済み v3 の隔離した複製は `--mode update` で同じ取得先へ向ける。
  この作業ではサーバー、製品 exe、bench、GPU、ネットワーク、cargo、補助レビューを実行していない。
  UI は新規取得の引数と新しい進捗 variant を受け入れる最小変更だけ。環境設定・App の接続は段 2c。

検証の引継ぎ (未実行、features は `dev-tools`、portable の組合せも既存の runner 方針で確認):

```powershell
cargo nextest run -p mimageviewer --features dev-tools --lib -E 'test(ai::tensorrt_installer::) | test(ai::tensorrt_pack::) | test(dev_tool_paths::)'
cargo nextest run -p mimageviewer --features dev-tools --bin build_trt_pack --bin build_mangajanai_trt --bin probe_trt_pack -E 'binary(build_trt_pack) | test(builder_rejects_default_data_dir_spellings_and_descendants) | test(probe_trt_pack_requires_isolated_explicit_arguments)'
```

新しいテスト名 (`ai::tensorrt_installer::update_tests`):

- `update_keeps_install_ok_during_preparation_and_promotes_legacy_five_to_seven`
- `update_runtime_hash_mismatch_changes_nothing`
- `update_usable_engine_or_profile_mismatch_never_applies`
- `update_cancel_preserves_valid_legacy_pack_and_staged_resume`
- `update_apply_ignores_late_cancel_and_never_writes_usable_engines`
- `update_repairs_set_two_missing_profile_and_skips_identical_unusable_engine`
- `update_zip_hash_or_file_inventory_mismatch_never_applies`
- `update_reuses_verified_zip_final_or_partial_and_zero_download_skips_fetch_phase`
- `install_writes_manifest_engine_set_two_and_four_notices`
- `operation_rechecks_starting_status_before_manifest_or_mutation`
- `invalid_manifest_hash_fails_without_removing_sentinel_or_partials`
- `sha_partials_discard_only_other_exact_hash_names_and_migrate_common_only`
- `common_legacy_partial_never_overwrites_existing_sha_partial`
- `acquisition_legacy_resume_is_common_only_and_never_uses_other_sha_prefix`
- `update_requires_engine_set_two_and_accepts_uppercase_hashes`
- `install_handle_takes_success_once_even_after_cancel_with_unread_progress`

追加した残りのテスト:

- `dev_tool_paths::tests::isolated_data_dir_rejects_default_spellings_and_descendants`
- `dev_tool_paths::tests::local_pack_base_url_accepts_only_numeric_ipv4_loopback_root`
- `probe_trt_pack_requires_isolated_explicit_arguments`
- `pack_notices_match_approved_draft_code_blocks`
- `pack_same_runtime_accepts_four_notices_against_legacy_two`

既存の `builder_rejects_default_data_dir_spellings_and_descendants` は共有した判定へ接続。
`pack_base_url_uses_env_when_set` は override が許される debug ビルドだけを対象にした。
承認文面の一致 (末尾 LF を含む)、ORT ライセンスの HEAD との同一性、アップロード一覧の
23 個・重複なし・DLL 17 個・ASCII だけは文字列の静的照合で確認済み。型検査・整形・Rust テストは未実行。

#### 段 2b 修正 1 (2026-12-18、独立レビュー r1 対応。runner 検証待ち)

- レビュー `trt-1122-stage2b-review-r1.md` を全文読了。P1-1・P2-1・P2-2・P3-1・P3-2 を採用。
- P1-1: 開発ツールの隔離判定で、存在する禁止先は実体も比較する。文字列で禁止される指定は先に拒否し、
  存在しない禁止先は実体化せず、既定 profile の内容は列挙しない。`tensorrt` / `tensorrt-engines` の既存配下は
  ファイルも含めて実体が隔離先内にあることを確認する。内部リンクは許容し、訪問済み集合で循環を避ける。
  `build_mangajanai_trt` の明示的な出力先も禁止先との比較と配下の逸脱検査を通す。製品の通常経路は変更しない。
  junction テストは一時フォルダだけを使用し、`cmd /D /C mklink /J` の失敗を assert する (黙って skip しない)。
  後始末は junction 自体だけを `remove_dir` し、再帰削除しない。
- P2-1: 新規の `engine_set: 2` も、更新と共有した固定表のファイル一覧を照合する。
  13 件の不足・余分・重複・ディレクトリ項目は失敗し、INSTALL_OK を書かない。
  新規では展開ループで各名前を一度検査し、二重の展開をしない。
- P2-2 / agy 補足: 下書き作成と公開案内の双方に `--prerelease --latest=false`。
  Release の照会は `gh api --include` の HTTP status と JSON の `draft` (isDraft 相当) を使う。
  明示的な 404 だけを不存在と扱い、その他の失敗・不明な結果は中止する。公開済みなら削除案内を表示しない。
  ASCII のみ、Windows PowerShell 5.1 のパーサーでエラーなし (通信やスクリプト本体は実行していない)。
- P3-1: 開発ツールの明示的なローカル取得だけ `ureq` の redirects を 0 にし、manifest / 資産の 3xx を拒否する。
  製品の GitHub Releases 向けは従来の追従設定を維持する。
- P3-2: `test_trt_install` を `manual-e2e` に戻し、UAC installer detection の旧趣旨のコメントを復元した。
  共有モジュールと隔離入口は `dev-tools` / `manual-e2e` のどちらからも利用可能にし、旧名単独 feature でも成立させる。
  `probe_trt_pack` は引き続き `dev-tools`。
- レビュー補足: §3.2 の「失敗時も 5 種のまま」は旧パックからの更新についての記述。
  既に `engine_set: 2` の欠損修復では、停止までに修復されたファイルに応じて利用可能な種類が変わる。
  まれな失敗について回復機構は追加しない。

追加テスト (未実行):

- `dev_tool_paths::junction_tests::isolation_rejects_pack_and_nested_engine_junction_escapes`
- `dev_tool_paths::junction_tests::isolation_rejects_physical_target_of_forbidden_profile_junction`
- `dev_tool_paths::junction_tests::isolation_allows_internal_junction_but_rejects_builder_output_escape`
- `ai::tensorrt_installer::update_tests::install_set_two_rejects_legacy_missing_extra_and_duplicate_zip_entries`
- `ai::tensorrt_installer::update_tests::acquisition_rejects_redirect_response_statuses_without_network`
- `ai::tensorrt_installer::update_tests::upload_script_preserves_prerelease_and_lookup_safety_contract`

runner の指定 (Windows、features `dev-tools`。junction は各テストの一時領域だけに作成):

```powershell
cargo nextest run -p mimageviewer --features dev-tools --lib -E 'test(dev_tool_paths::) | test(ai::tensorrt_installer::)'
cargo nextest run -p mimageviewer --features dev-tools --bin probe_trt_pack --bin build_mangajanai_trt -E 'test(probe_trt_pack_requires_isolated_explicit_arguments) | test(builder_rejects_default_data_dir_spellings_and_descendants)'
```

旧名の feature 単独での型確認は runner 側で `cargo check -p mimageviewer --features manual-e2e --bin test_trt_install`。
この修正では cargo / exe / GPU / ネットワーク / 補助レビュー / コミットは実施していない。

#### 段 2b 修正 2 (2026-12-18、独立レビュー r2 対応。runner 検証待ち)

- レビュー r2 を全文読了。P1-1 / P2-1 / P2-2 / P3-2 を修正。
- 書き込み先の棚卸し: builder は `logger::init()` により `logs/mimageviewer.log` と `.prev`、
  ローテーション先 `.bak` / `.bakN` を書く。logs 全体とファイル symlink を隔離検査に追加。
  ORT 初期化の TensorRT 不成立時は、builder が fallback を拒否する前に data dir 直下の
  `onnxruntime.dll` / `onnxruntime_providers_shared.dll` / `DirectML.dll` を展開し得る。
  それぞれの `.tmp` / `.sha256` / `.sha256.tmp` も同じ隔離検査に含めた (portable では DLL 展開なし)。
  成功時の engine / profile と build-summary は空検査済みの `--out` 配下。
  `tensorrt` / `tensorrt-engines` は従来の検査を維持する。
  probe と旧名は logger を初期化せず、`logger::log` は未構成ならファイルを開かず戻る。
  これらは pack 資産・途中ファイル・INSTALL_OK・engine のみを書き、settings / DB は開かない。
  builder も settings / DB を開かず、perf の初期化も行わない。
- `Isolation` が禁止先の論理・実体の比較キーを一度だけ計算する。builder は data dir と out の両検査に
  同じ snapshot を渡し、走査では比較だけ。out は自身の実体と禁止先を照合した後、非空なら直ちに拒否する。
- Release は認証済み `gh api --paginate repos/<repo>/releases --jq .[]` の全ページを取る。
  1 行 1 JSON として PowerShell 5.1 で読み、失敗・不正 JSON / 必須項目・同タグ複数は中止。
  完全一致は Ordinal で比較し、公開済み / 下書きは変更せず中止 (下書きは id を表示)。
  全ページ成功で一致なしの場合だけ作成へ進む。prerelease / latest=false は維持。
- 新規・更新で共通の `checked_engine_archive` を通す。EOCD の生の総項目数 (ZIP64 の場合は
  locator が指す ZIP64 EOCD の総項目数) と zip crate が名前を畳んだ後の len を比較し、不一致を拒否。
  13 正規項目 + 14 番目の同名項目でも拒否する。名前の表と単一展開の既存検査は維持。
- P3-1 は利用者指示により割り切り: 自分で作った隔離先で使う開発ツールについて、意図的に作った
  ファイルのハードリンクは検出しない。DLL 配布用の読み取りハードリンクにも制限を足さない。

追加テスト (未実行):

- `isolation_rejects_logs_junction_before_logger_can_write` (junction 作成失敗は失敗として扱う)
- `isolation_rejects_log_file_and_fallback_dll_symlinks` (権限不足の場合だけ明示して skip)
- `isolation_reuses_forbidden_snapshot_and_rejects_nonempty_output_before_walk`
- `install_and_update_reject_thirteen_valid_entries_plus_duplicate_fourteenth`
- `engine_archive_entry_count_supports_zip64_eocd`

変更テスト: `upload_script_preserves_prerelease_and_lookup_safety_contract` を全ページ照会に更新。
`isolation_allows_internal_junction_and_rejects_nonempty_builder_output` は旧 output escape テストの意図を
即時の非空拒否へ変更して改名した。

runner (Windows、features `dev-tools`):

```powershell
cargo nextest run -p mimageviewer --features dev-tools --lib -E 'test(dev_tool_paths::) | test(ai::tensorrt_installer::)'
cargo nextest run -p mimageviewer --features dev-tools --bin probe_trt_pack --bin build_mangajanai_trt -E 'test(probe_trt_pack_requires_isolated_explicit_arguments) | test(builder_rejects_default_data_dir_spellings_and_descendants) | test(builder_output_must_be_empty_including_non_engine_files)'
```

cargo・exe・GPU・ネットワーク・補助レビュー・コミットは実施していない。Rust 型検査・テスト・整形は runner 待ち。

#### 段 2b 修正 3 (2026-12-18、独立レビュー r3 対応。runner 検証待ち)

- r3 を全文読了。利用者の指定に従い、汎用の EOCD 探索を廃止し、配布 zip の形を限定した。
  `archive.comment()` と ZIP64 comment は空だけを許容。EOCD は末尾の固定 22 bytes に限定し、
  シグネチャ・コメント長 0・ディスク番号 0・ディスク別と総項目数の一致を確認する。
  ZIP64 は直前 20 bytes の locator (単一ディスク) が指すレコードを読むだけにし、
  44 bytes の宣言長 / 合計 56 bytes のレコードと locator の位置、両ディスク番号と両項目数を照合する。
  ZIP64 の項目数と、sentinel でない通常 EOCD の項目数も照合する。
  central directory の開始位置は crate と一致し、その終端が固定 footer の開始位置と一致することを確認。
  その上で従来の raw 項目数 / `archive.len()` 比較を行う。後方探索や別候補への fallback は追加しない。
- `build_trt_pack::write_engine_zip` と依存 zip 2.4.2 の writer をソースで確認した。
  新規作成した writer にコメントを設定せず、13 項目を Deflate level 3 / `large_file(true)` で出力する。
  `large_file(true)` は項目ごとの ZIP64 extra field であり、それ自体では ZIP64 EOCD を作らない。
  writer の ZIP64 footer 条件は項目数 > 65535、central directory の開始位置またはサイズ > 32-bit の上限、
  または ZIP64 comment の指定。現行の約151 MB・13項目の配布想定は通常 EOCD、コメントなし・末尾22 bytes。
  将来 ZIP64 footer が必要な容量でも、writer は長さ44・単一ディスク・件数一致・直後locatorの形を出す。
  今回の限定形との前提の食い違いは見つからなかった (実際の配布物生成はしていない)。
- 既存 `pack_zip_contains_exact_thirteen_table_paths` に writer 出力のコメントなし・通常 EOCD・
  件数13・ディスク番号・central directory 終端の検査を追加した (既存どおり non-portable テスト)。
- upload の stdout / stderr は `test-tools-common.ps1` と同じ `New-Object System.Text.UTF8Encoding($false)`
  を ProcessStartInfo に明示。スクリプトは ASCII のまま。Release の照会方式は変更していない。

追加テスト (未実行):

- `engine_archive_accepts_comment_free_thirteen_entry_distribution`
- `engine_archive_rejects_comments_trailing_data_and_disk_count_disagreement`
- `engine_archive_rejects_zip64_length_location_counts_and_comments`

変更テスト:

- `engine_archive_entry_count_supports_zip64_eocd` (fixture 作成を共有 helper に整理、正常 ZIP64 を引き続き受理)
- `upload_script_preserves_prerelease_and_lookup_safety_contract` (stdout / stderr の UTF-8 明示を確認)
- `pack_zip_contains_exact_thirteen_table_paths` (上記の配布形を確認)

削除したテストはなし。後方 EOCD 探索を前提とするテストも従来なかった。
runner (features `dev-tools`、builder テストは portable を付けない):

```powershell
cargo nextest run -p mimageviewer --features dev-tools --lib -E 'test(ai::tensorrt_installer::)'
cargo nextest run -p mimageviewer --features dev-tools --bin build_trt_pack -E 'test(pack_zip_contains_exact_thirteen_table_paths)'
```

Rust の型検査・テスト・整形は runner 待ち。cargo / exe / GPU / 通信 / 補助レビュー / コミットは実行していない。

### 段 1・段 2a のレビュー記録 (2026-12-18)

- 段 1 (`d8d1086b5` と修正 `5453f796d`・`0809f26f4`・`88bfb46e8`): 独立レビュー (Astra) の 4 回目で ACCEPT。途中で直したもの: `--same-runtime-as` の必須化、
  検査をすべて書き出しの前に済ませる、build-summary のタイルと ONNX の照合、エンジンの出力の場所の検査、PE の検査へのパスを JSON の環境変数で渡す
  (Windows PowerShell 5.1 の `@(ConvertFrom-Json ...)` が配列を 1 要素に包むことは設計担当がメイン PC で文字列だけで確かめた)、portable の feature での
  テストの扱い。第 3 の意見 (agy) は 6 件 (P2 3・P3 3)、うち Astra と重ならない P2 2 件 (タイル・ONNX の照合、書き出しの順) はどちらも事実。
- 段 2a (`a79240af1` と修正 `2fb146b89`・`a9261cb0f`・`0535807f6`): 独立レビューの 1 回目で ACCEPT (P3 3 件)、再レビューで ACCEPT (P3 1 件は文書の記述で、
  この記録と同時に直した)。第 3 の意見 (agy) は P2 2・P3 2 で、`request_route` が状態を見る前に計算していた点・明示の再起動で cache を空にしない点・
  `PackUnavailable` の回帰テストが無くなった点・`pack_updated` の起こし漏れはどれも事実と判断して直した。
- パックが無いときの振る舞いの変化: 組み込みのモデルの遅い要求は `Disabled(PackUnavailable)` にせず `Eligible` のまま DirectML を返す (判定の結果が空)。
  環境設定の表示・通知・Remote・パックの取得の後の遷移に利用者に見える変化は無い (独立レビューの判断)。明示の選択と MangaJaNai の要求では今までどおり
  `Disabled(PackUnavailable)` になる。

### 段 2c 実装記録 (2026-12-18、runner検証待ち)

- 取得画面は終了threadの残りの進捗を読み切り、`take_result()` の結果だけを一度処理する。
  閉じる操作はキャンセル依頼とし、処理後に閉じる。閉じる操作後の成功も新規有効化/更新cache置換へ渡す。
- 取得/更新/削除の要求は画面ownerがある間に消費して拒否する。更新では環境設定を閉じず、保存値・編集値を変えない。
  新規成功だけ、開いた時点からbackendを変えていない編集値をTensorRTへ追従させる。
- 環境設定はlifecycleの結果だけで7種/旧パック/不足を表示する。結果待ちは案内なし。
  成功後の有無・cacheは即時反映、使用量は背景取得。既存の同期表示初期化は再利用しない。
- 配布物の実測で新規約2.36 GB・更新約151 MBへ統一。about/製品ページでモデル変換とNOTICE/LICENSEを案内。
- headless10関数・新規snapshot6関数を追加。Rust・整形・画像の生成/比較は未実行。
  カード検査61件/違反0、diffの空白検査は成功。cargo・製品exe・GPU・通信・補助レビュー・コミットは実施していない。
- 全変更ファイル、テスト名/runner filter、公開文書とUI文言の変更前→変更後、判断は
  [段2c引継ぎ](trt-1122-stage2c-handoff.md) に記録した。

## 9. 範囲外で見つけたもの (統括へ報告し、この項目では直さない)

- 削除 (`uninstall_trt_pack_now`) の待ちが、バックエンドの切り替えをまたいで残る古い世代の pool の終了を待たない (Astra の R1 P1-2)。
  更新はこの経路を使わないが、削除そのものの既存の問題として残る。
- 環境設定を開くとき、UI の thread でパックのフォルダとエンジンのフォルダの大きさを再帰的に数えている (`preferences.rs` の `dir_size_bytes`、コード)。
  UI の thread の同期 I/O (CLAUDE.md の規則) に当たる既存の問題。
