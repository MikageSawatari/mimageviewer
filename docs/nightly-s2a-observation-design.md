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
| `view` | 要求された表示状態: 単/見開き、読み方向、fit の種類と指定倍率、zoom、表示中の各ページの回転 | App の現在の設定・状態 (C2 用。描画の証拠ではない) |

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
