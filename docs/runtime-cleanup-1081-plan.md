# §1.1081 の残り: 祖先のジャンクションでの旧 runtime の掃除と、削除後の空の追加モデルのフォルダ

- 状態: 設計 (2026-12-14、設計 = ClaudeCode Opus、実装 = Codex Sol high の予定)。v6.3 に入れる (利用者決定)。
- 出どころ: §1.1081 の本体 (v6.2.0、追加モデルのリンク判定を根から下に限定) の「範囲の外」。コード読み。実機では再現していない。
- まれな失敗は既定の割り切り (ログ + 次回起動で再試行)。新しい再試行・状態は足さない。

## 1. 現状 (コード読み)

### 1.1 旧 runtime と EffeTune の古い世代の掃除 (`src/runtime_cleanup.rs`)

- 起動後の worker が `cleanup(data_dir, version, pinned_bundle)` を 1 回走らせる。
- 最初に `checked_ancestors(data_dir)` が、ドライブのルートからデータフォルダまでの**すべての段**で
  `symlink_metadata` を見て、リパースポイントがあれば Err にする。Err は `NotFound` 以外ログだけで、掃除を丸ごと見送る。
- EffeTune の世代の掃除でも `checked_ancestors(bundle)` が同じことをする。
- そのため、`%APPDATA%` (または `--data-dir` の祖先) を別ドライブへ移すジャンクションがあると、
  `runtime\<旧版>` (1 版あたり数百 MB) と EffeTune の古い世代が版を上げるたびに溜まる。
- 一方で、版の lease (`pin_version_at`) と lock の置き場所 (`runtime_locks::lock_path`) は、どちらも
  `fs::canonicalize` で実際の場所に解決しており、祖先のジャンクションを許している。掃除だけがより厳しい。

### 1.2 削除後の空の追加モデルのフォルダ

- 「削除の予約」を使う 3 種 (白黒漫画の拡大 MangaJaNai `addons/mangajanai`、その TensorRT エンジン
  `addons/mangajanai-trt`、AI 着色 `addons/sana-colorize`) は、次回起動の `startup` で
  `active.json`・`active.json.tmp`・`packs`・`downloads`・`REMOVE_PENDING` を消すが、根 (`addons/<kind>`) 自身は消さない。
  削除の予約は根が無ければ作る (`reserve_removal` の `create_dir_all(root)`) ので、未導入のまま予約しても空の根が残る。
- 予約を使わない種類 (AI 説明文・3D 写真・文字起こし・自動タグ: `remove_for_kind`) は根ごと消すので対象外。

## 2. 守る不変条件

1. 消す対象は、`<データフォルダの実際の場所>\runtime` の直下の semver 名の版 (現在の版以外) と、
   `runtime\<現在の版>\effetune` の直下の、ポインタも固定中の世代も指していない世代名のフォルダだけ。
2. `runtime` 自身、消す対象、消す対象の中身のどこかがリパースポイントなら、その対象 (runtime なら掃除全体) に触らない (今どおり)。
3. 消す対象の実際の場所の親が、所有ディレクトリ (runtime または effetune の container) の実際の場所と一致すること
   (`checked_child`、削除の直前にもう一度。今どおり)。
4. lock と lease の識別子は、掃除・launcher・core の lease のすべてで、同じ実際の場所から作られる (今もそうなっている。変えない)。
5. 追加モデル: 根より上のリンクは許し、根自身と根より下のリンクは拒否する (v6.2.0 のまま)。根は空のときだけ消す。中身を再帰で消すのは今どおり既知の名前だけ。

## 3. 変える判定

### 3.1 runtime の掃除

- `cleanup_with_processes` から `checked_ancestors(data_dir)` を外す。`fs::canonicalize(data_dir)` で実際の場所に解決し、
  その直下の `runtime` を今どおり `checked_child(&data_dir, &data_dir.join("runtime"))` で確かめる。
  - `checked_child` は解決前の `runtime` の項目自身を `symlink_metadata` で見る (リパースなら Err)。解決後の親が実際のデータフォルダであることも見る。
- **データフォルダ自身がリンクの場合: 許す** (祖先と同じ扱い)。理由: データフォルダは利用者 (または `--data-dir`) が選んだ場所で、
  launcher も core も同じパスを通して runtime を展開・使用する。掃除が見るのはそのリンクの先にある mIV 自身の runtime で、
  lease と lock も同じ実際の場所から作られる (不変条件 4)。追加モデル (v6.2.0) と VLM worker の展開もデータフォルダ自身のリンクを許している。
  危ないのは、`runtime` かその下のリンクで、利用者の別のフォルダ (semver 名のサブフォルダを持つもの) を指させる場合で、これは今どおり拒否する。
- EffeTune の世代: `checked_ancestors(bundle)` を外す。`fs::canonicalize(bundle)` の後、今の構造の検査
  (bundle の親 = 世代、世代の親 = container の実際の場所、世代名が `valid_generation`、bundle 名が `BUNDLE_NAME`) を残し、
  さらに `checked_child(&container, active)` と `checked_child(active, bundle)` で、解決後の世代・bundle が
  リパースでない直下のディレクトリであることを確かめる (解決後のパスで確かめるので念のための検査)。
  世代や bundle がジャンクションで別の場所を指していれば、解決後の親が container と一致せず、世代を残す (今どおり)。
- `checked_ancestors` は使う場所が無くなるので消す。冒頭のコメント (`Check ancestors too ...`) と
  `pin_version_at` のコメント (「cleanup's stricter ancestor refusal only skips deletion」) を新しい規則に合わせて書き換える。
- 変えないこと: 版の候補の列挙、`.locks` の除外、プロセスの image の照合 (image は今も canonicalize してから照合する)、
  `checked_tree`、lock の取得順、`remove_dir_all`、失敗のログと次回起動の再試行。

### 3.2 空の追加モデルのフォルダ

- 3 種の `startup` で、`REMOVE_PENDING` を消した後 (削除が全部終わった後) に、根を**空のときだけ**消す。
  共通の helper を `src/addon.rs` に 1 つ置く (例: `remove_empty_root(kind, root)`):
  1. `reject_links_for_kind(kind, root, root)` (根自身のリンクを拒否)。
  2. `fs::remove_dir(root)` (再帰しない。空でなければ OS が失敗させる)。
  3. `NotFound` は成功。空でない・その他の失敗はログに残して残す (状態は `Missing` のまま。削除の予約は済んでいるので `RemovalPending` に戻さない)。
- `addons` (種類の共通の親) は消さない。別の種類が同じ親を使い、取得の `create_dir_all` と競合し得るため。空の `addons` が 1 つ残るのは許す。
- 同じ worker の中で直列に動く (MangaJaNai と TRT は同じ owner の worker、Sana は自分の worker) ので、根を消している間に同じ種類の取得は始まらない。
  2 つの mIV が同時に動くことは single-instance で起きない。

## 4. テスト (すべて一時フォルダ。実ドライブのルート・本物の削除先は使わない)

ジャンクションは既存の helper (`mklink /J`、作れなければ失敗) で一時フォルダの中に作る。外の番兵ファイルが残ることを毎回確かめる。

### 4.1 runtime の掃除

1. 祖先にジャンクション: `temp/real` に `data` を作り、`temp/link` → `temp/real` のジャンクション経由で `cleanup(link/data, ...)`。
   旧版と古い世代が消え、現在の版・固定中の世代・ポインタの世代・`.locks`・非 semver 名が残る。bundle もリンク経由の綴りで渡す。
2. データフォルダ自身がジャンクション: `temp/data-link` → `temp/real-data`。1 と同じ期待。
3. 祖先にジャンクション + `runtime` 自身がジャンクション: 何も消えない (外の番兵も)。
4. 祖先にジャンクション + 版・世代の中にジャンクション (直下・入れ子): その対象だけ残り、ジャンクションの先が無事。ほかの旧版は消える。
5. 祖先にジャンクション + 固定中の世代が container の外の世代を指すジャンクション: 世代を消さない。
6. lease の識別子: リンク経由の綴りで `pin_version_at` した旧版の lease を持つ間は、実際の場所の綴りで `cleanup` しても残り (逆の綴りの組み合わせも)、lease を外すと消える。
7. 既存のテスト (`redirected_runtime_is_runnable_while_cleanup_stays_disabled`・`skips_reparse_runtime_root_pointer_and_publisher_lock`・
   `skips_direct_and_nested_junctions_in_versions_and_generations`・`refuses_targets_outside_the_canonical_runtime` ほか) は変えずに通す。

### 4.2 空の追加モデルのフォルダ

1. 3 種それぞれ: 導入済みの状態で削除を予約 → `startup` → 根が無い。`Missing`。
2. 未導入のまま予約 (根は予約が作る) → `startup` → 根が無い。
3. 根に知らないファイルがある → `startup` → 根とそのファイルが残り、`Missing` (エラーにしない)。
4. 祖先にジャンクション → `startup` → 実際の場所の根が消え、ジャンクションと外の番兵が残る。
5. 根自身がジャンクション → 今どおり拒否 (既存のテストを維持)、ジャンクションの先が無事。

## 5. 文書

- バックログ §1.1081 に、直したこと・テスト・データフォルダ自身のリンクの扱いを書く。
- マニュアル: 利用者向けの記述 (旧版の掃除・ジャンクション) は無いので変えない (実装時に grep で確かめる)。
