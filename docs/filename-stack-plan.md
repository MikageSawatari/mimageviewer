# ファイル名 prefix スタック表示 実装計画

§1.418追補（2026-12-05、fix-418-extension-folders、未取り込み・実行未確認）:
走査済みdirectoryの種類は初回採用だけでなく、同じsource内の集約/flatへの行差し替えにも保持する。
`swap_stack_view_items` は既存の `SpreadPresentationSource` を引き継ぎ、`a.zip` という実フォルダを
投影後に拡張子から書庫へ分類し直さない。新しい状態フィールド・I/O・入力経路の変更はない。
`stack_projection_keeps_extension_named_directory_kind_418` で両投影を検査する。実行での確認は設計担当が行う。

ステータス: **実装済み (v2.0.0、2026-06-20)**。v2.1.0 でサブ展開ビュー上のスタックにも対応。
当初設計 (2026-06-19 起案) から実機フィードバックで
ナビモデルを変更した (メンバーグリッド方式 → 集約グリッド + 直接フラットフルスクリーン)。
本書は最終実装に合わせて更新済み。下記「実装サマリ」が最新の正本。

## 実装サマリ (v2.0.0 で実装された最終形)

- **フォルダ手動順との排他（§1.911）**: スタック ON の間は物理フォルダの手動順を適用しない。
  記録・active・inventory は同じ物理一覧の owner に保持し、初回グループ化の install でも退役させない。
  手動順を選ぶと既存の stack toggle 準備処理で OFF にし、共通 sort refresh で再表示する。
  スタックの ON/OFF だけでは手動記録を DB へ書かない。サムネイルの並べ替えドラッグも抑制し、
  スタック中のドラッグは既存の native drag の受付と制限に従う。対象判定は
  [フォルダ手動順の設計](folder-manual-order-plan.md) §5〜§7 と共有する。

- **長さ順 (§1.762)**: 物理フォルダの `StackMember` は materialize 済みの完全な
  `ListingSortMetadata` を保持し、group 比較・集約・flat の各経路へ渡す。mtime / size だけから
  組み立て直して長さを落とさない。単独の動画・音声は長さ順に並び、集約スタックセル自身と
  画像は `ListingDuration::Missing`。代表を長さ順で選び直さず、不明は両方向で末尾、同値は名前昇順。
  非対応のサブ展開などでは共通 capabilities の判定に従い長さ順を使わない。

- **モジュール**: 純ロジック [src/filename_stack.rs](../src/filename_stack.rs) (lib+bin、`StackMember` /
  `StackGroup` / `StackView` + `prefix_of` / `group_media` / `materialize_aggregated` /
  `materialize_flat` / flat-index 写像 / `stack_jump_target`)、App グルー
  [src/filename_stack_ui.rs](../src/filename_stack_ui.rs) (bin-only、トグル / 開く intercept /
  ビュー切替)。
- **新 GridItem**: `GridItem::Stack { key, representative, count }` (集約グリッドの畳んだセル。
  ZipDir と同じ仮想コンテナ扱い = pin / snapshot / file-op / checkable / rating すべて対象外)。
- **2 段ビュー (メンバーグリッドは無し)**:
  - **集約グリッド** = 1 グループ 1 セル。複数枚画像はスタックセル + 右上「N 枚」バッジ、単独は
    通常 Image/Video セル。コンテナ (フォルダ/ZIP/PDF) は先頭に素通し表示。
  - **フラット読書フルスクリーン** = セルを開くと `self.items` を全画像展開 (`materialize_flat`) に
    差し替えてフルスクリーンへ。閉じると集約へ戻る (`stack_reconcile_after_fullscreen_close`)。
- **トグル**: アドレスバー右端、サムネ枚数「12/345」の左の selectable「スタック」。ON/OFF は
  transient (`stack_mode_requested`、永続化しない)。別フォルダ/検索/ドライブ一覧へ移ると自動解除。
  通常フォルダに加えて、サブ展開スナップショット表示中にも利用できる。
- **サブ展開ビュー連携**: 複数フォルダの画像が混ざるため、サブ展開中は親フォルダ単位で分類する。
  ユーザー定義スクリプトも同じ AST を使い回しながら親フォルダごとに `group(files)` を呼び、
  返されたキーに親フォルダスコープを付ける。これにより同名 prefix / 先頭連番が別フォルダ間で
  誤結合しない。OFF 時は保持済み `SubfolderExpansionSnapshot` を再インストールして元の
  フラットなサブ展開一覧へ戻す。
- **集約待ちのカーソル**: 通常フォルダへの入場意図は `InternalHydration` で最終の集約一覧まで
  引き継ぐ。再訪時の復元を OFF にした入場は、集約・絞り込み後の可視先頭を選ぶ。
  待っている間の明示カーソル操作、読み込みの選択ヒント（起動・親戻り・操作結果等）、
  全画面から同一覧への着地は、既存の `stack_selection_target` に実パスで保持して優先する。
  集約後の番号は採用する候補から解決し、最終の可視性も再確認する。別の明示入場を採用したら
  前の要求の選択は退役する。
  §1.804: 通常フォルダへ入った仮の一覧から集約結果への置き換えは、同じ読み込みの続きとして
  扱い、`folder_history` と session 位置の離脱記録を行わない。ON は入場前の記録を集約後へ適用し、
  記録も他の復元対象も無ければ集約・絞り込み後の可視先頭を選ぶ。待機中の明示の選択解除も
  `StackSelectionTarget::Clear` で「指定なし」と区別し、集約後に引き継ぐ。`Clear` は cursor owner が
  `Explicit(_)` と `target=None` を受理した場合だけ、呼び出し側の意図から作る。`ExplicitKeep`・
  読み込みヒント・全画面からの戻り等では、可視0件などで選択が無ければ「指定なし」にする。
  Explorer の余白クリックは、既に選択が無い場合も handler で明示の解除として分類する。
  ON の入場では install 前の仮一覧のスクロール位置を既存の hydration 継続へ載せ、
  履歴復元後に適用する（選択の reveal は維持）。
  仮一覧の自動選択番号は記録せず、手動スクロールを含む現在の表示位置は出荷済みの動きどおり保つ。
  OFF の可視先頭・スクロールの扱いは変更しない。更新は仮の一覧の位置記録を集約後にも使うため、
  この変更は入場意図に限定し、切替・`InternalInstall`・サブ展開の記録は維持する。
  前回スタックなしで離れた記録が集約後の別項目に当たる場合は、番号で記録する既存の性質として残す。
- **v4.1.0 A2 の切替**: 10 万件級の入力は UI で 2,048 件ずつ複製し、スクリプト・既定への
  fallback・grouping・集約/flat の materialize・ページ編集の exact-key snapshot と投影を worker で
  行う。UI は context / items generation / subfolder snapshot / request sequence とページ編集・★・タグ
  write stamp を確認してから install する。flat の実ページは synthetic folder prefix で再照会しない。
  `Stack` セルは引き続きコンテナであり編集キーを持たない。サムネとバッジの意味は変えない。
  flat 受理時に aggregate の順と投影を同じ bundle に保持し、fullscreen を閉じたら即座に戻す。
  復帰用の大きな `StackPreparedItems` は `StackReturnState::Ready` 内でBoxへ収納する。
  Appを直置きで肥大化させず、同じbundleの所有・stamp照合・一度の値移譲を維持する。
  復帰時はBoxから取り出して既存の一覧採用へ渡し、取消・別viewへの移動では既存の状態破棄に従う。
  保持 stamp が古い場合は aggregate の入力を抑止して worker で再読込する。読込再試行では
  grouping を再実行せず候補順を使い、書込中は guard の repaint を待つ。失敗時の wake は
  100 ms–4 s の bounded backoff とする。separator・script・sort・カテゴリ表示順の変更は
  grouping 結果の受理前に照合し、変わっていれば現在の設定で再準備する。
- **カテゴリ表示順**: 集約 / フラットの materialize は通常グリッドと同じ 4 カテゴリ表示順を
  `grid_item::arrange_grid_items` で適用する。スタックセルは画像カテゴリ、動画と音声は
  動画・音声カテゴリとして扱う。
- **背景の集約完了と閲覧終了（§1.232、第5回レビュー）**: 完了候補の採用は、viewer の終了とは
  別の判断とする。既存の park 後、通知・一括終了と同じ `projected_viewer_session_open` が
  実在する viewer（index 不在の再開待ちも含む）を示す場合だけ真の終了を行う。
  viewer がない cold PDF の一覧用 password 要求・入力を、集約完了の副作用で取り消さない。
- **サムネ**: 代表は実画像ファイルなので**専用 cache key 不要** — その実ファイルの通常 per-file
  サムネをそのまま要求・再利用する (toggle 跨ぎでキャッシュ命中)。当初案の `stackthumb:` は不採用。
- **ナビ (フルスクリーン)**: `↓↑`=全画像フラット順送り (境界越え) / `Shift+↓↑`=次/前スタック先頭へ
  ジャンプ / `Ctrl+↓↑`=フォルダ移動 (据え置き)。Phase 4 初期実装で
  `FsStackJumpPrev/Next` として `KeyAction` 化し、動画では `VideoVolume*` を優先する。
- **区切り文字**: `settings.stack_separator: char` (既定 `_`、`#[serde(default)]`、永続)。
- **②製本との連携 (§5)**: 集約グリッドでスタックセルを選択 → ピン本/アクティブ本へ追加すると、
  `add_grid_selection_to_named_book` が `stack_member_paths` でメンバー実パスを取り出し、
  各メンバーを `book_page_source_for_stack_member` で**通常の Grid 追加と同じ規則**に合流させる
  (= スタック解除 → メンバー全選択 → 追加 と同結果)。具体的には `book_page_source_for_idx` の
  Image+Grid 分岐をパスベースで再現し、①同一本ページは拒否、②色補正/非破壊回転があれば
  `AdjustedFile` に焼き込む。メンバーは集約 items に出ず idx を持たないため、params/rotation は
  `adjustment_db.get_page_params` / `rotation_db.get_key` を `page_path_key` 同形のキーで直接引く
  (`set_page_params` が DB へ書き戻すので集約ビューでも正しく拾える)。エラー時は部分コピーせず全体中止。
  (Codex P2 第1ラウンド: メンバー展開を追加 / 第2ラウンド: 旧 `stack_member_book_sources` の
  生 `File` 展開が同一本拒否・補正/回転焼き込みを迂回していたのを上記パスベース経路へ是正)。
- **トグルの有効条件**: `stack_mode_available` は実ディレクトリ表示、または
  `items_are_subfolder_expansion_view && subfolder_expansion_snapshot.is_some()` のときだけ true。
  PDF ページ一覧 / ZIP / 検索合成を除外し、Ctrl+F 現在地検索中 (`show_search_bar` /
  `search_filter` / `search_pending`) も不可 (トグルで検索フィルタが消えるため)。
- **MVP 制限**: スタックモード中の Ctrl+F / facet は集約セル単位で照合し、隠れたメンバー名/メタは
  未評価。内訳: **種別 / 拡張子の facet は代表画像で評価** (集約セルは image-like)、**メンバー単位の
  メタデータ facet (タグ / AI モデル / AI ツール) は集約セルを一律で素通し** (= `facet_tag_filter_applies`
  / `facet_ai_filter_applies` がスタックを対象外にする。集約セル単体ではメンバーのタグ/AI メタを
  評価できないため、全落ちさせず残す。タグ facet と AI facet で挙動が食い違わないように揃えた)。
  Ctrl+F も prefix キーで照合。Shift+↓↑ は端で no-op (次フォルダは Ctrl+↓)。breadcrumb は集約=
  フォルダパスのまま。
- **新機能なのでマイグレーション不要** (CLAUDE.md「永続データ・スキーマ変更時の判断」)。
- **AI 説明文のフォルダ全体作成**: 集約セルだけでは隠れた画像が欠けるため、同じ context の
  `StackView.passthrough` と `groups.members` から直下の実画像を取り出す (再走査・グリッド再生成なし)。
  選択したスタックセル自体は現行のタグ操作と同じく対象外で、メンバーを個別の実画像として選択した場合は対象。
  経緯と検証は [ローカルAI説明文 §21.9.1](local-vlm-caption-plan.md#2191-独立レビュー1回目への対応-基準-4fbba7d34)。

---

## 当初設計 (履歴。最終実装は上記サマリが正本)

## 0. 背景と目的

2026-06 の機能拡張検討で確定した整理系機能のひとつ。pixiv / danbooru 等のダウンローダは
**1 つの投稿に複数画像があると、ファイル名の前半 (prefix) が共通で後半 (suffix) だけ変わる**
(例: `12345678_p0.jpg` / `12345678_p1.jpg` …)。これをフラットな一覧で見ると、1 投稿の
複数ページがバラけて見通しが悪い。

- **目的**: フォルダ内の画像を「投稿 = スタック」に畳んで一覧の見通しを上げ、スタック単位で
  読む / 整理する。
- **seed-stack 案 (メタデータ署名でまとめる) は不採用**: ユーザーが seed 違いを作らなく
  なった (毎回ランダムプロンプトを混ぜる運用) ため需要が消えた。ファイル名 prefix 方式は
  ダウンローダ由来の整理に汎用で、実装も軽い (本計画で置換)。

### 想定ユースケース
- **pixiv/danbooru 等の多画像投稿**: 1 投稿を 1 サムネイルに畳んで一覧。
- **AI 生成の連番出力**: 同一プロンプトのバリエーションが共通 prefix を持つ場合の集約。
- **②製本との連携**: スタックを丸ごと「本」へコピーして仕分け ([compile-book-plan.md](compile-book-plan.md) §11.5)。

## 1. 中核モデル: スタック = フォルダ内の一時的な仮想本

- **グループ化キー = ファイル名の「末尾の区切り文字の前」**。既定の区切り文字は `_`、設定可能。
  例: `12345678_p0.jpg` → 末尾 `_` の前 = `12345678` でグループ化。danbooru 系は命名が
  まちまちなので区切り文字を設定で変えられるようにする。
- **全グループを仮想スタックにする (単独ファイルも "1 ページのスタック")**。これはナビゲーション
  の一貫性のため (§3.4)。グリッド表示上は単独スタックを通常サムネイルとして描く (§3.3) が、
  内部のグループ構造は単独でもスタックとして持つ。
- **スタックは「フォルダ内の一時的な仮想本」**として扱う。mIV のフルスクリーンは既に
  「コンテナまたぎ Ctrl+↑↓ / コンテナ内ページ送り」の二段ナビを持つ
  ([fullscreen-navigation-consistency.md](fullscreen-navigation-consistency.md))。スタックを
  この "コンテナ" に見立てれば、既存のナビ実装にそのまま乗る。

## 2. 既存資産との接続 (実装は薄く済む見込み)

v1.3.0 のネスト ZIP ツリー ([nested-zip-tree-plan.md](nested-zip-tree-plan.md)) が構造的にほぼ
同型 (区切りを `/`→`_`、対象を ZIP エントリ→フォルダ内の実ファイルに替えた版)。実ファイルなので
ZIP エントリの間接層も DB も無いぶん、ZIP ツリーよりむしろ簡単。

| 必要な処理 | 流用元 |
| --- | --- |
| 仮想コンテナのグリッドアイテム (実パスを持たない・代表サムネ + 件数バッジ) | `GridItem::ZipDir` / `GridItem::SearchContainer` ([src/grid_item.rs](../src/grid_item.rs)) |
| 表示リストの差し替え | `start_loading_items()` の単一チョークポイント ([src/app.rs](../src/app.rs)) |
| 集約ビューへ入る / Backspace で戻る (in-memory にリスト再構築) | Ctrl+G ドリルダウン ([src/global_search_ui.rs](../src/global_search_ui.rs)) |
| 「現在の本だけ」で見開きペアをリセット | ZIP ツリーの `materialize_current` 系 |
| 仮想グループの代表サムネのキャッシュ ID | `stackthumb:<prefix>` を追加 (既存 `zipdir:` / `searchrep:` / `#pin:` と同じ prefix 方式、[src/thumb_loader.rs](../src/thumb_loader.rs)) |
| 重い I/O を UI スレッドから外す | 既存 worker + mpsc + cancel ([ui-responsiveness.md](ui-responsiveness.md)) |

**DB 変更なし・非破壊** (ファイルを動かさない)。

## 3. 機能設計

### 3.1 トグル
- **ツールバーのフォルダ欄右端にスタックトグル** (Ctrl+G の集約と同系の文言 / ボタン)。
- ON で現在フォルダの画像をグループ化して表示、OFF で通常一覧に戻す。

### 3.2 グループ化ロジック (純関数)
- 入力 = 現在フォルダの**画像ファイルのみ**の一覧。フォルダ / ZIP / PDF / 動画 / 変換アーカイブは
  対象外 (グループ化に混ぜない。スタックモード中の表示可否は §3.6)。
- prefix = ファイル名 (拡張子を除いた basename) の**末尾区切り文字の前**。区切り文字が無い
  ファイルは prefix = basename 全体 (= 単独スタック)。
- **2 個以上同一 prefix が揃ったグループだけを「畳んだスタック」**として扱い、グリッドで
  代表 + 枚数バッジを描く。単独 (1 個) は通常サムネイルとして描く (バッジなし)。
- グループ内の並びは現在のソート設定に従う。

### 3.3 グリッド表示
- 1 スタック = 1 サムネイル。代表画像 = グループ先頭 (ソート順の最初)。
- **2 枚以上のスタックには枚数バッジ**、単独スタックはバッジなし (見た目は通常一覧と同じ)。
- 代表サムネのキャッシュキーは `stackthumb:<prefix>` (グループの先頭が変わればキーも変わる)。
- グリッドの矢印キーはスタック間でカーソル移動 (スタック = 1 セル)。

### 3.4 ナビゲーション (二段)
- **グリッドでスタックをクリック / 開く = そのスタックの先頭からフルスクリーン読書に入る**。
  単独スタックはその 1 枚を直接開く (中間のメンバー一覧は挟まない)。
- **フルスクリーン中**:
  - **通常ページ送り (↑↓ / クリック / ホイール等) = スタック内のページ移動**。
  - **Ctrl+↑↓ = 次 / 前のスタックへ移動** (既存のコンテナまたぎ Ctrl+↑↓ を流用)。
  - **見開きペアはスタックごとにリセット** (`materialize` 相当)。スタック末尾での送り / 境界
    ヒントは既存のフォルダまたぎ挙動に合わせる。

### 3.5 containment と自動解除
- **containment は "ビューモード" として実装** (ハードロックしない)。Ctrl+G 集約と同じ流儀で、
  スタックへドリルイン / Backspace で集約ビューへ戻る。
- **その仮想ツリーの外へ移動しようとしたら自動でスタックモードを解除**する (別フォルダへ移動 /
  検索 / ドライブ一覧等への遷移でトグル OFF)。固定ロックはしない。

### 3.6 横断系との整合
- **選択 / チェック / シェル操作 / ドラッグアウト / ★ / タグ**: スタックを展開した後の
  メンバーは実 `GridItem::Image(PathBuf)` なので、これらは展開後そのまま動く。
- **ソート**: グループ内 / スタック間の並びにソート設定を反映する。
- **facet フィルタ / Ctrl+F**: スタックモード中の絞り込み挙動 (グループ単位で残すか、メンバー
  単位で評価してから再グループ化するか) は実装時に詰める (§7 のテスト対象)。
- **MVP では「スタックを丸ごと操作」を基本**とし、メンバーをグリッドに展開して個別選択する
  経路は将来拡張 (②製本との連携 §5 で多くの用途はカバーできる)。

## 4. 非対象 / 制約
- 画像以外 (フォルダ / ZIP / PDF / 動画) はグループ化対象外。スタックモード中の一覧での
  扱い (非表示にするか素通し表示するか) は実装時に決める。
- スタックの内容を実ファイルとして書き換えない (純粋な表示集約)。

## 5. ②製本との連携
- スタックモードで**スタックを選択 → ピン留めした本のボタンを右クリック = そのスタックの
  メンバー全部をその本へコピー追加** ([compile-book-plan.md](compile-book-plan.md) §11.5)。
  重複は skip + トースト (§11.2)。
- 左右クリックの規約 (左=開く / 右=追加) はツールバー統一モデル
  [toolbar-customization-plan.md](toolbar-customization-plan.md) §1.1 に従う。スタックトグル
  自体もこの refactor 後のツールバー上のモードトグルとして置く。

## 6. 永続データへの影響 (未リリース新機能)
| 対象 | 状況 | 対応 |
| --- | --- | --- |
| スタックトグルの ON/OFF | **永続化しない** (transient) | フォルダを出ると自動解除 (§3.5) するので、セッションをまたいで保持しない |
| 区切り文字設定 | 新規 settings フィールド | `#[serde(default)]` で既定 `_`。後方互換 |
| サムネキャッシュ | `stackthumb:<prefix>` を追加 | 既存 prefix 方式に追従、スキーマ非依存 |

新機能のため**マイグレーション不要** (CLAUDE.md「永続データ・スキーマ変更時の判断」)。

## 7. テスト
- prefix 分割の純ロジック unit test: 末尾区切り文字の前で正しく切れる / 区切り文字なしは
  basename 全体 / 2 個以上だけ畳む / 単独はバッジなし。
- ナビ: グリッドクリック→フルスクリーン先頭、フルスクリーンで ↑↓=スタック内・Ctrl+↑↓=
  スタック間、見開きがスタックごとにリセットされる。
- 自動解除: 別フォルダ / 検索 / ドライブ一覧へ移動するとトグル OFF になる。
- 横断系: 展開後メンバーへの ★ / タグ / シェル操作 / ドラッグアウトが効く。facet / Ctrl+F の
  スタックモード時挙動。

## 8. ドキュメント同時更新 (実装時)
- [spec.md](spec.md) (設定項目: スタック区切り文字) / [virtual-folders.md](virtual-folders.md)
  (仮想グループの分岐) / [architecture-overview.md](architecture-overview.md) (新しい仮想
  アイテム種別を足した場合) / htdocs マニュアル・製品ページ (内部用語を出さない方針)。

## A2 編集情報の再読込中

フルスクリーンの flat 表示を閉じると、保持した集約順とページ編集の投影をその場で復帰する。
保存情報がその後に変わっていた場合は、集約画面を表示したまま worker で再読込する。
その間は bundle 所有の `grid_item_input_allowed` でアイテム入力を一括判定する。セルと背景の
ポインタ操作（右ドラッグのリング、ダブルクリック、ドラッグ、タッチを含む）、ゲームパッドの
選択・決定・リング、キーボード・メニュー・ツールバーの削除・名前変更・★/タグ・編集・
外部ツール・export は受けない。Esc、別画面への移動、アイテムに依存しないメニュー・
ツールバー・設定・window 操作は続けられる。
連続 8 回の読込失敗（4 秒上限で 2 回失敗）後は、最後に受理した集約表示で操作を再開し、
日本語の非 modal 通知を一度表示する。候補順を再計算せず、4 秒間隔を上限に編集・★・タグ情報を
裏側で再読込し、成功時に差し替える。遷移で旧 request は破棄する。

## 成功Deleteと保持投影（2026-10-14、§1.375レビュー修正）

自己Deleteの成功分は、表示行だけでなくStackViewのmember／passthroughとaggregate／flat対応表にも反映する。
既存のdelete workerが元のgrouping／rating順snapshotからsurvivorを準備し、同じ候補順から対応表を作る。
保持した集約投影は既存candidate読込みで準備する。2枚から単独Imageへの変更でも、生存画像の編集・★・
タグを持つ投影を返す。maintenance lease解放後のworkerで行い、UIへ全件clone・sort・同期I/Oを足さない。
DeletePendingの同じ終端でcontext／generation／元view Arcを確認し、表示行除去と同時に受理する。
途中取消・部分失敗は成功分だけを採用し、共有Arcの兄弟contextは変更しない。
削除中の背景Stack採用／close reconcileは既存modalの終端まで延期する。
監視scanがEqualでも、この完了境界で対応表は整合済みなのでinstallを省ける。
読込み失敗はログ＋通知し、flat survivorを保ち、観測不明＋既存の一覧復帰時refreshへ渡す。
未採用のflat列をaggregate modeとして既存Recoveringへ渡さない。

初回分類中の成功Deleteも、元のExtracting／Grouping／Retryの所有資格を照合して旧要求を
取消・retirement workerへ渡す。通常Folderは観測不明から既存の再走査で分類をやり直し、
サブ展開は削除後のcurrent itemsと既存snapshot／tombstoneから同じ分類入口を再開する。
成功ゼロでは初期要求を残す。新pending owner・UIでの全件複製・同期I/Oは増やさない。
