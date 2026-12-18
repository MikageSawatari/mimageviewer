# §1.1151 フレーム送りの既存の不具合 5 件 — 設計

- 状態: 設計 r1 (2026-12-18)。実装前に Astra の独立設計レビューを受ける。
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
   presenter は `pts_clears_seek_override(P, now = base)` (P が base の 0.75 秒以内) のときだけ解除する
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

## 2. 方針: 送り 1 回の終わり方を 1 つに決める

**送りの要求 (serial) は、decoder が次のどれか 1 つで必ず閉じる。** presenter と engine は、その結果に従うだけにする。

| 終わり方 | 決める所 | 時計 (AvClock) | override | engine |
| --- | --- | --- | --- | --- |
| **選んだ (Selected)** | decoder がフレームを選び、印を付けて presenter へ渡す | presenter が表示したとき P で止める | presenter が表示したとき、その serial を解除 (距離を見ない) | presenter の `FirstFrameReady(P)` → readiness で P (§1.1150) |
| **候補なし (NoFrame)** | decoder が EOS まで選べなかった | 書かない (engine が開始時に base で止めたまま) | decoder が解除 | decoder の `FrameStepUnresolved { epoch, pts: base }` → readiness で base |
| **出力の失敗 (Failed)** | 選んだ後、presenter へ渡せなかった (中止 6 か所 + 漏れ 2 か所) | 書かない | decoder が解除 | 同上 (`FrameStepUnresolved`) |

これで 5 件が次のように閉じる。

1. → **選んだフレームに印。** decoder は選んだフレームに「この serial の送りの結果」の印を付ける (フレームの型に bool を 1 つ足す。CPU・GPU の両方)。
   presenter (native・egui とも同じ規則) は、印のあるフレームを表示したら、override がその serial のものなら解除し、
   時計が再生中でなければ `set_paused_position(P)` する。`pts_clears_seek_override` の距離も `frame_step_active` も見ない。
   - 時計が再生中のとき (音楽ビューへの切り替えで、映像を待たない readiness が先に Playing にした場合だけ。下の §5) は、時計を書かずに解除だけする
     (再生中の Audio anchor を Frozen で上書きして時計が止まるのを防ぐ)。
   - 印の無いフレームの扱い (通常の seek・再生) は変えない。送りの serial では、選ぶ前のフレームは Skip、選んだ後は override が外れるまで
     pending で捨てるので、override が立っている間に presenter に来るのは印のある 1 枚だけ (外れた後に来るフレームは今の規則のまま)。
     今の `frame_step_active` による解除の分岐は、印の規則に置き換える (実装担当が、置き換えで通常の seek の解除が変わらないことを確かめる)。
     停止中の fallback anchor を抑える `!frame_step_active` の条件はそのまま残す。
   - 送りの途中の Play も同じ規則で閉じる (`frame_step_active` を見ないので、egui の音声待ちの分岐に回らない)。
2. → **EOS で候補なし。** decoder は送りの serial で EOS に着いて選んでいなければ NoFrame で閉じる。逆送りで「base より前」を持ったまま
   EOS に着いた場合も NoFrame にする (base は表示中のフレームなので、通常は base 以上のフレームが必ず来る。来ないのは base が
   表示中のフレームでない例外の場合だけで、その送りは何もしない)。末尾の受け付けの判定 (平均 fps) は変えない。
   断るべき送りを受け付けても、すぐ NoFrame で閉じて base のまま止まる。
3. → **開始は公開の前に止める。中止は時計を書かない。**
   - `AvClock` に「serial を進めて override を立てる」と「要求を公開する」の間で呼び出し側の処理を挟む入口を作り
     (今の `request_seek_with_before_publish` と同じ形、送り用)、`set_paused_position(base)` と engine の `handle_frame_step_seek_request(base)`
     (`transition_to_seeking(base)`) を公開の前に済ませる。engine は serial が進んでいるのを見て自分では進めない (actor.rs:744-753) ので、世代は今と同じ。
     decoder は公開の後でしか動けないので、presenter の P を開始処理が上書きする順序が無くなる。
   - `abort_frame_step_output` は時計を書かない (`set_paused_position` を外す) で、Failed の閉じ方 (override の解除 + `FrameStepUnresolved`) に寄せる。
     `mark_seek_interrupted` は今のまま呼ぶ。漏れていた 2 か所 (GPU の resource pressure の破棄、`av_frame_copy_props` の失敗) も同じ関数を通す。
4. → **egui も送り直す。** egui の `FirstFrameReady` の送信を native と同じ規則にする: 満杯なら取っておき、次の tick で送り直す。
   送れたとき (または相手が居ないとき) だけ「送った」印を付ける。世代が変わったら捨てる。native と egui で同じ helper を使えるなら使う。
5. → **断る判定を先に。** `step_frame` の `discard_playback_start()` と `clear_pending_user_seek()` を、断る判定 (表示待ち・先頭・末尾) の後、
   受け付けが決まった所 (§1.1150 の `cancel_dsp_acquisition` と同じ所) へ移す。断った送りは何も変えない。

### engine の `FrameStepUnresolved`

- `DecoderEvent::FrameStepUnresolved { epoch, pts }` を足す。engine は `frame_step_epoch == Some(epoch)` のときだけ受け取り
  (古い世代・送り以外の世代は捨てる)、latch に `first_frame = true`、`first_frame_pts = Some(pts)` を入れて `try_transition_from_buffering` を呼ぶ。
  あとは `FirstFrameReady` と同じ (停止なら pts、autoplay なら max(pts, 音声))。音声の readiness は今のとおり待つ。
- `FirstFrameReady` そのものを decoder から送る形も考えたが、「表示した」という意味と混ざり、送り以外の世代で誤って効く余地が残るので別の型にする。
- decoder は `engine_event_tx` を既に持っている (`run_video_decode`、decoder.rs:4501)。送信が満杯のときは、decoder の既存の
  `SeekCompleted` の送り直しと同じ扱いにする (捨てない)。

### 検討して採らなかった形

- override の値を、decoder が選んだ時点で P に差し替える (retarget): 長い逆送りは直るが、送りの途中の Play で egui が音声待ちの分岐に回る件が残り、
  presenter の解除の規則も 2 通りのままになる。印の形なら解除の規則が「印のあるフレームを表示したら解除」1 つになる。
- 0.75 秒の許容を送りだけ広げる: 上限が無いので、どこまで広げても長い区間で同じことが起きる。
- engine 側で「送りの世代で一定時間 readiness が来なければ Paused にする」: 時間で閉じる形は根本原因を残す (CLAUDE.md の症状パッチ)。
- 逆送りの EOS で持っていた直前のフレームを出す: 起きるのは base が表示中のフレームでない例外の場合だけで、出力の経路を EOS の後に通す
  組み合わせが増える。NoFrame (何もしない) で十分。
- 開始の順序を、presenter 側で「engine が Seeking に入るまで時計を書かない」と待たせる: 待ちの状態が増える。公開の前に済ませれば待ちは要らない。

## 3. 変わる挙動 (リリース済みの挙動への影響)

- 長い逆送り (1 フレームが 0.75 秒を超える動画) が、「シーク中」で止まらずに前のフレームへ移る。
- 末尾で次のフレームが無い送り・出力に失敗した送りは、何も起きずに今のフレームで止まる (今は Buffering に残り Play が効かない)。
- egui の lane 満杯での取りこぼしで止まらない。
- 先頭・末尾・表示待ちで断った送りが、保留中の ←→ の seek と DSP 取得待ちの再生開始の通知を消さない。
- 遅くなる・できなくなる操作は無い。

## 4. 非同期・複数ウィンドウ

- 変更は 1 つの `VideoPlayer` の decoder・presenter (native・egui)・engine・`step_frame` に閉じる。viewer context・detached の述語・
  viewport の経路・IPC・Remote には触れない (Remote は送りの入口が無い)。
- 終わり方の決め手は decoder の 1 か所 (選んだ・EOS・出力の失敗)。presenter は印に、engine は世代の一致に従う。
  同じ serial の終わり方は 1 回だけ (decoder は閉じた後、その serial の残りのフレームを今のとおり捨てる)。
- 新しい seek が来たら、古い serial の印・`FrameStepUnresolved` は、presenter の override の serial 照合 (CAS) と engine の世代の照合で捨てられる。

## 5. 音楽ビューへの切り替えとの競合 (§1.1151 の外、統括への提案)

送りの途中で音楽ビューに替えると、engine は映像を待たない readiness で音声の位置 (base) に止まる (または再生を始める)。その後に
presenter が送りのフレームを表示すると、今は時計を P で止める。

- 再生を始めていた場合: 今は Audio anchor を Frozen で上書きして時計が止まり得る。**本設計の §2 の 1 (時計が再生中なら書かない) で閉じる。**
- 止まっていた場合: AvClock は P、engine の内部の時計は base で 1 フレーム食い違い、次の Play は base から。音楽ビューは映像を出さず、
  送りの入口も無い。次の seek で揃う。
- 提案: 止まっていた場合は割り切る (送りから数十 ms 以内に音楽ビューへ替えたときだけ、1 フレーム分。直すなら「表示の切り替えで送りを閉じる」
  専用の処理が要り、組み合わせが増える)。番号は取らず、§1.1151 の設計書のこの節に残す。

## 6. テスト

- decoder: 長い逆送り (直前のフレームが base の 0.75 秒より前) で選んだフレームに印が付く。EOS で候補なし → override の解除と
  `FrameStepUnresolved(base)`。出力の失敗 (中止の代表 1 か所と、漏れていた 2 か所) → 時計を書かず、解除と `FrameStepUnresolved(base)`。
- presenter (native・egui の両方): 印のあるフレームは距離によらず解除して P で止める。送りの途中の Play (`frame_step_active` が下りた) でも同じ。
  時計が再生中なら書かずに解除だけ。印の無いフレームは今のまま。
- engine: `FrameStepUnresolved` で、停止なら base で Paused、autoplay なら max(base, 音声)。古い世代・送り以外の世代では無視。
- 開始の順序: 公開の前に `set_paused_position(base)` と engine の Seeking が済んでいる (公開の前の窓を test seam で確かめる。
  既存の `request_seek_before_publish_for_test` と同じ形)。
- egui: 満杯で取っておき、次の tick で送り直す。世代が変わったら捨てる。
- `step_frame`: 先頭・末尾・表示待ちで断ったとき、`PlaybackStart::AwaitingSuccess` と保留中の ←→ の seek が残る。受け付けたときは今のとおり消す。
- 各テストは修正前に落ちる形にする。

## 7. 文書

- `docs/video-architecture.md` の §1.1150 の節の後に「送りの終わり方 (§1.1151)」を足す。
- `docs/next-release-backlog.md` §1.1151 の状態を更新する。

## 8. 割り切り

- まれな失敗 (出力の失敗・lane 満杯) は、上の閉じ方 (ログ + 今のフレームで止まる) で足りる。再試行は足さない (CLAUDE.md の既定)。
- tick の stuck-seek の保険 (demux を読み切って 1200 ms) は今のまま残す (送り以外の seek にも使う)。
