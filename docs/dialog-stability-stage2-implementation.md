# §1.1249 段2 実装引継ぎ (2026-12-24)

正本は [設計](dialog-stability-test-plan.md)。基点は `68cef573a`。
製品挙動・配色・文言・配置、共通0.5ptの許容差、KNOWN / ALLOWEDの照合条件は変更していない。
KNOWNの説明用の量は、下記の利用者提供t1249dログに合わせて更新した。
ソースとvendor APIの照合のみ。cargo・テスト・ビルド・fmt・commit・製品起動は未実施。
合否と実行時間は未確認。実行成功や独立レビューの記録ではない。

## 最新のログ受領と候補の順序修正

利用者提供 `C:/home/mimageviewer-subpc/build-results/t1249d/settled.txt` を読み、
段1の[実測表](dialog-stability-stage1-implementation.md)と`known.rs`の説明量を更新した。
1093×614 @1.5 のサイズは範囲指定でdy -27.34、すべてへ戻すと+27.34。
日付は両画面とも日数でdy -14、期間への切替でさらに-14、すべてで+28。
期間指定の部品幅は+84.75、すべてへ戻すと-28.88。
ファイル整理先の一覧開閉はdy ±14.00 / ±13.34。実装者の今回の実行ではない。

画面外で新たに有効になったBより、Bを無効にする既存visibleのCが先に選ばれる経路を、
全visible/hidden候補共通の優先関数で扱う。比較するenabled名集合は操作直前のもので、
ScrollIntoViewでは更新しない。`selftest_order.rs`にBの有効化・追加の2ケースを足し、
共通関数によるB優先と、スクロール後の実際のB押下、後続CがBを無効／削除することを検査する。
この修正後のコンパイル・テスト・整形・ビルド・commit・製品起動は行っていない。

## 範囲と構成

追加修正の利用者報告は、段1の `68cef573a` が205件中201成功・4失敗。今回の変更後の結果ではない。
openingはready完了前も含む最初の可視描画を基準とし、続く4フレームまで窓外形を比較する。
最初の4件の寸法出力も維持する。段2で新たに出るopeningの変化は未実行のため未判定で、例外を追加していない。

`cases_stage2_early.rs`、`cases_stage2_late*.rs`、`cases_stage2_extra.rs` に残りの窓、
子の確認窓、理由のない進捗窓・通知・アニメーション書き出しを追加した。
`cases_preferences.rs` と同名ディレクトリはExplorerIntegrationを除く41ページ、
操作カスタマイズ、割当編集・ジェスチャ記録・復元・転送の子窓を扱う。
長いEXIF・メニュー・詳細設定はケースを分ける。ページ名はPreferencesPageのソースと照合する。
ソース上の登録はAppケース計283件 (段1の17件を含む)。環境設定関連は130件。
これは実行件数の記録ではなく、ケース参照とテスト識別子をソースから照合した数。

理由114件を103件Cases・10件NotWindow・1件Unavailableへ分類した。
PendingとMAX_PENDINGを削除し、Unavailableは件数でなく `{depth_export}` と照合する。
作成場所の `construction.rs` / `construction_sites.rs` は148組・172呼出しについて、
Window / Modal / ModalWindow / startup modalと共通確認ヘルパーの呼出元を
`(ファイル, 関数名)` で数える。コメント・文字列・テスト専用項目を除き、行番号はキーにしない。

スクロールの所属は段1の親の鎖・切り取り・実際の移動による判定を維持する。
製品の観測用フックは追加しない。切り取られた未分類の選択部品もchoices失敗にする。
宣言済みの押下先へ送った位置で静止・ホバーを検査する。
読むだけの長い一覧も下へ送る。仮想行は画面外ノードがないので、切り取られた中身の
表示済み子部品へAccessKitのScrollDownを送り、位置が止まった後で静止・ホバーを検査する。
送っている全区間で窓と外側を比較し、同じ相対位置の静止・ホバーは繰り返さない。
独立したScrollAreaのoffset・WindowのResponseと共通probeを突き合わせる自己テストも追加した。
ScrollDownが持つ既定の0.1秒アニメーションは、合成したその操作だけ、公開Ui APIでScrollIntoViewと同じ即時スクロールにする。
4フレームの待機を延ばしたり、途中の外側比較を省いたりしない。

初期状態から別の部品を無効にする選択は、下書き状態を分けて各部品を実際に押す。
一括エクスポートの更新日時保持と上書き、画像結合の全体比率と辺をそろえない配置を別ケースにした。
大きなページでは明示した部品を分割し、他の分割が担当する部品は理由つきSkipとする。
各ケースは新しいAppを使い、Appの使い回しや測定条件の削減はしない。

手作りのEXIF見出しはAccessKitのselectedが常にfalseで、文字だけが変わる。
probeの選択状態に解決済みの文字も含め、その実例の自己テストを追加した。幾何の判定は変えない。
焼き込みの累積チェックは、押したセルが点灯したままで後段セルだけが消える。
このセルだけはClickWitnessに変化する同じ行の部品名を明示し、次の描画でその状態変化を要求する。
押したセルの全フレームの位置判定は同じ。今回の修正で、成功した通常チェックも名前単位で1回だけ押し、自動往復は廃止した。
下書きの段階値とResponse矩形を別に確認する自己テストを追加した。
`Case.before_frame` はテスト専用wrapperから各UI passの直前に呼び、準備のフレーム番号・進捗時計を固定する。
raw input / logic / ui / outputは本物のAppへ委譲し、pass数や製品処理は変えない。

## 開けない範囲

| 対象 | 根拠と扱い |
| --- | --- |
| 理由 `depth_export` | `src/app/depth_export.rs::Operation` は全段階で `Arc<DepthRenderResources>` を必須保持。実GPUテクスチャが必要。理由一覧の唯一のUnavailable |
| loop animation 書き出し・リセット確認 | `src/ui_loop_anim.rs::Editing` はGPU資源を保持。`src/loop_anim/render.rs:242..257` の生成はDevice / QueueとTexture / Viewが必要。作成場所の除外理由。GPU不要のChooseDraft確認はケースあり |
| ExplorerIntegration | `preferences/pages.rs::draw_explorer_integration` は描くだけで実SendTo / レジストリ状態を取得する。ページを描かず一覧に理由を残す |
| AI failure通知の専用入力 | Appは `ai/failure_notice.rs:28..37` のprivateなprocess-global OnceLockを読む。製品offerは環境/GPU調査workerを開始する。安全に戻せるApp入力がなく、共有 `draw_notice` はprevious_run_noticeで検査する。専用入力の実App検査は除外理由に明記。製品に描画差替えフックを足さない |
| startup worker notice / snapshot fixture | `ui_dialogs/mod.rs::draw_startup_worker_notice` はsnapshot fixtureからだけ呼ばれる。archive / settings_restoreのfixture専用作成箇所も実App入口と区別して記録 |
| new_folder / rename、作業画面、メニュー | 段1のNotWindow分類を維持。実Windowsの窓を起動しない。flipbook / loop_animの作業画面と、その上の子窓は別に扱う |

## 未確認

コンパイル、全件実行、choicesの表示・押下実績、スクロール後の結果、新しい動きと量、
既知エントリのstale、nextest並列で1分以内という目安は統括側の実行待ち。
不具合が出たら製品修正や許容差の変更で通さず、その結果を引き継ぐ。

## 押さない部品と理由

個別の名前・種類・出現番号と監査箇所は各ケースのchoicesと英語コメントが正本。
未知の選択部品を役割だけで自動的にSkipへ入れる分類は設けない。

| 操作の組 | 押さない理由 |
| --- | --- |
| 実行・確定・適用・保存・削除・クリア・復元・書き出し | ファイル / DB / 設定保存や実workerを開始する。下書きだけを操作 |
| ファイル・フォルダ・画像・フォントの選択 | rfd / Windowsの窓、実ファイルの読込・列挙・コピーへ届く |
| アドオンの取得・削除、更新確認、AI送信、外部リンク | 通信、プロセス起動、環境調査、実ファイル操作へ届く |
| AI連携の許可範囲・公開情報のチェック | 選択すると即時に権限設定の保存workerを開始 (`agent_integration.rs`) |
| ボード管理の「常に手前」・開く・作成・削除 | 実際のネイティブサービスへコマンドを送る |
| ブラウザ連携の適用、ExplorerIntegrationへの移動 | レジストリ・実OS連携へ届く |
| コピー・コピーして閉じる | 実クリップボードを書き換える |
| テキスト等の挿入プリセット | 挿入と保存へ届く。描画だけで選択を示しAccessKit状態のない普通のボタンも押さない |
| Systemテーマ、閉じる・キャンセル | Systemは実OS状態を読む。残りは選択状態がなく、測定中の窓を閉じる |
| フォント選択 | draft変更後にpreview workerがフォントを読む。catalogとpreview keyを固定したページは描く |
| 別ページ・別分割の担当部品 | 専用ケースで押す。依存値はそのケース開始時に組み立てる。空のプリセット一覧は項目がない |

## 動きの候補 (コード読み・未実測)

中央のModalは高さがΔh増えると原則dy=-Δh/2。画面端の拘束で量は変わる。
以下を新しいKNOWN / ALLOWEDには追加していない。押下部品自体の移動と状態切替での窓の変化を区別する。

| 窓・操作 | 見込みとコード上の原因 |
| --- | --- |
| subfolder expansion・サイズ範囲 / 日付の日数・期間指定 | 段1の既知。2行で約-28pt、1行で約-14pt。中央Modalの条件欄が増える |
| file organize・対象一覧の開閉 | 段1の既知。約-14pt。中央Modalの本文が変わる |
| folder targets / metadata transfer・Counting / Running / 結果 | 段1の既知。説明・進捗・操作行の高さが違う。実測値は段1の表を維持 |
| 初回設定・ページ表示 / ビューワ選択 | 下位部品の有効化を変えるが、部品は描いたまま。行数を増やす分岐ではない。小画面のスクロール先も検査 |
| 設定取り込み・説明 / 進行 / 結果 | `preferences/transfer.rs:216, 269..320` の中央Modal。書き出し中の本文8行相当が、完了の文と閉じる行へ減る。固定状態の切替でdh約-100〜-200pt、dy約+50〜+100ptが粗い見込み (折返し・フォント次第、未実測)。正確には高さ差Δhに対し-Δh/2。実処理を始めるボタンは押さない |
| collections・名前 / 削除 / 取込確認 | 各中央Modalは別ID。検証文・取込結果の行数で高さが変わり得る。確定操作は押さない |
| edit bundle・確認 / 待機 / 実行、smart folder・走査 / 確認 | 本文とボタン構成が違う固定状態を別ケースで開く。異なる窓IDの切替を同じ押下部品の移動とは扱わない |
| 外部ツール・確認 / 準備 / materialize | 中央Modalの件数・ネットワーク警告・進捗文による高さ差。開始ボタンは押さず固定状態を描く |
| その他の破棄・削除・背景色・スクリプト・ループ構成確認 | 監査したchoicesに、押すと行数が変わる選択部品はない。確定ボタンは押さない。静止・ホバーは検査 |

EPUB変換・キャッシュ作成・ボード管理・TensorRT・clipboard・前回終了通知などは本文が変わるが、
通常の上端指定のWindow。中央Modalと混同せず、窓・部品・必要なphaseアンカーを共通規則で測る。

## 追加・拡張した cfg(test) の入口

以下は状態を組み立てるためだけの入口。時計・フレーム固定も既存状態の組立てで、観測用フックではない。
設定familyのRunningはJoinHandleが必要なので、Contextが保持するsenderの破棄で終わるI/Oのない受信待ちthreadを使う。
VLMは既存cfg(test)関数の可視性のみ拡張した。

<!-- constructor inventory -->
| ファイル | cfg(test) の入口 |
| --- | --- |
| `src/app/book_composition_editor.rs` | `dialog_stability_composition_editor` (L48), `dialog_stability_composition_confirmation` (L57) |
| `src/app/folder_manual_order.rs` | `dialog_stability_folder_order_reset` (L22) |
| `src/app/image_folder_zip_operation.rs` | `dialog_stability_image_folder_zip` (L16) |
| `src/app/mask_detect.rs` | `dialog_stability_mask_detect_progress` (L168) |
| `src/app/saved_group_actions.rs` | `dialog_stability_saved_group` (L79) |
| `src/app/sidecar_restore.rs` | `dialog_stability_fixture_hold` (L863) |
| `src/app/smart_folder.rs` | `dialog_stability_smart` (L148), `receiver` (L149) |
| `src/auto_tag_job.rs` | `dialog_stability_auto_tag_progress` (L1019), `dialog_stability_auto_tag_clock` (L1030) |
| `src/clipboard_capture/fetch.rs` | `dialog_stability_fixture` (L1155) |
| `src/edit_bundle_bulk.rs` | `dialog_stability_target` (L331), `dialog_stability_other` (L338), `dialog_stability_reset` (L367) |
| `src/external_tool.rs` | `dialog_stability_external` (L7327), `dialog_stability_hold_external_preparing` (L7369) |
| `src/remote_ipc/ui.rs` | `dialog_stability_remote_logout` (L225) |
| `src/settings_restore.rs` | `for_dialog_stability` (L249) |
| `src/ui_dialogs/agent_integration.rs` | `dialog_stability_agent_registration` (L1571), `dialog_stability_agent_main` (L1591) |
| `src/ui_dialogs/asr_addon.rs` | `dialog_stability_fixture` (L635) |
| `src/ui_dialogs/caption_job.rs` | `dialog_stability_caption_progress` (L1926), `dialog_stability_caption_clock` (L1937) |
| `src/ui_dialogs/clipboard_capture.rs` | `dialog_stability_clipboard` (L910) |
| `src/ui_dialogs/collections.rs` | `dialog_stability_collection` (L9982), `dialog_stability_collection_import` (L9999), `dialog_stability_collection_status` (L10006) |
| `src/ui_dialogs/cover_crop.rs` | `dialog_stability_fixture` (L110), `dialog_stability_fail` (L119) |
| `src/ui_dialogs/depth_addon.rs` | `dialog_stability_confirm` (L63) |
| `src/ui_dialogs/epub_batch_convert.rs` | `dialog_stability_running` (L36) |
| `src/ui_dialogs/epub_convert.rs` | `dialog_stability_confirm` (L94) |
| `src/ui_dialogs/export_batch.rs` | `dialog_stability_empty` (L731) |
| `src/ui_dialogs/image_combine.rs` | `dialog_stability_draft` (L202) |
| `src/ui_dialogs/image_combine/reopen.rs` | `dialog_stability_combine_reopen` (L62) |
| `src/ui_dialogs/mangajanai_addon.rs` | `dialog_stability_confirm` (L48) |
| `src/ui_dialogs/preferences.rs` | `for_dialog_stability` (L2613), `dialog_stability_group` (L2685), `dialog_stability_confirmation` (L2712) |
| `src/ui_dialogs/sana_colorize_addon.rs` | `dialog_stability_confirm` (L97) |
| `src/ui_dialogs/settings_restore.rs` | `dialog_stability_running` (L63), `for_dialog_stability` (L73) |
| `src/ui_dialogs/tagger_addon.rs` | `dialog_stability_fixture` (L1268) |
| `src/ui_dialogs/transcript_job.rs` | `dialog_stability_transcript_progress` (L1028) |
| `src/ui_dialogs/trt_install.rs` | `dialog_stability_fixture` (L737) |
| `src/ui_dialogs/user_upscale_models.rs` | `dialog_stability_user_model` (L58) |
| `src/ui_dialogs/vlm_addon.rs` | `set_confirmation_for_test` (L69) |
| `src/ui_flipbook.rs` | `dialog_stability_flipbook_export` (L1722) |
| `src/ui_loop_anim.rs` | `dialog_stability_loop_draft` (L40) |

## 変更ファイル

- `docs/dialog-stability-stage1-implementation.md`
- `docs/dialog-stability-stage2-implementation.md`
- `docs/dialog-stability-test-plan.md`
- `src/app/book_composition_editor.rs`
- `src/app/folder_manual_order.rs`
- `src/app/image_folder_zip_operation.rs`
- `src/app/mask_detect.rs`
- `src/app/saved_group_actions.rs`
- `src/app/sidecar_restore.rs`
- `src/app/smart_folder.rs`
- `src/app/tests/dialog_stability/cases_a.rs`
- `src/app/tests/dialog_stability/cases_b.rs`
- `src/app/tests/dialog_stability/cases_preferences.rs`
- `src/app/tests/dialog_stability/cases_preferences/assignments.rs`
- `src/app/tests/dialog_stability/cases_preferences/backend.rs`
- `src/app/tests/dialog_stability/cases_preferences/children.rs`
- `src/app/tests/dialog_stability/cases_preferences/controls.rs`
- `src/app/tests/dialog_stability/cases_preferences/operation.rs`
- `src/app/tests/dialog_stability/cases_preferences/operation_controls.rs`
- `src/app/tests/dialog_stability/cases_preferences/partition.rs`
- `src/app/tests/dialog_stability/cases_preferences/structured.rs`
- `src/app/tests/dialog_stability/cases_stage2_early.rs`
- `src/app/tests/dialog_stability/cases_stage2_extra.rs`
- `src/app/tests/dialog_stability/cases_stage2_late.rs`
- `src/app/tests/dialog_stability/cases_stage2_late_animation.rs`
- `src/app/tests/dialog_stability/cases_stage2_late_export.rs`
- `src/app/tests/dialog_stability/cases_stage2_late_more.rs`
- `src/app/tests/dialog_stability/cases_stage2_late_remaining.rs`
- `src/app/tests/dialog_stability/cases_stage2_late_viewer.rs`
- `src/app/tests/dialog_stability/construction.rs`
- `src/app/tests/dialog_stability/construction_sites.rs`
- `src/app/tests/dialog_stability/inventory.rs`
- `src/app/tests/dialog_stability/mod.rs`
- `src/app/tests/dialog_stability/probe.rs`
- `src/app/tests/dialog_stability/selftest_identity.rs`
- `src/app/tests/dialog_stability/selftest_stage2.rs`
- `src/app/tests/typing/inventory.rs`
- `src/app/tests/typing/mod.rs`
- `src/auto_tag_job.rs`
- `src/clipboard_capture/fetch.rs`
- `src/edit_bundle_bulk.rs`
- `src/external_tool.rs`
- `src/remote_ipc/ui.rs`
- `src/settings_restore.rs`
- `src/ui_dialogs/agent_integration.rs`
- `src/ui_dialogs/asr_addon.rs`
- `src/ui_dialogs/caption_job.rs`
- `src/ui_dialogs/clipboard_capture.rs`
- `src/ui_dialogs/collections.rs`
- `src/ui_dialogs/cover_crop.rs`
- `src/ui_dialogs/depth_addon.rs`
- `src/ui_dialogs/epub_batch_convert.rs`
- `src/ui_dialogs/epub_convert.rs`
- `src/ui_dialogs/export_batch.rs`
- `src/ui_dialogs/image_combine.rs`
- `src/ui_dialogs/image_combine/reopen.rs`
- `src/ui_dialogs/mangajanai_addon.rs`
- `src/ui_dialogs/preferences.rs`
- `src/ui_dialogs/sana_colorize_addon.rs`
- `src/ui_dialogs/settings_restore.rs`
- `src/ui_dialogs/tagger_addon.rs`
- `src/ui_dialogs/transcript_job.rs`
- `src/ui_dialogs/trt_install.rs`
- `src/ui_dialogs/user_upscale_models.rs`
- `src/ui_dialogs/vlm_addon.rs`
- `src/ui_flipbook.rs`
- `src/ui_loop_anim.rs`
