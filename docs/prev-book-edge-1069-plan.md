# 先頭でさらに前へ送ると前の本の末尾へ戻る設定 (§1.1069) 設計

作成: 2026-12-20 (設計 = ClaudeCode Opus 5.5)。状態: **設計確定 第 3 版 (独立レビュー 2 回、第 2 回 ACCEPT_WITH_CHANGES の指摘を反映。§11)**。実装前。
バックログ: [next-release-backlog.md §1.1069](next-release-backlog.md)。5ch 新スレ >>135。

関連: [末尾から次へ §1.1023](boundary-advance-1023-plan.md) (本設計はその router と受付をそのまま使い、§7 の
「先頭では止まる」を選択肢つきで改める)、[前の本を末尾から開く §1.1040](operation-script-plan.md) §22
(末尾の着地 `BookOpenPosition::Last` の正本)、[keymap 仕様](keymap-spec.md)、[一覧順移動](list-order-book-navigation-plan.md)、
並行中の [Ctrl+↑↓ を一覧の表示順へ §1.1127](list-order-ctrl-nav-1127-plan.md) / [まとめ](browse-navigation-bundle-plan.md)、
[detached-rework-plan.md](detached-rework-plan.md) §2 / §11。

行番号は master 3cf933341 時点。出どころはコードの読みで、実行時の観測ではない。

## 1. 要望と結論

全画面で本やフォルダの**最初の表示単位にいるときに、さらに「前」へ送ると、Ctrl+↑ と同じ順の前のフォルダ・本を開き、
その最後の表示単位に着地する**選択肢を足す。先頭を表示しただけでは移らず、そこでさらに前へ送った 1 回目で移る。

- 「先頭 / 末尾でさらに送ったとき」の 3 択に **4 つ目** を足す: 「先頭から前、末尾から次のフォルダ・本へ移る」。
  既存の 3 つ (止まる / ループ / 末尾から次へ進む) の意味と既定 (止まる) は変えない。
- 探す順は **Ctrl+↑ (`handle_fullscreen_ctrl_nav_context(.., forward = false, ..)`) と同じ**。新しい探索順を作らない。
  §1.1023 の「次へ」が Ctrl+↓ を使うので、行き来は同じ順を逆にたどる。§1.1127 のまとめで Ctrl+↑↓ の順が変わると、両方向に同じく効く (§9)。
- 着地は **§1.1040 の `BookOpenPosition::Last`** (移動先の本を開いて End を押したときと同じ位置、非表示ページ・見開き・分割・連結を考慮)。
  「移動: 続きから」の設定 (`book_nav_resume`) は、戻るときは使わない (常に末尾)。
- 1 入力で移るのは高々 1 冊。本の移動中の入力は捨てる (§1.1023 §6 の受付をそのまま使う)。
- Last を運べない場所 (コレクション・スマートフォルダ・★固定・お気に入り検索・アイテム検索の掘り下げ) では移らず、
  理由の案内を出す (§5.3)。Ctrl+↑ がもともと移らない場所 (Ctrl+F 中など) は Ctrl+↑ と同じ no-op 案内。

## 2. 設計の簡素化 (CLAUDE.md「状態の組み合わせを減らす」)

| 手 | 採否 | 理由 |
| --- | --- | --- |
| 4 つ目の選択肢を**同じ相互排他の 1 つの選択**に足す | 採用 | 「先頭の前」と「末尾の次」を別々の設定にすると、ループ × 先頭で戻る などの組み合わせを定義しなければならない。4 択なら読み口の enum 1 つで決まる |
| 境界の結果は **§1.1023 の router 1 か所**で決める | 採用 | 境界の 6 経路 (同期・非同期) は既に router を呼んでいる。router の中で向きごとに「移るか」を決めるだけで、各経路に分岐を散らさない |
| 着地は **§1.1040 の Last を読み込み要求に載せて運ぶ** | 採用 | 移動後に End を予約する仕組み (別の pending) を作らない。§1.1040 で列挙・変換・hydration・本の構成の許可の各 owner が既に位置を運ぶので、Ctrl+↑ の要求にも同じ値を載せる |
| `FolderNavMode::Fullscreen` に **二値の着地の指定** (`Configured` / `Last`) を足す | 採用 | 物理 DFS の結果処理 (`reopen_fullscreen_after_folder_nav_load_for_mode`) は既に位置を受け取る。通常の Ctrl+↑↓ が設定を読む時点は変えない (§5.5) |
| コレクション・スマートフォルダ・★固定・検索にも Last を運ぶ | 不採用 (第 2 段) | §1.1040 と同じ判断。各 owner に位置を足すと割り込みの組み合わせが増える。移らずに案内する。§1.1127 のまとめでこれらの経路は作り直されるので、その後に広げる |
| Last の巻が全部非表示なら前の巻を探し直す | 不採用 | §1.1040 D4' と同じ。「この巻には表示できるページがありません」で終える |
| 戻った先で「続きから」の保存位置を使う | 不採用 | 「前へ戻る」の着地が保存位置で揺れる。前へ読み戻る操作として末尾に固定する |

まれな失敗 (前の本の読み込み失敗など) は既定の割り切り (Ctrl+↑ の既存の失敗時の案内・ログのまま)。

## 3. 設定

### 3.1 保存

- 既存の `fullscreen_manual_nav_wrap` と `fullscreen_manual_nav_advance_folder` (どちらもリリース済み) は名前・意味・既定値を変えない。
- 新しく `Settings::fullscreen_manual_nav_advance_backward: bool` (`#[serde(default)]`、既定 `false`) を足す。新しい項目なので移行は不要。
- 4 つ目の選択は **(wrap, advance, backward) = (false, true, true)** で保存する。旧版はこの設定を知らないので
  advance = true の「末尾から次へ進む」として読む (先頭では止まる)。旧版へ戻しても壊れない。
- 実行時の読み口は 1 つ (`fullscreen_manual_nav_end_action`) のまま、enum に `AdvanceBothWays` を足す:

```rust
pub enum FsManualNavEndAction { Stop, Wrap, AdvanceFolder, AdvanceBothWays }
// advance && backward → AdvanceBothWays、advance → AdvanceFolder、wrap → Wrap、それ以外 → Stop。
// backward だけ true (取り込みで起こり得る) は advance が false なので無視する (Wrap / Stop)。
impl FsManualNavEndAction {
    /// その端でさらに送ったとき、前後のフォルダ・本へ移るか。
    pub fn moves_folder_at(self, at_end: bool) -> bool; // AdvanceFolder → at_end、AdvanceBothWays → true
    /// どちらかの端で本の移動を起こし得るか (§1.1023 §6.1 の入口の判定用)。
    pub fn moves_folder(self) -> bool;                    // AdvanceFolder | AdvanceBothWays
}
```

- `== FsManualNavEndAction::AdvanceFolder` を直接比べている箇所は、意味に応じてこの 2 つへ置き換える (§5.1 の一覧)。
  他のコードは 3 つの bool を直接読まない (テストの設定書き込みを除く)。

### 3.2 環境設定の画面

`draw_fullscreen_manual_nav_wrap_setting` (`src/ui_dialogs/preferences/pages.rs` 13530 付近) のラジオを 4 つにする。

- 「止まる」/「反対側の端へ移る (ループ)」/「末尾から次のフォルダ・本へ進む」/ **「先頭から前、末尾から次のフォルダ・本へ移る」**
- 4 つ目の説明 (1 行): 「先頭でさらに前へ送ると、{FsCtrlNavPrev} と同じ順で前のフォルダや本を開き、最後のページから表示します。」
  キーは固定で書かず、3 つ目の説明 (`Keymap::folder_advance_hint`、`src/keymap.rs` 9490) と同じく実効割り当てから作る
  (`folder_advance_both_ways_hint` を足す。未割り当てならキー部分を省く。keymap-spec「操作ヒントのキー表示」)。
  固定文字列の検査 (`src/keymap/shortcut_literal_tests.rs`) を通す。3 つ目の説明は変えない。
- 書き込みは 3 つの bool を揃える: 止まる (F,F,F) / ループ (T,F,F) / 次へ (F,T,F) / 両方向 (F,T,T)。
- 既存のスナップショット (`fullscreen_manual_nav_wrap_setting_*`) を更新し、4 つ目の選択状態を 1 枚足す。
- 環境設定の検索索引 (`search_index.rs`) に 4 つ目の文言と「前の本」「先頭」「戻る」で引ける語を足す。

### 3.3 設定の書き出し・読み込み・MCP

- `settings_transfer.rs` の項目表へ `fullscreen_manual_nav_advance_backward: bool` を「閲覧表示の先頭から前のフォルダ・本へ移る」として足す
  (網羅トグル・往復・欠落・不正値の既存テスト形に合わせる)。既存 2 行は変えない。
- MCP の設定ツールに個別の対応表があれば同じ形で足す (無ければ不要。実装担当がコードで確認する)。

### 3.4 キー操作

- 新しい操作は足さない (既存の前後移動の境界の意味を設定で変えるだけ)。`KeyAction`・keymap.ini は変わらない。
- mIV Remote の Web UI は端末側で独自に前後移動しており、本設定は効かない (§1.1023 と同じ)。

## 4. 対象にする入力 / しない入力

**§1.1023 §4 とまったく同じ集合** (router を通る手動の前後移動の境界)。ページ送りキー・ホイール・左右クリック・HUD の前後ボタン・
ゲームパッド・マウス割り当て・動画/音声の plain ↑↓ / ホイール / 前後ファイルボタン・音楽表示の前後ボタン・コレクション直下の項目移動。
Home / End・固定量ジャンプ・見開きのずらし・明示の Ctrl+↑↓・連結読みのスクロール・スライドショーの自動送りは対象外のまま。

## 5. 構造

### 5.1 router と向き

`finish_manual_page_navigation_at_edge` (`src/ui_fullscreen.rs` 49338) を次に改める:

```text
if end_action.moves_folder_at(at_end):
    if fullscreen_context_navigation_in_progress(): drop (ログだけ、今と同じ)
    if at_end: handle_fullscreen_ctrl_nav_context(ctx, fs_idx, true, native_toast)        // 今と同じ
    else:      handle_fullscreen_ctrl_nav_context_at(ctx, fs_idx, false, native_toast, Last) // 新
    return true
それ以外: 今と同じ境界案内
```

- 戻り値の意味 (Ctrl の入口へ渡したら true) は変えない。native の Boundary 分岐の受理報告も同じ。
- `== AdvanceFolder` の直接比較の置き換え (実装担当はこの一覧の漏れを `rg 'FsManualNavEndAction::AdvanceFolder'` で確かめる):

| 箇所 | 置き換え |
| --- | --- |
| router (`src/ui_fullscreen.rs` 49347) | `moves_folder_at(at_end)` |
| 静止画の入口の捨て (`src/ui_fullscreen.rs` 50125、§1.1023 §6.1 の 1) | `moves_folder()` |
| native の入口 (`src/app/native_video.rs` 16609、同 2) | `moves_folder()` |
| 音楽の前後ボタン (`src/ui_music_panels.rs` 1195、同 3) | `moves_folder()` |
| 本の構成の 6b (`src/app/book_composition_permission.rs` 2529) | 下の 5.4 |
| 環境設定の画面・設定のテスト | 4 択へ |

### 5.2 Ctrl+↑ の入口に位置を足す

`handle_fullscreen_ctrl_nav_context_with_admission` (`src/ui_fullscreen.rs` 49398) に `landing: FolderNavLanding` (§5.5) を足す
(仮称 `handle_fullscreen_ctrl_nav_context_at`)。既存の呼び出し (Ctrl+↑↓ のキー・router の前向き・Hidden 継続の admission 付きの再入) は
`Configured` を渡し、今と同じ動作にする。`Last` を渡すのは router の後ろ向きだけ。各分岐での Last の扱いは、§1.1040 の兄弟末尾
(`handle_fullscreen_sibling_nav_context_with_position`、同 49636) の表と同じ考え方にする:

| 元の順序 (Ctrl 入口) | Last の扱い |
| --- | --- |
| admission / モーダルの拒否、一覧順移動の準備中 | 今と同じ |
| 一覧由来の累積 (`accumulate_list_origin_fullscreen_navigation`) | Last は累積しない。進行中なら捨てる (兄弟末尾と同じ `position.is_last() && fullscreen_context_navigation_in_progress()`) |
| sequence が進行中 / 表示待ち lock | Last は再投入しない (`locked_fullscreen_folder_nav_request` で Fullscreen へ合流させない)。捨ててログ |
| スライドショー停止・deferred delta の破棄 | 今と同じ |
| detached collection 由来 + ZIP 内 | ZIP 内 DFS に Last を渡す (§5.6)。端なら次の行へ |
| detached collection 由来の一覧由来移動 | **移らず案内** (§5.3) |
| 独立 detached の物理 DFS | `Fullscreen { landing: Last }` で物理 DFS (still-only の規則はそのまま) |
| CollectionRoot の一覧由来移動 | 移らず案内 |
| DetachedIndependent | 今と同じ no-op 案内 |
| ★固定 (`is_snapshot_active`) | 移らず案内 (`snapshot_navigate` を呼ばない) |
| アイテム検索: 掘り下げ中 | 移らず案内。掘り下げていない結果一覧は今と同じ no-op |
| お気に入り検索 | nav_stack が空なら今と同じ no-op、空でなければ移らず案内 |
| タグビュー | nav_stack が空なら今と同じ no-op。空でなければ、`Configured` は今の handler (`handle_fullscreen_list_order_nav_context`)、`Last` は位置つきの handler (`handle_fullscreen_list_order_nav_context_with_position`、§1.1040 で対応済み) |
| 検索欄 / サブフォルダ展開 | 今と同じ no-op |
| ZIP 内 DFS | Last を渡す (§5.6)。端なら下へ続く |
| コレクション・スマートフォルダの一覧由来移動 (`start_list_origin_fullscreen_navigation_with_admission`) | 移らず案内。判定は **副作用のない述語**で行い、start 関数を試し呼びしない |
| 物理 DFS (`effective_folder` 起点) | `Fullscreen { landing: Last }` |

- 一覧由来移動に入るかどうかの述語は、`start_list_origin_fullscreen_navigation_with_admission(.., sibling = false, ..)`
  (`src/app/collection_navigation.rs` 2715) が true を返す条件と一致させる。レビューの読みでは
  `collection_outer_fullscreen_navigation_available(fs_idx) || top_level_grid_view.smart_folder().is_some()` (同 2893)。
  兄弟用の `smart_folder_book_navigation_available()` は Root を除くので使わない。一致しない場合は設計担当へ返す。

### 5.3 移らない場所の案内

- 新しい `FsNavNoOpReason::PreviousBookLastUnavailable` を足し、`show_fullscreen_nav_noop` で出す (native の窓でも同じ関数が native toast にする)。
  native には題 (`nav_noop_title`) だけが届くので、**題だけで意味が通る**文にする: 「この場所では前の本の末尾へ戻れません」。
  egui の補足行は、`FsCtrlNavPrev` の実効割り当てがあれば「{キー} 前のフォルダ・本へ」(操作名の表示。移動先があることは保証しない)、無ければ補足なし。
- 境界案内 (`FsBoundaryHint::Edge`、「先頭です」) は出さない (移動の対象を探した結果の案内なので、Ctrl+↑ の no-op と同じ扱い)。
- 案内の表示の有無は既存の no-op 案内の規則に従う (境界案内の表示設定の影響も既存の no-op と同じ)。

### 5.4 本の構成の非表示ページ (§1.1023 の 6a / 6b)

- 6a (`finish_book_navigation_at_origin`): purpose `Previous` は既に `at_end = false` で router を呼ぶ。router の変更だけで効く。
- 6b (`book_composition_permission.rs` 2529、有限探索が尽きた終端): 今は `AdvanceFolder` かつ purpose `Next` のときだけ router (`at_end = true`)。
  この共通の arm には `FirstInBook` なども入るので、purpose を **Next / Previous に明示して限定**する:
  `matches!(intent.purpose, Next | Previous) && end_action.moves_folder_at(intent.purpose == Next)`。
  route の条件 (`FullscreenNavigation` / `ContinuousSeek`)・`fullscreen_idx` の条件と、それ以外の分岐は変えない。
  今の Previous の有限探索切れは最後の `NoPlayableItem` 通知・`close_fullscreen()` に落ちる。両方向の選択のときだけ router (`at_end = false`) へ変わり、
  他の 3 択では今のまま (`FirstInBook` の除外を固定する既存テスト `manual_nav_wrap_book.rs` 1327 付近は期待値を変えない)。

### 5.5 `FolderNavMode::Fullscreen` に「末尾指定」を持たせる

- `FolderNavMode::Fullscreen` に **二値の着地の指定**を持たせる (仮称 `Fullscreen { landing: FolderNavLanding }`、
  `enum FolderNavLanding { Configured, Last }`)。`Configured` は今と同じ「着地は設定に従う」で、設定を読む時点は**今のまま変えない**
  (結果処理・hydration の後・変換の予約・即時結果・detached の modal・★固定由来の継続など、今 `book_nav_resume` を読んでいる箇所。
  `src/app.rs` 50899, 69383, 69416、`src/app/archive_modal.rs` 460、`src/app/snapshot_ops.rs` 2326, 2458)。
  入力時に位置を固定する案は、待機中に設定が変わったとき今と結果が変わるので採らない (独立レビュー r1 P2-3)。
- `Last` は router の後ろ向きだけが作る。`book_position()` (`src/app.rs` 9017) は `Configured` で `None`、`Last` で `Some(Last)` を返す。
  これで `single_book_admission` (`ExplicitLast`)、`folder_nav_mode_same_kind` (Last は合流しない)、
  `inflight_fullscreen_folder_nav_mode` (Last を返さない。兄弟と同じ規則を `Fullscreen` にも) が Last を単発として扱う。
  通常の兄弟・一覧順・`SlideshowNext` は変えない。
- 結果処理は、`Last` のときだけ位置 `Last` で `reopen_fullscreen_after_folder_nav_load_for_mode` を呼び、continuation の mode に
  元の `Fullscreen { Last }` を渡す。`Configured` は今の呼び分け (結果処理の `with_adoption`、hydration の後・即時結果の `for_mode` 直呼び。`src/app.rs` 50899, 69416) のままにし、
  `book_position()` の拡張だけで Last を見分ける。ZIP 内 DFS の `Configured` も今の設定の参照 (46083) のまま。
- 名指しの match (`SiblingFullscreen` と `Fullscreen`。`src/app.rs` 66275, 66697, 68553, 68989, 69122, 69206, 69227, 69358, 91372、
  `src/app/archive_modal.rs` 366、`src/app/page_overview.rs` 768、`src/app/snapshot_ops.rs` 3014、`src/ui_fullscreen.rs` 49099, 49135 など。
  漏れは `rg 'FolderNavMode::(Sibling)?Fullscreen'` で確かめる) を 3 つに分類し、実装報告に表で残す:
  (a) 兄弟移動だけの意味 (「前の兄弟フォルダはありません」、`sibling_only`) → 変えない、
  (b) 全画面の移動に共通の意味 (close 時の取消 91364 付近、archive modal、表示待ち) → `Fullscreen { .. }` のまま両方を含める、
  (c) Last の着地のための分岐 → `book_position().is_some_and(is_last)` に揃え、`Fullscreen { Last }` も同じ扱いにする。
  `reopen_fullscreen_after_folder_nav_load_at` (68542) が Last を `SiblingFullscreen { Last }` へ写している点、変換の復帰が位置しか持たない経路
  (`snapshot_ops.rs` 3014) で兄弟由来と推測している点は、`Fullscreen { Last }` が来ても同じ着地になるか確かめ、推測が要るなら元の mode を運ぶ。
- 前のフォルダが無いときは今の `Fullscreen` の終端 (`NoImageFolder`) のまま。

### 5.6 ZIP の中の巻移動

- `zip_nav_dfs_fullscreen_with_admission` (`src/app.rs` 46027) に着地の指定を足す。
- **scope を作れる巻**: `Last` のときは `DeferredFsReopen.position = Last` にする。`ArchiveBookEntry::Dfs(Navigation { forward })` は残してよい
  (Last では継続の取り出しが `None`、許可は `LastInBook`、候補なしは `LastBookUnavailable`。`src/app.rs` 5035, 47230、
  `book_composition_permission.rs` 2445, 2718)。巻が全非表示なら「この巻には表示できるページがありません」で終え、`ContinueDfs` を作らない。
- **scope を作れない巻** (例 `01:巻`、§1.1047 の fixture `manual_nav_wrap.rs` 4241): 今は先頭候補を `complete_book_zip_dfs_target` へ渡し
  `FirstInBook` / `ZipDfs` で開く (46094)。`Last` のときは、選んだ巻を対象に **位置つきの共通の着地** (§1.1040 の Last の解決、
  外から巻だけの ZIP に入るときの `FirstPage` + `entering_archive_book()` の扱い、`src/app.rs` 69679, 47155 が参考) へ渡し、巻の末尾に着く。
  通常の Ctrl とスライドショーの分岐は今のまま。共通の着地へ渡す形が既存の関数で作れない場合は、作らずに設計担当へ返す。
- **単発の受付**: 物理 DFS は `start_folder_nav_with_admission` が `SingleBookNavigation(ExplicitLast)` を付ける (`src/app.rs` 66249)。
  ZIP 内 DFS はここを通らず `begin_fs_folder_navigation_sequence` の `Ordinary` のまま (46049、`src/ui_fullscreen.rs` 14929)。
  既存の単発分類の設定を小さな共通関数に抜き出し、ZIP 内で `Last` の移動が確定したときにも同じ分類を付ける。表示待ちへの移譲・再 capture の後も同じ分類が残ることをテストで確かめる。
- 逆 DFS で直下画像を持つ前の階層が見つからないとき (最初の子から親へ戻り、親に直下画像があればそこで止まる。`src/zip_tree.rs` 613, 736)、今の Ctrl+↑ と同じく ZIP を抜け、
  ZIP の外の既存の順 (一覧由来の判定 → 物理 DFS `Fullscreen { landing: Last }`) へ続く。前の本が巻だけの ZIP なら
  §1.1040 の `seek_last_images` で直下画像を持つ最後の巻を選ぶ。
- 独立 detached の物理 DFS が通常の ZIP 内 DFS より先に分岐する今の順 (`src/ui_fullscreen.rs` 49451, 49589) は変えない。
- スライドショーの経路 (`sequence_ctx = None`) は今のまま。

### 5.7 着地の種類

§1.1040 §22.4 の表をそのまま使う。新しい着地の計算は作らない。

- native 動画のタイル表示中もホイールは前後移動に入る (`src/app/native_video.rs` 7683)。通常の動画の着地はタイルを戻す処理
  (`src/app.rs` 68775) を通るが、Last は 68738 の共通着地へ進み、そこを通らない。今回 native のページ送りから初めて Last に届くので、
  Last で動画に着いたときも通常の Ctrl+↑ と同じタイルの扱い (`restore_video_tile`) になるよう、着地の後段を共用する。
  タイルへ戻すかの判定は**最終の着地の index** (Last の解決後、`src/app.rs` 47230 付近) で行い、通常の入場の先頭候補 (68666) では判定しない
  (先頭が静止画で末尾が動画のフォルダ、またはその逆で結果が変わるため)。`restore_video_tile` は hydration の継続には残る (68638) が
  `DeferredFsReopen` には無い。通常フォルダの動画は構成の許可の対象外なので、同期で確定した最終の着地から既存の復帰処理を共用する見込み。
  共用に新しい状態が要る場合は、作らずに設計担当へ返す。

| 移動先 | 着地 |
| --- | --- |
| 画像フォルダ | 最後の表示単位 (End と同じ)。見開きは最後の見開き、分割は末尾画像の前半 (既存の End の仕様) |
| 連結読みが効く本 | 連結の対象集合の末尾 |
| ZIP / RAR / 7z (変換・直読み) / PDF / EPUB 変換済み | 列挙・変換・hydration・本の構成の許可を待ってから末尾 (`DeferredFsReopen.position`・`ArchiveConvertDeferredFullscreen.reopen.position`) |
| まだ列挙していない本 | `fs_nav_after_pdf_enumerate` に Last を保持し、列挙後に末尾 |
| 巻だけの ZIP | 直下画像を持つ最後の巻の末尾 |
| 末尾が動画 | 動画を普通に開く (末尾へシークしない)。動画のタイル表示中に戻ったときのタイルの扱いは、**通常の Ctrl+↑ で動画に着いたときと同じ**にする (下記) |
| 表示できるページが無い | 既存の表示不能の終端と案内 |

## 6. 受付 (「1 入力で高々 1 冊」)

(ZIP 内の Last にも単発の分類を付ける。§5.6)


§1.1023 §6 / §6.1 をそのまま使う。

- router の前で `fullscreen_context_navigation_in_progress()` なら捨てる (前向きと同じ)。
- 入口の捨て (§6.1 の 3 入口) は `moves_folder()` の間だけ働く。両方向の選択で先頭の「前」も本の移動になるので、入口の判定も両方向で同じ。
- Last の要求自体は単発 (`ExplicitLast`)。移動中に届いた明示の Ctrl+↑↓ は今までどおり Ctrl の規則で扱う。

## 7. 複数窓 (F12 / detached)

- 設定は全窓共通。router と述語は操作した窓の mount 中 context の状態だけを読む (§1.1023 §8 と同じ)。
- 独立 detached の静止画窓は `detached_physical_folder_nav_available()` の既存の分岐で `Fullscreen { Last }` の物理 DFS (§1.1040 の兄弟末尾と同じ判定)。
  F12 で切り離したメイン所有の窓はメインと同じ分岐。動画・音声の独立窓は今の no-op。
- App に新しい状態 (bool / Option / pending) は足さない。位置は読み込み要求の payload (`FolderNavMode`・`DeferredFsReopen`) に載せるだけ。
  detached 述語・viewport の生成 / 配送 / 寿命・context の mount / swap には触れない。
- CLAUDE.md「Detached viewer リワーク中のルール」: 別ウィンドウの中で新しく Ctrl+↑ 相当の移動 (末尾着地) が起きるので、
  症状パッチではなく受理済み要求の共用である (§1.1040 と同じ所有の形) ことを設計レビュー・実装レビューの双方で確認し、
  [detached-rework-plan.md](detached-rework-plan.md) §11 に記録する。

## 8. テスト (状態遷移・handler レベル)

新しいテストは `src/ui_fullscreen/boundary_backward_1069_tests.rs` (仮) にまとめ、§1.1023 の `boundary_advance_1023_tests.rs` の helper を使い回す。

1. 設定: 4 択の読み口 (bool の 8 通り)、`moves_folder_at` / `moves_folder`、画面の書き込み、旧版相当 (backward の欠落) の読み込み、書き出し・読み込みの往復。
   部分取り込みは欠落した値を保つ (既存の規則)。以前の backward = true が後から advance だけの取り込みで両方向になる場合を、既存の部分更新の規則として固定する。
   旧版が全設定を保存し直すと未知の backward が消える (`src/settings_db.rs` 2450) のは許容し、テストしない。MCP は同じ項目表を使う (`src/app/agent_settings.rs` 204) ことを確かめる。
2. router: `AdvanceBothWays` で先頭の「前」→ Ctrl+↑ の入口へ Last で入る。`AdvanceFolder` の先頭の「前」は今と同じ「先頭です」。末尾の「次」は 3・4 番目とも今と同じ。
3. 入力の経路ごと (handler level): ホイール・キー・左右クリック・HUD・native の plain ↑ / ホイール・音楽の前ボタン・コレクション直下・連結読みの項目移動が、
   先頭で router (`at_end = false`) に届く。Home・固定量ジャンプ・見開きのずらし・連結のスクロールは届かない。
4. 着地: 画像フォルダの単ページ / 見開き / 分割、ZIP、RAR (変換・直読み)、PDF で、前の本の最後の表示単位に着く (End と同じ index)。
   未列挙の本は列挙後に末尾。巻だけの ZIP は最後の巻。ZIP の中の前の巻・ZIP の最初の巻から ZIP の外の前の本。
   「移動: 続きから」が ON でも末尾 (保存位置を使わない)。
5. 前の本が無い: Ctrl+↑ と同じ終端 (`NoImageFolder`)、lock・steps・要求が残らない。
6. 受付: 移動中の追加の「前」は捨てる。Last は Fullscreen の累積・lock 中の再投入に合流しない。終わった後の次の入力は新しい本のページを送る。
7. 移らない場所: コレクション直下・コレクション由来・スマートフォルダ・★固定・お気に入り検索・アイテム検索の掘り下げで、要求を作らず案内だけ。
   タグビューは一覧順で末尾へ。Ctrl+F 中などは Ctrl+↑ と同じ no-op。
8. 非表示ページ: 6a (起点の再訪、Wrap 受付後の設定変更で再現できる。`manual_nav_wrap_book.rs` 1289) と 6b の Previous で router へ渡る。
   `AdvanceFolder` の 6b Previous と、全 4 択の `FirstInBook` は今のまま。ZIP 内の全非表示の巻で `ContinueDfs` を作らない。
   ZIP 内の scope を作れない巻 (`01:巻`) で前の巻の末尾に着く。
9. 複数窓: 独立 detached の静止画窓で物理順の前の本の末尾、兄弟 context の状態が変わらない。F12 の窓はメインと同じ。
10. 既存: §1.1023・§1.1040・Ctrl+↑↓ の着地 (先頭 / 続きから) の既存テストが期待値を変えずに通る。
11. 割り込み: 通常の Ctrl+↑↓ と Last の相互の割り込み、取消・close の後に遅れて届く完了、設定変更を挟む hydration。
    初回の open と履歴の記録がそれぞれ 1 回であること。
12. 着地の検査は最後の index だけでなく、分割の slice と、仮の先頭 open が起きないこと (`list_order_virtual_tests.rs` 406 の形) も見る。
13. native 動画: タイル表示中の先頭からの後ろ向きで、前のフォルダの末尾の動画に通常の Ctrl+↑ と同じタイルの扱いで着く。
    混在フォルダの両方向 (先頭が静止画・末尾が動画 / その逆) と、連結読みで末尾が静止画になる場合。案内の題が native toast に出る。

実装担当は、本番の変更を戻すと新しいテストが落ちることを、少なくとも 2・4・6・7 の代表で確かめる。

## 9. 並行の作業 (§1.1080 / §1.1127 のまとめ) との関係

- 本設計は Ctrl+↑ の入口に位置を足すだけで、探す順・対象範囲を変えない。まとめで Ctrl+↑↓ が一覧の表示順になると、
  router の後ろ向きも同じ新しい操作を呼べば一覧の表示順の前の本の末尾へ戻る。まとめの段 6 (本の境界の送り) で、
  後ろ向きの router が新しい Ctrl+↑ に Last を渡す形を保つ (一覧順の末尾は §1.1040 で対応済み)。
- まとめは コレクション・スマートフォルダの末尾から開く操作を広げる計画 (C13 / P2-6)。広がった後は §5.3 の「移らず案内」を外せる。

## 10. 文書

- マニュアル: `htdocs/mimageviewer/manual/fullscreen.html` (前後移動の節・設定表)、`settings.html` (設定の説明と「移動」の設定の範囲)、
  変更履歴は統括の指示まで足さない。製品ページは機能一覧に該当の記述があれば合わせる。
- 設計: 本書、[boundary-advance-1023-plan.md](boundary-advance-1023-plan.md) §7 に本書への参照、
  `docs/spec.md` の該当箇所、[detached-rework-plan.md](detached-rework-plan.md) §11。
- バックログ §1.1069 の状態。

## 11. レビュー記録

### 設計レビュー第 1 回 (9ff3d0df9、GPT-6.3 Astra / high、read-only) — REVISE

全文は共有メモ `prevbook-1069-design-review-r1.md`。detached の主張 (症状パッチではなく受理済み要求の共用) には合意。

- P1-1 ZIP 内で scope を作れない巻への Last が先頭に着く → §5.6 で位置つきの共通着地へ。
- P1-2 6b の共通 arm に `FirstInBook` も入る → §5.4 で purpose を Next / Previous に限定。
- P2-3 通常の Ctrl+↑↓ の設定を読む時点を入力時へ動かすと待機中の設定変更で結果が変わる → §5.5 を二値の着地の指定に変更。
- P2-4 ZIP 内の Last に単発の受付分類が付かない → §5.6 に追加。
- P2-5 native 動画のタイル表示の復帰を Last が通らない → §5.7 に追加。
- P2-6 案内は native に題だけ届く、キーの固定表記 → §3.2・§5.3 を実効割り当てに。
- P3 設定の部分取り込み・旧版の保存、match の 3 分類 → §8 の 1・§5.5。
- 一覧由来の判定の述語は `collection_outer_fullscreen_navigation_available(fs_idx) || top_level_grid_view.smart_folder().is_some()`
  (`collection_navigation.rs` 2715, 2893)。兄弟用の `smart_folder_book_navigation_available()` は Root を除くので使わない (§5.2 に反映)。

### 設計レビュー第 2 回 (0ef988018、同じ会話) — ACCEPT_WITH_CHANGES

全文は共有メモ `prevbook-1069-design-review-r2.md`。P1 は解消。detached の主張への合意は変わらない。

- P2-1 §2・§5.2 に旧版の位置型が残っていた → `FolderNavLanding` に統一。Configured の呼び分けは今のまま (§5.5)。タグビューは着地の指定で handler を選ぶ。
- P2-2 動画タイルの判定は最終の着地の index で → §5.7・§8 の 13。
- P3 ZIP を抜ける条件の書き方、案内の補足を操作名の表示に → §5.6・§5.3。
- scope を作れない巻は既存の `IndexOnlyAfterPrepare::OpenArchiveBook` に位置つき要求を渡せ、新しい待機状態は不要との読み (`sidecar_restore.rs` 1273, 2247)。
- 設計担当の判断: 第 2 回の指摘は書き方と検証条件の明確化だけなので、第 3 回の設計レビューは行わず実装へ進み、実装レビューで確かめる。
