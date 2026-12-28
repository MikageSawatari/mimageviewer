# tags.db の世代バックアップを書き込みと非同期にする (§1.935)

状態: 設計 (2026-11-29)。正本のバックログは `docs/next-release-backlog.md` §1.935。

## 2 世代・1 日 1 回まで (§1.1374、v6.9、利用者決定 2026-12-28)

AI タグで `tags.db` が大きくなり、10 世代では場所を取りすぎる (利用者の PC で 1 つ約 1.6 GB・計 15.8 GB、統括が大きさを調べた)。
以下の本文の「bak1..bak10」は §1.935 の時点の記述で、`tags.db` の今の動きは次のとおり。

- 世代の数は呼ぶ側が渡す。`tags.db` は 2、`settings.db`・`collection.db` は 10 のまま。回す処理は `src/db_backup.rs` の 1 本。
- 最初の書き込みの claim の後、snapshot を固定する前に `tags.db.bak1` の更新日時を見る。24 時間以内なら、そのプロセスでは作らない。
  未来の日時・読めない・無い時は作る。
- 回す所 (手順 1〜3) は、世代の数によらず `bak10` まで回す。先に減らすと、`bak1` に置けなかった時に `bak2` を失う。
- 余りの `tags.db.bak3`〜`bak10` は、新しい snapshot を `bak1` に置き終え、`bak1` と `bak2` がそろっている時にだけ、
  名前を組み立てて 1 つずつ消す。途中の失敗で `bak2` が空いた時は、余りが唯一の古い控えなので、次にそろうまで残す。
  作れなかった時と作らなかった時は消さない。`tags.db.preupgrade-v*` と、似た名前のファイルには触らない。
- まれな失敗は割り切り (ログだけ)。消し残しは、次に控えを作れた時にまた消す。
- 割り切った点: 24 時間以内の `bak1` があると、そのプロセスの最初の書き込みの直前の状態は残らない。その書き込みの時点から見て 24 時間以内の `bak1` が代わりになる。

レビュー: 1 回目 (c82e27184) は Astra と agy がどちらも REVISE。途中の失敗で `bak2` や古い控えを失う道を、上の 2 項目で直した (dc9010836)。
Astra の再確認は、前の指摘の解消を認めたうえで、同じ名前のフォルダを控えに数える点を 1 件挙げた (REVISE)。
`exists()` を `is_file()` に替えて直し、この 1 語の変更は再レビューに出していない (担当がコードで確かめた)。

テスト: サブ PC で 2ba6cef1e の関連テスト 735 件がすべて成功 (新しい 9 件を含む、2026-12-28、`v69-tag-backup-3`)。
実機で控えが 2 つに減る所は未確認 (サブ PC2 に頼む)。

## 問題

`src/tags_db.rs` の `rotate_backups_once` は、プロセスで最初の tags.db への書き込みの直前に、
**書き込みと同じ接続で** `VACUUM INTO` (`backup_to`) を同期に実行し、そのあと
`src/db_backup.rs` の `rotate_generation_backups` で `bak1..bak10` を回す。
利用者の tags.db (約 228 MB) では、本棚への追加の DB 処理が `database_ms=5019` になり、その間に
次のフォルダへ移るとサイドカー復元の待ちのダイアログが約 3.5 秒出た (観測は利用者、ログは統括)。

利用者の方針: 「読み書きと非同期に可能であれば、空いているときに裏で作る」。

## 守る意味

今の世代バックアップの意味は「**このプロセスが tags.db を最初に書き換える前の状態**を bak1 に残す」
(新しい版のバグでデータが壊れても、起動前の状態へ戻れる)。非同期にしても、bak1 の中身は
「このプロセスの最初の書き込みより前」の状態でなければならない。完了の時刻は遅れてよい。

## 設計

### 1. 読み取りの snapshot を書き込みの前に固定し、コピーは worker でする

tags.db は WAL (`apply_pragmas`)。WAL では、読み取りの transaction が始まった時点の状態が
その transaction の間ずっと見え (snapshot)、ほかの接続の書き込みは止まらない。

最初の書き込みの直前 (今 `rotate_backups_once` を呼んでいる所) で、次だけを同期にする:

1. 同じ path を **別の読み取り専用の接続** で開く (`SQLITE_OPEN_READ_ONLY | NO_MUTEX`、busy_timeout は短く)。
2. `BEGIN DEFERRED` の後に schema を 1 行読み、**読み取りの transaction (= snapshot) を確定**させる。
   ここまでは数 ms (ファイルを開いて WAL の index を読むだけ)。
3. この接続 (transaction を開いたまま) を worker のスレッドへ move して、呼び出し元は書き込みを続ける。

worker は、開いている読み取りの transaction のまま、SQLite の online backup API
(`rusqlite::backup::Backup`、`step(-1)`) で temp のファイル (`tags.db.bak.tmp-snapshot`) へ全ページを
写す。backup API は、元の接続がすでに読み取りの transaction を持っていればそれを使い、自分では
閉じない (SQLite の `backup.c`、`bCloseTrans`)。そのため写る中身は手順 2 の snapshot、つまり
このプロセスの最初の書き込みより前の状態になる。写し終えたら `COMMIT` (読み取りを閉じる) して、
今の `rotate_generation_backups` と同じ順 (snapshot が揃ってから bak10 を消し、bak1..9 を回し、
temp を bak1 へ rename) で世代を回す。

- `VACUUM INTO` は transaction の中では実行できないので、snapshot を先に固定する形には使えない。
  backup API はページをそのまま写すので bak1 は圧縮されない (元の tags.db と同じ大きさ)。
  今の `VACUUM INTO` の bak は空きページを詰めているので、bak の大きさが少し増え得る
  (利用者の 10 世代 約 1.9 GB は世代数の問題で、この設計では世代数・容量の扱いを変えない)。
- worker は 1 回きりのスレッド (thread priority は低め)。新しい常駐 worker は作らない。
- 読み取りの transaction を開いている間は、checkpoint がその位置より先へ進めず WAL が伸びる
  (写す数秒の間だけ)。書き込みは止まらない。
- 「1 プロセス 1 回」の判定 (`mark_backup_needed_for_path`) は path ごとのまま。ただし今は HashSet へ
  insert した直後に mutex を放すので、接続 A が初回を取った後、A が snapshot を固定する前に、接続 B が
  「済み」として通って commit すると、B の変更が bak1 に入る (同期版にもある既存の競合)。
  **初回の claim と snapshot の固定 (手順 1〜2) を、registry の mutex を持ったまま 1 つの短い区間で行う**。
  B は A の固定が終わるまで mutex で待ち、その後「済み」を見て進む。新しい進捗の状態は作らない。
  固定に失敗しても claim は戻さない (このセッションのバックアップは無し、今の失敗時と同じ)。
- **保証の範囲**: 「最初の書き込みの前」は、今 `rotate_backups_once` を通る書き込みの経路に限る。
  改名の移行 (`src/rename_key_migration.rs`)・画像フォルダ変換の直接 SQL (`src/image_folder_zip_metadata.rs`)・
  `init_schema`・`sidecar_sync_upsert/clear` は今も判定を通らない (既存の抜け)。この項目では入口を
  増やさず、別項目として報告する。

#### 写し終わりの契約

`step(-1)` は `Ok(Done)` 以外に `Ok(Busy)` / `Ok(Locked)` / `Ok(More)` も返し得る。**`Done` を確かめてから**
`Backup` を drop し、写し先の接続を close し、読み取りの接続を `COMMIT` して閉じ、その後で世代を回す。
`Done` 以外は失敗としてログを出し、temp を消して回さない (再試行しない)。写し先は新しく開いた
既定の journal (DELETE) の接続で、通常の DB 用の pragma (WAL 化など) を当てない。元が WAL なので
写し先のヘッダーにも WAL の印が残り得るが、`Done` まで終われば全ページは main のファイルに入っている。
bak を単体のファイルとして開いて読めること、temp の横に -wal / -shm / -journal が残らないことをテストで確かめる。

#### メタデータの取り込み (import) との関係

import は tags.db の全接続を手放させてから `PRAGMA tags.journal_mode = DELETE` に切り替える
(`src/tag_write_worker.rs` の `release_db_requested` / `db_released`、`src/metadata_transfer.rs` の
`switch_tags_to_rollback_journal`)。バックアップの読み取りの接続が残っていると切り替えが失敗する
(最初の書き込みの直後に import するという、通常の操作で起こる退行)。**バックアップの worker も
「手放し終わった」の条件に含める**: 走っている worker があれば、import は worker が写し終えて
接続を閉じるまで待つ (取り消しはしない。import は利用者が明示に始める長い処理)。

- **所有者**: path ごとの registry (`mark_backup_needed_for_path` の mutex と同じもの) が「写している最中」
  (in-flight) を持つ。claim → snapshot の固定 → worker の spawn → in-flight の登録を、同じ mutex の区間で
  行う (隙間を作らない)。worker は、写し終え (成功でも失敗でも) すべての接続を閉じた後に、同じ mutex で
  in-flight を外す。バックアップはタグの writer 以外 (サイドカー・本への追加の worker・App の接続など) からも
  始まるので、追跡は TagsDb の外の共通の registry に置く。
- **待ちの順序**: import の静止の確認 (`App::quiesce_metadata_transfer_writers` 相当、`src/app.rs` の
  `release_tag_db_for_import` の分岐、毎フレーム呼ばれて `busy` を返す) で、既存の producer の静止を確かめた後、
  **`tag_write_handle` の有無を見る前に** in-flight を**ブロックせずに**確かめ、走っていれば `busy` を返す。
  in-flight が無くなってから、従来の接続の手放しの要求と 5 秒の期限を始める (写す時間は 5 秒の期限に数えない)。
  `tag_write_handle == None` の場合もこの確認を通す。
- UI スレッドでブロックして待たない。終了時にバックアップの worker を join しない。タグの writer の中で
  worker を join しない (writer は終了時に join されるので、終了がバックアップ待ちになる)。
- import の静止を確かめている間は、ほかの producer と writer が止まっているので、新しい最初の書き込み
  (= 新しいバックアップ) は始まらない (1 プロセス 1 回なので、一度済めば二度と始まらない)。

「空いているときに」について: 開始を起動直後や idle の時に置くと、「最初の書き込みより前の
snapshot」を保つために、書き込みと開始の順を調停する状態 (待ち・取り消し) が要る。最初の書き込みの
直前に snapshot だけ固定する形なら、その状態が要らず、書き込みのないセッションでは何も読まない。
コピー自体は裏で動くので、利用者の待ちは消える。採用: **最初の書き込みの直前に snapshot を固定、
コピーは即 worker**。

### 2. 失敗の扱い (まれな失敗は割り切り)

- 読み取り専用の接続が開けない・snapshot が確定しない: ログを出して、このセッションの
  バックアップは無しで書き込みを続ける (今の「rotate_backups failed (continuing with write)」と同じ)。
  再試行しない。
- worker のコピー・rename の失敗: ログだけ。temp が残れば、次の回の `rotate_generation_backups`
  の冒頭が消す (今と同じ)。
- **終了と重なったとき**: 終了は worker を待たない (通常の終了でも、写し終わっていない世代は保証しない)。
  worker が写している途中でプロセスが終われば、temp のファイル (と journal) が中途半端に残るだけで、
  bak1..bak10 は回る前の状態のまま (snapshot が揃うまで回さない順序は今と同じ)。残った temp は
  **次に世代を回すとき** (`rotate_generation_backups` の冒頭) に消える。回している途中で終われば、
  一部の世代の移動・欠番と完成済みの temp が残り得るが、今の同期版と同じ扱い。終了の処理には何も足さない。

### 3. 対象

- **tags.db**: 対象。
- **settings.db** (`src/settings_db.rs` の `rotate_backups`、`settings.rs` の `BACKUP_DONE_THIS_SESSION`):
  **今回は対象外 (同期のまま)**。利用者の手元で約 38 MB。設計レビューの指摘: settings.db は `with_db` の
  family lease が closure の終わりで外れ、復元・完全リセットの `quiesce_settings_family` が「全処理が終わった」と
  判断した後も読み取りの接続が worker に残ると、checkpoint・WAL/SHM の削除・DB の差し替えの前提が崩れる。
  lease は TLS を使う非 `Send` の型なので worker へ移せない。対象にするなら、接続の close と世代の公開までを
  family の排他の境界に含める設計が要るので、別項目にする。世代の回し方の正本 (`db_backup`) は両 DB で
  共有したままにする。
- collection.db (`src/collection_store/db.rs` の `rotate_collection_backup`): 数十 KB なので対象外。

### 4. 部品の置き場所

`src/db_backup.rs` に、「snapshot を固定した読み取り専用の接続」を受け取り、worker で写して
世代を回す関数を置く (既存の `rotate_generation_backups` の順序を共有し、写す方法だけを差し替える)。
tags.db (と settings.db) は「接続を開いて snapshot を固定する」所だけを持つ。

実装の対応:

- `tags_db::start_backup_once_for_path` と `pin_backup_snapshot` が claim・固定・spawn・登録を
  `TagBackupRegistry.paths` の同じ lock 内で行う。読み取り接続の busy timeout は 50 ms。
  registry は path ごとの `BackupState::{Done, InFlight}` を保持する。
- `db_backup::spawn_snapshot_backup` が `tags.db-backup` を作り、Windows では
  `THREAD_PRIORITY_BELOW_NORMAL` にする。`copy_pinned_snapshot` が `Done` と全接続の close を確かめ、
  共通の `rotate_generation_backups_with_snapshot` で世代を回す。中断した temp の sidecar もコピー前に除去する。
- import は `metadata_transfer_writers_busy_for_sidecar_restore` で外側の producer を先に判定し、
  残っている間は context の静止だけを進める。`App::quiesce_metadata_transfer_context_writers` は
  `backup_in_flight_for_path` の非 blocking 判定を、tag writer の有無・解放要求・期限より先に行う。
- 計測は `db_backup/start`・`end`（path、end に ms・bytes・outcome）。テストの停止点と完了待ちは
  `tags_db::backup_test_support`、step 結果の差し込みは `db_backup::SnapshotBackupTestHooks` に置く。

## テスト

- 書き込みの前に snapshot を固定し、worker が写し終える前に書き込みが commit されても、bak1 の中身は
  書き込みの前の状態であること (worker の開始をテスト用の合図で止めて確かめる)。
- 最初の書き込みが worker の完了を待たないこと。
- 2 回目以降の書き込みでは何もしないこと (今のテスト `tags.db.bak1` / `bak2` の検査を保つ)。
- snapshot が確定できないとき、書き込みは続き、bak は回らないこと。
- 途中で残った temp は次の回で消えること (既存)。
- 接続 A の claim と固定の間に接続 B が最初の書き込みを試みても、B の変更が bak1 に入らないこと
  (固定をテスト用の合図で止め、B が mutex で待つことを確かめる)。
- `Done` 以外が返ったときに世代を回さないこと。bak を単体で開いて読め、temp の横に -wal / -shm / -journal が残らないこと。
- worker が写している間に import の手放しを要求すると、worker が閉じるまで「手放し終わった」にならず、
  閉じた後に journal mode の切り替えが成功すること。
- タグの writer が無い経路 (`tag_write_handle == None`) から始まったバックアップでも、import が待つこと。
- 写すのを 5 秒より長く止めた状態で import を始めても、5 秒の期限で失敗しないこと (期限は in-flight が外れてから)。
- 写すのに失敗した後も in-flight が外れ、import の待ちが終わること。

## 設計レビュー

- 1 回目 (2026-11-29、独立レビュー gpt-6.1-sol / xhigh): 方式の核 (別の読み取り専用接続で snapshot を固定し、
  接続を worker へ move して backup API で写す) は妥当。P2 ×3 (import の接続の手放し、claim と固定の競合、
  settings.db の所有) と P3 (写し終わりの契約) を受け、上の各節に反映した。
- 2 回目 (同じ担当): 1 回目の指摘は解消。P2 ×2 (in-flight の所有者と import への公開、import の 5 秒の期限と
  終了時に待たないこととの順序) を受け、「メタデータの取り込みとの関係」に反映した。

## 検討したが採らなかった案

- 起動後の idle で作る: 最初の書き込みとの順の調停が要る (上の 1)。
- `VACUUM INTO` を別接続で worker から: snapshot の開始が worker の開始時刻になり、それより前に
  書き込みが commit されると「書き込みの前の世代」にならない。書き込みを worker の開始まで待たせれば
  意味は保てるが、待ちが増える。
- 世代数・容量を変える: 利用者に相談する事項。この設計では変えない。
