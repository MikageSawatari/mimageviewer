# §1.1165 閲覧の窓の「表示済み」を窓ごとの状態にする (設計)

- 状態: **案 A は取り下げ候補 (統括経由で利用者に再判断を依頼中)**。ブランチ `claude/fs-shown-1165` (master `3cf933341` から)。
  下の §1〜§7 は案 A の初版で、記録として残す。レビューの結果は §8。
- 利用者決定 (2026-12-19): v6.5 で案 A。
- detached の凍結ルールの対象。[detached-rework-plan.md §2](detached-rework-plan.md) を読んだうえで書いている。
  記録は同文書 §11 に足す。

## 1. 観測された失敗

5ch の報告 >>212 (報告者の観測): 複数ウィンドウモードで静止画を出して何もしないと、CPU と GPU が少し高いまま。
フル機能ウィンドウでは起きない。

サブ PC の計測 (観測者: サブ PC の Claude、2026-12-19、master `cf91a20cd` の build-dev、隔離 data-dir、AI なし。
perf ログは ClaudeCode が集計し直して一致):

| 場面 | GPU | 120 秒のフレーム数 |
| --- | --- | --- |
| 一覧だけ | 0% | 0 |
| フル機能ウィンドウで静止画をフルスクリーン | 0% | 0 |
| 複数ウィンドウ: 画像の窓 1 枚を前面 | 3.21% | 982 (約 32/秒) |
| 複数ウィンドウ: 一覧を前面 | 3.00% | 982 |
| 複数ウィンドウ: 画像の窓 2 枚 | 2.80% | 983 |
| 複数ウィンドウ: 窓を全部閉じた後 | 0% | 0 |

B1〜B3 の `ui.tail_repaint` はすべて reason `fs_viewport_cleanup`、cause `src\app.rs:111580` (master `eb598f4d3` での行)。

## 2. 違反を作った経路

`fs_viewport_shown` / `fs_viewport_presentation` は App のフィールドで、`swap_viewer_context_bundle` で載せ替えない。
一方、これらを立てる producer (閲覧の描画 `render_fullscreen_viewport_with_outcome` の末尾、`keep_fullscreen_viewport_alive`
の読込中の殻) は、**載せている (mount した) context の閲覧**について立てる。読む consumer
(`keep_fullscreen_viewport_alive` の cleanup 分岐、`update_active_viewer_context` の `should_drop`、
末尾の repaint 判定 `fs_cleanup_pending`) も、同じ context の `fullscreen_idx` と組にして読む。

複数ウィンドウでは毎フレーム:

1. `update_active_viewer_context` が前面の窓の context を mount し、描画で `fs_viewport_shown = true` を書く。
2. unmount で main の bundle が戻る。main の `fullscreen_idx` は `None` に戻るが、`fs_viewport_shown` は true のまま残る。
3. 末尾の `fs_cleanup_pending = fs_viewport_shown && fullscreen_idx.is_none()` が true になり `ctx.request_repaint()`。
4. これを畳む main の `keep_fullscreen_viewport_alive` は、前面の context を更新したフレームでは呼ばれない
   (`if !active_detached_context_updated`)。呼ばれたとしても、`fullscreen_viewport_id()` は前面の窓の ViewportId を返すので、
   **生きている窓を隠してしまう**。

つまり「この context の閲覧の OS 窓が表示済みか」という context の事実を、App 全体の 1 つの値で代用していた (BA-7 の型)。
`fullscreen_idx` と所有者が違うので、main の `fullscreen_idx = None` と前面の窓の「表示済み」が組み合わさる。

## 3. 守る不変条件

- I1: `fs_viewport_shown` / `fs_viewport_presentation` は、**同じ context の `fullscreen_idx` と同じ所有**。
  その context の閲覧が自分の OS 窓 (フルスクリーン / 連動の窓 / 独立の窓) を表示済みかを表す。
- I2: ある context の値を、別の context が mount されている間に読み書きしない。
- I3: main の末尾の判定・cleanup は main の値だけを読む。前面の窓の値は、その窓の context を mount した区間
  (`update_active_viewer_context` の中) でだけ読み書きする。

## 4. 変更 (案 A)

### 4.1 bundle に載せる

`ViewerContextBundle` に 2 つのフィールドを足し、`fullscreen_idx` が通るすべての bundle 操作に同じように通す:

- `swap_viewer_context_bundle`: `swap_field!` (fullscreen_idx の直後)。
- split / fork (`split_current_context_preserving_main_grid_payload` の `move_to_parked!` など、fullscreen_idx を
  parked へ移す所): **fullscreen_idx と一緒に parked へ移す**。main 側は `false` / `None`。
  閲覧の OS 窓を描き続けるのは子なので、main が後から cleanup してその窓を隠すことがなくなる。
- 新しい bundle の既定 (`fullscreen_idx: None` と並ぶ所): `false` / `None`。
- そのほか `fullscreen_idx` を列挙している bundle の生成・分解 (registry の 4651・5437・5713 付近) すべて。
  **列挙は「fullscreen_idx を名指しする所」を grep で全部拾い、漏れを作らない**。
- `ContextRefSource` の読み取り (`fullscreen_idx()` と同型) は、必要になった所だけ足す。

`fs_viewport_presentation` は `#[cfg(windows)]`。bundle 側も同じ cfg にそろえる (mIV は Windows 専用なので非 Windows の
コンパイルは検査しないが、既存の cfg の書き方に合わせる)。

### 4.2 書き込み・読み取りの場所の分類 (実装の前に確定する)

本体の非テストの参照は app.rs 66・ui_fullscreen.rs 43 ほか約 10 ファイル。分類の軸は
**「その行が実行されるとき、mount されているのは値の所有者の context か」**。

(a) mount 済みの context について読み書きする (変更不要、値が bundle 経由で正しい所有者のものになる):

- `render_fullscreen_viewport_with_outcome` の `need_show` / 末尾の `= true` (ui_fullscreen 30112〜30153・33230)
- `keep_fullscreen_viewport_alive` (ui_fullscreen 29166〜29490)
- `update_active_viewer_context` の closure 内 (`close_viewport_id`・debug log・`should_drop`)
- `hide_current_fullscreen_viewport_for_recreate` ほか ui_fullscreen 35596〜35870 の hide / show 系
  (呼び出し元が render の中であることを確かめる)
- `app.` で `with_viewer_context` / `with_active_viewer_context` の closure の中から呼ぶ
  `reset_active_detached_viewport_runtime_for_new_window` / `adopt_active_detached_viewport_runtime_from_passive`

(b) **App の最上位 (main を mount した状態) から、前面の窓の値のつもりで読み書きしている可能性がある** (要分類):

- `handoff_active_detached_viewport_to_passive` (app.rs 72107。呼び出し元 72043・76991・77164・77314)
- `self.reset_active_detached_viewport_runtime_for_new_window` (77634・79374)、
  `self.adopt_active_detached_viewport_runtime_from_passive` (76105・79062)
- 窓を閉じる経路 (app.rs 4343〜4346 `owns_active_output`、viewport_retirement.rs 208)
- 全部閉じる (app.rs 72550 `mode_change_close_all_*`)
- `active_detached_session_owns_visible_fullscreen_viewport` (71892)、72364・72419・72576〜72668・77631・78180・
  78945・90876〜90903・91056・91088・91410〜91418
- tray_integration.rs 41〜48、native_video.rs 5345、update_phases.rs 2434

(b) の各行は次のどれかに決める。**新しい bool / Option / guard は足さない**。

1. main を mount した状態で main の値を読み書きしている (正しい。変更不要)。
2. 前面の窓の値を書くつもり → その窓の context を mount した区間 (既存の `with_viewer_context` /
   `with_active_viewer_context`) の中へ書き込みを移す。区間の外で書いていた値は、bundle に載った今は main の値を壊す。
3. 前面の窓の値を読むつもり → 既存の `with_viewer_context_ref` の読み取りに替えるか、mount 区間の中で読む。
4. 「どれかの閲覧が OS 窓を表示済みか」を問うている (tray・全部閉じる等) → 問いを列挙に替える
   (main の値 + 前面の窓の context の値)。新しい集約フラグは作らない。

### 4.3 末尾の repaint 判定

`fs_cleanup_pending = fs_viewport_shown && fullscreen_idx.is_none()` は**変えない**。両方が main の値になるので、
前面の窓が表示中でも main が閲覧を開いていなければ false になる。コメントの「連続発火しない」はこの所有で初めて正しくなる。
`if !active_detached_context_updated { keep_fullscreen_viewport_alive }` も変えない (main の値が false なら即 return)。

### 4.4 一緒に動く兄弟のフィールド (今回は App のまま)

`fs_viewport_recreate_after_hide`・`fs_viewport_generation`・`detached_viewer_recreate_on_next_render`・
`fs_viewport_virtual_desktop_synced_hwnd`・host HWND・borderless の状態は、`reset_*_for_new_window` /
`adopt_*_from_passive` が「前面の窓の出力の実行時状態」としてまとめて初期化・引き継ぎしている。今回は動かさない。
理由: 今回の失敗は `fs_viewport_shown` と `fullscreen_idx` の組の所有の食い違いで、これらの兄弟は main の末尾の判定に
入らない。ただし `fs_viewport_recreate_after_hide` と `fs_viewport_generation` は cleanup 分岐が消費するので、
「main が立てた recreate を前面の窓の cleanup が消費する」組み合わせが新たに生まれないかをレビューで確かめる。
生まれるなら、同じ bundle に載せる (所有をそろえる) 方向で直し、別の guard は足さない。

## 5. 退行の検討

- 通常の使い方は変わらない (描き直しが止まるだけ)。データの保存・設定は変えない。永続ストアに触れない。
- フル機能ウィンドウ / 単一ウィンドウのフルスクリーン: main だけが閲覧を持つので、値の所有者は今までと同じ。
- 連動の窓 (main の context を detached で表示): main の bundle が値を持つ。今までと同じ。
- F12 で切り離し (fork / split): 値が子へ移るので、main は切り離し直後に cleanup しない。
  **今まで main の cleanup が古い窓を隠していた経路があれば、それは子の描画の `presentation` 不一致の処理
  (`hide_current_fullscreen_viewport_for_recreate`) に移る**。どちらが古い窓を隠すかを実装の前に確定する (レビュー要点)。
- 時間窓・retry・追加の repaint・guard は使わない (§2 第 3 項・第 5 項)。App に新しいフィールドは足さない
  (逆に App から 2 つ減る)。

## 6. テスト

状態遷移テスト (src/app の既存の複数ウィンドウのテストの支援 `build_active_context_for_test` 等を使う):

- T1: 複数ウィンドウで静止画の窓を 1 枚開き、描画を数フレーム回した後、何も入力しないフレームで
  末尾の判定が repaint を要求しない (`ui.tail_repaint` の reason に `fs_viewport_cleanup` が無い、または
  判定の関数を直接呼んで false)。**旧コードで落ちること**を確かめる。
- T2: 同じ状態で main の `fs_viewport_shown` が false、前面の窓の context の値が true (registry の読み取りで確かめる)。
- T3: 前面の窓を閉じると、その窓の context の cleanup が 1 回だけ走り、main の値は false のまま。
- T4: F12 の切り離し (fork) の直後、main の値が false・子が true。古い窓が 1 回だけ隠される。
- T5: 窓 2 枚で前面を切り替える (handoff → adopt) と、受け身になった窓の値と前面の値がそれぞれの context に残る。
- 既存の detached テスト・`fs_viewport_shown` を直接書いているテスト (約 60 ファイルの参照) は弱めない。
  App のフィールドへの直接代入が bundle の所有に変わって意味が変わるものは、指示書に列挙して書き換える。

ReleaseChecks の idle ケースの追加は、案を統括へ出す (本設計の範囲外)。

## 7. 合意の確認点 (Astra への問い)

1. これは症状パッチではなく構造的修正か (所有の誤りを直す、BA-7)。
2. §4.2 (b) の各行の分類。特に `handoff_*`・`self.reset_*`・`self.adopt_*`・窓を閉じる経路が、どの context を
   mount した状態で走るか。
3. §5 の fork 直後に古い OS 窓を誰が隠すか。
4. §4.4 の兄弟のフィールドを App に残すことで、新しい食い違いが生まれないか。

## 8. 設計レビューの結果 (2026-12-20、GPT-6.3 Astra / high、read-only)

### 1 回目: 案 A は要修正、構造的修正への合意なし

- 2 つのフィールドは、2026-06 の Phase A2 で**意図的に bundle から外したもの**
  ([phase-a1 §2.1](archive/detached/detached-window-phase-a1-transient-audit.md)・[phase-a2 §1](archive/detached/detached-window-phase-a2-runtime-separation.md))。
  bundle に入れると pause / resume で古い「表示済み」を戻す。案 A はこれを逆戻りさせる。ClaudeCode も文書で確認した。
  phase-a1 §3.2 は「main の通常フルスクリーンの cleanup と detached active の cleanup を混同しない条件整理が必要」と
  残しており、§1.1165 はその整理が抜けていた所に当たる。
- 窓を閉じる経路の一部は、所有 context を mount できない (Retiring)。F12 は fork しない (§5 の前提が誤り)。

### 2 回目: 案 A' の方向に「症状パッチではなく構造的修正」と合意、ただし骨子のままでは要修正

案 A': 表示状態は Phase A2 のとおり App に 1 組の「いま描いている出力」のまま。`fs_viewport_shown` と
`fs_viewport_presentation` を 1 つの型付きの値 (どの出力か: 通常フルスクリーン / 窓 `window_id`) にまとめ、
cleanup と末尾判定は「その出力の所有者に未完了の cleanup があるか」で問う。

Astra が合意の条件にした 4 点:

1. 通常フルスクリーンの出力に、生成時の所有 context と ID の世代を持たせる (main 以外の context も通常フルスクリーンを作れる。
   `fullscreen_viewport_binding` は close で先に `take()` されるので所有者の正本にならない)。
2. 描画先の決定と既存出力の終了処理を分ける。同じ描画の中で F12 により退役した出力を、描画の末尾で書き戻さない
   (今のコードにもある順序の問題)。
3. Building 中の adopt (passive からの再開) は、builder の commit 成功に合わせて公開する。Retiring 中の解放は出力の
   `window_id` で直接照合する。
4. `fs_viewport_recreate_after_hide` の書き込み・参照・消費を同じ出力にそろえる。

規模の見積もり (Astra): 本体 7〜10 ファイル・判断の変更 20〜30 か所、テストは約 40 ファイルの直接参照 (旧フィールドへの
代入 約 190 行) の移行、回帰テスト 8〜12 件の追加。registry (bundle / swap / fork) の変更は不要。

「既存フィールドのまま、末尾判定だけを本当の前面の context の状態で問う小さい修正」は、idle の描き直しは止められるが、
F12 前の旧出力・切り替え失敗後の出力の所有を保証できないとして非推奨。

## 9. 確定する設計: 案 A' (利用者決定 2026-12-20「案 A' を §1.1124・§1.1080 と同じ並行開発の扱いで進める」)

§1〜§7 の案 A は採らない。小さい案 (§8 末尾) も採らない。ここから下が実装の正本。

### 9.1 何を直すか (一文)

App に 1 組ある「いま描いている出力の表示状態」(Phase A2) が、**どの出力の値か**を持っていないため、
main の末尾判定と cleanup が、前面の窓の出力の値を main の `fullscreen_idx` と組み合わせていた。
出力の名前と所有者を状態に持たせ、後始末の判定を出力の所有者で問う。

### 9.2 型 (App のフィールドを 2 → 1 に置き換える)

```rust
/// App の active renderer が表示を開始し、まだ hide・passive への引き渡し・retirement を
/// 完了していない専用 viewport 出力 (Phase A2 の active output runtime)。
/// OS の可視性とは別 (tray の一時非表示・loading shell・folder-nav の holdover でも Some)。
pub(crate) enum ShownViewportOutput {
    /// 通常フルスクリーン。ViewportId は `generation` から作る。
    /// main 以外の context も作れる (独立 context の F12 → 非 detached) ので、生成時の所有者を持つ。
    Standalone { owner: ViewerContextId, generation: u64, recreate_after_hide: bool },
    /// 窓。所有者は公開済みの束縛 `locate_window_context(window_id)` から引く (写しは持たない)。
    Detached { window_id: u64 },
}
pub(crate) fs_viewport_output: Option<ShownViewportOutput>,
```

- `fs_viewport_shown` / `fs_viewport_presentation` / `fs_viewport_recreate_after_hide` のフィールドは削除する
  (互換用に残さない)。`fs_viewport_generation` は App のカウンタとして残す (次に作る Standalone の世代の出どころ)。
- 読み取りの helper を 1 か所に置く: `presentation()` (種類から導く)、`viewport_id()` (出力から直接作る。
  `fullscreen_viewport_id()` に頼らない)、`owner_context(&self) -> Option<ViewerContextId>`
  (Standalone は `owner`、Detached は `locate_window_context`)。
- 新しい bool / Option / generation guard / 時間窓は足さない (rework §2 第 3 項・第 5 項)。

### 9.3 Astra の合意条件 4 点 (すべて実装の必須条件)

**条件 1 — 通常フルスクリーンの出力に生成時の所有者と世代を持たせる。**
Standalone を立てるのは、投影中の context が非 detached の専用 viewport を描いた時。`owner` はそのときの
`projected_viewer_context_id()`、`generation` は使った `fs_viewport_generation`。
`fullscreen_viewport_binding` は登録の解放権限のまま (close で先に `take()` されるので所有者の正本にしない)。
`viewport_retirement.rs` 188〜210 の standalone close callback は、出力が Standalone で、その所有者が閉じる対象の
ときだけ `None` に戻す (今は投影先を無条件に閉じて消している)。

**条件 2 — 描画先の決定と、既存出力の終了処理を分ける。**
- render (`render_fullscreen_viewport_with_outcome`) は開始時に「今回描く出力」を確定する
  (今の `fs_id` と `desired_viewport_presentation` を決める所)。
- 末尾の公開 (今の `self.fs_viewport_shown = true` / `presentation = Some(desired)`、ui_fullscreen 33227〜33234) は、
  **同じ描画の中で terminal close・handoff・F12 の切り替えによる退役が起きていたら書き戻さない**。判定は時間や新しい印ではなく、
  末尾の時点の事実で行う: 「投影中の context が、開始時と同じ出力を今も描く状態か」(同じ導出をもう一度行って一致するか、
  Detached なら session / 束縛がその `window_id` で生きているか)。
- hide / recreate (`hide_current_fullscreen_viewport_for_recreate` ui_fullscreen 35681〜35725、embedded 後の hide、
  native backdrop の hide 35602〜35669) は、**状態に入っている既存の出力**の ID・builder・`Visible(false)`・HWND 解放を
  同じ対象にそろえる。新しい session が始まった後に `fullscreen_viewport_id()` を再評価して新しい窓へ送る、を無くす。
- 切り替え失敗後の旧 host の cleanup の保証 (src/app/tests.rs 91146〜91172) は維持する。

**条件 3 — 公開と解放の境界に合わせる。**
- passive からの再開 (`adopt_active_detached_viewport_runtime_from_passive`) は Building 中に呼ばれる
  (app.rs 75064〜75067、collection の 74634〜74674、74110、76068 も同じ形か確かめる)。Building 中は transient の reset だけを行い、
  `fs_viewport_output = Some(Detached { window_id })` の公開は **builder の commit 成功の後** (`begin_active_detached_session` と同じ所)
  に行う。`window_id` は予約した値を明示で渡す。Abort した場合は何も公開されていないので、rollback の仕組みは要らない。
- 窓を閉じる経路 (`app.rs` 4326〜4355 の `owns_active_output`、Retiring の `retire_terminal_detached_viewport_identity_inner`) は、
  推測の OR をやめ、`fs_viewport_output == Some(Detached { window_id: 閉じる窓 })` で照合して `None` に戻す。
  Retiring 中は mount できないので、この照合は App の値だけで完結させる。

**条件 4 — 末尾判定と recreate を実際の所有出力にそろえる。**
- 末尾判定 (app.rs 111592): 「出力が Some で、その**所有者**に未完了の cleanup がある」。所有者が投影中なら App の値、
  AtRest なら `with_viewer_context_ref` で `fullscreen_idx` を読む。cleanup の未完了は `keep_fullscreen_viewport_alive` が
  holdover を続ける条件 (deferred reopen・detached transition・loading・PDF/ZIP 列挙・password 待ち) と**同じ述語**で決める
  (2 か所に書かない。helper 1 つ)。
- `keep_fullscreen_viewport_alive` の cleanup 分岐と `update_active_viewer_context` の `should_drop` / `close_viewport_id` は、
  出力の所有者が投影中の context のときだけ自分のものとして扱う。main を投影している root では、前面の窓の出力は
  main のものではないので cleanup しない (生きている窓を隠す危険も消える)。
- `recreate_after_hide` は Standalone の中に入れ、content teardown (app.rs 91406〜91418・91526) は、その閲覧が所有する
  Standalone のときだけ立てる。folder-nav の保存と復元 (90875〜90915)・holdover の builder 選択 (35861〜35886)・
  reset / adopt も同じ出力から読む。音声モードと動画の folder-nav の差 (native_video.rs 25077〜25097)・明示 recreate の
  generation 更新 (ui_fullscreen 35725) は維持する。

### 9.4 そのほかの読み手 (Astra 2 回目 P2-3)

`fs_viewport_output` から直接 ID と種類を取る。`fullscreen_viewport_id()` の推測に頼らない:
tray (tray_integration.rs 41〜87。passive の一覧・重複排除・動画 transition 中の除外は維持)、
`active_detached_session_owns_visible_fullscreen_viewport` (app.rs 71887〜71893: session の window_id と出力の window_id の一致)、
embedded 描画後に隠すか (ui_fullscreen 30111〜30113・32992: 兄弟の出力を隠さない)、gamepad 前に確保する close 対象
(app.rs 76156〜76161・76316〜76328)、focus 復帰先 (78945〜78948)、main chrome 復元の保留 (native_video.rs 5341〜5349)、
test_script_support.rs 182〜187・460〜474、ログ (72391・72576・72646・111688・111887・update_phases 2434)。
全部閉じる・remote (72359〜72375・91048〜91066) は、既存の binding・retirement・manager・transition の判定を残す。

Astra 1 回目の分類表 (§8 の記録の元になったレビューの §2) の 1 / 1* / 3 / 4 の判断を、各行の実装の根拠に使う。
handoff の 4 つの呼び出し元 (72043・76991・77164・77314) は「出力の解放」(`None`) であって窓の消滅ではない。今のまま。

### 9.5 変えないもの

- bundle / swap / fork / split (registry) のデータ構造。
- `if !active_detached_context_updated { keep_fullscreen_viewport_alive }` (main の出力でなければ即 return するので不要になるが、
  外すのは範囲外)。
- 窓の生成・破棄・placement・HWND の捕捉・入力の配送。
- 通常の使い方 (描き直しが止まるだけ)。永続データ・設定。

### 9.6 テスト (状態遷移テスト。旧フィールドへの代入は機械的に置き換えず、各 fixture が何をモデル化しているかを見て直す)

| | 検証 |
| --- | --- |
| T1 | 複数ウィンドウで静止画の窓 1 枚。本物の root update を通し (`multiwindow_scenario_tests.rs` 802〜822 の形)、main 投影・main の `fullscreen_idx == None`・子の `Some`・子の出力が表示開始済み、を assert した上で、末尾判定が `fs_viewport_cleanup` を要求しない。数フレーム続けても要求しない。**旧コードで落ちる**こと (旧式 111592 は必ず true) |
| T2 | 同じ状態で出力は 1 つ・`Detached(w)`・所有者は子。main の cleanup 対象外 |
| T3 | close / retirement で対象の出力だけが 1 回解放され、兄弟の出力・main を変えない。finalize 済みの窓は通常の hidden cleanup を走らせない (tests.rs 91492〜91517 を維持) |
| T4 | 同じ context の F12 の双方向 (通常フルスクリーン ⇄ 窓)。旧 ID への hide、新 ID の生存、退役した旧出力が描画の末尾で書き戻されない |
| T5 | 窓 A → B → A の handoff / adopt。passive に `Visible(false)` が送られない |
| T6 | 子 context から Standalone を作り、main へ戻った後も所有者が子 |
| T7 | Building 中の再開が Abort し、passive に戻った窓が active output に残らない |
| T8 | Retiring・LiveMediaPark・promote の各境界で、所有者と出力が整合する |
| T9 | 動画の切り替え失敗の後に旧 detached ID を cleanup できる |
| T10 | main の embedded 描画と前面の窓の共存 (main を閉じても窓を隠さない)、tray の格納と復帰 (ID ごとの可視化要求)、folder-nav の generation 維持 |
| T11 | 通常フルスクリーンを閉じた後だけ cleanup の repaint が 1 回起き、その後止まる |

T1 は判定を製品側の helper に抽出する場合も、先に旧式のまま抽出して RED を確かめる (テストに同じ式を複製しない)。

### 9.7 まれな失敗

書き込み失敗・強制終了などのまれな失敗は、既定の割り切り方針による (仕組みで塞がない)。

### 9.8 設計レビュー 3 回目 (Astra、2026-12-20) の反映 — 9.3〜9.6 より優先する

3 回目の判定: 構造的修正であることに合意、型 (§9.2) にも合意、要修正 5 点。以下で 9.3〜9.6 を上書きする。

**R1 (9.3 条件 2 の置き換え) — 出力の所有の「成立」と「解放」を正本にする。末尾で描画希望先を再導出して決めない。**

- 成立: 描画開始時に確定した出力 O を実際に表示した producer (通常の render、loading shell ui_fullscreen 29166〜29230、
  native video backdrop 35729〜35830) が、**まだ O を所有していないときだけ** `Some(O)` を書く。すでに同じ O を所有していれば
  何も書かない (毎フレーム公開し直さない。`recreate_after_hide` を消さないため)。
- 成立の条件は既存の事実で決める: Detached は、その窓の runtime が terminal (Closing) でなく
  (`reusable_session_lease()` と同じ区別、detached_window_manager.rs 925〜933 / app.rs 3574〜3587)、かつ active renderer から
  passive へ引き渡されていない。Standalone は、所有 context が今も投影中で非 detached の閲覧を描いている。
  egui の registration があることは条件にしない (immediate 描画中の retirement は外側の出力まで遅延されるため、
  vendor/egui/src/context.rs 3726〜3730・6559〜6587)。
- 解放: hide・handoff・retirement が `None` に戻す。描画の完了処理はこれを上書きしない (上の「まだ所有していないとき」かつ
  「terminal でない」で自然に満たす)。
- 出力の同一性の比較 (`same_output`) は 種類 + `owner` + `generation` / `window_id` だけで行い、`recreate_after_hide` は含めない。
- F12 の方向ごと: Standalone → Detached は、render 開始時の不一致の hide が、状態に入っている旧 Standalone の ID へ送って `None`
  にし、その描画で D を成立させる。Detached → Standalone は、描画中の F12 で旧窓が退役して `None` になり、旧 D は terminal なので
  成立しない。次の描画で S を成立させる。初回描画中の切り替え (旧値がまだ無い) も同じ規則で扱う。

**R2 (9.3 条件 3 への追加) — context の退役の完了時に、その context が所有していた未解放の出力を残さない。session の有無に依存しない。**

- registry の退役 (viewer_context_registry.rs 7261〜7289) の境界で: 出力が `Detached { window_id == 退役する窓 }` なら解放
  (OS 窓は viewport retirement の移譲で閉じる)。出力が `Standalone { owner == 退役する context }` なら、keep-alive の cleanup と
  同じ hide を**出力自身の ID (generation から作る) へ**送ってから解放する (所有者を mount しなくてよい)。
- session 確定前の Detached (動画の切り替え: native_video.rs 2855〜2881 で window_id を確保、5659〜5664 で session 開始) を
  持つ context の退役と、F12 で非 detached に移った子が Standalone を持ったまま退役する経路 (app.rs 72242〜72285) を必ず含める。
- always-new の静止画の再束縛 (app.rs 77573〜77637、`finish_active_detached_session_handoff` を直接呼んで旧窓を unbind) は、
  旧窓の束縛が無くなる前の handoff の境界で旧出力を解放する。

**R3 (9.3 条件 4 の補足) — AtRest の所有者の継続条件は、その context の情報で評価する。**

holdover の継続条件 (app.rs 71836〜71885、ui_fullscreen 15612〜15633、archive 変換 26166〜26183、book permission、sidecar restore) は
投影中の App を前提にしているので、main を投影した root から AtRest の子について呼ばない。代わりに:

- 前面の窓の出力の cleanup の要否は、`update_active_viewer_context` の mount 区間の**最後**で、共通の述語をその context について
  評価し、`ActiveContextUpdate` の戻り値 (そのフレームだけの値。App のフィールドにしない) に「出力 O について cleanup が未完了」として返す。
- root の末尾判定は、(a) main が所有する出力について main の共通述語、(b) その戻り値、の 2 つだけを見る。(b) は、末尾の時点の
  `fs_viewport_output` が戻り値の O と同じ出力 (`same_output`) のときだけ使う (途中で出力が替わったら古い結果を使わない)。
- 所有者が投影中でも前面の窓でもない出力が残る状態は、R2 の不変条件の違反なので、`debug_assert!` とログで知らせる
  (黙って見逃さない、黙って消さない)。

**R4 (9.3 条件 1 の補足) — standalone の OS close callback 全体を実際の所有者へ向ける。**

viewport_retirement.rs 188〜210 は、modal による可否判定・`transfer_terminal_close_return`・`close_fullscreen_to_completion`・
解放を**投影先**に対して行っている。callback の viewport ID が出力の ID (generation から作る) と一致し、出力が
`Standalone { owner }` のときだけ、`owner` の context を対象にこれらを行う (detached の close が
`with_window_viewer_context_state` で所有者を確かめる 110〜144 と同じ形)。owner が同じでも ID が違う (旧 generation の callback) なら
新しい出力を消さない。

**R5 (9.4 の補足) — active の保護は Closing の既存仕様を保つ。**

`active_detached_session_owns_visible_fullscreen_viewport` (app.rs 71887〜71893) は「session の window_id と表示済み Detached 出力の
window_id が一致」**かつ**「`detached_active_window_alive_wanted()`」。Closing に入ったら保護を外す仕様 (tests.rs 88815〜88845) を保つ。

**テストの変更 (9.6 を上書き)**

- T3 に、session 確定前の Detached を持つ context の退役と、子の Standalone の直接退役を足す。
- T4 は、初回描画中の切り替えと、すでに表示済みからの切り替えの両方。退役済みの旧窓に追加の hide を要求しない。
- T5 に、always-new の直接の再束縛を足す。
- T6 に、子の Standalone の OS close callback で main が閉じないことを足す。
- T8 は session なしの組み合わせも含める。T9 は切り替え確定前の host 作成から失敗後の cleanup まで通す。
- T10 は embedded・tray・folder-nav を別のテストに分ける。
- T11 の期待値は close の時点で分ける: keep-alive の後の close は cleanup の reason が 1 回、keep-alive の前に閉じて同じフレームで
  cleanup が済む場合は 0 回、退役が済んでいる場合は 0 回。全部に 1 回を要求しない。
- T12 (追加): AtRest の子だけが PDF/ZIP 列挙または password 待ちを持ち、子も main も `fullscreen_idx == None`。継続中は cleanup の
  reason が立たず、cancel 後に正しい出力が解放され、main の pending だけを変えても子の判定が変わらない。
- 既存の tests.rs 88634〜88669・91492〜91517 は Detached と `recreate_after_hide = true` の組み合わせを作っていて、新しい型では
  表せない。消さずに「generation が変わらない」「兄弟の作り直し要求が汚れない」を確かめる形へ直す。
- T1 は `ScenarioFrame` が repaint の reason を返さない (multiwindow_scenario_tests.rs 859〜866) ので、製品側の末尾判定を helper に
  抽出し、**旧式のまま抽出した段階で RED** を確かめてから新式にする。

### 9.9 設計レビュー 4 回目 (Astra、2026-12-20) の反映 — 9.8 より優先する

4 回目の判定: 構造的修正であることに合意、型・R4・R5・R3 の戻り値方式は維持でよい、要修正 4 点 + 補足 1 点。

**S1 (R1 の成立の時点を確定)** — 出力 O の所有は、その描画が **O の表示管理を始める境界** (O に対する最初の
`show_viewport_immediate` / 可視化の要求を出す直前) で成立させる。描画の末尾ではない。成立は `same_output` で冪等
(immediate viewport の複数の layout pass でも同じ)。成立した後は、解放 (hide・handoff・retirement) だけが所有を終わらせる。
したがって、初回の Standalone の描画中に F12 で Detached に替わっても S は所有されたまま残り、次の描画の不一致の hide が
S の ID へ送られて解放される。「旧出力を可視化したのに管理対象から漏れる」状態を作らない。loading shell と native video
backdrop も同じ規則。

**S2 (R2 の Standalone の退役)** — context の退役のときは、通常の keep-alive の hide (hidden の `show_viewport_immediate` と
`Visible(false)`) を流用しない (移譲済みの binding を再取得し、存在しない viewport を作り得るため。vendor/egui/src/context.rs
5303〜5312・5187〜5195)。代わりに既存の正確な registration の retirement を使う:
出力と一致する `fullscreen_viewport_binding` が残っていればその registration を retirement に移譲する。移譲済みなら何も描かない・
登録しない。出力の解放と、必要なら generation の更新を 1 回だけ行う。通常の閲覧終了後の keep-alive の hide は今のまま。

**S3 (R3 の結果の有効性)** — root の末尾判定の (b) は、`same_output` に加えて、**末尾の時点の当該窓の runtime の terminal 状態**
(Closing) を正本として扱う。mount 区間の後に unmount 側で成立した終了処理 (例: `consume_root_grid_list_terminal` による
loading shell の取消 → Closing、archive_root_list_fallback.rs 147〜160) を反映するため。Closing は既存の runtime の事実で、
新しい guard や世代は足さない。

**S4 (always-new の再束縛)** — 旧出力の所有の確認と解放は handoff の時点で行う。新しい窓の runtime の初期化
(`reset_active_detached_viewport_runtime_for_new_window`: borderless transition・focus 要求・pointer・foreground の履歴など) は、
**再束縛の成立**を条件に実行する。解放後の `fs_viewport_output` を初期化の条件に使わない (app.rs 77589〜77637)。

**S5 (R1 の範囲)** — R1 は所有の成立の判定を置き換えるだけ。元の条件 2 の「hide の ID・builder・`Visible` 命令・HWND 解放の
対象を一致させる」「動画の切り替え失敗後の旧 detached host を cleanup する」は引き続き必須。

**テストの追加**: T3 に「子の Standalone の直接退役で旧 registration が 1 回だけ退役し、binding が再取得されない」と
「Context GC の済み・未済の両方で remote の acquire が完了する」(viewport_retirement_tests.rs 424〜510 を利用)。
T4 に「初回の S→D の F12 で、旧 S を可視化した場合はその出力が確実に解放される」。T5 に「always-new の再束縛で旧窓の focus・
borderless・pointer を新窓へ持ち越さない」。T12 に「mount 終了後の `ListInMain` の消費で、同じ `Detached(w)` が Preparing →
Closing になる」(archive_root_list_fallback_tests.rs 593〜620 のシナリオ。`frame()` は active update までなので、root 末尾の
製品側判定も通す)。

### 9.10 実装メモ (2026-12-20)

状態: **実装済み・コンパイル/テスト未実行・Astra の実装レビュー前**。利用者指示により cargo は引数なしの `cargo fmt` 以外を実行しない。共有 runner でのビルド・テスト・T1 RED 確認は設計担当が行う。実機起動・検証バイナリ作成・コミットは行わない。

- `src/app/shown_viewport_output.rs` が型と `presentation` / `viewport_id` / `owner_context` / `same_output` の唯一の定義。`recreate_after_hide` は identity 比較から外す。`proposed_shown_viewport_output` は描画の detached 述語に従い、Standalone は投影 context と現在 generation を捕捉する。
- `claim_shown_viewport_output` が成立の境界。通常 render は `render_fs_body` closure を作る直前 (この後の最初の immediate show の前)、loading shell と native backdrop は最初の `show_viewport_immediate` の直前に呼ぶ。描画末尾には公開処理を置かない。既存の同一出力の claim は no-op。
- `hide_owned_viewport_output` は保存した出力の ID / 種類だけから hidden builder と Visible 命令を作り、Detached はその window_id の HWND だけを解放する。次の描画先の `fullscreen_viewport_id()` で hide の対象を選ばない。Standalone の context retirement は `release_retiring_context_output` から一致する binding の retirement を移譲し、hidden show を行わない。
- `adopt_active_detached_viewport_runtime_from_passive` は transient の初期化だけ。復帰経路の commit 後、`begin_active_detached_session` と並ぶ位置で予約 ID の出力を claim する。always-new は `finish_active_detached_session_handoff` で旧 ID を解放し、再束縛成功を条件に新 runtime を reset する。
- `shown_viewport_holdover_wanted` を keep-alive と cleanup の共通条件とした。`shown_viewport_cleanup_pending` は投影 owner 専用。`ActiveContextUpdate.cleanup_output: Option<(ShownViewportOutput, bool)>` は mount 最後の出力と判定を返し、root の `fs_viewport_cleanup_pending` は同一出力だけを採用する。false の結果にも出力を付けることで、unmount 後の同じ窓の Closing を反映できる。App の保存フィールドは追加しない。
- standalone OS close は出力 ID を照合後、その owner を mount して modal 判定と close を行う。close return も同じ owner へ移譲する。旧 generation の callback は新出力を変更しない。
- 簡素化: 既存の registration retirement・runtime Closing・commit 境界を正本にして、rollback や新しい pending 状態は作らない。窓の操作を新しく modal にする案は、既存の切替操作を削るため採らない。Phase A2 の content/runtime 分離を保つ。

#### コンパイル指摘と設計レビュー 5 回目の注意点への対応 (2026-12-20)

- 設計担当の共有 runner が `919c19d86` で報告した未定義 ID は fixture の出力代入を ID 確保・束縛後へ移動して修正。可視性は既存の `projected_viewer_context_id_for_test` と `clear_detached_window_hwnd_for_window_id` を使用し、公開範囲は広げない。
- 利用者から引き継がれた Astra 設計レビュー 5 回目 ACCEPT の P3-1 をコードで確認: 通常 render・backdrop は `need_show` を claim 前に捕捉し、claim は immediate callback の外側。loading shell も未所有の分岐に入った事実を用い、show 直前・callback 外で claim する。P3-2 は `Option<(出力 O, cleanup 判定)>` で false の場合も O を返す現実装が満たしている。
- claim の所有衝突はログ + `debug_assert!` に変更。release では新 claim を拒否し、旧出力とその recreate 要求を保持する。未解放出力を上書きすると、その出力への hide / retirement の管理権限が失われるため。これは解放漏れ自体の回復機構ではなく、不変条件違反時の取り扱いである。
- claim 衝突と root の owner 不整合のログは、それぞれプロセスで最初の 1 件だけ記録する (`std::sync::Once`)。毎フレーム判定からの連続出力を止める。診断の記録済み状態は所有判定へ使わず、App のフィールドや時間窓は追加しない。繰り返しの claim / 末尾判定でも旧出力を保持しログが増え続けない検査を追加した。コンパイル・テスト再確認は共有 runner 待ち。

**T1 の RED を確認する順序**:

1. 共有 runner の使い捨ての checkout を基点 `29759d83d` に用意する (この作業ツリーを巻き戻さない)。
2. [旧式抽出だけの patch](verification/section1165-t1-legacy-red.patch) を適用する。この patch は製品の旧式を `section1165_legacy_cleanup_pending` に移すだけで、判定を変更せず、本物の root を通る T1 を追加する。基点 index への `git apply --check --cached` は確認済み。
3. `section1165_t1_t2_root_idle_detached_output_is_not_main_cleanup` を実行し、前提 assert が成立した後の cleanup 不要 assert で RED になることを確認する。前提やコンパイルで落ちた場合は RED 証明に数えない。
4. その後に今回の全実装を runner へ渡して同じテストと関連 suite を実行する。旧式の patch と新式への変更の境目はこの 2 と 4。ここでは RED / GREEN を観測済みとは記録しない。

追加・変更テストの詳しい対応と確認箇所は [実装引き継ぎ](verification/section1165-handoff.md) を参照。

#### Implementation review round 1 follow-up (556012716)

Astra and agy findings were checked against source; all reported defects were confirmed (including diagnostic-label compatibility and redundant predicates). No false positives were used to waive a finding. Compilation/tests for this revision remain pending on the shared runner; only cargo fmt is run here.

- Outgoing Standalone: baseline 29759d83d reset/adopt overwrote shown/presentation (app.rs:74155/74197); active-child updates skipped root dedicated rendering (app.rs:110929/110978). The old dedicated OS output disappeared while main content survived. Preserve that result: finish_standalone_output_for_handoff hides the saved exact ID after successful snapshot handoff and after successful loading/book/collection build commit, before publishing the new active session. It does not close main content. Failed builds do not hide it. The root keep-alive skip need not change because the ownership boundary now ends the outgoing output.
- Handoff receives the actual snapshot window_id and releases matching Detached output independently of session presence. Always-new also releases the known parked_window_id before unbind. Passive runtime states cannot claim active output.
- Standalone callback uses an exact existing binding or captures an existing target registration immediately before retirement; mismatched bindings are retained. Without authority it delegates rather than pretending retirement completed. Capture uses the saved output ID, not the mutable generation counter. Hide/callback/context-retirement share one exact release helper and consume recreate once.
- T1 records the actual root tail decision (test-only thread-local observer, no App field) rather than re-evaluating with None. The legacy RED patch has the same observation, and was checked against a temporary index at 29759d83d. T6 verifies child content closure/exact retirement/reentry/stale callback; child Remote acquire covers GC on/off. T7 uses real resume reservation/Abort. T11 covers real close before/after keep-alive. Building fixtures publish known IDs after commit; generation fixtures retain the old witness scope while publishing the next generation.
- Main chrome restoration waits only for main-owned Standalone output, not an unrelated Detached output. Existing observation source labels regain the ui_fullscreen:: prefix. Redundant presentation predicates in close-all are removed without changing its other lifetime checks.

#### 実装レビュー2回目への対応 (基点 5975fdb40)

6指摘をコードで確認し、すべて正しいと判断した。以下は上の実装メモの成功境界・generation 公開・handoff カーソル判定を更新する。構造的修正への合意は継続、実装 ACCEPT はまだない。今回の変更後のコンパイル・テストは共有 runner 待ち。

- 共通の `finish_detached_output_activation(generation)` を成功後・新 session/claim の公開前に呼ぶ。snapshot の取り出し時には呼ばない。context 復帰、ParkedLive 復帰、新規 loading/collection/book の commit、連動画像窓の再利用をこの境界へそろえた。
- 連動画像窓の再利用には egui Context 引数がない。producer ごとの hide を増やさず、共通境界が保存 Standalone ID と一致する既存 binding の正確な retirement を移譲し、共有の解放処理で recreate を一度消費する。hidden show による再登録はしない。context 自体は退役させず、main の閲覧内容を維持する。旧版で専用窓が消える成功時の結果を保つ。
- `reset_active_detached_viewport_runtime_for_new_window` は generation を公開しない。新しい generation は共通成功境界の中で、旧出力の終了後にだけ公開する。Abort 時は旧出力・recreate 要求・counter・次回 proposed output を変えない。T7 は出力なし／旧 Standalone の recreate=false／true を検査し、新規 build の Abort も補強した。
- session のない handoff は、渡された window_id の束縛先 context の現在アイテムを参照する。Video/Audio は除外する。現在アイテム不明なら同じ窓の画像・本専用 reopen descriptor を参照し、どちらからも判別できなければカーソル状態を変えない。テストも実 Image の内容を持つ fixture にし、Video/Audio の除外を検査する。
- 音楽 HUD 3件は実際の引き継ぎ対象 window ID・Audio session・束縛・claim 済出力を用意した。rotation popup と close-return は claim → registration 捕捉の順へ修正した。close-return 共通 helper は連動 Detached にも使われるため、Standalone を強制せず proposed output を使う。
- 追加監査: registration 捕捉12箇所、fixture の ID 取得33箇所、残る session 依存 expect 5箇所を周辺コードまで確認した。close-return の連動窓対応を追加修正。それ以外の対象は事前 bind または commit/open 後の取得であり、変更不要と判断した。

#### 実装レビュー3回目への対応 (基点 7935651a7)

- P1-1 は真。`with_viewer_context_ref` の実型は `Option<R>`、この closure は `Option<bool>` を返すため `Option<Option<bool>>`。`.ok()` を除き `.flatten()` だけに修正した。今回の変更は戻り値・Option/Result・所有値と借用の範囲を静的に確認する。コンパイル・テストは共有 runner 待ち。
- P1-2 は旧版 `29759d83d` にもあり、Resume::Still が adopt → 戻り値なし open → true と進んでいた。同期スタンプは items generation とキーの一致を示すだけで、composition/sidecar の非同期引き渡しを除外しない。`Accepted` だけを復帰成功に読み替えない。
- `ViewerOpenAdoption::ResumeDetachedStill { window_id }` を既存の typed continuation に追加した。これは未成立の要求の宛先であり、表示済み出力や新しい App の pending フィールドではない。Still の初回要求では snapshot を取り出さず、通常の共通 admission を通す。Rejected または deferred Accepted の間は Parked snapshot・旧出力・束縛を維持する。
- 実 open の全拒否・defer 通過後に対象窓の Parked 状態と現在の同期スタンプを再照合し、初めて handoff/bind/adopt を行う。末尾の実 open 完了で claim と view transform 復元を行う。「復帰成功」の bool は対象 session/binding/claim 済出力・fullscreen_idx・元 snapshot 除去という成立済みの事実で判定する。非同期 Accepted はその時点では false だが、既存 continuation が同じ窓 ID を保持し、再入後の実 open で成立する。別窓への materialized routing/media replacement はこの復帰には適用しない。
- composition の同じページ向け要求を再利用する際も、この復帰先 ID を照合し、別窓の accepted intent を取り戻さない。既存 adoption の変換も復帰先 ID を保持する。
- P2-1 は真。Standalone generation と context serial の関連付けを廃止した。共通成功境界から serial 引数と counter 上書きを除き、共有解放処理の recreate 更新を保つ。旧 generation と予約 serial がともに1の実 loading 成功で、counter=2 と次の Standalone の ID 非再利用を検査する。
- P3-1 は真。session なしの現在アイテム判定を Image/ZipImage/PdfPage の肯定集合に限定した。同窓の descriptor または collection-root snapshot だけを補助の証拠とする。Folder/Stack/CollectionPlaceholder と Video/Audio は肯定せず、別窓の snapshot は使わない。各条件の回帰検査を追加した。

#### 実装レビュー4回目への対応 (基点 138a5a566)

- P2-1 は真。復帰結果を `DetachedResumeOutcome::{Rejected, Deferred, Committed}` で区別し、操作の dispatch 元もこの結果を使う。既存の bool の呼び口は実際の成立だけを true とする。非同期受付ではコマンドを破棄せず Manager の既存 Activating が所有し続け、実 open 完了位置で PendingExecution へ進める。
- Manager の Activating に操作要求の識別子を付け、dispatch と既存 `ResumeDetachedStill` continuation に通す。これは操作の相関であり、出力世代や時間窓による guard ではない。App の pending フィールドも別のコマンド保持先も追加しない。完了・取消は同じ識別子だけに作用し、取消後に同じ窓へ来た新しい要求を古い完了で進めない。
- sidecar/composition の既存 continuation に同じ操作要求が残っているかを、通常の dispatch/実行境界で照合する。明示取消、要求の破棄、所有元の変更による無効化で継続が消えた場合は Activating を破棄する。対象窓の close/removal は Manager の既存 lifetime 終了を使う。
- 同期 Still 復帰が main の mounted context に再束縛されると、従来は `update_active_viewer_context` の early return で操作を実行できなかった。旧版 `29759d83d` でも early return は app.rs:76140、実行は mount closure 内の :76232 のみ。基点では :76214/:76317。同じ既存操作を復帰後に実行するため、所有 window が現在の投影先に一致する場合に、early return 前でも既存実行処理と close 結果処理を通す。PendingExecution の take により実行は一回だけ。
- dispatch 元を通す同期、sidecar 非同期、拒否、取消、対象 close、同じ窓への新要求と古い完了の検査を追加した。更新を二回通した後も回転が一回だけであることを検査する。今回の変更後のコンパイル・テストは共有 runner 待ち。
- P3-1 は真。runtime reset の混在する generation 引数を削除し、ログはその時点の実 counter を `standalone_generation` として記録する。context serial は既存の `context_serial` 診断を維持する。

#### 実装レビュー5回目と T1 RED 実行結果への対応 (基点 a61a98c86)

- P2-1 は真。Closing 時に操作コマンド (RightDrag/PageOverview) と Discrete を終える処理と、既存 ActivateOnly の調停所有を分けた。ActivateOnly は runtime removal まで保持する。既存 `activation_arbitration_observes_an_intent_owned_by_a_closing_runtime` は変更していない。操作の3段階の Closing 破棄検査を追加した。
- P2-2 は真。main-mounted 復帰後の操作の close 結果は `finish_detached_user_close_batch` へ渡す。MainReturn::Keep の通常フォーカス復帰と外部起動窓の return policy を既存の共通処理で扱う。右ドラッグ Close／短い右クリック Close の各操作について、ROOT Focus または外部 return policy が一回だけである検査を追加した。
- P2-3 は真。実行回数の証拠を debug 環境依存ログから状態へ変更した。1回目の更新直後の回転値と intent 消費、2回目の更新直後の不変を検査する。環境変数は変更しない。
- P3-1 は真。旧 cfg(test) の mark API を削除し、全既存使用箇所を本番の dispatch token → `complete_activating_detached_command` へ移した。wrong-payload の検査目的は、別 payload の要求 token・別窓・同窓の古 token では進まず、正しい token で Manager が保持した元 payload だけを一回消費することで保つ。本番 API は payload を引数に取らない。
- 設計担当が旧式 patch を実行した結果は、追跡未初期化の panic による FAIL であり、cleanup assertion の RED 証明ではなかった。現行 T1 にも同じ欠陥があるとコードで確認した。`ScenarioDriver::with_ctx` 自体は navigator tracking を install せず、他の実 root シナリオが fixture ごとに登録している。T1 だけ登録が抜けていた。
- 現行 T1 と旧式 patch に `install_fs_navigator_input_tracking(&driver.ctx)` を追加した。hook は同じ Context の ROOT/子 viewport の begin-pass で走るため、子用の別 Context や追加描画は不要。実 root update と実 tail 判定の観測は維持する。更新 patch は一時 index の基点29759d83dへの適用確認に成功した。狙った assertion の旧式 RED と現行 GREEN は未実行で、設計担当の再実行待ち。
- 今回も変更行の型・借用を静的確認し、cargo fmt 以外の cargo、コミットは実行しない。コンパイル・lib 全件・実装レビュー ACCEPT はまだ記録しない。

#### lib 全件失敗への対応 (基点 ba10db908)

利用者引き継ぎ: 0fbd78867 は Astra 実装レビュー6回目で ACCEPT。その後の lib 全件は10件失敗した。master 取り込み ba10db908 に含まれる既知の AI fixture 修正は変更せず、残る9件を junit.xml とコードで調査した。以下はテスト修正であり、製品コードは変更していない。修正後の実行結果は共有 runner 待ち。

- T4 rendered F12／T11 real close／T9 precommit は navigator begin-pass 追跡の初期化漏れ。T1 と同じ install を追加した。1165 の全 fullscreen render 呼び出しを監査し、T1 は修正済み、他の lifecycle/retirement テストは loading shell または registration/callback のみで navigator 本体を描かないと確認した。
- T4 initial claim／T9 failed switch cleanup／T11 cleanup の hidden assertion は、default Context の embed=true で子 viewport を作っていなかった fixture が原因。実 immediate child renderer と embed=false を用意し、F12 も子の raw input へ届ける。専用 thread で renderer の thread-local な影響を隔離する。保存 ID/HWND/cleanup の既存検査は維持した。FullOutput は assertion 前に既存 headless helper で texture delta だけを処理し、命令の観測を残したまま二重 panic を避ける。
- メニュー896の Detached fixture は presentation だけを変更して窓 identity がなかった。正常な open/switch と同じ束縛・session/runtime を既存 helper で用意し、renderer の claim を検査する。旧末尾 shown=true を前提にせず、同じ出力 ID と owner も検査する。メニュー一回・次の左クリックの再生切替という目的は維持した。
- depth linked dialog fixture は sibling の直接描画中に main viewport を登録しない。旧 global session ID の共有では area が残ったが、context ごとの ID 分離後は main の area が GC され、戻った初回は sizing pass で不可視になる。main/sibling の異なる ID と main 復帰 ID を検査し、初回表示と同じ layout 準備を行ってから可視ラベルを検査する。main 所有・sibling 非漏出・close 後 ROOT・cancel の検査は維持した。ログだけでは2箇所の label 呼び出しのどちらで失敗したかは断定できず、この原因判断は共有 runner の再検証が必要。
- scan refusal テストの rotation_cache.is_empty は誤った前提。snapshot 作成が get_rotation を通り、未回転の None も memo に保存する。拒否直前の回転値と cache 内容を保存し、拒否後の不変・intent 消費を検査する形に直した。cache を空にして通す変更はしていない。
