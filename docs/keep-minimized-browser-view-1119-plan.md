# §1.1119 最小化していたメインを、外部から開いた閲覧の窓の間も最小化のまま保つ — 設計

- 対象: [next-release-backlog.md](next-release-backlog.md) §1.1119 (v6.4 の候補)。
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
- 最小化の窓には WM_PAINT が届かないので、eframe は ROOT の再描画の要求を「damage の記録 + logic の pass」で回す
  ([run.rs](../vendor/eframe/src/native/run.rs) の `schedule_redraw_requests`)。子の窓の入力・子への再描画の要求は、子の可視性で
  親の再描画に格上げされる (`promote_immediate_child`)。
- 注意 (性能): ROOT 宛ての再描画の要求 (worker の完了などの `ctx.request_repaint()`) は、ROOT が最小化中は 100 ms の間隔に
  間引かれる (`INVISIBLE_WINDOW_REPAINT_INTERVAL`)。これは今でも、利用者が F12 の窓を開いたままメインを最小化したときと同じ状態。
  画像の読み込み完了から表示までに最大 100 ms ほど遅れ得る。実機の手触りは利用者の確認で見る (§7)。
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
- 経路の列挙: 既定の位置を使うのはこの関数だけ ([detached_placement.rs:74](../src/app/detached_placement.rs) の
  `detached_viewer_window_placement` の 2 か所の呼び出し)。メインの `read_outer_rect` を読むほかの場所は
  ROOT のフルスクリーンの背景の rect (`fullscreen_backdrop_physical_rect`、[ui_fullscreen.rs:35906](../src/ui_fullscreen.rs)) で、
  ROOT のフルスクリーンはメインが表示中の状態から入るので、最小化中には届かない見込み。変えない (実装者が呼び出し元を確かめ、
  最小化中に届く経路があれば実装せずに報告する)。

## 4. 同じ形の入口と終わりの列挙

| 経路 | 今 | 変更後 |
|---|---|---|
| `--view` / ブラウザ連携の受付 → `prepare_browser_overlay_open` (DirectMedia・一覧から開く受付の 2 か所) | 最小化を解いて後ろに表示 | 最小化のまま |
| 閲覧の中から開くメイン専用ダイアログ (§1.1129、`external_view_dialog.rs`) の描画先が ROOT | `activate_main_window` で前に出す | 変えない (確認はメインに出るので前に出す、§1.463 §5.5) |
| 同じく描画先が ROOT 以外 | トレイのときだけ `restore_for_browser_overlay` | 変えない (最小化の腕に届かない) |
| 開けずに一覧で終わる (`foreground_browser_open_refusal`) | `activate_main_window` で前に出す | 変えない (結果を見せる) |
| 閉じる (`apply_detached_close_batch`、`MainReturn::Minimize`) | `SW_SHOWMINNOACTIVE` | 変えない (既に最小化なら変化なし) |
| 閉じた後の前面 | Windows が決める | Windows が決める (記録は §5) |
| トレイから (`TrayHidden`) | `SW_SHOWNA` で表示 | 変えない (範囲外、BA-5) |
| 表示中 (`Visible`) | 何もしない | 変えない |
| 未起動 (`NotRunning`) | 起動でメインも出る | 変えない |
| 付箋ボードからメインを開く (`sync_after_restore_with_policy` のみ) | トレイの同期 | 変えない (native の最小化の腕を使わない) |
| 位置の指定が無い閲覧の窓の既定の位置 (`default_detached_viewer_window_placement`) | メインの `GetWindowRect` + 48 | 最小化中は `rcNormalPosition` + 48、ほかは今のまま (§3.2) |
| 位置の指定がある閲覧の窓 (ブラウザ連携の `placement: Some`) | 指定の位置 | 変えない |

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
- 期待を改める既存のテスト: headless の `browser818_presentation_*`・`section1463_*` は HWND を持たず native の腕を通らないので、
  期待が変わるものは無い見込み (実装者が grep で確かめ、あれば指示書の範囲で列挙して改める)。弱める・消すのは不可 (§2-8)。
- 関連テストの範囲: `browser818_presentation`・`section1463_`・`section1129_`・`window_activation`・`section1119_`。

## 7. 実機確認 (実装後)

### 7.1 サブ PC の再確認

- 実装の build-dev で、§5 の C (メイン最小化中の `--view` の動画) をやり直す: 窓が画面内 (メインの元の位置 + 48) に出ること、
  HUD・`Space` の一時停止と再開・`Esc` で閉じた後もメインが最小化のままであること、`[ui-frame-gap]` の有無。
  B を 1 回 (最小化のまま開けること) と A を 1 回。

### 7.2 利用者の実機確認

- メインを最小化したまま、ブラウザ連携と `--view` で画像・動画を開き、メインが出てこないこと、閲覧の窓の表示・操作が今と同じ
  手触りであること、閉じた後もメインが最小化のままであること。
- トレイから・表示中から開いた場合が今と同じであること。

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
  テスト・マニュアル・設計書。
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

## 12. 判断待ち (2026-12-18、統括へ相談)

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

設計担当の推奨は 1。決まるまで実装に進まない。
