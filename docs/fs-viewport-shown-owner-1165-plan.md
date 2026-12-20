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
