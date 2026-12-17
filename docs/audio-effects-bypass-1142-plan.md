# 音響調整の一時オフ (§1.1142) — 設計

5ch >>194・>>195 の要望「再生中の音響調整効果の一括でのオンオフを UI やショートカットで」(2026-12-18)。
利用者は 2026-12-18 に並行開発し、間に合う範囲で v6.4 に入れると決めた。

状態: 設計 (2026-12-18、統括の依頼で ClaudeCode が作成)。独立設計レビュー前。

## 1. 今のコード (コードの読み)

- mIV Sound (EffeTune) の ON/OFF は mIV Sound の状態文書の `masterBypass` (画面内の「全体バイパス」) だけ。
  変えられるのは mIV Sound の画面と、AI 連携の `sound_chain` (lock → apply → unlock、`src/effetune/sound_service.rs`)。
  lock の間は画面の編集を止めるので、再生中の手早い切り替えには使えない。
- 音響調整ボタン (メインのツールバー、`src/ui_main.rs` の `effetune_toolbar_button`) の点灯は
  `EffectiveState` (窓を閉じた時点に取得した文書から判定、`src/effetune/mod.rs:41-55`) による。
- ユーザー VST3 はプラグインごとの bypass だけ (動画 overlay の VST3 パネル `overlay_draw.rs` → `Vst3SetBypass` →
  `App::set_native_video_vst3_slot_bypass`、設定 `vst3_plugins[].bypass` に保存)。全体のスイッチは無い。
- 音声経路で効果を通すかを決める箇所は、すべて `EffetuneAudioSlot` (アプリに 1 つ、ローカル再生とリモート配信の全 worker が
  ブロックごとに読む) と `DspBridge` の `is_enabled()` / `active_slot_count()` を見ている:
  - ローカル再生の pump (`src/video/audio.rs`): ユーザー VST3 段 (2620 付近)、mIV Sound 段 (2744 付近)、
    EOS の tail 排出 (`dsp_tail`、2917 付近)、終了時の `flush_silence` (3700 付近)
  - DSP の受け渡し (`AudioDspChain::has_applicable_stage`、`LocalDspControl`、handoff の reset、`newly_applicable_dsp`)
  - リモート配信の変換 (`src/video/clockless_transcode.rs` の `ClocklessAudioProcessing`、`SharedRemoteDsp`)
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
  AI が lock している間もそのまま効く (画面の編集や lock とは独立)。音声経路はこの値を読むだけで、
  「効果の段が無い (VST3 が全部 bypass、mIV Sound が未起動)」ときと同じ既存の素通しの経路に乗る。

EffeTune 組み込み設計 §4 の「ON/OFF の正本は mIV Sound の状態の 1 か所にする」(host の電源ボタンを出さない理由) との関係:
あの決定が避けたのは、**表示に出ない** bypass で「Running なのに素通し」の持ち主ができること。
今回の値は mIV Sound の設定内容の ON/OFF ではなく、**mIV 全体で音響調整を聞き比べるための一時的なスイッチ**で、
操作バーの FX ボタン・ツールバーの音響調整ボタンの点灯・ツールチップに常に出す (§2.4)。mIV Sound の設定内容の
正本は今までどおり `masterBypass` だけ。

### 2.2 保存しない (再起動で必ずオンに戻る)

- 値は保存しない。起動時は常に「通す」。設定 DB・設定の書き出し/取り込み・MCP の設定には足さない。
- 理由: 聞き比べのための一時的な操作であり、保存すると「再起動したら音響調整が効かない」状態が残る。
  保存しなければ移行もスキーマ変更も要らない (リリース済みの音の設定を一切変えない)。
- 動画・曲を切り替えても、詳細表示や一覧へ戻っても、別窓 (detached) でも値はそのまま (アプリに 1 つ)。

### 2.3 値の持ち主と音声経路

- 持ち主: `EffetuneAudioSlot` に `effects_bypassed: AtomicBool` (既定 false) を足す。
  `set_effects_bypassed(bool)` / `effects_bypassed() -> bool`。`pre_limiter_enabled` と同じく、
  ブリッジの寿命と無関係な host 側の値で、ローカル再生とリモート配信の全経路が既に持っている 1 つの共有物に置く
  (新しい受け渡しを増やさない)。名前は EffeTune だが、この値は **両方の段** に効くことを doc comment に書く。
- 書くのは App の UI thread だけ (`App::set_audio_effects_bypassed` / `toggle_audio_effects_bypassed`)。
  音声側は読むだけ。
- 値が立っている間の各経路 (実装者は下記以外の「段を適用するか」の判定が無いかを grep で確かめ、見つけたら同じ扱いにして報告する):
  1. `AudioDspChain::has_applicable_stage()` は false を返す。→ 既存の `newly_applicable_dsp` が DSP の権利を返し
     (`revoke_local`)、dsp_armed を下ろす。戻したときは true に戻り、既存の取得 (handoff、プラグインの reset 付き) が走る。
     **オン/オフの遷移で新しい reset や待ちの仕組みを作らない** (VST3 を全部 bypass → 1 つ戻す、と同じ経路)。
  2. ローカル pump のユーザー VST3 段: 既存の「active slot が無い」分岐と同じく素通し、PDC 0。失敗カウンタは触らない。
  3. ローカル pump の mIV Sound 段: 適用しない (前段のピーク保護 `effetune_input_limiter` も通さない)。
     `report_failure_once`・遅延上限の判定・`effetune_health` も動かさない。
  4. EOS の tail 排出と終了時の `flush_silence`: 段が適用されていないので排出しない (値が立っている間に始まった tail は素通し)。
  5. リモート配信 (`ClocklessAudioProcessing`・共有 DSP の lease): ユーザー VST3・mIV Sound の段を通さない。
     リモートの状態表示 (`ClocklessVstStatusSnapshot`) は `active=false` にする (requested は変えない)。
- 値に関係なく今までどおりのもの: 音量・ミュート、Norm (音量の正規化)、速度の時間伸縮、出力の最終リミッタ
  (`final_limiter` / `safety_limiter`、HUD の Limiter 表示)。これらは「音響調整の効果」ではなく再生の基本機能。
- 切り替えが音に出るまで: pump の先読み (`TARGET_PROCESSED_SECS` = 0.1 秒) と出力機器のバッファ分。
  遅延 (PDC) が変わるので映像の時計は既存の VST3 の bypass 切り替えと同じく次のブロックから追従する。
  先読み分の破棄・クロスフェードは足さない (VST3 の bypass 切り替えと同じ扱い)。
- mIV Sound の画面は開いたままでよい。値が立っている間は mIV Sound に音を渡さないので、画面内のメーターや
  Visualizer は止まる (マニュアルに書く)。

### 2.4 操作と表示

- **KeyAction** `VideoAudioEffectsToggle` (ini 名同じ、context は `VideoMute` と同じ `[FsVideo]`、既定 <kbd>Shift</kbd>+<kbd>M</kbd>
  = ミュートの <kbd>M</kbd> の隣。`[FsVideo]` と重なる文脈で Shift+M が空いていることは keymap の既存の競合検査で確かめる)。
  名前「音響調整 (mIV Sound・VST3) の効果を一時的にオン・オフする」。動画フルスクリーン (native presenter の VK 経路と egui 経路)・
  動画→音声モード・音楽ビューの全部で効く (ミュートと同じ入口を通す)。repeat は無視 (ミュートと同じ)。
  `ini_name()`・`context()`・`trigger()`・`default_chords()`・`ALL_ACTIONS`・呼び出し側 helper・`docs/keymap.ini.default`・
  操作スクリプトやショートカット一覧など KeyAction を列挙する箇所をそろえる。ゲームパッドのリング (`RingActionId`) は今回足さない
  (要望に無い。列挙の網羅テストが要求する場合だけ足す)。
- **操作バーの FX ボタン** (動画 HUD `src/video/native_presenter/bottom_hud.rs` と音楽・動画→音声モードの HUD
  `src/ui_music_panels.rs`): `Norm` の隣に「FX」ボタンを 1 つ足す。クリックで切り替え (キーと同じ App の入口)。
  幅が足りないときに落とす順は **最初** (Limiter より前)。§1.1140 の「…」メニューが入ったら、落ちた FX もそこから選べるようにする
  (§1.1140 と同じ並びを触るので、取り込み時に統括が合わせる。§6)。
  表示は 3 通り (保存する状態ではなく、毎フレーム次から導く):
  - 通している・効果がある (ユーザー VST3 に有効なスロットがある、または `effetune_toolbar_active()`): 点灯
  - 一時オフ中: 消灯 + 「FX」に斜線 (HUD の文字色)。ツールチップ「音響調整を一時的にオフにしています」
  - 通しているが効果が無い: 消灯 (斜線なし)。押せば一時オフに切り替わる (効果が無くても値は変わる)
  ツールチップは実割り当てから作る: 「音響調整 (mIV Sound・VST3) を一時的にオン・オフします [Shift+M]」+ 今の状態。
- **ツールバーの音響調整ボタン**: 一時オフ中は点灯しない (`effetune_toolbar_active` に `!effects_bypassed` を足す)。
  ツールチップの末尾に「効果を一時的にオフにしています ([Shift+M] または操作バーの FX で戻します)」を足す。
  ボタンの動作 (窓の表示・前面化だけ、§17.12) は変えない。
- **動画 overlay の VST3 パネル**: 一時オフ中は一覧の上に「音響調整を一時的にオフにしています」を 1 行出す
  (チェックボックスの値は変えない)。
- **切り替えの通知**: 既存の HUD トースト (`show_native_video_overlay_toast`、音楽側は同等の通知) で
  「音響調整: 一時オフ」/「音響調整: オン」。
- リモート接続中もキーと FX は効く (値はアプリに 1 つで、リモートの音にも効く)。リモートの Web UI には今回ボタンを足さない。

### 2.5 範囲外 (今回やらない)

- MCP `sound_chain` の結果に一時オフを載せる (agent IPC の版が変わる)。AI が「masterBypass は false なのに効果が出ない」と
  迷う可能性はあるので、後で要るか判断する (バックログに候補として記録)。
- リモートの Web UI のボタン、ゲームパッドのリング、ツールバーの右クリック・メニュー。
- 保存する選択肢。

### 2.6 まれな失敗

値は AtomicBool 1 つで失敗の経路が無い。音声側の既存の失敗処理 (reset 失敗・遅延超過・host 終了) は今までどおり (既定の割り切り方針)。

## 3. テスト

- `EffetuneAudioSlot`: 既定 false、set / get。
- `AudioDspChain::has_applicable_stage`: 有効な VST3 スロットと mIV Sound があっても、一時オフ中は false、戻すと true。
- ローカル pump (既存の fake transport / fake bridge のテストに倣う): 一時オフ中は出力が入力 (伸縮・Norm の後) と一致し、
  VST3・mIV Sound の process が呼ばれず、PDC が 0。戻すと再び適用される (handoff の経路を通る)。tail 排出も呼ばれない。
- リモート (`clockless_transcode` の既存テストに倣う): 一時オフ中は両段の processor が呼ばれず、status の active が false。
- keymap: 既存の網羅テスト (ini 名の往復、既定 chord、`[FsVideo]` の競合検査、`docs/keymap.ini.default` の生成一致) が通ること。
- 入力の handler-level テスト: native VK 経路・egui 経路 (動画フルスクリーン、音楽ビュー) で `VideoAudioEffectsToggle` が値を反転し、
  repeat では反転しない。FX ボタンのクリック (native の command / 音楽 HUD のクリック) が同じ入口を通る。
- HUD の配置: 既存の全幅の詰め込みテスト (`native_tracks_hud_measured_layout_packs_every_width_and_keeps_essentials` と音楽側の同等) に
  FX を含めて重なりが無いこと、狭いとき最初に落ちること。
- ツールバー: 一時オフ中は `effetune_toolbar_active()` が false、ツールチップに一文が入る。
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

## 6. 並行作業との関係

- §1.1140 (操作バーの「…」メニュー)・§1.1141 (速度のキー) は別ブランチで `bottom_hud.rs`・`ui_music_panels.rs`・`keymap.rs` を触る。
  FX は `Item` / `MusicHudItem` に 1 つ足し、落とす順の先頭に入れるので、取り込みで並び・配列の長さ・「…」メニューの項目がぶつかる。
  §1.1141 の速度のキーと既定キーが重ならないこと (Shift+M) も取り込み時に確かめる。
