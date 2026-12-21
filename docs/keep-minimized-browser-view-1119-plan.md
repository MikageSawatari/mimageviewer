# §1.1119 最小化していたメインを、外部から開いた閲覧の窓の間も最小化のまま保つ — 設計

- 対象: [next-release-backlog.md](next-release-backlog.md) §1.1119。**案 1 で v6.5 (利用者の決定 2026-12-18、統括経由)**:
  「1.1119は案１でお願いします。」「対応は急がないのでv6.5にまわしましょう」。v6.4 には入れない。
  実装と lib 全件は v6.4 の公開の後に始める (それまで vendor に手を入れない)。
- ブランチ: `claude/keep-minimized-1119-4de8f1` (master `9ee3edbbb` から)。
- 担当: 設計・検収 ClaudeCode Opus 5.5、実装 Codex GPT-6.1 Sol / high、独立レビュー GPT-6.3 Astra / high。
- 関連: [return-to-caller-463-plan.md](return-to-caller-463-plan.md) §6.3 (閉じたときに戻す先)、
  [browser-to-miv-impl-plan.md](browser-to-miv-impl-plan.md) 段階 4 (開くときの復帰の方針)、
  [detached-rework-plan.md](detached-rework-plan.md) §2・§11。

## 1. 要望と範囲

- 利用者の観測: `--view` の窓が出るとき、メインの窓も表示される。
- 範囲 (backlog の決定): **最小化からのときだけ**、メインを最小化のまま閲覧の窓 (`--view`・ブラウザ連携) を開く。
- 範囲外: トレイからの場合。閲覧の窓は immediate viewport で、描画が親 (ROOT) の pass に乗る。トレイでは ROOT の
  HWND が隠れ (`SW_HIDE`)、子を描く pass の資格が別の問題になる (BA-5)。R4 (deferred viewport) まで扱わない。
  トレイからは今のとおり、保存した配置で前面化せずに表示へ戻す。
- 表示中・未起動 (`NotRunning`) は今のまま。
- 合わせて直すもの (§5 のサブ PC の確認で分かった): 閲覧の窓の位置の指定が無いとき (`--view`) の既定の位置を、
  最小化中のメインの仮の座標 (-32000,-32000) から決めてしまい、窓が画面外に出る (§3.2)。
- 合わせて直すもの (§11.1 の設計レビューで分かった、案 1):
  - 閲覧の窓の描画の間引きを、メインの見え方ではなく閲覧の窓自身の見え方で決める (vendor eframe、§3.3)。
  - 閲覧の窓からメイン専用のダイアログを開くとき、メインが最小化なら前に出す (§3.4。トレイは閲覧の窓も隠れるので扱わない)。
  - どちらも今の「F12 の窓を開いたままメインを手で最小化」の場合も直す。

## 2. 今の作り (コードの参照、master `9ee3edbbb`)

- 開くとき: `prepare_browser_overlay_open` ([browser_presentation.rs:170](../src/app/browser_presentation.rs)) が
  毎回 `restore_for_browser_overlay` ([browser_presentation.rs:268](../src/app/browser_presentation.rs)) を呼ぶ。
  呼び元は `install_direct_media_reader_for_open` ([startup_ops.rs:2797](../src/app/startup_ops.rs)) と、一覧から開く受付
  ([app.rs:79734](../src/app.rs)) の 2 か所。
- `restore_for_browser_overlay` は、(1) 既存の別窓の保留中の show の focus を退役させ、(2) native で
  `restore_main_window_with_policy(.., MainRestorePolicy::PreserveForeground)` を呼び、(3) App 側の
  `sync_after_restore_with_policy(.., PreserveForeground)` を呼ぶ。
- `restore_main_window_with_policy` ([window_activation.rs:90](../src/window_activation.rs)) は、操作の直前に読んだ OS の状態
  (`IsWindowVisible`・`IsIconic` → `ActivationState`) で分ける。
  - `TrayHidden`: 保存した配置で戻す。`PreserveForeground` では `SW_SHOWNA` ([tray.rs:103](../src/tray.rs))。
  - `Minimized`: `Activate` は `SW_RESTORE`、`PreserveForeground` は `SW_SHOWNOACTIVATE` (最小化が解け、前面化しない)。
    **§1.1119 が変えるのはこの腕だけ。**
  - `Visible`: 何もしない。
- `sync_after_restore_with_policy` ([tray_integration.rs:410](../src/tray_integration.rs)) は `window_visible` が真なら即 return する。
  最小化はトレイではないので `window_visible` は真のままで、最小化からの場合は何もしない。
- `PreserveForeground` を `restore_main_window_with_policy` に渡すのは browser overlay だけ。ほかの利用は付箋ボードの
  `sync_after_restore_with_policy` だけで ([ref_board.rs:197](../src/ui_dialogs/ref_board.rs))、こちらはトレイからの同期の
  focus の有無にしか使わない。
- 閉じるとき: 受付で決めた `MainReturn::Minimize` (`external_view_main_return_now`、[browser_presentation.rs:69](../src/app/browser_presentation.rs))
  を `DetachedCloseOwner` で運び、`apply_detached_close_batch` ([detached_close.rs:91](../src/app/detached_close.rs)) が
  `minimize_main_without_activation` (`SW_SHOWMINNOACTIVE`) で最小化する。メインが最小化のままなら、これは既に最小化の窓への
  同じ操作になる。
- 閲覧の窓の既定の位置: 開く要求に位置が無く (`--view` は `placement: None`)、保存した位置も使えないとき、
  `default_detached_viewer_window_placement` ([detached_placement.rs:49](../src/app/detached_placement.rs)) がメインの
  `GetWindowRect` (`geometry::read_outer_rect`) に 48 (論理) を足した位置に 960×720 で置く。今は開く前に最小化を解いているので、
  この時点のメインは画面上の位置を持つ。最小化中の `GetWindowRect` は (-32000,-32000) 付近の仮の座標を返す。
  保存した位置は `detached_window_runtime_placement_is_usable` (タイトルバーがどこかのモニタに乗るか) で検査され、画面外の位置は
  次回の位置に使われない。

## 3. 方針

**browser overlay の native の復帰で、最小化のメインには何もしない。** 判定は今と同じく、native の操作の直前に読んだ
OS の状態 (`ActivationState::Minimized`) で行う。

- `MainRestorePolicy::PreserveForeground` の `Minimized` の腕を「何もしない (ログを 1 行)」に変える。意味は
  「前面を奪わない。利用者が最小化したメインはそのままにし、トレイに隠れたメインだけを見えるようにする」になる。
  `TrayHidden` の腕 (`SW_SHOWNA`、保存した配置) と `Visible` の腕は変えない。`Activate` も変えない。
  - 新しい variant を足す案 (`RevealFromTray` など) は採らない。`PreserveForeground` を native へ渡すのは browser overlay だけなので、
    variant を足すと `PreserveForeground` の `Minimized` の腕 (`SW_SHOWNOACTIVATE`) に呼び手が無くなり、テストできない分岐が残る。
    付箋ボードの利用は `sync_after_restore_with_policy` だけで、この腕に届かない。
  - 腕の選択は、HWND を使わない純粋な関数 (例: `minimized_main_show(policy) -> Option<SHOW_WINDOW_CMD>`、または同じ意味の小さな enum)
    に切り出し、headless のテストで両方の policy を検査する。HWND を持たない headless の App ではこの native の経路を通らないため。
- `restore_for_browser_overlay` の (1) (旧い show の focus の退役) と (3) (`sync_after_restore_with_policy`) は変えない。
- 閉じるとき (§1.463 §6.3) は変えない。`MainReturn::Minimize` の最小化は、メインが最小化のままなら何も変えない。
  開いている間に利用者がメインを表示に戻していれば、閉じたときに最小化へ戻る (マニュアルの「開いている間に mIV の一覧で
  操作していても戻ります」と同じ、§1.463 で決めた動き)。
- App に状態を足さない。要求・seed・runtime の値 (`MainReturn`) も変えない。

### 3.1 描画と入力が続く根拠 (コードの読み、実機は §5)

- eframe (vendor) は、Windows では最小化中の viewport でも要求された Full の UI を走らせる
  ([frame_output.rs](../vendor/eframe/src/native/frame_output.rs) の `PassDecision::for_viewport`、`windows && minimized`)。
  paint は viewport 自身の可視性で決める。immediate の子 (閲覧の窓) は親の UI の中で描かれ、子の paint は子自身の可視性で決まる
  (PATCHES.md の段 2c-3b)。
- 最小化の窓には WM_PAINT が届かないので、eframe は期限の来た ROOT の再描画の要求を damage (`ScheduledRepaint`、Full の pass) として
  記録して回す ([run.rs](../vendor/eframe/src/native/run.rs) の `schedule_redraw_requests`、631-638 行)。LogicOnly になるのは
  `MissedRedrawDeadline` だけ (§11.2 P3-1)。
- 子の入力も間引かれる (§11.1 P2-1): immediate の子は自分では描けず `RepaintNext(親)` を返し
  ([wgpu_integration.rs:862](../vendor/eframe/src/native/wgpu_integration.rs))、`run.rs` の格上げ (`promote_immediate_child`、
  536-541 行) は間引きを**親**の可視性で判定する。ROOT 宛ての要求 (worker の完了などの `ctx.request_repaint()`) も ROOT の可視性で
  間引かれる。間引きは予約の時刻を「今 + 100 ms」(`INVISIBLE_WINDOW_REPAINT_INTERVAL`) より早くしない下限で、既に早い予約があれば
  それに統合される (168-183 行)。さらに、pass の終わりに最小化・非表示の窓の pass は 10 ms 眠る
  (`sleep_if_invisible_or_minimized`、[winit_integration.rs:26-30](../vendor/eframe/src/native/winit_integration.rs)、wgpu 1013-1019・1262 行、
  glow 873-879・1163 行、§11.2 P2-1)。メインが最小化中は、閲覧の窓の連続の操作 (ページ送り・ホイール・ドラッグ) がこれらで遅れる。
  今でも「F12 の窓 + メインを手で最小化」で同じ。§3.3 で直す。
- 子の窓は owner を持たない top-level の窓で (egui-winit・eframe に owner の指定が無い)、メインの最小化で一緒に隠れない。
- ROOT への `ViewportCommand::Focus` は、winit 0.30 の `focus_window` が最小化の窓では何もしない (`is_minimized` の検査)。
  開く経路に残る ROOT の Focus がメインの最小化を解くことは無い。

### 3.2 既定の位置の基準を、最小化中はメインの元の位置にする

- `default_detached_viewer_window_placement` の基準の rect を、メインが最小化中 (`IsIconic`) のときは
  `geometry::read_normal_outer_rect` (`GetWindowPlacement` の `rcNormalPosition` を画面座標に直したもの、既存の関数) にする。
  最小化でないときは今のまま `read_outer_rect` (最大化中のメインの基準も変えない)。
- 意味: 既定の位置は「利用者が見ているメインの位置の近く」。最小化中のメインの `GetWindowRect` は位置ではなく、
  最小化を解いたときに戻る位置 (`rcNormalPosition`) がそれに当たる。値の出どころを正すだけで、guard・clamp・fallback を足さない。
- 選択は HWND を使わない純粋な関数に切り出す (例: `detached_seed_main_rect(iconic, outer, normal) -> Option<PhysicalRect>`)。
  最小化中に `read_normal_outer_rect` が読めなかったときは、今の固定の rect (32,32)-(992,752) に落ちる経路と同じにする
  (新しい fallback を作らない。読めないのはまれな失敗で割り切り)。
- 経路の列挙 (§11.1 P2-2 で補った): 既定の位置の持ち主はこの関数 1 つ。呼び元は
  `detached_viewer_window_placement` ([detached_placement.rs:74](../src/app/detached_placement.rs)、保存した位置が使えないとき)、
  `offset_detached_image_window_placement` (app.rs:76363 付近、モニタが取れない・ずらした位置が使えないとき)、
  別窓の追加・しおりからの別窓 (app.rs:77537 付近、startup_ops.rs:2574 付近)、`placement: Some` でも使えない位置のとき
  (browser_presentation.rs:103 付近)。持ち主を直すので全部まとめて直る。行番号は master `9ee3edbbb` の目安で、実装者が確かめる。
- 最大化から最小化したメインでは、`rcNormalPosition` は最大化を解いたときの通常サイズの位置で、最大化に戻るときの rect ではない。
  定義は「最小化中は通常サイズの復元位置を基準にする」とし、`WPF_RESTORETOMAXIMIZED` の分岐は作らない (§11.1 P3-1)。
  +48 の結果が画面内に収まる保証が無いのは今の既定の位置と同じで、clamp は足さない。メインの `read_outer_rect` を読むほかの場所は
  ROOT のフルスクリーンの背景の rect (`fullscreen_backdrop_physical_rect`、[ui_fullscreen.rs:36011](../src/ui_fullscreen.rs)) で、
  メインの全画面の背景の窓の rect と比べる値で、§1.1119 の変更はこの経路を通らない。実装担当の調べ (2026-12-20) で、
  「表示中に動画の全画面を始める → presenter の起動待ちの間にメインを最小化 → 次の Full の pass」で最小化中にも読まれうると分かった
  (app.rs:110995 → ui_fullscreen.rs:30043・35741・36011、コードの参照。実機での発生・表示への影響は未確認)。今の挙動で、§1.1119 は
  変えないので、範囲外として残す (同じ基準の直しが要るかは、症状の報告があったら別の項目で見る)。

### 3.3 描画の間引きを、子孫の窓まで含めた見え方で決める (vendor eframe)

- 今: `run.rs` の `RenderScheduler::schedule_repaint` と `promote_immediate_child` は、要求を受けた窓 (immediate の子の格上げでは親)
  が `is_invisible_or_minimized` なら 100 ms に間引く。間引きの目的は「RedrawRequested が届かない窓の空回りを防ぐ」こと
  (egui #7776、`INVISIBLE_WINDOW_REPAINT_INTERVAL` のコメント)。
- 今の sleep: `sleep_if_invisible_or_minimized` は pass の窓 (immediate の子の格上げでは親) だけを見て 10 ms 眠る (§3.1)。
- 変更: 「この window の pass が、見えている窓を描くか」という問いを 1 つ置き、間引き (100 ms の下限) と pass の終わりの 10 ms の sleep の
  両方がそれで決める。どれも見えていなければ今のまま (空回りの防止を残す)。
- **問いの定義** (§11.2 P2-2。既存の `is_viewport_or_descendant_visible` をそのまま共有しない):
  - 見えているかは native の窓の状態で読む (`is_invisible_or_minimized` と同じ `is_visible()`・`is_minimized()`)。
    `ViewportInfo::visible()` は minimized・occluded から作った値で、トレイで `set_visible(false)` した子 (tray_integration.rs:310-314) や
    HWND 作成前の viewport を見えていると扱うので使わない。HWND (winit の Window) が無い viewport は見えている根拠にしない。
  - 調べるのは、その pass で描かれる immediate の子孫 (孫を含む)。deferred の子 (自分の pass を持つ) の枝は親の判定に入れない。
    deferred の pass では、その下の immediate の子孫を調べる。
  - 木の探索 (親 ID で子孫をたどる) は既存の関数と共通にしてよいが、問いごとの「見えている」の条件は分けて名前を付ける。
    既存の Full UI の資格・surface の paint の資格・occlusion の扱い (`is_viewport_or_descendant_visible` の利用、PATCHES.md の
    136-138・172-177 行の契約) は変えない。
- **持ち主** (§11.2 の表):
  - `WinitApp` (winit_integration.rs:115-135) に「この WindowId の pass が見えている窓を描くか」を問う内部の関数を足す。
  - wgpu (wgpu_integration.rs:571-608、`shared.viewport_from_window` と `viewports`) と glow (glow_integration.rs:532-550、
    `glutin.viewport_from_window` と `viewports`。既定の `render_target` の WindowId からのハッシュでなく実際の対応表) が答える。
  - `run.rs` の `schedule_repaint` (482-491) と `RepaintNext` の格上げ (533-548) がその答えを scheduler へ渡す。scheduler の
    期限の計算と予約の統合 (168-183・372-379) は変えない。
  - wgpu 1262 行・glow 1163 行 (通常の Full の pass の終わり) の sleep を同じ答えで決める。UI を走らせない pass (wgpu 1013-1019・
    glow 873-879) と LogicOnly の sleep は今のまま。
- **変えない**: `schedule_redraw_requests` (run.rs:631)。そこは ROOT 自身に OS の `RedrawRequested` が届くかを決める場所で、子が
  見えていることを理由に最小化の ROOT へ `request_redraw()` を送ると、250 ms の期限待ちに入る (§11.2)。最小化の ROOT は今のまま
  damage で Full の pass を回す。
- 空回り: 見えている子があること自体では無限の再描画にならない (予約は期限で消費され、damage は統合され、作業が無ければ `Wait`)。
  連続の再描画を求める処理の頻度は scheduler では抑えず、present (AutoVsync が既定。present しない経路もある) に任せる。
  「必ず vsync で抑えられる」とは言えないので、§7.1 で CPU を見る。新しいタイマー・待ちは足さない。
- `vendor/eframe/PATCHES.md` の段 2c-3a・3b の隣に段を足し、45-46 行の hidden repaint の方針と 161-165 行で残した sleep との関係
  (なぜ見えている子があるときだけ外すか) を書く。vendor は共有の土台なので、ブランチで lib 全件 (`test-lib-full.ps1`) と vendor の
  eframe のテスト (wgpu・glow の両方の構成、`scripts/test-full.ps1:180-192` と同じ) を流す。

### 3.4 閲覧の窓からメイン専用のダイアログを開くとき、メインが最小化なら前に出す

- 今: `request_main_window_dialog_from_viewer` ([main_window_dialog.rs:24](../src/app/main_window_dialog.rs)) は、環境設定・お気に入り編集の
  表示の印を立てて `Opened` (または要求元を閉じる `OpenedCloseViewer`) を返すだけ。描画先は ROOT。メインが最小化だと
  ダイアログは見えず、共通のモーダルの判定で閲覧の窓のキー操作も止まる。
- もう 1 つの入口 (§11.2 P1-1): 閲覧の窓の右クリックの「アプリケーションで開く…」→「外部ツールの設定…」
  (`MenuCommand::OpenExternalToolSettings`、[context_menu.rs:2672-2676](../src/ui_dialogs/context_menu.rs)) は `open_preferences_page` を直接
  呼び、受付の結果を捨てる (preferences.rs:3447-3463)。このコマンドは閲覧を閉じる扱いで (context_menu.rs:434-442・1593-1607・2935-2948)、
  環境設定が開いていると閉じるときの戻しは何もしない (detached_close.rs:81-86・108-114)。§1.1119 を入れると、最小化から開いた閲覧で
  これを選ぶと、閲覧の窓が閉じて環境設定が最小化のメインに残る。
- 変更: **受け付けた後、メインが最小化 (`external_view_main_return_now` が `Minimize`) なら、native でメインを前に出す**。
  これを 1 つの関数 (例: `reveal_minimized_main_for_root_dialog(ctx)`) にし、次の 2 か所から受付の成功の後に呼ぶ。
  - `request_main_window_dialog_from_viewer` の `Opened`・`OpenedCloseViewer`。
  - `OpenExternalToolSettings`。`open_preferences_page` ではなく `open_preferences_request` の戻り値を見て、`true` のときだけ呼ぶ。
    右クリックのメニューの閉じる規則は変えない。
  - ほかに、閲覧の窓の入力から ROOT に描くメイン専用のダイアログを開く入口があれば同じ関数を通す。実装者が
    `open_preferences_request`・`open_preferences_page`・`show_preferences = true`・`show_favorites_editor = true` の呼び元を列挙し、
    閲覧の窓の入力から届くかを分類して報告する (一覧のキー・ゲームパッドの Grid の腕・テスト・Remote / MCP は届かないか範囲外、§13)。
- 前に出す操作は native の `activate_main_window` だけで、ROOT への `ViewportCommand::Focus` は送らない (§11.2 P2-4)。
  `OpenedCloseViewer` は要求元がメイン自身の全画面 (`viewer_session_blocks_main_window`) で、閉じる handoff が Focus を持つ
  (ui_fullscreen.rs:33287-33306・close_return.rs)。そこへ別の Focus を足さない。メインが最小化中はメイン自身の全画面に
  キー・マウスが届かないので、この組み合わせは実際にはほぼ起きないが、規則は「受け付けたら、最小化なら前に出す」の 1 つにする。
- `foreground_main_context_dialog` の ROOT の腕 ([external_view_dialog.rs:115-130](../src/app/external_view_dialog.rs)) と共通にするのは、
  native でメインを前に出す部分 (hwnd・placement slot・テストの差し替え `test_effects`) だけ。その腕のトレイの同期と ROOT の Focus は
  今のまま変えない (§1.463 §5.5)。
- **トレイは扱わない** (§11.2 P2-3 への対応、状態の組み合わせを減らす): トレイに入れると閲覧の窓も隠れる
  (`sync_retained_viewport_visibility_for_tray`、[tray_integration.rs:310-314](../src/tray_integration.rs))。閲覧の窓に入力が届かないので、
  閲覧の窓からトレイのメインへダイアログを開く経路は無い。`sync_after_restore` (保持した viewport の復帰・フォルダーの変更の確認・
  media surface の復帰) を独立の context の中から呼ぶ問題 (§11.2 P2-3) もこれで起きない。最小化では `window_visible` が真のままで、
  `sync_after_restore` は要らない (§2)。
- 閉じた後の戻し先は変えない。外部の閲覧の窓の `MainReturn` は受付で決めた値のまま運ばれる。ダイアログを閉じてから閲覧の窓を閉じると
  最小化へ戻る (§1.463 §6.3)。ダイアログが開いたまま閲覧の窓を閉じると、今のモーダルの no-op (detached_close.rs:97-125、
  section1463_tests.rs:724) のまま、メインは表示のまま。
- `Refused`・受付の失敗では何もしない (今のまま)。

### 3.5 閲覧の窓から一覧・別の場所へ移るとき、メインが最小化なら前に出す (実装レビュー 1 回目 P1)

- 今: [return-to-caller-463-plan.md](return-to-caller-463-plan.md) の閉じる経路の表と分類の規則は、「閲覧を閉じて一覧や別の場所
  (フォルダ・お気に入り・グループ・本の一覧など) を見せる操作」を「戻さない (閉じる値を外側へ返さない)」とし、その時点でメインが
  見えている前提を、開くときの復帰 (`restore_for_browser_overlay`) に置いていた (同書の「受けたときにメインの表示は戻っている」)。
  §1.1119 で開くときに戻さなくなると、最小化から開いた閲覧で、コンテナのページの BS などで閲覧の窓が閉じ、一覧はメインに出るが
  メインは最小化のまま残る (コードの参照。画像の経路は ROOT への Focus だけを送り、最小化を解かない、§3.1)。マニュアルの
  「一覧に戻る」の説明とも食い違う。
- 変更: **明示の「一覧・別の場所へ」の判断の所で、メインが最小化なら native で前に出す。** 判断は §3.4 と同じ関数
  (`external_view_main_return_now` が `Minimize` のときだけ `activate_main_window`、ROOT の Focus を足さない、トレイは扱わない) を使う。
  - 呼ぶ所 (§11.4 の表。行番号は HEAD `c8a81e0ed`):
    | 入口 | 置き場所 |
    |---|---|
    | BS (コンテナのページ、`close_to_page_list`) | ui_fullscreen.rs:50274-50301 の `close_fullscreen_to_page_list()` を呼ぶ腕 |
    | native の動画の `FsBackToList` | native_video.rs:14097-14100 |
    | ゲームパッドのお気に入りの picker (smart folder を含む) | gamepad_input.rs:6292-6317 の閲覧を閉じる所 |
    | お気に入りの slot・前・次 | gamepad_input.rs:8757-8784・8894-8918 |
    | 場所の picker・リング (`LocationJump`) | gamepad_input.rs:6386-6424・8786-8813 → location_jump.rs:45-62 の共通の helper |
    | ドライブ・今のドライブのルート | drive_jump.rs:169-249・295-315 |
    | 保存したグループ (リング) | gamepad_input.rs:9164-9192 (受付 → 閉じる → 一覧の取り直し、の受付の後) |
  - 置き方: 共通の helper があるところは helper の「閲覧のセッションが開いていて、それを閉じて移る」腕に 1 回置く。受付の検査がある
    入口は受付の後。閉じるのが断られた・失敗したときは呼ばない。一覧のキー (app.rs:65278-65298) やメインのメニュー (ui_main.rs の
    場所のメニュー) はメインの入力で、閲覧の窓が前面の間は受け付けない (app.rs:65203-65222) か、最小化のメインには届かない。
    これらが同じ helper を通っても、メインが表示中なら何もしない (判断は「今メインが最小化か」だけ)。
  - 閲覧の窓の種類 (外部の閲覧・F12) で分けない。F12 の窓 + メインを手で最小化で BS したときも前に出る (今は最小化のまま。
    一覧を求めた操作なので前に出すのが正しい)。
- **変えない**:
  - 閉じるだけの操作 (Esc・× ・右クリックの「閉じる」・リングの「閉じる」・`close_fullscreen_to_page_list_for_user` の経路) は今の
    戻し方 (§1.463 §6.3) のまま。普通の画像の BS は `action.close` で閉じる扱い (ui_fullscreen.rs:38865-38875・37133-37165) で、
    `User` の閉じる値を返して最小化へ戻る。§1.463 の分類どおりで、§1.1119 の前と同じ (開くときに戻したメインを閉じるときに最小化に
    戻していた) なので変えない。
  - 失敗・タイムアウト・presenter が閉じた等の自動の終了 (native_video.rs:2677-2696・2774-2784・4244-4264・4311-4328、
    app.rs:110506-110523) は前に出さない。§1.463 の分類で、自動の終了は「メインを見せる意図」を持たない (§11.4、案 B を採らない理由)。
  - `DetachedToggle` は外部の閲覧では受け付けない (app.rs:102580-102589) ので対象外。
  - 閉じる確定の 1 か所 (active_viewer_close の batch) で推し量る形は採らない。閉じる値の有無では、一覧への移動・失敗・ほかの終了を
    区別できない (§11.4)。
- 一覧を見せる別の入口が後から増えたら、同じ関数を通す (設計書と 463 の分類の規則に 1 行足す)。

## 4. 同じ形の入口と終わりの列挙

| 経路 | 今 | 変更後 |
|---|---|---|
| `--view` / ブラウザ連携の受付 → `prepare_browser_overlay_open` (DirectMedia・一覧から開く受付の 2 か所) | 最小化を解いて後ろに表示 | 最小化のまま |
| 閲覧の中から開くメインの文脈の確認 (ArchiveConversion・Document、`foreground_main_context_dialog`) の描画先が ROOT | `activate_main_window` で前に出す | 変えない (§1.463 §5.5)。判断を §3.4 と共有する関数に切り出す |
| 同じく描画先が ROOT 以外 | トレイのときだけ `restore_for_browser_overlay` | 変えない (最小化の腕に届かない) |
| 閲覧の窓から開くメイン専用のダイアログ (§1.1129 の環境設定・お気に入り編集、`request_main_window_dialog_from_viewer`) | 印を立てるだけ (最小化だと見えず、閲覧のキーも止まる) | 最小化なら native で前に出す (§3.4) |
| 閲覧の窓の右クリックの「外部ツールの設定…」(`OpenExternalToolSettings`) | 環境設定を開き閲覧を閉じる (最小化だと環境設定が見えないまま残る) | 受け付けたら、最小化なら native で前に出す (§3.4) |
| 閲覧の窓からメイン専用のダイアログ (メインがトレイ) | 閲覧の窓も隠れていて入力が届かない | 変えない (§3.4) |
| 閲覧の窓の入力・ROOT 宛ての再描画 (メイン最小化中) | 100 ms の下限で間引かれ、pass の終わりに 10 ms 眠る | 閲覧の窓が見えていれば間引かず眠らない (§3.3) |
| 閲覧の窓から一覧・別の場所へ移る (BS のページの一覧・`FsBackToList`・お気に入り・場所・ドライブ・保存したグループ) | 開くときに戻したメインに一覧が出る | 最小化なら native で前に出す (§3.5) |
| 閲覧の窓を閉じるだけ・普通の画像の BS・自動の終了 | 閉じる値どおりに戻す (最小化へ) / 戻さない | 変えない (§3.5) |
| 開けずに一覧で終わる (`foreground_browser_open_refusal`) | `activate_main_window` で前に出す | 変えない (結果を見せる) |
| 閉じる (`apply_detached_close_batch`、`MainReturn::Minimize`) | `SW_SHOWMINNOACTIVE` | 変えない (既に最小化なら変化なし) |
| 閉じた後の前面 | Windows が決める | Windows が決める (記録は §5) |
| トレイから (`TrayHidden`) | `SW_SHOWNA` で表示 | 変えない (範囲外、BA-5) |
| 表示中 (`Visible`) | 何もしない | 変えない |
| 未起動 (`NotRunning`) | 起動でメインも出る | 変えない |
| 付箋ボードからメインを開く (native は `Activate`、App の同期だけ `PreserveForeground`) | トレイの同期 | 変えない (native の `PreserveForeground` の最小化の腕を使わない) |
| 位置の指定が無い閲覧の窓の既定の位置 (`default_detached_viewer_window_placement`) | メインの `GetWindowRect` + 48 | 最小化中は `rcNormalPosition` + 48、ほかは今のまま (§3.2) |
| 使える位置の指定がある閲覧の窓 (ブラウザ連携の `placement: Some`) | 指定の位置 | 変えない (使えない指定は既定の位置へ、上の行) |

## 5. 着手前の実機の確認 (サブ PC)

- 依頼: `C:\home\mimageviewer-subpc\k1119\brief-subpc-k1119.md`。試験用の差分 `54af257f9` (最小化なら native の復帰をせずに return)
  の build-dev で、メインを最小化したまま `--browser-view` の画像と `--view` の動画を開き、描画・`→`・窓の大きさの変更・`Space`・`Esc`
  を見る。比べるためにメインが表示中の場合も 1 回。
- 結果 (2026-12-18、観測: サブ PC (DESKTOP-4060TI) の Claude。返却 `C:\home\mimageviewer-subpc\k1119\results\report-k1119.md`):
  - A (メイン表示中、ブラウザ連携の画像): 閲覧の窓が前面に出て `Esc` で閉じた。メインは表示のまま。ログに `probe1119` は無い。
  - B (メイン最小化中、ブラウザ連携の画像、`placement: Some`): 描画・`→`・窓の大きさの変更 (広げた部分も描き直された)・`Esc` が
    正常。メインは最後まで最小化のまま (`IsIconic=True`)。B-5 の中央のクリックで前の画像に戻ったのは、クリックの位置で前後に
    送る仕様 (`fullscreen_click_nav_base_delta`、中央より左は前) による (コードの参照。クリックの正確な位置は報告に無い)。
  - C (メイン最小化中、`--view` の動画、`placement: None`): 窓は表示中・前面だったが、rect (-31952,-31952)-(-30976,-31193) の
    画面外に置かれた (ログ `[detached-placement] window_id=3 ... outcome=Exact`)。最小化中のメインの rect (-32000,-32000) +
    48 の位置で、§2 の既定の位置の計算と一致する (コードの参照)。再生は終わりまで進んだ (`presented=274 fps=29.8 late_drop=0`)。
    `[ui-frame-gap] 3207.7ms`・`4659.6ms` (`presentation=DetachedWindow`) が出た。画面外の窓に WM_PAINT が届かないためか、
    最小化の ROOT の間引きのためかは未確認。HUD・`Space`・`Esc` は窓が見えないため打ち切り (未確認)。
  - ERROR・panic の行は無い。
- 判断: 位置の指定がある場合 (B) は描画・入力とも止まらない。C の画面外は既定の位置の基準の誤りで、§3.2 で直す。
  C の HUD・`Space`・`Esc` と frame gap は、実装後のサブ PC の再確認 (§7.1) で見る。

## 6. テスト

- 足す: 腕の選択の純粋関数の表 (`Activate`・`PreserveForeground` × `TrayHidden`・`Minimized`・`Visible`)。`PreserveForeground` +
  `Minimized` が何もしないこと、`Activate` + `Minimized` が `SW_RESTORE` のままであること。filter は `section1119_`。
- 足す: 既定の位置の基準の純粋関数 (§3.2) の表。最小化中は normal の rect、最小化でないときは outer の rect、最小化中に normal が
  読めないときは None (呼び元が今の固定の rect に落ちる)。最小化中の基準から `geometry::default_placement` で作った位置が
  (-32000 付近ではなく) normal の rect + 48 になること。filter は `section1119_`。
  負の画面座標のモニタ・作業領域のずれ・150% DPI (+48 論理 = +72 物理)・最大化から最小化 (通常サイズの位置を採る)・
  最小化でない最大化 (今の outer を採る) を含める。
- 足す: 位置の優先順位 (使える指定 > 使える保存 > 既定、使えない指定・保存から既定へ)。
- 足す (vendor、§3.3、§11.2 の表):
  - 問いそのものの headless のテスト (scheduler に true/false を渡すだけでは木からの判定を検査できない): immediate の子・孫、
    deferred の下の immediate (親の判定に入れず、deferred の pass では入れる)、metadata は visible でも native では hidden、
    HWND の無い viewport、最後の見えている子の退役。native の状態を読む部分は差し替えられる形にする。
  - scheduler: ROOT への直接の要求・子からの格上げの両方。どれも見えなければ 100 ms の下限が残る。既にある遅い予約を早めない・
    早い予約は統合される (今の性質を保つ)。
  - pass の終わりの sleep の判定を wgpu・glow の両方で。
- 足す (§3.4): 閲覧の窓 (linked・実際に独立の context を投影した状態の両方) からメイン専用のダイアログを受け付けたとき、メインが
  最小化なら前に出す要求が 1 回出る、表示中・トレイなら出ない、`Refused` では出ない。ROOT への Focus を新たに送らない。
  右クリックの「外部ツールの設定…」の native・egui の両方の経路で、受け付けたとき・受け付けなかったとき (前に出さない)、閉じる規則が
  今のままであること。`OpenedCloseViewer` (即時に閉じる・親の一覧への戻り待ち・閉じるのを断られた) で今の Focus の handoff が
  変わらないこと。閉じる: ダイアログを先に閉じてから閲覧を閉じる (最小化へ戻る)、ダイアログが開いたまま閲覧を閉じる (今の no-op)。
  native の効果は `test_effects` の差し替えの形で数える。`section1129_main_dialog_from_viewer` の「detached を閉じない」期待は保つ。
- 期待を改める既存のテスト: headless の `browser818_presentation_*`・`section1463_*` は HWND を持たず native の腕を通らないので、
  期待が変わるものは無い見込み (実装者が grep で確かめ、あれば指示書の範囲で列挙して改める)。弱める・消すのは不可 (§2-8)。
- 関連テストの範囲: `browser818_presentation`・`browser818_close_policy`・`section1463_`・`section1129_`・`window_activation`・
  `detached_window_geometry`・`section1119_`、vendor の eframe のテスト。vendor に触れるので本体 lib 全件も流す
  (CLAUDE.md のテストの段階分けの例外、`test-lib-full.ps1`)。

## 7. 実機確認 (実装後)

### 7.1 サブ PC の再確認

- 実装の build-dev で、§5 の C (メイン最小化中の `--view` の動画) をやり直す: 窓が画面内 (メインの元の位置 + 48) に出ること、
  HUD・`Space` の一時停止と再開・`Esc` で閉じた後もメインが最小化のままであること、`[ui-frame-gap]` の有無。
  B を 1 回 (最小化のまま開けること) と A を 1 回。
- 結果 (2026-12-21、観測: サブ PC (DESKTOP-4060TI) の Claude。`4ccfff0bb` の build-dev (core は `f56f7ca51` から、SHA-256 `47CF80D2…430EB`)、
  使い捨ての `--data-dir`、1920x1200・100%。依頼文と結果は `C:\home\mimageviewer-subpc\k1119b\`):
  - 期待どおり: メインを最小化して開いた B〜H では、閲覧の窓を開いてもメインは最小化のままだった。ログの
    `browser overlay: preserving minimized main window` は 7 回で、開くたびに 1 回出た。メインが表示中の A では出ていない。
    `Esc` で閉じたとき (B・C・H) と、普通の画像を `Backspace` で閉じたとき (D) も、メインは最小化のまま。
  - 期待どおり (§3.2): ブラウザ連携の画像は渡した (200,150)-(1000,750) に出た。`--view` の窓は、メインの通常位置 (628,316) から
    +48,+48 の (676,364)-(1652,1123) に出た (前回の §5 C の画面外は直った)。`[detached-placement]` はすべて `outcome=Exact`。
  - 期待どおり (§3.5): 本のページ (E) と動画 (F、`FsBackToList`) で `Backspace` を押すと、閲覧の窓が閉じてメインが前に出て、
    一覧が見えた。E は本のページの一覧、F は images の一覧。
  - 期待どおり (§3.4): 右クリックの「アプリケーションで開く…」→「外部ツールの設定…」で閲覧の窓が閉じ、メインが前に出て、
    環境設定の「起動と連携」→「外部ツール」の頁が開いた。
  - 期待どおり (§3.3 の CPU): H の CPU は、閲覧の窓を開いたままで 0〜0.016 コア、閲覧の窓も最小化して 0.003〜0.009 コアで、
    空回りは無い。`[ui-frame-gap]` は開閉の前後の 100〜170 ms 程度と、無操作の間の 15〜60 秒の間隔だけだった (§11.1 で不合格にしない)。
    前回の §5 C の 3〜4 秒の gap は出ていない。ERROR は 0 行。panic は終了時の `panic=false` の 1 行だけ。
  - 確かめられなかったこと: C の `Space` の一時停止と再開。最初の写真までに 10 秒の動画が終わっていて、`Space` は 2 回とも
    頭からの再生になった。HUD は出た。サブ PC では追加で確かめず、§7.2 の利用者の確認で見る (統括の判断、2026-12-21)。
  - この回の手順に無かったこと: §3.3 の手触りの比較 (押しっぱなし・ホイール・ドラッグ)、補正パネルの「モデルを管理…」からの環境設定、
    × で閉じたときの戻り先、トレイに入れた後の CPU。§7.2 の利用者の確認で見る。
  - その他 (記録): 閉じた後に前面になったのは、A〜D ともエクスプローラーだった (A でもメインは前に出ない)。D と E では、最小化中の
    メインの一覧が `single`・`05-book.zip` へ移っていた (題名で確認)。開いた場所へ一覧を合わせるのは §1.1119 の前からの作りとみられる
    (コードでは未確認)。
- 手触り (§3.3): メインが表示中とメインが最小化中で、連続のページ送り (キーの押しっぱなし)・ホイールの拡大・ドラッグの移動の
  応答を比べる。間引きが残っていれば 10 fps 程度の差として見える。CPU の使用率は、操作中・無操作の間・閲覧の窓も最小化した後・
  トレイに入れた後で見る (空回りしないこと、§11.2)。
- ダイアログ (§3.4): メイン最小化中の閲覧の窓から、補正パネルの「モデルを管理…」等で環境設定を開き、メインが前に出てダイアログを
  操作できること。閉じた後に閲覧の窓を `Esc` と × の両方で閉じたときのメインの戻り先。右クリックの「外部ツールの設定…」で、
  閲覧の窓が閉じてメインが前に出て環境設定が見えること。
- frame gap は操作と対応付けて読む。無操作の間の gap は不合格にしない (§11.1)。

### 7.2 利用者の実機確認

- メインを最小化したまま、ブラウザ連携と `--view` で画像・動画を開き、メインが出てこないこと、閲覧の窓の表示・操作が今と同じ
  手触りであること、閉じた後もメインが最小化のままであること。
- トレイから・表示中から開いた場合が今と同じであること。
- §7.1 で確かめられなかった・手順に無かった項目: メインを最小化したまま `--view` で動画を開き、`Space` で一時停止して再開できること
  (閉じた後もメインが最小化のまま)。連続のページ送り・ホイールの拡大・ドラッグの手触りが、メインが表示中のときと同じであること。
  補正パネルの「モデルを管理…」で環境設定を開くと、メインが前に出ること。× で閉じたときの戻り先。トレイに入れた後に CPU が空回りしないこと。

## 8. 公開文書

- `htdocs/mimageviewer/manual/external-tools.html` の「ほかのアプリから開いて、閉じたら元のアプリへ戻る」の表と、
  `browser-integration.html` の「重ねて開く窓の動き」に、「最小化していた mIV は、開いている間も最小化のまま」を足す。
  トレイからの場合は開いている間メインが表示される (今のまま) ことが読み取れるようにする。
- 製品ページ・privacy は通信・保存・権限に触れないので対象外。

## 9. 状態の組み合わせを減らす検討 (CLAUDE.md)

- 新しい状態・variant を足さず、既存の policy の 1 つの腕の意味を変えるだけにした (§3)。
- トレイからの場合を同時に扱わない (BA-5 の制約、範囲外)。トレイと最小化で開いている間の見た目が違うことは残る。
- 閉じるときの値・規則 (§1.463 §6.3) は変えない。「開いている間にメインを表示に戻したか」を追う状態は作らない (§1.463 §10 と同じ判断)。
- まれな失敗は割り切り (ログ)。

## 10. detached 憲法 §2 との照合

detached の復帰の持ち主 (browser overlay の開く前の準備) に触れるので、設計担当と独立レビューの双方で
「症状パッチではなく構造的修正である」ことに合意し、[detached-rework-plan.md](detached-rework-plan.md) §11 に記録する。

- 主張: 開くときの復帰は、閲覧の窓の描画に親が必要なために置いた所有の操作 (ブラウザ連携の段階 4)。最小化のメインは、
  eframe が Windows で最小化中の root の UI を走らせるので、子の描画のために最小化を解く必要が無い (§3.1、§5 で実機確認)。
  要らない native の操作を、既存の型付きの方針の 1 つの腕から外すだけで、guard・delay・retry・追加の repaint・一括 reset・
  silent fallback を足さない。
- §2-1・§2-2: rect 一致の捕捉・host_lost・viewport の再生成には触れない。
- §2-3: App に bool / Option を足さない。
- §2-4: placement の保存先・同期経路を作らない。トレイの配置の復帰は変えない。既定の位置 (§3.2) は、既存の 1 つの計算の
  入力の出どころを正すだけで、新しい保存先や seed の持ち主を作らない。
- §2-5: 時間窓を使わない。判定は操作の直前の OS の状態で、今と同じ時点・同じ出どころ。
- §2-6: 実機で新しい症状が出たら、ヒューリスティックを入れずに報告する。
- §2-7: 範囲は `window_activation.rs`・`browser_presentation.rs` (コメント)・`detached_placement.rs` (既定の位置の基準)・
  `main_window_dialog.rs`・`external_view_dialog.rs`・`ui_dialogs/context_menu.rs` (§3.4)、`main_window_dialog.rs` に `ctx` を渡すなら
  その呼び元 (`ui_adjustment_panel.rs:17230-17238`・`ui_metadata_panel.rs:3083-3088`)、
  `vendor/eframe/src/native/{run.rs,winit_integration.rs,wgpu_integration.rs,glow_integration.rs}` と `vendor/eframe/PATCHES.md` (§3.3)、
  テスト (`src/app/tests/section1129_main_dialog_from_viewer.rs` を含む)・マニュアル・設計書。
- §3.3・§3.4 は設計レビュー 1 回目の後に足し、2 回目 (§11.2) で (c)・(d) とも構造的修正として合意を得た。
- §2-8: 既存のテストを消さず弱めない。

## 11. 独立レビューの記録

### 11.1 設計レビュー 1 回目 (2026-12-18、GPT-6.3 Astra / high、session `01a2882d-c081-7d82-b106-8c401da032d3`)

判定 **ACCEPT WITH CHANGES**。構造的修正かの問い (§10) には (a) 最小化の腕を何もしない・(b) 最小化中の既定の位置の基準を
normal の rect にする、の両方に **AGREE** (憲法 §2 の構造的修正)。指摘と設計担当の確認:

- **P1-1 (正しい)**: 閲覧の窓から開くメイン専用のダイアログ (§1.1129 の環境設定・お気に入り編集、
  `request_main_window_dialog_from_viewer`、[main_window_dialog.rs:24](../src/app/main_window_dialog.rs)) は表示の印を立てるだけで
  メインを戻さない。描画先は ROOT なので、メインが最小化中だと見えず、共通のモーダルの判定で閲覧の窓のキー操作も止まる。
  §4 の「§1.1129 のダイアログ」の行は `foreground_main_context_dialog` (ArchiveConversion・Document) との取り違えだった。
  この状態は今でも「F12 の窓を開いたままメインを手で最小化」で起きる既知の問題
  ([fullscreen-main-dialog-1129-1130-plan.md](fullscreen-main-dialog-1129-1130-plan.md) §5、§1.1111 で扱う予定) だが、
  §1.1119 で「最小化から外部で開いた」だけで届くようになる。
- **P2-1 (正しい、§3.1 の私の読みの誤り)**: 閲覧の窓 (immediate child) の描画は `RepaintNext(親の window)` を返し
  ([wgpu_integration.rs:862](../vendor/eframe/src/native/wgpu_integration.rs))、`run.rs:536-541` は間引きを**親**の可視性で判定する。
  メインが最小化中だと、閲覧の窓の入力 1 回ごとの描画が 100 ms 以上遅れる (連続のページ送り・ホイール・ドラッグは 10 fps 程度)。
  今でも「F12 の窓 + メインを手で最小化」で同じ。§1.1119 で、最小化から外部で開くたびにこの状態になる (今はメインを戻すので全速)。
  サブ PC の B は単発のキーだけで、手触りは見ていない。
- P2-2: 既定の位置の呼び出し元は §3.2 の 2 か所より多い (`offset_detached_image_window_placement` の app.rs:76363 付近、
  別窓の追加・しおりからの別窓、`placement: Some` でも使えない位置なら既定へ)。既定の位置の持ち主 1 か所を直すので、まとめて直る。
  列挙を補う。
- P3-1: 最大化から最小化したメインでは rcNormalPosition は通常サイズの位置。「最小化中は通常サイズの復元位置を基準」と定義すれば足り、
  WPF_RESTORETOMAXIMIZED の分岐は要らない。最小化でないとき (最大化を含む) は GetWindowRect のまま。
- P3-2: 付箋ボードは native では Activate (§4 の行を正す)。「何もしない」は native の表示・前面化の操作についての記述にする。
- frame gap: 計測は UI のフレームの開始間隔で、無操作の間の gap は停止の証拠にならない。再確認で操作と対応付ける。
- テストの追加の推奨: メイン専用ダイアログの到達 (linked・independent)、位置の優先順位、複数モニタ・150% DPI、最大化から最小化。
  関連 filter に `browser818_close_policy`・`detached_window_geometry` を足す。

### 11.2 設計レビュー 2 回目 (2026-12-20、GPT-6.3 Astra / high、同じ session)

判定 **ACCEPT WITH CHANGES**。構造的修正かの問い: (a)・(b) は 1 回目の合意を維持、(c) §3.3 (描画を持つ pass と間引きの判断の単位を
そろえる)・(d) §3.4 (ダイアログの受付と表示先の可視性を同じ遷移で確定する) とも **AGREE**。新しい時間窓・retry・追加の repaint・
App の pending 状態は要らない、R4 まで延ばす必要も無い、との判断。指摘と設計担当の確認 (どれもコードで確かめた):

- **P1-1 (正しい)**: 右クリックの「外部ツールの設定…」が §3.4 の受付を通らず、最小化から開いた閲覧で環境設定が見えないまま残る。
  §3.4 に入口を足した。
- **P2-1 (正しい)**: 100 ms の間引きとは別に、pass の終わりの `sleep_if_invisible_or_minimized` (10 ms) が親だけを見る。§3.3 の対象に足した。
- **P2-2 (正しい)**: `is_viewport_or_descendant_visible` は deferred を除かず、`ViewportInfo::visible()` は native の表示の状態ではない
  (トレイで隠した子・HWND 作成前を見えていると扱う)。§3.3 で問いを native の状態で定義し直した。
- **P2-3 (正しい)**: 独立の context の中から `sync_after_restore` を呼ぶと、トレイの復帰の後処理を別の context で走らせうる。
  Astra の案は「native の前面化と main の context の同期を分ける」。設計担当は、トレイでは閲覧の窓も隠れて入力が届かないので、
  §3.4 をトレイに広げないことにした (状態の組み合わせを減らす、CLAUDE.md)。同期を呼ぶ経路が無くなる。
- **P2-4 (正しい)**: `OpenedCloseViewer` では閉じる handoff が ROOT の Focus を持つ。§3.4 は native の前面化だけにし、Focus を足さない。
- P3-1: §3.1 の訂正前の説明 (logic の pass、100 ms 以上必ず待つ) を直した。
- P3-2: §10 の範囲に呼び元・vendor の各ファイル・テストを足した。
- §3.3 の持ち主の表・`schedule_redraw_requests` を変えない理由・空回りの見方・PATCHES.md の置き場所、§6 のテストの表を取り込んだ。
- 行番号の訂正: `9ee3edbbb` から `3cf933341` の間に `src/app.rs`・`src/ui_fullscreen.rs`・`src/ui_adjustment_panel.rs` などは変わっている
  (設計が引く主なファイルは変わっていない)。§11.2 以降の行番号は HEAD `d6133e639` のもの。

### 11.3 設計レビュー 3 回目 (2026-12-20、GPT-6.3 Astra / high、同じ session、HEAD `c601e8ac7`)

判定 **ACCEPT**。残る指摘なし。(a)〜(d) とも構造的修正の合意を維持。§3.4 でトレイを扱わない判断 (§11.2 P2-3) について、トレイの
間に閲覧の窓から対象のダイアログを開ける実際の入力の経路は無い (保持した viewport を隠す、ゲームパッドは前面の判定があり設定の操作は
Grid だけ。tray_integration.rs:310-314・415-417、gamepad_input.rs:5082-5085・9334-9336)。native の前面化は `OpenedCloseViewer` の閉じる
handoff と競合しない (モーダル中は ROOT のキー処理が止まり、main focus での再度の閉じる・全画面へのフォーカスの戻しも抑えられる。
ui_fullscreen.rs:37195-37198、app.rs:4803-4830、close_return.rs:217-237・330-350)。実機の確認は §7.1 に残る。

### 11.4 実装レビュー 1 回目 (2026-12-20、GPT-6.3 Astra / high、session `01a292e8-13d2-7953-9323-95c8ebf9ebc4`、HEAD `c8a81e0ed`) と agy

Astra の判定 **REJECT** (構造的修正であることには AGREE)。指摘と設計担当の確認:

- **P1 (正しい)**: 一覧・別の場所へ移る操作でメインが最小化のまま残る (§3.5)。続けて合流点を尋ねた答え: 閉じる値・cause を持つ
  共通の所は無い (`close_fullscreen()` は cause を持たず、active_viewer_close の batch の閉じる値は dispatch の前に `User` で取られ、
  一覧への移動・失敗・ほかの終了を区別できない)。案 A (明示の判断の所で前に出す) を推奨、案 B (閉じる確定で推し量る) には不同意
  (cause で除くと全部の cause が除かれ、閉じる値の無さで決めると自動の終了でも前面化する)。§3.5 に取り込んだ。
- **P2 (正しい)**: 外部ツールの設定のテストが、native・egui の本物の閉じる判定 (`dispatch_native_context_menu_result`・
  `show_fs_context_menu`) を通らず、`open_preferences_request` 自身が断る場合 (`hold_preferences_transfer_for_test`) も無い。
- **P2 (正しい)**: scheduler のテストが `!visible` を直接渡し、本番の 2 か所 (`schedule_repaint`・`RepaintNext` の格上げ) の配線を
  守らない。偽の `WinitApp` で `WinitAppWrapper::schedule_repaint` と、格上げの経路を event loop から切り出した関数を駆動する。
- P3: 可視性の探索が、親・class を見る前に子の native の状態を読む (関係の無い窓・deferred の窓も問い合わせる)。構造の情報と native の
  読みを分ける。
- P3: 最小化中に normal の rect が読めないとき、黙って固定の rect に落ちる。ログを 1 行足す (まれな失敗の割り切り)。
- 文書: バックログの 100 ms の書き方と設計レビューの状態が古い。

agy (gemini-4-neon-high、第 3 の意見、同じ差分): **ACCEPT WITH CHANGES**。P2 は Astra の P2 (外部ツールの設定のテスト) と同じ点
(断る場合が `dialog_entry_allowed` で手前で返り、`open_preferences_request` の新しい判定に届かない)。P3 はバックログの古い記述。
P1 は挙げていない。構造的修正であることに AGREE。

### 11.5 実装レビュー 2 回目・3 回目 (2026-12-20、GPT-6.3 Astra / high、session `01a292e8-13d2-7953-9323-95c8ebf9ebc4`)

- 2 回目 (HEAD `924fe0ef2`、§3.5 と 1 回目の指摘の対応): **ACCEPT WITH CHANGES**。P1 は §3.5 の分類で解決、製品コードの指摘なし。
  残りはテストと文書: P2 外部ツールの設定のテストの書き直しで ROOT Focus を出さない検査が消えた、P3 ゲームパッドのお気に入りの
  picker の前面化の検査が無い、P3 表示の遷移中の受付 (`TerminalClose`) の直接の検査が無い、P3 マニュアルの Backspace の説明が
  普通の画像の場合 (閉じるだけ) と区別していない。構造的修正であることに AGREE。
- 3 回目 (HEAD `9dfd3cbac`、テストとマニュアルだけの対応): **ACCEPT**。指摘なし。足したテストは製品の変更を戻すと落ちること、
  Focus の検査が両方の経路の全フレームにかかることを確認。構造的修正であることに AGREE。

## 12. 判断 (2026-12-18、統括へ相談 → 利用者が案 1・v6.5 に決定)

P1-1・P2-1 は、§1.1119 を入れると「最小化から外部で開いた閲覧の窓」が毎回、今より遅い・ダイアログが見えない状態になる
(通常の使い方が不便になる変更、CLAUDE.md)。案:

1. **vendor の間引きの判定を直す + ダイアログの受付でメインを戻す** (範囲を広げる):
   - `run.rs` の immediate child の格上げで、間引きの判定を描いた子の窓の可視性にする。間引きは「RedrawRequested が届かない窓の
     空回り」を防ぐためのもので、見えている子の描画から来た親の pass は子の描画の頻度で抑えられる。今の「F12 + 手で最小化」も直る。
     vendor (共有の土台) なので lib 全件・vendor のテスト・Astra のレビューが要る。
   - `request_main_window_dialog_from_viewer` で開いたとき、メインが最小化・トレイなら Activate で前に出す
     (`foreground_main_context_dialog` の ROOT の腕と同じ扱い)。今の「F12 + 手で最小化」も直る。§1.1111 と重なる。
2. **§1.1119 をトレイと同じく R4 (deferred viewport) まで見送る**。今のまま (最小化からも後ろに表示)。
3. 間引きとダイアログの問題を受け入れて入れる (勧めない)。

設計担当の推奨は 1。

**決定 (利用者、2026-12-18、統括経由)**: 「1.1119は案１でお願いします。」「対応は急がないのでv6.5にまわしましょう」。
案 1 (§3.2・§3.3・§3.4 を含む) を v6.5 で入れる。v6.4 には入れない。実装と lib 全件は v6.4 の公開 (日曜夜の目安) の後に始め、
それまで vendor に手を入れず、PC の負荷を公開作業に譲る (統括の指示)。

再開の手順: master の最新へ追従 → 設計レビュー 2 回目 (§3.3・§3.4 の構造的修正の合意を含む) → Codex Sol で実装 →
Astra の実装レビュー + agy → 関連テストと lib 全件 → build-dev → サブ PC の再確認 (§7.1) → マニュアル (§8) → 統括へ報告。

## 13. §1.1111 との重なり

[§1.1111](next-release-backlog.md) は「ほかのダイアログが開いている間はメニューの項目をグレーアウトし、ホバーで案内する」形で、
ダイアログの同時表示と受け付けの helper をそろえる。§1.1119 との関係:

- **重なる**: 閲覧の窓からメイン専用のダイアログを開く入口 (`request_main_window_dialog_from_viewer`、補正パネルの「モデルを管理…」
  などから環境設定を開く入口を含む)。§1.1111 は「受け付けるか」(グレーアウト・案内・共通の受け付けの helper) を、§1.1119 の §3.4 は
  「受け付けた後にダイアログを見える所へ出すか」(メインが最小化なら前に出す) を決める。順は受け付け → 前に出す。
  §1.1111 が受け付けの helper を共通にするとき、§3.4 の前に出す処理は受け付けた結果 (`Opened`・`OpenedCloseViewer`) の後に
  1 か所で呼ぶ形を保つ。グレーアウトで受け付けなかった場合 (`Refused`) は前に出さない。
- **§1.1119 では扱わない (§1.1111・detached リワークに残す)**: ダイアログ同士の排他・グレーアウト・ホバーの案内、
  親を閉じて子を開くかの決まり、AI / MCP / Remote からの要求、ダイアログの中から別のダイアログを開く入口。
  [fullscreen-main-dialog-1129-1130-plan.md](fullscreen-main-dialog-1129-1130-plan.md) §5 の後続候補のうち、メインが埋め込み全画面・
  本の構成の後の再表示待ちで見えない場合、全画面の右クリックの「名前の変更」、更新確認の結果が全画面の裏に出る件も扱わない。
  §3.4 が扱うのは「メインが最小化で見えない」場合だけ (§11.2 でトレイを外した)。
- 先に入った方に合わせる: §1.1111 が先に master に入ったら、§3.4 はその受け付けの helper の結果に乗せる。§1.1119 が先なら、
  §1.1111 の設計に「受け付けた後の前に出す処理は §1.1119 §3.4 が持つ」と書いてもらう。

## 14. 実装引き継ぎ (2026-12-20)

§3のnative policy・既定位置の入力・pass単位のnative可視性と予約／Full終端sleep・
受付成功後のメイン専用ダイアログの前面化を実装。背景rectは§3.2の判断どおり不変。
今回の指示によりcargo・fmt・ビルド・実機・他agent依頼・コミットは未実施。
実装の独立レビュー結果は未取得。[入口とテストの一覧](keep-minimized-browser-view-1119-implementation.md)。

### 実装レビュー1回目の指摘への対応

§3.5の各入口と§11.4のP2・P3を実装した。
[入口・テスト・実装判断](keep-minimized-browser-view-1119-implementation.md)を参照。
(この節の時点では cargo・テストは未実施、再レビューは未取得。)

### 検証 (2026-12-20、設計担当が実行)

`9dfd3cbac` で、vendor eframe の lib テスト wgpu 70 件・glow 72 件、本体の関連 filter 562 件が成功。
実装レビューは §11.5 のとおり 3 回目で ACCEPT。サブ PC での確認は §7.1 に記録した (2026-12-21、`4ccfff0bb` の build-dev。
期待どおり。動画の一時停止だけは、動画が終わっていて確かめられなかった)。

本体 lib 全件 (`f56f7ca51`、2026-12-21) は 27,667 件中 27,665 件成功、失敗 2 件:
- `app_test_constructors_require_explicit_ai_runtime_fixture`: master から入った `light_v6_b1_tests.rs` (§1.1156) の `App::default()`。
  master の `376a9b598` で直っていて、このブランチには未取り込み。§1.1119 とは無関係。
- `plugin_addition_call_inventory_has_no_unregistered_direct_paths`: §1.1119 のテストが足した `RootFocusProbe` の
  `ctx.add_plugin` 2 か所 (`context_menu.rs`) が一覧に未登録だった。一覧へ足し、この検査と
  `section1119_external_tools_native_and_egui_admission` の再実行で成功。
