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

設計レビュー r1〜r4 (§10) の指摘を反映した版 (r5)。

### 3.1 状態は既存の node から導く (新しい持ち主を作らない)

子の有無を node の外の bool・件数・専用 cache として保存しない。行の `has_children_or_unknown` は node の
`cache` (`Option<CachedListing>`) と `scan` (`NodeScan`) から、描画のたびに導く (FS 照会なし)。
`CachedListing` に **`visible_child_seen: bool`** を 1 つ足す (§3.2)。これは「この空の列挙の後に、表示される子フォルダを
見た」という、同じ列挙に付いた古さの印で、新しい完全な列挙で置き換えると消える。

| node の状態 | `has_children_or_unknown` | 閉じた行の矢印 |
| --- | --- | --- |
| node が無い / `cache` が無い | true | ▶ (未確認) |
| `cache.options` が現在の `listing_options` と違う | true | ▶ (未確認) |
| `scan` が `Settled { error: Some(_) }` | true | ▶ (読めない) |
| `cache.children` が空でない、または `cache.visible_child_seen` | true | ▶ |
| 上のどれでもなく `cache.children` が空 | **false** | 空白 |

- **表は `scan` の `Unverified` / `Queued` / `Running` (取消後を含む) では `cache` だけで決まる。**
  同じ設定の空の `cache` があれば、再確認中も再確認を取り消した後も空白のまま。`cache` が無ければ ▶。
  §1.686 と同じ「旧 cache を描いたまま裏で確かめる」で、再確認のたびに矢印が点滅しない。
- 隠し項目の設定は `children` に反映済み。隠しフォルダだけを持つフォルダは、隠しを表示しない設定では空白、
  表示する設定では ▶。並び・隠し項目の変更で `options` が変わると一度 ▶ に戻り、確かめ直す (まれな操作なので許容)。
- 開いた行は今までどおり `expanded` で ▼ を出す (`expanded || has_children_or_unknown`)。空の枝を開いても ▼ が残り、閉じられる。

### 3.2 閉じた行の確認 (probe) は早期終了する

閉じた行を調べる走査は、展開時の完全な列挙ではなく **確認専用の走査** にする (`folder-pane-scan` worker、
`read_dir` + `entry.file_type()` + 既存の `try_classify_dir_entry`、内部 entry の除外は同じ)。

- 隠し項目の設定で **表示される子フォルダを 1 つ見つけた時点で打ち切り**、結果は「子あり」。
- 最後まで読んで表示される子フォルダが無ければ、結果は **空の完全な列挙** (`CachedListing`、`children` は空、
  `membership` は隠しを含む実在の子フォルダ)。これは展開時の列挙と同じ型・同じ意味なので、そのまま `cache` に入れる。
- 読んだ entry が **上限 (20,000 件) を超えたら打ち切り、結果は「分からない」** として扱う (読めないときと同じく ▶)。
  画像だけのフォルダは葉を証明するのに全 entry を読む必要があり、遅い保存先での 1 件あたりの時間をこの上限で抑える。
  上限は名前付き定数にする。上限に達した行は同じ表示機会では再確認しない (§3.5)。
- 取消・部分列挙・分類失敗は成功にしない (§1.686 の完全 scan の規則をそのまま使う)。

採用 (`poll_pending`、UI スレッド) は結果に応じて次だけを行う。どれも children の複製をしない。

| 確認の結果 | `cache` | `scan` |
| --- | --- | --- |
| 空の完全な列挙 | 置き換える (`visible_child_seen` は false)。**従来の採用と同じく `prune_missing_children` と cursor 修復を行う** | `Settled { options, error: None }` |
| 子あり | **捨てない。** 既存の `cache` の `children` が空なら `visible_child_seen = true` にする (空白から ▶ へ)。空でなければ何もしない (開いたときの即時表示を保つ)。`cache` が無ければ無いまま | `Settled { options, error: None }` |
| 分からない (上限超過) / 読めない | 変えない | `Settled { options, error: Some(..) }` |

- **空の完全な列挙は不在の根拠なので、採用した時点で従来どおり整理する。** 整理を開くときまで延ばすと、
  「確認で消えたと分かった子が同じ名前で作り直された後に開く」順序で、新しい列挙に同じ名前が在るため旧子孫の cache・展開意図が
  残って表示される (r3 指摘)。§1.686 §5.2 の「消失を確認した同じ path の再作成は新しい placeholder から取る」を守るため、境界は採用時に置く。
- **整理の費用は `prune_missing_children` の側で抑える。** 現在は resident node ごとに `path.ancestors()` と `path_eq` で直下の子を
  求めている。これを、node の正規化 key (`normalize_keep_drive`、小文字・`/` 区切り) が親の判定用 prefix で始まるかの文字列比較
  (割り当てなし) で先にふるい、子孫だけ直下の子を求める形にする。展開時の採用も同じ関数なので一緒に軽くなる。
  **判定用 prefix は末尾の `/` がちょうど 1 個になるように作る。** `normalize_keep_drive` は末尾の区切りを残すので、ドライブ root
  `C:\` の key は `c:/` で、単純に `/` を足すと `c://` になり直下の子に一致しない。永続 key の正規化規則は変えない。
  1 パスの採用は既存の 4 件まで。費用は「resident node 数 × 4 回の前方一致」に、前方一致を通った子孫の直下の子の判定・
  membership 照合・退役と cursor 修復が加わる。前方一致は無関係な node の費用を下げるだけで、処理時間の上限ではない。
  実装時に、無関係な node が多い場合と整理対象の子孫が多い場合の採用時間を測る (§7-16)。
- **「子あり」の採用では整理も cursor 修復もしない。** 早期終了の結果は完全な列挙ではなく、不在の根拠にならない。
  node 1 つの書き換えだけ。
- 既存の `cache` の `children` / `membership` (隠しフォルダや既知の不在の根拠) は、確認の採用で失わない。
  `reveal_active` / `reachable` の判断は従来どおり完全な列挙だけに基づく。
- 「子あり」を表す走査の状態は足さない。`cache` が無い + `Settled` という既存の組み合わせで「確かめたので、同じ表示機会では
  読み直さない」を表し、表示は ▶ になる。`visible_child_seen` は空の `cache` が既にある場合だけ使い、再確認中
  (`Unverified` 等) も ▶ を保つ (空白へちらつかない)。保持量は、葉の行の `membership` (隠しフォルダ分) だけ増える。

### 3.3 確認の需要と、現在のツリーへの資格照合

`FolderPaneState` に次を足す。

- `probe_window: Vec<String>` — 直近の描画で `show_rows` が描いた行の key (表示順)。`render_folder_pane_tree` が
  `show_rows` の `range` から作り、描画の後に `set_probe_window` で渡す。前回と同じなら何もしない。
  これは「どの行が画面に映ったか」という報告で、確認してよいかの判定には単独で使わない。
- `probe: HashSet<String>` — 確認の需要。**`reconcile_probes()` が、現在のツリーと照合して作り直す**:
  `probe_window` の key のうち、**いまの `visible_rows` (選択ドライブの root から展開をたどって到達できる行) に在り**、
  閉じていて、`demand` に居ないものだけ。親を閉じた・ドライブが (自動追従も含めて) 変わった・枝が消えた (prune) 後に
  前回の窓に残っている行は、ここで外れる。
- `reconcile_probes()` は `reconcile_demand()` の末尾で必ず呼ぶ (sync・採用・prune・ドライブ変更の後は既に
  `reconcile_demand` を通る)。`set_probe_window` も窓が変わったときに呼ぶ。`reconcile_demand` が既に計算した
  `visible_rows` の key 集合を渡して再計算を避ける。
- 遷移:
  - `probe` に入った node が無ければ `ensure_node` で placeholder を作る。
  - `probe` に居て `scan` が `Unverified`、または `Settled { options }` が現在の設定と違うものを `Queued` にする。
    同じ設定の `Settled` は (成功でも失敗でも) 再投入しない。
  - **`probe` から外れた node のうち、`demand` に居ないもの** で `Queued` / `Running` のものを `Unverified` にする
    (private Receiver の drop と cancel)。**`demand` に移った node には触れない**。`reconcile_demand` が直前に作った
    `Queued` (展開の要求) を、確認の取消で消さないため。
  - `Settled` のまま外れた node は `Settled` のまま残す。スクロールで出入りするたびに読み直さない (§3.5)。
- `poll_pending` は `demand ∪ probe` に居る node の完了だけを採用する。どちらにも居ない完了は従来どおり捨てる。
  確認の完了の採用の前に、その node が今も `probe` に居ることを確かめる (旧窓・旧ドライブの結果を採用しない)。
- `suspend_display`・`select_drive`・`reload_for_active`・選択ドライブの消失では `probe_window` も空にする
  (既存の `cancel_pending` が走査を取り消す)。自動追従のドライブ変更は上の資格照合で外れる。
- **`set_probe_window` が新たに `Queued` を作ったら true を返し、描画側は `ctx.request_repaint()` する。**
  確認の開始は次のパスの `poll_pending` → `start_queued` なので、要求しないと入力が来るまで始まらない。

### 3.4 優先度・同時数

- `start_queued` は従来どおり `demand` の `Queued` を先に開始する (1 パス 4 件、浅い順)。
- **`demand` に `Queued` / `Running` が 1 件でも残っている間は、確認を開始しない。** 利用者が開いた枝の列挙が先。
- 確認は `probe_window` の表示順 (上から) に開始する。**同時に生きている確認の worker は 2 本まで。**
  数え方は「スレッドが終わるまで」とし、取消済みでも `read_dir` の中で止まっているスレッドを数に含める
  (`Arc<AtomicUsize>` を開始時に増やし、worker の終わりで guard が減らす)。遅い NAS で速くスクロールしても、
  取消されたスレッドが積み上がらない。
- 採用の予算は既存の 1 パス 4 件を共有する。確認の採用は §3.2 のとおり、「子あり」は node 1 つの書き換え、空の完全な列挙は従来の採用 (前方一致でふるった prune を含む)。
- 確認中の行に spinner を出さない。`row.loading` は `demand` に居て `Queued` / `Running` のときだけ。
  `row.error` (警告色と「!」) も `demand` に居る node だけ。確認の失敗・上限超過は ▶ を残すだけで、閉じた行に警告を出さない。
  これまで閉じた行の `scan` が `Settled` になることは無かったので、展開中の行の見た目はこれまでと同じ。
- **カーソルの追従 (`FollowingRefresh`) は `demand` の走査だけを待つ。** 既存の `has_pending()` は再描画の要否
  (確認を含む全走査) に使い続け、`render_folder_pane_tree` の `FollowingRefresh` の判定には新しい
  `has_demand_pending()` を使う。確認の採用は行の集合を変えない (閉じた行の子は表示されない) ので、追従の理由にならない。
- ネットワークドライブもローカルと同じ規則で調べる。ドライブ種別で分けない (§5)。

### 3.5 鮮度と再確認の入口

**閉じた行の確認結果は、親の列挙と同じだけ新しい** とみなす。監視はしない (§1.686 §9.5 の見送りを維持)。

- **親の列挙 (完全な列挙) を採用したら、その直下の子のうち `demand` に居ない node に、既存の `request_recheck`
  と同じ遷移を掛ける**: `Running` は `FollowUp::Recheck` (旧完了は採用せず、終わったら一度だけ確かめ直す)、
  `Queued` はそのまま、それ以外は `Unverified`。見えていれば `reconcile_probes` が確かめ直す。表示は旧 cache のまま。
  これで「子の確認が空を返す → 外で孫が増える → 親の再列挙を採用 → 子の旧確認が遅れて完了」の順序でも、
  子は確かめ直される (同じ poll で親から処理する場合も同じ)。
- 親の列挙が走るのは既存の再照合の入口すべて: 親を開き直したとき、ツリーやメイン画面へ戻ったとき (表示の再参加)、
  ドライブを選び直したとき、一覧が外部の変更を受理したとき (`observe_accepted_folder(親)`)、
  現在地の名前の再クリック (`recheck_displayed`)、並び・隠し項目の変更。
- 矢印の消えた行そのものの再確認:
  - **その行へ移動する (現在地になる)。** `sync_to_active` で現在地が変わったとき (`changed`)、現在地の node に `request_recheck` を掛ける
    (node があり、`demand` に居ないときだけ。node を新しく作らない。開いている枝 (`demand`) へ移動したときに列挙し直して
    spinner を出すと、今の移動の見た目が変わるので対象外にする。開いている枝の鮮度は既存の入口のまま)。通常の移動では `observe_accepted_folder` は呼ばれない (呼ぶのは一覧の外部変更の
    再走査の受理と §1.464 の転送完了だけ) ので、移動そのものを入口にする。費用は移動 1 回につき確認 1 件 (見えていれば)。
  - **現在地の名前の再クリック** (`recheck_displayed`、§1.828) は、表示中の `demand` に加えて現在地の node も確かめ直す。
  - 一覧が外部の変更を受理したとき (`observe_accepted_folder(その行)`)。
  - ダブルクリックまたは → キーで展開する (従来どおり `demand` に入って列挙する。子があれば ▼ の下に出る)。
  - 親を閉じて開き直す、↻。
- `demand` から外れた node は従来どおり `Unverified` にする (§1.686 §5.1 の 4)。閉じた直後に見えていれば一度確認が走る
  (早期終了の確認 1 件。表示は旧 cache のまま。子ありなら既存の cache を残す)。外れたときの遷移を変えずに済む。
- 同じ表示機会では、確認の失敗・上限超過を再試行しない。上の入口 (親の再列挙など) で一度だけ確かめ直す。

これで §1.686 §5.1 の 5「以前 empty と分かった非監視の collapsed leaf は矢印を残す」を、
「親の列挙と同じ鮮度で確かめた leaf は矢印を消し、親の再照合の入口で確かめ直す」に改める。
§9.5 の「非監視の expanded empty にも collapse 矢印を残す」は維持する。

### 3.6 失敗と取消

- 読み取り失敗 (アクセス拒否など) と上限超過は `Settled { error }` で終端し、▶ を残す。ログは既存の
  `folder pane scan failed` (上限超過は理由を区別できる文言にする)。**まれな失敗は割り切り (ログ + ▶ を残す)。**
- 取消・部分列挙は成功にしない。取消は表示を変えない (§3.1 の表のとおり `cache` だけで決まる)。
- スレッドを作れない失敗も既存どおり `Settled { error }`。

## 4. lifecycle

| 遷移 | 確認 (probe) の扱い |
| --- | --- |
| ペインの表示 / 再表示 | `suspend_display` で空にした `probe_window` を次の描画で作り直す。root と展開中の親が再列挙され、その採用で見えている子が確かめ直される |
| スクロール | 画面に入った閉じた行で未確認のものだけ確認する。画面外へ出た `Queued` / `Running` は取消。`Settled` は保持 |
| 親を開く | 親が `demand` に参加して列挙 → 採用で子に `request_recheck` 相当 → 見えていれば確認 |
| 親を閉じる | 子の行が `visible_rows` から消えるので、資格照合で `probe` から外れて取消 (次の描画を待たない) |
| 閉じた行を開く (→ / ダブルクリック) | `demand` に入って列挙。確認中だった走査は `reconcile_demand` の `Queued` で置き換わり、`reconcile_probes` はそれを消さない |
| 開いた行を閉じる | `demand` を離れ `Unverified` (従来)。見えていれば一度確認 |
| 現在地の変更・自動展開・自動のドライブ変更 | 既存の `reveal_active` / `reconcile_demand` のまま。現在地が変わったら、`demand` に居ない現在地の node に `request_recheck` (§3.5)。末尾の `reconcile_probes` が現在のツリーと照合する |
| 一覧の受理通知 (`observe_accepted_folder`) | 従来の `request_recheck` のまま。親の再列挙の採用で子も確かめ直す |
| 並び・隠し項目の変更 | `cancel_pending` → 全 `Unverified`。cache の `options` が古いので ▶ に戻り、見えている行から確かめ直す |
| 枝の消失 (prune) | 消えた node は `nodes` からも `probe` からも外れる (資格照合)。走査は既存の退役で取消 |
| ドライブ選択 / ↻ / ドライブ消失 | `probe_window` と `probe` を空にする。↻ は node ごと捨てる (従来) |
| アプリ終了 | 既存の Receiver drop と cancel。UI は join しない |

## 5. 簡素化の検討 (CLAUDE.md「設計の簡素化」)

| 検討した手 | 結論 |
| --- | --- |
| 子の有無を別の状態 (bool・件数・専用 cache) で持つ | **採らない。** 同じ意味を 2 か所に書くと食い違う。`node.cache` を唯一の持ち主にし、表示は導出する |
| 閉じた行も展開時と同じ完全な列挙をする (r1 の案) | **採らない (r1 レビュー)。** 子フォルダが多い行を確認するたびに子の一覧を全部読み、UI スレッドで複製・保持することになり、スクロールだけで保持量が積み上がる |
| 早期終了の結果「子あり」を新しい状態として持つ | **採らない。** 「`cache` なし + `Settled`」の既存の組み合わせで「確かめた・▶」を表せる。空の完全な列挙だけを `cache` に入れる |
| `FindExSearchLimitToDirectories` で directory だけ列挙 | **採らない。** 対応しないファイルシステムでは黙って無視されるため、directory 以外が混ざらない保証にならず、結局は全 entry の分類が要る |
| フォルダの監視で鮮度を保つ | **採らない。** §1.686 §9.5 と同じ理由。親の再照合の入口に乗せる |
| スクロールで画面に入るたびに確かめ直す | **採らない。** 遅い保存先でスクロールのたびに I/O が出る。鮮度は親の列挙に揃える |
| ネットワークドライブだけ確認しない | **採らない (既定案)。** 要望者の保存先を問わず効くほうがよく、負荷は「見えている行・早期終了・2 本・entry 上限・取消・展開優先」で抑える。実行時のドライブ種別で動作を変えない |
| 未確認の ▶ を薄くする | **採らない (既定案)。** ローカルでは確認がすぐ終わり、薄い ▶ が濃い ▶ / 空白へ毎回変わってちらつく。未確認は今と同じ ▶ のまま |
| 確認中はペインをモーダルにする | 対象外。確認は表示だけの受動処理で、利用者の操作と食い違う状態を持たない |

## 6. UI 応答性 (ui-responsiveness §4)

- UI スレッドが新たに行うのは、描画範囲の key の作成 (表示行数ぶん)、現在の行集合との照合、node 状態からの矢印の導出、
  確認の採用 (§3.2 の表。空の完全な列挙の prune は key の前方一致で子孫だけを処理) だけ。FS 照会・`read_dir`・`metadata`・`is_dir` は無い。
  key は `visible_rows_indexed` が既に作った正規化 key を再利用し、窓が前回と同じなら照合を省く。
- 走査は既存の `folder-pane-scan` スレッド。確認は早期終了・entry 上限付きで、同時 2 本。採用は既存の 1 パス 4 件の予算に含める。
- `has_pending()` は確認中も true になるので、既存の `request_repaint_after(80ms)` が続く。確認が終われば止まる。
  カーソル追従は `has_demand_pending()` だけを見る (§3.4)。
- perf: 確認の開始・採用を `folder_pane` の `probe_enqueue` / `probe_settled` (path・結果の種類・ms・読んだ entry 数) として記録する。

## 7. テスト計画

state 単体 (`src/folder_pane/refresh_tests.rs` か新しい test module) では fake の backend を使い、ホストのドライブを読まない。
**test backend の契約**: 既存の `TestScanBackend` に走査の種類 (展開の列挙 / 確認) を渡し、結果は「列挙」か「確認の結果」を返す形に広げる。
既存の `test_scan_subtree` と `test_hold_next_scan` は両方の種類に効く (確認には、列挙結果から子あり / 空の完全な列挙を導く)。
確認だけを止めたい・偽りたいテストは種類で分岐する。製品の早期終了は backend ではなく §7-2 の実走査で確かめる。App / UI のテストでは既存の `test_scan_subtree` か tmp の木を使う。順序は held backend や
channel で決め、sleep に頼らない。

1. **導出の表**: `cache` なし / 空 / 非空 / 設定違い と、`scan` の `Unverified` / `Queued` / `Running` / 取消後 /
   `Settled` 成功 / `Settled` 失敗 を交差させ、§3.1 のとおりになる (空の cache は再確認中・取消後も空白、失敗は ▶)。
2. **確認の走査 (製品の走査関数を実 tmp の木で)**: 表示される子が 1 つ → 子あり、隠しだけ → 隠し非表示で空の完全な列挙・表示で子あり、
   ファイルだけ → 空の完全な列挙、取消 → 成功にならない。**早期終了**: 読んだ entry 数 (走査の stats) で、最初に見つけた表示対象の
   子より後を読まないことを確かめる。**上限の境界**: 上限を引数で小さくした内部関数で、上限ちょうどは成功・1 件超過は「分からない」、
   隠し・内部 entry・ファイルも上限に数えることを確かめる (製品は名前付き定数を渡す)。
3. **採用**: §3.2 の表の 3 行。子ありは cache を捨てず、空の cache には `visible_child_seen` を立てて ▶ (再確認中も ▶)、
   非空の cache は残す (開いたとき即時に子が出る)。「子あり」の採用では prune・cursor 修復が走らない。
   回帰: 親の完全な列挙で消えた active の祖先・隠しの子がある状態で、閉じた親を確認 (子あり) してから開き直しても、
   その祖先を作り直して先行走査しない。隠しの子の membership と、通常の cache の即時表示は保たれる。
   回帰 (r3): `P/C/old` を展開 → `P` を閉じる → `C` を削除 → `P` の確認が空の完全な列挙を採用 (このとき `C` 以下の node・展開意図・
   cursor が整理される) → `C/new` を作り直す → `P` を開く、で旧 `C/old` が表示されず、`C` は新しい placeholder から列挙される。
   prune の前方一致: `aaa` と `aaa2` のような接頭辞が同じ兄弟を消さない。ドライブ root (`C:\`、key `c:/`) の直下で消えた子とその子孫を
   整理する (root の再照合の回帰)。
4. **資格照合**: `probe_window` に 開いた行・閉じた行・root・未作成の子 を混ぜ、閉じた行だけが `Queued` になる。
   親を閉じた後・自動追従でドライブが変わった後・prune の後、旧窓に残る行は確認されず、走行中の確認は取り消されて採用されない。
5. **展開優先と移行**: `demand` に `Queued` / `Running` がある間は確認が始まらない。確認中の行を → で開くと、
   追加の sync なしに `demand` の走査が開始できる (`reconcile_probes` が `demand` の `Queued` を消さない)。
6. **同時数**: 確認の worker は 2 本まで。取消済みでスレッドが残っている間は 3 本目を始めない (held backend)。
7. **スクロールの出入り**: `Settled` の行が画面外へ出て戻っても再走査しない (backend の呼び出し回数)。
8. **親の採用で子を確かめ直す**: 子が `Settled` / `Queued` / `Running` のそれぞれで親の列挙を採用し、`Running` の旧完了は採用されず
   一度だけ確かめ直す。親と子の完了が同じ poll で届く場合と、親が先・子が先の両方の順序で、外部で増えた孫が反映される。
9. **外部追加で再び開ける**: 葉の行 (空白) について、外で子フォルダを作った後、(a) その行へ移動する (現在地の変更)、
   (a') 現在地の名前の再クリック (`recheck_displayed`)、(a'') その行の `observe_accepted_folder`、
   (b) 親を閉じて開き直す、(c) → キー、(d) ダブルクリック、のそれぞれで子が見つかり ▶ / ▼ になる。
   既存 `actual_folder_pane_empty_branch_can_collapse_and_mouse_reexpand_after_external_add` はこの新しい不変条件に書き換える。
10. **失敗は「無い」にならない**: cache の無い行の失敗・上限超過・取消は ▶ のまま。同じ表示機会で再投入しない。
11. **spinner と警告**: 確認中・確認失敗の閉じた行に spinner / 「!」が出ない。開いた行は従来どおり。
12. **カーソル追従**: 確認だけが残っている状態で `FollowingRefresh` に入らない (または `demand` の完了で抜ける)。
    確認の採用で行集合が変わらず、再び中央寄せされない。
13. **表示の停止と再描画**: `suspend_display`・`select_drive`・`reload_for_active` で確認が取り消され、`probe` が空になる。
    `set_probe_window` が新しい確認を積んだら、描画側が再描画を要求する (handler-level)。
14. **既存テスト**: `label_double_click_scenario` の「empty branches retain the arrow too」など、空の枝に ▶ を前提にした
    assert を新しい表に合わせる。前提が変わるだけで、ダブルクリックの開閉・移動の判定は変えない。期待値を緩めて通さない。
15. **UI スナップショット**: `draw_folder_pane_refresh_snapshot_fixture` の「空フォルダ（折りたたみ後）」を空白に変え、
    「未確認・子あり（折りたたみ）」の ▶ の行を足す。`folder_pane_refresh_{light,dark}` を更新し、目で確かめる。
16. **採用時間の計測**: resident node が多く (例: 1 万) 整理対象が無い場合と、整理対象の子孫が多い場合で、1 回の採用
    (`poll_pending` の 1 件分) にかかる時間を測る test (無視指定の計測でもよい) を置き、結果を本書 §10 に記録する。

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
- **ネットワークドライブ**: 既定案はローカルと同じ規則 (早期終了・entry 上限・2 本) で確かめる。NAS で負荷が気になると分かれば、
  ドライブ単位で確かめない選択肢を後から足せる (このときも未確認は ▶)。
- サブ PC での確認候補: 子あり・子なし・隠しだけ・読めないフォルダ、外での追加・削除後の各入口、
  大量のフォルダ (数千) を開いてスクロール、遅い保存先 (あれば NAS)。

## 10. 設計レビュー・実装・検証記録

### 設計レビュー r1 (2026-12-04、GPT-6.1 Sol / xhigh、read-only、`1a907a277`) — REVISE

指摘 6 件。設計担当がコードで確かめ、すべて採用して r2 (本書 §3〜§7) に反映した。

| 指摘 | 判断 | r2 の対応 |
| --- | --- | --- |
| P2 前回の描画範囲だけでは、親を閉じた後・自動のドライブ追従 (`resolve_follow_position`)・prune の後の旧行を確認・採用し得る | 正しい。描画より前に sync / poll が走る | §3.3 で `probe` を現在の `visible_rows` と照合して作り直し、採用前にも `probe` 在籍を確かめる。§7-4 |
| P2 親の採用で `Settled` だけを未確認にすると、走行中の子の旧完了が採用され、外で増えた孫を取りこぼす | 正しい | §3.5 で子に `request_recheck` と同じ遷移 (`Running` は `FollowUp::Recheck`)。§7-8 で両順序 |
| P2 `reconcile_demand` の末尾で確認の取消をすると、直前に作った展開の `Queued` を消す | 正しい (`reconcile_demand` は需要集合の更新前に `Queued` を作る) | §3.3 で取消は `demand` に居ない node だけ。§7-5 |
| P2 2 本の制限だけでは巨大フォルダの処理量・保持量を抑えられず、採用で children を UI スレッドで複製する | 正しい | §3.2 を早期終了 + entry 上限に変更。「子あり」は新しい状態を作らず `cache` なし + `Settled` で表す |
| P2 `has_pending()` が `FollowingRefresh` の判定にも使われ、確認だけで追従が続く | 正しい (`ui_folder_pane.rs` の `FollowingRefresh` の判定) | §3.4 で `has_demand_pending()` を分ける。§7-12 |
| P3 取消時の表示規則とテストの期待が食い違う | 正しい | §3.1 に「Unverified / Queued / Running / 取消後は cache だけで決まる」と明記。§3.6・§7-1・§7-10 を揃えた |

### 設計レビュー r2 (同じセッション、`5e11bb436`) — REVISE

r1 の scope 照合・需要移行・親からの再確認・追従待ち・取消表示は閉じたと確認された。残り 3 件を採用して r3 に反映した。

| 指摘 | 判断 | r3 の対応 |
| --- | --- | --- |
| P2 「子あり」で空の cache を捨てると、隠しの membership や消えた active 祖先の不在の根拠を失い、`reveal_active` / `reachable` が未列挙として先行走査し得る | 正しい | §3.2 で cache を捨てず、`CachedListing.visible_child_seen` を立てる。§7-3 に回帰 |
| P2 空の確認結果の採用で `prune_missing_children` が resident node 全体を葉ごとに走査する | 正しい | §3.2 で確認の採用では prune・cursor 修復をしない。整理は開いたときの完全な列挙の採用で従来どおり |
| P3 test backend の差し替え契約と、製品の早期終了・上限境界の検証が無い | 正しい | §7 の冒頭に backend の契約、§7-2 に stats での早期終了と上限境界 |

### 設計レビュー r3 (同じセッション、`b3cc7abe7`) — REVISE

r2 の 3 件は閉じたと確認された (`visible_child_seen` による完全な列挙の保持、backend・境界テストの契約は妥当)。

| 指摘 | 判断 | r4 の対応 |
| --- | --- | --- |
| P2 確認の採用で prune を延ばすと、確認で不在と分かった子が同じ名前で作り直された後に開いたとき、旧子孫の cache・展開意図が残って表示される (§1.686 §5.2 の不変条件に反する) | 正しい | §3.2 で空の完全な列挙の採用時に従来どおり prune・cursor 修復を行う。費用は `prune_missing_children` を key の前方一致でふるう形にして抑える。「子あり」では整理しない。§7-3 に再作成の回帰 |

### 設計レビュー r4 (同じセッション、`aea5ca057`) — REVISE

r3 の指摘は閉じたと確認された。

| 指摘 | 判断 | r5 の対応 |
| --- | --- | --- |
| P2 `親の key + "/"` ではドライブ root (`c:/`) の配下が `c://` になって一致せず、共有関数の root の再照合で消失 node が残る | 正しい (`normalize_keep_drive` は末尾の区切りを残す) | §3.2 に判定用 prefix は末尾の `/` を 1 個にすると明記。§7-3 に root 直下の回帰 |
| P3 採用の費用説明に、前方一致を通った子孫の処理と cursor 修復が入っていない | 正しい | §3.2 の費用の説明を直し、§7-16 に採用時間の計測を追加 |

### 設計レビュー r5 (同じセッション、`a1893df0b`) — ACCEPT

r4 の 2 件は閉じ、新たな指摘なし。回帰テストと採用時間の実測は実装時の検証事項とされた。設計担当は r5 を実装の正本とする。

### 実装前の前提照合での追補 (2026-12-04、設計担当)

r5 の §3.5 は「その行を開く → 一覧が受理 → `observe_accepted_folder`」を再確認の入口に挙げていたが、コードを確かめると
`observe_accepted_folder` は `poll_external_rescan` の受理 (`app.rs`) と §1.464 の転送完了 (`ui_dialogs/file_organize.rs`) だけから
呼ばれ、通常の移動では呼ばれない。§3.5 に「現在地が変わったら現在地の node を `request_recheck`」と「名前の再クリックで現在地も
確かめ直す」を足し、§4・§7-9 を合わせた。実装のレビューでこの追補も確認対象にする。
実装を読んだ後、移動での再確認は `demand` に居ない現在地だけに絞った (開いている枝へ移動するたびに列挙し直して spinner を出すと、
今の移動の見た目が変わるため)。名前の再クリックは従来どおり `demand` も確かめ直す。


### 実装の記録 (2026-12-05、設計担当)

- §7-16 の採用時間 (`probe_empty_adoption_timing_with_ten_thousand_resident_nodes`、無視指定。共有 runner の nextest、
  test 用の最適化なしビルド、開発機): resident node 10,002 で整理対象なし 2.1 ms、同じ数がすべて整理対象の子孫 29.1 ms
  (1 回の採用)。後者は 1 万の子孫を退役させる場合で、葉の確認では整理対象はほぼ無い (前者に近い)。
- 実装の独立レビュー r1 (別の Sol xhigh セッション): P2 スナップショットの基準 PNG が旧表示のまま (設計担当が再生成・目視する予定だった分)、
  P3 probe 窓を作るのに毎描画で全論理行を走査していた → `show_rows` の範囲から直接 key を作る形に修正 (b95cbdee2)。
- スナップショット更新時に、確定した葉の行の矢印欄が名前の無い `Button` (`" "`) のまま残っていたことが、egui_kittest の
  アクセシビリティ検査で分かった (今まで葉の分岐は通らなかった)。葉では矢印欄を領域の確保だけにする。
  キーボードの focus 対象にもならない。葉の矢印欄のクリックは移動・展開をせず、直前の名前クリックとの連続判定を切るだけ (e82ec2a37)。
  スナップショットは「未確認・子あり (折りたたみ)」の行を足して更新し、明暗とも目視した (8a7941fc7)。
- 実装の独立レビュー r2 (r1 と同じレビューセッション): r1 の 2 件は解消、新たな指摘なし。**ACCEPT** (2026-12-05)。
- 関連テスト: `cargo nextest run -p mimageviewer --lib -E 'test(/folder_pane/)'` 320 件成功、
  `ui_snapshot::folder_pane_refresh` 2 件成功 (共有 runner)。本体 lib の全件はブランチでは流していない (master 取り込み後に統括)。
- 実機の確認は未実施 (サブ PC への依頼キットを統括へ渡す)。

### サブ PC での確認 (2026-12-05、観測者はサブ PC の Claude、版 712b978e6、exe ハッシュ一致)

- 手順 2〜8 は期待どおりと報告された: 初期表示 (子あり ▶・空・ファイルだけ・隠しだけ・後で足す行は空白)、
  隠しを表示する設定で隠しだけの行が ▶ → 外すと空白、確定した葉へ移動すると外部で足した子で ▶ (開かない)、
  空白の行のダブルクリックで開いて新しい子が出る、外部で子を消した行が親の開き直しで空白、300 行のスクロールで偶数 ▶・奇数空白。
  写真・ログは `C:\home\mimageviewer-subpc\tree941\results\`。
- 手順 8 (→ キー) は、→ を押す前に対象行へ ▶ が出ていた。確定した葉へ移動して現在地にした後に外部で子を足したので、
  一覧の現在フォルダの監視 (既存) が外部変更を受理し、`app.rs` の `poll_external_rescan` → `observe_accepted_folder(現在地)` →
  `request_recheck` → 確認走査で ▶ になった。§3.5 の入口「一覧が外部の変更を受理したとき」どおりで、依頼文の期待
  (→ の前は空白のまま) が、現在地には一覧の監視が働くことを見落としていた。→ キーでの確かめ直しは実機では切り分けられていない。
  テストでは `folder_pane_confirmed_leaf_finds_external_child_from_each_recheck_entry` の `right` (確定した葉にカーソルを置いて →
  で展開し、外部で足した子が出る) が押さえている (同じテストの `accepted` が今回の実機の経路)。
- ログは `folder pane scan failed: C:\Recovery: アクセスが拒否されました。 (os error 5)` の 1 行だけ、panic なし。
  隠しを表示したときに増えた読めない行の確認走査が失敗した分。失敗は `NodeScan::Settled { error: Some(_) }` として採用され
  (ログはこの採用の 1 回)、行は ▶ のまま (`has_children_or_unknown` は error を「未確認」に数える)。閉じた行には警告を出さない
  (error は demand に居る行だけ)。確認走査は `Unverified` か、表示条件 (隠しの設定など) の異なる `Settled` だけを積むので、
  同じ条件のまま毎フレーム・スクロールで出入りしても再試行しない
  (`probe_failures_limits_disconnect_and_cancel_never_claim_empty_or_retry_each_frame`、
  `probe_settled_row_is_not_rescanned_when_scrolling_out_and_back`)。再び試すのは設定変更・親の再列挙の採用・移動などの入口だけ。
