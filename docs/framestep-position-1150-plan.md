# §1.1150 フレーム送りの後の現在位置 (position) のずれ — 設計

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
4. 音声 pump: `BufferReady { pts: max(audible, seek_target) }` = **base**。
5. engine (`EngineActor::try_transition_from_buffering`、UI スレッドの `drain_engine_events` で処理):
   readiness が揃うと、`autoplay = false` なので `transition_to_paused(anchor.pts_secs)`。
   **音声があると anchor は音声の BufferReady の pts (= base)、音声が無いと FirstFrameReady の pts (= P)**。
   `transition_to_paused` は `AvClock::engine_freeze_at(base)` で、3 で presenter が置いた P を base に戻す。

readiness には FirstFrameReady が要るので、5 は必ず 3 の後に来る。したがって **音声付きの動画では、フレーム送りが
落ち着いた後の `position()` (= `AvClock::now_secs()`) は送る前のフレームの PTS のまま残る** (「ことがある」ではなく、
音声の readiness が揃う通常の経路で毎回)。音声なしは P になる。
既存のテスト `current_marker_after_frame_step_readiness_with_and_without_audio` (src/video/mod.rs) は
`user_seek_base_secs() == if has_audio { 10.0 } else { 10.04 }` として、この状態をそのまま固定している。

通常の停止中 seek (Precise) は、音声の採用開始 = target、表示 = target 以上の最初のフレームで、
「時刻 t が表すフレーム = t 以上の最初のフレーム」(厳密サムネイル・decode と同じ規則) で表示と一致する。
フレーム送りだけが、時計 base がこの規則で**送る前のフレーム**を指し、表示と 1 フレーム食い違う。

副次の短い窓 (どちらも最後は 5 で上書きされる):
- 2 の `SeekCompleted` を engine が 3 より後に処理すると、`transition_to_buffering(base)` が一時的に base へ戻す。
- 2 の `notify_seek_completed(base)` が 3 より後に走ると anchor を base に書く (demux は Flush 直後に呼ぶので実際はまず起きない)。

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
| シークストリップの開始位置・追従 (`ensure_video_seek_strip_session`、`follow_video_seek_strip_playhead`) | 時計 | ずれる | 直る |
| タイル表示の選択位置 (`ui_video_tile.rs` `build_video_tile_state_for`) | `user_seek_base_secs` | ずれる | 直る |
| ブックマーク B・P のピン・右クリックのピン・ゲームパッド/リング | §1.1146 の `current_marker_secs` | 直っている | 変わらない |
| 音楽ビューのブックマーク・ピン (`add_music_bookmark_at_current`、music view の P = `position()`) | 時計 | 音楽ビューではフレーム送りの入口が無い (presenter を保ったまま表示を替えたときだけ状態が残り得る、§1.1146 の判断) | 直る (時計が正しくなるため) |
| 操作スクリプト・MCP の状態 (`operation_script_runtime.rs` `snapshot.video.position_sec = position()`) | 時計 | ずれる | 直る |
| スクリーンショット・外部ツール・`resume_position_for_save` | `last_displayed_pts` | 元から表示 PTS | 変わらない |
| 設定変更の seek 基準 (`configuration_seek_base_secs`) | frame step 中は表示 PTS | 元から表示 PTS | 変わらない |
| source swap・音声モード戻り (`start_native_video_source_swap`・`exit_video_audio_mode_fallback`・`poll_native_video_source_swap_pending…`)・ブックマークで開く待ち (app.rs `poll_bookmark_media_open_at`)・音楽ビューの窓情報 (`viewer_context_bundle_music_window_info`・`update_parked_live_audio_music_view_state`) | 時計 | ずれる (切り替え先の開始位置が 1 フレーム前) | 直る |
| 再生の再開 (`EngineActor::handle_play` は engine の anchor から再開) | engine の anchor | 1 フレーム前から再開 | 表示中のフレームから再開 (下の §4) |
| perf のログ (`apply_normalize_gain_with_perf` 等) | 時計 | 診断値のみ | — |
| mIV Remote | Remote は配信用の別の `VideoPlayer` を持ち (`remote_ipc/ui.rs`)、PC 側のフレーム送りの状態を読まない。Remote 側にフレーム送りの入口は無い (実装担当が確かめる) | 対象外 | — |

ずれる側の消費者は全部「時計 (`AvClock`) が表示中のフレームと一致していない」ことだけが原因で、個別のずれ方は無い。

## 3. 方針: 「表示中の時刻」の持ち主を時計 1 つにする

### 検討した形

- **A (採る): フレーム送りの間、時計の停止位置の持ち主を presenter の公開にし、engine はそれを上書きしない。**
  engine の readiness が揃ったときの停止位置を、フレーム送りの世代に限り **FirstFrameReady の pts (表示したフレーム)** にする。
  時計が表示中のフレームを指すので、`position()` / `user_seek_base_secs()` を読む消費者は全部そのままで直る。
  変更は engine の 1 か所 (と世代の印) で、消費者の数に依存しない。
- B (採らない): 消費者ごとに `current_marker_secs` 相当へ置き換える。上の表の 15 か所前後に分岐が散り、新しい消費者が
  増えるたびに同じ漏れが出る。HUD は presenter スレッドで時計を直接読むので別の配線も要る。時計が誤ったままなので
  再生の再開位置も直らない。
- C (採らない): `VideoPlayer::position()` 自体を「frame step 中は `last_displayed_pts`」にする。読み手の側だけ直すので、
  presenter スレッドの HUD (`clock.now_secs()` を直接読む)・engine の再開位置・`AvClock` を読むほかの経路と食い違う。
  「時刻の綴りが 2 つ」になる。
- D (採らない): 音声の採用開始位置を選んだフレームに合わせる。demux は seek の時点では選ぶフレームを知らず、
  音声 trim・PDC・EOF の経路に波及する。今回の目的に対して大きすぎる。

### A の具体

1. **engine に「フレーム送りの世代」を知らせる。** `EngineActor` に `frame_step_epoch: Option<u64>` を持たせ、
   `VideoPlayer::seek_paused_frame_step_internal` は `handle_seek_request(base)` の代わりに新しい
   `handle_frame_step_seek_request(base)` を呼ぶ (内部で `handle_seek_request` の後、その世代を記録する)。
   世代の比較で判定する (`frame_step_epoch == Some(current_seek_epoch())`)。後の seek・再生・EOF・open で世代が進めば
   自動的に外れるので、解除の処理を足さない。bool の追加状態を作らない。
2. **readiness が揃ったときの停止位置。** `try_transition_from_buffering` で、フレーム送りの世代かつ `autoplay = false`
   かつ `latch.first_frame_pts` が `Some` のとき、`transition_to_paused(first_frame_pts)`。それ以外 (通常の seek・
   フレーム送り中に再生を押して autoplay になった場合・映像の readiness を要求しない音声モード) は今のまま。
3. **途中の凍結。** フレーム送りの世代では、`SeekCompleted` の `transition_to_buffering(actual_pts)` に渡す位置を
   `latch.first_frame_pts` (同じ世代で既に届いていれば) に、`FirstFrameReady` を Buffering 中に受けたときは
   その pts で `engine_freeze_at` する。こうすると engine が P の後で base に戻す経路が無くなる (§1 の副次の窓の 1 つ目)。
   presenter が P を時計に置いた後に engine が処理しても、各 drain の終わりの時計は表示中のフレームになる。
4. **§1.1146 の `current_marker_secs` と `configuration_seek_base_secs` の frame step の分岐はそのまま残す。**
   A の後は落ち着いた状態で `position()` と一致する。残す理由: presenter の公開の内部 (`last_displayed_pts` の書き込み →
   `FirstFrameReady` 送信 → `set_paused_position`) の間と、`FirstFrameReady` の送信が lane 満杯で後送りになった場合の窓を、
   マーカー (サムネイルを厳密に引く) では表示 PTS で閉じておきたいため。両方とも「frame step 中は最後に公開した PTS」という
   同じ規則で、時計の持ち主 (presenter の公開) と同じ値を読む。統合 (分岐の削除) は、この窓を時計の側で閉じられたときに行う
   (今回はしない。設計レビューで判断を求める)。
5. 音楽ビュー・明示位置・スクリーンショットの扱いは変えない。

## 4. 変わる挙動 (リリース済みの挙動への影響)

- 音声付きでフレーム送りした後の HUD の時刻・つまみ・相対シーク・A-B・マーカー移動などの基準が、表示中のフレームになる。
  1 フレーム分の訂正で、操作が遅くなる・できなくなるものは無い。
- 送った後に再生すると、engine の再開 anchor は表示中のフレーム P になる (今は base)。音声のバッファは base から
  採用済みなので、最初の `AudioRendered` で時計は音声の位置 (base 付近) に合わせ直され、1 フレーム分戻る。
  映像はすでに P を表示しているので次のフレームが 1 フレーム分遅れて出るだけで、今 (base から再開) と体感の差は無い見込み。
  この 1 フレームの戻りは A-B の境界・EOF の判定に影響しない (境界の判定幅より小さい) ことを実装担当がコードで確かめる。
- 不便になる変更は無いので、利用者への事前相談は要らないと判断する。

## 5. 非同期・複数ウィンドウ

- 変更は 1 つの `VideoPlayer` の engine と時計の中に閉じる。viewer context・detached viewer の述語・viewport の経路・
  presenter の所有・IPC には触れない。detached の経路 (同じ player が別窓の presenter に付く場合) でも、時計の持ち主が
  その player の presenter の公開であることは変わらない。
- 世代 (`seek_serial`) で判定するので、古い世代のイベントは今の `epoch < current_seek_epoch` の捨て方のまま。

## 6. テスト (状態遷移)

- `EngineActor` (src/video/engine/actor.rs): フレーム送りの世代で、イベントの順 (SeekCompleted → FirstFrameReady → BufferReady、
  FirstFrameReady → SeekCompleted → BufferReady、BufferReady → FirstFrameReady) のどれでも、Paused の後の
  `av_clock.now_secs()` と engine の anchor が FirstFrameReady の pts。各イベントの直後で、FirstFrameReady が届いていれば
  時計がその pts。修正前に落ちる。通常の停止中 seek は音声の anchor (target) のまま。フレーム送りの後の通常 seek は
  フレーム送りとして扱わない。autoplay になった場合は今のまま Playing。音声なしは今のまま。
- `VideoPlayer` (src/video/mod.rs): 既存の `current_marker_after_frame_step_readiness_with_and_without_audio` の期待を
  音声ありでも `user_seek_base_secs() == position() == 10.04` に改める (修正前に落ちる)。同じ準備で
  `seek_relative(+5)` の target が 15.04、`ab_repeat().advance(user_seek_base_secs(), …)` の A が 10.04。
  送った後の `toggle_play` の再開 anchor が 10.04。
- presenter の HUD は時計を読むだけなので、時計のテストで足りる (HUD 側のテストは足さない)。

## 7. 文書

- [video-architecture.md](video-architecture.md) の §1.1146 の節に、フレーム送りの停止位置の持ち主 (presenter の公開、
  engine はフレーム送りの世代で FirstFrameReady の pts を採る) を足す。
- [next-release-backlog.md](next-release-backlog.md) §1.1150 の状態。マニュアルの記述は変わらない (操作は同じ)。

## 8. 割り切り

まれな失敗は既定の割り切り。状態の組み合わせを減らす観点: 持ち主を時計 1 つにし、消費者ごとの分岐を足さない。
フレーム送りの印は世代の比較だけで、解除の処理を持たない。
