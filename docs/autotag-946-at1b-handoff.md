# §1.946 AT1b 実装の引き継ぎ

正本は [計画書](auto-tagging-946-plan.md) §4.11・§4.11.1・§4.11.2、
今回の範囲は [AT1b 指示書](brief-autotag-946-at1b.md)。
ビルド・テスト・アプリ起動・PNG生成は実装担当では実行していない。
差分は未コミットの作業ツリーに残す。

## 指示書 1〜5 と実装

1. `context_menu_model.rs` / `ui_tools_menu.rs` / `keymap.rs` に Grid の作成・消去とツールの作成を追加。
   `ui_dialogs/auto_tag_job.rs` が受付と進捗、`tagger_addon.rs` がモデルの確認・取得・削除を扱う。
   取得待ちの対象は `AutoTagActivity::PreparingModel` だけが所有し、取消・中止・失敗で終端へ進める。
   設定からモデルを取得しても作成は始めない。既定キーは追加していない。
2. `preferences/pages.rs` の `page_ai_tagging` と検索index、7項目の `settings_transfer` / Stage1、
   About の haruka-tagger / timm ライセンスを追加。モデルの操作は共通の `model_addon` 描画部品を使う。
   モデル管理への遷移・取消・完了でも未適用の下書きを保持する。
3. `app/auto_tag_display.rs` が表示設定・辞書の結果採用後の共通失効経路。
   `auto_tags.rs` の `AutoTagDisplayStartup` に読み直しを追加し、完了時の表示設定を保ったまま辞書を採用する。
   版が進んだときは表示とタグ付与候補を失効し、タグビューを既存の帰路で閉じる。自動では検索し直さない。
4. `auto_tag_display_cache.rs` が worker の読み取りと世代、`auto_tag_panel.rs` が純粋な表示、
   `ui_metadata_panel.rs` が対象とコピー・外す・戻すの配送を担当。
   本は元の本のキーで読み、表紙は署名・cover_ref・回転との比較にだけ使う。
   説明文の全clear入口、回転、STORES、自動書き込み、表示設定の失効を接続した。
   画像と本の UI ID を分け、本の構成ページは既存の `tag_target_for_index` の sidecar 抑止を保つ。
5. `tag_write_worker.rs` に4種類の仕事、`tags_db.rs` に自動3表の編集、`tag_ops.rs` に受付と結果配送、
   `ui_dialogs/auto_tag_delete.rs` に件数取得・確認・消去の遷移を追加。
   自動専用結果は別channelで受け、手のタグのcache・サイドカー・Undo・完了集計へ流さない。
   変更なし・失敗も含め、結果送信とdone更新の後にROOTの再描画を要求する。
   コピーは要求時に既存の手のタグ受付を通し、実行時に自動の行とhiddenを再確認する。

## 既存コードに合わせた判断

- 要求仕様と計画書の矛盾は見つけていない。AT1c〜AT1e の機能は実装していない。
- `preferences_policy!` の既存 `@prefs` は除外項目にしか書けなかったため、7項目を
  `prefs_export` で宣言して既存のexport生成へ正規化した。検査と実在anchorの照合は維持する。
- `finalize_pending_tag_undos` は完了を `HashMap` の列挙順に積んでいた。
  「本への追加→コピー→Undo」の順序を守るため、既存の単調増加tx_id順で完了を積む。
  Undo/Redo用のtx_id=0は既存の扱いを保つ。同時完了の手のタグ8操作＋コピーの回帰を追加した。
- 非Windowsは設定ページを描き、モデル操作と作成・消去は利用不可の理由を返す。
  Windows限定の取得・推論APIを非Windowsから呼ばないstubを設けた。
- `StoreDisplayCache::AutoTag` 追加に伴う `metadata_transfer.rs` の網羅matchだけを更新。
  自動タグの転送形式や取り込みはAT1cの範囲として追加していない。

## 変更ファイル

パスはリポジトリルートから。次のファイルだけを変更・追加した。

- `docs/architecture-overview.md`, `docs/async-architecture.md`, `docs/keymap-spec.md`,
  `docs/keymap.ini.default`, `docs/autotag-946-at1b-handoff.md`
- `src/app.rs`, `src/lib.rs`, `src/app/auto_tag_display.rs`, `src/app/update_phases.rs`,
  `src/app/search_nav_entry_inventory_tests.rs`
- `src/auto_tag_job.rs`, `src/auto_tags.rs`, `src/auto_tag_display_cache.rs`, `src/auto_tag_panel.rs`
- `src/context_menu_model.rs`, `src/keymap.rs`, `src/ui_main.rs`, `src/ui_tools_menu.rs`,
  `src/ui_metadata_panel.rs`, `src/ui_dialogs/mod.rs`, `src/ui_dialogs/context_menu.rs`,
  `src/ui_dialogs/context_menu/image_combine_eligibility_tests.rs`
- `src/ui_dialogs/auto_tag_job.rs`, `src/ui_dialogs/auto_tag_delete.rs`,
  `src/ui_dialogs/tagger_addon.rs`, `src/ui_dialogs/tagger_addon_unavailable.rs`
- `src/ui_dialogs/preferences.rs`, `src/ui_dialogs/preferences/pages.rs`,
  `src/ui_dialogs/preferences/search_index.rs`, `src/ui_dialogs/preferences/ai_tagging_tests.rs`,
  `src/ui_dialogs/about.rs`, `src/settings_transfer.rs`, `src/settings_transfer/stage1.rs`
- `src/tag_ops.rs`, `src/tag_write_worker.rs`, `src/tags_db.rs`,
  `src/rename_key_migration.rs`, `src/metadata_transfer.rs`
- 既存clear/rotation/STORESの入口に追加:
  `src/app/book_append_undo.rs`, `src/app/collection_grid.rs`,
  `src/app/content_identity_detection.rs`, `src/app/content_identity_restore.rs`,
  `src/app/image_folder_zip_operation.rs`, `src/app/native_video.rs`,
  `src/filename_stack_ui.rs`, `src/global_search_ui.rs`, `src/ui_dialogs/caption_delete.rs`
- `tests/ui_snapshot.rs`

## 設計担当へ依頼する検証

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(/auto_tag|auto_tags|tagger_addon|tag_write_worker::|tag_ops::|tags_db::|context_menu_model::|ui_tools_menu::|settings_transfer::|ui_dialogs::preferences::search_index::|rename_key_migration::|content_identity|caption_display|tools_menu_catalog_has_requested_default_order|the_checked_in_default_keymap_matches/)'
cargo nextest run -p mimageviewer --test integration -E 'test(/ui_snapshot::auto_tag_panel_colours/)'
```

設定のUI編集→OK→保存・版・cache・タグビューの検査、名前3通り、画像と本の折りたたみの所有分離、
古い読み取りの破棄、本のキーと表紙の比較、FIFO、hiddenの再確認、Undo、
改名待ち、モデル取得の終端、範囲消去の件数・Enter拒否・排他を追加テストに含めた。

追加PNG定義（未生成・未目視・通常比較未実行）:

- `auto_tag_panel_light`, `auto_tag_panel_dark`, `auto_tag_panel_light_strong`, `auto_tag_panel_dark_strong`
- `auto_tag_preferences_light`, `auto_tag_preferences_dark`
- `auto_tag_model_credits_light`, `auto_tag_model_credits_dark`

既存 `tools_menu_light` / `tools_menu_dark` は作成の行が増えるため更新対象。
設定ページ・Aboutのsnapshotはlibの `gpu_tests`、パネルはintegrationの既存GPU groupに入る。
設計担当が生成・目視し、その後更新指定なしで比較する。

## 次段の接続口

- 変更通知: `App::on_auto_tags_changed(item_key)`。現段はパネルと候補の失効まで。
- 表示設定変更: `App::apply_auto_tag_display_settings()`、`poll_auto_tag_display_state(ctx)`。
- 辞書: `App::request_auto_tag_dictionary_reload(ctx)`、`auto_tag_read_context()`。
- 手のタグへのコピー: `App::request_copy_auto_tags(target, tags, surface)`。
- 外す/戻す: `request_hide_auto_tag(target, tag)` / `request_restore_auto_tag(target, tag)`。
- 自動だけの完了: `AutoTagWriteResult` と `AUTO_TAG_WRITES`。手のタグの `TAG_WRITES` と区別する。
- AT1cの検索・入力補完・MCP・メタ情報転送、およびAT1dの一覧表・絞り込みは未接続。
