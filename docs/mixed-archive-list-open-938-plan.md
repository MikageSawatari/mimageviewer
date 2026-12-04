# §1.938 直下に画像とフォルダが混ざる書庫の中へ一覧から届くようにする — 設計

- 状態: 実装 (Codex) 済み・実装の独立レビュー ACCEPT (§8)・関連テストと本体 lib 全件が成功 (2026-12-05、設計担当が run-heavy で実行)。サブ PC の実機確認は未実施、master へは未取り込み。設計 r3 (2026-12-04、設計担当 ClaudeCode Opus 5.5。r1 = 52750f60a・r2 = cf35d333c への独立設計レビューの指摘を反映)。v5.14.0 に収録予定 (利用者決定 2026-12-04)。
- 正本のバックログ: [next-release-backlog.md](next-release-backlog.md) §1.938
- 関連: [virtual-folders.md](virtual-folders.md) (§1.675/§1.676 S1〜S3、§1.936、自動 1 ページ目フルスクリーン)、
  [archive-root-list-fallback-936-plan.md](archive-root-list-fallback-936-plan.md) §7、
  [keymap-spec.md](keymap-spec.md) (`GridOpenSelectedAsPage` / `GridOpenSelectedAsList`)

## 1. 症状と観測の出どころ

- サブ PC の Claude (公開済み v5.9.0 ポータブル、2026-11-29、記録は `C:\home\mimageviewer-subpc\zipmulti\results\notes.md`):
  直下に `cover.png` と `A/` `B/` がある ZIP (04) を、複数ウィンドウモード (M1) で一覧から開くと、別窓に
  `cover.png` だけが 1/1 で開く。A・B の中は見ていない。フル機能 + ページを表示 (M2) でも全画面で 1/1 で開き、
  Esc で親フォルダへ戻った。
- 以下はコードから (2026-12-04 の調べ。実行時の観測ではない)。

| モード | A・B へ届く手段 |
| --- | --- |
| M1 複数ウィンドウ | **無い**。右クリック等の「一覧を開く」は `explicit_grid_container_open_disabled_reason` (src/app.rs:65462) でトーストだけ。別窓の Ctrl+↓ は `detached_physical_folder_nav_available()` の分岐 (src/ui_fullscreen.rs:47651) が書庫内 DFS (同 47763) より先で、物理フォルダ順に次へ進む。スライドショーの次のフォルダも別窓では先頭へ戻るだけ (同 46461)。最後のページの次で次の本へ進む機能は無い |
| M2 フル機能 + ページを表示 | ある。全画面の Backspace → 書庫の中の一覧、全画面の Ctrl+↓ → 書庫内 DFS (src/app.rs:43874)、右クリック「一覧を開く」 |
| M3 フル機能 + ページ一覧 | ある。書庫の中の一覧で開く |

書庫の中の階層 (ZipDir) が「直下ページ + 子フォルダ」の場合も、M1 では §1.675 S3 で本として別窓に開き、main は
その親の階層のままなので、子へ届かない。ZipDir には「一覧を開く」の項目が無い (src/context_menu_model.rs:1060)。

## 2. 決まった仕様 (利用者決定 2026-12-04、案 A)

1. **分類の規則と、通常の開き方は変えない。** 直下にページがある階層は、今までどおり本として開く
   (Enter・ダブルクリック・パッド決定・F12・履歴・ブックマーク・Ctrl+↑↓・起動引数・受け渡し・§1.936)。
2. **「一覧を開く」を複数ウィンドウモードでも使えるようにする。** 対象は ZIP・PDF・対応アーカイブ (直読み・変換) の行。
   結果はフル機能ウィンドウで同じ操作をしたときと同じで、メインの一覧がその書庫の中 (collapse 後の root) になる
   (M1 の起動引数の経路 M1-S-01、§1.936 の ListInMain と同じ結果)。そこから子のフォルダを選べば、今までどおり
   §1.675 S3 で別窓に本が開く。
3. **書庫の中のフォルダ (ZipDir) にも「一覧を開く」を出す (両モード)。** 選ぶと、本の候補かどうかに関係なく
   メインの一覧がその階層になる (§1.675 S3 の「子本だけの分岐」と同じ一覧移動)。
4. **「ページを開く」は今までどおり** (複数ウィンドウではトーストだけ。ZipDir には出さない)。
5. **混在書庫を開いたときの通知は出さない。** マニュアルに書く。

採用しなかった案と理由は、統括への報告 (案 B: 別窓の Ctrl+↓ を書庫内 DFS にする、案 C: 直下の画像を 1 つの本の
セルとして一覧に並べる、案 D: 枚数のしきい値) に記録。B は「本文 + おまけ」の書庫で Ctrl+↓ が 1 回増える退行、
C は「本文 + おまけ」の書庫を開くたびに 1 手増える退行と新しい項目の種類 (★固定・続きから・Remote IPC への波及)、
D は境目が予測しにくい。

## 3. 守るもの (変えない挙動)

- 直下ページの有無による分類、通常の開き方、別窓を作る時点、§1.936 の行き先。
- フル機能ウィンドウでの ZIP・PDF・対応アーカイブの「ページを開く」「一覧を開く」の結果。
- 続きから・本棚・閲覧履歴の鍵、★固定、Ctrl+↑↓ の本またぎ、Remote の IPC。新しい `KeyAction`・ini 名・設定は足さない。
- 開いている別窓 (兄弟の detached context) の items・session・queue。
- 「ページを開く」の複数ウィンドウでの no-op (副作用なしのトースト) と、その既存テスト。

## 4. 設計

### 4.1 無効化の判定を操作ごとにする

`explicit_grid_container_open_disabled_reason()` を、開き方 (`GridContainerOpenMode`) を受け取る形にする。
複数ウィンドウで無効なのは `PageFullscreen` だけ。`PageList` は無効にしない。

- 呼び出し元は 2 つ: `open_grid_container_with_mode` (キー・右クリック・リング・マウスジェスチャ・パッドの共通入口、
  src/app.rs:65475) と、ショートカット一覧の絞り込み (src/ui_dialogs/context_shortcuts.rs:515)。後者は
  `GridOpenSelectedAsPage` だけを隠す。
- 判定を 2 か所に書かない (one owner per spelling)。モードから理由を返す 1 つの関数にする。

### 4.2 書庫の行の「一覧を開く」(M1)

`open_grid_container_with_mode` の `ZipFile` / `PdfFile` の枝は、今は開き方に関係なく先に
`open_grid_container_in_detached_book_context_with_auto_fullscreen` を呼ぶ (フル機能ウィンドウでは中で即 false)。
**`auto_fs` が偽 (`PageList`) のときは、この detached の入口を呼ばない**。その後は今のフル機能ウィンドウと
同じ main の経路 (`begin_smart_grid_container_navigation` → `grid_physical_navigation` /
`load_folder_or_convert_archive_with_auto_fullscreen_owned`、意図は `StartupListIntent::container_open(false)`)
をそのまま通る。これは §1.936 の `consume_root_grid_list_terminal` が M1 で使っている経路と同じで、新しい経路を作らない。

- `park_active_detached_context_for_new_grid_open` は今も `auto_fs` のときだけなので変わらない。
  M1 の main が一覧を移動しても、開いている別窓には触れない (M1 の通常のフォルダ移動と同じ)。
- `ConvertibleArchive` の枝は今も detached の入口を呼ばないので変わらない (main が変換・キャッシュを持つ)。
- PDF / EPUB も同じ扱いにする (メインの一覧が PDF のページ一覧になる)。M1 の起動引数で PDF を開いたときと
  同じ状態のはず。**実装担当は、M1 の main で PDF のページ一覧からページを開いたときに既存の経路
  (別窓で開く) が働くことをコードとテストで確かめる**。働かない場合は、PDF を対象から外す前に設計担当へ返す。
- コレクション・スマートフォルダの中の書庫の行も、フル機能ウィンドウと同じ結果になる (同じ関数を通るため)。
  既存のフル機能ウィンドウ向けテスト (src/app/collection_grid.rs:11440、src/app/smart_folder.rs:10755 付近) と
  同じ期待を M1 で 1 件ずつ確かめる。

### 4.3 書庫の中のフォルダ (ZipDir) の「一覧を開く」(両モード)

- 右クリックメニュー: `ContextMenuItemKind::ZipDir` では「一覧を開く」だけを出す (書庫の行は今までどおり 2 つ)。
- 実行: `open_grid_container_with_mode` で、`GridItem::ZipDir` かつ `PageList` のとき、
  `activate_main_zipdir_with_admission` へ「一覧として開く」要求を渡す。`ZipDir` かつ `PageFullscreen` は
  今のまま (「ZIP/PDF/EPUB/対応アーカイブを選択してください」の警告)。
- `activate_main_zipdir_with_admission` に開き方の引数 (例 `ZipDirOpenRequest::{Activation, ExplicitList}`) を足し、
  `ExplicitList` では `book_candidate` を偽にする。それ以外 (main context・rating view・入力可否・同じ木・
  1 段下の階層の照合・★固定中の `zip_nav_enter`・`choose_current_list` による Chosen の記録・
  `capture_main_list_restore_cursor`・`maybe_suppress_rating_filter_for_opened_zip_book`・
  `accept_zip_level_navigation`・`zip_nav_show_current_level(ExplicitList)`) は、今の「子本だけの分岐」と同じ処理を通す。
  新しい関数で並べ直さない。
- M1 では `ArchiveLevelOpenIntent::List` なので detached の分岐 (src/app/archive_inner_book.rs:212) に入らない。
- Chosen の記録は今の分岐と同じく**遷移元の階層**に付く。M2 で「一覧を開く」で入った階層 A から子の本 B を開くと、
  そのときに A へ Chosen が付くので、Esc で A の一覧へ戻る。今の §1.676 S1 の帰り道のままで、新しい規則を作らない。
- **評価一覧 (rating view) の ZipDir** (レビュー r1 の P2): 共通入口は `NotApplicable` を返し
  (src/app/archive_inner_book.rs:136)、ダブルクリックは評価一覧専用の `open_rating_view_zipdir` で外側の書庫を開いて
  該当 prefix へ入る (src/ui_main.rs:21033、src/app.rs:43723 `open_rating_view_zipdir_with_admission`)。
  「一覧を開く」も評価一覧ではこの既存の経路を通す (ダブルクリックと同じ結果・同じ評価一覧への帰り道)。
- それ以外で拒否されたとき (`Refused` / `NotApplicable`) の扱いは、ダブルクリックで同じ行を拒否されたときと揃える。

### 4.4 状態の組み合わせを減らす検討 (CLAUDE.md「設計の簡素化」)

- 新しい状態・要求・世代・非同期の配送を足さない。どの入口も既存の main の一覧移動 (書庫の root は
  フル機能ウィンドウの「一覧を開く」と同じ経路、ZipDir は §1.675 S3 の子本だけの分岐と同じ経路) に乗せる。
- 別窓の側は一切変えない (§1.936 のような context の外への配送は要らない)。判定は main の入口 1 か所だけ。
- 「ページを開く」は M1 で今のまま無効にし、M1 で増える組み合わせを「一覧を開く」1 つに絞る。

### 4.5 まれな失敗

まれな失敗は割り切り (ログ + 通知)。既存の main の経路の失敗処理 (列挙・変換・パスワードの失敗) をそのまま使い、
追加の回復処理は作らない。

## 5. 凍結ルール (detached リワーク) との関係

- 変えるのは main の入口だけ: `open_grid_container_with_mode` で、`PageList` のときに detached の入口を
  **呼ばない**ようにする (呼ぶ条件を狭めるだけ)。detached の述語・viewport の生成と配送・窓の寿命・
  placement・HWND・context の取り付け・bundle の構造・別窓の入力処理は変えない。
- 主張: これは detached の経路への症状パッチではなく、main の一覧移動の入口を複数ウィンドウでも開ける機能の変更で、
  detached の述語 / viewport 経路に触れない。**独立設計レビューで「detached の経路に触れていない」ことの確認を取る**。
  触れると判断された場合は、CLAUDE.md の手順 (§2 憲法を読む、双方の合意、detached-rework-plan.md §11 への記録) に従う。

## 6. テスト

- handler-level (M1、`detached_viewer_open_images_in_window = true`):
  - 混在 ZIP (root に画像 1 枚 + `A/` `B/`) の行で「一覧を開く」→ detached の session / runtime / shell を作らず、
    main の一覧が root (`ZipImage` 1 件 + `ZipDir` 2 件)。`pending_auto_fs_open` は偽。
  - 直下が `ZipDir` だけの ZIP・単一フォルダの ZIP の「一覧を開く」も main の一覧になる。
  - 変換対象の RAR (変換キャッシュあり) の「一覧を開く」→ main の変換経路で一覧。
  - PDF の「一覧を開く」→ main が PDF のページ一覧 (4.2 の確認つき)。
  - PDF の「一覧を開く」の後、先頭以外のページを選んで開く → 別窓がそのページで開き、main の一覧はページ一覧のまま
    (レビュー r1 の質問 2。`PdfPage` は選んだページを指定した detached descriptor、src/app.rs:68123)。
  - 「ページを開く」は今までどおりトーストだけで副作用なし。既存の
    `multi_window_explicit_container_open_is_toast_only_without_side_effects` と
    `multi_window_ring_container_open_uses_the_common_noop_guard` (src/app/tests.rs:97467) から `PageList` の組を外し、
    `PageFullscreen` だけを確かめる形に直す。`PageList` は、返された navigation を採用するところまで新しいテストで確かめる
    (レビュー r1 の P3)。
  - 別の別窓が開いている状態 (表示中と Preparing の両方) で「一覧を開く」→ main は一覧を採用し、その別窓の
    items・session・window state・queue が変わらない (レビュー r1 の質問 1)。
  - コレクションの中の書庫の行で「一覧を開く」→ フル機能ウィンドウと同じ帰り道。
- ZipDir (両モード):
  - M1: 混在の階層と画像だけの階層の ZipDir で「一覧を開く」→ detached を作らず main の一覧がその階層、
    出発階層が Chosen。
  - M2: 混在の ZipDir で「一覧を開く」→ 全画面を開かず一覧 (通常のダブルクリックは今までどおり本)。
    親 P から「一覧を開く」で A に入り、A の一覧で子の本 B を (ダブルクリックで) 開き、Esc で閉じる → B を開くときに
    A に Chosen が付くので、最も近い Chosen 祖先の **A の一覧**へ戻る (§1.676 S1 どおり)。A の階層のページを直接開いて
    閉じた場合とは区別し、両方を実際の帰り道で固定する (レビュー r1 の質問 3、r2 の P2)。
  - 評価一覧の ZipDir で「一覧を開く」→ ダブルクリックと同じ結果 (外側の書庫を開いて該当 prefix の一覧)、
    評価一覧への帰り道も同じ (レビュー r1 の P2)。
  - ★固定中・別 context が投影中の扱いはダブルクリックと同じ。
  - `PageFullscreen` を ZipDir に向けたときは今の警告のまま。
- 右クリックメニューの model: ZipDir は「一覧を開く」だけ、書庫の行は 2 つ。
- ショートカット一覧: M1 で `GridOpenSelectedAsList` が出て、`GridOpenSelectedAsPage` は出ない。
- 既存の通常の open (Enter・ダブルクリック・パッド) と §1.936 のテストが変わらないこと。

## 7. 文書の更新

- [virtual-folders.md](virtual-folders.md): 複数ウィンドウの明示コマンドの段落 (「ページを開く」/「一覧を開く」は利用しない) を、
  「一覧を開く」は使える、ZipDir にも出す、に直す。§1.675 の段落に ZipDir の「一覧を開く」を足す。
- [keymap-spec.md](keymap-spec.md) の `GridOpenSelectedAsPage` / `GridOpenSelectedAsList` の行、src/keymap.rs の説明文
  (`GridOpenSelectedAsList` の「（フル機能ウィンドウ）」を外す)、`docs/keymap.ini.default` の該当行。
- マニュアル: settings.html (ビューワモードの行、操作カスタマイズの段落)、shortcuts.html の該当行、
  本の開き方の説明に「直下に画像とフォルダが混ざる書庫は、直下の画像を本として開く。中のフォルダは右クリックの
  『一覧を開く』で見られる」(実装用語なし)。
- バックログ §1.938 の状態。

## 8. レビュー記録

- r1 (52750f60a) → 独立設計レビュー (GPT-6.1 Sol / xhigh、read-only、2026-12-04): REVISE。
  - P2: 評価一覧の ZipDir は共通入口で `NotApplicable` になり、ダブルクリックは専用経路を通る → §4.3 に評価一覧の分岐を追加。
  - P3: `multi_window_ring_container_open_uses_the_common_noop_guard` も更新対象 → §6 に追加。
  - 質問 1 (M1 で main が書庫の一覧を開く状態は既存で支えられているか): はい (§1.936 の consumer が同じ経路)。
    別窓が表示中・Preparing のまま一覧を採用するテストを明示 → §6 に追加。
  - 質問 2 (PDF を含めるか): 含めてよい。先頭以外のページを開くテストを追加。
  - 質問 3 (ZipDir の決定箇所): 適切。Chosen は遷移元に付くので、帰り道を実テストで固定 → §4.3・§6 を修正。
  - 質問 4 (detached の凍結ルール): **detached の述語 / viewport 経路を変えず実装でき、症状パッチではないという主張に合意**。
  - 質問 5 (同型の入口): キー・右クリック・リング・ジェスチャ・パッドは共通入口に集約。Remote・MCP の `open_in_viewer` は別経路で変更不要。
- r2 (cf35d333c) → 同じレビュー担当の再確認: REVISE。P2: 子本 B を開くと A に Chosen が付くので、Esc の帰還先は A
  (zip_tree.rs:477 は最も近い Chosen 祖先)。テストの期待値を修正 → r3。
- r3 (f1962f325) → 同じレビュー担当の再確認: ACCEPT。
- 実装 419416f3f + 5f8f45ffd → 実装の独立レビュー (GPT-6.1 Sol / xhigh、実装担当とは別のセッション、read-only、2026-12-04): ACCEPT。
  - 共通の開く経路で予約を要求ごとに置き換える変更 (5f8f45ffd) について、dispatcher の呼び出し元 9 か所と
    `pending_auto_fs_open` の producer / consumer を照合し、dispatch の前に立てた予約を `auto_fullscreen=false` の
    呼び出しが引き継ぐことに依存するリリース済みの挙動は無い、と判断。
  - P3: 兄弟 context のキュー不変のテストが `Arc::ptr_eq` だけを見ている → 中身と順序も比べる形に補強 (52af5ea06、§9)。
- 本体 lib 全件の 1 回目 (5f8f45ffd): 23,262 件中 2 件失敗。どちらも §1.853 のテストで、受理した要求が古い予約を
  引き取る契約を前提にしていた。上の照合どおり受け皿を外す契約にテストを直した (52af5ea06、§9 の追補)。
- 52af5ea06 で関連テスト 432 件成功、本体 lib 全件 23,262 件成功 (2026-12-05、設計担当が run-heavy で実行)。
- サブ PC の確認 (観測者: サブ PC の Claude、10865f877、2026-12-05、記録は `C:\home\mimageviewer-subpc\mixed938\results\`): M1 の 14 手順・M2 の 4 手順は期待どおり。
  ただし 2-7 (M1 の「ページを開く」) で、一覧・窓は変わらず別窓も開かなかったが、注意の文字は約 1 秒後・約 3 秒後の写真のどちらにも写っていない (ログには無視した旨の 1 行あり)。
  - 別の観察 (コードから、このブランチでは直さない): この注意は `show_feedback_warning_on(.., MainWindow)` で、表示時間は固定 `FEEDBACK_TOAST_DURATION` = 1.2 秒 (標準の通知時間では倍率 1.0、文字数では伸びない `FeedbackTiming::Seconds`)。
    呼び出しと表示時間は master と同じで、このブランチは無効になる開き方の条件と文言しか変えていない。メインの一覧はこの toast を描く (`ui_main.rs` の `draw_feedback_toast(.., MainWindow)`)。
    画面操作ツールの写真は操作から 1 秒以上遅れることが多く、1.2 秒で消える注意は写りにくい。描かれていないのか写らなかっただけなのかは未確認。
    同じ長さの文で文字数に応じた時間 (`FeedbackTiming::Text`) なら約 1.8 秒になる。読み切れる長さにするかは別の項目で扱う。

## 9. 初回テスト失敗への実装追補

- 設計担当の run-heavy 結果（コンパイル成功、関連205件中201件成功／4件失敗）に基づく。
  以下はコードから特定した原因と修正で、追補のテスト成功を示す記録ではない。
- ZIP/PDF の一覧テスト2件: 製品の既存 main dispatcher は `auto_fullscreen=true` のときだけ
  `pending_auto_fs_open` を設定し、`false` では古い予約を残していた。ZIP はその予約を
  `PhysicalHistoryIntent::Navigation.auto_fullscreen` へ移し、PDF は `DeferredFsReopen` へ移す。
  前者では false の `grid_open_effects` とも OR で合成されるため、一覧指定でも先頭ページの open が発生し、
  複数ウィンドウの既存表示経路で detached session が作られる。
  §4.2 の main 経路内で、受理済み要求の引数から一回限りの予約を必ず置き換えるよう修正。
  設定から列挙後の自動表示を新たに決めていたわけではなく、古い予約の継承が原因。
  既存 M1 テストの最終状態の assert は維持し、ZIP の中間要求と PDF の deferred 不在も確認する。
  フル機能ウィンドウで古い予約が残る ZIP/PDF の一覧指定も新しい回帰テストで固定する。
- 評価一覧の ZipDir: テストの帰路の前提が誤り。既存の親移動は最初に ZIP 内 A → root、
  次に root → 評価一覧。1回目の root・選択A・評価の帰還スタック保持と、2回目の評価一覧復帰を明示して確認する。
  専用経路と帰路の製品コードは変更しない。
- メニューの全種類の期待値: ZipDir に「一覧を開く」が増える §4.3 の仕様どおりなので、該当する期待値だけ更新。
- 新しい状態・非同期経路は追加せず、detached の述語・viewport・別窓の入力処理は変更しない。
- 2026-12-04追補: dispatcherの本番呼び出し9か所と予約producerを照合し、flag前置き後に`auto_fullscreen=false`でdispatchする入口は無いことを確認。§1.853の互換受け皿を外した契約へ2テストを更新し（[§1.853の記録](ui-sync-853-plan.md)）、兄弟contextのキューはworker未接続の非空要素の内容・順序も比較する形へ補強 (52af5ea06。テスト結果は §8)。
