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
| `htdocs/mimageviewer/index.html` | 容量、標準全モデル、写真2倍の変換説明、NOTICE/LICENSEの案内。修正1で移行期の更新案内を削除 |
| `htdocs/mimageviewer/manual/settings.html` | 容量・更新ボタン・対象・ライセンス文書の場所。修正1で閉じる操作の実装詳細を削除 |
| `htdocs/mimageviewer/manual/changelog.html` | 初回作業の容量訂正は設計担当が取り消し。過去の版の更新履歴は書き換えない。修正1では触れていない |
| 本書 | runner・文言変更・判断の記録 |

UIの進捗表示用のphaseと、取得threadの終端結果を分けた。新規成功は既存の
`activate_tensorrt_after_install`、更新成功は `pack_updated` だけへ進む。
閉じる依頼後の失敗はログと警告通知を出して閉じ、通常の失敗は取得画面に表示する。
取得画面がある間はConfirm/Done/Errorでも要求を保留せず、要求を消してログ1行で断る。
削除中の新規取得要求は同じ環境設定で保持し、削除完了後に一度だけ確認画面へ進む (修正2)。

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
| index・settingsの新規取得 | 「約 1.97 GB」→「約 2.36 GB」。changelogの訂正は設計担当が取り消し、過去の表記を維持 |
| indexの高速化説明 | 「専用ランタイム」→「高速化パック」。標準の拡大・ノイズ除去すべてに対応する説明を追加。移行期の「パックを更新」案内は修正1で削除 |
| indexの写真2倍ライセンス欄 | 「作者が配布した ONNX を変換・変更せずに使用します」→「DirectML では作者が配布したモデルを変換・変更せずに使い、TensorRT では mImageViewer が変換したものを使います。追加の学習は行っていません」 |
| indexのライセンス一覧 | なし→「標準モデル用の TensorRT パック」。変換したものを含む・再学習なし・帰属と変更はNOTICE-models.txt・全文はLICENSE-models.txt、を追加 |
| settingsの取得ボタン行 | 「TensorRT バックエンドが未インストール」「専用ランタイム + 事前ビルド済みエンジンを自動取得」→「TensorRT パックが未インストール」「高速化パックを取得」。容量以外の即時有効化・中断再開は維持 |
| settingsの設定一覧 | なし→「パックを更新」行。更新/ファイル不足の案内、必要分だけ最大約151 MB、今のパック使用継続、backendと未保存編集の保持 |
| settingsの前提 | 「初回利用時に…自動ダウンロード」→「初回利用時に…ダウンロード」。高速汎用・写真2倍を含む標準全モデルと更新案内を追加 |
| settingsの前提 | 初回作業で足した閉じる操作・終了待ち・成功反映の説明は、実装の細部のため修正1で削除 |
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

## 段2c 修正1 (2026-12-18)

設計担当からのrunner結果: 通常/portableのcore型検査は成功、`binary(build_trt_pack)` は24件成功、
UIグリフとカード検査も成功。libテストのコンパイルは15件のエラーで失敗した。
以下の修正後のRustコンパイル・テスト・PNG生成/比較はまだ実行していない。

- `trt_install.rs` の入れ子の `gpu_tests` に `use super::*;` を追加。
  親モジュールがimportした型・関数は子へ自動で取り込まれないため、13件の名前解決エラーになっていた。
- `app/tests.rs` の新規テスト2箇所を、既存のテストと同じ
  `ctx.run_pass(...).drop_without_applying_deltas()` に変更。
  vendorのeguiで、Contextを受ける入口は `run_pass`、`run_ui` はUiを受けることを確認した。
- 新規テスト全体のContext入口・入れ子モジュールの参照も読み直した。
  preferences側のGPUテストは `super::state` / `super::draw_trt_pack_update` と完全修飾名を使っており、
  同型のimport漏れはない。対象ファイルの `ctx.run(` も残っていない。
- 製品ページから「環境設定に『パックを更新』が表示される場合は…最大 約151 MB」の一文を削除。
  マニュアルから閉じる操作・キャンセルの終了待ち・成功反映の一文を削除。
  changelogは設計担当が戻した状態から変更していない。
- runnerのnextest filterは前回と同じ (本書「テストとrunner」)。6枚のPNG生成/目視/通常比較も引き続き必要。
  この修正でもcargo・整形・コミット・補助レビュー・exe/GPU/ネットワーク実行はしていない。
- 修正後の `git diff --check` は成功、カード検査は61件・違反0。changelogの差分がないことも確認した。

## 段2c 修正2 (2026-12-18、runner待ち)

独立レビュー `trt-1122-stage2c-review-r1.md` と第3の意見 `trt-1122-stage2c-agy-r1.md` を全文読了。
列挙されたP2/P3をコードで確認し、すべて採用した。設計担当の `c4db17523` のDB引数修正・PNG6枚は維持。
今回もcargo・整形・コミット・補助レビュー・製品exe/GPU/ネットワークを実行していない。

| 変更ファイル | 内容 |
| --- | --- |
| `src/ui_dialogs/trt_install.rs` | `poll_trt_install` に回収/成功処理/Closed解放/進行と完了のrepaintを分離。描画位置は変更なし。失敗ログはinstaller側だけ。新規確認の末尾を2つの短い行へ |
| `src/app/logic_service.rs` | HQモデル等と同じ共通logicでpollする。全画面の早期return・環境設定の描画より先に成功を反映 |
| `src/ui_dialogs/preferences.rs` | 削除中の新規取得要求は保持し、取得画面がある場合の破棄を維持。初期化に渡された削除中snapshotで未導入/サイズ0/理由なしにする。既存のパック判定・走査も削除中は呼ばない。保存backendの表示用投影を追加し、編集差分をworkerの状態から独立させる |
| `src/ui_dialogs/preferences/pages.rs` | パック導入済みの場合だけengine集合を要求する入口に接続。「OKを押すと反映」は保存backendとの選択差だけで判定。取得tooltipと不足案内の改行を訂正 |
| `src/app/tests.rs` | 既存の成功/保持テストをpollへ接続。全画面・削除中の新規要求・削除中の再表示の3回帰を追加 |
| `src/ui_dialogs/about.rs`・`htdocs/mimageviewer/index.html`・`manual/settings.html` | LICENSEの本文/参照先という正しい案内へ。htdocsは取得確認の手順と削除対象、更新ボタンの表示条件も訂正 |
| `docs/tensorrt-pack-release-notes.md` | 自動取得ではなく環境設定→確認画面→開始の手順へ |
| 本書 | 修正2と下の最終対照表を追記。初回の該当文言より、この対照表を優先する |

新規テスト (全て `trt_stage2c` filterに一致):

- `app::tests::still_window_mode_key_tests::trt_stage2c_fullscreen_poll_applies_success_without_drawing_dialog`
- 同 `trt_stage2c_install_waits_for_uninstall_then_opens_confirmation_once`
- 同 `trt_stage2c_reopened_preferences_stay_uninstalled_while_deletion_is_delayed`
- `ui_dialogs::preferences::tests::trt_stage2c_pending_backend_change_is_independent_of_worker_activity`

既存の `trt_stage2c_install_success_reconciles_reopened_preferences_before_ok`、
`trt_stage2c_update_preserves_unsaved_edits_and_refreshes_open_preferences`、
`trt_stage2c_retains_owner_until_result_and_discards_all_requests` は描画ではなくpollを呼ぶよう変更。
案内出し分けテストの期待値は新しい改行に更新した。
全画面回帰は全画面状態のAppに完了結果を注入し、描画せずpollでcacheを更新・解放する。
共通logicの接続もsource assertionで確認する。製品の全画面描画・GPU実行を伴う検証はしていない。
削除はpermitを保持して完了を遅らせ、一時領域に物理パックが残った再表示を検査する。
新規確認までのテストでGPUを照会しないよう、test構成のSM照会だけNoneにした (製品の照会は従来どおり)。

runner filterは前回と同じ。新しい4件も既存filterに入る。型検査・テスト・整形・UIグリフ検査はrunnerへ。
snapshotの更新対象は **`trt_stage2c_install_confirm_light` と `trt_stage2c_missing_files_dark` の2枚**。
残る4枚も更新指定なしで比較する。環境設定全体の未保存backend表示は既存fixtureの直接のPNG対象ではなく、headless回帰で検査する。

### 修正2のUI・htdocs・release notes対照表

| 場所 | 変更前 → 変更後 |
| --- | --- |
| about・index・settingsのモデルライセンス案内 | 「LICENSE-models.txt にライセンス全文」または「ライセンス全文は LICENSE-models.txt」→「NOTICE-models.txt に各モデルの帰属と変更内容、LICENSE-models.txt にライセンスの本文または参照先」。配布物本文は変更しない |
| 環境設定の取得tooltip | 「押すとすぐダウンロードを開始します。」→「確認画面で『開始』を押すとダウンロードします。」 |
| 環境設定の反映注記 | worker未稼働なら「OKを押すと反映」→保存backendと編集backendが異なる場合だけ表示 (表示文字列は同じ) |
| ファイル不足の案内 | 「…直ります (最大 約 151 MB)」→「…直ります。」の後に改行して「(最大 約 151 MB)」。幅560で数値と単位が別行になるのを避ける |
| 新規取得の確認 | 「ダウンロードは中断・再開できます。完了後、TensorRT がその場で自動的に有効になります。」→2行「ダウンロードは中断・再開できます。」「完了後、TensorRT がその場で有効になります。」 |
| indexの取得手順 | 「ボタン 1 つで自動ダウンロードされ」→「確認画面で『開始』を押すとダウンロードされ」 |
| settingsの取得前提 | 「アプリ内のボタン 1 つで完結し」→「アプリ内の確認画面で『開始』を押すと取得でき」 |
| settingsの削除行 | 「エンジンキャッシュを削除」「パック内の事前ビルド済みエンジンを削除」→「TensorRT パックを削除」「エンジンだけでなく、DLL を含むパック全体を削除」 |
| settingsの更新行 | 「取得済みのパックに更新やファイルの不足があるとき」→その前に「TensorRT を選んだときの詳細欄で、」を追加 |
| release notesの冒頭 | 有効化時に自動取得、ボタン押下で自動取得→環境設定から取得できるパック、ボタンで確認画面が開き「開始」で取得 |

表の『』は実際の文字列では「」。Q3は未決のまま7種を維持し、まれな失敗の回復機構やworker再起動は足していない。
削除中の保持は同じ環境設定にある新規取得要求だけ。更新/重複削除の拒否と取得画面所有中の即時破棄は維持する。
修正後のdiff空白検査は成功、カード検査は61件・違反0。Rustの型検査/テスト・グリフ・PNGは未実行。

## 段2c 修正3 (2026-12-18、runner待ち)

再レビュー `trt-1122-stage2c-review-r2.md` を全文読了。P2-1・P3-1を採用した。

| ファイル | 修正 |
| --- | --- |
| `src/ui_dialogs/trt_install.rs` | 同じ環境設定に新規取得要求が残る間だけ100 ms後のrepaintを予約する。poll入口も再パスでは何も回収せず戻る |
| `src/app/logic_service.rs` | 既存の先例と同じ `ctx.current_pass_index() == 0` でpollの呼出しを限定する。poll自身の入口でも境界を守り、直接の呼出しで再パス時に回収されないようにした |
| `src/app/tests.rs` | wake・再パス・LogicOnlyの3件を追加。既存の要求消費テストはそのまま残し、再描画予約の検査とは分ける |
| 本書 | 修正3の判断・テストと検証の引継ぎ |

**P2の選択理由**: 既存の `trt_install_requested` の存在を予約の寿命に使う方法を選んだ。
削除workerへContextを渡すための引数・捕捉や、完了通知用の状態を追加せずに済む。
削除完了前に最後のフレームが終わっても、遅くとも予約した次のフレームで状態を再確認できる。
要求を消費/破棄した後や環境設定を閉じた後は予約を継続しない。削除失敗の回復処理は追加しない。
要求保持中だけ最大毎秒10回の再確認となる点を、背景完了通知の配線を足さないための費用として選んだ。
既存の要求消費は環境設定の入口に残し、このpollは確認画面を直接開かない。

**LogicOnlyの照合**: `vendor/eframe/src/native/epi_integration.rs::update_logic_only` は
`Context::run_logic` 内で `App::logic` を呼び、Appは可視性で共通logicを除外していない。
描画済みフレームのPlatformOutputは回収済みで、`current_pass_index()` は0になる。
新しいテストは2パスのFull相当処理の直後に、非表示App・minimized入力で `run_logic` を2回呼ぶ。
各回のpass index 0、結果の回収・owner解放・cache更新、描画フレーム番号が進まないことを検査する。
フレーム番号の保存フィールドによる重複抑止は使わないので、LogicOnlyが連続しても回収を止めない。
これはソース照合と未実行のheadless回帰であり、製品UIやOSの非表示窓を実行確認したという意味ではない。

追加テスト (すべて `app::tests::still_window_mode_key_tests::`):

- `trt_stage2c_pending_install_reserves_repaint_without_request_handler`
  - egui自身の起動時repaintを先に消化し、要求なしでは予約なしを確認。
    削除中/完了後の要求保持中に0より大きく100 ms以下の予約が出ることと、要求を消すと予約がなくなることを検査。
    テストから `apply_trt_pack_requests()` は呼ばない。
- `trt_stage2c_second_pass_defers_newly_finished_install_until_next_frame`
  - `request_discard` で実際に2パスを起こす。最初のpoll後に完了結果を注入し、
    2パス目では未回収、次のフレームで回収されることを検査。
- `trt_stage2c_logic_only_collects_results_after_multipass_without_advancing_frame`
  - 上記のLogicOnly経路を、異なるエンジン集合の終了結果2回で検査する。

runnerは前回のheadless filterと同じで、上の3件も含む:

```powershell
cargo nextest run -p mimageviewer --features dev-tools --lib -E '(test(trt_stage2c) & not test(::gpu_tests::)) | test(trt_pack_uninstall_does_not_race_an_existing_install_operation) | test(install_handle_takes_success_once_even_after_cancel_with_unread_progress)'
```

UI・htdocsの固定文言や描画は変更していない。PNGの更新は不要。
型検査・テスト・整形はrunner待ち。今回もcargo・コミット・補助レビュー・exe/GPU/ネットワークを実行していない。
`git diff --check` は成功。公開文書・UI文言の変更はないため、今回カード/グリフ検査は実行していない。

## 段2c 修正4 (2026-12-18、runner待ち)

再レビュー `trt-1122-stage2c-review-r3.md` を全文読了。P2-1を採用した。
修正3の「初回passで予約すれば進行する」という判断は複数passでは不十分だったため、予約位置を訂正する。
`egui::ContextImpl::begin_pass_repaint_logic` のpassごとの遅延初期化と、
`vendor/eframe/src/native/run.rs` の `user_event` の累積pass番号による受理条件をソースで照合した。
出力の `repaint_delay` はpass結合時に最小値が残るため、それだけでは製品の予約成立を証明できない。

| 変更ファイル | 内容 |
| --- | --- |
| `src/ui_dialogs/preferences.rs` | `apply_trt_pack_requests(ctx)` に現在のContextを渡す。削除中の新規取得要求を戻した分岐で毎pass100 ms後のrepaintを予約。削除完了後の要求消費・所有者による拒否・要求なしでは予約しない |
| `src/ui_dialogs/trt_install.rs` | 要求保持中の遅延予約をpollから除去。取得の進捗/終了回収の初回pass限定と、実行中・完了時の既存repaintは維持 |
| `src/app/tests.rs` | 旧予約テストを下記へ改名・変更。既存の要求受付テストもContext引数を渡すよう更新 |
| 本書 | 修正4の検査内容と引継ぎ |

設計担当の未コミット変更 `docs/tensorrt-pack-distribution.md` は触っていない。
新しい状態・世代・workerへのContext捕捉は追加しない。予約の寿命は、実際に要求を保持し直したpassだけで決める。
共通logic側とpoll入口の `current_pass_index` 条件は維持しているので、
結果回収は初回passだけ、LogicOnlyの回収も修正3のままである。

変更した回帰テスト:

- 旧 `trt_stage2c_pending_install_reserves_repaint_without_request_handler`
- 新 `app::tests::still_window_mode_key_tests::trt_stage2c_pending_install_repaint_survives_discard_and_stops_after_consumption`

新しい位置に合わせ、実際の要求handlerを呼ぶ。eguiの起動時repaintを先に消化した後、
入力なし・削除permitを保持・新規取得要求が残る状態で `request_discard` により2passを起こす。
`Context::set_request_repaint_callback` が受け取った `RequestRepaintInfo` と各passの累積番号を照合する。
100 msの予約が各passの番号で2回通知され、フレーム終了後の番号に対して、
初回の予約は古く、最終passの予約は `current == requested || current == requested + 1` を満たすことを検査。
これはviewport出力の最小delayだけの検査にはしていない。
さらに削除完了後に要求を一度消費して確認画面へ進み、以後100 msのcallbackが出ないことを検査する。
要求なしの初期状態も予約なしを検査する。

既存の要求保持/更新の未保存編集/競合要求破棄の3テストはContext引数だけを更新。
修正3の再パス回収抑止・LogicOnlyのテストは維持する。runnerのheadless filterは前回と同じ:

```powershell
cargo nextest run -p mimageviewer --features dev-tools --lib -E '(test(trt_stage2c) & not test(::gpu_tests::)) | test(trt_pack_uninstall_does_not_race_an_existing_install_operation) | test(install_handle_takes_success_once_even_after_cancel_with_unread_progress)'
```

UI/htdocs文言と描画の変更はなく、snapshot更新は不要。
Rustの型検査・テスト・整形はrunner待ち。製品のイベントループは実行しておらず、
コールバックと受理条件を使うheadless回帰の追加およびソース照合まで。
cargo・コミット・補助レビュー・exe/GPU/ネットワークは実行していない。
今回の変更4ファイルの `git diff --check` は成功。設計担当の配布手順書は作業前後のSHA-256が同じで、変更していない。

## Q3で高速汎用を外す場合の文言・文書の照合一覧

**2026-12-18 の利用者の決定で高速汎用も含める (設計書 §7 Q3)。7種のまま確定したので、下表は使わない。記録として残す。**
判断の正本は `trt-all-standard-1122-plan.md` §7 Q3。
採用しない場合は6種・zip11ファイルになり、環境設定には高速汎用だけのDirectML注記を残す。
「標準すべて」「2つとも」「7種/13ファイル」の記述を、写真2倍だけを追加する説明へ照合する。

| 場所 | 照合する文言・項目 |
| --- | --- |
| `src/ui_dialogs/preferences/pages.rs` `trt_pack_update_message` | 古いパック案内の「『高速汎用』と『写真 (2 倍)』も TensorRT」。同ファイルの `trt_update_guidance_distinguishes_legacy_missing_files_complete_and_pending` の期待文字列も同時に直す |
| 同 `page_ai_backend` | 削除した注記のうち、高速汎用だけについてDirectMLで動く注記を戻す (§7 Q3の指示)。完全な組の判定は `TRT_WORKER_MODELS` を使うので集合の変更に追従する |
| `src/ui_dialogs/trt_install.rs` `draw_done_phase` | 更新成功のTensorRT選択済み/未選択の2文とも「『高速汎用』と『写真 (2 倍)』も TensorRT」。新規成功の「アップスケール / デノイズは…TensorRT経由」も高速汎用の例外を含めて照合 |
| `src/ui_dialogs/about.rs` 標準モデル用のTensorRTパック欄 | 「標準モデルをTensorRT用に変換したエンジンを含みます」。全種とは明記していないため、高速汎用を除いても必ず偽になる文ではないが、対象とモデルNOTICEの説明を照合。写真2倍の変換説明は引き続き成立 |
| `htdocs/mimageviewer/index.html` 高速化説明 | 「標準の拡大・ノイズ除去モデルすべてに対応します」 |
| 同 ライセンス一覧の「標準モデル用のTensorRTパック」 | aboutと同じく対象・モデルNOTICEの説明を照合。写真2倍の変換説明は維持できる |
| `htdocs/mimageviewer/manual/settings.html` 「TensorRT利用の前提」 | 「『高速汎用』と『写真 (2 倍)』を含む標準の拡大・ノイズ除去モデルすべてに対応します」および続く更新対象の説明 |
| `docs/tensorrt-pack-release-notes.md` 「構成」 | 「7モデル分」、高速汎用の列挙、「標準の拡大・ノイズ除去モデルをすべて含みます」 |
| `docs/tensorrt-pack-distribution.md` §2・§3・§4・DLL trim付録 | 7種の作成ループ中の `realesr_general_v3`、見出し「標準7種」、2種とも作成対象とする説明、7種/13ファイル、次のtrimで検証する集合 |
| `docs/release-checklist.md` 「標準モデルのTensorRTパック更新 (§1.1122)」 | 7種/13ファイルと次のtrimの対象。23資産という数はモデル数とは別なので、必要性を照合し機械的には減らさない |
| `docs/tensorrt-worker-lifecycle-plan.md` §5.2・§9 | 7種の表の高速汎用行、engine_set 2を7種とする説明、自動回帰の組み込み7種。§6の取得画面の所有規則は変わらない |
| `docs/trt-all-standard-1122-plan.md` 題名・§0 | 「標準のモデルをすべて」、2種を追加する要約・7種の配布/述語 |
| 同 §2.1・§2.2・§2.4 | カタログ/固定表/engine_set 2の7種、7種共通の述語、旧注記を出さなくする条件 |
| 同 §3.2 | 7種不足を条件とする案内と表示文、新規取得の説明、適用対象「新しい2種」、完了後「2つのモデル」等の対象 |
| 同 §4・§5 | 7種で作った配布物の容量と新規/更新の案内量、収録モデルとNOTICEの対象。容量は6種の配布物を作って測り直す |
| 同 §6.1・§6.2 | 最終zip/worker検証を7種とする範囲。高速汎用の採否を決める計測の目的・結果自体は記録として残す |
| 同 §8の段1〜3 | 7種固定表・13ファイル・2種を追加する作成/検証/テスト条件。§7 Q3の利用者決定はそのまま残す |
| `docs/next-release-backlog.md` §1.1122 | 「標準のモデルを、すべて」の題名と現行状態を更新する際にQ3の結論を添える。起票時の観測を新しい事実として書き換えない |
| `src/ai/tensorrt_pack.rs` 版のコメント・`src/ai/tensorrt_builder.rs` 先頭コメント | r2が「標準7種」「高速汎用・写真2倍を含む」という説明 |
| `src/bin/build_trt_pack.rs` 先頭コメント・`NOTICE_MODELS` / `LICENSE_MODELS` | seven/7種・13ファイル・変換元7モデルの説明、高速汎用の帰属段、BSDライセンスの見出し中の `realesr-general-x4v3`。共有するBSD本文はほかのReal-ESRGANにも必要。§7 Q1と承認草案の除外手順を照合して扱う |

関連する見た目/期待値は、更新案内の `trt_stage2c_legacy_update_light` と更新完了の
`trt_stage2c_update_done_dark` のPNG、Appの7種期待値、既存のカタログ/固定表/installerの
7種・13ファイルのテスト。Q3で対象を変更する担当が揃えて更新する。

**容量も連動して再照合する場所**: `trt_install.rs` の新規/更新確認、`pages.rs` の新規説明・tooltip・更新案内、
indexの容量、settingsの取得行/前提/保存先の説明、配布手順・release notes・release checklist・設計書§4。
今回の2.36 GB/151 MBは7種の実測なので、6種の値をここで推測して差し替えない。

**履歴として残すもの**: 設計書§1のS0結果・過去レビュー/各段の実装記録、
`trt-all-standard-1122-stage1-handoff.md` の7種/13ファイルの作成・照合記録、本書の初回実装時点の記録。
Q3後の現行仕様を追記し、当時6種だったように書き換えない。本書の文言対照表にはQ3後の最終状態を追記する。
`trt-all-standard-1122-notice-draft.md` は承認文面の記録と除外手順 (§「高速汎用を入れない場合」) として保持する。
changelogの過去の版も変更しない。aboutの写真2倍・MangaJaNaiの説明、ほかの設計書にある
MangaJaNaiの「7種」、過去時点の「高速汎用はDirectML専用」の観測は、今回の7種の確約とは別である。
