# §1.946 AT1a 実装引き継ぎ

対象は [AT1a 指示書](brief-autotag-946-at1a.md) の内部基盤のみ。
正本は [計画 §4.11・§4.11.1・§4.11.2](auto-tagging-946-plan.md)。
初回実装担当はアプリ起動、cargo のビルド・check・テストを行わず、整形して未コミットで引き継いだ。
設計担当から AT1a のコミット `b7629a009` と関連807件成功の報告あり。
以下の追加指示に対する今回の変更分は未コミットで、ビルド・テストは実装担当では未実行。
画面、メニュー、環境設定の編集欄、追加モデルの一覧には項目を足していない。

## 指示書1〜7との対応

1. `tags_db.rs`: 新規3表・索引とworker接続API。`rename_key_migration.rs`: STORES登録。
   既存の手タグ表・VIEW・サイドカー・Undoの仕事は変更しない。
2. `auto_tags.rs`: 全read APIが同じフィルタを通る。項目単位のscore降順で区分別capを当て、
   その後に日英の完全一致優先・接頭辞検索、集計、LIMITを行う。語ごとの検索結果にLIMITはない。
3. `tag_dictionary.rs`、`assets/tagger/ja-dictionary.json`: 10語の仮辞書を `include_bytes!` で本体に埋め込む。
   既存の本体assets埋め込みと同じ形で、追加モデルの有無から辞書の寿命を独立させる。
   起動時のroot pollからworkerで部分上書きを読み、不正なJSON等はログと `DictionaryLoad.warning` を返して既定に戻る。
4. `settings.rs`: 7項目の保存・既定値・しきい値補正。`AutoTagDisplaySettings` は設定と辞書交換を同じ版で管理。
5. `addon.rs`、`tagger_addon.rs`: Tagger/Vocabulary追加、固定モデルと語彙の名前・bytes・SHA、
   LICENSE/NOTICEを含むindex契約。実モデルやGitHubへの公開物は作っていない。
6. `ai/tagger.rs`: 白へのalpha合成、Pillow式bicubic、448 NCHW、ImageNet正規化、
   sessionからの入出力名取得、sigmoid、名前による4区分の取り出し、3カテゴリの保存下限。
7. `auto_tag_job.rs`、`ai/auto_tag_job_worker.rs`: 単一活動、対象保持・追加、モデル取得完了からの開始、
   専用接続での保存、飛ばす判定、取消、終了。Appのroot poll/終了とimport排他に接続。
   `ai/image_job_input.rs` は説明文ジョブとcanonical入力・PDF描画を共有する。

## AT1b・AT1cへのAPI

- `auto_tags::{AutoTagReadPolicy, AutoTagReadContext}`: しきい値・cap・辞書・版・MCP許可の写し。
  `AutoTagReadPolicy::from_settings`、`AutoTagReadContext::for_mcp` で作る。
- `auto_tags::{read_item, read_items_bulk, match_terms, tag_counts}`: worker専用の唯一の読み取り口。
  戻り値は `rusqlite::Result` 付き。DB失敗と未処理を混同しないための型上の補足。
  `match_terms` の `TermMatches.kind` と項目集合を手タグ側と合成し、AND・時刻順・LIMITを呼び出し側で適用する。
- `auto_tags::AutoTagDisplaySettings`: `context`、`update_from_settings` / `update_policy`、
  `replace_dictionary(expected_version, dictionary)`。成功した変更だけで共通版を進め、古いreload結果を拒否する。
  画面の閉じ直し・cache失効と結果採用時の版照合はAT1b。
- `tag_dictionary::{TagDictionary, DictionaryLoad}`: `load` / `reload` はworker専用。
  `display_name` / `english_for_japanese` / `is_hidden_by_user` / `category` は不変データを参照する。
  `Both` の主表示は日本語名、英語tooltipはAT1b。`App::auto_tag_dictionary` の `AutoTagDisplayStartup` が
  起動時のworker発行と結果採用を行い、Readyのdisplayとwarningを保持する。warningの画面通知はAT1bで接続する。
- `tagger_addon::{TaggerAddon, addon_root, model_path, metadata_path, validate_index}` と `AddonKind::Tagger`:
  追加モデルowner、workerでの実体検査。packの `MODEL_ID` とDBに保存する語彙識別子は別。
- `ai::tagger::{TaggerMetadata::load, infer, preprocess, TaggerOutput}`: workerの推論部品。
- `App::auto_tag_targets(background)`: 説明文と同じ選択・直下対象。
- `App::request_auto_tags(targets) -> Result<bool, String>`: 初回はPreparingModel、実行中は後ろへ追加。
  trueならモデル確認・取得の処理へ進む。取得中の追加も同じ活動に保持。
- `App::auto_tag_model_ready(ctx, AutoTagWorkerConfig)`: 既にあるモデルと取得完了で共用する開始口。
  `stop_auto_tag_job` / `stop_auto_tag_job_for_exit`、`AutoTagActivity` と `AutoTagProgress` は状態と寿命のAPI。
  `blocks_model_removal` をAT1bの削除可否へ接続する。
- `AutoTagEvent::Changed { item_key }` と `App::on_auto_tags_changed`: 保存完了通知の送信と受信枠。
  AT1bのパネルcache失効、AT1cの一覧世代・要求番号付き再読込をここへ接続する。
  完了/失敗は `AutoTagActivity::Finished { progress, result }` に保持する。進捗窓・通知表示はAT1b。
- `auto_tags::AUTO_TAG_WRITES`: 自動の層専用の変更世代。保存・移行・整理と、AT1bの外す/戻す/範囲消去は
  こちらを進め、手のタグ用 `TAG_WRITES` は進めない。手のタグへのコピーでは `TAG_WRITES` も使う。
- `TagsDb::{connection, connection_mut, begin_worker_writes}`: worker専用の接続と既存の初回書込み前backup。

## 設計の補足・未検証

設計の機能上の変更は無し。read APIのResult付加とAppの活動のBox化は、DB失敗の伝達とAppのサイズ増加を抑えるため。
指示書の「local-vlm-caption-plan §5.6」は存在しないため、同書の参照先 `mcp-integration-plan.md §5.6` と
説明文計画§10を確認した。今回のMCPはpolicy入力までで、画面・IPCの変更はない。

設計担当の追加指示に従い、通常改名・移動・コピーの `DestinationWins` は推論記録と語を一組として扱う。
`auto_tag_items` のdescriptorが2表を同一transactionで操作し、宛先に記録があれば元の語を持ち込まない。
宛先記録が無ければ元の2表を運ぶ。`auto_tag_hidden` は利用者の指定なので和集合を維持する。
本の構造操作の `SourceWins` は従来どおり置換する。

自動の層の変更は `AUTO_TAG_WRITES` と変更イベントで通知し、手のタグの準備結果を失効させない。
世代のテスト用scopeも4層で分離する。メタ情報の整理も候補が手のタグか自動のタグかで世代を選ぶ。
取得待ちにメタ情報の書き出しを開いても、取得完了後は開始できる。排他するのは取り込みだけ。
開始の失敗は `Finished` に移し、ログと通知を出す。開始待ちを後から再開する状態は作らない。

Python前処理期待値は指示書どおり設計担当から供給する枠を用意した。
`MIV_TAGGER_PREPROCESS_REFERENCE` に `ai/tagger.rs::tests::python_fixture_input` の3×2 RGBA画像を
`scripts/autotag-eval/run_tagger.py::preprocess_haruka` で処理したNCHWの生f32 little-endianファイルを渡す。
比較許容差は絶対誤差 `1e-6`。環境変数が無ければ比較部は実行しない。
`MIV_TAGGER_MODEL_PATH` に固定ONNXのパスを渡すと、隣のメタデータと実sessionの入出力・形・結果を確認する。
設計担当から、参照ファイルを指定したPython比較を含め807件成功の報告あり。今回の修正では前処理を変えていない。

## 設計担当に依頼するテスト

追加テストと、共有した説明文decode・追加モデル・設定・移行の既存回帰を含める:

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(/auto_tag|page_edit_write_epoch::|rename_key_migration::|metadata_cleanup::|tags_db::|ui_dialogs::metadata_transfer::/)'
```

通常テスト以外に、上の2つの環境変数を設定した前処理比較・実モデルの任意テストを設計担当が実行する。
アプリ起動を含む検証は今回の実装作業では行っていない。
