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

## 8. 実装記録

2026-12-10、Codex 実装、f45cc8544 でコミット (設計担当)。検証の状態は §8.4、計測は §8.5、独立実装レビューは §8.6。

### 8.1 変更箇所と設計との差

- `src/auto_tag_listing.rs`: 受信口の有無と stamp から `reading` を導出。製品用フィールドと `request` / `begin_request` / `poll` の採用規則は増減せず、要求のコメントを更新した。
  `poll` の表の交換に `auto_tag_listing/table_swap` を追加し、旧表の破棄を含む `elapsed_ms` と新表の `rows` を記録する。perf 無効時は時計を読まない。
  試験専用の要求番号 accessor と、既存の worker 送り口を使って要求・返答を同期的に制御する helper を追加した (DB 読取・worker thread の速度に依存しない)。
- `src/app/auto_tag_listing.rs`: 表の poll・採用 → 書き込み数の確認 → 要求の順へ変更。同じ stamp の読み込み中は `Queued` を保って要求と時計の repaint を抑え、採用／失敗のフレームで後続 1 回を出せるようにした。
  表示設定版の変更時の `clear` → 既存の一覧再ロードは、引き続き poll より先に処理する。公開に `auto_tag_listing/publish` を追加し、一覧の行数 `rows`・表示件数 `visible`・`elapsed_ms` を記録する。
- `src/app/color_filter.rs`: 公開専用の `mark_color_filter_scope_dirty_for_metadata_publication` を追加。再照合の予約だけを行い、適用済み signature・確認・確認済みの範囲を保つ。他の入口は変更しない。
- `src/app/auto_tag_listing/tests.rs`: 下記の状態遷移試験と、20 万件の画像パス・既存表を使う ignored 計測試験を追加。画像の実ファイルは作らず、一覧用の fixture にメタ情報と手のタグの空 cache を用意する。
- `docs/async-architecture.md`: 一覧の AI タグの表の worker 行を追加。`docs/auto-tagging-946-plan.md` §4.10 と `docs/README.md` から本書へリンクした。
- 設計の主要な前提と実装対象のコードに食い違いは無く、製品の挙動に設計との差は無い。計測試験は指定の区間に加え、詳細表示の再構築全体と `rebuild_details_order` 単独を分けて出力する。
  detached 述語・viewport 経路、および `src/app.rs` の再構築本体は変更していない。新しい状態・worker・再試行の仕組みは追加していない。

### 8.2 追加した試験

`src/auto_tag_listing.rs::tests`:

- `listing_refresh_1038_reading_tracks_receiver_and_stamp_lifetime`: 未要求 → 読み込み中 → 返答準備済み → 採用 → clear、異なる stamp の照会。
- `listing_refresh_1038_changed_stamp_supersedes_inflight_read`: 世代・件数・表示設定版の変更、要求番号、旧送り口の切断、古い行の不採用と新しい行の採用。
- `listing_refresh_1038_error_and_disconnect_end_reading_without_retry`: Err／切断の回収で reading が偽になり、旧表を保持、警告は 1 回、要求の自動再発行なし。

`src/app/auto_tag_listing/tests.rs`:

- `listing_refresh_1038_sustained_writes_adopt_new_generation_and_flush_last_write_once`: 新世代で件数 0 の状態から、書き込み完了数の増加と期限切れを繰り返す。要求番号が増えず受信口が残り、返答を採用すると件数が非 0 になり、同じフレームに後続 1 回だけを要求。最後の書き込みを後続で反映し、追加通知なしで Clean に止まる。修正前は途中で要求番号が増え、旧返答を採用できない。
- `listing_refresh_1038_completion_without_writes_does_not_request_again`: 書き込みなしの採用、件数、Clean、要求番号不変、repaint 予約なし。
- `listing_refresh_1038_queued_read_never_schedules_timer_before_or_after_deadline`: 読み込み中の Queued (期限前・期限後・32 件) で番号と受信口を保ち、repaint を予約しない。
- `listing_refresh_1038_completion_before_deadline_keeps_queue_and_schedules_remaining_delay`: 期限前の採用では Queued を保ち、残り時間の ROOT repaint を 1 回予約。期限後に 1 回要求して Clean に戻す。
- `listing_refresh_1038_generation_and_count_changes_replace_inflight_request`: 呼び出し側からの世代／件数変更、旧送り口の切断、新表の採用と件数。
- `listing_refresh_1038_failure_or_disconnect_flushes_due_queue_once`: Err／切断を poll した同じフレームで、期限済み Queued を後続 1 回へ移す。旧表を保ち、後続の成功を採用して止まる。
- `listing_refresh_1038_publication_keeps_applied_color_filter_and_confirmed_scope`: 同じ候補の公開直後も、青だけを表示し赤が見えるフレームを作らず、適用済み signature と確認済みの範囲を保つ。明示の条件変更では従来どおり外す。
- `listing_refresh_1038_publication_keeps_confirmation_until_explicit_filter_change`: 公開で確認の範囲・未取得数・選択方針を保ち、明示の条件変更で確認を外す。
- `listing_refresh_1038_measure_adoption_with_existing_table_and_details_sort` (`#[ignore]`): 200,000 行の既存表を同じ stamp の新表へ交換し、旧表の破棄込みの交換・一覧の再構築・区分件数・詳細表示での再構築と並べ替えの時間を `eprintln!` で出す。時間には assert せず、採用と件数・詳細ソートの有効性と実際の並びの変更を assert する。

repaint の予約は既存の `egui::Context::set_repaint_observer` で観測する。期限切れの試験は `since` を進め、sleep を使わない。

### 8.3 変更した既存試験と runner の filter

- `listing_keys_are_bounded_and_reused_across_scroll_repaint_and_refresh` → `listing_refresh_1038_keys_stay_bounded_and_reused`:
  同じ stamp の要求で旧送り口が切れる期待を、読み込み中は要求番号を保って返答を受け取り、採用後に 1 回だけ要求する期待へ変更。最初の要求から制御用送り口を使い、bounded なキーの準備と `Arc` の再利用も維持する。
- 旧 1020 行付近の `automatic_notifications_coalesce_and_store_and_write_publications_refresh_main` → `listing_refresh_1038_notifications_and_store_writes_coalesce`:
  期限切れだけでは旧送り口が切れず、返答の採用・件数の更新後に後続 1 回を出して Clean に戻ることへ変更。STORES と書き込み完了数からの Queued 遷移の確認も残す。
- `automatic_filter_changes_invalidate_color_scope_and_schedule_reconciliation` → `listing_refresh_1038_explicit_filter_change_and_publication_color_scope`:
  明示変更では従来の失効、表の採用では適用済み signature を保って公開用の再照合を予約する期待へ変更。
- `display_revision_retires_old_read_and_reenters_the_existing_listing_loader` → `listing_refresh_1038_display_revision_retires_read_and_reloads_listing`:
  既存の再ロードの期待に、読み込み中 → clear、要求番号不変と Clean の確認を追加。

共有 runner への引き継ぎ (未実行):

- 関連 lib: `-E 'test(listing_refresh_1038) | test(auto_tag_listing::tests) | test(content_category)'` (ignored は通常実行から除外)。
- 計測: `-E 'test(listing_refresh_1038_measure)' --run-ignored only --no-capture` を 1 回実行し、結果を下の計測欄へ記録する。
- 本体 lib 全件は設計どおり、統括が master への取り込み後に実行する。

### 8.4 実行した静的確認・未実行の検証・判断待ち

- 実行した静的確認: 変更した Rust 4 ファイルへ直接 `rustfmt --edition 2024` を実行し、整形後の `rustfmt --edition 2024 --check` と `git diff --check` が成功。差分で変更範囲と呼び出し順を確認した。
- 未実行: cargo の build / check / test / nextest / clippy、共有 runner の関連 lib と本体 lib 全件、ignored 試験の実測、検証用バイナリのビルド、製品バイナリの起動と実機確認。今回の指示に従い、重いジョブは設計担当へ引き継ぐ。コミットはしていない。
- 上の 2 行は実装担当の時点の記録。その後、設計担当が run-heavy で関連 lib (`test(listing_refresh_1038) | test(auto_tag_listing::tests) | test(content_category)`) を nextest で実行して 57 件成功、ignored の計測試験も成功、`cargo fmt --check` 成功 (2026-12-10)。採用費用は §8.5 で許容と判断した。
- まだ実行していない検証: 本体 lib 全件 (統括が master 取り込み後に実行)、検証用バイナリのビルドと利用者の実機確認。
- §3 の入力補完の同型不具合候補は別項目として統括へ報告する。

### 8.5 計測結果

2026-12-10、設計担当が run-heavy で 1 回実行 (nextest、`dev` profile = 最適化なし。製品の release では短くなる)。20 万件・既存の表あり。

| 区間 | 時間 |
| --- | --- |
| 表の交換 (古い表の破棄を含む、`AutoTagListing::poll`) | 94.6 ms |
| `rebuild_visible_indices_for_metadata_publication` | 6.8 ms |
| 区分の件数 (`facet_content_category_counts`) | 185.2 ms |
| 詳細表示の並べ直しを含む作り直し (名前順) | 252.4 ms |
| 並べ直しだけ | 234.2 ms |

- 採用 1 回で UI スレッドにかかるのは、表の交換と見える項目の作り直しの約 0.1 秒 (詳細表示で並べ替え中ならさらに約 0.25 秒)。
  読み直し 1 回は 9〜12 秒かかるので、採用は自動タグ付け中でも約 10 秒に 1 回で、引っかかりは小さく間隔も長い。許容する。
- 区分の件数は区分のメニューを開いている間だけ計算する既存の経路で、今回の修正では変えていない
  (修正前は表が採用されず件数が 0 だっただけ)。メニューを開いたままの毎フレームの費用が問題になれば、件数の保持を別項目にする。
- 差分の読み直しは不要と判断した。

### 8.6 独立実装レビュー (2026-12-10、GPT-6.1 Sol / xhigh、read-only、HEAD f45cc8544)

- P1・P2 なし。P3 1 件 (本節の検証状態の記述が古い) を受け入れ、§8 冒頭と §8.4 を更新した。
- 判定: ACCEPT with changes。
- 再確認 (同じレビュー担当、HEAD 09552b7e1): P3 解消、追加指摘なし。最終判定 ACCEPT。
