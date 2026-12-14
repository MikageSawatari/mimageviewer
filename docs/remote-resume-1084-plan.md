# §1.1084 リモートで読んだ位置を PC で使う — 設計

- 状態: 設計 5 版 (独立レビュー 1〜4 回目 ACCEPT_WITH_CHANGES を受けて、印を残さない形に組み直した。再レビュー前)。v6.3 に入れる (利用者決定 2026-12-14)。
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

- App に「このリモートセッション中にリモートが読んだ位置を記録した本」の集合を 1 つ持たせる (所有者は
  `remote_session_ui`)。要素は読んだ位置の鍵 (`BookResumeKey`)。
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
3. **今の一覧がその本** (メインの物理一覧で、`current_book_resume_key()` が集合に入っている): 今の一覧の上で、既存の
   解決 (`resolve_book_resume_for_container`、書き込み中の位置の fence を含む) で DB の位置のページを求め、
   その項目の名前で `ListCursorHint` を作る。戻りの再読み込みは、今の選択から作る `current_list_refresh_intent()` の
   代わりに、このカーソルを持つ `RefreshList` で行う (対象・ZIP の階層・検索の状態は `current_list_refresh_intent()` と
   同じものを使い、カーソルだけ差し替える)。名前で選ぶ更新のカーソルは、`folder_history` より優先される既存の
   仕組みなので、退場時の保存が古い位置を書いても使われない。スタックに畳まれた項目は、既存の名前による選択の
   引き継ぎ (`select_item_after_load` の member path) に従う。DB の位置が解決できない (行が無い・拒否) ときは、
   今までどおり今の選択で再読み込みする。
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
  使わない (ローカルと一致しない)。PC の一時的な絞り込み・詳細の並べ替えの表示とは一致させない
  (ローカルの meter も本の読み順で作るため。実装でローカル側の入力を確かめ、違えば設計担当へ返す)。
- `book-resume-meter-plan.md` §6 の合意 (Remote は NULL) を改める。メーター列は既にあり、スキーマは変えない
  (リリース済みの列に値を入れるだけで、移行は不要)。IPC も変えない (値は core の中で作る)。

## 4. テスト

- 状態遷移 (App): リモートの記録 → 戻る → その本を開くと DB の位置が選ばれる。もう一度出て入ると PC の
  `folder_history` の位置 (I2)。印の無い本・通常のフォルダの `folder_history` は残る。PC が戻った時点でその本の
  ページ一覧にいた場合、戻りの再読み込みで DB の位置が選ばれ、その後の再読み込みは PC の選択を保つ。DB の位置が
  解決できないときは今の選択のまま。BS・親フォルダの `select_after_load` と明示の選択が優先される。
  `restore_folder_cursor_on_revisit` が OFF の通常の一覧は先頭。再取得で戻りが観測されない場合は集合が残り、次の
  戻りで使われる。戻った後は集合が空。ZIP 内の本 (`ArchiveLevel`) で PC がその階層にいる場合、PDF、通常の画像
  フォルダ、ファイル名スタックのあるフォルダ (DB の位置が代表画像でない場合を含む) で同じ。変換書庫の root では
  挙動が変わらない。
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

(実装後に追記する)
