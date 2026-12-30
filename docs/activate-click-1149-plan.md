# §1.1149 窓の中の動画を前面に出すクリックで、再生・停止まで切り替わる

- 状態: 実装済み。独立実装レビュー Astra 8 回目で ACCEPT (2026-12-18、`4cd90bbb2`)、構造的修正への合意は設計 2 回目から維持。設計は Astra 3 回目で ACCEPT。1 回目の実装レビューには agy の第 3 の意見を並行で付けた。関連テスト 1051 件成功 (nextest、`4cd90bbb2`)。ブランチ `claude/activate-click-1149-8181d3`。設計・作業指示・検収は ClaudeCode Opus 5.5、実装は Codex (gpt-6.1-sol / high)、独立レビューは Astra (gpt-6.3-astra / high)。実機確認はサブ PC2 で確認 1〜4 と 6 が期待どおり (2026-12-18、master `3b351742b`、観測はサブ PC2 の Claude、§9.1)。タッチ (5) と音楽の VST の画面は未確認。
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
- 経路は `MouseButton` と同じ render route (`src/video/native_window.rs` の `dispatch` の列挙に足す。latest-value にせず順序を保つ)。後から届き得る左ボタンの離しとの順序を保つため。
- **転送の保証 (Astra 1 回目 P2-1)**: overlay は、世代の検証を通ったこのイベントを、overlay の入力の所有 (`wants_pointer_input`・modal・`hud_dimmed`) にかかわらず必ず App へ転送する (`src/video/native_presenter/render_core.rs` の転送の判定に専用の `true` の分岐)。overlay の入力の変換ではこのイベントを押下として扱わない (操作部を押さない・HUD の命令を出さない)。ParkedLive への移行の直後に render 側の `hud_dimmed` がまだ古くても、App に届く。
- App の受け口は 1 つにする (**Astra 1 回目 P1-1**): 通常の出力 (`handle_native_video_output_event_inner`、今の ParkedLive の左ボタンの分岐は 6148 行付近) と、動画の切り替え待ちの出力 (`drain_native_video_source_swap_pending_events` が `Window(event)` を `handle_native_video_window_event` に直接渡す経路。連続再生の次送りなど通常の操作で通る) の両方が、**所有者の確認を済ませた後**に同じ関数 (例: `route_native_video_parked_live_window_input(ctx, fs_idx, &window_event) -> bool`) を呼ぶ。この関数が、ParkedLive の左ボタンの押下・離しの変換 (今 6148 行付近にあるものを移す) と、新しいイベントの扱いを持つ。切り替え待ちの経路の所有者の照合 (`parked_source_swap_poll_owner_matches`) と close の世代の判定はそのまま。所有者を推測し直さない。
  - Remote が操作を持っている間 (Astra 2 回目 P2-2): 新しいイベントは通常の左ボタンと同じ扱いにする。`native_video_output_event_blocked_while_parked_live` は通常の左の押下・離しを明示的に通している (既存のテスト `src/app/tests.rs` 92962 行付近が固定) ので、新しいイベントも同じ明示の通過の列に足す。戻る要求は作られる。Remote 中に押した場合は受付 (`src/app/detached_activation.rs` 175〜225 行付近、Remote は `common_modal_dialog_open()` に含まれ `ModalOwned`) で拒否され、受付の後に Remote へ移った場合は確定時の再検証 (`src/app.rs` 4006 行付近・73955 行付近) で拒否される (Astra 3 回目 P3-1)。既存のテストは変えない。切り替え待ちの経路にも同じ判定が効く。
  - 切り替え待ちの経路の、左ボタン以外の受け身の入力の絞り込み (`native_video_event_blocked_by_parked_live_filter`) の有無の差は今回は変えない (この不具合と別の既存の差。§11 に後続として記録する)。
- 新しいイベントの App での扱いは「**本体を操作しない左の押下**」とする。左の押下が持つ終了・取消の責務は、ParkedLive かどうかにかかわらず共通の受け口で先に行う (Astra 2 回目 P1-1・P2-1):
  - **押下の境界 (どちらの状態でも、新しいイベントと ParkedLive の通常の左の押下の両方)**: (i) 同じ出力の押下の記録 (`native_video_pointer_down`) を捨てる。新しい物理の押下が始まった事実なので、前の押下 (能動のときに作られ、離しが overlay に吸収された `PlaybackClick` など) が、ParkedLive への移行・復帰をまたいで後の離しと結び付かない。`native_video_pointer_down` は App に 1 つで、今の native の動画の出力は 1 つなので、これは「この出力の押下」を捨てることになる (実装担当は、同時に 2 つの出力が押下の記録を共有し得ないことをコードで確かめ、違えば止めて報告する)。兄弟の context の押下の状態には触れない。(ii) 同じ窓が所有する進行中の右ドラッグを取り消す (`cancel_mouse_right_drag_on_primary_press`、所有者は ParkedLive なら `RightDragOwner::DetachedWindow(window_id)`、そうでなければ今の能動の所有者)。仕様 (`docs/spec.md` 2534 行付近、`docs/ring-shortcut-plan.md` 69〜74 行付近、§1.106 の合意) の「右ドラッグ中の左の押下で取り消す」。取り消した後の右の離しを短い右クリックに使わないことは既存の取消が持つ。`RightDragOwner::Root` はグリッドでも使われるので、取消の前に既存の `right_drag_in_progress_for_owner(owner, VideoFullscreen)` (`src/app/gamepad_input.rs` 3885 行付近) で操作面も照合し、別の操作面の右ドラッグを取り消さない (Astra 3 回目 P3-2)。今の通常の出力の ParkedLive の左の押下は 6148 行付近で返るので取消に届いていない可能性がある。実装担当は通常の出力の ParkedLive の右ドラッグの所有と取消の経路を確かめ、ここで足すことが二重の取消・別の所有者の取消にならないことを報告する。
  - ParkedLive (`native_video_parked_live_input_window_id` が Some) のとき: 押下の境界の後に、その窓へ戻る要求を出す (`queue_native_video_parked_live_activation_request(.., "activation_click")`)。`native_video_parked_live_left_down_window_id` は None にする (後から離しが届いても 2 回目の要求にしない)。押下で要求を出すのは、捨てた押下では capture を取らないので離しが届く保証が無いため。modal の間・右ドラッグの命令の優先・Remote は、既存の manager と復帰の確定の再検証がそのまま答える (Astra 1 回目の確認)。
  - ParkedLive でないとき: 押下の境界 (上の i・ii。**Astra 1 回目 P2-2**: overlay が離しを吸収して古い `PlaybackClick` が残る組み合わせ) に加えて、(c) egui の fallback メニュー (`fs_context_menu_idx`) が開いていれば閉じる (今、前面が mIV の別の窓のときはこのクリックで閉じている。他のアプリから戻るクリックでも閉じるようになる。メニューの外のクリックで閉じるのは OS のメニューと同じ)。(d) Win32 メニューを閉じたクリックの相関 (`native_video_context_menu_dismiss_click_started_at`) には触れない (今の離しで消える)。`PlaybackClick`・360 度・拡大のドラッグの開始・HUD の活動の印は作らない (**Astra 1 回目 P2-4**)。
  - `native_video_output_event_is_parked_live_hud_click_activation` はすでに `Ev::Window(_)` をまとめて false にしているので、新しいイベントもそこに入る。答えるのは上の専用の関数で、この述語より先に呼ばれる。
- 捨てた押下の後に離しだけが届く場合: App では (i) により前の押下に結び付かない。overlay・egui は押下の無い離しをクリックにしない (今と同じ)。

#### 実装レビュー 1 回目を受けた 3.2 の訂正 (2026-12-18)

§1.1292 の追補 (K1、§1.1335 で訂正): ParkedLive の左押下・離しの分類と共通受け口は、`WM_LBUTTONDBLCLK` の押下も通常の左押下と同じに扱う。通常出力・差し替え待ち・Remote 中の block の全経路で同じ分類を使う。ほかの役目に使われた押下と、OS がその組と認めた 2 打目は再生に数えない。前面化・ParkedLive の復帰・メニュー閉鎖で使われた事実を、単一 native 出力の `NativeVideoPrimaryPressUse` に保持する。復帰確定後に能動側へ届く 2 打目も再生・ズーム・360 度のドラッグを始めず、その次の組でない押下は通常どおり扱う。1 打目が再生のクリックなら 2 打目も数える。時間切れ・離し待ちの状態は足さない (K5)。復帰要求の時点 (前面化は押下、通常の左クリックは離し) と Remote の受付・確定の拒否は変えない。右ボタンのダブルクリックの条件も変えない。

- 上の ii の「既存の取消が後の右離しの抑止を持つ」は不十分だった。egui の `mouse_ring_suppress_context_menu_once` は一覧の idle で消えるため、native の終端を所有できない。既存の `native_video_secondary_press_start` の型を `NativeVideoSecondaryPress::{Idle, Pending { at, pos }, Consumed}` に置換する。App のフィールドは増やさない。取消後は `Consumed` を native の右離しで消費して `Idle` に戻す。新しい native の右押下も状態を作り直す。egui の印の寿命には依存しない。
- `cancel_native_video_right_drag_on_primary_press` が所有窓・`VideoFullscreen` を照合し、既存 reducer の取消、native の終端状態、同じ出力の ring/gesture ガイド消去をまとめて所有する。能動時の通常の左押下もここへ集約する。通常は player の既存 clear 経路、source-swap pending は所有者と target idx が一致する pending output の既存 overlay setter を使う。能動の F12 窓でも一覧 idle で取消を失わなくなる。MouseLeave は取消済みの終端義務を保持し、閲覧の close は従来どおり初期化する。
- 共通受け口は `fullscreen_idx == Some(fs_idx)` の照合を先に済ませる。egui fallback メニューを閉じる場合は `take().is_some()` のときだけ既存同様に repaint を要求する。新イベントは消費者のある render route だけへ送り、両 ParkedLive フィルタで左入力と同じく通過させる。receipt と owner は既存の mouse-seek 診断でも使用する。

#### 実装レビュー 2 回目を受けた 3.2 の訂正

- 終端状態の名前は `Consumed` に統一する (初回の実装名は `CancelledByPrimary`)。左押下で取り消した右押下と、fallback メニューを閉じるために使い切った右押下の両方で、対応する右離しを消費する。
- close による native の入力・前面復旧状態の初期化は、その context が native 出力を持つ場合だけ行う。`current_context_owns_native_video_output` は mounted context の `fs_cache` の player が `native_output` を持つ事実 (`native_source_epoch().is_some()`) と、`current_context_holds_source_swap_output` による pending 出力の所有情報を見る。ParkedLive pending は window と context の registry binding、能動 pending は owner/input stamp がともに None で他の能動動画 context がないことで照合する。入力受付の `current_context_owns_source_swap_pending` とは問いを分ける。`native_video_was_active` は main backdrop 用で独立窓・音声モード等を除外するため、この問いの代用にはしない。close の入口で事実を捕捉し、pending 取消と cache 破棄の後も同じ所有判定で初期化する。seek hold は既に context の bundle 所有なので、従来どおり閉じる context の hold を消す。
- pending drain の idx 照合の保証は限定的である。開始時に `fullscreen_idx == None`、または drain 中に値が変わった場合を拒否する。開始時の `Some(別の idx)` はその値がイベント処理の fs_idx に採用され、pending.target_idx との不一致を検出しない。既存の window handler と同じ保証であり、この点のコードは変更しない。
- 右離し末尾の Root fallback は維持する。履歴上、押下の組を要求せず右離しで閲覧を閉じる処理を引き継ぎ、`495c19294` で長押し/移動候補の処理を足した後も残り、`b262610b8` で設定可能な短右動作へ接続、`8db282e30` で能動 Root に限定された。今回の修正は使い切った押下の離しだけをその手前で消費する。

#### 実装レビュー 3 回目を受けた 3.2 の訂正・出力寿命の棚卸し

`reset_native_video_input_press_state` に初期化を集約する。左・右・中押下、メニュー閉鎖相関、`native_video_last_move_client` と前面復旧状態を消す。last_move は長押し判定の移動量と次出力の HUD 活動判定が読むため、出力の寿命とともに終える。close は入口で捕捉した `closing_owns_native_output` を `prepare_viewer_presentation_close` に渡し、そこから1回だけ初期化する。後段の再初期化と所有の再判定は撤去した。兄弟 close は初期化しない。

| 出力を外す／捨てる境界 | 初期化と理由 |
| --- | --- |
| `close_fullscreen_now_for_destination` → `prepare_viewer_presentation_close` → pending/cache teardown | 捕捉した所有事実が true の場合に共通関数を1回呼ぶ。出力を捨てる前に入力を終える |
| `retire_media_item_for_detached_host_exchange` | 所有したまま初期化し、その後 pending と player を破棄。同じ reader の静止画化も出力は終了する |
| `exit_music_vst_shell` / `exit_video_audio_mode_fallback` | 対象 player の native 出力がある場合に初期化。出力の drop／再生成であり転送ではない |
| deferred swap の非動画 target、pending drain の ParkedLive close、pending poll の context 不一致・presenter 終了・timeout、`discard_parked_source_swap_pending_for_window` | 実際に pending 出力を取り外して捨てるとき初期化。別所有者の poll は従来の所有照合でここへ入らない |
| `clear_mounted_native_video_pending` の本番呼び出し | close／host exchange は各呼び出し元で初期化済み。Remote の2つの cleanup 呼び出しも、自身の pending 出力を捨てる前に初期化する |
| `remove_items_batch` / `remap_snapshot_native_pending_indices` で target が消えた pending | 実際の破棄時に初期化。idx を付け替えて保持する場合は呼ばない |
| `install_drive_list` / `invalidate_idx_state_and_queues` の cache 全破棄 | cache 内に実際の native 出力がある場合だけ初期化。pending への移譲済み出力は含まない |
| `start_fs_load_with_priority` の別動画・音声 player 除去 / `update_prefetch_window` の範囲外 cache 除去 | 除去される player が native 出力を持つ場合だけ初期化。画像 cache・兄弟 context は無関係 |
| fast/deferred source swap の `take_native_output`、旧 player 除去、pending 完了から次 player への attach | 呼ばない。同じ presenter を移譲して保持する |
| collection navigation の `preserved_player` 退避と再挿入 | 呼ばない。cache から外すが player／出力は移譲して保持する |
| ParkedLive への fork・mount・復帰 | 呼ばない。同じ出力の押下／Consumed の終端義務を保持する |
| tray の cache 解放 | 呼ばない。Video entry をすべて retain し、native 出力は破棄しない |
| registry の context retire／終了 | 出力を持つ context の close が上記 teardown を所有。payload の移譲・単なる deposit では呼ばない。プロセス終了後に次出力はない |

#### 実装レビュー 4 回目を受けた所有境界の補足

- pending の更新・破棄は `current_context_holds_source_swap_output` で parked pending の window/context binding を projected context と照合する。通常/tile の fast-swap 入口と deferred 入口は、既存 pending が他 context のものなら何も変更せず false を返し、その context の通常ナビゲーションを続ける。非動画 target による pending 破棄もこの照合の後に限る。owner=None は従来の mounted/active stamp と他の能動動画 context の除外を維持する。
- `current_context_owns_source_swap_pending` は既存の入力受付契約を維持する。pending owner と `native_video_parked_live_input_window_id` が等しく、input が Some または他の能動動画 context がないとき true。F12 とタグ欄の待ちに registry binding は要求しない。4回目の対応でこの契約を binding の問いへ変えたのは回帰だった。通常の兄弟 B (input=None) と parked A (owner=Some) の区別には旧式で足りるが、poll 外で A を mount すると input=None のままなので、旧式では実出力の所有者 A も false になる。出力の更新・破棄ではその A を識別する必要があり、入力受付とは別の名前に分ける。同じ資源所有の問いだけを `native_video_swap_owner_matches_current_context` で共用する。
- registry の `DropTransientAsRetired` と `RestoreProjectionAndDropDisplacedEmpty` は、drop する payload の cache が実際の native output を持つ場合だけ入力を初期化する。`begin_retire` / `plan_finish_retire` は状態・所有の移動であり drop しない。ParkedLive の通常 player を直接 retire する新規メディア open もこの共通 storage 境界を通る。空・静止画 payload の破棄では他出力の押下を消さない。
- Collection の `preserved_player` は再挿入成功時だけ移譲である。Manual の移動元消失で `landing_origin_idx == None` になる場合と、再挿入前の admission が拒否/対象外で return する場合は、退避 player に native 出力があれば破棄前に初期化する。

| pending の更新・破棄入口 | 所有照合 |
| --- | --- |
| F12 入口 / `projected_viewer_session_open_for(MountedContext)` (タグ欄の待ち) | 更新・破棄ではなく入力受付の問い。既存の `current_context_owns_source_swap_pending` の input stamp 契約を維持 |
| `try_start_native_video_fast_swap` / `try_start_video_tile_fast_swap` | `current_context_holds_source_swap_output` で既存 source pending の context/binding 照合を最初に行い、他所有者なら通常ナビへ戻す |
| 出力移譲後の `native_video_fast_swap_pending` / `video_tile_swap_pending` | `native_video_swap_owner_matches_current_context` を source pending と共用し、`current_context_owns_ready_native_video_swap` で両後段を照合。fast-swap の true と `handle_fs_navigation` の早期 return は所有者に限る。他所有者は通常 nav に1回だけ進む。通常 nav 内の tile pending 消去も所有者に限る |
| `cancel_stale_video_tile_reopen` の tile pending 破棄 | `native_video_swap_owner_matches_current_context` で対象 pending の owner を照合し、所有者だけ消去する。モード有効中は従来どおり何もしない。reopen bool/deadline は owner 情報を持たないため今回の所有照合を推測で当てず既存の扱いを維持。overlay の消去先は引数 idx と mounted context の cache に限る |
| `defer_native_video_source_swap_until_decoder_free` の新規作成・target 更新・非動画破棄 | `current_context_holds_source_swap_output` の照合後だけ既存 pending を更新/破棄。新規作成は mounted player からの出力移譲 |
| Remote cleanup の2か所 / close・host exchange の実出力所有判定 | 入力の poll 外でも `current_context_holds_source_swap_output` で所有する pending 出力を識別し、破棄時の入力初期化を判断 |
| `poll_native_video_source_swap_pending` → drain / completion / failure / timeout | 既存 poll 所有者照合後だけ進める。所有者でない poll は drain しない |
| `discard_parked_source_swap_pending_for_window` | 明示の破棄対象 window_id と pending owner を照合 |
| `clear_mounted_native_video_pending` | owner=None と他の能動動画 context の除外で mounted/active の既存 stamp を照合 |
| `rebind_native_video_pending_owners` | handoff が確定した from_owner と一致する pending だけ to_owner へ移譲 |
| 項目削除 / snapshot remap | owner=None と mounted/active の既存所有条件を照合し、別 parked pending は変更しない |
| 全出力への可視性同期 | 表示サービスとして出力へ設定するだけ。target・owner・出力寿命・押下状態は変更しない |

### 3.3 タッチ

- `src/video/native_touch.rs` の `native_touch_is_activation_tap` / `native_touch_should_request_focus_claim` の子窓の引数を「プロセスが前面か」から 3.1 と同じ「自分のルートが前面か」に替える。トップレベルは root == hwnd なので、今の `presenter_is_foreground` と同じ答えになる。引数を 1 つ (`root_is_foreground`) にまとめ、同じ意味を 2 つの綴りで持たない。
- タッチは本体のタップで再生・停止しない。ただし左右のタップの `SeekMedium`・360 度のドラッグなどのジェスチャは前面化のタップでも認識する (2026-08-08 の実機の判断。変えない)。**変える範囲は 2 つだけ** (Astra 1 回目 P2-3): 前面が mIV の別の窓のとき、(1) 前に出すタップの合成クリックが操作バーの部品に届かなくなる (`suppress_widget_primary`)、(2) 最初の接触で前面の取り戻し (`RequestFocusClaim`) を求めるようになる (`native_window_pump.rs` の presenter 由来の要求の扱いは変えない)。
- 受け身の窓のタッチは `NativeMediaTouchRoute::ActivateOnly` が所有し、その判定は今も `src/key_input.rs` の公開済みの登録を読む。マウスで解いた公開の時間差は、タッチには残る (今回は変えない。§11 に後続として記録する)。
- 実機の留保: Windows の `WM_POINTERACTIVATE` があるため、`WM_POINTERDOWN` の時点の前面が前面化の前の値である保証は無い (§1.1147 §5.2 と同じ。実機確認の項目に残す)。

### 3.4 操作バーの部品への前面化クリック (利用者の決定、2026-12-18)

窓の中の動画・F12 と複数ウィンドウの動画窓・音楽の VST の画面の presenter は子窓で、操作バー (再生ボタン・シークバー・×・サイドパネル) も同じ presenter に描く。前面化クリックは操作バーの上でも捨てるので、**前面が mIV の別の窓のとき、操作バーの部品は 2 回目のクリックで効く** (今まで: 前面が mIV の別の窓なら 1 回目で効き、本体のクリックも再生・停止になっていた。他のアプリから戻るときは今も 2 回)。全画面は操作バーが `WS_EX_NOACTIVATE` の独立の窓なので、1 回目で効くまま。

agy の実装レビュー 1 回目の指摘で分かった変化で、統括が利用者に (a) 2 回のまま (他のアプリから戻るときと同じ、構造が単純) / (b) 本体だけ捨てて操作バーは 1 回目で効かせる (overlay の部品の押下と転送の規則まで前面化の印を見る必要がある) を尋ね、利用者の決定は「一旦(a)でいいとおもう」(2026-12-18)。どの窓が前面か見た目で分かりにくい件は、統括が別の番号で扱う (この番号では扱わない)。

### 3.5 変えないもの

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
| 同上 | 全画面 (`FullscreenBorderless`、popup) | 捨てる | 捨てる + 事実を送る (App は 3.2 の押下の境界の処理だけ) |
| 同上 | 独立の窓の placement (`NativeVideoPlacement::DetachedWindow` = `WindowedAt`、トップレベル) | 捨てる | 全画面と同じ (今の通常の F12 から作る経路は見つかっていない。Astra 1 回目 P3) |
| 同上 | 動画の切り替え待ちの出力 (`native_video_source_swap_pending`。連続再生の次送りなど) | 通常の出力と同じ WndProc。App では ParkedLive の左ボタンの変換を通らない | 3.2 の共通の受け口を通る |
| マウス左 (前面の窓へ) | どれも | 通常のクリック | 変えない (ルートが前面なら捨てない) |
| 右・中・X ボタン | どれも | 通す | 変えない |
| タッチ | 子窓 | プロセス単位の前面化タップ | 窓単位 (3.3) |
| 操作バーの部品 (再生ボタン・シークバー・×・サイドパネル) への左クリック | 窓の中の動画・F12 と複数ウィンドウの動画窓・音楽の VST の画面 (子窓の presenter に描く) | 前面が mIV の別の窓: 1 回目で効く。他のアプリ: 2 回目 | どちらも 2 回目 (3.4、利用者の決定) |
| 全画面の HUD の独立の窓 | 全画面だけ | `WS_EX_NOACTIVATE`・`MA_NOACTIVATE`。1 回目で効く | 変えない |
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
3. App (ParkedLive、通常の出力): 実際の ParkedLive への移行の経路で App を ParkedLive にし、受け身の描画を挟まずに `MouseActivationEaten` を渡す → 戻る要求が 1 回 (manager の `activation_intent` で確かめる。要求の件数だけで判定しない)。続けて左の離しを渡しても 2 回目の要求にならない。復帰を確定してから届いた離しでも再生・停止しない。能動のときに `PlaybackClick` を残し (押下だけ渡して離しを渡さない)、実際の経路で ParkedLive に移してから `MouseActivationEaten` → 復帰を確定 → 左の離し: 再生・停止しない (Astra 2 回目 P2-1)。modal の間は既存の拒否のまま。Remote が操作を持っている間は、要求は作られ、復帰は確定しない (既存の左ボタンと同じ)。右の押下 → `MouseActivationEaten` (または通常の左の押下・離し) → 右の離し: 復帰だけが成立し、リング・ジェスチャ・短い右クリックは実行されない (Astra 2 回目 P1-1)。
4. App (ParkedLive、切り替え待ちの出力): `src/app/native_video.rs` の切り替え待ちの既存の fixture (`install_swap`、23263 行付近・24148 行付近) を使い、**実際の ParkedLive への移行で `native_video_parked_live_input_window_id` と pending の所有者を一致させ**、`poll_native_video_source_swap_pending` 経由で `MouseActivationEaten` を drain → manager の `activation_intent` で戻る要求が 1 回。前面の窓への通常の左クリック (押下・離し) も、切り替え待ちの間は戻る要求になり再生・停止しない (旧コードは通常の押下に入る)。別の所有者からの poll ではイベントが消費されない。右の押下 → 左 → 右の離しの順も 3 と同じく確かめる (Astra 2 回目 P3)。
5. App (能動): `MouseActivationEaten` → 再生・停止しない・360 度・拡大のドラッグが始まらない。直前に古い `PlaybackClick` を残した状態 (押下だけ届いて離しが届いていない) で `MouseActivationEaten` → 続く左の離しで再生・停止しない (旧コード・押下の境界の処理なしでは落ちる)。egui の fallback メニューが開いていれば閉じる。兄弟の context (別の detached の窓・メインの窓) の player の状態・押下の状態が変わらない。
6. overlay: overlay が入力を所有している状態 (`wants_pointer_input`・modal) でも `MouseActivationEaten` が App へ転送される。操作部が押されない・HUD の命令が出ない。
7. タッチ: `native_touch_is_activation_tap` / `native_touch_should_request_focus_claim` の表を `root_is_foreground` で書き直し、子窓で「前面が同じプロセスの別の窓」が前面化のタップになることを足す。presenter の `WM_POINTERDOWN` の配線で、同じ PID・別の HWND の前面を渡したとき `suppress_widget_primary` と `RequestFocusClaim` が立つ。ParkedLive (`ActivateOnly`)・modal (`Cancelled(ModalOwned)`)・複数の接触の既存の挙動が変わらない。
8. 1 の純関数のテストは、同じ PID・別の HWND を実際に判定に渡す形にする (前面の取得は差し替えられる形)。

ブランチでは関連テストだけ流す (lib 全件は統括が master で流す)。

§7 の追加回帰 (実装レビュー 1 回目対応):

- `activation_1149_native_cancel_survives_grid_idle_restore_and_clears_output_guides`: 通常/pending の右押下 → eaten/通常左 → 本番の一覧 idle → 実際の復帰確定 → 右離し。ring/gesture、メニュー/閲覧終了の短右設定、能動の F12 相当も確認する。同じ出力にガイドを先に置き、両方の None 命令を確認する。旧実装は idle で抑止を失い、ガイド消去も欠ける。
- `activation_1149_eaten_clears_parked_left_record_across_request_collection`: 古い ParkedLive 左押下を残して eaten、実際の要求回収、左離し。要求配列の重複排除に頼らず再要求が無いことを確認する。
- `activation_1149_pending_without_matching_fullscreen_does_not_consume_activation`: drain 開始時に fullscreen_idx が None なら共通受け口が状態変更しないこと。旧実装は照合前に要求・押下記録を変更する。
- 配送テストは正常な `epoch == generation` と render のみへの eaten 配送に更新する。既存メニューテストは Pending/Idle への型置換だけを行い、期待する動作は維持する。

§7 の追加回帰 (実装レビュー 2 回目対応):

- `activation_1149_video_consumed_release_survives_sibling_park_without_snapshot_close`: 読み込み中で snapshot を作れない能動静止画を、実際の動画復帰確定が close する経路を通す。旧 `eb1487cd7` は兄弟 close が取消を Idle に戻す。
- `activation_1149_sibling_close_preserves_other_native_press_state`: 兄弟 close で左・右・中押下とメニュー閉鎖相関を破棄しない。旧コードは無条件に破棄する。
- `activation_1149_native_owner_close_resets_all_native_press_state`: 逆方向の保護対照。player/pending 出力の持ち主の close では従来どおり全入力状態を初期化する。旧コードでも成功すべきケース。
- `activation_1149_menu_dismiss_right_press_consumes_its_release_for_all_drag_modes`: ring/gesture の短押し、Disabled の長押しで開いたメニューを右押下で閉じ、その右離しは短右動作を起こさない。旧コードは Idle に戻してメニュー再表示・閲覧終了へ進む。

§7 の追加回帰 (実装レビュー 3 回目対応):

- `activation_1149_media_exchange_ends_old_native_press_before_next_video`: `detached_media_exchange_tests` の実ナビゲーションで Disabled 右押下 → 静止画交換 → close → 次動画。旧 `75c6a56a6` は交換時に Pending と last_move を残す。次動画の長押しメニューと旧出力の遅い離しによる操作がないことを確認する。
- `activation_1149_source_swap_transfers_native_press_lifetime_without_reset`: 同じ presenter の pending source swap 完了では Pending と last_move が残る保護対照。旧コードでも成功すべきケース。
- `activation_1149_pending_output_discard_ends_press_only_for_its_owner`: 別所有者の破棄要求は状態を保ち、実際に所有 pending 出力を破棄すると Consumed と last_move を消す。旧 `75c6a56a6` は破棄時に両方を残す。既存の owning close テストにも last_move の初期化を追加した。
- ParkedLive の復帰の保持は既存の `activation_1149_native_cancel_survives_grid_idle_restore_and_clears_output_guides` と兄弟 close を挟むテストを維持する。既存 close テストの変更は捕捉した所有事実の引数追加だけで、期待値は変えない。

§7 の追加回帰 (実装レビュー 4 回目対応):

- `activation_1149_sibling_still_navigation_preserves_parked_pending_output`: 既存 pending fixture の A を保持して能動静止画 B を実ナビゲーションで送る。A の出力 identity、target、owner、要求時刻、押下、last_move が不変で B は進む。旧 `e680699a8` は B の deferred 非動画入口で A を破棄する。
- `activation_1149_direct_parked_bundle_retire_resets_only_actual_output_owner`: 静止画 payload の retire は保持し、新規メディア用の ParkedLive 通常 player の直接 retire は入力を初期化。旧コードは後者を消さない。
- `activation_1149_manual_collection_missing_origin_discards_native_press`: Collection の Manual で移動元が最新版から消えた実 root install の分岐を通し、再挿入されない native player の押下と last_move を消す。旧コードは残す。
- `healthy_deferred_swap_transfers_the_same_output_identity` に、deferred 開始直後と完了後の Pending / last_move 保持を追加。移譲を誤って初期化しない保護対照で、旧コードでも成功すべきケース。
- close の既存テストは所有判定を呼び出し前のローカルへ取り出すだけで、期待値は変更しない。

§7 の追加回帰 (実装レビュー 5 回目・1件目対応):

- `activation_1149_ready_swap_allows_sibling_still_navigation_once_without_changing_pending`: 実 deferred 完了で通常/tile の後段 pending を生成し、兄弟 B の resolver/poll と `handle_fs_navigation` の両経路を確認する。B は3枚のうち0→1へ1回だけ進み、空の継続フレームで再移動しない。A の後段 pending 全フィールド、押下、last_move は不変。旧 `f4603511f` は pending の存在だけで true/早期 return し B が進まない。
- `activation_1149_ready_swap_owner_keeps_early_return_without_second_navigation`: 同じ2種類の後段 pending について所有者自身は従来どおり true/早期 return し、別の navigation request を作らず pending を保持する。旧コードでも成功すべき保護対照。
- 5回目の2件目（通常 nav が兄弟のタイル表示状態を消し得る問題）は未修正。テストはその状態の保持を期待せず、今回の後段 pending と押下の所有契約だけを確認する。

§7 の追加回帰 (実装レビュー 6 回目対応):

- `activation_1149_ready_swap_allows_sibling_still_navigation_once_without_changing_pending` を B の `0→1→2` へ延長。1枚目の描画観測後に2回目の実 nav を渡し、通常/tile の両 pending、resolver/UI の両経路で A の全 pending フィールド・押下・last_move が不変であることを確認する。旧 `49abc5304` は tile の2回目で stale reopen 取消へ入り A の pending を消す。
- `activation_1149_stale_tile_cancel_keeps_foreign_pending_and_cancels_owner_pending` を追加。モード無効の前提で、同じ数値 idx の非所有 context の取消は pending と入力を保持し、所有 context の取消は pending と従来の reopen bool/deadline を消す。前半は旧コードで失敗し、後半は従来動作の保護対照。入力自体は取消関数の破棄対象ではないため、どちらでも保持する。

§7 の追加回帰・fixture 訂正 (設計担当が流した `fcfd02b45` の関連542件の3件失敗への対応):

- `source_swap_f12_gate_matches_only_current_owner_context` と `section1476_tag_field_waits_only_for_a_source_swap_owned_by_the_mounted_context` は変更しない。旧実装は一致する input stamp に加えて registry binding を要求し、既存の期待に反して false を返した。入力受付述語を旧契約へ戻す。
- `activation_1149_source_swap_input_stamp_and_bound_output_owner_are_distinct` を追加。実 pending fixture の parked 所有者を poll 外で mount すると、input stamp の問いは false、binding による実出力所有は true。input を一致させると両者 true、兄弟へ戻すと両者 false。旧実装は最初の入力受付述語も true と答え、2つの問いを区別できない。
- `activation_1149_ready_swap_allows_sibling_still_navigation_once_without_changing_pending` の1枚目の表示処理を訂正。表示観測だけでは Ready→Presenting の描画ラッチを通らず ACK が無視され、`fs_navigation_sequence_blocks_new_target` が2回目の nav を止めていた。既存の `poll_fs_nav_lock` → `fs_nav_holdover_for_draw` → 表示観測を順に呼び、2回目の前に表示待ちが完了したことも確認する。B の0→1→2、空フレームで再移動しないこと、A の全 pending フィールド・押下・last_move 不変の期待は維持する。本番のナビゲーション判定は変更しない。

`cancel_stale_video_tile_reopen` の本番呼び出し元は以下の6か所。全て同じ関数内で pending の所有を判定し、所有者自身がモード無効で到達した場合の消去は維持する。

| 呼び出し元 | reason / 対象 idx |
| --- | --- |
| `defer_native_video_source_swap_until_decoder_free` の更新前 | `deferred-update` / target_idx（reason が tile 以外） |
| 同関数の出力移譲開始 | `deferred-start` / from_idx（reason が tile 以外） |
| `try_navigate_native_video_fullscreen` | `wheel-navigation` / fs_idx（モード無効） |
| `try_start_native_video_fast_swap` | `native-fast-swap` / fullscreen_idx（自身の後段 pending なら手前で待機する） |
| `open_native_video_target` の通常 open 分岐 | `wheel-open` / from_idx（tile restore 以外） |
| `open_fullscreen_from_fs_navigation_with_contract_and_landing` の通常 nav 分岐 | `fs-navigation` / fullscreen_idx（tile restore 以外） |

§7 の追加回帰はすべて `4cd90bbb2` の関連テスト (nextest、1051 件) に含めて成功した (2026-12-18)。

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
6. 操作バーの部品 (3.4、利用者の決定): F12 の窓を前面にしてから、メインの窓の中の動画の再生ボタン・シークバーをクリック: 1 回目は前に出るだけで、2 回目で効く。F12 の動画窓の操作バー、音楽の VST の画面の部品も同じ (別の mIV の窓が前面なら 2 回目で効く)。全画面の動画では、他のアプリから戻るときも操作バーは 1 回目で効く (今と同じ)。

### 9.1 実機確認の結果 (サブ PC2、2026-12-18)

観測者はサブ PC2 の Claude。ビルドは master `3b351742b` の build-dev (§1.1149 は master の `0e6108e9c` で入っている)。画面 1920x1200・拡大率 100%、RDP。クリックは画面操作ツールのマウス、前面の窓は写真のタイトルバーと `fgwatch.ps1` の記録で確かめた。依頼文と報告は `C:\home\mimageviewer-subpc\v640m\1149\` (1 回目 `brief-subpc-1149.md` → `results-return`、F のやり直し `brief-subpc-1149-f.md` → `results-f-return`)。

| 確認 | 手順 (報告の番号) | 結果 |
|---|---|---|
| 1 メインの窓の中の動画 | F のやり直し F-2〜F-5 (画像の窓を `Alt+Tab` で前面にしてから) | 1 回目は前に出るだけで再生は続いた (1:31.867 → 1:34.467)。2 回目で一時停止、3 回目で再開 |
| 2 F12 の動画の窓 | 1 回目 B-5〜B-7 (メインの窓が前面から) | 1 回目は前に出るだけ (2:13 → 2:15)、2 回目で一時停止、3 回目で再開 |
| 3 受け身の動画の窓 | 1 回目 E-3 (画像の窓が前面から)、E-7 (エクスプローラーが前面から) | どちらも動画の窓へ戻り、ログ `parked-live activation queued` が出た。E-3 は再生が続いた (2:36.167 → 2:38.800)。E-7 は動画が最後まで終わっていて再生の継続は判断できず (経路は E-3 と同じなので、やり直しはしない) |
| 4 全画面、他のアプリから戻る | 1 回目 A-4〜A-6 | 戻るクリックで止まらず (30.800 → 33.467)、全画面に戻った後のクリックで一時停止・再開 |
| 6 操作バーの再生ボタン | 1 回目 C2-3〜C2-5 (F12 の窓)、F のやり直し F-8・F-9 (メインの窓) | どちらも 1 回目は前に出るだけで再生は続き、2 回目で一時停止、3 回目で再開 |
| 5 タッチ | — | 依頼から外した (サブ PC2 で確かめられない) |

- 音楽の VST の画面の部品は、VST3 プラグインの用意が要るので依頼から外した (未確認)。
- 1 回目の F-3 で、画像の窓のタイトルバーを押したときにメインの窓の動画が閉じた。§1.1149 の変更ではなく v6.3.0 から同じ動きで、一度待機 (ParkedLive) を経た動画の context が F12 でメインへ移った後に起こる。§1.1160 として起票した。F のやり直しでは、待機を経ない動画で同じ操作をして閉じなかった (F-10)。
- F12 は `[fs-key]` (egui 側) に出ていて `[native-video-key]` には出ないが、前面が動画の窓の egui の窓だったため (ログの `foreground=` から)。仮想デスクトップの切り替えで Win・Ctrl が動画の窓に届いた行は `outcome=no_match` で、何の操作にもなっていない。

## 10. レビュー記録

- 実装レビュー 8 回目 (Astra / high、対象 `4cd90bbb2`、`activate-click-1149-impl-review-r8.md`): **ACCEPT**。構造的修正への合意を維持。入力受付 (`current_context_owns_source_swap_pending`) と実出力の所有 (`current_context_holds_source_swap_output`) の振り分け、連続ナビゲーションの fixture の訂正 (表示待ちの解除を本番の手順で通す) に残る指摘なし。7 回目までの静的レビューが owner=Some 側の契約の変化を見落としていたことを Astra 自身が記録。修正後の関連テストは 1051 件すべて成功 (`4cd90bbb2`、nextest)。

- 実装レビュー 7 回目 (Astra / high、対象 `fcfd02b45`、`activate-click-1149-impl-review-r7.md`): ACCEPT (静的)。ただし同じ版の関連テストで 3 件失敗し、下の対応の後に 8 回目を受けた。

- 関連テスト失敗への対応 (設計担当が run-heavy で流した `fcfd02b45` の関連テスト、関連542件中539件成功・3件失敗、2026-12-18): F12・タグ欄の入力受付述語を旧 input stamp 契約へ戻し、4〜6回目で必要な出力所有の問いを別名の `current_context_holds_source_swap_output` へ分離した。poll 外の parked 所有者を識別する必要性を新規テストに記録した。兄弟連続 nav テストの失敗は描画ラッチを欠いた fixture の問題で、既存の readiness・描画・表示観測を通すよう訂正した。期待値は弱めていない。修正後のコンパイル・テスト・fmt・再レビューは未実施。新しいレビュー結果ではない。

- 実装レビュー 6 回目 (Astra / high、対象 `49abc5304`、`activate-click-1149-impl-review-r6.md`): 「修正後に ACCEPT」、構造的修正への合意は維持。兄弟静止画の2回目の nav が `cancel_stale_video_tile_reopen` から A の tile pending を消す P2 に対応し、同関数の pending 破棄を共通 helper の所有照合後に限定した。全6呼び出し元を棚卸しし、連続 nav と所有者自身の取消のテストを補強した。owner のない reopen bool/deadline と、mounted cache の idx へ向ける overlay 消去は変更していない。タイル表示状態を別番号の起票候補へ切り分ける設計担当の判断に Astra は異論なし。対応後のコンパイル・テスト・fmt・レビュー再確認は未実施で、新しい ACCEPT は受領していない。

- 実装レビュー 5 回目 (Astra / high、対象 `f4603511f`、`activate-click-1149-impl-review-r5.md`): 「修正後に ACCEPT」、構造的修正への合意は維持。今回は指示どおり1件目だけ対応。出力移譲後の通常/tile pending の true/早期 return を source pending と共通の所有 helper に揃え、兄弟の通常 nav と所有者の待機をテストに追加した。通常 nav に戻った後の tile pending の直接消去も、後段 pending 不変のため同じ照合に限定した。2件目の App-global なタイル表示状態・モード・再開要求の後処理は変更していない。§1.1149 の押下状態に関係しない既存問題として、別番号での起票候補へ回す（設計担当の判断。Astra 6 回目で異論なし）。対応後のコンパイル・テスト・fmt・レビュー再確認は未実施で、新たな ACCEPT は受領していない。

- 実装レビュー 4 回目 (Astra / high、対象 `e680699a8`、`activate-click-1149-impl-review-r4.md`): REVISE。構造的修正への合意は維持。P1 は兄弟静止画ナビゲーションの pending 破棄を context/binding 所有照合で修正し、既存テストの可変 receiver と引数の借用競合を事前ローカルへ変更した。P2 は直接 retire の実 payload drop と Collection の再挿入されない player の破棄で入力を初期化した。実 deferred 開始での状態保持確認も追加。対応後のコンパイル・テスト・fmt・再レビューは未実施で、ACCEPT は受領していない。

- 実装レビュー 3 回目 (Astra / high、対象 `75c6a56a6`、`activate-click-1149-impl-review-r3.md`): 「修正後に ACCEPT」、構造的修正への合意は維持。P2 の動画→静止画の窓交換で古い押下が残る退行に対し、出力を所有したまま捨てる境界で共通の入力初期化を行うよう修正し、破棄／移譲の経路を棚卸しした。P3 の close の二重判定・初期化は捕捉済みの所有事実の引数と1回の呼び出しへ集約した。対応後のコンパイル・テスト・整形・レビュー再確認は未実施であり、新しい ACCEPT 結果は受領していない。

- 実装レビュー 2 回目 (Astra / high、`activate-click-1149-impl-review-r2.md`): REVISE。構造的修正への合意は維持。P1 の兄弟 context close による native 押下状態の破棄は実出力の所有判定へ限定した。P2 のメニュー閉鎖押下は左取消と同じ `Consumed` として離しまで保持する。P3 は pending idx 照合の保証を「開始時 None と drain 中の変化」に限定して説明し、コードは変更していない。対応後のコンパイル・テスト・整形・再レビューは未実施。設計担当が流した関連226件成功は対応前の検証資料であり、今回の変更の成功結果ではない。

- 実装レビュー 1 回目 (Astra / high、対象 `99eed74e9`、`activate-click-1149-impl-review-r1.md`): REVISE。構造的修正への合意は維持。P1 は native の取消後の右離しが一覧 idle と復帰をまたぐと短い右クリックになる所有問題。既存フィールドを native の型付き状態へ置換し、通常・pending・能動の取消を共通化した。P2 は owner の可視性を `pub(crate)` へ揃え、receipt/owner を既存診断へ接続した。P3 は配送の世代と、古い左押下・要求回収を挟むテストを補強した。設計担当が採用した agy 指摘 (出力別ガイド消去、メニュー閉鎖時の repaint、対象 idx 照合、不要な pump 配送除去、フィルタの通過列一致) も対応した。対応後のコンパイル・テスト・整形・再レビュー・実機確認は未実施。操作バーの初回クリックの仕様判断は保留のまま変更していない。

- 設計 1 回目 (Astra / high、2026-12-18、記録は統括のメモのフォルダの `activate-click-1149-design-review-r1.md`): REVISE。WndProc が前面の事実で捨て、App が ParkedLive の復帰を決める責務の分け方には合意 (前回の P1 の公開の時間差は解消)。ただし動画の切り替え待ちの出力が ParkedLive の分岐を通らない (P1-1) ため、detached の構造的修正への合意は保留。P2: overlay の転送の保証、押下の無い離しの前提、タッチの範囲と留保、左の押下が持つ取消・メニューの閉じ。P3: 独立の窓の placement、HUD の命令の分類、テストの追加。→ 3.2 に共通の受け口と押下の境界の処理、3.3 に範囲と留保、§4・§7 を直した。
- 設計 2 回目 (Astra / high、同じセッションの resume、`activate-click-1149-design-review-r2.md`): REVISE。**「症状パッチではなく構造的修正である」という主張に明示で合意** (描画末尾の登録表への依存・新しい detached 用フラグ・時間窓を入れず、§2 第 3・5 項を満たす)。切り替え待ちの経路の左ボタン以外の絞り込みを後続に回す判断にも賛成。P1: 共通の受け口が ParkedLive の左の押下を復帰で消費すると、右ドラッグ中の左の押下による取消に届かない。P2: ParkedLive の復帰でも古い押下の記録を終わらせる、Remote の説明を今のコードに合わせる。P3: 切り替え待ちのテストに実際の所有者を設定する。→ 3.2 の押下の境界を両方の状態に共通にし (押下の記録の破棄・右ドラッグの取消)、Remote は通常の左ボタンと同じ通過、§7 の 3・4 を直した。
- 設計 3 回目 (Astra / high、resume、`activate-click-1149-design-review-r3.md`): **ACCEPT**。構造的修正への合意を維持。P3 の補足 2 点 (Remote の拒否は受付と確定の 2 か所、右ドラッグの取消は操作面も照合) を 3.2 に入れた。ParkedLive の可視の動画では egui 側が右ドラッグを所有しないので二重の取消にならないこと、通常の出力でも取消を足す必要があること、単一の native の動画の出力の前提が既存の排他 (`src/app.rs` 73818 行付近・79004 行付近) と整合することも Astra が確かめた。
