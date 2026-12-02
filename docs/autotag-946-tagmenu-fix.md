# §1.946 タグ一覧メニューの小窓対応

対象は v5.11.0 公開前の利用者決定による修正。配布ビルド `c6698e8a3` で、
Ctrl+T の「一覧▼」の末尾の AI タグが画面外へ出ることが報告された。

## 原因と変更

「一覧▼」は4区画を高さ制限なしで積んでいた。製品の共通 renderer
`show_tag_view_choice_menu` で4区画全体を単一の縦 ScrollArea に入れた。
ピン留めの無制限、最近・多い順・AI多い順の各20件、語の選択後の検索経路は維持する。

本文高の上限は `content_rect().height()` から、既存の列メニューと共通の
`DETAILS_COLUMN_MENU_SCREEN_MARGIN`（上下の配置余白）、実際の Frame の
`total_margin()`（inner/outer margin と stroke）、本文より前の描画済みの高さを引く。
前段の高さは cursor の差分なので item_spacing・separator・明示的な余白も含む。
本文の親領域を明示確保し、短い内容は自然高に縮める。popup の応答へ既存の
`suppress_menu_button_wheel_passthrough` を適用し、開いている frame の wheel を消費する。

## 区画内の複数列

詳細表示の列メニューは固定幅の2つの縦ペインであり、可変列の格子そのものは持たない。
そのため専用ペインのrendererは変更せず、幅の定数・画面余白・親領域を明示する作りを使い、
「一覧▼」だけで固定寸法のセルを配置する。新しい共通の格子部品や状態は追加しない。

各区画で表示ラベル（名前・件数・AIの印）の最長の実測幅とbutton paddingを求め、
区画の利用可能幅と列間隔から2〜4列を決める。並びは行ごとに左から右。
見出しは1行のまま、長いラベルはセル内で省略し、ホバーで全文を示す。
AIのホバーには検索用の英語の語も示し、クリックは従来どおり英語の語で検索する。
縦スクロールバーは既存のsolid styleを使い、最後の列との重なりを避ける。
スクロールの要否が確定する前からバーの幅を予約し、出現時にも列の幅を変えない。

最初に使用した `egui::Grid` は、幅の上下限を等しくしても前フレームの行高・列幅を参照し、
実測値が変わる間は再描画を要求する。このため行の位置の検査とpopupのsettle上限で失敗した。
セル高もラベルの実測・padding・strokeからその場で決め、行間込みの区画全体を一度確保し、
各セルの矩形を行・列番号から決めて子UIに描く方式に変更する。測定履歴や再描画への依存は持たない。

公開直前の範囲はこのメニューだけとする。前段のタグ付与ダイアログ・facetメニューへの変更と
その追加テストは撤去し、`c6698e8a3` の内容へ戻す。detachedの構造・可視性は変更しない。

## 検証の引き継ぎ

製品アプリ・cargo・gitへの書き込みは行わない。復元元を読む `git show` のみ使用した。
Rustのビルド・テスト、PNG生成・目視・通常比較は設計担当へ引き継ぐ。

- lib: `auto_tag_menu_tests`（列数の決定、最初の描画passと安定後の両方で行ごとに左から右の並び、長い名前のセル内省略と全文・英語のホバー、1093×614、明暗、下端からのpopup配置、拡大した間隔・枠、末尾AIタグのクリック、wheel非伝播、短い内容の非スクロール、枠込み算式）。高さと末尾到達は `tests/support/scroll_layout.rs` で検査する。
- integration: `ui_snapshot::auto_tag_view_menu_small_window`。1093×614の `auto_tag_view_menu_small_light/dark` と `auto_tag_view_menu_small_scrolled_light/dark` の4枚を追加する。
- 既存の `auto_tag_view_menu_light/dark` も更新対象。AI区画単体のfixtureが製品と同じ格子rendererを使うため、ボタンの幅・配置が変わる。新規4枚はpopup全体の複数列・上限・スクロールを記録する。
- snapshotのpopup開始時は既存の `max_steps=4` を維持し、最初の可視行の位置と次フレームでの不変も検査する。wheel後の既存の入力平滑化用ステップは変更しない。今回のRustテスト・PNG比較は実装担当では未実行。

実行依頼:

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(/auto_tag_menu_tests|details_column_context_menu_layout|typing_ctrl_t/)'
cargo nextest run -p mimageviewer --test integration -E 'test(/^ui_snapshot::auto_tag_view_menu_small_window$/)'
```
