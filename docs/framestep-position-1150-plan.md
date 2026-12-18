# §1.1150 フレーム送りの後の現在位置 (position) のずれ — 設計 (r2)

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

つまり原因は「音声付きの readiness では音声の anchor が表示 PTS より優先される」こと。

副次の窓 (どちらも最後は 5 で上書きされる):
- 2 の `SeekCompleted` を engine が 3 より後に処理すると (FirstFrameReady の送信が後送りになった場合など)、
  `transition_to_buffering(base)` が base へ戻す。
- 2 の `notify_seek_completed(base)` は demux が新しい世代の保留 packet を video decoder へ送った後に呼ぶ
  (`decoder.rs` の `queue_held_seek_video` の後)。3 より後に走る順序は否定できず、走ると anchor を base に書く。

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

### A の具体 (r2: Astra 設計レビュー r1 の REVISE を受けて改訂)

規則: **フレーム送りの世代では、時計の停止位置を書くのは「選んだフレームの公開」だけ。
engine と demux はその世代の間、時計の位置を base で書き直さない。再生の再開位置は音声の採用位置のまま。**

1. **engine の型付きの状態 1 つ。** `EngineActor` に次の 1 フィールドを足す (bool / Option の組み合わせにしない)。

   ```rust
   enum FrameStepPhase {
       None,
       /// 送りの seek を受けた。readiness 待ち。
       Awaiting { epoch: u64 },
       /// 送りの readiness で停止した。最初の Play だけ resume_pts から再開する。
       Paused { epoch: u64, resume_pts: f64 },
   }
   ```

   - `VideoPlayer::seek_paused_frame_step_internal` は `handle_seek_request(base)` の代わりに新しい
     `handle_frame_step_seek_request(base)` を呼ぶ。中で `handle_seek_request` を呼んだ後に `Awaiting { epoch: 今の世代 }`。
   - `handle_seek_request` (通常の seek・EOF の周回・loop) は最初に `None` に戻す。ほかの状態遷移
     (`transition_to_playing`・`transition_to_loading`・`transition_to_eof`・`Failed`) でも `None` に戻す。
     Play / Pause / 非ループ EOF は世代を進めないので、世代の比較だけに頼らず、この状態の遷移で寿命を決める (Astra r1 P2-3)。
2. **readiness (`try_transition_from_buffering`)。** `Awaiting { epoch }` で `epoch == latch.epoch`、かつ `autoplay = false`、
   かつ `requirements.first_frame` (映像の readiness を要求する = 動画の表示。音楽ビュー・音声のみは false)、
   かつ `latch.first_frame_pts` が `Some(p)` のとき:
   - 停止位置は `p` (engine の内部時計と `AvClock` の両方を `p` で凍結。`transition_to_paused(p)`)。
   - `resume_pts` は今の anchor の選び方そのもの (音声ありは音声の BufferReady の pts、無しは `p`)。
   - `FrameStepPhase::Paused { epoch, resume_pts }`。
   それ以外 (autoplay になった・音楽ビュー・first_frame_pts なし) は今の処理のまま、`None` に戻す。
3. **再開 (`handle_play`)。** `EngineState::Paused` で `FrameStepPhase::Paused` なら、anchor の pts を `resume_pts` にして
   `None` に戻す。それ以外は今のまま (`clock.anchor().pts_secs`)。
   理由 (Astra r1 P1-1): 本番の音声は `fill_output` から `AvClock::set_audio_pts` で時計を進め、これは単調で、進みに上限
   (等速で wall 経過の 1.02 倍) がある。表示 PTS から再開すると、逆送り (P < base) では音声が P より先から鳴り、
   その差 (1 フレーム) を詰めるのに約 2 秒かかって音ずれが残る。順送りでは時計が音声に追いつかれるまで止まる。
   今の「音声の採用位置から再開」を保てば、再開の振る舞いは今と同じ (時計は再開の瞬間に表示 PTS から音声の位置へ
   1 フレーム分移る。見た目は今と同じく、次のフレームが音声に合わせて出る)。
   通常の Pause の後の Play には持ち越さない (Paused の後に Play を受けた時点で `None`)。
4. **途中で base に書き直さない (Astra r1 P2-4)。** `Awaiting` の世代では:
   - `SeekCompleted` の `transition_to_buffering` は engine の内部時計と状態だけを更新し、`AvClock::engine_freeze_at` を呼ばない。
     この世代の `AvClock` は、`seek_paused_frame_step_internal` が override = base と停止位置 base を置き、
     `transition_to_seeking` が base で凍結済み。新しいフレームの公開で P に変わる。engine が base を書き直す理由は無い。
   - demux は `SeekRequestKind::FrameStep` では `notify_seek_completed(base)` の代わりに既存の
     `reset_audio_bookkeeping_only()` を呼ぶ (音声の会計の reset だけ。anchor は書かない)。
   これで、送りの間に時計を書くのは「送りの開始 (base)」「選んだフレームの公開 (P)」「readiness の停止 (P)」だけになり、
   どの順に処理されても、公開の後に base へ戻る経路が無い。`FirstFrameReady` を Buffering 中に受けたときの追加の凍結はしない
   (r1 の案から外す。公開側が既に P を書いている)。
5. **送りの完了の条件 (Astra r1 P1-2)。** presenter (native `publish_native_frame_readiness`、egui `tick` の CPU・GPU の 2 経路) で、
   `frame_step_active` かつ `clock.is_seeking()` かつ フレームの seek serial が `clock.current_seek_serial()` と一致するときは、
   `pts_clears_seek_override` の 0.75 秒の許容を見ずに `set_paused_position(pts)` と override 解除をする。
   送りの世代で decoder が送るのは選んだ 1 枚だけ (それ以外は Skip、選んだ後は解除待ちで捨てる) なので、
   「この世代の最初の公開」= 選んだフレーム。通常の seek の許容はそのまま。3 経路の条件は 1 つの関数にまとめて共有する
   (例: `clock::frame_step_publication_completes_seek(frame_step_active, seeking, frame_serial, current_serial)`)。
   既存の「送りの間に古いフレームが来ても停止を保つ」分岐 (frame step 中で解除の条件に当たらないとき何もしない) はそのまま。
6. **DSP の取得待ち (Astra r1 P2-5)。** `step_frame` は送りを受け付けると決まった時点 (境界の早期 return の後、
   `seek_paused_frame_step_internal` の前) で `cancel_dsp_acquisition()` を呼ぶ。`seek_paused` と同じ「停止を伴う明示の位置指定」
   として扱う。送りを受け付けない早期 return (先頭・末尾・表示待ち) では取り消さない。
7. **§1.1146 の `current_marker_secs` と `configuration_seek_base_secs` の frame step の分岐はそのまま残す** (統括と Astra r1 も同意)。
   直した後は落ち着いた状態で `position()` と同じ値を読む。残す理由: (a) 公開の途中 (native では `last_displayed_pts` の書き込みから
   `set_paused_position` まで、egui では逆順) と、FirstFrameReady の送信が後送りになる窓を、厳密サムネイルを引くマーカーでは
   表示 PTS で閉じておきたい。(b) 送り以外の時間は、マーカーはクリック時刻・未完了の seek の target を、設定変更は
   発行済み seek の扱いを、それぞれ別の規則で持っていて、`position()` に寄せると意味が変わる。
   2 つの分岐は「frame step 中は最後に公開した PTS」という同じ規則で、時計の持ち主 (選んだフレームの公開) と同じ値を読む。
8. 音楽ビュー・明示位置・スクリーンショットの扱いは変えない。

## 4. 変わる挙動 (リリース済みの挙動への影響)

- 音声付きでフレーム送りした後の HUD の時刻・つまみ・相対シーク・A-B の A/B・マーカー移動・ループ設定の適用などの基準が、
  表示中のフレームになる。1 フレーム分の訂正。
- 1 フレームが 0.75 秒を超える動画の逆送りで、override が残って「シーク中」のまま次の送りが効かない状態が無くなる。
- 送った後の再生は、今と同じく音声の採用位置から始まる (時計は再開の瞬間に 1 フレーム分移る)。
  A-B・チャプター・ブックマークのループ境界: 停止中は `last_loop_pos` が停止位置に更新され、再生の直後に時計が
  1 フレーム戻る (順送り) と baseline の更新として扱われる (`decide_boundary_action`)。今は停止位置が音声の採用位置なので
  この戻りは無いが、境界をまたいで送った場合 (base < B ≤ P) でも、再生後に時計が B を越えた時点でループするのは今と同じ。
  実装担当は境界の前後で送ってから再生するテストで確かめる。
- DSP の取得待ちの間にフレーム送りすると、取得待ちの再生要求は取り消される (`seek_paused` と同じ)。今は取得の完了で
  送る前の位置へ戻って再生が始まり得た (不具合寄り)。
- 遅くなる・手間が増える・できなくなる操作は無いので、利用者への事前相談は要らないと判断する。

## 5. 非同期・複数ウィンドウ

- 変更は 1 つの `VideoPlayer` の engine・時計・その player の presenter の公開の条件に閉じる。viewer context・detached viewer の述語・
  viewport の経路・presenter の所有・IPC には触れない。detached の経路 (同じ player が別窓の presenter に付く場合) でも、
  公開は source epoch と seek serial を照合しており、時計の持ち主がその player の公開であることは変わらない。
  detached の凍結ルールの対象 (detached 周りの症状パッチ) には当たらない。
- 世代 (`seek_serial`) と `FrameStepPhase` で判定する。古い世代のイベントは今の `epoch < current_seek_epoch` の捨て方のまま。
- egui の FirstFrameReady の送信失敗は捨てられる (native のような再送が無い) のは既存の問題で、送りに限らない。
  64 件の lane が満杯の時だけ起きるので、まれな失敗の割り切りとして今回は扱わない (§8)。

## 6. テスト (状態遷移)

- `EngineActor` (src/video/engine/actor.rs)。送りの世代で:
  - 順 (SeekCompleted → FirstFrameReady → BufferReady)、(FirstFrameReady → SeekCompleted → BufferReady) のどちらでも、
    Paused の後の `av_clock.now_secs()` と engine の停止位置が FirstFrameReady の pts、`FrameStepPhase::Paused { resume_pts }` は
    音声の pts。Seeking 中に早く届いた BufferReady は今の仕様どおり捨てられる (`transition_to_buffering` で latch を作り直す)
    ので、BufferReady が先の順は SeekCompleted の後に限る。
  - 公開の後 (AvClock = P を置いた状態) に SeekCompleted を処理しても `av_clock.now_secs()` が P のまま (修正前は base)。
  - 修正前に落ちる: 音声ありで停止位置が base になる。
  - Play で `resume_pts` から再開し `None` に戻る。その後 Pause → Play では持ち越さない。
  - autoplay になった場合 (送りの途中で Play) は今のまま Playing。音楽ビュー (`requirements.first_frame = false`) と音声のみは今のまま。
  - 送りの後の通常 seek・ループの seek・EOF は `None`。
- presenter の完了条件の関数: 送りの世代で serial が一致すれば許容を超える逆送り (例 base 10.0、P 9.0) でも完了、
  serial 不一致・送りでない・seeking でないときは今の判定。native と egui の CPU・GPU の 3 経路がこの関数を通ることを
  呼び出しの単位で確かめる (既存の native publish のテストの形・`tick` の CPU/GPU のテストの形を使う)。
- `VideoPlayer` (src/video/mod.rs):
  - 既存の `current_marker_after_frame_step_readiness_with_and_without_audio` の期待を、音声ありでも
    `user_seek_base_secs() == position() == 10.04` に改める (修正前に落ちる)。手で override を外している部分は、
    完了条件の関数を通す形に替える。
  - 同じ準備で `seek_relative(+5)` の target が 15.04、A-B の `advance(user_seek_base_secs(), …)` の A が 10.04。
  - 送った後の `toggle_play` で、engine の再開 anchor が音声の採用位置 (10.0)。
  - 逆送り (base 10.0、P 9.96) の後の再生でも再開 anchor が 10.0。
  - DSP の取得待ち中の `step_frame` で取得待ちが消える。境界の早期 return では消えない。
  - 送りの連打 (前の世代の公開・イベントが後から届く) で、最後の世代の P になる。
- ループ境界: A-B の B の直前から順送りで B をまたいでから再生 → 時計が B を越えた時点でループ、
  B の直後から逆送りでまたいでから再生 → ループしない、を `tick_ab_repeat_boundary` の単位で確かめる。
- HUD は時計を読むだけなので、時計のテストで足りる。

## 7. 文書

- [video-architecture.md](video-architecture.md) の §1.1146 の節に、フレーム送りの停止位置の持ち主 (presenter の公開、
  engine はフレーム送りの世代で FirstFrameReady の pts を採る) を足す。
- [next-release-backlog.md](next-release-backlog.md) §1.1150 の状態。マニュアルの記述は変わらない (操作は同じ)。

## 8. 割り切り

まれな失敗は既定の割り切り。状態の組み合わせを減らす観点: 持ち主を時計 1 つにし、消費者ごとの分岐を足さない。
フレーム送りの印は世代の比較だけで、解除の処理を持たない。
