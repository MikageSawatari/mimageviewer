# タスクの一覧の窓の診断ログ (§1.1130 案 1)

正本の調査: [全画面からのメイン専用ダイアログとタスク一覧](fullscreen-main-dialog-1129-1130-plan.md) §3。
利用者の決定 (2026-12-18、統括の案 1): **推測で直さない。動きは一切変えず**、タスクの一覧の窓を
開いた・閉じた・描かなかった理由を型付きでログに残す。報告者には、また起きたらログを送ってほしいとだけ伝える。

## 1. 目的と範囲

5ch >>185 の「約 2 日起動後に一覧がメニューから開けない (再起動で戻る)」は、コードの読みでは原因の候補が無い。
次に起きたとき、ログの数行で次を切り分けられるようにする。

- メニューの要求が届いたか。届いた時点で窓の印 (`show_video_upscale_tasks`) はもう立っていたか。
- 窓は毎フレーム描かれていたか (最後に描いたフレームと今のフレームの差)。
- egui が返した窓の矩形・折りたたみ・画面の大きさ・最小化・重なり順 (一番上か、中心を覆う別の層があるか)。
- 印を下ろしたのは誰か (窓の × / 起動以降一度も開いていない)。

**動きは変えない**: 窓の描画・印の読み書き・egui への指定 (Id・open・constrain など) は今のまま。
足すのはログの出力と、ログのための観測値の保持だけ。窓を前面へ移す・開き直す・位置を直すなどの手当ては入れない。

## 2. 出力先と書式

- 出力先は既存の通常ログ `crate::logger::log` (`%APPDATA%\mimageviewer\logs\mimageviewer.log`、
  ポータブル版は `<exe のフォルダ>\data\logs\`)。perf ログ (`perf::event`) は既定で無効なので使わない。
- 通常ログは**起動のたびに作り直す** (truncate)。作り直す前に前回の分を `mimageviewer.log.prev` へ写す
  (`src/logger.rs` `LogFile::open`)。16 MB を超えると `mimageviewer.log.bak` へ 1 世代だけ退避する。
  報告者には「`logs` フォルダの `mimageviewer.log`・`mimageviewer.log.prev`・`mimageviewer.log.bak` を送ってほしい。
  できれば mIV を再起動する前に。再起動した後なら 1 回目の再起動までは `.prev` に残る」と伝える。
- 行の頭は `[TaskWindow]`。続けて `window=VideoUpscaleTasks event=<出来事>` と、出来事ごとの値を `key=value` で並べる。
  出来事・原因・分類は enum で型付けし、専用の `as_str()` で書く (文字列の寄せ集めにしない)。

## 3. 型

```text
enum TaskWindowEvent { MenuRequest, Opened, Closed, Outcome, AfterMenu, AfterMenuSettled, NotShown }

enum OpenCause  { Menu, Registered, Unattributed }     // 印が false→true になった原因
enum CloseCause { CloseButton }                         // 印が true→false になった原因 (この窓は × だけ)
enum NotShownReason { FlagOff }                         // メニューの要求の後、窓の関数の入口で印が下りていた

struct DrawFlags {                                      // 描いたフレームの egui の結果。互いに独立に持つ
    returned: bool,      // Window::show が Some を返した
    visible: bool,       // Response::visible() (初回・寸法未確定の sizing pass では false)
    sizing_pass: bool,   // 寸法を測るだけのフレーム。この版の egui は Area が visible: !sizing_pass を立て、Window がその Response を返すので
                         // Some のときは !response.visible() で決まる (設計レビュー 2 回目で確認)。None は NotReturned
    collapsed: bool,     // InnerResponse.inner が None (タイトル行だけ)
    zero_size: bool,     // 返った矩形の幅か高さが 1 未満
    off_screen: bool,    // 返った矩形が ctx.content_rect() と交わらない
}
// 行に書く分類 (DrawClass) は DrawFlags から決める: NotReturned / SizingPass / Collapsed / ZeroSize /
// OffScreen / InBounds。"InBounds" は「矩形が画面内にあり折りたたまれていない」だけを意味し、
// 実際に見えていることは保証しない (重なりは §4 の観測の束で別に見る)。行には DrawFlags の各値も書く。
```

## 4. 出す行 (毎フレームは出さない)

開く原因は、窓の関数の次の入口までに最初に記録した要求を保つ。同じ pass の後続要求では上書きせず、
入口で原因を消費・消去する (すでに開いていて `opened` が出ない入口でも消去する)。

| event | いつ | 値 |
| --- | --- | --- |
| `menu_request` | メニュー「アップスケールタスク表示」を選んだとき (**毎回、抑制なし**) | `was_open`、観測の束 |
| `opened` | 窓の関数の入口で印が false→true に変わったのを見たとき | `cause` (`OpenCause`) |
| `closed` | 窓の × で印が true→false になったとき | `cause` (`CloseCause`)、観測の束 |
| `outcome` | 描いたフレームの `DrawFlags` が前回と変わったとき。開いた直後の最初の描画は必ず出す | `class`、`DrawFlags`、矩形、画面 |
| `after_menu` | `menu_request` の後、最初に窓の関数に入ったときに 1 回。印が false でも、`Window::show` が None でも出す | `show` (`NotCalled` / `NoneReturned` / `Returned`)、観測の束 |
| `after_menu_settled` | 要求時の `ctx.cumulative_frame_nr()` から **2 フレーム以上進んだ**最初の窓の関数の入口で 1 回 (閉じたメニューの層が可視集合から抜けた後。同じフレームの再 pass では出さない。再描画の要求は足さない) | `show`、観測の束 |
| `not_shown` | `after_menu` / `after_menu_settled` を出す入口で印が false だったとき、その行に**加えて** | `reason=FlagOff` |

`after_menu` が出ない (= `menu_request` の後に窓の関数へ一度も入っていない) ときは、「窓の関数に届いていない」
**か**「ログ自体が落ちた」のどちらかとして読む (原因の断定には使わない)。

観測の束 (`menu_request` / `closed` / `after_menu` / `after_menu_settled` に付ける):

- 描画: `frame` (今の `frame_counter`)、`last_drawn_frame`、`last_class`・最後の `DrawFlags`、`rect` (egui が最後に返した窓の矩形)、
  egui の記憶にある Area の矩形 (`memory.area_rect`)。
- 画面: 今の `content_rect`・`ppp`・`native_ppp`・`minimized`・`focused` と、**最後に描いたときの**同じ値を分けて書く。
  さらに窓を開いてからの回数: `minimized_seen` (最小化を見たフレームの数)、`screen_size_changes`、`ppp_changes`。
  (最小化中は egui-winit が画面の大きさを渡さず egui は前の矩形を保つので、復帰後の値だけでは途中の変化が分からない。)
- 重なり: `visible_last_frame`・`area_visible` (`Areas::visible_last_frame` / `is_visible`、後者は前回と今回の和集合)、
  可視で親を持たない Middle 層の中でのこの窓の順位 (`rank_from_top` / `visible_middle_count`)、
  窓の中心のヒット先 (`ctx.layer_id_at` の Order・Id、この窓か)、modal 層の有無 (`memory.top_modal_layer()`)。
  `layer_id_at` は操作できる層だけを見て modal で置き換わることがある。メニュー自身が上に重なって見える場合もあるので、
  `after_menu_settled` の値と合わせて読む。
  層の Id は `id.value()` を 16 桁の16進数 (`{:016x}`) で記録し、配布版でも省略しない。
- 処理: `tasks` (件数)、`running` (実行中のタスクがあるか)、`paused`。

### 4.1 進捗の窓 (文字起こし・説明文・自動タグ) は今回入れない

設計レビュー 1 回目 (Astra) の指摘で前提を改めた。進捗の窓のメニュー項目は、処理が無いと押せない状態で描かれ、
「作成中の…はありません」のツールチップが出る (`src/ui_tools_menu.rs` の `ToolsShow*Progress`、`ui_main.rs` の
`*_progress_available`)。クリックはコマンドに届かないので、「処理が無いので開かなかった」の行は実際のメニュー操作では出ない。
押せない項目を押した証拠を取るには入力の読み取りを新たに足す必要があり、範囲に見合わない。
処理がある間に窓が見えなくなる読み方は動画アップスケールの窓と同じ形なので、今回のログで形が分かってから
同じ観測を広げるかを決める。また「再起動で戻った」はこれらの窓では説明できない (§3 の正本) ので、
今回入れなくても調べる向きは変わらない。

## 5. 重複除けと抑制の条件

- 重複除けは `outcome` の行だけ (前回の `DrawFlags` と同じなら出さない)。印が false→true に変わったら
  前回の値を消すので、開いた直後の最初の描画は必ず出る。
- `outcome` の「変化」の行だけに上限を付ける: 60 秒あたり 10 行まで (時刻は `ctx.input(|i| i.time)`)。超えた分は数だけ数え、
  次に出す `outcome` の行に `suppressed=N` として書く。**開いた直後の最初の `outcome` は上限の対象外**で必ず出し、
  抑制した件数はそこへも引き継ぐ。抑制中も最新の `DrawFlags` と観測値は更新する。`menu_request` / `opened` / `closed` / `after_menu*` /
  `not_shown` は上限の対象外。
- 調べたい行 (`menu_request`・`after_menu*`) は重複除けにも上限にも観測値にもよらず毎回出る。
  抑制の条件を調べる対象の信号 (矩形・折りたたみ・重なり) に依存させない。
- 重なりは毎フレームの分類に入れない (ツールチップやメニューが重なるたびに行が増えるため)。観測の束を出すときだけ計る。
- 毎フレームの費用は、窓を描いているフレームでの数値の比較と保存だけ。

## 6. 置き場所

- 型・観測値の保持・行の組み立ては新しいモジュール `src/ui_dialogs/task_window_diag.rs` に集める。
  App には観測値を持つフィールドを 1 つ足す。行の組み立てと分類は純粋関数にして、テストから直接呼べるようにする。
- 呼ぶ場所: `show_video_upscale_tasks_window` (入口・描画の後・× のとき)、`register_current_video_upscale_task`
  (`OpenCause::Registered` を記録)、`ui_main.rs` のメニューのコマンド `VideoShowUpscaleTasks` (`menu_request`)。
- 印への書き込みと描画の順・条件、egui への指定は変えない。観測のための egui の呼び出しは読み取りだけにし、
  `ctx.memory` の closure の中で `ctx` を呼ばない (再帰ロックで固まる)。

実装の補足 (2026-12-18、コンパイル・テスト・独立実装レビューは未実施):
- 観測の束を集める App メソッドも `task_window_diag.rs` に置く。handler-level テストは
  `video_upscale_diag_tests.rs` (video_upscale の子モジュール)、純粋な分類・抑制のテストは
  `task_window_diag.rs` 内。いずれも `cfg(all(test, windows))`、名前に `task_window_diag` を含む。
- 順位は公開 API `Memory::layer_ids()` (奥から手前の順) を Middle・`is_visible`・親なしで絞り、
  逆順でのこの窓の位置を `rank_from_top` に記録する (0 が一番上、含まれなければ `None`)。
  `visible_middle_count` は同じ集合の件数、`top_middle_is_window` は順位が 0 かで決める。
- 実メニューのテストは本番の `render_menubar` とタスク窓を同じ harness に描き、既定配置の上のメニューから
  項目をクリックする。開いていないときの最初の要求と開いたままの再要求を分けて検査する。
  メニュー popup が中心を覆う配置の試験は別に保持する。
  `NoneReturned` は post-show handler を直接呼ぶ試験で補い、通常描画・折りたたみ・× は実 Window を使う。

## 7. テスト (handler-level、`logger::capture_for_test`)

1. メニューのコマンドで `menu_request` が毎回出る (印がすでに立っていても出る。`was_open` が正しい)。
   可能なら実際のメニュー (ツール/動画のメニューの「アップスケールタスク表示」のクリック) から窓の描画まで通す。
2. 窓を描き続けても `outcome` は変わったときだけ出る (同じ状態の 10 フレームで 1 行)。
3. 初回の sizing pass は `class=SizingPass` (または `visible=false`) で記録され、`InBounds` と誤らない。
   次の本当に描くフレームで `outcome` がもう 1 行出る。
4. 折りたたむと `outcome class=Collapsed` が 1 行出る。折りたたんだまま再度メニューを選ぶと `menu_request was_open=true`
   と `after_menu` に `collapsed=true` が出る。
5. × で閉じると `closed cause=CloseButton`。閉じた直後にメニューで開き直すと `opened cause=Menu` と最初の `outcome` が出る
   (重複除けが引き継がれない)。
6. `after_menu` と `after_menu_settled` はメニューの要求 1 回につき 1 回ずつ。同じフレームの再 pass (`ctx.cumulative_frame_nr()` が同じ)
   では `after_menu_settled` を出さない。メニューの popup と一覧の中心が重なる配置で、`after_menu_settled` の中心のヒット先が
   メニューではない。印が false の入口では `after_menu show=NotCalled` と `not_shown reason=FlagOff` の両方が出る。
7. 登録で開くと `opened cause=Registered`。
8. 別の窓をこの窓の中心に重ねてメニューを選ぶと、観測の束の中心のヒット先がこの窓ではないと出る。
9. 倍率 (`ppp`) を変えた後のメニューの要求で `ppp_changes` が増えている。
10. `outcome` の上限: 状態を交互に変え続けても 60 秒あたり 10 行まで、次の行に `suppressed` が付く。上限に達した後に
    閉じて開き直すと最初の `outcome` は出る (抑制件数を引き継ぐ)。上限に達した後のメニューの要求でも `menu_request`・`after_menu*` は出る。
11. 動きが変わらないこと: 観測を入れた後も、窓の層の順位・入力の消費が変わらない (ログを読む前後で同じ)。
    既存の窓のテスト (`ui_dialogs::video_upscale`) がそのまま通る。

## 8. まれな失敗

ログの書き込み失敗は既存の logger の扱いのまま (割り切り)。この機能のための回復処理は足さない。

## 9. 設計レビューの記録

- 1 回目 (Astra / high、2026-12-18): ACCEPT_WITH_CHANGES。P1 2 件 (初回の sizing pass を見えていると誤記録する、
  進捗の窓はメニュー項目が押せないので予定の 2 行が出ない)、P2 3 件 (重なりの観測の意味、画面の履歴、
  `after_menu` の欠落の読み方)、P3 3 件 (`outcome` の上限、テストの追加、`.prev` の回収) をすべて反映した。
- 2 回目 (Astra / high、2026-12-18): ACCEPT_WITH_CHANGES、P1 なし。P2 2 件 (`after_menu_settled` を 2 フレーム後にする、
  初回の `outcome` を上限の対象外にする)、P3 1 件 (`FlagOff` のときの出力) を反映した。sizing pass の取り方・重なりの
  読み取り・`i.time` の時計は妥当と確認された。

## 10. 実装レビューの記録

- 実装: Codex Sol / high (8dfff3b5c、テストのコンパイル直しは設計担当)。
- 1 回目 (Astra / high、2026-12-18): ACCEPT_WITH_CHANGES、P1 なし。P2 1 件 (実メニューのテストが本番の分岐を通っていない)、P3 3 件 (重なりと入力のテストが弱い、同じ pass で開く原因が上書きされる、層の Id が配布版で短縮される)。並行で agy (gemini-4-neon-high) の第 3 の意見: ACCEPT_WITH_CHANGES、P1 なし。P2 1 件 (重なりの値が未検査)、P3 2 件 (折りたたみのテストの部分一致、FlagOff の個別検査)。どれもコードで確かめて事実、今回の差分のテストの弱さ。すべて直した (8c6513583)。
- 2 回目 (Astra / high、2026-12-18): ACCEPT、指摘なし。

## 11. 実機確認の記録

- 2026-12-18、サブ PC (DESKTOP-4060TI、1920×1200・100%) で、master @ c458772b4 の build-dev を使った。観測者はサブ PC の Claude。
  依頼文は `C:\home\mimageviewer-subpc\v640n\1130\brief-subpc-1130.md`、返却は同じフォルダの `results-return\` (report-1130.md と写真・ログ・`tw-*.txt`)。
  操作はすべてマウスで、キーは送っていない。アップスケールはキューを一時停止してから登録し、変換は走らせていない (`[VideoUpscale]` の行は 0 件、出力のファイルも無し)。
- 確かめた 20 手順のうち 19 は依頼文の期待どおり。
  - メニューで開く: `menu_request was_open=false` → `opened cause=Menu` → `outcome` → `after_menu` → `after_menu_settled`。
  - 折りたたみ・広げる: `outcome class=Collapsed` / `class=InBounds` が 1 行ずつ。窓を動かしただけでは行は増えない。
  - 折りたたんだままメニューで選ぶ: `menu_request was_open=true last_class=Collapsed last_collapsed=true` と `after_menu` / `after_menu_settled` だけ。窓は折りたたまれたままだった (サブ PC の観察。メニューは開いている印を立てるだけ、というコードの読みと合う)。
  - × で閉じる: `closed cause=CloseButton`。折りたたんだまま閉じると `last_class=Collapsed`。閉じている間は行が増えない。
  - 最小化と最大化: 最小化の間に `outcome` は出なかった。戻した後のメニューでは `minimized_seen=4` (最小化中も描画の処理が回っていた)。最大化すると `screen_size_changes=1`、`content_rect` が 1280×800 から 1920×1129 に変わった。
  - 登録で開く: `opened cause=Registered` → `outcome class=InBounds`。`menu_request` は出ない。外して閉じた行は `tasks=0 paused=true`。
  - 起動し直す: 前回の 35 行が `mimageviewer.log.prev` に残り、新しい `mimageviewer.log` には窓を開くまで `[TaskWindow]` の行が無い。開いた行の `last_class=Unknown`、一時停止は `paused=true` のまま保存されていた。
  - `ERROR` の行は無し。
- 期待と違った 1 点は、依頼文の期待の書き方の誤りで、製品の問題ではない。
  - 新しく作られた窓 (A-1 と、起動し直した後の G-6) では、`outcome class=SizingPass` → `after_menu` → `outcome class=InBounds` → `after_menu_settled` の順になった。依頼文は 2 つの `outcome` が `after_menu` より前に出るように書いていた。
  - コードでは、`show_video_upscale_tasks_window` が同じ呼び出しの中で `observe_draw` (`outcome`) の後に `log_video_upscale_tasks_after_menu` (`after_menu`) を出す。メニューを選んだフレームは窓の最初の大きさを測る pass (`SizingPass`) で、`InBounds` は次のフレーム、`after_menu_settled` はその次。§4 の表のとおり、`after_menu` は要求の後に最初に窓の関数へ入ったとき、`after_menu_settled` は 2 フレーム以上進んだときに出るので、この並びは設計どおり。
  - 窓が既に作られていた C-4・D-3 では `SizingPass` が出ず、`outcome` → `after_menu` の順だった。これも同じ読みで説明できる。
- 起動し直した後の窓が前回の位置ではなく既定の位置 (左上 16,16) に出たのは、今回の変更と関係のない元からの動き。
  mIV は eframe を `persistence` の feature 無しで使っている (`Cargo.toml` の eframe の features)。そのため、egui の記憶 (窓の位置・折りたたみ) は終了をまたいで残らない。1 回の起動の中では、閉じて開き直しても位置は残る (C-4 で確認)。
- 依頼文の確認範囲から外したもの (ユニットテストでは確認済み): `not_shown reason=FlagOff` (通常の操作では起きない)、60 秒に 10 行の上限と `suppressed=` (マウスの操作では作れない)、`OffScreen` / `ZeroSize` / `NotReturned` (今回の最小化でも出なかった)。
- サブ PC の観察では、新しく作られた窓はメニューバーのすぐ下に出て、メニューバーには重ならなかった (ツールバーには重なる)。`rect=[16.0,16.0,...]` は egui の画面の座標で、メニューバーより下にある。
