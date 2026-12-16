# 音声の出力先を選ぶ・WASAPI 排他・ASIO (§1.1114)

作成: 2026-12-16。状態: **設計中 (独立設計レビュー前)。実装は利用者の回答と統括の指示を待つ**。
対象版: v6.4 (段 1〜3 をそろえて出す。利用者の決定、2026-12-16)。
バックログ: [next-release-backlog.md §1.1114](next-release-backlog.md)。
担当: 設計・検収 = ClaudeCode Opus 5.5 / high、実装 = Codex GPT-6.1 Sol / high、
独立レビュー = GPT-6.3 Astra / high (実装の 1 回目には agy の第 3 の意見も付ける)。
観測の出どころ: この文書のコードの記述は 2026-12-16 のコード読み (worktree `feat-audio-output-1114`、
master `b2437faf9` 相当)。**実機では何も動かしていない**。ASIO SDK の規約は §14 の Web 調査 (HTML ページのみ)。

## 1. 要望と利用者の決定

- 要望 (利用者に届いたもの、2026-12-16): 動画も再生できるようになったので、出力先として ASIO か
  WASAPI の排他モードに対応してほしい。
- 利用者の決定 (2026-12-16、backlog §1.1114):
  1. 目的は **Windows のミキサー (共有モードのオーディオエンジン) の変換・音量の抑え込み・効果で
     意図せず歪むのを避けること**。mIV の処理 (音量・音量の正規化・安全リミッタ・mIV Sound
     (ユーザー VST3 と音響調整 EffeTune)・再生速度) は、排他・ASIO でもそのまま通す。
  2. **2 ch 専用のまま**。2 ch を超える出力は扱わない。
  3. 段 1 (出力機器の選択)・段 2 (WASAPI 排他)・段 3 (ASIO) を **そろえて v6.4** で出す。
- 確認に使える機器 (利用者の申告): メイン PC に ASIO の機器 2 台、サブ PC に 1 台。
  WASAPI 排他は ASIO の無い機器でも試せる。

## 2. 今の作り (コード読み)

### 2.1 出力

- 出力は `src/video/audio.rs` の `start()` の 1 か所。動画・音楽・動画→音声モード・Remote の
  headless player がすべてここを通る。`cpal::default_host().default_output_device()` を開き、
  `default_output_config()` のレートで **2 ch f32 / `BufferSize::Default`** の共有モード stream を作る
  (`cpal` 0.16 の WASAPI は `AUDCLNT_SHAREMODE_SHARED` 固定)。
- `start()` は `VideoPlayer::open` (`src/video/mod.rs` 12337 行付近) から **UI スレッドで同期的に**
  呼ばれる。`cpal::Stream` は `!Send` なので `AudioOutput` が保持し、`Drop` で pause → stream drop
  (同期) → pump の join (別スレッドへ逃がす) の順に止める。
- 起動時に `warm_up_default_output_device()` (`src/lib.rs` 1807 行) が別スレッドで既定機器へ
  無音 stream を 150 ms 開く。コメントに「cold boot で最初の stream 作成が 1 秒を超えることがある」。
- 機器のエラーは error callback で `AudioDiagnostics::record_device_error` に数えるだけで、
  pump がログへ出す (`audio.rs` 3311 行付近)。**再生側の状態は変えない** (機器が消えたときの
  戻り方は今は無い)。
- プレイヤーは「1 メディア = 1 cpal stream」。全画面の通常の開き直しは、新しい player を作る前に
  他の `FsCacheEntry::Video` を `fs_cache` から外す (`src/app.rs` 88628・88783 行付近)。native の
  fast-swap も、旧 player を新 player の構築前に drop する (`src/app/native_video.rs` 16326 行付近の
  2026-05-13 fix)。ただし `from_idx == target_idx` の経路と、ほかの viewer context (別ウィンドウ) の
  player は、この順序の保証の外にある (§10)。
- Remote の headless player (`VideoOutputConsumer::RemoteHeadless`、`src/app.rs` 87541 行) も同じ
  既定機器へ stream を開く。この player は意図的に一時停止のまま使われ、配信音声は別の時計なし
  worker (`clockless_transcode.rs`) が作る。

### 2.2 出力レートの producer と consumer

**producer** (どちらも呼ぶたびに既定機器へ問い合わせる。互いに独立):

| 場所 | 内容 |
| --- | --- |
| `audio::default_output_sample_rate()` | 既定機器の既定形式のレート。機器が無ければ `None` (呼び出し側が 48 kHz) |
| `audio::start()` 内 | 既定機器を開き直し、その時点の既定形式のレートで stream を作る |

**consumer**:

| 場所 | スレッド | 使い道 |
| --- | --- | --- |
| `src/video/mod.rs` 12298 行 `VideoPlayer::open` | UI | `decoder::spawn_with_initial_audio_track(target_rate)` → デコーダの `swresample` の出力レート |
| `audio::start()` | UI | `AudioBuffer.sample_rate` / `samples_per_sec`、callback の周期計算、stream のレート |
| `src/app.rs` 7256 行 `run_vst3_startup_load` | worker | 起動時のユーザー VST3 の `add_plugin(sample_rate)` |
| `src/ui_dialogs/vst3_actions.rs` 293 行 | worker | ユーザー VST3 の chain rebuild の `add_plugin(sample_rate)` |
| `src/effetune/mod.rs` 1954 行 `load_worker` | worker | EffeTune (音響調整) の `add_plugin(sample_rate)` |
| `DspBridge.sample_rate` (`src/video/dsp/mod.rs` 1525 行で `add_plugin` 時に保存) | 各所 | PDC latency の秒換算 (`dsp/mod.rs` 1074・3208 行)、UI 表示 (`preferences.rs` 3869、`vst3_manager.rs` 287、`app/native_video.rs` 10041)、`app/agent_sound_chain.rs` 25、`effetune/sound_service.rs` 223、Remote の `clockless_transcode.rs` の処理レートとレート不一致の判定 (`processing_sample_rate`・`mark_rate_mismatch`) |
| `warm_up_default_output_device()` | worker | 既定機器の既定形式 |

対象外: `crates/musicvideo-editor` と `crates/vst3-host-tester` はそれぞれ自前で `cpal` を使う別 exe。今回は触らない。

### 2.3 今のコードにある、この作業に関わる既存の問題 (コード読み)

- **E1: レートの食い違いの窓**。`default_output_sample_rate()` (デコーダのレート) と `start()`
  (stream のレート) が別々に既定機器へ問い合わせる。その間に既定機器や既定形式が変わると、
  デコーダの出力と stream のレートが食い違う (ピッチ・速度がずれる)。
- **E2: mIV Sound のレートが固定**。ユーザー VST3 と EffeTune は読み込み時の既定機器のレートで
  初期化され、あとで既定機器のレートが変わっても作り直さない。ローカルの pump にはレート不一致の
  検査が無い (Remote の `clockless_transcode.rs` には `mark_rate_mismatch` がある)。
- **E3: 機器が消えても再生側は気づかない**。error callback は数えるだけ。

E1・E2 は本設計の構造 (§5.3・§8) で同時に解消する。E3 は §9 の「出力の喪失」で扱う。

## 3. 目標と範囲

- 段 1: 環境設定で **出力方式** と **出力機器** を選べる。出力方式は
  「Windows の共有 (今と同じ)」「WASAPI 排他」「ASIO」の 3 つ。共有の機器は「Windows の既定」
  または特定の機器。
- 段 2: WASAPI 排他。Windows のオーディオエンジンを通さず、mIV が作った 2 ch の音を機器の形式
  (float32 / int32 / int24 / int16) へ mIV が変換して直接送る。
- 段 3: ASIO。`cpal` の `asio` feature。2 ch (ドライバの出力 1/2)。ドライバの設定画面を開く入口を置く。
- 3 方式とも、mIV の処理の順序・内容は今と同じ (`run_pump` → `processed` → `fill_output`)。
  **方式が変えるのは `fill_output` が書いた f32 2 ch をどこへどう渡すかだけ**。
- 既定は「Windows の共有 / Windows の既定」で、設定を変えない利用者の挙動は今と同じ (§5.5 の
  時計・レートの受け渡しの変更を除く。その変更は挙動を変えない構造の変更として扱う)。

対象外 (理由):

- 2 ch を超える出力、ASIO の出力チャンネルの組の選択 (利用者の決定で 2 ch 専用。出力 1/2 に固定)。
- 元の音のレートへ曲ごとに追従する出力 (§12 Q1。推奨案では出さない)。
- Windows の機器の抜き差しの通知 (`IMMNotificationClient`) による自動切替 (§4 D4)。
- MV エディタ・VST3 host tester (別 exe)。
- Remote の配信音声 (時計なし worker。出力機器を使わない)。

## 4. 状態の組み合わせを減らす検討 (CLAUDE.md「設計の簡素化」)

| # | 検討した手 | 採否 | 理由 |
| --- | --- | --- | --- |
| D1 | **出力機器の所有者を 1 つにする** (プロセスに 1 本の `audio-device` スレッド) | 採る | 開く・閉じる・機器一覧・ドライバの設定画面を 1 本の FIFO に並べると、「前の stream を閉じてから次を開く」が構造で保証される (排他・ASIO は同時に 1 本しか開けない)。ASIO ドライバ (COM) を常に同じスレッドから呼べる。UI スレッドで機器を開かなくなる (§11)。`!Send` の stream をこのスレッドに閉じ込められる |
| D2 | **出力レートは設定で決める固定レート** (曲ごとに機器を開き直してレートを追従しない) | 推奨 (Q1) | mIV Sound (VST3・EffeTune、Remote と共有の bridge) を 1 つのレートで動かし続けられる。曲ごとのレート変更に伴う bridge の作り直し・Remote との調停・機器の開き直しの組み合わせが消える。代わりに、44.1 kHz の音源を 48 kHz で出すときは mIV の `swresample` が変換する (Windows のミキサーではない) |
| D3 | **設定の変更は次に開くメディアから効かせる** (再生中のものを新しい出力へ移さない) | 推奨 (Q4) | 再生中の stream を別の方式へ移す処理を作らない。再生中のものはそのまま鳴り終わる。変更を早く確かめたい利用者は開き直せばよい |
| D4 | 機器の抜き差し・既定機器の変更は **開くときにだけ** 解決する (通知を購読しない) | 採る | 監視の状態を持たない。設定の機器が見つからなければ、そのメディアは既定の共有機器で鳴らし、知らせる。設定は書き換えない (挿し直せば次から戻る) |
| D5 | 機器を握るのは **プレイヤーが生きている間** (一時停止中も握る。今の「1 メディア = 1 stream」と同じ寿命) | 推奨 (Q2) | 一時停止で放すと、再開時の開き直し・他アプリに取られていた場合の戻り方の組み合わせが増える |
| D6 | **再生中の出力の喪失は、そのメディアの音を終わらせる** (同じメディアの途中で別の機器へ自動で移さない) | 採る | 機器が消える・他アプリに奪われる・ドライバがリセットを求めるは、まれか利用者の明示の操作。途中での付け替えは時計・PDC・seek と絡み組み合わせが多い。映像は既存の「音声レーン喪失」と同じく壁時計で続け、音声だけのメディアは止めて知らせる。次に開くメディアは §9 の通常の解決をもう一度通る |
| D7 | ASIO のドライバのリセット要求 (設定画面でバッファの大きさを変えた等) は、**同じレートなら stream を作り直して同じ source を付け直す** | 採る (例外) | 設定画面の操作は通常の操作なので D6 の割り切りの対象にしない (CLAUDE.md「相談するのは…通常の操作でも起こり得る場合」)。source (pump・`AudioBuffer`・時計) は stream から独立しているので、同じレートなら付け直しで済む。レートが変わった場合だけ D6 |
| D8 | 共有モードも自前の WASAPI 実装へ置き換えて 1 本にする | 採らない | 今いちばん使われ、検証が積まれている `cpal` の共有の経路を作り直す危険の方が大きい。共有は `cpal` のまま |
| D9 | 一時停止中だけ排他を放す、曲間だけ数秒握り続ける (猶予タイマー) | 採らない (今回) | タイマーの状態が増える。曲間の無音が実機で気になるとわかってから検討する |

## 5. 構造

### 5.1 出力の所有者: `AudioDeviceService` (`audio-device` スレッド)

- 新しいモジュール `src/video/audio_device/` (案)。プロセスに 1 本の `audio-device` スレッドと、
  そこへ要求を送る `AudioDeviceService` (`Arc`、`App` が起動時に作る。テストでは差し替え可能な
  backend を渡す)。
- スレッドが所有するもの: `cpal` の host と device、開いている stream (`cpal::Stream` /
  自前の排他 stream / `cpal` の ASIO stream)、読み込んだ ASIO ドライバ、機器一覧の作成。
- 要求は `crossbeam_channel` の 1 本の FIFO (`Mutex + Condvar` の再試行ループは書かない)。
  - `Open { stream_id, consumer, source, ticket }` / `Close { stream_id }`
  - `Enumerate { reply }` (環境設定の機器一覧)
  - `ResolveConfigured { settings_snapshot }` (設定の確定時と起動時。§8 の処理レートを再計算)
  - `AsioPanel { driver }` / `AsioRelease` (§7.4)
  - `WarmUp` (起動時。今の `warm_up_default_output_device` を置き換える。共有のときだけ実行)
- `AudioOutput` (player 側の型) は stream を持たず、`stream_id` と送信口を持つ。`Drop` は
  `Close` を送るだけで返る (今の「pump の join を別スレッドへ逃がす」はそのまま)。
  **今は `Drop` が同期で stream を止めるので「旧 player の drop が終われば旧 stream は止まっている」が
  成り立つ。新しい形では、それを「`Close` が FIFO で次の `Open` より先に処理される」が保証する**。
  旧 source の音が残らないこと (今の `Drop` のコメントの目的) は、`Close` を受けた時点で callback が
  旧 source を読まなくなることで守る (§5.4)。
- 複数の viewer context の player は同じ service を共有する。service は **出力機器という 1 つの
  プロセス資源の所有者** であり、各 player の items・cache・texture・時計には触らない。player へ
  伝えるのは、その player の `ticket` と、その player の時計 (`Arc<AvClock>`) への「出力喪失」の
  通知だけ (§9)。

### 5.2 backend

```text
trait OutputBackend {
    fn open(&mut self, request: &ResolvedOpen, render: RenderFn) -> Result<OpenedStream, OpenError>;
    // RenderFn: FnMut(&mut [f32]) — 2 ch interleaved f32 を書く。中身は今の fill_output。
}
```

- `SharedCpal`: 今と同じ `cpal` の WASAPI 共有。機器は「既定」または ID 指定 (§6.2)。
- `WasapiExclusive`: 自前 (§7)。
- `AsioCpal`: `cpal` の ASIO host (§7.4)。`asio` feature が無いビルドでは存在しない。
- どの backend も **`fill_output` を変えずに呼ぶ**。f32 2 ch を作るところまでは 3 方式で同じコード。
  機器の形式への変換 (int24 など) は backend の内側の最後の段で行う。
- テストでは `FakeBackend` (開いた順・閉じた順・失敗の注入を記録する) を使う。

### 5.3 出力形式の受け渡し: `OutputFormatTicket`

今は UI スレッドがレートを先に問い合わせてデコーダへ渡し、別に stream を開く (E1)。新しい形:

1. `VideoPlayer::open` (UI) は `OutputFormatTicket` (`Arc`、1 回だけ値が入る。`Mutex + Condvar`) を作り、
   `Open` を service へ送る (待たない)。同じ ticket をデコーダと pump に渡す。
2. `audio-device` スレッドが §9 の順に出力を決めて stream を開き、**実際に開いた stream のレート**
   (と backend の種類・機器名・形式) を ticket に入れる。開けなければ「音なし」を入れる。
3. デコーダ (demux / audio の worker スレッド) は、音声の `swresample` を作る前に ticket を待つ
   (UI スレッドは待たない)。待ちの上限は 5 秒。超えたら「音なし」とみなし、ログと通知
   (まれな失敗の割り切り)。
4. pump の `AudioBuffer.sample_rate` / `samples_per_sec` も ticket の値で決める。pump は最初の
   `AudioFrame` を受ける前に ticket が決まっている (デコーダが ticket を待ってから frame を送るため)。
5. 「音なし」のときは、今の `start()` 失敗と同じ扱い (`clock.mark_audio_inactive()`、映像だけ再生、
   音声だけのメディアは既存の音声レーン失敗の表示) に合流させる。

これで「デコーダのレート = 開いた stream のレート」が構造で成り立つ (E1 解消)。音声トラックの切替
(`audio_track_selection`) は同じ stream のまま同じレートを使う (今と同じ)。

実装担当が確かめること: `target_rate` を使うデコーダ内の箇所を全部挙げ、ticket を待つ点より前に
レートを使う箇所が無いこと。待つ点が UI スレッドから同期で呼ばれる経路に無いこと。

### 5.4 callback と source

- service は stream ごとに「source」(今の `cb_buffer`・`cb_clock`・`cb_engine_state`・`cb_diagnostics`、
  つまり今の callback が捕まえている値) を持ち、backend の render 関数はそれを使って `fill_output` を呼ぶ。
- `Close` を受けたら、まず stream の callback が source を読まないようにし (stream を pause / 停止)、
  それから stream を落とす。今の `Drop` の 1.〜3. と同じ順序。
- D7 の付け直しは、同じ source のまま backend の stream だけを作り直す。

### 5.5 時計

- 時計 (`AvClock`) の進め方は変えない。どの backend も `fill_output` の「実消費サンプル数だけ PTS を
  進める」を通る。排他・ASIO の callback の周期は機器の周期 (排他は機器の既定周期、ASIO はドライバの
  バッファ) になるだけ。
- 出力側の遅延 (機器のバッファ) は今も時計に入れていない (共有モードも同じ)。排他・ASIO で遅延が
  変わっても扱いは今と同じ。映像とのずれが実機で気になる場合は別項目にする (§13 の確認で見る)。

## 6. 機器の選択と設定 (段 1)

### 6.1 設定

`Settings` に追加 (どれも `#[serde(default)]`。既定は今と同じ挙動):

| キー (案) | 型 | 既定 | 意味 |
| --- | --- | --- | --- |
| `audio_output_mode` | enum `Shared` / `WasapiExclusive` / `Asio` | `Shared` | 出力方式 |
| `audio_output_device_id` | `Option<String>` | `None` | 共有・排他: WASAPI の endpoint ID (`None` = Windows の既定)。ASIO: ドライバ名 |
| `audio_output_device_label` | `String` | `""` | 表示用の最後に見えた名前 (機器が見つからないときの表示) |
| `audio_output_sample_rate` | `Option<u32>` | `None` | 排他・ASIO のレート。`None` = 機器の既定 (§8.1) |

- 保存は既存の環境設定の OK → `Settings` 保存経路。新しい保存経路を作らない。
- ASIO の無いビルド (`asio` feature 無効) で `Asio` が保存されていたら、開くときは共有の既定へ戻して
  知らせる (設定は書き換えない)。

### 6.2 機器の ID

- 共有・排他の機器は WASAPI の endpoint ID (`IMMDevice::GetId`) で覚える。名前は同じ名前の機器が
  複数あり得るので鍵にしない。
- 共有で特定の機器を開くには `cpal` 側でも ID で機器を選べる必要がある。`cpal` 0.17 で
  `DeviceTrait::id` と `HostTrait::device_by_id` が入った (cpal の CHANGELOG、2026-12-16 に読んだ)。
  **推奨: 段 1 の最初に `cpal` を 0.18 系 (2026-12-16 時点の最新 0.18.2) へ上げる** (本体 crate だけ。
  MV エディタ・tester は 0.16 のまま)。ASIO の側でも 0.17〜0.18 に `kAsioResetRequest` の処理、
  `kAsioBufferSizeChange` での大きさの追従、レート変更時の `StreamInvalidated` が入っている。
  - 上げるときに実装担当が確かめること: 0.18 で `build_*_stream` が自動で始まらなくなった
    (`play()` を明示。今のコードは呼んでいる)、`StreamConfig` を値で渡す、既定機器の stream が
    Windows の既定の変更に追従するようになった (今の「既定」の共有 stream の挙動が変わる。追従先の
    レートが違う場合に `cpal` が変換するか、エラーになるかをコードで確かめ、`DeviceChanged` の
    扱いを §9 に合わせる)。
  - 0.18 系へ上げられない理由が見つかったら、0.16 のまま「`cpal` の機器一覧を名前で突き合わせ、
    同名が複数なら既定へ戻す」に落とし、設計担当へ返す。
- ASIO はドライバ名 (`cpal` の ASIO device 名 = レジストリのドライバ名) で覚える。

### 6.3 環境設定の画面

「動画・音声」ページに「音声の出力」の段を足す (配置は実装担当が既存の段に合わせる):

- 出力方式: ラジオ 3 つ (「Windows の共有」「WASAPI 排他」「ASIO」)。ASIO の無いビルドでは ASIO を出さない。
- 出力機器: 方式に応じた一覧。共有は先頭に「Windows の既定」。保存済みの機器が見つからなければ
  「(見つかりません) <最後の名前>」を選択中として残す。
- サンプルレート (排他・ASIO のとき): 「機器の既定」と、機器が受けるレート (§7.2・§7.4)。
- ASIO のとき「ドライバの設定を開く」ボタン (§7.4)。
- 注意の 1 文 (排他・ASIO のとき): 「再生中は、ほかのアプリの音が出ません。Windows の音量は効かず、
  mIV の音量で調整します。」
- 一覧は画面を開いたとき (と「更新」ボタン) に service の `Enumerate` で取る。取得中は「読み込み中」、
  失敗は 1 行の表示。**UI スレッドで機器を列挙しない**。
- 設定の確定で `ResolveConfigured` を送る (§8)。再生中のメディアは今の出力のまま (D3、Q4)。

### 6.4 いま鳴っている出力の表示

- 動画の右の情報欄と音楽ビューの状態行に 1 行: 例「出力: WASAPI 排他 / <機器名> / 44.1 kHz 32 bit float」、
  共有に戻ったときは「出力: Windows の共有 (排他を使えなかったため)」。ticket の値を表示するだけ。
  実機確認の手がかりにもなる。置き場所は実装担当が既存の情報欄に合わせる。

## 7. 方式ごとの詳細

### 7.1 共有 (`SharedCpal`)

- 今と同じ。機器が「既定」なら今と同じ `default_output_device()`、ID 指定なら `device_by_id`。
- レートは機器の既定形式 (今と同じ)。`audio_output_sample_rate` は使わない。

### 7.2 WASAPI 排他 (`WasapiExclusive`、自前)

- `windows` crate (今 0.61。必要な feature `Win32_Media_Audio` 等を足す) で実装する。
- 専用の描画スレッドを stream ごとに 1 本 (`audio-device` スレッドが作り、stream の寿命と同じ)。
  MMCSS は "Pro Audio"。`AUDCLNT_STREAMFLAGS_EVENTCALLBACK` の event 駆動、バッファは機器の既定周期。
  `AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED` は、Microsoft の文書どおり整列した大きさで初期化し直す手順で扱う
  (これは症状の再試行ではなく、API の決まった手順)。
- 形式: 2 ch の `WAVEFORMATEXTENSIBLE`。選んだレートで `IsFormatSupported(EXCLUSIVE)` を
  float32 → int32 (有効 32 bit) → int32 (有効 24 bit) → int24 packed → int16 の順に試し、最初に通ったもの。
  - 変換は描画スレッドで f32 → 機器の形式。まず [-1, 1] に clamp (安全リミッタの上限は 0 dBFS なので
    通常は効かない)。int16 だけ TPDF ディザ (決まった種の乱数。テストで再現できるように)、
    int24・int32 はディザなし。
- 機器の既定のレート (`audio_output_sample_rate = None`) は、機器の既定形式
  (`PKEY_AudioEngine_DeviceFormat`、取れなければ `GetMixFormat`) のレート。どちらも機器を握らずに取れる。
- 環境設定に出す「受けるレート」は 44.1 / 48 / 88.2 / 96 / 176.4 / 192 kHz のうち、
  float32〜int16 のどれかで `IsFormatSupported(EXCLUSIVE)` が通るもの (握らずに問い合わせられる)。
- 機器の hardware volume は触らない。Windows の音量スライダーは排他では効かない (画面の注意文)。
- エラー: `GetBuffer` / `ReleaseBuffer` の `AUDCLNT_E_DEVICE_INVALIDATED` 等は §9 の「出力の喪失」。

### 7.3 他アプリとの関係 (排他)

- 他のアプリが共有で鳴らしている機器を排他で開けるかは、Windows の機器のプロパティ
  「アプリケーションによりこのデバイスを排他的に制御できるようにする」「排他モードのアプリケーションを
  優先する」に依存する (Microsoft の仕様。実機での組み合わせは未確認、§13 で確かめる)。
  開けなければ `AUDCLNT_E_DEVICE_IN_USE` 等で §9 の戻り方 (共有へ)。

### 7.4 ASIO (`AsioCpal`)

- `cpal` の ASIO host (`HostId::Asio`)。ドライバの読み込み・呼び出しはすべて `audio-device` スレッド
  (D1)。`asio-sys` は同時に 1 つのドライバしか読み込めない前提で扱う。
- 2 ch: ドライバの出力 1/2 だけを使う。ドライバの既定のサンプル形式へ `cpal` が変換できない組み合わせ
  (int24 など) がある場合は、`cpal` に生の形式で開かせて §7.2 と同じ変換関数を使う。実装担当は
  0.18 系の `cpal` の ASIO stream がどの形式の組み合わせを受けるかをコードで確かめる。
- レート: 開くときに `audio_output_sample_rate` (`None` = ドライバの今のレート) をドライバへ求める。
  ドライバが受けなければ §9 の戻り方。環境設定の「受けるレート」は、ドライバを読み込んでいる間に
  `CanSampleRate` で調べたもの。
- **ドライバを読み込む時期** (ASIO の機器は 1 つのアプリしか使えないものが多い):
  - プレイヤーが開いている間 (D5)。最後の stream を閉じたらドライバも放す。
  - 環境設定の「音声の出力」で ASIO を選んでいる間 (一覧・レートの確認、設定画面のため)。
    環境設定を閉じたら、開いている stream が無ければ放す。
  - 起動時には読み込まない (`WarmUp` は共有のときだけ)。
- 「ドライバの設定を開く」: `audio-device` スレッドで、読み込み済みのドライバに `ASIOControlPanel` を
  呼ぶ。`cpal` 0.18 系がこれを公開していなければ `asio-sys` の binding を使う。どちらにも無ければ
  設計担当へ返す (ボタンを出さない案に落とす)。
- リセット要求 (`kAsioResetRequest`、設定画面でバッファの大きさを変えたとき等) は D7: 同じレートなら
  stream を作り直して同じ source を付け直す。レートが変わっていれば §9 の「出力の喪失」(そのメディアの
  音を終える)。`cpal` 0.18 系がこれをどう知らせるか (`StreamInvalidated` 等) は実装担当がコードで確かめる。

## 8. サンプルレートと mIV Sound・Remote

### 8.1 処理レート (configured processing rate)

- service は「設定の出力で鳴らすときのレート」= **処理レート** を 1 つ持ち、memory の snapshot
  (`AtomicU32` + 世代) で公開する。今の `default_output_sample_rate()` の呼び出し 3 か所
  (VST3 起動時・chain rebuild・EffeTune の読み込み) は、機器へ問い合わせずこの値を読む。
  - 共有: 選んだ機器 (既定ならその時点の既定機器) の既定形式のレート。
  - 排他: `audio_output_sample_rate`、`None` なら機器の既定形式のレート。
  - ASIO: `audio_output_sample_rate`。`None` (ドライバの今のレート) のときはドライバを読み込まないと
    わからないので、**ASIO を選ぶときはレートの指定を必須にする** (環境設定で ASIO を選ぶと、
    ドライバの今のレートを初期値として入れる)。起動時にドライバを読み込まずに処理レートが決まる。
- 処理レートは起動時と `ResolveConfigured` (設定の確定) で計算し直す。共有で「既定」を選んでいる場合、
  Windows の既定機器のレートが変わったことは、次の `Open` で開いた stream のレートとして見える (D4)。
  その時点で処理レートも更新する。

### 8.2 mIV Sound (ユーザー VST3・EffeTune) のレート

- **不変条件: ローカルの pump は、DSP の段のレート (`DspBridge.sample_rate`) が stream のレートと
  等しいときだけ、その段を通す**。違えば、そのメディアではその段を通さず (dry)、1 回だけ知らせる
  (「mIV Sound は出力のレートと違うため、このメディアでは通していません」)。Remote の
  `mark_rate_mismatch` と同じ考え方。今は検査が無い (E2)。
- 処理レートが bridge のレートと違うことを App が見たら (起動時・設定の確定・`Open` の結果)、
  ユーザー VST3 は既存の chain rebuild、EffeTune は既存の読み込み直しの経路で、処理レートで作り直す。
  実装担当は EffeTune のレート変更での読み込み直しの経路 (保存状態を保ったまま) が今あるかを確かめ、
  無ければ設計担当へ返す。
- 一時的な戻り (§9 で排他が使えず共有で鳴った等) で stream のレートが処理レートと違うときは、bridge を
  作り直さない (そのメディアだけ dry)。作り直しの目標は常に処理レートなので、戻りのたびに行き来しない。
- 作り直しが終わると bridge のレート = stream のレートになり、再生中の pump は既存の DSP の
  受け渡し (`newly_applicable_dsp` → `request_dsp_handoff`) で途中から段を通し始める。
  実装担当はこの経路が「レート不一致の解消」でも起動することを確かめる。

### 8.3 Remote

- Remote の headless player は **常に共有の既定機器** を使う (今と同じ)。排他・ASIO の設定を使わない。
  ローカルで同じ機器を排他・ASIO で握っていれば開けず、§9 の「音なし」になる (この player は一時停止の
  まま使われるので、配信には影響しない。配信音声は時計なし worker)。
- Remote の配信 (`clockless_transcode.rs`) は bridge のレートに合わせる今の仕組みのまま。§8.2 で
  bridge を作り直したときも、今の `processing_sample_rate` / `mark_rate_mismatch` の経路で追従する。

## 9. 開くときの決め方と失敗の戻り方

`Open` を受けた `audio-device` スレッドの手順 (Presentation の player):

| 状況 | 戻り方 | 知らせ方 |
| --- | --- | --- |
| 設定どおり開けた | そのまま | 情報欄の出力表示だけ |
| 設定の機器が見つからない (抜いた・ドライバが無い) | 共有の既定機器で開く | トースト「選んだ出力機器が見つからないため、Windows の既定で再生します」(起動中に同じ理由は 1 回) |
| 排他: 他のアプリが使用中 (`AUDCLNT_E_DEVICE_IN_USE`)・排他を許可していない | **同じ機器の共有** で開く | トースト「<機器名> を排他で使えないため、共有で再生します」 |
| 排他: 選んだレートでどの形式も受けない | 同じ機器の共有で開く | トースト「<機器名> が <レート> を受けないため、共有で再生します」 |
| ASIO: ドライバを読み込めない・使用中・レートを受けない・stream を作れない | 共有の既定機器で開く | トースト (理由つき) |
| 共有でも開けない | 音なし (今の `start()` 失敗と同じ。映像だけ) | 今と同じログ + トースト「音声を出力できません」 |
| mIV の別の player が同じ機器を排他・ASIO で握っている (§10) | 共有の既定機器がその機器でなければ、共有の既定で開く。同じ機器なら音なし | トースト「ほかの画面で再生中のため、音声を出せません」 |

- 戻ったときも保存済みの設定は書き換えない (D4)。
- 共有へ戻ったときのレートは ticket が運ぶので、デコーダはそのレートで変換する (§5.3)。mIV Sound は
  §8.2 の不変条件で dry になり得る (知らせる)。

**再生中の出力の喪失** (D6):

- 共有の機器が消えた (`DeviceNotAvailable`)、排他の `AUDCLNT_E_DEVICE_INVALIDATED`、ASIO の
  レートの変わったリセット要求・ドライバの停止。
- `audio-device` スレッドが stream を閉じ、その player の時計へ「出力喪失」を知らせる。player 側は
  **既存の音声レーン喪失と同じ終わり方** に合流させる (映像は壁時計で続ける、音声だけのメディアは
  既存の音声レーン失敗の表示)。新しい再生状態は足さない。実装担当は、レーン喪失のどの部分
  (デコーダの audio lane を閉じて back-pressure を止める、`mark_audio_lane_lost`) を共有できるかを
  コードで確かめ、合流できない理由があれば設計担当へ返す。
- トースト「音声の出力機器が使えなくなりました。次に開くメディアから、使える出力で再生します」。
- `BackendSpecific` 等の一時的なエラーは今と同じくログだけ (喪失にしない)。`cpal` 0.18 の
  既定の共有 stream の `DeviceChanged` (既定機器へ追従した通知) は喪失にしない。

**まれな失敗の割り切り** (CLAUDE.md): ticket の 5 秒超過、`audio-device` スレッドの panic・切断、
COM の初期化失敗、変換の途中の異常はログ + トースト「音声を出力できません」で終える。再試行・
別方式への多段の戻り・回復の仕組みは作らない。`audio-device` スレッドが死んだら、以後のメディアは
音なし (再起動で戻る)。

## 10. 同時に複数の player

- 今の作りでは、1 つの viewer context の中では「新しい player を作る前に他の player を外す」
  (§2.1)。別の viewer context (別ウィンドウ) の player や Remote の headless player は同時に生き得る。
- service はプロセスに 1 つなので、規則を 1 つにする: **排他・ASIO の機器は先に開いた stream が持つ。
  後から同じ機器を求めた `Open` は §9 の表のとおり** (先に鳴っているものを止めない。他の context の
  player に触らない)。
- 同じ viewer context の中で旧 player がまだ生きているのに新 player を開く経路 (`from_idx == target_idx`
  の fast-swap、ほかにあれば) は、旧 player の `Close` が先に FIFO へ入る順になっているかを実装担当が
  列挙して確かめる。旧 player を後で drop する経路があれば、新 player の構築より前に drop する
  (今の 2026-05-13 fix と同じ向き) か、設計担当へ返す。**これは通常の操作 (同じ動画の開き直し・ループ)
  なので、割り切りではなく構造で直す**。
- detached viewer の述語・viewport 経路には触らない (CLAUDE.md の凍結ルール)。触る必要が出たら止めて
  設計担当へ返す。

## 11. UI の応答性と計装

- UI スレッドから外れるもの: 機器を開く・閉じる (今は `VideoPlayer::open` と `Drop` で UI 同期)、
  既定機器のレートの問い合わせ (今は `VideoPlayer::open` で UI 同期)、機器一覧、ASIO の読み込みと
  設定画面。UI は `Open` / `Close` / `Enumerate` を送るだけで待たない。
- デコーダの ticket 待ちは worker スレッド (§5.3)。
- `ui-responsiveness.md` §4 に 1 段落を足す (実装と同時)。
- perf event (`cat = "audio_out"`): `device_open` (backend・機器・レート・形式・ms・成否・戻りの理由)、
  `device_close` (ms)、`device_fallback`、`device_lost` (理由)、`asio_reset` (同じレートで付け直したか)、
  `enumerate` (件数・ms)。今の `stream_open` / `stream_end` は保つ (backend の欄を足す)。
  RT callback では今と同じく atomics だけを触り、文字列の組み立て・perf の書き込みは pump か
  `audio-device` スレッドで行う。

## 12. 利用者への質問 (統括の推奨つき)

- **Q1 出力のレート**:
  - A (推奨): 排他・ASIO のレートは設定で 1 つ決める (既定は機器の既定)。どのメディアもそのレートで
    出し、違うレートの音源は mIV が変換する。mIV Sound・Remote はそのレートで動き続ける。曲ごとの
    開き直しは無い。
  - B: 元の音のレートへ曲ごとに合わせる (44.1 kHz の音源は 44.1 kHz で出す)。レートが変わるたびに
    機器を開き直し (短い無音)、mIV Sound (VST3・音響調整) を作り直す (数百 ms〜数秒。その間は dry
    または待ち)、Remote と共有の bridge の調停が増える。見積もり +1〜2 週間。A の後から足せる構造に
    してある (ticket がレートを運ぶので)。
- **Q2 機器を握る時間** (排他・ASIO):
  - A (推奨): メディアを開いている間 (一時停止中も握る)。閉じたら放す。曲送りでは開き直すので、曲間に
    短い無音が入り得る (長さは実機で測る)。
  - B: 再生中だけ握る (一時停止で放す)。再開時に開き直す。その間に他のアプリが使っていたら共有で再開。
  - C: A に加え、閉じた後も数秒は放さない (曲間の無音を短くする。タイマーの状態が増える)。
- **Q3 ASIO SDK の許諾** (§14):
  - A (推奨): Steinberg の独自ライセンス (無料)。利用者が契約書に署名して Steinberg へ送り、Steinberg の
    署名入りの契約書が戻ってから ASIO 対応版を配布する。**戻るまでの日数がわからないので、v6.4 の
    日程に影響し得る**。早めの送付を勧める。戻らなければ v6.4 は段 1・2 だけで出し、ASIO は後の版
    (ASIO を含むビルドは配布しない)。
  - B: GPLv3。署名は要らないが、ASIO のコードを本体 exe に組み込むと本体の配布条件に GPLv3 が絡み、
    UnRAR (GPL と両立しないとされる) や Store 配布との整理が要る。別 exe に分ける案もあるが、設計が
    大きく変わる。推奨しない。
- **Q4 設定を変えたとき、再生中のメディア**:
  - A (推奨): 次に開くメディアから効く。再生中のものは今の出力のまま。
  - B: 確定した時点で再生中のメディアを今の位置から開き直す (開き直しの経路を作る)。
- **Q5 ASIO の表示**: Steinberg が求める表示文「ASIO is a registered trademark of Steinberg Media
  Technologies GmbH」(FAQ の文言。2.3.5 の契約書の文言は未確認) を、製品ページ・マニュアル・
  アプリ内 (環境設定の ASIO の段の下か、about / ライセンス表示) のどこに置くか。ロゴは使わない (推奨)。
- **Q6 曲間の無音の受け入れ**: Q2 の A で、曲送りのたびに機器を開き直す無音 (WASAPI 排他で数十 ms、
  ASIO はドライバ次第の見込み。未計測) を v6.4 では受け入れるか。気になったら C を後で足す。

## 13. 確認の計画

### 13.1 自動テスト (実装担当)

- 形式の選択 (候補の順と `IsFormatSupported` の結果の表から選ぶ純粋関数)。
- f32 → int16 / int24 / int32 の変換 (clamp・ディザの種固定で値を照合)。
- service の FIFO: `FakeBackend` で「旧 `Close` → 新 `Open`」の順、同じ機器の 2 本目の `Open` が §9 の
  表どおり、戻りの理由ごとの ticket の中身。
- ticket: デコーダが値を待ってから `swresample` を作る (handler-level)、5 秒超過で「音なし」に合流。
- §8.2 の不変条件: bridge のレート ≠ stream のレートで pump が段を通さない・1 回だけ知らせる。
- 出力喪失: 既存の音声レーン喪失と同じ終わり方になる (映像あり / 音声だけ)。
- D7: 同じレートのリセットで同じ source が付け直され、時計の PTS が戻らない。
- 設定: 環境設定で選ぶ → OK → 保存 → 次の `Open` の要求に載る、まで通し
  (メモリ「新設定は編集→OK→効果まで通しで」)。UI のスナップショット (新しい段)。
- 同じ viewer context の開き直し経路の列挙の結果 (§10) を、順序のテストで固定する。

### 13.2 実機 (サブ PC の担当へ依頼。エージェントはメイン PC で製品を起動しない)

- サブ PC (ASIO の機器 1 台) とサブ PC2 (ノート PC、WASAPI 排他) で、試験用の data-dir の
  portable ビルドを使う。
- シナリオ (案): 共有の既定 / 共有の機器指定 / 排他 (既定レート・44.1・96) / ASIO (ドライバの
  レート 2 種) のそれぞれで、動画・音声ファイル・動画→音声モードの再生、seek、一時停止、再生速度
  1.5x、mIV Sound 有効、曲送り (無音の長さを perf event で測る)、ほかのアプリ (ブラウザ等) が鳴って
  いるときに排他で開く、再生中に USB の機器を抜く、ASIO の設定画面でバッファの大きさを変える。
  出力の表示と perf event で結果を見る。
- メイン PC の ASIO 2 台の切り替えは、利用者が `build-dev.ps1` の版で確かめる (依頼する場合)。
- 音の質 (歪みが消えたか) は利用者の耳で確かめる項目として分ける。

## 14. ASIO SDK の規約 (2026-12-16 の Web 調査)

調査は HTML ページだけ。PDF・zip は取得していない。Steinberg の開発者ページ本体 (`/developers/` 等) は
JavaScript で描画され本文を読めなかったので、Steinberg 公式フォーラムの Steinberg 社員 (フォーラムの
`steinbergers` グループ、モデレーター) の投稿と、第三者が公開している SDK の写しの文書を主に使った。

- **二つの許諾**: 独自ライセンスと GPLv3 の二本立て。2025-10-15 の Steinberg のプレスリリース (PDF、未取得)
  を転載した記事: https://www.recordingmag.com/news/new-asio-open-source-license-paves-way-for-obs-partnership/
  — "a dual licensing model, which includes both proprietary and open-source licenses."
- **最新版**: ASIO SDK 2.3.5 (2026-12-10)。https://forums.steinberg.net/t/asio-2-3-5-sdk-released/1048398 —
  契約書と Usage Guidelines が更新されたとあるが、変更点は未確認。
- **独自ライセンスは配布前に契約を済ませる** (Steinberg 公式フォーラムの FAQ、2026-10-21):
  https://forums.steinberg.net/t/asio-sdk-proprietary-licensing-faq/1044024
  - "You should therefore complete the licensing process before distributing an ASIO-enabled build externally."
  - 無料の版も配布にあたる: "A free beta, demo, or trial distributed to the public is still a distributed product."
  - 社内の開発・試験は契約手続き中でもよい。
  - 署名した PDF を Steinberg の契約窓口 (FAQ に宛先あり) へ送り、Steinberg の署名入りが返送される。
    返事が遅いという利用者の書き込みがある (同スレッド、所要日数は不明)。
  - 無料: "The proprietary Steinberg ASIO SDK license is royalty-free."
  - 個人でよい: "You do not need to have a registered company."
  - 1 本の契約で複数の製品。小さな SDK 更新のたびの結び直しは通常不要。
  - 再生するアプリにも適用: "the proprietary ASIO licensing terms apply even if you are not developing an ASIO driver yourself."
  - 表示: "ASIO is a registered trademark of Steinberg Media Technologies GmbH" を製品サイト・文書・
    アプリの UI など該当するところに。ロゴは公式の素材と Usage Guidelines に従う (任意か必須かは未確認)。
  - 必須の認証は無い: "There is no standard mandatory paid ASIO product certification or approval process."
  - SDK の単体での再配布は不可: "the ASIO SDK itself must not be redistributed as a standalone SDK"
- **SDK 同梱のライセンス表示** (第三者の写し、2.3 系の古い版。2.3.5 の文面は未確認):
  https://github.com/jcelerier/asio-2/blob/master/LICENSE.txt — 独自ライセンスでの公開には Steinberg が
  署名した契約書が要る旨、または GPLv3。
- **GPLv3 の場合** (同じ写しの README に収録の FAQ): "Yes, if your product is released under GPLv3 License
  terms (including source code disclosure)." 商標の使用は任意。
- **SDK の取得**: `https://www.steinberg.net/asiosdk` はログインなしで zip
  (`ASIO-SDK_2.3.5_2026-12-10.zip`、大きさ不明) へ転送される (応答ヘッダで確認、zip は未取得)。
- **ビルド側** (`cpal` / `asio-sys`、Apache-2.0):
  - SDK の場所は環境変数 `CPAL_ASIO_DIR`。無ければ `%TEMP%\asio_sdk`、それも無ければ **build.rs が
    Steinberg から zip を自動で取得して展開する** (チェックサムなし、規約への同意の確認なし)。
    https://docs.rs/crate/asio-sys/0.2.6/source/build.rs 、
    https://raw.githubusercontent.com/RustAudio/cpal/v0.16.0/asio-sys/build.rs
  - bindgen に LLVM/Clang (`LIBCLANG_PATH`) が要る。mIV は FFmpeg のために既に必須。
  - 2.3.5 で SDK のフォルダ構成が変わった ("reorganizes") とあり、`asio-sys` の build.rs が通るかは未確認。
  - `asio-sys` の README: "Users must comply with Steinberg's licensing terms."
- **mIV のビルドでの扱い (設計)**:
  - `asio` は本体 crate の cargo feature `asio-output` (案) で有効にする。既定は無効 (開発機・Codex の
    sandbox・CI は SDK 無しで今までどおりビルドできる)。
  - **自動取得を起こさない**: `asio-output` を有効にするビルドでは、build script か release wrapper が
    `CPAL_ASIO_DIR` の設定と中身の存在を検査し、無ければ止める (`%TEMP%\asio_sdk` も使わせない)。
  - SDK はリポジトリに入れない。ビルド機の決まった場所 (例: `vendor/` の外の
    `C:\home\mimageviewer_vendor_backup\asio-sdk\<版>`) に利用者が置く。置き場所・バックアップの扱いは
    契約書の本文を読んでから決める (未確認事項)。
  - `scripts/build-release.ps1` / `build-dist.ps1` と `docs/native-dependencies.md` に手順を足す。
    リリースの配布物に `asio-output` を入れるのは、Q3 の契約が済んでから。
  - 第三者ライセンスの一覧 (about / ライセンス文書) に `cpal`・`asio-sys` と ASIO の表示を足す (Q5)。

**未確認で、利用者が読む必要があるもの** (zip の中の PDF。エージェントはダウンロードしない):
2.3.5 の `Steinberg ASIO Licensing Agreement.pdf` と `Steinberg ASIO Usage Guidelines.pdf` (写しでの名前)。
表示文の正確な文言、ロゴの扱い、ビルド機・バックアップに置く写しの扱い、64 bit の規定。
取得するなら統括経由で利用者の判断をもらう (取得元 `https://www.steinberg.net/asiosdk`、大きさ不明)。

## 15. 公開文書 (実装と同時に更新)

- マニュアル (`htdocs/mimageviewer/manual/` の動画・音声の設定の節): 出力方式・機器・レート・注意
  (排他中は他のアプリの音が出ない、Windows の音量が効かない、mIV の処理はそのまま通る)。
  版固有の説明・実装用語 (WASAPI の API 名など) は書かない (「WASAPI 排他」「ASIO」の名前は機能名として書く)。
- 製品ページ (`htdocs/mimageviewer/index.html`): 音のカードに 1 文 (150 字の上限を `check_site_cards.py` で確認)。
  ASIO の表示文 (Q5)。
- `privacy.html`: 通信は増えない (機器へ出すだけ)。端末内の保存データに設定が増えるだけで、項目を足す
  必要は無い見込み (実装時に確かめる)。
- 設計文書: `video-architecture.md` (`audio.rs` 節・Remote 節)、`async-architecture.md` (スレッド表の
  「音声出力 warm-up」「動画音声 RT 出力」を `audio-device` と backend ごとに書き直す)、
  `ui-responsiveness.md` §4、`architecture-overview.md` のモジュール表、`native-dependencies.md` (ASIO SDK)。
- UI 文言を変えたら `python scripts/check_ui_glyphs.py`。

## 16. 永続データ

- `Settings` のキー追加だけ (§6.1)。リリース済みの設定ストアだが、追加のキーは `serde(default)` で
  既定が今の挙動になるので、移行は要らない。既存のキーの意味は変えない。

## 17. 実装の段取り (案)

1. `cpal` を 0.18 系へ上げる (挙動の確認を含む)。`AudioDeviceService` と `SharedCpal` だけで今と同じ
   動作 (既定機器の共有) を再現し、ticket と `Close`/`Open` の FIFO に置き換える。§8.2 の不変条件と
   処理レートの snapshot。ここで E1・E2 が直る。
2. 段 1: 機器の選択 (設定・環境設定の画面・`Enumerate`・ID での選択・§9 の「見つからない」)。
3. 段 2: `WasapiExclusive` (形式・変換・event 駆動・戻り方・出力喪失)。
4. 段 3: `AsioCpal` (feature・ビルドの検査・ドライバの時期・設定画面・リセット)。
5. 文書・perf・ui-responsiveness・公開文書。

区切りごとにコミットし、1〜2 の後と 3〜4 の後で独立実装レビューを受ける (区切り方は統括と相談)。

## 18. 経緯

- 2026-12-16: 利用者に届いた要望から起票 (§1.1114)。同日、mIV の処理は通す・2 ch 専用・段 1〜3 を v6.4 で
  そろえる、を利用者が決定。同日、本設計書の初版 (設計担当)。
