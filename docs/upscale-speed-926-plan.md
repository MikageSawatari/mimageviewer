# §1.926 AI アップスケールの GPU 処理と転送の高速化 — 内容確認と設計

- 状態: **2026-11-28 利用者決定: 段 0 (縮小版) + 段 1 だけを進める。段 2〜4 と作者への問い合わせは行わない (§10)。**
  段 0 (縮小版) の計装と比較用コード、段 1 の本体 CPU 側の変更を実装、収録版未定。
  段 1 のビルド・テスト・実機計測は未確認。
  作者への問い合わせはしていない (§7 の下書きは未送信のまま記録として残す)。
  速度の計測はサブ PC・サブ PC2 で行う (§9 の 12)。§1.925 (MangaJaNai モデル) は別セッションで設計中で、本書はモデルの追加を扱わない。
- 正本の項目: [backlog-on-hold.md §1.926](backlog-on-hold.md)。関連する既存設計:
  [TensorRT worker](tensorrt-worker-design.md)・[TensorRT のライセンス](licensing-tensorrt.md)・
  [TensorRT pack の配布](tensorrt-pack-distribution.md)・[補正と AI](preset-and-adjustment.md) §3.2・§7。
- 作成: 2026-11-28 (ClaudeCode Opus 5.5 / high)。独立レビュー (Codex gpt-6.1-sol / xhigh) は R3 で未解決の指摘なし、記録は §11。

## 0. 結論の要約

1. **今の TensorRT 経路で一番大きいのは worker の `session_run` (転送とランタイムの固定費を含む、約 7 割)**。
   次が、worker の応答を待つ間以外に本体の推論スレッドで使っている時間 (約 15%。共有メモリからの受け取り
   コピーと変換が主と推定、送信の待ちと進捗通知も含む)、その次が推論後の「累積バッファから画像への変換」
   (約 6%)。worker 内のその他の処理は 2% 程度 (§2)。ただし今の計装では区間の境界が揃っておらず、
   **この割合は「写真 (質感保持)」1 例の条件付きの見積もり**で、段 0 の計装で確かめる。
2. 公開されている libaji の作者の計測 (RTX 4090、別モデル・別条件) では、libaji 自身の TensorRT 経路と
   mIV の今の速度は 1 メガピクセルあたり近い水準で、作者の独自 CUDA カーネル (ESRGAN 系) は TensorRT 経路の
   約 1.6 倍と記載されている。条件が違うため、両者の差の原因を mIV の側で特定したわけではない。
   独自カーネルは実験的な位置づけで、移植・同梱には作者の許諾が要る。GPU 内のタイル分割・結合や転送の
   削減で mIV がどこまで短くなるかの上限は、段 0 で session_run の中身を分けるまで言えない (§2.5・§3)。
3. 推奨は、**段 0 (計装) → 段 1 (本体 CPU 側の直列部分を外す小さな修正、配布物の変更なし、DirectML にも効く)**
   を先に行い、計測結果を見てから、段 2 (worker の I/O binding)・段 3 (エンジンの作り直しを伴う変更)・
   段 4 (libaji の独自カーネル) を個別に判断する形 (§4)。段 1 の見込みは TensorRT の重いモデルで
   1 枚あたり約 15% の短縮、DirectML で約 5%、軽量モデル (高速汎用) はブレンドが律速なら 2 割以上 (どれも条件付きの見込みで未計測)。
4. 利用者に決めてほしい点は §10 (方式・作者への問い合わせの要否・最初の段の範囲)。

## 1. 範囲と前提

- 対象: 静止画の AI アップスケール (`src/ai/upscale.rs`) と、それを使うデノイズ・動画アップスケール・
  Remote の経路。どれも `upscale_with_timings_impl` を通るので、同じ修正が全員に効く。
- 対象外: モデルの追加 (§1.925)、モデルの自動選択、MI-GAN、3D 写真。
- 守ること: 出力画像の画素値 (段 1 は完全一致、段 2 以降は許容差を決めて比較)、タイル境界の継ぎ目、
  キャンセル、TensorRT worker の lifecycle (§1.243 の typed owner)、DirectML へのフォールバック、
  VRAM の上限、UI スレッドで同期処理をしないこと。
- 観測の出どころ (CLAUDE.md「観測の出どころを落とさない」): 本書の数値は次の 4 種だけを使い、各所に出どころを書く。
  - **[利用者 perf]** 利用者のメイン PC (RTX 4090) で 2026-11-27 に記録された
    `%APPDATA%\mimageviewer\logs\perf_events*.jsonl` の `ai/upscale_*` と `fs/final_composite_build`、
    同じ時期の `mimageviewer.log` の `[TRT-pool] infer breakdown (sampled)`。モデルは「写真 (質感保持)」
    (`UpscaleNmkdSiax4x`)、経路は TensorRT worker (タイル 256)。
  - **[CPU 単体]** エージェントがメイン PC で実行した製品外の再現プログラム。`upscale.rs` の
    `compute_tiles` / `extract_tile` / `build_tile_output` / `blend_tile` をそのまま複製し、推論の代わりに
    固定の配列を使って CPU 側の各処理だけを測った (GPU は使っていない、製品は起動していない)。最終変換は
    アルファと `Color32` の生成を省いた近似 (不透明の 4 byte を作るだけ)。出力の受け渡しのコピーは worker 側の
    書き込みと本体側の読み出しの 2 方向を合わせて測っており、本体だけの費用ではない。
  - **[既存文書]** [tensorrt-worker-design.md](tensorrt-worker-design.md) の Phase 3 の測定 (2026-04〜05)。
  - **[libaji 作者]** libaji (`the-database/animejanai-inference`、`5d2aa649`) に作者が載せている
    `experimental/native-more/README.md` と `experimental/native-more/gpus/rtx4090.txt` の数値。
    mIV と同じ条件で測ったものではない。

## 2. 現状の時間の内訳

### 2.1 処理の段 (TensorRT worker 経路)

```
[AI job thread]                                   [worker process]
 to_rgb8 / アルファの Lanczos (透過画像のみ)
 detect_scale (初回だけ、本体の DirectML セッションで 1 回推論)
 累積バッファ確保 (出力 1px あたり f32×4 = 16 byte)
 for tile:
   extract_tile (u8 → f32 NCHW、端はゼロ詰め)
   入力 shm へ memcpy (256²×3×4 = 0.79 MB)
   JSON コマンド (stdin)  ───────────────────►  shm → Vec<f32> → Tensor
                                                 session.run (H2D 0.79 MB, 推論 FP16, D2H 12.6 MB)
                                                 出力 shm へ memcpy (12.6 MB)
   JSON 応答 (stdout)      ◄───────────────────
   出力 shm → Vec<f32> (12.6 MB、新しい確保)
   build_tile_output (×255・clamp・切り抜き、スカラ)
   blender スレッドへ送る (sync_channel(2))  →  [blender] blend_tile (双線形サンプル + 重み)
 blender の終了待ち
 finalize (累積 → Color32、単一スレッド)
 clamp_color_image_for_gpu → 結果を UI へ
[UI] final composite (補正・シャープ・カラー化・LUT・post_filter) → load_texture → 描画時に GPU へ転送
```

- 1 枚に 1 つの経路を最初に決め (`trt_route_or_begin`)、worker の失敗時はそのタイル以降を DirectML へ落とす。
- タイルは入力 256px (高速汎用は 512、DirectML は 192)、重なり 32px。刻みは 224px なので、
  計算量は入力画素数の **約 1.27〜1.34 倍** になる (重なりの重複計算)。

### 2.2 実測できている数値

| 項目 | 値 | 出どころ |
| --- | --- | --- |
| 896×1152 → 3584×4608、20 タイル: タイルループ全体 (`upscale_end.total_ms`) | 843〜1050 ms、中央 約 880 ms | [利用者 perf] 同条件 15 回 |
| 同上 1 タイルの時間 (`upscale_tile.ms`) | 平均 約 42 ms | [利用者 perf] |
| worker 内 `session_run` (H2D・推論・D2H) | 32.9〜35.2 ms | [利用者 perf] sampled breakdown |
| worker 内のその他 (shm 読み・Tensor 作成・shm 書き) | 約 0.7〜0.8 ms | [利用者 perf] sampled breakdown |
| `upscale_end` から `final_composite_build complete=true` まで | 68〜87 ms (3584×4608 / 4096×4096) | [利用者 perf] |
| `final_composite_build` 自体 (post_filter 等) | 5〜13 ms (3584×4608) | [利用者 perf] |
| 2048×1931、81 タイル | 3525〜3679 ms (約 44 ms/タイル) | [利用者 perf] |
| 起動後の最初の 1〜2 枚 | 1 タイル 178〜235 ms、1 回目の推論 333 ms | [利用者 perf] (エンジン読み込みと warmup を含む) |

### 2.3 CPU 側の各処理 (製品外の単体計測)

[CPU 単体] 1 タイルあたり (ms)。shm の 2 回の memcpy は、実ログの worker 側 0.7 ms と比べると新しい確保の
ページフォルトを含む分だけ大きい。

| 条件 | extract | 出力 shm 往復の memcpy | build_tile_output | blend_tile | finalize (1 枚) |
| --- | ---: | ---: | ---: | ---: | ---: |
| 896×1152, tile 256, 4x | 0.15 | 4.5 | 3.3 | 12.9 | 56 |
| 896×1152, tile 192, 4x (DirectML 相当) | 0.09 | 2.8 | 2.1 | 7.3 | 50 |
| 896×1152, tile 512, 4x (高速汎用相当) | 0.87 | 23.9 | 17.4 | 58.6 | 51 |
| 2048×1931, tile 256, 4x | 0.19 | 4.2 | 2.9 | 12.5 | 248 |

### 2.4 1 枚の内訳の見積もり (896×1152、「写真 (質感保持)」、TensorRT、RTX 4090)

上の 2.2 と 2.3 を合わせた見積もり。合計は利用者 perf の「タイルループ 約 880 ms + 後段 約 80 ms」。

| 区間 | 時間 | 割合 | 根拠 |
| --- | ---: | ---: | --- |
| worker の session_run (H2D・推論・D2H・ORT/TRT の固定費を含む。GPU の計算だけではない) | 20 × 35 ≒ 700 ms | 約 73% | [利用者 perf] |
| └ うち重なりの重複計算 (計算量が画素数に比例すると仮定) | 約 150 ms | (約 16%) | タイル配置からの計算 |
| 本体の推論スレッドで worker 外に使った時間 (shm から Vec、build_tile_output、extract、JSON 往復、blender への送信の待ち、進捗通知) — この間 GPU は止まっている | 20 × 約 7 ≒ 140 ms | 約 15% | 42 ms − 35 ms − 0.8 ms (注 1) |
| worker 内のその他 | 20 × 0.8 ≒ 16 ms | 約 2% | [利用者 perf] |
| blend (blender スレッド、推論と並行) | 大半は隠れる。最後のタイルの blend (約 13 ms) は残る | 約 1% | [CPU 単体]。13 ms < 35 ms |
| finalize (累積 → Color32) | 約 56 ms | 約 6% | [CPU 単体]、[利用者 perf] の後段 68〜87 ms と合う |
| 結果の受け渡し・final composite | 約 20〜30 ms | 約 3% | [利用者 perf] 後段の残り |
| モデル準備・エンジン読み込み | 初回だけ数秒 (2 回目以降 0) | — | [利用者 perf] |
| GPU へのテクスチャ転送 (描画時) | 未計測 | — | 3584×4608×4 = 66 MB。計装が要る |

注 1: `upscale_tile.ms` は extract の前から、blender への送信 (`sync_channel(2)` の背圧で待つ) と進捗通知の
後までを測る (`upscale.rs:550`〜`607`)。このため 7 ms のすべてが「移せる変換」とは限らない。[CPU 単体] の
出力の受け渡しのコピー (2 方向の合計 約 4.5 ms、新しい確保のページフォルトを含む) と変換 (約 3.3 ms) と
大きさは同じくらいだが、本体だけの費用と送信の待ちとの切り分けは段 0 で行う。また `upscale_end.total_ms` は累積バッファの確保の前から blender の
終了待ちの後まで、`UpscaleTimings.total_ms` は関数を抜ける前の時点で、区間の境界がそれぞれ違う。

**読み取り (条件付き)**: worker 内の処理と JSON の往復は小さい。時間を食っているのは worker の session_run と、
GPU を止めて行っている本体側の受け取り・変換。後者は GPU 内での処理に移さなくても、本体側の並べ方を変えれば
GPU の裏に隠せる見込みがある。session_run の中の転送と計算の割合は分かっていない。

### 2.5 他の条件での推定 (未計測、段 0 で確かめる)

- **2048×1931**: 推論 81 × 35 ms に対して finalize が約 250 ms (約 7%) に増える。
- **DirectML (タイル 192)**: [既存文書] では同モデルの 1024² で約 4000 ms。推論が長いので、本体の直列 CPU
  (約 5 ms/タイル) と finalize の割合は 5〜7% 程度。
- **高速汎用 (512 タイル、DirectML)**: [CPU 単体] で blend が 58.6 ms/タイル、build_tile_output が 17.4 ms/タイル。
  [既存文書] では推論が約 30〜60 ms/タイルなので、**blender スレッドが律速になっている可能性が高い**。
  `blend_wait_ms` が perf に出ていないため未確認。
- **動画 (1 フレーム 1〜数タイル)**: タイルあたりの固定費 (JSON 往復・確保) の割合が大きい。
- **libaji 作者の数値との比較 (条件は揃っていない)**: [libaji 作者] RTX 4090、1200×1000 の漫画ページ、
  MangaJaNai ESRGAN 4x、タイル 512、TensorRT 11.4 で 982 ms、独自カーネルで 598 ms (1.64 倍)。mIV は
  [利用者 perf] 896×1152 (1.03 MP) の別モデル (RRDB 系の「写真 (質感保持)」) でタイルループ約 880 ms。
  1 MP あたりでは libaji の TensorRT 経路が約 820 ms、mIV が約 850 ms で近い。モデル・タイル・重なり・
  TensorRT の版・ハードウェア互換モード・計測範囲がどれも違うので、改善率や「libaji の差は独自カーネルだけ」
  という因果の根拠にはしない (§9 の手順で揃えて測る)。

### 2.6 今の計装で測れる区間・測れない区間

| 区間 | 今 | 備考 |
| --- | --- | --- |
| タイルループ全体、1 タイルの合計 | perf (`upscale_begin/tile/end`) | 内訳は出ていない |
| extract / tensor_build / session_run / post_copy / blend (DirectML) | `UpscaleTimings` に入るが **bench_ai だけ** | perf には出ない |
| worker 内の read / tensor / run / write | 応答に入るが **ログに 256 回に 1 回** | perf には出ない |
| 本体側の shm 読み・JSON 往復・送信の背圧待ち | **測れない** | |
| blend_wait (blender 律速か) | `UpscaleTimings` のみ | perf に出ない |
| prep (to_rgb8・アルファ・scale 検出)、finalize | `UpscaleTimings` のみ (finalize は `upscale_end` より後) | perf に出ない |
| session_run の内訳 (H2D / 推論 / D2H) | **測れない** | ORT 1 回の呼び出しに含まれる |
| final pipeline の前後 (合成済み変換・GPU 上限の縮小・UI での受け取り待ち) | **測れない** | |
| 描画時のテクスチャ転送 | 不明 (frame の delta 情報はある) | 段 0 で確かめる |
| VRAM の使用量 | 一部 (`vram_accounting` は App 側の見積もり) | worker の実使用量は出ない |

## 3. 方式の比較

| | (a) libaji を許諾を得て使う | (b) 方式を参考に mIV で独自実装 | (c) 一番大きい区間だけを直す |
| --- | --- | --- | --- |
| 中身 | aji.dll / aji_trt / aji_dml の C ABI (`aji_image.h`) を呼ぶ。GPU 内でタイル分割・結合・型変換、対応モデルは独自 CUDA カーネル | ORT / TensorRT の公開機能 (I/O binding、pinned memory、CUDA graph、エンジン設定) で worker の転送と待ちを減らす。GPU 内のタイル処理は CUDA カーネルを自作する場合だけ | 本体側の直列 CPU を blender スレッドへ移す、出力バッファを使い回す、blend と finalize を行単位で並列化、1:1 の blend を整数座標で行う |
| 効果の見込み (TensorRT の重いモデル) | 独自カーネルが使えるモデルで GPU 部分が約 1.5〜1.6 倍 ([libaji 作者])、session_run が 1 枚の約 7 割という今の見積もりに当てはめると 3 割前後の短縮の可能性 (仮定の重ね合わせで、未確認)。使えないモデル (RealCUGAN 等) は TensorRT 経路のままで、mIV と大差なし | 段 1 の後に残る worker の複製と待ちで数 % (見込み)。CUDA graph は未計測。session_run の中の転送をどこまで減らせるかは段 0 で分けるまで不明 | 約 15% (§2.4 の 140 ms のうち移せる部分と finalize 約 45 ms。条件付きの見込み) |
| DirectML 利用者 | libaji の DirectML 経路は GPU 内タイル処理を持つが、静止画での効果は公開数値がない | ほぼ無し (I/O binding は DirectML では D3D12 資源が要り、範囲外) | 約 5%。高速汎用は blend 律速なら 2 割以上 |
| 規模 | 大。新しい DLL 群の配布、worker の作り直し、エンジンの作り方の変更、モデルの対応判定、失敗時の扱い | 中。worker の推論部分と IPC (版を上げる) | 小。`upscale.rs` と、worker の出力を受け取る API (pool / route) |
| 配布物 | **変わる**。TensorRT 11 / CUDA 13 のランタイム、GPU 世代ごとの builder resource と trtexec (libaji の README)、または TensorRT for RTX。mIV は 2026-04-28 に builder resource を配らず事前作成エンジンで代替すると決めており ([licensing-tensorrt.md](licensing-tensorrt.md))、そこから外れる | 段 2 は変わらない (エンジンをそのまま使えることを確認する条件付き)。段 3 は pack の作り直し | 変わらない |
| 初回の体験 | libaji の TensorRT はモデル・タイル・GPU・版ごとに初回数分のエンジン作成 (README)。今の「pack を入れればすぐ速い」から**退行**する | 変わらない (段 3 は pack 更新のダウンロード) | 変わらない |
| ライセンス | 作者の許諾が前提 (明示ライセンスなし、§5) | 公開文書から実装する限り、libaji のコードは使わない | 自前のコードのみ |
| 画質 | 独自カーネルは fp16 の累積で TensorRT と差が出る。MangaJaNai ESRGAN では fp32 比で 22〜35 dB の差があると作者が記載 | エンジンを変えなければ同じ | 画素値は完全一致を条件にする |

**GPU 内でのタイル分割・結合 (libaji の方式) を mIV で自作する案を、今は先に進めない理由**: この方式が減らすのは
§2.4 の「本体の推論スレッドの worker 外の時間」「worker 内」「finalize」と、session_run の中の転送部分。
前の 3 つは段 1 (c) と段 2 で、CUDA カーネルの新規作成・CUDA 開発環境の追加・GPU 上のバッファ管理なしに
減らせる見込みがある。session_run の中の転送の割合は段 0 で分けるまで分からないので、自作の CUDA カーネルを
持つ費用 (ビルド環境、GPU 世代ごとの検証、DirectML との二重実装) に見合うかは、段 0〜2 の計測の後に判断する。

## 4. 推奨する段の分け方

### 段 0: 計装と比較の道具 (先に入れる。製品の挙動は変えない)

**範囲 (2026-11-28 利用者決定で縮小)**: 段 1 の効果と出力の一致を確かめるのに要るものだけを行う。

- 行う: 下の 1 (route・prep・alpha・scale 検出)、2 (タイルの各区間)、3 (`upscale_finalize` と `unaccounted_ms`)、
  6 (bench の隔離)、10 (テスト)。9 は次の形に絞る: 段 1 の判定は CPU だけで動く完全一致テスト (推論を決まった
  関数に差し替え、変更前の直列の処理をテストの中に参照実装として残して比べる) を正とし、GPU の実行では
  `bench_ai` が出力の `Color32` (アルファを含む) 全体のハッシュと寸法を記録して A/B で比べる。PNG の
  unpremultiply の修正と境界の帯の比較は行わない (段 1 は完全一致が条件なので不要)。
- 行わない: 4 (final pipeline の前後)、5 (描画時のテクスチャ転送)、7 (session_run の中の分割)、8 (VRAM・RAM の
  一定間隔の採取)。どれも段 2〜4 の判断のための計測で、段 2〜4 は行わないと決めたため。段 1 は受け取りバッファの
  本数を今と同じ上限 (チャネル 2 + blender 1 + 推論スレッド 1) に保つので、RAM の最大は計算で示す。

「時間の説明がつかない区間が残る間は判断しない」(Name the Unaccounted Time) に従い、段 1 より先に入れる。
perf が無効なときは新しいメモリ確保・ログ・perf event を増やさない。
2026-11-28 の実装指示に従い、タイルごとの時計読みとスタック上の計測値の収集は常時行ってよい。

1. `upscale_begin` に `route` (trt / dml)、`prep_rgb_ms`・`alpha_ms`・`scale_detect` (hit / miss と ms) を足す。
2. `upscale_tile` に `extract_ms`・`shm_write_ms`・`ipc_roundtrip_ms` (コマンド送信から応答受信)・
   worker の `read_input_ms / tensor_build_ms / session_run_ms / extract_and_write_ms` (今は 256 回に 1 回の
   ログだけ)・`shm_read_ms`・`post_copy_ms`・`send_wait_ms` (blender への送信で待った時間) を足す。
   DirectML 経路は `tensor_build_ms / session_run_ms / tensor_extract_ms` を同じ名前の枠に入れる。
3. blender スレッドの合計 `blend_ms_sum`・`blend_wait_ms`、`finalize_ms`、`alloc_ms` を出す
   `upscale_finalize` を、finalize の後に 1 回出す (`upscale_end` は意味を変えない)。
   同じ event に `unaccounted_ms` を入れる。**式は推論スレッドの壁時計で重ならない区間だけを足す**:
   全体 = prep (route 取得・scale 検出・to_rgb8・確保) + alpha + Σタイル + blender の終了待ち + finalize +
   後始末 (作業用バッファ・プールの破棄) + `unaccounted_ms`。
   - Σタイルの 1 タイル分は経路ごとに定義する。TensorRT: extract + shm 書き + IPC 往復 + shm 読み (+ 段 1 の後は
     プールの空き待ち) + 変換 (段 1 の後は 0) + 送信の待ち + 進捗通知。DirectML: extract + tensor 作成 +
     session_run + 出力の取り出し + 変換 + 送信の待ち + 進捗通知。フォールバックしたタイルは、失敗した IPC 往復と
     DirectML の各区間の両方を足す。
   - 全体の時刻は関数の入口と、作業用バッファを明示的に破棄した後 (戻り値だけが残った時点) で取る。比較では
     呼び出し側で関数呼び出し全体を測った値も並べ、両者の差も記録する。今の `prep_ms` は alpha を除いている
     (`upscale.rs:479`) ので、新しい式では alpha を別の項にして重ねない。
   - worker の内訳は IPC 往復の**内側**の参考値として別に出し、blender の作業は並行の作業として別に出す
     (どちらも全体へ足さない)。`unaccounted_ms` は符号付きで出し、絶対値が全体の 3% を超えたら計装の不足とみなす。
   今の `bench_ai` の集計 (`bench_ai.rs:519` で並行の blend を推論に足し、`543` で全体から引く) は
   この誤りを含むので、流用せず置き換える。
4. final pipeline (`execute_selected_final_ai`) の `composite_to_dynamic_ms`・`clamp_for_gpu_ms` と、
   job の受け付けから開始まで・結果の送信から UI の受け取りまでの待ちを出す。
5. 描画時のテクスチャ転送: final composite の texture が初めて描かれる frame の転送量と時間を確かめ、
   既存の frame event で足りなければ足す。
6. `bench_ai` の隔離: `--data-dir <dir>` を、ログの初期化 (`bench_ai.rs:225`) とモデル・runtime の利用より前に
   設定する。worker は今 `--tensorrt-infer-worker` だけで起動し (`trt_worker_pool.rs:142`)、子が自分で
   `data_dir::init` する (`lib.rs:1487`) ので、**解決済みの絶対パスを worker にも渡す**。親子それぞれが使った
   パスを結果に記録し、隔離を確かめられない限り GPU の計測を始めない (利用者のエンジンキャッシュとログを
   書き換えないため)。モデル・TRT pack・エンジンはその場所へ複製して使う。
7. session_run の中を分ける手段: ORT の JSON プロファイルだけでは H2D / 推論 / D2H に分かれる保証が無い
   (CUDA のプロファイル対応と CUPTI が要る場合がある)。TRT の推論は子プロセスで動くので、プロファイルは
   子に仕込む。使う pack で実際に使える手段を先に確かめ、計測を乱すなら別の診断用の実行に分ける。
   分けられない区間は「不明」と記録する。
8. メモリ: DXGI `QueryVideoMemoryInfo` は呼んだプロセスの分だけを返し、前後の 2 点では最大は分からない。
   親と worker の両方で一定間隔に採取して最大を出す。本体の RAM の最大、worker の RAM、pinned / device の
   バッファ、待ち行列にある生の出力も比較に入れる。
9. 画像の比較: 段 1 の判定は **寸法と `Color32` の値 (アルファを含む) の完全一致**を直接比べる。今の
   `diff_images` は RGB だけを比べ (`diff_images.rs:80`)、PSNR と境界の帯の比較を持たない。`bench_ai` の
   PNG 保存 (`bench_ai.rs:663`) は premultiplied の `Color32` をそのまま straight alpha として書くので、
   透過画像の基準画像として使うには unpremultiply してから保存するよう直す。境界の帯は、実際のタイル配置
   (右端・下端のタイルは寄せて置かれる) と縮小の倍率から求める。
10. テスト: 計装の有無で出力が同じこと、`unaccounted_ms` の式の単体テスト。

#### 段 0 の実装記録 (2026-11-28、ビルド・テスト・実測は未確認)

- `run_tiled_pipeline` を CPU だけで呼べる内側の関数として分離した。推論 closure は固定サイズの
  NCHW 入力・crop 寸法・タイル番号・総数を受け、従来と同じ `TileOutput` と計測値を返す。
  本番 closure が request の route lease を所有し、終了時に明示的に破棄する。
  タイル配置・処理順・`sync_channel(2)`・blend の計算・キャンセルとフォールバックは維持する。
  `upscale_926_tests.rs` に決定的な CPU 推論と段 1 より前の blend / finalize の直列参照を置いた。
- `upscale_begin` の追加 field: `route` (`trt` / `dml`)、`prep_rgb_ms`、`alpha_ms`、
  `scale_detect_ms`、`scale_detect_hit`。`upscale_end` の範囲は従来どおり累積確保前から blender 終了まで。
- `upscale_tile` / `TileTiming` の field: `route` (`trt` / `dml` / `trt_fallback_dml`)、`ms`、
  `extract_ms`、`infer_ms`、`model_load_ms`、`shm_write_ms`、`ipc_roundtrip_ms`、`shm_read_ms`、
  `tensor_build_ms`、`session_run_ms`、`tensor_extract_ms`、`post_copy_ms`、`send_wait_ms`、`progress_ms`。
  worker 内の参考値は `read_input_ms`、`worker_tensor_build_ms`、`worker_session_run_ms`、
  `extract_and_write_ms`。取得できない worker 値は省く。`tensor_build_ms` / `session_run_ms` は TRT 成功時は
  worker の値、DML と fallback 時はローカルの値。fallback 時も worker 値は別 field に残り、失敗した
  Infer IPC と DML の区間を失わない。`infer_ms` と `ms` は内訳と重なる参考値で全体の式へ足さない。
  `model_load_ms` は route 内の worker モデル準備 (初回 LoadModel、以後は既存の cache 確認) の区間。
  これを Infer の `ipc_roundtrip_ms` と別に測り、初回準備・LoadModel 失敗時の時間も残す。
- `upscale_finalize` / `UpscaleTimings` の field: `route`、`tiles`、`prep_ms`、`alpha_ms`、`alloc_ms`、
  `blend_ms_sum`、`blend_wait_ms`、`finalize_ms`、`cleanup_ms`、`total_ms`、`unaccounted_ms`。
  `route` は request 開始時の経路、各タイルの実経路は `TileTiming.route` に保持する。
  `UpscaleTimings` は加えて begin の詳細・入力寸法・倍率・タイル寸法と全 `TileTiming` を保持する。
  既存 `alpha_resample_ms` は `alpha_ms` と同値の互換 field。
- 最終形の式 (すべて推論スレッドの重ならない区間、ms):

  ```text
  common_tile = extract + model_load + shm_write + ipc_roundtrip + shm_read
                + post_copy + send_wait + progress
  TRT_tile = common_tile
  DML_tile = common_tile + tensor_build + session_run + tensor_extract
  fallback_tile = common_tile + DML_tensor_build + DML_session_run + DML_tensor_extract
  unaccounted = total - (prep + alpha + sum(tile) + blend_wait + finalize + cleanup)
  ```

  DML の shm / IPC / model_load は 0。`prep_ms` は route 取得・scale 検出・RGB 化・タイル準備・
  累積バッファ確保を含み、alpha を除く。`alloc_ms` は prep の内側で、重ねて足さない。
  worker の内訳は IPC の内側、`blend_ms_sum` と `TileTiming.blend_ms` は並行作業で、全体へ足さない。
  `cleanup_ms` は累積バッファ・RGB・alpha・タイル列・推論 closure (route lease) の明示的な破棄。
  `total_ms` の終点はその破棄後。戻す画像と計測値以外の作業用バッファは残さない。
  符号付きの差は小さい純粋関数 `upscale_unaccounted_ms` で求める。bench は呼出し側の壁時計とその差も記録する。
- 計測値は画素処理の入力へ戻さない。既存の計測用 Vec の 1 回の確保を使い、送信後の待ち・進捗時間と
  並行する blend 時間の記入だけをスタック上の Mutex で保護する。画素処理・推論・送信・進捗 callback を
  lock の中で実行しない。perf 用 JSON 構築は有効時だけ。モーダル化や新しい非同期状態は追加しない。
- bench は `--data-dir` を logger より前に初期化し、TRT のモデルを測る前に handshake の実 data dir を照合する。
  `--synthetic WxH[:alpha]`、`--target-max-dim`、各回の寸法と premultiplied RGBA 全体の SHA-256、
  環境と各区間を JSON に記録する。キットと A/B/A/B の実行は
  [隔離ベンチマーク手順](upscale-speed-926-bench.md) を参照。PNG の表現は変更しない。
- 計測 runner は models と tensorrt-engines、その他のテンプレートを実行ごとの data へ実体コピーする。
  models は `ensure_models_extracted` がサイズ不一致時に既存ファイルをその場で上書きするため、共有しない。
  ハードリンクは読み取り・DLL ロードだけに使う tensorrt pack に限定し、同じ NTFS ボリュームであることを事前確認する。
  実行後のリンク元・data 側のハッシュ検査と不一致時の停止も pack の分だけにする。
  利用者提示の内訳では pack 約2.2 GB は一組を共有し、各実行にはモデル約270 MB + エンジン約225 MB = 約495 MB と
  runtime DLL・ログ・生成ファイルの領域を確保する。事後検査を、書き込み得るモデルを共有する根拠にはしない。
- 計測情報が取れないまれな失敗は値を省く。回復の仕組みは足さない。速度比較は未実施で、§2 の数値は変更していない。

### 段 1: 本体 CPU 側の直列部分を外す (c、推奨する最初の段)

配布物・IPC のプロトコル・エンジン・設定は変えない。変更範囲は `upscale.rs` と、worker の出力を受け取る
API (`TrtWorkerPool::infer_impl` が新しい `Vec` を返す `trt_worker_pool.rs:748`、それを返す
`TrtInferenceRoute::infer` `trt_worker_lifecycle.rs:1413`)。

1. **TensorRT 経路の変換を blender スレッドへ移す**: 推論スレッドは worker の出力を共有メモリから受け取り用の
   バッファへコピーしたら、寸法と切り抜きの検査だけをしてすぐ blender へ渡し、`build_tile_output`
   (×255・clamp・切り抜き) は blender で行う。推論スレッドは次のタイルの extract と推論へ進む。
   **DirectML 経路は、今は借用した ORT の出力から直接変換している (`upscale.rs:943`)** ので、同じ形にすると
   出力全体のコピーが 1 回増える。DirectML は変換を推論スレッドに残すか、ORT の出力の値ごと blender へ
   渡せるかを段 0 の計測で比べてから決める (TensorRT の見積もりを DirectML に当てはめない)。
2. **受け取りバッファの使い回し (所有の決まり)**: 受け取り用の `Vec<f32>` は **1 枚の request の中だけ**の
   プールで持つ。持ち主はその request の推論スレッドで、流れは「プールから取る → worker の出力をコピー →
   blender へ送る → blender が変換と blend を終えたら戻り用のチャネルで返す → プールへ戻す」。本数は
   「チャネルに積める 2 + blender が処理中の 1 + 推論スレッドが書き込み中の 1」の 4 本を上限にし、空きが
   無ければ推論スレッドは戻りを待つ (今の背圧と同じ役目)。route の受け取り API は、新しい `Vec` を返す代わりに
   呼び出し側のバッファへ書く形に変える。
   - キャンセル・エラーのとき: 推論スレッドは送信側を閉じて blender の終了を待つ。blender は戻り用のチャネルへの
     送信が失敗しても待たずに捨てて終わる (戻りの送信で詰まらない)。blender 内のエラー (変換の検査失敗) は
     結果として推論スレッドへ返し、今の「blender thread died」と同じ扱いにする。
   - request が終わればプールごと捨てる。request をまたいで共有しない。
3. **blend の 1:1 経路**: 出力の幅と高さの**両方**がモデルの全面サイズと同じとき (`upscale()` は常に、
   表示用の `upscale_to_max_dim()` は縮小が起きないとき。入力の長辺が 2048 を超える 4x は 8192 の上限で
   縮小されるので対象外) は、双線形サンプルの代わりに整数座標でそのまま読む。今の式 (`upscale.rs:1057`・
   `1080`) では 1:1 のとき端数が 0 になり同じ値になるので、重みと加算の順番を変えなければ画素値は変わらない
   (テストで完全一致を確かめる)。縮小する場合は今の式のまま。
4. **blend と finalize の行単位の並列化**: 1 タイルの blend は出力の行ごとに書く先が重ならないので、行の帯に分けて
   並列に処理する。タイルの順番は直列のまま保ち、各画素へのタイルの加算順を変えない。finalize も行ごとに独立で、
   今の式 (`upscale.rs:682`) をそのまま使う。並列化には既に依存にある `rayon` を使い、AI 用に上限付きの
   スレッドプールを 1 つ持つ (UI スレッドやサムネイル worker を使い切らない本数にする)。
5. 効果の見込み (§2.4 からの条件付きの見積もり): 推論スレッドの worker 外の時間 7 ms のうち移せる部分を除いて約 1.5 ms/タイル、finalize 56 → 約 10 ms。
   896×1152 の「写真 (質感保持)」TensorRT で 約 960 ms → 約 800 ms (約 15% 短縮)。DirectML は約 5%。
   高速汎用 (512 タイル) は blend 律速が段 0 で確かめられれば 2 割以上。どれも段 0 の計測で確かめてから
   公開文書の表現を決める。
6. テスト: 固定の入力 (端の不完全タイル・透過・縮小あり・2x/4x・1x のデノイズ) で、変更前後の出力が
   **寸法と `Color32` (アルファを含む) で完全一致**すること。キャンセルがどのタイルの後でも従来どおり効き、
   戻り用のチャネルで詰まらないこと。worker 失敗時の DirectML フォールバックで、失敗タイル以降の出力が
   従来と同じであること。blender 内のエラーが推論スレッドへ返ること。
7. 「不便にならない」の確認: サムネイル生成を同時に走らせた状態で、UI の応答 (frame の間隔) とキャンセルの効きが
   悪化しないこと。確かめる場所はサブ PC2 (ノート PC、RTX 3080 Laptop。コア数・電源の状態を記録) を正とする
   (§9 の 12)。さらに少ないコアを見る場合は、サブ PC で本体・worker・競合する処理 (サムネイル生成) の全部を
   同じ少数のコアに affinity で制限した近似と明記する。メイン PC では行わない。rayon の並列数だけを絞るのは「低並列での確認」で少コアの代用にはならない
   (余ったコアを UI と ORT の 4 スレッド、`runtime.rs:819` が使えるため)。どちらも行えない場合は、少コアでの
   応答性は未確認と記録する。上限付きのプールにするだけでは保証にならないので、計測で確かめる。

<a id="stage1-implementation"></a>

#### 段 1 の実装記録 (2026-11-28、ビルド・テスト・実測は未確認)

- **DirectML の変換は移動しない (利用者の今回の決定)**。速度の計測は段 1 の後にサブ PC で行うため、
  上の 1 の「段 0 の計測で比べてから決める」に代えて、借用した ORT 出力から推論スレッドで直接変換する
  既存経路を維持した。新しい raw buffer のプールと返却チャネルは、TRT で始まる request だけに作る。
- `TileMessage::Converted` と `Raw` で所有する出力を型で分ける。TRT は推論スレッドで shape / crop を検査し、
  raw `Vec<f32>`・shape・crop 寸法を blender へ渡す。blender は変換先を 1 本だけ持ち、最初の raw タイルで
  当該 request の最大 crop 分を確保して再利用する。DirectML は従来と同じ変換済み出力を送る。
- pool / endpoint / route の `infer` は呼出し側の `&mut Vec<f32>` へ書き、shape と計測値を返す。
  受け取り用の Vec は request の推論スレッドが所有し、最大 4 本。長さと容量を保って戻すため、同じ形状なら
  共有メモリの読み出しで毎回確保・ゼロ初期化を行わない。worker の IPC・エンジン・通知する成功 / 失敗は変えない。
- 送信は既存の `sync_channel(2)`。返却は容量 4 の `sync_channel` に blender だけが送信側を持ち、`try_send` で
  待たずに返す。最大 4 本なので、blender が 1 本持つ間は返却先に空きがある。空きの raw がなくなった推論スレッドは
  返却の `recv` を待つ。blender のエラー終了は送信側を閉じ、この待ちも解除する。producer は送信を閉じて join し、
  元の blender エラーの内容を返す。キャンセルも同じ終了経路で queued タイルを drain / join して `Cancelled` を返す。
- **完了直前のキャンセル境界の変更**: 段 0 のタイル先頭での確認に加え、最終タイルの progress 通知後と
  blender の join 後にも確認する。最後の progress 通知時や blender の終了待ち中に cancel が立った場合も、
  完成画像を返さず `Cancelled` を返す。呼び出し側が取り消した request の完成結果を採用しない扱いに揃える。
- TRT から DirectML への一方向の fallback 時は raw pool を `Retired` にし、空きと返却待ちの raw を破棄する。
  既に blender へ送った raw は処理後の返却失敗で破棄する。これにより不要になった raw の cache を DML の出力キューと
  重ねて保持しない。request の終了時には残った raw と返却チャネルも明示的に破棄する。
- **RAM の上限**: 最大タイル出力 1 本を B byte とすると、従来は raw 1 本 + 変換済み最大 4 本で約 5B、
  新経路は raw 最大 4 本 + blender の変換先 1 本で約 5B。端の crop 分は小さくできる。累積の 4 面と入力テンソルは従来どおり。
  fallback 時も上の退役で 4 本の raw を保持し続けない。request 間でバッファは共有しない。
- blend は幅・高さの**両方**が全面サイズと一致するときだけ整数座標から直接読む。縮小時は従来の双線形の式。
  重みと各画素へのタイルの加算順は維持する。**隣接画素に NaN がある場合の混入の差だけは利用者の決定で許容する。**
- `OnceLock<Option<rayon::ThreadPool>>` に AI 用の CPU pool を 1 つ遅延作成する。本数は
  `max(1, min(4, 論理コア数 / 2))`。負荷による増減や request ごとの作成はしない。
  blend / finalize は 16 行ずつの排他的な帯で処理し、タイル順序は直列のまま。テストからは pool の有無を指定できる。
  作成の失敗は 1 回だけログと既存の AI 通知 poll → Warning feedback へ渡し、同じ行処理を直列で続ける。
  まれな失敗は割り切り (ログ + 通知)。再試行や回復の仕組みは足さない。
- **AI 用 CPU pool の優先度 (試して戻した)**: §12.3 の結果到着直後の UI フレームの遅れが、次の画像の CPU 処理との
  競合によるかを確かめるため、`de6b561f9` で pool の各スレッドを開始時に `THREAD_PRIORITY_BELOW_NORMAL` にした
  版 C を作った。§12.4 の再計測で効果が無く (遅れの原因は §12.5・§13 のテクスチャ転送)、利用者の判断で
  2026-11-28 に変更を戻した。pool の優先度は他のスレッドと同じ通常のまま。
- **区間**: TRT の推論スレッドの `post_copy_ms` は 0、DML は従来どおり。`pool_wait_ms` は推論スレッドの返却待ち。
  `TileTiming.convert_ms` と `UpscaleTimings.convert_ms_sum` は blender の変換で、壁時計の式には加算しない。
  producer の `upscale_tile` は変換完了より先に出る場合があるため、実際の `convert_ms` は blender の
  `upscale_tile_convert` (同じ `tile` 番号) に出す。`upscale_finalize` は `convert_ms_sum` を追加する。
  bench の JSON は join 後の全タイルの `convert_ms` と別集計・分布を保持する。

  ```text
  common_tile = extract + model_load + shm_write + ipc_roundtrip + shm_read
                + pool_wait + post_copy + send_wait + progress
  TRT_tile = common_tile                         # post_copy = 0
  DML_tile = common_tile + tensor_build + session_run + tensor_extract
  fallback_tile = common_tile + DML_tensor_build + DML_session_run + DML_tensor_extract
  unaccounted = total - (prep + alpha + sum(tile) + blend_wait + finalize + cleanup)
  ```

  worker の内訳・`convert_ms_sum`・`blend_ms_sum` は別の時計であり、重ねて足さない。
- CPU テストは段 0 の直列参照を凍結したまま、raw / converted / 途中 fallback、1:1 / 縮小・透過・端タイル・
  2x / 4x・4 本より多いタイル・直列 / 並列の完全一致と、時間上限付きのキャンセル・blender エラー・返却待ちを扱う。
  速度や UI の応答性の改善は未計測。公開文書はサブ PC の計測後に判断する。

### 段 2: worker の I/O binding (b の一部、段 1 の結果を見て判断)

段 2 は**実現可能性の実験**として始め、次を確かめてから実装の指示を出す。

1. **出力の置き場所を 1 つ選ぶ**: (i) 今の shm (普通の mapped memory で、CUDA の pinned ではない、
   `trt_worker_shm.rs:61`) へ直接書かせる、(ii) shm を CUDA に登録して pinned として使う、(iii) worker 内の
   pinned の中間バッファへ書かせてから shm へ複製する。(iii) は ORT が確保する pinned memory が worker の
   プロセス内にしか無いので、shm への複製が 1 回残る。どれを選んでも「D2H と shm への複製が 1 回になる」とは
   限らないので、選んだ方式で残る複製の回数を設計に書く。
2. **ort 2.0.0-rc.15 の制約**: `IoBinding::bind_output` は Rust 側が持つ領域の値を受け付けない
   (`io_binding.rs:181`)。外部の領域を使うには `TensorRefMut::from_raw` で、寿命とデバイスの持ち主を明示する
   (`create.rs:288`)。`bind_input` は束ねた時点でコピーし得るので、shm の中身を更新しただけでは古い入力で
   推論し得る (`io_binding.rs:127`)。タイルごとに束ね直すか、コピーされないことを確かめる。応答を返す前に
   出力の書き込みが完了していることを保証する。
3. **CUDA graph** (`trt_cuda_graph_enable`): 固定の形状と、取り込み時のデバイス側のアドレス・状態が保たれることが
   前提 (NVIDIA の TensorRT の文書)。ホスト側のアドレスを固定しただけでは足りない。実際に graph の再生が
   起きていることを確かめてから効果を測る。
4. IPC は**今と同じく 1 タイルずつの同期**のまま (§6.1)。shm の配置が変わるならプロトコルの版を上げる。
5. **エンジンの再利用の前提**: 今の事前作成エンジン (pack v3、ハードウェア互換) が、I/O binding・CUDA graph を
   有効にしても作り直しなしで読めること。builder resource の無い配布どおりの pack で、TRT のキャッシュが当たった
   記録、エンジンとプロファイルのファイルが変わっていないこと、CUDA EP / CPU への黙ったフォールバックが
   起きていないこと (今の登録はそれを許す、`runtime.rs:985`) を証拠として残す。読めない設定は採らない。
6. 見込み: worker 内の複製の削減で 1 タイルあたり 1 ms 前後。転送そのものの短縮と CUDA graph の効果は未計測。

### 段 3: エンジンの作り直しを伴う変更 (個別に判断、pack の更新が要る)

どれも pack の再作成・再配布と、利用者側のダウンロードが要る。段 0 の道具で効果を測ってから 1 つずつ決める。

- タイルの大きさと重なりの再調査 (今の 256 は 2026-04 の測定。重なりの重複計算が約 3 割ある)。
- 入出力を FP16 にする、出力の ×255 と clamp をモデルのグラフに足す (転送量と CPU 変換を減らす)。
- バッチ 2 (複数タイルを 1 回で推論)。
- ハードウェア互換モードを外す (2026-04 の測定で session_run が平均 8.8% 増えていた分。1 枚全体での短縮は
  それより小さい。GPU 世代ごとのエンジンが要り、手元で作れるのは RTX 40 系だけ)。
- TensorRT / ORT の版の更新 (libaji 作者の記録では TensorRT 10.16 → 11.0 で動画モデルが +2〜10%)。
- ORT の TensorRT for RTX EP (ort rc.15 に `nvrtx` がある) を、配布条件とあわせて別途調べる。

### 段 4: libaji の独自カーネル (a、許諾が得られた場合だけ検討)

- 効果が大きいのは ESRGAN 系 (mIV の「写真・CG」「イラスト・アニメ」「写真 (質感保持)」は RRDB 系) で、
  [libaji 作者] の RTX 4090 の数値で約 1.64 倍。mIV のモデルが libaji のグラフ判定に通るかは未確認。
  「漫画 (トーン保持)」(RealCUGAN) と「高速汎用」(SRVGG) は対象外の可能性が高い。
- 位置づけは作者の `experimental/native-more` の記載で、静止画の ESRGAN は「実装済み」の表にあるが、
  安定版として案内されているかは問い合わせで確かめる。
- 配布 (TensorRT 11 / CUDA 13 のランタイム、builder resource・trtexec または TensorRT for RTX) と、
  初回のエンジン作成の待ちは §3 の表のとおり。**今の「pack を入れればすぐ速い」から退行する**ので、
  採る場合は事前に利用者へ相談する (CLAUDE.md「通常の使い方が不便になる変更」)。
- worker の別実装として持つ場合でも、今の ORT worker を残すか置き換えるかで状態が倍になる。
  置き換えるなら DirectML 経路の扱いも同時に決める。

## 5. ライセンスの整理 (法的な断定はしない。利用者が決める)

### 5.1 確認した事実

- **yosh** (`the-database/yosh`、`05ace85f`) と **libaji** (`the-database/animejanai-inference`、`5d2aa649`):
  2026-11-28 に GitHub の API で `license` が空 (検出なし)、ファイル一覧にも LICENSE / COPYING が無いことを確認。
  libaji の `ci/windows/TensorRT-RTX-NOTICE.txt` は NVIDIA の TensorRT for RTX の条件で、libaji 本体の
  利用許諾ではない。
- **MangaJaNaiCLI** (`a41ee4fe`): GitHub の API で GPL-3.0。
- **mIV**: MIT (リポジトリの `LICENSE`)。
- libaji の README は、TensorRT 経路の配布に `nvinfer_11` 等に加えて GPU 世代ごとの builder resource と
  `trtexec` が要ると書いている。mIV は 2026-04-28 に builder resource を配らない判断をしている
  ([licensing-tensorrt.md](licensing-tensorrt.md) の結論 1)。

### 5.2 境界の整理

一般に、明示ライセンスの無い公開コードは、著作者が権利を持ったまま公開しているだけで、複製・改変・
再配布の許可は与えられていないと扱われることが多い。本書はこれを前提に、作業の種類を次のように分ける。
最終判断は利用者が行う。

| 作業 | 本書の扱い |
| --- | --- |
| 公開されている README・ベンチ・ヘッダを読み、方式の存在や作者の数値を知る | 行った。設計の参考情報として出どころ付きで記録 |
| ORT / TensorRT / CUDA の公開文書にある一般的な機能 (I/O binding、pinned memory、CUDA graph、固定形状エンジン、タイル分割と重み付きブレンド) を使って mIV 側で実装する | 段 1〜3。libaji のコードを見ずに実装できる範囲に限る |
| libaji のソースを読みながら、同じ構造・同じカーネルを Rust や CUDA に書き直す (移植) | **許諾なしでは行わない**。翻訳・書き直しも複製・改変に当たり得る |
| libaji の DLL を mIV の配布物に入れる、または利用者に取得させて読み込む | **許諾なしでは行わない**。同梱は再配布、取得させる場合も作者の利用条件の確認が要る |
| MangaJaNaiCLI のコードを mIV に移す | 採らない。mIV は MIT だけでの配布を続ける方針で、GPL-3.0 の実装を取り込むと配布条件の別途の検討が要るため (MIT と GPL の互換性の法的な評価ではなく、プロジェクトの方針としての判断) |
| MangaJaNaiCLI を別プロセスとして同梱・呼び出す | 本書では採らない。行う場合は GPL-3.0 の条件 (ソースの提供・ライセンス本文の同梱・結合の範囲の解釈) を別途整理する。別プロセスにすれば条件が不要になるとは扱わない |
| NVIDIA の新しいランタイム (TensorRT 11、CUDA 13、TensorRT for RTX) を配る | その版の SLA / EULA を一次情報で読み直してから決める ([licensing-tensorrt.md](licensing-tensorrt.md) と同じ手順) |

実装を Codex に出すときの指示: **libaji / yosh / MangaJaNaiCLI のソースを開かない**。参照してよいのは
ORT・TensorRT・CUDA の公開文書と mIV のコードだけ、と brief に書く (段 1〜3 は libaji を参照しなくても
設計できる内容にしてある)。これは許諾を先に得るというプロジェクトの方針で、法的な意味での clean room を
成立させたという主張ではない。

ソースを見た経緯 (記録として残す): §1.926 の起票時の調査 (2026-11-28、別セッション) は libaji の
`include/aji_image.h`・`src/native/esrgan.cpp`・`CMakeLists.txt` と README、yosh の
`crates/yosh-engine/src/sr/aji.rs` を読んでいる (backlog の記載)。本書の作成時は libaji の README・
`BENCHMARKS.md`・`include/aji_image.h`・`experimental/native-more/README.md`・
`experimental/native-more/gpus/rtx4090.txt`・`ci/windows/TensorRT-RTX-NOTICE.txt` とファイル一覧、
yosh のファイル一覧だけを読み、CUDA / C++ の実装は開いていない。独立レビュー (Codex) はこれらのソースを開いていない。

## 6. 設計の簡素化・割り切り・退行の検討 (CLAUDE.md の 3 方針)

### 6.1 状態の組み合わせを減らす

- **段 1 は request をまたぐ状態を作らない**。経路の決定 (1 枚に 1 つの route lease) と、
  worker 失敗時の DirectML への一方向のフォールバックは今のまま。キャンセルの確認はタイル先頭に加え、
  最終 progress 通知後と blender の join 後にも行う。最終タイル後や終了待ち中の取り消しでも、完成画像ではなく
  `Cancelled` を返す境界に変更した。呼び出し側の取り消しと整合させ、queued タイルの drain / join は維持する。
  増えるのは request の中だけで生きる受け取り
  バッファのプールと、blender から推論スレッドへの戻り用のチャネル (§4 段 1 の 2 の所有の決まり)。
  持ち主は推論スレッド 1 つ、本数は 4 本の固定、終了時は送信側を閉じて blender を待つだけで、
  戻りの送信の失敗は捨てる、と決めて組み合わせを増やさない。
- **段 2 で worker への要求を複数同時に出す (in-flight を 2 以上にする) 案は採らない**。採ると、2 つ目の
  タイルを出した後に worker が落ちた場合・キャンセルが間に入った場合・応答の順番の確認が増える。
  同期の 1 タイルずつのまま、本体の CPU を blender 側へ逃がせば、GPU の空きの大半が消える見込み (§2.4 の
  条件付きの見積もり。段 0 で 7 ms の中身を分けてから確かめる)。in-flight を増やす案は、段 1 の後も GPU の空きが
  大きく残ると段 0 で分かった場合にだけ改めて検討する。
- **方式を併存させない**: 段 4 を採る場合、ORT worker と libaji worker を利用者の設定で切り替える形にすると
  組み合わせが倍になる。採るなら「対応モデルは libaji、その他は ORT」を自動で決め、設定は増やさない方向で
  検討する (段 4 の着手時に改めて決める)。
- 検討して採らなかった案: 処理中のモーダル化 (アップスケールは裏で動く処理で、今も割り込みは cancel で
  閉じている。モーダルにする理由がない)。

### 6.2 まれな失敗は割り切る

- 段 1 のバッファ確保の失敗は今の `vec!` / `to_vec` と同じく失敗を返さない (メモリ確保の失敗はプロセスの
  異常終了になる、今と同じ)。並列化のスレッドプールの作成は失敗を返し得るので、そのときはログを出し、
  既存の AI の通知経路で 1 回だけ利用者に知らせ (「AI 処理の並列化を使えないため、通常より時間がかかります」程度)、
  今の単一スレッドの処理で続ける (同じ結果になる経路を 1 つ持つだけで、再試行はしない)。部分結果の保持は足さない。
- 段 2 の I/O binding の失敗は、今の worker の失敗と同じ経路 (そのタイルから DirectML) に乗せる。
  専用の回復処理は作らない。
- 方針: **まれな失敗は割り切り (ログ + 通知 [+ 作り直し])**。利用者のデータを失う変更は無い
  (エンジン・pack は作り直せるデータ)。

### 6.3 通常の使い方が不便になる変更

- 段 1・段 2: 配布物・初回の待ち・設定は変わらない。CPU の並列化で、アップスケール中の CPU 使用率は一時的に
  上がる。上限付きのプールにしたうえで、少コアと同時のサムネイル生成で UI とキャンセルが悪化しないことを
  計測で確かめる (§4 段 1 の 7)。悪化が出たら並列数を下げ、それでも残るなら利用者に相談する。
- 段 3: pack の更新ダウンロードが要る。既存の pack を持つ利用者は更新するまで今の速度のまま。
- 段 4: 初回のエンジン作成の待ち (数分)、配布物の増加、builder resource の判断の変更。**採る前に利用者へ相談する**。

## 7. 作者への問い合わせ文の下書き (英語、未送信)

送るかどうか・送り先 (GitHub の Discussions / Issues、または作者の連絡先) は利用者が決める。
下書きは事実と質問だけにし、こちらの約束は書かない。

> Subject: Question about licensing of libaji / yosh for use in mImageViewer
>
> Hello,
>
> I develop mImageViewer, a free Windows image viewer published under the MIT license
> (https://github.com/MikageSawatari/mimageviewer). It has AI upscaling through ONNX Runtime
> (DirectML, and TensorRT in a separate worker process).
>
> A user of mImageViewer pointed us to yosh and libaji (animejanai-inference) as examples of fast
> upscaling. I read the public README, BENCHMARKS.md and include/aji_image.h, and I could not find a
> license file in either repository (checked at animejanai-inference 5d2aa649 and yosh 05ace85f).
> Before considering any use, I would like to ask:
>
> 1. Do you intend to license libaji and/or yosh under a specific license? If so, which one?
> 2. Would you allow mImageViewer to load libaji at runtime through the still-image C ABI
>    (aji_image.h), and to redistribute aji.dll / aji_trt.dll / aji_dml.dll with the application or in
>    an optional download pack? If yes, under what conditions (attribution text, license file,
>    notice, version pinning)?
> 3. Are the native ESRGAN kernels for the image path (described in experimental/native-more) intended
>    for production use, and are they planned for the main branch?
> 4. For the TensorRT backend, is there a deployment that does not require redistributing the
>    TensorRT builder resource DLLs and trtexec (for example prebuilt engines, or the TensorRT-RTX
>    backend)?
>
> We would not copy or port libaji source code into mImageViewer without your permission. If you
> prefer that we do not use libaji, that is completely fine, and thank you for publishing your
> measurements.
>
> Best regards,
> Mikage Sawatari

(署名の名前・連絡先は利用者が決める。リポジトリ URL 以外の個人情報は入れていない。)

## 8. 実装 brief に書くこと (段 1 を承認された場合)

- 実装担当: Codex `gpt-6.1-sol` / high、独立レビュー: 別セッションの `gpt-6.1-sol` / xhigh (AGENTS.md)。
- 段 0 と段 1 を別コミットにする。段 0 の計測 (§9) を段 1 の前後で取り、`unaccounted_ms` が 3% 以下で
  あることを確かめてから段 1 の効果を書く。
- libaji / yosh / MangaJaNaiCLI のソースを開かない (§5.2)。
- テスト: §4 段 1 の 6 の完全一致テスト、キャンセル、フォールバック。GPU を使うテストは
  `test-group gpu` に入れる。重いビルド・テストは `run-heavy.ps1` 経由。
- まれな失敗は割り切り (ログ + 通知)。in-flight を増やさない (§6.1)。
- 文書: `docs/tensorrt-worker-design.md` の性能の節と本書の §2 を実測で更新。公開文書 (マニュアルの
  「アップスケール 1.4〜3.4 倍」等) は段 1 の実測が出てから見直す。

## 9. 速度比較の条件を揃える手順

1. **入力**: 固定のテスト画像セット (写真 1MP、イラスト 1MP、漫画ページ 1200×1000 前後、2048² 前後、
   透過あり 1 枚、端の不完全タイルが出る寸法 1 枚、小さい画像 208×117 程度)。ファイルのハッシュを記録する。
2. **モデル・倍率**: mIV の 5 モデルとデノイズを個別に。倍率の違うモデル同士 (2x と 4x) を比べて改善率に
   しない。§1.925 のモデルは本書の比較に入れない。
3. **品質**: 変更前の出力を基準画像として保存し、変更後との PSNR・最大差・タイル境界の帯 (境界から ±8px)
   だけの差を出す。段 1 は完全一致が条件。
4. **GPU・環境**: GPU 名・ドライバ・TensorRT pack の版・ハードウェア互換の有無・電源設定を記録する。
   他の重い処理を止める。メイン PC でのビルド・テストは `run-heavy.ps1` 経由・`test-group gpu` の決まりで実行する
   (サブ PC での `bench_ai` の実行は 12 のとおり)。
5. **経路の種類**: 今の `bench_ai` は全面出力の `upscale_with_timings` だけを呼ぶ (`bench_ai.rs:400`) が、表示は
   上限付きの `upscale_to_max_dim_with_progress` を通る (`final_pipeline.rs:211`)。次を別のケースにする:
   全面出力 / 上限付き (縮小なし・縮小あり)、アップスケールだけ (透過は合成してから AI、`final_pipeline.rs:168`) /
   デノイズだけ (透過を保つ) / デノイズ + アップスケール (変換と呼び出しが 1 回増える)、動画の代表 1 例
   (フレームの変換と、2x 指定時の全面推論後の Lanczos 縮小、`job.rs:2550`・`2644`)。
6. **初回とキャッシュ済み**: 今の `bench_ai` は worker の起動とモデルの読み込みを計測の前に済ませる
   (`bench_ai.rs:283`・`322`)。「起動とモデル準備」「エンジン読み込みと warmup」「warmup 2 回の後の 5 回」を
   それぞれ別に記録する。エンジンを作り直す変更 (段 3・4) は、作成時間を別に記録する。
7. **順番とばらつき**: 変更前 (A) と変更後 (B) を A/B/A/B と交互に回し、中央値と幅 (最小・最大または四分位) を
   両方出す (GPU の熱・クロックの揺れ。[既存文書] で同じバイナリが 21〜35 ms 揺れた記録がある)。
8. **記録する条件**: 各タイルが実際に通った経路とフォールバックの有無、ONNX・エンジン・DLL のハッシュ、
   親と worker の実行ファイル、ビルド設定、rayon と ORT のスレッド数、`MIV_TRT_BENCH_LOOP` の値。
9. **測る値**: 1 枚の全体時間 (関数の入口から結果を返すまで)、段 0 の各区間、`unaccounted_ms`、VRAM の最大
   (親と worker を一定間隔で採取)、本体と worker の RAM の最大 (累積バッファは出力 1px あたり 16 byte)。
10. **応答性**: 少コアの条件とサムネイル生成の同時実行で、UI の frame 間隔とキャンセルの効き (§4 段 1 の 7)。
11. **データの場所**: 段 0 の隔離 (親と worker の両方に同じ場所を渡し、使ったパスを記録) を確かめてから GPU の計測を
    始め、利用者の `%APPDATA%\mimageviewer` のエンジンキャッシュとログを書き換えない。製品のバイナリは使わない。
12. **計測の場所 (2026-11-28 利用者指示)**: メイン PC は他のソフトが動いていて誤差が大きいので、速度の計測は
    他の作業をしていないサブ PC とサブ PC2 で行う。
    - **サブ PC** (デスクトップ、RTX 4060 Ti 16GB、Ada): A/B の速度比較の主な場所。TensorRT と DirectML の両方。
    - **サブ PC2** (ノート PC、RTX 3080 Laptop、Ampere): 2 つ目の GPU 世代での A/B と、§4 段 1 の 7 の応答性
      (コア数・電源 (AC 接続)・電源プランを記録)。
    - **メイン PC**: ビルドと CPU だけの完全一致テストだけを行い、GPU の速度の数値は採らない (動くことの確認に
      流した場合も、数値は比較に使わない)。
    - 受け渡し: サブ PC ではビルドしない (Build Tools が無い)。メイン PC で A (段 1 の前のコミット) と B (段 1 の後) の
      `bench_ai.exe` と、worker として起動される `mimageviewer-core.exe` を release で作り、DLL・モデル・TensorRT pack と
      合わせたキットを `\\tsclient\C` 経由で渡す。A と B は同じキットの中で別のフォルダに置き、A/B/A/B と交互に回す。
    - サブ PC の担当 (Remote Control の Claude Code) には、ターミナルからの `bench_ai` の実行だけを頼み、結果の JSON と
      ログを戻してもらう。画面操作は §4 段 1 の 7 の応答性の確認だけに使う。観測者は「サブ PC 担当」「サブ PC2 担当」と書く。
    - 数値の比較は同じ機械の記録どうしだけで行い、機械をまたいで比べない。RDP の接続の有無など、A と B で状態を揃える。

## 10. 利用者に決めてほしいこと

| # | 決めること | 選択肢と費用 |
| --- | --- | --- |
| 1 | 方式 | **A. 段 0 + 段 1 から始める (推奨)**: 配布物・初回体験は変わらず、TensorRT で約 15%・DirectML で約 5% (見込み、段 0 で確認)。実装は Codex で数日規模。<br>B. 段 0〜2 までまとめて進める: さらに数 % (worker 内の複製の削減。転送と CUDA graph の効果は未計測)。worker の IPC の版上げとエンジンの読み込み確認が加わる。<br>C. 段 4 (libaji) を目標にする: 対応モデルで 3 割前後の可能性 (作者の数値からの仮定)。許諾・新しい NVIDIA ランタイムの配布判断・初回のエンジン作成 (退行)・worker の作り直しが要り、規模は大きい |
| 2 | 作者への問い合わせ | **送る / 送らない / 段 1 の結果を見てから決める (推奨)**。段 1〜3 は libaji を使わないので問い合わせなしで進められる。段 4 を少しでも考えるなら、早めに送ると回答待ちの時間を並行にできる |
| 3 | 最初の段の範囲 | **段 0 + 段 1 (推奨)** / 段 0 だけ (計測の結果を見てから段 1 を決める) / 段 0〜2 |
| 4 | 段 3 の扱い | 段 1 の後に、タイルの大きさ・FP16 入出力などを 1 つずつ測ってから pack 更新を決める (推奨) / 今は扱わない |

### 10.1 利用者の決定 (2026-11-28)

- **段 0 (縮小版、§4 段 0 の「範囲」) + 段 1 だけを進める。** 利用者の判断: すべて行っても 1.5〜1.7 倍程度が上限で
  規模が大きいので、段 4 (libaji) は行わない。pack の更新で 1 割程度の改善なら、影響の大きさに見合わないので
  段 3 も行わない。ClaudeCode の見積もりでも、段 4 まで重ねた最良の場合で RRDB 系・TensorRT が約 1.8 倍、
  それ以外のモデルと DirectML は 1.2 倍前後 (未計測の見積もりの重ね合わせ) で、判断を変える材料は無かった。
- 段 2 (worker の I/O binding) も、見込みが 1 タイル 1 ms 前後 (約 2%) で検証の手間に見合わないので行わない。
- 作者への問い合わせは送らない。§7 の下書きは記録として残す。
- 速度の計測はサブ PC・サブ PC2 で行う (§9 の 12、利用者指示)。

## 11. 独立レビューの記録

### R1 (2026-11-28、Codex `gpt-6.1-sol` / xhigh / read-only、対象 `c562acd4c`)

レビュー担当は libaji / yosh / MangaJaNaiCLI のソースを開いていない。P1 は無し。指摘はすべて該当コードを
読んで妥当と判断し、本書へ反映した。

| # | 指摘 | 対応 |
| --- | --- | --- |
| P2-1 | `bench_ai --data-dir` だけでは worker が既定のデータの場所を使う (`trt_worker_pool.rs:142`、`lib.rs:1487`)、ログの初期化が引数より前 (`bench_ai.rs:225`) | §4 段 0 の 6: 親子に解決済みのパスを渡し、使ったパスを記録、隔離を確かめるまで GPU 計測をしない |
| P2-2 | バッファの使い回しには受け取り API の変更が要る (`trt_worker_pool.rs:748`、`trt_worker_lifecycle.rs:1413`)。DirectML は借用から直接変換していて、同じ形にするとコピーが増える。戻り先のある所有の決まりが要る | §4 段 1 の冒頭・1・2: 変更範囲に受け取り API を含め、プールの持ち主・戻りのチャネル・本数・キャンセル時の扱いを決めた。DirectML は段 0 で比べてから決める。§6.1 も直した |
| P2-3 | 段 2 で shm・pinned・CUDA graph の前提が区別されていない。ort rc.15 の `bind_output`・`from_raw`・`bind_input` の制約 | §4 段 2 を実現可能性の実験とし、出力の置き場所の 3 案、ort の制約、graph の前提、エンジン再利用の証拠を書いた |
| P2-4 | `unaccounted_ms` の式が入れ子・並行の区間を二重に数える。今の `bench_ai` の集計にも同じ誤り (`bench_ai.rs:519`・`543`) | §4 段 0 の 3: 推論スレッドの重ならない区間の式を定義、worker 内訳と blender は別枠、符号付き、bench の集計は置き換え |
| P2-5 | 割合・上限・因果の結論が証拠を超えている (`upscale_tile.ms` は送信の待ちと進捗通知を含む、区間の境界の違い、最後の blend、CPU 単体の測り方、session_run は GPU 計算だけではない、+8.8% の意味) | §0・§2.4 (注 1)・§2.5・§3・§4 段 3 を条件付きの見積もりに直し、「最大 2 割」と libaji との因果の記述を外した |
| P2-6 | ベンチが表示の経路 (上限付き・縮小)、透過の合成、デノイズ、動画、初回の範囲を含まない | §4 段 1 の 3 (1:1 の条件)、§9 の 5〜10 にケースと記録項目を追加 |
| P2-7 | `diff_images` は RGB だけ、PSNR と帯が無い。`bench_ai` の PNG は premultiplied をそのまま書く | §4 段 0 の 9: `Color32` (アルファ込み) の完全一致を判定にし、PNG 保存と帯の求め方を直す |
| P2-8 | ORT のプロファイルで H2D / 推論 / D2H が分かれる保証が無い、TRT は子プロセス。DXGI は呼んだプロセスだけで、前後 2 点では最大が出ない | §4 段 0 の 7・8 |
| P3-9 | GPL の一文が法的な断定に読める。ソースを読んだ経緯を残すべき | §5.2 をプロジェクトの方針としての書き方に直し、ソースを見た経緯を記録 |
| P3-10 | 今の確保失敗はタイルのエラーを返さない (`upscale.rs:857`) | §6.2 を直した (確保失敗は今と同じ、スレッドプール作成の失敗だけ単一スレッドで続ける) |

レビュー担当が「妥当」とした点: 段 0 を先にする推奨、1:1 経路の同値性 (両方の寸法が一致し、重みと加算順を
保つ場合)、行単位の並列化の同値性 (タイルは直列のまま)、route lease と一方向のフォールバックの記述、
固定形状のゼロ詰め・本体での scale 検出・重なりの計算、同期 1 タイルを保つ判断とモーダル化を採らない判断、
まれな失敗と段 4 の退行を相談に回す扱い、観測の出どころの書き分け、許諾を先にする扱い。

### R2 (2026-11-28、同じ Codex セッションの resume、対象 `976ddb136`)

R1 の P2-1・P2-3・P2-7・P2-8・P3-9 は解消、P2-2・P2-5・P2-6 は実質解消、P2-4 は一部解消との判定。
残った指摘と対応:

| # | 指摘 | 対応 |
| --- | --- | --- |
| P2-1 | 時間の式に DirectML 経路の区間が無い。全体の終点が作業用バッファの破棄の前。alpha と prep の重なりが不明 | §4 段 0 の 3: 経路ごとの 1 タイルの式、フォールバックしたタイルの扱い、破棄後の終点と呼び出し側の計測、alpha を別の項に |
| P2-2 | rayon の並列数を絞っても少コアの代用にならない (ORT の 4 スレッドと余ったコアが使える) | §4 段 1 の 7: 実機を正とし、代用は全プロセスの affinity 制限の近似と明記、できなければ未確認と記録 |
| P3-3 | CPU 単体の最終変換は近似、コピーは 2 方向の合計。§6.1 の「GPU の空きの大半は消える」が断定 | §1・§2.4 注 1・§6.1 を直した |
| P3-4 | §3 の表の段 1 の範囲が古い | 直した |
| P3-5 | スレッドプール作成失敗の単一スレッド継続に通知が無い (CLAUDE.md の割り切りはログ + 通知) | §6.2 に既存の AI 通知経路での 1 回の通知を足した |

### R3 (2026-11-28、同じセッションの resume、対象 `b9113348c`)

R2 の 5 件はすべて解消、新しい指摘なし。**設計レビューの未解決の指摘は無い**との判定。性能と互換性は、
実装時の §4・§9 の確認に残る。

### 段 0 の実装レビュー (2026-11-28、別セッションの Codex `gpt-6.1-sol` / xhigh / read-only、対象 `d5eee7b70`)

実装は Codex `gpt-6.1-sol` / high (別セッション)。関連テスト 50 件は ClaudeCode が `run-heavy.ps1` 経由の nextest で
流して成功 (メイン PC、CPU だけのテスト)。レビュー担当の起動フラグは `gpt-6.1-sol` / xhigh で、同じフラグの
ヘッダーでも確かめた (レビュー担当の本文に「別のモデルで動いている」との記述があったが、自己認識の誤りと判断)。
P1 は無し。指摘は 2 件で、どちらも該当コードを読んで妥当と判断し、`e767c3b56` で直した (同じレビュー担当が
解消を確認、未解決の指摘なし)。

| # | 指摘 | 対応 |
| --- | --- | --- |
| P2 | `bench_ai` のモデル準備時間にモデル全体の SHA-256 計算が混ざる | ハッシュを準備時間の計測の外へ移した |
| P3 | worker の起動ごとに data dir のログを無条件に出す | 明示の `--data-dir` があるとき、または親子の食い違い・未報告のときだけ出す |

### v5.10.0 取り込み前の最終確認 (2026-11-29、別セッションの Codex `gpt-6.1-sol` / xhigh / read-only、対象 `aca65b0ab`)

v5.10.0 に入れるのは段 0 と段 1 だけ (利用者決定 2026-11-28)。優先度の変更は `dfe62c8ca`、§13 の計装と試作は `83fc0a555` で
外し、master `ea64d5145` を取り込んだ (`aca65b0ab`)。この全体の差分 (`master...HEAD`) を見てもらった。

- 指摘なし。revert に残りが無く、`src/similar_index.rs`・`vendor/egui-wgpu`・`Cargo.toml`・`docs/ui-responsiveness.md` は
  master と同じ。master と両側で変更したファイルは無い。raw buffer の所有・fallback・キャンセル・blender 失敗の終了経路、
  出力の決定性、UI スレッドに待ちを足さないこと、worker が同じ exe で IPC の追加が省略可能な起動時の項目だけであることを
  確認した、という結論。実機でのキャンセル時間と少ないコア数での応答性は未確認のまま。
- テスト (ClaudeCode が run-heavy で実行): `cargo check -p mimageviewer --features dev-tools --bin bench_ai --bin mimageviewer-core`
  成功。`.\scripts\test-lib-full.ps1` (`aca65b0ab`) で 22049 件成功・113 件 skip。

## 12. 計測の記録

### 12.1 サブ PC2 (2026-11-28、観測者: サブ PC2 担当、集計: ClaudeCode)

- 機械: ノート PC、RTX 3080 Laptop (DXGI の名前、VRAM 16 GB)、ドライバ 32.0.15.7270、論理コア 16 (AI 用の
  スレッドプールは 4 本)、AC 接続、他の GPU 処理なし (サブ PC2 担当の報告)。TensorRT pack v3 (TRT 10.16.1.11、
  `ampere_plus`)。キット `kit-926-s1` (manifest SHA-256 `81b5c65c…f675`)、A = 段 0 (`e767c3b56`)、B = 段 1 (`56ce0b61f`)。
- 条件: 合成画像 3 種 (896×1152、2048×1931、897×1153 透過あり)、warmup 2 回 + 本番 3 回、A/B/A/B (各組 6 回ずつ)。
  全面出力。上限付き (2048、縮小あり) は「写真 (質感保持)」TensorRT だけ。
- 正当性: 全 19 組で、出力の寸法と `Color32` 全体 (アルファを含む) のハッシュが A と B で一致し、各回でも揺れなし。
  `unaccounted_ms` の絶対値は全 228 回で全体の 2.71% 以下。フォールバック・隔離の不一致・共有ファイルの変更なし。
- 「高速汎用」(`realesr_general_v3`) は TensorRT pack に含まれないため、TensorRT を指定した実行も全タイルが DirectML
  経路だった (`tile_routes` で確認)。下の表では DirectML の行だけを載せる。

呼び出し全体の時間の中央値 (ms、A → B、B/A):

| モデル | 経路 | 896×1152 | 897×1153 透過 | 2048×1931 |
| --- | --- | --- | --- | --- |
| 写真 (質感保持) `nmkd_siax_4x` | TensorRT | 2297 → 2216 (0.965) | 3181 → 3068 (0.964) | 9718 → 9125 (0.939) |
| 写真 (質感保持) | DirectML | 6017 → 5942 (0.988) | 7302 → 7224 (0.989) | 22774 → 22333 (0.981) |
| 漫画 (トーン保持) `realcugan_4x` | TensorRT | 365 → 250 (0.683) | 829 → 682 (0.822) | 5141 → 1207 (0.235) |
| 漫画 (トーン保持) | DirectML | 728 → 685 (0.941) | 1246 → 1186 (0.952) | 5534 → 2704 (0.489) |
| 高速汎用 `realesr_general_v3` | DirectML | 547 → 451 (0.825) | 956 → 836 (0.875) | 5169 → 1645 (0.318) |

上限付き (TensorRT、896×1152 → 長辺 2048): 2236 → 2186 (0.977)。

読み取り:
- A では blender が律速になる場面が多かった。2048×1931 の軽いモデルでは、推論スレッドが blender への送信で
  2.2〜2.4 秒待っていた (`send_wait_ms`)。blend の合計は 4.4〜4.9 秒から 0.7〜0.8 秒になり、待ちはほぼ 0 になった。
  §2.5 の「高速汎用は blender が律速の可能性が高い」は、この機械では当たっていた。
- finalize は 2048×1931 で 557〜574 ms から 163〜174 ms へ、896×1152 で約 55 ms から約 16〜19 ms へ短くなった。
- TensorRT の推論スレッドの変換 (`post_copy_ms`) は 0 になった (blender 側の `convert_ms` へ移った)。
- 推論の重い「写真 (質感保持)」では、推論 (worker の往復) が全体の大半を占めるので短縮は 3〜6%。§4 段 1 の 5 の見込み
  (RTX 4090 で約 15%) より小さい。この機械は推論が RTX 4090 より遅く (1 タイル約 107 ms)、CPU 側の割合が小さいためと
  読んでいる (未確認。RTX 4090 では計測していない)。
- 機械をまたいだ比較はしない。サブ PC (RTX 4060 Ti) の計測は、統括の調整で v5.9.0 rc2 の確認の後に行う。
- 段 1 の 7 (UI の応答性) は §12.3 で計測した。
- 大きな短縮 (「漫画 (トーン保持)」TensorRT 2048×1931 の 5.1 → 1.2 秒) が段 1 と関係ない時間 (初回のエンジン作成・
  キャッシュの読み込み) によるものではないことを確かめた: A でも warmup 2 回 (5078・5168 ms) と本番 3 回
  (5079〜5229 ms) が同じ水準で、計測は warmup の後だけ。A の内訳は blender への送信待ち 2.41 秒、worker の推論
  1.60 秒、finalize 0.57 秒ほか。B は送信待ち 0.004 秒、finalize 0.17 秒。worker の推論自体も A 1.60 秒 → B 0.72 秒と
  短くなっており、推論の合間に GPU が待たされるとクロックが下がるためと推測している (未確認)。

### 12.2 サブ PC (2026-11-28、観測者: サブ PC 担当、集計: ClaudeCode)

- 機械: デスクトップ、RTX 4060 Ti (DXGI の名前)、ドライバ 32.0.16.1088、論理コア 20 (AI 用のスレッドプールは 4 本)、
  他の GPU 処理なし (サブ PC 担当の報告)。キット・条件はサブ PC2 と同じ。
- 正当性: 全 19 組で出力のハッシュが A と B で一致し、各回でも揺れなし。フォールバック・隔離の不一致・共有ファイルの
  変更なし。`unaccounted_ms` は 228 回中 3 回だけ、全体の 3% をわずかに超えた (A の「高速汎用」896×1152 の 1 プロセス、
  3.04〜3.20%、約 20 ms)。B は全回 3% 以下。A 側 (段 0 の版) の DirectML 経路に 20 ms 前後の計装の漏れがあると読めるが、
  結論 (A/B の差) には影響しない大きさなので、今回は追わない。
- 「高速汎用」は TensorRT を指定しても DirectML 経路 (サブ PC2 と同じ)。

呼び出し全体の時間の中央値 (ms、A → B、B/A):

| モデル | 経路 | 896×1152 | 897×1153 透過 | 2048×1931 |
| --- | --- | --- | --- | --- |
| 写真 (質感保持) | TensorRT | 2013 → 1918 (0.953) | 2899 → 2722 (0.939) | 8168 → 7825 (0.958) |
| 写真 (質感保持) | DirectML | 5604 → 5578 (0.995) | 6856 → 6801 (0.992) | 20923 → 20825 (0.995) |
| 漫画 (トーン保持) | TensorRT | 427 → 270 (0.632) | 913 → 743 (0.814) | 1924 → 1112 (0.578) |
| 漫画 (トーン保持) | DirectML | 726 → 691 (0.952) | 1278 → 1219 (0.954) | 2702 → 2617 (0.968) |
| 高速汎用 | DirectML | 632 → 535 (0.845) | 1068 → 964 (0.903) | 1998 → 1817 (0.909) |

上限付き (TensorRT、896×1152 → 長辺 2048): 1944 → 1882 (0.968)。

読み取り:
- サブ PC は CPU が速く、A の blend の合計が 2048×1931 で約 1.6 秒 (サブ PC2 は 4.4〜4.9 秒)。そのため A でも blender の
  律速は軽く、短縮の幅はサブ PC2 より小さい。B の blend の合計は約 0.3 秒、finalize は約 240 ms → 約 120 ms。
- 「漫画 (トーン保持)」TensorRT 2048×1931 では、A の送信待ち 314 ms と変換 283 ms が消えた。worker の往復は
  830 → 774 ms とほぼ同じで、サブ PC2 で見えた「worker の推論自体も短くなる」差はこの機械では小さかった。
- どちらの機械でも、推論の重い「写真 (質感保持)」の短縮は TensorRT で 4〜6%、DirectML で 1% 未満。CPU 側の
  割合が大きい軽いモデルほど効く。

### 12.3 UI の応答性 (サブ PC2、2026-11-28、観測者: サブ PC2 担当、集計: ClaudeCode)

§4 段 1 の 7 の確認。手順は [計測ガイド](upscale-speed-926-bench.md) の「UI 応答性の A/B」。`--test-script` 版の A (`e767c3b56`) と
B (`56ce0b61f`) を同じシナリオで A/B/A/B (各 backend 2 巡) 回した。毎回新しい `--data-dir`、一覧 20 列・窓 1800×1000 で
約 200 セル、サムネイル用の 6000×4500 PNG と AI の対象 1920×1440 JPEG 10 枚。先頭をフルスクリーンで開き、
8 秒待つ → 0.6 秒おきに 6 回ページを送る → 10 秒待つ (約 26 秒)。TensorRT は「漫画 (トーン保持)」、DirectML は
「高速汎用」(どちらも 4x、出力 7680×5760)。TensorRT の回は最初の 1 枚だけ worker の起動前で DirectML 経路 (A・B 同じ)。

- 機械: Ryzen 9 5900HX (8 コア / 16 論理、AI 用のスレッドプールは 4 本)、RTX 3080 Laptop、AC 接続、Legion Performance Mode、
  RDP 接続 (サブ PC2 担当の報告と `environment.json`)。全 9 回 exit 0、時間切れなし、共有の pack の変更なし。
- 最初の試行 (結果は使わない) は AI が 1 回も動いていなかった (サブ PC2 担当が perf ログから気づいて停止)。フルスクリーンの AI は
  `ai_upscale_enabled` ではなく補正プリセットの `upscale_model` で決まるため。runner は `global_preset.upscale_model` を指定し、
  `upscale_begin` が無い回で止まるように直した。

1 枚あたりの時間 (`upscale_end.total_ms` の中央値) と `finalize_ms`:

| 経路 | A | B | finalize A → B |
| --- | --- | --- | --- |
| TensorRT 「漫画 (トーン保持)」 | 4166 ms (8 枚) | 1399 ms (20 枚) | 650〜800 → 190〜290 ms |
| DirectML 「高速汎用」 | 3221 ms (10 枚) | 1420 ms (20 枚) | 590〜750 → 220〜290 ms |

同じ約 26 秒の中で、B は A の 2〜2.5 倍の枚数を処理した (A は 1 回につき 4〜5 枚、B は 10 枚)。

UI スレッドの 1 フレームの update 時間 (`prev_update_ms`、2 巡を合わせた値):

| 区分 | 経路 | A: p95 / max / 50 ms 以上 | B: p95 / max / 50 ms 以上 |
| --- | --- | --- | --- |
| AI 実行中 (結果の前後 0.4 秒を除く) | TensorRT | 32.5 / 104 / 1.5% (n=969) | 38.8 / 98 / 2.3% (n=609) |
| AI 実行中 (同上) | DirectML | 36.2 / 104 / 2.1% (n=794) | 37.6 / 99 / 2.9% (n=483) |
| 結果が届いた直後 0.4 秒 | TensorRT | 29.7 / 37 / 0 件 (n=89) | 63.4 / 116 / 11 件 (n=208) |
| 結果が届いた直後 0.4 秒 | DirectML | 30.6 / 50 / 1 件 (n=120) | 57.0 / 130 / 11 件 (n=214) |

サムネイル: 全回で約 23 秒のあいだ作り続けた (AI と重なっていた)。DirectML は A/B とも 311〜317 枚で差なし。TensorRT は
A 313・330 枚、B 286・279 枚 (約 1 割少ない。B は同じ時間に 2.5 倍の AI を処理している)。

読み取り:
- 段 1 の効果は画面上の待ち時間でも大きく、この機械・この画像では 1 枚が 2.3〜3 倍速く出る。
- 代わりに UI の引っかかりが少し増えた。AI 実行中の 50 ms 以上のフレームは 0.8 ポイント増 (最大は約 100 ms で同じ)。
  増え方が目立つのは **結果が届いた直後**で、B では次の画像の処理 (4 本のプールでの blend) が、結果の GPU 転送・縮小と
  同時に始まる。A では次の画像の CPU 処理が 1 本だったので、この重なりが軽かった (推定、未確認)。
- キャンセルはこのシナリオでは 1 度も起きなかった (ページ送りの先が先読み中の画像で、取り消す対象が無かった)。
  キャンセルの効きは段 1 の単体テスト (各タイル後のキャンセル) に頼っており、実機の値は採れていない。

### 12.4 AI 用プールの優先度を下げた版 C (サブ PC2、2026-11-28、観測者: サブ PC2 担当、集計: ClaudeCode)

§12.3 の「結果が届いた直後の引っかかりは、次の画像の blend (4 本のプール) との CPU の取り合い」という推定を確かめるため、
プールのスレッドだけを `THREAD_PRIORITY_BELOW_NORMAL` にした C (`de6b561f9`、独立レビュー指摘なし) を B と比べた。
手順・条件は §12.3 と同じで、warmup 1 回 + 3 巡 × TensorRT/DirectML × B/C (計 13 回、全回 exit 0、各回 10 枚処理)。

| 区分 | 経路 | B: p95 / max / 50 ms 以上 | C: p95 / max / 50 ms 以上 |
| --- | --- | --- | --- |
| AI 実行中 (結果の前後 0.4 秒を除く) | TensorRT | 39.0 / 159 / 2.0% | 38.6 / 144 / 2.2% |
| AI 実行中 (同上) | DirectML | 39.8 / 150 / 3.1% | 37.1 / 130 / 2.9% |
| 結果の前後 0.4 秒 | TensorRT | 44.3 / 123 / 3.9% | 39.8 / 129 / 3.1% |
| 結果の前後 0.4 秒 | DirectML | 42.0 / 143 / 4.4% | 40.5 / 114 / 4.0% |

1 枚あたりの時間は B 1396〜1420 ms、C 1430〜1431 ms。サムネイルは DirectML で C がやや多く (310〜321 枚 / 283〜296 枚)、
TensorRT で C がやや少ない (269〜273 枚 / 273〜293 枚)。

読み取り: 優先度を下げても、結果の直後の引っかかりは回ごとの揺れの範囲でしか変わらなかった。CPU の取り合いという推定は
支持されない。結果の前後 0.4 秒の 50 ms 以上のフレーム (B 40 件・C 39 件) では、時間の中央値 84%・67% がフルスクリーンの
viewport の描画 (`slow_frame_breakdown.fullscreen_viewport_ms`) で、background poll は 1% だった。
B で GPU が切れ目なく推論に使われるようになったことによる GPU 側の待ちの可能性があるが、確かめていない。

### 12.5 結果の直後の引っかかりの内訳 (§12.3・§12.4 の perf ログを再集計、ClaudeCode)

新しい計測はしていない。§12.3 (A/B) と §12.4 (B/C) の perf ログを、フルスクリーンの viewport の内訳
(`fs_viewport_breakdown`) と GPU へのテクスチャ転送 (`texture_delivery_submitted`) で読み直した。

- 遅いフレーム (viewport の描画が 50 ms 以上) の時間は、ほぼ全部が `eframe_show_ms` (eframe の描画と GPU への受け渡し) で、
  アプリ側の処理 (`central_ms`・`media_ms` など) は 1〜2 ms。
- AI の結果 1 枚ごとに、7680×5760 の RGBA (176,947,200 byte、mipmap あり) を GPU へ渡すフレームが 1 回ある。この
  フレームは **A・B・C のどれでも必ず遅く**、`eframe_show_ms` の中央値は約 80 ms (A 78〜82、B 81〜82、C 75〜83 ms)。
- 計測区間の中で、AI の結果の転送を含む遅いフレームの数は、転送の回数とすべての回で一致した
  (DirectML: A 3 回、B・C 6 回。TensorRT: A 2 回、B・C 3〜4 回)。それ以外の遅いフレームは A 3〜5 件、B 2〜10 件、
  C 4〜8 件で、はっきりした差は無い。

読み取り: 結果の直後の引っかかりは、AI の結果を GPU へ渡す 1 回分の描画 (約 80 ms) で、段 1 の前からある。段 1 は
1 枚あたりのこの費用を変えておらず、同じ時間に表示する結果の枚数が増えた分だけ回数が増えて見えていた。§12.3 で
「結果の前後 0.4 秒」に B の遅いフレームが集まって見えたのは、この転送が B では終了から 0.3〜0.4 秒後に来る回が多く (最短 0.27 秒) 窓に入り、
A では最短でも 0.7 秒後で窓の外に出ていたため。CPU の取り合い (§12.4 で否定) も、段 1 による GPU の待ちも、説明には要らない。
転送そのものの費用 (出力の全画素を mipmap 付きで 1 フレームに渡す) は段 1 とは別の既存の課題。

## 13. 別件の調査: 大きいテクスチャの転送で 1 フレーム止まる件 (2026-11-28、ClaudeCode)

§12.5 で見つけた「AI の結果ごとに約 80 ms 止まる」の原因の特定と、直し方の候補。段 1 とは別件で、実装は下記「0 の計装」のみ。
新しい計測はしておらず、§12.3・§12.4 の perf ログの再集計とコードの読み取りに基づく。

**v5.10.0 には入れない (利用者決定 2026-11-28)**: v5.10.0 に入れるのは段 1 だけ。この節の計装 (§13.5 の
`vendor/egui-wgpu` の `create_texture_us` 等と `frame/viewport_paint`) と試作 (§13.6 の `texture_upload_spike`) のコードは
このブランチから外し (`83fc0a555`)、履歴ごとブランチ `claude/upscale-926-texture-diag` に残した。以下の記録と計測値は
そのブランチのコードで取ったもの。§13.4 の 2 に取り組むときは、そのブランチから計装を取り込み直す。

### 13.1 経路 (コードの参照)

- フルスクリーンの AI の結果は「最終合成」の経路で表示される (`ensure_final_composite_texture_impl`、`src/app.rs:95577`)。
  旧来の `poll_ai_upscale` (`src/app.rs:87635`) は今回のログでは使われていない (`job_ready` が 0 件)。
- 合成した画素は `final_prepare::final_upload_pixels` (`src/app/final_prepare.rs:130`、8192 を超えるときだけ縮める) を通り、
  `ctx.load_texture(..., DISPLAY_IMAGE_TEXTURE_OPTIONS)` (`src/app.rs:95776`) で全画素のまま登録される。
  `DISPLAY_IMAGE_TEXTURE_OPTIONS` は LINEAR + mipmap (`src/app.rs:453`)。
- `load_texture` 自体は egui への登録だけで速い (`final_composite_build.upload_ms` は 0.004 ms)。実際の転送は、その次の
  フルスクリーンの viewport の描画 (`eframe_show_ms`) の中で、`vendor/egui-wgpu/src/renderer.rs:662` の
  `update_texture_with_submission` が行う: `queue.write_texture` で level 0 の全画素を渡し (`:694`)、続けて
  `MipmapGenerator::generate` で mip chain を GPU の render pass で作る (`:839`)。どちらも UI スレッドの描画の中にある。
- 1 フレーム 1 枚のペーシング (`fs_upload_backlog`) は枚数を制限するもので、1 枚の大きさは分けない。

### 13.2 観測 (perf ログの再集計)

フルスクリーンの描画フレームのうち、ほかの転送と重ならずに大きいテクスチャを 1 枚だけ渡したフレームの `eframe_show_ms`:

| 1 枚の大きさ | 中身 | フレーム数 | 中央値 | 範囲 |
| --- | --- | --- | --- | --- |
| 108.0 MB (6000×4500) | サムネイル用の PNG がフルスクリーンの先読みに入ったもの | 120 | 39.5 ms | 17〜68 ms |
| 176.9 MB (7680×5760) | AI の結果 | 89 | 77.6 ms | 54〜138 ms |
| (転送なし) | — | 3766 | 10.2 ms | p90 16.8 ms |

- AI に限らず、大きい静止画を 1 枚渡すたびに同じ形で止まる。これは [ui-responsiveness.md §3](ui-responsiveness.md) の
  「20MP RGBA で 26〜58 ms」と同じ種類の既存の費用で、AI の 4x の結果 (44MP) はその中で最も大きい例。
- §12.5 で「それ以外」に数えた遅いフレームの一部は、この試験用の 6000×4500 の PNG がフルスクリーンの先読み (先頭からの後方の先読みでフォルダの末尾へ回り込んだもの、
  a09 の先の b 側) に入った転送だった。
- 大きさに比例していない (1.64 倍の大きさで約 2 倍の時間)。CPU での複写、転送用の一時領域の確保、mipmap の生成、
  GPU の待ちのどれが主か、今の計装では分けられない (egui-wgpu の描画の内訳はルートの viewport だけを記録していて、
  フルスクリーンの viewport は合計の `eframe_show_ms` しか無い)。

### 13.3 mipmap と全画素が要る理由

- 通常の静止画の縮小表示は level 0 からの Lanczos3 の 1 経路で、mip を使わない
  ([display-pipeline.md](display-pipeline.md) の「mip chain を保持する経路」、[dot-by-dot-and-downscale-plan.md](dot-by-dot-and-downscale-plan.md))。
  比較 (wipe/diff) と 360 度パノラマは、元の texture から自前の texture と mip を作る。表示用 texture の mip chain を
  直接使う箇所は、Lanczos の出力が無いときの暫定描画やナビゲータなどの縮小描画が候補だが、全部は洗い出していない。
- 全画素は拡大表示 (原寸・拡大で AI の細部を見る) に要る。表示サイズに縮めて渡すと、拡大したときの画質が今より落ちる。

### 13.4 直し方の候補

| 案 | 中身 | 効果の見込み | 費用・影響 |
| --- | --- | --- | --- |
| 0. 計装 | `update_texture_with_submission` の中の `write_texture` と mip 生成の時間、フルスクリーンの viewport の acquire / present の待ちを perf に出す | 直し方を選ぶ根拠になる。それ自体は速くしない | `vendor/egui-wgpu` の変更 (共有の土台なので lib 全件を流す)。サブ PC2 の既存のキットで再計測できる |
| 1. 転送用の領域の使い回し | `write_texture` の代わりに、使い回す転送用 buffer へ帯ごとに書き、`copy_buffer_to_texture` で渡す | 一時領域の確保とページ割り当ての分が主なら大きく減る (未計測)。複写そのものは残る | `vendor/egui-wgpu` の中だけ。常駐する buffer の分だけメモリが増える (帯の大きさで上限を決める) |
| 2. 転送を UI スレッドの外へ | worker で texture の作成・書き込み・mip 生成を行い、出来上がりを native texture として登録する | UI スレッドの複写は無くなる。GPU 側の待ちは残る | 大きい。最終合成・編集結果などの `TextureHandle` 前提 (VRAM 会計、keep-set、Lanczos の入力、複数ウィンドウ) に広く波及する。複数ウィンドウの所有境界に触れるので、実装前の独立レビューが要る |
| 3. mip を作らない / 後回し | 表示用 texture は level 0 だけにし、mip を使う箇所だけ自前で作る | mip 生成が主なら減る | 使う箇所の洗い出しが要る (§13.3)。縮小の暫定描画の見た目が変わり得る |
| 4. 表示サイズに縮めて渡す | AI の結果を画面に合わせて縮めてから渡す | 大きく減る | 拡大表示の画質が落ちる (今の使い方の退行)。利用者への相談が要り、勧めない |
| 5. 割り切る | 今のまま記録だけ残す | — | AI の結果に切り替わる瞬間に 1 回、約 80 ms (大きい写真は約 40 ms) 止まる。その瞬間に画面の操作 (ドラッグ・拡大縮小) をしていなければ気づきにくい |

勧め: 0 → (結果を見て) 1 の順。1 は `vendor/egui-wgpu` の中で閉じ、アプリ側の所有の構造を変えない。2 は効果が最も確実だが
規模が大きいので、0 で複写が主と分かり、1 で足りないときに検討する。AI の結果だけでなく、大きい写真の先読みにも効く。

**0 の計装の実装記録**: `gpu.texture_delivery_submitted` に `create_texture_us` / `write_texture_us` /
`mipmap_generate_us` を追加した。整数の µs で、それぞれ texture の作成、`queue.write_texture`、
`MipmapGenerator::generate` の呼び出しにかかった CPU の壁時計時間を表す (GPU 完了の時間ではない)。
実行しなかった区間は null、計測して 1 µs 未満なら 0 とし、mip generator の初回作成は mip の値に含めない。
process 全体の observer は viewport の役割を分けず、描画の終了時 (途中で戻った場合も含む) に
`frame.viewport_paint` を出す。`viewport` は `ViewportId.0.value()` 全体の 16 桁大文字16進文字列
(先頭を 0 で埋め、接頭辞なし) で、`textures_ms` / `buffers_ms` /
`acquire_ms` / `encode_ms` / `submit_ms` / `release_ms` / `present_ms` と、`meshes` / `vertices` / `indices` /
`delta_set` / `delta_free` / `delta_bytes` / `presented` を記録する。途中で戻って完了していない段の値は 0 のまま。
ROOT の既存の `root_outside` は同じ時計の値を使って残す。texture の 3 区間は paint の段の内訳であり、再加算しない。
perf 無効時は有効判定のみで、新しい時計の読み取り、メタデータの収集・確保、event の出力を行わない。
描画の結果・順序・提出・解放と、detached を含む viewport の経路・所有は変更していない。

### 13.5 計装版 D の計測 (サブ PC2、2026-11-28、観測者: サブ PC2 担当、集計: ClaudeCode)

§13.4 の 0 (計装、`bbb1dbc8a`・`47595c511`、独立レビューで指摘 1 件 → 修正後に残りなし) を入れた D (`a0ba83faf`) を、
§12.3 と同じシナリオで warmup 1 回 + 2 巡 × TensorRT/DirectML (計 5 回、全回 exit 0、各回 AI 10 枚) 回した。
大きいテクスチャの更新 1 件ごとの CPU 時間 (`texture_delivery_submitted`) と、それを適用したフルスクリーンの viewport の
描画の段 (`viewport_paint`、すべて同じ viewport) の中央値:

| 1 枚の大きさ | 件数 | 作成 | `write_texture` | mip の生成 (提出まで) | 描画の textures 段 | acquire / present |
| --- | --- | --- | --- | --- | --- | --- |
| 108 MB (6000×4500) | 36 | 12.5 ms | 19.9 ms (最大 34.0) | 1.6 ms | 33.5 ms | 0.0 / 0.7 ms |
| 177 MB (7680×5760、AI の結果) | 19 | 12.5 ms | 53.1 ms (最大 99.5) | 1.7 ms | 67.5 ms | 0.0 / 0.7 ms |
| (転送なし) | 3976 | — | — | — | 0.0 ms | 0.0 / 0.6 ms |

読み取り:
- 止まっている時間は、ほぼ全部が UI スレッドの CPU の時間で、textures 段 = 作成 + `write_texture` + mip の提出。
  GPU の待ち (acquire・present) は転送のあるフレームでも無いフレームと同じで、**GPU の取り合いではない**。
- 最大は `write_texture` (177 MB で 79%)。大きさ 1.64 倍で時間 2.7 倍と比例より重く、単純な複写だけでなく、転送用の
  一時領域の確保とその初回の書き込み (ページの割り当て) が効いていると読める (未確認)。
- texture の作成は大きさによらず約 12.5 ms (mip chain を含む VRAM の確保)。
- mip の生成は CPU 側 1.7 ms で、GPU の実行は非同期。§13.4 の 3 (mip を作らない) の効果は小さい。

§13.4 の候補の見直し:
- 1 (転送用の領域の使い回し) は最大の `write_texture` を狙う。効果は「確保とページ割り当て」の割合しだいで、純粋な複写
  (177 MB で 10〜20 ms 程度の見込み) は残る。作成の 12.5 ms も残る。小さい試作で `write_texture` と「使い回す領域への
  複写 + `copy_buffer_to_texture`」を比べれば、本実装の前に効果を確かめられる。
- 2 (UI スレッドの外で作成と書き込み) は、作成と書き込みの両方 (177 MB で約 66 ms) を UI スレッドから外せる唯一の案。
  規模は §13.4 のとおり大きい。
- 3 (mip を作らない) は効果が小さいので外す。

### 13.6 転送用の領域の使い回しを確かめる試作

`texture_upload_spike` は本体を初期化しない、窓・surface のないコンソール用バイナリ。
製品コード・vendor の変更前に、§13.5 の `write_texture` の費用と、領域の再利用による変化を調べる。
DX12 の高性能 adapter を要求し、実際の adapter 名・backend・driver / driver_info・device limits を記録する。
ネットワーク・data dir・設定は使わない。乱数画像は固定 seed の xorshift32 で大きさごとに 1 回だけ、計測の外で作る。
6000×4500 (108,000,000 byte) と 7680×5760 (176,947,200 byte) に、次の 10 方式を各 12 回適用し、最初の 2 回を集計から除く。

- `create_texture_only`: texture の作成だけ。mip 数・RGBA8 の形式・usage・view_formats は本体の renderer に合わせる。
- `write_texture_full`: 毎回新しい texture の level 0 に、全体を 1 回の `queue.write_texture` で渡して submit。
- `write_texture_4_bands` / `write_texture_16_bands`: 行の帯に分けて `queue.write_texture` を呼び、最後に 1 回 submit。
- `belt_16_MiB` / `belt_64_MiB`: case 内で同じ `StagingBelt` と転送先 GPU buffer を使い回す。
  1 chunk に入る最大の行数を 1 帯とし、`StagingBelt::write_buffer` の mapped view に複写、
  `copy_buffer_to_texture` を積み、`finish` / submit する。API の `write_buffer` は別 buffer へのコピーを積むため、
  経路は staging → 再利用する GPU buffer → texture の 2 コピーとなる。再利用する GPU buffer は chunk と同じ大きさで、
  case の開始前に 1 本だけ確保する。各帯の texture へのコピーを、その buffer の次の上書きより前に積む。
  `bytes_per_row` は 256 byte に揃える。6000 幅の 24000 → 24064 byte の行の詰め直しと padding の 0 埋めも計測内。
- `belt_direct_16_MiB` / `belt_direct_64_MiB`: `StagingBelt::new_with_buffer_usages` の
  `MAP_WRITE | COPY_SRC` の chunk を使い回す。`allocate` が返す slice の mapped view へ複写し、
  view を解放してから、その chunk と slice の offset を指定して `copy_buffer_to_texture` を積む。
  中継の GPU buffer は確保しない。allocation の alignment は `COPY_BUFFER_ALIGNMENT` (4 byte) と
  行の 256 byte の両方を満たす 256 byte (両定数の大きい方)。帯・行の詰め直し・padding・計時・
  `finish` / submit・計測外の recall / 完了待ち・chunk の再利用判定は中継方式と共通にする。
- `cpu_copy_reused_pages`: 全ページへ事前に書き込んだ CPU 領域への `copy_from_slice` だけ。
- `cpu_copy_fresh_vec`: 毎回、新しい Vec の確保と初期化の複写 (余分な 0 埋めはしない)。allocator / OS がページを
  再利用する可能性はあるので、「毎回新しい物理ページを割り当てる」試験とは区別する。

mip chain の領域は確保するが、mip の生成は行わず、level 0 の転送だけを比較する。
`cpu_ms` は texture の作成開始から転送・encoder の作成/finish・submit の終了まで (作成だけの方式は作成まで)。
`create_ms` / `transfer_ms` / `submit_ms` も分けるので、§13.5 の作成・`write_texture` と照合できる。
`device.poll(wait_indefinitely)` は各回の CPU 計測の外で実行し、`poll_wait_ms` に分ける。
belt は submit 後に `recall`、poll で GPU 完了と map callback を待ち、もう一度 `recall` して返った chunk を回収する。
`recall_ms` も CPU 計測の外に分け、poll の値には map callback の処理が含まれる。
texture・Vec の破棄と計測用メタデータの構築も計測外。CPU 複写の値に GPU 待ちはない (null)。

コンソールは CPU 全体・GPU 待ちの中央値/最小/最大と、作成・転送・submit の中央値を表で出す。
`--out` 指定時だけ、そのパスへ JSON を書く (親フォルダがなければ作る)。JSON は条件・adapter・各 case の layout / 帯、
全 12 回の値と warmup 印、集計区間の中央値/最小/最大を含む。
各 case の `belt_path` は `via_buffer` / `direct` (belt 以外は null)。直接方式の
`reusable_gpu_buffer_bytes` は null とし、中継方式の追加 buffer と区別する。条件には直接方式の経路と alignment も記録する。
belt の各回の前・submit 後・回収後には、公開 Debug が示す active / closed / free chunk 数と元の文字列を計測外で記録する。
`peak_belt_chunks`、初回の後の増加数 `new_belt_chunks_after_first`、全 chunk が回収されて増加がないことを示す
`belt_reuse_verified` を出す。公開の counter API はないため Debug の形式から数を取り出すが、取れなければ 1 行のログと
null で済ませ、再試行しない。再利用の判定が false / null なら、速度だけから再利用の効果と判断しない。

メイン PC でのビルド (ClaudeCode が実行):

```powershell
cargo build --release --features dev-tools --bin texture_upload_spike
```

生成した単独の exe をサブ PC2 のローカルフォルダ (例 `C:\miv-bench-926\spike`) へコピーし、ほかの GPU 作業を止めて実行する。
このバイナリは本体の runtime・モデルの DLL やデータを初期化しない。

```powershell
& C:\miv-bench-926\spike\texture_upload_spike.exe --out C:\miv-bench-926\spike-results\upload-01.json
```

`--out` を省くとコンソール出力だけで、実行ファイルの横などへ既定のファイルを作らない。
方式は同じ順で逐次実行する。ほかの試験や機械の値を混ぜず、まず同じ実行内の `transfer_ms` と CPU 全体を比較し、
GPU 待ち・再利用判定も併記する。

#### 試作の計測結果

2026-11-28、サブ PC2 (RTX 3080 Laptop、DX12、driver 32.0.15.7270、AC 接続・RDP 接続)、観測者: サブ PC2 担当、集計: ClaudeCode。
`e0252eaf5` を 2 回続けて実行 (各 exit 0、各 9 秒)。各方式 12 回のうち最初の 2 回を除いた中央値で、2 回の値はほぼ同じ
(差は 7680×5760 の `write_texture_4_bands` の 1 回目の外れ値を除いて 0.5 ms 以内)。belt は全方式で
`new_chunks_after_first=0`・`reuse_verified=true` (2 回目以降は領域が使い回されていた)。2 回目の値 (ms):

| 方式 | 6000×4500: 作成 / 転送 / CPU 全体 | 7680×5760: 作成 / 転送 / CPU 全体 | GPU 完了待ち (7680×5760、参考) |
| --- | --- | --- | --- |
| 作成だけ | 9.5 / — / 9.5 | 9.3 / — / 9.3 | — |
| `write_texture` 1 回 (今の方式) | 9.7 / 6.1 / 16.1 | 9.7 / **18.6** / 28.3 | 28.9 |
| `write_texture` 4 帯 / 16 帯 | 9.6 / 6.3〜6.4 / 16.1 | 9.6 / 16.9〜17.0 / 26.6 | 28.4〜28.7 |
| belt 中継 16 / 64 MiB | 9.7 / 6.2 / 15.9〜16.0 | 9.8 / 10.0〜10.3 / 19.9〜20.3 | 27.5〜27.6 |
| belt 直接 16 / 64 MiB | 9.5〜9.7 / 6.0〜6.1 / 15.7〜15.8 | 9.8 / **9.7〜10.1** / 19.6〜19.8 | 26.7 |
| CPU の複写だけ (ページ割り当て済み) | — / 5.8 / 5.8 | — / 9.5 / 9.5 | — |
| CPU の複写だけ (毎回新しい Vec) | — / 12.2 / 12.2 | — / 20.1 / 20.1 | — |

belt を使う方式は、使い回すために持ち続ける領域が 1 枚分の大きさになる (16 MiB 単位で 7680×5760 は 11 個 = 176 MiB、
64 MiB 単位で 3 個 = 192 MiB。6000×4500 は 7 個 / 2 個)。1 回の submit で全部の帯を送るため。

読み取り:
- 7680×5760 では、領域の使い回しで転送が 18.6 → 約 10 ms になり、使い回した CPU 領域への単純な複写 (9.5 ms) とほぼ同じになる。
  1 枚あたりの CPU 全体は 28.3 → 19.7 ms (約 30% 減)。6000×4500 では差が無い (今の `write_texture` が既に複写と同じ 6 ms)。
  大きさで差が出るのは、今の方式の一時領域の確保が 108 MB では安く 177 MB では高いためと読める (境界と理由は未確認)。
- 作成の約 9.5 ms はどの方式でも残る。
- この試作は他の処理が無い状態の値。§13.5 の本体の中 (サムネイル生成と AI が同時に動いている状態) では、同じ大きさで
  作成 12.5 ms・`write_texture` 53.1 ms (6000×4500 は 19.9 ms) と、試作の約 3 倍かかっていた。本体で大きい転送が起きた
  23 回はすべてサムネイル生成中で、同時の処理による差かどうかは分けられていない (未確認)。

判断の材料 (§13.4 の 1 を本実装する場合):
- 効果: 静かな状態では 177 MB の 1 回で約 9 ms 減 (28 → 20 ms)。108 MB 以下では効果なし。本体の中での効果は、上の約 3 倍の
  差がどこから来るかしだいで、計測していない。止まる時間がなくなるわけではない (作成と複写は UI スレッドに残る)。
- 費用: `vendor/egui-wgpu` の texture 更新を belt に置き換える変更と、最大の 1 枚分 (約 180 MB) の転送用の領域を持ち続ける
  メモリ (または使わないときに解放する仕組み)。
- 止まる時間を UI スレッドから実際になくせるのは §13.4 の 2 (UI スレッドの外での作成と書き込み) だけ。

利用者の決定 (2026-11-28): §13.4 の 1 (転送用の領域の使い回し) は本実装せず、この記録だけを残す。静かな状態でも
177 MB の 1 回で約 9 ms 減るだけで、約 180 MB の領域を持ち続ける費用に見合わないため。試作 `src/bin/texture_upload_spike.rs`
(`dev-tools` feature 限定) は、§13.4 の 2 を検討するときの比較用にブランチ `claude/upscale-926-texture-diag` に残す。
