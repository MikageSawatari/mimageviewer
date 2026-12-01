# ブリーフ: §1.946 AI の自動タグ付け AT1a (土台: 保存・読み取りの層・辞書・追加モデル・作成ジョブ)

正本の設計は [auto-tagging-946-plan.md](auto-tagging-946-plan.md)。**§4.11 と §4.11.1・§4.11.2 が §4.1〜§4.10 より優先する**。
食い違いを見つけたら、実装で埋めずに止めて報告すること (設計担当が直す)。

## 前提 (必ず守ること)

- **アプリを起動しない。cargo のビルド・テストを実行しない** (`cargo fmt` だけ可。ビルドとテストは設計担当が `run-heavy.ps1` 経由で流す)。
- **git の commit・branch・reset・stash をしない**。作業ツリーに未コミットのまま残す。
- 着手前に読む: [docs/architecture-overview.md](architecture-overview.md)、[docs/async-architecture.md](async-architecture.md)、
  [docs/ui-responsiveness.md](ui-responsiveness.md) §4、[docs/tag-storage-and-xmp.md](tag-storage-and-xmp.md)、
  [docs/local-vlm-caption-plan.md](local-vlm-caption-plan.md) の §6 (作成ジョブ・保存の順序・本の表紙) と §5.6 (AI に見せる範囲)、
  計画書の §4.1・§4.2・§4.7・§4.8・§4.10・§4.11・§4.11.1・§4.11.2・§6 AT0 の 3 回目。
- CLAUDE.md の規則: UI スレッドで同期 I/O をしない (DB の読み書き・ファイルの読み込み・モデルの読み込みは worker)、
  `try_lock` → sleep の再試行を書かない、新しい区間に `perf::event` を入れる。
  **まれな失敗は割り切り** (ログ + 利用者への通知 [+ 次回の作り直し])。再試行・途中状態の保持・多段の回復は作らない。
- 手のタグ (`item_tags`・`tag_item_state`・`tag_write_worker` の今の仕事・`meta_undo`・サイドカー) の挙動を変えない。
- 永続データ: 今回足す表はすべて**未リリース**。移行は要らない (版の判定は表の有無でよい)。既存の表は変えない。

## このブリーフの範囲 (AT1a)

AT1 は 3 段に分ける。このブリーフは **AT1a だけ**。AT1b・AT1c は別のブリーフで出す。

| 段 | 内容 |
| --- | --- |
| **AT1a (今回)** | 表・読み取りの層・辞書・設定の値 (保存と既定値だけ)・追加モデル (`AddonKind::Tagger`)・推論・作成ジョブ (内部の API とテストまで) |
| AT1b | 作成の入口・進捗の小窓・環境設定の画面の項目・追加モデルの画面の項目、パネルの「AI のタグ」の行と外す/戻す、手のタグとしてコピー、範囲の消去、タグビュー・入力補完・タグの一覧への「AI」の項目、表示の設定の変更の経路、MCP と「AI に見せる範囲」、メタ情報の書き出し (v15) |
| AT1c | 一覧ごとの自動の表、内容の区分のボタン (★と同じ操作)、自動のタグでの絞り込み、facet・色の候補の共通の判定、SmartFolder の「保存されない条件」 |

AT1a の成果は、AT1b・AT1c が使う**内部の API と保存の形**。**AT1a では画面に何も出さない** (作成の入口・進捗の小窓・環境設定と追加モデルの画面の項目は AT1b。
独立レビュー 11 回目 P2-7: AT1a だけが master に入っても、結果を見られず消せない作成機能を利用者に出さないため)。

## 作るもの

### 1. `tags.db` の表 (計画書 §4.1・§4.11・§4.11.1)

`src/tags_db.rs` のスキーマ作成 (今の `CREATE TABLE IF NOT EXISTS item_tags …` の並び) に足す:

```sql
CREATE TABLE IF NOT EXISTS auto_tag_items (
  item_key     TEXT PRIMARY KEY,   -- 手のタグと同じキーの作り方
  run_id       INTEGER NOT NULL,
  model_id     TEXT NOT NULL,      -- 例 "haruka-tagger@a65f3de8a32d"
  vocab_version TEXT NOT NULL,     -- 辞書ではなくモデルの語彙の版
  score_floor  REAL NOT NULL,      -- 保存の下限 (0.2)。しきい値の設定はこれより下げられない
  mtime INTEGER, size INTEGER,     -- 作成時の署名
  cover_ref TEXT, rotation INTEGER,-- 本の表紙・非破壊回転 (AI 説明文と同じ扱い)
  rating_general REAL NOT NULL, rating_sensitive REAL NOT NULL,
  rating_questionable REAL NOT NULL, rating_explicit REAL NOT NULL,
  created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS auto_item_tags (
  item_key TEXT NOT NULL,
  tag      TEXT NOT NULL,          -- モデルの英語の語 (例 "long_hair")
  category TEXT NOT NULL,          -- 'general' | 'character' | 'copyright'
  score    REAL NOT NULL,          -- score_floor 以上だけを保存
  PRIMARY KEY (item_key, tag)
);
CREATE INDEX IF NOT EXISTS auto_item_tags_tag ON auto_item_tags(tag);
CREATE TABLE IF NOT EXISTS auto_tag_hidden (
  item_key TEXT NOT NULL,
  tag      TEXT NOT NULL,
  hidden_at INTEGER NOT NULL,
  PRIMARY KEY (item_key, tag)
);
```

- 行は**英語の語と区分だけで意味が分かる**ようにする (語彙の番号は使わない。§4.11.1 P2-6)。
- `rename_key_migration::STORES` (`src/rename_key_migration.rs`、`tags.db` の既存の登録の並び) に 3 表を登録する。衝突の規則は**表ごとに特別扱いせず**、
  既存の `tags.db` の表と同じ操作ごとの方針に従う (通常の改名・移動は `PathMigrationCollision::DestinationWins`、本の構造の操作は SourceWins。
  独立レビュー 11 回目 P2-5)。3 表は同じ方針で一緒に動くので、古いページの外した語が差し替え後のページに残ることはない。
  既存のテストの形に合わせて、改名・移動・本の構造の操作 (移動先が埋まっている場合の差し替え・入れ替え・コピーを含む) で 3 表が付いていくテストを足す。
- 手のタグの見え方は変えない。計画書 §4.1 の `all_item_tags` の見え方 (VIEW) は**作らない** (§4.11.1 で重ね合わせをやめたため。
  読み取りは下の 2 の層で行う)。

### 2. 自動のタグの読み取りの層 (新しいモジュール、例 `src/auto_tags.rs`)

AT1b・AT1c が使う唯一の読み取り口。**しきい値・外した語・1 枚あたりの上限・MCP の許可を、ここで検索の条件・件数・LIMIT より前に当てる** (§4.11.1)。

- 入力の条件を 1 つの値にまとめる: `AutoTagReadPolicy { thresholds: {general, character, copyright}, caps: {general, character, copyright}, settings_version: u64, ai_visible: Option<bool> }`
  (`ai_visible` は MCP の経路だけが `Some` を渡す。`Some(false)` なら自動の層を読まない)。
- 提供する読み取り (すべて worker から呼ぶ。UI スレッドから呼ばない):
  - `read_item(conn, item_key, &ctx) -> Option<AutoItem>`: 区分の 4 つの確からしさ・作成の記録・しきい値と上限を当てた語の一覧・外した語の一覧。
  - `read_items_bulk(conn, keys, &ctx) -> HashMap<key, AutoItemSummary>`: 一覧用 (区分の 4 つ + 語の一覧)。AT1c の一覧ごとの表が使う。
  - `match_terms(conn, terms, &ctx) -> Vec<TermMatches>`: タグビューの検索の部品。語ごとに、自動の層で当たる項目のキーと時刻 (`auto_tag_items.created_at`)
    の集合を返す。語の当て方は今のタグビュー (`src/tag_view.rs` の完全一致を優先・接頭辞) と同じ種類を、英語の語と辞書の日本語名の両方に当てる
    (正規化は手のタグの `tag_key` と同じ規則を流用)。**LIMIT はここではかけない**。複数の語の AND・手のタグとの合成・時刻順の並び・LIMIT は、
    タグビューの側 (AT1b) が手のタグの語ごとの集合と合わせてから行う (独立レビュー 11 回目 P2-4)。
  - `tag_counts(conn, &ctx, prefix, limit)`: タグの一覧・入力補完用。件数は項目単位。自動のタグだけの集計で、手のタグとは混ぜない (§4.11.1)。
- 読み取りの文脈は `AutoTagReadContext { policy, dictionary: Arc<TagDictionary>, settings_version }` として 1 つにまとめ、同じ版の辞書としきい値で
  検索・集計する (辞書を読み直すと版が進み、古い版で準備した結果は呼び出し側が捨てる。AT1b)。
- 上限は「しきい値を通った語を確からしさの高い順に区分ごとに上限まで」。SQL で書きにくければ、項目ごとに読んでから Rust で当ててよいが、
  件数・LIMIT はその後で数えること。
- しきい値は保存の下限より下にならないようにする: 設定の読み込み時に `max(設定値, 0.2)` にし、読むときも項目ごとに `max(しきい値, その行の score_floor)` で当てる
  (後の版で下限を変えても、古い行に無い範囲を要求しない。§4.11.1 P2-7)。

### 3. 辞書 (§4.11・§4.11.1)

- 形式 (JSON、UTF-8、BOM なし):
  ```json
  {"format": 1, "vocab": "haruka-tagger@a65f3de8a32d",
   "entries": {"long_hair": {"cat": "general", "ja": "長い髪"}, "...": {}}}
  ```
  上書きの辞書は同じ形で、書いた語だけを上書きする。`"ja": ""` は「日本語名なし (英語で出す)」、`"hide": true` は「この語を付けない」
  (読み取りの層で常に除く。U3 の利用者の判断で、語を選んで除く処理はコードに持たない。除くのは利用者が辞書に書いた語だけ)。
- 既定の辞書は **mIV 本体に同梱**する (追加モデルを消しても使える。§4.11.1 P2-6)。置き場所は `assets/tagger/ja-dictionary.json` などとし、
  `include_bytes!` か配布物の同梱かは既存の同梱の前例 (`docs/project-reference.md` のファイル構成) に合わせて選び、選んだ理由を報告する。
  中身は設計担当が並行して作っている下書きを後で入れる。**今回は 10 語程度の仮の辞書でよい** (形式とテストのため)。
- 上書きの辞書は `<data_dir>/tagger/ja-overrides.json`。無ければ無いでよい。読み込みは起動時と「辞書を読み直す」の操作のときに worker で行う。
  壊れた JSON は読み込まず、ログと通知を出し、既定の辞書だけで動く (割り切り)。
- 辞書は不変の値 (`Arc<TagDictionary>`) として持ち、読み直したら新しい値に差し替えて表示の設定の版 (`settings_version`) を進める
  (版が進んだときの画面の作り直しは AT1b)。
- 引く API: `display_name(tag, lang_mode) -> Cow<str>`、`english_for_japanese(query) -> Vec<&str>`、`is_hidden_by_user(tag)`、`category(tag)`。

### 4. 設定の値 (§4.11 U5・U7)

`src/settings.rs` に足す (保存と既定値だけ。環境設定の画面の項目は AT1b):
- `auto_tag_threshold_general` / `_character` / `_copyright` (既定はそれぞれ 0.35。下限 0.2、上限 0.95)
- `auto_tag_cap_general` / `_character` / `_copyright` (既定 20・3・2)
- `auto_tag_name_mode` (`Japanese` / `English` / `Both`、既定 `Both` = 日本語名 + ツールチップで英語)
- 設定の変更で `settings_version` を進めるだけにする (表示の作り直しは AT1b)。
- 既存の設定のテストの形 (保存→読み込み→既定値) に合わせてテストを足す。新しい設定は「編集→OK→効果」の通しのテストを AT1b で足す。

### 5. 追加モデル `AddonKind::Tagger` (§4.7)

- `src/addon.rs` の `AddonKind` に `Tagger` を足し、`src/depth_addon.rs` の形 (`addon_root`・`model_path`・`validate_index`・`ModelAddon` の包み) に合わせて
  `src/tagger_addon.rs` を作る。固定タグ `tagger-model-v1`、保存先 `<data_dir>/addons/tagger/`。
- 配布するファイル: `haruka-tagger.onnx` (822,251,226 バイト、sha256 `b28b2297e3b17609ee4f1bb211f4f84906cfa9b35fad7f51a99bd492c774d2f5`)、
  `haruka-tagger_metadata.json` (12,733,242 バイト、sha256 `2cf9d93efb84c6c2fe253e444ae6b6b47caf5c4e426eb38aa1b7ac24d5f1b3fe`)、LICENSE (Apache 2.0)、
  NOTICE (元のモデル名・作者・コミット `a65f3de8a32d`・土台 `timm/eva02_base_patch14_448.mim_in22k_ft_in22k_in1k` の MIT・学習元 Danbooru)。
  index の形・sha256 の検査は深度の追加モデルと同じ。メタデータの JSON 用に `FileKind` (`src/addon.rs`) へ新しい種類 (例 `Vocabulary`) を足す
  (今の `Model`・`Mmproj`・`License`・`Notice` には当てはまらない。既存の index には影響しない)。**GitHub への公開は設計担当が行う** (今回はコードと index の検査のテストまで)。
- 追加モデルの画面 (既存の一覧) への項目の追加は AT1b。

### 6. 推論 (§4.2 の 1 件の流れの 3・4、§6 AT0 の 3 回目)

- 新しいモジュール (例 `src/ai/tagger.rs`)。`AiRuntime::with_external_session(path, f)` (`src/ai/runtime.rs`) で DirectML の
  セッションを使う。新しい worker exe は作らない。
- **runtime の所有** (独立レビュー 11 回目 P2-6): 深度の推定 (`src/depth_estimation.rs` の worker が `Arc<AiRuntimeInitOwner>` と `LocalAiActivityLease` を持つ形) と同じく、
  App の共有の `AiRuntimeInitOwner` と、ジョブの間ずっと保持する `LocalAiActivityLease` を worker に渡す (リモートがローカルの AI の停止を正しく判断するため)。
  `with_external_session` は中で共有の mutex を持つので、**1 件の推論の区間だけ**を包み、ジョブ全体を包まない。
- CPU: runtime が DirectML を使えないときの CPU への切り替え (`src/ai/runtime.rs` の既存の振る舞い) はそのまま使う。Tagger 専用の「CPU では使えない」判定は作らない (遅いだけ)。
- 前処理: RGB でない画像は白の上に合成して RGB。縦横比を保って長辺を 448 に bicubic で縮め、白の 448×448 の中央に置く。0〜1 にして
  ImageNet の平均 (0.485, 0.456, 0.406)・標準偏差 (0.229, 0.224, 0.225) で正規化。NCHW `[1, 3, 448, 448]`。出力 `[1, 98782]` の logits を sigmoid。
  **入力・出力の名前は固定で書かず、セッションの入出力の一覧から取る**: 配布元の README の例は入力名を `images` と書いているが、取得した ONNX を
  onnxruntime 1.24.4 で開くと入力名は `input`・出力名は `logits` だった (設計担当の確認、§6 AT0 の 3 回目)。実モデルの任意実行のテストで、入力の名前・形・出力の長さを確かめる。
  白への合成は、合成前のアルファを保ったまま行う (AI 説明文の縮小の経路 `resize_rgb` は使わない。透明な画像で結果が変わるため)。
  参考実装は `scripts/autotag-eval/run_tagger.py` の `preprocess_haruka` (Python。配布元の `haruka_infer.py` は合成していない画像を RGB にしている不具合があり、参考実装では直した)。**Rust の前処理の出力が Python と一致するテスト**を、
  小さな合成画像 (不透明・半透明・透明を含む) で足す (期待値は Python で作って定数として埋める。設計担当が値を作るので、テストの枠と比較の許容差だけ用意してよい)。
- 出力の位置と語・区分の対応は `haruka-tagger_metadata.json` の `idx_to_tag`・`tag_to_category` で引く。`rating_g/s/q/e` は名前で引いて区分の 4 つにする。
  `artist`・`year` は捨てる。general・character・copyright は `score >= 0.2` だけを残す (しきい値と上限は読み取りの層で当てる)。
- メタデータの JSON (12MB) の読み込みはジョブの worker で 1 回だけ行う。

### 7. 作成ジョブ (§4.2、§4.11、§4.11.1)

AI 説明文の作成ジョブ (`src/ai/caption_job_worker.rs`、`src/ui_dialogs/caption_job.rs`) と同じ形で作る。同じにするもの:
入口 (一覧の右クリック・選んだ項目・背景なら今のフォルダの直下。**画面への配線は AT1b**)、対象の選び方 (`CaptionTargets` に相当)、本の表紙の解決 (`resolve_book_cover`)、
画像の読み込み (`decode_canonical_image`、EXIF + 非破壊回転)、進捗の小窓、中止、終了時の停止 (`stop_caption_job_for_exit` に相当)。

- 状態は 1 つの型: `AutoTagActivity = PreparingModel{targets} | Running | Stopping | Finished | Removing{phase}` (§4.2)。
  `Removing` の中身は AT1b で使う (今回は型だけでよい)。AI 説明文のジョブとは排他にしない。メタ情報の取り込みとは排他 (取り込みは
  `Finished` 以外では始めない。`PreparingModel` を含む)。
- 飛ばす判定: `auto_tag_items` に行があり、署名・`cover_ref`・回転・`model_id`・`vocab_version` が今と一致すれば飛ばす (worker が DB を読む)。
- 保存は**ジョブの worker が自分の接続で行い、`tag_write_worker` には流さない**: `BEGIN IMMEDIATE` → 署名を取り直して読んだときと比べる (違えば書かない)
  → その項目の `auto_item_tags` を消して入れ直し、`auto_tag_items` を書く (`auto_tag_hidden` には触れない) → `COMMIT`。
  `rename_migration_writers_busy` の待ち対象にしない。
- 完了の通知: 項目ごとの「自動のタグが変わった」を UI へ返す。UI 側の受け手 (表示のキャッシュの失効・一覧の読み直しの要求) は AT1b・AT1c で
  つなぐので、今回は通知の型と送る所まで (受け手は何もしない枠でよい)。
- 失敗: 読めない画像は次へ。モデルの読み込みの失敗はジョブを止めて通知。再試行しない。
- 追加モデルが無いとき: AI 説明文と同じく、作成を要求したら取得の確認へ進み、`PreparingModel { targets }` で取得を待ってから開始する
  (`src/ui_dialogs/caption_job.rs` の `request_create_ai_captions`〜`start_caption_job` の流れ。独立レビュー 11 回目 P2-3)。AT1a ではこの流れの内部の部品
  (状態の遷移と、取得の完了で開始する処理) とテストまでを作り、画面の入口は AT1b でつなぐ。

## テスト

- 表の作成 (新規の DB・既存の DB に足すとき)、3 表の改名の追従 (STORES)、
- 読み取りの層: しきい値・上限・外した語・利用者の辞書の `hide`・`ai_visible = Some(false)` が、件数と LIMIT の前に当たること (小さな DB を作って確かめる)。
  英語の語と日本語名のどちらの検索でも当たり、項目ごとに重複しないこと。
- 辞書: 既定 + 上書きの合成、`"ja": ""`・`"hide": true`、壊れた上書きの JSON で既定だけになること。
- 推論: 前処理の一致の枠、出力の区分の振り分け (メタデータの小さな偽物で)。
- ジョブ: 飛ばす判定、署名が変わったときに書かないこと、中止、`AutoTagActivity` の遷移、メタ情報の取り込みとの排他、AI 説明文と同時に動けること。
  実モデルを使うテストは既定では走らない形 (環境変数でモデルのパスを渡したときだけ) にする (AI 説明文の統合テストの前例に合わせる)。
- 走らせるテストの filter を報告に書くこと (設計担当が `run-heavy.ps1` で流す)。

## 報告してほしいこと

- 変えたファイルと、上の 1〜7 のそれぞれをどこで実装したか。
- 設計と違う判断をした所と理由 (無ければ「無し」)。計画書と食い違って止めた所。
- 足したテストと、流してほしい filter。
- AT1b・AT1c に渡す API の一覧 (名前と役割)。
- 独立レビューの結果を文書に書かない (受けていないレビューを書かない)。
