# §1.1142 実装指摘 r1 対応

Astra と agy の全文を読み、該当コードで確認した。agy 原文は CP932 として読み直した。指摘を誤りとして退けたものはない。Astra P1-2 の PNG は設計担当の作成・目視待ち、代替 egui VST3 パネルは指定の範囲外。バックログと設計の状態行は変更していない。

## 修正内容

1. テスト内での egui キー消費・実行の組立てを削除。動画・音楽・動画→音声の `handle_fs_key_input` に通常押下→保持→解放→再押下を送る。egui の keys_down による repeat 再計算を利用する。実行 helper は private に戻した。
2. flush は従来の有効 bridge の選択を維持し、最後の実ブロックが FX による素通しだった場合だけ抑止。実ブロック無しは従来どおり。設計 §2.3 と前回引き継ぎ書の説明も修正。
3. 音楽 VST shell は Escape と FX のキーのみ許可し、FX repeat と既存入力制限は維持。通常キーと同期スクリプトの許可範囲は広げない。
4. パネルの表示位置は説明行込みの高さで収め、保存補正の判定と補正保存位置は説明行なしの高さで算出。ドラッグ終了時は実際の位置を保存。毎フレームの panel 複製はせず高さの計算を共有。
5. テスト専用の thread-local pump 観測点で実ブロックの permit 取得後と tail 開始後を観測。実 pump で tail 開始時の値、時計の EOS 完了、seek と復帰 reset の重複なし、別予約中の保持 permit を検証するテストを追加。player tick を含む取得回数・seek serial の不変性テストも追加。
6. README の表区切りを修正。復帰失敗ログを seek から区別。native FX command に HUD activity を追加。
7. 通常操作スクリプト一覧をマニュアル・設計表へ追加。同期イベント一覧はそのまま。ショートカット説明をマウス見出しの前へ移動し、fullscreen の字下げを修正。HUD 3状態とパネル高さ/保存命令の補助テストを追加。

## テスト (追加・変更、すべて未実行)

- `audio_effects_toggle_native_repeat_and_script_share_app_value` — `src/app/native_video.rs:18213`
- `audio_effects_music_vst_shell_key_allows_only_fx_without_repeat` — `src/app/native_video.rs:18259`
- `audio_effects_real_egui_handlers_ignore_held_key_in_all_media_views` — `src/ui_fullscreen/operation_script_media_tests.rs:839`
- `effects_flush_preserves_normal_and_empty_exit_but_skips_fx_dry_exit` — `src/video/audio.rs:4976`
- `effects_real_pump_seek_restore_resets_each_stage_once` — `src/video/audio.rs:4990`
- `effects_real_pump_restore_keeps_permit_when_another_owner_reserves` — `src/video/audio.rs:5004`
- `effects_real_pump_tail_latches_switch_and_completes_clock_eos` — `src/video/audio.rs:5024`
- `effects_tail_plan_preserves_final_limiter_drain` — `src/video/audio.rs:5488`
- `effects_bypass_player_tick_does_not_request_handoff_or_seek` — `src/video/mod.rs:19896`
- `effects_vst_panel_note_height_is_22_points_when_unconstrained` — `src/video/native_presenter/overlay_draw.rs:10619`
- `effects_vst_panel_bottom_toggle_does_not_emit_saved_position` — `src/video/native_presenter/overlay_draw.rs:10626`
- `audio_effects_hud_state_derives_unconfigured_configured_and_bypassed` — `src/effetune/mod.rs:2894`

元の `audio_effects_toggle_native_repeat_and_egui_surfaces_share_app_value` は egui の不適切な組立て部分を削除し、native / script / command のテストへ改名した。純粋 tail のテストは未使用 flag を削除して `effects_tail_plan_preserves_final_limiter_drain` に改名し、実 pump のテストを別に追加した。

player tick のテストは、実 bridge の適用可能性を使い、既存の handoff worker 起動失敗 fixture で初回取得を終端化してから反転する。取得そのものが正常完了した後の実機再生を模擬するものではないが、tick の新規適用検出が切り替えを取得として扱う退行は検出対象になる。別予約中の復帰テストは、実 block permit の取得後に別 owner の予約を作り、再取得不可の状態でも両段の reset が実行されることを見る。

tail テストは 100ms の模擬遅延を使い、開始直後に chain の値を反転させて最後まで処理させる。最後の実ブロックを捨てた後の tail 出力も確認し、時計側の完了と二重 EOS 開始拒否を確認する。

## スナップショット

今回 HUD の横配置は変更していない。前回報告の対象一覧から増減なし。新規 dark/light 2件と既存候補の PNG 生成・目視は設計担当へ引き継ぐ。

## 変更ファイル

- `src/app/native_video.rs`
- `src/ui_fullscreen.rs`
- `src/ui_fullscreen/operation_script_media_tests.rs`
- `src/video/audio.rs`
- `src/video/dsp/mod.rs`
- `src/video/mod.rs`
- `src/video/native_presenter/overlay_draw.rs`
- `src/effetune/mod.rs`
- `docs/README.md`
- `docs/audio-effects-bypass-1142-plan.md`
- `docs/audio-effects-bypass-1142-implementation.md`
- `docs/keymap-spec.md`
- `docs/operation-script-plan.md`
- `htdocs/mimageviewer/manual/operation-script.html`
- `htdocs/mimageviewer/manual/shortcuts.html`
- `htdocs/mimageviewer/manual/fullscreen.html`
- `docs/audio-effects-bypass-1142-review-r1-response.md` (本書)

今回 cargo・git・テスト・整形検査・グリフ検査・PNG 生成・他モデルや agent への依頼は行っていない。コンパイルと実行結果は未確認であり、成功とは判断していない。
