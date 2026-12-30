# 音楽ビュー(music)機能 — 本体 mIV 統合計画

Status: 計画 v1（着手前レビュー用のドラフト）。
実装は **Claude Code**、各インクリメントのレビューは **Codex**（前回=comic 統合と同じ運用、
`docs/comic-integration-plan.md` §0/§9 を踏襲）。仕上げの実機目視は **ユーザーが GUI で手作業**。
対象ブランチ: `master`（lab を初回 `--no-ff` マージ。`crates/music-core` は本体の依存）。

ラボ（`tools/music_lab` + `crates/music-core`、実装 Codex）で作った音声再生・解析・タイムライン
表示機能を、本体 mImageViewer（`C:\home\mimageviewer`、master）へ統合する計画。

> 本書は **契約書**。実装はインクリメント順・受け入れ基準に従う。「全部結合して」を避けるためのもの。
> 差分が出たら本書を先に更新してから実装する。着手前にユーザーがレビュー＆承認する
> （特に §4 設計決定・§7 パリティ表＋配線コントラクト・§8 インクリメント）。
> mIV 側の参照行番号は **目安**（master が並行更新中。関数名で探し実装時に再確認）。

---

## 0. このドキュメントの使い方・運用ルール

- comic 統合（`docs/comic-integration-plan.md`）が「ラボ→本体」で完全パリティを達成した実績が
  あるので、その運用（3原則 + 小インクリメント + モデル項目パリティ表 + 毎回 Codex レビュー）を
  そのまま踏襲する。
- **music 固有の追加**: comic は「状態レスの overlay を1枚焼く」だけだったが、music は
  **再生・デコード・並行ワーカー・共有サブシステム（動画エンジン / VST3 / detached viewer）**が
  絡む。よってパリティ表（§7）に加えて **サブシステム配線コントラクト（§7.9）**をもう1枚持つ。
  バグはモデル項目の付け忘れではなく、配線部（並行処理・再生ライフサイクル）に出る。

---

## 1. 前回（comic / 補正レイヤー）の反省と再発防止の原則

前回までの手戻り＝「一部の機能だけ／違う形で結合された」。原因は **曖昧な指示** と
**網羅リスト・完成定義の不在**。対策（comic §1 の3原則 + music 用の第4）:

1. **再実装しない（再利用する）**: 解析ロジックは `crates/music-core`（egui / cpal / FFmpeg / VST3
   非依存の純ロジック、`rustfft` + `serde` のみ）。mIV から依存追加して**書き直さず**呼ぶ。
   再実装しなければ「違う形」になりようがない。
2. **モデル項目ベースのパリティ表**（§7）で一つずつ消し込む。「一部だけ」を機械的に防ぐ。
3. **小インクリメント＋受け入れ基準＋毎回レビュー**（§8〜9）。各単位で「ラボと同じ見え/音」を
   実機確認 → Codex レビュー → コミット。
4. **（music 固有）サブシステム配線コントラクト**（§7.9）: 再利用できない部分（再生=動画エンジン、
   デコード=FFmpeg、VST3、worker/cancel 境界、grid/viewer ライフサイクル）を別チェックリストで
   網羅。ラボ計画書の「本体統合用の非同期境界」表を本体の実識別子に接続する。

---

## 2. 基本方針: 二段の再利用で最大 de-risk

### 2.1 `music-core` を書き換えず再利用（解析・データモデル）

- `crates/music-core` は **egui 非依存の純ロジック**。公開契約（`crates/music-core/src/lib.rs`）:
  - `analyze_stereo_timeline(stereo_samples: &[f32], sample_rate: u32, config: AnalysisConfig) -> TimelineAnalysis`
    — **インターリーブ stereo f32 PCM を食わせるだけ**。デコーダ非依存（これが後述の de-risk の核）。
  - `TimelineAnalysis { analysis_version, stream, config, bins: Vec<WaveformBin>, beat_grid }`
    （`TIMELINE_ANALYSIS_VERSION = 1`）— キャッシュする確定物。
  - `SpectrumAnalyzer`（FFT plan / window を再利用する常駐アナライザ）、
    `spectrum_analysis_from_stereo_window` / `spectrum_bands_from_stereo_window`。
  - 型: `MediaVisualMode { Video, Music }` / `MusicModeSource { AudioFile, VideoAudioOnly }` /
    `MusicBookmark { id, position_secs, title }` / `MusicTimelineLayout` / `BeatGrid` /
    `EffectChain`（VST3 差し込み境界の trait）。
- **許容される追加**: ロジック書き換えは不可。**純粋・加法的なヘルパー + 単体テスト**は可
  （comic の `scale_scene` 方式）。
- `tools/music_lab`（egui アプリ、158KB の `main.rs`）は **UI 参照実装**。mIV 側 UI は mIV 作法で
  書き直す。**symphonia は本体に入れない**（lab 専用。本体のデコードは FFmpeg。§2.2）。

### 2.2 本体 `VideoPlayer` を再利用（再生・VST3・normalize）

> ⚠️ **2026-07-02 訂正（重要）**: 当初「`VideoPlayer` は音声のみファイルをそのまま再生できる」と
> 記載したが**誤り**だった。`run_decoder`（demux thread、`src/video/decoder.rs:1919`）は
> `input.streams().best(Video)` が None だと `"動画ストリームが見つかりません"` で即エラー終了する。
> 素の音声ファイル（映像トラック無し）は現状の engine では再生できない。**再生前提として
> engine の audio-only 対応が必要**（下記 §2.2.1）。それ以外（audio pump / VST3 / normalize /
> clock の wall・audio フォールバック / position・duration・seek）は既に audio-only を許容する。

#### 2.2.1 engine の audio-only 対応（Inc 3 の前提・実装方針確定 2026-07-02）

engine は **音声側は既に Option 設計**（`audio_setup: Option<AudioSetup>`、`has_audio` で
clock を wall/audio 切替、無音動画で `mark_audio_inactive()`）。**映像側に同じ Option 設計を
入れる**のが確定方針（案A・in-place 統一。ユーザー承認 2026-07-02）:

- `run_decoder` 冒頭で `video_stream` を **Option 化**（None でも即エラーにしない）。video も
  audio も無ければそこで初めてエラー。
- 映像セットアップ（`decoder.rs:1926-2036`: params / HW decode open / src・dst 寸法 / fps / sar /
  interlaced）を **`Option<VideoSetup>` にまとめる**（既存 `Option<AudioSetup>` と対称。
  video 有り = Some、audio-only = None）。
- 映像 decode thread spawn（`2455-2508`）、demux ループの video packet routing、join/cleanup、
  `VideoInfo`（width/height/fps/sar は None 時 0、codec は "none"）、perf ログを **`video_setup`
  の有無で gate**。`video_setup=Some` の分岐は現状と**バイト等価**に保つ（動画リグレッション回避）。
- **統一の効能（Inc 7 と一本化）**: gate を `video_active = video_setup.is_some() && !video_output_disabled`
  にすれば、**「映像トラック無し（audio-only ファイル）」と「Inc 7 の映像 OFF トグル」が同一機構**に
  なる。Inc 7 は video_stream を持つファイルに `video_output_disabled` フラグを立てるだけで、
  映像 decode/描画をスキップして音声継続（＝audio-only と同じコード経路）。
- **リスクと担保**: コア動画経路への in-place 改修なので、① Some 分岐を現状等価に保つ ②
  Codex レビュー（decoder 差分を重点）③ ユーザー実機で「音声が鳴る」＋「既存動画が無傷」を検証。
  実機テストできないため盲目実装。native presenter は audio では使わない（`native_output_config=None`）
  ので presenter の frame 依存問題は回避される。
- 影響ファイル: `src/video/decoder.rs`（run_decoder 1919/1926-2036/2229-2253/2455-2508/demux loop/
  join）、`src/video/mod.rs`（VideoInfo `has_video`、InfoReceived 配線、headless EOF drain、
  audio-only の output 失敗をエラー化）、`src/video/engine/state.rs` + `engine/actor.rs`（下記
  ReadinessLatch 対称化）。clock / audio.rs は変更不要（既に audio-only 許容）。

##### 2.2.1a 設計レビュー反映（2026-07-02、Codex round 1 + 自己調査）

decoder.rs の Option 化だけでは**再生が開始しない/末尾が切れる/音楽ファイルが誤判定される**。
設計レビューで判明した追加の video-mandatory 結合と対応（実装対象に追加）:

- **【P1】engine の ReadinessLatch が FirstFrameReady 必須**（最重要）。
  `engine/state.rs` の `ReadinessLatch::is_ready(has_audio)` は has_audio に関係なく常に
  `first_frame`(=FirstFrameReady) を要求する。FirstFrameReady は表示済み video frame 由来
  （`mod.rs` の `flush_first_frame_ready`）なので、映像 thread の無い audio-only では永久に
  来ない → engine が Buffering から抜けず**再生開始しない**（buffering timeout の抜け道も無い）。
  対応 = `has_audio` と対称に **`has_video` を導入**: `DecoderEvent::InfoReceived` に `has_video`
  を載せ、`EngineActor.has_video`（既定 true で既存経路は不変）を保持、
  `is_ready(has_audio, has_video)` を「has_video のときだけ first_frame 要求 / has_audio のときだけ
  buffer_ready+anchor 要求 / どちらも無ければ false」に。`try_transition_from_buffering` の
  anchor 選択は既存の「has_audio→audio anchor / else→first_frame anchor」で audio-only は
  audio anchor を選ぶ（is_ready 以外は変更不要）。
- **【P1】添付画像(cover art)を video stream と誤認**。MP3/FLAC/M4A の埋め込みジャケットは
  FFmpeg で `AV_DISPOSITION_ATTACHED_PIC` の video stream として見える。`best(Video).is_some()`
  だと**大半の音楽ファイルが「映像あり」と誤判定**され、静止画 1 枚を HW decode しに行く。
  対応 = video stream 選択時に `ATTACHED_PIC` disposition を除外する（= 「timed playable video」
  だけを video とみなす）。除外後に video が無ければ audio-only 扱い。
- **【P1】headless(non-native) EOF が audio drain を待たない**。native 経路（`mod.rs:5688-`）は
  `audio_drained`+`quiet_ticks` で末尾音声を出し切るが、audio-only が通る non-native 経路
  （`mod.rs:5885-`）は `is_eof_reached() && future_frames.is_empty() && latest_renderable.is_none()`
  で**即** EofReached を発火する。audio-only では後者 2 条件が常に true なので、demux が読み切った
  瞬間（＝pump にまだ数秒の buffered audio が残る時点）に停止し**末尾が切れる**。対応 = non-native
  EOF 条件に native と同じ audio-drain gate を足す（has_audio 有効時のみ）。
- **【P2/対応】audio-only で audio output 起動失敗**（`self.audio.is_none()`）は has_video=false と
  重なると playable output ゼロ。Buffering 固着より **open エラー**として表面化させる
  （player error/`DecoderEvent::Failed`）。
- **【P2/留意・実機検証項目】paused-seek / frame-step**: 表示 frame が無い audio-only では seek
  override 解消が video と別経路。seek-while-playing は BufferReady 再 promote で成立見込み。
  frame-step は音声では無意味操作。Inc 3 では seek/一時停止を実機検証し、paused-seek が固着する
  場合のみ追加対応（当面は video と同一 readiness 経路に委ねる）。
- **構造判断**: Codex は `Option<VideoRuntime>`（sender/queue/join を束ねる）を推奨したが、
  「Some 経路をバイト等価に保ち動画リグレッションを避ける」を最優先し、**video routing block
  （最ホットな ~130 行）を字面等価に保つ**ため、video 用 channel は常に生成し、audio-only では
  rx を drop して thread を spawn しない構成にする（`video_stream_idx: Option<usize>` で routing を
  自然に unreachable 化 + seek Flush / EOF send / join の 3 箇所だけ gate）。「死んだ receiver への
  send」は上記 gate と routing block の unreachable 化で封じ、その旨コメントを残す。

**実装完了 (2026-07-02)**: 上記方針で `src/video/{decoder.rs,mod.rs,engine/state.rs,engine/actor.rs}`
を改修。build 緑 + lib 2009 / engine 104 / bin 3109 test 緑 + fmt clean。Codex code review
(round 2) = **P1 なし**、video 経路のバイト等価・engine 対称化・gate・drop 順を確認済み。P2 2 件を
反映: ① attached-pic 除外は `best(Video)` filter だけでなく非 attached-pic stream を find() で
再探索する形に強化 (real video + cover art で real を取り逃さない) ② audio-only は
`displayed_frame_seq==0` を preparing 扱いしない (has_video gate、Paused/Eof での 50ms repaint spin
を回避)。P3 (headless EOF drain が compressed audio_pkt_rx の消費完了までは観測しない) は既存 native
gate と同一制約のため据え置き。実機検証 (音が鳴る / seek / 一時停止 / 既存動画無傷) はユーザー担当。

以下は audio-only engine 対応が入った後に成立する再利用のまとめ:

調査で判明した最重要点: engine を audio-only 対応にすれば **`VideoPlayer` が音声のみファイルも再生できる**。

- `VideoPlayer::open(...)`（`src/video/mod.rs:4031`）は FFmpeg で開き、`EngineActor.has_audio`
  （`src/video/engine/actor.rs:92`）で音声トラック有無を追跡。音声は
  `start_audio_output(clock, audio_rx, dsp_bridge)`（`src/video/audio.rs:586`）→ audio pump が
  **normalize gain → VST3 `process_block`（`dsp_bridge`）→ limiter → cpal ring buffer** を実施
  （`src/video/audio.rs:1096` 以降）。
- 公開メソッド（`src/video/mod.rs`）: `toggle_play` / `set_playing` / `seek(secs)` /
  `position_secs` / `duration` / `volume` / `set_volume` / `is_muted` / `set_muted` /
  `normalize_gain` / `set_normalize_gain` / `set_playback_speed`。
- **帰結**: ラボの cpal 簡易プレイヤーは本体に持ち込まない。音声ファイル再生は
  「**GPU 映像出力を無効化した `VideoPlayer`**」で行い、**再生・seek・音量・normalize・VST3 が
  そのまま手に入る**。ラボ計画書の「本体統合時は cpal を動画エンジンへ置き換える」がこれで確定。
- これにより music 統合の再利用率が comic 並みに上がり、新規実装は「解析ワーカー + 音楽ビュー UI +
  ブックマーク + 動画→音声モード」に絞られる。

---

## 3. 機能の全体像

### 3.1 ラボで完成済み（`music-core` + `music_lab`）
- stereo waveform bin / low-mid-high energy / loudness / 簡易 BPM・beat/bar grid（`WaveformBin`/`BeatGrid`）
- 30〜60秒 1 行の DJ 風カラー波形タイムライン + メトリクスレーン（loudness+bass root / key）
- MIDI 半音 spectrum analyzer（`SpectrumAnalyzer`、多解像度 FFT）
- 部分解析ストリーミング（decode 中に約5秒単位で timeline を先出し）

### 3.2 本体でのユーザー要件（2026-07-01 確定）

**更新 (利用者 2026-10-08 / §1.347):** 以下の音楽アイコン固定と D2 は初期決定の履歴。次版の一覧・詳細 hover・Remote は同名 sidecar > MP3 先頭 ID3v2 の前面表紙優先 > アイコンへ更新する。音声マーク三択と既存動画 sidecar 設定の共有を採用。再生画面の表紙・波形サムネ・手動 pin は追加しない。[現在の仕様](audio-album-art-plan.md)。

- **音声ファイルのサムネ**: **音楽アイコン固定**（波形サムネ・代表画像なし＝サムネワーカー不要）。
- **右パネル**: 動画のように **タグ表示・設定部分 ＋ 音楽データの情報表示**（format / 長さ /
  sample rate / channels / bitrate / 埋め込みメタ）。
- **左パネル**: **ブックマーク一覧**（代表サムネ・チャプター表示なし）。**ユーザーが名称設定可能**、
  **ブックマークのインポートあり**（追加/削除/改名/クリックでその位置へジャンプ）。
- **上の情報バー ＋ 下のシークバーは常に表示**（動画の HUD 自動 hide と違い、音楽ビューは常時表示）。
- **VST**: 動画と同様に **上バーで切り替え可能**。
- **動画→音声モード**: 動画再生中に音声モードにしたら **動画の映像をカットして** この音声再生機能
  （タイムライン/スペクトラム）に切り替える。位置・音量・VST 状態は引き継ぐ。

---

## 4. 確定した設計決定（ユーザー承認待ち）

| # | 項目 | 決定 |
|---|---|---|
| D1 | 再生エンジン | **本体 `VideoPlayer` を再利用**（映像出力を無効化した headless 再生）。ラボの cpal プレイヤーは本体に持ち込まない。デコードは **FFmpeg**（symphonia は本体に導入しない）。§2.2 |
| D2 | サムネ | **音楽アイコン固定**。サムネ生成ワーカー無し。`ThumbnailState` は Audio を特別扱いして固定アイコンを描く。 |
| D3 | フルスクリーン表示形態 | 音声ファイルは **native video presenter を使わず**（映像面が無い）、通常 egui viewport に「タイムライン canvas + 上情報バー + 下シークバー + 左右パネル」を描く。**上情報バー・下シークバーは常時表示**（自動 hide しない）。 |
| D4 | 右パネル | **動画アイテムの右パネル経路（タグ chips / ★ / 設定）をミラー** ＋ 音楽情報ブロックを追加。`src/ui_metadata_panel.rs` は現状 **画像のみ**（動画/ZIP/PDF は None、`ui_metadata_panel.rs:475` の注記）なので、動画のタグ/設定がどの経路で出ているか実装時に確認して合わせる（§11）。埋め込みメタ値内の HTTP(S) URL も動画と同じ `ui_text_links` でリンク化し、外部ブラウザを開く前に再生を一時停止する。 |
| D5 | 左パネル | **ブックマーク一覧専用**（音声時のみ有効）。`ui_adjustment_panel.rs` の左パネル geometry（`LEFT_PANEL_WIDTH=292.0`）とタブ機構を流用し、音声用のブックマークタブ/パネルとして描く。代表サムネ・チャプターは出さない。命名/追加/削除/改名/ジャンプ。**インポート/エクスポートは動画の既存機構と同一フォーマットを再利用**（D5.1）。 |
| D5.1 | ブックマーク import/export | **動画のブックマーク機構をそのまま再利用**（ユーザー確定 2026-07-01「フォーマットは動画と同じ」）。フォーマットは純関数モジュール `src/video_bookmarks_parser.rs`（`parse_chapter_text` / `format_chapter_lines`）= `mm:ss タイトル` / `h:mm:ss タイトル`（markdown リンク耐性・ms 精度・秒 floor の互換モード）。import = 動画と同じ一括登録ダイアログ（貼り付け→プレビュー→エラー行表示）、export = クリップボード（`seconds_only` トグル）、現在位置に追加 = 動画の `KeyAction::VideoBookmark`（既定 `B`）と同系。保存も動画のブックマーク保存経路を音声 path key で共有（別テーブルを作らず動画機構に相乗り、`music-core::MusicBookmark` は左パネル表示用の変換型）。 |
| D6 | VST3 | **既存 audio pump のチェーンを共有**。`VideoPlayer::open(...)` に `dsp_bridge` を渡すだけで normalize→VST3→limiter を通る。上バーに VST3 トグル（`overlay_draw.rs` の `NativeOverlayCommand::ToggleVst3Gui` / `NativeTopButtonGlyph::Vst3` を音楽ビューにも）。追加配線はほぼ不要。 |
| D7 | 動画→音声モード | `MediaVisualMode::Music` + `MusicModeSource::VideoAudioOnly`。**同一 `VideoPlayer` の映像面のみ停止/隠蔽**し、音声は継続。位置・音量・VST を引き継ぐ。逆トグルで映像復帰。**状態は記憶しない（セッション中の一時トグル、永続スキーマ無し）**（ユーザー確定 2026-07-01）。**最難関につき単独 Inc（§8 Inc 7）に隔離**。 |
| D8 | 永続化 | **タイムライン解析は永続化しない = in-memory LRU（2026-07-03 方針転換）**。当初は中央 `audio_analysis.db`（SQLite）に `TimelineAnalysis` を保存する設計だったが、**spectrum が再生位置 ±1 秒窓のため全尺 PCM を毎回デコードする**ので、永続キャッシュが節約するのは解析パスだけで実利が薄い（progressive 表示で miss 体験も滑らか）。→ 直近 N 曲（`MUSIC_ANALYSIS_LRU_MAX=6` 件 or `MUSIC_ANALYSIS_LRU_MAX_BINS=150万` bin 予算のどちらか先）だけ timeline と完了ベースの組をメモリ保持し、セッション内の A/B 切替を即時にする（`src/app.rs` `music_analysis_lru`）。ブックマークは動画 `video_bookmarks.rs` 経路に相乗り（別テーブル無し、D5.1）。row texture / spectrum frame / playback buffer は transient。 |
| D9 | 解析経路 | **再生と独立した解析ワーカー**が FFmpeg でファイルを PCM decode → `analyze_stereo_timeline`。再生 pacing と非同期。spectrum は同じ全尺 PCM から再生位置周辺 ±1 秒をスライスする。UI スレッドで解析しない。 |
| D10 | ロジック | `music-core` を再利用（§2.1）。加法ヘルパーのみ許容。 |
| D11 | マイグレーション | **新機能＝未リリース**。旧 mIV データからの移行は不要（コミットにその旨記載）。ラボ `.music.json` からの取り込みは別途指示があるまで行わない。 |
| D12 | 運用 | 実装 = Claude Code、レビュー = Codex（各 Inc、read-only、同一 Inc は resume）、仕上げ実機 = ユーザー GUI。 |
| D13 | 音量ノーマライズ | **動画と同じ設定に従う**（音声専用トグルは新設しない。既存ノーマライズ設定が ON なら音声も曲ごとに初回スキャンして音量を揃える）（ユーザー確定 2026-07-01）。 |
| D14 | 音声を開く振る舞い | **動画と同じ = ダブルクリックで全画面音楽ビュー ＋ 自動再生**（ユーザー確定 2026-07-01）。 |

§1.1162 (2026-12): in-memory LRU は timeline と完了ベースの組を保持する。再入時に両方を即座に置き、ベースがあれば計算を省く。
未完ベースは保存せず、stale は再解析の確定 timeline で旧ベースを外す。PCM は spectrum 用に毎回デコードし、予算は従来どおり timeline の bin 数 (ベース分の約14%超過を許容) とする。

---

## 5. アーキテクチャ配置マップ（mIV のどこに何を差すか・実識別子に接続）

### 5.1 GridItem::Audio + 検出（実装済み）
- `GridItem::Audio(PathBuf)` と共通 `SUPPORTED_AUDIO_EXTENSIONS` / `is_audio_ext` を実装済み。
- 通常フォルダ読み込み、タグビュー、Ctrl+G の初期 walker / watcher 差分を共通拡張子判定へ接続済み。
  Ctrl+G はファイル名のみを索引化し、Flat / DrilledInto の検索結果を `GridItem::Audio` へ復元する。
- **要更新の網羅 match**（`GridItem` の exhaustive match）: `grid_item.rs` の
  `has_page_data()`(146) / `is_rating_leaf()`(157) / `name()`(218) / `display_path()`(242) /
  `perf_key()`(321) ＋ `app.rs` 内で `GridItem::Video(_)` を処理する全アーム。
  **方針**: 多くは「Video と同じ扱い」で足りる（実ファイル・ソート・★・タグ facet）。
  ただし「ページを持つ」系（`has_page_data`）は false、編集モード系は無効。

### 5.2 再生 = `VideoPlayer` 再利用（headless audio）
- `fs_video_player(fs_idx) -> Option<&VideoPlayer>`（`src/ui_fullscreen.rs:16102`、
  `FsCacheEntry::Video { player, .. }`）と同じ骨格で、音声用に `VideoPlayer` を作る。
- `VideoPlayer::open(...)` に `native_output_config = None` 相当で **GPU 映像出力を持たせない**
  （映像デコード/アップロードを走らせない）。`dsp_bridge` は VST3 用に渡す（D6）。
- 再生制御は §2.2 の公開メソッドをそのまま呼ぶ。`step_frame` は音声では使わない（seek で代替）。

### 5.3 解析ワーカー + in-memory LRU（UI スレッド外）
- タイムラインのベースと調は、ベース推定と12音名のchromaを持つ `TimelineBassTrack` を独立して計算する
  ([鍵盤設計 §13〜14](music-keyboard-harmnet-plan.md))。chromaはhead 3の全88鍵の基音確率を音名ごとに合計する。
  デコード成功・取消なしを確認し、必要な
  `TimelineComplete` を送った後、最大 `min(4, available_parallelism)` 本の BELOW_NORMAL
  スレッドで20秒ごとの区間を助走付きで計算する。スコープの持ち主だけが結果を結合し、
  `MusicAnalysisMsg::Bass(Arc<TimelineBassTrack>)` を250ms以上の間隔と完了時に公開する。
  ベースとchromaは同じ計算済み印を共有する。§1.1162 (2026-12) で完了結果をLRUのtimelineと併置し、有効なヒットではベース計算を省く。UIは既存のsource一致判定内で
  1 drainの最新結果だけを採用し、タイムラインと共通の版数を1回進める。
  曲・適用済みトラックの変更とcloseで破棄し、同じ音源のpark／復帰では保持する。
- `docs/async-architecture.md` のワーカーテンプレ（`XxxPending { cancel, rx }` + `start_xxx` /
  `poll_xxx` + cancel 3 箇所）で **解析ワーカー**を新設。入力 = path + cancel + `want_analysis` +
  `hit_meta`、出力 = `Probe` / `Timeline`（progressive 部分解析、display 専用）/
  `TimelineComplete { analysis, meta }`（全尺確定・LRU に載せる。`meta` = ワーカー検証済み
  (mtime,size)）/ `Pcm`（spectrum 用）/ `Bass`（独立計算の部分／全尺snapshot）。
- ワーカー内: **FFmpeg で PCM decode → インターリーブ stereo f32 → `analyze_stereo_timeline`**。
  decode = `src/audio_decode.rs`（`decode_audio_file_to_stereo_f32_streaming`、48kHz stereo）。
- **永続化はしない（2026-07-03 方針転換、D8）**。旧 `src/audio_analysis_db.rs`（SQLite）は削除。
  代わりに UI スレッドが `MusicAnalysisCacheEntry` (timeline の Arc と任意の完了ベースの Arc) を **in-memory LRU**（`music_analysis_lru`）で保持
  する。LRU キー = path (正規化) + applied stream index + size + mtime。
  `ensure_music_analysis` が **`image_metas` の (mtime,size) で楽観的に LRU を lookup**（UI スレッド
  stat しない）。ヒットならタイムラインを即セット + ワーカーを `want_analysis=false` で起動、miss なら
  `want_analysis=true`。**ワーカーは背景で実ファイルを fresh stat** し、`want_analysis=false` でも
  ヒットに使った `hit_meta` と食い違えば（外部更新）解析し直す（stale ヒット補正、Codex code P2）。
  LRU への挿入キーは**ワーカーが返す検証済み (mtime,size)** を使う（`image_metas` スナップショットが
  stale でも正しい key）。`TimelineComplete` 受信時のみ LRU へ挿入（progressive partial は載せない）。
  `meta=None`（stat 失敗 / size=0）はキャッシュしない。
- UI スレッドは受信を **1 frame 上限件数**で処理し、progressive 部分解析で該当 row version を
  invalidate（`docs/ui-responsiveness.md` §4 準拠）。

### 5.4 音楽ビュー（フルスクリーン）— timeline canvas + 上情報バー + 下シークバー

§1.1360: ブックマーク・チャプターの印は、可視行の波形・拍線の後、再生位置線の前に painter で重ねる。
行画像、TimelineTextureCacheKey、analysis_version、再ラスタ要求には含めない。
読み込み済みの現在のファイルのブックマークと player.info().chapters を借用し、名前を複製しない。
1.5 px 未満の印をまとめ、波形部分（下のすき間を含む）の印にホバーすると名前と時刻（最大5件と残数）を示す。
値の帯では従来どおり解析値だけを示す。
入力 widget は追加せず、K1 により既存のシーク・スクロール操作を維持する。
- 音声フルスクリーンは通常 egui viewport に描く（D3）。構成:
  - **上情報バー（常時）**: ファイル名 / 再生位置・長さ / 音量・ミュート / **VST3 トグル** /
    normalize / Row 秒数切替。動画は `native_presenter/overlay_draw.rs` の `draw_native_top_bar`
    （`:2592`）だが、音楽は native 面が無いので **egui で自前の上バー**を描く（VST3 は
    `NativeOverlayCommand::ToggleVst3Gui` を流用）。
  - **中央 timeline canvas**: row raster worker（下記）が焼いた行画像を 1 frame 少量ずつ
    texture upload。再生カーソル行 → 可視範囲 → 近傍 の順で raster 要求（黒待ち回避）。
  - **下シークバー（常時）**: 再生位置表示 + クリック/ドラッグ seek + ブックマーク位置マーカー。
  - **下段 MIDI 半音 spectrum**（§5.6）。
- **row raster worker**: `TimelineAnalysis` + row index + row secs + cache key + generation +
  row version → row `ColorImage`。ラボの raster worker をそのまま移植（`docs/async-architecture.md`
  テンプレ）。古い key / generation / row version の結果は UI 採用側で捨てる（最終防衛線）。

音楽ビューの「…」パネル上では、入力所有判定と同じ矩形で左右パネルの端ホバーによる
表示・維持を抑止する。矩形の外では従来の端ホバーを使い、固定中の右パネルや明示表示は維持する。
波形の下の帯の説明 (§1.1279) は、低音・ベースが「高さ: 低音の音量 / 色: ベースの音」、
調が「高さ: 判定の確かさ / 色: 調」とする。音名と調の記号は変えない。
レーン名は「低音とベース」/「調」とする (§1.1285)。音名・調の表記や設定の保存名、計測の項目名は変えない。
上バーと Ctrl+ホイールの通知は共通の `format_row_secs` で「1 行 30 秒」「1 行 1 分」
「1 行 1.5 分」と表示する。上バーでは描画する文字を実測して − と + の間に確保し、
既存の compact とタイトルの省略に使う幅計算にも反映する。新しい省略段階は設けない。
「…」の一覧を開いている間、一覧の外を押した 1 回目は閉じるだけに使い、後ろのボタンへは渡さない。
× や「…」で閉じた後は、次の 1 回目から後ろのボタンが効く (`music_overflow_1278_*` のテスト)。

#### §1.352: 上下HUDと中央コンテンツの幅（利用者決定2026-10-08）

- 上部情報バーと下部HUDは、右情報パネルの固定・F11抑制にかかわらず、描画対象viewportの全幅を使う。
  描画・mouse click / drag・touch由来pointer入力は同じHUD矩形から導出する。
- 波形timeline / spectrumは右パネル予約後のコンテンツ矩形を使う。固定パネルは実際に空けた帯へ置き、
  上下HUDの間だけを占める。右パネル中央の入力をHUDへ渡さない。狭幅の予約は既存の `min(430pt, 全幅/2)`。
- 音楽の背景と既存bookmark / normalizeモーダルの外枠も全viewportへ揃える。半透明HUDの下地を右予約帯で変えず、モーダル中の入力遮断を広がったHUDまで保つ。
- F11で右lockを抑制すると右予約は0へ戻り、中央だけが全幅へ広がる。上下HUDは常時全幅、raw lockは保持する。
- 原因は§1.344以前からの、縮小済みの中央矩形をHUDにも渡す責務の混同だった。
  簡素化: 入力されたviewport矩形とコンテンツ矩形、および毎frame導出するHUD矩形だけで解き、
  新しいlock・予約cache・表示状態・再生成経路は作らない。既存のright-band helperが予約とパネル幅を一致させる。
- 音声VST shellのnative HUDとParkedLive描画、detached predicate / placement / lifecycle ownerは変更しない。
  新規の利用者質問はない。§1.351のノーマライズ操作変更は別commitで扱う。
- 検証記録（2026-10-08）: 修正前の実描画経路で最初の回帰2件が失敗（終了101、HUD右端の矩形と×のクリック）する有効なredを確認。
  修正後の `--lib music_full_width_hud` は3件通過。実 `draw_fs_music_view` の描画・mouse / touch由来pointer入力を1280 / 640 / 360ptで通し、
  F11と設定ON/OFFでの予約・当該frameのパネル描画・raw lock保持を確認した。
  App全体のsnapshotは作らず、共通HUD / right-band矩形を使う視覚fixtureの通常幅・狭幅PNGを2枚追加して目視確認。
  `cargo test -p mimageviewer --lib` は10,965件通過・52件ignored（終了0）、`--test ui_snapshot` は109件通過（終了0）。
  通常 / portable core check・`cargo fmt --check`・glyph lintは終了0。変更ファイルのCRLFと `git diff --check` を確認。
  利用者指示に従いbuild-dev・製品起動・commitは行わず、実機確認は未実施。


#### §1.351 測定中の移動を音楽HUDへ集約（2026-10-08）

利用者決定（2026-10-08、Q1・Q2とも推奨案採用）を
[動画Normの§1.351](video-architecture.md#1351-測定中の移動を既存hudへ集約2026-10-08)へ記録。
進捗パネル内の前後ボタンを撤去し、音楽HUDの既存↑↓だけをscan中も操作可能にする。
HUD描画と同じ矩形を入力遮断へ渡し、その2矩形以外のseek・再生・音量・編集は引き続き止める。
HUD clickとscan中のkeymap ↑↓は同じmusic_navigate_fileへ通す。取消× / Escは維持する。

egui音楽の上下HUDは§1.352で全viewport幅・常時表示で、§1.344のF11抑制の対象外。
右情報パネルの抑制は中央の予約だけに作用し、scan中もHUD矢印へ到達できる。
音声専用VST shellのNavigateItem / ↑↓拒否とEscでshell離脱する既存制限は維持する。
通常native動画のHUD revealと狭幅優先配置は上記動画文書を正本とする。
新しい可視状態・navigation ownerは作らず、既存scan ownerから操作可否を導出する。

native scan中の下端HUD touchは利用者決定Q3（同日）に従って既存touch latchへ接続し、
touch End後も同じHUDを維持する。egui音楽の常時HUDにはこの追加接続は不要。

**実装レビュー追補（2026-10-08、狭いF12音楽窓）**: 360pt / 400ptでは右寄せ音量スライダーと
HUD↑↓が重なる。入力遮断の穴だけでは、後から登録したスライダー・速度ボタンが入力を奪う。
測定中はそれらの既存UIをdisabledとして描き、HUD↑↓を進捗overlayより後に共通描画関数で
描画・登録する。重なる非操作部品を矢印の背景で覆い、描画とclick / touchの最前面を一致させる。
通常HUDと測定中HUDの矢印は同じ矩形・widget ID・music_navigate_fileを使い、二重登録しない。
専用の表示状態や幅の下限は追加せず、既存scan ownerから登録場所だけを導出する。
640ptの既存回帰に加え、実音楽HUDを描く360pt / 400ptのmouse / touch回帰で、矢印だけが
一度移動し、他の音量操作・dragが遮断されることを確認する。結果は動画Normの上記§へ追記する。

**実機・再レビュー追補（2026-10-09、§1.351）**:
以下は初回修正の記録。測定専用省略順は同日の§1.357 fix2利用者決定で廃止し、
現行契約は後述の共通配置・描画を使う。
利用者画像 `target/E-1351-music-narrow-user.png` では、測定中の音楽HUD↑↓が時間表示に重なった。
左右の固定配置が独立しており、前の追補の「重なる部品を矢印背景で覆う」だけでは時間を
隠してしまう。640ptの実HUDで時間galleyと矢印の交差を回帰で確認した。
当時の追補では、モーダル測定中の同じ下段HUD内に `MusicScanRowLayout` を置き、全項目の幅を
確保してから描画する。↑↓と時間を優先し、不足時はリミッター、dB、音声トラック、音量、
速度、次/前マーカー、連続、ループ、頭出し、再生、ミュート、Normの順に非操作項目を省略する。
それでも不足した場合だけ時間を現在位置だけに短縮し、さらに足りなければ時間も省略する。
極小幅では2つの矢印幅を同じ計算で縮め、F12へ最小幅を追加しない。時間幅は実フォントで
測定し、各項目の描画clipも割当矩形へ限定する。通常再生と仮gain適用後の操作可能な
バックグラウンド測定は従来配置を維持する。

描画callsiteが `MusicHudPresentation`（操作可能 / 非操作 / モーダル測定）を渡す。
ParkedLiveはその窓のchrome snapshotを非操作表示し、マウント中の別contextのscanを
問い合わせない。同じfs_idxを持つ非測定窓Aと測定窓Bでも、Aの矢印はそのまま描く。
測定HUDが返した↑↓矩形を既存progress / shieldへ渡し、同じwidget IDと
`music_navigate_file`を一度だけ登録する。表示状態やnavigation ownerは追加しない。
これは配置と表示対象の所有境界を揃える構造的修正であり、描画順の症状パッチではない。
簡素化として新規永続stateや幅ごとの分岐を避け、既存モーダルとフレーム内の単一配置計算を
採用した。別窓のplacement、activation、focus、captureやtransition ownerは変更しない。

実HUDのclick / touchを360 / 400 / 548 / 640 / 1000ptで保持し、時間・各control・矢印の
非交差を360 / 400 / 548 / 640 / 約667 / 800 / 1000ptで検査する。約667 / 800ptは
1000pxを150% / 125%表示した場合の幅も含める。別contextは実registryに窓Aを登録し、
Bのscan開始前・中・終了後に実ParkedLive描画と非操作の矢印が不変であることを検査する。
長い時間・複数音声トラックの有無を含む1〜2000ptの配置検査も追加する。
snapshotは本体と同じ全下段row描画を使い、1000 / 640 / 400 / 360ptで時間を含めて確認する。
検証結果と手動手順は[動画Normの検証追補](video-architecture.md#1351-実機再レビュー追補-音楽hudの配置と表示対象)へ記録する。

**極小幅の描画clip追補（2026-10-09、§1.351 fix3）**:
独立再レビューP3を確認。配置矩形は縮んでも共通矢印アイコンは幅12pt固定で、
割当矩形からはみ出していた。測定中だけ、矢印の背景・三角・軸線を同じ入力矩形へclipする。
通常再生のアイコン描画と、測定中の配置・widget ID・navigation ownerは維持する。
追加state・最小窓幅・小幅ごとの代替アイコンは作らず、既存Painterへ割当矩形を渡すだけにする。
実測定HUDを描画し、1 / 2 / 5 / 10 / 16 / 24 / 40 / 80 / 2000ptで三角と軸線の
出力clipが入力矩形と一致し、別の矢印の可視描画と重ならないことを検査する。
10ptの実描画snapshotを追加する。detached述語・viewport・context・通常native動画経路は変更しない。

#### 1.357 通常再生も含む音楽下段HUDの幅対応（2026-10-09）

利用者がnext-viewerの通常再生で、約860pxの窓では時間とループ / 連続再生、
約575pxでは左右の複数操作部が重なることを確認した。画像は
`target/E-music-hud-860-user.png` / `target/E-music-hud-575-user.png`。
v4.4.0タグの`src/ui_music_panels.rs`でも、左の配置（:1397）と右の配置（:1601）が独立し、
時間を固定132ptで予約する（:1850）。幅の確認は音声トラックだけ（:1595）であり、
本件は1.344 / 1.351 / 1.352による退行ではなく、リリース済みの配置にある問題。
利用者画像のpxとeguiの論理ptはDPIにより異なるため、画像から倍率は断定しない。

単一の`MusicHudRowLayout`が、実際のHUDフォントで時間・速度・Norm・dB・音声トラックを
測定した`MusicHudRowMetrics`から全下段項目の矩形を決める。通常 / 非操作表示 / 測定中の
既存`MusicHudPresentation`は操作可否・強調だけを扱い、配置計算には渡さない。
各部品の描画・クリック・タッチ、測定中の
入力遮断を通す↑↓に同じ矩形を渡し、左右で別々に位置を決めない。シーク行は変更しない。

通常再生・非操作表示・測定中に共通の省略順は、リミッター表示 → dB → 速度 → Norm → 連続再生 → ループ →
音量スライダー → 次マーカー → 前マーカー → 頭出し。
再生 / 一時停止、前後ファイル↑↓、ミュート、時間に続き、複数トラックの「音声 N」を優先し、
トラックボタンは省略しない（利用者決定 2026-10-09、下記追補）。最後まで足りない場合だけ
時間を現在位置に短縮し、さらに足りなければ時間を省略する。極小幅では残った操作部の幅を
等しく縮め、アイコンも割当矩形にclipする。幅を戻せば省略した項目もそのフレームで戻る。
測定中も通常と同じ項目・座標・文字揃えを使う。1.351の測定専用省略順は、2026-10-09の
利用者決定で廃止した。通常再生のキーボード操作や設定は省略によって変更しない。

十分な幅があり、文字が従来の予約幅に収まる場合は、v4.4.0の座標・間隔・文字揃え・
描画primitiveを保つ。長い時間や音声トラック名が予約幅を超える場合には、実測幅で配置する。
省略された速度のpopupは既存の閉じ方を使う。音声トラックのpopupは幅変更でも維持する。音量ドラッグ中にスライダーが
省略された場合は、既存の最後の値を一度だけ確定し、releaseをファイル移動へ転用しない。
非操作のParkedLive描画から操作contextの音量 / popup状態は変更しない。

簡素化: 保存するcompact状態、幅ごとのbool、新しい操作ownerは追加せず、フレーム内の
配置結果と操作intentだけを使う。既存App handlerと測定modalを維持する。detached述語、
viewportの経路、placement / activation / focus / capture / transition ownerは変更しない。

回帰は実フォント・長時間・複数音声トラックの有無で1〜2000ptの通常 / 非操作 / 測定配置を
検査する（要求された300〜2000ptを含む）。境界を共有する矩形は許容し、正の面積で交差する
項目がないことを確認する。実HUDの時間galley、クリック / タッチ、音量drag中の縮小・release、
非操作context、十分な幅での従来座標も検査する。snapshotは実通常row描画を575 / 860ptで
追加し、既存測定中のsnapshotと入力回帰も維持する。

自動検証（2026-10-09）: 修正前は実通常HUDの575ptで時間galleyと操作部の交差を
確認し、回帰が失敗した（`target/E-1357-red.log`、exit 101）。修正後は配置・実HUD入力・
drag終了・非操作状態・従来座標の6件と、既存測定中の13件が通過した。全libは10,984件成功・
52件ignored（exit 0）。ui_snapshotは新規575 / 860ptを含む117件成功（直列実行、exit 0）で、
新規画像は目視確認済み。cargo fmt / fmt --check、通常 / portable core check、glyph lintも成功。
製品起動・独立レビュー・実機確認は行っていない。
`build-dev.ps1 -PreserveRuntime`は起動中のこのworktreeのcore（PID 65360）を検出し、
指定どおり終了操作をせず停止した。利用者が閉じてからの確認用buildは未完了。

実機確認: 通常再生で利用者画像の約575 / 860pxまで窓を狭め、時間と残った各操作部が
重ならないことを確認する。F12でもさらに狭め、再生 / 一時停止・↑↓・ミュートをclick / touchで
操作する。幅を戻すと省略した操作部が復帰すること、音量drag中に窓を狭めてreleaseしても
別項目へ移動しないことを確認する。測定中は通常と同じ配置、↑↓以外の操作遮断、× / Escの取消を
維持する。F11・右パネル固定 / 固定の一時抑制でも同じ幅の規則を使う。

**独立レビューP2への修正追補（2026-10-09、§1.357 fix）**:
HEAD `48d38310f`のsource inspectionで、`music_hud_legacy_playback_layout`が
`with_track=false`でも従来座標を返し、音声トラックだけを先に省略する経路を確認した。
この分岐は上の固定省略順を迂回し、狭めた後に他の操作部が省略されるとトラックが再表示され、
途中では既存のpopup終了処理も走る。製品を起動した観測ではなく、独立レビューと自動回帰による確認。

従来座標を返すのは、複数トラックのボタンを含め**全項目がその座標に収まる場合だけ**にした。
一項目でも収まらなければ、通常 / 非操作表示とも同じ共通配置ownerの固定省略順を使う。
省略順・popup終了owner・測定モード・十分な幅での従来座標は変更せず、追加stateも作らない。
描画・入力は既存の配置結果へ接続したままで、detached述語・viewport経路を変更しない。

回帰は実フォント・複数トラックで950→1→950ptを往復し、省略項目が決めた順の先頭から
連続すること、狭めた途中で項目が再表示されないこと、拡大時に同じ項目が復帰することを検査する。
実HUDでクリックしてトラックメニューを開き、950→700→950ptを1ptずつ往復して、
ボタンの可視性とメニューのopen ownerが維持されることを検査する。300ptで実際にトラックを
省略したときだけメニューが閉じ、950ptへ戻しても勝手に再openしない既存終端も通す。
修正前は追加2回帰とも883ptで失敗（`target/E-1357-fix-red.log`、exit 101）。
修正後の自動検証: 焦点8件成功、全libは10,985件成功 / 52件ignored、ui_snapshotは
既存画像との直列比較で117件成功（PNG変更なし）。各testのexitは0。
`cargo fmt` / `cargo fmt --check`、通常 / portable core check、glyph lintもexit 0。
ログは`target/E-1357-fix-focused.log` / `E-1357-fix-lib.log` / `E-1357-fix-snapshot.log` /
`E-1357-fix-check.log` / `E-1357-fix-portable.log`。未コミットの本差分に対する検証。
`build-dev.ps1 -PreserveRuntime`もexit 0でcore / remote service / EPUB PDF workerを生成した。
作業開始時にはこのworktreeのcoreを検出したが、build時点では停止対象を検出せず、
プロセスの強制終了は行っていない。製品起動・実機操作・commitは行わない。再レビューと実機確認は未完了。

実機確認: 複数音声トラックの動画を音声モードで開き、「音声 N」のメニューを開いたまま
950→860→800→700→950pt相当まで窓幅を往復する（物理pxはDPI / UI倍率に応じて換算）。
リミッター / dB / 速度等が先に省略され、ボタンが表示されている間はメニューが維持されることを確認する。
さらに狭めてトラックボタンを省略した場合はメニューが閉じ、広げるとボタンだけが戻ることを確認する。

**利用者決定・修正追補（2026-10-09、§1.357 fix2 / §1.351）**:
実機画像 `target/E-music-hud-scan-user.png` / `target/E-music-hud-normal-user.png` で、
同じ約870px窓でも測定中だけ省略する項目と位置が変わることを確認した。
同じchrome値・HUD幅では、通常 / 非操作表示 / 測定中を完全に同じ配置にする。
上の共通省略順には↑↓が最後まで残るため、測定専用の省略順・最小項目数を削除する。
十分な幅での従来座標も全モードで同じ条件を使い、時間の短縮・省略も共通にする。
測定専用row描画も共通rendererへ集約し、文字揃え・slider・各iconの位置を揃える。
時刻やトラック名など実データが変われば、その実測幅による配置変更は通常と同じ。

測定中だけ↑↓をprogress overlay後に一度描画・登録し、既存shieldへ同じ矩形を渡す。
その他の部品は非操作とし、矢印の強調・dim表示・取消× / Escを維持する。
navigation owner、widget ID、ParkedLiveのcontext所有、native動画のQ1優先配置は変更しない。
簡素化としてモードによる配置組合せと重複rendererを除去し、保存stateやviewport分岐は追加しない。
detached述語・viewport / transition ownerを変更しない。

回帰は実CPU HUDで300〜2000ptを1ptずつ走査し、短い / 長い時間と複数トラックの有無で、
通常と測定中の全項目の割当矩形、実登録された↑↓入力矩形、および矢印強調以外の
全描画primitiveの可視範囲が同一であることを検査する。
修正前は300ptで失敗（`target/E-1357-fix2-red.log`、exit 101）。
既存の全幅非交差・従来座標・複数トラックの省略順 / popup寿命・実HUD click / touch・
遮断・clip回帰を維持し、870ptの通常 / 測定snapshotを追加、既存測定snapshotを更新する。
旧測定専用の全幅検査も、通常と同じく境界を共有するだけの矩形は許容し、正の面積の
交差を禁止する。十分な幅の従来配置ではdBとリミッターの矩形境界が接するため。
実機では同じ窓幅の通常→測定→取消 / 完了で表示項目と座標が変わらず、測定中は↑↓だけ
click / touchで移動できることを確認する。870px付近、F12の360 / 400pt相当、幅の往復を含める。

自動検証（2026-10-09、HEAD `89ff74aba` 上のfix2差分）:
配置・実描画・通常入力・複数トラックの焦点9件、測定の入力 / 遮断 / context / clipの13件が成功。
全libは10,986件成功・52件ignored（exit 0、1013.58秒）。ui_snapshotは119件成功
（直列実行、exit 0）。追加2枚と更新5枚は目視確認済みで、既存通常575 / 860pt画像は変更なし。
測定fixtureは既存と同じ固定4フレームで進捗アニメーションを取得する。
cargo fmt / fmt --check、通常 / portable core check、glyph lint（危険glyph 0）、diff / CRLF検査も成功。
ログは `target/E-1357-fix2-{red,focused,focused-scan,lib,snapshot,check,portable}.log`。
`build-dev.ps1 -PreserveRuntime`もexit 0で通常featureのcore / remote service / EPUB PDF workerを
生成し、PE依存確認はruntime=4 / pe=3で成功。起動中coreは検出せず、強制終了していない。
最初のログ転送付き呼出しはPowerShellがcargo警告をエラーとして扱って停止したため、
転送なしで再実行した。成功した最後の出力を`target/E-1357-fix2-build-dev.log`へ記録した。
製品起動・実機操作・commitは行っていない。独立レビューと修正後の実機確認は引き継ぐ。

#### §1.1295: シーク先の波形を中央に表示する (2026-12-26)

- player の `playback_moves::PlaybackMoves` が位置移動とループ戻りを別々に数える。
  timeline cache が描画時に比較し、現在の `marker_selection_position_secs()` へ一度だけ寄せる。
  シーク元別の通知や移動先のコピーは持たない。
- ループ戻りだけなら直前に描いた再生行が見えていて、戻り先が見えない場合だけ寄せる。
  source 初期化時に現カウンターを記録し、行秒数変更の中央寄せは維持する。
  player の長さが不明でも解析の長さを使い、行秒数変更は従来どおりメタデータ前でも寄せる。
- 開いた時も再生位置へ一度だけ寄せる (v6.6.0 では、一覧の番号ごとに残る前のスクロール位置のままだった)。
  同じファイルの開き直しも同じ。`ensure_music_analysis` は、`stream_index` 以外が同じ source なら
  音声トラックの変更とみなし、寄せる印を新しく立てない (離れた行を見ている時に引き戻さない)。
- §1.1325: 波形の ScrollArea と同じ ID を描画直前に比較し、保存先が替わった最初の描画だけ再生位置へ寄せる。
  前回の ID が無い最初の描画は交代に数えない (開いた時の中央寄せは `ensure_music_analysis` が受け持つ)。
  ID の記録と印は、印を使う側と同じ `music_timeline_owns_source` を満たす時だけ行う。
  前回の ID は曲の close・open・音声トラック変更でも保持する。解析中の非描画では交代を消費せず、長さ不明時の既存動作は変えない (実機未確認)。
- 有効な描画を終えるまでカウンターを消費しない。非表示・VST 表示中の移動や取消しも次の描画で拾う。
  波形操作だけはシーク後の値まで同期して中央寄せを取り消す。別 source/context/player の状態は触らない。
  シークバー上のホイール (§1.1263) はカーソル移動だけでカウンターを変えない。
- 既知の制限: player と事前の調べ (probe) の両方で長さが 0 のファイルで、解析がまだ届いていない先へ
  シークすると、解析済みの最後の行へ寄せて終わり、解析が進んでも寄せ直さない。長さの分かるファイルでは、
  行数を player の長さ (0 なら、解析結果より先に届く probe の長さ) から決めるので起きない。
- 関連テスト: `music_timeline_track_change_1295_*`、`music_timeline_open_1295_*`、`music_timeline_center_tests`、
  `center_repeat_tests`、`seekbar_wheel_music_tests`、実描画の行秒数変更・波形操作抑止のテスト。

### 5.5 右パネル / 左パネル
- **右パネル**（D4）: `src/ui_metadata_panel.rs` の `draw_metadata_panel(...)`（:60）の item-kind
  分岐（:529）に **`GridItem::Audio` アーム**を追加。動画の タグ/★/設定 経路をミラー（実装時に
  動画がどこで出しているか確認、§11）＋ 音楽情報ブロック（format/duration/sr/ch/bitrate/埋め込み
  メタ = FFmpeg avformat の標準メタデータ。**外部ツール名は書かない**、CLAUDE.md ポリシー）。
- **左パネル**（D5）: `src/ui_adjustment_panel.rs` の `draw_adjustment_panel(...)`（:11412）の
  タブ機構（`FullscreenLeftPanelTab::Adjustment` / `::ViewTrim`、:11479-）に **音声用ブックマーク
  パネル**を足す。`LEFT_PANEL_WIDTH=292.0`（:42）geometry 流用。音声時のみ有効、画像編集の
  `can_overlay_edit`（:11503）は Audio では false。
  - **ブックマークのデータ・フォーマット・import/export は動画機構を再利用**（D5.1）:
    `src/video_bookmarks_parser.rs`（`parse_chapter_text` / `format_chapter_lines`）、
    `src/video_bookmarks.rs`（保存）、一括登録ダイアログ、クリップボード export
    （`ExportBookmarksToClipboard { seconds_only }`、`src/app/native_video.rs:2460` 付近）、
    現在位置追加 `KeyAction::VideoBookmark`（既定 `B`）。**音声はこれらを path key で共有**し、
    左パネルは同じブックマークデータを一覧描画するだけ（動画はシークバー/HUD 上に出す差だけ）。

### 5.6 MIDI 半音 spectrum（下段アナライザ）
- 鍵盤上の▼も鍵盤と同じ基音確率から、A0〜G3の範囲で確率0.5以上の最低音を選ぶ。
  タイムラインと選択関数を共用し、絶対MIDI鍵へ直接描く。スペクトルによるオクターブの
  再選択は行わず、残光は維持する。タイムラインはリズム区間ごとの音量・低域エネルギー付き
  投票で色を決め、ツールチップにも描画済みの同じ票を使う。未計算部分は既定色のままで、
  計算済み側の票を未計算側へ広げない。鍵盤と全曲解析の助走履歴が異なるため完全一致は保証しない。
- 音名の配色は `music_note_color` に集約する（[鍵盤設計 §15](music-keyboard-harmnet-plan.md)）。
  C=赤、5度圏順（既定）／半音順の2方式とし、暗い音名だけ同じ強さの明度中央値へ上げる。
  上部「…」の共有overflowパネルから変更し、`music_note_color_scheme` を保存する。
  環境設定draft適用時も最新の配色を保持する。鍵盤は次の描画、タイムラインは既存
  `music_analysis_version` の進行による再ラスタで反映し、要求ごとに方式を値で渡す。
  再ラスタ中は表示中textureを保持する。parked-liveのボタンは非表示で、配色は共有設定から参照する。
- 常駐 spectrum worker が `SpectrumAnalyzer` と music-core の `pitch::HarmNetTracker` を所有する。
  棒グラフと倍音比率は従来どおり再生位置周辺 ±1 秒の PCM 窓から FFT で求め、鍵盤の中央は
  **HarmNet L の基音確率 × 既存の音量ゲート（Norm ゲイン反映）**で光る。上下端は中央の明るさに
  奇数倍音比／偶数倍音比を掛ける。倍音加点・局所正規化による間引きは使わず、色相と残光は維持する。
  `src/video/audio.rs` の playback ring buffer は窓幅不足のため使わない（§11）。
- 2026-10-14 の音楽ビデオ branch との統合: 本体の鍵盤も `music-core::keyboard` の共有 animation / layout を使う。
  `KeyboardCenterInput::FundamentalProbabilities` と `KeyboardBassInput::AbsoluteMidi` で本体の HarmNet 契約を
  明示し、書き出しの既存 spectral-energy / pitch-class 契約は別の入力 variant で保持する。
  配色は本体の選択済み `note_color` を共有 `key_fill_with_color` へ渡す。横長 spectrum は共有
  `MivSpectrumState::adopt_analysis_at` を最新解析結果の採用時に1回呼び、同時刻の再解析も反映する。
  描画は `frame()` の読み取りだけを行う。export の `frame_at` の同時刻 cache 規則は維持し、
  結果の bands / notes / probabilities は同じ採用結果に属する。
- 推論は 20ms hop で順に進め、160ms 先読みの head 3（age 8）を再生位置に対応させる。
  worker は PCM の `Arc::ptr_eq` と絶対フレーム番号で継続を判定し、別 PCM・後退・58 フレームを
  超える移動ではリセットして表示位置の約 1 秒前から助走する。曲全体の事前計算・保存はしない。
  棒グラフと確率は既存の 1 本の結果チャネルで同じ要求から返す。曲切替／close は既存の `clear()` が
  worker ごと捨てる。音楽 PCM／spectrum は App 全体で 1 つで、park／復帰は同じ PCM を保持する。
- **progressive PCM（長尺の下段グラフ出現遅延対策、2026-07-07）**: `MusicPcm` は
  `RwLock<Vec<f32>>` の**追記式共有バッファ**。解析ワーカーは**デコード開始前に空の
  `Arc<MusicPcm>` を `Pcm` メッセージで UI へ渡し**、以降デコード差分を末尾 `append`（write）する。
  spectrum worker は再生位置 ±1 秒窓を短い read でコピー（`copy_window`、~1MB 未満）して FFT に
  渡すので、**全尺デコード完了を待たず、再生位置がデコード済み範囲にあれば下段グラフが即描く**。
  `RwLock` にするのは、timeline の partial/最終確定解析（`with_prefix` = `analyze_stereo_timeline`
  を回す**長い read**）と spectrum の窓コピー（**短い read**）を**同時に走らせて spectrum を固まらせ
  ない**ため（`Mutex` だと解析中に spectrum がフリーズする実機 FB → RwLock で解消）。追記（write）は
  解析と同じデコードスレッド上で逐次なので競合しない。
  HarmNet 用の助走・先読み範囲は `copy_range` で取得し、先頭より前とデコード完了後の末尾より後は
  0 埋めする。未デコードの先端より後は計算を進めず、確率 `None`（未取得）を返す。鍵盤は入力 0 と
  して残光を減衰させ、一時停止中も直近の確率が `None` なら既存の 16ms 間引き・in-flight 1 件で
  再要求する。有効な全 0（`Some`）とは区別し、デコード完了を先に観測しても再要求は止めない。
  棒グラフの窓も取れない間は空バンドと「解析中」表示。以前は全尺デコード
  完了後に PCM を 1 回だけ送っていたため、74 分級で下段グラフが数十秒出なかった（timeline は
  progressive 先出しで早いのに下段だけ遅れる不整合）。バッファ容量は probe duration から先取り
  （追記中の数百 MB 級 realloc memcpy 回避、bogus probe の OOM 予防に上限クランプ）。常駐は
  1 曲分 1×（clone しないので従来と同じ、§11）。timeline の progressive partial / 最終確定も同じ
  共有バッファのプレフィックス（`with_prefix` で lock 下解析）から作る（二重デコードなし）。

### 5.7 動画→音声モード（映像カット + 引き継ぎ）
- `MediaVisualMode`（現状 **本体未参照**、music-core にのみ存在）を本体で初めて使う。
- 動画フルスクリーン再生中に「音声モード」トグル → **同一 `VideoPlayer` の映像面のみ停止/隠蔽**
  （native presenter の video surface を止める）し、音声継続。音楽ビュー（timeline/spectrum）を
  overlay として描く。逆トグルで映像復帰。
- **未確定（Inc 7 で確定、Codex 設計相談推奨）**: (a) native presenter window を残して egui
  timeline を overlay する案 vs (b) native presenter を畳んで egui viewport の音楽ビューへ切替える案。
  video surface / owner window / DPI / resize の扱いが絡むので、CLAUDE.md「設計判断で複数案あるとき
  Codex に意見」に従い着手前に第二意見を取る。
- **UI 一致の前提（ユーザー確定 2026-07-02、Inc 5 FB）**: 動画↔音声の切替前後で上下バー/パネルが
  視覚的にジャンプしないよう、**動画 HUD と音楽 HUD の描画コードを共通化する**（下記 §5.8）。
  これにより Inc 7 が (a)/(b) どちらの presenter 戦略でも見た目は同一コードで揃う。

#### 5.7.0 exit 音切れ解消 = hidden presenter 方式（ユーザー確定 2026-07-04、Codex 設計相談済み）

**ユーザー決定**: 音楽→動画に戻るときの exit 音切れ（現行の detach + re-attach + seek 方式は seek が
audio buffer を clear するため発生）を **完全シームレス**にする。そのため **presenter を drop せず、
「非表示 + デコード継続」モード**にする（動画+音声モードの decode 負荷はユーザーが許容と明言）。

**設計（Codex 検証済みの concrete plan、次セッションで実装）**:
- **enter**: 現行の VST/owner/HUD teardown はそのまま → `video_audio_mode = Some(fs_idx)`（egui 経路を
  有効化）→ presenter に **hide command** を送る（drop しない）。`set_video_output_disabled` は**使わない**。
- **exit**: presenter に **show command** を送り、ack（または短い timeout）後に `video_audio_mode = None`。
  **seek も audio 操作もしない**。owner/HUD は `ensure_native_video_front` が再登録。
  順序が重要（Codex Q4）: **show 確認 → `video_audio_mode=None`**（逆順だと egui viewport が先に畳まれ
  hidden presenter も未表示の 1 フレーム穴が空く）。
- **presenter 側 hidden/drain mode**（Codex Q1、核心）: 現 present ループは毎回 `video_rx.try_recv()` で
  consume するが、`present()` が frame-latency waitable を最大 100ms 待つので、hidden 時は
  **consume-and-hold** にする＝`present()` は呼ばず、drain + frame selection は継続して最新 1 枚を
  `hidden_latest_frame` に hold。**present 成功時の再生状態更新（FirstFrameReady / last_displayed_pts_bits /
  seek override clear）は hidden 中も実行**する。なお 2026-07-30 の readiness 修正後、FirstFrameReady は
  hidden 音声モードの再生開始条件ではなく、位置・復帰表示用 bookkeeping として維持する。
  show 時は hold フレームを 1 回 present してから `show_and_raise()`。
- **owner-sync ゲート**（Codex Q2）: `ensure_native_video_front` 冒頭 + `poll_video` 末尾の
  `set_existing_guis_owner_to_hwnd` + `hud_raise_rx` drain + `native_video_presenter_hwnd_for_focus_guard`
  を **`video_audio_mode == Some(idx)` で native presenter 非アクティブ扱い**にする。
- **HUD overlay HWND**（Codex Q5）: presenter HWND とは別 top-level なので、hide command で HUD overlay も
  明示 hide、overlay tick / cursor polling / HUD raise burst を抑止。perf overlay は show 時に history reset。
- **`video_output_disabled`（7a）+ engine の `effective_has_video`（#5 修正）は削除**（未リリース、この方式では
  映像を止めないので不要）。ただし audio-only ファイル用の `has_video=false` + ReadinessLatch video gate は残す。
  #5（音声モード seek で停止）は当初「映像を生かすので seek 後 FirstFrameReady が来る」で解消したが、
  2026-07-30 に `MediaVisualMode::Music` から音声のみの readiness を導出する形へ一般化した。
- **10 ステップ実装計画**（Codex）: (1)`NativeVideoOutputCommand::SetWindowVisible{visible,request_id}` + ack
  event (2)`NativeVideoOutput::set_window_visible()` + `PostMessage(WM_NULL)` wake (3)presenter loop に
  `presenter_hidden` + `hidden_latest_frame` (4)hidden 中も drain + frame selection 継続 + present 成功時
  bookkeeping (5)show で held frame present → `show_and_raise()` → ack (6)`ensure_native_video_front` /
  `poll_video` owner sync を `video_audio_mode==Some` で early clear (7)enter = teardown → `video_audio_mode=Some`
  → hide (8)exit = show → ack/timeout → `video_audio_mode=None`（seek/audio 触らない）(9)`video_output_disabled`
  + effective-has-video 削除 (10)手動検証 = playing/paused/EOF/seek-in-audio/fullscreen/in-window/VST GUI 表示済み
  各ケース + perf log で hidden 中 `video_rx_len`/`source_queue_len` が増え続けないこと。
- **✅ 実装完了（2026-07-04、hidden presenter 方式）**。上記 10 ステップをほぼその通りに実装。差分/決定:
  - **exit の placement 復帰 = Codex 案D**（設計相談で確定）。enter 時に物理ターゲット
    `(placement, rect, owner)` を `video_audio_mode_entry_target` に捕捉し、exit で現在ターゲットとフル
    tuple 比較（RECT はフィールド比較）。**一致 → 高速 show**（`set_native_window_visible(true)`、
    シームレス）／**不一致 → `SwitchPlacement`**（source 保持で音声無中断、presenter rebuild または
    same-placement resize が hold フレームで prime + show + `presenter_hidden` 解除）／**ターゲット不可 →
    `exit_video_audio_mode_fallback`**（detach+attach+seek、この経路だけ短い音切れ = 異常時の保険）。
    SwitchPlacement の **rebuild 分岐と同一 placement resize 分岐の両方**を hidden 対応（`if presenter_hidden`
    guard でバイト等価）。
  - **ack は共有 atomic + saw_hidden ラッチ**（ack event ではなく）。`NativeVideoOutput.presenter_hidden`
    (AtomicBool) を presenter が show/hide 処理後に更新、App の `poll_video_audio_exit_pending` が
    `saw_hidden`（hidden を一度観測）+ `!native_presenter_hidden()` で完了判定 → `video_audio_mode=None`。
    deadline 超過は fallback。show / SwitchPlacement 両経路とも `presenter_hidden=false` を出すので完了判定は共通。
  - **hidden 中の consume-and-hold**: present() を呼ばず drain + frame selection を継続し、present 成功時
    bookkeeping（`last_displayed_pts_bits` / `displayed_frame_seq` / `first_presented` / FirstFrameReady /
    seek override clear）を実行、最新 1 枚を `hidden_latest_frame` に hold（前回 hold は
    `native_reset_unpresented_frame` で解放）。cursor polling / HUD raise burst / periodic overlay tick は
    `!presenter_hidden` で抑止。2026-07-30 以降、これは位置・復帰表示のための bookkeeping であり、
    Buffering→Playing は hidden presenter の FirstFrameReady に依存しない。
  - **owner-sync ゲート**（step 6）: `ensure_native_video_front` / poll_video VST owner 同期 /
    `native_video_presenter_hwnd_for_focus_guard` / hud_raise drain を `video_audio_mode.is_some()` で
    「presenter 非アクティブ扱い」にして、現行 detach 方式（hwnd=0）と同じ挙動を再現。
  - **step 9（`video_output_disabled` 7a + `effective_has_video` #5 削除）実施済み（2026-07-05）**。
    enter/exit が `set_video_output_disabled` を呼ばなくなったので flag は常に false = demux gate / readiness
    latch とも **inert（通常動画とバイト等価）**。2026-07-30 には既存 `MediaVisualMode` を
    `ReadinessRequirements` へ正規化し、Video は従来の映像+音声要件、Music は音声要件で判定する形へ
    一般化したため、`effective_has_video` のような runtime 映像 OFF flag は引き続き不要。削除内容:
    ① decoder.rs = `VideoDynamicState::video_output_disabled` field + `drain_or_discard_pending_video_packets`
    helper（3 呼び出し元は `drain_pending_video_packets` へ直結、empty-guard は `while let` no-op と等価で冗長）
    + `run_decoder` の per-iteration snapshot と video-packet discard 分岐 + `send_audio_packet_with_video_drain`
    の同名引数 + トグルテスト。② actor.rs = `EngineActor::video_output_disabled` field + `set_video_output_disabled`
    + `effective_has_video`（唯一の呼び出しは `self.has_video` へ）+ 該当テスト。**audio-only の `has_video=false`
    ReadinessLatch gate と `info_received_sets_has_video_false_for_audio_only` テストは保持**。③ mod.rs =
    `VideoPlayer::set_video_output_disabled` / `video_output_disabled`（両方 `#[allow(dead_code)]`・呼び出し元無し）。
    flag=false 前提で完全 byte-equivalent。build + `cargo test --bin mimageviewer-core` 3137 green・fmt clean・
    Codex read-only レビュー clean（P1/P2/P3 無し、dangling 参照無し、empty-guard 削除も安全確認）。実機検証不要
    （runtime 挙動不変）。Codex コードレビュー（設計→実装→検証の 3 ラウンド、P1/P2/P3 対応）済み: P1=hidden
    prime frame を fence=0 で retire（旧 fence timeline での誤解放防止）/ P2=saw_hidden ラッチ + fallback で
    pending switch クリア / P3=フル tuple 比較 + same-placement resize 分岐 hidden 対応。lib 2024 + bin 3136
    test green・fmt/glyph clean。
  - **⚠️ 実機未検証**（ユーザー GUI 確認待ち）: 動画再生中 ♪ → 音声継続 + 波形 → ▶ → **音切れ無しで**動画復帰 /
    音声モード中に seek / pause / 全画面⇔ウィンドウ切替してから戻る / long video で音声継続 / VST GUI 表示済み。

#### 5.7.1 実装ステージ 7a〜7e（Codex 設計相談で確定、2026-07-04）

着手前の Codex 設計相談（`Approach B` 採用）で確定した段階。各段は build + test + Codex レビュー、
**フィーチャ OFF 時は動画経路をバイト等価に保つ**。

- **Approach B**: enter 時に native presenter を detach（`take_native_output`）し、音声ファイルが
  既に使う egui `draw_fs_music_view` をそのまま再利用。Approach A（native overlay に timeline/
  spectrum を移植）は audio-file path と分岐して保守負債が大きく却下。
- **video 生産を止める仕組み**: 「detach だけ」では video decoder が消費者不在で回り続ける
  （`pending_video_packets` は 64MiB 上限ありなので無限リークではないが、隠れデコード + demux が
  video に引かれ audio 供給に悪影響）。→ demux レベルの `video_output_disabled` atomic で video
  packet routing を破棄（audio routing は無改変 = 無中断）。復帰は「flag clear + 現在位置 seek」で
  既存 seek/flush/serial/keyframe 経路に乗せる（独自 re-prime は作らない）。
- **`current_item_is_audio` の 3 概念分離（blanket 置換禁止、Codex Q4）**: 従来 ui_fullscreen.rs の
  約 70 箇所が `current_item_is_audio` で gate していたのを 3 つに分ける:
  - `fs_music_view_active(fs_idx)` — 音楽ビューが出ているか（表示 dispatch / 画像パネル抑止 /
    音楽ビュー用キーゲート）。7c で `video_audio_mode == Some(fs_idx)` を OR して拡張。
  - `fs_music_source_for_idx(fs_idx)` — 解析/timeline/spectrum/bookmark の音源パス（旧
    `music_audio_path` を改名）。7c で音声モードの動画パスも返す。
  - `GridItem::Audio(_)` 直判定 — ファイル種別 / 前後ナビ / rating / resume / 永続 semantics は
    そのまま残す（音楽ビュー内では `is_media_item`(Enter=media) と `video_file_nav` の 2 箇所のみ）。
- **段階**:
  - **7a** ✅（commit 5cf3d25c、2026-07-04）: demux `video_output_disabled` flag（OFF = バイト等価、
    per-iteration snapshot で mid-iteration race 消去）+ `VideoPlayer::set_video_output_disabled`
    API + unit test。実機確認 OK（OFF 時バイト等価につき動画/音声とも無退行）。
  - **7b** ✅（2026-07-04）: `fs_music_view_active` / `fs_music_source_for_idx` predicate を導入し
    ui_fullscreen.rs の約 70 gate + display dispatch + is_music_view + 解析ソース抽出を経路変更。
    `video_audio_mode` はまだ無く両 predicate は `GridItem::Audio` と同値 = **挙動完全不変**。
    bin test 3135 緑・fmt/glyph クリーン。（7c で `handle_video_input` を音声モード中は gate する
    必要がある点をメモ: 現状 video-in-audio-mode は is_video_fs のまま handle_video_input へ入るため。）
  - **7c** ✅（2026-07-04、**dormant infrastructure・挙動不変**）: enter/exit ライフサイクル + re-attach
    + seek 再同期 + 非局所ゲートを実装。**トリガはまだ無い**（= `App.video_audio_mode` は常に None →
    全ゲートが no-op → 7a/7b と同じくバイト等価）。7d でトグルを配線して初めて起動 + ユーザー実機検証。
    Codex 7c 設計レビュー済み（下記の順序・分割はレビュー反映）。
    - `App.video_audio_mode: Option<usize>`（transient、非永続）。predicate（`fs_music_view_active` /
      `fs_music_source_for_idx`）に `video_audio_mode == Some(idx)` アームを追加。stale index 対策で
      `fullscreen_idx == Some(idx)` かつ item が `GridItem::Video` も確認。`open_fullscreen` /
      `close_fullscreen` で必ず None にクリア。
    - `enter_video_audio_mode`（app/native_video.rs、`exit_music_vst_shell` を鏡写し）: VST/owner/HUD
      teardown（presenter HWND 生存中に re-owner→hide→unregister→clear）→ `set_video_output_disabled(true)`
      → `video_audio_mode = Some` → `take_native_output()`。**flag ON を take より前**にして drop の
      cancel+join 中に新規映像フレームが流れる race を最小化（Codex）。タイルモードも畳む。
    - `exit_video_audio_mode`: **flag clear → seek(現在位置) → attach** の順（Codex 修正: seek を attach
      より先にして新 presenter が古い video_rx フレームを一瞬出すのを防ぐ / flag clear を seek より先に
      して flush 後の映像パケットが落ちないように）。config は動画オープン経路と同じ
      `native_video_presenter_config(..., audio_only=false)`。owner/HUD は次フレームの
      `ensure_native_video_front` が自動再登録。
    - 非局所ゲート（すべて `video_audio_mode==Some` guard で 7c はバイト等価）: (a)`handle_fs_key_input`
      の `if is_video_fs && !fs_music_view_active { handle_video_input }`（動画キーが音楽キーを横取り
      + 不在 presenter を触るのを防ぐ）(b)`poll_video`: `is_music_mode`（loop 境界 / bookmark / resume
      位置＝音声クロック `position()`）と raw `is_audio_file`（連続再生 EOF）を分離 (c)`~41796` loop 境界
      dispatch を `tick_music_loop_boundary` へ (d)`fullscreen_video_marker_path` で動画マーカー cache 抑止。
    - **動画マーカー同期の ownership gate（2026-07-24 回帰修正）**:
      `sync_native_video_timeline_markers` 自体の入口を `fs_music_view_active(fs_idx)` で止める。
      path helper だけを `None` にしていた旧実装は cache を破棄した後も `player.path()` から fallback
      snapshot を再構築でき、worker cache の各ブックマーク画像を毎フレーム WebP encode +
      SQLite `UPDATE` していた（実機 19 件で約 18fps）。音声ファイルと動画→音声モードを同じ
      表示所有境界で除外し、VST host 表示中は predicate が false になるため native 同期を維持する。
      回帰テストは `music_views_do_not_enter_native_video_marker_sync` と
      `video_audio_vst_host_keeps_native_video_marker_sync_enabled`。
    - （`fullscreen_embedded_still_active` は 7b で一般化済み。）
    - **⚠️ 7d/7e へ持ち越す設計事項（Codex 7c 指摘）**:
      - **exit の seek は「音声も再同期する seek」= 短い音切れが起き得る**（`VideoPlayer::seek()` が
        audio buffer clear + flush を伴うため）。enter 側の「映像カットで音声無中断」とは非対称。7d/7e で
        「戻る瞬間の短い再同期ギャップを許容」か「完全無音断（= video-only reprime API が要る）」を仕様化。
      - **連続再生 EOF → ✅ 実装済み（2026-07-04、Option A = 音声モードのまま次へ）**: ユーザー確定＝
        音声モードは「音楽プレイヤー」的に使うので、末尾でも映像に戻さず**次の動画の音声を音声モードの
        まま継続再生**する。実装は Codex 案Z（source-swap を音声モード対応化）:
        - 振り分けを raw `is_audio_file` から `ContinuousEofKind{AudioFile, VideoAudioMode, Video}` の
          3 分岐へ（`poll_video`）。`video_audio_mode==Some(idx)` は専用
          `handle_video_audio_mode_continuous_eof` へ。
        - 専用ハンドラは次動画を `try_start_native_video_fast_swap` で source-swap（hidden presenter を
          再利用、映像を出さない）。one-shot `source_swap_keep_audio_mode` を立て、
          `defer_native_video_source_swap_until_decoder_free` が `pending.audio_mode_after_swap` へ焼き込み
          + deferral 開始時から `video_audio_mode=Some(target)` を維持（音楽ビュー無切れ、Codex #5）。
        - swap 完了時（`poll_native_video_source_swap_pending`）に `open_fullscreen` 後
          `enter_video_audio_mode(target)` を再利用して音声モード状態を再確立（presenter は既に hidden、
          teardown / entry_target / music_bookmarks 再ロードを 1 経路に集約）。
        - `SwitchSource` は hidden 中に `hidden_latest_frame` を破棄（前 source の古フレームを exit-to-video
          で present しない、Codex #4）。update branch は進行中 audio-mode intent を維持（Codex P1）、
          exit は swap 進行中ブロック（Codex P2）、forced_presentation は completion の open_fullscreen に
          再焼き付けを委ねてリーク回避（Codex P3）。
        - swap 開始不可の稀ケースは可視動画で開かず現在曲を先頭へ戻して継続（フラッシュ / 固着回避）。
        - **⚠️ 実機で「音声モード再生中に末尾→次曲がシームレスに音声モードのまま切り替わる」ことを
          ユーザー確認待ち**（旧バグ = 前フレーム固着の解消確認）。
      - **F11 / window-mode を音声モード中に押した場合**の挙動（no-op か embedded 音楽ビュー切替か）は 7e。
        現状: `handle_video_input` が gate off + still F11 経路は `GridItem::Video` を除外するので音声モード中の
        F11 は実質 no-op、音楽上バーの window ボタン (`toggle_still_window_mode`) は動く（Codex 7c code note）。
      - native event batch 打ち切り（音声モードへ入ったフレームの stale イベント）はトリガ実装時（7d）に確認。
      - **音声モードへのトグル入場は deferred source-swap / native-event batch 進行中はブロックする**
        （`fullscreen_idx = Some` を直接書く経路 app/native_video.rs ~734/~808 と競合させない、7d、Codex note）。
      - **音楽 HUD の VST ボタン**は現状 `enter_music_vst_shell` が `GridItem::Audio` 限定なので、音声モードの
        動画では no-op になる。7d/7e で video-in-audio-mode も VST シェルへ入れるか、動画では隠すかを決める
        （Codex 7c code note）。
  - **7d** ✅（2026-07-04、**トグル配線・ここから挙動が起動**、ユーザー選択 = **HUD ボタン**）:
    - **入場（動画→音声）= 動画 native HUD 上バーの音符ボタン (♪)**: `NativeTopButtonGlyph::AudioMode`
      (`draw_overlay_music_note_icon`) を `draw_native_top_bar` の `!audio_only` ブロックに追加 →
      `NativeOverlayCommand::ToggleAudioMode` → `NativeVideoOutputEvent::ToggleAudioMode`（2 mapping
      site: `send_native_overlay_command` + inline drain）→ `handle_native_video_output_event` →
      `enter_video_audio_mode`。enter が presenter を detach するので、`poll_video` の native event batch を
      `video_audio_mode` の None→Some 遷移で打ち切る（VST シェルと同じ、stale イベント誤適用防止）。
    - **退場（音声→動画）= 音楽ビュー上バーの動画ボタン (▶ in 画面枠)**: `draw_overlay_video_icon` を
      `draw_music_top_bar` に追加（`video_audio_mode == Some(fs_idx)` のときだけ表示）→ `exit_video_audio_mode`
      を draw 中に直呼び（VST ボタンと同じパターン）。音声モードの動画では VST ボタンは非表示
      （`enter_music_vst_shell` が Audio 限定で no-op のため、7e で対応を検討）。
    - **解析ワーカー**: enter で音楽ビューが描かれると `draw_fs_music_view` → `fs_music_source_for_idx`（動画
      パスを返す）→ `ensure_music_analysis` が自動起動。stop は close/nav の `clear_music_view_state`。
    - **Codex 7d コードレビュー対応**（P1/P2/P3、修正済み）: (P1) 音声モードの動画では音楽ビュー上バーの
      **window ボタンを隠す** — window mode にすると exit の presenter 再生成が常に Fullscreen target で
      不整合になるため（F11/window の音声モード対応は 7e）。(P2) `enter_video_audio_mode` に
      **placement switch / source-swap 進行中は入場拒否**のガードを追加（detach で `PlacementSwitched`
      が届かず pending stale 化するのを防ぐ）。(P3) **音声トラック無し動画は入場拒否**（`VideoInfo::has_audio`
      を見てトースト表示、button 側の非表示化は has_audio を native overlay metadata に流す必要があり 7e）。
      batch break / 2-mapping / mid-draw exit は Codex 確認済み（追加 generation guard 不要）。
    - **実機 FB 第 1 弾（2026-07-04、Codex 検証済み）= 切替が動かない / 画面が消える + ウィンドウモード
      非対応を修正**: ①**動画→音声で画面が消えて音だけ残る根本原因** = video-in-audio-mode も
      `GridItem::Video` なので **2 つの動画 backdrop ゲートが音楽ビュー描画を skip + main HWND を cloak**
      していた。両方に `!fs_music_view_active(fs_idx)` 例外を追加: `native_video_backdrop_target_for_fs`
      (render_fullscreen_viewport 冒頭 early-return)/`native_video_fullscreen_active_for_main_backdrop`
      (update ループの cloak + early-return)。これで音声ファイルと同じ経路（フルスクリーンは専用 viewport /
      ウィンドウは embedded main ctx）で音楽ビューが描かれ、main は un-cloak される。②**ウィンドウモード対応**
      = enter の Fullscreen 限定を撤廃し `Fullscreen | MainWindow` 許可（DetachedWindow は 7e）。exit を
      **現在の presentation** で再 attach（`native_video_target_for_presentation(self.viewer_presentation)`、
      ウィンドウ⇔全画面を音声モード中に切り替えても正しく復帰）。→ これで P1 が正しく解消したので **window
      ボタンの非表示を撤回**（音声モードでも window ボタン表示）。F11 キーも `!current_is_video ||
      fs_music_view_active` で still 経路に通し、ボタンとキーを揃える。③**byte-identical 化**（Codex 助言）:
      viewport builder を video-in-audio-mode では still 側に / `sync_native_video_iconic_thumbnail` は None。
      bin test 3135 緑・fmt/glyph クリーン。**⚠️再実機検証待ち**（フルスクリーン + ウィンドウ両方で ♪→波形 /
      ▶→動画復帰 / タグ★ブックマークループ音量 / long video 音声継続）。
    - bin test 3135 緑・fmt/glyph クリーン。**⚠️ここから実機検証が必要（初の挙動起動）**: 動画再生中に
      ♪ボタン→音声継続で波形表示 / ▶ボタン→動画復帰（seek 音切れは仕様どおり短い） / タグ・★・
      ブックマーク・ループ・音量が音声モードで動く / long video で音声継続。
    - **実機 FB 第 2 弾（2026-07-04）= 切替 OK。追加で 6 点 FB**（①⑤⑥=機能バグ / ③④=見た目 / ①=音切れ）:
      - **⑤ 音声モードで seek すると再生停止（修正済み、commit ab64e8dc、Codex 設計）**: engine actor の
        readiness latch が `has_video`（= 映像 stream の有無、metadata）で first_frame を待つため、映像出力
        OFF 中の seek 後 Buffering に FirstFrameReady が来ず永久固着。actor に runtime `video_output_disabled`
        を持たせ `effective_has_video = has_video && !video_output_disabled` で latch を判定（映像 OFF 中は
        音声だけで Playing 復帰）。`VideoPlayer::set_video_output_disabled` が atomic store と同時に actor を
        直接 lock して同期更新（bounded channel の try_send は drop され得るので不可 / flag→actor→seek 順を固定
        して exit race も防ぐ）。unit test 追加。**has_video metadata 自体は不変**（Codex 確認、is_ready の
        1 箇所のみ effective 化、anchor は has_audio 優先で不変）。
      - **⑥ 動画モードで付けたブックマーク名が音声モードに反映されない（修正済み）**: `exit_video_audio_mode`
        は解析キャッシュ保持のため `music_bookmarks_loaded_for` を残すので、動画側で bookmark を書き換えると
        音楽ビューの `music_bookmarks` キャッシュが stale になる（同 path key で reload されない）。DB
        (`video_bookmark_db`) 自体は動画側 `update_title` で更新済みなので、`enter_video_audio_mode` で
        `music_bookmarks_loaded_for = None` にして次 draw で DB 再ロード。逆方向（音声→動画）は enter 時に
        `fullscreen_video_marker_cache = None` されるので exit で rebuild = 問題なし。
      - **① 音声→動画で音切れ → ✅ hidden presenter 方式で解消（2026-07-04、§5.7.0 参照）**: 旧 detach 方式は
        exit の `seek(現在位置)` が audio buffer を flush して音切れしていた。hidden presenter 方式では presenter
        を drop せず hide + consume-and-hold にし、exit は show するだけ（seek/audio を触らない）なので**完全
        シームレス**。placement 変化を伴う exit も SwitchPlacement（source 保持）で音声無中断（Codex 案D）。
        video-only reprime API は不要になった。**⚠️ 実機で音切れ解消をユーザー確認待ち**。
      - **③ 下 HUD の見た目（シークバー色 / Norm ボタン / 再生時間位置） → ✅ 実装済み（2026-07-04）**:
        `draw_music_bottom_hud`（`ui_music_panels.rs`）を動画 native HUD 値に揃えた。シークバー =
        トラック gray(74) / 角丸 2.0 / 太さ 8 / fill 白(228,228,228)（旧: 青 accent・角丸・太さ 6）。
        ボタン bsz 26→28・gap 6→8、右クラスタ幅（vol 120→144 / dB ラベル 52→60 / Norm 44→28 =
        btn_size / 速度 46→btn_size×1.55）、dB ラベル色 gray(220)→白(238)、再生時間 = 速度ボタン左に
        time_w=132 の固定スロットを取り LEFT_CENTER・14px・白(238)（旧: 右寄せ・13px・gray220、動画と x が
        ズレていた）。Norm ボタンの配色/5 状態は 5c-B3 で既に一致済み（幅のみ調整）。
        - **左クラスタの並び順・グループ間隔・前後ファイル（実機 FB 2026-07-04 の続き）**: 旧実装は
          `頭出し・再生・前M・次M・ループ・連続` の順で gap も均一だった。動画 native HUD に完全一致させ、
          並びを `[頭出し][再生] | [ループ][連続][前ファイル][次ファイル] | [前マーカー][次マーカー]` に、
          グループ内 gap=8 / グループ境界 = gap + group_gap_extra=16、左右端 padding = side_pad=10 にした。
          **前/次ファイル（↑↓ = VideoPrevFile/NextFile）は音声でも表示**し、`music_navigate_file`
          （キーボード ↑↓ と同じ `adjacent_navigable_idx` → `open_fullscreen_from_fs_navigation`）に配線。
          動画のキャプチャパレット（コマ送り ◀▶ / スクショ / 保存）と前/次フレームだけ非表示（§5.8「音楽は
          無視」）。右クラスタの右端 padding も 14→10（side_pad）にして音量バー位置を動画に一致させた。
      - **④ 右パネルの ★・パネル幅 → ✅ 実装済み（2026-07-04）**: `MUSIC_RIGHT_PANEL_WIDTH` 340→430
        （動画 `native_metadata_panel_width()` に一致）。呼び出し側（`ui_fullscreen.rs`）で
        `min(430, view_width×0.5)` にクランプ（動画 `native_metadata_panel_rect` と同じ、Codex P3）。★ は
        共有 `draw_rating_stars` で描いており動画と同一（幅を揃えたことでタグ chips の窮屈さも解消）。
        - **既知の制限（§5.8 の方針どおり）**: 音楽 HUD は動画の `CompactionTier` を共有しない（プランで
          「音楽は常に Full」と決定済み）ため、ビュー幅が狭いと右クラスタ + 時間スロットが左ボタン群と
          重なりうる（Codex P2）。前/次ファイルボタン追加で重なり閾値は ~814px（limiter 表示時）まで広がったが、
          フルスクリーン音楽ビューの実幅は通常 1280px 以上でこの領域に入らないので許容。将来 compaction を
          共有する場合は 5c-B4 で対応する。
  - **7-hidden** ✅（2026-07-04）: ① の hidden presenter 実装（§5.7.0 の「実装完了」注記が正本）。
  - **7-eof** ✅（2026-07-04）: 連続再生 EOF の音声モード対応（Option A = 音声モードのまま次動画の音声へ、
    Codex 案Z）。§5.7.1 の「連続再生 EOF → ✅ 実装済み」注記が正本。実機確認待ち。
  - **7-③④** ✅（2026-07-04）: 下 HUD（シークバー色 / ボタン寸法 / dB ラベル色 / 再生時間位置）と右パネル幅を
    動画 native HUD に揃えた（§5.7 の ③④ 注記が正本、§5.8 HUD 共有の続き）。build + test 3136 green +
    Codex レビュー（P3 = 右パネル幅クランプ修正、P2 = 狭幅 overlap は §5.8 の no-compaction 方針で許容）。実機確認待ち。
  - **7-navfix** ✅（2026-07-05）: 音声モード中の file-nav（前後ファイル）が回帰していたのを修正。前後ファイル
    ボタン（③④で追加）とキーボード ↑↓ はどちらも `open_fullscreen_from_fs_navigation` を通るが、そこの既定
    fast-swap が keep_audio_mode=false で hidden presenter の source だけ差し替え、音声だけ次へ進んで映像が
    前フレームで固着していた。同経路に音声モード判定を追加し、音声モード中に隣の**動画**へ移るときは 7-eof と
    同じ keep_audio_mode source-swap（`source_swap_keep_audio_mode` + `try_start_native_video_fast_swap(Some(true),
    true)`）で音声モードのまま継続。非動画へ移るときは `open_fullscreen` が video_audio_mode=None にして通常表示。
    Codex レビュー指摘なし・test 3136 green・実機 OK。これで 7e の「file nav」は解消。
  - **7-rclick** ✅（2026-07-05）: 音声モード中の**右クリック（再生終了）とリングショートカット**が効かない
    のを修正。原因は `handle_fs_wheel_and_click`（ui_fullscreen.rs）の egui right-drag ブロックが
    `!state.is_video` で gate されており、Video アイテムが音声モード（presenter は SW_HIDE で egui 音楽ビューが
    前面）でも走らなかったこと。native 経路（`handle_video_input` / presenter WndProc）は音声モードで gate off
    ＋ hidden window に OS マウスが来ないため、**どちらも右クリックを処理していなかった**。
    - 修正①: gate を `!state.is_video || video_in_audio_mode` に拡張（`video_in_audio_mode = state.is_video
      && fs_music_view_active(idx)`）。context は `current_right_drag_context()` = VideoFullscreen（アイテムが
      Video）なので、**動画リング**が出る（画像リングではない）。短タップ → close = 動画/音声ファイルと同じ再生終了。
    - 修正②: native ガイド抑止を **音楽ビュー全般**（`fs_music_view_active`）に広げた。`sync_native_video_ring_guide_overlay`
      は `context==VideoFullscreen && !music_view` のときだけ native HUD ガイドを出し、`sync_native_video_mouse_gesture_overlay`
      も music view では出さない。presenter HUD が無い（音声ファイル）/ hidden（動画→音声モード）なので、egui の
      `draw_mouse_ring_flick_overlay` / `draw_mouse_gesture_overlay` が音楽ビュー上に直接リングを描く。
    - 修正③（実機 FB 2 回目）: **音声ファイル単体**の右クリックリングも画像リングのままだったので、リング context の
      判定を統一。新 helper `fullscreen_uses_video_ring_context(fs_idx) = current_fullscreen_is_video || fs_music_view_active`
      を `current_ring_shortcut_context` / `current_right_drag_context` が使う。これで **音声ファイル / 動画→音声モード /
      通常動画すべてが VideoFullscreen（メディア）リング**になる（再生・シーク・マーカー・ミュート・ループ）。
      `current_fullscreen_is_video` 自体は不変なので native 動画の backdrop / focus / owner 判定には影響しない。
    - 修正④（Codex P2/P3）: 音楽ビューで VideoFullscreen リングアクションを撃ったとき、状態が別管理のものは
      **音楽 helper に分岐**する: `VideoLoop`→`cycle_music_loop_mode`、`VideoBookmark`→`add_music_bookmark_at_current`、
      `VideoMarkerPrev/Next`→`music_marker_jump`（いずれも `music_bookmarks` / loop target を再計算し音楽パネルと整合）。
      `VideoMute` は `toggle_video_session_mute_for_fs_idx` が音楽 HUD と同じ `video_session_muted`+player を触るので分岐不要。
      presenter 前提の `VideoTileMode` と、音声パスに video pin を残す `PinRepresentativeThumb` は music view では
      トースト表示して no-op。`VideoCapture` は音声では worker 側で失敗トースト（無害）。
    - close teardown（Issue A）は既存 `close_fullscreen`（clear_music_view_state + video_audio_mode=None +
      fs_cache.clear() で hidden VideoPlayer を drop）で完結しており、右クリック close がその経路に合流する
      ことで一貫。**元から ×/Esc の teardown は正しく、壊れていたのは右クリック経路だけ**だった。
      Codex レビュー 3 ラウンド（P2 = 音楽 helper 分岐で解消、P3 = tile/pin を guard、最終ラウンド新規指摘なし）・test 3136 green。
  - **7-audiomode-key** ✅（2026-07-05）: 音声モード切替を**操作カスタマイズ（keymap）対応**にした（実機 FB）。
    従来は ♪ HUD ボタン（`NativeVideoOutputEvent::ToggleAudioMode`）のみ。新 `KeyAction::VideoToggleAudioMode`
    を追加し既定キー = **Z**（`FsVideo` context。画像の Z=`FsZoomMode` は `FsImage` で scope 分離のため非競合）。
    - enter: `handle_native_video_key_event`（native presenter key 経路、非 detached / detached 両方）に
      `matches_vk_action → enter_video_audio_mode` を追加。detached は enter 側の reject でトースト。
    - exit: 音楽ビューの egui キー経路に `consume_action_no_repeat → exit_video_audio_mode`（`video_audio_mode
      == Some(fs_idx)` のときだけ。音声ファイル単体は consume して no-op）。no_repeat は native の `!key.repeat` と
      揃え、Z 押しっぱなしで enter 直後に即 exit するのを防止（Codex P2）。
    - keymap plumbing 一式（enum / ALL_ACTIONS / ini_name / description / context=FsVideo / trigger=Press /
      default_chords=Z / `docs/keymap.ini.default`）。tooltip は ♪ ボタン（native、`NativeOverlayShortcutLabels`
      に `toggle_audio_mode` 追加）と「動画表示に戻る」ボタン（egui）の両方に実効ショートカットを併記（Codex P3）。
    - Codex レビュー 2 ラウンド（P2 no_repeat / P3 tooltip 対応後、新規指摘なし）・test 3136 green。
  - **7e-vst** ✅（2026-07-05、実機 OK）: **VST 状態引き継ぎ**（動画→音声モードの VST ボタン）。
    approach A = **映像プレゼンター流用**（ユーザー選択）: 音声モードでは presenter が hidden で
    VST エディタ窓（presenter owner）を出せないので、VST ボタンで presenter を **un-hide** して VST
    ホストにする（映像は GUI の背後に見える）。VST チェーンは app グローバル `dsp_bridge` 共有なので
    音への効果は元から引き継がれ、追加したのは GUI 表示制御のみ。プレーン音声の `music_vst_shell`
    （新規 presenter 方式）とは**別機構**。
    - 新 state `App.video_audio_vst: Option<VideoAudioVstState { fs_idx, phase: Opening|Active }>`。
      中央述語 `fs_music_view_active(fs_idx)` を VST 表示中は false にして「動画扱い」に一括追随
      （backdrop/cloak/front/描画 dispatch/ring/right-click/キーゲート = ~98 sites が自動追随）。
    - `enter_video_audio_vst`（guard 後 presenter を un-hide → phase=Opening、GUI はまだ出さない）/
      `tick_video_audio_vst`（`ensure_native_video_front` の後に呼び、owner 登録 = `native_video_front_synced_hwnd
      ==hwnd` を待って GUI 表示 → phase=Active。§5.9 と同じ遅延ラッチ。bridge 死亡 / VST 無効化 /
      非フルスクリーン化 / presenter 消失で自動撤収）/ `exit_video_audio_vst`（GUI/owner を畳んで
      presenter を **re-hide** = drop せず音声モードへ戻す、音切れなし）。GUI 後始末は
      `teardown_video_audio_vst_gui` helper に共通化（exit と tick の mismatch フォールバックで共有）。
    - 直接 `video_audio_mode` 読みの gate（poll_video）: `is_music_mode` / resume 保存位置 /
      連続 EOF 種別（VST 中は通常 Video EOF）/ VST owner 同期許可 / 音楽ループ境界 tick / HUD raise、
      および `ensure_native_video_front` early-return・focus guard を `&& video_audio_vst.is_none()` で分離。
    - native HUD 経路（`handle_native_video_output_event`、epoch チェック前）: VST 中は `ToggleVst3Gui`
      / `ToggleAudioMode`（♪）→ exit、`ToggleWindowMode` → exit + window 切替、× は通常 close へ
      フォールスルー。native key 経路: VST 中は Esc / Z → exit。egui 音楽上バーの VST ボタンは音声
      モードでも表示し `enter_video_audio_vst` へ振る（プレーン音声は従来 `enter_music_vst_shell`）。
    - file-nav: **native 経路**（`open_native_video_fullscreen_from_navigation_with_options`）は fast-swap
      前に GUI/owner だけ畳んで presenter は**可視のまま**（次動画が通常映像で開く、真っ黒回避、Codex P1v2）。
      **egui 経路**（音楽ビュー ↑↓）は `exit_video_audio_vst`（re-hide）→ keep-audio source-swap（7-navfix）。
    - `close_fullscreen` / `open_fullscreen` で `video_audio_vst` も clear。
    - **Codex 設計相談 1 ラウンド**（bool→Option{phase}、GUI 表示 defer、直接読み gate 監査、native key
      intercept、EOF/window/presenter-close guard）+ **コードレビュー 3 ラウンド**（P1 native-nav bypass →
      funnel teardown、P2 tick teardown gaps ×2 → helper 共有 + Active 前 hwnd チェック、P1v2 re-hide で
      次動画真っ黒 → native 経路は可視維持、最終「全解消」）。build + test 3136 green + fmt/glyph clean。
  - **7e-detached** ✅（2026-07-05、実機 OK = ①主機能 / ②ゲート / ④regression）: **DetachedWindow(F12)
    の音声モード対応**（動画を別ウィンドウ表示のまま ♪/Z で音声モードへ、▶/Z で動画復帰）。描画/backdrop/
    host-resync 経路は既に `fs_music_view_active` 述語で音楽ビューへ追随するので、enter の DetachedWindow
    reject を撤廃するだけでほぼ成立（Explore マップ + Codex Q1 で確認。`native_video_target_for_presentation`
    は元から detached host hwnd + client rect を返す）。追加防御 3 点（Codex 設計 1R + コードレビュー 3R）:
    - **enter で detached は entry_target 確定を必須化**: `video_audio_mode_entry_target` を teardown 前に
      先取りし、DetachedWindow で `None`（別ウィンドウ生成中 / host 未捕捉の過渡フレーム）なら toast + no-op。
      None のまま進むと exit が fallback（detach+attach+seek = 短い音切れ）へ劣化するのを防ぐ。
    - **音声モード中の detached host-resync を defer**（`try_resync_detached_video_host` 先頭で
      `video_audio_mode.is_some() && video_audio_vst.is_none()` なら `return false`）: death-gate は child
      生存中だけ保護するので、音声モード中に host teardown で child 死亡 →
      `sync_detached_video_child_presenter_rect` の SwitchPlacement が hidden presenter を audio-mode exit と
      同様に un-hide し「音声モードなのに動画が出る」のを防ぐ。child が死んでも exit 側の SwitchPlacement /
      fast-show が作り直す（VST ホスト中は presenter を意図的に出しているので通常経路）。
    - **音声モード中の F12（presentation 切替）は gate off**（②はゲート維持で決着）: `toggle_detached_viewer_mode`
      先頭の単一チョークポイントで `video_audio_mode.is_some()` を弾く（egui fs / native / main window / VST
      サブモードの全入口が合流。`fs_music_view_active` は VST 中 false なので入口側判定では submode を取りこぼす
      → チョークポイントに集約、Codex P2）。トースト「音声モードを終了してから別ウィンドウ表示に切り替えて
      ください」。加えて遅延 F12 detach migration（`pending_detached_video_host_switch`）中は enter を
      in-flight switch 扱いでブロック（Codex P2）。
    - 回帰テスト: `detached_video_host_resync_defers_during_audio_mode` /
      `f12_toggle_is_blocked_during_video_audio_mode`。build + test 3138 green + fmt/glyph clean。
  - **③ 音声ファイルの F12 / always-new 別ウィンドウ化 = Stage AUDIO で再開（2026-07-07）**:
    R1c 以降の resync gate 統一と detached lifecycle リワークで、以前の wgpu Validation Error 系を
    再調査する前提が整ったため、音声も動画と同じ **単一メディアウィンドウ**に合流する仕様へ変更。
    `viewer_item_supports_session` に Audio を追加し、F12 は no-op ではなく main / detached migration を行う。
    `detached_viewer_open_images_in_window` ON では音声も新規 open 時に detached メディアウィンドウへ入り、
    F12 で main に一時移動しても次の明示 open は設定どおり detached へ戻る。`music_*` 状態は bundle 化せず、
    メディア窓が常に 1 本という不変条件で main 側との混線を構造的に排除する。
  - **7e-残り**: long video の memory・audio 継続 smoke（① seek 音切れは 7-hidden、連続再生 EOF は 7-eof、
    file nav は 7-navfix、右クリック/リング/close は 7-rclick、音声モード切替キー（既定 Z）は 7-audiomode-key、
    VST 引き継ぎは 7e-vst、DetachedWindow(動画) は 7e-detached で解消済み。③ 音声ファイル別ウィンドウ化は Stage AUDIO で
    再開）。② 音声モード中の F12 は 7e-detached でゲート維持決着（hidden presenter の
    ウィンドウ跨ぎ移送を要するため本 increment ではスコープ外）。

### 5.8 動画/音楽 HUD・パネルの描画コード共通化（Inc 5 FB、B 案）

ユーザー実機 FB（倍速/音量/下バーボタン/ブックマークパネルが動画と違う）を受けて、
**動画 native overlay の egui 描画を共有モジュールへ抽出し、動画と音楽ビューが同一コードで描く**
方針を確定（ユーザー選択 2026-07-02）。動画 overlay は既に「描画関数が `metadata` を受け取り
`NativeOverlayCommand` を push する」構造なので、描画とコマンド処理が分離済み＝共有しやすい。

- **共有対象**: コントロール行（頭出し/再生/ループ/前後マーカー/時間/**速度ポップアップ**/ミュート/
  **音量スライダー(dB 表示)**/normalize）・シーク行（バー + マーカー + ホバー）・メタ/タグ/★ パネル・
  ジャンプ/ブックマークパネル・**一括登録ダイアログ**・上バー。音楽側は発行コマンドを player/self
  操作へ翻訳する薄いアダプタを持つ。
- **動画専用（共有しない）**: ホバーサムネプレビュー・タイルモード・Perf グラフ・（動画のみの）
  prev/next file・capture パレット等。音楽側では出さない。
- **ブックマークパネル**: 見た目は動画ジャンプパネルに寄せ、一括登録は動画と同じダイアログを共有
  （IME も動画実装に揃う）。通常音声はブックマークのみ。再生中の player がチャプターを持つ場合は
  チャプター節も出す（ピン/サムネ欄は出さない）。
- **リスク管理**: released な動画 overlay の改修になるので、小インクリメント（コントロール行 →
  パネル → 一括ダイアログ）に分け、各段で build + test + Codex レビュー。動画側の見た目・挙動を
  バイト等価に保つことを最優先。
- **Inc 7 との関係**: 共通化しておくと Inc 7（動画→音声モード）で映像をカットして音声モードに
  切り替えても HUD/パネルが同一コードで描かれ、切替前後の視覚ジャンプが起きない。

#### 5.8.1 実装 handoff（2026-07-02、動画HUD描画のマップ結果 = 次セッションの着手点）

動画 native overlay の描画構造を調査した結果。共有モジュール（新設 `src/video/hud_drawing/`（仮）
または `src/ui_music_panels.rs` から呼べる `pub(crate)` 群）へ抽出する際の起点。

**すでに独立関数（純 egui・そのまま共有しやすい）**（`src/video/native_presenter/overlay_draw.rs`）:
- `draw_native_top_bar(...)`（:2520 付近）+ `draw_native_top_button(...)`（:1344）+ 各 `draw_overlay_*_icon`
  （play/pause/replay/loop/continuous/skip_to_marker/arrow/save/camera/close/window_toggle/tile/perf/vst3、
  `draw_overlay_button_bg`）。アイコンは全部 painter だけの純関数。
- `draw_native_jump_panel(...)`（:390）+ `draw_native_jump_row(...)`（:586）= 左ジャンプ/ブックマークパネル。
  per-row = サムネ + 種別ラベル(PIN/BM/CH) + 時刻 + タイトル + 編集/削除ボタン。クリックで `Seek`。
- `draw_native_bulk_bookmark_dialog(...)`（:1059、サイズ計算 `native_bulk_bookmark_dialog_size` :890）= 一括登録
  ダイアログ。egui `TextEdit::multiline` + `parse_chapter_text` プレビュー + 登録/エクスポート/全削除。
  **IME は標準 egui TextEdit + `pending_paste` フィールド経由**（presenter 非依存）。
- コマンドは全部 `commands: &mut Vec<NativeOverlayCommand>` に push する分離構造 → 音楽側は同じ関数を
  呼び、発行 command を music の実操作（`music_seek_to`/`add_music_bookmark_at_current`/`delete_music_bookmark`/
  `rename_music_bookmark`/`import_music_bookmarks`/`export_music_bookmarks`）へ翻訳するアダプタを書くだけ。

**モノリシック（inline、要抽出）**: 下 HUD コントロール行（replay/play/loop/continuous/prev-next file/
prev-next marker/capture palette + 右クラスタ: 時間 / 速度ボタン+ポップアップ / mute / normalize /
音量スライダー(dB 表示)）は `src/video/native_presenter/mod.rs` の `NativeEguiOverlay::run` に
**ベタ書き（おおよそ :6184-7587）**。シーク行（バー + マーカー + ホバーサムネ）も同 Area 内 inline。
→ 抽出が最重量。state スナップショット（position/duration/is_playing/volume/muted/playback_speed/
loop_mode/continuous_mode）+ command sink を取る関数へ切り出す。速度ポップアップと音量スライダーは
inline のカスタム描画（標準 egui slider ではない）。

**共有しないバリア（動画専用＝音楽側は無視/省略）**: コンパクション階層（幅でボタン間引き。純関数
`calc_tier(width)` に切り出し、音楽は常に Full か指定 tier）/ `last_drawn_*_rect`（native HWND の
SetWindowRgn 用。関数は rect を返し、呼び出し側が使うか無視するか決める）/ ホバーサムネ texture
（native の wgpu surface 依存。`Option<TextureId>` を渡し音楽は None）/ Perf グラフ / VST3 パネル /
normalize 進捗ダイアログ / 動画のみの prev-next file・capture palette。

**⚠️ command 名は実 enum で要確認**（マップ調査は近似名を報告）。実際は `ToggleLoop`/`ToggleContinuous`/
`JumpMarker{next}`/`NavigateItem{delta}`/`SetPlaybackSpeed`/`SetVolume{volume,persist}`/`ToggleMute`/
`SetRating`/`AddBookmarkAt`/`DeleteBookmark`/`SetBookmarkTitle`/`BulkAddBookmarks`/
`ExportBookmarksToClipboard`/`ClearAllBookmarksForCurrent` 等（`src/video/native_presenter/mod.rs` の
`NativeOverlayCommand` 定義を参照）。

**推奨増分順（各段: build + test + Codex、動画側はバイト等価維持）**:
- **Inc 5c-A（左ブックマークパネル + 一括ダイアログ + IME）✅ 完了（2026-07-02、commit 518c00b6 +
  P2 fix fa714a40、Codex P1/P2/P3 クリア、test 3126 green）**:
  - `draw_native_jump_panel` の本体を `draw_native_jump_panel_body(ui, panel_rect, opts, ...)` に抽出。
    `NativeJumpPanelOptions`（title/empty_text/show_pin_button/show_bulk_button/show_pins/
    show_chapters/show_section_headers/show_thumbnails）で通常音声=ブックマークのみに切替。動画は
    `VIDEO_JUMP_PANEL_OPTIONS`（全 true）で呼ぶだけ＝バイト等価。`draw_native_jump_row` に
    `show_thumbnail` 追加（false=サムネ列省略・行高 52px・テキスト +12px）。
  - `NativeBulkBookmarkDialog`/`NativeBookmarkTitleEdit` と body/bulk dialog/title editor/size fn を
    `pub(crate)` 化、`overlay_draw` を `pub(crate) mod` 化。
  - 音楽側は `draw_fs_music_bookmarks_panel` → `draw_music_bookmark_ui` に置換。共有 body を音声 opts で
    呼び、独自インライン import 欄を廃止。改名・一括登録は動画と同一の中央モーダル
    （`draw_native_bookmark_title_editor` / `draw_native_bulk_bookmark_dialog`）を使い IME・貼り付けが
    動画実装に揃う（Inc 5 FB ⑤ 解消）。発行 `NativeOverlayCommand` を music 実操作へ翻訳
    （Seek/AddBookmarkAt/DeleteBookmark/SetBookmarkTitle/BulkAddBookmarks/Export/ClearAll）。
  - App フィールド: `music_bookmark_rename/import_open/import_text/export_seconds_only` を撤去し
    `music_bookmark_title_edit` / `music_bulk_bookmark_dialog`（動画と同型）を追加。
  - モーダル表示中は端ホバーパネル非表示 + timeline seek 抑止 + FS ショートカット抑止
    （`music_bookmark_modal_open()`）+ 半透明バックドロップ（`Order::Middle`）で背後クリック吸収 +
    HUD 操作を `interactive=false` で明示停止（多層防御、Codex P2）。
  - **未確定/フォロー**: 中央モーダルの中心決めは (0,0) 原点前提（fullscreen viewport / 埋め込みとも
    `full_rect.min≈(0,0)` を確認済み。検証で万一 window mode でズレたら shared fn に origin を渡す）。
    共有ジャンプ行の "BM" 種別ラベルは音声でも各行に出る（動画と同一 anatomy、冗長だが許容）。
- **Inc 5c-B（下 HUD コントロール行）← 次はここ。最重量・最高リスク**: モノリスを state スナップショット +
  command sink 関数へ抽出。速度ポップアップ・音量スライダー(dB 表示)・各ボタンを共有。動画/音楽の両方が
  呼ぶ。②③解消。現行の暫定 `draw_music_bottom_hud`（`ui_music_panels.rs`）をこの共有版へ置換する。
  - **精査済みの正確な境界（2026-07-02）**: 下 HUD Area は `NativeEguiOverlay::run` 内
    `src/video/native_presenter/mod.rs` **6187–7542**（`if bottom_hud_visible { egui::Area::new("native_video_seek_hud")…show(ctx,|ui|{…}) }`）に
    インライン。この 1 closure に **シーク行（bar + hover サムネプレビュー = ピン/ブックマークの action 付き
    ~6960-7130）**、**コンパクション階層 `CompactionTier`（幅でボタン間引き 6308-6336）**、**左クラスタ 4 グループ
    （replay/play | loop/continuous/prev-next-file | prev-next-marker | capture palette 4 ボタン）**、**右クラスタ
    （time / speed ボタン / mute / normalize / volume dB スライダー + label + limiter indicator）** が全部入り。
    速度ポップアップ本体は別途 5214/6901 付近（`video_speed_popup_open` state）。
  - **動画専用（音楽は無視）**: hover サムネプレビュー + RequestSeekThumbnail、CompactionTier、capture palette、
    prev/next-file、normalize/limiter。→ 抽出関数は `show_*` フラグ + `Option<TextureId>` + tier で gate。
  - **推奨サブ分割（各段バイト等価 + Codex）**: (5c-B1) ✅ **完了（2026-07-02、Codex P1/P2/P3
    クリア、test 3121 green）** 右クラスタの **volume dB スライダー**を `pub(crate)` helper
    `draw_overlay_volume_slider(ui, painter, vol_rect, volume, id, tooltip, &mut last_volume_target)
    -> Option<(volume, persist)>`（`overlay_draw.rs`）へ抽出し動画/音楽で共有。動画側はインライン
    （track + fill + dB tick + click/drag/right-click reset + drag_stopped persist）を丸ごと helper 呼び出しへ
    置換しバイト等価（`volume` の finite シャドウは呼び出し側で維持しラベルへ伝播）。音楽側は暫定
    slider（accent fill + circle handle のみ）を共有版へ置換 → dB 目盛り・0dB 右クリックリセット・
    フェーダーマッピングが動画と一致。App に `music_hud_last_volume_target` を追加（drag 確定用の
    frame 跨ぎ state）。`!interactive`（モーダル中）は dummy target に逃がして自 state を汚さない
    （Codex P3）。→
    (5c-B2) ✅ **完了（2026-07-02、Codex P1/P3 なし・P2 fix 済み、test 3117 green）** speed ボタン +
    プリセット popup を `pub(crate)` helper `draw_overlay_speed_control(ctx, ui, painter, speed_rect,
    text_center_y, playback_speed, button_id, popup_area_id, container_left, container_width, hud_top,
    &mut popup_open, &mut popup_rect_out) -> Option<speed>`（`overlay_draw.rs`）へ抽出。動画は inline
    （button bg + ラベル + 左クリック toggle / 右クリック x1 reset + `PLAYBACK_SPEED_CHOICES` popup +
    外クリック close + HWND rect 記録）を丸ごと helper 呼び出しへ置換しバイト等価（`video_speed_popup_open`
    と `last_drawn_speed_popup_rect` のローカルを `&mut` で渡す）。音楽は暫定の「クリックで巡回」
    （`MUSIC_SPEED_PRESETS` / `format_speed`）を撤去し共有 popup に統一 → ラベルが `format_playback_speed`
    （"x1.5"）に、選択肢が動画と同じ 11 段に揃う。App に `music_speed_popup_open` を追加。popup 位置は
    `hud_rect.left()/width()/top()` を渡す。`!interactive`（モーダル中）は dummy popup_open に逃がす
    （B1 と同じ多層防御）。popup X clamp を正規化して狭幅 panic を防止（Codex P2、正常幅では挙動不変）。→
    (5c-B3) ✅ **完了（2026-07-02、Codex P1/P2/P3 なし、test 3117 green）** 各ボタン
    （頭出し/再生/前後マーカー/ループ/ミュート）を `draw_overlay_*_icon` + `draw_overlay_button_bg` の
    共有 primitive で音楽 HUD を描き直し。7 関数（button_bg / play / pause / replay / loop / speaker /
    skip_to_marker icon）を `pub(super)` → `pub(crate)` に広げる（可視性拡大のみ = 動画は挙動不変）。
    音楽の暫定ローカル（`draw_double_triangle` / `draw_loop_icon` / `draw_speaker_icon` / `btn_bg` closure）を
    撤去。マッピング: 頭出し = replay ↺（seek-to-start+play で動画 replay と同義）、前後ブックマーク =
    skip-to-marker |◀ / ▶|（`markers_present` で淡色）、ループ = active blue bg + loop icon、
    ミュート = speaker icon。背景が動画同様「idle 透明 / hover / active blue」に、アイコンが白系に揃う。→
    (5c-B4) 余力があればコントロール行全体を snapshot+sink 関数へ。**一括抽出は 1350 行 released video の
    バイト等価維持が困難なので必ず段階化**。
- **Inc 5c-C（上バー）**: `draw_native_top_bar` を音楽の上バーに流用（音楽向けにボタン集合を調整。
  Row stepper は音楽専用で足す）。
- **Inc 5c-D（シーク行）**: seek 行を共有関数へ。

残る音楽ビュー暫定 UI（`ui_music_panels.rs` の `draw_music_bottom_hud`）は 5c-B/C/D で共有版へ
順次置換していく。置換完了までは暫定 UI が動く（ユーザー「仮なら可」）。左ブックマーク UI は
5c-A で共有版に置換済み。

### 5.9 音声 VST モード（native シェル、Inc 6 ②、B-prime）

Inc 6 は 2 部構成。**① チェーン通過**は済み（§7.7、commit b32e6805）。**② VST GUI/設定パネルの
音声対応**は、当初計画（「上バーに egui `show_vst3_manager` を出す」）を **HWND リスク調査の結果、
native presenter を再利用する方式に転換**した（ユーザー承認 2026-07-03 + Codex 設計相談）。

**なぜ egui パネル直載せをやめたか**: プラグイン editor GUI は bridge プロセス所有の native Win32
ウィンドウ。その owner/z-order/focus のハードニング（`fullscreen_owner_hwnd` 強制 owner
= `dsp/mod.rs:317/425`、HUD overlay HWND、focus handoff、editor_hwnds allowlist、raise burst）は
**すべて native presenter HWND 前提**。音楽ビューは egui フルスクリーンビューポート（別 HWND）で
描くため、そこへ GUI を載せると `fullscreen_owner_hwnd` 未設定 → cursor/foreground フォールバック
（＝動画で不安定だった経路）に落ち、presenter スレッド不在で topmost 再アサートも駆動されない。
＝動画で苦労した z-order/focus 作業をやり直す高リスク。

**採用＝案 B-prime（走行中の同一プレイヤーに native 出力を attach/detach）**:
VST ボタンで、**同じ `VideoPlayer` / `AudioOutput` / CPAL stream / decoder / audio pump / `DspBridge`
/ normalize 状態 / 音楽解析状態を全て生かしたまま**、`NativeVideoOutput`（presenter）だけを生成
（enter）・破棄（exit）する。音声スレッドに一切触れないので**原理的に無中断**。native シェル中は
黒画面＋動画と同一の HUD/VST パネル/プラグイン GUI を出し、音楽グラフ（timeline/spectrum）は
出さない（ユーザー確定「グラフ非表示・プラグインは動画と同一レイアウト」）。

**却下案**: (A) 開き直し（`VideoPlayer::open` 再呼び → decoder/pump/CPAL 作り直しで音声途切れ、
無中断要件違反）。(B) SwitchPlacement 拡張（presenter↔presenter 専用＝既存 presenter を別
placement に作り直す経路。headless→native の「presenter 無し→有り」は表現できない）。

**Codex が特定した統合点（B-prime、着手起点。行番号は目安）**:
- `src/video/mod.rs`（`VideoPlayer::open` 近傍）: `attach_native_output_from_config(config)` を新設。
  open が初回に native 出力を spawn するのと同じ内部フィールドを再利用。exit は `take_native_output()`
  を再利用/拡張して native 出力だけ drop。
- `src/video/mod.rs` present ループ（フレーム無しで sleep する箇所）: **overlay-only render/tick**
  パスを足し、フレーム無しでも HUD/VST パネルが更新されるように。**Inc 7 の地ならしにもなる。**
- `src/video/mod.rs`（`native_presenter_pending` 相当）: frameless 音声 native を「準備中で永久固着」
  にしない（first video frame を永遠に待たない）。
- `src/app.rs`（`native_video_presenter_config` = :45613 付近）: 同 config を再利用しつつ
  audio-only / native-VST モードのフラグ or config 経路を足す。
- `src/app/native_video.rs`（:1149 付近）: フルスクリーン HWND owner / HUD 同期を「動画専用」から
  「native フルスクリーンメディア全般」へ一般化。
- `src/app/native_video.rs`（:2244 付近、native presenter イベント処理）: 音声用に gate。
  play/seek/volume/VST/normalize/close は通す、動画専用コマンド（tile 等）は no-op/reroute。
- `src/ui_fullscreen.rs`（`draw_fs_music_view` = :19322）: VST トグル追加＋native VST モード中は
  音楽グラフを抑止。

**ライフサイクル順序（正しさの核）**:
- **enter**: 音声＋生きたプレイヤーを検証 → native 出力 attach → presenter HWND 生成待ち →
  **editor 表示より前に** `register_fullscreen_owner(presenter_hwnd)` → `set_hud_hwnd(overlay)` →
  `editor_hwnds_snapshot` 更新 → VST editor/パネルを show/topmost。
- **exit**: presenter HWND が生きているうちに VST GUI を hide/re-owner → topmost/editor 状態クリア →
  `set_hud_hwnd(0)` → `unregister_fullscreen_owner()` → native front / VST geometry 追跡クリア →
  全画面では `MusicVstShellPhase::Returning` に入り、既存 viewport を隠す既存経路へ渡す →
  音楽ビューの初回描画 → Visible + Focus → 同じ世代の viewport の exact `Some(true)` →
  **native 出力だけ drop**。**音楽状態は消さない**。段階は既存の動画→音声モードと共用する。
  Returning は音楽ビューを覆わず、presenter 由来の操作は close を除いて受け付けない。
  外部アプリの前面化・メインへの明示入力・表示形態/世代の変更では待たずに破棄する。
  項目削除・ウィンドウ表示への切替・全画面 close・項目移動・host exchange も待たない。
- **close**: `CloseFullscreen` / `Window(CloseRequested)`（×）は全画面を閉じて一覧へ戻る。
  音楽ビューへ戻るのは Esc・VST ボタンと、presenter の hard close 検出（`native_closed_idx`）。
  hard close では死んだ native 出力をその場で破棄し、Returning の入力所有権だけを
  音楽 viewport の Focus 受領まで保持する。
- **teardown 非対象**: `clear_music_view_state` / normalize cleanup は **toggle では呼ばない**
  （解析・spectrum・ブックマーク・normalize scan を生かしたまま）。real フルスクリーン close /
  player unload 時のみ。normalize scan は native VST モード中も poll を続け、native overlay の
  normalize コントロールを同一 state に同期する。

**リスク**: 音声途切れ＝低（音声側不触）／ライフサイクル＝中（released presenter の HWND 順序）。

§1.1161 (2026-12-23): 上記 Returning を実装。専用の待機時間や再試行ではなく、既存の
音声モードと同じ viewport handoff に統一することで状態の組合せを減らす。
まれな失敗は既定の割り切り (ログ・通知) とし、回復の状態は追加しない。
実機はサブ PC の Claude が確認した (2026-12-23、Esc と VST のボタンで各 3 回、音楽の画面へ戻った)。

修正1回目: owner同期・HUD前面化は共通のpresenter現役判定を使いReturningを除外する。
batchは被覆から非被覆への遷移時だけ打ち切り、復帰中の後続closeを残す。
メインcontextの明示openで前シェルを即時終了し、トレイ格納でも復帰を中止する。
hard closeの死んだnative出力はその場で破棄し、ReturningだけをFocus受領まで保持する。

修正2回目: ctxを持つ `open_fullscreen_from_fs_navigation` は、メインのシェルが
音楽ビューを覆っていれば通常離脱を先に行う。旧viewportを非表示・解放してから
`open_fullscreen` がReturningを即時終了し、次の項目の初回描画が既存のVisible+Focusを発行する。
ctxを持たない入口のため、`open_fullscreen` の即時終了は残す。新しい状態・猶予は追加しない。
EOFハンドラからの回帰を追加した。

修正3回目: Returningからの即時終了はVST GUIの後始末を繰り返さず、出力だけを破棄する。
2回隠すと、保存したGUIの重なり順が空で上書きされるため。
関連テスト769件は成功 (nextest)。直す前の動きに戻すと復帰の検査が落ちる。実機は未確認。

**段階化（各段 build＋test＋Codex、動画側バイト等価維持）**:
- **②-1** ✅: present ループの overlay-only tick（frameless 耐性）＝土台。commit 07bf2644。
  `NativeVideoOutputConfig.audio_only` を新設し、frameless 時に (a) startup で `first_presented`
  を立てて `native_presenter_pending()` の永久固着を防止、(b) `waiting_for_first_frame=false`、
  (c) アイドル sleep を 16ms 化。全て audio_only ガードで動画側バイト等価。Codex P1-3 ゼロ。
- **②-2** ✅: `VideoPlayer` の native 出力 attach/detach。`attach_native_output_from_config(config)`
  を新設（`open()` の spawn と同じ self フィールドを再利用＝clock/video_rx/pump/decoder/dsp/
  normalize/解析を作り直さない）。detach は既存 `take_native_output()`（drop で presenter
  スレッド cancel+join、音声不触）。dead-code プリミティブ（呼び出し元は②-3）。
- **②-3** ✅: App 側 enter/exit ライフサイクル。`App.music_vst_shell: Option<MusicVstShell>` を新設。
  重要発見＝`ensure_native_video_front`・イベント drain・owner 同期は**既にプレイヤー種別非依存で
  毎フレーム audio player 上を走っており**（native 出力が無いので no-op）、attach した瞬間に自動作動
  ＝「HWND owner/HUD 一般化」はほぼ無償。`enter_music_vst_shell`（attach のみ、GUI 表示は遅延）/
  `tick_music_vst_shell`（`native_video_front_synced_hwnd==hwnd` で owner 登録済みを待って GUI 表示・
  `show_vst3_manager`、pending 中 repaint）/ `exit_music_vst_shell`（GUI を main へ re-owner+hide →
  owner/HUD 明示クリア → Returning → Focus受領後に `take_native_output` drop、音楽状態保持、冪等）。
  Esc / `ToggleVst3Gui` は音楽ビューへの離脱開始でbatchを打ち切る。
  `CloseFullscreen` / `Window(CloseRequested)`（×）は一覧へ戻る。
  hard close（`native_closed_idx`）は `music_shell_before` で冪等に離脱し、死んだ出力は直ちに破棄する。
  非 Fullscreen は toast 拒否。
  イベント gate（再生/VST/normalize/Window は通す、`MouseButton`/`MouseWheel`・動画専用・
  bookmark/tag/★/nav・loop/continuous は no-op、Esc=離脱）。呼び出し元は②-4。Codex 設計相談
  ＋コードレビュー2ラウンド（High×3, Medium×4, Low×1 すべて対応、最終 PASS）。
- **②-4** ✅: UI。音楽下 HUD の右クラスタ（Norm の右）に「VST」ボタンを追加（Norm ボタンと
  同じ rx レイアウト・windows + vst3 有効時のみ・momentary）。クリックで `enter_music_vst_shell`。
  `draw_fs_music_view` はシェルが覆う Opening / Active の間 `show_timeline` / `show_spectrum` を false に
  して音楽グラフと spectrum worker を止める。Returning は覆わず、初回から描く（§5.9）。

**Inc 6 ② 完了** ✅（②-1〜②-4）: 音声 VST native シェルが実機で使える状態。VST ボタン → 動画と同じ
黒画面 + HUD + プラグイン GUI（音途切れなし）。現在の終了区分は、VST ボタン / Esc /
presenter の hard close 検出で音楽ビューへ復帰、`CloseFullscreen` / `CloseRequested`（×）で一覧へ戻る。

**Inc 6 ② 実機検証 OK + 実機 FB 対応完了** ✅（2026-07-04、commit 7f0611c2）:
- **起動時 VST3 wedge 回帰を修正**: Inc 6 ① で音声が VST チェーンを通るようになり、起動時の自動音声再生が
  バックグラウンド VST3 チェーンロード中（add_plugin リセット中）に小ブロックを push → `process_block`
  100ms timeout ×3 → セッション全体 auto-disable（動画 VST も巻き添え死）。修正 = 音声 open も
  `vst3_startup_load_pending()` で遅延（動画をミラー、`vst3_deferred_video_open` → `vst3_deferred_media_open`
  へ rename + resume guard を Video|Audio 化）。本物 wedge の auto-disable 安全装置は不変。Codex 診断確定。
- **上バーを動画 native と一致**: 音楽ビュー egui 上バーを native（54px 高 / title y=20 15px = `info.title`
  埋込メタ優先 / ボタン center y=27）に合わせ、右クラスタ `[閉じる×][フルスクリーン切替][VST]` は native
  アイコン描画 fn を共有（pub(crate) 化）＝同形状・同 X 位置。VST ボタンはフルスクリーン時のみ表示。
  Row +/− 反転（+=ズーム）+ VST との隙間。native シェル上バーは audio_only で Tile/Perf ボタンと 2 行目
  動画情報を非表示。
- **シェル離脱モデル（動画一致）**: VST ボタン→VST 抜け音楽ビュー（FS 維持）/ フルスクリーン切替→ウィンドウ
  モード + VST 抜け / ×（`CloseFullscreen` / `CloseRequested`）→close_fullscreen（一覧）/
  Esc・presenterのhard close検出→音楽ビュー。

**Inc 7 との相乗り**: ②-1 の「native presenter を frameless で回す」capability は Inc 7（動画→音声
モード）の中核 building block。②で先に入れておくと Inc 7 が楽になる。

---

## 6. 永続化設計（D8 / D11）

- **正本 = in-memory LRU（永続化しない、2026-07-03 方針転換、D8）**:
  - `src/app.rs` の `music_analysis_lru: Vec<(MusicAnalysisKey, Arc<TimelineAnalysis>)>`。
    キー = path（正規化）+ size + mtime。件数上限 `MUSIC_ANALYSIS_LRU_MAX=6` と bin 総数予算
    `MUSIC_ANALYSIS_LRU_MAX_BINS=150万` のどちらか先に達した方で古い方から追い出す。単曲が
    予算超（数時間コンサート ~67 万 bin は入るが桁違いの巨大曲）なら LRU に載せない（小さい
    有用エントリを追い出さない、Codex P2）。`music_analysis_lru_insert_bounded` はユニットテスト
    済み（件数/予算/超過スキップ/move-to-front）。
  - `TimelineComplete`（全尺確定）だけを LRU に載せる。progressive partial は display 専用で
    載せない（途中 prefix を確定版として誤キャッシュしない）。
  - ルックアップは `image_metas`（フォルダスキャン済み (mtime,size)）で楽観的に行い UI スレッド
    stat を避ける（設計 Codex P2）。ただし `image_metas` は stale になり得るので、**ワーカーが
    背景で fresh stat して検証**し、ヒットに使った値と食い違えば解析し直す + LRU 挿入キーは検証済み
    (mtime,size) を使う（外部更新時の stale ヒット補正、code Codex P2）。size 不明は LRU 不使用。
  - **なぜ永続 DB をやめたか**: spectrum が再生位置 ±1 秒窓のため全尺 PCM を毎回デコードする
    ので、永続キャッシュが節約するのは解析パスだけで実利が薄い。progressive 表示で miss 体験
    も滑らか。→ セッション内の A/B 切替を即時にする in-memory LRU で十分。
  - **旧 `audio_analysis.db`（`src/audio_analysis_db.rs`、u16 量子化 BLOB + deflate、削除 UI）は
    撤去（superseded）**。未リリースにつきマイグレーション不要（D11）。旧経緯は git 履歴参照
    （commit b00b26f8/47584c44 で 23x 縮小したが、上記の理由で永続化自体をやめた）。
- **ブックマークは動画機構を再利用**（D5.1、ユーザー確定 2026-07-01「フォーマットは動画と同じ」）:
  保存 = `src/video_bookmarks.rs` の経路を音声 path key で共有（専用テーブルは作らない）。
  import/export フォーマット = `src/video_bookmarks_parser.rs`（`mm:ss タイトル`）。埋め込みチャプター
  からの取り込みは初期スコープ外（動画側にも無いので揃える）。
- **対象範囲**: 実ファイル音声 + 実ファイル動画のみ。動画→音声モード（`VideoAudioOnly`）は動画
  path を key に。**ZIP/PDF 内の音声は対象外**（ユーザー確定 2026-07-01）。

---

## 7. 機能パリティ・チェックリスト（2枚: モデル項目 §7.1-7.8 + 配線コントラクト §7.9）

### 7.1 タイムライン表示（`WaveformBin` ベース）
- [x] 上段 DJ 風カラー波形（`band_energy` / `transient` / `transient_band`）（Inc 3b、実機目視待ち）
- [x] **上段波形を L/R ステレオ表示**（上半分=左ch / 下半分=右ch、2026-07-03 Inc 5c-C）。
  `WaveformBin` に `peak_l/rms_l/peak_r/rms_r` を additive 追加（music-core §2.1、`#[serde(default)]`）。
  mono 素材は L==R で従来どおり対称。L/R が全ゼロの既定/旧 bin は mono にフォールバック描画。
  in-memory 化 (§6/D8) 済みなのでディスク増はゼロ。
- [x] loudness+bass root レーン（高さ=250Hz以下の低域音量を既存の音量正規化へ。
  `loudness_db + 10·log10(band_energy[0])`、低域エネルギー0は高さ0。
  色=`TimelineBassTrack` の計算済みbinのリズム投票。
  未計算は既定色、tooltipは描画済みの同じ票）（鍵盤設計§13、旧binのbass値は本体表示に使わない）
- [x] key レーン（上記trackのchromaを全幅6秒・左右3秒で集計し、24調のプロファイルと既存の信頼度式で推定。
  窓はPCM実尺へ切り詰め、重みを省略する前に全フレームの計算済みを確認する。
  未計算は灰色・tooltipなし、計算済みの調なしも灰色。推定と未計算状態はrow textureと一緒に保持し、
  hoverは表示中の値だけを読む。旧binのchroma・調信頼度は表示に使わない。高さは既存の新hint信頼度式を維持）
- [x] 歌声目安レーンはキャンセル済み。`center_ratio` は汎用の stereo center metric として残す。
- [x] Row 秒数切替（解析キャッシュ再生成せず raster のみ作り直し）（Inc 3b、上バー巡回）
- [x] メトリクスレーンのホバー（レーン名/値/時刻/推定音名）（Inc 3b）
- [x] 再生カーソル行の自動スクロール（手動スクロール中は追従しない）（Inc 3b、follow_playhead）

### 7.2 MIDI 半音 spectrum（下段）
- [x] E0–C#10 / MIDI 半音ごとのバー、多解像度 FFT（`SpectrumAnalyzer`）（Inc 4、常駐ワーカー。2026-07-05 に 20Hz–18kHz の等比分割から変更）
- [x] 88 鍵の中央は HarmNet L の基音確率 × 音量ゲート、上／下は奇数／偶数倍音比のグラデーション（`draw_pitch_keyboard`。色相・残光は維持）
- [x] ホバーで周波数 Hz + 近似音名（Inc 4、`draw_spectrum_hover`）
- [x] 再生位置周辺 ±1s の PCM 窓を tap（Inc 4、案A = 展開済み PCM をスライス。§11 参照）
- [x] 状態を持つ推論は spectrum worker 内で連続計算し、PCM 同一性とフレーム番号で継続／助走を判定（[鍵盤の基音推定設計](music-keyboard-harmnet-plan.md)）

### 7.3 beat/bar grid
- [x] `BeatGrid` 表示（低 confidence は非表示 or 淡色、`BeatTrackingStatus`）（Inc 3b、draw_beat_grid）
- [ ] 手動 BPM / first beat 補正の永続化（`UserCorrected`）（未着手）

### 7.4 再生制御
- [x] Play / Pause / Stop / seek / volume / mute（`VideoPlayer` メソッド）（Inc 3a/3b）
- [x] 上情報バー常時表示 / 下シークバー常時表示（D3）（Inc 3a/3b）
- [x] Open / D&D 直後の自動再生（全尺解析を待たない）（Inc 3a）
- [x] **音量ノーマライズ（Norm 系）**（2026-07-03 Inc 6 Norm）。**「音声＝映像なし動画」で動画の
  normalize サブシステムを丸ごと共有**（音声は `FsCacheEntry::Video` の headless `VideoPlayer` なので
  `handle_toggle_normalize` / `start_normalize_scan_inner` / `poll_normalize_scan` /
  `init_normalize_state_for_opened_video` / `maybe_start_normalize_scan_for_play_intent` /
  `start_normalize_scan_for_deferred_play_intent` / `disable_normalize_globally` がそのまま動く）。
  - **挙動（D13）**: `build_audio_player_for_open` を動画 `build_video_player_for_open` と同型化。
    ON + 未測定 + autoplay のとき `start_normalize_scan_before_play=true` で preroll suspended +
    autoplay off で開き、無補正音の一瞬の burst を避ける。`start_fs_load` 音声分岐で
    `init_normalize_state_for_opened_video` +（再生前スキャン=deferred / それ以外=intent）を動画分岐と
    同型に呼ぶ。DB ヒット=gain 即適用 + OnApplied、ミス=初回スキャンして音量を揃える。専用トグルは
    新設せず動画と同じグローバル設定 `audio_normalize_enabled` に従う。cache-hit 再生では
    `init_normalize_state_for_opened_video` を再度呼び HUD state を再同期。
  - **HUD**: 下 HUD 右クラスタに Norm ボタン（動画 native HUD と同じ 5 状態・配色・ラベル）+ limiter
    インジケータ（`player.limiter_ceiling_hit_seq` の増加で赤ドット点灯、normalize 有効時のみスロット確保、
    seq 巻き戻りで消灯）。**左クリックのみ**（右クリックは背後 FS 右クリックと二重動作するため不使用、
    音量/速度と同方針）: Off→ON / OnApplied・ProvisionalApplied→OFF / **OnUnmeasured→OFF**（動画の
    右クリック救済が無いため左クリックを OFF に割当、再測定は OFF→ON で未測定判定→再スキャン）。
  - **再生前スキャンモーダル**: `draw_music_normalize_modal`（動画 native `draw_native_normalize_progress`
    の egui 版）を最前面描画。× / ESC でキャンセル。`music_normalize_modal_active` でパネル / timeline
    seek / HUD / FS ショートカットを抑止（`music_modal_open` に統合、`handle_fs_key_input` 音声ガード追加）。
    デコードエラーがモーダル中に出たら err early-return でスキャンを cancel して入力ロックを解く。
  - インフラ: `VideoPlayer::limiter_ceiling_hit_seq()` 公開 getter 追加。normalize ハンドラ 3 つを
    `pub(crate)` 化。スキャン機構は windows 限定なので Norm ボタン / モーダル / deferred は `#[cfg(windows)]`。
  - ⚠️ VST3 チェーン共有（normalize→VST3→limiter）は Inc 6 VST3（別増分）。本項は normalize/limiter のみ。
- [x] **ループ 3 モード**（Off / 全体 / ブックマーク間）（2026-07-03 Inc 5c-C）。**状態は動画と共有**
  （`settings.video_loop_mode`、ユーザー確定「音声＝映像なし動画」）。音声はチャプター無しなので
  `cycle_loop_mode(has_ch=false)` が自然に Off→全体→ブックマーク間を巡回。`L` キー
  （`KeyAction::VideoLoop` 共有）/ 下 HUD ループボタンで切替。ブックマーク区間ループの境界 seek は
  `tick_music_loop_boundary`（映像 `tick_native_video_loop_boundary` の音声版・egui 経路なので cfg 不問）。
  ⚠️ **旧 `music_loop_enabled`（2 値トグル）は `poll_video` が音声のループ設定を毎フレーム
  `video_loop_mode`（既定 Off）で上書きしていたため実質機能していなかった**（音声ガード追加で修正）。
- [x] **連続再生**（Off / 連続 / 連続+ループ）（2026-07-03 Inc 5c-C）。**状態は動画と共有**
  （`video_continuous_mode`）。下 HUD の連続再生ボタンで巡回。EOF で display 順の次 `GridItem::Audio` を
  `open_fullscreen_from_fs_navigation` で自動再生（`find_next_audio_in_display_order` /
  `handle_music_continuous_eof`、映像 `handle_video_continuous_eof` の音声版）。連続再生中はループ無効。
  seek は全経路を `music_seek_to`（&mut self 化）へ集約し `apply_music_loop_mode` を内包
  （ブックマーク区間ループ target の再計算漏れを防ぐ）。ブックマーク CRUD 後も `apply_music_loop_mode`。
- [x] **再生位置の resume 設定**（2026-07-03 Inc 5c-C）。`music_open_resume`（一覧から開く）+
  `music_nav_resume`（移動 = ↓↑/ホイール/Ctrl+↑↓）、両方 `ResumeMode` で**既定=最初から**
  （誤って別曲へ行って戻っても頭から / 従来「常に先頭」を維持）。`build_audio_player_for_open` が
  `from_grid`（start_fs_load 音声分岐で `std::mem::take`、grid open 直後の移動でスティッキー true が
  残らないよう `open_fullscreen` の grid_open_intent を音声分岐でも戻す）+ 設定から動画共有の純関数
  `video_resume_for_open` で resume 秒を決める。位置は動画と同じ `video_resume_positions` に path キー
  保存（音声→音声の eviction 前に `save_all_video_resume_positions`）。環境設定「履歴と復元」に音声行を追加。
  ⚠️ **follow-up**: resume=続き で保存位置が初期ビューポート外の音声を開いたとき、タイムラインが
  playhead へ自動で寄らない（既定 FromStart では非発生のオプトイン事象。cache hit 時の resume seek
  非同期タイミングを扱う状態管理が要るため保留）。
- [x] **タイムライン UX 実機 FB**（2026-07-03 Inc 5c-C）: ①グラフ範囲外クリック（最終行より下の余白 /
  部分行の末尾余白）で曲末尾へシークする不具合を、純関数 `timeline_seek_target_secs` で `row>=rows` /
  `t>=duration_secs` を棄却して修正。②▲▼ボタンでスクロールしても再生位置へ即引き戻される不具合を、
  「playhead 可視で毎フレ follow 再ON」を廃止し `music_timeline_scroll_cooldown_until`（1 秒）+「再生中 &&
  クールダウン経過 && playhead 画面内 && 画面外へ出かけている」ときだけ追従、に変更。③ループボタンの
  ブックマークモードアイコンを動画 native HUD と同じ「ブックマーク+ループ」合成表示に統一。
  ※ ホイールは前後ファイル移動に割当済なのでタイムラインスクロールは▲▼ボタン+スクロールバー担当。
  ④scrollbar ドラッグでも追従クールダウン (ScrollArea offset 差分検出、egui 既定スクロールアニメの
  offset 反映遅延に対し ScrollAnimation::none 即時化 + 150ms grace で誤検出回避)。⑤タイムライン入力:
  シークは**左クリック/左ドラッグのみ** (egui `response.dragged()` は全ボタン true で右/中クリックの
  微小移動が誤シーク→不快音 → `dragged_by(Primary)` 限定)、**中ボタンドラッグでグラフ縦パン** (ハンド
  ツール、ポインタ状態直読み)、**Ctrl+ホイール上下で Row 秒数 (解像度) 切替** (handle_fs_key_input の
  音声セクションで一般ホイールハンドラより前に横取り消費、通常ホイールは前後移動へ流す)。
- [x] **キーボード操作パリティ**（2026-07-03 Inc 5c-C、commit 4d762bb2 + 3d6b0454、Codex 2 ラウンド
  P1/P2/P3 ゼロ）。音声フルスクリーンで未配線だった Video\* キーを「映像なし動画」で系統的に配線
  （すべて動画の共有 `KeyAction` を `handle_fs_key_input` の音声セクションで `consume_action`）:
  - **再生/一時停止**（`VideoPlayPause` = Space/Enter）。esc/FsClose 判定より前で Enter を先取り消費
    するので、動画同様 **Enter = 再生トグル / Esc = 閉じる**。robust 化のため
    `should_close_fullscreen_on_enter` の第 1 引数を `is_video_item` → `is_media_item`（動画 OR 音声）
    に一般化し、キーカスタマイズで VideoPlayPause から Enter を外す / FsClose を別キーに変えても音声が
    image 用 close 経路で閉じないようにした（Codex P2）。
  - **頭出し**（`VideoSeekStart` = W）。先頭 seek + 即再生。下 HUD の頭出しボタンと実体
    `music_seek_start` を共有（HUD 側もこれに寄せて単一化）。
  - **シーク**（plain ←→ 固定 chord = ∓5s、Shift+←→ = `VideoSeekBack/ForwardSmall` = ∓1s、
    Ctrl+←→ = 同 `Large` = ∓30s）。実体 `music_seek_relative`（pos+delta を [0,dur] にクランプして
    `music_seek_to`）。**従来 ←→ はファイル移動だったが動画同様シークに変更**、前後ファイル移動は
    ↑↓（`VideoPrevFile/NextFile`）へ集約（generic arrow consume に `!current_item_is_audio` ガード）。
  - **前後ブックマーク**（`VideoMarkerPrev/Next` = J/K）。seek 先決定は純関数
    `video_bookmarks::marker_target` を動画と共有し、音楽の下バーも `music_marker_jump` に渡す。
    マーカー集合は freshness gate 付き `music_bookmark_starts_for`（path 一致 + 昇順 filter/dedup）。
  - **ミュート**（`VideoMute` = M）。`toggle_video_session_mute_for_fs_idx`（音声 player set_muted +
    settings.video_muted）。
  - 全 seek / 頭出しは `music_seek_to` 経由でブックマーク区間ループ target を再計算。

### 7.5 ブックマーク（左パネル、動画機構を再利用 D5.1。5c-A で動画 UI を共有）

§1.1359 / §1.1413: 手動追加と一括登録は `video_bookmarks.rs` の同じ位置
(`SAME_POSITION_SECS` = 0.001 秒以内) の判定を共有する (K1)。
一括登録では、登録前の一覧を `format_chapter_lines(…, true)` で書き出し、
`parse_chapter_text` で解析した行と時刻・タイトル・表記精度が一致する行も重複として飛ばす。
書き出しの照合対象はトランザクション内で追加前に一度だけ作る。
同じ貼り付け内で追加した行とは同じ位置だけで比較する。
前後移動の判断は `video_bookmarks::marker_target` に集約する (K1: 画面・入力間で統一)。
`VideoPlayer::marker_landed_secs` は pending または中断されていない最後の seek 先を読むだけで、状態を追加しない。
現在位置から 0.5 秒以内の着地点を使い、次は現在位置と着地点の大きい方から 0.001 秒超先、
前は着地点から 0.001 秒超手前へ進む。着地点がなければ現在位置以前の最近の印を使い、
その印から 0.5 秒未満なら一つ前へ進む。前がなければ 0.05 秒超で先頭へ戻る。
比較する印は `clamp_seek_target` と同じ時刻に丸め、末尾で同じ位置への次ジャンプを繰り返さない。
音楽はブックマークだけを対象にし、下バーも `music_marker_jump` に押下を渡して通知する。

- [x] 一覧表示（通常音声はブックマークのみ。player がチャプターを持つ動画→音声モード等では
  チャプター節も表示。代表サムネなし）（Inc 5 → 5c-A で `draw_native_jump_panel_body` 共有、
  チャプター表示は 2026-07-14 追加）
- [x] 現在位置に追加（`KeyAction::VideoBookmark`、既定 `B`）/ 削除 / 改名（中央モーダル改名ダイアログ）/ クリックでジャンプ（Inc 5 / 5c-A）
- [x] インポート（動画と同一の中央モーダル一括登録ダイアログ = `draw_native_bulk_bookmark_dialog`、`parse_chapter_text` + プレビュー。IME・貼り付けが動画実装に揃う）（5c-A）
- [x] エクスポート（一括ダイアログ内、`format_chapter_lines` + `seconds_only` トグル）（Inc 5 / 5c-A）
- [x] シークバー上のマーカー表示（Inc 5、黄色縦線）

### 7.6 右パネル
- [x] タグ chips（画像パネルと同一 UI を再利用 `draw_music_tag_section`）/ ★ レーティング（`get_rating`/`set_rating`）（Inc 5）
- [x] 音楽情報（format/duration/sample rate/channels/bitrate/埋め込みメタ = avformat probe）（Inc 5）

### 7.7 VST3
- [x] audio pump チェーン共有（normalize→VST3→limiter）（Inc 6 ①、commit b32e6805）。
  `build_audio_player_for_open` が動画と同じく `dsp_bridge` を渡すだけ。有効化/チェーン定義は
  プロセス共有 `DspBridge` singleton に従い、環境設定/動画側で組んだチェーンがそのまま音声にも
  効く。音楽ビュー自体に VST UI は持たない＝**追加の HWND 配線ゼロ**。
- [ ] VST GUI / 設定パネルの音声対応（Inc 6 ②、**B-prime = native presenter を走行中の音声
  プレイヤーに attach/detach**。§5.9 参照。上バーの VST ボタンで native シェルへ切替）
- [ ] 動画と同じ plugin state / チェーン管理（②で presenter を共有すれば動画と同一経路になる）

### 7.8 動画→音声モード
- [ ] 上バーで音声モードトグル（映像カット）
- [ ] 位置・音量・VST 状態の引き継ぎ（同一 `VideoPlayer`）
- [ ] 逆トグルで映像復帰

### 7.9 サブシステム配線コントラクト（music 固有・バグの巣）
ラボ計画書「本体統合用の非同期境界」表を本体の実識別子へ接続。各行が「ラボと同じ挙動 + mIV 作法」に
なったらチェック。

| 境界 | ラボ | 本体接続先 | チェック観点 |
|---|---|---|---|
| decode/timeline 解析 | loader worker(symphonia) | 新解析ワーカー(FFmpeg→`analyze_stereo_timeline`) | [x] UI スレッド非同期 / cancel(新ファイル+close) / path 一致で stale 破棄（Inc 3b。部分解析 merge は未実装=miss は全尺待ち） |
| 再生 | cpal 簡易プレイヤー | `VideoPlayer`(headless) + audio pump | [x] seek/volume/mute/normalize が動く / 映像 decode を走らせない（Inc 3a、engine audio-only） |
| VST3 | `NoopEffectChain` | `DspBridge`(audio pump 既存) | [ ] realtime callback で直接呼ばない / 失敗時 auto-disable / 動画と同一 state（Inc 6） |
| row raster | raster worker | 移植 raster worker | [x] cache key+generation+row version / 1 frame 少量 upload / 古い結果を採用側で破棄（Inc 3b） |
| spectrum | spectrum worker | 常駐 spectrum worker + 展開済み PCM スライス | [x] 全尺解析と独立の常駐ワーカー / pending 中は旧 bands 保持 / 高々 1 in-flight で coalesce（Inc 4、案A。ring buffer では ±1s 窓に足りず PCM をスライス、§11） |
| repaint | — | `request_repaint_after` | [x] pending worker は request_repaint_after(50ms) / 再生中は VideoPlayer が駆動（Inc 3b、busy spin 回避） |
| grid/viewer lifecycle | — | GridItem::Audio / fs_cache / detached | [x] 新ファイルで旧 worker cancel / close_fullscreen で worker+raster cache 破棄（Inc 3b） |

---

## 8. インクリメント分割（独立してビルド・テスト・実機確認できる単位）

各 Inc の完了条件: **ビルド緑 ＋ テスト緑 ＋ 実機でラボと同じ見え/音 ＋ Codex レビュー P1/P2 なし ＋
コミット**。受け入れを満たさなければ次へ進まない。リスクの高い「動画→音声モード」は最後に隔離。

- **Inc 0: lab→master マージ + 依存配線 + アセット方針**
  - `lab`→`master` を `--no-ff` マージ（`crates/music-core` + `tools/music_lab` + 統合 docs）。
    lab は本体 `src/`/`build.rs`/`vendor/` 不変（`merge-tree` dry-run で確認、comic Inc0 と同じ）。
  - `Cargo.toml` に `music-core = { path = "crates/music-core" }`（symphonia は本体に足さない）。
  - 音楽アイコンのアセット方針決定（内蔵グリフ or 同梱 PNG。グリフ lint 対象）。
  - 受け入れ: `cargo build --bin mimageviewer-core` 緑 / 既存テスト緑 / music-core テスト緑 / `cargo fmt --check` clean。

- **Inc 1: GridItem::Audio + 検出 + 固定アイコンサムネ**
  - `GridItem::Audio` 追加、`SUPPORTED_AUDIO_EXTENSIONS`、検出 2 箇所、全 match アーム更新（§5.1）。
  - グリッドで音楽アイコン固定表示（サムネワーカー不使用、`ThumbnailState` 特別扱い）。
  - 受け入れ: 音声ファイルが一覧に音楽アイコンで出る / ソート・選択・★・タグ facet が Video 同等に動く。
    ダブルクリックは Inc 3 まで no-op で可。

- **Inc 2: 解析データ層（decode + `analyze` + `audio_analysis.db`）** — ✅ **実装済み（2026-07-02）**
  - ✅ `src/audio_decode.rs`: FFmpeg (avformat + avcodec + swresample) で 1 ファイルを全尺
    デコードして 48kHz interleaved stereo f32 PCM を作る（`decode_audio_file_to_stereo_f32`）。
    packed f32 抽出手順は `video/decoder.rs` の実績実装を踏襲。`analyze_audio_file` が
    decode → `analyze_stereo_timeline` を合成。
  - ~~`src/audio_analysis_db.rs`: `TimelineAnalysis` の SQLite キャッシュ~~ **→ 撤去（2026-07-03、
    §6/D8 参照）**。当初は path+size+mtime+`analysis_version` の SQLite キャッシュだったが、
    永続化自体をやめて in-memory LRU（`music_analysis_lru`）に置き換えた（spectrum が全尺 PCM を
    毎回デコードするので永続キャッシュの実利が薄い）。以降の Inc 3b/4/5 の記述で
    `audio_analysis_db` 参照/保存とあるのは、この LRU 経路に読み替える。
  - ✅ **決定性テスト**: 固定合成 PCM → `analyze_stereo_timeline` が安定（bins/version 一致）。
    DB roundtrip / stale / version-gate / 壊れ JSON テスト計 7 本。
  - **📌 増分境界の調整（2026-07-02）**: 当初 Inc 2 に含めた「解析ワーカー（背景スレッド +
    cancel + poll）＋ トリガ」は **Inc 3 へ移動**した。理由 = 解析の起動契機は「音楽ビューを
    開いたとき」で、その consumer（タイムライン表示）と open 経路は Inc 3 で作るため。フォルダ
    閲覧のたびに全音声を pre-decode するのは無駄なので Inc 2 では起動しない。Inc 2 は
    「decode + analyze + DB」の**データ層**（呼べば動く純関数群）に閉じる。
  - ⚠️ FFmpeg decode の**実動作は実機検証項目**（DLL + 実ファイルが要る）。コンパイル・API
    整合は確認済み、解析と DB は機械なしでテスト済み。
  - 受け入れ（データ層）: build 緑 + DB/決定性テスト緑。ワーカー化・「開くと解析」・UI 応答性は
    Inc 3 で担保する。

- **Inc 3: 音楽ビュー骨格 — `VideoPlayer` 再生 + timeline canvas + 上情報バー/下シークバー常時**
  - 音声フルスクリーンで `VideoPlayer`（headless）を作り自動再生。egui viewport に timeline canvas
    （row raster worker、部分解析対応）+ 上情報バー常時 + 下シークバー常時。play/pause/seek/volume/mute。
  - **解析ワーカー（Inc 2 から移動）**: 音楽ビューを開いた時に `audio_decode::analyze_audio_file`
    を背景スレッド（cancel + mpsc + `poll_*`）で走らせ、`audio_analysis_db` を参照/保存する
    (`docs/ui-responsiveness.md` §2 テンプレ)。cache hit は即表示、miss は解析完了まで待つ。
    新ファイルで旧ワーカー cancel。UI スレッド同期 I/O なし（perf 計装）。
  - 受け入れ: 音声を開くと自動再生 + timeline 表示 + seek/play/pause + 上下バー常時。ラボと同じ見え/音。

  **✅ Inc 3b 実装済み（2026-07-02、commit b89d779a + Codex 修正 7575071c）**:
  - §1.1162 B2: ベース・調の全曲解析は `music_bass_analysis` で既定 1 本 / 最大 4 本 / Off を選ぶ。ensure が起動時に本数を確定し、変更は次に開いた曲から有効。
    Off はベースの計算と LRU ベースの表示だけを省き、キャッシュの組・デコード・timeline 解析は保持する。
  - **解析ワーカー**: `src/app.rs` に `MusicAnalysisPending` + `ensure_music_analysis` /
    `poll_music_analysis` / `cancel_music_analysis`。`run_music_analysis`（背景スレッド）が
    `std::fs::metadata` → `audio_analysis_db` 参照 → miss なら FFmpeg decode + analyze + DB 保存を
    **全て UI スレッド外**で行う。cache hit は 1 poll で表示、新ファイルで旧ワーカー cancel、
    `close_fullscreen` で worker + raster cache を破棄。解析 config は `bin_secs=0.010`
    （ラボと同じ、`audio_decode::analyze_audio_file_with_config`）。
  - **row raster worker + DJ 波形描画**: `src/ui_music_timeline.rs`（新規）にラボの
    `TimelineTextureCache` + raster worker + `render_timeline_row_image`（spectral 波形 /
    transient アクセント / Loudness+Bass root・Key メトリクスレーン / beat grid / playhead）+
    key/bass root 検出 + color helper を移植。`draw_music_timeline` は `ScrollArea` 子 UI 向けに
    適応し seek 要求を返す。**Codex P2 対応**: raster request は `Arc<TimelineAnalysis>` を渡し、
    行ウィンドウ切り出し（`timeline_bins_window_range`）はワーカー側で zero-copy 実施
    （UI スレッドで数千 bin をコピーしない）。`App.music_analysis` も `Arc` 保持。
  - **`draw_fs_music_view` 統合**: 解析が揃えば中央領域に `ScrollArea` + timeline
    （縦スクロール・follow-playhead・クリック/ドラッグ seek）、未了は音楽アイコン + 「解析中」。
    上情報バーに Row 秒数切替（クリック巡回、`next_row_secs`）を追加、上下バー常時維持。
  - **Codex 修正 (7575071c)**: P2 = 上記 Arc 化。P3 = spawn 失敗 / worker 切断で
    `music_analysis_error` をセット（「解析中」固着回避）、pending 中の repaint は
    `request_repaint_after(50ms)`（busy spin 回避）。
  - **据え置き（意図的、文書化）**: (a) raster FIFO 優先度 — 1 曲の row 数は 10〜30 と小さく
    各 raster も小画像のためサムネグリッド規模の問題にならない。(b) 解析フェーズの
    キャンセル — 支配的な全尺 decode は既にキャンセル可、`analyze_stereo_timeline` を
    cancel 対応にすると music-core の書き換えになるため（§2.1 で禁止）。
  - **⚠️ 実機未検証**: 実際の音が鳴る中でのタイムライン表示 / seek 追従 / Row 切替は
    ユーザーの GUI 目視待ち（FFmpeg DLL + 実ファイルが要る）。ビルド + 単体テスト緑 + fmt clean +
    Codex code review (P1/P2/P3 なし) 済み。
  - **部分解析ストリーミング（先出し）**: ✅ **実装済み（2026-07-03、Inc 5c-C）**。cache miss 時、
    `decode_audio_file_to_stereo_f32_streaming` がデコード進行に合わせて蓄積プレフィックス PCM を
    `on_partial` で渡し、`run_music_analysis` が `analyze_stereo_timeline(prefix)` を **幾何級数
    スケジュール**（初回 ~2 秒 → 倍々、wall-clock 150ms throttle、全長 50% 超で抑制）で先出し。
    poll が `Timeline` を置換するので波形が順次埋まる。x 軸幅は player duration（→ probe → 解析）
    基準で安定。timeline cache は解析 `Arc` identity 変化時に全 `row_version` を進めて既存 tile を
    再ラスタ（playhead→可視の優先描画はそのまま再利用）。partial 後に decode 失敗しても波形は消さ
    ない。music-core は無改変。Codex 設計レビュー（P1×1 / P2×4 / P3×2 すべて反映）+ code review 済み。
  - **残り（Inc 3 の未実装）**: 手動 BPM 補正は未着手。歌声目安レーンはキャンセル済み。

- **Inc 4: MIDI 半音 spectrum worker（下段）** — ✅ **実装済み（2026-07-02、半音バー化 2026-07-05）**
  - `SpectrumAnalyzer` 常駐 worker + 展開済み PCM の playhead ±1s スライス（案A、§11 で確定）。
  - ✅ `src/ui_music_spectrum.rs`（新規）: `MusicSpectrumState`（常駐ワーカー + 描画状態を封じる）+
    `MusicPcm`（Arc 共有 PCM）+ ラボの `draw_spectrum` / `draw_pitch_keyboard` / spectrum color helper
    移植。窓切り出し（`spectrum_window_range`）はワーカー側で行う。高々 1 in-flight + coalesce。
  - ✅ `run_music_analysis`（app.rs）: 全尺 PCM を **1 回だけ**デコードして timeline と spectrum で共有。
    `MusicAnalysisMsg::{Timeline, Pcm}` の 2 メッセージ化（cache hit は timeline 即送 → PCM 追送）。
    `poll_music_analysis` は Disconnected まで drain。close/新ファイルで `music_spectrum.clear()` + `music_pcm=None`。
  - ✅ **progressive spectrum PCM（2026-07-07）**: `MusicPcm` を `Mutex<Vec<f32>>` の追記式共有バッファに
    変更し、`Pcm` メッセージをデコード**開始前**に送る（`decode_audio_file_progressive` が差分を
    `append`、spectrum worker は `copy_window` で ±1s 窓をコピー）。74 分級で下段グラフが数十秒出ない
    問題を解消（§5.6 / §11）。下段に「解析中…」ローディング表示を追加。unit test =
    `music_pcm_progressive_append_grows_and_windows` / `music_pcm_with_prefix_sees_current_samples`。
  - ✅ `draw_fs_music_view`: 中央領域の下端に spectrum 帯（180px）を確保、`update` + `draw` を配線。
  - ✅ ビルド緑 + bin test 3122 緑（spectrum 単体 7 本）+ fmt clean + clippy 新規警告なし。
  - **⚠️ 実機未検証**: 実際に音が鳴る中でのスペクトラム挙動 / 鍵盤ハイライト / ホバーはユーザー GUI 目視待ち
    （FFmpeg DLL + 実ファイルが要る）。テスト音源 = `<音声のフォルダ>\`（115 ファイル）。
  - 受け入れ: 下段アナライザがラボと同じ挙動。長尺ロード中でも（PCM デコード完了後は）全尺 timeline 解析を待たない。

- **Inc 5: 右パネル（タグ+設定+音楽情報）+ 左パネル（ブックマーク）**
  - 右: 動画のタグ/★/設定経路ミラー + 音楽情報ブロック。左: ブックマーク一覧（命名/追加/削除/改名/
    ジャンプ/インポート、シークバーマーカー）。ブックマーク永続化。
  - 受け入れ: 右にタグ+設定+音楽情報、左にブックマーク一覧、命名/ジャンプ/インポート動作。

  **✅ Inc 5 実装済み（2026-07-02）**:
  - **音楽情報プローブ**: `src/audio_decode.rs::probe_audio_file` を新設。デコード
    (`decode_audio_file_to_stereo_f32`) は 48kHz stereo に正規化してしまい `TimelineAnalysis.stream`
    がソース値を持たないため、別途 avformat の軽量ヘッダ読みで container / codec / 実 sample rate /
    channels / bitrate / duration / 埋め込みメタ (title/artist/album/... を curated 順) を取る
    (`AudioProbe`)。解析ワーカー (`run_music_analysis`) が decode より先に `MusicAnalysisMsg::Probe`
    で追送し、`App.music_probe` に保持 (ファイル変更 / `clear_music_view_state` で破棄)。
  - **右パネル** (`src/ui_music_panels.rs::draw_fs_music_right_panel`): 音楽情報セクション + ★
    レーティング (`get_rating`/`set_rating`、音声は `is_rating_leaf`。同じ★再クリックで解除) +
    タグセクション。タグは**画像メタデータパネルと同一 UI を再利用**するため
    `ui_metadata_panel.rs` に `App::draw_music_tag_section` を追加し、`draw_tag_panel` /
    `draw_fullscreen_tag_picker_panel` / `collect_fullscreen_tag_panel_rows` /
    `fullscreen_tag_picker_*` state をそのまま共有 (IME 扱いも画像と同一)。トグルは画像メタパネルと
    同じ `show_metadata_panel`（上バーの "i" ボタン / 右端ホバー）。
  - **左パネル** (`draw_fs_music_bookmarks_panel`): 動画の `VideoBookmarkDb` を path キーで共有
    (D5.1、別テーブルを作らない)。一覧 (時刻クリックでジャンプ) / ＋現在位置 / インライン改名
    (lost_focus で確定、IME 安全) / 削除 / インポート (貼り付け欄 + `parse_chapter_text` プレビュー +
    一括 add) / エクスポート (`format_chapter_lines` + 秒単位トグル)。上バー左のリボンボタンで開閉。
  - **シークバーマーカー**: 現在ファイルのブックマークを黄色縦線で表示 (左パネルが閉じていても
    `ensure_music_bookmarks_loaded` で常時ロード)。
  - **B キー**: `handle_video_input` は `GridItem::Video` 限定なので、音声は `handle_fs_key_input` に
    `KeyAction::VideoBookmark`（既定 `B`）分岐を追加。TextEdit フォーカス中 (`wants_keyboard_input`) /
    IME 中 / コンテキストメニュー中は無効化。
  - **パネルレイアウト**: 上情報バーの下〜再生コントロールの上の帯にパネルを描き、中央の
    タイムライン/スペクトラムはパネル幅ぶん横に縮める (クリック競合回避)。上バー・下シークバーは全幅維持。
  - build 緑 + bin test 3126 緑 (ui_music_panels helper 4 本) + fmt clean + glyph lint clean。
  - **Codex レビュー完了 (5 ラウンド、P1 ゼロ)**: 反映した指摘 —
    (P2) 音声★を一等市民化 (`RatingItemKind::Audio`=db 9 / `rating_meta_for_idx` /
    `item_from_kind` / `item_from_plain_path` 拡張子 / `source_path_for_item` /
    `rating_source_path` = レーティング一覧表示 + undo capture)。
    (P2) 音声フルスクリーンで画像系ショートカット (分析/消しゴム/隠蔽/テキスト/回転/見開き 1-7,0/
    補正スロット Ctrl+1..0/clear/比較/AI/デノイズ/ポストフィルタ/pin/capture/book/export/
    slideshow/space/bg/spread-shift Ctrl+←→) を `!current_item_is_audio` で consume 抑止
    (状態が次画像へ漏れる + ブックマーク改名/インポート/タグ TextEdit への文字入力奪取を防止)。
    `I` (音楽情報パネル) と `B` (ブックマーク) は音声でも有効に残す。
    (P3) probe 失敗時に右パネルが「取得しています…」で固着しない (worker 終了後は「取得できません
    でした」)。(P3) インポートは成功時のみ欄をクリア/クローズ、DB 失敗ではテキストを残しエラー通知。
  - **⚠️ 実機未検証**: 実ファイル再生中のタグ編集 / ★ / ブックマーク追加・ジャンプ・改名・
    インポート/エクスポート / 音楽情報表示はユーザーの GUI 目視待ち（FFmpeg DLL + 実ファイル要）。
  - **未リリース = マイグレーション不要**（新機能。動画ブックマーク DB へ path キーで相乗り）。
  - **据え置き**: 「動画→音声モード」の右左パネル (Inc 7 で `VideoAudioOnly` を通す)。

- **Inc 6: VST3 共有**（2 部構成）
  - **① チェーン通過（✅ 完了、commit b32e6805）**: `build_audio_player_for_open` に
    `dsp_bridge` を渡す（動画 call site と同型）。既存 audio pump が normalize→VST3→limiter を
    音声にも適用。有効化/チェーンはプロセス共有 `DspBridge` singleton。音楽ビューに VST UI 無し
    ＝HWND 配線ゼロ。build/fmt/glyph/bin test 3134 緑。
    - 受け入れ: VST3 有効＋プラグインロードで音声がチェーンを通る（実機: EQ 等が音声に効く）。
  - **② VST GUI/設定パネルの音声対応（B-prime、native シェル、§5.9）**: VST ボタンで走行中の
    音声プレイヤーに native presenter を attach（黒画面＋動画同一 HUD/VST パネル/プラグイン GUI、
    音楽グラフ非表示）。detach で音楽ビューへ復帰。**音声無中断が必須要件**なので同一プレイヤー
    /pump/CPAL を生かし NativeVideoOutput だけ生成・破棄。段階 ②-1〜②-4（§5.9）。
    - 受け入れ: VST ボタンで native シェルへ切替（音途切れなし）/ プラグイン GUI が動画と同一
      レイアウト / VST モード離脱で音楽ビュー復帰（解析・ブックマーク・normalize 維持）。
    - 着手前に Codex 設計相談済み（案A 却下・B-prime 採用、2026-07-03）。

- **Inc 7: 動画→音声モード（映像カット + 引き継ぎ）— 最難関、単独隔離**
  - 着手前に §5.7 の 2 案を **Codex に設計相談**。native presenter video surface の停止/隠蔽 +
    egui 音楽ビュー共存 or 切替。`MediaVisualMode::Music` / `MusicModeSource::VideoAudioOnly`。
  - 受け入れ: 動画再生中に音声モード切替で映像カット + 音楽ビュー、位置/音量/VST 継続、復帰可。

- **Inc 8: 仕上げ・回帰（docs / manual / product page）**
  - `spec.md` / マニュアル新ページ / `index.html` / `video-architecture.md` 追記（音楽ビュー節）/
    `async-architecture.md`（解析・raster・spectrum ワーカー追加）/ keymap（音楽モードのキー）/
    グリフ lint / snapshot 判断。
  - 受け入れ: docs 同期、回帰緑。UI 応答性/IME/律速は Inc 2/3/4 で都度担保（Inc 8 に溜めない）。

---

## 9. 各インクリメントの作業ループ

1. 該当 Inc の受け入れ基準を確認（必要なら本書を更新）。
2. 実装（`music-core` は再利用 + 加法ヘルパーのみ。mIV 側 UI/配線）。
3. `cargo build --bin mimageviewer-core` / `cargo test` / `cargo fmt`。
4. **ユーザーが実機で目視確認**（ラボと同じ見え/音か）。
5. **Codex レビュー**（read-only、同一 Inc は `codex exec resume --last`）。P1/P2 対応。
   基準コミットは「前回 Codex レビュー地点より後」（CLAUDE.md「Codex CLI レビュー」節）。
6. コミット（pathspec、`Codex P<N> 対応` 記載）。§7 を消し込み。

---

## 10. mIV 制約の遵守チェックリスト

- **UI スレッド同期 I/O 禁止**（`docs/ui-responsiveness.md` §4）: 解析デコード・DB open・row raster・
  PCM 読み込みは worker 化 + cancel + 1 frame 予算 + perf 計装。**Inc 2/3/4 で都度担保**。
- **read_dir は `entry.file_type()`**（音声拡張子判定でも per-entry `is_file` を呼ばない）。
- **並行処理**: `try_lock + sleep` 禁止（`Mutex + Condvar` or mpsc）。新ワーカーは async-architecture テンプレ。
- **IME**: パネル内 TextEdit（ブックマーク改名等）の Enter/Escape は `dialog_enter_pressed` /
  `dialog_escape_pressed` 経由。新ビューポート入口で `update_ime_state`。
- **ダイアログ**: `default_pos`（`anchor` 禁止）、`.open(&mut open)`。
- **Unicode グリフ**（`scripts/check_ui_glyphs.py`）: 固定 UI 文言・音楽アイコンに環境依存グリフ禁止。
- **スナップショットテスト**（`docs/ui-snapshot-policy.md`）: 純描画関数化できた部分は対象化を検討。
- **永続キー**: 実ファイル path ベース（ZIP/PDF 内音声は初期スコープ外）。
- **未リリース機能**: 新規＝マイグレーション不要。コミットにその旨記載。
- **外部ツール名の非言及**（CLAUDE.md）: チャプター/メタは「FFmpeg avformat の標準メタデータ」と書く。

---

## 11. 未確定の実装詳細（該当 Inc で確定）

- ~~**解析デコード経路**（Inc 2）~~: **確定**。軽量 avformat/avcodec decode を新設
  （`src/audio_decode.rs`）。全尺 decode のメモリと部分解析ストリーミングの両立は Inc 5c-C
  （2026-07-03）で決着: **1 回のストリーミングデコード**が最終 PCM を蓄積しつつ、幾何級数
  マイルストーンで蓄積プレフィックスを都度解析して先出しする（二重デコードなし。partial の
  再解析総コストは全長 50% 抑制 + 倍々で約 2x 以内）。
- **`SUPPORTED_AUDIO_EXTENSIONS` の確定**（Inc 1）: FFmpeg LGPL build が確実に開ける範囲。
- **右パネルのタグ/設定経路**（Inc 5 / §11）: 動画アイテムがタグ chips / ★ / 設定をどこで描いているか
  （`ui_metadata_panel.rs` は画像のみなので別経路の可能性）。実装時に確認して音声もミラー。
- ~~ブックマークのインポートフォーマット~~: **確定** — 動画機構（`video_bookmarks_parser.rs` /
  `video_bookmarks.rs`）をそのまま再利用（D5.1）。新規フォーマット判断は不要。
- **動画→音声モードの presenter 戦略**（Inc 7 / §5.7）: native presenter 残置 overlay 案 vs 切替案。
  着手前に Codex 設計相談。
- ~~**playback ring buffer tap の口**（Inc 4）~~: **確定（2026-07-02、案A・ユーザー承認）**。
  調査の結果、スペクトラムは再生位置周辺 **±1 秒（2 秒幅・約 96k サンプル）** の PCM 窓を必要とする
  （多解像度 FFT の最大窓 32768）。一方 `src/video/audio.rs` の `AudioBuffer.processed` は約 100ms 分
  しか保持しないため **cpal ring buffer tap は窓幅が全く足りず不成立**。ラボ実装も実は cpal ring
  buffer を tap しておらず、**ストリーミング展開した全 PCM を playhead 周辺でスライス**していた
  （`spectrum_request_from_samples`）。よって本体でも **解析ワーカーが全尺デコードした 48kHz stereo PCM を
  `Arc<MusicPcm>` で保持し、playhead ±1s をスライスして `SpectrumAnalyzer` に渡す**（`audio.rs` の
  hot path は無改変 = 動画リグレッションリスクゼロ）。トレードオフ = 開いている 1 曲分の PCM が
  常駐（約 12MB/分）。**当初は
  `MUSIC_SPECTRUM_MAX_PCM_SAMPLES` = 30 分の常駐上限を設け、超過ファイルは spectrum を無効化して
  いたが撤廃した（2026-07-03）**: timeline はそもそも上限なしで全尺デコードしており（この関数の
  支配的コスト）、spectrum 用 PCM はその Vec を `move` で渡すだけで追加のピーク確保が無い。上限が
  あると「timeline は解析できるのに 30 分超で spectrum だけ黒枠」という不整合（実機 FB で NG）を
  生むため、timeline と同じく全尺 PCM を長さに依らず渡す（ラボと同挙動）。巨大ファイルでデコード
  自体が確保失敗した場合は `decode_audio_file_to_stereo_f32` の `try_reserve` が Err を返し
  timeline/spectrum とも出ない（決定的な失敗）。spectrum ワーカーは playhead ±1s 窓をスライスする
  だけ（O(窓)）で常駐 PCM 全体を毎フレーム走査しない。cache hit 時は timeline は即表示のまま、
  spectrum 用 PCM だけ背景デコードで後追い（mIV は既に timeline が全尺デコード待ちのため挙動は一貫）。実装 = `src/ui_music_spectrum.rs`（`MusicSpectrumState` / `MusicPcm` / 常駐ワーカー）+
  `run_music_analysis` の PCM 追送（`MusicAnalysisMsg::{Timeline,Pcm}`）。
  - **progressive 化（2026-07-07、下段グラフ出現遅延の解消）**: 上記は「全尺デコード完了後に PCM を
    1 回 `move` で渡す」方式だったため、74 分級（~1.7GB）では下段スペクトラムが数十秒出ない（timeline は
    progressive 先出しで早いのに下段だけ全尺完了待ちの不整合、実機 FB で NG）。対策として `MusicPcm` を
    **追記式共有バッファ**（`RwLock<Vec<f32>>` + `complete: AtomicBool`）に変更し、`Pcm` メッセージを
    **デコード開始前**に送る。デコードは `src/audio_decode.rs` の新 API `decode_audio_file_progressive`
    （差分 `on_delta` を渡す・PCM を関数内に保持しない = 二重常駐なし）で回し、`run_music_analysis` が
    差分を `append`（write）。spectrum worker は `copy_window` で再生位置 ±1s 窓だけを read でコピー
    （~1MB 未満、sub-ms）。**`RwLock` にした理由（実機 FB 2026-07-07）**: 当初 `Mutex` で試したところ、
    partial/最終確定解析（`with_prefix` が `analyze_stereo_timeline` を回す間ロック保持）が spectrum の
    `copy_window` をブロックし、**分割ロード中に spectrum がときどき固まった**。partial/spectrum は共に
    read なので `RwLock` にすると長い解析 read と spectrum read が並行し、固まらない（append=write だけが
    短時間排他、かつ解析と同じデコードスレッド上で逐次なので競合しない）。**メモリは 1× のまま**（従来も全尺 PCM 常駐で、clone は増やしていない。むしろ probe
    duration からの容量先取りで追記中の realloc memcpy を消した）。timeline の partial / 最終確定も同じ
    共有バッファのプレフィックス（`with_prefix`）から作る。`decode_audio_file_to_stereo_f32_streaming`
    と共通のセットアップ（`open_audio_decode`）・partial スケジュール（`PartialEmitSchedule`）は抽出して
    共有。下段プロットに「解析中…」ローディング表示を追加（`MusicSpectrumState.source_complete`）。
    メモリ削減（ダウンサンプル別 PCM 等）は spectrum が 18kHz まで見るため 48kHz を落とせず、instant-seek
    のため全尺常駐が必要なので**据え置き**（1× のまま。長尺の 1.7GB 常駐は instant-seek + フル帯域の対価）。
    共有バッファの容量先取り（`with_capacity`）と追記（`append`）は旧 `append_resampled` と同じく
    **`try_reserve`** を使い、長尺 OOM を abort させず `Err`（→ timeline は破壊せず spectrum を諦める）で
    返す（Codex P1）。再生位置がデコード先端を窓半径超で追い越した場合（seek forward で未デコード領域）は
    `copy_window` が stale 末尾窓を返さず `None`（=「解析中」維持、デコード完了後は従来クランプ、Codex P2）。
    `PartialEmitSchedule` の throttle 起点は `record_emitted`（on_partial 完了後）で進め、重い partial 解析
    でも旧スケジュールを保つ（Codex P2）。
- **音量 normalize と音楽ビューの関係**（Inc 3/6）: 動画と同じ normalize スキャンを音声にも適用するか。

---

## 12. 参照ドキュメント

### ラボ側（機能の正本）
- `C:\home\mimageviewer-music-lab\docs\archive/video/music-lab-plan.md`（データ契約・非同期境界・解析エンジン方針）
- `music-lab-validation-checklist.md`（ラボ実機検証）
- `crates/music-core/src/lib.rs`（公開契約）

### mIV 本体側（統合先の作法）
- `docs/architecture-overview.md` / `docs/async-architecture.md`（ワーカーテンプレ）/
  `docs/ui-responsiveness.md`（§4 チェックリスト）
- `docs/video-architecture.md`（動画エンジン・native presenter）/ `docs/vst3-integration.md`
- 再生: `src/video/mod.rs`(`VideoPlayer::open`) / `src/video/audio.rs`(`start_audio_output` / audio pump) /
  `src/video/dsp/bridge.rs`(`DspBridge`) / `src/video/engine/actor.rs`(`EngineActor.has_audio`)
- HUD/上バー: `src/video/native_presenter/overlay_draw.rs`(`draw_native_top_bar` / `ToggleVst3Gui`)
- グリッド/検出: `src/grid_item.rs` / `src/folder_tree.rs` / `src/search_walker.rs` / `src/app.rs`
- パネル: `src/ui_metadata_panel.rs`(右) / `src/ui_adjustment_panel.rs`(左タブ) / `src/ui_fullscreen.rs`(`fs_video_player`)
- 前例（編集モード + 永続化の近い形）: `docs/comic-integration-plan.md`（本書の運用の親）

### 複数トラックのHUDボタン保持（利用者決定 2026-10-09）

§1.357の音声トラック8番目省略は、選び直しの到達性を保つため撤回した。
再生 / 一時停止、↑↓、時間、ミュートに続き、複数トラックの「音声 N」を優先する。
既存の単一配置ownerからTrackを省略順から外し、極小幅でも残す基本操作の幅計算へ含める。
通常 / ParkedLive / 測定は同じ配置を使い、既存の入力遮断とnavigation ownerを保持する。
トラック選択は測定中の既存modalを解除してから行う。別の操作入口は増やさない。

以前の修正記録にある「300ptでTrackを省略してpopup終了」は、この決定で更新した。
メニューを開いた950→700→950→300→950ptでも同じopen ownerを維持する。
追加回帰は実音楽rowに3トラックを与え、300 / 360 / 543 / 820ptのmouse / touchから一覧を開き、
3番目の選択intentが一度だけ返ることを確認する。1〜2000ptの保持、省略順、既存の通常 / 測定
非交差・同一配置・実時間・音量drag終端回帰も維持する。3トラックの実row snapshotを543 / 360ptで
追加する。native動画の同じ不具合のv4.4.0照合・固定省略順は
[動画HUD追補](video-architecture.md#複数トラックと狭いnative動画hud2026-10-09)を参照。


## シークストリップ・音楽の波形の表示範囲 (§1.1297)

音楽と動画の音声モードの行長は App から Settings へ移した。`Settings::music_timeline_row_secs()` が唯一の読み口で、不正値は保存値を残して 30 秒として使う。ホイールと新しい 2 操作は `step_music_timeline_row_secs` を共有する (K1)。上部バーは従来どおり setter に直接渡し、知らせを出さない。setter は変更時だけ再アンカーして 1 回保存する。別の保存待ちは設けない (K5)。印も波形もこの getter の値を受け取る。入力条件は [キー仕様](keymap-spec.md#シークストリップ音楽の波形の表示範囲-11297) を参照。
