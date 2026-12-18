# §1.1151 フレーム送りの既存の不具合 5 件 — 設計

- 状態: 設計 r6 (2026-12-18、r5 で範囲を 5 件の原因の直しに絞り、r6 で Astra r5 の P2・P3 を直した。Astra r6 ACCEPT、P3 2 点を反映)。実装前に Astra の独立設計レビューを受ける。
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

## 2. 方針 (r5): 5 件それぞれの原因だけをその場で直す

### 経緯 (r1〜r4)

r1〜r4 では「送り 1 回の終わり方を 1 つの持ち主にまとめる」形を目指した。presenter が時計を書く口・native の通知の取っておき・
最初の表示の判定・override の CAS など、送りの外にも共通の既存の作りまで組み替えることになり、Astra の各回で別の組み合わせの P1 が
出続けた (r1: presenter の時計の競合、r2: 破棄の期間の延長・取り直しが後の操作を消す、r3: 失敗の後の先読みの強制表示、
r4: 初期世代 0・連打の基準位置)。CLAUDE.md の「状態の組み合わせを減らす」「まれな失敗は割り切る」に従い、r5 では範囲を
**5 件の原因の直し**に絞り、送りの外にも共通の作りは今のまま残す (残件は §8 で統括に報告する)。

### 2.1 長い逆送り: 送りの serial の選んだフレームでは距離を見ずに override を外す

- `AvClock` に「今の送りの serial」`frame_step_serial` (atomic 1 つ、未設定の値は初期 serial 0 と区別できる値にする) を置き、
  `request_frame_step_seek` で serial を進めたときに同じ値を書く。通常の seek は書かない。
- 判定は **そのフレームの serial** を引数に取り、「override が立っていて (`is_seeking()`)、そのフレームの serial が今の override の serial で、かつ送りの serial」
  のときだけ真にする (解除は target の値だけを消して override の serial を残すので、`is_seeking()` が要る。Astra r6 P3-1)
  (`is_pending_frame_step(serial)`)。送り A の表示の処理中に通常の seek B が始まった場合、A のフレームは B の override の serial と
  一致しないので偽 (Astra r5 P2-1)。
- presenter の送りの解除の分岐 (native mod.rs:7236-7241、egui mod.rs:16355-16358・16418-16425) を次の 2 つに分ける:
  - **今の規則で解除できる場合** (距離の判定が真、native は `(frame_step_active || !is_playing)`、egui は `frame_step_active`): 今のまま
    (`set_paused_position(P)` と解除)。
  - **今の規則では解除できず、上の判定が真の場合** (長い逆送りで距離の判定が偽、egui で送りの途中の Play で `frame_step_active` が下りた):
    **override の解除だけをして、時計は書かない**。時計は §1.1150 の readiness が P (停止) または max(P, 音声) (autoplay) にする。
    新しく Frozen を書く経路を増やさない (音楽ビューに替えた後の遅い表示で時計が数秒戻る経路を作らない、Astra r5 P2-2)。
- 送りの serial では decoder が選んだ 1 枚だけが override 中に渡る (選ぶ前は Skip、選んだ後は pending で破棄) ので、そのフレームは
  定義上その送りの結果。通常の seek・再生のフレームと、停止中の fallback を抑える `!frame_step_active` は今のまま。

### 2.2 末尾で候補なし・出力の失敗: decoder の 1 つの関数で閉じる

- **候補なし** (送りの serial で選ばずに映像の EOS に着いた。順送りの末尾。逆送りで直前のフレームを持ったまま着いた場合も) と
  **出力の失敗** (選んだ後に presenter へ渡せなかった: `abort_frame_step_output` の 6 か所、漏れていた GPU の resource pressure の破棄
  decoder.rs:5854-5907 と `av_frame_copy_props` の失敗 5950-5954 の 2 か所) を、decoder の同じ 1 つの関数で閉じる:
  1. 時計は書かない (`abort_frame_step_output` の `set_paused_position` を外す。表示していない PTS を書かない = 項目 3 の後半)。ログは残す。
     出力の失敗では `mark_seek_interrupted` と、その serial の残りを捨てる印 (`frame_step_abort_discard_serial`) を今のとおり立てる
     (失敗の後の先読みのフレームを表示しない。Astra r3 P1-1 の経路を今のまま塞ぐ)。
  2. その serial の override を外す (今の `abort_frame_step_output` と同じ)。
  3. `DecoderEvent::FrameStepUnresolved { epoch: serial, base }` を、decoder の既存の cancel に応じる配送 (decoder.rs:1667-1685) で送る (満杯で捨てない)。
- engine は `frame_step_epoch == Some(epoch)` のときだけ、latch に `first_frame = true`・`first_frame_pts = Some(base)` を入れて
  `try_transition_from_buffering` を呼ぶ (停止なら base、autoplay なら max(base, 音声))。それ以外 (古い世代・送りの世代が外れた後) は捨てる。
  - 出力の失敗の後は、その serial の後続のフレームが無い (破棄) ので `FirstFrameReady` で base が上書きされることは無い。候補なしは EOS の後なので後続が無い。
- これで engine は Buffering に残らず、Play が効く。
  - 候補なし: 映像は EOS なので、Play は音声の続き (音声が映像より長いファイル) か EOF に進む。末尾の通常の再生と同じ。
  - 出力の失敗: Play で音声は進むが、映像は残りを捨てるので次の seek まで止まったまま。出力の失敗 (HW 転送・swscale・GPU の資源・満杯) は
    まれな失敗なので割り切る (ログ + 次の seek で抜けられる。CLAUDE.md の既定)。今は Play そのものが効かないので悪くならない。

### 2.3 送りの開始: 公開の前に engine を Seeking にする (r2・r3 で確認済み)

- `request_frame_step_seek` を「serial を進めて override と `frame_step_serial` を立てる」→ 呼び出し側の処理 →「要求を公開する」の形にする
  (今の `request_seek_with_before_publish` と同じ形)。呼び出し側の処理で、`clear_audio_output_buffer()` と、engine のロックの中での
  `handle_frame_step_seek_request(base)` + `apply_internal_continuation(false, Seek)` を済ませる。音声バッファのロックと engine のロックは重ねない。
- `set_paused_position(base)` は `engine_freeze_at(base)` と重なるので外す。
- engine は serial が進んでいるのを見て自分では進めない (actor.rs:744-753)。decoder は公開の後でしか新しい要求を取れない。

### 2.4 egui の `FirstFrameReady` は engine へ直接渡す (r2・r3 で確認済み)

- egui の presenter は UI スレッドで動き、engine は同じ `VideoPlayer` の mutex にある。`emit_first_frame_event` は channel を使わず、
  engine のロックを取って `handle_decoder_event(FirstFrameReady)` を呼ぶ。満杯での取りこぼしが無くなる。
- engine が `SeekCompleted` より先に `FirstFrameReady` を受けても、同じ世代の latch は first_frame を保つ (actor.rs:529-536)。
- native の取っておき・送り直しは今のまま (§8)。

### 2.5 `step_frame` は断る判定を先に

- `discard_playback_start()` と `clear_pending_user_seek()` を、断る判定 (表示待ち・先頭・末尾) の後、受け付けが決まった所
  (§1.1150 の `cancel_dsp_acquisition` と同じ所) へ移す。断った送りは何も変えない。

### 検討して採らなかった形

- r1〜r4 の「終わり方の持ち主を 1 つにする」形: 上の経緯のとおり、送りの外にも共通の作りまで組み替えることになり、範囲を超える。
- override の値を選んだ P に差し替える: egui の送りの途中の Play の件が残り、解除の口も増える。
- 0.75 秒の許容を送りだけ広げる・時間で閉じる: 上限が無い・症状パッチ。
- 出力の失敗の後に残りを捨てず、Play で続きを出す: 失敗の後の先読みが停止中に表示され得る (Astra r3 P1-1)。防ぐには最初の表示の判定の
  組み替えが要る (r4 で範囲を超えた)。
- 閉じられない送りを `seek_paused(base)` で取り直す (r2): 後から来た操作を消し、末尾では前のフレームへ戻り得る。

## 3. 変わる挙動 (リリース済みの挙動への影響)

- 長い逆送り (1 フレームが 0.75 秒を超える動画) が、「シーク中」で止まらずに前のフレームへ移る。egui で送りの途中に Play した場合も同じ。
  このとき時計は readiness で、停止なら P、送りの途中に Play していたら max(P, 音声) (長い逆送りでは通常 base 側) になる
  (表示から readiness までの tick 1〜数回は base)。
- 末尾で次のフレームが無い送り・出力に失敗した送りは、今のフレームのまま止まる (今は Buffering に残り Play が効かない)。
- egui の lane 満杯での取りこぼしで止まらない。
- 先頭・末尾・表示待ちで断った送りが、保留中の ←→ の seek と DSP 取得待ちの再生開始の通知を消さない。
- 遅くなる・できなくなる操作は無い。

## 4. 非同期・複数ウィンドウ

- 変更は 1 つの `VideoPlayer` の decoder・presenter (native・egui)・engine・`AvClock`・`step_frame` に閉じる。viewer context・
  detached の述語・viewport の経路・IPC・Remote には触れない (Remote は送りの入口が無い)。
- 送りの serial の判定はフレームの serial で行う。新しい seek の後の古いフレームは今の世代の照合で捨てる規則のまま。
- `FrameStepUnresolved` は engine の世代の照合で古いものを捨てる。override の解除は今の serial 照合のまま (§8 の CAS の既存の制約)。

## 5. 音楽ビューへの切り替えとの競合 (§1.1151 の外、統括への提案)

送りの途中で音楽ビューに替えると、engine は映像を待たない readiness で音声の位置 (base) に止まる (または再生を始める)。その後に
presenter が送りのフレームを表示して時計を P で書くので、停止なら engine の内部の時計と食い違い、再生中なら Audio anchor を
Frozen で上書きし得る (Astra §1.1150 r3 P2-3)。原因は「presenter が送りの時計を書き、engine の確定と競合する」ことで、§8 の
native の送りの途中の Play の件と同じ根。r1〜r4 で見たとおり、直すには時計を書く口を engine に寄せる組み替えが要る。
**提案: §8 の「presenter の時計の書き込みの競合」と 1 つの番号にまとめて、v6.4 の後に設計し直す** (音楽ビューには送りの入口が無く、
送りの途中 (表示までの間) に切り替えた場合に限られ、次の seek で揃う)。

## 6. テスト

- presenter (native・egui の両方): 送りの serial の選んだフレームが base より 0.75 秒を超えて前でも、override を外す (時計は書かず、
  readiness で P、autoplay なら max(P, 音声) になる)。egui で送りの途中に Play (`frame_step_active` が下りた) しても同じ。送りの表示の処理中に通常の
  seek が始まったら、旧い送りのフレームは**距離を免除する分岐で**新しい seek の override も時計も触らない (今の距離の判定を通る分岐の競合は §8 の残件)。
  override を外した後の同じ serial の再生フレーム (音声なし) は通常の fallback 補正に入る。送りの serial でないフレームは今の距離の判定のまま。
- decoder: 選んだ時点で `frame_step_decode` を捨てても、失敗の通知に使う base を引き継げる (Astra r5 確認、decoder.rs:5264-5270・6052-6063)。
  候補なし (EOS)・出力の失敗 (中止の代表 1 か所と、漏れていた 2 か所) で、時計を書かず、override を外し、`FrameStepUnresolved(base)`
  を送る。満杯でも捨てない。出力の失敗では残りを捨てる印を今のとおり立てる。
- engine: `FrameStepUnresolved` で、停止なら base で Paused、autoplay なら max(base, 音声)。古い世代・送りの世代が外れた後では無視。
  その後の Play が効く (Playing に入る)。
- 開始の順序: 公開の前の窓 (既存の `request_seek_before_publish_for_test` と同じ形の test seam) で、engine が Seeking、音声バッファのクリア済み。
- egui: `FirstFrameReady` が channel を通らず engine に届く (lane が満杯でも)。
- `step_frame`: 先頭・末尾・表示待ちで断ったとき、`PlaybackStart::AwaitingSuccess` と保留中の ←→ の seek が残る。受け付けたときは今のとおり消す。
- 各テストは修正前に落ちる形にする (修正前でも通る補完のテストはその旨を書く)。

## 7. 文書

- `docs/video-architecture.md` の §1.1150 の節の後に「送りの既存の不具合の直し (§1.1151)」を足す。
- `docs/next-release-backlog.md` §1.1151 の状態を更新する。

## 8. 割り切りと残件 (統括へ報告)

r5 で直さず、今のまま残すもの。どれもリリース済みの版にあり、r5 で悪くならない。

- **presenter が送りの時計を書くことの競合**: native で送りの途中に Play すると、engine が Playing にした後で presenter が時計を Frozen に
  戻し得る (Astra r1 P1-4。`!is_playing()` の確認と書き込みの間)。連打で旧い表示の書き込みが次の送りの時計を書く窓もある。§5 の音楽ビューも同じ根。
  直すには、送りの世代の時計を engine だけが書く形への組み替え (r2〜r4 で検討) が要る。v6.4 の後の番号を提案。
- **native の `FirstFrameReady` の取っておき**: 同じ世代の保留中に新しい PTS で送り直し・代入し、送れるまで後続を強制表示し得る
  (mod.rs:7223-7232・11227-11228、Astra r2 P2-7・r3 P1-2)。送りに限らない既存の作り。上と一緒に扱うのがよい。
- **demux の seek の失敗・表示の失敗**: 送りの serial でも今のまま (まれな失敗。次の seek で抜けられる)。
- **出力の失敗の後の Play** (§2.2): まれな失敗の割り切り。音声ありでは映像が次の seek まで止まったまま。音声なしでは、残りを捨てる処理が
  pacing・停止の park より前にある (decoder.rs:5252-5255) ので残りを実時間より速く読み切り、Play の後すぐ EOF・ループへ進み得る
  (mod.rs:16029-16060・16268-16304、Astra r5 P3)。復旧の仕組みは足さない。
- **override の解除の CAS** (clock.rs:1283-1304): serial の照合の後に target の値だけを CAS するので、同じ target の新しい seek を旧い解除が
  消し得る。通常の seek にも共通の既存の作り。
- **音声の取り込みが止まって映像の EOS や次のフレームに届かない送り** (Astra r1 P1-3): 映像より音声が長いファイルの末尾や、次の映像まで
  長い VFR 区間では、Buffering 中は音声を消費しないので demux が音声の送信待ちで止まり得る。demux と音声の取り込みの境界を変える大きな設計。
