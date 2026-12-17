# §1.1122 段2c 実装引継ぎ (2026-12-18)

実装担当の作業記録。型検査・Rustテスト・整形・実機確認は未実施。
cargo、製品exe、GPU、ネットワーク、補助レビュー、コミットは実行していない。
`git diff --check` と `python scripts/check_site_cards.py` は成功 (61 cards / 0 over the limit)。

## 変更ファイルと所有境界

| ファイル | 要点 |
| --- | --- |
| `src/ui_dialogs/trt_install.rs` | 新規/更新の確認・進捗・完了。終端はthreadの戻り値だけ。終了観測後は進捗を全件drainして一度だけ結果を回収。閉じる操作はCancellingに遷移し、App内にownerを残したまま成功/失敗を処理してから閉じる |
| `src/ui_dialogs/preferences.rs` | 取得/更新は型つきの一回要求。削除と同じ入口で要求を消費して競合を拒否。更新では環境設定を閉じない。新規成功で初期値と同じbackend編集値だけ追従。使用量は成功後だけ背景threadで再計算し、環境設定が受信口を所有する |
| `src/ui_dialogs/preferences/pages.rs` | lifecycleの結果による案内の出し分け、更新ボタン、容量と即時有効化の説明。7種をすべて含む場合と結果待ちは案内なし |
| `src/ai/tensorrt_installer.rs` | テスト用の偽ハンドル生成だけを追加 (`cfg(test)`)。製品の取得処理・APIは変更なし |
| `src/app/tests.rs` | 実際のApp入口で要求消費・環境設定の保持/OK保存・閉じた後の成功・cache反映を検査 |
| `src/ui_dialogs/about.rs` | 写真2倍モデルの変換説明を訂正。標準モデル用パックのNOTICE/LICENSE案内を追加 |
| `src/ai/tensorrt_pack.rs` | 互換版3とengine_set 2の説明。版の値は変更なし |
| `src/ai/tensorrt_builder.rs` | 標準7種・別アドオンの説明、作成対象外のCLIメッセージの訂正 |
| `src/bin/build_trt_pack.rs` | 13ファイル・7種と別アドオンの除外、モデル用2文書の説明 |
| `docs/trt-all-standard-1122-plan.md` | 約156 MBの試算を約151 MBの実測へ。§4に設計担当からの配布物の値を記録、S0候補の試算を区別 |
| `docs/tensorrt-pack-distribution.md` | 7種のループ・旧除外理由の更新、trimの旧6種/古いbench依存の注意。r2の作成・隔離確認・公開・公開後確認は段3の記入欄へ |
| `docs/tensorrt-pack-release-notes.md` | 7種、取得/更新の量、4文書、変換・帰属、r2 URL |
| `docs/release-checklist.md` | r2の7種/23資産と旧DLL/5種を維持する関門、公開/実機を段3へ引継ぎ |
| `docs/tensorrt-worker-lifecycle-plan.md` | pack_updated接続と取得画面/環境設定の所有、使用量の背景取得 |
| `docs/ui-responsiveness.md` | UIがcacheと受信口だけを読み、既存の同期表示初期化を再利用しないことを記録 |
| `docs/ui-snapshot-policy.md` | 新規6枚と生成・目視・通常比較の引継ぎ |
| `htdocs/mimageviewer/index.html` | 容量、標準全モデル、更新の案内、写真2倍の変換説明、NOTICE/LICENSEの案内 |
| `htdocs/mimageviewer/manual/settings.html` | 容量・更新ボタン・対象・閉じる操作と成功の反映・ライセンス文書の場所 |
| `htdocs/mimageviewer/manual/changelog.html` | 過去のTensorRT紹介にも残っていた約1.97 GBを指定どおり約2.36 GBへ訂正 |
| 本書 | runner・文言変更・判断の記録 |

UIの進捗表示用のphaseと、取得threadの終端結果を分けた。新規成功は既存の
`activate_tensorrt_after_install`、更新成功は `pack_updated` だけへ進む。
閉じる依頼後の失敗はログと警告通知を出して閉じ、通常の失敗は取得画面に表示する。
取得画面がある間はConfirm/Done/Errorでも要求を保留せず、要求を消してログ1行で断る。
削除中の取得要求も消費して拒否する。

使用量の背景取得は受信口の置換/破棄だけで古い結果を退ける。再試行・回復待ち・世代管理を追加しない。
取得量ではなくディスク使用量のため、画面のMiB表記は残す。取得の進捗は十進MBへ統一した。

## 前提の照合

- 段2b最終r4のACCEPTと、r1の「終了結果・UI」を読了。指摘どおり旧UIにDone/Error終端と64件後の異常終了判定が残っていた。
- `start_install` / `take_result` / `InstallOutcome` / `Updated(BuiltinEngineSet)` と、lifecycleの3つの公開入口は指定どおり。
  APIの食い違いはない。ゼロ取得の更新は実際にはManifestFetchedを送らずCheckingEnginesへ進むので、その通知でも同じ表示にする。
- `TRT_WORKER_MODELS` は既に7種。`build_trt_pack` の13ファイルのコメントも段1で修正済みだったので、残る説明を補った。
- 既存の環境設定初期化はUIでパック判定・使用量の走査をする (§9の既知事項)。本作業では変更せず、成功からその初期化へ戻る経路も足していない。
- 新規取得の既存入口にはGPU SM問い合わせがある。更新の入口へ広げず、現在1種類のampere_plus選択には既存APIの `None` (最小の対応pack) を渡す。
  更新開始時の状態・DLL・エンジン確認は既存の取得threadが行う。
- aboutと製品ページの写真2倍の「変換・変更せず」はTensorRT経路では正しくない。訂正し、モデルのNOTICE/LICENSEも両方に案内した。
  パック内の承認済みNOTICE/LICENSE本文は変更していない。
- GitHubへの取得・保存先の種類は既存と同じ。製品ページの「安心して使えます」とprivacyの通信/保存の記述を確認し、今回追加する接続先・権限はないため変更していない。

## テストとrunner

新規headless関数10件 (Appの最初のテストはbackend未編集(None/DirectML)と明示DirectML編集):

- `ui_dialogs::trt_install::trt_stage2c_tests::finished_worker_drains_more_than_64_progress_before_success_once`
- `ui_dialogs::trt_install::trt_stage2c_tests::close_requests_cancel_but_retains_worker_until_late_success`
- `ui_dialogs::trt_install::trt_stage2c_tests::progress_done_and_error_never_override_worker_failure_or_cancellation`
- `ui_dialogs::trt_install::trt_stage2c_tests::zero_download_and_runtime_checks_have_separate_labels_and_actual_total`
- `ui_dialogs::preferences::pages::trt_stage2c_preferences_tests::trt_update_guidance_distinguishes_legacy_missing_files_complete_and_pending`
- `ui_dialogs::preferences::pages::trt_stage2c_preferences_tests::trt_update_button_requests_update_without_changing_draft`
- `ui_dialogs::preferences::tests::trt_stage2c_size_result_refreshes_only_pack_projection`
- `app::tests::still_window_mode_key_tests::trt_stage2c_install_success_reconciles_reopened_preferences_before_ok`
- `app::tests::still_window_mode_key_tests::trt_stage2c_update_preserves_unsaved_edits_and_refreshes_open_preferences`
- `app::tests::still_window_mode_key_tests::trt_stage2c_retains_owner_until_result_and_discards_all_requests`

上のApp更新テストでも100件の進捗を残して成功を渡し、cache置換と環境設定の反映まで通す。
新規成功のテストは保存DBを読み、別項目を変えてOKを押した後も期待のbackendであることを検査する。
更新のテストは開始前の未保存backend・別項目を保持し、完了後の保存値・編集値とlifecycleのsnapshotを照合する。

Windows runner、features `dev-tools`:

```powershell
cargo nextest run -p mimageviewer --features dev-tools --lib -E '(test(trt_stage2c) & not test(::gpu_tests::)) | test(trt_pack_uninstall_does_not_race_an_existing_install_operation) | test(install_handle_takes_success_once_even_after_cancel_with_unread_progress)'
```

画像は新規6枚。既存画像の直接の置換対象はソースからは見つからなかった。GPUのrunnerで生成・目視した後、更新指定なしで比較する:

```powershell
cargo nextest run -p mimageviewer --features dev-tools --lib -E 'test(trt_stage2c) & test(::gpu_tests::)'
```

- `ui_dialogs::trt_install::trt_stage2c_tests::gpu_tests::trt_stage2c_install_confirm_light`
- 同 `trt_stage2c_update_confirm_dark`
- 同 `trt_stage2c_zero_download_light`
- 同 `trt_stage2c_update_done_dark`
- `ui_dialogs::preferences::pages::trt_stage2c_preferences_tests::gpu_tests::trt_stage2c_legacy_update_light`
- 同 `trt_stage2c_missing_files_dark`

整形・型検査、UIグリフ (`python scripts/check_ui_glyphs.py`)、関連する既存の `ui_snapshot` 比較、
通常/portableの確認と最終gateは設計担当へ。`dev-tools` は段2bのrunner条件と合わせたもので、
新しい製品処理にfeature条件は足していない。

## 公開文書 (htdocs) の文言差分

| 場所 | 変更前 → 変更後 |
| --- | --- |
| index・settingsの新規取得・changelogのTensorRT紹介 | 「約 1.97 GB」→「約 2.36 GB」 |
| indexの高速化説明 | 「専用ランタイム」→「高速化パック」。標準の拡大・ノイズ除去すべてに対応し、表示された「パックを更新」で必要分だけ取得できる (最大 約151 MB)、を追加 |
| indexの写真2倍ライセンス欄 | 「作者が配布した ONNX を変換・変更せずに使用します」→「DirectML では作者が配布したモデルを変換・変更せずに使い、TensorRT では mImageViewer が変換したものを使います。追加の学習は行っていません」 |
| indexのライセンス一覧 | なし→「標準モデル用の TensorRT パック」。変換したものを含む・再学習なし・帰属と変更はNOTICE-models.txt・全文はLICENSE-models.txt、を追加 |
| settingsの取得ボタン行 | 「TensorRT バックエンドが未インストール」「専用ランタイム + 事前ビルド済みエンジンを自動取得」→「TensorRT パックが未インストール」「高速化パックを取得」。容量以外の即時有効化・中断再開は維持 |
| settingsの設定一覧 | なし→「パックを更新」行。更新/ファイル不足の案内、必要分だけ最大約151 MB、今のパック使用継続、backendと未保存編集の保持 |
| settingsの前提 | 「初回利用時に…自動ダウンロード」→「初回利用時に…ダウンロード」。高速汎用・写真2倍を含む標準全モデルと更新案内を追加 |
| settingsの前提 | なし→閉じる操作はキャンセル依頼、処理の終了まで画面を保持、直前に成功した場合は成功を反映する説明 |
| settingsの保存場所一覧 | 「CUDA / cuDNN / TensorRT / OnnxRuntime GPU 版 DLL + 事前ビルド済みエンジン」→「高速化に必要なファイル」。取得量とNOTICE-models.txt / LICENSE-models.txtの説明を追加。保存パスは同じ |

公開文書にはengine_set・版固有の説明・thread/cache等の実装用語を足していない。

## UIの固定文言差分

| 場所 | 変更前 → 変更後 |
| --- | --- |
| 環境設定の常設注記 | 「※『高速汎用』と2倍の写真モデルは…DirectMLで動作」→削除。結果待ち/7種そろう場合は案内なし |
| 環境設定の取得説明・tooltip、取得確認の容量 | 「約 1.97 GB」→「約 2.36 GB」 |
| 環境設定 | 「完了後、次回起動時に TensorRT が自動で有効になります。」→「完了後、TensorRT がその場で自動的に有効になります。」 |
| 取得確認 | 「ダウンロードは中断・再開できます。インストール後、TensorRT が次回起動時から自動的に有効になります。」→「ダウンロードは中断・再開できます。完了後、TensorRT がその場で自動的に有効になります。」 |
| 環境設定の古いパック案内 (追加) | なし→「パックの更新があります。更新すると『高速汎用』と『写真 (2 倍)』も TensorRT で動きます (約 151 MB)」 |
| 環境設定の不足案内 (追加) | なし→「TensorRT のエンジンのファイルが足りません。パックを更新すると直ります (最大 約 151 MB)」 |
| 環境設定のボタン (追加) | なし→「パックを更新」 |
| 更新画面 (追加) | 新規画面と共通→タイトル「TensorRT 高速化パックの更新」、確認「TensorRT パックを更新します。」、容量「• ダウンロード容量: 最大 約 151 MB」 |
| 更新確認 (追加) | なし→「初めに DLL を読み取って確認し、必要なファイルだけ GitHub からダウンロードします。」「更新中も今のパックを使えます。バックエンドの選択は変わりません。」 |
| 進捗 | 「manifest を取得中...」とファイル名表示→「取得するファイルを確認しています」 |
| 進捗 (追加) | なし→「DLL を確認しています (読み取りのみ)」「エンジンを確認しています」「パックを更新しています」 |
| 展開の進捗 | 「エンジン展開中 (x/y)」と展開数→「エンジンを展開しています」と展開数 |
| 取得量の進捗 | 「x / y MiB (%)」→「x / y MB (%)」(十進)。0 bytesでは取得バー・ファイル数を省略 |
| キャンセル | 即座に閉じる→「キャンセルしています」。結果処理まで画面を残し、キャンセルボタンは無効化 |
| 更新完了 (追加) | 新規と共通のインストール完了→「✓ パックを更新しました」 |
| 更新完了 (追加) | なし→TensorRT選択済みなら「『高速汎用』と『写真 (2 倍)』も TensorRT で動きます。」、ほかなら「TensorRT を選ぶと『高速汎用』と『写真 (2 倍)』も TensorRT で動きます。」 |
| 新規完了の注記 | 「※ ワーカープロセスの起動でエラーが出た場合は画面右上に通知が出ます。」→「※ 起動時にエラーが出た場合は画面右上に通知されます。」 |
| 更新失敗 (追加) | 新規と共通の「✗ インストールに失敗しました」→「✗ パックの更新に失敗しました」 |
| 異常終了 | UI独自の「ワーカーが想定外に終了しました。ログを確認してください。」→削除。既存take_resultの失敗理由を表示する |
| 使用量取得失敗 (追加) | なし→「TensorRT パックの大きさを確認できませんでした」(起動失敗時はエラー詳細つき)。ログと警告通知 |
| aboutの写真2倍 | 「2xNomosUni は作者が配布した ONNX を変換・変更せずに使用しています。」→「2xNomosUni は DirectML では作者が配布した ONNX を変換・変更せずに使い、TensorRT では mImageViewer が変換したエンジンを使います。追加の学習は行っていません。」 |
| about (追加) | なし→「標準モデル用の TensorRT パック」、変換・再学習なし・各作者への帰属、NOTICE-models.txt / LICENSE-models.txtの案内 |

表では読みやすさのため引用内のかぎ括弧を『』で表した。製品文字列は「」を使用する。
新規取得の完了本文「TensorRT が有効になりました…(アプリ再起動は不要)」は維持。
CLIだけの文言も1件訂正: `tensorrt_builder` の「TRT pack v3ではこのモデルはDirectML専用」→
「このモデルは TensorRT パックの作成対象ではありません」。

## 残した判断・未確認

- 取得中の画面はモデルレスのまま。閉じる・拒否をownerの寿命にそろえるだけで、worker停止/再起動やモーダル化は足していない。
- 新規の入口が環境設定を閉じる既存挙動は維持し、更新だけ閉じない。新規中に開き直した環境設定へ成功を反映する。
- サイズ取得threadの起動失敗・切断はログと通知だけ。再試行・回復の仕組みは追加していない。
- PNG6枚の生成・目視・通常比較、Rustの型/借用/整形/テスト結果はrunner待ち。実機確認・配布物による隔離取得は段3。
- r2の作成・公開の具体手順は指定どおり「段3で記入」にした。旧手順の通常profile退避・製品起動を使うE2E手順は置き換えた。
- 今回は版・NOTICE/LICENSE本文・DLL・配布物・uploadスクリプトを変更していない。
