# 音響調整の一時オフ (§1.1142) — 設計

5ch >>194・>>195 の要望「再生中の音響調整効果の一括でのオンオフを UI やショートカットで」(2026-12-18)。
利用者は 2026-12-18 に並行開発し、間に合う範囲で v6.4 に入れると決めた。

状態: 設計 第 2 版 (2026-12-18、統括の依頼で ClaudeCode が作成)。独立設計レビュー r1 (GPT-6.3 Astra / high) は REVISE、第 2 版への r2 は ACCEPT WITH CHANGES (P1 なし)。r2 の P2/P3 を第 3 版として §2.3・§2.4・§3 に反映。 実装 (Codex Sol) は 2026-12-18 に完了し、独立実装レビュー 1 回目 (Astra REVISE・agy ACCEPT WITH CHANGES) と 2 回目 (Astra ACCEPT WITH CHANGES、P3 のみ) の指摘に対応済み。経緯は [実装の引き継ぎ書](audio-effects-bypass-1142-implementation.md) と [r1 対応](audio-effects-bypass-1142-review-r1-response.md)。master 取り込み済み (5936388f1)。画面の表示の実機確認はサブ PC で済み (§5.1)、音を聞く確認は利用者で未実施。

## 1. 今のコード (コードの読み)

- mIV Sound (EffeTune) の ON/OFF は mIV Sound の状態文書の `masterBypass` (画面内の「全体バイパス」) だけ。
  変えられるのは mIV Sound の画面と、AI 連携の `sound_chain` (lock → apply → unlock、`src/effetune/sound_service.rs`)。
  lock の間は画面の編集を止めるので、再生中の手早い切り替えには使えない。
- 音響調整ボタン (メインのツールバー、`src/ui_main.rs` の `effetune_toolbar_button`) の点灯は
  `EffectiveState` (窓を閉じた時点に取得した文書から判定、`src/effetune/mod.rs:41-55`) による。
- ユーザー VST3 はプラグインごとの bypass だけ (動画 overlay の VST3 パネル `overlay_draw.rs` → `Vst3SetBypass` →
  `App::set_native_video_vst3_slot_bypass`、設定 `vst3_plugins[].bypass` に保存)。全体のスイッチは無い。
- 音声経路で効果を通すかを決める箇所は `EffetuneAudioSlot` (アプリに 1 つ、ローカル再生とリモート配信の全 worker が
  ブロックごとに読む) と `DspBridge` の `is_enabled()` / `active_slot_count()` を見ている:
  - ローカル再生の pump (`src/video/audio.rs`): 最初と seek のときの reset (2219-2299 付近)、ユーザー VST3 段 (2620 付近)、
    mIV Sound 段と前段のピーク保護 (2744・2805-2887 付近)、EOS の tail 排出 (`dsp_tail`、2902-2983 付近)、終了時の `flush_silence` (3696-3715 付近)、
    遅延の公開と出力時の時計補正 (3105-3109・4032-4045 付近)
  - DSP の権利と受け渡し (`AudioDspChain::has_applicable_stage`、`LocalDspControl`、handoff の reset 373-410 付近、`newly_applicable_dsp`、
    取得時に時計を止めて reset・再 seek する `src/video/mod.rs` 13152-13184・13389-13406 付近)
  - リモート配信の変換 (`src/remote_ipc/ui.rs` 1454-1487 付近の段の採用、`src/video/clockless_transcode.rs` の `ClocklessAudioProcessing`・`SharedRemoteDsp`、
    `src/video/stream/session.rs`)
- `EffetuneAudioSlot` には既に、アプリが確定した設定を音声経路へ渡す host 側の値 `pre_limiter_enabled` がある
  (`set_pre_limiter_enabled` / `pre_limiter_enabled`、§1.324)。

## 2. 決定

### 2.1 mIV 側の一時的なスイッチ 1 つ (mIV Sound の全体バイパスとは別の値)

**「音響調整を通さない」を表す host 側の値を 1 つだけ作り、mIV Sound の段とユーザー VST3 の段の両方を素通しにする。**
mIV Sound の文書 (`masterBypass`) も、VST3 のプラグインごとの bypass も書き換えない。

採用の理由 (状態の組み合わせを減らす検討、CLAUDE.md「設計の簡素化」):

- `masterBypass` を書き換える案は、AI 連携と同じ lock を取る必要がある。lock の間は mIV Sound の画面を編集できず、
  画面を開いて編集中の利用者・AI の編集中・保存の世代と衝突する。キー 1 回の切り替えに非同期の往復と
  保存が付き、失敗の扱いも増える。さらに VST3 には同じ値が無いので、VST3 は別に扱うことになる。
- VST3 のプラグインごとの bypass を一括で立てる案は、戻すために「元はどれが ON だったか」を覚える
  別の状態が要り、設定 (`vst3_plugins[].bypass`) の保存と組み合わさる。途中で利用者がチェックを触ると食い違う。
- host 側の値 1 つなら、文書・設定・lock・保存のどれにも触れない。mIV Sound の画面を開いている間も
  AI が lock している間もそのまま効く (画面の編集や lock とは独立)。DSP の権利と受け渡しにも触れず、
  権利を持つ pump がブロックごとに段を通すかを決めるだけ (§2.3)。

EffeTune 組み込み設計 §4 の「ON/OFF の正本は mIV Sound の状態の 1 か所にする」(host の電源ボタンを出さない理由) との関係:
あの決定が避けたのは、**表示に出ない** bypass で「Running なのに素通し」の持ち主ができること。
今回の値は mIV Sound の設定内容の ON/OFF ではなく、**mIV 全体で音響調整を聞き比べるための一時的なスイッチ**で、
操作バーの FX ボタン・ツールバーの音響調整ボタンの点灯・ツールチップに常に出す (§2.4)。mIV Sound の設定内容の
正本は今までどおり `masterBypass` だけ。この区別 (保存される設定の正本と、保存しない一時的な出力の切り替え) を
`docs/effetune-integration-plan.md` §4 にも 1 行足す。

### 2.2 保存しない (再起動で必ずオンに戻る)

- 値は保存しない。起動時は常に「通す」。設定 DB・設定の書き出し/取り込み・MCP の設定には足さない。
- 理由: 聞き比べのための一時的な操作であり、保存すると「再起動したら音響調整が効かない」状態が残る。
  保存しなければ移行もスキーマ変更も要らない (リリース済みの音の設定を一切変えない)。
- 動画・曲を切り替えても、詳細表示や一覧へ戻っても、別窓 (detached) でも値はそのまま (アプリに 1 つ)。

### 2.3 値の持ち主と音声経路 (第 2 版、独立設計レビュー r1 の REVISE を反映)

第 1 版は「一時オフ中は `has_applicable_stage()` を false にして、既存の DSP の受け渡し (権利の返却と再取得) に乗せる」としたが、
r1 の指摘で次が分かったので採らない: 再取得は時計と出力を止めて reset・再 seek してから再生する重い経路で (`src/video/mod.rs` の取得)、
複数の player がいると最後に tick した窓が権利を取り得る。UI の tick と pump が別々に値を見るので、tick の間にオフ→オンすると
reset されないまま戻る。EOF で止まっている player が再生を始め得る。

**第 2 版: DSP の権利・受け渡し・`has_applicable_stage()` には一切触れない。一時オフは「権利を持って処理している pump が、
そのブロックで効果の段を通すかどうか」だけを変える。戻すときの reset も、その pump が自分のスレッドで、seek のときと同じ reset で行う。**

- 持ち主: App が `Arc<AtomicBool>` を 1 つ持つ (`App::audio_effects_bypass`、既定 false)。`App::local_audio_dsp_chain()` が作る
  `AudioDspChain` に新しい欄 (`effects_bypass`) として渡す。メイン・parked・detached のローカル player は全部この関数で chain を受け取るので、
  値はアプリに 1 つ。書くのは App の UI thread だけ (`App::toggle_audio_effects_bypass`)、pump は読むだけ。
- **リモート配信には効かない (ローカル再生だけ)**。リモートの chain (`src/remote_ipc/ui.rs` の `ClocklessAudioProcessing`) には渡さないので、
  `clockless_transcode.rs`・`video/stream/session.rs`・共有 DSP の lease は変えない。リモートが DSP を取るとローカルの再生は閉じられ、
  ローカルの操作も止まる (`remote_ipc/ui.rs` の既存の抑止) ので、PC で聞いている音と配信の音が同時に別の扱いになることは無い。
  配信中の切り替えを要件にすると配信世代ごとの取得・reset の設計が要るため、今回は対象外 (§2.5)。
  このため r1 が勧めた `EffetuneAudioSlot` への配置はやめ、リモートの経路が構造上この値を持たない `AudioDspChain` に置く。
- **pump の読み方**: ブロック (raw chunk 1 つ) の処理を始めるところで値を **1 回だけ** 読み、そのブロックのユーザー VST3 段と
  mIV Sound 段の両方に同じ値を使う (片方だけ適用されるブロックを作らない)。pump は前のブロックで使った値を自分のローカル変数に持つ。
  - 値が立っているブロック: ユーザー VST3 段は既存の「active slot が無い」分岐と同じ素通し (プラグインの PDC 0、失敗カウンタは触らない)。
    mIV Sound 段は通さない (前段のピーク保護 `effetune_input_limiter` も通さない、遅延 0)。`report_failure_once`・遅延上限の判定・
    `effetune_health` も動かさない。
  - **オン→オフ**: 何もしない (次のブロックから素通し)。
  - **オフ→オン**: そのブロックを処理する前に、seek の reset (`audio.rs` 2219-2299 付近、`should_reset_plugins`) と **同じ reset** を行う:
    **そのブロックが既に持っている permit** (`block_mode` の `LocalBlockMode::Dsp(permit)`、2559-2580 付近で取得し commit まで保持) で行い、
    reset のために `local_permit()` を取り直さない (別窓の予約中は取り直せず、reset を飛ばして process する経路ができるため)。
    共通の reset 関数は「permit を取得済み」を呼び出しの条件にし、seek 側は既存の `_reset_permit`、FX の復帰側は block の permit を渡す。
    両段の `try_reset_plugins_sync` と、前段のピーク保護の状態の reset を行う。
    失敗の扱いも seek の reset と同じ (ユーザー VST3 はログ、mIV Sound は `effetune_reset_failed_serial` と `report_failure_once`)。
    seek の reset のうち bridge を操作する部分だけを関数に切り出して 2 か所から呼ぶ (同じ処理を 2 か所に書かない)。
    seek 側の初回の条件 (`seen_valid_audio_frame`、初回は handoff 側の reset を使う)・cancel の確認・失敗の報告・世代の更新は今のまま残す。
    時間伸縮・Norm・最終リミッタ・時計は reset しない。
  - **seek と重なるとき**: 新しい seek 世代の最初のブロックでは、前のブロックの一時オフの履歴を消し (pump のローカル変数を今の値にそろえる)、
    既存の初回・seek の reset だけを行う (FX の復帰の reset を重ねない)。reset 中の seek は既存の commit 時の serial の検査で古い出力を捨てる。
  - 権利を持たない pump (`dsp_allowed` が false) は元から素通しなので、値を読んでも何も変わらない。ローカル変数だけ更新し、reset はしない
    (後で権利を取るときは既存の handoff の reset が走る)。
  - 一時停止中も pump は先読みの範囲 (`audio.rs` 2175-2184・2536-2555 付近) でブロックを処理するので、停止中に戻すとその場で reset が起こり得る。
    既に処理済みの先読みの音は再開直後にそのまま出る。再生の意図・時計・既存のキューは変えない (停止中の処理を禁止しない)。
    EOF で止まっている player も動かさない (権利・再生の意図に触れないため)。
- **EOS の tail**: tail の長さは最後の実ブロックで決まる (`audio.rs` 1284-1319・2875-2893 付近)。固定するのは FX の値だけで、
  §1.1377 の持ち上げ段の 10 ms の無音を流し始める時点で FX の値を固定し、そこから tail の終わりまで使う (無音ブロックがなければ `begin_audio_tail` の時点)。無音ブロックは最後の実ブロックで掛かった段のうち、現在も有効な段だけに通す。permit・serial・cancel・bridge の世代の検査 (2936-2950 付近) は毎回今までどおり行う。
  最後の実ブロックが一時オフなら、tail の開始時にオンでもプラグインの残音は無い。値が立っていれば、プラグインと
  前段のピーク保護の残りの排出だけをしない。**最終リミッタ (`AudioDspTail::next` の `final_limiter`) の排出と EOS 完了の遷移は今までどおり**行う。
  終了時の `flush_silence` は従来どおり有効な各 bridge に行い、最後の実ブロックが FX の一時オフで素通しだった場合だけ飛ばす。実ブロックが無い終了や、段の有効性が途中で変わった場合の既存動作は維持する。
- **PDC と時計**: 一時オフのブロックはプラグインと前段のピーク保護の遅延を 0 として、既存の chunk ごとの遅延の公開・出力時の時計補正
  (`audio.rs` 3105-3109・4032-4045 付近) にそのまま渡す。遅延が変わる切り替えで時計が追従するのは、VST3 のスロットを bypass したときと同じ。
  先読み分の破棄・クロスフェードは足さない。100 ms を超える遅延の変化で時計が跳ぶのも既存の仕様 (`clock.rs` 576-595 付近)。
- **遅延の大きいプラグインの制約 (受け入れる)**: VST3 host は reset のときに報告した遅延の分の無音を入れる (`crates/vst3-host/src/main.cpp` 1827-1842 付近)。
  seek ではこの区間を trim するが (`audio.rs` 3006-3043 付近)、FX の復帰では trim しない。このため遅延の大きい効果では、戻した直後に
  遅延の分 (例: 500 ms) の無音が入り得る。オフにしたときは遅延線の中の未出力の音が欠け得る。映像の位置もその分ずれて追従する。
  VST3 のスロットの bypass の切り替えと同じ種類の制約として受け入れ、マニュアルに「遅延の大きい効果では切り替えの瞬間に音が途切れることがある」と書く。
  FX の復帰に seek 用の trim を流用しない。
- 値に関係なく今までどおりのもの: 音量・ミュート、Norm、速度の時間伸縮、出力の最終リミッタ・安全リミッタ、DSP の権利と受け渡し。
- 切り替えが音に出るまで: 先読み (`TARGET_PROCESSED_SECS` = 0.1 秒) と出力機器のバッファの分。戻すときは reset の分だけ遅れる
  (seek と同じ。reset の時間は既存の上限のまま)。
- 値を変えたら App は ROOT と HUD を出している面の再描画を要求する (atomic の書き込み自体には起床が無いため)。
- mIV Sound の画面は開いたままでよい。値が立っている間は mIV Sound に音を渡さないので、画面内のメーターや Visualizer は止まる (マニュアルに書く)。

### 2.4 操作と表示

- **KeyAction** `VideoAudioEffectsToggle` (ini 名同じ、context は `VideoMute` と同じ `[FsVideo]`、既定 <kbd>Shift</kbd>+<kbd>M</kbd>
  = ミュートの <kbd>M</kbd> の隣。`[FsVideo]` と重なる文脈で Shift+M が空いていることは keymap の既存の競合検査で確かめる)。
  名前「音響調整 (mIV Sound・VST3) の効果を一時的にオン・オフする」。動画フルスクリーン (native presenter の VK 経路と egui 経路)・
  動画→音声モード・音楽ビューの全部で効く。**repeat は無視する**: native の VK 経路は `!key.repeat && matches_vk_action`、
  egui の経路は `consume_action_no_repeat` (ミュートの egui 経路は repeat を許す `consume_action` なので、そこは真似しない)。
  実行は App の 1 つの入口 (`App::toggle_audio_effects_bypass`) に集め、native の共通実行部 (`app/native_video.rs` の KeyAction の分岐、
  再描画対象の列挙) と egui の経路から呼ぶ。
  `ini_name()`・`context()`・`trigger()`・`default_chords()`・`ALL_ACTIONS`・呼び出し側 helper・`docs/keymap.ini.default`・
  操作スクリプトやショートカット一覧など KeyAction を列挙する箇所をそろえる。操作スクリプトでは通常の操作として扱い、
  同期のイベント (`src/operation_script/contract.rs` のイベント許可) には新しく公開しない。ゲームパッドのリング (`RingActionId`) は今回足さない
  (要望に無い。列挙の網羅テストが要求する場合だけ足す)。
- **操作バーの FX ボタン** (動画 HUD `src/video/native_presenter/bottom_hud.rs` と音楽・動画→音声モードの HUD
  `src/ui_music_panels.rs`): `Norm` の隣に「FX」ボタンを 1 つ足す。クリックで切り替え (キーと同じ App の入口)。
  native の描画は `render_core.rs` の Norm (18825 付近) に倣い、`NativeOverlayCommand` を 1 つ足して `src/video/mod.rs` の 2 つの変換経路と
  App 側 (`app/native_video.rs` の入力制限・処理・音楽 shell) をそろえる。下帯の全幅が既に入力 region なので、HWND の region は足さない。
  幅が足りないときに落とす順は **最初** (Limiter より前)。§1.1140 の「…」メニューが入ったら、落ちた FX もそこから選べるようにする
  (§1.1140 と同じ並びを触るので、取り込み時に統括が合わせる。§6)。
  §1.1143 の A-B ボタン (ループの右、左の群) との関係 (2026-12-18 に master を取り込んで確定): FX は右の群の Norm と音量の間で、A-B とは別の群にある。落とす順は FX → Limiter → Db → 速度 → Norm → 連続再生 → A-B → ループ → 音量 → … で、FX は A-B より先に落ちる (A-B の位置と省く順は master のまま)。配列は native 24 個・音楽 18 個 (A-B と FX の両方を足した数)。音楽 HUD がリリース済みの位置を保つ並び (`music_hud_legacy_playback_layout`) は、A-B と FX の両方が入ると幅が約 885pt 以上のときだけ使われ、それより狭いと既存の共通の解決器で間隔を詰める (860pt・870pt の画像が変わる)。
  表示は 3 通り (保存する状態ではなく、毎フレーム次から導く):
  - 通している・効果の設定を確認済み (ユーザー VST3 が `is_enabled() && active_slot_count() > 0`、または mIV Sound が `Running` で
    `EffectiveState::Effective`): 点灯。「今その窓で実際に適用中」ではなく「有効な設定を確認済み」の意味 (ツールバーと同じ)
  - 一時オフ中: 消灯 + 「FX」に斜線 (HUD の文字色)。ツールチップ「音響調整を一時的にオフにしています」
  - 通しているが効果が無い: 消灯 (斜線なし)。押せば一時オフに切り替わる (効果が無くても値は変わる)
  ツールチップは実割り当てから作る: 「音響調整 (mIV Sound・VST3) を一時的にオン・オフします [Shift+M]」+ 今の状態。
- **ツールバーの音響調整ボタン**: 一時オフ中のツールチップは `Running` 以外 (Idle・Loading・Unavailable・Failed) でも末尾に一時オフの一文を足す
  (VST3 だけを使っていて mIV Sound が起動していなくても一時オフを確かめられるように)。一時オフ中は点灯しない (`effetune_toolbar_active` に一時オフでないことを足す)。
  一時オフ中のツールチップは、`running_gui_tooltip` の「音響調整は有効です…」の行を
  「音響調整の効果を一時的にオフにしています ([Shift+M] または操作バーの FX で戻します)」に**置き換える** (有効の行と並べない)。
  ボタンの動作 (窓の表示・前面化だけ、§17.12) は変えない。
- **動画 overlay の VST3 パネル**: 一時オフ中は一覧の上に「音響調整を一時的にオフにしています」を 1 行出す
  (チェックボックスの値は変えない)。パネルの高さの計算 (`overlay_draw.rs` 7327-7349 付近) にこの行を含める。
  説明行の追加で上に押し上げられた表示位置はオンに戻した後や同じ overlay 内でパネルを開き直した後も残り得るが、保存位置は変更されず、overlay の再生成時に保存位置を初期配置の基準として使う。
- **切り替えの通知**: 既存の HUD トースト (`show_native_video_overlay_toast`、音楽側は同等の通知) で
  「音響調整: 一時オフ」/「音響調整: オン」。
- リモート配信の音には効かない (§2.3)。リモート接続中にローカルの操作が止まる既存の抑止はそのまま。リモートの Web UI には今回ボタンを足さない。

### 2.5 範囲外 (今回やらない)

- MCP `sound_chain` の結果に一時オフを載せる (agent IPC の版が変わる)。AI が「masterBypass は false なのに効果が出ない」と
  迷う可能性はあるので、後で要るか判断する (バックログに候補として記録)。
- リモート配信の音への適用 (配信世代ごとの取得・reset の設計が要る)、リモートの Web UI のボタン、ゲームパッドのリング、ツールバーの右クリック・メニュー。
- 保存する選択肢。

### 2.6 まれな失敗

値は AtomicBool 1 つで失敗の経路が無い。音声側の既存の失敗処理 (reset 失敗・遅延超過・host 終了) は今までどおり (既定の割り切り方針)。

## 3. テスト

- App: 既定 false、`toggle_audio_effects_bypass` で反転、`local_audio_dsp_chain()` の chain が同じ値を共有する (メイン・detached の両方)。
  `has_applicable_stage()` と DSP の権利は一時オフで変わらない。
- ローカル pump (既存の fake transport / fake bridge のテストに倣う):
  - 一時オフ中は出力が入力 (伸縮・Norm の後) と一致し、VST3・mIV Sound の process が呼ばれず、プラグインの遅延 0 が公開される。
  - 1 ブロックの中で両段が同じ値を使う (片方だけ適用されない)。
  - オフ→オンの最初のブロックの前に、そのブロックの permit で両段の reset が 1 回ずつ呼ばれる (permit を取り直さない)。
    seek 後の最初のブロックと重なったときは seek の reset だけ (重ねない)。遅延のある fake processor で、オフ・オンの両方向の出力と公開される遅延を確かめる。
    既存の `fake_transport.rs` は reset の ACK と音声の共有メモリを持たないので、テスト用の処理・reset の境界を用意する (`audio.rs` 4830-4848 付近の遅延の模擬を参考)。UI の tick を挟まずにオフ→オンしても (pump が一時オフのブロックを
    1 つでも処理していれば) reset される。オン→オフでは reset しない。
  - 権利を持たない pump は reset を呼ばない。
  - tail を始めた時点の値を最後まで使い、一時オフなら最終リミッタの排出と EOS 完了だけが起きる。
  - DSP の取得 (handoff) が起きない (時計の停止・再 seek が起きない)。
- リモート: 既存の `clockless_transcode` のテストが変わらず通ること (経路を変えない)。
- keymap: 既存の網羅テスト (ini 名の往復、既定 chord、`[FsVideo]` の競合検査、`docs/keymap.ini.default` の生成一致) が通ること。
- 入力の handler-level テスト: native VK 経路・egui 経路 (動画フルスクリーン、音楽ビュー) で `VideoAudioEffectsToggle` が値を反転し、
  repeat では反転しない。FX ボタンのクリック (native の command / 音楽 HUD のクリック) が同じ入口を通る。
- HUD の配置: 既存の全幅の詰め込みテスト (`native_tracks_hud_measured_layout_packs_every_width_and_keeps_essentials` と音楽側の同等) に
  FX を含めて重なりが無いこと、狭いとき最初に落ちること。
- ツールバー: 一時オフ中は `effetune_toolbar_active()` が false、ツールチップの有効の行が置き換わる。
- UI スナップショット: HUD の見た目が変わるものは `UPDATE_SNAPSHOTS=1` で更新し、PNG を目で確かめる。

## 4. 文書

- マニュアル: `effetune.html` (一時オフの説明、画面内の全体バイパスとの違い、メーターが止まること)、`fullscreen.html` の動画の操作、
  `music.html`、`shortcuts.html`。`settings.html` の VST3 の説明に一時オフがあることを 1 行。
- 設計: `docs/keymap-spec.md` (動画フルスクリーンの表)、`docs/video-architecture.md` (HUD の部品と落とす順)、
  `docs/effetune-integration-plan.md` と `docs/vst3-integration.md` からこの文書への参照、`docs/README.md` の索引、
  バックログ §1.1142 の状態。
- 製品ページの「安心して使えます」・privacy は変わらない (通信・保存なし)。

## 5. 利用者の確認 (音を聞く確認は利用者)

`.\scripts\build-dev.ps1 -PreserveRuntime` の確認用ビルドで、mIV Sound と VST3 を設定した状態で動画と曲を再生し、
FX と Shift+M で効果が消える・戻ること、mIV Sound の画面を開いたままでも切り替わること、ツールバーの点灯、再起動でオンに戻ることを確かめてもらう。

### 5.1 サブ PC の実機確認 (2026-12-18、画面の表示だけ)

観測者はサブ PC の Claude (DESKTOP-4060TI、1920×1200・100%、master @ c458772b4)。依頼文は `C:\home\mimageviewer-subpc\v640n\1142\brief-subpc-1142.md`、
結果は同じフォルダの `results-return\report-1142.md`・写真・ログ。新しい data-dir で、mIV Sound は同梱のまま、VST3 は有効にするだけでプラグインは足していない。

| 確かめたこと | 報告 | 照らし合わせ |
|---|---|---|
| FX の表示 3 通り (§2.4) | 点灯・斜線。ツールチップは「…[Shift+M] / 有効な効果の設定を確認済みです」と、一時オフ中は「音響調整を一時的にオフにしています」 | 期待どおり |
| 切り替えの通知 | 「音響調整: 一時オフ」/「音響調整: オン」(全画面では右上) | 期待どおり |
| 効く場所 | 全画面・動画→音声モード・音楽ビュー・ウィンドウ内表示・VST3 パネル表示中・音楽の VST の画面。FX の押下と Shift+M の両方 | 期待どおり |
| 保存しない (§2.2) | 動画を開き直しても一時オフのまま、起動し直すとツールバーも FX も点灯 | 期待どおり |
| ツールバー | 一時オフ中は消灯、説明の有効の行が「音響調整の効果を一時的にオフにしています ([Shift+M] または操作バーの FX で戻します)」に置き換わる | 期待どおり |
| 音声の流れ (§2.3) | mIV Sound の窓を並べると、一時オフ中は Visualizer が止まって見え、オンでまた動く | 期待どおり (効果を通らないことの間接の確認。音は聞いていない) |
| VST3 パネル | 一時オフで注記の行が足され下端が 1 行伸びる。左上は動かず、オンで消える | 期待どおり (パネルの下に余裕があるので押し上げは起きていない) |
| 音楽の VST の画面のキー | Shift の行は `blocked:music_vst_shell`、M の行は `action:VideoAudioEffectsToggle` | 期待どおり (Esc と FX のキーだけを通す) |
| ログ | ERROR・panic なし。`[EffeTune] capture … state=Effective` は mIV Sound の窓を一度閉じた後 | 期待どおり (§1.695) |

確かめられなかったこと: 押し続けのリピートの無視 (画面操作ツールでは keydown が 1 回だけで repeat が出ない。根拠は自動テスト)、音を聞く確認、
遅延の大きい効果の切り替えの途切れ・オンに戻したときのリセット (音を聞くか録音の解析が要る)、読み込み済みの VST3 プラグインだけでの点灯。

気づいたこと 2 件。どちらも §1.1142 の差分では変わっていない前からの件で、直すかは統括の判断待ち。

1. 音楽の VST の画面で Esc を押すと、音楽ビューを通らずに一覧まで戻った。コード (`dispatch_native_video_key_event_owned` の Esc の分岐と `exit_music_vst_shell` の説明) の意図は「VST の画面を抜けて音楽ビューへ戻る (全画面は維持)」。
   ログでは `[music-vst] exited VST shell` の約 34 ms 後に `fullscreen: main focus guard closing session` が出ている。native presenter を外したことでメインの窓に焦点が移り、
   `reconcile_fullscreen_after_main_focus` が全画面を閉じたと読める。§1.1142 は Esc の分岐・`exit_music_vst_shell`・焦点の判定に触れていない (古い版で確かめた人はいない)。
   VST ボタンで抜ける経路も同じ関数を呼ぶので同じになる見込み (未確認)。
2. mIV Sound の窓を幅 760 にすると、ヘッダの「mIV Sound」のロゴに Effect Pipeline / Visualizer のボタンが重なる。mIV Sound の画面 (EffeTune 派生版の webview) の配置で、§1.1142 は触れていない。

## 6. 並行作業との関係

- §1.1140 (操作バーの「…」メニュー)・§1.1141 (速度のキー) は別ブランチで `bottom_hud.rs`・`ui_music_panels.rs`・`keymap.rs` を触る。
  FX は `Item` / `MusicHudItem` に 1 つ足し、落とす順の先頭に入れるので、取り込みで並び・配列の長さ・「…」メニューの項目がぶつかる。
  §1.1141 の速度のキーと既定キーが重ならないこと (Shift+M) も取り込み時に確かめる。
