# 実装指示書: §1.975 付箋ボード P2c-2 — App の UI 側の接続

作成: 2026-12-03 / ClaudeCode (設計担当)。実装担当: Codex `gpt-6.1-sol` / high。
ブランチ: `claude/fusen-975-impl`。**P2c-1 (board スレッド・`RefBoardService`・準備 worker・終了処理・ホットキーの登録) の後に行う。**
P2c-1 は独立レビュー ACCEPT 済み (`b6714bfec`)。使う型: `RefBoardService` (`send` / `snapshot` / `drain_notifications` / `next_request_id`)、`ServiceCommand` (表示・切り替え・モード・`RecallOffscreen`・`GatherAll`・ボードの作成 / 名前 / 削除 / 常に手前・`Place { request, material, budget_bytes }`)、`RefBoardSnapshot` (`workspaces` / `display` / `mode` / `hotkeys` / `availability` / `shown_item_count` / `offscreen_item_count`)、`RefBoardNotification`、`prepare_worker::PlacementMaterial` (`source` / `page_edits` / `pdf_render_long_edge` / `raw_brightness` / `source_label`)、`board_state::PlaceRequest`。名前と意味は `src/ref_board/service.rs` と設計書 §14.3 を正とする。

## 最初に読むもの

1. `CLAUDE.md` と `AGENTS.md` (「コーディングの必須規則」のダイアログ・IME・配色・グリフ、「UI スレッドで同期 I/O をしない」、キー操作の追加の規則、「Detached viewer リワーク中のルール」)。
2. `docs/coding-conventions.md`、`docs/keymap-spec.md`、`docs/ui-responsiveness.md` §2.1.1 と §4、`docs/detached-rework-plan.md` §2 と §11。
3. 設計書 `docs/reference-board-975-plan.md` §5.4、§6.1、§8、§9.2、§9.3 (送信・登録・結果の表示)、§10 (トレイ)、§12、§13。
4. P2c-1 の部品: `src/ref_board/service.rs`、`prepare_worker.rs` (素材の型)、設計書 §14.3 (P2c-1 の実装記録と申し送り)、§11.1 (画面外の付箋)、§15.1 (スパイクの結果)。
5. 前例: 「編集を反映した画像をコピー」(`KeyAction::GridCopyEditedImage` / `FsCopyEditedImage`、`ContextMenuItemId::CopyEditedImageToClipboard`、`src/context_menu_model.rs`、`src/ui_dialogs/context_menu.rs`)、外部ツールへの受け渡しの捕捉 (`src/external_tool.rs` の `ExternalRequestSnapshots` と準備の段)、`src/materializer.rs`、ツールメニュー (`MenuCommandId`)、`src/tray.rs`。

## 作るもの

### 1. 「付箋にする」の入口と捕捉 (§6.1)

- `KeyAction::GridRefBoardPlaceImage` (`Grid`) と `KeyAction::FsRefBoardPlaceImage` (`FsImage`。動画・音声・ページ一覧へは配送しない)。既定キーなし。
  `ini_name()` / `context()` / `trigger()` / `default_chords()` / `ALL_ACTIONS` / 呼び出し側 helper / `docs/keymap.ini.default` / `docs/keymap-spec.md` を揃える。
- 一覧・全画面の右クリックメニューに「付箋にする」を加える (`ContextMenuItemId` 等、既存のコピーと同じ仕組み。表示条件はコピーと同じ考え方で、動画・音声では出さない)。
- 対象の選び方・見開きの扱い・編集モード / 補正パネルが開いている間の拒否・消しゴム補完の完了待ちの拒否は、**既存の「編集を反映した画像をコピー」と同じ**にする。
- 捕捉は**外部ツールへの受け渡しの境界と同じ分担**にする (§6.1 の表): UI スレッドが受付時に捕捉するのは、ページの source、PDF パスワード、ページの有効な補正値、焼き込む段 (**`Settings.bake_stage_clipboard`**)、RAW の設定、隠蔽加工の設定、LUT の一覧、AI の材料 (段が AI を含むときだけ)、注釈の基準寸法。回転・消しゴム・補正レイヤー・隠蔽加工のマスク・注釈の本文・crop・フォントは worker が DB から読む。
  **UI スレッドで DB を読まない** (既存のコピーの準備 `book_baked_edit_snapshot` は呼ばない)。外部ツールの捕捉の helper を共有できるならそれを使い、焼き込む段は引数にする。共有の仕方をコードで確かめ、外部ツールの挙動を変えない。
- 既存の「編集を反映した画像をコピー」は**変更しない**。
- 受付時の置く位置: カーソルがあるモニターの作業領域 (P2c-1 の `PlacePosition::CursorMonitor` に合わせる。モニターの取得は UI スレッドで軽い Win32 呼び出しだけ)。
- F12 の窓からの操作は、その窓の context が mount されている間に捕捉する (新しい context の切り替えを足さない)。

### 2. ツールメニュー「付箋ボード」とボードの管理ダイアログ (§5.4)

- ツールメニューに「付箋ボード」を加える (`MenuCommandId` の一覧、`ui_tools_menu` の group / draw、dispatch まで)。中身: 付箋を出す / 隠す、見るだけにする / 動かせるようにする、ボードの切り替え (一覧)、画面外の付箋が 1 枚以上のときだけ「画面外の付箋を引き寄せる (N 枚)」(`RecallOffscreen`)、表示中のボードに付箋があるときの「すべての付箋をこの画面に集める」(`GatherAll`) (§11.1)、「ボードの管理…」。
  描画には `RefBoardService::snapshot()` を読む。App にボードの一覧の写しを持たない。
- ボードの管理ダイアログ: 一覧 (名前・常に手前)、作成・名前の変更・削除 (削除は確認を出す)。名前の入力は `crate::ime_focus` の helper、Enter / Escape は `dialog_enter_pressed` / `dialog_escape_pressed`。`default_pos()`、一覧の ScrollArea は `.auto_shrink([false, ...])`、1093×614 で操作が全部見える。
- **`common_modal_dialog_open` に「今表示されるか」を返す helper で登録する**。これは detached 窓の起動可否にも効く構造的な追加 (§13、設計レビューで合意済み)。**`docs/detached-rework-plan.md` §11 に記録する** (触れた範囲と判断理由)。
- 変更はすべて `send` で送る。結果は snapshot の更新で反映する (ダイアログ側で楽観的な写しを持たない)。

### 3. 通知の表示

- P2c-1 の通知 (`RefBoardNotification` のうち `OffscreenItems` 以外: 容量の超過、宛先のボードが無い、受け付けられない、作成の失敗、ホットキーの登録失敗、このセッションでは使えない、変更を止めた、準備の失敗、配置の失敗、メニューの失敗) を、メインが見えていれば既存のトースト、見えていないときは出さずにログだけにする (付箋ボード側の通知は P2b)。前面を奪わない。
- 「見るだけ」にした直後の案内 (§8) と画面外の通知 (`OffscreenItems`、§11.1) は付箋ボード側 (付箋の近く・カーソルのモニター) に出すもので P2b の範囲。ここでは作らない (メインのトーストにも出さない)。

### 4. 環境設定の「付箋ボード」のページに登録結果を出す (§9.3)

- 各行に、snapshot の登録結果のうち**今の設定 (ダイアログで編集中の値ではなく、確定済みの値) のキーと一致する結果だけ**を表示する (「登録できません」)。一致しない・未起動・「なし」なら何も出さない。
- 既存のスナップショット (`ref_board_hotkeys_preferences_*`) は、結果が無い状態で変わらないこと。結果の表示のスナップショットを 1 つ足す (PNG は作らない)。

### 5. トレイの項目 (§10)

- トレイ常駐時のメニューに「付箋ボードを表示 / 隠す」「動かせるようにする」を加える。トレイのスレッドは App を経由せず `RefBoardService` の clone で直接送る (board が未起動ならここで起動が始まる)。ボードの一覧はトレイに出さない。

## 守ること

- 付箋の窓・描画・ドロップ・貼り付け・付箋の右クリックメニューは作らない (P2b)。
- detached の述語・viewport 経路は、上の `common_modal_dialog_open` の登録以外に触れない。
- UI 文言は `python scripts/check_ui_glyphs.py` を通る文字だけ。文言は「編集を反映した画像を付箋にする」の意味で、「今見えているもの」とは書かない。
- 公開文書 (htdocs) は変えない (機能が揃ってからまとめて書く)。
- **cargo のビルド・テストは実行しない**。`cargo fmt` (引数なし) だけは実行してよい。コミットしない。PNG を作らない。
- 自分で受けていないレビューの結果を文書に書かない。指示と食い違う前提を見つけたら止めて報告する。

## テスト (追加する。実行は設計担当)

1. keymap: 2 つの `KeyAction` の一覧・ini 名・context・既定なし・配送先 (全画面の動画・音声・ページ一覧へは配送しない)。
2. 捕捉: 受付で UI スレッドが DB を読まない (既存の外部ツールのテストの流儀)。焼き込む段が `bake_stage_clipboard` から取られる。編集モード中・消しゴム補完待ちで拒否される。
3. 取り込みの画素: 既存の `edited_clipboard_pixels_match_ctrl_e_and_batch_for_each_stage_single_and_spread` と同じ形で、付箋にする経路の画素がコピーと同じになる (段ごと、単ページと見開き。透明なし・部分的な透明・ノイズ除去だけで透明が残る)。既存のコピーのテストは変更しない。
4. ツールメニューとダイアログ: 項目が snapshot から描かれ、操作が正しい `ServiceCommand` になる。ダイアログが `common_modal_dialog_open` に入る。名前の入力の IME helper の allowlist テストを通る。
5. 環境設定: 今の設定のキーと一致する結果だけが表示される。
6. トレイ: 項目から `send` が呼ばれる (既存の tray のテストの流儀)。

## 完了の報告に書くこと

- 変更・追加したファイル、テストの filter (lib の nextest と integration の ui_snapshot)、UPDATE_SNAPSHOTS が必要なテスト。
- detached-rework-plan §11 に書いた内容。
- 指示と食い違った点・判断に迷った点・P2b への申し送り。
