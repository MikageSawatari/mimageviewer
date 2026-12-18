# §1.1118 連動の窓で一覧のサムネイル保持帯を落とさない — 設計

- 状態: 設計 (2026-12-18)。設計担当 = ClaudeCode Opus 5.5、実装 = Codex GPT-6.1 Sol、独立レビュー = GPT-6.3 Astra。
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
- 変わらない: 独立窓の keep_set (需要の集合だけ)、main と兄弟 context の分離、Details 表示、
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
4. 既存の 2 件 `overview_detached_range_change_prunes_local_queue_but_preserves_popped_terminal` と
   `overview_park_withdraws_demand_without_closing_metadata` は main context に `DetachedWindow` を立てて
   「grid band が入らない」ことを確かめている (連動の窓を独立窓と同じに扱う、今回直す前提)。
   意図 (独立窓での queued prune・popped terminal の保持・park での需要撤回) を保ったまま、
   `build_active_context_for_test` の独立 context の中で同じことを確かめる形に書き換える
   (§2 の 8 番: 設計担当 = ClaudeCode が書き換えを承認する。弱めない)。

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
