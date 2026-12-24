# Context separator fixtures (J)

対象は `cases_preferences/structured/context_separators.rs` の補完20 Combo。
この変更では全20対象とも未実行。Cargo、テスト、fmt、アプリは起動していない。
以下は製品ソースの確認結果であり、実行成功の記録ではない。

旧fixtureはRoot全体を逆順にしていた。その結果、閲覧履歴の
`RemoveReadingHistory` が先頭になり、区切り線は `First` と判定された。
宣言時assertが全ケース一覧の構築を中断したため、個別ケースの失敗に留まらなかった。

## 順序と表示条件

全項目を `show_all()` で表示し、既定順から次の項目だけを先頭へ移す。
残りの項目の相対順序を保持する。製品の描画・capability判定は変更しない。

| 階層 | 先頭 | 必ず先行できる根拠 |
|---|---|---|
| Root | `OpenFolderInExplorer` | 固定scene入力はすべて `has_explorer_folder=true` (`src/context_menu_model.rs:727`)。checked分岐は1971、通常分岐は2333で生成。1647の明示順処理は、capabilityを通過したconfigurable項目を保存順へ並べる。この項目自体は補完対象に含まない。 |
| SearchByName | `SearchByNameMetadata` | 1531でEverything/Metadata/Localの3項目を同時生成。対象EverythingよりMetadataを前にする。補完でこの階層を使うDynamicAppsはGrid・非folderで検索先あり (`571`, `747`, `1526`)。 |
| OpenWith | 確認用関連付けアプリ（固定枠） | DynamicAppsは関連付けアプリ1件を入力する (`609`, `783`)。1491のbuilderは関連付けアプリを先に、設定項目を1515で後に追加。1647の並べ替えは固定枠の位置を変えない。 |

`resolved_order` / `set_order` は同ファイル391/442、canonical順は383を確認した。
この共通先頭により、Root補完対象はどの担当sceneでも先頭にならない。
以下の「先頭」欄の `Explorer` はRootの `OpenFolderInExplorer` を表す。

## 全対象の担当

scene名は `ContextMenuPreviewScenario` のvariant名。
型・surface・folder/checked/history/collection条件の固定入力は
`src/context_menu_model.rs:571`、同時選択とfolder操作は624、
collection missing入力は729、history flagは766付近で設定される。

| 対象 | 担当case末尾 | Availableとなる担当scene | 先頭 | 製品生成条件のソース行 |
|---|---|---|---|---|
| ConvertImageFolderToZip | containers | GridFolderBackground | Explorer | 2186: GridかつFolder |
| NewFolder | containers | GridFolderBackground | Explorer | 2065: folder contextかつfolder commands可、2070で生成 |
| Paste | containers | GridFolderBackground | Explorer | 2065、2071: NewFolderと同じgroup |
| OpenContainerAsPage | containers | GridZipReadingHistory | Explorer | 1139/2171: GridかつZipFile等container |
| OpenContainerAsList | containers | GridZipReadingHistory | Explorer | 1139/2171: 同上、2176で両項目生成 |
| JumpToBookFolder | containers | GridZipReadingHistory | Explorer | 2211: Grid・reading_history・非folder context・ZipFile等、2249で生成 |
| RemoveReadingHistory | containers | GridZipReadingHistory | Explorer | 2379: Grid・reading_history・非folder context、2386で生成 |
| CopyRepresentativePath | stack | GridStack | Explorer | 1760: StackのCopyPathを代表パスへ対応、2081で生成 |
| CopyPageName | surfaces | GridPdfPage | Explorer | 1767: PdfPageのCopyFileNameをページ名へ対応、2103で生成 |
| BulkPasteEditBundle | surfaces | GridCheckedRealFiles | Explorer | 1854: has_checked分岐、1950: Gridなら1958で生成 |
| Deselect | surfaces | GridCheckedRealFiles | Explorer | has_checked分岐の2001: Gridなら2005で生成 |
| JumpToFolder | surfaces_part2 | GridCollectionPlaceholder | Explorer | 2198: collection rootを含む、2210: Placeholderも許可、2222で生成 |
| RemoveFromCollection | surfaces_part2 | GridCollectionPlaceholder | Explorer | 597: collection Ready、1272: remove_node、2348: Grid・非folderで生成 |
| RemoveMissingFromCollection | surfaces_part2 | GridCollectionPlaceholder | Explorer | 729: missing Ready、1301: remove_node、2356: Placeholder時に追加 |
| CutFiles | first | GridImageWithDynamicApps | Explorer | 2014: 非folder contextで実ファイルのcopy可、2021で生成 |
| OpenExternalToolSettings | first | GridImageWithDynamicApps | 固定関連付けアプリ | 1146: ImageはOpenWith可、609/783: app1件、1491/1515: appの後に設定 |
| SearchByNameEverything | first | GridImageWithDynamicApps | SearchByNameMetadata | 747: Grid・非folder等で検索先あり、1526/1531で3child生成 |
| ToggleDisplayMirror | first_part2 | FullscreenVideo | Explorer | 2287: FullscreenかつVideo等、2307で生成 |
| SetCurrentVideoFrameThumbnail | first_part2 | FullscreenVideo | Explorer | 2313: FullscreenかつVideo、2317で生成 |
| CreateMusicVideo | first_part2 | GridAudio | Explorer | 2392: Audioかつ非folder context、2396で生成 |

各caseのscene集合は維持する。containersはFolder/Historyの2 phase、stackはStackの1 phase、
surfaces両兄弟はPdf/Checked/Collectionの各3 phase、first両兄弟はVideo/Audio/DynamicAppsの各3 phase。
合計20 Combo・40 samples・9種類のscene・15適用phase。静止hoverの担当は既存
`preferences_context_menu_layout`、補完はpress/release/postpressとphase比較を維持する。

## 宣言診断

ファイル内の宣言assertを `Case.declaration_errors` への記録へ変更する。
共通ハーネスは選択されたcaseの宣言を検査し、他caseの一覧構築をabortしない。

- 到達不能の対象、scene数、押下上限、担当件数はそのcaseへ記録する。
- canonicalの非Available集合、宣言の対象、実際に出力されたComboのowner数を照合する。
  重複・誤ったownerはその対象の宣言/実ownerだけへ記録する。
- owner欠落は、宣言済みsceneで対象を描画できる最初のcaseへ記録する。
  全sceneで到達不能なら補完inventoryを所有するcontainersへ欠落sceneの診断を記録する。
  無関係なcaseすべてへ同一エラーを付けない。
- 失敗診断は対象IDと9種類すべてのsceneの実際の
  `ContextMenuPreviewItemState` を含む。空の対象宣言なら全Itemの状態を含む。
- 1件でも宣言エラーがあるcaseは、エラー末尾へそのcaseの担当全targetの9scene状態表も添える。
  最初の失敗より後の対象も一度に確認できる。成功caseには診断表もエラーも付与しない。
- source censusの違反をSkipへ変えない。Comboの宣言も維持し、共通ハーネスの専用検査で失敗を返す。

## B: 組み立て時の検査の棚卸し

専用テストは `dialog_stability_case_declarations`。`Case.declaration_errors` を全ケースから集め、一度に表示する。
`run(name)` は同じ `checked_case` を通り、そのケースの宣言に誤りがあればAppを作る前に失敗する。
自己テストは `dialog_stability_selftest_declaration_failure_is_local`。2つの故意の誤りを同時に報告し、
不正なケースのフレームは描かず、隣の正常なケースだけ実際の小窓を1フレーム描く。

| 場所 | 移した検査・扱い |
|---|---|
| context_separators.rs::complement/cases | scene数、押下上限、全対象の到達、canonical集合、重複、実owner数。全場面の状態をCaseのエラーへ蓄積。短い配列の分割もgetで照合する。 |
| partition.rs::cases | phases空、操作コスト、分割数、速度の残数、空の分割、分割前後の操作集合。元の宣言違反は全該当分割へ伝播し、分割間の違反は両側へ記録。ゼロ除算・範囲外で他ケースを止めない。誤った宣言のまま描くことはない。 |
| structured.rs::scenario_case | ALL[1]/ALL[0]/last.unwrapを境界検査とCaseのエラーへ変更。 |
| about.rs cfg(test) license inventory | 引数/文字列の構文、未知の式、重複、DirectML先頭、first/last/longest、EFFETUNE先頭、代表が母集合にあること。errorsを返しaboutのCaseへ集約。製品コードの処理は変更なし。 |
| late_more.rs::cases | about検索unwrapを撤去。owner欠落は専用テストとabout自身の登録検索で失敗させ、独立ケースに押し付けない。 |
| 共通Case/representative | 名前の重複、位置/hover予算、位置検査の担当を集約。旧partition_position_ownersの検査は専用テストへ統合。動的代表一覧の不整合は既存Reportにも全件記録し、実行ケースを失敗させる。 |

残したものは以下。宣言を確かめるassertを組み立ての途中には残していない。

- `late_viewer.rs::insertion_choices` の未知kindのpanic: 0/1/2の固定factory入力以外では、どの選択欄を組み立てるか定義されない。現呼出は同ファイル283/303/313の固定3種のみ。
- `assignments.rs` のpush直後のlast_mut().unwrap、`structured.rs::context_choices` のAvailableのelse内で再matchしたAvailableのunreachable: 動的宣言に依存しない局所的なプログラム不変条件。
- `run(name)` の登録検索expectとchecked_caseでの失敗: 選んだ名前だけの実行入口。該当caseが組み立てられない・不正ならそこで失敗する。
- `command_rows.rs`、preferencesのchildren/backend/structured/partition、cases_a/b・early・viewer/export/remainingのopen/phase内のunwrap/expect/assert:
  Case一覧の組み立てでは実行されず、選んだcaseの下書き・段階・fixtureの成立を確かめる実行時の条件。
- `cases_stage2_extra.rs::assert_combine_partitions_preserve_every_action` やinventoryのソース照合: 既存の専用テストからのみ呼ばれ、Case一覧の構築では呼ばれない。検査を残す。
- 共通ハーネスのviewport/直前snapshot/クリック候補のunwrap: 描画実行中の不変条件で、Case一覧の宣言検査ではない。

変更ファイルはテストのCaseと各初期化、partition/structured/context_separators、late_more、inventory、selftest、
aboutの既存cfg(test) helper、設計/引継ぎ文書。この変更のコンパイル・全sceneの実際のAvailable判定・2回の選択操作は未確認。
