# §1.1094 段 C の実装と引継ぎ (2026-12-15)

正本は [ループアニメーション設計](sns-animation-tool-plan.md) §6.1・§10.1・§13・§14・§17。
段Bのコミット `315ea0757` を基点とする。今回はC1（挙動を変えない共通化）だけ。
C2（ループアニメの書き出し・`loop_animation.db`・自動保存・開き直し）は未着手。
実装担当はcargo・製品起動・コミット・ブランチ切替を実行していない。
追加テストは実行待ちで、成功件数や実機での観測は記録しない。

## 変更ファイル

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
