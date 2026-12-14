# §1.1084 リモートで読んだ位置を PC で使う — 設計

- 状態: 設計 (レビュー前)。v6.3 に入れる (利用者決定 2026-12-14)。
- 担当: 設計・検収 = ClaudeCode Opus 5.5、実装 = Codex gpt-6.1-sol / high、独立レビュー = 別の gpt-6.1-sol / xhigh。
- ブランチ: `fix/remote-resume-1084` (worktree `G:\home\mimageviewer-remote1084`)。
- 起票と観測: [next-release-backlog.md §1.1084](next-release-backlog.md)。観測はサブ PC2 の練習
  (2026-12-13、`C:\home\mimageviewer-subpc\promo-bj\results23\stop2`〜`stop7`)。

## 0. 扱う 4 点と、原因の確かさ

| # | 症状 (観測者) | 原因 | 確かさ |
| --- | --- | --- | --- |
| 1 | PC が同じ起動中に開いた本は、スマホで読んだ位置ではなく PC の前の位置で開く (サブ PC2、停止 4) | 一覧の読み込みの履歴復元が、プロセス内の `folder_history` を DB の読んだ位置より先に使う (`src/app.rs` の `history_state` → `!restored && history_state.is_none()` のときだけ `resume_page_for_container`)。さらに、操作権が戻ったときの再読み込み (`continue_remote_local_display` → `reload_current_folder_preserving_override`) は今の選択を引き継ぐので、PC がその本のページ一覧にいた場合もリモートの位置は使われない | コード読みで確定。観測と一致 |
| 2 | 最後にめくってから 30 秒以内に PC で切断すると、その間に読んだ位置が残らない (サブ PC2 のログ、停止 2) | Web は位置を「最初は即時、その後は 30 秒に 1 回」と読む画面を出るときにしか送らない (`READING_PROGRESS_INTERVAL_MS = 30_000`)。切断後の送信は 409 で断られる | コード読みで確定 |
| 3 | PC の本の表示モードがページ一覧のとき、スマホで開いた本のページ一覧が続きの位置へ送られない (サブ PC2、停止 6・7) | 未確定。(a) 選ばれた枠はタッチ端末では出さない仕様 (`.grid-cursor-visible` はキーボード操作のときだけ) なので、「枠が無い」こと自体は仕様どおり。(b) 一覧が先頭のままなのは原因不明。サーバは Grid でも `resume_page` を返すコード (`container_resume_fields_for_scope`)、Web は `resume_page` から `gridIndex` を決めて `focusIndex(gridIndex, false)` で行を見える位置へ送るコード。停止 6 のログでは、最初のサムネイル要求が先頭 12 枚だけだった | (b) は未確定。§4 の手順で確かめてから直す |
| 4 | スマホで本を開いて閉じると、PC の本棚の読書メーターが消える (サブ PC2 と DB の写し、停止 7) | Remote の記録はメーター用の 2 列を NULL で上書きする (`persist_validated_remote_reading_progress` が `persist_book_resume_key_with_identity(..., None, ...)` を呼ぶ)。これは [book-resume-meter-plan.md §6](book-resume-meter-plan.md) で「Remote で読んだ本のメーターはローカルで読むまで消える」として合意した見え方 | コード読みで確定。合意済みの割り切りを改める (§5) |

## 1. 守る不変条件

- I1: リモートの操作権が PC へ戻った後、そのセッション中にリモートが読んだ位置を記録した本は、
  PC で次に開いたとき (ページ一覧の選択・Enter・続きから開く) DB の読んだ位置を使う。
- I2: リモートが位置を記録していない本・通常のフォルダの、PC のプロセス内の位置 (スクロールと選択) は今までどおり保つ。
  PC だけで使っているときの挙動は変えない。
- I3: 位置の記録の書き手は本体の `book_resume_writer` 1 つのまま (web-remote-plan §2.1)。remote-web に DB writer を作らない。
- I4: IPC の wire と strict protocol 版 (v76) は変えない。Web の配信資産は変わる (asset token は自動で変わる)。

## 2. 設計の簡素化で検討したこと

CLAUDE.md「設計の簡素化」に従い、状態の組み合わせを減らす手を先に検討した。

- **操作権が戻る時点を 1 か所にする (採用)**。戻る経路は 2 つ (UI の poll が `control_returned` を見たとき、
  `DrainingRemote` の完了) あるが、どちらも `queue_local_display_after_remote_release` で
  1 つの `pending_local_display` を作り、Local のときに `continue_remote_local_display` が 1 回だけ消費する。
  1 点目の処理はこの消費点に置く。再取得で戻りが観測されなかった場合 (`coalesced_reacquire`) は、
  今までどおり何もしない (印は次の戻りまで残る、§3.2)。
- **戻ったら PC の `folder_history` を全部捨てる (不採用)**。印の集合が要らず最も単純だが、
  通常のフォルダのスクロール位置まで消える。I2 に反し、リモートを使っただけで普段の一覧の位置が失われる
  (通常の使い方の退行)。
- **「新しいほうを使う」一般則にする (不採用)**。`folder_history` と読んだ位置の記録に順番を付けて新しいほうを
  使えば Remote 以外 (別ウィンドウで同じ本を読んだ場合など) も揃うが、PC だけで使うときの挙動が変わる。
  今回の範囲 (Remote) を超えるので入れない。
- **捨てた位置は、既存の「再起動後の初回」と同じ経路で復元する (採用)**。`folder_history` にその本が無ければ、
  既存の `resume_page_for_container` が DB の位置を選ぶ。新しい復元経路を作らない。
- **切断のときにスマホの最後の位置を受け取ってから操作権を戻す (不採用)**。PC の「切断する」は常に即時解放する契約
  (web-remote-plan §2.2) で、スマホは眠っていることがあり、本体からスマホへ送る経路も無い。待つ状態と時間切れの
  組み合わせが増える。代わりに送る間隔を動画の再生位置の報告と同じ 5 秒にそろえ、画面を離れるときにも送る (§3.3)。

まれな失敗 (DB 書き込み失敗など) は既定の割り切り (ログ + 通知、既存どおり) で扱い、新しい回復処理を足さない。

## 3. 設計

### 3.1 リモートが記録した本の印 (App が 1 つ持つ)

- App に「このリモートセッション中にリモートが読んだ位置を記録した本」の集合を 1 つ持たせる
  (所有者は `remote_session_ui`)。要素は読んだ位置の鍵 (`BookResumeKey` の `storage_key()`、ローカルの
  `current_book_resume_key()` と同じ規則で作られるもの)。
- 入れるのは `persist_validated_remote_reading_progress` で resume を記録したときだけ
  (`validated.resume` が `Some`、writer に受け付けられたとき)。履歴だけの記録・拒否された記録では入れない。
- 取り出すのは §3.2 の消費点だけ。取り出したら空にする。

### 3.2 `folder_history` の項目に鍵を持たせ、戻った時点で消す

- `folder_history` の値に、保存したときのその一覧の読んだ位置の鍵 (`current_book_resume_key()` の
  `storage_key()`、作れない一覧は無し) を加える。保存は既存の `note_ordinary_folder_grid_position` 1 か所なので、
  そこで一緒に記録する。値は名前付きの struct にする (今のタプル `(f32, Option<usize>)` を置き換える)。
  - 鍵を path から後で計算し直さない。変換書庫 (RAR 等) はキャッシュ ZIP が `current_folder`、ZIP 内の本は
    `ArchiveLevel` の鍵になり、path だけでは対応が取れないため。保存時にその一覧が持つ鍵をそのまま残す。
- `continue_remote_local_display` (戻った時点の唯一の消費点) で、表示の読み直しより前に:
  1. 印の集合を取り出す。
  2. 鍵が集合に入っている `folder_history` の項目を消す。
  3. 今の一覧 (`current_folder`) の鍵が集合に入っていれば、続く再読み込みで今の選択を引き継がず、
     入り直したときと同じ規則 (履歴 → DB の位置) で選ぶ。どの既存の intent を使うかは実装で確かめる
     (新しい分岐を足す前に、既存の「入り直す」intent に乗せられるかを先に見る)。
- `pending_local_display` が再取得で失効した場合、集合は残り、次に戻ったときに消費される。集合の項目を消しても
  害はない (消す対象が無ければ何もしない) ので、取得時には空にしない。
- 同じ型の入口: `folder_history` の選択を使う経路をすべて列挙し、どれも上の削除で DB の位置へ落ちることを確かめる。
  少なくとも、フォルダの読み込みの履歴復元、BS / 親フォルダ / `select_after_load`、フォルダ履歴の戻る・進む
  (`FolderNavHistoryEntry` が自分で位置を持つか)、本棚の「続きから開く」、本の表示モード「開いたとき、ページを表示」
  の直接表示。別の位置の持ち主が見つかったら、実装を進める前に設計担当へ返す。
- detached viewer: リモートの取得時に全ての閲覧窓は閉じる (web-remote-plan §2.2)。`folder_history` はメインの
  一覧だけのもの (`main_folder_history_available`)。detached の述語・viewport 経路には触れない想定。触れる必要が
  出たら止めて設計担当へ返す (detached-rework-plan §2 の手続きが要る)。

### 3.3 スマホが位置を送る間隔 (2 点目)

- `READING_PROGRESS_INTERVAL_MS` を 30 秒から 5 秒にする。動画・音声の再生位置の報告 (再生中 5 秒ごと) と同じ
  間隔で、「突然の所有終了では最後の報告以後の最大 5 秒分が残らないことがある」という既存の割り切りに揃える。
  送り方 (最初は即時、その後は間隔ごとに最新 1 件、直列) と、読む画面を出るときの `flushReadingProgress` は変えない。
- 画面が隠れたとき (`visibilitychange` で hidden、`pagehide`) にも未送信の最新位置を 1 回送る。ページを閉じても
  届くように、動画の最終報告と同じく keepalive で送る。既存の送信の列 (`readingProgressWriteTail`) の順序を守る。
- 409 (PC が使用中) の扱いは変えない。位置の送信が操作権を取り返すことはない (今のコードを確かめてから、
  変わらないことをテストで固定する)。
- PC 側の書き込みは 1 件ずつ dedup され (`last_book_resume`)、読書履歴は同じ本 30 秒の間引きがあるので、
  5 秒間隔でも DB への書き込みは増えすぎない。

### 3.4 ページ一覧で続きの位置へ送る (3 点目)

原因が確定していないので、直す前に確かめる。

1. Web の実行時テスト (`crates/remote-web/web/app-runtime.test.mjs` の偽 DOM) で、`open_mode: "grid"` と
   `resume_page` (先頭行より下のページ) を持つ container 応答を開き、一覧の `scrollTop` がそのページの行を
   見せる位置になること、`state.gridIndex` がそのページであることを検査する。
   - このテストが落ちれば、その原因 (コード上の経路) を設計担当へ報告し、合意してから直す。
   - 通れば、偽 DOM では再現しない実ブラウザの要因 (layout の確定前の `clientHeight`、`ResizeObserver` の初回通知、
     画面の高さの変化など) が残る。推測で直さず、初回位置決めの telemetry を 1 件足す
     (resume_page の有無、一致した index、`gridIndex`、`focusIndex` 直後と 2 フレーム後の `scrollTop`・`clientHeight`・
     `maxScrollOffset`)。telemetry は既存の `enqueueTelemetry` の形に合わせ、remote-web-log.jsonl に残る。
     サブ PC での確認でこの記録を見て、原因を決める。
2. 選ばれた枠をタッチ端末で出すかは既存の仕様 (キーボードを使ったときだけ枠を出す) の変更になるので、今回は変えない。
   必要なら利用者に相談する (報告に書く)。

### 3.5 読書メーター (4 点目)

- Remote の記録でも、ローカルの `record_book_resume` と同じ規則でメーターの値 (読み順の何枚目 / 全体) を作って
  保存する。値は worker (`qualified_write_payload` → `ValidatedRemoteResume`) が、検証に使ったのと同じ本体の一覧
  (materialize 後) から作る。ブラウザの申告 (`page_number` / `page_count`) は使わない。
- 規則はローカルと 1 か所で共有する (`image_reading_position` と still image の数え方。本の構成・見開き・
  ページの種類の除外も含めて、ローカルで同じ本・同じページを記録したときと同じ値になること)。
  同じ値を作れない一覧 (ローカルで meter を作らない一覧) では従来どおり NULL。
- `book-resume-meter-plan.md` §6 の合意 (Remote は NULL) を改める。メーター列は既にあり、スキーマは変えない
  (リリース済みの列に値を入れるだけで、移行は不要)。IPC も変えない (値は core の中で作る)。

## 4. テスト

- 状態遷移 (App): リモートの記録 → 戻る → その本を開くと DB の位置が選ばれる。印の無い本・通常のフォルダの
  `folder_history` は残る。今の一覧がその本のときの戻りで、DB の位置が選ばれる。再取得で戻りが観測されない場合は
  消さず、次の戻りで消える。変換書庫・ZIP 内の本・PDF のように鍵が path と違う一覧でも同じ。
- handler-level: `persist_validated_remote_reading_progress` が resume のときだけ印を入れ、履歴だけ・拒否では入れない。
  メーターの値がローカルの `record_book_resume` と同じ (フォルダ・ZIP・PDF・本の構成あり)。
- Web: 5 秒間隔、hidden / pagehide での送信 (keepalive)、送信順、409 で取り返さないこと。3 点目の実行時テスト。
- 既存の関連テスト (remote_ipc の resume・progress、book_resume_meter、folder_history を使うテスト) を流す。
  lib 全件は統括が master への取り込み後に流す。

## 5. 文書の更新

- [web-remote-plan.md](web-remote-plan.md) §2.2 (戻ったときの契約にこの消し方を足す)、§12.10 (送る間隔と hidden での送信)。
- [book-resume-meter-plan.md](book-resume-meter-plan.md) §6 と [architecture-overview.md](architecture-overview.md) の
  book_resume の行 (「Remote は補助列 NULL」を改める)。
- マニュアル `tut-remote.html` は「帰宅後は続きから読めます」と書いており、今回それが正しくなる。文言の変更は要らない
  見込み (実装時に確かめる)。
- backlog §1.1084 に状態を足す。

## 6. 実装記録

(実装後に追記する)
