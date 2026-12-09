# 実装指示書: §1.975 付箋ボード P2a — ホットキーの設定 (Settings・環境設定の画面・書き出しと取り込み・MCP)

作成: 2026-12-03 / ClaudeCode (設計担当)。実装担当: Codex `gpt-6.1-sol` / high。
ブランチ: `claude/fusen-975-impl`。P1b (`src/ref_board/hotkey.rs`) の後に行う。§1.967 (App の Box 化) は master から取り込み済み。

## 最初に読むもの

1. `CLAUDE.md` と `AGENTS.md` (特に「コーディングの必須規則」のダイアログ・固定パネル・配色・グリフ、「UI スナップショットテスト」)。
2. `docs/coding-conventions.md` (ダイアログ、UI 文言のグリフ)、`docs/ui-snapshot-policy.md`。
3. 設計書 `docs/reference-board-975-plan.md` §9.3 (特に「設定の置き場所」「競合は検出しない」「送信・登録・結果の表示」) と §17.1 の Q6 追補・Q14。
4. `src/ref_board/hotkey.rs` (値の型・検証の関数・既定値・文字列の往復)。
5. 既存の環境設定の作り: `src/ui_dialogs/preferences.rs` (`PreferencesPage`)、`src/ui_dialogs/preferences/pages.rs`、`src/ui_dialogs/preferences/search_index.rs`、
   `src/settings.rs` (`Settings`、`overwrite_non_preferences_from`)、`src/settings_transfer.rs` と `src/settings_transfer/stage1.rs` (網羅的な分類、`stage1_validate`)、`src/app/agent_settings.rs` (MCP の `set_settings`)。

## 目的

付箋ボードの OS 全体のホットキー 5 つ (メニュー、付箋を出す / 隠す、見るだけ / 動かせるの切り替え、次のボード、前のボード) を、
**操作カスタマイズ (keymap) ではなく環境設定の専用の項目**として保存・編集できるようにする。登録 (board スレッド) と結果の表示は P2c 以降で、P2a では作らない。

## 作るもの

1. `Settings` に付箋ボードのホットキーの項目を加える (例: `ref_board_hotkeys: RefBoardHotkeys`。5 つの値を持つ)。
   - 値の型・既定値・検証は `src/ref_board/hotkey.rs` のものを使う (規則を 2 か所に書かない)。既定はメニュー = Ctrl+Shift+Alt+Z、ほかは「なし」。
   - serde は欠けていれば既定値。保存の形は hotkey.rs の文字列の往復を使ってよい。**未リリースの新しい項目なので移行は不要**。
   - `settings.db` から読んだ値が規則に合わないときは、その操作を「なし」として扱いログに残す。保存値は書き換えない (§9.3)。
   - 環境設定で編集する値なので、`overwrite_non_preferences_from` の移送対象に**加えない**。
2. 環境設定に「付箋ボード」のページを加える (`PreferencesPage` に追加。並びの位置は「トレイ常駐」の近くなど、既存の並びの流儀に合わせる)。
   - 5 つの行: 操作の名前、Ctrl / Shift / Alt のチェック、キーの選択 (「なし」と、選べるキーの一覧)。**キーを押して記録する形にしない** (§9.3)。
   - 英数字を選んでいる間は、最後に残った修飾キーのチェックを外せない。修飾キーが無い状態で英数字に切り替えたら Ctrl を付ける。
   - 説明文 (短く): OS 全体で効くこと、mIV の操作より優先すること、他のアプリの同じキーの操作は使えなくなること、競合は検出しないこと、
     全画面のゲームなどフォーカスを奪われると困る場合は「直接のキー」を使うこと。登録の結果の表示欄は P2c で足すので、置き場所だけ空けておく必要はない。
   - ダイアログ・パネルの規則 (CLAUDE.md の「コーディングの必須規則」) と配色の helper に従う。1093×614 logical points で操作が全部見えること。
   - 環境設定の検索 (`search_index.rs`) に新しいページと項目を登録する。
3. 設定の書き出し・取り込み (`settings_transfer`): 網羅的な分類に、付箋ボードのホットキーを**環境設定の項目として**明示的に加える。値の検証に hotkey.rs の検証の関数を使い、規則に合わない値は取り込まない (既存の検証の失敗と同じ扱い)。
4. MCP の設定変更 (`set_settings` → `stage1_validate` → `apply_preferences_dialog`): 同じ検証で拒否されることを確かめる (stage1 が transfer の分類を使うなら追加の配線は要らないはず。違えば報告)。

## 守ること

- 競合・重複の検出は作らない (利用者決定)。keymap (`KeyAction` / `KeyContext`) に何も足さない。
- board スレッド・`RegisterHotKey`・付箋の窓・App の付箋ボードの状態は作らない (P2c)。
- UI 文言は `python scripts/check_ui_glyphs.py` を通る文字だけにする。
- **cargo のビルド・テストは実行しない**。`cargo fmt` (引数なし) だけは実行してよい。コミットはしない。UI スナップショットの PNG の作成・更新もしない (設計担当が流す)。
- 指示と食い違う前提をコードで見つけたら、推測で進めずに止めて報告する。

## テスト (追加する。実行は設計担当)

1. `Settings`: 欠けた項目で既定値、保存・読み込みの往復、規則に合わない保存値は「なし」として扱い保存値は変えない。
2. `overwrite_non_preferences_from` がこの項目を移さない (環境設定の OK の値が勝つ)。
3. settings_transfer: 書き出しに含まれ、取り込みで往復する。規則に合わない値 (修飾なしの英字、F12、未知のキー) は取り込まれない。
4. MCP: `stage1_validate` が規則に合わない値を拒否し、正しい値を受け付ける。
5. 環境設定のページ: 英数字のときに最後の修飾キーを外せない、修飾なしで英数字へ切り替えると Ctrl が付く (UI の操作のテスト。既存の preferences のテストの流儀に合わせる)。
6. UI スナップショット: 新しいページの light / dark (既存の preferences のスナップショットの流儀に合わせてテストを追加する。PNG は作らない)。

## 完了の報告に書くこと

- 変更・追加したファイル、Settings の項目名と保存の形。
- 設計担当が流すテストの filter (lib と integration の ui_snapshot の両方)。UPDATE_SNAPSHOTS が必要なテストの名前。
- 指示と食い違った点・判断に迷った点。
