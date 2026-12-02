# 実装指示: §1.974 「全画像を揃える」で DB にだけある個別設定も Undo に記録する

担当: Codex `gpt-6.1-sol` / `high`、`--sandbox workspace-write`。設計・検収: ClaudeCode Opus 5.5。
ブランチ: `claude/adjust-records-953-fe6d46` (この worktree)。§1.967 (App のフィールドの Box 化) を master から取り込んだ後に着手する。

## 最初に読むもの

1. `CLAUDE.md` (特に「設計の簡素化」「まれな失敗は既定で割り切る」「バグ修正の一般原則」「UI スレッドで同期 I/O をしない」)
2. **設計書 `docs/align-all-undo-974-plan.md` の全部**。独立レビュー 3 回目で ACCEPT 済み。設計書と矛盾する事実をコードで
   見つけたら、実装を止めずに最終報告に書く (設計を変える必要がある場合だけ、その箇所を実装せずに報告する)。
3. 対象のコード (行番号は §1.967 の取り込みでずれる。名前で探す):
   - `src/adjustment_db.rs`: `apply_page_param_writes` / `set_page_params_bulk` / `remove_page_params_bulk`
   - `src/app/page_param_writes.rs`: `apply_page_param_writes` の呼び出し元 (通常の編集・スロット・Undo / Redo)
   - `src/app.rs`: `apply_params_to_all_pages` / `clear_all_page_params` / `collect_image_page_keys` /
     `page_adjustment_target_for_idx` / `publish_accepted_adjustment_page_edits`
   - `src/undo_ops.rs`: `capture_adjust_full` / `capture_adjust_full_for_target` / `capture_adjust_full_inner` (`external_target`)
   - `src/ui_adjustment_panel.rs`: 2 つのボタンの完了のトースト
   - 参考: `src/rotation_db.rs` の `DELETE ... RETURNING`

## 範囲

段階 2 (`docs/adjust-records-953-plan.md` §2・§3、本のページの標準・ボタンの配置・件数入りの通知) は**触らない**。
App の**フィールド**は足さない・動かさない (関数の戻り値と引数だけ)。

1. **保存の境界 (設計書 §3.1・§2.2)**: `AdjustmentDb::apply_page_param_writes` に「前の値が要る」指定を足し、指定したときだけ
   鍵ごとの `(前, 後)` を返す。削除は `DELETE ... RETURNING params_json`、上書きは同じトランザクションの中で書く前に鍵の集合を
   1 文でまとめて読む (`json_each` など)。指定しない呼び出し元の SQL・復号は今と同じにする。前の値の JSON が読めない行が
   あれば rollback し、専用のエラー (読めない) を返す。「全画像を揃える」からは `set_page_params_bulk` / `remove_page_params_bulk`
   を使わなくする (ほかに呼び出し元が無くなれば消してよい)。
2. **2 つの関数の順序 (設計書 §2)**: `apply_params_to_all_pages` / `clear_all_page_params` を「書く内容 (鍵ごとの後の値、鍵は重複を
   除く) を決める → DB のトランザクション → 結果に応じて runtime (索引・キャッシュ・サイドカー・公開)」の順に並べ替える。
   - 読めない JSON: runtime を変えない、Undo を積まない、ログ 1 行と警告の通知「保存されている補正の一部を読めないため、実行しませんでした」。
   - それ以外の DB の失敗: 今の契約 (runtime は更新、サイドカーと他の context への公開はしない、通知 1 回、Undo はメモリの差分)。
   - 結果を返す (`Done` / `Unreadable` / `PersistFailed` / 書かなかった)。名前は実装で決めてよいが、段階 2 の `AlignAllOutcome` に
     育てられる形にする。
3. **Undo (設計書 §2・§3.3)**: `capture_adjust_full_inner` に、write_op が返す確定した変更 (鍵ごとの target・前・後) を受け取る入口を
   足す (仮名 `capture_adjust_full_with_store_changes`)。`before != after` の鍵を `AdjustUndoScope::PageKey(target)` で記録し、
   鍵が K に入る idx のメモリの差分は捨てる (マップ・集合で線形に照合)。今の `external_target` の 1 件の経路は、この入口の特別な
   場合として整理する (同じ規則を 2 か所に書かない)。Undo / Redo の適用は今のまま (戻すのは実効値)。
4. **パネル**: 2 つのボタンの完了のトーストは結果が `Done` のときだけ出す。文言は今のまま (件数入りは段階 2)。
5. **計装 (設計書 §2.2)**: `perf::event` を、2 つの操作の全体 (押してから Undo の記録・公開まで)・その中の DB の区間・Undo / Redo の適用の全体に入れる。

## テスト (設計書 §6 の 1〜13)

- 13 項目すべてを追加する。8 (投影の到着の順序) はチャネルで順序を固定する。10 は別の viewer context を含める。
- 12 (計測) は、5,000 枚の一覧 (個別設定 50 行 / 5,000 行) で 2 つの操作と Undo / Redo の全体の時間を測るテストを `#[ignore]` で置き、
  結果を出力する形にする (変更の前の時間は、検収側が master で同じテストを流して比べる。テストのコードは変更の前でも動くように、
  新しい API に依存しない入口で測る)。通常の 1 ページの編集・スロットの適用で前の値を読まないことは通常のテストで確かめる。
- 6・13 の DB の拒否は差し替えで作る。本物のファイルを壊さない。

## 守ること

- **cargo を実行しない** (ビルド・テストは検収側が `run-heavy.ps1` 経由で流す)。`cargo fmt` だけはよい。
- コミットしない (検収側がする)。
- 新しい状態・worker・待ち・再試行を足さない。まれな失敗はログ + 通知で割り切る。
- 設計書の更新: `docs/preset-and-adjustment.md` の Undo / Redo の節に「全画像を揃える」は保存の層の前の値も記録すること、を 1〜2 行。
  マニュアルは変えない。

## 最終報告

変えたファイルと要点、設計書との違い (あれば理由)、追加したテストの名前と設計書のテスト番号の対応、流してほしいテストの filter、
計測テストの名前と流し方。
