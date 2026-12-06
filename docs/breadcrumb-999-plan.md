# §1.999 場所の階層ボタン (パンくず) の設計

- 状態: 設計 r1 (2026-12-06)。利用者判断 Q1〜Q3 は統括へ問い合わせ中で、本書は推奨案 (Q1 A・Q2 A・Q3 A) を前提に書いている。回答が違えば §8 を直してから実装へ進む。
- 要件の正本: [next-release-backlog.md §1.999](next-release-backlog.md)。ZipPla (AGPL の公開派生版) は操作仕様の参考だけで、コードは使わない。
- 関係する文書: [ui-responsiveness.md §4](ui-responsiveness.md#4-新機能追加時のチェックリスト)、[virtual-folders.md](virtual-folders.md)、[ui-sync-853-plan.md](ui-sync-853-plan.md) (直接移動の worker)、[folder-tree-children-indicator-plan.md](folder-tree-children-indicator-plan.md) (左ツリーの子フォルダ列挙)。

## 1. 現状 (コード)

- 場所欄は `App::render_address_bar` (`src/ui_main.rs`) の `FolderTailPart::Input` で、`crate::ui_history_field::show_singleline` の単一行入力欄 (`Id::unique("folder_address_input")`) を描く。文字列の正本は `App::address`。
- Enter は `AddressBarNav::AddressEnterPhysical(path)` を返し、`dispatch_address_input_with_scan_route(Physical(path), MainWorker)` へ渡る (`src/app.rs` の nav 処理と `src/app/update_phases.rs` の 2 か所)。ZIP・PDF・EPUB のパス、検索の終了、履歴の記録、走査の worker 化は、この経路がすでに扱っている。
- 「今の場所」は `App::effective_folder()` (`archive_source_override` 優先、ドライブ一覧では `None`)。`App::address` は物理フォルダ・ZIP・PDF を開いたときにそのパスの文字列 (`to_string_lossy`) になり、検索・コレクション・本棚・閲覧履歴・ブックマーク・スマートフォルダ・読み込み中などでは説明の文字列になる。
- 子フォルダの列挙: Ctrl+→ などの移動は `folder_tree::sorted_subdirs*` (実フォルダ + ZIP/PDF/EPUB/変換アーカイブ、同名の本の整理、ツリーの並び順)。左のフォルダツリーは `folder_pane` の `scan_complete_listing` (実フォルダだけ)。どちらも UI スレッドでは呼ばない。
- 場所欄に出す部品の表示切り替えは、ツールバーの表示設定の popup (`draw_folder_bar_settings_contents`) の checkbox で持つ (`show_address_bar_*`)。

## 2. 決めること (推奨案)

### 2.1 切り替え方 (Q1 A)

表示設定の popup に checkbox「場所を階層ボタンで表示」を足す。設定は `show_address_bar_breadcrumb: bool` (既定 `false`、`#[serde(default)]`)。既定では今の入力欄のままで、リリース済みの使い方は変わらない。

ON のとき、場所欄は次の 2 つの表示のどちらかになる。

| 表示 | 条件 | 中身 |
| --- | --- | --- |
| 階層ボタン | 設定 ON、編集中でない、§2.2 の条件を満たす | 階層名のボタンと、その間の矢印。右の空き部分 |
| 入力欄 | それ以外 | 今の入力欄そのもの (履歴の ▼ を含む) |

- 右の空き部分をクリックすると編集に入り、入力欄に変わって全文を選んだ状態でフォーカスする (エクスプローラーと同じ)。
- 編集は Enter (今の確定処理)・Esc・フォーカスを失う、のどれかで終わる。Esc とフォーカス喪失では、編集に入ったときの場所がまだ今の場所なら `App::address` を入る前の文字列に戻す。移動が終わって場所が変わっていれば、移動側が書いた文字列をそのまま残す。
- 編集中の状態は `App::address_breadcrumb_edit: Option<AddressBreadcrumbEdit>` の 1 つだけ。`AddressBreadcrumbEdit { entry_address: String, entry_folder: Option<PathBuf> }`。入力欄の表示条件は「`Some` か、階層ボタンの条件を満たさない」で導出し、bool を別に持たない。
- 履歴の ▼ (`show_address_bar_history_menu`) は階層ボタンの表示でも右端に残し、今と同じメニューを開く。押すと入力欄の表示へは切り替えない (メニューの選択は今と同じ `RecentFolder`)。

### 2.2 階層ボタンを出す条件

次をすべて満たすときだけ階層ボタンを出す。満たさなければ入力欄を出す (説明の文字列を今どおり見せる)。

1. 設定 ON、`address_breadcrumb_edit` が `None`
2. `effective_folder()` が `Some(path)`
3. `App::address` が `path.to_string_lossy()` と一致する (場所欄が「今の場所のパスそのもの」を表示しているときだけ、そのパスを階層に分けて描く)
4. 検索中 (`global_search.active` / ローカル検索) でない、スナップショットでない

3 によって、検索結果・コレクション・本棚・閲覧履歴・ブックマーク・スマートフォルダ・読み込み中の表示は、個別に列挙しなくても入力欄に落ちる。4 は、検索の中でパスが一致する場合でも、検索の戻り規則を階層ボタンから迂回させないための明示の除外。

### 2.3 階層の分け方

`path.components()` から階層を作る。

- ドライブ直下: `C:\` を 1 つ目の階層 (表示名 `C:`)。
- UNC: `\\server\share` を 1 つ目の階層 (表示名もそのまま)。サーバーの共有一覧は列挙しない。
- 以降は 1 component ずつ。各階層は、その階層までのパス (`PathBuf`) と表示名を持つ。
- 最後の階層 (今の場所) はボタンではなく強調したラベルにする (押しても移動しない)。
- 矢印は、実フォルダの階層の右に置く。ZIP・PDF・EPUB などの階層の右には置かない (中のフォルダはメニューに出さない)。最後の階層が実フォルダなら、その右の矢印で子を選べる。
- 判定は文字列だけで行う: 最後の階層は `folder_tree::is_virtual_folder` / `is_open_as_container` 等の拡張子判定で ZIP 等か決める。途中の階層は実フォルダとして扱う (ZIP の中の ZIP は今の場所の表示に出ない)。UI スレッドで `is_dir` 等の syscall をしない。

### 2.4 幅が足りないとき

- 各ボタンの幅を `ui.fonts` で測り、右端 (今の場所) から左へ詰めて入る分だけ出す。入らない先頭側の階層は 1 つの「…」ボタンにまとめ、押すとそれらの階層を上から並べたメニューを出す (選ぶとその場所へ移動)。
- 今の場所だけでも入らないときは、その表示名を省略記号付きで縮め、hover で全文を出す。
- 各階層のボタンの hover はその階層のフルパス。右の空き部分は最低幅 (`interact_size.x` 程度) を確保し、常にクリックで編集に入れる。

### 2.5 矢印のメニュー (Q2 A・Q3 A)

- 矢印を押すと、その階層の下の候補 (Q3 A: Ctrl+→ の移動先と同じ候補 = 子フォルダと ZIP・PDF・EPUB・変換アーカイブ。同名の本の整理と並び順もツリー移動と同じ) を 1 段だけ並べたメニューを開く。項目を選ぶとそこへ移動する。下の階層のサブメニューは作らない。
- 隠し・システム属性の項目は `show_hidden_files` が OFF なら出さない (一覧と同じ見え方。Ctrl+→ は隠しフォルダにも止まるが、メニューは「見えるもの」を並べる)。
- 今の場所に続く階層 (矢印の右の階層) と同じ項目は強調し、開いた最初のフレームでその項目が見える位置までスクロールする。
- 列挙は §3 の worker。結果が来るまでは「読み込み中…」の無効な項目 1 つ。失敗は「開けません: <理由>」の無効な項目。候補が 0 件なら「フォルダがありません」。
- 件数が多い場合に備え、メニュー本体は高さを画面の 60% までにした `ScrollArea::show_rows` で描く (表示中の行だけ描く)。開いているフレームで wheel を消費する (coding-conventions の popup の規則)。項目名は最大幅 (420pt 程度) で省略し、hover で全文。

### 2.6 移動

- 階層ボタン・「…」のメニュー・矢印のメニューで選んだパスは、新しい `AddressBarNav::Breadcrumb(PathBuf)` で返し、2 か所の dispatch で `AddressEnterPhysical` と同じ処理 (`dispatch_address_input_with_scan_route(Physical(path), MainWorker)`) に渡す。場所欄にそのパスを入力して Enter したのと同じ規則 (履歴・検索の終了・仮想フォルダ・EPUB の変換・走査の worker) になり、別の移動規則を増やさない。variant を分けるのはログとテストで入口を区別するため。
- 選んだ時点で、開いているメニューは閉じる (popup の通常の閉じ方)。編集中の状態は持たない (階層ボタンの表示中しか押せないため)。

## 3. 非同期の列挙

UI スレッドではフォルダの列挙・属性の取得をしない ([ui-responsiveness.md §4](ui-responsiveness.md#4-新機能追加時のチェックリスト))。

```rust
pub(crate) struct BreadcrumbListing {
    dir: PathBuf,
    options: crate::folder_tree::FolderTreeOptions, // 開いた時点の設定の写し
    show_hidden_files: bool,
    state: BreadcrumbListingState,
}
enum BreadcrumbListingState {
    Pending { cancel: Arc<AtomicBool>, rx: mpsc::Receiver<Result<Vec<BreadcrumbEntry>, String>> },
    Ready(Vec<BreadcrumbEntry>),
    Failed(String),
}
struct BreadcrumbEntry { path: PathBuf, name: String }
App::breadcrumb_listing: Option<BreadcrumbListing>
```

- 矢印のメニューは同時に 1 つしか開かない (egui の menu popup)。開いた矢印の `dir` と `breadcrumb_listing.dir` が違えば、前の要求の `cancel` を立てて捨て、新しい要求を出す。同じなら使い回す。
- worker は要求ごとの短命 thread (`breadcrumb-scan`)。`folder_tree` に、`sorted_subdirs_for_nav` と同じ候補判定を使い、`read_dir` の失敗を `Err` で返し、隠し項目を `show_hidden_files` で落とす関数 (`sorted_nav_candidates_listing(path, opts, show_hidden, cancel) -> io::Result<Vec<PathBuf>>` の形) を足す。途中の取消は entry ごとに `cancel` を見る。終わったら送信して ROOT の repaint を要求する。
- UI はメニューの描画中だけ `try_recv` で受け取り、`Ready` / `Failed` に置き換える。メニューが閉じたフレーム (どの矢印の popup も開いていない) で `cancel` を立てて `breadcrumb_listing = None` にする。開き直すたびに列挙し直す (古い結果を残さない)。
- ネットワークの場所が応答しないときは、`read_dir` が返るまで thread が残る。UI は待たず、join もしない。閉じて開き直すと新しい thread を出す (まれな失敗は割り切り。同じ場所への同時要求の重複は抑えない)。
- 階層ボタン自体と「…」のメニューは文字列だけで作るので列挙しない。
- 計装: `nav/breadcrumb_list` に件数・`ms`・成否・取消を記録する。`nav/breadcrumb_open` に入口 (`segment` / `overflow` / `menu`) を記録する。

## 4. 状態の組み合わせを減らす検討 (CLAUDE.md「設計の簡素化」)

- 既定 OFF の設定 1 つと、編集中の `Option` 1 つだけを足す。階層ボタンか入力欄かは毎フレーム導出し、表示用の状態を保存しない。
- 移動は既存の Enter と同じ処理に渡し、移動中・失敗・キャンセルの扱いを新しく作らない。
- 列挙結果はメニューを開いている間だけ持ち、キャッシュの失効やフォルダ監視との整合を作らない (開き直せば読み直す)。
- サブメニューを作らない (Q2 A) ので、列挙は同時に 1 本、メニューの状態も 1 つ。
- まれな失敗 (列挙が返らない・権限なし・消えたフォルダ) は「開けません」の表示で割り切り、再試行の仕組みを持たない。消えたフォルダへ移動したときは既存の「場所が見つかりません」の扱いになる。
- detached viewer・全画面・Remote は触らない (場所欄は main の一覧画面だけ)。

## 5. 永続データ

`show_address_bar_breadcrumb` は未リリースの新しい設定。既存の `show_address_bar_*` と同じく `Settings` の 1 項目で、`#[serde(default)]` により古い設定ファイルは `false` で読む。移行は不要。settings_transfer は既存の `show_address_bar_history_menu` と同じ分類 (環境設定外で管理する表示 / ツールバー) に入れる。MCP の設定一覧の扱いも同じ分類に揃える。

## 6. 触る範囲 (見込み)

- `src/settings.rs`: 項目・既定・copy (`copy_*` 系の既存の並び)。
- `src/settings_transfer.rs`: 分類の追加。
- `src/ui_main.rs`: 表示設定の checkbox、`FolderTailPart::Input` の分岐、階層ボタン・矢印・「…」・右の空き部分の描画、`AddressBarNav::Breadcrumb`。描画は新しい module (`src/ui_main/address_breadcrumb.rs`) に分ける。
- `src/app.rs` / `src/app/update_phases.rs`: dispatch の 2 か所、`address_breadcrumb_edit` と `breadcrumb_listing` の field。
- `src/folder_tree.rs`: 列挙の関数。
- 文書: マニュアル (一覧画面の場所欄の説明)、本書、`docs/ui-responsiveness.md` §4 への 1 段落、`docs/spec.md` の場所欄の節。

## 7. 検証 (受入条件)

- 単体: 階層の分け方 (ドライブ直下・深いパス・UNC・ZIP/PDF/EPUB が最後・末尾の区切り)、表示条件 (§2.2 の各条件、説明の文字列や検索中は入力欄)、幅の詰め方 (「…」に入る階層の数、今の場所の省略)。
- 列挙: 一時フォルダで、子フォルダ・ZIP・隠しフォルダ・同名の本を作り、候補と並び順が Ctrl+→ の候補 (隠しの扱いを除く) と一致する。存在しないフォルダは `Err`。取消で途中終了する。
- 状態遷移 (egui の実入力): 右の空き部分をクリック → 入力欄・全文選択・フォーカス → Esc で元の文字列の階層ボタンへ戻る。編集中にフォーカスを外すと戻る。Enter は今の確定処理に渡る。編集中に移動が完了して場所が変わった場合は、移動側の文字列を残す。
- 移動: 階層ボタン・「…」の項目・矢印のメニューの項目のクリックが `AddressBarNav::Breadcrumb(path)` を返し、dispatch が `AddressEnterPhysical` と同じ要求 (同じパス・MainWorker) を出す。
- メニュー: 列挙中は「読み込み中…」、結果の受信で項目が出る、別の矢印を開くと前の要求の `cancel` が立つ、閉じると `breadcrumb_listing` が `None` になる。UI スレッドで列挙関数が呼ばれない (テスト用の呼び出し回数で確認)。
- 設定の通し: 表示設定の popup で checkbox を ON → 場所欄が階層ボタンになる → OFF で入力欄に戻る。設定の保存と読み込み。
- 小画面: 1093×614・UI 倍率 200% で、深いパスでも「…」・今の場所・右の空き部分・履歴の ▼ が場所欄の中に収まり押せる。
- スナップショット: 階層ボタンの表示 1 枚 (`tests/ui_snapshot.rs`)。
- `python scripts/check_ui_glyphs.py` (矢印・「…」のグリフは既存の UI と同じ字を使う。`›` などの採用はグリフ検査に従う)。

## 8. 利用者の判断 (統括へ問い合わせ中、2026-12-06)

- Q1 場所欄との切り替え: (A 推奨) 既定 OFF の設定で階層ボタンにし、右の空き部分のクリックで入力欄 (エクスプローラー式) / (B) 既定を階層ボタン / (C) 入力欄はそのまま、横に「階層」ボタンでメニュー。
- Q2 矢印のメニューの深さ: (A 推奨) 1 段だけ / (B) サブメニューでさらに下へ。
- Q3 メニューに出すもの: (A 推奨) Ctrl+→ と同じ候補 (ZIP・PDF・EPUB を含む) / (B) 実フォルダだけ (左ツリーと同じ)。

## 9. 経緯

- 2026-12-05: 5ch 新スレ >>14 の要望をバックログに記録。2026-12-06 に v5.15.0 へ入れると利用者が決定。
- 2026-12-06: 本書 r1。
