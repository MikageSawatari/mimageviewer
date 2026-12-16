# 音声の出力先を選ぶ・WASAPI 排他・ASIO (§1.1114)

作成: 2026-12-16。状態: **r4 は独立設計レビューで REVISE (2026-12-16)。§8 (Q8) の形を利用者に相談中で、修正を止めている (§18)**。r1・r2 は REVISE、r3 は ACCEPT (独立設計レビュー、GPT-6.3 Astra / high。r3 の P2 3 件・P3 7 件は r3.1 で反映)。r4 は Q8 の回答で §8 を置き換えたので、同じレビューの会話で再確認する。実装は統括の指示を待つ (v6.3 の公開まで master へ入れない)。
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
- §13 の質問への回答 (2026-12-16、統括経由): Q3 は Steinberg の独自ライセンス。Q1・Q2・Q4〜Q7・Q9 は推奨どおり。
  **Q8 は推奨を採らず、mIV Sound を通さない状態を作らない**。出力のレートが変わったら、次に再生するメディアの前に mIV Sound を
  そのレートで作り直す (mIV の再起動は要らない。§8)。利用者の言葉:
  「Q8は、ｍIVを通さないことで大幅に音量が変わる可能性もあり、ユーザが驚く結果になるリスクがあるので避けたいです。
  サンプルレートを変えた場合はｍIVの再起動が居るのでしょうか？次の再生から新しいサンプルレートになる、といった動きのほうが
  自然だとおもいますが難しいですか？」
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

E1 は §5.3、E2 は §8 (DSP の取得の中で作り直す)、E3 は §9.3 で扱う。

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
- MV エディタ・VST3 host tester・music_lab (別 exe)。Remote の配信音声 (時計なし worker。出力機器を使わない)。

## 4. 状態の組み合わせを減らす検討 (CLAUDE.md「設計の簡素化」)

| # | 検討した手 | 採否 | 理由 |
| --- | --- | --- | --- |
| D1 | **出力機器の所有者を 1 つにする** (プロセスに 1 本の `audio-device` スレッド) | 採る | 物理 stream の解放と次の取得の順序が FIFO で決まる (排他・ASIO は同時に 1 本)。ASIO ドライバ (COM) を常に同じスレッドから呼べる。`!Send` の stream を閉じ込められる。UI スレッドで機器を開かない (§11)。**ただし消音は FIFO に頼らない** (D11) |
| D2 | **出力レートは設定で決める固定レート** (曲ごとにレートを追従しない) | 決定 (Q1) | mIV Sound を 1 つのレートで動かし続けられる。違うレートの音源は mIV の `swresample` が変換する (Windows のミキサーではない)。stream そのものは今と同じくメディアごとに開く |
| D3 | **出力の設定 (方式・機器・レート) は次に開くメディアから効く** | 決定 (Q4) | 再生中の stream を別の方式へ移す処理を作らない |
| D4 | 機器の解決は **開くときにだけ** 行う (通知を購読しない)。共有の「既定」も開く時点の既定 endpoint を解決し、**その ID の機器として開く** | 採る | 監視の状態を持たない。cpal 0.18 系の「既定機器」stream は既定の変更で `StreamInvalidated` 等を出す (r1 で確認) ので、ID 指定で開いてそれを避ける |
| D5 | 機器を握るのは **プレイヤーが生きている間** (一時停止中・タイル表示・別窓でも握る。今の「1 メディア = 1 stream」と同じ寿命) | 決定 (Q2) | 一時停止で放すと、再開時の開き直し・他アプリに取られていた場合の組み合わせが増える |
| D6 | **再生中の出力の喪失は、そのメディアの音声レーンを終わらせる** (途中で別の機器へ移さない) | 採る | 機器が消える・他アプリに奪われる・ドライバがレートを変えるは、まれか利用者の明示の操作。終わり方は既存の音声レーン喪失へ合流させ、新しい再生状態を足さない (§9.3) |
| D7 | ASIO のリセット要求 (機器付属の設定アプリでバッファの大きさを変えた等) は、**同じレートなら物理 stream を作り直して同じ source を付け直す** | 採る (例外) | 機器の設定アプリの操作は通常の操作なので、D6 の割り切りにしない。source は stream から独立しているので付け直しで済む。レートが変わった場合だけ D6 |
| D8 | 共有モードも自前の WASAPI 実装へ置き換える | 採らない | 今いちばん使われる `cpal` の共有の経路を作り直す危険の方が大きい |
| D9 | 一時停止中だけ放す・曲間だけ数秒握り続ける (猶予タイマー) | 採らない (今回) | タイマーの状態が増える。曲間の無音が実機で気になってから |
| D10 | **mIV Sound のレートは、DSP の所有権を取る stream のレートに合わせる**。違えば、その取得 (handoff) の中で mIV Sound をそのレートで作り直してから通す (r4。r3 の「プロセスの寿命で固定し、違えば通さない」は Q8 の回答で採らない) | 決定 (Q8) | 利用者の決定で、mIV Sound を通さない状態を作らない。作り直しを取得の中に置くと、作り直しの間は今の所有権の調停 (`resetting`) が他の pump の処理と Remote の取得を止めるので、作り直しと処理・配信の重なりを新しく扱わずに済む (CLAUDE.md の「閉じて作り直す」)。レートが変わるのは設定・機器が変わったときだけなので、作り直しはまれ (§8) |
| D11 | **消音は player 側の即時失効で行う** (FIFO の処理を待たない) | 採る | `audio-device` スレッドが別の要求を処理中でも、旧 player の破棄の直後から旧 source の音・時計の更新を止める (r1 P1-1) |
| D12 | **出力は demux が音声トラックを見つけたときだけ求める** | 採る | 音声の無い動画で排他の機器を握らない (r1 P2-4)。要求を出すのも ticket を待つのも demux スレッド (UI ではない) |
| D13 | **選んだ出力が使えないとき、別の機器へは自動で出さない** | 決定 (Q6) | ヘッドホンのつもりがスピーカーから鳴る事故を避ける。戻すのは「同じ endpoint の共有」(排他を使えなかったとき) だけ。それ以外は音なし + 通知 (映像は続く) |

## 5. 構造

### 5.1 出力の所有者: `AudioDeviceService` (`audio-device` スレッド)

- 新しいモジュール `src/video/audio_device/` (案)。プロセスに 1 本の `audio-device` スレッドと、そこへ要求を送る
  `AudioDeviceService` (`Arc`)。テストでは backend を差し替える。
- 起動の順 (r2 P2-2): 保存設定と起動時の override を確定 → service を作る → `ResolveStartupDspRate` を送る (§8.1) →
  共有のときだけ warm-up (§11)。今の warm-up は `src/lib.rs` 1807 行で設定の読み込みより前なので、設定確定の後へ移す。
- スレッドが所有するもの: `cpal` の host と device、開いている物理 stream (`cpal` の共有 / 自前の排他 / 自前の ASIO)、
  読み込んだ ASIO ドライバ、各 endpoint・ドライバを mIV のどの要求が使っているかの台帳 (§10)。
- 要求は 1 本の FIFO (`crossbeam_channel`)。機器を開く・形式を調べる・ドライバを初期化する処理は遅くなり得る
  (ドライバ次第)。**利用者の操作の間ずっと戻らない処理 (ASIO の設定画面) は置かない** (§7.4)。待ち行列の先頭に
  達した時点で、すでに `Closed` の要求の `Open` は実行しない。
  - `Open { request: Arc<AudioOutputRequest>, consumer, settings }` / `Release { request_id }`
  - `Enumerate { reply }` (環境設定の機器一覧)
  - `ResolveStartupDspRate { settings }` (起動時に 1 回、mIV Sound を最初に読み込むレートの見込み、§8.1)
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
     開いて開始できたら `Ready` (fallback でレートが変わっても、前の候補の buffer は使わない)。
  4. demux は `Ready` のレートで audio setup (`swresample`) を作る。**setup が成り立たない** (保存トラックから既定トラックへの
     戻りも失敗) ときは、今と同じく映像は続け、要求を `Lost(SetupFailed)` にする (物理 stream を放す。DSP を取得しない)。
  5. pump は `Ready` の buffer・レートで limiter・stretch・gain ramp・EOS tail を初期化してから最初の `AudioFrame` を受ける。
  6. `NoAudio` でトラックがある (出力を開けない) 場合も、demux は今と同じく audio setup をして `VideoInfo` の `has_audio`・
     `opened_audio_stream_index`・トラック一覧を作る (レートは mIV Sound の今のレート `MivSoundRate` §8.1 を使う)。そのうえで音声レーンを閉じる
     (再生側の `has_audio_effective` は false)。今も出力の失敗とデコーダの audio setup は独立していて、Remote の
     `remote_stream_start_inputs()` はこの metadata に依る (r2 P2-3)。実装担当はこの経路で Remote の開始条件が今と同じに
     なることを確かめる。
  7. 再生側は `NoAudio`・`Lost` を、今の `start()` 失敗・音声レーン喪失と同じ扱いへ合流させる (§9.3)。
  8. **再生できる条件を consumer で分ける** (r3 P2-1): Presentation は今のとおり「映像も実効の音声も無ければ失敗」。
     RemoteHeadless は、配信に必要な audio setup と metadata が成り立っていれば、ローカルの出力の失敗 (`NoAudio`) だけでは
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
  分 (最大 1 周期) が鳴り得るのは割り切る。UI から callback の終わりを待つ仕組みは作らない。
- service は `Release` を受けたら物理 stream を止めて破棄する。次の `Open` は FIFO でその後に処理されるので、同じ機器を排他・
  ASIO で取り直すときも順序が保たれる。
- D7 の付け直しは、要求が `Ready` のときだけ行う。物理 stream には世代を持たせ、旧世代の遅延した通知 (エラー・リセット) が
  新しい世代を止めないようにする。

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
- mIV Sound を使っていて既定の機器のレートが変わったとき、今は違うレートの前提で処理したまま鳴る (E2) が、次に再生するメディアの前に
  mIV Sound を作り直す (§8.3)。そのメディアの再生の始まりが作り直しの分 (数秒の見込み、実機で測る) だけ遅れ、mIV Sound の窓は
  開き直す。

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
- 注意の文 (排他・ASIO のとき): 「再生中は、ほかのアプリの音が出ません。音量は mIV の音量で調整します
  (Windows の音量は、機器によっては効きません)。」「排他で使えないときは、同じ機器を共有 (Windows のミキサーを通る) で
  鳴らしてお知らせします。機器が見つからない・ASIO を使えないときは、音を出さずにお知らせします。」
  mIV Sound を使っていてレートを変えた場合: 「mIV Sound は、次に再生するメディアの前に新しいレートで読み込み直します
  (数秒かかることがあります。mIV Sound の窓は閉じて開き直します)。」
- 一覧は画面を開いたとき (と「更新」ボタン) に service の `Enumerate` で取る。取得中は「読み込み中」、失敗は 1 行。
  **UI スレッドで機器を列挙しない**。ASIO の一覧はレジストリの登録名だけで、ドライバを読み込まない。
- 設定は次に開くメディアから効く (D3)。

### 6.4 いま鳴っている出力の表示

- 動画の右の情報欄と音楽ビューの状態行に 1 行: 例「出力: WASAPI 排他 / <機器名> / 44.1 kHz 32 bit float」。
  共有へ戻ったとき「出力: 共有 / <機器名> (排他を使えなかったため)」、音なしのとき「出力: なし (<理由>)」、再生の途中で
  失ったとき「出力: なし (<理由>、再生中に使えなくなりました)」。`AudioOutputRequest` の **今の状態** を表示する。
  mIV Sound を読み込み直している間 (§8.3) は「mIV Sound を <レート> で読み込み直しています」を出す。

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
  - PCM の 16 bit・24 bit packed・32 bit は、`WAVEFORMATEXTENSIBLE` で通らなければ通常の `WAVEFORMATEX` でも試す
    (r1 P2-2・r2 P3、Microsoft の Device Formats)。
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
  を入れる)。開くときにドライバの今のレートを問い合わせ、設定と違えば設定のレートを求め、受けなければ §9.1。未稼働時に 0 を
  返すドライバは、設定のレートを求めてから確かめる。
- ドライバを読み込む時期: その ASIO の stream が開いている間だけ (D5)。最後の stream を放したらドライバも放す。起動時・環境設定
  では読み込まない。
- **ドライバの設定画面**: mIV からは開かない (推奨、Q7)。設定画面が閉じるまで戻らないドライバでは `audio-device` スレッドの FIFO
  が止まる。機器の多くは付属の設定アプリを持ち、ASIO4ALL はドライバの初期化後にタスクトレイから開ける。FlexASIO は公式の GUI を
  持たず設定ファイルで変える (アプリの設定ボタンは何もしない、と FlexASIO の文書にある)。マニュアルで機器側の方法を案内する。
- リセット要求 (`kAsioResetRequest`・resync・レートの変更): メッセージの callback で受けたら、`audio-device` スレッドで物理 stream を
  閉じ、**ドライバの今のレートを問い合わせる**。設定のレートと同じなら同じ source で作り直す (D7)。違えば §9.3 (外で変えられた
  レートを mIV が設定値へ戻し直さない)。作り直しに失敗したら §9.3。作り直しの間は短い無音が入り得る。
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

r4 (Q8 の回答): **mIV Sound を通さない状態を作らない**。出力のレートが変わったら、次に再生するメディアの DSP の取得の中で、mIV Sound を
そのレートで作り直してから通す (D10)。r3 の「処理レートをプロセスの寿命で固定し、違うメディアでは通さない」は採らない。

### 8.1 mIV Sound のレートの所有者 (`MivSoundRate`)

- mIV Sound の 2 つの段 (ユーザー VST3・EffeTune) を読み込むレートは、1 つの値 `MivSoundRate` (プロセスに 1 つ、値と世代) が持つ。
  読み込みの 3 か所 (VST3 の起動時の読み込み・chain rebuild・EffeTune の読み込み、いずれも worker) は機器へ問い合わせず、この値で
  読み込む (今の `default_output_sample_rate()` の呼び出しを置き換える)。
- 値を変えるのは §8.3 の作り直しだけ。環境設定で VST3 の構成を変える chain rebuild は今の値で読み込み直す (レートを変えない)。
- 起動時の値: service が起動時に 1 回 `ResolveStartupDspRate` で見込みを決める。決め方は r3 の「処理レート」と同じ (共有は選んだ機器
  (既定なら起動時の既定 endpoint) の既定形式のレート、排他は `audio_output_sample_rate` か機器の既定形式のレート、ASIO は
  `audio_output_sample_rate` (ドライバを読み込まない)、見つからない・問い合わせの失敗は 48 kHz)。**最初のメディアで作り直さずに済む
  ための見込みで、正しさはこれに依らない** (違えば §8.3 で作り直す)。
  - 公開の条件に、UI・プラグインの読み込み完了・最初のメディアの Open を含めない (r2 P2-2。循環させない)。読む側 (worker) は確定を
    待ち、UI は待たない。
- 出力が `NoAudio` でトラックがあるときの audio setup (§5.3 の 6.) は今の値を使う (出力しないので、どの値でもよい)。

### 8.2 mIV Sound の適用条件と初回の取得

- **不変条件: ローカルの pump は、DSP の段が「有効・スロットあり・その段のレート = その stream のレート」のときだけ、その段を通す。
  DSP の所有権を取るときに、レートの違う段はその stream のレートで作り直してから通す (§8.3)**。レートの違いを理由に通さない状態は
  作らない。
  - 今もある「通さない」場合はそのまま (別の player が所有権を持っている、handoff の時間切れ、Remote が使用中、段の読み込み・reset の
    失敗)。どれも今の挙動で、この作業では増やさない。
- 取得の契機・適用判定 (`has_applicable_stage` ほか、所有権の要求・取得時の reset・seek の reset・通常の処理・PDC・前段 limiter・
  EOS tail・最後の flush) は今のまま。段の有効化・無効化の扱い (token を持っている間の段の追加など) も変えない (r2 P2-1)。
- 所有権を持っている間も、pump は block ごとに「段のレート = stream のレート」を見る (u32 の比べだけ)。§8.3 の手順を通っていれば
  常に同じだが、所有権の後に段が新しく読み込まれた場合 (起動時の読み込みが遅れて終わった・利用者が EffeTune を初めて開いた等。
  `MivSoundRate` の値で読み込む) に違うことがあり得る。違えばその block ではその段を通さず、今の「段の新規の有効化」
  (`newly_applicable_dsp`) と同じく取得し直しを起こす (その取得の中で作り直す)。スロットの無い段は比べない (r3 P3-3: 未読み込みの段の
  `sample_rate` は 0)。
- 初回の DSP 取得 (r2 P2-1): 今は autoplay で `begin_dsp_acquisition()` を呼び、metadata が無ければ `AwaitingMetadata` で待つ。
  新しい形では、出力が未確定 (`NotRequested`・`Pending`) の間も同じ待ちに含める (待つ条件に「出力の確定」を足す)。再生の意図と
  seek 先は今と同じく保持する。確定の後:
  | 条件 | 処理 |
  | --- | --- |
  | `Ready` かつ通せる段 (有効・スロットあり) があり、再生の意図あり | 今の初回 handoff に合流 (段のレートが違えば §8.3 の作り直し) |
  | 通せる段が無い・`NoAudio` | reserve しない |
  | `Lost`・映像あり | 待機中の handoff と所有権を終え、遅れた completion では再開しない。待っていた再生の意図と seek 先は、既存の dry で続ける経路へ渡す (利用者が pause 済みなら再開しない。r3 P2-3: 取得待ちは内部 pause を出していて (`video/mod.rs` 13081〜13089 行付近)、取り消すだけでは pause が残る。`video/mod.rs` 19314〜19357 行付近の既存テストが参考) |
  | `Lost`・音声だけ | terminal failure (§9.3) |
  | `Closed` | 待機と所有権を終え、続けない |

### 8.3 作り直しの経路 (DSP の取得の中)

- 手順 (今の handoff に 1 段足す):
  1. `begin_dsp_acquisition` → `request_dsp_handoff` → handoff worker が `wait_handoff` (今の 2 秒、`audio.rs` 307〜420 行付近)。
  2. `wait_handoff` が成功した時点で、この request が `resetting` を持つ (処理中の block が無く、Remote が所有していない。
     `dsp/coordinator.rs` の今の条件)。worker は、有効でスロットのある各段のレートとこの stream のレートを比べる。
     - すべて同じ → 今の reset → `Ready` (今と同じ)。
     - 違う段がある → `NeedsRate { handoff, rate }` を返す (handoff は `resetting` を持ったまま)。
  3. player は `LocalDspAcquisition::AwaitingRebuild { handoff, rate, requested_position }` へ移る (エンジンは取得の内部 pause のまま、
     時計も止めたまま。今の `Waiting` と同じ)。作り直しの所有者 `MivSoundRebuild` (App。UI スレッドの状態機械で、重い処理は worker) へ
     `RebuildRequest { rate, handoff, reply }` を送る。要求ごとの UI の起床口で返す (別の player・閉じた画面へ誤配しない)。
  4. `MivSoundRebuild` は一度に 1 本だけ動く。§8.4 の手順で両段を `rate` で作り直し、`MivSoundRate` を `rate` にしてから、player が
     まだ待っていれば `Rebuilt { handoff }` を返す。player は今の `Ready` と同じく seek → `grant()` → 再開する。
  5. 失敗 (段の読み込みの失敗・EffeTune の状態の保存の失敗。まれ) → 今の `ResetFailed` と同じく所有権を取り消し、そのメディアは
     mIV Sound なしで続け、ログ + 通知 (§9.4)。
- 待っている間の取り消し: pause・seek・close・別の player の取得は今の `Waiting` と同じ扱い (`cancel(request)`、利用者の pause は
  位置を保つ)。**作り直しそのものは取り消さない** (途中で止めると段が半端になる)。終わったら `MivSoundRebuild` が handoff を drop し
  (`resetting` が外れる)、次の取得は新しいレートを見る。遅れた `Rebuilt` では再開しない (request の照合は今の `is_desired` と同じ)。
- `resetting` を持ったまま作り直すので、その間:
  - 他のローカルの pump は所有権を持たない (reserve の時点で前の持ち主は外れている。今と同じ) → その間は dry。今の「所有権を
    持たない player は dry」と同じで、新しく増える状態ではない。
  - Remote の取得は `wait_handoff` で待つ。**作り直しの間は Remote の待ちの期限を延ばす** (coordinator に「`resetting` は作り直し中」を
    持たせ、Remote の 2 秒は作り直しの終わりから数える)。延ばさないと、作り直しのせいで Remote の配信が mIV Sound なしで始まる。
  - 環境設定の VST3 の chain rebuild、EffeTune の窓の操作・読み込みは `MivSoundRebuild` の後に並ぶ (§8.4)。
- 同時に 2 つの player がレートの違う stream を持つ場合 (レートを変えた直後に、前のメディアを別窓で開いたまま等): 再生する側が
  所有権を取るたびに作り直す。行き来すると毎回、作り直しの待ちが入る。レートを変えた直後だけの組み合わせなので、まとめる仕組みは
  作らない (気になれば別項目)。
- 今の E2 (Windows の既定の機器のレートが変わっても作り直さない) も、この経路で直る (次の取得で作り直す)。

### 8.4 作り直しの手順と、失われるもの

`MivSoundRebuild` は 2 つの段を順に作り直す。どちらも今ある部品の組み合わせで、新しく作るのは EffeTune の「実行中 → 読み込み直し」の
遷移だけ。

- **ユーザー VST3** (`vst3_enabled` でスロットがあるとき):
  - worker で、動いているプラグインの状態を bridge から取る (`snapshot_all_plugin_states_with_deadline`)。今の
    `snapshot_vst3_states_into_settings` は UI スレッドで最大 2 秒待つので、作り直しでは worker で取る (r1 P1-5)。窓の位置・表示中かも取る。
  - 今の chain rebuild (`vst3_actions.rs` 251〜340 行付近の worker) と同じく `disable` → `enable` → 各プラグインを `rate` と取った状態で
    `add_plugin` → 表示中だった窓を開き直す。状態を取れなかったプラグインは、設定に保存済みの状態で読み込む (今の chain rebuild と同じ)。
  - 取った状態は UI スレッドで設定へ書き戻して保存する (今の chain rebuild と同じ。値が同じなら代入しない、v3.3.1 §1.0b)。
  - 起動時の読み込み・環境設定の chain rebuild が動いている間は、その終わりを待ってから始める (今の chain rebuild の世代で並べる。
    実装担当が今の世代の扱いを確かめる)。`audio_plugin_migration` の待ちの間は今と同じく読み込まない (その段はスロットが無いので
    比べない)。
- **EffeTune** (`EffetuneRuntime::Running` のとき。新しい遷移 `Running → Reloading { rate, gui_visible } → Running`):
  - 今の終了時の状態の保存 (`CaptureQueue` の `begin_final_capture` / `wait_final_capture`) で、状態をファイル (`state_path`) へ書く。
  - **保存できなかったら作り直しをやめ、今の host を残す** (利用者の調整を失わないため)。そのメディアは今の `ResetFailed` と同じく
    mIV Sound なしで続き、知らせる (まれな失敗。§9.4)。
  - 保存できたら host を閉じ (今の終了の経路)、今の `load_worker` を新しい origin (`RateChange`) と `rate` で動かす (保存したファイル
    から読む。窓の位置・大きさも今の読み込みと同じく渡す)。`publish_running` で新しい世代を公開する。
  - 窓を表示していたら、読み込みの後で開き直す (今の `Loading { open_gui_when_ready }` と同じ)。
  - `Loading` (起動時の読み込み中) なら、終わってから比べる。`Idle`・`Unavailable`・`Failed` なら作り直さない (その段は使われていない。
    次に読み込むときは `MivSoundRate` の値で読む)。
  - `Reloading` の間の EffeTune への操作 (窓のボタン・MCP の `sound_chain` 等) は、今の `Loading` の間と同じ応答にする (実装担当が
    今の `Loading` の応答を確かめて合わせる)。
- **失われないもの**: チェーンの構成・プリセット・各プラグインと EffeTune の設定値 (どちらも状態を取ってから読み込み直す)・窓の位置。
  **mIV を終了して起動し直したときに残るものは、作り直しでも残る** (同じ保存の経路を使うため)。
- **失われるもの** (通知で知らせる):
  - プラグインの中の再生中の状態 (残響の尾・メーター・解析の履歴)。作り直しはメディアの再生の前 (取得の内部 pause の中) なので、
    そのメディアの音に途切れは入らない (再生の始まりが遅れる)。
  - mIV Sound の窓は閉じて開き直す。窓の中のスクロール位置・入力途中の文字など、保存されない画面の状態は戻らない。
  - **AI (MCP) の編集中** (`sound_locked`): host を閉じるので、編集のロックと「unlock の前の取り消し」の履歴が終わる。それまでに
    適用した変更は状態に含まれて残る。AI 側の次の呼び出しは、今の host が終わったときと同じ失敗を受ける (実装担当が今の MCP の挙動を
    確かめ、AI が古い状態を前提に続けないことをテストする)。ロックが外れるまで待つ案は、再生の始まりが AI の作業の終わりまで止まるので
    採らない。
- 通知 (トースト、作り直しのたびに 1 回): 「出力のレートが <前> から <新> に変わったため、mIV Sound を読み込み直しました」。AI の編集を
  終わらせたときは「AI の編集は終了しました (それまでの変更は残っています)」を添える。

### 8.5 別窓・Remote

- 別窓 (ほかの viewer context) の player: 所有権を持っていなければ今と同じく dry。持っていた場合は、新しい player の reserve の時点で
  外れる (今と同じ)。作り直しの後にその player を再生すると、レートが違えばまた作り直す (§8.3 の行き来)。作り直しは player 固有の
  items・cache・時計・キューに触らない (bridge はプロセスに 1 つの共有資源)。
- Remote の配信 (`clockless_transcode.rs`):
  - 作り直しは `resetting` の中でだけ起きるので、**Remote が所有権を持っている間 (`remote_owner`) には作り直さない**。Remote が
    持っている間のローカルの取得は、今と同じく時間切れで dry (今の挙動)。
  - 作り直しの間に Remote が取得を始めたら、期限を延ばして待つ (§8.3)。
  - Remote は bridge のレートに合わせて変換する今の仕組みのまま。ただし **今は handoff の前に bridge のレートを読む**
    (`clockless_transcode.rs` 2314 行付近の `processing_sample_rate()`) ので、待っている間に作り直されると、handoff の後の比べ
    (1534〜1558 行付近) で段を外す。そこで **handoff を得た後にレートを読み直し、変わっていればそのレートで変換を組み直す**
    (handoff を持っている間はレートが変わらない)。実装担当は 2314 行付近の構築の順を確かめ、handoff の後へ回せない理由があれば
    設計担当へ返す。
- Remote の headless player は **常に共有** を使う (今と同じ「開く時点の既定」。排他・ASIO の設定を使わない)。音声トラックがあれば
  出力を求め (D12)、開けなければ `NoAudio`。この player は一時停止のまま使われ、配信音声は時計なし worker なので配信には影響しない。
  `has_audio`・`opened_audio_stream_index` などの metadata は §5.3 の 6. で今と同じに作る。headless は一時停止のまま
  再生しないので DSP を取得せず、作り直しを起こさない (実装担当が確かめる)。
- headless の共有 stream が開いている endpoint を、ローカルが後から求めると §10 の表のとおり共有になる。headless を「機器を求めない
  player」にする案 (r2 P2-3 の推奨) は Remote の範囲の変更で、headless の衝突の行を減らせるが、今回は採らない (今の headless の
  経路を変えない方が、Remote の回帰の危険が小さい)。気になれば別項目にする。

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

| 共有: 選んだ機器はあるが開けない | 音なし | トースト (理由つき) |
| 排他の fallback の途中で Windows の既定が変わった | 再解決しない。最初に解決した endpoint の共有だけを試す | (上の行と同じ) |

- トーストは起動中に同じ理由・同じ機器で 1 回 (曲ごとに出し続けない)。情報欄の出力表示は毎回。
- 戻ったときも保存済みの設定は書き換えない (D4)。
- 共有へ戻ったときのレートは `Ready` が運ぶので、デコーダはそのレートで変換する (§5.3)。mIV Sound は §8.2 で dry になり得る。

### 9.2 Remote headless の `Open`

- 常に共有 (§8.3)。開けなければ `NoAudio`、トーストは出さない (ログだけ)。

### 9.3 再生中の出力の喪失 (D6)

- 対象: `cpal` の共有の error callback (r2 P2-5: 0.18.2 の WASAPI はエラーで出力ループを抜けるので、**error callback はすべて出力の
  喪失として扱う**。ループを抜けない種類があれば、実装担当が 0.18.2 のコードと有効にする feature で確かめてログだけにする。r3 P3-7: `realtime`
  feature 有効時の優先度設定の失敗は通知の後も続く。既定機器の変更の通知も続くが D4 の ID 指定で起きない)、`play()` 後の
  非同期の開始失敗、排他の `AUDCLNT_E_DEVICE_INVALIDATED` と音声 event の途絶、ASIO のレートの変わったリセット・作り直しの失敗・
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
mIV Sound の作り直しの失敗 (段の読み込みの失敗・EffeTune の状態の保存の失敗) も同じく、ログ + 通知で終え、そのメディアは今の
`ResetFailed` と同じく mIV Sound なしで続ける (§8.3)。EffeTune の状態を保存できなかったときは今の host を閉じない (利用者の調整を
失わない)。作り直しの再試行は作らない (次の取得で、レートが違えばまた作り直しを試みる)。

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
  所要 ms・成否・戻りの理由)、`output_ready` (要求から確定までの ms)、`output_revoke` (失効から物理的な解放までの ms)、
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
**Q8 は A を採らない**: mIV Sound を通さない状態を作らず、レートが変わったら次に再生するメディアの前に作り直す (§8。B の作り直しを、
その場ではなく次の再生の取得の中で行う形)。下の各問は記録として残す。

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
  - A (推奨): 別の機器へは自動で出さない。排他を使えないときだけ同じ機器の共有で鳴らす (このときは Windows のミキサーを通る。
    知らせる)。それ以外 (機器が見つからない・ASIO を使えない) は音なし (映像は続く) + 通知。
  - B: Windows の既定の機器 (共有) で鳴らす (ヘッドホンのつもりがスピーカーから鳴ることがある)。
- **Q7 ASIO ドライバの設定画面**: A (推奨): mIV からは開かない。機器側の方法 (付属の設定アプリ、ASIO4ALL はタスクトレイ、FlexASIO は
  設定ファイル) をマニュアルで案内する。設定画面が閉じるまで戻らないドライバで出力の処理が止まるため。B: 開くボタンを置く
  (`asio-sys` への binding の追加と、開いている間の扱いの設計が要る)。
- **Q8 出力レートを変えたときの mIV Sound** (「mIV の処理はそのまま通す」の例外) **→ 回答: A は採らない。§8 の作り直しに決定**:
  - A (推奨): mIV Sound は起動時の設定のレートで動き続ける。設定のレートを変えたら、次の起動まで、レートの違うメディアでは mIV Sound を
    通さない (知らせる。音量・正規化・安全リミッタ・再生速度は効く)。排他を使えず共有へ戻ってレートが違ったときも、そのメディアでは
    通さない (再起動しても、その機器が排他で使えない間は同じ)。
  - B: その場で作り直す (実行中の EffeTune の状態の受け渡しの新設、別窓・Remote が使用中の調停。+1 週間以上)。
- **Q9 機器の設定アプリでレートを変えたとき** (ASIO): 再生中のメディアの音はそこで終わり (映像は続く)、次のメディアから設定のレートで
  開き直す (推奨。D6)。同じレートでバッファの大きさだけ変えた場合は、stream を作り直して同じメディアの再生を続ける (D7。作り直しの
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
- §8 (r4 の作り直し):
  - VST3 だけ違う・EffeTune だけ違う・両方違うで、取得が `NeedsRate` → 作り直し → `grant` に進み、待っていた再生の意図と位置で
    再開する。作り直しの後は所有権の要求・reset・処理・PDC・tail・flush が同じ判定に従う。
  - 作り直しの間、他のローカルの pump が段を通さない。Remote の取得は期限を延ばして待ち、作り直しの後のレートで配信を組む
    (`clockless_transcode.rs` の handoff の後のレートの読み直し。今の `rebuilt_user_bridge_rate_mismatch_removes_only_user_stage` を、
    作り直しとの組み合わせに広げる)。
  - 作り直しの間の pause・seek・close・別の player の取得: 作り直しは最後まで進み、`MivSoundRate` が新しい値になり、遅れた
    `Rebuilt` で再開しない。pause は位置を保つ。
  - VST3: 状態を worker で取り (UI スレッドで待たない)、新しいレートで読み込み、設定へ書き戻す (値が同じなら代入しない)。表示中の
    窓を同じ位置で開き直す。状態を取れないプラグインは保存済みの状態で読み込む。起動時の読み込み・環境設定の chain rebuild と
    重なったら並ぶ。
  - EffeTune: `Running → Reloading → Running` で状態が保たれ、窓を開き直す。状態の保存に失敗すると今の host が残り、そのメディアは
    mIV Sound なしで続いて知らせる。`Loading` 中は終わってから比べる。`sound_locked` の間の作り直しで、ロックが終わり、適用済みの
    変更が残り、AI 側の次の呼び出しが今の host の終了と同じ失敗を受ける。
  - レートの違う 2 つの player の行き来で、取得のたびに作り直し、別の player の時計・キュー・出力に作用しない。
  - pump の block ごとの比べ: 所有権を持った後に違うレートで読み込まれた段を通さず、取得し直して作り直す。スロットの無い段
    (`sample_rate` = 0) を比べない。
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
  - 起動の順: 起動時の見込みのレート (`ResolveStartupDspRate`) の確定を遅らせても UI が動き、プラグインの読み込みと最初の Open が
    互いを待たない。
  - headless の出力の失敗: 映像つきと音声だけの両方で、`opened_audio_stream_index` を保ち、`remote_stream_start_inputs()` の取得まで届く (r3 P2-1)。
  - 時計の書き戻し: 実サンプルの取り出しの後に `Lost` → Wall anchor の設定 → 旧 callback の残りが動いても、Audio anchor を書き戻さない (r3 P2-2)。
  - DSP 取得待ちの間の `Lost`: 映像ありは待っていた再生の意図で dry に続く、pause 済みなら再開しない、音声だけは terminal failure (r3 P2-3)。
  - readiness の逆順: `BufferReady → FirstFrameReady → InfoReceived`、音声だけの `BufferReady → InfoReceived` で latch が残る (r3 P3-4)。
  - DSP の通常経路: `Ready` の時点で未読み込みの段が、再生中に読み込み・有効化されると通る (r3 P3-3)。
  - 共有 → 排他: 自分の共有 stream がある endpoint では、排他 backend の初期化を呼ばない。
  - ASIO A・B: B を選んだとき A を一度も読み込まない。作り直しの失敗はレーン喪失へ合流。
  - 音声だけの terminal failure: `first_tick_keeps_audio_only_terminal_reason_when_info_is_also_ready()` を 2 つの理由で。
  - 依存: `asio-output` 有効の依存グラフに `cpal` の `asio` feature と registry の `asio-sys` が無い (§15)。
- 設定: 環境設定で選ぶ → OK → 保存 → 次の `Open` の要求に載る、まで通し (メモリ「新設定は編集→OK→効果まで通しで」)。
  `settings_transfer` の分類のテスト。UI のスナップショット (新しい段)。
- ビルド: `asio-output` 無効で今までどおり通る。有効で `CPAL_ASIO_DIR` が無い・中身が足りないときは、通信も一時ディレクトリの参照もせず
  止まる (§15)。

### 14.2 実機 (サブ PC の担当へ依頼。エージェントはメイン PC で製品を起動しない)

- サブ PC (ASIO の機器 1 台) とサブ PC2 (ノート PC、WASAPI 排他) で、試験用の data-dir の portable ビルドを使う。ASIO の
  ビルドには SDK が要るので、配る試験ビルドは契約・SDK の置き場所が決まってから (Q3)。
- シナリオ (案): 共有の既定 / 共有の機器指定 / 排他 (既定レート・44.1・96) / ASIO (レート 2 種) のそれぞれで、動画・音声ファイル・
  動画→音声モードの再生、seek、一時停止、再生速度 1.5x、mIV Sound 有効 (レートが起動時と同じ・違う。違うときの作り直しの待ち時間を perf event で測る、mIV Sound の窓を開いたまま、AI の編集中)、曲送り (無音の長さを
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
   手続きの間でもよい (FAQ)。v6.4 の公開日との関係は Q3 のとおり、間に合わないと分かった時点で相談する。
8. **表示**: 「ASIO is a registered trademark of Steinberg Media Technologies GmbH」を、製品サイト・文書・アプリの UI など該当する
   ところに置く (Q5)。商標と ASIO Compatible Logo の使い方は契約書と Usage Guidelines に従う。ロゴの素材は SDK に含まれる (FAQ)。
   mIV はロゴを使わない予定 (Q5)。置き場所の細目は Usage Guidelines で確かめる (未確認)。
9. **費用**: 無い (FAQ: royalty-free。申請・SDK の取得・更新・製品ごと・販売数ごとの費用は挙げられていない)。必須の有料の認証も無い。
10. **SDK の扱い**: SDK を単体で再配布しない (FAQ)。リポジトリに入れない (§15)。ビルド機での置き場所・バックアップの扱いは、
    契約書を読んでから決める (未確認)。


## 16. 公開文書 (実装と同時に更新)

- マニュアル (`htdocs/mimageviewer/manual/` の動画・音声の設定の節): 出力方式・機器・レート・注意 (排他中は他のアプリの音が出ない、
  Windows の音量は機器によって効かない、mIV の処理はそのまま通る、使えないときは音を出さずに知らせる、ASIO の設定は機器付属の
  アプリで、レートを変えると mIV Sound を次の再生の前に読み込み直す (窓は開き直す))。版固有の説明・実装用語は書かない (「WASAPI 排他」「ASIO」は機能名として書く)。
- 製品ページ (`htdocs/mimageviewer/index.html`): 音のカードに 1 文 (`python scripts/check_site_cards.py`)。ASIO の表示文 (Q5)。
- `privacy.html`: 通信は増えない (機器へ出すだけ)。設定が増えるだけで項目を足す必要は無い見込み (実装時に確かめる)。
- 設計文書: `video-architecture.md` (`audio.rs` 節・Remote 節)、`async-architecture.md` (スレッド表の「音声出力 warm-up」
  「動画音声 RT 出力」を `audio-device` と backend ごとに書き直す)、`ui-responsiveness.md` §4、`architecture-overview.md` の
  モジュール表、`native-dependencies.md` (ASIO SDK と patch)。
- UI 文言を変えたら `python scripts/check_ui_glyphs.py`。

## 17. 実装の段取り (案)

1. `cpal` を 0.18 系へ上げる (§6.2 の移行)。`AudioDeviceService` と `SharedCpal` で今と同じ動作 (開く時点の既定 endpoint の共有) を
   再現し、`AudioOutputRequest` (§5.3)・即時失効 (§5.4)・readiness の再評価 (§5.3)・出力喪失のレーン終了 (§9.3)・mIV Sound のレートの所有者 (§8.1)・
   DSP の適用条件と作り直し (§8.2〜§8.5) に置き換える。EffeTune の `Running → Reloading` の遷移と Remote の handoff の後のレートの読み直しは、1 の中で別のコミットにする。ここで E1〜E3 が直る。**ここがいちばん大きく、共有モードを含む再生の土台を変えるので、独立実装
   レビューをここで 1 回受ける。**
2. 段 1: 機器の選択 (設定・環境設定の画面・`Enumerate`・ID での選択・§9.1 の「見つからない」・§10 の表)。
3. 段 2: `WasapiExclusive` (形式・変換・描画スレッド・戻り方・喪失)。
4. 段 3: `AsioDirect` (`asio-sys` の patch・feature・ドライバの時期・リセット)。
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
