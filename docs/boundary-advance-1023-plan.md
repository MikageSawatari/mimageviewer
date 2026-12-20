# 末尾でさらに送ると次のフォルダ・本へ進む設定 (§1.1023) 設計

作成: 2026-12-08 (設計 = ClaudeCode Opus 5.5)。状態: 設計確定 第 3 版 (実装前の独立レビュー 3 回、第 3 回で ACCEPT。§12)。
バックログ: [next-release-backlog.md §1.1023](next-release-backlog.md)。5ch 新スレ >>46 / >>48。

関連: [manual-nav-wrap-plan.md](manual-nav-wrap-plan.md) (§1.400 手動前後移動ループ。本設計はその
入口と対象集合をそのまま使う)、[fullscreen-navigation-consistency.md](fullscreen-navigation-consistency.md)、
[list-order-book-navigation-plan.md](list-order-book-navigation-plan.md)、
[detached-rework-plan.md](detached-rework-plan.md) §2 / §11。

## 1. 要望と結論

フルスクリーンで本 (ZIP / PDF / 変換書庫) やフォルダの**最後の表示単位にいるときに、さらに通常の
ページ送り (ホイール・矢印キーなど) をすると、Ctrl+↓ と同じ「次のフォルダ・本」へ進む**設定を足す。
最後のページを表示した瞬間ではなく、そこでさらに送った 1 回目で進む。既定は今と同じ「止まる」。

- 設定は §1.400 の「前後移動」欄を、**1 つの 3 択**にする。
  見出し「先頭 / 末尾でさらに送ったとき」:
  1. **止まる** (既定。今と同じ。「先頭です / 末尾です」を案内)
  2. **反対側の端へ移る (ループ)** (§1.400 と同じ)
  3. **末尾から次のフォルダ・本へ進む** (本設定)
- 進む先・着地・探索順は **Ctrl+↓ (`handle_fullscreen_ctrl_nav_context(.., forward = true, ..)`) と
  完全に同じ**。新しい探索順を作らない。ZIP 内の階層・変換書庫の元パス・検索 / ★固定 / スマート
  フォルダ / コレクション / 別ウィンドウなど、閲覧コンテキストごとの既存の規則と制限も Ctrl+↓ の
  ものをそのまま使う (§5)。
- 1 回の入力で進むのは**高々 1 冊** (または 1 表示単位)。本の移動が進行中の入力は、本の移動にも
  ページ送りにも積まずに捨てる (§6)。
- 先頭で「前」をさらに送ったときは**止まる** (案内を出す)。前の本へ戻る対称動作は入れない (§7)。

## 2. 設計の簡素化 (CLAUDE.md「状態の組み合わせを減らす」)

検討して採った手と、その理由:

| 手 | 採否 | 理由 |
| --- | --- | --- |
| 停止 / ループ / 次の本を**相互排他の 1 つの選択**にする | 採用 | 「末尾の次」で起こせる動作は 1 つだけ。ループと本移動を同時に ON にした組み合わせを定義しなくて済む。実行時の読み口は 1 つの enum を返す関数だけにする (§3) |
| 本の移動を**既存の Ctrl+↓ の入口へそのまま渡す** | 採用 | 探索順・停止条件・着地・読書位置・別ウィンドウ・検索中の no-op を新しく持たない。Ctrl+↓ と違う結果になる組み合わせが生まれない |
| 境界の結果を**1 か所の router で決める** | 採用 | 境界は同期 (見開き / 分割 / 単ページ / 連結) と非同期 (動画・音声の候補解決、コレクション、本の構成の許可待ち) の経路で見つかる。各経路の「境界案内を出す」箇所を router 呼び出しに置き換える。例外は 2 つだけ: コレクションは候補を使い切った結果に限る (5)、本の構成の折り返さない探索切れ (6b) は今「閉じる / ページ一覧へ戻る」なので AdvanceFolder のときだけ router へ渡す。進む / 止まるの判断は router の中だけにし、各経路へ散らさない |
| 本の移動中の入力は**捨てる** (積まない・後で再生しない) | 採用 | 移動中に積むと、最後の表示単位で回ったホイールの慣性が何冊分にもなる。積んだ入力を新しい本へ持ち越すと、どのページに着くかが入力の速さで変わる。捨てれば「1 入力 = 高々 1 冊」が状態なしで成り立つ |
| 前の本へ戻る対称動作 | 不採用 | 自然な着地は「前の本の最後のページ」だが、Ctrl+↑ は方向によらず先頭へ着地する設計 (連打で着地が揺れないため。consistency §3.2)。末尾着地の新しいモードを folder nav に足すことになる。Ctrl+↑ と End で代わりになる |
| 1 回目は案内だけ出し、2 回目で進む (二段階) | 不採用 | 案内の表示中かどうかという状態が増える。境界案内を OFF にしている人には見えない待ちになる。キーリピート・ホイールの慣性はどうせ 2 回目に届くので、誤進行を防ぐ効果も小さい |
| キーリピート・慣性スクロールでは本を越えない | 不採用 | 押し直し判定の状態が増え、ホイールには定義できない (§1.400 §13 と同じ判断)。利用者が明示的に選ぶ設定なので一律に扱う |
| 本 (ZIP / PDF / 書庫) のときだけ進み、画像フォルダでは止まる | 不採用 | 「今が本か」の判定を足すことになり、Ctrl+↓ と対象が食い違う。画像フォルダで読む漫画にも同じく役立つ |

まれな失敗 (次の本の読み込み失敗など) は既定の割り切りで扱う。新しい回復処理は持たず、Ctrl+↓ の
既存の失敗時の動作 (案内・ログ) のままにする。

## 3. 設定

### 3.1 保存

- 既存の `Settings::fullscreen_manual_nav_wrap: bool` (v4.x でリリース済み) は**そのまま残す**。
  名前・意味・既定値を変えない。
- 新しく `Settings::fullscreen_manual_nav_advance_folder: bool` (`#[serde(default)]`、既定 `false`)
  を足す。新しい項目なので移行は不要 (旧設定に項目が無く既定 `false` = 今と同じ)。
- 実行時の読み口は 1 つだけにする:

```rust
pub enum FsManualNavEndAction { Stop, Wrap, AdvanceFolder }
impl Settings {
    pub fn fullscreen_manual_nav_end_action(&self) -> FsManualNavEndAction {
        if self.fullscreen_manual_nav_advance_folder { AdvanceFolder }
        else if self.fullscreen_manual_nav_wrap { Wrap }
        else { Stop }
    }
}
```

  - `App::manual_nav_wrap_enabled()` (§1.400 の単一の読み口) は
    `end_action() == Wrap` を返すように変える。他のコードは 2 つの bool を直接読まない
    (テストの設定書き込みを除く)。
  - 両方 `true` の組み合わせ (設定の取り込みで起こり得る) は `AdvanceFolder` として解釈する。
    環境設定の画面もその選択を表示し、利用者が選び直すと 2 つの bool を揃えて書く。
- **enum の新項目 1 つにまとめなかった理由**: 設定 DB は項目ごとの key-value
  (`settings_kv`) で、`fullscreen_manual_nav_wrap` はリリース済み。enum へ置き換えると DB の移行、
  設定の書き出しファイル (旧版の書き出しには bool の鍵がある) の読み替え、旧版へ戻したときの扱いが
  要る。bool を足すだけならどれも不要で、相互排他は上の読み口 1 つで守れる。

### 3.2 環境設定の画面

「表示 → 閲覧表示 → 前後移動」(`spread/manual-nav-wrap` の anchor) のチェックボックスを、
ラジオボタン 3 つに置き換える。

- 見出し: 「先頭 / 末尾でさらに送ったとき」
- 「止まる」/「反対側の端へ移る (ループ)」/「末尾から次のフォルダ・本へ進む」
- 小さい説明 (選択に応じて 1 行): ループは既存の 2 行の説明を維持。次へ進むは
  「Ctrl+↓ と同じ順で、次のフォルダや本を開きます。先頭で前へ送ったときは止まります。」
- 選択は `draw_fullscreen_manual_nav_wrap_setting(ui, &mut wrap, &mut advance)` で 2 つの bool に書く:
  止まる = (false, false)、ループ = (true, false)、次へ = (false, true)。
- 既存のスナップショット (`fullscreen_manual_nav_wrap_setting_*`) を更新し、次へ進むの選択状態も 1 枚足す。
- 環境設定の検索索引 (`search_index.rs`) に、新しいラジオの文言と「次の本」「次のフォルダ」
  「末尾」「進む」で引ける項目を足す。既存のループ設定の検索テストは維持する。

### 3.3 設定の書き出し・読み込み

`settings_transfer.rs` の項目表へ `fullscreen_manual_nav_advance_folder: bool` を
「閲覧表示の末尾から次のフォルダ・本へ進む」として足す (網羅トグルテスト・往復・欠落・不正値)。
`fullscreen_manual_nav_wrap` の行は変えない。

### 3.4 キー操作・MCP・Remote

- 新しい操作は足さない (既存の前後移動の意味を設定で変えるだけ)。`KeyAction`・keymap.ini は変わらない。
- MCP の設定ツールに個別の対応表があれば同じ形で足す (無ければ不要。実装担当がコードで確認する)。
- mIV Remote の Web UI は端末側で独自に前後移動しており (§1.400 §10 と同じ)、本設定は効かない。

## 4. 対象にする入力 / しない入力

**§1.400 の対象集合とまったく同じ**にする (manual-nav-wrap-plan.md §2)。境界の結果を変えるだけなので、
§1.400 で前後移動の共通入口を通る入力が自動的に対象になり、通らない入力は対象外のまま。

- 対象: ページ送りキー、ホイールによる前後移動、画面の左右クリック、HUD の前後ボタン、ゲームパッドの
  前後移動、マウス割り当ての「次 / 前のページ」、動画・音声フルスクリーンの plain ↑↓ / ホイール /
  前後ファイルボタン、音楽表示の前後ファイルボタン (フルスクリーン中)、コレクション直下の項目の前後移動。
- 対象外 (今と同じ): Home / End、固定量ジャンプ、見開きの 1 ページずらし (nudge)、Ctrl+↑↓ などの
  明示のフォルダ移動、シーク、ファイル名スタックのジャンプ、**連結読みのスクロール** (ホイールで
  端までスクロールしても次の本へは進まない。連結読みで進むのは、項目をまたぐ明示の前後移動
  (静止画単位の移動) が末尾に達したときだけ)、ズーム・パン中のホイール、スライドショーの自動送り
  (独自の末尾動作 `slideshow_end_action`)、動画・音声の連続再生。
- ページ内スクロールやズームのホイールは境界の producer に届かないので、本の移動にはならない。
- 設定画面・マニュアルにも連結読みの扱いを明記 (2026-12-11、5ch の報告を受けて)。

## 5. 構造

### 5.1 「本当の末尾」は既存の境界判定のまま

境界 (これ以上同じ一覧の中を進めない) は、既存の判定が見開き・分割・連結・非表示ページを考慮して
決めている。本設計は判定を変えず、**判定が「境界」を返した後の結果だけ**を変える。

| 表示 | 境界になる場所 (既存) |
| --- | --- |
| 単ページ | 前後移動対象の列 (Audio を含む) の最後の項目で「次」 (`FsPageNav::Delta` が `None` に解決) |
| 見開き | 最後の表示単位で「次」 (`FsPageNav::Boundary`)。内部ページ index を見開きの中で動かさない |
| 左右分割 | ステップ列の最後 (最後のページの読み終わり側) で「次」 (`StepMove::AtEnd` → `Boundary`) |
| 連結読み | 静止画表示順の最後で、項目をまたぐ明示の「次」 |
| 本の構成で後ろのページが非表示 | 許可待ち (Checking) の後、残りが全部非表示。折り返しで起点を再訪した終端 (`finish_book_navigation_at_origin`、6a) と、折り返さない「次」の有限探索切れ (今は閉じる / ページ一覧へ戻る。6b) の 2 つ |
| 動画・音声 | 候補解決 (`apply_media_navigation_result` の Manual) が移動先なし |
| コレクション直下 | 最新 prepared 順の解決が移動先なし (`finish_collection_navigation_without_target` の Manual) |

### 5.2 router: 境界の結果を 1 か所で決める

```rust
/// 手動の前後移動が、今の一覧の先頭 / 末尾に当たったときの結果を決める唯一の場所。
fn finish_manual_page_navigation_at_edge(&mut self, ctx, fs_idx: usize, at_end: bool, native_toast: bool) -> bool
```

- `at_end && end_action() == AdvanceFolder` のとき → §6 の受付判定を通れば
  `handle_fullscreen_ctrl_nav_context(ctx, fs_idx, true, native_toast)` を呼ぶ。境界案内
  (`FsBoundaryHint::Edge` / native の境界 toast) は作らない。受付判定で捨てたときは何もしない
  (案内も出さない。§6)。
- 戻り値は Ctrl+↓ の入口へ渡した場合だけ `true`、案内または進行中の drop は `false`。
  native の Boundary 分岐はこの値を返し、`execute_video_key_action` が受理済みの本移動を
  Rejected と報告しないようにする。他の同期・非同期呼び出し元は値を使わない。
- それ以外 (Stop / Wrap で折り返せなかった / 先頭で「前」) → 今と同じく境界案内を作る:
  静止画は `FsBoundaryHint::Edge { scope: Page, at_end, .. }`、`native_toast` のときは
  `show_native_video_boundary_toast(ctx, at_end)`。既存のログ行は呼び出し側に残してよい。
- 呼び出し元 (今 `Edge` / native 境界 toast を作っている手動前後移動の境界 6 経路だけ):
  1. `handle_fs_navigation_with_render_perf` の `FsPageNav::Boundary` 分岐
  2. 同 `FsPageNav::Delta` が移動先なしの分岐
  3. `try_navigate_native_video_fullscreen` の `FsPageNav::Boundary` 分岐 (`native_toast = true`)
  4. `apply_media_navigation_result` の `Manual` で移動先なし (landing が NativeVideo なら `native_toast = true`)
  5. `finish_collection_navigation_without_target` の `Manual` のうち、**今の要求が候補を使い切った
     結果だけ** (同上)。target の失効・navigation authority の失効・削除・worker 開始失敗・取消など、
     境界ではない終了は今の終了処理のまま router を通さない。実装担当は呼び出し元を区別する
     (結果の種類を引数で渡す等。区別できる最小の形にする)。
  6. 本の構成の許可待ちで、手動の前後移動が境界に当たった終端:
     - 6a. `finish_book_navigation_at_origin` (折り返しで起点を再訪した終端。purpose `Next` →
       `at_end = true`、`Previous` → `false`)
     - 6b. **折り返さない手動の「次」の有限探索が尽きた終端** (`book_composition_permission.rs` の
       Hidden 探索で次の候補が無い分岐)。今は `ContinueDfs` / `ArchiveBookList` / `close_fullscreen()`
       へ進む。`AdvanceFolder` の選択中で、intent が手動の前後移動 (purpose `Next`、route が
       `FullscreenNavigation` か連結読みの明示移動の route) のときだけ、router (`at_end = true`) へ渡す。
       それ以外 (Stop / Wrap、purpose `Previous`、`FirstInBook`・`Explicit`・スライドショー・
       ZIP DFS の継続など) は今の分岐のまま変えない。
     - 6b を Stop の既定動作でも「末尾です」に変えることはしない (既定の動作を変えないため)。
       今の「非表示の末尾で次を押すとページ一覧へ戻る / 閉じる」動作は、意図かどうかを本項目では
       判断せず、別項目として統括へ報告する。
- **呼び出さない (今の `Edge` のまま)**: Home / End の no-op (`fullscreen_boundary_jump_target`、
  native の Home/End no-op)、固定量ジャンプ (`FsFixedJump*`)、一覧順移動の端 (ListOrder scope)。
  これらは「さらに送る」操作ではない。`show_native_video_boundary_toast` の中に router を入れない
  (Home/End からも呼ばれるため)。
- ページめくり演出の除外記録 (`navigation_boundary`) と `update_fs_page_turn_burst_after_navigation`
  の呼び出しは、各経路で今のまま router の前に残す (境界の診断であり、結果とは独立)。
- 非同期の 4〜6 は、**その要求自身の pending / sequence / lock を片付けた後に** router を呼ぶ
  (自分の残りを §6 の「進行中」と誤認して捨てないため)。実装担当は各経路で順序をコードで確認し、
  必要なら router 呼び出しを片付けの後ろへ置く。既存の片付けの順序そのものは変えない。

### 5.3 Ctrl+↓ に任せる部分 (本設計では何も足さない)

router が呼んだ後は、Ctrl+↓ を押したときと同じ処理になる。主なもの:

- 通常: 実フォルダの DFS (`FolderNavMode::Fullscreen`)、移動先の先頭 image-like (またはCtrl+↓ と同じ
  読書位置の規則) に着地。ZIP 内の階層は `zip_nav_dfs_fullscreen` が先に ZIP 内の次の本へ進み、
  端で ZIP を抜ける。変換書庫は `effective_folder()` (元パス) を起点にする。
- 次が無い: Ctrl+↓ と同じ「次の画像・動画フォルダが見つかりません」(`NoImageFolder`)。
- Ctrl+G 掘り下げ中 / Ctrl+S / スマートフォルダ / タグビュー / ★固定 / コレクション直下: それぞれの
  スコープ内の次へ。
- Ctrl+F 中 / サブフォルダ展開表示 / Ctrl+G・Ctrl+S の結果一覧 / 切り離した独立の動画・音声窓など、
  Ctrl+↓ が移動しない場面: Ctrl+↓ と同じ no-op 案内 (例「Ctrl+F 検索中はフォルダ移動しません」) を出す。
  「末尾です」の代わりに、なぜ進まないかが分かる案内になる。
- スライドショー中に手動で送って境界に当たった場合: Ctrl+↓ と同じくスライドショーを止めて移動する。
- 独立の detached 静止画窓: その窓の `DetachedPhysical` bundle の物理 DFS (main の検索・絞り込みを見ない)。

## 6. 受付: 本の移動中の入力は捨てる (「何冊も飛ばさない」)

Ctrl+↓ は、移動中の追加押下を**積む** (`pending_folder_nav_steps` の累積、コレクションの外側移動の累積、
スマートフォルダの staged step の累積、表示待ち lock 中の `start_folder_nav` 再投入)。明示の Ctrl 連打で
複数フォルダ進むための設計で、これは変えない。

router から Ctrl+↓ を呼ぶときは**新しい要求として受け付けられる場合だけ**呼び、既存の要求へ合流する
場合は呼ばずに捨てる。判定は 1 つの述語にまとめる:

```rust
/// Ctrl+↓ を今呼ぶと、新しい移動を始めずに進行中の移動へ合流 (または拒否) されるか。
fn fullscreen_context_navigation_in_progress(&self) -> bool
```

真になる条件 (各項は `handle_fullscreen_ctrl_nav_context` の合流・拒否の入口に 1 対 1 で対応させ、
コメントで対応先を書く):

- `fs_list_order_navigation_blocks_new_target()` (一覧順移動の準備中。Ctrl+↓ も拒否する)
- fullscreen navigation sequence が進行中 (`navigation_sequence()` が `Some` で、
  `blocks_new_target()` が真、または target が `AwaitingPassword`)。表示保持のために残る終端の
  phase (例: `RenditionFailed`、`blocks_new_target == false`) は進行中に数えない
  (数えると、読み込みに失敗した後は境界送りが永久に効かなくなる)
- `fs_nav_is_locked()` (表示待ち lock。Ctrl+↓ は `locked_fullscreen_folder_nav_request` で再投入する)
- `folder_nav_pending.is_some()` (DFS worker 進行中。同種なら累積される)
- コレクションの外側移動が進行中 (`accumulate_collection_outer_navigation` が合流する状態)
- スマートフォルダの staged step が合流できる状態 (`staged_smart_fullscreen_ctrl_step_available()`)

実装担当は `handle_fullscreen_ctrl_nav_context` と `accumulate_list_origin_fullscreen_navigation`、
`start_folder_nav` を読み、**合流・累積・再投入の入口がこの一覧で漏れなく覆われているか**を確認する。
漏れや過剰 (常に真になって機能しない条件) を見つけたら、述語を直す前に設計担当へ返す。

この述語で捨てたとき:

- 境界案内も no-op 案内も出さない。`note_fullscreen_nav_request_dropped()` と同じ扱いでログだけ残す
  (移動中の追加入力を黙って捨てるのは既存の Ctrl+↓・ページ送りの drop と同じ方針)。
- 何も積まない。移動先の本へ持ち越さない。

### 6.1 入口でも捨てる (`AdvanceFolder` の選択中だけ)

router の判定だけでは足りない。本の移動の進行中に届いた手動のページ入力が、router へ届く前に
別の非同期要求を作るからである: コレクション直下では、ページ入力が sequence 判定より前に
コレクションの Manual 要求を作り、進行中の外側移動 (`OuterFullscreen`) を置き換え得る。動画・音声の
分岐 (`start_manual_media_navigation`) と音楽表示の前後ボタン (`music_navigate_file`) も、旧表示を起点に
候補解決を始める。

そこで `AdvanceFolder` の選択中は、**新しい手動のページ入力**を、コレクションの累積・要求作成、媒体の
候補解決、ページめくり barrier への保留より前に判定し、**本・フォルダの移動が進行中**なら捨てる
(router の場合と同じくログだけ)。判定には §6 の述語ではなく、それより狭い次の述語を使う:

```rust
/// 本・フォルダ (文脈) の移動が進行中か。同じ本の中の通常のページ送りの表示待ちは含めない。
fn fullscreen_folder_navigation_in_progress(&self) -> bool
```

- 真になる条件: `folder_nav_pending.is_some()`、`fs_nav_is_locked()`、sequence の target が
  `FolderItems` / `AwaitingPassword`、`fs_list_order_navigation_blocks_new_target()`、コレクションの
  外側移動の進行中、スマートフォルダの staged step。
- 含めないもの: 通常のページ送りが作る `Ordinary` purpose の `Display` target の sequence
  (`begin_fs_page_navigation_sequence`)。これは同じ本の中のページの表示待ちで、今のページめくり barrier は
  その間の次の入力を保留して表示採用後に適用する (`page_turn/layout_epoch_tests.rs` の既存テスト)。
  AdvanceFolder を選んだだけでこの保留が捨てに変わってはならない。単ページ / 分割の source 単位の
  ずらし (`FsSpreadShift*`、直接 barrier へ入る) も同じく今の保留のまま。
- §6 の述語 (router 用) は、Ctrl+↓ が合流・拒否する状態全部 (通常のページ表示待ちの
  `blocks_new_target` を含む) で、目的が違う。router では「今 Ctrl+↓ を呼んでも新しい移動にならない」
  ときに捨て、入口では「本の移動の最中に届いた入力」だけを捨てる。

入口は次の 3 つ:

1. `handle_fs_navigation_with_render_perf` の先頭 (close / Ctrl・兄弟・一覧順・マウスの文脈移動 /
   jump_to を含まない、ページ入力だけの呼び出し。barrier 前の先行解決より前)
2. `try_navigate_native_video_fullscreen` の先頭 (コレクション分岐・deferred delta の保存より前)
3. `music_navigate_file` の先頭

- 捨てないもの: 明示の Ctrl+↑↓・兄弟移動・一覧順移動・close・シーク (jump_to)、既に受け付けて
  barrier が保留していた continuation (barrier から直接着地処理へ進み、上の入口を通らない。
  `page_turn/barrier.rs`)。native の deferred delta は既存の入口へ再投入されるので、入口の判定を受ける。
- `AdvanceFolder` 以外 (Stop / Wrap) では入口の判定をしない。既存の動作 (例: Ctrl+↓ の進行中に
  コレクション直下でページ入力をすると、その入力が外側移動を置き換える) を変えないため。
  `AdvanceFolder` では、境界のページ入力そのものが文脈移動になるので、文脈移動の進行中に届いた
  ページ入力を「進行中の移動に属するもの」として一律に捨てる方が一貫する。
- router 側の判定 (§6) は、非同期の完了時 (§5.2 の 4〜6) に状態が変わっていないかの再確認として残す。

### 6.2 保証の範囲

「1 入力 = 高々 1 歩」は**離散の入力イベント単位**の保証である。ジェスチャー全体 (ホイールの 1 回の
回転、キーの押し続け) で 1 冊に限る保証ではない。

- 最後のページで回したホイールの慣性 (数ティック) は、1 ティック目で本の移動を始め、移動中に届いた
  ティックは捨てられる。ただし移動が速く終われば、同じ慣性の後続ティックは新しい本のページを送る。
  新しい本が 1 ページだけなら、そのティックでさらに次の本へ進む (タイミング依存)。
- キーを押し続けた場合は、着地後の次のリピートから新しい本のページを送る。その本の最後に達すると
  また次の本へ進む。これは「1 入力 = 高々 1 歩」の範囲で、入力の数だけ読み進めた結果である。
  (1 ページだけの本・フォルダが続く場合は、入力ごとに 1 冊ずつ進む。)
- 明示の Ctrl+↓ は、本の移動中でも今までどおり積まれる (router の判定は Ctrl+↓ の入口を変えない)。
- 既存の制約 (変えない): ページめくり barrier の continuation は flat 採用後に purpose `Explicit` で
  許可判定に入る (manual-nav-wrap-plan.md §4.2)。演出中に入力した「次」の移動先が非表示になる
  経路は 6b に届かず、今と同じ終わり方をする。

## 7. 先頭で「前」に送ったとき

`AdvanceFolder` の選択中でも、先頭で「前」をさらに送ったときは「止まる」と同じく「先頭です」を
案内する (ループもしない)。理由は §2 (前の本の末尾への着地は新しい着地モードが要る。Ctrl+↑ と End
で代わりになる)。案内の文言 (Home / End / Ctrl+↑↓ の案内) は変えない。

4 つ目の選択肢では前の本の末尾へ移る。追加仕様は [§1.1069 設計](prev-book-edge-1069-plan.md) を参照。

## 8. 複数窓 (F12 / detached)

- 設定は全窓共通。router と述語は**操作した窓の mount 中 context の状態だけ**を読む。router は
  `handle_fullscreen_ctrl_nav_context` を呼ぶだけで、どの context で何をするか (main / F12 で切り離した
  main 所有の窓 / 独立 detached の物理順 / 動画・音声の独立窓の no-op) は既存の Ctrl+↓ の分岐が決める。
- App に新しい状態 (bool / Option / pending) は足さない。detached 述語・viewport の生成 / 配送 / 寿命・
  context の mount / swap には触れない。新しいのは「手動の前後移動の境界から既存の Ctrl+↓ の入口へ
  入る」経路だけで、Ctrl+↓ は既に全窓で入力から呼ばれている。
- CLAUDE.md「Detached viewer リワーク中のルール」: 上のとおり detached 述語 / viewport 経路を変えないが、
  別ウィンドウの中で新しく Ctrl+↓ 相当の移動が起きるので、症状パッチではなく構造的な追加であることを
  設計レビュー・実装レビューの双方で確認し、[detached-rework-plan.md](detached-rework-plan.md) §11 に記録する。
- 既存の制約 (変えない): 動画・音声の候補解決は App 共通で、別の窓の解決を置き換え得る
  (manual-nav-wrap-plan.md §7)。本設計はこの経路の完了時に router を呼ぶだけで、共通状態を足さない。

## 9. 境界案内との関係

- `AdvanceFolder` で実際に本の移動を始めたときは `FsBoundaryHint::Edge` を作らない。
  移動しなかった (先頭での「前」・受付で捨てた以外の Stop 相当) ときは今と同じく作る。
- 境界案内の表示設定 (`fullscreen_boundary_notice_visible`) とは独立。OFF でも本の移動は同じに起きる。
- 「末尾です」の案内文 (`[Ctrl]+[↓] 次のフォルダへ`) は変えない (Stop / Wrap のときに出る)。

## 10. テスト (状態遷移・handler レベル)

設定:
- 既定で `end_action() == Stop`、旧 JSON (項目なし) で `Stop`、新項目の JSON 往復。
- 優先: (wrap, advance) = (true, true) → `AdvanceFolder`、(true, false) → `Wrap`。
- `manual_nav_wrap_enabled()` が `AdvanceFolder` のとき `false`。
- 環境設定のラジオが 3 つの選択それぞれで 2 つの bool を揃えて書く。(true, true) の状態で表示すると
  「次へ進む」が選ばれて見える。スナップショット更新 + 1 枚追加。
- `settings_transfer` の往復・欠落・不正値・網羅トグル。環境設定の検索で新しい文言が引ける。
- 取り込みは欠落項目を保持するので、旧版の書き出し (wrap = true、advance の鍵なし) を advance = true の
  環境へ取り込むと `AdvanceFolder` のまま (wrap も true になる) ことを確認する。

router (handler レベル。`handle_fs_navigation` / native / 非同期の完了関数を直接駆動する):
- 単ページの最後で「次」+ AdvanceFolder → `folder_nav_pending` が `FolderNavMode::Fullscreen` で
  forward の DFS を始め、`fs_boundary_hint` は `None`。Stop では `Edge { at_end: true }`、Wrap では
  §1.400 の折り返しのまま。
- 見開きの最後の表示単位 / 分割の最後のステップ (LTR・RTL) / 連結読みの明示の項目移動 → 同じく進む。
  分割の最後のページの読み始め側 (まだ後半がある) では進まず、後半へ移る。
- 連結読みのスクロール入力・Home / End・固定量ジャンプ・見開き nudge は AdvanceFolder でも今と同じ
  (Home / End・固定量ジャンプは端で `Edge`)。
- 先頭で「前」+ AdvanceFolder → `Edge { at_end: false }`、DFS は始まらない。
- 動画・音声: native 動画の `Boundary` 分岐、`apply_media_navigation_result` の Manual 移動先なし
  (Fullscreen / NativeVideo の両 landing) → 1 回だけ進む。native の境界 toast は出ない。
- `execute_video_key_action` の Native / VideoNextFile: AdvanceFolder の末尾は Accepted で
  forward の Fullscreen DFS を開始し、Stop の末尾と移動中の追加入力は従来どおり Rejected。
- コレクション直下: Manual の移動先なし → Ctrl+↓ のコレクション経路 (list-origin) を 1 回だけ始める。
- 本の構成: 後ろのページが全部非表示で起点へ戻る (6a、purpose Next) → 進む。Previous → `Edge`。
- 本の構成 6b: 最後の表示ページで「次」→ Checking → 残りが全部 Hidden → AdvanceFolder では進む。
  Stop では今と同じ (`ArchiveBookList` / close)。`FirstInBook`・`Explicit`・ZIP DFS 継続の探索切れは
  AdvanceFolder でも今と同じ。
- コレクション 5: 候補を使い切った Manual → 進む。target 失効・authority 失効・worker 開始失敗の
  Manual 終了 → 進まず今と同じ。
- 非同期の 3 経路で、自分の要求の後始末の後に router が呼ばれ、捨てられずに 1 回だけ進む。
- 読み込み失敗の終端 (`RenditionFailed` の sequence が残る状態) の後でも、境界送りで進める。

受付 (状態遷移):
- DFS 進行中 (`folder_nav_pending` あり) に境界入力を 5 回 → `pending_folder_nav_steps` は 0 のまま、
  `fs_boundary_hint` は変わらない。完了して新しい本に着地した後の入力は新しい本のページを送る。
- 表示待ち lock 中 / navigation sequence 中 / コレクションの外側移動の進行中 / スマートフォルダの
  staged step 中 / 一覧順移動の準備中 → それぞれ捨てる (述語の各項に 1 件)。
- 同じ状態で明示の Ctrl+↓ は今までどおり累積される (既存テストの維持 + 1 件)。
- 入口 (§6.1、実際の入力入口を通す): AdvanceFolder で本の移動の進行中に、
  (a) コレクション直下のページ入力が外側移動を置き換えない、(b) 動画の前後移動が候補解決を始めない、
  (c) 音楽表示の前後ボタンが候補解決を始めない、(d) 静止画のページ入力が barrier に保留されない。
  Stop では (a) が今と同じ動作 (置き換える) のまま。
- 入口の非過剰: AdvanceFolder でも、同じ本の通常の「次」の表示待ち (Ordinary の Display sequence) 中の
  次の入力と、単ページ / 分割の source 単位のずらしは、今と同じく barrier に保留され表示採用後に適用される。

文脈 (Ctrl+↓ への合流の確認。代表だけ):
- Ctrl+F 中 → `NavNoOp(LocalFilterActive)`、DFS なし。
- ZIP 内の階層: ZIP 内の次の本へ (`zip_nav_dfs_fullscreen`)。
- 次のフォルダが無い → Ctrl+↓ と同じ `NoImageFolder`。
- 独立 detached 静止画窓で進む → その窓の bundle の DFS。main の `items` / `fullscreen_idx` /
  `pending_folder_nav_steps` は変わらない (sibling context 不変)。
- 切り離した独立の動画窓 → `NavNoOp(DetachedIndependent)`。

## 11. 文書

- マニュアル: `htdocs/mimageviewer/manual/fullscreen.html` (ループの説明の段落) と `settings.html`
  (前後移動の行) を 3 択に書き換える。版固有の説明・実装用語は書かない。
- 設計文書: [fullscreen-navigation-consistency.md](fullscreen-navigation-consistency.md) §2.2 と
  §3.3 に本設定の一文、[manual-nav-wrap-plan.md](manual-nav-wrap-plan.md) §1 に本設定と相互排他である旨、
  `docs/spec.md` の該当表、[detached-rework-plan.md](detached-rework-plan.md) §11。
- CHANGELOG は統括が書く (本ブランチでは触らない)。

## 12. レビュー記録

### 設計レビュー第 1 回 (8c11b9b75)

GPT-6.1 Sol / xhigh (read-only)、Codex session `01a25432-3b67-79b2-9126-af023e373b41`。
ACCEPT WITH CHANGES (P1 0 / P2 3 / P3 1)。設計担当がコードで確かめ、全件採用した。

- P2: 折り返さない「次」の非表示末尾は 6a に届かず、有限探索切れで閉じる / ページ一覧へ戻る
  (`book_composition_permission.rs` の Hidden 探索の終端)。→ 6b として AdvanceFolder のときだけ router へ。
  Stop の今の動作は変えず、別項目として報告する。
- P2: router だけでは、移動中のページ入力がコレクション・媒体の早い入口で別要求を作る。
  → §6.1 の入口判定 (AdvanceFolder のときだけ、3 入口)。
- P2: コレクションの without_target には境界以外の終了も入る。→ 候補を使い切った結果だけ router へ。
- P3: sequence の存在だけで判定すると `RenditionFailed` の終端で永久に拒否する。→ 進行中の phase だけ。
- 保証の範囲 (イベント単位であること)、barrier continuation の既存制約、取り込み時の優先のテストを明記。
- Detached: 「AGREE。mounted contextから既存Ctrl入口を再利用する構造的な機能追加であり、症状パッチでは
  ありません。detached述語・viewport配送・mount/swapを変更しない範囲に合意します。」

### 設計レビュー第 2 回 (e25e5ac1a)

同じセッション。ACCEPT WITH CHANGES (P1 0 / P2 1 / P3 1)。全件採用。

- P2: §6.1 の入口判定に §6 の述語を使うと、同じ本の通常のページ表示待ち (Ordinary の Display sequence) 中の
  入力まで捨て、今の barrier の保留が変わる。→ 入口は本・フォルダの移動に限った狭い述語にし、router 用と分けた。
- P3: §2 と §5.1 の説明が 6b 追加前のままだった。→ 揃えた。
- continuation は barrier から直接着地へ進み入口を通らないこと、native の deferred delta は既存入口へ再投入される
  ことをレビュー担当が確認した。Detached: AGREE を維持。

### 設計レビュー第 3 回 (d7a8d989f)

同じセッション。**ACCEPT** (指摘 0 件)。通常のページ送りの Display sequence は lock を設定せず barrier の保留を
維持し、本移動は Display へ移った後も lock を保持するので入口の述語で検出できることを確認した。
Detached: 「AGREE。既存mounted contextとCtrl入口を使う構造的追加であり、症状パッチではありません。」

### 実装レビュー第 1 回 (84bbf5cba)

設計レビューとは別の GPT-6.1 Sol / xhigh (read-only)。**ACCEPT WITH CHANGES** (P2 1 件)。
P2: native 動画の Boundary 分岐が本移動を始めた後も `false` を返し、操作スクリプト経由の次ファイルが
「実行できませんでした」と報告される。router が「境界の結果を受理したか」を返すようにし、
native 分岐はその値を返す形に直した (733cb20d3、Codex P2 対応)。`execute_video_key_action` を通す
回帰 `boundary_advance_1023_video_next_file_reports_boundary_advance_as_accepted` を追加した。
Detached: 「AGREE。既存の mounted context と Ctrl+↓ 入口を再利用する構造的追加です。detached 述語、
viewport の生成・配送・寿命、mount/swap は変更されず、App の bool/Option フィールドも追加されていません。」

### 実装レビュー第 2 回 (733cb20d3)

同じセッション。**ACCEPT** (P1 / P2 / P3 とも 0 件)。前回の P2 の解消と、追加テストが実際の
`execute_video_key_action` を通して受理・DFS 開始・Stop と進行中の拒否を検証していることを確認した。
Detached: AGREE を維持 (detached 述語・viewport・mount/swap・App 状態の追加なし)。

## 13. 実装引き継ぎと検証 (2026-12-08)

`claude/book-advance-1023` の作業ツリーで GPT-6.1 Sol / high が実装した (Codex は cargo を実行しない)。
ビルド・テスト・fmt は設計担当が共有 runner で実行し、結果は下の「検証」に記録する。
実装の独立レビューは §12 のとおり ACCEPT。実機確認は未実施 (サブ PC への依頼は統括が判断する)。

### 着手前の前提確認と実装境界

- producer: `handle_fs_navigation_with_render_perf` の Boundary / Delta 失敗、
  `try_navigate_native_video_fullscreen` の Boundary、`apply_media_navigation_result` の Manual、
  コレクションの候補切れ、本の許可待ちの起点再訪/有限探索切れを照合した。
  Home/End・固定量ジャンプ・一覧順・native toast 本体は変更しない。
- 非同期の後始末: `poll_media_navigation_pending` は pending を take してから apply、
  `poll_collection_navigation` は pending を take してから結果処理する。
  コレクションの候補切れは `spawn_collection_navigation_preflight` の空候補と
  Preflighting の `Ok(Ok(None))` だけを新 helper へ渡す。要求と navigation authority の現行性も照合する。
  `poll_book_presentation_permission` は OpenPermission を take してから Hidden を解決する。
  許可待ちは page sequence/lock の作成前なので、既存の後始末順序を変えず router を呼べる。
  他の要求の lock を解除する処理は追加していない。
- router 用述語の各項は、Ctrl handler の一覧順拒否・sequence 拒否・lock 再投入、
  `start_folder_nav` の DFS 累積、`accumulate_list_origin_fullscreen_navigation` の
  collection outer / Smart staged 合流へ対応するコメントを付けた。
  `RenditionFailed` は進行中に数えず、AwaitingPassword は数える。
- 入力入口は still handler / native handler / music handler の3か所で、AdvanceFolder のときだけ
  狭い述語を使う。通常ページの Ordinary/Display は対象外。ゲームパッド・タッチ・マウス割り当て・HUD は
  既存の still/native 入口へ合流する。native deferred delta は native 入口へ戻る。
  `page_turn/barrier.rs::commit_page_turn_continuation` は着地処理を直接呼び、3入口を通らないので印を追加しない。
- 6b は `purpose == Next` と `FullscreenNavigation | ContinuousSeek` の route、および
  AdvanceFolder の組合せで限定した。FirstInBook / Explicit / Slideshow / ZipDfs は既存分岐を保持する。
- detached 固有の述語・viewport の生成/配送/寿命・context mount/swap は変更していない。
  mount 中の境界を既存 Ctrl 入口へ渡す構造的追加であり、症状パッチではないという実装担当の判断。
  [detached 記録 §11](detached-rework-plan.md#11-リワーク外からの変更記録) も参照。

### 検証 (共有 runner、733cb20d3)

- `cargo nextest run -p mimageviewer --lib -E 'test(boundary_advance_1023) | test(manual_nav_wrap)'`: 86 件成功。
- snapshot: `fullscreen_manual_nav_wrap_setting_light_off` / `_dark_on` を 3 択の表示へ更新し、
  `boundary_advance_1023_setting_snapshot_dark_advance` を追加した。3 枚とも目視で確認済み。
  新しい snapshot は `.config/nextest.toml` の gpu group に入れた。
- `.\scripts\build-dev.ps1 -PreserveRuntime`: 成功 (`target\dev-runtime\mimageviewer-core.exe`)。
- 実装中に直したもの: テストからの private 参照 (accessor 追加・可視性)、Split の fixture
  (設定 OFF でも同じ失敗をする fixture の誤り。採用済みの Split flat 表示から組み直した)。

### 検証の引き継ぎ (実装時点の記録)

- 実行済み: `python scripts/check_ui_glyphs.py` (危険グリフ0件)、`git diff --check`。
- runner で新規回帰を流す nextest filter: `test(boundary_advance_1023)`。
  既存ループを含めた関連回帰: `test(boundary_advance_1023) | test(manual_nav_wrap)`。
- snapshot は既存 `fullscreen_manual_nav_wrap_setting_light_off` / `_dark_on` のテスト定義を3択へ更新し、
  `_dark_advance` の定義を追加した。**既存PNG2枚の更新と新PNG1枚の生成・目視・比較は未実施**。
  runner 側で `test(fullscreen_manual_nav_wrap_setting_tests)` の3枚を生成し、通常比較へ戻して検証する。
- ビルド・テスト・fmt・検証バイナリ生成は設計担当の共有 runner へ引き継ぐ。成功の証拠はまだ無い。

### 本項目で直していない既存の問題・制約

- Stop で「次」の残りが Hidden のとき、有限探索切れは従来どおり ArchiveBookList / close になる。
  既定動作の意図は本項目では判断せず、設計担当へ報告する。
- barrier continuation の purpose は Explicit のまま。Hidden の先を探索する手動 Next へ変換しない。
- 媒体候補 resolver/pending は App 共通のまま。別窓の媒体要求との置換を解消する変更はしていない。
- backlog §1.1023 の「未着手」の履歴的な状態欄は、統括による進捗更新待ち。

### 追加した回帰テスト一覧

- `boundary_advance_1023_collection_only_current_candidate_exhaustion_starts_outer_move` - [src/app/collection_navigation.rs](../src/app/collection_navigation.rs)
- `boundary_advance_1023_native_boundary_routes_once_and_keeps_previous_at_edge` - [src/app/native_video.rs](../src/app/native_video.rs)
- `boundary_advance_1023_media_completion_takes_pending_before_both_landings_advance` - [src/app/native_video.rs](../src/app/native_video.rs)
- `boundary_advance_1023_native_input_during_folder_move_starts_no_media_request` - [src/app/native_video.rs](../src/app/native_video.rs)
- `boundary_advance_1023_staged_smart_drops_pages_but_ctrl_down_adds_one_book` - [src/app/tests.rs](../src/app/tests.rs)
- `boundary_advance_1023_dfs_drops_five_page_events_but_ctrl_down_accumulates` - [src/app/tests/manual_nav_wrap.rs](../src/app/tests/manual_nav_wrap.rs)
- `boundary_advance_1023_zip_hierarchy_uses_existing_ctrl_down_dfs` - [src/app/tests/manual_nav_wrap.rs](../src/app/tests/manual_nav_wrap.rs)
- `boundary_advance_1023_no_next_folder_matches_ctrl_down_hint` - [src/app/tests/manual_nav_wrap.rs](../src/app/tests/manual_nav_wrap.rs)
- `boundary_advance_1023_detached_independent_video_keeps_ctrl_down_noop` - [src/app/tests/manual_nav_wrap.rs](../src/app/tests/manual_nav_wrap.rs)
- `boundary_advance_1023_detached_physical_dfs_keeps_main_sibling_unchanged` - [src/app/tests/manual_nav_wrap.rs](../src/app/tests/manual_nav_wrap.rs)
- `boundary_advance_1023_hidden_tail_manual_next_completes_before_advancing` - [src/app/tests/manual_nav_wrap_book.rs](../src/app/tests/manual_nav_wrap_book.rs)
- `boundary_advance_1023_origin_terminal_routes_next_but_previous_still_hints` - [src/app/tests/manual_nav_wrap_book.rs](../src/app/tests/manual_nav_wrap_book.rs)
- `boundary_advance_1023_hidden_exhaustion_excludes_first_explicit_and_zip_dfs` - [src/app/tests/manual_nav_wrap_book.rs](../src/app/tests/manual_nav_wrap_book.rs)
- `boundary_advance_1023_end_action_defaults_and_legacy_json` - [src/settings.rs](../src/settings.rs)
- `boundary_advance_1023_end_action_priority_and_json_roundtrip` - [src/settings.rs](../src/settings.rs)
- `boundary_advance_1023_transfer_roundtrip_missing_invalid_and_stage1` - [src/settings_transfer.rs](../src/settings_transfer.rs)
- `boundary_advance_1023_import_legacy_wrap_preserves_advance_priority` - [src/settings_transfer.rs](../src/settings_transfer.rs)
- `boundary_advance_1023_setting_snapshot_dark_advance` - [src/ui_dialogs/preferences/pages.rs](../src/ui_dialogs/preferences/pages.rs)
- `boundary_advance_1023_setting_radios_preserve_other_policies_and_show_priority` - [src/ui_dialogs/preferences/pages.rs](../src/ui_dialogs/preferences/pages.rs)
- `boundary_advance_1023_setting_is_searchable` - [src/ui_dialogs/preferences/search_index.rs](../src/ui_dialogs/preferences/search_index.rs)
- `boundary_advance_1023_acceptance_distinguishes_page_wait_folder_wait_and_failed_rendition` - [src/ui_fullscreen/boundary_advance_1023_tests.rs](../src/ui_fullscreen/boundary_advance_1023_tests.rs)
- `boundary_advance_1023_local_filter_uses_ctrl_down_noop_and_end_jump_keeps_edge` - [src/ui_fullscreen/boundary_advance_1023_tests.rs](../src/ui_fullscreen/boundary_advance_1023_tests.rs)
- `boundary_advance_1023_single_end_actions_and_previous_edge` - [src/ui_fullscreen/boundary_advance_1023_tests.rs](../src/ui_fullscreen/boundary_advance_1023_tests.rs)
- `boundary_advance_1023_spread_split_and_continuous_manual_end` - [src/ui_fullscreen/boundary_advance_1023_tests.rs](../src/ui_fullscreen/boundary_advance_1023_tests.rs)
- `boundary_advance_1023_ordinary_page_wait_keeps_page_and_source_shift_continuations` - [src/ui_fullscreen/page_turn/layout_epoch_tests.rs](../src/ui_fullscreen/page_turn/layout_epoch_tests.rs)
- `boundary_advance_1023_split_source_shift_stays_deferred_until_flat_adoption` - [src/ui_fullscreen/page_turn/layout_epoch_tests.rs](../src/ui_fullscreen/page_turn/layout_epoch_tests.rs)
- `boundary_advance_1023_folder_move_drops_new_still_input_before_barrier` - [src/ui_fullscreen/page_turn/layout_epoch_tests.rs](../src/ui_fullscreen/page_turn/layout_epoch_tests.rs)
- `boundary_advance_1023_music_input_during_folder_move_only_drops_in_advance_mode` - [src/ui_music_panels.rs](../src/ui_music_panels.rs)

- `boundary_advance_1023_video_next_file_reports_boundary_advance_as_accepted` - [src/app/native_video.rs](../src/app/native_video.rs)

上記29件を `test(boundary_advance_1023)` で選択する。

## §1.1041 RAR 調査で確認した 2 件の修正（2026-12-11）

利用者の決定により v6.0.0 の対象。`9602ecdca` の関連テスト 580 件中 3 件失敗 (統括の実行)。
2026-12-11 の独立レビュー 1 回目 (Sol xhigh、統括が実行) は **REVISE (P2 2 件)**。
detached への影響は構造修正と判断された。下記の修正後に再レビューする。
以前の「独立レビュー ACCEPT」「独立設計レビューと合意」は、実装担当の自己確認を
独立レビューと記録した誤り。今回の cargo・ビルド・runner 検証は統括へ引き継ぐ。
先行の期待挙動テスト 5 件の期待は維持する。利用者の報告環境の原因を特定したという意味ではない。

### 巻フォルダだけの本への全画面着地

- `ZipNavState::dfs_step_to_images` に既存の書庫内 DFS の「直下画像がある階層まで進み、
  見つかったときだけ nav を確定する」探索を集約した。`zip_nav_dfs_fullscreen` と
  `find_fullscreen_nav_target_filtered` は同じ関数・`BOOK_READING_PAGE_ORDER` を使う。
- selector は既存 `ArchiveBookEntry::Dfs` の入口で、画像系 target がなく、現在の
  ツリーノードも直下画像なし、可視行に ZipDir がある場合だけ降下する。
  二段以上も同じ DFS。空の巻だけなら None、探索失敗時の nav は不変。
  評価等で直下画像だけが非表示になった場合に別の巻へ移ることはしない。
- 葉未指定の `DeferredFsTarget::None` は `First(ArchiveBookEntry)` に置き換えた。
  通常 open / 自動全画面は Activation、`reopen_fullscreen_after_folder_nav_load_with_adoption`
  経由の全画面フォルダ移動は Dfs とし、未列挙の書庫に未確定の scope を作らず意図だけを保持する。
  selector の戻り値 `FullscreenNavTarget` は同期のページ選択結果または準備する ArchiveBook target
  であり、新しい非同期継続の種類ではない。既存の葉未指定 constructor は Activation へ機械的に移行した。
- `zip_nav_show_current_level(PageContinuation)` で階層を採用し、既存 IndexOnly owner に
  `CurrentArchiveBook` / `ArchiveBookEntry::Dfs` を持つ `DeferredFsReopen` を渡す。
  新しい巻の開始位置は先頭とし、外側書庫の resume key を流用しない。
  スライドショー、履歴 trigger、viewer adoption は元の要求に保持する。構成で全ページ
  非表示の巻は、既存の `ArchiveDfsContinue` と同じ継続で次の巻へ進む。
  IndexOnly の全画面待機判定は common の context/source/generation/cancel 所有証明を使い、
  CurrentArchiveBook の場合はさらに scope を照合する。true close は既存の取消入口で継続を消費する。
- 新 pending・降下専用状態・同期 I/O は足さない。既存の準備 owner に集約することで
  組合せを増やさず、モーダルを追加する必要もない。まれな失敗は既定の割り切りで、新しい回復処理なし。

`find_fullscreen_nav_target_filtered` の製品呼び出し元は次の 4 か所。

| 呼び出し元 | 影響 |
| --- | --- |
| `reopen_fullscreen_after_folder_nav_load_with_adoption` | Ctrl+↑↓ / 境界送り、Favsearch、SmartFolder のドリル、履歴・一覧順移動・Collection の全画面再開が巻だけの書庫へ入った場合に先頭の読める巻へ降りる。前後どちらも先頭という既存仕様に合う。通常の一覧復元には適用しない。 |
| `open_deferred_fullscreen_after_enumerate` | 列挙後も First(Dfs) / CurrentArchiveBook(Dfs) の全画面フォルダ移動だけ降下する。通常 open の Activation は降下しない。Required 欠落時の契約は維持。降下した場合だけその IndexOnly へ DFS target を渡す。 |
| `zip_nav_dfs_fullscreen` の unsupported scope fallback | 通常は既に画像ありノードへ DFS 済みで、新しい降下条件は成立しない。DFS の探索順自体も同じ。 |
| `resume_loading_items_after_sidecar` の `AutoFullscreenFolder` | Activation として選択し、巻の自動降下を行わない。通常画像フォルダの画像があれば従来の先頭。 |

ZIP / 直接 RAR / キャッシュ RAR は共通。PDF の通常の先頭ページ、画像ありの本の resume、
通常 grid Enter の分岐一覧は変更しない。

### 9602ecdca の失敗とレビュー指摘への修正

- A-1/2: 通常の自動 open が `open_deferred_fullscreen_after_enumerate` の selector
  (`9602ecdca:src/app.rs:46276` → `68244`) を通り、先に 01巻へ降下していた。
  chapter fixture は従来どおり一覧から `ZipNavState::enter("01巻/")` するため、同じ実効
  prefix がスタックに二重に積まれる。`parent_dirs_and_pos` (`src/zip_tree.rs:665`) は
  親と同じ長さの子に次セグメントを見つけられず、DFS が書庫の端として物理 DFS へ抜け、
  行き先なしの境界案内になった。Activation を降下対象から外し、元の一回の enter を保つ。
- A-3: 二段テストの `rar_boundary_ready_page` は pixels の seed と `poll_fs_nav_lock`
  だけで、着地の描画通知を送っていなかった。NavigationSequence は Ready / Presenting も
  `blocks_new_target` であり、製品の `observe_fs_navigation_sequence_presented`
  (`src/ui_fullscreen.rs:34000`) が実表示を確認して初めて終了する。
  fixture は既存の `fs_nav_holdover_for_draw` → `observe_fs_navigation_pages_for_test` も通し、
  同じ「移動中でない」assert を維持する。製品のロック解除条件は緩めない。
- P2-1: 入口を Activation / Dfs で区別し、通常の Enter / ダブルクリックは
  「ページを直接開く」ON/OFF とも巻の一覧を保つ。sidecar 自動全画面も Activation。
- P2-2: 降下後の target: None を廃止し、既存 CurrentArchiveBook の Dfs 継続へ渡す。
  索引後の全ページ Hidden も ArchiveDfsContinue で次の巻へ進む。新継続型は追加しない。

### 準備結果の発行と UI の起床

送信成功後に、App が保持する既存 egui Context へ `request_repaint_of(ROOT)` を 1 回出す。
結果の poll は ROOT の update owner が担当するため、worker 完了時に別 viewport の pass が
進行中でも宛先は ROOT とする。受信側が drop 済みなら起こさず、分類と scan の既存 cancel 判定も維持。
毎フレームの無条件 repaint、sleep/retry、context 間の採用権の移動は足さない。

同じフォルダ移動・履歴移動の worker を次のように確認した。

| worker / 完了段階 | 判断 |
| --- | --- |
| `open-path-classify` | **修正**。late DFS の後、pending の初回 poll 前にフレームが終わり得る。完了送信と ROOT 起床を組にした。 |
| `physical-history-preflight` | **修正**。物理履歴・Collection child・変換後の backing 再準備も同じ producer。Pending poll 自体は再描画するが、初回 poll 前の起床を完了通知で保証する。 |
| `spawn_folder_open_scan` | **修正**。同じ Grid DFS / 履歴等の通常フォルダ準備で、late arbiter が scan poll 後に開始し得る。開始時 wake がなく Empty poll で初めて再要求していたので、同じ完了通知を追加。 |
| `spawn_folder_nav` (DFS) | 変更なし。pending が完了回収まで残り、通常/embedded の末尾が再描画を継続する。回収して分類等へ渡した後の空白を上の producer で解消する。 |
| ZIP / PDF 列挙 | 変更なし。同じ通常/embedded の pending tail と、採用時 items_generation の更新が駆動する。 |
| sidecar / ページ索引準備 | 変更なし。開始時に起床し、`poll_sidecar_restore_projected` の keep tail が pending 中 16 ms の再要求を続ける。 |
| Collection snapshot / prepare / candidate preflight / PDF password preflight | 変更なし。`CollectionNavigationPending::poll_delay` と `poll_collection_navigation` の末尾が各 phase を再要求し、snapshot 開始も 16 ms を要求する。物理 child は修正済みの共通 preflight を使う。 |
| SmartFolder child scan / prepare / preflight | 変更なし。既存 transition poll の pending 再要求に乗る。物理履歴の共通 preflight には上の修正が効く。 |
| RAR の直接読み判定・変換 / EPUB 変換 | §1.1041 では変更なし。ただし RAR は結果回収・採用が archive dialog 内にあり、native backdrop の早期 return では未回収だった。通常静止画全画面の確認・パスワード・エラーも ROOT の裏に隠れる (起床とは別問題)。§1.1046 で回収・採用を `render_update_before_frame` の単一 service へ移し、既存 100/80 ms の継続要求もそこで行う。通常静止画全画面は表示中の callback に一か所だけ描画し、native は利用者操作が要るとき通常表示へ戻す。EPUB は既存 owner の回収と静止画全画面 callback を維持。入力時の egui 起床と既存 pending の継続要求があるため、通常経路の repaint 欠落を追加の原因とはしていない。変換後の physical preflight は上で修正。 |

### §1.1046 書庫の回収とダイアログ配送 (2026-12-11)

実装済み・統括のテストとレビュー待ち。変更範囲は書庫の結果回収と main のダイアログ表示先。
`service_archive_convert` は stale/remote 判定、メッセージ回収、直接 RAR / キャッシュ / 変換結果の
採用を担当し、描画が早期 return する全フレームで `render_update_before_frame` から一度だけ動く。
描画には結果回収を残さず、ROOT と既存 fullscreen callback が同じ `archive_convert_dialog_viewport`
を使う。状態や専用配送 owner を増やさず、既存のモーダルによって操作の組合せを増やさない案を採用した。

agy 指摘 1・3 対応: ROOT の描画を update 後へ移すと先に検索の Esc router が入力を消費したため、
通常経路は元の `render_main_conversion_dialogs` へ戻す。startup overlay／全画面 close navigation の即時採用／
native backdrop／静止画 enter 抑止／embedded は排他的な return 前に描く。同じ ROOT pass で二重に
呼ばないため、描画済みフラグは不要とした。回収位置と fullscreen callback の配送は維持する。
確定・取消は実 fullscreen callback へのクリック／Esc、描画本体の非回収は宛先 viewport での本文描画、
ROOT の Esc は実 `App::ui`/`update_frame` の通常・embedded・native 終了直後で検査する。修正後は未実行。

native 動画の黒 backdrop callback には EPUB/PDF を含む文書ダイアログの overlay 経路がないため、
確認・パスワード・エラー待ちで `close_native_presentation_for_archive_dialog` から既存の表示 teardown と
`retire_media_output` を使い通常表示へ戻す。通常 content close も Smart の FolderNav 退役と Collection
sequence 取消を行うため使わない (r1 の P2 は真)。Collection の typed な `PreparedCollectionPhysicalNavigation`
は、移管前の action gate で受理した目的地を保持する。MAIN の移管後 OuterFullscreen/Slideshow は古い
`fullscreen_idx` に依存せず、source context・surface/items generation・sequence・target membership・revision/watch
で検証する。他 context の既存 action 条件と、明示 close／別移動の取消境界は従来どおりである。直接読み可能な RAR の
完了と確認なし変換にはこの close を掛けない。静止画全画面では staged 本移動の既存 owner を保ち、
確認後の変換完了で次の本の先頭へ進む。キャンセルは既存の現在の本/一覧への帰路を維持する。
detached の述語・viewport 配送経路は変更しない。まれな失敗は既定の割り切りで、新たな回復処理なし。

受理時点で先に全画面を抜ける簡素化案は、非同期判定前の直接 RAR まで終了するため不採用。
既存の採用待ち owner を表示終了から独立させ、新しい pending・表示フラグ・復旧状態は追加しない。
初回 `6dd25474d` の関連 422 件成功は統括の報告。r1 指摘修正後のテスト・再レビューは未実施。

追加の `boundary_advance_1023_section1046_*` テストは、実 fullscreen callback の pass での描画、
ROOT 非描画、確認後の変換と先頭着地、キャンセル後の前後送り、描画からの回収分離、native 相当の
状態でダイアログ描画を呼ばない直接 RAR 採用と確認時の通常表示を検査する。
さらに `section1046_native_{smart,collection}_request_survives_next_frame_and_lands` は Smart/Collection の
実 worker を使い、表示終了後の複数フレームと確認後の先頭着地を検査する。
`section1046_native_collection_explicit_cancel_retires_transferred_request` は明示取消の失効を検査する。
物理移動の同型テストも複数フレームへ強化し、ダイアログ取消後の別本への往復も追加した。
r2 では `ConvertiblePasswordRequired` も既存 `PreparedCollectionPhysicalNavigation` への転送に追加した。
全9 preflight 結果を照合し、`PdfOpenFailure`／`ConvertibleArchive`／`ConvertiblePasswordRequired`／`RarOpen`
は typed 転送、`PdfPasswordRequired` は専用待機、`Media`／`Folder`／`Zip`／`PdfPages` は通常採用と確認した。
新しい owner は追加しない。`section1046_native_collection_password_survives_next_frame_and_lands` と
`section1046_native_collection_password_cancel_retires_transferred_request` は実暗号化 RAR の preflight・
password 再試行・変換を使い、複数フレームの保持・全画面先頭着地・Esc 取消を検査する。修正後は未実行。
統括の `7bb77e15a` 検証 (関連902件中901件成功) で Smart native の確認待ちがタイムアウトした。
原因は DFS の製品経路が `ArchiveConvert` 待機を作るだけで、外部の書庫 worker を開始しなかったこと。
`begin_smart_folder_dfs_navigation` で継続と fullscreen sequence を設定後、grid open 等と同じ
`start_smart_archive_conversion_current` を一度呼ぶ。既存 native テストの期待は維持し、
DFS 採用時の書庫 owner/request ID 照合と通常一覧の `section1046_smart_grid_dfs_starts_archive_confirmation_and_lands`
を追加した。今回の修正後の実行結果は未取得。
cargo・アプリ起動は実行していない。実 OS viewport/native presenter の確認は統括へ引き継ぐ。

agy 2回目の Collection 取消後ロック残留もコードで確認した。typed physical owner への転送は
DFS continuation を持たないため、従来の DFS 限定終端判定では `fs_nav_lock`／holdover が残った。
`PhysicalHistoryTransition::fs_navigation_lock_owner` と共通解放処理に、Collection の
`OuterFullscreen`／外側の `Slideshow` を含め、取消・失敗・失効・置換・採用前拒否を揃えた。
新ロックは古い owner の退役後に取得し、遅い通知は request ID で拒否する。
確定後の採用・再開・解放は維持し、新しい状態フィールドは追加しない。
確認／暗号化パスワードの取消後の別本 Ctrl ナビ、Slideshow、失敗／失効、同 generation の置換と
古い通知の拒否を `section1046_*` の Collection 実 worker 回帰で検査する。今回の修正後は未実行。

### detached との境界と検証の引き継ぎ

detached 固有の述語、DetachedReadable の候補規則、物理 DFS と書庫内 DFS の優先順位、
viewport の生成・配送・寿命、context mount/swap は変更していない。共通 selector / IndexOnly の
待機契約 / worker 完了通知は F12 や mounted 独立 context にも効くが、採用は既存 owner のまま。
これは既存の traversal と context 所有に集約する構造修正である。
[detached 記録 §11](detached-rework-plan.md#11-リワーク外からの変更記録) に範囲を残す。

追加テスト（`src/app/tests/manual_nav_wrap.rs`）:

- `boundary_advance_1023_rar_subfolders_only_two_branch_levels_follow_book_dfs`: 3 形式 × Ctrl+↓ / ホイール / 右側クリックで二段分岐の先頭へ。同じ入力で次の内側の巻へ続く。
- `boundary_advance_1023_rar_subfolders_only_ctrl_up_enters_first_chapter`: 3 形式で後方でも先頭巻の先頭へ。
- `boundary_advance_1023_rar_subfolders_only_empty_chapters_have_no_target`: 空の枝だけなら None、nav 不変。
- `boundary_advance_1023_rar_subfolders_only_hidden_direct_pages_do_not_descend`: 直下画像を一覧フィルタが隠しても降下しない。
- `boundary_advance_1023_rar_subfolders_only_slideshow_waits_for_chapter_preparation`: 全画面待機意図を保持し、索引準備後だけ再生を開始。
- `boundary_advance_1023_rar_subfolders_only_close_consumes_chapter_reopen`: 待機中の true close 後、遅い完了で再表示しない。
- `boundary_advance_1023_rar_preflight_repaint_worker_completion_wakes_without_poll`: 実 preflight worker が App poll・入力なしに ROOT を起こす。
- `boundary_advance_1023_rar_preflight_repaint_folder_scan_completion_wakes_without_poll`: 通常フォルダ scan も同じ完了通知を持つ。

REVISE 対応で追加したテスト（同じファイル）:

- `boundary_advance_1023_rar_subfolders_only_grid_enter_direct_open_keeps_branch_list`: 3 形式で「ページを直接開く」ON の Enter も巻の一覧。
- `boundary_advance_1023_rar_subfolders_only_grid_double_click_keeps_branch_list`: 3 形式 × ON/OFF の実ダブルクリックも巻の一覧。
- `boundary_advance_1023_rar_subfolders_only_direct_hidden_first_chapter_continues_book_dfs`
- `boundary_advance_1023_rar_subfolders_only_cached_hidden_first_chapter_continues_book_dfs`
- `boundary_advance_1023_rar_subfolders_only_zip_hidden_first_chapter_continues_book_dfs`
  （上記 3 件は 01巻の全ページを実際の本の構成で非表示にし、Ctrl+↓ / ホイール / 右側クリックが
  02巻の先頭へ同じように進むことを確認。）

既存の handoff 起床テスト 2 件は backend の repaint callback も受信して、結果 send の直後・
repaint 呼び出し直前という worker の競合で誤って落ちないようにした。期待する起床条件は同じ。
実行 filter は `test(boundary_advance_1023_rar_subfolders_only_) | test(boundary_advance_1023_rar_preflight_repaint_)`。
関連回帰全体は `test(boundary_advance_1023) | test(manual_nav_wrap)`。
今回の cargo / runner / 検証バイナリ生成は依頼に従い未実施。最終確認で master の
`next-release-backlog.md` に §1.1041 が追加済みと分かったため、その節だけ取り込み検証待ちを記録した。
修正後の runner と独立再レビューは未実施。`rustfmt --check`（変更した Rust ファイル、
`skip_children=true`）と `git diff --check` は成功。

## §1.1047 (2026-12-11)

item 1・2 は **実装済み・統括のテストと独立レビュー待ち**（`fix/book-nav-1047`）。
依頼に従い cargo build / check / test / nextest は未実行、確認バイナリも未生成。
整形の cargo fmt だけ実行する。製品バイナリの起動・commit / reset / stash / checkout は行わない。
`cargo fmt --all` と `git diff --check` は成功。コンパイル・テストの成功証拠ではない。
item 3（独立窓の物理 DFS と書庫内 DFS の優先順位）は対象外で、detached の述語・viewport 経路は変更しない。

### item 1: Favsearch の全画面書庫移動

- 原因: サブツリー内の `FolderNavMode::Favsearch` は先に全画面を閉じ、同期 loader の
  `Loaded` 以外で終端していた。書庫の非同期 `Classifying` で全画面再開と queued_steps の意図を失う。
- `apply_folder_nav_result` の既存 `physical_staged` 対象へ、サブツリー内かつ fullscreen の
  Favsearch を加えた。仮想フォルダ / 変換書庫だけを対象とし、同じ
  `PhysicalHistoryDfsContinuation { mode: Favsearch { root, fullscreen: true }, queued_steps, .. }`
  を分類・preflight・変換確認へ渡す。`main_folder_history_available`、snapshot scope、
  open owner の受理条件と、拒否時の clear steps + release lock + 警告も共有する。
  `!hit_image_folder` のサブツリー内の境界ヒントは共通の staged 入口より前で処理する。
- コードで確認した push 経路: `capture_main_list_navigation_read_only` →
  `capture_search_navigation_admission` が active な Favsearch を Descend として捕捉し、
  physical request の `favsearch_origin` へ渡す。採用後の
  `commit_staged_search_navigation_effects` だけが push し、同期 Favsearch 枝の手動 push は通らない。
  変換後も同じ request を引き継ぐ。`chain_folder_nav_if_pending` の次の起点は `nav_stack.last()`。
- 画像フォルダの同期 load + reopen、grid の Favsearch、サブツリー外の Sibling は変更しない。
  同期枝には loader の採用時 push と手動 push が重なるコード上の候補が残る。今回の対象外であり、
  実行による立証はしていない（既存 Back / Sibling の重複を保持する §1.853 D2 の記録も参照）。

### item 2: scope に使えない巻名

- 原因: `find_fullscreen_nav_target_filtered` の branch_only 降下が
  `BookScopeKey::archive(...).ok()?` で終端し、探索済み nav とページを採用しなかった。
- scope の Ok / Err に共通して nav を確定し、`zip_nav_show_current_level(PageContinuation)` を実行する。
  Ok は従来の ArchiveBook target、Err は既存 `zip_nav_dfs_fullscreen` と同じ
  `archive DFS: unsupported book scope` のログを記録し、`find_image` の先頭の可視画像系を
  `FullscreenNavTarget::FirstPage` で返す（初回実装の Page から下記 P2 対応で変更）。
  画像がなければ None。既存 `zip_nav_dfs_fullscreen` 本体は変更しない。
- `src/book_scope.rs::validate_relative_reference` が `:` / NUL、絶対・空・過大参照や
  空 / `.` / `..` component を拒むことを確認した。テスト名は実際に拒まれる `01:巻` を使い、
  scope の Err も明示 assert する。実 Windows フォルダへ展開せず、書庫内の名前として扱う。

簡素化: 新しい待ち状態や復旧経路を作らず、既存の typed continuation / 採用 owner と
§1.1046 の変換モーダルへ統一した。先に全画面を閉じる案は直接 RAR の継続まで失うため採らない。
まれな失敗は既定の割り切り（ログ + 通知）を維持し、新たな回復処理は追加しない。

### 追加テストと引き継ぐ filter

`src/app/tests/manual_nav_wrap.rs` の §1.1041 / §1.1046 の実 worker fixture と
`Section1046FullscreenDriver` を流用した headless 回帰（実行結果は未取得）:

- `boundary_advance_1023_section1047_favsearch_zip_keeps_fullscreen_and_next_origin`
- `boundary_advance_1023_section1047_favsearch_direct_rar_keeps_fullscreen_and_next_origin`
- `boundary_advance_1023_section1047_favsearch_queued_steps_follow_adopted_archive`
- `boundary_advance_1023_section1047_favsearch_confirm_converts_and_next_origin`
- `boundary_advance_1023_section1047_favsearch_cancel_keeps_source_and_unlocks`
- `boundary_advance_1023_section1047_favsearch_image_folder_keeps_sync_reopen`
- `boundary_advance_1023_section1047_branch_only_unsupported_scope_enters_and_advances`

ZIP / 直接 RAR は全画面先頭着地・stack 一度の push・次の Ctrl+↓ の起点を検査し、
queued_steps は既に受理した追加 1 ステップを accumulator に与えて継続先を検査する。
確認付き RAR は実 callback の確認→実変換→先頭着地→次の本、Esc 取消→元の本と stack 保持→
再要求の受理・変換を検査する。通常画像フォルダは DFS 回収直後の同期一覧採用と classifier/preflight 非使用を検査し、
既存の hydration / 構成許可の準備完了後に全画面の先頭着地を検査する。
非対応巻名は literal な `:` を保持する ZIP で 01:巻 の先頭と次の 02巻 の先頭を検査する
（初回の RAR fixture と即時再開の前提は下記の統括テスト結果を受けて訂正）。

統括の nextest 用 filter:

```text
test(boundary_advance_1023_section1047_)
```

既存の §1.1041 / §1.1046 を含む関連回帰:

```text
test(boundary_advance_1023) | test(manual_nav_wrap) | test(section1046_)
```

`htdocs/mimageviewer/manual/` のコンテナ検索・全画面・書庫移動の記述を検索したが、
今回の「お気に入り検索から書庫へ進むと閉じる」という制限の記述は見つからず、マニュアルは変更しない。

### 独立レビュー P2: 非対応巻名への降下後の root 位置の再適用

利用者から受けた独立レビュー（別 GPT-6.1 Sol / xhigh、read-only）は `5fb2a90f7` に対して
**REVISE**。指摘はコード上で真と判定し、修正済み・統括のテストと再レビュー待ち。
今回も cargo build / check / test / nextest は未実行（fmt のみ）。製品起動・commit は行わない。
今回の `cargo fmt --all` と `git diff --check` は成功。修正前後のテスト結果は未取得。

- `open_deferred_fullscreen_after_enumerate` は降下前に `capture_deferred_book_resume` で root の
  保存位置を捕捉する。従来の selector の Err は通常の Page と区別できず、Ok の ArchiveBook だけに
  適用する `DeferredBookResume::First` の設定を通らなかった。最初の解決時に新階層の索引が未準備でも、
  許可待ちの `BookTargetRoute::DeferredBook` が同じ request を再評価すると、保持した
  `Captured { key: LegacyPath, position: page02 }` から外側の位置を再適用できる。
  `BookResumeKey::for_archive` は単一 wrapper を collapse した root も LegacyPath にするので、
  後から第二巻が増えて branch になった書庫でこの保存位置が実際の対象となる。
- 既存 selector 型 `FullscreenNavTarget` に同期の選択結果 `FirstPage(idx)` を加え、
  branch_only の scope Err のみが返す。列挙後の呼び出し元はこれを受けて、Ok と同様に
  既存 request の `resume_to_last_page` を First に更新する。その値が DeferredBook の再評価にも残る。
  同期 reopen は通常の Page と同じページ選択を行う。新しい非同期 continuation 型・pending・bool・Option
  の状態は追加しない。外側の保存位置を削除したり、Resume 設定自体を変更したりしない。
- 同型経路の `zip_nav_dfs_fullscreen` Err → `complete_book_zip_dfs_target` も確認した。
  こちらは `defer_book_composition_zip_dfs_open` が `ZipDfs` / `FirstInBook` を保持し、
  許可待ち後も `complete_book_zip_dfs_target` に戻る。DeferredBook の保存位置の再解決を通らないため、
  同じ欠陥はなく製品コードを変更しない。下記 Ctrl+↑ の帰路でも先頭着地を検査する。

追加回帰（`src/app/tests/manual_nav_wrap.rs`、未実行）:

- `boundary_advance_1023_section1047_unsupported_scope_resume_ctrl_down_and_inner_dfs_start_first`:
  `book_nav_resume = Resume`（続きから）で `01:巻/page02.png` を単一 wrapper の legacy root 位置として
  実 writer に保存し、FIFO 読取で保存を確認する。別の本へ出てから第二巻を追加し、実 Ctrl+↓ で
  非対応名の第一巻の先頭へ、次の Ctrl+↓ で第二巻へ、Ctrl+↑ で非対応名の第一巻の先頭へ戻る。
- `boundary_advance_1023_section1047_unsupported_scope_resume_after_enumerate_starts_first`:
  保存済み fixture に実 BookCompositionService とその process owner を設置し、実 ZIP 列挙 worker と
  `reopen_fullscreen_after_folder_nav_load` を使って `First(Dfs)` / `AwaitingFence` の列挙後再開を通す。
  DeferredBook の Checking と未準備索引を明示検査し、実 worker の許可返信の配送を保留したまま
  実 sidecar の索引を準備する。同じ Checking と非表示を保つことを確認後に返信を配送し、
  再評価・許可完了後の page01 を要求する（60afdebd2 への再レビュー指摘を受けて追加した観測は下記）。
  修正前後の実行は統括へ引き継ぐ。
  物理 staged の Ctrl+↓ は列挙済みツリーを install できるため、それだけではこの経路の回帰にならない。

今回の nextest 用 filter（2件）:

```text
test(boundary_advance_1023_section1047_unsupported_scope_resume_)
```

§1.1047 全体は `test(boundary_advance_1023_section1047_)`。簡素化・まれな失敗の方針と
detached 非変更の範囲は上記を維持する。独立レビュー ACCEPT は未取得。

### 統括の初回テスト結果と fixture の訂正

利用者から受けた統括の実行結果: `5fb2a90f7`（上記 FirstPage 修正前）に対し、
`test(boundary_advance_1023) | test(manual_nav_wrap) | test(section1046_)` は 172 件中 170 成功・2 失敗。
失敗は初回追加の `branch_only_unsupported_scope_enters_and_advances` と
`favsearch_image_folder_keeps_sync_reopen`。FirstPage と `unsupported_scope_resume_*` 2 件はまだ未検証。
下記は source inspection による判定と fixture 修正であり、修正後の実行結果は未取得。

- RAR の `:` 名: Windows の UnRAR `Archive::ConvertFileHeader` はヘッダーを公開する前に
  `:` を `_` へ置換する（`unrar_sys 0.5.8` の `vendor/unrar/arcread.cpp:1421–1427`、
  RAR5 の呼出元は同ファイル 891 行）。Rust wrapper はその `filename_w` を PathBuf にする
  （`crates/unrar-patched/src/open_archive.rs:650`）。mIV の `normalized_entry_name`
  （`src/rar_loader.rs:175`）は区切りの置換だけを行い、列挙・読み出しとも同じ変換済み名前を使う。
  `read_entry_bytes` はこの名前と wanted を照合するため（同 699 行付近）、helper が元名
  `01:巻/page01.png` を要求すると見つからない。製品が列挙する名は `01_巻/page01.png` となり、
  今回検査したい非対応 scope を供給しない。fixture の前提違いと判定した。
  当該回帰は ZIP に統一して、BookScopeKey の Err、全画面先頭着地、次の巻への前進の期待を保持する。
  r2 の resume 2 件も同じ ZIP writer を共有し、RAR は通常名の PNG payload を得るためだけに使う。
  RAR の literal `:` 名がそのまま引けない点は依存先の Windows 名前変換として記録し、製品側は変更しない。
- 通常画像フォルダ: `1b9966568:src/app.rs:68069` の Favsearch 同期枝は、同期の一覧採用後に
  `reopen_fullscreen_after_folder_nav_load` を呼ぶ。同 67460 行の `open_fullscreen_with_adoption` は、
  同 78280 / 78294 行で既存の構成許可または sidecar owner に open を渡し得る。
  そのため、Loaded は即時 `fullscreen_idx = Some(0)` の保証ではない。この二つの owner の実装は
  `1b9966568` → `5fb2a90f7` で変更されていない。今回の境界ヒントは `hit_image_folder = true` なら通らず、
  staged 枝も通常フォルダでは成立しないので、製品の退行ではなくテストの即時性の前提違いと判定した。
  DFS 結果が画像あり・通常フォルダ・事前 scan 済みであること、適用直後の目的地採用と
  classifier/preflight 非使用を明示 assert する。全画面がまだ無い場合は既存 hydration / open permission owner の
  継続を要求し、既存 tick で準備完了後に `fullscreen_idx = Some(0)` と実際の `page.png`、目的地、stack 末尾を
  再確認する。先頭着地の期待は保持し、製品へ待ち・再試行・ガードは追加しない。

今回も cargo は fmt のみ、製品起動・commit は行わない。r2 の製品差分は維持し、
今回追加の製品修正はない。今回の `cargo fmt --all` と `git diff --check` は成功。
統括のテストと独立再レビュー待ち。確認を引き継ぐ filter:

```text
test(boundary_advance_1023_section1047_)
```

関連回帰全体は上記と同じ `test(boundary_advance_1023) | test(manual_nav_wrap) | test(section1046_)`。

### 独立再レビュー P2: 実サービスによる DeferredBook 再評価の回帰

利用者から受けた `60afdebd2` への独立再レビューは **REVISE**。製品の FirstPage / First 保持と
上記 2 件の fixture 訂正は妥当だが、resume 回帰の共通 fixture は service が None で、
許可待ちを迂回して sidecar の固定 index で再開していた。従来の「再評価を覆う」という記録は不十分だった。
以下はテストだけの修正済み・統括のテストと再レビュー待ち。cargo は fmt のみで、
修正前・修正後・FirstPage を Page に戻す mutation の実行結果は未取得。製品コード・detached は変更しない。

- `section1047_scope_rejected_saved_root_fixture` は §1.1041 の
  `rar_boundary_hidden_first_chapter` と同じ `BookCompositionService::spawn_at` /
  `install_book_composition_runtime` を使う。process owner を返し、2 件のテスト終了まで保持する。
  続きから設定、単一 wrapper の page02 を実 writer で保存してから第二巻を追加する手順は維持する。
- `src/app/tests/manual_nav_wrap_book.rs`（既存の permission module 配下のテスト）へ
  `section1047_complete_deferred_book_after_index_for_test` を追加した。private な許可状態の観測と、
  同ファイルの既存 `hold_current_completion` による実 worker 返信の受信・配送保留を共用する。
  新しい製品状態・fake な許可結果・時間依存の sleep は追加しない。
- 列挙後再開の回帰は次の順序を assert する。
  1. 実 worker と owner を進め、索引未準備の新階層で `Checking` / `DeferredBook` / 初期 target index 0 を観測する。
     保存済み root identity はまだ `Restored(1)` に解決できず、fullscreen は未表示である。
  2. 実許可返信を受信して配送だけを保留し、空 poll 後も同じ Checking / OpenIntent を保持する。
  3. permission を進めずに実 sidecar の索引準備を終える。root の保存位置が今度は `Restored(1)` に解決でき、
     同じ Checking が残り、fullscreen が未表示であることを検査する。固定 index の迂回再開はここで失敗する。
  4. 実返信を配送して許可 poll を行い、必要な追加の実許可 episode も完了させる。
     Checking → 再評価後の Idle / 表示済みを検査し、呼出元は最終 `Some(0)` / `01:巻/page01.png` を要求する。

修正前で落ちるコード上の根拠: selector の FirstPage を Page に戻すと、
`open_deferred_fullscreen_after_enumerate` の First 設定を通らず、同じ DeferredBook に
`Captured(root/page02)` が残る。最初は空の索引なので先頭 index 0 を候補にするが、上記 3 の後に
`poll_book_presentation_permission` → `resume_qualified_book_target` → DeferredBook の再評価へ戻ると、
`resolve_captured_book_resume` が `Restored(1)` を返し page02 を再候補にする。テストは先頭指定の
早期 assert で止めず、その追加の実許可 episode を完了させるため、最終の `Some(0)` 期待が
`Some(1)` によって失敗する経路となる。これは source inspection による根拠であり、mutation 実行成功の記録ではない。

テスト名は変更しない。確認を引き継ぐ filter（2 件）:

```text
test(boundary_advance_1023_section1047_unsupported_scope_resume_)
```

§1.1047 全体は `test(boundary_advance_1023_section1047_)`。
今回の `cargo fmt --all -- --check` と `git diff --check` は成功。独立レビュー ACCEPT は未取得。

## §1.1062 PDF の種類の証明と Collection の sidecar 待機（2026-12-12）

状態: **r3 EPUB を従来入口へ戻す修正済み、設計担当の共有 runner 検証と独立再レビュー待ち**。
r1 は `e6e4d07b2` として commit / cargo fmt 済み（設計担当）。独立レビューは P1/P2 なし、
構造的修正に AGREE、EPUB 残件説明の P3 で REVISE（統括から受領）。r2 は `870bdb432` として
commit / cargo fmt 済み（設計担当）。r2 の関連 307 件は設計担当の共有 runner で 305 成功・EPUB 2 件失敗。
PDF 3 件・Collection 4 件・source_kind / folder_tree の関連回帰は成功。r3 の実行結果は未取得。
ブランチ `fix/detached-pdf-nav-close`。今回 cargo は check / build / test / fmt を含め一切実行しない。
製品起動・vendor 変更・commit / stash / reset / checkout も行わない。以下はコードの確認と
実装担当が未実行の回帰テストの記録であり、修正後の実機結果ではない。

### 件 1: 独立 detached の物理移動で PDF の全画面継続を失う

- 経路: `spawn_folder_nav` → DFS worker の `resolve_folder_nav_landing` →
  `FolderNavRoute::Detached` / `NativeZipPdf` → `load_folder_nav_target_with_search_origin`。
  従来この枝は `load_folder_with_scan_owned_outcome` に種類を渡さなかった。
  `follow_document_reading_direction = true` かつ本ごとの binding / direction の保存なしでは
  placeholder 不可のため `prepare_pdf_open_source_kind(None)` が `UnclassifiedPdf` を返す。
  `Classifying` を受けた Fullscreen 枝は再開を保持せず lock / holdover を解放する。
  分類後に通常 PDF 列挙が完了しても全画面の要求がなく、`keep_alive_cleanup` が session を終える。
- 修正: worker の既存 stat を肯定的な metadata 証明へ揃え、landing の
  `FolderNavSourceKind::{Directory, File}` に保存する。`NativeZipPdf` の名前だけで File としない。
  EPUB 以外の読込は FullFeature と同じ種類付き入口へ渡す。pre_scan / 採用済み Directory の優先は維持。
  ファイルの存在・種類を証明できない場合は landing を発行しない。
- 修正後も方向の取得自体は必要で、既存 PDF 列挙が受け持つ。分類待ちを保つ新状態は足さず、
  不要な種類の再分類を除く。全画面は既存 `DeferredFsReopen` で同じ window / context に再開する。

### 件 2: CollectionNavigation の sidecar 待ちが全画面判定から漏れる

- **指摘はコード上で真**。`PreparedCollectionPhysicalNavigation::install` が旧全画面を閉じ、
  `commit_physical_history_transition` の採用処理が owner を
  `MainListAfterHydration::CollectionNavigation` として sidecar に渡す。
  ZIP の first-display は `Zip` であり `ArchiveBook` ではない。従来の
  `SidecarLoadContinuation::fullscreen_reopen_pending` は CollectionNavigation を数えなかった。
- `finish` の再開対象は **OuterFullscreen / Slideshow** (outer の値によらない)。
  PDF は既存の列挙後再開に任せる。OuterGrid / Manual / 各 EOF 継続は、この owner の finish では
  全画面を再開しない。lock 所有の条件 (outer slideshow のみ) を再開条件として代用しない。
- この再開条件を `PreparedCollectionPhysicalNavigation::reopens_fullscreen` に集約し、
  finish / PDF defer / sidecar 待機が共用する。既存の context / source / generation / cancel の照合は維持。
  true close は既存 `cancel_sidecar_restore_fullscreen_reopen` が同じ判定を用いて継続を消費する。

簡素化: 新 modal / pending / detached bool / viewport 経路は追加せず、既存要求が持つ事実だけを渡す。
PDF を分類後に全画面へ戻す新 owner を足すより、確定済みの種類を失わない方が小さく正しい。
Collection も既存継続と完了条件を共用し、別の寿命状態を作らない。まれな失敗は既定の割り切り
(ログ + 通知) で、新しい回復処理は追加しない。
detached の触れた範囲と構造的修正の理由は `detached-rework-plan.md` §11 に記録。
r3 (`f25d15365`) の独立再レビュー (Codex Sol xhigh) は ACCEPT、構造的修正に AGREE。設計担当 (ClaudeCode) も同意する。
master `8d0af8a6a` 取り込み後、下の filter を含む関連 nextest 711 件が成功した (設計担当の共有 runner、--features test-script、2026-12-12)。

### 回帰テストと引き継ぎ

r1 追加 9 件 (全名、実装担当は未実行):

- `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1062_detached_pdf_direction_without_saved_state`
- `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1062_detached_pdf_saved_or_direction_disabled`
- `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1062_detached_pdf_spread_continues_across_books`
- `app::collection_navigation::archive_dialog_1046_tests::section1062_collection_archive_hydration_keeps_fullscreen_and_holdover`
- `app::collection_navigation::archive_dialog_1046_tests::section1062_collection_archive_hydration_keeps_linked_f12`
- `app::collection_navigation::archive_dialog_1046_tests::section1062_collection_archive_hydration_resumes_slideshow`
- `app::collection_navigation::archive_dialog_1046_tests::section1062_collection_archive_hydration_true_close_consumes_reopen`
- `app::tests::source_kind_open_418::section1062_detached_landing_prescan_directory_overrides_older_file_proof`
- `folder_tree::file_type_visibility_navigation_tests::section1062_native_landing_requires_positive_file_evidence`

更新した既存テスト:

- `app::tests::test_script_counts_detached_proven_folder_nav_start_once_through_completion`:
  手組み landing に File の証明を明示 (既存期待は維持)。
- `folder_tree::file_type_visibility_navigation_tests::visibility_landing_preserves_a_real_directory_with_archive_suffix`:
  Directory 証明の assert を追加。

PDF は §1.1041 の独立窓 fixture と `TestPdfEnumeratePool` を再利用する。先頭から実ホイールで
1 ページずつ (見開きでは 1 表示単位ずつ) 末尾に達し、境界ホイールまたは Ctrl+↓ で B、さらに C へ進む。
`rar_boundary_ready_unit` は表示済み通知と texture seed を共用し、見開きを単ページへ変更しない。
各 PDF の列挙返信を保持した状態で、実 keep-alive の headless child callback が旧 texture を描き、
hide せず lock / holdover を保ち、同一窓・context が生存することを検査する。
完了後は先頭の PdfPage、mode、窓・context、main / sibling snapshot の不変を要求する。
保存あり／follow=false も同じ着地。種類の proof は metadata で検証し、拡張子だけの不在パスを拒否する。
古い File 観測の後で Directory の pre_scan が到着した場合も通常画像一覧になることを検査する。

Collection は既存 `collection_archive(Confirm, false, false)` の実 actor / 変換 / preflight を流用し、
採用までだけ進めて sidecar の返信配送を保留する。`FirstDisplayAction::Zip` と型付き Collection owner を要求し、
全画面待機・lock・旧 texture の child 描画を検査する。同じ owner の action をテスト内だけ OuterGrid に
置き換えた場合は待機しないことも検査し、サービス再開前に元に戻す。main / linked F12 / slideshow の完了再開と、
true close 後は hydration が完了しても全画面を再開しないことを検査する。

修正前に落ちる理由 (source inspection、mutation 実行は設計担当へ引継ぎ):

- 件 1 の follow=true / 保存なしは、DFS 結果採用直後の「分類 owner なし」の assert が失敗する。
  続く PDF 列挙 owner / DeferredFsReopen / lock の assert も成立しない。File 証明の受渡しだけを外せば
  同じ経路に戻るため、fixture の終端だけが成功しても取りこぼさない。
- 件 2 は Collection の採用直後に ZIP と CollectionNavigation を持つが、従来述語は false。
  `assert_navigation_hydration_viewport_for_test` の最初の待機 assert が失敗する。
  holdover の存在だけを期待するテストではなく、実 keep-alive による hide / session 終了も検査する。

設計担当の nextest filter (今回追加分):

```text
test(section1062_)
```

既存の関連回帰を含める場合:

```text
test(boundary_advance_1023) | test(manual_nav_wrap) | test(section1046_) | test(section1062_) | test(source_kind_open_418) | test(navigation_fullscreen_hydration) | test(staged_fullscreen_hydration) | test(visibility_landing_preserves_a_real_directory_with_archive_suffix) | test(test_script_counts_detached_proven_folder_nav_start_once_through_completion)
```

コンパイル・テスト・確認ビルド・実機は実装担当では未確認。r3 の整形は未実施。公開の操作・設定・表示仕様は追加しておらず、
マニュアルと CHANGELOG は変更しない。

### r3: EPUB は従来入口へ戻し、§1.1064 に引き継ぐ

r2 の「EPUB も全画面へ正しく戻る」というコード追跡の結論を撤回する。
設計担当の共有 runner の結果は関連 307 件中 305 成功・2 失敗（r2 コード）。失敗は
`boundary_advance_1023_section1062_detached_epub_cached_keeps_context_and_fullscreen` の
keep-alive adapter 内 `fs_nav_deferred_reopen_wait_active()` が false、
`boundary_advance_1023_section1062_detached_epub_uncached_converts_and_reopens_same_context` の
`EPUB conversion admission did not complete`（30 秒）。Ignore の回帰は成功。

**EPUB は今回の範囲外で §1.1064 へ戻す**。`load_folder_nav_target_with_search_origin` の
Detached / Folder | NativeZipPdf は、既存の拡張子 helper `path_extension_lower` が epub を返す場合に
r1 以前の `load_folder_with_scan_owned_outcome` を呼び、landing の File 証明を渡さない。
従来の generic `path_needs_open_classification` を通す。EPUB 名の実ディレクトリと pre_scan も
従来入口の Directory 優先を保つ。PDF / ZIP 等は r1 の種類付き入口のままで、Collection 修正も維持する。
これは統括の公開前の方針による対象範囲の限定であり、EPUB の成功や窓の終了を新たな仕様として保証しない。

§1.1064 への引継ぎ: **r2 で File 証明を EPUB に渡した場合、cached でも全画面の待機が切れ、uncached も変換受付待ちでタイムアウトした（設計担当の共有 runner、上記 2 件）ため、種類分類を飛ばすだけでは解消したと扱えない**。
原因の追究は r3 では行わず、分類 owner に型付きの全画面移動意図を持たせる設計を §1.1064 で行う。
隠し属性の画像だけのフォルダ・RAR fallback 等も同項の残件。このブランチに §1.1064〜§1.1067 の見出しは追加しない。

r3 のテスト整理（すべて `app::tests` 配下、r3 は未実行）:

- 削除: `manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1062_detached_epub_cached_keeps_context_and_fullscreen`
- 削除: `manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1062_detached_epub_uncached_converts_and_reopens_same_context`
- 維持: `manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1062_detached_epub_ignore_skips_cached_and_uncached`
- 追加: `source_kind_open_418::section1062_detached_epub_landing_keeps_original_source_classification`

追加回帰は実ファイルから File 証明付き landing を作り、Detached の handler へ渡しても
`Classifying` / `DirectScan::Physical` の種類分類 owner が作られ、PDF 列挙・変換を開始しないことを要求する。
小文字 / 大文字 EPUB、Ask / Convert、方向追従 ON/OFF を覆う。窓が閉じることは assert しない。
Ignore は B.epub を飛ばして C.pdf へ着地するため従来入口への切替に影響されず、cached / uncached を維持する。
実変換を行う回帰を削除したため、未使用になる `epub_convert::worker_test_support` とその dispatch、
未変換の fixture / dialog adapter を削除。keep-alive adapter は r1 の厳密な待機 assert のまま。
既存 PDF 3 件と Collection 4 件の期待は維持する。

設計担当の nextest filter は既存の `test(section1062_)` で追加・維持分を含む。

r3 は cargo (fmt 含む)・ビルド・テスト・実機未実施、git の書き込み・vendor 変更・exe 起動なし。

## §1.1064 A 独立 detached の EPUB 物理移動の成功経路（2026-12-13）

状態: **A をブランチ `fix/book-nav-1064` で実装 (`92f288826`)。設計担当の共有 runner で関連 502 件成功、独立実装レビュー ACCEPT (構造的修正に AGREE、`detached-rework-plan.md` §11)**。確認ダイアログの出る窓は v6.1 と同じ独立窓 (レビュー担当のコード読み)。利用者の実機確認待ち。
ビルドとテストは設計担当が共有 runner で行う。実装担当は cargo（fmt を含む）、製品起動、
commit / stash / reset / checkout、vendor 変更を行わない。変更した Rust ファイルだけは cargo を介さない
rustfmt（skip_children=true）で整形した。これは実行時の成功記録ではない。

### 経路・根本原因・所有の引き渡し

独立物理 context の `spawn_folder_nav` → DFS の `FolderNavSourceKind` →
`apply_folder_nav_result` → `load_folder_nav_target_with_search_origin` の Detached /
Folder | NativeZipPdf が対象。境界送り、Ctrl+↑↓、前後のフォルダ、SlideshowNext がこの入口を共有する。
§1.1062 r3 の EPUB 特例だけが種類証明を捨てて未分類入口へ戻し、`Classifying` を返す。
全画面側はその分類要求へ継続を渡さず lock を解放するため、後の通常列挙には全画面の再開意図がない。
分類・列挙自体は生存要求になるが、最後の keep-alive cleanup で窓が閉じる、というのがコード上の経路である。

この特例を削除し、EPUB も PDF / ZIP と同じ分類済み入口へ渡す。
種類の優先順位は **pre_scan → 採用済み Directory → DFS の肯定的な種類証明** のまま。
拡張子から File を推測せず、`.epub` / `.EPUB` 名の実ディレクトリも Directory のまま扱う。
main / 連動 F12 の physical-history、EPUB の論理パス、方向取得、Ask / Convert / Ignore の規則は変更しない。

成功時の所有は既存の連鎖を使う。

```text
DFS File 証明 → 分類済みロード → PDF 列挙 + fs_nav_after_pdf_enumerate
  ├─ 変換済み → 列挙採用・hydration → 同じ window / context の全画面
  └─ NotConverted → epub_convert.deferred_fullscreen → Ask / Convert
       → 変換成功 → fs_nav_after_pdf_enumerate → 再列挙・hydration → 同じ全画面
```

予約を保持する間は既存の lock / holdover / keep-alive 照会を使い、表示完了がその所有を終える。
Ask 取消・変換取消は `finish_epub_convert`、true close は
`finish_fullscreen_navigation_for_true_close` / `retire_viewer_reopen_requests` に任せる。
新しい分類継続・pending・detached フラグ・延命条件・rollback は足さない。
簡素化として不要な非同期分類そのものを除き、既存の変換 modal を再利用する。
まれな I/O 失敗には既存の通知・終了を使い、回復機構は追加しない。

### §1.1062 r3 テストの更新を認めた理由（設計担当の判断、統括が承認）

`app::tests::source_kind_open_418::section1062_detached_epub_landing_keeps_original_source_classification`
は、r2 で File 証明を渡した際の 2 件の失敗を受け、EPUB を従来入口へ残す暫定の特例を固定するために追加された。
固定していたのは途中の `Classifying` / 分類予約 / 列挙未開始で、その先の利用者に見える結果は
§1.1064 の不具合（独立窓が閉じる）そのもの。守るべき出荷済み機能ではない。
A は統括が割り当てたこの不具合の修正であり、Ask の確認・Convert・右開きの扱いは既存 EPUB owner の連鎖で残る。
実装担当はこの衝突を編集前に報告して停止し、設計担当による期待値更新の許可を受けて再開した。
同じ入力の `book.epub` / `book.EPUB` × Ask / Convert × 方向追従 OFF / ON は維持し、
下記 `section1064_detached_epub_landing_uses_dfs_file_proof` に改名して列挙 owner への引き渡しを要求する。
Ignore、確認の描画先、main / 連動 F12 など、ほかの出荷済み挙動の期待値は変更しない。

旧 cached テスト失敗については、§1.1067 後の scoped pin 優先のテスト入口が成立条件になる。
旧 uncached fixture は NotConverted 注入前に scoped な読取先が無く、同じ入口を保証していなかった。
今回の fixture は初めに pin と生成 PDF 用 pool を用意し、実列挙 job の結果として NotConverted を返す。
本番の成功を再実行で確認した説明ではなく、旧 fixture の不足を除くための設計上の整理である。

### 追加・更新した回帰テスト（全名、未実行）

- 更新・改名: `app::tests::source_kind_open_418::section1064_detached_epub_landing_uses_dfs_file_proof`
- 追加: `app::tests::source_kind_open_418::section1064_detached_epub_named_directory_keeps_directory_proof`
- 追加: `app::tests::manual_nav_wrap::rar_boundary_tests::epub_navigation_1064::section1064_detached_epub_cached_lands_in_same_window`
- 追加: `app::tests::manual_nav_wrap::rar_boundary_tests::epub_navigation_1064::section1064_detached_epub_ask_convert_lands_in_same_window`
- 追加: `app::tests::manual_nav_wrap::rar_boundary_tests::epub_navigation_1064::section1064_detached_epub_direction_and_saved_spread_survive_landing`
- 追加: `app::tests::manual_nav_wrap::rar_boundary_tests::epub_navigation_1064::section1064_detached_epub_cancel_releases_only_its_context`
- 追加: `app::tests::manual_nav_wrap::rar_boundary_tests::epub_navigation_1064::section1064_detached_epub_true_close_rejects_late_completions`

handler fixture は main とは別の独立物理 context で A の先頭から実 wheel で最後の表示単位へ進め、
境界 wheel / Ctrl+↓ で EPUB B に移る。cached / Ask / Convert、R2L 文書、方向追従 OFF、保存済み見開きを覆う。
列挙・確認・変換・再列挙の各待機で実 headless keep-alive child callback に旧 texture を描かせ、
lock / holdover / 同じ再開要求を検査する。成功時は同じ window / context の B の先頭と表示後の解放まで要求する。
取消は実 dialog の Escape、Ask の確定は Enter を使う。確認・変換 worker の境界だけを
path ごとの `cfg(test)` scoped worker に置き換え、実 converter や PDFium の子プロセスは使わない。
main / sibling に非 modal の列挙再開予約と lock を置き、items / generation / selected / fullscreen /
予約 / lock / binding の不変を検査する（別窓に EPUB modal を置くと正しく全窓の入力を止めるため使わない）。
取消後は実 keep-alive cleanup を通して解放だけを要求し、窓の閉鎖や旧ページへの復帰は期待値にしない。
列挙待ち・変換待ち・再列挙待ちの true close 後に遅延完了を返しても、全画面を再開しないことを要求する。

修正前に落ちる理由（コード読み。特例を戻す mutation 実行は設計担当へ引き渡す）:

- `...uses_dfs_file_proof`: r3 では `Loaded` ではなく `Classifying` を返し、分類なし・列挙 owner の期待を満たさない。
- `...cached_lands_in_same_window`: DFS 採用直後に分類が生成されるため、最初の分類なし assert が失敗する。
- `...ask_convert_lands_in_same_window`: 同じ assert が失敗し、列挙予約から変換・再列挙への引き渡しへ到達しない。
- `...direction_and_saved_spread_survive_landing`: 方向追従や保存状態にかかわらず EPUB 特例が先に種類証明を捨てるため、同じ assert が失敗する。
- `...cancel_releases_only_its_context`: 同じ入口で失敗し、全画面再開予約を持つ変換取消の前提が成立しない。
- `...true_close_rejects_late_completions`: 同じ入口で失敗し、各待機 owner に再開予約を持たせた true close の前提が成立しない。
- `...named_directory_keeps_directory_proof`: 既存挙動の保護。修正前も成功することを期待し、EPUB 不具合の mutation 検出役にはしない。

### 呼び出し元から選んだ既存関連回帰（期待値変更なし、全名）

`apply_folder_nav_result` の Fullscreen / SiblingFullscreen / SlideshowNext / Grid、
FullFeature の内側コンテナ入口を追い、同じ分類済みロード・列挙・EPUB modal・再開・取消・true close を使うテストを選んだ。

- `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1062_detached_pdf_direction_without_saved_state`
- `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1062_detached_pdf_saved_or_direction_disabled`
- `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1062_detached_pdf_spread_continues_across_books`
- `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1062_detached_epub_ignore_skips_cached_and_uncached`
- `app::tests::source_kind_open_418::section1062_detached_landing_prescan_directory_overrides_older_file_proof`
- `app::tests::source_kind_open_418::extension_named_directory_proof_wins_on_document_open_418`
- `app::tests::test_script_counts_detached_proven_folder_nav_start_once_through_completion`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_cached_epub_common_and_legacy_keep_holdover`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_legacy_epub_conversion_transfers_reopen_to_enumeration`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_epub_cancel_and_error_close_release_lock`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_epub_reopen_query_tracks_context_owner_and_true_close`
- `app::collection_navigation::archive_dialog_1046_tests::section1062_collection_archive_hydration_keeps_linked_f12`
- `app::tests::startup_open_path_resolve_tests::detached_epub_conversion_is_serviced_in_active_viewport`
- `app::tests::phase_c_folder_nav_history_tests::staged_epub_ask_stale_error_and_cancel_keep_old_location`
- `app::tests::phase_c_folder_nav_history_tests::staged_epub_publication_resumes_same_request_and_adopts_once`
- `app::tests::phase_c_folder_nav_history_tests::staged_epub_ignore_retires_only_request_and_convert_policy_has_typed_child`
- `ui_dialogs::epub_convert::tests::every_conversion_phase_keeps_visible_modal_in_ask_and_convert_modes`
- `ui_dialogs::epub_convert::tests::fake_worker_publication_reopens_logical_epub_with_same_owner`
- `ui_dialogs::epub_convert::tests::epub_do_not_ask_again_changes_only_epub_policy`

設計担当の焦点 nextest filter: `test(section1064_)`。
既存関連回帰を含める filter（Windows / lib、test-script 有効。実行は設計担当）:

```text
test(section1064_) | test(manual_nav_wrap) | test(source_kind_open_418) | test(section1067_) | test(section1062_collection_archive_) | test(test_script_counts_detached_proven_folder_nav_start_once_through_completion) | test(detached_epub_conversion_is_serviced_in_active_viewport) | test(staged_epub_) | test(ui_dialogs::epub_convert::tests::)
```

### 範囲外・未確認

1. **未変換 EPUB の確認・変換中の取消の帰着先**: 予約と lock は解放されるが、移動時点で旧全画面を閉じている。
   取消後に旧ページへ戻らず、keep-alive cleanup で独立窓が閉じ得る。修正前は成功時も閉じており、
   A では成功時の修正に限る。取消の帰着先は次の版で設計する。閉窓をテストで固定しない。
2. **隠し属性の画像だけのフォルダ（+ RAR）**: 独立の実 DFS は DetachedReadable で RAR を列挙から除き、
   隠し画像も除くため、分類継続の欠落ではなく表示対象が空の着地から閉じる経路。次の版で設計し直す。
3. **B（context 所有の分類継続）**: 次の版で再設計する。設計レビューの P1 である
   書庫処理への引き渡し後に context が失われる問題も含め、A には混ぜない。

初期 pin なしの背景 admission は今回の lib fixture では検査しない。現在の非同期入口は process-global の
`EPUB_GATE` を確認し、resolver は `data_dir::get()` と実キャッシュを使う。fixture だけの pin なし起動には
起動 gate / データ場所の別の注入境界が必要で、既存 scoped pin だけでは本番の背景 admission を通せない。
本番コードの変更範囲を広げず、未実施として引き渡す。実 converter / PDFium、OS の窓維持も未確認。
検証ビルドは cargo 禁止により作成しない。独立実装レビューによる構造的修正への合意は未受領。
静的確認: 変更した Rust 4 ファイルの直接の `rustfmt --check`（skip_children=true）と
`git diff --check` は成功。上記の現行テスト全名 26 件について関数宣言の存在を照合した。
型検査・テスト実行・修正前 mutation の実行結果ではない。

## §1.1067 Collection 外側移動の PDF / EPUB 再開所有（2026-12-13）

状態: **ブランチ fix/book-nav-1064 で r4 実装 (`c871f9d58`)、独立再レビュー r2 ACCEPT**。利用者の実機確認待ち。
以下はコード追跡と未実行の回帰テストの記録。cargo（check / build / test / fmt を含む）、
製品 exe、commit / stash / reset / checkout は実行していない。変更した Rust ファイルだけは
cargo を介さない rustfmt で整形した。ビルド・テスト・実機の成功やレビュー受領を表す記録ではない。

### 経路と所有の修正

- 対象は `CollectionNavigationAction::OuterFullscreen` / `Slideshow` から
  `CollectionResolvedKind::Pdf`（EPUB を含む）を採用する経路。
  `PreparedCollectionPhysicalNavigation::finish`、`common_outer` の準備済み物理採用、
  main の history owner を持たない従来経路が、予約を置いた後にも lock / holdover を解放していた。
- `CollectionNavigationAction::reopens_fullscreen` / `defers_pdf_fullscreen` と
  `App::collection_pdf_fullscreen_reopen` に条件・予約の構築を集約した。
  `finish_collection_fullscreen_navigation` はローカルな `CollectionFullscreenCompletion` で
  Reopened / Deferred / Finished を区別する。解放は Finished の一か所だけ。
  これはその呼出し内の結果であり、App / request / context に寿命の状態を追加しない。
- `Loaded` の PDF は既存の列挙・first-display に再開を引き渡し済みなので、Collection の finish は解放しない。
  予約が同じ採用処理の first-display で消費済みでも、slot が空という理由では解放しない。
  `ConversionDialogOpened` は EPUB の `deferred_fullscreen` または既存の archive attach 成功が引き継ぎの証拠。
  Ignored / Refused / 予約の取り付け失敗だけは Collection が解放する。
- 追加のコード確認: 従来経路の `PdfPages` は `load_pdf_as_folder_prepared` 内で列挙成功の tail まで同期で終える。
  呼出し後に `fs_nav_after_pdf_enumerate` を置くだけでは次の列挙 consumer がいない。
  この経路は Collection の source-open を確定した後、準備済みの再開要求を既存
  `complete_deferred_book_composition_open` → `open_deferred_fullscreen_after_enumerate` →
  `handle_deferred_fs_open_outcome` へ直接渡す。未確定の Collection location で先に再開せず、
  新しい bool / pending / completion worker や回復処理も作らない。
- 独立 `CollectionRoot` は `main_folder_history_available` が false で `request.navigation` を持たず、
  従来経路を通る。PDF とキャッシュ済み EPUB は同じ引き渡し契約になる。
  回帰 fixture は実際の独立 context の PDF を対象とし、main と sibling の items / generation /
  selected / fullscreen / lock、window binding の不変を確認する。

簡素化: 既存の変換 modal と列挙・hydration owner をそのまま利用する。新 modal、取消待ち、
rollback、retry、寿命フラグ、viewport 判定は不要。まれな I/O 失敗は既存の通知・終了に任せる。

### 既存の終わりの経路のコード追跡（実行時の確認ではない）

- 列挙成功: `src/app.rs:47103` の予約消費から `open_deferred_fullscreen_after_enumerate`
  (`46396`) / `handle_deferred_fs_open_outcome` (`46705`) へ収束する。
  Opened / WaitingComposition は表示 owner を保持し、表示素材が揃うと
  `src/ui_fullscreen.rs:15775` の `poll_fs_nav_lock` が解放する。
  NoPlayableItem は `finish_visible_container_fs_nav_failed` (`14821`) で終了する。
- 列挙取消・切断・Interrupted・通常エラー: `src/app.rs:47145` 以降の `poll_pdf_enumerate` は
  予約を破棄し、`finish_visible_container_fs_nav_failed` へ渡す（`47164`, `47184`, `47224`, `47382`）。
  Collection だけを早期 return させる分岐はない。
- PDF パスワード: `prepare_deferred_reopen_for_pdf_password_prompt` (`src/app.rs:47407`) は
  `preserve_after_password_prompt=false` の Collection 予約を破棄して lock を解放する。
  明示 open 用の保存契約を変更しない。取消は `finish_pdf_password_request_in_mounted_context`
  (`47643`) へ収束し、型付きの未採用 preflight は既存 request owner が取消を受ける。
- EPUB 変換成功: `src/ui_dialogs/epub_convert.rs::finish_epub_conversion_open` は Direct の
  再列挙成功時に `deferred_fullscreen` を `fs_nav_after_pdf_enumerate` へ移し、再 open 不成立なら解放する。
  StagedHistory は `src/app.rs:45544` の `complete_staged_history_epub_conversion` から
  同じ型付き physical request の再 preflight / 採用へ進む。
- EPUB の取消・置換・park: 同ファイル `finish_epub_convert` は Direct の予約を消費して解放する。
  StagedHistory は `abort_staged_history_epub_conversion` (`src/app.rs:45507`) →
  `release_failed_physical_navigation_lock` (`39990`) が context / generation / request を照合して解放する。
  変換失敗は既存の Error modal に留まる間はその owner が保持し、画面を閉じると同じ Abort に入る。
  失敗を受信した瞬間に modal を閉じたり新しい回復を足したりしない。
- 別の移動への置換: `src/app/collection_navigation.rs::enqueue_collection_navigation` は
  古い main / physical request を退役してから新しい lock を取得する。
  `src/app.rs:39979` の `replace_history_navigation_transition` と `39990` は旧 owner だけを解放する。
  採用後の列挙 owner は既存の `retire_superseded_required_fullscreen_async_request`
  (`src/app/snapshot_ops.rs:2921`) で受信口・予約を退役する。継続する移動は次の表示 owner が holdover を所有する。
- 全画面終了: `src/app/snapshot_ops.rs:2944` の `finish_fullscreen_navigation_for_true_close` が
  sidecar / 列挙 / book / conversion の再開要求を退役し、ViewerExited で lock / holdover を解放する。
  窓の終了も `src/app.rs:89779` の `close_fullscreen_to_completion` を経由する。
  context の park / drop は `src/app/viewer_context_registry.rs:4210` の既存背景処理終了と
  bundle-owned な `fs_nav_after_pdf_enumerate` / `fs_nav_locked_gen` / `fs_holdover_tex` の退役で、兄弟を消去しない。

### 回帰テストと設計担当への引き渡し

追加テスト全名（Windows の headless lib テスト。初回 runner の結果と今回差分の未検証範囲は下の r2 を参照）:

- `app::collection_navigation::pdf_navigation_1067_tests::section1067_common_pdf_outer_fullscreen_keeps_holdover`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_common_pdf_slideshow_keeps_holdover`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_legacy_pdf_outer_fullscreen_keeps_holdover`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_legacy_pdf_slideshow_keeps_holdover`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_cached_epub_common_and_legacy_keep_holdover`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_typed_epub_outer_fullscreen_keeps_holdover_after_hydration`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_typed_epub_slideshow_keeps_holdover_after_hydration`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_legacy_epub_conversion_transfers_reopen_to_enumeration`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_epub_cancel_and_error_close_release_lock`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_legacy_epub_enumerate_failure_releases_lock`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_pdf_true_close_consumes_reopen`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_collection_root_pdf_uses_legacy_owner_and_preserves_other_contexts`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_pdf_reservation_password_prompt_and_cancel_release_lock`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_unaccepted_or_unattached_reopen_releases_lock`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_epub_reopen_query_tracks_context_owner_and_true_close`
- `pdf_loader::tests::section1067_async_epub_test_pin_preserves_generation_and_errors`

PDF preflight の返信保留、採用直後、hydration 中の複数 frame、完了後で lock / holdover / 再開を確認する。
keep-alive の既存 headless child callback も利用する。新しい画像を seed した後は、実表示の
Ready → Presenting → observed-page の既存通知を進めて lock 解放を要求する。
EPUB は実 Collection actor と実 preflight を通し、既存 `TestPdfEnumeratePool`、test pin、
変換 worker の確認・公開・エラーの返信だけを制御する。確認画面の Cancel と Error 画面の終了を区別する。
従来経路は native worker 境界で `request.navigation` だけを外して main 上でも通し、
独立 CollectionRoot の fixture ではその分岐が自然に選ばれることも要求する。
パスワードと予約取り付け失敗の二件は既存 consumer / 共通 finish の補助状態遷移テストであり、
Collection 全入口の end-to-end 再現とは区別する。兄弟窓の snapshot は handler の fixture 各件で検査する。

修正前に落ちる理由（コード読み、mutation 実行は設計担当へ引き渡す）:

- Common / 従来 / cached EPUB は採用直後に従来の else の `release_fs_nav_lock` が走るため、
  最初の `fs_nav_is_locked()` / 旧 texture の assert が失敗する。
- 型付き EPUB は採用前の確認を通っても、first-display の後の `PreparedCollectionPhysicalNavigation::finish`
  が解放するため、hydration 完了後・新 PDF の素材がまだない段階の lock / 旧 texture の assert が失敗する。
- 従来 PdfPages の予約を呼出し後の slot へ戻すだけでは consumer がなく、完了再開の assert に到達しない。
  回帰は待機だけでなく PDF の論理パス・先頭ページ・slideshow 再開・表示後の解放まで要求する。

設計担当が流す nextest filter:

```text
test(section1067_)
```

関連回帰を含める場合:

```text
test(section1067_) | test(section1062_) | test(section1046_) | test(navigation_preflight_) | test(navigation_fullscreen_hydration) | test(staged_fullscreen_hydration) | test(source_kind_open_418) | test(archive_convert_deferred_fullscreen) | test(startup_notices) | test(folder_pane_reclick)
```

範囲外 / 未確認: §1.1065（独立 CollectionRoot の未変換 EPUB 確認の所有）、
F12 / detached の viewport 判定や geometry、公開の操作・設定・UI 文言の追加、保存 DB の変更。
実 converter / PDFium、保存済みの読書位置での実機着地、実 OS 窓の終了・置換はコード追跡までで、
今回の r2 差分の fixture の実行結果はまだない。確認ビルドは cargo 禁止のため作成していない。
CHANGELOG・公開マニュアルは変更しない。独立レビューは別の担当が行う。

### r2: EPUB 変換予約の所有と照会の不一致（2026-12-13）

設計担当の共有 runner の初回結果: `std::path::PathBuf` の欠落を設計担当が修正し、cargo fmt 後、
関連 244 件中 241 成功・3 失敗。この PathBuf 修正は保持する。失敗は
`section1067_legacy_epub_conversion_transfers_reopen_to_enumeration`、
`section1067_legacy_epub_enumerate_failure_releases_lock`、
`section1067_epub_cancel_and_error_close_release_lock`。いずれも `assert_wait` の
`fs_nav_deferred_reopen_wait_active()` が false。型付き EPUB、common / legacy PDF、cached EPUB、
CollectionRoot、password、true close、unaccepted は設計担当から成功を受領した。

原因はテストの待機状態の捏造ではなく、本番の照会契約の欠落:

1. 従来経路の `commit_collection_navigation` が、実際の Direct EPUB owner の
   `epub_convert.deferred_fullscreen` に再開要求を渡す。fixture はその `Some` と lock / 旧 texture を
   要求してから待機判定を呼ぶ。3 件は完了・失敗・取消へ分岐する前の、同じ確認画面の待機で落ちている。
2. `fs_nav_deferred_reopen_wait_active` の変換項は `archive_convert_deferred_fullscreen_active` だけで、
   App-global な書庫変換 owner の context 付き予約しか照会しない。EPUB は viewer bundle 所有で、
   そこへ予約を置いても、この照会口から見えなかった。
3. 一方 `projected_viewer_session_open_for` は EPUB の `deferred_fullscreen` を別途直接照会していた。
   同じ受理済み再開要求に対して、viewer 生存は true、描画・nav の待機は false という不一致になっていた。

修正は予約を消費・移譲する owner を変えず、共通の借用照会口
`App::conversion_deferred_fullscreen_reopen() -> Option<&DeferredFsReopen>` にまとめる。
EPUB は mounted bundle の実予約、書庫は従来どおり projected context が一致する実予約を返す。
待機判定の既存の変換照会をこの口へ置き換え、viewer 生存側にあった EPUB 専用項は削除する。
待機判定へ EPUB の OR 条件を追加せず、同じ所有者の事実に消費側を揃える。確認中・変換中・Error modal 中も
予約が生きている限り同じ判定で、裸の変換画面だけでは全画面待機にしない。
`archive_convert_deferred_fullscreen_active` は書庫専用の意味を保ち、書庫の context 照合を共用する。

移譲・終端の再確認（コード追跡、r2 の runtime 結果ではない）:

- 成功は `finish_epub_conversion_open` が変換予約を take し、Direct の再列挙受付後に既存
  `fs_nav_after_pdf_enumerate` へ移す。共通照会は変換終了で false、列挙照会は true になる。
- Abort / Superseded / Parked は `finish_epub_convert` が同じ予約を take して既存の lock 解放を行う。
  Error は画面が生きている間その予約を保持し、閉じると Abort になる。
- true close は `finish_fullscreen_navigation_for_true_close` → `retire_viewer_reopen_requests` →
  `retire_fullscreen_reopen` で同じ予約を take する。変換画面が残っても全画面待機は終わる。
- `epub_convert` は `ViewerContextBundle` の field / swap 対象で、照会は現在投影中の一つの owner だけを見る。
  別 context の close はその context の予約だけを退役する。書庫の App-global owner は引き続き context ID で区別する。

既存の失敗 3 件の待機 assert は緩めない。実予約と照会結果の参照同一性、確認 → Error → Abort、
変換 → 列挙への引き渡しを追加検査する。追加の
`section1067_epub_reopen_query_tracks_context_owner_and_true_close` は、予約なしの変換画面では false、
予約ありでは viewer / 待機の双方 true、sibling 投影と sibling close では main の予約を消費しない、
main の true close 後は変換画面が残っても双方 false を要求する。

r2 修正前に落ちる理由: 既存 3 件は上記の共有 runner で観測済み。新規の owner テストも、
EPUB 予約を置いた直後の待機 assert が従来コードでは false になる。
テスト実行・コンパイル・検証ビルド・独立レビュー・実機は r2 では未実施。cargo / git の禁止操作は実行していない。
新状態・寿命フラグ・guard・delay・repaint・reset・回復処理は追加していない。
viewport / context lifecycle を変える設計は行わず、触れた述語の契約は `detached-rework-plan.md` §11 に記録する。

### r3: 変換後の非同期列挙でテスト用 pin が起動 gate より後になっていた（2026-12-13）

設計担当の r2 共有 runner は広い filter の 1387 件中 1385 成功・2 失敗。
失敗は `section1067_legacy_epub_conversion_transfers_reopen_to_enumeration` と
`section1067_legacy_epub_enumerate_failure_releases_lock` の `assert_wait` 最初の lock assert。
r1 からの `section1067_epub_cancel_and_error_close_release_lock` と、拡大した既存回帰は成功を受領した。
以下の原因特定はコード読みで、r3 の実行結果ではない。

落ちる呼出しは確認画面の待機ではなく、`conversion_frame` による Published 処理の後、
`poll_pdf_enumerate()` → `assert_wait(..., "post_conversion_enumeration")` の最初の組。
確認・Error・Abort までの共通経路は成功した取消テストと同じで、その先は両失敗テストとも
PDF worker の返信（成功 / 失敗）を配送する前に同じ非同期入口を通る。

ロックを外す経路は次のとおり:

1. `src/ui_dialogs/epub_convert.rs::finish_epub_conversion_open` は Direct の実予約を take し、
   `load_pdf_as_folder_owned_with_restore` の Loaded と同一 path / owner の pending を確認した後、
   `fs_nav_after_pdf_enumerate` へ移す。fixture は pending と予約の両方の存在を確認しているので、
   同関数の「再 open 不成立なら release」には入らない。
2. `src/pdf_loader.rs::read_target_without_io` の EPUB 分岐は、製品の起動 gate を見てから pinned target を探す。
   lib fixture はプロセス共通の gate を初期化していないため、即座に `EpubUnavailable` となる。
   `enumerate_pages_async_with_options_start` は `failed_enumerate_handle` を返す。
   この handle も PDF loader が受け付けた pending として登録されるので、直後の pending / 予約 assert だけでは検出できない。
3. 最初の `src/app.rs::poll_pdf_enumerate` が既に入っているエラーを受信し、
   `route_pdf_open_failure` → `PdfOpenFailure::EpubUnavailable` → Handled へ進む。
   Handled 枝が予約を消費し `finish_visible_container_fs_nav_failed` → `finish_fs_navigation_sequence` →
   `release_fs_nav_lock` を呼ぶ。次の `assert_wait` 冒頭で false になる。
   `poll_fs_nav_lock` の通常の表示完了条件による解放ではない。

これは r2 の本番の予約照会修正とは別の、テスト用 resolver の不一致だった。
背景 preflight の `resolve_read_target` は既に scoped な test pin を起動 gate より先に受け付ける。
`navigation_preflight_preserves_epub_generation_and_typed_errors` も、従来は gate がないため
UI の非同期入口を避けて `subscribe_known_enumeration` を直接呼んでいた。
そのため cached EPUB / 型付き EPUB は準備済みページで成功し、非同期入口を通る従来 EPUB だけが失敗した。

修正は `read_target_without_io` の **cfg(test) のみ**。既存 test pin がある場合、同じ
`resolve_read_target` のテスト用解決へ渡す。注入した typed failure の優先順位も維持する。
プロセス共通 gate をテストから設定・上書きせず、製品の gate / resolver / ロック / 所有者移譲 /
通常の poll 終了条件には変更を加えない。ロック再取得・予約の複製・待機条件追加も行わない。

テストの変更:

- `assert_wait` の各呼出しに確認・Error・変換後列挙・採用後 hydration の段階名を付ける。
  lock / holdover / 待機の assert は維持する。変換直後・最初の poll より前にも lock を要求し、
  worker 返信保留中は poll 後にも同じ pending / 予約が残ることを要求する。
- 新規 `pdf_loader::tests::section1067_async_epub_test_pin_preserves_generation_and_errors` は、
  gate を初期化せずに public な非同期入口を通し、注入した NotConverted / EpubUnavailable と、
  注入なしの実 fake-pool 返信によるページ数・EPUB generation・direction の伝搬を検査する。
- 既存 `pdf_loader::tests::navigation_preflight_preserves_epub_generation_and_typed_errors` も
  public な非同期入口へ変更し、背景 preflight と同じ生成物へ合流することを検査する。

追加分の filter は引き続き `test(section1067_)`（app の 15 件 + pdf_loader の 1 件）。
既存変更分は `test(navigation_preflight_preserves_epub_generation_and_typed_errors)`、
広い filter は上の関連回帰式に含む。r2 の 1385 件の成功は設計担当の結果として再利用する。
r3 の cargo・コンパイル・テスト・確認ビルド・独立レビュー・実機は未実施。
設計担当の PathBuf 修正を保持し、禁止 git 操作・vendor 変更・製品 exe 起動は行わない。

### r4: 独立レビュー P2 と Saved の hydration 所有（2026-12-13）

状態: **設計担当が完全な DeferredFsReopen を運ぶ variant の追加を許可し、実装・回帰追加。
コンパイル・テスト・独立再レビュー・実機は未確認**。
着手時 HEAD は `fe830eb65`、working tree は clean。
`git log --oneline -8`、`f74c3b90b`、テスト修正 `45de4ded2` と現在のコードを読んだ。
受領した独立レビューは REVISE（P2 1 件、ロック終端に P1 なし、detached の構造的修正には合意）。
今回差分への再レビュー・ACCEPT を受領したという意味ではない。

P2 の経路（修正前、着手時 HEAD の行番号）:

- `collection_navigation.rs:4835` は従来 Loaded PDF / cached EPUB の Collection location を
  確定した後、`complete_deferred_book_composition_open(deferred)` を直接呼ぶ。
- `app.rs:46444` の `open_deferred_fullscreen_after_enumerate` 冒頭は
  `capture_deferred_book_resume` (`app.rs:70002`) を呼び、Saved(AwaitingFence) を Captured にする。
  hydration の FIFO read が未採用なら、古い DB 値 / 未登録の結果を固定し得る。
- §1.1053 の `reopen_fullscreen_after_folder_nav_load_for_mode` (`app.rs:67741`) は
  Saved + Book(Archive / Document) + sidecar_restore_active の判定を一か所に持ち、
  `MainListAfterHydration::Dfs` へ渡してこの早期捕捉を避ける。

既存 Dfs へそのまま載せ替えられない情報:

- Collection の再開要求は `DeferredFsTarget::First(Activation)` だけとは限らない。
  `collection_navigation.rs:4471` 付近は追加の OuterFullscreen 入力を `outer_continuation` にし、
  `collection_pdf_fullscreen_reopen` (`1228`) が
  `DeferredFsTarget::CollectionNavigation(CollectionArchiveNavigationContinuation)` に保持する。
  payload は `steps / fullscreen / resume_slideshow / native_toast`（`app.rs:2271`）。
  `CollectionNavigationPending::accumulate_outer` (`collection_navigation.rs:879`) が
  preflight 中の追加入力を受け付けるため、これは通常使用で到達する。
- `MainListAfterHydration::Dfs` の `PhysicalHistoryDfsContinuation` (`app.rs:1232`) は
  `target: Option<SnapshotTarget>` だけを持ち、Collection の target / 継続を格納できない。
  `queued_steps` へ数値だけ移しても、完了処理 (`app.rs:50095`) は
  `chain_folder_nav_if_pending` (`65800`) → `spawn_folder_nav` へ進む。
  本来の `resume_collection_archive_navigation` (`collection_navigation.rs:4140`) が作る
  `AwaitingOuterContinuation` と異なり、Collection の表示順と native_toast を保持しない。
- history_trigger / resume_slideshow は Dfs に格納できる。
  Collection の viewer_adoption は元から ContextContinuation なので現在の Dfs tail と一致し、
  context は既存 sidecar owner の照合を利用できる。
  position は通常の Fullscreen / SlideshowNext mode に入れただけでは保持されず設定を読み直すが、
  position を持つ既存 mode で明示保持する余地はある。
  これらを解決しても、上の Collection target の欠落が残る。

最初の指示の停止条件に従って上記を報告した後、設計担当から、完全な DeferredFsReopen と ctx を
既存 MainListAfterHydration の variant 一つで運ぶことを明示的に許可された。
理由は、完全な要求を既存 hydration / first-display 所有者へ渡し、index と resume fence の採用後に
処理するためで、別の待機機構を作らず Collection の継続も保持できること。
この設計担当の追加判断を実装根拠とし、独立再レビューの ACCEPT / AGREE とは扱わない。

実装:

- `MainListAfterHydration::DeferredReopen { deferred, ctx }` を追加。
  `finish_main_list_after_hydration` は既存の `complete_deferred_book_composition_open(deferred)` を呼ぶだけ。
  元の history_trigger / viewer_adoption / resume_slideshow / position / target と ctx をそのまま渡す。
  context は既存の sidecar owner / generation / source / cancel の照合が所有する。
- `App::defer_book_landing_after_hydration` に Last または Saved + Book(Archive / Document)、
  sidecar_restore_active、target_matches(owner, generation) の判定と配送を集約。
  §1.1053 の Dfs 入口と従来 Loaded Collection PDF / EPUB の両方がこの helper を使う。
  Last の資格・既存 mode / Dfs completion は変更しない。
- 従来 Collection location の確定後に新 variant を渡す。受理中は同じ
  CollectionFullscreenCompletion::Deferred で、lock / holdover を Collection 側で解放しない。
  FromStart または hydration 不要の経路は今までどおり直接完了する。
- `defer_main_list_action` の実装を再確認した。既存 action があるだけでは Err にせず、Live の action を置換する。
  IndexOnly / Discarded など Live tail がない場合に同じ action を Err で返す。
  その場合は §1.1053 と同じ即時経路へ戻す。新たな待ち・retry・予約の再取り付けは足さない。

終端のコード追跡（実行結果ではない）:

- 待機: SidecarLoadContinuation::fullscreen_reopen_pending と folder_navigation_adoption_pending に新 variant を含める。
  既存 sidecar_restore_navigation_fullscreen_wait_active が同じ context / generation / source / cancel / items を照合する。
- 成功: poll_sidecar_restore の index と book_restore 完了、FIFO resume fence 採用 →
  resume_loading_items_after_sidecar → finish_main_list_after_hydration の順で実行する。
  Captured はこの時点で作られる。finish_fenced_book_resume はその後に fence を退役する。
  表示素材の準備後は既存 poll_fs_nav_lock / observed-page の終端で解放する。
- true close: cancel_sidecar_restore_fullscreen_reopen が new variant を消費し、
  finish_fullscreen_navigation_for_true_close の ViewerExited が lock / holdover を解放する。
  metadata hydration は継続しても再開要求は残らない。
- 別の採用への置換: 既存 listing installer が generation を更新し、poll_sidecar_restore_projected の
  context / generation / source 不一致で discard_target が継続を破棄する。
  新しい表示要求のない状態では既存 poll_fs_nav_lock が進んだ generation と待機終了から旧 lock / holdover を解放する。
  新しい navigation が所有権を取る場合は従来どおりその owner に帰属する。
- index worker 切断・採用不能: cancel_unprepared_sidecar_display / poll_sidecar_restore_projected の既存終了が
  finish_visible_container_fs_nav_failed から lock / holdover を解放する。新 variant だけを残す分岐はない。
- context park / 退役: pause_mounted_background_work_keep_current_frame が mounted の nav field を退役し、
  retired bundle の drop はその context の要求と旧 texture を捨てる。App-global sidecar は
  poll_sidecar_restore の Retired / Unknown 分岐から discard され、兄弟を reset しない。
  プロセス終了の resolve_sidecar_restore_for_exit は既存どおり continuation を破棄し、残る context resource は App の終了で drop する。
  Dfs と異なる新しい終端処理や guard は不要で、追加していない。

追加テスト全名（未実行）:

- `app::collection_navigation::pdf_navigation_1067_tests::section1067_collection_root_pdf_saved_landing_waits_for_hydration_resume_fence`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_collection_root_cached_epub_saved_landing_waits_for_hydration_resume_fence`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_collection_root_saved_hydration_true_close_releases_lock`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_collection_root_saved_hydration_replacement_releases_lock`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_collection_root_saved_hydration_preserves_queued_collection_navigation`
- `app::sidecar_restore::tests::section1067_deferred_reopen_hydration_rejection_returns_complete_request`

変更した既存テスト:

- `app::sidecar_restore::tests::navigation_fullscreen_hydration_wait_requires_live_exact_continuation`:
  新 variant も、source / generation / context / item数 / cancel / discard に対して既存 Dfs と同じ待機契約であることを要求する。

PDF / cached EPUB の独立 CollectionRoot fixture で BookResumeWriter::pause_for_test を使い、
stale=None / Some(0) と未完了の新位置2を作って実 preflight / 従来採用を通す。
fence 未採用中は新 variant の Saved(AwaitingFence)、未 open、lock / 旧 texture、main snapshot 不変を要求する。
writer 解放後は Accepted=[2] の一回だけで、表示素材と observed-page 通知後に lock / holdover の解放を要求する。
queued case は実際の OuterFullscreen 追加入力を preflight 中に受理させ、
steps=1 / fullscreen=true / resume_slideshow=true / native_toast=true が
hydration 内の元 target と、完了後の AwaitingOuterContinuation の両方に残ることを検査する。
既存 FromStart のケースはそのまま残す。fence は採用中だけ検査し、完了後の期限切れの値は検査しない。

replacement fixture は modal 中の新しい UI open を許可するものではない。
既に受理された producer の置換を共有 listing installer の generation 更新として配送し、
古い sidecar の無効化・poll による解放・遅い完了で再開しないことを要求する。
true close は既存の真の終了処理を配送する。Err fixture は Live での action 置換と、discard 後に
完全な request が返ることを検査する。

修正前の直接呼びでは fence 採用前に Saved が Captured へ固定されるため、
hydration が完全な DeferredReopen を所有する assert が失敗する。後段も新位置2でなく古い0 / 先頭を選び得る。
queued case は Dfs への不完全な変換なら target の同一性または AwaitingOuterContinuation の assert が失敗する。
これはコード読みで、新テストの実行・mutation の成功証拠ではない。

設計担当へ渡す filter:

```text
test(section1067_) | test(book_1053_) | test(navigation_fullscreen_hydration) | test(staged_fullscreen_hydration)
```

cargo（fmt 含む）・製品起動・確認ビルド・commit・ブランチ切替・stash・reset・外部取得は行っていない。
Rust は cargo を介さない rustfmt で整形し、変更した Rust の `rustfmt --check` と `git diff --check` は成功した。
これは型検証・実行結果ではない。コンパイル・テスト・実機・独立再レビューは未実施で、P2 の検収は未完了。

#### r4 の設計担当の検収: Last と先頭の扱い、キャッシュ済み本の最初の表示 (2026-12-13)

統括の確認依頼 (2026-09-27 に「開き終わるまで表示を変えない」案でキャッシュ済み PDF をすぐ表示する挙動を削った前例) に対する、
設計担当のコードの読み (実行時の観測ではない):

- **Last はこの経路に来ない**。コレクションの従来経路の予約は `collection_pdf_fullscreen_reopen`
  (`collection_navigation.rs` 1243) が `position: (self.settings.book_nav_resume.resumes()).into()` で作り、
  `From<bool> for BookOpenPosition` (`app.rs` 4854) は Saved (続きから) か First (先頭) だけを返す。
  コレクションの外側移動は前後どちらでも Last を作らない (同ファイルに Last の構築なし)。
  Ctrl+↑ の Last 着地は通常の DFS 経路で、そこでは v6.1 から `position.is_last() && self.sidecar_restore_active()`
  で hydration を待っている (v6.1.0 の `app.rs` 67721)。r4 はこの条件を共通 helper
  `defer_book_landing_after_hydration` に移しただけで、Last の扱いは v6.1 と同じ。
- **先頭 (FromStart) は待たない**。helper は Saved / Last 以外では即 `Err` を返し、従来どおり
  `complete_deferred_book_composition_open` を直接呼ぶ (`b03e5e04c` と同じ)。
- **続きから (Saved) は保存位置の確定を待つ**。待つ理由は、hydration の FIFO fence の採用前に捕捉すると
  古い位置 / 保存なしを固定するため (独立レビュー r1 の P2、§1.1053 r2 と同じ理由)。待つ間は前の本の画像 (holdover) と
  ロックを保つ (新テストが texture の描画を検査)。
- **v6.1 との比較**: v6.1.0 の従来経路は、準備済み (キャッシュ済み) の PDF / EPUB が Loaded になったあと
  `fs_nav_after_pdf_enumerate` に予約を置き、その予約を消費する処理が無いままロックを解放していた
  (§1.1067 の不具合そのもの。独立レビュー r1 も同じ読み)。この経路で全画面がすぐ開き直るリリース済みの挙動は無く、
  r4 が削る既存の挙動は無い。

## §1.1066 お気に入り検索の結果間移動を採用まで保留（2026-12-13）

**r6 訂正（2026-12-13）:** r3 の「linked F12 に確認が描かれない本番の不具合」という判断は、
ROOT のメインの描画を見落としたテストの組み方からの誤認だった。描画先の変更は v6.1 の出荷挙動を
変えていたため取り下げ、連動 F12 は ROOT、通常の全画面は fullscreen_viewport_id へ戻す。
以下の r3・r4・r5 は当時の経緯として残す。r6 の実装・未検証範囲は末尾参照。

状態: **ブランチ fix/book-nav-1064 で実装**。設計担当の共有 runner 検証・独立レビュー待ち。
着手時の HEAD は `b03e5e04c`。以下はコード追跡と未実行の回帰テストの記録であり、実機観測や
レビュー受領ではない。cargo（check / build / test / fmt を含む）・製品起動・commit / stash /
reset / checkout・vendor 変更は未実行。変更した Rust ファイルだけは cargo を介さない rustfmt
（`skip_children=true`）で整形し、同じ範囲の `rustfmt --check` と `git diff --check` は成功。
`python scripts/check_ui_glyphs.py` も成功。コンパイル・テストの成功証拠ではない。

### 経路・成功時の stack と修正

- producer は `apply_folder_nav_result` の `Favsearch { fullscreen: true }` のうち、
  `target=None` と `is_under(path, root)=false` の 2 か所。どちらも検索結果の隣の root を選び、
  `start_favsearch_result_fullscreen_transition` へ渡す。累積 step を捨てる従来仕様は維持する。
- 修正前の成功値は **`[B]`**。HEAD の両入口（`src/app.rs:68044` / `68550` 付近）は
  close / clear 後に staged physical を開始する。`capture_main_list_navigation_read_only`
  → `capture_search_navigation_admission` が active な検索を `Descend` として捕捉し、
  `admit_physical_history_phase` が `request.favsearch_origin` に保持する。
  `commit_physical_history_transition` の `commit_staged_search_navigation_effects` は
  Descend では何も消さず B を一度 push する。同期 Favsearch 枝の手動 push は通らない。
  変換後も同じ request を継承するため、フォルダ / ZIP / 確認あり RAR で clear → `[B]` となる。
- 既存 `Sibling` は置換 `[B]` の後に通常 push する **`[B, B]`** なので流用しない。
  `FavsearchNavAdmission::ResultSibling` を追加し、既存 `SearchNavigationAdmission` を
  main navigation に明示して分類・preflight・変換へ運ぶ。採用時だけ clear → 通常 push する。
  Back / Sibling の重複（§1.853 D2）とサブツリー内の同期フォルダ移動は変更しない。
- 全画面 close は既存の physical 採用内 `continuation.fullscreen` に任せる。
  準備中は `fullscreen_idx` / items / source texture / address / stack を変更しない。
  確認・PDF パスワードの取消、preflight 失敗、別要求への置換は、採用効果を実行しない。
- 準備開始が false のときは caller が `release_fs_nav_lock` する位置を維持した。
  その時点では解放を引き受けた要求が存在しない。受理後は
  `PhysicalHistoryTransition::fs_navigation_lock_owner` と
  `release_failed_physical_navigation_lock` が source context / items generation を照合して解放する。
  確認取消は archive owner の既存 Abort、PDF 取消は staged password owner、失敗は preflight の終端、
  置換は `replace_history_navigation_transition` に収束する。新しい解放条件や寿命フラグは足さない。

簡素化: rollback や元表示の再構築ではなく、既存の採用点に効果を統一した。
既存の確認 modal と physical preparation owner を使うため、新 modal / pending / retry は不要。
まれな失敗は従来のログ + 通知による終了に任せ、回復中の失敗処理は追加しない。

### F12 と独立窓の境界（コード追跡）

- main 連動 F12 は `ViewerNavigationScope::Main` / main context のまま、
  `handle_fullscreen_ctrl_nav_context` の Favsearch 枝から上の両入口へ進む。
  `main_folder_history_available()` が true なので同じ staged physical を受理する。
  修正前の close は `close_fullscreen_for_folder_nav_reopen` が OS host を残しても
  `close_fullscreen_content` で読書内容を捨てるため、取消後は表示要求が無くなる。
- 独立した静止画窓は同 handler の `detached_physical_folder_nav_available()` が検索より先に
  `FolderNavMode::Fullscreen` / `FolderNavRoute::Detached` の物理 DFS を選ぶ。
  main の Favsearch 結果間移動は通らず、main の物理履歴も使用しない。既存の独立窓回帰を維持する。
- linked F12 の取消 fixture は main と同じ source bundle の items / generation / selected /
  fullscreen / address / stack を保持し、兄弟 context の snapshot 不変、同じ window id と生存、
  取消後の追加フレーム、次の Ctrl+↑↓ の受理を要求する。独立した main bundle ではないため、
  linked F12 と main に異なる検索状態があるという fixture は作らない。
- detached 述語・viewport の生成/配送/寿命・mount/swap は変更しない。
  §1.1064 / §1.1065 の分類・変換所有の構造変更は範囲外。OS 窓を実際に作る検証はしていない。

### 回帰テストと設計担当への引き渡し

初回追加の全名（`src/app/tests/manual_nav_wrap.rs`、Windows の headless lib テスト。
設計担当から受領した初回結果と今回の未検証範囲は下の r2 を参照）:

- `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1066_favsearch_folder_and_zip_preserve_source_until_adoption`
- `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1066_favsearch_confirmation_success_preserves_released_stack`
- `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1066_favsearch_confirmation_cancel_keeps_source_and_unlocks`
- `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1066_favsearch_f12_cancel_preserves_window_and_sibling`
- `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1066_favsearch_password_cancel_keeps_source_and_unlocks`
- `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1066_favsearch_preflight_failure_keeps_source_and_unlocks`
- `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1066_favsearch_superseded_preflight_cannot_clear_stack`
- `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1066_favsearch_refused_preparation_keeps_source_and_unlocks`

両入口 × 前後方向で、フォルダ / ZIP の実 preflight を一時保留し、途中の 3 フレームで
元の全画面・stack と既存 viewport への A の texture 描画を検査する。準備結果を配送して
B の先頭再開と成功時の厳密な `[B]` を要求する。確認あり RAR は実変換と実 fullscreen callback
の確定 / Esc 取消を使う。main / linked F12 の確認前・取消後の状態と兄弟窓不変を検査する。
PDF パスワード・読み取り失敗は既存 preflight payload / controlled receiver を使う状態遷移テスト。
別の物理要求への置換では旧 receiver の退役と元 stack の保持、新要求だけの push を検査する。
開始拒否は DFS 完了と適用の間に既存 password modal を置き、受理されなかった要求の lock 解放を検査する。

修正前で落ちる理由: 各 handler テストは apply 直後・次の poll 前に source と stack を比較する。
元コードは両入口で同期 close / clear を実行するため、`fullscreen_idx=Some(A)` と元 stack の
assert が失敗する。F12 でも host が残るだけで content は消える。Sibling の流用は成功時の
`[B]` assert が `[B, B]` で失敗する。これはコード読みの根拠で、修正前 mutation の実行結果ではない。

設計担当の nextest filter（今回追加 8 件）:

```text
test(boundary_advance_1023_section1066_)
```

既存の Ctrl+↑↓・D2 の重複仕様・検索 sibling の起動位置保持を含む関連 filter:

```text
test(boundary_advance_1023) | test(manual_nav_wrap) | test(section1046_) | test(favsearch) | test(section1853_favorite_) | test(section1335_favorite_reading_sibling_fallbacks_)
```

既存テストの期待値は変更していない。初回実装時はコンパイル・nextest・確認ビルド・独立レビュー・実機は未確認。
新しい操作・設定・UI 文言・公開の制限は追加していないため、CHANGELOG と公開マニュアルは変更しない。

### r2: headless driver の begin-pass 入力追跡の登録漏れ（2026-12-13）

設計担当の共有 runner 結果を受領: cargo fmt 済み、関連 filter **521 件中 517 成功・4 失敗**。
既存テストはすべて成功。新規の password_cancel / preflight_failure / superseded / refused の
4 件も成功しており、この結果は維持する。残る4件は spawn 内の共通 panic
`src/ui_fullscreen.rs:3718`（`fullscreen navigator input tracking must run at begin-pass`）で失敗した。
以下の原因確認はコード読みで、今回の修正後の実行結果ではない。

- 本番は `src/lib.rs` の起動処理で `install_fs_navigator_input_tracking` を登録する。
  同 helper（`src/ui_fullscreen.rs:3943`）は `ctx.on_begin_pass` で
  `FsNavigatorFrameInput::record_current_pass` を呼び、viewport ID / cumulative pass 番号ごとに
  入力を記録する。`for_current_pass`（同3707行）はその組に一致する記録を必須とする。
- `Section1046FullscreenDriver::new` は字体と immediate renderer だけを設定し、入力追跡を
  登録していなかった。`frame` の ROOT `run_ui` と renderer の子 `run_ui` は pass を進めるが、
  未登録の hook は動かない。通常キャンバスの入力処理（同43973行の `for_current_pass`）へ
  進むと記録が無く panic する。ナビゲータを非表示にする設定でもこの入力処理は通る。
  新規4件はいずれもこの driver を使い、準備中や取消後の A の通常表示まで描画する。
  成功した新規4件は driver を使わないため、失敗の分布とも一致する。
- 修正は **テスト用 driver の初期化だけ**。`src/app/tests/manual_nav_wrap_book.rs:52` の
  既存 fixture と同じ `install_fs_navigator_input_tracking(ctx)` を、ROOT / 子 pass の開始前に呼ぶ。
  以後は既存 `run_ui` の begin-pass が、各 pass の入力を本番と同じ hook で記録する。
  空の記録を注入したり、consumer の直前に記録したり、必須の assert を緩めたりしない。
  製品コード、期待値、描画・変換・取消・兄弟窓不変の検査は変更しない。

修正対象の4件（上の全名と同じ `app::tests::manual_nav_wrap::rar_boundary_tests::` 配下）:

- `boundary_advance_1023_section1066_favsearch_folder_and_zip_preserve_source_until_adoption`
- `boundary_advance_1023_section1066_favsearch_confirmation_success_preserves_released_stack`
- `boundary_advance_1023_section1066_favsearch_confirmation_cancel_keeps_source_and_unlocks`
- `boundary_advance_1023_section1066_favsearch_f12_cancel_preserves_window_and_sibling`

今回失敗した4件だけを選ぶ nextest filter:

```text
test(boundary_advance_1023_section1066_favsearch_folder_and_zip_) | test(boundary_advance_1023_section1066_favsearch_confirmation_) | test(boundary_advance_1023_section1066_favsearch_f12_cancel_)
```

同じ driver を使う既存5件も変更の影響範囲なので、下の filter で確認する。
今回の helper 変更に関係しない成功結果を再取得するための 521 件全体の再実行は不要。

```text
test(boundary_advance_1023_section1046_dialog_phases_draw_only_in_fullscreen_callback) | test(boundary_advance_1023_section1046_confirm_converts_and_keeps_fullscreen) | test(boundary_advance_1023_section1046_cancel_keeps_book_and_allows_both_directions) | test(boundary_advance_1023_section1047_favsearch_confirm_converts_and_next_origin) | test(boundary_advance_1023_section1047_favsearch_cancel_keeps_source_and_unlocks)
```

今回も cargo・製品起動・禁止 git 操作・vendor 変更は未実施。修正後のコンパイル・テスト・
確認ビルド・独立レビュー・実機は未確認。成功時 `[B]` の根拠と F12 の経路・範囲外は初回記録のまま。

### r3: staged 書庫確認の描画先を要求の窓から導く（2026-12-13）

**r6 で取り下げ:** 以下は当時の判断と実装の記録。連動 F12 のメインは別窓として見えており、
ROOT の `render_main_conversion_dialogs` と update の早期 return 経路が確認を描く。
子 callback が宛先不一致で描かないことは表示欠落の根拠にならない。
描画先の変更と、子だけに本文・ボタンを期待したテストを r6 で訂正する。

設計担当の r2 共有 runner 結果を受領: **521 件中 519 成功・2 失敗**。
失敗は `favsearch_confirmation_success_preserves_released_stack` の確認ボタン描画と、
`favsearch_f12_cancel_preserves_window_and_sibling` のダイアログ本文描画。
main の取消とフォルダ / ZIP の途中フレームは成功した。以下はコード追跡による原因と修正で、
r3 の実行結果ではない。成功テストは main → linked F12 の順で回るため、この失敗報告だけから
「main の全画面でも確認が見えない」とは扱わない。

**当時の結論（r6 で誤認と訂正・取り下げ）: テストの回し方ではなく、linked F12 に実在する本番の描画先の問題。**

- r2 の `src/app/update_phases.rs:2202` の `archive_convert_dialog_viewport` は、
  main context でも `viewer_presentation == Fullscreen` の場合しか子 viewport を選ばず、
  F12 の `DetachedWindow` では ROOT を返した。
  `src/ui_fullscreen.rs:32533` の実 F12 callback は `show_archive_convert_dialog` を呼ぶが、
  `src/ui_dialogs/archive_convert.rs:1486` がその描画先との不一致で拒否する。
  ROOT 側にはダイアログを描けても、操作中の F12 の下に隠れる。
- この描画先の欠落は通常の `physical_staged` の linked F12 でも同じ。
  §1.1066 が新しく作った presentation 述語ではないが、元の本を全画面に保つ今回の経路で
  見えている窓への確認配送を保証するには修正が必要だった。
  main の通常全画面は従来の §1.1046 の配送が成立する。F12 をテスト対象から外さない。
- `src/app.rs::staged_history_archive_conversion_owner` を追加し、
  `ArchiveConvertCompletionPolicy::StagedHistory(request_id)` を、同じ ID の現在の
  Physical / Collection 要求に解決して `navigation.source_context` を借用する。
  stale の破棄もこの解決を共有し、従来の ID と source-current 判定はそのまま維持する。
  描画するための mounted 照合は描画先側だけで行い、破棄条件へ加えない。
- 描画先は解決した owner の公開済み registry window binding から導く。
  F12 の窓がある場合はその安定した `detached_image_window_viewport_id` を使う。
  owner 不在 / 古い staged 要求には描画先を返さず、別の context の ROOT に逃がさない。
  native backdrop の None / 通常表示への移行、embedded の ROOT、main の通常全画面は維持する。
  StagedHistory 以外の既存 completion policy の配送と §1.1064 / §1.1065 は変更しない。

簡素化: 窓 ID や presentation を変換 state に複製せず、既存 request と registry の正本を読む。
新状態・寿命フラグ・delay・repaint・retry・reset・回復処理は不要。
構造的修正であることの合意は、設計担当が別の会話で依頼する独立レビュー (Sol / xhigh) で取る
（r3 の時点では未実施）。
detached の変更範囲は `detached-rework-plan.md` §11 に記録する。

テスト:

- `section1066_wait_confirm` は描画前に helper の宛先と表示中 viewer の ID の一致を要求し、
  失敗時に main / F12 の presentation を報告する。成功・取消とも ROOT に確認ボタンを描かず、
  子 callback に本文を描くことを検査する。確定クリック / Esc、A の texture と stack、
  同じ窓、取消後フレームと lock 解放の既存の検査は保持する。
- 取消 fixture の兄弟 context を mount したとき、同じ staged ダイアログの宛先が None になることを追加。
  兄弟の snapshot 不変と元 owner への復帰を維持する。
- 追加した全名:
  `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1066_physical_staged_f12_confirmation_uses_request_window`。
  Favsearch を使わず `FolderNavMode::Fullscreen` の実 `apply_folder_nav_result` から
  通常 `physical_staged` へ入れ、同じ owner 解決による F12 内の確認・確定 / 取消、
  先頭着地 / A の保持、同一 window ID を検査する。

新規の通常 staged F12 と、今回影響した既存3件の nextest filter:

```text
test(boundary_advance_1023_section1066_physical_staged_) | test(boundary_advance_1023_section1066_favsearch_confirmation_) | test(boundary_advance_1023_section1066_favsearch_f12_cancel_)
```

staged owner の解決と §1.1046 の描画先を共有する関連回帰:

```text
test(section1046_) | test(boundary_advance_1023_section1047_favsearch_) | test(archive_convert) | test(staged_history) | test(staged_rating) | test(navigation_preflight_)
```

追加済み §1.1066 全体（初回8件 + r3追加1件）は `test(boundary_advance_1023_section1066_)`。
r3 は cargo・コンパイル・テスト・確認ビルド・実機未実施。旧コードなら描画前の F12 宛先 assert が
ROOT との不一致で落ちる。通常 staged F12 も同じ理由で落ちる（コード読み、mutation 未実行）。
この assert は r6 で出荷挙動と異なる期待だったと確認したため、製品の不具合の証拠として扱わない。
成功時 stack `[B]`、既存 Sibling の重複、物理移動の採用 / 取消 / lock の終端処理は変更しない。

実装後の独立レビューは r3 の時点で未実施。

### r4: 初回不可視のサイズ計測フレームで本文を要求していた回帰の訂正（2026-12-13）

設計担当の共有 runner 結果を受領: **関連596件中594成功・2失敗**。
失敗は `favsearch_confirmation_success_preserves_released_stack` と
`physical_staged_f12_confirmation_uses_request_window` の子の確認本文 assert。
描画前の宛先一致と ROOT の確認ボタン非描画は成功していた。以下はコード読みで確認した原因と
テストだけの修正であり、r4 の実行結果ではない。r3 の本番の所有者由来の配送は維持する。

**今回の原因は本番の描画欠落ではなく、r3 で追加した初回フレームのテスト期待の誤り。**

- `Section1046FullscreenDriver::frame`（`manual_nav_wrap.rs:789` 付近）は
  本番と同じ `render_fullscreen_viewport` → `render_fullscreen_viewport_with_outcome`
  （`src/ui_fullscreen.rs:29658`）を呼ぶ。linked F12 が main に mounted の場合も本番の
  `src/app.rs:109202` の同関数へ進む。AtRest の別 context を更新する場合も
  `update_active_viewer_context` 内 `src/app.rs:75313` が同じ renderer を呼ぶ。
  専用 viewport の実 callback は `src/ui_fullscreen.rs:32641` から共通 body を実行し、
  同32533行の `show_archive_convert_dialog` へ進む。F12 専用の別 body を driver が迂回していたのではない。
- 確認は `src/ui_dialogs/archive_convert.rs:1536` の `egui::Window`。
  `vendor/egui/src/containers/area.rs:482` 付近は初回の Area state が無いと sizing pass とし、
  同691行で不可視 UI を作る。`window.rs:717` 以降はタイトルと本文をその UI に描くため、
  サイズ計測の初回には子の文字 shape が無い。`area.rs:750` は状態を保存して通常の次回描画を要求する。
  これは native と headless に共通の既存 layout 手順であり、今回追加する待ちや再試行ではない。
- 成功テストは `[false, true]` の linked_f12、内側は `[false, true]` の outside を回す。
  最初の **linked_f12=false / outside=false の最初の frame** は新しい Context の初回の確認描画。
  それまでの `rar_boundary_tick` は ROOT のみで、r3 の gate は子 viewport を選ぶため
  確認 Window の Area を作っていない。したがって F12 の周回に達する前の main 周回でも
  初回不可視に対する本文 assert で落ちる。通常 staged F12 の失敗も同じ初回計測である。
- 2件とも、以前からある3回の `driver.frame` の各回へ本文 assert を置いた点だけを訂正した。
  既存 `boundary_advance_1023_section1046_dialog_phases_draw_only_in_fullscreen_callback`
  （`manual_nav_wrap.rs:899` 付近）と `driver.confirm` は、同じ3フレームの後で本文 / ボタンを検査する。
  r4 も本文の期待はその同じ位置へ移し、フレーム数を増やさない。
  各フレームでは宛先一致・dialog-visible・ROOT 非描画・A の texture 描画と source 不変を要求する。
  最後の本文 assert に linked_f12 / outside または cancel を付け、次の失敗が周回を隠さないようにした。
  実ボタン操作 / Esc、先頭着地、stack、窓 ID、取消後の解放の期待は変えない。

変更したテストの全名（追加・改名なし）:

- `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1066_favsearch_confirmation_success_preserves_released_stack`
- `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1066_physical_staged_f12_confirmation_uses_request_window`

設計担当が流す filter:

```text
test(boundary_advance_1023_section1066_favsearch_confirmation_success_) | test(boundary_advance_1023_section1066_physical_staged_)
```

今回変更していない成功594件の結果は維持する。本番コード・vendor・共通 driver は変更しない。
新しい guard・delay・retry・repaint・reset・寿命状態は足さない。cargo・製品起動・禁止 git 操作は未実施。
r4 のコンパイル・テスト・実機は未確認。独立レビューは設計担当が別の会話で依頼するもので、今回は実施しない。

#### r5: 独立レビュー r1 の受領と、準備中に全画面を閉じた場合の扱い (2026-12-13、設計担当)

r4 の後、設計担当の共有 runner で関連 filter 596 件がすべて成功した。描画先の修正 (`update_phases.rs`) だけを
修正前に戻すと §1.1066 の新テスト 9 件中 4 件が失敗した (同じ runner)。コミットは `e7a6e4f23`。

独立レビュー r1 (GPT-6.1 Sol / xhigh、read-only、設計担当が別の会話で依頼) の判定は REVISE、指摘は P2 の 1 件。
描画先の変更についてレビュー担当の言葉:「presentation から推測していた宛先を既存の要求所有と registry の正本から
導く構造的修正であり、症状パッチではありません。」(AGREE)。

P2: 結果 A の全画面で Ctrl+↓ により結果 B への移動を始め、分類・preflight の完了前に全画面を閉じても、
B の採用後に全画面が開き直る (`finish_fullscreen_navigation_for_true_close` が準備中の要求の全画面の続きを消費しないため)。

設計担当の判断: **v6.2 では変えない**。理由はコードの読み (実行時の観測ではない):
- 修正前 (`b03e5e04c` の `src/app.rs` 68044・68550) は入力の時点で全画面を閉じ、`fullscreen: true` の続きを持つ
  物理移動を始めていた。準備中は一覧が見え、B の採用後に全画面が開き直る。P2 の動きは修正前と同じで、今回の退行ではない。
- お気に入り検索でない通常の全画面の Ctrl+↓ (`physical_staged`) も同じ挙動で、既存の挙動として
  `star-lock-snapshot-design.md` §1.940 の記録 (「preflight の途中で Esc を押すと sequence は終わるが、物理遷移の続きは残り、
  着地後に全画面が開き直る」) と既存テスト (`section1940_esc_during_*_keeps_existing_reopen` ほか) が固定している。
- 実装担当の r5 案 (true close で準備中の要求を取り消す) は設計担当の共有 runner で上記の既存テスト 4 件
  (`section1940_esc_during_ordinary_inner_book_preflight_keeps_existing_reopen`、
  `section1940_esc_during_rar_cache_preflight_keeps_existing_reopen`、
  `section1940_esc_during_snapshot_preflight_matches_existing_reopen`、
  `section1940_zip_cbz_skip_classification_and_block_grid_enter_and_double_click`) を失敗させた。リリース済みの挙動を
  変えるため、相談なしに入れない。差分は採用せず作業ツリーから外した。
- 「準備中に閉じたら移動をやめる」に変えるかは、通常の移動も含めた挙動の変更として統括へ提起した。利用者の決定 (統括経由、2026-12-13): v6.2 では「今のまま」(準備が終わると開き直す)。v6.3 で §1.1083・§1.1080 と一緒に扱う (master の §1.1083 に記録、28705736c)。r5 の差分は共有メモ `booknav-1066-r5-close-retires-preflight.patch` に保存。

再レビュー r2 (同じ会話) の判定は **ACCEPT**。r1 の P2 は「既存仕様の確認が不足していました」として取り下げ、r5 案を採用しない判断を支持、
描画先の変更への AGREE も維持された。レビュー担当の確認 (コード読み): preflight 中の一覧での Enter・ダブルクリックは既存の
`LocationNavigation` の門で拒否され、別の場所・本への移動が受理されれば既存の置換処理が B の要求を退役させる。

修正前からある別件 (レビュー担当の指摘、§1.1066 の退行ではない): 別窓の設定 OFF で、B の**種類の確認 (分類) 待ち**の間に
A を一覧へ閉じ、その一覧の別の画像 C を Enter で開くと、分類要求は一覧 open の門 (`src/filename_stack_ui.rs` 2441、
`src/app.rs` 3101) に含まれず、画像 open も B を退役させないため、C の表示が遅れて届く B に置き換わる余地がある。
修正前も自動 close 後の一覧から同じ操作ができた。バックログ §1.1083 (v6.2 では直さない)。

### r6: r3 の描画先変更の取り下げと出荷挙動に沿う回帰（2026-12-13）

設計担当の共有 runner で既存
`app::collection_navigation::archive_dialog_1046_tests::section1062_collection_archive_hydration_keeps_linked_f12`
が失敗したとの報告を受領した。既存 fixture は連動 F12 の宛先を ROOT に固定しており、
`password_dialog_frame` は ROOT で `render_main_conversion_dialogs` を実行する。
製品も ROOT の同 helper（`src/app/update_phases.rs`）と `src/app.rs` の早期 return 経路から
`show_archive_convert_dialog` を呼ぶ。子の描画だけを期待した r2 のテストと r3 の診断が誤りだった。
r4 の初回サイズ計測の訂正は残すが、それによって r3 の配送仕様の正当性は証明されない。
596 件成功と描画先を戻すと新規 4 件が落ちた r5 の記録も、誤った宛先期待を含む検証だった。

- `archive_convert_dialog_viewport` を `b03e5e04c` の形へ戻した。連動 F12 は ROOT、通常の全画面は
  fullscreen_viewport_id。native backdrop の None、embedded / 非 main の ROOT も元のまま。
- `staged_history_archive_conversion_owner` を撤去し、stale 破棄も r3 前の match に戻した。
  Physical / Collection の request ID と各 source-current の論理条件は同一で、破棄対象は変わらない。
- driver は viewer の子と確認の宛先を分け、連動 F12 では ROOT の実メイン描画から本文と確認ボタンを採取する。
  確定クリック / Esc も ROOT に配送する。通常の全画面は従来の子 callback と入力経路を使う。
  反対側への本文・ボタン非描画、各準備フレームで子への A の texture 描画と source / stack 不変、
  採用時の `[B]`、取消時の解放・再入力・同じ F12 窓・兄弟 snapshot 不変は維持する。
  r3 専用の「兄弟を mount すると宛先 None」の期待は撤去する。兄弟状態の比較は維持する。
- r5 の準備中 close の仕様判断は変更しない。r6 の後、§1.1066 は detached の経路に触れない。
  過去の独立レビューの合意は取り下げの注記付きで残し、r6 のレビュー結果とは扱わない。

変更したテストの全名（4 件、最後の 1 件は `uses_request_window` から改名）:

- `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1066_favsearch_confirmation_success_preserves_released_stack`
- `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1066_favsearch_confirmation_cancel_keeps_source_and_unlocks`
- `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1066_favsearch_f12_cancel_preserves_window_and_sibling`
- `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1066_physical_staged_f12_confirmation_uses_root`

関連テストは関数の呼び出し元から選んだ。描画先は `show_archive_convert_dialog` → ROOT の
`render_main_conversion_dialogs` / 子 callback、stale 破棄は `service_archive_convert` の回収前に使われる。
既存 §1.1062 の連動 F12（上記全名）に加え、同 module の
`section1062_collection_archive_hydration_keeps_fullscreen_and_holdover` / `resumes_slideshow` /
`true_close_consumes_reopen`、同じ archive owner を固定する既存 §1.1046 の collection の取消・stale・
置換、smart の ROOT、通常 fullscreen と native の None → ROOT の各テストを含める。
特に `app::collection_navigation::archive_dialog_1046_tests::section1046_collection_failure_and_stale_release_owned_lock`
と `app::collection_navigation::archive_dialog_1046_tests::section1046_collection_replacement_keeps_new_lock_and_ignores_old_completion`
は stale / 置換終端の検査。Physical の Rating 経路の変換終端は
`app::tests::phase_c_folder_nav_history_tests::staged_rating_converter_cancel_preserves_rating_and_history` と
`app::tests::phase_c_folder_nav_history_tests::stale_rating_converter_completion_cannot_displace_a_winning_child`
も選ぶ。共通 driver の既存 §1.1046 3 件と §1.1047 2 件も範囲に含める。

設計担当が流す nextest filter:

```text
test(boundary_advance_1023_section1066_) | test(section1062_collection_archive_) | test(section1046_) | test(boundary_advance_1023_section1047_favsearch_) | test(staged_rating_converter_) | test(stale_rating_converter_)
```

r6 の cargo（fmt を含む）・コンパイル・テスト・確認ビルド・製品起動・禁止 git 操作は未実施。
独立レビュー結果は未受領。新たな成功や合意を記録していない。
対象 2 関数のブロックは `b03e5e04c` と一致することを静的に確認した。
cargo を介さない変更 Rust 3 ファイルの `rustfmt --check`（`skip_children=true`）と
`git diff --check` は成功。コンパイル・回帰テストの実行結果ではない。

## agy の第 3 の意見への対応 (F1・F2・F4、2026-12-13)

実装対象は `3e4751fb1` の F1・F2。設計担当の限定指示に従う変更で、独立レビューは別担当へ引き渡す。
今回の cargo（fmt / check / test / build を含む）・コンパイル・テスト・mutation・確認ビルド・製品起動・
commit / ブランチ切り替え / stash / reset は実施していない。以下の実行時の期待はコード読みと追加テストの検査内容であり、成功の報告ではない。

### 経路・不変条件・変更

- F1: `poll_open_path_classification` の Physical 継続は、`candidate.continuation.take()` の後に
  `start_physical_history_transition_classified_with_search_origin` を呼ぶ。開始が false なら、受理済みの後継 owner は無い。
  移動を所有する `dfs_continuation.is_some()` を move 前に記憶し、拒否時に既存の分類拒否と同じ
  `clear_pending_folder_nav_steps()` + `release_fs_nav_lock()` へ到達させる。
  この終端は `finish_rejected_classified_folder_navigation` 一つへ抽出した。
  SnapshotArchiveCacheOnly の既存拒否もこの helper を通る。DFS を持たない Physical の拒否は解放しない。
- F1 の前提確認: false は navigation の current 判定、EPUB 設定による拒否、`LeasedEpubPath::try_new` の拒否、
  preflight worker の spawn 失敗で返る。すべて `admit_physical_history_phase` より前。
  admission は既存 owner の退役・新要求の設置を終えて常に true を返す。
- F2: `commit_collection_navigation` の ConvertibleArchive の従来経路（main navigation を持たない側）の
  OuterFullscreen / Slideshow を一つの match arm に揃えた。
  Loaded は同じ ContextContinuation の reopen、Classifying / ConversionDialogOpened は同じ attach を使う。
  attach=false のときは無条件に `release_fs_nav_lock()` を呼ぶ。
  Ignored / Refused も元の無条件解放へ戻し、v6.1 で出荷済みの挙動を変えない。
  既存の `history_trigger` はこの分岐の前で `action.history_trigger()` から取得済み。
  `action.resume_slideshow()` は OuterFullscreen のフィールド値 / Slideshow の true と一致する。
- `finish_collection_fullscreen_navigation` へ統合しなかった理由: 既存 helper は Classifying を Finished にする一方、
  従来経路は attach を試す。既存の終端をそのまま使い、Classifying の扱いを変えない。
- 確認が必要な 7z は `!suppress_confirm && !allow_direct_read` により attach=false、再開予約なし。
  既存 modal と既存終端で処理でき、rollback / retry / 寿命フラグなどの組み合わせ管理は不要。
  確認の描画先（独立 context は ROOT）・確認後の変換と着地・自動変換 / RAR 直接閲覧の attach=true は変更しない。
  変更対象は投影中の所有者の lock / holdover の終端だけで、main / 兄弟 context へ解放を配送しない。

### F2 の解放条件と非所有テストの撤去（設計担当の判断）

撤去した非所有テストは、`promote_collection_slideshow_to_outer` による昇格の後に
action を `Slideshow { outer: false }` へ書き換えた状態を検査していた。
外側の容器へ移る前にスライドショーは昇格して lock と holdover を取得するので、通常の操作では起きない状態である。
この注入を根拠とした別所有者の lock の所見は撤回し、テストと `NonOwningSlideshow` の分岐を削除した。

attach=false を無条件解放にすると、同じ分岐の Ignored / Refused、§1.1067 の
`finish_collection_fullscreen_navigation`、`finish_collection_navigation_without_target(_no_context)` と同じ終端になる。
この経路にだけ `action.owns_fs_navigation_lock()` の条件を足さない。helper 自体は変更しない。

### 追加テスト（全名、未実行）

- `app::collection_navigation::pdf_navigation_1067_tests::agy_f2_legacy_collection_archive_confirmation_cancel_unlocks_next_ctrl_navigation`
- `app::collection_navigation::pdf_navigation_1067_tests::agy_f2_legacy_collection_archive_slideshow_confirmation_cancel_unlocks_next_ctrl_navigation`

既存の `start_ready_app` / Collection actor / prepare fixture / 実 7z writer / 実 scan worker を使う。
CollectionRoot の独立窓から実 Ctrl 移動 handler または slideshow handler で開始し、実 preflight reply を再配送する。
`request.navigation.is_none()` を確認して従来経路を固定する。外側 preflight 到達時の lock / texture を検査し、
attach 終端直後と確認取消後の lock / holdover、元 items / 世代 / fullscreen / 選択を検査する。
確認は既存 ROOT の `render_main_conversion_dialogs` に egui の Escape イベントを送って取り消す。
通常 / outer slideshow は取消後に同じ Ctrl 移動 handler が新要求と lock を取得することを検査する。
main と兄弟には別の lock / holdover / PDF 再開予約 / queued steps を置き、items・予約・lock・texture・窓 binding の不変を比較する。
既存テストの期待値は変更していない。

F2 の修正前に落ちる理由（mutation 実行は未実施）: 7z の attach=false を捨てるため、
解放直後を検査する通常 / outer slideshow の `fs_nav_is_locked()==false` と holdover=None が失敗する。
確認を Esc で取り消しても deferred が無いため dialog の終端は解放せず、次の Ctrl 移動 handler も古い lock で拒否される。

### F1 の回帰テストを追加しなかった理由（指示の停止条件）

EPUB の削除範囲を取得する既存 API `acquire_epub_delete_coverage` は見つかったが、
分類要求の `OpenPathClassification.path` 自体が `LeasedEpubPath` の read lease を取得・保持している。
その寿命は分類完了の開始呼び出しをまたぐため、その間に同一 EPUB の削除範囲を取得することは拒否される。
分類受付前に削除範囲を持てば、分類開始自体が拒否されて F1 の分岐へ到達しない。
`settle_open_path_classification_for_test`、preflight の `controlled_for_test` は既存だが、後者は admission 後の非同期 reply の制御であり、
今回の開始関数の false は作れない。current / 設定の再判定は同じ UI 呼び出し内で、worker spawn の失敗注入も無い。
製品の開始経路へテスト用の分岐や lease を外す仕組みは追加せず、F1 の false → 解放 → 次移動 / 兄弟不変の
直接回帰は未追加として設計担当へ引き渡す。関連する既存テストは下記で、F1 の false 分岐を直接覆うとは主張しない。
コード上の修正前の欠陥は、continuation を取り出した後の false でログだけを出し、queued steps と lock / holdover の終端に到達しないこと。
この時点で `finish_rejected_open_path_classification(&candidate)` を呼ぶだけでは continuation=None なので解放されない。

### 呼び出し元から選んだ既存関連テスト（全名、期待値変更なし）

分類拒否は poll / Snapshot 退役、attach は DFS / reopen / Collection、Collection helper は prepared completion / 従来 PDF、
archive cancel は所有要求の置換 / Collection cancel / 確認 UI の同等終端を追った。
以下は実装時にソースで選んだ回帰候補であり、今回未実行。

`src/app/tests/manual_nav_wrap.rs`:

- `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1066_favsearch_folder_and_zip_preserve_source_until_adoption`
- `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1066_favsearch_confirmation_success_preserves_released_stack`
- `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1066_favsearch_confirmation_cancel_keeps_source_and_unlocks`
- `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1066_favsearch_f12_cancel_preserves_window_and_sibling`
- `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1066_physical_staged_f12_confirmation_uses_root`
- `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1066_favsearch_password_cancel_keeps_source_and_unlocks`
- `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1066_favsearch_preflight_failure_keeps_source_and_unlocks`
- `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1066_favsearch_superseded_preflight_cannot_clear_stack`
- `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1066_favsearch_refused_preparation_keeps_source_and_unlocks`

`src/app/tests/snapshot_zip_fullscreen_repro.rs`:

- `app::snapshot_ops::zip_fullscreen_repro::section1940_epub_classification_completion_rechecks_visibility_and_finishes_refusal`
- `app::snapshot_ops::zip_fullscreen_repro::section1940_epub_ignore_setting_keeps_existing_classifier_refusal`
- `app::snapshot_ops::zip_fullscreen_repro::section1940_opened_here_binds_new_page_and_refused_releases_lock`
- `app::snapshot_ops::zip_fullscreen_repro::section1940_unfix_during_classification_or_preflight_retires_reopen`

`src/app/collection_pdf_navigation_1067_tests.rs`:

- `app::collection_navigation::pdf_navigation_1067_tests::section1067_common_pdf_outer_fullscreen_keeps_holdover`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_common_pdf_slideshow_keeps_holdover`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_legacy_pdf_outer_fullscreen_keeps_holdover`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_legacy_pdf_slideshow_keeps_holdover`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_cached_epub_common_and_legacy_keep_holdover`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_typed_epub_outer_fullscreen_keeps_holdover_after_hydration`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_typed_epub_slideshow_keeps_holdover_after_hydration`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_legacy_epub_conversion_transfers_reopen_to_enumeration`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_epub_cancel_and_error_close_release_lock`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_legacy_epub_enumerate_failure_releases_lock`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_pdf_true_close_consumes_reopen`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_collection_root_pdf_uses_legacy_owner_and_preserves_other_contexts`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_pdf_reservation_password_prompt_and_cancel_release_lock`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_unaccepted_or_unattached_reopen_releases_lock`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_epub_reopen_query_tracks_context_owner_and_true_close`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_collection_root_pdf_saved_landing_waits_for_hydration_resume_fence`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_collection_root_cached_epub_saved_landing_waits_for_hydration_resume_fence`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_collection_root_saved_hydration_true_close_releases_lock`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_collection_root_saved_hydration_replacement_releases_lock`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_collection_root_saved_hydration_preserves_queued_collection_navigation`

`src/app/collection_archive_dialog_1046_tests.rs`:

- `app::collection_navigation::archive_dialog_1046_tests::section1062_collection_archive_hydration_keeps_fullscreen_and_holdover`
- `app::collection_navigation::archive_dialog_1046_tests::section1062_collection_archive_hydration_keeps_linked_f12`
- `app::collection_navigation::archive_dialog_1046_tests::section1062_collection_archive_hydration_resumes_slideshow`
- `app::collection_navigation::archive_dialog_1046_tests::section1062_collection_archive_hydration_true_close_consumes_reopen`
- `app::collection_navigation::archive_dialog_1046_tests::section1046_native_collection_request_survives_next_frame_and_lands`
- `app::collection_navigation::archive_dialog_1046_tests::section1046_native_collection_explicit_cancel_retires_transferred_request`
- `app::collection_navigation::archive_dialog_1046_tests::section1046_native_collection_password_survives_next_frame_and_lands`
- `app::collection_navigation::archive_dialog_1046_tests::section1046_native_collection_password_cancel_retires_transferred_request`
- `app::collection_navigation::archive_dialog_1046_tests::section1046_native_collection_confirm_cancel_unlocks_and_accepts_next_book`
- `app::collection_navigation::archive_dialog_1046_tests::section1046_still_collection_dialog_cancel_unlocks_and_accepts_next_book`
- `app::collection_navigation::archive_dialog_1046_tests::section1046_collection_failure_and_stale_release_owned_lock`
- `app::collection_navigation::archive_dialog_1046_tests::section1046_collection_replacement_keeps_new_lock_and_ignores_old_completion`
- `app::collection_navigation::archive_dialog_1046_tests::section1046_collection_slideshow_dialog_cancel_unlocks_and_accepts_next_book`

`src/app/collection_navigation.rs`:

- `app::collection_navigation::tests::collection_slideshow_cancel_retires_same_context_archive_despite_stale_generation`

`src/app/tests.rs`:

- `app::tests::favorite_adjustment_defaults_tests::archive_convert_deferred_fullscreen_attaches_for_suppressed_or_direct_read`
- `app::tests::favorite_adjustment_defaults_tests::archive_convert_password_prompt_clears_deferred_fullscreen_nav`
- `app::tests::favorite_adjustment_defaults_tests::archive_convert_missing_cached_zip_clears_deferred_fullscreen_nav`

`src/app/tests.rs`:

- `app::tests::phase_c_folder_nav_history_tests::cancelled_history_navigation_to_unconverted_archive_preserves_stacks`
- `app::tests::phase_c_folder_nav_history_tests::cancelled_conversion_preserves_favsearch_nav_stack`
- `app::tests::phase_c_folder_nav_history_tests::archive_cancellation_cannot_overwrite_later_committed_history`

`src/app/list_order_virtual_tests.rs`:

- `app::list_order_virtual_tests::book_1040_last_conversion_owner_preserves_position_and_retires_it`

`src/app/list_order_everything_tests.rs`:

- `app::list_order_tests::everything::list_order_everything_conversion_confirmation_resumes_original_owner_or_cancels`

`src/app/rar_archive_cache_tests.rs`:

- `app::rar_archive_cache_tests::rar_archive_cache_completed_probe_cancelled_before_adoption_keeps_new_folder`

`src/app/tests/startup_notices.rs`:

- `app::tests::startup_notices::startup_notices_archive_wait_escape_and_close_keep_work_but_retire_late_reopen`

### 設計担当用の nextest filter

追加2件だけ:

```text
test(agy_f2_legacy_collection_archive_)
```

既存関連を含む範囲（共有 runner の既存手順で実行。実装担当では実行しない）:

```text
test(agy_f2_) | test(section1067_) | test(section1046_) | test(section1062_collection_archive_) | test(boundary_advance_1023_section1066_) | test(section1940_epub_) | test(section1940_opened_here_binds_) | test(section1940_unfix_) | test(collection_slideshow_cancel_) | test(archive_convert_) | test(cancelled_history_navigation_to_unconverted_archive_) | test(cancelled_conversion_preserves_favsearch_) | test(archive_cancellation_cannot_overwrite_) | test(book_1040_last_conversion_owner_) | test(list_order_everything_conversion_confirmation_) | test(rar_archive_cache_completed_probe_cancelled_) | test(startup_notices_archive_wait_)
```

F2 mutation は `collection_navigation.rs` の attach=false の解放だけを修正前へ戻して追加2件を選ぶ。
F1 は上記の開始拒否を作る境界が無いため mutation の実行可能性も未確認。
実行前に設計担当がコンパイル / 必要な full gate を行う。実機と独立レビューの結果は未受領。

F2 の解放条件の再修正前の静的確認: cargo を介さない変更 Rust 3 ファイルの
`rustfmt --check --edition 2024 --config skip_children=true` と `git diff --check` は成功。
既存テスト本文が変更されておらず、テストファイルは import 追加と末尾追記だけであること、
既存の計画2文書の本文を保存して末尾追記だけであることも HEAD と比較した。
今回の再修正については cargo・コンパイル・テスト・mutation・確認ビルド・実機確認を実施しておらず、独立レビューも未受領。
コンパイル・テスト・mutation の成功証拠ではない。HEAD は `3e4751fb1`、ブランチは `fix/book-nav-1064` のまま。

### F4: 同期の PDF 採用拒否を型で返す（v6.2）

実装指示書に基づく追加。独立レビューは別担当が行い、今回の結果は未受領。
cargo（fmt / check / test / build を含む）・mutation・確認ビルド・製品起動・commit・
ブランチ切り替え・stash・reset は実施していない。以下はコード読みと未実行テストの検査内容。

- `finish_pdf_enumerate_success_inner` と二つの wrapper は `Result<(), OpenAdmissionRefusal>` を返す。
  早期 return は `prepare_visible_install` の Err 一つだけで、それだけを Err にする。
  rows 再構築を省く場合、`rows_already_installed=true`、方向適用のログのみの失敗は従来どおり tail を終え Ok。
- 拒否通知は inner の既存 `show_open_admission_refusal` 一回だけに残す。
  同期の `prepared_pages=Some` は結果を `Loaded` / `Refused(Admission(reason))` に変換する。
  隣接 PDF の先読みは結果の変換より前に残し、拒否時にも行う従来の動きを維持する。
- 従来 Collection の `!common_outer` は既存の Loaded 条件から自然に外れるため、
  source 位置の確定・hydration 後の着地・構成の再開へ渡さない。ローカルの `DeferredFsReopen` は捨てる。
  `finish_collection_fullscreen_navigation` の `_ => Finished` が投影中の context の lock / holdover を解放する。
  helper 自体・成功時 Deferred の所有契約は変更しない。
- 簡素化: 拒否を既存の型と終端へ返せば足りる。modal の追加、採用されたかを世代等から推測する処理、
  guard / delay / retry / repaint / 一括 reset / 寿命フラグ / rollback は不要。まれな失敗は既定のログ＋通知。

#### 呼び出し元ごとの確認

| 呼び出し元（`src/app.rs` の実装前の行番号） | prepared pages と拒否時の扱い |
| --- | --- |
| 分類後 `DirectScan::Pdf` (32571) | `None` 固定。今回の同期分岐へ到達しない。Loaded 判定の bookmark wait / grid effects、通知、履歴・位置・一覧、全画面、lock の挙動は不変 |
| 汎用ロードの文書分岐 (35016) → `_with_prepared_pages` (45977) | `None` 固定。直接 open / しおり / 履歴等の戻り値と既存終端は不変 |
| `_owned_with_source_kind` (45724) → 同 wrapper | `None` 固定。Legacy password retry (47632)、その他の通常 PDF 受付は不変。Refused の password / 再開予約破棄・失敗終端も従来どおり |
| `_owned_with_restore` (45996) | `None` 固定。Direct password retry (47598) と `ui_dialogs/epub_convert.rs` の変換後再 open (749) は非同期を開始。Loaded 判定、復元、再開の移譲・解放は不変 |
| `_prepared` (45743) → 同 wrapper → 同期分岐 | `Some(pages)`。製品の呼び出し元は `commit_collection_navigation` の従来 `PdfPages` 分岐だけ。拒否時は指示どおり source 位置を確定せず、再開予約を渡さず、所有 context の lock / holdover を既存終端で解放 |
| `poll_pdf_enumerate` の CommittedVerification (47307)、first-display の Pdf (50008) | `let _ =` で結果を捨て、非同期の終端は変更しない。後者は `rows_already_installed=true` なので今回の Err 分岐を通らない。F3 の後片付けは v6.3 |
| test-only `finish_pdf_enumerate_success` | 既存の root-list fallback テストは `let _ =` で結果を捨て、従来の期待値を維持 |

従来 Collection は、結果が戻る前の既存 root-install hook / `prepare_pdf_visible_adoption` で
全画面の中身を閉じる。この順序は変更しない。Refused の helper に全画面を閉じる新処理はない。
`finish_main_list_open` はこの経路の InternalHydration / main 履歴なしでは既存の no-op。
Loaded の処理をしない点（source 位置の未確定と旧 items の再開抑止）は指示された拒否終端そのもの。
初回確認では OuterGrid の source 位置確定を利用者向け挙動まで追えていなかった。
「停止条件には該当しない」という初回結論は撤回する。追加確認の停止理由と action 別の結果は下記追補を参照。
同期の呼び出し中に別要求へ処理を渡す新経路はなく、解放は投影中の context だけに作用する。
同一 context 内の古い要求と新要求の相関 (#2)、非同期の拒否 (F3) は今回扱わない。

#### 追加テスト（全名、未実行）

- `app::collection_navigation::pdf_navigation_1067_tests::agy_f4_legacy_collection_pdf_admission_refusal_unlocks_next_ctrl_navigation`
- `app::collection_navigation::pdf_navigation_1067_tests::agy_f4_legacy_collection_pdf_slideshow_admission_refusal_unlocks_next_ctrl_navigation`

独立 CollectionRoot 窓の実 Ctrl 移動 / slideshow handler から実 Collection actor・preflight を通す。
既存 TestPdfEnumeratePool の列挙結果を返し、実 ready を再配送する直前に
`activate_sidecar_restore_modal_for_test` で採用の拒否を作る。`request.navigation=None` と lock の所有を検査。
通知一回、lock / holdover の解放、元 items / 世代 / 選択の不変、root 位置の維持、
列挙・hydration・構成・変換側への再開予約なし、未処理の移動なしを検査する。
注入した sidecar 状態だけを取り除き、lock / 表示の reset なしで次の Ctrl handler が新要求と lock を得ることを検査。
main / 兄弟には別の lock・holdover・PDF 再開予約・queued steps を置き、items・選択・世代・
全画面・予約・texture・lock・窓 binding が不変であることを比較する。

修正前に落ちる理由（mutation 未実行）: inner は通知して戻るが同期側が Loaded を返すため、
source が確定され、ローカル deferred が sidecar / 構成の再開へ渡される。
helper は PDF / Loaded を Deferred として lock を保持する。
そのため新テストの `!fs_nav_is_locked()`、holdover=None、Root 位置・再開予約なしが成立せず、
次の Ctrl handler も新要求を受け付けない。

#### 関連する既存テスト（全名、期待値変更なし、今回未実行）

成功時 Deferred と保存位置 / hydration の関連テストは上の §1.1067 の全名一覧も参照する。
今回の同期・非同期完了の呼び出しを追って選んだもの:

- `app::collection_navigation::pdf_navigation_1067_tests::section1067_common_pdf_outer_fullscreen_keeps_holdover`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_common_pdf_slideshow_keeps_holdover`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_legacy_pdf_outer_fullscreen_keeps_holdover`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_legacy_pdf_slideshow_keeps_holdover`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_cached_epub_common_and_legacy_keep_holdover`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_collection_root_pdf_uses_legacy_owner_and_preserves_other_contexts`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_collection_root_pdf_saved_landing_waits_for_hydration_resume_fence`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_collection_root_cached_epub_saved_landing_waits_for_hydration_resume_fence`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_legacy_epub_conversion_transfers_reopen_to_enumeration`
- `app::collection_navigation::pdf_navigation_1067_tests::section1067_legacy_epub_enumerate_failure_releases_lock`
- `app::collection_grid::tests::real_cached_epub_direct_warm_placeholder_commits_before_worker_result`
- `app::list_order_tests::list_order_cached_epub_adoption_uses_logical_source_with_generation_lease`
- `app::list_order_tests::list_order_cold_and_warm_pdf_adoption_derive_position_without_replacing_snapshot`
- `app::tests::phase_c_folder_nav_history_tests::section1328_pdf_history_back_control_preserves_parent_position`
- `app::tests::auto_aspect_first_decision::auto_aspect_pdf_and_epub_pending_keep_open_and_refresh_reasons`
- `app::tests::auto_aspect_first_decision::auto_aspect_native_pending_preserves_explicit_reload_with_direct_history`
- `app::tests::auto_aspect_first_decision::auto_aspect_warm_pdf_verification_rebuild_preserves_input_origin`
- `app::archive_inner_book_s3::root_list_fallback::section1936_zero_visible_pages_notice_is_initial_detached_only`

設計担当 runner 用 nextest filter（ここでは実行しない）:

```text
test(agy_f4_) | test(section1067_) | test(real_cached_epub_direct_warm_placeholder_commits_before_worker_result) | test(list_order_cached_epub_adoption_uses_logical_source_with_generation_lease) | test(list_order_cold_and_warm_pdf_adoption_derive_position_without_replacing_snapshot) | test(section1328_pdf_history_back_control_preserves_parent_position) | test(auto_aspect_pdf_and_epub_pending_keep_open_and_refresh_reasons) | test(auto_aspect_native_pending_preserves_explicit_reload_with_direct_history) | test(auto_aspect_warm_pdf_verification_rebuild_preserves_input_origin) | test(section1936_zero_visible_pages_notice_is_initial_detached_only)
```

F4 に関する構造的修正への双方の合意は実装レビューで取る (未受領)。F1・F2 の既受領結果は変更しない。

F4 の静的確認: cargo を介さない変更 Rust 3 ファイルの
`rustfmt --check --edition 2024 --config skip_children=true` と `git diff --check` は成功。
HEAD との比較で、既存 §1.1067 テスト本文はそのまま、root-list fallback の既存期待値はそのまま
（返り値を `let _ =` で消費する変更だけ）、F1・F2 の既受領の記録と §1.1085 の見出しを保持したことを確認。
記載した追加2件・既存18件のテスト関数名がソースに存在し、inner の早期 return が拒否一つだけであることも検査した。
改行は着手時の実ファイルに合わせて維持（backlog は CRLF、今回触れた計画2文書は元から LF、混在なし）。
HEAD `b6fb78579` / ブランチ `fix/book-nav-1064` を確認。コンパイル・テスト・mutation の成功証拠ではない。

#### F4 追加確認: action 別の拒否終端と OuterGrid の停止条件（2026-12-13）

**前回停止時の記録: OuterGrid で lock 解放以外の利用者向け挙動差を確認し、指示どおり停止した。
その後、統括が案1（食い違いを解消する現在の差分）を採用し、停止解除とテスト追加を指示した。最新状態は下記追補。**
今回の追補では製品コード・テストを変更せず、本節だけを更新する。前回の差分はそのまま保持する。
以下は source inspection の結果であり、実行結果・独立レビューの結果ではない。

##### 1. Refused 後の終端と所有

対象は `commit_collection_navigation` の `!common_outer` / `PdfPages` →
`load_pdf_as_folder_prepared` から戻った後の尾部。製品の同期 prepared_pages=Some caller は引き続きここ一か所。
`CollectionNavigationAction::target_kind` と `collection_store/prepare.rs` の matches_target を照合した。

| action | 同期 PDF 拒否への到達と終端 |
| --- | --- |
| OuterFullscreen | OuterContainer を解決するので到達する。受付 `enqueue_collection_navigation` でこの要求が lock / holdover を取得。Refused は `finish_collection_fullscreen_navigation` の Finished → `release_fs_nav_lock`。ローカル deferred は渡さず drop |
| Slideshow { outer: true } | StillImage を使い切り NextFolder で外側へ進む際、`promote_collection_slideshow_to_outer` が lock / holdover を取得してから OuterContainer preflight へ移る。拒否時は上と同じ Finished 終端 |
| Slideshow { outer: false } | 対象は Image のみ。外側 PDF へ来る前に上記の昇格を必ず通るため、この状態で PDF 拒否へは到達しない。所有しない lock をこの action から解放する新経路はない |
| OuterGrid | OuterContainer なので到達するが、この action は lock を取得しない。`reopens_fullscreen=false` のため helper は即 return。deferred=None で、lock / holdover / 他の再開予約を解放・消去しない |
| Manual（still_only の両値） | StillImage または NavigableMedia（Image / Video / Audio）のみ。PDF を候補にせず同期拒否へ到達しない。仮に尾部だけを見ても helper は即 return、deferred=None、outer_continuation=None |
| VideoContinuousEof | Video のみ。PDF 拒否へ到達しない。helper は即 return、deferred / outer_continuation は None |
| VideoAudioModeContinuousEof（Windows） | Video のみ。同上 |
| MusicContinuousEof | Audio のみ。同上 |

- poll は投影中 context の `take_collection_navigation_pending()` で現在の要求を取り出す。
  Preflighting と PdfPasswordPreflighting の成功はいずれも `collection_navigation_exact_target_is_current` を通る。
  ここで context / surface generation / intent sequence / action / target の資格を照合し、commit 内でも再確認する。
  この同期の尾部から新要求の受付や別 context の mount を呼ぶ経路はない。
- Refused では Loaded 条件の二か所を通らず、`commit_collection_grid_source_open` /
  `finish_main_list_open` / hydration 後の再開 / 構成再開 / 変換再開の移譲を行わない。
  pending は poll が取り出した当該要求のローカル所有物が終わるだけで、拒否尾部から
  `set_collection_navigation_pending(None)` や password / PDF / sidecar の予約の一括消去はしない。
- `release_fs_nav_lock` は投影中 context の lock / holdover・同診断の重複情報・窓再利用の印を片付ける。
  main / 兄弟へ配送しない。今回新たに解放へ来る実 action は上記の所有済み二種だけ。
  同一 context の古い要求による解放一般 (#2) を解決したという意味ではなく、新たな非所有 action の解放を作らないという確認。
- `outer_continuation` は queued_steps を持つ OuterGrid / OuterFullscreen だけ。
  PDF の OuterFullscreen は `deferred_pdf=true`。OuterGrid は false だが、末尾の
  `!deferred_pdf && !matches!(outcome, Ignored | Refused(_))` が Refused を除外するため、
  どちらも `AwaitingOuterContinuation` を書かず、他要求の pending を上書きしない。
  queued_steps と再開情報はローカル値として捨てる。最後は request_repaint と return のみで、下の media action match へは進まない。
- 結果が戻る前の root-install hook の中身の close と、PDF loader の既存の owner 退役・受信口操作は前回から変更していない。
  これらを今回の Refused 尾部の新しい一括 cleanup として扱わない。

##### 2. OuterGrid の利用者向け差分: 停止理由

`commit_collection_grid_source_open` (`collection_grid.rs` 1987付近) は単なる完了印ではない。
`session.restore_anchor` を移動先にし、`session.position` を
`PhysicalSource { entry_id, source_key, path }` にする。従来経路で同じ immutable root を再利用する場合、
`install_collection_navigation_root_with_origin` は元の root 選択を保って戻るため、次の差が出る。

| 同じ OuterGrid 入力で PDF B の採用が拒否された場合 | 修正前（Loaded） | 修正後（Refused） |
| --- | --- | --- |
| コレクション内の現在位置 | 拒否された B の PhysicalSource に確定 | root を再利用した場合は Root のまま |
| root への復元 anchor | B に上書き | この完了では上書きしない |
| 次の外側移動の起点 | `collection_outer_navigation_origin` が PhysicalSource の B を使う | Root の元の選択 A を使う（A の次が B なら B を再び対象にする） |
| 一覧へ戻る／選択復元の対象 | `collection_grid_restore_snapshot` と parent navigation が B の anchor を返すため、戻り先で B を選択 | Root の現在の選択 A が復元対象。root では physical child 用の parent navigation を返さない |
| その場の items / 選択 | source-open helper 自体は items / selected を書かない | 同じ。ただし現在位置・以後の移動／復元先は上記のとおり異なる |
| 通知数 | inner の拒否通知一回 | 同じ一回 |
| 全画面 | 一覧のまま（OuterGrid は fullscreen 再開しない） | 同じ一覧のまま |
| `finish_main_list_open` による main 履歴／起動復元 | 本従来経路は `navigation=None` で main history 不可。helper は既存の早期 return で no-op | helper を呼ばない。ここによる新しい履歴確定差はない |

根拠となる consumer は `collection_grid_restore_snapshot` (1284付近)、
`collection_grid_parent_navigation` (1347付近)、`collection_outer_navigation_origin` (1708付近)、
root 再適用時の restore_anchor → selected (3745付近)。
root の再インストールが必要な場合はそれ以前に選択復元が走るが、上の同一 root 再利用例だけで
「全 caller / 全 action で lock 解放以外は不変」という主張を否定できる。

このため、利用者の指定「変わるなら、テストは書かずに止める」に従う。
OuterGrid の不変テストや挙動を維持する分岐は追加しない。前回の F4 差分を採用するか、
対象 action をどう扱うかは設計担当と統括の判断待ち。こちらで仕様変更や緩和策を選ばない。

prepared_pages=None の 32571 / 35016→45977 / 45724 / 45996 は今回の変更分岐に来ないことを確認済みだが、
通知・履歴・位置・全画面の四観点を各 caller ごとに満たす既存テストの対応付けと、不足テストの追加は
この停止により未完了。前回挙げた関連18件を四観点の確認完了の証拠とは扱わない。
今回追加したテストはゼロなので、新しい全名・filter はない。前回の `agy_f4_` 2件と既存 filter は変更していない。
cargo・コンパイル・テスト・mutation・製品起動・コミット・ブランチ切り替えは未実施。独立レビュー未受領。

#### F4 続行: OuterGrid の案1採用と None 4経路の検査（2026-12-14）

統括判断（利用者が伝達）: OuterGrid の拒否時に B ではなく A の位置を保つ案1を採用。
v6.1 の「表示A・記録した位置B」は守るべき使い勝手ではなく不整合であり、拒否が重なるまれな経路。
通常操作を不便にする変更ではなく、利用者への事前相談は不要と判断した。
上の停止は解除され、位置をBへ確定させる特例は追加しない。これは独立レビューの受領を意味しない。
今回の変更はテストと文書だけ。製品コードの追加変更はない。

##### OuterGrid の追加テスト（未実行）

- 全名: `app::collection_navigation::pdf_navigation_1067_tests::agy_f4_legacy_collection_pdf_outer_grid_refusal_preserves_source_and_next_origin`
- 既存の F4 fixture を PdfAdmissionRefusalAction の3種類で共有する。
  従来の通常 / outer slideshow 2件の期待値は保ち、OuterGrid だけを追加。
- 独立 CollectionRoot context の root 一覧で A を選び、実 `start_collection_outer_grid_navigation` →
  actor / root preparation / PDF preflight を通す。実 ready を再配送する直前に既存 sidecar fixture で拒否を作る。
  navigation=None / action の lock 所有=false / lock なし / holdover なしを preflight 時点で検査する。
- 拒否後は通知一回（DocumentOpenBusy）、全画面なし、元 items / 世代 / 選択の保持、Root 位置を検査。
  `collection_grid_restore_snapshot` の全体比較と A の entry_id / source_key の明示照合で、
  一覧の選択の復元先も A のままであることを検査する。履歴 snapshot・scroll offset も不変。
  physical child の親移動が発生せず、PDF / sidecar / 構成 / 変換の再開予約・queued steps・後続 pending がないことを検査する。
- 注入した sidecar 状態だけを除き、次の実 OuterGrid 要求の origin が A であること、
  その worker が返す移動先が再び B であることを検査する。lock は取得せず、helper の非所有 action 終端を通る。
  main / 兄弟には別の lock / holdover / PDF 再開予約 / queued steps を置いた既存 fixture を使い、
  items・世代・選択・全画面・lock・texture・予約・pending・兄弟の窓 binding の不変を比較する。
- 修正前に落ちる理由: 拒否を Loaded とすると session.position が PhysicalSource(B) に変わり、
  Root の検査と A の restore snapshot 検査が失敗する。次の外側移動の origin も B になる。
  mutation は実施していない。

##### None の4経路: 既存テストの対応と不足の補完

既存関連テストを caller の分岐まで追った。下表の既存テストはいずれも一部の観点を検査しているが、
通知・履歴・位置・全画面の四観点をそろえた既存証拠は見つからなかったため、各経路に1件ずつ補完した。
既存テストを変更・弱体化せず、`source_kind_open_418.rs` 末尾の共通 fixture で4つの入口だけを分ける。

| caller（実装前の行番号） | 既存関連テスト（全名）と確認できる範囲 | 四観点を補完する追加テスト（全名、未実行） |
| --- | --- | --- |
| 32571: 分類後 DirectScan::Pdf | `app::tests::auto_aspect_first_decision::auto_aspect_classified_document_keeps_open_and_refresh_reasons_418`。DirectScan の分類継続・採用場所・入力由来を検査。通知・履歴・全画面の一体検査はない | `app::tests::source_kind_open_418::agy_f4_none_classified_pdf_preserves_open_outcomes` |
| 35016 → 45977: 汎用ロードの文書分岐 → wrapper | `app::collection_grid::tests::collection_pdf_password_cancel_keeps_root_and_retry_commits_once`。汎用ロード→文書→password取消/再試行の root 位置・履歴・一度だけの採用を検査。通知数・全画面の明示検査はない | `app::tests::source_kind_open_418::agy_f4_none_generic_pdf_preserves_open_outcomes` |
| 45724: owned_with_source_kind | `app::tests::source_kind_open_418::legacy_pdf_password_retry_keeps_enumerated_file_proof_418`。既知Fileの Legacy 再試行で分類を増やさず列挙へ進むことを検査。四観点の終端検査はない | `app::tests::source_kind_open_418::agy_f4_none_owned_pdf_preserves_open_outcomes` |
| 45996: owned_with_restore | `app::tests::smart_folder_transition_tests::section1339_direct_password_retry_keeps_same_navigation_until_single_adoption`。Direct retry から同じ navigation を採用し位置・履歴を一度だけ確定することを検査。通知数・全画面の明示検査はない | `app::tests::source_kind_open_418::agy_f4_none_restored_pdf_preserves_open_outcomes` |

追加4件の共通の検査内容:

- 実親フォルダ A を採用後、同じ2ページの cold PDF B を開く。
  Classified は未知種別から受付し、保留中 continuation が `DirectScan::Pdf` であることを検査して実 classifier を完了させる。
  Generic は分類済みFileの汎用ロード入口、Owned は既知Fileの owned 入口、Restore は
  元 navigation を保持した EpubOpenRestore を渡す入口を呼ぶ。
- いずれも列挙が pending の ColdCandidate で、restore が adoption を持つことを検査。
  この時点では A の items / 世代・現在位置・履歴を保持し、通知0回・全画面なし。
- 既存 TestPdfEnumeratePool の2ページ応答だけを返し、実 poll / adoption / hydration を進める。
  B の2ページ・ページ0の選択・現在位置B、履歴の増加一件・戻る先A・forward空、通知0回・全画面なしを検査する。
  再pollでも履歴を増やさず、選択・通知・全画面が同じであることを検査する。
- 同期 prepared_pages=Some は使わず、修正前後で同じ結果を期待する回帰である。
  この実装担当はテストを実行していないため、「前後で同じ実測結果を得た」とは報告しない。
  必要なら runner で F4 の同期 Loaded/Refused 変換だけを mutation し、None 4件が変わらないことも照合できる。

追加5件だけの nextest filter:

```text
test(agy_f4_legacy_collection_pdf_outer_grid_refusal_preserves_source_and_next_origin) | test(agy_f4_none_)
```

F4 全7件（前回2件＋今回5件）:

```text
test(agy_f4_)
```

既存 caller 証拠と §1.1067 を含む filter（前段の既存関連範囲にも追加できる）:

```text
test(agy_f4_) | test(section1067_) | test(auto_aspect_classified_document_keeps_open_and_refresh_reasons_418) | test(collection_pdf_password_cancel_keeps_root_and_retry_commits_once) | test(legacy_pdf_password_retry_keeps_enumerated_file_proof_418) | test(section1339_direct_password_retry_keeps_same_navigation_until_single_adoption)
```

cargo・コンパイル・テスト・mutation・確認ビルド・製品起動・コミット・ブランチ切り替えは未実施。
独立レビューは未受領。前回の停止と未完了の記録はその時点の履歴として残し、今回の実装・検査範囲は本追補を正とする。

設計担当の共有 runner の結果 (2026-12-14): `test(agy_f) | test(section1067_)` 31 件すべて成功。前回の広い filter (775 件) は 2 件失敗したが、拒否後に `fullscreen_idx=None` のまま全画面用 Ctrl handler を直接呼んだテストの誤りで、A を通常の API で開き直してから Ctrl 移動する形に直した (製品コードは変更なし)。mutation (同期 caller の `Err(reason) => Refused(Admission(reason))` を `Err(_) => Loaded` に置換) では `test(agy_f4_)` 7 件中、F4 本体 2 件と OuterGrid 1 件が失敗し、None 4 件は成功 (想定どおり、None 経路は新しい拒否へ到達しない)。ソースは修正後へ復元済み。独立レビューは未受領。

F4 の独立レビュー (2026-12-14、`09a7266fb`、F1・F2 と同じレビュー担当の会話 `01a26fd1-4de2-7a82-af19-dc87a2a4adbb`、Sol xhigh read-only): **ACCEPT** (P1〜P3 なし)。統括の確認 2 点について、prepared_pages=None の 3 か所と wrapper の入口は同期結果判定へ入らず、非所有の lock・pending を新たに解放・消去する経路は無い、各 caller に少なくとも 1 件の検査がある、と判定。「症状パッチではなく構造的修正である」に **AGREE**: 「採用拒否を発生元から所有者へ正確に返し、その所有者の既存終端で終了させる修正です。」 上記の「未受領」の記述はレビュー前の記録として残す。

#### §1041b 系 repaint テストの metadata worker 完了待ち（2026-12-14、v6.2）

テスト準備の前提を修正する。設計担当の計装では、32 並列 × 16 回の負荷で3回失敗し、
計装できた2件とも `open_fullscreen` が起動した metadata worker の遅延が原因だった。
worker は結果を送信した後に、測定対象と同じ Context の ROOT へ repaint を要求する。
既存の settle / quiet / clear は worker の終了を待たず、その repaint が測定フレームに入り、
無関係な owner は idle という検査が間欠的に失敗していた。製品では metadata_pending 中に
毎フレーム repaint するため、今回の修正はテスト準備だけで、製品コードは変更しない。

`manual_nav_wrap.rs` に `rar_boundary_finish_metadata_worker` を追加した。
metadata_pending があれば30秒の recv_timeout で結果を待ち、同じ受信口の Disconnected で
送信後の repaint まで終わったことを確認する。結果は新しい channel に戻し、通常の
`poll_metadata_load` が取り込める状態を保つ。最初から Disconnected なら何もしない。
Timeout と余分な結果は理由付きでテストを失敗させる。sleep・retry・既存アサートの緩和は加えない。
呼び出しは `section1041b_repaint_chain` と `rar_boundary_repaint_fixture` の2か所で、
どちらも DFS 結果の再配送後、準備の最後の `rar_boundary_clear_repaint` の直前に置く。
後者を共有する DFS handoff と pending preflight のテストにも適用される。

独立レビュー: 未受領。実装担当はコンパイル・テスト・cargo fmt を実行していない（今回の指示による）。
設計担当の共有 runner（`manual_nav_wrap::` を 32 並列、2026-12-14）: 修正後は計 152 回の反復で元の失敗 0 回、呼び出し 2 行を外すと 16 回中 2 回が元の失敗（`section1041b_direct_repaint_chain_without_input`）。修正後の 72 回中 4 回、章のある B の最後から C へのホイール移動の段で別の間欠の失敗（全画面が閉じ lock が外れ、実行中の要求も通知も無いまま止まる）が出た。この修正が待つのは A の worker だけで、その段の原因は調査中。
独立レビュー（2026-12-14、`d45464f2e`、レビュー担当の会話 `01a26fd1-4de2-7a82-af19-dc87a2a4adbb`、Sol xhigh read-only）: **ACCEPT**（P1〜P3 なし）。既存アサートは維持、sleep・retry・失敗条件の緩和なし、sender の切断は repaint 要求の発行完了の証拠、結果の再投入で production の `poll_metadata_load` は不変、と判定。上の「独立レビュー: 未受領」はレビュー前の記録。
確認対象の nextest filter: `test(section1041b_) | test(rar_preflight_repaint_)`。
