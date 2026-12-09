# §1.999 場所の階層ボタン (パンくず) の設計

- 状態: 設計 r9 (2026-12-08)。利用者判断 Q1〜Q3 はすべて決定 (§8)。Sol の設計レビュー r1 (ACCEPT WITH CHANGES、P2 7 件・P3 1 件) と確認レビュー r2 (ACCEPT WITH CHANGES、P2 4 件: 編集開始の手順・初回フォーカスの矢印保護・キーの持ち主・メニューの ↑↓ の競合) と r3 確認 (ACCEPT WITH CHANGES、P2 1 件: 文字入力のフォーカス契約の登録) を r5 までに反映済み。
- r6 は独立実装レビュー r1 の P2 2件と利用者の修正方針を反映し、フォールバック入力のフォーカス保持と「…」の仮想行のキー移動を明確化した。
- r7 は stage 4 の60%上限撤廃と初回↓／祖先属性、トップレベルを下向きだけにする変更。r8のstage 5は共有runnerで関連lib 204件・ui_snapshot 302件・warning gate成功と受領。r9は利用者の「上へずらして全部見せる」を反映し、子だけviewport全高を上限にして左右へ配置、下端overflow分だけ上へずらす。トップレベルの規則は維持する。今回のコンパイル／テスト／PNG確認は未実施。実装記録は §11、全ファイル・テスト名・実行 filter は [引き継ぎ](breadcrumb-999-handoff.md)。
- r10 (2026-12-10) は §1.1035 のドライブの ▶ を §12 に追記 (階層ボタンの左端にドライブの一覧のメニュー)。Sol の設計レビュー r1 (ACCEPT WITH CHANGES、P2 1 件: Drives の入口の所有・wheel の試験、P3 3 件: fixture の `Dir(root)` の注入・失敗通知の文言・幅のコストの見積もり) を反映済み。
- 要件の正本: [next-release-backlog.md §1.999](next-release-backlog.md)。ZipPla は操作仕様の参考だけで、コードは使わない (§9)。
- 関係する文書: [ui-responsiveness.md §4](ui-responsiveness.md#4-新機能追加時のチェックリスト)、[virtual-folders.md](virtual-folders.md)、[ui-sync-853-plan.md](ui-sync-853-plan.md) (直接移動の worker)、[folder-tree-children-indicator-plan.md](folder-tree-children-indicator-plan.md) (左ツリーの子フォルダ列挙)。

## 1. 現状 (コード)

- 場所欄は `App::render_address_bar` (`src/ui_main.rs`) の `FolderTailPart::Input` で、`crate::ui_history_field::show_singleline` の単一行入力欄 (`Id::unique("folder_address_input")`) を描く。文字列の正本は `App::address`。右クリックは `singleline_text_edit_context_menu` (切り取り・コピー・貼り付け等)。
- Enter は `AddressBarNav::AddressEnterPhysical(path)` を返し、`dispatch_address_input_with_scan_route(Physical(path), MainWorker)` へ渡る (`src/app.rs` の nav 処理と `src/app/update_phases.rs` の 2 か所)。ZIP・PDF・EPUB のパス、検索の終了、履歴の記録、走査の worker 化は、この経路がすでに扱っている。
- 「今の場所」は `App::effective_folder()` (`archive_source_override` 優先、ドライブ一覧では `None`)。`App::address` は物理フォルダ・ZIP・PDF を開いたときにそのパスの文字列 (`to_string_lossy`) になり、検索・コレクション・本棚・閲覧履歴・ブックマーク・スマートフォルダ・読み込み中などでは説明の文字列になる。
- 場所欄へフォーカスを移すキー操作は今は無い (`folder_address_input` へのフォーカス要求は欄自身のクリック・履歴欄の pending focus・テストだけ)。
- 子の列挙: Ctrl+→ などの移動は `folder_tree::sorted_subdirs*` (実フォルダ + ZIP/PDF/EPUB/変換アーカイブ、同名の本の整理、ツリーの並び順)。左のフォルダツリーは `folder_pane` の `scan_complete_listing` (実フォルダだけ)。どちらも UI スレッドでは呼ばない。

## 2. 決めたこと

### 2.1 場所欄の形 (Q1、利用者決定)

設定は足さない。場所欄は常に次の 2 つの表示のどちらかになる。

| 表示 | 条件 | 中身 |
| --- | --- | --- |
| 階層ボタン | 編集中でなく、§2.2 の条件を満たす | 左に階層名のボタンと矢印、右に入力欄の見た目の領域 (「入力域」)。履歴の ▼ は今どおり右端 |
| 入力欄 | 編集中、または §2.2 の条件を満たさない | 今の入力欄そのもの (全幅、フルパスの 1 行) |

- 入力域は、階層ボタンの右の残り幅全部 (最低幅を確保し、足りなければ §2.4 で階層を詰める)。入力欄と同じ枠・背景で描き、hover でテキストカーソル (`CursorIcon::Text`) を出す。
- 入力域のクリック (ボタンを離した時点の `clicked()`。ドラッグして離した `drag_stopped()` も同じ) で編集に入る (r1 P2-1・r2 P2 の 4 件を受けて、同じ描画での差し替えをやめた)。手順: (1) クリックを受けた描画 N で、編集の状態を作り、入力欄の TextEdit の id の `TextEditState` に全文を選んだ cursor を store し、既存の `egui_ime::request_singleline_focus` と同じ手順 (矢印を保護する `request_focus_with_filter` と、viewport の文字入力のフォーカス契約の登録 `remember_text_focus` を一緒に行う) でフォーカスを要求して、repaint を要求する。`request_singleline_focus` は `Response` を受けるが、描画 N には TextEdit の response が無いので、同じ本体を id で呼べる helper (`request_singleline_focus_id(ctx, id)` の形) を `crates/egui-ime` に足し、既存の関数はそれを呼ぶ形にする (r3 確認 P2: 契約を登録しないと、描画 N+1 の入力の持ち主が `TextInput` にならず `FocusedUi` になり、一覧の固定キー (矢印など) が止まらない)。描画 N では入力域のまま描く。 (2) フォーカスの要求は描画 N の中で適用され、id が描画 N で描かれなくても、新しく得たフォーカスの猶予で N の末尾に解除されず N+1 へ残る (`vendor/egui/src/memory/mod.rs` 642 付近)。契約も登録済みなので、描画 N+1 では、一覧と場所欄の入力の持ち主の判定 (`src/app/update_phases.rs` の先頭、`src/app.rs` 24886 付近) の時点で、持ち主は文字入力 (`TextInput`) になり、一覧の矢印キー等は動かない。描画 N+1 で入力欄を描くと、フォーカスと全文選択を持った状態で、N+1 の文字・貼り付け・キーを受け取る。 (3) クリックは描画 N で離し終わっているので、描画 N+1 の入力欄にはポインタの押下も離す操作も届かず、全文選択が畳まれず、フォーカスも外されない (同じ描画で差し替えると、押下を持つ入力域と新しい TextEdit の間でフォーカスが外される)。 描画 N の RawInput に、クリックと同時に入っていたキーは、今の入力欄と同じく前の pass のフォーカスで持ち主が決まる (上流の持ち主の判定は描画より前で、今の入力欄でも同じ)。既存の `claim_pending_text_input_focus` / `history_input_focus_pending` と、描画後に設定する `apply_select_all` の順序は使わない。
- 編集は Enter (今の確定処理)・Esc・フォーカスを失う、のどれかで終わる。Esc とフォーカス喪失では、編集に入ったときの一覧がまだ今の一覧 (`effective_folder()` と `items_generation` の両方が入ったときと同じ) なら `App::address` を入る前の文字列に戻す。どちらかが変わっていれば、移動・一覧の採用側が書いた文字列をそのまま残す (r1 レビュー P2-2: ZIP の非同期列挙の採用は `effective_folder()` を変えずに `update_zip_nav_address` で場所欄を書き換えるので、場所だけでは区別できない)。実装時に、場所欄を書き換える一覧の採用 (`update_zip_nav_address` を含む) が `items_generation` を進めることをコードで確かめ、進めない経路があれば、その採用の時点で編集を終える (戻さない) 形にする。ZIP の採用と編集が重なるテストを置く。
- 入力欄の右クリックメニュー (`singleline_text_edit_context_menu`) が開いている間は、フォーカスが欄から離れても編集を終えない。メニューだけを閉じる Esc でも編集を終えない (coding-conventions の popup の Esc の規則)。
- 編集の状態は場所欄の描画の中だけで読む。場所欄が描かれない間 (全画面・モーダル等) に `Some` が残っても害はなく、次に場所欄を描いた描画でフォーカスが無く、メニューも開いていなければ、フォーカス喪失として終える。
- 編集中の状態は `App::address_breadcrumb_edit: Option<AddressBreadcrumbEdit>` の 1 つだけ。`AddressBreadcrumbEdit { entry_address: String, entry_folder: Option<PathBuf>, entry_items_generation: u64 }`。表示は同状態と実フォーカス・既存 IME 復帰契約・入力欄の右クリックメニューの所有から §2.2 に従って毎フレーム導出し、bool を別に持たない。
- 説明・未確定パスなどのフォールバック入力からの編集も、入力欄にフォーカスがある間は文字列が今の場所と一致しても入力欄を保つ。右クリックメニュー中と、それだけを閉じる Esc でも保ち、Esc 後は入力欄のフォーカスを戻す。フォールバック編集に復帰用の `address_breadcrumb_edit` は作らず、Esc／フォーカス喪失で文字列を開始前へ戻さない（従来の入力欄の規則を維持）。前記の場所・世代に基づく戻しは、入力域から編集に入り開始時の文字列を保存してある場合にだけ適用する。
- 今の使い方との違い (利用者は承知の上で決定): これまでは欄のどこをクリックしてもカーソルが置かれたが、階層ボタンの表示では、左側の階層名のクリックはその場所への移動、矢印のクリックはメニューになる。入力に入るのは入力域のクリックだけ。

入力に入る経路の扱い:

| 操作 | 階層ボタンの表示での扱い |
| --- | --- |
| 入力域の左クリック | 離した描画で編集の準備をし、次の描画から入力欄 (全文選択・フォーカス)。上の手順 |
| 入力域の左ドラッグ | 離した時点でクリックと同じに編集に入る (全文選択)。ドラッグでの部分選択は、入力欄に変わった後の次の押下から |
| 入力域の右クリック | クリックと同じに編集に入る (全文選択) だけ。右クリックメニューは開かない (egui の右クリックは新しく描いた TextEdit の response へ移らない。r1 レビュー P2-1)。貼り付け等は、続けて入力欄を右クリックするか Ctrl+V |
| 階層名・矢印の右クリック | 何もしない (v1)。ツールバー背景の右クリックメニュー (§1.876) が出ないこと (場所欄の矩形は今も背景メニューの対象外) をテストで確かめる |
| 階層名のドラッグ | 何もしない (ファイルのドラッグは始めない。v1) |
| 中クリック・ホイール | 何もしない (ホイールは今の場所欄と同じく下へ流さない扱いを変えない) |
| キー操作 (Ctrl+L・F4・Alt+D など) | 今は場所欄へ入るキーが無いので、追加しない。Tab によるフォーカス移動はアプリ全体で無効 (`docs/keymap-spec.md`、`src/egui_focus_policy.rs`) なので、その方針を変えない (r1 レビュー P2-4)。アクセシビリティの click (入力域の activation) は左クリックと同じに編集へ入る |
| 履歴の ▼ | 今と同じメニュー (選択は今と同じ `RecentFolder`)。押しても入力欄の表示へは切り替えない |

### 2.2 階層ボタンを出す条件

次をすべて満たすときだけ階層ボタンを出す。満たさなければ入力欄を出す (説明の文字列を今どおり見せる)。

1. `address_breadcrumb_edit` が `None` で、入力欄の id にフォーカスがない。既存 IME helper の次 pass 限りの復帰契約が入力欄を所有するとき、右クリックメニューが開いているとき、そのメニューだけを閉じる Esc の pass も入力欄を保つ。どの経路で入力欄の編集を始めたかには依存しない。
2. `effective_folder()` が `Some(path)`
3. `App::address` が `path.to_string_lossy()` と一致する (場所欄が「今の場所のパスそのもの」を表示しているときだけ、そのパスを階層に分けて描く)
4. 検索中でない (`render_address_bar` の既存の `search_active` / `local_search_active`)、スナップショットでない

3 によって、検索結果・コレクション・本棚・閲覧履歴・ブックマーク・スマートフォルダ・読み込み中の表示、ZIP の中の階層 (`元 ZIP > seg1 > seg2`、`update_zip_nav_address`) は、個別に列挙しなくても入力欄に落ちる。ZIP の中の階層を階層ボタンにすることは v1 では行わない (ZIP 内の移動は `zip_nav` の経路で、場所欄の Enter とは別のため)。4 は、検索の中でパスが一致する場合でも、検索の戻り規則を階層ボタンから迂回させないための明示の除外。入力欄に落ちる場面では今の使い方がそのまま残る。

### 2.3 階層の分け方

`path.components()` から階層を作る。

- ドライブ直下: `C:\` を 1 つ目の階層 (表示名 `C:`)。
- UNC: `\\server\share` を 1 つ目の階層 (表示名もそのまま)。サーバーの共有一覧は列挙しない。
- 以降は 1 component ずつ。各階層は、その階層までのパス (`PathBuf`) と表示名を持つ。
- 最後の階層 (今の場所) もボタンにし、押すとその場所を開き直す (ZipPla・エクスプローラーと同じ。移動は §2.6 と同じ経路)。
- 矢印は、実フォルダの階層の右に置く。最後の階層が ZIP・PDF・EPUB などなら、その右には置かない。最後の階層が実フォルダなら、その右の矢印で子を選べる。
- 最後の階層が実フォルダか仮想フォルダ (ZIP・PDF・EPUB・変換アーカイブ) かは、拡張子ではなく採用済みの一覧の種別 (今の一覧を開いた経路が持つ既存の状態。`zip_nav`・`archive_source_override`・PDF の一覧などを判定する既存の helper) で決める (r1 レビュー P2-5: 実フォルダ `photos.zip` や変換元 `.7z` を拡張子で誤判定しない)。途中の階層は実フォルダとして扱う。UI スレッドで `is_dir` 等の syscall をしない。

### 2.4 幅が足りないとき

- 階層名・矢印・「…」・空いた入力域・階層表示時の履歴を隙間のない1本の帯として描く。高さは通常のツールバーcontrolの実テキスト＋paddingとinteract_sizeから共通計算し、区切りはテーマ色の1物理pixel。名前の横paddingは4pt、矢印／履歴セルは14ptで、幅の測定・minimum_width・fit_widths・外側の折り返し予約を同じ値へ揃える。開いた階層の矢印は下向き、閉じた階層は右向きの小さな描画三角形とする。
- 文字は行ボックスでなく字形meshの縦中心を帯／行の中央へ合わせる。三角形は共通helperでテキスト行高の約40%を基準に同じサイズへ揃え（セル幅内の上限付き）、boundsを物理pixelに整列させる。開いたセルはhoveredの弱い塗りと文字色、押している間だけactive色を使い、明暗とも既存Visualsのpaletteに従う。
- 階層ボタンの表示の最小幅 (「…」・今の場所の省略後の最小幅・矢印・間隔・入力域の最低幅・履歴の ▼) を、場所欄の外側の配置計算 (`ui_toolbar_layout` の `minimum_width` / `folder_tail`。今は入力全体を 168pt + 履歴の幅として扱う) に渡し、外側の Inline / NewRow / SeparateRows の切り替えがこの最小幅で決まるようにする (r1 レビュー P2-7)。「…」の幅は先に予約する。
- 各ボタンの幅を測り、入力域の最低幅を引いた残りに、右端 (今の場所) から左へ詰めて入る分だけ出す。入らない先頭側の階層は 1 つの「…」ボタンにまとめ、押すとそれらの階層を上から並べたメニューを出す (選ぶとその場所へ移動)。ZipPla は先頭側を隠すだけだが、mIV では隠した階層にも届くようにする。
- 今の場所だけでも入らないときは、その表示名を省略記号付きで縮め、hover で全文を出す。
- 各階層のボタンの hover はその階層のフルパス。
- 「…」のメニューも §2.5 と同じ `show_rows` の仮想化と可視端のキー移動を使う。スクロール要求・次行フォーカス・`move_focus(None)` を共通化する。状態は実際の popup が開いている間だけ Context の一時データに保持し、閉鎖／再オープン時は捨てる。列挙 owner や App の新しい状態は作らない。

### 2.5 矢印のメニューとサブメニュー (Q2、利用者決定)

- 候補・「…」・階層表示の場所履歴の所有は、専用 retained ID に基づく ROOT/Main の既存 pass owner に集約する。toolbar より先に初期 owner が決まるため、新しく開くときは共通 `show_owned_menu` の内容 closure 先頭（egui の open 適用後）で同じ cache を MainPopup へ引き渡す。Modal／TextInput を上書きせず、入口別の popup 再判定や保存 flag は足さない。同じ pass の閉鎖では所有を戻さず、次 pass の retained ID 観測に任せる。toolbar 後の F12・Delete・Ctrl+A 等は開くバッチから保護する。toolbar 前の root handler・clipboard・Everything 拒否通知で処理済みの入力は取り消さない（旧入力履歴の focus 予約も toolbar からで、この先行処理の順序は同じ）。
- 矢印を押すと、その階層の下の候補を並べたメニューを開く。候補は Ctrl+→ の移動先と同じ (子フォルダと ZIP・PDF・EPUB・変換アーカイブ、同名の本の整理と並び順もツリー移動と同じ。Q3 の利用者決定)。左のフォルダツリー (実フォルダだけ) とは候補が違うが、列挙はツリー移動の判定を使うので、ツリーの列挙との共有は要らない。
- 隠し属性の扱いは一覧と同じ既存 helper (`fs_entry::should_hide_fs_entry`) に従う (System だけなら出す、Hidden + System は設定によらず出さない、Hidden は `show_hidden_files` が ON のときだけ出す)。Ctrl+→ は隠しフォルダにも止まるが、メニューは「見えるもの」を並べる。
- 実フォルダの項目は、マウスを重ねるとその下の候補をサブメニューで開く (ZipPla と同じ)。項目の左クリックはその場所への移動。深さの上限は置かない (開いた分だけ列挙する)。ZIP・PDF・EPUB などの項目は末端で、サブメニューを持たない (mIV は ZIP の中の階層を持つが、このメニューでは ZIP の中を展開しない。利用者決定 Q3)。
- egui 0.37 の `SubMenu::show(ui, &button_response, ..)` は、渡した行の hover で開き、左クリックの判定は呼び出し側に残せる (`vendor/egui/src/containers/menu.rs` の `SubMenu::show`)。項目は `Sense::click()` の高さ固定ResponseにButtonのrole・selectedを登録して描き、hover を `SubMenu::show` に使う。ただし egui の既定では、サブメニューのボタンの Enter / Space / クリックは「サブメニューへ入る」扱いで、メニューも閉じない (r1 レビュー P2-3)。そこで項目ごとに、`SubMenu::show` を呼ぶ前に自前で入力を分ける: 左クリック (`clicked_by(Primary)`) または、項目にフォーカスがある状態の Enter (キーを消費する) を移動として受け、移動を受けた描画では `SubMenu::show` を呼ばずに `ui.close()` で親を含むメニュー全体を閉じる (`SubMenu::show` が親へ伝える。`menu.rs` 782 付近)。→ はサブメニューを開く (egui の既定)。
- 今の場所に続く階層 (矢印の右の階層) と同じ項目は強調する。列挙の結果を `Ready` として採用した描画で 1 回だけ、その項目の行番号から ScrollArea の offset を設定する (開いた最初の描画は「読み込み中…」で行が無いため。`show_rows` は見えている行しか描かないので `scroll_to_me` は使えない)。その後の利用者のスクロールは保つ (r1 レビュー P2-6)。
- メニューの行は `menu_row_height` が実galley高＋上下1ptをGUIグリッドへ収め、行間は0。現在地は全面の選択塗りを使わず、12ptの左列の小さなマーカーと `strong_text_color` で示す（ui_fontsに太字専用familyはない）。右のサブメニュー印も描画三角形にし、hoverの塗りとキーボードfocusの塗り／枠は維持する。色は既存Visualsだけを使う。旧TextEditの履歴atomは別経路なので幅・字形・外観を変更しない。
- キーボードの ↑↓ は、`show_rows` で描かれていない行へ egui の既定のフォーカス移動では届かない。見えている端の行で ↑↓ を押したときは、自前で 1 行スクロールし、次の描画でその行にフォーカスを移す (列挙結果ごとの `pending_focus_row: Option<usize>`)。このとき、キーを消費するだけでなく、egui が描画後に読む既定の方向移動も取り消す (`ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None))`。取り消さないと見えている行の中で循環した移動先が次の pass に予約され、自前の移動と競合する。r2 レビュー P2)。端で ↑↓ を続けて押す試験を置く。見えている範囲の端を越えて移動できることをテストで確かめる。
- 列挙は §3 の worker。結果が来るまでは「読み込み中…」の無効な項目 1 つ。失敗は「開けません: <理由>」の無効な項目。候補が 0 件なら「フォルダがありません」。サブメニューも同じ。
- 件数が多い場合に備え、候補と「…」は `ScrollArea::show_rows` で描く。開いているフレームで wheel を消費する (coding-conventions の popup の規則)。項目名は最大幅 (420pt 程度) で省略し、hover で全文。
- トップレベル（候補・「…」・階層表示履歴）は従来どおり、`menu_height_below_anchor` でボタン下端＋gap（現行0）からviewport下端までからframe上下余白を引く。`show_owned_menu` のalignはBOTTOM_START／BOTTOM_ENDだけ。旧TextEdit履歴は別経路のまま。
- サブメニューは利用者のstage 6決定「上へずらして全部見せる」に従う。内容高は共通 `menu_content_height` の `行数×menu_row_height＋(行数−1)×行間`、上限はviewport全高−frame上下余白。短ければ全件の自然高、長ければ全高でスクロールする。egui既定と同じくclip済み行のinteract rectをmenu frame上下余白の合計の半分だけ縦へ広げ、その上端から始めて下端overflow分だけ上へ動かす。overflowがなければ子の先頭行は親行と揃う。横も同じ行rectの左右を基準とし、frame横余白の半分＋submenu_gapを加える。親の外枠やscrollbar幅を余分に加えない。配置済みArea・pivot・UiStackの参照や保存状態は使わない。`MenuSize` の幅／上限を `draw_directory`／`begin` へ渡し、`menu_scroll_area` のmin/maxと共有する。stride、採用時current reveal、キー、wheel、P2／P3は維持する。
- 子は親メニューの右を優先し、通常幅が右に入らなければ左へ出す。上下のalignは使わない。eguiのopt-in `SubMenu::side_popup(anchor, outer_width)` へ、先に上端を調整したanchorを渡す。eguiは横幅だけでRIGHT_START／LEFT_STARTを選び、古い記憶高が縦に収まらない場合でも左右の選択を誤らない。hover／focusは元のclip済み行Responseを使い、popupアンカーだけを分離する。指定なしのeguiメニューは従来どおり。[vendorパッチ記録](../vendor/egui/PATCHES.md)参照。
- 左右とも通常幅が入らない場合の規則は1つ: 子の右端をviewport右端へ固定し、親の名前開始列＋テキスト高1つ分までを残す位置より左へ出ないよう幅を縮める。親行右側との重なりは許し、名前先頭は見せる。右端固定＋幅上限だけで保存状態や別の上下配置を増やさず、再帰した子にも同じ規則を適用できるため。明示widthが変わったegui popupは幅が一致するまでのsizing passを非表示で行い、旧幅の描画で名前を覆わない。
- Pending採用／リサイズでは、共通 `layout_menu_contents` が描画前の割当高と描画後の実使用高に1物理pixelを超える差がある間だけ次のlayout用repaintを要求する。一致したら停止。これは予算の計算には使わず、記憶されたpopupの割当を新しい一定の内容高へ更新するため。空履歴のstatus labelも同じ処理で、行数による例外を作らない。安定した候補・「…」・履歴・サブメニューで `ctx.has_requested_repaint() == false` と8passの矩形一致、開いたままの幅／高さ縮小、Pending採用時だけのlayout要求を検査する。入力を再実行するdiscardは使わない。
- `show_rows` の overscan 行は clip 外にも配置されるため、`SubMenu::show` へ渡す Response の `rect` / `interact_rect` だけを viewport clip と交差させ、完全に clip 外なら呼ばない。可視部分の hover と既存のキー／クリック移動を維持し、開いた子の行が wheel で完全に表示外へ出るとその子も閉じる。原因と修正前の共有 runner 結果は [引き継ぎの追補](breadcrumb-999-handoff.md) を参照。
- 同じ可視性を行のフォーカス登録にも使う。完全にclip外の行は `Sense::hover()` とし、既存focusが残っていれば解放する。一部でも見える行だけclick／focusを登録するため、未フォーカスからの初回↓は可視行へ入り、→とEnterもその行に作用する。候補・再帰サブメニュー・「…」で共有し、初回進入用の状態は足さない。候補のselected属性は維持し、「…」の祖先項目は通常Buttonのlabeled属性だけを登録する。

### 2.6 移動

- 階層ボタン・「…」のメニュー・矢印のメニュー・サブメニューで選んだパスは、新しい `AddressBarNav::Breadcrumb(PathBuf)` で返し、2 か所の dispatch で `AddressEnterPhysical` と同じ処理 (`dispatch_address_input_with_scan_route(Physical(path), MainWorker)`) に渡す。場所欄にそのパスを入力して Enter したのと同じ規則 (履歴・検索の終了・仮想フォルダ・EPUB の変換・走査の worker) になり、別の移動規則を増やさない。variant を分けるのはログとテストで入口を区別するため。
- 選んだ時点で、開いているメニューはすべて閉じる (サブメニューの項目でも親まで明示的に閉じる。§2.5)。

## 3. 非同期の列挙

UI スレッドではフォルダの列挙・属性の取得をしない ([ui-responsiveness.md §4](ui-responsiveness.md#4-新機能追加時のチェックリスト))。メニューやサブメニューを開いたときだけ取りに行く (ZipPla は開くときに UI スレッドで同期列挙するが、mIV は worker に置く)。

```rust
pub(crate) struct BreadcrumbListings {
    options: crate::folder_tree::FolderTreeOptions, // 最初のメニューを開いた時点の設定の写し
    show_hidden_files: bool,
    by_dir: HashMap<PathBuf, BreadcrumbListing>,
}
struct BreadcrumbListing {
    seen_frame: u64, // この dir のメニューを最後に描いた cumulative_pass_nr
    state: BreadcrumbListingState,
}
enum BreadcrumbListingState {
    Pending { cancel: Arc<AtomicBool>, rx: mpsc::Receiver<Result<Vec<BreadcrumbEntry>, String>> },
    Ready(Vec<BreadcrumbEntry>),
    Failed(String),
}
struct BreadcrumbEntry { path: PathBuf, name: String, has_submenu: bool } // has_submenu = 実フォルダ
App::breadcrumb_listings: Option<BreadcrumbListings>
```

- メニューの描画で dir の結果を引く。`by_dir` に無ければ要求を出して `Pending` を入れる。描いた dir は `seen_frame` を更新する。
- 各描画の最後に、今の描画で描かれなかった dir (`seen_frame` が古い) は `cancel` を立てて `by_dir` から外す。どのメニューも開いていなければ `breadcrumb_listings = None`。この掃除は場所欄の描画の最後ではなく、ROOT の描画ごとに必ず通る位置 (`update_frame` の呼び出しの後の ROOT 共通の末尾、`src/app.rs` 108629 付近。場所欄を描かない描画・モーダルへの移行・全画面を含む) で行い、場所欄を描かなかった描画では全部を取り消して `None` にする (r1 レビューの総評)。開き直すたびに列挙し直す (古い結果を残さない)。サブメニューを閉じた dir も同じ規則で消える。
- `has_submenu` は列挙時に、既存の Ctrl ナビと同じ `fs_entry::classify_dir_entry(..).is_directory()` で決める (Windows のディレクトリの symlink・junction も実フォルダとして扱う。r1 レビュー P2-5)。UI では syscall をしない。
- worker は要求ごとの短命 thread (`breadcrumb-scan`)。`folder_tree` に、`sorted_subdirs_for_nav` と同じ候補判定を使い、`read_dir` の失敗を `Err` で返し、隠し項目を `fs_entry::should_hide_fs_entry` で落とし、実フォルダかどうかを返す関数 (`sorted_nav_candidates_listing(path, opts, show_hidden, cancel) -> io::Result<Vec<(PathBuf, bool)>>` の形) を足す。途中の取消は entry ごとに `cancel` を見る。候補判定がすでに行う I/O (RAR 等の header 読み取りなど) に、`Path::is_dir` などの追加の syscall を重ねない。cache・memo・anchor は渡さない (main の設定だけを使う)。終わったら送信して ROOT の repaint を要求する。
- UI はメニューの描画中だけ `try_recv` で受け取り、`Ready` / `Failed` に置き換える。
- マウスを項目の上で動かすとサブメニューが次々に開くので、要求も次々に出る。開いたサブメニューは 1 本の鎖 (egui は各段で開くサブメニューを 1 つだけ持つ) なので、外れたものは取消を立てる (取り消した thread は次の entry で終わるが、`read_dir` の最中なら返るまで残るので、生きている thread の数は鎖の深さに限られない)。ネットワークの場所が応答しないときは、`read_dir` が返るまで thread が残る。UI は待たず、join もしない (まれな失敗は割り切り。同じ場所への要求の重複は抑えない)。
- 階層ボタン自体と「…」のメニューは文字列だけで作るので列挙しない。
- 計装: `nav/breadcrumb_list` に件数・`ms`・成否・取消・深さを記録する。`nav/breadcrumb_open` に入口 (`segment` / `overflow` / `menu`) を記録する。

## 4. 状態の組み合わせを減らす検討 (CLAUDE.md「設計の簡素化」)

- 設定を足さない (利用者決定)。編集中の `Option` 1 つと、開いているメニューの間だけ生きる列挙結果 1 つを足す。階層ボタンか入力欄かは毎フレーム導出し、表示用の状態を保存しない。
- 移動は既存の Enter と同じ処理に渡し、移動中・失敗・キャンセルの扱いを新しく作らない。メニューを開いたまま移動が始まる組み合わせは、選んだ時点でメニューを閉じるので起きない。
- 列挙結果はメニューを開いている間だけ持ち、キャッシュの失効やフォルダ監視との整合を作らない (ZipPla はフォルダ監視で矢印の有効・無効を切り替えるが、mIV は開いたときに列挙するだけにする)。
- まれな失敗 (列挙が返らない・権限なし・消えたフォルダ) は「開けません」の表示で割り切り、再試行の仕組みを持たない。消えたフォルダへ移動したときは既存の「場所が見つかりません」の扱いになる。
- detached viewer・全画面・Remote は触らない (場所欄は main の一覧画面だけ)。

## 5. 永続データ

なし (設定・DB を足さない)。

## 6. 触る範囲 (見込み)

- `src/ui_main.rs`: `FolderTailPart::Input` の分岐、`AddressBarNav::Breadcrumb`。階層ボタン・矢印・「…」・入力域・メニューの描画は新しい module (`src/ui_main/address_breadcrumb.rs`) に分ける。
- `src/app.rs` / `src/app/update_phases.rs`: dispatch の 2 か所、`address_breadcrumb_edit` と `breadcrumb_listings` の field。
- `src/folder_tree.rs`: 列挙の関数。
- テスト: 場所欄をクリックして入力する既存テスト (`src/app/tests/typing/*`、`toolbar_bg_menu_1876_tests.rs`、`addr_click_after_fs_close.rs` 等) は、階層ボタンが出る場面では入力域をクリックする形に追従させる。期待を弱めない。
- 文書: マニュアル (一覧画面の場所欄の説明)、本書、`docs/ui-responsiveness.md` §4 への 1 段落、`docs/spec.md` の場所欄の節。

## 7. 検証 (受入条件)

- 単体: 階層の分け方 (ドライブ直下・深いパス・UNC・ZIP/PDF/EPUB が最後・末尾の区切り)、表示条件 (§2.2 の各条件、説明の文字列や検索中は入力欄)、幅の詰め方 (「…」に入る階層の数、今の場所の省略、入力域の最低幅)。
- 列挙: 一時フォルダで、子フォルダ・ZIP・隠しフォルダ・同名の本を作り、候補と並び順が Ctrl+→ の候補 (隠しの扱いを除く) と一致し、実フォルダだけ `has_submenu`。存在しないフォルダは `Err`。取消で途中終了する。
- 状態遷移 (egui の実入力): 入力域をクリック → 次の描画で入力欄・全文選択・フォーカス。その次の描画の文字 (Text)・貼り付け (Ctrl+V・Paste) は入力欄が受け、全文が置き換わり、一覧側の貼り付けは動かない。クリックの直後の ↓・←→ でフォーカスが欄から移らず、一覧の選択も動かない。press と release が同じ RawInput に入ったクリックでも、入力欄に変わった後にフォーカスが外れない。→ Esc で元の文字列の階層ボタンへ戻る。編集中にフォーカスを外すと戻る。Enter は今の確定処理に渡る。編集中に移動が完了して場所が変わった場合、ZIP の非同期列挙の採用で場所欄が書き換わった場合は、採用側の文字列を残す。入力域の右クリックで編集に入る (メニューは開かない)。入力欄の右クリックメニューを開いている間と、メニューだけを閉じる Esc では編集を終えない。場所欄を描かない描画を挟んでから戻ると編集を終える。アクセシビリティの click で編集に入る。Tab では入らない (アプリ全体の方針)。
- 移動: 階層ボタン・「…」の項目・矢印のメニューの項目・サブメニューの項目の左クリックが `AddressBarNav::Breadcrumb(path)` を返し、dispatch が `AddressEnterPhysical` と同じ要求 (同じパス・MainWorker) を出す。実フォルダの項目の hover でサブメニューが開き、左クリックでは移動する (サブメニューを開くだけにならない)。
- メニュー: 列挙中は「読み込み中…」、結果の受信で項目が出る、サブメニューを外れると その dir の要求の `cancel` が立つ、閉じると `breadcrumb_listings` が `None` になる。UI スレッドで列挙関数が呼ばれない (テスト用の呼び出し回数で確認)。
- 回帰: 説明の文字列の場面 (検索・コレクション・本棚・閲覧履歴など) では今の入力欄と同じ操作で入力できる。階層名・矢印の右クリックでツールバー背景のメニューが出ない。
- 小画面: 1093×614・UI 倍率 200% で、深いパスでも「…」・今の場所・入力域・履歴の ▼ が場所欄の中に収まり押せる。外側の Inline / NewRow / SeparateRows が切り替わる直前と直後の幅でも同じ。
- 階層の分け方の追加: ドライブ直下・UNC・`\\?\` の verbatim prefix の component 分割。実フォルダ `photos.zip` と変換元 `.7z` を開いたときの最後の階層の種別 (矢印の有無)。
- メニュー: サブメニューを持つ項目の左クリックと Enter が移動になり、親を含めメニューが閉じる (`ui.close()`。サブメニューを開くだけにならない)。→ でサブメニューが開く。`Ready` の採用時に今の階層の項目が見える位置になり、その後のスクロールは保たれる。見えている端を越えて ↑↓ で移動できる。
- スナップショット: 階層ボタンの表示 1 枚 (`tests/ui_snapshot.rs`)。
- `python scripts/check_ui_glyphs.py` (矢印・「…」のグリフは既存の UI で使っている字に揃え、新しい字はグリフ検査に従う)。

## 8. 利用者の判断 (2026-12-06、統括経由)

- Q1 場所欄との切り替え: **決定**。設定は足さず、階層ボタンの右に入力欄を置き、そこをクリックするとフルパスの 1 行の欄に切り替わる (ZipPla と同じ動き)。利用者の言葉: 「Zipplaをみると、右側にテキスト入力欄があり、そこをクリックすると階層化されたUIがきえて、１つのテキストボックスになり、フルパスになります。同じような動きにできれば、設定で切り替えられる必要はなさそうなので、階層ボタン＋入力欄で、入力欄クリックでモードが切り替わる形としたいです。」
- Q2 矢印のメニューの深さ: **決定**。「さらに下をサブメニューで」 (ZipPla と同じ形)。列挙は worker、開いたときだけ取りに行く。
- Q3 メニューに ZIP・PDF・EPUB を出すか: **決定 (2026-12-07)**。「パンくずメニューにZIP等も出す方で進めてください。」候補は Ctrl+→ の移動先と同じ。ZIP 等はメニューの末端の項目で、選ぶと仮想フォルダとして開く (中はサブメニューでたどらない)。左ツリーは実フォルダだけを出しているが、ずれても列挙は既存のツリー移動の判定を使うだけで、実装上の難しさはない。

## 9. ZipPla の調査 (2026-12-06、操作仕様の確認だけ)

- 原版 ZipPla の配布元はリンク切れで、原版ソースの公開先は確認できない。公開派生版 ZipPlaFork (GitHub `himamon/ZipPlaFork`、README に原版と同じ AGPL と記載、commit `07955f5267e2fb92d6fc6e40fde2507d8fb07b3b`) の `ZipPlaAddressBar.cs` を読んだ。コードは転用しない。逆コンパイルはしていない。
- 分かった動き: 階層ボタンの下に 1 つのテキスト欄があり、欄がフォーカスを得るとボタンを消して生のパスを出し、失うとボタンを作り直す。各階層の右に区切りの矢印があり、メニューは開くときに子を作る (UI スレッドで同期)。メニューはフォルダだけ (隠し・システムは除外、自然順)。子の無い階層の矢印はフォルダ監視で無効にする。幅が足りないときは末尾の階層を優先して表示し、先頭側を隠す。階層ボタンはドラッグでファイルのドロップを始め、右クリックにはパスのコピー等のメニューがある (mIV の v1 では入れない)。
- 確認できなかった点 (読んだ範囲外): 編集に入るクリック範囲の細部、全文選択の有無、Enter / Esc の扱い、編集に入るキー操作。mIV ではエクスプローラーの慣習 (全文選択、Esc で戻す) に合わせる。

## 10. 経緯

- 2026-12-05: 5ch 新スレ >>14 の要望をバックログに記録。2026-12-06 に v5.15.0 へ入れると利用者が決定。
- 2026-12-06: 本書 r1 (推奨案の前提)。同日、Q1・Q2 の利用者決定と ZipPla の調査を反映して r2。2026-12-07 に Q3 の決定を反映し、Sol の設計レビュー r1 を反映して r3、確認レビュー r2 を反映して r4 (編集開始は同じ描画での差し替えをやめ、クリックの次の描画から入力欄にする)。

## 11. 実装記録（2026-12-07、共有 runner 再確認待ち）

- keyboard owner fix round 4（HEAD `6a4e73f61`）: 開く pass の初期 cache に ApplicationShortcut が残る経路を修正。3種類を共通の `show_owned_menu` に接続し、egui の open 適用直後に cache を引き渡す。Modal／TextInput と他 surface の ApplicationShortcut は維持。閉鎖してもその pass の MainPopup は保持し、次 pass は従来の pass 資格と retained ID から再判定する。実 App の同一 RawInput に開くクリック＋F12／Delete／GridSelectAll を与える9通りと、open＋Esc、選択＋キー、cache の優先順と寿命の回帰を追加。toolbar 前の root handler／clipboard／拒否通知の先行処理と旧履歴の順序も照合した。実行結果は共有 runner 待ち。詳細・完全なテスト名・filter は [引き継ぎ](breadcrumb-999-handoff.md)。

- keyboard owner fix round 3（HEAD `078696c70`）: 利用者の方針に従い、MainPopup を全 ROOT/Main popup から §1.999 が導入した候補・祖先・階層表示の場所履歴だけへ限定。各メニューに専用の明示 ID を与え、パンくず module が ROOT の retained ID と既存の列挙要求から識別する。submenu は `.open(bool)` で描き、retained ID は親のものが残るので同じ分類で覆う。snapshot 入力は `breadcrumb_popup_open` とし、保存する flag／registry は増やさない。所有の順序を Modal → TextInput（全 phase）→ MainPopup → FocusedUi → ApplicationShortcut／Unclaimed とし、検索・facet の入力と Enter を戻す。FocusedUi よりは優先し、メニュー行のフォーカスから raw 一覧キーが再開しないようにする。既存 popup の Ctrl+O／Delete、実検索欄の context menu＋Enter、submenu 所有の回帰を追加。結合テストは誤った ini 名を型付き設定へ直し、期待は維持した。今回の実行結果は未確認。以前の追補の全 main popup を対象にする説明は、この限定規則で置き換える。詳細と filter は [引き継ぎ](breadcrumb-999-handoff.md)。

- gate fix round 2（HEAD `6a07d81ea`）: 前回の入口調査は `handle_keyboard` の外にある Global／一覧 shortcut phase、Everything、Delete を保護できていなかった。既存 pass owner に ROOT/Main 限定の `MainPopup` を追加し、App が採取する一時的な popup 観測から純粋関数で選ぶ。既存の keymap／main／shortcut permit／編集履歴の各投影と shortcut phase が同じ owner を使い、App gate の別個の popup 判定は撤去。閲覧 surface は ROOT の埋め込みを含め除外し、既存の全画面規則は変更しない。ツールバー dropdown 等の未フォーカス popup にあった既存の漏れも対象となり、開いている間の Ctrl+O・F12・検索・Delete 等は止まる。履歴／候補／祖先の pointer-opened・未フォーカス状態を実 App で検査するテストと、閉鎖後の再開、owner の scope／各投影の検査を追加した。詳細な入口別照合・歴史比較・filter は [引き継ぎ](breadcrumb-999-handoff.md)。本節の前回追補にある「App gate だけで十分」は、この追加修正で置き換える。

- 共通 keymap gate の回帰修正（HEAD `fe8fb3505`）: e75f96a10 で加えた一律の popup 拒否を `keymap_owner_blocks_shortcuts` から除去。場所欄メニューの raw ↓ と `GridOpenSelected` はどちらも `App::handle_keyboard` の既存 popup 拒否より後なので、その一覧入力 owner だけで保護できる。ROOT の埋め込み閲覧もあるため viewport ID だけの例外は加えず、閲覧側の既存のナビゲーション制限・seek-strip early return を維持した。unit test を実契約へ修正し、場所欄の履歴・候補・祖先メニューには F24 へ割り当て直した GridOpenSelected の非発火も追加検査。製品側の他の popup gate 呼出しも一覧操作の境界にあることを確認した。今回の修正後の実行結果は未確認。過去の記録にある App と共通 keymap の両方での popup 拒否は、この修正で App の一覧入力入口だけへ戻す。詳細・filter は [引き継ぎ](breadcrumb-999-handoff.md) を参照。

- fix round 4: HEAD `e75f96a10` の共有 runner は関連 lib 605件中603件成功・2件失敗、egui-ime 36件と snapshot 5件成功、warning gate 失敗。再帰した子メニューが親 ScrollArea より先に wheel を消費する不具合を、最上位 popup 描画後に消費する形へ修正。「…」の仮想行だけを420幅へ拡幅してクリック中心を clip 外へ出していた不具合を、候補メニューと同じ viewport 制約付き幅の外側適用へ修正した。入力到達と行の包含を検査して元のテスト期待を維持。不要な NodeT import 3箇所も除去。今回の修正後の実行結果は未確認。詳細は [引き継ぎ](breadcrumb-999-handoff.md) の round 4 追補を参照。

- HEAD `8fdc2fc9f` の共有 runner 結果を利用者から受領。コンパイル、egui-ime 33件、統合 snapshot は成功。関連 lib 366件のうち15件が失敗し、snapshot PNG の見た目は利用者が確認済み。今回の修正後のコンパイル・テストは未実行。原因・完全なテスト名・filter は [引き継ぎの runner 失敗追補](breadcrumb-999-handoff.md) に記録。
- テストのフォント初期化を既存 `ui_fonts::configure_fonts` に統一。実フォルダ `photos.zip` は既存の物理履歴 preflight の採用まで待つようテストを修正し、採用済みの種別を使う製品規則は維持。親ボタンの配置検査は入力域から編集を開始し、200% の幅検査は zoom 適用後の pass に viewport を設定する。
- 履歴 ▼ の ↓ が背面一覧へ先に届く不具合は、既存の popup 所有判定を App の raw 操作と keymap の入口でも使って修正。行にフォーカスを要求する前の候補・祖先メニューも同じ境界で保護する。IME helper のフォーカス復帰は、残っている矢印方向の解除とフィルタ付き取得を初回・復帰・retry・予約で共通化。新しい状態や永続データは増やさず、§2 の操作・表示条件を変更しない。

- 独立実装レビュー r1（Sol / xhigh、ACCEPT WITH CHANGES）を利用者から受領。P2 2件に対応し、フォールバック入力も実フォーカス・既存復帰契約・メニュー所有で維持するよう §2.1／§2.2 を修正。「…」と候補メニューの仮想行のキー処理を共通化した。App の状態や永続データは増やさず、祖先メニューのスクロール状態は実 popup の寿命にだけ束縛する。実入力の追加6テストと runner filter は [引き継ぎ](breadcrumb-999-handoff.md) の r1 追補を参照。修正後の独立レビュー結果は未受領。

- 設定・DB は追加していない。`address_breadcrumb_edit` と `breadcrumb_listings` は main の一時状態だけ。編集開始は release pass に全文選択を store し、id 版 IME helper で focus filter と文字入力契約を同時登録する。TextEdit は次 pass から描く。
- 最終階層の種別は既存の ZIP nav・変換元 override・EPUB lease・採用済みの directory scan/mtime・PDF rows/Document projection から導出する。拡張子や追加 syscall では判定しない。
- **コード上の前提の補足**: native ZIP の列挙開始は `zip_nav` を外し（`src/app.rs:42884`）、一覧を空にし、`current_folder` と `address` を ZIP 自身のパスへ先行更新する（同 `42936`、`42941`）。したがって §2.2 の「読み込み中は説明文字列で自然に除外」はこの経路には当てはまらない。表示の4条件は変更せず、既存 `zip_enumerate_pending.zip_path` と `current_folder` が一致する場合も仮想末端と判定する。新しい状態・待機中の操作制限は加えない。対応テストは `early_mounted_zip_pending_is_a_leaf_without_changing_display_conditions`。
- `update_zip_nav_address` の実呼出しは初回 ZIP 採用（`src/app.rs:43641`）と階層の再構築（同 `44115`）の2箇所。前者は `install_loading_items_inner`、後者は `install_new_items` を通り、共通の `install_new_items_inner` 内で世代が進む（同 `49003`）。そのため同 helper に別の編集終了処理は追加しない。世代を進めた ZIP 採用と編集終了の重なりをテストにした。
- `AddressBarNav::Breadcrumb` は2つの dispatch owner で Enter の Physical/MainWorker と同じ処理へ接続し、同 owner 内の context/grid sibling match も追従させた。背景 primary click が場所欄の上下余白を入力扱いにする既存 §1.748 の経路も、パンくずの入力域だけを同じ編集開始へ渡す。
- TextEdit の suffix と不可分だった履歴 ▼ には、階層表示を保ったまま開ける `ui_history_field::show_button` を追加。選択は既存 `RecentFolder`、上下は端で停止、Enter は選択、文字入力の予約は作らない。入力欄表示の既存 suffix と予約経路は維持する。
- 非同期列挙は `folder_tree` の Ctrl ナビと候補判定・同名整理・ソートを共有する。隠し除外と read_dir の Err はパンくず側だけに適用し、Ctrl ナビの既存規則は変えない。ROOT の共通末尾で描かなかった dir の取消・破棄を行う。
- 実装担当が作業中に別コンテキストで行った自己確認 (正式の独立レビューではない) で、P2 2件 (履歴付き横間隔の予約漏れ、ZIP early-mount の末端誤判定) と履歴 helper の接続を直した。これはビルド・テスト・実機での確認を意味しない。
- §7 の単体・列挙・実入力・メニュー・幅・回帰のテストと snapshot 定義を追加。`cargo fmt` と UI グリフ検査は実施。利用者の指定により実装側では cargo のビルド・テスト・check・clippy、製品 exe の起動、commit・ブランチ操作は実施していない。共有 runner の既受領結果と今回の再実行対象は本節冒頭・引き継ぎを参照。

## 12. §1.1035 ドライブの ▶ (2026-12-10、設計 r10)

要件の正本は [next-release-backlog.md §1.1035](next-release-backlog.md)。利用者の報告 (v6 試用版): 各階層の ▶ からは下のフォルダを選べるが、最初のドライブ名 (`E:`) の左には何も無く、ドライブを替えるには左の「場所▼」を使うしかない。エクスプローラーのアドレスバーの左端と同じく、階層ボタンの最も左に ▶ を足し、ドライブの一覧を出す。§2〜§4 の規則 (表示条件・移動・所有・非同期の列挙・計装) はそのまま使い、ここには差分だけを書く。

### 12.1 表示条件と位置

- 表示条件は §2.2 と同じ。階層ボタンを描くときは常に、帯の最も左にドライブの ▶ を 1 つ置く。入力欄 (説明の文字列・編集中・検索中・★固定・ドライブ一覧の表示中・ZIP 内の階層) では出さない (§2.2 で入力欄に落ちる場面は今のまま)。
- UNC (`\\server\share`) と、最後の階層が ZIP・PDF・EPUB の場合も同じに出す。▶ の意味は「一番上の場所 (ドライブ) を選ぶ」で、最初の階層の種類によらない。UNC でだけ出さない分岐は作らない。
- 位置は「…」より左。幅が足りないときも「…」に畳まず、常に見せる (§2.4 の「…」の予約と同じく先に予約する)。帯の並びは `[▶ ドライブ][…][階層][▶]…[今の場所][▶?][入力域]`。
- 見た目は他の矢印と同じセル (`ARROW_CELL_WIDTH`、閉じているとき右向き・開いているとき下向きの描画三角形、開いたセルの塗り、帯の区切り)。新しいグリフは使わない。hover は「ドライブ」、アクセシビリティは `Role::Button` の labeled「ドライブ」。
- 幅: `minimum_width` に `ARROW_CELL_WIDTH` を足し、外側の Inline / NewRow / SeparateRows の判定もこの最小幅で決まる (§2.4 と同じ経路)。`show` は帯の幅からこのセルを引いた残りで `fit_widths` を計算し、入力域の最低幅・「…」の予約・今の場所の省略の規則は変えない。
- 右クリック・ドラッグ・中クリック・ホイールは他の矢印と同じく何もしない (§2.1 の表)。キー操作 (場所欄やこの ▶ へ入るキー) は足さない。

### 12.2 メニュー

- ▶ を押すと、ドライブの一覧を候補メニュー (§2.5) と同じ描き方で出す。行は `C:` のようにドライブ名 (`segments` の最初の階層と同じ表示名)、hover はルートのパス (`C:\`)。今の場所のドライブ (`segments[0].path` と `path_eq` で一致する行) を強調し、`Ready` の採用時に 1 回だけその行が見える位置にする (§2.5 と同じ)。UNC・verbatim prefix で一致する行が無いときは強調せず先頭から。
- 各ドライブ行は実フォルダの行と同じに扱う (`has_submenu = true`)。hover / → でそのドライブのルートの候補をサブメニューで開き (§2.5 の候補メニューと同じ列挙・規則)、左クリック・Enter でそのドライブのルートへ移動する。サブメニューの規則 (深さ・配置・キー・wheel) は §2.5 のまま。
- 選んだパスは §2.6 と同じ `AddressBarNav::Breadcrumb(root)` で返し、`dispatch_address_input_with_scan_route(Physical, MainWorker)` に渡す。メディアの無い CD ドライブや切断されたネットワークドライブを選んだときは、他の階層ボタンの移動と同じく、MainWorker の走査の失敗として既存の通知「フォルダを読み取れませんでした」(`src/app.rs` の `scan_error_message`) になる (場所欄の Enter は先に UI で同期の resolver を通して「場所が見つかりません」を出すが、パンくずの移動はその前処理を通らない。§2.6 から同じ)。UI での事前確認や新しい失敗処理は足さない。「場所▼」のドライブ行が使う `resolve_folder_bar_nav_path` (UI スレッドで `is_file` 等を呼ぶ) は通らない。
- 所有: 専用の retained popup ID (`address_breadcrumb_drives_popup`) を `show_owned_menu` で開き、`owns_root_popup` にこの ID を足す (「…」の ID と同じく固定 ID を直接比べる)。§2.5 の MainPopup の所有・キーの規則をそのまま受ける。
- 空の一覧は「ドライブがありません」、失敗は「開けません: <理由>」、待ち中は「読み込み中…」(§2.5 と同じ無効な行)。

### 12.3 ドライブ一覧の取得

- 取得経路は「場所▼」のドライブ行・ドライブ一覧の表示と同じ `crate::known_folders::available_drives()` (`GetLogicalDrives` + `GetDriveTypeW` で `DRIVE_UNKNOWN`・`DRIVE_NO_ROOT_DIR` を除く)。列挙の規則を別に持たない。
- UI スレッドでは呼ばない。§3 の `breadcrumb-scan` の短命 thread で呼ぶ (「場所▼」は開くときに UI スレッドで呼ぶが、ネットワークドライブの応答が遅い環境で UI を待たせないため、パンくずでは worker に置く。「場所▼」側の経路は今回変えない)。
- `BreadcrumbListings::by_dir` の key を、パスの文字列の特別な値 (sentinel) にせず、型で分ける: `enum BreadcrumbListingKey { Dir(PathBuf), Drives }`。`request`・`draw_directory`・`cleanup`・`owns_root_popup`・Drop の取消は同じ仕組みを使い、Drives は worker の中身だけが違う (ドライブ一覧の取得 → `BreadcrumbEntry { path: root, name: ドライブ名, has_submenu: true }`)。ドライブのルートの子は `Dir(root)` の通常の要求。
- 取消: `available_drives()` は途中で取り消せないので、返った後に取消を見て送らない (§3 と同じ。thread は join しない)。
- テスト用に、取得関数を `BreadcrumbListings` が持つ関数ポインタ (既定は `available_drives`) で差し替えられるようにする。テストの関数は呼ばれた thread 名が `breadcrumb-scan` であることを記録し、UI スレッドで呼ばれないことを確かめる。実機のドライブ構成にテストを依存させない。
- 計装: `nav/breadcrumb_list` は label `drives`、項目は §3 と同じ (件数・ms・成否・取消・深さ 0) に `kind: "drives"` を足す。`nav/breadcrumb_open` の入口は `drives` (ドライブ行の移動)。

### 12.4 状態の組み合わせを減らす検討

- 新しい状態・設定・永続データを足さない。表示は §2.2 の導出のまま、メニューの寿命は既存の列挙結果 1 つ (key の種類が 1 つ増えるだけ)。ドライブ一覧をキャッシュせず、開くたびに取り直す (ドライブの抜き差しの監視を作らない)。
- UNC だけ出さない・幅不足で「…」に畳む、といった分岐は作らない (常に左端に 1 つ)。
- まれな失敗 (ドライブの取得が返らない・ルートが読めない) は §4 と同じ割り切り (「開けません」の表示、再試行なし)。

### 12.5 今の使い方との違い

- 階層ボタンの表示で、ドライブ名が 14pt 右へずれる。場所欄の最小幅が 14pt 増え、外側の折り返しの切り替わる幅がその分だけ変わる。これまで帯の左端をクリックするとドライブのルートへ移動したが、その位置は ▶ (メニュー) になる。幅の境界付近では、これまで帯に見えていた祖先の階層が 1 つ「…」へ入り、そこへの移動に 1 操作増える場合がある。また外側の折り返し (Inline → NewRow) が 14pt 早く起きる幅では、ツールバーが 1 行増えて一覧の表示高さがその分減る。ほかの操作・キー・入力への切り替えは変わらない。どれも小さく、ドライブを 1 操作で替えられる利点の方が大きいと判断し、利用者への事前相談はしない (このコストは統括へ報告する。設計レビュー r1 の P3)。

### 12.6 検証 (追加分)

- 単体: Drives の要求が worker で取得関数を呼び、UI スレッドで呼ばない (差し替えた関数で thread 名を確認)。行の名前・パス・`has_submenu`。空・失敗の表示。`cleanup` で描かなかった Drives の要求が取り消され `None` になる。
- 描画: ドライブのパス・深いパス (「…」あり)・UNC・ZIP が最後の各場合で、▶ が帯の最も左にあり、「…」より左。`minimum_width` が 14pt 増え、200% 倍率・1093×614 でも ▶・「…」・今の場所・入力域・履歴の ▼ が帯の中に収まって押せる (§7 の小画面の検査に足す)。
- メニュー: ▶ のクリックで開き (owns_root_popup が true)、Pending→Ready、今のドライブの行が強調され採用時に見える。行の左クリック・Enter が `navigation = Some(root)` を返し全メニューを閉じる。hover・→ でルートの子のサブメニューが開く (`Dir(root)` の要求)。閉じると Drives の要求が取り消される。
- App: メニューのドライブ行の選択が `AddressBarNav::Breadcrumb(root)` になり、Enter と同じ Physical / MainWorker の要求を出す。
- 回帰: §1.999 の既存のパンくずのテスト (幅・メニュー・所有・wheel・キー) を期待を弱めずに通す。位置で押している検査は ▶ の分だけ追従させる。
- 所有・wheel (設計レビュー r1 の P2): 既存のパラメータ化された所有・wheel の試験 (`src/app/tests/address_breadcrumb_tests.rs` の history / children / overflow の 3 種、`src/ui_main/address_breadcrumb.rs` の wheel の試験) に `drives` を加える。開くクリックと同じ RawInput の Delete / F12 等が背面へ届かない、未フォーカスで開いた間も所有を保つ、閉じた後に所有を返す、Line / Point の wheel が背面の一覧へ流れない、を受入条件とする。
- スナップショット: 既存の階層ボタンの PNG は ▶ の分だけ変わるので更新して目視する。ドライブの一覧を開いた状態の 1 枚 (`folder_address_breadcrumb_drives_light`、差し替えた一覧 `C:`・`D:`・`E:` で `E:` が今の場所) を足す。
- テストの fixture は、ドライブ一覧の取得を差し替えるだけでなく、各ドライブのルートの `Dir(root)` にも空か固定の `Ready` を入れておき、hover・→ でルートの子を開いても実 worker・実ドライブに触れないようにする (設計レビュー r1 の P3)。
- `python scripts/check_ui_glyphs.py`。

### 12.7 実装記録（2026-12-10、共有 runner 検証待ち）

- 独立レビュー r1 の P2 対応: `src/app.rs` の変換対象判定を `format = Some` → ファイル種別の順にし、分岐結果を保ったまま拡張子なしのフォルダ・ドライブルートで不要な UI 属性取得と `PathIsFile` span を省いた（`Some` なら従来と同じ種別判定、`None` なら従来も今回も分岐しない）。App のクリック／Enter 試験に属性取得回数不変を追加し、親フォルダ復帰試験は `PathIsFile` の段が無いことへ追従、後段の属性取得は `auto_fullscreen` が真のときだけで通常の場所欄・パンくずは `false` を渡すため変更していない（今回のコンパイル・テストは未実行）。

- `address_breadcrumb.rs` の帯の先頭に専用 popup ID のドライブセルを追加し、`minimum_width` は 14pt 増、`show` はそのセルを先に引いて `fit_widths` を呼ぶ。表示条件と `AddressBarNav::Breadcrumb` からの既存 dispatch は変更していない。
- `BreadcrumbListingKey::{Dir, Drives}` で要求を分け、取得関数ポインタは既定の `known_folders::available_drives` を worker 内でだけ呼ぶ。取消確認・結果の採用・可視行の描画・閉鎖時の破棄は既存 owner を共用する。`nav/breadcrumb_list` は label / kind が `drives`、ドライブ行の `nav/breadcrumb_open` は source が `drives`。
- 所有・ホイールの既存のパラメータ試験に Drives を追加した。worker の呼出 thread・取消後の送信抑止、空／失敗、採用時 reveal、選択、hover／→ の `Dir(root)`、UNC／verbatim、小画面200%を追加。App では固定のルート行を選び、既存の MainWorker 走査と採用まで検査する定義を追加した。
- snapshot は固定の `C:` / `D:` / `E:` と各 `Dir(root)` の空の Ready を注入した `folder_address_breadcrumb_drives_light` を追加。PNG の生成・既存画像の更新・目視・通常比較は設計担当の共有 runner が行う。
- 設計の変更なし。コード上の補足: `available_drives()` は `Result` でなく `Vec<PathBuf>` を返すため関数ポインタも `fn() -> Vec<PathBuf>` とした。取得に独自のエラー分類は加えず、失敗表示は既存の worker 開始失敗／切断と `Failed` state を使い、テストではエラーを注入する。
- 変更ファイル・テストの完全名・runner filter・未確認事項は [§1.1035 引き継ぎ](breadcrumb-999-handoff.md#追補-11035-ドライブの--2026-12-10) に記録する。実装担当は依頼どおり cargo の build/test/check/clippy・製品起動・git の commit/branch/reset/stash を実行しない。独立実装レビューは別担当へ引き継ぐ。
