# §1.926 AI アップスケールの GPU 処理と転送の高速化 — 内容確認と設計

- 状態: **設計案 (利用者の判断待ち)。製品コードは未変更、収録版未定。** 作者への問い合わせはしていない
  (§7 の下書きは未送信)。§1.925 (MangaJaNai モデル) は別セッションで設計中で、本書はモデルの追加を扱わない。
- 正本の項目: [backlog-on-hold.md §1.926](backlog-on-hold.md)。関連する既存設計:
  [TensorRT worker](tensorrt-worker-design.md)・[TensorRT のライセンス](licensing-tensorrt.md)・
  [TensorRT pack の配布](tensorrt-pack-distribution.md)・[補正と AI](preset-and-adjustment.md) §3.2・§7。
- 作成: 2026-11-28 (ClaudeCode Opus 5.5 / high)。独立レビューの記録は §11。

## 0. 結論の要約

1. **今の TensorRT 経路で一番大きいのは GPU の推論そのもの (約 7 割)**。次が、GPU を止めたまま本体側の
   CPU で行っている「出力の受け取りコピー (共有メモリから) と変換」(約 15%)、その次が推論後の
   「累積バッファから画像への変換」(約 6%)。worker 内の処理と JSON の往復は数 % で小さい (§2)。
2. 公開されている libaji の作者の計測では、RTX 4090 で libaji 自身の TensorRT 経路と mIV の現在の速度は
   **1 メガピクセルあたりほぼ同じ水準**で、libaji が速いのは **ESRGAN 系の独自 CUDA カーネル (約 1.6 倍)** の部分。
   これは実験的な位置づけで、移植・同梱には作者の許諾が要る。GPU 内でのタイル分割・結合や転送の削減だけでは、
   mIV では最大でも 2 割程度の短縮と見積もる (§2.5・§3)。
3. 推奨は、**段 0 (計装) → 段 1 (本体 CPU 側の直列部分を外す小さな修正、配布物の変更なし、DirectML にも効く)**
   を先に行い、計測結果を見てから、段 2 (worker の I/O binding)・段 3 (エンジンの作り直しを伴う変更)・
   段 4 (libaji の独自カーネル) を個別に判断する形 (§4)。段 1 の見込みは TensorRT の重いモデルで
   1 枚あたり約 15% の短縮、DirectML で約 5%、軽量モデル (高速汎用) はブレンドが律速なら 2 割以上 (未計測)。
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
    `compute_tiles` / `extract_tile` / `build_tile_output` / `blend_tile` と最終変換をそのまま複製し、
    推論の代わりに固定の配列を使って CPU 側の各処理だけを測った (GPU は使っていない、製品は起動していない)。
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
| GPU 推論 (worker の session_run、H2D/D2H 込み) | 20 × 35 ≒ 700 ms | 約 73% | [利用者 perf] |
| └ うち重なりの重複計算 | 約 150 ms | (約 16%) | タイル配置からの計算 |
| 本体の直列 CPU (shm から Vec、build_tile_output、extract、JSON 往復) — この間 GPU は止まっている | 20 × 約 7 ≒ 140 ms | 約 15% | 42 ms − 35 ms − 0.8 ms。内訳は [CPU 単体] と合う |
| worker 内のその他 | 20 × 0.8 ≒ 16 ms | 約 2% | [利用者 perf] |
| blend (blender スレッド、推論と並行) | 20 × 13 ms、表に出ない | 0% (隠れている) | [CPU 単体]。13 ms < 35 ms |
| finalize (累積 → Color32) | 約 56 ms | 約 6% | [CPU 単体]、[利用者 perf] の後段 68〜87 ms と合う |
| 結果の受け渡し・final composite | 約 20〜30 ms | 約 3% | [利用者 perf] 後段の残り |
| モデル準備・エンジン読み込み | 初回だけ数秒 (2 回目以降 0) | — | [利用者 perf] |
| GPU へのテクスチャ転送 (描画時) | 未計測 | — | 3584×4608×4 = 66 MB。計装が要る |

**読み取り**: 共有メモリ IPC そのものは小さい。時間を食っているのは「GPU の計算」と「GPU を止めて行う本体側の
変換」。後者は GPU 内での処理に移さなくても、本体側の並べ方を変えれば GPU の裏に隠せる。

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
  [利用者 perf] 896×1152 (1.03 MP) の別モデル (RRDB 系の「写真 (質感保持)」) で約 880 ms。1 MP あたりでは
  libaji の TensorRT 経路が約 820 ms、mIV が約 850 ms で、**ほぼ同じ水準**。モデル・タイル・重なり・
  TensorRT の版・ハードウェア互換モードがどれも違うので、改善率の根拠にはしない (§9 の手順で揃えて測る)。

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
| 効果の見込み (TensorRT の重いモデル) | 独自カーネルが使えるモデルで GPU 部分が約 1.5〜1.6 倍 ([libaji 作者])、合計で 3〜4 割短縮の可能性。使えないモデル (RealCUGAN 等) は TensorRT 経路のままで、mIV と大差なし | 段 1 の後に残る転送と待ちで約 5〜8%。CUDA graph は 0〜5% (未計測)。GPU 内のタイル処理を自作しても、段 1 の後では追加効果は小さい | 約 15% (§2.4 の 140 ms と finalize 約 45 ms の大半) |
| DirectML 利用者 | libaji の DirectML 経路は GPU 内タイル処理を持つが、静止画での効果は公開数値がない | ほぼ無し (I/O binding は DirectML では D3D12 資源が要り、範囲外) | 約 5%。高速汎用は blend 律速なら 2 割以上 |
| 規模 | 大。新しい DLL 群の配布、worker の作り直し、エンジンの作り方の変更、モデルの対応判定、失敗時の扱い | 中。worker の推論部分と IPC (版を上げる) | 小。`upscale.rs` の中だけ |
| 配布物 | **変わる**。TensorRT 11 / CUDA 13 のランタイム、GPU 世代ごとの builder resource と trtexec (libaji の README)、または TensorRT for RTX。mIV は 2026-04-28 に builder resource を配らず事前作成エンジンで代替すると決めており ([licensing-tensorrt.md](licensing-tensorrt.md))、そこから外れる | 段 2 は変わらない (エンジンをそのまま使えることを確認する条件付き)。段 3 は pack の作り直し | 変わらない |
| 初回の体験 | libaji の TensorRT はモデル・タイル・GPU・版ごとに初回数分のエンジン作成 (README)。今の「pack を入れればすぐ速い」から**退行**する | 変わらない (段 3 は pack 更新のダウンロード) | 変わらない |
| ライセンス | 作者の許諾が前提 (明示ライセンスなし、§5) | 公開文書から実装する限り、libaji のコードは使わない | 自前のコードのみ |
| 画質 | 独自カーネルは fp16 の累積で TensorRT と差が出る。MangaJaNai ESRGAN では fp32 比で 22〜35 dB の差があると作者が記載 | エンジンを変えなければ同じ | 画素値は完全一致を条件にする |

**GPU 内でのタイル分割・結合 (libaji の方式) を mIV で自作する案を推奨しない理由**: この方式が減らすのは
§2.4 の「本体の直列 CPU」「worker 内」「finalize」と転送で、合わせて約 2 割。段 1 (c) と段 2 で同じ部分の大半を、
CUDA カーネルの新規作成・CUDA 開発環境の追加・GPU 上のバッファ管理なしに減らせる。残る差は数 % で、
自作の CUDA カーネルを持つ費用 (ビルド環境、GPU 世代ごとの検証、DirectML との二重実装) に見合わない。

## 4. 推奨する段の分け方

### 段 0: 計装と比較の道具 (先に入れる。製品の挙動は変えない)

「時間の説明がつかない区間が残る間は判断しない」(Name the Unaccounted Time) に従い、段 1 より先に入れる。
perf が有効なときだけ時計を読む (無効時の追加費用ゼロ)。

1. `upscale_begin` に `route` (trt / dml)、`prep_rgb_ms`・`alpha_ms`・`scale_detect` (hit / miss と ms) を足す。
2. `upscale_tile` に `extract_ms`・`shm_write_ms`・`ipc_roundtrip_ms` (コマンド送信から応答受信)・
   worker の `read_input_ms / tensor_build_ms / session_run_ms / extract_and_write_ms` (今は 256 回に 1 回の
   ログだけ)・`shm_read_ms`・`post_copy_ms`・`send_wait_ms` (blender への送信で待った時間) を足す。
   DirectML 経路は `tensor_build_ms / session_run_ms / tensor_extract_ms` を同じ名前の枠に入れる。
3. blender スレッドの合計 `blend_ms_sum`・`blend_wait_ms`、`finalize_ms`、`alloc_ms` を出す
   `upscale_finalize` を、finalize の後に 1 回出す (`upscale_end` は意味を変えない)。
   同じ event に `unaccounted_ms` = 全体 − 既知の区間の合計 を入れ、3% を超えたら計装の不足とみなす。
4. final pipeline (`execute_selected_final_ai`) の `composite_to_dynamic_ms`・`clamp_for_gpu_ms` と、
   job の受け付けから開始まで・結果の送信から UI の受け取りまでの待ちを出す。
5. 描画時のテクスチャ転送: final composite の texture が初めて描かれる frame の転送量と時間を確かめ、
   既存の frame event で足りなければ足す。
6. `bench_ai` に `--data-dir <dir>` (隔離したデータの場所。モデル・TRT pack・エンジンの複製を置く)、
   `--ort-profile` (ORT のプロファイル出力で H2D / 推論 / D2H を分ける、bench のみ)、
   VRAM の記録 (DXGI `QueryVideoMemoryInfo` の前後と最大)、結果画像の保存と基準画像との差
   (既存の `diff_images` を使い、PSNR・最大差・タイル境界の帯だけの差) を足す。
7. テスト: 計装の有無で出力が同じこと、`unaccounted_ms` の計算の単体テスト。

### 段 1: 本体 CPU 側の直列部分を外す (c、推奨する最初の段)

配布物・IPC・エンジン・設定は変えない。`upscale.rs` の中だけの変更。

1. **出力の変換を blender スレッドへ移す**: 推論スレッドは worker の出力を受け取ったら (shm からのコピーまたは
   DirectML の出力テンソルからのコピー) すぐ blender へ渡し、`build_tile_output` (×255・clamp・切り抜き) は
   blender で行う。推論スレッドは次のタイルの extract と推論へ進む。
2. **出力バッファの使い回し**: 1 枚の処理の中だけで、タイル出力用の `Vec<f32>` を 3 本程度のプールで回し、
   毎タイルの新しい確保とページフォルトをなくす。プールは request の中で作って request の終わりに捨てる
   (request をまたいで共有しない)。sync_channel(2) の背圧は今と同じ考え方で、プールの本数で上限を決める。
3. **blend の 1:1 経路**: 出力サイズがモデルの全面サイズと同じとき (`target == full`、多くの場合) は、
   双線形サンプルの代わりに整数座標でそのまま読む。今の式では 1:1 のとき端数が 0 になり同じ値になるので、
   画素値は変わらない (テストで完全一致を確かめる)。縮小する場合は今の式のまま。
4. **blend と finalize の行単位の並列化**: 1 タイルの blend は出力の行ごとに独立なので、行の帯に分けて
   並列に処理する。finalize も行ごとに独立。並列化には既に依存にある `rayon` を使い、
   AI 用に上限付きのスレッドプールを 1 つ持つ (UI スレッドやサムネイル worker を使い切らない本数にする)。
5. 効果の見込み (§2.4 から): 本体の直列 CPU 7 ms → 約 1.5 ms/タイル、finalize 56 → 約 10 ms。
   896×1152 の「写真 (質感保持)」TensorRT で 約 960 ms → 約 800 ms (約 15% 短縮)。DirectML は約 5%。
   高速汎用 (512 タイル) は blend 律速が段 0 で確かめられれば 2 割以上。どれも段 0 の計測で確かめてから
   公開文書の表現を決める。
6. テスト: 固定の入力 (端の不完全タイル・透過・縮小あり・2x/4x・1x のデノイズ) で、変更前後の出力が
   **画素単位で完全一致**すること。キャンセルがどのタイルの後でも従来どおり効くこと。worker 失敗時の
   DirectML フォールバックで、失敗タイル以降の出力が従来と同じであること。

### 段 2: worker の I/O binding (b の一部、段 1 の結果を見て判断)

1. worker の入力を shm の領域から直接 ORT のテンソルとして渡す (`Vec` への複製をなくす)。
2. 出力を pinned memory または shm の領域へ I/O binding で直接書かせ、D2H と shm への複製を 1 回にする。
3. CUDA graph (`trt_cuda_graph_enable`) を bench で試す。固定形状・固定アドレスが前提なので I/O binding と組む。
4. IPC は**今と同じく 1 タイルずつの同期**のまま (§6.1)。プロトコルの版は上げる (shm の配置が変わるなら)。
5. **前提の確認**: 今の事前作成エンジン (pack v3、ハードウェア互換) が、I/O binding・CUDA graph を有効にしても
   作り直しなしで読めること。キャッシュの照合が変わってエンジン作成に入ると、pack には builder resource が
   無いので失敗する。読めない設定は採らない。
6. 見込み: 1 タイルあたり 1〜2 ms (約 3〜5%)、CUDA graph が効けばさらに 0〜5% (未計測)。

### 段 3: エンジンの作り直しを伴う変更 (個別に判断、pack の更新が要る)

どれも pack の再作成・再配布と、利用者側のダウンロードが要る。段 0 の道具で効果を測ってから 1 つずつ決める。

- タイルの大きさと重なりの再調査 (今の 256 は 2026-04 の測定。重なりの重複計算が約 3 割ある)。
- 入出力を FP16 にする、出力の ×255 と clamp をモデルのグラフに足す (転送量と CPU 変換を減らす)。
- バッチ 2 (複数タイルを 1 回で推論)。
- ハードウェア互換モードを外す (+8.8% 分が戻るが、GPU 世代ごとのエンジンが要り、手元で作れるのは RTX 40 系だけ)。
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
| MangaJaNaiCLI のコードを mIV に移す | 採らない (GPL-3.0 で、MIT の mIV へは移せない) |
| MangaJaNaiCLI を別プロセスとして同梱・呼び出す | 本書では採らない。行う場合は GPL-3.0 の条件 (ソースの提供・ライセンス本文の同梱・結合の範囲の解釈) を別途整理する。別プロセスにすれば条件が不要になるとは扱わない |
| NVIDIA の新しいランタイム (TensorRT 11、CUDA 13、TensorRT for RTX) を配る | その版の SLA / EULA を一次情報で読み直してから決める ([licensing-tensorrt.md](licensing-tensorrt.md) と同じ手順) |

実装を Codex に出すときの指示: **libaji / yosh / MangaJaNaiCLI のソースを開かない**。参照してよいのは
ORT・TensorRT・CUDA の公開文書と mIV のコードだけ、と brief に書く (段 1〜3 は libaji を参照しなくても
設計できる内容にしてある)。

## 6. 設計の簡素化・割り切り・退行の検討 (CLAUDE.md の 3 方針)

### 6.1 状態の組み合わせを減らす

- **段 1 は新しい状態を作らない**。経路の決定 (1 枚に 1 つの route lease)、キャンセルの確認位置、worker 失敗時の
  DirectML への一方向のフォールバックは今のまま。追加するバッファのプールは request の中だけで生きて、
  request をまたがない。blender スレッドの仕事が増えるだけで、所有者は今と同じ (推論スレッドが作り、
  blender が受け取って捨てる)。
- **段 2 で worker への要求を複数同時に出す (in-flight を 2 以上にする) 案は採らない**。採ると、2 つ目の
  タイルを出した後に worker が落ちた場合・キャンセルが間に入った場合・応答の順番の確認が増える。
  同期の 1 タイルずつのまま、本体の CPU を blender 側へ逃がすだけで GPU の空きの大半は消える (§2.4)。
- **方式を併存させない**: 段 4 を採る場合、ORT worker と libaji worker を利用者の設定で切り替える形にすると
  組み合わせが倍になる。採るなら「対応モデルは libaji、その他は ORT」を自動で決め、設定は増やさない方向で
  検討する (段 4 の着手時に改めて決める)。
- 検討して採らなかった案: 処理中のモーダル化 (アップスケールは裏で動く処理で、今も割り込みは cancel で
  閉じている。モーダルにする理由がない)。

### 6.2 まれな失敗は割り切る

- 段 1 のプールの確保失敗・並列化のスレッドプール作成の失敗は、今の確保失敗と同じ扱い (ログ + そのタイルの
  失敗としてエラーを返す)。再試行や部分結果の保持は足さない。
- 段 2 の I/O binding の失敗は、今の worker の失敗と同じ経路 (そのタイルから DirectML) に乗せる。
  専用の回復処理は作らない。
- 方針: **まれな失敗は割り切り (ログ + 通知 [+ 作り直し])**。利用者のデータを失う変更は無い
  (エンジン・pack は作り直せるデータ)。

### 6.3 通常の使い方が不便になる変更

- 段 1・段 2: 不便になる点は無い (配布物・初回の待ち・設定は変わらない)。CPU の並列化で、アップスケール中の
  CPU 使用率は一時的に上がる。上限付きのプールにして、サムネイル生成や UI を圧迫しない本数にする。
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
   他の重い処理を止め、`run-heavy.ps1` 経由・`test-group gpu` の決まりで実行する。
5. **初回とキャッシュ済み**: 「worker 起動とエンジン読み込みを含む 1 回目」と「warmup 2 回の後の 5 回」を
   分けて記録する。エンジンを作り直す変更 (段 3・4) は、作成時間を別に記録する。
6. **順番**: 変更前 (A) と変更後 (B) を A/B/A/B と交互に回し、中央値を使う (GPU の熱・クロックの揺れを
   打ち消す。[既存文書] で同じバイナリが 21〜35 ms 揺れた記録がある)。
7. **測る値**: 1 枚の全体時間 (prep から finalize まで)、段 0 の各区間、`unaccounted_ms`、VRAM の最大
   (DXGI と worker の両方)、本体の RAM の最大 (累積バッファは出力 1px あたり 16 byte)。
8. **データの場所**: `bench_ai --data-dir` で隔離した場所 (モデル・pack・エンジンの複製) を使い、
   利用者の `%APPDATA%\mimageviewer` のエンジンキャッシュを書き換えない。製品のバイナリは使わない。

## 10. 利用者に決めてほしいこと

| # | 決めること | 選択肢と費用 |
| --- | --- | --- |
| 1 | 方式 | **A. 段 0 + 段 1 から始める (推奨)**: 配布物・初回体験は変わらず、TensorRT で約 15%・DirectML で約 5% (見込み、段 0 で確認)。実装は Codex で数日規模。<br>B. 段 0〜2 までまとめて進める: さらに約 3〜5% (+ CUDA graph 次第)。worker の IPC の版上げとエンジンの読み込み確認が加わる。<br>C. 段 4 (libaji) を目標にする: 対応モデルで 3〜4 割の可能性。許諾・新しい NVIDIA ランタイムの配布判断・初回のエンジン作成 (退行)・worker の作り直しが要り、規模は大きい |
| 2 | 作者への問い合わせ | **送る / 送らない / 段 1 の結果を見てから決める (推奨)**。段 1〜3 は libaji を使わないので問い合わせなしで進められる。段 4 を少しでも考えるなら、早めに送ると回答待ちの時間を並行にできる |
| 3 | 最初の段の範囲 | **段 0 + 段 1 (推奨)** / 段 0 だけ (計測の結果を見てから段 1 を決める) / 段 0〜2 |
| 4 | 段 3 の扱い | 段 1 の後に、タイルの大きさ・FP16 入出力などを 1 つずつ測ってから pack 更新を決める (推奨) / 今は扱わない |

## 11. 独立レビューの記録

(Codex `gpt-6.1-sol` / xhigh / read-only のレビュー結果と対応をここに記録する。)
