# §1.1084 リモートで読んだ位置を PC で使う — 設計

- 状態: 設計 5.1 版。独立レビュー 6 回目で ACCEPT (P1/P2 なし。P3 の文言 2 点は反映済み)。1〜5 回目は ACCEPT_WITH_CHANGES で、5 版で印を残さない形に組み直した。v6.3 に入れる (利用者決定 2026-12-14)。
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
| 4 | スマホで本を開いて閉じると、PC の本棚の読書メーターが消える (サブ PC2 と DB の写し、停止 7) | 修正前は Remote の記録がメーター用の 2 列を NULL で上書きしていた (`persist_validated_remote_reading_progress` が `persist_book_resume_key_with_identity(..., None, ...)` を呼んでいた)。当時は「Remote で読んだ本のメーターはローカルで読むまで消える」と合意していたが、現行は [book-resume-meter-plan.md §6](book-resume-meter-plan.md) の検証済み読み順による記録へ変更 | 修正前のコード読みで確定。合意済みの割り切りを改める (§5) |

## 1. 守る不変条件

- I1: リモートの操作権が PC へ戻った後、そのセッション中にリモートが読んだ位置を記録した本は、
  PC で次に開いたとき (ページ一覧の選択・Enter・続きから開く) DB の読んだ位置を使う。PC が戻った時点でその本の
  一覧にいた場合も、戻りの再読み込みで DB の位置を選ぶ。例外は §3.2 の「今回扱わない位置の持ち主」と変換書庫の root。
- I2: リモートが位置を記録していない本・通常のフォルダの、PC のプロセス内の位置 (スクロールと選択) は今までどおり保つ。
  PC だけで使っているときの挙動は変えない。
- I3: 位置の記録の書き手は本体の `book_resume_writer` 1 つのまま (web-remote-plan §2.1)。remote-web に DB writer を作らない。
- I4: IPC の wire と strict protocol 版 (v76) は変えない。Web の配信資産は変わる (asset token は自動で変わる)。

## 2. 設計の簡素化で検討したこと

CLAUDE.md「設計の簡素化」に従い、状態の組み合わせを減らす手を先に検討した。

- **印を残さず、操作権が戻る 1 か所で使い切る (5 版で採用)**。戻る経路は 2 つ (UI の poll が `control_returned` を
  見たとき、`DrainingRemote` の完了) あるが、どちらも `queue_local_display_after_remote_release` で 1 つの
  `pending_local_display` を作り、Local のときに `continue_remote_local_display` が 1 回だけ消費する。リモートが
  記録した本の集合はここで全部使い、空にする。使い方は 2 つだけ: (1) その本の `folder_history` を消す、(2) PC が今
  その本の一覧にいれば、既存の戻りの再読み込みに渡す「更新前のカーソル」を、今の選択ではなく DB の位置のページにする。
  どちらも既存の経路 (履歴が無ければ DB の位置を選ぶ読み込み / 名前で選ぶ更新のカーソル) に乗る。
- **印を残して、次の読み込みで使う (3・4 版、独立レビュー 2〜4 回目の指摘で不採用)**。一覧の読み込みの位置決めで
  印を使う形にすると、印が残っている間に、共通の位置決めを通らない一覧の採用 (ZIP 内の階層の軽量な移動、★固定の
  解除による物理一覧の直接復元、ファイル名スタックの二段階の採用、起動時の保存カーソル) を通るたびに、印の扱いを
  決める必要があった。レビューのたびに別の入口が見つかり、どれも「印が残っている」ことから生じる組み合わせだった。
  印の寿命を「リモートのセッション中から戻る時点まで」に限れば、戻った後の PC の操作とは組み合わさらない。
- **戻った時点で `folder_history` だけを消す (初版、独立レビュー 1 回目)**。PC が今その本の一覧にいる場合に、戻りの
  再読み込みが今の選択を引き継ぐ (と、退場時の保存が古い位置を書き戻す) ので足りなかった。5 版は (2) でこれを扱う。
- **戻ったら PC の `folder_history` を全部捨てる (不採用)**。通常のフォルダのスクロール位置まで消える。I2 に反し、
  リモートを使っただけで普段の一覧の位置が失われる (通常の使い方の退行)。
- **「新しいほうを使う」一般則にする (不採用)**。`folder_history` と読んだ位置の記録に順番を付けて新しいほうを
  使えば Remote 以外 (別ウィンドウで同じ本を読んだ場合など) も揃うが、PC だけで使うときの挙動が変わる。
  今回の範囲 (Remote) を超えるので入れない。
- **消した後は、既存の「再起動後の初回」と同じ経路で復元する (採用)**。`folder_history` にその本が無ければ、
  既存の `resume_page_for_container` が DB の位置を選ぶ。新しい復元経路を作らない。
- **切断のときにスマホの最後の位置を受け取ってから操作権を戻す (不採用)**。PC の「切断する」は常に即時解放する契約
  (web-remote-plan §2.2) で、スマホは眠っていることがあり、本体からスマホへ送る経路も無い。待つ状態と時間切れの
  組み合わせが増える。代わりに送る間隔を動画の再生位置の報告と同じ 5 秒にそろえ、画面を離れるときにも送る (§3.3)。

まれな失敗 (DB 書き込み失敗など) は既定の割り切り (ログ + 通知、既存どおり) で扱い、新しい回復処理を足さない。

## 3. 設計

### 3.1 リモートが記録した本の印 (App が 1 つ持つ)

- App に「このリモートセッション中にリモートが読んだ位置を記録した本」の対応表を 1 つ持たせる (所有者は
  `remote_session_ui`)。鍵は読んだ位置の鍵 (`BookResumeKey`)、値はその本についてリモートが最後に writer へ渡した
  位置 (`ReadingPosition`: raw index と `PageIdentity`。writer へ渡したものと同じ値。メーターの値は別の
  `ReadingMeterValue` で、ここには持たない)。以下「集合」と書くのは
  この対応表のこと。
- 値を持つ理由: writer は記録を受け付けた後に非同期で DB へ書くので、戻った時点で DB を読むと最後の位置がまだ
  書かれていないことがある (独立レビュー 5 回目)。リモートの所有中は PC が読書の操作による新しい位置を記録しない
  (閲覧窓は閉じ、新しい全画面表示は拒否し、本の構成の保存と構造の変更は取得の前に終わるか Remote と排他になる。
  独立レビュー 6 回目の確認) ので、リモートが最後に渡した値がその本の最新の位置である。名前の変更に伴う既存の
  位置の鍵の移し替えはリモートの所有中にも進み得るが、移し先に既にある位置を優先する (`DestinationWins`) ので、
  リモートの記録を古い位置で置き換えない。戻った時点ではこの値を使い、DB を読まない (UI スレッドの同期 I/O も増えない)。
- 入れるのは `persist_validated_remote_reading_progress` で resume を記録したときだけ (`validated.resume` が `Some`)。
  履歴だけの記録・拒否された記録では入れない。鍵は `ValidatedRemoteResume.key` (worker が検証したもの)。
- 読むのは §3.2 の消費点だけ。消費点で全部使い、空にする。ほかの場所は集合を見ない。
- 再取得で戻りが観測されなかった場合 (`coalesced_reacquire`、`pending_local_display` の失効) は空にしない。PC の表示は
  戻っていないので、次に戻ったときにまとめて使う (それまで集合を読む場所は無い)。

### 3.2 操作権が戻る時点で使い切る

`continue_remote_local_display` (戻った時点の唯一の消費点) で、表示の読み直し (`match pending.view`) より前に:

1. 集合を取り出して空にする。空なら何もしない (今までと同じ)。
2. **今の一覧でない本**: 鍵が `LegacyPath` の本について、`folder_history` の項目のうち
   `BookResumeKey::legacy(path).storage_key()` がその鍵と等しいものを消す。消した本は、次に開いたとき既存の規則
   (`folder_history` が無い → `!skip_folder_position` なら DB の位置) で開く。入るときの読み込みは仮の一覧の退場保存を
   しない (`enters_folder_list()`) ので、ファイル名スタックの二段階の採用でも古い位置は戻らない。
3. **今の一覧がその本** (メインの物理一覧で、`current_book_resume_key()` が集合に入っている): 今の一覧の上で、
   集合の値 (リモートが最後に渡した位置) を既存の `resolve_captured_book_resume` で解いてページを求め、
   その項目の名前で `ListCursorHint` を作る。戻りの再読み込みは、今の選択から作る `current_list_refresh_intent()` の
   代わりに、このカーソルを持つ `RefreshList` で行う (対象・ZIP の階層・検索の状態は `current_list_refresh_intent()` と
   同じものを使い、カーソルだけ差し替える)。名前で選ぶ更新のカーソルは、`folder_history` より優先される既存の
   仕組みなので、退場時の保存が古い位置を書いても使われない。位置が解決できない (拒否など) ときは、今までどおり
   今の選択で再読み込みする。今の一覧がファイル名スタックで集約されている場合は、代表画像も `GridItem::Stack` に
   なり `PageIdentity` の対象外なので、畳まれた画像も代表画像も解けない (実装担当の確認)。この場合も今の選択の
   まま再読み込みする。PC を起動し直した後の DB 復元でも同じく解けない既存の制限で、別の課題として報告する。
4. その後、今までどおり表示を読み直す。

- 鍵の対応:
  - `LegacyPath` (通常の ZIP・直接読む RAR の root、PDF・EPUB の論理文書パス、通常の画像フォルダ): `folder_history` の
    path と `legacy()` の鍵が一致する (独立レビュー 1 回目の確認)。
  - `ArchiveLevel` (ZIP 内の本): `folder_history` には ZIP 内の階層ごとの位置は無い (ZIP の path の項目は root の位置)。
    ZIP 内の階層の軽量な移動は PC だけのときも DB の位置を使わない (入るときは先頭、BS では戻った子)。したがって
    2 で消す対象は無く、3 (PC が今その階層にいる場合) だけが効く。軽量な移動に DB の位置を使わせるのはリモートに
    固有ではないので今回は扱わない。
  - **変換書庫 (RAR 等をキャッシュ ZIP で読む) の root は鍵が一致しない** (PC はキャッシュ ZIP の path、リモートは
    元書庫の path。`book_resume_key.rs` の `section1675_inner_resume_root_keys_unchanged` が明記する既存の分け方)。
    この場合 PC は今でもリモートが書いた行を読まない。鍵の統一はリリース済みの保存データの移行を伴うので今回の
    範囲に入れず、別の課題として報告する。今回の変更では変換書庫の挙動は変わらない。
- 今回扱わない位置の持ち主 (PC だけのときと同じ挙動のまま。退行ではない): ★固定 (snapshot) が保存した物理一覧の
  カーソル、起動時の保存カーソル (`RestoreList`、戻った時点で一覧が無いときの既定の起動先)、ZIP 内の階層の軽量な
  移動。これらは戻った後もリモート以前の位置を使う。
- 同じ型の入口の確認 (独立レビュー 1〜4 回目): 物理の本の `FolderNavHistoryEntry` / `PhysicalGridRestore` は
  ページの選択を持たない。本棚から開く本は共通の読み込みに入る。本の表示モード「開いたとき、ページを表示」の
  直接表示 (`BookOpenPosition::Saved`) は DB を別に解決するので、今も正しい。BS・親フォルダの `select_after_load`
  と明示の選択は今までどおり優先する。`restore_folder_cursor_on_revisit` が OFF の通常の一覧は、PC だけのときと
  同じく DB の位置を使わず先頭になる。
- detached viewer: リモートの取得時に全ての閲覧窓は閉じる (web-remote-plan §2.2)。`folder_history` と戻りの再読み込みは
  メインの一覧だけのもの。detached の述語・viewport 経路には触れない。触れる必要が出たら止めて設計担当へ返す
  (detached-rework-plan §2 の手続きが要る)。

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
  使わない (ローカルと一致しない)。
- 一致させる相手は「PC で一時的な絞り込み (検索・フィルタ) も詳細表示の並べ替えも無い状態で、同じ本の同じページを
  記録したときのローカルの値」。ローカルの meter は `current_reader_order` (`visible_indices`、条件により
  `details_order`) から作るので、PC の一時的な表示状態によって値が変わる (実装担当の確認)。リモートには PC の
  一時的な表示状態が無いので、リモートの値は本の読み順 (worker の検証の順) で作る。これはローカルで一時的な
  状態が無いときの値と同じになる。
- `book-resume-meter-plan.md` §6 の合意 (Remote は NULL) を改める。メーター列は既にあり、スキーマは変えない
  (リリース済みの列に値を入れるだけで、移行は不要)。IPC も変えない (値は core の中で作る)。

## 4. テスト

- 状態遷移 (App): リモートの記録 → 戻る → その本を開くと DB の位置が選ばれる。もう一度出て入ると PC の
  `folder_history` の位置 (I2)。印の無い本・通常のフォルダの `folder_history` は残る。PC が戻った時点でその本の
  ページ一覧にいた場合、戻りの再読み込みで DB の位置が選ばれ、その後の再読み込みは PC の選択を保つ。DB の位置が
  解決できないときは今の選択のまま。BS・親フォルダの `select_after_load` と明示の選択が優先される。
  `restore_folder_cursor_on_revisit` が OFF の通常の一覧は先頭。再取得で戻りが観測されない場合は集合が残り、次の
  戻りで使われる。戻った後は集合が空。ZIP 内の本 (`ArchiveLevel`) で PC がその階層にいる場合、PDF、通常の画像
  フォルダで同じ。今の一覧がファイル名スタックで集約されているときは今の選択のまま。変換書庫の root では挙動が変わらない。リモートの最後の記録が writer に受け付けられ、
  まだ DB に書かれていない状態で戻っても、その位置が選ばれる (DB を読まない)。
- handler-level: `persist_validated_remote_reading_progress` が resume のときだけ印を入れ、履歴だけ・拒否では入れない。
  メーターの値がローカルの `record_book_resume` と同じ (フォルダ・ZIP・PDF・本の構成あり、ページの種類の除外あり)。
  共有する helper は `ui_helpers.rs` の `image_reading_position` と `still_image_display_indices`。
- Web: 5 秒間隔、hidden / pagehide での送信 (keepalive、列を追い越さない)、送信順、409・expired 等で取り返さないこと、観測時と違うセッションでは送らないこと、新しいセッションでは同じページでも最初の 1 件を送ること、共通 fetch の回復・再送に入らないこと。3 点目: 記憶なしで `resume_page` (先頭行より下) を持つ Grid の container を開くと、その行が見える `scrollTop` になり `gridIndex` がそのページ。記憶ありで読む画面から戻ると今までどおり記憶の位置 (既存テスト)。
- 既存の関連テスト (remote_ipc の resume・progress、book_resume_meter、folder_history を使うテスト) を流す。
  lib 全件は統括が master への取り込み後に流す。

## 5. 文書の更新

- [web-remote-plan.md](web-remote-plan.md) §2.2 (戻ったときの契約に §3.2 を足す)、§12.10 (送る間隔と hidden での送信)。
- [book-resume-meter-plan.md](book-resume-meter-plan.md) §6 と [architecture-overview.md](architecture-overview.md) の
  book_resume の行 (「Remote は補助列 NULL」を改める)。
- マニュアル `tut-remote.html` は「帰宅後は続きから読めます」と書いており、今回それが正しくなる。文言の変更は要らない
  見込み (実装時に確かめる)。
- backlog §1.1084 に状態を足す。別の課題 (変換書庫の root の鍵の不一致、スタックに畳まれた画像の DB 復元、スマホの一覧の記憶が PC で読んだ後の位置より古い場合) は統括へ報告し、起票は統括が master で番号を取って行う。

## 6. 実装記録

2026-12-14: 実装済み (レビュー前)。実装の独立レビュー・Rust 検証は未実施。
利用者指定により、実装担当は Cargo (build/check/test/fmt/clippy を含む) を一切実行していない。
検証用バイナリの作成・起動も行っていない。コミットせず、`fix/remote-resume-1084` の作業ツリーに残す。

### 変更内容とファイル

| ファイル | 変更 |
| --- | --- |
| `src/remote_ipc/ui.rs` | `remote_session_ui` に writer 受付済みの最終 `ReadingPosition` map を追加。resume あり・writer 受付成功時だけ更新。有効な `continue_remote_local_display` の表示 reload 前で取り出して空にし、LegacyPath の該当履歴を除去。現在の物理本は捕捉位置をカーソルへ渡す。再取得で無効になった返却では消費しない。既存 Remote テストの meter 期待値も更新 |
| `src/app/startup_list_restore.rs` | 既存 `resolve_captured_book_resume` で解けたページの名前だけを、既存 `current_list_refresh_intent` の cursor へ設定。対象・ZIP prefix・検索状態はそのまま。解けない場合は既存の選択を保つ |
| `src/app.rs` | 既存の reload 入口・dispatch に intent を渡せる形を追加。別の reload 経路は作らない |
| `src/remote_ipc/container.rs`, `src/remote_ipc/session.rs` | worker の構成投影・種類除外後の読み順から meter を計算して `ValidatedRemoteResume` に載せる。Folder/ZIP は共有の still-image/ordinal helper、PDF は静止画だけの文書列と同じ ordinal helper を使う。ブラウザの申告値を meter に使わない |
| `src/app/book_resume_meter.rs` | 共通 writer 受付入口の dedup 記録を受付成功時だけ更新する。従来は拒否でも `last_book_resume` を更新するため、同じ拒否記録の次回呼出しが成功扱いになり得た。失敗を新たな回復・再試行の状態にはしない |
| `src/remote_ipc/ui/resume1084_tests.rs` | 返却・履歴・未書込位置・選択優先・再取得・ZIP 内階層・PDF・集約済み stack・handler と Folder meter の回帰テスト |
| `src/remote_ipc/resume1084_container_tests.rs` | ZIP/PDF/構成本の worker meter とローカル記録の比較。ZIP は種類除外・子階層行も含む |
| `src/app/tests.rs`, `src/app/tests/startup_restore.rs` | 初版で prepared-PDF fixture の test-only 可視性を広げたが、2026-12-15 のテスト修正で利用をやめ、元の可視性へ戻した |
| `src/app/book_resume_meter_tests.rs` | 既存 NULL 入口テストの、Remote も常に NULL とする古いコメントを修正 |
| `crates/remote-web/web/app.js` | 5 秒間隔。観測値・batch の session 束縛、session 変更時の未送信値破棄、送信直前の session 確認。進捗は共通 fetch の acquire/回復/再送を使わず、keepalive で既存 tail に直列投入。hidden/pagehide も同じ tail を flush。flush 完了時は自分が flush した reducer snapshot だけを reset し、新 session・新観測の batch を消さない。Grid は記憶がなければ resume の `gridIndex` を表示 |
| `crates/remote-web/web/command-core.mjs` | batch の既定間隔を 5 秒へ変更。記憶なしと記憶ありを区別する純粋 helper を追加 |
| `crates/remote-web/web/app-runtime.test.mjs`, `crates/remote-web/web/command-core.test.mjs` | 5 秒境界、hidden/pagehide の順序と keepalive、session 不一致破棄・新 session の同ページ初回送信、利用者操作ありでも 409/expired で acquire しないこと、Grid の行可視化・既存記憶の優先を検査。新たに通る focus 経路に必要な偽 DOM を補充 |
| `docs/web-remote-plan.md`, `docs/book-resume-meter-plan.md`, `docs/architecture-overview.md`, `docs/next-release-backlog.md`, 本書 | 返却契約・送信契約・meter の変更、実装状態と検証引継ぎ |
| `htdocs/mimageviewer/manual/grid.html`, `htdocs/mimageviewer/manual/tut-reading.html` | 「Remote 後は PC で読むまで meter が消える」という、今回偽になる説明を修正。`tut-remote.html` の「帰宅後は続きから」は維持 |

IPC wire / strict v76、DB スキーマ、detached の述語・viewport 経路は変更していない。

### Web 検証 (実装担当が実行)

最終のソースに対して次の指定コマンドを実行した (両方 exit 0)。

```text
node --experimental-test-isolation=none --test crates/remote-web/web/command-core.test.mjs
  tests 140 / pass 140 / fail 0 / cancelled 0 / skipped 0
node --experimental-test-isolation=none --test crates/remote-web/web/app-runtime.test.mjs
  tests 191 / pass 191 / fail 0 / cancelled 0 / skipped 0
```

`git diff --check` も成功。Rust のビルド・テスト・fmt は実装担当未実行であり、以下は追加したテスト名の一覧であって成功記録ではない。

### Rust 検証の引継ぎ

新規テストは計 18 件。nextest の絞り込みには `remote1084_` を使用できる。
正確なモジュール `remote_ipc::ui::resume1084_tests` の各テスト:

```text
remote1084_current_zip_inner_book_return_preserves_level_and_uses_remote_cursor
remote1084_current_pdf_return_uses_remote_cursor
remote1084_aggregated_stack_keeps_current_selection_for_representative_and_folded_page
remote1084_folder_meter_matches_local_without_temporary_filter_or_details_sort
remote1084_rejected_writer_record_is_not_deduplicated_as_accepted
remote1084_return_then_open_uses_db_once_and_pc_history_on_revisit
remote1084_current_folder_return_uses_captured_position_before_db_commit
remote1084_current_folder_return_uses_last_accepted_record_then_pc_reload_cursor
remote1084_unresolvable_capture_keeps_current_selection
remote1084_unmarked_book_and_ordinary_folder_keep_history
remote1084_parent_and_explicit_selection_win_over_return_cursor
remote1084_explicit_file_open_during_return_hydration_wins_over_remote_cursor
remote1084_revisit_restore_disabled_ordinary_list_starts_at_first_item
remote1084_coalesced_reacquire_keeps_positions_until_real_return
remote1084_handler_tracks_only_accepted_resume_and_exact_writer_value
```

正確なモジュール `remote_ipc::container::tests` の各テスト (`resume1084_container_tests.rs` を include):

```text
remote1084_zip_meter_matches_local_with_file_type_exclusions
remote1084_pdf_meter_matches_local_without_temporary_view_state
remote1084_composed_zip_and_pdf_meter_match_local_projection
```

既存テストで期待値を更新したもの (`remote_ipc::ui::tests`):

```text
remote_static_page_progress_is_the_next_pc_open_position
remote_inner_progress_saves_its_key_without_overwriting_root_resume_or_history_position
```

設計担当の共有 runner で上記と既存 Remote progress/resume、`continuation_tests`、
`book_resume_meter_tests`、履歴/選択/refresh 関連を検証する。ライブラリ全件は取り込み後に統括が行う。
メーター比較は PC の一時フィルタ・詳細ソートなしの条件で作成した。2026-12-15 のテスト修正後は、
PDF の返却テストも通常の分類・列挙で読み込む。既存の `RemotePdfTestBackend` を使うため、
共有 runner の `vendor/pdfium/bin` が必要 (テストプロセス内で PDFium を使い、製品の exe は起動しない)。

### 既存の制限として扱ったもの

- PC の一時検索・フィルタ・詳細ソートがあると local meter はその表示状態に従う。Remote とは同値を要求せず、
  一時状態のない本の読み順を一致条件とした (§3.5、設計担当の決定)。
- 現在の一覧が集約済み filename stack の場合、代表画像・畳まれた画像とも既存 resolver では解けない。
  現在の選択を保つテストへ変更し、resolver は拡張していない (§3.2、設計担当の決定)。
- 変換書庫 root の PC backing と Remote logical source の key 不一致、snapshot 保存カーソル、起動時
  `RestoreList`、ZIP 内の軽量階層移動は既存のまま。Remote map の寿命を返却時に終えるので、新しい位置 owner は残さない。
- Web の既存 GridViewportMemory は記憶がある場合に引き続き優先され、別途 PC で読み進めてもその記憶を更新しない。
- 非 current の通常フォルダは本 scope の FIFO fence がなく、履歴除去後の再入場では DB を直接読む。通常数ミリ秒の writer 書込より人の再入場が早いと旧位置・先頭になり得るが、まれな時間の重なりとして既定の割り切りで受容し、PC だけの全通常フォルダ open に待ちを足す fence は設けない。
- hidden/pagehide は先行 fetch と直列化し、その完了前にページが freeze/discard されれば最終値は送られない (keepalive は開始済み fetch だけを保護する)。進捗に sequence 番号がなく、並列送信では古い位置が新しい位置を上書きし得るため直列化を維持する。
- Remote 所有中にディスクへ追加されスマホで読まれたページは、reload 前の PC items で解けず現在の選択を保つ (`remote1084_unresolvable_capture_keeps_current_selection`)。
- 種類除外のある構成済み ZIP では local と Remote の raw index の基準列が異なる既存の挙動がある。
  同じページ identity を優先して解決し、今回要求する meter の同値とは分ける。数値の統一は行わない
  (2026-12-15 の実経路を使ったテスト準備の監査。下記の記録を参照)。

上記は今回の修正で既存機能を制限したものではない。追加の停止条件に該当する未解決事項はない。

### 2026-12-15: 共有 runner の失敗2件と前提の監査

設計担当から、コミット `10df2d011` に対する focused 検証が **276 passed / 2 failed** と報告された。
失敗は以下のテスト準備であり、実装担当が製品コードを変更する根拠となる不具合は見つかっていない。
今回の修正はテストと本記録のみ。実装担当は引き続き Cargo/build/test/fmt を実行しておらず、
修正後の Rust 結果は未確認。コミット・ブランチ変更・製品 exe の起動は行っていない。

| テスト (`remote_ipc::ui::resume1084_tests`、接頭辞 `remote1084_` を省略) | 修正と確認する前提 |
| --- | --- |
| `current_zip_inner_book_return_preserves_level_and_uses_remote_cursor` | `restore_prefix` / `zip_nav` / `start_loading_items` の直接設定を撤去。実際に ZIP root を開き、`activate_main_zipdir` の `List` 経路で `A/` に入る。取得前に ArchiveLevel `A` の key・現在パス・`A/` の ZipImage 2行を検査。返却 reload と次の通常 reload でも同じ key を検査。書庫にはデコード可能な JPEG を格納 |
| `current_pdf_return_uses_remote_cursor` | Physical preflight が無い入口へ `supply_prepared_pdf` を使っていた。注入をやめ、初回も返却 reload も既存の分類・PDF 列挙を完了させる。取得前と返却後に PDF の LegacyPath key・物理パス・PdfPage 0〜3の4行・非 fullscreen を検査。fixture と module の不要な `pub(crate)` を撤去 |
| `unresolvable_capture_keeps_current_selection` | 保存位置 map の identity 改変を撤去。PC が一覧を採用した後に4枚目をディスクへ追加し、Remote の worker がその実ページを検証・記録する。PC の採用済み一覧に4枚目が無いこと、map の raw index / identity、返却 reload 後に4枚目が追加されても PC の選択を保つことを検査 |
| `unmarked_book_and_ordinary_folder_keep_history` | `folder_history` への直接注入を撤去。各フォルダを実際に開き、カーソル移動して別フォルダへ出ることで履歴を作る。印の無い本・子フォルダだけの通常フォルダの実際の履歴 tuple が返却後も残ることを検査 |
| `revisit_restore_disabled_ordinary_list_starts_at_first_item` | 実際の退場で2枚目の履歴を作ってから復元設定を OFF にする。人工の履歴を使わず、Remote 返却後の再入場を検査 |
| `coalesced_reacquire_keeps_positions_until_real_return` | 実際の入退場で履歴を作る。次の本当の返却で map と履歴が消えることに加え、再入場で Remote の3枚目が選ばれることを検査 |
| その他の Folder / stack / 選択優先 / 未書込位置テスト | 共通 `open_folder` で物理パス・LegacyPath key・非 fullscreen を検査。PC のカーソル変更は `move_grid_cursor` の明示移動を使い、選択対象の存在と可視性を検査 |

共通の待機処理は PDF 列挙の poll と pending 判定を追加し、分類・履歴遷移・ZIP/PDF・sidecar・
構成・presentation permission・deferred reopen の終了まで既存の処理を進める。

`remote_ipc::container::tests` のメーター比較3件も監査した。raw items / `zip_nav` / 構成投影を App に直接
代入する準備を撤去し、保存済み構成 service を接続して通常の ZIP/PDF open・構成採用を完了させる。
実際の key、構成あり/なし、ページ identity の順序、全行の可視性、`current_reader_order` を検査してから
ローカルの記録と Remote worker の値を比較する。ZIP の画像もデコード可能な JPEG に変更した。

この照合で、テストにあった raw index 同値の追加前提も除去した。ローカルの構成あり ZIP は
`project_archive_composition` の除外前 source 列から canonical slot を持ち、Remote は検証した種類除外後の
materialize 列の slot を記録する既存の分け方である。この fixture の `p2.jpg` はローカル4 / Remote3になる。
`resolve_position` は identity を優先するので、同じページ identity を保ち、今回の一致契約である meter の
比較には影響しない。今回は変更せず、テストは meter / identity / key の同値を検査する。
writer に渡した raw index と map の同値は既存の handler テストが検査する。
製品の raw index の意味や保存値は変更していない。

handler の履歴のみ・拒否の payload、`select_after_load`、writer を止める fault injection は、検証対象の
入力または失敗条件そのものなので保持した。物理一覧の成立を代入で仮定する準備は残していない。

修正後は共有 runner で `test(remote1084_)` (同じ18件) を再検証する。実装担当が行ったのはソース照合と
`git diff --check` のみで、Rust 成功の記録ではない。Web のソース・テストは変更しておらず、今回の再実行は不要。

### 2026-12-15: 独立レビュー第1回の修正

設計担当から、共有 runner の `test(/remote1084_/)` **18/18 成功**と、book_resume / reading_progress /
startup_restore / folder_history / section1675 / section1335 等の関連集合成功が報告された。
設計担当が settle 2か所の `finish_page_identity_preparation_for_test` を除去した修正も含め、`c05488c7e` に記録済み。
これは設計担当の検証結果であり、実装担当は Cargo を実行していない。

第1回レビューへの対応として、`flushReadingProgress` は effect がない flush では batch の identity を変更しない。
これにより、送信列を待つ route flush の reset を、未送信値がない hidden/pagehide flush が失効させなくなる。
新しい観測・session 変更は引き続き別 snapshot を所有し、古い flush の完了で消さない。
hidden/pagehide の各回帰と、同じ session の新しい観測を保つ回帰を追加。前者2件が修正前に失敗することを確認し、
修正後は既存の session 変更テストを含む focused 4件が成功した。

文書の旧 NULL 方針はメーター計画 §1/§4.2/確認項目、Remote 計画の内部本と §12.10、README を更新。
過去の実装・検証記録は当時の仕様と明記して現行 §6 へ案内し、過去の成功結果は書き換えていない。
受容済みの通常フォルダの未 commit 再入場、直列 hidden/pagehide の配達限界と理由、追加ページの復帰時未解決も上記の制限へ追記した。

実装担当が実行した最終 Web テスト (両方 exit 0):

- `node --experimental-test-isolation=none --test crates/remote-web/web/app-runtime.test.mjs`: **194 passed / 0 failed**。
- `node --experimental-test-isolation=none --test crates/remote-web/web/command-core.test.mjs`: **140 passed / 0 failed**。

Rust コードは変更せず、Cargo/build/test/fmt、製品 exe の起動、コミット、ブランチ変更は行っていない。
