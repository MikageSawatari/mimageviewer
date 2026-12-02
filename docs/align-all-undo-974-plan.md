# §1.974 「全画像を揃える」で、DB にだけある個別設定も Undo に記録する — 設計

状態: 設計 (2026-12-02、ClaudeCode Opus 5.5 / high)。v5.12.0 向け。独立レビュー前。
利用者の決定 (2026-12-02、統括経由): **案 B** = 今の操作はすべて残し、消す (書き換える) 前の行を Undo に記録する。段階 2
([adjust-records-953-plan.md](adjust-records-953-plan.md) §2・§3) とは別の設計にする。
バックログ: [next-release-backlog.md](next-release-backlog.md) §1.974。

## 1. 何が問題か (コードで確かめたこと)

- 「このフォルダの全画像を標準に揃える」(`App::clear_all_page_params`、src/app.rs:99016 付近) は、一覧の全画像の鍵
  (`collect_image_page_keys`) で `adjustment.db` の `page_params` の行を消す (`AdjustmentDb::remove_page_params_bulk`、
  src/adjustment_db.rs:289)。メモリの個別設定の索引 (`adjustment_page_params`) にあるかは見ない。
- 「フォルダ全画像をこのページに揃える」(`apply_params_to_all_pages`、src/app.rs:98937 付近) は、全鍵に同じ値を UPSERT する
  (`set_page_params_bulk`、src/adjustment_db.rs:268)。上書きされた前の値は残らない。
- Undo (`capture_adjust_full` → `capture_adjust_full_inner`、src/undo_ops.rs:748) は、操作の前後の**メモリの索引**だけを比べる。
  例外として、1 件の「mount されていないページ」(`external_target`) だけは、前後の保存値を読んで `PageKey` の変更として記録できる
  (src/undo_ops.rs:820〜840)。
- メモリの索引が DB を映していない間 (仮想一覧の作り直しの間 `prepare_page_edits_for_current_virtual_items`、
  検索の結果の準備前の snapshot `src/app/snapshot_ops.rs:1443`) に押すと、DB にだけある行が消える・上書きされるが、Undo に入らない。

## 2. 方針

**書き込みと同じトランザクションの中で、実際に変わった行の前の値を DB から受け取り、`PageKey` の変更として同じ Undo 1 件に足す。**

- 消す: `DELETE FROM page_params WHERE page_path = ?1 RETURNING params_json` (SQLite 3.35 以降。同梱の SQLite で
  `src/rotation_db.rs:303` が既に使っている)。消えた行の前の値がそのまま返る。追加の SELECT はしない。
- 上書きする: 同じトランザクションの中で、UPSERT の前にその鍵の行を 1 回読む (`SELECT params_json ... WHERE page_path = ?1`)。
  UPSERT は前の値を返せないため。書き込みと同じトランザクションなので、読んだ値と書いた値の間に別の書き込みは入らない。
- DB の関数は「鍵ごとの前の値 (行が無ければ None)」を返す。App 側は、メモリの索引の差分で既に記録したページ (前か後に
  索引にあった idx の鍵) を除き、残った鍵のうち前と後が違うものを `AdjustUndoScope::PageKey(target)` の変更として足す。
  target は `page_adjustment_target_for_idx(idx)` で作る (今の `external_target` と同じ形。Undo / Redo の時点で
  `resolve_page_restore_targets` が今の一覧の idx に解決し直す)。
- 新しい状態・worker・待ちは足さない。書き込みは今どおり UI スレッドの同期の 1 トランザクション。

### 2.1 「worker で読む」としなかった理由

統括経由の利用者の案は「消す前に対象の行を worker で読んで Undo に記録する」だった。worker で先に読むと、
(a) 読み終わるまで操作を保留する状態 (押した後・書く前) と、その間の一覧の切り替え・ほかの書き込みとの食い違いの扱いが要る
(CLAUDE.md「設計の簡素化」が避けるもの)、(b) 読んだ時点と消す時点の間に値が変わり得る。今の書き込みは既に UI スレッドの
同期の 1 トランザクションで全鍵に触れているので、その中で前の値を受け取れば、保留の状態も食い違いも無く、利用者の決定の中身
(今の操作をすべて残し、Undo に記録する) を満たす。**統括に、この形で利用者の決定に合うかを確かめてもらう。**

### 2.2 UI スレッドの負荷

- 消す: 今の DELETE に RETURNING が付くだけで、文の数は変わらない (返る行は実際に消えた行だけ)。
- 上書きする: 鍵ごとに主キーの 1 回の SELECT が増える (今の UPSERT と同じ数)。同じトランザクション・同じ接続の主キーの
  検索なので、UPSERT と同じ程度の重さ。数千枚の一覧で数ミリ秒〜十数ミリ秒の見込み (未計測)。`perf::event` で書き込みの区間を
  計り、[ui-responsiveness.md](ui-responsiveness.md) §4 に照らす。数千枚で目に見える停止になると分かったら、統括に返す。
- 読む範囲を「メモリの索引に無い鍵」だけに絞る: 索引にある鍵は前の値がメモリで分かるので、上書きの前の SELECT は
  索引に無い鍵だけに行う (通常のフォルダでは索引が完全なので、索引に無い鍵の SELECT は行が無いことを確かめるだけになる)。

## 3. 変えるもの

1. `AdjustmentDb::remove_page_params_bulk` → 消えた行の `(鍵, 前の値)` を返す (`DELETE ... RETURNING`)。
2. `AdjustmentDb::set_page_params_bulk` (または段階 2 で寄せる `apply_page_param_writes`) → 指定した鍵について、書く前の値
   (`Option<AdjustParams>`) を返す。前の値を読む鍵の集合は呼び出し側が渡す (§2.2)。
3. 前の値の JSON が読めない行: 今の読み込み (`load_page_params` など) が読めない行をどう扱うかに合わせる。黙って捨てずに、
   その鍵は「前の値が分からない」として Undo に記録せず、ログに 1 行出す (まれな失敗の既定の割り切り)。
4. `capture_adjust_full_inner` に、write_op が返す「保存の層の変更」(`Vec<(PageAdjustmentTarget, Option<AdjustParams>, Option<AdjustParams>)>`)
   を受け取る入口を足す (仮名 `capture_adjust_full_with_store_changes`)。今の `external_target` の重複除け
   (`represented_by_page_change`) と同じ規則で、メモリの差分に既にある鍵は足さない。`external_target` の 1 件の経路は
   この一般の入口の特別な場合として整理してよい (書き写さない)。
5. `clear_all_page_params` / `apply_params_to_all_pages` が、DB から返った前の値と自分が書いた後の値から「保存の層の変更」を作って返す。
   書き込みが失敗した (DB が拒否した) ときは何も足さない (今どおり runtime は更新する契約。失敗はログと通知)。
6. Undo / Redo の適用 (`apply_adjustment_changes_in_order` の `PageKey`) は今のまま。mount されていない鍵は保存値と
   サイドカーへ書き、mount されていれば索引も更新する (今の `PageKey` の動き)。

App の**フィールド**は足さない (書き込みの関数の戻り値と、capture の関数の引数だけ)。

## 4. 段階 2 との関係

段階 2 (§1.955) は同じ 2 つの関数を書き換える (結果の enum `AlignAllOutcome`、ページごとの標準での set / delete、
`apply_page_param_writes` への寄せ)。どちらを先に入れても、もう片方は相手の形に合わせて直す必要がある。
**§1.974 を先に実装し、段階 2 はその上に積む**ことを提案する (§1.974 は関数の戻り値を増やすだけで、段階 2 の「ページごとの標準」の
計画と独立に入れられる。段階 2 の `apply_page_param_writes` に寄せるときに、前の値を返す形をそのまま引き継ぐ)。
どちらも `src/app.rs` のメソッドに触れるので、実装は §1.967 が master に入った後。

## 5. 状態を減らす検討

- 保留の状態を作らない (§2.1)。
- 前の値は書き込みのトランザクションが返すもの 1 つだけを正とし、メモリの索引と DB のどちらを信じるかの分岐を作らない
  (メモリの差分で記録済みの鍵は除く、の 1 規則だけ)。
- Undo の記録の形は既存の `PageKey` をそのまま使い、新しい変種を作らない。

## 6. テスト

1. 仮想一覧の作り直しの間 (索引を空にし、DB に行がある状態を作る) に「全画像を標準に揃える」→ DB の行が消える →
   Undo 1 回で DB の行が前の値に戻る → Redo で消える。索引が後から入ったときも、戻った値が見える。
2. 同じ状態で「フォルダ全画像をこのページに揃える」→ Undo で DB にだけあった行が前の値に戻り、行の無かった鍵は行が無い状態に戻る。
3. 通常のフォルダ (索引が完全): 今と同じ Undo の記録 (`PageKey` の変更が増えない。重複しない) — 既存のテストが通る。
4. 索引にある鍵と DB にだけある鍵が混ざる一覧: 両方が 1 件の Undo で戻り、同じ鍵が 2 回記録されない。
5. 書き込みの失敗 (DB の拒否を差し替えで作る): 保存の層の変更が足されない。
6. 前の値の JSON が読めない行: Undo に入らず、ログが出て、ほかの行は戻る。
7. サイドカー: Undo で戻した DB にだけあった行が、サイドカーにも書き戻る (今の `PageKey` の経路)。
8. 別ウィンドウ (別の viewer context) の同じ鍵: Undo の後に、そちらの索引が受け取った変更で正しく見える (今の公開の経路)。

流すテスト: `adjustment_db`・補正の Undo (`undo`・`adjust` の関連の filter)・`apply_params_to_all_pages` / `clear_all_page_params` の
既存のテスト・追加のテスト。

## 7. 文書

- [preset-and-adjustment.md](preset-and-adjustment.md) §8.X (Undo / Redo) に、「全画像を揃える」は保存の層の前の値も記録すること。
- バックログ §1.974 の状態を更新する。マニュアルは変えない (利用者から見た操作は同じで、Undo で戻るようになるだけ)。
- CHANGELOG の案 (統括へ): 「一覧の読み込み中に「このフォルダの全画像を標準に揃える」などを使ったとき、元に戻す (Ctrl+Z) で
  戻らない個別設定があったのを直しました。」
