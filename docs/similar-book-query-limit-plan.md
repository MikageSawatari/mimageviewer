# 「この本と重なる本」の照会上限と、更新中表示の削除 — 計画

- 状態 (2026-09-19): **完了**。作業 A (`040a6eb34`)・作業 B (`57456b8b3`)・作業 D (`02034bf7d`) は
  実装・自動検証・独立レビュー済み。利用者が実機で試し「動作は良さそう」と報告した (同日)。
  作業 C (実測としきい値の決定) も完了。
  作業 D は独立レビューで P1 / P2 なし、P3 の 2 件 (大型 fixture の上限指定、common 判定の境界を
  固定するテスト) を反映済み。実データでの確認は 0.7。
- 担当: 計画・実測 (作業 C)・受け入れ確認は ClaudeCode。実装・テストは Codex Sol xhigh、
  独立レビューは実装担当とは別の reviewer (`AGENTS.md` の Model Roles And Coordination)。
- 関連: [duplicate-detection-plan.md](duplicate-detection-plan.md) §19 (本単位の関係、確定値は §19.4)、
  [duplicate-detection-book-query-review-fixes.md](duplicate-detection-book-query-review-fixes.md)
  (照会 executor / engine の設計)、[next-release-backlog.md](next-release-backlog.md) §1.254。
- 対象はリリース済みの機能。**永続データの形式は変えない** (`similar.db` / `similar.base` の
  スキーマ・内容に触れない) ので移行は不要。

## 0. 経緯と観測 (出どころ付き)

### 0.1 利用者の報告 (2026-09-19)

お気に入り配下の、画像だけが約 8,700 枚入ったフォルダ (雑多な画像の詰め合わせ。以下「報告のフォルダ」) の
画像をフルスクリーンで開き、右パネルの「類似」を選ぶと、
「この本と重なる本」がずっと「調べています」のままになる。また同じフォルダを見ている間、
「調べています」がちらつく印象があった (利用者の記憶では、出たり消えたりではなく上下にずれて
いただけかもしれない)。後者は報告時点で再現しない。報告者は直前に Ctrl+G の全文索引を再作成していた。

### 0.2 perf ログ (`%APPDATA%\mimageviewer\logs\perf_events.jsonl`、同日セッション)

`similar_book` イベントは 3 組だけで、対象はすべて上記フォルダ。

| start (t) | wall | thread CPU | 終わり方 |
| --- | --- | --- | --- |
| 5191.1 s | 91.7 s | 88.2 s | `cancelled=true` |
| 11381.6 s | 197.1 s | 190.0 s | `cancelled=true` |
| 11614.3 s | 2.6 s | 2.5 s | `cancelled=true` |

- 3 回とも `end` と同時刻 (±5 ms) に `input/fs_close_key` → `nav/close_fullscreen_*` がある。
  キャンセルの契機は利用者がフルスクリーンを閉じた操作で、照会自体は一度も完了していない。
- 2 回目の実行中、全文索引の再作成は終わっており (`index/stored_text_bytes` の最終は t=10817.6 s)、
  類似索引の差分更新も 0 件 (0.3)。他の処理と競合していない状態で 197 秒では終わらなかった。
- wall と thread CPU がほぼ等しい。照会は 1 スレッドで CPU を使い切っている。

### 0.3 通常ログ (`mimageviewer.log`、同日セッション)

- `similar reconcile start ... kind=delta reason=watch_change` がセッション全体で 839 件。
  600 秒ごとの件数は 4800〜5400 s が 346 件で最多、11400 s 以降は 0 件。
- 1 回目の照会区間 (5191〜5283 s) に重なる差分更新は **54 件**、2 回目 (11381〜11579 s) は **0 件**。
- 同区間の 1 件あたり `elapsed_ms` は 33〜93。`image_book_pages` が 538→556 と増えていく
  画像フォルダが 1 つあり、1 枚増えるごとに `indexed=N` の更新と `unchanged=N` の更新が続けて走る。

### 0.4 `similar.db` の実データ (読み取り専用で参照、同日)

- 報告のフォルダは `kind=0` (画像フォルダの本)、`page_count=8723`。品質適格 8,723 ページ、異なる署名 8,109。
- 差分更新の発生源は、別のお気に入り配下にある当日付のダウンロード先フォルダ (`generation=198`、
  最終 mtime 10:43:40)。全文索引の再作成とは無関係。
- 完全一致の署名を 3 ページ以上共有する本は 193 冊、その `page_count` 合計は 135,964。
  (実際の照会は半径 32 なので候補はこれより多い。0.5 の 618 冊と整合する。)
- 本の規模の分布: `page_count` 3,000 以上が 27 冊、1,000 以上が 378 冊、全体は約 34,900 冊。

### 0.5 読み取り専用ベンチ (`similar_book_query_bench`、release、同日 12:59 の整合コピー、item 4,662,417 件)

| origin | ページ | ヒット | 1 回の照会 (wall) | user CPU |
| --- | --- | --- | --- | --- |
| 普通の本 A (ZIP) | 209 | 1 | 0.42 s | — |
| 普通の本 B (ZIP) | 399 | 1 | 0.57 s | — |
| CG 集 (ZIP) | 980 | 7 | 13.0 s | 12.4 s |
| ゲーム CG の ZIP | 5,225 | 6 | 27.3 s | 22.0 s |
| 1 万枚の画像フォルダ | 10,000 | 8 | 178 s | 160 s |
| 報告のフォルダ | 8,723 | **618** | **591 s** | 534 s |

- 各ケースとも起動後最初の 1 回は検索用データの準備で約 1 秒余分にかかる (表は 2 回目以降、
  重い 2 ケースは 1 回だけの値)。重い 2 ケースは最初の約 3 分を同時に実行した。
- 常駐メモリのピークは全ケースで 541〜552 MiB。ケース間の差はほぼ無い。
- **この時点のベンチは内訳 (候補の冊数・総ページ数・近傍検索の回数) を出さない**。作業 B の動機。
  内訳なしで「署名 1 つ約 0.7 ms」と概算したのは誤りだった (0.6 で訂正)。

### 0.6 内訳つきの再測定 (作業 B の計装入りベンチ、同じ索引コピー、同日)

6 ケースとも `result_sha256` が 0.5 の測定と一致した (作業 B が結果を変えていないことの実データでの確認)。
重い 2 ケースは今回は 1 つずつ順に実行した。

| origin | 異なる署名 | 候補の本 (発見 → 3 ページ以上) | 候補のページ | 近傍検索 (origin + 候補) | 所要 (origin 段 + 候補段) |
| --- | --- | --- | --- | --- | --- |
| 普通の本 A (209 ページ) | 209 | 1 → 1 | 209 | 209 + 0 | 0.42 s + 0.00 s |
| 普通の本 B (399 ページ) | 353 | 1 → 1 | 399 | 353 + 0 | 0.56 s + 0.01 s |
| CG 集 (980 ページ) | 948 | 7 → 7 | 6,288 | 948 + 5,226 | 1.8 s + 12.5 s |
| ゲーム CG の ZIP (5,225 ページ) | 2,843 | 6 → 6 | 16,914 | 2,843 + 10,212 | 6.6 s + 23.5 s |
| 1 万枚の画像フォルダ | 9,197 | 12 → 8 | 67,225 | 9,197 + 63,654 | 22.9 s + 145.3 s |
| 報告のフォルダ (8,723 ページ) | 8,109 | 902 → 618 | 334,578 | 8,109 + 295,636 | 19.8 s + 570.0 s |

- 所要時間は近傍検索の回数にほぼ比例し、**1 回あたり 1.9〜2.3 ms** (origin 段はページ読み込みと
  検索用データの準備を含むので 2.0〜2.5 ms)。
- 普通の本 A / B が速いのは、相手が自分の写しで、相手側の署名がすべて origin の memo に当たり
  候補側の近傍検索が 0 回だったため。相手が 1 冊でも中身が違えば、相手のページ数ぶんの検索が走る。
- 候補側の検索回数は候補のページ数の 0.60〜0.95 倍。検索前に分かる上界として候補のページ数が使える。
- 報告のフォルダは、origin 段の 20 秒を終えた時点で候補が 618 冊・33 万ページと確定している。

### 0.7 上限を入れた後の確認 (作業 D の入ったベンチ、同じ索引コピー、同日)

| origin | 結果 | 所要 | 備考 |
| --- | --- | --- | --- |
| 普通の本 A / B、CG 集 (980 ページ) | 従来と同じ | 従来と同等 (CG 集 13.9 s) | `result_sha256` が 0.6 と一致 |
| ゲーム CG の ZIP (5,225 ページ) | ページ数上限で対象外 | 0.003 s | 近傍検索 0 回 |
| 1 万枚の画像フォルダ | ページ数上限で対象外 | 0.006 s | 同上 |
| 報告のフォルダ (8,723 ページ) | ページ数上限で対象外 | 0.005 s | 0.6 では 590 s |
| 雑多な画像フォルダ (1,255 ページ) | 予算超過で打ち切り | 0.84 s | 候補 20 冊・10,849 ページの時点で早期打ち切り。origin 側の検索 79 回、候補側 0 回 |
| 雑多な画像フォルダ (972 ページ) | 予算超過で打ち切り | 0.89 s | 同上 (17 冊・12,374 ページ、origin 側 110 回) |

再測定の手順は §7。

## 1. 原因

### 1.1 終わらない照会

`similar_book_engine::query_snapshot` は次の順で動く。

1. origin の各署名について `resolve_signature_neighborhood` (半径 32 の近傍検索 + 近傍の所属本の解決)。
2. 3 ページ以上つながった本を候補に残す (`BOOK_MIN_MATCHED_PAGES`)。
3. **候補の本ごとに全ページを読み、origin の memo に無い署名すべてに同じ近傍検索をかける**
   (候補側ページの common 判定のため)。その後に対の分類とページ帯を作る。

近傍検索の回数は「origin の異なる署名数 + 候補の本すべての (origin に無い) 異なる署名数」になる。
時間を決めるのは origin のページ数ではなく候補側の総ページ数で、0.5 の表 (980 ページで 13 秒、
10,000 ページ・8 冊で 178 秒) と一致する。報告のフォルダは雑多な画像の詰め合わせで、無関係な
CG 集や画像フォルダと数枚ずつ偶然一致して候補が 618 冊に膨らんだ。

完了しても 618 冊の一覧は利用者の役に立たない。性能だけでなく結果の意味の面でも、この規模は
機能の対象外とするのが妥当。

### 1.2 ちらつき (推定。利用者の観測は 0.1 のとおり曖昧)

`ui_metadata_panel.rs` の `draw_similar_panel` は、`results_are_stale` が真のあいだ
「索引を更新中です。変更は更新完了後に結果へ反映されます」の 1 行と 8 px の余白を、
「この本と重なる本」の**上**に描く。`SimilarIndexManager::query_results_are_stale` は索引 worker が
`Running / AwaitingWatch / AwaitingArray` のあいだ真になる。

0.3 のとおり 1 回目の照会中は 60〜90 ms の差分更新が約 1.7 秒おきに走っていた。そのたびに
この行が数フレームだけ出て消え、下の「調べています」が上下に動いたと考えると、0.1 の印象と
「差分更新が 0 件の今は再現しない」の両方に合う。個別画像の見出し横の「(更新中)」も同じ契機で
点滅する (こちらは横に出るだけで位置は動かない)。

本の照会側には、実行中に「調べています」自体が消える経路は見つからなかった。このセッションでは
完了した照会が 1 つも無く、`BookQueryPoll` は常に `Preparing` だったため。

## 2. 決定事項 (利用者合意、2026-09-19)

1. 「索引を更新中です…」の行と、見出し横の「(更新中)」は**削除する**。索引が更新されたことを
   画面へ知らせる必要は無く、照会結果に更新が反映されるかどうかの厳密さも求めない。
   索引を初めて作っている最中の「準備中」表示は別物で、残す。
2. 一定ページ数を超える本は、**調べる側としても相手としても**本の重なり検索の対象外にする
   (対称のページ数上限)。超えた本を開いたときは、待たせずに理由を表示する。
3. ページ数上限だけでは「上限未満の詰め合わせ + 相手が数百冊」を止められないので、候補が
   出そろった時点の総ページ数で打ち切る**仕事量の予算**を安全弁として足す。
4. 上限と予算は定数で決め、空きメモリや経過時間など実行時の状態では変えない
   (同じ索引・同じ本なら必ず同じ結果になること)。
5. しきい値 (0.6 の実測を見て利用者が選択、2026-09-19): **ページ数上限 3,000、候補の総ページ数の
   予算 10,000**。目安は「最悪でも約 30 秒」。
   - 根拠: 近傍検索は 1 回約 2.3 ms。origin 段は最大 3,000 回で約 7 秒、候補段は最大 10,000 回で
     約 23 秒。候補段の検索回数は候補のページ数を超えない (実測 0.60〜0.95 倍)。
   - この値での既知ケース: 980 ページの CG 集 (候補 6,288 ページ、14 秒) は従来どおり結果が出る。
     5,225 ページのゲーム CG の ZIP はページ数上限で対象外になる (従来は 30 秒で結果が出ていた)。
     これは利用者が承知のうえで選んだ。1 万枚の画像フォルダと報告のフォルダは対象外。
   - 測定時の索引でページ数上限を超える本は 27 冊 (約 34,900 冊中)。
   - 比較した他の案: 6,000 / 20,000 (最悪約 60 秒、5,225 ページの ZIP も通る)、
     1,500 / 5,000 (最悪約 15 秒、980 ページの CG 集が打ち切られる)。
6. 照会の並列化は本計画の対象外 (§6)。

## 3. 作業

A と B は互いに独立で、挙動を変えるのは A だけ。D は C の結果が出てから着手する。

### 作業 A: 更新中表示の削除 (Small)

- `draw_similar_panel` の「索引を更新中です…」ブロックを削除する。
- `draw_similar_page_results` 側の見出し横「(更新中)」を削除する。**同じ origin の再照会中に前の
  結果を出し続ける挙動 (`retained_item_ready`) は残す**。消すのは文言だけ。該当フィールドの
  doc comment (「更新中」と明記して保持する、の記述) も現状に合わせる。
- これで使われなくなるものを残さない: `draw_similar_panel` の `results_are_stale` 引数、
  `App::similar_query_results_are_stale`、`SimilarIndexManager::query_results_are_stale`、
  `results_are_stale_override` とその setter、`SimilarPageView::showing_previous`
  (ほかに使い道が無ければ)、およびそれらだけを検証しているテスト。
- 回帰テスト: **索引 worker の状態 (待機中 / 実行中) を切り替えても、類似パネル内の
  「この本と重なる本」見出しの位置が変わらない**ことを検証する。文言の有無ではなく配置の不変を見る。
- `tests/ui_snapshot.rs` のスナップショットに差分が出たら、意図した差分だけであることを PNG で
  確認して更新する ([ui-snapshot-policy.md](ui-snapshot-policy.md))。

### 作業 B: 照会の内訳を計装する (Small、挙動不変)

今回、キャンセルされた 2 回の照会 (91 秒 / 197 秒) について「どこまで進んでいたか」がログから
分からなかった。ベンチも内訳を出さないので、上限を決める材料が無い。

- engine が照会 1 回の統計を返す。最低限: origin のページ数と異なる署名数、候補の本の数
  (3 ページ未満で落とす前 / 後)、候補の総ページ数、近傍検索の回数 (origin 側 / 候補側)、
  段階ごとの所要 (origin 側の探索 / 候補側の判定と分類)。
- **キャンセル・失敗で終わった場合も、そこまでの値を返す**。成功時だけ出す形にしない。
- 製品経路: perf の `similar_book` / `end` イベントへ上記を足す。perf 無効時に新しい計測コストを
  持ち込まない (カウンタの加算は可、時刻取得は既存の `perf::is_enabled()` の規律に合わせる)。
- ベンチ: `BenchQuerySummary` (または同じレコード) に同じ値を出す。出力形式を変えるなら
  ベンチ側の `SCHEMA_VERSION` を上げる。`result_sha256` の対象に統計を混ぜない
  (結果の同一性と計測値は別物)。
- 結果そのもの (`BookQuery` の中身) は 1 ビットも変えない。既存のオラクル比較・ベンチの
  `result_sha256` がそのまま通ること。

### 作業 C: 実測としきい値の決定 (ClaudeCode) — 完了 (2026-09-19)

B の入ったベンチで 0.5 の 6 ケースを取り直した (0.6)。値と根拠は §2 の 5。
[duplicate-detection-plan.md](duplicate-detection-plan.md) §19.4 への反映は、定数がコードに入る
作業 D と同じコミットで行う (文書だけ先に確定値を名乗らせない)。

### 作業 D: 上限の実装 (Medium)

値は §2 の 5 (ページ数上限 3,000、候補の総ページ数の予算 10,000)。

- **D-1 origin のページ数上限**: origin のページを読んだ直後、近傍検索を 1 回も行う前に判定する。
  超えていたら専用の終端結果 (例: `BookQuery::TooLarge`) を返す。
- **D-2 候補のページ数上限**: 上限を超える本は候補から外す。**ページの common 判定
  (`BOOK_MAX_BOOKS_PER_PAGE`) には手を入れない** — 上限超の本も「そのページを含む本」として
  従来どおり数える。変えるのは「相手として一覧に出すか、相手の全ページに近傍検索をかけるか」だけ。
- **D-3 仕事量の予算**: 候補が確定した時点 (D-2 の除外後) で候補の総ページ数を求め、予算を
  超えていたら、**候補側の近傍検索を 1 回も行わずに**専用の終端結果
  (例: `BookQuery::TooManyCandidates`) を返す。一部だけ調べて部分的な一覧を出すことはしない。
- **D-3 の早期打ち切り**: origin 段の途中でも、「すでに 3 ページ以上つながった、上限以下の候補」の
  ページ数の合計は単調に増えるだけで、最終的な合計の下界になる。この下界が予算を超えた時点で
  origin 段を打ち切って同じ終端結果を返してよい。最後まで走らせても結論は同じなので決定性は
  保たれる。報告のフォルダは origin 段だけで 20 秒かかるので (0.6)、これが無いと「対象外」と
  伝えるまでに最大 7 秒待たせる。候補のページ数は、その候補が初めて 3 ページに達したときに
  1 回だけ求める (数え方は次の項のとおり 1 つに揃える。行を読み込まず同じ条件で件数だけ数えても
  よい)。打ち切り時点の origin 側検索回数が全件より少ないことを
  統計で検証できる。
- ページ数の数え方は D-1 / D-2 / D-3 で 1 つに揃える (engine が実際に読む、現行 hash version の
  ページ行)。`container.page_count` と行数を場面ごとに使い分けない。
- 上限と予算は、既存の `dupe::book::Params` と同じ流儀で engine へ渡す値にする。テストが
  3,001 ページの fixture を作らずに小さい値で境界を検証できるようにするため。製品の値は
  `similar_index.rs` の `BOOK_*` 定数群に置き、`similar_book_query_verify` など同じ定数を
  複写している箇所も揃える。
- 終端結果は executor から見て通常の完了と同じ (`BookQueryTerminal::Ready`)。キャッシュされ、
  毎フレームの再実行や repaint 要求を生まない。
- UI (`draw_book_relations`): 見出しは出し、spinner は出さない。文言は
  「ページ数が多いため、重なる本の検索はできません」/
  「重なる候補が多いため、検索を打ち切りました」。固定の灰色を足さず既存の `DIM_COLOR` の
  流儀に合わせる。`python scripts/check_ui_glyphs.py` を通す。
- 旧経路 `similar_index.rs` の `query_book_ready*` はテスト・計測用のオラクルで、製品からは
  呼ばれない。上限は製品経路 (`similar_book_engine`) にだけ入れ、オラクル比較テストは
  上限以下のケースで従来どおり一致すること。
- 文書: `htdocs/mimageviewer/manual/fullscreen.html` の類似の節 (状態の列挙) に、ページ数の
  とても多い本・フォルダは対象外である旨を足す (版番号・内部用語なし)。`docs/spec.md` の
  該当箇所、[duplicate-detection-plan.md](duplicate-detection-plan.md) §19.4 の確定値も更新する。

## 4. 不変条件

1. 上限以下の本どうしの判定 (relation / 一致ページ数 / coverage / ページ帯の上書き) は、
   この変更の前後で同じ。変わってよいのは「上限超の本が相手から消える」ことだけ。
2. 同じ索引・同じ origin に対する結果は決定的。時間切れ・空きメモリ・負荷で結果を変えない。
3. 上限・予算で止まる照会は、近傍検索の重い段に入る前に終わる (D-1 は 0 回、D-3 は候補側 0 回)。
4. UI スレッドに新しい同期 I/O・DB 参照を足さない。判定は既存の照会 worker の中で行う
   ([ui-responsiveness.md](ui-responsiveness.md) §4)。
5. 照会 executor の所有関係 (client ごとの要求、FIFO、soft refresh / hard invalidate) は変えない。
6. detached viewer の述語・viewport 経路には触れない。触れる必要が出たら実装を止めて報告する
   (`CLAUDE.md` の凍結ルール)。
7. `similar.db` / `similar.base` へ書き込まない。

## 5. 受け入れ条件

- A: 索引 worker の状態で類似パネルの配置が変わらないテストが、削除前のコードで失敗し、
  削除後に通る。未使用になった API・テストが残っていない。
- B: `similar_book` / `end` に内訳が出る。**キャンセルされた照会でも出る**ことをテストで確認する。
  結果のハッシュが B の前後で一致する。
- D: 予算の早期打ち切りと、origin 段を最後まで走らせた場合とで、同じ終端結果になること
  (打ち切りは速さだけを変え、結論を変えない)。予算ちょうど = 対象、予算 + 1 ページ = 打ち切り。
- D: 境界 (ちょうど上限 = 対象、上限 + 1 = 対象外) を origin / 候補の両方で検証する。上限超の本が
  存在しても、上限以下の相手との判定が不変条件 1 のとおり変わらないことを、同じ fixture の
  「上限超の本あり / なし」で比べる。D-1 / D-3 で止まったとき、統計上の近傍検索回数が
  不変条件 3 のとおりであること。UI は文言が出て spinner が無く、repaint を要求しないこと。
- 実機確認 (利用者): 報告のフォルダで類似タブを開くと、待たずに理由が表示される。普通の本では
  従来どおり結果が出る。ダウンロード中など索引が頻繁に更新される状況でパネルが上下に動かない。

## 6. 対象外

- 予算超過時の部分的な結果。打ち切ると、丸ごとの写しが別の場所にある、という関係も表示されない
  (0.7 の 1,255 ページ / 972 ページのフォルダがこれに当たる)。一致の多い候補から順に予算の範囲だけ
  調べる形は考えられるが、「一部だけの一覧」をどう見せるかの設計が要るので今回は入れない。
- 照会の並列化。1 スレッドなので効果は見込めるが、ページ送りなど前面の処理と CPU を取り合うため、
  優先度と並列度の設計が要る。上限を入れた後に、13〜27 秒かかる中規模ケースの扱いとして別途検討する。
- 候補側の全ページに近傍検索をかける設計そのものの見直し (common 判定の省略・近似)。判定結果が
  変わるため、[duplicate-detection-plan.md](duplicate-detection-plan.md) の検証をやり直す規模になる。
- 画像が 1 枚増えるたびに、その画像フォルダの本全体を書き直して差分更新が 2 回走る挙動 (0.3)。
  1 回 60〜90 ms で実害は小さい。必要なら
  [similar-index-incremental-reconcile-plan.md](similar-index-incremental-reconcile-plan.md) 側で扱う。

## 7. 再測定の手順

`target-bench/` (gitignore 済み) にビルドと索引コピーを置く。実行中の本体や通常の `target/` に触れない。

1. ビルド: `cargo build --release --features dev-tools,portable --bin similar_book_query_bench --target-dir target-bench`
   (`portable` が無いと起動時に拒否される。`CARGO_INCREMENTAL=0` を付ける)。
2. 索引のコピー: `similar.base` をコピーし、`similar.db` は SQLite のオンラインバックアップで
   整合コピーを取る (本体が動いたままでよい。読み取りロックだけ)。コピー中に `similar.base` が
   書き換わっていないことを確かめる。
3. **コピーした DB だけ** `PRAGMA journal_mode=DELETE` にする。ベンチは WAL ヘッダのままの DB を
   拒否する。元の DB には触れない。
4. `--root` には、お気に入りのうち別バージョン索引が有効なものを、小文字・スラッシュ区切りで
   すべて渡す。`--origin` も同じ形式の container key。
5. 重いケースは 10 分かかる。`--warmup 0 --samples 1` で十分。
6. 0.5 の各ケースの具体的な container key は公開文書に書かない。測定機の
   `target-bench/results/*.jsonl` の `config` レコードに残っている。

## 8. 照会高速化 Stage A の実装引き継ぎ (2026-12-04)

今回の Stage A は §3 の旧作業 A〜D と別の高速化作業。設計担当からの指示に基づき、
`target/agy-opt1/response.md` の案 5・6・案 4 のエンジン部分を実装した。
実装担当は指示どおり cargo を一切実行せず、コミットもしていない。以下はコード上の根拠と、
共有ランナーで確認する内容 (実装時点の記録)。テスト・ベンチ・独立レビューの結果は、Stage B・C を
含めて §8.5 にまとめた。

### 8.1 A1: 同一 TX のヒット解決

変更先は `src/similar_db.rs` の `BookHitRow` / `BookHitResolution`、
`resolve_book_hits_raw_connection`、`BookPageOrderResolver` の raw-hit 関連メソッド、
`load_book_pages_connection`、`count_book_pages_connection`、`load_container_page_keys`、
`load_complete_zip_page_keys` と、`src/similar_book_engine.rs` の `query_snapshot` / `HitFactMemo` /
`resolve_hit_chunk`。

- 反復する SQL はヒット取得、本のページ取得、ページ件数、旧 ZIP の kind/state、旧 ZIP の
  全ページ key の **5 種類**を `prepare_cached` にした。reader の接続には他の cache 容量設定はなく、
  既定 16 枠内に収まる。snapshot 選択の base / delta 読み込みは照会ごとに高々一度の経路で、
  今回の反復 SQL へ含めていない。
- raw の射影は 15 列から 8 列 (`item_id`, `revision`, `pdq256`, `quality`, `container_key`,
  `page_index`, `hash_version`, `scan_state`) へ削減した。前 6 列を `BookHitRow` に保持し、
  後 2 列は eligibility へ変換する。hash 不一致を container 未完了より先に判定し、
  LEFT JOIN / Missing / 入力順 / 重複の保持は同じ。
- 呼び出し元を全検索した。engine の `resolve_hit_chunk` は同一性 3 項目、距離再計算、quality、
  eligibility、container の scope、補正後の `page_index.is_some()` を使う。
  `apply_eligible_book_hit_order` と resolver の raw-hit メソッドは item_id / container_key /
  page_index だけを使う。`effective_zip_order` の文字列ソート用 key は別の全ページ SQL で読むため、
  hit の item_key は不要。ナビゲーション情報は従来どおり完全な `SearchRow` から構築する。
  `similar_book_query_verify.rs` は独立 SQL による oracle で、raw-hit resolver を呼ばない。
  他の raw-hit caller は DB のテストのみで、軽い行型に合わせて identity の参照を変更した。
- `HitFactMemo` は `query_snapshot` の局所変数。raw-hit 解決だけから登録し、origin / 候補の
  `load_book_pages` からは先入れしない。quality / scope / eligibility を通る行には private ZIP
  ordinal を適用して記録する。それ以外の行は同一 TX・同一 scope では参加できない事実を保持する。
  上限は固定 65,536 件で、満杯なら新規登録を止めるだけ。未登録行は SQLite で通常解決する。
  各 chunk 内の未登録 item_id は最初の出現順で重複を除いて取得し、使用時は元の MIH 到着順へ戻す。
  common で未使用になる一括取得の末尾も `HitFact::Raw` として保持する。後でその行を使うときに
  同一性を検査してから順序補正し、`HitFact::Resolved` へ移す単一の型付き状態にした。
  使用前の順序補正を先行させず、取得済みの同じ item を SQLite に問い直さないため。
- memo hit でも item_id / revision / pdq256 の一致、256bit 距離の再計算、MIH 距離との一致と半径の検査を
  毎回行う。Missing と raw cardinality 不一致の Invariant 検査も残している。
- 文字列インターンは見送った。現状の `BTreeMap<String, u8>` と `Rare` の文字列順をそのまま保ち、
  候補発見・予算打ち切りの順序の証明を増やさない。提案の既読行先入れも今回の指示に従い採用しない。

### 8.2 A2: distinctive なページだけの直接比較

変更先は `src/similar_book_engine.rs` の `DirectBookEdges` / `visit_a` と構築箇所。
候補は `PreparedBookSide` 自体を参照し、`distinctive_slots()` の昇順で元の slot を visitor に渡す。
`PreparedBookSide::new` と `dupe::book::collect_reenumerated_row` はどちらも同じ候補側 params の
`quality >= min_quality && !common` を使う。製品では両側を同じ params で作り、radius も同じ定数。
そのため、受け手が採用する辺の列と slot / 距離 / tie-break は変わらない。

取消は走査件数 0, 1024, 2048, … と終了時、test probe は 1024, 2048, … で確認する。
probe は実 candidate_slot の数値を受け取る API ではないため、既存 probe テストの変更は不要。
`hamming256` は元の実装のまま。

### 8.3 A3: common 判定と resolver の再利用

変更先は `src/similar_book_engine.rs` の `query_snapshot`、
`resolve_signature_neighborhood` / 新しい `resolve_signature_books` / `resolve_hit_chunk`。

- origin の `HashMap<signature, SignatureNeighborhood>` を先に参照する順を保持し、
  候補専用の値だけ `HashMap<signature, bool>` として照会全体で共有する。
  メモの件数は保持候補の総ページ数以下 (製品の予算 10,000 以下)。候補間で同じ署名の検索を省く。
- 共通の検索本体 `resolve_signature_books` は common の真偽と本別 count の木を返す。
  origin の wrapper だけが non-common の木を `Rare(Box<[(String, u8)]>)` にする。
  候補では木を捨て、Vec / Box 化をしない。origin の `Rare` の内容・文字列順は同じ。
- raw hit の解決間隔を **9 → 18 → 36 → 64 → 64 … 件**へ変更した。
  non-common では従来の 64 件固定より増える呼び出しは高々 3 回。
  common の確定は今も同一 TX の有効・scope 内・quality 適格・page_index 有りの異なる 9 冊のみ。
  1 冊内の繰り返しページや上限超の本の扱いは変えず、Stopped なのに common でない場合の
  Invariant 検査も残す。MIH のブロック / バケット / posting の走査順は一切変更しない。
- origin 読み込みで作った `BookPageOrderResolver` をヒット・候補読み込みにも使う。
  重み上限と FIFO の実装・定数は変更しない。cache miss / 追い出しの際も同じ TX の全 key と
  同じ安定 comparator から同じ ordinal を再計算するため、結果を変えず cache の効き方だけが変わる。
  旧 ZIP のページ順は DB へ書き戻さない。

UI / executor / detached の変更はなく、所有関係や非同期の組み合わせも増やしていない。
単一 TX の既存 worker 内の局所メモと resolver 共用で済ませ、新しいモーダル化や worker は不要と判断した。
まれな失敗への回復機構は追加しない。

統計は `candidate_neighborhood_lookup_count` が候補間 memo hit 分だけ減り得る。
意味は従来どおり「メモに当たらずに開始した検索の回数」で、doc comment を明確化した。
origin の検索回数・候補数・ページ数の定義は変えない。各時間値は処理量の削減に伴い変わる。
テスト専用の SQLite item 読み取り数 / MIH hit 訪問数は `BookQueryStats` に追加していない。

### 8.4 追加・更新した回帰と実行引き継ぎ

新規テスト (すべて `similar_book_engine::tests`)：

| テスト名 | 確認する境界 |
| --- | --- |
| `similar_book_hit_fact_memo_matches_uncached_at_and_above_capacity` | 2 署名が同じ 2 item をヒット。無効 / 上限 1 (超過) / 上限 2 (ちょうど) で同じ本別判定、SQLite 読み取りは 4 / 3 / 2 |
| `similar_book_hit_fact_memo_keeps_prefetched_tail_after_common_stop` | common で未使用になった一括取得の末尾も保持。別署名で後から使うとき追加の SQLite 読み取りがない |
| `similar_book_cached_hit_rechecks_identity_and_distance` | memo hit 後も revision / pdq256 / 距離の不一致を Invariant にする |
| `similar_book_direct_distinctive_scan_matches_full_scan_edge_sequence` | quality 不足・common・半径外が混ざった候補で全ページ走査＋受け手述語と同じ辺の列。Stop 時の先頭辺も同じ |
| `similar_book_candidate_common_memo_is_shared_and_matches_dense_query` | origin に無い署名を候補 2 冊で共有。検索 1 回と独立 dense pair / strip による BookQuery 全体の一致、次の照会でも同じ |
| `similar_book_common_stops_after_nine_valid_books_before_exhaustion` | 8 / 9 / 12 / 63 冊の境界。後 2 ケースは全件走査せず 9 hit だけ訪問 |
| `similar_book_stale_zip_origin_matches_repaired_query` | 旧 page_order_version の ZIP を origin にし、private 順序と writer 修復後の BookQuery 全体が一致 |

既存テストの変更：

- `similar_db::tests::book_reader_raw_hit_resolution_preserves_order_duplicates_and_ineligibility` を
  `similar_book_reader_raw_hit_resolution_preserves_order_duplicates_and_ineligibility` に改名。
  旧 full SELECT を oracle として追加し、軽い射影の全保持列・eligibility・Missing・順序・重複を比較する。
  stale 行の container も未完了にして hash 不一致の優先順位を検証する。
  item_key の確認は、軽い行に残る一意 item_id / container_key の確認へ置き換えた。
- `similar_db::tests::book_reader_private_zip_order_matches_writer_repair_before_filtering` は
  raw-hit の item_key 参照を item_id、page_index 参照を軽い行のフィールドへ変更。
  期待する ordinal / eligibility は変更していない。旧 hash による穴・index None の補正・quality 0 も既存のまま確認する。
- engine 既存の `stale_zip_ordinals_match_the_current_filename_order` は候補 ZIP のテストなので変更せず、
  origin ZIP のケースを新規追加した。既存の統計件数の期待値を変えたテストはない。

設計担当の共有ランナーで、最初に追加分と既存の関連回帰を実行する：

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(/similar_book/) | test(/similar_db::/) | test(/dupe::book::/)'
```

この filter は `similar_book_engine` / `similar_book_query_*` / `similar_book_mih` と上記の
DB の旧名テストも含む。整形・ビルド・必要な全体 gate は共有ランナーの担当規律に従う。
`similar_book_query_bench` は同じ索引コピー・origin・root で変更前後の `result_sha256`
(metadata + outcome、統計は除外) の完全一致を確認し、所要時間・検索回数・メモリも比較する。

実装担当が確認したのは呼び出し元・述語・順序・上界と `git diff --check` のみ。
実データのハッシュ一致、速度向上、コンパイル・テスト成功はまだ確認していない。
案の Stage A に必要な前提に実装を止める不一致は見つからなかった。
Stage B/C の MIH 内側ループ・距離 0 優先・BaseArray / 永続形式・並列化は対象外のまま。

### 8.5 照会高速化 Stage A〜C の検証と計測 (2026-12-05、設計担当)

コミット (ブランチ `book-query-opt`): a6e77930e Stage A、c11d663bc Stage B1-4、86a49962f Stage B5、
e12c33c97・aa33e5ba6 Stage C、d9a6c7fc2 独立レビュー 1 回目の P2/P3 対応 (13 ブロックの表は、索引化された行が多く
16×16 の表より小さくなるときだけ使う)、7061db45c 構築のループをブロック優先に (下の「初回の照会」)。

- 関連テスト (nextest、`similar_book|similar_db::|dupe::book::|similar_search_array|book_query|book_mih|similar_index|
  similar_array_owner|base_round_trips`): Stage B で 320 件、Stage C で 326 件、P2/P3 対応後 329 件、7061db45c で 330 件、
  すべて成功 (設計担当が共有ランナーで実行)。本体 lib の全件は master への取り込み後に統括が流す。
- 独立レビュー (GPT-6.1 Sol / xhigh、読み取り専用): 1 回目 CHANGES_REQUESTED (P2: 2^21 行の固定しきい値で小さめの索引の
  メモリが増える、P3: 旧 candidate memo 契約の注記漏れ)、2 回目 (d9a6c7fc2) ACCEPT、3 回目 (7061db45c、構築のループ順) ACCEPT。

計測: 利用者の索引の整合コピー (2026-12-04、base 4,868,271 行) を読み取り専用で開く `similar_book_query_bench`
(release、`dev-tools,portable`)。各ケースでウォームアップ 1 回 + 計測 3 回、exe を交互に実行。
「2 回目以降」は計測 3 回の中央値、「初回」はウォームアップの 1 回 (MIH 索引の構築を含む)、メモリは計測中の
working set のピーク。変更前・A・B1-4・B5 は同じ回の計測、最終 (7061db45c) は別の回 (同じ回に B5 も流し、
B5 の値は ±5% 以内で一致)。`result_sha256` (metadata + outcome) は 11 ケースすべて、全段で変更前と一致した。

| ケース | 変更前 2回目以降 / 初回 ms | A | B1-4 | B5 2回目以降 / 初回 | 最終 2回目以降 / 初回 | ピーク MiB 変更前→最終 |
| --- | --- | --- | --- | --- | --- | --- |
| book209 | 504 / 1166 | 442 | 139 | 125 / 799 | 70 / 1065 | 565 → 552 |
| book399 | 757 / 1543 | 659 | 162 | 150 / 796 | 84 / 1073 | 564 → 548 |
| book980 | 14376 / 15244 | 7899 | 2204 | 2026 / 2692 | 1344 (最小 1168) / 2198 | 563 → 559 |
| dump1255 | 195 / 826 | 190 | 58 | 59 / 710 | 34 / 1135 | 567 → 552 |
| dump972 | 312 / 954 | 272 | 94 | 79 / 812 | 46 / 1118 | 569 → 552 |
| extra1897 | 2984 / 4529 | 2915 | 846 | 667 / 1368 | 341 / 1339 | 567 → 561 |
| extra485 | 1191 / 1960 | 1201 | 287 | 287 / 1001 | 140 / 1117 | 565 → 549 |
| extra872 | 11340 / 12802 | 5996 | 2149 | 1878 / 2979 | 816 / 1783 | 566 → 554 |
| 上限で打ち切る 3 ケース | 2〜5 / 6〜8 | 同 | 同 | 同 | 2〜7 / 4〜10 | 236〜239 → 同 |

- 候補側の近傍検索の回数は、候補をまたぐ common メモで book980 5,226 → 2,609、extra872 3,784 → 1,877。
  origin 側の回数は変わらない。
- **初回の照会**: Stage C の最初の形 (d9a6c7fc2) は、13 ブロックの表 (約 66 MB) へ行ごとに 13 か所ランダムに触る構築で、
  初回が B5 より約 2 秒遅かった (book209 2,610 ms、dump1255 2,930 ms)。7061db45c で、数え上げと充填をブロックを外側・行を
  内側にして、触る範囲を 1 ブロック分 (最大 8 MiB) に収め、初回を約 1.1 秒に戻した。出力は従来と bit 単位で同じ。
  それでも構築は B5 (16×16) より約 0.35 秒重く、**小さな本の初回だけは変更前より遅い** (dump1255 826 → 1,135 ms、
  dump972 954 → 1,118 ms)。大きな本は初回も速い (book980 15.2 → 2.2 秒、extra872 12.8 → 1.8 秒)。
  構築は同じ base に対して 1 回で、2 回目以降の照会と索引の差分 (delta) の更新では払わない。
- ピークメモリは全ケースで変更前より 4〜17 MiB 少ない。B5 と比べると 13 ブロックの表の分 2〜10 MiB 多い。
- **採用 (2026-12-05 利用者決定「C まで入れる」)**: B5 で止める案と比べ、小さな本の初回が約 0.3 秒遅くなる (起動後・base の
  作り直し後の最初の 1 回) 代わりに、2 回目以降と大きな本の初回が速くなる Stage C までを採用した。master へ f3b3d7ad1 で取り込み。
  初回の表の構築を空き時間に前もって行う案は、起動後の CPU・メモリの使用が増えるため今回は入れていない。
