# §1.1094 段 C の実装と引継ぎ (2026-12-16 更新)

正本は [ループアニメーション設計](sns-animation-tool-plan.md) §6.1・§10.1・§13・§14・§17。
C1は段Bのコミット `315ea0757` を基点とした共通化。統括が `6f89d3222` としてコミットし、関連637件成功を報告した。
以下のC2はその後の未コミット差分。C3（書き出し・出力構成の索引と開き直しUI）は未着手。
実装担当はcargo・製品起動・コミット・ブランチ切替を実行していない。
C2の統括側の初回テスト結果と、その後の修正は下のテスト節に記録する。実装担当によるテスト実行や実機確認の記録ではない。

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

C2の実装差分。自動テスト・型検査・確認用ビルドは統括の実行待ち。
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

28件、うちGPUを使うもの5件。統括の初回関連テストは1580件中1573件成功・7件失敗（報告値）。以下の修正後の再実行は統括待ち。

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
