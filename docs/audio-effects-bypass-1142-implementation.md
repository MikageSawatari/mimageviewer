# §1.1142 実装引き継ぎ

2026-12-18。この worktree 内だけを編集。cargo・テスト・整形検査・グリフ検査・PNG 生成は未実行。git commit 等の操作、他担当への依頼は行っていない。

## 変更

App の保存しない AtomicBool をローカル chain だけに共有。通常ブロックの両段を一度の読み取りで飛ばし、復帰は既存 block permit で共通 reset を実施する。seek 初回の条件・世代更新・失敗報告は呼出側に残す。tail は開始時の値、flush は最後の実ブロックが FX 一時オフだった場合だけ抑止する (実装指摘 r1 に対応)。DSP 取得・handoff は変更しない。

キーは VideoAudioEffectsToggle / FsVideo / Shift+M。既存表示名は変更せず、新規表示名は正本の設計書にある mIV Sound・VST3 入りの文言を使用。両 HUD の FX と通常スクリプトを同じ App 入口へ接続。同期イベントと RingActionId には追加しない。native metadata の既存比較で HUD を dirty にする。

## 音声経路の判定箇所

| 場所 | 扱い |
| --- | --- |
| `src/video/audio.rs:57` | LocalDspControl の適用可能性。変更しない |
| `src/video/audio.rs:267` | 新規適用段の検出。変更しない |
| `src/video/audio.rs:381` | handoff reset の段選択。変更しない |
| `src/video/audio.rs:1185` | handoff reset と遅延 trace。変更しない |
| `src/video/audio.rs:1565` | AudioDspChain の段選択。effects_bypass を参照させない |
| `src/video/audio.rs:1849` | 起動診断。変更しない |
| `src/video/audio.rs:2035` | seek と復帰で共有する両 bridge reset。呼出側の取得済み permit が必須 |
| `src/video/audio.rs:2291` | 既存 seek/初回の条件。維持、失敗報告と世代更新もこの側 |
| `src/video/audio.rs:2584` | 通常ブロックの権利取得。変更しない |
| `src/video/audio.rs:2637` | 実ブロックにつき 1 回だけ読み、両段に同じ値を使用 |
| `src/video/audio.rs:2686` | ユーザー VST3 の適用。オフ中は既存の素通し分岐/PDC 0 |
| `src/video/audio.rs:2794` | mIV Sound の遅延審査・前段保護・処理・health をまとめて飛ばす |
| `src/video/audio.rs:2856` | 不適用時の前段保護 reset。一時オフ中には追加 reset しない |
| `src/video/audio.rs:2893` | 最終リミッタ。維持 |
| `src/video/audio.rs:2938` | 最後の実ブロックの適用段/遅延を記録。一時オフの段は 0 |
| `src/video/audio.rs:2962` | tail 開始時に値を確定。途中では読み直さない |
| `src/video/audio.rs:1321` | 一時オフなら上流排出だけを 0 にする。最終リミッタと完了を保持 |
| `src/video/audio.rs:2994` | tail の各回の permit/serial/cancel 検査を維持 |
| `src/video/audio.rs:3000` | tail の bridge 世代/有効性/スロット/遅延検査を維持 |
| `src/video/audio.rs:3039` | EOS 完了遷移。維持 |
| `src/video/audio.rs:3167` | 処理した chunk の遅延公開。既存の経路を維持 |
| `src/video/audio.rs:3753` | 終了 flush。最後の実ブロックが FX による素通しだった場合だけ抑止 |
| `src/video/audio.rs:4025` | 出力で採用する chunk 遅延。維持 |
| `src/video/audio.rs:4096` | 出力時の時計補正。維持 |
| `src/video/mod.rs:13211` | ローカル取得要求。変更しない |
| `src/video/mod.rs:13396` | 取得後の停止/reset/再 seek/再開。変更しない |
| `src/video/mod.rs:15372` | player tick の取得判断。変更しない |
| `src/video/dsp/mod.rs:1047` | 段の有効数。変更しない |
| `src/video/dsp/mod.rs:1084` | スロット有効性と遅延上限の審査。製品経路は変更しない、test 専用模擬境界のみ追加 |
| `src/video/dsp/mod.rs:1877` | 有効 bridge の reset。変更しない |
| `src/video/dsp/mod.rs:1917` | 各 loaded bridge の排出。変更しない |
| `src/video/dsp/mod.rs:3334` | 有効スロットの処理。製品経路は変更しない、test 専用模擬境界のみ追加 |
| `src/remote_ipc/ui.rs:1463` | リモートのユーザー VST3 採用。列挙のみ |
| `src/remote_ipc/ui.rs:1474` | リモートの mIV Sound 採用。列挙のみ |
| `src/video/clockless_transcode.rs:271` | リモート processor 境界とユーザー段 available。列挙のみ |
| `src/video/clockless_transcode.rs:348` | 共有 Sound snapshot/process/latency。列挙のみ |
| `src/video/clockless_transcode.rs:411` | リモート共有 lease。列挙のみ |
| `src/video/clockless_transcode.rs:529` | 変換構成でのユーザー段採用。列挙のみ |
| `src/video/clockless_transcode.rs:1707` | リモートの両段採用、遅延審査、前段保護、最終リミッタ。列挙のみ |
| `src/video/clockless_transcode.rs:1899` | リモート tail の世代/遅延検査。列挙のみ |
| `src/video/stream/session.rs:267` | 配信世代への構成引渡し。列挙のみ |
| `src/video/stream/session.rs:900` | 配信 worker 起動。列挙のみ |

設計 §1 のほかに確認した箇所は、DspBridge 内部の slot/遅延選択、起動・handoff の診断、および最終リミッタの process。前者は製品動作を変更せず、最終リミッタは既存動作を維持する。`app/agent_sound_chain.rs` の遅延審査、`effetune/sound_service.rs` の遅延参照、`app/update_phases.rs` の診断値も確認し、変更していない。

## テスト (すべて未実行)

- `effects_bypass_seek_first_block_does_not_double_reset` — `src/video/audio.rs:4527`
- `effects_bypass_pump_shares_block_value_and_restores_without_handoff` — `src/video/audio.rs:4577`
- `effects_bypass_mid_block_change_does_not_split_stages` — `src/video/audio.rs:4636`
- `effects_bypass_tokenless_pump_never_resets_or_processes` — `src/video/audio.rs:4671`
- `effects_reset_uses_held_permit_during_another_reservation` — `src/video/audio.rs:4702`
- `effects_bypass_tail_freezes_at_start_and_keeps_final_limiter_drain` — `src/video/audio.rs:5171`
- `audio_effects_1142_default_binding_and_publication` — `src/keymap.rs:11929`
- `audio_effects_toggle_native_repeat_and_egui_surfaces_share_app_value` — `src/app/native_video.rs:18189`
- `audio_effects_toolbar_bypass_replaces_running_status_and_covers_idle` — `src/effetune/mod.rs:2894`
- `music_hud_fx_click_returns_toggle_intent` — `src/ui_music_panels.rs:3655`
- `audio_effects_hud_states_dark` — `tests/ui_snapshot.rs:7212`
- `audio_effects_hud_states_light` — `tests/ui_snapshot.rs:7220`

既存の `operation_script_media_resolved_bodies_match_real_video_and_music_key_handlers` に FX と値の観測を追加。native/音楽 HUD の詰め込み・単調な省略順・座標テストにも FX を追加。seek 重複の回避は状態遷移テスト、既存 permit は別予約を作った状態で両段 reset を検証する。実機の音切れ/時計追従は未確認。

## スナップショット候補

新規 `audio_effects_hud_states_dark` / `audio_effects_hud_states_light`。既存候補は次のとおり。狭幅では FX が最初に落ちるため、PNG が同じものもあり得る。

- `music_locked_panel_full_width_huds_dark`
- `music_locked_panel_full_width_huds_narrow_dark`
- `normalize_hud_navigation_native_narrow_dark`
- `tracks_hud_native_543pt_dark`
- `tracks_hud_native_360pt_dark`
- `tracks_hud_music_543pt_dark`
- `tracks_hud_music_360pt_dark`
- `normalize_hud_navigation_music_narrow_dark`
- `music_hud_layout_playback_575pt_dark`
- `music_hud_layout_playback_860pt_dark`
- `music_hud_layout_playback_870pt_dark`
- `normalize_hud_navigation_music_870pt_same_layout_dark`
- `normalize_hud_navigation_music_10pt_icons_dark`
- `normalize_hud_navigation_music_360pt_overlap_dark`
- `normalize_hud_navigation_music_1000pt_time_dark`
- `normalize_hud_navigation_music_400pt_time_dark`

## 文書

マニュアル `effetune.html` / `fullscreen.html` / `music.html` / `shortcuts.html` / `settings.html` に FX・キー・再起動で戻ること・メーター停止・音切れの制約・配信対象外を説明または参照追加。`docs/keymap-spec.md` の動画表、`docs/key-customization-impl-plan.md` の一覧、`docs/video-architecture.md`、EffeTune §4、VST3 文書と README 索引を更新。バックログと設計書の状態行は触っていない。

## 判断と残る確認

- 設計を止める前提不一致は見つかっていない。前段保護は設定が無効でも固定遅延を持つ既存実装なので、wet のテストはその 5ms を含める。一時オフ中は前段全体を飛ばす。
- 既存の通知 publisher が native HUD と音楽側への振り分けを持つため、通知はその入口へ一度だけ渡す。
- parked 音楽の読み取り用 chrome に App 共通表示値を渡すだけで、detached の述語・viewport lifecycle・HWND・focus は変更していない。
- 自動検証、整形、グリフ検査、PNG 作成と目視、実機確認は設計担当の実行待ち。結果を先取りした成功判断はしていない。

## 変更ファイル一覧

- `docs/README.md`
- `docs/effetune-integration-plan.md`
- `docs/key-customization-impl-plan.md`
- `docs/keymap-spec.md`
- `docs/keymap.ini.default`
- `docs/video-architecture.md`
- `docs/vst3-integration.md`
- `htdocs/mimageviewer/manual/effetune.html`
- `htdocs/mimageviewer/manual/fullscreen.html`
- `htdocs/mimageviewer/manual/music.html`
- `htdocs/mimageviewer/manual/settings.html`
- `htdocs/mimageviewer/manual/shortcuts.html`
- `src/app.rs`
- `src/app/native_video.rs`
- `src/app/search_nav_entry_inventory_tests.rs`
- `src/effetune/mod.rs`
- `src/keymap.rs`
- `src/operation_script/contract.rs`
- `src/ui_fullscreen.rs`
- `src/ui_fullscreen/operation_script_media_tests.rs`
- `src/ui_music_panels.rs`
- `src/video/audio.rs`
- `src/video/dsp/mod.rs`
- `src/video/mod.rs`
- `src/video/native_presenter/bottom_hud.rs`
- `src/video/native_presenter/overlay_draw.rs`
- `src/video/native_presenter/render_core.rs`
- `tests/ui_snapshot.rs`
- `docs/audio-effects-bypass-1142-implementation.md` (本書)
