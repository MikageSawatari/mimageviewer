# ★固定の移動の次のフォルダを worker で読む (§1.913)

状態: 設計 r3 確定 (2026-11-29、設計レビュー r3 で ACCEPT、§7.1〜§7.3)。担当: 設計・検収 = ClaudeCode Opus 5.5 (pin-move-913)、実装 = Codex GPT-6.1 Sol / high、
独立レビュー = GPT-6.1 Sol / xhigh。ブランチ `pin-move-913` (master `ea64d5145` から)。
コードの記述は master `ea64d5145` の読み取り。本担当は実行時の挙動を観測していない (UI の停止は §1.853 と同じ形のコード読み)。

まれな失敗 (走査の I/O エラー・worker の異常終了) は既定の割り切り (ログ + 通知)。再試行・回復の仕組みは足さない。

## 1. 今の作り (同期の経路)

★固定 (snapshot) の移動は、次の entry の物理フォルダを UI スレッドで走査する。走査点は 3 か所
(どれも `DirectoryScanRoute::UiThread(UiThreadScanReason::SnapshotLeafOpen)`、§1.853 §6.3 の 4 の理由付きの例外):

| 区分 | 入口 | 走査する場所 | 読込の後 |
| --- | --- | --- | --- |
| S1 | 全画面の Ctrl+↑↓・Ctrl+PageUp/Down (`ui_fullscreen.rs` 47015・47168 → `snapshot_navigate`) | `snapshot_load_and_open` (`snapshot_ops.rs` 2230) | 対象の葉 (無ければ最初の playable) で全画面を開き直す |
| S2 | 全画面のスライドショーの自動送り (`try_start_slideshow_next_folder` 45935 → `snapshot_advance_for_slideshow`) | 同上 | 同上 + スライドショーを再開 |
| S3 | 一覧の Ctrl+↑↓・Ctrl+PageUp/Down・ゲームパッド (`app.rs` 62457〜62565、`ui_main.rs` 18439、`gamepad_input.rs` 8668・8723・10434 → `snapshot_navigate_grid_inner`) で次が葉 | 同上 (`snapshot_open_entry` 経由、ctx なし) | 対象の葉で全画面を開く |
| S4 | 同上で次が Folder entry | `snapshot_navigate_grid_inner` (2985) | 一覧のまま (全画面は開かない) |

`snapshot_load_and_open` は、全画面なら先に `close_fullscreen_content` し、`snapshot_internal_nav = true` で
`load_folder_with_scan_route` を呼び、同じフレームで `self.items` から対象を探して `open_fullscreen` する。
ZIP/PDF の entry は既に非同期 (列挙の待ち → `fs_nav_after_pdf_enumerate` の `DeferredFsReopen`、`DeferredFsTarget::Preferred`)。
同期を前提にしている点: `snapshot_open_entry_release_lock_if_direct` (2782) は「`items_generation` が進まず
`fs_nav_after_pdf_enumerate` も無い = 直接開いた」とみなして全画面の nav lock を解く。

対象外 (走査が UI に無い): ZIP/PDF/ZipImage/PdfPage の entry、変換キャッシュの ZIP (`finish_snapshot_archive_cache_open`、
実装担当は `try_archive_cache_lookup` が実フォルダを返さないことを確かめる。返すなら S1〜S4 と同じ扱いにする)、
現在の items に対象がある直接 open。main 以外の context (detached・投影中の別 context) は凍結の決まりにより同期のまま。

## 2. 設計: snapshot の続きを 1 つの型で運ぶ

§1.853 の「同期走査点で同じ呼び出しを遅らせる」(DirectNavigation) には乗せない。理由: (a) 受付の後始末
(§6.3 の 5: 全画面の DFS holdover の `Superseded` 終了など) が snapshot の待ちの holdover を終えてしまう、
(b) 読込の後の続き (対象の葉・最初の playable・スライドショー) は呼び出しの外にある、(c) `snapshot_internal_nav` は
App の flag で、遅らせた呼び出しには残らない。類似画像の `RequiredFullscreenTarget` は §1.853 §6.2 の 4 点で違う。

そこで **走査の手前 (`snapshot_load_and_open` と S4) で worker に出し、完了で今と同じ本体を `pre_scan = Some(scan)` で
走らせる**。続きの持ち主は既存の 1 枠 `folder_pane_open_pending` の新しい目的 1 つ:

```rust
FolderOpenScanPurpose::SnapshotEntryOpen(Box<SnapshotEntryOpenContinuation>)

struct SnapshotEntryOpenContinuation {
    source: SnapshotArchiveSourceProof,    // 既存: generation_id + entry の key/kind/target。葉の target もここから導く
    move_kind: SnapshotEntryMove,
}

enum SnapshotEntryMove {
    /// S1/S2: 全画面のまま待ち、採用で全画面を開き直す。request_id は待ちの sequence の鍵 (3)。
    Fullscreen { request_id: u64, resume_slideshow: bool, history_trigger: HistoryTrigger },
    /// S3: 一覧で待ち、採用で対象の葉の全画面を開く。
    GridToLeaf { history_trigger: HistoryTrigger },
    /// S4: 一覧で待ち、採用で一覧を替えるだけ。
    GridOnly,
}
```

r2 (設計レビュー r1 の提案): 起点と読込の後の扱いは 1 つの enum にまとめ、`request_id` は全画面の待ちだけが持つ。
葉の target は `source` の kind/target から導き、別に持たない (container の entry は最初の playable)。

1. **判定の位置と述語**: 走査に出すのは、main の context (`main_folder_history_available()` かつ
   `!navigation_scope.is_detached_physical()`) で、行き先が物理フォルダの entry (Image/Video/Audio の葉の親、Folder entry)
   のときだけ。判定は entry の kind で行い、UI で `is_dir` 等の I/O をしない。それ以外 (ZIP/PDF・main 以外) は今のまま。
2. **受付**: `start_folder_open_scan…` に新しい目的で出す。既存の `RequiredFullscreenTarget` と同じく、main の受付の後始末
   (`retire_replaced_main_list_requests_with_startup_intent(Some(Pane), …)`、bookmark の取消) と `MainListNavigation` の
   捕捉の対象にする (後勝ちの照合に使う)。全画面の持ち物 (全画面は閉じない・items は変えない) は採用まで触らない。
   受付で `close_fullscreen_content` を呼ばない。
   r2 (設計レビュー r1 P2-2): 走査の受付は結果を型で返す (例: `FolderOpenScanAdmission::{Accepted, Refused}`。
   今の `start_folder_open_scan_with_restore_and_navigation_at_stage` は document modal で pending を作らずに戻る)。
   **受け付けられた要求にだけ** 3 の sequence を作る。拒否されたときは、呼び出し元が先に取った holdover・lock
   (S2 の `capture_fs_nav_holdover`、S1 の今の `accept_snapshot_navigation`) を解き、全画面のまま今のページで入力を戻す
   (今の `snapshot_open_entry_release_lock_if_direct` の「直接 open / 失敗」と同じ解放)。拒否はまれな失敗ではなく
   通常の受付の結果なので、構造で扱う。r3 (設計レビュー r2 P2-2): S2 の拒否では、既存の `schedule_next_slideshow_from_now()`
   で次の送りの時刻を置き直す (置き直さないと期限を過ぎたまま毎フレーム受付と拒否を繰り返す)。スライドショーは止めず、
   次の時刻に再び試みる (拒否の理由は modal なので、modal が閉じれば進む)。
3. **全画面の待ち (S1/S2)**: 今の Ctrl+↑↓ の待ちと同じ見え方 (前の表示単位を出したまま、ページ送り・ジャンプは止める、
   読み込み中の表示は出さない) にする。新しい止めは作らず、既存の FolderItems の sequence と `fs_nav_is_locked()` を使う。
   ただし sequence を要求の持ち物にするため、**C5 と同じく鍵付きの目的** (`FsNavigationPurpose::SnapshotEntry { request_id }`)
   で、**worker を出した後に**始める (受付の後始末で自分の holdover を終えないため。S2 で呼び出し元が先に取った
   `capture_fs_nav_holdover` の表示単位は previous として引き継ぐ)。描画・入力の止めは Ordinary と同じに扱う。
   r2 (設計レビュー r1 P2-1): **lock の解除は Ordinary と同じにしない**。待ちの間の `items_generation` は移動元のもので、
   移動元の PDF の検証 (`poll_pdf_enumerate` の `CommittedVerification`、ページ数の不一致で一覧を作り直す `app.rs` 44672) が
   先に終わると世代が進み、`poll_fs_nav_lock` が移動先の準備と取り違えて lock を解く。そこで:
   - `poll_fs_nav_lock` の早期 return (今は Smart と CloseReturn、`ui_fullscreen.rs` 15397) に SnapshotEntry の待ちを足す。
     この sequence を Ordinary へ移せるのは、その要求の採用 (5) だけ。
   - 移動元の PDF の検証の保留条件 (`app.rs` 44747、今は staged の移動・分類・document modal) に、main の
     SnapshotEntryOpen の待ちを足す。待ちの間に移動元の一覧を作り直さないので、`MainListSourceProof::Row` も失効しない。
     採用で移動元の一覧が替われば検証は既存の扱いで退役し、採用されずに終われば保留が解けて検証が進む。
     r3 (設計レビュー r2 P2-1): 保留の条件は「main の `folder_pane_open_pending` が、移動元の一覧を出したまま採用を待つ要求」
     とし、SnapshotEntryOpen と C5 の閉じ戻り (`FolderOpenScanPurpose::closes_main_fullscreen()`) の両方を含める
     (述語 1 つ。例: `main_pane_scan_holds_source_view()`)。★固定の移動の待ちから全画面を閉じて C5 の閉じ戻りへ替わっても、
     同じ 1 枠の後続が保留を引き継ぐので、検証が先に一覧を作り直して C5 の `Row` の proof を失効させない。C5 単独でも
     同じ形の経路がある (既存) ので、一緒に直る。新しい保存状態は作らない。
   - 実装担当は `FsNavigationPurpose` の match を列挙し、CloseReturn・Smart を待ちとして扱っている所 (password の suspend
     `ui_fullscreen.rs` 15245 等) のうち SnapshotEntry にも要る所と要らない所を分けて記録する。
   S2 の呼び出しには ctx を渡す (今の `snapshot_advance_for_slideshow` は ctx なし)。
   `snapshot_open_entry_release_lock_if_direct` は、この要求を出したときは lock を解かない。
4. **完了の回収**: 既存の poll 点を使う。main の通常の末尾 (`post_render_main_navigation` → `resolve_main_folder_open_ready`)、
   全画面の early-return の seam (`poll_main_embedded_required_fullscreen_folder_open` の条件に足す)、native の背景
   (`update_phases.rs` の同じ seam)。実装担当は、main の全画面の各描画面 (専用 still の viewport・embedded・native) で
   この要求が毎フレーム回収されることを確かめる。detached の poll (`poll_detached_physical_folder_open`) へは来ない
   (main だけで出すため。来たら拒否してログ)。
5. **採用**: 次をすべて満たすとき、今の `snapshot_load_and_open` の本体 (全画面なら `close_fullscreen_content` →
   `snapshot_internal_nav = true` で読込 → `rebuild_visible_indices` → 対象の葉・最初の playable で `open_fullscreen`) を
   `pre_scan = Some(scan)` で同じ順に走らせる。S4 は読込と `rebuild_visible_indices` まで。
   - `document_open_modal_admission_blocked()` が偽 (§1.853 §6.3 の 3 と同じ)
   - `MainListNavigation` が current (新しい main の移動があれば負ける)
   - `source.is_current(app)` (★固定の解除・作り直し・entry の消失で捨てる)
   - `move_kind` が Fullscreen なら main の全画面が今も開いていて、鍵付きの sequence が自分のもの
   - 走査の `FolderScanPolicy` が今の設定と一致 (違えば DirectNavigation と同じく同じ要求のまま走査し直す、`rescans` を数える)
   採用の直前に、鍵付きの sequence を Ordinary の FolderItems に戻す (accepted_generation は今の値)。以降の lock の解除は
   今の同期の経路と同じ (`poll_fs_nav_lock` の gen-check)。本体は今の関数を `pre_scan` を受け取る形に分けて共有し、
   同期の経路 (main 以外) と完了の経路で同じものを使う (同じ意味を 2 か所に書かない)。
   - スライドショーの再開は `resume_slideshow` かつ**採用の時点でもスライドショーが再生中**のときだけ (待ちの間に利用者が
     止めたら再開しない)。待ちの間の自動送りは今の `try_start_slideshow_next_folder` の lock 判定で二重に出ない。
6. **採用以外の終端** (走査の失敗・`Disconnected`・他の要求による置き換え・`cancel_folder_pane_open`・5 の照合で捨てる):
   全画面なら鍵付きの sequence を `Superseded` で終え、全画面のまま今のページで入力が戻る。sequence の終わりは
   `finish_folder_open_scan_purpose` の 1 か所 (C5 と同じ)。走査の失敗は今の同期の失敗と同じ通知
   (「フォルダを読み取れませんでした」) とログ。スライドショー中の失敗はスライドショーを止める (次の送りで同じ失敗を繰り返さない。
   まれな失敗の割り切り)。一覧 (S3/S4) の終端は何も変えない。
7. **全画面を閉じたとき**: 利用者の閉じる操作の受付 (`finish_fullscreen_navigation_for_true_close`) で、この要求も退役させる
   (`cancel_required_fullscreen_folder_open` と同じ所)。このときの sequence の終わりは、続く `ViewerExited` の終了に任せ、
   退役の側で `Superseded` を先に出さない (先に出すと `ViewerExited` が持ち主なしになり、情報パネルの終了処理
   `fs_info_panel.on_fullscreen_exit` が飛ぶ。`finish_fs_navigation_sequence` の `had_navigation_owner`)。
   r2 (設計レビュー r1 P3): 情報パネルの終了処理は content の teardown でも冪等に呼ばれるので、回数の一本化はこの項目では
   扱わない。検査するのは「要求の終端が `ViewerExited` であること」と「固定した情報パネルが次の全画面へ持ち越されないこと」。
   main focus guard (Alt+Tab 等で全画面が閉じる) も同じ受付を通るので
   同じ扱い。guard の keep の条件は広げない (§6.19 の決定どおり、Ctrl+↑↓ の待ちには広げない)。
8. **一覧の待ち (S3/S4)**: `direct_navigation_scan_pending()` を、`move_kind` が GridToLeaf・GridOnly のこの要求でも真にする。一覧の項目入力は
   §1.805 / §1.853 §6.1 の「場所の移動待ち」と同じに止まり (待ちの間に押したキーは新しい一覧へ渡らない)、500 ms を超えたら
   「移動先を読み込み中…」。移動の入力 (ツリー・お気に入り・アドレス欄・戻る) は後勝ち。新しい止め・述語は作らない。
   Fullscreen の要求では偽のまま (全画面の待ちは 3 の lock で止まる)。
9. **Focus**: この変更では ROOT への `ViewportCommand::Focus` を新しく出さない。今の同期の経路が同じフレームで出していた
   Focus (全画面の close → open の中にあれば) は、採用のフレームで同じ順に出る。実装担当は `close_fullscreen_content` から
   `open_fullscreen` までの間に ROOT への Focus・`activate_main_window` が出るかを確かめ、待ちの間 (受付のフレーム) に
   出るものが無いことをテストで押さえる (§1.853 B5: 全画面のまま待つ間に ROOT へ Focus が出ると main focus guard が全画面を閉じる)。
10. **`UiThreadScanReason::SnapshotLeafOpen` を撤去する**。main では snapshot の読込は必ず `pre_scan` を持つか ZIP/PDF なので
    走査点に届かない。main 以外は経路の型にかかわらず同期。走査点に main の snapshot の読込が `pre_scan` 無しで届いたら
    (判定 1 の漏れ) debug_assert で止める。

## 3. 状態の組み合わせを減らす検討

- 採用: 持ち主は既存の 1 枠 `folder_pane_open_pending` の目的 1 つ。新しい App の flag・保留を作らない。別の pane の走査・
  類似画像・C5 と同じ枠なので、互いに後勝ちで置き換わる (同時に 2 つの待ちを持たない)。
- 採用: 全画面の待ちは既存の Ctrl+↑↓ の待ち (FolderItems の sequence と lock) に乗せる。止めの面ごとの新しい判定を作らない。
- 採用: 一覧の待ちは既存の「場所の移動待ち」に乗せる (利用者決定 §1.853 §6.1 と同じ規則)。
- 採用: 採用の時点の本体は今の同期の本体と共有し、完了の経路を新しく書かない。
- 不採用: モーダル化。全画面の閉じる・一覧の移動の入力まで止める理由がない。
- 不採用: DirectNavigation (§1.853) へ寄せる。2 の冒頭の理由。
- 不採用: `RequiredFullscreenTarget` を一般化する。★固定の解除・スライドショー・最初の画像への代替・フォルダ entry・
  sequence を受付で始めるか採用で始めるか、の 5 点で分岐し、1 つの目的に 2 つの意味が混ざる。

## 4. 計測

- worker の既存 `nav/folder_open_scan` に purpose `snapshot-entry` と extras `origin` (`fullscreen|grid`)・`after` (`open|grid`)・
  `slideshow`・`rescan`。採用時の `nav/lf_scan` は `pre_scanned=true`。`scripts/analyze_perf.py` の nav の内訳に足す。

## 5. テスト (状態遷移・handler-level。既定と `--features test-script` の両方)

1. S1〜S4 の各入口で、押したフレームと採用のフレームの UI 同期走査が 0 回 (§1.805 の cfg(test) 計数)。worker 完了 + poll で、
   今の同期と同じ items・`fullscreen_idx` (対象の葉 / 最初の playable)・スライドショーの状態・選択・履歴になる。
2. 全画面の待ちの間: `fullscreen_idx` が残り、表示は前の表示単位、→・PageDown・Ctrl+↑↓ が何も起こさず採用後にも届かない。
   採用で鍵付きの sequence が Ordinary に戻り、新しい表示の準備で lock が解ける。
3. スライドショー (S2): 採用で再開する。待ちの間に止めたら再開しない。待ちの間の自動送りが二重に出ない。失敗で止まる。
4. 終端: 走査の失敗・`Disconnected`・別の pane の走査による置き換えで全画面のまま、sequence が `Superseded` で終わり、
   ページ送りが戻る。通知は今の同期の失敗と同じ。
5. 閉じる: 待ちの間の閉じる操作 (Esc・Enter の閉じる・右クリック・ゲームパッド) と main focus guard で要求が退役し、遅い結果が
   来ても全画面が開き直らない。sequence の終端が `ViewerExited` で、固定した情報パネルが次の全画面へ持ち越されない。
5a. 受付の拒否 (兄弟 context の document modal 中の S1・S2): pending も sequence も残らず、lock が解けて全画面のまま入力が戻る。
   S2 は modal を残したまま複数フレーム回しても、次の送りの時刻までは受付をやり直さない。
5b. 移動元の PDF の検証が待ちの間に終わる (warm PDF を全画面で開き、検証の前に次の実フォルダへ移る): 待ちの間は一覧を作り直さず、
   lock も要求も残り、採用で移動先が開く。採用されずに終わったら検証が進む。検証の結果が届いた後に★固定の移動の待ちから
   全画面を閉じて C5 の閉じ戻りへ替わると、C5 の待ちの間も検証は保留のままで、閉じ戻りが採用される。C5 単独
   (検証の前に「ページを直接開く」の本を閉じる) でも同じ。
6. ★固定の解除・作り直し、entry の消失、新しい main の移動 (ツリー・アドレス欄・戻る)、document modal で、完了を採用しない。
7. 一覧の待ち (S3/S4): 項目入力が止まり、押したキーが採用後の一覧に届かない。500 ms 未満は待機表示なし。
8. Focus: 受付のフレームに ROOT への Focus が出ない。
9. 設定の不一致: 走査の後に隠しファイル等を変えると、同じ要求のまま走査し直して採用する。
10. main 以外の context の snapshot の移動は同期のまま (計数 1 回)。
11. 既存の snapshot のテスト (`snapshot_ops.rs` の tests、`sort_hold_838/worker_849.rs` 等) は worker 完了 + poll の helper を
    通す形に直す。items・選択・全画面・スライドショーの期待値は変えない。変えないと通らないものは理由を添えて設計担当へ返す。

## 6. 文書の更新 (実装時)

- [ui-responsiveness.md](ui-responsiveness.md): §1.853 の節の「対象外: ★固定の移動」を本項目で解消と改める。
- [ui-sync-853-plan.md](ui-sync-853-plan.md) §6.2・§6.3 の 4: `SnapshotLeafOpen` を本書で撤去したと追記する。
- [async-architecture.md](async-architecture.md): 物理フォルダの事前走査の行に `SnapshotEntryOpen`。
- [star-lock-snapshot-design.md](star-lock-snapshot-design.md) §4.6: 物理フォルダの entry の読込が worker になったこと。
- [detached-rework-plan.md](detached-rework-plan.md) §11: main の述語だけで分け、main 以外の経路は変えないこと。
- next-release-backlog の状態行は統括が更新する (本担当は変えない)。

## 7. 記録

(設計レビュー・実装・独立レビューの記録をここに足す。受けていないレビューの結果は書かない。)

### 7.1 設計レビュー r1 (GPT-6.1 Sol / xhigh、read-only、5c43ed643、2026-11-29): REJECT → r2

P2×2・P3×1。設計担当がコードで照合し、すべて妥当と判断して r2 で直した。
- P2-1: 待ちの sequence を Ordinary と同じ解除条件にすると、移動元の PDF の検証が世代を進めて lock を解き、`Row` の proof も
  失効させる。→ §2.3 の r2 (poll_fs_nav_lock の待ちと、PDF の検証の保留に足す)。
- P2-2: 走査の受付の拒否 (document modal) で、完了も取消もできない lock が残る。→ §2.2 の r2 (受付の結果を型で返す)。
- P3: 情報パネルの終了処理「1 回」は今の冪等な呼び出しと合わない。→ §2.7 の r2・テスト 5。
- 簡素化の提案 (起点と読込後を 1 つの enum、request_id は全画面だけ、target は source から導く) を採った (§2)。
- 入口・走査点・poll 点の列挙、受付で content close・ROOT Focus を出さないこと、guard を広げないこと、true close で
  `Superseded` を先行させないことは妥当と判定。detached の構造的修正に **AGREE**。

### 7.2 設計レビュー r2 (同じ担当の継続、835cc1a07、2026-11-29): REJECT → r3

r1 の 3 件は解消と判定。新たに P2×2。設計担当がコードで照合し、妥当と判断して r3 で直した。
- P2-1: ★固定の移動の待ちが C5 の閉じ戻りへ替わると、PDF の検証の保留が解けて一覧を作り直し、C5 の `Row` の proof を失効させる。
  → §2.3 の r3 (保留の述語を「移動元を出したまま待つ main の pane の要求」にし、C5 も含める)。
- P2-2: S2 の受付の拒否で次の送りの時刻が置き直されず、毎フレーム受付と拒否を繰り返す。→ §2.2 の r3。
- PDF の検証を `CommittedVerification` に限って保留する範囲、採用でだけ sequence を Ordinary に戻す扱い、enum の簡素化は妥当と判定。
  detached の構造的修正に **AGREE**。

### 7.3 設計レビュー r3 (同じ担当の継続、283f0d6a8、2026-11-29): ACCEPT

r2 の 2 件は解消、新しい指摘なし。PDF の検証の保留は main の `CommittedVerification` に限られ、移動先の走査と採用はその検証に
依存しないので循環の待ちは無い、と判定。detached の構造的修正に **AGREE** (r1〜r3)。設計の確定は r3 (§2〜§6)。

### 7.4 実装の記録（2026-11-29、ビルド・テスト・独立実装レビューは未実施）

利用者の指示により cargo の check / test / nextest / build、テスト・ビルドの PowerShell スクリプト、製品の起動、commit は実行していない。
Rust の整形は引数なしの `cargo fmt`。以下はコードの点検と追加した未実行テストの記録であり、コンパイル・動作確認・レビューの成功を示さない。

#### 変更ファイルと要点

| ファイル | 内容 |
| --- | --- |
| `src/app/snapshot_ops.rs` | `SnapshotEntryOpenContinuation` / `SnapshotEntryMove`、物理 entry の main 限定 worker 分岐、source と採用の照合、読込本体の `pre_scan` 共有、slideshow の ctx、true close の退役、直接 open と待機の区別。既存テストへ完了 helper を追加 |
| `src/app.rs` | pane の目的と型付き受付結果、受付時の main 要求の退役と navigation 捕捉、共通終端、policy 再走査、失敗・切断の通知、採用・poll、PDF 検証の保留、一見同じ旧世代で lock が解けない鍵付き目的、計測 |
| `src/ui_fullscreen.rs` | 表示単位を捕捉した payload から SnapshotEntry sequence を開始。鍵の照合・採用で Ordinary 化。source の bind / password suspend / visible-container failure / gen-check から要求を分離。テスト時だけ終端の理由を記録 |
| `src/app/update_phases.rs` | 非 Windows の通常 tail に同じ採用と失敗終端を接続。Windows の native 背景は既存 seam を再利用 |
| `src/app/tests/snapshot_entry_worker_913.rs` | 実 worker 完了＋通常 tail / 全画面 seam の helper。§5 の状態遷移と handler-level テスト（下記） |
| `src/app/tests/direct_navigation_worker_scan.rs` | 撤去された SnapshotLeafOpen を理由付き同期経路の列挙から削除 |
| `src/app/tests/sort_hold_838/worker_849.rs` | snapshot entry の実 worker 完了＋poll helper を通す。既存の期待は維持 |
| `scripts/analyze_perf.py` | nav の走査内訳へ `origin / after / slideshow` を追加し、既存の `rescan` と一緒に表示 |
| `docs/ui-responsiveness.md` / `docs/ui-sync-853-plan.md` / `docs/async-architecture.md` / `docs/star-lock-snapshot-design.md` / `docs/detached-rework-plan.md` / 本書 | §6 の追従、撤去した例外と main 専用の境界、検証未実施の範囲 |

#### 「実装担当は確かめる」項目と主要前提の確認

| 項目 | コードの確認結果 |
| --- | --- |
| 変換 cache が実フォルダを返さないこと（§1） | 正常な生成経路は `archive_cache.rs::cache_zip_path_for_data_dir`（99 行）の `<basename>.zip`。`ui_dialogs/archive_convert.rs` 1884 行で予約し、`convert_to_zip_with_password` 成功後の 1938 行でその ZIP を `record`。`try_archive_cache_lookup`（398 行）→ `lookup_with_visibility` → `ArchiveCacheDb::lookup`（353 行）はこの記録を返す。展開先フォルダを記録・返却する生成経路は無い。lookup 自体は存在照合であり、外部から cache / DB を改変した場合の型保証を追加したという意味ではない。正常な cache は ZIP として既存の非同期経路に残した |
| worker 判定は UI の I/O を増やさないこと（§2.1） | `snapshot_ops.rs::snapshot_entry_uses_worker_scan`（137 行）は main / scope / entry kind だけを見る。葉の現在 items 内の直接 open はその前に判定する。main 以外は新分岐を通らず、従来の同期本体を使う |
| 受付拒否と holdover（§2.2〜3） | `app.rs::start_folder_open_scan_with_restore_and_navigation_at_stage`（63628 行）が `FolderOpenScanAdmission` を返す。`snapshot_ops.rs::start_snapshot_entry_scan`（150 行）は描画資源だけをローカルに捕捉し、Accepted の後だけ sequence を作る。Refused は lock を解き、S2 は既存の `schedule_next_slideshow_from_now` で次の時刻を置く。新しい App pending は追加していない |
| fullscreen の全表示面での回収（§2.4） | 専用 still は root の描画（`app.rs` 105513 行の keep-alive / 105579 行の render）の後の通常 tail（106020 行）→ `post_render_main_navigation` → `resolve_main_folder_open_ready`。embedded の early return は同 105774 行の既存 seam。native 背景は `update_phases.rs::dispatch_native_backdrop_navigation` の 52 行の同じ seam。seam の対象へ SnapshotEntryOpen を追加した。新規 `section1913_fullscreen_poll_seams_adopt_without_ui_scan` が三つの消費側を呼ぶ。実際の HWND / GPU の表示は未確認 |
| detached の poll へ来ないこと（§2.4） | main の述語でだけ開始する。`app.rs::poll_detached_physical_folder_open` の main-owned DirectNavigation の拒否 arm に SnapshotEntryOpen も列挙し、誤配送はログ＋Failed。detached の判定・viewport は変更していない |
| 採用の照合（§2.5） | `snapshot_ops.rs::resume_snapshot_entry_scan`（213 行）が main / modal / navigation / source / fullscreen と鍵を照合する。`poll_folder_pane_open`（app.rs 64130 行）の policy 照合を DirectNavigation と共有し、同じ continuation / cancel / started_at のまま rescans と受信口だけ更新する |
| 移動元 PDF と C5 への引継ぎ（§2.3 r3） | `app.rs::main_pane_scan_holds_source_view`（32111 行）は main の同じ pane slot の SnapshotEntryOpen または `closes_main_fullscreen()`。`poll_pdf_enumerate`（44794 行）が CommittedVerification だけを保留する。受付の `retire_direct_document_open_for_history_admission`（38209 行）は同検証を保持する。Snapshot の true close が退役した同フレームの C5 が同じ slot を引き継ぐ。新しい保存状態・完了待合せを作っていない |
| ROOT Focus / activate_main_window（§2.9） | `snapshot_load_and_open_with_scan`（2460 行）は従来と同じ content close → 読込 → open の順。これらは ctx を持たず、直接 ROOT Focus / activate_main_window を呼ばない。app.rs の Focus 発行点（clipboard capture、close-reopen fallback、detached close 後の main focus、main focus guard の子 focus）は本体のこの呼出列ではない。既存の open に伴う後続の viewer 表示の方針はそのまま。新規テストが受付フレームの ROOT viewport commands の Focus 0 回を検査する。OS の実前面は未確認 |
| true close の終端（§2.7） | `snapshot_ops.rs::finish_fullscreen_navigation_for_true_close`（2607 行）→ `app.rs::cancel_snapshot_entry_scan_for_true_close`（63797 行）は worker だけ退役し、既存 ViewerExited に sequence を渡す。通常の取消は `finish_folder_open_scan_purpose`（63781 行）で鍵の一致する sequence だけ Superseded。終端理由を cfg(test) の thread-local へ記録し、パネルの lock の解除も検査する |
| 同期走査例外の撤去（§2.10） | `UiThreadScanReason::SnapshotLeafOpen` と全コード参照を撤去。loader の物理走査直前（app.rs 33509 行）の debug_assert は、main の active snapshot internal load が pre_scan 無しで来た場合に検出する。ZIP/PDF はそれより前に既存の分岐で戻る。main 以外には適用しない |

#### FsNavigationPurpose の match / 目的別判定の棚卸し

本表は production の exhaustive match と `matches!`、CloseReturn / Smart を通じた目的別の分岐を列挙する。
テストの fixture で目的を作るだけの行は含めない。

| 場所 | SnapshotEntry の分類 |
| --- | --- |
| `app.rs::FsNavigationPurpose::{diagnostic_trace,take_diagnostic_trace}`（12849 行） | Ordinary と同じ None。Similar の診断 owner を持たせない |
| `app.rs::FsHoldover::folder_navigation_origin`（12575 行） | ListOrder だけ特別。Snapshot は既存の Ordinary origin（変更不要） |
| `ui_fullscreen.rs::finish_close_return_navigation_sequence` / `fs_close_return_navigation_wait_active`（14288 / 14367 行） | CloseReturn 固有の鍵と述語は拡張しない。Snapshot の鍵と述語は別の目的を照合する |
| `begin_snapshot_entry_navigation_sequence` / `snapshot_entry_navigation_sequence_is_current` / `fs_snapshot_entry_navigation_wait_active` / `adopt_snapshot_entry_navigation_sequence`（14307 行以降） | 新しい要求の鍵を所有する箇所。採用だけが Ordinary へ移す。非採用終端は同じ鍵で終える |
| `begin_fs_folder_navigation_sequence`（14393 行） | 既存 Ordinary の開始。Snapshot の開始とは受付の時点・鍵が異なるため置換しない |
| `mark_smart_folder_navigation_sequence` / `bind_smart_folder_navigation_sequence` / `adopt_smart_folder_navigation_sequence` / `finish_smart_folder_navigation_sequence` / `finish_unbound_smart_folder_navigation_sequence` / `fs_navigation_sequence_owned_by_smart_folder`（14422〜14511 行） | Smart 固有。Snapshot の DFS / offscreen child への紐付けは無いので拡張しない |
| `finish_visible_container_fs_nav_failed`（14513 行） | 待ちとして追加。移動元コンテナの失敗に移動先 scan の鍵を終端させない。要求の終端は pane の purpose に集約 |
| `begin_fs_page_navigation_sequence_with_purpose` の SimilarBookVisit の assert（14548 行） | Similar 用の API 契約のまま。Snapshot は FolderItems として開始する |
| `bind_fs_navigation_sequence_to_current_target`（14627 行） | 待ちとして追加。移動元への bind を拒否し、採用で Ordinary に変わってから通常の bind を許可 |
| `suspend_fs_navigation_sequence_for_password`（15317 行） | 待ちとして追加。移動元の password suspend で scan の lock を解かない。resume は AwaitingPassword だけを見るため変更不要 |
| `poll_fs_nav_lock`（15458 行） | 待ちとして追加。移動元の世代変化では解除せず、採用後だけ既存の gen-check と表示の確認で解除 |
| `observe_fs_navigation_sequence_presented` の purpose match（33271 行） | 待ちの目的では採用・解除しない。採用後は Ordinary として既存の表示 ACK を受ける |
| `capture_fullscreen_close_return_presentation` / `capture_fs_navigation_chrome` 周辺の描画選択（13177 / 14235 行）、`fs_nav_holdover_decision`（15098 行） | CloseReturn の「準備済みなら現在のページを描く」は拡張しない。Snapshot は Ordinary と同じ捕捉済み previous を描く |
| `app.rs::reconcile_fullscreen_after_main_focus` の keep 条件（67281 / 67295 行）、`close_return.rs::finish_fullscreen_close_dispatch_focus`（274 行） | CloseReturn 固有の Focus と guard 方針は拡張しない。Snapshot から ROOT Focus を新しく出さない |
| `FsNavigationSequence::{blocks_new_target,continues_viewer_during_content_teardown,displays_previous_unit,describe_block,target_presentation_page_indices_for_generation}`（app.rs 13111 行） | purpose ではなく target を照合。FolderItems として既存の入力・描画・teardown 規則を使う（変更不要） |

#### 設計との差・既存テストの期待値・設計担当への返却

- 続きの型は §2 の形に加え `rescans: usize` を持つ（§4 の計測用）。source の target を二重に保存していない。
- 描画資源のローカル捕捉と ID の採番には、既存の `FsCloseReturnPresentation` を再利用した。close の受付や Focus の権限は持たせず、
  Accepted の後に新しい purpose で sequence を開始する。pending の続きには描画 payload を重複して保持しない。
- 同期 / 完了で共有する本体は `snapshot_load_grid_with_scan` と `snapshot_load_and_open_with_scan`。
  pre_scan がある場合は Directory 分類と Continuation を渡し、無い既存の ZIP/PDF / main 以外は従来の dispatcher を呼ぶ。
- 上表の bind / visible-container failure も鍵の所有境界として点検・分離した（§2.3 の「SnapshotEntry にも要る所」の実装）。
- 既存テストの items・選択・全画面・slideshow の期待値は変更していない。既存 snapshot テストの呼出後は完了 helper を通す。
  `folder_order_unlocking_known_absent_snapshot_child_preserves_current_listing` と
  `folder_order_unlocking_snapshot_child_reads_before_normal_listing_adoption` の child 読込 fixture は、撤去した理由付き同期ロードから実 snapshot 移動＋helper へ変更した。
  `section1853_reasoned_ui_scan_routes_keep_synchronous_adoption` は存在しなくなった enum variant の列挙だけを削除し、残る同期経路の期待は維持した。
- **設計担当へ返す前提の不一致は無し。** 新規実装の独立レビュー・共有 runner の両構成の型検査とテスト、実機確認は未実施。

#### 設計担当の最初の検証 filter

`src/app/tests/snapshot_entry_worker_913.rs` の `section1913_` は、S1〜S4 の受付・採用で UI 走査 0、previous 保持、Ordinary 化と表示 ACK、
ページ / Ctrl 入力、slideshow の停止と二重送り、失敗・切断・取消・置換と鍵、true close の各 handler と focus guard、modal 拒否と時刻、
PDF 検証と C5 の引継ぎ、source / navigation / modal 失効、一覧入力と 500 ms、policy 再走査、三つの poll seam、別 context の同期と隔離を検査する。
これらは全件未実行。Focus / HWND / GPU の実表示を検証済みという意味ではない。

nextest の `-E` に渡す最初の式（既定と `--features test-script` の両方）:

```text
test(section1913_) | test(snapshot_ops::tests::) | test(sort_worker_849_snapshot_child_zip_return_unpin_keeps_directory_reload) | test(section1853_) | test(direct_navigation_worker_) | test(fullscreen_main_focus_guard_tests) | test(similar_navigation_tests::)
```

共有 pane / fullscreen sequence に触れるため、この focused 検証後の必要な広い gate は設計担当が既存の runner・台帳に従って行う。

実装担当の静的確認: 引数なしの `cargo fmt` は exit 0。`git diff --check` は問題無し。
`scripts/analyze_perf.py` は Python の `ast.parse` で構文だけ確認した。`src/**/*.rs` の SnapshotLeafOpen 参照は 0、
新規 `section1913_` のテスト定義は 14 件（名前の重複無し）。型検査・テスト実行の代わりではない。

#### テスト実行後の修正 (r1)

設計担当からの報告を受領した（対象 `1c6adff9b`、本担当は runner のログを直接閲覧していない）。
既定・`test-script` の型検査はエラー無し、関連 filter は両構成とも 468 件中 2 件が失敗し、他は成功との報告。
別担当の独立レビューは ACCEPT / P3 のテスト不足 2 件との報告。以下はこの報告への対応であり、**修正後の再検証や独立レビューの結果ではない**。

**失敗 1: 入力収集器で `page_nav.is_none()` を期待したテスト側の誤り。**

- `ui_fullscreen.rs::apply_fullscreen_shared_key_action`（37030 行）は FsPagePrev / FsPageNext を `spread_page_nav` で
  `FsKeyAction.page_nav` へ変換する。これは入力の収集であり、要求の採用ではない。
- 対象の変更は `handle_fs_navigation_with_render_perf` の後段が所有し、Target / Wrap / Delta 等の各分岐で
  `fs_navigation_sequence_blocks_new_target()` を見る（47837・47892・47949・48033・48166 行）。
  `FsNavigationSequence::blocks_new_target`（app.rs 13111 行）は目的でなく FolderItems で true を返す。
  Ctrl の専用受付 `handle_fullscreen_ctrl_nav_context`（46994 行以降）は同じ sequence と `fs_nav_is_locked()` で断る。
  したがって SnapshotEntry だけの止め漏れは無く、Ordinary の FolderItems でも収集器から後段へ page_nav が渡る作りである。
- `section1913_fullscreen_handler_drops_page_and_ctrl_inputs_during_wait` を、Ordinary の既存開始 API と SnapshotEntry の両方で
  ArrowRight / PageDown / Ctrl+ArrowDown の押下・解放を入力し、収集器の結果を
  `handle_fs_navigation_with_list_order_operation` まで通す形へ修正した。
  `fullscreen_idx`・選択・items 世代が変わらず、Snapshot の request ID も変わらないことを検査する。
  採用後は新しい表示の lock を実際の消費側で解除してから空入力の次フレームを処理し、入力要求が残らず、
  全画面・選択・新規 pane 要求の有無が変わらないことを検査する。新しい本体の入力 guard は追加していない。

**失敗 2: bind と表示完了を同一視したテスト側の誤り。**

- `bind_fs_navigation_sequence_to_current_target`（ui_fullscreen.rs 14627 行）は FolderItems を
  `Display { phase: Awaiting }` にするだけである。旧テストはここから直ちに表示通知 helper を呼んでいた。
- `observe_fs_navigation_sequence_presented`（33215 行）は世代・anchor が一致し、phase が **Presenting** の target だけを
  完了候補にする。さらに Live な表示単位の occurrence / ページ集合が一致した後で Ordinary の lock と holdover を解く。
  Awaiting の表示通知が lock を解かないのは意図した動作である。
- 同期実装の基点 `11db43b95` の S1 は、`accept_snapshot_navigation`（snapshot_ops.rs 2044 行）で Ordinary / FolderItems を
  読込前の世代と共に開始し、同じ同期読込が items 世代を進める。`snapshot_open_entry_release_lock_if_direct`（2782 行）は
  世代が変わった読込の lock を直接は解かない。既存 `poll_fs_nav_lock`（現 ui_fullscreen.rs 15459 行）が gen-check →
  bind → readiness resolver を通し、`fs_nav_holdover_for_draw`（15169 行）が Ready → Presenting、上の表示通知が解除する。
  同期 S2 の ctx 無しの旧経路は legacy FolderNavigation の holdover で、同 poll の非 sequence 側が世代の前進と表示準備を確認して解除していた。
  §2.3 で S1/S2 とも要求付き sequence にする設計へ揃えた後は、どちらも既存の Ordinary sequence の表示通知で完了する。
- 今回の本体は `resume_snapshot_entry_scan`（snapshot_ops.rs 213 行）から採用直前に
  `adopt_snapshot_entry_navigation_sequence`（ui_fullscreen.rs 14351 行）を呼び、目的を Ordinary、accepted_generation と lock を
  その時点の移動元世代へ戻す。その後の共有読込本体が items 世代を進めるので、gen-check と以降の条件は既存の Ordinary と一致する。
  目的・世代・解除処理を変更する必要は無いと判断した。
- テスト用 `present_adopted_folder` は目的・accepted_generation / lock の値・世代の前進を明示的に確認し、
  小さい resident 画像を destination cache へ供給して decode のタイミングを除外する。
  phase をテストから直接書き換えず、`poll_fs_nav_lock` で Ready、`fs_nav_holdover_for_draw` で Presenting、
  `observe_fs_navigation_pages_for_test` で解除、の既存経路を通す。Ready のまま表示通知を与えても解けないことも検査する。
  `section1913_s1_s4_worker_adoption_preserves_target_and_has_no_ui_scan_or_admission_focus` と失敗 1 の採用後で使用する。

**P3-1: S1〜S4 の採用後の選択と履歴。**

- 元の選択を 0、移動先の保存カーソルも 0、名前ヒントを `02.png` として、全経路の採用後は選択 1（`b/02.png`）と
  ヒントの消費を検査する。S2 の全画面は最初の playable（0）のままなので、全画面の番号と一覧の選択を混同しない検査にもなる。
  根拠は navigation payload のヒント復元（app.rs 26714 行）、保存カーソルより先に `try_select_after_load` を使う一覧復元
  （47340 行付近）、`ViewerOpenAdoption::ContextContinuation` はファイル選択を持たないこと
  （external_open.rs 216 行、app.rs 75856 行）。同期時と同じ共有本体の規則である。
- 戻るに `history-back`、進むに `history-forward` の初期値を置き、待機中は両方を保持する。
  採用後は戻るが `[history-back, 受付元 entry]`、進むは空、と明示的に検査する。元 entry の location は fixture の snapshot の
  物理 origin（temp root）であることも検査し、元 entry の facet route はそのまま比較する。
  `current_top_level_restore_snapshot`（app.rs 27448 行）は Snapshot の保持する return_to を使い、
  `record_folder_nav_entry_transition`（27604 行）は Direct の成功でその source entry を戻るへ積み、進むを消す。
  同期の dispatcher と今回の採用は同じ履歴確定点を通る。

**P3-2: pending を保持したまま navigation の照合で失効させる。**

- `section1913_source_proof_navigation_and_modal_reject_stale_completion` の navigation 分岐から、別 pane 要求の開始・取消を撤去した。
  `quick_folder_switch_sequence` だけを進め、`main_list_navigation_is_current`（app.rs 26432 行）の共通 switch 世代の比較を失敗させる。
  実際の surface-switch の退役 wrapper（38177 行）は pending 自体を取消すため、このテストでは呼ばない。
- poll 前は捕捉済み navigation が current → stale へ変わる一方、snapshot の source proof は current、同じ request ID / token の
  pending と sequence は残り、cancel=false / lock=true と確認する。結果を送って通常の全画面 poll seam へ戻し、
  `poll_folder_pane_open` の navigation 照合によって pending が退役し、sequence が Superseded で一度だけ終了することを検査する。
  items・世代・選択・全画面・場所・履歴の不変も検査し、「別要求が先に取り消した」だけでは通らない形にした。

変更は `src/app/tests/snapshot_entry_worker_913.rs` と本小節のみ。本体・detached の経路・入力規則・lock の解除条件は変更していない。
設計との新しい不一致・設計担当への返却事項は無し。今回もビルド・テスト・製品の起動・commit は行っていない。
修正後の共有 runner での両構成の再検証は未実施。filter とテスト名は変更していない。
本担当の静的確認は引数なしの `cargo fmt`（exit 0）と `git diff --check`（問題無し）。型検査・テスト成功の証拠ではない。

### 7.5 独立実装レビューと検証 (設計担当の記録、2026-11-29)

**独立実装レビュー** (GPT-6.1 Sol / xhigh、read-only。実装担当とは別の会話。対象 1c6adff9b = `git diff 11db43b95..1c6adff9b`):
**ACCEPT**、P1・P2 なし。P3 (非ブロッカーのテスト不足) 2 件:

1. S1〜S4 の採用後の選択・履歴を検査していない → 389aca5aa で追加 (上の「P3-1」)。
2. `navigation` の失効ケースが照合を通らず、別要求の取消だけで通っていた → 389aca5aa で pending を残して照合で失効させる形に変更 (上の「P3-2」)。

レビューの確認事項: `start_snapshot_entry_scan` の `expect` に panic の経路はない (main context が保証され、捕捉は
`fullscreen_idx: Some` の場合だけで、捕捉関数は外側の `Some` を必ず返す)。受付・非採用の終端・true close・PDF の検証の保留と
C5 の引き継ぎで解放漏れはない。受付時に ROOT Focus / `activate_main_window` を足していない。
**detached: AGREE** (既存の述語・viewport の方針は変えず、main に限った要求を既存の owner へまとめた構造的修正で、症状パッチではない)。
P3 の修正 (389aca5aa、テストだけ) は同じレビュー担当の再確認を受けていない。設計担当が差分を読み、テストだけの変更であることを確かめた。

**ビルド・テスト** (共有 runner `run-heavy.ps1`、既定と `--features test-script` の両方):

- `cargo check -p mimageviewer --bin mimageviewer-core` (両構成): 警告のみ、エラーなし。
- 1 回目の関連 filter (1c6adff9b): 466/468・467/469、失敗 2 件。どちらもテストの検査する層の誤り
  (入力の収集層で `page_nav` を見ていた / bind が Awaiting までで Presenting を期待していた)。389aca5aa でテストを直した。本体は変えていない。
- dfd622e13 (egui 0.37 の `RawInput` に無い `modifiers` field をテストから外した) の後の関連 filter:
  既定 468/468、test-script 469/469 成功。filter は
  `test(section1913_) | test(snapshot_ops::tests::) | test(sort_worker_849_snapshot_child_zip_return_unpin_keeps_directory_reload) | test(section1853_) | test(direct_navigation_worker_) | test(fullscreen_main_focus_guard_tests) | test(similar_navigation_tests::) | test(ui_scan_853) | test(close_return)`。
- 本体 lib 全件 (`test-lib-full.ps1`、dfd622e13): 既定 22044 成功 / 113 skip、test-script 22206 成功 / 113 skip。
  App の状態・非同期の共有の土台 (`folder_pane_open_pending`・fs nav sequence) を変えたので、段階分けの例外として全件を流した。
- 実機の確認は未実施 (サブ PC での確認の手順の案は統括への報告に付けた)。
