# §1.1018 段4: 右クリックからのダイアログ受付

2026-12-16。対象 `fix/small-bugs-next` / 基点 `83548435d`。
コード読みと実装の記録。コンパイル・実行検証は設計担当の共有枠で行う。
共有ノートの所在はこの作業では確認できていないため、下記はソースを再調査した結果。

## 共通の受付と surface

`App::dialog_entry_allowed` は `!main_chrome_pointer_blocked()` に委ねる。
メニューバー・ツールバーと同じ `modal_dialog_block_reason_including_menus(false)` を使い、
呼び出し元の `context_menu_idx` だけを除く。ほかのダイアログ、sidecar の復元、
省略項目ダイアログ、Remote 等の既存 blocker は除かない。
`modal_dialog_block_reason() != Some("grid_context_menu")` のように先頭理由だけを比較する方法は、
メニューより後に並ぶ別の blocker を見落とすため使わない。
`fs_context_menu_idx` や egui の popup はもともとこの blocker 表の対象ではない。
拒否時はメニューバー・キーと同様に新しい通知を出さず、何も開かない。グレーアウトは追加しない。

| surface | 実行経路 | 今回の受付位置 |
| --- | --- | --- |
| 一覧セル・余白、Stack、詳細行、検索等の仮想項目 | `show_context_menu` → native / egui → `dispatch_grid_context_command` | 最終共通 dispatch。メニュー表示・選択・即時操作は維持 |
| 画像・動画・音声の全画面、ROOT 埋め込み | `show_fs_context_menu` → 同じ共通 dispatch | 同上。設定を拒否した場合は `close_fullscreen` も false |
| detached viewer（linked / independent、投影中の passive を含む） | 表示 owner の `present_fs_context_menu_for_frame` → `show_fs_context_menu` | 同じ共通 dispatch。window/context の作成・mount・切替は変更しない |
| ツールバーのセクションの右クリック | `draw_section_settings_menu` | 管理画面へ入るボタンの実行時だけ共通 helper |
| ブックマーク一覧専用メニュー | `show_bookmark_grid_context_menu` | ダイアログを直接開く項目なし。削除も確認なしの既存 worker 操作なので変更なし |
| フォルダーツリーの右クリック | `ui_folder_pane.rs` の paste menu | 貼り付けだけ。既存 main chrome の受付と Shell 操作を維持 |
| 詳細ヘッダ、フォルダバー、ファセット、通常タグ、AI タグ、類似画像、テキスト欄、native 動画のタグ | sticky popup / widget の context menu | 下表の直接ダイアログ項目以外は、設定値・タグの変更、検索ビューへの移動、コピー・文字編集だけ。変更なし |
| Windows Shell の項目 | `native_context_menu` 内の Shell verb | 外部 OS の機能で、mIV の編集ダイアログではない。Shell のコピー・貼り付け・プロパティ等は変更しない |

主な参照: `src/app.rs::main_chrome_pointer_blocked` / `modal_dialog_block_reason_filtered`、
`src/ui_dialogs/context_menu.rs::dispatch_native_grid_context_command_with_launchers` /
`dispatch_native_context_menu_result` / `show_fs_context_menu`、
`src/ui_fullscreen.rs::present_fs_context_menu_for_frame`、`src/ui_main.rs::draw_section_settings_menu`。

## 1. 項目の棚卸し

「可」は、対象種別・選択数等の既存の可否条件を満たせば、別ダイアログだけではメニューの選択を止めないもの。
「固有判定」は既存 builder / handler に保護があるもの。今回その可否表示は変えず、実行時の共通受付も通す。
Grid / Fullscreen の出し分け、編集・変換・AI の利用条件は既存の `context_menu_model` が正本。

| 項目（MenuCommand、同じ開き先はまとめる） | 開くもの | 他ダイアログ中（修正前） | 今回 |
| --- | --- | --- | --- |
| `OpenExternalToolSettings` | 環境設定の外部ツールページ | 可 | 止める。全画面も閉じない |
| `NewFolder` / `Rename` | native の名前入力 | 可 | 止める |
| `OrganizeFiles` | ファイル整理 | 可 | 止める |
| `MoveToRecycleBin` | 削除確認 | 可 | 止める |
| `RemoveFromCollection` / `RemoveMissingFromCollection` | 登録解除確認 | コレクション固有の編集可否のみ | 止める |
| `UseNamePart` | 名前の一部の選択・検索 | 可 | 止める |
| `SearchByNameEverything` / `SearchByNameMetadata` / `SearchByNameLocal` | 検索欄・パネル | 検索の固有判定 | 止める |
| `CombineSelection` / `CombineReopen` | 画像の結合・保存した構成の選択 | 対象数等の固有判定 | 止める |
| `Flipbook` | パラパラ再生セッション | 固有受付あり、呼び出し元のメニューを先に退役 | 退役前に止める |
| `SpecifyCoverCrop` | 表紙・代表画像のトリミング | `main_chrome_pointer_blocked` で既に不可 | 共通受付にも接続 |
| `EditBookComposition` | 本の構成編集、必要なら ZIP 作成確認 | 固有の modal 判定あり | 共通受付にも接続 |
| `ConvertImageFolderToZip` | ZIP 作成確認・進捗 | 固有の modal 判定あり | 共通受付にも接続 |
| `ConvertEpubToPdf` | EPUB 一括変換・進捗 | document-open 等の固有判定 | 止める |
| `CreateAiCaptions` / `DeleteAiCaptions` | 対象確認・モデル準備・進捗・削除確認 | main chrome 等の固有判定 | 共通受付にも接続 |
| `CreateAutoTags` / `DeleteAutoTags` | 同上（AI タグ） | 同上 | 同上 |
| `CreateTranscripts` / `DeleteTranscripts` | 同上（文字起こし） | 同上 | 同上 |
| `ExternalTool(id)` | modal な起動準備、必要なら件数・ネットワーク実行確認 | 可 | 止める。外部ツールは常に `ExternalOperation::Preparing` から入る |
| `PasteEditBundle` / `BulkPasteEditBundle` | 編集済み対象の上書き確認 | 可 | **確認が必要な場合だけ**生成直前で止める。編集なしへの即時適用は維持 |
| `ResetPageEdits` | 編集内容のリセット確認 | 可 | 止める |
| セクションの「本の管理」「コレクションを管理」「お気に入りを編集」「スマートフォルダを管理」「タグを管理」 | 各管理画面 | 通常は親 toolbar の main chrome 受付で不可。handler 自体には共通受付なし | ボタンの実行時にも共通 helper を通す |
| `RefBoardPlaceImage` | 付箋サービスへの画像配置 | 独立した modeless サービスへの操作 | 止めない。mIV の管理ダイアログを開く命令ではない |
| `CreateMusicVideo` / `OpenWithAssociation` / `OpenFolderInExplorer` | 別アプリ / Explorer | 外部プロセスの操作 | 止めない。関連付け起動は `Association` であり、ネットワーク EXE 確認の対象でもない |
| `Paste` / `CutFiles` / `CopyFiles`、各コピー、`CopyEditBundle` | Shell 操作、clipboard / DB 読取り | 即時操作・worker | 止めない |
| `RotateLeft` / `RotateRight` / `ToggleDisplayMirror` / `ToggleRepresentativeThumb` / `SetCurrentVideoFrameThumbnail` | 画像・表示・代表画像の変更 | 即時操作 | 止めない |
| `Deselect` / `RemoveReadingHistory` | 選択解除・履歴から除く | 即時操作 | 止めない |
| `JumpToFolder` / `JumpToBookFolder` / `OpenContainerAsPage` / `OpenContainerAsList` / ブックマーク位置を開く | 一覧・閲覧の移動 | 既存の移動受付 | 止めない。ダイアログを直接開く命令ではなく、移動先の変換・password 等の既存受付も変更しない |
| `ScriptSlot` | 既存の script dispatcher | メニュー退役後に script 自身の共通受付 | 変更しない。操作スクリプトの受付を迂回しない |
| タグ / AI タグの「このタグで探す」、類似画像のコピー、文字欄の編集、詳細列等の設定 popup | ビュー移動・値の即時変更・popup 自身 | 固有の widget / owner 判定 | 止めない。mIV の別ダイアログを作らない |

条件付き貼り付けの参照: `edit_bundle_app.rs::request_paste_page_edit_bundle` と
`edit_bundle_bulk.rs::request_bulk_paste_page_edit_bundle`。現行の製品 caller は右クリック dispatch のみ。
そのため確認の生成点に共通 helper を置いても、別入力の操作は変更しない。
ツールバー空白の「既定に戻す」は右クリックでは `show_reset=false` で出ない（設定メニュー専用）。

## 3. 右クリック以外の同型入口（今回は変更しない）

共通 helper を一律に各 `open_*` へ置くと、必要な親子ダイアログや明示的な画面移譲まで拒否する。
以下は入口を揃える将来作業の材料。単に共通受付を呼んでいないことと、製品で不正な併存が起きることは区別する。

| 入口と参照 | 開くもの・現在の受付 | 扱い |
| --- | --- | --- |
| `ui_adjustment_panel.rs` の `manga_engine_preferences_requested` / `model_management_requested` | 環境設定へ移動。描画 owner / 編集パネルの可否に依存し、`open_preferences_page` 自体は汎用 modal 受付を持たない | パネル経路の候補として残す。独立レビュー (再レビュー 2 回目) の P3: 操作カスタマイズを開いたまま、active detached の補正パネルから環境設定を開ける (コード読み、実機未確認)。§1.1111 で扱う |
| `ui_metadata_panel.rs` の `similar_actions.open_favorites` | お気に入り編集。パネル側の入力 owner に依存、実行点は表示フラグのみ | 同上 |
| `ui_main.rs` のファイル種類ボタン・省略件数チップ | 環境設定の指定ページ / 省略一覧。親 main chrome による受付 | 現在の親 UI の制限を維持。実行点への統一は別件 |
| `ui_dialogs/file_organize.rs::FileOrganizeUiAction::Preferences` | 整理画面を Hidden にして環境設定へ | 意図的な親画面からの移譲。変更なし |
| `ui_dialogs/omitted_entries.rs::show_omitted_entries_dialog` | 省略一覧を閉じて環境設定へ | 同上 |
| `ui_dialogs/settings_incompatible.rs::show_settings_boot_problem_dialog` | 保護起動の案内を閉じて設定の復元へ | 同上 |
| `ui_dialogs/preferences/transfer.rs::poll_preferences_transfer` | 設定の復元を閉じ、取り込んだ draft の環境設定を開く | 正規の移譲。取り込みを拒否する変更はしない |
| `ui_dialogs/settings_restore.rs::show_operation_share_modal` / 復元確認・結果 | 共有取り込み、初期値への復元の確認・進捗・結果 | 親が所有する子 modal。必要な正規フローとして維持 |
| `preferences/pages.rs::drive_external_tool_add`、フォント・LUT 等の file picker | 環境設定内から native 選択画面 / 子編集画面 | 親ダイアログ内の正規操作。親まで blocker にすると成立しないため別扱いが必要 |
| `preferences.rs` の `draw_operation_assignment_editor_dialog` / `draw_mouse_gesture_recorder_dialog` | 操作カスタマイズ内のキー捕捉・割り当て・ジェスチャ録音 | 編集 state 所有の子ダイアログ。維持 |
| `preferences.rs` の編集用追加ファイルの導入要求 | 環境設定を閉じて追加パック導入へ | 明示的な移譲。維持 |
| コレクション・スマートフォルダ等の管理画面内の名前・削除・登録確認 | 各管理 owner の子 modal | owner 内の合法な子状態か、別画面への迂回かを将来作業で区別する。今回は触らない |
| `ui_dialogs/ref_board.rs::poll_ref_board_main_request_with_visibility` | 付箋サービスから ROOT の管理 / 設定へ戻す。共有の起動要求を既存処理で扱う | サービスからの入口の候補。今回は変更しない |
| AI `set_settings` / `set_operations` | `admit_agent_settings_write` が共通 modal と未確定 Preferences draft を検査 | 既に Busy で拒否。新しい迂回入口ではない |
| メニューバー・toolbar・キー・ゲームパッドの環境設定 / 操作カスタマイズ / 設定の復元 | main chrome / `any_dialog_open` / `KeyboardOwner::Modal` 等 | 既存受付を維持。通常 UI での三画面の併存を作る直接入口は右クリックだった |

## テストと残す境界

新規テストの prefix は `section11018_`。native / egui の共通 handler、4 種類の blocker、
メニュー自身を無視する正対照、全画面 fallback の close 結果、detached の owner、
toolbar の管理ボタン、即時操作と条件付き貼り付けを検査する。
コンパイル・実行は未実施。UI の実機操作・native メニューの実表示も未実施。

`preferences/operation_customize_commit_tests.rs` と `preferences/transfer.rs` の直接作った併存テストは残す。
既存の三者解決を今回外さない指示に沿った単体回帰であり、通常製品 UI で到達する併存仕様ではないとコメントした。
別項目同士まで細かく合成する新しい解決方式は追加しない。
