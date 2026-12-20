# 先頭でさらに前へ送ると前の本の末尾へ戻る設定 (§1.1069) 設計

作成: 2026-12-20 (設計 = ClaudeCode Opus 5.5)。状態: **設計確定 第 3 版 (独立レビュー 2 回、第 2 回 ACCEPT_WITH_CHANGES の指摘を反映。§11)**。実装差分作成済み、自動検証・独立実装レビュー待ち (§12)。
バックログ: [next-release-backlog.md §1.1069](next-release-backlog.md)。5ch 新スレ >>135。
実装差分と追加テストは §12。コンパイル・自動検証・独立実装レビューは未実施。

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

- **Lastの着地は、出荷済み§1.1040の兄弟末尾と同じく動画タイルを復帰しない。** 兄弟末尾・一覧順末尾・新しい先頭戻り・ZIP内で共通。
  設計R1 P2-5で「通常Ctrl+↑と同じに」と復帰を追加したが、R3 P1で通常フォルダのhydration後と既存兄弟末尾への回帰が判明したため、この方針を取り下げる (修正5)。
- `reopen_fullscreen_after_folder_nav_load_for_mode` の `position.is_last() || ZipImage/PdfPage` の共通着地は、
  `complete_deferred_book_composition_open` だけで完了し、同期/待ち・最終itemの種類にかかわらずタイルの後段を呼ばない。
  `DeferredFsReopen` にも復帰意図を載せず、`open_selected_deferred_book_page` もタイルに触れない。
- `PhysicalHistoryDfsContinuation.restore_video_tile` は通常の移動に必要な既存fieldとして残す。
  hydration後にtrueで再入場しても、Lastは必ず上の共通着地へ入りreturnするため、その下の通常同期用の復帰処理へ到達しない。
- 既知の制限: Lastで動画に着いてもタイル表示は続かない (出荷済み§1.1040と同じ)。
  既存問題: 通常Ctrlの同期着地で兄弟窓のタイルを解除する場合がある。今回は所有者の述語もcloseの判定も変更しない。

| 移動先 | 着地 |
| --- | --- |
| 画像フォルダ | 最後の表示単位 (End と同じ)。見開きは最後の見開き、分割は末尾画像の前半 (既存の End の仕様) |
| 連結読みが効く本 | 連結の対象集合の末尾 |
| ZIP / RAR / 7z (変換・直読み) / PDF / EPUB 変換済み | 列挙・変換・hydration・本の構成の許可を待ってから末尾 (`DeferredFsReopen.position`・`ArchiveConvertDeferredFullscreen.reopen.position`) |
| まだ列挙していない本 | `fs_nav_after_pdf_enumerate` に Last を保持し、列挙後に末尾 |
| 巻だけの ZIP | 直下画像を持つ最後の巻の末尾 |
| 末尾が動画 | 動画を普通に開く (末尾へシークしない)。Lastではタイルの復帰をせず、タイル表示が続かない既知の制限がある (§1.1040と同じ) |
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
13. native 動画: タイル表示中の先頭からの後ろ向きで前のフォルダの末尾の動画に着いても、タイル表示は復帰しない (出荷済みの §1.1040 の兄弟末尾と同じ。§5.7、修正 5 で方針を変更)。別窓のタイル状態にも触れない。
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

### 実装レビュー (GPT-6.3 Astra / high、read-only、第 3 の意見は agy)

- 第 1 回 (07a50bcfb): Astra・agy とも ACCEPT_WITH_CHANGES、P1 なし。スナップショット未更新、hydration・ZIP のテストの弱さ、Last で一覧由来の start を呼ぶ件、待ちの着地でタイル復帰が抜ける件 (agy P2)、説明と案内の表記。→ 修正 2。
- 第 2 回 (54d963fca): REVISE。修正 2 で要求に載せたタイル復帰が、別窓の動画タイルを解除する (P1)、open の成立前に復帰する (P2)。→ 修正 3 (持ち主の述語の作り直し) は close の既存判定を変えるため不採用、修正 4 で取り消し。
- 第 3 回 (aa1705e4f): REVISE。hydration を経た通常フォルダの Last が別窓のタイルを解除し、出荷済みの §1.1040 兄弟末尾の挙動も変わる (P1)。別窓テストが独立窓の入口を通っていない (P2)。→ 修正 5 で Last のタイル復帰を全撤回 (§5.7)。
- 第 4 回 (a1578cf25): ACCEPT_WITH_CHANGES、P1・P2 なし。§8 の 13 と §12.1 の旧期待 (P3) を設計担当が修正。detached の「構造的な追加」の主張に合意。
- 既存問題として切り分けたもの (統括へ起票の候補として報告): 通常の Ctrl+↑↓ の同期着地で、独立した静止画の窓が別窓の動画タイルを解除する件。巻だけの ZIP へ外から FirstPage/Last で入るとき IndexOnly の解決前に開く余地 (§1.1040 から)。

## 12. 実装の記録

### 修正5: Lastのタイル復帰を全撤回 (基点aa1705e4f)

設計担当の方針変更により、R1 P2-5の「通常Ctrlと同じタイル復帰」を取り下げ、出荷済み§1.1040のLastと同じにする。修正4までの記録は経緯であり、現行方針は本節と§5.7。

- `app.rs` のLast/本共通着地分岐から修正4のOpened/Some/非本判定と復帰を削除。既存の `complete_deferred_book_composition_open` へ戻した。復帰helperの本番呼び出しはその下の通常同期着地1か所だけ。
- hydrationの `PhysicalHistoryDfsContinuation.restore_video_tile` は維持。trueを渡してもLastの共通着地はreturnし、通常同期の後段へ到達しないことをコードで確認。通常画像フォルダ・独立静止画窓で、兄弟末尾と新先頭戻りの両入口から実hydration待ち後と準備済み即時着地を検査する。
- 既存混在テストは実close後の三値を保存し、最終Video/静止画・Paged/連結の4条件でLast後も不変にする。修正4の構成/許可待ち・未成立None・本の即時着地の不変テストは保持。
- 別窓ZIPテストは `detached_viewer_independent_active=true` を追加し、`detached_physical_folder_nav_available()` をassertする。独立窓分岐の要求mode/holdoverも検査する。
- 所有者の述語、close、viewport、mount/swapは変更しない。Lastで動画タイルが続かない制限と、通常の同期移動による兄弟タイル解除の既存問題は残す。

テストの全名・検査内容は直下 `prevbook-1069-impl-report-fix5.md` に記録する。cargo・コミット・PNG更新・製品起動・実機検証は未実施。修正4の静止画/動画タイル復帰期待は今回の既知の制限へ変更した。

追加テスト: `section1069_independent_folder_last_keeps_parked_tile_through_hydration_and_immediate`。
変更テスト: `section1069_last_mixed_video_tile_policy_uses_final_endpoint_including_continuous`、`section1069_sibling_zip_last_after_wait_preserves_parked_live_tile`。
後者と通常フォルダ新規テストは独立静止画の入口述語true、独立sessionの通常fallback拒否述語true、要求直後のFolderNavigation (通常fallbackならNavigationSequence) を検査する。
通常フォルダは兄弟末尾/先頭戻りそれぞれの実入口→worker→実hydrationを通し、同じ準備済み移動先へ同mode/restore=trueで即時Last再入場も検査する。mainと動画Aの状態保持も比較する。


### 修正4: 通常の移動と同じ即時着地だけのタイル処理

基点53944c502、開始時の変更は採用済みP3の `boundary_backward_1069.rs` だけ。その変更を保持した。
修正3は不採用で、本番・テスト・文書に再導入しない。修正2 B5の要求payloadへの復帰指定も撤回する。

- `DeferredFsReopen.restore_video_tile`、全producerの同field、factory引数、deferred共通open後の復帰処理を削除。`open_deferred_fullscreen_after_enumerate_inner` の変換引継ぎはfalseに戻した。
- 即時LastはOpened/Some(idx)/非ZipImage・非PdfPageの場合だけ既存の同期後段へ。後段に渡すidxは最後に採用された値。最終Videoだけが復帰し、最終Imageでは従来同期の解除となる。先頭候補による判断や後からの予約は無い。
- 既存の構成/許可待ちタイル3テストをFirst (ConfiguredのFromStart相当)/Lastの並列比較へ変更。待ちの前後でtile active/reopen/deadlineを維持し、未成立Noneでも復帰しない検査にする。即時の混在4条件の既存期待は維持する。
- ParkedLive動画Aと静止画Bの実cold ZIP Lastの回帰を追加。待ちを経たBの末尾着地後にAの3状態が不変であることを検査する。
- close、タイル所有述語、共通openの分岐、viewport生成/配送/寿命、mount/swapは変更しない。
- 即時の別窓タイルに触れる問題は通常Ctrlの同期着地にもある既存問題として残す。`activate-click-1149-plan.md` にも関連記録がある。今回の機能でその範囲を待ちへ拡張しない。外から巻だけのZIPへLastで入るFirstPage/IndexOnlyの問題も変更しない。

旧節の修正2 B5は経緯の記録であり、この修正4を現行方針とする。cargo・コミット・PNG更新・製品起動は未実施。
追加/変更テスト名と確認内容は直下 `prevbook-1069-impl-report-fix4.md` に記載する。

追加:
- `section1069_last_immediate_attempt_with_pending_projection_keeps_tile_unchanged` (未成立None、待ち完了後の本、準備済み本の即時着地)
- `section1069_sibling_zip_last_after_wait_preserves_parked_live_tile` (cold ZIPの待ちだけ、別窓Aの3状態保持)

変更 (既存名維持、名前中のrestores/clearsは過去の検査名):
- `section1069_last_tile_projection_wait_restores_only_final_video_or_still`
- `section1069_last_tile_permission_wait_clears_tile_for_final_still`
- `section1069_last_tile_projection_close_drops_restore_intent`

既存 `section1069_last_mixed_video_tile_policy_uses_final_endpoint_including_continuous` の4条件の期待は変更していない。修正3から採用されたP3のbind/再captureのテストも保持した。


2026-12-20、`claude/prev-book-1069-1c817f`、基点 `4ba176f64`。
利用者の指示により cargo の build/check/test/fmt/clippy、コミット、確認用バイナリの作成は行っていない。
自動検証・mutation・独立実装レビュー・実機確認は設計担当へ引き継ぐ。PNG は更新せず、両方向選択の snapshot テストを1件追加した。

### 差戻し3件への対応 (基点963510360)

設計担当がコンパイルの戻り値タプル参照・未使用importを修正し、fmt後に29件を実行。26件成功・3件失敗との報告を受けた。以下はコード調査とテスト/分類設定の修正で、本番コードは変更していない。実装担当によるcargo・再実行・コミットは無し。

1. native previous: Single の `spread_page_nav(-1)` は Delta を返す。native handler はmedia resolverを起動し、その no-target 完了で `finish_manual_page_navigation_at_edge` へ進む。元テストはhandler直後にDFS要求を期待しており、非同期完了前だった。`native_video.rs` の同名テストで実resolverをpollし、同フレーム完了も許したうえでLast要求と追加入力の捨てを検査する。本番経路は設計どおりとのソース判断。
2. close後の完了: Last は `finish_fullscreen_navigation_for_true_close` → `cancel_inflight_order_dependent_folder_nav` と `close_fullscreen` の共通取消対象に含まれる。しかし元テストは先にpollし、unique owner/受信口を `FolderNavResult` としてAppからローカルへ取り出していた。closeはApp内の受信口を取消すため、このローカルownerのtokenを取消さない。`folder_nav_request_is_current` の条件もConfigured/Last共通であり、通常Ctrl+↑でも同じ手順では移動先を採用する。製品callerはpollからapplyへ同じ同期処理内で進む。`boundary_backward_1069.rs` の元名のテストをConfigured/Last × 受信口保持/結果取り出し済みの比較へ変更した。保持中はtoken取消・一覧維持・再表示無し、取り出し済みの人工的な割り込みでは両方とも採用し、Configuredは先頭、Lastは末尾に一度だけ開くことを検査する。これはコードから導いた期待で、変更後テストの実行は設計担当待ち。
3. 新snapshot: `.config/nextest.toml` にある同設定snapshot 3件のgpu分類regexへ新規1件を追加。`docs/gpu-test-groups.md` に理由を記録。テスト名とPNGは変更しない。nextest所属の実確認・PNG作成は設計担当待ち。

### 関連1295件・独立レビュー後の対応 (2026-12-20)

設計担当から HEAD 07a50bcfb の1295件中1289件成功・6件失敗、独立実装レビュー/第3の意見とも ACCEPT_WITH_CHANGES・P1なしとの報告を受けた。今回開始時の実HEADは、その後のPNG追加を含む6f0d42d19だった。既存変更は保持。以下の差分でcargo・コミット・PNG更新は行っていない。

| 件 | 原因・変更場所・区分 |
| --- | --- |
| A1 | backwardは既にexport macro経由のclassification/stage1行に登録されていたが、件数期待が旧値だった。明示anchorは既存2項目も未登録。`settings_transfer.rs` で3項目を同じ `prefs_export @prefs(..., "spread/manual-nav-wrap", ...)` にそろえ、`stage1.rs` で実classification/export/anchor/validateの検査を追加。表とテストの修正 |
| A2 | `rar_boundary_settle` はindex/許可だけでなく表示完了lockもpollするため、texture完了の速さで正常終了済みのholdover=Noneを読んでいた。`boundary_backward_1069.rs` にindex/許可を明示pumpし表示lockはpollしないhelperを置き、移譲直後のSingle分類を検査。分類落ちの本番修正は無し |
| B3 | 旧テストは通常フォルダと完了action直呼びで、保存位置と実hydrationを区別できなかった。同名テストを実ZIP要求・列挙・hydrationへ変更。保存位置page1、受付から完了までの設定反転両方向についてConfigured=0/1、Last=2を検査。テスト修正 |
| B4 | 旧2巻fixtureでは選定巻と先頭巻が同じだった。3巻fixtureで03巻から02巻/02:巻の末尾へ戻る。新規の02巻全非表示では01巻へ継続しないことを各pump時点のread-only helperでも検査。テスト追加/修正 |
| B5 (修正4で撤回) | 以下は修正2時点の記録。同期Opened後だけのタイル復帰ではWaitingComposition時に指定が失われた。`DeferredFsReopen.restore_video_tile` を追加し、Lastの読み込み要求へ保持。`open_selected_deferred_book_page` の最終indexで既存helperを呼ぶため、同期/投影/許可の確定後に同じ後段を通る。列挙・index・変換へ同payloadを運び、他の既存producerはfalse。Appへの状態追加無し。本番修正と回帰追加 |
| B6 | 拒否述語が偽ならLastでも一覧startを呼べた。`ui_fullscreen.rs` の3呼び出しを `!last` に限定。本番修正 |
| B7 | 旧タイル期待は実際の着地種類から作っていた。4条件の期待index/種類を入力側で固定。テスト修正 |
| B8 | 4択目の説明に連結読みの補足が無かった。`Keymap::folder_advance_both_ways_hint` に追加し、既存の画面helper経由で表示。hintテストも更新。本番UI修正 |
| B9 | 中央案内だけ生のchord表示だった。`ui_key_parts` を共有し、再割当/未割当のheadless描画検査を追加。本番UI修正 |

B5の新payloadに伴い既存の `DeferredFsReopen` literalへfalseを明記した。これは既存producerの振る舞いを保つ機械的変更。投影待ちテストの動画側は、generic deferred ownerの契約を検査するため実保留channelの完了replyを混在行へ差し替えるheadless fixtureであり、ZIP内の動画を再生したという主張ではない。許可待ち側は実ZIP/Hidden fixtureで最終静止画へのタイル解除を検査する。取消は同payloadの破棄を検査する。

追加テスト:

- `settings_transfer::stage1::tests::section1069_manual_edge_settings_share_export_classification_and_preferences_anchor`
- `ui_fullscreen::boundary_backward_1069_tests::section1069_previous_last_noop_paints_effective_key_parts_or_no_body`
- `app::tests::boundary_backward_1069::archives::section1069_previous_middle_volume_all_hidden_never_continues_to_first`
- `app::book_composition_permission::tests::section1069_last_tile_projection_wait_restores_only_final_video_or_still`
- `app::book_composition_permission::tests::section1069_last_tile_permission_wait_clears_tile_for_final_still`
- `app::book_composition_permission::tests::section1069_last_tile_projection_close_drops_restore_intent`

書き換えたテスト (既存名を維持):

- `all_settings_fields_are_classified`
- `stage1_has_every_export_key_and_unique_keys_and_real_anchors`
- `section1069_zip_previous_volume_scope_rejected_and_first_volume_exit`
- `section1069_hydration_completion_keeps_last_and_reads_configured_setting_at_completion`
- `section1069_last_mixed_video_tile_policy_uses_final_endpoint_including_continuous`
- `section1069_backward_hint_uses_effective_or_unassigned_shortcut`

検証は設計担当へ引き継ぐ。新規/既存のsection1069、設定分類/stage1網羅、既存book_1040/1053とdeferred/変換/取消の関連テストを対象にする。既存3枚と新規1枚のPNG更新は設計担当が行う。
範囲外の指摘: 外から巻だけのZIPにLastで入るFirstPage経路がIndexOnlyを待たず、見開きずれ復元前に末尾を開く可能性 (既存§1.1040由来) は今回変更していない。

### 12.1 変更ファイルと要点

- `src/settings.rs`、`settings_transfer.rs`: 既定 false の backward、4択の読み口、方向別/入口用の述語、転送の共通項目表。MCP は `app/agent_settings.rs` の `stage1_validate` を共有することを確認し、個別対応表は追加していない。
- `src/keymap.rs`、`keymap/shortcut_literal_tests.rs`、`ui_dialogs/preferences/pages.rs`、`search_index.rs`: 実効キーの説明、4ラジオの3 bool書き込み、検索語と設定/転送/画面テスト。
- `src/ui_fullscreen.rs`: 唯一の router から後ろ向きだけ Last を渡す。Ctrl入口の通常要求は Configured のまま。未対応の由来では要求を作らず専用の no-op 題/実効キー補足を表示する。
- `src/app.rs`: `Fullscreen { landing }`、Last の単発受付、ZIP内DFSの位置と受付分類、scope不成立時の既存 index owner への位置つき要求。最終着地後の既存動画タイル処理を通常/Lastで共用 (この共用は修正 5 で撤回。Last はタイルを復帰しない。§5.7)。
- `src/app/book_composition_permission.rs`: 6b を Next/Previous に限定し、方向別に router へ。FirstInBook は除外したまま。
- `src/app/native_video.rs`、`src/ui_music_panels.rs`: 入口の捨てを moves_folder へ拡張し、handler テスト追加。
- `src/app/archive_modal.rs`、`page_overview.rs`、`snapshot_ops.rs`: 共通 match / 通常要求の型変更。設定を読む時点は移動しない。
- `src/ui_fullscreen/boundary_backward_1069_tests.rs`、`src/app/tests/boundary_backward_1069.rs`、`manual_nav_wrap_book.rs`: router、受付、着地、非表示、独立窓の回帰。既存 fixture を再利用し、必要な helper の可視性だけを広げた。
- `src/app/list_order_virtual_tests.rs`、`tests/manual_nav_wrap.rs`、`src/ui_fullscreen/boundary_advance_1023_tests.rs`、`book_navigation_1040_tests.rs`: fixture/helper を再利用可能にした。既存テストの期待値は維持。
- 既存の Fullscreen 構築を Configured に機械的変更したテストファイル: `src/app.rs` 内、`app/tests.rs`、`archive_modal_1078_tests.rs`、`depth_setup_entry_tests.rs`、`list_order_worker_tests.rs`、`multiwindow_scenario_tests.rs`、`page_edit_admission_tests.rs`、`page_edit_item_change/tests.rs`、`sidecar_restore.rs`、`tests/ctrl_down_close_1678.rs`、`tests/direct_navigation_worker_scan.rs`、`tests/snapshot_zip_fullscreen_repro.rs` (上記の native/manual_nav_wrap も含む)。テスト名/期待値は変えていない。
- 文書: `htdocs/mimageviewer/manual/fullscreen.html`、`settings.html`、`docs/spec.md`、`keymap-spec.md`、`boundary-advance-1023-plan.md` §7、本書、`detached-rework-plan.md` §11、`next-release-backlog.md`。changelog は変更していない。製品ページにはこの選択肢の列挙がないため変更していない。

### 12.2 match の3分類

`rg 'FolderNavMode::(Sibling)?Fullscreen' src` で全利用者を列挙した。以下は関数単位の分類 (テストの構築は下段)。

| 分類 | 利用者と扱い |
| --- | --- |
| (a) 兄弟だけ | `sibling_only`、`perf_tag` の兄弟名、`apply_folder_nav_result` の NoSiblingFolder と独立物理窓の兄弟判定、兄弟 handler の producer。兄弟限定の意味を維持。`inflight_fullscreen_folder_nav_mode(sibling=true)` は従来通り非Lastの兄弟だけ |
| (b) 全画面共通 | `perf_tag` の fullscreen名、`folder_nav_mode_same_kind` の通常同種、`spawn_folder_nav` の表示待ち、`apply_folder_nav_result` の通常DFS終端/skip-limit/履歴採用/全画面再開、`close_fullscreen` の取消、`archive_modal`。Fullscreen の共通 pattern は `{ .. }` で両方を含む。`locked_fullscreen_folder_nav_request`、`page_overview`、snapshot の通常継続は Configured を生成。既存テストの unit variant 構築はすべて Configured に置換 |
| (c) Lastの着地 | `book_position` が Fullscreen Last も返し、`single_book_admission`、同種判定の非合流、結果/変換/hydration後の位置を共有。`inflight_fullscreen_folder_nav_mode(false)` は Configured だけを返す。`reopen_fullscreen_after_folder_nav_load_at` は Last を Fullscreen Last として保持。変換復帰 (`snapshot_ops::resume_archive_convert_viewer_after_load`) は位置だけでも同じ終端を使え、兄弟由来の推測を不要にした |

### 12.3 設計との照合と検証の限界

- §5.2 の述語は `start_list_origin_fullscreen_navigation_with_admission(sibling=false)` の分岐と一致。通常の累積/進行中受理を先に処理した後、Last の3つの一覧由来分岐では同じ副作用のない述語で拒否する。
- §5.5 の行番号は基点でずれるが、結果/hydration/変換の既存読み口は既に `mode.book_position()` を優先する形になっていたため、その共通読み口を拡張した。通常要求の設定参照は既存のまま。
- §5.5 で挙がる `ui_fullscreen.rs` の49100/49136は基点では Last 判定ではなく通常要求の producer。兄弟はそのまま、通常DFSは Configured を生成する (分類b)。
- §5.6 の scope 不成立巻は `IndexOnlyAfterPrepare::OpenArchiveBook` へ `First(Activation) + Last` を渡せる。§5.7 は同期解決の `Opened` 後の最終 index で既存後段を呼べる。どちらも新しい待機状態は不要だった。
- handler テストは UI側、App内部の着地/非表示テストは既存の private fixture と所有境界を使える App側に集約した。設定テストは既存項目の近くへ置いた。
- §8 の2/4/6/7は要求の Last、最後のopen、pending/steps、専用no-opを検査するので、本番差分を戻すと失敗する構成。実際の mutation 実行は未実施。
- nativeテストは headless のhandler/着地/タイル状態を検査する。実HWNDのキー配送、native toast、F12配送そのものは実機検証待ち。既存の§1.1023/§1.1040の入力除外・取消・hydrationテストも併せて流す。

### 12.4 追加テストの全名

以下はテスト関数名の全名 (モジュールはファイル単位で記載)。すべて `section1069_` を含む。

`src/settings.rs`:

- `settings::tests::section1069_manual_nav_end_action_all_boolean_combinations`
- `settings::tests::section1069_manual_nav_backward_defaults_off_for_legacy_settings`

`src/settings_transfer.rs`:

- `settings_transfer::tests::section1069_backward_transfer_roundtrip_missing_invalid_and_stage1`
- `settings_transfer::tests::section1069_partial_import_preserves_backward_and_enables_both_ways`

`src/keymap/shortcut_literal_tests.rs`:

- `keymap::shortcut_literal_tests::section1069_backward_hint_uses_effective_or_unassigned_shortcut`

`src/ui_dialogs/preferences/pages.rs`:

- `ui_dialogs::preferences::pages::fullscreen_manual_nav_wrap_setting_tests::section1069_manual_nav_wrap_setting_snapshot_dark_both_ways`

`src/ui_dialogs/preferences/search_index.rs`:

- `ui_dialogs::preferences::search_index::tests::section1069_manual_nav_backward_setting_is_searchable`

`src/ui_fullscreen/boundary_backward_1069_tests.rs`:

- `ui_fullscreen::boundary_backward_1069_tests::section1069_router_previous_carries_last_and_next_keeps_configured`
- `ui_fullscreen::boundary_backward_1069_tests::section1069_wheel_and_click_previous_reach_router`
- `ui_fullscreen::boundary_backward_1069_tests::section1069_last_drops_pending_sequence_and_display_lock_without_accumulating`
- `ui_fullscreen::boundary_backward_1069_tests::section1069_unsupported_origins_show_noop_without_requests`
- `ui_fullscreen::boundary_backward_1069_tests::section1069_page_key_and_continuous_item_step_route_previous`
- `ui_fullscreen::boundary_backward_1069_tests::section1069_tag_previous_passes_last_to_list_order`
- `ui_fullscreen::boundary_backward_1069_tests::section1069_home_and_end_still_use_boundary_hints`

`src/app/tests/boundary_backward_1069.rs`:

- `app::tests::boundary_backward_1069::section1069_physical_previous_folder_zip_pdf_cached_archive_land_once_at_end`
- `app::tests::boundary_backward_1069::section1069_last_mode_never_coalesces_or_reenters_locked_ctrl_request`
- `app::tests::boundary_backward_1069::section1069_hydration_completion_keeps_last_and_reads_configured_setting_at_completion`
- `app::tests::boundary_backward_1069::section1069_no_previous_book_retains_viewer_and_releases_lock_steps_and_request`
- `app::tests::boundary_backward_1069::section1069_close_retires_completed_previous_last_before_late_adoption`
- `app::tests::boundary_backward_1069::section1069_last_landing_spread_and_split_use_end_without_provisional_open`
- `app::tests::boundary_backward_1069::section1069_last_mixed_video_tile_policy_uses_final_endpoint_including_continuous`
- `app::tests::boundary_backward_1069::archives::section1069_previous_direct_and_converted_rar_and_zip_ignore_saved_first_page`
- `app::tests::boundary_backward_1069::archives::section1069_zip_previous_volume_scope_rejected_and_first_volume_exit`
- `app::tests::boundary_backward_1069::section1069_detached_previous_last_keeps_main_context_unchanged`

`src/app/tests/manual_nav_wrap_book.rs`:

- `app::tests::manual_nav_wrap_book::section1069_hidden_previous_exhaustion_routes_only_both_ways`
- `app::tests::manual_nav_wrap_book::section1069_hidden_previous_origin_uses_router_after_setting_change`
- `app::tests::manual_nav_wrap_book::section1069_hidden_first_in_book_never_routes_for_all_settings`

`src/app/native_video.rs`:

- `app::native_video::manual_nav_wrap_native_media_tests::section1069_native_previous_file_and_wheel_route_last_once`

`src/ui_music_panels.rs`:

- `ui_music_panels::tests::section1069_music_previous_during_folder_move_is_dropped`

既存の内容を拡張したテスト:

- `boundary_advance_1023_setting_radios_preserve_other_policies_and_show_priority`: backward の書き戻しと両方向ラジオを追加。
- snapshot helper の4択化により既存 `fullscreen_manual_nav_wrap_setting_snapshot_light_off`、`fullscreen_manual_nav_wrap_setting_snapshot_dark_on`、`boundary_advance_1023_setting_snapshot_dark_advance` も4択を描画する。期待PNGの更新は設計担当が行う。
- その他の既存テストの変更は Configured の構築/同じ意味のpatternとhelper公開範囲のみ。既存の名前・期待値は維持。

### 12.5 設計担当への検証引き継ぎ

新規: nextest `-E 'test(/section1069_/)'`。
既存関連の候補: `-E 'test(/boundary_advance_1023_|manual_nav_wrap|manual_nav_split|book_1040_|book_1053_|list_order_|fullscreen_manual_nav_|shortcut_literal_tests|settings_transfer::tests/)'`。
新規snapshot1枚の作成と既存snapshot更新、UI glyph検査、コンパイル/fmt/関連テスト、§8 2/4/6/7のmutationを実施する。

hydrationの専用回帰は実completion分岐に保持済みactionを渡し、その間の設定変更で Last と Configured の違いを検査する。実非同期hydration全体の設定変更は既存経路も含めて確認する。
追加していない専用入力テスト: 実nativeキー配送、音楽の初回prevからresolver完了まで、collection actor完了、fixed/nudge/連結スクロール除外、F12配送。これらは既存の関連回帰と承認済み実機セッションで補完する。範囲外の不具合の修正は行っていない。

### 12.6 型変更・helper共用を含む既存テスト名の一覧

`src/app.rs`:

- `depth_slideshow_next_folder_result_notifies_once_and_keeps_two_dimensional_playback`

`src/app/archive_modal_1078_tests.rs`:

- `section1078_hidden_scan_repeated_dfs_input_accumulates_without_replacing_archive`

`src/app/depth_setup_entry_tests.rs`:

- `depth_setup_running_operations_remain_modeless_during_accepted_independent_transition`

`src/app/list_order_worker_tests.rs`:

- `list_order_gate_rejects_both_directions_and_ctrl_through_sequence_and_display_wait`
- `list_order_video_display_wait_rejects_list_order_and_common_admission_without_worker`
- `list_order_terminal_rendition_failure_admits_ctrl_sibling_and_common_targets`

`src/app/native_video.rs`:

- `boundary_advance_1023_video_next_file_reports_boundary_advance_as_accepted`
- `boundary_advance_1023_native_input_during_folder_move_starts_no_media_request`

`src/app/page_edit_admission_tests.rs`:

- `page_edit_admission_all_six_tools_wait_for_lock_and_folder_navigation`

`src/app/page_edit_item_change/tests.rs`:

- `page_edit_920_foreground_exit_does_not_touch_parked_items_cache_generation_or_cancel`

`src/app/page_overview.rs`:

- `overview_counted_navigation_keeps_locked_dfs_accumulation_and_existing_cap`

`src/app/sidecar_restore.rs`:

- `navigation_fullscreen_hydration_wait_requires_live_exact_continuation`

`src/app/tests.rs`:

- `fullscreen_folder_nav_chain_retargets_holdover_generation_before_next_dfs`
- `pending_ctrl_nav_steps_use_source_path_after_converted_zip_landing`
- `snapshot_swap_releases_folder_navigation_remaps_anchors_and_clears_derived_targets`

`src/app/tests/direct_navigation_worker_scan.rs`:

- `direct_navigation_worker_admission_after_real_dfs_poll_retires_sequence`
- `direct_navigation_worker_dfs_admission_cancels_only_replaceable_scan`
- `direct_navigation_worker_admission_retires_dfs_and_taken_result_sequence`

`src/app/tests/manual_nav_wrap.rs`:

- `boundary_advance_1023_section1066_physical_staged_f12_confirmation_uses_root`
- `boundary_advance_1023_dfs_drops_five_page_events_but_ctrl_down_accumulates`
- `boundary_advance_1023_no_next_folder_matches_ctrl_down_hint`

`src/ui_dialogs/preferences/pages.rs`:

- `fullscreen_manual_nav_wrap_setting_snapshot_light_off`
- `fullscreen_manual_nav_wrap_setting_snapshot_dark_on`
- `boundary_advance_1023_setting_snapshot_dark_advance`
- `boundary_advance_1023_setting_radios_preserve_other_policies_and_show_priority`

## 13. 実機確認 (サブ PC2、2026-12-21)

- 観測者: サブ PC2 担当 (RTX 3080 Laptop)。ビルドは master 04dd9a3be の build-dev (core の SHA-256 `D99FD292…BA942`)、隔離した `--data-dir`、合成の試験本 4 冊 (A = 画像フォルダ 3 ページ、B = ZIP 4 ページ、C = PDF 4 ページ、D = ZIP 5 ページ)。写真・録画・ログはサブ PC2 の `C:\miv-test-v5\v650\r1069\results\` にあり、メイン PC へは写していない。
- 結果はすべて期待どおり。ERROR・panic は無し。
  - 設定: 既定は「止まる」。4 つ目を選ぶと、再起動後も選ばれたまま。「止まる」に戻すと D 1/5 で「先頭です」の案内が出て、そのまま動かない。
  - 単ページ: D 1 → C 4/4 (PDF) → B 4/4 (ZIP) → A 3/3 (画像フォルダ)。A 3/3 の次は B 1/4 で、末尾から次の本へ進む今までの動きも変わらない。
  - A 1/3 から前へ送ると、books の外にある、Ctrl+↑ の順で前のフォルダ (49 枚) の最後の画像に着いた。下へ 1 ノッチで A 1/3 に戻れた。
  - 見開き (2 キーは押した本にだけ覚えられる): 見開きの B の後の C 1 から前へ送ると B 3・4 (ZIP)。見開きの C の後の D 1 から前へ送ると C 3・4 (PDF)。
  - 途中の表示: サブ PC2 担当が 30 fps の画面録画で、移り先の 1 ページ目などが一瞬でも見えないかを確かめた。どの移動も、直前のページから 1 コマで切り替わっていた。
- 確かめていないこと:
  - 見開きの本の 1 ページ目から、見開きを覚えていない本へ戻る組み合わせ。2 キーの見開きは本ごとに覚えられるので、依頼文の手順ではこの組み合わせにならなかった。
  - 分割表示、RAR・EPUB、複数ウィンドウ・F12。自動テストだけで確かめている。
