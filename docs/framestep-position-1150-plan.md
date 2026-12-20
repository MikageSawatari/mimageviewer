# §1.1150 フレーム送りの後の現在位置 (position) のずれ — 設計 (r5)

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

同じ所の既存の問題 (Astra r1 の指摘、コードの読み。DSP の件だけ今回直し、ほかは §1.1151 (§3 の「切り出す既存の問題」)):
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
| 再生の再開 (`EngineActor::handle_play` は engine の anchor から再開) | engine の anchor | 送る前のフレーム (= 音声の採用位置) から再開 | 表示中のフレームと音声の位置の大きいほうから (§3 の 3、§4) |
| perf のログ (`apply_normalize_gain_with_perf` 等) | 時計 | 診断値のみ | — |
| mIV Remote | Remote は配信用の別の `VideoPlayer` を持ち (`remote_ipc/ui.rs`)、PC 側のフレーム送りの状態を読まない。Remote 側にフレーム送りの入口は無い (実装担当が確かめる) | 対象外 | — |

ずれる側の消費者は全部「時計 (`AvClock`) が表示中のフレームと一致していない」ことだけが原因で、個別のずれ方は無い。

## 3. 方針: 「表示中の時刻」の持ち主を時計 1 つにする

### 検討した形

- **A (採る): フレーム送りの間、時計の停止位置の持ち主を presenter の公開にし、engine はそれを上書きしない。**
  engine の readiness が揃ったときの停止位置を、フレーム送りの世代に限り **FirstFrameReady の pts (表示したフレーム)** にする。
  時計が表示中のフレームを指すので、`position()` / `user_seek_base_secs()` を読む消費者は全部そのままで直る。
  変更は engine の送りの世代の印 1 つと、readiness・再開の 2 か所で、消費者の数に依存しない。
- B (採らない): 消費者ごとに `current_marker_secs` 相当へ置き換える。上の表の 15 か所前後に分岐が散り、新しい消費者が
  増えるたびに同じ漏れが出る。HUD は presenter スレッドで時計を直接読むので別の配線も要る。
- C (採らない): `VideoPlayer::position()` 自体を「frame step 中は `last_displayed_pts`」にする。読み手の側だけ直すので、
  presenter スレッドの HUD (`clock.now_secs()` を直接読む)・engine の再開位置・`AvClock` を読むほかの経路と食い違う。
  「時刻の綴りが 2 つ」になる。
- D (採らない): 音声の採用開始位置を選んだフレームに合わせる。demux は seek の時点では選ぶフレームを知らず、
  音声 trim・PDC・EOF の経路に波及する。再生の開始時に P へ seek し直す形は、再生の開始が seek の分だけ遅くなる
  (リリース済みの操作が遅くなる) ので採らない。

### A の具体 (r4: 簡素化。r1〜r3 の REVISE を受けて、範囲と状態を絞り直した)

r1〜r3 では、送りの途中のあらゆる窓 (開始の順序・公開と engine の順序・送りの途中の Play・長い逆送り・末尾) を
新しい仕組み (時計の送りの serial・時計の完了の 1 操作・engine の 3 状態・停止中のループ追跡の基準の差し替え) で
塞ごうとして、独立レビューのたびに別の組み合わせで P1 が出た。CLAUDE.md「設計の簡素化」に従い、次のように絞る。

- **直すのは「落ち着いた後の停止位置」と「その後の再生の再開」の 2 点だけ。** 不変条件は
  「映像を要求する停止の readiness が成立し、その seek の override が解除された状態では、`AvClock` が表示中のフレームを指す」。
  override が残る既存の経路 (長い逆送り、egui で送りの途中に Play → Pause した音声ありの場合。§1.1151) はこの条件の外で、
  r4 で悪くはならない (Astra r4 P2-1)。readiness より前の短い窓 (1〜数 tick) の値は今のままにし、
  その窓で厳密さが要るマーカーは §1.1146 の `current_marker_secs` が表示 PTS で閉じている (下の 4)。
- **再開の時計は後ろへ戻さない。** 再開位置を「停止位置 (表示中のフレーム) と、その世代で採用済みの音声の位置の大きいほう」にする。
  時計が再開の瞬間に後ろへ戻らないので、停止中のループ追跡の基準を差し替える必要が無い (r3 の `loop_tracking_position_secs` は不要)。
- **r1〜r3 で見つかった既存の別の問題は、この番号では直さない** (§1.1151、下の「切り出す既存の問題」)。どれも音声の有無や今回の不具合とは独立で、
  リリース済みの版にもある。

1. **engine に送りの世代を知らせる。** `EngineActor` に `frame_step_epoch: Option<u64>` を 1 つ足す。
   `VideoPlayer::seek_paused_frame_step_internal` は `handle_seek_request(base)` の代わりに新しい
   `handle_frame_step_seek_request(base)` を呼び、中で `handle_seek_request` の後に `frame_step_epoch = Some(今の世代)`。
   通常の `handle_seek_request` (EOF の周回・loop・内部の seek を含む) は最初に `None` に戻す。
   **最初の Playing への遷移 (`transition_to_playing`) でも `None` に戻す。** 下の 2・3 の max はその遷移前に計算する。
   印の寿命は「送りの seek から最初の再生開始まで」に閉じる。使う場所は下の 2・3 の 2 か所だけで、
   どちらも「今の世代と一致するか」で判定する。Play / Pause / 非ループ EOF は世代を進めないが、
   同じ世代の Play→Pause→Play は既に印が外れているので今のままの停止位置から再開する。
   同じ世代の BufferStarved→Pause→BufferReady でも古い送りの表示 PTS・音声位置は使わない
   (`BufferStarved` は本番では送られない)。
2. **readiness の停止位置。** `try_transition_from_buffering` で `frame_step_epoch == Some(latch.epoch)`、`autoplay = false`、
   `requirements.first_frame` (映像の readiness を要求する = 動画の表示。音楽ビュー・音声のみは false で今のまま)、
   `latch.first_frame_pts == Some(p)` のとき、`transition_to_paused(p)` (engine の内部時計と `AvClock`)。
   同じ条件で `autoplay = true` (送りの途中で Play が通った) のときは、Playing の anchor の pts を `max(p, a)`
   (a は音声の BufferReady の pts、音声なしは p) にする (下の 3 と同じ規則。公開の後・readiness の前の停止中の tick が
   P を記録していても、再生の開始で時計が後ろへ戻らない)。それ以外は今のまま。
3. **再開 (`handle_play`、`EngineState::Paused` から)。** `has_audio` かつ `frame_step_epoch == Some(今の世代)` かつ
   `latch.epoch == 今の世代` で `latch.audio_anchor == Some((a, _))` のとき、再開の anchor の pts を `max(停止位置, a)` にする。
   それ以外は今のまま (停止位置)。
   - 順送り (a = base < P): 再開の anchor は P。音声は base から鳴る。通常の音声の更新 (`set_audio_pts`) では、音声が P に
     追いつくまで anchor の PTS は P を下回らない (`now_secs()` は callback の間を wall で外挿するので、小さな戻りは起こり得る。PDC の大きな変化の `set_audio_pts_jump` は単調の規則を通らない、Astra r4 P2-2)。追いついた後は音声と一致する。
   - 逆送り (P < a = base): a から再開 (時計は 1 フレーム先へ進む)。音声と一致したまま始まり、r1 P1-1 の音ずれ (`set_audio_pts` の
     進みの上限 1.02 倍のため約 2 秒残る) は起きない。映像の続き方 (逆送りの選択で置き換えた入力フレーム・解除待ちで捨てた後続フレーム)
     は今のまま (Astra r4 P3)。
   - DSP の取得が要る Play は、今のとおり `CurrentAfterMetadata` を `position()` (= P) で解決し、P を要求位置として通常の seek をし直す
     (末尾では `duration - 0.1` に clamp される)。この経路は通常の seek
     (`frame_step_epoch = None`) になり、音声も clamp 後の seek 位置から準備し直す (Astra r2 P2-5)。
4. **§1.1146 の `current_marker_secs` と `configuration_seek_base_secs` の frame step の分岐はそのまま残す** (統括・Astra r1〜r3 も同意)。
   落ち着いた後は `position()` と同じ値を読む。残す理由: (a) readiness より前の窓 (公開から readiness まで、FirstFrameReady の
   送信が後送りになる場合を含む) を、厳密サムネイルを引くマーカーでは表示 PTS で閉じておきたい。(b) 送り以外の時間は、
   マーカーはクリック時刻・未完了の seek の target を、設定変更は発行済み seek の扱いを、それぞれ別の規則で持っていて、
   `position()` に寄せると意味が変わる。
5. **DSP の取得待ち (Astra r1 P2-5)。** `step_frame` は送りを受け付けると決まった時点 (境界・表示待ちの早期 return の後) で
   `cancel_dsp_acquisition()` を呼ぶ (`seek_paused` と同じ「停止を伴う明示の位置指定」)。取得待ちの `Exact` が
   `user_seek_base_secs()` で表示中のフレームより優先され、取得の完了で古い位置へ戻って再生が始まる経路を消す。
6. 音楽ビュー・明示位置・スクリーンショット・presenter の公開の条件・demux・`AvClock` は変えない。

### 採らなかった形 (r1〜r3 の案を含む)
- 停止位置から再開 (r1): 逆送りで音ずれが約 2 秒残る。
- 再開位置を別に持ち、停止中のループ追跡をそれに合わせる (r2・r3): 停止位置と再開位置の 2 つを状態に持ち、
  ループ追跡の書き込み口 (停止中の tick・設定の適用・Awaiting から直接 Playing) をすべてそろえる必要が出た (Astra r3 P1-2)。
  max の規則なら時計が再開で後ろへ戻らず、ループ追跡は今の「時計の前進で境界をまたいだか」のまま決まる。
- 送りの途中の窓を時計の側で全部塞ぐ (r3 の時計の送りの serial・完了の 1 操作・公開前の凍結): 通常の再生中のフレームの補正
  (音声なしの fallback anchor) まで送り専用の分岐に入れてしまう (Astra r3 P1-1) など、範囲が送りの外へ広がる。
  readiness 後の不変条件と、マーカーの表示 PTS で足りる。
- 再生の開始時に P へ seek し直す: 再生の開始が seek の分だけ遅くなる (リリース済みの操作が遅くなる)。

### 切り出す既存の問題 (最初の 4 件を §1.1151 に切り出した、master af1aee675。リリース済みの版にもあり、今回の変更で悪くならない)
- **長い逆送りで override が外れない** (Astra r1 P1-2): 選んだフレームが base から 0.75 秒を超えて前だと
  `pts_clears_seek_override` を満たさず、override が残り、decoder は解除待ちで後続フレームを捨てる。1 フレームが 0.75 秒を超える
  動画 (低 fps・VFR・静止画の長い区間) で起きる。送りの途中の Play と組み合わさる経路もある (Astra r2 P1-2)。
- **末尾で次のフレームが無い送り** (Astra r3 P2-4): 末尾の判定は平均 fps の推定なので、VFR などで最後のフレームからも受け付け得る。
  候補が無いと FirstFrameReady が来ず、engine は Buffering に残る。
- **送りの開始の順序と出力の中止** (Astra r2 P2-3・P3): 要求の公開の後に base で凍結する順序、`abort_frame_step_output` が
  表示していない PTS を時計に書く件。どちらも最後は readiness か中止の扱いで決まり、今回の不変条件 (readiness の後) には影響しない。
- **egui の FirstFrameReady の送信失敗を捨てる** (Astra r2 P2-4): 送りに限らない既存の問題 (lane 満杯の時だけ)。
- **音楽ビューへの切り替えと送りの途中の公開の競合** (Astra r3 P2-3): §1.1151 には含めない別扱い。音楽ビューは映像の readiness を
  要求しないので今回の変更の対象外で、今と同じ動き (統括に報告し、扱いを決めてもらう)。

## 4. 変わる挙動 (リリース済みの挙動への影響)

- 音声付きでフレーム送りした後の HUD の時刻・つまみ・相対シーク・A-B の A/B・マーカー移動・ループ設定の適用などの基準が、
  表示中のフレームになる。1 フレーム分の訂正。
- 送った後の再生: 順送りは表示中のフレームから (今は 1 フレーム前の時刻から)、逆送りは今と同じ音声の位置から。
  逆送りで r1 の案にあった継続的な音声の先行 (約 2 秒の音ずれ) を避ける。
- A-B・チャプター・ブックマークのループの境界をまたいで送った直後の再生 (境界のごく近くで送った場合の話):
  - 順送りで B をまたいだ (base < B ≤ P): 今は再生の直後に B でループする。変更後は表示中の P (B の後) から再生し、ループしない。
    一時停止中に B の後へ動かして再生したときと同じ扱い (停止中の追跡は位置の更新だけで、ループさせない既存の規則)。
  - 逆送りで B の手前へ戻った (P < B ≤ base): 今は再生してもループしない (時計が B の後)。変更後は時計が P から base へ進むので
    B をまたいだとしてループする (表示中のフレームから再生すれば B をまたぐのと同じ)。
  どちらも表示中のフレームを基準にした動きにそろう。この 2 つは「送りが落ち着いた後の停止中の tick で P を記録してから再生した」場合の
  結論。送りの途中で Play が通った場合は、最後に記録した位置 (base か P、前の世代なら baseline の更新) で今の境界の判定に従う
  (Astra r4 P2-3)。境界の判定は B の 20 ms 手前から働き、a は base より大きいこともあるので、対象は「境界のごく近くで送ってから
  再生した場合」。遅くなる・
  できなくなる操作は無いので、利用者への事前相談は要らない (統括の判断、2026-12-18)。利用者の確認手順にこの変化を書く。
- DSP の取得待ちの間にフレーム送りすると、取得待ちの再生要求は取り消される (`seek_paused` と同じ)。

## 5. 非同期・複数ウィンドウ

- 変更は 1 つの `VideoPlayer` の engine (と `step_frame` の DSP の取り消し) に閉じる。presenter・`AvClock`・demux・viewer context・
  detached viewer の述語・viewport の経路・IPC には触れない。detached の凍結ルールの対象 (症状パッチ) には当たらない。
- 判定は世代 (`seek_serial`) の一致だけ。古い世代のイベントは今の `epoch < current_seek_epoch` の捨て方のまま。
- readiness より前の窓で時計が base を指すことがあるのは今と同じ (公開から readiness まで、1〜数 tick)。不変条件は readiness の後に限る。

## 6. テスト (状態遷移)

- `EngineActor` (actor.rs)。送りの世代 (`handle_frame_step_seek_request`) で:
  - 順 (SeekCompleted → FirstFrameReady → BufferReady)・(FirstFrameReady → SeekCompleted → BufferReady) のどちらでも、Paused の後の
    `av_clock.now_secs()` と engine の停止位置が FirstFrameReady の pts (修正前は音声の pts で落ちる)。
  - 通常の停止中 seek (`handle_seek_request`) は今のまま音声の pts。送りの後の通常 seek で `frame_step_epoch` が外れ、その世代の readiness は今のまま。
  - autoplay になった場合 (送りの途中で Play) は Playing で anchor が `max(P, a)` (順送り P、逆送り a)。音楽ビュー (`requirements.first_frame = false`) と音声のみは今のまま。
  - `handle_play`: 順送り (a = 10.0、P = 10.04) で再開 anchor 10.04、逆送り (P = 9.96、a = 10.0) で 10.0、音声なしで P。
    同じ世代で Play → Pause (時計 10.5) → Play で 10.5。最初の Playing で印が外れていることと、
    遅い BufferReady の音声位置が 10.5 より先でも 2 回目の再開に使わないことを確認する。
    同じ世代の Playing → BufferStarved → Pause → BufferReady は新しい音声 readiness の位置で停止し、
    古い送りの表示 PTS に戻らない。通常の停止中 seek の後は今のまま。
  - SeekCompleted → BufferReady → FirstFrameReady の順でも、表示待ちの間は Buffering、完了後は表示 PTS で停止する。
- `VideoPlayer` (mod.rs):
  - 既存の `current_marker_after_frame_step_readiness_with_and_without_audio` の期待を、音声ありでも
    `user_seek_base_secs() == position() == 10.04` に改める (修正前に落ちる)。このテストは presenter の公開を模して override を
    手で解除しており、不変条件の前提 (override が解除された状態) を置いていることをテストのコメントに書く。
  - 同じ準備で `seek_relative(+5)` の target が 15.04、A-B の `advance(user_seek_base_secs(), …)` の A が 10.04。
  - DSP の取得待ち中の `step_frame` で取得待ちが消え、境界・表示待ちの早期 return では消えない。
- ループ境界 (App の単位、送りが落ち着いた後の停止中の tick → Play → 最初の境界 tick): 順送りで B をまたいで再生 → ループしない、
  逆送りで B の手前へ戻って再生 → ループする、境界から離れた位置で送って再生 → 今と同じ。A-B とブックマークのループで 1 本ずつ。
  最初の再生 tick が遅れても結果が変わらないこと。参考として、送りの途中の Play で直接 Playing に入り、最後の停止 tick が base の場合の
  結果 (今の判定どおり) も 1 本。
- 再開の後の時計 (clock.rs / mod.rs、実際の `set_audio_pts` を通す): 順送りの再開 (anchor P、音声 base から) で、音声が P に届くまで
  anchor の PTS が P を下回らず、届いた後は音声の位置。逆送りの再開 (anchor a) で音声と一致。
- HUD は時計を読むだけなので、時計のテストで足りる。

## 7. 文書

- [video-architecture.md](video-architecture.md) の §1.1146 の節に、フレーム送りの停止位置の持ち主 (presenter の公開、
  engine はフレーム送りの世代で FirstFrameReady の pts を採る) を足す。
- [next-release-backlog.md](next-release-backlog.md) §1.1150 の状態。マニュアルの記述は変わらない (操作は同じ)。

## 8. 割り切り

まれな失敗は既定の割り切り。状態の組み合わせを減らす観点: 持ち主を時計 1 つにし、消費者ごとの分岐を足さない。
フレーム送りの状態は engine の `frame_step_epoch` 1 つ (世代の比較) だけ。
