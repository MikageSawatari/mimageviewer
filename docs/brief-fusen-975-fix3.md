# §1.975 付箋ボード 修正 3 — 実装指示

設計担当 (ClaudeCode) → 実装担当 (Codex gpt-6.1-sol / high)。正本は `docs/reference-board-975-plan.md`。
サブ PC 試験 fusen975-p4 (becc9e91c) の結果から。統括の了解 (2026-12-04)。
この指示書は節ごとに足していく。§1 (通知が付箋の裏に回る) を先に出す。§2 (通知の表示時間) と §3 (クリックで消す) は利用者の回答 (統括経由、2026-12-04) を受けて足した。

## 守ること

- cargo は `cargo fmt` (引数なし) だけ。ビルド・テスト・コミットは設計担当が行う。
- 遅延・再試行・タイマーでの置き直し・一括 reset で症状を消さない。判定は 1 か所に書く。
- まれな失敗は既定の割り切り (ログだけ)。回復の仕組みを足さない。
- テストでは、存在する型・命令・API だけを使う。足したテストが使う名前を定義と照らしてから終える。
- 計画書の該当節を更新し、§14.12 として本修正の記録を足す。独立レビューの結果は書かない (設計担当が記録する)。

## 1. 常に手前のボードで、通知が後から付箋の裏に回る

観測 (サブ PC、利用者の言葉): 常に手前のボードの付箋 A へ、F・フォルダ・ZIP・テキストをまとめて落とした。
「「フォルダ・ZIP・PDF・動画・対応していない画像は付箋にできません」の通知のようなものがでましたが、付箋の裏に周り、一部の文字しか読めませんでした。」
同じ試験の 3-3 (A の上で Ctrl+V、クリップボードに画像なし) では、通知の窓 (`mImageViewer.RefBoardNotice`) は付箋より上 (z=9) で全文が読めた。
5-1 の通知の位置・重なり順は記録に残っていない (サブ PC の Claude は見ていない)。ログは `DropFilesSkipped` 1 行。

原因 (コード、設計担当の読み):
- 除外の通知はドロップの時点で出る (`board_driver.rs::report_drop_files_skipped`)。通知の窓は `notice_native.rs::show` で `HWND_TOPMOST` に置かれる。
- F の付箋は準備の後に作られる。常に手前のボードでは `item_window.rs::create` が `reassert()` で全付箋を下から `InsertAfter::Topmost` で並べ直すので、
  5 枚とも通知より上に来る。F は A の近くにでき、通知 (A の左下) と重なる。
- 3-3 は付箋が増えず並べ直しが無いので、通知が上に残った。
- 同じ型: 常に手前のボードで、通知が出ている間の前面化 (`ApplyZOrder` → `front()` が一番上なら `Topmost`)、付箋の `Focus` (SetForegroundWindow は窓をその帯の先頭へ上げる)、
  常に手前の付け直し (`ApplyTopmost(true)` → `reassert()`)、利用者のクリックによる有効化の後の `Raise`。
  通常のボードの付箋は普通の窓の帯にあり、最上位の帯の通知を覆わないが、扱いは分けなくてよい。

決定 (設計担当、統括了解): **通知が見えている間は、付箋ボードの窓の中で通知が一番上** を不変条件にする。
付箋の窓の重なり順を変えうる op の束を当てた後に、見えている通知を `HWND_TOPMOST` へ置き直す (位置・大きさ・有効化は変えない)。
置き直す判断と呼び出しは 1 か所だけにし、上の同型の経路 (作成・並べ直し・前面化・Focus・常に手前の付け直し・付箋を手前に出す) はすべてその 1 か所を通る。

やること:
1. 「この op の束は付箋の窓の重なり順を変えうるか」の判定を、純粋な関数として 1 か所に置く (例: `item_window.rs` に `fn changes_z(ops: &[WindowOp]) -> bool`)。
   対象は少なくとも `Create`・`Show`・`Position`・`NormalBand`・`Focus`・常に手前を変える `Style`。`Redraw`・素材の解放・`Destroy` など重なりを変えない op は対象外
   (`Destroy` は通知を覆わない)。判定に迷う op は対象に入れる (置き直しは無害)。
2. op の束を当てる所 (`item_host.rs::NativeItemHost::run`、または host へ効果を渡す driver 側の 1 か所) で、束を当て終えた後、上の判定が真なら
   通知の置き直しを 1 回呼ぶ。束の途中で失敗して打ち切った場合も、当てた分があれば置き直してよい (判断は簡単なほうに)。
3. 通知の窓に「見えていれば `HWND_TOPMOST` へ置き直す」操作を足す (例: `NoticeWindow::keep_on_top()`。`IsWindowVisible` が偽なら何もしない。
   `SetWindowPos(HWND_TOPMOST, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)`。失敗はログだけ)。
   通知の窓は `board_native.rs::NativePlatform` が持っているので、host から呼べる経路は既存の `Platform` trait か driver に合わせて決めてよい。
   通知を持つ所と op を当てる所が同じ board スレッドであることを確かめる。テスト用の platform / host にも同じ口を足し、呼ばれた回数を数えられるようにする。
4. 通知を新しく出すとき (`show`) の置き方は今のまま (`HWND_TOPMOST`・非アクティブ)。表示時間は §2、クリックの扱いは §3。
5. 計画書: 通知 HWND の性質を書いた所 (「通知 HWND は TOOLWINDOW」の行) と Z 順の節 に不変条件と置き直しの場所を書く。§14.12 に記録。

テスト:
- 判定関数の表: 各 `WindowOp` の variant について、重なりを変えうるかの期待値をまとめて検査する (新しい variant を足したら必ずこの表を更新させる形。例: `match` で全 variant を列挙して漏れをコンパイルで検出)。
- 常に手前のボードで、通知を出した後に付箋を 1 枚作る (`CreateItemWindow`) と、op を当て終えた後に通知の置き直しが 1 回呼ばれること。
  逆に、重なりを変えない束 (例: `Redraw` だけ) では呼ばれないこと。
- 前面化 (`ApplyZOrder`)、`FocusItem`、`ApplyTopmost(true)`、`BringToFront` の各効果でも置き直しが呼ばれること (同じ 1 か所を通っていること)。
- 模擬の Z 順 (修正 1 の `apply_normal_z_ops` と同じ考え方で、最上位の帯を「通知 N と付箋」の列として持つ) で、
  「N が一番上 → 付箋を作る op を当てる → 置き直す」と最後に N が一番上、置き直しを外すと付箋が N より上になって落ちる形にする。

## 2. 通知の表示時間を mIV のトーストの方式にそろえる (利用者決定 2026-12-04)

観測 (利用者): 「表示時間がかなりながそうでしょうか。どうやって消すのか気にしていたら、しばらくして消えました。」
利用者の決定 (統括経由): 「時間はmIVの方式とそろえたいです」。

今 (コード): 付箋ボードの通知は固定 8 秒 (`notice_native.rs::LIFETIME_MS`)。mIV のトーストの表示時間は `feedback::resolve_timing` が 1 か所で決めている
(文字数による長さ `feedback_toast_duration` と、環境設定の「通知の表示時間」(`settings.notification_duration`) の倍率)。

決定: 付箋ボードの通知の表示時間は `feedback::resolve_timing(notification_duration, FeedbackKind::Warning, text, FeedbackTiming::Text).seconds` で決める。
式を付箋ボード側に書き写さない。8 秒の定数はなくす。
- 「通知の表示時間」の設定値は board スレッドに届いていないはず。App から board へ設定を渡す既存の経路 (付箋ボードの環境設定や `set_main_visible` のような service への通知) に合わせて渡す。
  起動時の値と、環境設定で変えたときの値の両方が届くこと。設定を board スレッドから直接読まない (`resolve_timing` の注記「Transport/renderers never read preferences」)。
- 秒数を決めるのは通知を出す時点 (`notice` を呼ぶ側か `NoticeWindow::show` の引数)。既存の「新しい通知が本文と期限を置き換える」は今のまま。
- フェードは足さない (今の通知に無く、利用者の決定は時間だけ)。
- マウスを乗せている間に時間を延ばす処理は足さない。メインのトースト (`ui_fullscreen.rs` の `fs_feedback_toast` の描画) は経過時間だけで消え、乗せても延びない。
- App 側のトースト (`ui_dialogs/ref_board.rs` の `show_feedback_warning_on`) の時間は今回変えない。

テスト:
- 短い文言・長い文言 (上限に届くもの)・設定 短い/標準/長い で、付箋ボードの通知の秒数が `resolve_timing` の値と一致すること (式を写していないことが分かる形。例: 同じ入力で両方を呼んで比べる)。
- 環境設定で「通知の表示時間」を変えた後に出した通知が、新しい値を使うこと。

## 3. 通知をクリックで消す。クリックは下へ通さない (利用者決定 2026-12-04)

利用者の言葉 (統括経由): 「通知ですが、付箋と同じように表示されるので、消そうとしてクリックなどして、意図せず裏側のソフトをクリックする事故がおきないか気になります。クリックは透過させず、クリックで消えるようにするのはどうでしょうか。」
通知の下の付箋をつかめなくなる点は、短い表示時間とクリックで消せることで許容する (利用者の判断)。

今 (コード): 通知の窓は `WS_EX_TRANSPARENT` (`notices.rs::NOTICE_EXTENDED_STYLE`) なので、クリックは下の窓へ素通りし、通知は消えない。

決定:
1. `NOTICE_EXTENDED_STYLE` から `WS_EX_TRANSPARENT` を外す。`WS_EX_TOOLWINDOW`・`WS_EX_NOACTIVATE`・`WS_EX_TOPMOST`・`WS_EX_LAYERED` は残す。
2. 通知の窓の上で押したボタン (左・右・中) は、通知が受けて下へ通さない。**離したときに通知を消す**。
   押した時点で消すと、離す方のメッセージが下の付箋や他アプリへ届き、付箋の右クリックメニューなどが開くおそれがあるため。
   押した時点で `SetCapture`、離したとき (どのボタンでも) に消して `ReleaseCapture`。capture を失ったとき (`WM_CAPTURECHANGED`) も消す。
   押している間にタイマーで期限が来た場合も、離すまでは capture を持ったままにして、離す方を下へ漏らさない (消すのは今どおりでよい)。
3. 前面の窓とキーボードのフォーカスを変えない。`WM_MOUSEACTIVATE` は今どおり `MA_NOACTIVATE`。通知を消しても、付箋や他アプリの前面の状態は変わらない。
   `SetForegroundWindow`・`SetFocus`・`SetActiveWindow` を呼ばない。
4. マウスのホイール・ダブルクリック (クラスに `CS_DBLCLKS` は無いので来ない) には何もしない。キー操作でも消さない (フォーカスを取らないので来ない)。
5. 計画書: 通知 HWND の性質を書いた所 (「通知 HWND は TOOLWINDOW / NOACTIVATE / TOPMOST / LAYERED / TRANSPARENT」の行) と通知の節を、クリックで消す・下へ通さない・前面を変えない、に書き換える。

テスト:
- `NOTICE_EXTENDED_STYLE` の値の検査を、TRANSPARENT を外した値へ更新する (`0x08080088`)。
- 通知の窓へ押す→離すのメッセージを送る (既存の `hidden_notice_window_paints_empty_text_synchronously` のように `SendMessageW` で窓手続きへ直接) と、
  押した時点では見えたまま、離した時点で消えること。左・右・中の 3 つ。`WM_MOUSEACTIVATE` の戻り値が `MA_NOACTIVATE` であること。
- テストで前面の窓を変える操作や、実際のマウス入力 (SendInput) は使わない。

## 報告

変更したファイル、判定関数の表、置き直しの経路 (どこで呼ぶか)、表示時間の設定値を board へ渡す経路、クリックで消す処理の流れ、足したテスト名、計画書の更新箇所、確かめられなかった点を日本語で返す。
