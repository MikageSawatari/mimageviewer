# §1.946 AT1d 実装の引き継ぎ

正本は [計画書](auto-tagging-946-plan.md) §4.10・§4.11・§4.11.1・§4.11.2。
範囲は [AT1d 指示書](brief-autotag-946-at1d.md) の1〜4。
Rustのビルド・テスト・check、アプリ起動、PNG生成は実装担当では行っていない。
変更は未コミットで残す。

## 1〜4 の実装箇所

1. `auto_tag_listing.rs` に単一の遅延起動worker、一括読み取り、一覧の表を追加。
   `read_items_bulk` に現在の不変contextを渡し、照会したキーをすべて保存する。
   外側のNoneは取得待ち、Some(None)は記録なしと確定した項目。
   同じ一覧の読み直しでは記録なしも含めて前の表を維持し、新しいキーだけを待ち扱いにする。
   最後の要求のreceiverだけを保持し、一覧世代・要求番号・項目数・表示設定版を照合して採用する。
   `app/auto_tag_listing.rs` のMain専用ownerをAppに置き、viewer bundleへ入れない。
   Main以外では要求・採用・参照・失効を行わない。detached領域の構造・可視性は変更していない。
   `AutoTagEvent::Changed`、自動FIFO完了、STORES通知と `AUTO_TAG_WRITES` を接続。
   保存通知は32件または200msでまとめ、取り込み完了も同じ専用世代から読み直す。
   世代が同じでも項目数の増加を検出し、SmartFolderの★条件による追加も再照会する。
2. `Settings.content_category_filter: [bool; 5]` を全trueで追加し、環境設定の転送では移行先を維持。
   `content_category_filter.rs` の純粋なbool操作・区分判定を、★とは別に実装した。
   最大の確からしさで区分を決め、同点は成人向けの側。未判定は先頭のバケット。
   `ui_main.rs` で★の直後に5ボタンを追加し、修飾クリック・右クリックメニューへ接続。
   記録なしのフォルダは通し、記録ありは表紙の区分、動画・音声は未判定、構造行は通す。
3. `FacetFilter.auto_tags` に英語の語を保存し、facet候補・選択・解除・チップにAI行を追加。
   表示名は現在の辞書と言語設定、英語の語はツールチップに出す。
   `passes_facet_filter` のTags分岐から共通の `passes_listing_tag_filter` を呼び、
   手のタグとAIタグを1つのAny/Allとして判定する。未着と本内ではAI選択だけを無視する。
   フォルダの素通しと「タグなし」の手動層だけの判定を維持した。
   タグメニューは既存の仮想スクロール部品で可視行だけを描く。
4. `passes_content_category_filter` を一覧本体・facet候補・色スキャン候補の3経路で共有。
   AIタグは3経路とも既存facet判定を通り、候補数では自分のタグ条件を除く。
   表の採用と区分操作は既存のmembership再構築を使い、選択・読書順・スクロールを直接変更しない。
   色scopeの失効を既存の再照合要求へ接続した。
   SmartFolderの「現在の条件を追加」は区分・AIタグを保存せず、「保存されない条件」に表示する。

## 互換と実装上の判断

- 既存の★操作・★の抑制状態・★の既存テストは変更していない。
  新しい区分に本を開いたときの一時解除は設けていない。
- 設定項目の追加は未リリースの通常serdeフィールド。欠落時は全区分表示・AIタグ未選択。
  環境設定をOKした際の最新runtime状態の引き継ぎにも追加した。
- 一覧の分類には既存のtyped `ProjectionRecipe` と `ViewerNavigationScope` を使う。
  Archive/Documentの本内は要求も判定も行わず、実際の画像フォルダは通常項目として扱う。
- Main以外を一時mountしてもMainの表は保持し、未採用の結果もその場では処理しない。
  Mainへ戻った際に現在の世代・件数と専用書き込み世代を検査する。
- 表示設定版の変更では既存の `reload_top_level_grid` を通す。
  ★固定（Snapshot）はこの既存入口が凍結raw一覧を維持するため、再列挙する新しい処理は足していない。
  その固定項目について、新しいcontextで自動の表を読み直す。
- 明示された設計からの変更・detached構造を変更しないと実装できない箇所はない。
  DB/worker失敗はログと通知にとどめ、同じ要求の自動再試行やUI上の完了待ちは設けていない。

## r26 指摘の修正

- 一覧キーは詳細メタ情報の準備と同様に1更新あたり最大2,048項目ずつ作る。
  完成後は一覧世代・項目数が変わるまで不変の `Arc<Vec<String>>` を共有し、
  スクロール・再描画・DBの再照会では組み立て直さない。
  準備中の同世代の追加は続きから扱い、一覧差し替えでは旧準備を破棄する。
- 同梱辞書の日本語名全件に手のタグ名の制約を検査するテストを追加。
  利用者の上書き辞書の読み込み条件は変えず、AIコピー・入力補完で
  不適合名を追加しようとしたときに警告する。コピーの有効名は通常のFIFO・Undoで保存し、
  付けられなかった名前は同じ完了通知へ併記する。
- facetのAI候補は、表示言語に関係なく英語の語と辞書の日本語名の両方で部分一致する。
- パネルの内容区分も一覧と同じ `category_bucket` を使い、同点は成人向けの側に揃える。

今回の修正のRustテストは実装担当では実行していない。追加分の検証用filter:

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(/auto_tag_listing|auto_tag_dictionary|auto_tag_copy|auto_tag_completion|auto_tag_facet_choices|auto_tag_panel/)'
```

## 設計担当へ依頼する検証

### 全件テスト後の修正

- 既存ログ `test-two.log` のAppサイズは110,072バイト。AT1の一覧・表示キャッシュ・補完・辞書は
  既にBox化されていたが、26回目の修正で不適合名のVecを足した `tag_write_completion` は直置きだった。
  完了集計全体をBox化し、既存の110,000バイト未満という上限は維持した。
  完了時はBoxを作り直さず、中身だけをtakeする。既存のサイズテストにAT1各ownerと完了集計の
  サイズ出力・ポインタ幅の検査を追加した。修正後の実測は設計担当の実行待ち。
- タッチテストの失敗はAT1dの受動的な表採用で発生。`f48bba3ae` で追加した採用処理が、
  明示的なフィルタ変更と同じ経路から `adopt_rating_membership(Reconcile)` を無条件に呼び、
  未選択を先頭選択・revealへ変えていた。ログでも新接触Startの前後でoffset252から0へ戻っている。
  表の公開をUI操作から分離し、同じgrid/reader順の公開ではnavigationを調整しない。
  順が変わった場合も既存の選択・読書位置だけを既存ownerで調整し、両方無ければ未選択を保つ。
  色scopeの後続再照合にも同じ `MetadataPublication` の意図を渡し、facet候補数の更新は維持する。
  この意図だけが同順の再公開でnavigationを調整しない経路を使い、既存のGeneral/Retain/★操作は変えない。
  touchの処理・既存のscroll_661テストの期待・detached領域は変更していない。
- 27回目の追補では採用ownerにも `RatingAdoptionIntent::MetadataPublication` を渡す。
  元々グリッド選択が無い場合はグリッド宛の決定を作らず、読書ページだけを調整する。
  別項目が消えて読書ページが残る場合も選択・スクロール要求を作らない。
  表の採用と、色の再照合で実際に別項目が外れる経路の両方に回帰ケースを追加した。
  能動的な採用の既存の意図・★のテストは変更していない。

今回の修正のRustテストは未実行。検証用filter:

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(/history_transition_storage_keeps_app_stack_footprint_bounded|tag_ops::|auto_tag_listing|rating_membership|scroll_661::|color_filter/)'
```

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(/auto_tag_listing|content_category|automatic_listing|category_filter_settings|facet_auto_tags|settings_transfer::|smart_folder_editor::|rating_filter|rating_membership|rating_smart|facet_835|facet_filter|color_filter/)'
cargo nextest run -p mimageviewer --test integration -E 'test(/ui_snapshot::content_category_filter_toolbar/)'
```

実装担当は `cargo fmt -p mimageviewer` と `python scripts/check_ui_glyphs.py` のみ実施。
Rustの実行結果・PNG生成・目視・通常比較は未確認。

追加した主なテスト:

- workerの一括読み取りがUIと別thread、未着/記録なし、前表保持と増加、世代/要求番号/件数/版の不一致、失敗1回通知、ROOT再描画。
- 種類ごとの区分、Any/Allの層またぎ、タグなし、未着AI選択、facet自身条件の除外、色候補との一致。
- 表採用時に残る選択・読書位置・チェック・Shift起点・行単位スクロールの保持。
- 世代を進めない追加と実際のSmartFolder★条件による追加、通知のまとめ、STORES/専用世代による読み直し。
- Main以外のmount/DetachedPhysical/CollectionRootでの要求・参照・失効の禁止、設定版で既存一覧loaderへ戻ること。
- 設定の既定値/JSON/SQLite/runtimeコピー、転送からの除外、全bool状態の操作表、UI修飾クリック、SmartFolder非保存条件。

## スナップショット

追加定義（PNGは未生成・未目視・未比較）:

- `content_category_filter_toolbar_light`
- `content_category_filter_toolbar_dark`
- `content_category_filter_toolbar_narrow_light`
- `content_category_filter_toolbar_narrow_dark`

通常幅760ptと狭幅320pt、いずれも高さ160pt。正式rendererと★の既存部品を並べ、
5区分のボタンがclip内に入り、互いに重ならない配置検査を含む。
既存のスナップショット定義・PNGは編集していない。新ボタンは実際のツールバーにも追加される。

## 設計担当が直す公開文書

公開マニュアルは今回編集していない。AT1e側で説明と画像を更新する。

- `htdocs/mimageviewer/manual/tags.html` / `tut-tags.html`:
  facetのAI印、英語/日本語名、手・AIをまたぐAny/All、タグなしは手動層だけ、セルのバッジは手動層だけ。
- `manual/search.html` / `tut-search.html`:
  内容の区分5ボタンと修飾クリック・右クリック、AI推定であること、未着時の扱い。
- `manual/grid.html` / `manual/settings.html` のSmartFolderの説明:
  「現在の条件を追加」で内容の区分・AIタグを保存しないことと、画面の非保存条件の表示。
- `manual/settings.html`:
  内容の区分の既定は全部表示、表示のしきい値・上限・辞書・言語変更で一覧を作り直すこと。
- `manual/books.html` / `tut-books.html` と一覧の絞り込みの説明:
  本自体は表紙の区分、本内ページには適用しない。記録なしの通常フォルダは区分で隠さない。
  新しいツールバー画像は明暗と狭幅で確認する。

## 変更ファイル全一覧

- `docs/autotag-946-at1d-handoff.md`
- `src/auto_tag_listing.rs`
- `src/content_category_filter.rs`
- `src/app.rs`
- `src/app/auto_tag_listing.rs`
- `src/app/auto_tag_listing/tests.rs`
- `src/app/auto_tag_display.rs`
- `src/app/color_filter.rs`
- `src/app/smart_folder.rs`
- `src/app/update_phases.rs`
- `src/lib.rs`
- `src/settings.rs`
- `src/settings_transfer.rs`
- `src/ui_main.rs`
- `src/ui_dialogs/smart_folder_editor.rs`
- `tests/ui_snapshot.rs`
