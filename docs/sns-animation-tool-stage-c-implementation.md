# §1.1094 段 C の実装と引継ぎ (2026-12-16 更新)

正本は [ループアニメーション設計](sns-animation-tool-plan.md) §6.1・§10.1・§13・§14・§17。
C1は段Bのコミット `315ea0757` を基点とした共通化。統括が `6f89d3222` としてコミットし、関連637件成功を報告した。
C2は統括が `b77d1b272` としてコミットし、関連1580件の成功を報告した。最後のfixtureのreadonly接続をwriteへ直したのは統括で、製品コードの変更ではない。
以下のC3はその後の未コミット差分で、型検査・テスト・確認用ビルドは統括の実行待ち。
実装担当はcargo・製品起動・コミット・ブランチ切替を実行していない。
C2の統括側のテスト結果と、その後の修正は下のテスト節に記録する。C3の追加テストは未実行。実装担当によるテスト実行や実機確認の記録ではない。

## C1 変更ファイル

- 共通部品: `src/export_material.rs`（新規）、`src/anim_export.rs`（新規）、`src/lib.rs`
- 素材準備・認証: `src/image_combine/worker.rs`、`src/image_combine/worker/image_combine_tests.rs`、`src/ui_dialogs/image_combine/resolver.rs`
- エンコード: `src/flipbook/export_model.rs`、`src/flipbook/export_worker.rs`
- 型付きjob: `src/depth_export.rs`、`src/depth_export/tests.rs`
- 文書: `docs/architecture-overview.md`、`docs/async-architecture.md`、`docs/image-combine-plan.md`、`docs/flipbook-995-plan.md`、`docs/depth-parallax-plan.md`、`docs/sns-animation-tool-plan.md`、本記録（新規）

## C1 の関数と置き換え先

| 共通の関数・型 | 既存の呼び出し元と責務 |
| --- | --- |
| `export_material::prepare_export_material` | `image_combine::worker::Worker::run` のPrepare。PDF注釈準備を先に行い、その後に素材loaderを呼ぶ。workerの既存の注入境界を保ち、同じ受理済みsnapshotを保存時にも使う |
| `export_material::prepare_pdf_annotation_space` / `pdf_analyzer` | 元の `Worker::prepare_pdf_comic_snapshot` とPDF analyzer。注釈なし・記録済み寸法・非PDFは解析せず、解析できたrasterの基準寸法だけをsnapshotへ補完する。ベクターPDFで基準不明なら従来の文言で失敗 |
| `export_material::ExportMaterializer::{new, load}` | 結合workerの素材loader。RAW材料とAI着色export leaseを所有し、取消・出力許可・4096上限decode・保存済み編集の合成を元と同じ順で行う。`PreparedMaterial` はpremultipliedの `BookCompositeResult` と処理時間を返し、結合用のRGBA変換は呼び出し元に残す |
| `App::image_combine_item_for_source_with_credentials` | resolverのmounted/absent両経路でPDF認証の取得方法を受け取る。既存の入口は `image_combine_pdf_password` を渡し、DPAPIを含む取得方針と取得位置を変えない。未解決にする呼び出し側は `\|_, _\| None` を渡せる |
| `anim_export::encode_with_workers` / `ordered_decode` / `check_cancel` | 元の `flipbook::export_worker` の共通部分。ステップ→RGBAと並行数を受け、MP4/GIFとRename/Skip/Replaceを処理する。パラパラ再生の `ExportPlan` は薄いadapterで `FrameEncodingPlan` に変換 |
| `anim_export::ExportFormat` | 従来のMP4/GIFの列挙型をそのまま移し、`flipbook::export_model` から再公開。serde表現・ラベル・拡張子は同じ |
| `DepthExportWorkers::spawn_typed<T>` / `DepthExportJob<T>` / `DepthExportEvent<T>` | 既存のworker登録と1本の進捗/終端channelを共用。`spawn` / `spawn_publishing` は既定型 `DepthExportSummary` を返すadapterで、公開後のサイズ取得もworker内。retireはcancelのみ、process ownerがlock外でjoinする |

素材準備の注入可能なloaderとPDF analyzerは既存のworkerテスト境界を移したもの。
Appや新しいC2の状態を共通部品へ持ち込まない。保存済み編集のsnapshotを捕捉する既存UIと、
素材をdecode/合成するworkerの分担を維持する。

## 挙動不変の根拠と検証対象

| 対象 | コードの照合とテスト |
| --- | --- |
| 素材1件の画素 | 新規 `image_combine_shared_material_preparation_matches_original_decode_compose_chain`。透過PNGとZIP内PNGに回転・明るさ・コントラストを含むsnapshotを適用し、切り出し前のdecode→composeの呼び出し列と、premultiplied画素・RGBA変換・寸法・AI結果情報を完全比較。受理済みsnapshotの再読込と取消も検査 |
| PDF注釈とsnapshotの再利用 | 既存 `image_combine_worker_completes_pdf_native_annotation_space_once_and_reuses_snapshot` などを維持。解析回数・解析失敗・ベクターPDFの基準不明・同一snapshotの参照を検査。直接呼ぶ2か所は移動後の関数名へ追従し、期待は変更しない |
| PDF認証方針 | 新規 `image_combine_pdf_credentials_are_injected_for_mounted_and_absent_sources`。両経路でコールバックを1回だけ呼び、未解決/注入値をそのまま渡す。通常の入口のsession passwordも検査。既存の保存済みpassword・別PDFのsession passwordの回帰は維持 |
| MP4/GIF・公開方針 | 新規 `anim_export_generic_mp4_gif_keep_frames_timing_and_publication_policies`。共通入口から両形式のRename/Skip/Replace、進捗、読込回数、出力のコマ数・寸法・タイミング、一時ファイルの残存なしを検査。既存のパラパラ再生のroundtrip・競合時公開・AI・失敗/取消・子worker joinの期待はそのまま |
| 3D写真の結果 | 既存 `depth_export_finished_reports_published_file_size_or_omits_unavailable_metadata` / `depth_export_publishing_summary_uses_actual_path_and_omits_skipped_size` を維持。成功・欠落metadata・skip時のsummaryは同じ |
| 型付き結果と終了owner | 新規 `depth_export_typed_job_preserves_progress_result_and_failure_on_one_channel` / `depth_export_typed_job_uses_process_cancel_and_join_owner`。型付き成功・取消・失敗を進捗の後に同じchannelで受信し、共通ownerのretire・cancel・join・受付停止とworker保持資源の解放を検査 |

パラパラ再生の時間・順序は従来の `ExportPlan` が決定する。MP4のcopiesとfps、GIFの固定遅延、
無限ループ、8ステップの受付上限は同じ。並行数は呼び出し側へ移し、通常は利用可能CPU数の上限4、
AI時は1のまま。スレッド名と失敗文言も維持した。
3D写真の描画・エンコーダ・UIは変更せず、型付き入口の成功値を既定summaryに包む処理だけをadapterへ移した。

## 範囲と設計の照合

- 設計と異なる規則は追加していない。元のworkerにある関数・責務・呼び出し順を基準に移動した。
- 書き出しWindow・保存先・ファイル名UIはパラパラ再生のsessionと結び付くため、C1では切り出さずC2で判断する（今回の指示で許された繰越）。見た目とsnapshotは変更しない。
- 結合の素材準備はworker上のまま。resolverの既存認証方針を差し替え可能にしただけで、UIに同期I/Oを追加しない。
- detached viewerの述語・viewport経路・IPC・永続化の形には触れない。
- 稀な失敗の再試行・復旧状態・新しいjoin所有者を追加しない。

## 統括へ渡す検証

実装担当はcargoを実行しない。関連テストのfilter:

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(image_combine) | test(flipbook) | test(depth_export) | test(anim_export)'
```

既存の画像結合・パラパラ再生・3D写真のテストとUI snapshotもこの範囲で照合する。
直接rustfmtで整形し、変更したRustファイルの `rustfmt --check` と `git diff --check` は通過した。
順序付きdecode・エンコード/公開・resolver・素材準備の本体を基点と機械的に比較し、
型名・引数・呼び出し側へ移した並行数/固定GIF遅延以外に差がないことも照合した。
型検査・テスト・確認用ビルドは未実行で、統括が担当する。


## C2: 保存・自動保存・開く流れ・リセット・鍵の移行

C2の実装差分。統括が関連1580件成功とコミット `b77d1b272` を報告した。実装担当は実行していない。
C3の書き出し・出力から開く入口・索引は今回の範囲に含めない。

### snapshotの同期読み込みについての確認

snapshot の同期読み込みは §1.177 の既知の制限（利用者決定で別件）。開くときの1件だけで、悪化させない。
正本§13とimage-combine-planの既知の制限に従い、一覧は `batch_export_item_for_target`、一覧外は
`image_combine_item_for_source_with_credentials` へ未解決の認証取得方針を渡し、UIで1回捕捉する。
前回の「§13との食い違い」という報告は誤りだった。UIのメモリ捕捉と既存DB読み込みを分ける共通化は作らない。
縦横比の不一致で「捨てて新しく始める」を選んでも、最初のsnapshotを再利用し、同期読み込みを増やさない。
新しい `loop_animation.db` のI/OとPDFパスワードの復号はworkerだけで行う。

対象は2026-12-16時点のC2指示書と正本§5.1/5.3/5.4/6.1/11.1/11.2/11.5/11.6/13/14/16。
実装担当はcargo・製品起動・コミット・ブランチ切替を実行していない。以下のテストはすべて実行待ち。

### C2の変更ファイル

33ファイル（Rust 29、文書4）。

- `src/loop_anim/autosave.rs`
- `src/loop_anim/draft_writer.rs`
- `src/loop_anim/draft_writer/tests.rs`
- `src/loop_anim/store.rs`
- `src/rename_key_migration/loop_anim_tests.rs`
- `src/ui_loop_anim/c2_tests.rs`
- `src/ui_loop_anim/opening.rs`
- `docs/architecture-overview.md`
- `docs/async-architecture.md`
- `docs/sns-animation-tool-plan.md`
- `src/app.rs`
- `src/app/content_identity_detection.rs`
- `src/app/content_identity_restore.rs`
- `src/books.rs`
- `src/canonical_image_loader.rs`
- `src/content_identity/restore.rs`
- `src/export_material.rs`
- `src/lib.rs`
- `src/loop_anim/history.rs`
- `src/loop_anim/mod.rs`
- `src/loop_anim/model.rs`
- `src/loop_anim/source.rs`
- `src/metadata_cleanup.rs`
- `src/metadata_transfer.rs`
- `src/pdf_passwords.rs`
- `src/rename_key_migration.rs`
- `src/ui_dialogs/image_combine.rs`
- `src/ui_dialogs/image_combine/resolver.rs`
- `src/ui_loop_anim.rs`
- `src/ui_loop_anim/canvas_tests.rs`
- `src/ui_loop_anim/lifecycle_tests.rs`
- `src/ui_loop_anim/tests.rs`
- `docs/sns-animation-tool-stage-c-implementation.md`

### 持ち主と設計の照合

- `loop_anim::store`: data_dirの `loop_animation.db` にdraftとrecipeの2表。combineと同じreadonly/create分離・busy_timeout・正規化。移行は作らない。recipeは既存のv検査付き入口、draftも段Aの検査付き入口のみを通す。draftにはsourceを含めず、`source:null` もpreflightで拒否する。
- `LoopAnimDraftWriter`: Appがclient、run_native外のprocess ownerがthreadを保持する。Save/Delete/Readは1つのqueue。同じ鍵の待ちSave/Deleteを置換し、Readは待ち内容を保存形へ量子化して同じ検査を通す。先行Saveの終端前に受けたReadはその待ち内容を保持し、待ち中の置換にも追従する。実行中と待ちのどちらもbusy。UIのclose/on_exit/Dropはenqueueだけで、外側がdrainしてjoinする。
- 保存失敗はログとセッションごとの通知印で1回。新しい編集以外の自動再試行はしない。writerはROOTへrepaintを送り、toolを閉じた後もApp-global pollが通知を受け取る。DB I/O失敗はログ・通知で閉じ、JSONの検査外れだけをChooseDraftへ送る。
- `LoopAnimAutosave`: 採用時だけ作る。writtenは受付済みrevisionで始め、確定した変更から1.5秒（続く編集で延長）、または全close理由で即時enqueue。stroke/つまみの途中は渡さず、closeでは先に確定する。期限のROOT repaintも予約する。basisの置換だけではrevisionを増やさない。
- `Reading`: writer経由のdraft読取と、workerの素材metadata・absent-source準備（一覧項目の補正は既存batch snapshotから取るため、追加のadjustment.db読取をしない）。leaseなし。検査外れはChooseDraft、素材の欠落とI/O失敗はLoadFailed。ChooseDraftの「やめる」/×/Escは無保存で閉じ、捨てる選択もまだ保存しない。
- `Loading`: UI受付時にleaseを取り、一覧項目はbatch target（その中の既存の鍵による引き直しを使い、一覧外へ黙って切り替えない）、一覧に無い場合はresolverの未解決認証方針でsnapshotを捕捉する。snapshotは開くとき1回だけ捕捉し、明示的な捨て直しでも再利用する。PDF認証はsnapshotだけを渡してworkerがresolveする。C1の共通注釈準備→許可→decode→composeを通る。アニメ判定はcanonicalの既存probeを既読ZIP bytes/ファイルに適用し、画像を二度decodeしない。結合の従来loaderは判定なしの経路のまま。PDFの背景優先度は段B同様HighNormal。
- 保存work_sizeを固定して縮小し、現在の合成サイズと保存work_sizeの縦横比を整数の積で比較する（ちょうど1%を含む）。違えばChooseDraft。採用時にbasisを更新し、変化を知らせる。通常はwritten==revision、明示的に捨てた後の採用だけrevisionを1進める。C3由来の採用はまだ作らない。
- `ConfirmReset`: ×/Esc/キャンセルはEditingへ戻す。stroke中はUIもhandlerも拒否。確認後は同じsource/work_size/basisの空文書を1手にする。直前のreset entryだけ通常50手/512MiBの計数・trimから除外し、Undo/Redoをまたいでも印を保つ。次のresetで前の印を外す。CPU上限の追加分を正本§8へ記録した。
- 描画・入力の失敗では、採用済み文書をLoading::Failedに差し替えて先に捨てない。エラーをAppへ返し、唯一のcloseがstroke/つまみの確定→job取消→自動保存enqueue→closeを実行する。Remoteでは従来tailがReading/素材/推論/派生の終端を受け取る。draft actorの命令はprocess ownerが別に書き切る。
- recipeのCRUD以外のC3の型・入口・書き出し・索引読込・置き換えは追加しない。`loop_anim_index_stale` はrecipe行が変わったときに立ててAppが受けるまで。draftだけの変更で出力索引は失効させない。

### combine.db / combine_index_stale の出現箇所の対応

コード上の全出現ファイルを列挙した。各ファイル内の同じ役割の複数出現はまとめる。

| 既存箇所 | recipeの対応 | draftの対応・理由 |
| --- | --- | --- |
| `image_combine/store.rs` のopen/metadata/SQL/index | `loop_anim/store.rs` に検査付きCRUD。indexはC3へ繰越 | 同じDBにsource_key/docの表、sourceなしのchecked JSON。indexなし |
| `rename_key_migration.rs` のSTORES | output_key、KeepDrive、Follow、book copy/content identity copy/orphan cleanupをcombineと同じ設定 | source_key。comic等のページ記録と同じ設定。ZIP/PDF本体変更でページ鍵も移す。JSON内パスの書換不要 |
| 同ファイルのeffects field/初期値/record/getter/merge | loop_anim_index_staleを追加、recipeの変更行数>0で立てる | 出力の索引に無関係なのでdraftだけでは立てない |
| `app/content_identity_detection.rs` のeffects受取 | Appの失効印へ反映。C3でindexが消費する | draftは上の同じeffectsを通るが出力索引には影響なし |
| `app/content_identity_restore.rs` のrestore終端受取 | 同じ失効印へ反映。終端channelから受ける回帰を追加 | 復元自体はページ記録として同じSTORESを使う |
| `content_identity/restore.rs` のcopyとDB-open数のテスト | 共通STORES経由でコピー | 同左。対象descriptorが33→35、DB-open数41→43へ増える定数だけ追従（候補数に比例しない検査は維持） |
| `metadata_cleanup.rs` の列挙・削除・DB表示名 | 共通STORESで孤児行を整理、表示名を追加、recipe失効を受ける | ページ記録と同じく整理。実DBのscan/deleteで両行の除去を検査 |
| `metadata_transfer.rs` の明示的除外のテスト | combine同様、export/import/再importに含めない | 同じく対象外。汎用の静止画編集sidecarとは別のツール文書として中央に残す。設定の持ち運び・自動sidecarへも入れない。追加回帰で既存宛先の両行も保護する |
| `rename_key_migration/image_combine_tests.rs` | 既存期待を維持し、`loop_anim_tests.rs` に対応を追加 | file/ZIP/PDFのsource鍵とpurge・copy・effectsを追加。登録数は36→38、復元対象数33→35へ追従 |
| `image_combine/store/image_combine_tests.rs` のSQL/復元/索引 | 既存テストは維持。loop storeの検査・upsert・失敗時保護を別に追加。索引はC3 | checked draft/source欠落の同等テストを追加 |
| `image_combine/worker/image_combine_tests.rs` の「書かれない」検査 | combine専用の失敗・取消の検査なので変更しない | C2で未採用/未変更/LoadFailedが書かないテストを追加 |
| `ui_dialogs/image_combine/resolver.rs` のfixture SQL | combineの既存テスト/SQLは変更しない。snapshot helperの可視性だけ共有 | C2は認証Noneを渡す既存方針を利用し、DB準備はReading workerで読む |
| `ui_dialogs/image_combine/image_combine_reopen_tests.rs` のindex fixture | combineのUIであり変更しない。対応する出力から開くUIはC3 | draftの開く流れは今回のReading/ChooseDraft/Loading/Editingの回帰へ |
| 設計/architecture/async/README内のcombine記述 | combineの仕様・過去の記録は維持し、本書・正本§25・architecture・asyncへC2の対応を追記 | central-onlyの別ツール文書であることとページ鍵の扱いを上記に明記 |

### ファイル変更入口と書き手の順序のたどり

| 操作 | 呼び出し関係と結果 |
| --- | --- |
| UIの削除（右クリック・キーからの確認） | `context_menu::request_delete_confirm` → `show_delete_confirm_dialog`（確認を省く分岐も同じ）→ `start_delete_files` → `start_delete_files_with` → `admit_rename_migration_source_change` → delete worker。新busy拒否はworker生成・viewer解放・purgeより前 |
| UIの単体改名 | `request_grid_rename_dialog` / context menuの `request_rename_dialog` → `start_rename_item_after_confirmation` → 同じadmit → Shell worker。完了後の `spawn_rename_key_migration[_with_converted_archives]` → queue → `try_start_next_rename_migration` → `rename_migration_writers_busy` も同じwriterを見る |
| 本の改名・削除・移動・構造操作 | `start_book_rename` / `start_book_delete` / `book_structural_op` / `book_append_undo` も同じadmitを通る。移行実行・append followupは既存のbusy判定を共有 |
| metadata cleanup / transfer | 既存の `metadata_cleanup_can_start` / `metadata_transfer_writers_busy_for_sidecar_restore` が `rename_migration_writers_busy` を読むため、追加条件を別経路に複製しない |
| Remote | 現行 `crates/remote-ipc/src/lib.rs::RemoteWriteRequest` と `remote_ipc/ui.rs` のdispatchには実ファイルの改名/削除が無い。collection等の削除は別のメタ情報操作。存在しないファイル変更入口を追加せず、Remote削除のテストは対象外とする。IPCの版は変更しない |
| Remoteの取得によるclose | 既存 `remote_ipc/ui.rs` → `close_loop_anim(RemoteAcquired)` のまま。Source/Readingの取消とtail、採用済みdocの最終enqueueは共通closeが行う |

STORES由来のコピーは宛先優先を維持する。draftのJSONには旧sourceのパスが入らず、recipe中のsourceは引き継がない。
書き手busyの拒否は実際のpending/activeにだけ反応し、開き直し自体は止めない（Readが待ち内容を優先する）。

### C2追加テストと検証状況

28件、うちGPUを使うもの5件。統括の初回関連テストは1580件中1573件成功・7件失敗（報告値）。以下の修正と最後のreadonly fixture修正後、統括が1580件すべて成功を報告した。

- `src/loop_anim/autosave.rs::loop_anim_autosave_deadline_extends_and_unchanged_close_never_writes`
- `src/loop_anim/draft_writer/tests.rs::loop_anim_draft_writer_coalesces_mutations_and_read_sees_pending_before_disk`
- `src/loop_anim/draft_writer/tests.rs::loop_anim_draft_writer_read_retains_pending_save_even_when_that_write_fails`
- `src/loop_anim/draft_writer/tests.rs::loop_anim_draft_writer_pending_delete_wins_and_join_drains_all_keys`
- `src/loop_anim/draft_writer/tests.rs::loop_anim_draft_writer_logs_each_failure_and_notifies_once_per_session`
- `src/loop_anim/draft_writer/tests.rs::loop_anim_draft_writer_reports_busy_during_sqlite_execution`
- `src/loop_anim/store.rs::loop_anim_store_uses_checked_draft_and_recipe_boundaries_without_source_in_draft`
- `src/loop_anim/store.rs::loop_anim_store_failed_validation_preserves_the_previous_row`
- `src/rename_key_migration/loop_anim_tests.rs::loop_anim_stores_follow_file_archive_page_rename_purge_copy_and_effects`
- `src/ui_loop_anim/c2_tests.rs::c2_pending_draft_writer_refuses_delete_and_rename_before_any_worker`
- `src/ui_loop_anim/c2_tests.rs::c2_reading_and_choose_draft_close_all_reasons_without_autosave_or_ai_lease`
- `src/ui_loop_anim/c2_tests.rs::c2_draft_json_rejects_source_even_null_and_rejects_preflight_limits`
- `src/ui_loop_anim/c2_tests.rs::c2_reading_and_choose_draft_follow_root_close_and_tray_policy`
- `src/ui_loop_anim/c2_tests.rs::c2_corrupt_draft_esc_preserves_row_and_missing_material_never_adopts`
- `src/ui_loop_anim/c2_tests.rs::c2_database_read_failure_closes_instead_of_offering_discard`
- `src/ui_loop_anim/c2_tests.rs::c2_aspect_comparison_includes_exact_one_percent_boundary`
- `src/ui_loop_anim/c2_tests.rs::c2_absent_source_uses_the_shared_resolver_then_materializes_on_worker`
- `src/ui_loop_anim/c2_tests.rs::c2_actual_open_adopts_draft_fixed_size_updates_basis_without_rewriting_unchanged_work` **GPU**
- `src/ui_loop_anim/c2_tests.rs::c2_bad_aspect_requires_choose_draft_and_discard_is_saved_only_after_adoption` **GPU**
- `src/ui_loop_anim/c2_tests.rs::c2_reset_confirmation_cancel_and_undo_preserve_autosave_contract` **GPU**
- `src/ui_loop_anim/c2_tests.rs::c2_fresh_open_and_loading_failure_do_not_create_or_replace_drafts` **GPU**
- `src/ui_loop_anim/c2_tests.rs::c2_every_adopted_close_flushes_committed_stroke_and_reset_state` **GPU**
- `src/app/content_identity_restore.rs::loop_anim_restore_completion_marks_index_stale_without_starting_ledger_reload`
- `src/loop_anim/history.rs::latest_reset_survives_step_and_byte_caps_and_moves_through_undo_redo`
- `src/loop_anim/source.rs::source_worker_materializes_saved_edit_snapshot_and_rejects_file_and_zip_animation`
- `src/loop_anim/source.rs::pdf_material_preparation_resolves_credentials_on_worker_and_preserves_annotation_space`
- `src/metadata_cleanup.rs::loop_animation_orphan_cleanup_removes_draft_and_recipe_and_marks_output_index`
- `src/metadata_transfer.rs::loop_animation_drafts_and_recipes_are_excluded_from_metadata_transfer`

GPUの5件はいずれも `ui_loop_anim::c2_tests::gpu_tests::` 配下。nextestのgpu組へ統括が登録する。
PDFの単体テストは描画の提出だけを既存hookで置換し、実際の素材準備・注釈座標・resolveの実行threadを検査する。
暗号化PDFファイルや実機操作による統合確認は実行していない。既存の補正・結合・パラパラ再生・3D写真の期待値は変更しない。
ConfirmResetのEscは本番のキー処理、Reading/ChooseDraftのトレイ・終了は既存のroot受付を通して検査する。
履歴/phaseのfixtureは型の追加に追従し、STORESに由来する件数定数と明示登録集合は追加した2表に追従した。

#### 初回関連テストの失敗7件への対応（2026-12-16）

| 失敗したテスト | 原因と修正 |
| --- | --- |
| `loop_anim::store::tests::loop_anim_store_uses_checked_draft_and_recipe_boundaries_without_source_in_draft`、`metadata_cleanup::tests::loop_animation_orphan_cleanup_removes_draft_and_recipe_and_marks_output_index`、`metadata_transfer::tests::loop_animation_drafts_and_recipes_are_excluded_from_metadata_transfer`、`rename_key_migration::loop_anim_tests::loop_anim_stores_follow_file_archive_page_rename_purge_copy_and_effects` | 8×8の作業画像に固定の書き出し既定値を使ったfixtureが無効だった。共通の `store::test_recipe(doc)` を追加し、既存の `LoopAnimExportOptions::for_document` でMP4・元の縦横比に合う長辺と繰り返しを選ぶ。検査・比較・保存結果の期待は緩めない |
| `content_identity::restore::tests::production_store_prefix_plans_use_binary_leading_indexes`、`migrated_production_store_prefix_plans_use_binary_leading_indexes` | productionスキーマ初期化fixtureに新DBの登録がなく、検査側の `Connection::open` が空DBを作っていた。`store::initialize_database_at`（test専用）で実際の `SCHEMA` を生成し、共通の `create_production_store_schemas` に登録。両表の `TEXT PRIMARY KEY` はcombineと同じBINARY先頭索引を既に生成する。重複索引・移行・検査の除外は加えない |
| `rename_key_migration::tests::book_store_policies_and_copy_kinds_are_explicit` | `copies_with_book_page` の宣言を網羅する明示の期待集合が未更新だった。draftはページごとの記録としてsource_keyを追従し、ZIP/PDF本体の改名でもページ鍵を移す。recipeはcombine_recipesと同じくコピー先の出力鍵に構成を残す。既存STORESのFollow/copy宣言が正しいため、期待集合へ両表を追加し、STORESの方針は変えない |

変更は `src/loop_anim/store.rs`、`src/content_identity/restore.rs`、`src/metadata_cleanup.rs`、
`src/metadata_transfer.rs`、`src/rename_key_migration.rs`、`src/rename_key_migration/loop_anim_tests.rs` と本記録。
追加テスト数・GPU登録の変更は無く、既存7件の準備・登録を直した。
Pythonのメモリ内SQLiteで実際のSCHEMAを読み、新規生成と再open相当の両方について、両表のBINARY先頭索引と
既存検査と同じ2種類の前置き検索のSEARCH/INDEX計画を確認した。これはRustテストの実行結果ではない。
修正したRust 6ファイルの直接rustfmtと `git diff --check` を行い、cargo・製品起動・コミット・ブランチ切替は実行していない。

修正7件とstoreの再確認用filter:

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(loop_anim::store::tests) | test(loop_anim_stores_follow) | test(loop_animation_orphan) | test(loop_animation_drafts_and_recipes) | test(production_store_prefix_plans_use_binary_leading_indexes) | test(book_store_policies_and_copy_kinds_are_explicit)'
```

### C2検証の引継ぎ

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(loop_anim) | test(image_combine) | test(flipbook) | test(depth_export) | test(rename) | test(delete) | test(content_identity) | test(metadata_cleanup) | test(metadata_transfer) | test(pdf_passwords) | test(canonical_image_loader) | test(export_material) | test(books::)'
```

共有AppとSTORESを変更したため、関連通過後のlib全件ゲートは統括側で実行する。
変更Rust 29ファイルの直接 `rustfmt --check`、`git diff --check`、`python scripts/check_ui_glyphs.py` は通過した。
実装担当はcargoによる型検査・テスト・確認用ビルドを実行していない。製品の起動・コミット・ブランチ切替も実行していない。


## C3: 書き出し・出力構成・索引・開き直し・置き換え

基点はC2の `b77d1b272`。製品の実行、cargo、コミット、ブランチ切替、PNGの生成は実施していない。
C3のテストはすべて統括の実行待ち。書き出しと索引を接続し、C1/C2の保留を今回で解消する。

### C3の変更ファイル

33ファイル（Rust 26、文書7）。

- `docs/architecture-overview.md`
- `docs/async-architecture.md`
- `docs/key-customization-impl-plan.md`
- `docs/keymap-spec.md`
- `docs/sns-animation-tool-plan.md`
- `docs/sns-animation-tool-stage-c-implementation.md`
- `docs/ui-snapshot-policy.md`
- `src/anim_export_ui.rs`
- `src/app.rs`
- `src/context_menu_model.rs`
- `src/depth_export.rs`
- `src/flipbook/export_model.rs`
- `src/lib.rs`
- `src/loop_anim/export.rs`
- `src/loop_anim/export/tests.rs`
- `src/loop_anim/mod.rs`
- `src/loop_anim/render.rs`
- `src/loop_anim/store.rs`
- `src/loop_anim/store/index_tests.rs`
- `src/ui_dialogs/context_menu.rs`
- `src/ui_dialogs/image_combine/resolver.rs`
- `src/ui_flipbook/export/destination_ui.rs`
- `src/ui_loop_anim.rs`
- `src/ui_loop_anim/c2_tests.rs`
- `src/ui_loop_anim/canvas_tests.rs`
- `src/ui_loop_anim/export_dialog.rs`
- `src/ui_loop_anim/export_dialog/tests.rs`
- `src/ui_loop_anim/export_tests.rs`
- `src/ui_loop_anim/exporting.rs`
- `src/ui_loop_anim/lifecycle_tests.rs`
- `src/ui_loop_anim/opening.rs`
- `src/ui_loop_anim/reopen_tests.rs`
- `src/ui_loop_anim/tests.rs`

### 書き出しWindowの切り出し範囲と理由

| 部分 | 実装と理由 |
| --- | --- |
| 保存先・サブフォルダ・ファイル名・同名の扱い | `anim_export_ui::{Destination,Naming,SourceNaming,FieldIds,draw_naming}`。純粋なパス/文字列操作とwidgetだけを移す。flipbookは既存options/metadataを投影して書き戻し、scopeやwidgetを増やさない |
| 文字欄のIDと初期選択 | IDは呼び出し元が渡す。flipbookのID/描画順序は同じで、初期選択の引数はNone。loopの新Windowだけ既定名をIME helperで一度全選択する |
| 警告 | `anim_export_ui::warnings`へ既存の長さ/コマ数/寸法/bytesの閾値・文言・順序を移し、flipbook固有のshuffle警告は末尾に残す。浮動小数の引数を変換せず、従来の値を渡す |
| Window全体・進捗・完了 | 既存flipbookは専用session/plan/playbackに依存するため移さない。loopは新しい `export_dialog::Dialog` とExporting/ExportDoneを持つ。固定操作行と本文ScrollAreaを分離し、default_posとviewportの制約を使う |
| 更新日時とフォルダ選択 | date/timeのmetadataは既存命名関数を使うworkerだけが読む。OSのフォルダ選択は既存flipbookと同様にApp側へ戻す。新ストア・metadata・PDF復号をWindowへ持ち込まない |
| 縦横比とカメラ | 既存操作行だけで比とcamera枠を合わせ、Windowは現在の比を表示する。別の編集コピーで比だけ変えてcameraを無効にする組み合わせを作らない |

共有前のdestination UIのbodyを型/引数/IDの置換を正規化して照合し、widgetの順序と既存のIDを維持した。
警告の条件式・閾値・文言の照合も行った。これは実行による画像比較ではない。
既存flipbook/3D写真のテスト期待値とPNGは変更していない。実際のPNGに差が出れば更新せず統括へ報告する。

### C3の持ち主と設計の照合

| 正本・範囲 | 接続と判断 |
| --- | --- |
| §5.5・§10.3の受付 | `Editing::can_export`はstroke/保留パラメータ無し、worker idle、applied revision一致、target未載せ無しを確認。Windowへ入ると再生を止め、編集の入力を渡さない |
| workerと時間 | `loop_anim::export::start`は既存DepthExportWorkersの型付き入口を使う。frozen doc/gpuとUI受付のleaseを渡す。MP4はN×repeatsステップをindex%Nで描き、copies=1。GIFは1ループと固定delay。共通encoderの並行数は1、flipbookの4は変更しない |
| 公開と構成 | encoderのbefore_publishの後に公開した実際のpathでrecipe upsert。SkipはGPU/保存を行わず既存行を保つ。公開後の取消でSaved/Failedの結果を捨てない。失敗で既存行を削除しない |
| 結果と通知 | `App::apply_loop_anim_export_outcome`を通常/close/tailから共有。Savedのeffectsだけを既存失効受取へ渡す。recipe失敗とSkipは正本の文言。取消/失敗はEditing、公開はファイル名/寸法/bytes/警告を持つExportDoneへ。自動保存は全採用済みphaseで続く |
| §8・VRAM | 受付時にtexture+256byte行のreadback+draw uniform/fallbackを予約し、Operationの終端まで計上。RemoteではEditing/Operation/leaseごと既存tailへ移す。予約の式はrendererの実allocation helperと同じ |
| §5.4の表 | ExportDialogの子×/EscとExportDoneの×/EscはEditingへ戻る。Exportingに×は無くEscは取消要求。トレイへ格納になる要求は全phaseを保持。通常/避けられない終了は共通closeで取消・自動保存後に閉じ、process ownerがrun_native後にjoinする |
| 採用の前の入力 | Reading/Loadingはその画面の入力を先に処理してから終端を採用する。準備済みUploadとEscが同じframeでも、取り消すためにrecipeを採用・自動保存してしまわない。MaskJobPending/Exportingも子の取消を先に扱う |
| §11の索引 | CombineIndexと同じStale/Loading/Complete・世代・worker読み込みを使う。C2の失効印をApp-global pollとメニューの既存snapshot取得時に消費。失敗は既存集合保持と1回通知、明示失効まで再試行しない |
| §11.3/11.6のReopen | Readingの要求はNew/OpenRequestとReopen/outputを型で区別。出力のrecipeだけをworkerで検査して読み、draft readerへ命令を送らない。既存ReopenLookupの6ms枠でmounted素材を探す。source snapshotは既存入口1件、PDFは未解決を渡してLoading workerで復号 |
| Reopen採用/失敗 | 保存work_sizeを使い、1%を超えればChooseDraftではなくLoadFailed。採用成功時だけorigin/optionsを採用しrevision=1、written=0とする。無変更closeでもsource draftへ置換。取消・欠落・検査外れ・decode失敗は既存draft/recipeを維持。basisを現在値へ更新して出力時との変化を知らせる |
| §10.4の置き換え | ReopenのWindowだけdefault ONのpath/formatの組を持ち、名前/場所/形式を固定する。OFFは通常NamingとRename。workerは物理素材と表示上の元ファイルの上書きを共通helperで拒否する |
| §12.3・§15 | popup→文字/数値/IME→子→canvas。子のEscをLa*が横取りしない。Settings/KeyActionは増やさず、書き出しoptionsだけをSessionとAppの起動中メモリで覚え、recipeにも保存する。初回の繰り返しはWindowを開く時点のperiodで3秒以上の最小回数にし、recipe/記憶済みの選択は保つ |

設計の補足は正本§10.2/10.3/8と§26へ同時に記録した。Publishedに表示/警告用のworker取得bytesを足したが、
結果4種類・1channel・公開後の保存という契約は変えない。縦横比の変更は操作行を唯一の持ち主とする。
draftにoptionsが無い場合、camera枠から既存の候補の比を復元して、起動中の前回設定をその文書に合わせる。
新しいSettings、IPCの変更、detachedの述語/viewport経路の変更は無い。
context menuには新しい設定可能なitemを登録したため、既存の登録一覧・隣接順の検査だけを追加itemへ追従した。
C2/BのfixtureはSession/Reading/操作行の引数に追従し、既存の検査内容を緩めていない。

### C3の追加テスト（すべて未実行）

46件、うちGPU groupに属するもの15件（その中の新規snapshot 3件）。

- `context_menu_model::tests::loop_anim_reopen_menu_uses_index_snapshot_and_preserves_saved_custom_layouts`
- `loop_anim::export::tests::loop_anim_export_published_rename_records_recipe_under_actual_path_and_bytes`
- `loop_anim::export::tests::loop_anim_export_skip_preserves_existing_file_and_recipe_without_rendering`
- `loop_anim::export::tests::loop_anim_export_recipe_failure_keeps_published_file`
- `loop_anim::export::tests::loop_anim_export_cancel_before_publication_preserves_existing_output_and_recipe`
- `loop_anim::export::tests::loop_anim_export_already_published_result_survives_later_cancellation`
- `loop_anim::export::tests::loop_anim_export_single_channel_carries_progress_then_saved_recipe_effects`
- `loop_anim::export::tests::loop_anim_export_plan_repeats_whole_cycles_without_duplicate_frame_copies`
- `loop_anim::export::tests::loop_anim_export_plan_preserves_all_advertised_fps_and_gif_delays`
- `loop_anim::export::tests::loop_anim_export_replace_atomically_overwrites_file_and_upserts_only_its_recipe`
- `loop_anim::export::tests::loop_anim_export_render_failure_does_not_publish_or_save_recipe`
- `loop_anim::export::tests::loop_anim_export_replace_rejects_source_alias_and_accepts_uppercase_output_extension`
- `loop_anim::export::tests::gpu_tests::loop_anim_export_gpu_renderer_repeats_frozen_cycle_and_camera_crop` **GPU**
- `loop_anim::export::tests::gpu_tests::loop_anim_export_gpu_gif_worker_roundtrip_saves_recipe_and_releases_lease` **GPU**
- `loop_anim::export::tests::gpu_tests::loop_anim_export_gpu_mp4_worker_roundtrip_saves_recipe_and_releases_lease` **GPU**
- `loop_anim::store::index_tests::loop_anim_index_worker_reloads_recipe_keys_after_publication_and_invalidation`
- `loop_anim::store::index_tests::loop_anim_index_delayed_old_results_never_replace_latest_or_failed_snapshot`
- `loop_anim::store::index_tests::loop_anim_index_read_failure_preserves_keys_notifies_once_and_does_not_retry`
- `loop_anim::store::index_tests::loop_anim_index_stale_generation_failure_is_suppressed_before_and_after_latest`
- `loop_anim::store::index_tests::loop_anim_index_injected_worker_start_failure_notifies_latest_only_once`
- `ui_loop_anim::export_dialog::tests::loop_anim_export_small_and_camera_cropped_candidates_use_model_and_actual_size`
- `ui_loop_anim::export_dialog::tests::loop_anim_export_replacement_owns_original_format_path_and_off_uses_rename`
- `ui_loop_anim::export_dialog::tests::loop_anim_export_footer_and_close_reachable_small_viewport_and_200_percent`
- `ui_loop_anim::export_dialog::tests::loop_anim_export_escape_closes_only_child_and_claims_delivery_despite_canvas_binding`
- `ui_loop_anim::export_dialog::tests::loop_anim_export_template_focus_keeps_first_escape_inside_editor`
- `ui_loop_anim::export_dialog::tests::loop_anim_export_popup_escape_keeps_child_open`
- `ui_loop_anim::export_dialog::tests::gpu_tests::loop_anim_export_snapshot_mp4_settings_small_screen` **GPU・snapshot**
- `ui_loop_anim::export_dialog::tests::gpu_tests::loop_anim_export_snapshot_gif_settings_small_screen` **GPU・snapshot**
- `ui_loop_anim::export_dialog::tests::gpu_tests::loop_anim_export_snapshot_replace_small_screen_200_percent` **GPU・snapshot**
- `ui_loop_anim::export_tests::c3_export_outcomes_share_exact_notices_and_only_saved_recipe_invalidates_index`
- `ui_loop_anim::export_tests::c3_runtime_export_defaults_fit_each_new_document_without_persisting_settings`
- `ui_loop_anim::export_tests::c3_draft_camera_restores_its_authoring_aspect_before_runtime_export_defaults`
- `ui_loop_anim::export_tests::c3_first_export_defaults_repeat_current_period_while_recipe_and_runtime_choices_remain`
- `ui_loop_anim::export_tests::gpu_tests::c3_export_gate_requires_current_upload_idle_worker_and_no_pending_edit` **GPU**
- `ui_loop_anim::export_tests::gpu_tests::c3_exporting_root_close_table_keeps_tray_and_cancels_real_exits` **GPU**
- `ui_loop_anim::export_tests::gpu_tests::c3_remote_tail_keeps_export_allocation_and_lease_until_saved_outcome_is_applied` **GPU**
- `ui_loop_anim::export_tests::gpu_tests::c3_actual_child_escape_cancels_export_and_closes_done_before_canvas_binding` **GPU**
- `ui_loop_anim::export_tests::gpu_tests::c3_actual_app_export_uses_frozen_resources_and_returns_to_editing_after_done` **GPU**
- `ui_loop_anim::reopen_tests::c3_reopen_reads_only_checked_recipe_and_preserves_existing_draft`
- `ui_loop_anim::reopen_tests::c3_reopen_missing_invalid_and_missing_source_never_replace_draft`
- `ui_loop_anim::reopen_tests::c3_reopen_reading_never_queues_a_draft_read_and_resolves_mounted_source`
- `ui_loop_anim::reopen_tests::c3_reopen_menu_requires_single_effective_mp4_or_gif_and_loaded_index_membership`
- `ui_loop_anim::reopen_tests::gpu_tests::c3_reopen_adoption_restores_recipe_options_and_work_size_then_replaces_source_draft` **GPU**
- `ui_loop_anim::reopen_tests::gpu_tests::c3_reopen_size_only_source_change_preserves_work_hash_and_updates_basis_after_adoption` **GPU**
- `ui_loop_anim::reopen_tests::gpu_tests::c3_reopen_cancel_decode_failure_and_aspect_mismatch_preserve_previous_source_draft` **GPU**
- `ui_loop_anim::reopen_tests::gpu_tests::c3_reopen_escape_before_ready_upload_never_adopts_or_replaces_source_draft` **GPU**

GPUの全件は `gpu_tests` モジュール配下で、現行nextestのgpu group filterに一致する。
新しいPNGは次の3枚で、統括が生成・目視する。既存のflipbook/3D写真のPNGは変更しない。

- `loop_anim_export_mp4_settings_small_screen`
- `loop_anim_export_gif_settings_small_screen`
- `loop_anim_export_replace_small_screen_200_percent`

### C3の検証の引継ぎ

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(loop_anim) | test(flipbook) | test(anim_export) | test(depth_export) | test(image_combine) | test(export_material) | test(context_menu) | test(rename) | test(delete) | test(content_identity) | test(metadata_cleanup) | test(metadata_transfer)'
cargo nextest run -p mimageviewer --test integration -E 'test(ui_snapshot::flipbook_export_) | test(ui_snapshot::depth_export_)'
```

新しいsnapshot 3件だけは初回baselineを統括が生成し、その後は更新指定なしで比較する。
共有App/型/Window部品を変更したため、関連通過後のlib全件ゲートは統括の判断で行う。
変更Rust 26ファイルの直接 `rustfmt --check`、`git diff --check`、`python scripts/check_ui_glyphs.py` は通過した。
ファイル/テストの一覧を基点との差分に照合し、保護対象のworker/viewport/IPC/設定と既存PNGに意図しない差分が無いことを確認した。
C3の型検査、cargoテスト、確認用ビルド、製品起動、PNG生成、コミット、ブランチ切替は実施していない。

### C3の関連テスト結果への対応

統括の実行結果は1823件中9件失敗。次を修正した（修正後のcargoテストは未実行）。

- `image_combine_reopen_canonical_slot_custom_order_and_visibility`：CombineReopen直後の期待を、新しいcanonical順のLoopAnimationReopenへ追従。
- `loop_anim_reopen_menu_uses_index_snapshot_and_preserves_saved_custom_layouts`：既存のcanonical/custom order/visibility検査へ、後続がCreateAiCaptionsであることと明示的な先頭移動の検査を追加。
- `preview_scenarios_cover_every_configurable_item_through_the_production_builder`：一覧動画のプレビュー場面は無いため、LoopAnimationReopenの固定条件をCombineReopenと同じ一覧画像（構成を持つGIFを想定）へ変更。実索引は読まない。右クリック設定のプレビューに行が増えるため、`preferences_context_menu_layout` / `_open_with` / `_narrow_pdf_page`のPNGは統括が更新する。
- `loop_anim_export_gpu_{gif,mp4}_worker_roundtrip_saves_recipe_and_releases_lease`：共通GPU fixtureが一時ディレクトリに実在するPNGを作り、その同じ画素をGPUへ渡す。recipeとSourceNamingは同じ元パスを使い、元ファイル確認を維持。`loop_anim_export_gpu_renderer_repeats_frozen_cycle_and_camera_crop`も同じfixtureを使用。

関連GPU/非GPUテストの元パスと呼び出しを確認した。他の実workerの書き出しテストは既に実PNGを作り、元ファイル保護のテストも実ファイルを作る。非GPUのencoder/計画/Windowのみのfixtureは素材を開かないため、パスだけのままとする。作業ディレクトリの`source.png`に依存するfixtureは削除した。
変更ファイルは`src/context_menu_model.rs`、`src/loop_anim/export/tests.rs`、本記録。テストの追加・削除や既存の画素/エンコード結果の期待値の変更は無い。

### C3の統括による検証と独立レビュー指摘への修正

統括が関連1823件を実行し1822件成功。残りの`image_combine_uses_canonical_organize_slot_for_saved_and_custom_layouts`は、統括が`caption_offset`へ`loop_anim_reopen_visible`を足す1行を修正した。その後、統括がcontext_menuの307件を実行して成功し、スナップショット6件を作成・更新、`792810937`へコミットした。これらは統括の実行結果であり、実装担当はcargo・製品起動・PNG生成・コミットを実行していない。

今回の独立レビュー指摘3件に対する変更は次のとおり（修正後のcargoテストは未実行）。

| 指摘 | 原因と修正 |
| --- | --- |
| P1・移行とReadの順序 | `opening::App::loop_anim_open_migration_reason`が先行Shell改名のrename_pendingとqueue/in-flight/boot retryのApp既存状態だけを読む。新規のtarget判定とReopenのdisabled reasonが同じhelperを呼び、入口が既存文言「名前の変更が完了するまでお待ちください」/「名前変更後の情報を移行しています」で断る。Read/素材snapshot/leaseの受付より前で止め、移行待ちのphaseは追加しない |
| P2・毎フレームの本棚解決 | `open_loop_anim_export_dialog`の受付成功時だけ`book_root_path`を呼び、その値を`Dialog::new`へ渡す。Dialogが保持して検証に使い、描画APIからパス引数を除く。編集中の非該当phaseも本棚を解決しない。Windowの見た目・ID・既存snapshot期待値は変えない |
| P3・recipe衝突の失効 | `move_exact_with_collision`の宛先優先で捨てる旧`loop_anim_recipes`のDELETEも変更件数に加える。旧行だけが消えた場合も既存`record_rows_changed`で索引を失効する。draftは出力索引と無関係なので集計対象へ足さない |

#### P1の既存入口と移行/復元経路の照合

| 経路・所有箇所 | 確認と判断 |
| --- | --- |
| `app/agent_metadata_write.rs::agent_metadata_precheck`、`app/book_append_undo.rs::book_append_undo_writers_busy` | queue/in-flight/boot retryを既存App状態から読んで受付を断る。今回もこの形にそろえ、独立した待機や再開機構は作らない |
| `ui_dialogs/metadata_transfer.rs::metadata_transfer_writers_busy_for_sidecar_restore` | queue/in-flightとwriterを既存の開始前drainで確認する。ループはモーダルを開く前の受付で拒否するため、このdrain ownerには接続しない |
| `ui_dialogs/image_combine/reopen.rs::image_combine_reopen_disabled_reason` / `open_image_combine_reopen_context_dialog`、`ui_flipbook.rs::open_flipbook` | 一覧/選択/既存モーダルの受付はあるが、改名queue/in-flight専用の受付型は無い。これらの道具には元画像のdraftを自動保存する今回の逆向きのwriterが無い。既存の挙動は変更せず、ループの新規/Reopenだけ共通helperへ接続 |
| UIの改名・削除・移動 | ループの既存common modalが背面の入力を止める。改名は`rename_item::start_rename_item_after_confirmation`→`admit_rename_migration_source_change`、削除/本の変更もC2でたどった同じ受付を通る（このadmitのviewer_mutation_modal_active自体はループの判定ではない）。改名成功の`poll_rename_pending`→`spawn_rename_key_migration_with_converted_archives`がgeneric移行のproducer。先行Shell workerの完了がループを開いた後に移行を積まないよう、移行のqueue/in-flightだけでなくrename_pendingも今回の共通helperでReadより前に拒否する。閉じた直後は既存draft writer busyが逆向きの移行開始を止める |
| Remoteの操作/取得 | C2で確認したとおりRemoteWriteRequestに実ファイルの改名・削除入口は無い。取得時は既存`close_loop_anim(RemoteAcquired)`が取消・最後のdraft enqueueを行う。閉じた後の移行はwriter busyを待つ。IPCの入口や版は変更しない |
| 本のページ操作→`books` worker / `apply_book_page_edit_moves_with_journal` | 構造操作は既存モーダル/入力受付でループと同時に開始しない。STORESの鍵移行は`books.rs`→`rename_key_migration::migrate_book_paths_at`が構造操作の所有期間内で処理する。completionはspread_shift serviceへ固有のキー更新を送り、`enqueue_collection_source_migration_batch`はcollection参照だけを運ぶ（generic_pending=falseでdraft/recipeを変更しない） |
| 起動時journalの再開・失敗jobのboot retry | `app/update_phases.rs`の既存poll→`poll_rename_migration_pending`が回収/再開する。未完了集合はqueue/in-flight/boot retryのどれかに残り、今回のhelperが新規/Reopenとも拒否する。未読journalの同期ロードをループのUI入口へ追加しない |
| 内容同一性の検出・backfill（`app/content_identity_detection.rs`） | hash台帳/候補を更新するだけでrename migrationをenqueueしない。検出結果がループ中に届いてもdraftの鍵を動かさない |
| 内容同一性からの復元（`app/content_identity_restore.rs`→`content_identity::restore`→共通STORES copy） | source→destinationの複製であり、renameの旧行DELETEではない。宛先はINSERT OR IGNOREで温存し、source draftは消さない。既に走っていた復元や検出後の復元との重なりでも、今回の「宛先への新規保存で旧draftを消す」経路にはならない。実行中のセッションのsourceを書き換える機構は追加しない |
| sidecar復元・metadata transfer/cleanup | 既存のmodal/drainが新しい重複操作を止める。sidecar復元自体はloop_animation.dbの鍵を改名するproducerではない。shared STORESを使う整理/転送の可否はC2の表のまま |
| mIV外からの改名・削除 | Shell等による外部FS変更はAppのrename移行を生成しない。素材の欠落は既存のworker失敗/開き直し不能として扱い、保存済み行を消さない。外部変更と読み込みが重なるまれな失敗への再試行・保留状態は作らない |

通常の新規/Reopenと未完了の鍵移行は今回の受付で同居させない。それ以外の上記producerに、ループが開いた後でsource draftの旧行を移行DELETEする新しい通常経路は無かった。

#### 変更ファイルと追加テスト

- 製品：`src/ui_loop_anim.rs`、`src/ui_loop_anim/opening.rs`、`src/ui_loop_anim/exporting.rs`、`src/ui_loop_anim/export_dialog.rs`、`src/rename_key_migration.rs`。
- テスト：`src/ui_loop_anim/reopen_tests.rs`、`src/ui_loop_anim/export_tests.rs`、`src/ui_loop_anim/export_dialog/tests.rs`（保持パスをconstructorへ渡す追従のみ）、`src/rename_key_migration/loop_anim_tests.rs`。
- 文書：本記録、`docs/sns-animation-tool-plan.md` §5.3/§10.1、`docs/architecture-overview.md`。

追加テスト（既存テストの期待値・PNGは変更しない）：

- `ui_loop_anim::reopen_tests::c3_new_open_refuses_pending_key_migration_and_reads_migrated_draft_after_completion`
- `ui_loop_anim::reopen_tests::c3_reopen_refuses_pending_key_migration_and_opens_after_completion`
- `ui_loop_anim::export_tests::gpu_tests::c3_export_dialog_resolves_books_root_once_on_open_and_never_per_frame` **GPU**
- `rename_key_migration::loop_anim_tests::loop_anim_recipe_rename_collision_removes_old_row_and_invalidates_output_index`

前2件はrename_pending/queue/in-flight/boot retryをそれぞれ通し、拒否中にReadを受け付けず、実際の鍵移行が終わってから保存済み候補を読めることと、採用前closeで移行済みdraftが残ることを確認する。GPUの1件は既存main_dropの本棚解決カウンタを使い、編集中3frameで0回、Windowを開くとき1回、Windowの3frameで0回を検査する。

統括向けの関連filter：

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(loop_anim) | test(rename_key_migration) | test(context_menu) | test(image_combine_reopen) | test(flipbook_export)'
```

実装担当の確認は変更Rustの直接rustfmt、差分検査、UI glyph検査のみ。cargo・製品起動・コミット・ブランチ切替は実施していない。

### 第3の意見のレビュー：A〜Dへの対応

第3の意見のレビューから統括が事実と判断した追加指摘への修正。前回のP1（改名移行中の入口）・P2（本棚パスの保持）・P3（recipe衝突時の失効）の修正は保持した。前回分の関連テストの実行は統括が担当しており、実装担当は今回もcargo・コミット・ブランチ切替・製品起動を実施していない。

| 指摘 | 原因と対応 |
| --- | --- |
| A・recipe保存のbusy | draft writerしか数えておらず、depth-export workerによる保存が抜けていた。`App::loop_anim_writes_pending`が既存draft writerのbusyとsession/tailのExportingを数える。Exportingはキャンセル後も終端回収まで残るため、完了イベントがchannelに届いていてもAppのeffects適用が終わるまではbusyとなる。`admit_rename_migration_source_change`と`rename_migration_writers_busy`が同じhelperを使い、後者を読むpurge retry等にも反映。追加のbusyフラグ/カウンタは作らず、recipe保存はexport workerに残す |
| B・writerのrepaint | `lib.rs`の起動時の引渡しを`App::install_loop_anim_draft_writer`へ通し、そこでROOTのegui contextを設定してAppへ渡す。新規のReadJob::spawnだけが行っていた設定は削除。process owner/joinと1本のwriter queueは変更しない |
| C・終端と索引poll | tailの回収を先にし、その後にindexをpollする。通常もlogic serviceでのindex pollが描画中の終端回収より先だったため、`draw_loop_anim`の終端回収直後にもindexをpollする。どちらも同じframeで失効印を消費して世代を進め、workerの再読み込みを開始する |
| D・描画後の変更 | `draw_loop_anim`/`handle_loop_anim_export_dialog`の呼出し元に、該当Action後の明示的repaint要求は無かった。ChooseFolder（picker取消を含む）の復帰とCancel、CloseExportDoneのphase更新の場所でrequest_repaintを行う。既存のwidget/Window/keyの順序は変更しない。フォルダpickerの呼び出しを結果差込み可能なAction適用関数へ分け、本番は同じrfd、テストはネイティブUIを開かないclosureを渡す |

変更ファイル：

- `src/app.rs`、`src/lib.rs`、`src/ui_loop_anim.rs`、`src/ui_loop_anim/opening.rs`、`src/ui_loop_anim/exporting.rs`。
- `src/loop_anim/store.rs`（test専用の世代getterのみ）、`src/ui_loop_anim/export_tests.rs`、`src/ui_loop_anim/reopen_tests.rs`。
- 本記録、`docs/sns-animation-tool-plan.md` §5.3、`docs/architecture-overview.md`、`docs/async-architecture.md`。

追加テストは4件で、すべて既存の`gpu_tests`の下に置く（PNGの追加/更新は無し）：

- `ui_loop_anim::export_tests::gpu_tests::c3_export_session_and_tail_block_source_changes_until_terminal_effects_are_consumed`：session/tailそれぞれで実行中・終端未回収を拒否し、回収後はbusyが外れる。
- `ui_loop_anim::export_tests::gpu_tests::c3_saved_export_terminal_starts_index_reload_in_same_frame_for_session_and_tail`：本番draw/tail pollを通し、同じpass内の世代更新を検査。workerの読み込み完了後に実際の保存鍵が索引へ載ることも確認。
- `ui_loop_anim::reopen_tests::gpu_tests::c3_reopen_first_draft_save_repaints_root_after_success_or_failure_without_new_open`：起動時と同じinstallを通して最初にReopenし、paused writerを解放した時のROOT repaintをwriter threadのobserverで検査。保存成功と失敗を通し、失敗通知を1回回収する。
- `ui_loop_anim::export_tests::gpu_tests::c3_export_dialog_folder_cancel_and_done_close_request_root_repaint_after_mutation`：フォルダ選択/取消・Dialog取消・結果を閉じる変更の直後に、次の入力なしでROOT repaintが要求されることを確認。

既存の`c3_remote_tail_keeps_export_allocation_and_lease_until_saved_outcome_is_applied`は、失効印が残る期待から、同じpollで印を消費して索引の世代が進む期待へ更新した。資源/lease/会計の検査はそのまま。Windowのスナップショット期待値は変更しない。

今回分のcargoテスト/型検査は未実行。統括向けfilterは`test(loop_anim) | test(rename_key_migration) | test(delete) | test(book_structural) | test(depth_export)`。実装担当は変更Rustの直接rustfmt、差分検査、UI glyph検査のみ実施する。
