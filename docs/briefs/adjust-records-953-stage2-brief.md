# 実装指示: §1.958・§1.955 本のページの標準と「全画像を揃える」ボタン (段階 2)

担当: Codex `gpt-6.1-sol` / `high`、`--sandbox workspace-write`。設計・検収: ClaudeCode Opus 5.5。
ブランチ: `claude/adjust-records-953-fe6d46` (この worktree)。§1.974 (`docs/align-all-undo-974-plan.md`) の実装の上に積む。

## 最初に読むもの

1. `CLAUDE.md` (特に「設計の簡素化」「まれな失敗は既定で割り切る」「バグ修正の一般原則」「キー操作」「ダイアログ」「UI 文言のグリフ」)
2. **設計書 `docs/adjust-records-953-plan.md` の §0〜§3・§6・§7 (段階 2 の分)・§8 のテスト 1〜13 と 20・§9・§10**。
   独立レビュー 3 回で ACCEPT 済み。設計書と矛盾する事実をコードで見つけたら、実装を止めずに最終報告に書く
   (設計を変える必要がある場合だけ、その箇所を実装せずに報告する)。
3. **§1.974 の設計書 `docs/align-all-undo-974-plan.md`** と、その実装 (この worktree の直前のコミット)。2 つの「全画像を揃える」の
   保存の境界 (`AdjustmentDb::apply_page_param_writes` が前後を返す)・「書く内容を決める → DB → runtime」の順・DB の前後を正とする
   Undo・`Done` のときだけの完了のトーストは**変えずに引き継ぐ**。段階 2 で足すのは、書く内容の決め方 (§3.3 のページごとの標準) と、
   結果の enum の育て方・通知の文言 (§3.2) だけ。
4. 対象のコード: `src/app.rs` (`adjustment_standard_scope_for_idx` / `_for_target` と呼び出し元、`apply_params_to_all_pages` /
   `clear_all_page_params`、`effective_default_for_idx`、`book_page_default_adjust_params`)、`src/app/shortcut_adjust.rs`、
   `src/ui_adjustment_panel.rs`、`src/app/page_edit_owner.rs`、`src/app/page_param_writes.rs`、`src/remote_ipc/ui.rs`。
   App のフィールドは §1.967 で Box に移っている (アクセスの形が変わっている)。

## 範囲 (設計書 §2・§3)

App の**フィールド**は足さない・動かさない (型・メソッド・描画だけ)。段階 1 (§4 整理) は完了しているので触らない。

1. **§2.1 型**: `AdjustmentStandard { Writable(AdjustmentStandardScope), BookPageFixed }`。`adjustment_standard_scope_for_idx` /
   `_for_target` を `adjustment_standard_for_idx` / `_for_target` に置き換え、設計書 §2.1 に列挙した呼び出し元をすべて直す
   (行番号はずれているので名前で探す)。
2. **§2.2 パネル**: ラベル「標準（本の無補正）」、標準のラジオは選べる (選ぶと個別を解除する今の操作)、標準を選んだ本のページでは
   `AdjustParams` を変える操作だけ disabled、説明の行、パネルの書き先の型 (`Page` / `Standard(scope)` / `ReadOnlyStandard`)。
3. **§2.3 キー**: `Ctrl+Alt+数字` / `Ctrl+Alt+-` は基準が本のページなら拒否してトースト、見開きの相手が本のページなら相手を除く。
   §1.959 の暫定の分岐 `shortcut_adjust_standard_pages` を消す。値のキーと `Ctrl+数字` のトーストに「（本のページは個別に設定）」
   (`ShortcutAdjustPageOutcome.book_page`、`Ctrl+数字` の outcome に `changed` を立てる)。ドラッグの開始と Undo / Redo は記録した書き先のまま。
4. **§2.4 リモート**: 動きは変えない (文言の共有だけ)。
5. **§3.1 並び**: 設計書の固定の並び。ボタンごとに別のクリックのフラグ。
6. **§3.2 通知**: §1.974 の結果を `AlignAllOutcome { Done { pages }, NothingToDo, Refused, PersistFailed }` (§1.974 の `Unreadable`
   もそのまま残す) に育て、件数入りのトースト・「個別設定のある画像はありません」。件数は DB で実際に消えた・書いた行の数 (§1.974 の前後から数える)。
7. **§3.3 ページごとの標準**: 一覧の中で標準が違うページを、`effective_default_for_idx(idx)` (メモリ、`plan_page_param_write` を
   使わない) でページごとに set / delete を決める。今の「先頭のページの標準を代表にする」バグを直す。保存は §1.974 の境界で 1 トランザクション。

## テスト (設計書 §8 の 1〜13 と 20)

- 13 項目と、§1.974 の既存のテストがすべて通る形にする (§1.974 のテストは消さない・弱めない)。
- 20: UI 文言を変えたら `python scripts/check_ui_glyphs.py` を回す (python は実行してよい)。パネルの見た目が変わるので、
  `tests/ui_snapshot.rs` の補正パネルの該当テストを特定し、最終報告に名前を書く (スナップショットの更新は検収側が行う)。
- 本物のドライブ・Shell・製品の exe には触れない。

## 守ること

- **cargo を実行しない** (ビルド・テストは検収側が `run-heavy.ps1` 経由で流す)。`cargo fmt` だけはよい。
- コミットしない (検収側がする)。
- 新しい状態・worker・待ち・再試行を足さない。まれな失敗はログ + 通知で割り切る。
- 文書: 設計書 §7 の段階 2 の分 (`preset-and-adjustment.md`・`spread-adjust-shortcut-959-plan.md`・`compile-book-plan.md`・
  `web-remote-left-panel-plan.md`・マニュアル `adjustment.html`・`tut-adjust.html`) を同時に直す。マニュアルにバージョン固有の説明・
  実装用語を書かない。CHANGELOG は書かない (検収側が統括へ渡す)。キー操作は既存の `KeyAction` のままで、`docs/keymap-spec.md` に
  本のページでの拒否を 1 行足す。

## 最終報告

変えたファイルと要点、設計書との違い (あれば理由)、追加したテストの名前と設計書のテスト番号の対応、流してほしいテストの filter、
影響を受ける ui_snapshot のテスト名、§10 の最後の項目 (本のフォルダごと一時的に無い状態を作る処理が 2 つの判定の外にあるか) は段階 1 で
報告済みなので不要。
