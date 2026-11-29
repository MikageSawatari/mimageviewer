# §1.936 複数ウィンドウで、直下にページが無い書庫を一覧から開いたときの行き先 — 設計

- 状態: 設計 r4 = 独立設計レビュー ACCEPT (2026-11-29、設計担当 ClaudeCode Opus 5.5。r1 = 4312a0a8b、r2 = a501273ff、r3 = 5f130cc3c への独立レビューの指摘を反映)。v5.10.0 に収録予定 (利用者決定 2026-11-29)。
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
- 例外として変える点は 1 つ: 初回の別窓 open が「表示できるページが 0」で実際に終了したとき、今の
  通知なしの終了に通知を足す (§5.4)。PDF / EPUB や一覧から開く以外の入口でも、初回の別窓 open が実際に
  終了した場合に限り同じ通知が出る。

## 4. 検討した案

| 案 | 内容 | 判断 |
| --- | --- | --- |
| A | 一覧から開いた ZIP 系の RootBook を今までどおり別窓の context で列挙し、**ZIP の木を取り付けた直後**に root が「直下ページなし」なら、一覧から開いた要求を **main の一覧移動へ返す** (起動引数の経路と同じ結果)。準備中の別窓は既存の lease 単位の取消で閉じる | **採用** |
| B | フォルダの `FolderCandidate` と同じく、main が先に列挙して分類し、本と確定してから本の context を作る (PDF を含むすべての書庫) | 不採用。PDF のキャッシュ済みページのすぐの表示 (`peek_pdf_meta_cache`) やパスワードの状態を context 間で移す必要が出る |
| B′ | loading shell は今までどおりすぐ作り、ZIP 系だけ main-owned worker で `PreparedZipEnumeration` を作って分類し、完成した列挙結果を一度だけ行き先 (本の context か main) へ渡す。PDF/EPUB は現行のまま | 不採用 (比較の結果)。下記 |
| C | 閉じるときに通知を出すだけ | 不採用 (単独では)。中を見る手段が無いままで、報告の用途に届かない |
| D | 別窓の中で書庫のフォルダ一覧を見せる | 不採用。別窓は一覧を持たない設計で、新しい表示モードの追加になる |

B′ と A の比較 (独立設計レビュー r1 の P2 指摘で追加):

- B′ の利点: 判定が main の段で起きるので、context の外への配送 (§5.3) が要らない。list の場合に列挙を
  やり直さない。
- B′ の費用: (1) **直下にページがある本 (大半の open) の経路が変わる**。本の context の作成が列挙の後へ
  移り、ZIP の列挙・木の取り付け・続きから・構成待ちが、今の「別窓の context の中で列挙する」経路から
  「main が列挙して渡す」経路へ移る。§3 で守る経路そのものを作り直すことになる。(2) RootBook だけ
  main-owned 列挙、BookScope (§1.675 S3) と変換後の Zip descriptor は別窓の context の列挙、という
  2 本立てになり、ZIP 系の detached open の組み合わせが増える。(3) main-owned 列挙は main list request
  ではない (本の open を main の移動で取り消さないため) ので、§5.2 の「一覧へ返す権限」の失効は B′ でも
  同じく要る。
- A の費用: list の場合だけ main で列挙をやり直す (中央ディレクトリの再読込。変換書庫は変換キャッシュに
  当たる)。context の外への配送を 1 つ型付きで足す (§5.3)。
- 結論: 変わるのが「直下ページなし」の終端だけで済む A を採る。リリース済みの本の経路を作り直す B′ は、
  今回の欠け (root の行き先の決定が無い) に対して範囲が広すぎる。

### 状態の組み合わせを減らす検討 (CLAUDE.md「設計の簡素化」)

- 行き先の決定は 1 か所 (ZIP の木を別窓の context に取り付けた直後) だけで行う。述語は木だけで決まるので、
  構成の読み込み・hydration・入れ子の変換提案を待たずに決まる。したがって、構成待ちや変換提案の途中から
  一覧へ返す経路は作らない (r1 の P2「hydration・構成待ちからの合流」と P2「入れ子の変換提案」を、
  決定の時点を前へ寄せることで消す)。
- 対象を ZIP 系 (ZIP / CBZ / 直読み RAR / 変換後の ZIP) の RootBook に絞る。PDF / EPUB は一覧へ返す
  ことが無いので、新しい要求を持たせない。
- main へ返す権限は、捕捉した表示元の照合と、既存の「main の未採用の一覧要求」の照会 (§5.3) で失効させる。新しい世代は足さない。追いかける・やり直す・待つ仕組みは作らない。
  失効していれば main を動かさず通知して終わる。
- main は列挙結果を別窓から受け取らず、既存の main の書庫を開く経路で開き直す。
- 準備中の別窓は、main が受け取ってから既存の `cancel_detached_loading_shell_from_main` で閉じる (フォルダの
  `GridFolderCandidate` の混在時と同じ順序)。閉じる専用の処理は作らない。

## 5. 設計 (案 A、r4)

### 5.1 判定の述語と判定の時点

- 時点: 一覧から開いた ZIP 系の RootBook の別窓の context で、列挙が終わり ZIP の木 (`zip_nav`) を
  取り付けた直後。`finish_installed_zip_first_display` で `DeferredFsReopen` を取り出す前
  (入れ子の RAR/7z/LZH の変換提案、構成の読み込み、hydration より前)。レビュー r2 で確かめた接点:
  `install_prepared_zip_grid` が `install_loading_items_inner` から戻った直後、`adopt_archive_recipe` より前
  (src/app.rs:42605 付近)。この時点で `zip_nav` は採用済みで、`fs_nav_after_pdf_enumerate` はまだ取り出されて
  いない。plain ZIP / CBZ・直読み RAR・変換後の ZIP・入れ子変換キャッシュ付き ZIP はすべてこの採用点に合流する
  ので、判定を形式ごとに複製しない。
- 入れ子変換キャッシュ付き ZIP は、deferred を作る前に `open_archive_via_cache` へ再入し、その後 deferred を
  作り直す (src/app.rs:41830・41879 付近)。**権限はこの再入を越えて最終の deferred へ明示的に渡す** (既存の
  コードは自動では保持しない)。
- 述語: collapse 後の root ノードに直下のページが無い (`node.images.is_empty()`)。§1.675 S3 の
  `activate_main_zipdir_with_admission` の `book_candidate` と同じ述語で、共通の helper にする
  (root 用の別の述語を作らない)。子フォルダ・入れ子書庫の有無は問わない (空の ZIP もフル機能モードと同じく
  一覧になる)。直読み RAR も `PreparedZipEnumeration::prepare` に合流して ZIP の木を持つ (レビュー r1 で確認)。
- 述語が真 → **ListInMain** (§5.3)。偽 → 今までどおり先頭ページ・続きから・構成へ進む。その後
  `NoPlayableItem` になった場合 (直下ページはあるが構成・表示の制限で 0 ページ) は §5.4。

### 5.2 要求の形 (一覧へ返す権限)

一覧から開く ZIP 系の RootBook の plan を受理した時点 (main context、admission の後) で、
**`RootListAuthority`** (名前は実装で決める) を 1 つ作る。中身:

1. main で同じ書庫を full-feature モードの一覧から開くときに使う既存の出所と副作用の値
   (`MainGridArchiveTransitionIntent` / `GridVirtualOpenIntent` 相当。履歴・検索結果・スマートフォルダ・
   コレクション・★フィルタの一時解除・閲覧履歴の帰り道)。
2. 表示元の照合: 既存の `MainListNavigation` の source proof に相当する値。ただし
   `capture_main_list_navigation` は `select_after_load.take()` で main を変えるので、**main を変えない
   捕捉**にする (別窓で本が正常に開いた場合も main は不変、§3)。
3. (r3 で削除) r2 の「main の受理の世代」は採らない。レビュー r2 の P1 のとおり、
   `retire_replaced_main_list_requests_with_startup_intent` は main の移動の受理を全部は通らない
   (Ctrl+↑↓ の `start_folder_nav`、書庫の中の `accept_zip_level_navigation`、★固定の有効化・解除、
   既知パスの PDF の直開き) うえ、Continuation や Refresh でも呼ばれる。新しい世代を足して入口を全部つなぐ
   代わりに、消費時に**既存の読み取り専用の一覧表** `main_list_request_blocks_grid_list_order()`
   (main の未採用の一覧要求の全種類を `MainListRequestKind::ALL` で見る照会) を使う (§5.3 の 3)。
   新しい状態は足さない。

運び方 (憲法 3: App・bundle に新しい detached 用の bool / Option を足さない):

- 変換前 (RAR 等): `DetachedGridArchiveOpenRequestOwner` に持たせる。この owner は Zip descriptor への
  引き継ぎで失効するので、引き継ぎで権限を次へ移し、旧 request sequence を引き継ぎ後に照合しない。
- 別窓の context の中: `DeferredFsReopen.target` の専用 variant (例 `DeferredFsTarget::RootGridOpen(authority)`)。
  resume・`FirstInBook`・`from_explicit_open` などの扱いは従来の `None` と同じにする。
- ZIP 系以外 (PDF / EPUB) と、一覧から開く以外の入口 (§5.6) は、この variant を作らない。

### 5.3 main への配送と受け取り

r1 の P2: 別窓の context の poll は `with_active_viewer_context` の中 (履歴抑止中、
`main_folder_history_available()` が偽) で動くので、その中で main の照合・移動はできない。

r4 (レビュー r2・r3 の P2): 判定の時点で別窓を閉じると、(i) 表示済みの shell は同じ pass の
`keep_fullscreen_viewport_alive` (src/app.rs:72435 付近) の中で session 終了 → runtime 削除まで進み
(src/ui_fullscreen.rs:28549、src/app.rs:4099)、(ii) 同じ pass に届いている shell の X / Escape は、その
viewport callback の中 (src/ui_fullscreen.rs:28439・28517) で読まれるので、判定より後に裁定される。
そこで **判定の時点では別窓を閉じず、main が受け取ってから閉じる**。これはフォルダの `GridFolderCandidate`
が混在フォルダと分かったとき、main が `cancel_detached_loading_shell_from_main` で shell を閉じてから main の
移動へ戻すのと同じ順序で、新しい閉じ方を作らない。

1. 判定 (別窓の context、§5.1 の時点): `DeferredFsReopen` から権限を取り出し、その窓の
   `DetachedWindowRuntime` に**初回 open の終端** `ListInMain { authority, path }` を型付きで置く (憲法 3 が
   認める runtime / 状態 enum)。ListInMain の後の hydration・構成・先頭ページの処理は始めない
   (`install_prepared_zip_grid` から `MainListHydration` を返さない)。**別窓は閉じず、session は Preparing の
   まま**にする (loading shell の表示を続ける)。兄弟の窓・main には触れない。
2. 取消: 判定の後に同じ lease へ利用者の X / Escape・別の open による park や置換・Remote の失効が来たら、
   既存の取消がそのまま shell を閉じ、終端も捨てる (runtime の削除に頼らず、取消の処理で終端を明示的に
   捨てる。park は runtime を残す場合があるため)。同じ pass の X / Escape は `keep_fullscreen_viewport_alive`
   の中で裁定されるので、下の取り出しより必ず先になる。
3. 取り出し: `update_active_viewer_context` の closure が戻り、main が mount された後 (履歴抑止の外、
   src/app.rs:72458 付近) に、その窓の runtime から終端を 1 回だけ取り出す。取り出しの前に取消が裁定されて
   いれば終端は無い。shell が Preparing のまま残っていることを取り出しの条件にする (
   `detached_loading_lease_is_preparing` と同じ事実)。
4. 閉じる: 取り出した main が、既存の `cancel_detached_loading_shell_from_main(lease, "root_list_in_main")`
   で shell を閉じる (フォルダの混在時と同じ)。これは消費の条件を満たすかどうかに関係なく行う
   (一覧から開いた要求はここで終わる)。
5. 消費の条件: (a) 表示元の照合が今も真、(b) **main に受理済み・未採用の一覧要求が無い**、
   (c) 一覧から開く入口と同じローカル操作の可否 (`remote_session_blocks_local_control`、
   `document_open_modal_admission_blocked` など)。
   (b) は既存の読み取り専用の照会 `main_list_request_blocks_grid_list_order()` と
   `direct_navigation_scan_pending()` の論理和で判定する。既存の照会は ListOrder の用途のために
   `Pane` から `DirectNavigation` と `SnapshotEntryOpen` の grid 移動の走査 (`direct_navigation_scan_pending()`、
   src/app.rs:32113・38054) を除いているが、通常の main のフォルダ移動はこの走査を始めて採用まで元の一覧を
   保つ (src/app.rs:33569・33582・32127) ので、ここでは除けない (レビュー r3 の P1)。ListOrder 用の除外は
   変えない。共通の照会に用途を渡す形にするか、論理和の helper を 1 つ足すかは実装で決める (新しい状態は
   足さない)。実装担当は、レビュー r2 が挙げた入口 (Ctrl+↑↓ の `start_folder_nav`・書庫の中の
   `accept_zip_level_navigation`・★固定の有効化と解除・PDF の直開き) が、未採用の間は (b) で真になるか、
   同期で採用されて (a) を偽にするかを確かめる。どちらでもない入口があれば、実装前に設計担当へ返す。
   - 満たす → 権限の出所と副作用の値を使い、既存の main の書庫を開く経路 (full-feature モードの一覧からの
     open と同じ pipeline、変換書庫は変換キャッシュの経路) で、**一覧の意図 (`StartupListIntent::ExplicitList`
     相当、auto fullscreen の予約なし)** で開く。結果は起動引数の経路 (M1-S-01) と同じく、メインの一覧が
     書庫の中の collapse 後の階層になる。入れ子の RAR 等の変換提案は、main の既存の経路がそのまま出す。
   - 満たさない → main は動かさず、ログと通知 (例「書庫の中のフォルダ一覧を開けませんでした。もう一度
     開いてください」、文言は実装時に既存に揃える)。待ち状態や再実行は作らない。
6. 閲覧履歴・アドレス・選択・★フィルタの一時解除などは、full-feature モードで同じ書庫を一覧から開いた
   ときと同じ結果にする。別窓の open の受理で既に記録したものが二重にならないかを実装担当が確かめる。

### 5.4 本候補なのに表示ページが 0 の場合

直下ページはあるが、本の構成・表示の制限で表示できるページが 0 → 今までどおり `NoPlayableItem` で別窓を
閉じ、通知「この本には表示できるページがありません」(既存の `finalize_archive_book_open_outcome` の言い回しに
揃える) を足す。通知は **`terminate_active_detached_open_before_viewport` が実際に初回の別窓 open を終了した
とき (true を返したとき) だけ**出す。main で開いていて終了しない場合 (起動引数の経路など) は出さない。
main の一覧は動かさない (§1.675 S3 の「表示ページなしは通知して初回 open を終了」と同じ)。

### 5.5 形式ごとの扱い

| 形式 | 扱い |
| --- | --- |
| ZIP / CBZ | §5.1 の述語で ListInMain / 従来どおり |
| 直読み RAR | ZIP の木を持つので ZIP と同じ |
| RAR / 7z / LZH (変換) | main が probe / 変換を持ち、権限は `DetachedGridArchiveOpenRequestOwner` → 変換後の Zip descriptor の context へ移る。その後は ZIP と同じ。main の開き直しは変換キャッシュに当たる。変換の取消・失敗は既存の owner の終了だけ (権限も一緒に消える) |
| ZIP の中に RAR 等を含む ZIP | root に直下ページが無ければ、変換提案より前に ListInMain。main の開き直しで main の既存の変換提案が出る (full-feature と同じ)。root に直下ページがあれば従来どおり |
| PDF / EPUB | 権限を持たない。0 ページなら §5.4 の通知 + 終了。それ以外は変更なし (パスワード PDF も従来どおり) |

### 5.6 対象外の入口

F12・ブックマーク・履歴・Ctrl+↑↓ の本またぎ・起動引数・受け渡し・コレクションの続きから・書庫の中の
`ZipDir` (§1.675 S3 の BookScope) など、一覧から開く以外で別窓の本を作る入口は権限を持たない。挙動は
変わらない (§5.4 の通知だけが、実際に初回の別窓 open を終了したときに増える)。

### 5.7 要求の寿命 (r1 の質問 4)

| 経路 | 扱い |
| --- | --- |
| plan の受理 | main で 1 回だけ権限を作り、ZIP 系 RootBook の要求だけへ渡す |
| 変換 (RAR 等) | `DetachedGridArchiveOpenRequestOwner` が持ち、Zip descriptor への引き継ぎで移す。取消・失敗は owner と一緒に消える |
| 列挙中の X / Escape | 既存の lease 単位の取消で context ごと破棄 (権限は `DeferredFsReopen` と一緒に消える) |
| 判定の後・取り出しの前の X / Escape | 判定では shell を閉じないので、同じ pass の `keep_fullscreen_viewport_alive` の中で既存の取消が裁定され、終端も捨てる。取り出しは closure の後 |
| 2 件目の一覧 open・別窓の切り替え | 旧 context の取消・park・置換の処理で旧窓の終端を捨てる (park は runtime を残す場合があるので削除に頼らない)。新しい open は新しい権限 |
| Remote | 取得時の既存の失効処理で shell と終端を捨てる。消費時にも admission を確かめる |
| モーダル | 消費できなければ通知して終わる。待たない |
| main の移動 | 採用済みは表示元の照合で、受理済み・未採用は §5.3 の 5 (b) で失効 (どちらも shell は閉じ、通知) |
| 兄弟の別窓 | lease / window_id を指定して閉じ、兄弟の items・session・queue・世代を変えない |
| 列挙・変換のエラー | 一覧への終端を出さず既存の終了へ。追加の回復処理は作らない |
| worker を起動できず列挙を同期で終える既存の経路 (src/app.rs:42024・42050、closure の外) | まれな失敗の既存経路。終端は runtime に残り、次の pass の closure の後に同じ取り出しで扱われる。専用の配送は作らない |

## 6. テスト

- 状態遷移: 権限の寿命 (作成 → 変換 owner → Zip descriptor → `DeferredFsReopen` → runtime の終端 → 消費)。
  未採用の main の一覧要求がある場合・表示元が変わった場合の失効と main 不変。判定と X / Escape が同じ pass に来る
  場合 (実際の shell の入力経路を通し、引き渡しを捨てて main 不変) と、取消なしの場合 (closure の後に main が
  shell を閉じて一覧へ移る) の両方。main の `DirectNavigation` の走査中・★固定の grid 走査中に ListInMain が
  来る場合 (main はその移動のまま、shell は閉じ、通知)。
- handler-level (複数ウィンドウ、一覧から Enter / ダブルクリック / パッド決定の共通入口):
  - 直下が `ZipDir` だけの ZIP → 別窓は閉じ、メインの一覧が書庫の root の `ZipDir` 一覧。通知なし。
  - 1 つのフォルダの中に複数フォルダ → collapse 後の階層がメインの一覧。
  - 入れ子 ZIP (直下が `vol1.zip`・`vol2.zip`) → 同上。
  - 単一フォルダの ZIP → 今までどおり別窓でページ。メインは親のまま。
  - 直下に画像がある ZIP (画像 + フォルダ) → 今までどおり別窓で直下の画像。メインは親のまま。
  - 変換書庫の直下が `ZipDir` だけ → ZIP と同じ (cache hit と、変換を経る経路の両方を可能な範囲で)。
  - ZIP の中に RAR を含み直下ページなし → 別窓の変換提案は出ず、main の経路へ。
  - 本候補なのに表示ページ 0 → 別窓は閉じ、通知あり、メインは親のまま。
  - ListInMain の前に main が採用済みの移動をした / 受理済み・未採用の移動 (フォルダペインの走査中) を
    持っている → main はその移動のまま、通知あり。
  - 列挙中に X / Escape → main 不変、終端なし。
- 兄弟 context 不変: 別の別窓が開いている状態で ListInMain を起こし、その別窓の items・session・
  window state・queue が変わらないこと。
- フル機能モード・起動引数の経路の既存テストが変わらないこと。PDF の 0 ページの通知が、main で開いた
  場合に出ないこと。

## 7. 副次の「直下に画像 1 枚とフォルダ」(ZIP 04) — 本項目の対象外

M1 で 04 を開くと別窓が直下の画像 1/1 だけで開き、フォルダ A・B には一覧から届かない。
しかし M2 (フル機能 + ページを表示) でも同じく直下の 1/1 で開いており、§1.675 S1 の「直下ページがあれば
それを本として開く」というリリース済みの規則どおり。§5.1 の述語は「直下ページなし」だけを一覧へ返すので、
04 は変わらない。04 で A・B に届くようにするには、「直下ページとフォルダが混ざる書庫」の分類を変える
必要があり、リリース済みの挙動 (直下の画像を開く) の変更になる。**別の項目に分け、変えるかどうかは
利用者に相談する** (統括へ報告)。

## 8. 凍結ルール (detached リワーク) との関係

- 触れる範囲 (r4): 一覧から開く ZIP 系 RootBook の plan で権限を作る、変換 owner・`DeferredFsReopen`・
  入れ子変換キャッシュの再入で権限を運ぶ、別窓の context の木の取り付け直後の判定、
  `DetachedWindowRuntime` に置く型付きの初回 open の終端と、既存の取消 (X / Escape・park・置換・Remote) が
  それを捨てる処理、`update_active_viewer_context` の closure の後の取り出しと、既存の
  `cancel_detached_loading_shell_from_main` による shell の終了、main の消費の条件 (既存の照会の論理和)、
  初回の別窓 open が 0 ページで終了したときの通知。loading shell の入力処理 (X / Escape の裁定) の順序は
  変えない (判定で shell を閉じないことで、既存の順序のまま裁定が先になる)。detached の述語・viewport の
  生成と配送・窓の寿命の遷移・placement・HWND・context の取り付けと bundle の構造は変えない。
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

- 設計レビュー r1 (GPT-6.1 Sol / xhigh、read-only、新しいセッション `01a22522-d4ee-7cf0-8fcd-68b512fa7430`、対象 4312a0a8b): **REVISE**。
  原因分析と案 A の方向性には合意。指摘: P1 後から受理されたが未採用の main 移動を `MainListNavigation` の照合だけでは守れない /
  P2 main への配送を `with_active_viewer_context` の外で行う必要 / P2 ZIP 内の RAR 等の変換提案で要求が失われる /
  P2 B の棄却理由が FolderCandidate の実装と合わず、B′ との比較が要る。§7 を対象外とすることに同意。
  凍結ルールについてのレビュー担当の言葉:「案Aは症状パッチではなく、root open の行き先決定と要求の所有境界を補う構造的修正である、という§8の主張に合意します。」
  (この合意は r1 を実装可能な設計として承認することとは別、とも明記)。
- r2 の対応: P1 → §5.2 の main の受理の世代。P2 配送 → §5.3 (runtime の型付き終端、closure の外で 1 回だけ消費)。
  P2 変換提案 → §5.1 で判定の時点を木の取り付け直後 (変換提案・構成・hydration より前) に寄せる。P2 B′ → §4 に比較を追加し不採用の理由を記載。
- 設計レビュー r2 (同じセッションの続き、対象 a501273ff): **REVISE**。P1 提案した `retire_replaced_main_list_requests_with_startup_intent` は
  main の移動の受理を全部は通らない (Ctrl+↑↓・書庫の中の一覧移動・★固定・PDF の直開き) / P2 runtime の消失は取消を意味せず、
  正常な引き渡しでも同じ pass の teardown で runtime が消える。B′ の比較は十分、§7 対象外に同意。
  凍結ルールについてのレビュー担当の言葉:「r2の修正方針は症状パッチではなく、root openの行き先と要求の所有境界を補う構造的修正である、という主張に合意します。」
- r3 の対応: P1 → 世代をやめ、既存の読み取り専用の照会 `main_list_request_blocks_grid_list_order()` を消費の条件に使う (§5.2 の 3、§5.3 の 5)。
  P2 → 終端を `ListInMain` と `Cancelled(...)` に型で分け、poll の後・teardown の前に closure のローカル戻り値へ取り出し、closure の後で消費 (§5.3)。
  あわせて判定の接点 (`install_prepared_zip_grid`) と入れ子変換キャッシュの再入での権限の受け渡しを §5.1 に明記。
- 設計レビュー r3 (同じセッションの続き、対象 5f130cc3c): **REVISE**。P1 `main_list_request_blocks_grid_list_order()` は
  `Pane` から `direct_navigation_scan_pending()` (通常のフォルダ移動・★固定の grid 走査) を除いているので、未採用の要求の全件照会にならない /
  P2 「poll の後・keep-alive の前」の取り出しは、同じ pass の shell の X / Escape の裁定 (viewport callback の中) より前になる。
  元の open 自身が消費を恒常的に拒否させる経路は無く、対象の RootBook が passive のまま列挙される経路も無い、との確認あり。
  凍結ルールについてのレビュー担当の言葉:「私は、案Aがroot openの行き先決定と要求の所有境界を補う構造的修正であり、症状パッチではないという§8の主張に合意します。」
- r4 の対応: P1 → (b) を既存の照会と `direct_navigation_scan_pending()` の論理和に (§5.3 の 5)。
  P2 → 判定では shell を閉じず Preparing のまま、closure の後に main が終端を取り出して `cancel_detached_loading_shell_from_main` で閉じる
  (フォルダの混在時と同じ順序。同じ pass の X / Escape は既存の順序のまま先に裁定される)。§3 に 0 ページの通知の例外を明記。
- 設計レビュー r4 (同じセッションの続き、対象 33b47392a): **ACCEPT** (指摘なし)。Preparing の間は `active_detached_transition_outstanding()` が
  真なので producer が無くても shell は loading / holdover の分岐に留まり `keep_alive_cleanup` へ落ちないこと、取り出しは同じ pass の
  closure の後で到達でき終端が取り残されないこと、を確認。
  凍結ルールについてのレビュー担当の言葉:「私は、r4がroot openの行き先決定と要求の所有境界を補う構造的修正であり、症状パッチではないという§8の主張に合意します。入力順序やviewport生成を変更せず、既存の取消・mainへの復帰境界を利用する点も適切です。」
  設計担当 ClaudeCode も、本修正が行き先の決定と要求の所有境界の構造的修正であり、症状パッチではないことに同意する。

## §11 実装の記録

2026-11-29、`fix-936-zip-multi-root`、基点 `024a41782`。実装と回帰テストを追加。
依頼に従いコンパイル・cargo check/test/nextest/clippy・検証ビルド・アプリ起動は実施していない。
テストの実行結果は設計担当の共有 heavy-job runner による検証待ち。コミット・ブランチ変更は行っていない。

- 実装レビュー r1 (GPT-6.1 Sol / xhigh、read-only、新しいセッション `01a22582-d391-7a12-b25b-578c991e30ed`、対象 `024a41782..5981a60d7`): **REVISE**。
  P2 一般のダイアログ (環境設定など) の表示中にも消費して main を動かせる / P3 detached-rework-plan §11 の記録が未反映。
  r2 のテスト 4 件の修正は妥当 (`facet_navigation` は main 専用の App の状態で、兄弟の snapshot から除くのが正しい)。
  凍結ルールについてのレビュー担当の言葉:「この差分はroot openの行き先と権限の所有境界を補う構造的修正であり、guard／delay／retry／追加repaint／一括reset／silent fallbackによる症状パッチではありません。」
- 実装レビュー r2 (同じセッションの続き、対象 `5981a60d7..abc9b671f`): **ACCEPT WITH CHANGES**。P3 マニュアルの条件の書き方 (単一フォルダの書庫まで含むように読める) のみ。反映済み。
  レビュー担当の言葉:「凍結ルールへの合意は維持します。本修正は行き先と権限の所有境界を補う構造的修正であり、症状パッチではありません。」設計担当 ClaudeCode も同意し、検収する。
- 本体 lib 全件 (abc9b671f、既定・test-script) で 4 件が失敗。3 件は master 側の既知の失敗で、master の修正 (b91a14e01) をブランチへ取り込んだ (64e5fce73)。
  残る 1 件 `section1678_direct_independent_branch_zip_declares_initial_terminal` は関連 filter の外にあり、旧挙動 (準備中の窓が閉じる = §1.936 の症状) を期待していた。
  実装担当が 2 つの接頭辞の分岐だけを新しい契約 (閉じず Preparing、同じ lease に対象 ZIP の `ListInMain`) へ合わせた (`375710c69`、`wrapper/` の分岐は不変)。
  ほかに旧挙動を期待するテストが無いことも検索で確かめた。
- 実装レビュー r3 (同じセッションの続き、対象 `375710c69`): **ACCEPT** (指摘なし)。旧 assertion が守っていたのは §1.936 の場合だけで、
  直下ページのある本・内部の ZipDir の本・フル機能モードの検査は弱めていない。
  レビュー担当の言葉:「凍結ルールへの合意は維持します。今回は承認済みの構造的修正に合わせたテスト契約の更新であり、detachedテストの弱体化や症状パッチではありません。」

## 11.1 初回実装のファイルと接点（r1）

以下の行番号とキャッシュ再入の記述は r1 時点の記録。追加修正は §11.4 を参照。

| ファイル・関数 | 実装した内容 |
| --- | --- |
| `src/app/archive_root_list_fallback.rs:27` `capture_root_grid_list_authority` / `:67` `attach_root_grid_list_authority` | admission 後の ZIP 系 RootBook plan にだけ権限を作る。既存の main archive owner または共用の GridVirtualOpenIntent と、非破壊の MainListNavigation source proof を保持する |
| `src/app.rs:26422` `capture_main_list_navigation_read_only` | `select_after_load` を take せず source proof を捕捉。従来の破壊的 capture はこの共通処理の後で従来どおり take する |
| `src/app/collection_grid.rs:1621` `capture_grid_virtual_open_intent` | 通常の main ZIP/PDF 一覧 open と root 権限で出所・副作用の捕捉を共用する。捕捉時には ListOrder や suppression を変更しない |
| `src/app/archive_inner_book.rs` `DetachedZipTarget::RootGridOpen` / `activate_main_zipdir_with_admission` | RootBook の初回要求に型付き権限を載せる。ZipDir の book_candidate と root 分類は `archive_level_has_direct_pages` を共用する |
| `src/app.rs:71740` `execute_detached_grid_item_open_plan_with_admission` / `:72041` `open_converted_grid_archive_in_detached_context` | main で plan に権限を付ける。変換中は `DetachedGridArchiveOpenRequestOwner.target` が保持し、handoff 時は target を descriptor へ move する。旧 request sequence は main での消費には使わない |
| `src/app.rs:71073` `load_detached_book_descriptor` / `:41817` `load_zip_as_folder_with_root_grid_authority` | descriptor の権限を `DeferredFsTarget::RootGridOpen` へ移す。resume・FirstInBook・from_explicit_open は既存の None と同じ扱い |
| `src/ui_dialogs/archive_convert.rs:454` `open_archive_via_cache_with_root_grid_authority` / `:472` `open_archive_via_cache_owned_with_root_grid_authority` | 入れ子変換キャッシュへの再入でも権限を明示的に渡す。権限付きの初回 detached ZIP は proven backing を ZIP loader へ渡し、既存の cache source/address/recent/override の共通後処理へ合流する。権限なしの既存経路は従来の folder dispatcher を通る |
| `src/app.rs:42623` `install_prepared_zip_grid` / `:42662` 判定の呼出し、`src/app/archive_root_list_fallback.rs:100` `deliver_root_grid_list_terminal` | install_loading_items_inner の直後に判定する。ListInMain は hydration を返さず、構成・先頭表示・入れ子変換提案へ進まない。session は Preparing のまま |
| `src/app/detached_window_manager.rs:233` `DetachedInitialOpenTerminal` / `:257` runtime の terminal / `:328` delivery / `:339` take / `:349` discard / `:826` transition_state | 型付きの初回終端を窓の runtime が所有する。Closing/Parked/ParkedLive は終端を明示的に捨てる。App や bundle に新しい detached bool/Option は追加しない |
| `src/app.rs:67870` `cancel_detached_initial_open_for_lease` | X/Escape の既存取消で、同じ lease の終端を明示的に捨てる。Remote の既存 close-all と置換・park も runtime 遷移で捨てる |
| `src/app.rs:72348` `update_active_viewer_context` / `:72528` main での受取り、`src/app/archive_root_list_fallback.rs:134` blocker 照会 / `:140` `consume_root_grid_list_terminal` | closure が処理した lease だけを main mount 後に照合し、Preparing の終端を一度だけ take。既存 shell 取消で閉じてから、source proof・未採用 main 要求・ローカル admission を照合する。成功は既存 main pipeline の ExplicitList、失効はログ＋通知で終了 |
| `src/app.rs:44531` `handle_deferred_fs_open_outcome` の NoPlayableItem | terminate_active_detached_open_before_viewport が true の場合だけ 0 ページの通知を出す |
| `src/app/archive_inner_book_s3.rs` / `src/app/archive_root_list_fallback_tests.rs` | 既存 S3 fixture を再利用する子テスト module を追加。既存テストの削除・弱体化・期待値変更は行っていない |
| `docs/virtual-folders.md` | §1.675/§1.676 の段落と §2.3 に root の行き先・要求の所有・取消・0 ページ通知を追記 |

### 11.2 main 移動と副作用のソース照合

- `start_folder_nav` (`src/app.rs:62770`) は未採用中に `folder_nav_pending` を所有し、既存照会の GridTraversal で検出する。
- `accept_zip_level_navigation` (`src/app.rs:43349`) の呼出し元は同じ操作内で nav を変更し、`zip_nav_show_current_level` で一覧を採用する。source の階層・items 世代の照合が失効する。
- ★固定の有効化は `activate_snapshot` (`src/app/snapshot_ops.rs:1111`、世代更新 `:1373`)、解除は `deactivate_snapshot` (`:1547`、直接復元 `:1739` / `:1935`) が同期採用する。走査が必要な grid 移動は SnapshotEntryOpen の既存 owner を持ち、`direct_navigation_scan_pending()` が検出する。ListOrder 用の除外は変更していない。
- 既知パス PDF の直開きは、未採用中は既存 DirectDocument（PDF enumerate/password 等）が検出し、warm/cold の可視採用は `adopt_direct_pdf_rows` (`src/app.rs:43821`) と既存 installer が source を変える。
- ZIP の main open は通常一覧と同じ `GridVirtualOpenIntent`、変換書庫は同じ `MainGridArchiveTransitionIntent` を使う。Smart は既存の Smart grid admission から staged owner を作る。Collection/Rating/検索・閲覧履歴の出所、★/facet suppression は既存 pipeline に任せ、捕捉時には適用しない。
- ListInMain の detached 側では first display を開始しないので `record_reading_history` (`src/app.rs:66901`、表示時の呼出し `:76159` 付近) に到達しない。main の一覧移動は一度だけで、アドレス・選択・履歴・suppression はその採用で処理する。全機能モードとの同結果・履歴が一回だけのテストを追加した（未実行）。
- ソース調査では設計前提の不一致は見つかっていない。runtime の実測・コンパイル結果は未確認。

### 11.3 追加したテスト

module は `app::archive_inner_book_s3::root_list_fallback`。いずれも未実行。

- `app::archive_inner_book_s3::root_list_fallback::section1936_root_grid_list_inputs_and_collapsed_formats` — Enter/パッド/実グリッドのダブルクリック × 複数フォルダ/単一ラッパー/入れ子 ZIP/CBZ/空 ZIP。
- `app::archive_inner_book_s3::root_list_fallback::section1936_root_pages_keep_detached_destination_and_main_source` — 単一フォルダと直下画像＋フォルダは別窓、main は親のまま。
- `app::archive_inner_book_s3::root_list_fallback::section1936_cache_owner_handoff_and_nested_cache_reentry` — 7z cache hit の旧 owner 失効後の配送と、ZIP の入れ子変換キャッシュ再入。
- `app::archive_inner_book_s3::root_list_fallback::section1936_nested_rar_decides_before_detached_conversion_proposal` — ZIP 内 RAR を detached の提案より先に main へ返す。
- `app::archive_inner_book_s3::root_list_fallback::section1936_same_pass_shell_x_escape_and_no_cancel` — worker reply と X/Escape が同じ update pass。既存の immediate viewport fixture で本物の shell callback を通す。取消なしも対照に含む。
- `app::archive_inner_book_s3::root_list_fallback::section1936_main_adopted_move_and_pending_direct_scan_win` — 採用済み main 移動と未採用 DirectNavigation の保護、shell close と失効通知。
- `app::archive_inner_book_s3::root_list_fallback::section1936_zero_visible_pages_notice_is_initial_detached_only` — 構成で全ページ非表示の root 本と main の PDF 0 ページ成功ハンドラ（worker result を注入、PDFium 起動なし）。
- `app::archive_inner_book_s3::root_list_fallback::section1936_main_list_matches_full_feature_effects_once` — main の行・選択・アドレス・戻り先・★状態の対照と、main history の採用一回。
- `app::archive_inner_book_s3::root_list_fallback::section1936_real_conversion_retains_root_authority` — 使い捨て 7z を作り、実変換して main の root 一覧へ返す。
- `app::archive_inner_book_s3::root_list_fallback::section1936_main_pending_pane_traversal_and_star_grid_win` — Pane/FolderNav/★固定 grid 走査/★固定有効化・解除の保護。ListOrder の例外を維持。
- `app::archive_inner_book_s3::root_list_fallback::section1936_cancel_park_replace_and_remote_discard_terminal` — 明示取消・runtime を残す park・置換・Remote で終端を破棄。
- `app::archive_inner_book_s3::root_list_fallback::section1936_sibling_items_session_runtime_and_queues_are_unchanged` — 兄弟窓の items/世代/選択/表示位置/window state/placement/独立属性/cancel token/reload queue/heavy-I/O queue/decode pending/upload backlog を照合。
- `app::archive_inner_book_s3::root_list_fallback::section1936_authority_capture_does_not_take_main_selection_or_record_history` — 権限捕捉で main の select_after_load・世代・選択・履歴を変えない。
- `app::archive_inner_book_s3::root_list_fallback::section1936_enumerating_shell_cancel_rejects_late_result` — 列挙中の本物の X/Escape 入力で receiver を落とし、遅い結果と終端を捨てる。

自動整形は引数なしの `cargo fmt`、軽量検査は `git diff --check` と
`python scripts/check_ui_glyphs.py`（dangerous glyph 0 件）。ビルド・テスト・実機確認は依頼どおり残している。

### 11.4 r2 の追加修正

2026-11-29、基点 `26ac37575`。この追加修正のコンパイル・テスト実行は依頼に従い未実施。

- 履歴の対照テストは通常の `folder_nav_back_stack` を読んでいたが、クイックフォルダ選択中の正本は
  `active_folder_history_vectors` (`src/app.rs:26111`) と `push_active_folder_nav_back_stack` (`:26952`) の
  workspace 側。テストの観測先を正本へ直し、「一件だけ増える」を維持し、戻り先が元の entry そのものかも検査する。
- 兄弟窓のテストが使った S3 の `main_state` は `facet_navigation` と Settings も読む main 用の snapshot。
  `facet_navigation` は App の main 専用 owner (`src/app.rs:78996`)、`ViewerContextBundle`
  (`src/app/viewer_context_registry.rs:1975`) に含まれず、mount で切り替わらない。
  main の正しい一覧採用が route を変更するのを兄弟の変更として読んでいた。
  新しい `sibling_context_state` は bundle 所有の値だけを捕捉し、既存の items/世代/nav/選択/位置/表示集合・
  session/window/queue の不変検査を保持する。製品の facet owner は変更しない。
- ダブルクリックのテストはフォントを入れずに描画していた。既存 S3 の `double_click` の本体を
  `double_click_with_snapshot` (`src/app/archive_inner_book_s3.rs:304`) として共用し、既存どおりフォント設定・
  grid origin の採取・本物の pointer 入力を通す。既存 S3 テストの snapshot と検査は維持する。
- タイムアウト箇所は `decision` の「初期 detached session が存在するまで」の待機で、列挙完了の待機ではない。
  ★固定の activation は `prepare_snapshot_page_identity_index` (`src/app/snapshot_ops.rs:1379` →
  `src/app/sidecar_restore.rs:2081`) から新しい index-only hydration を開始する。fixture が完了を poll せず
  Enter を送り、入力の準備ゲートで拒否される経路を修正し、既存の準備完了 helper を待ってから入力する。
  また session も classifier もない場合は待機せず、snapshot/hydration/input blocker を付けてテストを失敗させる。
- `capture_root_grid_list_authority` (`src/app/archive_root_list_fallback.rs:27`) を Option にし、該当する
  ZipFile/ConvertibleArchive 行が無ければログを出して RootBook を保持する。異なる行種別を
  convertible owner factory へ渡さない。通常の root plan は `detached_grid_descriptor` の ZipFile と
  `detached_grid_item_open_plan` の ConvertibleArchive から行のパスをそのまま持つため一致する。
  SearchContainer はこの root plan を作らず、ZipImage/ZipDir の override は RequiredPage/BookScope で対象外。
  Collection/検索の具体的な ZipFile/ConvertibleArchive 行も同じ生成経路を通る。現在の通常生成経路で
  欠ける行は見つかっていないが、override を持つ直接構築 plan や将来の呼出し元は非パニックで扱う。
- r1 のキャッシュ再入は ZIP loader を直接呼び、folder dispatcher の admission/owner claim/戻り値を省いていた。
  同等とは扱わず、`load_folder_with_scan_owned_and_root_grid_authority` (`src/app.rs:32488`) から既存の
  dispatcher 本体を共用する形へ変更した。権限なしは既存 `load_folder_with_scan_owned` そのものを使い、
  権限ありも同じ正規化・admission・分類・claim・ZIP 分岐と Loaded/Classifying の戻り値判定を通る。
  `InternalHydration` の startup intent、Navigation owner、ZIP の Lookup routing と論理 source 採用の時点も
  従来に揃える。分類が非同期になる場合は既存 DirectScan continuation の typed payload で権限を運び、
  App/bundle に新しい detached フラグは追加しない。`startup_ops.rs` と `tests.rs` の既存 fixture は新しい
  payload に None を指定するだけで、検査は変更しない。

追加テスト（未実行、module は §11.3 と同じ）:

- `app::archive_inner_book_s3::root_list_fallback::section1936_nested_cache_with_direct_pages_preserves_detached_book`
  — 入れ子変換キャッシュに直下ページがある場合、main を動かさず従来の detached 本として開く。
- `app::archive_inner_book_s3::root_list_fallback::section1936_unmatched_source_keeps_root_book_without_authority`
  — override の論理 source に対応する行が無い ZIP descriptor と、行が無い convertible plan に権限を付けず、
  前者は既存の detached descriptor open を維持する。

- 追加修正: main の take 時にも一覧クリック入口の `grid_open_from_click_allowed()` を再利用し、設定等の一般ダイアログ中は shell/終端を終了して main・履歴を維持する。`section1936_settings_dialog_at_take_preserves_main_and_history` を追加（未実行）。
