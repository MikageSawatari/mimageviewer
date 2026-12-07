# 高速化候補の調査結果 (2026-12-06、agy によるコード読み)

agy (Gemini 4 Neon、read-only plan mode) に、AI アップスケールとメインウィンドウの一覧表示について
高速化の候補をコード読みで挙げさせた結果の原文。**計測は一切していない**。順位はコード上の推定で、
着手前に perf ログで裏付けを取る。統括 (ClaudeCode) がコードで照合した点:

- 一覧 候補 1: 各サムネイルワーカーが起動時に `AdjustmentDb::open()` (DDL 付き) を呼ぶ — `src/app.rs` の `spawn_thumbnail_workers` 内で確認。
- 一覧 候補 5: キャッシュミス時に `offer_thumbnail_raster` が表示の送信より前 — `src/thumb_loader.rs` で確認。
- 一覧 候補 7: `attach_edit_preview_to_request` が同じ要求に 2 回 — `update_keep_range_and_requests` で確認。
- AI 候補 4: AI 結果の `tx.send` の後に `request_repaint` が無い — 確認。
- AI 候補 6: 補正を計算して捨てる経路 — 確認。
- AI 候補 3: 動画 2 倍で 4 倍推論 → スカラー Lanczos3 — 確認。

行番号は 2026-12-06 の master (d66ab3f09 付近) のもの。

## 既存 perf ログでの裏付け (2026-12-06、一覧表示)

利用者の通常利用の perf ログ (`perf_events.2.jsonl`、フォルダ移動 525 回) を `analyze_perf.py nav / thumbs` と
フォルダ移動ごとの時系列抽出で集計した結果 (観測者: 利用者の perf ログ)。

| 区間 | p50 | p95 | max | 対応する候補 |
| --- | --- | --- | --- | --- |
| `sli` (フォルダを開いてからワーカー起動まで、壁時計) | 65.5 ms | 118.8 ms | 304.9 ms | — |
| `sli_sidecar_import` (読書位置準備などのフレームをまたぐ待ち) | 44.8 ms | 88.8 ms | 283.5 ms | 候補 3 |
| `sli_settings_save` (UI スレッドの同期保存) | 7.6 ms | 12.8 ms | 130.2 ms | 候補 8 |
| `sli_catalog_open` (UI スレッド) | 4.7 ms | 15.7 ms | 33.0 ms | 候補 8 に近い |
| サムネイル キャッシュヒットのデコード (1 枚、ワーカー) | 5.5 ms | 9 ms | 25.6 ms | 候補 5 |
| サムネイル キャッシュミス (1 枚、ワーカー) | 17〜18 ms | 93〜109 ms | 1036 ms | 候補 5 |

- 典型的な 1 回 (`perf_events.1.jsonl` t=16.586): 一覧の差し替え 4 ms → フレームをまたぐ待ち 55 ms →
  同期処理 15 ms (うち設定保存 10 ms) → 次フレームで最初の要求 (85 ms) → 最初のデコード完了 93 ms →
  最初のサムネイル表示 127 ms。
- `sli_settings_save` の max 130〜186 ms はセッション最初の保存 (設定 DB の世代バックアップ) と見られる。
- 観測した範囲では `keep_range_and_requests` は 1 フレーム 0.4〜0.8 ms で、候補 7 の効果は小さい見込み。
- 候補 1・2・4・6 は既存ログに区間が無く、計装を足さないと判断できない。

---

# A. AI アップスケール

## 1. 処理の流れの要約

### 静止画 (フルスクリーン表示の最終 AI パイプライン)
1. **UI スレッド** ([app.rs:96540](file:///C:/home/mimageviewer/src/app.rs#L96540) `ensure_final_composite_texture_impl` / [app.rs:89612](file:///C:/home/mimageviewer/src/app.rs#L89612) `prefetch_final_ai`): キャッシュ未ヒット時に [app.rs:95455](file:///C:/home/mimageviewer/src/app.rs#L95455) `maybe_start_final_ai` で `Display` / `Prefetch` の `AiJob` を `AiJobQueue` へ投入。
2. **単一 `final-ai-worker` スレッド** ([app.rs:11803](file:///C:/home/mimageviewer/src/app.rs#L11803) `run_ai_worker` → [app.rs:110909](file:///C:/home/mimageviewer/src/app.rs#L110909) `run_final_ai_job`):
   - [final_pipeline.rs:181](file:///C:/home/mimageviewer/src/ai/final_pipeline.rs#L181) `prepare_final_ai`: 先読み時のみ色調補正 (`apply_adjustments_fast`)、次いで [upscale_selection.rs:270](file:///C:/home/mimageviewer/src/ai/upscale_selection.rs#L270) `resolve_upscale` で近モノクロ判定・`classify_heuristic`・モデル決定。
   - [final_pipeline.rs:208](file:///C:/home/mimageviewer/src/ai/final_pipeline.rs#L208) `execute_selected_final_ai`: [upscale.rs:35](file:///C:/home/mimageviewer/src/ai/upscale.rs#L35) `PreparedModel::prepare_with_source` が [trt_worker_lifecycle.rs:966](file:///C:/home/mimageviewer/src/ai/trt_worker_lifecycle.rs#L966) `request_route` で経路 (TRT 起動待ち含む) を確定し、DirectML 時は [runtime.rs:1086](file:///C:/home/mimageviewer/src/ai/runtime.rs#L1086) `acquire_model` で LRU/lease 付きセッション取得。
   - [final_pipeline.rs:313](file:///C:/home/mimageviewer/src/ai/final_pipeline.rs#L313) `final_ai_input` で背景合成 RGB 化、必要ならデノイズ → [final_pipeline.rs:355](file:///C:/home/mimageviewer/src/ai/final_pipeline.rs#L355) `apply_manga_levels` → [upscale.rs:497](file:///C:/home/mimageviewer/src/ai/upscale.rs#L497) `upscale_to_max_dim_with_progress`。
   - [upscale.rs:718](file:///C:/home/mimageviewer/src/ai/upscale.rs#L718) `run_tiled_pipeline`: `to_rgb8`・透過時アルファ `Lanczos3`・累積バッファ 4 面確保後、推論スレッドがタイルごとに [upscale.rs:1243](file:///C:/home/mimageviewer/src/ai/upscale.rs#L1243) `extract_tile` → [upscale.rs:1437](file:///C:/home/mimageviewer/src/ai/upscale.rs#L1437) `run_tile_inference` → `sync_channel(2)` で blender スレッドへ送信。
     - **TRT 経路**: 親が `in_shm` 書き込み ([trt_worker_pool.rs:814](file:///C:/home/mimageviewer/src/ai/trt_worker_pool.rs#L814)) → stdin JSON → **子プロセス `trt-worker`** ([trt_worker_runtime.rs:248](file:///C:/home/mimageviewer/src/ai/trt_worker_runtime.rs#L248) `handle_infer`) が `in_shm`→`Vec<f32>`→(fp16変換)→`session.run`→(f32変換)→`out_shm` 書き込み → stdout JSON → 親が再利用 `Vec<f32>` (最大 4 本) へ読み戻し。
     - **DirectML 経路**: [runtime.rs:1384](file:///C:/home/mimageviewer/src/ai/runtime.rs#L1384) `with_typed_session` (`sessions` Mutex) 内で `tile_input_tensor` → `session.run` → `tile_output_tensor` → `build_tile_output` (推論スレッド上)。
   - **blender スレッド + `AI_CPU_POOL` (rayon、最大 4 本)**: TRT は [upscale.rs:918](file:///C:/home/mimageviewer/src/ai/upscale.rs#L918) `build_tile_output_into` 後に [upscale_parallel.rs:13](file:///C:/home/mimageviewer/src/ai/upscale_parallel.rs#L13) `blend_tile` (16 行帯並列)。全タイル完了後に [upscale_parallel.rs:125](file:///C:/home/mimageviewer/src/ai/upscale_parallel.rs#L125) `finalize` で `ColorImage` 生成し、`tx.send` で UI へ返送。
3. **UI スレッド** ([app.rs:97616](file:///C:/home/mimageviewer/src/app.rs#L97616) `poll_final_ai` → `ensure_final_composite_texture_impl` / `poll_final_effects`): 結果採用後 [app.rs:96744](file:///C:/home/mimageviewer/src/app.rs#L96744) `ctx.load_texture(..., DISPLAY_IMAGE_TEXTURE_OPTIONS)` 登録。次描画パスで [winit.rs:1343](file:///C:/home/mimageviewer/vendor/egui-wgpu/src/winit.rs#L1343) → [renderer.rs:662](file:///C:/home/mimageviewer/vendor/egui-wgpu/src/renderer.rs#L662) `update_texture_with_submission` が `create_texture` + `queue.write_texture` + `MipmapGenerator::generate` を同期実行して表示。

### 動画アップスケール
- **専用背景スレッド 1 本** ([video_upscale.rs:494](file:///C:/home/mimageviewer/src/ui_dialogs/video_upscale.rs#L494) → [job.rs:297](file:///C:/home/mimageviewer/src/video/upscale/job.rs#L297) `run_job` → [sequential.rs:378](file:///C:/home/mimageviewer/src/video/upscale/sequential.rs#L378) `encode_sequential_frames`): 単一デコーダが先頭から 1 フレームずつ復号 → [sequential.rs:620](file:///C:/home/mimageviewer/src/video/upscale/sequential.rs#L620) `SegmentEncoder::push` が RGBA 変換 → [job.rs:398](file:///C:/home/mimageviewer/src/video/upscale/job.rs#L398) `PreparedModel::prepare` + `upscale` (常に `UpscaleRealEsrGeneralV3` / DirectML) → [job.rs:1429](file:///C:/home/mimageviewer/src/video/upscale/job.rs#L1429) `output_rgba_frame` (2x 時は Lanczos3 縮小) → YUV 変換 → `libsvtav1` エンコードを直列実行。5 秒ごとに [sequential.rs:661](file:///C:/home/mimageviewer/src/video/upscale/sequential.rs#L661) `SegmentEncoder::finish` で閉じて検証・manifest 保存し、最後に [job.rs:1060](file:///C:/home/mimageviewer/src/video/upscale/job.rs#L1060) `finalize_segments` で連結・音声コピー。

---

## 2. 高速化の候補 (見込み順・最大 8 件)

### 1. 大判 AI 結果の GPU テクスチャ作成・転送を UI スレッドから外す (設計書 §13 未確認・残りの最優先)
- **どこが・なぜ遅いか**:
  - コード確認: [app.rs:96744](file:///C:/home/mimageviewer/src/app.rs#L96744) / [app.rs:95919](file:///C:/home/mimageviewer/src/app.rs#L95919) が `ctx.load_texture` で全画素 (7680×5760 で 177 MB、上限 8192² で 268 MB) を渡し、描画時の [winit.rs:1336-1348](file:///C:/home/mimageviewer/vendor/egui-wgpu/src/winit.rs#L1336-L1348) (`renderer.write()` ロック下) → [renderer.rs:662-847](file:///C:/home/mimageviewer/vendor/egui-wgpu/src/renderer.rs#L662-L847) が UI スレッド上で `create_texture`・`queue.write_texture`・`MipmapGenerator::generate` を同期実行する。設計書 ([upscale-speed-926-plan.md](file:///C:/home/mimageviewer/docs/upscale-speed-926-plan.md) §13.5) のサブ PC2 計測で `create_texture` 12.5 ms + `write_texture` 53.1 ms (最大 99.5 ms) + mip 提出 1.7 ms ≒ 67.5 ms (`eframe_show_ms` 約 80 ms)。
  - **推測**: §13.6 の静かな単体試作 (`write_texture` 18.6 ms) の約 3 倍に膨らむ未確認原因は、サムネイル生成・AI 同時実行によるメモリ帯域競合、`write_texture` 内部 staging buffer 確保時の物理ページ割り当て/ロック待ち、または他スレッドの wgpu/DX12 リソース操作との競合が重なっている可能性。
- **直し方の方向と変わるもの**: `wgpu::Device` / `Queue` は `Send + Sync` であり、既存の [gpu_lanczos.rs:2533](file:///C:/home/mimageviewer/src/gpu_lanczos.rs#L2533) のように `final_ai` / `final_prepare` 側 worker で `create_texture` + `queue.write_texture` + mip 生成まで済ませ、UI スレッドでは `register_native_texture` のみ行う (§13.4 案 2)。画質は不変。VRAM は差替え瞬間に最大 1 枚分一時重複し得る。`TextureHandle` 前提 (VRAM 会計・keep-set・Lanczos・編集系) への波及が大きい。
- **見込める効果**: AI 結果 1 枚の初回表示ごとに UI スレッドを止めている `create_texture` 1 回 + 最大 268 MB の `write_texture` 1 回 + mip 提出 1 回を UI スレッドから完全に除去。
- **確かめ方**: まず「本体で 3 倍になる原因」の切り分けとして、サムネイル停止 vs 同時実行で既存の `fs/fs_viewport_breakdown` (`eframe_show_ms`)、`gpu/texture_delivery_submitted`、`frame/begin` の `prev_update_cycles_per_ms` (計算か待ちかの判定、`ui-responsiveness.md` §1.2) を比較する。内訳確認は `claude/upscale-926-texture-diag` ブランチに退避済みの `create_texture_us` / `write_texture_us` / `frame.viewport_paint` に `QueryThreadCycleTime` 差分を足して見る。
- **設計書との重複**: [upscale-speed-926-plan.md](file:///C:/home/mimageviewer/docs/upscale-speed-926-plan.md) §13.4 案 2 と同一 (案 1 `StagingBelt`・案 3 mip 廃止は見送り済み)。

### 2. 動画アップスケールの「デコード・AI 推論・AV1 エンコード」直列実行をパイプライン化
- **どこが・なぜ遅いか**:
  - コード確認: [sequential.rs:408-455](file:///C:/home/mimageviewer/src/video/upscale/sequential.rs#L408-L455) と [sequential.rs:620-659](file:///C:/home/mimageviewer/src/video/upscale/sequential.rs#L620-L659) で、1 スレッドが毎フレーム `next_frame` (デコード) → 色変換 → `upscale` (GPU 推論) → 縮小/色変換 → `libsvtav1` エンコード (`send_frame` + `drain_encoder`) を直列実行し、さらに 5 秒 (`job.rs:29`) ごとに `SegmentEncoder::finish` (SVT-AV1 flush + `validate_segment_file` の FFmpeg 再 open) を同期実行する。
  - **推測**: 4K/8K の `libsvtav1` (Q1〜Q2 は 10bit) の CPU エンコードとセグメント flush が長い間 GPU が完全停止し、逆に GPU 推論中はデコーダ・エンコーダが遊んで時間が丸ごと合算されている。
- **直し方の方向と変わるもの**: §1.984 の「単一デコーダが先頭から 1 回だけ順方向デコードする」契約は維持したまま、有界チャネル (容量 2〜3 フレーム) で「デコード・前処理 → AI 推論 → 後処理・`SegmentEncoder` (SVT-AV1 + finish/commit)」に段を分ける。一時停止はデコード側のセグメント境界で止め下流を drain してから `paused_idle` を立てる。画質・出力・再開契約は完全不変。メモリはチャネル滞留分 (2〜3 フレーム: 4K で約 66〜100 MB、8K で約 264〜400 MB) 増える。
- **見込める効果**: 動画の全フレーム数 N (10 分 30fps で 18,000 フレーム) と全セグメント終了 S 回 (同 120 回) で直列化されていた GPU 推論時間と CPU デコード/AV1 エンコード時間を並列に重ねられる (`T_ai + T_enc` → 理想的に `max(T_ai, T_enc)`)。
- **確かめ方**: `src/video/upscale/` に既存 `perf::event` は 0 件。[sequential.rs:408-455](file:///C:/home/mimageviewer/src/video/upscale/sequential.rs#L408-L455) / [:620-659](file:///C:/home/mimageviewer/src/video/upscale/sequential.rs#L620-L659) にセグメント集計またはフレーム単位の `video_upscale/stage` (`decode_ms`, `pre_ms`, `upscale_ms`, `post_ms`, `encode_ms`, `finish_ms`) を追加して比率を測る。
- **設計書との重複**: なし (§1.984 で廃止したのは seek 分割の並列セグメントであり、単一デコーダでのステージ間パイプラインは未検討)。

### 3. 動画アップスケールの毎フレーム変換・スカラー Lanczos3・不要アルファ走査・大量バッファ再確保の撤去
- **どこが・なぜ遅いか**:
  - コード確認:
    1. **2x 時の 4x 全面生成 + スカラー Lanczos3**: [job.rs:405](file:///C:/home/mimageviewer/src/video/upscale/job.rs#L405) は `target_max_dim = None` の `upscale()` を呼ぶため 2x 指定でも 4x 全面の累積 4 面 (1080p 入力で 7680×4320 × 16 B = 530 MB) と `ColorImage` (132 MB) を毎フレーム確保・解放し、直後の [job.rs:1444](file:///C:/home/mimageviewer/src/video/upscale/job.rs#L1444) でスカラー `image::imageops::resize(..., FilterType::Lanczos3)` を呼ぶ ([fast_resize.rs:3-6](file:///C:/home/mimageviewer/src/fast_resize.rs#L3-L6) の既存 SIMD ラッパ未使用)。
    2. **入力側の 3 重変換と不要な全画素アルファ走査**: [sequential.rs:628-633](file:///C:/home/mimageviewer/src/video/upscale/sequential.rs#L628-L633) が `Pixel::RGBA` へ変換し [job.rs:1410](file:///C:/home/mimageviewer/src/video/upscale/job.rs#L1410) で `ImageRgba8` にコピー → [upscale.rs:770](file:///C:/home/mimageviewer/src/ai/upscale.rs#L770) が `to_rgb8()` で再コピー → `has_alpha() == true` のため [upscale.rs:777-778](file:///C:/home/mimageviewer/src/ai/upscale.rs#L777-L778) が **`to_rgba8()` でもう 1 回全画素複製**し全画素の `a < 255` を走査している (動画フレームは常に不透明)。
    3. **出力側の二重コピーと毎フレーム `PreparedModel::prepare`**: [job.rs:1435-1438](file:///C:/home/mimageviewer/src/video/upscale/job.rs#L1435-L1438) で `Color32`→新規 `Vec<u8>` コピー → [job.rs:1456-1466](file:///C:/home/mimageviewer/src/video/upscale/job.rs#L1456-L1466) で新規 `ffmpeg::frame::Video` へ再コピー → [sequential.rs:641](file:///C:/home/mimageviewer/src/video/upscale/sequential.rs#L641) で毎回 `yuv` フレーム確保。また [job.rs:398](file:///C:/home/mimageviewer/src/video/upscale/job.rs#L398) で毎フレーム `path.is_file()` syscall と `acquire_model` を呼ぶ。
  - **推測**: 1080p 2x 動画では 7680×4320 のスカラー Lanczos3 と 530 MB 累積バッファの毎フレーム確保/ゼロ初期化/解放だけで 1 フレームあたり数百 ms〜秒単位かかり、`realesr_general_v3` 推論本体に匹敵する割合を占めている可能性が高い。
- **直し方の方向と変わるもの**: (a) 入力を `Pixel::RGB24` にして `ImageRgb8` を渡し `to_rgba8`・アルファ走査を排除。(b) 2x 縮小を `crate::fast_resize::resize_rgba8_exact(..., Quality::Lanczos3)` へ置換 (画質は同等 Lanczos3、±1 LSB 以内の丸め差)。より大きく削る案として `upscale_to_max_dim` で直接 2x 累積する手もあるが、**4x Lanczos3 縮小からタイル双線形縮小へ変わり画質がわずかに変わる**ため要判断。(c) `ColorImage::as_raw()` から直接 `ffmpeg::frame::Video` へ写し、`rgba`/`yuv` フレームと `upscale` の累積バッファ 4 面をフレーム間で再利用する。メモリスパイクも大幅減。
- **見込める効果**: 毎フレームで入力コピー 3 回→1 回、不要な全画素アルファ走査 1 回→0 回、出力コピー 2 回→1 回、累積 4 面 (1080p 4x/2x で 530 MB) の確保/解放 N 回→1 回、2x スカラー Lanczos3 → SIMD Lanczos3。
- **確かめ方**: 既存の `ai/upscale_begin` (`prep_rgb_ms`, `alpha_ms`)・`ai/upscale_finalize` (`alloc_ms`, `cleanup_ms`) に加え、候補 2 の `video_upscale/stage` (`pre_ms`, `post_ms`) で確認する。
- **設計書との重複**: [upscale-speed-926-plan.md](file:///C:/home/mimageviewer/docs/upscale-speed-926-plan.md) §9 の 5 で計測対象に挙がったが未着手。

### 4. 前面 AI (表示中ページ) を裏処理 (先読み AI・動画アップスケール) より優先させ、完了時に UI を即時起床する
- **どこが・なぜ遅いか**:
  - コード確認:
    1. **先読み AI 実行中の前面ブロック**: `final-ai-worker` は 1 本 ([app.rs:11803](file:///C:/home/mimageviewer/src/app.rs#L11803))。[app.rs:95476-95498](file:///C:/home/mimageviewer/src/app.rs#L95476-L95498) の `maybe_start_final_ai` は前面 `Display` 投入時に同一 `idx` の旧 key しかキャンセルせず、keep_set 内に残る別ページの実行中 `Prefetch` を止めない。そのため前面ページは実行中の先読み 1 枚が終わるまで推論を開始できない。
    2. **完了後の 50 ms ポーリング待ち**: [app.rs:11833](file:///C:/home/mimageviewer/src/app.rs#L11833) `run_ai_worker` は `tx.send(result)` 後に `ctx.request_repaint()` を呼ばず、[app.rs:97797](file:///C:/home/mimageviewer/src/app.rs#L97797) `poll_final_ai` の 50 ms タイマー頼みになっている。
    3. **動画アップスケール (裏) との競合**: [video_upscale.rs:494](file:///C:/home/mimageviewer/src/ui_dialogs/video_upscale.rs#L494) の背景スレッドは前面静止画 AI が待っていても毎タイル `sessions.lock()` ([runtime.rs:1392](file:///C:/home/mimageviewer/src/ai/runtime.rs#L1392)) を取り続け、さらに高画質「自動」(3 モデル) + 動画 (`UpscaleRealEsrGeneralV3`) の 4 モデルが同じ上限 3 の組で競合して追い出し再ロードを起こす ([model_sessions.rs:670](file:///C:/home/mimageviewer/src/ai/model_sessions.rs#L670))。
  - **推測**: ページ送りや動画書き出し中の体感待ち時間では、純推論時間より「裏 1 枚の完了待ち (数秒) + ロック/再ロード競合 + 完了後 0〜50 ms の起床遅れ」が大きく響いている。
- **直し方の方向と変わるもの**: (a) `AiJobQueue` へ wake クロージャを渡し、`tx.send` 直後に `request_repaint()`。(b) 新規 `Display` ジョブをキュー投入した 1 回限りで、現在ワーカー実行中が `Prefetch` ならキャンセルしてタイル境界で即座に譲らせる (`app.rs:95482` の旧全キャンセル無限ループを避けるため「新規 `Display` 投入時のみ・実行中 `Prefetch` のみ」に限定)。(c) 動画アップスケールはフレーム (またはタイル) 境界で「前面 `Display` AI 稼働中カウンタ > 0」なら `Condvar` で待機し譲る (決定的優先制御)。画質不変、裏処理の完了時刻だけ前面操作の分後ろへずれる。
- **見込める効果**: (a) 全静止画 AI 完了ごとに 0〜50 ms 短縮。(b) 先読み中の前面要求の待ちを最大 1 枚分 (20〜80 タイル) → 1 タイル分へ短縮。(c) 動画裏処理中の前面 AI のロック待ち・モデル再ロード回避。
- **確かめ方**: `run_final_ai_job` 入口 (`queue_wait_ms`) と `poll_final_ai` 採用点 (`result_wait_ms`) に `ai/final_job_latency` の `perf::event` を追加する。動画競合は既存 `sync/lock_wait` (`AiSessions`) と `[AI] session evicted` ログで確認可能。
- **設計書との重複**: [upscale-speed-926-plan.md](file:///C:/home/mimageviewer/docs/upscale-speed-926-plan.md) §4 段 0 の 4 (受付〜開始・送信〜UI 受取の計測) は縮小版で省かれ未計測。

### 5. `upscale` 共通パイプライン内の CPU 処理最適化 (透過アルファ SIMD・並行化、変換+blend 融合、DirectML バッファ再利用、FP16 変換高速化)
- **どこが・なぜ遅いか**:
  - コード確認:
    1. **透過アルファの直列スカラー Lanczos3**: [upscale.rs:776-799](file:///C:/home/mimageviewer/src/ai/upscale.rs#L776-L799) で `to_rgba8()` + スカラー `image::imageops::resize(..., Lanczos3)` をタイル推論の前に直列実行している。設計書 §12.1・§12.2 で 896×1152 不透明 → 897×1153 透過では全モデルで +400〜850 ms 増加 (ただし 897×1153 は端 +1px でタイル数増の可能性も含む)。
    2. **変換と blend の 2 パス + DirectML 毎タイル確保**: [upscale.rs:1386-1417](file:///C:/home/mimageviewer/src/ai/upscale.rs#L1386-L1417) `build_tile_output_into` が `raw.get(in_idx)` 付き 3 重ループで全画素を `scratch` に書いた後、[upscale_parallel.rs:58-103](file:///C:/home/mimageviewer/src/ai/upscale_parallel.rs#L58-L103) `blend_tile` が再び全画素を読む。縮小あり時は [upscale_parallel.rs:97-99](file:///C:/home/mimageviewer/src/ai/upscale_parallel.rs#L97-L99) が `sample_tile_channel` を 3 回呼んで座標・端数計算を 3 重実行し、1:1 時も毎画素 `target_pixel_to_full` の `f64` 除算を行う。DirectML 経路は [upscale.rs:1514](file:///C:/home/mimageviewer/src/ai/upscale.rs#L1514) で毎回 `Vec<f32>` (`realesr_general_v3` 512 タイル 4x で **48 MB/タイル**) を新規確保・ゼロ初期化して破棄している。[upscale.rs:1243-1261](file:///C:/home/mimageviewer/src/ai/upscale.rs#L1243-L1261) `extract_tile` も毎タイル `zeros` 確保 + チャネル非連続書き込み。
    3. **MangaJaNai (FP16) のスカラ全要素変換**: [upscale.rs:222-228](file:///C:/home/mimageviewer/src/ai/upscale.rs#L222-L228) `to_fp16` / `from_fp16` が 1 タイルあたり入力 196k〜786k 要素・出力 314 万要素 (1024²×3) を単一スレッド・スカラで変換し、TRT worker ([trt_worker_runtime.rs:330, 360](file:///C:/home/mimageviewer/src/ai/trt_worker_runtime.rs#L330)) でも GPU 次タイル開始をブロックしている。
  - **推測**: 透過画像ではスカラー Lanczos3 の直列実行が数百 ms、DirectML `realesr_general_v3` では 48 MB/タイルの毎回確保+ゼロ初期化が 1 タイル数 ms〜十数 ms、MangaJaNai では 314 万要素のスカラ `from_fp16` が 1 タイル数 ms 効いていると推測。
- **直し方の方向と変わるもの**: (a) 透過アルファを `fast_image_resize` (`PixelType::U8`, `Lanczos3`) に置き換え、タイル推論と `std::thread::scope` で並行実行 (アルファ値に ±1 LSB 丸め差あり)。(b) TRT 経路は `TileMessage::Raw` を `blend_tile` 内で直接 `×255 & clamp` して 1 パス化、`sample_tile_channel` の 3ch 同時計算と 1:1 経路の `f64` 除算撤去、DirectML にも `TileOutput` 返却プールを導入して 48 MB/タイル確保を 0 回化、`extract_tile` のバッファ再利用+平面連続化 (画素完全一致)。(c) FP16 変換を `half::slice::HalfFloatSliceExt` または並列変換にし、必要なら TRT shm も fp16 転送にして変換を blender 側へ逃がす (shm fp16 化時は worker プロトコルに dtype 欄追加)。
- **見込める効果**: 透過画像で `alpha_ms` 全量を推論の裏に隠蔽。DirectML `realesr_general_v3` で 48 MB/タイル × タイル数の確保/ゼロ初期化削減。全モデルで 1 タイルあたり 12.6〜48 MB の中間読み書きと `extract_tile` 確保を削減。MangaJaNai は 314 万要素/タイルの変換と shm 転送量 (12.6→6.3 MB) 削減。
- **確かめ方**: 既存の `ai/upscale_begin` (`alpha_ms`, `tiles`)、`ai/upscale_tile` (`extract_ms`, `post_copy_ms`, `tensor_build_ms`, `tensor_extract_ms`, `worker_tensor_build_ms`, `extract_and_write_ms`)、`ai/upscale_tile_convert` (`convert_ms`)、`ai/upscale_finalize` (`blend_ms_sum`, `convert_ms_sum`) で計測可能。FP16 出力変換と `out_shm.write` を分けるなら `WorkerInferBreakdown` に 1 欄足す。
- **設計書との重複**: 段 1 では TRT の `post_copy` 移動と並列化のみ実施。DirectML 変換移動は見送ったが、本案はコピーを増やさずにバッファ再利用する点が異なる。アルファ・FP16・融合は未着手。

### 6. 静止画 `final_pipeline` と UI 採用経路の不要なフル画像変換・コピー削減
- **どこが・なぜ遅いか**:
  - コード確認:
    1. **AI 完了後に UI スレッドで色調補正を計算して捨てている**: [app.rs:96629-96645](file:///C:/home/mimageviewer/src/app.rs#L96629-L96645) `ensure_final_composite_texture_impl` が、`ai_ready` が `Some(entry)` (色調補正済みの AI 結果が到着済み) であるにもかかわらず `!params.is_color_identity()` のとき UI スレッドで `apply_adjustments_fast(&edit_pixels, &params)` を同期実行し、直後の `:96641` で `entry.pixels` を選んで `adjusted` を破棄している。
    2. **`auto` 選択時の 3 重コピー**: [upscale_selection.rs:364](file:///C:/home/mimageviewer/src/ai/upscale_selection.rs#L364) が `color_image_to_dynamic(image)` で全画素 `RgbaImage` を作り、さらに [classify.rs:12, 53](file:///C:/home/mimageviewer/src/ai/classify.rs#L12) が `to_rgb8()` を最大 2 回 (計 3 回のフル画像コピー) 呼んでいるが、実サンプリングは約 1 万画素のみ。
    3. **既 `ImageRgb8` の無条件クローン**: [final_pipeline.rs:465](file:///C:/home/mimageviewer/src/ai/final_pipeline.rs#L465) (`ImageRgb8` を返す) や [final_pipeline.rs:400](file:///C:/home/mimageviewer/src/ai/final_pipeline.rs#L400) (`apply_manga_levels`) の直後で [upscale.rs:770](file:///C:/home/mimageviewer/src/ai/upscale.rs#L770) が `input.to_rgb8()` を呼び、既に `ImageRgb8` でも全画素クローンしている。
  - **推測**: 2048² 級では 1 回あたり数 ms〜十数 ms だが、(1) は UI スレッド上で起きる純粋な無駄、(2)(3) は軽量モデル・高速ページ送り時の固定費を増やす。
- **直し方の方向と変わるもの**: (1) `adjusted` の計算を `ai_ready.is_none()` の分岐内へ移動。(2) `classify_heuristic` に `&ColorImage` 直接版を追加しサンプリング点だけ unmultiply。(3) `upscale.rs:770` で `input.as_rgb8()` を借用し、`ImageRgb8` ならクローンしない。画質・出力は完全一致、実装規模も極小。
- **見込める効果**: 色調補正併用時の AI 表示完了フレームで UI スレッドの全画素補正 1 回→0 回。`auto` カラー画像でフル画像コピー 4 回→1 回 (通常/MangaJaNai で 1〜2 回削減)。
- **確かめ方**: (1) は既存 `fs/final_composite_build.adjust_ms` (`complete=true` 時)、(3) は既存 `ai/upscale_begin.prep_rgb_ms`。(2) は `run_final_ai_job` ([app.rs:110919](file:///C:/home/mimageviewer/src/app.rs#L110919)) に `prepare_ms` を足して確認する。
- **設計書との重複**: [upscale-speed-926-plan.md](file:///C:/home/mimageviewer/docs/upscale-speed-926-plan.md) §4 段 0 の 4 (`composite_to_dynamic_ms`) は縮小版で未実装のまま。

### 7. TensorRT worker の入力 shm コピー削減と毎タイル固定費の整理
- **どこが・なぜ遅いか**:
  - コード確認: [trt_worker_runtime.rs:290-293](file:///C:/home/mimageviewer/src/ai/trt_worker_runtime.rs#L290-L293) が毎タイル `in_shm` を `to_vec()` で新規 `Vec<f32>` にコピー (256 タイル 0.79 MB、MangaJaNai 2x 512 タイル **3.15 MB**)。同 `:319-322` が毎タイル `std::env::var("MIV_TRT_BENCH_LOOP")` を実行。また [trt_worker_lifecycle.rs:1610](file:///C:/home/mimageviewer/src/ai/trt_worker_lifecycle.rs#L1610) と [trt_worker_pool.rs:778](file:///C:/home/mimageviewer/src/ai/trt_worker_pool.rs#L778) が毎タイル `load_model` を二重にロック取得している。
  - **推測**: 256 タイルでは 1 タイル 0.3〜1 ms 未満だが、MangaJaNai 2x (512 タイル) や 81 タイル画像では数十 ms 積み上がる。
- **直し方の方向と変わるもの**: `in_shm` の `&[f32]` ビューから直接 `ort::value::TensorRef::from_array_view` (f32) または直接 `f16` 変換 (fp16) にして中間 `Vec<f32>` コピーを撤去。`MIV_TRT_BENCH_LOOP` を `OnceLock` 化、親側の二重 `load_model` 呼び出しを統合。画質・IPC・エンジン不変。
- **見込める効果**: 1 タイルあたり 0.79〜3.15 MB の確保・コピー 1 回 + 環境変数 syscall 1 回 + Mutex 取得回数を削減。
- **確かめ方**: 既存 `ai/upscale_tile` の `read_input_ms`・`worker_tensor_build_ms`・`model_load_ms` で確認可能。
- **設計書との重複**: [upscale-speed-926-plan.md](file:///C:/home/mimageviewer/docs/upscale-speed-926-plan.md) §4 段 2 (出力 I/O binding) とは別で、IPC やエンジンを変えず worker 入力側だけで完結する。

### 8. MangaJaNai 高さ帯混在時のセッション常駐上限 (現在 2 固定) の見直し [要再判断]
- **どこが・なぜ遅いか**:
  - コード確認: [model_sessions.rs:11](file:///C:/home/mimageviewer/src/ai/model_sessions.rs#L11) で `MANGAJANAI_SESSION_LIMIT = 2` 固定 ([upscale_selection.rs:325-338](file:///C:/home/mimageviewer/src/ai/upscale_selection.rs#L325-L338) は 7 高さ帯 × 2 倍率の 14 種)。[mangajanai-trt-948-plan.md](file:///C:/home/mimageviewer/docs/mangajanai-trt-948-plan.md) §7.3.3–4 の計測で、TRT worker の 2 個は VRAM 約 1.1 GiB と DirectML (2.7 GiB) の半分未満なのに同じく 2 個上限で、再ロードに 353〜1,072 ms (DirectML は数秒、§1.950 §7.7) かかる。
  - **推測**: 表紙・見開き・本文で 3 帯以上混在する本では先読みも含め追い出し再ロードが反復し、1 ページあたり 0.4〜数秒の遅延が乗る。
- **直し方の方向と変わるもの**: 既存の `ai_upscale_resident_limit` (§1.952) と同じ決定的な上限設定を白黒漫画モデルにも用意 (既定は 2 のまま、設定で 1〜4 を選べる形)。画質不変、既定では VRAM も不変。
- **見込める効果**: 3 帯以上混在する本で毎ページ起き得る `LoadModel` (TRT 0.35〜1.1 秒、DirectML 数秒) を 0 回に削減。
- **確かめ方**: 既存 `ai/upscale_tile.model_load_ms`、`[TRT-worker] LoadModel`・`[AI] session evicted ... group=MangaJaNai` ログで確認可能。
- **設計書との重複**: [ai-session-limit-952-plan.md](file:///C:/home/mimageviewer/docs/ai-session-limit-952-plan.md) §3.3 で「白黒漫画モデルの 2 個は設定にしない」と見送った案と重複するため、採用には利用者の再判断が必要。

---

## 3. 調べたが効果が小さい・やらない方がよいと判断したもの
- **TRT エンジン再作成系 (タイル/重なり変更・FP16 I/O グラフ改変・バッチ 2〜4・HW 互換解除・TRT 版上げ)** ([upscale-speed-926-plan.md](file:///C:/home/mimageviewer/docs/upscale-speed-926-plan.md) 段 3 / [tensorrt-batching-feasibility.md](file:///C:/home/mimageviewer/docs/archive/ai/tensorrt-batching-feasibility.md)): pack 再配布・キャンセル粒度悪化・`TILE_OVERLAP` 縮小による網点継ぎ目劣化のリスクに見合わず見送り済み。
- **libaji 独自 CUDA カーネル導入** (同 段 4): ライセンス未明示・配布物増・初回エンジン作成の数分待ち (退行) により見送り済み。
- **TRT worker 出力 I/O binding・CUDA graph・in-flight 多重化** (同 段 2・§6.1): 1 タイル ~1 ms (約 2%) に対し `ort` 制約検証・クラッシュ/キャンセル順序複雑化の費用が過大で見送り済み。
- **egui-wgpu 側 `StagingBelt` 使い回し・mip 生成廃止** (同 §13.4 案 1・3): 試作 (§13.6) で静かな状態 177 MB でも約 9 ms 減にとどまり 180 MB 常駐に見合わず見送り済み。mip 提出 CPU 時間は 1.7 ms で廃止効果小。
- **`realesr_general_v3` の TRT pack 収録** ([tensorrt-pack-distribution.md](file:///C:/home/mimageviewer/docs/tensorrt-pack-distribution.md) §2): RTX 4090 実測で DirectML と互角〜微優位 (IPC 費用が利得を相殺) のため意図的に除外済み。
- **`AI_CPU_POOL` のスレッド優先度低下** ([upscale-speed-926-plan.md](file:///C:/home/mimageviewer/docs/upscale-speed-926-plan.md) §12.4): 実測で UI 引っかかり改善効果なしと確認し撤回済み。
- **空き VRAM・CPU 負荷に応じた適応的チューニング**: 再現性・決定性を損なうため方針上不採用。

---

## 4. 自信のない点
- 本調査はコードと既存設計書の読み取りのみで実機計測を行っていないため、各候補の正確な時間比率 (特に動画アップスケールの AI 推論 vs `libsvtav1` vs 2x スカラー Lanczos3 の内訳、本体実行時に `write_texture` が試作の約 3 倍 = 53.1 ms になる主因、MangaJaNai の `from_fp16` 実時間、897×1153 透過での +400〜850 ms のうち `alpha_ms` とタイル数増加の比率) は計測による裏付けが必要。
- 候補 1 を `vendor/egui-wgpu` 無変更で `App` 側の `register_native_texture` のみで実現する場合、`TextureHandle` 前提のキャッシュ・VRAM 会計・Lanczos・編集/比較経路の所有境界の波及範囲をすべては追跡し切れていない。
- `ort` 2.0.0-rc.15 の `TensorRef::from_array_view` が共有メモリポインタに対してコピーなし・アライメント制約違反なしで TRT EP に通るか、および `half` 2.7 のスライス変換が現行 MSVC ビルド設定で実行時 F16C を使うかは、外部クレート内部まで未確認。


---

# B. メインウィンドウの一覧表示

## 1. 処理の流れの要約

1. **列挙・並び替え（スキャンワーカー → UI スレッド）**
   フォルダ移動は UI スレッドのフレーム末尾 `post_render_main_navigation`（[src/app.rs:106867](file:///C:/home/mimageviewer/src/app.rs#L106867)）から起動し、物理フォルダ・ZIP/PDF 仮想フォルダの列挙とソートは専用ワーカーで行われ（`nav/folder_open_scan` [src/app.rs:64717](file:///C:/home/mimageviewer/src/app.rs#L64717)）、完了後に `install_loading_items_inner`（[src/app.rs:46650](file:///C:/home/mimageviewer/src/app.rs#L46650)）が `self.items` を差し替えて `begin_sidecar_restore_with_search_index`（[src/app/sidecar_restore.rs:1986](file:///C:/home/mimageviewer/src/app/sidecar_restore.rs#L1986)）を開始する。
2. **サイドカー・読書位置準備（別スレッド → UI スレッドの次フレーム以降）**
   `reading-position-prepare` スレッドと（有効時）sidecar チェックが完了するまで `update_keep_range_and_requests` は早期リターンし（[src/app.rs:61092](file:///C:/home/mimageviewer/src/app.rs#L61092)）、フレーム末尾 `post_render_sidecar_restore`（[src/app.rs:108117](file:///C:/home/mimageviewer/src/app.rs#L108117)）が `poll_sidecar_restore`（[src/app/sidecar_restore.rs:2728](file:///C:/home/mimageviewer/src/app/sidecar_restore.rs#L2728)）を進める。完了時に `resume_loading_items_after_sidecar`（[src/app.rs:47515](file:///C:/home/mimageviewer/src/app.rs#L47515)）が各種編集 DB・カタログ準備・`delete_missing`・`spawn_thumbnail_workers`（[src/app.rs:47942](file:///C:/home/mimageviewer/src/app.rs#L47942)）・`settings.save()`（[src/app.rs:48125](file:///C:/home/mimageviewer/src/app.rs#L48125)）を同期実行する。
3. **要求発行と優先度管理（UI スレッド毎フレーム前半）**
   `update_frame` 前半で `poll_thumbnails`（[src/app.rs:106208](file:///C:/home/mimageviewer/src/app.rs#L106208)）→ `update_keep_range_and_requests`（[src/app.rs:106217](file:///C:/home/mimageviewer/src/app.rs#L106217)）が走り、可視範囲を `priority=true`、それ以外の `keep_set` を先読み（スクロール停止 100ms かつ可視完了または 3 秒バックストップ後に許可）として `reload_queue`（通常）と `heavy_io_queue`（ZIP/PDF/RAW/フォルダ等）へ積む。
4. **キャッシュ参照・デコード・保存（サムネイルワーカー群 / 動画スレッド / PDF マルチプロセスプール）**
   通常・heavy 各ワーカー（[src/app.rs:59374](file:///C:/home/mimageviewer/src/app.rs#L59374)）が `priority` 優先＋可視距離順で取り出し、通常フォルダでは S1 以降 `cache_map` が空のため `CatalogDb::load_one`（[src/thumb_loader.rs:4449](file:///C:/home/mimageviewer/src/thumb_loader.rs#L4449)）で SQLite を参照。ヒット時は `decode_thumb_to_color_image`（[src/catalog.rs:3383](file:///C:/home/mimageviewer/src/catalog.rs#L3383)）でデコードして `tx.send`。ミス時は元画像デコード → `offer_thumbnail_raster`（[src/thumb_loader.rs:7864](file:///C:/home/mimageviewer/src/thumb_loader.rs#L7864)）→ 表示サイズへ Lanczos3 リサイズ＆送信（[src/thumb_loader.rs:8190](file:///C:/home/mimageviewer/src/thumb_loader.rs#L8190)）→ キャッシュ用に再度 Lanczos3 リサイズ＆ WebP エンコード＆ SQLite 保存（[src/thumb_loader.rs:8329](file:///C:/home/mimageviewer/src/thumb_loader.rs#L8329)）。動画は専用スレッド（[src/app.rs:59623](file:///C:/home/mimageviewer/src/app.rs#L59623)）、PDF ページは `pdf_pool` を経由する。
5. **GPU アップロードとグリッド描画（UI スレッド）**
   次フレームの `poll_thumbnails`（[src/app.rs:60017](file:///C:/home/mimageviewer/src/app.rs#L60017)）が結果を `ThumbnailRequests::upload_order` に溜め、1 フレーム最大 8 枚（`MAX_TEXTURES_PER_FRAME` [src/app.rs:60020](file:///C:/home/mimageviewer/src/app.rs#L60020)）を GPU へアップロード。続いて `process_scroll`（[src/app.rs:106818](file:///C:/home/mimageviewer/src/app.rs#L106818)）→ `render_grid`（[src/app.rs:106830](file:///C:/home/mimageviewer/src/app.rs#L106830)）が可視セルの画像とオーバーレイを描画する。

---

## 2. 高速化の候補（見込みの大きい順）

### 候補 1: ワーカー起動時の全スレッド並列 `AdjustmentDb::open()` DDL 嵐とスレッド再生成
- **どこが・なぜ遅いか**:
  - コード確認: フォルダ移動ごとに `spawn_thumbnail_workers`（[src/app.rs:59374](file:///C:/home/mimageviewer/src/app.rs#L59374)）が `regular_threads + io_threads` 本（既定 12〜22 本規模）の OS スレッドを毎回新規生成し、**全スレッドがキュー pop 前に無条件で `AdjustmentDb::open()`**（[src/app.rs:59444](file:///C:/home/mimageviewer/src/app.rs#L59444)）を呼ぶ。`AdjustmentDb::open()`（[src/adjustment_db.rs:162](file:///C:/home/mimageviewer/src/adjustment_db.rs#L162)）は `busy_timeout` 未設定で `adjustment.db` を RW オープンし、`DROP TABLE IF EXISTS` 2 本・`CREATE TABLE IF NOT EXISTS` 4 本・`PRAGMA table_info` を毎回実行する。一方、この DB を実際に読むのは `pinned_page_adjustment_key.is_some()` のピン留めフォルダ/ZipDir のみ（[src/thumb_loader.rs:4055](file:///C:/home/mimageviewer/src/thumb_loader.rs#L4055)）。
  - 推測: フォルダ移動直後に全ワーカーが同一 SQLite ファイルへ一斉 DDL してロック競合・失敗（`None` 化）や初回の `pick` 遅延を起こしている可能性が高い。
- **直し方の方向と変わるもの**: `AdjustmentDb` はピン要求を受けた時だけ `AdjustmentDb::open_readonly()`（[src/adjustment_db.rs:166](file:///C:/home/mimageviewer/src/adjustment_db.rs#L166)）を遅延オープンする（またはアプリ起動時 1 回初期化済みの共有 RO 接続を使う）。さらにワーカープールを永続化して世代切替にする。画質・出力不変、初回スレッド生成と接続メモリを削減。
- **見込める効果の大きさ**: フォルダ移動 1 回あたり OS スレッド N 本の生成と、N スレッド × 7 SQL/DDL の並列実行を 0 にできる。
- **確かめ方**: 現状 `nav/sli_spawn_workers`（[src/app.rs:47985](file:///C:/home/mimageviewer/src/app.rs#L47985)）は spawn 側のみ計測。[src/app.rs:59444](file:///C:/home/mimageviewer/src/app.rs#L59444) の `AdjustmentDb::open()` 前後に `thumb/worker_init_adj_db` 区間を足し、`nav/sli_spawn_workers` 〜 最初の `thumb/pick`（[src/app.rs:59547](file:///C:/home/mimageviewer/src/app.rs#L59547)）の差を見る。
- **既存設計書との重なり**: 参照した設計書に未記載。

### 候補 2: `CatalogDb` 単一 `Mutex<Connection>` による `load_one` / `save` の直列化
- **どこが・なぜ遅いか**:
  - コード確認: §1.800 S1（[docs/book-close-lag-800-plan.md](file:///C:/home/mimageviewer/docs/book-close-lag-800-plan.md)）で通常フォルダの起動時 `load_all` を廃し、各ワーカーが 1 枚ずつ `db.load_one(&lookup_key)`（[src/thumb_loader.rs:4449](file:///C:/home/mimageviewer/src/thumb_loader.rs#L4449)）を呼ぶ構造になった。しかし全ワーカーが共有する `CatalogDb` は単一の `Mutex<CatalogConnectionState>`（[src/catalog.rs:849](file:///C:/home/mimageviewer/src/catalog.rs#L849)）しか持たず、全並列リードと `save_with_folder_proof`（[src/catalog.rs:2208](file:///C:/home/mimageviewer/src/catalog.rs#L2208)）の単一行オートコミット書き込みが 1 本のロックで完全直列化される。さらにロック保持中に `format!`・JSON デシリアライズ/シリアライズを行い、`prepare_cached` も使っていない（[src/catalog.rs:1943](file:///C:/home/mimageviewer/src/catalog.rs#L1943), [2223](file:///C:/home/mimageviewer/src/catalog.rs#L2223)）。
  - 推測: ウォームキャッシュ大量スクロールやヒット/ミス混在フォルダでは、書き込み 1 件の WAL コミット中に全リーダーが停止し、`thumb_catalog_lookup` の待ち時間が膨らむ。
- **直し方の方向と変わるもの**: `CatalogDb` は既に WAL モードなので、読み取り専用の接続（ワーカーごとの RO 接続または固定本数の RO プール、現行の `CatalogAccess` 世代管理に参加）を分離し、JSON 変換をロック外へ出し `prepare_cached` を用いる。画質・挙動不変、RO 接続数分のページキャッシュ分だけメモリ増（固定設定サイズ）。
- **見込める効果の大きさ**: キャッシュ 1 枚あたり 1 回発生する `Mutex` 待機とステートメント再パースを、リード側では並列化・再利用できる。
- **確かめ方**: 既存の `thumb/thumb_catalog_lookup`（[src/thumb_loader.rs:4463](file:///C:/home/mimageviewer/src/thumb_loader.rs#L4463) の `ms`）と `thumb/load_phases`（[src/thumb_loader.rs:8571](file:///C:/home/mimageviewer/src/thumb_loader.rs#L8571) の `cache_save_ms`）を確認。ロック待ち時間を切り分けるなら [src/catalog.rs:884](file:///C:/home/mimageviewer/src/catalog.rs#L884) に待機時間計測を足す。
- **既存設計書との重なり**: `book-close-lag-800-plan.md` で `load_all` を廃して `load_one` 化した際に単一 `Mutex` 構成は据え置かれており、未着手。

### 候補 3: フォルダ移動〜初回エンキューのフレーム跨ぎ直列待ちと更新順序の逆転
- **どこが・なぜ遅いか**:
  - コード確認:
    1. `begin_sidecar_restore_with_search_index`（[src/app/sidecar_restore.rs:1986](file:///C:/home/mimageviewer/src/app/sidecar_restore.rs#L1986)）はサイドカー復元 OFF 時でも必ず `self.items.clone()` して `reading-position-prepare` スレッドを起こし、フレーム末尾で `Empty` を引くと `request_repaint_after(16ms)` で次フレームへ持ち越す（ワーカーから `ctx.request_repaint()` で即時起床しない）。復元 ON 時は `PreparingPageIndex → Quiescing → Checking → Resuming` を **1 ポールにつき 1 フェーズ** ずつ 16ms 刻みで進める（[src/app/sidecar_restore.rs:2728](file:///C:/home/mimageviewer/src/app/sidecar_restore.rs#L2728)）。この間 `update_keep_range_and_requests` は停止する（[src/app.rs:61092](file:///C:/home/mimageviewer/src/app.rs#L61092)）。
    2. `resume_loading_items_after_sidecar` はワーカーを空キューのまま起動して終了するため、最初のエンキューはさらに次フレームまで起きない。
    3. 毎フレームの実行順が `update_keep_range_and_requests`（[src/app.rs:106217](file:///C:/home/mimageviewer/src/app.rs#L106217)）→ `process_scroll`（[src/app.rs:106818](file:///C:/home/mimageviewer/src/app.rs#L106818)）→ `render_grid`（[src/app.rs:106830](file:///C:/home/mimageviewer/src/app.rs#L106830)）なので、履歴/選択 reveal（`scroll_to_selected`）適用時や毎回のスクロール入力で、新しい可視範囲の要求発行が必ず **1 フレーム遅れる**（reveal 時は先に先頭行を誤エンキューしてから次フレームで本来の位置を要求する）。
  - 推測: 移動直後の最初の 1 画面が埋まり始めるまでに 2〜5 フレーム（30〜80ms 級）の空転が生じている。
- **直し方の方向と変わるもの**: サイドカー復元 OFF かつ読書位置準備が不要な通常フォルダでは同期完了して即 `resume_loading_items_after_sidecar` へ進み、ワーカー完了時は `ctx.request_repaint()` で即起床＋ `poll_sidecar_restore` で準備済みフェーズを同一フレーム内で連鎖消化する。また `resume_loading_items_after_sidecar` 末尾でスクロール位置・reveal を確定して初期可視範囲を即エンキューし、通常フレームでも `process_scroll` 後に可視範囲要求を発行する。画質不変、挙動は開始フレーム短縮のみ。
- **見込める効果の大きさ**: フォルダ移動 1 回あたり最低 2 フレーム（sidecar ON 時は最大 4〜5 フレーム）、スクロール操作ごとに 1 フレーム分の初動遅延と不要な先頭行エンキューを削減。
- **確かめ方**: `nav/folder_open_scan` → `nav/sli_end`（[src/app.rs:48140](file:///C:/home/mimageviewer/src/app.rs#L48140)）→ 最初の `thumb/enqueue`（[src/app.rs:61492](file:///C:/home/mimageviewer/src/app.rs#L61492)）の時刻差、および `nav/*` の sidecar イベント（[src/app/sidecar_restore.rs:176](file:///C:/home/mimageviewer/src/app/sidecar_restore.rs#L176)）のフレーム間隔を確認。
- **既存設計書との重なり**: [docs/scroll-visibility-priority-plan.md](file:///C:/home/mimageviewer/docs/scroll-visibility-priority-plan.md) はキュー内優先度を扱ったが、フレーム内の `process_scroll` との順序や `sidecar_restore` のフレーム跨ぎは対象外。

### 候補 4: GPU アップロードの FIFO 順（非可視先読み先行）・8 枚/frame 上限・無条件 `ColorImage::clone()`
- **どこが・なぜ遅いか**:
  - コード確認: `poll_thumbnails`（[src/app.rs:60020](file:///C:/home/mimageviewer/src/app.rs#L60020), [60084](file:///C:/home/mimageviewer/src/app.rs#L60084)）は `ThumbnailRequests::next_image()`（[src/app/thumbnail_requests.rs:406](file:///C:/home/mimageviewer/src/app/thumbnail_requests.rs#L406)）から **`upload_order: VecDeque` の単純 FIFO** で 1 フレーム最大 8 枚だけ取り出してアップロードする。スクロール前に届いた可視外 `keep_set` の先読み結果が先頭に積まれていると、新可視サムネの GPU アップロードが後回しになる。さらに全 `Image`/`ZipImage`/`PdfPage` で毎回 `ci.clone()` を UI スレッドで実行し `self.thumb_pixels` に保持する（[src/app.rs:60157](file:///C:/home/mimageviewer/src/app.rs#L60157)）。
  - 推測: 40〜80 セル表示時に全件ウォームキャッシュでもアップロードだけで 5〜10 フレーム（60Hz で約 83〜166ms）を要し、1 枚あたり最大 ~1 MiB（512×512 RGBA）の CPU コピーが毎フレーム最大 8 回 UI スレッドに乗る。
- **直し方の方向と変わるもの**:
  1. `upload_order` を「現フレームの可視範囲優先（かつ可視内は表示順）→ 非可視」の 2 レーンまたは優先 pop に変更する（前面優先、決定的な順序）。
  2. 8 枚/frame の上限は、可視未完了分に限り決定的かつ固定の上限（または設定値）を見直す余地がある（動的負荷調整はしない）。
  3. `thumb_pixels` は色補正・プリセット適用（[src/app.rs:100478](file:///C:/home/mimageviewer/src/app.rs#L100478)）とフルスクリーン即時パススルー（[src/app.rs:102771](file:///C:/home/mimageviewer/src/app.rs#L102771)）で参照されるため、丸ごと廃止は不可。UI スレッドでの `clone()` を避けて `Arc<ColorImage>` 共有にするか、`egui` へ渡す前にワーカー側で `Arc` 化すれば挙動・画質を変えずにコピーを削減できる（`load_texture` の引数制約上 `ColorImage` 所有権が必要な場合は `thumb_pixels` が未補正時のみ遅延保持するなど要検討）。
- **見込める効果の大きさ**: 可視 40 セル時の先読み追い越し待ちを 0 にし、アップロード 1 枚あたり 1 回の全画素 `memcpy` を削減。
- **確かめ方**: `ui/update_breakdown` の `thumbnail_polls_ms`（[src/app.rs:10167](file:///C:/home/mimageviewer/src/app.rs#L10167)）、`thumb/decode_end` 〜 `thumb/ready`（[src/app.rs:60271](file:///C:/home/mimageviewer/src/app.rs#L60271)）の遅延と `upload_ms`、`[vis] first_visible / all_loaded` ログ（[src/app.rs:60292](file:///C:/home/mimageviewer/src/app.rs#L60292)）。
- **既存設計書との重なり**: [docs/thumbnail-request-lifecycle-plan.md](file:///C:/home/mimageviewer/docs/thumbnail-request-lifecycle-plan.md) はバースト抑止として 8 枚/frame 契約を維持しているが、FIFO による可視後回しと `clone()` は未対処。

### 候補 5: キャッシュヒットの純 Rust WebP デコードと、ミス時の二重 Lanczos3 リサイズ・`offer_thumbnail_raster` 先行
- **どこが・なぜ遅いか**:
  - コード確認:
    1. キャッシュのエンコードは C `libwebp`（`webp = "0.3"`、[Cargo.toml:455](file:///C:/home/mimageviewer/Cargo.toml#L455)、[src/catalog.rs:3355](file:///C:/home/mimageviewer/src/catalog.rs#L3355)）を使う一方、デコード `decode_thumb_to_rgba`（[src/catalog.rs:3393](file:///C:/home/mimageviewer/src/catalog.rs#L3393)）は `image::load_from_memory`（`image 0.25` の純 Rust `image-webp`、[Cargo.toml:414](file:///C:/home/mimageviewer/Cargo.toml#L414)）を呼んでいる。
    2. キャッシュミス時の `load_one_cached` では、`tx.send(display_ci)`（[src/thumb_loader.rs:8202](file:///C:/home/mimageviewer/src/thumb_loader.rs#L8202)）の **前に** `similar_index::offer_thumbnail_raster`（[src/thumb_loader.rs:7864](file:///C:/home/mimageviewer/src/thumb_loader.rs#L7864)、本番 `PRODUCT_SIMILAR_FEATURE_CAPABILITY = Enabled` [src/similar_index.rs:54](file:///C:/home/mimageviewer/src/similar_index.rs#L54)）を同期実行し、類似索引のシグネチャ計算＋ `SimilarDb` 書き込みを行う。
    3. さらにミス時は元画像 `img` から表示用へ Lanczos3 リサイズ（[src/thumb_loader.rs:8190](file:///C:/home/mimageviewer/src/thumb_loader.rs#L8190)）した後、キャッシュ保存でも同じ元画像 `img` を `encode_thumb_webp_with_aspect_dims`（[src/thumb_loader.rs:8329](file:///C:/home/mimageviewer/src/thumb_loader.rs#L8329), [src/catalog.rs:3346](file:///C:/home/mimageviewer/src/catalog.rs#L3346)）で **もう 1 回 Lanczos3 リサイズ**する（`display_target == thumb_px` でも重複）。
  - 推測: ウォームヒット時は `libwebp` SIMD デコードより純 Rust 側が遅く、コールドミス時は `offer_thumbnail_raster` が初回表示を直接ブロックし、二重リサイズがワーカー CPU を余計に占有している。
- **直し方の方向と変わるもの**:
  1. 先頭バイトで RIFF/WEBP を判定し、WebP は既存の `webp::Decoder` でデコード（旧 JPEG のみ `image::load_from_memory` へフォールバック）。画質・出力は実質同等（YUV→RGB 丸め差が 1 LSB 出る可能性あり、要確認）。
  2. `offer_thumbnail_raster` は `tx.send(display_ci)` の後に移動する（前面の表示送信を裏の索引更新より優先）。画質・出力不変。
  3. `display_target == thumb_px` かつ `pinned_page_adjustment` 無し・非合成の時は表示用リサイズ結果をそのまま WebP エンコードに再利用する（画質・出力完全一致）。`display_target > thumb_px` で 2 段縮小する案は画質が僅かに変わるため、まずは同寸再利用のみに限定。
- **見込める効果の大きさ**: キャッシュヒット全件のデコード経路置換、ミス 1 枚あたり `offer_thumbnail_raster` 分の初回表示短縮と（同寸時）Lanczos3 リサイズ 1 回削減。
- **確かめ方**: ヒット時は `thumb/decode_end`（[src/thumb_loader.rs:4556](file:///C:/home/mimageviewer/src/thumb_loader.rs#L4556) の `ms`）、ミス時は `thumb/load_phases`（[src/thumb_loader.rs:8571](file:///C:/home/mimageviewer/src/thumb_loader.rs#L8571) の `offer_raster_ms` / `prefill_db_ms` / `display_ms` / `cache_encode_ms`）でそのまま見える。
- **既存設計書との重なり**: [docs/display-pipeline.md](file:///C:/home/mimageviewer/docs/display-pipeline.md) で「表示を先に送り WebP 保存を後にする」設計だが、`offer_thumbnail_raster` だけ送信前に残っている。

### 候補 6: グリッド描画の毎フレーム多重テキストレイアウト（線形 `fit_text` と無キャッシュ）
- **どこが・なぜ遅いか**:
  - コード確認: `render_grid_at` は毎フレーム全可視セルに対して `layout_cell_overlays`（[src/ui_main.rs:24486](file:///C:/home/mimageviewer/src/ui_main.rs#L24486), [src/thumb_overlay_layout.rs:511](file:///C:/home/mimageviewer/src/thumb_overlay_layout.rs#L511)）と `paint_cell`（[src/app/grid_paint.rs:538](file:///C:/home/mimageviewer/src/app/grid_paint.rs#L538)）を呼ぶ。
    - `measure_thumbnail_badge_text`（[src/ui_helpers.rs:2483](file:///C:/home/mimageviewer/src/ui_helpers.rs#L2483)）は `painter.layout_no_wrap` を実行して `Arc<Galley>` を捨てる。
    - `fit_text`（[src/thumb_overlay_layout.rs:1315](file:///C:/home/mimageviewer/src/thumb_overlay_layout.rs#L1315)）は 1 行フォルダ名・タグ・既定ファイル名などで **末尾から 1 文字ずつ削る線形探索** をしており、長い名前ほど `layout_no_wrap` を文字数回呼ぶ。直後に `measured_badge_size` がさらに再計測し、描画の `draw_badge_text`（[src/ui_helpers.rs:2497](file:///C:/home/mimageviewer/src/ui_helpers.rs#L2497)）で再レイアウトし、`grid_background_double_click_parent` 有効時は `thumbnail_badge_ink_rect`（[src/app/grid_paint.rs:1749](file:///C:/home/mimageviewer/src/app/grid_paint.rs#L1749)）でもう 1 回レイアウトする。
  - 推測: セル数が多い表示や長ファイル名・多数バッジ表示時の `grid_ms` の主要因になっている。
- **直し方の方向と変わるもの**: `fit_text` を `fit_filename_width` と同様の二分探索に変え、レイアウト結果に確定済み `Arc<Galley>` を保持して計測・描画・当たり判定で共有する。さらに `(items_generation, idx, cell_w, dpi, text_hash)` をキーにした可視セル分の決定的キャッシュを張る。画質・見た目完全不変、可視セル分の `Galley` メモリのみ増加。
- **見込める効果の大きさ**: 長いラベル 1 個あたり O(文字数) → O(log 文字数) のレイアウト回数削減、かつ通常フレームで 1 バッジあたり 3〜4 回の `layout_no_wrap` を初回 1 回（次フレーム以降 0 回）に削減。
- **確かめ方**: `ui/update_breakdown` の `grid_ms`（[src/app.rs:10201](file:///C:/home/mimageviewer/src/app.rs#L10201)）。内訳を見るなら `render_grid_at` の `layout_cell_overlays` と `paint_cell` の累計をフレーム末尾に 1 区間足す。
- **既存設計書との重なり**: 参照した設計書に未記載。

### 候補 7: `update_keep_range_and_requests` の毎フレーム無駄処理（抑制中の要求破棄・二重プレビュー照会・Loaded 済み PDF の常時昇格ロック）
- **どこが・なぜ遅いか**:
  - コード確認:
    1. [src/app.rs:61368](file:///C:/home/mimageviewer/src/app.rs#L61368)〜[61487](file:///C:/home/mimageviewer/src/app.rs#L61487) で毎フレーム `keep_set_sorted()` の Vec を確保・ソートし、**`if !req.priority && !prefetch_ok`（[61469](file:///C:/home/mimageviewer/src/app.rs#L61469)）の判定より前に** `make_load_request_with_layout` と `attach_edit_preview_to_request`（[61458](file:///C:/home/mimageviewer/src/app.rs#L61458)）で重い `LoadRequest` を組み立ててから破棄している。しかも採用された要求には [61487](file:///C:/home/mimageviewer/src/app.rs#L61487) で `attach_edit_preview_to_request` を **2 回目** 呼んでいる。
    2. `collect_visible_pdf_perf_keys`（[src/app.rs:61885](file:///C:/home/mimageviewer/src/app.rs#L61885)）は `thumbnails[raw_idx]` が既に `Loaded`/`Failed` の PDF も除外せず集める。完了済みキーは `pdf_pool` に存在しないため `not_found_keys > 0` が永続し、`PdfVisiblePromotionState::needs_attempt`（[src/app.rs:9795](file:///C:/home/mimageviewer/src/app.rs#L9795)）が **毎フレーム true** となり、PDF 表示中は静止中でも毎フレーム `HashSet` 確保＋ `pdf_pool` キューの `Mutex` ロックが走る（[src/app.rs:61849](file:///C:/home/mimageviewer/src/app.rs#L61849)）。
  - 推測: 大量アイテムのスクロール中（`prefetch_ok == false`）に毎フレーム数十〜百件の `LoadRequest` 構築・破棄が UI スレッド時間を削り、PDF 一覧では不要な `pdf_pool` ロック競合を起こす。
- **直し方の方向と変わるもの**: `prefetch_ok == false` の非可視項目は `make_load_request_with_layout` の前にスキップし、重複する [src/app.rs:61487](file:///C:/home/mimageviewer/src/app.rs#L61487) の呼び出しを削除。`collect_visible_pdf_perf_keys` は未完了（`Pending`/`Loading` 等）の可視 PDF のみ対象にする。画質・挙動不変。
- **見込める効果の大きさ**: スクロール中の非可視 `keep_set` 件数 × 毎フレームの `LoadRequest` 構築を 0、採用 1 件あたり `attach_edit_preview_to_request` を 2 回→1 回、PDF 完了後の毎フレーム `pdf_pool` ロックを 0。
- **確かめ方**: `ui/update_breakdown` の `keep_range_and_requests_ms`（[src/app.rs:10169](file:///C:/home/mimageviewer/src/app.rs#L10169)）、`pdf/pool_promote_visible`（[src/app.rs:61853](file:///C:/home/mimageviewer/src/app.rs#L61853) の発火頻度と `not_found` 件数）。
- **既存設計書との重なり**: [docs/prefetch-suppression-during-scroll-plan.md](file:///C:/home/mimageviewer/docs/prefetch-suppression-during-scroll-plan.md) と [docs/scroll-visibility-priority-plan.md](file:///C:/home/mimageviewer/docs/scroll-visibility-priority-plan.md) の実装上の取りこぼし。

### 候補 8: フォルダ移動時 UI スレッド同期処理（`tag_item_keys` 重複構築・`delete_missing`・`video_pin_db` ループ・同期 `settings.save()`）
- **どこが・なぜ遅いか**:
  - コード確認:
    1. `begin_sidecar_restore_with_search_index`（[src/app/sidecar_restore.rs:2020](file:///C:/home/mimageviewer/src/app/sidecar_restore.rs#L2020)）が全 `self.items` から `tag_item_keys` を構築・ソート・dedup するが、タグは別経路 `prewarm_grid_tags`（[src/app.rs:83726](file:///C:/home/mimageviewer/src/app.rs#L83726)）でも走査される。
    2. `resume_loading_items_after_sidecar` が UI スレッドで `cat.delete_missing`（全行 SELECT＋欠損行 DELETE、[src/app.rs:47892](file:///C:/home/mimageviewer/src/app.rs#L47892)）、未準備時の各種編集 DB 全件照合（[src/app.rs:47615](file:///C:/home/mimageviewer/src/app.rs#L47615)〜[47779](file:///C:/home/mimageviewer/src/app.rs#L47779)）、動画本数分の `video_pin_db.lookup(p)`（[src/app.rs:47963](file:///C:/home/mimageviewer/src/app.rs#L47963)）、さらに毎回同期 `self.settings.save()`（[src/app.rs:48125](file:///C:/home/mimageviewer/src/app.rs#L48125)）を実行する（`docs/book-close-lag-800-plan.md` の利用者ログ記録でも `sli_settings_save=8.8ms`）。
  - 推測: 大規模フォルダや動画多数フォルダ・高負荷ディスクでは、これらが合算してフォルダ移動時の UI 停止（数 ms〜数十 ms）を作る。
- **直し方の方向と変わるもの**: `delete_missing` はサムネイルワーカー側（または既存の `heavy_io_queue` の低優先タスク）へ逃がし、`video_pin_db.lookup` は動画スレッド起動後に動画スレッド内で実行する。`settings.save()` は `last_folder` 更新を非同期保存（既存のデバウンス/バックグラウンド保存経路があればそこへ合流、クラッシュ時の `last_folder` 取りこぼしはまれな失敗として割り切る）。`tag_item_keys` 重複構築を整理する。画質不変。
- **見込める効果の大きさ**: UI スレッドから動画 N 本分の SQLite クエリ、`delete_missing` の全行スキャン、フォルダ移動ごとの同期ファイル書出しを除去。
- **確かめ方**: 既存の `nav/sli_catalog_delete_missing`（[src/app.rs:47900](file:///C:/home/mimageviewer/src/app.rs#L47900)）、`nav/sli_settings_save`（[src/app.rs:48130](file:///C:/home/mimageviewer/src/app.rs#L48130)）、`nav/sli_adjustment_db`〜`sli_mask_db`（[src/app.rs:47628](file:///C:/home/mimageviewer/src/app.rs#L47628)〜[47783](file:///C:/home/mimageviewer/src/app.rs#L47783)）、`nav/sli_spawn_workers`（動画ループ込み）で確認。
- **既存設計書との重なり**: [docs/book-close-lag-800-plan.md](file:///C:/home/mimageviewer/docs/book-close-lag-800-plan.md) §1.800 S1 で `load_all` のみ撤去し `delete_missing` と `settings.save()` は当時見送り（未着手）。

---

## 3. 調べたが効果が小さい・やらない方がよいと判断したもの

- **通常フォルダでの起動時 `CatalogDb::load_all` 復活**: §1.800 S1（[docs/book-close-lag-800-plan.md](file:///C:/home/mimageviewer/docs/book-close-lag-800-plan.md)）で 1,000 件級フォルダの閉鎖/移動ラグ要因として実測撤去済み。候補 2 の RO 並列化の方がスケールする。
- **`reload_queue` の `min_by_key` 線形走査のヒープ化**（[src/app.rs:59464](file:///C:/home/mimageviewer/src/app.rs#L59464)）: キュー要素数は `keep_set` 規模（数十〜数百件）かつ pop はデコード 1 枚につき 1 回なので、優先度再タグ付け時の複雑化に見合わない。
- **ZIP サムネイル読み込みの独自並列化**: `src/zip_loader.rs` は既にテンプレート clone＋positioned read でワーカー並列読込に対応済み。
- **空きメモリ・フレーム負荷に応じた動的アップロード枚数/ワーカー数調整**: 実行時状態に依存する適応制御になり決定性方針に反する。
- **`thumb_pixels` の単純削除**: 候補 4 の通りフルスクリーン即時パススルーと色補正プレビューが依存しており、既存機能を劣化させるため不可。

---

## 4. 自信のない点

- **実機での各ボトルネック比重**: 計測を一切行っていないため、候補 1〜8 の順位はコード上のロック競合・フレーム段数・呼出回数からの推定であり、フォルダ種別（ウォーム/コールド、JPEG/PDF/動画、項目数、SSD/HDD）によって上位が入れ替わる可能性がある。
- **候補 1（`AdjustmentDb::open()`）の実際の待機時間**: `busy_timeout` 未設定の DDL 競合が即時 `SQLITE_BUSY` エラーで抜けるか、OS ファイルロックで数 ms〜数十 ms 詰まるかは実測しないと判別できない（エラーで抜けていればピン留めフォルダの補正反映が欠落する別バグの可能性もある）。
- **候補 5（`webp::Decoder` vs `image-webp`）の速度差**: `image 0.25` の `image-webp` と `webp 0.3`（`libwebp`）のサムネイル解像度帯での実差および 1 LSB の色差有無は実測・検証が必要。
- **候補 6（egui の内部テキストレイアウトコスト）**: `vendor/egui` 側で `Fonts` のグリフ/シェーピング結果がどこまで内部キャッシュされているかまでは追っていないため、`Galley` 共有と二分探索の正確な削減幅は計測待ち。
- **候補 8（`prepared_page_edits` / `prepared_subfolder` の適用率）**: 通常フォルダ移動のうちどの割合の経路が事前に編集 DB や `video_pin_blobs` をバックグラウンド準備済みで、どの経路が UI スレッドのフォールバック分岐（[src/app.rs:47615](file:///C:/home/mimageviewer/src/app.rs#L47615), [47962](file:///C:/home/mimageviewer/src/app.rs#L47962)）を踏むか、全呼び出し元の網羅確認は未完。

