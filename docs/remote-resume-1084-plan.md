# §1.1084 リモートで読んだ位置を PC で使う — 設計

- 状態: 設計 4 版 (独立レビュー 1〜3 回目 ACCEPT_WITH_CHANGES を受けた改訂、再レビュー前)。v6.3 に入れる (利用者決定 2026-12-14)。
- 担当: 設計・検収 = ClaudeCode Opus 5.5、実装 = Codex gpt-6.1-sol / high、独立レビュー = 別の gpt-6.1-sol / xhigh。
- ブランチ: `fix/remote-resume-1084` (worktree `G:\home\mimageviewer-remote1084`)。
- 起票と観測: [next-release-backlog.md §1.1084](next-release-backlog.md)。観測はサブ PC2 の練習
  (2026-12-13、`C:\home\mimageviewer-subpc\promo-bj\results23\stop2`〜`stop7`)。

## 0. 扱う 4 点と、原因の確かさ

| # | 症状 (観測者) | 原因 | 確かさ |
| --- | --- | --- | --- |
| 1 | PC が同じ起動中に開いた本は、スマホで読んだ位置ではなく PC の前の位置で開く (サブ PC2、停止 4) | 一覧の読み込みの履歴復元が、プロセス内の `folder_history` を DB の読んだ位置より先に使う (`src/app.rs` の `history_state` → `!restored && history_state.is_none()` のときだけ `resume_page_for_container`)。さらに、操作権が戻ったときの再読み込み (`continue_remote_local_display` → `reload_current_folder_preserving_override`) は今の選択を引き継ぐので、PC がその本のページ一覧にいた場合もリモートの位置は使われない | コード読みで確定。観測と一致 |
| 2 | 最後にめくってから 30 秒以内に PC で切断すると、その間に読んだ位置が残らない (サブ PC2 のログ、停止 2) | Web は位置を「最初は即時、その後は 30 秒に 1 回」と読む画面を出るときにしか送らない (`READING_PROGRESS_INTERVAL_MS = 30_000`)。切断後の送信は 409 で断られる | コード読みで確定 |
| 3 | PC の本の表示モードがページ一覧のとき、スマホで開いた本のページ一覧が続きの位置へ送られない (サブ PC2、停止 6・7) | (a) 選ばれた枠はタッチ端末では出さない仕様 (`.grid-cursor-visible` はキーボード操作のときだけ) なので、「枠が無い」こと自体は仕様どおり。(b) 一覧が先頭のままなのは Web の `renderFolder` の初回位置決め: `resolveGridReturnViewport` (`command-core.mjs`) は記憶が無くても常にオブジェクト (`targetIndex: -1, scrollTop: 0`) を返すので、`if (returnViewport)` が常に真になり、`resume_page` から決めた `gridIndex` へ送る `else` の `focusIndex(gridIndex, false)` に入らない。2026-08-05 のコミット 3e40c5119 から (リリース済み) | (b) はコード読みと Web の実行時テストの偽 DOM での一時の検査 (設計担当、221 枚・`resume_page` = 96 枚目・`open_mode: "grid"` で `focusIndex` が呼ばれず `scrollTop` 0) で確定。実ブラウザでの観測はサブ PC2 の停止 6 (先頭 12 枚だけのサムネイル要求) と一致 |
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

- **位置を決める場所を 1 つにする (採用)**。どの位置で一覧を開くか (明示の選択 → 操作結果 → `select_after_load` →
  更新前の選択 → `folder_history` → DB の読んだ位置) は、一覧の読み込み (`start_loading_items_inner`) の 1 か所で
  決まる。リモートが書いた本の印をここで 1 回だけ使い、その本ではプロセス内の位置 (`folder_history` と更新前の選択)
  を使わずに DB の位置へ進む。印の鍵は、読み込む一覧そのものから作る (`current_book_resume_key()`)。
- **戻った時点で `folder_history` を消す (設計の初版、独立レビュー 1 回目の指摘で不採用)**。戻りの消費点
  (`continue_remote_local_display`) で消す案は、(1) `folder_history` は path が鍵なので、ZIP 内の本の鍵
  (`ArchiveLevel`) と対応を取るには保存時に鍵を残す必要があり、その保存は移動先の `zip_nav` が既に入った後に
  走る経路がある (退場する一覧の鍵を取り違える)、(2) 戻った後の再読み込みが退場時の保存で古い位置を
  `folder_history` へ書き戻す、の 2 つの順序の問題を持つ。読み込み時に到着する一覧の鍵で判断すれば、どちらも
  起きない (退場時の保存は今までどおり、読み込み時に印があればその保存を使わない)。
- **戻ったら PC の `folder_history` を全部捨てる (不採用)**。通常のフォルダのスクロール位置まで消える。I2 に反し、
  リモートを使っただけで普段の一覧の位置が失われる (通常の使い方の退行)。
- **「新しいほうを使う」一般則にする (不採用)**。`folder_history` と読んだ位置の記録に順番を付けて新しいほうを
  使えば Remote 以外 (別ウィンドウで同じ本を読んだ場合など) も揃うが、PC だけで使うときの挙動が変わる。
  今回の範囲 (Remote) を超えるので入れない。
- **印を使った後は、既存の「再起動後の初回」と同じ経路で復元する (採用)**。プロセス内の位置を使わなければ、
  既存の `resume_page_for_container` が DB の位置を選ぶ。新しい復元経路を作らない。戻った時点の処理も足さない
  (既存の再読み込みが、そのままこの判断を通る)。
- **切断のときにスマホの最後の位置を受け取ってから操作権を戻す (不採用)**。PC の「切断する」は常に即時解放する契約
  (web-remote-plan §2.2) で、スマホは眠っていることがあり、本体からスマホへ送る経路も無い。待つ状態と時間切れの
  組み合わせが増える。代わりに送る間隔を動画の再生位置の報告と同じ 5 秒にそろえ、画面を離れるときにも送る (§3.3)。

まれな失敗 (DB 書き込み失敗など) は既定の割り切り (ログ + 通知、既存どおり) で扱い、新しい回復処理を足さない。

## 3. 設計

### 3.1 リモートが記録した本の印 (App が 1 つ持つ)

- App に「リモートが読んだ位置を記録し、その後 PC のメインの一覧でまだ読み込んでいない本」の集合を 1 つ持たせる
  (所有者は `remote_session_ui`)。要素は読んだ位置の鍵の `storage_key()`。
- 入れるのは `persist_validated_remote_reading_progress` で resume を記録したときだけ (`validated.resume` が `Some`)。
  履歴だけの記録・拒否された記録では入れない。鍵は `ValidatedRemoteResume.key` (worker が検証したもの)。
- 取り出すのは §3.2 の読み込み時だけ。リモートの取得・返却では空にしない。
- 不変条件: 「鍵 K が集合にある ⇔ リモートが K の位置を書いた後、PC のメインの一覧が K の行を一度も採用していない」
  (共通の読み込みでも、ZIP 内の階層の軽量な移動でも、採用したら取り除く。§3.2)。
  K の `folder_history` (と更新前の選択) は、K を読み込んだときにしか作られないので、集合にある間の K の
  プロセス内の位置は、必ずリモートの記録より古い。
- 集合の大きさは、リモートで読んだ本の数で頭打ちになる (PC で開けば消える)。上限は設けない。

### 3.2 一覧の読み込みで印を使う

印を使う場所は 1 つ: メインの一覧の共通の位置決め (`resume_loading_items_after_sidecar` の履歴復元、
`main_folder_history_available()` が真のとき)。到着する一覧の `current_book_resume_key()` の `storage_key()` が
集合にあれば、そこで集合から取り除き (以下「印を使う」)、**その一覧について PC のプロセス内に残っている位置の記憶を
すべて捨てる**:

1. `folder_history[source_path]` を消す (この時点の `source_path` は到着する一覧のもの)。この読み込みの
   `history_state` も None にする。消すので、同じ開き方の後段 (下の 4) からも古い位置は見えない。
2. 読み込みの intent に入っている保存カーソルを取り除く。`RefreshList` は `take_hydration_refresh_cursor` を
   呼んで、取り出した結果を捨てる (呼ばずに済ませると後段の `finish_main_list_open` にカーソルが残る)。
   `RestoreList` / `ResumeList` のカーソルも同じ intent の上で None にする (`finish_main_list_open` が後から
   `select_after_load` に戻して上書きするのを防ぐ)。
3. 明示の選択 (`explicit_selection`)、操作結果、`select_after_load` (BS・親フォルダで戻った子を選ぶ等) は今までどおり
   優先する。これらはプロセス内の位置の記憶ではなく、その操作の意図であるため。
4. その後は既存の規則のまま: `!skip_folder_position` なら DB の位置 (`resume_page_for_container`)、
   `skip_folder_position` (設定 `restore_folder_cursor_on_revisit` (「フォルダ再訪時のカーソルを復元」) が OFF で、通常の一覧に入るとき) なら
   先頭。PC だけのときも、この設定が OFF の一覧では DB の位置を使わないので、リモートの印もこの設定を超えない。
   印は使い終わっている (この読み込みでプロセス内の記憶は新しくなった) ので、次に出て入るときは
   `folder_history` の位置に戻る (I2)。

- ファイル名スタックの二段階の採用 (仮の一覧の後に集約した一覧を採用する) では、印は仮の一覧の読み込みで使われ、
  1 で `folder_history` を消すので、集約した一覧の採用も古い位置を復活させない。集約した一覧の採用は共通の位置決めを
  もう一度通り、そこでは印も `folder_history` も無いので DB の位置 (または先頭) を選ぶ。これは **PC を起動し直した後に
  同じフォルダを開いたときと同じ挙動** になる。DB の位置の画像が集約先の代表画像でない (スタックに畳まれた) 場合に
  その画像を解決できないのは、起動し直した後にも起きる既存の挙動 (独立レビュー 3 回目の確認: DB 復元の
  `move_grid_cursor` は `stack_selection_target` を作らない) で、リモートに固有ではないので今回は直さない。
  別の課題として報告する。
- 戻った時点の処理は足さない。戻ったときの既存の再読み込み (`continue_remote_local_display` →
  `reload_current_folder_preserving_override`) も共通の位置決めを通るので、PC がその本のページ一覧にいた場合は
  DB の位置が選ばれる。退場時の保存 (`note_ordinary_folder_grid_position`) は変えない (再読み込みの退場保存が
  古い位置を書いても、1 で消す)。
- リモートの所有中に PC 側で今の一覧が自動で読み直された場合 (フォルダの監視など) も、同じ規則で印を使う。
  そのとき PC は操作されていないので、選択が動いても害はない。
- **ZIP 内の階層の軽量な移動** (`zip_nav_enter` / `zip_nav_back` → `install_zip_current_level`) は共通の位置決めを
  通らず、PC だけのときも DB の位置を使わない (入るときは先頭、BS で戻るときは戻った子の `ZipDir`)。DB の位置を
  使うようにするのはリモートに固有ではないので今回は触らない。ただし **印の失効は分ける**: この経路でメインの一覧が
  本 K の階層を採用したら、その時点で K の印を取り除く (DB の位置は使わない)。PC が K を表示した後は、PC の
  プロセス内の位置の方がリモートの記録より新しいため (印を残すと、その後の再読み込みで PC の新しい選択を捨ててしまう。
  独立レビュー 3 回目)。不変条件は「印がある ⇔ リモートが記録した後、メインの一覧が K の行を一度も採用していない」と
  読み替える。印を使う (DB の位置へ進む) のは共通の位置決めだけ、印を取り除くのはメインの一覧が K の行を採用する
  すべての入口、という分け方になる。
- 鍵が PC とリモートで一致する一覧 (独立レビュー 1 回目の確認): 通常の ZIP・直接読む RAR の root、PDF・EPUB
  (論理文書パス)、通常の画像フォルダ、ZIP 内の本 (同じ論理元・raw prefix の `ArchiveLevel`)。
- **変換書庫 (RAR 等をキャッシュ ZIP で読む) の root は鍵が一致しない** (PC はキャッシュ ZIP の path、リモートは
  元書庫の path。`book_resume_key.rs` の `section1675_inner_resume_root_keys_unchanged` が明記する既存の分け方)。
  この場合 PC は今でもリモートが書いた行を読まない。鍵の統一はリリース済みの保存データの移行を伴うので今回の範囲に
  入れず、別の課題として報告する。今回の変更では変換書庫の挙動は変わらない (印が一致しないだけ)。
- 同じ型の入口の確認 (独立レビュー 1・2 回目): 物理の本の `FolderNavHistoryEntry` / `PhysicalGridRestore` は
  ページの選択を持たない。本棚から開く本は共通の読み込みに入る。本の表示モード「開いたとき、ページを表示」の
  直接表示 (`BookOpenPosition::Saved`) は DB を別に解決するので、今も正しい。抽出した一覧 (extracted surface) は
  物理の本の読み込みとして数えず、印を使わない。pins の更新 (`CurrentViewRefresh::Pins`) で ZIP の階層を
  読み直す経路は今のカーソルを保つ既存の挙動のまま (印を使わない)。
- detached viewer: リモートの取得時に全ての閲覧窓は閉じる (web-remote-plan §2.2)。detached の読み込みは
  `main_folder_history_available()` が偽で、印を使わない。detached の述語・viewport 経路には触れない。
  触れる必要が出たら止めて設計担当へ返す (detached-rework-plan §2 の手続きが要る)。

### 3.3 スマホが位置を送る間隔 (2 点目)

- `READING_PROGRESS_INTERVAL_MS` を 30 秒から 5 秒にする。動画・音声の再生位置の報告 (再生中 5 秒ごと) と同じ
  間隔で、「突然の所有終了では最後の報告以後の最大 5 秒分が残らないことがある」という既存の割り切りに揃える。
  送り方 (最初は即時、その後は間隔ごとに最新 1 件、直列) と、読む画面を出るときの `flushReadingProgress` は変えない。
- 画面が隠れたとき (`visibilitychange` で hidden、`pagehide`) にも、未送信の最新位置を既存の直列の列
  (`readingProgressWriteTail`) へ 1 件入れる。列を追い越さない (読書位置には動画のような連番による逆順の排除が
  無いため)。位置の送信の fetch には keepalive を付け、始まった送信はページを閉じても届くようにする。先行する送信を
  待っている間にページが終わった場合は届かない。これは最善努力 (best effort) として扱い、保証の範囲は
  「通常に通信できている間は、最後にめくってから最大 5 秒分を失うことがある」とする。
- 位置の送信は、操作権を取り返さない。409 (PC が使用中) を含め、セッションが有効でないときの位置の送信は、
  再取得 (acquire) に進まずに失敗として記録するだけにする。今のコードで `expired` 等のときに共通 fetch が
  利用者の入力の有無で再取得する経路があるので (独立レビュー 1 回目)、位置の送信 (とくに hidden・pagehide の
  送信) がその経路に入らないことを確かめ、テストで固定する。送信はその時点のセッションで行い、新しいセッションを
  作らない。
- 位置は、観測したときのセッションに属する。セッション ID を送りまとめ (batch) の文脈の identity に含め、セッションが
  変わったら新しい文脈として扱う (旧セッションの未送信分は捨て、新しいセッションでは同じページでも最初の 1 件を送る。
  今の identity は本とページだけなので、含めないと新しいセッションの同じページが送られない。独立レビュー 3 回目)。
  Web は観測時の `remoteSessionId` を位置の値に記録し、送る時点の
  セッション ID がそれと違えば (再接続・別の端末に取られた後など) 送らずに捨てる。共通 fetch の回復・再送の経路
  (再取得してから送り直す等) にも位置の送信を通さない。理由: 待っている間に PC が同じ本を読み進め、その後スマホが
  再接続すると、古い位置が新しいセッションの権限で PC の位置を上書きしうる。
- PC 側の負荷: ページが変われば 5 秒に最大 1 回の書き込みになる (今は 30 秒に最大 1 回)。1 回ごとに worker が
  一覧を検証のため組み立て直し、`book_resume_writer` へ 1 件、読書履歴は同じ本 30 秒の間引き中も
  `update_book_progress` を 1 件送る。1 分あたり最大 12 回で、画像の配信よりずっと軽い。この見積もりは
  コード読みで、計測はしていない。

### 3.4 ページ一覧で続きの位置へ送る (3 点目)

- 初回位置決めを「記憶があればそれ、無ければ `gridIndex`」の 1 つの判断にする。`gridViewportMemory.recall()` が
  null のとき (その一覧を開いてから戻ってきたのではない) は、記憶からの復元をせず `focusIndex(gridIndex, false)` で
  `resume_page` の行を見せる。記憶があるとき (読む画面から一覧へ戻った等) は今までどおり記憶を使う。
- 判断は純粋関数の側に寄せる (例: `resolveGridReturnViewport` が記憶なしを区別できる戻り値を返す、または呼び出し側が
  recall の結果で分ける)。どちらにするかは実装で既存のテスト (`command-core.test.mjs`) への影響を見て決める。
- 選ばれた枠をタッチ端末で出すかは既存の仕様 (キーボードを使ったときだけ枠を出す) の変更になるので、今回は変えない。
  必要なら利用者に相談する (報告に書く)。
- 範囲の限界: スマホの記憶 (`GridViewportMemory`) は一覧ごとの LRU に残り、`recall` は消費せず、一覧を離れる
  ときにも保存される。したがって同じタブで一度開いた本の一覧を開き直すと、修正後も記憶の位置が使われ、
  `resume_page` は使われない。記憶が DB の位置より古くなるのは、そのタブが開いた後に PC で同じ本を読み進めた
  場合 (鏡の場合) で、今回の範囲に入れない。宣伝動画の流れ (スマホで初めて開く) は修正で直る。必要なら別の課題にする。

### 3.5 読書メーター (4 点目)

- Remote の記録でも、ローカルの `record_book_resume` と同じ規則でメーターの値 (読み順の何枚目 / 全体) を作って
  保存する。値は worker (`qualified_write_payload` → `ValidatedRemoteResume`) が、検証に使ったのと同じ本体の一覧
  (materialize 後) から作る。ブラウザの申告 (`page_number` / `page_count`) は使わない。
- 規則はローカルと 1 か所で共有する (`image_reading_position` と still image の数え方。本の構成・見開き・
  ページの種類の除外も含めて、ローカルで同じ本・同じページを記録したときと同じ値になること)。
  同じ値を作れない一覧 (ローカルで meter を作らない一覧) では従来どおり NULL。
- worker の検証には既に、フォルダの静止画の順、ZIP の構成の投影後の順、PDF の投影後の位置の計算がある
  (`container.rs` の検証経路)。その入力 (同じ可視性の方針・読み順・投影後の列) に共有の helper を適用し、
  投影後の ordinal / total を内部の `ValidatedRemoteResume` に載せる。`raw_index + 1` や materialize 直後の全行数は
  使わない (ローカルと一致しない)。PC の一時的な絞り込み・詳細の並べ替えの表示とは一致させない
  (ローカルの meter も本の読み順で作るため。実装でローカル側の入力を確かめ、違えば設計担当へ返す)。
- `book-resume-meter-plan.md` §6 の合意 (Remote は NULL) を改める。メーター列は既にあり、スキーマは変えない
  (リリース済みの列に値を入れるだけで、移行は不要)。IPC も変えない (値は core の中で作る)。

## 4. テスト

- 状態遷移 (App): リモートの記録 → 戻る → その本を開くと DB の位置が選ばれ、印が消える。もう一度出て入ると、
  今度は PC の `folder_history` の位置 (I2)。印の無い本・通常のフォルダの `folder_history` は使われる。
  PC が戻った時点でその本のページ一覧にいた場合、戻りの再読み込みで DB の位置が選ばれる (更新前の選択を使わない)。
  BS・親フォルダの `select_after_load` と明示の選択は印があっても優先される。再取得で戻りが観測されない場合も、
  印は残って次の読み込みで使われる。ZIP 内の本 (`ArchiveLevel`)・PDF・通常の画像フォルダで同じ。変換書庫の root では
  挙動が変わらない。detached の読み込みは印を消さない。`RestoreList` / `ResumeList` の保存カーソルが印のある本で
  DB の位置を上書きしない。`restore_folder_cursor_on_revisit` が OFF の通常の一覧では先頭のまま (印は使われる)。ファイル名
  スタックの二段階の採用で古い位置が戻らない (集約後は起動し直した後と同じ)。ZIP 内の階層の軽量な移動で K を
  表示した後は印が消え、その後の再読み込みは PC の選択を保つ。
- handler-level: `persist_validated_remote_reading_progress` が resume のときだけ印を入れ、履歴だけ・拒否では入れない。
  メーターの値がローカルの `record_book_resume` と同じ (フォルダ・ZIP・PDF・本の構成あり、ページの種類の除外あり)。
  共有する helper は `ui_helpers.rs` の `image_reading_position` と `still_image_display_indices`。
- Web: 5 秒間隔、hidden / pagehide での送信 (keepalive、列を追い越さない)、送信順、409・expired 等で取り返さないこと、観測時と違うセッションでは送らないこと、新しいセッションでは同じページでも最初の 1 件を送ること、共通 fetch の回復・再送に入らないこと。3 点目: 記憶なしで `resume_page` (先頭行より下) を持つ Grid の container を開くと、その行が見える `scrollTop` になり `gridIndex` がそのページ。記憶ありで読む画面から戻ると今までどおり記憶の位置 (既存テスト)。
- 既存の関連テスト (remote_ipc の resume・progress、book_resume_meter、folder_history を使うテスト) を流す。
  lib 全件は統括が master への取り込み後に流す。

## 5. 文書の更新

- [web-remote-plan.md](web-remote-plan.md) §2.2 (戻ったときの契約にこの消し方を足す)、§12.10 (送る間隔と hidden での送信)。
- [book-resume-meter-plan.md](book-resume-meter-plan.md) §6 と [architecture-overview.md](architecture-overview.md) の
  book_resume の行 (「Remote は補助列 NULL」を改める)。
- マニュアル `tut-remote.html` は「帰宅後は続きから読めます」と書いており、今回それが正しくなる。文言の変更は要らない
  見込み (実装時に確かめる)。
- backlog §1.1084 に状態を足す。別の課題 (変換書庫の root の鍵の不一致、スタックに畳まれた画像の DB 復元、スマホの一覧の記憶が PC で読んだ後の位置より古い場合) は統括へ報告し、起票は統括が master で番号を取って行う。

## 6. 実装記録

(実装後に追記する)
