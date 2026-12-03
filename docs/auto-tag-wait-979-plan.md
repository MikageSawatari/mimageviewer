# §1.979 AI のタグ付けが 1 件ごとに画面の更新を待つ件 — 計測と直し方の設計

- 状態: 実装済み・実機の計測済み (2026-12-03)。設計は独立レビュー 2 回目で ACCEPT、実装 (c8a24b593 計測・afcc92b60 窓) は独立レビュー 1 回目で ACCEPT。窓の大きさは 32 (§2.4)。直した後の計測で、作る件の待ちはほぼ 0、流し直しは約 25〜40 倍速くなった (§2.5)。v5.13.0 の候補 (統括が §1.978 の後に取り込む)。設計担当 = セッション autotag-folder-978。
- ブランチ: `claude/autotag-wait-979` (worktree `G:\home\mimageviewer-autotag979`)。§1.978 の `claude/autotag-folder-978` の上に積む
  (同じ `src/auto_tag_job.rs`・`src/ui_dialogs/caption_job.rs` を触るため)。
- 進め方 (統括の指示、2026-12-03): まず計測する。直し方は、キューの持ち主を 1 つにする今の設計 (§1.946) を崩さない形にする。
  AI 説明文・文字起こしのジョブにも同じ形があるかを確かめる。設計は独立レビューを受ける。製品のバイナリをメイン PC で起動しない。

## 1. 今の作り (コードの参照)

3 つのジョブとも、同じ「1 件ずつの往復」の形をしている。

| ジョブ | App 側の持ち主 | 次の 1 件を送る所 | worker の受け取り |
| --- | --- | --- | --- |
| AI のタグ付け | `src/auto_tag_job.rs` `AutoTagJob { queue, current: Option<CaptionTarget> }` | `item_done` → `advance` (`poll_auto_tag_job` の中) | `src/ai/auto_tag_job_worker.rs::run` の `requests.recv()` |
| AI 説明文 | `src/ui_dialogs/caption_job.rs` `CaptionJob { queue, current }` | `item_done` → `advance` (`poll_caption_job`) | `src/ai/caption_job_worker.rs::run` の `commands.recv()` |
| 文字起こし | `src/ui_dialogs/transcript_job.rs` `TranscriptJob { queue, current }` | `item_done` → `advance` (`poll_transcript_job`) | `src/ai/transcript_job_worker.rs::run` の `commands.recv()` |

1 件の流れ:

1. worker が 1 件を処理し、`ItemDone` を送って `request_repaint` する。
2. UI スレッドが起きて `App::ui` の冒頭 (`src/app.rs` の poll 群) で `poll_*_job` が `ItemDone` を受け、`advance` で次の 1 件を送る。
3. worker は 2. まで `recv()` で待つ。

待ちの見込み (どれも**未計測**、コードの読みから):

- **作る件** (推論する件): 推論の間に UI が暇なら、`request_repaint` ですぐ起きて poll が冒頭で走るので、待ちは小さいかもしれない。
  UI が前のフレームの描画・vsync の待ちの途中なら、その残りの分だけ待つ。
- **飛ばす件** (「既にあり」、ファイルなし、対象外など): worker の処理は短いので、**1 件ごとに 1 フレーム**かかる。
  表示中 60Hz なら 1 秒に約 60 件で、22 万件を流し直すと飛ばすだけで約 1 時間になる計算。
- **トレイ常駐で隠れている間**: vendored eframe が repaint を 100 ms 以上の間隔で消化する (`src/tray_integration.rs::hide_to_tray` のコメント)。
  100 ms は最小の間隔で上限の保証ではない。作る件も飛ばす件も、1 件ごとに 100 ms 前後 (それ以上もあり得る) 待つ見込み。
- **最小化**: Windows では最小化中も UI のフレームが回る (§1.978 の調査) が、間隔は未確認。

## 2. 計測 (段階 1)

### 2.1 何を測るか

worker の側で、1 件ごとに次の 2 つを分ける。

- **処理の時間**: `recv()` が 1 件を返してから、その `ItemDone` を送り終えるまで。
- **待ちの時間**: 前の件の `ItemDone` を送り終えてから、次の 1 件の `recv()` が返るまで。App が受け取って次を送るまでの往復のすべてで、
  直したい対象そのもの。最初の 1 件は前が無いので数えない。

worker の側だけで測れば、App のフレームの都合 (表示中・最小化・トレイ) を変えずに、往復の全体が取れる。

### 2.2 記録の形

- 共有の小さな型 `src/ai/job_item_timing.rs::JobItemTiming` を 3 つの worker の受け取りの繰り返しに入れる。
  時刻は引数で受け取る関数を中心にし (テストで時刻を与える)、worker からは `Instant::now()` で呼ぶ。
- 1 件ごとに `perf::event(<cat>, "item", ...)` (cat は `auto_tag` / `caption` / `transcript`)。値は `outcome` (結果の種類の名前)、
  `process_ms`、`wait_ms` (最初の件は無し)。perf ログが有効なときだけ書く (今の `stage` の event と同じ扱い)。
- ジョブの終わりに、**通常のログ**へ集計を 1 行書く (perf ログが無効でも出る)。全体と結果の種類ごとに
  件数・処理の合計・待ちの合計・待ちの最大、と経過時間。例:
  `auto_tag_job: timing items=400 wall_ms=52000 process_ms=31000 wait_ms=20500 wait_max_ms=104 | Created n=200 process_ms=30000 wait_ms=10200 | AlreadyCreated n=200 process_ms=40 wait_ms=10300`
  待ちの時間は、その待ちの後に処理した件の種類に数える。
- 集計は件数と合計だけを持つので、22 万件でも大きさは結果の種類の数で決まる。

#### 段階 1 の実装

- `ai::job_item_timing::JobItemTiming` の `new(cat, log_prefix, now)` で経過時間の起点を保持し、
  `received(now) -> Instant` を項目の受信直後に呼ぶ。`done(outcome, received_at, now)` は `ItemDone` の送信 helper が
  戻った直後の時刻を受け取り、送信と repaint 要求までを処理時間に含める。最初の件の待ちは `None` で、perf の `wait_ms` も付けない。
- 計測を置く関数は `auto_tag_job_worker::run` (`auto_tag` / `auto_tag_job`)、
  (master の §1.952 取り込み後は、`run` の入口で作った計測を受信の繰り返しの関数 `receive_commands` へ渡し、その中で 1 件ごとに記録する。集計の 1 行はモデルのセッションを外す前に出す)、
  `caption_job_worker::run_started_worker` (`caption` / `caption_job`)、
  `transcript_job_worker::run` (`transcript` / `transcript_job`)。AI のタグ付けの `Created` は、その前の `Changed` 送信も処理時間に含む。
  worker の処理順・通知の内容・中止条件、App のキューは変更しない。
- 結果の名前は各 enum の `Debug` 表示。種類別の件数・処理合計・待ち合計・待ち最大だけを `Vec` に保持し、初めて出た順で並べる。
  時間の合計は `Duration` のまま蓄積し、通常ログの出力時に `rounded_ms` で整数 ms に四捨五入する。perf は `is_enabled()` の内側でのみ値を作り、
  `event(cat, "item", None, 0, ...)` に `outcome`・`process_ms`・2 件目以降の `wait_ms` を渡す。
- `summary_line(now) -> Option<String>` が集計の 1 行を作る。`done` が 0 件なら `None`。
  `finish(self)` は自身を破棄し、唯一の出力箇所である `Drop` が `summary_line(Instant::now())` を通常ログへ渡す。
  正常な `Finish`・チャンネル切断・送信失敗・中止の `break`・`?` による早期 return で、既に `done` に到達した件を 1 回だけ出す。
  `ItemDone` の送信失敗も送信試行終了後に数えるが、`Changed` の送信失敗や処理中の `?` で `ItemDone` に到達しなかった件は数えない。
- `wall_ms` の始点は worker の `run` (`run_started_worker`) の入口 (モデルの準備を含む)、終点は集計の出力 (`Drop`) の時点。
  `wall_ms` − (`process_ms` + `wait_ms`) は、最初の件までの準備と、最後の `ItemDone` から `Finish` までの末尾の時間で、項目の間の待ちには数えない。
  受信の繰り返しに入る前に終わる経路 (準備中の中止など) は 0 件なので行を出さない。
- 実際の通常ログの形式 (末尾の種類別部分は種類の数だけ繰り返す。種類別の待ち最大は保持し、全体の `wait_max_ms` に反映する):

  ```text
  <log_prefix>: timing items=<件数> wall_ms=<経過> process_ms=<処理合計> wait_ms=<待ち合計> wait_max_ms=<待ち最大> | <outcome> n=<件数> process_ms=<処理合計> wait_ms=<待ち合計> | ...
  ```

### 2.3 実機での計測

フレームの間隔は自動テストでは再現できない (eframe の実際のイベントループと vsync が要る) ので、実機で測る。
メイン PC では製品を起動しないので、**サブ PC への依頼**にする (依頼文は統括へ渡す)。

- 素材: 設計担当が生成した画像 (色の地に記号) を、状態ごとに別のフォルダで 400 枚ずつ。
- 状態ごとに「作る (400 件)」と「流し直して全部飛ばす (400 件)」の 2 回: 表示中・最小化・トレイ常駐。
- 結果は、ログの `timing` の行 6 本 (+ 有効にしたなら perf ログ)。

### 2.4 直す前の計測の結果 (2026-12-03)

観測者: サブ PC の Claude (RTX 4060 Ti、RDP)。キットは c8a24b593 の build-dev (core の SHA-256 `D1C5EDFB…`)、隔離した data、
設計担当が生成した 512×512 の PNG を 400 枚ずつ、写したモデル。統括経由で受け取ったログの `timing` の行:

| 状態 | 回 | wall_ms | process_ms | wait_ms | wait_max_ms | 1 件あたりの待ち |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 表示中 | 作る (Created 400) | 36,563 | 34,869 | 1,592 | 32 | 約 4 ms |
| 表示中 | 流し直し (AlreadyCreated 400) | 12,579 | 149 | 12,319 | 33 | 約 31 ms |
| 最小化 | 作る | 46,351 | 32,339 | 13,896 | 88 | 約 35 ms |
| 最小化 | 流し直し | 40,996 | 126 | 40,675 | 119 | 約 102 ms |
| トレイ常駐 | 作る | 47,362 | 32,816 | 14,423 | 103 | 約 36 ms |
| トレイ常駐 | 流し直し | 41,601 | 128 | 41,274 | 130 | 約 103 ms |

- 作る件の処理は 1 件約 82〜87 ms。待ちは表示中は約 4 ms/件で小さいが、最小化・トレイでは約 35 ms/件で全体の約 30%。
- 流し直しは待ちがほぼすべてで、表示中 約 31 ms/件 (この環境の更新の間隔)、隠れている間は約 100 ms/件。
- 最小化もトレイ常駐と同じく約 100 ms の間隔で更新されている (§1 の「最小化は未確認」はこの計測で分かった)。

**W の判断: 32 のまま。** 作る件は窓に 32 件 × 約 85 ms = 約 2.7 秒分が先に入るので、100 ms 間隔の受け取りでも worker は待たない見込み。
流し直しは 1 回の受け取りで最大 32 件進むので、22 万件の見積もりで、隠れている間は約 6 時間 → 約 11 分、表示中は約 1.9 時間 → 約 4 分
(受け取りの間隔を上の 100 ms・31 ms とした見積もりで、未計測)。W を 64 に上げると poll の 1 フレーム 64 イベントの上限も変える必要があり、
得られるのは流し直しの約 11 分 → 約 6 分だけなので見送る。

### 2.5 直した後の計測の結果 (2026-12-03)

観測者: サブ PC の Claude (前回と同じサブ PC)。キットは afcc92b60 の build-dev (core の SHA-256 `8D060C04…`)、新しい隔離 data、同じ素材・同じ 6 回。
統括経由で受け取ったログの `timing` の行。エラーの行は無く、通知の文言も期待どおり (観測者の報告)。

| 状態 | 回 | wall_ms | process_ms | wait_ms | wait_max_ms | 直す前の wall_ms / wait_ms |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| 表示中 | 作る | 34,970 | 34,871 | 1 | 0 | 36,563 / 1,592 |
| 表示中 | 流し直し | 486 | 36 | 339 | 29 | 12,579 / 12,319 |
| 最小化 | 作る | 32,362 | 32,262 | 1 | 0 | 46,351 / 13,896 |
| 最小化 | 流し直し | 1,037 | 38 | 809 | 114 | 40,996 / 40,675 |
| トレイ常駐 | 作る | 34,123 | 33,977 | 1 | 0 | 47,362 / 14,423 |
| トレイ常駐 | 流し直し | 1,090 | 43 | 856 | 129 | 41,601 / 41,274 |

- 作る件の待ちは、どの状態でも 1.6〜14.4 秒 → 1 ms。最小化・トレイ常駐の作る時間は約 46〜47 秒 → 約 32〜34 秒 (約 30% 短縮)。
- 流し直し (全部飛ばす) は、表示中 12.6 秒 → 0.5 秒、最小化 41.0 秒 → 1.0 秒、トレイ常駐 41.6 秒 → 1.1 秒。
  400 件で受け取りが約 13 回 (400 ÷ 32) になり、隠れている間の 1 回約 100 ms の間隔と合う。
- 22 万件の見積もり (§2.4) は、この 400 件の結果と矛盾しない (22 万件そのものは未計測)。

## 3. 直し方 (段階 2) — 案。窓の大きさは計測の後に決める

### 3.1 採用する案: App が先に何件かを worker へ送っておく (先送りの窓)

独立レビュー 1 回目 (CHANGES、P2×2・P3×2) を受けて、窓の意味・中止後の扱い・`Finish` の時点を次のとおり定める。

- `current: Option<CaptionTarget>` を `in_flight: VecDeque<CaptionTarget>` に変える。`in_flight` の意味は
  **「worker へ送ったが、その `ItemDone` をまだ App が受け取っていない件」** だけ。worker の実際の処理中の件とは限らない
  (worker は `ItemDone` を送るとすぐ次の命令へ進むので、App の先頭が A のままでも B が処理中・完了済みのことがある)。
- `advance` は「`Running`、窓に空き (W 件未満)、キューに件がある」間、キューの先頭を送り続ける。
- worker は今のまま、受けた順に 1 件ずつ処理して `ItemDone` を返す。チャンネルは FIFO で worker は 1 本なので、
  受け取る `ItemDone` は常に `in_flight` の先頭に対応する。`item_done` は先頭を外して数え、`Running` なら空いた分を補う。
  `Changed` (AI のタグ付けの作った件) はキー付きの別の通知で、窓を進めず今どおり受け取る。
- **キューの持ち主は App のまま** (§1.946)。worker はキューを見ず、受けた件を処理するだけ。追加 (`append`)・中止・終了の判断、
  Remote の受付、取り込み・モデル削除の阻止 (活動の状態を終わりまで持つこと) は今と同じ所で、窓の空き具合では判断しない。
- `append` の重複除去は**今と同じく App の未送信のキューとだけ**照らす。窓の中の件は (どれが処理中・完了済みか App には分からないので)
  キューへもう一度足せる。worker は足された件を今どおり確かめ直す (変わっていなければ「既にあり」)。
- 進捗窓の「今の項目」は `in_flight` の先頭 (= 結果を受け取っていない最も古い件)。表示中は毎フレーム受け取るので、ほぼ処理中の件になる。

**`Finish` の時点** (各ジョブとも「`Running` から `Stopping` に変わるとき 1 回だけ」の 1 つの規則にする):

- 通常の終わり: `Running` でキューも窓も空になった `item_done` (または開始時に対象が 0 件) で `Finish` を送り、`Stopping` にする。
  今は「キューが空なら次の `advance` で `Finish`」なので、窓が残る間は待つ、に変わるだけ。
- 利用者の中止: cancel の旗を立て、キューを空にし、`Finish` を送り、`Stopping` にする。AI のタグ付けは今と同じ。
  AI 説明文は今 `stop` で送らず `Stopping` 中の `item_done` → `advance` で送っているが、これを `stop` で送る形に揃える
  (`Finish` は窓に残った件の命令の後ろに並び、worker は旗を見てそれらを `Cancelled` で返してから `Finish` で抜ける)。
  `Stopping` 中の `item_done` は `Finish` を送らない。既に通常の終わりで `Stopping` のときの中止は `Finish` を送り直さない。
- App の終了: 今と同じく、旗を立てて活動を捨てる (チャンネルを閉じる)。worker を待たない。

**中止の後に届く結果** (今の作りと同じく、届いた結果はすべて受け取る):

- `Stopping` でも、届いた `ItemDone` は FIFO で窓の先頭を外して今と同じく採用する (件数・AI 説明文の表示用キャッシュの失効・
  保存済みの結果の通知)。worker は中止の後も、保存まで終えた件の `ItemDone` を送る (今の作り)。
- `Finished` を受けた時点で窓に残っている件 (結果が届かなかった件。AI のタグ付けの worker は旗を見て繰り返しを抜けるので、
  まだ始めていない件の結果は来ない) だけを、数えずに捨てる。今の「中止で処理中の件の結果が来ない」ときと同じ扱い。
- `Cancelled` の結果は今と同じく `done` に数える (今は最大 1 件、窓では最大 W 件。中止後の進捗の数字が少し進むだけで、終わりの通知の内訳には出ない)。

### 3.2 窓の大きさ W

- 飛ばす件の 1 フレームあたりの件数が W で決まる。poll は 1 フレームに最大 64 イベントを読む (`for _ in 0..64`)。
  AI のタグ付けは作った件で `Changed` と `ItemDone` の 2 イベントを送るので、W は 32 以下なら 1 フレームで窓が一巡する。
- 仮の値は **W = 32**: 表示中 60Hz で飛ばす件は 1 秒に最大約 1,900 件 (22 万件で約 2 分)、トレイで最大約 320 件 (約 11 分)。
  作る件は窓に次があるので、推論が 1 フレームより長ければ待ちはほぼ無くなる。計測の結果で決め直す。
- メモリ: 窓に持つのはパスだけで、worker のチャンネルに W 件分のパスが並ぶだけ。

### 3.3 どのジョブに入れるか

- **AI のタグ付け**: 入れる (この項目の本体)。
- **AI 説明文**: 入れる。作る件は 1 件数秒で待ちは目立たないが、飛ばす件の形は同じで、AI のタグ付けと同じ対象・同じ入口を使う (§1.978 で揃えた)。
  `item_done` の表示用キャッシュの無効化は、外す先頭の件に対して今と同じく行う。
- **文字起こし**: **入れない**。1 件が数十秒〜数分で、対象は動画・音声なので件数も少ない。飛ばす件の待ちも件数が少ないので小さい。
  さらに `display_activity` が「処理中 = `current`」「待ち = キューの鍵」を見ていて、窓の 2 件目以降をどちらに数えるかの扱いが増える。
  計測で文字起こしの待ちが目立つと分かったときだけ別に検討する。計測 (段階 1) には入れる。

### 3.4 採らなかった案

- **worker がキューを持つ**: §1.946 の「キューの持ち主は 1 つ (App)」を崩す。追加・中止・Remote の受付の判断が 2 か所に分かれる。不採用。
- **全部を最初に送る**: 窓を無限にしたのと同じ。中止で残りを数えずに捨てる点は変わらないが、worker のチャンネルにジョブ全体 (22 万件) の
  パスの写しができ、`append` の重複除去で照らす相手が worker の中にも出来る。窓で上限を決めるほうが単純。不採用。
- **窓 2 (推論と往復を重ねるだけ)**: 作る件の待ちは消えるが、飛ばす件はフレームあたり 2 件にしかならない。W の値の問題として 3.2 で扱う。
- **poll を UI スレッドの外 (専用の受け取りスレッド) へ移す**: 受け取りと次の送信が App の外に出て、キューの持ち主が分かれる。不採用。
- **飛ばす判定を App 側で前もって行う**: DB の読み込みを UI スレッドで行うことになり、規則 (UI スレッドで同期 I/O をしない) に反する。不採用。

### 3.5 状態の組み合わせ

`Option<current>` を `VecDeque<in_flight>` に置き換えるだけで、新しい旗や pending は足さない。`Running` / `Stopping` / `Finished` の
遷移は今と同じ。窓の中身は「送ったが戻っていない件」という 1 つの意味だけを持つ。まれな失敗 (送信の失敗など) は今と同じく
終了とログ・通知で割り切る。

### 3.6 §1.952 (タグ付けのモデルをジョブの終わりに外す) との組み合わせ

§1.952 は、AI のタグ付けの worker が受信の繰り返しを抜けた時点 (`Finish` の受信・チャンネル切断・中止・失敗) でモデルのセッションを外し、その後に `Finished` を返す。境界は「受信の終わり」で、待ち行列が一時的に空になった時点ではない。
先送りの窓はこの境界を変えない。

- `Finish` は App が `Running` → `Stopping` のときに 1 回だけ送る (待ち行列も窓も空になったとき、または中止)。`Finish` の前に送った件は、同じチャンネルの順に worker が全部処理してから `Finish` を受けるので、外すのは最後の件の推論の後になる。
- 窓が埋まっている間、worker は次の件を待たずに受け取れる。チャンネルが一時的に空になっても worker は `recv` で待つだけで、セッションは外さない (§1.952 の規則どおり)。
- 中止では、App が中止の印を立ててから `Finish` を送る。worker は処理中の件を終えたら中止の印で抜け、セッションを外し、`Finished` を返す。チャンネルに残った件は処理しない。App は `Finished` で、結果の届かなかった窓の残りを数えずに捨てる。
- 外す処理は `Finished` の前に必ず終わる (`receive_commands` が受信を抜けた後に外し、呼び出し元がその後に `Finished` を送る)。App が `Finished` を待たずにジョブを終える経路は 2 つで、どちらも窓の追加で増えていない。1 つは窓を埋める送信の失敗 (`advance` の `Err`) で、受け手の `Receiver` は `receive_commands` が外す処理を終えて戻った後に捨てられるので、送信の失敗が見えた時点で外す処理は済んでいる。もう 1 つは mIV の終了 (`stop_auto_tag_job_for_exit`) で、次のジョブは無い。したがって、窓があっても次のジョブが前のジョブのセッションと重ならない。

### 段階 2 の実装 (2026-12-03)

実装差分を作成した。独立実装レビュー・整形確認・コンパイル・自動テスト・実機計測は未実施。
この実装担当は指示により cargo を一切実行せず、製品の起動・コミットも行っていない。
冒頭の状態行と §3.2 の計測後の判断は維持し、今回は設計担当の指示に従って仮の W = 32 を実装した。

- 共有定数は `ui_dialogs::caption_job::SEND_AHEAD_WINDOW` の 1 か所。既に `CaptionTargets` を同モジュールから
  共有しているため、新規の共通モジュールは作らない。テストもこの定数を参照する。
- `AutoTagJob` / `CaptionJob` の `current` を `in_flight: VecDeque<CaptionTarget>` に置換し、
  `advance` は窓の空きまで FIFO で送る。`current_path` は窓の先頭を返す。Caption の進捗表示もこの関数を使う。
  `append` の照合先は既存どおり未送信 `queue` だけで、窓内の再追加を妨げない。
- AutoTag の状態所有者は外側の `AutoTagActivity` なので、新規の状態型や旗は追加しない。
  `AutoTagJob::item_done` は窓の先頭の取り外しと集計だけを行い、`App::poll_auto_tag_job` の
  `Running` 分岐だけが続けて `advance` を呼ぶ。`advance` が全空を検出すると `finish` を呼び、
  呼び出し元が `Stopping` に移す。`App::stop_auto_tag_job` も `Running` のときだけ `finish` を呼び、
  `Stopping` では旗と未送信キューだけを更新する。これは §3.5 を既存の所有境界で具体化したもの。
- Caption は既存の `JobState` を維持し、`advance` は `Stopping` なら何も送らない。
  `CaptionJob::stop` は `Running` から `Stopping` への遷移時だけ `Finish` を送る。
  `item_done` のキャッシュ失効は取り外す窓の先頭へ行い、`Stopping` でも集計・失効・保存済み結果の通知を採用する。
- 両ジョブとも `Finished` は既存の終端経路で job を破棄し、結果の来なかった残り窓を数えない。
  worker の処理・通知・終了用処理、文字起こし、段階 1 の計測、detached 経路は変更しない。UI の同期 I/O も追加しない。

既存 worker との境界:

- Caption には `Changed` 通知は無く、非 `ItemDone` は `Started(KillHandle)` と `Finished` だけ。
  `Started` の handle は既存 API では外部プロセスを起動せずに作れないため、偽 worker のための製品 API は追加しない。
  `Changed` が窓を進めないテストは AutoTag に置き、Caption の非 `ItemDone` は `Finished` で残り窓を数えず破棄するテストで扱う。
- 既存の `CaptionWorker::Drop` は `stop_for_exit` から終了用の `Finish` を送る。この動作は worker 変更禁止の範囲なので維持する。
  §3.1 の「1 回」は App が `Running` から `Stopping` へ移る際の送信に適用し、`Finished` 採用後の Drop の終了用送信と区別する。
  Caption の残り窓のテストは、この既存の Drop 送信も明示的に受け取る。

追加テスト (全て偽 worker の `test_channels` を使い、実推論・製品起動なし):

- `auto_tag_send_ahead_starts_at_window_and_refills_fifo_only_on_item_done`
- `auto_tag_send_ahead_finishes_once_only_after_queue_and_window_are_empty`
- `auto_tag_send_ahead_stop_finishes_once_adopts_results_and_discards_unreturned_window`
- `auto_tag_send_ahead_append_deduplicates_only_unsent_queue`
- `auto_tag_send_ahead_empty_start_finishes_once`
- `caption_job_send_ahead_starts_at_window_and_refills_fifo_on_item_done`
- `caption_job_send_ahead_finishes_once_only_after_queue_and_window_are_empty`
- `caption_job_send_ahead_stop_finishes_once_adopts_results_and_discards_unreturned_window`
- `caption_job_send_ahead_append_deduplicates_only_unsent_queue`
- `caption_job_send_ahead_empty_start_finishes_once`

既存テストの修正:

- `auto_tag_model_completion_starts_during_export_and_accepts_appended_targets`: 最初の 2 件は共に窓へ送られることを検査。
- `auto_tag_activity_preparation_download_completion_append_and_finish`: 最初から窓内の `two` は再追加でき、
  同じ append 内の `two` / `TWO` は未送信キューで重複除去される、合計 4 件の契約へ更新。
- `caption_job_item_done_invalidates_only_window_front_for_every_outcome_running_or_stopping`:
  旧 `caption_job_item_done_invalidates_only_current_key_for_every_outcome` を拡張。
  全 outcome × Running/Stopping で、先頭だけの失効・兄弟キー保持・通知世代・進捗・次の表示対象を検査。
- `caption_job_additions_before_and_after_result_keep_fifo_without_duplicates`: 追加前の対象を 1 件にし、
  未送信の `b` / `B` の重複除去と前後の追加 FIFO という元の目的を維持。
- `caption_job_cancel_closes_admission_before_inflight_result`:
  2 件の送信窓を維持し、`stop` で `Finish`、以後の結果では追加送信なしへ更新。
- `caption_job_book_dedup_uses_path_across_target_kinds_and_cancel_retains_lifecycle`:
  同様に `stop` での `Finish` とその後の追加送信なしを検査。
- `caption_job_progress_close_and_escape_leave_job_running`: 単一 `current` の有無から送信窓 1 件の保持へ更新。

設計担当へ渡す nextest filter (未実行。既存のテスト用 runner と同じ条件で使う):

```text
(test(/^auto_tag_job::/) | test(/^ui_dialogs::caption_job::/) | test(/^ai::auto_tag_job_worker::/) | test(/^ai::caption_job_worker::/) | test(/^app::folder_targets::/)) & not test(gpu_tests) & not test(caption_job_progress_snapshot)
```

進捗 snapshot を含める場合は最後の `& not test(caption_job_progress_snapshot)` を外す。
実装レビューと必要な自動 gate・検証用ビルド・サブ PC の計測は、設計担当の実行・検収へ引き継ぐ。

## 4. テスト

段階 1 (計測):

- `JobItemTiming` の単体テスト (時刻を与える): 最初の件は待ちに数えない、待ちと処理の分け方、結果の種類ごとの集計、集計の行の書式。
- 今の worker のテストがそのまま通ること。

段階 2 (直し方):

- 偽の worker チャンネルで (AI のタグ付け・AI 説明文の両方): 開始時に W 件まで送る / `ItemDone` 1 件で先頭を外して 1 件補う /
  `Changed` は窓を進めない / キューが空になっても窓が残る間は `Finish` を送らない / 窓もキューも空で `Finish` を 1 回 /
  中止で `Finish` を 1 回送り (AI 説明文も `stop` で送る)、`Stopping` 中の `item_done` は送らない / 通常の終わりの後の中止は送り直さない /
  `Stopping` 中に届いた `ItemDone` は先頭を外して数える / `Finished` で窓に残った件を数えずに終わる /
  `append` の重複除去はキューとだけ (窓の中の件はキューへもう一度足せる) / 進捗の「今の項目」が窓の先頭。
- AI 説明文: 外す先頭の件の表示キャッシュが無効になる (中止の後に届いた件も)。
- 実機: 段階 1 と同じ依頼で、直した後の `timing` の行を比べる。

## 5. 範囲外

- 推論そのものの速さ (モデル・GPU の設定)。
- 進捗窓の表示 (§1.978 で入れた残り時間の目安は、窓を入れても「終わった件数」で計算するので変えない)。

## 6. 独立レビュー

- 設計 1 回目 (2026-12-03、GPT-6.1 Sol / xhigh、読み取り専用、3717e76ad): **CHANGES** (P1 なし)。
  - P2: 窓の 2 件目以降を「まだ始まっていない」とみなす重複除去は、worker が先へ進んでいる件の確かめ直しを落とす → 重複除去はキューとだけに戻した (§3.1)。
  - P2: 中止の後に届く結果を数えない書き方は今の作りと違う (今は `Stopping` でも採用する) → 届いた結果は採用し、`Finished` で残った窓だけ捨てる契約にした (§3.1)。
  - P3: `Finish` の条件の書き方が通常の終わりと中止で矛盾 → 「`Running` から `Stopping` に変わるとき 1 回」に統一し、AI 説明文も中止で送る形に揃えた (§3.1)。
  - P3: 計測の集計の出力の境界と `wall_ms` の定義 → `Drop` で 1 回、`wall_ms` の始点・終点と末尾の時間の扱いを書いた (§2.2)。
  - そのほか「100 ms は最小の間隔で上限ではない」の指摘を §1 に反映。
- 設計 2 回目 (2026-12-03、同じ担当、1ad91578d): **ACCEPT** (指摘なし)。前回の 4 件の解消と、未コミットの計測の実装が §2.2 と合っていることを確認。
- 実装 1 回目 (2026-12-03、GPT-6.1 Sol / xhigh、読み取り専用、実装担当とは別の会話、afcc92b60 まで): **ACCEPT** (P1・P2 なし)。
  P3: 常設の設計文書 (`architecture-overview.md`・`async-architecture.md`) の `Finish` の書き方が旧い → 窓・`Finish` 1 回・中止後の結果の採用に直した。
  補充の送信の失敗で後続の通知を捨て得る点は worker の致命的な失敗の後に限られ、既定のまれな失敗の割り切り (ログ + 通知) で扱うとの判断。

- master 取り込みの衝突解消 (2026-12-03、GPT-6.1 Sol / xhigh、読み取り専用、master fa7b27413 との未コミットのマージ): **ACCEPT** (指摘なし)。
  §1.952 の受信の終わりでセッションを外す処理と窓・`Finish` の組み合わせ (§3.6)、計測の移動、両側の意図の保持を確認。

## 7. 検証

- 関連 nextest 102 件成功 (auto_tag_job・ui_dialogs::caption_job・両 worker・app::folder_targets・ui_dialogs::auto_tag_job・ai::job_item_timing、設計担当が実行)。
  段階 1 の時点では 40 件成功。
- master (fa7b27413、§1.952・§1.980 ほか) の取り込み後: 関連 nextest 600 件成功 (lib の `auto_tag|caption|job_item_timing|transient_session|model_sessions|folder_target|tags_db|tag_ops|tag_write_worker|tagger`、設計担当が共有の実行枠で実行)。統合テストの `ui_snapshot::` の auto_tag・caption 3 件成功。lib 全件は統括が master 取り込みの後に流す。
- 製品は起動していない。直した後の実機の計測はサブ PC の Claude が実施し、結果は §2.5。
