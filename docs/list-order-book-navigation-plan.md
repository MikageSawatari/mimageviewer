# 一覧の表示順で前後の本へ移る操作 (§1.444)

2026-10-26 第 3 版 (ClaudeCode)。第 3 版の独立レビューは ACCEPT WITH CHANGES で、指摘 4 件を反映済み (§9)。設計・作業指示・検収 = ClaudeCode、実装 = Codex、独立レビューは通常どおり。
v4.9.0 の候補。コードの事実は 2026-10-26 時点の master を読んだもので、実行時の観測は無い。

- 2026-10-26 利用者決定: **Ctrl+↑↓ (フォルダの木の順) は変えず、別操作にする**。一覧の順は「その一覧の中」しか
  たどれず、サブフォルダへ降りられないため、既定を置き換えると今の使い方ができなくなる。
- 第 1 版・第 2 版は独立レビュー (Codex gpt-6.1-sol xhigh) で REJECT。第 2 版の残件は、開く要求の由来を
  採用の時点まで運ぶ配管 (Direct に載せる場所が無い、warm PDF は先に採用される、ZIP/PDF の移動は後で採用される、
  ★固定は採用口を通らない) と、表示先・gate・停止条件の記述。第 3 版は **今の本の位置を状態として持たず、
  表示中の本から毎回求める** 形に改め、由来の配管と保持・破棄の遷移表そのものを無くした (§5・§9)。

## 1. 目的と前提

- 報告 (5ch >>613・>>617、用途は報告者に確認済み): スマートフィルタで絞り込み、日付の逆順に並べたサムネイル一覧で、
  **表示されている本 (ZIP / フォルダ等) を、表示されている順に次々と開いて確認したい**。
- 既存の操作はこの用途に合わない (コード確認):
  - `FsCtrlNavPrev/Next` (Ctrl+↑↓) は `handle_fullscreen_ctrl_nav_context` (`src/ui_fullscreen.rs` 約 42078) から
    `start_folder_nav` (`src/app.rs` 約 57675) の **フォルダの木の DFS** へ進む。順序は `folder_tree_sort_order` で、
    一覧の並べ替え・絞り込みとは別。
  - `FsSiblingPrev/Next` (Ctrl+PageUp/Down) は同じ親の兄弟をたどる別操作。
- 本を開くと、一覧の `items` / `visible_indices` / `details_order` は本のページで置き換わり、親の一覧の順序は残らない。
- 土台にする前例: `FolderNavMode::SmartFolder { state, fullscreen }` (`src/app.rs` 約 4491) は入力時点の snapshot を mode に持たせ、
  worker が UI state を読まずに行き先を決める。行き先が決まった後の事前走査・`apply_folder_nav_result`・採用は DFS と共通。

## 2. 操作

### §1.1040 の末尾指定と操作スクリプト

`FsListOrderPrev/Next` は既存のキー・`FsCommon` / Press を保ち、画像の手動操作スクリプトにも
`C, IMAGE` として公開する。新しい `FsListOrderPrevLast` は `FsImage` / Press / 既定なし /
`SinglePerFrame` で、同じ一覧順の受付・停止条件・凍結順・検索の帰路を使い、位置だけ Last とする。
`FsSiblingPrevLast` (同じキー契約) もタグ結果の既存委譲を通る場合だけ一覧順へ Last を渡す。
兄弟末尾のそれ以外の対象は物理兄弟。Collection / Smart / ★固定 snapshot の Last 対応は加えず、
未対応の場所では要求を始めず通知する。native / 動画・音声 / 直接 ring / page_overview は拡張しない。
マウスボタン・ジェスチャー・リング・パッド等は、画像の手動スクリプトスロットから使う。

Last は移動先の本を開いて End を押したときと同じ境界計算を使う。横長分割は末尾画像の前半で、
後半を保持する専用処理は作らない。保存位置は取得されても Last の着地には使わず、
hydration の読取受付と保存済み見開き調整の復元は維持する。
branch-only ZIP は直下画像を持つ最後の巻を選び、その巻の許可済みページの末尾に着く。
その巻が全非表示なら通知して終え、前の巻まで許可を探し直すことや別本・先頭への fallback は行わない。
スクリプトは新旧の4操作ともイベント不可、B/C 合計1回・並びの最後・既存移動との競合拒否を保つ。
通常の一覧順移動は引き続き以下の仕様どおり。設計の正本は
[操作スクリプト計画 §22](operation-script-plan.md)。

- `KeyAction::FsListOrderPrev` / `FsListOrderNext` を追加する。説明「一覧の表示順で前の本を開く / 次の本を開く」。
- 文脈は `KeyContext::FsCommon` (フルスクリーン) だけ。一覧 (Grid) 側の同等操作は足さない。
- **既定キー: Ctrl+Shift+↑ / Ctrl+Shift+↓**。既定の割り当てとの衝突なし (レビューで確認。修飾キーは完全一致なので
  Ctrl+↑↓・Shift+↑↓ の音量操作とも区別される: `src/keymap.rs` 約 1190・1238)。
- `press_multiplicity` は Ctrl+↑↓ と同じ `EachPhysicalPress`。新しいゲームパッド割り当ては足さない。
- 本操作によって既存の Ctrl+↑↓・Ctrl+PageUp/Down の挙動は変えない。後続の §1.763（2026-11-17 決定）では、
  コレクション・スマートフォルダから開いた本の兄弟移動だけを既存 Ctrl+↑↓ の由来順へ揃える。
  ZIP 内 DFS は兄弟移動では飛ばす。本設計の凍結した `ListOrderSnapshot` は使わず、対象範囲も変更しない。

## 3. 状態: 最後に対象の一覧から本を開く操作を受け付けた時点の、凍結した列

2026-11-11 §1.682: Everything 結果も対象に拡張する。詳細な採用契約は [検索結果ナビゲーション設計](search-result-navigation-682-688-plan.md) §2.2 を正本とする。

2026-11-18 §1.802: タグビューの結果も `Tag { run }` scope として対象に拡張する。以下の追記は初版の範囲を拡張するもので、
詳細な受付・着地・帰路の契約は [タグビューの結果順ナビゲーション設計](tag-view-result-order-navigation-802-plan.md) §3〜§5 を正本とする。

### 3.1 型と持ち主

```rust
struct ListOrderSnapshot {
    owner: ViewerContextId,               // 取得した時点の main context
    scope: ListOrderScope,               // Folder / Everything { run: accepted run } / Tag { run }
    entries: Arc<[ListOrderEntry]>,       // 一覧の表示順。凍結。path は重複しない
}
struct ListOrderEntry { path: PathBuf, kind: ListOrderEntryKind } // Folder / Zip / Pdf / ConvertibleArchive
enum ListOrderScope { Folder, Everything { run: u64 }, Tag { run: u64 } }
// Everything は accepted SubmittedEverything.run、Tag は結果一覧を出す実行ごとの TagViewState.run
```

- `Option<ListOrderSnapshot>` を **`ViewerContextBundle` の 1 field** にする。context が持つ状態なので、park / mount の
  bundle swap で context と一緒に動く。field の初期化・bundle swap・fork 時の `keep_in_main` の分類は明示する
  (fork の子は空。`src/app/viewer_context_registry.rs` 約 3199・3888 の既存の分類に並べる)。registry の table の遷移規則は変えない。
- **今の本の位置 (index) は持たない**。使うたびに、表示中の本のパスが `entries` のどこにあるかを求める (§3.4)。

### 3.2 取得するもの

- `current_grid_order()` (`src/app.rs` 約 72808。詳細表示なら `details_order`、それ以外は `visible_indices`) の順で、
  `GridItem::Folder` / `ZipFile` / `PdfFile` (EPUB を含む) / `ConvertibleArchive` の行だけを写す。画像・動画などの行は入れない。
  絞り込み (スマートフィルタ・ファセット・Ctrl+F・評価フィルタ) と並べ替えは `current_grid_order()` が既に反映している。
- 取った後の一覧の変更は反映しない (凍結)。

### 3.3 取得する時点 (置き換えるだけ)

- **main の通常フォルダ一覧、採用済み Everything 結果一覧、またはタグビューの結果一覧から、本の行を開く操作を受け付けた時点**で、その context の列を新しい列に置き換える。
  capture は要求の採用・取消・失敗を待たない。列は scope ごとに増やさず 1 つを置き換える。
- 取得は 1 つの helper `capture_main_folder_list_order(idx)` に集め、本の行を開く要求を作る 3 か所から、**load を始める前に**呼ぶ:
  - 通常フォルダ・ZIP / PDF (`grid_physical_navigation` `src/app/collection_grid.rs` 約 1355 を呼ぶ入口)
  - 変換対象の書庫 (`MainGridArchive`。`grid_physical_navigation` を通らない: `src/app.rs` 約 57428、`src/ui_main.rs` 約 16782、
    `src/app.rs` 約 59301)
- Enter・ダブルクリック・明示の「ページ表示で開く / ページ一覧で開く」・既存のゲームパッドの決定は、上の入口を通るので同じ規則になる。
  実装時に入口を列挙して確かめる。
- helper は次の条件をすべて満たすときだけ取る。満たさなければ何もしない (既存の列も消さない):
  main context である / ★固定が無効 (`is_snapshot_active()` が偽) / 通常フォルダ (`Folder` scope)、または
  採用済み Everything が `Root` で `items_are_global_search_view` を満たす検索結果そのもの (`Everything { run }` scope)、または
  タグビューが有効で `items_are_tag_view` かつ `tag_view.nav_stack` が空の結果一覧そのもの (`Tag { run }` scope) /
  要求の source が `Collection` / `Rating` owner でない / スマートフォルダの入口 (`begin_smart_grid_container_navigation`) に入らない。
  Everything の `PhysicalChild` の物理一覧や dataset 外の物理一覧、タグ結果から入ったフォルダ内からは取らない。Metadata・favsearch、
  評価一覧・スマートフォルダ・閲覧履歴・コレクション・ブックマーク・サブフォルダ展開・ドライブ一覧からも取らない。
- 下位の汎用 load 関数では取らない (DFS・起動時 open・アドレスバー入力が混ざるため)。
- 開く操作が取消・失敗しても、列は「いま見ている一覧」の写しなので害は無い。元の列へ戻す処理は作らない。次に本を開けば、また置き換わる。

### 3.4 使える条件と今の位置 (毎回求める)

述語 `list_order_position() -> Option<(Arc<ListOrderSnapshot>, usize)>` を 1 つだけ作り、操作の受付で毎回呼ぶ。次をすべて満たすとき位置を返す:

1. 列がある
2. `snapshot.owner` が registry の現在の main id と一致し、mount 中の context がその main である
   (promote で main id は新しく発行され、旧 id が main に戻ることは無いので、旧 main に残った列は二度と使えない)
3. 表示先が `ViewerPresentation::MainWindow` か `Fullscreen` (通常の専用フルスクリーン。App の初期値) で、
   `DetachedWindow` でも独立 owner でもない
4. ★固定が無効で `snapshot.scope == current_list_order_scope()`。`Folder` は通常フォルダ、
   `Everything { run }` は採用済み `SubmittedEverything.run` と一致する検索 session、`Tag { run }` は有効なタグビューの
   `TagViewState.run` と一致する実行だけで使える
5. scope に応じて現在位置を求められる。`Folder` は表示中の本 (`effective_folder()`) のパスから従来の 2 段で求める:
   1. `entries` のどれかの `path` と完全に一致すれば、その位置 (比較は `folder_tree::path_eq`)。
   2. 一致しなければ、**`Folder` の行だけ**を対象に、表示中のパスをその行の配下に含む行の位置 (パス成分の境界を守る既存の
      `path_in_subtree_ci` `src/app/metadata_ops.rs` 約 243 と同じ比較)。Folder 行から中の書庫へ着地した場合
      (行 `P/F` の中身が音声と `book.zip` だけ → 停止条件は音声で真、再オープンは `P/F/book.zip` を開く: `src/folder_tree.rs` 約 587、
      `src/app.rs` 約 60168・60203) に、行 `P/F` の位置になる。
   - 比較する値は `effective_folder()` でよい (レビュー確認: EPUB のキャッシュ変換は lease が元の論理パスを持ち、
     変換書庫は `archive_source_override` が元のパスを返す。`src/pdf_loader.rs` 約 376、`src/app.rs` 約 23733・36874)。
   - EPUB の「PDF として保存」の後は、保存先の PDF を開く別のパスへの移動として扱う (`src/ui_dialogs/epub_convert.rs` 約 664、
     `src/app.rs` 約 39585)。保存先が列に無ければ位置は求まらず、通知になる。元の EPUB への別名や位置の保持は足さない。

Everything では `PhysicalChild.logical_source` と完全一致する行だけを使い、祖先の行から推定しない。
その前に `effective_folder()` がその行と同じ physical key、または Folder 行の配下 (成分境界) であることを確かめる。
照合は dataset membership と同じ `physical_path_spelling` の key (I/O なし)。Root・一致なし・範囲外なら位置は無い。

Tag では `tag_view.nav_stack.first()` (結果から開いた根の行) と `path_eq` で一致する行だけを使う。
`effective_folder()` がその行と同じか、Folder 行の配下 (成分境界) であることも確認する。結果一覧そのものと
結果の画像を直接全画面で見ているときは根の行が無く、位置は無い。親子の Folder 行が両方結果にあっても、祖先から推定しない。
降下の上限を超えたときも根の行を残し、2 番目を間引く。結果一覧への BS 復帰は再検索なので run が進み、旧列は使えない。
次に結果から本を開くと新しい列へ置き換わる。種類・ファセット・タグ付与時刻順を含む並べ替えは取得時の表示順に従う。

満たさないときは「一覧から開いた本で使えます」と短く知らせて何もしない。DFS へ黙って切り替えない。

- `Folder` scope の 5 の帰結: 一覧から開いた本・この操作で移った本はもちろん、DFS・履歴・評価一覧から開いた物理の本などで**同じ列に含まれる本**へ
  来たときも使える (評価一覧から開いた物理の本も surface は `Folder` になる: `src/app.rs` 約 36810)。
  このとき使うのは、**最後に通常フォルダ一覧から本を開く操作を受け付けた時点の順**で、いま見ている評価一覧などの順ではない。
  そこに含まれる本なら前後が決まる。列に無い場所へ移ると自然に使えなくなり、
  破棄の処理は要らない。★固定に入ると 4 で使えなくなり、解除すると戻る。
- 列の位置は index として持たず、列自体も着地では更新しない。Everything では一覧順の要求だけが
  `EverythingChildAdmission::ListOrderRow { dataset_run, row }` を既存 search origin に載せる。
  current origin・accepted run・採用 path と row の physical key・dataset membership が一致する成功採用でだけ、
  `logical_source` / `return_anchor` を移動先 row に置き換え、route は保つ。一覧順以外の `Descend` は従来どおり。
  Folder 行から中の書庫へ着く場合は、まず Folder 行の採用で基準を替え、その後の書庫 open は `Descend` とする。
  親 Folder 行の配下で既に読んでいる本が次の結果行にもある場合、行の基準だけが進んで物理の本が変わらないことがある。
  ListOrder の宛先と現在の本の physical key が両方存在して一致するときは「一覧の移動先は現在表示中の本です」と Info で伝え、
  通常の行採用を継続する。端の Edge 表示設定は変更しない。

- Tag の一覧順移動では、成功採用時だけ `tag_view.nav_stack` を `[移動先の行]` に置き換え、アドレス欄も更新する。
  取消・失敗では変えない。Folder 行から中の書庫へ進む場合は、その後の通常降下を積む。
  結果一覧へ BS で戻ると、名前が同じ行があっても抜けてきた行を完全なパスで選ぶ。
  行へ直接着地した場合は一覧で BS 1 回、中の書庫へ着いた場合は Folder 行を経由して結果一覧へ戻る。

## 4. 移動

### 4.1 行き先の決め方: 新しい `FolderNavMode`

- `FolderNavMode::ListOrder { snapshot: Arc<ListOrderSnapshot>, from_index: usize }` を足す (フルスクリーン専用)。
  `from_index` は押した時点の §3.4 の位置。`start_folder_nav` → `spawn_folder_nav` の既存経路に乗せ、
  worker の中で行き先の決め方だけを分岐する (SmartFolder と同じ形)。
- worker: `from_index` から前 / 次へ 1 行ずつ見て、**Ctrl+↑↓ (フルスクリーン) が候補に使う停止条件**
  (`folder_should_stop_with_memo`、同じ `FolderTreeOptions` と `archive_policy`) を満たす最初の行を行き先にする。cancel token を各行で確かめる。
  列は有限なので必ず終わる。
- 停止条件が実際に判定する内容 (`src/folder_tree.rs` 約 310・532・567。仕様とテストはこれに合わせる):
  - 通常フォルダ: 直下に表示対象の画像・動画・音声ファイルがあれば真。**ZIP / PDF だけを含むフォルダは偽** (飛ばす)。
  - ZIP: 表示できる画像の entry があれば真。PDF / EPUB: 中身を読まずに真。変換対象の書庫: `archive_policy` と準備の解決による。
  - 読めることの完全な保証ではない。停止条件を通った後の open の失敗は、既存のログ + 通知で扱う (まれな失敗は割り切る)。
  - 音声だけのフォルダは真になるが、着地時の再オープン対象に音声は無い (`src/app.rs` 約 60168)。これは Ctrl+↑↓ と同じ既存の挙動で、
    ここでは変えない。
- 行き先が決まった後の事前走査は DFS と同じコード (`spawn_folder_nav` の `scanned` 部分) を通す。UI スレッドに同期走査を戻さない。
- 第 1 版の「開けない行で止まる・自動で飛ばさない」は撤回した。空のフォルダが列の途中にあると先へ進めなくなるため。
  飛ばす基準は Ctrl+↑↓ と同じで、新しい基準は作らない。

### 4.2 受付の gate と連打

- 入力は `FsCtrlNavPrev/Next` と同じ gate (modal・入力欄・`viewer_mutation_modal_active`) を通す。
- **移動の準備中は、新しい操作を受け付けない**。既存の Ctrl+↑↓ は開始時に `FolderItems` の sequence を作り、入力 handler は
  `start_folder_nav` の mode 比較より先に、この sequence / 表示待ち lock で新しい行き先を拒否する
  (`src/ui_fullscreen.rs` 約 13336・42091、`src/app.rs` 約 12375)。新しい操作もこの既存の gate に従う。
  拒否する期間は `folder_nav_pending` だけでなく、後続の準備・hydration・表示確定待ちまでを含む (既存の gate の範囲のまま)。
- **新しい操作の handler は、sequence / 表示待ち lock 中なら明示的に return する**。既存の Ctrl+↑↓ の lock 分岐は、拒否だけでなく
  進行中の mode を取って継続を受け付ける処理 (`inflight_fullscreen_folder_nav_mode`、`src/ui_fullscreen.rs` 約 42102) を含むので、
  新しい操作はこの継続受付に入らない。`inflight_fullscreen_folder_nav_mode` は `ListOrder` を継続対象として返さない。
- `folder_nav_mode_same_kind` を偽にするだけでは拒否にならない (偽なら `start_folder_nav` は旧 worker を cancel して新しく始める:
  `src/app.rs` 約 57696)。拒否は上の handler の return で行う。共通入口に到達した場合も、進行中の `ListOrder` を cancel・再開始しないことを検証する。
- この操作の準備中に Ctrl+↑↓ を押した場合、Ctrl+↑↓ の準備中にこの操作を押した場合も、既存の gate で拒否される。cancel して乗り換える処理は作らない。
- 累積 (`MAX_PENDING_NAV`) には乗せない。新しい状態 field は足さない。
- 表示待ちの受付方針は worker の寿命から独立させる。受理済みの既存 sequence の purpose に
  `ListOrderNavigation` を保持し、動画・音声への着地で `FolderNavigation` に移るときも
  typed な origin に引き継ぐ。Ctrl・兄弟移動・共通入口は、準備・表示待ちの間は拒否する。
  sequence の終端失敗 (RenditionFailed) とパスワード待ちの受付方針は既存の phase / modal に従い、
  表示用の旧画像が残っていることだけで新しい要求を拒否しない。
  再 capture も準備・表示待ちが継続中の場合だけ一覧順の受付方針を引き継ぎ、終端失敗から
  スライドショー等の新しい移動を開始するときに拒否状態を復活させない。
  通常の Fullscreen 由来の表示待ち中の継続受付は維持する (2026-10-27 独立コードレビュー P2 対応)。

### 4.3 着地

- 採用・再オープン・ZIP / PDF の列挙待ち・hydration 後の再オープン・開始ページ (`book_nav_resume`) は、
  **同じ行き先へ Ctrl+↑↓ (`FolderNavMode::Fullscreen`) で着いたときと同じ**にする。`apply_folder_nav_result` の
  `Fullscreen` の後処理と、ZIP / PDF が `PhysicalHistoryTransition` を経て後から採用される経路を共有し、新しい開き方を作らない。
  `ListOrder` が `Fullscreen` と同じに扱われる必要のある分岐 (`StartupListIntent::folder_navigation`・`history_trigger`・`perf_tag` など) は、
  実装時に `FolderNavMode` の match を全部たどって揃える。ただし `inflight_fullscreen_folder_nav_mode` の継続許可は除く (§4.2)。
- 着いた本の位置は §3.4 で求め直すので、着地後に列へ書き込む処理は無い。
  Everything の一覧順移動だけは、列ではなく検索側の帰路基準を §3.4 の成功採用契約で更新する。
- 端 (先頭の前・末尾の次、または残りの行がすべて停止条件を満たさない): 既存の `FsBoundaryHint::Edge` の形で
  「一覧の先頭です / 一覧の末尾です」と知らせて止まる。ループしない。
- フルスクリーンは保つ。閉じる・戻る (Esc / BS) は**既存の規則と設定のまま** (Backspace はページ一覧へ、Esc は条件により親一覧へ)。
  親へ戻ったときの選択は、既存の `effective_folder()` の名前による選択要求に任せる。
  Everything では移動後の基準で Results・親・§1.664 の通常 close を処理し、結果への復帰で移動先行を選択する。
  Folder 行から中の書庫へ着いた場合の通常 close は、結果から同じ Folder 行を開いた場合と同じ条件のまま。
- 採用前の失敗 (worker の cancel・走査失敗) は既存の準備経路で止まる。採用後のまれな失敗は既存のログ + 通知で割り切り、
  専用の巻き戻しは作らない。

### 4.4 移動時の位置復元の共通化 (§1.1053、2026-12-12)

状態: **実装済み・v6.2 に入れる (利用者決定 2026-12-13)**。ブランチ `feat/book-nav-resume-1053` で master に合わせた (下記 r4)。
実機の確認は未実施。既定の「移動 = 先頭から」は変えず、「続きから」を選んだ人にだけ効く。
r1〜r3 の記録は比較用ブランチ `agycmp/1053-b` での作業 (担当は cargo を実行せず、テストは統括の runner)。

不変条件は「同じ本・同じ `BookOpenPosition` なら、列挙済みか列挙待ちかで着地を変えない」。
修正前は `reopen_fullscreen_after_folder_nav_load_for_mode` が列挙待ちの場合だけ要求を保持し、
列挙済みでは `find_fullscreen_nav_target_filtered_at` の先頭候補をそのまま開いていた
(`src/app.rs:67709`、修正前)。Saved の指定は到達していたが、保存位置の解決を通らなかった。

修正後は候補探索で ZIP/PDF のページへ着いた場合も既存 `DeferredFsReopen` を作り、
`open_deferred_fullscreen_after_enumerate` (`src/app.rs:46339`) へ渡す。
この関数だけが保存位置の捕捉、構成の待ち、実際のページ選択、表示許可、履歴を伴う open を担う。
保存位置は既存 `capture_deferred_book_resume` (`src/app.rs:69910`) をそのまま使う。
ZIP/PDF の Saved 要求は、hydration 中なら既存の `MainListAfterHydration::Dfs` に渡し、
FIFO fence の結果を採用してから捕捉する。新しい同期 I/O・worker・blocking wait は追加しない。
この完了境界への接続は r2 の修正。r1 (`fafa76422`) は Smart の列挙済み ZIP でこの境界を抜け、
未採用の fence の代わりに同期 DB 読取を行い、古い位置 / 保存なしを固定し得た (下記の独立レビュー指摘)。

入口の監査 (行番号は今回の実装時点。いずれも main の既存受付):

| 入口 | 受付 / 再表示の箇所 | 読み込みとの関係・今回の対応 |
| --- | --- | --- |
| 通常の兄弟移動、Ctrl+PageUp/Down | `src/ui_fullscreen.rs:48806` → `src/app.rs:68444` | 列挙済みはその場、未列挙は後で。共通着地へ修正 |
| Ctrl+↑↓ (物理 DFS、タグ結果では一覧順へ委譲) | `src/ui_fullscreen.rs:48614` → `src/app.rs:68444` | 同上。共通着地へ修正 |
| FsListOrderPrev/Next (通常・Everything・タグ結果) | `src/ui_fullscreen.rs:48462` → `src/app.rs:68444` | 同上。共通着地へ修正 |
| 画像の操作スクリプトの兄弟 / 一覧順 | `src/ui_fullscreen.rs:38407`、`:38413` → 上記受付 | 同じ位置付き要求。その場 / 後での両方を修正 |
| ↓・ホイール・クリック等で本の末尾を越える | `src/ui_fullscreen.rs:48581` → Ctrl+↓ | 同じ経路を修正。先頭を越える逆送りは移動せず境界通知のまま |
| お気に入り検索内・検索の前後 | `src/app.rs:68459`、`:68517` → `:67640` | その場 / staged 採用・hydration 後の再表示とも修正 |
| Collection の本移動、スライドショーの外側移動 | `src/app/collection_navigation.rs:356`、`:4516`、`:4833`、`src/app.rs:68444` | その場の共通再表示を修正。列挙待ちの既存要求 (`collection_navigation.rs:338`、`:4681`、`:4816`) は維持 |
| Smart の列挙済み本移動 | `src/app/smart_folder.rs:5379` → `src/app.rs:67677` | hydration 開始直後の再表示。r2 で Saved も既存 hydration 継続へ渡す |
| 書庫変換・確認後の再表示 | `src/app/snapshot_ops.rs:2985`、`:3010` → `src/app.rs:67640` | 位置を保持する既存要求から、その場 / 後での両方を修正 |
| ZIP 内部の本 DFS | `src/app.rs:45306`、`:45352` | 既存の索引完了後の `CurrentArchiveBook` 要求が Saved を運ぶ。変更なし |
| FsSiblingPrevLast / FsListOrderPrevLast | `src/ui_fullscreen.rs:38419`、`:38425` | その場 / 後でとも既存の Last 要求。優先順位は変更なし |

優先順位は既存 resolver のまま: Required / Preferred の明示 target、Last の末尾、Saved の有効な保存ページ、
最後に先頭の表示可能ページ。構成で隠れた保存ページの拒否通知と先頭、見開き・分割・表紙の規則も既存処理に任せる。
章へ新しく降りた場合は `entering_archive_book()` により Last は維持し、First / Saved は First にする。
scope 非対応の章 (`FirstPage`) でも、共通処理へ渡す前に同じ切り替えを行い、外側の保存位置を再解決しない (§1.1047)。
内部 DFS 自体の内部本への resume と、一覧から明示的に開く `book_open_resume` は変更しない。
通常の画像フォルダのその場での表示、detached 固有の受付・述語・複数ウィンドウの所有経路、永続形式は変更しない。

簡素化として既存の要求と解決の時点を共用した。入口ごとの DB 読み出しは重複と取りこぼしを生み、
いったん先頭を開いてから保存ページへ飛ぶ案は表示・履歴に仮の着地を作るため採らない。
別の pending / bool / Option、復元 worker、専用モーダル化も不要なので追加しない。
まれな失敗は割り切り (既存のログ + 通知)。回復経路や再試行を増やさない。

追加したテスト (すべて未実行):

- `book_1053_ready_and_pending_zip_pdf_share_first_saved_and_last_landing`: ZIP・cold/warm PDF × 列挙済み/待ちで Saved / First / 保存なし / Last 優先を比較。実 open と履歴が最終ページの 1 回だけであることも確認する。
- `book_1053_ctrl_sibling_list_order_and_script_restore_saved_page`: 4 入口から実 worker・採用・hydration を経て保存ページへ着く。
- `book_1053_boundary_wheel_restores_saved_rar_page`: §1.1023 の実 RAR fixture と headless の実ホイール入力で、末尾を越えた先の本の保存ページへ着く。
- `book_1053_ready_saved_landing_respects_hidden_pages_and_spread`: 採用済み構成の PDF で保存 identity・非表示時の先頭・左右の見開きを検査する。
- `book_1053_smart_zip_saved_landing_waits_for_hydration_resume_fence`: r2。実 Smart root → source child → Ctrl+↓ → worker → ZIP 採用を通し、保存 worker を停止して新しい位置を未完了にする。古い位置 / 保存なしの両方で、hydration の要求保持と新しい保存位置への 1 回の open を検査する。

修正前のコードの読みでは、1 本目の列挙済み Saved は期待 1 に対して 0、2 本目の各入口と 3 本目は期待 2 に対して 0、
4 本目の非表示でない Saved は期待 2 に対して 0 となり落ちる。先頭指定・保存なし・末尾・非表示の例は維持を確かめる対照。
修正前実行や変異試験の成功証拠ではない。統括 runner への nextest filter:

```text
test(/book_1053/)
```

既存の関連回帰を含める場合:

```text
test(/book_1053/) or test(/book_1040/) or test(/script_1040/) or test(/list_order_virtual/) or test(/boundary_advance_1023/) or test(/archive_inner_book_s2/)
```

マニュアル `settings.html#playback-resume` と `fullscreen.html` は移動時に続きからを選べる既存仕様を説明しており、
今回の修正で偽になる説明はない。r4 で `settings.html#playback-resume` に、「移動」の設定が Ctrl+↑↓ 以外の入口
(兄弟・一覧の表示順・末尾から次の本へ進む) にも効くことを 1 文足した。§1.1047 item 3 の独立窓の巻飛ばしは今回も対象外。

#### r2: 独立レビュー P2 の確認と修正 (2026-12-12)

統括がコミットした r1 `fafa76422` の独立 read-only レビューは REVISE。
指摘は真: `smart_folder.rs:4169` の採用処理は hydration を開始し、`:5379` はその直後に
再表示を呼ぶ。r1 の `app.rs:67674` は Last だけを hydration 継続へ渡し、Saved は
`:67797` → `:46343` の捕捉に進む。`book_resume_position_for_key` の fence 未採用時の
LegacyPath 分岐 (`r1 app.rs:69841`) は同期 DB を読むため、保存 worker に残る新しい記録を追い越す。
そこで得た古い値 / None は Captured に固定され、後から来た正しい fence を使えない。
r1 の「新しい同期 I/O を足さない」という記述はこの経路では成立していなかったため訂正した。

修正は `app.rs:67677` の既存 hydration 配送の対象を、Last に加え ZIP/PDF の Saved に広げること。
採用済みの `ProjectionRecipe::Book(Archive / Document)` で範囲を決め、普通の画像フォルダの
即時経路は広げない。保存値の読取方法・新しい待機状態・retry は足さず、既存の
`finish_main_list_after_hydration` (`app.rs:49932`) から同じ移動の再表示へ戻す。
fence の採用 (`spread_shift_owner.rs:713`) より後に Saved を捕捉する。

追加回帰は保存完了を待ってから移動する r1 の fixture と区別する。最初の古い値だけを確定し、
既存 `BookResumeWriter::pause_for_test` で worker を止め、新位置 2 を記録してから実 Smart 移動を開始する。
ZIP の列挙済み・hydration 未完了・fence 未採用の時点で、同じ hydration が Dfs を保持していることと
未 open を検査する。worker 解放後には位置 2 のみを開く。
`fafa76422` のコードの読みでは、Dfs 保持の assert が失敗し、後段の着地も 2 ではなく古い 0 となる。
修正前実行・変異試験はしていない。追加回帰だけの nextest filter は
`test(/book_1053_smart_zip_saved_landing_waits_for_hydration_resume_fence/)`、全 §1.1053 は上記と同じ。
実装済み・統括のテストと独立レビュー待ち。cargo の build / check / test / nextest は未実行 (fmt のみ)、
製品起動・担当による commit も未実施。まれな失敗は既定の割り切りのまま。

#### r3: 回帰テストの型と fence 有効期間の修正 (2026-12-12)

統括の r2 commit `f74c3b90b` への独立再レビューは REVISE (P1・P2)。
前回の製品側 P2 は解消と判定された。今回の指摘は両方とも真で、製品コードは変更しない。

- P1: `BookResumeWriter::record` の第 3 引数は `Option<ReadingMeterValue>`
  (`book_resume_db.rs:934`)。identity は `record_identity` の第 4 引数 (`:938`) へ渡す。
  回帰テストの新位置の記録を `record_identity(&book, 2, None, identity)` に修正した。
- P2: hydration は継続を実行した後、`sidecar_restore.rs:3381` で
  `finish_fenced_book_resume()` を呼び、fence を Unprepared に戻す
  (`spread_shift_owner.rs:126`)。完了後に Some(2) を期待したテストは有効期間外の検査だった。
  完了前の fence 未採用・hydration の要求保持の検査は残し、完了後の fence 検査を削除した。
  完了後は着地 2 と open が `[2]` の 1 回だけであることを確認する。

変更したテストは `book_1053_smart_zip_saved_landing_waits_for_hydration_resume_fence`。
filter は r2 と同じ。実装済み・統括のテストと独立レビュー待ち。
cargo の build / check / test / nextest は未実行 (fmt のみ)、製品起動・担当による commit も未実施。

#### r4: master への取り込み (2026-12-13)

利用者の決定で v6.2 に入れる。同じ課題の 2 つの実装 (どちらも Sol の ACCEPT 済み) のうち、製品コードの差分が小さい
`agycmp/1053-b` を選んだ。基点 266eea04f の後の master 111d9d7dc (v6.1.0 と §1.1062 など 66 コミット) へ、
`feat/book-nav-resume-1053` で取り込んだ (a8b40e883)。文字上の衝突は無い。§1.1062 は同じ移動の別の場所
(detached の着地の分類、コレクションの外側移動の hydration を全画面の待ちに数える扱い) を変えたが、
`reopen_fullscreen_after_folder_nav_load_for_mode` の変更とは文字上は重ならない。コレクションの外側移動の hydration は
`MainListAfterHydration::CollectionNavigation` が持つので、今回 Saved にも広げた `Dfs` の配送 (`defer_main_list_action` は
持ち主を上書きする) とぶつからないかを、統合後の独立レビューの重点にした (結果は下記)。

文書: もう一方の実装のレビューで出た P3 (設計文書の説明が古い) を当てはめ、
[フルスクリーン移動の一貫性](fullscreen-navigation-consistency.md) の Ctrl+↑↓ とスマートフォルダの行を、
本は「移動」の値に従う形に直した。環境設定「履歴と復元」の説明 (`preferences/pages.rs` の `page_playback_resume`) は、
移動の例に Ctrl+↑↓ と ↓↑・ホイールを挙げ、既定を「ZIP/PDF は移動 = 先頭から」としており、直した挙動と合うので変えない。

残り (今回の対象外): Ctrl+G の検索結果の中の Ctrl+↑↓ (`global_search_ctrl_nav_fullscreen`) は、見つけた最初の
画像を `open_fullscreen_from_fs_navigation` で直接開き、共通の着地を通らない。「続きから」でも先頭に着く。
v6.0.0 からの挙動で、扱いは統括の判断待ち。

テスト: 設計担当が共有 runner で、取り込み後の a8b40e883 に対し本体 lib の関連 nextest 316 件を流し、全件成功
(filter は `book_1053|list_order_virtual_|book_1040_|boundary_advance_1023|manual_nav_wrap|section1675_inner_resume_|book_resume_meter|source_kind_open_418|collection_archive_dialog_1046|book_1047|1047_`)。
lib 全件・実機の確認は未実施。

独立レビュー (GPT-6.1 Sol / xhigh / read-only、新しい会話、`master...HEAD`): REVISE、P1・P2 なし。P3 は文書の 2 か所
(`fullscreen-navigation-consistency.md` の Ctrl+↑↓ の注意書きと `keymap-spec.md` の Ctrl+PageUp/PageDown の行が先頭固定のままだった) で、直した。
重点の判定: (1) hydration の持ち主の上書きは起きない。`CollectionNavigation` は `sidecar_restore.rs` で状態を `take()` した後に
`owner.finish()` を呼ぶので、その再表示は消費中の持ち主を `Dfs` で上書きしない。`DirectMedia` / `RequiredFullscreen` は専用の
完了経路を通る。(2) §1.1062・§1.1047 と意味の上でぶつかる所は無い。(3) Ctrl+G の結果の中の移動は ZIP にも着くので
本へ移る経路ではあるが、一覧は検索ヒットの部分集合で、保存ページがヒットの外にある場合の扱いを別に決める必要があり、
対象外として切り離すのは妥当。(4) 文書の説明は P3 を除きコードと合う。

## 5. 状態遷移

列を書き換えるのは §3.3 の取得だけで、出来事ごとの保持・破棄の分岐は無い。使えるかどうかは §3.4 が毎回決める。

| 出来事 | 列 | 操作が使えるか (§3.4) |
| --- | --- | --- |
| main の通常フォルダ一覧 / Everything Root の結果一覧から本を開く操作を受け付けた | scope を付けた新しい列に置き換え | 同じ scope の本が表示されれば使える |
| Everything PhysicalChild / dataset 外の物理一覧から本を開いた | 変えない | logical_source と現在の場所の照合で決まる |
| Everything 結果へ戻り、並べ替え・絞り込みを変えた | 凍結したまま | 次に結果から本を開くまでは元の順 |
| 再検索・source 切替・取消・失敗 | accepted が変わるまでは変えない | 新しい結果の採用で run が変わると旧列は使えない |
| 検索を閉じた / 別 scope へ移った | 変えない | scope 不一致で使えない |
| その open が取消・失敗した | 置き換えたまま (いま見ている一覧の写し) | 一覧に居るので操作の文脈 (FsCommon) に無い |
| この操作で移動した (ZIP / PDF の後からの採用・hydration を含む) | 変えない | Folder は §3.4 の 5、Everything は成功採用で置き換えた logical_source の行。結果へ戻ると移動先行を選択する |
| EPUB を「PDF として保存」して保存先を開いた | 変えない | 保存先が列に無ければ通知 |
| DFS・兄弟移動・履歴・ブックマーク・評価一覧等から開いた物理の本 | 変えない | Folder は列に含まれれば使える。検索を残す入口の Everything の帰路基準は替えず、現在の場所が旧行の範囲外なら通知 |
| 検索中に場所ジャンプ・アドレス欄・利用者のフォルダペイン・全お気に入り入口・保存済みの本/コレクションを明示して開いた (§1.688 追補 §9〜§12) | 変えない | 成功採用で検索が終了し、旧 Everything scope の列は使えない。失敗・取消・stale は結果と選択を保持する。移動先の通常フォルダ一覧から本を開けば Folder scope の列へ置き換わる |
| 親一覧へ戻った・他の surface へ移った | 変えない | 一覧に居る間は文脈に無い。次に本を開けば置き換わる |
| ★固定を有効にした / 解除した | 変えない | 有効の間は 4 で使えない。解除で戻る |
| F12 で同じ context を別窓へ出す / 戻す (linked) | 変えない | 別窓の間は 3 で使えない |
| context の park / mount | bundle と一緒に動く | mount 中の main なら使える |
| fork | 子は空 (`keep_in_main` で明示) | 子では使えない |
| promote | 新しい main は空。旧 main の payload に残った列は 2 で使えない | — |

## 6. 範囲外 (v1) と理由

- **一覧側 (Grid) の新しい同等 Action**: 一覧に居るときは見えている順に選んで開けばよい。
  §1.802 では例外として、タグ結果から開いた本の中の一覧で、既存の Ctrl+↑↓・Ctrl+PageUp/Down を
  `ListOrder` の一覧着地 (`fullscreen: false`) へ向ける。両方とも同じ結果順で、結果一覧そのものでは何もしない。
  `FsListOrderPrev/Next` は全画面専用のまま (`fullscreen: true`) で、既定キー・受付・全画面を保つ動きは変えない。
- **detached・複数ウィンドウ・F12 linked の別窓での使用**: §3.4 で通知だけにする。列を別 context に渡す設計は、
  F12 往復・promote・park の組み合わせが増えるので v1 では作らない。
- **評価一覧・スマートフォルダ・コレクション・Metadata / favsearch・閲覧履歴・サブフォルダ展開からの取得**: それぞれ既存の表示順ナビゲーションや検索の範囲がある。Everything 結果は §1.682、タグ結果は §1.802 で対象に加えた。
  タグビューの本では全画面の Ctrl+↑↓・Ctrl+PageUp/Down も同じ結果順へ向ける。結果の画像を直接全画面で見る場合や
  位置が求まらない場合は案内だけにし、物理の DFS / 兄弟順には切り替えない。スライドショーと別窓の移動は拡張しない。
- **新しいゲームパッド・リング操作**: キーボード操作の要望のため。

## 7. 検討した単純化 (CLAUDE.md「設計の簡素化」)

- **凍結した列**: 一覧の変更に追従させると、絞り込み変更・削除・並べ替え・再読込と移動中の組み合わせをすべて扱う必要がある。採用。
- **既定の Ctrl+↑↓ を置き換える案**: サブフォルダへ降りられなくなる (今の使い方ができなくなる) ので不採用 (利用者決定)。
- **今の位置を持たず、表示中の本から毎回求める** (第 3 版): 第 2 版は位置 (index) を状態に持ったため、開く要求・移動要求の由来を
  採用の時点まで運び、出来事ごとに保持・交換・破棄を決める配管が要った (Direct・warm / cold PDF・変換書庫・ZIP の後からの採用・
  ★固定・内側の書庫ごと)。位置を「データ (列と表示中の本) から導く」形にすると、列を書き換える時点は取得の 1 か所だけになり、
  取消・置換・後からの採用の組み合わせを扱う必要が無くなる。採用。
  - 引き換え: DFS・履歴・評価一覧経由で列に含まれる本へ来たときも使える。列は「最後に通常フォルダ一覧から本を開く操作を受け付けた時点の順」
    なので前後は決まり、害は無いと判断した (レビューも許容)。説明文書でこの定義を統一する。
  - 第 1 版の「パスの変化で保持・破棄を決める」とは違う。第 3 版は保持・破棄をしない。パスは位置を引くためだけに使う。
- **既存の `FolderNavMode` に 1 variant 足す**: 走査・事前走査・採用・再オープン・ZIP / PDF の待ちを DFS と共有できる。採用。
- **準備中は受け付けない**: 既存の gate がそうしている。乗り換えや累積を作らない。採用。
- **飛ばす基準を Ctrl+↑↓ と同じにする**: 新しい「本として開けるか」の判定を作らない。採用。
- **戻り方を既存のまま**: 一覧の位置を覚え直す専用処理を作らない。採用。
- **F12 linked・detached では使わない**: owner id と表示先の確認だけで済み、registry の遷移規則に手を入れない。採用。

## 8. 変更範囲・テスト・文書

### 8.1 変更範囲

- `src/keymap.rs`: `KeyAction` の 2 variant、`ini_name()` / `description` / `context()` / `trigger()` / `press_multiplicity` /
  `default_chords()` / `ALL_ACTIONS` などの各表。egui 側の押下数処理。
- native 動画: whitelist は `FsCommon` を拾うが、App 側の resolver / dispatcher は既存 4 操作を明示列挙している
  (`src/app/native_video.rs` 約 12571・12978)。2 操作を足す。動画ショートカットのヘルプにも足す。
- `src/ui_fullscreen.rs`: `FsCommon` の dispatch。gate は `FsCtrlNavPrev/Next` と同じ。
- `src/app.rs`: `FolderNavMode::ListOrder`、worker の分岐、`FolderNavMode` の全 match、§3.3 の helper と 3 か所の呼び出し、§3.4 の述語。
- `src/app/viewer_context_registry.rs`: `ViewerContextBundle` に `list_order: Option<Arc<ListOrderSnapshot>>`。初期化・swap・
  fork の `keep_in_main` 分類。名前が `pending` で終わらないので `context_async_owner_registry_audits_bundle_pending_fields` の登録対象ではない。
- `docs/keymap.ini.default` は生成物として再生成する。

### 8.2 detached 凍結規則 (CLAUDE.md・`docs/detached-rework-plan.md` §2)

`ViewerContextBundle` への field 追加と、表示先の判定は detached の述語 / context 経路に触れる。
- 第 2 版の独立レビューで、**症状パッチではなく構造的な修正である**ことに合意を得た (2026-10-26)。条件は、
  「registry の遷移を変えない」を table の遷移規則に限ること (field の初期化・swap・fork の分類は行う)、§11 への記録、表示先条件の修正。
  第 3 版はこの条件に合わせた (§3.1・§3.4 の 3)。
- 第 3 版の再レビューでも合意が維持された (2026-10-26)。触れる範囲と理由を `docs/detached-rework-plan.md` §11 に記録した。
  実装で範囲が変わったら §11 も直す。

### 8.3 テスト (handler-level と状態遷移)

- 取得: スマートフィルタ・ファセット・Ctrl+F・評価フィルタ・詳細表示の並べ替え (昇降順)・名前 / 日付の昇降順で、列が画面の順・対象と一致する。
  画像・動画の行は入らない。§3.3 の 3 か所 (通常フォルダ・ZIP / PDF・変換対象) で、load の開始前に取れる。
  評価一覧・スマートフォルダ・検索・閲覧履歴・コレクション・サブフォルダ展開・★固定・Collection / Rating owner・main 以外では取らず、既存の列も変えない。
- 位置 (§3.4): 一覧から開いた本・この操作で移った本 (通常フォルダ・ZIP・cold PDF・warm PDF・EPUB のキャッシュ変換・変換対象)・
  DFS で列内の本へ来たとき・取消後に同じ列の本へ来たとき・評価一覧から開いた物理の本が列内のときに位置が出る。
  Folder 行 (音声 + 中の ZIP) から中の書庫に着地し、そこから次の行へ進める。境界違い (`book-a` と `book-a-extra`) を取り違えない。
  EPUB を「PDF として保存」した後、保存先が列に無ければ出ない。
  列外の本・★固定中・`DetachedWindow`・fork の子・promote 後の旧 context では出ない。`MainWindow` と `Fullscreen` の両方で出る。
  別 context の bundle が変わらない。
- 移動: 前後・端の通知・停止条件で飛ばす行 (ZIP / PDF だけのフォルダ・空のフォルダ・消えた行)・残りが全部飛ばす行のとき端の通知・
  直接ページ表示とページ一覧の両方・`book_nav_resume` の有無。
- gate: 準備中 (sequence・hydration・表示待ちを含む) の押下を受け付けず、継続受付にも入らない。共通入口に到達しても進行中の `ListOrder` を cancel・再開始しない。Ctrl+↑↓ の準備中にこの操作、この操作の準備中に Ctrl+↑↓ を押しても乗り換えない。
- 入力: 既定キー・変更した割り当て・repeat・入力欄 / modal 中・使えないときの通知・既存の Ctrl+↑↓ / 兄弟移動が変わらない・
  native 動画再生中に効く。
- keymap: 生成した `.default` と `docs/keymap.ini.default` の一致テスト。
- 実アプリ: 隔離 data-dir で、スマートフィルタ + 日付降順の本の一覧から順に開く (ClaudeCode が PC 使用の了承を得て行う)。

### 8.4 文書

- `docs/keymap-spec.md` のフルスクリーンの表、`docs/fullscreen-navigation-consistency.md` §2・§3、
  マニュアル (`fullscreen.html`・`shortcuts.html`) に新しい操作、「最後に通常フォルダの一覧から本を開いたときの、その一覧の順で移る」こと、
  Ctrl+↑↓ との違い (一覧の中だけ・サブフォルダへは降りない) を書く。

## 9. レビュー指摘への対応

### 実装時の補足 (2026-10-26)

- helper・worker の実装は `app/list_order_navigation.rs` に分け、App は bundle の投影 field を持つ。
  `grid_physical_navigation` の共通入口で通常フォルダ・ZIP/PDF を取得し、変換書庫の
  Enter / double-click / 明示指定の3入口では load 前に同じ helper を呼ぶ (helper 呼出しは計4か所)。
- 既存 `FsBoundaryHint::Edge` はページ端用の「先頭です / 末尾です」と Home/End・DFS 案内だけを
  持っていたため、typed な `FsBoundaryEdgeScope::Page | ListOrder` を付けた。
  Page の挙動は維持し、ListOrder だけ指定の「一覧の先頭です / 一覧の末尾です」を egui/native で共有する。
  これは端通知の文言を区別するための局所的な拡張で、移動用の状態 field は追加しない。
- `EachPhysicalPress` は既存Ctrl操作と同じ helper を使う。egui は複数の物理押下を数え、
  repeatだけのframeは1回に集約する。準備中は専用handlerが追加受付を拒否し、累積しない。
  native動画のrepeatは既存Ctrl操作と同じくdispatcherで無視する。eguiも全面的にrepeatを
  無視するという指定ではないので、専用no-repeat APIは追加しない。

### 第 3 版 (ACCEPT WITH CHANGES) の指摘

| 指摘 | 対応 |
| --- | --- |
| P2-1 Folder 行から中の書庫へ着地すると完全一致で位置が求まらない | §3.4 の 5: 完全一致の次に、Folder 行だけを対象に境界付きの配下判定で求める |
| P2-2 `folder_nav_mode_same_kind` を偽にするだけでは拒否にならない | §4.2: handler が lock 中に明示的に return し、継続受付に入らない。§4.3 から継続許可を除外 |
| P2-3 EPUB の「PDF として保存」は別の着地 | §3.4 の 5: 別のパスへの移動として扱い、列に無ければ通知 |
| P3-4 列の定義と取消時の意味 | §3 見出し・§3.4・§7・§8.4: 「最後に通常フォルダ一覧から本を開く操作を受け付けた時点の順」に統一。評価一覧経由の例をテストに追加 |
| §8.2 合意 | 第 3 版でも維持 (レビュー明示)。`docs/detached-rework-plan.md` §11 に記録した |

### 第 2 版 (REJECT) の指摘

| 指摘 | 対応 |
| --- | --- |
| P1-1 採用口の唯一性・必須化が成り立たない、★固定が採用口を通らない | §3.4・§5・§7: 位置を状態に持たず毎回求める。採用口に手を入れない。★固定は §3.4 の 4 で除外 |
| P1-2 `MainWindow` 限定では通常のフルスクリーンで使えない | §3.4 の 3: `MainWindow` と `Fullscreen` を許し、`DetachedWindow`・独立 owner を除外。取得は表示先を問わず main の一覧で判定 (§3.3) |
| P2-3 `Install` / `Advance` の配管と `Keep` の振り分けが未確定 | §3.3: 取得は load 開始前に置き換えるだけで、要求に何も載せない。`Advance` / `Keep` は無くした |
| P2-4 mode の乗り換え規則が既存 gate と矛盾 | §4.2: 既存の sequence / 表示待ち lock に従い、準備中は受け付けない。乗り換えを作らない |
| P2-5 停止条件の実際の判定と説明が合わない | §4.1: 実際の判定を書き、ZIP / PDF だけのフォルダは飛ばす・PDF は中身を読まない・音声だけのフォルダは既存のまま、と仕様とテストを合わせた。中の書庫への着地の記述は削除 |
| §8.2 合意の条件 (遷移規則に限る・fork の分類・§11 記録・表示先) | §3.1・§3.4・§8.2 |

### 第 1 版 (REJECT) の指摘

P1-1 (由来で決める) は第 3 版で「保持・破棄をしない」形に置き換えた。P1-2 (目的地の差し替え) は §4.1 の `FolderNavMode::ListOrder`、
P2-3 (変換書庫の入口) は §3.3、P2-4 (開き方・戻り方) は §4.3、P2-5 (Folder の定義と anchor) は §4.1・§3.4、
P2-6 (main と F12 linked) は §3.4、P2-7 (native 動画) は §8.1 で対応した。

## 10. 実装・検証記録 (2026-10-26〜27)

対象は `listorder-1444` / 基点 `a32559dca` の未コミット差分。commit・製品アプリ起動は行わない。
実装者側の独立コードレビューは、入力の直dispatchが共通受付処理を迂回する指摘を修正し、
追加の必須修正指摘なし。入力 intent は一時的な `FsKeyAction` に載せ、ROOT / forwarded ROOT /
viewport から既存のナビゲーション dispatcher を通す。準備中と利用資格なしの拒否は、
評価復帰・required-open・preview の owner を退役する前に専用 handler で判定する。

### テストの範囲

- `app/list_order_tests.rs`: 種類・凍結・重複除去、通常/詳細の名前・日付昇降順、スマートフィルタの
  facet と Ctrl+F / 評価の合成、取得受付・surface / owner 除外、論理sourceの位置、境界、★固定、
  cold/warm PDF採用、EPUB cache世代lease、PDF取消後、評価由来の物理本。
- `app/list_order_worker_tests.rs`: 停止条件、空・消失・書庫/文書のみのfolderと子孫を飛ばす規則、
  前後・端・取消、事前scanと再表示、sequence / hydration後の表示lock、Ctrl/兄弟との相互拒否、
  共通入口の非再開始、eguiの既定/再割当/repeat/入力欄/modal、端・利用不可の通知。
- `app/list_order_virtual_tests.rs`: handler→worker→分類→PhysicalHistoryTransition→prepared採用→
  hydration→再openを既存Fullscreenと比較 (通常folder・ZIP・cold/warm PDF・変換cache・音声と内側ZIP)。
  ZIP/PDFの列挙待ちでは、DeferredFsReopenが本を開く設定ではなくbook_nav_resumeを使い、保存ページへ戻ることも検査する。
- registry: bundle swap・両fork子の空・兄弟不変・park/mount・promote後の旧owner無効。
  keymap / native resolver・dispatcher / 動画help / egui operation identity / 実pointer double-click /
  受理前後の評価復帰・preview・required-open ownerもhandler-levelで検査する。

### コードの前提と検証の限界

- 以下は 2026-10-26 の実装時の記録。位置復元の不整合は後続の §4.4 (§1.1053) で修正した。
  staged preflightで全ページを採用したZIP/PDFは、当時の既存Fullscreenでも列挙pendingが残らず先頭へ再表示する。
  `book_nav_resume`を読むのは既存の列挙待ちDeferred経路。今回は両modeの同じ採用・再表示を共有し、
  既存Fullscreen自体の再開位置規則は変更しない。
- Collection ownerは現行APIではCollection surfaceでのみ成立するため、Folder surfaceと同時の
  fixtureは作らずsurface除外で検証する。Folder surfaceでも成立するRating ownerは直接検証する。
- PDFの実デコード・EPUB変換器・実native動画presenterの操作は行わない。PDF枚数採用は既存の
  completed-enumerate / ready-preflight seam、EPUBは実cache publication・leaseとprepared採用を使う。
- `test-lib-full.ps1` と実アプリ確認はClaudeCode側。実アプリは隔離data-dirで、スマートフィルタ＋
  日付降順の通常フォルダ一覧から開き、Ctrl+Shift+↑↓、両端、ページ一覧経由、既存Ctrl+↑↓、native動画、
  ★固定・F12別窓での通知を確認する。

### 自動検証

ログは `target/list-order-verification/`。ネイティブbuildは `MSBUILDDISABLENODEREUSE=1`。
初回TurboJPEGの並列MSBuildが非ゼロになったため、診断の単一並列build後、ネイティブ依存のcold buildは
`CARGO_BUILD_JOBS=1`で実行する。構築済み依存を使うRust再コンパイル・テストは通常並列でよい。
これはビルド実行環境だけの変更で、ソース/配布設定は変更しない。

関連nextestの初回は385件中380成功・5失敗。失敗は追加テストの (a) egui repeat無視という仮定、
(b) writer公開snapshotを通さない読書位置の直接DB書込み、(c) Folderへのfile_operation_path使用。
正本と既存helper契約を再照合し、writer FIFOからの保存位置公開をassertし、Folderのパス取得も修正した。
読書位置の期待2は維持。製品コードを変えず、同じ385件の再実行は全件成功した。
取得・位置の15件は重複を避けて同nextestから除外し、`test-focused.ps1`で別に全件成功した。

関連nextestのfilter (以下 `$relatedFilter`):

```powershell
$relatedFilter = '(test(/list_order/) or test(/keymap::tests::/) or test(/folder_nav/) or test(/fullscreen_ctrl_nav/) or test(/fullscreen_sibling_nav/) or test(/counted_action/) or test(/boundary_notice_setting_only_hides_edge_hints/) or test(/static_and_native_boundary_titles_use_the_same_wording/) or test(/context_async_owner_registry_audits_bundle_pending_fields/) or test(/raw_text_edits_are_ime_aware_or_explicitly_exempt/)) and not test(/app::list_order_tests::/)'
```

| コマンド | exit code・結果 | ログ |
| --- | --- | --- |
| `cargo check -p mimageviewer --bin mimageviewer-core` | 初回1 (TurboJPEG MSBuild)、単一並列で再実行0 | `check.*.log` (再実行) |
| `cmake --build target/debug/build/turbojpeg-sys-4adae978226e4e06/out/build --target install --config Debug --parallel 1 -- /verbosity:normal` | 0、初回MSBuildの診断・依存buildのみ | tool出力 |
| `cargo check -p mimageviewer --bin mimageviewer-core --features test-script` | 0 | `check-test-script.*.log` |
| `UPDATE_KEYMAP_DEFAULT=1 cargo nextest run -p mimageviewer --lib -E 'test(/the_checked_in_default_keymap_matches_what_the_app_writes/)'` (環境変数はPowerShellで設定) | 通常並列101 (依存MSBuild)、単一並列101 (追加testのcompile error 10件)、test側修正後0・1件成功。`.default`再生成済み | `keymap-generate*.*.log` |
| `cargo nextest run -p mimageviewer --lib -E $relatedFilter` | 初回100・380/385成功、test修正後0・385/385成功。通常実行の生成一致テストも含む | `related.*.log` / `related-fixed.*.log` |
| `.\scripts\test-focused.ps1 -Path src/app/list_order_tests.rs` | 0・15/15成功 | `target/test-focused/runs/20261026T144917237Z-e99b8ea8/` |
| `cargo test -p mimageviewer --test ui_snapshot` | 0・203/203成功、snapshot更新なし | `ui-snapshot.*.log` |
| `cargo fmt --check` | 0 | tool出力 |
| `python scripts/check_ui_glyphs.py` | 0、危険グリフ0件 | tool出力 |
| `python scripts/check_site_cards.py` | 0、49 cards / 違反0件 | tool出力 |
| `git diff --check` | 0 | tool出力 |
| `cargo build --profile dev-runtime -p turbojpeg-sys` (`CARGO_BUILD_JOBS=1`) | 0、確認用profileのネイティブ依存を事前build | `dev-native-prerequisite.*.log` |
| `.\scripts\build-dev.ps1 -PreserveRuntime -WaitForOtherBuildsMinutes 0` | 0、normal feature set・core/remote/EPUB worker生成、runtime DLL配置、PE依存検査runtime=4 / pe=3成功。起動なし | tool出力 / `target/vcrt-pe-reports/dev-runtime.json` |

build-devの待機を0にしたのは、先行MSBuildの終了後もidle node processが残っていたため。
実行中アプリを止めず、build script・配布構成・設定profileは変更していない。

### 確認用ビルドと手動確認

2026-10-27に `target/dev-runtime/mimageviewer-core.exe` と同protocolのRemote service・EPUB workerを生成済み。
エージェントから起動はしていない。今回の手動確認では、リポジトリルートから隔離data-dirを指定する:

```powershell
Start-Process -FilePath .\target\dev-runtime\mimageviewer-core.exe -ArgumentList '--data-dir', '.\target\dev-runtime\data'
```

通常profileで起動するコマンドは次のとおり。こちらは実利用中の `%APPDATA%\mimageviewer` を使い、
設定・キャッシュ・ログ等の実データを更新し得る。通常版とsingle-instanceの名前空間を共有するため、
インストール版・tray常駐版を終了してから起動する:

```powershell
Start-Process -FilePath .\target\dev-runtime\mimageviewer-core.exe
```

手動で確認する操作 (未実施):

1. 通常フォルダの本一覧をスマートフィルタで絞り、日付降順にして本を開く。
   Ctrl+Shift+↓/↑でその表示順に移り、両端で一覧の端の通知が出て折り返さないこと。
2. ページを直接表示する設定とページ一覧を経由する設定の両方で確認する。
   空・消失・ZIP/PDFだけのフォルダは停止条件に従って飛ばし、Ctrl+↑↓は従来のツリー順を維持すること。
3. 動画を含む本ではnative動画の同じキーでも移れること。準備中の連打で追加入力が積まれず、
   ★固定中・F12別窓では短い通知だけでmainの一覧を動かさないこと。

lib全件・workspace/vendor/docのfull gate、実GPU/実native presenter・実EPUB変換器を使う確認は未実施。
ClaudeCode側の後続検証へ引き継ぐ。

### 変更ファイル

- 実装: `src/app.rs`、`src/app/list_order_navigation.rs` (新規)、`src/app/collection_grid.rs`、
  `src/app/native_video.rs`、`src/app/viewer_context_registry.rs`、`src/keymap.rs`、
  `src/ui_fullscreen.rs`、`src/ui_main.rs`、`src/ui_dialogs/context_shortcuts.rs`。
- 既存EdgeのPage分類と一時intentの空初期化: `src/app/book_composition_permission.rs`、
  `src/app/collection_navigation.rs`、`src/ui_conceal.rs`、`src/ui_crop.rs`、`src/ui_erase.rs`、
  `src/ui_sns_split.rs`、`src/ui_fullscreen/tests/still_seek_menu.rs`。
- 新規test module: `src/app/list_order_tests.rs`、`src/app/list_order_virtual_tests.rs`、
  `src/app/list_order_worker_tests.rs`。上記既存実装fileにも回帰を追加した。
- 文書/生成物: `docs/README.md`、`docs/architecture-overview.md`、`docs/async-architecture.md`、
  `docs/detached-rework-plan.md`、`docs/fullscreen-navigation-consistency.md`、
  `docs/key-customization-impl-plan.md`、`docs/keymap-spec.md`、`docs/keymap.ini.default`、本書、
  `docs/next-release-backlog.md`、`docs/spec.md`、`htdocs/mimageviewer/index.html`、
  `htdocs/mimageviewer/manual/fullscreen.html`、`htdocs/mimageviewer/manual/shortcuts.html`。
  CHANGELOG・版番号・build/test scriptは変更しない。

## 11. 独立コードレビュー P2 対応 (2026-10-27)

対象は `32711c833` からの未コミット差分。レビュー全文の判定は ACCEPT WITH CHANGES、
必須修正は以下の2件。commit・製品アプリ起動は行わない。

- **ゲームパッドの取得漏れ**: `handle_gamepad_grid_accept` の通常フォルダは履歴・自動表示・
  評価フィルタの既存処理を行って Direct を直接返し、変換書庫も直接 load していた。
  その挙動を維持して各分岐の load 前に同じ capture helper を呼ぶ。ZIP/PDF は既存の
  `grid_physical_navigation` 経由を維持する。初回実装の4か所に2か所を加え、計6呼出しとなる。
  §3.3 の「ゲームパッドも共通入口を通る」というコードの前提に漏れがあったため補正した。
- **worker 後の表示待ち**: 受理済み sequence の `FsNavigationPurpose::ListOrderNavigation` を
  既存共通入口の gate 後に設定する。動画・音声の着地で legacy holdover へ移るとき、
  `FsFolderNavigationOrigin::Ordinary | ListOrder` に由来を引き継ぐ。
  Ctrl・兄弟 handler は継続受付より先に同じ owner の受付方針を調べ、共通入口・locked resolver
  も同じ述語を使う。通常由来の Fullscreen / 兄弟の継続受付は維持する。
  画像をラッチで解放しても origin は維持し、既存の終了・取消・解放でまとめて退役する。
  既存 sequence の終端失敗 (RenditionFailed)・パスワード待ちは既存 phase の受付規則を維持する。
  新しい並列 bool / Option、worker、同期 I/O、registry 遷移規則は追加しない。
- 独立 reviewer は所有者拡張を構造的修正として受け入れ、終端失敗後に受付を再開する既存規則も
  確認した。detached 境界の実際の範囲は `detached-rework-plan.md` §11 の同項に追記した。

### 追加した回帰と修正前の失敗

- ゲームパッド2件: 既存決定 handler を通して通常フォルダ / 変換書庫を開き、古い snapshot が
  新しい表示順 (画像行除外) に置き換わり、Direct の既存挙動を変えないこと。
  製品修正前は2件とも stale snapshot の検査で失敗 (exit 100、`gamepad-pre-fix.log`)。
- 動画着地4件: 実 worker → 結果取得 → 採用 → hydration → media 用 owner への bind を通す。
  worker 不在・lock 継続中の Ctrl / 兄弟 / 一覧順と共通入口を両方向で検査する。
  製品修正前は Ctrl・兄弟・共通入口の3件が新しい DFS を始めて失敗し、通常 Fullscreen 由来の
  継続受付1件は成功 (exit 100、`gate-pre-fix-corrected.log`)。
- 所有者の状態遷移2件: 静止画の Display sequence でも由来を維持し、media の再 capture と
  描画用画像の解放後も表示待ち中は拒否する。解放 / RequestFailed 終端で受付方針が退役すること。
- 終端失敗1件: production resolver が RenditionFailed にして lock を解放した後、
  旧画像と purpose を保持したまま Ctrl・兄弟・共通入口・一覧順の新しい要求を受理すること。
  再 capture → SlideshowNext の既存呼出し順でも一覧順の拒否を復活させず、新しい worker を受理すること。
- 最初の gate fixture は AppTestEnv の型 / 借用に誤りがあり compile exit 101。
  次の試行は media bind 呼出しがなく、通常 DFS の向きも逆で、fixture の検査で exit 100。
  これらは製品不具合の失敗証明とせず、補正後の上記3件の失敗を証明に使う。

### 検証記録

ログは `target/list-order-p2-verification/`。`MSBUILDDISABLENODEREUSE=1` を使用。
最終コマンドの結果と確認用 build は以下のとおり。

関連 nextest の式 (`$relatedFilter`):

```powershell
$relatedFilter = 'test(/list_order/) or test(/gamepad_grid/) or test(/folder_nav/) or test(/fullscreen_ctrl_nav/) or test(/fullscreen_sibling_nav/) or test(/holdover/) or test(/nav_lock/) or test(/navigation_sequence/) or test(/similar_navigation_tests/) or test(/vram_accounting/) or test(/context_async_owner_registry_audits_bundle_pending_fields/)'
cargo nextest run -p mimageviewer --lib -E $relatedFilter
```

| コマンド / 条件 | exit code | 結果 / ログ |
| --- | --- | --- |
| `cargo nextest run -p mimageviewer --lib -E 'test(/list_order_gamepad_/)'` (修正前) | 100 | 2件とも stale snapshot の検査で失敗。`gamepad-pre-fix.log` |
| `cargo nextest run -p mimageviewer --lib -E 'test(/list_order_video_display_wait/)'` (fixture補正後・製品修正前) | 100 | 3件が意図した検査で失敗、通常Fullscreen継続1件成功。`gate-pre-fix-corrected.log` |
| `cargo check -p mimageviewer --bin mimageviewer-core` | 0 / 0 | 初回39.29秒、最終ソース31.35秒。`check.log` / `check-final.log` |
| `cargo check -p mimageviewer --bin mimageviewer-core --features test-script` | 0 | 1分6秒。`check-test-script.log` |
| 上記関連 nextest (追加9件・取得/位置・既存Ctrl/兄弟・native・holdover・別窓・類似・VRAM・owner監査) | 0 / 0 | 補正前321/321、再capture補正後も321/321 (26.296秒)。`related.log` / `related-final.log` |
| `cargo test -p mimageviewer --test ui_snapshot` | 0 | 203/203 (33.44秒)。snapshot更新なし。`ui-snapshot.log` |
| `cargo fmt --check` | 0 | 最終ソースで成功。`fmt-check-final.log` |
| `python scripts/check_ui_glyphs.py` | 0 | 危険文字0件。`glyphs-final.log` |
| `git diff --check` | 0 | 差分の空白検査成功。CRLF変換の案内のみ |
| `.\scripts\build-dev.ps1 -PreserveRuntime -WaitForOtherBuildsMinutes 0` | 0 | 通常featureのcore (3分32秒)・remote・EPUB workerを生成。VCRT/PE監査 runtime=4 / pe=3 成功。`build-dev.log` |

初回の gate fixture compile 失敗は `gate-pre-fix.log` (exit 101)、次のfixture失敗は
`gate-pre-fix-valid.log` (exit 100) に残す。修正前の製品不具合の証明は表の corrected の結果を使う。
独立コードレビューと再captureの追補レビューは、ともに ACCEPT、追加の必須指摘なし。

### 今回の変更ファイル (12)

- 実装: `src/app.rs`、`src/ui_fullscreen.rs`、`src/app/gamepad_input.rs`。
- 既存 holdover の型に合わせる投影 / producer: `src/app/vram_accounting.rs`、
  `src/app/collection_navigation.rs`。通常由来の挙動は維持する。
- 新規回帰: `src/app/gamepad_input.rs` 内に2件、`src/app/list_order_worker_tests.rs` に7件。
  既存fixture / patternの型追従: `src/app/tests.rs`、`src/app/similar_navigation_tests.rs`、
  `src/app/tests/startup_notices.rs`、および上記既存実装file内のテスト。
- 文書: 本書、`docs/detached-rework-plan.md`、`docs/fullscreen-navigation-consistency.md`。
  CHANGELOG・版番号・build/test script・keymap定義・生成default・UI snapshotは変更しない。

### 後続の実アプリ確認 (未実施)

確認用バイナリは `target/dev-runtime/mimageviewer-core.exe`。ビルドのみで起動していない。
同じ作業ツリーのルートから、隔離確認には次を使う。

```powershell
Start-Process -FilePath .\target\dev-runtime\mimageviewer-core.exe -ArgumentList '--data-dir', '.\target\dev-runtime\data'
```

通常起動は `Start-Process -FilePath .\target\dev-runtime\mimageviewer-core.exe`。
引数なしでは実利用中の `%APPDATA%\mimageviewer` を使い、設定・データ等を更新し得る。
通常起動はsingle-instance mutexも共有するため、先にインストール版 / tray常駐版を終了する。
`dev-runtime` は最適化profileであり、portable featureは使っていない。

- 隔離 data-dir の通常フォルダ一覧をスマートフィルタ＋日付降順にし、ゲームパッドの決定で
  通常フォルダ / 変換書庫を開く。親一覧の順を変えて開き直した場合も、Ctrl+Shift+↑↓ が
  最後に開いた一覧の順を使うこと。
- 一覧順移動で動画の本に着地する準備・表示待ち中に、Ctrl+↑↓ / 兄弟移動 / 一覧順移動へ
  乗り換わらず、表示後は次の操作を受け付けること。通常 Ctrl+↑↓ 由来の移動は従来どおり。
- 実 native presenter・ゲームパッド機器・変換器・GPUでの確認とlib全件は未実施。
  ClaudeCode側の後続検証へ引き継ぐ。自動試験の動画は表示を行わないfixtureであり、
  変換書庫の回帰も実変換器の起動を要しない。

### 実アプリ確認 (2026-10-27、ClaudeCode、隔離 data-dir)

`target/dev-runtime` の試験版を `--data-dir` で起動し、日付を変えた 6 冊の一覧 (F_book.zip・E_zipsonly (中は ZIP だけ)・D_book・C_empty (空)・
B_book.zip・A_book) を「日付↓」で並べ、F から Ctrl+Shift+↓ / ↑ を押した。
- ↓: F → D (E を飛ばす) → B (C を飛ばす) → A → 「一覧の末尾です」で停止。
- ↑: A → B → D、D から ↑ で F (E を飛ばす) → 「一覧の先頭です」で停止。
- 既存の Ctrl+↓ は木の順のまま (D → E_zipsonly\inner.zip)。そこから Ctrl+Shift+↓ で D (中の書庫に着いていても一覧の位置は E の行)。
- 未確認: ゲームパッドでの決定・動画への着地中の押下・detached / F12 linked での通知・EPUB / 変換書庫・評価一覧経由 (自動テストのみ)。

## 12. 5ch >>649 評価フィルタと一覧順移動の調査 (2026-10-29)

「共通受付への修正設計」より前は `8775cbfa1` に含まれる**修正前の調査記録**。
修正後の設計決定・実装・検証は本節の末尾に追記する。

対象: `ratingnav-649`、基点 `f9156a375`。Codexによるソース調査と非対話テスト。
製品コードの修正・製品バイナリの起動・commitは行わない。
報告者の観測は「移動前に★一時解除中になる」までであり、絞り込み対象外の本への
実移動を観測したかは不明。以下の開発側の結果と区別する。

### 検証経路

使い捨ての `AppTestEnv` と一時フォルダに、実PNGが2ページ入ったA/B/CのZIP、
または画像だけのA/B/Cフォルダを作る。本の評価は5/1/5、ページは未評価。
`rating_db`へfixtureの評価を保存し、`load_folder`と既存のidentity準備helperで
通常の親一覧を作る。★5に絞った一覧の取得順を期待値として手で代入しない。

- Enter: 合成Enterイベント → `handle_keyboard`。
- ダブルクリック: 合成pointerの2回の押下/解放 → `handle_cell_interaction`。
- ゲームパッド: 既存の決定handler `handle_gamepad_grid_accept`。
- いずれも通常の `grid_physical_navigation` → 一覧記録 → 起点に対応する
  `MainFrameNavigation` のlane → `post_render_main_navigation` → 実際のopen/adoption。
- 本の移動は `handle_fullscreen_list_order_nav_context_with_operation` → 実worker →
  `poll_folder_nav` → `apply_folder_nav_result` → 分類・ZIP列挙・hydration・再open。
  workerが返した論理パスと採用後の `effective_folder()` の両方を検査する。
- 親への復帰はfullscreenを閉じ、既存の `handle_grid_parent_folder_action` →
  通常dispatcher → 親一覧の採用。保存設定は一時profileへsave/loadして検査する。

名前順は `[A,C]` でA→C→A。更新日時はA<B<Cとし、日付降順は `[C,A]` でC→A→C。
各経路は自動ページ表示ON/OFFの両方を試す。OFFはページ一覧からEnterでページを開く。
通常フォルダのEnterではONでもページ一覧に止まる別不具合を検出したため、
移動対象の検査はそのページ一覧からEnterでページを開いて続行し、自動表示の失敗は専用回帰へ分離した。
採用後の未評価ページの可視集合とfullscreenのopenまでが検査範囲であり、
実ウィンドウ・実ゲームパッド・GPU描画・表示完了ACKは検査しない。
次の本移動前には既存workerテストと同じ `release_fs_nav_lock` のheadless seamを使う。
開いた後のフィルタ変更への追従、★固定、別窓、PDF/変換書庫/ZIP内部階層は今回の範囲外。

### ソース上の確認

- 一時解除helperは `settings.rating_filter` を変更せず、anchorだけを設定する。
  `effective_rating_filter()` は解除中だけ全ONを返す。helper自体は可視一覧を作り直さない。
- フォルダのdouble-click/gamepadは解除設定→一覧記録、EnterとZIPは一覧記録→採用の順。
  この順の相違だけでは、記録される列が広がる根拠にはならない。
- `capture_main_folder_list_order` は既存の `current_grid_order()` をコピーし、
  workerの `navigate_list_order` はその列以外を候補にしない。
- v4.9.0とHEADで、`list_order_navigation.rs`・`collection_grid.rs`の全体、
  `effective_rating_filter`から復元helper群まで、一覧順のoperation付きhandler、
  `handle_gamepad_grid_accept`の本体、Enterのcontainer受付部分が一致することを
  `git show` のテキスト比較で確認した。
  後続機能も入った現在の作業ツリーでのテストであり、v4.9.0の別buildでの実行ではない。

### 実行結果と引き継ぎ

追加test: `src/app/list_order_ratingnav649_tests.rs` の `ratingnav649_` 14件。
移動の12件は `ratingnav649_{zip,folder}_{enter,double_click,gamepad}_{name,date_desc}` の全組合せ。
これとは別にEnterの自動表示を検査する2件を追加した (下記の失敗名)。
pointer用helperは `ui_main.rs` の `#[cfg(test)]` のみで、製品buildには入らない。
ログは `target/ratingnav649/`。ビルド・テストには `MSBUILDDISABLENODEREUSE=1` を指定する。
初回のcold buildは既存のネイティブ依存ビルド方針に従って `CARGO_BUILD_JOBS=1`。

**結果: 評価の一時解除によって一覧順移動の対象が広がる現象は、今回の範囲では再現しなかった。**
移動の12件は成功し、各件でON/OFFの計24シナリオ・48回の本移動を検査した。
Enterの通常フォルダは上記の追加ページEnterが必要だった。

| 本の種類・開く入口 | 名前順の記録と移動 | 日付降順の記録と移動 | 自動ページ表示ON時の初回open |
| --- | --- | --- | --- |
| ZIP / Enter | `[A.zip,C.zip]`、A→C→A | `[C.zip,A.zip]`、C→A→C | ページ表示 |
| ZIP / ダブルクリック | 同上 | 同上 | ページ表示 |
| ZIP / ゲームパッド | 同上 | 同上 | ページ表示 |
| 画像フォルダ / Enter | `[A,C]`、A→C→A | `[C,A]`、C→A→C | **ページ一覧で停止**。ページEnter後に移動を検査 |
| 画像フォルダ / ダブルクリック | 同上 | 同上 | ページ表示 |
| 画像フォルダ / ゲームパッド | 同上 | 同上 | ページ表示 |

名前順での状態推移 (日付降順はAとCを交換):

| 段階 | 記録列 | 解除anchor | 実効評価条件 |
| --- | --- | --- | --- |
| 親一覧の★5絞り込み後 | なし | なし | ★5のみ |
| ZIP全入口 / フォルダEnterのopen受付直後 | `[A,C]` | なし | ★5のみ |
| フォルダdouble-click/gamepadのopen受付直後 | `[A,C]` | A | 全ON。ただし可視一覧はA・Cのまま |
| Aの採用後 | `[A,C]` | A | 全ON。未評価2ページを採用・open可能 |
| ↓のworker決定・C採用後 | `[A,C]` | C | 全ON。決定先も採用先もC |
| ↑のworker決定・A採用後 | `[A,C]` | A | 全ON。決定先も採用先もA |
| 親への復帰後 | `[A,C]` (同じArcを保持) | なし | ★5のみ。親一覧はA・Cのみ |

保存した `settings.rating_filter` は全段階で★5のみ、DB評価はA=5/B=1/C=5、
ページ評価は0のまま。Bは記録列にもworkerの決定先にも採用先にも入らなかった。

### 別途確認した不具合: 通常フォルダをEnterで開いたときの自動表示予約漏れ

専用の `ratingnav649_folder_enter_auto_open_with_rating_filter` と
`ratingnav649_folder_enter_auto_open_without_rating_filter` は、期待どおり**失敗状態で残す**。
両方とも `should_auto_fullscreen_grid_container(0)=true` なのに、受付後の
`pending_auto_fs_open=false`、画像フォルダ採用後の `fullscreen_idx=None`。
評価OFFでも同じため、これを>>649の評価フィルタによる移動対象拡大の原因とは断定しない。

具体的な経路と原因 (行番号は今回の作業ツリー):

- `src/app.rs:58155`: Enterは `auto_fs` を求めて `grid_physical_navigation` を返すが、
  通常フォルダ用の自動表示予約を設定しない。
- `src/app/collection_grid.rs:1373` / `:1420`: 共通受付は列を記録するが、FolderのDirect要求では
  `auto_fullscreen` を実際の表示予約へ反映せず、`StartupListIntent` だけへ渡す。
- `src/app.rs:31505`: folderの準備は既存の `pending_auto_fs_open` がtrueの場合に限り
  `auto_open_image_folder` を作り、`:31798` で `AutoFullscreenFolder` をhydrationへ渡す。
  Enterではこの条件を通らない。
- `src/ui_main.rs:17025` / `src/app/gamepad_input.rs:9598`: double-click/gamepadは、
  共通受付より前に既存の予約を設定するのでページ表示へ進める。

修正方針は、通常フォルダのopen受付の共通境界で既存の自動表示意図を一度だけ反映し、
各入力入口の重複処理を揃えること。新たなbool/pending、待ち・guard、評価解除の廃止は不要。
一覧記録・ページ用の一時解除・保存評価・帰路を保持し、今回の2件と移動12件で検証する。
共通受付と3入口の整合を取る局所的な規模と見込む。製品修正は今回の依頼範囲外のため未実施。

### コマンドと結果

各コマンドの前にPowerShellで `$env:MSBUILDDISABLENODEREUSE='1'` を設定した。
`--lib`、通常feature、test profile、非対話実行のみ。

| コマンド (`cargo nextest run -p mimageviewer --lib -E` に続くfilter) | 結果 / exit code | ログ |
| --- | --- | --- |
| `'test(/list_order_capture_intersects_ctrl_f_facet_name_and_rating_filters/)'` | 1/1成功 / 0。初回cold compile 26分43秒 | `baseline.log` |
| `'test(/ratingnav649_zip_/)' --no-fail-fast --success-output immediate --failure-output immediate` | 最終6/6成功 / 0、1.184秒 | `zip-final.log` |
| `'test(/ratingnav649_folder_/)' --no-fail-fast --success-output immediate --failure-output immediate` | 最終6成功・自動表示2失敗 / 100、1.220秒 | `folder-final.log` |
| `'test(/app::list_order_tests::/) and not test(/ratingnav649/) and not test(/list_order_capture_intersects_ctrl_f_facet_name_and_rating_filters/)' --no-fail-fast` | 既存残り14/14成功 / 0、1.234秒。baselineの1件と合わせて既存15件成功 | `existing.log` |
| `cargo fmt --check` / `git diff --check` | ともに成功 / 0 | `fmt-final.log` / tool出力 |

初回ZIPは6成功 (`zip.log`)。初回folderは移動テスト内の自動表示assertでEnter2件が失敗、
double-click/gamepad4件は成功 (`folder.log`)。失敗を緩和せず専用2件へ分離し、
移動テストは実際に見えるページ一覧から既存Enterを通して残りの検査を完了した。
製品修正の成功証明としては扱わない。lib全件/full gate・実UIは未実施。
製品コードを変更していない調査・testのみのため、ユーザー確認用の製品buildは行っていない。
各段階の `649` 行と最終summaryを抜き出した記録は `state-traces.log` にも保存した。

>>649の残る不明点は、表示への違和感か、実際に対象外の本へ移動したか。
追加確認を求めるなら、その区別と、実移動がある場合だけ「元→先の本の種類・評価」を1例に絞る。
現時点で一覧順移動や評価一時解除を変更する根拠はなく、別の自動表示不具合とは切り分けて扱う。

### 共通受付への修正設計・着手前の入口比較 (2026-10-29)

基点は調査記録をcommitした `8775cbfa1`。ClaudeCode設計担当から、Enterだけに予約を
追加せず、3入口の一覧から本を開く受付を単一helperへ集約する指示を受けた。
以下は製品コード編集前の照合結果。

| 項目 | Enter | ダブルクリック | ゲームパッド | 共通化の扱い |
| --- | --- | --- | --- | --- |
| 履歴のmissing確認・一覧復元cursor保存 | guard→cursor保存 | activation許可→cursor保存 | guard→cursor保存 | 入口の前処理として維持 |
| ファイル名stackの直接閲覧 | `stack_try_open_from_grid(..., false)` | 同 `true` | 同 `false` | pointer由来の差を入口に残す |
| 独立book openへの配送 | stack後・kind分岐前 | 同左 | 同左 | 既存の専用ownerへの配送と順序を維持。変換書庫等も利用するため共通helperの外 |
| global searchのFolder drill-in | 専用分岐なし | `active && drill.is_some()`なら履歴記録→drill、通常openを通さない | 専用分岐なし | 意図的なdouble-clickの例外として入口に残す |
| 自動表示の判定 | `should_auto_fullscreen_grid_container` | 同左 | 同左 | helperへ集約 |
| auto時の旧active context park | あり、失敗ならopen中止 | 同左 | **呼出しなし** | 未確定の差①、設計判断待ち |
| Smart folderへの配送 | park後、通常処理より先 | 同左 | 自動表示判定後、通常処理より先 | helper内で通常Folderの副作用より先に既存ownerへ渡す |
| 通常Folderの読書履歴への帰路記録 | **受付時なし** | 受付時に記録 | `!is_virtual_folder(path)`なら記録 | Enterは予約と同じcommitで削除された。Folderの受付へ戻す案 |
| 通常Folderの評価一時解除 | **受付時なし**。採用時のscope再評価で発動 | 受付時に発動 | `!is_virtual_folder(path)`なら受付時に発動 | Enterの欠落を揃える案。解除で一覧を再構築せず、設定を書き換えない |
| 通常Folderの自動表示予約 | **なし** | auto時に既存 `pending_auto_fs_open` を設定 | `!is_virtual_folder(path)`かつauto時に設定 | 今回確認したEnterの回帰を修正 |
| 通常Folderと書庫の判別 | 入力armは型。上記3副作用自体なし | `GridItem::Folder`という型 | **パス拡張子の `is_virtual_folder`** | 未確定の差②。`A.zip`等の名前の実Folderで異なる |
| ZIP/PDFの履歴・評価解除・auto意図 | `GridVirtualOpenEffects`として採用時に反映 | 同左 | 同左 | 意図的な採用境界。Folderの受付時副作用を適用しない |
| 一覧順の記録・物理open要求 | `grid_physical_navigation` | 同左 (Folderは副作用設定後) | 同左 (通常Folderは副作用設定後) | helperの末尾で既存入口へ渡す。列の固定規則は維持 |

構造案は、既存の状態・workerを増やさず、受付の副作用を一つのhelperに集約すること。
2026-10-29の独立設計レビュー (GPT-6.1 Sol / xhigh) は、これは症状パッチではなく
受付の所有境界を揃える構造的修正と判断した。ただし次の2差は変更してよいとの根拠が不足し、
依頼者の「判断できない差・出荷済み挙動を変える差は実装を止めて報告」に従い、
製品コード未編集で設計担当へ返した。

1. gamepadのparkなしは初期追加 `07eb006ce` (2026-06-07) から存在。
   Enter/double-clickへparkを加えた `5ba4d5373` (2026-07-01) もgamepadを変更していない。
   現在のgamepad配送はmain前面ならrootの一覧へ配送されるため、active contextが有っても
   park不要という説明は成立しない。一方、下位のZIPには別のpreserve/promote処理があり、
   今回追加してよいと断定する直接の仕様・回帰証拠は見つからなかった。
2. gamepadの拡張子判定は `77f9a346d` で通常FolderとZIP/PDFの副作用を分けた際に入った。
   型へ揃えると `A.zip` / `A.pdf` という実directoryで履歴・解除・予約を変更する。
   新しい入力制限ではないが、今回どこまで揃えるか設計判断が必要。

### Enter予約欠落の導入履歴

- 原因commit: `77f9a346df1e64391c3fef323409056e615390f5`
  (2026-09-27、`Folder history for Rating and Collection children; keep Rating view order`)。
  ZIP/PDFの履歴・評価・表示意図を採用時のeffectsへ移す変更で、同じmatch armにあった
  Folderの `note_reading_history_open` / `pending_auto_fs_open` / 評価解除まで削除された。
  `grid_physical_navigation(idx, p, auto_fs)`のFolder用Direct要求は表示予約へ反映しないため、
  Enterだけ自動表示しなくなった。
- `v4.1.0`のEnterの該当armには3処理とも存在し、最初に原因commitを含むtagは `v4.2.0`。
  `v4.2.0` / `v4.3.0` / `v4.4.0` / `v4.5.0` / `v4.6.0` / `v4.7.0` /
  `v4.8.0` / `v4.9.0`のソースで欠落を確認した。各旧版の実行検査はしていない。

### §1.480の設計担当決定と実装 (2026-10-29)

設計担当ClaudeCodeは、Enterとdouble-clickだけを共通化し、gamepadのparkと拡張子付き
実Folderの差は出荷済み挙動として維持・§1.481へ分離すると決定した。
独立設計レビュー (GPT-6.1 Sol / xhigh) は、保留2点を変更範囲から外したこの設計を
実装可能とし、既存の受付副作用を単一境界へ集約する構造的修正であって症状パッチではないと確認した。

`app/collection_grid.rs::accept_grid_container_open(ctx,index)` に既存double-clickの順で
自動表示判定→auto時の既存park→Smartの専用ownerへ配送→通常Folderの履歴記録・評価解除・
既存の自動表示予約→`grid_physical_navigation`をまとめた。
Enterとdouble-clickはこのhelperへ渡す。待機・新しい製品状態・worker・回復機構は追加しない。

| 項目 | Enter修正後 | double-click修正後 | gamepad修正後 |
| --- | --- | --- | --- |
| Folder/ZIP/PDFの受付 | 共通helperへ1回 | 共通helperへ1回 | 既存コードのまま。helperを通らない |
| auto判定・park・Smart | helperの既存順 | helperの既存順 | 既存の差を維持 |
| 通常Folderの履歴・評価解除・予約 | 削除されていた3処理を復元 | 既存と同じ副作用・順 | 既存の拡張子判定を維持 |
| global search Folder drill-in | 既存どおり | 呼出側で既存例外を維持 | 既存どおり |
| 独立book open・stack・入力guard | helperより先の既存入口 | 同左。pointer由来のstack引数も維持 | 製品無差分 |
| ZIP/PDF effects | 従来の採用時に反映 | 従来の採用時に反映 | 従来どおり |
| 一覧記録 | 既存 `grid_physical_navigation` | 同左 | 同左 |

#### v4.1.0のEnterとの比較

- 履歴記録 `note_reading_history_open`、評価解除 `maybe_suppress_rating_filter_for_opened_container`、
  auto時の既存予約は、いずれもv4.1.0のEnterが持っていた処理であり、新機能ではない。
- v4.1.0は履歴→予約→評価解除、今回は現行double-clickに合わせ履歴→評価解除→予約。
  解除helperは設定・一覧を変更せず、予約はbool代入であり、どちらもload/一覧記録より前に
  同じ値が成立する。途中の非同期採用や待機はなく、handler-levelで受付後の値を検査する。
- v4.1.0の同じarmにあったfacet解除と `record_rating_view_nav_open` は、現在の
  FacetRouteとtypedな `GridVirtual` / `RatingSource` の採用責務へ移っているため復活しない。
  ZIP/PDFを受付時解除へ戻すこともない。
- 現行のSmart `StartupListIntent`、独立book open、一覧順snapshot等はv4.1.0後の仕組みだが、
  修正前のEnterにも既に接続されていた。今回それらの機能・配送・採用境界は変更しない。

#### 修正後の検証

検証担当はCodex root。ログは `target/ratingnav649-fix/`。
ビルド・テストには `MSBUILDDISABLENODEREUSE=1`。製品起動とcommitは行わない。
既存の14件は期待を緩めず、auto ONの全入口は直接ページ表示、OFFはページ一覧と厳密に検査する。
Enter/pointerの同helperへの1回の到達 (test専用thread-local counter)、Folderの既存帰路clear、
ZIPの採用前不変を加え、履歴からのFolder open/帰路とgamepadの拡張子付き実Folder維持も追加した。
Smartに消費されたdouble-clickの早期returnも維持する。独立レビューでこの制御フロー差を
P2として指摘されて修正し、Folder/ZIPの両方で同passのprimary/secondary releaseを使う回帰を追加した。
同じ入力が通常受付では実際にmenuを開くpositive controlを先に検査し、その後Smart受付では
要求だけが受理され、menu・通常Folder副作用・列の再取得へ進まないことを確認する。
フォローアップ独立レビューはACCEPT、新しいP1/P2なし。

2026-11-01 §1.680追補: 上記は共通入力列化前の実行記録。`611fdfb95`以降は通常openも
Smart openもactivation後の残りを消費するため、positiveはopenしない単クリックへ分けた。
最終passのprimary release→secondary press/releaseで対象indexのmenuが開くことは厳密に維持し、
通常double-clickのnavあり／受付1回／menuなしと、Smartのnavなし／受付1回／menuなし・
通常副作用不変を検査する。製品コードは変更しない。原因・独立レビュー・再検証の記録は
`next-release-backlog.md` §1.680「ratingnav649 の positive control と共通入力列の整合」を参照。

| コマンド・条件 | 結果 | ログ |
| --- | --- | --- |
| `cargo fmt` (引数なし) | 成功 / 0 | tool出力 |
| `cargo nextest run -p mimageviewer --lib -E 'test(/ratingnav649/)' --no-fail-fast --success-output immediate --failure-output immediate` | 最終17/17成功 / 0、2.011秒 | `focused-ratingnav-final.log` |
| `.\scripts\test-focused.ps1` | 共有pathの `app.rs` と文書を検出、テストを走らせずexit 2 | `test-focused-final.log` |
| `.\scripts\test-lib-full.ps1` | 14,888/14,888成功・既存ignored 65件 / 0、524.883秒 | `test-lib-full.log` / 下記台帳 |
| `cargo fmt --check` / `git diff --check` | ともに成功 / 0 | `fmt-check.log` / tool出力 |
| `cargo build --profile dev-runtime -p turbojpeg-sys` (`CARGO_BUILD_JOBS=1`) | coldなネイティブ依存準備、成功 / 0、2分35秒 | `dev-native-prerequisite.log` |
| `.\scripts\build-dev.ps1 -PreserveRuntime` | 通常featureのcore/remote/EPUB workerとDLLを作成、成功 / 0。VCRT/PE監査 runtime=4 / pe=3 成功、起動なし | `build-dev.log` |

最初の焦点検証16件も16/16成功 (2.302秒、`focused-ratingnav.log`)。
その後、上記P2の修正と回帰追加により最終17件を再検証した。

lib全件のrunは `target/test-lib-full/runs/20261029T121511774Z-61d3f033/`、
成功receiptは `target/test-lib-full/a3f9eed91078c47dfdb284e37972f930785da6dd1593e88a08eb387f5463eab7.json`。
一覧順移動・評価フィルタ・自動表示・double-click・gamepad・Smart/Collection/Rating・
既存のdetached/headless入力回帰を含むlib全件を通し、レビュー側はこの結果を再利用する。
workspace/vendor/doctestのfull gateと、実UI/実ゲームパッドの操作は今回行っていない。
確認用buildは既存の方針に従い準備し、エージェントからは起動しない。

同じ全件runのJUnitから関連名を抽出した `target/ratingnav649-fix/related-counts.json` では、
一覧順67件、評価filter/membership/suppression 118件、auto表示34件、double-click/reclick 77件、
gamepad 143件が成功、失敗/skipは各0。分類には重複があり、別の再実行ではない。

変更ファイルは製品の `src/app.rs` / `src/app/collection_grid.rs` / `src/ui_main.rs`、
回帰の `src/app/list_order_ratingnav649_tests.rs`、本書と `docs/next-release-backlog.md` /
`docs/detached-rework-plan.md`。gamepad製品コード・keymap・設定形式・依存・build/test scriptは無差分。

確認用バイナリは `target/dev-runtime/mimageviewer-core.exe`。通常featureで、portableではない。
ユーザーが確認する場合のコマンド (エージェント未実行):

```powershell
Start-Process -FilePath .\target\dev-runtime\mimageviewer-core.exe
```

引数なしでは実利用中の `%APPDATA%\mimageviewer` を使い、設定・データを更新し得る。
single-instance mutexを共有するため、先にインストール版・tray常駐版を終了する。
確認対象は、画像だけの通常FolderをEnter/double-clickで開く際のauto ONで直接ページ表示、
OFFでページ一覧、★5絞り込みからの一覧順A/C移動と親での条件復元。
今回の作業は非対話検証のみで、起動・実入力・commitを行っていない。
