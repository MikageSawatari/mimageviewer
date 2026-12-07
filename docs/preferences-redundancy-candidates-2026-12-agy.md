# 環境設定ダイアログの冗長・不具合の候補の洗い出し (agy、2026-12-08)

agy (Gemini 4 Neon high、読み取り専用) の調査結果をそのまま残す (途中経過の行は除いた)。依頼と経緯は [agy-cli-usage.md](agy-cli-usage.md) §14。
**統括の照合 (12-08)**: 不具合の候補 1 (`overwrite_non_preferences_from` が `gamepad_enabled`・`fullscreen_primary_click` を live 値で引き継がない) は、
`src/settings.rs` の該当箇所に 2 項目が無いことを確認 (巻き戻りの実際の操作手順は未確認)。候補 4 (アンカー `general/image-folder-book` が
`src/ui_dialogs/preferences/pages.rs` 369 行と 408 行の 2 か所) も文字列の重複を確認。ほかは未照合。着手するものはバックログへ起票してから。

---

## 1. 不具合の候補 (5 件)

1. **操作カスタマイズ専用項目 (`gamepad_enabled` / `fullscreen_primary_click`) が環境設定 OK で巻き戻る**
   - **場所**: [settings.rs:12006-12010](../src/settings.rs), [preferences.rs:2807](../src/ui_dialogs/preferences.rs), [pages.rs:2590-2596](../src/ui_dialogs/preferences/pages.rs), [pages.rs:2661-2672](../src/ui_dialogs/preferences/pages.rs), [operation_customize_share.rs:48-51](../src/operation_customize_share.rs)
   - **影響**: 環境設定を開いたまま操作カスタマイズで上記 2 項目を変更・OK した後、環境設定で OK を押すと、環境設定を開いた時点の古い値で上書きされる可能性があります。
   - **根拠**: 操作カスタマイズが所有する項目のうち `overwrite_non_preferences_from` が live 値を引き継ぐのは `keymap` と `ring_shortcuts` のみで、後から追加された `gamepad_enabled` と `fullscreen_primary_click` が漏れています (`fullscreen_primary_click` は [settings_transfer.rs:493](../src/settings_transfer.rs) の取り込み対象でもあるため、`video_normal_wheel_action` と同様の 3 値解決が必要です)。
   - **確信度**: 高

2. **キー割り当て編集ダイアログの「このコマンドの競合」から競合先へ切り替わらず、未保存入力が消える**
   - **場所**: [pages.rs:5266-5273](../src/ui_dialogs/preferences/pages.rs), [pages.rs:5423-5429](../src/ui_dialogs/preferences/pages.rs), [pages.rs:3792-3805](../src/ui_dialogs/preferences/pages.rs)
   - **影響**: 競合相手ボタンを押しても開いている編集ダイアログの対象コマンドが変わらず、入力中のキー文字列だけが破棄されます。
   - **根拠**: 一覧側の `command_conflict_summary` ([pages.rs:4925](../src/ui_dialogs/preferences/pages.rs)) は `open_command_editor_dialog` で `operation_assignment_editor` を差し替えますが、編集ダイアログ内 ([pages.rs:5268](../src/ui_dialogs/preferences/pages.rs)) は `select_command_action` を呼ぶだけです。同関数は `command_selected` 更新と `command_edit_loaded_for = None` を行うだけで `operation_assignment_editor.target` を変えないため、次フレームに元コマンドの値が再読込されます。
   - **確信度**: 高

3. **`install_preferences_settings` の早期 return 時に環境設定 OK の副作用とダイアログ破棄が止まらない**
   - **場所**: [preferences.rs:2937-2945](../src/ui_dialogs/preferences.rs), [preferences.rs:3277](../src/ui_dialogs/preferences.rs), [preferences.rs:3385-3390](../src/ui_dialogs/preferences.rs), [preferences.rs:3566-3569](../src/ui_dialogs/preferences.rs), [preferences.rs:3696](../src/ui_dialogs/preferences.rs)
   - **影響**: 本の順序保存中の本棚変更や本追加フォローアップ拒否に該当すると、他の設定変更も保存されずダイアログが閉じ、削除予約済み LUT ファイルの削除 (`creative_lut_transaction.commit()`) や `advance_media_memory_clear_generation()` だけが走ります。
   - **根拠**: `commit_preferences_dialog` は `self.pref_state.take()` 後に戻り値 `()` の `install_preferences_settings` を呼び、早期 return を検知せず後続の確定処理へ進みます (`book_append_undo_in_progress` のみ [preferences.rs:3258](../src/ui_dialogs/preferences.rs) で事前検査済み)。
   - **確信度**: 高

4. **一般ページのアンカー `"general/image-folder-book"` が重複し、検索ジャンプ先がずれる**
   - **場所**: [pages.rs:369](../src/ui_dialogs/preferences/pages.rs), [pages.rs:408](../src/ui_dialogs/preferences/pages.rs), [preferences.rs:2642-2652](../src/ui_dialogs/preferences.rs)
   - **影響**: 複数ウィンドウモード使用中に検索からジャンプしても、上の全機能モード側 (無効化されたチェックボックス) へスクロールし、ハイライト枠が 2 か所に二重描画されます。
   - **根拠**: 両モードが同一アンカー文字列を使用し、`anchored` は最初の 1 か所で `pending_anchor` を消費する一方、ハイライト判定は全一致箇所に適用されます。
   - **確信度**: 高

5. **操作カスタマイズ OK で永続化失敗の警告がなく、Remote 使用中ガードも通っていない**
   - **場所**: [preferences.rs:4518-4522](../src/ui_dialogs/preferences.rs), [preferences.rs:4557-4586](../src/ui_dialogs/preferences.rs) (対照: [preferences.rs:3243-3249](../src/ui_dialogs/preferences.rs), [preferences.rs:3566-3568](../src/ui_dialogs/preferences.rs))
   - **影響**: DB 保存抑止中や書き込み失敗時にユーザーへ警告が出ず設定が消えます。また、環境設定の `apply_preferences_dialog` と異なり `admit_global_settings_commit()` の確認がありません。
   - **根拠**: `apply_operation_customize_bundle` は `self.settings.save()` を戻り値無視で呼んでおり、`save_checked()` による失敗通知を行っていません (Remote ガードがダイアログ起動側で別途閉じられているかは調査対象外ファイルのため未確認)。
   - **確信度**: 保存通知欠落は高 / Remote ガードは中

---

## 2. 改善候補 (効果が大きく危険が小さい順・8 件)

### 1) 未使用フィールド・到達不能分岐・未使用引数の削除
- **場所**: `operation_mouse_gesture_inputs` ([preferences.rs:1475](../src/ui_dialogs/preferences.rs), [pages.rs:3593-3596](../src/ui_dialogs/preferences/pages.rs), [pages.rs:6738-6740](../src/ui_dialogs/preferences/pages.rs) 他計 5 箇所)、到達不能の `old_keymap_settings != self.settings.keymap` ([preferences.rs:3531-3538](../src/ui_dialogs/preferences.rs))、環境設定側の `command_capture_slot.is_some()` ([preferences.rs:3954](../src/ui_dialogs/preferences.rs), [preferences.rs:4011](../src/ui_dialogs/preferences.rs))、未使用引数 `_keyboard_capture_blocked` ([pages.rs:3343](../src/ui_dialogs/preferences/pages.rs))。
- **何が冗長か**: [事実] `operation_mouse_gesture_inputs` は挿入・削除のみで参照箇所がなく、キーマップ比較も [settings.rs:12009](../src/settings.rs) で常に live 値が上書きされるため成立しません。[推測] 旧設計の名残です。
- **単純にする案**: 該当フィールド・分岐・引数を削除 (キー入力待ちは操作カスタマイズ側へ一本化済み)。
- **挙動・見た目の変化**: なし。
- **危険と守るテスト**: 危険極小。`preferences`・`pages` 既存単体テストとコンパイル確認。
- **規模・確信度**: 小 / 高

### 2) 5 段階シーク列・プレビューサイズ設定 (4 ブロック) の共通化
- **場所**: 計 4 か所 (約 240 行)。代表 3 か所: [pages.rs:10996-11063](../src/ui_dialogs/preferences/pages.rs), [pages.rs:11065-11125](../src/ui_dialogs/preferences/pages.rs), [pages.rs:11127-11187](../src/ui_dialogs/preferences/pages.rs) (残 1 か所: [pages.rs:11209-11267](../src/ui_dialogs/preferences/pages.rs))。
- **何が冗長か**: [事実] 5 段階の `ComboBox`、小見出し、5 行の `DragValue::new(...).range(min..=max).suffix(" px").labelled_by(label.id)` が 4 回ほぼ同一構造で繰り返されています。
- **単純にする案**: `fn draw_five_step_px_rows(ui: &mut egui::Ui, rows: [(&str, &mut u32); 5], range: RangeInclusive<u32>, wrapped: bool)` と段階選択 ComboBox helper に集約します。
- **挙動・見た目の変化**: なし (`wrapped` フラグで `horizontal` / `horizontal_wrapped` の差を保持)。
- **危険と守るテスト**: 危険極小。スナップショットテストと動画・見開きページの単体テスト。
- **規模・確信度**: 小 / 高

### 3) ラベル付き `ComboBox` と `DragValue` (MB 換算含む) の共通 helper 化
- **場所**: `ComboBox` 手書き反復は約 28 か所 (既存の [enum_combo](../src/ui_dialogs/preferences/pages.rs) は外部ツール 5 か所のみ利用)。代表 3 か所: [pages.rs:1797-1808](../src/ui_dialogs/preferences/pages.rs), [pages.rs:1996-2011](../src/ui_dialogs/preferences/pages.rs), [pages.rs:11786-11797](../src/ui_dialogs/preferences/pages.rs)。ラベル付き `DragValue` は約 25 か所 (代表 3 か所: [pages.rs:2081-2093](../src/ui_dialogs/preferences/pages.rs), [pages.rs:7767-7780](../src/ui_dialogs/preferences/pages.rs), [pages.rs:11620-11631](../src/ui_dialogs/preferences/pages.rs))、うち MB↔bytes 換算の重複 2 か所 ([pages.rs:8849-8877](../src/ui_dialogs/preferences/pages.rs), [pages.rs:8940-8980](../src/ui_dialogs/preferences/pages.rs))。
- **何が冗長か**: [事実] `let label = ui.label(...); ... .labelled_by(label.id)` と選択肢ループ、および 10 進 MB 換算が都度手書きされています。
- **単純にする案**: 既存レイアウトを崩さないようラベル左右を指定できる `labeled_combo(ui, id_salt, label, LabelSide, width, value, variants, to_label)` と `labeled_drag_value(...)`、`bytes_mb_drag_value(...)` を `pages.rs` 内に用意します。
- **挙動・見た目の変化**: なし (`id_salt`・幅・ラベル位置・折り返し有無をそのまま渡す)。
- **危険と守るテスト**: 危険小 (ID 変更による egui 状態ずれに注意)。UI スナップショットとアクセシビリティ関連テスト。
- **規模・確信度**: 中 / 高

### 4) 任意フォルダパス入力 UI (4 か所) と初期文字列化 (5 か所) の共通化
- **場所**: UI 側 4 か所 (代表 3 か所: [pages.rs:2463-2509](../src/ui_dialogs/preferences/pages.rs), [pages.rs:7620-7669](../src/ui_dialogs/preferences/pages.rs), [pages.rs:2328-2366](../src/ui_dialogs/preferences/pages.rs)、他 [pages.rs:649-680](../src/ui_dialogs/preferences/pages.rs))、初期化 5 か所 ([preferences.rs:2022-2052](../src/ui_dialogs/preferences.rs))。
- **何が冗長か**: [事実] 幅計算・`ime_focus::show_singleline`・`singleline_text_edit_context_menu`・空白 trim→`Option<PathBuf>` 反映・「既定に戻す」・「フォルダを開く」(`open_output_dir_async`) が、特にキャプチャ保存先と本棚フォルダで行単位で重複しています。
- **単純にする案**: `optional_folder_path_row(ui, &mut input, &mut option_path, FolderPathRowSpec { ... })` と `path_to_input(&Option<PathBuf>) -> String` にまとめます。
- **挙動・見た目の変化**: なし。
- **危険と守るテスト**: 危険小。IME フォーカス維持テスト・キャプチャ/本棚パス設定テスト・スナップショット。
- **規模・確信度**: 小〜中 / 高

### 5) 同型小ブロックの集約 (文脈タブ 3 関数・余白色 2 か所・AI モデル操作 4 か所)
- **場所**: 文脈タブ 3 関数 ([preferences.rs:4869-4909](../src/ui_dialogs/preferences.rs))、余白色ピッカー 2 か所 ([pages.rs:11711-11749](../src/ui_dialogs/preferences/pages.rs))、AI モデル 4 種の 3 連 bool 配線 ([pages.rs:8391-8408](../src/ui_dialogs/preferences/pages.rs), [pages.rs:8516-8539](../src/ui_dialogs/preferences/pages.rs))。
- **何が冗長か**: [事実] 3 つのタブ描画関数は型とラベル関数のみ異なる完全重複、余白色 2 か所も文言のみ差異、AI モデル 4 種は `(download, remove, open_folder)` の 3 フラグを個別に展開しています。
- **単純にする案**: `draw_context_tabs<T: Copy + PartialEq>(...)`、`draw_margin_color_picker(...)`、`enum ModelAddonAction { Download, Remove, OpenFolder }` へ統一します。
- **挙動・見た目の変化**: なし。
- **危険と守るテスト**: 危険極小〜小。操作カスタマイズ・見開き・AI ページ単体テスト。
- **規模・確信度**: 小 / 高

### 6) 操作カスタマイズ用状態初期化の分離 (`PreferencesState` の軽量化)
- **場所**: [preferences.rs:1335-1635](../src/ui_dialogs/preferences.rs), [preferences.rs:4383-4404](../src/ui_dialogs/preferences.rs)
- **何が冗長か**: [事実] 操作カスタマイズは `PreferencesState::from_settings` を呼ぶため、一切表示しない TRT/編集パックの `dir_size_bytes` 走査、manifest 読込、VRAM 取得、3 種の DB 件数取得を UI スレッド上で毎回実行しています。また 1 構造体に両ダイアログ約 100 フィールドが混在しています。
- **単純にする案**: まず `PreferencesState::for_operation_customize(&self.settings)` を設けて `enrich_for_display` を呼ばない経路に分離し、次段階で `OperationCustomizeState` 型へ切り出します。
- **挙動・見た目の変化**: なし (起動時の不要な同期 I/O を除去するのみ)。
- **危険と守るテスト**: 危険中 (共通参照する `pages.rs` のシグネチャ変更時)。操作カスタマイズ描画・適用テストとフレーム計測テスト。
- **規模・確信度**: 中 / 高

### 7) 18 個以上の単発要求 `bool` フラグを型付きアクションキューへ置換
- **場所**: 宣言 18+ 個 ([preferences.rs:1388-1452](../src/ui_dialogs/preferences.rs))、毎フレームのポーリング消費 16+ ブロック (代表 3 か所: [preferences.rs:4225-4240](../src/ui_dialogs/preferences.rs), [preferences.rs:4270-4306](../src/ui_dialogs/preferences.rs), [preferences.rs:4331-4375](../src/ui_dialogs/preferences.rs))。
- **何が冗長か**: [事実] `if let Some(ps) = self.pref_state.as_mut() { if ps.xxx_requested { ps.xxx_requested = false; ... } }` が項目ごとに繰り返されており、取りこぼしや順序依存が見通しにくくなっています。
- **単純にする案**: `enum PreferencesImmediateAction { ClearReadingHistory, ClearSearchHistory, StartTrtInstall, ... }` と `pending_actions: Vec<PreferencesImmediateAction>` を導入し、`drain_preferences_actions(&mut self)` の 1 つの `match` で網羅処理します。
- **挙動・見た目の変化**: なし (既存と同じフレーム末尾で同順に処理)。
- **危険と守るテスト**: 危険中。履歴クリア・AI パック導入/削除・診断書き出しの単体テスト。
- **規模・確信度**: 中 / 高

### 8) `search_index.rs` と `pages.rs` の見出し・アンカー文字列の二重管理解消
- **場所**: [search_index.rs:105-1978](../src/ui_dialogs/preferences/search_index.rs) (約 120 件) と各ページの `anchored` / ラベル (代表 3 か所: [search_index.rs:117](../src/ui_dialogs/preferences/search_index.rs)↔[pages.rs:338](../src/ui_dialogs/preferences/pages.rs)、[search_index.rs:400](../src/ui_dialogs/preferences/search_index.rs)↔[pages.rs:1996](../src/ui_dialogs/preferences/pages.rs)、[search_index.rs:1460](../src/ui_dialogs/preferences/search_index.rs)↔[pages.rs:11711](../src/ui_dialogs/preferences/pages.rs))。
- **何が冗長か**: [事実] 定数共有は 2 件のみで約 118 件が文字列リテラル二重記載のため、[search_index.rs:2270-2375](../src/ui_dialogs/preferences/search_index.rs) に `include_str!` 部分一致検査と 12 分岐の例外ルールが必要になっています。また `thumb_show_media_duration` ([pages.rs:1768](../src/ui_dialogs/preferences/pages.rs)) は `anchored`・検索インデックス双方から漏れています。
- **単純にする案**: `struct PrefItemMeta { anchor: &'static str, label: &'static str }` を定数モジュールに 1 か所定義し、`PREF_SEARCH_INDEX` と各ページ双方から参照します。
- **挙動・見た目の変化**: なし (`thumb_show_media_duration` の検索追加のみ検索結果が増えるため別コミット推奨)。
- **危険と守るテスト**: 危険小。`search_index` 全テストとアンカー一意性テスト。
- **規模・確信度**: 中〜大 / 高

> **相談が要る案 (見た目・挙動が変わるため上記から分離)**:
> - [pages.rs:2153](../src/ui_dialogs/preferences/pages.rs)・[pages.rs:8191](../src/ui_dialogs/preferences/pages.rs)・[pages.rs:9905](../src/ui_dialogs/preferences/pages.rs) 等の直書き RGB/gray を `ui.visuals()` へ統一する案 (配色変化・スナップショット更新が必要)。
> - ページ内確認モーダル 4 か所 ([pages.rs:1951](../src/ui_dialogs/preferences/pages.rs), [pages.rs:8336](../src/ui_dialogs/preferences/pages.rs), [pages.rs:8615](../src/ui_dialogs/preferences/pages.rs), [pages.rs:9755](../src/ui_dialogs/preferences/pages.rs)) を [preferences.rs:3114](../src/ui_dialogs/preferences.rs) と同じ `egui::Modal` helper に揃える案 (枠・配置・背景操作ブロックが変わる)。

---

## 3. 複雑に見えるが必要なもの (4 件)

1. **`for_commit` / `enrich_for_display` 分離と `prepare_preferences_settings_for_commit` / `overwrite_non_preferences_from` / `FavoriteViewState` ルーティング** ([preferences.rs:2014](../src/ui_dialogs/preferences.rs), [preferences.rs:2800-2893](../src/ui_dialogs/preferences.rs), [settings.rs:11866-12156](../src/settings.rs)): ヘッドレス・AI 経由の適用で表示用調査を走らせないため、また環境設定を開いている間の他箇所 (お気に入り・ツールバー・再生位置等) の変更を OK で巻き戻さないための必須境界です。
2. **`CreativeLutTransaction` の RAII 管理** ([preferences.rs:1090-1150](../src/ui_dialogs/preferences.rs)): キャンセル時に新規コピー済み `.cube` を `Drop` で掃除し、OK 時だけ削除予約ファイルを実削除することで、孤立ファイルや使用中 LUT の誤削除を防いでいます。
3. **操作カスタマイズ画面の描画・ツールチップキャッシュ** (`CommandKeymapCache` / `CommandRowsCache` / `KeyboardTooltipCache`, [preferences.rs:1329](../src/ui_dialogs/preferences.rs), [pages.rs:2710-2883](../src/ui_dialogs/preferences/pages.rs), [pages.rs:4439-4484](../src/ui_dialogs/preferences/pages.rs)): ポインタ移動ごとのキーマップ再構築・102 キー分のツールチップ生成・等幅文字幅再計測を省きつつ AccessKit 説明を維持する性能対策です。
4. **メニュー配置・指定サイズ軸の手動幅計測と、子モーダルのフレーム所有権ガード** ([pages.rs:5861-6082](../src/ui_dialogs/preferences/pages.rs), [pages.rs:11339-11383](../src/ui_dialogs/preferences/pages.rs), [preferences.rs:4131-4164](../src/ui_dialogs/preferences.rs), [operation_script.rs:119-198](../src/ui_dialogs/preferences/operation_script.rs)): egui の複数行チェックボックス 1 行目揃え・`horizontal_wrapped` 内幅計算の制約と、親ダイアログ同一フレームの Enter/Esc・IME 確定による誤操作防止に必要です。

---

## 読んでいない範囲
- `#[cfg(test)]` ブロック本体 ([preferences.rs:5078-13874](../src/ui_dialogs/preferences.rs), [pages.rs:13679-16417](../src/ui_dialogs/preferences/pages.rs) 等、テスト除外指示のため未読)
- [pages.rs:6337-6400](../src/ui_dialogs/preferences/pages.rs) (`apply_menu_layout_edit` 後半の一部、バイト上限で省略)
- [src/settings.rs](../src/settings.rs) の対象外区間 (構造体定義・`overwrite_non_preferences_from`・`save` 周辺のみ確認)、および [src/settings_transfer.rs](../src/settings_transfer.rs) の 801 行以降
- 操作カスタマイズダイアログを開く側 (`App` のメニュー/Remote 制御側) の呼び出し元ファイル
