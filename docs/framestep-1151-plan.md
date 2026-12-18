# §1.1151 フレーム送りの既存の不具合 5 件 — 設計

- 状態: 設計 r2 (2026-12-18、Astra r1 REVISE を受けて §2 以降を組み直した)。実装前に Astra の独立設計レビューを受ける。
- 前提: §1.1150 (master 383f354b7) の送りの世代 `EngineActor::frame_step_epoch` と、
  「映像を要求する停止の readiness で `FirstFrameReady` の PTS に止まる」規則。設計は [framestep-position-1150-plan.md](framestep-position-1150-plan.md)。
- 根拠はすべてコードの読み (担当と調査用エージェント)。実行時の挙動はだれも観測していない。

## 1. いまの流れと、5 件の原因

送り 1 回 = `VideoPlayer::step_frame` → `seek_paused_frame_step_internal` が出す `SeekRequestKind::FrameStep { base, direction }`。
decoder (`FrameStepDecodeState`) が base の次 (順) / 前 (逆) のフレームを 1 枚選び、presenter (native: `publish_native_frame_readiness`、
egui: `VideoPlayer::tick` の GPU/CPU 経路) が表示して、`FirstFrameReady` を engine へ送り、override を解除して時計を P で止める。
engine は readiness (映像 + 音声) で Paused (§1.1150 で P) になる。

5 件は、どれも「送り 1 回の終わり方が 1 か所で決まっていない」ことから来ている。

1. **長い逆送りで override が外れない。** override の値は base (`request_frame_step_seek` → `begin_seek_audio_eos(base)`、clock.rs:1152)。
   presenter は `pts_clears_seek_override(P, now = base)` (片側の許容: P が base より 0.75 秒を超えて前でない) のときだけ解除する
   (native mod.rs:7236-7241、egui mod.rs:16355 / 16418)。逆送りで直前のフレームが 0.75 秒より前 (低 fps・VFR・静止の長い区間) だと解除されない。
   decoder は選んだ後 `frame_step_selected_pending_clear` で、override が外れるまで後続のフレームを捨て続ける (decoder.rs:5256-5262)。
   「シーク中」のまま残り、`position()` は base のまま。
   - 送りの途中の Play との組み合わせ: `toggle_play` は `frame_step_active` を下ろす (mod.rs:13768)。native は `(frame_step_active || !is_playing)` で
     解除できるが、egui の解除の分岐は `frame_step_active` を条件にしているので、音声ありでは音声側の解除待ちに回る (§1.1150 設計書 §3 の 1 の注)。
   - 同じ形の漏れ (調査で追加): 選んだ後の GPU の resource pressure による破棄 (decoder.rs:5854-5907) と `av_frame_copy_props` の失敗
     (5950-5954) は、出力の中止 (`abort_frame_step_output`) を通らずに `continue` するので、pending のまま override が残る。
2. **末尾で次のフレームが無い送り。** 受け付けの判定は平均 fps の推定 (mod.rs:14580-14586) なので、最後のフレームからの順送りも受け付け得る。
   decoder は全部 Skip のまま EOS に着き、`note_video_decoded_eos` だけして engine へ何も送らない (decoder.rs:6491-6494)。
   engine は Buffering のまま (`EofReached` は再生中の tick しか作らない)。Play は autoplay を立てるだけで効かない。次の seek まで残る。
3. **送りの開始の順序と出力の中止。**
   - 開始: 要求を decoder へ公開した (mod.rs:14531) 後に、`set_paused_position(base)` (14540) と engine の `transition_to_seeking(base)`
     (`engine_freeze_at(base)`) が走る。native の presenter は別スレッドなので、presenter が先に P を書くと開始処理が base に戻す。
   - 中止: `abort_frame_step_output` (decoder.rs:749、呼び出し 6 か所) は、選んだが presenter へ渡していないフレームの PTS を
     `set_paused_position` で時計に書く。表示は前のフレームのまま、engine は `FirstFrameReady` が来ないので Seeking/Buffering に残る (2 と同じく Play が効かない)。
4. **egui の `FirstFrameReady` の送信失敗を捨てる。** `emit_first_frame_event` (mod.rs:12910-12922) は送信の前に「送った」印を付け、
   `try_send` の結果を捨てる。lane (bounded 64) が満杯なら、その世代の readiness は来ない (2 と同じ残り方)。
   native は満杯なら `pending_first_frame_event` に取っておき、毎ループ送り直す (mod.rs:7224-7232、8852-8860)。
5. **`step_frame` が断る前に状態を消す。** `step_frame` は、表示待ち・先頭・末尾で断る (return) より前に
   `discard_playback_start()` と `clear_pending_user_seek()` を実行する (mod.rs:14551-14552)。断った送りでも、DSP の取得待ちの
   再生開始の通知 (`PlaybackStart::AwaitingSuccess`、Now Playing の公開・EffeTune の自動オープンに使う) と、←→ のまとめ待ちの seek が消える。
   受け付けた送りの後始末 (`cancel_dsp_acquisition`) は §1.1150 で受け付けの後に置いた。

## 2. 方針 (r2): 送りの時計を確定するのは engine だけ、閉じられない送りは通常の seek で取り直す

r1 は「decoder が終わり方を決め、presenter が印を見て時計を確定する」形だった。Astra r1 で、presenter が時計を書く限り
Playing・次の世代の seek・音楽ビューとの競合が残ること (P1-4・P3-8)、閉じた後の Play で映像が動かないこと (P1-2) が分かった。
r2 では**状態を書く口を減らす**。

### 2.1 送りの serial では、presenter は時計も override も書かない

- `AvClock` に「今の送りの serial」(`frame_step_serial`、atomic 1 つ) を置く。`request_frame_step_seek` の中で、serial を進めたときに同じ値を書く。
  通常の seek は書き換えない (通常の seek の serial は送りの serial と一致しないので、照合で区別できる)。
- presenter (native `publish_native_frame_readiness`・egui `tick` の GPU/CPU) は、フレームの serial が `frame_step_serial` と一致し、
  **その serial の override がまだ立っている間** (送りが未確定の間) は、時計 (`set_paused_position`・`set_fallback_anchor`) にも
  override の解除にも触れない。表示と `FirstFrameReady(P)` の通知だけをする。
  - 今の送り専用の解除の分岐 (native の条件の `frame_step_active ||`、egui の `if is_seeking && frame_step_active`) は、この規則で置き換える。
    `toggle_play` が `frame_step_active` を下ろしても、未確定の送りの扱いは変わらない (送りの途中の Play で egui が音声待ちの分岐に回る件が消える)。
  - 確定した後 (engine が override を外した後) の同じ serial のフレームは、今の規則のまま。停止中に fallback anchor を抑える `!frame_step_active` も残す
    (送りの後の Play で `frame_step_active` が下りると、音声なしの再生の fallback 補正が今のとおり働く。Astra §1.1150 r3 P1-1 の再生中の補正を壊さない)。
  - 送りの serial でないフレーム (通常の seek・再生) は今の規則のまま。
- 表示は今の規則のまま (native: 順送りの未来のフレームは override 中の強制表示、逆送りは `pts <= now`。egui も同じ)。override は
  engine が外すまで立っているので、強制表示・decoder の最初の 1 枚の pacing 免除 (decoder.rs:950-955) は今と同じに働く。

### 2.2 engine が readiness で時計と override を確定する

- `try_transition_from_buffering` で、`frame_step_epoch == Some(latch.epoch)` のときは、遷移 (Paused なら P、autoplay なら max(P, 音声)。
  §1.1150 のまま) の後に `av_clock.clear_seek_target_override(latch.epoch)` を呼ぶ (今の音声のみの停止中 seek と同じ口)。
  時計は engine の遷移 (`engine_freeze_at` / `engine_start_playing`) が書く。
- 映像を要求しない readiness (音楽ビュー) でも、送りの世代なら同じく override を外す。遅れて来た presenter の表示は時計を書かないので、
  確定した位置は変わらない (§5)。
- これで、送りの serial の時計を書くのは engine (UI スレッド、世代の照合済み) だけになる。連打で旧 presenter の書き込みが新しい送りを
  上書きする窓 (Astra r1 P1-4)、`!is_playing()` の確認と engine の Playing の間の窓も無くなる。
- 表示から readiness までの短い窓 (UI の tick 1〜数回) は、override のまま base を指す。§1.1150 で受け入れた窓と同じで、
  マーカーは `current_marker_secs` (表示 PTS) で閉じている。

### 2.3 選べなかった送りは、通常の停止中 seek で base を取り直す

- decoder は、送りの serial を閉じられないとき、時計を書かずに `DecoderEvent::FrameStepUnresolved { epoch, base }` を送る:
  - **候補なし**: 送りの serial で選ばずに映像の EOS に着いた (順送りの末尾。逆送りで直前のフレームを持ったまま EOS に着いた場合も同じ)。
  - **出力の失敗**: 選んだ後に presenter へ渡せなかった (`abort_frame_step_output` の 6 か所、漏れていた GPU の resource pressure の破棄と
    `av_frame_copy_props` の失敗の 2 か所)。
  - **demux の seek の失敗**: 送りの serial の seek が失敗した (decoder.rs:3880-3892 の経路。今は override を外して Flush と `SeekCompleted` を送る)。
  `abort_frame_step_output` の `set_paused_position` は外す。`mark_seek_interrupted` とログは残す。
- `VideoPlayer::drain_engine_events` は、受け取った `FrameStepUnresolved` の epoch が engine の `frame_step_epoch` と一致するときだけ、
  engine へ渡した後 (ロックを外してから) `seek_paused(base)` を呼ぶ。古い世代は捨てる。
  - `seek_paused` は今の「停止を伴う明示の位置指定」の経路で、`clear_frame_step_target`・DSP の取り消し・通常の seek をまとめて行う。
    decoder は Flush で送りの状態 (`frame_step_abort_discard_serial` などの破棄の印) を捨て、通常の規則で base 以上の最初のフレームを出す。
    engine は通常の seek の readiness で Paused になり、その後の Play は通常どおり映像と音声を再開する (Astra r1 P1-2 が閉じる)。
  - 送りの途中で Play が通っていた (autoplay) 場合も、`seek_paused` で停止にそろえる (送りは「一時停止する」操作。何も起きずに止まる)。
  - 取り直しの seek 自身が失敗した場合は、通常の seek の失敗の扱いに任せる (送りの規則は通らないので繰り返さない)。
- engine は `FrameStepUnresolved` で状態を変えない (時計・latch を触らない)。取り直しの seek が世代を進めて、送りの世代はそこで終わる。

### 2.4 開始は公開の前に止める (Astra r1 P2-7)

- `AvClock::request_frame_step_seek` を「serial を進めて override と `frame_step_serial` を立てる」→ 呼び出し側の処理 →「要求を公開する」の形にする
  (今の `request_seek_with_before_publish` と同じ形)。呼び出し側の処理で、`clear_audio_output_buffer()` と、engine のロックの中での
  `handle_frame_step_seek_request(base)` + `apply_internal_continuation(false, Seek)` を済ませる。音声バッファのロックと engine のロックは重ねない。
- `set_paused_position(base)` は `engine_freeze_at(base)` と重なるので外す。
- engine は serial が進んでいるのを見て自分では進めない (actor.rs:744-753)。decoder は公開の後でしか新しい要求を取れない (Astra r1 確認済み)。

### 2.5 egui の `FirstFrameReady` は engine へ直接渡す (Astra r1 P2-6)

- egui の presenter は UI スレッドで動き、engine は同じ `VideoPlayer` の mutex にある。`emit_first_frame_event` は channel を使わず、
  engine のロックを取って `handle_decoder_event(FirstFrameReady)` を呼ぶ。満杯も送り直しの状態も無くなる。
- engine が `SeekCompleted` より先に `FirstFrameReady` を受けても、同じ世代の latch は first_frame を保つ (actor.rs:529-536、Astra r1 確認済み)。
- native は別スレッドなので今の取っておき・送り直しのまま (同じ serial の pending は上書きしない規則は実装担当が確かめる。
  上書きするなら同じ serial の最初の PTS を保つように直す)。

### 2.6 `step_frame` は断る判定を先に

- `discard_playback_start()` と `clear_pending_user_seek()` を、断る判定 (表示待ち・先頭・末尾) の後、受け付けが決まった所
  (§1.1150 の `cancel_dsp_acquisition` と同じ所) へ移す。断った送りは何も変えない。

### 2.7 5 件の閉じ方

1. 長い逆送り: presenter は送りの serial で距離を見ず、engine が readiness で override を外す。送りの途中の Play も同じ。
2. 末尾で候補なし: decoder の候補なし → 通常の停止中 seek で base を取り直す (下の §8 の長い音声の末尾は除く)。
3. 開始の順序: 公開の前に engine が Seeking に入り、presenter は送りの serial の時計を書かない。出力の中止は時計を書かず、base を取り直す。
4. egui の取りこぼし: 直接渡すので落ちない。
5. 断る送り: 判定の後に移す。

### 検討して採らなかった形

- r1 の「presenter が印を見て時計を確定する」: 上のとおり、Playing・次の世代・音楽ビューとの競合が presenter の側に残る。
- `FrameStepUnresolved` で engine を base の Paused にする (r1): Paused になっても decoder はその serial の残りを捨てるので、Play で映像が動かない
  (Astra r1 P1-2)。送りの状態を decoder の中で通常の再生へ戻す処理を足すより、既存の通常の seek で取り直すほうが組み合わせが少ない。
- override の値を選んだ P に差し替える: 解除の口が presenter に残る。
- 0.75 秒の許容を送りだけ広げる・時間で閉じる: 上限が無い・症状パッチ。

### 2.8 override を外すほかの口 (Astra r1 P2-5)

送りが未確定の間に override を外し得る既存の口と、r2 での扱い:
- demux の seek の失敗 (decoder.rs:3880-3892): 送りの serial なら §2.3 の取り直しへ寄せる (`FrameStepUnresolved`)。
- 相対シークの境界 (mod.rs:14479-14485)・通常の seek: 新しい操作で世代が進むので、送りはそこで終わる。
- tick の stuck-seek の保険 (demux を読み切って 1200 ms、mod.rs:15943-15967): 映像の EOS で §2.3 の候補なしが先に閉じる。
  保険は送り以外の seek にも使うので残す。
- 再生中の音声による解除 (audio.rs:4307-4309): 未確定の送りで Playing になるのは映像を待たない readiness (音楽ビュー) だけで、
  §2.2 でその readiness が override を外す。

## 3. 変わる挙動 (リリース済みの挙動への影響)

- 長い逆送り (1 フレームが 0.75 秒を超える動画) が、「シーク中」で止まらずに前のフレームへ移る。
- 末尾で次のフレームが無い送り・出力に失敗した送りは、今のフレームを取り直して止まる (今は Buffering に残り Play が効かない)。
  取り直しは通常の停止中 seek なので、短い「シーク中」が出る。
- 送りの途中で Play を押した場合の時計: 今の native は presenter が Playing の後に時計を Frozen に戻し得る。r2 では engine だけが書くので起きない。
- egui の lane 満杯での取りこぼしで止まらない。
- 先頭・末尾・表示待ちで断った送りが、保留中の ←→ の seek と DSP 取得待ちの再生開始の通知を消さない。
- 遅くなる・できなくなる操作は無い。

## 4. 非同期・複数ウィンドウ

- 変更は 1 つの `VideoPlayer` の decoder・presenter (native・egui)・engine・`step_frame`・`drain_engine_events` に閉じる。viewer context・
  detached の述語・viewport の経路・IPC・Remote には触れない (Remote は送りの入口が無い)。
- 送りの serial の時計と override を確定するのは engine の readiness (UI スレッド、世代の照合) だけ。閉じられない送りは decoder が知らせ、
  UI が通常の seek で取り直す。presenter は送りの serial が未確定の間は表示と通知だけをする。
- 古い世代の `FirstFrameReady`・`FrameStepUnresolved` は engine の世代の照合で捨てる。`frame_step_serial` は新しい送りで上書きされ、
  通常の seek の serial とは一致しない。

## 5. 音楽ビューへの切り替えとの競合 (§1.1151 の外の件、r2 で同時に閉じる)

送りの途中で音楽ビューに替えると、engine は映像を待たない readiness で音声の位置 (base) に止まる (または再生を始める)。
今はその後に presenter が送りのフレームを表示して時計を P で書き、停止なら engine の内部の時計と 1 フレーム食い違い、
再生中なら Audio anchor を Frozen で上書きし得る (Astra §1.1150 r3 P2-3)。
r2 では、その readiness が送りの世代の override を外し (§2.2)、presenter は確定前の送りの serial の時計を書かず、確定後は今の規則
(停止中は `!frame_step_active` で fallback を抑える) なので、遅れて来た表示が時計を書き換えない。**専用の処理なしで閉じる**ので、
別の番号は要らない (統括への提案)。

## 6. テスト

- engine: 送りの世代の readiness (停止・autoplay・映像を要求しない readiness) で override がその世代の分だけ外れる。古い世代では外さない。
  `FrameStepUnresolved` で engine の状態は変わらない。
- presenter (native・egui の両方): 未確定の送りの serial のフレームは、距離によらず時計と override を触らずに表示と通知だけ。
  送りの途中の Play (`frame_step_active` が下りた) でも同じ。確定後・通常の seek は今のまま。送りの後の Play での音声なしの fallback 補正が働く。
- decoder: 長い逆送りで選んだフレームが渡る。EOS で候補なし・出力の失敗 (中止の代表 1 か所と、漏れていた 2 か所)・demux の seek の失敗 →
  時計を書かずに `FrameStepUnresolved(base)`。
- `drain_engine_events`: 今の送りの世代の `FrameStepUnresolved` で `seek_paused(base)` が通常の seek として出る。古い世代では出ない。
  取り直しの後の Play で映像が再開する (engine と decoder の状態で確かめる)。
- 開始の順序: 公開の前の窓 (既存の `request_seek_before_publish_for_test` と同じ形の test seam) で、engine が Seeking、音声バッファのクリア済み。
- egui: `FirstFrameReady` が channel を通らず engine に届く (lane が満杯でも)。
- `step_frame`: 先頭・末尾・表示待ちで断ったとき、`PlaybackStart::AwaitingSuccess` と保留中の ←→ の seek が残る。受け付けたときは今のとおり消す。
- 各テストは修正前に落ちる形にする (修正前でも通る補完のテストはその旨を書く)。

## 7. 文書

- `docs/video-architecture.md` の §1.1150 の節の後に「送りの確定と取り直し (§1.1151)」を足す。
- `docs/next-release-backlog.md` §1.1151 の状態を更新する。

## 8. 割り切りと残件

- **表示の失敗** (native の `present()` の失敗で送りのフレームを捨てる、mod.rs:8014-8017・8194-8197、Astra r1 P1-1): GPU の表示の失敗は
  まれな失敗なので割り切る (ログは既にある)。送りは Buffering に残るが、次の seek (←→・シークバー) で抜けられる。専用の取り直しは足さない。
- **映像より音声が長いファイルの末尾の送り** (Astra r1 P1-3): Buffering 中は音声を消費しないので、音声の取り込みが止まり、demux が
  音声の送信待ちで止まって、映像の EOS (候補なしの判定) に届かないことがある。送りの映像の探索を音声の消費から切り離すのは、demux と
  音声の取り込みの境界を変える大きな設計で、§1.1151 の範囲を超える。r2 では直さず、統括に残件として報告する
  (今と同じく Buffering に残り、次の seek で抜けられる)。
- まれな失敗 (出力の失敗・demux の失敗) は、ログ + 通常の seek での取り直しで足りる。再試行は足さない (CLAUDE.md の既定)。
