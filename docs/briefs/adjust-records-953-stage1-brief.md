# 実装指示: §1.956 「メタデータを整理…」でフォルダごと無くなった行を選んで整理できるようにする (段階 1)

担当: Codex `gpt-6.1-sol` / `high`、`--sandbox workspace-write`。設計・検収: ClaudeCode Opus 5.5。
ブランチ: `claude/adjust-records-953-fe6d46` (この worktree)。

## 最初に読むもの

1. `CLAUDE.md` (特に「設計の簡素化」「まれな失敗は既定で割り切る」「バグ修正の一般原則」「UI スレッドで同期 I/O をしない」
   「ダイアログ」「UI 文言のグリフ」)
2. **設計書 `docs/adjust-records-953-plan.md` の §0・§1・§4 全部・§5.3・§6・§7 (整理の分)・§8 のテスト 14〜20・§10**。
   独立レビュー 3 回で ACCEPT 済み。設計書と矛盾する事実をコードで見つけたら、実装を止めずに最終報告に書く
   (設計を変える必要がある場合だけ、その箇所を実装せずに報告する)。
3. 対象のコード: `src/metadata_cleanup.rs`、`src/ui_dialogs/metadata_cleanup.rs`、`src/rename_key_migration.rs` の
   `purge_sidecar_backups` (3238 付近)、`src/app.rs` 52229 付近 (mIV の中の削除のあとでメモリのサイドカーから消す処理)、
   `src/app/book_structural_op.rs` 264 付近 (製本側はすでに `metadata_cleanup_pending` を見て拒否している)、
   `src/sidecar.rs` (`purge_deleted_root`)。

## この段階の範囲 (設計書 §4)

段階 2 (§2・§3、補正パネル・本のページの標準・全画像を揃えるボタン) は**この段階では触らない**。
`src/app.rs` は §4.3 のサイドカーの共通化に必要な最小限だけ触る (App の**フィールド**は足さない・動かさない。
別のセッションが App のフィールドを動かす作り替えをしている)。

1. **分類 (§4.1)**: `PathClassification` に `MissingFolder { group: PathBuf }` を足す。祖先は `std::fs::symlink_metadata` で
   1 段ずつたどり、NotFound 以外のエラーは `Protected`。一番近い残っている祖先が reparse point なら `std::fs::metadata` が
   Ok かつフォルダのときだけ到達できたとする。ファイル・何も無い → `Protected`。すぐ上なら今どおり `Orphan`、
   2 段以上上なら `MissingFolder` (group = 残っている祖先のすぐ下の、無くなったフォルダ)。`Path::is_dir` / `exists` は判定に使わない。
   - 調査関数 (`symlink_metadata` / `metadata` 相当) を差し替えられる形にする (テストで切断したマウント先・UNC・割り当てドライブ・
     権限のエラーを作るため)。本番は実物の関数。
   - スキャンではディレクトリ単位のキャッシュ (HashMap) を 1 回の走査ぶん持つ。**削除のときの再確認はキャッシュを使わない。**
   - 今の `classify_path` の `Exists` / `Orphan` の結果は変えない (`Orphan` の判定は、今の「すぐ上のフォルダがフォルダとして
     ある」と同じ意味になるように。reparse の親も参照先がフォルダなら今どおり Orphan)。
2. **本棚の下 (§4.2)**: 本のフォルダ (本棚のすぐ下のフォルダ) が残っていれば今どおり対象外。本のフォルダが無い・本棚自体が
   無い行は、到達できれば `MissingFolder`、できなければ `Protected`。**本棚の下の行は `Orphan` にしない** (本のフォルダ自体が
   鍵の行で、本棚はある場合も `MissingFolder` に入れる。group はその本のフォルダ)。
3. **製本との排他 (§4.2)**: `metadata_cleanup_can_start` (src/ui_dialogs/metadata_cleanup.rs:110) に、製本の構造の変更
   (`book_structural_op` が動いている間。既存の判定の述語があればそれを使う) を足す。製本側の逆向きの拒否はすでにある
   (src/app/book_structural_op.rs:264) ので確かめるだけ。本への追加の取り消し・本の削除・本の順序の保存が、本のフォルダごと
   一時的に無い状態を作らないか (作るなら上の 2 つの判定で閉じているか) をコードで確かめ、最終報告に書く。
4. **候補と実行 (§4.3)**: `CleanupCandidate` に分類 (`Orphan` / `MissingFolder`) を持たせる。`ScanReport` に
   `MissingFolder` の集計 (ストアごとの行数、group ごとの行数) と `include_missing_folders: bool` (既定 false。利用者の選択) を足す。
   `spawn_delete` に渡す候補は、`include_missing_folders` が false なら `MissingFolder` を除く (epoch の begin の判定も
   除いた後の候補で行う)。削除の再確認は候補の分類と同じ分類でなければ消さずに `protected_after_scan` に数える。
   `delete_purge_journal` の再試行は今の `Orphan` の判定のまま。
5. **サイドカー (§4.3)**: 整理で行を消した `Orphan` の実体のパスを、worker で `purge_sidecar_backups` (ディスク) に渡す
   (`rename_key_migration` 側の公開範囲を最小限で広げる)。`DeleteReport` にそのパスを持たせ、`apply_metadata_cleanup_result`
   で App のメモリのサイドカーにも `purge_deleted_root` を呼ぶ。src/app.rs:52229 の削除の後始末にある同じループは、
   書き写さず 1 つの関数にして両方から呼ぶ。新しい待ち合わせは足さない (メモリ側は dirty を立て、通常の保存で収束する)。
6. **ダイアログ (§4.4)**: 説明の 3 行、整理対象、「フォルダごと無くなった行: N 行（M フォルダ）」と折りたたみのフォルダ一覧
   (行数の多い順、上限 200 件で「ほか N フォルダ」、ScrollArea は `auto_shrink([false, ...])` で最大の高さを決める、長いパスは
   折り返してスクロールバーの幅を確保)、チェックボックス「フォルダごと無くなった行も整理する」と注意の 1 行
   「別のドライブを同じドライブ文字でつないでいるときは選ばないでください。」、オフライン保護の行数。「整理する」は選んだ範囲が
   1 行以上のとき有効。文言は設計書 §4.4 のとおり。UI 文字列を変えたら `python scripts/check_ui_glyphs.py` を回す。

## テスト (設計書 §8 の 14〜19)

`src/metadata_cleanup.rs` の単体テスト、`src/ui_dialogs/metadata_cleanup.rs` のテスト、製本との排他のテスト。
- 本物のドライブのルートを消したり外したり、Shell を呼んだりしない。オフラインは差し替えた調査関数で作る。
- 既存のテストで、一時フォルダの下の「フォルダごと無い」パスを `Protected` と期待しているもの
  (`only_missing_child_of_reachable_parent_is_orphan`、`scan_counts_orphans_and_protects_offline_and_existing_rows`、
  本棚のテストなど) は、設計どおり `MissingFolder` に期待を直し、オフラインの意味のテストは差し替えで作り直す。
- サイドカーのテスト: ディスクとメモリの両方から消え、読み込み済みのサイドカーで同じフォルダの別の画像を編集して保存しても
  戻らず、別の画像の変更は残る。

## 実行の決まり

- **cargo のビルド・テストは実行しない** (PC の負荷の決まり。設計担当が `run-heavy.ps1` 経由で流す)。`cargo fmt` (引数なし) だけは
  実行してよい。実行できないテストは、どのテストをどの filter で流せばよいかを最終報告に書く。
- 製品のバイナリを起動しない。`%APPDATA%\mimageviewer` に触れない。
- 作業が終わったら `cargo fmt` をかけ、変更をコミットする (この worktree で git に書けない場合は、コミットせずに報告する)。
  コミットのメッセージは英語、末尾に `Co-Authored-By: Codex gpt-6.1-sol <noreply@openai.com>`。
- 独立レビューは別の担当が行う。**自分が受けていないレビューの結果 (ACCEPT など) を文書・コミットに書かない。**
- 区切りで止めて報告せず、範囲を最後まで実装する。
- 最終報告 (日本語): 変更したファイルと要点、設計書から外れた箇所とその理由、§10 の確認の結果 (本のフォルダが一時的に無くなる処理)、
  流すべきテストの filter、未実装・未確認のこと。
