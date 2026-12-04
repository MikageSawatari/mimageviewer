# §1.941 左ツリーで子フォルダの有無を見分ける

設計 (2026-12-04、ClaudeCode Opus、設計担当)。v5.14.0 向け。基点は master `9116ed555`、ブランチ `tree-941`。
出典・要望の正本はバックログ [§1.941](next-release-backlog.md)。ZIP をツリーへ並べる §1.942 は範囲外。
本書はソースを読んで書いた設計で、製品を起動した観測は含まない。

関連: [ツリー再照合 (§1.686)](folder-tree-refresh-plan.md)、[ツリーの仮想化](folder-tree-virtualization-plan.md)、
[ツリーソート](folder-tree-sort-plan.md)、[非同期設計](async-architecture.md#フォルダツリーの再照合1686)、
[UI 応答性 §4](ui-responsiveness.md#4-新機能追加時のチェックリスト)。

## 1. 現状 (コード確認)

- `folder_pane.rs::push_visible_rows` は `has_children_or_unknown = true` 固定。描画
  (`ui_folder_pane.rs::draw_folder_pane_row`) は `row.expanded || row.has_children_or_unknown` のとき
  ▶ / ▼ を出し、false なら空白のボタンを置き、矢印の当たり判定 (`arrow_rect`) を `Rect::NOTHING` にする。
  **false の表示経路は既にある**。足りないのは「子が無いと確かめた」という事実の取得だけ。
- 列挙は node ごとの `FolderPaneNode { cache: Option<CachedListing>, scan: NodeScan }` が唯一の持ち主。
  `CachedListing.children` は隠し項目の設定を反映した表示用の子、`membership` は隠しを含む実在の子。
  走査は `folder-pane-scan` スレッドで `read_dir` + `entry.file_type()`、取消・部分成功を成功にしない (§1.686)。
- 走査するのは `demand` (選択ドライブの root と、到達できる展開中の親) だけ。折りたたまれた行の中身は誰も調べない。
  だから閉じた行について「子がある・ない」は分からず、常に矢印を出している。
- §1.686 §9.5 は「非監視の collapsed leaf は cache があっても未確認なので矢印を残す」「expanded empty にも
  collapse 矢印を残す」と決めた。前者を本項目で改める (§3.4)。後者は保持する。

## 2. 守ること

1. **UI スレッドで FS に触らない。** 子の有無の確認は既存の `folder-pane-scan` worker と同じ走査で行う。
   描画は node の状態から導くだけ。`Path::is_dir()` を使わない (既存走査は `entry.file_type()`)。
2. **見えている行だけを調べる。** 対象は直近の描画で `show_rows` が実際に描いた範囲の、閉じた行だけ。
   全ドライブ・全子孫・スクロール外の行は調べない。子孫を再帰的にたどらない。
3. **「分からない」は「無い」と区別する。** 未確認・確認中・読み取り失敗・取消・設定変更前の結果は、
   今までどおり ▶ を出す。「無い」は、現在の列挙設定 (隠し項目・並び) での完全成功の結果からだけ導く。
4. **子が後から増えても開けなくならない。** 矢印を消した行にも再確認の入口がある (§3.4)。
5. **展開操作を待たせない。** 展開に伴う走査 (`demand`) が先。確認は後回しにし、同時に動く数を絞る。
6. **既存の動作を保つ。** 開いた枝の ▼ (空でも閉じられる)、ダブルクリック・→ キーでの展開、現在地の追従、
   スクロール保持、エラー表示、↻ の全体読み直し。

## 3. 設計

### 3.1 状態は既存の node から導く (新しい持ち主を作らない)

子の有無を別の bool や件数として保存しない。閉じた行も **展開時と同じ完全な列挙** を行い、その結果を
同じ `node.cache` に入れる。行の `has_children_or_unknown` は次で導く (描画のたびに計算、FS 照会なし)。

| node の状態 | `has_children_or_unknown` | 矢印 (閉じた行) |
| --- | --- | --- |
| node が無い / `cache` が無い | true | ▶ (未確認) |
| `cache.options` が現在の `listing_options` と違う | true | ▶ (未確認) |
| `scan` が `Settled { error: Some(_) }` | true | ▶ (読めない) |
| `cache.children` が空でない | true | ▶ |
| 上のどれでもなく `cache.children` が空 | **false** | 空白 |

- `Queued` / `Running` / `Unverified` でも、同じ設定の `cache` があればその結果を表示する。
  §1.686 と同じ「旧 cache を描いたまま裏で確かめる」。再確認のたびに矢印が点滅しない。
- 隠し項目の設定は `children` に既に反映されている。隠しフォルダだけを持つフォルダは、隠しを表示しない設定では
  「無い」、表示する設定では「ある」。並び順の変更でも `options` が変わるので、一度 ▶ に戻ってから確かめ直す (まれな操作なので許容)。
- 開いた行は今までどおり `expanded` で ▼ を出す (`expanded || has_children_or_unknown`)。空の枝を開いても ▼ が残り、閉じられる。
- 閉じた行の確認でついでに得た列挙は、その行を開いたときに即座に表示される (開くと従来どおり確認し直す)。

### 3.2 確認の需要 (probe) と表示範囲の報告

`FolderPaneState` に次を足す。

- `probe_window: Vec<String>` — 直近の描画で `show_rows` が描いた行の key (表示順)。
  `render_folder_pane_tree` が `show_rows` の `range` から作り、描画の後で `set_probe_window` で渡す。
  前回と同じなら何もしない (毎フレームの割り当て・照合を避ける)。
- `probe: HashSet<String>` — 確認の需要。`probe_window` のうち、`demand` に入っておらず開いていない行。
  `reconcile_probes()` が `probe_window` と現在の `demand` から作り直す。`reconcile_demand` の末尾と
  `set_probe_window` (変わったとき) から呼ぶ。
- `reconcile_probes` の遷移:
  - 新たに `probe` に入った node が無ければ `ensure_node` で placeholder を作る。
  - `probe` に居て、`scan` が `Unverified`、または `Settled { options }` が現在の設定と違うものを `Queued` にする。
    `Settled { error: Some }` で同じ設定のものは再投入しない (同じ表示機会での再試行をしない、§1.686 §5)。
  - `probe` から外れた node (スクロールで画面外へ出た、親が閉じた、`demand` に入った) で `Queued` / `Running` の
    ものは `Unverified` にする (private Receiver の drop と cancel、既存の `FolderPaneScanPending::drop`)。
    `demand` に入った node は従来どおり `reconcile_demand` が `Queued` にする。
  - **`Settled` のまま外れた node は `Settled` のまま残す。** スクロールで出入りするたびに読み直さない (§3.4)。
- 表示が止まったとき (`suspend_display`)、↻ (`reload_for_active`)、ドライブの選択 (`select_drive`、
  `selected drive removed`) では `probe_window` と `probe` を空にする。既存の `cancel_pending` が走査を取り消す。

**`set_probe_window` が新たに `Queued` を作ったら true を返し、描画側は `ctx.request_repaint()` する。**
確認の開始は次のパスの `poll_pending` → `start_queued` なので、再描画を要求しないと入力が来るまで始まらない。

### 3.3 優先度・同時数・取消

- `start_queued` は従来どおり `demand` の `Queued` を先に開始する (1 パス 4 件、浅い順)。
- **`demand` に `Queued` / `Running` が 1 件でも残っている間は、確認を開始しない。** 利用者が開いた枝の列挙が先。
- 確認は `probe_window` の表示順 (上から) に開始する。**同時に生きている確認の worker は 2 本まで。**
  数え方は「スレッドが終わるまで」とし、取消済みでも `read_dir` の中で止まっているスレッドを数に含める
  (`Arc<AtomicUsize>` を開始時に増やし、worker の終わりで guard が減らす)。遅い NAS で速くスクロールしても、
  取消されたスレッドが積み上がらない。
- 採用は `poll_pending` で `demand ∪ probe` の `Running` を対象にする (1 パス 4 件の予算は共有)。
  `probe` にも `demand` にも居ない node の完了は、従来どおり採用せず別スレッドで捨てる。
- 確認中の行に spinner を出さない。`row.loading` は `demand` に居て `Queued` / `Running` のときだけ。
  `row.error` (警告色と「!」) も `demand` に居る node だけ。確認の失敗は ▶ を残すだけで、閉じた行に警告を出さない。
  これまで閉じた行が `Settled` を持つことは無かったので、展開中の行の見た目はこれまでと同じ。
- ネットワークドライブもローカルと同じ規則で調べる (見えている行・2 本・取消)。ドライブ種別で分けない
  (§5、決定性を優先する方針とも合う)。
- 走査の中身 (`scan_complete_listing`) は変えない。子フォルダを 1 つ見つけた時点で打ち切る早期終了はしない (§5)。

### 3.4 鮮度と再確認の入口

**閉じた行の確認結果は、親の列挙と同じだけ新しい** とみなす。監視はしない (§1.686 §9.5 の見送りを維持)。

- **親の列挙を採用したら、その直下の子のうち `demand` に居ない node の `Settled` を `Unverified` にする。**
  見えていれば `reconcile_probes` が確認し直す。表示は旧 cache のまま (点滅しない)。
  親の列挙が走るのは既存の再照合の入口すべて: 親を開き直したとき、ツリーやメイン画面へ戻ったとき
  (表示の再参加)、ドライブを選び直したとき、一覧が外部の変更を受理したとき (`observe_accepted_folder(親)`)、
  現在地の名前の再クリック (`recheck_displayed`)、並び・隠し項目の変更。
- 矢印の消えた行そのものの再確認:
  - その行を開く (クリック → 一覧が受理 → `observe_accepted_folder(その行)` → `request_recheck` で `Unverified`)。
  - ダブルクリックまたは → キーで展開する (従来どおり `demand` に入って列挙する。子があれば ▼ の下に出る)。
  - 親を閉じて開き直す、↻。
- `request_recheck` で `Unverified` になった閉じた行は、見えていれば確認し直す。見えていなければ次に見えたとき。
- `demand` から外れた node は従来どおり `Unverified` にする (§1.686 §5.1 の 4)。閉じた直後に見えていれば一度確認が走る
  (閉じた行 1 件分の列挙。表示は旧 cache のまま)。この挙動を残すほうが、外れたときの遷移を変えずに済む。

これで §1.686 §5.1 の 5「以前 empty と分かった非監視の collapsed leaf は矢印を残す」を、
「親の列挙と同じ鮮度で確かめた leaf は矢印を消し、親の再照合の入口で確かめ直す」に改める。
§9.5 の「非監視の expanded empty にも collapse 矢印を残す」は維持する。

### 3.5 失敗と取消

- 読み取り失敗 (アクセス拒否など) は `Settled { error }` で終端し、▶ を残す。ログは既存の `folder pane scan failed`。
  同じ表示機会では再試行しない。親の再照合で一度だけ確かめ直す。**まれな失敗は割り切り (ログ + ▶ を残す)。**
- 取消・部分列挙は成功にしない (既存の完全 scan の規則)。取消された node は `Unverified` で、▶ を残す。
- スレッドを作れない失敗も既存どおり `Settled { error }`。

## 4. lifecycle

| 遷移 | 確認 (probe) の扱い |
| --- | --- |
| ペインの表示 / 再表示 | `suspend_display` で空にした `probe_window` を次の描画で作り直す。root と展開中の親が再列挙され、その採用で見えている子が確かめ直される |
| スクロール | 画面に入った閉じた行で未確認のものだけ確認する。画面外へ出た `Queued` / `Running` は取消。`Settled` は保持 |
| 親を開く / 閉じる | 開く: 親が `demand` に参加して列挙 → 採用で子が `Unverified` → 見えていれば確認。閉じる: 子の行が画面から消えるので取消 |
| 閉じた行を開く (→ / ダブルクリック) | `probe` を離れ `demand` に入って列挙。確認中だったものは取消 |
| 開いた行を閉じる | `demand` を離れ `Unverified` (従来)。見えていれば一度確認 |
| 現在地の変更・自動展開 | 既存の `reveal_active` / `reconcile_demand` のまま。`reconcile_probes` は `reconcile_demand` の末尾で追従 |
| 一覧の受理通知 (`observe_accepted_folder`) | 従来の `request_recheck` のまま。親の再列挙の採用で子も確かめ直す |
| 並び・隠し項目の変更 | `cancel_pending` → 全 `Unverified`。cache の `options` が古いので ▶ に戻り、見えている行から確かめ直す |
| ドライブ選択 / ↻ / ドライブ消失 | `probe_window` と `probe` を空にする。↻ は node ごと捨てる (従来) |
| アプリ終了 | 既存の Receiver drop と cancel。UI は join しない |

## 5. 簡素化の検討 (CLAUDE.md「設計の簡素化」)

| 検討した手 | 結論 |
| --- | --- |
| 子の有無を別の状態 (bool・件数・専用 cache) で持つ | **採らない。** 同じ意味を 2 か所に書くと食い違う。既存の `node.cache` を唯一の持ち主にし、表示は導出する |
| 子を 1 つ見つけたら打ち切る軽い確認 | **採らない。** 結果が「ある」しか言えない別の型になり、上の 2 か所問題に戻る。葉 (子なし) を確かめるには全 entry を読む必要があり、打ち切りが効くのは子がある場合だけ。展開時の即時表示にも使えない |
| `FindExSearchLimitToDirectories` で directory だけ列挙 | **採らない。** 対応しないファイルシステムでは黙って無視されるため、directory 以外が混ざらない保証にならず、結局は全 entry の分類が要る |
| フォルダの監視で鮮度を保つ | **採らない。** §1.686 §9.5 と同じ理由。親の再照合の入口に乗せる |
| スクロールで画面に入るたびに確かめ直す | **採らない。** 遅い保存先でスクロールのたびに I/O が出る。鮮度は親の列挙に揃える |
| ネットワークドライブだけ確認しない | **採らない。** 要望者の保存先を問わず効くほうがよく、負荷は「見えている行・2 本・取消・展開優先」で抑える。実行時のドライブ種別で動作を変えない |
| 未確認の ▶ を薄くする | **採らない (既定案)。** ローカルでは確認がすぐ終わり、薄い ▶ が濃い ▶ / 空白へ毎回変わってちらつく。未確認は今と同じ ▶ のまま。表示の形を利用者が変えたい場合はここだけ差し替えられる |
| 確認中はペインをモーダルにする | 対象外。確認は表示だけの受動処理で、利用者の操作と食い違う状態を持たない |

## 6. UI 応答性 (ui-responsiveness §4)

- UI スレッドが新たに行うのは、描画範囲の key の作成 (行の path を正規化、表示行数ぶん)、集合の照合、
  node 状態からの矢印の導出だけ。FS 照会・`read_dir`・`metadata`・`is_dir` は無い。
  key の作成は前回の `probe_window` と同じなら照合を省く。`visible_rows_indexed` の既存の正規化 key を使えるなら再利用する。
- 走査は既存の `folder-pane-scan` スレッド。確認は同時 2 本まで。完了の採用は既存の 1 パス 4 件の予算に含める。
- `has_pending()` は確認中も true になるので、既存の `request_repaint_after(80ms)` が続く。確認が終われば止まる。
- perf: 確認の開始・採用を `folder_pane` の `probe_enqueue` / `probe_settled` (path・成功・子の有無) として記録する。
  列挙そのものは既存の `scan_subfolders` (ms・件数・cancel) に出る。

## 7. テスト計画

state 単体 (`src/folder_pane/refresh_tests.rs` か新しい test module) では fake の scan backend を使い、
ホストのドライブを読まない。App / UI のテストでは既存の `test_scan_subtree` か tmp の木を使う。

1. **導出の表**: §3.1 の 5 行それぞれで `has_children_or_unknown` が期待どおり。error・設定違い・cache 無しが ▶。
2. **確認の対象**: `probe_window` に 開いた行・閉じた行・root・未作成の子 を混ぜ、閉じた行だけが `Queued` になる。
   画面外の行は確認しない。
3. **展開優先と同時数**: `demand` に `Queued` / `Running` がある間は確認が始まらない。確認の worker は 2 本まで。
   取消済みでスレッドが残っている間は 3 本目を始めない (held backend で確かめる)。
4. **取消**: `Running` の行が `probe_window` から外れると取消され、その結果は採用されない。
5. **スクロールの出入り**: `Settled` の行が画面外へ出て戻っても再列挙しない (backend の呼び出し回数)。
6. **親の採用で子を確かめ直す**: 親の列挙を採用すると、`demand` に居ない子の `Settled` が `Unverified` になり、
   見えていれば再確認される。表示は旧 cache のまま (再確認中も空白のまま)。
7. **外部追加で再び開ける**: 葉の行 (空白) について、外で子フォルダを作った後、(a) その行の `observe_accepted_folder`、
   (b) 親を閉じて開き直す、(c) → キー、(d) ダブルクリック、のそれぞれで子が見つかり ▶ / ▼ になる。
   既存 `actual_folder_pane_empty_branch_can_collapse_and_mouse_reexpand_after_external_add` はこの新しい不変条件に書き換える
   (閉じた後に空白になること、外部追加後に上の入口で見つかること)。
8. **失敗と取消は「無い」にならない**: error・取消の行は ▶ のまま。同じ表示機会で再投入しない。
9. **隠し項目**: 隠しフォルダだけを持つフォルダが、隠し非表示では空白、表示では ▶。設定変更直後は ▶ に戻る。
10. **spinner と警告**: 確認中・確認失敗の閉じた行に spinner / 「!」が出ない。開いた行は従来どおり。
11. **表示の停止**: `suspend_display`・`select_drive`・`reload_for_active` で確認が取り消され、`probe` が空になる。
12. **再描画**: `set_probe_window` が新しい確認を積んだら、描画側が再描画を要求する (handler-level)。
13. **既存テスト**: `label_double_click_scenario` の「empty branches retain the arrow too」など、空の枝に ▶ を前提にした
    assert を新しい表に合わせる。前提が変わるだけで、ダブルクリックの開閉・移動の判定は変えない。
14. **UI スナップショット**: ▶ の行・空白の行・▼ の空の行を並べた `folder_pane_children_{light,dark}` を追加し、
    目で確かめる。既存の行を使うスナップショットは `has_children_or_unknown: true` のままなので変わらない想定。

## 8. 変更範囲と担当

- 実装 (Codex GPT-6.1 Sol / high): `src/folder_pane.rs` (probe 需要・導出・優先度・同時数・親採用時の未確認化・
  test helper)、`src/ui_folder_pane.rs` (描画範囲の報告と再描画、行の `loading` / `error` の条件は state 側で導出)、
  テスト (`src/folder_pane/refresh_tests.rs`、`src/ui_folder_pane.rs` の tests、`src/app/folder_pane_refresh_tests.rs`、
  `tests/ui_snapshot.rs` 系の該当箇所)。
- 文書 (設計担当が更新): 本書、[folder-tree-refresh-plan.md](folder-tree-refresh-plan.md) §5.1 の 5 と §9.5 への注記、
  [async-architecture.md](async-architecture.md) の `folder-pane-scan` 行、[ui-responsiveness.md](ui-responsiveness.md) §4、
  [README.md](README.md) の索引、マニュアル `tut-navigation.html` の「空の枝も矢印で閉じて開き直せます」の段落、バックログ §1.941。
- 永続データ・設定・キー割り当ては変えない。detached viewer・viewport の述語には触れない (ペインは main chrome 所有)。
- 製品ページ・プライバシーの記述に影響しない (通信・保存を足さない)。

## 9. 未決事項

- **表示の形**: 既定案は「確かめた葉は矢印なし、未確認・読めない行は今と同じ ▶」(エクスプローラーと同じ考え方)。
  利用者が別の形 (未確認を薄くする等) を望めば §3.1 の描画だけ差し替える。
- **ネットワークドライブ**: 既定案はローカルと同じ規則で確かめる。NAS で負荷が気になると分かれば、
  ドライブ単位で確かめない選択肢を後から足せる (このときも未確認は ▶)。
- サブ PC での確認候補: 子あり・子なし・隠しだけ・読めないフォルダ、外での追加・削除後の各入口、
  大量のフォルダ (数千) を開いてスクロール、遅い保存先 (あれば NAS)。

## 10. 設計レビュー・実装・検証記録

(独立レビューと実装の結果を追記する)
