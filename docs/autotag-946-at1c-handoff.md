# §1.946 AT1c 実装の引き継ぎ

正本は [計画書](auto-tagging-946-plan.md) §4.11・§4.11.1・§4.11.2。
範囲は [AT1c 指示書](brief-autotag-946-at1c.md) の1〜4。Rustのビルド・テスト・check、アプリ起動、
PNG生成は実装担当では行っていない。変更は未コミットで残す。

## 1〜4 の実装箇所

1. `tag_view.rs` / `auto_tags.rs` で手・自動の層の Exact/Prefix 選択を共通化。
   問い合わせ全体の完全一致を優先し、複数語は各語の和集合をANDする。
   該当時刻の最大値、項目の重複除去、LIMITは両層を合わせた後で処理する。
   AIの多い順20件はworkerで集計し、`ui_main.rs` に独立した区画を追加。
   `auto_tag_panel.rs` の検索は英語の語を渡す。
   `SharedReaders` と `CollectionEngine` はAppが公開した同じArcのcontextを使う。
   Remoteの一覧・空判定・項目検索にも自動の層を含め、MCPの許可を当てない。
2. `auto_tag_suggestions.rs` の単一workerで自動の候補だけを読み、
   `ui_dialogs/tag_apply.rs` に「AI」の印付きで別の候補として表示。
   入力と表示設定版がキー。失効時は処理中の受信口も捨て、同じ版の古い結果も採らない。
   選択は表示名を通常の手のタグの追加へ渡す。
3. `agent_show_auto_tags` / `PermissionSnapshot.auto_tags` を既定OFFで追加。
   DBの許可epoch・Replyの再確認、設定の古い下書きによる許可復活の防止、
   設定移行時の維持・Stage1の変更拒否を既存経路へ接続。
   「AIに見せる範囲」とexposureに追加し、list_tagsはsource、items_by_tagは当たった層、
   get_item_infoは区分別の語・rating・古さを返す。許可なしの自動層は取得前に遮断。
   remove_tagsは手のタグだけを変える。
4. `metadata_transfer.rs` / `metadata_transfer/auto_tag_transfer.rs` の形式をv15へ変更。
   表示のしきい値を当てず、保存3表を同じSQLite read transactionで書き出す。
   取り込みは既存の項目savepointとbatch commitを使い、AUTO_TAG_WRITESとSTORES効果を通知する。

## 互換と実装上の判断

- v14は `TRANSCRIPT_FORMAT_VERSION` で受入一覧に残した。v14以前は自動の区画をfalseとし、
  取り込み先の自動タグと外した語を変更しない。
- 新規manifestの既定値ではauto_tags=true、JSONで区画が欠落した場合はfalse。
  v15かつ区画trueの場合だけ、項目の欠落は維持、nullは削除、値ありは3表の置換。
  署名が違っても取り込み、表示時に古さを判断する。
- 外した語だけの保存状態も失わないよう、転送値は作成行をOptionにして語・外した語と分けた。
  明示nullは省略せず書き出す。
- **旧いmIVはv15を「新しすぎる」として拒否する。** 旧版で読み込める形へ偽装していない。
- Remoteの既存name/countだけではAI表示と英語queryを分けられないため、省略可能なsource/queryを追加。
  手のタグの旧JSONは保つ。strict IPCは既存の版規則に従い76へ更新し、Webも同時更新した。
- MCP/Remote自身では辞書を読み直さず、現在の名前の表示方法も不変contextに含めた。
- AT1dの一覧フィルター・facet・SmartFolder条件は実装していない。

## 設計担当へ依頼する検証

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(/tag_view|auto_tags::|auto_tag_|automatic_tag_remote|shared_auto_tag_context|agent_ipc::|settings_transfer::|agent_auto_tag|preferences_ok_does_not_revive|metadata_transfer::|prepared_search_adoption|search_nav_entry_inventory|g1_extracted_handlers|section1328_session/)'
cargo nextest run -p mimageviewer-agent-ipc -p mimageviewer-mcp -p mimageviewer-ipc -p mimageviewer-remote -E 'test(/auto_tag|tag_choices|tag_browse|permission|schema|compatibility|reading_progress_refuses_old_web_protocol/)'
node --experimental-test-isolation=none --test crates/remote-web/web/app-runtime.test.mjs
```

Remote JavaScriptは最後のWeb変更後に担当が183件成功を確認。
標準の別プロセス隔離では実行環境のspawn EPERMが出たため、同じNodeの隔離なしで実行した。
Rustは未実行。旧版転送、nullの削除、hidden-only、層をまたぐAND、完全一致の優先、
同じ版の遅着候補、許可変更後の返答拒否、Remoteの許可非依存を回帰テストへ追加した。

## スナップショット

追加定義（PNGは未生成・未目視・未比較）:

- `auto_tag_completion_light` / `auto_tag_completion_dark`
- `auto_tag_view_menu_light` / `auto_tag_view_menu_dark`

更新対象の既存定義:

- `agent_integration_window_{disabled,read,open,organize,records}_{light,dark}` の10枚。
  自動タグの許可チェックと、exposureの説明が増える。

## 設計担当が直す公開文書

公開文書は今回編集していない。AT1e側で説明と画像を更新する。

- `htdocs/mimageviewer/manual/tags.html` / `tut-tags.html`:
  手・AIを別に表示し、英語と日本語で検索、層をまたぐAND、完全一致の優先、AI候補選択は手のタグへの追加。
- `manual/search.html` / `tut-search.html`: タグビューの検索規則とAIの多い順の区画。
- `manual/ai-integration.html` / `tut-ai-integration.html`: 新しい許可は既定OFF、
  list_tags・items_by_tag・get_item_infoの自動情報と出所、remove_tagsが自動の層を変更しないこと、画面の画像。
- `manual/metadata-transfer.html`: 自動の語・確からしさ・内容区分・作成記録・外した語を運ぶこと、
  古い書き出しが既存自動層を変えないこと、新しい書き出しを旧アプリは読めないこと。
- `manual/remote.html` / `tut-remote.html`: RemoteのAI印と英日検索、MCPの許可では制限しないこと、
  本体とRemoteを同じ版で使う案内。
- `manual/settings.html`: AIへ見せる範囲と表示設定の説明から上記機能へリンク。
- `htdocs/mimageviewer/privacy.html`: AIアプリへ許可時に渡す自動の語・確からしさ・区分・作成情報・古さ、
  検索件数と該当画像にも許可が効くこと、端末内の保存と利用者が選んだ転送ファイルへの保存。
  日本語・英語の両方を突き合わせる。
- `htdocs/mimageviewer/index.html` の「安心して使えます」: privacyの説明と矛盾する限定表現がないか照合。
  カードへ詳細を増やさず、必要な主張だけを置き換える。

## 変更ファイル全一覧

- `crates/agent-ipc/src/lib.rs`
- `crates/agent-ipc/src/read_types.rs`
- `crates/agent-ipc/tests/v3_compatibility.rs`
- `crates/mcp-server/src/always_list_tests.rs`
- `crates/mcp-server/src/schema.rs`
- `crates/mcp-server/src/tests.rs`
- `crates/remote-ipc/src/lib.rs`
- `crates/remote-web/src/http.rs`
- `crates/remote-web/web/app-runtime.test.mjs`
- `crates/remote-web/web/app.js`
- `docs/architecture-overview.md`
- `docs/async-architecture.md`
- `docs/autotag-946-at1c-handoff.md`
- `docs/web-remote-plan.md`
- `src/agent_ipc/auto_tag_tests.rs`
- `src/agent_ipc/folder_tests.rs`
- `src/agent_ipc/input_path_tests.rs`
- `src/agent_ipc/item_info.rs`
- `src/agent_ipc/item_info_tests.rs`
- `src/agent_ipc/library.rs`
- `src/agent_ipc/logging_tests.rs`
- `src/agent_ipc/metadata_write_tests.rs`
- `src/agent_ipc/mod.rs`
- `src/agent_ipc/permission_admission_tests.rs`
- `src/agent_ipc/read_tests.rs`
- `src/agent_ipc/sound_chain_tests.rs`
- `src/agent_ipc/status_tests.rs`
- `src/agent_ipc/tests.rs`
- `src/agent_ipc/thumbnail_alias_tests.rs`
- `src/agent_ipc/thumbnail_identity_tests.rs`
- `src/agent_ipc/thumbnail_tests.rs`
- `src/app.rs`
- `src/app/auto_tag_display.rs`
- `src/app/search_nav_entry_inventory_tests.rs`
- `src/app/tests.rs`
- `src/app/tests/g1_extracted_handlers.rs`
- `src/app/tests/prepared_search_adoption.rs`
- `src/app/tests/section1328_session.rs`
- `src/auto_tag_display_cache.rs`
- `src/auto_tag_panel.rs`
- `src/auto_tag_suggestions.rs`
- `src/auto_tags.rs`
- `src/lib.rs`
- `src/metadata_transfer.rs`
- `src/metadata_transfer/auto_tag_transfer.rs`
- `src/metadata_transfer/auto_tag_transfer/tests.rs`
- `src/remote_ipc/collections.rs`
- `src/remote_ipc/mod.rs`
- `src/settings.rs`
- `src/settings_db.rs`
- `src/settings_transfer.rs`
- `src/settings_transfer/stage1.rs`
- `src/tag_view.rs`
- `src/ui_dialogs/agent_integration.rs`
- `src/ui_dialogs/agent_integration/tests.rs`
- `src/ui_dialogs/metadata_transfer.rs`
- `src/ui_dialogs/preferences.rs`
- `src/ui_dialogs/tag_apply.rs`
- `src/ui_main.rs`
- `src/ui_metadata_panel.rs`
