# §1.1118 連動の窓で一覧のサムネイル保持帯を落とさない — 設計

- 状態: 実装済み (2026-12-18、ブランチ `claude/thumb-keep-1118-91ec1f`)。設計レビュー 2 回目、実装レビュー 3 回目 (`0b1122448`) で GPT-6.3 Astra / high が ACCEPT (どちらも構造的修正であることに明示で合意)。agy は実装 `45a54b210` に ACCEPT。master への取り込み後の lib 全件で、§4-7 の契約に合わない古い期待 (非 main の context の `keep_range == (0, 1)`) が `pdf_render_epoch` の 1 件に残っていたのを `eefcd0a9b` で直した (非 main は Grid 帯を持たず `(0, 0)`、ページ 0 は exact 需要で `keep_set` と共有集合に残る)。実装レビュー 4 回目で Astra が ACCEPT。実機はサブ PC2 で連動の窓 (`--view`) を確認済み (2026-12-18、§6.1)。独立窓の確認は未実施。設計担当 = ClaudeCode Opus 5.5、実装 = Codex GPT-6.1 Sol、独立レビュー = GPT-6.3 Astra。
- 起点: [next-release-backlog §1.1118](next-release-backlog.md)。detached の述語に触れるので
  [detached-rework-plan §2](detached-rework-plan.md#2-憲法-全ステージ共通の不変条件禁止事項-️-最重要) の手順に従い、
  合意を §11 に記録する。
- まれな失敗 (書き込み失敗・強制終了など) は既定の割り切り方針による。この変更は永続データに触れない。

## 1. 観測と、違反を作っている経路

観測 (利用者、2026-12-16): `--view` の窓で左右のパネルを開け閉めすると一覧がちらつき、大きい画像のフォルダでは
一覧の高画質化 (idle upgrade) がやり直される。利用者の perf ログ (§1.463 の担当が照合): 別窓の約 5.1 秒で
`[queue] push` 30 回、シークバー外の 18 項目は 14〜26 回、`idle_upgrade_enqueue` 101 回。

サムネイルの保持集合 `keep_set` は、同じ mounted context の中で 2 か所が作る。

| 作る所 | 呼ばれる時 | 一覧の保持帯 (grid band) |
| --- | --- | --- |
| `update_keep_range_and_requests` (`src/app.rs`、`update_thumbnail_frame_bookkeeping` から) | メインの `update` の毎フレーム。mounted は常に main context | Thumbnail 表示なら**常に入れる** (`grid_thumbnail_retention_geometry`) |
| `reconcile_foreground_thumbnail_keep_owners` (`src/app.rs`) | シーク列・ページ一覧の需要が**変わった時**、需要の撤回、一覧の close | `viewer_session_is_detached()` なら**入れない** |

連動の窓 (`--view` の窓を含む) は main context が `fullscreen_idx = Some` + `ViewerPresentation::DetachedWindow`
のまま一覧を投影している (`activate_mounted_as_independent_detached` の注記「A linked viewer still projects the
main list」と同じ事実)。このとき:

1. シーク列のページ集合が変わる (パネルの開閉で `side_panel_visible` が変わるとシーク列の範囲も変わる) と、
   `ensure_foreground_thumbnail_requests` → `reconcile_foreground_thumbnail_keep_owners(Some(ctx))` が grid band を
   含まない投影を `install_thumbnail_keep_projection(.., prune_queues = true)` に渡す。
2. `reconcile_grid_thumbnail_evictions` が一覧の Loaded を `Evicted` にし、`thumb_pixels` 等も捨てる。
3. 次のフレームのメイン `update` が grid band を含む投影を入れ直し、Evicted を要求し直す
   (`[queue] push`)。キャッシュが `UpgradeableCache` の項目は読み直しのたびに idle upgrade が再び走る。

守るべき不変条件: **同じ context の keep_set の grid band は 1 つの判定 (= 毎フレームの Grid bookkeeping と同じ判定)
から決まる**。2 つの所有者が別の述語 (片方は「一覧の context か」、片方は「表示形態が detached か」) で
grid band の有無を決めているのが違反。BA-7 (同じ事実を複数のフラグ・述語で表す) に近い。
`f3d5cbe22` (§1.340、v4.9.0) で前面需要の再計算を足したとき、「detached = 一覧を描かない context」と見なした。
独立窓 (別 context) ではそれが正しいが、連動の窓には当たらない。

## 2. 直し方

`reconcile_foreground_thumbnail_keep_owners` の grid band の有無を、表示形態ではなく
**「投影中の context が、毎フレームの Grid bookkeeping を受ける main context か」** で決める。

```rust
let owns_grid_band = self.projected_viewer_context_id() == self.viewer_context_main();
let details = self.settings.grid_view_mode == GridViewMode::Details;
let grid_pages = if !owns_grid_band || details { Vec::new() } else { /* 今の Some(ctx) 経路そのまま */ };
```

- 判定は 1 つの小さな helper (例: `projected_context_owns_grid_thumbnail_band()`) にまとめ、
  `update_keep_range_and_requests` の前提 (main context でだけ呼ばれる) と同じ事実を指すことをコメントに書く。
  新しい状態 (bool / Option / pending) は足さない。`viewer_session_is_detached()` はこの関数から読まなくなる。
- Windows 以外は context が 1 つ (`projected == main` が常に真) なので、挙動は今と同じ。
- `ctx = None` (UI context の無い撤回、park 経由) で main context が grid band を持つ場合は、今の非 detached の
  経路と同じく早期 return し、次のフレームの Grid bookkeeping に任せる。main context の今の
  埋め込み全画面と同じ扱いで、新しい分岐ではない (今の early return の条件が `!detached && !details` から
  `owns_grid_band && !details` に変わるだけ)。
- 独立窓 (main 以外の context、Building 中の context を含む) は今と同じ: grid band を入れず、需要の集合だけを
  保持して `ctx = None` でも即時に入れ替える。main context の keep_set・thumbnails・queue に触れない。
- 連動の窓で `ctx = None` の撤回をした場合の時機の違い (設計レビュー 1 回目の Q6): 手元と共有の需要集合
  (`still_seek_thumbnail_pages` / `_shared`) と回転の取消は即時。keep_set の再投影・queued prune・RAW ticket の
  取消は次のフレームの Grid bookkeeping まで 1 フレーム遅れる。今の埋め込み全画面と同じで、worker は共有の需要
  集合と `keep_range` で STALE 判定するので、撤回したページのうち残りの `keep_range` (grid band と navigation の
  bbox) の外にあるものは即時に STALE になる。bbox の中に入るものは次のフレームの再投影まで受け付けられ得るが、
  それは grid band の近くのページで、追加の取消の仕組みは要らない (設計レビュー 2 回目の P3)。

### 2.0 fork の途中では registry の identity を読まない (設計レビュー 1 回目の P1)

`projected_viewer_context_id()` と `viewer_context_main()` は registry の `pending.is_none()` を assert する。
production の fork (`fork_mounted_context`、`src/app/viewer_context_registry.rs` の `plan_fork` →
`execute_viewer_context_ops` → `finish_fork`) は、`plan_fork` で `pending` を立てた後、
`split_current_context_preserving_main_grid_payload` の中で `close_page_overview()` を呼ぶ。ページ一覧が開いた
ままの context を fork すると、撤回 → `reconcile_foreground_thumbnail_keep_owners(None)` → 新しい判定が
assert に当たる。今の判定 (`viewer_session_is_detached()`) は registry を読まないので当たらない。

直し方: **fork の前に、元の context の前面需要を、registry が安定している間に閉じる**。production の fork 入口で
`plan_fork` の前に `close_page_overview()` を呼ぶ (同じフレーム・同じ owner での同じ操作を前へ動かすだけ。
slideshow の再予約も同じ)。`split_…_payload` の中の `close_page_overview()` は、fork 以外の呼び出し元
(`split_current_context_preserving_main_grid` の利用者) のために残す。fork の経路ではすでに閉じているので
何もしない。`plan_fork` の直後に `debug_assert!(self.page_overview.session().is_none())` を置き、順序の前提を
残す。registry の assert は弱めない。

fork した子の保持集合 (実装レビュー 1・2 回目): split は元の `keep_set` / `keep_range` / `thumbnails` を子へ複製する。
連動の窓で一覧を開いたまま fork すると、子は main の grid band と撤回済みの需要ページの複製を持つ。これは
§1.1118 より前から、一覧を開いていない fork すべてと、埋め込み全画面で一覧を開いたままの fork
(`ctx = None` の早期 return) で起きている既存の動きで、子の最初の表示の素材 (これから開くページの Loaded・
寸法・補正済みの低解像度表示など) として split が残しているもの。連動の窓で一覧を開いたままの fork だけは、
修正前は split の中の撤回が main の grid band を捨ててから複製していた (本件の不具合そのもので、main の一覧も
読み直しになっていた) ので、子が持つ複製はその場合だけ修正前より多い。fork 後に子を再投影する案は、子が queue を
持たず再要求できないため、その素材まで捨てる (実装レビュー 2 回目の P2)。子が正当に持つ範囲の定義は別件とし、
本件では変えない。

あわせて実装担当は、`reconcile_foreground_thumbnail_keep_owners` / `withdraw_foreground_thumbnail_requests` /
`clear_still_seek_thumbnail_requests` / `close_page_overview` が `pending.is_some()` の間 (fork・promotion などの
`execute_viewer_context_ops` の中) に呼ばれ得る経路をほかにも列挙し、あれば同じく安定した境界へ前に出すか、
報告して止まる (判定の側で pending を許す分岐は足さない)。

### 2.1 検討して採らなかった案

- **印だけ付けて、次のフレームで一覧の側が作り直す** (前面需要の変更時は投影を入れ替えず、メインの
  bookkeeping に任せる): 独立窓には毎フレームの bookkeeping が無いので、独立窓だけ即時入れ替えの経路が残り、
  結局 2 経路になる。シーク列から外れたページの queued 要求を即時に捨てる今の動き (`prune_queues = true`) も
  連動の窓だけ 1 フレーム遅れる。同じ判定を 1 つ置く本案のほうが状態も経路も少ない。
- **`viewer_presentation` に連動 / 独立の区別を足す**: 「context が main か」という既存の 1 つの事実で足りる。
  新しい状態を足すと §2 の 3 番 (新しい detached 用フラグ) に当たる。
- **直前の keep_set から grid band を推定する**: `update_keep_range_and_requests` のコメントどおり、解放した
  hover / seek のページが残り、VRAM cap と touch の行の判定も失う。

### 2.2 状態の組み合わせ (簡素化の検討)

組み合わせは「context が main か」×「Details か」の 4 通りだけになる。表示形態 (埋め込み全画面 / 連動の窓 /
閉じた状態) は grid band の有無に関わらなくなり、今の「main + 連動の窓」だけ違う判定、という例外が消える。
モーダル化や作り直しで減らせる組み合わせではない (原因は判定の二重化で、割り込みではない)。

## 3. 変わる挙動・変わらない挙動

- 変わる: main context が連動の窓 (`--view` の窓を含む) を出している間、シーク列・ページ一覧の需要の変更や
  撤回で一覧のサムネイルを捨てない。定常状態の keep_set は今と同じ (毎フレームの bookkeeping が既に grid band
  を入れている) なので、VRAM・要求の量は増えない。減るのは「捨てて読み直す」往復だけ。
- 変わらない: 独立窓の keep_set (需要の集合だけ。fork 直後の複製は §2.0 のとおり既存の動きで、子の需要が変わった時の再投影からこの形になる)、main と兄弟 context の分離、Details 表示、
  埋め込み全画面、park で需要を撤回する契約 (独立窓)、queued prune と RAW ticket の取消、worker 側の
  STALE 判定 (`thumbnail_request_in_current_keep`)。

## 4. テスト

`src/app/tests/still_seek_thumbnail_ownership.rs` に足す (状態遷移と sibling context 不変):

1. **連動の窓でシーク列の集合が変わっても grid band を落とさない**: main context、Thumbnail、
   `viewer_presentation = DetachedWindow`、`fullscreen_idx = Some`。grid band 内を Loaded にしてから
   `ensure_still_seek_thumbnail_requests` を 2 回 (別の集合で) 呼ぶ。grid band の Loaded が残る、
   `thumb_pixels` が残る、grid band の再要求が queue に積まれない、keep_set = grid band ∪ 現在の需要。
   続けて `update_keep_range_and_requests` を呼んでも keep_set が変わらず、退去が起きない
   (2 つの所有者の投影が一致することの確認)。修正前のコードで落ちること。
2. **連動の窓で需要を撤回する**: 1 の状態から `clear_still_seek_thumbnail_requests()` (ctx 無し) →
   次の `update_keep_range_and_requests` で keep_set = grid band、需要だけのページは退去する。
   ページ一覧 (`ensure_page_overview_requests` → `close_page_overview_with_ctx`) も同じ。
3. **独立窓は今のまま、main を変えない**: `build_active_context_for_test` で作った context (Thumbnail、
   DetachedWindow、項目数は grid band より多い) で需要を変える → その context の keep_set = 需要の集合だけ。
   main context の keep_set・thumbnails・reload queue が呼ぶ前と同じ。
4. 既存の `overview_detached_range_change_prunes_local_queue_but_preserves_popped_terminal` は Thumbnail で
   main context に `DetachedWindow` を立て、「grid band が入らない」ことを前提にしている (今回直す前提)。
   - Windows では、意図 (queued prune・popped terminal の保持・close での需要撤回) を保ったまま
     `build_active_context_for_test` の独立 context の中で確かめる形に書き換える。
   - Windows 以外でも走る同等の確認 (queued prune・popped terminal の保持) を残す。grid band が影響しない形
     (Details、または grid band の外のページを使い、keep_set の比較を「grid band ∪ 需要」にする) にする。
   §2 の 8 番: 設計担当 = ClaudeCode がこの書き換えを承認する。弱めない。
5. `overview_park_withdraws_demand_without_closing_metadata` は `setup_thumbnail_app` の Details を引き継いでおり、
   新しい判定でも主張は変わらない。**書き換えない**。別に、独立 context の Thumbnail で park したときに、
   手元・共有の需要が即時に撤回され、queue が prune され、一覧の metadata は残り、main の資源は変わらない
   テストを足す。
6. **fork の途中で撤回が registry を読まない** (P1 の回帰): ページ一覧を開き需要を置いた context を、
   production の fork 入口から実際に fork する (LiveMediaPark と MaterializedStill の両方、テストで届く範囲)。
   panic せず完了し、元の context の一覧が閉じて需要が撤回され、main の grid の資源が残ること。
7. **Building 中の context**: `fullscreen_idx = None`・非 detached の表示形態で需要を置いても grid band が入らない
   (旧判定と区別できる)。
8. **逆向きの sibling 不変**: 独立 context に需要を置いた後、main の連動の窓で需要を変え、独立 context を
   mount し直して、その request ID・texture・queue が変わらないこと。

関連テストの filter: `still_seek_thumbnail_ownership`、`page_overview`、`thumbnail_standin`、`keep_range`、
`detached_page_overview`。lib 全件は統括が master への取り込み後に流す。

## 5. 文書

- [async-architecture.md](async-architecture.md) の「通常surfaceではGridの保持帯…detachedではGrid保持を足さない」を
  「main context (一覧の毎フレームの bookkeeping を受ける context) では表示形態によらず Grid の保持帯を保ち、
  独立窓の context には足さない」に直す。
- [detached-rework-plan.md](detached-rework-plan.md) §11 に記録 (触れた範囲・判断理由・双方の合意)。
- backlog §1.1118 の状態を更新する。
- 公開文書・マニュアルは変えない (不具合の修正、UI・設定は変わらない)。

## 6. 利用者の実機確認 (修正後)

- 大きい画像のフォルダ (例 `H:\home\mimageviewer_old\testimage\bigimage`) を一覧で開き、`--view` の窓
  (または F12 の連動の窓) で画像を表示し、左右のパネルを何度か開け閉めする / シークバーを出し入れする。
  メインの一覧がちらつかないこと。
- perf ログで、同じ操作の間の `[queue] push` と `idle_upgrade_enqueue` が、初回の読み込み分の後ほぼ増えないこと
  (修正前は約 5 秒で push 30 回・idle_upgrade_enqueue 101 回)。
- 独立窓 (ピン留めした別窓) でも同じ操作をして、メインの一覧の表示が変わらないこと。

### 6.1 サブ PC2 の結果 (2026-12-18)

観測者はサブ PC2 の Claude。ビルドは master @ `3b351742b` の dev-runtime。素材は自作の 3200×2400 の JPEG 28 枚で、データは試験用の `--data-dir`。
報告・写真・ログは `C:\home\mimageviewer-subpc\v640m\1118\results-return\` (report-1118.md)。

- **一覧のサムネイル**: 連動の窓 (`--view`) を開いたまま、右パネル・左パネル・下のシークバーを各 5 回出し入れした。
  - 一覧はサムネイルのままで、灰色や読み込み中の表示は写真に写らなかった。
  - 写真は 2 秒おきの静止画なので、その間の一瞬のちらつきは拾えていない。
- **数**: 閲覧の窓を開いた後 (B-3) から閉じた後 (F-2) まで、`[queue] push` は 3、`idle_upgrade_enqueue` は 56 のままで、1 つも増えなかった。
  - 修正前は約 5 秒で push 30 回・enqueue 101 回だった。
- **閲覧の窓を開いた瞬間だけ増えた (push +1 行 (+28H)、enqueue +28)**。これは §1.1118 の外の、既存の動き。
  - `--view` は動いている mIV へ渡され、起動時の開く要求と同じ経路 (`startup_ops.rs` の `load_folder_or_convert_archive_with_auto_fullscreen_classified_with_navigation_at_stage` → `open_startup_file_if_visible`) を通る。
  - この経路は、親のフォルダがすでに一覧に出ていても読み直す。ログでも `items_generation` が 1→2 に変わっている。
  - 新しい世代でサムネイルを取り直し、28 枚ともキャッシュから読んだ。キャッシュから読んだサムネイルは高画質化の対象 (`UpgradeableCache`) なので、28 件が 1 回だけ積まれた。最初の起動時の 28 件と同じ形。
  - §1.1118 はこの経路に触れていない。同じフォルダなら読み直さない、という改善は別件。
- **未実施**: 独立窓 (ピン留めした別窓) での確認。
