# §1.946 AIタグ・内容区分の配色の棚卸し

対象はこのブランチの実装と、先行する情報パネルの配色修正。
実機の不具合の観測者はサブPCのClaude。写真は
`C:/home/mimageviewer-subpc/autotag946/results/3-panel.jpg`。
実装担当は写真とソースを確認し、アプリ起動・Rustのビルド／テスト・PNG生成を行っていない。

## 数え方と調査範囲

語・内容区分・その検索条件を表示する位置を**14箇所**、関連の操作・設定・説明を**9系統**に分類した。
同じリストの「最近／多い順／入力で絞った一覧」、補完の空欄／入力あり、画像／本の表紙などの状態は
同じ描画部品としてまとめた。一方、本体とdetachedの情報パネル、通知の本体／viewerは表示面別に数えた。

`AI のタグ`、`AIタグ`、`AI #`、`[AI]`、`auto_tag`、`AutoTag`、`content_category` と、
`hyperlink_color`、`ui.weak`、`RichText`、`fill`、`text_color` から描画先・呼出し元まで追跡した。
MCP・IPCの構造体、DB・辞書・ログの値は、それ自体をアプリの描画箇所に数えていない。
AIアップスケール・AI説明文・文字起こしだけの画面は、今回のAIタグの対象外。

## 語・内容区分の表示位置

| 番号 | 場所・状態 | 実装の入口 | 判定と理由 |
| --- | --- | --- | --- |
| 1 | 本体内の全画面情報パネル。ページ・本の表紙、キャラクター／作品名／一般、外した語、内容区分、英語名tooltip | `ui_fullscreen.rs::render_fullscreen_viewport_with_root_input` → `ui_metadata_panel.rs::draw_metadata_panel_inner` → `auto_tag_panel.rs::draw_auto_tag_section` | **修正済み**。暗色固定の面へ親の明色hyperlink／weak色が流れていた。AI区画だけ `os_theme::apply_dark_ui` と既存のmetadata widget配色をscope適用。チップは手のタグと同じ `metadata_tag_button`、既存の付与済み配色を共用。 |
| 2 | detached viewerの情報パネル | 本体と同じfullscreen renderer・情報パネル・AI区画 | **同じ修正を共用**。別のAI描画実装はない。viewport、context registry、構造・可視性は変更しない。 |
| 3 | 「タグを付ける/外す」のAI入力補完。空欄・入力あり | `ui_dialogs/tag_apply.rs::draw_auto_tag_choices` | 修正不要。通常Windowの背景と同じthemeのhyperlink色・weak色を使う。固定暗色の背景を別に置いていない。明暗×標準／強めの実Window上のpaint検査を追加。 |
| 4 | タグビュー「一覧▼」の「AI のタグ (多い順)」と候補 | `ui_main.rs::draw_auto_tag_view_menu_section` | 修正不要。通常popup内のstrong見出し・普通のButton。popupの背景と子UIが同じstyleを使う。実popupで明暗×標準／強めを検査するテストを追加。 |
| 5 | タグビュー検索欄に入るAIの英語の語・検索条件 | `ui_main.rs` の `tag_view_bar`、`ime_focus::show_singleline` | 修正不要。通常Panel／TextEditの背景と文字が同じtheme。AI語専用の色の上書きはない。 |
| 6 | facet「タグ」のAI候補、件数、AI印、英語名tooltip | `ui_main.rs::draw_facet_tag_menu` → `draw_facet_checkbox_choice` | 修正不要。手のタグと同じcheckbox helper。文字はそのResponseのinteraction色、popupも同じthemeのwindow背景。選択済み／未選択を実popupで検査するテストを追加。 |
| 7 | 選択中facetの `AI #名前` 表示 | `ui_main.rs::facet_chip` | 修正不要。小さいstrong Labelで、独自の背景色は塗っていない。親のfacet Panelと同じtheme。実Panel上のpaint検査を追加。 |
| 8 | ★の隣の内容区分5ボタン | `ui_main.rs::draw_content_category_filter_button` | 修正不要。通常themeの `Button::selectable`。toolbar styleは字体と間隔だけを変える。既存の明暗・通常幅／狭幅のsnapshot定義がある。 |
| 9 | 内容区分ボタンの右クリックmenu・tooltip | 同helperの `context_menu`、`hover_tip` | 修正不要。文字とFrameが同じpopup theme。ローカルの暗色背景や独自文字色を足していない。facetの★menuに区分の別描画はない。 |
| 10 | 本体一覧のコピー結果・不適合名などの通知に含まれる語 | `tag_ops.rs` → `ui_fullscreen.rs::draw_feedback_toast`（MainWindow面） | 修正不要。既存の白文字と黒地の通知。親themeのhyperlink／weak色を使わない。通知のフェードは既存仕様。 |
| 11 | viewerの同じ通知 | 同helperのViewer面、native通知配送 | 修正不要。本体と同じ通知配色、native側も独立した暗色通知。AI語専用の色指定はない。 |
| 12 | Remote「最近」「よく使う」「入力で絞った全タグ」のAI候補 | `crates/remote-web/web/app.js::remoteTagChoiceLabel`、タグ選択の共通renderer | 修正不要。AIは `[AI]` を付け、手のタグと同じ `.tag-choice`。CSSが地と文字の両方を決める。Remoteは固定ダークで、本体の明暗やOSの明暗を継承しない。 |
| 13 | Remoteのタグ検索結果の見出し（空・失敗の状態も含む） | `app.js::showTagItems`、`tagItemsResultTitle` と共通見出し | 修正不要。Remote共通の暗色surface・文字色。AI専用の背景／色はない。 |
| 14 | Remoteのブラウザータブの検索語 | `app.js` の `document.title` | 修正不要。アプリは文字列だけを設定し、タブの色はブラウザーが所有する。 |

### 表示のない場所

- 一覧単独のAI情報パネルはない。製品の `draw_metadata_panel` 呼出しはfullscreen側だけ。
  一覧で見えるAI値は上表の検索・facet・区分の操作面。
- 音楽の情報パネル、全画面の手タグ入力picker、一覧セルのタグbadgeにはAIタグの別描画はない。
- Remoteに内容区分の表示UIはない。RemoteTagChoiceは名前・件数・source・検索語を運ぶ。
- MCPのJSON・文章の色は利用するクライアントが所有する。mIVのpaletteを適用する描画先ではない。

## 関連の操作・設定・説明（9系統）

いずれもAI語の独自チップや暗色固定の区画を作らず、次の既存描画の背景と文字色が対応している。
今回の追加の色修正は不要。

| 系統 | 実装 | 明暗の判断 |
| --- | --- | --- |
| AIタグ付けの環境設定・辞書・表示言語・閾値／上限、環境設定転送の同項目 | `ui_dialogs/preferences/pages.rs::page_ai_tagging`、`settings_transfer/stage1.rs` の設定項目 | 通常preferences／転送UIのLabel・Radio・DragValue・Button。AI専用の暗色背景はない。既存の明暗snapshot定義あり。 |
| モデル管理・取得／削除の確認、非Windowsの利用不可表示 | `ui_dialogs/tagger_addon.rs::draw_preferences`、`draw_dialog`、`tagger_addon_unavailable.rs` | 通常Window／preferencesのtheme。注意・失敗もその `visuals()` の色。非Windowsは通常Labelだけ。 |
| 作成の件数・進捗・現在ファイル名 | `ui_dialogs/auto_tag_job.rs::draw_progress` | 通常WindowのLabel・Button。別の固定背景を置かない。 |
| 消去の対象件数・確認・進捗 | `ui_dialogs/auto_tag_delete.rs::draw_auto_tag_removal_dialog` | 通常WindowのLabel・Button。 |
| SmartFolderの保存しない条件「内容の区分」「AI のタグ」 | `ui_dialogs/smart_folder_editor.rs` | 通常WindowのLabel。注意見出しだけ同じthemeの `warn_fg_color`。 |
| メタ情報書出し／取込みのAIタグ件数・結果 | `ui_dialogs/metadata_transfer.rs` | 通常WindowのLabel、注意は同じthemeのwarning色。 |
| モデルのクレジット／About | `ui_dialogs/about.rs::draw_auto_tag_credits` | 通常themeのLabel・strong、既存の明暗snapshot定義あり。 |
| AIに見せる許可・確認の説明 | `ui_dialogs/agent_integration.rs` と環境設定の許可欄 | 同じWindow／preferences themeのcheckbox・説明。画像の情報パネルのstyleは引き継がない。 |
| ツール／右クリック／操作割当／リング等の作成・消去コマンド | `context_menu_model.rs`、`ui_tools_menu.rs`、keymapの共通command描画 | AIタグ用の文字列だけを共通rendererへ渡す。通常popupは同じstyleでFrameと内容を描き、固定暗色のviewer側は既存の暗色helperを使う。AI語専用のpaletteはない。 |

## 背景と前景の根拠

- 通常popupはvendored eguiの `Popup::show` がmenu styleを子UIへ適用してから
  `Frame::popup(ui.style())` を作る。文字だけが親の明色styleに取り残される構成ではない。
- `os_theme::app_visuals` が明暗×標準／強めの通常文字・weak・hyperlink・interaction色を所有する。
  `RichText::strong()` は通常文字色と異なる `strong_text_color()` を使うため、
  paintテストもこの区別を守る。情報パネルのstrong見出しは暗色地とのコントラストを検査する。
- Remoteは `index.html` のdark color-schemeと `styles.css :root` で暗色を固定する。
  `.tag-choice` の文字／地の比は **13.74:1**、件数／地は **7.03:1**。
  これはCSSの値からsRGB相対輝度で計算した値で、実ブラウザーのpaint実測ではない。

## 検証と引き継ぎ

- 実行済み: Remoteの既存Nodeテスト2件（AI印と英語検索語、タグ検索結果の見出し）。
  通常の子process分離は環境のEPERMで開始できず、`--experimental-test-isolation=none` で2件成功。
- Rustの明暗paintテスト・snapshot比較は未実行。追加した通常popup／Windowの検査もheadlessで、
  製品の全画面やdetachedを起動した確認ではない。detachedの構造・可視性は変更していない。
- paint検査ではcontextのpalette設定に加えてHarness自体にも明暗のthemeを指定する。
  kittestがcontext setup後に既定Darkを適用することによる、明色ケースの取りこぼしを防ぐ。
- 追加の製品色修正は見つからなかった。先行の情報パネル修正とテストを維持し、
  タグビューpopup・facet popup／chip・補完Windowの明暗paint検査を補強した。

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(/auto_tag_panel|auto_tag_metadata_panel|auto_tag_view_menu|auto_tag_facet|auto_tag_completion|tag_button/)'
cargo nextest run -p mimageviewer --test integration -E 'test(/ui_snapshot::auto_tag_(metadata_panel|panel)_colours|ui_snapshot::content_category_filter_toolbar/)'
```

新規snapshotは先行修正の `auto_tag_metadata_panel_light` / `auto_tag_metadata_panel_dark`。
既存 `auto_tag_panel_{light,dark,light_strong,dark_strong}` は更新対象。
今回の棚卸しだけに伴う追加PNGはない。PNG生成・目視・更新指定なしの通常比較は設計担当が行う。
