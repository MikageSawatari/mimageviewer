# S2a 設計: 夜間試験のための test-script 観測の追加 (R3、ACCEPT WITH CHANGES 反映済み)

2026-11-10、設計担当 ClaudeCode Opus 5.5。正本の計画は
[nightly-combination-test-plan.md](nightly-combination-test-plan.md) §4.4・§6.1・§6.2・§12 (S2a)。
実装前に独立設計レビュー (GPT-6.1 Sol / xhigh) を受ける。R1 (7e9c77d77) はレビューで REJECT、
指摘 8 件を §8 に記録し、この版で反映した。作業ブランチ `nightly-s1a-exit-evidence`
(worktree `G:\home\mimageviewer-nightly`)。

## 1. 目的と範囲

S2b の生成器は、ランダムに選んだ操作のたびに「この操作の結果が出そろった (安定した)」ことを待ってから
期待結果と不変条件 (C1〜C3) を確かめる。今の snapshot ではそれが判定できない (§2)。S2a は
`test-script` feature の中だけで、そのための**読み取り専用の観測**と、script worker 側の **trace ファイル**を足す。

- 範囲は v1 と同じ: **1 つの viewer context (root の context) で、静止画と本 (画像フォルダ・ZIP・PDF)**。
  一覧・単ページ・見開き。detached (F12)・動画・音声の観測は足さない (S4)。
- 観測の対象は「**表示面**」: 一覧と、メインウィンドウ内のビューア (`video_in_window_mode = true`) は ROOT の
  viewport、通常のフルスクリーン (`video_in_window_mode = false`、既定) は専用のフルスクリーン viewport
  (ui_fullscreen.rs:22060)。生成器はこの設定を軸として両方を回す。detached の述語・activation・viewport の
  lifecycle には触れない (触れる必要が出たら止めて設計担当へ返す。CLAUDE.md の detached リワーク凍結)。
- 製品の処理は変えない。通常ビルド (feature 無し) には何も入らない。
- 状態の組み合わせを減らすため、操作番号を付ける操作は `run_action`・`tap_key`・`click_widget` の 3 つに限る。
  ほかの操作 (`hold_key`・ポインタ・clipboard など) は v1 の生成器で使わない。表示面と入力方式の組は次に限る
  (`click_widget` の入力は ROOT にしか入らないため。ts:1730・1816。クリックの多窓化はしない):

  | 表示面 | 使える入力 |
  | --- | --- |
  | ROOT (一覧・メインウィンドウ内のビューア) | `run_action`・`tap_key`・`click_widget` |
  | 通常のフルスクリーン viewport | `run_action`・`tap_key` |

- 表示面の identity は観測専用に新しく定義する (root の context・viewport・HWND・backend token)。既存の
  `Root` identity は viewport を ROOT に固定しているので流用しない。detached の述語・activation・lifecycle は
  変えない。
- **描画の配置 (zoom・fit・回転の幾何) が要求どおりかの比較は v1 では行わない** (§3.5)。要求された表示状態は
  snapshot に出して C2 で確かめ、描画については「操作の後に、現在のページの内容 (またはそのエラー表示) を
  描いた」ことまでを確かめる。幾何の比較は S4 で producer の採取点を定めてから足す。

## 2. 今の仕組みの事実 (コードで確認、`ts` = src/test_script.rs)

- 丸ごとの snapshot は root の `update_frame` の早い段階 (RawInput hook と一部の入力準備の後、grid 入力の前) で
  作られ、`publish_snapshot` が `Arc<RwLock<TestScriptSnapshot>>` を置き換える (ts:4148-4170、
  app.rs:99389-99392)。その pass で処理される入力の結果は、次に作られる snapshot に出る。
- 公開ごとの通し番号は無い。`snapshot_frame` (egui の frame 番号) は丸ごとの公開でだけ変わる。
- `wait_until` は poll の間は UI を起こさず、成功・timeout の時に `Precondition` を send する (ts:3416-3468)。
  UI 側にも入力継続のための再描画要求がある (ts:5406)。
- `run_action` が待つのは consumer への受け渡し (`Delivered`) まで。`tap_key` は送信できた時点、`click_widget` は
  widget を見つけた時点で戻る。操作番号は無い。
- 描画の証拠: 窓の描画 callback ごとに `next_observation_revision` が進む。mesh ごとの content proof
  (context・items_generation・page・item・source の種類) は texture を選んだ producer が付け、見開きでも
  各ページの mesh に付く (ui_fullscreen.rs:50740、page_turn.rs:3357)。単ページ用の集約 proof
  (`paint_matches_current_page` の元) は単ページの描画だけ。非 detached では ROOT の描画だけを active paint owner
  として受け付ける (test_script_support.rs:127)。
- 読み込み状態: `FsPageLoadState` (app.rs:10862) と `empty_items_reason` (app.rs:16892) は snapshot に出ない。
  デコード不能のページは単ページ描画でエラー文字を描くが、画像 mesh も proof も出ない (ui_fullscreen.rs:44503)。
- `ContextAsyncOwner` (viewer_context_registry.rs:2055) は park 時の終端処理のための棚卸しで、操作を止める
  処理の全部ではない (例: sidecar 復元は入力を止めるが一覧に無い。sidecar_restore.rs:779)。
- worker から同期で書くファイルは release check の `ready.json`・`case-evidence.json`・`completion.json`
  (release_checks.rs)。`log()` は UI 経由の非同期 logger。

## 3. 追加するもの

### 3.1 操作番号と「処理済み」の連続番号

- worker は `run_action`・`tap_key`・`click_widget` を呼ぶたびに、1 から増える**操作番号 `op`** を振る。
  既存の戻り値の意味は変えない: 新しい関数 `last_op()` で直前に振った番号を返す (既存 script への影響なし)。
- UI 側は、各操作が**入力として使われた**時点を記録する (この時点を「処理済み」と呼ぶ):
  - `run_action`: consumer が受け取った (`Delivered`) 時点。
  - `tap_key`: その tap の Up が RawInput に入った pass の処理が終わった時点 (§3.2 の末尾の公開)。
  - `click_widget`: 最後の phase (Up、double なら 2 回目の Up) が入った pass の処理が終わった時点。
- snapshot の `ops_done` は**連続して処理済みになった番号の最大** (1..=N が全部処理済みの N)。完了順が逆転しても
  (tap の op 1 より run_action の op 2 が先に届く)、op 1 が済むまで `ops_done` は 1 未満のまま。
- 生成器は 1 操作ごとに処理済みと安定を待ってから次を出す。これは S2b の step 契約で守る (S2a は連続番号で
  正しさを保証し、未処理の操作が複数あることを禁止はしない)。

### 3.2 末尾の公開 (観測のための再描画をしない)

- root の各 pass の**処理の最後** (root の update の最後の文。`update_frame` の外で、`finish_action_pass` に続く
  `post_render_favorite_writes`・外部ツールの checkpoint・起動時の最大化処理 (app.rs:100713 以降) より**後**。
  `update_frame` 内の早期 return に左右されない位置) で、丸ごとの snapshot をもう一度作って公開する。
  冒頭の公開はそのまま残す。この位置より後に同じ pass で状態を変える処理が無いことを、実装時に確かめてテストの
  コメントに書く。
- 末尾の公開は、現在の App の状態から作る項目に、**同じ pass・同じ表示面で producer が部分的に書いた観測**
  (`publish_fullscreen_input_state` の `focused`・`target_rendered`・`fullscreen_raw_key_permit`・`ime_active`・
  `popup_open` など、child viewport の観測) を結合して公開する。部分的な書き込みにはその pass の識別と表示面を
  付け、別の pass・別の表示面・別のページの観測は結合しない (古い値を無条件に引き継がない)。builder の既定値
  (`target_rendered` は ROOT のときだけ true、`fullscreen_raw_key_permit` は false。ui_fullscreen.rs:34032・34133) で
  producer の観測を上書きしない。
- 「同じ pass」の識別は、head・child の producer・tail のすべてで **ROOT の pass 番号**
  (`ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT)`、vendor/egui/src/context.rs:2272) を使う。child の中の
  `cumulative_pass_nr()` は child 自身の番号なので使わない (通常のフルスクリーンは同期の immediate callback なので、
  その間 ROOT の pass は終わっていない)。結合のキーは「ROOT の pass 番号・表示面 identity・完全なページ identity」。
  既存の action routing 用の child の pass 識別は変えない。
- 丸ごとの公開ごとに `publish_seq` を 1 進め、`publish_phase` (`head` / `tail`) を付ける。部分的な書き込みは
  `publish_seq` を進めない。
- 操作を処理した pass の末尾の公開に、その操作の処理後の状態と `ops_done` が出る。再描画が来なくても、
  処理した pass の末尾で必ず公開されるので、**観測のために再描画を要求しない** (R1 の 500 ms の wake は削除)。
- 処理を次の frame へ持ち越す操作 (要求の旗を立てて後で処理する) は、その持ち越しを §3.3 の blocker で待つ。
  持ち越した処理のための再描画を製品が要求しなければ、待ちは期限切れ (C1) になる。これは「画面が古いまま」
  の不具合として扱う (隠さない)。

### 3.3 安定の観測 (表示面ごと)

表示面の window snapshot (と top-level) に次を足す。どれも既存の状態を読むだけで、複製・逆算しない。

| 項目 | 内容 | 読む元 |
| --- | --- | --- |
| `blockers` | 表示面の context で、v1 の操作を止める・遅らせる処理の名前の配列 | 下の棚卸し |
| `page_load` | 表示中の各ページの `FsPageLoadState` の名前と、そのページの identity | `fs_page_load_state` |
| `items_error` | 一覧が空の理由 (列挙失敗など)、無ければ空文字 | `empty_items_reason` |
| `input_idle` | synthetic input (キー・ポインタ) と widget click driver が空 | `synthetic_input_is_idle`、`widget_click_in_progress` |
| `foreground` | 表示面の HWND が OS の前面で、egui の focus もある | `action_target_is_focused` と同じ判定を読み取りで |
| `view` | 要求された表示状態: 単/見開き、実効の読み方 (`reading_flow`、本ごとの保存値を反映した値)、読み方向、fit の種類と指定倍率、zoom、表示中の各ページの回転 | App の現在の設定・状態 (C2 用。描画の証拠ではない) |

`blockers` の中身は、**実装の最初の段階で棚卸しして本書に表を足し、独立レビューを通してから**コードを書く。
棚卸しの対象は、v1 の操作語彙 (S2b で使う `KeyAction` の一覧とフルスクリーンの開閉・一覧の移動) の consumer が
入力を拒む・読み飛ばす・後回しにする条件すべて。少なくとも次を含む:
`ContextRef::pending_context_async_owners()` の各要求、sidecar 復元中、既存の入力遮断
(`modal_open`・`context_menu_open`・`popup_open`・`ime_active`・`text_input_or_pending_focus`・
`overlay_edit_active`・`capture_region_selection`)、`startup_open_pending`、表示面の holdover (旧表示の再利用) 中。
`folder_load_requests` は受付の累積カウンタで減らないので blocker にしない (相関・診断用)。表では「pending の
状態」と「累積・診断用の値」を区別する。
描画の後 (同じ pass の後半) に始まった処理は blocker として残し、その描画を新しい状態の証拠にしない。
製品側に新しい pending の所有者を作らず、既存の状態を観測へ写すだけにする。すべての context の先読みの完了を
一律に待つことはしない (表示面の context と、表示中のページに関わるものだけ)。

### §3.3.1 blockers の棚卸し (段階 1)

2026-11-10、`nightly-s1a-exit-evidence` の source inspection。**この節は観測候補の棚卸しであり、
製品の受付条件の変更ではない。段階 2 は本節の独立レビュー後。** 以下の参照はすべてリポジトリ相対の
`file:line`。実行時の観測結果ではない。detached の述語・activation・lifecycle は変更しない。

#### 対象操作と正確な ini 名

`src/keymap.rs` の `ALL_ACTIONS` (2248、2256、2326、2329、2337、2393、2415、2424) と
`ini_name()` (下表) を照合した。採用は **24 action**。表中 G/C/N/S/F/Z/R を後続表の操作群名とする。
ROOT の一覧を **G面**、ROOT の in-window viewer を **V面**、通常の fullscreen viewport を **F面** と略す。
V/F は同じ root viewer context の別の表示先であり、2 context ではない。

| 群 | 採用する ini 名 (列挙したものだけ) | 理由・consumer |
| --- | --- | --- |
| G 開く・選択移動 | `GridOpenSelected`, `GridMoveFirst`, `GridMoveLast`, `GridPagePrev`, `GridPageNext` | 通常の開く設定も通す最小の一覧操作。ini 名 `src/keymap.rs:4483`, `src/keymap.rs:4491`。consumer `src/app.rs:58698`, `src/app.rs:58708`, `src/app.rs:58847`, `src/app.rs:59054` |
| C 閉じる | `FsClose`, `FsBackToList` | Esc 相当とページ一覧への帰還を区別。ini 名 `src/keymap.rs:4561`。consumer `src/ui_fullscreen.rs:34303`, `src/ui_fullscreen.rs:34583` |
| N ページ移動 | `FsPagePrev`, `FsPageNext`, `FsJumpFirst`, `FsJumpLast` | 方向設定から独立した前/次と先頭/末尾。ini 名 `src/keymap.rs:4572`, `src/keymap.rs:4564`。consumer `src/ui_fullscreen.rs:35633`, `src/ui_fullscreen.rs:35772`, `src/ui_fullscreen.rs:37109`, `src/ui_fullscreen.rs:37158` |
| S 単/見開き | `FsSpreadSingle`, `FsViewSpread`, `FsSpreadLtr`, `FsSpreadLtrCover`, `FsSpreadRtl`, `FsSpreadRtlCover` | 単ページ、構成本でも使える mode-only 見開き、既定 2〜5 の方向/表紙指定。ini 名 `src/keymap.rs:4650`。consumer `src/ui_fullscreen.rs:36184`, `src/ui_fullscreen.rs:36368`, `src/ui_fullscreen.rs:36371` |
| F 読み方 | `FsReadingFlowCycle`, `FsReadingDirectionToggle` | ページ単位/縦/横連結と方向を変える。ini 名 `src/keymap.rs:4659`。consumer `src/ui_fullscreen.rs:36419` |
| Z fit/zoom | `FsFitModeCycle`, `FsZoomIn`, `FsZoomOut` | fit と離散倍率変更。hold/ポインタ操作なし。ini 名 `src/keymap.rs:4661`。consumer `src/ui_fullscreen.rs:36206`, `src/ui_fullscreen.rs:36211` |
| R 回転 | `FsRotateCw`, `FsRotateCcw` | 現在ページの ±90 度。ini 名 `src/keymap.rs:4628`。consumer `src/ui_fullscreen.rs:35848`, `src/ui_fullscreen.rs:36887` |

同等の固定入力も調査対象とする: 一覧の修飾なし矢印 (`src/app.rs:58659`, `src/app.rs:58800`)、
viewer の Esc (`src/ui_fullscreen.rs:34308`)、矢印 (`src/ui_fullscreen.rs:35693`)。
一覧の矢印は Ctrl/Alt 付きなら通常移動しない。viewer の矢印は読み方向・連結方向によってページ移動または
スクロールになる (`src/ui_fullscreen.rs:36912`)。`click_widget` での一覧行の選択/開くと viewer の close ボタンも
同等操作として含めるが、利用可能なのは ROOT (G/V) のみ (§1)。通常 fullscreen の OS close は
`src/ui_fullscreen.rs:34487` の別入口。

除外するもっともらしい候補:

- `GridOpenSelectedAsPage` / `GridOpenSelectedAsList`: 個別に開く方式を強制する枝。v1 は
  `GridOpenSelected` と設定軸で通常入口を通す (`src/app.rs:59036`)。
- `FsSpreadSplitLtr` / `FsSpreadSplitRtl` / `FsViewLandscapeSplit`: 横長分割まで語彙を広げない
  (`src/keymap.rs:4652`, `src/keymap.rs:4657`)。`FsSpreadShiftLeft/Right`、固定大ジャンプ、
  スタックジャンプ、連結の画面単位スクロールも今回の最小語彙から外す。固定矢印による連結スクロールは残る。
- `FsCtrlNavPrev/Next`, `FsSiblingPrev/Next`, `FsListOrderPrev/Next` と grid の親/履歴/ツリー移動:
  本の間の移動は今回の前/次「ページ」と区別する (`src/keymap.rs:4487`, `src/keymap.rs:4566`)。
  ただし開閉から到達する既存のフォルダ scan・帰還要求は下表から除かない。
- `FsToggleWindowMode`: 今回は設定で表示面を選ぶ。F11 による途中の面切替は生成しない。
  `ToggleDetachedViewerMode`、overview、編集・比較・slideshow・AI 切替も生成しないが、既存状態が
  操作を遮断する条件は記載する。
- `FsZoomMode` / `FsScrubZoomHold` など hold 操作: §1 の入力制限外。
- `GridRotateCw` / `GridRotateCcw`: 一覧の選択ページからも同じ回転関数へ進むため、最小語彙では viewer の
  現在ページからの回転を採用する (`src/app.rs:58712`, `src/app.rs:58921`)。
- `GridCursorRight/Left/Up/Down` や `FsNextImage/PrevImage` は**現行 `ALL_ACTIONS` / `ini_name` に存在しない**。
  過去の棚卸し名を生成器の action 名に使わない (固定矢印の経路は上記)。

#### 表の読み方と非破壊の観測境界

- **P** = 終了/採用/取消で消える pending。**G** = 入力所有/モードによる遮断。閉じる・focus を戻す等の
  操作が要り、時間経過だけでは消えない。**E** = 適格性/境界/終端の条件。待ちで解消する blocker にしない。
  **D** = 累積・履歴・診断値。非ゼロでも blocker にしない。P も対象 context・対象操作/ページとの関係が必要。
- 各表の「読取」**不要**は mount / drain / poll / ensure / 入力 consume / I/O を一切必要としないこと。
  既存 private field の読み取り専用 accessor や、同じ pass の producer が採った観測の公開は可能。
  `ContextRef` の mounted/at-rest 分岐は `src/app/viewer_context_registry.rs:2170`、
  既存の snapshot は `with_viewer_context_ref` を使う (`src/app/test_script_support.rs:334`)。
- 名前は観測候補の説明名。全行を無条件の一つの OR にしない。E/D と先読み全体を `blockers` に混ぜない。
  G が残った場合も自動解除を期待せず、生成器の前提不成立/期待結果と区別する。

#### 入力受付・操作固有の条件

| 条件名 / 対象群 | 現在の状態・拒否/遅延の場所 | 種別と扱い | 面 | 読取 |
| --- | --- | --- | --- | --- |
| startup / 全群 | `!initialized \|\| startup_open_path.is_some() \|\| startup_open_path_resolve_pending.is_some()` (`src/ui_fullscreen.rs:34056`)。別途 `indexer_init.overlay_active()` は入力を捨て update を早期 return (`src/app.rs:99466`) | P。後者も必要。`indexer_init.pending()` だけなら準備バーを描いて継続するので一律遮断ではない (`src/app.rs:99474`) | G/V/F | 不要 |
| keyboard permit 不成立 / 全キー | `keyboard_input_permits(ctx).discrete` が None なら grid/viewer consumer に進まない (`src/app.rs:58423`, `src/ui_fullscreen.rs:34735`)。current-level permit と配送済 edge の permit は別 | G。OS foreground + egui focus は別項目 `foreground`。現在 focus がないだけで既配送 edge を無効扱いしない | G/V/F | 不要。同じ表示面/pass の permit/owner 観測を使う |
| modal / 全群 | `any_dialog_open()` (ROOT) と `any_modal_dialog_open_for_fullscreen_keys()` (child)、共通 `modal_dialog_block_reason()` (`src/app.rs:23856`, `src/app.rs:24063`, `src/app.rs:24233`, `src/ui_fullscreen.rs:34741`)。クリック open も `grid_open_from_click_allowed()` (`src/app.rs:24229`) | P/G。具体的な理由は次表。ROOT のみ `show_vst3_manager` も停止。viewer navigation の最終入口は `viewer_mutation_modal_active()` でも拒否 (`src/ui_fullscreen.rs:43159`) | G/V/F (V は ROOT の owner も受ける) | 不要 |
| text / IME / focused UI / キー全群 | `cached_keyboard_owner(ctx)` の TextInput (Focused / FocusRecovery / ImeComposing) と FocusedUi、cache 未設定なら fail-closed (`src/keyboard_input.rs:447`, `src/keyboard_input.rs:647`)。元の tracked focus・IME・helper claim は `src/app.rs:23820` | G。`pending_text_input_focus` は P だが **PendingFocus 自体は現行 legacy gate を止めない** (`src/keyboard_input.rs:418`)。field 非空だけを「全キー遮断」と解釈しない | G/V/F | 不要。`keyboard_owner_for_pass()` / `keyboard_ownership_snapshot()` の呼び直しは禁止 (claim/cache を変更、`src/app.rs:23791`, `src/app.rs:23874`)。cached owner と producer 観測を読む |
| keymap / 全 action | 実効 chord 無し、不一致、他 consumer が先に consume、native frame が egui fallback を禁止する場合 (`src/keymap.rs:8615`, `src/keymap.rs:9862`)。`consume_page_turn_action` は owner gate、離されたキーの repeat を消費して移動しない (`src/keymap.rs:8484`, `src/keymap.rs:8504`) | E (設定/その入力の事実)。待ち blocker ではない。初回 Down/Up が同 frame でも初回 press は有効 | G/V/F | 不要。snapshot のために consume/peek delivery を呼ばない。過去入力が消費された理由の完全な復元は不可 (後述) |
| semantic action の待機 / 全 action | `pending_actions` と Targeted phase (AwaitingFocus / AwaitingPass 等)、選択 identity/residence 不一致・終了/cancel・期限超過で拒否 (`src/test_script.rs:4315`, `src/test_script.rs:3648`)。consumer 不到達は queue 待機、ただし eligible な target pass の末尾でも未消費なら拒否・環境失敗 (`src/test_script.rs:4570`) | P。製品 async owner ではなく test driver の配送待ち。§3.1 `ops_done` と混同しない | G/V/F (通常 F は root 転送経路も関与) | 不要。`consume_pending_action` / `peek_pending_action` は Delivered を発行するため観測に使えない (`src/test_script.rs:4842`, `src/test_script.rs:4859`) |
| synthetic / widget click / 固定キー・click | `synthetic_input_is_idle()` / `widget_click_in_progress()` (`src/key_input.rs:3340`, `src/test_script.rs:1856`)。widget が未登録/非表示、widget 探索または Down/Up 等の入力 phase が未完了 (`src/test_script.rs:1563`) | P。§3.3 `input_idle` に出す。widget 発見は操作の実行成功ではない | G/V、キーは F も | 不要 |
| grid の表示先/別 owner / G | `shortcuts_blocked_by_text_input` の ApplicationShortcut::Fullscreen、folder pane が visible + has_focus + 有効 (`src/app.rs:62377`, `src/keyboard_input.rs:418`, `src/ui_folder_pane.rs:338`)。search submit/history が先に処理された pass (`src/app.rs:58444`) | G/E。一覧キーが viewer・ツリー・検索へ行く。viewer 不在という前提を G に付ける | G | 不要 |
| grid item admission / G と open | `!grid_item_input_allowed()` = book_structural_op / image_folder_zip_operation / location_navigation_pending / 現 stack の Refreshing (`src/filename_stack_ui.rs:2256`, `src/filename_stack_ui.rs:2268`)。grid consumer は限定された別 handler へ (`src/app.rs:58507`)、open_fullscreen も return (`src/app.rs:71101`) | P (モーダルとの重複あり)。rating/history/stack の要求を含む | G、開く途中の V/F | 不要 |
| grid 移動不能・開く対象なし / G | `current_grid_order` が空、selected 無し/無効、Home/End/ページ移動が端で clamp (`src/app.rs:58792`, `src/app.rs:58815`, `src/app.rs:58847`, `src/app.rs:59058`)。矢印は Ctrl/Alt、PagePrev/Next は Ctrl で通常移動しない (`src/app.rs:58800`) | E。空理由は `empty_items_reason`。空/端を pending としない | G | 不要 |
| 開く対象が利用不可 / G | `guard_reading_history_open()` の Missing/Unavailable はその場の path check (`src/app.rs:24584`)、CollectionPlaceholder/Stack/None は開けない (`src/app.rs:59163`)。bookmark/search/ZIP子/stack は別の既存 open へ dispatch (`src/app.rs:59059`, `src/app.rs:59075`, `src/app.rs:59135`) | E。通常 still/book fixture から外れた row は前提不成立。filesystem check の結果は持続 pending として保存されない | G | row 種類は不要。履歴 path の現況を snapshot で再検査しない (gap) |
| grid pointer の所有 / click 同等操作 | dialog/menu、badge hit、native D&D が open を止める (`src/ui_main.rs:17698`, `src/ui_main.rs:17739`)。cell press は先行 pass の hit rect/同じ context・世代に所属し、単 click は通常選択だけ (`src/ui_main.rs:17329`, `src/ui_main.rs:17811`) | G/E。`grid_item_input_allowed` は click にも適用 (`src/ui_main.rs:17349`)。widget 座標一致を open 成功に読み替えない | G | 不要。pointer consumer を再実行しない |
| sidecar restore / 全群、open の後回し | `sidecar_restore_blocks_projected_context()` = retained readoption または target_context 一致 (`src/app/sidecar_restore.rs:779`)、入力を sanitize (`src/app/sidecar_restore.rs:999`)。open は `defer_sidecar_restore_fullscreen_with_notice` へ (`src/app.rs:71123`) | P。`sidecar_restore_active()` は広い共通 modal にも入る。IndexOnly では list adoption だけは止めない (`src/app/sidecar_restore.rs:745`)。deferred reopen の exact item/context は同ファイル:793,806 | G/V/F | 不要。target_context・continuation・既存 phase を読む。restore poll/defer を呼ばない |
| popup / context menu / 全キー、特に C | `fs_context_menu_idx` は FsClose を抑止 (`src/ui_fullscreen.rs:34336`)。seek strip popup は handler ごと return (`src/ui_fullscreen.rs:34750`)。`spread_popup_open`, `fit_popup_open`, `panorama_projection_popup_open`, `fs_rotation_popup_open(ctx)` も producer 観測 (`src/ui_fullscreen.rs:34713`) | G。ただし **popup 非空が全操作一律遮断ではない**。spread/fit は共通 modal に含まれず (`src/app.rs:24111`)、FocusedUi/実 consumer ごとの判定が必要。root builder は rotation popup を落とす (`src/ui_fullscreen.rs:34122`) | V/F、grid menu は G | 不要。同じ表示面の egui popup/producer 観測を読む |
| overflow / overview / 全キー | `fs_overflow_panel_state == Slideshow && focused().is_some()` は return、通常 overflow は次のキーで閉じて処理続行 (`src/ui_fullscreen.rs:34763`)。`page_overview.session().is_some()` は専用 handler に委譲し return (`src/ui_fullscreen.rs:34755`, `src/ui_fullscreen.rs:33639`) | G。overview は C も通常 close に落ちない。overflow 全体を自動終了待ちにしない | V/F | 不要 |
| overlay / capture / 全キー | capture は Esc で capture の取消だけして return (`src/ui_fullscreen.rs:34806`)。erase/text/conceal/local_adjust は専用 handler (`src/ui_fullscreen.rs:34846`)、export_crop / sns_split も専用 handler (`src/ui_fullscreen.rs:35068`)。全6モードを集約する `is_overlay_edit_mode_active()` (`src/ui_conceal.rs:73`) は barrier 側も使う (`src/ui_fullscreen.rs:34510`) | G。編集専用の入力消費を通常 C/N/S/F/Z/R の成功に数えない | V/F | 不要 |
| C の別動作・持越し | `fs_suppress_enter_close_until_release` は開いた Enter で即 close しないため release まで抑止 (`src/ui_fullscreen.rs:34322`)。Esc/FsClose は比較 overlay / click side panel を先に閉じる (`src/ui_fullscreen.rs:34354`)。close button は panorama を先に終了 (`src/ui_fullscreen.rs:34531`) | P/G/E。`fs_entry_is_animated` は FsClose の媒体除外にも入る (`src/ui_fullscreen.rs:34333`): v1 は非アニメ still。`FsBackToList` は container 判定で帰還先が変わる (`src/ui_fullscreen.rs:34583`) | V/F | 不要 |
| close continuation / C→G | `pending_return_to_parent.is_pending()`、`pending_auto_fs_open`、`fs_nav_after_pdf_enumerate` (`src/app.rs:18534`, `src/app.rs:18543`, `src/app.rs:18551`)。親一覧への帰還は後段で採用 (`src/app.rs:24834`, `src/app.rs:99747`) | P。`fullscreen_idx == None` だけで close/open の完了にしない。auto-open は受付予約であり累積値ではない | G/V/F の遷移 | 不要。take 系は呼ばない |
| N の境界・表示モード | `spread_page_nav` は split/spread の表示単位、通常/連結の nav 列と wrap に従う (`src/ui_fullscreen.rs:33123`)。先頭/末尾は `fullscreen_boundary_jump_target` (`src/ui_fullscreen.rs:42411`)。固定矢印は連結方向では scroll、明示 FsPageNext/Prev は page_nav (`src/ui_fullscreen.rs:36912`, `src/ui_fullscreen.rs:37109`) | E。端/no target は pending ではない。RTL の物理矢印と意味的 Next を混同しない | V/F | 不要。`spread_page_nav` 自体を観測で実行せず、採用済列/設定を読む |
| S/F/Z の適格性 | 旧 spread 指定は構成本の方向×表紙に不一致、または Unreadable binding で拒否 (`src/ui_fullscreen.rs:45283`, `src/ui_fullscreen.rs:45380`)。抽出結果は spread を変換し、direction 変更を拒否 (`src/ui_fullscreen.rs:45311`, `src/ui_fullscreen.rs:45722`)。flow/direction/fit キーは `continuous_reading_supported_idx` が必要 (`src/ui_fullscreen.rs:36419`)、fit は overlay も拒否 (`src/ui_fullscreen.rs:45203`) | E。binding/recipe/媒体は待って消える状態でない。既に同じ mode/flow/fit、fit cycle の除外設定でも変化しない。DB 保存失敗は通知/ログによる終端 (`src/ui_fullscreen.rs:45324`, `src/ui_fullscreen.rs:45671`, `src/ui_fullscreen.rs:45730`) | V/F | 不要。refuse/persist/setter を呼ばない |
| Z の倍率上限/owner | `fs_zoom_owner()` ごとに Image/Analysis/Panorama/ZoomMode の実状態を更新。倍率 clamp で変化なし (`src/ui_fullscreen.rs:15104`, `src/ui_fullscreen.rs:15198`, `src/ui_fullscreen.rs:15221`) | E。`fs_zoom` だけが常に更新されると仮定しない。v1 生成は通常 Image owner を前提にできる | V/F | 不要 |
| R の拒否・対象キーなし | double spread は action を消費して回転を適用しない (`src/ui_fullscreen.rs:36887`)。`idx_is_compiled_book_page` は拒否 (`src/app.rs:75956`)。`rotation_key_for_idx` 無し/本追加 Undo 中の mutation admission 失敗 (`src/app.rs:75992`) | E / Undo 中は P (共通 modal にもある)。回転の成功を Delivered から推定しない | V/F | 不要。キー導出/適格性の読み取りだけ。setter は呼ばない |

共通 modal の具体名は `modal_dialog_block_reason_without_omitted_entries()` が**最初の一致**を返す。
この既存の理由文字列で観測可能であり、同時に真の全条件を得るために別の modal owner を作らない。
下表の各名は該当行の既存 field/function 条件そのもの (すべて読取は不要、全群 G/V/F の P/G)。
native dialog の起動済み OS modal loop は App の frame を止めるため、起動前の旗だけでは実行中を時々刻々
公開できない (`src/app.rs:24120`)。これを新 pending で補わない。

| 条件の参照 | 返る具体名 (その行範囲の条件順) |
| --- | --- |
| `src/app.rs:24088`〜24110 | `caption_delete`, `book_order`, `book_structural_op`, `book_append_undo`, `image_folder_zip`, `book_composition_editor`, `everything_search`, `clipboard_capture_selection`, `sidecar_restore`, `remote_session`, `remote_connection`, `stats`, `favorites_editor`, `smart_folder_editor`, `smart_folder_create_name`, `smart_folder_rule_draft`, `tag_editor`, `tag_apply`, `content_restore`, `fullscreen_tag_picker` |
| `src/app.rs:24117`〜24138 | `fav_add`, `open_folder`, `subfolder_expansion_dialog`, `new_folder`, `rename`, `file_organize`, `book_manager`, `book_reorder`, `agent_registration`, `preferences`, `preferences_discard_confirm`, `external_tool_preparing`, `external_tool_launch_confirmation`, `external_tool_picker`, `external_tool_materialize_progress` |
| `src/app.rs:24139`〜24160 | `settings_restore`, `rename_migration_recovery`, `collection_operation_modal`, `collection_manager`, `collection_reorder`, `settings_boot_problem_notice`, `operation_customize`, `operation_customize_discard_confirm`, `mouse_nav_migration_prompt`, `whats_new`, `network_data_dir_notice`, `context_shortcuts_help`, `toolbar_reset_confirm`, `cache_manager`, `archive_cache_manager`, `epub_cache_manager`, `metadata_cleanup`, `metadata_cleanup_pending`, `metadata_transfer`, `cache_creator`, `archive_convert`, `epub_convert` |
| `src/app.rs:24161`〜24180 | `video_upscale`, `thumb_quality`, `first_setup`, `delete_confirm`, `edit_bundle_paste_pending`, `edit_bundle_apply_pending`, `edit_bundle_bulk_pending`, `rotation_reset_confirm`, `pdf_password`, `about`, `update`, `tray_enabled_notice`, `slot_save`, `favorite_default_clear_confirm`, `export_dialog`, `export_batch_dialog`, `export_pending`, `local_adjust_add_layer`, `local_adjust_change_mask`, `local_adjust_effect_picker` |
| `src/app.rs:24181`〜24197、`src/app.rs:24071` | `grid_context_menu`, `delete_pending`, `batch_convert`, `epub_batch_convert`, `subfolder_expansion_pending`, `subfolder_expansion_confirm_pending`, `smart_folder_transition`, `saved_group_open`, `smart_folder_pending`, `smart_folder_prepare_pending`, `smart_folder_confirm_pending`, `subfolder_expansion_install_pending`, `editing_addon_install`, `vlm_model_setup`, `text_subdialog`、末尾の `omitted_entries` |

動画/Remote 等は生成しない。上表は「その状態が万一あれば現行 consumer が止まる」という監査であり、
v1 の機能範囲の追加ではない。

入力方式の差にも注意する。`run_action` の queue は `consume_action` / `pressed_action` /
`consume_page_turn_action` の **physical chord/owner gate より先**に消費される
(`src/keymap.rs:8611`, :8764, :8497)。modal・overview・編集等の外側 return は通るが、そこまで到達した
semantic action が、物理キーの focused UI gate と同じ理由で必ず止まるとは限らない。通常 F の ROOT probe は
owner gate を明示している (`src/ui_fullscreen.rs:33668`)。`tap_key` / `click_widget` / `run_action` の
成功を相互に代用せず、上表の G は入力方式に対応する consumer に適用する。固定矢印と Esc の
`FullscreenRawKeyPermit` も一般 keymap gate と別の permit である (`src/ui_fullscreen.rs:34304`, :35693)。

#### ContextAsyncOwner 全 22 件と、対象を絞る条件

正本は `src/app/viewer_context_registry.rs:2094` の `ALL`、判定は同ファイル:2119。
`pending_context_async_owners()` (:2497) は park 終端用の一覧であり、下表の限定なしに全件待たない。
**全行 P、累積値ではない。全行 mount/drain 不要** (mounted/at-rest の field を直接読む)。
「対象外」は owner を捨てる指示ではなく、今回の step の安定を妨げない場合を表す。

| owner | 既存 pending 状態 (`src/app/viewer_context_registry.rs` の参照) | 対象操作/面・blocker とする範囲 |
| --- | --- | --- |
| FolderObservation | `external_rescan_pending.is_some()` (:2123) | G および開いた一覧/本の列を再採用する G/V/F。監視 service が生存しているだけでは待たない |
| BookCompositionRead | `book_composition.is_pending() \|\| book_composition_permission.pending()` (:2124) | open/N/S/F/R 後の projection/提示許可、G/V/F。permission の open 継続と occurrence Checking を区別 (`src/app/book_composition_permission.rs:331`, :342)。表示対象の demand に限定、別 occurrence の Checking 全体は待たない |
| RetainedSpreadShift | `spread_shift.retained_readoption_pending()` (:2128) | sidecar 同様の入力遮断/再採用、G/V/F |
| PathClassification | `top_level_grid_view.open_path_classification().is_some()` (:2129) | G の container open とその遷移先 V/F。path 解決/通常 folder の事前 scan を含む (`src/app.rs:29786`) |
| HistoryTransition | `top_level_grid_view.history_navigation_transition().is_some()` (:2133) | G の item gate、close で既存の帰還を使う場合 G/V/F |
| CollectionGrid | session.load が Snapshot / Preparing (:2137) | collection 起点の一覧採用、G/V/F。**RequestNeeded も未完了**だがこの owner 判定から漏れる (下記追加表)。Ready/Empty/Failed/Deleted は終端 |
| CollectionNavigation | `collection_navigation_pending()` (:2147) | G open、collection root の N、帰還、G/V/F。待機/再読取/準備/内部着地/継続を同じ要求が持つ (`src/app/collection_navigation.rs:580`)。連打の steps は診断値でなく消費する queue (`src/app/collection_navigation.rs:1858`) |
| RatingNavigation | `rating_view_pending.is_some()` (:2150) | rating 起点 open/帰還の G/V/F。navigation 付きは grid_item_input_allowed も止める (`src/filename_stack_ui.rs:2256`) |
| BookmarkOpen | `bookmark_open_pending.is_some()` (:2151) | bookmark row を開いた場合 G/V/F。enumeration/scan/password の完了まで exact target が待つ (`src/app.rs:54154`) |
| FolderNavigation | `folder_nav_pending.is_some()` (:2152) | folder 選定を伴う G open/close の遷移先。今回 Ctrl ナビは生成しないが既存要求があれば G/V/F |
| FolderPaneScan | `folder_pane_open_pending.is_some()` (:2153) | 実 folder の scan/adoption 待ち。G open/close と V/F への初回採用。pane 自身の枝の background scan 全体とは異なる (`src/app.rs:16613`, `src/app.rs:60400`) |
| PdfEnumeration | `pdf_enumerate_pending.is_some()` (:2154) | PDF の G open/close と V/F。placeholder が既に見えていても page_count/列の確定待ち (`src/app.rs:18553`) |
| ZipEnumeration | `zip_enumerate_pending.is_some()` (:2155) | ZIP の G open/close と V/F。ZIP子階層の採用も通常の enumeration owner で待つ |
| EpubConversion | `epub_convert.is_some()` (:2156) | v1 の画像folder/ZIP/PDFでは生成しない。残れば共通 modal (全群) として表示。EPUB を v1 に追加しない |
| PdfPassword | `pdf_password_request.is_some()` (:2157) | PDF open/N と G/V/F。入力待ちの G と同じく自動完了しない。password dialog の実選択は `pdf_password_dialog_path()` (`src/app.rs:24169`)。別 smart/collection prompt もその述語側で扱われる |
| FullscreenDecode | `fs_pending.iter().next().is_some()` (:2158) | V/F の**現在表示に必要なページだけ**。decode の先読み全体を待たない。upload 待ちは別 (下表) |
| RawPages | `raw_pages.has_pending()` (:2159) | RAW を fixture に含める場合のみ V/F。現在ページは `raw_page_load_state` → `fs_page_load_state` (`src/app.rs:88090`)。先読み/preview 後の高品質化全体を待たない |
| FinalAi | `!final_ai_pending.is_empty()` (:2160) | V/F の現表示に要求された処理だけ。AI 無効 fixture なら通常対象外。future/previous demand の全完了を待たない |
| LocalAdjustment | `!local_adjust_pending.is_empty()` (:2161) | 同じ V/F の現表示の key/params に必要な処理だけ。保存済み編集が無ければ対象外 |
| ComicBake | `!comic_bake_pending.is_empty()` (:2162) | 同じ V/F の現表示の必要な加工だけ。先読み全体を待たない |
| EraseInpaint | `!erase_inpaint_pending.is_empty()` (:2163) | 同じ V/F の現表示の必要な加工だけ。編集モード自体の gate と区別 |
| SimilarPreview | `similar_panel.preview.has_pending_background_work()` (:2164) | v1 で preview 操作は生成しない。単に隣候補の background preview を作っているだけなら対象外。旧表示が上に載る場合は実描画観測で除外 (`src/ui_fullscreen.rs:28455`) |

#### owner 一覧だけでは足りない遷移・表示待ち

| 条件名 | 既存状態 / consumer | 種別・操作/面・限定 | 読取 |
| --- | --- | --- | --- |
| collection request / store phase | `CollectionGridLoadState::RequestNeeded` (`src/app/top_level_grid_view.rs:693`)、navigation の RequestNeeded/read retry/subscribe 待ち (`src/app/collection_navigation.rs:1662`)。runtime phase は `collection_smoke_runtime_status()` (`src/ui_dialogs/collections.rs:2465`) | P、G open/N/close の G/V/F。Starting や read Busy は要求側の既存 phase を待つ。Failed/Unavailable を永久 blocker にしない。runtime の起動中だけを、collection を使わない全 step の blocker にしない | 不要。store へ問い合わせ/再読取を送らない |
| smart-folder phases | `smart_folder_busy()` = transition/pending/prepare_pending/confirm_pending (`src/app/smart_folder.rs:7933`)。scan の Scanning/Ratings/Tags/Adjustments/Bookmarks/Filtering/Sorting/Building (`src/app/smart_folder.rs:86`) | P/G、G open/close、G/V/F。confirm は入力が必要。session の `Root` / `Child` は場所であり pending ではない (`src/app/smart_folder.rs:607`) | 不要。atomic progress は読むだけ |
| folder nav queue / stack switch | `pending_folder_nav_steps` (`src/app.rs:16616`) と `stack_script_pending` / StackReturnState::Refreshing (`src/filename_stack_ui.rs:2241`) | P。今回追加 Ctrl/stack 操作はしないが、残った queue/切替で G/V/F の列を後で変える場合に待つ。steps は増減・消費する値であり累積受付数と区別 | 不要 |
| deferred reopen / nav lock | `fs_nav_deferred_reopen_wait_active()` (`src/ui_fullscreen.rs:14145`)、`fs_nav_is_locked()` (:14128)、`fs_navigation_sequence_blocks_new_target()` (:13423)。`fs_holdover_tex` の navigation sequence target と phase (`src/app.rs:12805`, `src/app.rs:12918`) | P、open/N/close の V/F→G。AwaitingPassword では nav lock を解除しても要求は終端でない (:14128)。未確定 target への次入力は読み飛ばされる。lock generation の数値そのものを待たない | 不要。既存 `&self` の状態だけを読む |
| page-turn barrier / 継続 | `page_turn_presentation_pending()` の Offered/Turning/Completing、`page_turn_barrier_active()` の Turning/Completing (`src/ui_fullscreen/page_turn/barrier.rs:94`)、Completing.continuation (`src/ui_fullscreen/page_turn.rs:1117`) | P、N と open 後の V/F。nav は一つの既存継続へ保留または budget で drop (`src/ui_fullscreen/page_turn/barrier.rs:206`, `src/ui_fullscreen.rs:43240`)。C は優先。旧 flat/animation を現在ページの完了にしない | 不要。commit/pre_draw/flat adoption を観測で呼ばない |
| holdover / source reload | `fs_holdover_tex` の NavigationSequence/FolderNavigation/PresentationSwitch/FinalEffectSourceReload (`src/app.rs:12177`) と frame-local `FsFrameDisplayUnitSelection` (`src/ui_fullscreen.rs:2693`, :28460) | P または終端旧表示保持。V/F の open/N/S/F/Z/R 後の表示。field が残るだけでは「今 holdover を描いた」証拠にならない。失敗終端を永久 blocker にせず、最終採用表示と error を別に出す | 不要。ただし **`fs_nav_holdover_for_draw()` は phase/資源を変更するので呼ばない** (:14237)。source-reload 用 helper も clear する (:12953)。§3.4 の producer 観測が必要 |
| 構成本の mode 切替の旧表示 | `spread_display_units_cache.continuous_admission` の `ContinuousAdmissionEpisode::ModeTransition` (`src/ui_fullscreen.rs:17586`)、`pending_book_mode_surface()` (:45501)、`checking_mode_surface` を別枝で描く (:28479) | P、S 後の V/F。新 demand の permission Checking 中に旧 mode を replay する。`selected_display_unit == Current` だけでは新表示と判定できない (後述) | 不要。state を読むか producer の最終枝を写す。`pending_book_mode_surface()` 自体は demand の retain/retire を行うので不可 |
| 連結読み reanchor | `continuous_reading_scroll_transition` (`src/app.rs:18111`)、scroll で AwaitingReanchor (`src/ui_fullscreen.rs:44549`)、layout 後に消費/anchor 更新 (:47853) | P、固定矢印/N/flow 切替後の V/F。旧 anchor の snapshot と新しい scroll の描画を混ぜない。slideshow 操作は生成しないがその phase と区別 | 不要。layout/scroll を再実行しない |
| ページ decode/upload/error | `fs_page_load_state(idx)` (`src/app.rs:88090`): NeedsLoad / LoadPending / UploadPending は非終端、DisplayReady / LoadFailed は終端。upload は `fs_upload_backlog_contains(idx)` (:88116) | P/E、表示する各ページの V/F。一般のキー受付を遮断するわけではないが、step の描画完了には必要。見開きの片側も個別に待つ。LoadFailed はエラー描画の証拠とは別 | 不要。`ensure_fs_page_load` (:88329) / poll_prefetch / upload を呼ばない |
| PDF raster の admission | 初回 raster は表示面の実 inner rect と ppp 確定後に開始 (`src/ui_fullscreen.rs:28032`)。retained PDF final / final composite でも DisplayReady (`src/app.rs:88103`) | P、open/Z と V/F。enumeration 完了や cache 空だけで NeedsLoad/失敗を逆算しない。snapshot のために raster を開始しない | 不要。page_load と既存要求を読む |
| final effect / current material | `final_effect_pending` (`src/app.rs:18897`) は ContextAsyncOwner に無い。既存 final key を使い poll/adoption (`src/app.rs:89258`)、nav rendition の target page 集合 (`src/ui_fullscreen.rs:14089`) | P、現表示に必要な S/F/Z/R/open/N 後の V/F。page_load が ready でも加工/旧表示の採用は未完了の場合がある。先読みの final key 全件を待たない | 不要。key/target との対応を読む。`service_final_prepare_before_lookup()` は poll するため不可 (`src/ui_fullscreen.rs:14084`) |
| egui replay / 入力一回の所有 | OperationTransaction.disposition と observed_frame (`src/ui_fullscreen/page_turn.rs:1157`)、ROOT の immutable frame input の child 委譲 (`src/ui_fullscreen.rs:33591`) | E (同 frame の再消費抑止) と上記 P (flat 採用待ち) を分ける。replay 履歴が非空というだけの blocker は作らない。root/child の二重処理をしない (:33622) | 不要。既存記録/producer 観測だけ。replay を発生させない |

#### blocker にしない診断値・終端値

| 値 | 区別する理由 / 参照 | 面・読取 |
| --- | --- | --- |
| `test_script_folder_load_requests` / snapshot `folder_load_requests` | 累積受付数で減らない (`src/ui_fullscreen.rs:34023`)。P は classification/scan/enumeration/adoption の実要求を使う | G/V/F、不要 |
| `items_generation`, 各 request/intent sequence、paint observation revision、publish/frame 番号 | identity/相関/履歴。数値が非ゼロでも pending ではない (`src/ui_fullscreen.rs:34022`, `src/ui_fullscreen.rs:34034`, `src/app/collection_navigation.rs:1923`) | G/V/F、不要 |
| `pending_thumbs` | requested legacy + image thumbnail + fs_upload_backlog の合算 (`src/ui_fullscreen.rs:33974`)。減るが現ページ以外も含むため、名前だけで全件待ちにしない | G/V/F、不要 |
| `upload_deferral_streak`, `passthrough_unavailable`, `fs_nav_dropped_block_count/signature` | streak/理由/診断履歴 (`src/ui_fullscreen.rs:34142`, `src/ui_fullscreen.rs:13446`)。実待ちは current page upload/target phase | V/F、不要 |
| `empty_items_reason`, Collection Failed/Empty/Deleted、LoadFailed、Smart session Root/Child | エラー/空/場所/終端であり完了後も残る。items_error/page_load/C2 で扱う (`src/app.rs:16892`, `src/app/top_level_grid_view.rs:722`, `src/app/smart_folder.rs:607`) | G/V/F、不要 |
| cache/retained resource の存在、過去の flat/transaction/permission Blocked | 資源保持や拒否終端は未完了要求ではない。permission の pending は Checking/open 継続だけ (`src/app/book_composition_permission.rs:342`) | V/F、不要 |

#### gap・設計担当への確認事項 (コードは変更しない)

1. **§3.4 の最終表示選択だけでは旧表示を取りこぼす。** `selected_display_unit` を Current とした後でも、
   `checking_mode_surface` があれば `draw_book_mode_surface` の旧表示を描く
   (`src/ui_fullscreen.rs:28460`, :28479)。これは `FsFrameDisplayUnitSelection::Holdover` の枝を通らない。
   既存 ModeTransition と producer の実際の最終枝を観測へ写す必要がある。新しい製品 pending owner は不要。
   §3.4 の集約対象をこの枝にも広げる判断を設計担当へ返す。
2. **連結読みのページ集合と採取点が未定義。** F の語彙は縦/横連結へ到達し、固定矢印は scroll/reanchor を行う。
   描画は `draw_fs_continuous_reading_with_outcome` の枝 (`src/ui_fullscreen.rs:28482`) と可視各ページ
   (:47845) を通る。§3.4 の単ページ/見開きの採取点だけでは全可視ページの完全一致を示せない。
   どの可視/要求 occurrence を page_load/描画完了集合とするか、連結 producer の採取点を追記する必要がある。
   語彙を黙って削らず、設計担当で確定する。
3. **入力結果の「拒否理由」には残存状態がないものがある。** chord 不一致/先行 consumer による消費、
   release 済 repeat の drop、click 認識不成立、履歴 path の Missing/Unavailable は、その入力時の判定であり、
   後の snapshot から完全には復元できない。新しい製品 state を足さず、既存 gate の同 pass 観測と
   trace/C2 を使う。正確な各入力の拒否理由まで必須なら、観測専用 producer 記録の追加範囲を別に定める。
   native modal loop 中や frame 自体が停止した間の継続状態も、snapshot だけでは新しく公開できない。
4. **「既存関数を読む」だけでは非破壊にならない。** keyboard owner の収集は focus claim/cache を更新し、
   holdover/permission/mode helper の一部は latch/retire/poll を行う。§3.3 の読み元は上表の field/純粋 accessor
   と producer 観測に限定する。ContextRef に未公開の field があっても読み取り accessor の不足であり、
   pending owner 不足とは扱わない。現在の `text_input_or_pending_focus` も root builder は pending claim しか
   読まず (:34129)、child producer は TextInput owner を足す (:34709)。同じ意味の値として無条件に OR/継承しない。
5. **通常 F の run_action は既存 Root identity と同一ではない。** 現 action owner は ROOT、child は active detached
   identity しか解決しない (`src/app/test_script_support.rs:473`)。通常 F は ROOT 側の targeted probe/転送も使う
   (`src/ui_fullscreen.rs:33668`)。§1 の新しい表示面 identity と既存 action routing identity を分離したまま、
   両面の consumer 到達を段階 2 で確認する。ここで detached routing を変更しない。

#### §3.3.2 gap への設計担当の判断 (2026-11-10)

1. **構成本の mode 切替の旧表示** (gap 1): `checking_mode_surface` の枝 (ui_fullscreen.rs:28479) で旧 mode を描いた
   frame は、§3.4 の集約で `unit = holdover` と同じ扱い (現在の表示の証拠にしない) にする。producer の実際の最終枝を
   写し、`pending_book_mode_surface()` は呼ばない。§3.4 の集約点の説明にこの枝を含める。
2. **連結読み** (gap 2): **v1 はページ単位の読み方 (`Paged`) に限る**。`FsReadingFlowCycle` を語彙から外し
   (採用は 23 action)、設定 `default_reading_flow` は `Paged` に固定する。連結読みの可視ページ集合と producer の
   採取点は S4 で定める。`FsReadingDirectionToggle` は残す。状態の組み合わせを減らすための割り切りで、
   連結読みの試験をやめるのではない。
   本ごとに保存済みの `flow` と旧 `SpreadMode::Vertical` は既定値より優先される (app.rs:29145・49685) ので、
   既定値だけでは Paged に限れない。v1 は (a) 試行ごとに新しい data dir を使い、fixture の sidecar・seed に読み方の
   保存値と旧 Vertical を含めない、(b) §3.3 の `view` に**実効の `reading_flow`** を公開する、(c) 生成器は開いた後に
   `view.reading_flow == Paged` を前提条件として確かめ、成り立たなければ「前提不成立」として試行を止める。
   連結描画の観測は足さない。
3. **拒否理由の復元** (gap 3): v1 は各入力の正確な拒否理由を求めない。step の成否は期待結果 (C2) と trace の段階で
   判定する。拒否理由を記録する観測専用の producer は追加しない。
4. **非破壊の読み元** (gap 4): 同意。§3.3 の読み元は上表の field と副作用の無い accessor、同じ pass の producer 観測に
   限る。状態を変える helper (keyboard owner の収集、holdover・permission・mode の helper、poll・ensure 系) は
   観測から呼ばない。必要な読み取り accessor の追加は可。
5. **通常 F の action routing** (gap 5): 観測用の表示面 identity と既存の action routing の identity は分けたまま。
   段階 2 で、両面で v1 の action が consumer に届くことを handler-level のテストで確かめる。detached の routing は
   変えない。
6. **編集の復元確認** (棚卸しレビュー P2): 通常フォルダの採用で編集の復元候補の検出が非同期に始まり
   (app.rs:44501)、結果が来た後に確認画面が出る (content_identity_detection.rs:296)。候補到着前の期間は既存の
   `content_restore` modal では拾えない。**v1 は設定 `edit_restore_prompt_enabled = false` に固定する**
   (settings.rs:5789、既定は true)。有効状態の観測 (検出待ちを P、確認画面を G) は S4 で足す。

棚卸しの独立レビュー 1 回目 (2026-11-10、設計レビューと同じ Sol セッション、対象 583d24882): REJECT。
P1 無し。P2 の 2 件 (編集の復元候補の非同期検出、既定値だけでは Paged に限れない) は上の 6 と 2 に反映、
P3 (final effect の参照先) は表を訂正した。主要行の P/G/E/D の区別、非破壊の方針、§3.3.2 の 1〜5 には同意を得た。

設計の簡素化: 今回は語彙を限定し、step 間で完了を待つ親計画の方式を維持する。上記の観測不能箇所のために
全製品要求をまとめる busy フラグ、復旧/再送 queue、新しい pending owner を作らない。まれな保存失敗は既定の
ログ/通知で終端とし、失敗中に新しい回復待ちを追加しない。

### 3.4 描画の結果に「どの操作の後か」を付ける

- worker の操作番号とは別に、UI 側に「処理済みの連続番号」の**その時点の値** (pass の途中でも更新される) を持つ。
- 描画する側 (producer) が、ページを描いた時点のこの値を記録する。描いた結果ごとに 1 件:
  `{page identity (context・items_generation・page・item), kind, ops_done_at_draw}`。
  `kind` は `content` (既存の content proof の source の種類つき)・`loading`・`error`。
  - `content`: 既存の mesh の記録 (`record_drawn_paint`、ts:209-259) で、mesh に付いた proof と一緒に記録する。
  - `error` / `loading`: エラー文字・読み込み中表示を実際に描いた箇所 (ui_fullscreen.rs:44503 など) で記録する。
    単ページ・見開きの両方。
- 判定の単位は、表示面の**その frame で最終的に選ばれた表示ユニット** (`FsFrameDisplayUnitSelection`。現在の
  ページか、旧表示の再利用 (holdover、ui_fullscreen.rs:28975・49838) か)。producer は frame ごとに
  `{unit: current|holdover, pages: [{identity, kind}], ops_done_at_draw}` を 1 件記録し、表示面の最新の 1 件を公開する。
  mesh の提出の有無ではなく、最終選択を記録する (下に隠れた描画は数えない)。holdover の frame は、同じページの
  source の読み直しでも `unit = holdover` なので現在の表示の証拠にしない。
- `kind` は `content` と `error` を終端、`loading` を非終端とする。
- 採取点と集約点 (R3 レビュー):
  - **各ページの採取点**: 単ページは実際の content の提出箇所・エラー描画 (ui_fullscreen.rs:44503)・読み込み中の
    描画 (44530)。見開きは提出した各 prepared page と、欠けたページの描画経路 (50604・50708)。
  - **集約点**: holdover の重ね描きと最終の source 選択の直後 (ui_fullscreen.rs:28988 付近) で、その frame に
    採取した各ページを 1 件の記録にまとめる。
  - 集約時に `FsPageLoadState` から描画結果を逆算しない (例: 見開きの欠けたページは、ロード失敗でも実際に
    「読込中」を描くので `loading`)。`ops_done_at_draw` は各採取点の値を保持し、集約・公開時の最新値へ付け替えない。
    記録全体の値は、採用した全ページの値の最小値とする。
- 生成器の判定 (S2b): 表示面の最新の記録が `unit = current`、`ops_done_at_draw >= op`、**ページの集合が現在の
  表示ページの集合と完全に一致** (空や片側だけでは成り立たない)、全ページが終端。`error` を完了と認めてよいかは step の C2 が決める
  (エラーを描いたこと自体は C3 を満たす)。

### 3.5 v1 で比較しないもの

zoom・fit・回転の幾何が `view` どおりに描かれたかは比べない。R1 レビューの指摘どおり、producer の採取点が
単ページ (ui_fullscreen.rs:28634) と見開き (50098・50116、各ページの transform) で分かれ、凍結した合成画像の
扱いも要る。生成器は zoom・fit の操作の後も、§3.4 の「操作後に現在のページを描いた」までを確かめる。

### 3.6 trace ファイル (worker が同期で書く)

- 置き場所は検証済みの canonical evidence dir の `trace.jsonl`。worker の起動時に `create_new` で開き、1 行ずつ
  write + flush する (fsync は不要)。UI スレッドは書かない。書き込み中に UI が必要とする lock を持たない。
- 操作番号を振る 3 つの関数は、**UI へ送る前に** `{"t":"op","op":N,"api":"run_action","args":...,"publish_seq":S}` を書く。
  戻るときに、実際に確かめた段階だけを書く: `run_action` は `consumer_delivered` / `rejected:<理由>`、
  `tap_key` は `queued`、`click_widget` は `widget_located`。処理済みは `wait_done` の行で別に書く。
- 新しい関数 `wait_done(op, timeout_ms)`: `ops_done >= op` の丸ごとの公開を待つ (UI を起こさない)。
  `{"t":"done","op":N,"ms":...,"publish_seq":S}` を書く。期限切れは script の失敗 (C1)。
- script から `trace(map)` で任意の構造化した行を書ける (生成器の step の論理対象・前提・期待結果)。
- 書き込み失敗とサイズの上限 (16 MiB) 超えは、`InterruptState::fail` を通して**環境失敗 (exit 2)** にする
  (`map_err(rhai_error)` では exit 1 になるため。ts:3583)。再試行しない。

## 4. 既存の script・runner への影響

- 既存の snapshot の項目と意味は変えない (足すだけ)。末尾の公開が増えても、既存の項目の値の意味は同じ
  (その時点の状態)。`snapshot_frame > N` を barrier に使う既存の script は、末尾の公開でも同じ frame 番号なので
  影響しない (実装時に `scripts/` の該当箇所を確認する)。
- 既存の ui-smoke と S1 の夜間試験は、新しい関数を使わないのでそのまま動くこと。

## 5. テスト (cargo test、実アプリは起動しない)

- 操作番号: 3 種で単調に増え、trace の `op` 行が UI への送信より先に書かれる (送信を止めた偽の bridge)。
- 連続番号: op 2 が op 1 より先に処理済みになっても `ops_done` は 0 のまま、op 1 が済むと 2 になる。
- 末尾の公開: 操作を処理した pass の末尾の公開で `ops_done` と状態が出る。その後に再描画が無くても公開済み。
  部分的な書き込みで `publish_seq` が進まない。`wait_done` は UI を起こさない。
- 描画の結果: `ops_done_at_draw` は描いた時点の値 (pass の途中で処理済みになった操作の後に描いたページは新しい値、
  前に描いたページは古い値)。holdover の旧ページは旧 identity。デコード不能のページは `error` の結果が出る。
  見開きの 2 ページがそれぞれ出る。
- 表示面: 通常のフルスクリーン viewport の描画が表示面の描画として受け付けられ、detached の述語は変わらない。
- `blockers`・`page_load`・`items_error` が既存の状態から読まれ、mount・drain をしない
  (既存の `window_snapshot_reads_an_at_rest_context_without_mounting_it` と同じ形)。
- trace の書き込み失敗で exit 2。

## 6. 段階

1. `blockers` の棚卸し表を本書 §3.3 に足す → 独立レビュー。
2. 実装 (§3.1〜3.6) とテスト → 独立レビュー。
3. 既存の ui-smoke の該当 script (`snapshot_frame` を使うもの) と S1 の夜間キットで回帰がないことを確かめる。

追加のテスト (R2 レビュー): 末尾の公開の後も、通常のフルスクリーンの入力観測 (`target_rendered`・
`fullscreen_raw_key_permit` など) が同じ pass の値で読める。別の pass・別の表示面の部分観測は結合されない。
holdover の frame・loading のままの frame・隠れた描画では「操作後に描いた」が成り立たない。`click_widget` を
通常のフルスクリーン表示面へ出すと、script の失敗として拒まれる。

## 7. レビューで確かめてほしい点

1. §3.2 の末尾の公開で、操作の処理後の状態が必ず公開されるか。末尾の位置 (app.rs:100711 付近) より後に
   状態を変える処理が同じ pass にあるか。
2. §3.4 の `ops_done_at_draw` を producer が記録する方法で、描画の途中で処理された操作の前後を正しく区別できるか。
   通常のフルスクリーン viewport の描画が root の pass の中で行われるか (immediate viewport か)。
3. §1 の表示面の定義と、active paint owner を通常のフルスクリーン viewport へ広げることが、detached の経路に
   触れずにできるか。
4. 範囲と §3.5 の割り切りで、S2b の生成器が C1〜C3 を判定するのに足りるか。

## 8. R1 の独立設計レビュー (2026-11-10、GPT-6.1 Sol / xhigh、対象 7e9c77d77): REJECT

| 指摘 | 内容 | この版での対応 |
| --- | --- | --- |
| P1-1 | 500 ms 後の wake は計画の「観測のための再描画をしない」に反し、再描画の欠けた不具合を隠す | wake を削除し、pass の末尾で丸ごと公開 (§3.2)。描画側は producer が描いた時点の番号を記録 (§3.4) |
| P1-2 | `frame_layout` の比較相手が snapshot に無く、採取点も 1 か所でない。root の active 描画にも旧表示の再利用がある | 幾何の比較を v1 から外す (§3.5)。要求状態は `view` として C2 用に公開。holdover は旧 identity で記録 (§3.4) |
| P2-3 | 完了番号の最大値は、完了順の逆転で barrier にならない | 連続番号にする (§3.1) |
| P2-4 | `ContextAsyncOwner` は操作を止める処理の全部ではない (sidecar 復元など) | `blockers` を v1 の操作の consumer から棚卸しし、表をレビューしてから実装 (§3.3、§6) |
| P2-5 | ロード失敗と「エラーを描いた証拠」が区別されていない | 描画の結果に `error` / `loading` を足し、描いた箇所で記録 (§3.4) |
| P2-6 | 通常のフルスクリーンは専用 viewport で、root の HWND・root の描画では収束しない | 観測の対象を「表示面」とし、`video_in_window_mode` を軸に両方を扱う (§1) |
| P2-7 | `op_ret` が既存の戻り値より強い意味を持つ | 実際に確かめた段階だけを書き、処理済みは別の行 (§3.6) |
| P3-8 | §2 の事実の誤り (`wait_until` の send、見開きの proof、worker の同期ファイル) | §2 を訂正 |

## 9. R2 の独立設計レビュー (2026-11-10、同じ Sol セッション、対象 1ee25cc57): REJECT

R1 のうち連続番号・trace・§2 の訂正は解消、幾何比較は範囲の縮小として了承。通常のフルスクリーン viewport は
`show_viewport_immediate` (ui_fullscreen.rs:30046) で root の pass の中で同期に描かれ、入力による repaint は
egui が自然に要求する (観測のための wake は不要) と確認された。

| 指摘 | 内容 | R3 での対応 |
| --- | --- | --- |
| P1-1 | 末尾で snapshot を作り直すと、通常のフルスクリーンの producer が部分的に書いた入力観測を builder の既定値で上書きする | 同じ pass・同じ表示面の部分観測を結合して公開 (§3.2)、回帰テスト (§5) |
| P2-2 | `finish_action_pass` の後にも状態を変える処理がある (お気に入りの書き込み・外部ツール・最大化) | 公開位置を root の update の最後の文に (§3.2)。描画後に始まった処理は blocker (§3.3) |
| P2-3 | 「一致する結果がある」だけでは loading・隠れた描画・holdover も完了扱いになる | 最終選択された表示ユニットを frame ごとに記録、loading は非終端、holdover は blocker (§3.3・§3.4) |
| P2-4 | `click_widget` の入力は ROOT にしか入らない | 表示面と入力方式の組を限定 (§1) |
| P3-5 | `folder_load_requests` は累積カウンタ | blocker から外し、表で区別 (§3.3) |

幾何を検証しない限界は、親計画 §6.1 にも書く。

## 10. R3 の独立設計レビュー (2026-11-10、同じ Sol セッション、対象 d74e45d01): ACCEPT WITH CHANGES

R2 の 5 件はすべて設計上解消、新しい P1/P2 は無し。§6 の順序で進めてよい。detached の述語・activation・
lifecycle の変更は不要と確認された。P3 の 2 件 (pass の識別を ROOT の pass 番号に固定、各ページの採取点と
集約点の区別・最小値・完全一致) は §3.2 と §3.4 に反映した。

## 11. 段階 2 の実装と独立レビュー (2026-11-10)

実装は Codex GPT-6.1 Sol / high (コミット 84eed5c69)。独立レビューは実装者とは別の GPT-6.1 Sol / xhigh。

- R1 (対象 84eed5c69): REJECT。P1 = 見開きの合成はキー処理より前に作るのに、記録する要求の key はキー処理の
  後の状態から作っていた。このため、表示モードを切り替えた pass で旧見開きのページ集合が新モードの完了として
  認定され得た (設計担当がコードで確認)。P2 = 23 action の配送テストが通常フルスクリーン表示面の経路を
  通っていない、既存 script 互換のテストが実際の採取・末尾公開の経路を通っていない。
- 修正 (5dfa0b1b0): 要求の key を合成の作成・作り直しと同じ時点で固定。P1 の 5 ケース (見開き→単ページ、
  LTR/RTL の表紙有無) は 84eed5c69 では失敗する。配送テストは worker の既定の action 選択から実 consumer まで、
  互換テストは実 builder・child producer・末尾公開・次の ROOT frame を通す形に置き換えた。
- R2 (対象 5dfa0b1b0): ACCEPT。新しい指摘は無し。
- テスト: `test(/test_script/)` 198 件成功。本体 lib 全件 (`test-lib-full.ps1 -Features test-script`) は
  84eed5c69 で 16,747 件成功、2 件失敗。失敗した IPC の 2 件は実装担当のサンドボックス内だけのアクセス拒否で、
  サンドボックスの外で流し直すと成功した。

## 12. 段階 3 の回帰確認 (2026-11-10、利用者の了承のうえで実施)

メイン PC で、使い捨てのポータブル版 (`prepare-portable-smoke.ps1 -TestScript`) と隔離データを使って流した。

| 確認 | S2a 版 (9c1c7b1ac) | S2a 前 (3360b0e69) |
| --- | --- | --- |
| `page-turn-smoke.ps1 -SelfTest` (fullscreen の入力観測を待つ) | PASS (frames=824) | 未実施 (S2a 版で成功したため) |
| ui-smoke AlwaysOnTop | 失敗: 202 行目 `native fullscreen HUD exception changed while OFF` (2 回目は 104 行目の実ポインタ hover の時間切れ) | 同じ 202 行目で失敗 |
| ui-smoke FolderHistory | 失敗: `collection-zip-bs-root` (コレクション内 ZIP から Backspace でルートへ戻る) の時間切れ | 同じ箇所で失敗 |
| ui-smoke RatingFolderBack | 120 秒の制限超え (ZIP 4 ページ目の往復の後) | 同じ箇所 (ログ 818 行で一致) で制限超え |

`snapshot_frame` を使う 3 本は、S2a の前後で同じ箇所で失敗する。S2a による回帰ではない。最後に成功した記録は
2026-10-03 で、それ以降の master の変更か script の古さが原因と考えられる (未調査。別作業として扱う)。

S1 の夜間キットは同じビルドで作り直した (`nightly-kit-20261110`、source 9c1c7b1ac)。サブ PC の drop へ配置済み
(サブ PC 担当が sha256 で 531 件を照合)。2026-11-11 01:05 の定時実行の結果で S1 の回帰を確かめる。
