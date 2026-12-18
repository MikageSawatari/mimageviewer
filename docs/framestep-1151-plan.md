# §1.1151 フレーム送りの既存の不具合 5 件 — 設計

- 状態: 設計 r4 (2026-12-18、Astra r3 REVISE を受けて §2.1・2.2・2.4・2.7・§5・§8 を直した)。実装前に Astra の独立設計レビューを受ける。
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

## 2. 方針 (r3、r4 で補った): 時計を書くのは engine だけ、override を外すのは表示 (または decoder の終わり) だけ

r1 は presenter が時計を書いて競合が残り (Astra r1 P1-4)、r2 は override を engine の readiness まで残して、その間に decoder が
再開用のフレームを捨てる退行を作った (Astra r2 P1-1)。r2 の「閉じられない送りは `seek_paused` で取り直す」は、後から来た Play などを
消し (r2 P1-3)、末尾では前のフレームへ戻り得た (r2 P1-2)。r3 では役割を次の 2 つに分ける。

- **時計 (AvClock の停止位置・再生の anchor)**: 送りの世代では engine だけが書く (readiness と、その後の Play)。presenter と decoder は書かない。
- **override**: 今のとおり「選んだフレームを表示したとき」に presenter が外す。距離の判定はしない。選べなかったときは decoder が外す。

「未確定の送り」は「override が立っていて、その serial が今の送りの serial」と定義する。状態は `AvClock` の `frame_step_serial` (atomic 1 つ) だけ足す。

### 2.1 送りの serial を覚える

- `AvClock::request_frame_step_seek` は、serial を進めたときに `frame_step_serial` へ同じ値を書く。通常の seek は書かない
  (通常の seek の serial は送りの serial と一致しないので照合で区別できる)。
- 未確定の送り = `is_seeking()` かつ override の serial == `frame_step_serial`。これを返す述語を `AvClock` に 1 つ置き、下の全部がそれを使う。
- **r4: 世代ごとの「最初の表示が済んだ」印** (`first_display_serial`、`AvClock` の atomic 1 つ、`fetch_max`)。送りに限らず全部の seek の世代で使う。
  - 立てるのは 2 か所だけ: presenter が その世代の最初のフレームを表示したとき、と §2.4 の閉じる関数。
  - presenter の「最初の表示を待っている」(native の `waiting_for_first_frame`・強制表示 mod.rs:11227-11228・5191-5201・frame_selection.rs:75-79、
    egui の同じ判定) と「最初のフレームの通知の対象」は、この印だけで決める (印が今の serial 未満なら待っている)。
    今の native は「通知を送れた」(`first_frame_event_last_epoch`) で決めているので、通知が満杯で保留中の間も後続のフレームを強制表示して
    置き換える (Astra r3 P1-2)。r4 では「表示した」と「通知を届けた」を分け、通知の保留・送り直しは配送だけの状態にする (§2.7)。
  - 閉じる関数が印を立てた後に decoder が出すフレーム (出力の失敗の後の先読み・demux の失敗の後の入力) は、印が立っているので
    強制表示も最初の通知の対象にもならない (Astra r3 P1-1)。後続は通常の停止・再生の規則 (停止中は表示しない、Play で続きを表示) に従う。
    decoder は印を立ててからそれらのフレームを channel に流すので、presenter が受け取った時点で印は見えている (channel の前後関係)。
- 述語と印の判定は、どれも**そのフレームの serial を引数に取る** (今の `frame_step_serial` や今の seek serial と取り違えない)。
  古い世代のフレームは今の世代の照合 (mod.rs:7735 など) で捨てる規則のまま。古い世代のフレームが「送りでない」と見なされて時計を書く経路が無いことを
  実装担当が確かめる (Astra r3 P2-3)。

### 2.2 presenter (native・egui とも同じ規則)

- 未確定の送りの serial のフレームを表示したら、その serial の override を外す (`clear_seek_target_override(serial)`)。
  **時計は書かない** (`set_paused_position` も `set_fallback_anchor` もしない)。`pts_clears_seek_override` の距離も `frame_step_active` も見ない。
  通知 (`FirstFrameReady(P)`) は今のとおり。
- 今の送り専用の分岐 (native の `(frame_step_active || !is_playing)` の中の送りの分、egui の `if is_seeking && frame_step_active`) はこの規則で置き換える。
  通常の seek・再生のフレーム、確定後の同じ serial のフレームは今の規則のまま。停止中の fallback を抑える `!frame_step_active` も残す
  (送りの後の Play で下りると、音声なしの再生の fallback 補正が今のとおり働く)。
- これで長い逆送り (1) が閉じ、送りの途中の Play で egui が音声待ちに回る件も消える。presenter が時計を書かないので、Playing の後に
  Frozen へ戻す・連打で旧い表示が新しい送りの時計を書く窓 (Astra r1 P1-4) も無い。
- native は、override の解除と最初の表示の印を、表示の番号 (`displayed_frame_seq`) を進める**前**に済ませる (今は番号を進めた後に解除する、
  mod.rs:7218-7241)。`step_frame` は番号が進むまで次の送りを受け付けない (表示待ち) ので、同じ target の次の送りの override を旧い解除が
  消す窓 (clock.rs:1283-1304 の CAS は target の値だけを見る、Astra r3 P2-3) が送りでは無くなる。egui は UI スレッドで送りと同じ所にいるので窓は無い。
  CAS 自体の作り (serial と target が別の atomic) は通常の seek にも共通の既存の作りで、変えない。
- override を外す時点は今と同じ (表示した直後) なので、decoder が後続を捨てる期間は延びない (Astra r2 P1-1 を作らない)。
- 表示から engine の readiness までの短い窓 (UI の tick 1〜数回) は、時計は engine が凍結した base を指す (§1.1150 で受け入れた窓と同じ。
  マーカーは `current_marker_secs` の表示 PTS で閉じている)。

### 2.3 engine

- readiness は §1.1150 のまま (停止なら `FirstFrameReady` の P、autoplay なら max(P, 音声))。engine の遷移 (`engine_freeze_at` / `engine_start_playing`) が時計を書く。
- `DecoderEvent::FrameStepUnresolved { epoch, base }` を足す。`frame_step_epoch == Some(epoch)` のときだけ、latch に `first_frame = true`・
  `first_frame_pts = Some(base)` を入れて `try_transition_from_buffering` を呼ぶ (停止なら base、autoplay なら max(base, 音声))。
  それ以外 (古い世代・送りの世代が Playing で外れた後) は捨てる。

### 2.4 選べなかった送り・渡せなかった送りを閉じる (1 つの関数)

- **候補なし** (送りの serial で選ばずに映像の EOS に着いた。順送りの末尾。逆送りで直前のフレームを持ったまま着いた場合も) と
  **出力の失敗** (選んだ後に presenter へ渡せなかった: `abort_frame_step_output` の 6 か所、漏れていた GPU の resource pressure の破棄と
  `av_frame_copy_props` の失敗の 2 か所) と、r4 で足した **demux の seek の失敗** (decoder.rs:3880-3892、送りの serial のとき) と **表示の失敗** (native の `present()` の失敗で
  送りのフレームを捨てる、mod.rs:8014-8017・8194-8197・11440-11444。presenter が呼ぶ) を、同じ 1 つの関数で閉じる:
  0. その世代の最初の表示の印 (§2.1) を立てる (これが先。下の 2 で override を外すと後続が流れ始めるため)。
  1. 時計は書かない (`abort_frame_step_output` の `set_paused_position` を外す)。ログは残す。出力の失敗では `mark_seek_interrupted` も今のとおり。
  2. その serial の override を外す。
  3. 送りの選択を終える (`frame_step_decode` などの送りの状態を捨てる)。**その serial の残りを捨てる印 (`frame_step_abort_discard_serial`) は立てない**。
     後続のフレームは通常の停止・再生の規則に戻る (停止中は今の park、Play で base の後から再開。Astra r1 P1-2 を取り直しなしで閉じる)。
     実装担当は、印を立てないと表示を誤る経路が無いかを確かめ、あれば設計担当へ返す。
  4. `FrameStepUnresolved { epoch: serial, base }` を、失わない配送で engine へ送る (decoder の既存の終端通知の送り方、
     decoder.rs:1667-1685 の cancel に応じる `send_timeout` の繰り返しと同じ扱い。満杯で捨てない)。
- 関数は `AvClock` と engine の送り口だけを使い、decoder・demux・presenter のどのスレッドからも呼べる形にする。3 は decoder が呼ぶときだけ
  (demux と presenter が呼ぶときは decoder の送りの状態を触らない。decoder は override が外れたのを見て、今の pending の破棄をやめる)。
- 候補なしでは engine は base で止まり、表示は base のフレームのまま (r2 の取り直しのように前のフレームへ戻ることは無い)。その後の Play は
  映像が EOS なので音声の続き (音声が映像より長いファイル) か EOF に進む。末尾の通常の再生と同じ。
- demux の seek の失敗は、今の override の解除の代わりに上の関数で閉じる (その後の Flush と `SeekCompleted` は今のまま流れるが、
  印が立っているので後続は送りの結果として扱われない。Astra r3 P2-4)。

### 2.5 override を外すほかの口 (Astra r2 P1-4)

- 相対シークの境界 (AtStart/AtEnd、mod.rs:14440-14459・14479-14485) と tick の stuck-seek の保険 (mod.rs:15943-15967) は、
  **未確定の送りの serial の override を外さない** (§2.1 の述語で判定)。送りは表示か decoder の終わり (§2.4) で必ず閉じるので、時間や境界で
  外す必要が無い。送り以外の seek への働きは変えない。
- 再生中の音声による解除 (audio.rs:4307-4309) は今のまま (未確定の送りで Playing になるのは映像を待たない readiness だけ。§5)。

### 2.6 開始は公開の前に止める (Astra r1 P2-7、r2 で確認済み)

- `request_frame_step_seek` を「serial を進めて override と `frame_step_serial` を立てる」→ 呼び出し側の処理 →「要求を公開する」の形にする
  (今の `request_seek_with_before_publish` と同じ形)。呼び出し側の処理で、`clear_audio_output_buffer()` と、engine のロックの中での
  `handle_frame_step_seek_request(base)` + `apply_internal_continuation(false, Seek)` を済ませる。音声バッファのロックと engine のロックは重ねない。
- `set_paused_position(base)` は `engine_freeze_at(base)` と重なるので外す。

### 2.7 `FirstFrameReady` の配送

- egui: UI スレッドなので channel を使わず、engine のロックを取って `handle_decoder_event(FirstFrameReady)` を直接呼ぶ (Astra r2 確認済み)。
- native: 取っておきは配送だけの状態にする (表示の待ちは §2.1 の印で決める)。同じ serial の最初の PTS を保つように直す (今は同じ epoch の pending 中に新しい PTS で送り・代入する、mod.rs:7223-7232。
  Astra r2 P2-7。`HeadlessReadyState::observe` (mod.rs:4801-4808) と同じ規則)。

### 2.8 `step_frame` は断る判定を先に

- `discard_playback_start()` と `clear_pending_user_seek()` を、断る判定 (表示待ち・先頭・末尾) の後、受け付けが決まった所
  (§1.1150 の `cancel_dsp_acquisition` と同じ所) へ移す。断った送りは何も変えない。

### 2.9 5 件の閉じ方

1. 長い逆送り: 表示で距離を見ずに override を外す。時計は engine。
2. 末尾で候補なし: decoder が閉じ、engine が base で止める (§8 の音声待ちの場合を除く)。
3. 開始の順序: 公開の前に engine が Seeking に入る。出力の中止は時計を書かず、§2.4 で閉じる。
4. egui の取りこぼし: 直接渡す。native の取っておきも最初の PTS を保つ。
5. 断る送り: 判定の後に移す。

### 検討して採らなかった形

- r1: presenter が印を見て時計を確定する → 時計を書く口が presenter に残る。
- r2: engine が readiness で override を外し、閉じられない送りは `seek_paused` で取り直す → 破棄の期間が延びる、後の操作を消す、前のフレームへ戻る。
- 出力の失敗の後も残りを捨て、Play のときに取り直す → 取り直しの状態と、後の操作との順序が増える。
- override の値を P に差し替える・許容を広げる・時間で閉じる → 解除の口が 2 通りのまま / 上限が無い / 症状パッチ。

## 3. 変わる挙動 (リリース済みの挙動への影響)

- 長い逆送り (1 フレームが 0.75 秒を超える動画) が、「シーク中」で止まらずに前のフレームへ移る。
- 末尾で次のフレームが無い送り・出力に失敗した送りは、今のフレームのまま止まる (今は Buffering に残り Play が効かない)。
  その後の Play は通常どおり進む (出力の失敗の後は base の後から、末尾では音声の続きか EOF)。
- 送りの途中で Play を押した場合: native で presenter が Playing の後に時計を Frozen に戻し得る件が無くなる。
- egui の lane 満杯での取りこぼしで止まらない。
- 未確定の送りの間は、相対シークの境界と stuck-seek の保険が override を外さない (送りの終わりで閉じる)。
- 先頭・末尾・表示待ちで断った送りが、保留中の ←→ の seek と DSP 取得待ちの再生開始の通知を消さない。
- 通常の seek でも、native の「最初の表示を待つ」は「最初のフレームを表示した」で終わる (今は「通知を送れた」まで後続を強制表示し得る)。
  通知が満杯で保留中の間に、最初のフレームが後続に置き換わらなくなる。
- 遅くなる・できなくなる操作は無い (r2 の取り直しは採らないので、後から来た操作を消さない)。

## 4. 非同期・複数ウィンドウ

- 変更は 1 つの `VideoPlayer` の decoder・presenter (native・egui)・engine・`AvClock`・`step_frame` に閉じる。viewer context・
  detached の述語・viewport の経路・IPC・Remote には触れない (Remote は送りの入口が無い)。
- 送りの世代の時計を書くのは engine (UI スレッド、世代の照合) だけ。override を外すのは、表示 (presenter、serial の CAS) と
  decoder の終わり (同じ serial) だけ。同じ serial の終わり方は 1 回 (選んだ 1 枚を渡すか、§2.4 で閉じるか)。
- 古い世代の `FirstFrameReady`・`FrameStepUnresolved` は engine の世代の照合で捨てる。presenter の override の解除は serial の CAS なので、
  新しい seek の override を外さない。`frame_step_serial` は新しい送りで上書きされ、通常の seek の serial とは一致しない。

## 5. 音楽ビューへの切り替えとの競合 (§1.1151 の外、統括への提案)

送りの途中で音楽ビューに替えると、engine は映像を待たない readiness で音声の位置 (base) に止まる (または再生を始める)。
今はその後に presenter が送りのフレームを表示して時計を P で書くので、停止なら engine の内部の時計と食い違い、再生中なら
Audio anchor を Frozen で上書きし得る (Astra §1.1150 r3 P2-3)。

- r4 では presenter が送りの serial の時計を書かないので、**この食い違いと上書きは無くなる** (専用の処理は足さない)。
  override が残る間は decoder の最初の 1 枚の park 免除も残るので、選んだフレームは通常どおり出る (Astra r3 確認)。
- 残るのは、音楽ビューで再生中に音声が override を先に外した (audio.rs:4307-4309) 後に Play→Pause した場合など、送りの選んだフレームが
  表示されずに送りが未確定のまま終わる経路で、今と同じ (r4 で悪くならない)。動画表示へ戻る経路は seek し直さない
  (src/app/native_video.rs:15359-15368)。音楽ビューには送りの入口が無く、次の seek で抜けられるので、割り切りを提案する (番号は取らない)。
  直すなら「表示の切り替えで送りを終える」処理が要り、音楽の再生開始の待ちに影響するので、統括の判断が要る (Astra r2 P2-5)。

## 6. テスト

- presenter (native・egui の両方): 未確定の送りの serial のフレームは、距離によらず override を外し、時計を書かない (長い逆送りの例)。
  送りの途中の Play (`frame_step_active` が下りた) でも同じ。確定後・通常の seek は今のまま。送りの後の Play で音声なしの fallback 補正が働く。
- engine: `FrameStepUnresolved` で、停止なら base で Paused、autoplay なら max(base, 音声)。古い世代・送りの世代が外れた後では無視。
- decoder: 候補なし (EOS)・出力の失敗 (中止の代表 1 か所と、漏れていた 2 か所) で、時計を書かず、override を外し、送りの状態を捨て、
  残りを捨てる印を立てず、`FrameStepUnresolved(base)` を送る。満杯でも捨てない。出力の失敗の後、Play で後続のフレームが出る。
- 開始の順序: 公開の前の窓 (既存の `request_seek_before_publish_for_test` と同じ形の test seam) で、engine が Seeking、音声バッファのクリア済み。
- 相対シークの境界と stuck-seek の保険: 未確定の送りの override を外さない。送り以外の seek では今のまま外す。
- egui: `FirstFrameReady` が channel を通らず engine に届く。native: 同じ serial の取っておきが最初の PTS を保つ。
- `step_frame`: 先頭・末尾・表示待ちで断ったとき、`PlaybackStart::AwaitingSuccess` と保留中の ←→ の seek が残る。受け付けたときは今のとおり消す。
- 最初の表示の印: 出力の失敗の後に decoder が流した先読みのフレームが、強制表示も `FirstFrameReady` の対象にもならず、engine の base を上書きしない。
  native で通知が満杯で保留中の間に後続のフレームが最初の表示を置き換えない (通常の seek と送りの両方)。
- native: override の解除と印が、表示の番号を進める前に済む (同じ target の次の送りの override を旧い解除が消さない)。
- demux の seek の失敗・表示の失敗 (送りの serial) が同じ関数で閉じる。
- 成功した送りの後、Play で次のフレームが続く (破棄の期間が延びていない)。
- 各テストは修正前に落ちる形にする (修正前でも通る補完のテストはその旨を書く)。

## 7. 文書

- `docs/video-architecture.md` の §1.1150 の節の後に「送りの終わり方 (§1.1151)」を足す。
- `docs/next-release-backlog.md` §1.1151 の状態を更新する。

## 8. 割り切りと残件

- 表示の失敗・出力の失敗・demux の失敗は、r4 では §2.4 の同じ関数で閉じる (ログ + 今のフレームで止まる)。再試行は足さない (CLAUDE.md の既定)。
  §2.5 で時間・境界による解除を送りから外したので、閉じ方を全部 §2.4 にそろえた (Astra r3 の推奨)。
- **音声の取り込みが止まって映像の EOS や次のフレームに届かない送り** (Astra r1 P1-3、r2・r3 で範囲を確認): Buffering 中は音声を消費しないので、
  映像より音声が長いファイルの末尾や、次の映像まで長い VFR 区間では、demux が音声の送信待ちで止まり得る。送りの映像の探索を音声の消費から
  切り離すのは demux と音声の取り込みの境界を変える大きな設計で、§1.1151 の範囲を超える。直さず、統括に残件として報告する
  (今と同じく未確定のまま残り、次の seek で抜けられる。r4 では stuck-seek の保険も送りの override を外さないが、この経路では
  demux を読み切らないので保険は今も働かない)。
