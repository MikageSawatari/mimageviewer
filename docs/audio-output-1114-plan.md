# 音声の出力先を選ぶ・WASAPI 排他・ASIO (§1.1114)

作成: 2026-12-16。状態: **設計中 (r2。独立設計レビュー r1 は REVISE、r2 の再レビュー待ち)。実装は利用者の回答と統括の指示を待つ**。
対象版: v6.4 (段 1〜3 をそろえて出す。利用者の決定、2026-12-16)。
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
  3. 段 1 (出力機器の選択)・段 2 (WASAPI 排他)・段 3 (ASIO) を **そろえて v6.4** で出す。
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
- **E3: 機器が消えても再生側は気づかない**。

E1 は §5.3、E2 は §8 (検査を足す。作り直しは再起動)、E3 は §9.3 で扱う。

## 3. 目標と範囲

- 段 1: 環境設定で **出力方式** と **出力機器** を選べる。方式は「Windows の共有 (今と同じ)」「WASAPI 排他」「ASIO」。
  共有の機器は「Windows の既定」または特定の機器。
- 段 2: WASAPI 排他。Windows のオーディオエンジンを通さず、mIV が作った 2 ch の音を機器の形式へ mIV が変換して直接送る。
- 段 3: ASIO。`cpal` の `asio` feature。ドライバの出力 1/2。
- 3 方式とも、mIV の処理の順序・内容は今と同じ (`run_pump` → `processed` → `fill_output`)。**方式が変えるのは
  `fill_output` が書いた f32 2 ch をどこへどう渡すかだけ**。
- 既定は「Windows の共有 / Windows の既定」。設定を変えない利用者の音の経路は今と同じ (出力を開く場所・時期の
  構造の変更 §5 は挙動を変えない変更として扱い、その差は §5.6 に書く)。

対象外 (理由):

- 2 ch を超える出力、ASIO の出力チャンネルの組の選択 (利用者の決定で 2 ch 専用、出力 1/2 固定)。
- 元の音のレートへ曲ごとに追従する出力 (§13 Q1。推奨案では出さない)。
- Windows の機器の抜き差し・既定の変更の通知 (`IMMNotificationClient`) による自動切替 (D4)。
- ASIO ドライバの設定画面を mIV から開くボタン (§13 Q7。推奨案では出さない)。
- 実行中の mIV Sound (VST3・EffeTune) のレートの作り直し (D10。再起動で揃える)。
- MV エディタ・VST3 host tester・music_lab (別 exe)。Remote の配信音声 (時計なし worker。出力機器を使わない)。

## 4. 状態の組み合わせを減らす検討 (CLAUDE.md「設計の簡素化」)

| # | 検討した手 | 採否 | 理由 |
| --- | --- | --- | --- |
| D1 | **出力機器の所有者を 1 つにする** (プロセスに 1 本の `audio-device` スレッド) | 採る | 物理 stream の解放と次の取得の順序が FIFO で決まる (排他・ASIO は同時に 1 本)。ASIO ドライバ (COM) を常に同じスレッドから呼べる。`!Send` の stream を閉じ込められる。UI スレッドで機器を開かない (§11)。**ただし消音は FIFO に頼らない** (D11) |
| D2 | **出力レートは設定で決める固定レート** (曲ごとにレートを追従しない) | 推奨 (Q1) | mIV Sound を 1 つのレートで動かし続けられる。違うレートの音源は mIV の `swresample` が変換する (Windows のミキサーではない)。stream そのものは今と同じくメディアごとに開く |
| D3 | **出力の設定 (方式・機器・レート) は次に開くメディアから効く** | 推奨 (Q4) | 再生中の stream を別の方式へ移す処理を作らない |
| D4 | 機器の解決は **開くときにだけ** 行う (通知を購読しない)。共有の「既定」も開く時点の既定 endpoint を解決し、**その ID の機器として開く** | 採る | 監視の状態を持たない。cpal 0.18 系の「既定機器」stream は既定の変更で `StreamInvalidated` 等を出す (r1 で確認) ので、ID 指定で開いてそれを避ける |
| D5 | 機器を握るのは **プレイヤーが生きている間** (一時停止中・タイル表示・別窓でも握る。今の「1 メディア = 1 stream」と同じ寿命) | 推奨 (Q2) | 一時停止で放すと、再開時の開き直し・他アプリに取られていた場合の組み合わせが増える |
| D6 | **再生中の出力の喪失は、そのメディアの音声レーンを終わらせる** (途中で別の機器へ移さない) | 採る | 機器が消える・他アプリに奪われる・ドライバがレートを変えるは、まれか利用者の明示の操作。終わり方は既存の音声レーン喪失へ合流させ、新しい再生状態を足さない (§9.3) |
| D7 | ASIO のリセット要求 (機器付属の設定アプリでバッファの大きさを変えた等) は、**同じレートなら物理 stream を作り直して同じ source を付け直す** | 採る (例外) | 機器の設定アプリの操作は通常の操作なので、D6 の割り切りにしない。source は stream から独立しているので付け直しで済む。レートが変わった場合だけ D6 |
| D8 | 共有モードも自前の WASAPI 実装へ置き換える | 採らない | 今いちばん使われる `cpal` の共有の経路を作り直す危険の方が大きい |
| D9 | 一時停止中だけ放す・曲間だけ数秒握り続ける (猶予タイマー) | 採らない (今回) | タイマーの状態が増える。曲間の無音が実機で気になってから |
| D10 | **mIV Sound のレートはプロセスの寿命で固定** (起動時の「処理レート」で読み込み、実行中は作り直さない) | 推奨 (Q8) | 実行中の作り直しには、EffeTune の実行中状態の受け渡し・bridge 世代とレートの同時公開・別窓や Remote が使用中の調停が要る (r1 P1-4・P1-5、EffeTune の実行中の読み込み直し経路は今は無い)。出力レートを変えたら、mIV Sound はそのメディアでは通さず「再起動すると使えます」と知らせる |
| D11 | **消音は player 側の即時失効で行う** (FIFO の処理を待たない) | 採る | `audio-device` スレッドが別の要求を処理中でも、旧 player の破棄の直後から旧 source の音・時計の更新を止める (r1 P1-1) |
| D12 | **出力は demux が音声トラックを見つけたときだけ求める** | 採る | 音声の無い動画で排他の機器を握らない (r1 P2-4)。要求を出すのも ticket を待つのも demux スレッド (UI ではない) |
| D13 | **選んだ出力が使えないとき、別の機器へは自動で出さない** | 推奨 (Q6) | ヘッドホンのつもりがスピーカーから鳴る事故を避ける。戻すのは「同じ endpoint の共有」(排他を使えなかったとき) だけ。それ以外は音なし + 通知 (映像は続く) |

## 5. 構造

### 5.1 出力の所有者: `AudioDeviceService` (`audio-device` スレッド)

- 新しいモジュール `src/video/audio_device/` (案)。プロセスに 1 本の `audio-device` スレッドと、そこへ要求を送る
  `AudioDeviceService` (`Arc`、`App` が起動時に作る。テストでは backend を差し替える)。
- スレッドが所有するもの: `cpal` の host と device、開いている物理 stream (`cpal` の共有 / 自前の排他 / `cpal` の
  ASIO)、読み込んだ ASIO ドライバ。
- 要求は 1 本の FIFO (`crossbeam_channel`)。**どの要求も短く終わるものだけを置く** (長く止まる操作 = ASIO の
  設定画面は置かない、§7.4)。
  - `Open { request_id, consumer, source_template, settings, reply }` / `Release { request_id }`
  - `Enumerate { reply }` (環境設定の機器一覧)
  - `ResolveProcessingRate { settings, reply }` (起動時に 1 回、§8.1)
- 機器の所有と player 固有の再生処理の所有を分ける:
  - service = 物理 stream の作成・破棄・形式の決定・機器の衝突の調停・物理的なエラーの受け取り。
  - player 側 (`AudioOutput`) = pump、`AudioBuffer`、DSP handoff、`clear_buffer`、時計の更新、即時失効 (§5.4)。
    今の `AudioOutput` の公開操作はここに残す。
- 複数の viewer context の player は同じ service を共有する。service は出力機器という 1 つのプロセス資源の所有者で、
  各 player の items・cache・texture には触らない。service が player へ返すのは、その player の要求への返事と、
  その player の stream の物理的な喪失の知らせだけで、どちらも **その player が要求に添えた返信口** を通す
  (別の player・閉じた画面へ誤配しない)。

### 5.2 backend

```text
trait OutputBackend {
    /// 候補形式を決め、その形式専用の render 関数で物理 stream を開いて開始する。
    fn open(&mut self, req: &ResolvedOpen, make_render: &dyn Fn(OpenedFormat) -> RenderFn)
        -> Result<OpenedStream, OpenError>;
}
// RenderFn: FnMut(&mut [f32]) — 2 ch interleaved f32 を書く。中身は今の fill_output。
```

- `SharedCpal`: `cpal` の WASAPI 共有。開く時点で endpoint を解決し、ID 指定で開く (D4)。
- `WasapiExclusive`: 自前 (§7.2)。
- `AsioCpal`: `cpal` の ASIO host (§7.4)。`asio-output` feature が無いビルドでは存在しない。
- どの backend も `fill_output` を変えずに呼ぶ。機器の形式への変換は backend の内側の最後の段。
- テストでは `FakeBackend` (開いた順・閉じた順・失敗・遅延・喪失の注入を記録する)。

### 5.3 出力の決まり方: `AudioOutputRequest` (状態は 1 つの所有者に置く)

今は UI スレッドがレートを先に問い合わせてデコーダへ渡し、別に stream を開く (E1)。新しい形では、1 メディアの
出力要求を `AudioOutputRequest` (`Arc`、`Mutex + Condvar`) 1 つが所有し、状態を次の 1 つの enum で持つ:

```text
enum OutputState {
    NotRequested,          // demux がまだ音声トラックを確かめていない
    Pending,               // service が処理中
    Ready(ReadyOutput),    // 開いた: レート・形式・backend・機器名・source (AudioBuffer)
    NoAudio(NoAudioReason),// 音なしで確定 (トラック無し・開けない・超過・取消)
    Closed,                // player が閉じた・失効した
}
```

- 状態は **前へだけ進み、確定 (`Ready` / `NoAudio` / `Closed`) は一度だけ**。成功・超過・取消のどれが先でも、
  最初の確定だけが残る。遅れて開けた stream (超過・取消の後に成功した Open) は、service がその場で解放し、
  音を出さない・機器を保持しない。
- 手順:
  1. `VideoPlayer::open` (UI) は `AudioOutputRequest` を作り (`NotRequested`)、デコーダと player に渡す。**待たない。
     機器へ問い合わせない**。pump スレッドはここで起動してよいが、`Ready` まで何も初期化しない。
  2. demux (`video-demux` スレッド) が初回の audio setup の前 (`decoder.rs` 2885 行より前) で、音声トラックが
     あれば `Open` を送って `Pending` にし、確定を待つ (上限 5 秒)。トラックが無ければ `NoAudio(NoTrack)` に確定する (D12)。
  3. service は §9.1 の順に形式を決める。**候補形式ごとに、その形式専用の `AudioBuffer` と render を作り**、物理
     stream を開いて開始できたら `Ready` に確定する (fallback でレートが変わっても、前の候補の buffer は使わない)。
  4. demux は `Ready` のレートで `swresample` を作る。pump は `Ready` の buffer・レートで limiter・stretch・gain ramp・
     EOS tail を初期化してから最初の `AudioFrame` を受ける。
  5. `NoAudio` は、今の `start()` 失敗と同じ扱いへ合流させる (`mark_audio_inactive`、映像だけ再生、音声だけの
     メディアは失敗の表示)。
- **`self.audio.is_some()` の意味の置き換え**: 今の「出力の初期化に成功した」は、`OutputState::Ready` かどうかに
  置き換える。`InfoReceived` の `has_audio_effective` は、demux がその `InfoReceived` を送る時点で確定している
  出力の状態から決める (demux は確定を待ってから info を送る。順序は実装担当が確かめる)。音声トラック選択の取得・
  DSP の取得・EOF の判定など `self.audio` を使う箇所を実装担当が全部挙げ、同じ置き換えをする。
- 音声トラックの切替 (`audio_track_selection`) は同じ stream・同じレートを使う (今と同じ)。トラックの無いメディアで
  後からトラックが増えることは無い。

### 5.4 即時失効と物理的な解放 (D11)

- `AudioOutput::drop` (と player の shutdown・fast-swap・初期化失敗) は、共通の失効経路で次を **その場で** 行う:
  1. `AudioOutputRequest` を `Closed` に確定 (`Pending` 中なら、後で開けても §5.3 のとおり解放される)。
  2. source の失効フラグ (`AtomicBool`) を立てる。render は毎回最初にこれを見て、立っていれば無音を書き、
     時計・診断を更新せず返る (`AudioBuffer` の lock も取らない)。
  3. pump の cancel、DSP 所有の終了 (`end_local_pump`)、shutdown 通知 (今と同じ)。
  4. service へ `Release` を送る (待たない)。
- service は `Release` を受けたら物理 stream を止めて破棄する。次の `Open` は FIFO でその後に処理されるので、
  同じ機器を排他・ASIO で取り直すときも順序が保たれる。
- 保証の分け方: **失効後に mIV が新しく機器へ渡す音は無い** (render が無音を書く)。失効の時点で既に機器の
  バッファへ渡した分 (共有で数十 ms、排他・ASIO は 1〜2 周期) は鳴り終わり得る (今の `Drop` も、pause の前に
  渡した分は同じ)。
- D7 の付け直しは、source が失効していないときだけ行う。物理 stream には世代を持たせ、旧世代の遅延した
  通知 (エラー・リセット) が新しい世代を止めないようにする。

### 5.5 時計

- 時計 (`AvClock`) の進め方は変えない。どの backend も `fill_output` の「実消費サンプル数だけ PTS を進める」を通る。
  排他・ASIO の callback の周期が機器の周期になるだけ。
- 出力側の遅延 (機器のバッファ) は今も時計に入れていない。排他・ASIO でも扱いは同じ。映像とのずれが実機で
  気になれば別項目にする (§14 の確認で見る)。

### 5.6 既定の利用者 (共有・既定) にとっての差

- 機器を開く場所が UI スレッドから `audio-device` スレッドへ、時期が `VideoPlayer::open` から demux の初回 audio setup
  の前へ移る。音声の無い動画は stream を開かなくなる (今は開く。無音の stream なので音は変わらない)。
- 既定機器の解決が「開く時点の既定 endpoint」になる (今も開く時点の既定)。再生中に Windows の既定を変えたときの
  挙動は、今の `cpal` 0.16 (旧機器で鳴り続けるか、機器が消えれば止まる) と同じ向きに保つ (ID 指定で開くので追従しない)。
- 機器が消えたときに、映像を壁時計で続ける・音声だけのメディアは止めて知らせる (今は気づかない、E3)。

## 6. 機器の選択と設定 (段 1)

### 6.1 設定

`Settings` に追加 (どれも `#[serde(default)]`。既定は今と同じ挙動):

| キー (案) | 型 | 既定 | 意味 |
| --- | --- | --- | --- |
| `audio_output_mode` | enum `Shared` / `WasapiExclusive` / `Asio` | `Shared` | 出力方式 |
| `audio_output_device_id` | `Option<String>` | `None` | 共有・排他: WASAPI の endpoint ID (`None` = 開く時点の Windows の既定)。ASIO: ドライバ名 |
| `audio_output_device_label` | `String` | `""` | 表示用の最後に見えた名前 (機器が見つからないときの表示) |
| `audio_output_sample_rate` | `Option<u32>` | `None` | 排他のレート (`None` = 機器の既定形式)。ASIO では必須 (§7.4) |

- 保存は既存の環境設定の OK → `Settings` 保存経路。
- `src/settings_transfer.rs` の全フィールドの分類と件数のテストに追加する。**機器 ID・表示名・方式・レートは PC 固有
  なので、設定の持ち出しの対象外** (推奨。持ち出した先の PC では機器が違う)。
- ASIO の無いビルド (`asio-output` feature 無効) で `Asio` が保存されていたら、開くときは「音なし + 通知
  (このビルドは ASIO に対応していません)」(D13。設定は書き換えない)。環境設定では ASIO の選択肢を出さず、
  保存値がそれなら「Windows の共有」を選択中として表示し、OK で上書きするのは利用者が触ったときだけ。

### 6.2 機器の ID と `cpal` の版

- 共有・排他の機器は WASAPI の endpoint ID で覚える (名前は重複し得る)。ASIO はドライバ名。
- **段 1 の最初に、本体 crate の `cpal` を 0.18 系 (2026-12-16 時点の最新 0.18.2) へ上げる** (MV エディタ・tester・
  music_lab は 0.16 のまま)。0.17 で `DeviceTrait::id` / `HostTrait::device_by_id` が入り、ASIO の
  `kAsioResetRequest` の処理、`kAsioBufferSizeChange` への追従、レート変更時の `StreamInvalidated` が入っている
  (cpal の CHANGELOG と r1 のソース確認)。
- 上げるときの移行 (r1 P2-1。実装担当がコードで確かめる): `build_*_stream` は自動で始まらない (`play()` を明示)、
  `StreamConfig` は値渡し、`SampleRate` の型、機器名の取り方、エラーの分類 (`ErrorKind`)。**共有の `play()` は
  内部コマンドの送信なので、成功の後で非同期の開始失敗が error callback に来る** → §9.3 の出力喪失として扱う。
  既定機器の stream は使わない (D4)。
- 0.18 系の ASIO は `asio-sys` 0.4.0 に依存する (§15 の patch はこの版に当てる)。
- 0.18 系へ上げられない理由が見つかったら、設計担当へ返す。

### 6.3 環境設定の画面

「動画・音声」ページに「音声の出力」の段を足す (配置は実装担当が既存の段に合わせる):

- 出力方式: ラジオ 3 つ (「Windows の共有」「WASAPI 排他」「ASIO」)。ASIO の無いビルドでは ASIO を出さない。
- 出力機器: 方式に応じた一覧。共有と排他は WASAPI の再生機器、先頭に「Windows の既定」(排他も「既定」を選べる。
  開く時点の既定 endpoint を排他で開く)。ASIO は登録されたドライバ名。保存済みの機器が見つからなければ
  「(見つかりません) <最後の名前>」を選択中として残す。
- サンプルレート: 排他は「機器の既定」と、機器が排他で受けるレート (§7.2。機器を握らずに調べる)。ASIO は
  44.1 / 48 / 88.2 / 96 / 176.4 / 192 kHz の固定の一覧 (ドライバを読み込んで調べない。§7.4)。
- 注意の文 (排他・ASIO のとき): 「再生中は、ほかのアプリの音が出ません。音量は mIV の音量で調整します
  (Windows の音量は、機器によっては効きません)。」「選んだ出力が使えないときは、音を出さずにお知らせします。」
  mIV Sound を使っていてレートが起動時と違う場合: 「mIV Sound は、mIV を再起動すると新しいレートで使えます。」
- 一覧は画面を開いたとき (と「更新」ボタン) に service の `Enumerate` で取る。取得中は「読み込み中」、失敗は 1 行。
  **UI スレッドで機器を列挙しない**。ASIO の一覧はレジストリの登録名だけで、ドライバを読み込まない。
- 設定は次に開くメディアから効く (D3)。

### 6.4 いま鳴っている出力の表示

- 動画の右の情報欄と音楽ビューの状態行に 1 行: 例「出力: WASAPI 排他 / <機器名> / 44.1 kHz 32 bit float」。
  共有へ戻ったとき「出力: Windows の共有 / <機器名> (排他を使えなかったため)」、音なしのとき「出力: なし (<理由>)」。
  `AudioOutputRequest` の確定値を表示するだけ。mIV Sound を通していないとき (§8.2) もここに出す。

## 7. 方式ごとの詳細

### 7.1 共有 (`SharedCpal`)

- 開く時点で endpoint を解決し (既定なら既定 endpoint の ID)、`device_by_id` で開く (D4)。レートは機器の既定形式。
  `audio_output_sample_rate` は使わない。

### 7.2 WASAPI 排他 (`WasapiExclusive`、自前)

- `windows` crate (今 0.61。`Win32_Media_Audio` 等の feature を足す)。
- **描画スレッド**: stream ごとに 1 本。service が作り、stream の寿命と同じ。COM の初期化、`IMMDevice` からの
  `IAudioClient` の取得・`Initialize`・`GetService(IAudioRenderClient)`・使用・解放を **すべてこのスレッドで** 行う
  (r1 P2-2)。service はスレッドの開始・停止・join を管理する (join は service スレッド上。UI は待たない)。
- MMCSS は "Pro Audio" (`AvSetMmThreadCharacteristicsW`)、終了時に解除。
- event 駆動: `AUDCLNT_STREAMFLAGS_EVENTCALLBACK`、**周期とバッファ時間を同じ非ゼロ値** (機器の既定周期) で初期化。
  `AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED` は Microsoft の文書の手順 (`GetBufferSize` → 旧 client 解放 → 時間へ換算 →
  新 client 取得 → 再初期化) で扱う (API の決まった手順で、症状の再試行ではない)。
- 書き込み: `Start` の前にバッファ全体へ最初の書き込み (render を呼ぶ。失効済み・未準備なら無音)、以後は event ごとに
  バッファ全体を書く。待つのは音声 event と停止 event の 2 つ (`WaitForMultipleObjects`)。**機器を抜いて音声 event が
  来なくなっても、停止 event で抜けられる**。待ちの上限 (例 2 周期 + 200 ms) を超えて音声 event が来なければ出力喪失。
- 形式: 2 ch で、選んだレートについて次の順に `IsFormatSupported(EXCLUSIVE)` を試し、最初に通ったもの。
  1. float32 (`WAVEFORMATEXTENSIBLE`、`KSDATAFORMAT_SUBTYPE_IEEE_FLOAT`)
  2. int32 (有効 32 bit) 3. int32 container・有効 24 bit 4. int24 packed 5. int16
  - PCM の 16 bit・24 bit packed は、`WAVEFORMATEXTENSIBLE` で通らなければ通常の `WAVEFORMATEX` でも試す
    (r1 P2-2、Microsoft の Device Formats)。
- 変換 (描画スレッド、f32 → 機器の形式): まず [-1, 1] に clamp (安全リミッタの上限は 0 dBFS なので通常は効かない)。
  int16 だけ TPDF ディザ (種を固定した乱数、テストで再現できる)。24-in-32 は有効 24 bit を **上位へ左寄せ**、
  int24 packed は 3 byte の little endian。int32 (有効 32 bit) と float32 はディザなし。
- 機器の既定のレート (`None`) は、機器の既定形式 (`PKEY_AudioEngine_DeviceFormat`、取れなければ `GetMixFormat`) のレート。
  機器を握らずに取れる。
- 環境設定の「受けるレート」: 44.1 / 48 / 88.2 / 96 / 176.4 / 192 kHz のうち、上の形式のどれかで
  `IsFormatSupported(EXCLUSIVE)` が通るもの (握らずに問い合わせられる。`Enumerate` の中で行う)。
- 音量: 排他では Windows の音量ミキサーは効かない。機器に hardware volume があれば endpoint の音量は効く
  (Microsoft の EndpointVolume API)。mIV は endpoint の音量を触らない。
- 他のアプリとの関係: 他のアプリが共有で鳴らしている機器を排他で開けるかは、機器のプロパティ「アプリケーションによりこの
  デバイスを排他的に制御できるようにする」「排他モードのアプリケーションを優先する」に依存する (Microsoft の仕様。実機での
  組み合わせは未確認、§14 で確かめる)。開けなければ §9.1。
- 再生中のエラー (`AUDCLNT_E_DEVICE_INVALIDATED` 等) は §9.3。

### 7.3 他の mIV の stream との衝突

§10。

### 7.4 ASIO (`AsioCpal`)

- `cpal` の ASIO host。ドライバの読み込み・呼び出しはすべて `audio-device` スレッド (D1)。`asio-sys` は **プロセスで同時に
  1 つのドライバしか読み込めない** 前提で扱う (r1 で cpal 0.18.2 の機器列挙がドライバを順に読み込むことも確認。だから
  一覧はレジストリの登録名だけにし、`cpal` の機器列挙を使わない)。
- 2 ch: ドライバの出力 1/2 だけ。
- 形式: `cpal` 0.18.2 は出力のサンプル形式をドライバの形式 (I16・I24・I32・F32) に一致させる必要がある (r1 で確認)。
  ドライバの形式を調べ、その形式で stream を作り、render の f32 を §7.2 と同じ変換関数でその形式へ変える
  (int24・int32 の有効ビットの扱いは `cpal` の定義に合わせる)。`cpal` が認識しない形式のドライバは §9.1 (音なし + 通知)。
- レート: **ASIO はレートの指定を必須にする** (`audio_output_sample_rate`。環境設定で ASIO を選ぶと、まだ値が無ければ
  48 kHz を入れる)。開くときにそのレートをドライバへ求め、受けなければ §9.1。ドライバの「今のレート」を使う選択肢は
  置かない (読み込まないとわからず、起動時の処理レートが決まらないため。§8.1)。
- ドライバを読み込む時期: その ASIO の stream が開いている間だけ (D5)。最後の stream を放したらドライバも放す。起動時・
  環境設定では読み込まない。
- **ドライバの設定画面**: mIV からは開かない (推奨、Q7)。`cpal` 0.18.2 系の `asio-sys` に `ASIOControlPanel` の binding が無く
  (r1 で確認)、設定画面が閉じるまで戻らないドライバでは `audio-device` スレッドの FIFO が止まる。ASIO の機器の多くは
  付属の設定アプリを持つ。マニュアルで「機器付属の設定アプリで変えてください」と案内する。
- リセット要求: `cpal` 0.18.2 は `kAsioResetRequest`・resync・レートの変更を `StreamInvalidated` として知らせる
  (通知は内部で 500 ms まとめられる。`kAsioBufferSizeChange` は内部で大きさを追従し、必ずしも作り直しにならない)。
  `StreamInvalidated` を受けたら、物理 stream を閉じ、**ドライバの今のレートを問い合わせて** 設定のレートと同じなら同じ
  source で作り直す (D7)。違えば §9.3。通知の種類だけで判断しない。
- 未稼働時にレートが 0 を返すドライバがある (`cpal` 0.18.2 が考慮している)。開く前の問い合わせで 0 なら、設定のレートを
  求めてから確かめる。

## 8. サンプルレートと mIV Sound・Remote

### 8.1 処理レート (プロセスの寿命で固定、D10)

- service は起動時に 1 回 `ResolveProcessingRate` で **処理レート** を決め、memory の値 (`OnceLock<u32>` 相当) で公開する。
  決まるまでは読む側が待つ (待つのは VST3 の起動時読み込みなど worker だけ。UI は読まない、または未決定として表示)。
  - 共有: 選んだ機器 (既定なら起動時の既定 endpoint) の既定形式のレート。
  - 排他: `audio_output_sample_rate`、`None` なら機器の既定形式のレート。
  - ASIO: `audio_output_sample_rate` (必須)。ドライバを読み込まずに決まる。
  - 機器が見つからない・問い合わせに失敗: 48 kHz (今の `unwrap_or(48_000)` と同じ)。
- 今の `default_output_sample_rate()` の呼び出し 3 か所 (VST3 起動時・chain rebuild・EffeTune の読み込み) は、機器へ問い合わせず
  この値を読む。**だからプロセスの中で bridge のレートは 1 つ** (chain rebuild・EffeTune の読み込み直しも同じレート)。
- 設定を変えても処理レートは変わらない。次の起動で新しい設定から決まる。

### 8.2 mIV Sound (ユーザー VST3・EffeTune) の適用条件

- **不変条件: ローカルの pump は、DSP の段が「有効・スロットあり・その段のレート = その stream のレート」のときだけ、
  その段を通す**。この判定を、DSP 所有権の要求 (`has_applicable_stage` → coordinator の reserve)、取得時の reset、seek の
  reset、通常の処理、PDC、前段 limiter、EOS tail、最後の flush の **すべてで同じ関数** にする (r1 P1-5)。レートが合わない
  pump は所有権を求めない (別の pump や Remote から奪わない)。
- 段ごとに判定する (VST3 だけ合う・EffeTune だけ合う、を表せる)。今の `newly_applicable_dsp` の単一の bool は、段ごとの
  「通せるか」の組へ置き換える。実装担当は handoff の流れ (`request_dsp_handoff`) が段の組の変化で正しく起動することを確かめる。
- レートが合わないときは、そのメディアではその段を通さず (dry)、**1 回だけ** 知らせる:
  「mIV Sound は出力のレート (<stream>) が起動時 (<処理>) と違うため、このメディアでは通していません。mIV を再起動すると
  使えます。」情報欄の出力表示にも出す。
- D10 によりプロセスの中で bridge のレートは変わらないので、「比べたレートと処理した bridge のレートが違う」競合は起きない
  (r1 P1-5 の 2. は構造で消える)。VST3 の chain rebuild も同じレートで行う。

### 8.3 Remote

- Remote の headless player は **常に共有** を使う (今と同じ「開く時点の既定」。排他・ASIO の設定を使わない)。
  音声トラックがあれば出力を求め (D12)、開けなければ `NoAudio` (この player は一時停止のまま使われ、配信音声は時計なし
  worker なので配信には影響しない)。`has_audio`・`opened_audio_stream_index` などメタデータは出力の可否と無関係に保つ
  (実装担当が確かめる)。
- Remote の配信 (`clockless_transcode.rs`) は bridge のレートに合わせる今の仕組みのまま。D10 で bridge のレートが
  プロセスの中で変わらないので、配信中の作り直しとの調停は要らない。
- headless の共有 stream が開いている endpoint を、ローカルが後から排他で求めると開けない (§10 の表)。これは今回は
  そのまま (headless が機器を求めない形にするのは Remote の範囲の変更なので、気になれば別項目)。

## 9. 開くときの決め方と失敗の戻り方

### 9.1 `Open` の手順 (Presentation の player)

| 状況 | 戻り方 | 知らせ方 |
| --- | --- | --- |
| 設定どおり開けた | そのまま | 情報欄の出力表示だけ |
| 共有: 選んだ機器が見つからない | 音なし (D13) | トースト「選んだ出力機器 <名前> が見つかりません」 |
| 共有: 「既定」で既定の機器が無い・開けない | 音なし (今の失敗と同じ) | 今と同じログ + トースト「音声を出力できません」 |
| 排他: 機器が見つからない | 音なし (D13) | トースト (同上) |
| 排他: 他のアプリが使用中・排他を許可していない・選んだレートでどの形式も受けない | **同じ endpoint の共有** で開く (物理的に同じ出力なので D13 の例外) | トースト「<機器名> を排他で使えないため、共有で再生します (<理由>)」 |
| 排他: 同じ endpoint の共有も開けない | 音なし | トースト (理由つき) |
| ASIO: ドライバが無い・読み込めない・使用中・レートを受けない・形式が扱えない・stream を作れない | 音なし (D13。ASIO と WASAPI の機器が同じ物理機器かは推測しない) | トースト「ASIO <ドライバ名> を使えません (<理由>)」 |
| ASIO の無いビルドで ASIO が保存されている | 音なし | トースト「このビルドは ASIO に対応していません」 |

- トーストは起動中に同じ理由・同じ機器で 1 回 (曲ごとに出し続けない)。情報欄の出力表示は毎回。
- 戻ったときも保存済みの設定は書き換えない (D4)。
- 共有へ戻ったときのレートは `Ready` が運ぶので、デコーダはそのレートで変換する (§5.3)。mIV Sound は §8.2 で dry になり得る。

### 9.2 Remote headless の `Open`

- 常に共有 (§8.3)。開けなければ `NoAudio`、トーストは出さない (ログだけ)。

### 9.3 再生中の出力の喪失 (D6)

- 対象: 共有の `DeviceNotAvailable`・`StreamInvalidated`・`play()` 後の非同期の開始失敗、排他の
  `AUDCLNT_E_DEVICE_INVALIDATED` と音声 event の途絶、ASIO の `StreamInvalidated` でレートが変わっていた場合・ドライバの停止。
  `BackendSpecific` 等の一時的なエラーは今と同じくログだけ。
- service は物理 stream を閉じ、その player の要求の返信口へ「出力喪失 (理由)」を送る。player 側は **その player の音声レーン
  だけを終了させる要求** として demux・audio decoder・pump へ伝える (r1 P1-3):
  - demux を `detach_audio_lane()` (`decoder.rs` 1679 行) の **唯一の実行者** として保つ。demux は、送信待ち・一時停止中・
    packet 受信待ち・EOS 待ちの各待ちの地点で、この要求を見て抜けられるようにする (待ちを起こす手段を足す)。
  - pump は要求を見たら processed・raw を捨て、以後 `notify_audio_active()` や buffer の会計を公開しない。
  - 合流の条件: トラック選択の終了、音声 packet の配送の終了、`audio_lane_lost` と壁時計の anchor、音声キューの会計のリセット、
    動画は `AudioInactive`、音声だけは `DecoderEvent::Failed` の配送、seek serial、EOF の判定でキュー残量が 0 になること。
    `EngineActor` の既存の遷移を使い、新しい `EngineState` は足さない。
  - 音声だけのメディアの失敗の文言は理由に合わせる: 今の「音声デコード処理が終了したため再生を停止しました」
    (`decoder.rs` 1653 行) に並べて「音声の出力機器が使えなくなったため再生を停止しました」を足す。
- トースト「音声の出力機器が使えなくなりました (<理由>)。次に開くメディアから、設定の出力で開き直します」。
- 実装担当は、レーン喪失の既存の経路で合流できない理由が見つかったら、設計担当へ返す。

### 9.4 まれな失敗の割り切り (CLAUDE.md)

`Pending` の 5 秒超過、`audio-device` スレッドの panic・切断、COM の初期化失敗、描画スレッドの異常は、ログ + トースト
「音声を出力できません」で終える (`NoAudio` に確定、または §9.3 の喪失)。再試行・多段の戻り・回復の仕組みは作らない。
`audio-device` スレッドが死んだら、以後のメディアは音なし (再起動で戻る)。

## 10. 同時に複数の player

- 同じ viewer context の中では、旧 player を外してから新 player を作る (§2.1。r1 で全経路を確認)。新しい形では、旧 player の
  `Release` が FIFO で新 player の `Open` より先に入るので、同じ機器を排他・ASIO で取り直せる。
- 別の viewer context・Remote の headless は同時に生き得る。規則は 1 つ: **先に持っている stream を止めない。他の player に
  触らない。後から来た `Open` を次の表で決める**。調停の鍵は、WASAPI は endpoint ID、ASIO はプロセスに 1 つのドライバ。
  ASIO と WASAPI の間で同じ物理機器かは推測しない。

| 先に持っているもの | 後から求めるもの | 結果 |
| --- | --- | --- |
| endpoint X の排他 | X の排他・共有 | 音なし + トースト「ほかの画面で <機器名> を排他で再生中のため、音声を出せません」 |
| endpoint X の共有 (mIV の別の player・headless) | X の排他 | 開けない → §9.1 のとおり X の共有で開く |
| ASIO ドライバ A | ASIO A | 音なし + トースト「ほかの画面で ASIO <A> を使用中です」(1 つのドライバで 2 本の stream は開かない) |
| ASIO ドライバ A | ASIO B | 音なし + トースト「ほかの画面で ASIO <A> を使用中のため、<B> を使えません」 |
| 何かを持っている | 別の endpoint・別の方式 | 通常どおり §9.1 |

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
  `Open` を遅らせない)。排他・ASIO のときは行わない。
- render (callback) は今も `AudioBuffer` の `Mutex` を取る。service・描画スレッドは、機器の操作 (開く・閉じる・形式の問い合わせ)
  の間にこの lock を持たない。
- perf event (`cat = "audio_out"`): `device_request` (要求の作成・待ち行列の待ち時間)、`device_open` (backend・機器・レート・形式・
  所要 ms・成否・戻りの理由)、`output_ready` (要求から確定までの ms)、`output_revoke` (失効から物理的な解放までの ms)、
  `device_lost` (理由)、`asio_reset` (同じレートで付け直したか)、`enumerate` (件数・ms)、各 stream の最初と最後の実サンプル消費の
  時刻 (曲間の無音を測る)。今の `stream_open` / `stream_end` と、`src/app/native_video.rs` 1963 行付近の `emit_audio_output_binding`
  (stream ID が未確定だと記録しない) は、非同期になっても同じ要求 ID で対応付けられるようにする。
- 通知 (列挙の結果・出力の失敗・喪失) は、要求に添えた返信口と UI の起床で届け、閉じた画面の通知を次の画面へ誤配しない。
- `ui-responsiveness.md` §4 に 1 段落を足す (実装と同時)。

## 12. 永続データ

- `Settings` のキー追加だけ (§6.1)。リリース済みの設定ストアだが、追加のキーは `serde(default)` で既定が今の挙動になるので、
  移行は要らない。既存のキーの意味は変えない。`settings_transfer.rs` の分類に追加する。

## 13. 利用者への質問 (統括の推奨つき)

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
  - C: A に加え、閉じた後も数秒は放さない (曲間の無音を短くする。タイマーの状態が増える)。
- **Q3 ASIO SDK の許諾** (§15):
  - A (推奨): Steinberg の独自ライセンス (無料、個人で結べる)。利用者が契約書に署名して Steinberg へ送り、**Steinberg の署名入りの
    契約書が戻ってから** ASIO 対応版を配布する (試用版も配布にあたる)。戻るまでの日数がわからない (返事が遅いという書き込みがある)
    ので、早めの送付を勧める。v6.4 までに戻らなかった場合の扱い (ASIO だけ後の版にするか、v6.4 を待つか) は、そのとき改めて相談
    する (段 1〜3 をそろえる決定を変えることになるため)。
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
  - A (推奨): 別の機器へは自動で出さない。排他を使えないときだけ同じ機器の共有で鳴らす。それ以外は音なし (映像は続く) + 通知。
  - B: Windows の既定の機器 (共有) で鳴らす (ヘッドホンのつもりがスピーカーから鳴ることがある)。
- **Q7 ASIO ドライバの設定画面**: A (推奨): mIV からは開かない。機器付属の設定アプリを案内する (`cpal` に入口が無く、閉じるまで
  戻らないドライバで出力が止まるため)。B: 開くボタンを置く (`asio-sys` への binding の追加と、開いている間の扱いの設計が要る。
  ASIO4ALL・FlexASIO のように付属アプリの無いドライバでは B が要る)。
- **Q8 出力レートを変えたときの mIV Sound**: A (推奨): mIV Sound は起動時のレートで動き続け、出力のレートが違うメディアでは通さず、
  「再起動すると使えます」と知らせる。B: その場で作り直す (実行中の EffeTune の状態の受け渡しの新設、別窓・Remote が使用中の調停。
  +1 週間以上)。
- **Q9 機器の設定アプリでレートを変えたとき** (ASIO): 再生中のメディアの音はそこで終わり (映像は続く)、次のメディアから設定の
  レートで開き直す (推奨。D6)。同じレートでバッファの大きさだけ変えた場合は、音を止めずに付け直す (D7)。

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
- §8.2: VST3 だけ一致・EffeTune だけ一致・両方不一致で、所有権の要求・reset・処理・PDC・tail・flush が同じ判定に従う。不一致の
  pump が他の pump・Remote から所有権を奪わない。1 回だけ知らせる。
- D7: 同じレートのリセットで同じ source が付け直され、PTS が戻らない。旧世代の遅延通知が新しい世代を止めない。失効済みの source は
  付け直さない。レートが変わっていれば §9.3。
- 複数 context: 一方の `Release`・喪失・リセットが、他方の時計・キュー・DSP 所有権に作用しない。
- 設定: 環境設定で選ぶ → OK → 保存 → 次の `Open` の要求に載る、まで通し (メモリ「新設定は編集→OK→効果まで通しで」)。
  `settings_transfer` の分類のテスト。UI のスナップショット (新しい段)。
- ビルド: `asio-output` 無効で今までどおり通る。有効で `CPAL_ASIO_DIR` が無い・中身が足りないときは、通信も一時ディレクトリの参照もせず
  止まる (§15)。

### 14.2 実機 (サブ PC の担当へ依頼。エージェントはメイン PC で製品を起動しない)

- サブ PC (ASIO の機器 1 台) とサブ PC2 (ノート PC、WASAPI 排他) で、試験用の data-dir の portable ビルドを使う。ASIO の
  ビルドには SDK が要るので、配る試験ビルドは契約・SDK の置き場所が決まってから (Q3)。
- シナリオ (案): 共有の既定 / 共有の機器指定 / 排他 (既定レート・44.1・96) / ASIO (レート 2 種) のそれぞれで、動画・音声ファイル・
  動画→音声モードの再生、seek、一時停止、再生速度 1.5x、mIV Sound 有効 (レートが起動時と同じ・違う)、曲送り (無音の長さを
  perf event で測る)、音声の無い動画、ほかのアプリ (ブラウザ等) が鳴っているときに排他で開く、別窓で 2 本、再生中に USB の機器を
  抜く、機器付属の設定アプリでバッファの大きさ・レートを変える。結果は情報欄の出力表示と perf event で見る。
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
  - `asio` は本体 crate の cargo feature `asio-output` (案) で有効にする。**既定は無効** (開発機・Codex の sandbox・CI・`cargo test` は
    SDK 無しで今までどおり)。`--all-features` を使う経路が無いことを実装担当が確かめる。
  - **自動取得を起こさない**: 本体の build.rs や release wrapper の検査だけでは、依存 crate の build.rs が先に走る経路 (直接の
    `cargo check --features asio-output` 等) を防げない (r1 P1-7)。そこで `asio-sys` 0.4.0 に限定の patch を当てた crate
    (`crates/asio-sys-patched`、`[patch.crates-io]`。既存の `crates/unrar-patched` と同じ形) を使い、その build.rs で
    **`CPAL_ASIO_DIR` が無い・必要なファイルが無いときは、通信も一時ディレクトリの参照もせずに止める**。ダウンロードの処理は削る。
    変更点は `PATCHES.md` に書く (Apache-2.0 の改変の表示)。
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

## 16. 公開文書 (実装と同時に更新)

- マニュアル (`htdocs/mimageviewer/manual/` の動画・音声の設定の節): 出力方式・機器・レート・注意 (排他中は他のアプリの音が出ない、
  Windows の音量は機器によって効かない、mIV の処理はそのまま通る、使えないときは音を出さずに知らせる、ASIO の設定は機器付属の
  アプリで、mIV Sound はレートを変えたら再起動)。版固有の説明・実装用語は書かない (「WASAPI 排他」「ASIO」は機能名として書く)。
- 製品ページ (`htdocs/mimageviewer/index.html`): 音のカードに 1 文 (`python scripts/check_site_cards.py`)。ASIO の表示文 (Q5)。
- `privacy.html`: 通信は増えない (機器へ出すだけ)。設定が増えるだけで項目を足す必要は無い見込み (実装時に確かめる)。
- 設計文書: `video-architecture.md` (`audio.rs` 節・Remote 節)、`async-architecture.md` (スレッド表の「音声出力 warm-up」
  「動画音声 RT 出力」を `audio-device` と backend ごとに書き直す)、`ui-responsiveness.md` §4、`architecture-overview.md` の
  モジュール表、`native-dependencies.md` (ASIO SDK と patch)。
- UI 文言を変えたら `python scripts/check_ui_glyphs.py`。

## 17. 実装の段取り (案)

1. `cpal` を 0.18 系へ上げる (§6.2 の移行)。`AudioDeviceService` と `SharedCpal` で今と同じ動作 (開く時点の既定 endpoint の共有) を
   再現し、`AudioOutputRequest` (§5.3)・即時失効 (§5.4)・出力喪失のレーン終了 (§9.3)・処理レート (§8.1)・DSP の適用条件 (§8.2) に
   置き換える。ここで E1〜E3 が直る。**ここがいちばん大きく、共有モードを含む再生の土台を変えるので、独立実装レビューをここで 1 回受ける。**
2. 段 1: 機器の選択 (設定・環境設定の画面・`Enumerate`・ID での選択・§9.1 の「見つからない」・§10 の表)。
3. 段 2: `WasapiExclusive` (形式・変換・描画スレッド・戻り方・喪失)。
4. 段 3: `AsioCpal` (`asio-sys` の patch・feature・ドライバの時期・リセット)。
5. 文書・perf・ui-responsiveness・公開文書。

区切りごとにコミットし、1 の後と 2〜4 の後で独立実装レビューを受ける (区切り方は統括と相談)。段 1 の土台はテストの段階分けの
「共有の土台 (非同期・複数ウィンドウ) を変えるブランチ」に当たるので、lib 全件を流す。

## 18. 経緯

- 2026-12-16: 利用者に届いた要望から起票 (§1.1114)。同日、mIV の処理は通す・2 ch 専用・段 1〜3 を v6.4 でそろえる、を利用者が決定。
  同日、本設計書の初版 (r1、設計担当)。
- 2026-12-16: 独立設計レビュー r1 (GPT-6.3 Astra / high) は REVISE。P1 7 件 (FIFO だけでは消音できない、出力要求の生成順と確定、
  出力喪失のレーン終了、D3 と DSP の作り直しの矛盾、DSP の適用条件と EffeTune の読み込み直し経路の不在、ASIO の FIFO 詰まりと
  設定画面の binding の不在、SDK の自動取得) と P2 7 件。r2 で、即時失効 (D11)、出力要求の単一の状態 (§5.3)、demux が出力を求める
  (D12)、レーン終了の要求 (§9.3)、mIV Sound のレートをプロセスの寿命で固定 (D10)、ASIO の一覧をレジストリだけ・設定画面を出さない
  (§7.4)、`asio-sys` の patch (§15)、別の機器へ自動で出さない (D13) に改めた。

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
