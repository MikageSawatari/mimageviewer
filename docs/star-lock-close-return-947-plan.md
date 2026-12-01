# ★固定中に全画面を閉じたときの戻り先 (§1.947) 設計

- 状態: 設計 (2026-12-01、設計担当 ClaudeCode Opus 5.5)。独立レビュー前。
- 正本の不具合: [next-release-backlog.md §1.947](next-release-backlog.md)。★固定の設計は
  [star-lock-snapshot-design.md](star-lock-snapshot-design.md) §4.4・§4.6。
- 観測 (利用者、v5.10.0 と v5.9.0 のインストーラ版): ★固定した一覧で PDF を開き、全画面を Esc か右上の ×
  で閉じると「スナップショット中は範囲外のフォルダに移動できません (★固定を解除してください)」と出て
  閉じられない。「ページを直接開く」が ON のときだけ起きる。
- 以下のコードの記述は、すべて設計担当のコード読み (worktree `pin-close-947-4eddc0`、master 45670e775)。
  実アプリでの観測は上の利用者の観測だけ。

## 1. 壊れている不変条件

「閉じる要求で決めた戻り先は、その時点の受付 (admission) が受け付ける」。

閉じる要求の戻り先を決める関数 `resolve_close_return_navigation` (src/app/close_return.rs) は、
特別な戻り先 (書庫の中の一覧・Everything・コレクション・ブックマーク・閲覧履歴・評価・展開・スマート
フォルダ) が無いとき、最後に `AddressBarNav::Direct(effective_folder の親, ExplicitList)` を返す。
この関数は★固定を見ない。そのナビは `OpenRequestOwner::Navigation` で受付に入り、
`snapshot_scope_allows_open` が親を固定の範囲外として断り、トーストを出す。全画面は閉じられたまま
戻り先へ移れず、利用者には「閉じられない」に見える (受付で断られた後の表示は実装時に確かめる)。

一方、一覧の BS (`grid_parent_action`、src/app/grid_parent.rs) は★固定を最初に見て、固定の一覧の
外にいれば `GridParentAction::SnapshotList` → `snapshot_return_to_list_view` で固定の一覧へ戻る。
閉じる経路だけが、★固定の範囲が受け付けない場合の帰り道を持っていない。

## 2. 同じ「閉じて戻る」の入口と型の数え上げ

### 2.1 戻り先を作る所 (producer) は 2 つ、決める関数は 1 つ

| producer | 状態 | 戻り先を決める時点 | 入口 |
| --- | --- | --- | --- |
| `handle_fullscreen_close_request` (app.rs) | `FullscreenCloseState::Live` / `LiveWithPresentation` | 消化 (`take_close_return_navigation`) の時点で `resolve_close_return_navigation` | 全画面の Esc・Enter・右クリック (ui_fullscreen.rs 34780・48006)、ゲームパッド (gamepad_input.rs 9542)、native 動画の閉じる (native_video.rs の 7 か所は `_immediate`)、viewer context の閉じる (viewer_context_registry.rs 7309)、コレクション (collection_grid.rs) |
| `transfer_terminal_close_return` (close_return.rs) | `FullscreenCloseState::Terminal(CloseReturn)` | 移す時点で `resolve_close_return_navigation`、結果を `CloseReturnEffect` に凍結 | 全画面の viewport の × / OS の閉じる (ui_fullscreen.rs 28369・28542 の `transfer_projected_terminal_close_return`)、viewport の退役 (viewport_retirement.rs 71・133)、viewer context の閉じる (app.rs 68812・69858・72790・105545、viewer_context_registry.rs 7303) |

ほかに `chosen_zip_list_return` (書庫の一覧から選んだ内側の本) が `LiveZipListReturn` を作るが、
これは書庫の中の一覧へ戻るので★固定の範囲の内側に留まる (固定した ZIP の中)。今回は変えない。

消化する所は `take_pending_return_to_parent_nav[_with_focus]` (update の合流点 app.rs 62126・106043、
`handle_fullscreen_close_request_immediate`) だけで、どれも `take_close_return_navigation` を通る。
**入口がいくつあっても、戻り先は `resolve_close_return_navigation` の 1 か所で決まる**。
直す場所はここ 1 か所にする。

### 2.2 場合ごと

| 場合 | 今の動き (コード読み) | 直した後 |
| --- | --- | --- |
| 「ページを直接開く」OFF、Esc / × / 右クリック | `auto_open_for_current_container` が false → `close_fullscreen` で本のページ一覧 (L2) へ。受付を通らない | 変えない |
| 全画面の BS | `close_fullscreen` を直接呼んで L2 へ (ui_fullscreen 側) | 変えない |
| ON、★固定の項目そのものが PDF / ZIP / CBZ / EPUB / 変換した RAR・7z・LZH | 親 (EPUB・変換書庫は `archive_source_override` の元ファイルの親) を Direct で開き、受付が断る | **固定の一覧へ戻る** |
| ON、★固定の項目が画像だけのフォルダ (追加設定 ON の画像フォルダの本) | 同上 | **固定の一覧へ戻る** |
| ON、固定したフォルダ A の中の本 Z を開いた | 親 A は★固定の項目なので受付が通り、A の一覧へ戻って Z を選ぶ | 変えない (§4 の判断) |
| ON、本のページ一覧そのもので★固定した (固定の起点 origin が PDF・ZIP) | `current_folder == origin`。親は範囲外で、受付が断る | **全画面を閉じるだけ** (見えている一覧が固定の一覧) |
| F12 の別窓 (main に連動) の × | main の context で `transfer_terminal_close_return` → 同じ関数 | 同じく直る。detached 側の述語・経路は変えない |
| F12 の独立の別窓・複数ウィンドウの独立 bundle | main 以外の context は戻り先を持たない (`transfer_terminal_close_return` は main 以外で戻る、`handle_fullscreen_close_request` も main 以外は閉じるだけ)。navigation_scope が detached_physical なら★固定の受付も素通り | 変えない |
| Everything の結果からの本 | ★固定を有効にすると検索は閉じる (§4.5) ので、両立しない | 変えない |

## 3. 直し方

### 3.1 戻り先を型で返す

`resolve_close_return_navigation` の戻り値を、ナビだけの組から型付きの戻り先に変える。

```rust
pub(super) enum CloseReturnTarget {
    /// 今までの戻り先 (ナビと、着地後に選ぶ名前)。
    Navigation { nav: AddressBarNav, select_after_load: Option<String> },
    /// ★固定の範囲が受け付けない戻り先の代わりに、固定の一覧へ戻る (§1.947)。
    PinnedList,
}
```

`CloseReturnEffect` (Terminal に凍結する効果) にも `PinnedList` を足す。

### 3.2 戻り先を決める規則 (★固定の範囲の所有者に聞く)

`resolve_close_return_navigation` は、候補のナビを決めた後、★固定が有効な main の context で
**そのナビを受付が★固定の範囲として断るなら**、候補の代わりに `PinnedList` を返す。判定には受付と
**同じ述語** `snapshot_scope_allows_open(path, owner)` を、受付と同じ owner で使う。
こうすると「決めた戻り先を受付が断る」組み合わせが、構造上なくなる (§1 の不変条件)。

- 判定の対象は、パスを持って受付に入るナビだけ。今の関数が返し得るナビのうち、少なくとも
  `Direct` (owner = `Navigation`) と `CollectionSource` (owner = `CollectionGridPhysical`) がそれに当たる
  (設計担当のコード読み)。**実装担当は、この関数が返し得る全ナビを列挙し、どれが
  `snapshot_scope_allows_open` を通るかをコードで確かめて、その全部を同じ判定に掛ける**。
  パスを持たないナビ (`EverythingResults`・`Bookmarks`・`RatingViewBack`・`ZipListReturn` など) は、
  受付で★固定の判定を受けないことを確かめたうえで対象外にする。
- 判定の述語を複製しない。ナビ → (パス, owner) の対応を 1 つの関数に置き、受付側と食い違わないように
  する (できれば受付側もこの対応を使う。範囲を広げすぎるなら resolver 側だけでよい)。
- 親が無い (`current.parent()` が None) ときの今の扱い (戻り先なし → 閉じるだけ) は変えない。

### 3.3 `PinnedList` の実行

`take_close_return_navigation` が `PinnedList` を受け取ったら、ナビを返さずにその場で実行し、
`None` を返す。これは既存の `RetireNoDestination` (戻り先なしで閉じる) と同じ形で、`None` を受けた
後の Focus の扱い (`take_pending_return_to_parent_nav_with_focus` → `finish_fullscreen_close_dispatch_focus`)
と、`_immediate` の経路はそのまま使える。

- Live (`Live` / `LiveWithPresentation`): viewer はまだ開いている。`RetireNoDestination` と同じ閉じ方
  (`change_main_context_for_visible_grid(false)`、detached の保存・直接読みの退役・内容の閉じを含む) で
  閉じてから、固定の一覧へ差し替える。閉じと差し替えは同じ呼び出しの中で行い、L2 を 1 フレームも
  見せない。`LiveWithPresentation` の描画資源は使わずに捨てる (今の `RetireNoDestination` と同じ)。
- Terminal: viewer は既に畳まれている。固定の一覧への差し替えだけを行う。
- 差し替えは BS と同じ `snapshot_return_to_list_view` の中身を使う。ただし次の 2 点は閉じる経路の規則:
  - **起点 (origin) にいるとき**は、差し替えもトーストもしない。見えている一覧が固定の一覧なので、
    閉じるだけで終わる。今の `snapshot_return_to_list_view` は起点の判定より前に EPUB の lease を
    取ろうとするので、起点の判定を先にする (BS の動きは変えない)。
  - **カーソル**: 閉じる経路は今まで「閉じた本を親の一覧で選ぶ」(`select_after_load`) 契約を持つ。
    固定の一覧へ戻るときも、閉じた入れ物を持つ★固定の項目 (`snapshot_owner_entry(閉じる前の
    effective_folder)`) にカーソルを置き、見える位置へスクロールする。既存のカーソル・スクロールの仕組み
    を使い、新しい pending の旗を足さない。`select_after_load` は**設定しない** (読み込みを通らないので、
    残ると次の無関係な読み込みで適用されてしまう)。BS は今のまま (カーソルなし・先頭) にする。
- Terminal の凍結から消化までの間に★固定が解除された・起点が変わった場合は、差し替えずに閉じるだけで
  終える (固定の一覧が無いので)。まれな組み合わせとして扱い、仕組みは足さない。

### 3.4 変えないもの

- `auto_open_for_current_container` の判定、`handle_fullscreen_close_request` の入口ごとの分岐、
  `chosen_zip_list_return`、全画面の BS、「ページを直接開く」OFF の動き。
- detached の述語・viewport の経路 (`projected_detached_close_owner`、`transfer_terminal_close_return`
  の main 判定、viewport の退役)。触るのは、そこから呼ばれる戻り先の決定と、その消化だけ。
- 受付 (`snapshot_scope_allows_open`、`claim_open_request_owner*`) の判定内容。

## 4. 判断: BS と完全にはそろえない

BS は★固定中なら起点以外どこからでも固定の一覧へ戻る。閉じる経路を完全に BS とそろえると、
「固定したフォルダ A の中の本 Z を閉じると A へ戻って Z を選ぶ」という、今動いているリリース済みの
動きが「固定の一覧へ戻る」に変わる。★5 のシリーズのフォルダを固定して 1 冊ずつ読む使い方では、次の
巻を選ぶために A へ入り直すことになり、通常の使い方が不便になる (CLAUDE.md「通常の使い方が不便になる
変更は相談」・「挙動統一は実際に壊れているケースだけ」)。

このため規則は「受付が★固定の範囲として断る戻り先だけを、固定の一覧へ置き換える」にした。壊れている
場合 (親が範囲外) だけが変わり、動いている場合は変わらない。判定は受付と同じ述語なので、「決めた戻り先
を受付が断る」状態はどの入口からも作れない。完全にそろえる案は、利用者が望めば後から選べる。

## 5. 設計の簡素化の検討 (CLAUDE.md)

- 閉じる要求の状態 (`FullscreenCloseState`) に新しい状態を足さない。Live は消化の時点で、Terminal は
  凍結の時点で戻り先を決める今の所有を使い、戻り先の種類を 1 つ足すだけにする。
- 「断られたら固定の一覧へ戻る」を受付の失敗の後に足す案は採らない。受付の失敗後の回復になり、
  非同期の受付 (worker の分類・物理遷移) の各終端に同じ回復を足すことになる。決める時点で受付と同じ述語
  に聞けば、断られる戻り先がそもそも作られない。
- まれな失敗 (EPUB の lease が取れない等) は既存のトースト・ログのまま。仕組みは足さない。

## 6. テスト

状態遷移 (App を組み立て、閉じる要求 → 消化 → 状態):

1. 物理フォルダ P で★固定 = [book.pdf, 画像, …]。book.pdf を「ページを直接開く」ON で開いて全画面 →
   閉じる要求 → 消化: 全画面が閉じ、items が固定の一覧、`current_folder == origin`、★固定は有効のまま、
   範囲外のトーストが出ない、カーソルが book.pdf の項目。
2. 1 と同じ形を ZIP・CBZ・EPUB (`archive_source_override`)・変換した RAR (override)・画像だけのフォルダの本で。
3. 固定したフォルダ A の中の Z.zip を開いて閉じる → 今までどおり A の一覧へ戻り Z を選ぶ (Direct のまま)。
4. PDF のページ一覧で★固定 (origin = PDF) → ページを開いて閉じる → 全画面が閉じるだけ、一覧は固定の一覧の
   まま、トーストなし。
5. Terminal: `transfer_terminal_close_return(main, User)` → 効果が `PinnedList` → 消化で固定の一覧。
6. `handle_fullscreen_close_request_immediate` (native 動画の経路) で 1 と同じ結果。
7. 「ページを直接開く」OFF で閉じる → L2 (変わらない)。全画面の BS → L2 (変わらない)。
8. Terminal の凍結後に★固定を解除してから消化 → 差し替えず閉じるだけ、トーストなし。
9. resolver の単体: 範囲内の親なら `Navigation(Direct)`、範囲外なら `PinnedList`、★固定なしなら今までどおり。
   `CollectionSource` など、受付で★固定の判定を受ける他のナビも同じ。

入口ごとの handler レベル (既存の close の handler テストの形に合わせる):

10. 全画面の Esc、Enter、右クリック、ゲームパッドの閉じる、viewport の × (OS の閉じる)、native 動画の閉じる、
    F12 の連動した別窓の × について、それぞれの handler を駆動して 1 と同じ結果 (固定の一覧・トーストなし)
    になること。独立の別窓の × は今までどおり (main の一覧を変えない)。

## 7. 文書

- star-lock-snapshot-design.md §4.6 の表の Esc の行に、「ページを直接開く」ON で本を閉じたときの戻り先
  (範囲内の親 / 固定の一覧 / 起点では閉じるだけ) を書く。
- backlog §1.947 の状態を更新。マニュアルに★固定と「ページを直接開く」の組み合わせの記述があれば確かめる。
- detached-rework-plan.md §11 に、触れた範囲 (閉じる戻り先の決定と消化。detached の述語・経路は不変) と
  合意を記録する。
