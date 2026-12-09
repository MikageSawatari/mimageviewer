# ファセットバーの「ページ数」の絞り込み (§1.1036)

- 状態: **設計 (第 1 版、2026-12-10)**。v6.0.0 に間に合えば入れる (利用者 2026-12-10「v6 に間に合えば」)。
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
  (`listing_page_count_for_item`) は使わない。全件取得は fingerprint の合わない値を取り直すので、証明が
  立った後は両者が一致する。表示と絞り込みで別の値を見る組み合わせを作らない。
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
- **ドライブ一覧** (`items_are_drive_list`): バッジと同じく対象外。全体取得の対象からドライブ一覧の行を除き
  (0 件の計画で証明が立つ)、判定では全部落ちる。ドライブのルートを数える I/O をしない。
  ページ数順の取得経路が既にドライブ一覧をどう扱っているかを実装時に確認し、同じ述語を使う
  (新しい分岐を足す前に既存の述語で済むかを見る)。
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
- 停止 / 再開は既存の details-meta の停止をそのまま使う。停止中はページ数の条件を適用しない (未証明のため)。
- 長さとページ数の絞り込みを同時に使うと、1 つの session が両方の要件を持つ (既存の union)。

## 7. 費用 (見立て、未計測)

- 初めてページ数の絞り込みを使った一覧では、全部の本を数える (worker、進捗と停止あり)。費用はページ数順を
  初めて選んだとき (§1.883 §6.8) と同じで、詳細表示のページ数列の見出しで並べ替えたときにも払っている。
  ZIP は中央ディレクトリ (入れ子の合本は内側を展開)、RAR は header の走査、画像フォルダは read_dir 1 回、
  PDF は多くが `pdf_meta` の記録 (無ければ PDFium ワーカー)。記録済みなら catalog の 1 行の SELECT。
- 集約一覧 (Ctrl+G 等) では親フォルダごとの catalog を開く (既存の `ContainerCatalogCache`)。
- パスワードの要る PDF は資格情報の入力を求めず、保存済みのパスワードで開けなければ `Unavailable` (落ちる)。
- 未変換の EPUB は変換を始めないので値が付かず、ページ数の条件が有効な間は落ちる。マニュアルに書く。
- UI スレッドの費用: 判定と件数はメモリの値を読むだけ (I/O なし)。件数はメニューを開いている間の毎フレーム、
  区分 4 つ × 候補行 (長さの件数と同じ形)。`docs/ui-responsiveness.md` §4 の追加項目は無い見込み
  (新しい I/O 経路を足さない)。計測は既存の `details_meta/listing_meta_scan_complete` (page_count) と
  details-meta の区間で行う。**大きな PDF・RAR のフォルダでの実測は、利用者の perf ログで確かめる** (エージェントは
  製品を起動しない)。

## 8. 設定・永続データ

- `FacetFilter.page_count_preset: Option<FacetPageCountPreset>` (`#[serde(default)]`)。`settings.facet_filter`
  と同じく保存する。`is_active()`・`clear()`・`sanitize` (`sanitized()`) に足す。
  - 新しい field なので、v5.17.0 以前は未知の field として無視する (`FacetFilter` に `deny_unknown_fields` は無い)。
    `Range` を含む値も field ごと無視されるので、サイズの `size_extended_stash` のような退避は要らない。
  - 新しい版が旧設定を読むと `None`。移行コードは要らない (field の追加だけ)。
- `ToolbarFacetFilterItem::PageCount` (ラベル「ページ数」、`all()` の並びは `Duration` の直後)。
  旧版は `#[serde(other)] Unknown` として読み、表示しない (旧版が保存すると項目は消える。長さを足したときと同じ)。
- ツールバーの既定への補完 (→ §11 問 2): 長さと同じ marker 方式。`toolbar_facet_page_count_options_migrated`
  (`#[serde(default)]`、新規の既定は true)。保存済みの一覧が「ページ数を足す前の既定」(今の既定 = 長さ入り) と
  完全に一致するときだけ、一回限りで既定へ置き換える。変更済みの一覧はそのまま (利用者は右クリックで足せる)。
  - marker は環境設定ダイアログの OK で live 値を引き継ぐ箇所 (`toolbar_facet_duration_options_migrated` の隣、
    `src/settings.rs` 12116 行付近) と、設定の引き継ぎ (`src/settings_transfer.rs` の分類表、856 行付近) に足す。
  - `NameFilter` の stash と同じ比較の作法 (stash を消費せず sanitize 後と同じ候補で比べる) を守る。
- 対象のデータは未リリース (新しい field と新しい値) で、既存の field の意味は変えない。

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
- MCP: `get_settings` 等が `facet_filter` を返しているかを実装時に確認する。返していれば新しい field が出るだけで、
  説明文に「長さ」の記載があれば同じ箇所にページ数を足す。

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
  増やさない・長さと同時に使うと 1 つの session が両方を持つ・ドライブ一覧で本を数えない (0 件で証明が立つ)。
- 判定: 証明前は条件を適用しない (全部通す)・証明後に区分で絞る・完了時に `rebuild_visible_indices` が走る・
  画像 / 動画 / Unavailable / 0 / スタックセルは落ちる・ZipDir は木の値で判定・件数は自分の field を無視した
  候補から数える・停止中は適用しない・削除 / 追加で証明が失効して取り直す (既存の proof 試験に page_count の
  facet の場合を足す)。
- 集約一覧 (Ctrl+G 相当・コレクションのどれか 1 つ) で facet の要件が立ち、ページ数順の `lazy_metric_allowed`
  に依らないこと。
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
