# §1.936 複数ウィンドウで、直下にページが無い書庫を一覧から開いたときの行き先 — 設計

- 状態: 設計 r1 (2026-11-29、設計担当 ClaudeCode Opus 5.5)。v5.10.0 に収録予定 (利用者決定 2026-11-29)。
- 正本のバックログ: [next-release-backlog.md](next-release-backlog.md) §1.936
- 関連: [virtual-folders.md](virtual-folders.md) (§1.675/§1.676 S1〜S3、§2.3 自動 1 ページ目フルスクリーン)、
  [detached-rework-plan.md](detached-rework-plan.md) §2 (憲法) と §11 (リワーク外からの変更記録)

## 1. 症状と観測の出どころ

観測者はサブ PC の Claude (公開済み v5.9.0 ポータブル、2026-11-29、記録は
`C:\home\mimageviewer-subpc\zipmulti\results\notes.md`)。報告は 5ch >>928。

- 複数ウィンドウモード (M1) で、一覧から ZIP をダブルクリック / Enter で開く。
  collapse 後の直下に画像が無い ZIP (直下に複数フォルダ・1 つのフォルダの中に複数フォルダ・2 段・
  Shift-JIS 名・ZIP の中の ZIP) は、ログ上で別窓が作られ約 0.12 秒後に `keep_alive_cleanup` で閉じた。
  通知は写真に写っていない。メインの一覧は親フォルダのまま。
- 同じ M1 でも、起動引数 (S) と起動中への受け渡し (R) では、メインの一覧が ZIP の中のフォルダ一覧になり、
  そこから各フォルダを別窓で読めた。
- フル機能 (M2: ページを表示 / M3: ページ一覧を表示) では、どの開き方でもメインの一覧が ZIP の中の
  フォルダ一覧になった。
- 直下に画像とフォルダがある ZIP (04) は、M1 でも M2 でも直下の画像 1/1 で開いた (§7)。

## 2. 原因 (コードから)

1. `src/zip_tree.rs` `collapse_redundant` は「画像 0・子フォルダ 1」の間だけ降りる。複数フォルダの
   ZIP は、collapse 後の階層が `ZipDir` だけになる。
2. 複数ウィンドウでは `Settings::effective_auto_fullscreen_zip_pdf` が常に true。一覧から開く書庫は
   `detached_grid_item_open_plan` → `execute_detached_grid_item_open_plan_with_admission` の
   `Descriptor` (ZIP/PDF) または `ConvertibleArchiveCandidate` (RAR/7z/LZH 等。main が probe / 変換を
   持ち、読める ZIP が決まった時点で detached の `Zip` descriptor context を作る) を通る。
   どちらも `start_active_detached_book_context_with_start` が**列挙より先に**別窓 (RootBook) を作る。
3. 別窓の context で列挙が終わると、`open_deferred_fullscreen_after_enumerate` が先頭ページを探す。
   `find_fullscreen_nav_target_filtered` は `ZipDir` を対象にしないので `NoPlayableItem`。
4. `handle_deferred_fs_open_outcome(NoPlayableItem)` → `terminate_active_detached_open_before_viewport
   ("deferred_open_no_playable_item")` が、通知なしに別窓を閉じる。
5. 複数ウィンドウのメイン一覧は、一覧から開いた書庫の中へ入らない (本は常に別窓、という契約)。
   したがって一覧からは中を見る手段が無い。

起動引数の経路 (`src/app/startup_ops.rs`) はメインの context で書庫を開き、列挙後に開けるページが
無ければ一覧に留まる (main での `NoPlayableItem` は terminate が何もせず、一覧が残る)。

既存の設計との関係: §1.675 S3 は、**main が既に書庫の中にいるとき**の `ZipDir` について、
「直下ページがある階層 = 本候補 → 独立ビューア、直下ページが無い階層 (子本だけの分岐) → main の一覧移動」
と決めている (`activate_main_zipdir_with_admission` の `book_candidate` = `!node.images.is_empty()`)。
**書庫そのもの (root) を物理一覧から開く入口には、この「子本だけの分岐は main の一覧移動」が無い**。
これが §1.936 の構造上の欠け。分類に列挙が要るため、root では判定が別窓を作った後になる。

## 3. 守るもの (変えない挙動)

- 直下 (collapse 後) にページがある書庫を複数ウィンドウで一覧から開くと、今までどおり別窓で開き、
  メインの一覧は親のまま (単一フォルダの ZIP 02、直下に画像がある ZIP 04 を含む)。別窓を作る時点も
  変えない (列挙より先に作り、キャッシュ済み PDF のすぐの表示などリリース済みの速さを保つ)。
- フル機能モード (M2 / M3) の挙動は一切変えない。
- 起動引数・起動中への受け渡し・F12・ブックマーク・履歴・コレクションの「続きから」・Ctrl+↑↓ の本またぎ・
  書庫の中の `ZipDir` (§1.675 S3) の挙動は変えない。
- 一覧から開いた本の別窓の中身 (ページ構成・続きから・★) は変えない。

## 4. 検討した案

| 案 | 内容 | 判断 |
| --- | --- | --- |
| A | 別窓の context で列挙した後、root が「直下ページなし」なら、一覧から開いた要求を **main の一覧移動へ返す** (起動引数の経路と同じ結果)。準備中の別窓は既存の終了処理で閉じる | **採用** |
| B | 複数ウィンドウの書庫も、フォルダ (`FolderCandidate`) と同じく main が先に列挙して分類し、本と確定してから別窓へ移す | 不採用。すべての書庫の open が「列挙を待ってから窓を作る」に変わり、別窓の出る時点が遅れる (リリース済みの挙動の退行)。ZIP の列挙結果・PDF・パスワード・変換の状態を context 間で移す仕組みも新しく要り、状態の組み合わせが大きく増える |
| C | 閉じるときに通知を出すだけ | 不採用 (単独では)。中を見る手段が無いままで、報告の用途 (複数話入りの ZIP を読む) に届かない。A でも「本候補なのに表示ページが 0」の場合の終了には通知を足す (§5.4) |
| D | 別窓の中で ZIP のフォルダ一覧を見せる | 不採用。複数ウィンドウの別窓は一覧を持たない設計で、一覧を足すのは新しい表示モードの追加になる |

A は「判定の時点」が別窓の作成より後になる。これは避けない: 分類には列挙が要り、列挙を先にするのは
B の退行になるため。代わりに、**判定の結果を、一覧から開いた要求そのものの終端として型で表し**、
main がそれを既存の main の一覧移動で受け取る。新しい待ち状態・再試行・時間窓は作らない。

### 状態の組み合わせを減らす検討 (CLAUDE.md「設計の簡素化」)

- 行き先の決定は 1 か所 (`open_deferred_fullscreen_after_enumerate` の既存の終端) だけで行う。
  別窓を作る前の段 (plan・変換・cache 確認) には新しい分岐を足さない。
- 返す先の照合は、既存の `MainListNavigation` と `main_list_navigation_is_current` を使う
  (フォルダの `GridFolderCandidate` が混在フォルダで main へ戻るときと同じ所有の考え方)。
  main が既に別の場所へ移っていれば、main を動かさず通知して閉じる。追いかける・やり直す仕組みは作らない。
- main は列挙結果を別窓から受け取らず、**既存の main の書庫一覧の開き方で開き直す** (列挙をもう一度行う)。
  context 間で ZIP ツリーを移す仕組みを作らないため。ZIP は中央ディレクトリの再読込、変換書庫は
  変換キャッシュが当たるので、費用は小さい。
- 準備中の別窓は、既存の `terminate_active_detached_open_before_viewport` (または同じ所有の既存の
  shell 取消) で閉じる。閉じる専用の処理は作らない。

## 5. 設計 (案 A)

### 5.1 判定の述語

一覧から開いた RootBook の要求で、別窓の context の列挙後に開くページが見つからない
(`NoPlayableItem`) とき、次で分ける。

- **一覧へ (ListInMain)**: その書庫が ZIP ツリーを持ち (`zip_nav` が今の書庫の木)、collapse 後の root
  ノードに直下のページが無い (`node.images.is_empty()`)。§1.675 S3 の本候補判定と同じ述語を root に
  当てたもの。子フォルダ・入れ子書庫の有無は問わない (空の ZIP もフル機能モードと同じく一覧になる)。
- **終了 + 通知 (Terminal)**: それ以外 (直下ページはあるが本の構成・表示の制限で 0 ページ、PDF/EPUB
  の 0 ページ等)。今の通知なしの終了に、通知「この本には表示できるページがありません」(文言は
  既存の `finalize_archive_book_open_outcome` の言い回しに揃える) を足す。

`images` に動画など何が入るか、直読み RAR が ZIP ツリーを持つかは、実装担当がコードで確かめる。
述語は「§1.675 S3 と同じ」を守り、root 用の別の述語を作らない (共通の helper にする)。

### 5.2 要求の形

- 一覧から開く書庫の plan (`Descriptor` の Zip/Pdf RootBook と、`ConvertibleArchiveCandidate` の
  RootBook) を作る時点 (main context) で、`MainListNavigation` を 1 つ捕捉し、その要求の既存の owner に
  載せる (Descriptor 経路は別窓へ渡す既存の開く要求、変換経路は `DetachedGridArchiveOpenRequestOwner`
  から detached `Zip` context への受け渡し)。**App や bundle に新しい detached 用の bool / Option を
  足さない** (憲法 3)。置き場所は、要求の寿命と一致する既存の型 (例: 別窓の context の
  `DeferredFsReopen` / `DeferredFsTarget` の RootBook 用の値) に typed に持たせる。実装担当は既存の型の
  どれが要求の寿命と一致するかを確かめ、合わなければ実装前に設計担当へ返す。
- 捕捉は、full-feature モードで同じ書庫を一覧から開いたときに main が作る navigation と同じ値にする
  (履歴・検索結果・スマートフォルダ・コレクションからの帰り道が full-feature と同じになるように)。
- 別窓の context は `NoPlayableItem` を §5.1 で分け、ListInMain なら捕捉した navigation を持つ型付きの
  終端を、**既存の poll / outcome の seam** で main へ返す。返し方 (戻り値・既存の context 間の配送) は
  実装担当がコードで選ぶ。新しい queue や時間窓は作らない。

### 5.3 main での受け取り

1. 準備中の別窓を既存の終了処理で閉じる (理由の文字列は新しくする。例
   `deferred_open_root_list_in_main`)。兄弟の別窓・ほかの context には触れない。
2. `main_list_navigation_is_current(&navigation)` と、ローカル操作の可否 (`remote_session_blocks_local_control`、
   `document_open_modal_admission_blocked` など一覧から開く入口と同じ admission) を確かめる。
   - 満たす → 既存の main の書庫を開く経路 (full-feature モードの一覧からの open と同じ pipeline) で、
     **一覧の意図 (`StartupListIntent::ExplicitList` 相当、auto fullscreen の予約なし)** で開く。
     結果は起動引数の経路 (M1-S-01) と同じく、メインの一覧が書庫の中の collapse 後の階層になる。
     そこから `ZipDir` を開くと §1.675 S3 で別窓 (M1-S-01-c と同じ)。
   - 満たさない (main が既に移った・Remote 中・モーダル中) → main は動かさず、ログと通知
     「書庫の中のフォルダ一覧を開けませんでした。もう一度開いてください」(文言は実装時に既存に揃える)。
3. 閲覧履歴・アドレス・選択・★フィルタの一時解除などの副作用は、full-feature モードで同じ書庫を
   一覧から開いたときと同じにする。別窓の open で既に記録した分が二重にならないか、実装担当が確かめる。

### 5.4 本候補なのに表示ページが 0 の場合

§5.1 の Terminal。別窓は今までどおり閉じ、通知を出す。main の一覧は動かさない
(§1.675 S3 の「表示ページなしは通知して初回 open を終了」と同じ)。

### 5.5 形式ごとの扱い

| 形式 | 扱い |
| --- | --- |
| ZIP / CBZ | §5.1 の述語で ListInMain / Terminal |
| RAR / 7z / LZH (変換) | main が変換を持ち、変換後の ZIP を detached `Zip` context で列挙するので、ZIP と同じ終端に合流する。main の開き直しは変換キャッシュに当たる |
| 直読み RAR | ZIP ツリーを持てば ZIP と同じ。持たなければ Terminal。実装担当が確かめる |
| PDF / EPUB | ツリーが無い。0 ページなら Terminal (通知あり)。それ以外は変更なし |

### 5.6 対象外の入口

F12・ブックマーク・履歴・Ctrl+↑↓ の本またぎ・起動引数・受け渡し・コレクションの続きからなど、一覧から
開く以外で RootBook を作る入口は、捕捉した navigation を持たない。これらの `NoPlayableItem` は今までどおり
終了し、§5.4 の通知だけが増える (main で開いていて終了しない場合は通知しない)。

## 6. テスト

- 状態遷移: 一覧から開く要求の終端 (Opened / ListInMain / Terminal) と、ListInMain の受け取りで
  `main_list_navigation_is_current` が偽になる場合 (main が移った) の main 不変。
- handler-level (複数ウィンドウ、一覧から Enter / ダブルクリック):
  - 直下が `ZipDir` だけの ZIP → 別窓は閉じ、メインの一覧が書庫の root の `ZipDir` 一覧。通知なし。
  - 入れ子 ZIP (直下が `vol1.zip`・`vol2.zip`) → 同上。
  - 単一フォルダの ZIP → 今までどおり別窓でページ。メインは親のまま。
  - 直下に画像がある ZIP (画像 + フォルダ) → 今までどおり別窓で直下の画像。メインは親のまま。
  - 変換書庫 (cache hit で足りる) の直下が `ZipDir` だけ → ZIP と同じ。
  - 本候補なのに表示ページ 0 → 別窓は閉じ、通知あり、メインは親のまま。
  - ListInMain の前に main が別のフォルダへ移った → main は移った先のまま、通知あり。
- 兄弟 context 不変: 別の別窓が開いている状態で上の ListInMain を起こし、その別窓の items・session・
  window state が変わらないこと。
- フル機能モードの既存テストが変わらないこと。

## 7. 副次の「直下に画像 1 枚とフォルダ」(ZIP 04) — 本項目の対象外

M1 で 04 を開くと別窓が直下の画像 1/1 だけで開き、フォルダ A・B には一覧から届かない。
しかし M2 (フル機能 + ページを表示) でも同じく直下の 1/1 で開いており、§1.675 S1 の「直下ページがあれば
それを本として開く」というリリース済みの規則どおり。§5.1 の述語は「直下ページなし」だけを一覧へ返すので、
04 は変わらない。04 で A・B に届くようにするには、「直下ページとフォルダが混ざる書庫」の分類を変える
必要があり、リリース済みの挙動 (直下の画像を開く) の変更になる。**別の項目に分け、変えるかどうかは
利用者に相談する** (統括へ報告)。

## 8. 凍結ルール (detached リワーク) との関係

- 触れる範囲: 一覧から開く RootBook の plan に navigation を載せる、別窓の context の `NoPlayableItem`
  の分類、main での受け取り、既存の終了処理の呼び出し。detached の述語・viewport の生成と配送・
  窓の寿命の遷移・placement・HWND・context の取り付けと bundle の構造は変えない。
- 主張: 本修正は、§1.675 S3 で書庫の中の `ZipDir` に決めた「子本だけの分岐は main の一覧移動」を、
  書庫の root を開く入口にも同じ述語で与える**行き先の決定の構造的修正**であり、guard / delay / retry /
  追加 repaint / 一括 reset / silent fallback による症状パッチではない。BA 番号に当たる壊れた前提は無い
  (詳細は独立レビューの記録と §11 に残す)。

## 9. 文書の更新

- [virtual-folders.md](virtual-folders.md) §1.675 の段落と §2.3 に、複数ウィンドウで root に直下ページが
  無い書庫を一覧から開いたときの行き先を追記。
- マニュアル: 複数ウィンドウの本の開き方の記述を確かめ、複数フォルダの書庫ではメインの一覧が書庫の
  中のフォルダ一覧になることを、実装用語を使わずに書く。
- [detached-rework-plan.md](detached-rework-plan.md) §11 に変更記録と合意を記録。

## 10. レビュー記録

(設計レビュー・実装レビューの判定と、凍結ルールへの合意をここに記録する)
