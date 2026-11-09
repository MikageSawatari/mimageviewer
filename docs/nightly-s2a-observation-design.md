# S2a 設計: 夜間試験のための test-script 観測の追加

2026-11-10、設計担当 ClaudeCode Opus 5.5。正本の計画は
[nightly-combination-test-plan.md](nightly-combination-test-plan.md) §4.4・§6.1・§6.2・§12 (S2a)。
実装前に独立設計レビュー (GPT-6.1 Sol / xhigh) を受ける。作業ブランチ `nightly-s1a-exit-evidence`
(worktree `G:\home\mimageviewer-nightly`)。

## 1. 目的と範囲

S2b の生成器は、ランダムに選んだ操作のたびに「この操作の結果が出そろった (安定した)」ことを待ってから
期待結果と不変条件 (C1〜C3) を確かめる。今の snapshot ではそれが判定できない (§2 の事実)。S2a は
`test-script` feature の中だけで、そのための**読み取り専用の観測**と、script worker 側の **trace ファイル**を足す。

- 範囲は v1 と同じ: **root の 1 窓で、静止画と本 (画像フォルダ・ZIP・PDF)**。一覧・フルスクリーン・
  単ページと見開き。detached (F12)・動画・音声の観測は足さない (S4)。
- 製品の処理は変えない。通常ビルド (feature 無し) には何も入らない。
- 状態の組み合わせを減らすため、操作の種類は `run_action`・`tap_key`・`click_widget` の 3 つに限って
  「操作番号」を付ける。ほかの操作 (`hold_key`、ポインタ、clipboard など) は v1 の生成器で使わない。

## 2. 今の仕組みの事実 (コードで確認、`ts` = src/test_script.rs)

- snapshot は root の `update_frame` の早い段階 (入力処理の前) で作られ、`publish_snapshot` が
  `Arc<RwLock<TestScriptSnapshot>>` を丸ごと置き換える (ts:4148-4170、app.rs:99389-99392)。
  その pass で処理される入力の結果は、**次の pass の snapshot** に出る。
- 公開ごとの通し番号は無い。`snapshot_frame` (egui の frame 番号) は丸ごとの公開でだけ変わり、
  間の部分的な書き込み (`publish_windows`・`publish_window_frame`・`publish_fullscreen_input_state` など)
  では変わらない。
- `wait_until` は 10 ms おきに最新の公開値を読むだけで、UI を起こさない (ts:3416-3468)。UI を起こすのは
  worker の `send` だけ (ts:2056-2063)。
- `run_action` が待つのは consumer への受け渡し (`Delivered`) まで。操作番号は無く、処理結果も記録しない
  (ts:2096-2157、3653-3765)。`tap_key` は送信できた時点で戻り、配送・解放の観測は無い。`click_widget` は
  widget を見つけた時点で戻り、押下・解放はその後の pass で入る (ts:1730-1861)。
- 描画の証拠: 窓ごとの描画 callback で `next_observation_revision` が進み、`viewport_revision` と
  mesh ごとの `revision` に入る。content proof (context・items_generation・page・item・source の種類) は
  texture を選んだ producer が付ける。**見開き (Double spread) の active 描画には proof が付かない**
  (ui_fullscreen.rs:28710 以降)。見開き・読み方向・zoom・fit などの配置は proof に無い
  (mesh の vertices・clip・placement 文字列だけ)。
- 窓の読み込み状態: `FsPageLoadState { NeedsLoad, LoadPending, UploadPending, DisplayReady, LoadFailed }`
  (app.rs:10862) と `empty_items_reason` (ZIP/PDF の列挙失敗、app.rs:16892) はあるが snapshot に出ない。
  context ごとの非同期要求は `ContextAsyncOwner` の一覧と `ContextRef::pending_context_async_owners()`
  (viewer_context_registry.rs:2055-2174、2497) で列挙できるが、今はテストからしか使っていない。
- `synthetic_input_is_idle` (key_input.rs:3339) はあるが snapshot に出ない。
- worker から同期で書くファイルは、release check の `case-evidence.json` だけ (release_checks.rs:490-512)。
  `log()` は UI 経由の非同期 logger で、落ちる直前の行は残らないことがある。

## 3. 追加するもの

### 3.1 操作番号と「反映済み」の通し番号 (barrier)

- worker は `run_action`・`tap_key`・`click_widget` を呼ぶたびに、1 から増える**操作番号 `op`** を振る。
  各関数は戻り値としてこの番号を返す (今の戻り値の意味は変えず、Rhai の戻り値が未使用の関数だけを変える。
  戻り値を使っている既存 script があれば別名の関数を足す。実装時に確認)。
- UI 側は、その操作が**入力として使い終わった pass** を記録する:
  - `run_action`: consumer が受け取った (`Delivered`) pass。
  - `tap_key`: その tap の Up (解放) が RawInput として入った pass。
  - `click_widget`: 最後の phase (Up、double なら 2 回目の Up) が入った pass。
- snapshot に `ops_applied` (使い終わった pass が**この snapshot を作った pass より前に終わった**操作のうち
  最大の番号) と `publish_seq` (丸ごとの公開ごとに 1 進む番号) を足す。snapshot は pass の冒頭で作られるので、
  `ops_applied >= op` の snapshot は「操作 op を処理した pass の後の状態」を表す。
- 部分的な書き込みは `publish_seq` を進めない。barrier の判定には丸ごとの公開だけを使う。
- 操作の結果、入力が無視された (対象外のキー、無効な action) 場合も「使い終わった」とする。期待結果が
  成り立つかは script が C2 で確かめる。

### 3.2 待ちの間の UI の起こし方

操作を処理した pass の後に再描画の要求が無ければ、次の pass は来ず `ops_applied` は公開されない。
状態が変わったのに再描画しないのは「画面が古いまま」という不具合の候補でもあるので、黙って起こさない。

- 新しい関数 `wait_applied(op, timeout_ms)`: `ops_applied >= op` の公開を待つ。**500 ms** 待っても来なければ
  root の再描画を 1 回だけ要求し (既存の `wake` と同じ経路)、そのことを trace に `barrier_wake` として書く。
  再要求はしない。期限までに来なければ失敗 (C1)。
- 生成器は `barrier_wake` の数を集計に出す (v1 では失敗にしない。不具合の候補として朝の報告に並べる)。
- これ以外に、観測のための mount・drain・再描画を足さない。

### 3.3 root 窓の安定の観測

root の window snapshot (と top-level) に次を足す。どれも既存の状態を読むだけで、複製・逆算しない。

| 項目 | 内容 | 読む元 |
| --- | --- | --- |
| `pending` | root の context で pending の非同期要求の名前の配列 (例 `["ZipEnumeration"]`) | `ContextRef::pending_context_async_owners()` |
| `page_load` | フルスクリーンの現在ページ (見開きなら表示中の各ページ) の `FsPageLoadState` の名前 | `fs_page_load_state` |
| `items_error` | 一覧が空の理由 (列挙失敗など)、無ければ空文字 | `empty_items_reason` |
| `input_idle` | synthetic input の timeline が空で、押下中のキーも無い | `synthetic_input_is_idle` と widget click driver |
| `foreground` | root の HWND が OS の前面で、egui の focus もある | 既存の `action_target_is_focused` と同じ判定を読み取りで使う |

一覧 (フルスクリーンでない) の安定は、既存の `pending_thumbs == 0` と `pending` が空、で判定する
(一覧の各サムネイルの描画の証拠は v1 では求めない)。

### 3.4 描画の証拠に「どの操作の後か」と「どう配置したか」を付ける

- 窓の描画 callback の観測 (`viewport_revision` を進める時) に、**その pass の冒頭の時点の `ops_applied`**
  を `frame_ops_applied` として付ける。`frame_ops_applied >= op` の描画は、操作 op を処理した後の pass で
  描いたもの。
- 見開きの active 描画にも、表示した各ページの content proof を付ける (今は単ページだけ)。proof は今と同じく
  texture を選んだ producer が付ける。見開きの 2 ページは `paints` の mesh ごとの `content` で区別する。
- 描画の配置: 描画した pass の draw code が**実際に使った**値を `frame_layout` として付ける
  (表示モード: 単/見開き、読み方向、fit の種類、zoom の値、回転、描いたページ番号の列)。現在の状態から
  逆算せず、描画の入力として読んだ値をそのまま記録する。古い合成画像を再利用した frame には新しい値を付けない
  (v1 の root active 描画では凍結した合成画像は使わない。使う経路に当たったら `frame_layout` を付けない)。
- script は「`frame_ops_applied >= op`、全ページの proof が現在のページと一致、`frame_layout` が snapshot の
  表示設定と一致」で「操作後の状態を描いた」と判定する。

### 3.5 trace ファイル (worker が同期で書く)

- 置き場所は `<--test-evidence-dir>/trace.jsonl`。worker の起動時に `create_new` で開き、1 行ずつ書いて flush する
  (OS への書き込みまで。fsync は終了時の exit record と同じく不要とする)。UI スレッドは書かない。
- 操作番号を振る 3 つの関数は、**UI へ送る前に** `{"t":"op","op":N,"api":"run_action","args":...,"seq":publish_seq}`
  を書く。戻るときに `{"t":"op_ret","op":N,"result":"delivered|rejected:...","ms":...}` を書く。
- `wait_applied` は `{"t":"applied","op":N,"ms":...,"barrier_wake":bool}` を書く。
- script から `trace(map)` で任意の構造化した行を書ける (生成器の step の論理対象・前提・期待結果など)。
  map は JSON に直列化できる値に限る。
- 書き込みに失敗したら、その run は**環境失敗 (exit 2)** として止める。再試行しない。
- trace は通常ビルドに入らない。サイズの上限は 16 MiB とし、超えたら環境失敗にする (生成器の 1 本は数百行の想定)。

## 4. 既存の script・runner への影響

- 既存の snapshot の項目と意味は変えない (足すだけ)。`paint_matches_current_page` などもそのまま。
- 既存の ui-smoke の script と S1 の夜間試験は、そのまま動くこと (追加の関数を使わないので)。
- 戻り値を変える関数の既存の呼び出しを、実装時に `scripts/` で全部確認する。

## 5. テスト (cargo test、実アプリは起動しない)

- 操作番号: 3 種の操作で番号が単調に増え、trace の `op` 行が UI への送信より先に書かれる (送信を止めた
  偽の bridge で確かめる)。
- barrier: `ops_applied` は、操作を使い終わった pass が終わった後に作った snapshot でだけ op 以上になる
  (同じ pass の冒頭の snapshot では上がらない)。部分的な書き込みで `publish_seq` が進まない。
- `wait_applied`: 公開が来れば wake しない、500 ms 来なければ 1 回だけ wake して trace に記録する、期限で失敗。
- 描画: `frame_ops_applied` がその pass の冒頭の値になる。見開きの描画で 2 ページの proof が mesh ごとに出る。
  `frame_layout` が描画の入力の値で、描画後に表示設定を変えても過去の frame の値が書き換わらない。
- root の `pending`・`page_load`・`items_error` が既存の状態から読まれ、mount・drain をしない
  (既存の `window_snapshot_reads_an_at_rest_context_without_mounting_it` と同じ形)。
- trace の書き込み失敗で exit 2。

## 6. レビューで確かめてほしい点

1. §3.1 の「使い終わった pass」の定義で、操作の結果が次の pass の snapshot に出ることを保証できるか。
   consumer が描画の途中 (フルスクリーンの keymap) で受け取る経路で、同じ pass の後半の状態変化が次の
   snapshot に反映されるか。反映が 1 pass 遅れる処理 (要求の旗を立てて次 frame で処理する) をどう扱うか
   (v1 は「`pending` と `page_load` と描画の証拠で待つ」で吸収する想定)。
2. §3.2 の 1 回だけの wake が、観測のための再描画の禁止 (計画 §6.1) と両立するか。代案 (pass の終わりに
   2 回目の丸ごとの公開をする、など) との比較。
3. §3.4 の `frame_layout` を「描画の入力」として取れる場所が active 描画に 1 か所あるか。見開きの proof を
   付けるときに、片側だけ thumbnail のときの扱い。
4. 範囲 (root の 1 窓・静止画と本・3 種の操作) で、S2b の生成器が C1〜C3 を判定するのに足りるか。
   足りない観測、または v1 では要らない観測。
5. まれな失敗は既定で割り切る (ログ + 報告 + 停止)。再試行や多段の回復は設計に入れない。
