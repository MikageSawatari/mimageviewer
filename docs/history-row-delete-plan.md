# 入力欄の履歴を 1 件ずつ消す (§1.1074) 設計

状態: 設計確定 (2026-12-13、設計担当 ClaudeCode Opus 5.5。§10 の利用者決定済み)。独立レビュー 3 回 (Sol / xhigh) の指摘を反映済み (§11。3 回目の 2 件は提案どおりに直し、再確認はしていない)。
実装は後で Codex GPT-6.1 Sol / high。
正本の要望は [next-release-backlog.md §1.1074](next-release-backlog.md)。共有部品の既存設計は
[search-input-history-plan.md](search-input-history-plan.md) (§1.756)。本書はその部品に「行を消す」を足す差分の設計。
本書のコードに関する記述は master `707442839` のコード読みによる (製品は起動していない)。

## 1. 利用者が決めたこと (変えない)

- 5ch 新スレ >>139 の要望 (フォルダバーの最近開いた場所から、一時的に開いた場所を消したい) を v6.2 に入れる (2026-12-13)。
- UI は利用者の案: **X の検索履歴の一覧のように、履歴の各行の右側に × を置いて 1 件ずつ消す**。
- **検索などの履歴も同じ UI にそろえる**。共有部品 `src/ui_history_field.rs` を使う全部の欄が対象 (§2)。
- 履歴を消すだけで、実ファイル・お気に入りは変えない (バックログの方針)。

§1.756 の設計 §1 には「1 件ずつの削除は付けない」と書いてある。今回の利用者の決定でこれを改める。
実装時に search-input-history-plan.md §1 のその 1 文を「§1.1074 で 1 件ずつの削除を足した」に直す。

## 2. 対象の欄と履歴の持ち主

部品の描き方は 2 通りある: 入力欄の下に自前の `Area` を出す `show_singleline` と、フォルダバーの階層表示
(入力欄が無い状態) でメニューを出す `show_button`。両方に × を付ける。

| 欄 | 描画箇所 | 部品の経路 | 履歴の持ち主 (正本) | 一覧に渡す中身 |
| --- | --- | --- | --- | --- |
| フォルダバー (階層表示中) | `ui_main.rs` `FolderTailPart::Input` の breadcrumb 分岐 | `show_button` (`egui::Popup::menu`) | 表示中の A/B スロットの `QuickFolderWorkspace::recent_folders` (スロット無しなら `App::recent_folders`)。`App::recent_folder_entries()` が返す一覧 | **現在のフォルダを除いた**最大 20 件のフルパス (`history_paths`) |
| フォルダバー (入力中) | 同じ箇所の入力欄分岐 | `show_singleline` | 同上 | 同上 |
| 現在地の絞り込み (一時バー) | `ui_main.rs` `render_search_bar` | `show_singleline` | `Settings::search_input_history` の `Local` | 保存されている一覧そのまま |
| コンテナ検索 (一時バー) | `ui_main.rs` favsearch バー | `show_singleline` | 同 `Container` | 同上 |
| アイテム検索 Ctrl+G (一時バー) | `global_search_ui.rs` | `show_singleline` | 同 `Metadata` | 同上 |
| Everything 検索 (一時バー) | `global_search_ui/everything/ui.rs` (`everything.rs` から呼ぶ) | `show_singleline` | 同 `Everything` | 同上 |
| 常設の検索欄 ×4 | `ui_pinned_search::draw_pinned_search` → `PinnedSearchAction` | `show_singleline` | 同 (種類ごと。一時バーと共有) | 同上 |

呼び出し式はフォルダ 2・一時バー 4・常設 1 (4 種類で共通) の 7 本、操作面は 10 通り。
対象外: タグビューの入力欄 (`visible: false` で履歴を出さない)、`ui_toolbar_layout.rs` と
`address_breadcrumb.rs` のスナップショット用 fixture (§7 で × の見た目の確認に使う)。

持ち主ごとの規則 (コードの現状):

| 持ち主 | 保存先 | 保存しない設定・使えないとき | 重複と順序 | 件数 |
| --- | --- | --- | --- | --- |
| フォルダ (A/B) | `settings.db` の `quick_folder_recent_folders` (A/B の 2 本)。旧形式の `recent_folders` は**スロット A の写し** (`sync_quick_folder_settings` が毎回 A の一覧を書く。旧版へ戻したとき用) | 保存しない設定は無い。`show_address_bar_history_menu` オフなら▼を出さない。検索中は▼が無効。detached の投影中 (`main_folder_history_available()` が false) は一覧が空 | `push_recent_folder_entry`: `path_eq` で重複を除き先頭へ | 20 (`MAX_RECENT_FOLDERS`) |
| 検索 (4 種類) | `settings.db` の `search_input_history` (種類ごとの `Vec<String>`) | `save_search_input_history` オフなら記録せず、中身は空、▼も出さない (オフ = 空) | `SearchInputHistory::record`: 前後の空白を除き、完全一致の重複を除いて先頭へ | 種類ごとに 20 |

読み込み時の旧形式の移行 (`App::new` 付近の `migrate_legacy_recents`): A/B の一覧が両方空で旧 `recent_folders` が
空でなければ、旧一覧を A へ入れる。A/B が有効な通常の経路では、削除後の同期で旧形式も A と同じになるので、
この移行が消した項目を生き返らせることはない (§7 で確かめる)。

検索の入力履歴には「記録する時点」が 2 つある (§1.756 §5.2): 確定 (`submit_search_input`) と、実行済みの語のまま
入力欄から通常に離れたとき (`settle_search_input_departure`)。後者が削除と組み合わさる問題を §3.6 で扱う。

## 3. 設計担当の推奨案

§10 の 2 点は利用者が推奨どおりに決めた (2026-12-13)。内容は次のとおり。

### 3.1 × の動き

- 各行の右端に × を置く。**押しても一覧を閉じず、その行を選んだことにもしない** (移動・検索はしない)。
- **確認なしですぐ消す** (X と同じ。全件クリアも確認なしで、1 件ならなおさら)。元に戻す操作は付けない。
  間違えて消しても、またその場所を開く・その語で検索し直せば普通に履歴に入る。
- 消したらその場で設定を保存する (§5.3)。トーストは出さない (行が消えることが結果の表示)。
- 消した後の一覧は同じ位置に開いたまま、1 行減った形で描き直す。0 件になったら「履歴はありません」を出す。
- 選択位置 (↑↓ で選んだ行) は同じ項目に残す。選択中の行を消したら同じ位置 (次の行)、末尾なら 1 つ上、
  0 件なら選択なし。選択より上の行を消したら 1 つ上へずらす。

### 3.2 キーボード

**利用者決定 (2026-12-13): v1 では行を消すキーを付けない** (× のマウス・タッチだけ)。

最初の案は「選択中の行を Shift+Delete で消す」だった (ブラウザの候補を消す操作と同じ)。独立レビューの指摘で、
次のとおり今の入力経路と大きく食い違うことが分かった (コードで確認):

- Windows では Shift+Delete は「切り取り」に変換され、egui へは `Event::Cut` **だけ**が届き、`Key(Delete)` は届かない
  (`vendor/egui-winit/src/lib.rs` の clipboard の分岐が `Cut` を積んで return する。判定は
  `crates/egui-ime/src/clipboard.rs` の `winit_clipboard_command`)。
- 部品は `Cut` を入力欄の編集と判定し (`has_edit_intent`)、履歴のキー処理より先に一覧を閉じる。
- したがって付けるには、編集判定より前に「Shift+Delete から来た Cut」を、同じ束の Ctrl+X の Cut と区別して
  見分ける必要がある。今の claim (`claim_local_key`) ではその対応を復元できず、入力の生成元 (egui-winit の bridge と
  native の key edge) まで手を入れることになる。消し漏れはグリッドの `GridDelete` (既定 Delete = ごみ箱へ移動) など
  実ファイルに触れる操作へつながり得る。

× による削除に対して範囲と危険が大きく広がるので、v1 では付けない (利用者決定、§10)。将来キーを足すなら、
上の入力経路の設計を別に立て、独立レビューを受けてから行う。付ける場合も keymap の対象にはせず固定にする
(履歴の一覧の中の ↑↓・Enter・Esc は「コンボボックスと同じ部品内操作」として `KeyAction` の対象外。keymap-spec.md の固定入力の表)。

### 3.3 履歴を保存しない設定のとき

- 検索: `save_search_input_history` オフでは中身が空で▼も出ないので、× が出る場面が無い。何も足さない。
- フォルダ: 保存しない設定は無い。▼を隠す設定 (`show_address_bar_history_menu` オフ) では一覧が出ないので × も無い。
- detached の投影中のフォルダ履歴は一覧が空なので × は出ない。消す処理も `main_folder_history_available()` が
  false なら何もしない (記録側の `remember_recent_folder` と同じ入口の条件)。

### 3.4 フォルダの A/B と旧形式のどれから消すか

**利用者決定 (2026-12-13): 今表示している一覧の持ち主だけから消す** (= `recent_folder_entries()` が返す一覧。普通は表示中の A か B)。

- もう片方のスロットの一覧は変えない。A/B は一覧を分けて持つ設計で、見えていない側の一覧が変わると驚くため。
- 旧形式の `recent_folders` は A の写しなので、消した後に `sync_quick_folder_settings()` を通せば自動でそろう。
  旧形式を別に消す処理は作らない。
- 戻る/進む (←/→) の履歴、一覧位置の記憶 (`folder_history`)、お気に入り、A/B の記憶した場所、実フォルダは変えない。
- 現在のフォルダは一覧に出ない (今の仕様) ので、今いる場所は消せない。別の場所へ移ると一覧に出て消せる。
- **スロットが無い状態 (`active_quick_folder_slot == None`)**: 製品のコードは作らない状態で、設定に明示の `null` が
  ある場合だけ起こる (folder-history-location-plan.md「None と互換性・簡素化」)。このとき一覧は `App::recent_folders` だが、
  `sync_quick_folder_settings` はこれを保存せず A の一覧を旧形式へ書くので、**今の版でも、この状態で追加した履歴は
  保存されない**。削除も同じ持ち主から消し、保存されないのは追加と同じ既存の挙動として扱う (None を A に読み替えたり、
  見えていない A から消したりしない)。None の一覧の保存の正本は本項の範囲外 (§10 の後の補足。統括の判断で新しい項目にはしない)。

### 3.5 消した後にまた開いたら

普通に履歴に入る (先頭へ)。「消した項目を二度と記録しない」除外リストは作らない。続けて使いたくない場所を
抑える目的ではなく、一時的に開いた場所を一覧から除くための機能だから。続けて使う場所はお気に入りに残す (既存の案内どおり)。

### 3.6 今の検索語を消したとき、欄を離れるだけでは戻さない

問題 (独立レビューの指摘、コードで確認): 実行済みの検索語 "foo" が入力欄に残ったまま、▼の一覧で "foo" を × で
消し、続けて結果をクリックすると、`settle_search_input_departure` が「実行済みの語のまま離れた」と判定して
"foo" を記録し直す (`src/app/pinned_search.rs` の `executed` の判定。全 4 種類・常設欄と一時バーで同じ)。
消した直後に普通の操作で戻るのは、通常の使い方で起きる組み合わせなので、構造で扱う。

規則: **消した語は、明示の確定 (Enter・「検索」・履歴からの選択) か、その語を入力し直すまでは、離脱では記録しない**。

- App に 1 つだけ値を置く: `search_history_departure_hold: Option<(PinnedSearchKind, String)>`。
  1 つで足りる根拠は「一覧が 1 つ」ではなく、**値を置けるのは今使っている検索 (`edit_owner(kind)` が true) の下書きだけ**で、
  検索を始めるときは他の検索を終える境界がある (`src/app.rs` の検索開始で別の検索バーを閉じ
  `clear_search_draft_on_end` を呼ぶ) ため、離脱の記録の対象になる検索は同時に 1 つだから。
- **置くとき**: 検索の履歴を 1 件消し、その種類が `edit_owner(kind)` で、消した値がその種類の今の下書き
  (前後の空白を除いたもの) と同じとき。**それ以外の削除 (別の語・使っていない常設欄の残った下書きと同じ語) では
  何もしない** (置かず、既にある値も消さない)。今の語 "foo" を消した後に別の行 "bar" を消しても "foo" の値は残る。
- **使うとき**: `settle_search_input_departure` が記録する直前だけ。種類と、今の下書き (空白を除いたもの) が両方同じなら
  記録しない。
- **消すとき** (どれも**値と同じ種類**のときだけ): (1) その種類で `record_search_input_history` が記録したとき
  (明示の確定。履歴からの選択も共通の submit と記録を通るのでここで消える)、(2) その種類の下書きが編集されたとき、
  (3) その種類の検索が終わるとき (`clear_search_draft_on_end` の「常設なら下書きを残す」条件より**前**で消す。
  この時点では古い `edit_owner` がまだ true なので、`edit_owner == false` を条件にしない。アイテム検索と Everything の
  切り替えもここを通る)、(4) 履歴の保存がオフになったとき。
- (2) の編集の通知は今のコードでは欄ごとにそろっていないので、次を足す (独立レビューで確認):
  一時バーの現在地の絞り込みには App へ編集を渡す分岐が無いので足す。一時バーの Everything は `EverythingControls` に
  `draft_changed` を足して返す。常設欄は `PinnedSearchAction::Edited` / `ClearInput` の処理で、Everything の何もしない分岐より
  **前**に共通の解除を呼ぶ。コンテナ検索の一時バーは今の `response.changed() || menu_changed` の分岐 (`favsearch_input_edited` を呼ぶ箇所)、
  アイテム検索の一時バーは `query_changed` の箇所で呼ぶ。コンテナの `filter_changed` (種別・OR などの変更) には接続しない
  (下書きの編集ではないため)。
  解除は App の 1 つの関数 (`release_search_history_departure_hold(kind)`) にまとめ、各欄はそれを呼ぶだけにする。
  使うときの値の照合だけでは「foo → bar → foo と入力し直した」を見分けられないので、編集の通知は省けない。
- 使うときにも種類・下書き・`edit_owner` を確かめる。
- S / G の入力待ち予約 (`input_quiet`) は変えない。値は予約を取り消さず、離脱の記録だけを止める。入力し直せば先に値が
  消えるので、予約による離脱の記録は今どおり働く。現在地の絞り込みで検索対象・OR を変えて直接実行し直しても値は残す
  (明示の確定ではないため)。一般の検索実行の処理に解除を入れない。
- 永続化しない (メモリ上だけ)。再起動・検索の終了で消える。除外リストではない (§3.5)。
- フォルダの履歴には要らない: フォルダは「開いた」ときだけ記録し、離脱では記録しない。今いる場所は一覧に出ないので
  消せない。

### 3.7 mIV Remote・AI 連携 (MCP)・診断ログ

- 検索の入力履歴は Remote・MCP・診断ログに渡さない設計 (§1.756 §8) で、フォルダの最近開いた場所も
  Remote・MCP・agent_ipc の応答には出ていない (`crates/remote-web`・`crates/mcp-server`・`src/remote_ipc`・
  `src/agent_ipc` に該当の参照が無いことを確認)。したがって **他の経路から見える一覧は無く、足す扱いも無い**。
- 消した項目の中身 (検索語・パス) をログ・perf event に書かない。保存に失敗したときのログも種類だけにする。

## 4. 状態の組み合わせを減らす検討 (CLAUDE.md の設計原則)

- **部品は履歴を持たない・保存しない** (§1.756 §3.3 の契約を保つ)。部品は「この行を消す」と返すだけで、
  消すのは各持ち主。持ち主はフォルダ (App の A/B) と検索 (`SearchInputHistory`) の 2 つだけで、
  7 本の呼び出し式はこの 2 つの関数を呼ぶ。保留中の削除・取り消し用の控えは作らない。増える状態は §3.6 の 1 つの値だけ。
- **部品の結果を 1 つの型にまとめる** (§5.1)。今の `picked: Option<usize>`・`submit_requested: bool`・`clear_clicked: bool` に
  `deleted` を足すと、互いに排他の結果を 4 つの値で表すことになる (CLAUDE.md「相互排他的な状態を複数の bool / `Option` で
  表現している場合、単一の typed request への集約を検討する」)。1 つの enum にし、同じ pass に 2 つの結果が出ない形にする。
- **一覧は毎 pass 持ち主から読み直す** (今の設計どおり、snapshot を持たない)。消した次の pass に 1 行減って描かれる。
  開いている間に中身が変わる要因は「記録」と「この削除」だけで、記録は確定・離脱 (どちらも一覧を閉じる) で起きる。
- **消す対象は番号ではなく値で決める**。部品は描いた一覧の番号を返し、呼び出し側は**同じ pass に自分が渡した一覧から
  その場で値 (検索語・パス) に読み替えて**、持ち主から値で消す。フォルダは現在地を除いた一覧を渡しているので、
  保存されている一覧の番号とずれる。常設欄は描画中に値を `PinnedSearchAction` に入れ、Everything は
  `EverythingControls` に値を入れて返すので、後段で処理するまでに別の行へずれない。値で消せば、同じ値を 2 回消そうと
  した場合も 2 回目は何もしない。
- **削除と確定は同じ pass に 1 つだけ**。入力欄側の一覧 (`show_singleline`) は Enter を行を描く前に処理し、Enter が来た
  pass は (選択の有無にかかわらず) 一覧を閉じるので、同じ pass に行の × は描かれない。階層表示のメニュー
  (`show_button`) は Enter で `ui.close()` を呼んだ後も同じ pass で行を描き続ける (`ui_history_field.rs` の Enter 処理の後に
  行のループがある)。そこで部品の優先順位として、**Enter を受け付けた pass では、行の選択・× の削除を受け付けない**
  (描くのは続けてよい)。結果は `Pick` (選択中の行) か `None` の 1 つに決まり、閉じる要求と結果が食い違わない。
  それでも各欄は描画前に Enter を先読みし、
  `lost_focus && enter` による独自の確定経路を持つ (`ui_main.rs` の一時バー・`ui_pinned_search.rs`・`everything.rs` 等)。
  そこで呼び出し側の契約として、**部品の結果が `Delete` の pass では、その欄の従来の確定経路を実行しない**
  (§1.756 §3.3 の `picked` と同じ契約を `Delete` にも広げる)。
- egui の discard による同じ入力の再 pass: egui は 2 回目の pass に入力イベントを渡さない
  (`vendor/egui/src/context.rs` の `run_dyn` が `new_input.take()` でイベントを移す) ので、同じクリックで
  2 回消すことは起きない。値で消すのでもし起きても別の行は消えない。§7 で再 pass のテストを置く。
- **モーダルにする・閉じて作り直す** は不要と判断した。削除は 1 回の押下で終わる同期の操作で、途中状態が無い。
- **まれな失敗は割り切り**: 保存の失敗はログ (種類だけ) と警告トーストで終え、再試行・取り消し・控えは作らない。
  メモリ上の一覧からは消えたままにする (次の保存で書かれる)。強制終了で保存前の削除が失われても、
  また消せばよい (利用者が作ったデータではなく、作り直せる記録)。
- 環境設定を開いている間: 検索欄は使えない (`pinned_search_availability` が Err) ので▼も開かない。
  フォルダバーで消した場合も、環境設定の OK は履歴を live 値から引き継ぐ
  (`Settings::overwrite_non_preferences_from` が `recent_folders`・`quick_folder_recent_folders`・`search_input_history`
  を live から取る) ので巻き戻らない。環境設定の「入力履歴: N 件」は毎 frame live から数え直している
  (`show_preferences_dialog`) ので、追加の同期は要らない。

## 5. 部品と持ち主の変更の形

### 5.1 部品 `src/ui_history_field.rs`

- `HistoryFieldOutput` の終端の結果を 1 つの enum にする:

  ```rust
  pub(crate) enum HistoryFieldAction {
      None,
      Pick(usize),   // 一覧の行を選んだ (渡された entries の番号)
      Delete(usize), // 一覧の行の × を押した (同上)
      Submit,        // 今の submit_requested (取得と確定が同じ pass)
      ClearInput,    // 今の clear_clicked (入力を消す ×)
  }
  ```

  `clear_interacting` (入力を消す × の押下から離しまでの操作中) は終端ではなく操作中の印なので、bool のまま残す。
  `text`・`focus_requested` も今のまま。呼び出し側 7 本と部品のテストを新しい型に合わせる (挙動は変えない)。
- `show_button` の戻り値を `Option<usize>` から、`Pick` / `Delete` を返す同じ enum (または同じ意味の小さな enum) に変える
  (呼び出し側はフォルダバー 1 か所と fixture 2 か所)。
- 削除できるかの option は足さない。▼を出す欄 (`visible`) では常に × を出す。全部の欄を同じ UI にする利用者の決定に合わせ、
  欄ごとに出し忘れる余地を作らない。呼び出し側が `Delete` を処理し忘れる余地は §7 の各欄のテストで塞ぐ。
- 選択位置 (`HistoryPopupState::highlight`、`show_button` では `HistoryButtonState::highlight`) は部品が持っているので、
  §3.1 の選択位置の規則は部品が行う。
- `show_button` のメニューは今 `PopupCloseBehavior::CloseOnClick` (egui の menu の既定。中をクリックしても閉じる)。
  × で閉じないよう、**`show_button` の Popup だけ** `CloseOnClickOutside` にする。共通の `menu_config` は変えない。
  行のクリックは今も自分で `ui.close()` を呼んでいるので、選べば閉じる動きは変わらない。メニューの中の空白や
  「履歴はありません」のクリックでは閉じなくなる (入力欄側の一覧と同じ動き)。popup ID・`owns_root_popup`・
  pass の入力所有・wheel の消費は変えない。
- 入力欄側の一覧 (`Area`) は今の閉じる条件 (外側の押下・編集・フォーカス喪失) のままで、× は一覧の中なので閉じない。
  × の押下も「一覧の layer の上」なので、今の `surrender_focus_on = Never` の判定で入力欄のフォーカスを保ち、
  離脱の記録にもならない。

### 5.2 呼び出し側

各描画箇所で、`Delete(index)` を**自分が渡した一覧からその場で値に読み替え**、持ち主の関数を呼ぶ。
`Delete` の pass では、その欄の従来の確定経路 (`lost_focus && enter`・`submit_requested`) を実行しない。

| 描画箇所 | 読み替え | 呼ぶもの |
| --- | --- | --- |
| フォルダバー 2 経路 | `history_paths[index]` | `App::remove_recent_folder_entry(path)` (新規) |
| 検索の一時バー 3 欄 (現在地・コンテナ・アイテム) | `search_input_history.entries(kind)[index]` | `App::remove_search_input_history_entry(kind, text)` (新規) |
| Everything の一時バー | 同上。`EverythingControls` に消す値を入れて返す | 同上 |
| 常設の検索欄 | 同上。描画中に値を取り `PinnedSearchAction::DeleteHistory(kind, String)` で App へ返す | 同上 |

### 5.3 持ち主の関数 (新規 2 つ)

- `SearchInputHistory::remove(kind, text) -> bool`: その種類の一覧から完全一致の値を除く (一覧は重複が無い)。
- `App::remove_search_input_history_entry(kind, text)`: `remove` が true のときだけ、§3.6 の値を置き (今の下書きと
  同じ語なら)、`settings.save_checked()`。失敗したら `execute_clear_search_input_history` と同じく、
  ログと警告トースト「検索欄の入力履歴の削除を保存できませんでした」。
- `App::remove_recent_folder_entry(path)`: `main_folder_history_available()` が false なら何もしない。
  `recent_folder_entries()` と同じ持ち主 (表示中のスロット、無ければ `App::recent_folders`。§3.4) から `path_eq` で除き、
  除いたときだけ `sync_quick_folder_settings()` → `settings.save_checked()`。失敗時はログと警告トースト。
  既存の `forget_recent_folder` (変換キャッシュの ZIP を除く内部用) は `sync_quick_folder_settings()` を呼ばない。
  新しい関数はそれを流用せず、同期と保存までを 1 か所で行う。
- 保存は UI スレッドの同期書き込みになる。ui-responsiveness.md は UI スレッドの同期 I/O を原則禁じ、`settings.save()` の
  同期呼び出しは個別に理由を書いた例外として認めている (§2.5 の静止画シーク設定など)。本機能も**限定した例外**とし、
  理由を ui-responsiveness.md に書き足す: (1) 既存の全件クリア (`execute_clear_recent_folders`・
  `execute_clear_search_input_history`) と同じ経路・同じ保存順序で、他の Settings の保存と順序が食い違わない、
  (2) 利用者の × の押下 1 回につき、一覧が実際に変わったときだけ 1 回で、毎 frame の経路やキーのリピートには入らない。
  削除だけを worker へ移すと、他の Settings の保存との順序の問題が増えるので採らない。

## 6. UI の細部

- **形**: 行は今の `Button::selectable` のまま。行の末尾に × の分の atom (`Atom::custom`、幅 `SUFFIX_WIDTH` = 22pt) を
  予約する。atom の矩形は `Button::atom_ui` が返す `WidgetAtomResponse::rect(<atom id>)` で取る (普通の `Response` には
  無い API)。atom の高さは**文字の内容の高さ**で予約し (今の行の高さは padding 込みなので、それを atom に使うと余白が
  二重に足される)、× の当たり判定の矩形は行の外側の高さまで広げる。その矩形へ枠なしの × ボタンを**行より後に**足す
  (入力欄の × と▼と同じ方法。後に足した widget がヒットテストで手前になる)。文字は × の手前で省略する。
  行の高さ・一覧の幅 (フォルダは `(content_rect.width * 0.72).clamp(560, 1100)`、検索は入力欄の幅以上) は変えない
  (今の行の高さと比べるテストを置く)。
- **× は常に表示する** (hover した行だけでなく)。X と同じで、どこを押せば消えるかがすぐ分かり、タッチでも使える。
  普段は弱い文字色、× の上に乗ったら入力欄の × と同じ hover の背景 (`suffix_button_background`) と通常の文字色。
- **当たり判定**: 押下の位置で決まる。× の矩形で押せば ×、それ以外の行の部分で押せば行。egui のクリックは
  押した widget に属し、離すまでの移動が 6pt 以内なら、離した位置がその widget の外でもクリックになる
  (`vendor/egui/src/interaction.rs` の `potential_click_id`、`max_click_dist`)。離した位置の再検査は足さない (§9)。
  ただし egui の集約の判定 (`Response::clicked()`) は、押下・移動・離しが**同じ入力の束**に入ると、pass の最後の
  ポインタ位置で 1 回だけヒットテストする (`vendor/egui/src/context.rs` の `viewport.hits`)。× で押して行へ動かして離した
  束が行の `Pick` になり得る。そこで × と行の受け付けは、入力を消す × と同じく、イベントごとに押下先を解決した
  `ctx.pointer_button_targets()` で判定する (`clear_interaction_for` が既に使っている方法)。押下の所有者が ×
  なら `Delete`、行なら `Pick` で、×を押して行の上で離しても移動・検索はしない。ただし `pointer_button_targets()` は
  キャンセルされた離しも含む**所有の情報**なので、所有者だけで決めず、**その所有者で有効な primary の click が成立した**
  ことも確かめる (所有の判定とクリック成立の判定を分ける)。キーボード・読み上げ (AccessKit) の起動は
  `clicked_with_keyboard_or_accessibility()` で受ける (`clicked()` はポインタ入力も含むので使わない)。
- **強調表示**: ポインタが × の上にあるときも、その行の hover の強調を保つ (行の矩形にポインタがあるかで判定。
  後に足した × が hover を取るので、行の `hovered()` だけでは消えてしまう)。キーボードで選んだ行の強調は今のまま。
- **スクロール**: 消しても今のスクロール位置を保つ (ScrollArea が内容の縮みに合わせて自動で詰める)。
  `scroll_to_me` は今どおりキーボードで選択を動かしたときだけ。
- **一覧の高さ**: 1 行減ると Area / メニューの高さが変わる。今の再描画要求 (`layout_menu_contents` の request_repaint、
  Area の sizing) で次の frame に縮む。消した pass に `request_repaint` する。
- **グリフ**: `×` (U+00D7)。入力欄の「入力を消す」と同じ字で、`scripts/check_ui_glyphs.py` の許可済み。
- **読み上げ・tooltip**: × の `WidgetInfo` と tooltip は「履歴から削除」。行の tooltip (全文) は今のまま。
- **IME とフォーカス**: × は入力欄の外 (一覧の中) なので、押しても入力欄のフォーカス・カーソル・下書きは変えない。
  ポインタ操作は今の `surrender_focus_on = Never` の判定に入るので、フォーカスを失わず、離脱の記録にもならない。
  × は `ime_composition_unfinished` の間は無効 (入力欄の × と同じ規則。編集で一覧は閉じるので実際にはほぼ起きない)。
  階層表示中のメニューで ↓↑ によって行へ移したキーボードフォーカスは、消した後は新しい選択行へ移す。
- **色**: `os_theme` の popup の配色 (今の行と同じ) を使い、固定色を足さない。

## 7. テスト計画

部品 (handler-level、egui_kittest。`src/ui_history_field.rs` の tests と `breadcrumb_button_tests`):

- × のクリックで `Delete` が返り、`Pick`・`Submit` は返らず、一覧は開いたまま、入力欄のフォーカスが残る。
  押下と離しを別の pass に分けても同じ。
- 境界から各 1pt の位置で押して反対側で離したとき、押した側の結果になる (押下・移動・離しが同じ束の場合と、
  別の pass に分かれた場合の両方)。× で押して行で離しても `Pick` にならない。行の × 以外の部分のクリックは今どおり `Pick`。
- 階層表示のメニューで、Enter と × の離しが同じ束に入ったとき、結果は `Pick` (選択中の行) か `None` の 1 つで、
  閉じる要求と食い違わない。
- 同じ入力の再 pass (discard) で 2 回 `Delete` が返らない。
- 消した後の選択位置 (途中・末尾・最後の 1 件・選択より上を消す)。0 件で「履歴はありません」。
- `show_button` のメニュー: × で閉じない、行のクリックでは今どおり閉じる、外のクリックで閉じる、Esc で閉じる。
- × の上の hover で行の強調が残る。行の高さが今と同じ。
- 既存の部品テストを `HistoryFieldAction` に合わせて書き換え、結果が変わらないこと。

各欄の状態遷移 (App テスト。`src/app/pinned_search/history_tests.rs`、`src/app/tests/address_breadcrumb_tests.rs` 付近):

- 10 通りの操作面それぞれで、× を押すとその持ち主の一覧から**その値だけ**が消え、settings.db に保存され、
  再読み込みしても戻らない。検索は一時バーと常設欄で同じ種類の一覧が共有されること。他の種類は変わらない。
- `Delete` の pass に先読みした Enter とフォーカスの移動が同じ束で来ても、その欄の確定経路が動かない。
- §3.6: 全 4 種類・常設欄と一時バーで、実行済みの今の語を消す → 結果をクリックして離れる → 一覧を開き直しても無い →
  保存・再読込しても無い。今の語を消した後に別の行を続けて消しても、今の語は戻らない。使っていない常設欄の残った
  下書きと同じ語を消しても、使っている検索の値は変わらない。消した後に Enter で確定すると記録される。下書きを編集してその語に戻して実行し、離れると
  記録される。検索を閉じて開き直し、同じ語を実行して離れると記録される。今の語と違う語を消したときは、今の語の
  離脱の記録は今どおり。
- フォルダ: 現在地を除いた一覧の n 番目を消したとき、保存されている一覧で正しいパスが消える (番号ずれの検査)。
  表示中が B なら A は変わらない。A の最後の 1 件まで消して再起動しても、旧形式 `recent_folders` から生き返らない。
  戻る/進む・お気に入り・A/B の場所は変わらない。detached の投影中は何もしない。消した後にまた開くと先頭に入る。
  スロットが None のときは `App::recent_folders` から消え、A/B の一覧は変わらない (保存されないのは既存の挙動と同じ)。
- 削除が検索の確定の記録を起こさない。
- 保存失敗の割り切り: 保存が失敗する状態で、警告が出て、メモリ上は消えたままであること (ログに値が出ないこと)。

UI スナップショット ([ui-snapshot-policy.md](ui-snapshot-policy.md)):

- 更新が要る: `search_history_popup_light` / `_dark` (開いた一覧に × が入る)。`toolbar_pinned_search_history_light`
  (560×100 の閉じた欄) は変わらない見込みで、変われば理由を確かめる。
- 新規: 階層表示のメニューを開いた状態 (light / dark) と、× の上に hover した状態 (行の強調が残ること)。
  今は階層表示の履歴は閉じた状態の画像しか無い。
- `UPDATE_SNAPSHOTS=1` で更新し、PNG を目視する。`python scripts/check_ui_glyphs.py`。

実行の範囲: 本書は App に検索の履歴だけで使う値を 1 つ足し (§3.6)、その解除を検索の終了・編集の通知に足すが、
App の状態の土台 (ViewerContext・非同期の所有・複数ウィンドウの経路)・vendor・テストの共通基盤は変えない。
CLAUDE.md のテストの段階分けでは「`src/app.rs` への機能追加は指示書の filter で流す」に当たるので、ブランチでは
上の関連テスト (`ui_history_field`・`pinned_search::history_tests`・`address_breadcrumb_tests`・`typing`・
検索の終了の経路の既存テスト・履歴の UI スナップショット) を流す。lib 全件は master への取り込みの後に統括が 1 回流す。
実装の途中で検索の終了の境界 (`clear_search_draft_on_end`) より広い共有の処理を変えることになったら、全件の例外に当たるかを
設計担当へ返す。

## 8. 公開文書・設計文書の更新

- `htdocs/mimageviewer/manual/grid.html` の `#folder-address`: ▼の一覧の段落に「各行の右の × で、その場所だけを
  一覧から消せます (確認なし。フォルダやお気に入りは変わりません。また開くと一覧に戻ります)。」の趣旨を足す。
  A/B の一覧は別々で、表示中の側から消えることも 1 句添える。
- `htdocs/mimageviewer/manual/search.html` の `#search-input-history`: 同じ趣旨 (その語だけ消える・種類ごと・
  常設欄と一時バーで共有・その場で保存・入力欄に残っている語は確定するか入力し直すまで記録し直さない)。
- `htdocs/mimageviewer/manual/shortcuts.html`: キーを付けないので変更なし (付ける判断なら表に行を足す)。
- `htdocs/mimageviewer/privacy.html` と `index.html`: 保存する中身・通信は変わらないので文面の変更は不要。
  確かめた上で変えない (「〜だけ」の記述が偽にならないことの確認)。
- `docs/ui-responsiveness.md`: §5.3 の同期保存の限定した例外と理由。
- `docs/search-input-history-plan.md` §1 の「1 件ずつの削除は付けない」を改め、§5.2 の離脱の記録に §3.6 の例外を足し、
  本書へ参照を張る。
- `docs/detached-rework-plan.md` §11: 新しい最近のフォルダの変更入口を既存の `main_folder_history_available()` に
  接続したこと (述語の定義・viewport の経路は変えない) を短く記録する。独立レビューは、これを症状パッチではなく
  所有境界への構造的な接続と判断した (AGREE、§11)。
- `docs/keymap-spec.md`: 固定入力の表に × の行を足し、行を消すキーを付けない理由 (§3.2) を書く (CLAUDE.md「固定扱いにする入力は、固定である理由を keymap-spec.md に残す」)。
- `docs/README.md` の索引に本書を足す (済み)。
- 更新履歴はリリース作業 (Phase 0) で書く。

## 9. 規模の見積もりと、採らなかった案

規模 (実装担当 1 人、Codex で 1〜2 往復の見込み):

- 部品: × の描画・当たり判定・選択位置・`HistoryFieldAction`・`show_button` の戻り値と閉じ方。150〜250 行
  (enum へのまとめで既存の呼び出し側も少し書き換わる)。
- 持ち主の関数 2 つと 7 本の呼び出し式・`PinnedSearchAction`・`EverythingControls`・§3.6 の値。120〜200 行。
- テスト 500〜800 行、スナップショット 4〜6 枚、文書 7 ファイル。
- キー (Shift+Delete) を付ける場合は、入力の生成元を含む別の設計が要り、これより大きくなる (§3.2)。

採らなかった案:

| 案 | 採らなかった理由 |
| --- | --- |
| 行の右クリックメニューに「削除」 | 利用者は × を選んだ。右クリックは見つけにくく、タッチで使いにくい |
| hover した行だけに × を出す | X の一覧は常に出している。タッチでは hover が無い。行ごとに幅が変わらないよう、どうせ幅は予約する |
| 消す前に確認を出す | 全件クリアも確認なし。1 件の削除は影響が小さく、また開けば戻る |
| 消した値の除外リスト (二度と記録しない) | 一時的な場所を一覧から除く目的に対して過剰。続けて使う場所はお気に入りが担う |
| A/B の両方から消す | 一覧はスロットごとに分けて持つ設計。見えていない側が変わると驚く (利用者決定で表示側だけ、§10) |
| 部品に削除・保存の処理を持たせる (callback で持ち主を渡す) | 部品は履歴を知らない契約 (§1.756 §3.3)。持ち主が 2 つあり、保存と失敗の扱いは持ち主ごとに違う |
| 消す対象を番号のまま持ち主へ渡す | フォルダは現在地を除いた一覧を渡すので番号がずれる。値で消せば同じ値の 2 回目も無害 |
| 結果に `deleted: Option<usize>` を足すだけ | 排他の結果を 4 つの値で表すことになり、同じ pass に 2 つ出る組み合わせを作れてしまう。enum にまとめる |
| × の当たり判定で、離した位置も × の中か確かめる | mIV の他のボタンと違う規則になる。egui の規則 (押した側の操作) で、× を押して離しても移動はしない |
| v1 で Shift+Delete を付ける | Windows では Cut だけが届き、編集の判定より前に見分ける仕組みが要る。消し漏れが実ファイルの操作につながり得る (§3.2) |
| 今の語を消しても離脱では記録し直す (何もしない) | 消した直後の普通の操作で戻り、壊れて見える。通常の操作の組み合わせなので構造で扱う (§3.6) |
| 今の語を消したら入力欄も空にする | 一覧の行を消しただけで、表示中の検索と入力が変わると驚く |
| 履歴の編集 (パスを書き換える)・固定 | バックログの検討項目だったが、利用者の案は × の削除。固定はお気に入りが担う。要望があれば別項目 |
| 消した後に元に戻す (Undo・トーストの「元に戻す」) | 状態と経路が増える。また開けば戻る記録なので割り切る |

保存形式は変えない (どちらの一覧も今の形のまま値が 1 つ減るだけ)。移行は要らない。§3.6 の値は保存しない。

## 10. 利用者決定 (2026-12-13)

**利用者決定 (2026-12-13、統括経由): 1 は B (キーを付けない。× だけ)、2 は A (表示している側の A/B からだけ消す)。**
どちらも推奨どおりで、本書の §3.2・§3.4 の内容は変わらない。以下は確かめたときの選択肢の記録。

1. **キーボードで消すキーを付けるか** (推奨: B → **決定 B**)
   - A. 付ける: 一覧で選んだ行を Shift+Delete で消す。固定のキー。ブラウザの候補を消す操作と同じ。ただし Windows では
     Shift+Delete が「切り取り」として届くため、入力の仕組みに手を入れる別の設計とレビューが要り、v6.2 の範囲が広がる。
   - B. 付けない: × (マウス・タッチ) だけ。X の一覧と同じ。
2. **フォルダの一覧で、A と B のどちらから消すか** (推奨: A → **決定 A**)
   - A. 今表示している側 (A か B) の一覧からだけ消す。もう片方は変えない。
   - B. A と B の両方から、その場所を消す。

ほかの点 (確認なしですぐ消す・一覧を閉じない・また開けば入る・× を常に表示・保存しない設定では × が出ない・
今の検索語を消したら確定か入力し直すまで記録し直さない・Remote/AI 連携は影響なし) は、利用者の案と既存の規則から
決めた。

補足 (本項の範囲外の既存の問題): スロットが無い状態 (`active_quick_folder_slot == None`、設定に明示の `null` がある
場合だけ) では、最近開いたフォルダの追加が保存されない (§3.4)。統括の判断 (2026-12-13): 設定に明示の `null` が
入ったときだけ起きるので、新しい項目にはしない。

## 11. 独立レビューの記録

### 1 回目 (2026-12-13、GPT-6.1 Sol / xhigh、read-only、対象 `001f2b429`)

P1 なし。指摘はすべてコードで確かめ、正しいと判断した。

| 指摘 | 確認 | 対応 |
| --- | --- | --- |
| P2: Windows の Shift+Delete は `Event::Cut` だけで `Key(Delete)` が来ない。`has_edit_intent` が Cut を編集として先に一覧を閉じる | `vendor/egui-winit/src/lib.rs` の clipboard 分岐が Cut を積んで return。`ui_history_field.rs` の `has_edit_intent` と判定順を確認 | 推奨を「v1 では付けない」に変更 (§3.2・§10) |
| P2: 今の語を消すと、次の通常の離脱で記録し直される | `app/pinned_search.rs` の `settle_search_input_departure` の `executed` の判定を確認 | §3.6 の 1 つの値で、確定か入力し直すまで離脱では記録しない |
| P2: × と行をまたぐと無操作、は egui の規則ではない | `vendor/egui/src/interaction.rs` は押下時の `potential_click_id` に click を出す。`max_click_dist` 6pt | 記述を「押した側の操作になる」に訂正。離した位置の再検査は足さない (mIV の他のボタンと同じ規則。§6・§9)。境界のテストは置く |
| P2: スロットが None のときの削除は保存されない | `sync_quick_folder_settings` は `App::recent_folders` を保存しない。製品のコードは None を作らない | 追加も保存されない既存の挙動と同じ扱い。None の保存の正本は範囲外の補足として報告 (§3.4・§10) |
| P2: 部品の `submit_requested = false` だけでは、呼び出し側の先読み Enter による確定と排他にならない | `ui_main.rs`・`ui_pinned_search.rs`・`everything.rs` の `lost_focus && enter` を確認 | 結果を `HistoryFieldAction` の enum にまとめ、`Delete` の pass では呼び出し側の確定経路を実行しない契約にした (§4・§5) |
| P3: 同期保存の根拠の引用が広すぎる | ui-responsiveness.md §2.5 は静止画シーク設定の個別の例外 | 限定した例外として理由を書き、ui-responsiveness.md に足す (§5.3・§8) |
| P3: `response.rect(atom_id)` は普通の `Response` に無い。行の高さは padding 込み | `Button::atom_ui` → `WidgetAtomResponse::rect` を確認 | §6 を訂正 |

レビューが正しいと確認した点: 描画した一覧の番号をその場で値に読み替える方針、A/B が有効な通常の経路で旧形式から
生き返らないこと、`show_button` の Popup だけの `CloseOnClickOutside`、一覧の中の × で今のフォーカス保護が効くこと、
保存オフ時の空の履歴・環境設定の引き継ぎ・件数の更新、保存の失敗は既定の割り切りで閉じてよいこと、detached の述語・
viewport の経路を変えず既存の `main_folder_history_available()` に接続するのは構造的な接続であること (AGREE)。

### 2 回目 (2026-12-13、同じセッション、対象 `f32011661`)

P1 なし。1 回目の指摘はすべて解消、または採らなかった理由が成り立つと確認された (Shift+Delete を外す、離した位置の再検査を
足さない、None を既存の問題として範囲外にする、enum と呼び出し側の確定の抑止は全呼び出し箇所で実装できる、同期保存の
限定理由、Atom の API)。指摘はコードで確かめ、正しいと判断した。

| 指摘 | 確認 | 対応 |
| --- | --- | --- |
| P2: 別の行を消すと §3.6 の値が消え、今の語が戻る。使っていない常設欄の削除で値が上書きされる | 改訂案の「違う語を消したときは前の値も消す」と、`Focused` が検索を始めないことを確認 | 値を置くのは `edit_owner(kind)` の今の下書きと同じ削除だけ。それ以外の削除では何もしない。解除も同じ種類だけ。1 つで足りる根拠を検索開始の境界に改めた (§3.6) |
| P2: 同じ束の押下・離しでは、集約の `clicked()` は最後のポインタ位置で判定する | `vendor/egui/src/context.rs` の `viewport.hits` と `pointer_button_targets` を確認 | × と行の受け付けを `pointer_button_targets()` の押下先で決める (入力を消す × と同じ)。テストを同じ束と別 pass の両方に (§6・§7) |
| P2: 階層表示のメニューは Enter で閉じた後も同じ pass で行を描く | `show_button` の Enter 処理の後に行のループがあることを確認 | Enter を受け付けた pass では行の選択・削除を受け付けない優先順位を明記し、テストを足した (§4・§7) |
| P3: 編集の通知が欄ごとにそろっていない | 一時バーの現在地・Everything、常設の Everything の分岐を確認 | 足す箇所と共通の解除関数を明記 (§3.6) |
| P3: テストの範囲の根拠が改訂前のまま | App に値を足すことを確認 | 「`src/app.rs` への機能追加」に当たるとして範囲を書き直した (§7) |

### 3 回目 (2026-12-13、同じセッション、対象 `7500ba9f4`)

2 回目の指摘のうち、値の所有・保持の条件、階層表示のメニューの Enter の優先、テストの範囲は解消と確認された。
残った 2 件をコードで確かめ、正しいと判断して直した。ほかに改訂による新しい問題は無いとされた。

| 指摘 | 確認 | 対応 |
| --- | --- | --- |
| P2: `pointer_button_targets()` はキャンセルされた離しも含む。行の `clicked()` はポインタ入力も含む | `ui_history_field.rs` の `clear_interaction_for` の注記と `vendor/egui/src/response.rs` の `clicked` / `clicked_with_keyboard_or_accessibility` を確認 | 所有の判定とクリック成立の判定を分け、キーボード・読み上げは `clicked_with_keyboard_or_accessibility()` で受ける (§6) |
| P2: コンテナの `filter_changed` は種別・OR の変更で立ち、下書きの編集では立たない | `ui_main.rs` の favsearch バーの `filter_changed` と `response.changed() \|\| menu_changed` の分岐を確認 | 解除の接続先を `favsearch_input_edited` の分岐に訂正 (§3.6) |

### 実装のレビュー 1 回目 (2026-12-13、GPT-6.1 Sol / xhigh、read-only、対象 `d206ddc27`)

P1・P3 なし、P2 1 件。detached の接続 (`remove_recent_folder_entry` を既存の `main_folder_history_available()` へつなぐ) は
**AGREE** (述語・viewport の経路を変えない、既存の所有境界への構造的な接続)。7 本の呼び出し式の値への読み替えと確定の抑止、
離脱の保留の設定・解除、A/B の削除先と保存の順序、ログに中身を出さないこと、保存失敗の扱い、スナップショット・fixture・
公開の説明は指摘なし。

| 指摘 | 確認 | 対応 |
| --- | --- | --- |
| P2: 押下と境界をまたぐ移動が 1 つの pass に入り、離しが次の pass になると、× と行の結果が入れ替わる (× の左端 +1pt で押して 2pt 行側へ動かし、次の pass で離すと `Pick`。逆は `Delete`) | コードで確認、指摘どおり。pass 内では `pointer_button_targets()` が押下の位置で押下先を解決する (`vendor/egui/src/context.rs` の mIV の変更)。しかし次の pass へ持ち越す押下先は upstream の `potential_click_id` で、これは pass の**最後のポインタ位置**の `hits.click` から決まる (`vendor/egui/src/interaction.rs` の `PointerEvent::Pressed`)。原因は egui の押下先の持ち越しにあり、今の版の入力を消す × (`clear_interaction_for`) と egui のボタン一般にも同じ制限がある (本機能で生じたものではない) | 本ブランチでは直さない。正しい直し方は `vendor/egui` で `potential_click_id` を押下ごとの位置から決めることで、共有の土台 (vendor の egui) の変更になり、egui の更新 (§1.1071) とも重なる。部品だけで押下先を覚え直すのは、入力を消す × と規則が分かれる症状への対処になるので採らない。どちらに転んでも、消えるのは作り直せる履歴 1 件か、移動 1 回 (戻れる) だけ。統括へ報告し、項目にするかの判断を仰ぐ |
