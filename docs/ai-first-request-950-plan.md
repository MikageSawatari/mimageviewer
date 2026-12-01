# §1.950 起動直後の最初の AI アップスケールが終わらない / ノート PC で暗転して落ちる — 原因と修正設計

状態: 設計 (R0)。実装前。独立レビュー待ち。v5.10.1 として、この修正だけで出すことを利用者が検討している (2026-12-01)。

観測の出どころの表記: (コード) = v5.10.0 / v5.9.0 タグのソース、(利用者ログ) = 利用者のメイン PC の
`%APPDATA%\mimageviewer\logs\mimageviewer.log`、(サブ PC2) = §1.925 確認時のサブ PC の Claude の観測
(`C:\home\mimageviewer-subpc\v5100-check\results-925`)、(報告) = 5ch の報告 (利用者が会話に貼ったもの)。
このセッション (ClaudeCode) 自身の実行時の観測は無い。

## 1. 報告

- A (報告): MangaJaNai を DirectML で使うと CPU 100% のまま 5 分たっても進まない。DirectML で「写真 (質感保持)」などを動かしても同じ。
  TensorRT の環境でも、**起動するたびに最初の AI アップスケールの適用で CPU 100% になり終わらない**。全画面を閉じて開き直すと
  **すぐに終わり**、その後は今までの版より格段に速い。
- B (報告): Ryzen 4600HS 程度のノート PC で「新 AI」(MangaJaNai と思われる) を使うと、処理中に固まり、画面全体が暗転したあとアプリが落ちる。
  1 回目は暗転したまま戻らず電源の長押し。

## 2. 原因 (A)

1. **TensorRT 環境でも、起動直後の最初の要求は本体の DirectML で処理される** (コード)。
   `TrtWorkerLifecycleOwner::route_or_begin` (`src/ai/trt_worker_lifecycle.rs`) は、起動時の状態 `Eligible` で要求が来ると
   ワーカーの起動を始めて (`TrtStartCause::LazyDemand`)、**その要求には `TrtInferenceRoute::direct_ml()` を返す**。`Starting` の間に来た要求も
   DirectML になる。経路は要求の最初に 1 回だけ決まる (`upscale_with_timings_impl` の「One route lease per request」) ので、
   その 1 枚は最後まで DirectML で、タイルも DirectML の 192 px になる。
   - 2026-09-15 `ffeaacfa9` (Fix TensorRT worker lifecycle ownership) からの設計で、v5.9.0 と v5.10.0 で同一。
   - 利用者ログでの裏付け: 6418.199s `[AI] Loading model UpscaleNmkdSiax4x ... (DirectML)` → 6418.775s
     `[AI] TRT worker lifecycle start cause=LazyDemand revision=1 attempt=1` → 6418.896s `TRT worker attached` →
     6420.372s 最初の結果 `Upscale complete: 12 tiles` (DirectML の 192 px)。2 枚目以降は `6 tiles` (TRT の 256 px)。
     4090 では DirectML でも約 2 秒で終わるので目立たない。
2. **A の機械では DirectML が非常に遅い** (報告。A 自身が DirectML の質感保持モデルでも同じと書いている)。遅い理由は未特定
   (DirectML が弱い GPU を選んでいる、DirectML の登録に失敗して CPU で計算している、など。§3 の (2) と報告者への確認で切り分ける)。
3. 全画面を閉じると要求が取り消される (タイルの間で `cancel` を見る)。開き直した要求はワーカーの接続後なので TRT で速く終わる。
   これで「閉じて開き直すとすぐ終わる」も説明できる。
4. MangaJaNai は TRT 環境でも常に DirectML (コード: `register_eps` の `AiBackend::TensorRt if kind.is_mangajanai()`、
   `model_uses_trt_worker` の対象外)。A の >>942 とも合う。

## 3. 原因の候補 (B)

- 画面全体の暗転・電源の長押しは、GPU ドライバのリセット (TDR) の形。アプリの CPU 側の処理では起きにくい。
- 本体の DirectML は GPU を指定していない (コード: `ort::ep::DirectML::default()`、ort 2.0.0-rc.15 では
  `SessionOptionsAppendExecutionProvider_DML2` に `Preference=Default, Filter=Gpu` を渡す)。
  ORT の公開文書は `device_id` について「0 は既定のアダプタで、多くは画面を出している GPU」「GPU 0 が最も速いとは限らない」と書いているが、
  DML2 の `Default` の並べ方は文書に無く、ソースも今回読めなかった (**未確認**)。ノート PC では内蔵 GPU (4600HS なら Radeon) が
  選ばれ、重いモデルで画面を出している GPU を占有して TDR に至る、が候補。
- MangaJaNai の 1 タイルの計算量は既存の重いモデルと同等 (4 倍は ESRGAN RRDB 約 16.9M、fp16 33.8 MB。「写真 (質感保持)」
  NmkdSiax は fp32 71.6 MB で約 17.9M、x4plus も同じ RRDB。DirectML のタイルはどれも 192 px)。MangaJaNai 2 倍は入力を半分の解像度で回すので約 1/4。
  ただし MangaJaNai は「高画質」でしか選べず、既定は「軽量」。B は MangaJaNai のために高画質へ切り替え、重いモデルを初めて回した可能性がある (推測、B に未確認)。
- サブ PC2 (RTX 3080 Laptop) では MangaJaNai 4 倍が 70 タイル 7.8 秒、nvidia-smi で 92% (サブ PC2)。サブ PC2 で DirectML は NVIDIA を使った。
  サブ PC2 に内蔵 GPU が見えているかは未確認 (2026-12-01 の確認依頼で記録する)。

## 4. 退行かどうか

- **§1.926 (CPU 側の高速化) の退行ではない** (コード)。AI の処理は専用の std スレッド 1 本 (`final-ai-worker`) で順に行い、
  rayon の別 pool の中から `install` する形ではない。`AI_CPU_POOL` は `OnceLock` で作るだけ、`TileBufferPool::take` の待ちは
  blender が必ず返すか、blender の終了で解ける。最初の 1 回だけ止まる形は無い。DirectML の経路は blend / finalize の並列化以外は変わっていない。
- **§1.925 (MangaJaNai) のコードの退行でもない**。ただし MangaJaNai が「高画質」の重いモデルを使う動機を作り、A・B の環境で
  前からある弱点 (2 の 1、3) が表に出たと見ている。
- サブ PC・サブ PC2 で v5.9.0 / v5.10.0 を比べる確認を依頼中 (`C:\home\mimageviewer-subpc\ai-first-v5100\brief.md`)。

## 5. 修正 (1): TensorRT 環境の要求を DirectML へ回さず、ワーカーの接続を待つ

### 5.1 振る舞い
`route_or_begin` を、要求ごとに次のように決める形に変える (新しい関数 `route_for_request(kind, cancel)` とし、旧関数は消す)。

| 状態 | 今 | 修正後 |
| --- | --- | --- |
| ワーカーを使わないモデル (高速汎用・MangaJaNai 等) | DirectML | 同じ (待たない) |
| `Attached` | TRT | 同じ |
| `Eligible` | 起動を始めて DirectML | 起動を始めて、**接続か失敗まで待つ** |
| `Starting` (初回・自動再試行・推論中の死亡からの再起動) | DirectML | **接続か失敗まで待つ** |
| `Failed` / `Disabled` (pack 無し・DirectML 選択・アンインストール中など) | DirectML | 同じ (待たない) |

- 待つのは AI のワーカースレッド (`final-ai-worker` など、要求を処理しているスレッド) だけ。UI スレッドは待たない。
  呼び出し元は `upscale_with_timings_impl` の 1 か所で、表示・先読み・ノイズ除去 (`denoise.rs`)・動画 (`video/upscale/job.rs`)・
  リモート・その他 (`app.rs` の `upscale::upscale`) は全部ここを通る。実装時に、どれも UI スレッドから同期で呼ばれないことを呼び出し元まで確かめる。
- 待ちは既存の `changed: Condvar` を使う (状態遷移で `notify_all` 済み)。`wait_timeout` を短い区切り (例 50 ms) で回し、
  区切りごとに要求の `cancel` を見る。`cancel` が立ったら `AiError::Cancelled` を返す (全画面を閉じた・ページを送った等)。
  ここでの短い区切りは「取り消しを見るため」で、状態の到着は Condvar で受ける (sleep の再試行ループではない)。
- 待ちの上限は設けない。`Starting` は必ず `Attached` / `Failed` / 再試行の `Starting` / `Disabled` (バックエンド変更・アプリ終了) のどれかへ進む
  (起動の handshake は `WORKER_HANDSHAKE_TIMEOUT` 45 秒で打ち切られ、自動再試行は `MAX_START_RETRIES` まで)。
  revision が変わった (バックエンドを DirectML へ変えた等) ときは、その時点の状態で決め直す。
- 待った時間は perf に 1 件出す (`ai` / `trt_route_wait`、`wait_ms`、結果の経路)。ログにも、待ってから経路が決まったときだけ 1 行出す。

### 5.2 これで消える組み合わせ (CLAUDE.md の「状態の組み合わせを減らす」)
- 「TRT 環境なのに最初の 1 枚だけ別の実行環境・別のタイルの大きさで処理する」組み合わせが消える。結果の画像も、最初の 1 枚だけ
  DirectML の出力になる、という差が無くなる。
- TRT 環境で、TRT 用のモデルの DirectML セッションを本体に作らなくなる (VRAM と読み込みの時間が減る)。
- 代案「起動時に TRT ワーカーを先に起こす」は採らない。AI を使わない起動でもプロセスと CUDA の VRAM を取るため。

### 5.3 通常の使い方への影響
- 4090 では、ワーカーの接続まで約 0.12 秒 (利用者ログ: 6418.775 → 6418.896)。今の DirectML の初回 (読み込み込みで約 2 秒) より速くなる見込み。
- TRT の起動が遅い機械では、最初の 1 枚が起動を待つぶん遅れる。ただし同じ時間で DirectML が動く経路は無くなるだけで、
  起動に失敗すれば今までどおり DirectML で処理する。リリース済みの挙動を削る変更ではないと判断 (統括・利用者の確認対象として記載)。
- 推論中にワーカーが死んだ場合のタイル単位の DirectML への切り替え (T51) は変えない (その要求の途中の話で、ここは要求の最初の経路決め)。

### 5.4 テスト (既存の `FakeFactory` / `InlineSpawner` / 遅延 spawner を使う)
- `Eligible` で要求 → 接続まで待って TRT の経路が返る (DirectML が返らない)。
- `Starting` 中に 2 本目の要求 → 同じく TRT。
- 起動失敗 (`Failed`) → DirectML が返る。pack 無し (`Disabled`) → 待たずに DirectML。
- 待っている間に `cancel` → `Cancelled` がすぐ返り、起動は続く (次の要求は TRT)。
- 待っている間にバックエンドを DirectML へ変更 → DirectML が返る。
- ワーカーを使わないモデル → 待たずに DirectML。
- 既存の `route_or_begin` を使うテストは新しい関数へ置き換える。

## 6. 修正 (2): 本体の DirectML は性能優先の GPU を使う

利用者決定 (2026-12-01、統括経由): 「規定はアップスケールできずに固まるほうが問題なので、性能優先がいい」。v5.10.1 では環境設定の項目を足さない
(統括の勧め)。選んだ GPU をログに 1 行出す。選びたい声が出たら後の版で設定を足す。

### 6.1 選び方 (ORT の `Default` の意味に頼らない)
ORT の DML2 の `Default` / `HighPerformance` の並べ方は文書に無く、ソースも読めなかった。そこで mIV が自分で選び、番号で渡す。
1. DXGI `IDXGIFactory6::EnumAdapterByGpuPreference(DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)` で並べ、ソフトウェアのアダプタ
   (`DXGI_ADAPTER_FLAG_SOFTWARE`) を除いた先頭を選ぶ (文書: HIGH_PERFORMANCE は「外付け → 単体 → 内蔵」の順)。
2. その LUID を、`IDXGIFactory1::EnumAdapters1` の並び (ORT の文書: `device_id` はこの並びの番号) で探し、番号を得る。
3. `ort::ep::DirectML::default().with_device_id(番号)` で登録する (ort では `SessionOptionsAppendExecutionProvider_DML(device_id)`)。
4. 一度だけ決めて (`OnceLock`)、本体の DirectML のセッション (固定モデル・外部モデル・ノイズ除去・消しゴム・検出など、
   `register_directml_ep` を通るもの全部) に同じ番号を使う。選び直しはしない (起動中の GPU の抜き差しは割り切り)。
5. ログ: `[AI] DirectML adapter: <名前> index=<n> luid=<..> preference=high_performance (adapters: <名前の一覧>)` を最初のセッション作成時に 1 行。
6. 決められなかったとき (DXGI の失敗・該当なし) は、今の `DirectML::default()` で登録し、その理由をログに出す (まれな失敗の割り切り)。

選ぶ処理は「並び 2 つ (名前・LUID・software フラグ) から番号を決める」純関数に分け、単体テストする
(単体 GPU / 内蔵+単体で順番が逆 / software を含む / 一覧が空 / LUID が見つからない)。

### 6.2 挙動が変わる機械・変わらない機械
- GPU が 1 つの機械 (多くのデスクトップ): 選ばれるアダプタは今と同じ 1 つ。登録の関数が DML2 から DML(device_id) に変わるだけ。
- 内蔵 + 単体のノート PC (NVIDIA / AMD / Intel Arc を問わない): DirectML は単体 GPU へ移る。速くなり、TDR の危険が下がる見込み。電池の消費は増える (利用者了承)。
- 内蔵 GPU に画面をつないだデスクトップ + 単体 GPU: 単体 GPU へ移る。
- NVIDIA 以外 (AMD・Intel) の単体 GPU だけの機械: 変わらない。
- TensorRT ワーカー (CUDA) と、VLM / 文字起こしのワーカー (Vulkan、`worker_gpu.rs` が別に選ぶ) は対象外で、変わらない。

### 6.3 Windows の「グラフィックの設定」(アプリごとの GPU の選択) との関係
- `EnumAdapterByGpuPreference` / `EnumAdapters1` が、利用者のアプリごとの設定に従うかは、Microsoft の文書に書かれていない (**未確認**)。
  `HIGH_PERFORMANCE` を明示するのは「アプリが選ぶ」形なので、利用者が mIV を「省電力」に設定していても単体 GPU を使う可能性がある。
  今の `DirectML::default()` がその設定に従っていたかも未確認。
- v5.10.1 ではこの差を受け入れる (利用者の方針: 固まるほうが問題)。設定に従わないことが分かり、選びたい声が出たら、後の版で環境設定を足す。
- 確かめ方 (任意、利用者の許可があれば): サブ PC2 で mIV のテスト用 exe だけを「省電力」に設定し、ログの選択と GPU の使用率を見る。

### 6.4 描画の GPU と DirectML の GPU が別になる場合
- AI の結果は、タイルごとに DirectML の出力を CPU の `Vec<f32>` へ写し (`tile_output_tensor`)、CPU のバッファで合成して `egui::ColorImage` にし、
  描画側が普通のテクスチャとして転送する (コード)。GPU 間で資源を共有していないので、別の GPU でも受け渡しは変わらない。
- 今でも、描画は wgpu の候補順 (サブ PC2 では NVIDIA)、DirectML は ORT の既定、と別々に選んでいて、同じ GPU とは限らない。

## 7. ブランチと取り込み

- ブランチ `fix-950-ai-first-request` を **v5.10.0 のタグ (`54d5f5102`) から**切った。master の新しい作業 (S2a・§1.939 など) に依存させない。
- v5.10.1 は、このブランチをそのまま使う。master へは統括が取り込む (merge か cherry-pick)。

## 8. まれな失敗

まれな失敗は割り切り (ログ + 利用者への通知は既存の AI の失敗表示のまま)。DXGI の失敗は §6.1 の 6 で今の既定へ戻してログ。

## 9. 未確認として残すこと

- A の CPU 100% の出どころ (A の機械の情報が要る)。
- B の機械で DirectML が内蔵 GPU を選んでいたか (B の機械の情報が要る)。
- ORT の DML2 の `Default` の並べ方、Windows のアプリごとの GPU の設定との関係。
- 報告者に頼める確認 (ログを送らず本人が見る形) は、共有メモ `ai-first-v5100-reporter-checks.md` に整理済み。
