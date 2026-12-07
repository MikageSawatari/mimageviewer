# キー操作の冗長・keymap 外の判定の洗い出し (agy、2026-12-08)

agy (Gemini 4 Neon high、読み取り専用) の調査結果をそのまま残す。依頼と経緯は [agy-cli-usage.md](agy-cli-usage.md) §14。
12-07 に検索の途中で 5 時間枠を使い切り、12-08 に同じ会話の続きで「これ以上読まずに結論を」と頼んだ回答。
**統括の照合 (12-08)** は §14 に書いた。不具合の候補 2 (`LaToolBucket`) は誤り (`src/ui_adjustment_panel.rs` で消費している)。
ほかの指摘は未照合のものを含む。着手するものはバックログへ起票してから。

---

読み取り専用でここまでに確認できたソースと仕様書 (`docs/keymap-spec.md` 等) だけに基づき結論をまとめます。追加の読み取りや検索は行っておらず、未読箇所は末尾に明記します。

---

## 1. 不具合の候補（keymap を通らない判定・不整合など：6 件）

1. **テキスト注釈モードの削除 (`Delete` / `Backspace`) が keymap を通らず egui 直接消費**
   - **場所**: [src/ui_text.rs:2340-2349](../src/ui_text.rs)
   - **キー・操作**: 修飾なし `Delete` / `Backspace` による選択注釈の削除 (`ctx.input_mut(|i| i.consume_key(...))`)。
   - **根拠**: [docs/keymap-spec.md:1322](../docs/keymap-spec.md) の固定入力一覧にテキスト注釈の削除は含まれない。兄弟モードの消しゴム (`EraseDeleteShape`)・隠蔽 (`ConcealDeleteShape`)・補正レイヤー (`LaDeleteShape`、[src/ui_fullscreen.rs:38591-38594](../src/ui_fullscreen.rs) で再割り当てと競合検出のため移行済み) はすべて `KeyAction` 化されている。さらに egui のみ消費で Win32 側キューを残す（`KeyAction` 化は [src/ui_dialogs/context_shortcuts.rs:301](../src/ui_dialogs/context_shortcuts.rs) の表記変更を伴うため要相談）。
   - **確信度**: 中〜高（意図的保留か未移行かの経緯文書は未確認）。

2. **補正レイヤーの `KeyAction::LaToolBucket`（既定 `K`）が定義されているのにメイン消費側に見当たらない**
   - **場所**: 定義 [src/keymap.rs:5278](../src/keymap.rs), [6172](../src/keymap.rs), [8185](../src/keymap.rs) / 消費側 [src/ui_fullscreen.rs:38529-38583](../src/ui_fullscreen.rs)
   - **キー・操作**: 補正レイヤーのバケツツール切替（既定 `K`、`is_user_facing() == true`）。
   - **根拠**: `ui_fullscreen.rs:38529-38583` に他の 11 ツール (`LaToolBrush`〜`LaToolEllipse`) が並ぶが `LaToolBucket` だけ欠落。設定画面・ヘルプに表示されるのに押下や再割り当てが効かない可能性がある。
   - **確信度**: 中（[src/ui_adjustment_panel.rs](../src/ui_adjustment_panel.rs) 側での別消費有無と `LocalAdjustMaskTool` 定義は未読了）。

3. **別ウィンドウ (`detached`) 動画での `Enter` (`0x0D`) が keymap を通らず直接ウィンドウを閉じる**
   - **場所**: [src/app/native_video.rs:13032-13040](../src/app/native_video.rs), [13229-13240](../src/app/native_video.rs)
   - **キー・操作**: detached 動画での修飾なし `Enter` (`VK_RETURN = 0x0D`) → `CloseDetachedSession`。
   - **根拠**: [docs/keymap-spec.md:1315](../docs/keymap-spec.md) は最低限の固定脱出を `Esc` と修飾なし矢印とし、`Enter` は文脈ごとの `KeyAction` 化対象としている。通常動画の `Enter` は `VideoPlayPause` かつ `VideoCloseFullscreen` も別 Action だが、detached 動画だけ先頭で生 VK `0x0D` を奪うため再割り当てが効かない。
   - **確信度**: 中（detached 固有仕様としてテスト固定されている可能性があり、仕様変更なら要相談）。

4. **パイプラインデバッグ出力 (`Ctrl+Alt+Shift+D`) が keymap・`keyboard_input` を素通り**
   - **場所**: [src/pipeline_debug.rs:104-125](../src/pipeline_debug.rs)（呼出: [src/ui_fullscreen.rs:38376-38379](../src/ui_fullscreen.rs)）
   - **キー・操作**: `Ctrl+Alt+Shift+D`（画像パイプラインデバッグ出力）。
   - **根拠**: [docs/keymap-spec.md:1303-1326](../docs/keymap-spec.md) の固定入力表に記載がない（ヘルプでは [src/ui_dialogs/context_shortcuts.rs:49](../src/ui_dialogs/context_shortcuts.rs) に固定表示）。`i.events.retain` で直接抜いており IME / `keyboard_owner` / Win32 側消費のいずれも通らない。固定維持なら仕様書追記＋`consume_fixed_chord` 経由への統一が妥当。
   - **確信度**: 高（バイパスの事実）。

5. **補正レイヤーの `?` ヘルプに、keymap 化済みの `Delete` (`LaDeleteShape`) が固定行としても残存**
   - **場所**: [src/ui_dialogs/context_shortcuts.rs:261-264](../src/ui_dialogs/context_shortcuts.rs)（実装: [src/ui_fullscreen.rs:38591-38599](../src/ui_fullscreen.rs), [src/keymap.rs:8197](../src/keymap.rs)）
   - **キー・操作**: 補正レイヤーの図形マスク削除 (`LaDeleteShape`、既定 `Delete`)。
   - **根拠**: `LOCAL_ADJUST_HELP_SCOPES` から動的表示されるにもかかわらず `LOCAL_ADJUST_FIXED_SHORTCUT_ROWS` に `"Delete"` が残っており、再割り当て・無効化後も旧キーが表示され続ける。
   - **確信度**: 高。

6. **テキスト注釈・音楽ノーマライズモーダルの固定 `Esc` が `consume_fixed_escape` を通らず egui のみ消費**
   - **場所**: [src/ui_text.rs:2353-2366](../src/ui_text.rs), [src/ui_music_panels.rs:2967](../src/ui_music_panels.rs)
   - **キー・操作**: 固定 `Esc`（注釈選択解除/終了、音楽ノーマライズ取消）。
   - **根拠**: 他の編集・全画面モードは [src/keyboard_input.rs:599-634](../src/keyboard_input.rs) の `consume_fixed_escape` / `consume_fullscreen_raw_key` で egui と Win32 両キューを同時消費するが、この 2 箇所は egui の `consume_key` のみで Win32 側 edge が残る。さらに `ui_text.rs:2306` は `memory.focused().is_some()` 全般を `editing_text` とみなすため非テキスト widget フォーカス時に Esc が塞がる。
   - **確信度**: 高（実装不統一の事実）。

---

## 2. 改善候補（効果が大きく危険が小さい順：8 件）

1. **native 動画キー分岐の到達不能アーム削除と同型アーム・2 パス解決の整理**
   - **場所**: [src/app/native_video.rs:13013-13147](../src/app/native_video.rs), [13334-13357](../src/app/native_video.rs), [13504-13563](../src/app/native_video.rs), [13771-13800](../src/app/native_video.rs), [13917-13966](../src/app/native_video.rs)
   - **何が冗長か**: 【事実】`13771-13800` の `VideoPlayPause` 2 アームは `13059-13067` と `13334-13357` で先に処理済みで到達不能。`13334-13346` と `13348-13357` も本体が同一（タイル判定は `execute_video_key_action:12908` 内で実施）。またシーク 6 本・シークストリップ 5 本・前半の 2 パス（`resolve_native_video_key_action` と `dispatch_native_video_key_event`）が同じ優先順位と固定 VK 条件を二重記述している。【推測】Enter/Space 分離やモーダルゲート追加時の履歴残存。
   - **単純にする案**: 到達不能アーム削除＋同型アームをパターン結合。次に `resolve_native_video_key_action` の戻り型に固定 VK 結果も含めて 1 パス化。
   - **挙動の変化**: なし。
   - **危険と守るテスト**: 優先順位・normalize モーダル許可集合の維持。`native_video.rs` の単体テスト群（16989 行以降）で保護。
   - **規模・確信度**: 到達不能削除は小・高／1 パス化は中・高。

2. **`Keymap` の `overrides.get` / `default_chords` 重複分岐 10 箇所と `consume_action(_no_repeat)` の共通化**
   - **場所**: [src/keymap.rs:9773-9809](../src/keymap.rs), [9899-9972](../src/keymap.rs), [9987-10018](../src/keymap.rs), [10134-10177](../src/keymap.rs), [10247-10353](../src/keymap.rs)
   - **何が冗長か**: 【事実】同じ `overrides.get(&action)` / `action.default_chords()` 分岐が 10 メソッドに重複（`take_key_hold_edges:10134-10138` は `effective_chords` を手書き再実装、`matches_vk_action_parts:10268-10285` は `#[cfg(test)]` で二重走査）。`consume_action` と `consume_action_no_repeat` も `allow_repeat` とログ名以外同一。
   - **単純にする案**: アロケーションなしの内部 helper（例: `find_effective_chord` / `any_effective_chord`）を追加し、10 箇所と `consume_action_with_repeat` を集約。
   - **挙動の変化**: なし。
   - **危険と守るテスト**: 低。`keymap.rs` のテスト群（11784 行以降）で保護。
   - **規模・確信度**: 小・高。

3. **`KeyAction` / `KeyContext` の重複メソッド・重複配列・冗長分岐の整理**
   - **場所**:
     - [src/keymap.rs:4308-4313](../src/keymap.rs) (`from_ini_name`) と [5296-5301](../src/keymap.rs) (`parse_ini_name`)
     - [src/keymap.rs:63-77](../src/keymap.rs) と [10484-10498](../src/keymap.rs)（13 要素 `KeyContext` 配列）
     - [src/keymap.rs:11522-11566](../src/keymap.rs)（`is_context_shortcuts_help_question_chord` の `if` と `else` が `Slash.to_vk() == 0xBF` で論理同一）
     - [src/app/update_phases.rs:1249-1276](../src/app/update_phases.rs) と [src/app/operation_script_grid.rs:50-71](../src/app/operation_script_grid.rs)（`GridColumnCount1..20` 表重複、`update_phases.rs` 側は列数値を破棄）
     - [src/app/operation_script_grid.rs:9-41](../src/app/operation_script_grid.rs)（24 分岐）と [src/keymap.rs:4287-4293](../src/keymap.rs)
   - **何が冗長か**: 【事実】完全同一実装の公開関数、同一配列の二重定義、同じ判定の `if/else`。
   - **単純にする案**: `from_ini_name` / `parse_ini_name` を片方に委譲、`KeyContext::ALL` 定数化、`KeyAction::grid_column_count()` とレーティング変換を `keymap.rs` へ集約、冗長な `question_chord` 分岐削除。
   - **挙動の変化**: なし。
   - **危険と守るテスト**: 極低。`keymap.rs`・`operation_script_grid.rs`・`update_phases.rs` の各テストで保護。
   - **規模・確信度**: 小・高。

4. **音楽ビューの重複ガード 11 箇所と、egui 動画／音楽のシーク・タイル矢印消費の共通化**
   - **場所**: [src/ui_fullscreen.rs:38789-38799](../src/ui_fullscreen.rs) と [38855-39239](../src/ui_fullscreen.rs)（音楽）、[64321-64547](../src/ui_fullscreen.rs)（egui 動画）
   - **何が冗長か**: 【事実】`38789` の `music_fullscreen_editor_or_modal_blocks_input`（[65191-65199](../src/ui_fullscreen.rs)）で既に `!egui_wants_keyboard_input && !ime_input_active && !music_bookmark_modal_open` を検証し早期 return 済みなのに、直後の 11 ブロックが同じ条件を毎回再評価している。シーク 6 Action＋固定 `←→` の消費も音楽 (`39150-39208`) と動画 (`64504-64547`) で重複し、タイル左右 (`64438-64491`) も 24 行×2 で完全対称。
   - **単純にする案**: 音楽キー群を `if fs_music_view_active && self.fs_context_menu_idx.is_none()` 1 ブロックへ括り、シーク消費・タイル矢印消費を小 helper 化。
   - **挙動の変化**: なし（`music_ctrl_wheel_gate_reached` の代入位置 `39135` は維持）。
   - **危険と守るテスト**: 低。`ui_fullscreen.rs` の音楽ビュー・動画キー・IME テストで保護。
   - **規模・確信度**: 小〜中・高。

5. **`input_main_grid_shortcuts` のフォーカス／モーダル前提ガード 11 箇所の共通化**
   - **場所**: [src/app/update_phases.rs:972-1241](../src/app/update_phases.rs)
   - **何が冗長か**: 【事実】7 条件ガード（`address/search/favsearch/global_search/tag_view` フォーカス、`main_viewer_blocked`、`any_dialog_open`）が 8 箇所、`global_search.has_focus` を除いた変種が 3 箇所（`1067`, `1217`, `1236`）に並んでいる。
   - **単純にする案**: 判定をローカル述語 1 本（`allow_global_search_focus: bool` 引数付き）にまとめ、差分を明示化。
   - **挙動の変化**: なし。
   - **危険と守るテスト**: 低。`update_phases.rs` の検索フォーカス中テストで保護。
   - **規模・確信度**: 小・高。

6. **ページ一覧 (`page_overview.rs`) の active / passive キー解決とコマンド変換の共通化**
   - **場所**: [src/ui_fullscreen/page_overview.rs:297-391](../src/ui_fullscreen/page_overview.rs)（passive）と [792-812](../src/ui_fullscreen/page_overview.rs), [872-916](../src/ui_fullscreen/page_overview.rs)（active）
   - **何が冗長か**: 【事実】Esc 消費 → `consume_page_overview_action` → 8 Action の `PageOverviewCommand` / カーソル移動への変換 → 固定 4 矢印消費が active と passive に二重実装されている。
   - **単純にする案**: 共通の入力解決関数で `Escape` / `CursorMove` / `Command` / `Action` の 1 結果に集約し、active/passive は実行かキュー投入だけ分岐。
   - **挙動の変化**: なし。
   - **危険と守るテスト**: 低。[src/ui_fullscreen/page_overview.rs:1749-1850](../src/ui_fullscreen/page_overview.rs) と `detached_page_overview.rs` のテストで保護。
   - **規模・確信度**: 小〜中・高。

7. **編集モード横断の定型処理（ツール表引き・矢印移動・Undo/Redo・編集入場 4 分岐）の共通化**
   - **場所**:
     - ツール `if consume_action` 連打: [src/ui_fullscreen.rs:38529-38583](../src/ui_fullscreen.rs)（11 件）、[src/ui_erase.rs:952-961](../src/ui_erase.rs)（10 件）、[src/ui_conceal.rs:855-896](../src/ui_conceal.rs)（10 件）
     - `ctrl_held` OS/egui 分岐＋矢印 nudge: [src/ui_erase.rs:889-923](../src/ui_erase.rs), [src/ui_conceal.rs:814-848](../src/ui_conceal.rs), [src/ui_fullscreen.rs:38604-38636](../src/ui_fullscreen.rs)
     - Redo→Undo 消費: [src/ui_erase.rs:819-842](../src/ui_erase.rs), [src/ui_conceal.rs:749-772](../src/ui_conceal.rs), [src/ui_text.rs:2318-2337](../src/ui_text.rs)
     - 編集入場 4 分岐: [src/ui_fullscreen.rs:40547-40637](../src/ui_fullscreen.rs)
     - `FsKeyAction` 明示初期化: `ui_erase.rs:754-766`, `ui_conceal.rs:678-690`, `ui_crop.rs:438-450`, `ui_sns_split.rs:840-852`（`ui_text.rs:2289` は `default()`）
   - **単純にする案**: `(KeyAction, Tool)` 配列ループ化、矢印 nudge・Redo/Undo 消費・編集入場ガードを共通小 helper 化、`FsKeyAction::default()` に統一。
   - **挙動の変化**: なし。
   - **危険と守るテスト**: 低〜中。各編集モードのキー入力テスト・連続読み拒否テストで保護。
   - **規模・確信度**: 中・高。

8. **`Keymap` 内部の Win32＋egui 二重キュー消費骨格と先頭 Action フィルタの共通化**
   - **場所**: [src/keymap.rs:9301-9346](../src/keymap.rs), [10583-10733](../src/keymap.rs), [10825-11124](../src/keymap.rs)
   - **何が冗長か**: 【事実】`is_frame_active` → `frame_had_key_down` → Win32 消費 → egui 双子除去＋Tab フォーカス取消 → `frame_active_blocks_egui_fallback` → `egui_key_event_fallback_allowed` → egui `events.retain` の流れが 4 メソッドに重複。`resolve_first_action_for_chord` / `consume_first_action(_no_repeat)` も同一 4 条件フィルタを反復。
   - **単純にする案**: 共通の内部消費骨格 helper とスコープ一致述語へ抽出（page-turn 固有の `still_held` 記録は外側に明示維持）。
   - **挙動の変化**: なし。
   - **危険と守るテスト**: 中（全キー消費の基盤）。`keymap.rs` と `key_input.rs` の全テストで保護。
   - **規模・確信度**: 中・高。

---

## 3. 複雑に見えるが必要なもの（4 件）

1. **Win32 `key_input` キューと egui イベントキューの二層処理・双子除去 (`claim_egui_twin_key_events`)**
   - **場所**: [src/keymap.rs:10583-11124](../src/keymap.rs) / [src/key_input.rs](../src/key_input.rs)
   - **理由**: egui は `NumpadEnter` → `Enter` や `Numpad0..9` → `Num0..9` を畳み込み、JIS 固有キー (`^`, `@`, `¥`, `＼`) も識別できない。また Win32 edge は送信元 HWND / `ViewportId` を保持して別ウィンドウ誤発火を防ぐ。片方だけ消費すると他方の双子が残って二重発火するため二層維持が必要。

2. **ページ送り専用の `PageTurnEdgeHold` と `PageTurnConsumeResult`**
   - **場所**: [src/keymap.rs:8248-8340](../src/keymap.rs), [10583-10733](../src/keymap.rs)
   - **理由**: 消費と描画の隙間でキーを離したときの画質切替矛盾（実機再現済み）と、離し済みオートリピートの余韻送りを防ぐため、通常の `bool` 消費とは別に「押下種別・離し済み・押下継続」を運ぶ必要がある。

3. **型付き許可証 (`EditHistoryKeyPermit` / `FullscreenRawKeyPermit`) と `PopupEscapeInputPolicy`**
   - **場所**: [src/keyboard_input.rs:165-218](../src/keyboard_input.rs), [477-541](../src/keyboard_input.rs)
   - **理由**: `TextEdit` / IME / ポップアップを守りながら、スライダー等の非テキスト `FocusedUi` でも Undo/Redo と固定 Esc・矢印を生かすための所有権境界。ポップアップも pass 開始時スナップショットで「開いていたメニューを閉じた Esc が親へ漏れる」事故を防いでいる。

4. **切り取り専用の `crop_space_pan_held` と、非公開 `VideoCompare*` アクション**
   - **場所**: [src/keymap.rs:4315-4323](../src/keymap.rs), [10068-10121](../src/keymap.rs) / [src/ui_fullscreen.rs:64589-64598](../src/ui_fullscreen.rs) / [src/app/native_video.rs:13856-13872](../src/app/native_video.rs)
   - **理由**: 切り取りだけは `CropSpacePan` と `CropForceCreateHold`（既定 `Ctrl`）の同時押しでパンを優先する仕様。`VideoCompare*` は `is_user_facing()==false` だが、動画上で `X`/`C` が静止画比較へ漏れないよう無操作消費する役割を持つ。

---

## 4. 未確認の範囲

- [src/app.rs](../src/app.rs) のキーボードハンドラ本体（`handle_keyboard`・`handle_delete_key`・`handle_meta_undo_keys`・`handle_copy_action_keys`・`dialog_enter_pressed` / `dialog_escape_pressed`・`consume_context_shortcuts_help_key` 等）
- [src/ui_adjustment_panel.rs](../src/ui_adjustment_panel.rs) の非テスト全体および `LocalAdjustMaskTool` の全バリアント定義（`LaToolBucket` の他所消費有無）
- [src/ui_main.rs](../src/ui_main.rs) の未読部分（アドレスバー・検索バー一部以外のグリッド本体・詳細表示等）
- [src/ui_dialogs/](../src/ui_dialogs/mod.rs) 配下の各ダイアログ（`context_shortcuts.rs` 以外：`preferences.rs`・削除確認・各種モーダル）
- [src/app/gamepad_input.rs](../src/app/gamepad_input.rs) 非テスト部分・`src/app/book_preferred_rating.rs`・その他未読の `src/app/*.rs`
- `KeyboardOwner::shortcut_permit` ([src/keyboard_input.rs:512-521](../src/keyboard_input.rs))・`Keymap::consume_fixed_chord`・`key_input::consume_key_down` 等のリポジトリ全体での未使用判定（`src/app.rs` 等が未読のため断定せず保留）
