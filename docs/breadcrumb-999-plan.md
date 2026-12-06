# §1.999 場所の階層ボタン (パンくず) の設計

- 状態: 設計 r2 (2026-12-06)。利用者判断は §8。Q1 (切り替え方)・Q2 (サブメニュー) は決定、Q3 (メニューに ZIP・PDF・EPUB を出すか) は回答待ちで、本書は推奨案 (出す) で書いている。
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

- 入力域は、階層ボタンの右の残り幅全部 (最低幅 `interact_size.x * 3` 程度を確保し、足りなければ §2.4 で階層を詰める)。入力欄と同じ枠・背景で描き、hover でテキストカーソル (`CursorIcon::Text`) を出す。
- 入力域を左クリックすると編集に入る。その描画で編集の状態を作り、同じ描画の中で入力欄に差し替えて描き、フォーカスを要求して全文を選ぶ (`search_request::apply_select_all` と同じ方法)。フォーカス要求は既存の `claim_pending_text_input_focus` を通し、クリックの直後に打った文字が失われないことをテストで確かめる。
- 編集は Enter (今の確定処理)・Esc・フォーカスを失う、のどれかで終わる。Esc とフォーカス喪失では、編集に入ったときの場所がまだ今の場所なら `App::address` を入る前の文字列に戻す。移動が終わって場所が変わっていれば、移動側が書いた文字列をそのまま残す。
- 編集中の状態は `App::address_breadcrumb_edit: Option<AddressBreadcrumbEdit>` の 1 つだけ。`AddressBreadcrumbEdit { entry_address: String, entry_folder: Option<PathBuf> }`。表示は「`Some` か、§2.2 を満たさないなら入力欄」で毎フレーム導出し、bool を別に持たない。
- 今の使い方との違い (利用者は承知の上で決定): これまでは欄のどこをクリックしてもカーソルが置かれたが、階層ボタンの表示では、左側の階層名のクリックはその場所への移動、矢印のクリックはメニューになる。入力に入るのは入力域のクリックだけ。

入力に入る経路の扱い:

| 操作 | 階層ボタンの表示での扱い |
| --- | --- |
| 入力域の左クリック | 編集に入る (全文選択) |
| 入力域の左ドラッグ | 押した時点で編集に入る (全文選択)。ドラッグでの部分選択は、入力欄に変わった後のドラッグで行う (押した描画でまだ TextEdit が無いため) |
| 入力域の右クリック | 編集に入り (全文選択)、同じ描画で今の入力欄の右クリックメニューを開く。開けない場合は編集に入るだけにせず、テストで開くことを確かめる |
| 階層名・矢印の右クリック | 何もしない (v1)。ツールバー背景の右クリックメニュー (§1.876) が出ないこと (場所欄の矩形は今も背景メニューの対象外) をテストで確かめる |
| 階層名のドラッグ | 何もしない (ファイルのドラッグは始めない。v1) |
| 中クリック・ホイール | 何もしない (ホイールは今の場所欄と同じく下へ流さない扱いを変えない) |
| キー操作 (Ctrl+L・F4・Alt+D など) | 今は場所欄へ入るキーが無いので、追加しない。Tab のフォーカス移動では階層ボタン・矢印・入力域を通常の egui の順で通り、入力域で Enter / Space を押すと編集に入る (アクセシビリティの click と同じ扱い) |
| 履歴の ▼ | 今と同じメニュー (選択は今と同じ `RecentFolder`)。押しても入力欄の表示へは切り替えない |

### 2.2 階層ボタンを出す条件

次をすべて満たすときだけ階層ボタンを出す。満たさなければ入力欄を出す (説明の文字列を今どおり見せる)。

1. `address_breadcrumb_edit` が `None`
2. `effective_folder()` が `Some(path)`
3. `App::address` が `path.to_string_lossy()` と一致する (場所欄が「今の場所のパスそのもの」を表示しているときだけ、そのパスを階層に分けて描く)
4. 検索中 (`global_search.active` / ローカル検索) でない、スナップショットでない

3 によって、検索結果・コレクション・本棚・閲覧履歴・ブックマーク・スマートフォルダ・読み込み中の表示は、個別に列挙しなくても入力欄に落ちる。4 は、検索の中でパスが一致する場合でも、検索の戻り規則を階層ボタンから迂回させないための明示の除外。入力欄に落ちる場面では今の使い方がそのまま残る。

### 2.3 階層の分け方

`path.components()` から階層を作る。

- ドライブ直下: `C:\` を 1 つ目の階層 (表示名 `C:`)。
- UNC: `\\server\share` を 1 つ目の階層 (表示名もそのまま)。サーバーの共有一覧は列挙しない。
- 以降は 1 component ずつ。各階層は、その階層までのパス (`PathBuf`) と表示名を持つ。
- 最後の階層 (今の場所) もボタンにし、押すとその場所を開き直す (ZipPla・エクスプローラーと同じ。移動は §2.6 と同じ経路)。
- 矢印は、実フォルダの階層の右に置く。最後の階層が ZIP・PDF・EPUB などなら、その右には置かない。最後の階層が実フォルダなら、その右の矢印で子を選べる。
- 判定は文字列だけで行う: 最後の階層は `folder_tree::is_open_as_container` 等の拡張子判定で ZIP 等か決める。途中の階層は実フォルダとして扱う。UI スレッドで `is_dir` 等の syscall をしない。

### 2.4 幅が足りないとき

- 各ボタンの幅を測り、入力域の最低幅を引いた残りに、右端 (今の場所) から左へ詰めて入る分だけ出す。入らない先頭側の階層は 1 つの「…」ボタンにまとめ、押すとそれらの階層を上から並べたメニューを出す (選ぶとその場所へ移動)。ZipPla は先頭側を隠すだけだが、mIV では隠した階層にも届くようにする。
- 今の場所だけでも入らないときは、その表示名を省略記号付きで縮め、hover で全文を出す。
- 各階層のボタンの hover はその階層のフルパス。

### 2.5 矢印のメニューとサブメニュー (Q2、利用者決定)

- 矢印を押すと、その階層の下の候補を並べたメニューを開く。候補は Q3 の推奨 (Ctrl+→ の移動先と同じ = 子フォルダと ZIP・PDF・EPUB・変換アーカイブ、同名の本の整理と並び順もツリー移動と同じ) で書く。Q3 が「フォルダだけ」なら左ツリーと同じ列挙 (`scan_complete_listing`) に替える。
- 隠し・システム属性の項目は `show_hidden_files` が OFF なら出さない (一覧と同じ見え方。Ctrl+→ は隠しフォルダにも止まるが、メニューは「見えるもの」を並べる)。
- 実フォルダの項目は、マウスを重ねるとその下の候補をサブメニューで開く (ZipPla と同じ)。項目の左クリックはその場所への移動。深さの上限は置かない (開いた分だけ列挙する)。ZIP・PDF・EPUB などの項目は末端で、サブメニューを持たない (mIV の ZIP は中のフォルダを階層として持たない)。
- egui 0.37 の `SubMenu::show(ui, &button_response, ..)` は、渡したボタンの hover で開き、左クリックの判定は呼び出し側に残せる (`vendor/egui/src/containers/menu.rs` の `SubMenu::show`)。項目は自前の `Button` を描き、その response の `clicked_by(Primary)` を移動に、hover を `SubMenu::show` に使う。キーボードでは → でサブメニュー、Enter で移動 (egui の既定)。
- 今の場所に続く階層 (矢印の右の階層) と同じ項目は強調し、開いた最初のフレームでその項目が見える位置までスクロールする。
- 列挙は §3 の worker。結果が来るまでは「読み込み中…」の無効な項目 1 つ。失敗は「開けません: <理由>」の無効な項目。候補が 0 件なら「フォルダがありません」。サブメニューも同じ。
- 件数が多い場合に備え、メニュー本体は高さを画面の 60% までにした `ScrollArea::show_rows` で描く (表示中の行だけ描く)。開いているフレームで wheel を消費する (coding-conventions の popup の規則)。項目名は最大幅 (420pt 程度) で省略し、hover で全文。

### 2.6 移動

- 階層ボタン・「…」のメニュー・矢印のメニュー・サブメニューで選んだパスは、新しい `AddressBarNav::Breadcrumb(PathBuf)` で返し、2 か所の dispatch で `AddressEnterPhysical` と同じ処理 (`dispatch_address_input_with_scan_route(Physical(path), MainWorker)`) に渡す。場所欄にそのパスを入力して Enter したのと同じ規則 (履歴・検索の終了・仮想フォルダ・EPUB の変換・走査の worker) になり、別の移動規則を増やさない。variant を分けるのはログとテストで入口を区別するため。
- 選んだ時点で、開いているメニューはすべて閉じる (egui の menu の通常の閉じ方)。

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
- 各描画の最後に、今の描画で描かれなかった dir (`seen_frame` が古い) は `cancel` を立てて `by_dir` から外す。どのメニューも開いていなければ `breadcrumb_listings = None`。開き直すたびに列挙し直す (古い結果を残さない)。サブメニューを閉じた dir も同じ規則で消える。
- `has_submenu` は列挙時の `entry.file_type()` (実フォルダか) で決め、UI では syscall をしない。
- worker は要求ごとの短命 thread (`breadcrumb-scan`)。`folder_tree` に、`sorted_subdirs_for_nav` と同じ候補判定を使い、`read_dir` の失敗を `Err` で返し、隠し項目を `show_hidden_files` で落とし、実フォルダかどうかを返す関数 (`sorted_nav_candidates_listing(path, opts, show_hidden, cancel) -> io::Result<Vec<(PathBuf, bool)>>` の形) を足す。途中の取消は entry ごとに `cancel` を見る。終わったら送信して ROOT の repaint を要求する。
- UI はメニューの描画中だけ `try_recv` で受け取り、`Ready` / `Failed` に置き換える。
- マウスを項目の上で動かすとサブメニューが次々に開くので、要求も次々に出る。開いたサブメニューは 1 本の鎖 (egui は各段で開くサブメニューを 1 つだけ持つ) なので、同時に生きる要求は鎖の深さまでで、外れたものは取消を立てる。ネットワークの場所が応答しないときは、`read_dir` が返るまで thread が残る。UI は待たず、join もしない (まれな失敗は割り切り。同じ場所への要求の重複は抑えない)。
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
- 状態遷移 (egui の実入力): 入力域をクリック → 入力欄・全文選択・フォーカス、クリック直後に打った文字が入る → Esc で元の文字列の階層ボタンへ戻る。編集中にフォーカスを外すと戻る。Enter は今の確定処理に渡る。編集中に移動が完了して場所が変わった場合は、移動側の文字列を残す。入力域の右クリックで編集に入り、右クリックメニューが開く。Tab で入力域へ移って Enter で編集に入る。
- 移動: 階層ボタン・「…」の項目・矢印のメニューの項目・サブメニューの項目の左クリックが `AddressBarNav::Breadcrumb(path)` を返し、dispatch が `AddressEnterPhysical` と同じ要求 (同じパス・MainWorker) を出す。実フォルダの項目の hover でサブメニューが開き、左クリックでは移動する (サブメニューを開くだけにならない)。
- メニュー: 列挙中は「読み込み中…」、結果の受信で項目が出る、サブメニューを外れると その dir の要求の `cancel` が立つ、閉じると `breadcrumb_listings` が `None` になる。UI スレッドで列挙関数が呼ばれない (テスト用の呼び出し回数で確認)。
- 回帰: 説明の文字列の場面 (検索・コレクション・本棚・閲覧履歴など) では今の入力欄と同じ操作で入力できる。階層名・矢印の右クリックでツールバー背景のメニューが出ない。
- 小画面: 1093×614・UI 倍率 200% で、深いパスでも「…」・今の場所・入力域・履歴の ▼ が場所欄の中に収まり押せる。
- スナップショット: 階層ボタンの表示 1 枚 (`tests/ui_snapshot.rs`)。
- `python scripts/check_ui_glyphs.py` (矢印・「…」のグリフは既存の UI で使っている字に揃え、新しい字はグリフ検査に従う)。

## 8. 利用者の判断 (2026-12-06、統括経由)

- Q1 場所欄との切り替え: **決定**。設定は足さず、階層ボタンの右に入力欄を置き、そこをクリックするとフルパスの 1 行の欄に切り替わる (ZipPla と同じ動き)。利用者の言葉: 「Zipplaをみると、右側にテキスト入力欄があり、そこをクリックすると階層化されたUIがきえて、１つのテキストボックスになり、フルパスになります。同じような動きにできれば、設定で切り替えられる必要はなさそうなので、階層ボタン＋入力欄で、入力欄クリックでモードが切り替わる形としたいです。」
- Q2 矢印のメニューの深さ: **決定**。「さらに下をサブメニューで」 (ZipPla と同じ形)。列挙は worker、開いたときだけ取りに行く。
- Q3 メニューに ZIP・PDF・EPUB を出すか: **回答待ち**。調査結果と推奨 (出す。本を開いているとき、パンくずの最後の本の左の矢印で隣の本を選べるため。候補は Ctrl+→ と同じ) を統括へ送った。左ツリーは実フォルダだけを出しており、ずれても列挙は既存の 2 種類のどちらかを使うだけで、実装上の難しさはない。

## 9. ZipPla の調査 (2026-12-06、操作仕様の確認だけ)

- 原版 ZipPla の配布元はリンク切れで、原版ソースの公開先は確認できない。公開派生版 ZipPlaFork (GitHub `himamon/ZipPlaFork`、README に原版と同じ AGPL と記載、commit `07955f5267e2fb92d6fc6e40fde2507d8fb07b3b`) の `ZipPlaAddressBar.cs` を読んだ。コードは転用しない。逆コンパイルはしていない。
- 分かった動き: 階層ボタンの下に 1 つのテキスト欄があり、欄がフォーカスを得るとボタンを消して生のパスを出し、失うとボタンを作り直す。各階層の右に区切りの矢印があり、メニューは開くときに子を作る (UI スレッドで同期)。メニューはフォルダだけ (隠し・システムは除外、自然順)。子の無い階層の矢印はフォルダ監視で無効にする。幅が足りないときは末尾の階層を優先して表示し、先頭側を隠す。階層ボタンはドラッグでファイルのドロップを始め、右クリックにはパスのコピー等のメニューがある (mIV の v1 では入れない)。
- 確認できなかった点 (読んだ範囲外): 編集に入るクリック範囲の細部、全文選択の有無、Enter / Esc の扱い、編集に入るキー操作。mIV ではエクスプローラーの慣習 (全文選択、Esc で戻す) に合わせる。

## 10. 経緯

- 2026-12-05: 5ch 新スレ >>14 の要望をバックログに記録。2026-12-06 に v5.15.0 へ入れると利用者が決定。
- 2026-12-06: 本書 r1 (推奨案の前提)。同日、Q1・Q2 の利用者決定と ZipPla の調査を反映して r2。
