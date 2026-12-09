# §1.1038 一覧の AI タグの表の読み直しをまとめる (設計)

状態: 設計 (2026-12-10、ClaudeCode)。設計レビュー 1 回目 (Sol xhigh) は ACCEPT with changes、指摘は §7 で反映。v6.0.0 に間に合えば入れる。
正本のバックログ: [next-release-backlog.md](next-release-backlog.md) §1.1038。

## 1. 観測と原因

- 観測 (利用者、v5.17.0 の配布版、2026-12-10 のスクリーンショット): 201,137 件のサブ展開で AI タグ付けを進めている間、
  ファセットバーの「内容の区分」の件数が未判定も含めて全部 0。絞り込みも効かない。
- perf ログ (利用者の環境、統括が読んだ): 20 万件の `read_items_bulk` が 1 回 9〜12 秒かかり、t=10942〜11160 秒の間、途切れずに続く。
- コードの経路 (コードの参照):
  - `src/app/auto_tag_listing.rs::poll_main_auto_tag_listing` は、`AUTO_TAG_WRITES.completed_writes` が変わるたびに
    `Refresh::queue` し、32 件たまるか 200 ms たつと (`Refresh::due`) `AutoTagListing::request` を呼ぶ。
  - `src/auto_tag_listing.rs::AutoTagListing::request` → `begin_request` は、同じ stamp でも `last_request` を置き換え、
    前の受信口を捨てる。worker は待ち行列の最新だけを読むが、実行中の読み込みは止まらず、結果は捨てられる。
  - `poll` は `identity.number == next_request` かつ stamp が今と同じ結果だけを採用する。
  - 読み込み (9〜12 秒) が書き込みの間隔 (200 ms) より長いと、毎回置き換えられ、表は一度も採用されない。サブ展開で
    items_generation が変わった後は前の表も捨てているので (`begin_request` が別の世代の表を外す)、
    `content_category_bucket` は全部の行を「未採用」として数えず、件数は 0 になる。
- 守るべき不変条件: 同じ一覧 (同じ stamp) の読み直しを要求し続けても、読み終えた表はいつか採用される。
  読み込み中に完了した書き込みは、取りこぼさずに後の読み込みに入る。

## 2. 変更

### 2.1 読み手 (`AutoTagListing`)

- 新しいフィールドは足さない。問い合わせを 1 つ足す: `reading(stamp) -> bool`
  (`last_request` の受信口が残っており、その stamp が引数と同じ)。
- `request` / `begin_request` / `poll` の意味は変えない。stamp が変わったときの置き換え (`needs_request`) も今のまま。
- コメントの「同じ stamp でも置き換える」を、「呼び出し側は同じ stamp の読み込み中に読み直しを要求しない」に直す。

### 2.2 呼び出し側 (`poll_main_auto_tag_listing`)

1. 先に `reader.poll(stamp)` で結果を受け取り、採用したら `publish_main_auto_tag_listing` を呼ぶ
   (今は要求の判断の後に poll している。順を入れ替え、読み終えたフレームのうちに次の 1 回を出せるようにする)。
2. 書き込みの数を見て `Refresh::queue` するのは今のまま。
3. 要求を出す条件を次にする:
   - `reader.needs_request(stamp)` (stamp が変わった・初回): 今までどおり置き換える。
   - `refresh.due(now) && !reader.reading(stamp)`: 同じ stamp の読み直し。読み込み中は出さない。
4. 要求を出したら `Refresh::Clean` に戻す (今のまま)。読み込み中に来た書き込みは新しい `Refresh::Queued` にたまり、
   読み終えた後の 1 回にまとまる。
5. 読み込み中で `Refresh::Queued` のときは、`request_repaint_after` の時計を掛けない (worker が読み終えたら Main を
   起こす。今の `spawn_worker` が成功・失敗とも `request_repaint_of(ROOT)` する)。読み込み中でなく `Queued` で
   まだ期限前のときだけ、今までどおり残り時間で起こす。

状態は今の `Refresh` (Clean / Queued) と読み手の `last_request` だけで表し、「読み込み中に来た要求」の印や
保留の要求を別に持たない (CLAUDE.md「設計の簡素化」)。「読み込み中か」は受信口の有無から導く。

### 2.3 取りこぼしが無いこと

- 書き込みの完了数は、commit の後に増える (`AUTO_TAG_WRITES` の guard)。UI がフレーム N で数を見て要求を出す前に増えた分は、
  worker の読み込みより前に commit 済みなので読み込みに入る。見た後に増えた分は次のフレームで `Queued` になり、
  読み終えた後の 1 回に入る。どちらにも入る書き込みは 2 回読まれるだけで、取りこぼしは無い。

### 2.4 変わらないもの・割り切り

- stamp (items_generation・件数・表示設定の版) が変わったら、読み込み中でも置き換える (古い一覧の結果は採用しない)。
  サブ展開で件数が増え続ける間は、今までどおり読み直しが置き換わる。
- 同じ世代の読み直しの間は、前に採用した表を使い続ける (今のまま)。
- 読み込みの失敗は今のまま (警告 1 回・自動の再試行なし)。書き込みが続けば次の読み直しで読み直す。
- タグ付けの実行中、20 万件の一覧では読み込みが途切れずに続く (worker 1 本が CPU を使い続けるのは今と同じ)。
  違いは、読み終えるたびに表が採用されること (約 10 秒ごと)。書き込まれた項目だけを読む差分の読み直しは今回はしない
  (統括の方針。必要なら別項目)。
- 採用のたびに `rebuild_visible_indices_for_metadata_publication` と色の候補の失効が走る。小さい一覧では今も
  200 ms + 読み込み時間ごとに走っており、大きい一覧では約 10 秒ごとになる。

### 2.5 色の絞り込み: 表の採用では適用済みの状態を外さない (設計レビュー 1 回目 P2-1)

- 今は採用のたびに `mark_color_filter_scope_dirty_with_selection` が `applied_scope_signature`・`confirmation`・
  `confirmed_large_scan_scope` を外す。外した直後の一覧の再構築では、`passes_color_filter_for_scope` が
  `applied_scope_signature != 今の signature` で全件を通すので、次のフレームの `poll_color_scan` が適用し直すまで、
  色で絞った一覧が一瞬全部見える。大きい確認の範囲も外れ、確認の案内が出直す。
- 述語は既に「適用済みの signature と今の signature が同じときだけ絞る」作りなので、候補が変わったときに外す必要は無い
  (変われば自動で全件を通し、`ensure_color_scan_for_current_scope_with_selection` が新しい範囲を扱う)。
- 変更: AI タグの表の採用 (`publish_main_auto_tag_listing`) からは、`color_filter_scope_refresh_pending` を立てるだけの
  入口 (例: `mark_color_filter_scope_dirty_for_metadata_publication`) を使い、適用済みの signature・確認・確認済みの範囲を保つ。
  候補が同じなら、次のフレームの `ensure_*` は実行中の scan を続けるか、未取得 0 件で同じ signature を適用し直すだけになる。
- 明示の操作 (`auto_tag_listing_filter_changed` など) とほかの呼び出し元は今の `mark_color_filter_scope_dirty*` のまま。
- 割り切り: 区分・AI タグの条件が有効で、採用によって候補が実際に変わった場合は、今までどおり新しい範囲として扱う
  (実行中の scan を取り消し、未取得が 2,000 件以上なら確認を出す)。取得済みの色は `palettes` に残るので、やり直しで失うのは
  取り消した時点の実行中の分だけ。この組み合わせ (色 + 区分/AI タグ + 未取得の大きい一覧 + タグ付けの実行中) は珍しく、
  範囲が変わったことは事実なので、確認を引き継ぐ仕組みは足さない。

### 2.6 採用の UI 費用を測る (設計レビュー 1 回目 P2-3)

- `publish_main_auto_tag_listing` の前後と、`AutoTagListing::poll` での表の交換 (古い表の破棄を含む) に `perf::event` を入れ、
  利用者の perf ログで 20 万件のときの 1 回の時間を読めるようにする。
- 計測用の試験 (`#[ignore]`、名前に `listing_refresh_1038_measure`) で、20 万件・既存の表ありの一覧に同じ stamp の表を採用させ、
  表の交換、`rebuild_visible_indices_for_metadata_publication`、区分の件数、詳細表示での並べ直しのそれぞれの時間を出す。
  設計担当が run-heavy で 1 回流し、結果を §8 に書く。許容できない時間なら、差分の読み直しなどを別項目として統括へ報告する。

## 3. 同じ読み手を使うほかの経路 (列挙)

| 経路 | 読み方 | 置き換えの作りか | 対応 |
| --- | --- | --- | --- |
| 内容の区分の件数・絞り込み (`content_category_bucket`・`facet_content_category_counts`) | 採用済みの表を毎回数える | 自分では読まない | 本修正で表が採用されるようになる |
| AI タグの facet 件数 (`facet_auto_tag_counts`・`facet_counts`) | 採用済みの表から数えて保持。`rebuild_visible_indices_impl` で失効 | 自分では読まない | 同上。`requested_stamp` の照合は読み込み中も同じ stamp なので変わらない |
| AI タグでの絞り込み (`passes_listing_tag_filter`) | 採用済みの表 | 同上 | 同上 |
| 色の絞り込み (`color_filter`) | 採用のたびに `mark_color_filter_scope_dirty_with_selection`。同じ scope signature の実行中の scan は続ける (`ensure_color_scan_for_current_scope_with_selection`) | scope signature が同じなら置き換えない作り。ただし採用のたびに適用済みの状態と確認が外れ、一瞬全件が見える。区分・AI タグの条件で候補が変われば scan をやり直す | §2.5 で、採用からは適用済みの状態を外さない。候補が実際に変わる場合は割り切り |
| AI タグの表示 (`auto_tag_display`) | 項目ごとの cache、Changed のキーだけ失効 | いいえ | 変更なし |
| AI タグの入力補完 (`auto_tag_suggestions`) | 入力と表示設定版で要求。`AutoTagSuggestionCache::invalidate` で受信口を捨てる | **はい**。タグ作成の 1 件ごとの Changed (`auto_tag_job.rs` → `on_auto_tags_changed` → `invalidate_tag_apply_suggestions`) で実行中の読み込みを捨て、同じ入力で出し直す。候補の読み込みが 1 件の作成より長いと、タグ付けの実行中は候補が出ないままになり得る (コードからの推定、未観測) | 本修正の範囲外。別の不具合候補として統括へ報告する |
| タグビューの検索の索引 (`tag_view/search_service.rs`) | 次の検索のときに `data_version` を見て作り直す | 書き込みのたびには読まない | 変更なし |

## 4. 試験 (状態遷移)

`src/auto_tag_listing.rs` と `src/app/auto_tag_listing/tests.rs` に置く。名前に `listing_refresh_1038` を含める。

1. 書き込みが読み込みより速く続いても表が採用される: 新しい世代の要求を出し、読み込み中に書き込み (完了数の変化) と
   期限切れを何度も起こして poll しても、要求の番号は増えず、前の受信口はつながったまま。返答を送ると採用され、
   `facet_content_category_counts` が 0 でなくなる (利用者の症状の再現と修正の確認)。
2. 読み込み中の書き込みは次の 1 回にまとまる: 採用したのと同じフレームで要求がちょうど 1 回出て、`Refresh::Clean` に戻る。
   書き込みが無ければ、採用の後に要求は出ない。
3. stamp が変わったら置き換える: 読み込み中に items_generation・件数・表示設定の版のどれかが変わったら、今までどおり
   新しい要求で置き換え、古い結果は採用しない (既存の試験を残し、読み込み中の場合を足す)。
4. 読み込み中は時計で起こさない: 読み込み中で `Queued` のとき、`request_repaint_after` を予約しない。
5. 期限前に読み終えた場合: 採用した後も `Queued` を保ち、残り時間の `request_repaint_after` を予約し、期限が来たら 1 回要求する。
6. 最後の書き込みの後に通知が無くても、次の読み込みで反映され、その読み込みを採用した後は要求が止まる (`Clean`)。
7. 失敗 (`Err`) と切断の poll の後は `reading` が偽になり、`Queued` で期限が来ていれば読み直しを 1 回出せる。
8. 色 (§2.5): 色の絞り込みが適用済みで候補が変わらないとき、表の採用の直後の再構築でも色の絞り込みが効いたまま
   (全件が見えるフレームが無い)。確認済みの範囲も保たれる。明示の条件変更 (`auto_tag_listing_filter_changed`) は今のまま外す。
9. 既存の試験の更新: `listing_keys_are_bounded_and_reused_across_scroll_repaint_and_refresh` と、`src/app/auto_tag_listing/tests.rs`
   の 1020 行付近の試験 (同じ stamp の読み込みが置き換えられ、旧送信口が切断されることを要求) は、新しい挙動に合わせて直す。
10. 計測 (§2.6)。

## 5. 文書

- [async-architecture.md](async-architecture.md) の worker 表に、一覧の AI タグの表の行 (§1.946 AT1d、§1.1038) を足す。
- [auto-tagging-946-plan.md](auto-tagging-946-plan.md) §4.10 の「同じ一括読み・読み直し・番号の照合」に、本節へのリンクを 1 行足す。
- [README.md](README.md) の索引に本書を足す。
- マニュアル・製品ページ: 操作は変わらないので変更なし。

## 6. 検証

- lib: `test(listing_refresh_1038) | test(auto_tag_listing::tests) | test(content_category)` を run-heavy で流す。
- 計測の試験 (§2.6) を 1 回流し、§8 に結果を書く。
- 本体 lib 全件は統括が master への取り込みの後に流す。
- 実機: 統括経由で、サブ展開した大きいフォルダでタグ付けを進めながら、区分の件数が約 10 秒ごとに増えることを利用者に確かめてもらう (未確認)。

## 7. 設計レビュー 1 回目 (2026-12-10、GPT-6.1 Sol / xhigh、read-only、HEAD 88d5fcb93)

判定: ACCEPT with changes。中核の原因と `needs_request || (due && !reading)`、§2.3 の取りこぼしの議論は妥当とされた。

| 指摘 | 内容 | 対応 |
| --- | --- | --- |
| P2-1 | 色の絞り込みを範囲外とするのは不十分。採用のたびに適用済みの状態が外れ全件が見えるフレームが出る。候補が変われば scan の取り消しと確認に戻る | 受け入れ。§2.5 で、採用からは適用済みの状態を外さない。候補が実際に変わる場合は割り切り (理由も §2.5) |
| P2-2 | 入力補完の列挙が誤り。Changed ごとに受信口を捨てるので同型の飢餓があり得る | 受け入れ。§3 を訂正し、別の不具合候補として統括へ報告する |
| P2-3 | 20 万件での採用の UI 時間を検証計画に入れる | 受け入れ。§2.6 の perf event と計測の試験 |
| P3 | 期限前の完了・最後の反映・失敗後の `reading`・別の既存試験 (1020 行付近) | 受け入れ。§4 の 5〜9 |

panic 等で結果を返さずに切断した場合の起床は保証されないが、まれな失敗として既定の割り切り (新しい回復の仕組みは足さない)。
