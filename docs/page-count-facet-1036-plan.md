# ファセットバーの「ページ数」の絞り込み (§1.1036)

- 状態: **設計 (第 3 版、2026-12-10。設計の独立レビュー r4 で ACCEPT、§14)**。v6.0.0 に間に合えば入れる (利用者 2026-12-10「v6 に間に合えば」)。
- 担当: 設計・検収 = ClaudeCode Opus 5.5 / high、実装 = Codex GPT-6.1 Sol / high、独立レビュー = Sol / xhigh。
- ブランチ: `claude/page-facet-1036` (worktree `G:\home\mimageviewer-pagefacet`、master `b6626187f` から)。
- 関連: [長さの並べ替え・絞り込み (§1.762)](media-duration-sort-filter-plan.md) §5・§6、
  [ページ数バッジとページ数順 (§1.883)](book-page-count-badge-plan.md) §4・§6、
  [絞り込みの判定 key と取得の証明 (§1.835)](facet-projection-key-835-plan.md) §4.2、
  [詳細表示と絞り込み](details-view-and-filter-plan.md)。

## 1. 目的と範囲

ファセットバー (種類・拡張子・…・サイズ・長さ・状態・画像色) に「ページ数」を足し、本 (ZIP・PDF・EPUB・RAR・
ZIP の中の書庫) と画像フォルダをページ数の区分で絞り込めるようにする。利用者の要望 (2026-12-10、試用版の
スクリーンショット): 「長さ」はあるが「ページ数」が無い。

範囲外: Ctrl+G の検索構文のページ数条件、スマートフォルダの条件、Remote の絞り込み (Remote に絞り込みバーは無い)。

## 2. 現状 (コードで確認、master `b6626187f`)

- **一覧全体の取得はページ数でも既にある** (§1.883 段 2)。`ListingMetaRequirements { duration, ai, page_count }`
  の全件計画・完了の証明 (`listing_meta_scan_proof`)・停止 / 再開・読み込み中の文言
  (`lazy_metric_loading_text(LazyMetric::PageCount)`) は、ページ数順の並べ替えのために作られている
  (`src/app/duration_metadata.rs`)。今は `page_counts_wanted()` = 「並べ替えがページ数順で、この一覧で使える」だけ。
- 長さの絞り込み (§1.762 §6) は、同じ部品の上に次だけを足している:
  `duration_facet_requested` (App 全体の bool、一覧の install で `duration_preset.is_some()` へ戻す、
  `src/app.rs` 49695 行付近)、`duration_lengths_wanted()` への facet の項、`request_duration_facet_load()`
  (メニューを開いたとき)、`FacetFilter.duration_preset`、判定 (`duration_matches_preset`、`duration_scan_ready()` が
  真のときだけ適用、`src/app.rs` 81887 行付近)、件数 (`facet_duration_count`)、完了時の
  `rebuild_visible_indices` (`finish_details_lazy_session`)、メニュー (`draw_facet_duration_menu`)・チップ・
  ツールバー項目 `ToolbarFacetFilterItem::Duration` と既定への一回限りの補完
  (`toolbar_facet_duration_options_migrated`)、スマートフォルダへ追加するときの「無視される条件」。
- ページ数の値: `details_page_count_value(idx)` (詳細表示の列・サムネイルのバッジと同じ accessor)。
  対象は `details_item_supports_page_count` (ZipFile・PdfFile (EPUB を含む)・Folder・ZipDir の書庫・RAR)。
  ZipDir は表示中の ZIP の木からその場で読み (I/O なし、取得の対象外)、それ以外は `details_lazy_meta`。
  本でないフォルダ・パスワードの要る PDF・数えられなかったものは `Unavailable`。未変換の EPUB は変換を始めず、
  値は付かない (§1.883 §4.2)。

## 3. 状態を減らす検討 (CLAUDE.md「設計の簡素化」)

- **長さの絞り込みと同じ経路・同じタイミングにそろえ、新しい仕組みを作らない**。取得はページ数順と共有の
  全件計画・証明に乗せる (`ListingMetaRequirements.page_count` に facet の項を足すだけ)。新しい worker・DB 表・
  証明・停止状態を作らない。DB の schema は変えない。
- 増える状態は `page_count_facet_requested: bool` の 1 つだけ。寿命・立てる時点・戻す時点は
  `duration_facet_requested` と完全に同じにする (別の規則を作らない)。2 つの bool を 1 つの集合にまとめる案は、
  既存の長さの経路を書き換えることになり、v6 直前の範囲として大きいので採らない。
- **証明が立つまでページ数の条件だけを適用しない** (長さと同じ。利用者決定 §1.762 §9-4 と同じ体験)。
  取得中にページ数の分からない本を一時的に隠して、取得が進むたびに一覧が増減する組み合わせを作らない。
- 値は表示 (詳細列・バッジ) と同じ accessor で読む。並べ替え用の「fingerprint が一致する値だけ」の accessor
  (`listing_page_count_for_item`) は使わない。表示と絞り込みで別の値を見る組み合わせを作らない。
  そのかわり、**証明の `page_count` が「その証明を作ったときのページ数の判定設定」でだけ有効**になるようにし
  (§6.1)、証明が有効な間はメモリの値がすべて今の判定設定で取り直し済みであることを保つ。判定設定が変わったら
  `page_count` だけを未証明に戻し、既存の全件取得で取り直す。値が変わるたびに再投影する印を足す案は、
  取得の経路ごとに印を立てる場所が増えるので採らない。
- 取得中のモーダル化は採らない (長さと同じ。一覧はすぐ出し、停止・再開できる)。
- まれな失敗 (catalog が開けない・読めない等) は既定の割り切り (ログ + 通知)。取得の失敗は `Unavailable` で、
  ページ数の条件が有効な間は落ちる。

## 4. 区分 (利用者決定 2026-12-10)

利用者の言葉 (2026-12-10、統括経由):「区分は ～10,～20、～50、～100、～200、201～、くらいでおねがいします。」
固定 6 区分 + 範囲指定 (「長さ」に範囲指定があるのでそろえる)。ページ数は整数なので、**境界の数は小さい側の
区分に含める** (〜10 は 10 ページ以下、11〜20 は 11 ページ以上 20 ページ以下)。

| 区分 | 範囲 (ページ、両端を含む) |
| --- | --- |
| 〜10ページ | 1〜10 |
| 11〜20ページ | 11〜20 |
| 21〜50ページ | 21〜50 |
| 51〜100ページ | 51〜100 |
| 101〜200ページ | 101〜200 |
| 201ページ以上 | 201〜 |
| 範囲指定 | 下限 (以上)・上限 (以下)、ページ単位 |

- 型: `FacetPageCountPreset { Upto10, Pages11To20, Pages21To50, Pages51To100, Pages101To200, Over200, Range { min: Option<u32>, max: Option<u32> } }`
  (`FacetDurationPreset` と同じ形。`all()`・`label()`・`is_effective()`・`sanitized()`・`matches_pages(u32)`)。
  `sanitized()` は min > max を入れ替え、0 は None 扱い (長さ・サイズの Range と同じ規則に合わせる)。
  `Range { None, None }` は「範囲指定」の選択中で、条件としては効かない (`is_effective() == false`、長さと同じ)。
- ラベル (「長さ」の「〜1分」「1〜10分」「60分以上」に合わせる): 「〜10ページ」「11〜20ページ」「21〜50ページ」
  「51〜100ページ」「101〜200ページ」「201ページ以上」、範囲は
  「{min}〜{max}ページ」「{min}ページ以上」「{max}ページ以下」「範囲指定」。チップは「ページ数:{label}」。
- 範囲の入力欄は長さの `draw_facet_duration_value_row` と同じ部品 (下限の既定 1、上限の既定 100)。
- 区分の値は利用者の判断で変わり得る。値は `FacetPageCountPreset` の 1 か所 (`range_pages()`) にだけ書く。

## 5. 対象と判定

- 判定: `details_page_count_value(idx)` が `Known(n)` かつ `n > 0` かつ区分の範囲内の行だけを通す。
  それ以外 (画像・動画・音声・`Unavailable`・未取得・ファイル名スタックのセル・ドライブ一覧の行) は落とす
  (サイズ・長さの facet が値の無い行を落とすのと同じ)。
- 画像フォルダは「画像のみのフォルダを本として扱う」の ON/OFF に関わらず、画像の枚数で数える
  (詳細列・バッジ・ページ数順と同じ。§1.883 §7 の利用者決定 2)。本でない普通のフォルダ (画像が無い等) は落ちる。
- ZIP の中の書庫 (`ZipDir`、`is_archive`) は ZIP の木の値で判定する (取得は要らない)。
- **ドライブ一覧** (`items_are_drive_list`): バッジと同じく対象外で、**取得は要らない**。今のコードでは
  ドライブ一覧の details-meta は常に `Disabled` (`details_lazy_columns_visible()` が偽、`src/app.rs` 79219 行付近) で、
  証明は立たない。そこで取得の仕組みに 0 件の証明を作らせるのではなく、facet の側で即時に扱う:
  `page_counts_wanted()` の facet の項はドライブ一覧では偽 (要求を出さない)、`page_count_facet_ready()` =
  `items_are_drive_list || page_count_scan_ready()` をメニュー・判定の「適用してよいか」に使い、ドライブ一覧では
  件数 0・有効な条件では全行不一致とする。ドライブ行は `Folder` なので `details_item_supports_page_count` では
  除けない点に注意する (判定は `items_are_drive_list` で先に落とす)。details-meta のドライブ除外は変えない。
  (長さの絞り込みもドライブ一覧で「準備中」のままになる同型の問題があるが、範囲外として報告だけする。)
- `ignore` の規則・件数 (`facet_candidate_indices(FacetField::PageCount)`) は長さと同じ。
  `FacetField::PageCount` を足す。

## 6. 取得

長さの絞り込み (§1.762 §5.1・§6) と同じ規則にする。

- `page_counts_wanted()` = `page_count_facet_requested || facet_filter.page_count_preset.is_some() ||
  (今の並べ替え条件)`。facet の項は `lazy_metric_allowed` に依らない (**すべての一覧で使える**。Ctrl+G・
  コレクション・サブフォルダ展開・スマートフォルダ等を含む。長さと同じ)。継続条件であり「未取得がある間だけ」に
  しない。
- `request_page_count_facet_load()`: メニューを開いたときに `page_count_facet_requested` を立て、証明が無ければ
  `invalidate_details_meta_requirements()` (長さの `request_duration_facet_load` と同じ)。
- 一覧の install: `page_count_facet_requested = facet_filter.page_count_preset.is_some()`
  (`duration_facet_requested` を戻している同じ箇所)。
- 対象はその一覧の全部の本 (表示集合・他の絞り込み・可視範囲に依らない)。ページ数だけの要求で動画の probe・
  AI・日時・寸法を増やさない (既存の §1.835 / §1.883 の規則のまま)。
- `finish_details_lazy_session`: `completed.page_count && facet_filter.page_count_preset.is_some()` のときも
  `rebuild_visible_indices()`。
- 停止 / 再開は既存の details-meta の停止をそのまま使う。**停止中も証明済みの条件は保ち、未証明の条件だけを
  適用しない** (既存の証明保持の契約のまま。例: ページ数順で取得済みの後に長さの取得を停止しても、ページ数の
  条件は効き続ける)。
- 長さとページ数の絞り込みを同時に使うと、1 つの session が両方の要件を持つ (既存の union)。

### 6.1 証明の鮮度 (設計レビュー r1 P2-1、r2 P2-1〜P2-3 で改訂)

今の証明は一覧の世代と件数だけを見る (`ListingMetaScanProof::matches`)。一方、ページ数の値の正しさは
判定設定 (`image_folder_page_count_options` の fingerprint と Susie の `pool_revision`) と保存済み PDF パスワードにも
依る。一覧を install し直さずにこれらが変わると、証明は有効なまま、メモリには古い判定の値が残る。
変更は別ウィンドウで起きることもあり、cache・証明・pending は viewer context ごとに持つ
(`src/app/viewer_context_registry.rs` 4600 行付近) ので、変更した経路から全 context へ知らせる形は取りこぼしやすい。

**規則: ページ数の判定の identity を、各 context の metadata の持ち主が poll ごとに 1 回だけ取り、証明と照合する。**
設定の適用経路ごとに失効を書かない。

- `PageCountIdentity { fingerprint: i64, pool_revision: u64, pdf_configuration_revision: u64 }`。
  `fingerprint`・`pool_revision` は `image_folder_page_count_options` と同じ値、`pdf_configuration_revision` は
  `PdfPasswordStore::configuration_revision()` (`src/pdf_passwords.rs` 239 行付近。保存・削除で進むことを実装時に
  確かめる。進まない経路があれば報告)。pool の公開時にソート済み拡張子の `Arc<[String]>` を併せて保持し、
  `recognition_snapshot()` から拡張子と revision を同じ読取ロックで取る。identity はこの拡張子列と
  `&Settings` から設定・文字列の複製やソートなしで計算し、**pool 本体の Arc を UI に渡さない**。
  worker へ渡す `DetailsPageCountConfig` の設定コピーは走査開始時だけ作り、poll が捕捉した
  fingerprint / revision と同じ定義・同じ snapshot を使う。永続 cache の fingerprint の byte 列は変えない。
- 証明: `ListingMetaScanProof` に `page_count_identity: Option<PageCountIdentity>` を足す。共通の `matches()`
  (一覧の世代・件数) は変えず、フィールドごとの有効性を分ける: `page_count` は「`matches()` かつ
  `page_count_identity` が今の identity と一致」のときだけ証明済み。長さ・AI は今のまま。
- session の snapshot (`listing_meta_scan`) も開始時の identity を運ぶ。
- 結合 (`complete_listing_meta_scan`): `scan.requirements.page_count` が真で、scan の identity が今の identity と
  一致するときだけ、`page_count` を証明し identity を scan のものにする。scan の identity が古いときは、その scan の
  `page_count` だけを採らない (長さ・AI は採る)。`page_count` を含まない scan の完了では、既存の有効な
  `page_count` と identity をそのまま保つ (`..scan` で identity を `None` に上書きしない)。
- 照合の場所: details-meta の poll の先頭 (今の `unproven_listing_meta_requirements()` を計算する直前、
  `Disabled` で早く戻る分岐よりも前、`src/app.rs` 78861 行付近)。軽量な recognition snapshot から identity を
  1 回取り (行ごと・判定ごとには取らない)、
  - 証明の `page_count` があって identity が違えば、**`page_count` と identity だけを外す** (長さ・AI の証明と
    停止状態は保つ)。外したとき、ページ数の条件が有効なら `rebuild_visible_indices()` を 1 回呼ぶ
    (証明済み→未証明の遷移で、条件を素通しにした表示へ戻す。r2 P2-2)。
  - **ページ数を取得・証明する session だけ**、identity が今と違えば取り消して `NotRequested` へ戻す。
    全件要件に `page_count` を含む session と、可視バッジ・詳細列・選択情報などのページ数 target を
    要求した session が対象。長さ・AI 等だけの session は fingerprint / pool / PDF の identity 変化で取り消さない。
    途中で初めてページ数 target を加えるときも、旧 snapshot が stale なら旧 worker のキューへ送る前に取り消す。
    target を worker へ移した後や表示範囲が移った後も、すでに要求したページ数への依存は完了まで保持する。
  - 照合は mount されて poll される context で起き、park 中の context は再び mount されて最初の poll で照合される。
- 判定・件数 (`page_count_facet_ready()`) は証明の bit だけを見る (identity を行ごとに取らない)。identity の変化から
  次の poll までの最大 1 フレームは古い判定のまま。
- 保存済み PDF パスワードの変更 (`invalidate_details_pdf_page_count`、`src/app.rs` 80282 行付近) は今のまま
  (メモリの値の削除と `invalidate_details_meta_requirements()` による旧 session の取消。後者は証明を消さない)。
  証明の失効は poll の照合が `pdf_configuration_revision` の変化から行う。
- EPUB の変換世代は一覧の世代で表され、既存の証明の照合で失効する (追加の扱いは要らない)。
- この変更はページ数順の証明にも効く (判定の identity が変わった後、ページ数順の全件取得も取り直す)。並べ替えは
  自動では並べ直さない規則のままなので、見た目の変化は無い。

## 7. 費用 (release 計測済み、長さメニューとの比較で合格)

- 初めてページ数の絞り込みを使った一覧では、全部の本を数える (worker、進捗と停止あり)。費用はページ数順を
  初めて選んだとき (§1.883 §6.8) と同じで、詳細表示のページ数列の見出しで並べ替えたときにも払っている。
  ZIP は中央ディレクトリ (入れ子の合本は内側を展開)、RAR は header の走査、画像フォルダは read_dir 1 回、
  PDF は多くが `pdf_meta` の記録 (無ければ PDFium ワーカー)。記録済みなら catalog の 1 行の SELECT。
- 集約一覧 (Ctrl+G 等) では親フォルダごとの catalog を開く (既存の `ContainerCatalogCache`)。
- パスワードの要る PDF は資格情報の入力を求めず、保存済みのパスワードで開けなければ `Unavailable` (落ちる)。
- 未変換の EPUB は変換を始めないので値が付かず、ページ数の条件が有効な間は落ちる。マニュアルに書く。
- UI スレッドの費用: 判定と件数はメモリの値を読むだけ (I/O なし) だが、件数は
  メニューを開いている間の毎フレームに走る。ページ数は**候補一覧を 1 回だけ作り、1 回の走査で全 6 区分の
  件数を数える** (`facet_page_count_counts() -> [usize; 6]`、範囲指定の行は件数を出さない)。
  既存の長さメニューは `FacetDurationPreset::all()` の各区分 (現在 4 区分) ごとに
  `facet_duration_count` が候補一覧 (`facet_candidate_indices`、全件の他条件判定と `Vec` の構築) を作り直す。
  readiness・identity は集計・投影の単位で 1 回だけ取る。
  - 計測: 設計担当の release 計測では、合成の 10 万行 (本と画像が半々、ほかの絞り込みなし) で
    中央値 **11.3762 ms** (約 11.4 ms)、最小 10.5456 ms、最大 13.0724 ms となり、当初の 4 ms 基準を超えた。
    これは比較試験へ変更する前のページ数単独の値。
    その後の `3d648ff3b` の比較はページ数 10.3252 ms / 長さ 3.1905 ms (各中央値) だったが、
    動画なしでは長さ側がメタデータ参照前に false になるため、比較が不公平だった。
    本と動画が半々の修正版 (`daad8a5ae`) では、ページ数 11.2763 ms / 長さ 46.429 ms (各中央値、§15.7) で、
    ページ数は既存の長さメニューの約 1/4。
  - 持ち回りは採らない: 当初案の key (`rebuild_visible_indices` の revision、証明の `page_count` bit、
    証明の `page_count_identity`) では、編集状態など再投影を通らない入力を拾えない。
    入力の調査では、一覧 generation / 件数・遅延値 / タグ・AI・共有条件・日付跨ぎ・編集 projection / 共有の
    編集 key 集合の更新も考慮する必要があった。正しく保つには多数の producer に失効を散らす必要があり、
    1 つの漏れで古い件数が残る。15 ファイルに及んだ持ち回りの差分は設計担当が取り消した。
    状態の組み合わせを減らす方針に従い、今回は毎フレームの集計を維持する。
  - 合格の基準は既存の長さメニューとの比較へ変更する。同じ合成の 10 万行 (本と動画が半々) で、
    (a) ページ数の全区分を 1 回取得する費用と、(b) 長さの全区分へ `facet_duration_count` を 1 回ずつ呼ぶ
    1 フレーム分の費用を release 構成で測り、**(a) の中央値が (b) の中央値以下**なら合格とする。
    4 ms の判定は外す。`page_facet_1036_counts_bench` は各々 25 回の中央値・最小・最大を出力する。
    動画 5 万行には source stamp が一致する長さのメタデータを入れ、長さ側も全区分で
    `details_lazy_cache_key` の String 生成と HashMap 参照まで進む条件にする。
    長さは 30 秒・5 分・30 分・120 分を均等に設定する。試験では両方の候補件数が 10 万で、
    両方の取得の証明があり、各区分の期待件数がすべて非 0 であることも確認する。
  - `perf::event("facet", "page_count_counts")` (候補件数・ms) は、現在どおりメニューを開いた最初の
    集計フレームだけ記録する。今回は変更しない。
  - 全ファセットメニューの件数を 1 か所で持ち回る改善は、別のバックログ項目とする。今回の対象には含めない。
  計測は既存の `details_meta/listing_meta_scan_complete` (page_count) と details-meta の区間でも行う。
**大きな PDF・RAR のフォルダでの実測は、利用者の perf ログで確かめる** (エージェントは
  製品を起動しない)。

## 8. 設定・永続データ

- `FacetFilter.page_count_preset: Option<FacetPageCountPreset>` (`#[serde(default)]`)。`settings.facet_filter`
  と同じく保存する。`is_active()`・`clear()`・`sanitize` (`sanitized()`) に足す。
  - 新しい field なので、v5.17.0 以前の serde は未知の field として無視する (`FacetFilter` に `deny_unknown_fields`
    は無い)。`Range` を含む値も field ごと無視されるので、サイズの `size_extended_stash` のような退避は要らない。
  - ただし settings.db をそのまま旧版で開く通常のダウングレードには、既存の版番号のゲート (保存元の `app_version`
    が新しければ deserialize の前に `Incompatible`、`src/settings_db.rs` 701・2012 行付近) が先に効く。この境界は
    この変更で新しく生じるものではなく、変えない。JSON を旧版が読んで保存した場合は、新しい区分・ボタン・marker が
    失われる (設定全体は壊れない)。新しい退避 carrier やゲートの変更は足さない。
  - 新しい版が旧設定を読むと `None`。移行コードは要らない (field の追加だけ)。
- `ToolbarFacetFilterItem::PageCount` (ラベル「ページ数」、`all()` の並びは `Duration` の直後)。
  旧版の serde は `#[serde(other)] Unknown` として読み、表示しない (旧版が保存すると項目は消える。長さを足したとき
  と同じ。上の版番号のゲートの説明も同じ)。
- ツールバーの既定への補完 (→ §11 問 2): 長さと同じ marker 方式。`toolbar_facet_page_count_options_migrated`
  (`#[serde(default)]`、新規の既定は true)。保存済みの一覧が「ページ数を足す前の既定」(今の既定 = 長さ入り) と
  完全に一致するときだけ、一回限りで既定へ置き換える。変更済みの一覧はそのまま (利用者は右クリックで足せる)。
  - marker は環境設定ダイアログの OK で live 値を引き継ぐ箇所 (`toolbar_facet_duration_options_migrated` の隣、
    `src/settings.rs` 12116 行付近) と、設定の引き継ぎ (`src/settings_transfer.rs` の分類表、856 行付近) に足す。
  - `NameFilter` の stash と同じ比較の作法 (stash を消費せず sanitize 後と同じ候補で比べる) を守る。
  - 補完 helper は長さの `migrate_toolbar_facet_duration_options` の 2 つの入口 (`src/settings.rs` 10019・10909 行
    付近) と、bootstrap の保存判定 (11084 行付近) の全部に足す。新規の既定 (9190 行付近) は true。
- 対象のデータは未リリース (新しい field と新しい値) で、既存の field の意味は変えない。
- `FacetFilter::clear()` は `Default` の代入なので個別の追加は要らない。設定の転送 (`settings_transfer`) は
  `facet_filter` 全体を既存どおり扱い、追加が要るのは marker の分類だけ。MCP の `get_settings` は転送対象の設定
  だけを返し、`facet_filter` は公開していない (`src/app/agent_settings.rs` 80 行付近) ので変更しない。

## 9. UI

- ツールバーの「長さ」の直後に「ページ数」のメニューボタン。中身は長さのメニューと同じ構成:
  取得中は「ページ数を読み込み中 n/m」+「停止」、停止中は「ページ数の読み込みを停止中」+「再開」、
  準備中は「ページ数を読み込み準備中」。証明が立った後は「すべて」・区分 (件数付き)・「範囲指定」と入力欄。
- 有効な条件のチップ「ページ数:21〜100ページ」。全解除で消える。
- スマートフォルダへ今の条件を追加するとき、長さと同じく「無視される条件」に「ページ数: {label}」を出す
  (`src/ui_dialogs/smart_folder_editor.rs`)。
- 文言を変えたら `python scripts/check_ui_glyphs.py`。絵文字・環境依存の記号は使わない。
- 見た目が変わるので、ファセットバー・ツールバーの UI スナップショットを更新して目視する。長さの
  `draw_duration_facet_bar_snapshot_fixture` に倣った fixture を足すか、既存の fixture に含めるかは実装時に
  既存のスナップショットの構成で決める (1 枚で十分)。

## 10. 複数ウィンドウ・Remote・キー・MCP

- `page_count_facet_requested` は `duration_facet_requested` と同じ扱い (App 全体の bool。viewer context の
  bundle では swap していない)。`listing_meta_scan_proof` は既に context ごとで、要件の型も変わらない。
  detached 述語・viewport 経路には触れない。触れることになったら止めて報告する (CLAUDE.md の凍結ルール)。
- Remote: 絞り込みバーが無く、`FacetFilter` を wire に載せていない (`src/remote_ipc` に `duration_preset` の
  参照は無い)。変更しない。
- キー: 絞り込みのメニューに対応する `KeyAction` は無い (長さにも無い)。追加しない。
- MCP: `get_settings` は `facet_filter` を返していない (§8)。変更しない。

## 11. 利用者の決定 (2026-12-10、統括経由)

1. **区分の値**: **決定済み** (2026-12-10、利用者。§4 の 6 区分 + 範囲指定)。
2. **ツールバーの既定に足す**: **決定済み** (2026-12-10、利用者)。長さと同じ marker 方式で、既定のままの
   利用者にだけ一度足す (§8)。
3. **画像フォルダ**: **決定済み** (2026-12-10、利用者)。サムネイル右下の P 表示 (バッジ) とページ数順の並べ替えと
   同じ基準で数える (本として扱う設定に関わらず枚数)。3 つの数え方が同じ関数を使っていることを試験で確かめる (§12)。

利用者の言葉 (2026-12-10、統括経由):「ページ数については、既定でボタンを足す、画像フォルダはサムネイル右下のP表示や、
ページ順ソートと同じ基準がよいので、揃えてください」

## 12. 検証計画 (実装時)

状態遷移・handler レベルの試験を、長さの試験 (`src/app/tests/duration_762.rs`、`src/app/tests/facet_835/`)
とページ数順の試験 (`src/app/tests/page_sort_883.rs`・`page_badge_883.rs`) に倣って足す。

- 型: 区分の境界 (10/11、20/21、50/51、100/101、200/201、0 は通らない)、範囲の sanitize (入れ替え・0・両方 None)、ラベル、
  `is_effective`、serde の round trip、旧 JSON (field 無し) が `None`、v5.17 相当の struct が新 JSON を読める
  (未知の field を無視して既存の field が保たれる)。
- ツールバー: 旧既定と完全一致のときだけ補完、変更済みは保持、marker の二度目は何もしない、旧版相当の enum で
  `PageCount` が `Unknown` として読める。環境設定の OK で marker と一覧が live 値のまま。settings_transfer の
  分類表の検査が通る。
- 取得: メニューを開くと全件計画に `page_count` が入る・プリセットが有効なら install 後も入る・install で
  `page_count_facet_requested` が preset の有無へ戻る・ページ数だけの要求で動画 probe / AI / 日時 / 寸法を
  増やさない・長さと同時に使うと 1 つの session が両方を持つ・ドライブ一覧では証明を作らず worker を起こさず facet の側で即時に扱う。
- 判定: 証明前は条件を適用しない (全部通す)・証明後に区分で絞る・完了時に `rebuild_visible_indices` が走る・
  画像 / 動画 / Unavailable / 0 / スタックセルは落ちる・ZipDir は木の値で判定・件数は自分の field を無視した
  候補から数える・削除 / 追加で証明が失効して取り直す (既存の proof 試験に page_count の facet の場合を足す)。
- 停止: 証明済みの条件は停止中も効き、未証明の条件だけが素通しになる (証明済み / 未証明を混ぜた停止・再開)。
- 鮮度 (§6.1): 証明の後に `pool_revision`・fingerprint・`pdf_configuration_revision` のどれかが変わると、次の
  poll で `page_count` と identity だけが外れ (長さ・AI の証明と停止状態は残る)、条件が有効なら再投影されて
  素通しになり、全件取得で取り直して再び絞られる・失効の後、取り直しの完了前に停止しても、未証明のページ数の
  条件だけが素通しのまま・session の途中で identity が変わったら取り消され、その scan の `page_count` は証明しない・
  `page_count` を含まない scan (長さだけ等) の完了で、既存の有効な `page_count` の証明と identity が消えない・
  別ウィンドウでパスワードを保存した後、元の context を mount すると最初の poll で失効する
  (`invalidate_details_pdf_page_count` は mount 中の context にしか作用しない)。
- 同時要求: 長さ facet + ページ数 facet + ページ数順を同時に使う、途中で要件を足す / 減らす。
- 集約一覧 (Ctrl+G 相当・コレクションのどれか 1 つ) で、表示列・バッジが OFF でも、表示集合の外の行と、別の親
  フォルダの本まで実際に取得し、証明が立つこと (要件が立つだけで終わらせない)。ページ数順の
  `lazy_metric_allowed` に依らないこと。
- ドライブ一覧: poll を繰り返しても worker を起こさず、「準備中」や再開できない状態にならず、件数 0・条件有効で
  全行が落ちる。
- 複数 context: park / mount / fork / drop で cache・証明・pending が所有 context に残り、兄弟の context を
  変えない (既存の viewer_context_registry の試験に page_count の facet の場合を足す)。
- 件数: 1 回の集計で候補一覧を 1 回だけ作り、6 区分の件数が区分ごとに数えた結果と一致する。持ち回りを作った
  場合は、ページ数の条件なしでメニューを開いたまま identity が変わり、取り直しが完了すると件数が新しい値になる。
- スマートフォルダへ追加する時の「無視される条件」にページ数が出る。
- 数え方の一致 (§11 の 3): 同じ画像フォルダ (本として扱う設定 OFF を含む) と ZIP・PDF について、絞り込みの判定・
  サムネイルのバッジ (`thumbnail_page_count_text`)・ページ数順の値 (`listing_page_count_for_item`) が同じ
  取得結果 (`details_lazy_meta` の page_count、同じ fingerprint) から同じ数を出すことを試験する。
- UI スナップショット (ファセットバー / ツールバー) を更新して目視。`check_ui_glyphs.py`。
- テストはファセット・ページ数・長さとその関連の filter だけ (lib 全件は統括が master 取り込み後)。

## 13. 文書

- マニュアル (`htdocs/mimageviewer/manual/`) の絞り込みの説明に「ページ数」を足す: 対象 (本と画像フォルダ)、
  初めて使う一覧では数えるまで条件が効かないこと (進捗・停止)、ページ数の分からないもの (画像・動画・
  未変換の EPUB・開けない PDF) は条件の有効中は出ないこと。版番号・実装用語は書かない。
- 製品ページ (`htdocs/mimageviewer/index.html`) に絞り込みの列挙があれば足す。
- [details-view-and-filter-plan.md](details-view-and-filter-plan.md) の facet の一覧、`docs/README.md` の索引に
  この設計書を足す。
- 通信・データ保存・権限は変えないので、privacy と「安心して使えます」は変更なし。

## 14. 設計レビュー

### 14.1 r1 (Sol xhigh、2026-12-10、session `01a25b99-e953-7bc3-9c83-296c3d52c34f`): REVISE

- P2-1 証明後のページ数の更新で再投影されない → §3・§6.1 (証明に判定設定の identity を持たせ、変わったら
  `page_count` だけ未証明に戻す。PDF パスワード変更も `page_count` だけ外す)。
- P2-2 ドライブ一覧では 0 件の証明が立たない → §5 (facet 側で即時に扱う)。
- P2-3 毎フレームの件数集計 → §7 (候補一覧 1 回・1 走査で全区分、最初のフレームだけ perf event)。
- P3-1 ダウングレードの説明が版番号のゲートと矛盾 → §8。
- P3-2 停止時の規則 → §6 (証明済みの条件は保つ)。
- 追加の試験 (鮮度・同時要求・集約一覧の実取得・ドライブ一覧・複数 context) → §12。

### 14.2 r2 (同じ session、2026-12-10): REVISE

- P2-1 設定・PDF パスワードの変更による失効が別 context に届かない → §6.1 を「各 context の poll で identity を
  1 回照合」に改めた (設定の適用経路ごとの失効は書かない)。identity に `pdf_configuration_revision` を入れた。
- P2-2 失効時の再投影 → §6.1 (外した時点で条件が有効なら `rebuild_visible_indices` を 1 回)。
- P2-3 identity を足した証明の結合規則 → §6.1 (ページ数を証明した scan の identity だけを採る。含まない scan は
  既存を保つ。`matches()` とフィールドごとの有効性を分ける。`invalidate_details_meta_requirements` の説明を訂正)。
- P2-4 件数の費用 → §7 (10 万行で 4 ms 以下を合格の基準、超えたら持ち回り。`pool_revision()` は RwLock なので
  単位ごとに 1 回)。
- P3 §12 のドライブ一覧の旧記述 → 直した。

### 14.3 r3 (同じ session、2026-12-10): REVISE

- P2 §7 の件数の持ち回り (基準を超えたときの対策) の key が、条件なしで identity が変わった後の取り直しで古い件数を
  残す → key に証明の `page_count_identity` を入れた。試験を §12 に足した。r2 の指摘はすべて解消と確認された。

### 14.4 r4 (同じ session、2026-12-10): ACCEPT

- r3 P2 の解消を確認、新しい指摘なし。

## 15. 実装記録 (2026-12-10、実行検証待ち)

### 15.1 変更箇所

| ファイル | 変更 |
| --- | --- |
| `src/settings.rs` | `FacetPageCountPreset`、`FacetFilter`、toolbar 項目、marker と補完の両入口・bootstrap 保存判定・環境設定 OK の live carry、型・互換・移行・DB 再読込試験 |
| `src/settings_transfer.rs` | marker の分類、分類件数、転送対象外の試験 |
| `src/app.rs` | requested の宣言・初期化・install reset、poll の identity 照合、pending の identity 所有、worker と同じ snapshot、完了時再投影、facet 判定 |
| `src/app/duration_metadata.rs` | 要求・readiness・判定・候補一覧 1 回 / 1 走査の件数、identity を持つ scan / proof と部分結合 |
| `src/app/metadata_ops.rs` | `FacetField::PageCount` |
| `src/ui_main.rs` | 長さと共用の整数入力部品、ページ数メニュー・chip・dispatch・最初の集計だけの perf、純描画 fixture と UI handler 試験 |
| `src/ui_dialogs/smart_folder_editor.rs` | 無視される条件と試験 |
| `src/lib.rs`、`tests/ui_snapshot.rs` | fixture の export と snapshot 試験登録。PNG は作成・更新していない |
| `src/app/tests/page_facet_1036.rs`、`src/app/tests.rs` | 回帰・計測試験と module 登録 |
| `src/app/viewer_context_registry.rs` | 既存 proof fixture の identity、park / mount / fork / drop の回帰試験のみ。製品の detached 述語・viewport 経路は変更していない |
| `src/app/tests/duration_762.rs`、`page_badge_883.rs`、`page_sort_883.rs`、`facet_835/proof.rs`、`facet_835/visible_requirements.rs` | pending fixture・planner 呼出の型変更への追随。旧計画が設定変更をまたいで続く試験は今回の取消規則へ更新 |
| `htdocs/mimageviewer/manual/grid.html`、`htdocs/mimageviewer/index.html` | 対象・区分・両端を含む範囲・取得待ち・停止・未変換 EPUB / 開けない PDF の扱い、スマートフォルダに保存しない条件、製品の機能一覧 |
| `docs/details-view-and-filter-plan.md`、`docs/spec.md`、`docs/README.md`、本書 | facet 一覧・設定仕様・索引・実装記録 |

### 15.2 §6.1 設定適用経路の台帳

fingerprint の入力は `folder_scan::image_page_recognition_fingerprint_with_pool` の
`file_type_visibility`、`skip_image_if_video_exists`、`same_name_folder_book`、
`skip_archive_if_zip_exists`、`skip_epub_if_pdf_exists`、`show_hidden_files`、
`skip_duplicate_images`、書庫 / EPUB の Ignore 判定、`susie_enabled`、`image_ext_priority`、
ネイティブ / Susie の拡張子集合。自動で画像フォルダを本として開く設定は入力に含めない。

| 適用入口 | 既存の一覧 install / 再読込 | 今回の扱い |
| --- | --- | --- |
| 起動の設定読込・bootstrap (`Settings::load_with_recovery` / `apply_load_time_migrations`) | 新しい App / 一覧。以前の proof はない | field の既定と toolbar 補完。schema は変更なし |
| 環境設定の各 draft 入力 → `commit_preferences_dialog` → `install_preferences_settings` (`ui_dialogs/preferences.rs`) | ファイル種類は `apply_file_type_visibility_change`、同名・優先拡張子・書庫・EPUB・隠し項目等は `reload_current_folder_preserving_override`。fullscreen 中は `pending_reload` へ遅延。park 中の兄弟一覧を一括 install しない | mounted context の次の poll で照合。再 install 済みなら元から proof はない |
| 環境設定の取り込み (`ui_dialogs/preferences/transfer.rs`) | 取り込み時は draft のみ。OK で上記と同じ適用 | 専用の失効処理を足さない |
| MCP `set_settings` (`app/agent_settings.rs`) | 検証後に headless draft を作り、同じ `commit_preferences_dialog` を通る | 同じ poll。MCP の公開設定項目は変更なし |
| Susie enabled / parallel の環境設定 OK | `susie_loader::reload` とフォルダ再読込を要求。pool の非同期置換完了はそれより後にもなる | `pool_revision` を fingerprint と一緒に照合 |
| Susie ページ「プラグインを再読み込み」 (`ui_dialogs/preferences/pages.rs`) | **一覧 install / 再読込なし**。draft の enabled / parallel で pool reload | poll の照合で page_count だけ失効。pool は `PoolState::replace` の採用時だけ revision が進む |
| 書庫変換の「次回から確認しない」 (`archive_convert.rs`) | Ask → Convert を live 保存して変換開始。この設定変更自体では install しない | Ignore か否かは変わらず fingerprint 不変。変換後の一覧世代は既存規則 |
| EPUB 変換の「次回から確認しない」 (`epub_convert.rs`) | Ask → Convert を live 保存、同上 | 同上 |
| 設定の復元・完全リセット (`settings_restore.rs`) | 成功後に終了し再起動。live の proof を保つ設定差替ではない | 次の App に proof を持ち越さない |
| PDF 保存パスワード (`app.rs` の PDF 保存)、PasswordRequired 後の削除 | 通常は一覧 install なし。既存 `invalidate_details_pdf_page_count` がメモリの値を削除し旧 session を取消 | `configuration_revision` の変化を poll が検知して page_count だけ失効 |
| 削除完了の `purged_pdf_password_paths` | 削除処理の一覧更新に加え、App の store に `remove` を適用 | live revision も進む。park された proof も再 mount 後の poll で照合 |
| 改名の `rename_key_migration::migrate_pdf_password` | 別に `load()` した store で旧 → 新の `set` / `remove` / `save`。改名完了は context の rehydrate / 一覧更新経路を通るが、App の password store の差替はしない | **既存の境界として設計担当へ報告**。この別 store の revision は App の identity には伝わらない。今回、改名・context 更新経路には手を加えていない |

`PdfPasswordStore::set` は DPAPI 暗号化成功時、`remove` は保存済み行が実際に消えたときに
`bump_credential_revision` を通り、パス単位と全体の revision がともに進む。
失敗した保存や存在しない行の削除では進まない。削除 worker の `purge_paths_at` は別 store の
entries を直接削除するが、完了時に上表の live `remove` が行われる。改名の別 store の制限は上表のとおり。

照合は `Disabled` より前、poll の先頭で options / identity を 1 回取得して行う。
その poll で新しい session を始めるときも同じ options を worker 設定へ渡し、planner・完了処理は
捕捉済み identity を使う。行ごと・件数の区分ごとに identity を計算しない。
pending の従来の `pool_revision` を `PageCountIdentity` に置き換え、別の pending 状態は追加していない。
読み取りだけで兄弟 context の cache / proof / pending を変更しない。

### 15.3 設計との差・既存の問題・検収で判断する点

- 製品動作の設計変更はない。整数の範囲入力は長さの部品を単位付き helper に分けて共用した。
  snapshot は長さとは別の純描画 fixture と 1 枚の登録にした。
- 1 回の集計は候補一覧を 1 回だけ作り、各候補のページ数を 1 回読んで 6 区分を数える。
  メニューを開いた最初の集計だけ `facet/page_count_counts` に candidates と ms を記録する。
  当初は 4 ms の計測後に §7 の key で持ち回る案の適用を判断する予定だった。
  計測後の取りやめと比較基準の変更は §7・§15.7 を参照。
- 長さの絞り込みがドライブ一覧で「準備中」のままになる既存の問題は修正していない。
- PDF 改名時の別 store → App の資格情報同期は上表の既存の制限。設計担当に今回の範囲との
  切り分けを判断してほしい。未確認の実行結果や、実装の独立レビュー結果は記録していない。

### 15.4 試験と runner 向け filter

新設・今回の契約へ更新した試験名はすべて `page_facet_1036` を含む。
lib の通常試験 34 件、ignored 計測 1 件、integration snapshot 1 件を定義した。
新しい lib 試験の中心は `src/app/tests/page_facet_1036.rs` (通常 22 件と計測 1 件)。
pool の変更は古い identity の注入、PDF の変更は既存の test 用 revision 更新 API でも検査する。
設定・PDF の実 revision 変化を poll する試験もあり、UI handler と context 所有の試験は別に定義した。
候補構築の実呼出回数を数える hook は増やさず、単一候補構築のコードと、候補件数・独立集計との一致で確認する。

設計担当向け実行例 (この実装作業では実行していない):

```powershell
cargo test -p mimageviewer --lib page_facet_1036
cargo test -p mimageviewer --test integration page_facet_1036_bar_narrow_dark
cargo test -p mimageviewer --release --lib page_facet_1036_counts_bench -- --ignored --nocapture
```

関連する既存 filter: `duration_762`、`facet_835`、`page_sort_883`、`page_badge_883`、
`duration_presets`、`duration_toolbar`、`transfer_classification`。
PNG の生成・目視と通常比較は設計担当が行う。

### 15.5 自分が実行した静的確認と未実行の検証

- 直接の `rustfmt --edition 2024 --config skip_children=true` と `--check`:
  本体・lib 試験等の変更 16 ファイルで成功 (cargo は使っていない)。
- `rustfmt --edition 2024 --check tests/ui_snapshot.rs`: exit 1。既存の snapshot / manual_figures の
  未整形箇所を検出。HEAD と変更後の snapshot ソースを同じ rustfmt に通し、整形差分が同じ
  20 ブロックであることを比較確認した。追加試験による整形差分はない。無関係な整形は含めない。
- `python scripts/check_ui_glyphs.py`: 成功、危険な glyph 0。
- `python scripts/check_site_cards.py`: 成功、60 カード・超過 0。
- `git diff --check`: 成功 (最終差分で確認)。
- 未実行: cargo の build / check / test / nextest / clippy、コンパイルと全回帰試験、release の
  10 万行・4 ms 計測、実データの perf、PNG の作成・更新・目視・比較、製品起動、実機確認、
  検証バイナリ作成、実装の独立レビュー。コミットしていない。

以下に今回の試験名をファイル別に列挙する。

`src/app/tests/page_facet_1036.rs`:

- `page_facet_1036_menu_requests_all_books_without_other_metadata_or_sort_permission`
- `page_facet_1036_aggregate_search_worker_counts_hidden_books_from_distinct_parents`
- `page_facet_1036_install_restores_request_from_preset_including_empty_range`
- `page_facet_1036_first_menu_request_retires_old_requirements_and_reopening_is_idempotent`
- `page_facet_1036_finished_proves_then_reprojects_and_ignore_preserves_other_facets`
- `page_facet_1036_value_predicate_excludes_missing_unavailable_zero_media_and_stack`
- `page_facet_1036_counts_ignore_own_field_and_match_independent_bucket_queries`
- `page_facet_1036_counts_bucket_inclusive_boundaries_and_recompute_after_new_identity`
- `page_facet_1036_display_sort_and_filter_share_zip_pdf_folder_values_with_book_mode_off`
- `page_facet_1036_drive_rows_are_immediately_ready_zero_and_never_start_worker`
- `page_facet_1036_zipdir_uses_tree_instead_of_stale_lazy_value`
- `page_facet_1036_membership_add_delete_invalidates_and_reproves_cached_listing`
- `page_facet_1036_unproven_page_condition_passes_through_during_stop_then_resume_applies`
- `page_facet_1036_proven_pages_survive_duration_stop_and_only_unproven_duration_passes`
- `page_facet_1036_proven_duration_survives_page_stop_and_only_unproven_pages_pass`
- `page_facet_1036_fingerprint_poll_invalidates_only_pages_preserving_stop_and_other_proofs`
- `page_facet_1036_pool_revision_poll_invalidates_only_pages_preserving_stop_and_other_proofs`
- `page_facet_1036_pdf_revision_poll_invalidates_only_pages_preserving_stop_and_other_proofs`
- `page_facet_1036_actual_settings_and_pdf_revision_changes_are_detected_before_disabled_return`
- `page_facet_1036_stale_scan_rejects_only_pages_and_duration_completion_keeps_page_identity`
- `page_facet_1036_changed_identity_cancels_pending_and_drops_late_finished_for_each_component`
- `page_facet_1036_simultaneous_duration_facet_pages_and_sort_share_one_plan_and_change_requirements`
- `page_facet_1036_counts_bench`

`src/app/viewer_context_registry.rs`:

- `page_facet_1036_park_mount_password_change_invalidates_only_mounted_page_proof`
- `page_facet_1036_pending_cache_proof_follow_context_and_fork_starts_empty`

`src/app/tests/page_badge_883.rs`:

- `page_facet_1036_planning_retires_recognition_snapshot_when_identity_changes`

`src/settings.rs`:

- `page_facet_1036_preset_boundaries_and_labels`
- `page_facet_1036_ranges_sanitize_activity_and_wire_compatibility`
- `page_facet_1036_toolbar_migrates_only_untouched_defaults_once`
- `page_facet_1036_preferences_ok_carries_live_marker_list_and_filter`
- `page_facet_1036_marker_and_range_survive_settings_db_reload`

`src/settings_transfer.rs`:

- `page_facet_1036_marker_and_filter_remain_local_settings`

`src/ui_main.rs`:

- `page_facet_1036_menu_stops_and_resumes_the_metadata_owner`
- `page_facet_1036_menu_selects_presets_and_inclusive_range`

`src/ui_dialogs/smart_folder_editor.rs`:

- `page_facet_1036_smart_folder_reports_only_effective_ignored_page_counts`

`tests/ui_snapshot.rs`:

- `page_facet_1036_bar_narrow_dark`

### 15.6 実装レビュー r1 対応 (2026-12-10、実行検証待ち)

今回の差分は `e4d2721ef` からの修正。以下は変更内容と実装者の静的確認であり、
修正後の独立レビューの判定ではない。cargo とコミットは実行していない。

- **P2: pool 本体と認識情報の所有権を分けた。** `PoolState::replace` は pool と一緒にソート済みの
  `Arc<[String]>` を公開し、`recognition_snapshot()` は拡張子列と revision だけを同じ読み取りロックで返す。
  `image_page_recognition_identity(&Settings)` はその列を借用して、従来と同じ順番・同じ byte 列の
  FNV fingerprint を作る。設定・拡張子文字列のコピーやソート、pool 本体の Arc 取得を poll に持ち込まない。
  永続 cache の fingerprint の値・版は変更していない。
- `poll_details_meta_load`、`current_page_count_identity`、`listing_page_count_facts_fingerprint` と既存の
  `image_page_recognition_fingerprint*` を軽量経路にそろえた。重い options のコピーは session の開始時だけにし、
  poll から開始する場合は捕捉済みの fingerprint / revision で `image_folder_page_count_options_with_identity` を作る。
  走査開始の helper も既存 pending があれば options を作る前に戻る。
  これらの経路から `pool_snapshot()` に届く呼出はなく、worker の pool 使用経路は維持する。
- **P3: 取消条件をページ数の依存に限定した。** 全件 scan の `requirements.page_count` と、実際のページ数
  target 需要を保持する `DetailsMetaPending.page_count_targets_requested` のどちらかが真の場合だけ照合する。
  後者は target の配列を worker に移した後も必要な依存の要約であり、新しい読み込み状態や worker ではない。
  Planning・初期 priority・途中の priority 追加で真になったら session の完了まで保持する。
  バッジ、詳細列、選択情報のページ数が同じ pending に乗ることを target 生成コードで確認し、
  途中で最初のページ数を加える場合も stale な config なら旧キューへ送る前に取り消す。
- 長さ・AI 等だけの session は identity の 3 項の変更では取り消さない。worker の Item / Finished 前にも
  無条件の pool revision チェックがあったため、実際にページ数を処理した session に限って実行する形にした。
  ページ数の取得自体に対する既存の revision チェックは維持する。
- §6.1 の規則、`docs/ui-responsiveness.md` と `docs/architecture-overview.md` の所有・費用の説明を更新した。
  その他の変更ファイルは `src/app.rs`、`src/app/duration_metadata.rs`、`src/app/folder_scan.rs`、
  `src/app/metadata_ops.rs`、`src/susie_loader.rs` と、pending fixture を持つ
  `src/app/tests.rs`、`src/app/tests/duration_762.rs`、`src/app/tests/page_badge_883.rs`、
  `src/app/tests/page_facet_1036.rs`、`src/app/tests/page_sort_883.rs`、`src/app/viewer_context_registry.rs`。
  detached の述語・viewport の製品経路は変更していない。

追加試験 (全 13 件、すべて `page_facet_1036` filter に含まれる):

`src/susie_loader.rs`:

- `page_facet_1036_recognition_snapshot_is_sorted_and_does_not_retain_pool`
- `page_facet_1036_old_recognition_snapshot_drops_no_pool_after_replacement`

`src/app/folder_scan.rs`:

- `page_facet_1036_recognition_fingerprint_preserves_legacy_cache_values`

`src/app/metadata_ops.rs`:

- `page_facet_1036_worker_without_pages_completes_with_unrelated_stale_pool_identity`

`src/app/tests/page_facet_1036.rs`:

- `page_facet_1036_duration_only_loading_ignores_all_three_identity_changes_and_finishes`
- `page_facet_1036_duration_only_planning_keeps_cursor_for_all_three_identity_changes`
- `page_facet_1036_badge_page_targets_cancel_stale_planning_without_page_proof_requirement`
- `page_facet_1036_badge_page_targets_cancel_stale_loading_without_page_proof_requirement`
- `page_facet_1036_selection_page_targets_cancel_stale_planning_without_page_proof_requirement`
- `page_facet_1036_selection_page_targets_cancel_stale_loading_without_page_proof_requirement`
- `page_facet_1036_first_page_target_in_later_plan_slice_rejects_stale_configuration`
- `page_facet_1036_late_priority_page_request_never_reaches_a_stale_duration_worker`
- `page_facet_1036_late_priority_page_request_stickily_qualifies_loading_for_identity_checks`

pool 試験は global pool を変更せず、local `PoolState` の差し替えと snapshot 解放を制御し、
`Arc::strong_count` と `Weak` で旧 pool の寿命が認識 snapshot から独立していることを検査する。
従来 byte 列の独立した実装と軽量 fingerprint を同じ設定・拡張子で比較する試験も追加した。
P3 の Loading は receiver / priority キューを保持する合成 session、Planning は実 planner の
cursor と target で検査し、pool 世代に依存しない実 worker の完了は `metadata_ops` の試験で検査する。

実装者が今回実行した確認:

- `rustfmt --edition 2024 --config skip_children=true` と対象 11 Rust ファイルの `--check`: 成功。
- `python scripts/check_ui_glyphs.py`: 成功、危険な glyph 0。
- `git diff --check`: 成功。

未実行: cargo build / check / test / nextest / clippy、追加・既存の回帰試験、release 計測、製品起動・実機検証。
PNG は変更していない。設計担当向けの filter は `page_facet_1036` を第一に、既存の
`pool_replacement_publishes_revision_with_the_pool`、`page_count_revision_change_during_enumeration_never_writes_catalog`、
`stale_page_count_worker_emits_no_item_or_finished_proof`、`page_badge_883`、`page_sort_883`、`duration_762`、`facet_835`。
この追加試験では native Susie プラグインや実プロセスの終了時間を測っていない。

### 15.7 実装レビュー r2 後: 計測と持ち回りの取りやめ

設計担当が release 構成で計測した `page_facet_1036_counts_bench` は、10 万行 / 本 5 万行で
中央値 11.3762 ms、最小 10.5456 ms、最大 13.0724 ms だった。約 11.4 ms で当初の 4 ms 基準を超えたため
持ち回りを試作したが、以下の入力 producer の調査を受けて設計担当が取りやめを決めた。
持ち回りの差分は取り消され、初回の比較試験は `bcca5b441` のクリーンな作業ツリーから実装した。
この節は設計担当の判断と実装者の調査・変更を記録するもので、独立レビューの判定は記載しない。

調べた入力 producer の要旨:

| 入力 | 更新元と再投影との関係 |
| --- | --- |
| 一覧・source stamp・ZipDir の値 | install / navigation / 削除は generation を進める。追加では件数だけが増える経路もある。ZipDir の値は不変の ZipTree の集計ノードを参照し、階層移動は install へ戻る |
| 他の絞り込み条件 | 検索・名前・smart rule・★・bookmark / 履歴の条件等の変更は再投影へつながる。App 共通の条件は別 context の表示中にも変わる。相対日付は日付跨ぎだけでも判定が変わる |
| ページ数・長さ・タグ・AI・証明 | 遅延値やタグの受信 / 失効、AI patch、page-only の証明失効・再証明は、条件無効時などに再投影を伴わない場合がある。値の revision と証明の identity 等も必要になる |
| context の編集状態 | 編集 projection の採用 / 消去・差分更新、adjustment draft、画像 ZIP source chunk、local / conceal / mask の不在採用など、再投影を通らない更新がある |
| App 共通の編集 key 集合 | 通常編集、rotation owner、metadata import、sidecar / content restore、append presence、構造操作、rename / converted archive、削除などで変わる。更新されたページが mounted context に無くても、park 中の親本の編集条件へ影響し得る。DB 書込 epoch だけでは読み取り結果の採用や不在採用を拾えない |

当初の 3 要素の key だけでは不十分で、正しく保つ試作は計 15 ファイルに及び、編集状態の多数の
producer に失効の呼出を足す必要があった。今後の producer の追加で 1 つでも漏れると古い件数が出続ける。
状態の組み合わせを減らす方針に照らし、ページ数だけにこの追従状態を持たせる案は採らない。
既存の長さメニューも毎フレーム集計しており、ページ数は候補一覧 1 回・1 走査で全区分を取得する。
比較の基準を長さメニューへ変更し、全ファセットの件数を 1 か所で持ち回る改善は別項目として扱う。
取り消した cache・revision・各 producer の失効処理は今回の差分に戻していない。

試験の変更:

- 初回の比較試験 `3d648ff3b` を設計担当が release で実行した結果は、ページ数の中央値 10.3252 ms、
  長さの中央値 3.1905 ms (4 区分) だった。本 5 万行 / 画像 5 万行では、長さ側は候補一覧を構築するが、
  `duration_matches_preset` が動画 / 音声以外で `details_lazy_meta_for_idx` を呼ぶ前に false を返す。
  String を生成する `details_lazy_cache_key` と HashMap 参照をページ数側だけが行うため、比較が不公平だった。
  前回は全候補を作ることだけを確認し、メタデータ参照前の短絡を比較条件へ反映できていなかった。
- 既存の release 専用・ignored 試験 `page_facet_1036_counts_bench` の合成一覧を
  **本 5 万行 (ZipFile) / 動画 5 万行 (Video)** に修正した。
  動画には source stamp が一致する `DetailsLazyMeta.media = Read(DetailsVideoProbe)` を設定し、
  30 秒・5 分・30 分・120 分を均等に割り当てる。長さの証明も成立させ、各区分で実際のメタデータ参照へ進める。
- ページ数と長さの両候補件数が 10 万であること、両方の証明があることを確認する。
  ページ数は `[8334, 8334, 8333, 8333, 8333, 8333]`、長さは `[12500, 12500, 12500, 12500]` を
  予熱時と各計測時に assert する。両方の全区分の期待値が非 0 であることも検査する。
- 両経路を予熱した後、同じ App / 一覧でそれぞれ 25 回測る。毎回どちらを先に測るかを入れ替える。
  ページ数の全区分 1 回と、`FacetDurationPreset::all()` の全区分へ `facet_duration_count` を呼ぶ
  メニュー 1 フレーム分の中央値・最小・最大を出力する。合格条件はページ数の中央値が長さ以下。
- 4 ms の assert は外す。製品コードと `facet/page_count_counts` の最初の集計フレームだけの記録は変更しない。

本 5 万行 / 動画 5 万行での release 計測結果 (設計担当が `daad8a5ae` で run-heavy 経由で実行、試験は合格):

| 対象 | 中央値 | 最小 | 最大 |
| --- | --- | --- | --- |
| ページ数の全区分 | 11.2763 ms | 10.8473 ms | 12.6407 ms |
| 長さメニューの全区分 (4 区分) | 46.429 ms | 44.0754 ms | 51.1892 ms |

変更ファイルは `src/app/tests/page_facet_1036.rs` と本書。実装者が今回実行した静的確認:

- `rustfmt --edition 2024 src/app/tests/page_facet_1036.rs` と同ファイルの `--check`: 成功。
- `git diff --check`: 成功。

実装者の引き渡し時点の未実行事項 (計測は後で設計担当が実行し、上の表に記録した): cargo build / check / test /
nextest / clippy、変更した計測試験、その他の回帰試験、製品起動・実機検証。cargo・コミットは実行せず、PNG も変更していない。
設計担当向け filter は `page_facet_1036_counts_bench` (release / ignored / 出力あり)。
