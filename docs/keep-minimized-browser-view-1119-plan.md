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

## 5. 着手前の実機の確認 (サブ PC)

- 依頼: `C:\home\mimageviewer-subpc\k1119\brief-subpc-k1119.md`。試験用の差分 `54af257f9` (最小化なら native の復帰をせずに return)
  の build-dev で、メインを最小化したまま `--browser-view` の画像と `--view` の動画を開き、描画・`→`・窓の大きさの変更・`Space`・`Esc`
  を見る。比べるためにメインが表示中の場合も 1 回。
- 結果: (未着。届いたらここに書く。描画か入力が止まると分かったら、実装せずに統括へ報告する)

## 6. テスト

- 足す: 腕の選択の純粋関数の表 (`Activate`・`PreserveForeground` × `TrayHidden`・`Minimized`・`Visible`)。`PreserveForeground` +
  `Minimized` が何もしないこと、`Activate` + `Minimized` が `SW_RESTORE` のままであること。filter は `section1119_`。
- 期待を改める既存のテスト: headless の `browser818_presentation_*`・`section1463_*` は HWND を持たず native の腕を通らないので、
  期待が変わるものは無い見込み (実装者が grep で確かめ、あれば指示書の範囲で列挙して改める)。弱める・消すのは不可 (§2-8)。
- 関連テストの範囲: `browser818_presentation`・`section1463_`・`section1129_`・`window_activation`・`section1119_`。

## 7. 利用者の実機確認 (実装後)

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
- §2-4: placement の保存先・同期経路を作らない。トレイの配置の復帰は変えない。
- §2-5: 時間窓を使わない。判定は操作の直前の OS の状態で、今と同じ時点・同じ出どころ。
- §2-6: 実機で新しい症状が出たら、ヒューリスティックを入れずに報告する。
- §2-7: 範囲は `window_activation.rs`・`browser_presentation.rs` (コメント)・テスト・マニュアル・設計書。
- §2-8: 既存のテストを消さず弱めない。

## 11. 独立レビューの記録

(未実施)
