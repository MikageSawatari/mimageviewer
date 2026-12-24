# sample.log: menu fixture operation order

`HEAD 8b086bd47` からの今回変更は検査用caseの宣言順のみ。
製品コード、表示条件、サイズ許容値、Skip範囲、操作対象の数を変更しない。
Cargo・テスト・fmt・commitは未実行。修正後の全9件は未検証。

## 既存ログで確認した結果

`target/ds/sample.log` はBOMなしUTF-8として読み取った。
両画面の結果は同じ分類だった。

| case | 見えているが操作されていない | never seen | 押下記録 |
|---|---|---|---|
| preferences_menu_tags | CheckBox:表示#0、#1 が `never activated on either screen` | なし | 各画面9 presses、135 press frames |
| preferences_menu_settings | CheckBox:表示#0、#1 が `never activated on either screen` | CheckBox:表示#2〜#11 | 各画面9 presses、135 press frames |

ここでseenはハーネスの可視widget計測に現れたという意味。
never seenの10行は、後述する親の折り畳みで、スクロール到達前に描画対象から消えた。
never activatedの行は、最初の描画にはいたが、子の操作に進む前に親が閉じた。
これらを「無効な製品コントロール」や「実在しない宣言」とは分類しない。

menu固有の`omitted`行はログにない。timingの`presses=9`は
Settings以外の上位チェック8個と担当Disclosure1個で説明でき、
子の「表示」チェックを押した記録がない。これはhover/scroll検査そのものを
省略した証拠ではない。Tagsは各画面4 positions・45 scroll frames、
Settingsも同じ値を記録している。

## 製品処理と検査側の原因

- `src/ui_dialogs/preferences/pages.rs:5976` は上位チェックの変更を
  `MenuLayoutEdit::SetTopVisible` にする。
- 5988〜5998は `menu_expanded` を明示的な開閉状態として読む。
  test fixtureの初期状態は担当groupだけ展開済み
  (`src/ui_dialogs/preferences.rs:2688`, `2744`)。
- 6003〜6023は各行の`command_visible`と「表示」チェックを描き、
  変更を`SetCommandVisible`にする。
- 6066は担当Disclosureのクリックで`menu_expanded`を反転する。
  展開済みfixtureで先にクリックすると、そのgroupの子行全体が消える。
- 6659の`SetTopVisible`はgroupのhide可能commandをまとめて変更する。
  6681の`SetCommandVisible`は単独commandを変更する。
  いずれもdraftのhidden setを更新する処理で、製品コマンドは実行しない。
- `src/keymap.rs:3723` はSettingsPreferencesだけ非表示不可とする。
  3916と`pages.rs:6810`のhidden書出しもこれを保持する。
  Settings上位チェックの不変状態と、非表示不可の単独行の既存Skipは維持する。

以前の宣言順は上位チェック・担当Disclosure・子行だった。
既定の候補順は可視の上位コントロールを先に操作し、担当Disclosureを閉じる。
全9groupが同じ`menu_choices`と展開済みfixtureを使うため、同じ依存を持つ。

## 変更した順序

既存の`dependency_order`を使い、明示した9caseだけに
`ordered_choices=true`を設定する。

1. 担当groupの「表示」チェック全occurrences。画面外の行も既存ScrollIntoViewで到達する。
2. 上位groupのチェック。
3. 担当Disclosure。子の検査がすべて終わってから閉じる。

新しく有効になったwidgetを優先する共通規則はそのまま。
製品の`menu_expanded`はすべてのtopに初期値を持つため、上位チェックを
変えても他groupが暗黙に開いて同名occurrenceへ混ざることはない。

対象は `preferences_menu_layout` (File)、`menu_favorites`、`menu_smart`、
`menu_books`、`menu_collections`、`menu_tags`、`menu_tools`、`menu_settings`、`menu_help`
（後8件も名前の先頭に`preferences_`）。共通factory、EXIF、context、製品fixtureは変更しない。
