# §1.1125 TensorRT worker の応答ずれ / §1.1126 device を失った後のセッション保持 — 設計 (v6.4)

- 起票: [next-release-backlog.md](next-release-backlog.md) §1.1125・§1.1126。利用者の決定 2026-12-17「v6.4 で直す」。
- きっかけ: 5ch >>175 (報告者の記述: まれに画像全体がノイズになり、以後の画像も全部ノイズ、再起動で直る、AI 補正を使っていた)。
  報告者の AI の実行方式 (DirectML / TensorRT) は**未確認**。下の欠陥はコードから見つけたもので、
  >>175 の原因と確定したものではない。実行時の挙動は誰も観測していない。
- 担当: 設計 = ClaudeCode Opus 5.5、実装 = Codex GPT-6.1 Sol / high、独立レビュー = GPT-6.3 Astra / high (+ agy の第 3 の意見)。
- 版: v4 (2026-12-17)。Astra の設計レビュー 4 回目で ACCEPT_WITH_CHANGES (P3 の記述 3 点を反映済み)。
  変更点は §7 (v1→v2)・§8 (v2→v3)・§9 (v3→v4)。

## 1. 守る不変条件

- **I1 (TensorRT)**: 親が受け取る応答は、いま送った要求に対する応答だけ。対応が保証できなくなった worker
  (受信の失敗・時間切れ・形式違反・連番の不一致) は、その場で使用をやめ、以後その worker に要求を送らない。
  形の合わない出力を成功として受け取らない。
- **I2 (DirectML / TensorRT の中)**: device を失って推論が失敗したら、**喪失を観測した所有者** (AiRuntime・AI 着色・TRT worker)
  が管理するセッションを以後の推論に使わない (所有者どうしは互いを解放しない。§3.5)。失敗を観測して世代を進めた後は、どの要求も古いセッションを新たに借りられない
  (その時点で別の置き場のロックの中で貸し出し済みの 1 回の推論は終わってよい)。古いセッションは実際に解放する
  (D3D12 の device を作り直せるように)。次の要求は新しいセッション (TensorRT は新しい worker) で処理する。
  lease を持つ要求 (アップスケール・MangaJaNai・デノイズ) は、作り直された新しいセッションへ途中で移らずに失敗する。
- どちらも**再試行を足さない**。失敗した 1 回は失敗として扱い、既存の経路 (タイル単位の DirectML への切り替え、
  失敗の通知、worker の作り直し回数の上限) に乗せる。

## 2. §1.1125 TensorRT worker の応答ずれ

### 2.1 今のコード (master 4e6f6dda5)

- 応答 `WorkerResp` に要求の識別子が無い (`src/ai/trt_worker_proto.rs` の `WorkerResp`)。親は stdout の「次の 1 行」を
  いまの要求の応答として扱う。
- `WorkerHandle::recv_resp_with_timeout` は `WorkerReceiveError::{Transport, Timeout, Protocol}` を型で返すが、
  `send_cmd` が `.to_string()` で文字列に潰し、`TrtWorkerPool::classify_io_error` が**文字列の前方一致**で死亡を判定する。
  Protocol (`resp parse:`・`worker から空レスポンス`) は一致しないので、worker は生きたまま使い続けられる。
- stdout に JSON でない 1 行が混ざると、その要求は解析失敗 (タイルは DirectML へ)、本物の応答は受信の列に残り、
  次の要求から毎回 1 つ前の要求の応答を受け取る。タイルは同じ寸法なので `checked_tile_output_tensor` の形の検査も通り、
  別のタイルの出力 (または worker が書いている途中の共有メモリ) が採用される。worker は作り直されない。
- 起動時のハンドシェイクだけは Protocol でも子を kill している (通常の要求と扱いが違う)。
- `Infer` の応答が `ok=true` なのに `output_shape` が無い・出力が共有メモリの容量を超える、も今は「エラーを返すだけ」で worker を残す。
  形の積は `as usize` でオーバーフローし得る。容量内で寸法の違う出力は pool と lifecycle では成功になり、
  `upscale.rs` の後段の検査で要求ごと失敗する (worker は残り、T51 の DirectML への切り替えにも入らない)。
- 親が応答を読むのは 3 か所だけ: ハンドシェイク (`WorkerHandle::spawn`)、`LoadModel` (`load_model_locked`)、
  `Infer` (`infer_impl`)。Shutdown は kill と wait だけ。

### 2.2 直し方

**(a) 要求の連番 (相関)**

- 親 → 子は `WorkerRequest { seq: u64, command: WorkerCmd }` の 1 行 JSON にする (入れ子。`#[serde(flatten)]` は
  内部タグ付き enum との組み合わせを避けるため使わない)。
- 子 → 親の `WorkerResp` に `seq: Option<u64>` を足す。子は**すべての** `emit_resp` に seq を付ける:
  ハンドシェイク (初期化失敗の応答を含む) は `seq = 0`、要求への応答は受け取った要求の `seq`、
  要求の JSON を読めなかったときだけ `seq = None` (`CommandRejected`)。要求は 1 から `WorkerHandle` が単調に増やす。
- 親は応答の `seq` が送った値と一致しなければ Protocol 違反とする。ハンドシェイクも `seq == Some(0)` を要求する。
- worker は親と同じ exe (`current_exe`、bench は同時に作った隣の `mimageviewer.exe`) なので、旧版 worker との互換は持たない
  (旧形式の応答は (c) の枠を持たないので雑音としてログに流れ、ハンドシェイクの時間切れになる。同じ exe なので起きない前提)。

**(b) 受信の失敗は型のまま、どれでも worker を捨てる (1 か所)**

- `WorkerReceiveError` を `WorkerExchangeError { Transport, Timeout, Protocol }` にし、書き込み・flush の失敗も Transport、
  要求の serialize 失敗も Protocol として同じ型で返す (`send_cmd` は文字列にしない)。
- `TrtWorkerPool` に 1 つだけ入口を置く: `fn exchange_locked(&self, worker, &WorkerCmd) -> Result<WorkerResp, String>`。
  ここで `Err` は**種類を問わず** `discard_worker(kind, detail)` (= `mark_dead` + 型付きのログ 1 行) を通してから文字列で返す。
  `LoadModel` と `Infer` の両方がこの入口だけを使う。`classify_io_error` は削除する。
- 死亡判定は worker のロックを取った**後**にも確かめる (ロック待ちの間に別の要求が捨てた worker に送らない)。
- 応答の中身の形式違反も同じ `discard_worker` を通す:
  - `ok=true` なのに `failure_kind` がある、`ok=false` なのに `failure_kind` が無い、通常の要求への応答で `RuntimeInit`。
  - `Infer` の `ok=true` で `output_shape` が無い、空・0・負の次元、要素数・バイト数の積のオーバーフロー
    (checked 演算)、`PERSIST_OUT_SHM_SIZE` 超え、**その要求の入力に対する出力の形が契約と違う**。
    最後の検査は pool の中で、共有メモリを読む前に行う。`TileTensorContract::for_builtin(kind, TensorRt)` は既定のタイル寸法を
    返し、ベンチは寸法を上書きし、worker も入力の寸法を採るので、契約の `tile_size` は**実際の入力** (`input.shape()` の
    正方形 NCHW を確かめた値) に合わせる。検査は既存の `upscale/tensor_contract.rs` の検査から、形と要素数の共通部分を
    切り出して pool と後段で共有する (共有メモリは f32 なので要素型の検査は子に残す)。後段の `upscale.rs` の検査は残してよいが、
    pool の検査が先に worker を捨てる。
- `ok=false` で `seq` が一致し `failure_kind = CommandRejected` の応答は、対応が取れているので worker を残す (今と同じ)。
  例外は (d) の `DeviceLost`。
- worker を捨てた後の流れは既存のまま: `TrtWorkerLease::report_failure` が `pool.is_dead()` を見て
  `TrtWorkerLifecycleOwner::report_worker_died` を呼び、作り直し (連続失敗の上限 `MAX_INFER_DEATH_RECOVERIES = 3`、
  成功で 0 に戻る) か失敗の公開をする。失敗したタイルは既存の T51 の経路で DirectML に切り替わる。
  捨てた pool の共有メモリは pool と一緒に退役し (実際の終了は最後の lease の解放の後)、新しい pool は PID + `SHM_SEQ` の
  新しい名前で作り、既存の mapping を拒否するので、捨てた worker が後から書き込んでも新しい要求には届かない (待ちは足さない)。

**(c) 応答の通り道: 子の stdout を分けない。代わりに応答行に枠 (接頭辞) を付ける**

- 子 → 親の応答行は固定の接頭辞 (例 `@miv-trt-resp `) + JSON にする。親の stdout 読み取りスレッドは
  `read_until(b'\n')` でバイト列のまま行を取り、接頭辞をバイトで判定する:
  - 接頭辞で始まる行 → 応答として受信の列へ (JSON の解析は受信側、失敗は Protocol)。接頭辞だけの行も Protocol。
  - それ以外の行 (空行・非 UTF-8 を含む) → 雑音。`[TRT-worker stdout] ...` として lossy 変換でログへ (1 行 200 文字で切る)。
  - EOF → Transport (今と同じ)。読み取りの I/O エラー → Transport。
  - 読み取りの本体は `BufRead` を受け取る関数に切り出し、テストで実際の枠の処理を通す。
- これで NVIDIA の DLL 等が行単位で stdout に何か書いても応答は乱れない。改行なしの出力が応答行の先頭に
  くっついた場合は、応答が見つからず時間切れ (10 秒) → (b) で worker を捨てる。どちらの場合も「ずれ続ける」ことは無い。
- 信頼の境界: 同じ接頭辞・正しい seq・正しい形式の行を worker 以外の誰かが書くことまでは見分けない
  (worker のプロセスの中のコードは信頼する)。
- 採らなかった案と理由:
  - **親が別の匿名パイプを作って子に渡す**: 継承で渡すと、`std::process::Command` は Windows で継承可能なハンドルを全部
    子に渡す (`bInheritHandles = TRUE`) ので、同時に起動される別の子 (FFmpeg・PDF・EPUB・ASR の worker 等) にも書き込み端が
    漏れ、EOF で worker の終了を検出できなくなる。継承させずに起動後 `DuplicateHandle` で子へ複製し、値を stdin で伝える方法は
    可能だが、「子がハンドルを受け取るまで」の段階と、その失敗・時間切れの状態が起動手順に増える。
  - **名前付きパイプ**: 一意な名前・DACL (既定の DACL は Everyone に read を許す)・接続の待ち合わせと時間切れが増え、
    状態の組み合わせが増える。
  - **子の起動直後に `SetStdHandle` で STD_OUTPUT を stderr へ向け、元の handle を応答専用にする**: crt-static の exe と、
    それより前に読み込まれた CRT (ucrtbase 等) は起動時の handle 値を持ち続けるので、DLL の printf の行き先を確実には
    変えられない。どこまで効くかを手元で確かめる手段も無い。
  - 枠の方式は、書き手が誰でも・どの CRT 経由でも効き、親の読み取りスレッドの数行で済み、偽の worker で全部試せる。
- 連番 (a) と型付きの失敗 (b) だけでも「ずれ続ける」欠陥は 1 回の失敗 + worker の作り直しに収まる。
  (c) は混ざる引き金があっても TensorRT を使い続けられるようにするもの (行単位で混ざる限り、作り直しの上限を
  使い切って TensorRT が止まることが無い)。

**(d) worker の中で device を失ったら worker ごと捨てる (§1.1126 と同じ規則)**

- worker の**推論とモデル準備** (`handle_infer` の `session.run`・`prepare_worker_model` の読み込み) の失敗が §3.2 の判定で
  device の喪失なら、worker は `failure_kind = DeviceLost` を返す (`WorkerFailureKind` に追加)。判定は文字列にする前の
  `AiError` で行う (worker の `session.run` の失敗は `AiError::ort_status` でコードを残す)。
  親はこれを (b) の `discard_worker` に通す。TensorRT/CUDA の context は一度失うとそのプロセスでは戻らないことがある
  (CUDA の sticky error) ので、所有者であるプロセスごと作り直す。

### 2.3 変えないもの

- 1 要求ずつの直列 (worker の Mutex)、共有メモリの使い回し、作り直しの上限と通知、タイル単位の DirectML への切り替え。
- 時間切れ 10 秒・ハンドシェイク 45 秒。

## 3. §1.1126 device を失った後のセッション保持 (DirectML・AI 着色・worker の中)

### 3.1 今のコード

- `AiRuntime::with_typed_session_and_providers` (と `with_session` / `with_typed_session`)、`with_external_session_traced`
  は推論の失敗を返すだけで、セッションを捨てない。`DeviceReset` / `dxgi_error` の判定
  (`src/ai/directml.rs` の `provider_initialization_failure`) は**セッション作成時の**切り替え用だけ。
- 結果: スリープ復帰・GPU のリセット等で device を失うと、同じモデルを使う限りそのセッションを使い続ける
  (LRU で別のモデルに追い出されたときだけ作り直される)。AI 着色 (`src/ai/sana_colorize/service.rs`) も同じ。
- 顔・物体の検出 (`src/ai/detect.rs`・`src/ai/detect/ultralytics.rs`) は推論の失敗を `Ok(Err(DetectError::InferenceFailed))`
  で返すので、外側のラッパーからは成功に見える。
- いくつかの推論箇所は `AiError::Ort(format!(..))` でコードを捨てている (`trt_worker_runtime.rs` の `session.run`、
  `ui_erase.rs`・`ui_adjustment_panel.rs`・`tensorrt_builder.rs` の推論)。
- 推論のタイルは 1 要求の中で直列 (`upscale.rs` のタイルの列。`upscale_parallel.rs` は CPU の合成用)。通常の推論の失敗は
  `?` で要求を終える。
- 実際に device を失った状態で毎回失敗するのか、壊れた値を返すのかは**未確認** (ORT/DirectML の内部次第)。

### 3.2 device の喪失の判定 (1 つの述語)

`fn inference_lost_device(error: &AiError) -> bool` を `src/ai/` に 1 つだけ置き、AiRuntime・TRT worker・AI 着色が共有する。

- `AiError::OrtStatus { code }` で `code` が ORT の `DeviceReset`。
- または、`OrtStatus` / `Ort(String)` の文言に次の HRESULT (16 進、大文字小文字を区別しない) か名前が含まれる:
  `887A0005` DXGI_ERROR_DEVICE_REMOVED、`887A0006` DXGI_ERROR_DEVICE_HUNG、`887A0007` DXGI_ERROR_DEVICE_RESET、
  `887A0020` DXGI_ERROR_DRIVER_INTERNAL_ERROR。
- TRT worker の中では、加えて CUDA の復帰しない失敗の名前 (`cudaErrorIllegalAddress` / `illegal memory access`・
  `cudaErrorLaunchFailure` / `unspecified launch failure`) も device の喪失とする (worker 専用の追加の述語。文言は
  ORT の CUDA/TensorRT EP の出力に依存し、未確認)。`cudaErrorDevicesUnavailable` は一時的な混雑でも出るので入れない。
- `ExecutionProviderFailure` だけ (文言に上の印が無い) や、DirectML の内部パス (`\dml\` 等) を含むだけの失敗は
  device の喪失としない。作成時の判定 (`provider_initialization_failure`) は広く拾うが、推論時に広く拾うと、
  入力ごとに決まって起きる失敗やメモリ不足で、使用中の別のモデル (タグ付け・検出等) のセッションまで毎回捨てることになる。
- 文言の照合になるのは、ORT が HRESULT を型で返さないため (コードと文言しか無い)。**実際に device を失ったときの文言は
  誰も観測していない**。テストは文言の見本で行う。見本は ORT の `ORT_THROW_IF_FAILED` の形式
  (`... 887A0005 The GPU device instance has been suspended. ...`) を想定する。
- コードを捨てている推論箇所 (§3.1) は `AiError::ort_status` に揃え、`DeviceReset` のコードが述語に届くようにする。

### 3.3 device の喪失の世代 1 つで、観測した時点から古いセッションを切り離す

ロックを離してから捨てると、その間に待っていた別の要求が失敗したセッションを取得できる (v1 の欠陥)。
置き場は `AiRuntime` の `sessions` と `external_sessions` の 2 つで、ロックは入れ子にしない。
そこで `AiRuntime` に **device の喪失の世代**を 1 つ持たせる (AI 着色の `SanaSessions` は別の所有者で、世代を共有しない。§3.4):

- `AiRuntime { device_epoch: AtomicU64, .. }` (`AiRuntime` ごと。テストの実体どうしで混ざらない。TRT worker は別プロセスの別の実体)。
- `fn note_inference_failure(&self, error: &AiError) -> bool` は、`inference_lost_device` が真なら世代を 1 増やして
  ログ 1 行 (`[AI] device lost during inference (epoch N): <detail>`) を出し、真を返す。**失敗を観測した置き場のロックを
  持ったまま**呼ぶ (原子的な加算だけで、ほかのロックは取らない)。
- 各置き場は自分が属する世代 `seen_epoch` を持つ。置き場の**すべての入口** (取得・作成・貸し出し・lease の解放・
  `contains_key` / `is_loaded`・unload・外部モデルの明示解放) は、ロックを取る共通の関数を通し、その中で最初に
  `sync(current)` を呼ぶ。`seen_epoch != current` なら中身を全部 drop し (グループの LRU と pin の記録も空にする)、
  `seen_epoch = current` にする。世代はロックを持ったまま進めるので、次にロックを取った要求は必ず古い中身を捨ててから使う。
- **貸し出し直前にも照合する**: もう一方の置き場で作成中に世代が進む場合があるため、入口の同期だけでは足りない。
  共有・外部セッションは貸し出し直前に `seen_epoch` と現在の世代を比較し、違えば自分のロック内で同期して貸さない。
  共有モデルの作成も lease を返す前に照合する。一時セッションは作成**前**の世代を保存し、作成後の貸し出し直前に
  比較して違えば専用ロック内で drop する。失敗は専用の `AiError::SessionDiscardedAfterDeviceLoss`。
  これは ORT から device の喪失を観測したエラーではなく、`inference_lost_device` は偽、世代と観測ログを増やさない。
  要求の続行を止める `failed_due_to_device_loss` は、この失敗と実際の device 喪失の両方を真にする。
  通常の共有・外部キャッシュのロックは poison で panic する既存の規則を保ち、poison を回復する対象を増やさない
  (lease の Drop と既存のテスト用 inspection、以前から回復する一時セッションの専用ロックはそのまま)。
- **古いセッションを実際に解放する**: device を失った device を参照するセッションが 1 つでも残ると、D3D12 は同じアダプターの
  device を作り直せない (Microsoft の `D3D12CreateDevice` の仕様。実機では未確認)。そこで世代の変化を検出したラッパーは、
  自分のロックを離した**後**に、`AiRuntime` の 2 つの置き場を順に同期する (`sync_all_stores()`、ロックは 1 つずつ)。
  この同期は世代を確かめて古い中身だけを捨て、新しい世代の中身は消さない。待ち・再試行は足さない。
- **lease の使用時の照合**: `ModelLease` は取得時の `seen_epoch` を持つ (置き場への Weak と kind に加えて)。
  lease の `Drop` は上の「すべての入口の同期」の例外で、AiRuntime の世代を読まず、保存した世代と置き場の `seen_epoch` の比較だけを行う
  (Weak から AiRuntime の世代には届かず、比較だけで新しい pin を守れる)。
  - lease を持つ推論 (アップスケール・MangaJaNai のタイル推論 = `upscale.rs`、worker の Infer = `trt_worker_runtime.rs`、
    デノイズ = `denoise.rs`) は lease を渡して行う (`with_leased_session(&lease, f)`)。ロックの中で同期の後に
    `lease.epoch != seen_epoch` なら、セッションを貸さずに `AiError::SessionDiscardedAfterDeviceLoss` を返す。
    途中で作り直された新しいセッションを pin なしで使わず、lease が持つモデルの出どころ (MangaJaNai の source) と pin の数を守る。
  - lease の解放 (`Drop`) は、保存した `seen_epoch` と置き場の `seen_epoch` が違えば何もしない (古い lease が新しい pin を減らさない)。
  - lease を持たない複数回の推論 (MI-GAN の複数パス・複数タイル = `ui_erase.rs`、顔検出の解像度ごとの段 = `detect.rs`、
    ベンチ・engine の構築・ログ用の試し) は、今の `kind` / パスでの貸し出しのまま。途中で世代が進むと、同じモデルファイルから
    作り直したセッションで続くことがある。同じ重みの健全なセッションの出力は互いに置き換えられるので、世代を固定する状態は足さない
    (割り切り。古いセッションを使わないことは入口の同期が保証する)。
- ラッパーは closure の結果が `Err(e)` なら `note_inference_failure(&e)` を呼ぶ。対象は `with_typed_session_and_providers`
  (と、それに委ねる `with_session` / `with_typed_session`)、新しい `with_leased_session`、`with_external_session_traced`、
  `run_transient_session` (SubjectMatte。一時セッション自体は毎回捨てる)。
- **検出の二重の Result**: `detect.rs`・`detect/ultralytics.rs` は、推論の失敗 (`DetectError::InferenceFailed(AiError)`)
  を外側の closure の中で `runtime.note_inference_failure(&error)` に渡す (ロックを持ったまま。`LoadFailed` との区別は今のまま)。
  ロックを離した後の `sync_all_stores()` は、ラッパーが「closure の中で世代が進んだか」を前後の世代の比較で知って行う。
- **モデル準備**: `failed_due_to_device_loss` が真なら、通常の読込失敗へ変換する前に要求全体を中止する (旧 `app.rs` 経路も同じ)。通常の読込失敗で片方だけ続行する既存の規則は変更しない。
- **デノイズ + アップスケール**: `final_pipeline.rs` はデノイズが失敗しても拡大モデルがあれば続行する。デノイズの失敗が
  device の喪失または古い世代の拒否 (`failed_due_to_device_loss`) なら続行せず、その失敗を要求の失敗として返す (準備済みの拡大の lease は世代が違うので
  どのみち拒否され、後段の失敗で元の失敗が上書きされるため)。通常のデノイズの失敗の後の続行は今のまま。
  `app.rs` の同型の経路 (デノイズ → 拡大) も同じ規則にする。
- 要求の失敗の報告: タイル推論は直列で、失敗は `?` で要求を終えるので、後続のタイルの失敗で上書きされない。
- 再読み込みでは、作成時の既存の判定 (`create_with_fallback` の DirectML → 既定 → CPU) に乗る。新しい再試行は足さない。
- TRT worker の中の `AiRuntime` も同じ規則で動く (worker は (d) で直後に捨てられる)。worker の `LoadedTrtSources` は
  `runtime.is_loaded(kind)` を毎回確かめるので、世代で捨てられたセッションを読み込み済みと誤認しない。

### 3.4 AI 着色 (Sana)

- `SanaRunner::infer` の失敗を文字列ではなく `SanaInferError { reason: String, device_lost: bool }` で返す
  (`device_lost` は `SanaSessions::infer` の `AiError` に `failed_due_to_device_loss` を当てた結果。
  ORT の device 喪失と、古い世代のセッションを貸さなかった失敗の両方を含む)。
- worker の処理で、`runner.infer` から戻った**直後** (要求の停止の理由 `RunStop` を見る前) に `device_lost` なら、
  通常の `idle_since` の更新の代わりに、状態のロックの中で `loaded_sessions = None`、ロックの外で `runner.release_sessions()`
  (アイドル時の解放と同じ手順)、ログ 1 行。perf の `step_counts()` は解放の前に取る (失敗までに進んだステップ数を残す)。推論中に受付の変更・購読者の消失があっても解放する。
  次の要求は通常の読み込み (`needs_load`) を通る。読み込みが `DirectMlUnavailable` で失敗したら、既存どおり受付を閉じる。
- Sana のセッションは 1 本の worker スレッドだけが読み込み・推論・解放するので、世代は要らない (観測した worker が
  そのまま解放する。貸し出しの競合が無い)。読み込み中の warmup の失敗では、`finish_loading` が失敗を返して読み込みかけの
  セッションは保存されずに drop されるので、今のままで古いセッションは残らない。
- Sana と AiRuntime は互いのセッションを解放しない (§3.5)。
- その要求の失敗の記録は今と同じ (`RunStop::Live` のときだけ `state.failed` に記録し、購読者へ `Failed`)。§4。

### 3.5 限界 (この設計で直らないこと)

- 画面表示 (wgpu) は Windows では既定で DX12 を使い (設定で Vulkan も選べる)、D3D12 の device はプロセス内でアダプターごとに
  1 つなので、表示が DX12 で AI と同じ GPU なら、本当に device が失われたときは表示側も同じ device を失う。表示側は device を
  作り直さない (`render_failure_diagnostics.rs`: 捕捉されないエラーは panic、device lost は次回起動の診断に記録するだけ)。
  この場合、AI のセッションを作り直しても DirectML の device は作れず、作成時の既存の判定で CPU に落ちるか失敗する。
  直るのは mIV の再起動だけ (今と同じ)。この設計が直すのは「壊れたセッション・worker を使い続けて、失敗やずれが続く」ことで、
  device の回復そのものではない。表示が Vulkan か別の GPU の場合や TensorRT の worker (別プロセス) では、作り直しで回復できる
  見込み (未確認)。
- AI 着色 (Sana) と AiRuntime はセッションの所有者が別で、互いのセッションを解放しない。片方が device の喪失を見ても、
  もう片方は自分の推論が失敗するまで古い device を持ち続けるので、その間の作り直しは CPU に落ちるか失敗する
  (AI 着色は既存どおり受付を閉じる)。再起動で直る (割り切り。所有者の間に解放の通り道を作ると、初期化の順序・
  起こし方・貸し出しの境界の組み合わせが増える)。

## 4. 状態を減らす検討と、まれな失敗の割り切り

- **まれな失敗は割り切り (ログ + 通知 + 次の要求での作り直し)**。device の喪失・worker の応答の乱れは通常の使い方では
  まず起きない。再試行・途中状態の保持・失敗の種類ごとの回復は足さない。
  - 失敗した要求 (タイル・ページ) は失敗として通知する。TensorRT のタイルは既存の DirectML への切り替えで続く。
  - device を失った時点で進行中だったほかの要求のうち、lease を持つもの (アップスケール・デノイズ) は次の推論で失敗して終わる。
    lease を持たない複数回の推論 (MI-GAN・顔検出の段) は、作り直したセッションで続くことがある (§3.3)。
  - 表示が DX12 で AI と同じ GPU のとき、本当に device が失われた場合は、作り直しても GPU には戻らず、再起動が要る (§3.5、今と同じ)。
  - AI 着色で device の喪失のとき失敗した 1 ページは、今の規則どおりプロセスの間 `failed` に残る (再起動まで、そのページは
    失敗の表示)。`failed` から外す案は、表示側が再要求を繰り返して「読み込み → 失敗」を回し続ける組み合わせを増やすので採らない。
  - worker の作り直しの上限 (連続 3 回) を使い切ったら、既存どおり TensorRT を止めて通知する (手動の再起動は既存の入口)。
- **組み合わせを減らした点**:
  - worker の「対応が取れない」状態は 3 種の失敗 + 連番の不一致 + 形式違反に分かれるが、扱いは全部「その worker を捨てる」の 1 つ。
    文字列の分類 (どれが致命的か) を無くした。
  - セッションの捨て方は「device を失ったら AiRuntime の全部」の 1 つ。モデルごと・グループごとの部分的な捨て方は作らない。
  - 「捨てる」をロックの外の後処理にせず、世代 1 つ (原子的な加算) と各置き場の入口の同期にした。2 つのロックの順序と、
    捨てるまでの隙間の組み合わせが無くなる。pin と再作成の食い違いも、lease の世代の照合で切り離す。
  - 世代を固定するのは、すでに lease を持つ経路だけ。lease を持たない経路に「要求ごとの世代」を足す案は、同じ重みの出力が
    置き換え可能なので採らない。
  - 世代は AiRuntime の中だけ。AI 着色とは共有しない (1 本の worker が所有するので世代が要らず、所有者の間の解放の
    通り道を作らない。§3.5)。
  - stdout を分ける案 (ハンドルの継承・複製・名前付きパイプ) は起動手順と状態を増やすので採らず、行の枠で済ませた。
- 利用者の作ったデータには触れない (セッション・worker・キャッシュ済みの結果だけ)。

## 5. テスト (実装で足す)

TensorRT (偽の worker、GPU を使わない):

- `WorkerHandle` の子プロセス部分を差し替えられるようにする (書き込み先 `Box<dyn Write + Send>`・受信の列・時間切れの長さ・
  子プロセスは `Option`)。偽の worker は別スレッドで要求の行を読み、共有メモリ (`trt_worker_shm::SharedMem` を名前で開く) に
  連番ごとに違う値を書いて応答する。
- stdout の読み取り関数 (`BufRead` を受け取る) の単体テスト: 枠付きの行だけが届く、枠なしの行・空行・非 UTF-8 はログへ、
  接頭辞だけの行は Protocol、EOF は Transport。
- 1 回目の `Infer` の前に枠なしの 1 行 → 応答は正しく受け取れ、worker は生きたまま。
- 枠付きで読めない行 → その `Infer` は失敗、`is_dead()`、以後の `Infer` / `LoadModel` は送信せずに失敗。
  偽の worker の受信の列に残った本物の応答は誰にも消費されない。
- 古い連番の応答 (seq - 1) → 失敗 + `is_dead()`。
- 応答なし (短い時間切れ) → 失敗 + `is_dead()`。EOF・書き込みの失敗・flush の失敗 → 同じ。
- `ok=true` で `output_shape` 無し / 0・負の次元 / 積のオーバーフロー / 容量超え / 容量内で契約と違う形 /
  `ok=true` で `failure_kind` あり / `ok=false` で `failure_kind` 無し / 通常の要求に `RuntimeInit` → 失敗 + `is_dead()`。
- `ok=false` + `CommandRejected` + 連番一致 → 失敗だが worker は生きたまま、次の `Infer` は正しい出力 (その連番の値)。
- `ok=false` + `DeviceLost` → 失敗 + `is_dead()`。
- `LoadModel` の失敗 (読めない応答) → `is_dead()`。
- ハンドシェイクの連番違い → 起動失敗 (`Protocol`)。
- 捨てた worker が遅れて古い共有メモリに書いても、新しい pool の出力は変わらない (共有メモリ名が違う)。
- lifecycle (既存の偽の endpoint): 1 本目が失敗して `is_dead()` を返す → 次の要求は新しい `pool_id` の worker で、出力が正しい。
- worker 側: 要求の `seq` を応答へそのまま返す、読めない要求は `seq = None`、ハンドシェイクと初期化失敗は `seq = 0`、
  応答行に接頭辞が付く、device の喪失の推論失敗とモデル準備失敗は `DeviceLost` (行・応答を組み立てる関数の単体テスト)。

§1.1126:

- `inference_lost_device`: 見本の文言 (4 つの HRESULT・名前・`DeviceReset` コード・大文字小文字) は真、
  `ExecutionProviderFailure` だけ・`\dml\` を含むだけ・メモリ不足・形の不一致は偽。worker 用の CUDA の名前は worker の述語だけで真。
- `ModelSessions` (偽のセッション): 世代が進むと次の入口で pin 中も含め全セッションを drop し LRU を空にする。
  古い世代の lease の release は新しい pin を減らさない。古い世代の lease での貸し出しは拒否され、
  別の要求が作り直した新しいセッションを使わない。同期の後の `acquire_with` は新しく作る。
- `ExternalModelCache`: 世代が進むと次の入口で中身を捨て、作り直す。外部モデルの明示解放・`contains_key` 系の入口も同期する。
- ロックを離した後の `sync_all_stores()`: 失敗した側でない置き場の古い中身も解放され、新しい世代の中身は消えない。
- `with_leased_session`: 世代の違う lease はセッションを借りられない (アップスケール・worker の Infer・デノイズの経路)。
- デノイズ + アップスケール: `final_pipeline.rs` では、デノイズの device の喪失で拡大へ進まず、元の失敗 (ORT のコードを含む)
  を返す。`app.rs` の同型の経路 (成功画像だけを送り、失敗はログと切断で扱う) では、拡大へ進まないことと元の失敗のログを確かめる。
  通常のデノイズの失敗では今のとおり拡大へ進む (既存のテストを保つ)。
- worker の pool の契約検査: 既定と違うタイル寸法 (ベンチの上書き) の正常な応答は通り、寸法の違う応答は worker を捨てる。
- `AiRuntime` (CPU のセッションの既存の fixture、または `acquire_model_with_for_test`): closure が device の喪失の
  エラーを返す → 同じロックを待っていた次の呼び手は古いセッションを受け取らない、別のモデル・外部モデルの置き場も
  次の入口で空になる、元のエラーが返る、次の `acquire_model` で作り直す。device の喪失でない失敗 → 何も捨てない。
- 検出 (`detect.rs`・`ultralytics.rs`): 推論の device の喪失を注入すると外部モデルの置き場が次の入口で捨てられ、
  `InferenceFailed` / `LoadFailed` の区別は今のまま。
- AI 着色 (既存の偽の `SanaRunner`): `device_lost` の失敗 → `release_sessions` が 1 回呼ばれ、次の要求 (別のキー) で
  `load_sessions` が再び呼ばれる。同じキーの再要求は `failed` のまま。推論中に取り消された要求でも解放される。
  device の喪失でない失敗 → 解放しない (今と同じ)。

テストは変えたモジュールと足したテストだけを流す (`run-heavy.ps1 -Priority next`、DirectML の実セッションを作るものは `-Gpu`)。

## 6. 文書

- `docs/async-architecture.md` と `docs/architecture-overview.md` の TensorRT worker の IPC の説明に、連番・枠・
  「対応が取れなくなったら worker を捨てる」を足す。`docs/preset-and-adjustment.md` の AI の節に、device を失った後の
  セッションの作り直しを 1〜2 文で足す。
- 公開文書 (マニュアル・製品ページ) は変えない (利用者から見える機能・設定の変化は無い)。
- 永続データ: 変更なし (worker の IPC はプロセス間の一時的な形式、セッションはメモリだけ)。

## 7. v1 からの変更 (Astra の設計レビュー 1 回目)

- P1 検出の二重の Result で device の喪失がラッパーに届かない → §3.3 の「検出の二重の Result」。
- P1 lease の世代を解放時にしか照合しない → `with_leased_session` で使用時に照合 (§3.3)。
- P1 ロックを離してから捨てる隙間 → device の世代 (原子的な加算) と各置き場の入口での同期 (§3.3)。
- P1 Infer の出力の形の検査不足 → checked 演算と契約の検査を pool の中で共有メモリを読む前に (§2.2 (b))。
- P2 コードを捨てる推論箇所 → `AiError::ort_status` に揃える (§3.2)。`cudaErrorDevicesUnavailable` を外した。
- P2 枠と旧版ハンドシェイクの記述の矛盾・非 UTF-8 で読み取りスレッドが止まる → `read_until` とバイトでの判定 (§2.2 (a)(c))。
- P2 Sana の解放位置 → 推論の直後、停止の理由を見る前 (§3.4)。
- P3 すべての `emit_resp` に seq、`ok` と `failure_kind` の組み合わせの違反、ロック取得後の死亡判定、信頼の境界、
  `DuplicateHandle` の記述、上限は「連続」 → 反映。

## 8. v2 からの変更 (Astra の設計レビュー 2 回目、REVISE)

- P1 lease を持たない複数回の推論 (デノイズ・MI-GAN・顔検出) で「1 要求 1 世代」が成り立たない → デノイズは既に lease を
  持つので `with_leased_session` の対象に入れた。MI-GAN・顔検出は、同じ重みの出力が置き換え可能なので世代を固定しない
  (I2 と §3.3 に範囲を明記)。
- P1 デノイズ + アップスケールで元の失敗が後段の失敗に上書きされる → デノイズの device の喪失では拡大へ進まない (§3.3)。
- P2 もう一方の置き場が古い device を持ち続け、D3D12 の device を作り直せない → ロックを離した後に両方の置き場を順に同期して
  実際に解放する。世代はプロセスに 1 つにし、Sana も同じ世代で解放する (§3.3・§3.4)。調べた結果、表示 (wgpu の DX12) も
  同じ device を持つため、単一 GPU の本当の device の喪失は作り直しでは直らないことを §3.5 に書いた。
- P2 pool の契約検査に実際のタイル寸法が要る → 入力の形から合わせ、検査の共通部分を切り出す (§2.2 (b))。
- P3 lease の Drop は保存した世代との比較だけ、すべての入口 (`contains_key`・外部モデルの明示解放を含む) を共通のロック関数で
  同期、I2 の境界を「世代を進めた後に新たに貸さない」と明記 → 反映。

## 9. v3 からの変更 (Astra の設計レビュー 3 回目、REVISE)

- fix-2: デノイズ・拡大のモデル準備時も、device 喪失由来の失敗では片方だけの成功へ切り替えず要求を中止する (§3.3)。
- fix-3: 登録モデルの参照を外側の検査から準備まで共有し、旧経路の両モデル準備の順序・中止判断を製品とテストで共通化する。

- MI-GAN・顔検出の世代を固定しない判断と §3.5 の限界の判断は、Astra が同意 (v2 の要求を撤回)。
- 残りの指摘 (Sana → AiRuntime の解放の通り道が無い、Sana の要求の取り出しと貸し出しの間の世代の隙間、warmup の失敗が
  共有の世代に入らない) は、どれも v3 で Sana と AiRuntime に世代を共有させたことから出たもの。共有をやめ、Sana は
  1 本の worker が自分のセッションだけを §3.4 の規則で解放する形に戻した。互いを解放しない点は §3.5 に限界として書いた
  (状態を減らす規則: 所有者の間の通り道を作らない)。
- 「最長 60 秒」の記述は Sana との共有をやめたので削除。表示の限界は「表示が DX12 で AI と同じ GPU」に限定して書いた。
- `app.rs` の旧経路のテストの確かめ方を、その経路の扱い (成功画像だけを送る) に合わせた。
