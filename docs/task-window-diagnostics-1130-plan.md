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
- 通常ログは**起動のたびに作り直す** (truncate)。16 MB を超えると `mimageviewer.log.bak` へ 1 世代だけ退避する。
  したがって報告者には「mIV を**再起動する前に** `mimageviewer.log` と `mimageviewer.log.bak` を送ってほしい」と伝える。
- 行の頭は `[TaskWindow]`。続けて `window=<種類> event=<出来事>` と、出来事ごとの値を `key=value` で並べる。
  種類と出来事・理由は enum で型付けし、`Debug` / 専用の `as_str()` で書く (文字列の寄せ集めにしない)。

## 3. 型

```text
enum TaskWindowKind { VideoUpscaleTasks, CaptionProgress, AutoTagProgress, TranscriptProgress }

enum OpenCause  { Menu, Registered, Unattributed }     // 印が false→true になった原因
enum CloseCause { CloseButton }                         // 印が true→false になった原因 (動画アップスケールの窓は × だけ)

enum DrawOutcome {                                      // 描いたフレームの egui の結果の分類
    NotReturned,   // Window::show が None を返した
    Collapsed,     // InnerResponse.inner が None (タイトル行だけ)
    ZeroSize,      // 返った矩形の幅か高さが 1 未満
    OffScreen,     // 返った矩形が ctx.content_rect() と交わらない
    Visible,       // 上のどれでもない
}

enum NotShownReason { NoJob }                           // 進捗の窓がメニューで選ばれても開かなかった理由
```

## 4. 出す行 (毎フレームは出さない)

動画アップスケールのタスクの一覧 (`window=VideoUpscaleTasks`):

| event | いつ | 値 |
| --- | --- | --- |
| `menu_request` | メニュー「アップスケールタスク表示」を選んだとき (**毎回、抑制なし**) | `was_open`、下の「観測の束」 |
| `opened` | 窓の関数の入口で印が false→true に変わったのを見たとき | `cause` (`OpenCause`) |
| `closed` | 窓の × で印が true→false になったとき | `cause` (`CloseCause`)、最後の観測の束 |
| `outcome` | 描いたフレームの `DrawOutcome` が前回と変わったとき。開いた直後の最初の描画は必ず出す | `outcome`、矩形、画面 |
| `after_menu` | `menu_request` の後、最初に窓を描いたフレームで 1 回 (`outcome` の重複除けに関係なく出す) | 観測の束 |

観測の束 (`menu_request` / `closed` / `after_menu` に付ける):
`frame` (今の `frame_counter`)、`last_drawn_frame`、`last_outcome`、`rect` (egui が最後に返した窓の矩形)、
`content_rect`、`minimized`・`focused` (`ctx.input(|i| i.viewport())`)、`ppp`、
`area_visible` (`memory.areas().is_visible(layer)`)、`top_middle` (Middle 層の一番上がこの窓か)、
`center_layer` (`ctx.layer_id_at(rect.center())` がこの窓か、別の層ならその Id)、`tasks` (件数)、`running` (実行中のタスクがあるか)。

`after_menu` が出ない (= `menu_request` の後に窓を一度も描いていない) こと自体も手がかりになる。
これは窓の関数が呼ばれていないことを示す (描画の経路の手前で戻っている)。

進捗の窓 (文字起こし・説明文・自動タグ、`window=TranscriptProgress` 等):

| event | いつ | 値 |
| --- | --- | --- |
| `menu_request` | ツールメニューの進捗の表示のコマンド (`ToolsShow*Progress`) を選んだとき (毎回) | `was_open`、`job` (処理があるか) |
| `not_shown` | 印が立っているのに処理が無く、窓の関数が印を下ろしたとき (= メニューで選んでも開かなかった) | `reason=NoJob` |

### 4.1 進捗の窓を含めるかの判断

含める。ただし範囲は「メニューの要求」と「処理が無いので開かなかった」の 2 行だけにする。
報告の「リスト」がどの一覧か分からない (§3)。進捗の窓は処理が無いとメニューで選んでも開かない設計なので、
報告の「メニューから選んでも反応がない」がこれらに当たるなら、この 2 行で判別できる。
処理の終わりで自動で閉じる経路・Esc で閉じる経路は今回足さない。完了は既存の通知が出ており、
「再起動で戻った」はこれらの窓では説明できない (§3) ので、調べる向きを変える情報にならない。

## 5. 重複除けと抑制の条件

- 重複除けは `outcome` の行だけ (前回の `DrawOutcome` と同じなら出さない)。印が false→true に変わったら
  前回の値を消すので、開いた直後の最初の描画は必ず出る。
- 調べたい行 (`menu_request`) は重複除けにも観測値にもよらず毎回出る。`after_menu` も重複除けに関係なく出る。
  抑制の条件を調べる対象の信号 (矩形・折りたたみ・重なり) に依存させない。
- 重なり (`center_layer`・`top_middle`) は毎フレームの分類に入れない (ツールチップやメニューが重なるたびに
  行が増えるため)。観測の束を出すときだけ計る。
- 毎フレームの費用は、窓を描いているフレームでの矩形の比較と数値の保存だけ。

## 6. 置き場所

- 型・観測値の保持・行の組み立ては新しいモジュール `src/ui_dialogs/task_window_diag.rs` に集める。
  App には観測値を持つフィールドを 1 つ足す。行の組み立ては純粋関数にして、テストから直接呼べるようにする。
- 呼ぶ場所: `show_video_upscale_tasks_window` (入口・描画の後・× のとき)、`register_current_video_upscale_task`
  (`OpenCause::Registered` を記録)、`ui_main.rs` のメニューの 4 つのコマンド (`menu_request`)、
  3 つの進捗の窓の関数の「処理が無いので印を下ろす」分岐 (`not_shown`)。
- 印への書き込みと描画の順・条件は変えない。

## 7. テスト (handler-level、`logger::capture_for_test`)

1. メニューのコマンドで `menu_request` が毎回出る (印がすでに立っていても出る。`was_open` が正しい)。
2. 窓を描き続けても `outcome` は変わったときだけ出る (同じ状態の 10 フレームで 1 行)。
3. 折りたたむと `outcome=Collapsed` が 1 行出る。× で閉じると `closed cause=CloseButton` が出る。
4. 閉じて開き直すと、最初の描画で `outcome` がまた出る (重複除けが引き継がれない)。
5. `menu_request` の後の最初の描画で `after_menu` が 1 回だけ出る。
6. 登録で開くと `opened cause=Registered`、メニューで開くと `opened cause=Menu`。
7. 進捗の窓: 処理が無い状態でメニューを選ぶと `menu_request job=false` と `not_shown reason=NoJob` が出る。
   処理がある状態では `not_shown` は出ない。
8. 動きが変わらないこと: 既存の窓のテスト (`ui_dialogs::video_upscale` / `caption_job` / `auto_tag_job` /
   `transcript_job`) がそのまま通る。

## 8. まれな失敗

ログの書き込み失敗は既存の logger の扱いのまま (割り切り)。この機能のための回復処理は足さない。
