# §1.950 起動直後の最初の AI アップスケールが終わらない / ノート PC で暗転して落ちる — 原因の調査と修正設計

状態: 設計 R2 (2026-12-01)。実装前。R0・R1 の独立レビュー (Codex gpt-6.1-sol / xhigh) の指摘を反映した。
§5.4 は利用者が (a) 待つ を選んだ (2026-12-01、統括経由)。v5.10.1 として、この修正だけで出すことを利用者が検討している。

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

## 2. 確認した経路と原因の候補 (A)

確認した経路 (コード。v5.9.0 と v5.10.0 で同じ形):
1. **TensorRT 環境でも、各モデルの最初の要求は本体の DirectML を必ず使う。**
   - モデルの読み込み: `execute_selected_final_ai` (`src/ai/final_pipeline.rs:181`) は、経路を決める前に `load_requested_model` →
     `runtime.load_model` で本体の DirectML セッションを作る。動画 (`src/video/upscale/job.rs:345`) とベンチも事前に読み込む。
   - 倍率の検出: `detect_scale_factor` (`src/ai/upscale.rs:386`) は、モデルごとの最初の 1 回 (`SCALE_CACHE` が空のとき)、
     **TRT の経路でも本体の DirectML で** ダミーのタイル (TRT のタイルの大きさ 256 px) を 1 回推論する。この推論は取り消せない。
2. **起動直後の最初の要求は、タイルの推論も DirectML になる。** `route_or_begin` (`src/ai/trt_worker_lifecycle.rs:923`) は、
   起動時の状態 `Eligible` で要求が来るとワーカーの起動を始め (`LazyDemand`)、その要求には DirectML の経路を返す。`Starting` の間の要求も同じ。
   経路は要求の最初に 1 回だけ決まるので、その 1 枚は最後まで DirectML のタイル (192 px) で処理する。2026-09-15 `ffeaacfa9` 以来の形。
   - 利用者ログでの裏付け: 6418.199s `[AI] Loading model UpscaleNmkdSiax4x ... (DirectML)` → 6418.775s
     `[AI] TRT worker lifecycle start cause=LazyDemand` → 6418.896s `TRT worker attached` → 6420.372s 最初の結果 `Upscale complete: 12 tiles`
     (DirectML の 192 px)。2 枚目以降は `6 tiles` (TRT の 256 px)。4090 では DirectML でも約 2 秒で終わるので目立たない。
3. 全画面を閉じると要求は取り消される。ただし取り消しはタイルの間でだけ見ていて、実行中の `session.run()` (倍率の検出を含む) は中断しない。
4. MangaJaNai は TRT 環境でも常に DirectML (`register_eps`、`model_uses_trt_worker` の対象外)。

原因の候補 (未確定):
- A の機械では DirectML が非常に遅い (報告。A 自身が DirectML の質感保持モデルでも同じと書いている)。そうなら、TRT 環境の
  最初の 1 枚は 1・2 の DirectML の部分 (セッション作成、倍率検出、タイル) で止まって見える。開き直した要求は、ワーカー接続後で
  倍率もキャッシュ済みなら TRT だけで進むので速い。ただし倍率検出の `session.run()` の中で止まっていた場合は、取り消しが効かず
  開き直しても待たされるはずで、「すぐ終わる」とは合わない。どこで止まっていたかは未確認 (§9)。
- DirectML が遅い理由は未特定 (弱い GPU を選んでいる、DirectML の登録に失敗して CPU で計算している、など)。

## 3. 原因の候補 (B)

- 画面全体の暗転・電源の長押しは、GPU ドライバのリセット (TDR) の形に見える。因果は未確認。
- 本体の DirectML は GPU を指定していない (コード: `ort::ep::DirectML::default()` → ort 2.0.0-rc.15 では
  `SessionOptionsAppendExecutionProvider_DML2`、`Preference=Default, Filter=Gpu`)。ORT の公開文書は `device_id` について
  「0 は既定のアダプタで、多くは画面を出している GPU」と書くが、DML2 の `Default` の並べ方は書いていない。
  レビュー担当の確認では、閲覧できた upstream の実装には `Default` でも HighPerformance を優先する処理がある (同梱 1.24.4 と同じかは未確認)。
  **したがって「今は内蔵 GPU が選ばれている」とは言えない。**
- MangaJaNai の 1 タイルの計算量は既存の重いモデルと同等 (4 倍は ESRGAN RRDB 約 16.9M、fp16 33.8 MB。「写真 (質感保持)」NmkdSiax は
  fp32 71.6 MB で約 17.9M、x4plus も同じ RRDB。DirectML のタイルはどれも 192 px)。MangaJaNai 2 倍は入力を半分の解像度で回すので約 1/4。
  ただし MangaJaNai は「高画質」でしか選べず、既定は「軽量」。B は MangaJaNai のために高画質へ切り替え、重いモデルを初めて回した可能性がある (推測)。
- サブ PC2 (RTX 3080 Laptop) では MangaJaNai 4 倍が 70 タイル 7.8 秒、nvidia-smi で 92% (サブ PC2)。

## 4. 退行かどうか (未確認)

- §1.926 (`56ce0b61f`) と §1.925 の差分に、最初の 1 回だけ止まる明らかな循環待ちは見つけていない (コード: AI の要求は専用スレッドで順に処理し、
  `TileBufferPool::take` の待ちは blender の返却か終了で解ける)。**これは「明らかなデッドロックを見つけていない」という意味で、性能の退行を除外したものではない。**
  `AI_CPU_POOL` は最初の 1 回だけ作る。実行の入口は表示のほか、リモート・動画・書き出しにもある。
- §2 の 1・2 の経路は v5.9.0 と同じ形 (コード)。
- 判定は、サブ PC・サブ PC2 での v5.9.0 / v5.10.0 の比較 (`C:\home\mimageviewer-subpc\ai-first-v5100\brief.md`) と、
  報告者の確認 (モデルの読み込み・倍率検出・タイルのどこで止まるか) を受入の証拠にする。

## 5. 修正 (1): TensorRT の経路のモデルは、本体の DirectML を使わない

### 5.1 振る舞い
要求の最初に経路を 1 つの所有者 (`TrtWorkerLifecycleOwner`) で決め、**モデルの準備・倍率・タイルをすべてその経路で行う**。

1. 経路は、**具体的なモデルが決まった後 (MangaJaNai が無いときの通常モデルへの切り替え `upscale_selection.rs:244` の後)、GPU のモデル準備の前**に、
   **モデルごとに**決める (ノイズ除去 + アップスケールの要求では、TRT のノイズ除去と DirectML の MangaJaNai のように別々になりうる)。
   `execute_selected_final_ai`・旧 App 経路 (`app.rs` の `upscale::upscale` の spawn。spawn 前のモデル読み込みは worker 内へ移す)・ベンチで同じ形にする。
   取った経路 (lease) は共通の pipeline へ渡し、`upscale_with_timings_impl` の中で取り直さない。
   - 動画はフレームごとの要求の境界を保ち、動画の job 全体に TRT の lease を延ばさない (通常の GUI の書き出しは `job.rs:167` で高速汎用に正規化され、TRT 待ちの対象外)。
   - 保持済みの結果・リモートのキャッシュに当たった場合は、起動も待ちも足さない (リモートは `container.rs:5791` のキャッシュの外れの後に実行するので、この境界を保てる)。
2. 要求側は、モデルごとに **「`ModelKind`・解決済みのモデルのパス・経路の lease」** を持ち、共通の pipeline へ渡す (§5.6)。
3. 経路が TRT のとき:
   - 本体の DirectML の **GPU セッションを作らない**。ただし、モデルのパスの解決と存在の確認、既存の部分成功・失敗の判断 (`load_requested_model` の結果の扱い) は残す。
     TRT ワーカー側の読み込みは今までどおり `infer` の中。
   - 倍率は §5.3 の表の値を使い、本体の推論はしない。
4. 経路が DirectML のとき (ワーカーを使わないモデル、pack 無し、起動失敗、DirectML 選択など) は今までどおり読み込む。倍率は表の値。
5. 推論中にワーカーが死んだときの、そのタイルからの DirectML への切り替え (T51) は残す。その時点で、§5.6 で渡されたパスから
   本体の DirectML セッションを遅れて作る。この遅延の読み込みは取り消しを見ない (まれな経路として割り切り)。
   MangaJaNai は TRT の対象外なので T51 に入らない。
6. `Eligible` / `Starting` で来た要求は、**ワーカーの接続か失敗まで待つ** (§5.4、利用者の判断 (a))。
   - `Eligible` をロック内で一度だけ `Starting` にし、ロックを解いて起動を依頼してから、同じ mutex の `changed: Condvar` で待つ。
   - `wait_timeout` を短い区切り (例 50 ms) で回し、区切りごとに要求の `cancel` を見る。立っていたら `AiError::Cancelled`。
     取り消した要求は起動そのものを止めない (次の要求は接続後の TRT を使う)。取り消しと接続が同時なら、取り消しを優先して推論へ進めない。
   - 待つ側は retire activity を持たず、アンインストールの barrier を待たない (循環待ちを作らない)。
   - `Attached` → TRT、`Failed` / `Disabled` → DirectML、revision が変わったら (バックエンド変更等) その時点の状態で決め直す。
   - 上限は設けない。handshake は 45 秒で打ち切られ、自動再試行は `MAX_START_RETRIES` まで。それ以外の OS / I/O の停止はまれな失敗として割り切る。
   - 待つのは AI の要求を処理しているスレッドだけ。UI スレッドは待たない。全画面を閉じる・ページを送るなどの取り消しは、待っている間も効く。
7. 待ったときは、ログに 1 行 (`[AI] TRT route wait: <ms> ms -> trt|direct_ml|cancelled (<理由: attached / start failed: … / disabled: … / cancelled>)`)、
   perf に 1 件 (`ai` / `trt_route_wait`、`wait_ms`、結果、理由) を出す。起動に失敗して DirectML になった場合も、待った時間と失敗の理由が残る。
8. 待っている間の表示は、既存の「AI 処理中 (…)」のまま (待ちは AI の処理の一部として見える)。AI の段階の記録 (`JobStage`) は、
   待ちを既存の `ModelLoad` の段階に含める (新しい段階は足さない。前回の起動の診断の形式を変えないため)。

呼び出し元 (レビューで確認済み): `final-ai-worker`、旧 App 経路の spawn 内、リモート AI 専用スレッド、動画の書き出しスレッド、書き出し・
materializer・CLI。UI・動画再生・HTTP 受付のスレッドから同期で届く経路は無い。ノイズ除去の TRT も共通の経路で同じになる。
深度・検出は TRT の対象外なので待ちは足さない。

### 5.2 これで消える組み合わせ (CLAUDE.md の「状態の組み合わせを減らす」)
- 「TRT 環境なのに、最初の要求だけ本体の DirectML でモデルを読み、倍率を測り、タイルを処理する」組み合わせが消える。
  TRT のモデルは、モデルの準備から結果まで 1 つの経路になる。最初の 1 枚だけ DirectML の出力になる差も無くなる。
- TRT 環境で、TRT のモデルの DirectML セッションを本体に作らなくなる (VRAM と読み込みの時間が減る)。
- 代案「起動時に TRT ワーカーを先に起こす」は、単独では採らない。AI を使わない起動でもプロセスと CUDA の VRAM を取るため。
  ただし §5.4 の待ち時間を縮める補助として、利用者の判断の選択肢に入れる。

### 5.3 倍率の表
固定モデルの倍率 (R1 レビューで正規の製品モデルについて確認):

| 対象 | 倍率 |
| --- | ---: |
| 既存のアップスケール 5 モデル (x4plus・anime6b・Real-CUGAN・NmkdSiax・高速汎用) | 4 |
| `DenoiseRealplksr` | 1 |
| MangaJaNai 2 倍の 7 モデル | 2 |
| MangaJaNai 4 倍の 7 モデル | 4 |

- この pipeline の対象外の `ModelKind` (MI-GAN・被写体マスク・深度など) は、表で明示的に拒否する (既定の倍率を与えない)。
  bench / compare は文字列から広く `ModelKind` を受け取れるので、全 variant に既定の倍率を与えない。
- TRT・DirectML のどちらの経路も表の値を使い、本体での検出の推論はやめる (経路によって倍率の出どころが変わる組み合わせを作らない)。
  CPU / `--legacy-direct-trt` のローカル実行の経路も表の値で動く形を保つ。
- `detect_scale_factor` と `SCALE_CACHE` は製品の経路から外す。
- **v5.9.0 から変わらない挙動を変えるので、TRT の対象の全モデルを含む表の全行を、実モデルでテストで固める** (§5.5)。

### 5.4 通常の使い方への影響 (利用者の判断が要る)
- **今の挙動**: TRT の起動中に来た最初の要求は、起動と並行して DirectML で進む。
- **修正後**: 起動の完了を待ってから TRT で進む。
- 速くなる機械: 利用者のメイン PC では接続まで約 0.12 秒 (利用者ログ)。今の初回 (DirectML のセッション作成と推論で約 2 秒) より速い見込み。
  A のように DirectML が遅い機械では、最初の 1 回が止まらなくなる見込み。
- **遅くなる機械**: TRT の初期化そのものが遅い機械 (コードのコメント `trt_worker_pool.rs:158` に、正常でも 20 秒台後半の環境の記載がある)。
  DirectML が先に終わっていたはずの最初の 1 枚が、初期化の完了まで待たされる。起動に失敗する場合は、handshake と再試行だけで
  約 92 秒 (45 秒 × 2 回 + 再試行の間隔 2 秒) に、pack の確認・プロセスの起動と回収の時間が加わってから DirectML になる (総待ち時間の厳密な上限ではない)。
- 選択肢:
  - (a) 待つ (この設計)。
  - (b) (a) に加えて、TRT を選んでいる起動では、全画面を開いた時点などでワーカーの起動を先に始める (待ち時間を縮める。AI を使う前に VRAM を取る)。
  - (c) 待たず、今の「起動中は DirectML」を残す。モデルの準備と倍率の検出だけ TRT の経路に合わせる (A の最初の 1 枚は DirectML のタイルのまま残る)。
- **利用者の判断 (2026-12-01、統括経由): (a)**。TRT の起動中に来た最初の要求は、起動が終わるのを待ってから TRT で処理し、
  起動に失敗したときだけ DirectML に回す。条件: 待っている間も取り消せる、待つのは AI のスレッドだけ、待っていることが分かる表示
  (既存の進捗の表示でよい)、失敗まで待った場合は理由と時間をログに残す (§5.1 の 6〜8)。

### 5.5 テスト
- **要求全体 (cold)**: TRT が使えるとき、本体のモデル読み込みと倍率検出の推論が一度も呼ばれないこと (既存の §1.926 のテストは倍率検出を省く seam を使っているので、要求全体の seam を足す)。
- 待ちの全終端: `Eligible` → 接続 → TRT、一時的な失敗 → 再試行 → 成功 / 最終失敗 → DirectML、`InferDeathRetry`、待機中のアンインストール・
  アプリ終了 (retire)、待機中のバックエンド変更、revision が変わった後の古い完了の通知。
- 取り消し: 待機中の取り消しで `Cancelled` がすぐ返る。取り消しと接続・失敗が同時でも推論へ進まない。取り消しで起動が止まらない。
- T51: TRT のタイルの失敗から、DirectML のセッションを遅れて作って続きを処理できる。
- 倍率の表: 表の全行を、実モデル (vendor の ONNX 5 つ + RealPLKSR、MangaJaNai の配布モデル 14 個) で、出力の大きさから得た倍率と突き合わせる
  (CPU の EP、小さい入力。RealPLKSR は固定 256 入力を守る)。既存の 5 モデルと RealPLKSR は vendor の実モデルで、通常のテストにする。
  MangaJaNai の実モデルはリポジトリに無いので、`#[ignore = "needs MIV_TEST_MANGAJANAI_DIR (14 MangaJaNai onnx)"]` を付けた別のテストにし、
  中では環境変数が無ければ失敗にする (確かめていないのに成功として通る分岐を作らない)。統括が v5.10.1 の確認で
  `MIV_TEST_MANGAJANAI_DIR=%APPDATA%\mimageviewer\addons\mangajanai\packs\mangajanai-v1-fp16` を付けて ignored のテストとして明示的に流す。合成の Resize fixture のテストは「テンソル処理のテスト」として分け、
  実モデルの一致の証明には使わない。表で拒否する `ModelKind` のテストも足す。
- 既存の `mangajanai_cpu_tests.rs` (62 行で x4plus に 2 倍の合成モデルを登録し、163 行以降で実際の検出と `SCALE_CACHE` を確かめている) は、
  合成グラフのテンソル処理のテストと、製品の倍率表の検証に分け直す。
- 既存の lifecycle テスト (`trt_worker_lifecycle.rs:2089` 付近) は、同期呼び出しの後に queued spawner を進める形なので、関数名を置き換えるだけでは止まる。
  要求を別スレッドで走らせ、チャネルで待機と完了を確かめる形へ直す。
- 経路の受け渡し: ノイズ除去 + アップスケールで経路が別々になる要求、MangaJaNai が無いときの通常モデルへの切り替えの後に経路を取ること、
  保持済みの結果・リモートのキャッシュに当たったときに起動も待ちも起きないこと。

### 5.6 要求とモデル準備の受け渡し (R1 レビュー P2)
- 要求側 (final pipeline・旧 App 経路・ベンチ) は、具体モデルの決定後に、モデルごとの `PreparedModel { kind, path: PathBuf, route: TrtInferenceRoute }` を作る。
  - `path` は既存の振り分け (通常モデルは `ModelManager`、MangaJaNai は snapshot、`model_path_for_request` `final_pipeline.rs:320`) で解決する。ベンチの明示パスはそのまま使う。
  - `route` は §5.1 の 6 の待ちを経て決まる。
- 共通の pipeline (`upscale_with_timings_impl` / `run_tile_inference`) は `PreparedModel` を受け取り、経路を取り直さない。
  DirectML の経路なら最初のタイルの前に `runtime.load_model(kind, &path)` を呼ぶ (読み込み済みなら何もしない)。
  T51 で DirectML へ落ちたときも、同じ `path` で遅れて読み込む。
- 今の `runtime.with_typed_session` は未読み込みなら `ModelNotFound` (`runtime.rs:1060`) なので、事前の読み込みを外すときは、この受け渡しを必ず同時に入れる。

## 6. 修正 (2): 本体の DirectML は性能優先の GPU を明示する

利用者決定 (2026-12-01、統括経由): 「規定はアップスケールできずに固まるほうが問題なので、性能優先がいい」。v5.10.1 では環境設定の項目を足さない。
選んだ GPU をログに 1 行出す。選びたい声が出たら後の版で設定を足す。

位置づけ: §3 のとおり、今の `Default` がすでに性能優先を選んでいる可能性がある。その場合 (2) で選ばれる GPU は変わらず、効果は
「選んだ GPU が分かる」「ORT の版で既定が変わっても方針が変わらない」になる。B の対策になるかは未確認。

### 6.1 選び方
1. DXGI `IDXGIFactory6::EnumAdapterByGpuPreference(DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)` の順に候補を見る
   (文書: HIGH_PERFORMANCE は「外付け → 単体 → 内蔵」の順)。
2. 候補から、ソフトウェアのアダプタ (`DXGI_ADAPTER_FLAG_SOFTWARE`) と、D3D12 のデバイスを作れないもの (`D3D12CreateDevice` を
   `D3D_FEATURE_LEVEL_11_0`・出力なしで呼んで確かめる。Microsoft の例と同じ) を除いた先頭を選ぶ。
3. その LUID を `IDXGIFactory1::EnumAdapters1` の並びで探し、**元の並びの番号**を得る (ORT の `device_id` はこの番号。
   順位や除外後に詰めた番号を渡さない)。
4. `ort::ep::DirectML::default().with_device_id(番号).build().error_on_failure()` で登録する (ort rc.15 では `error_on_failure` は
   `ExecutionProviderDispatch` のメソッド。`ep/mod.rs:165,300`)。
5. 登録またはセッションの初期化に失敗したら (選んだことが原因になりうるもの)、**新しい `SessionBuilder` を作り直し** (最適化の段階・スレッド数などの設定を
   もう一度当てる。`with_execution_providers` は既存の登録を置き換えないため)、`DirectML::default().build().error_on_failure()` で一度だけ登録し直す。
   - 既定の登録にも失敗したら、今と同じく CPU で続ける。ログは「選んだ GPU で登録できた / 既定へ戻した / 既定にも失敗して CPU」を区別する。
   - 今の `register_directml_ep` の失敗処理 (`runtime.rs:939`、`.build()` は登録失敗を握って CPU へ進むので `Err` に届かない) と、
     `create_session` の失敗処理 (`runtime.rs:868`) を、この形に作り直す。
   - モデルの破損など、それ以外の `commit_from_file` の失敗は再試行しない。
   - D3D12 の probe (`D3D12CreateDevice`、出力なし) は成功時に `S_FALSE` を返すので、成功の HRESULT として扱う (windows 0.61.3 のラッパーも成功として扱う)。
     probe は DirectML の対応を保証しないので、4・5 の登録の確認と組み合わせる。
6. 選ぶのはプロセスで一度 (`OnceLock`)。本体の DirectML のセッション全部 (固定モデル・MangaJaNai・ノイズ除去・MI-GAN・被写体マスク・
   深度・外部検出) に同じ選択を使う。CPU 専用のセッション、TRT / VLM / 文字起こしのワーカーは対象外。起動中の GPU の抜き差しは割り切り。
7. ログ: 候補の一覧 (名前・LUID・除外の理由)、選んだもの (名前・番号・preference=high_performance)、実際に登録できた経路
   (選んだ GPU / 既定へ戻した) を区別して出す。
8. 列挙そのものに失敗したら `DirectML::default()` で登録し、理由をログに出す (まれな失敗の割り切り)。

選ぶ処理は、並び 2 つ (名前・LUID・software・D3D12 可否) から番号を決める純関数に分けて単体テストする
(単体 GPU / 内蔵 + 単体で順番が逆 / software を含む / D3D12 不可を含む / 一覧が空 / LUID が見つからない)。
登録の手順も、登録の関数を差し替えられる形にしてテストする: 選んだ GPU で成功 / 失敗 → 既定で成功 / 既定でも失敗 → CPU、
再試行は 1 回だけ、CPU 専用のセッション (`load_model_cpu`) には適用しない。

### 6.2 挙動が変わる機械・変わらない機械
- GPU が 1 つの機械: 選ぶ GPU は今と同じ。ただし登録の関数が DML2 から DML(device_id) に変わる。実行できることは、6.1 の 2・5 で確かめる。
- 内蔵 + 単体のノート PC (NVIDIA / AMD / Intel Arc を問わない): 今 `Default` が内蔵を選んでいたなら単体へ移る (速くなり、電池の消費は増える。利用者了承)。
  すでに単体なら変わらない。
- NVIDIA 以外 (AMD・Intel) だけの機械: ベンダー固有の扱いは無い。NPU は対象外 (GPU だけを見る)。

### 6.3 Windows の「グラフィックの設定」(アプリごとの GPU の選択) との関係
- `EnumAdapterByGpuPreference` / `EnumAdapters1` / DXCore の並べ方が、利用者のアプリごとの設定に従うかは、Microsoft の文書に書かれていない (**未確認**)。
  `HIGH_PERFORMANCE` を明示するのは「アプリが選ぶ」形なので、利用者が mIV を「省電力」に設定していても単体 GPU を使う可能性がある。
- v5.10.1 ではこの差を受け入れる (利用者の方針: 固まるほうが問題)。設定に従わないことが分かり、選びたい声が出たら、後の版で環境設定を足す。
- 確かめ方 (任意、利用者の許可があれば): サブ PC2 で試験用の exe だけを「省電力」に設定し、ログの選択と GPU の使用率を見る。

### 6.4 描画の GPU と DirectML の GPU が別になる場合
- AI の結果は、タイルごとに DirectML の出力を CPU の `Vec<f32>` へ写し (`tile_output_tensor`)、CPU のバッファで合成して `egui::ColorImage` にし、
  描画側が普通のテクスチャとして転送する (コード)。wgpu・native presenter との D3D12 の資源共有は無い (レビューで確認)。別の GPU でも受け渡しは変わらない。
- 今でも、描画は wgpu の候補順、DirectML は ORT の既定、と別々に選んでいる。

## 7. ブランチと取り込み

- ブランチ `fix-950-ai-first-request` を **v5.10.0 のタグ (`54d5f5102`) から**切った。master の新しい作業 (S2a・§1.939 など) に依存させない。
- v5.10.1 は、このブランチをそのまま使う。master へは統括が取り込む (merge か cherry-pick)。

## 8. まれな失敗

まれな失敗は割り切り (ログ + 既存の AI の失敗表示)。DXGI の列挙の失敗は今の既定へ戻してログ (§6.1 の 8)。
T51 の遅延の読み込みは取り消しを見ない。

## 9. 未確認として残すこと

- A がどこで止まっていたか (モデルの読み込み・倍率検出・タイル)、CPU 100% の出どころ。報告者に頼める確認は共有メモ
  `ai-first-v5100-reporter-checks.md` (ログの `Loading model` の行、`Upscale progress` の行、`registration failed` の有無、上がった GPU)。
- B の機械で DirectML がどの GPU を使っていたか、暗転が TDR か。
- ORT 1.24.4 の DML2 の `Default` の並べ方、Windows のアプリごとの GPU の設定との関係。
- サブ PC・サブ PC2 での v5.9.0 / v5.10.0 の比較の結果。

## 10. レビューの記録

- R0 (`0f2457e9a`) Codex gpt-6.1-sol / xhigh / read-only:
  - P1 モデルの読み込みと倍率検出が経路の前に DirectML を使う → §5.1 の 1・2、§5.3 で対応。
  - P2 実行できる GPU の確認と互換経路 → §6.1 の 2・4・5 で対応。
  - P2 待ちへの変更は利用者の判断が要る → §5.4 に費用と選択肢を書いた。
  - P2 原因と退行の断定が強すぎる → §2・§4 を「確認した経路と原因の候補」「未確認」に直した。
  - P3 テストの追加 → §5.5・§6.1。
  - 構造の方向 ((1) 要求の経路を 1 つの所有者で決める、(2) 共通の EP 登録の境界で GPU の方針を揃える) には同意、R0 のままでは承認しない、という判定。
- R1 (`6ed95b0f1`) 同じレビューのセッション (resume、gpt-6.1-sol / xhigh / read-only):
  - P2 ort rc.15 の API (`.build().error_on_failure()`)、既定の再登録の観測、新しい SessionBuilder → §6.1 の 4・5 で対応。
  - P2 T51 のモデルのパスが snapshot から取れない (通常モデルは manager) → §5.6 の受け渡しの決まりを足した。
  - P3 倍率表への移行で既存テストの分け直し、EP の登録の手順のテスト → §5.5・§6.1 で対応。
  - P3 「最大約 90 秒」は不正確 → §5.4 を「約 92 秒 + 準備・回収、厳密な上限ではない」に直した。
  - 倍率表は正規の製品モデルについて安全 (表は §5.3)。経路を決める位置の条件 (具体モデルの決定後・準備の前、モデルごと、動画はフレーム単位、
    キャッシュに当たったら待たない) → §5.1 の 1。
  - 判定: 条件付き承認。P2 の 2 点を記録し、§5.4 を利用者が決めれば実装に進める。両修正とも構造修正であることに同意。
- R2 (`67061ef20`) 同じレビューのセッション: **追加の指摘なし、実装を承認** (利用者の判断 (a) と、(1)・(2) を両方入れる決定が前提)。
  受入の条件として次を足す:
  - 取り消しの確認を終端の判定より先に行い、接続・失敗との競合でも取り消しを優先する (`runtime.rs:224` の初期化待ちと同じ形)。
  - 成功・DirectML への移行・取り消しの各出口で、待った時間と理由を要求ごとに一度だけ記録する。
  - `loading_model(kind)` の通知は待ちに入る前に行う。取り消しのときも、既存の結果・診断の lease の終了経路へ戻す。
  - `JobStage::ModelLoad` の再利用で前回の起動の診断の意味は壊れない (今も準備を含む段階)。
  修正 (2) の確かめ方:
  - 注入の単体テスト: 番号の対応、除外、選択成功 / 既定へ戻る / 両方失敗 → CPU、builder の作り直しと設定の維持、再試行 1 回、モデル破損では再試行しない、CPU 専用では選択を呼ばない。
  - GPU のテスト: 子プロセスで vendor の ORT を読み込み (既存の `runtime.rs:1550` の隔離テストと同じ形)、範囲外の番号が `.build().error_on_failure()` で失敗すること、
    有効な番号で登録した builder から `d3d_command_queue()` → `ID3D12CommandQueue::GetDevice()` → `ID3D12Device::GetAdapterLuid()` を辿って、
    DXGI で選んだ LUID と一致すること (生ポインタは借用として扱い、COM の参照を誤って解放しない)、`DirectML::default()` で作った LUID も並べて出すこと、
    小さいモデルの実行。メイン PC (Intel 内蔵 + RTX 4090) で流す。
  - 同じアダプタを保つかは名前や番号でなく LUID で比べる。非 NVIDIA だから同じ GPU を保つ、という仕様ではない (複数 GPU なら性能優先の GPU へ移るのが仕様)。
  - AMD / Intel だけの複数 GPU の実機は手元に無く、未実施として残す。
