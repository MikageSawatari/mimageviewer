# 音声の出力先を選ぶ・WASAPI 排他・ASIO (§1.1114)

作成: 2026-12-16。状態: **設計 ACCEPT (r5、2026-12-16、独立設計レビュー GPT-6.3 Astra / high。r1・r2・r4 は REVISE、r3・r5 は ACCEPT。r5 の P2 3 件・P3 6 件は r5.1 で反映)**。Q8 は利用者の案 (レートの設定は再起動で反映)。実装は統括の指示を待つ (v6.3 の公開まで master へ入れない)。
対象版: v6.4 は段 1・段 2 (機器の選択・WASAPI の共有と排他)。段 3 (ASIO) は Steinberg の署名入りの契約書が戻ってから後の版で出す
(利用者の決定、2026-12-16。初めは段 1〜3 をそろえる決定だったが、同日、返送の日数が読めないため改めた。§18)。
バックログ: [next-release-backlog.md §1.1114](next-release-backlog.md)。
担当: 設計・検収 = ClaudeCode Opus 5.5 / high、実装 = Codex GPT-6.1 Sol / high、
独立レビュー = GPT-6.3 Astra / high (実装の 1 回目には agy の第 3 の意見も付ける)。
観測の出どころ: この文書のコードの記述は 2026-12-16 のコード読み (worktree `feat-audio-output-1114`、
master `b2437faf9` 相当) と、独立設計レビュー r1 (GPT-6.3 Astra / high、cpal 0.18.2 の公開ソースも確認) の指摘。
**実機では何も動かしていない**。ASIO SDK の規約は §15 の Web 調査 (HTML ページのみ)。

## 1. 要望と利用者の決定

- 要望 (利用者に届いたもの、2026-12-16): 動画も再生できるようになったので、出力先として ASIO か
  WASAPI の排他モードに対応してほしい。
- 利用者の決定 (2026-12-16、backlog §1.1114):
  1. 目的は **Windows のミキサー (共有モードのオーディオエンジン) の変換・音量の抑え込み・効果で
     意図せず歪むのを避けること**。mIV の処理 (音量・音量の正規化・安全リミッタ・mIV Sound
     (ユーザー VST3 と音響調整 EffeTune)・再生速度) は、排他・ASIO でもそのまま通す。
  2. **2 ch 専用のまま**。2 ch を超える出力は扱わない。
  3. 段 1 (出力機器の選択)・段 2 (WASAPI 排他) を **v6.4** で出す。段 3 (ASIO) は、Steinberg の署名入りの契約書が戻り次第、
     後の版で出す (2026-12-16 に改めた。利用者の言葉: 「はい。ではv6.4はASIOなしで、ASIOは返答があり次第対応としたいとおもいます。」)。ASIO の実装は SDK を使ってブランチで
     進めてよい (手続きの間の開発と試験は FAQ で許されている) が、`asio-output` を有効にした版は返送まで外へ配布しない。
- §13 の質問への回答 (2026-12-16、統括経由): Q3 は Steinberg の独自ライセンス。Q1・Q2・Q4〜Q7・Q9 は推奨どおり。
  **Q8 は、出力のレートを mIV の起動のときに 1 つに決め、終了するまで出力も mIV Sound もそのレートで動かす**。設定を変えたら
  「mIV を再起動すると反映されます」と出す。mIV Sound を通さない状態も、実行中の作り直しも作らない (§8)。利用者の言葉:
  「mIV側のサンプルレートの切り替えは頻繁にやるものではありませんので、ｍIVで変更した場合、ｍIV再起動したら反映されます、
  というかたちにして、次の曲からかえるのをやめるとシンプルにできるでしょうか？」
  (その前の回答「ｍIVを通さないことで大幅に音量が変わる可能性もあり、ユーザが驚く結果になるリスクがあるので避けたいです」
  により、r3 の「通さない」案は採らない。経緯は §18。)
- 確認に使える機器 (利用者の申告): メイン PC に ASIO の機器 2 台、サブ PC に 1 台。
  WASAPI 排他は ASIO の無い機器でも試せる。

## 2. 今の作り (コード読み)

### 2.1 出力

- 出力は `src/video/audio.rs` の `start()` の 1 か所 (`src/video/mod.rs` 12337 行から呼ぶ)。動画・音楽・
  動画→音声モード・Remote の headless player がすべてここを通る。`cpal::default_host().default_output_device()`
  を開き、`default_output_config()` のレートで **2 ch f32 / `BufferSize::Default`** の共有モード stream を作る
  (`cpal` 0.16 の WASAPI は `AUDCLNT_SHAREMODE_SHARED` 固定)。**音声トラックの無い動画でも開く**。
- `start()` は `VideoPlayer::open` から **UI スレッドで同期的に** 呼ばれ、失敗はその場でわかる
  (`clock.mark_audio_inactive()`、`self.audio = None`)。`self.audio.is_some()` は「出力の初期化が成功した」の
  意味で、`InfoReceived` の `has_audio_effective` (`src/video/mod.rs` 15268 行付近)、音声トラック選択の取得
  (15235 行付近)、DSP の取得、EOF の判定などが使う。
- `cpal::Stream` は `!Send`。`AudioOutput` が保持し、`Drop` で pump の cancel → DSP 所有の終了
  (`end_local_pump`) → shutdown 通知 → stream の pause・drop (同期。cpal 0.16 の WASAPI は drop で出力スレッドを
  join する) → pump の join (別スレッドへ逃がす) の順に止める。`AudioOutput` は `clear_buffer()`・DSP の
  handoff (`request_dsp_handoff` など) も提供する。
- 起動時に `warm_up_default_output_device()` (`src/lib.rs` 1807 行) が別スレッドで既定機器へ無音 stream を
  150 ms 開く (cold boot で最初の stream 作成が 1 秒を超えることがある、というコメント)。
- 機器のエラーは error callback で数えるだけで、pump がログへ出す (`audio.rs` 3311 行付近)。再生側の状態は
  変えない。
- callback (`fill_output`) は `AudioBuffer` の `Mutex` を取る (`audio.rs` 3606 行付近)。atomics だけではない。
- 同じ viewer context の中では、新しい player を作る前に他の player を外す (`src/app.rs` 88627・88782 行付近、
  native の fast-swap `src/app/native_video.rs` 16337 行付近・遅延 swap 3622 行付近)。同じ項目の連続再生・
  ループは player を再利用して seek する。**r1 のレビューで、同じ context の旧 player が生きたまま新 player を
  作る通常経路は見つからなかった** (経路表は r1 の記録 §19)。別の viewer context (別ウィンドウ) の player と
  Remote の headless player は同時に生き得る。

### 2.2 出力レートの producer と consumer

**producer** (どちらも呼ぶたびに既定機器へ問い合わせる。互いに独立):

| 場所 | 内容 |
| --- | --- |
| `audio::default_output_sample_rate()` (`audio.rs` 1446) | 既定機器の既定形式のレート。機器が無ければ `None` (呼び出し側が 48 kHz) |
| `audio::start()` 内 | 既定機器を開き直し、その時点の既定形式のレートで stream を作る |

**consumer**:

| 場所 | スレッド | 使い道 |
| --- | --- | --- |
| `src/video/mod.rs` 12298 行 `VideoPlayer::open` | UI | デコーダの `target_audio_sample_rate`。最初の実使用は `decoder.rs` 2885 行 (`video-demux` スレッドの初回 audio setup)、保存トラックからの戻り 2893、トラック切替 3563〜3566、`swresample` の `out_rate` 7910 |
| `audio::start()` | UI | `AudioBuffer.sample_rate` / `samples_per_sec`、callback の周期計算、stream のレート |
| `run_pump` の初期化 (`audio.rs` 1851〜1860 付近) | pump | 2 つの limiter、time stretch、正規化の gain ramp、EOS tail (1248〜1300)、PDC (2428〜2432・2525〜2526) |
| `src/app.rs` 7256 行 `run_vst3_startup_load` | worker | 起動時のユーザー VST3 の `add_plugin(sample_rate)` |
| `src/ui_dialogs/vst3_actions.rs` 293 行 | worker | ユーザー VST3 の chain rebuild の `add_plugin(sample_rate)` |
| `src/effetune/mod.rs` 1954 行 `load_worker` | worker | EffeTune (音響調整) の `add_plugin(sample_rate)` |
| `DspBridge.sample_rate` (`src/video/dsp/mod.rs` 1525 行で `add_plugin` 時に保存) | 各所 | PDC latency の秒換算 (`dsp/mod.rs` 1074・3208)、UI 表示 (`preferences.rs` 3869、`vst3_manager.rs` 287、`app/native_video.rs` 10041)、`app/agent_sound_chain.rs` 25、`effetune/sound_service.rs` 223、Remote の `clockless_transcode.rs` (`processing_sample_rate` 637〜655、trait 経由 295・349、`mark_rate_mismatch`) |
| `warm_up_default_output_device()` | worker | 既定機器の既定形式 |

対象外の別 exe: `crates/musicvideo-editor`、`crates/vst3-host-tester`、`tools/music_lab` はそれぞれ自前で `cpal` を使う。
今回は触らない。

### 2.3 今のコードにある、この作業に関わる既存の問題 (コード読み)

- **E1: レートの食い違いの窓**。`default_output_sample_rate()` (デコーダのレート) と `start()` (stream のレート) が
  別々に既定機器へ問い合わせる。その間に既定機器や既定形式が変わると食い違う。
- **E2: mIV Sound のレートが固定・不一致の検査が無い**。ユーザー VST3 と EffeTune は読み込み時の既定機器のレートで
  初期化され、あとで既定機器のレートが変わっても作り直さない。ローカルの pump はレートを比べない
  (Remote の `clockless_transcode.rs` は比べる)。
  今、Windows の既定の機器のレートが変わった (例: 48 kHz → 44.1 kHz) ときに起きること (コード読み。実機では未確認):
  - 次に開くメディアの stream とデコーダは新しいレートになる (`default_output_sample_rate()` と `start()` が開く時点で問い合わせる)。
  - ユーザー VST3 は読み込んだときのレートのまま。環境設定で VST3 の構成を変える (chain rebuild、`vst3_actions.rs` 292 行) と、
    その時点の既定のレートで読み込み直す。
  - EffeTune は、起動後に初めて読み込んだときのレートのまま (`effetune/mod.rs` 1954 行)。実行中に読み込み直す経路は無く、
    mIV の再起動まで変わらない。
  - ローカルの pump はレートを比べずに通すので、**違うレートの前提で処理した音が鳴る** (時間・周波数に依る効果が比の分だけずれる。
    48 → 44.1 kHz なら約 8.8 %)。知らせない。
  - Remote の配信はレートを比べ、違う段を外して状態に出す (`clockless_transcode.rs` 1534〜1558 行)。
- **E3: 機器が消えても再生側は気づかない**。

E1 は §5.3・§8.1 (レートが起動時の R に決まり、問い合わせの食い違いが無くなる)、E2 は §8.5、E3 は §9.3 で扱う。

## 3. 目標と範囲

- 段 1: 環境設定で **出力方式** と **出力機器** を選べる。方式は「Windows の共有 (今と同じ)」「WASAPI 排他」「ASIO」。
  共有の機器は「Windows の既定」または特定の機器。
- 段 2: WASAPI 排他。Windows のオーディオエンジンを通さず、mIV が作った 2 ch の音を機器の形式へ mIV が変換して直接送る。
- 段 3: ASIO。`asio-sys` (patch 版) を直接使う自前の backend (§7.4)。ドライバの出力 1/2。
- 3 方式とも、mIV の処理の順序・内容は今と同じ (`run_pump` → `processed` → `fill_output`)。**方式が変えるのは
  `fill_output` が書いた f32 2 ch をどこへどう渡すかだけ**。
- 既定は「Windows の共有 / Windows の既定」。設定を変えない利用者の音の経路は今と同じ (出力を開く場所・時期の
  構造の変更 §5 は挙動を変えない変更として扱い、その差は §5.6 に書く)。

対象外 (理由):

- 2 ch を超える出力、ASIO の出力チャンネルの組の選択 (利用者の決定で 2 ch 専用、出力 1/2 固定)。
- 元の音のレートへ曲ごとに追従する出力 (§13 Q1。利用者の回答で出さない)。
- Windows の機器の抜き差し・既定の変更の通知 (`IMMNotificationClient`) による自動切替 (D4)。
- ASIO ドライバの設定画面を mIV から開くボタン (§13 Q7。利用者の回答で出さない)。
- 実行中のレートの切り替え (利用者の決定で、レートの設定は mIV の再起動で反映。§8)。
- MV エディタ・VST3 host tester・music_lab (別 exe)。Remote の配信音声 (時計なし worker。出力機器を使わない)。

## 4. 状態の組み合わせを減らす検討 (CLAUDE.md「設計の簡素化」)

| # | 検討した手 | 採否 | 理由 |
| --- | --- | --- | --- |
| D1 | **出力機器の所有者を 1 つにする** (プロセスに 1 本の `audio-device` スレッド) | 採る | 物理 stream の解放と次の取得の順序が FIFO で決まる (排他・ASIO は同時に 1 本)。ASIO ドライバ (COM) を常に同じスレッドから呼べる。機器ごとの資源 (排他の `IAudioClient`・ASIO のドライバ) を 1 つのスレッドに閉じ込められる (`cpal` 0.16 の stream は `!Send` だったが、0.18.2 の WASAPI の stream は `Send + Sync` (`src/host/wasapi/stream.rs` 229・239 行)。理由は所有と順序の側にある)。UI スレッドで機器を開かない (§11)。**ただし消音は FIFO に頼らない** (D11) |
| D2 | **出力レートは設定で決める固定レート** (曲ごとにレートを追従しない) | 決定 (Q1) | mIV Sound を 1 つのレートで動かし続けられる。違うレートの音源は mIV の `swresample` が変換する (Windows のミキサーではない)。stream そのものは今と同じくメディアごとに開く |
| D3 | **出力方式と機器の変更は、次に開くメディアから効く。サンプルレートの設定は次の起動で効く** (再起動までは、変えた後の方式・機器でも今の動作レート R を使う。r5 P2-1) | 決定 (Q4・Q8) | 再生中の stream を別の方式へ移す処理を作らない。`Open` に載せるのは方式と機器だけで、レートは service が持つ R だけから決まる (§8.1) |
| D4 | 機器の解決は **開くときにだけ** 行う (通知を購読しない)。共有の「既定」も開く時点の既定 endpoint を解決し、**その ID の機器として開く** | 採る | 監視の状態を持たない。cpal 0.18 系の「既定機器」stream は既定の変更で `StreamInvalidated` 等を出す (r1 で確認) ので、ID 指定で開いてそれを避ける |
| D5 | 機器を握るのは **プレイヤーが生きている間と、閉じた後の 3 秒** (一時停止中・タイル表示・別窓でも握る)。3 秒以内に同じ機器・同じ方式で次を開けば使い回す | 決定 (Q2)、2026-12-30 に利用者が「3 秒で進める」と改めた (§1.1408、[audio-standby-1408-plan.md](audio-standby-1408-plan.md)) | 一時停止で放すと、再開時の開き直し・他アプリに取られていた場合の組み合わせが増える |
| D6 | **再生中の出力の喪失は、そのメディアの音声レーンを終わらせる** (途中で別の機器へ移さない) | 採る | 機器が消える・他アプリに奪われる・ドライバがレートを変えるは、まれか利用者の明示の操作。終わり方は既存の音声レーン喪失へ合流させ、新しい再生状態を足さない (§9.3) |
| D7 | ASIO のリセット要求 (機器付属の設定アプリでバッファの大きさを変えた等) は、**同じレートなら物理 stream を作り直して同じ source を付け直す** | 採る (例外) | 機器の設定アプリの操作は通常の操作なので、D6 の割り切りにしない。source は stream から独立しているので付け直しで済む。レートが変わった場合だけ D6 |
| D8 | 共有モードも自前の WASAPI 実装へ置き換える | 採らない | 今いちばん使われる `cpal` の共有の経路を作り直す危険の方が大きい |
| D9 | 一時停止中だけ放す | 採らない | 状態が増える。「曲間だけ数秒握り続ける」は、2026-12-30 に D5 の形で採ることにした (止めて開き直すと前の音が鳴るため、§1.1408) |
| D10 | **出力のレートは mIV の起動のときに 1 つに決め (動作レート R)、終了するまで、すべての出力の stream と mIV Sound をそのレートで動かす**。レートの設定の変更は再起動で反映 (r5) | 決定 (Q8) | stream のレートと mIV Sound のレートが常に同じになり、mIV Sound を通さない状態も実行中の作り直しも生じない。r4 の作り直し (取得の中で作り直す) は独立レビューで P1 6 件 (取得の取り消し・曲送りの時間切れ・EffeTune の保存・Remote の世代・終了・直列化) が出て重すぎた。案 C (mIV Sound の後で mIV が変換) も採らない。R と違う機器は Windows (共有) かドライバの拒否 (ASIO) の側で扱う (§8.4〜§8.6) |
| D11 | **消音は player 側の即時失効で行う** (FIFO の処理を待たない) | 採る | `audio-device` スレッドが別の要求を処理中でも、旧 player の破棄の直後から旧 source の音・時計の更新を止める (r1 P1-1) |
| D12 | **出力は demux が音声トラックを見つけたときだけ求める** | 採る | 音声の無い動画で排他の機器を握らない (r1 P2-4)。要求を出すのも ticket を待つのも demux スレッド (UI ではない) |
| D13 | **選んだ出力が使えないとき、別の機器へは自動で出さない** | 決定 (Q6) | ヘッドホンのつもりがスピーカーから鳴る事故を避ける。戻すのは「同じ endpoint の共有」(排他を使えなかったとき) だけ。それ以外は音なし + 通知 (映像は続く) |

## 5. 構造

### 5.1 出力の所有者: `AudioDeviceService` (`audio-device` スレッド)

- 新しいモジュール `src/video/audio_device/` (案)。プロセスに 1 本の `audio-device` スレッドと、そこへ要求を送る
  `AudioDeviceService` (`Arc`)。テストでは backend を差し替える。
- 起動の順 (r2 P2-2): 保存設定と起動時の override を確定 → service を作る → `ResolveRunningRate` を送る (§8.1) →
  共有のときだけ warm-up (§11)。今の warm-up は `src/lib.rs` 1807 行で設定の読み込みより前なので、設定確定の後へ移す。
  warm-up は、起動時に解決した対象の endpoint (既定なら既定 endpoint、機器を指定していればその機器) を 2 ch・R で開く (r5 P3-2: 今の
  関数は Windows の既定の機器を `supported.config()` のまま開くので、機器を指定したときに別の機器を温めてしまう)。150 ms の待ちは
  service の FIFO に入れない (今と同じく別スレッド)。
- スレッドが所有するもの: `cpal` の host と device、開いている物理 stream (`cpal` の共有 / 自前の排他 / 自前の ASIO)、
  読み込んだ ASIO ドライバ、各 endpoint・ドライバを mIV のどの要求が使っているかの台帳 (§10)。
- 要求は 1 本の FIFO (`crossbeam_channel`)。機器を開く・形式を調べる・ドライバを初期化する処理は遅くなり得る
  (ドライバ次第)。**利用者の操作の間ずっと戻らない処理 (ASIO の設定画面) は置かない** (§7.4)。待ち行列の先頭に
  達した時点で、すでに `Closed` の要求の `Open` は実行しない。
  - `Open { request: Arc<AudioOutputRequest>, consumer, settings }` / `Release { request_id }`
  - `Enumerate { reply }` (環境設定の機器一覧)
  - `ResolveRunningRate { settings }` (起動時に 1 回、動作レート R を決める、§8.1)
- 機器の所有と player 固有の再生処理の所有を分ける:
  - service = 物理 stream の作成・破棄・形式の決定・機器の衝突の調停・物理的なエラーの受け取り。
  - player 側 (`AudioOutput`) = pump、`AudioBuffer`、DSP handoff、`clear_buffer`、時計の更新、即時失効 (§5.4)。
    今の `AudioOutput` の公開操作はここに残す。
- 複数の viewer context の player は同じ service を共有する。service は出力機器という 1 つのプロセス資源の所有者で、
  各 player の items・cache・texture には触らない。service が player へ伝えるのは、その player の `AudioOutputRequest`
  の状態の遷移 (初回の確定・物理的な喪失) だけで、要求ごとの UI の起床口を通す (別の player・閉じた画面へ誤配しない)。

### 5.2 backend

```text
trait OutputBackend {
    /// 候補形式を決め、その形式専用の render 関数で物理 stream を開いて開始する。
    fn open(&mut self, req: &ResolvedOpen, make_render: &dyn Fn(OpenedFormat) -> RenderFn)
        -> Result<OpenedStream, OpenError>;
}
// RenderFn: FnMut(&mut [f32]) — 2 ch interleaved f32 を書く。中身は今の fill_output に §5.4 の失効の境界を足したもの。
```

- `SharedCpal`: `cpal` の WASAPI 共有。開く時点で endpoint を解決し、ID 指定で開く (D4)。
- `WasapiExclusive`: 自前 (§7.2)。
- `AsioDirect`: `asio-sys` を直接使う自前の ASIO (§7.4)。`asio-output` feature が無いビルドでは存在しない。
  `cpal` の `asio` feature は使わない。
- 音声の処理 (`fill_output` の中身) は 3 方式で同じ。機器の形式への変換は backend の内側の最後の段。
- テストでは `FakeBackend` (開いた順・閉じた順・失敗・遅延・喪失の注入を記録する)。

### 5.3 出力の決まり方: `AudioOutputRequest` (状態は 1 つの所有者に置く)

今は UI スレッドがレートを先に問い合わせてデコーダへ渡し、別に stream を開く (E1)。新しい形では、1 メディアの
出力要求を `AudioOutputRequest` (`Arc`、`Mutex + Condvar`) 1 つが所有し、状態を次の 1 つの enum で持つ:

```text
NotRequested ─→ Pending ─→ Ready ─→ Lost ─→ Closed
     │             │         │                ↑
     │             └→ NoAudio ────────────────┤
     └──────────────────────────────────────→ ┘   (どの状態からも Closed へ。Closed は終端)

Ready(ReadyOutput)   : 開いた。レート・形式・backend・機器名・source (AudioBuffer)・物理 stream の世代
NoAudio(reason)      : 初回の結果が「音なし」(トラック無し・開けない・超過・ビルド非対応)
Lost(reason)         : Ready の後で音声を出せなくなった (setup 不成立・出力の喪失・音声レーンの終了)。再取得しない
Closed               : player が閉じた
```

- **一度だけ決まるのは初回の結果** (`Ready` か `NoAudio`)。成功・超過・取消のどれが先でも、最初の遷移だけが残る。
  遅れて開けた stream (超過・`Closed` の後に成功した Open) は、service がその場で解放し、音を出さない・機器を保持しない。
- `Ready → Lost` と `* → Closed` の遷移では、source を失効させ (§5.4)、service へ `Release` を送って物理 stream を放す。
  `Lost` からは戻らない (同じメディアで出し直さない。D6)。別のメディアを開くときは新しい要求を作る。
- **音声を出せる** の判定は `Ready` かつ音声レーンが生きていること。`self.audio.is_some()` を使う箇所 (`InfoReceived` の
  `has_audio_effective`、音声トラック選択の取得、DSP の取得、EOF の判定ほか) を実装担当が全部挙げ、この判定へ置き換える。
- 手順:
  1. `VideoPlayer::open` (UI) は要求を作り (`NotRequested`)、デコーダと player に渡す。**待たない。機器へ問い合わせない**。
     pump スレッドは起動してよいが、`Ready` まで何も初期化しない。
  2. demux (`video-demux` スレッド) が初回の audio setup の前 (`decoder.rs` 2885 行より前) で、音声トラックがあれば要求を
     `Pending` にしてから `Open` を送る (すでに `Closed` なら送らない)。確定を待つ (上限 5 秒)。トラックが無ければ
     `NoAudio(NoTrack)` (D12)。
  3. service は §9.1 の順に形式を決める。**候補形式ごとに、その形式専用の `AudioBuffer` と render を作り**、物理 stream を
     開いて開始できたら `Ready` (fallback でも R で開く。前の候補の buffer は使わない)。
  4. demux は `Ready` のレートで audio setup (`swresample`) を作る。**setup が成り立たない** (保存トラックから既定トラックへの
     戻りも失敗) ときは、今と同じく映像は続け、要求を `Lost(SetupFailed)` にする (物理 stream を放す。DSP を取得しない)。
  5. pump は `Ready` の buffer・レートで limiter・stretch・gain ramp・EOS tail を初期化してから最初の `AudioFrame` を受ける。
  6. `NoAudio` でトラックがある (出力を開けない) 場合も、demux は今と同じく audio setup をして `VideoInfo` の `has_audio`・
     `opened_audio_stream_index`・トラック一覧を作る (レートは動作レート R、§8.1)。そのうえで音声レーンを閉じる
     (再生側の `has_audio_effective` は false)。今も出力の失敗とデコーダの audio setup は独立していて、Remote の
     `remote_stream_start_inputs()` はこの metadata に依る (r2 P2-3)。実装担当はこの経路で Remote の開始条件が今と同じに
     なることを確かめる。
  7. 再生側は `NoAudio`・`Lost` を、今の `start()` 失敗・音声レーン喪失と同じ扱いへ合流させる (§9.3)。
  8. **再生できる条件を consumer で分ける** (r3 P2-1): Presentation は今のとおり「映像も実効の音声も無ければ失敗」。
     RemoteHeadless は、配信に必要な audio setup と metadata が成り立っていれば、ローカルの出力だけの失敗 (`NoAudio`、および
     `Ready` の直後の `Lost(DeviceLost)` など出力の喪失。r5 P2-2: `play()` の後の非同期の開始失敗が metadata の採用より先に来る
     順がある。`decoder.rs` 1679〜1705 行付近は映像が無ければレーン喪失を terminal failure にし、`video/mod.rs` 12538〜12583・
     15208〜15214 行付近は terminal failure を metadata より先に処理し、`remote_ipc/ui.rs` 1828〜1840 行付近は `player.error()` を
     配信の開始条件より先に見る) では初期化エラーにも terminal failure にもしない。§9.3 の失敗の型で、出力の失敗とデコーダの失敗を
     分ける。デコーダ自身の失敗は今のまま。ローカルの出力の失敗だけでは
     初期化エラーにしない (今の `video/mod.rs` 15274〜15287 行付近は、両方 false なら `self.info` の格納 (15343 行付近) より前に
     終了するので、音声だけのファイルを Remote で開くと `remote_stream_start_inputs()` に届かない)。audio setup そのものが
     成り立たない場合の失敗は今のまま。段 2 以降は「ローカルが既定 endpoint を排他で持っている間に Remote で音楽を開く」で
     通常の操作として起きる。
- **metadata と readiness の順序** (r2 P1-3): demux は出力の確定を待ってから `VideoInfo` を送る。ただし `InfoReceived` は UI の
  `VideoPlayer::tick()` が作り、EngineActor が `FirstFrameReady` などを先に処理し得る (`video/mod.rs` 15204〜15347 行付近、
  `engine/actor.rs` 749〜790・909〜945 行付近)。そこで **EngineActor は、metadata の採用で readiness の要件が決まった・変わった
  とき、現在の epoch で保持済みの readiness (first frame・buffer ready) を評価し直す**。このとき latch を消さない
  (r3 P3-4: `engine/actor.rs` 523〜530 行付近の `transition_to_buffering()` は同じ epoch でも `buffer_ready` と `audio_anchor` を消す
  ので、初回の metadata の採用と seek の後の buffering を区別する。432〜439 行付近の表示モード変更時の再評価が参考になる)。`InfoReceived(has_audio=false)` より
  先に `FirstFrameReady` が来た動画が Buffering に残らないようにする。pre-info seek・保存 resume・古い epoch の破棄・terminal
  failure の先行処理は今のまま。これは今のコードにもある順序の穴で、初期出力の失敗を通常の戻り方にする以上、ここで直す。
- 音声トラックの切替は同じ stream・同じレートを使う (今と同じ)。

### 5.4 即時失効と物理的な解放 (D11)

- 失効の経路は 1 つ。`AudioOutput::drop`、player の shutdown・fast-swap・初期化失敗、`Lost` への遷移が同じ関数を呼ぶ:
  1. 要求を `Closed` (または `Lost`) にする。
  2. **`AudioBuffer` の lock の中で** 失効の印を立てる (今の `clear_buffer` と同じく UI スレッドが短く lock を取る)。
  3. pump の cancel、DSP 所有の終了 (`end_local_pump`)、待機中の DSP handoff の終了、shutdown 通知 (今と同じ)。
  4. service へ `Release` を送る (待たない)。
- **失効の境界** (r2 P1-2・r3 P2-2): render は `AudioBuffer` の lock を取った直後に印を見て、立っていれば無音を書き、サンプルを
  取り出さず、時計・診断を更新せず返る。**サンプルの取り出しから時計の更新 (`set_audio_pts()` / `set_audio_pts_jump()`) までを
  lock の中で終える** (今の `audio.rs` 3796〜3813 行付近は lock を放してから時計を書くので、ここを変える)。だから失効の後に始まった
  取り出しは無く、失効の後に旧 callback が時計を書き戻すことも無い。`Lost` では同じ player が映像を続けて時計を使う (レーン喪失は
  Wall anchor を書く、`decoder.rs` 1694〜1697 行付近) ので、「旧時計は誰も読まない」には頼らない。失効の瞬間に機器へ渡し終えた
  分 (共有は機器のバッファ分。排他は §7.2 の実バッファ時間 (多くの機器で 40 ms 程度) と、render を終えて機器のバッファへまだ
  書いていない 1 回分) が鳴り得るのは割り切る (一時停止・シーク・曲送りの直後に、前の音が最大でその分だけ鳴る。2026-12-17、§7.2.1)。UI から callback の終わりを待つ仕組みは作らない。
- service は、終わった要求の物理 stream を**無音のまま 3 秒待機させてから**止めて破棄し、その間に同じ機器・同じ方式の `Open` が来れば使い回す
  (§1.1408、[audio-standby-1408-plan.md](audio-standby-1408-plan.md))。`Release` は整理を起こす合図だけ。機器の喪失と service の停止では待機しない。同じ機器を別の方式で開くときは、
  閉じてから 1.1 秒たつまで待ち、先に破棄してから開く。
- D7 の付け直しは、要求が `Ready` のときだけ行う。物理 stream には世代を持たせ、旧世代の遅延した通知 (エラー・リセット) が
  新しい世代を止めないようにする。

### 5.5 時計

- 時計 (`AvClock`) の進め方は変えない。どの backend も `fill_output` の「実消費サンプル数だけ PTS を進める」を通る。
  排他は空いている分を書き足すので、1 回に書く量は起きるたびに変わる (§7.2.1)。ASIO は callback の周期が機器の周期になる。
- 出力側の遅延 (機器のバッファ) は今も時計に入れていない。排他・ASIO でも扱いは同じ。映像とのずれが実機で
  気になれば別項目にする (§14 の確認で見る)。

### 5.6 既定の利用者 (共有・既定) にとっての差

- 機器を開く場所が UI スレッドから `audio-device` スレッドへ、時期が `VideoPlayer::open` から demux の初回 audio setup
  の前へ移る。音声の無い動画は stream を開かなくなる (今は開く。無音の stream なので音は変わらない)。
- 既定機器の解決が「開く時点の既定 endpoint」になる (今も開く時点の既定)。再生中に Windows の既定を変えたときの
  挙動は、今の `cpal` 0.16 (旧機器で鳴り続けるか、機器が消えれば止まる) と同じ向きに保つ (ID 指定で開くので追従しない)。
- 機器が消えたときに、映像を壁時計で続ける・音声だけのメディアは止めて知らせる (今は気づかない、E3)。
- 起動のときの R は、設定を変えない利用者では今の最初の stream と同じレート (起動時の既定の機器の既定形式)。違いが出るのは、
  **起動時に決めた R と、メディアを開く時点の機器のミックス形式のレートが違うとき** (r5 P3-1): 実行中に Windows の既定の機器や
  そのレートを変えた、起動時に機器が無く R が 48 kHz に決まった後で 44.1 kHz の USB DAC・Bluetooth 機器をつないだ、など。今は mIV が新しい機器のレートへ変換し (mIV Sound は違うレートの前提で
  処理したまま、E2)、新しい形では R のまま開いて Windows が変換する (§8.4。mIV Sound は正しいレートで処理する)。再起動すれば R が
  新しい機器のレートになり、Windows の変換は無くなる。
- `cpal` 0.16 は出力の形式を `IsFormatSupported` で先に確かめていたが、0.18.2 は自動変換を付けて `Initialize` するので、今は開けなかった
  形式・チャンネル構成の機器で開ける場合がある (r5 P3-1)。

## 6. 機器の選択と設定 (段 1)

### 6.1 設定

`Settings` に追加 (どれも `#[serde(default)]`。既定は今と同じ挙動):

| キー (案) | 型 | 既定 | 意味 |
| --- | --- | --- | --- |
| `audio_output_mode` | enum `Shared` / `WasapiExclusive` / `Asio` | `Shared` | 出力方式 |
| `audio_output_device_id` | `Option<String>` | `None` | 共有・排他: WASAPI の endpoint ID (`None` = 開く時点の Windows の既定)。ASIO: ドライバ名 |
| `audio_output_device_label` | `String` | `""` | 表示用の最後に見えた名前 (機器が見つからないときの表示) |
| `audio_output_sample_rate` | `Option<u32>` | `None` | 排他のレート (`None` = 機器の既定形式)。ASIO では必須 (§7.4)。**起動のときに動作レート R を決めるのに使い、変更は再起動で反映** (§8.1) |

- 保存は既存の環境設定の OK → `Settings` 保存経路。
- `src/settings_transfer.rs` の全フィールドの分類と件数のテストに追加する。**機器 ID・表示名・方式・レートは PC 固有
  なので、設定の持ち出しの対象外** (推奨。持ち出した先の PC では機器が違う)。
- ASIO の無いビルド (`asio-output` feature 無効) で `Asio` が保存されていたら、開くときは「音なし + 通知
  (このビルドは ASIO に対応していません)」(D13。設定は書き換えない)。環境設定では ASIO の選択肢を出さず、
  保存値がそれなら「Windows の共有」を選択中として表示し、OK で上書きするのは利用者が触ったときだけ。

### 6.2 機器の ID と `cpal` の版

- 共有・排他の機器は WASAPI の endpoint ID で覚える (名前は重複し得る)。ASIO はドライバ名。
- **段 1 の最初に、`cpal` を 0.18 系 (2026-12-16 時点の最新 0.18.2) へ上げる**。共有の自動変換の修正 (§8.4) が入った
  0.18.2 以上を `Cargo.toml` で明示する (r5 の 4.1)。**ワークスペースの 4 つの crate (本体・MV エディタ `crates/musicvideo-editor`・
  VST3 host tester `crates/vst3-host-tester`・`tools/music_lab`) を全部同じ版にする** (2026-12-16、統括の了承。0.16 と 0.18.2 は
  `alsa`・`alsa-sys` の版が違い、`alsa-sys` の `links = "alsa"` がぶつかるので、1 つのワークスペースに並べられない。§18)。
  3 つの変更は API を合わせるだけにとどめる。MV エディタは今の挙動 (Windows の既定の機器を変えても前の機器で鳴り続ける) を保つため、
  開く時点の既定の機器を ID で開く (本体の D4 と同じ。音の経路は共有・既定のまま)。API を合わせる以上の変更が要ると分かったら
  止めて統括へ知らせる。0.17 で `DeviceTrait::id` / `HostTrait::device_by_id` が入り、ASIO の
  `kAsioResetRequest` の処理、`kAsioBufferSizeChange` への追従、レート変更時の `StreamInvalidated` が入っている
  (cpal の CHANGELOG と r1 のソース確認)。
- 上げるときの移行 (r1 P2-1。実装担当がコードで確かめる): `build_*_stream` は自動で始まらない (`play()` を明示)、
  `StreamConfig` は値渡し、`SampleRate` の型、機器名の取り方、エラーの分類 (`ErrorKind`)。**共有の `play()` は
  内部コマンドの送信なので、成功の後で非同期の開始失敗が error callback に来る** → §9.3 の出力喪失として扱う。
  既定機器の stream は使わない (D4)。
- ASIO は `cpal` を通さない (§7.4)。`cpal` 0.18 系が依存する `asio-sys` 0.4.0 を元に patch 版を作る (§15)。
- 0.18 系へ上げられない理由が見つかったら、設計担当へ返す。

### 6.3 環境設定の画面

「動画・音声」ページに「音声の出力」の段を足す (配置は実装担当が既存の段に合わせる):

- 出力方式: ラジオ 3 つ (「Windows の共有」「WASAPI 排他」「ASIO」)。ASIO の無いビルドでは ASIO を出さない。
- 出力機器: 方式に応じた一覧。共有と排他は WASAPI の再生機器、先頭に「Windows の既定」(排他も「既定」を選べる。
  開く時点の既定 endpoint を排他で開く)。ASIO は登録されたドライバ名。保存済みの機器が見つからなければ
  「(見つかりません) <最後の名前>」を選択中として残す。
- サンプルレート: 排他は「機器の既定」と、機器が排他で受けるレート (§7.2。機器を握らずに調べる)。ASIO は
  44.1 / 48 / 88.2 / 96 / 176.4 / 192 kHz の固定の一覧 (ドライバを読み込んで調べない。§7.4)。
  排他では描画のたびに、取得済みの一覧で選択中の機器 (保存した ID、または既定の機器) を見つけ、保存したレートを
  §8.1 と共通の `offered_exclusive_rate` で判定する。受けないレートは `None` (「機器の既定」) に戻し、欄の近くに
  「<n> kHz を排他で使えない機器が選ばれたため、「機器の既定」に戻しました。」と 1 行で知らせる。排他のときだけレートの欄の近くに表示する。
  通知はダイアログの状態に持ち、共有へ切り替えると隠し、同じ画面で排他へ戻すと再び表示する。
  画面を閉じるまで残す (レートの一覧から選び直したら消す)。機器の選び直し・排他への切り替え・開いたとき・更新後も同じ判定を通る。
  機器が見つからない、一覧が取得中・失敗、受けるレートの一覧が空の場合は保存した指定を保持する。共有・非表示の ASIO は変えない。
  OK では戻した `None` を保存し、キャンセルでは元の保存値を保つ (その場合も次の起動は §8.1 の規則で決まる)。
- 動作中のレートの表示 (常に 1 行): 「いま動いているレート: <R> kHz (mIV の起動のときに決まります)」。保存済みの設定から次の起動で
  決まるレートが R と違うとき (レートの設定を変えた、ASIO へ切り替えて ASIO のレートが R と違う、機器の既定のレートが R と違う機器を
  選んだ等。機器の既定のレートは `Enumerate` の結果から取る) は、続けて「サンプルレートは、mIV を再起動すると反映されます」と、
  次のレートを「<新> kHz」(指定のとき) または「次の起動時の機器の既定 (今は <新> kHz)」(機器の既定から決まるとき。今の列挙の結果は
  次の起動の保証ではないため、r5 P3-5) で添える。閉じるボタンでタスクトレイに常駐する設定 (`src/settings.rs` 7075 行付近) では窓を
  閉じて開いても R は変わらないので、マニュアルに「タスクトレイに常駐している場合は、トレイのメニューの『終了』で終了してから
  起動してください」と書く (§16)。再起動までは、新しい方式・機器でも R で開く (§8.6)。
- 注意の文 (排他・ASIO のとき): 「再生中は、ほかのアプリの音が出ません。音量は mIV の音量で調整します
  (Windows の音量は、機器によっては効きません)。」「排他で使えないときは、同じ機器を共有 (Windows のミキサーを通る) で
  鳴らしてお知らせします。機器が見つからない・ASIO を使えないときは、音を出さずにお知らせします。」
- 一覧は画面を開いたとき (と「更新」ボタン) に service の `Enumerate` で取る。取得中は「読み込み中」、失敗は 1 行。
  **UI スレッドで機器を列挙しない**。ASIO の一覧はレジストリの登録名だけで、ドライバを読み込まない。
- 方式・機器は次に開くメディアから効き、サンプルレートは次の起動で効く (D3)。

### 6.4 いま鳴っている出力の表示

- 動画の右の情報欄と音楽ビューの状態行に 1 行: 例「出力: WASAPI 排他 / <機器名> / 44.1 kHz 32 bit float」。
  共有へ戻ったとき「出力: 共有 / <機器名> (排他を使えなかったため)」、音なしのとき「出力: なし (<理由>)」、再生の途中で
  失ったとき「出力: なし (<理由>、再生中に使えなくなりました)」。`AudioOutputRequest` の **今の状態** を表示する。
  共有で Windows が R から変換しているときは「(Windows が <機器のレート> へ変換)」を添える (§8.4)。

## 7. 方式ごとの詳細

### 7.1 共有 (`SharedCpal`)

- 開く時点で endpoint を解決し (既定なら既定 endpoint の ID)、`device_by_id` で開く (D4)。レートは R (§8.1)。
  Windows 側のレートと違えば Windows が変換する (§8.4)。

### 7.2 WASAPI 排他 (`WasapiExclusive`、自前)

- `windows` crate (今 0.61。`Win32_Media_Audio` 等の feature を足す)。
- **描画スレッド**: stream ごとに 1 本。service が作り、stream の寿命と同じ。COM の初期化、`IMMDevice` からの
  `IAudioClient` の取得・`Initialize`・`GetService(IAudioRenderClient)`・使用・解放を **すべてこのスレッドで** 行う
  (r1 P2-2)。service はスレッドの開始・停止・join を管理する (join は service スレッド上。UI は待たない)。
- MMCSS は "Pro Audio" (`AvSetMmThreadCharacteristicsW`)、終了時に解除。登録に失敗しても排他は失敗にしない (優先度の補助のため)。
  ログに 1 行書き、`stream_open` の perf event に `mmcss: false` を添えて、登録なしで続ける (2026-12-17、塊 D の確認で設計担当が決定)。
- **書き込みの方式 (2026-12-17 改め、§7.2.1)**: event 駆動はやめ、**空いている分を書き足す方式** (Microsoft の
  文書の timer-driven。`AUDCLNT_STREAMFLAGS_EVENTCALLBACK` を付けない) にする。初期化は周期 = 機器の既定周期
  (`GetDevicePeriod` の既定)、バッファ時間 = その 4 倍。**周期 (起きる間隔・喪失の判定に使う) とバッファ時間 (要求の値、
  初期化の後は `GetBufferSize` のフレーム数から換算した実際の値) は別の値として持つ** (r-polled P2-3)。
  `AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED` は、Microsoft の文書では event 駆動の排他で返り得るエラーなので、この方式では揃え直しの
  再初期化をしない。返ったら開くのを失敗にし、§9.1 の共有へ戻る経路に乗せる (ログに 1 行)。今の `initialize_aligned` は使わなくなるので
  テストごと外す。
- 書き込み: `Start` の前にバッファ全体へ最初の書き込み (render を呼ぶ。失効済み・未準備なら無音)。以後は起きるたびに
  `GetCurrentPadding` で埋まっている量を調べ、**空いている分 (`GetBufferSize − padding`) だけ** render を呼んで書く
  (0 なら書かない。render に渡す slice の長さも空いている分)。起きる間隔は周期の半分。高精度の waitable timer (`CreateWaitableTimerExW` の
  `CREATE_WAITABLE_TIMER_HIGH_RESOLUTION`) を毎回相対時刻 (負の 100 ns 単位) で仕掛け、停止 event と timer の 2 つを
  `WaitForMultipleObjects` で待つ。停止と timer が同時に成り立てば停止を先にする。**機器を抜いても、停止 event で抜けられる**。
  高精度の timer を作れないときは開くのを失敗にし、§9.1 の共有へ戻る経路に乗せる (遅い timer で黙って続けない)。
  `SetWaitableTimer` の失敗は、`Ready` を返す前なら開くのを失敗に、後なら出力喪失 (§9.3) にする (無期限の待ちに入らない)。
- **開く失敗と出力喪失の境は、`Ready` を返す時** (2026-12-30、§1.1408)。`Start` の後に機器がバッファ 1 つ分を引き取り終えた時に返す。
  それより前の失敗 (下の COM の失敗と、期限までに動き出さない時間切れを含む) は「開けなかった」として扱う。時間切れだけは排他で 1 度開き直し、それも駄目なら §9.1 の共有へ戻る。ほかの失敗はすぐ §9.1 の共有へ戻る ([audio-standby-1408-plan.md](audio-standby-1408-plan.md) §4.5・§4.6)。
- 出力喪失: `GetCurrentPadding`・`GetBuffer`・`ReleaseBuffer` の失敗 (`AUDCLNT_E_DEVICE_INVALIDATED`・`AUDCLNT_E_RESOURCES_INVALIDATED` 等) は、
  `Ready` の後なら §9.3。今の「音声 event が待ちの上限を超えて来ない」の代わりに、**バッファが満杯のまま (空きが 0 のまま) 2 周期 + 200 ms を超えたら**
  出力喪失とする (この判定も `Ready` の時から始める。[audio-standby-1408-plan.md](audio-standby-1408-plan.md) §4) (機器が音を引き取らなくなった、の同じ意味。上限の値も今と同じ)。経過は `Instant` で測り、空きができて書けたら測り直す。
  遅くても少しずつ引き取る機器は喪失にしない (渡した量を測って共有へ戻す見張りは作らない、利用者の決定)。
- 診断 (perf): `stream_open` に実バッファのフレーム数と起きる間隔を足す。`audio_out` の snapshot には、書いたフレーム数の差分を足す
  (今の `callback_expected_period_ms` は 1 回に書いた量の時間換算になり、起きる予定の間隔とは別の意味になる)。共有の項目は変えない。

実装の対応 (2026-12-17、実行検証は設計担当): `exclusive::render_loop` が本番と偽機器に共通の書き込みを持ち、
`initialize_polled` はバッファ時間・周期を別々に渡して 1 回だけ初期化する。`OpenedFormat.device_buffer_duration` (`Duration`) と
`eof_drain_quiet_duration` を使い、tick ごとに得た同じ長さを EOF の判定と次の起床予定へ渡す。
`audio_out.snapshot.written_frames_delta` は、排他の `ReleaseBuffer` が成功したフレーム数 (無音も含む) の差分。
既存の `output_frames_total` (実 PCM の消費量) と callback の項目の意味は変えない。
時計の長時間テストは `fill_output` が使う `AvClock` の音声報告時刻だけをテスト用に注入し、実時間で待たず 100 秒相当を通す。
cargo・ビルド・テスト・整形・実機確認は実装担当では行っていない。

#### 7.2.1 書き込みの方式を改めた理由 (2026-12-17、サブ PC の確認)

- RME Babyface Pro の排他で、再生の位置が実時間の 0.86 倍で進んだ (サブ PC の Claude の報告とログ、詳細はバックログ §1.1114)。
  バッファは 441 フレーム (10 ms) なのに、機器の event は約 11.6 ms ごと (512 フレームの間隔) に 1 秒 86〜87 回しか来ず、event ごとに
  バッファ 1 つ分を書く作りでは 1 秒に約 38,000 フレームしか渡せない (機器は 44,100 フレームを鳴らす。441/512 ≈ 0.861)。
  event 駆動の排他は「event 1 回 = バッファ 1 つ分を機器が引き取った」を前提にしているが、機器 (ドライバ) によっては event の間隔を
  自分の処理の区切りで決めるので、この前提が成り立たない。メイン PC の RME Fireface UCX II は 1 秒 100 回で正常だった (利用者の
  12-17 の再生の perf ログ)。
- 空いている分を書き足す方式は、機器が実際に引き取った量 (`GetCurrentPadding` の減り) だけを書くので、event の間隔や機器の処理の区切りに
  左右されない。Microsoft の文書は、event 駆動の排他では padding を使わずバッファ全体を書くこと、event 駆動でない stream では
  padding で空きを求めることを書いている。
- 検討して採らなかった案:
  - 渡せた量を測り、足りなければ共有へ戻す見張り: 原因に手を付けない見張りなので採らない (利用者の決定、2026-12-17)。
  - 周期を機器の区切り (例 512 フレーム) に合わせる: 区切りを API で知る方法が無く、機器ごとの推測になるので採らない。
- 起きる間隔 (周期の半分 = 多くの機器で 5 ms) とバッファ時間 (周期の 4 倍 = 多くの機器で 40 ms) の余裕: 機器が一度に 512 フレーム
  (44.1 kHz で 11.6 ms) 引き取っても、起きる間隔の遅れが数 ms あっても空にならない。通常の Windows の timer (約 15.6 ms の粒度) では
  余裕が足りないので、高精度の timer を使う。
- 時計 (§5.5) は変えない。`fill_output` は今も共有の `cpal` から長さの違う slice で呼ばれており、同じ「実消費サンプル数だけ進める」で
  動く。512 フレームずつ引き取る機器を 5 ms ごとに調べると、書く間隔が 10 ms と 15 ms で混ざり、`set_audio_pts` の 1.02 倍の上限が
  ときどき働く。上限で抑えた分は次の報告 (絶対の PTS) で取り戻すので、続けて遅れることはない (Astra の数値の見積もりで、100 秒で
  遅れは最大約 4 ms)。時計は「書き終えた所の PTS」を報告するので、書いてまだ鳴っていない分だけ映像が音より先へ進む。今の event 駆動は最大
  バッファ 1 つ (10 ms)、新しい方式は最大バッファ全体 (多くの機器で 40 ms)。映像が音より最大 40 ms 先 (音が遅れる向き) は、
  一般に気づかれにくい範囲とされる。実機で気になれば、時計に出力の遅延を入れる別項目にする (§5.5 のとおり)。
- 一時停止中も機器を握り続ける (D5) のは同じ。render は一時停止中に意図した無音を返し、空いている分を無音で埋め続ける。
  一時停止・シーク・曲送り・失効の直後に、機器のバッファに残った前の音が最大で実バッファ時間ぶん鳴るのは割り切る (§5.4)。
- **曲の末尾を切らない** (r-polled P2-1): 今の EOF の判定 (`video/mod.rs` の native 経路と非 native 経路の 2 か所) は、mIV の中の
  キューが 20 ms 未満になってから 48 ms 静かなら確定する。機器のバッファに渡して鳴っていない分は数えないので、排他の実バッファ時間
  (40 ms 程度) では最後の音が鳴り終わる前に確定し、連続再生で次へ移ると末尾が切れ得る。直し方: 開いた出力の形式 (`OpenedFormat`) に
  **機器のバッファの実時間** を持たせ (`Duration`。排他は `GetBufferSize` ÷ R、共有と ASIO は 0)、EOF の静かな時間を **48 ms + その時間** にする。
  共有・ASIO は今と同じ 48 ms。実際に `Ready` になった形式から取り、排他から共有へ戻ったときや `Lost` の後は足さない。2 か所は同じ関数で
  長さを決め、**確定の判定と次に起きる予定の残り時間の計算 (native・非 native の各 2 か所) に、同じ tick で求めた同じ長さを使う**
  (r-polled r2 P3-3。片方だけ延ばすと残り時間が 0 のまま空回りする)。排他の曲間・ループの間隔は実バッファ時間ぶん (約 40 ms) 延びる。
- テスト (§14.1 に追加): 書き込みの繰り返しを機器から切り離した関数にし、偽の機器で確かめる。(1) 機器が `512 / 44100` 秒ごとに
  512 フレームずつ引き取り、起きるのが 5 ms ごと (揺れを入れる) のとき、長い時間で渡した量 = 引き取った量で、途中で空にならない。
  (2) 10 ms ごとに 441 フレームの機器でも同じ。(3) 空きが 0 なら render を呼ばない。(4) 空きが 0 のまま 2 周期 + 200 ms を超えたら喪失、
  それより短ければ喪失にしない。途中で書ければ測り直す。(5) 停止 event で抜ける。停止と timer が同時なら停止。(6) 最初の書き込みは
  `Start` の前にバッファ全体。(7) 初期化に渡す周期とバッファ時間を記録し、別の値であること・揃え直しの再初期化をしないこと。
  (8) 時計: 本物の `fill_output` と時計を、偽の機器の書き込み (長さが変わる) でつなぎ、長い時間で 1.0 倍で進むこと。最初の無音、
  一時停止→再開、キューが途中で尽きる場合も。(9) EOF: 静かな時間が共有では 48 ms のまま、排他では 48 ms + 実バッファ時間であること。既存の
  `native_tick_schedules_eof_quiet_deadline_and_completes_after_it` を広げ、40 ms の排他で 49 ms では未確定・次に起きる予定が約 39 ms、
  89 ms で 1 回だけ確定、排他から共有へ戻った場合は 48 ms。
  末尾に見分けのつく波形を置いた偽の機器で、連続再生・動画・ループの末尾で最後の波形が機器に引き取られてから EOF になること。
- 形式: 2 ch で、R について次の順に `IsFormatSupported(EXCLUSIVE)` を試し、最初に通ったもの。
  1. float32 (`WAVEFORMATEXTENSIBLE`、`KSDATAFORMAT_SUBTYPE_IEEE_FLOAT`)
  2. int32 (有効 32 bit) 3. int32 container・有効 24 bit 4. int24 packed 5. int16
  - PCM の 16 bit・24 bit packed・32 bit は、`WAVEFORMATEXTENSIBLE` で通らなければ通常の `WAVEFORMATEX` でも試す
    (r1 P2-2・r2 P3、Microsoft の Device Formats)。
- 変換 (描画スレッド、f32 → 機器の形式): まず [-1, 1] に clamp (安全リミッタの上限は 0 dBFS なので通常は効かない)。
  int16 だけ TPDF ディザ (種を固定した乱数、テストで再現できる)。24-in-32 は有効 24 bit を **上位へ左寄せ**、
  int24 packed は 3 byte の little endian。int32 (有効 32 bit) と float32 はディザなし。
  一時停止・ミュート・失効・未準備で render が返す意図した無音は、int16 でもディザを乗せずゼロのバイトで渡す (デジタル無音を保つ。
  ディザの種も進めない。2026-12-17、実装レビュー d1 の Astra P2-2)。
- 機器の既定のレート (`None`。起動時の R の決め方 §8.1 と環境設定の表示で使う) は、機器の既定形式 (`PKEY_AudioEngine_DeviceFormat`、取れなければ `GetMixFormat`) のレート。
  機器を握らずに取れる。
- 環境設定の「受けるレート」: 44.1 / 48 / 88.2 / 96 / 176.4 / 192 kHz のうち、上の形式のどれかで
  `IsFormatSupported(EXCLUSIVE)` が通るもの (握らずに問い合わせられる。`Enumerate` と起動時の `ResolveRunningRate` の中で行う)。
- 音量: 排他では Windows の音量ミキサーは効かない。機器に hardware volume があれば endpoint の音量は効く
  (Microsoft の EndpointVolume API)。mIV は endpoint の音量を触らない。
- 他のアプリとの関係: 他のアプリが共有で鳴らしている機器を排他で開けるかは、機器のプロパティ「アプリケーションによりこの
  デバイスを排他的に制御できるようにする」「排他モードのアプリケーションを優先する」に依存する (Microsoft の仕様。実機での
  組み合わせは未確認、§14 で確かめる)。開けなければ §9.1。
- 再生中のエラー (`AUDCLNT_E_DEVICE_INVALIDATED` 等) は §9.3。

### 7.3 他の mIV の stream との衝突

§10。

### 7.4 ASIO (`AsioDirect`、`asio-sys` を直接使う)

- r2 P1-6: `cpal` 0.18.2 の ASIO は、ID での取得 (`device_by_id`) も機器の列挙をたどり、列挙はドライバを順に読み込む。
  `asio-sys` はプロセスで同時に 1 つのドライバしか読み込めないので、`cpal` 経由では「B を選んだのに A を読み込む」
  「A の使用中に B を探せない」が起きる。`Device::default_output_config()` のレートも列挙時の値で、今のレートの問い合わせに
  ならない。そこで **ASIO は `cpal` を通さず、`asio-sys` (patch 版、§15) を直接使う自前の backend にする**。
  `cpal` の `asio` feature は有効にしない (cpal 内部の `GLOBAL_ASIO` と所有者が 2 つにならない)。
  - 実装担当は `asio-sys` 0.4.0 の公開 API (ドライバ名の列挙・名前を指定した読み込み・レートの問い合わせと設定・
    出力バッファの準備・バッファの callback・メッセージの callback (リセット要求)) で足りるかを最初に確かめる。足りなければ
    設計担当へ返す (代案は `cpal` の ASIO backend への限定 patch)。
- ドライバの読み込み・呼び出しはすべて `audio-device` スレッド (D1)。ドライバの一覧はレジストリの登録名だけ
  (`asio-sys` の名前の列挙。読み込まない)。読み込むのは選んだ名前のドライバだけ。
- 2 ch: ドライバの出力 1/2 だけ。ASIO のバッファはチャンネルごと (非インタリーブ) なので、render の f32 2 ch を分けて書く。
- 形式: ドライバのサンプル形式 (int16・int24・int32・float32 と、その有効ビットの変種) を調べ、§7.2 と同じ変換関数で書く。
  扱えない形式のドライバは §9.1 (音なし + 通知)。
- レート: **ASIO はレートの指定を必須にする** (`audio_output_sample_rate`。環境設定で ASIO を選ぶと、まだ値が無ければ 48 kHz
  を入れる)。この値は起動時の R の決め方 (§8.1) に使う。開くときにドライバの今のレートを問い合わせ、R と違えば R を求め、受けなければ
  §9.1 (§8.6)。未稼働時に 0 を返すドライバは、R を求めてから確かめる。
- ドライバを読み込む時期: その ASIO の stream が開いている間だけ (D5)。最後の stream を放したらドライバも放す。起動時・環境設定
  では読み込まない。
- **ドライバの設定画面**: mIV からは開かない (推奨、Q7)。設定画面が閉じるまで戻らないドライバでは `audio-device` スレッドの FIFO
  が止まる。機器の多くは付属の設定アプリを持ち、ASIO4ALL はドライバの初期化後にタスクトレイから開ける。FlexASIO は公式の GUI を
  持たず設定ファイルで変える (アプリの設定ボタンは何もしない、と FlexASIO の文書にある)。マニュアルで機器側の方法を案内する。
- レートの変更の通知 (`asio-sys` 0.4.0 の `AsioDriverEvent::SampleRateChanged(f64)`) とリセット要求 (`kAsioResetRequest`・resync、別の
  message の経路) を分ける (r5 P3-4)。今の世代の stream で R と違う `SampleRateChanged` を受けたら、Q9 の出力の喪失 (§9.3) として扱う
  (再生中に `set_sample_rate(R)` で戻さない)。同じレートのリセットだけを D7 の作り直しへ進める。
- リセット要求 (`kAsioResetRequest`・resync): メッセージの callback で受けたら、`audio-device` スレッドで物理 stream を
  閉じ、**ドライバの今のレートを問い合わせる**。R と同じなら同じ source で作り直す (D7)。違えば §9.3 (外で変えられた
  レートを、そのメディアの中では R へ戻し直さない。次に開くメディアで R を求める。§8.5)。作り直しに失敗したら §9.3。作り直しの間は短い無音が入り得る。
  `kAsioBufferSizeChange` はバッファの大きさが変わっただけなので、同じ扱い (作り直し) で足りる。
- r3 P3-6 で `asio-sys` 0.4.0 の公開 API (名前の列挙・指定の読み込み・チャンネル数・レートの問い合わせと変更・出力形式・バッファの
  作成・開始・停止・buffer と event の callback・レート変更と reset と resync の通知) で基本の構成が作れることを確認済み。段 3 の
  実装担当が確かめること:
  - `kAsioResetRequest` では **ドライバの終了・再初期化まで** 行う (`dispose_buffers()` だけで済ませない)。
  - `kAsioBufferSizeChange` の対応可否の問い合わせに応え、実際の要求も event callback で受ける。
  - buffer callback と event callback の両方を登録解除する (event callback の登録先はグローバルなので、世代の確認だけでは登録が残る)。
  - `output_data_type()` は先頭チャンネルの形式を返す。出力 1/2 で形式が違うドライバまで扱うなら binding の追加が要り得る
    (扱わないなら §9.1 の「形式が扱えない」)。
  - `set_sample_rate()` は一部のドライバでバッファの作成・開始・停止・ドライバの再読み込みまで行う。開くときの設定に伴う通知と、
    再生中の外部の変更を混同しない。
- ASIO の callback が止まって、明示の通知も来ない場合を検出できるかは未確認 (§14.2 の実機で確かめる)。

## 8. サンプルレートと mIV Sound・Remote

r5 (利用者の決定、2026-12-16、§13 Q8): **出力のレートは mIV の起動のときに 1 つに決め (以下「動作レート R」)、終了するまで、すべての
出力の stream も mIV Sound もそのレートで動かす**。レートの設定を変えたら、mIV を再起動すると反映される。**mIV Sound を通さない状態も、
実行中の作り直しも作らない**。r3 の「レートの違うメディアでは mIV Sound を通さない」、r4 の「DSP の取得の中で作り直す」、r4 の再レビューが
示した案 C (mIV Sound の後で mIV が変換する) は、どれも採らない。

### 8.1 動作レート R (プロセスの寿命で固定)

- service が起動時に 1 回 `ResolveRunningRate { settings }` で R を決め、memory の値 (`OnceLock<u32>` 相当) で公開する。決め方:
  - 共有: 選んだ機器 (既定なら起動時の既定 endpoint) の既定形式のレート。**設定を変えない利用者は、今の最初の stream と同じレート**。
  - 排他: `audio_output_sample_rate`、`None` なら機器の既定形式のレート (§7.2)。指定がある場合も、選んだ機器 (既定なら起動時の既定 endpoint) の
    `exclusive::device_info` で既定のレートと受けるレートの一覧を調べる (audio-device スレッドで起動時に 1 回、UI は待たない)。
    保存したレートのうち機器が受けるものだけを残す判断は、純関数 `offered_exclusive_rate` に集約し、環境設定と起動時の両方が使う。
    正の指定が一覧に無ければ `None` と同じく機器の既定にする。一覧が空なら判断せず指定を保つ。
    `resolve_with` (環境設定の `next_rate` も使う) はログを出さない純粋な計算とし、決定理由のログは起動時の `resolve` だけで 1 回出す。
    指定を機器が受けず、既定のレートを取れた場合は `exclusive rate <S> Hz is not offered by the device; using the device default <D> Hz`、
    取れず内部の 48 kHz にした場合は `exclusive rate <S> Hz is not offered by the device and its default rate is unknown; using 48000 Hz`。
    指定なしで機器は見つかったが既定のレートが取れない場合も `audio endpoint rate query failed; using 48000 Hz` を出す。
    `device_info` は機器が見つからない・無効・COM の失敗は `Err` とする。既定のレートを取った後の `client()` や `negotiate()` の失敗は
    ログに 1 行出し、既定のレートを保持して空の一覧 (受けるレートは不明) を返す。列挙でも同じ結果を使う。
    `Some(0)` は指定なしとして扱う。保存した機器が未接続・無効 (`IMMDevice::GetState` が
    `DEVICE_STATE_ACTIVE` でない) なら「見つからない」(下の問い合わせ失敗時の規則) として扱う (`GetDevice` は未接続の機器でも成功し、
    前回の既定形式を返すため。実装レビュー d1 の agy P3)。
  - ASIO: `audio_output_sample_rate` (必須)。ドライバを読み込まずに決まる。
  - 機器が見つからない・問い合わせに失敗: 排他の正の指定があればそのレートを保ち、指定が無ければ 48 kHz。共有は 48 kHz (今の `unwrap_or(48_000)` と同じ)。
- **公開の条件に、UI・プラグインの読み込み完了・最初のメディアの Open を含めない** (r2 P2-2。循環させない)。問い合わせに失敗しても
  上の問い合わせ失敗時の規則で一度だけ確定する。読む側 (VST3 の起動時読み込み・chain rebuild・EffeTune の読み込み、いずれも worker) は確定を待つ。UI は待たない。
- 今の `default_output_sample_rate()` の呼び出し 3 か所 (VST3 起動時・chain rebuild・EffeTune の読み込み) は、機器へ問い合わせず R を読む。
  **だから bridge のレートはプロセスの中で常に R** (環境設定で VST3 の構成を変える chain rebuild、EffeTune の読み込み直しも R)。
- **どの `Open` も R を求める** (§7)。共有は R で開き、Windows 側のレートと違えば Windows が変換する (§8.4)。排他は R の形式だけを試し、
  受けなければ Q6 どおり同じ機器の共有 (R) へ戻る。ASIO はドライバへ R を求め、受けなければ音なし + 通知 (Q6)。
- だから `Ready` のレートは常に R になり、デコーダの `swresample` は「元の音 → R」の 1 回だけ (今と同じく mIV の変換は 1 回)。出力が
  `NoAudio` でトラックがあるときの audio setup (§5.3 の 6.) は、R を**待たない** (実装レビュー r1 の P2-2、2026-12-17)。音を出さない lane なので、
  公開済みの R があればそれを、無ければ 48 kHz を内部の値として使う (R の公開ではない)。`Closed` なら音声の準備をやめる。R を待つのは bridge の読み込み
  (worker) だけ。§5.3 の ticket (確定値がレートを運ぶ構造) はそのまま使い、
  運ぶレートが常に R になる。
- 設定を変えても R は変わらない。次の起動で新しい設定から決まる。環境設定の表示は §6.3。

### 8.2 mIV Sound (ユーザー VST3・EffeTune) の適用条件

- stream のレートも bridge のレートも常に R なので、**レートが合わない組み合わせは生じない**。r3 の `rate_ok` (レートが違えば通さない) と
  その通知は無くす。適用判定 (`has_applicable_stage` ほか、所有権の要求・取得時の reset・seek の reset・通常の処理・PDC・前段 limiter・
  EOS tail・最後の flush) は今のまま。段の有効化・無効化の扱い (token を持っている間の段の追加など) も変えない (r2 P2-1)。
- 実装担当は、bridge を読み込む経路がすべて R を引数で受け取り、ほかの値で読み込む経路が無いことをテストで固める (レートの比べを
  実行時に足すのではなく、読み込みの入口を 1 つにする)。
- 初回の DSP 取得 (r2 P2-1): 今は autoplay で `begin_dsp_acquisition()` を呼び、metadata が無ければ `AwaitingMetadata` で待つ。
  新しい形では、出力が未確定 (`NotRequested`・`Pending`) の間も同じ待ちに含める (待つ条件に「出力の確定」を足す)。再生の意図と
  seek 先は今と同じく保持する。確定の後:
  | 条件 | 処理 |
  | --- | --- |
  | `Ready` かつ通せる段 (有効・スロットあり) があり、再生の意図あり | 今の初回 handoff に合流 |
  | 通せる段が無い・`NoAudio` | reserve しない |
  | `Lost`・映像あり | 待機中の handoff と所有権を終え、遅れた completion では再開しない。待っていた再生の意図と seek 先は、既存の dry で続ける経路へ渡す (利用者が pause 済みなら再開しない。r3 P2-3: 取得待ちは内部 pause を出していて (`video/mod.rs` 13081〜13089 行付近)、取り消すだけでは pause が残る。`video/mod.rs` 19314〜19357 行付近の既存テストが参考) |
  | `Lost`・音声だけ | terminal failure (§9.3) |
  | `Closed` | 待機と所有権を終え、続けない |

### 8.3 別窓・Remote・AI の編集・mIV Sound の窓

- bridge のレートがプロセスの中で変わらないので、**新しい調停は要らない**。
  - 別窓 (ほかの viewer context) の player: どれも R で開く。所有権の調停 (`dsp/coordinator.rs`) は今のまま。
  - Remote の配信 (`clockless_transcode.rs`): bridge のレートに合わせて変換する今の仕組みのまま。適用できる DSP の段があれば R で処理し、
    段が無ければ今の 48 kHz (`AUDIO_OUTPUT_RATE`) の経路のまま (r5 P3-3。配信のレートを出力機器の R と揃える必要は無い)。今あるレートの
    不一致の分岐 (1534〜1558 行付近ほか) は残るが、出力のレートを理由に通ることは無い (bridge が R 以外で読み込まれないため)。
  - AI (MCP) の編集・mIV Sound の窓: 作り直しが無いので、今と何も変わらない。
- Remote の headless player は **常に共有** を使う (今と同じ「開く時点の既定」。排他・ASIO の設定を使わない)。レートは R。音声トラックが
  あれば出力を求め (D12)、開けなければ `NoAudio`。この player は一時停止のまま使われ、配信音声は時計なし worker なので配信には影響しない。
  `has_audio`・`opened_audio_stream_index` などの metadata は §5.3 の 6. で今と同じに作る。
- headless の共有 stream が開いている endpoint を、ローカルが後から求めると §10 の表のとおり共有になる。headless を「機器を求めない
  player」にする案 (r2 P2-3 の推奨) は Remote の範囲の変更で、headless の衝突の行を減らせるが、今回は採らない (今の headless の
  経路を変えない方が、Remote の回帰の危険が小さい)。気になれば別項目にする。

### 8.4 共有で、Windows 側のレートが R と違うとき (誰が変換するか)

- `cpal` 0.18.2 の WASAPI は、**共有の出力 stream に必ず `AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY` を
  付けて** `Initialize` する (条件なし。v0.18.2 の `src/host/wasapi/device.rs` の `build_output_stream_raw_inner`。同ファイルのコメント
  「Output streams use AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM so Initialize accepts any format」)。CHANGELOG 0.18.2 にも「WASAPI: Output streams
  no longer reject formats that the built-in resampler can convert.」とある (2026-12-16 に GitHub の公開ソースで確認。ローカルの 0.16 には
  この flag が無い)。
- だから R と Windows 側のレートが違うときは、**Windows の共有モードのオーディオエンジンが変換する**。mIV に新しい変換の処理は作らない。
  共有モードは元から Windows のミキサーを通る経路なので、利用者の目的 (排他・ASIO で Windows のミキサーを避ける) とは衝突しない。
- `cpal` は要求したレートが一覧にあるかを先に確かめず、そのまま `Initialize` を呼ぶ。Windows が受けなければ開く失敗になる (§9.1 の
  「共有: 開けない」の行。音なし + 通知)。**Windows が実際に R を受けて変換するかは実機で確かめる** (未確認。§14.2)。
- R と違う機器・違うレートのときに、情報欄の出力表示へ「(Windows が <機器のレート> へ変換)」を添える。機器のレートは開くときに
  service が既定形式から取る (取れなければ添えない)。

### 8.5 実行中にレートが外で変わったとき

| 何が変わったか | 再生中のメディア | 次に開くメディア |
| --- | --- | --- |
| 共有: Windows の既定の機器のレート (サウンドの設定で変えた) | Windows が stream を無効にしたら (`AUDCLNT_E_DEVICE_INVALIDATED` 等。`cpal` 0.18.2 は描画スレッドのエラーで loop を抜ける) §9.3 の喪失 (映像は続く・音声だけは失敗の表示)。続けて鳴らす場合は Windows が変換する。どちらになるかは未確認 (§14.2) | R で開き、Windows が変換する (§8.4) |
| 共有: Windows の既定の機器そのもの (D4 で開く時点に解決) | 今と同じく前の機器で鳴り続けるか、§9.3 | 新しい既定の機器を R で開く |
| 排他: 機器のレート | mIV が握っている間は他から変えられない見込み。無効にされたら §9.3 | R で排他を試し、受けなければ同じ機器の共有 (R) |
| ASIO: 機器の設定アプリでレートを変えた | Q9 どおり、そのメディアの音を終える (§7.4 のリセット。映像は続く) | ドライバへ R を求める。受けなければ音なし + 通知 |

- どの場合も、mIV Sound は R のままで、stream も R で開くので、**r4 で見つけた今の問題 (VST3 と EffeTune が違うレートの前提で処理し、
  48 → 44.1 kHz なら約 8.8 % ずれ、知らせない。§2.3 E2) は起きなくなる**。違いは Windows (共有) かドライバ (ASIO の拒否) の側でだけ扱う。
- 外のレートの変化を監視しない (D4)。通知の購読もしない。

### 8.6 実行中に機器・方式を変えたとき (Q4、次に開くメディアから)

方式・機器の設定は今の r3 の設計どおり次に開くメディアから効く。R は変わらないので、次のメディアは新しい機器・方式を R で開く。
この形で新しく生じ得るのは次の 3 つで、どれも Q6 の決まった戻り方に入る:

- 排他で、新しい機器が R を排他で受けない → 同じ機器の共有 (R、Windows が変換) で鳴らし、トースト「<機器名> は排他で <R> kHz を
  受けないため、共有で再生します」。
- ASIO で、新しいドライバが R を受けない → 音なし + トースト「ASIO <ドライバ名> を <R> kHz で開けません。サンプルレートの設定を
  変えた場合は、mIV を再起動すると反映されます」。
- 共有で、新しい機器の Windows 側のレートが R と違う → §8.4 のとおり Windows が変換する。
- ASIO へ切り替えて、ASIO のレートの設定が R と違う → 再起動までは R で開く (設定のレートではない)。環境設定に §6.3 の表示を出す。

### 8.7 r4 の再レビューの指摘との関係

r4 の P1 6 件・P2 6 件は、どれも「実行中に mIV Sound を作り直す」ことから生じていた。r5 では作り直しをしないので、**問題そのものが無くなる**:

| r4 の指摘 | r5 での扱い |
| --- | --- |
| P1-1 作り直し中の bridge の空状態で自分の取得要求が取り消される | 作り直しが無い |
| P1-2 作り直しの途中の曲送りで次の取得が 2 秒で時間切れ | 作り直しが無い (`resetting` を長く持たない、今の handoff のまま) |
| P1-3 EffeTune の終了用の final capture を読み込み直しに使えない | 実行中の読み込み直しが無い (終了時の保存は今のまま) |
| P1-4 Remote は handoff の前に段と世代を確定している | 出力のレートの変更を理由に bridge の世代・レートが変わることは無いので、今の Remote のまま (今ある読み込み・構成の変更との関係は今のまま) |
| P1-5 作り直しの途中の終了で保存を飛ばす | 作り直しが無い |
| P1-6 VST3 の chain rebuild の世代は直列化の機構ではない | レートのための rebuild を足さない。環境設定の chain rebuild は今のまま (R で読み込む) |
| P2-1〜P2-6 (handoff の所有、block ごとの比べ、旧 host の終了通知、snapshot 後の変更、MCP のロック、Remote の期限) | どれも作り直しの経路の指摘で、経路ごと無くなる。MCP のロック・取り消しを終わらせる相談も要らない |

残るものは無い。r3 / r3.1 で決めた出力の所有・即時失効・音声レーンの終了・readiness の再評価・ASIO の扱いは変えない。

## 9. 開くときの決め方と失敗の戻り方

### 9.1 `Open` の手順 (Presentation の player)

| 状況 | 戻り方 | 知らせ方 |
| --- | --- | --- |
| 設定どおり開けた | そのまま | 情報欄の出力表示だけ |
| 共有: 選んだ機器が見つからない | 音なし (D13) | トースト「選んだ出力機器 <名前> が見つかりません」 |
| 共有: 「既定」で既定の機器が無い・開けない | 音なし (今の失敗と同じ) | 今と同じログ + トースト「音声を出力できません」 |
| 排他: 機器が見つからない | 音なし (D13) | トースト (同上) |
| 排他: 他のアプリが使用中・排他を許可していない・R でどの形式も受けない・動き出しの途中の失敗や時間切れ (§7.2) | **同じ endpoint の共有** で開く (物理的に同じ出力なので D13 の例外) | トースト「<機器名> を排他で使えないため、共有で再生します (<理由>)」 |
| 排他: 同じ endpoint の共有も開けない | 音なし | トースト (理由つき) |
| ASIO: ドライバが無い・読み込めない・使用中・レートを受けない・形式が扱えない・stream を作れない | 音なし (D13。ASIO と WASAPI の機器が同じ物理機器かは推測しない) | トースト「ASIO <ドライバ名> を使えません (<理由>)」 |
| ASIO の無いビルドで ASIO が保存されている | 音なし | トースト「このビルドは ASIO に対応していません」 |

| 共有: 選んだ機器はあるが開けない | 音なし | トースト (理由つき) |
| 排他の fallback の途中で Windows の既定が変わった | 再解決しない。最初に解決した endpoint の共有だけを試す | (上の行と同じ) |

- トーストは起動中に同じ理由・同じ機器で 1 回 (曲ごとに出し続けない)。情報欄の出力表示は毎回。
- 戻ったときも保存済みの設定は書き換えない (D4)。
- 共有へ戻ったときも R で開く (§8.4)。デコーダ・mIV Sound は R のまま。

### 9.2 Remote headless の `Open`

- 常に共有 (§8.3)。開けなければ `NoAudio`、トーストは出さない (ログだけ)。

### 9.3 再生中の出力の喪失 (D6)

- 対象: `cpal` の共有の error callback (r2 P2-5: 0.18.2 の WASAPI はエラーで出力ループを抜けるので、**error callback はすべて出力の
  喪失として扱う**。ループを抜けない種類があれば、実装担当が 0.18.2 のコードと有効にする feature で確かめてログだけにする。r3 P3-7: `realtime`
  feature 有効時の優先度設定の失敗は通知の後も続く。既定機器の変更の通知も続くが D4 の ID 指定で起きない)、`play()` 後の
  非同期の開始失敗、排他の `AUDCLNT_E_DEVICE_INVALIDATED` 等と、機器が音を引き取らなくなったこと (§7.2)、ASIO のレートの変わったリセット・作り直しの失敗・
  ドライバの停止。
- service は物理 stream を閉じ、要求を `Ready → Lost(理由)` にする (§5.3)。source は §5.4 で失効する。
- **音声レーンの終了を全 worker へ届ける** (r2 P1-4):
  - 要求に「音声レーンの終了」の印と、**閉じることで全員を起こす通知口** (要求が持つ `Sender` を `Lost`・`Closed` で drop する。
    受け手は channel の切断で起きる) を持たせる。既存の `cancel` (動画全体) は使わない (映像まで止まる)。
  - demux・audio decoder・pump は、それぞれの待ち (下表) から音声レーンの終了を観測できるようにする (r3 P3-1)。無期限の受信待ちは
    この通知口との `select` にし、すでに短い timeout で cancel・seek を調べている箇所は同じ地点で終了の印も調べる (全箇所を機械的に
    `select` にしなくてよい)。切断済みの受信口は以後いつも選ばれるので、demux は最初の detach の後、音声終了の通知を `select` の
    対象から外す (`never()` への切替か、音声レーンの有無の既存の分岐で)。
  - demux は通知を見たら `detach_audio_lane()` (`decoder.rs` 1679 行) に合流する。**demux を唯一の実行者に保つ**。映像の packet・
    seek flush を途中で捨てない。`pending_audio_inactive` を `SeekCompleted` より先に届ける今の規則
    (`decoder.rs` 3448〜3458・3883〜3894・4210〜4225 行付近) を保つ。
  - audio decoder は packet 待ち・一時停止の park・frame の送信待ちのどこでも、通知を見て抜ける。
  - pump は通知を見たら、今の「入力の切断」と同じ後始末 (`audio.rs` 3434〜3452 行付近: キューの破棄・会計の終了・
    `mark_audio_inactive`) を通り、DSP 所有を放す。**今の `shutdown_rx` での `return` (`audio.rs` 1970・1975 行付近) は後始末を
    通らないので、shutdown も同じ後始末を通る形に直す**。外側の `while !cancel` を抜ける経路も含め、**終了の理由によらず共通の
    後始末** を通る (r3 P3-2)。以後 `notify_audio_active()` (2211〜2214 行付近)・processed の commit (2860〜2893)・会計と
    BufferReady (2940〜3008) を公開しない。`AudioWorkerExitGuard` による終了と出力喪失の通知が近接しても、demux は一度だけ detach し、
    出力喪失の理由を保つ。

  | 待ち | 場所 (r2 の確認) |
  | --- | --- |
  | demux の control の送信待ち | `decoder.rs` 328〜363 |
  | 音声 packet の送信待ち | `decoder.rs` 489〜543 |
  | 映像 packet の送信待ち | `decoder.rs` 408〜444・3978〜3992・4040〜4053 |
  | seek flush | `decoder.rs` 1748〜1792・3792〜3848 |
  | EOS の送信と待ち | `decoder.rs` 4156〜4233 |
  | audio decoder の受信待ち | `decoder.rs` 1805〜1818 |
  | audio decoder の一時停止 | `decoder.rs` 6486〜6567 |
  | `audio_tx` の送信待ち | `decoder.rs` 7345〜7395 |
  | pump の取り込み停止・受信待ち | `audio.rs` 1946〜1985 |

  - 合流の条件: トラック選択の終了、音声 packet の配送の終了、`audio_lane_lost` と壁時計の anchor、音声キューの会計のリセット、
    動画は `AudioInactive`、音声だけは terminal failure、seek serial、EOF の判定でキュー残量が 0 になること。`EngineActor` の既存の
    遷移を使い、新しい `EngineState` は足さない。
- **音声だけのメディアの terminal failure を型で持つ** (r2 P1-5): 今は `drain_engine_events()` が理由の文字列を
  `AUDIO_ONLY_LANE_LOST_REASON` と完全一致で比べて、player の `error` と `shutdown_workers_for_error()` を起こす
  (`video/mod.rs` 15208〜15214 行付近)。文字列を増やすと取りこぼすので、失敗の種類 (音声デコードの終了 / 出力機器の喪失) を
  イベントに型で持たせ、表示文はその種類から作る (「音声デコード処理が終了したため再生を停止しました」「音声の出力機器が使えなく
  なったため再生を停止しました」)。要求がすでに `Lost` で、demux の terminal event がまだ届かないうちに UI が metadata を受ける
  順序でも、要求が持つ `Lost` の理由を同じ型の失敗の判定へ合流させ、汎用の「音声出力を初期化できませんでした」で本来の理由を
  上書きしない (r3 P3-5)。
- トースト「音声の出力機器が使えなくなりました (<理由>)。次に開くメディアから、設定の出力で開き直します」。
- 実装担当は、レーン喪失の既存の経路で合流できない理由が見つかったら、設計担当へ返す。

### 9.4 まれな失敗の割り切り (CLAUDE.md)

`Pending` の 5 秒超過、`audio-device` スレッドの panic・切断、COM の初期化失敗、描画スレッドの異常は、ログ + トースト
「音声を出力できません」で終える (`NoAudio` に確定、または §9.3 の喪失)。再試行・多段の戻り・回復の仕組みは作らない。
`audio-device` スレッドが死んだら、以後のメディアは音なし (再起動で戻る)。

### 9.5 音が無いときの時計を、映像フレームで先へ進めない (2026-12-17、サブ PC の確認の 2)

- 症状 (サブ PC の Claude が見た、ログ): 出力を失った動画、または開いた時点で機器が見つからない動画を ♪ で音声表示にすると、
  再生の位置が約 1.4 秒で最後まで進んで終わる。
- 原因 (コードとログ。2026-12-17 の設計レビュー r-polled P2-4 で経路を正した): 音が無いとき (`is_audio_active() == false`)、映像フレームを
  表示・保持した側が時計をそのフレームの時刻へ合わせ直す (`set_fallback_anchor`)。条件の `clock::pts_clears_seek_override` は「フレームが
  今より 0.75 秒以上前でなければよい」なので、**今より先のフレームでも時計を先へ進める**。
  - 実際に先へ進めているのは、♪ の音声表示で **presenter が隠れているときの native の経路**: `drain_hidden_available_frames` が届いている
    フレームを全部受け取って一番新しいものを選び (時刻を見ない)、`publish_native_frame_readiness` (`video/mod.rs` 7103 行付近) が
    `set_fallback_anchor` を呼ぶ。デコーダは時計より通常 0.30 秒 (条件によって最大 0.60 秒) 先まで作る (`decoder.rs` 5497・5704〜5711 行付近)
    ので、時計がそのフレームへ進む → デコーダがさらに先を作る、が繰り返される (ログ perf-G1 では、時計がフレームの時刻の約 33 ms 手前に
    張り付き、実時間の約 40 倍で進んだ。隠れた保持が 1 秒に約 657 回、Present は 0 回)。
  - presenter が見えているときは、表示の時刻 (今 + `DISPLAY_LEAD_TOLERANCE_SECS`) になってからフレームを選ぶので先へ進まない (その serial の
    最初のフレームと、シーク中の最初のフレームだけは時刻の前でも表示する。`frame_selection.rs` 75〜91 行付近)。`tick` の GPU・CPU の
    2 か所 (native の出力が無いときの経路) も、シーク中を除けば先のフレームを待たせるので、今の症状の経路ではない。
  - `set_fallback_anchor` の説明は「シークの後の待ちを解く前に呼ぶ」で、先へ進める用途は書かれていない。
- 直し方: **fallback anchor を書いてよいかの判定**を `clock` に 1 つの関数として置き、`set_fallback_anchor` を呼ぶ 3 か所 (native の
  `publish_native_frame_readiness`、`tick` の GPU・CPU) がその関数を使う。`pts_clears_seek_override` そのものは変えず、
  `FirstFrameReady`・コマ送り・停止中のシーク・音声側の override の解除の条件には混ぜない。
  ```
  fallback_anchor_allowed(pts, now, seeking, first_of_serial)
      = pts_clears_seek_override(pts, now)
        && (seeking || first_of_serial || pts <= now + DISPLAY_LEAD_TOLERANCE_SECS)
  ```
  - **シークの待ちの最中は今のまま** (前方シークで keyframe が先へ飛ぶ場合の「先へは無制限」も今のまま)。
  - **その serial で最初に表示 (保持) するフレームも今のまま** (r-polled r2 P3-1。`first_of_serial` は、`tick` では
    `self.first_frame_event_last_epoch != Some(frame.seek_serial)` を `latest_renderable` を取り出した直後に 1 回求める。native では
    `FirstFrameReady` の送信待ちを最初と数えないよう、送信の前に `first_frame_event_last_epoch != Some(serial)` かつ
    `pending_first_frame_event` が同じ serial でないことで求める。`last_seen_seek_serial`・`displayed_frame_seq`・`gpu_latest` は使わない)。開いた直後の最初のフレームの時刻が時計より先 (音声トラックの無い動画で
    先頭のフレームが 0 秒でないなど) のとき、今は時計をそこへ合わせている。これを止めると先頭で止まって見え得るので残す。
  - それ以外で今より先のフレームでは合わせ直さない。今より前 (0.75 秒以内) のフレームで合わせ直す (時計を少し戻す) のは今のまま。
  - 報告の時点の案 (「シークの直後だけにする」) から、戻す向きと最初のフレームを残す形に絞った。理由: 今の音の無い再生 (音声トラックの
    無い動画、出力機器の無い PC) では、遅れて表示したフレームで時計を少し戻すことが毎フレーム起きており (サブ PC のログで実時間の
    0.996〜0.999 倍)、重い動画では表示の遅れに合わせて遅くなる向きに働いている。これを外すとリリース済みの再生の挙動 (重い動画で
    遅くなる代わりにコマを落とす) が変わる。先へ進める向きだけを止めれば、症状は消え、リリース済みの経路は変わらない。
- 直した後に残る小さな差 (割り切り。♪ の音声表示・トレイ常駐などで presenter が隠れている間): 隠れた presenter は今までどおり届いたフレームを全部受け取って一番新しいものを保持するので
  (デコーダを EOF まで進めるための作り、`video/mod.rs` 11006 行付近の説明)、音が無いと保持するフレームは時計より最大で先読みの分
  (通常の目安で 0.3〜0.6 秒。再生速度などで変わる) 先になる。(a) ♪ から映像の表示へ戻ったとき、保持していたフレームが最初に出て、時計が追いつくまで最大で先読みの分だけ
  止まって見え得る。(b) 隠れたまま末尾へ着くと、デコーダが先に EOF へ着くので、再生の終わりが最大で先読みの分だけ早まり得る。どちらも
  音が無く映像を見ていない ♪ の表示の中の差で、今 (時計が実時間の約 40 倍で最後まで進む) より小さい。隠れた presenter の受け取り方を
  変える (時刻まで待たせる) のは、デコーダを EOF まで進める今の作りに触れるので、この項目ではしない。
- 同じ経路は v6.3.0 にもある (出力機器が 1 つも無い PC での ♪ でも起きる見込み、未確認)。§1.1114 で、保存した機器が無い・再生中に
  失ったときに音なしで続けるようになり、起きやすくなった。
- リリース済みの挙動が変わる範囲: 音が無いとき、シークの待ちの外で、その serial の最初でないフレームが今より先に表示・保持されたとき、
  時計がそこへ進まなくなることだけ。
  - 変わらない: 音のある再生 (時計は音で進み、この判定を通らない)。見えている presenter の音の無い再生 (表示の時刻にしか選ばない)。
    開いた直後の最初のフレーム。シークの後の待ちの解き方。遅れたフレームで時計を戻すこと。コマ送り。
- テスト (§14.1 に追加):
  - 判定の関数の表 (シーク中・最初のフレーム・それ以外 × 先・ちょうど・前・0.75 秒より前)。
  - 隠れた presenter の実際の `publish_native_frame_readiness` に、先のフレームを続けて渡しても時計が実時間で進むこと。音を失った後と、
    最初から音が無い場合の両方。通知先が満杯で `FirstFrameReady` が送信待ちの間に同じ serial の先のフレームを渡しても、最初の例外が
    繰り返されないこと。
  - 隠れている間も `FirstFrameReady` が出て、シークの待ちが解けること。
  - 音声トラックの無い動画を開いた直後、最初のフレームの時刻が時計より先なら今どおり合わせ直すこと。
  - 見えている presenter と `tick` の経路で、遅れたフレームで時計を戻すことが今どおりであること。音のある時計は変わらないこと。

実装の対応 (2026-12-17、未実行): `clock::fallback_anchor_allowed` を指定の 3 か所の anchor 更新分岐で使用。
通知が満杯の native presenter と、最初から音なし・音声喪失後・遅れたフレーム・音ありを本番関数で検査するテストを追加。

**§1.1362 の変更 (2026-12-28)**: 今より前のフレームで時計を戻すのを、**デコードが間に合っていない時だけ**にした。上の「毎フレーム起きており」は、
画面の更新を待った時間を毎回捨てることでもあり、音の無い動画は「画面の更新回数 ÷ 動画の fps」倍より速くならなかった (サブ PC2 の Claude の計測、RDP・30 fps: x2 で 1.065 倍)。
- 判定は `fallback_anchor_allowed` の `decoder_ahead` 1 つ。表示するフレームを**選んだ直後**に、先のフレームが待ち行列に残っていれば、デコーダは時計より先を作れているので戻さない。
  選択は表示の時刻が来たフレームを全部取るので、待ち行列に残っているのは必ず先のフレームになる。待ちの後に見ると、遅いデコーダでも次の 1 枚が届いてしまうので使わない。
  待ち行列の上限 (8 枚) で受け口に残ったフレームは、時刻が分からないので数えない (遅れたフレームを「先」と見ると、時計だけが進み続ける)。1 回の表示で 8 枚を超える速さ (120 fps の x3 を 32 Hz で出すなど) は、今までより速いが指定の速さには届かないことがある。
- 保つもの: シークの待ち・その serial の最初のフレーム・先へ進めない規則・0.75 秒の制限・音のある時計。重い動画では次が届いていないので、今までどおり遅れに合わせて戻る。
  隠れた presenter は届いた分を全部受け取って先が残らないので、今までどおり (`false` を渡す)。
- 変わるもの: 画面の更新より多い fps (または速い再生) の音の無い動画は、時計が実時間で進み、出せないフレームを落とす。音のある動画と同じ動き (K1)。

### 9.6 音楽の画面の失敗の表示でも、上のバーを描く (2026-12-17、サブ PC の確認の 4)

- 症状 (サブ PC の Claude が見た): 音声ファイルの再生中に出力を失うと、全画面に「音声を再生できません: …」の文字だけが出て、
  上端・下端にマウスを置いても操作バーと × が出ない。
- 原因 (コード): 音楽の画面の描画 (`ui_fullscreen.rs` の音楽の画面、`player.error()` がある分岐) は中央に失敗の文を描いて
  そのまま戻り、上のバー (`draw_music_top_chrome`) も下のバーも描かない。§9.3 の「音声だけのメディアは出力を失うと止めて失敗にする」で、
  この分岐に入る入口が増えた。分岐そのものは v6.3.0 と同じ (壊れた音声ファイルなどでもバーが出ない見込み、未確認)。
- 直し方: 失敗の分岐でも、**上のバーを同じ描画で描き、題名と × (閉じる) だけを出す**。下のバー (再生・シーク) と上のバーのほかの
  ボタン (mIV Sound・音量の正規化など) は出さない (止まった player に向けた操作になるため)。既存の `MusicChromeViewState` の表示の印で
  表せる (r-polled P3-3): `show_close` だけ真、`show_window_toggle`・`show_side_panel_mode`・`show_back_to_video`・`show_vst`・
  `show_row_stepper` は偽、`interactive` は真、`show_overflow` は偽。× は `music_view_close_requested` を立て、通常の × と同じ `close_fs` に
  合流する。上のバーは通常の音楽の画面と同じく常に出す。正規化のスキャン中に失敗したときに入力の lock を解く今の処理は保つ。
  既存の描画の状態で「題名と × だけ」を表せないと分かったら、全部のボタンを出す形にはせず設計担当へ返す。
- リリース済みの挙動が変わる範囲: 音楽の画面の失敗の表示 (壊れた音声ファイル・デコードの終了・出力の喪失) に、題名と × の上のバーが
  出るようになることだけ。中央の失敗の文、Esc で閉じる動き、通常の (失敗でない) 音楽の画面は変わらない。動画→音声モードの
  失敗の表示も同じ分岐なので同じく上のバーが出る。
- テスト (§14.1 に追加): 失敗の状態で上のバーの × と題名が描かれ、× で閉じる経路を通ること。ほかのボタンと下のバーが出ないこと。
  正規化のスキャン中の失敗でも同じで、入力の lock が解けること。動画→音声モードの失敗でも同じ。失敗でない音楽の画面の既存の
  スナップショットが変わらないこと。

実装の対応 (2026-12-17、未実行): 題名・色・矩形は通常分岐の既存変数を共用し、
`active_music_chrome_view_state` の写しへ `restrict_to_error_controls` を適用して `draw_music_top_chrome` を呼ぶ。
通常の音楽画面の renderer・スナップショットは変更していない。`music_error_top_chrome_snapshot` の PNG 生成・目視と
既存 PNG の比較は設計担当が行う。実際の音楽画面の失敗・スキャン解除・動画の音声表示・閉じる経路の headless テストを追加。

## 10. 同時に複数の player

- 同じ viewer context の中では、旧 player を外してから新 player を作る (§2.1。r1 で全経路を確認)。新しい形では、旧 player の
  `Release` が FIFO で新 player の `Open` より先に入るので、同じ機器を排他・ASIO で取り直せる。
- 別の viewer context・Remote の headless は同時に生き得る。規則は 1 つ: **先に持っている stream を止めない。他の player に
  触らない。後から来た `Open` を次の表で決める**。調停の鍵は、WASAPI は endpoint ID、ASIO はプロセスに 1 つのドライバ。
  ASIO と WASAPI の間で同じ物理機器かは推測しない。

| 先に持っているもの | 後から求めるもの | 結果 |
| --- | --- | --- |
| endpoint X の排他 | X の排他・共有 | 音なし + トースト「ほかの画面で <機器名> を排他で再生中のため、音声を出せません」 |
| endpoint X の共有 (mIV の別の player・headless、1 本以上) | X の排他 | **排他の初期化を試さず** X の共有で開く (r2 P2-4: Windows の「排他モードのアプリケーションを優先する」で mIV 自身の共有 stream を奪わないため)。トーストは §9.1 の排他を使えない行と同じ (理由「mIV のほかの画面が共有で使用中」) |
| endpoint X の共有 | X の共有 | 通常どおり開く (共有どうしは並べられる) |
| ASIO ドライバ A | ASIO A | 音なし + トースト「ほかの画面で ASIO <A> を使用中です」(1 つのドライバで 2 本の stream は開かない) |
| ASIO ドライバ A | ASIO B | 音なし + トースト「ほかの画面で ASIO <A> を使用中のため、<B> を使えません」 |
| 何かを持っている | 別の endpoint・別の方式 | 通常どおり §9.1 |

- 台帳は endpoint ごとに共有の本数と排他の有無を数える。共有が複数ある間は、1 本が閉じても排他を許さない。
- Remote headless の失敗はトーストを出さず、ログだけ (§9.2)。
- 一時停止中の別窓の player も D5 で機器を持ち続ける (Q2 で利用者に確認)。
- context の移管 (`src/app/viewer_context_registry.rs` 7088〜7135 行付近) で player が動いても、同じ player が要求を持ち続け、
  出力を開き直さない。detached viewer の述語・viewport 経路には触らない (CLAUDE.md の凍結ルール)。触る必要が出たら止めて
  設計担当へ返す。

## 11. UI の応答性と計装

- UI スレッドから外れるもの: 機器を開く・閉じる (今は `VideoPlayer::open` と `Drop` で UI 同期)、既定機器のレートの問い合わせ
  (今は `VideoPlayer::open` で UI 同期)、機器一覧、ASIO の読み込み。UI は要求を作る・送るだけで待たない。
- 出力の確定待ちは demux スレッド (§5.3)。`video-demux` は `decoder.rs` 2260〜2277 行で spawn されるので、初回 audio setup の前で
  待つ限り UI から同期に到達しない (r1 で確認)。
- 起動時の warm-up (共有のときだけ) は、今と同じく別の短命スレッドで行い、service の FIFO に入れない (150 ms の sleep で最初の
  `Open` を遅らせない)。排他・ASIO のときは行わない。開始の位置は設定の確定の後 (§5.1。今は `lib.rs` 1807 行で設定の読み込みより前)。
- render (callback) は今も `AudioBuffer` の `Mutex` を取る。service・描画スレッドは、機器の操作 (開く・閉じる・形式の問い合わせ)
  の間にこの lock を持たない。
- perf event (`cat = "audio_out"`): `device_request` (要求の作成・待ち行列の待ち時間)、`device_open` (backend・機器・レート・形式・
  所要 ms・成否・戻りの理由)、`output_ready` (要求から確定までの ms)、`output_revoke` (失効から物理的な解放までの ms と、§1.1351 の流し切りの ms・結果・破棄の ms)、
  `device_lost` (理由)、`asio_reset` (同じレートで付け直したか)、`enumerate` (件数・ms)、各 stream の最初と最後の実サンプル消費の
  時刻 (曲間の無音を測る)。今の `stream_open` / `stream_end` と、`src/app/native_video.rs` 1963 行付近の `emit_audio_output_binding`
  (stream ID が未確定だと記録しない) は、非同期になっても同じ要求 ID で対応付けられるようにする。
- 通知 (列挙の結果・出力の失敗・喪失) は、要求に添えた返信口と UI の起床で届け、閉じた画面の通知を次の画面へ誤配しない。
- `ui-responsiveness.md` §4 に 1 段落を足す (実装と同時)。

## 12. 永続データ

- `Settings` のキー追加だけ (§6.1)。リリース済みの設定ストアだが、追加のキーは `serde(default)` で既定が今の挙動になるので、
  移行は要らない。既存のキーの意味は変えない。`settings_transfer.rs` の分類に追加する。

## 13. 利用者への質問 (統括の推奨つき) と回答

**回答 (2026-12-16、統括経由)**: Q1 A、Q2 A、Q3 A (独自ライセンス)、Q4 A、Q5 推奨どおり、Q6 A、Q7 A、Q9 推奨どおり。
**Q8 は利用者の案に決定**: 「mIV側のサンプルレートの切り替えは頻繁にやるものではありませんので、ｍIVで変更した場合、ｍIV再起動したら
反映されます、というかたちにして、次の曲からかえるのをやめるとシンプルにできるでしょうか？」(2026-12-16)。出力のレートは起動の
ときに 1 つに決め、出力も mIV Sound もそのレートで動かす。設定の変更は再起動で反映 (§8)。下の各問は記録として残す。

- **Q1 出力のレート** (排他・ASIO):
  - A (推奨): 設定で 1 つ決める (排他は既定 = 機器の既定、ASIO は指定)。どのメディアもそのレートで出し、違うレートの音源は
    mIV が変換する。mIV Sound・Remote はそのレートで動き続ける。stream は今と同じくメディアごとに開く。
  - B: 元の音のレートへ曲ごとに合わせる (44.1 kHz の音源は 44.1 kHz で出す)。mIV Sound を曲ごとに作り直す仕組み (実行中の
    EffeTune の状態の受け渡しを含む、今は無い)、Remote・別窓との調停が要る。見積もり +2 週間以上。A の後から足せる
    (出力の確定値がレートを運ぶ構造なので)。
- **Q2 機器を握る時間** (排他・ASIO):
  - A (推奨): メディアを開いている間 (一時停止中・タイル表示・別窓でも握る)。閉じたら放す。曲送りで開き直すので、曲間に短い
    無音が入り得る (長さは実機で測る。今は未計測)。
  - B: 再生中だけ握る (一時停止で放し、再開時に開き直す。その間に他のアプリが使っていたら、Q6 の規則で戻る)。
  - C: A に加え、閉じた後も数秒は放さない (曲間の無音を短くする。タイマーの状態が増える)。**2026-12-30 に利用者がこの形 (3 秒) に改めた** (D5)。
- **Q3 ASIO SDK の許諾** (§15):
  - A (推奨): Steinberg の独自ライセンス (無料、個人で結べる)。利用者が契約書に署名して Steinberg へ送り、**Steinberg の署名入りの
    契約書が戻ってから** ASIO 対応版を配布する (試用版も配布にあたる)。戻るまでの日数がわからない (返事が遅いという書き込みがある)
    ので、早めの送付を勧める。v6.4 までに戻らなかった場合の扱いは、2026-12-16 に利用者が「ASIO だけ後の版」に決めた (§1)。
  - B: GPLv3。署名は要らないが、ASIO のコードを本体 exe に組み込むと、本体の配布条件に GPLv3 が絡む。UnRAR (GPL と両立しないと
    される) と Store 配布との整理が要る。別 exe に分ける案は設計が大きく変わる。推奨しない。
  - どちらでも、2.3.5 の契約書と Usage Guidelines (SDK の zip の中の PDF) を利用者が読む必要がある (エージェントは取得しない)。
- **Q4 設定を変えたとき、再生中のメディア**:
  - A (推奨): 次に開くメディアから効く。再生中のものは今の出力のまま。
  - B: 確定した時点で再生中のメディアを今の位置から開き直す (開き直しの経路を作る)。
- **Q5 ASIO の表示**: Steinberg の FAQ の表示文「ASIO is a registered trademark of Steinberg Media Technologies GmbH」を、製品ページ・
  マニュアル・アプリ内 (環境設定の ASIO の段の下と、ライセンス表示) に置く案。正確な文言・場所の義務は 2.3.5 の契約書で確かめる
  (未確認)。ロゴは使わない (推奨)。
- **Q6 選んだ出力が使えないとき**:
  - A (推奨): 別の機器へは自動で出さない。排他を使えないときだけ同じ機器の共有で鳴らす (このときは Windows のミキサーを通る。
    知らせる)。それ以外 (機器が見つからない・ASIO を使えない) は音なし (映像は続く) + 通知。
  - B: Windows の既定の機器 (共有) で鳴らす (ヘッドホンのつもりがスピーカーから鳴ることがある)。
- **Q7 ASIO ドライバの設定画面**: A (推奨): mIV からは開かない。機器側の方法 (付属の設定アプリ、ASIO4ALL はタスクトレイ、FlexASIO は
  設定ファイル) をマニュアルで案内する。設定画面が閉じるまで戻らないドライバで出力の処理が止まるため。B: 開くボタンを置く
  (`asio-sys` への binding の追加と、開いている間の扱いの設計が要る)。
- **Q8 出力レートを変えたときの mIV Sound** (「mIV の処理はそのまま通す」の例外) **→ 回答: A・B とも採らない。レートの設定は再起動で反映し、実行中は出力も mIV Sound も起動時のレートで動かす (上の利用者の言葉、§8)**:
  - A (推奨): mIV Sound は起動時の設定のレートで動き続ける。設定のレートを変えたら、次の起動まで、レートの違うメディアでは mIV Sound を
    通さない (知らせる。音量・正規化・安全リミッタ・再生速度は効く)。排他を使えず共有へ戻ってレートが違ったときも、そのメディアでは
    通さない (再起動しても、その機器が排他で使えない間は同じ)。
  - B: その場で作り直す (実行中の EffeTune の状態の受け渡しの新設、別窓・Remote が使用中の調停。+1 週間以上)。
- **Q9 機器の設定アプリでレートを変えたとき** (ASIO): 再生中のメディアの音はそこで終わり (映像は続く)、次のメディアから今の動作レート R で
  開き直す (推奨。D6。r5 P2-1 で「設定のレート」を R に訂正)。同じレートでバッファの大きさだけ変えた場合は、stream を作り直して同じメディアの再生を続ける (D7。作り直しの
  間に短い無音が入り得る)。

## 14. 確認の計画

### 14.1 自動テスト (実装担当)

- 形式の選択 (候補の順と `IsFormatSupported` の結果の表から選ぶ純粋関数、`WAVEFORMATEX` だけ通る機器を含む)。
- f32 → int16 / int24 packed / 24-in-32 / int32 の変換 (clamp・左寄せ・ディザの種固定で値を照合)。
- alignment の再初期化の手順 (fake の client で)。
- service の FIFO と失効: `FakeBackend` で
  - service を止めた (別の要求を処理中にした) 状態で `Drop` しても、`Release` が未処理のまま旧 source から新しい音・PTS の更新が出ない。
  - `Open` A → B → C の連打で、遅れて成功した A・B が鳴らず機器を持たず、C の出力を変えない。
  - 「旧 `Release` → 新 `Open`」の順。§10 の表の各行。
- 出力要求: `Pending` 中の seek・pause・close、5 秒超過、確定の一度だけ、`NotRequested` のまま音声トラック無しで `NoAudio`。
  `InfoReceived` の `has_audio_effective`・トラック選択・DSP 取得・EOF の判定が `Ready` で決まる (handler-level)。
- 初期出力失敗: 動画は壁時計で再生、音声だけは失敗の表示、Buffering が残らない。
- 出力喪失: Playing・Paused・Seeking・Buffering・EOS drain・トラック切替中・音声キュー満杯・engine event 満杯のそれぞれで、既存の
  レーン喪失と同じ終わり方になる。back-pressure で demux が止まらない。既存の `decoder.rs` 11106〜11129・11273〜11489 行付近の
  レーン喪失テストと、`audio.rs` 4608 行付近・`video/mod.rs` 17801〜17917 行付近の EOS・loop テストを拡張する。
- §8 (r5):
  - 起動時の R の決め方 (共有・排他の既定・排他の指定・ASIO・問い合わせの失敗で 48 kHz) と、R が一度だけ確定し以後変わらないこと。
  - 設定 (レート・方式・機器) を変えても、次に開くメディアが R で開く。共有の要求に R が載り、排他は R の形式だけを試し、ASIO は R を求める。
  - bridge を読み込むすべての経路 (VST3 の起動時・chain rebuild・EffeTune の読み込み) が R で読み込む。機器へ問い合わせる経路が残らない。
  - 排他で R を受けない機器 → 同じ機器の共有 (R) で、mIV Sound を通して再生する。ASIO で R を受けない → 音なし + 通知 (`NoAudio`)。
    その player は DSP を取得せず、他の player の bridge・所有権に作用しない (r5 P3-6)。
  - 環境設定: R の表示、次の起動で決まるレートが違うときの「再起動すると反映されます」。編集 → OK → 保存 → 表示まで通し。
  - ASIO のリセットでドライバのレートが R と違う → そのメディアの音が終わり (§9.3)、次の `Open` が R を求める。
- D7: 同じレートのリセットで同じ source が付け直され、PTS が戻らない。旧世代の遅延通知が新しい世代を止めない。失効済みの source は
  付け直さない。レートが変わっていれば §9.3。
- 複数 context: 一方の `Release`・喪失・リセットが、他方の時計・キュー・DSP 所有権に作用しない。
- r2 で足したもの:
  - callback の失効の競合: lock の取得の直前・lock の待ち・取り出しの後のそれぞれで失効させ、失効の後に始まった取り出しが無い。
  - 出力の確定の後の audio setup の失敗: 物理 stream を放し、映像だけで続く。DSP 所有権を取らない。
  - metadata と readiness の逆順: `FirstFrameReady` が `InfoReceived(has_audio=false)` より先でも Playing / Paused に着く。
    `AudioInactive` の先行、pre-info seek、音声だけの再生も。
  - 初回の info と出力の喪失が同時: 音声だけでは出力の喪失の理由が残り、worker が終わる。
  - 喪失の待ちの解除: 上の表の各待ち (packet 待ち・pause の park・control の満杯・映像 packet の送信待ち・EOS の送信待ち) から抜ける。
  - shutdown が入力の切断と同じ後始末を通る。
  - DSP の初回の取得: `Pending` の間の autoplay・pause・seek を保ち、確定の後で必要なときだけ handoff。通せる段 (有効・スロットあり) が無ければ reserve しない。
  - 起動の順: 動作レート R (`ResolveRunningRate`) の確定を遅らせても UI が動き、プラグインの読み込みと最初の Open が互いを待たない。
  - headless の出力の失敗: 映像つきと音声だけの両方で、`opened_audio_stream_index` を保ち、`remote_stream_start_inputs()` の取得まで届く (r3 P2-1)。
    音声だけのファイルで `Ready → Lost` が metadata の採用より先に起きる順も (r5 P2-2)。
  - 時計の書き戻し: 実サンプルの取り出しの後に `Lost` → Wall anchor の設定 → 旧 callback の残りが動いても、Audio anchor を書き戻さない (r3 P2-2)。
  - DSP 取得待ちの間の `Lost`: 映像ありは待っていた再生の意図で dry に続く、pause 済みなら再開しない、音声だけは terminal failure (r3 P2-3)。
  - readiness の逆順: `BufferReady → FirstFrameReady → InfoReceived`、音声だけの `BufferReady → InfoReceived` で latch が残る (r3 P3-4)。
  - DSP の通常経路: `Ready` の時点で未読み込みの段が、再生中に読み込み・有効化されると通る (r3 P3-3)。
  - 共有 → 排他: 自分の共有 stream がある endpoint では、排他 backend の初期化を呼ばない。
  - ASIO A・B: B を選んだとき A を一度も読み込まない。作り直しの失敗はレーン喪失へ合流。
  - 音声だけの terminal failure: `first_tick_keeps_audio_only_terminal_reason_when_info_is_also_ready()` を 2 つの理由で。
  - 依存: `asio-output` 有効の依存グラフに `cpal` の `asio` feature と registry の `asio-sys` が無い (§15)。
- 設定: 環境設定で選ぶ → OK → 保存 → 方式・機器は次の `Open` の要求に載り、レートは載らず R のまま (次の起動の `ResolveRunningRate` で
  使われる)、まで通し (メモリ「新設定は編集→OK→効果まで通しで」)。
  `settings_transfer` の分類のテスト。UI のスナップショット (新しい段)。
- ビルド: `asio-output` 無効で今までどおり通る。有効で `CPAL_ASIO_DIR` が無い・中身が足りないときは、通信も一時ディレクトリの参照もせず
  止まる (§15)。

### 14.2 実機 (サブ PC の担当へ依頼。エージェントはメイン PC で製品を起動しない)

- サブ PC (ASIO の機器 1 台) とサブ PC2 (ノート PC、WASAPI 排他) で、試験用の data-dir の portable ビルドを使う。ASIO の
  ビルドには SDK が要るので、配る試験ビルドは契約・SDK の置き場所が決まってから (Q3)。
- 共有で、再生中に Windows 側の形式 (レート) を変えたときは、次の 3 つのどれかを区別して記録する (r5 P2-3。cpal 0.18.2 の WASAPI は
  イベントを無期限に待つので、機器の再設定で必ず error callback が届くとはソースだけでは言えない):
  1. R の stream が続き、Windows が変換して鳴る。 2. エラーが届き、§9.3 に合流する。 3. callback が止まり、エラーも届かず、音声の
  キューが詰まる。3 が実機で確かめられたら、共有の backend の喪失の検出を足すかを設計担当が検討する (今は監視の仕組みを足さない)。
- シナリオ (案): 共有の既定 / 共有の機器指定 / 排他 (既定レート・44.1・96) / ASIO (レート 2 種) のそれぞれで、動画・音声ファイル・
  動画→音声モードの再生、seek、一時停止、再生速度 1.5x、mIV Sound 有効、共有で Windows 側のレートを R と違えたとき (Windows が変換して鳴るか、再生中に変えたとき stream が喪失になるか続くか。§8.4・§8.5 の未確認の 2 点)、排他で R を受けない機器、ASIO で R を受けないレートを機器の設定アプリで選んだとき、レートの設定を変えて再起動したとき、曲送り (無音の長さを
  perf event で測る)、音声の無い動画、ほかのアプリ (ブラウザ等) が鳴っているときに排他で開く、別窓で 2 本、再生中に USB の機器を
  抜く、機器付属の設定アプリでバッファの大きさ・レートを変える。結果は情報欄の出力表示と perf event で見る。
- **cpal 0.16 → 0.18.2 の更新で変わり得ること** (実装レビュー r1 で Astra が挙げた差。統括が利用者かサブ PC へ渡す):
  1. 音と映像・表示位置のずれ: MV エディタの再生位置は、0.16 では書き込めるフレーム数から推定していたが、0.18.2 では書き込み済みの
     フレーム数・機器の時計・stream の遅延から求める。本体の動画の音ずれも合わせて見る。
  2. 負荷が高いときの音切れ: 0.16 は既定でスレッドの優先度を上げようとしたが、0.18.2 は `realtime` feature が無効なら上げない (mIV は
     無効)。重い処理 (AI のアップスケール・一覧のサムネイル生成) と同時に再生して、音切れが増えていないかを見る。
  3. VST3 host tester の Fixed(480) のバッファは、時間への換算が切り捨てから四捨五入に変わった (開発用の道具なので確認は任意)。
- メイン PC の ASIO 2 台の切り替えは、利用者が `build-dev.ps1` の版で確かめる (依頼する場合)。
- 音の質 (歪みが消えたか) は利用者の耳で確かめる項目として分ける。

## 15. ASIO SDK の規約 (2026-12-16 の Web 調査) とビルド

調査は HTML ページだけ。PDF・zip は取得していない。Steinberg の開発者ページ本体 (`/developers/` 等) は JavaScript で描画され本文を
読めなかったので、Steinberg 公式フォーラムの Steinberg 社員 (`steinbergers` グループ、モデレーター) の投稿と、第三者が公開している
SDK の写しの文書を主に使った。

- **二つの許諾**: 独自ライセンスと GPLv3 の二本立て。2025-10-15 の Steinberg のプレスリリース (PDF、未取得) を転載した記事:
  https://www.recordingmag.com/news/new-asio-open-source-license-paves-way-for-obs-partnership/
  — "a dual licensing model, which includes both proprietary and open-source licenses."
- **最新版**: ASIO SDK 2.3.5 (2026-12-10)。https://forums.steinberg.net/t/asio-2-3-5-sdk-released/1048398 —
  契約書と Usage Guidelines が更新されたとあるが、変更点は未確認。
- **独自ライセンスは配布前に契約を済ませる** (Steinberg 公式フォーラムの FAQ、2026-10-21):
  https://forums.steinberg.net/t/asio-sdk-proprietary-licensing-faq/1044024
  - "You should therefore complete the licensing process before distributing an ASIO-enabled build externally."
  - 無料の版も配布にあたる: "A free beta, demo, or trial distributed to the public is still a distributed product."
  - 社内の開発・試験は契約手続き中でもよい。
  - 署名した PDF を Steinberg の契約窓口 (FAQ に宛先あり) へ送り、Steinberg の署名入りが返送される。返事が遅いという利用者の
    書き込みがある (同スレッド、所要日数は不明)。
  - 無料: "The proprietary Steinberg ASIO SDK license is royalty-free."
  - 個人でよい: "You do not need to have a registered company."
  - 1 本の契約で複数の製品。小さな SDK 更新のたびの結び直しは通常不要。
  - 再生するアプリにも適用: "the proprietary ASIO licensing terms apply even if you are not developing an ASIO driver yourself."
  - 表示: "ASIO is a registered trademark of Steinberg Media Technologies GmbH" を製品サイト・文書・アプリの UI など該当するところに。
    ロゴは公式の素材と Usage Guidelines に従う (任意か必須かは未確認)。
  - 必須の認証は無い: "There is no standard mandatory paid ASIO product certification or approval process."
  - SDK の単体での再配布は不可: "the ASIO SDK itself must not be redistributed as a standalone SDK"
- **SDK 同梱のライセンス表示** (第三者の写し、2.3 系の古い版。2.3.5 の文面は未確認):
  https://github.com/jcelerier/asio-2/blob/master/LICENSE.txt — 独自ライセンスでの公開には Steinberg が署名した契約書が要る旨、
  または GPLv3。
- **GPLv3 の場合** (同じ写しの README に収録の FAQ): "Yes, if your product is released under GPLv3 License terms (including source
  code disclosure)." 商標の使用は任意。
- **SDK の取得**: `https://www.steinberg.net/asiosdk` はログインなしで zip (`ASIO-SDK_2.3.5_2026-12-10.zip`、大きさ不明) へ転送される
  (応答ヘッダで確認、zip は未取得)。
- **ビルド側** (`cpal` / `asio-sys`、Apache-2.0):
  - cpal 0.18.2 は `asio-sys` 0.4.0 に依存する (r1 で確認)。SDK の場所は環境変数 `CPAL_ASIO_DIR`。無ければ一時ディレクトリ、それも
    無ければ **build.rs が Steinberg から zip を自動で取得して展開する** (チェックサムなし、規約への同意の確認なし。0.2.6 と
    0.18.2 系の build.rs で確認: https://docs.rs/crate/asio-sys/0.2.6/source/build.rs 、
    https://github.com/RustAudio/cpal/blob/v0.18.2/asio-sys/build.rs#L238-L254)。
  - bindgen に LLVM/Clang (`LIBCLANG_PATH`) が要る。mIV は FFmpeg のために既に必須。
  - 2.3.5 で SDK のフォルダ構成が変わった ("reorganizes") とあり、`asio-sys` の build.rs が通るかは未確認。
  - `asio-sys` の README: "Users must comply with Steinberg's licensing terms."
- **mIV のビルドでの扱い (設計)**:
  - ASIO は本体 crate の cargo feature `asio-output` (案) で有効にする。**既定は無効** (開発機・Codex の sandbox・CI・`cargo test` は
    SDK 無しで今までどおり)。`--all-features` を使う経路が無いことを実装担当が確かめる。
  - **自動取得を起こさない**: 本体の build.rs や release wrapper の検査だけでは、依存 crate の build.rs が先に走る経路 (直接の
    `cargo check --features asio-output` 等) を防げない (r1 P1-7)。そこで `asio-sys` 0.4.0 に限定の patch を当てた crate
    (`crates/asio-sys-patched`) を作り、**本体 crate から path 依存で直接使う** (`asio-sys = { path = ..., optional = true }`、
    `asio-output` feature で有効)。`cpal` の `asio` feature は有効にしない (§7.4) ので、registry の `asio-sys` は依存グラフに入らない。
    `[patch.crates-io]` は使わない (r2 P2-6: patch は候補を足すだけで、依存更新で外れ得るため)。patch 版の build.rs は、
    **`CPAL_ASIO_DIR` (名前は patch 版で `MIV_ASIO_SDK_DIR` に変えてもよい) が無い・必要なファイルが無いときは、通信も一時ディレクトリの
    参照もせずに止める**。ダウンロードの処理は削る。変更点は `PATCHES.md` に書く (Apache-2.0 の改変の表示)。workspace では
    `crates/unrar-patched` と同じく member にしない扱いを検討する (実装担当が今の `Cargo.toml` の形に合わせる)。
  - 依存グラフの検査: テスト (または build script) で `cargo metadata` 相当を見て、`cpal` の `asio` feature が無いこと、`asio-sys` が
    patch 版の path だけであることを確かめる。`scripts/build-process-policy.ps1` は `--all-features` を許し、`build-release.ps1` は
    追加の引数を渡すので、SDK 未設定でこれらの経路がはっきり失敗することも確かめる。
  - 生成済みの binding・ライブラリを再利用する判定 (build.rs の既存の判定) が、SDK の版を変えたときに古いものを使わないかを確かめる。
  - SDK はリポジトリに入れない。ビルド機の決まった場所に利用者が置く (場所・バックアップの扱いは契約書の本文を読んでから決める。
    未確認事項)。
  - `scripts/build-dev.ps1` / `build-release.ps1` / `build-dist.ps1` で feature の有無を明示する。リリースの配布物に `asio-output` を
    入れるのは Q3 の契約が済んでから。`docs/native-dependencies.md` に手順を足す。
  - 第三者ライセンスの一覧 (about / ライセンス文書) に `cpal`・`asio-sys` と ASIO の表示を足す (Q5)。

**未確認で、利用者が読む必要があるもの** (zip の中の PDF。エージェントはダウンロードしない): 2.3.5 の
`Steinberg ASIO Licensing Agreement.pdf` と `Steinberg ASIO Usage Guidelines.pdf` (写しでの名前)。表示文の正確な文言、ロゴの扱い、
ビルド機・バックアップに置く写しの扱い、64 bit の規定。取得するなら統括経由で利用者の判断をもらう (取得元
`https://www.steinberg.net/asiosdk`、大きさ不明)。

### 15.1 ASIO の独自ライセンスの手順 (利用者が行う、Q3)

2026-12-16 に公開ページ (HTML) だけで確かめた手順。主な出どころは Steinberg 公式フォーラムの FAQ
(https://forums.steinberg.net/t/asio-sdk-proprietary-licensing-faq/1044024) と 2.3.5 の公開の投稿
(https://forums.steinberg.net/t/asio-2-3-5-sdk-released/1048398)。**エージェントは SDK・PDF を取得せず、契約・登録もしない**。
「未確認」は公開ページに書かれていないもの。

1. **SDK を取得する** (利用者): `https://www.steinberg.net/asiosdk` は、ログインなしで
   `https://download.steinberg.net/sdk_downloads/ASIO-SDK_2.3.5_2026-12-10.zip` へ転送される (応答ヘッダで確認)。大きさは未確認。
   取得の前に同意の画面があるかは未確認 (FAQ に書かれていない)。2.3.5 の投稿の「Download」の先
   (`https://www.steinberg.net/en/company/developers.html`) には SDK の本文が無い (2026-12-16 時点)。
2. **契約書と Usage Guidelines を読む** (利用者): FAQ は名前を「current Steinberg ASIO SDK Licensing Agreement」「ASIO Usage
   Guidelines」とだけ書き、zip の中の場所・ファイル名を書いていない。古い版の第三者の写しでは zip の中の
   `Steinberg ASIO Licensing Agreement.pdf` と `Steinberg ASIO Usage Guidelines.pdf`。2.3.5 は「update, reorganize and rework source
   code」で構成が変わり、契約書と Guidelines も更新された (2.3.5 の投稿) ので、名前・場所は zip を開いて確かめる (未確認)。
3. **契約書の欄を埋める** (FAQ の個人の例): 「Company / Organization / Individual」と「Represented by」に正式な氏名、「Title」に
   「Individual Developer」、住所、技術担当の連絡先 (欄の内容は契約書で確かめる。FAQ は名前を挙げていない)。製品名の登録は要らない
   (1 本の契約で同じ契約者の複数の製品)。会社名・屋号ではなく、責任を負う法的な主体 (個人なら本人) を書く。
4. **署名する**: 電子署名した PDF か、手書きで署名してスキャンした PDF。提出の前に、署名が PDF の中で見えること。
5. **送る**: PDF を `sdklicenseagreements@steinberg.de` へメールで送る (FAQ の、記入済みの契約書を受ける窓口。郵送の宛先は書かれて
   いない)。Steinberg から求められない限り、別の申請書・製品の登録は要らない。
6. **返送を待つ**: Steinberg が署名した契約書を返送する。所要日数は書かれていない (FAQ は時間がかかり得ると書く)。**送ってから 30 日の
   間は、問い合わせも送り直しもしない**。30 日を過ぎたら同じ宛先へ、氏名・(あれば) 会社名・送ったメールアドレス・送った日を書いて
   問い合わせる。
7. **返送を受け取るまで、ASIO 対応版を外へ配布しない**。無料のベータ・試用版も配布にあたる。自分の PC・サブ PC での開発と試験は、
   手続きの間でもよい (FAQ)。v6.4 は ASIO なしで出し、ASIO は返送の後の版で出す (2026-12-16 の利用者の決定、§1)。
8. **表示**: 「ASIO is a registered trademark of Steinberg Media Technologies GmbH」を、製品サイト・文書・アプリの UI など該当する
   ところに置く (Q5)。商標と ASIO Compatible Logo の使い方は契約書と Usage Guidelines に従う。ロゴの素材は SDK に含まれる (FAQ)。
   mIV はロゴを使わない予定 (Q5)。置き場所の細目は Usage Guidelines で確かめる (未確認)。
9. **費用**: 無い (FAQ: royalty-free。申請・SDK の取得・更新・製品ごと・販売数ごとの費用は挙げられていない)。必須の有料の認証も無い。
10. **SDK の扱い**: SDK を単体で再配布しない (FAQ)。リポジトリに入れない (§15)。ビルド機での置き場所・バックアップの扱いは、
    契約書を読んでから決める (未確認)。

**提出の記録** (2026-12-16): 利用者が SDK 2.3.5 の zip を取得し (同意の画面は無かった)、`C:\home\ASIOSDK` に展開した。zip の中の名前は
`Steinberg ASIO Licensing Agreement.pdf`・`Steinberg ASIO Usage Guidelines.pdf`・`Steinberg ASIO Logo Artwork/` (確認済み)。
利用者が個人 (Title `Individual Developer`) として記入・署名し、**2026-12-16 に `sdklicenseagreements@steinberg.de` へ送った**。
2027-01-15 までは問い合わせも送り直しもしない。Steinberg の署名入りの契約書が返るまで、ASIO 対応版を外へ配布しない。
Usage Guidelines を読んで、Q5 (ロゴを使わない) は成り立たないと分かった: ASIO を手動で有効にする製品は、ASIO を有効にする・設定する
ダイアログの全部に ASIO Compatible Logo を出す (1-f)。ASIO に触れる Web ページはページごとにロゴ (1-b・4)、文書・マニュアルにもロゴか
表示文 (1-c)、製品関連の資料で最初の「ASIO」に ® (15)。Q5 の見直しは統括経由で利用者に確認中。

**fork してビルドする人へ** (2026-12-16、統括経由で利用者と確認): ASIO を有効にしてビルドするには、各自が Steinberg から ASIO SDK を入手し、
Steinberg との契約 (ASIO SDK Licensing Agreement) を各自で結ぶ必要がある。このリポジトリには SDK も SDK から作ったもの (binding など) も
含まれず、SDK のパスを指定しないと ASIO 抜きでビルドされる。上流への配慮として確認した方針: SDK と SDK 由来の binding をリポジトリに
入れない、自動取得を外す、SDK のパスで ASIO を切り替える、fork には各自の SDK と契約が要ると書く (`docs/native-dependencies.md` にも同じ 1 行)。


## 16. 公開文書 (実装と同時に更新)

- マニュアル (`htdocs/mimageviewer/manual/` の動画・音声の設定の節): 出力方式・機器・レート・注意 (排他中は他のアプリの音が出ない、
  Windows の音量は機器によって効かない、mIV の処理はそのまま通る、使えないときは音を出さずに知らせる、ASIO の設定は機器付属の
  アプリで、サンプルレートの設定は mIV を再起動すると反映される。タスクトレイに常駐しているときはトレイのメニューの「終了」で終了してから
  起動する)。版固有の説明・実装用語は書かない (「WASAPI 排他」「ASIO」は機能名として書く)。
- 製品ページ (`htdocs/mimageviewer/index.html`): 音のカードに 1 文 (`python scripts/check_site_cards.py`)。ASIO の表示文 (Q5)。
- `privacy.html`: 通信は増えない (機器へ出すだけ)。設定が増えるだけで項目を足す必要は無い見込み (実装時に確かめる)。
- 設計文書: `video-architecture.md` (`audio.rs` 節・Remote 節)、`async-architecture.md` (スレッド表の「音声出力 warm-up」
  「動画音声 RT 出力」を `audio-device` と backend ごとに書き直す)、`ui-responsiveness.md` §4、`architecture-overview.md` の
  モジュール表、`native-dependencies.md` (ASIO SDK と patch)。
- UI 文言を変えたら `python scripts/check_ui_glyphs.py`。

## 17. 実装の段取り (案)

1. `cpal` を 0.18 系へ上げる (§6.2 の移行)。`AudioDeviceService` と `SharedCpal` で今と同じ動作 (開く時点の既定 endpoint の共有) を
   再現し、`AudioOutputRequest` (§5.3)・即時失効 (§5.4)・readiness の再評価 (§5.3)・出力喪失のレーン終了 (§9.3)・動作レート R (§8.1)・
   DSP の適用条件 (§8.2) に置き換える。ここで E1〜E3 が直る。**ここがいちばん大きく、共有モードを含む再生の土台を変えるので、独立実装
   レビューをここで 1 回受ける。**
2. 段 1: 機器の選択 (設定・環境設定の画面・`Enumerate`・ID での選択・§9.1 の「見つからない」・§10 の表)。
3. 段 2: `WasapiExclusive` (形式・変換・描画スレッド・戻り方・喪失)。
4. 段 3: `AsioDirect` (`asio-sys` の patch・feature・ドライバの時期・リセット)。
5. 文書・perf・ui-responsiveness・公開文書。

区切りごとにコミットし、1 の後と 2〜4 の後で独立実装レビューを受ける (区切り方は統括と相談)。段 1 の土台はテストの段階分けの
「共有の土台 (非同期・複数ウィンドウ) を変えるブランチ」に当たるので、lib 全件を流す。

**v6.4 の範囲 (2026-12-17)**: 1・2・3・5 だけ。4 (段 3、ASIO) は §1 の決定どおり ASIO の版でまとめて作る。SDK の無い環境で
`crates/asio-sys-patched` や `AsioDirect` を先に作っても、コンパイルも試験もできず、v6.4 の取り込みに試せないコードが入るため。
塊 C で足した中身の無い `asio-output` feature は、`--all-features` で動かない「ASIO」の選択肢を出すので v6.4 では外す。
設定の `AudioOutputMode::Asio` の値と、それを保存したまま隠す扱いは残す (ASIO の版で同じ値を使う)。ASIO の版では、§7.4・§15 の
とおり feature・patch 版の crate・依存グラフの検査を足す。

## 18. 経緯

- 2026-12-16: 利用者に届いた要望から起票 (§1.1114)。同日、mIV の処理は通す・2 ch 専用・段 1〜3 を v6.4 でそろえる、を利用者が決定。
  同日、本設計書の初版 (r1、設計担当)。
- 2026-12-16: 独立設計レビュー r1 (GPT-6.3 Astra / high) は REVISE。P1 7 件 (FIFO だけでは消音できない、出力要求の生成順と確定、
  出力喪失のレーン終了、D3 と DSP の作り直しの矛盾、DSP の適用条件と EffeTune の読み込み直し経路の不在、ASIO の FIFO 詰まりと
  設定画面の binding の不在、SDK の自動取得) と P2 7 件。r2 で、即時失効 (D11)、出力要求の単一の状態 (§5.3)、demux が出力を求める
  (D12)、レーン終了の要求 (§9.3)、mIV Sound のレートをプロセスの寿命で固定 (D10)、ASIO の一覧をレジストリだけ・設定画面を出さない
  (§7.4)、`asio-sys` の patch (§15)、別の機器へ自動で出さない (D13) に改めた。

- 2026-12-16: 再レビュー r2 は REVISE。P1 6 件 (`Ready` の後の終了を表せない、callback の失効の競合、metadata と readiness の順序、
  音声レーン終了を全 worker の待ちへ届ける構造、音声だけの terminal failure の文字列比較、`cpal` の ASIO が名前指定で取得できない) と
  P2 6 件。D10〜D13 の方針は支持された。r3 で、状態に `Lost` を足して遷移を定義 (§5.3)、失効を `AudioBuffer` の lock の中に置く (§5.4)、
  EngineActor が metadata の採用で readiness を評価し直す (§5.3)、閉じると全員を起こす通知口と各待ちの `select`・shutdown の後始末
  (§9.3)、失敗の種類を型で持つ (§9.3)、ASIO を `asio-sys` 直接の backend にする (§7.4)、`rate_ok` をメディアごとの定数にする (§8.2)、
  起動の順 (§5.1・§8.1)、`NoAudio` でも metadata を作る (§5.3)、共有 → 排他で初期化を試さない (§10)、`asio-sys` を path 依存で直接使う
  (§15)、Q6〜Q9 の文言、に改めた。
- 2026-12-16: 再レビュー r3 は **ACCEPT** (P1 なし)。P2 3 件 (Remote headless の音声だけのメディアの再生できる条件、失効の時計の書き込みを
  lock の中へ、DSP 取得待ちの `Lost` で再生の意図を引き継ぐ) と P3 7 件 (待ちの観測の実装の余地、pump の全終了経路の後始末、`rate_ok` は
  処理レートと比べる、latch を消さない再評価、`Lost` の理由の合流、ASIO の reset と callback の登録解除、共有の非終端エラー) を r3.1 で
  反映 (設計担当。再レビューは受けず、実装の 1 回目の独立レビューで確かめる)。Q8 は利用者の既決事項の例外なので、設計の ACCEPT とは
  別に利用者の承認が要る (r3 の指摘)。
- 2026-12-16: 利用者の回答 (§13) を受けて r4 (設計担当)。Q3 は独自ライセンス、Q1・Q2・Q4〜Q7・Q9 は推奨どおり。Q8 は推奨を採らず、
  D10 を「プロセスの寿命で固定し、違えば通さない」から「DSP の取得の中で stream のレートに作り直す」に置き換えた (§8)。今の部品
  (VST3 の chain rebuild、EffeTune の終了時の状態の保存と読み込み、所有権の調停の `resetting`) を組み合わせ、新しく作るのは
  EffeTune の `Running → Reloading` の遷移、作り直しの所有者 `MivSoundRebuild`、Remote の handoff の後のレートの読み直し、作り直しの
  間の Remote の待ちの延長。ASIO の契約の手順を §15.1 に足した。
- 2026-12-16: r4 の再レビュー (同じ会話、GPT-6.3 Astra / high) は **REVISE**。P1 6 件: 作り直し中の bridge の一時的な空状態で
  自分の取得要求が revoke される、後続のローカルの取得 (曲送り) が 2 秒で時間切れになり dry で始まる、EffeTune の終了用の final capture は
  読み込み直しに使えない (queue が止まる)、Remote は handoff の前に段と EffeTune の世代を確定していてレートの読み直しだけでは足りない、
  通常の終了で `quiesce_for_exit` が作り直しを待てず保存を飛ばす、VST3 の chain rebuild の世代は直列化の機構ではない。P2 6 件 (MCP の
  ロックと取り消しを終わらせるのは利用者への相談の対象、ほか)。レビューは「r4 は重すぎる」とし、**案 C** (mIV Sound の処理レートを
  固定し、出力の stream のレートと違うときだけ mIV Sound の後で mIV が変換する) を比べる案として示した。統括の指示 (作り直しが今の範囲で
  難しければ理由と代わりの案を添えて止める) により、r4 の修正は止めて利用者の判断を待つ。
- 2026-12-16: 利用者の新しい案 (§13 Q8) で r5 (設計担当)。出力のレートは起動のときに 1 つ (R) に決め、出力も mIV Sound も終了まで R で
  動かす。設定の変更は再起動で反映。r4 の作り直しも案 C も採らない。R と違う機器・レートは、共有なら Windows が変換する
  (`cpal` 0.18.2 が共有の出力に必ず `AUTOCONVERTPCM` を付けることを公開ソースで確認)、排他なら同じ機器の共有へ、ASIO なら音なし + 通知 (§8.4〜§8.6)。
  r4 の P1・P2 は作り直しの経路ごと無くなった (§8.7)。
- 2026-12-16: 再レビュー r5 は **ACCEPT** (P1 なし)。共有の自動変換 (cpal 0.18.2 と Microsoft の `AUTOCONVERTPCM` の仕様) と、bridge の
  読み込みの入口 3 か所を R に揃えれば E2 が再発しないことを確認された。r4 の P1・P2 はすべて解消と判定。P2 3 件 (D3 などに残っていた
  「レートは次のメディアから」の旧記述、Remote headless で `Ready` の直後の `Lost`、共有の喪失で error callback が届かない場合を実機で
  区別) と P3 6 件 (§5.6 の範囲、warm-up の機器とレート、Remote の 48 kHz の経路、ASIO の `SampleRateChanged` と reset の区別、
  トレイ常駐と次の起動の表示、ASIO の拒否の試験の期待値) を r5.1 で反映 (設計担当。再レビューは受けず、実装の 1 回目の独立レビューで
  確かめる)。
- 2026-12-16: 実装の準備で、本体だけを `cpal` 0.18.2 に上げると `cargo fetch` が失敗した (exit 101)。0.16 の依存の `alsa-sys` と
  0.18.2 の依存の `alsa-sys` 0.4.0 がどちらも `links = "alsa"` を持ち、同じワークスペースに 2 つ置けない (Windows でも依存の解決は
  対象を問わず行われる)。MV エディタ・VST3 host tester・music_lab はどれもワークスペースの member なので、統括の了承で 4 つとも
  0.18.2 に上げることにした (§6.2)。

- 2026-12-16: 利用者が ASIO の契約書を Steinberg へ送った後、返送の日数が読めないため、v6.4 は段 1・段 2 だけで出し、ASIO は返送の後の
  版で出すと決めた (「はい。ではv6.4はASIOなしで、ASIOは返答があり次第対応としたいとおもいます。」)。Usage Guidelines のロゴの対応 (Q5 の見直し) も ASIO の版で行う。

- 2026-12-17: 塊 A〜C の 1 回目の独立実装レビュー (Astra / high と agy) が REVISE。主な指摘は、出力を失った後の seek で Buffering に固着する順序 (P1)、
  demux が R を期限なしで待つ (両方が指摘、§8.1 を「待たない」に改めた)、失効した player が別の player の DSP の所有を奪う、`BufferReady` の
  通知で buffer の lock を持ったまま egui を起こす、など。Astra は cpal 0.18.2 の WASAPI `Device::id()` が `IMMDevice::GetId()` の
  戻り値 (COM の領域) を解放していないことも見つけた (`cpal-0.18.2/src/host/wasapi/device.rs` の `id()`。同じファイルの比較・ハッシュは
  `ComString` で解放している)。mIV 側は同じ機器の検索を 1 回にまとめて呼ぶ回数を減らす。cpal への報告・修正は依存の更新のときに検討する。

- 2026-12-17: 実装レビュー r2 (Astra) は REVISE (P2 4 件・P3 1 件。r1 の直し方が `SeekCompleted` で latch を丸ごと戻す・R を待つ間に古い VST3 の世代が
  プラグインを足せる、など)。r3 (df7905b79) で ACCEPT (塊 A〜C = §17 の 1 と 2)。残りの P3 1 件 (失効して読み込みを見送ったプラグインを startup が
  成功とログに書く) は塊 D で直す。関連テスト 7,316 件が成功、本体 lib の全件は 8fd186280 で 26,394 件が成功。
  df7905b79 でも本体 lib の全件 26,401 件が成功。

- 2026-12-17: 塊 D (§17 の 3、WASAPI 排他) を実装 (7e69f53d6・8fe89ab29)。関連テストは、見込んでいたスナップショット 4 件の更新を除いて
  7,365 件が成功。確認の途中で、MMCSS の登録の失敗を排他の失敗にしない (§7.2) と、v6.4 では段 3 を作らず中身の無い `asio-output`
  feature を外す (§17) と決めた。

- 2026-12-17: 塊 E (§17 の 5) を実装 (4ce9b39ad・06283a2f5)。環境設定の段の並び・検索の anchor・MMCSS の失敗を排他の失敗にしない・`asio-output` を外す・
  マニュアルと製品ページ (動画のカードの既存の紹介は削らず、音楽再生のカードに 1 文)。本体 lib の全件は 06283a2f5 で 26,426 件が成功。
- 2026-12-17: 塊 D・E の独立実装レビュー d1 (Astra / high と agy) が REVISE。Astra は P2 3 件 (COM の終了の後に COM のエラー情報を文字列化・解放する、
  int16 の意図した無音にディザが乗る、偽の backend のテストが本番の調停を通らない)・P3 3 件、agy は同じ所の P2 1 件と P3 4 件 (喪失の通知の分岐の重複、
  `S_FALSE` の誤認、未接続の保存機器から排他の既定レートを取る、など)。本番とテストが同じ調停を通るよう `connection.rs` に切り出した (0ef38ce20)。
  d2 (b5d2e5fd7) で ACCEPT (d1 の 11 件すべて解消)。残りの P3 1 件 (切り出しで `GetBuffer` が render より前に移った) は続けて直す。
- 2026-12-17: 利用者の実機確認 (master 079a69cd4) で、機器を選び直しても、その機器が排他で受けないサンプルレートが残る不具合が見つかった。別の機器で 48 kHz を選んで OK を押し、44.1 kHz だけを受ける機器へ戻しても 48 kHz のまま保存され、起動時はそれを機器に問い合わせずに R にしていた (再生は同じ機器の共有へ戻る)。判断を `offered_exclusive_rate` 1 つにまとめ、環境設定 (描画のたびに 1 か所で戻して 1 行で知らせる) と起動時の R の決定の両方が使う形に直した (ブランチ `claude/fix-1114-exclusive-rate`、c368ae7e3・edf9c030c)。独立実装レビュー f1 は Astra / high と agy が REVISE (知らせの文言が機器を戻すと誤り・共有でも残る、`resolve_with` のログの副作用、受けるレートの問い合わせの失敗で既定のレートも失う、マニュアルの文、OK・キャンセルのテスト)、f2 (Astra / high) で ACCEPT。関連テスト 218 件が成功。
- 2026-12-17: サブ PC の確認 (master 33be1d9d4、RME Babyface Pro) で 3 件が見つかり、利用者の決定「1.1114はその順で直して、v6.4にいれてください」で
  直す。(3) 排他の再生が 0.86 倍で進む → 排他の書き込みを空いている分を書き足す方式に改める (§7.2・§7.2.1。設計レビュー r-polled
  (Astra / high) の REVISE で、曲の末尾の保護・失効の残り音・周期とバッファ時間の分離・§9.5 の実際の経路を反映、2 回目で ACCEPT)。(2) 音が無いときの ♪ で位置が
  最後まで飛ぶ → 映像フレームで時計を先へ進めない (§9.5)。(4) 音楽の画面の失敗の表示で上のバーが出ない → 題名と × を描く (§9.6)。
  機器の ID がレートの変更で入れ替わる件は、名前で追わない (利用者の決定、バックログ §1.1114)。
- 2026-12-18: (3)(2)(4) を実装 (881ed9d68・1dcfd30e9、Codex gpt-6.1-sol / high)。独立実装レビュー p1 は Astra / high が REVISE (偽の機器のテストで書く長さが
  変わっていない、EOF の末尾のテストが 48 ms でも通る形、動画→音声モードのテストが音声ファイルの経路、毎 tick の状態の複製) と agy が ACCEPT (P3 3 件。
  「音名の色」のメニューが失敗の表示に残る件は v6.3.0 からのまれな組み合わせとして割り切った)、p2 (Astra / high) で ACCEPT。関連テスト 316 件が成功。
  実機の再生速度と音は未確認 (サブ PC の聞き比べ待ち)。master へは fdd172912 で取り込み。
- 2026-12-18: サブ PC の聞き比べ (Babyface Pro 44.1 kHz、前 = master 33be1d9d4、後 = master 0d9954c60)。利用者は前の排他を「ブザーのように濁る」、後の排他を
  「きれいなピー音」「なめらかになった」と聞いた。位置の進みとログの PTS の傾きは、前の排他が約 0.85・0.861、後の排他がほぼ 1.0・1.000 (サブ PC の Claude)。
  設計担当は Babyface 44.1 kHz の排他で濁りと遅れが直ったと判断した。後の共有の `audio_pts_jump` 73 件は、共有の経路が変わっておらず、前のビルドの共有でも
  同じ頻度 (約 9 件/秒、10.7 ms 以下) で出ていたので退行の兆しではない見込みとした。同じ日にログが届き、73 件は最大 10.5 ms (前のビルドの共有は最大 22.8 ms)、
  記録が短いのは前面から外れて全画面が閉じたため (リリース済みの処理、stream は普通に終了) と確かめた。後の排他は 1 秒に約 44,100 フレームを渡していた。
  Babyface は 40 ms を頼んだバッファを 80 ms (3,528 フレーム) にしたので、この機器では EOF の静かな時間が 128 ms、映像の先行は最大 80 ms 程度の見込み
  (§7.2.1 の 40 ms の見積もりより大きい)。動画の排他、48・96 kHz、ADAM、メイン PC の UCX II の排他は未確認。詳細はバックログ §1.1114。

## 19. r1 のレビューで確かめた、同じ viewer context の経路 (記録)

| 経路 | コード | 判定 (r1) |
| --- | --- | --- |
| 通常動画 | `app.rs` 88627〜88651・88744 | 他の player を除去してから構築。同じ index があれば再構築しない |
| 音声ファイル | `app.rs` 88782〜88811 | 同上 |
| 即時 native swap | `native_video.rs` 16282・16337〜16348 | 同じ index は早期 return。違えば旧 player を先に除去 |
| 遅延 native swap | `native_video.rs` 3556・3622〜3625・3640・4289 | 旧 player を除去し、native 出力だけを保持して後で構築 |
| タイル・通常 fast-swap 入口 | `native_video.rs` 16472・16587 | 同じ index は早期 return |
| 動画・音声モード・音楽の同じ項目の連続再生 | `app.rs` 108999・109150・109462 | 今の player を seek して再利用 |
| 音声モードの別項目への移動 | `app.rs` 109172〜109175、`native_video.rs` 3478・4301 | 既存の source swap に合流 |
| 通常 loop | `video/mod.rs` 15547〜15552・15786〜15794 | 新しい Open なし |
| Remote の置換 | `remote_ipc/ui.rs` 2335〜2341・1807〜1810 | 先行の Remote を取り消して構築。ローカルとは別の所有 |
