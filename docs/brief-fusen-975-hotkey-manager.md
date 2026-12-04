# 指示書: 付箋ボードのホットキーメニューに区切り線と「ボードの管理…」を足す (§1.975)

利用者の要望 (2026-12-04、試用の前の確認で):
「ホットキーででるメニューですが、見るだけにする、の下にあるボード一覧と、見るだけにする、の間に、----のような区切り線をいれられますか？
また、最初にボードを追加しようとしたとき、どこから追加できるか探しそうですが、ホットキーの中かにメニューを入れることは可能でしょうか。」
利用者の選択: 「管理画面を開く」(mIV のメインの窓を前に出し、既存の「ボードの管理」を開く)。
利用者の了承: 「管理画面を開くことで、ゲーム等の全画面が一度終了するのはOKとしたいとおもいます」。

## 1. 変えること

1. `ref_board/hotkey_runtime.rs` のホットキーメニュー (`menu_entries`) で、「見るだけにする / 動かせるようにする (&M)」とボード一覧
   (または「ボードがありません」) の間に `MenuAction::Separator` を 1 つ入れる。既存の native 側は Separator を描ける (`board_native::create_menu`)。
2. ボード一覧の後に区切り線と **「ボードの管理… (&B)」** を足す (アクセスキーは既存の H/M/G/A/F/1〜9 と重ならない文字。B が使えるか確かめる)。
   ボードが 0 件でも出す (最初にボードを作る入口なので)。
3. 「ボードの管理…」を選んだら、mIV のメインの窓を前に出し、既存の `App::open_ref_board_manager` で管理画面を開く。

## 2. 前提として確かめたこと (設計担当、コード読み)

- ホットキーメニューは board スレッドの `NativeMenu::show` (`board_native.rs`)。メニュー用の窓を `SetForegroundWindow` してから `TrackPopupMenu`、
  閉じた後に「メニュー用の窓がまだ前面で、元の窓が有効なら元の窓へ前面を戻す」→ メニュー用の窓を `SW_HIDE`。
- 選ばれた項目は `run_hotkey_menu` → `menu_command` → `Event::Command(Command)` で reducer へ。App への経路は、service の通知
  (`drain_notices`) と `set_repaint_context` で渡された egui Context の `request_repaint` (board → App は通知だけ)。
- メインの窓を前に出す共通の処理は `window_activation::activate_main_window(hwnd_raw, &PlacementSlot, &ctx, reason)`。
  トレイのスレッド (`tray.rs` の do_show_window)・二重起動のスレッド (`single_instance.rs`) から、UI スレッド以外で既に呼ばれている。
  トレイに隠れていた場合の App 側の後処理は `sync_after_restore` (window_visible が真なら何もしない、冪等)。
  クリップボード取り込みは App の UI スレッドから同じ関数を呼び、`TrayHidden` のとき `sync_after_restore` を呼ぶ (`activate_clipboard_capture_main`)。
- `App.main_hwnd` と `App.placement_slot` は `update_phases.rs` で設定される。
- 管理画面は `App::show_ref_board_manager` がメインの viewport で描く (`app.rs` のメインのダイアログ群)。共通 modal に `ref_board_manager_visible()` で登録済み。
  mIV が全画面表示中 (`fullscreen_idx` が Some) は、全画面の viewport の後ろになり見えない。今の入口 (ツールメニュー) は全画面中には使えないので、これまで問題にならなかった。

## 3. 設計案 (Sol の設計レビューで確かめてほしい)

### 3.1 前面を mIV へ渡す時点
メニューを閉じた直後は mIV のプロセスが前面を持っている。ここでメニュー用の窓を隠すと、Windows は次の窓 (ゲームなど) を有効にし、
後から App の UI スレッドで `SetForegroundWindow` しても前面のロックで拒否され得る。そこで:

- 「ボードの管理…」が選ばれたときだけ、`NativeMenu::show` の「元の窓へ前面を戻す」を行わず、**board スレッドがメニュー用の窓を隠す前に**
  `activate_main_window` を呼んでメインの窓を前に出す (トレイ・二重起動と同じく UI スレッド以外から呼ぶ)。
- そのために App は、起動後に `main_hwnd`・`placement_slot`・egui Context を service へ渡す (`set_repaint_context` と同じ形の 1 回の登録)。
  未登録 (起動直後など) なら前に出さず、ログだけ残す。
- 選択結果の判断 (戻すか、メインを出すか) は `run_hotkey_menu` / `MenuLoop` の型で表し、native は判断しない。
  例: `MenuLoop::show` の後に「選ばれた項目が OpenManager なら、戻さずに activate」の分岐を、選択 id と entries から純粋関数で決める。

### 3.2 App へ「管理画面を開く」を届ける
- service に App 向けの要求 (例: `AppRequest::OpenManager`) を足し、board がそれを積んで `repaint` する。App は既存の per-frame poll
  (`ui_dialogs/ref_board.rs` で通知を drain している所) で取り出し、次を行う:
  1. `activate_main_window` の結果が `TrayHidden` だった場合に相当する後処理として `sync_after_restore(ctx)` (冪等なので常に呼んでよいか確かめる)。
  2. `open_ref_board_manager()`。
- 要求は「最後の 1 回」だけ意味があるので、bool 1 つ (AtomicBool) か件数を持たない形にする。積み上がる queue にしない。

### 3.3 開けないとき
- ほかの共通 modal (環境設定など) が開いている、リモートが操作を持っている、などで管理画面を開けないとき:
  案: メインの窓を前に出すだけにして、管理画面は開かない (既存の modal を優先)。通知は出さない / 出す、を決める。
  既存のツールメニューからの入口が同じ状況でどう制限されているかに揃える。
- mIV が全画面表示中:
  案 1: 全画面中は管理画面を全画面の viewport 側で描く (編集用追加パックのダイアログ・VST3 マネージャと同じ既存の方式)。
  案 2: 全画面を閉じて一覧へ戻ってから開く。
  設計担当は、閲覧の状態を変えない案 1 を推す。ただし描画を 2 か所に持つことになるので、既存の方式の仕組みに乗れるかを確かめたい。
- F12 の別ウィンドウ (detached viewer) は対象外とし、メインの窓だけを前に出す。detached の述語・viewport の寿命には触れない (凍結ルール)。

### 3.4 状態の組み合わせを減らす検討 (CLAUDE.md「設計の簡素化」)
- メニューの選択から App が開くまでの間に、ホットキーやトレイの操作が重なっても、要求は「管理画面を開く」の 1 ビットで、
  開いていれば `open_ref_board_manager` は何もしない (既に開いていれば List に戻さない現行の挙動)。追加の取消や世代は持たない。
- まれな失敗 (activate の失敗、SetForegroundWindow の拒否) は既定の割り切り: ログだけ残し、再試行しない。

## 4. テスト (実装担当が足す。ビルド・テストは設計担当が run-heavy で行う)

- ホットキーメニューの entries: 「見るだけにする」とボード一覧の間に Separator、末尾に区切り線と「ボードの管理… (&B)」。ボード 0 件でも出る。アクセスキーの重複が無い。
- 「ボードの管理…」の選択で、前面を元の窓へ戻さず activate を 1 回呼び、App 向け要求が 1 つ立つ (MenuLoop と activate を差し替えた handler-level test)。
  ほかの項目の選択では従来どおり戻す。キャンセル (id 0) では何もしない。
- App: 要求を drain すると管理画面が開く。既に開いていれば状態を変えない。ほかの modal が開いているときの扱い (3.3 で決めたとおり)。
- 既存のホットキーメニューのテスト (`hotkey_runtime.rs` の entries の位置を見ているもの) を新しい並びに合わせる。

## 5. 文書
- 設計書 `docs/reference-board-975-plan.md` §9.3 のメニューの説明と、実装記録 (§14 の新しい節)。
- `docs/keymap-spec.md` の付箋ボードの節にメニュー項目のアクセスキーがあれば更新。
- 公開文書 (マニュアル) は付箋ボードの公開時にまとめて書く (未公開機能)。

## 6. 決まり
- 実装担当は `cargo fmt` (引数なし) 以外の cargo を実行しない。コミットしない。
- 受けていないレビューを文書に「ACCEPT」と書かない。
- まれな失敗は既定で割り切る (ログ + 再試行しない)。

## 7. Sol の設計レビュー (2026-12-04、ACCEPT WITH CHANGES) を受けた確定事項

§3 と食い違う所は、この節を優先する。

1. **本番経路と前面を渡す位置 (P2)**: 本番のホットキーメニューは `Driver::open_menu` を通る (`run_hotkey_menu` は本番の呼び出し元が無い)。
   今の `MenuLoop::show` は、返った時点で前の窓への復帰と `SW_HIDE` が済んでいるので、show の後の分岐では遅い。
   - `TrackPopupMenu` の終了後、**復帰・hide の前に**呼び出し側の選択処理を呼べる境界を作る。選択は共通の型
     (例: `MenuSelection::Board(Command) / OpenManager / None`) へ純粋関数で解決し、native はその型が指定する終了操作だけを行う
     (`OpenManager` なら前の窓へ戻さず activate してから hide、それ以外は従来どおり)。
   - App 向けの操作は board の Command にしない (board の書き込み停止などの受付条件に巻き込まない)。native 側の有効 / 無効 (MF_GRAYED) の判定も新しい操作を扱う。
   - board スレッドから共有の `activate_main_window` を呼ぶのはよい。App は既存の `main_hwnd`・同じ `PlacementSlot`・Context が揃ってから、**一つの値として** service へ登録する。
     取得用のロックと engine / host の借用を解放してから呼ぶ。前面化の完了は非同期になり得るので、直後の `GetForegroundWindow` の一致待ちや再試行は足さない。
2. **トレイ復元の後処理 (P2)**: `sync_after_restore` は初回の復元で、保持していた全画面メディアへ Focus や presenter の前面化を要求し、渡した前面を別の面へ戻し得る。
   - この要求では既存の `sync_after_restore_with_policy(ctx, MainRestorePolicy::PreserveForeground)` を使う。
   - App 向け要求は、native の復元が App を起こし得る時点 (activate) **より前に** 公開する。App 側では、この要求の処理をトレイの後処理 (TrayEvent) より先に置き、
     先に通常の (Activate の) 復元処理が走る窓を残さない。順序を実装とテストで固定する。
3. **mIV の全画面表示中 (P2)**: **案 2 に確定**。App 側で **メインが所有する通常の全画面だけ** を既存の終了経路で閉じ、その後に管理画面を開く。
   `fullscreen_idx` を直接書き換えない。F12 の別ウィンドウの状態・寿命は保つ (detached の凍結ルール)。
   利用者は「管理画面を開くことで、ゲーム等の全画面が一度終了するのはOK」と了承している。
4. **受付 (P2)**: 管理画面の入口自体には modal / Remote の受付判定が無い (ツールメニューは外側の chrome gate で制限されている)。App 側に受付を一か所置く:
   - 既に管理画面が開いていれば、その状態 (Name / Delete を含む) を保つ。
   - それ以外の共通 modal が開いている、または Remote が操作を持っているときは、要求を消費して開かない (保留して後から開く状態は持たない)。既存の modal を優先し、追加の通知は出さない。
5. **配送とテスト (P3)**: 要求は 1 ビット (AtomicBool)。消費は `swap(false, …)`。起こすのは `request_repaint_of(ViewportId::ROOT)` を明示する (既存の `request_repaint()` は現在の viewport が対象)。
   テストに次を足す: 本番 Driver からの「activate → hide」の順序、キャンセル・項目メニューは従来どおり前の窓へ戻す、要求の消費と再発行、トレイ復元との重複、
   既存の Name / Delete 状態の保持、modal / Remote での拒否、通常の全画面を閉じてから開くことと F12 の分離。未使用の `run_hotkey_menu` だけを検査しない。
