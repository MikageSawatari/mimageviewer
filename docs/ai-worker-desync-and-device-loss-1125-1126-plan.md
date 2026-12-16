# §1.1125 TensorRT worker の応答ずれ / §1.1126 device を失った後のセッション保持 — 設計 (v6.4)

- 起票: [next-release-backlog.md](next-release-backlog.md) §1.1125・§1.1126。利用者の決定 2026-12-17「v6.4 で直す」。
- きっかけ: 5ch >>175 (報告者の記述: まれに画像全体がノイズになり、以後の画像も全部ノイズ、再起動で直る、AI 補正を使っていた)。
  報告者の AI の実行方式 (DirectML / TensorRT) は**未確認**。下の欠陥はコードから見つけたもので、
  >>175 の原因と確定したものではない。実行時の挙動は誰も観測していない。
- 担当: 設計 = ClaudeCode Opus 5.5、実装 = Codex GPT-6.1 Sol / high、独立レビュー = GPT-6.3 Astra / high (+ agy の第 3 の意見)。

## 1. 守る不変条件

- **I1 (TensorRT)**: 親が受け取る応答は、いま送った要求に対する応答だけ。対応が保証できなくなった worker
  (受信の失敗・時間切れ・形式違反・連番の不一致) は、その場で使用をやめ、以後その worker に要求を送らない。
- **I2 (DirectML / TensorRT の中)**: device を失って推論が失敗したら、その device に結び付いたセッションを
  使い続けない。次の要求は新しいセッション (または新しい worker) で処理する。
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

### 2.2 直し方

**(a) 要求の連番 (相関)**

- 親 → 子は `WorkerRequest { seq: u64, command: WorkerCmd }` の 1 行 JSON にする (入れ子。`#[serde(flatten)]` は
  内部タグ付き enum との組み合わせを避けるため使わない)。
- 子 → 親の `WorkerResp` に `seq: Option<u64>` を足し、子は受け取った要求の `seq` をそのまま返す。
  起動時のハンドシェイクは `seq = 0`、要求は 1 から `WorkerHandle` が単調に増やす。
- 子が要求の JSON を読めなかったときは `seq = None` の `CommandRejected` を返す (親から見ると不一致 = (b) で worker を捨てる)。
  親は常に正しい JSON を送るので、これは起きない前提の扱い。
- 親は応答の `seq` が送った値と一致しなければ Protocol 違反とする。ハンドシェイクも `seq == Some(0)` を要求する。
- worker は親と同じ exe (`current_exe`、bench は同時に作った隣の `mimageviewer.exe`) なので、旧版 worker との互換は持たない。
  旧形式の応答はハンドシェイクで Protocol 失敗になり、既存の起動失敗の扱い (Protocol は自動再試行しない) に乗る。

**(b) 受信の失敗は型のまま、どれでも worker を捨てる (1 か所)**

- `WorkerReceiveError` を `WorkerExchangeError { Transport, Timeout, Protocol }` にし、書き込み・flush の失敗も Transport、
  要求の serialize 失敗も Protocol として同じ型で返す (`send_cmd` は文字列にしない)。
- `TrtWorkerPool` に 1 つだけ入口を置く: `fn exchange_locked(&self, worker, &WorkerCmd) -> Result<WorkerResp, String>`。
  ここで `Err` は**種類を問わず** `discard_worker(kind, detail)` (= `mark_dead` + 型付きのログ 1 行) を通してから文字列で返す。
  `LoadModel` と `Infer` の両方がこの入口だけを使う。`classify_io_error` は削除する。
- 応答の中身の形式違反も同じ `discard_worker` を通す: `Infer` の `ok=true` に `output_shape` が無い、負の次元、
  出力が `PERSIST_OUT_SHM_SIZE` を超える、`ok=false` なのに `failure_kind` が無い。
- `ok=false` で `seq` が一致し `failure_kind = CommandRejected` の応答は、対応が取れているので worker を残す (今と同じ)。
  例外は (d) の `DeviceLost`。
- worker を捨てた後の流れは既存のまま: `TrtWorkerLease::report_failure` が `pool.is_dead()` を見て
  `TrtWorkerLifecycleOwner::report_worker_died` を呼び、作り直し (上限 `MAX_INFER_DEATH_RECOVERIES = 3`) か失敗の公開をする。
  失敗したタイルは既存の T51 の経路で DirectML に切り替わる。捨てた pool の共有メモリは pool と一緒に退役し、
  新しい pool は新しい共有メモリ名 (`SHM_SEQ`) を使うので、捨てた worker が後から書き込んでも新しい要求には届かない。

**(c) 応答の通り道: 子の stdout を分けない。代わりに応答行に枠 (接頭辞) を付ける**

- 子 → 親の応答行は固定の接頭辞 (例 `@miv-trt-resp `) + JSON にする。親の stdout 読み取りスレッドは、
  接頭辞で始まる行だけを応答として受信の列に入れ、それ以外の行は `[TRT-worker stdout] ...` として
  ログへ流す (1 行あたり 200 文字で切る)。接頭辞が付いているのに読めない行は Protocol 違反 = (b) で worker を捨てる。
- これで NVIDIA の DLL 等が行単位で stdout に何か書いても応答は乱れない。改行なしの出力が応答行の先頭に
  くっついた場合は、応答が見つからず時間切れ (10 秒) → (b) で worker を捨てる。どちらの場合も「ずれ続ける」ことは無い。
- 採らなかった案と理由:
  - **親が別の匿名パイプを作って子に継承させる**: `std::process::Command` は Windows で継承可能なハンドルを全部
    子に渡す (`bInheritHandles = TRUE`)。同時に起動される別の子 (FFmpeg・PDF・EPUB・ASR の worker 等) にも書き込み端が
    漏れ、EOF で worker の終了を検出できなくなる。漏れを防ぐには `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` 付きの
    CreateProcess を自前で書く必要があり、起動経路が丸ごと変わる。
  - **名前付きパイプ**: 一意な名前・DACL (既定の DACL は Everyone に read を許す)・接続の待ち合わせと時間切れが増え、
    状態の組み合わせが増える。
  - **子の起動直後に `SetStdHandle` で STD_OUTPUT を stderr へ向け、元の handle を応答専用にする**: crt-static の exe と、
    それより前に読み込まれた CRT (ucrtbase 等) は起動時の handle 値を持ち続けるので、DLL の printf の行き先を確実には
    変えられない。どこまで効くかを手元で確かめる手段も無い。
  - 枠の方式は、書き手が誰でも・どの CRT 経由でも効き、親の読み取りスレッドの数行で済み、偽の worker で全部試せる。
- 連番 (a) と型付きの失敗 (b) だけでも「ずれ続ける」欠陥は 1 回の失敗 + worker の作り直しに収まる。
  (c) は混ざる引き金があっても TensorRT を使い続けられるようにするもの (行単位で混ざる限り、作り直しの上限 3 回を
  使い切って TensorRT が止まることが無い)。

**(d) worker の中で device を失ったら worker ごと捨てる (§1.1126 と同じ規則)**

- worker の推論の失敗が §3.2 の判定で device の喪失なら、worker は `failure_kind = DeviceLost` を返す
  (`WorkerFailureKind` に追加)。親はこれを (b) の `discard_worker` に通す。TensorRT/CUDA の context は
  一度失うとそのプロセスでは戻らないことがある (CUDA の sticky error) ので、所有者であるプロセスごと作り直す。
- worker 自身の `AiRuntime` も §3 の規則でセッションを捨てるが、worker は直後に捨てられるので意味を持たない。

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
- 実際にこの状態で毎回失敗するのか、壊れた値を返すのかは**未確認** (ORT/DirectML の内部次第)。

### 3.2 device の喪失の判定 (1 つの述語)

`fn inference_lost_device(error: &AiError) -> bool` を `src/ai/` に 1 つだけ置き、AiRuntime・TRT worker・AI 着色が共有する。

- `AiError::OrtStatus { code }` で `code` が ORT の `DeviceReset`。
- または、`OrtStatus` / `Ort(String)` の文言に次の HRESULT (16 進、大文字小文字を区別しない) か名前が含まれる:
  `887A0005` DXGI_ERROR_DEVICE_REMOVED、`887A0006` DXGI_ERROR_DEVICE_HUNG、`887A0007` DXGI_ERROR_DEVICE_RESET、
  `887A0020` DXGI_ERROR_DRIVER_INTERNAL_ERROR。
- TRT worker の中では、加えて CUDA の復帰しない失敗の名前 (`cudaErrorIllegalAddress` / `illegal memory access`・
  `cudaErrorLaunchFailure` / `unspecified launch failure`・`cudaErrorDevicesUnavailable`) も device の喪失とする
  (worker 専用の追加。文言は ORT の CUDA/TensorRT EP の出力に依存し、未確認)。
- `ExecutionProviderFailure` だけ (文言に上の印が無い) や、DirectML の内部パス (`\dml\` 等) を含むだけの失敗は
  device の喪失としない。作成時の判定 (`provider_initialization_failure`) は広く拾うが、推論時に広く拾うと、
  入力ごとに決まって起きる失敗やメモリ不足で、使用中の別のモデル (タグ付け・検出等) のセッションまで毎回捨てることになる。
- 文言の照合になるのは、ORT が HRESULT を型で返さないため (コードと文言しか無い)。**実際に device を失ったときの文言は
  誰も観測していない**。テストは文言の見本で行い、設計書にそう書く。見本は ORT の `ORT_THROW_IF_FAILED` の形式
  (`... 887A0005 The GPU device instance has been suspended. ...`) を想定する。

### 3.3 AiRuntime: 1 か所でまとめて捨てる

- `AiRuntime` に `fn discard_sessions_after_device_loss(&self, detail: &str)` を 1 つ置く。共有のセッション置き場
  (`sessions` の `ModelSessions`) と外部モデルの置き場 (`external_sessions`) を**両方**空にし、ログ 1 行
  (`[AI] device lost during inference; discarded N shared + M external sessions: <detail>`) を出す。
  2 つのロックは入れ子にせず、順に取って離す。
- 呼ぶのは推論の入口のラッパー 2 つだけ: `with_typed_session_and_providers` (と、それに委ねる `with_session` /
  `with_typed_session`) と `with_external_session_traced`。どちらも closure の結果が `Err` で `inference_lost_device` が真なら、
  **自分のロックを離した後で** `discard_sessions_after_device_loss` を呼び、元のエラーをそのまま返す。
  `run_transient_session` (SubjectMatte) も失敗が device の喪失なら同じ関数を呼ぶ (一時セッション自体は毎回捨てている)。
- 使用中の要求 (lease の pin) があっても捨てる。device を失ったセッションを残す理由は無い。ただし `ModelSessions` の
  「セッションがある ⇔ グループの LRU に 1 件」の不変条件と pin の数を壊さないように、**世代 (epoch)** を足す:
  - `ModelSessions { epoch: u64, .. }`。`discard_all()` は全セッションを drop し、両グループの LRU を空にし、`epoch += 1`。
  - `ModelLease` は取得時の `epoch` を持ち、`release(kind, epoch)` は世代が違えば何もしない (古い lease が
    作り直した後の新しい pin を減らさない)。
  - 捨てた後、古い lease を持つ要求の次のタイルは `get_mut` でセッションが見つからず失敗する。その要求は失敗として終わり
    (最初の device の喪失のエラーを要求の失敗として報告する。後続のタイルの「見つからない」で上書きしない)、
    次の要求の `acquire_model` で新しく作られる。
- 再読み込みで device がまだ戻っていなければ、作成時の既存の判定 (`create_with_fallback` の DirectML → 既定 → CPU) に乗る。
  ここに新しい再試行は足さない。

### 3.4 AI 着色 (Sana)

- `SanaRunner::infer` の失敗を文字列ではなく `SanaInferError { reason: String, device_lost: bool }` で返す
  (`device_lost` は §3.2 の述語で `SanaSessions::infer` の `AiError` から決める)。
- worker の結果処理 (`service.rs` の推論後の分岐) で `device_lost` なら、`runner.release_sessions()` と
  `state.loaded_sessions = None` を、アイドル時の解放と同じ手順で行い、ログ 1 行を出す。次の要求は通常の読み込み
  (`needs_load`) を通る。読み込みが `DirectMlUnavailable` で失敗したら、既存どおり受付を閉じる (プロセスの間ずっと)。
- その要求の失敗は今と同じく `state.failed` に記録し、購読者へ `Failed` を返す (割り切り。§4)。

## 4. 状態を減らす検討と、まれな失敗の割り切り

- **まれな失敗は割り切り (ログ + 通知 + 次の要求での作り直し)**。device の喪失・worker の応答の乱れは通常の使い方では
  まず起きない。再試行・途中状態の保持・失敗の種類ごとの回復は足さない。
  - 失敗した要求 (タイル・ページ) は失敗として通知する。TensorRT のタイルは既存の DirectML への切り替えで続く。
  - AI 着色で device の喪失のとき失敗した 1 ページは、今の規則どおりプロセスの間 `failed` に残る (再起動まで、そのページは
    失敗の表示)。`failed` から外す案は、表示側が再要求を繰り返して「読み込み → 失敗」を回し続ける組み合わせを増やすので採らない。
  - worker の作り直しの上限 (3 回) を使い切ったら、既存どおり TensorRT を止めて通知する (手動の再起動は既存の入口)。
- **組み合わせを減らした点**:
  - worker の「対応が取れない」状態は 3 種の失敗 + 連番の不一致 + 形式違反に分かれるが、扱いは全部「その worker を捨てる」の 1 つ。
    文字列の分類 (どれが致命的か) を無くした。
  - セッションの捨て方は「device を失ったら AiRuntime の全部」の 1 つ。モデルごと・グループごとの部分的な捨て方は作らない。
  - pin と再作成の食い違いは、個々の lease を追いかけず、世代 1 つで切り離す。
  - stdout を分ける案 (ハンドルの継承・名前付きパイプ) は起動経路と状態を増やすので採らず、行の枠で済ませた。
- 利用者の作ったデータには触れない (セッション・worker・キャッシュ済みの結果だけ)。

## 5. テスト (実装で足す)

TensorRT (偽の worker、GPU を使わない):

- `WorkerHandle` の子プロセス部分を差し替えられるようにする (書き込み先 `Box<dyn Write + Send>`・受信の列・時間切れの長さ・
  子プロセスは `Option`)。偽の worker は別スレッドで要求の行を読み、共有メモリ (`trt_worker_shm::SharedMem` を名前で開く) に
  連番ごとに違う値を書いて応答する。
- 1 回目の `Infer` の前に JSON でない 1 行 (接頭辞なし) → 応答は正しく受け取れ、行はログへ。worker は生きたまま。
- 接頭辞付きで読めない行 → その `Infer` は失敗、`is_dead()`、以後の `Infer` / `LoadModel` は送信せずに失敗。
  偽の worker の受信の列に残った本物の応答は誰にも消費されない。
- 古い連番の応答 (seq - 1) → 失敗 + `is_dead()`。
- 応答なし (短い時間切れ) → 失敗 + `is_dead()`。空の行・EOF → 同じ。
- `ok=true` で `output_shape` 無し / 容量超え / `ok=false` で `failure_kind` 無し → 失敗 + `is_dead()`。
- `ok=false` + `CommandRejected` + 連番一致 → 失敗だが worker は生きたまま、次の `Infer` は正しい出力 (その連番の値)。
- `ok=false` + `DeviceLost` → 失敗 + `is_dead()`。
- `LoadModel` の失敗 (読めない応答) → `is_dead()`。
- ハンドシェイクの連番違い → 起動失敗 (`Protocol`)。
- lifecycle (既存の偽の endpoint): 1 本目が失敗して `is_dead()` を返す → 次の要求は新しい `pool_id` の worker で、出力が正しい。
- worker 側: 要求の `seq` を応答へそのまま返す、読めない要求は `seq = None`、応答行に接頭辞が付く (行を組み立てる関数の単体テスト)。

§1.1126:

- `inference_lost_device`: 見本の文言 (4 つの HRESULT・名前・`DeviceReset` コード・大文字小文字) は真、
  `ExecutionProviderFailure` だけ・`\dml\` を含むだけ・メモリ不足・形の不一致は偽。worker 用の CUDA の名前は worker の述語だけで真。
- `ModelSessions`: `discard_all` は pin 中も含め全セッションを drop し LRU を空にする。古い世代の lease の release は
  新しい pin を減らさない。捨てた後の `acquire_with` は新しく作る。捨てた後の `get_mut` は `None`。
- `AiRuntime` (CPU のセッションの既存の fixture、または `acquire_model_with_for_test`): closure が device の喪失の
  エラーを返す → そのモデル・別のモデル・外部モデルの置き場がすべて空、元のエラーが返る、次の `acquire_model` で作り直す。
  device の喪失でない失敗 → 何も捨てない。
- AI 着色 (既存の偽の `SanaRunner`): `device_lost` の失敗 → `release_sessions` が 1 回呼ばれ、次の要求で
  `load_sessions` が再び呼ばれる。device の喪失でない失敗 → 解放しない (今と同じ)。どちらも `failed` に記録される。

テストは変えたモジュールと足したテストだけを流す (`run-heavy.ps1 -Priority next`、DirectML の実セッションを作るものは `-Gpu`)。

## 6. 文書

- `docs/async-architecture.md` と `docs/architecture-overview.md` の TensorRT worker の IPC の説明に、連番・枠・
  「対応が取れなくなったら worker を捨てる」を足す。`docs/preset-and-adjustment.md` の AI の節に、device を失った後の
  セッションの作り直しを 1〜2 文で足す。
- 公開文書 (マニュアル・製品ページ) は変えない (利用者から見える機能・設定の変化は無い)。
- 永続データ: 変更なし (worker の IPC はプロセス間の一時的な形式、セッションはメモリだけ)。
