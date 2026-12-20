# 先頭でさらに前へ送ると前の本の末尾へ戻る設定 (§1.1069) 設計

作成: 2026-12-20 (設計 = ClaudeCode Opus 5.5)。状態: **設計案 (実装前の独立レビュー待ち)**。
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
| Last を運ぶ FolderNavMode を **`Fullscreen` に 1 つ足す** (`Fullscreen { position }`) | 採用 | 物理 DFS の結果処理 (`reopen_fullscreen_after_folder_nav_load_for_mode`) は既に位置を受け取る。兄弟移動の `SiblingFullscreen { position }` と同じ形にする |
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
- 4 つ目の説明 (1 行): 「先頭でさらに前へ送ると、Ctrl+↑ と同じ順で前のフォルダや本を開き、最後のページから表示します。」
  3 つ目の説明「先頭で前へ送ったときは止まります。」は残す。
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

`handle_fullscreen_ctrl_nav_context_with_admission` (`src/ui_fullscreen.rs` 49398) に `position: BookOpenPosition` を足す
(仮称 `handle_fullscreen_ctrl_nav_context_at`)。既存の呼び出し (Ctrl+↑↓ のキー・router の前向き・admission 付きの再入) は
今と同じ位置を渡す (§5.5)。新しい値を渡すのは router の後ろ向きだけ。各分岐での Last の扱いは、§1.1040 の兄弟末尾
(`handle_fullscreen_sibling_nav_context_with_position`、同 49636) の表と同じ考え方にする:

| 元の順序 (Ctrl 入口) | Last の扱い |
| --- | --- |
| admission / モーダルの拒否、一覧順移動の準備中 | 今と同じ |
| 一覧由来の累積 (`accumulate_list_origin_fullscreen_navigation`) | Last は累積しない。進行中なら捨てる (兄弟末尾と同じ `position.is_last() && fullscreen_context_navigation_in_progress()`) |
| sequence が進行中 / 表示待ち lock | Last は再投入しない (`locked_fullscreen_folder_nav_request` で Fullscreen へ合流させない)。捨ててログ |
| スライドショー停止・deferred delta の破棄 | 今と同じ |
| detached collection 由来 + ZIP 内 | ZIP 内 DFS に Last を渡す (§5.6)。端なら次の行へ |
| detached collection 由来の一覧由来移動 | **移らず案内** (§5.3) |
| 独立 detached の物理 DFS | `Fullscreen { position: Last }` で物理 DFS (still-only の規則はそのまま) |
| CollectionRoot の一覧由来移動 | 移らず案内 |
| DetachedIndependent | 今と同じ no-op 案内 |
| ★固定 (`is_snapshot_active`) | 移らず案内 (`snapshot_navigate` を呼ばない) |
| アイテム検索: 掘り下げ中 | 移らず案内。掘り下げていない結果一覧は今と同じ no-op |
| お気に入り検索 | nav_stack が空なら今と同じ no-op、空でなければ移らず案内 |
| タグビュー | nav_stack が空なら今と同じ no-op、空でなければ一覧順の handler へ Last を渡す (`handle_fullscreen_list_order_nav_context_with_position`、§1.1040 で対応済み) |
| 検索欄 / サブフォルダ展開 | 今と同じ no-op |
| ZIP 内 DFS | Last を渡す (§5.6)。端なら下へ続く |
| コレクション・スマートフォルダの一覧由来移動 (`start_list_origin_fullscreen_navigation_with_admission`) | 移らず案内。判定は **副作用のない述語**で行い、start 関数を試し呼びしない |
| 物理 DFS (`effective_folder` 起点) | `Fullscreen { position: Last }` |

- 一覧由来移動に入るかどうかの述語は、`start_list_origin_fullscreen_navigation_with_admission(.., sibling = false, ..)`
  (`src/app/collection_navigation.rs` 2715) が true を返す条件と一致させる (コレクションの外側移動が使えるか、スマートフォルダか)。
  一致する読み取り専用の述語を作れない場合は、作らずに設計担当へ返す。

### 5.3 移らない場所の案内

- 新しい `FsNavNoOpReason::PreviousBookLastUnavailable` を足し、`show_fullscreen_nav_noop` で出す (native の窓でも同じ関数が native toast にする)。
  文言案: 「この場所では前の本の末尾へは戻れません」+ 補足「Ctrl+↑ で前へ移れます」。
- 境界案内 (`FsBoundaryHint::Edge`、「先頭です」) は出さない (移動の対象を探した結果の案内なので、Ctrl+↑ の no-op と同じ扱い)。
- 案内の表示の有無は既存の no-op 案内の規則に従う (境界案内の表示設定の影響も既存の no-op と同じ)。

### 5.4 本の構成の非表示ページ (§1.1023 の 6a / 6b)

- 6a (`finish_book_navigation_at_origin`): purpose `Previous` は既に `at_end = false` で router を呼ぶ。router の変更だけで効く。
- 6b (`book_composition_permission.rs` 2529、有限探索が尽きた終端): 今は `AdvanceFolder` かつ purpose `Next` のときだけ router (`at_end = true`)。
  これを **`end_action.moves_folder_at(at_end)` (at_end = purpose が Next)** に改め、purpose `Previous` のときは `AdvanceBothWays` に限り
  router (`at_end = false`) へ渡す。route の条件 (`FullscreenNavigation` / `ContinuousSeek`) と、それ以外の分岐は変えない。

### 5.5 `FolderNavMode::Fullscreen` に位置を持たせる

- `FolderNavMode::Fullscreen` を `Fullscreen { position: BookOpenPosition }` にする (`src/app.rs` 4910)。
  - 通常の Ctrl+↑↓ (キー・router の前向き・admission の再入) は、入力時に `self.settings.book_nav_resume.resumes().into()` を入れる
    (兄弟移動の `handle_fullscreen_sibling_nav_context` と同じ値・同じ時点)。結果の処理は **運んできた位置**で
    `reopen_fullscreen_after_folder_nav_load_for_mode` を呼ぶ。通常の Ctrl+↑↓ の着地 (先頭 / 続きから) は今と同じ値になる。
  - `book_position()` (`src/app.rs` 9017) は `Fullscreen` の位置も返す。これで `single_book_admission` (Last → `ExplicitLast`)、
    `folder_nav_mode_same_kind` (Last は合流しない)、`inflight_fullscreen_folder_nav_mode` (Last を返さない、兄弟と同じ規則を `Fullscreen` にも) が Last を単発として扱う。
  - `reopen_fullscreen_after_folder_nav_load_at` (`src/app.rs` 68542) は今 Last を `SiblingFullscreen { Last }` へ写して continuation の
    mode にしている。呼び出し元が mode を持っている経路は元の mode を渡す。兄弟末尾の既存の動作は変えない。
- `SiblingFullscreen` を名指しで match している箇所 (`src/app.rs` 66275, 66697, 68553, 68989, 69122, 69206, 69227, 69358, 91372、
  `src/app/archive_modal.rs` 366、`src/app/page_overview.rs` 768、`src/ui_fullscreen.rs` 49099, 49135) を全部分類する:
  (a) 兄弟移動だけの意味 (兄弟の「前の兄弟フォルダはありません」、`sibling_only`) → 変えない、
  (b) Last の着地のための分岐 → `book_position().is_some_and(is_last)` に揃え、`Fullscreen { Last }` も同じ扱いにする。
  分類の結果は実装報告に表で残す。
- 前のフォルダが無いときは今の `Fullscreen` の終端 (`NoImageFolder`、「前の画像・動画フォルダが見つかりません」) のまま。

### 5.6 ZIP の中の巻移動

- `zip_nav_dfs_fullscreen_with_admission` (`src/app.rs` 46027) に位置を足す。Last のときは `DeferredFsReopen.position = Last` にし、
  `CurrentArchiveBook` の着地は §1.1040 の LastInBook (巻内の非表示を避けて末尾、巻が全非表示なら「この巻には表示できるページがありません」で終える) を使う。
  Last を `BookDfsContinuation` の Hidden 継続 (ContinueDfs) へ渡さない (§1.1040 §22.5 の不変条件)。
- ZIP の最初の巻で前へ送ると、今の Ctrl+↑ と同じく ZIP を抜けて物理 DFS (`Fullscreen { Last }`) へ続く。前の本が巻だけの ZIP なら
  §1.1040 の `seek_last_images` で直下画像を持つ最後の巻を選ぶ。
- スライドショーの経路 (`sequence_ctx = None`) は位置を持たない今の値のまま。

### 5.7 着地の種類

§1.1040 §22.4 の表をそのまま使う。新しい着地の計算は作らない。

| 移動先 | 着地 |
| --- | --- |
| 画像フォルダ | 最後の表示単位 (End と同じ)。見開きは最後の見開き、分割は末尾画像の前半 (既存の End の仕様) |
| 連結読みが効く本 | 連結の対象集合の末尾 |
| ZIP / RAR / 7z (変換・直読み) / PDF / EPUB 変換済み | 列挙・変換・hydration・本の構成の許可を待ってから末尾 (`DeferredFsReopen.position`・`ArchiveConvertDeferredFullscreen.reopen.position`) |
| まだ列挙していない本 | `fs_nav_after_pdf_enumerate` に Last を保持し、列挙後に末尾 |
| 巻だけの ZIP | 直下画像を持つ最後の巻の末尾 |
| 末尾が動画 | 動画を普通に開く (末尾へシークしない) |
| 表示できるページが無い | 既存の表示不能の終端と案内 |

## 6. 受付 (「1 入力で高々 1 冊」)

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
8. 非表示ページ: 6a (起点の再訪) と 6b の Previous で router へ渡る。`AdvanceFolder` の 6b Previous は今のまま。
9. 複数窓: 独立 detached の静止画窓で物理順の前の本の末尾、兄弟 context の状態が変わらない。F12 の窓はメインと同じ。
10. 既存: §1.1023・§1.1040・Ctrl+↑↓ の着地 (先頭 / 続きから) の既存テストが期待値を変えずに通る。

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

(未)
