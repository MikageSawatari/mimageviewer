# 大量の AI タグでのタグ検索の負荷 (§1.1022) — 計測と改善の設計

- 状態: **実装済み・関連テスト成功・改善前後を計測 (§7)、独立実装レビュー ACCEPT (§7.3)。master 未取り込み**、2026-12-08。担当: tag-search-1022 (Opus 5.5 設計・検収、実装 Codex Sol)。
- 正本の経緯・報告: [next-release-backlog §1.1022](next-release-backlog.md)。
- 計測の道具: `src/tag_view/bench_1022.rs` (ignored test。合成 `tags.db` の生成と区間計測、アプリは起動しない)。

## 1. 計測 (改善前、2026-12-08、メイン PC、dev-runtime profile)

### 1.1 合成 DB

| 名前 | 項目 | AI タグの行 | 1 枚あたり | 大きさ | 置き場所 |
| --- | --- | --- | --- | --- | --- |
| normal | 10,000 | 399,981 (40 / 枚) | 11.8 KB | 112 MB | `G:\home\mimageviewer-tmp\tag1022\normal` |
| big | 100,000 | 9,999,731 (100 / 枚) | 35.4 KB | 3,376 MB | `G:\home\mimageviewer-tmp\tag1022\big` |

- スキーマは `TagsDb::open_at` (`init_schema`) が作り、行は AI タグ付けの保存 (`auto_tag_job_worker::save`) と同じ SQL で入れる。
  語は同梱辞書の語を Zipf 分布で選び、確からしさは順位で下がる (0.2〜0.99)。キャラクター 0〜2・作品名 0〜2、
  外した語 0.5%、手のタグ 3%。パスは実在の空ファイル (分類の stat を本物にするため)。
- big の 1 枚あたりの大きさ (35.4 KB) は報告者の分析値 (約 35 KB) に合わせた。**1 枚あたり 100 行・キー長 120 は推定**で、
  本物の AI タグ付けの行数分布は未照合 (サブ PC での照合の依頼文は統括へ渡す)。

### 1.2 区間ごとの時間 (big、単発)

| 区間 | 時間 | 備考 |
| --- | --- | --- |
| `read_filtered` と同じ SQL を全行読むだけ | 9.0 s | 1,000 万行。plan は items の索引 → `auto_item_tags` の主キー索引 → 本体行 → hidden |
| 同じ SQL に `t.score >= 0.35` を JOIN 条件で足す | 5.0 s | しきい値未満の行は表示にも上限の消費にも関わらない (§3.2) |
| タグ索引で `long_hair` の候補項目を数える | 0.25 s | 57,774 項目 |
| 索引を飛び飛びに読んで全語を列挙 | 0.08 s | 25,587 語 |
| `popular_tag_counts` | 12.8 s | 全件を `HashMap<String, AutoItem>` に読んでから集計。作業セット +226 MB |
| `tag_counts` (入力補完、接頭辞つき) | 13.4〜13.6 s | タグの付与のダイアログで入力ごと (worker は最新の要求だけ処理) |
| `match_terms_with_kinds` | 15.5〜18.5 s | もう一度全件を読み、行ごと・要求ごと・英日 2 回 `normalize_tag_key` |
| `select_tag_view_matches` | 15.8〜18.6 s | ほぼ上の照合 |
| `run_tag_view_search` (空の検索語 = タグビューを開く) | 13.0 s | 人気タグ集計だけ |
| `run_tag_view_search` (語あり) | 29.4〜31.9 s | 人気タグ + 照合 + 1 万件の分類 (約 0.7 s) |
| 取り消してから worker が止まるまで | 26.7〜28.1 s | 取消の確認は全件読み取りの後 (分類の loop) にしかない |
| 「long_hair」を 150ms 間隔で 1 文字ずつ | **最後のキーから 462 s** | 9 本が同時に走る。CPU 合計 4,050 s、作業セットのピーク 2.0 GB |

normal でも、単発の検索 1.3〜1.7 s に対し、同じ連続入力は最後のキーから 11.5 s・CPU 98 s・ピーク 227 MB。
同時に走ると 1 本あたりの CPU が 7〜15 倍に膨らむ (原因は未特定。SQLite・アロケータの競合を疑うが確かめていない)。

### 1.3 原因

1. **検索 1 回で全件を 2 回読む**。`run_tag_view_search_with_visibility` が検索語と無関係な `popular_tag_counts` を毎回呼び、
   続く `select_tag_view_matches_with_context` → `match_terms_with_kinds` が同じ全件読み取りをもう一度行う。
2. **照合が行ごとに正規化する**。`name_matches` は `normalize_tag_key` (NFKC + 小文字化 + 文字列の確保) を、
   項目 × 表示タグ × 要求数 × 英日で呼ぶ。big で約 6〜9 s。
3. **取消が効かない**。全件読み取り・集計・照合の中に取消の確認が無い。
4. **入力 1 文字ごとに新しいスレッドを起動する**。`ui_main` の `query_changed` → `execute_tag_view` →
   `spawn_tag_view_search`。前の要求は取消フラグを立てるだけで、3. により最後まで走り切る。
   報告者規模では 30 s 級の処理が文字数ぶん同時に走り、CPU とメモリを使い切る。これが「フリーズに近い」の経路。
5. UI スレッドに同期で届く DB 読み取りは無い (`poll_tag_view` は `try_recv`、結果の採用は他の検索結果と同じ)。
   画面の止まり方は UI スレッドの block ではなく、上の worker が全コアを使うことによる (推定、報告者の実機では未確認)。
6. DB のロック: WAL なので AI タグ付けの書き込みは止めないが、30 s 級の読み取り transaction が重なる間は checkpoint が進まず
   WAL が伸びる。キャッシュの作り直しは今は無い (毎回全件)。
7. バックアップ (`VACUUM INTO`、最初の書き込みで 1 回・別スレッド) は normal で 0.8 s。big は未計測 (§6 で追記)。検索の経路とは別。

## 2. 変えないもの (意味の不変条件)

- しきい値・項目ごとの下限 (`score_floor`)・外した語・辞書で隠した語・区分ごとの上限は、照合・件数・LIMIT より前に当てる
  (`read_filtered` の 1 か所の判定。auto-tagging-946-plan §4.3)。上限の同点は英語名の昇順。
- 照合: 英語名と日本語名の両方、完全一致・接頭辞の選び方、手のタグとの層の和、語の AND、並び順、結果の上限、
  `select_tag_view_matches_with_context` の「両層を 1 つの snapshot で読む」。
- 人気タグ: 件数の降順 → 英語名の昇順で 20 語。項目ごとに数え、日本語名が同じ別の英語名は別に数える。
- MCP の拒否は SQL を読まない。読み取りの失敗は今と同じ表示 (「AI タグを読めません」/ ログ + 空)。
- tags.db のスキーマは §1.1022 では変えない (索引も足さない)。後続の
  [§1.1028](ai-tag-store-1028-plan.md) で AI タグを `auto_tag_items.terms` と `auto_tag_terms` に移す。
  見えるタグの意味・常駐 worker・索引の寿命と更新条件は本書のまま。

## 3. 改善の設計

### 3.1 タグビュー検索を 1 本の常駐 worker にする (取消と同時実行の問題を構造で消す)

持ち主の型・import 退役の保持・異常終了後に再作成しない現行規則は [§1.1034 段 C §5](tag-index-prebuild-1034-plan.md#5-段-c-検索-service-の持ち主をまとめる-11026-の-12) を参照 (以下は §1.1022 当時の記録)。

- App が `TagViewSearchService` を 1 つ持つ (最初の検索で起動、App の破棄で終わる)。`execute_tag_view` は今と同じく前の
  `TagViewPending` を取り消し、新しい要求を service へ送る。
- 要求は**差し替え可能な 1 件の枠** (`Mutex<Option<Request>> + Condvar`) に置く。新しい要求は未処理の要求を置き換え、
  置き換えられた要求の結果の送信側はその場で落ちる。実行中の検索は常に 1 本、未処理は常に 1 件以下 (独立レビュー P3)。
- **service の終了** (App の破棄・service の drop): 所有者が終了の印を立てて Condvar を起こす。worker は索引の組み立て・照合・
  分類・sidecar 探索・結果の準備の**全段階**で終了の印を見て止まる (今の要求の取消フラグと同じ確認点に終了の印も加える)。
  本番の UI は join しない。テストは worker の終了 (接続を閉じたこと) を待ってから一時ディレクトリを捨てる (`AppTestEnv` の隔離境界)。
- **現役の要求の切断** (`poll_tag_view` で今の pending が `Disconnected`、または submit の失敗): worker の異常終了・起動失敗を意味するので、
  ログと利用者への表示 (`reject_message`) を出す。自動の再起動・再試行はしない (まれな失敗の割り切り)。置き換えた古い要求は
  App が既に pending を捨てているので poll の対象にならない (独立レビュー P2-3)。
- worker は `tags.db` の接続を 1 本持ち続ける (`open_at` で開いた後は読むだけ。data dir が変わったら開き直す)。
- **メタ情報インポートの接続解放 = service を終わらせる** (2026-12-08 設計担当決定)。
  `App::quiesce_metadata_transfer_context_writers(true)` は tag writer の解放要求より前に、
  現役 pending を取り消して service に終了を要求する。`JoinHandle::is_finished()` で worker の終了
  (接続解放) を毎フレーム確認し、未終了なら `Ok(true)`、終了したら service を `None` にして既存の静止処理へ進む。
  UI で join・待機はせず、期限・再試行・service の再開状態は足さない。
  `resume_metadata_transfer_context_readers` では検索 service を触らず、次の `execute_tag_view` が遅延起動して索引を作り直す。
  `execute_tag_view` は service が無い場合に加え、終了要求済みまたは worker 終了済みなら古い service を join せず捨てて新規起動してから submit する (待機取消後も同じ。古い worker は自律終了する)。
  import はモーダルだが、自動再検索で接続が開くまれな場合は既存の「tags.db を使っている接続がある」エラーで import が止まる扱いとし、追加の仕組みは作らない。

### 3.2 見える AI タグの索引 (検索語に依らない部分を 1 回だけ読む)

**§1.1028 による読み取り元の更新**: 語の一覧 `auto_tag_terms` と外した語を同じ読み取り transaction で読み、
`auto_tag_items.terms` の「語の番号 + f64 の点数」を解いて共通可視判定へ渡す。
以下の旧表への JOIN の押し込み (`FILTERED_TAG_JOINS`) は §1.1022 当時の実装記録で、新しい形式では使わない。
指定キーの読み取りは点数順の列を必要なところまで読み、全件・索引の組み立ては語の一覧を transaction 内で一括読取する。
索引が保持する項目ごとの未使用 `words` は廃止し、語ごとの項目一覧を使う。

- `auto_tags` に `VisibleAutoTagIndex` を足す。1 回の読み取りで、項目 (キー・`created_at`) ごとの**見える**タグ (語の番号)、
  語ごとの項目の一覧、語ごとの英語名・日本語名の正規化済みキー、人気タグ (件数の降順 → 英語名) を持つ。
- 見えるかどうかの判定は `read_filtered` と**同じ関数**を通す (行ごとの判定を 1 つの関数に切り出し、`read_filtered` と索引の
  組み立ての両方が使う)。判定を 2 か所に書かない。
- **しきい値未満の行を SQL で落とす**: `LEFT JOIN auto_item_tags t ON t.item_key = i.item_key AND (t.score >= ?min OR t.category NOT IN
  ('general','character','copyright'))`。`?min` は生の policy 値ではなく `AutoTagThresholds::for_category` を通した 3 区分の値の最小
  (丸め・非有限値の既定化を含む)。落とした行は、もともと表示されず上限も消費しない (`read_filtered` は上限を数える前に `continue`)。
  - 条件は `ON` に置く (`WHERE` にすると、見えるタグが無い処理済みの項目が消え、`read_item` の `Some` の契約が変わる)。
  - 未知の区分の行は低い確からしさでも落とさない。今は区分の解析が hidden・確からしさ・上限の判定より先なので、低スコアの未知区分も
    エラーになる。この契約を保つ (独立レビュー P2-1)。変更前の期待値を固定した回帰試験を置く (新旧 API の比較だけにしない)。
  - `score_floor`・hidden・辞書で隠した語・有限性・上限・同点の英語名順は今どおり Rust 側で判定する。`+inf` は SQL を通って Rust が落とし、
    `-inf` は SQL で落ちる。NaN は `score REAL NOT NULL` に通常の bind では入らない (SQLite は NULL として扱う) ので試験の対象にしない。
  - 既存の `read_filtered` 自身にも入れる (下の 3.4)。
- 照合: 要求ごとに、まず全語 (2.5 万語程度) から `name_matches` と同じ規則で合う語を選び、その語の項目一覧の和を取る
  (日本語名が同じ別の語で同じ項目が重なっても、項目は 1 回)。出力は今と同じ `Vec<TermMatches>` (項目キー昇順、`created_at` つき)。
  手のタグとの和・語の AND・並び順・最後の LIMIT は既存の `select_tag_view_matches_with_context` の処理をそのまま使い、
  自動の層の読み取りだけを索引に差し替える。MCP の拒否は索引の取得・SQL より前に判定する。
- 組み立ての中では 4,096 行ごとに中断の確認をする。中断するのは service の終了 (App の破棄) だけで、後から来た検索要求では
  組み立てを止めない (同じ索引が要るので、止めると入力中ずっと作り直しになる)。要求ごとの取消は索引の後の処理 (照合・分類) で見る。

### 3.3 索引を使い回す条件 (更新条件)

- 索引は worker の接続に結び付け、次の組が一致する間だけ使う:
  1. 読み取りの文脈: `AutoTagReadPolicy` (しきい値・上限) の一致と `settings_version` (辞書の差し替えでも進む)。
  2. DB の内容: 読み取り transaction の中で最初の読み取りで snapshot を固定した後の `PRAGMA main.data_version`。
     SQLite は、同じ接続で読んだ `data_version` が**ほかの接続 (別プロセスを含む) の commit** の後に必ず変わると定めている。
     worker の接続は書かないので、どこからの書き込み (AI タグ付け・外す/戻す・消す・改名の移行・取り込み・手のタグ) でも作り直しになる。
     同じ transaction の中で検索の両層を読むので、索引と手のタグの層は同じ snapshot になる。
- 順序を固定する: 明示 transaction の開始 → main DB の表の実際の読み取り (snapshot の固定。`BEGIN` や表を読まない `SELECT 1`
  だけでは固定されない) → `PRAGMA main.data_version` → 索引の検証・組み立てと手のタグの層の読み取り → transaction の終了。
  分類 (stat) や要求待ちの間は transaction を持たない。
- `data_version` は接続ごとの値で、接続をまたいだ比較・開き直しの前後の比較・commit 数としての扱いはしない。data dir が変わって
  接続を開き直したら、値が偶然同じでも索引を捨てる。
- `AUTO_TAG_WRITES` の世代や行数・最大 rowid の指紋は使わない (プロセス外の書き手・削除と追加が同数のときを見落とす)。
- AI タグ付けの最中は commit ごとに `data_version` が変わるので、その間の検索は毎回作り直す (big で約 5〜6 s の見込み。今の 30 s より短い)。
- 設定・辞書の変更は今どおりタグビューを閉じる (auto-tagging-946-plan §4.3)。索引は文脈の不一致で次の検索時に作り直す。
- メモリ: big で数十 MB の見込み (項目キー + 語の番号)。App の終了まで持つ (import の静止で service を終了するときは破棄)。タグビューを閉じても捨てない (次に開くときの 5 s を避ける)。
  捨てる場合との比較は独立レビューで判断をもらう。

### 3.4 索引を使わない呼び出し元も軽くする

- `read_filtered` に 3.2 のしきい値の絞り込みを入れる (全呼び出し元: パネル・一覧・リモート・MCP・入力補完)。
- `match_terms_with_kinds` と `tag_counts` の照合を、行ごとの正規化から「語ごとに 1 回の判定を覚える」形にする。
- リモート・MCP・入力補完 (`auto_tag_suggestions`) は今回 service の索引を共有しない (所有者と寿命が別。共有は後続の候補)。

### 3.5 状態の組み合わせを減らす検討 (CLAUDE.md の既定)

- 採用: 同時実行をやめて 1 本の worker・最新の要求だけにする (取消の組み合わせを持たない)。索引の所有者を worker の 1 か所にする。
  更新の判定を SQLite の `data_version` 1 つにまとめ、書き手ごとの通知を作らない。
- 見送り: 検索中のモーダル化 (入力しながら絞り込む今の使い方が変わる)。書き込みごとの差分更新 (書き手が多く、取りこぼしの経路が増える)。
- まれな失敗 (組み立て中の DB の異常など) は割り切る: 今と同じエラー表示とログ。再試行・途中状態の保持はしない。

## 4. 受入条件

- 意味の同値: ランダムな合成 DB (外した語・辞書で隠した語・同点・下限・NaN・未知の区分・MCP の拒否を含む) で、
  索引の照合・人気タグが既存の `match_terms_with_kinds` / `popular_tag_counts` と一致する。既存の tag_view / auto_tags のテストが通る。
- 押し込みの回帰: 低い確からしさの未知区分の行が今どおりエラーになる、見えるタグの無い処理済み項目が `read_item` で `Some` のまま、
  を変更前の期待値で固定する。
- 更新 (実ファイルの WAL で。`:memory:` だけで代えない): ほかの接続の commit (AI タグの追加・外す・消す・手のタグ) の後の検索が
  新しい内容を返す。`BEGIN` の後・snapshot 固定の前の commit を取り込む。固定の後に別接続が commit しても、その検索では古い索引と
  古い手のタグが一致し、次の transaction で更新される。checkpoint / TRUNCATE の前後で更新を見落とさない (値の増え方や
  checkpoint 後の値の不変は要求しない)。接続を開き直したら値が同じでも索引を捨てる。
- worker: 実行中の検索は常に 1 本・未処理は 1 件以下、置き換えた要求は結果を送らない、service の終了で組み立て・照合・分類の
  どこでも止まる、現役の要求の切断と submit の失敗はログと表示を出す、テストは worker の終了を待ってから一時ディレクトリを捨てる。
- import: 起動済みの検索 service の解放要求は worker が終わるまで busy、終了後は service を捨てて既存の静止処理へ進み、
  tags.db を WAL→DELETE に切り替えられる。readers の resume では再起動せず、その後の検索で service が作り直される。
  既存の `open_import_connection_names_held_tags_db_instead_of_raw_locked_error` の意味は変えない。
- 計測 (同じ合成 DB、`bench_1022`): big で、索引ありの検索が 1 s 前後 (分類を含む)、組み立てが 6 s 前後、
  連続入力で最後のキーから結果までが組み立て 1 回分程度、取消から停止までが索引の後の処理の範囲。normal で今より遅くならない。
  normal の初回の組み立て・再検索・閉じて開き直した後、big の組み立て中のピークと保持するメモリを記録する。

## 5. 範囲外・後続の候補

- 入力補完・リモート・MCP の索引共有。
- 同時実行時に 1 本あたりの CPU が膨らむ件の原因調査 (1 本にすれば今回の経路では起きない)。
- 報告者へ VACUUM・タグの削除・保存数の制限を求めることはしない (§1.1022 の方針)。

## 6. 記録

- **import との衝突の解決 (2026-12-08 設計担当決定・実装済み、runner 検証待ち)**:
  `metadata_transfer::switch_tags_to_rollback_journal` は WAL→DELETE のため tags.db の全接続解放を必要とし、
  既存試験 `open_import_connection_names_held_tags_db_instead_of_raw_locked_error` も接続保持時の失敗を固定している。
  §3.1 に「解放 = service を終了」を追記し、`App::quiesce_metadata_transfer_context_writers(true)` が
  tag writer の解放要求より前に pending の取消・service の終了要求・スレッド終了の非同期確認を行うよう変更。
  終了した service は `None` にし、readers の resume は変更せず、次の検索で新規起動する。
  `TagViewSearchService::is_finished` は終了印ではなく thread の終了を確認し、UI の join・待機は追加していない。
  App 回帰 `tag_search_1022_import_stops_search_service_before_tag_writer_and_next_search_recreates_it` は
  実行中 reader の保持中の busy・writer 解放との順序・終了後の WAL→DELETE・次の検索の作り直しを検査する。
  既存 import 接続保持試験は変更していない。実装担当の自己確認として既存経路と所有順序をソースで照合した。
  - 設計担当の runner 報告: ビルド成功、関連 filter は116件中115件成功。上記 App import 試験のみ
    journal mode 切替で DatabaseBusy。原因は追加試験が quiesce 後の App 自身の idle `tags_db` 接続の
    引渡し・破棄を省略したこと。本番は `advance_metadata_transfer_writer_wait` が接続を取り出し、
    `start_import_worker_with_progress` が閉じてから import する。既存 App import 試験と同様に
    `app.tags_db.take()` を閉じ、切替後は本番同様 `TagsDb::open_at` で再開するよう試験だけを修正した。
    本番コード・busy timeout・retry は変更していない。修正後の試験は未実行で runner 待ち。
  - 待機取消後の残存 service も設計担当の追加決定に従い解決。`execute_tag_view` は
    `shutdown_requested() || is_finished()` の service を join せず捨て、新規起動してから submit する。
    worker 終了前・終了後の両方を `tag_search_1022_search_replaces_shutdown_service_before_and_after_worker_exit` で検査し、
    旧 worker の終了前にも新しい検索結果が返ることと、テストの一時領域破棄前に旧接続が閉じることを確認する。
    既存 submit 失敗の App 試験は直接の失敗注入へ変更し、起動失敗保持と切断表示の試験も維持した。
    import の quiesce と readers の resume は追加変更していない。実行・検証結果は runner 待ち。
- 2026-12-08 実装（自動検証・整形・性能の実測は設計担当の共有 runner 待ち）。
  - `src/auto_tags.rs`: 行の可視判定を `accept_visible_tag` に集約し、既存読取と索引で共用。
    3区分の補正済みしきい値の最小を JOIN の ON へ押し込み、未知区分と空の処理済み項目の契約を維持。
    既存の照合・入力補完は英語名ごとに判定を記憶する。
    `VisibleAutoTagIndex` が項目・語番号・正規化済み英日語・posting・人気タグを保持し、
    `AutoTagIndexCache` が実表読取→data_version→文脈一致の検証・再構築を担当する。
  - `src/tag_view.rs` / `src/tag_view/search_service.rs`: 自動の層の取得だけを差し替える共通 selector、
    transaction 内の索引・手のタグの読取、transaction 外の分類・sidecar・結果準備を接続。
    単一 worker・最新1件の枠、要求取消と終了の確認、接続変更時の索引破棄、テスト専用 join を実装。
    比較用の one-shot 検索はテスト用に残した。
  - `src/app.rs` / `src/app/tests.rs`: 遅延起動・起動失敗保持・submit、切断と submit 失敗のログ・表示、
    Drop の終了通知とテスト時の接続解放待ちを実装。detached の述語・viewport 経路は変更していない。
  - 回帰は `tag_search_1022_index_` / `tag_search_1022_pushdown_` / `tag_search_1022_worker_` と
    App の `tag_view_` テストへ追加。固定期待値、ランダム合成の同値、実ファイル WAL の外部 commit・
    snapshot 前後・checkpoint/TRUNCATE・同値 version での開き直し、要求置換と各段階の取消・終了を検査する。
    §4 の NaN は §3.2 の説明どおり score の bind 試験にはせず、非有限しきい値の補正と +inf score を検査する。
  - `src/tag_view/bench_1022.rs`: 旧区間を維持し、ignored `tag_search_1022_measure_indexed` に
    組み立て、構築済み照合・分類、service 初回・再検索・閉じて開き直す相当、取消、150ms連続入力、保持作業セットを追加。
    メモリ値は SQLite とアロケータも含むプロセス作業セットとして記録する。
  - cargo・rustfmt・commit・実アプリ起動は実行していない。`git diff --check` と UI グリフ検査は成功。
    性能の目標達成・自動テスト成功は未確認。独立レビューは設計担当が別の担当で行う。

- 2026-12-08 設計の独立レビュー 1 回目 (gpt-6.1-sol / xhigh、read-only、基準 4490fca12): ACCEPT-WITH-CHANGES。
  P2-1 (押し込みで低スコアの未知区分のエラーが消える)・P2-2 (service の終了を全段階とテストの終了境界まで定義)・
  P2-3 (現役要求の切断を無通知にしない)・P3 (未処理を 1 件の枠に) をすべて受け入れ、§3.1・§3.2・§3.3・§4 に反映した。
  `data_version` の方式・索引を App 終了まで持つ判断・手のタグだけの更新でも作り直す方針は、レビューで妥当とされた。

## 7. 改善前後の計測 (同じ合成 DB、2026-12-08、メイン PC、dev-runtime profile)

改善前は efb2a1dda の `tag_search_1022_measure`、改善後は 86d0e8b5f の `tag_search_1022_measure` (索引を使わない経路) と
`tag_search_1022_measure_indexed` (索引・service)。DB は §1.1 の big (約 3.5 GB) と normal。結果の JSONL は
リポジトリ外の `G:\home\mimageviewer-tmp\tag1022\{before,after}-*.jsonl`。時間は壁時計、CPU は `GetProcessTimes`。
報告者の環境での観測ではない (合成 DB での計測)。

### 7.1 タグビュー (App が使う service 経由)

| 区間 | big 改善前 | big 改善後 | normal 改善前 | normal 改善後 |
| --- | --- | --- | --- | --- |
| 初めての検索 (索引の組み立てを含む) | 29〜32 s (毎回) | 7.6 s (初回だけ) | 1.4〜1.9 s (毎回) | 0.64 s (初回だけ) |
| 2 回目以降の検索 (「long_hair」、分類・結果準備を含む) | 29〜32 s | 0.58 s | 1.4〜1.9 s | 0.32 s |
| 閉じて開き直した後の検索 | 29〜32 s | 0.57 s | 1.4〜1.9 s | 0.28 s |
| 取消から停止まで (索引の組み立て後) | 27〜28 s | 約 2 ms | 1.0〜1.3 s | 2〜5 ms |
| 150ms 間隔の連続入力、最後のキーから結果まで (索引あり) | 462 s (9 本同時、CPU 4,050 s、ピーク 2.0 GB) | 0.57 s | 10.7〜11.5 s | 0.31 s |
| 同上 (索引の組み立てから) | — | 6.8 s | — | 0.36 s |
| 索引を保持するメモリ (プロセス作業セットの増分、下の注) | — | 約 72〜83 MB | — | 約 18〜26 MB |

- 「初回だけ」は、DB の内容と表示条件が変わらず、同じ service を保持している間のこと。ほかの接続の commit (AI タグ付け・
  手のタグの変更を含む)、表示条件 (しきい値・上限・辞書) の変更、import による service の終了の後は、次の検索で組み立て直す。
- 保持メモリは SQLite のページキャッシュとアロケータを含むプロセス作業セットの差で、索引だけの大きさではない。代表値に採ったのは
  索引の組み立て直後と検索後の区間 (big: 78・81・81・83・72 MB、normal: 18・26・21・23・25 MB)。big の閉じて開き直した後 (28 MB) と
  normal の連続入力後 (約 −2 MB) はこれより小さく、ページキャッシュの追い出しやアロケータの返却に左右される。

- 索引を組み立て中の取消は、組み立てを最後まで続ける (§3.1: 入力のたびに組み立てをやり直すと終わらないため、止めるのは
  service の終了だけ)。big で組み立て中に取消した場合の停止までは 7.1 s (= 組み立て 1 回分)。
- 索引の上での照合だけなら big で 1〜20 ms、人気タグは 0 ms。
- 索引を直接呼ぶ `run_tag_view_search_indexed` (bench の単体区間) は big で 0.25〜2.0 s で、同じ「long_hair」が service 経由
  (0.58 s) より遅い 1.96 s だった。CPU も 1.3 s 対 0.55 s。差の理由は調べていない (App は service 経由だけを使う)。
- big の単体区間 `auto_tag_index_build cold_cache` (cold は索引が未構築という意味で、OS のファイルキャッシュの状態は測っていない) は
  壁時計 109 s・CPU 32 s で、後の service の初回 (7.6 s・CPU 7.6 s) と大きく違う。原因は確かめていない。CPU に対して壁時計が
  77 s 長いので読み込み待ちの可能性はあるが、計測では区別できない。このような遅い初回が起きる場合も、改善後は組み立てが
  上の条件で 1 回になり、改善前のように検索のたびには起きない。

### 7.2 索引を使わない経路 (Remote・MCP・入力補完)

§3.4 の押し込みと照合結果の記憶だけが効く。取消の確認は従来どおり全件読みの中には無い。

| 区間 | big 改善前 | big 改善後 | normal 改善前 | normal 改善後 |
| --- | --- | --- | --- | --- |
| `popular_tag_counts` | 12.8 s | 7.7 s | 0.49 s | 0.39〜0.41 s |
| `match_terms_with_kinds` | 15.5〜18.5 s | 8.0〜9.4 s | 0.79〜1.03 s | 0.44〜0.54 s |
| 入力補完 (`tag_counts` の前方一致) | 13.4〜13.6 s | 7.2〜7.8 s | 0.57〜0.58 s | 0.36〜0.42 s |
| `run_tag_view_search` (one-shot) | 29〜32 s | 16.5〜17.8 s | 1.4〜1.9 s | 0.90〜1.5 s |
| 取消から停止まで (one-shot) | 27〜28 s | 17.6〜18.1 s | 1.0〜1.3 s | 0.5〜0.8 s |

normal のどの区間も改善前より遅くなっていない。

### 7.3 自動テストと独立レビュー

- 関連 filter `test(/tag_search_1022|auto_tags_|auto_tag_view|tag_view|metadata_transfer_quiesces_and_resumes_all_context_writer_handles|open_import_connection_|cold_dialog_owners_keep_app_stack_footprint_bounded/)`
  で 116 件すべて成功 (86d0e8b5f、共有 runner)。lib 全件は master への取り込みの後に統括が流す。
- 独立実装レビュー 1 回目 (gpt-6.1-sol / xhigh、read-only、基準 86d0e8b5f): ACCEPT-WITH-CHANGES。製品コードの指摘はなし
  (意味の同値・接続単位の失効キー・transaction 外の分類・worker の置換と終了・import の drain・通知・Remote/MCP の
  索引なし経路・UI の同期 I/O と join の追加なし、を確認)。条件は P2 の試験補強 1 件: snapshot 固定の回帰試験が試験自身で
  先に表を読んでいて、本番の固定読み取りを消しても通ってしまう。
  → 71f59dc23 で、warm cache の `get_or_build` を BEGIN の直後に呼び、別接続が両層を commit した後も同じ transaction では
  両層とも旧内容、次の transaction で両層とも新内容になる試験に補強 (関連 116 件成功)。
- 独立実装レビュー 2 回目 (同じ担当、基準 71f59dc23): ACCEPT-WITH-CHANGES (記述の P3 のみ)。同梱の SQLite では
  `PRAGMA main.data_version` も `OP_Transaction` で snapshot を固定するため、本番の SELECT を消しても試験は落ちないとして、
  1 回目の P2 は撤回された (試験は観測できる snapshot の意味を検査しており、それで足りる)。試験のコメントの誤った前提、
  §7 の「初回だけ」の条件・109 s の原因の断定・保持メモリの採った区間を直した。
- 独立実装レビュー 3 回目 (同じ担当、基準 ec6626990): **ACCEPT** (追加指摘なし)。
