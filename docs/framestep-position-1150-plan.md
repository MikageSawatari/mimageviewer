# §1.1150 フレーム送りの後の現在位置 (position) のずれ — 設計 (r3)

v6.4、ブランチ `claude/framestep-pos-1150-c84e73` (base master b10988049)。
関連: §1.1146 (ブックマーク・ピンだけを `VideoPlayer::current_marker_secs` に替えた、
[video-architecture.md](video-architecture.md) の「現在フレームのマーカーと厳密サムネイル (§1.1146)」)。
観測: 報告者 (5ch >>196) の症状は §1.1146。本件はその調べ (コードの読み) で見つかったもので、実機の観測はない。

## 1. 原因 (コードの読み)

フレーム送り (`VideoPlayer::step_frame`) は次の順で進む。

1. `seek_paused_frame_step_internal`: `AvClock::request_frame_step_seek(seek_start, base, dir)` で seek override を
   **base (送る前に表示していたフレームの PTS)** に固定し、`set_paused_position(base)`、engine に `handle_seek_request(base)`。
2. demux スレッド: seek 後、音声の採用開始位置 `audio_adoption_start_secs` を **base** にする
   (`decoder.rs` の `SeekRequestKind::FrameStep { base_secs, .. } => base_secs`)。
   `notify_seek_completed(base)`、engine へ `SeekCompleted { actual_pts: base }`、音声 Flush の `seek_target_secs = base`。
3. presenter (native は `publish_native_frame_readiness`、egui の CPU/GPU 経路は `VideoPlayer::tick`): 選んだ新しいフレーム
   P を公開し、`last_displayed_pts = P`、engine へ `FirstFrameReady { pts: P }`、`clock.set_paused_position(P)` と override 解除。
4. 音声 pump: `BufferReady { pts: max(audible, seek_target) }` = **base 以上** (通常は base、PDC などで base より後に見える分だけ大きい)。
5. engine (`EngineActor::try_transition_from_buffering`、UI スレッドの `drain_engine_events` で処理):
   readiness が揃うと、`autoplay = false` なので `transition_to_paused(anchor.pts_secs)`。
   **音声があると anchor は音声の BufferReady の pts (base 以上、通常は base)、音声が無いと FirstFrameReady の pts (= P)**。
   `transition_to_paused` は `AvClock::engine_freeze_at` で、3 で presenter が置いた P を音声の位置 (通常は base) に戻す。

readiness には FirstFrameReady が要るので、5 は必ず 3 の後に来る。したがって **音声付きの動画では、フレーム送りが
落ち着いた後の `position()` (= `AvClock::now_secs()`) は送る前のフレームの PTS (音声の採用位置) に戻る** (「ことがある」ではなく、
音声の readiness が揃う通常の経路で毎回)。音声なしは P になる。
既存のテスト `current_marker_after_frame_step_readiness_with_and_without_audio` (src/video/mod.rs) は
`user_seek_base_secs() == if has_audio { 10.0 } else { 10.04 }` として、この状態をそのまま固定している。

通常の停止中 seek (Precise) は、音声の採用開始 = target、表示 = target 以上の最初のフレームで、
「時刻 t が表すフレーム = t 以上の最初のフレーム」(厳密サムネイル・decode と同じ規則) で表示と一致する。
フレーム送りだけが、時計 base がこの規則で**送る前のフレーム**を指し、表示と 1 フレーム食い違う。

つまり原因は「音声付きの readiness では音声の anchor が表示 PTS より優先される」こと。

副次の窓 (どちらも最後は 5 で上書きされる):
- 2 の `SeekCompleted` を engine が 3 より後に処理すると (FirstFrameReady の送信が後送りになった場合など)、
  `transition_to_buffering(base)` が base へ戻す。
- 送りの開始では、要求を decoder へ公開した後に `set_paused_position(base)` と engine の `transition_to_seeking(base)` が走る。
  presenter の公開がそれより先に終わると、開始処理自身が P を base に戻す (Astra r2 P2-3)。
- 2 の `notify_seek_completed(base)` も anchor を base に書く (demux の実送信の前なので通常は公開より先)。

同じ所の既存の問題 (Astra r1 の指摘、コードの読み):
- **逆送りで override が外れない。** presenter が override を外すには `pts_clears_seek_override` (選んだフレームが
  override の値 = base から 0.75 秒以内) が要る (native `publish_native_frame_readiness`、egui の `tick` の CPU/GPU 経路)。
  逆送りの decoder は base より前の実際の直前フレームを選び、その差に上限が無い。1 フレームが 0.75 秒を超える動画
  (低 fps・VFR・静止画の長い区間) では override が残り、`now_secs()` は base のまま、decoder は解除待ちで後続フレームを捨て続ける。
  音声の有無によらない。
- **DSP の取得待ちが残る。** `step_frame` は保留中の seek を消すが、DSP 取得待ち (`dsp_handoff`) は消さない
  (`seek_paused` は `cancel_dsp_acquisition` を呼ぶ)。取得待ちの `Exact` 位置が残ると `user_seek_base_secs()` はそれを優先し、
  取得の完了で古い位置への seek と再生が走り得る。

native と egui で、公開の順序が違う: native は `last_displayed_pts` の書き込み → FirstFrameReady の送信 →
`set_paused_position` と override 解除。egui (`tick`) は `set_paused_position` と override 解除 → FirstFrameReady → `last_displayed_pts`。

## 2. `position()` などを「今見えているフレームの時刻」として使う場所と判定

判定は「音声付きでフレーム送りが落ち着いた後 (上の 5 の後) に、送る前のフレームの時刻を使うか」。
`user_seek_base_secs()` は保留中・DSP 待ち・発行済み seek が無ければ `position()` を返す。
`step_frame` は保留中の seek を消し、frame step の seek は `last_issued` を記録しないので、落ち着いた後は `position()` と同じ値になる。

| 場所 | 使う値 | 判定 | 本設計後 |
| --- | --- | --- | --- |
| native HUD の時刻・シークバーのつまみ・「再生中」のマーカー (presenter スレッドの `source.clock.now_secs()` → `update_video_state`、overlay_draw.rs `entry.pts_secs <= position_secs`) | 時計 | ずれる (時刻は秒に丸めるので見えるのは秒の境目だけ、つまみ・再生中マーカーは 1 フレーム分) | 直る |
| ジャンプパネル「現在位置をピン留め」(`SetPinCurrent { clicked_secs }` = HUD の position) | §1.1146 で frame step 中は表示 PTS | 直っている | 変わらない (時計と一致するようになる) |
| 相対シーク ←→ 等 (`VideoPlayer::seek_relative` の `cur = user_seek_base_secs()`、全画面・native・ゲームパッド・音楽の `music_seek_relative`) | 時計 | ずれる (基準が 1 フレーム前) | 直る |
| A-B リピートの A/B (`app/ab_repeat.rs` `advance_ab_repeat`) | `user_seek_base_secs` | ずれる | 直る |
| 前後のマーカーへ移動 (`jump_native_video_marker`、`ui_fullscreen.rs` handle_video_input、ゲームパッドのマーカー選択、`music_marker_jump`) | `user_seek_base_secs` | ずれる (境目のマーカーで選ぶ対象が変わり得る) | 直る |
| ループ設定の適用 (`apply_loop_mode_to_player`、`apply_music_loop_mode`) | `user_seek_base_secs` | ずれる (区間の判定) | 直る |
| シークストリップの開始位置 (`ensure_video_seek_strip_session`)。自動追従 (`follow_video_seek_strip_playhead`) は停止中は動かない (`seek_strip.rs`) | `user_seek_base_secs` | 開始位置がずれる | 直る |
| タイル表示の選択位置 (`ui_video_tile.rs` `build_video_tile_state_for`) | `user_seek_base_secs` | ずれる | 直る |
| ブックマーク B・P のピン・右クリックのピン・ゲームパッド/リング | §1.1146 の `current_marker_secs` | 直っている | 変わらない |
| 音楽ビューのブックマーク (`add_music_bookmark_at_current` = `user_seek_base_secs`)・ピン (P = `position()`)・音楽 HUD (`draw_fs_music_view`)・音楽パネル (`ui_music_panels.rs`)・EffeTune の歌詞位置 (`effetune/now_playing/position.rs`) | 時計 | 音楽ビューの readiness は映像を要求しない (`ReadinessRequirements::for_media`) ので、音楽ビューで送った場合は本設計の対象外 (今のまま)。動画で送ってから音楽ビューへ替えた場合は、送った時点の時計が残る | 動画で送った分は直る |
| 操作スクリプトの状態 (`operation_script_runtime.rs` `snapshot.video.position_sec = position()`)。MCP は操作スクリプト経由で読む (`get_view_state` 自体は再生時刻を持たない) | 時計 | ずれる | 直る |
| スクリーンショット・外部ツール・`resume_position_for_save(false)` | `last_displayed_pts` | 元から表示 PTS | 変わらない |
| `resume_position_for_save(true)` (映像を出さない音声モード) | 時計 | 音声モードでは送りの入口が無い | — |
| 設定変更の seek 基準 (`configuration_seek_base_secs`) | frame step 中は表示 PTS | 元から表示 PTS | 変わらない |
| 音声モードから戻るときの位置 (`exit_video_audio_mode_fallback`)・音楽ビューの窓情報 (`viewer_context_bundle_music_window_info`・`update_parked_live_audio_music_view_state`) | 時計 | ずれる | 直る |
| source swap (`start_native_video_source_swap`・`poll_native_video_source_swap_pending…` の `position()` は新しい player の診断ログ)・ブックマークで開く (`poll_bookmark_media_open_at` の target は保存済みの `pending.pts_secs`) | — | 対象外 | — |
| 再生の再開 (`EngineActor::handle_play` は engine の anchor から再開) | engine の anchor | 送る前のフレーム (= 音声の採用位置) から再開 | 変えない (§3 の 3、§4) |
| perf のログ (`apply_normalize_gain_with_perf` 等) | 時計 | 診断値のみ | — |
| mIV Remote | Remote は配信用の別の `VideoPlayer` を持ち (`remote_ipc/ui.rs`)、PC 側のフレーム送りの状態を読まない。Remote 側にフレーム送りの入口は無い (実装担当が確かめる) | 対象外 | — |

ずれる側の消費者は全部「時計 (`AvClock`) が表示中のフレームと一致していない」ことだけが原因で、個別のずれ方は無い。

## 3. 方針: 「表示中の時刻」の持ち主を時計 1 つにする

### 検討した形

- **A (採る): フレーム送りの間、時計の停止位置の持ち主を presenter の公開にし、engine はそれを上書きしない。**
  engine の readiness が揃ったときの停止位置を、フレーム送りの世代に限り **FirstFrameReady の pts (表示したフレーム)** にする。
  時計が表示中のフレームを指すので、`position()` / `user_seek_base_secs()` を読む消費者は全部そのままで直る。
  変更は engine の送りの状態 1 つと、送りの完了の条件 (presenter の 3 経路で共有する 1 関数) で、消費者の数に依存しない。
  再生の再開位置は音声の採用位置のまま (停止位置と再開位置を分ける、下の 3)。
- B (採らない): 消費者ごとに `current_marker_secs` 相当へ置き換える。上の表の 15 か所前後に分岐が散り、新しい消費者が
  増えるたびに同じ漏れが出る。HUD は presenter スレッドで時計を直接読むので別の配線も要る。
- C (採らない): `VideoPlayer::position()` 自体を「frame step 中は `last_displayed_pts`」にする。読み手の側だけ直すので、
  presenter スレッドの HUD (`clock.now_secs()` を直接読む)・engine の再開位置・`AvClock` を読むほかの経路と食い違う。
  「時刻の綴りが 2 つ」になる。
- D (採らない): 音声の採用開始位置を選んだフレームに合わせる。demux は seek の時点では選ぶフレームを知らず、
  音声 trim・PDC・EOF の経路に波及する。再生の開始時に P へ seek し直す形は、再生の開始が seek の分だけ遅くなる
  (リリース済みの操作が遅くなる) ので採らない。

### A の具体 (r3: Astra 設計レビュー r1・r2 の REVISE を受けて改訂)

規則 (3 つ):
- **停止位置の持ち主は「その送りの世代で選んだフレームの公開」1 つ。** 送りの世代の `AvClock` の位置は、
  (a) 要求を decoder へ公開する**前**に base で凍結、(b) 選んだフレームの公開で P、(c) engine の readiness の停止で P、
  の 3 回だけ書く。要求の公開の後に base を書く経路を作らない。
- **再開位置は音声の採用位置のまま** (今と同じ)。停止位置 P と再開位置を、engine の型付きの状態で分けて持つ。
- **停止中のループの追跡は再開位置を基準にする** (再生が実際に始まる位置と境界の判定をそろえる)。

1. **送りの種別を世代に結び付ける (Astra r2 P1-2)。** `AvClock::request_frame_step_seek` は、送りの世代の serial を
   `frame_step_serial` (AtomicU64) に記録する。「今の override が送りのものか」は
   `frame_step_serial == current_seek_serial()` で判定する (`AvClock::is_frame_step_seek(serial)`)。
   マーカー用の `VideoPlayer::frame_step_active` (Play で外れる) とは寿命を分ける。新しい seek で serial が進めば自動的に外れる。
2. **開始の順序 (Astra r2 P2-3)。** `request_frame_step_seek` は `request_seek_with_before_publish` と同じ形で、
   要求を `seek_request` に公開する前に `engine_freeze_at(base)` 相当 (停止位置 base・playing=false) を済ませる。
   `seek_paused_frame_step_internal` の公開後の `set_paused_position(base)` は外す。engine は新しい
   `handle_frame_step_seek_request(base)` で Seeking に入るが、送りの世代では `AvClock` を凍結し直さない
   (engine の内部時計と状態だけ更新)。音声バッファのクリアは時計の位置を書かないので今の位置のまま。
3. **engine の型付きの状態 1 つ。** `EngineActor` に

   ```rust
   enum FrameStepPhase {
       None,
       Awaiting { epoch: u64 },
       Paused { epoch: u64, resume_pts: f64 },
   }
   ```

   - `handle_frame_step_seek_request` で `Awaiting { epoch }`。通常の `handle_seek_request` (EOF の周回・loop を含む)、
     `transition_to_playing` / `_loading` / `_eof`、`Failed` で `None`。
   - `Awaiting` の世代では `SeekCompleted` の `transition_to_buffering` で `AvClock` を凍結しない (engine の内部時計と状態だけ)。
   - readiness (`try_transition_from_buffering`): `Awaiting { epoch }` で `epoch == latch.epoch`、`autoplay = false`、
     `requirements.first_frame`、`latch.first_frame_pts == Some(p)` のとき、`transition_to_paused(p)` (内部時計と `AvClock`)、
     `Paused { epoch, resume_pts: 今の anchor の選び方の pts (音声ありは BufferReady の pts、無しは p) }`。
     それ以外 (autoplay・音楽ビュー・音声のみ・p なし) は今の処理のまま `None`。
   - `handle_play` で `EngineState::Paused` かつ `FrameStepPhase::Paused` なら anchor の pts を `resume_pts` にし `None`。
     理由 (Astra r1 P1-1): 本番の音声は `fill_output` から `AvClock::set_audio_pts` で時計を進め、単調で進みに上限 (等速で wall の 1.02 倍) がある。
     P から再開すると逆送りで音声が先行し、約 2 秒の音ずれが残る。
   - `VideoPlayer` に `loop_tracking_position_secs()` を置く: engine が `FrameStepPhase::Paused` なら `resume_pts`、それ以外は `position_secs()`。
4. **demux。** `SeekRequestKind::FrameStep` では `notify_seek_completed(base)` の代わりに既存の `reset_audio_bookkeeping_only()` (会計の reset だけ)。
   (r2 の §1 の記述「packet を decoder へ送った後」は誤り。実送信は notify の後。順序の問題ではなく、規則の (a)〜(c) 以外の書き込みをなくすため。)
5. **完了は時計の 1 操作 (Astra r1 P1-2、r2 P1-2・P2-4)。** `AvClock::complete_frame_step_publication(serial, pts) -> bool` を置く。
   `begin_seek_audio_eos` と同じロック (`video_eos`) の下で、`serial == current_seek_serial()`・`is_frame_step_seek(serial)`・
   `is_seeking()` を確かめ、満たせば `playing == false` のときだけ停止位置を `pts` にし、override を解除して true。
   `playing == true` (送りの途中で Play が通り engine が既に Playing、例: 音楽ビュー) のときは位置を書かず override だけ解除する
   (再生の anchor を Frozen に戻さない)。満たさなければ何もせず false。
   presenter の 3 経路 (native `publish_native_frame_readiness`、egui `tick` の CPU・GPU) は、フレームの serial が
   送りの世代なら (`is_frame_step_seek(serial)` が true か、今の serial が送りの世代でそれより古い serial のフレーム)
   この操作だけを使い、通常の seek 用の分岐 (0.75 秒の許容・fallback anchor・音声待ち) に流さない。送りでない世代は今のまま。
   これで「送りの世代の完了」は `frame_step_active` (Play で外れる) にも 0.75 秒の許容にも依存しない。
   native の公開は、時計の完了を FirstFrameReady の送信より前にする (egui と同じ順)。
   送りの途中で Play → 表示前に Pause のような組み合わせでも、override は公開で必ず外れる。
6. **出力の中止 (Astra r2 P3)。** `abort_frame_step_output` は表示していない選択 PTS を時計に書かない (`set_paused_position` を外す)。
   時計は (a) の base (まだ表示中のフレーム) に残る。中止後の engine の readiness が揃わない件は既存の動きのまま (まれな失敗の割り切り)。
7. **DSP の取得待ち (Astra r1 P2-5)。** `step_frame` は送りを受け付けると決まった時点 (境界・表示待ちの早期 return の後) で
   `cancel_dsp_acquisition()` を呼ぶ (`seek_paused` と同じ)。
   送りの後の Play で DSP の取得が要る場合は、今のとおり `CurrentAfterMetadata` を `position()` (= P) で解決して seek し直す。
   音声も P から準備し直すので、この経路の再開位置は P になり、`FrameStepPhase` は通常の seek で `None` になる (Astra r2 P2-5)。
8. **ループの追跡 (Astra r2 P1-1)。** 停止中に `last_loop_pos` へ入れる位置を、native (`tick_native_video_loop_boundary`) と
   音楽 (`app.rs` の音楽のループ境界 tick) の両方で `loop_tracking_position_secs()` にする。再生中は今のまま `position_secs()`。
   こうすると送った後の再生でも、境界の判定は今と同じ (再生が始まる音声の位置から) で、tick の間隔に依存しない。
   区間を選ぶ操作 (A-B の A/B を付ける・マーカー移動・ループ設定の適用) は表示中の P を使う。
9. **§1.1146 の `current_marker_secs` と `configuration_seek_base_secs` の frame step の分岐はそのまま残す** (統括・Astra r1・r2 も同意)。
   直した後は落ち着いた状態で `position()` と同じ値を読む。残す理由: (a) 公開の途中と FirstFrameReady の送信が後送りになる窓を、
   厳密サムネイルを引くマーカーでは表示 PTS で閉じておきたい。(b) 送り以外の時間は、マーカーはクリック時刻・未完了の seek の target を、
   設定変更は発行済み seek の扱いを、それぞれ別の規則で持っていて、`position()` に寄せると意味が変わる。
10. 音楽ビュー・明示位置・スクリーンショットの扱いは変えない。

### 採らなかった簡素化
- 停止位置と再開位置を 1 つにする (P から再開): 逆送りで音ずれが残る (上の 3)。音声を P から採用し直すには seek が要り、
  再生の開始が遅くなる (リリース済みの操作が遅くなる)。
- ループの追跡を停止中に更新しない: 停止中に境界の手前へ動かすと即ループする既存の対策 (Codex P2 第 7 ラウンド) を壊す。

## 4. 変わる挙動 (リリース済みの挙動への影響)

- 音声付きでフレーム送りした後の HUD の時刻・つまみ・相対シーク・A-B の A/B・マーカー移動・ループ設定の適用などの基準が、
  表示中のフレームになる。1 フレーム分の訂正。
- 1 フレームが 0.75 秒を超える動画の逆送り、送りの途中で Play した場合に、override が残って「シーク中」のまま止まる状態が無くなる。
- 送った後の再生の開始位置・A-B / チャプター / ブックマークのループ境界の判定は今と同じ (音声の採用位置から)。
  DSP の取得が要る場合だけ、今と同じく位置を解決して seek し直す (その位置が P になる)。
- DSP の取得待ちの間にフレーム送りすると、取得待ちの再生要求は取り消される (`seek_paused` と同じ)。
- 遅くなる・手間が増える・できなくなる操作は無いので、利用者への事前相談は要らないと判断する。

## 5. 非同期・複数ウィンドウ

- 変更は 1 つの `VideoPlayer` の engine・`AvClock`・その player の presenter の公開の条件に閉じる。viewer context・
  detached viewer の述語・viewport の経路・presenter の所有・IPC には触れない。detached の経路でも、公開は source epoch と
  seek serial を照合し、時計の持ち主がその player の公開であることは変わらない。detached の凍結ルールの対象 (症状パッチ) には当たらない。
- 送りの判定は世代 (`seek_serial` と `frame_step_serial`) と `FrameStepPhase` だけ。古い世代のフレーム・イベントは時計を書かない。
- egui の FirstFrameReady の送信失敗を捨てる件は既存の問題で送りに限らず、lane (64 件) が満杯の時だけなので割り切る (§8)。

## 6. テスト (状態遷移)

- `AvClock` (clock.rs): `request_frame_step_seek` が公開前に base で凍結する (要求を取り出した時点で `now_secs() == base`、`!is_playing()`)。
  `complete_frame_step_publication`: 送りの世代・serial 一致・seeking で true、停止位置 P・override 解除。古い serial・送りでない世代・
  seeking でないときは false で時計を変えない。`playing == true` では位置を書かず解除だけ。許容を超える逆送り (base 10.0、P 9.0) でも完了。
- `EngineActor` (actor.rs): 送りの世代で (SeekCompleted → FirstFrameReady → BufferReady)・(FirstFrameReady → SeekCompleted → BufferReady)
  のどちらでも Paused の後の `av_clock.now_secs()` と停止位置が P、`resume_pts` が音声の pts。公開で P を置いた後に SeekCompleted を処理しても P のまま
  (修正前は base)。Play で `resume_pts` から再開し `None`、その後の Pause → Play で持ち越さない。autoplay・音楽ビュー・音声のみは今のまま。
  通常 seek・loop・EOF で `None`。BufferReady が SeekCompleted より先に来る順は今の仕様どおり捨てられる。
- presenter: native の publish と egui の CPU・GPU の `tick` で、送りの世代のフレームは完了の操作だけを通り、通常の分岐
  (fallback anchor・音声待ち) に入らない。送りの途中で Play (`frame_step_active` が外れた状態) でも、音声なしの許容超えの逆送りで
  override が外れ時計が進む (`!is_seeking()`、Playing で時計が進行)。音声ありで Play → 表示前に Pause でも override が外れる。
  native で時計の完了が FirstFrameReady の送信より前。
- `VideoPlayer` (mod.rs): 既存の `current_marker_after_frame_step_readiness_with_and_without_audio` の期待を音声ありでも
  `user_seek_base_secs() == position() == 10.04` に改め、手で override を外している部分を完了の操作に替える (修正前に落ちる)。
  同じ準備で `seek_relative(+5)` の target が 15.04、A-B の A が 10.04、`toggle_play` の再開 anchor が 10.0、逆送り (base 10.0、P 9.96) でも 10.0。
  `loop_tracking_position_secs()` が停止中は `resume_pts`、再生後は `position_secs()`。DSP の取得待ち中の `step_frame` で取得待ちが消え、
  境界の早期 return では消えない。送り後に DSP の取得が要る Play で P へ seek し直す。送りの連打 (前の世代のフレームが後から届く) で最後の世代の P。
  `abort_frame_step_output` の後の時計が base。
- ループ境界 (App の単位、停止中の tick → 実際の Play → 最初の境界 tick を通す): A-B の B の直前から順送りで B をまたいで再生 →
  最初の tick が P を過ぎていても B を越えた時点でループ (今と同じ)。B の直後から逆送りで B の手前へ送って再生 → 今と同じくループしない
  (再生は B の後の音声の位置から)。チャプター・ブックマークのループと音楽側も同じ形で 1 本ずつ。
- HUD は時計を読むだけなので、時計のテストで足りる。

## 7. 文書

- [video-architecture.md](video-architecture.md) の §1.1146 の節に、フレーム送りの停止位置の持ち主 (presenter の公開、
  engine はフレーム送りの世代で FirstFrameReady の pts を採る) を足す。
- [next-release-backlog.md](next-release-backlog.md) §1.1150 の状態。マニュアルの記述は変わらない (操作は同じ)。

## 8. 割り切り

まれな失敗は既定の割り切り。状態の組み合わせを減らす観点: 持ち主を時計 1 つにし、消費者ごとの分岐を足さない。
フレーム送りの状態は engine の `FrameStepPhase` 1 つと時計の `frame_step_serial` (世代の比較) だけ。
