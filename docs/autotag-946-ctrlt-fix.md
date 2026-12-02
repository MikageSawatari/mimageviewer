# §1.946 初回辞書到着とCtrl+Tの修正

対象は統括了承済みのv5.11.0公開前修正。このブランチで作業し、取り込みは統括が行う。
実装担当はcargo・git操作・アプリ起動を行っていない。Rustテストは設計担当が実行する。

## 原因と修正

`poll_auto_tag_display_state` は文脈の `None → Some` でも版変更用の通知を呼び、
`close_tag_view` が入力・フォーカスを含むタグビュー状態を消していた。
1.6MBの同梱辞書の読み込みがCtrl+Tの後に終わると、実機でも到達し得る順序だった。

- 通知に「初回利用可能」と「版変更」の意図を渡す。初回だけはタグビューを閉じない。
- 既存の実行番号 `tag_view.run` がある検索だけ、`refresh_executed_tag_view` → `execute_tag_view` で再実行する。
  空欄で実行した一覧メニュー用の検索も含む。旧pendingをcancel・退役させ、結果済みでも同じ入口を使う。
  実行済みの問い合わせと種類を使い、未送信の下書き・種類・フォーカスは保つ。
- しきい値・表示名・辞書再読み込みなどの版変更では従来どおり閉じる。
  タイマー・再試行・新しいAppフラグやpending ownerは追加しない。

## 受け手の全数

直接の分岐は**4本**（共有文脈公開、パネルcache失効、候補cache失効、タグビュー）で、
そこから利用する表示・読み取り面は次の**12個**。

| 利用面 | 主な実装 | 初回到着時の扱い |
| --- | --- | --- |
| Ctrl+Tバー・検索・一覧メニュー | `app/auto_tag_display.rs`、`App::refresh_executed_tag_view` | 修正対象。バーを維持し、実行済み検索だけ再実行。旧結果は採らない。 |
| 情報パネル（画像・本） | `ui_metadata_panel.rs::collect_auto_tag_panel_values` | 値のcacheを失効し再取得。パネルの開閉・入力を変更しない。 |
| タグ付与ダイアログ・入力補完 | `ui_dialogs/tag_apply.rs` | 候補・選択内容cacheを再取得。開閉と `tag_apply_input` は保つ。 |
| native動画のタグ候補・ピン留め候補 | `app/native_video.rs`、`native_presenter::set_metadata` | Arc cacheを再取得。同じitemのmetadata更新ではpicker入力・開閉を変えない。 |
| facetタグ候補 | `ui_main.rs::draw_facet_tag_menu` | 候補・件数cacheを失効。検索語・filter選択・menu開閉は保つ。 |
| 有効なAIタグfilterのchip | `ui_main.rs` のfacet表示 | 新しい辞書で名前を描くだけ。選択条件は書き換えない。 |
| Main一覧の自動表・内容／AIタグfilter・facet件数 | `app/auto_tag_listing.rs` | 新文脈で初回取得。通常の初回は旧要求が無く、版変更による一覧reloadには入らない。 |
| MCP `list_tags` | `remote_ipc/collections.rs::agent_tags` | 次の要求から新しい不変文脈。UIへのpushはない。 |
| MCPタグ項目検索 | 同 `agent_tag_items` | 同上。 |
| MCP `get_item_info` | `agent_ipc/mod.rs` | 同上。 |
| Remoteタグ一覧 | `remote_ipc/collections.rs::tag_browse` | 同上。 |
| Remoteタグ項目検索 | 同 `tag_items` | 同上。 |

`invalidate_tag_apply_suggestions` が失効するのは9フィールド:
`tag_apply_suggestion_key`、`tag_apply_suggestions`、`auto_tag_suggestions`、`tag_choice_catalog_cache`、
Windowsの `native_overlay_tag_choices_cache` / `native_overlay_shortcut_tags_cache`、
`tag_apply_selection_cache`、`facet_tag_suggestion_cache`、`facet_tag_counts_cache`。
入力文字列・実選択・UI開閉そのものは変更しない。共有文脈の読み手はMCP3＋Remote2の計5箇所。
取得済み要求はその不変snapshotで完了し、次の要求が新文脈を使う。権限境界は変えない。

Main一覧は文脈が無い間は要求を作らず、Readyからの再読み込みは旧文脈を保持するため、
通常の初回利用可能化と旧版の一覧要求が共存しない。
初回取得で既存filterの表示集合が実際に変われば、既存の受動公開として選択・読書位置を照合する。
空になった場合のreader終了もこの既存仕様によるもので、通知だけで無条件に閉じる処理ではない。
未選択は未選択を保ち、表示順が変わらなければスクロール要求も変更しない。この挙動は変更しない。

## 回帰テスト

- 旧manual-only検索の処理中／完了済み返信を退役させ、同じ問い合わせで新要求が始まる。
- 採用済みの結果からも同じ問い合わせ・種類で再実行し、下書きや他の入力・選択を保つ。未実行では検索を作らない。
- 設定変更と辞書再読み込みの版変更では従来どおり閉じる。
- typingの共通fixtureは辞書をReadyで渡し、`typing_ctrl_t_zero` を含む通常の入力検査を実workerの時刻から分離。
  通知元の `src/app/auto_tag_display.rs` もfocused runnerのtyping対象ファイルへ登録した。
- `typing_ctrl_t_initial_dictionary_arrival_preserves_field_and_input` は空欄／1字入力済みの2境界で
  Loadingからの到着を明示的に進め、そのフレームから欄・フォーカス・caret・IME所有と続きの入力を検査する。
  既存のフレーム閾値・完了条件・待ちの期限は緩めず、再試行も足していない。

実装担当ではRustテスト未実行。検証用filter:

```powershell
cargo nextest run -p mimageviewer --lib --features test-script -E 'test(/auto_tag_display::tests::|(^|::)typing_/)'
```

UIの固定文言・配置は変えず、snapshot定義・PNGの変更はない。
