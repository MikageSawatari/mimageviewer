# §1.1149 窓の中の動画を前面に出すクリックで、再生・停止まで切り替わる

- 状態: 設計 (2026-12-18、ブランチ `claude/activate-click-1149-8181d3`)。設計・作業指示・検収は ClaudeCode Opus 5.5、実装は Codex (gpt-6.1-sol / high)、独立レビューは Astra (gpt-6.3-astra / high)。
- 発端: 5ch >>196「画面のアクティブ化のために再生されたり」。§1.1147 の調べで、窓の中の動画の子窓が前面化のクリックを捨てていない経路を見つけた。利用者の決定 (2026-12-18): 「直してからリリースしたいですね」(v6.4 の出荷前)。
- バックログ: [next-release-backlog.md §1.1149](next-release-backlog.md)。前の検討: [§1.1147 の設計書](video-click-play-pause-1147-plan.md) §1.3・§5 (§5 の案は Astra が合意しなかったので、本書で作り直した)。

## 1. 観測された失敗・守る不変条件・違反する経路

- 観測 (報告者の言葉と §1.1147 の担当のコードの読み。実機では未確認): ほかの mIV の窓が前面のとき、窓の中の動画をクリックして前に出すと、前に出すだけでなく再生・停止まで切り替わる。
- 守る不変条件: **前面でなかった窓へのクリックは、その窓を前に出すだけで、その窓の中身を操作しない** (左ボタン、クライアント領域)。問いは「クリックされた窓 (この子窓が属するトップレベルの窓) がそのとき前面だったか」。画像の全画面・egui の窓はすでに窓単位で答えている (`src/ui_fullscreen.rs` の `native_window_under_cursor_focus_target` が `GetAncestor(.., GA_ROOT)` と前面を比べる)。
- 違反する経路: `src/video/native_window.rs` の presenter の `WM_MOUSEACTIVATE`。トップレベル (全画面の popup) は HTCLIENT の左クリックを無条件に `MA_ACTIVATEANDEAT` で捨てる (トップレベルには非アクティブのときしか届かない)。子窓 (`WS_CHILD`。親が別スレッドなので毎クリック届く) は `foreground_belongs_to_current_process_strict()` が偽のときだけ捨てる。前面が **mIV の別のトップレベルの窓**だと「mIV が前面」と答えて捨てず、押下が App の `PlaybackClick` (`src/app/native_video.rs` の `handle_native_video_mouse_button`) と overlay の操作部に届く。問いをプロセス単位で代用しているのが原因 (2026-05 の `4adf3fffd` から、リリース済み)。
- 前面が mIV の別の窓になる実例 (§1.1147 の Astra のコードの読み): F12 の動画窓が能動のままメインの一覧を操作したとき (presenter は前面を奪い返さない)、メインの窓の中の動画と能動の独立の静止画の窓、資料ボードとメモ編集の窓。

## 2. §1.1147 §5 の案を採らない理由

§1.1147 §5 は「子窓のルートが前面でなければ捨てる。ただしホストが受け身の受け付け先 (ParkedLive) として detached の入力の表に載っていれば捨てない」だった。受け身の窓で動き続けている動画 (ParkedLive) は、presenter の左クリックを App が「その窓へ戻る」要求に変える (`src/app/native_video.rs` の `native_video_parked_live_input_window_id` の分岐 → `queue_native_video_parked_live_activation_request`)。捨てるとこの要求が消える。ところが表 (`src/key_input.rs` の `native_detached_targets`) は描画の末尾で公開されるので、ParkedLive への切り替え直後・復帰直後に表と App の状態がずれ、WndProc はずれた表で判断してしまう (Astra 2 回目 P1。通常の操作の順で起きる)。

根本は、**「この押下は受け身の窓へ戻る操作か」を、所有者 (App) ではない WndProc が、所有者の状態の写しで答えようとした**こと。写しの公開時点を所有者の確定に結び付ける構造の変更 (§1.1147 §5.4 の案) もあり得るが、detached の入力の所有の公開時点を変える大きな変更になる。本書は問いを分ける:

1. WndProc は OS の事実だけで答える: 「この窓 (ルート) は前面だったか」。前面でなければ押下を捨てる。
2. 捨てたことを、その事実として App へ渡す。「受け身の窓へ戻る操作か」は、その事実を受けた App が自分の状態 (`native_video_parked_live_input_window_id`) で答える。今の ParkedLive の左クリック・HUD の命令の変換と同じ所有者・同じ時点。

## 3. 直し方

### 3.1 WndProc (presenter の `WM_MOUSEACTIVATE`)

- 捨てるかどうかを純関数 1 つにする (例: `presenter_mouse_activation_eats(is_child, hit_test, trigger_msg, root_is_foreground) -> bool`)。
  - 左 (`WM_LBUTTONDOWN` / `WM_LBUTTONDBLCLK`) かつ HTCLIENT でなければ捨てない (今と同じ。右・中ボタン、タイトルバー・枠は通す)。
  - トップレベル: 捨てる (今と同じ。届いたこと自体が非アクティブの事実)。
  - 子窓: `root_is_foreground` が偽なら捨てる。`root_is_foreground` は `GetForegroundWindow()` が NULL でなく `GetAncestor(hwnd, GA_ROOT)` と等しいこと。前面が NULL (前面化の途中)・他のアプリ・mIV の別のトップレベルの窓のどれでも捨てる。変わるのは「前面が mIV の別の窓」のときだけ。
- 毎回メッセージを受けた時点で読み、前の前面や HWND を覚えない。
- `foreground_belongs_to_current_process_strict()` の呼び出しはこの判定から外す (ほかの呼び出し元 = 全画面を閉じたときの前面の奪還、動画→音声の引き渡しの取消、ゲームパッドは別の問い (プロセスが前面か) なので変えない)。

### 3.2 捨てた前面化クリックを App へ渡す

- 捨てたとき、WndProc は新しい窓のイベント (例: `NativeVideoWindowEvent::MouseActivationEaten(NativeVideoMouseActivationEvent { receipt, owner })`) を 1 つ送る。`owner` は `MouseButton` と同じ `sink.mouse_input_owner(..)`。座標は使わない。トップレベル・子窓のどちらでも、捨てたら送る。
- 経路は `MouseButton` と同じ (render route を通って App へ転送)。後から届き得る左ボタンの離しとの順序を保つため。overlay はこのイベントを押下として扱わない (操作部を押さない。今の「捨てた押下は overlay に届かない」と同じ)。
- App (`src/app/native_video.rs` の native video の出力イベントの処理。今の ParkedLive の左ボタンの分岐と同じ場所):
  - ParkedLive (`native_video_parked_live_input_window_id` が Some) のとき: その窓へ戻る要求を出す (`queue_native_video_parked_live_activation_request(.., "activation_click")`)。`native_video_parked_live_left_down_window_id` は None にする (後から離しが届いても 2 回目の要求にしない)。押下で要求を出すのは、捨てた押下では capture を取らないので離しが届く保証が無いため。
  - ParkedLive でないとき: 何もしない (ログだけ)。`PlaybackClick`・ドラッグ・HUD の活動の印は作らない。今の「捨てた押下」と同じ。
  - Remote が操作を持っている間の扱いは、今の ParkedLive の左ボタンと同じ判定 (`native_video_output_event_blocked_while_parked_live`) に揃える。
  - `native_video_output_event_is_parked_live_hud_click_activation` の網羅的な match に新しいイベントを明示的に分類する (受け身の命令の変換とは別の、上の専用の分岐が答える)。`native_video_event_blocked_by_parked_live_filter` の通過も上の分岐で決まる。
- 捨てた押下の後に離しだけが届く場合は今と同じ (App は対応する押下が無ければ無視する、egui も押下の無い離しをクリックにしない)。

### 3.3 タッチ

- `src/video/native_touch.rs` の `native_touch_is_activation_tap` / `native_touch_should_request_focus_claim` の子窓の引数を「プロセスが前面か」から 3.1 と同じ「自分のルートが前面か」に替える。トップレベルは root == hwnd なので、今の `presenter_is_foreground` と同じ答えになる。引数を 1 つ (`root_is_foreground`) にまとめ、同じ意味を 2 つの綴りで持たない。
- タッチは本体のタップで再生・停止しない (操作部を出すだけ)。変わるのは、前面が mIV の別の窓のとき、前に出すタップが操作バーの部品に届かなくなること (`suppress_widget_primary`) と、前に出すタップで前面の取り戻し (`RequestFocusClaim`) を求めるようになること。受け身の窓のタッチはすでに `NativeMediaTouchRoute::ActivateOnly` が所有するので、ここでは変えない。

### 3.4 変えないもの

- 右・中・X ボタン、ホイール、キー。
- egui の窓 (画像の全画面・画像の窓・音楽の画面・動画→音声モード) の前面化の判定 (すでに窓単位)。
- detached の入力の表・公開時点・allocation・viewport の生成と破棄・placement・HWND の捕捉。
- §1.1147 の設定 `video_click_toggles_playback`。前面化クリックは設定に関係なく捨てる。ParkedLive の復帰は設定に関係なく働く。

## 4. 同型の入口の列挙

| 入口 | 窓 | 今 | 直した後 |
| --- | --- | --- | --- |
| マウス左 (押下・ダブルクリックが前面化を起こした場合) | メインの窓の中の動画 (`MainWindowChild`) | 前面が mIV の別の窓だと再生・停止 | 捨てる |
| 同上 | F12・複数ウィンドウの能動の動画窓 (`DetachedViewerChild`) | 同上 | 捨てる |
| 同上 | F12・複数ウィンドウの受け身の動画窓 (ParkedLive) | 前面が mIV の別の窓: 捨てず、離しで戻る要求。前面が他のアプリ・NULL: 捨てて、戻る要求が消える (§1.1147 の Astra のコードの読み) | どちらも捨てて、押下の事実で戻る要求 (3.2)。他のアプリから戻るクリックでも窓へ戻るようになる |
| 同上 | 全画面 (`FullscreenBorderless`、popup) | 捨てる | 捨てる + 事実を送る (App では ParkedLive でないので何もしない) |
| マウス左 (前面の窓へ) | どれも | 通常のクリック | 変えない (ルートが前面なら捨てない) |
| 右・中・X ボタン | どれも | 通す | 変えない |
| タッチ | 子窓 | プロセス単位の前面化タップ | 窓単位 (3.3) |
| 全画面の HUD の独立の窓 | 全画面だけ | `WS_EX_NOACTIVATE`・`MA_NOACTIVATE` | 変えない |
| 音楽・画像・egui の動画 | egui | 窓単位 | 変えない |

## 5. 状態の組み合わせ (CLAUDE.md の簡素化の方針)

- 新しい状態を持たない。WndProc は受けた時点の OS の事実、App は既存の ParkedLive の状態を読むだけ。「受け身の窓か」を WndProc 側に写す表・印を作らないので、写しと所有者のずれ (§2) という組み合わせ自体が無くなる。
- 採らなかった案: (a) §1.1147 §5 の表を読む案 (§2)。(b) 表の公開を ParkedLive の確定に結び付ける案 (detached の入力の公開時点を変える大きな変更で、この不具合には要らない)。(c) 捨てずに押下へ「前面化の押下」の印を付けて overlay と App の両方で判定する案 (overlay の操作部の押下・転送の規則まで印を見る必要があり、入口が増える。捨てる仕組みは今のまま使える)。(d) 前の前面を覚えて比べる案 (`WM_MOUSEACTIVATE` の時点の前面は OS から読めば足りる)。

## 6. detached viewer リワーク中のルール

F12・複数ウィンドウの presenter の入力の受け付けに触れる。CLAUDE.md の規則に従い、着手前に `docs/detached-rework-plan.md` §2 を読み、設計レビューで「症状パッチではなく構造的修正である」ことに Astra の明示の合意を取り、§11 に記録する。

- 分類は BA-7 (入力が属する窓 = 所有者の判定をプロセスで代用していた)。
- §2 第 3 項: App に detached 用の bool / Option を足さない (既存の `native_video_parked_live_input_window_id` と `native_video_parked_live_left_down_window_id` を使うだけ)。
- §2 第 5 項: 時間窓を使わない。WndProc は問う事柄 (このクリックの時点で窓が前面か) と同じ時点の OS の事実、App は ParkedLive の判断の所有者の今の状態で答える。描画の末尾に公開される写しを読まない。
- §2 第 1・2・4 項: rect 捕捉・host_lost・placement に触れない。
- delay・retry・guard・追加の repaint は足さない。

## 7. テスト (handler-level。旧コードで落ちるものを含める)

1. 純関数 (3.1): 子窓で前面がルート → 捨てない。子窓で前面が同じプロセスの別のトップレベルの窓 → 捨てる (旧コードは捨てない)。子窓で NULL → 捨てる。他のアプリ → 捨てる。トップレベル → 捨てる。右ボタン・HTCLIENT 以外 → 捨てない。
2. WndProc の配線: 捨てたとき `MouseActivationEaten` を 1 つ送り、`MouseButton` を送らない (既存の UI smoke の `activate_and_eat` の記録・`src/video/native_window.rs` の既存のテストの形に合わせる。前面の取得は差し替えられる形にする)。
3. App (ParkedLive): 実際の ParkedLive への移行の経路で App を ParkedLive にし、受け身の描画を挟まずに `MouseActivationEaten` を渡す → 戻る要求が 1 回 (manager の `activation_intent` で確かめる。要求の件数だけで判定しない)。続けて左の離しを渡しても 2 回目の要求にならない。復帰 (能動へ戻した) 直後に渡すと何もしない。
4. App (能動): `MouseActivationEaten` → 再生・停止しない・`native_video_pointer_down` が None のまま。続く左の離しでも再生・停止しない。兄弟の context (別の detached の窓・メインの窓) の player の状態・押下の状態が変わらない。
5. overlay: `MouseActivationEaten` で操作部が押されない・HUD の命令が出ない。
6. タッチ: `native_touch_is_activation_tap` / `native_touch_should_request_focus_claim` の表を `root_is_foreground` で書き直し、子窓で「前面が同じプロセスの別の窓」が前面化のタップになることを足す。
7. ParkedLive の網羅の match のテストがあれば新しいイベントを足す。

ブランチでは関連テストだけ流す (lib 全件は統括が master で流す)。

## 8. 文書

- `docs/video-architecture.md` の native presenter の入力の節 (前面化クリック)。
- `docs/detached-rework-plan.md` §11 (合意と触れた範囲)。
- マニュアル: 前面化クリックの説明があれば確かめる (無ければ書き足さない。不具合の修正で、使い方は変わらない)。

## 9. 利用者の実機確認 (候補)

1. メインの窓の中で動画を再生 → F12 で別の窓に画像か動画を出し、その窓をクリックして前面に → メインの窓の動画をクリック: 前に出るだけで、再生・停止は変わらない。もう一度クリックすると再生・停止する。
2. F12 の動画窓で再生 → メインの一覧をクリック → F12 の動画窓の動画をクリック: 前に出るだけ。
3. 複数ウィンドウで受け身になった動画の窓 (ほかの窓で別のものを開いた後も動いている窓) をクリック: その窓へ戻る (今と同じ)。他のアプリを前面にしてから同じ窓をクリックしても戻る。
4. 全画面の動画で、他のアプリから戻るクリック: 再生・停止しない (今と同じ)。
5. タッチのある PC: 1・2 をタップで (操作バーの上をタップしても部品が反応しない)。

## 10. レビュー記録

(設計レビュー・実装レビューの結果をここに追記する)
