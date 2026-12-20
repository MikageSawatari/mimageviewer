# テスト待ち時間の測定・改善記録

対象: `test-speed` worktree、基準 `f5d382385`（製品・テストコードは master `d3f2e913c` と同じ）。
製品コード・CLAUDE.md・依存バージョンは変更しない。

## 独立レビュー前の最終結果（ec0eeebffまで）

| 検証 | 結果 |
| --- | --- |
| 作業A libtest | 1,710.943秒、13,149成功 / 59 ignored（同名3関数の二重登録を含む） |
| 修正後nextest本体lib全件 | **422.185秒、13,146成功 / 0失敗 / 59 ignored**、exit 0 |
| 比較 | **75.32%短縮、4.05倍**。重複3登録の除去後は13,205件、テスト名集合は一致 |
| C1の2回目 | **HIT、3.022秒、exit 0、新規run directory 0** |
| 最終cargo gateの本体lib | **13,146成功 / 0失敗 / 59 ignored**、2,118.17秒（pack-build-tools） |
| EOF負荷確認 | CPU使用率100%で20/20成功、負荷側24/24成功、計720 epoch |
| I2準備待ち | 関連3件×20回＝60実行すべて成功 |
| 最終test-full | **1回でPASS、exit 0、3,053.825秒（50分53.8秒）**。従来cargo testのまま |

全件のwrapper wallは430.623秒、Cargo command自体は424.459秒（上の422.185秒はsuite時間）。
通常test profile・featureなし・24並列・Aと同じnative/RAW fixture。開始時に別作業のrustcを2本観測し、
並列負荷はAと完全同一ではないため、絶対値は変動し得る。追加の負荷試験は終了させてから計測した。
ログ: `target/test-speed-c1-verified.log` / `target/test-speed-c1-verified-load-start.json` /
`target/test-speed-c1-hit.log`。成功receiptは
`target/test-lib-full/c0d544d7310803d5bf5b97484557ad6087f0011670bb3a25ee42b8dd094a9b98.json`、
source識別子は `18559d98db9e314ee671a1411a9517512542247cb0bc0d834a8ad796b13d90ed`。
test-full終了後も同じsource識別子であることを読み取りで確認した。失敗試行を成功へ読み替えず、
修正後の全件成功と上のreceiptをこの段階の証拠とする。独立レビュー後のP2対応・追加検証は末尾に記録する。

## 測定条件

- 2026-10-15、日本語 Windows、logical CPU 24。
- stable toolchain、通常の test profile、feature なし。
- `cargo test -p mimageviewer --lib --no-run --message-format=json` で特定した
  lib test executable を直接実行。実行時だけ `RUSTC_BOOTSTRAP=1` を設定し、
  `-Z unstable-options --format json --report-time --test-threads 24` を渡す。
  JSON と `exec_time` の取得に追加ツール・nightly・再ビルドは不要だった。
- 初回コンパイル時間は比較から除外する。未配置の LibRaw 0.22.2 / RAW samples は
  `G:\home\mimageviewer-nextfix\vendor` から、reparse point がないことを確認して実コピーした。
  FFmpeg DLL も既存 vendor から test executable の隣へコピーした。
- TurboJPEG の初回 MSBuild は並列実行で失敗し、`/m:1 /nr:false` で成功した。
  初回 Cargo コンパイルも `-j 1` で完了。テスト実行の並列数は前後とも24。
- 測定開始時に別セッションの Cargo（PID 109916 / 110632）が存在し、rustc はなかった。
  外部負荷の変動があるため、絶対値・小さな差より順位と割合を重視する。
- ログ: `target/test-speed-before.jsonl` / `target/test-speed-before.stderr.log`、
  `target/test-speed-before-summary.json` / `target/test-speed-before-load.json`。

## 読み方

libtest の各 `exec_time` は共有ロックの取得待ちも含む。24並列のため各テストの秒数を
足した値は全体の壁時計時間と一致しない。上位N件の割合は **テスト時間総和に対する割合**
として示し、壁時計時間に対する削減寄与と混同しない。

`setup_app_for_test` は `data_dir::test_override_lock()` を fixture の寿命全体で保持する。
App を必要とする別テストはその間直列化されるため、警告の出たテストが単独でも重いとは限らない。

## 作業A: 全件測定

全件は **13,149成功 / 0失敗 / 59 ignored**（計13,208件）、exit 0。
libtest の全体時間 **1,710.943秒（28分30.943秒）**、プロセス全体の壁時計 **1,713.900秒**。
個別時間は成功13,149件すべて取得でき、総和は **39,535.975秒**。
開始時に Cargo 2プロセス、rustc 0。測定途中も同じ Cargo だけが残り、終了付近は Cargo / rustc とも0だった。
別 worktree のコマンド特定（CIM）は sandbox で拒否されたため行っていない。

| 上位N件 | 個別時間総和に対する割合 |
| --- | ---: |
| 5 | 2.86% |
| 10 | 4.99% |
| 20 | 8.90% |
| 30 | 12.17% |
| 50 | 17.50% |
| 100 | 24.30% |

| 順位 | テスト | 秒 | 主な分類（待ちも含む） |
| ---: | --- | ---: | --- |
| 1 | `ui_fullscreen::tests::still_seek_f4_screen_last_pixel_closes_strip_with_real_geometry` | 286.216 | 共有Appロック / 180ケース / egui多フレーム |
| 2 | `ui_fullscreen::tests::raw_blocked_preview_settles_navigation_and_folder_lock_with_or_without_rendition` | 251.473 | 共有Appロック / 36ケース / 3×2のfake画像・LUT |
| 3 | `ui_fullscreen::tests::second_page_image_folder_strip_preview_survives_loaded_shift_s_strip` | 217.355 | 共有Appロック / ページfixture / egui多フレーム |
| 4 | `ui_fullscreen::tests::real_book_strip_press_previews_one_page_over_wide_and_compressed_spreads` | 201.834 | 共有Appロック / ページfixture / egui多フレーム |
| 5 | `ui_fullscreen::tests::original_preview_hold_remains_active_without_navigation_in_flight` | 175.404 | 共有Appロック / ページfixture / egui多フレーム |
| 6 | `ui_fullscreen::tests::held_page_turn_does_not_create_an_original_preview_context_blocker` | 170.345 | 共有Appロック / ページfixture / egui多フレーム |
| 7 | `ui_fullscreen::page_turn::cover_tests::page_turn_endpoint_override_keeps_saved_global_and_book_values_and_other_readers` | 169.422 | 共有Appロック / 実DB fixture / 入力・状態遷移 |
| 8 | `ui_fullscreen::tests::fs_zoom_video_context_collapses_state_and_tracks_the_held_zoom_key` | 167.923 | 共有Appロック / 実DB fixture / 入力・状態遷移 |
| 9 | `ui_fullscreen::tests::g1_extracted_key_handlers_ignore_old_db_rows_and_never_persist` | 167.610 | 共有Appロック / 実DB fixture / 入力・状態遷移 |
| 10 | `ui_fullscreen::tests::capture_region_focus_and_escape_terminals_preserve_event_order` | 164.973 | 共有Appロック / 実DB fixture / 入力・状態遷移 |
| 11 | `ui_fullscreen::tests::g1_extracted_key_fixture_exposes_foreign_native_frame_interference` | 164.674 | 共有Appロック / 実DB fixture / 入力・状態遷移 |
| 12 | `ui_fullscreen::tests::fs_zoom_key_still_consumes_continuous_reading_z_and_reports_why` | 160.473 | 共有Appロック / 実DB fixture / 入力・状態遷移 |
| 13 | `ui_fullscreen::tests::fs_zoom_key_leaves_video_context_z_press_for_its_owner` | 158.410 | 共有Appロック / 実DB fixture / 入力・状態遷移 |
| 14 | `ui_fullscreen::tests::fs_cursor_zoom_aim_start_hides_cursor` | 157.447 | 共有Appロック / 実DB fixture / 入力・状態遷移 |
| 15 | `ui_fullscreen::tests::fs_cursor_zoom_aim_falling_edge_restores_cursor` | 156.110 | 共有Appロック / 実DB fixture / 入力・状態遷移 |
| 16 | `ui_fullscreen::tests::original_preview_hold_is_inactive_while_page_turn_input_is_held` | 155.003 | 共有Appロック / ページfixture / egui多フレーム |
| 17 | `ui_main::grid_reclick_open_tests::grid_cursor_rating_grid_undo_restores_shift_origin_in_thumbnail_and_details` | 153.864 | 共有Appロック / 実DB fixture / 入力・状態遷移 |
| 18 | `ui_main::grid_reclick_open_tests::grid_cursor_rating_next_previous_and_ctrl_z_rebase_shift_click_in_both_views` | 150.569 | 共有Appロック / 実DB fixture / 入力・状態遷移 |
| 19 | `ui_fullscreen::tests::original_preview_hold_is_inactive_while_navigation_sequence_is_in_flight` | 149.689 | 共有Appロック / ページfixture / egui多フレーム |
| 20 | `ui_main::grid_reclick_open_tests::grid_cursor_rating_last_page_return_and_ctrl_z_rebase_shift_click_in_both_views` | 140.628 | 共有Appロック / 実DB fixture / 入力・状態遷移 |
| 21 | `ui_main::section207_tests::section207_production_layout_all_controls_and_positions_keep_input_usable` | 138.852 | 共有Appロック / 36ケース / egui・フォント |
| 22 | `ui_main::grid_reclick_open_tests::rating_grid_right_drag_start_then_center_cancel_keeps_explicit_selection_for_undo_redo` | 135.316 | 共有Appロック / 実DB fixture / 入力・状態遷移 |
| 23 | `app::rating_membership_tests::rating_undo_grid_unadmitted_keys_and_automatic_cursor_moves_keep_held_restore` | 130.129 | 共有Appロック / 実DB fixture / 入力・状態遷移 |
| 24 | `app::section375_tests::section1375_automatic_origin_survives_match_diff_restart_resume_and_defer` | 129.707 | 共有Appロック / 実DB fixture / 入力・状態遷移 |
| 25 | `ui_fullscreen::page_turn_submission_tests::page_turn_actual_wheel_producer_overrides_unrelated_key_identity` | 128.418 | 共有Appロック / 実DB fixture / 入力・状態遷移 |
| 26 | `ui_fullscreen::page_turn_submission_tests::page_turn_actual_root_close_is_resolved_before_continuation_capture` | 127.622 | 共有Appロック / 実DB fixture / 入力・状態遷移 |
| 27 | `ui_fullscreen::page_turn::permission_service_regression_tests::permission_service_handlers_pdf_zip_automatic_and_composed_turn_on_receipt` | 127.411 | 共有Appロック / 実DB fixture / 入力・状態遷移 |
| 28 | `ui_fullscreen::page_turn_submission_tests::page_turn_actual_navigation_waits_for_adopted_flat_then_bookmark_uses_new_page` | 126.454 | 共有Appロック / 実DB fixture / 入力・状態遷移 |
| 29 | `ui_fullscreen::page_turn::slideshow_regression_tests::slideshow_regression_short_interval_and_disabled_animation_keep_flat_cadence` | 124.870 | 共有Appロック / 実DB fixture / 入力・状態遷移 |
| 30 | `ui_fullscreen::page_turn::slideshow_regression_tests::slideshow_regression_expired_outgoing_deadline_turns_and_preserves_full_display_interval` | 124.476 | 共有Appロック / 実DB fixture / 入力・状態遷移 |

補足:
- `raw::tests::all_cc0_samples_info_develop_and_preview_orientation`: **123.108秒**。CC0実ファイル・LibRawフル現像・プレビュー照合。
- `video::tests::real_decoder_eof_full_loop_preserves_single_tail_burst_per_epoch`: **79.860秒**。実FFmpeg・2 sample rate×6 WAV/MKV・各3 EOF loop・5ms callbackの実時間 pacing。
- section207 snapshot label: **110.036秒**、reported controls: **120.004秒**。それぞれ24 / 12ケースとApp・font・egui準備。
- `src/app/tests.rs` の sleep は主にworker完了を待つ1 / 2 / 5 / 10msの条件付きpoll。120ms固定待ちは1か所。
  既存collectionの `TestReadClock` はcollection固有であり、decoder・App初期化の時計を置換するものではない。
- `tests::all_cc0_sample_dimensions_match` は本体libではなく `libraw-sys` のテスト。上の13,208件と順位には含まれない。
- テスト内の子プロセスがpretty形式の別集計をstdoutへ出す。JSONの本体suite終端と個別testイベントを集計し、子の件数を二重計上しない。

### 主要候補の単独実行

同じ実行体を1 thread・exact filterで実行し、9成功 / 0失敗（73.627秒）。
ログ: `target/test-speed-isolated-before.jsonl` / `target/test-speed-isolated-before.stderr.log`。

| テスト（末尾名） | 24並列の全件測定 | 単独実行 |
| --- | ---: | ---: |
| rating_undo_grid_unadmitted_keys_and_automatic_cursor_moves_keep_held_restore | 130.129 | 2.856 |
| section1375_automatic_origin_survives_match_diff_restart_resume_and_defer | 129.707 | 1.928 |
| shared_navigation_fixture_uses_an_explicit_no_sidecar_profile | — | 0.184 |
| raw_blocked_preview_settles_navigation_and_folder_lock_with_or_without_rendition | 251.473 | 6.851 |
| still_seek_f4_screen_last_pixel_closes_strip_with_real_geometry | 286.216 | 38.072 |
| still_seek_overlay_requests_survive_continuous_landing | 93.349 | 2.463 |
| section207_production_layout_all_controls_and_positions_keep_input_usable | 138.852 | 7.454 |
| section207_reported_controls_keep_left_input_right_order | 120.004 | 6.518 |
| section207_snapshot_label_keeps_input_minimum_order_and_panel_bounds | 110.036 | 7.290 |

100秒超のAppテストが単独では2〜3秒で終わる例を確認した。警告回数・全件測定の順位だけで
通常の回帰テストをignoreへ移すのは適切ではない。F4の180ケース、section207の準備反復、
実デコーダ・全RAW sampleが次の検討対象であり、改善は未実装。

## 作業B: 高速化と全体ゲートの維持

**状態: 本体全件・台帳HIT・最終test-fullが成功、実装と自動検証を完了。** 前回のEOF原因判定は以下の設計判断で訂正する。
テスト修正は `dfd01d4a6`、runner 4本は `d266be9c2` としてOpusがcommit済み。
以後もエージェントはcommitせず、追加のEOFテスト修正・config・文書を作業ツリーへ残す。

Aの報告はOpusが `b9bf6c578` としてcommitした。続行依頼により、以後はcommitせず
作業ツリーに変更を残す。Git管理領域の書き込み制限は続行の停止条件にしない。

### B1: nextestのプロセス分離

利用者が導入した `cargo-nextest 0.9.148` を使用（エージェントによるinstallなし）。
`cargo nextest run -p mimageviewer --lib --color never --no-tests fail`、
通常test profile・featureなし・24並列で **13,146成功 / 0失敗 / 59 skipped**、exit 0。
実行 **449.106秒（7分29.106秒）**、command全体452.304秒（compile 0.75秒等を含む）。
Aの1,710.943秒から **73.75%短縮、約3.81倍**。外部負荷・cacheの変動はあるが、
並列数・Cargo profile・native/RAW fixtureは同じ。観測したCargoは今回のrunnerだけでrustcはなし。
ログ: `target/test-speed-nextest-b1.log` / `target/test-speed-nextest-b1-summary.json` /
`target/test-speed-nextest-b1.junit.xml` / `target/test-speed-nextest-b1-load.json`。

件数差3件は、次の関数に `#[test]` が二重指定されていたことによる。
libtestの `--list` に同一名が各2回現れ、nextestの一覧は名前単位なので各1件だった。
一覧の**テスト名の集合は完全一致**、ignoredも59件で一致した。

- `app::tests::favorite_adjustment_defaults_tests::the_info_panel_lock_and_open_belong_to_one_viewer_context_each`
- `materializer::tests::the_fingerprint_separates_requests_that_bake_to_different_depths`
- `panorama::tests::only_a_single_page_of_360_material_may_enter_the_view`

重複した属性だけを各1行除去した。関数・assert・入力・分岐は変更しない。
以降の正規件数は **13,205件＝実行13,146＋ignored59**。
修正対象の両ランナーによるexact実行はどちらも **3成功 / 0失敗**。
ログ: `target/test-speed-duplicate-nextest.log` / `target/test-speed-duplicate-libtest.log`。
最後のcargo-test gateでも本体は13,146成功 / 59 ignoredとなり、nextestの実行・成功・ignored件数が一致した。

初回B1の失敗は0件。`current_exe`でhelperを起動するlogger・log writer・
AI runtime等も全件実行で通過した。DLLはAと同じtest executable隣のFFmpeg DLLを使用。
各testのcwd・TempDir・環境変数の扱いを変える修正は不要だった。
固定名の一時GIFを使う1件も通過し、他testとの衝突は観測していない。

C1経由の次の全件試行（priority設定あり）は **378.345秒、13,144成功 / 2失敗 / 59 skipped**、
exit 100で、成功台帳は作られなかった。ログは `target/test-speed-c1-full.log`、
`target/test-lib-full/runs/20261015T001006214Z-97d24f96/`。

- `explicit_quarantine_publishes_all_local_work_before_reopening_admission`:
  Appが隔離完了を受け取ると直ちに置換journalの保存を始めるため、その後の
  `!journal.exists()` は保存workerと競合していた。既存の `task.join_terminal()` で
  隔離workerを待ち、Appの完了採用前に元journal消失・隔離ファイル1個・元byte一致を確認する。
  その後に完了採用・Waiting・全3jobの保存確認を行う。元のassertはすべて維持した。
- `multiwindow_scenario_collection_order_full_mode_control`:
  full-modeのcollection表示中、期待画像がNoneになる失敗。2件の20回stressは40実行すべて成功したが、
  24processでこのscenarioを96回走らせると11件失敗した。既存loggerで
  `fullscreen: main focus guard closing session` を確認した。driverが全画面open後もROOT focusedと
  報告し続けるため、500ms grace後の製品ガードが正しく閉じていた（slideshow開始前にも再現）。
  テストのopen helperで既存fullscreen viewportへfocusを移し、そのviewportでpaintを確認する。
  製品ガード・タイマー・待機期限・期待画像は変更しない。調査用logger設定は差分から除去した。

focused log: `target/test-speed-failure-focused.log`、
負荷再現: `target/collection-order-load/summary.json` と同directoryの個別log。
診断log: 同directoryの `diag-case-85.log` / `diagnostic-73168.log`（500ms focus guardの証拠）。
修正後は対象2件×20回＝40実行が成功（`target/test-speed-failure-focused-final.log`）。
同scenarioの24並列・96回も **96成功 / 0失敗、wall 12.714秒**
（`target/collection-order-load/fixed-summary.json`）。
修正後のlibtest `--list` は重複なし13,205件、元のテスト名集合との一致を再確認した。

次のC1全件試行は **355.441秒、13,143成功 / 3失敗 / 59 skipped**、exit 100
（command wall 359.693秒）。元の2件は成功したが、以下を検出した。
ログ: `target/test-speed-c1-final.log`、
`target/test-lib-full/runs/20261015T003150386Z-76a865e8/`。

- `multiwindow_i2_last_endpoint_and_mixed_inheritance_affect_real_paint`:
  previewがpaint済みでもpending final loadは残り得る。12 frame打ち切りでstable前にbaselineを
  読んでいた。park後と同じ `stable_content` 条件とpaintの両方を10秒期限内で待つようにした。
  painted page数・位置・before/after状態・I2 paint一致のassertは維持する。
- `checking_publishes_a_proof_only_after_matching_owner_install`:
  10,000回のyieldでworker待ちを打ち切っていた。回数はworker完了の保証にならないため、
  元のproof条件を10秒期限内で待ち、sidecar install・proof reuseの全assertを維持する。
- `real_decoder_eof_full_loop_preserves_single_tail_burst_per_epoch`:
  `mid4ms.mkv` / 48kHz / serial 1が **95,664 frames、期待96,000**（336 frames欠落）。
  EOFの製品分岐が `processed/raw/queued < 20ms` と `quiet >= 48ms` でseekと
  `clear_audio_output_buffer()` を行うことを確認した（`src/video/mod.rs` のnative EOF分岐）。
  callbackとtickを同一threadで固定量ずつ模擬したため、UI側のスケジューリング遅延を
  デバイス停止として扱っていた。前回の製品不具合という解釈は以下の設計判断で訂正する。

#### EOF模擬の設計判断と修正（Opus、続行依頼）

製品ではcpal callback threadが実時間でprocessed bufferを消費する。UI tickが48ms以上
遅れても、残り10msはその間に消費済みとなる。callback自体が48ms以上止まる場合は
既に音声が途切れており、その場合の末尾10ms破棄は製品の想定内とする。製品EOFの変更は行わない。

前回の60ms停止診断（processed=0.010秒、quiet=65.0448ms、audible PTS=1.990秒、
95,520/96,000 frames）はデバイス停止の再現だった。ログ
`target/test-speed-eof-diagnostic.log` と `target/test-speed-eof-stall-diagnostic.patch` は
履歴証拠として残すが、UI遅延だけで製品が音声を欠落させる証拠とは扱わない。

テストの `capture_real_eof_full_loops` だけを変更し、前回callbackからの実経過nanosecond×rateを
要求frame数へ変換する。余りを次回へ持ち越し、44.1kHzでも端数を失わない。要求bufferは
最大100ms分に制限し、長い経過時間は同じcallback APIへの複数要求で消費する。
未処理の経過frameを捨てず、callbackをpresenter/tickより先に呼ぶ。
製品API・clock hook・EOF判定・96,000 framesの期待値とexact-length assert・入力素材・
各3周・PCMおよび全callback出力のバースト検査は維持する。
`threads-required`による単独実行・retry・skipは採用しない。

独立レビューP2-1では、旧模擬がtick→callbackの順だったため、末尾10msがprocessedに
残ったtickで静寂判定を開始し、判定期間中にデバイスが鳴らし切る経路も通っていたと指摘された。
現在の実時間比例・callback先行の全周回テストは負荷に依存しない一方、この部分残量経路を通る保証はない。
そこで既存の全周回テストを維持し、別の1テスト
`real_decoder_eof_partial_tail_drains_during_quiet_before_loop_seek`で決まった手順を検査する。
実decoder/pumpの`tail10ms.wav`（48kHz、2秒）をcallbackで95,520 framesまで消費し、
EOS tail処理の完了後も480 frames（10ms、0 < processed < 20ms）が残ることをassertする。
production tickでquiet_sinceの設定・seek未発行を確認し、callbackで残り480 framesを消費する。
その後だけ既存`backdate_eof_quiet_for_test(49ms)`を呼び、production tickのseek serial増加、
PCMのexact length 96,000 framesと元の末尾burstを検査する。静寂期間は実sleepで作らない。
新hook・製品コード・fixtureの変更はない。

callbackを挟まず10ms残したまま49msを経過させるケースは、デバイス自体の停止であり、
Opusの設計判断で末尾破棄を想定内とする。旧テストが検査した「判定期間中に実際に鳴らし切る」
経路とは異なるため、その停止ケースを欠落なしの回帰テストには追加しない。

実時間比例への変更だけで単独nextestは75.123秒で成功した。
続く負荷試験ではEOF 20processと音楽解析24processを同時実行し、CPU使用率100%を観測。
EOFは8成功 / 12失敗、負荷側24件は成功（`target/test-speed-eof-load/`）。
12失敗はすべてPCM長ではなくFirstFrameReadyの即時try_send assertだった。
製品presenterはbounded event queueが満杯なら通知を保持して後続で届けるのに対し、
模擬presenterは即時成功を仮定していた。既存 `drain_engine_events()` で実consumerを進め、
同じ通知の到達を元の20秒期限内でassertするようにした。通知を落とす・成功扱いする変更はなく、
テスト自体のretryでもない。製品のpending通知・event処理は変更しない。

この修正後、同じEOF 20process＋音楽解析24processの負荷で **EOF 20/20成功**。
再びCPU使用率100%を観測した（`target/test-speed-eof-load-final/cpu-load.json`）。
実行体をexact指定で1testずつ別processへ起動し、nextestと同じ分離方法で合計720 epochを検査した。
負荷側も24/24成功。EOF各回は約80.8〜83.2秒、44process全体wall 186.408秒。
結果は `target/test-speed-eof-load-final/summary.json` と各exact実行logに保存した。

その後の本体全件は459.176秒、13,145成功 / 1失敗 / 59 ignored、exit 100
（`target/test-speed-c1-complete.log`、run `20261015T010620695Z-5705a8d8`）。
EOFは76.047秒で成功。失敗は `multiwindow_scenario_b_activation_keeps_singleton_paint` の
`stable_content(...).expect("active paint is stable")` で、前回のI2 endpointと同じ
preview paint完了≠final load完了という前提の取り違えだった。
兄弟ルートを点検し、singleton・endpoint・白companionのactive/activatedの計4か所を
共通のtest helper `stable_paint_frame` に揃えた。paint（必要な白companionを含む）と
既存 `stable_content` が両方readyになるまで10秒期限で待つ。元のpage数・配置・
owner状態・before/afterのI2一致assertを維持し、製品述語やviewport経路は変更しない。
関連3件（singleton、endpoint、白companion）のnextest 20回stressは **60実行すべて成功**、
88.963秒（`target/test-speed-stable-paint-focused.log`）。fmt / diff checkも成功。

前回の他2件の修正後focusedは各20回、計40実行すべて成功
（`target/test-speed-last-focused.log`、54.409秒）。今回のEOF修正後の負荷検証・全件結果は上記と最終結果節を参照。

### B2: 長いテストを先行実行

B1で60秒を超えた4件は、物理走査239.307秒、RAW181.395秒、音楽合成信号98.874秒、
real decoder75.362秒。F4の180ケースは59.967秒であり、検証内容を縮める変更はしない。
終盤に残った音楽・decoder・RAWを含む上の4件を `.config/nextest.toml` でpriority 100にし、
他testと並行して早く開始する。時計・fixture・反復・期待値を変えず、ignore追加もない。
この設定での全件確認はC1の本体実行と兼用した。
priority設定後の378.345秒／355.441秒はともに失敗を含むため、成功時の高速化結果には採用しない。
scan / RAW / 音楽は最終試行で214.033 / 158.138 / 104.948秒で先行完了しており、
その時点では失敗を含むため、設定の最終検収は保留した。
続行後の全件ではF4が最後の1件として79.345秒かかり、459.176秒で完了した。
そこで5件目としてF4も同じpriorityへ追加した。180ケースの入力・反復・assertは変更しない。
成功した最終全件ではEOF 78.308秒、F4 90.247秒、音楽202.908秒、RAW268.661秒、
走査296.578秒で完了した。5件とも全体422.185秒より前に終了し、F4の終盤単独実行を解消した。
負荷変動があるためpriority単独の短縮率とは断定しないが、critical pathの尾を避ける効果を確認して維持する。

## 作業C: 実行道具の検証

PowerShell 5.1、追加4スクリプトはASCIIのみ。構文parse・ASCII検査成功。
実nextest/Gitと使い捨て小規模crateを使う `scripts/test-test-tools.ps1` は成功。
作業ツリー・indexを変更しないfingerprintについて、staged / unstaged・tracked削除・
untracked Unicode path・ignored RAW fixtureを検出し、target生成物では変わらないことを確認した。
Windows標準CNGのSHA-256既知vectorも確認。全repoの識別子計算は **1.465秒**。

確認済み:

- C1: 初回MISS、同じ状態でHIT（run directoryが増えない）、差分時MISSと再実行、`-Force`、feature変更。
- C1: 実行件数が閾値未満ならexit 2、0件ならexit 4、失敗ならexit 100。
  失敗は記録せず再呼出しもMISS。既存成功の後のforced failureも旧成功を再利用しない。
- C2: module filterは2件、integration targetは1件、他workspace crateは1件で成功。
  0件一致はexit 4、広域 `src/app/tests.rs` はexit 2で明示案内、選択なしはexit 4、repo外pathはexit 2。
- C2実repo: `-Path src/activity_gate.rs` は8件成功（0.445秒）。
  `-PlanOnly` の既定Git差分検出は `.config/nextest.toml` と `src/app/tests.rs` を広域と表示しexit 2。

fixture/log: `target/test-tools-regression-210c65bb10414c1ab2b8c29293d192e6`、
`target/test-speed-tools-regression.log`、`target/test-speed-focused-actual.log`、
`target/test-speed-focused-changes.log`。初期の実repo C1は失敗を記録せず、上記の修正後に
全件成功・receipt作成・同一状態のHITを確認した。HITは3.022秒、run directory増加なし。
実repoで無関係な差分を作って全件を繰り返す確認はせず、差分時のMISS/再実行は小規模fixtureの
実行証拠を再利用する。

識別範囲と検知しない変更、使い方は `docs/development-build-and-test.md` の
「nextest と成功台帳」を参照。各runは固有のconfig・JUnit・stdout/stderrを持ち、
別実行のJUnitを成功の根拠にしない。計測出力である本報告だけはsource hashから除外する。
Git共通directoryへの書き込みや別worktree共有は行わない。

## 最終ゲート・残課題

EOFの設計判断は上記のとおり確定し、テスト側の模擬だけを修正する。
本体全件・実repo台帳HITの確認後に、変更していない `scripts/test-full.ps1` を最後に**1回だけ実行**し、
**PASS、exit 0、3,053.825秒（50分53.8秒）**で完了した。
command: `powershell -NoProfile -NonInteractive -File scripts/test-full.ps1 -SuppressCrashDialogs`。
crash dialog抑制はこのprocessと子だけに適用され、終了時に元のerror modeへ復元された。

- workspaceのunit・補助bin・integration: 成功。本体libは13,146成功 / 0失敗 / 59 ignored、2,118.17秒。
  `ui_snapshot` integrationも177件成功。nextestと本体の実行・成功・ignored件数が一致した。
- doctest gate: 成功。現在は実行0件・既存ignored 3件（本体）。新たなignoreは追加していない。
- vendor: egui **25**、egui-winit **29**、egui-wgpu **11**、eframe **18**、すべて成功。
- ログ: `target/test-speed-test-full-final.log`、summary: `target/test-speed-test-full-final-summary.json`、
  doctest内訳: `target/test-speed-test-full-evidence.json`。

未解決の実装事項はない。製品コード・test hook・入力fixture・exact-length assert・周回数は維持し、
新しいignore・単独実行予約・テストretryは追加していない。失敗した初期試行と修正経緯は上記に残した。
launcher unit testのcompileに必要な埋め込みPE 3本は
`C:\home\mimageviewer\target\release` の既存ファイル（2026-10-12）を実コピーした。
test fixtureとしての埋め込み・展開確認だけに用い、起動せず、現行sourceの確認用binaryとは扱わない。
製品runtimeの変更はなく、実機確認用binaryのbuild・UI操作は不要。

test-fullをnextestへ寄せる場合は、workspace / integration / pack builderに加えて
workspace-excluded vendor 4 graphも個別に移す必要がある。doctestはnextest対象外なので
`cargo test --workspace --features pack-build-tools --doc` 相当を別gateとして残す。
現在のdoctestは0実行 / 3 ignoredだが、将来追加される例を取り落とさないためにも分離したcargo gateが必要。
本体libの成功だけでは他crateのprocess-global状態・固定temp path・native helper・
child process・DLL探索・GPU並列負荷の等価性は証明できない。全graphでテスト名・ignored・
件数を突合し、同じ自動gateで失敗することを確認する段階的移行が必要。
今回は移行せず、従来gateの証拠を維持する。
仕様: [nextest running](https://nexte.st/docs/running/)、
[JUnit](https://nexte.st/docs/machine-readable/junit/)。

CLAUDE.mdは未編集。Opus側で必要なら、既存の無filter本体lib実行例を
`scripts/test-lib-full.ps1` へ揃え、最終cargo-test gateの例は維持する。

## 独立レビューP2対応（ec0eeebff後）

Opusが既存変更を8 commitへ整理した後の追加対応。製品コード・CLAUDE.mdは変更せず、commitしない。

- P2-1: 上記の決定的な部分末尾テストを1件追加。既存の全周回・実時間比例テストは変更しない。
- P2-2: `.cargo/config.toml` の`[env]`キー（文字列／inline table、`[env.NAME]`形式も含む）を
  自動で収集し、process環境の未設定／値を台帳へ反映する。現在のFFMPEG_DIR・LIBSQLITE3_FLAGS、
  既存のRUST/CARGO/NEXTEST/MIV/MIMV系・LIBCLANG_PATH等を含む。値はhashのみ保存する。
  解釈できないenv宣言は成功再利用を止め、警告して通常実行する。
- P2-3: sourceの生成物除外は維持し、native runtime識別子を台帳キーへ追加する。
  Cargo target directoryの指定profile直下・depsとtarget triple配下の同profileを調べ、
  FFmpeg 6本を含むnative DLLのパス集合・全byteを照合する。Cargoの16桁hash付きRust DLLは除外する。
  削除・差し替え・追加で識別子が変わり、実行中に変わった場合も成功を記録しない。
- P2-4: 広域／対応付けできない変更を1つでも含めば、その全パスを表示してexit 2。
  `test-lib-full.ps1`と必要な専用検査を案内し、残りのmodule等だけを走らせて成功にしない。
  文書のみもこの扱いとし、変更なし／対応filterの0件一致は従来どおりexit 4。

追加EOFテストの単独nextest stressは **20/20成功、12.735秒**。
実repoのForce全件と並行したnextest stressも **20/20成功、17.017秒**。
起動時に全件側の7プロセス以上を待ち、反復中のsnapshotで本体lib test実行体21プロセスを確認した。
load時も各反復で部分残量・quiet開始・残量消費・seek・exact lengthをすべて検査している。
ログ: `target/test-speed-p2-eof-alone.log` / `target/test-speed-p2-eof-load.log`、
並列snapshot: `target/test-speed-p2-eof-load-start.json` / `target/test-speed-p2-eof-load-cpu.json`
（後者のCPU率はWMI権限不足で未取得、process数は取得済み）。

`scripts/test-test-tools.ps1`は **PASS、exit 0**。実Git/nextestの使い捨てcrateで、
configから自動収集する任意名2種類を含む環境変数10種類について、変更→MISS・再実行、同値→HITを確認した。
FFmpeg 6本それぞれの内容交換・削除もMISS・再実行を確認した（fake DLLはロードしない小規模crateのみ）。
選択できる`src/foo.rs`と未対応入力の混在12ケースは、すべて該当pathと全件案内を表示してexit 2、
nextestのrun directory増加0。既存のmodule/integration/workspace選択、0件一致exit 4、
失敗・件数不足・force失敗後の旧成功無効化・index非変更も通過した。
実repoの`test-focused.ps1 -PlanOnly`も、今回の文書・scriptsの全6パスを表示してexit 2、
`src/video/mod.rs`だけの部分実行を行わないことを確認した
（`target/test-speed-p2-focused-actual.log`）。
ログ: `target/test-speed-p2-tools.log`、fixture:
`target/test-tools-regression-33efdf55b9754d93bf343b66283b8e09/`。
PowerShell構文parse・ASCII検査、`cargo fmt --check`、`git diff --check`も成功。

最初のForce全件は **399.616秒、13,146成功 / 1失敗 / 59 ignored、exit 100**。
source `62256f226ce5b8ae242b175bf59308cc09bcc401af2a3d8b40bd077c77717ed6`、
run `20261015T024050444Z-7f1b54a1`、ログ`target/test-speed-p2-full.log`。
追加EOFテストと既存全周回EOF（77.773秒）は成功した。失敗は
`embedded_similar_move_update_pump_gives_same_frame_page_navigation_priority`のcancel assertで、
成功台帳は作られなかった。

同テストは単独30/30成功だったが、24プロセス・96回で27成功 / 69失敗となった。
一時的なテスト内logger診断でも53成功 / 43失敗となり、失敗logで
`all keyboard input is now held by a dialog: sidecar_restore`を確認した。
初期updateを1フレームしか進めない準備helperが起動時の非同期sidecar復元を残し、
検査用sceneへ置換した後のArrowDownを製品が正しく保留していた。
`settle_root_app_update_fixture`を、使い捨ての空startup folderを開き、
初期navigationとsidecar復元がproduction updateで完了するまで10秒期限内で進める形に修正した。
共通helperを使う兄弟5テストに同じ準備を適用し、元のkey・controlled scan・cancel・
遷移先・項目一致assertは維持する。製品ガード・新hookの追加はなく、診断用loggerは差分から除去した。
初期再現log: `target/test-speed-p2-navigation-load/`、診断log:
`target/test-speed-p2-navigation-diag/001.log`等、単独log: `target/test-speed-p2-navigation-alone.log`。
修正後の同helper利用5件×20回は **100実行すべて成功、15.159秒**
（`target/test-speed-p2-navigation-fixed.log`）。失敗した1件の24プロセス・96回も
**96成功 / 0失敗、6.790秒**（`target/test-speed-p2-navigation-fixed-load/summary.json`）。

修正後の検証sourceは `89ea39185c5ba2ef1e47ed1043cb0c3e6c6c337d6d063d7ea7c6c407e30ef74b`。
`scripts/test-lib-full.ps1 -Force`は **PASS、exit 0、373.979秒（6分13.979秒）**、
**13,147成功 / 0失敗 / 59 ignored**（合計13,206件）。既存13,146件＋追加EOF 1件で、ignoredは不変。
wrapper全体は380.998秒。元の作業A 1,710.943秒に対して78.14%短縮、約4.58倍だが、
並列負荷の変動も含む比較であり今回のP2修正だけの効果とは扱わない。
ログ: `target/test-speed-p2-full-verified.log`、run `20261015T025951716Z-c3b811d1`。
成功receipt:
`target/test-lib-full/1ca6cfc03ec9b9d9d82ab185bbb600308d28d96ad1711cc9a682d767c32843e6.json`。
既存EOF全周回も76.710秒で成功。実行前後のsource/environment/native runtime一致を確認して記録された。

同一状態の次回呼び出しは **HIT、exit 0、3.080秒、新規run directory 0（6→6）**。
ログ: `target/test-speed-p2-hit.log` / `target/test-speed-p2-hit-summary.json`。
初回の失敗を成功へ読み替えず、テスト準備を直したsourceで全件成功を検証した。
P2の未解決事項はない。依頼により`test-full.ps1`は再実行しない。
前節の最終gateは追加テストより前の証拠として維持し、今回の変更を検証した結果とは区別する。

### Opusへの未コミット単位

commit・masterへのmerge・pushは実行しない。以下の論理単位で作業ツリーに残す。
共通helperが台帳・focusedの両方を持つため、runnerとその回帰確認を1単位にまとめる。

| ファイル | commitメッセージ案 |
| --- | --- |
| `src/video/mod.rs`（test module内のみ） | `test: Cover partial EOF tail draining before loop seek` |
| `src/app/similar_navigation_tests.rs`（test moduleのみ） | `test: Settle isolated startup before similar navigation input` |
| `scripts/test-tools-common.ps1`, `scripts/test-lib-full.ps1`, `scripts/test-focused.ps1`, `scripts/test-test-tools.ps1` | `test: Harden success identities and reject incomplete focused selections` |
| `docs/development-build-and-test.md`, `docs/test-speed-report.md` | `docs: Record review fixes and test identity boundaries` |

## 全体ゲートのnextest移行（2026-10-16）

**状態: 完了。依存不足を解消して通常Cargo homeで再開し、旧／新gateとも完走。全graphの名前・実行・成功・ignoredが一致。**

対象は `full-nextest` worktree（基準 `21673c767`、HEAD `9b4299c13` はbrief追加のみ）。製品コード・CLAUDE.md・依存バージョンは
変更しない。`test-full.ps1` のworkspace（`pack-build-tools`）とvendor 4 graphをnextestへ移し、
workspace doctestは同じfeatureの `cargo test --doc --no-fail-fast` として独立段に残す。
standalone vendorもルートの `.config/nextest.toml` を明示指定する。
各nextest段はdefault filterを無視し、既存ignored以外の全件、retry 0、段内no-fail-fast、
0件は失敗とする。各段の非ゼロ終了で後続を止め、未導入時はinstall方法を案内して終了する。

### 完走時間と測定条件

| gate | exit | 全体の壁時計時間 | 成功 / 失敗 / ignored |
| --- | ---: | ---: | ---: |
| 旧cargo test gate（再開後の完走1回） | 0 | **2,678.144秒（44分38.144秒）** | 14,596 / 0 / 66 |
| 新nextest + doc gate（最終1回） | 0 | **491.718秒（8分11.718秒）** | 14,596 / 0 / 66 |

今回の実測は **81.64%短縮、約5.45倍**。同じソース・通常test profile・`pack-build-tools`、
logical CPU 24、テスト並列数の環境変数上書きなし。buildだけ `CARGO_BUILD_JOBS=1`。
`CARGO_HOME`／`CARGO_TARGET_DIR` は未設定で、通常のCargo homeと各graphの既定targetを使った。
全体時間はbuild／metadata／出力を含む。旧gateは並行した一覧準備のegui-winit初回build
（Cargo表示1分23秒）によるartifact lock待ちも含む（待ち時間のみは未計測）。新gateは
準備済みcacheを使うため、厳密な同一cache条件の
benchmarkではない。負荷・cacheで絶対値は変わるが、全検査範囲を維持した実際のgate時間である。
旧本体libは13,217成功／59 ignored、2,316.08秒。新workspace全体は14,513成功／63 ignored、
464.048秒だった（対象範囲が異なるため、この2値だけの速度比は出さない）。

コマンドは旧script保存版／新 `scripts/test-full.ps1` をそれぞれ
`powershell -NoProfile -NonInteractive -File <script> -SuppressCrashDialogs` で実行。
新gateだけ結果保存のため `NEXTEST_FINAL_STATUS_LEVEL=all` を指定した。
通常のslow警告・重い5件の先行実行・retry 0は維持する。
両gateともPASS・error mode復元を記録し、強制再試行や個別失敗の成功扱いはない。
実行体隣のnative DLL識別子も実行前後で同じ
`7731f6994704e03105591acdee5e6e0c2f19a804a02e1b1e576cd69c3be72262`。
ログ／時間: `target/full-nextest-evidence/before-complete.log`・同summary、
`after.log`・同summary。graph別JUnitは同directoryの `after-*.junit.xml` に保存した。

### error modeとスクリプトの回帰

PowerShell 5.1.26100.9711 / cargo-nextest 0.9.148の専用・非対話probeで、
親の `GetErrorMode()` と、実nextestテスト子、その子が起動するhelperの値を照合した。

| 条件 | PowerShell親 | nextestテスト子 | helper |
| --- | --- | --- | --- |
| 通常 | `0x8001` | `0x8001` | `0x8001` |
| 必須bit `0x3`を除く対照 | `0x8000` | `0x8000` | `0x8000` |
| suppression | `0x8003` | `0x8003` | `0x8003` |

各条件2件、合計6件成功、exit 0。finally後の親も元の `0x8001` に一致した。
必須bitの継承を直接検査したもので、実クラッシュやダイアログを発生させる検査ではない。
現行のSetErrorMode／復元処理を維持でき、追加wrapperやWER設定変更は不要。
ローカルのnextest-runner 0.126.0ソースでも、通常のCommand→Tokio spawnを使用し、
Windowsのerror modeをリセットするcreation flagやAPI呼び出しはない。
証跡と再現用crate／scriptは `target/full-nextest-evidence/error-mode-probe/`。

`powershell -NoProfile -File scripts/test-release-build-safety.ps1` はPASS、exit 0。
native cargo stubで通常成功・suppression成功と、version確認／workspace／doc／vendor 4段の
全7か所の失敗を検査した。失敗コード37の維持、retry／後段実行なし、子への必須bit継承、
親mode復元、未導入時の `cargo install cargo-nextest --locked` 案内を確認した。
共通の `test-tools-common.ps1` は変更しない。

### 測定の準備

初回の旧gate起動はTurboJPEGのMSBuild `--parallel 24` でコンパイル失敗し、テストは未実行
（exit 101、97.013秒）。以前の測定と同じく、生成済みnative buildを
`cmake --build target/debug/build/turbojpeg-sys-b95e4463f170e2a1/out/build --target install --config Debug -- /m:1 /nr:false`
で準備した。ツール導入や製品・依存ソースの修正は行わない。
ログ: `target/full-nextest-evidence/before-build-failed.log` と同summary。
以後の比較はbuild並列数だけ `CARGO_BUILD_JOBS=1` とし、テスト並列数の既定24は維持する。

### 一覧・実行結果の突合

`compare_inventory.py` は旧scriptの各selectorを確認し、`cargo test --no-run --message-format json`
のtest artifactから各実行体の `--list` と `--ignored --list` を採取する。nextest側は同じselectorの
`cargo nextest list --message-format json --ignore-default-filter` を使い、package ID・target種別・
binary名・テスト名・ignored指定を比較する。空のtest binaryも対象に含める。
nextest一覧の `mismatch: ignored` は既存ignoredの正常な除外として照合し、それ以外の除外は失敗とする。

| graph | 旧: 実行 / 成功 / ignored | 新: 実行 / 成功 / ignored | 名前・指定・結果の照合 |
| --- | ---: | ---: | --- |
| workspace（54実行体） | 14,513 / 14,513 / 63 | 14,513 / 14,513 / 63 | 全14,576件・空実行体を含め完全一致 |
| vendor/egui | 25 / 25 / 0 | 25 / 25 / 0 | 完全一致 |
| root graph egui-winit | 29 / 29 / 0 | 29 / 29 / 0 | 完全一致 |
| vendor/egui-wgpu | 11 / 11 / 0 | 11 / 11 / 0 | 完全一致 |
| vendor/eframe | 18 / 18 / 0 | 18 / 18 / 0 | 完全一致 |
| workspace doc（12 package） | 0 / 0 / 3 | 0 / 0 / 3 | 空packageを含め完全一致 |
| 合計 | **14,596 / 14,596 / 66** | **14,596 / 14,596 / 66** | 差分0件、全graph失敗0件 |

証跡: `target/full-nextest-evidence/inventory/workspace/comparison.json`、同directoryの
旧／新inventoryとraw一覧、`inventory-resumed/summary.json` と各graphの旧／新inventory・raw一覧。
一覧比較はテスト本体を実行せず、成功件数の証明には使わない。

実行結果は `compare_execution.py` で旧gateの各Cargo実行体の最終libtest集計と、新gateの
graph別JUnit／doc出力を照合した。子helperがstdoutへ出す集計や同名testは二重計上しない。
libtestの表示用 ` - should panic` だけを実名へ戻し、テスト名・成功／ignoredを全件照合する。
空binaryのnextest JUnit省略は一覧の一致で補い、testを含むbinaryの欠落は認めない。
`python target/full-nextest-evidence/compare_execution.py` はexit 0、`match: true`、errors 0。
再現用script、raw入力のhash、各binaryの最終集計・名前／状態は同directoryの
`execution-comparison.json` に保存。二重登録解消・新しいignore・説明できない差は0件。

### 依存不足による中断と再開の経緯

nextest 0.9.148は実行対象の列挙前に `cargo metadata --all-features` を呼ぶ。
vendor/eguiでは既存の通常featureのlibtest build／一覧は成功したが、metadata用の
`backtrace 0.3.76` のglobal Cargo sourceへの展開がsandboxの書込み制限で失敗した（nextest exit 102）。
registryのsrc／index／cacheだけを、reparse point 0件・日時保持で作業ツリー内の
`target/full-nextest-evidence/cargo-home/` へ実コピーして調べたところ、同lockfileの24版本の
sourceが未展開、うち21版本はarchiveもなかった。既存Cargoで取得を試みても
`addr2line 0.25.1` の `static.crates.io` 取得が `127.0.0.1:9` への接続失敗となった
（`CARGO_NET_OFFLINE=false`、`CARGO_NET_RETRY=0`、exit 101）。
ツールのinstall・lockfile／依存バージョンの変更・global cacheへの書込みは行っていない。

不足一覧: `target/full-nextest-evidence/cargo-home-egui-missing-sources.json`。
取得失敗: 同directoryの `cargo-home-egui-network-enabled-metadata.stderr.log` とsummary。
local Cargo homeで通常featureのegui `--lib --no-run` は14.06秒で成功したが、28 artifactsが
すべて再buildされたため、rootの測定条件へこの環境変更を広げていない。
別案の `--cargo-metadata` 明示経路は対象graphの等価性を別途検証する設計変更となるため未採用・未検証。

この停止条件の確定後、進行中の旧gateは所有するCargo→本体test executableの親子関係と
worktree内の実行パスを確認して終了させた。経過 **1,401.028秒（23分21.0秒、中断）**、
PowerShell exit `4294967295`。終了時の親error modeは元の `0x1` へ復元された。
`before.log`／`before-summary.json` は中断記録であり、製品テストの失敗や全件成功として扱わない。
停止時点では旧gateの完走はなく、移行後 `test-full.ps1` の最終一回は未実施だった。
前回の **3,053.825秒（50分53.8秒）** は履歴値として残し、今回の速度比には再開後に
完走した旧gateの2,678.144秒を使う。中断分や初回compile失敗をその時間へ加算しない。

その後、Opusがsandbox外でrootとstandalone vendor 3 graphに `cargo fetch --locked` を実行し、
各graphの `cargo metadata --locked --all-features` がexit 0になったと報告した。
lockfile・依存バージョンは変更なし。エージェントは**通常のCargo home**で再開し、
local Cargo homeは使用しない。再開後は全graphの一覧・実行結果が一致し、
旧／新gateとも各1回の完走でPASSとなった。

プロセス分離に伴うテスト修正は0件。製品／テスト本体の変更も0件。
独立Sol/xhighの最終レビューも **ACCEPT、修正必須指摘なし**。
ログ・JUnit・27入力のhash・比較処理を確認し、成功したgateの再実行は行っていない。
PowerShell構文parse・ASCII検査・fmt check・diff checkは成功。
共通部品は未変更のため `test-test-tools.ps1` の再実行は行っていない。
スクリプト・文書のみの変更であり、アプリ検証build・UI起動は行わない。
このbriefの実装・検証に未解決事項はない。

### 引き継ぐ論理コミット単位

commit／merge／pushは行わず、6ファイルを作業ツリーに残す。

| ファイル | commitメッセージ案 |
| --- | --- |
| `scripts/test-full.ps1`, `scripts/test-release-build-safety.ps1`, `.config/nextest.toml` | `test: Move complete release gate to cargo-nextest with separate doctests` |
| `docs/development-build-and-test.md`, `docs/release-checklist.md`, `docs/test-speed-report.md` | `docs: Record complete nextest gate coverage and timings` |

CLAUDE.mdの必須変更は見つからず未編集。AGENTS.md:248の「最終gateはcargo testのまま」という
旧記述は設計担当側で更新が必要（今回のbriefを優先し、同ファイルは未編集）。

## ファイルstatによるハッシュキャッシュ（2026-10-16）

対象: `ledger-stat-cache` worktree、製品コード・依存関係は変更なし。
本体worktreeでの既存測定は台帳HIT 63秒、うちsource計算49.9秒・21,247件・59.1 GB
（設計担当からの報告）。ignored `testimage/` を照合対象に残し、変更のないファイルの
SHA-256再計算を省く。DLL識別子・成功台帳の形式・source manifestの形式は維持した。

相対パス→サイズ・更新日時UTC ticks・作成日時UTC ticks・SHA-256・記録時刻を
`target/test-lib-full/source-hashes-v1.tsv` に保存する。PowerShell 5.1向けに
タブ区切りとDictionaryを使用し、パスはUnicodeやタブを壊さないBase64とした。
サイズ/更新日時/作成日時が一致し、更新日時が記録時刻より2秒超古い場合だけ再利用する。
記録時刻は内容を読む直前に採り、再利用時には更新しない。読み取り中にstatが変わった
エントリは保存しない。入れ子repositoryも同じ経路を通る。
通常ファイルのreparse pointはキャッシュせず従来どおり内容を読む。

まれな失敗は既定の割り切り方針: キャッシュの読み書き・形式検証に失敗したら警告し、
そのsource照合をキャッシュなしの全ハッシュで行う。自動再試行や回復状態は追加しない。
壊れた原本は失敗処理で削除・再作成しない。`-Force` の明示実行は、キャッシュを読まず
実行前後を全ハッシュし、正常に書ける場合は新しいキャッシュを保存する。

### 再現用fixtureと検証

```powershell
powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File scripts/test-test-tools.ps1 -Benchmark
```

Windows PowerShell 5.1.26100.9711、使い捨てrepositoryに21,247ファイル×64 KiBを実生成。
総量1,392,443,392 bytes（約1.39 GB）、20,000件はignored `testimage/flat/`、
1,247件はignored `testimage/nested/` 内の入れ子repository。Cargo等の入力4件を合わせ
source照合は21,251件。更新日時は1日前へ設定し、初回から非racy条件を満たす。
OSのファイルキャッシュは消去していない。「キャッシュなし」は今回のSHA-256キャッシュを
使わない意味であり、cold diskの測定ではない。台帳HITはPowerShell子プロセスの起動、
source/env/native識別子、JUnit照合を含むwall時間を計測する。準備用の1件テスト実行は別枠。
HIT各回はexit 0・同じsource・新規run directoryなしをassertする。

最終測定（リンク非キャッシュ化・公開`-Force`回帰を含む未コミット差分）:

| 対象 | 秒 |
| --- | ---: |
| source、キャッシュなし | 4.787 |
| source、キャッシュ初回作成 | 5.096 |
| source、キャッシュあり3回 | 2.993 / 2.975 / 2.980 |
| 台帳HIT全体3回 | **3.770 / 3.736 / 3.752** |

台帳HITは3回とも目標5秒以内。全条件でsource識別子は
`cf1ae86b8b66ff0fe644a6668b6444de755b4ddca686d119de86be406e9f17b5`。
最終コマンドは **exit 0、回帰全体PASS**。
ログ: `target/stat-cache-regression-final.log`。
fixture: `target/test-tools-regression-4e78bea217454978bac6c452d7f43dd1/target/stat-cache-benchmark/`。
その`target/measurements.json`と`target/hit-{1,2,3}.log`に数値・source・HIT結果を保存した。
初回も回帰PASS・台帳HIT 3.741〜3.842秒（`target/stat-cache-regression.log`）。
上記2点のスクリプト追補によって検証条件が変わったため最終版で再実行した。

回帰はキャッシュ有無の識別子一致、温まった入力の内容を読まないこと（排他ロックで検査）、
内容/サイズ変更、古い更新日時へ戻したサイズ変更、作成日時のみの変更、racyな同サイズ編集、
racyエントリの再照合、`ForceHash`、破損/切り詰め・キャッシュ読込/書込失敗を検査する。
既存のGit index無変更、ignored/nested入力、削除、新規Unicodeパス、台帳HIT/MISS、
native DLL追加/差替え/削除、環境、feature、失敗台帳、0件、focused選択の回帰も維持する。
シンボリックリンク作成はこのsandboxでは権限不足のため、既存のnested file-link実検査はskip。
変更した3本の`.ps1`はASCII以外0バイト、PowerShell 5.1の構文parseエラー0。
`git diff --check`も成功。
実装者とは別のGPT-6.1 Sol / xhighが3スクリプト・文書2本を独立レビューし、
**P1/P2指摘なし**。最終ログ・source一致・測定値を突合し、テストは重複実行していない。

### 検知範囲と引き継ぎ

サイズ・更新日時・作成日時をすべて保った内容変更は、非racyなエントリでは検知できない。
statを信頼するgitと同様の前提で、疑わしければ `test-lib-full.ps1 -Force` を使う。
公開`-Force`経路にも、同stat編集が通常HITした後で全ハッシュしてMISSになる回帰を追加した。
本体の59.1 GB・実画像での最終測定は利用者側の担当であり、この約1.39 GBのfixture値から
本体の絶対時間は断定しない。スクリプトと文書だけの変更のため製品全体gate・確認用build・
アプリ起動は行わない。

コミットは行わず、次の論理単位で作業ツリーに残す。

| 対象 | commitメッセージ案 |
| --- | --- |
| `scripts/test-tools-common.ps1`, `scripts/test-lib-full.ps1`, `scripts/test-test-tools.ps1` | `test: Cache source hashes by file stat for faster ledger hits` |
| `docs/development-build-and-test.md`, `docs/test-speed-report.md` | `docs: Document stat-cache limits and ledger hit benchmarks` |


## 停止テストの打ち切りと逐次ログ（§1.420、2026-10-23）

nextest 0.9.148で、通常は`period = "60s", terminate-after = 5`（300秒）、
priority 100の長い枠は`period = "120s", terminate-after = 5`（600秒）とする。
初回ddcaf460aでは直近6回の本体libだけを根拠に5件を選んだが、これはfull gate全体の根拠として不十分だった。
独立レビュー後にworkspace全targetとstandalone vendor 5実行、過去の本体lib JUnitを棚卸しし、
成功実行で60秒超を確認した12件へ割当を修正した。[追補の表](#review1420)に秒数・graph・選定根拠を示す。
通常300秒／長い枠600秒は維持し、grace-period等は変更しない。
打ち切られたテストの原因は別に扱い、上限の延長やretryで成功させない。

`Invoke-MivNextest`はstdout/stderrを同時に読み、受信した文字列をrun directoryへchunkごとにflushする。
初回の行読みを独立レビュー後に文字読みへ変更し、LF／CRLF／末尾改行なしをそのまま保存する。
終了前からSLOW行と名前を読める。終了時の末尾20行・exit code・JUnit集計・receipt条件は維持する。
Gitの呼び出しは従来どおり全文のStdOut/StdErrを返す。


### 初回ddcaf460aの変更ファイル

| ファイル | 要点 |
| --- | --- |
| `.config/nextest.toml` | 通常300秒／既存の長い5件600秒の打ち切り、根拠コメント。priority等は維持 |
| `scripts/test-tools-common.ps1` | nextestのstdout/stderrを同時に行読みし、runのlogへ逐次flush。Gitの全文戻り値を維持 |
| `scripts/test-test-tools.ps1` | 終了前の両stream flush、終了後の全文・exit codeを実子processで検査 |
| `src/pdf_loader.rs` | 製品の待ちループを受信1回の注入へ切り出し、3テストを回数の検査へ移行 |
| `src/metadata_transfer.rs` | 内部batch時計を注入、既存2件の時計固定、499/500msと次batchのcommit検査を追加 |
| `src/app/section375_tests.rs` | 製品と同じstack採用条件、自身のread完了待ち、監視通知の遅着を決定的に検査 |
| `docs/development-build-and-test.md` | 警告のみの記述を打ち切り方針へ変更、時間・完了検査の方針を追記 |
| `docs/test-speed-report.md` | 根拠、診断、実測、検証台帳、対象外失敗を記録 |

### 実装と原因（§1.389の2026-10-23追記）

- PDF: `src/pdf_loader.rs`の`wait_for_pool_reply`へ製品の50ms受信ループを移し、1回の受信だけを注入する。
  Abortは未取消timeoutの次にcancelを立てたtimeoutで受信を打ち切ることを回数で検査する。
  Harvestは取消後の複数timeout→reply、取消後timeout→disconnectを検査する。
  従来の複製`mock_recv_loop`、別threadの30/50ms sleep、`<200ms`／`>=70ms`のassertは除去した。
  製品のperfイベント、初回だけのharvest通知、reply優先、disconnectのエラーは従来どおり。
- Metadata: 公開の`import_at`を維持し、内部の`import_at_with_clock`→`import_at_batched`へ
  バッチ判定用時計を渡す。製品は`Instant::now`、2つのバッチ件数テストは固定した手動時計を使う。
  新テストは499msでは未commit、500msで最初の3項目が別接続から見えることと、次batchの499msでは
  まだcommitされないことを検査する。perfの`*_ms`は実時計のまま。
  同ファイルの実時間によるバッチ判定はこの1か所で、直接`transaction_batches`を固定件数と比較する
  既存テストは依頼の2件だけ。他の取消／途中読取り失敗は完了項目をterminalでcommitする結果を検査している。
- Stack欠落: **テスト側**。変更前stress 15回で、通知競合・共有違反・Stack欠落が各1回、計3回失敗。
  一時計測で欠落時に`start_loading_stack_items`の`prepare_visible_install`が`DocumentOpenBusy`を返すことを確認した。
  製品の`render_other_worker_results`はsidecar復旧中のstack採用を止めているが、テストの`settle`は
  その条件を省いていた。`settle`を同じ条件に揃えた。製品の一覧受付・退役は変更していない。
- 共有違反: **外部削除を模擬するテストの同期不足**。通常の読取り記録だけでは再現せず、
  WICの`CreateDecoderFromFilename`直前にパス別の記録を置き、同パスの読取り開始まで待って削除を重ねた。
  30回×2件の60ケース中55ケースでos error 32を再現し、同時点の`active WIC reads=[decode_to_dynamic_image]`と
  `FsPageLoadSchedulerStats { waiting: 0, running: 1, cancelling: 0 }`を確認した。
  診断: `target/section375-delete-aligned-diag.log`（exit 100、意図的に競合を重ねた診断結果）。
  本修正では2つの外部削除の直前に、既存schedulerのwaiting/running/cancellingが全て0になるまで待つ。
  期限は既存の20秒、未到達は失敗。結果の採用やviewerの終了は行わない。
- 製品削除での同型: WICのfilename読取りが削除共有なしで開く間、Shell削除でも一時的な共有違反は起こり得る。
  `delete_worker.rs`の既存`recycle_chunk_with_retry`と`is_retryable_shell_failure`は共有違反／lockを扱う。
  今回は製品のWIC・Shell削除・retryの挙動を変更していない。実UIで恒常的な削除失敗を観測したという意味ではない。
- 監視通知: 実watcherの登録後に合成イベントを送って期限を現在へ戻しても、次pollの`collect()`に実OS通知が
  遅着すると700msのdebounceを再設定する。テストは登録確認後の合成通知を別channelへ分離した。
  実watcherの登録成功のassertと、戻った後の最初の物理変更が反映されるassertは保持した。
  期限を現在へ戻した直後に2つ目の合成通知を入れ、debounce再設定で走査が始まらない状態も
  明示的に検査する。最後の通知を受けた後に期限を進めるため、OSの配送時刻に依存しない。

一時プローブと診断は除去済み。`src/lib.rs`、`src/app.rs`、`src/wic_decoder.rs`はHEADと内容差分0。
起動／main一覧要求の受付・退役（§1.419）とdetached経路への製品修正はない。
アプリ挙動を変更しないテスト・検証基盤の作業なので、アプリ検証用binaryのbuild／起動は行わない。
commit・stage・merge・pushは行わない。

### 打ち切りの実測（nextest 0.9.148）

| 実行 | プローブの結果 | exit／後段 |
| --- | --- | --- |
| `test-lib-full.ps1 -Force`、生成`miv-tool`→`default`継承 | `zz_probe_terminate_after_hang`が300.417秒でTIMEOUT、JUnitに`failure type="test timeout"` | exit 100、receipt 0件 |
| `test-full.ps1`、default | 同プローブが300.329秒でTIMEOUT、JUnitに同じfailure | exit 100、第1段で停止、doctest／vendor段は開始せず |
| 小規模crate、生成`miv-tool`→defaultの長い5件override継承 | F4と同じ完全名のhangテストが600.039秒でTIMEOUT | exit 100、priority 100節のtimeout継承を実測 |

本体libプローブのrunは`target/test-lib-full/runs/20261023T100432185Z-e078bdcb/`。
`stderr.log` 1582行からSLOW、1586行にTERMINATING、1587行にTIMEOUTと名前を記録。
`target/timeout-lib-live-observation.json`は終了前・JUnit未作成の時点で、当該SLOW行を読めた証拠。
`target/timeout-lib-probe-evidence.json`はexit・JUnit失敗項目・receiptなしの照合結果。
終了後の末尾20行表示も同じrunで確認した。
全件は14,193成功／2失敗／1 TIMEOUT／64 skipped、830.674秒。
2失敗は変更対象外のclipboard deadline（744.6247ms）とpage-turnの途中geometry assertionだった。

full gateの証拠は`target/timeout-full-probe-j1.log`、
`target/timeout-full-probe-j1.junit.xml`、`target/timeout-full-probe-j1-evidence.json`。
15,500成功／21失敗／2 TIMEOUT／68 skipped、1,202.695秒。
プローブの他にclipboard deadlineテストが300秒でTIMEOUTになった。
この実行には途中から72本のCPU負荷と別のstress実行が重なっており、通常条件の全件成功とは扱わない。
最初のfull gateはビルド並列時のos error 1455（mmap時のページングファイル不足、E0786）でテスト前に終了した。
`CARGO_BUILD_JOBS=1`で準備を再開し、その後のgateも同じビルド並列数を使う。
launcherの埋込み入力に必要なreleaseの3本は既存成果物を実コピーし、出所とSHA-256を
`target/launcher-test-inputs.json`へ記録した。古い成果物の製品動作の検証や、起動はしていない。

小規模overrideプローブの証拠は`target/timeout-override-probe/result.json`と
同`target/test-lib-full/runs/20261023T094651535Z-019924b5/`のstderr／JUnit。
長い5件の既存override、defaultのterminate-afterが`miv-tool`へ継承されたので、生成側の変更は不要だった。

### スクリプト検証と別件

`scripts/test-test-tools.ps1`に、子processがstdout/stderrへ書いてから親の通知を待つ検査を追加した。
終了させる前に両logの内容を読み、終了後に戻り値の全文とexit 7を照合する。
PowerShell 5.1 parse／ASCII検査は成功。既存Git／本物のnextestを使う回帰一式も成功
（`target/test-tools-1420-final3.log`）。

途中の同回帰では、3テストPASS・JUnit出力後のnextestが終了せず、子processなし・1 threadでCPUを
使い続ける例を観測した。当該nextestだけを特定して停止した。記録は
`target/nextest-post-summary-spin.json`と`target/test-tools-1420-final2.log`。
テスト単位のtimeoutはnextest自身の終了後処理には適用されない。この現象の原因は未確定で、
新しいwatchdogやretryは追加していない。次の回帰一式は同じコードで完走した。

追加で実行した`test-release-build-safety.ps1`は、baseに既にあるegui-winitのstandaloneコマンドと、
検査側の旧`-p egui-winit --lib`期待文字列の不一致で失敗した
（`target/test-release-safety-1420.log`）。今回その2スクリプトは変更していない。

<details>
<summary>負荷中のfull gateで失敗／TIMEOUTした対象外22件</summary>

- `mimageviewer app::tests::remote_video_opening_accepts_paused_metadata_player_with_clock_seek_pending`: assertion failed: app.remote_video_opening_for_test()
- `mimageviewer app::tests::remote_video_stream_keeps_remote_dialog_without_entering_fullscreen`: assertion failed: app.remote_video_opening_for_test()
- `mimageviewer app::tests::smart_folder_transition_tests::no_resident_smart_pdf_missing_root_row_rolls_back_history`: test failure with exit code 101
- `mimageviewer app::tests::still_window_mode_key_tests::activation_received_after_return_before_ui_poll_opens_in_local`: assertion `left == right` failed / left: AcquiringRemote / right: RemoteActive
- `mimageviewer app::tests::still_window_mode_key_tests::remote_acquire_cancels_archive_open_before_direct_or_converted_completion`: assertion `left == right` failed / left: AcquiringRemote / right: RemoteActive
- `mimageviewer app::tests::still_window_mode_key_tests::remote_acquire_cancels_main_epub_modal_before_published_completion`: assertion `left == right` failed / left: AcquiringRemote / right: RemoteActive
- `mimageviewer app::tests::still_window_mode_key_tests::remote_acquire_retires_main_path_classification_before_its_result_can_open`: assertion `left == right` failed / left: AcquiringRemote / right: RemoteActive
- `mimageviewer app::tests::still_window_mode_key_tests::remote_acquire_retires_startup_resolves_and_rejects_new_activations`: assertion `left == right` failed / left: AcquiringRemote / right: RemoteActive
- `mimageviewer app::tests::still_window_mode_key_tests::remote_acquire_closes_local_viewer_before_admitting_work_and_blocks_reopen`: assertion `left == right` failed / left: AcquiringRemote / right: RemoteActive
- `mimageviewer app::tests::still_window_mode_key_tests::remote_session_acquire_closes_mounted_active_and_parked_live_media_at_position`: assertion `left == right` failed / left: AcquiringRemote / right: RemoteActive
- `mimageviewer app::tests::still_window_mode_key_tests::remote_acquire_before_initial_display_opens_startup_path_after_local_return`: assertion `left == right` failed / left: AcquiringRemote / right: RemoteActive
- `mimageviewer app::tests::still_window_mode_key_tests::remote_session_acquire_closes_local_progress_without_auto_resume`: assertion `left == right` failed / left: AcquiringRemote / right: RemoteActive
- `mimageviewer app::tests::still_window_mode_key_tests::rename_migration_queue_runs_fifo_and_lands_on_final_path`: test failure with exit code 101
- `mimageviewer app::tests::still_window_mode_key_tests::streaming_drain_and_reacquire_between_frames_do_not_restore_local_view`: assertion `left == right` failed / left: AcquiringRemote / right: RemoteActive
- `mimageviewer app::viewport_retirement_tests::egui037_continuation_viewport_retirement_remote_close_retains_pin_dirty_for_grid_ui`: assertion `left == right` failed / left: AcquiringRemote / right: RemoteActive
- `mimageviewer app::viewport_retirement_tests::viewport_retirement_remote_logic_waits_for_command_delivery_and_existing_save_ack`: assertion `left == right` failed / left: AcquiringRemote / right: RemoteActive
- `mimageviewer app::viewport_retirement_tests::viewport_retirement_remote_full_and_discard_wait_for_outer_delivery`: assertion `left == right` failed / left: AcquiringRemote / right: RemoteActive
- `mimageviewer filename_stack_ui::tests::a2_stack_failed_reads_reuse_grouping_with_bounded_wakes`: a later successful read converges without another write
- `mimageviewer remote_ipc::ui::tests::section1373_remote_acquire_first_blocks_undo_then_expires_ready_receipt`: assertion `left == right` failed / left: AcquiringRemote / right: RemoteActive
- `mimageviewer clipboard_capture::fetch::tests::total_deadline_covers_slow_headers_drip_bodies_and_redirect_remaining_time`: called `Result::unwrap()` on an `Err` value: Os { code: 10053, kind: ConnectionAborted, message: "確立された接続がホスト コンピューターのソウトウェアによって中止されました。" }
- `mimageviewer ui_fullscreen::retained_material_entry_tests::retained_material_entry_conceal_uses_current_edit_stage_without_original_reload`: assertion failed: app.conceal_mode
- `mimageviewer::archive_conversion_failure_diagnostics locked_zip_publish_reports_plain_message_and_native_error_without_overwrite`: called `Result::unwrap()` on an `Err` value: Os { code: 3, kind: NotFound, message: "指定されたパスが見つかりません。" }


</details>

依頼で範囲外とされたbook_structural_opの2件とclose_returnの1件は、このプローブの失敗一覧には無い。
その他の対象外失敗もassertを弱めたりretryを追加したりせず、上記JSONに名前・元のstderrを保存した。


### 最終コードの検証台帳（実装担当の検証完了）

| 対象 | 結果 | 証拠 |
| --- | --- | --- |
| section375全体30件＋PDF/metadata対象6件、stress 50回 | 1,800実行成功、338.294秒、exit 0 | `target/final-focused-stress50.log`／`.exit` |
| 監視通知テストに遅着イベントの状態検査を追加後、stress 50回 | 50成功、16.371秒、exit 0 | `target/final-watch-stress50.log`／`.exit` |
| プローブなし`test-lib-full.ps1` | 14,195成功、0失敗、64 skipped、449.539秒、exit 0 | `target/test-lib-full/runs/20261023T105711758Z-3bf9521e/` |
| プローブなし`test-full.ps1` | nextest計15,831成功、doctest段exit 0（実行対象0、既存ignored 3）、全段exit 0 | `target/final-test-full.log`／`target/final-test-full-evidence.json` |
| CPU負荷72本＋Idle優先度の対象6件 | 各70回、計420実行成功。10 runner全てnextest exit 0 | `target/lowstress-final-test-completion-evidence.json` |

本体libの成功receiptは`target/test-lib-full/4db513d4643b9b0d545b4b0e14f8e8e557257e73d92e56bc1df58d48fd25be0c.json`。
source=`8dbfce82e97d7bf643cab933d1fb7cdd8f55d49a6a67505d30812723b3845d27`、
featureなし／Cargo profile test／NextestProfile default（実行miv-tool継承）／`CARGO_BUILD_JOBS=1`。
`cargo fmt`（引数なし）、`cargo fmt --check`、`git diff --check`は成功。
一時コード除去のblob照合は`target/probe-removal-proof.json`。

負荷確認の準備試行も保存した。指定の`lowrun.cmd`は72本負荷中にCargo metadata／列挙準備が
Idleで進まず、test開始前に停止した（`target/lowstress-1420-preparation-aborted.txt`）。
次の65回試行では準備をNormal、最初のiteration開始後にnextestをIdleへ下げ、子testのIdle継承を観測した。
6件×65回は全て成功（`target/lowstress-1420b.log`、nextest exit 0）したが、別gateのI/O負荷も重なり
metadataの最初の2回が93.302秒／74.705秒を要したため負荷を途中停止した。
全期間の72本負荷を満たさず、必要な60回の負荷下成功には数えない。
`target/lowstress-1420b.json`の`hog_alive_at_completion=false`もその区別を示す。
停止した2組のhogは所有PIDを照合し、残存Python process 0件を確認した。


### 最終負荷確認の条件と測定補助の訂正

通常ゲート完了後、72本×900秒のbusy loopを先に起動し、対象6件を10 runner×`--stress-count 8`で実行した。
最初のiterationの開始を観測して各nextestをIdleへ下げ、以降の子testがIdle（Windows priority class 64）を
継承することをPID付きで記録した。各runnerの先頭1回は準備時の優先度が混ざるため除外した。
残りは各テスト70回、計420実行で失敗0。先頭を含む全480実行も成功し、10 runner全てnextest exit 0。
最長testは110.360秒。300秒のnextest上限・test内assert・retry設定は変更していない。
ログは`target/lowstress-final-00.log`〜`09.log`、実行条件とpriority観測は`target/lowstress-final.json`。

測定補助の初版は、**test終了ではなくnextestの後処理終了まで**hogが生きていることを要求していたため、
補助scriptがexit 1・適合0回と誤判定した。各nextest自身は全てexit 0で、assert失敗はない。
元の判定記録は書き換えず保存した。別集計
`target/lowstress-final-test-completion-evidence.json`で、次の保守的な時刻の境界を照合した。

- supervisor logの作成はhog起動より前なので、その作成時刻＋900秒はhog終了の最も早い境界になる。
- Idleへ下げた観測時刻は最初のiteration開始より後なので、その時刻＋全8回のnextest実行時間は
  最終test終了時刻の上限になる。
- 全10 runnerの終了時刻上限が、最も早いhog終了境界より141.887秒以上早い。
  途中の停止markerもなく、全testが900秒の負荷期間内に終わったことを確認した。

負荷中のnextest表示では、適合420実行のうち79件が`leaky`として成功扱いになった。
既定の判定値を変更・抑止していない。原因は切り分けておらず、通常条件の最終両ゲートにはこの表示はない。
全hogの所有PIDを照合し、残存Python process 0件を確認した。

`section1375_stack_self_delete_equal_opens_remaining_stack_after_image_or_folder`は、手元の変更前15回、
修正後50回と全件のいずれでも失敗しなかった。元報告のfailure内容が無いため、その1件が
Stack欠落と同じ原因だったかは確定していない。同じfixture／settle経路は修正対象だが、推定として区別する。

最終の本体lib成功receiptは、vendor段と負荷確認の後にもsource／環境／native runtimeの全てが一致した
（`target/final-receipt-validity.json`）。同じ条件の独立レビューではこの成功結果を再利用できる。
独立レビュー／ClaudeCodeによる検収は別担当。追加の既存release script検査の不一致と、nextest自身の
終了後停止の観測は上記の別件として残し、今回のテスト修正で解消したとは扱わない。

<a id="review1420"></a>

## 独立レビュー追補：full gateの全graphと出力文字列（2026-10-23）

ddcaf460aからの修正。P2の棚卸し漏れを補い、長い枠は5件から12件へ変更した。
設定は`.config/nextest.toml` 1本とし、1つのoverride節に`test(=<完全なテスト名>)`のORだけを書く。
通常300秒／長い枠600秒とretry 0を維持し、12件はpriority 100で先行実行する。
設計担当の指示でpackage／binary IDの限定とvendor設定の分割・drift検査を外した。
同名テストにも600秒・priority 100が適用されることは許容する。全nextest段はルートの同じ設定を使う。
`scripts/test-full.ps1`はddcaf460aと内容差分0に戻した。

### 長時間テストの棚卸し

対象はworkspaceの全package・補助bin・integrationと、standalone vendorのegui／egui-winit／
egui-wgpu／eframe（wgpu・glow）。前回通常fullのworkspace JUnitは15,522実行・48非空binary、
vendorは順に117／43／37／55／57成功だった。過去lib 21 JUnitと保存nextestログ2本、負荷が
重なったfullも照合し、成功時に60秒を超えた次の12件を選んだ。

| テスト（完全名） | graph／binary ID（観測時） | 選定時の最大実測秒数 | 割当 |
| --- | --- | ---: | --- |
| `app::folder_scan::section1375_scan_perf_tests::section1375_large_physical_scan_10k_100k` | workspace／mimageviewer | 429.813（過去lib） | 600秒・priority 100（既存） |
| `raw::tests::all_cc0_samples_info_develop_and_preview_orientation` | workspace／mimageviewer | 296.577（過去lib） | 同上（既存） |
| `ui_music_timeline::tests::key_synthetic_harmonic_major_minor_progressions_and_percussion_comparison` | workspace／mimageviewer | 232.435（過去lib） | 同上（既存） |
| `ui_fullscreen::tests::still_seek_f4_screen_last_pixel_closes_strip_with_real_geometry` | workspace／mimageviewer | 135.884（過去lib） | 同上（既存） |
| `video::tests::real_decoder_eof_full_loop_preserves_single_tail_burst_per_epoch` | workspace／mimageviewer | 81.017（過去lib） | 同上（既存） |
| `tests::all_cc0_sample_dimensions_match` | workspace／libraw-sys | 187.755（負荷が重なったfull） | 同上（追加） |
| `ui_fullscreen::canonical_demand::tests::canonical_native_demand_matches_actual_single_and_pair_draw_geometry` | workspace／mimageviewer | 66.370（libプローブ時） | 同上（追加） |
| `book_append_undo::tests::section1373_metadata_database_cold_and_warm_per_file_benchmark` | workspace／mimageviewer | 112.430（過去lib） | 同上（追加） |
| `app::music_bass::tests::music_bass_decode_success_orders_final_before_bass_and_lru_hit_still_computes` | workspace／mimageviewer | 86.688（過去lib） | 同上（追加） |
| `app::rating_membership_tests::rating_undo_grid_keys_cancel_held_restore_on_moves_edges_and_empty_sets` | workspace／mimageviewer | 77.208（過去lib） | 同上（追加） |
| `fts_writer_dispatcher::tests::dropping_the_dispatcher_always_returns` | workspace／mimageviewer | 96.089（負荷が重なったfull） | 同上（追加） |
| `restart_warmup_preserves_correct_active_keys_for_four_signal_cases` | workspace／music-core::harmnet（integration） | 66.945（負荷が重なったfull） | 同上（追加） |

原本・全binaryの件数／最長test・45秒超の記録は`target/review1420/duration-inventory.json`と
`before-*.junit.xml`、過去ログのpath・SHA-256・行は`past-log-inventory.json`に保存した。
選定時のvendor最長はegui 0.445秒、egui-winit 2.339秒、egui-wgpu 2.829秒、
eframe/wgpuは全段1.312秒以下、eframe/glow 0.135秒で、長い枠の追加は無い。
12件以外は過去libを含め成功時の最長58.490秒。負荷fullでTIMEOUTしたclipboard deadline等は
成功時の長い処理とは扱わず、既報の失敗として別に扱う。上限延長・retry・ignoreで通さない。

### 出力の文字列を保持する逐次保存

P3はReadLineAsyncが落とした改行をAppendLine／WriteLineで付け直したことが原因だった。
`scripts/test-tools-common.ps1`は両streamを専用char bufferへReadAsyncし、受信chunkをそのまま
戻り値のbufferとlogへ書いてflushする。Git等のReadToEndAsync経路、exit code、末尾20行表示は維持する。
`scripts/test-test-tools.ps1`で末尾改行なし・LF・CRLF・交互出力・約80KBのbuffer境界を、
明示した期待値／ReadToEndAsync／逐次戻り値／disk logで照合する。終了前のSLOW行と部分出力も検査する。
実nextestの終了前SLOW保存の証拠は`target/review1420/streaming-live-observation.json`。

### 単一設定へ戻した最終検証

証拠の保存先は`target/simplify1420/`。製品Rustコードの追加差分は0。
`scripts/test-release-build-safety.ps1`は既存の古い期待値を現行のegui-winit manifest指定・
eframe両backend・Cargo 8呼出しへ更新し、全nextest段がルート設定を使うことと各段失敗時の停止を検査する。

全graphに同じルート設定と同じoverride式を渡す`cargo nextest list`がexit 0。
workspaceでは観測上12件だけに一致し、vendorは各0件だった。

| graph | list全件 | override一致 | full成功 | nextest秒数 |
| --- | ---: | ---: | ---: | ---: |
| workspace | 15,522 | 12 | 15,522 | 532.222 |
| egui | 117 | 0 | 117 | 0.724 |
| egui-winit | 43 | 0 | 43 | 2.321 |
| egui-wgpu | 37 | 0 | 37 | 2.657 |
| eframe-wgpu | 55 | 0 | 55 | 1.265 |
| eframe-glow | 57 | 0 | 57 | 0.221 |

- `test-release-build-safety.ps1`と`test-test-tools.ps1`は一式exit 0。同名のlog／exitファイルを保存。
  出力5caseの文字列一致・終了前flush、全nextest段のルート設定使用と8呼出しの失敗時停止を含む。
- PS 4本のPowerShell 5.1 parse／ASCII、`cargo fmt`（引数なし）、`cargo fmt --check`、`git diff --check`は成功。
- `test-lib-full.ps1`は設定／script差分でMISSとなり、14,195成功／失敗0／64 skipped、443.102秒、exit 0。
  全段後は同じ成功receiptのHITでexit 0（`receipt-hit.log`）。sourceとreceiptの完全ID・commandは`test-lib-full.log`。
- `test-full.ps1`は全段exit 0、nextest計15,831成功／失敗0、全体の壁時計554.751秒。
  doctest段もexit 0（実行対象0、既存ignored 3）。全graphでoverride外の60秒超成功は
  0件だった。

全出力は`test-full.log`、graph別JUnitは上書き前に`gate-*.junit.xml`へ保存した。
列挙のcommand・一致した完全名は`override-matches.json`と`list-*.json`、集計は`final-evidence.json`。
両gateはCARGO_BUILD_JOBS=1で順に実行し、fullだけNEXTEST_FINAL_STATUS_LEVEL=allで名前・時間を保存した。
負荷用processは起動していない。20秒間隔のprocess観測は`gate-load-samples.json`に保存した。
製品Rustコードの変更が無い設定／script／文書の修正なのでアプリ検証用binaryのbuild／起動は行わない。
commit・stageはしていない。

## 全体テストのビルドのメモリ（§1.908〜§1.910、2026-11-26）

v5.8.0の配布ビルドで、全体テストのビルドがコミットの上限（約159 GB）に達して2回止まった件の対策。
設計・判断・全計測の正本は[テストのビルドメモリ対策](test-build-memory-plan.md)。ここには要点だけを残す。
計測は `scripts/measure-test-build.ps1`（1秒ごとにシステムのコミットとコンパイラ・リンカのprivate bytesを記録し、
上限の88〜92%を超えたらcargoを止める）を、run-heavyの `-FullTest` で他の重い処理と重ねずに流した。
対象は `cargo test --workspace --features pack-build-tools --no-run`（`test-full.ps1` のworkspace段と同じtarget）、
`target\debug` を消した冷えた状態から。開始時のPC全体のコミットは重い処理なしで77〜88 GBあり、上限までの余裕は約70 GBだった。

| 状態 | 同時数 | 所要時間 | コミットの増加 | rlib |
| --- | --- | --- | --- | --- |
| 変更前（master相当） | 24（既定） | 312秒で上限に達して停止 | +74 GB以上 | 1.539 GiB |
| 変更前 | 8 | 756秒 | +33.3 GB | 1.539 GiB |
| §1.908後（統合テストを1 crateへ） | 8 | 627秒 | +37.2 GB | 1.539 GiB |
| §1.908後 | 24 | 630秒 | +40.7 GB | 1.539 GiB |
| §1.908後＋デバッグ情報なし（試験、採らない） | 24 | 549秒 | +41.1 GB | 1.303 GiB |
| §1.908後＋デバッグ情報なし（試験、採らない） | 8 | 578秒 | +32.4 GB | 1.303 GiB |

- 原因: 本体のrlibができた直後に、rlibを読み込むrustcが一斉に始まる（変更前は統合テスト22本などで22本、1本あたり約2 GBを始まった瞬間に確保し、
  2秒で上限に達した）。リンカ（rust-lld）は1本2 GB以下で、原因ではなかった。
- §1.908: 統合テスト22本を `tests/integration.rs` の1 crateにまとめ、rlibを読むrustcを22本から1本にした。既定の同時数でも通るようになり、
  時間は同時数8で756→627秒。テスト一覧は項目で照合して消えたテスト0件。
- §1.909: テスト用は2026-09-17から既に `line-tables-only`（devを継承）。デバッグ情報を無くすとrlib −15%・時間 −13%だが、ピークは下がらない。
  **利用者の決定（2026-11-26）: 採らない（現状維持）。**
- §1.910: §1.908後は、全体の長さを本体libテストとrlibのコンパイル（各1本のrustc）が決めるため、同時数を下げても時間はほぼ変わらない。
  `test-full.ps1` が同時数を8以下に制限する（呼び出し側の小さい値を優先、終了時に元へ戻す）。
- 全体ゲート（`test-full.ps1`、上記を含むブランチ）: PASS（2026-11-26 23:55〜11-27 00:30、run-heavy `-FullTest`、`-SuppressCrashDialogs`、HEAD 0a905e354）。全体2,055秒（34分15秒）。
  workspace段のビルドは冷えた状態から12分30秒（`CARGO_BUILD_JOBS=8` を表示）、nextest 23,038件成功・112件skip（計23,150件、照合した一覧と一致）、
  doctest成功、vendor 6 graph成功（新しいgpu groupの式がどのgraphでも設定エラーにならない）。

## テスト 1 件ごとの起動の固定費（2026-12-09）

本体 lib テストは nextest で 1 件ずつ別プロセスに分けて流している。12-05 の集計では、lib 全件のうち
「どのテストにも付く起動の固定費」を p10 × 件数 ≈ 3,300 秒（テスト時間の合計の約 26%）と見積もった
（計測ではなく推定）。この節では、その中身を計測して内訳を出す。agy（Antigravity CLI）に最適化案を
頼む依頼文は [agy-requests/test-startup-cost.md](agy-requests/test-startup-cost.md)。

### 条件と手段

- 計測は 2026-12-09 22:38〜23:19、メイン PC（論理 CPU 24）。重い処理の共有 runner（`run-heavy.ps1`）を
  通して流した（BelowNormal 優先度、TEMP は `G:\home\mimageviewer-tmp`。lib 全件と同じ条件）。
  lib 全件は流していない。別セッションの lib 全件が走っている間は、runner の決まりどおりに待ってから測った。
- 対象: 既存のテスト実行体 `target\debug\build\mimageviewer\69ce9d0ad6482e7d\out\mimageviewer-69ce9d0ad6482e7d.exe`
  （12-09 19:42 のビルド、24,311 件。新たにはビルドしていない）。製品の exe は起動していない。
- nextest を通さず、nextest が 1 件ごとにするのと同じ形（`<exe> --exact <名前> --nocapture`、
  `target\debug` を PATH の先頭）で直接起動した。親（Python）が起動から終了までの時間、標準出力の
  最初と最後の行の時刻、プロセスの CPU 時間・page fault・読み取り I/O を記録した。
  起動前の待ち・nextest 自身の処理（job object、出力の受け取り）はこの計測に入らない。
- 中身が空のテスト: `bake_stage::tests::the_default_is_the_shallow_stage_that_shipped`（`assert_eq!` が 1 つだけ）。
- 比べるための小さな exe（scratchpad で `rustc` を直接呼んで作った。本体はコンパイルしていない）:
  `hello.exe`（何もしない）、`many.exe`（中身が空のテスト 24,400 件だけの libtest）、
  `dllload.exe`（引数の DLL を順に `LoadLibraryExW` するだけ。終了を `TerminateProcess` で
  飛ばす形も用意した）。
- 管理者権限が要る ETW のカーネル記録（WPR・xperf）と Process Monitor は使っていない。
  依存 DLL は `dumpbin /dependents` と `/imports` で、読み込みと終了にかかる時間は上の比較で切り分けた。

### 結果

| 計測 | 件数・並列 | 時間の中央値 |
| --- | --- | --- |
| 空のテスト（テスト実行体） | 60 件・直列 | **83.9ms**（p10 81.1 / p90 91.7） |
| 同上 | 240 件・12 並列 | **120.9ms**（p10 103.7 / p90 161.0） |
| 一致するテストが無い名前（テストを 1 件も走らせない） | 40 件・直列 | 83.3ms |
| `hello.exe` | 50 件・直列 / 240 件・12 並列 | 8.1ms / 24.0ms |
| `many.exe`（libtest + 24,400 件） | 40 件・直列 / 240 件・12 並列 | 11.4ms / 20.2ms |
| 900MB のテスト実行体を写像だけ（`DONT_RESOLVE_DLL_REFERENCES`） | 30 件・直列 | 8.4ms（写像そのものは 1.2〜1.9ms） |
| テスト実行体と同じ 36 本の DLL を読み込むだけ | 30 件・直列 / 240 件・12 並列 | 89.5ms / 110.9ms |

- テストの中身・libtest がテスト一覧（2.4 万件）を作って絞る処理・900MB の実行体の写像は、どれも数 ms で、
  固定費のほとんどは **起動時に読み込む DLL** から来ている。読み取り I/O は全計測で 0（すべてキャッシュから）。
- lib 全件の junit（12-09 19:13 開始の全件、24,369 件）では、同じテストが 0.137 秒、ほかの中身の小さいテストも
  0.138〜0.186 秒だった。全件の p10 は 0.128 秒、最小は 0.089 秒。直接起動した 12 並列の 121ms に、
  nextest 自身の処理と全件実行中の負荷が足されたものと読める（nextest 側の内訳は測っていない）。

**標準出力の時刻で分けた内訳**（直列、30〜40 件の中央値）:

| 対象 | 起動〜最初の行 | 本体 | 最後の行〜終了 | 合計 |
| --- | --- | --- | --- | --- |
| 空のテスト（テスト実行体） | 35.6ms | 0.6ms | **59.7ms** | 96.3ms |
| `many.exe`（libtest だけ） | 11.7ms | 0.3ms | 2.3ms | 14.6ms |
| `dllload` 36 本、普通に終了 | 9.5ms | 29.3ms | **56.1ms** | 94.9ms |
| `dllload` 36 本、`TerminateProcess` で終了 | 9.4ms | 27.8ms | 4.1ms | 41.5ms |
| `dllload` `opengl32.dll` だけ | 6.5ms | 5.0ms | **53.6ms** | 65.3ms |
| `dllload` `USER32.dll` だけ | 6.5ms | 2.1ms | 2.5ms | 11.2ms |

- **最大の要因は `opengl32.dll` の終了処理（約 51ms）。** 読み込んでおくだけで、プロセスの終了に約 51ms
  かかる。最小 53.06ms・中央値 53.56ms・最大 58.64ms（30 件）とばらつきが小さく、処理の重さより、
  決まった長さの待ちに見える（理由は調べていない）。12 並列でも、`opengl32` を読み込んだプロセスは
  普通に終わると 71.9ms、`TerminateProcess` で終えると 29.3ms で、差の約 43ms が残った。
  テスト実行体の「最後の行〜終了」59.7ms は、この 51ms とほかの DLL の終了処理（数 ms）でほぼ説明できる
  （テスト実行体そのものを変えての確認ではなく、同じ DLL を読み込んだ別プロセスでの観測からの推定）。
- `opengl32.dll` から取り込んでいるのは `wgl*` の 5 関数（`wglCreateContext` など）。Cargo.lock では
  `wgpu-hal`（`glow`・`glutin_wgl_sys`）と、`eframe` → `glutin`（`glutin_wgl_sys`）の 2 経路がある。`wgpu` 30 の既定 feature に `gles` があり、
  本体は `eframe` の `glow` feature も有効にしている（`Cargo.toml`）。一方、製品の描画は wgpu で
  （`eframe` の既定の renderer は、`glow` と `wgpu` の両方が有効なとき wgpu）、`src/wgpu_backend_policy.rs` が
  要求する backend は DX12 と Vulkan だけで、GL は要求していない（コードの読みから。実行時の確認はない）。
- **2 番目は起動時の DLL の読み込み（約 24ms）。** テスト実行体の「起動〜最初の行」35.6ms は、libtest だけの
  exe より約 24ms 長い。順に読み込んだときの時間は FFmpeg 6 本の合計が約 19ms（最初の `avutil-59.dll` が
  依存込みで約 9ms）、システム DLL は 1 本 0.5〜1.6ms（`dcomp`・`dxgi`・`opengl32`・`comctl32`・
  `d3dcompiler_47`・`d3d11`・`d3d12` など）。遅延読み込み（delay load）の DLL は 1 本も無い。
  36 本のうち 1 関数しか使わない DLL が多い（`dxgi`・`d3d12`・`d3d11`・`dcomp`・`d3dcompiler_47`・
  `comdlg32`・`userenv`・`PSAPI`）。
- page fault は空のテストで約 5,500 回（`hello.exe` は約 1,060 回）、working set の最大は 19MB。

**全件への影響の見積もり**（推定。改善したものを全件で測ってはいない）:
`opengl32` の終了処理（12 並列で約 43ms）× 24,369 件 ≈ 1,050 秒（テスト時間の合計 12,374 秒の約 8.5%）。
12 並列で割ると約 90 秒（全件の nextest の 1,065 秒の約 8%）。起動時の DLL の読み込み（約 24ms）を全部
無くせた場合の上限は、同じ計算で約 50 秒。この 2 つで、12-05 の推定の固定費 3,300 秒のおよそ半分にあたる。
残り（プロセスの生成、libtest、nextest 自身の処理、全件実行中の負荷による伸び）は、この計測では分けていない。

### 遅延読み込み（`/DELAYLOAD`）について確かめたこと

`src/video/ffmpeg_loader.rs` と `build.rs` の注釈に、「`/DELAYLOAD` は rustc 経由の link.exe では
Delay Import Directory が空のまま作られて動かなかった」という過去の記録がある。今のリンカは `rust-lld`
（`.cargo/config.toml`）なので、scratchpad の小さな exe で確かめ直した（本体のビルドは変えていない）:

- `rust-lld` に `-C link-arg=/DELAYLOAD:opengl32.dll -C link-arg=delayimp.lib` を渡すと、delay load の表が作られ、
  呼び出しも解決した。import library 経由の `#[link]` と、`raw-dylib`（`windows` crate の方式）の両方で同じだった。
  `delayimp.lib` は MSVC の `lib\x64` にある。
- `cargo:rustc-link-arg-tests` は統合テスト（`tests/`）の実行体にだけ効き、**lib の単体テスト実行体には効かなかった**
  （`dumpbin /dependents` で確かめた。製品の bin にも効かない）。
- `#[cfg(test)]` の static を `.drectve` 節に置いて lib テストにだけ `/DELAYLOAD` を渡す方法は、
  `rust-lld` が「`/DELAYLOAD: is not allowed in .drectve`」で拒否した。
- したがって、lib の単体テスト実行体にだけ遅延読み込みを付ける方法は、まだ見つかっていない。
  `cargo:rustc-link-arg`（全 target）にすると、製品の exe の読み込み方も変わる。

### 分からなかったこと

- `opengl32.dll` の終了処理が約 50ms かかる理由（OS の DLL の中なので、ETW なしでは見られない）。
- nextest 自身の 1 件あたりの処理時間（今回の 121ms と junit の 0.13〜0.14 秒の差の内訳）。
- 製品（`mimageviewer-core.exe`）の起動と終了で同じ時間がかかっているか（製品は起動していない）。
  12-09 20:21 の release ビルドも `opengl32.dll`・`dcomp.dll`・FFmpeg を通常の import で持つ
  （`dumpbin /dependents`）ので、終了時に同じ待ちが入る見込みだが、未確認。
- 計測用の小さな exe とスクリプト、生の記録（`runs*.jsonl`）は統括の scratchpad にあり、リポジトリには入れていない。

## 起動の固定費を減らす設計（2026-12-09、案 1・案 2）

上の計測をもとに agy が出した案（記録は [agy-cli-usage.md §18](agy-cli-usage.md)）のうち、利用者の決定（2026-12-09 深夜「両方進めて」）で
案 1・案 2 を進める。案 1 は製品の exe の中身が変わることを説明したうえでの承認。

### agy の主張を確かめた結果

コードと `cargo tree -e features`・`dumpbin` で確かめた（ビルドはしていない）。

1. **`gles` の有効化元（agy の確信度「中」の懸念が当たった）。** 本体の `wgpu = "30"`（既定 feature）、`eframe` の `wgpu` →
   `egui-wgpu/default` → `wgpu/default`、dev-dependencies の `eframe`（既定 feature）に加えて、**`egui_kittest` 0.37.0 が
   `wgpu` を `default-features = false, features = ["std","metal","dx12","vulkan","gles"]` で直接持つ**。テストのビルドでは
   本体の feature をどう変えても `gles` が残り、テスト実行体から `opengl32.dll` は feature だけでは外せない。
2. **`glow` と `App::on_exit`（agy の見落とし）。** ワークスペースでは `crates/vst3-host-tester`（`glow` だけ）と
   `tools/comic_lab`・`tools/local_adjust_lab`（`wgpu` と `glow`）も `eframe` の `glow` を有効にしている。`test-full.ps1` の
   `cargo nextest run --workspace` では feature が統合され、本体の `eframe` も `glow` が有効になる。`vendor/eframe/src/epi.rs` の
   `App::on_exit` は `glow` の有無で引数が変わる（`(&mut self, _gl: Option<&glow::Context>)` / `(&mut self)`）ので、agy の案どおり
   本体の `on_exit` から `_gl` を消すだけでは、`-p mimageviewer` のビルドと `--workspace` のビルドのどちらかでコンパイルが通らない。
   ワークスペース内で `on_exit` を実装しているのは本体だけ（`crates/`・`tools/` に無い）。
3. **データの import。** FFmpeg の bindings には `static` が 8 個（`av_aes_size` など）あるが、テスト実行体（12-09 19:42）と
   製品の release（12-09 20:21）の `dumpbin /imports` には 1 つも無い。システム DLL のデータの import の有無はリンク時に確かめる
   （遅延読み込みにできないものがあれば `rust-lld` が止まるはず。未確認）。
4. **FFmpeg の入口（agy の案は採らない）。** FFmpeg を使うファイルは `src` に 49 個、`ffmpeg_loader::init()` の呼び出しは 4 か所
   （`video/mod.rs`・`video/avio_progress.rs`・`video/upscale/job.rs` の 2 か所）。agy の「`init()` を厳しくし、exe と同じフォルダから
   明示的に読み込む」は入口を覆えない。さらに、テスト実行体は `target\debug\build\mimageviewer\<hash>\out\` にあり、FFmpeg の DLL は
   `target\debug\`（nextest が PATH に足す）にあるので、exe と同じフォルダに限るとテストが壊れる。遅延読み込みでも DLL の探し方は
   通常の import と同じ標準の検索順なので、案 2 を debug に限るなら `init()` は変えない（注釈だけ直す）。
5. `delayimp.lib` は、検索パスを足さなくても `rust-lld` が見つける（`cargo:rustc-link-arg` で渡す小さな crate で確認）。

### 案 1: 製品の exe から `opengl32.dll` を外す（全プロファイル）

- 本体の `Cargo.toml` `[dependencies]`:
  - `eframe`: `default-features = false`。`features = ["accesskit", "clipboard", "default_fonts", "links", "system_fonts", "wgpu_no_default_features"]`
    （今の既定から、Windows で意味の無いもの（`wayland`・`x11`・`web_screen_reader`・`winit/default`）と、`egui-wgpu/default` を引く
    `wgpu` を外し、`glow` を外す。`winit` の `rwh_06` は `eframe` 自身が指定している）。
  - `egui-wgpu`: `default-features = false`（`winit`・`capture` は `eframe` が有効にする）。
  - `wgpu`: `default-features = false, features = ["std", "parking_lot", "dx12", "vulkan", "wgsl"]`（今の既定から、Windows で使わない
    `metal`・`webgpu` と、`gles` を外す）。
  - dev-dependencies の `eframe` は変えない（テストでは `egui_kittest` が `gles` を残すので、変えても効果が無い）。
- `vendor/eframe/src/epi.rs`: `App::on_exit` を `glow` の有無によらず `fn on_exit(&mut self)` にする。呼び出し元も引数なしに揃える:
  `native/glow_integration.rs`（`app.on_exit(Some(gl))`）と `native/wgpu_integration.rs`（`#[cfg(feature = "glow")]` の
  `self.app.on_exit(None)` と、無いときの `self.app.on_exit()` の分岐をまとめる）。GL の context を終了時に渡す機能は、
  ワークスペースの誰も使っていない。本体は `src/app.rs` の `on_exit` と、テストの直接の呼び出し 5 か所
  （`src/browser_integration/tests.rs` 4 か所、`src/depth_export/tests.rs` 1 か所。今は `on_exit(…, None)`）を引数なしにする
  （Sol の設計レビュー P1）。`vendor/eframe` は mIV が手を入れている写しなので、変更を `vendor/eframe/PATCHES.md` に記録する。
- 製品の描画は wgpu で、`src/wgpu_backend_policy.rs` が DX12 と Vulkan だけを要求している（GL は要求していない）ので、描画の経路は変わらない。
  変わるのは、GL の backend が製品に組み込まれなくなることと、`opengl32.dll` を読み込まなくなること。
- 確かめ方: `build-release.ps1 -PreserveRuntime` で作った `mimageviewer-core.exe` の `dumpbin /dependents` に `opengl32.dll` が無いこと
  （製品の exe は起動しない）。`cargo tree -e features -i glutin_wgl_sys` が `-p mimageviewer`（dev を除く）で空になること。

### 案 2: debug のビルドだけ遅延読み込みにする（`build.rs`）

- `build.rs` で、Windows ターゲットかつ `build_output_paths::profile_dir_from_out_dir` の名前が `debug` のときだけ、
  `cargo:rustc-link-arg=/DELAYLOAD:<dll>` と `cargo:rustc-link-arg=delayimp.lib` を出す。test プロファイルは `target\debug` に出るので
  lib の単体テスト実行体に効く。`release`（配布用の portable を含む）と `dev-runtime`（`build-dev.ps1`）は変えない。
  `cargo:rustc-link-arg` は package の全 target に効くので、debug の bin（`target\debug\mimageviewer-core.exe` など）・統合テスト・
  `--features test-script` や `--features portable` の debug ビルドも遅延読み込みになる（どれも開発用なので許容）。
- 遅延読み込みにする DLL: FFmpeg 6 本、`opengl32`（テストでは `egui_kittest` の `gles` で残るため）、`dxgi`・`d3d12`・`d3d11`・
  `dcomp`・`d3dcompiler_47`、`comctl32`・`comdlg32`・`propsys`・`uxtheme`・`dwmapi`・`setupapi`・`userenv`・`pdh`・`shell32`・`ole32`・`oleaut32`。
- 通常の import のまま残す DLL: `kernel32`・`ntdll`・`api-ms-win-*`（遅延読み込みにできない、または std が起動直後に使う）、
  `bcryptprimitives`・`bcrypt`（std の乱数）、`advapi32`・`user32`・`gdi32`・`imm32`・`ws2_32`・`crypt32`・`shlwapi`・`PSAPI`
  （安いか、ほかのシステム DLL が読み込むので効果が小さい）。一覧は計測で調整してよい。
- `src/video/ffmpeg_loader.rs` は挙動を変えない（上の 4.）。冒頭と `build.rs` の「`/DELAYLOAD` は動かなかった」という注釈、
  [native-dependencies.md](native-dependencies.md) の FFmpeg の節の同じ説明を、link.exe 時代の話で今は debug だけ使っている、という
  内容に直す（Sol の設計レビュー P3）。
- 遅延読み込みの DLL は最初の呼び出しのときに探すので、`src/ai/runtime.rs` が実行時に `SetDllDirectoryW` と `PATH` を変えた後なら、
  探す場所がそれに影響される（通常の import は起動時の状態で探す）。テストでは FFmpeg の DLL が `target\debug` にしか無く、
  `SetDllDirectoryW` の先（AI の runtime）に同名の DLL は置かれないので、結果は変わらない見込み（未確認。debug に限る理由の 1 つ）。
- 確かめ方: テスト実行体の `dumpbin /dependents` で上の DLL が delay load の欄に移ったこと。前と同じ計測（空のテスト直列 60 件、
  12 並列 240 件、標準出力の時刻での内訳）で前後を比べる。

#### FFmpeg の import library の形式（2026-12-10 追補）

設計担当（ClaudeCode）が `3e7cbf365` の lib テスト実行体を調べた結果、システム DLL 17 本は delay load に移ったが、FFmpeg 6 本は通常 import に残った。
`vendor/ffmpeg/lib/*.lib` は MinGW dlltool の長形式で、通常オブジェクトの `.idata$*` が直接 import を作る。
rust-lld が遅延読み込みに変換するのは短形式の import header だけなので、長形式は `/DELAYLOAD` を指定しても黙って通常 import になる。
FFmpeg 6 本だけで直列約 19ms の読み込みがある（設計担当の計測）。

debug のときだけ `FFMPEG_DIR/bin` の PE export table を読み、`OUT_DIR/ffmpeg-delay-imp` に `.def` と同名の短形式 `.lib` を生成する。
`RUSTC --print sysroot` で得た toolchain の `lib/rustlib/<HOST>/bin/rust-lld.exe` を `-flavor link -lib -machine:x64` で使い、
非実行セクションの export は `DATA`、forwarder は通常の名前付き export として出す。
この package の `cargo:rustc-link-search` が依存側より先に並ぶことと、小さな crate で FFmpeg が delay load に移り呼び出せることは設計担当が確認済み。
vendor のファイルと製品のリンク入力は変更しない。DLL の読み取り・PE 解析・生成に失敗したら理由と復旧手順を出してビルドを止める。

遅延読み込みを指定したときだけ `miv_debug_delay_load` cfg を出す。
`video::ffmpeg_loader::tests::debug_delay_load_contains_ffmpeg_and_opengl_without_normal_imports` は実行中のテスト exe の PE を読み、
FFmpeg 6 本と `opengl32.dll` が Delay Import Directory にあり、通常の Import Directory にないことを確かめる。
この追加実装のビルドとテストは設計担当が run-heavy で確認する（実装担当は未実行）。

FFmpeg の6本が読み込み済みである必要がある処理は `ffmpeg_loader::ensure_modules_loaded` を通す。
debug では標準検索順の `LoadLibraryW` で6本を読み込み、DLL 欠落を遅延ロードの SEH ではなく Err として返す。
成功・失敗を一度だけ保持し、FreeLibrary は呼ばずプロセス終了まで参照を保持する。後続の delay helper は同名の読み込み済みモジュールを使う。
`init()` と fingerprint の入口で呼び、製品では通常 import による解決済み状態をそのまま使う。
`video::ffmpeg_loader::tests::debug_delay_load_resolves_all_ffmpeg_modules` が6本の `GetModuleHandleW` 成功と繰り返し呼び出しを確認する。

### 状態の組み合わせと失敗の扱い

- 案 2 は debug だけなので、製品の DLL の欠落時の挙動（exe の読み込み自体が失敗する）は変わらない。debug の FFmpeg は
  `init()` / `ensure_modules_loaded()` で読み込み、DLL 欠落等は名前とエラーを含む Err にする（再試行・代替ロードはしない）。
  DLL が存在しても export が欠けていれば、debug では呼び出し箇所で遅延読み込みの例外になる（製品では exe ロード時に失敗する）。これは許容する。
  この入口を通さず未解決の遅延 import を直接呼べば、DLL 欠落でも例外になり得る。テスト用 DLL は `setup-test-dlls.ps1` が置く。
- 案 1 は feature を減らすだけで、実行時の分岐は増えない。

### 検証

Cargo.toml・build.rs・vendor の eframe は共有の土台なので、ブランチで lib 全件を 1 回流す（run-heavy `-FullTest`、`test-lib-full.ps1`）。
加えて `ui_snapshot`、GPU（`test-group gpu`）と動画の関連テスト。最終確認に `scripts/test-full.ps1` を流す（`--workspace` で
`glow` が統合された形と、vendor の単独 graph を含む。lib 全件の成功記録は再利用してよい。Sol の設計レビュー P2）。
案 1 で `opengl32.dll` が外れるのは core（`mimageviewer-core.exe`）だけで、別の Cargo 呼び出しで作る動画編集 exe
（`crates/musicvideo-editor`、独自の `eframe` の `wgpu` 既定）には残る（今回は対象外）。

## 起動の固定費を減らした結果（2026-12-10、案 1・案 2）

ブランチ `claude/test-startup-cost`（設計・検収 = ClaudeCode、実装 = Codex GPT-6.1 Sol high、独立レビュー = 別の Sol xhigh）。
コミットは `f4a632a0b`（案 1・案 2 の本体）、`3e7cbf365`（`eframe::Error` の glow 専用 variant）、
`e788eeb32`（FFmpeg の短形式 import library）、`d38fb850b`・`8a7dcad67`（文書）、
`d89bd637d`・`15e3489c1`（FFmpeg の読み込み保証）。

### 計測（前後、同じ方法）

lib テスト実行体の空に近いテスト 1 件（`bake_stage::tests::the_default_is_the_shallow_stage_that_shipped`）を、
直列 60 回と 12 並列 240 回で起動した。計測は設計担当（ClaudeCode）。

| 指標 | 変更前 | 途中（FFmpeg 以外を遅延） | 変更後（23 本を遅延） |
| --- | --- | --- | --- |
| 直列 p50（p10, p90） | 90.06ms（81.08, 104.44） | 30.68ms | 17.74ms（17.03, 25.15） |
| 12 並列 p50（p10, p90） | 98.0ms（90.72, 108.54） | 58.14ms | 30.91ms（23.4, 37.31） |
| 内訳 wall / 最初の行まで / 終了 | 84.37 / 26.26 / 57.39ms | 28.49 / 21.08 / 6.79ms | 18.21 / 12.9 / 4.84ms |
| page fault | 5492 | — | 3169 |
| ピーク working set | 19.0MB | 15.5MB | 10.4MB |

「途中」は FFmpeg の import library が長形式で通常 import に残っていた段階（上の追補）。
終了時間の 57ms → 5ms は、主に `opengl32.dll` の終了待ちがなくなった分。

### 実行体の import（dumpbin、設計担当が確認）

- debug の lib テスト実行体: `DEBUG_DELAY_LOAD_DLLS` の 23 本がすべて Delay Import にあり、通常 Import にない。
  `egui_kittest` が test ビルドで wgpu の gles を残すため `opengl32.dll` はテスト実行体からは外れず、遅延読み込みで外している。
- ブランチで作った release の `mimageviewer-core.exe`: `opengl32.dll` がなく、Delay Import もない（FFmpeg 等は通常 import のまま）。
  master の release の core には `opengl32.dll` がある。
- `build-release.ps1 -PreserveRuntime` は、利用者の同じ版の mIV が起動中だったため止まった（停止はしていない）。
  代わりに release の 6 本を run-heavy から直接 `cargo build --release` で作った。launcher は作っていない（製品の exe は起動していない）。

### 途中で見つかったこと

- `--workspace` では resolver の feature 統合で eframe の `glow` が有効になり、`App::on_exit` の形と `eframe::Error` の
  variant が変わる。`on_exit` を feature に依存しない形にし、`eframe::Error` を `#[non_exhaustive]` にして
  `run_native_failure.rs` は wildcard で受ける（`3e7cbf365`）。
- FFmpeg の長形式 import library は `/DELAYLOAD` を黙って無視される（上の追補、`e788eeb32`）。
- lib 全件で `video::upscale::job` の 38 件が失敗した（`cannot locate loaded FFmpeg DLL avfilter-10.dll`）。
  動画アップスケールの fingerprint が `GetModuleHandleW` で 6 本を探し、「プロセス開始時に読み込み済み」を前提にしていた。
  `ffmpeg_loader::ensure_modules_loaded` に読み込み保証を集め、`init()` と fingerprint の入口で通す（`d89bd637d`）。
  独立レビューの P2（`__HrLoadAllImportsForDll` は DLL 欠落で SEH を投げ Err にならない）を受けて `LoadLibraryW` にした（`15e3489c1`）。
  ほかに 23 本の事前読み込みを前提とする箇所は、実装担当と独立レビューの両方の検索で見つからなかった。

### テスト（run-heavy、設計担当が実行）

- `3e7cbf365`+`e788eeb32` の時点の lib 全件と test-full: 失敗は上の `video::upscale::job` だけ（test-full で 27123 件中 38 件）。
- `d89bd637d`: `video::upscale::` と `video::ffmpeg_loader::` の 141 件が成功。
- `15e3489c1`: test-full（`--workspace`、ui_snapshot・GPU・動画を含む）は PASS（workspace の nextest 27124 件すべて成功、doctest と vendor の egui・epaint・egui-winit・egui-wgpu・eframe の wgpu / glow の各 graph も成功）。

### レビュー

独立レビュー（Sol xhigh）は実装 `f4a632a0b`〜`e788eeb32` に ACCEPT（P3 1 件は `8a7dcad67` で対応）、
`d89bd637d` に P2 1 件で REJECT、`15e3489c1` で解消を確認して ACCEPT。

## lib 全件の時間の内訳と短縮案（2026-12-20）

lib 全件（`test-lib-full.ps1`、nextest 12 並列）が 12 月初めの約 2.3 万件・約 17 分から、12-20 には 2.75 万件・約 25 分に
なった。この節では、どのテストに時間を使っているかを測り、短縮案を出す。**実装はしていない**（nextest の設定・runner は
テストの共通基盤なので、案を統括へ返して決めてもらう）。担当は ClaudeCode（統括から依頼された別セッション）。

### 条件と手段

- 新たに全件は流していない。12-20 の master の全件の記録を 2 つ読んだ（統括の指示）。
  - **10:42 の記録**: `target\test-lib-full\runs\20261220T014247051Z-862aa6d5`（27,513 件すべて成功、nextest 1,521 秒、
    その前のビルド 12 分 43 秒）
  - **16:33 の記録**（カラー化の取り込み後）: `target\test-lib-full\runs\20261220T073338250Z-a2931942`（27,654 件、2 件失敗、
    nextest 1,815 秒、ビルド 19 分 41 秒）。v6.5 の作業と重なっていて、1 件あたりの時間の合計が 10:42 より 17% 長い。
    以下の数字は、断りがなければ 10:42 の記録のもの。
- nextest の JUnit には、テストごとに開始時刻（`timestamp`）と時間（`time`）が残る。これだけを使って集計した。
  - 集計: `scripts/analyze_nextest_junit.py`。モジュールごとの合計、長いテスト、GPU の組の占有、空いた枠、最後に残る時間を出す。
  - 並べ方を変えた場合の模擬: `scripts/simulate_nextest_schedule.py`。各テストの時間は測った値のまま、取り出す順番だけを変える。
- GPU の組（`gpu`、`max-threads = 2`）に入るテストは、run ディレクトリに保存された `nextest.toml` の GPU の override にある
  `test()` の条件から判定した（`kind(test) & binary(...)` の行は lib の実行体に当たらないので除いた）。

### 全体の形

| 項目 | 10:42 | 16:33 |
| --- | ---: | ---: |
| 件数 | 27,513 | 27,654 |
| nextest の実行時間 | 1,521 秒 | 1,815 秒 |
| 1 件の時間の合計（仕事量） | 16,335 秒 | 19,192 秒 |
| 仕事量 ÷ 12 | 1,361 秒 | 1,599 秒 |
| 12 枠のうち使われた割合 | 89.5% | 88.1% |
| 空いた枠（枠秒） | 1,911 | 2,592 |
| そのうち最後の区間の分 | 1,905（最後の 195 秒） | 2,588（最後の 263 秒） |
| 1 件の時間 p10 / p50 / p90 | 0.109 / 0.232 / 1.03 秒 | 0.123 / 0.260 / 1.17 秒 |
| ビルド（`Finished test profile`） | 12 分 43 秒 | 19 分 41 秒 |

**25 分の内訳**: 1,521 秒のうち 1,361 秒（89.5%）は「仕事量 ÷ 12」で説明できる。残りの約 160 秒は、最後の 195 秒間に
12 枠のうち GPU の組の 2 枠しか使われなかった分（空いた枠 1,905 枠秒 ÷ 12 ≈ 159 秒）。最後の区間より前は、
1 分ごとの平均でつねに 12 本が走っていた。16:33 も同じ形で、1,815 秒 = 1,599 秒 + 最後の 263 秒の空き（約 216 秒）。

1 件の時間の分布（10:42）: 0.2 秒以上の 17,154 件が仕事量の 91%、1 秒以上の 2,808 件が 60%、30 秒以上の 35 件が 13%、
60 秒以上の 14 件が 8%（1,318 秒）。p10 × 件数 ≈ 3,000 秒（18%）は、どのテストにも付く固定費の上限の見積もり。
12-09 の記録の p10 は 0.128 秒だったので、起動の固定費を減らした（上の節）後も 0.11 秒前後が残っている。直接起動した
12 並列の 31ms との差（nextest 自身の処理と全件実行中の負荷）は分けていない。

### モジュールごと（上位 15）

先頭の 1 段:

| モジュール | 件数 | 合計 (10:42) | 割合 | 1 件平均 | 合計 (16:33) |
| --- | ---: | ---: | ---: | ---: | ---: |
| `app::` | 8,772 | 6,211 秒 | 38.0% | 0.71 秒 | 7,356 秒 |
| `ui_fullscreen::` | 2,289 | 1,626 秒 | 10.0% | 0.71 秒 | 1,995 秒 |
| `video::` | 1,869 | 1,532 秒 | 9.4% | 0.82 秒 | 1,736 秒 |
| `ui_dialogs::` | 1,397 | 1,503 秒 | 9.2% | 1.08 秒 | 1,803 秒 |
| `ui_loop_anim::` | 272 | 451 秒 | 2.8% | 1.66 秒 | 592 秒 |
| `ui_main::` | 582 | 344 秒 | 2.1% | 0.59 秒 | 381 秒 |
| `ui_adjustment_panel::` | 216 | 252 秒 | 1.5% | 1.17 秒 | 285 秒 |
| `remote_ipc::` | 654 | 224 秒 | 1.4% | 0.34 秒 | 260 秒 |
| `ai::` | 694 | 209 秒 | 1.3% | 0.30 秒 | 298 秒 |
| `agent_ipc::` | 306 | 204 秒 | 1.2% | 0.67 秒 | 267 秒 |
| `raw::` | 24 | 194 秒 | 1.2% | 8.06 秒 | 263 秒 |
| `loop_anim::` | 128 | 140 秒 | 0.9% | 1.09 秒 | 184 秒 |
| `ref_board::` | 553 | 133 秒 | 0.8% | 0.24 秒 | 131 秒 |
| `page_turn_animation::` | 66 | 127 秒 | 0.8% | 1.92 秒 | 134 秒 |
| `thumb_loader::` | 273 | 120 秒 | 0.7% | 0.44 秒 | 123 秒 |

2 段:

| モジュール | 件数 | 合計 (10:42) | 割合 | 1 件平均 | 合計 (16:33) |
| --- | ---: | ---: | ---: | ---: | ---: |
| `app::tests::` | 3,922 | 2,682 秒 | 16.4% | 0.68 秒 | 3,227 秒 |
| `video::upscale::` | 139 | 957 秒 | 5.9% | 6.89 秒 | 1,134 秒 |
| `ui_dialogs::preferences::` | 412 | 783 秒 | 4.8% | 1.90 秒 | 965 秒 |
| `ui_fullscreen::tests::` | 821 | 357 秒 | 2.2% | 0.43 秒 | 381 秒 |
| `ui_fullscreen::plane_view_tests::` | 85 | 218 秒 | 1.3% | 2.56 秒 | 228 秒 |
| `raw::tests::` | 6 | 191 秒 | 1.2% | 31.79 秒 | 260 秒 |
| `ui_fullscreen::page_turn::` | 248 | 189 秒 | 1.2% | 0.76 秒 | 218 秒 |
| `app::multiwindow_scenario_tests::` | 85 | 184 秒 | 1.1% | 2.17 秒 | 200 秒 |
| `app::search_nav_entry_inventory_tests::` | 64 | 151 秒 | 0.9% | 2.36 秒 | 177 秒 |
| `app::folder_pane_refresh_tests::` | 176 | 147 秒 | 0.9% | 0.84 秒 | 188 秒 |
| `ui_loop_anim::canvas_tests::` | 51 | 145 秒 | 0.9% | 2.85 秒 | 187 秒 |
| `app::depth_view_tests::` | 49 | 142 秒 | 0.9% | 2.91 秒 | 174 秒 |
| `video::native_presenter::` | 349 | 132 秒 | 0.8% | 0.38 秒 | 142 秒 |
| `ui_fullscreen::in_page_scroll::` | 243 | 130 秒 | 0.8% | 0.54 秒 | 187 秒 |
| `remote_ipc::container::` | 248 | 127 秒 | 0.8% | 0.51 秒 | 149 秒 |

`app::` が仕事量の 38% で、件数も 32%（8,772 件、p10 0.147 秒・p50 0.322 秒）。ほかのモジュールの p10（`ai::` 0.057 秒、
`remote_ipc::` 0.092 秒）より 1 件あたりの底が高い。App の test fixture を作る費用と見られるが、JUnit では中を分けられない（未確認）。
1 件平均で重いのは `video::upscale::`（139 件・平均 6.9 秒・5.9%）と `ui_dialogs::preferences::`（412 件・平均 1.9 秒・4.8%）。

### 1 件が長いテスト（上位 30、10:42 の順）

「開始」は全件の始まりからの秒数。+0 秒のものは、`nextest.toml` の priority 100 の一覧（先に始める設定）に入っている。

| # | テスト | 10:42 | 開始 | 16:33 |
| ---: | --- | ---: | ---: | ---: |
| 1 | `raw::tests::all_cc0_samples_info_develop_and_preview_orientation` | 167.2 秒 | +0 秒 | 230.3 秒 |
| 2 | `video::upscale::job::sequential::tests::sequential_long_gop` | 116.6 秒 | +1247 秒 | 140.2 秒 |
| 3 | `book_append_undo::tests::section1373_metadata_database_cold_and_warm_per_file_benchmark` | 108.7 秒 | +0 秒 | 91.4 秒 |
| 4 | `ui_music_timeline::tests::key_synthetic_harmonic_major_minor_progressions_and_percussion_comparison` | 106.4 秒 | +0 秒 | 156.1 秒 |
| 5 | `ui_dialogs::preferences::tests::preferences_context_menu_layout_fractional_scale_fit_and_controls_work` | 92.7 秒 | +951 秒 | 140.0 秒 |
| 6 | `ui_dialogs::preferences::tests::preferences_context_menu_layout_default_and_minimum_width_fit_and_controls_work` | 91.8 秒 | +951 秒 | 139.2 秒 |
| 7 | `video::upscale::job::sequential::tests::sequential_legacy_manifest_changed_settings_restarts_with_current_settings` | 86.8 秒 | +1237 秒 | 103.3 秒 |
| 8 | `app::folder_scan::section1375_scan_perf_tests::section1375_large_physical_scan_10k_100k` | 84.8 秒 | +0 秒 | 114.2 秒 |
| 9 | `video::upscale::job::sequential::tests::mjpeg_damaged_roundtrip_resume_hashes_timing_and_notice_counts` | 83.9 秒 | +1229 秒 | 103.9 秒 |
| 10 | `ui_adjustment_panel::panel_slider_tests::panel_slider_all_local_effects_accept_each_character_with_preceding_ui_changes` | 79.3 秒 | +865 秒 | 89.1 秒 |
| 11 | `ui_dialogs::preferences::pages::tests::command_chords_keep_one_line_and_reserve_measured_column_width` | 77.0 秒 | +934 秒 | 91.1 秒 |
| 12 | `ui_dialogs::preferences::pages::tests::hover811_rows_match_original_overview_and_list_for_all_contexts_and_filters` | 76.1 秒 | +936 秒 | 91.7 秒 |
| 13 | `video::tests::real_decoder_eof_full_loop_preserves_single_tail_burst_per_epoch` | 75.2 秒 | +0 秒 | 75.9 秒 |
| 14 | `agent_ipc::folder::tests::recursive::recursive_near_limit_performance_and_over_limit_rejection` | 71.1 秒 | +9 秒 | 95.2 秒 |
| 15 | `video::upscale::job::sequential::tests::sequential_legacy_manifest_stale_source_or_foreign_owner_preserves_data` | 57.5 秒 | +1239 秒 | 68.6 秒 |
| 16 | `ui_dialogs::cover_crop::automatic_tests::cover_crop_worker_and_dialog_match_all_four_angles_for_png_jpeg_and_binding` | 48.0 秒 | +895 秒 | 49.6 秒 |
| 17 | `video::upscale::job::sequential::tests::sequential_control_mp4` | 44.7 秒 | +1232 秒 | 49.5 秒 |
| 18 | `video::upscale::job::sequential::tests::sequential_h264_small` | 44.7 秒 | +1234 秒 | 49.9 秒 |
| 19 | `video::upscale::job::sequential::tests::sequential_hevc_open` | 44.6 秒 | +1234 秒 | 49.8 秒 |
| 20 | `video::upscale::job::sequential::tests::sequential_mpeg2_large` | 43.7 秒 | +1270 秒 | 54.8 秒 |
| 21 | `video::upscale::job::sequential::tests::sequential_mpeg2_missing_pts` | 43.3 秒 | +1277 秒 | 54.0 秒 |
| 22 | `video::upscale::job::sequential::tests::sequential_pts_delayed` | 42.3 秒 | +1288 秒 | 49.0 秒 |
| 23 | `video::upscale::job::sequential::tests::sequential_mid_gop_ts` | 41.9 秒 | +1267 秒 | 53.4 秒 |
| 24 | `video::upscale::job::sequential::tests::sequential_mid_gop_ps` | 41.6 秒 | +1267 秒 | 52.4 秒 |
| 25 | `video::upscale::job::sequential::tests::sequential_short_key_gap` | 39.6 秒 | +1301 秒 | 44.0 秒 |
| 26 | `auto_tag_panel::tests::auto_tag_panel_group_chip_actions_capture_all_terms_and_representative_name` | 39.1 秒 | +601 秒 | 42.6 秒 |
| 27 | `video::upscale::job::sequential::tests::mid_stream_damaged_sof_sampling` | 38.0 秒 | +1229 秒 | 42.3 秒 |
| 28 | `video::upscale::job::sequential::tests::mid_stream_damaged_sof_height` | 38.0 秒 | +1229 秒 | 42.4 秒 |
| 29 | `app::tests::history_parent_1473::section1473_other_synthetic_roots_parent_inventory` | 37.6 秒 | +437 秒 | 47.8 秒 |
| 30 | `plane_view::revision_tests::plane_revision_all_pixel_centers_and_dense_boundary_match_sixteen_inequalities` | 34.8 秒 | +741 秒 | 44.2 秒 |

- priority 100 の長いテストは最初に始まり、最後の区間には残っていない。
- 最後の区間の手前に残っていた長いものは `video::upscale::job::sequential` の束（111 件・954 秒、+1229〜1364 秒）。
  名前の順で後ろにあるため、全体の終わり近くに始まる。
- 環境設定の配置のテスト（5・6・11・12 位）は +934〜951 秒に始まり、+1044 秒までに終わっている。全体の終わりには効いていない。

### GPU の組の待ち（開始時刻からの推定）

JUnit には始まった時刻しかなく、「順番が来てから GPU の組の空きを待った時間」そのものは残らない。以下は開始時刻の並びからの**推定**。

- nextest は priority の順、次に名前の順にテストを取り出している。GPU 以外の 26,703 件では、名前の順と開始の順の逆転
  （0.5 秒を超えるもの）は 10 件で、どれも priority 100 のテストだった。
- GPU の組のテストの「順番が来た時刻」を、名前の順で次にある GPU 以外のテストの開始時刻とみなした。
- 10:42: GPU の組は 810 件・合計 2,287 秒（2 本ずつで最低 1,143 秒）。1 件の待ちの中央値は 77 秒・90% 点は 297 秒。
  最後の GPU のテストは +1,210 秒に順番が来て、+1,507 秒に始まった（約 300 秒待った）。
  16:33: 816 件・2,841 秒。待ちの中央値 103 秒、最後のテストは +1,416 秒に順番が来て +1,802 秒に始まった（約 390 秒）。
- GPU のテストは名前の順に散らばっているため、2 枠が埋まらない時間がある（10:42 では +7〜10 分にほぼ 0 本）。
  +11 分以降は 2 本で詰まり続け、ほかのテストがなくなった後も、溜まった GPU のテストが 2 本ずつ流れた。これが最後の 195 秒
  （171 件・373 秒、主に `ui_loop_anim::*::gpu_tests::`）。
- GPU の組の待ちで GPU 以外のテストが止まることはない（待っている間もほかの枠は埋まっていた）。待ちが全体の時間に効くのは、
  最後の区間だけ。

### 模擬の確かめ

`simulate_nextest_schedule.py` は、取り出しの順番に並べた各テストを、枠が空いたら先頭から順に始める（GPU の組が 2 本で
埋まっているときは GPU のテストを飛ばす）。今の並べ方で流すと、10:42 は 1,520 秒（実際 1,521 秒）、16:33 は 1,815 秒（実際 1,815 秒）
になり、実際の時間を再現した。下の案の見込みはこの模擬からのもので、並べ方が変わったときの 1 件の時間の変化
（GPU のテストと重い CPU のテストが同時に走るなど）は入っていない。

| 並べ方（12 並列） | 10:42 | 16:33 |
| --- | ---: | ---: |
| 今の並べ方（priority 100 → 名前の順） | 1,520 秒 | 1,815 秒 |
| GPU の組を先に | 1,400 秒 | 1,647 秒 |
| GPU の組の上限を 3（今の並べ方） | 1,401 秒 | 1,641 秒 |
| GPU の組の上限を 4（今の並べ方） | 1,410 秒 | 1,662 秒 |
| **GPU の組を先に → `video::upscale::job::` → 残り** | **1,361 秒** | **1,599 秒** |
| GPU の組を先に → 30 秒以上の全テスト → 残り | 1,361 秒 | 1,599 秒 |
| （参考）上の太字の並べ方で 16 並列 | 1,150 秒 | 1,427 秒 |
| 下限（仕事量 ÷ 12） | 1,361 秒 | 1,599 秒 |

### ビルド

テストの前のビルド（`cargo nextest` の `Finished test profile`）は、12-18〜12-20 の 12 回の全件で 3 分 40 秒〜19 分 41 秒だった。

- 10:42（12 分 43 秒）: コンパイルされたのは workspace の crate だけ（直前の 10:24 に版番号を 6.4.0 に上げたため、全部の workspace crate が対象）。
  12-20 11:54 の全件（14 分 15 秒）は `mimageviewer` 1 本だけのコンパイルだった。
  **本体 crate 1 本のテスト用のコンパイルとリンクに 12〜14 分**かかっている。12-19 前後のほかの全件のビルドは 3 分 40 秒〜10 分 47 秒で、
  変更の量と、同時に動いていたもう 1 本の重いジョブ（run-heavy は 2 枠）によって大きく変わる（どちらの影響かは分けていない）。
- 16:33（19 分 41 秒）: 依存 crate を含む 541 本がコンパイルし直された。原因は特定できていない（Cargo.lock・`Cargo.toml`・
  `.cargo/config.toml` の変更は 10:24 の版上げだけ。`build-dist.ps1` の `cargo clean` は release の workspace package だけが対象）。
- コンパイルの中の内訳（型検査・コード生成・リンクの比率）は測っていない。test-lib-full の最初の `cargo check --lib --bins`
  の時間は画面にだけ出て、run ディレクトリに残らないので、ここでは数えていない。

### 短縮案

| 案 | 見込みの短縮（推定） | 見張る範囲 | 変える場所 |
| --- | --- | --- | --- |
| 1. GPU の組と `video::upscale::job::` を先に始める | nextest の 1,521 → 1,361 秒（−160 秒、−10.5%）、16:33 では 1,815 → 1,599 秒（−216 秒、−12%） | 狭まらない（同じテストを全部流す） | `.config/nextest.toml` |
| 2. 重いテストの組み直し | 案 1 の後は、仕事量 ÷ 12 を通してだけ効く。30 秒以上の 35 件の合計 2,159 秒 ÷ 12 = 180 秒が上限、現実的には数十秒 | 中身による（下） | 各テスト、`Cargo.toml` の profile |
| 3. 依存 crate をテストでも最適化する | 未計測（全テストの計算部分に効く可能性がある。試しの 1 回が要る） | 狭まらない | `Cargo.toml` の `[profile.test.package."*"]` |
| 4. ビルドの 12〜20 分を測って減らす | 未計測。全件 1 回の待ち時間のうち、テストの実行（25 分）に次ぐ大きさ | 狭まらない | 計測が先（下） |
| （参考）並列数を 12 → 16 | 案 1 の並べ方の模擬で 1,361 → 1,150 秒 | 狭まらない | `nextest.toml`・run-heavy。12 は PC が固まった件（11-20）を受けた利用者決定なので、変えるなら利用者の判断が要る。負荷が上がると 1 件の時間も伸びるので、模擬より効果は小さいはず |

**案 1（推す）**: `.config/nextest.toml` の GPU の override に `priority = 90` を足し、`video::upscale::job::` に `priority = 80` の
override を足す（priority 100 の一覧はそのまま最初に始まる）。override の設定は項目ごとに最初に当たったものが効くので、
両方に当たるテストがあっても 100 のまま。GPU の組だけを先にすると、今度は `video::upscale::job::sequential` の束が
最後に残る（模擬で 1,400 秒）ので、両方が要る。代わりに「30 秒以上の全テスト」を先にしても模擬は同じ 1,361 秒だが、
一覧の保守が増える。注意: GPU のテストが最初から重い CPU のテストと同時に走るので、GPU のテスト 1 件の時間が伸びるかもしれない。
入れたら 1 回の全件で、実際の時間と最後の区間を `analyze_nextest_junit.py` で確かめる。

**案 2**: 案 1 で全体の終わりに長いテストが残らなくなると、長いテストは「仕事量 ÷ 12」を通してだけ効く。
1 本を半分にしても、全体では 1/12 しか縮まない。候補:
- `raw::tests::all_cc0_samples_info_develop_and_preview_orientation`（167〜230 秒）: CC0 の RAW の見本をすべて LibRaw で現像する。
  `crates/libraw-sys/build.rs` は `cc::Build` に最適化の段階を指定していないので、テストのビルドでは LibRaw の C++ が最適化なしで
  コンパイルされているはず（コードの読みから。計測なし）。`[profile.test.package.libraw-sys] opt-level = 3` のような
  指定で、この 1 本は大きく縮む見込み。見張る範囲は変わらない（製品と同じく最適化した LibRaw を試すことになる）。全体への効果は
  raw の合計 191 秒 ÷ 12 ≈ 16 秒が上限。
- 性能を測るテスト（`section1373_..._benchmark` 109 秒、`section1375_large_physical_scan_10k_100k` 85 秒、
  `recursive_near_limit_performance...` 71 秒、`ui_music_timeline::...comparison` 106 秒など）を lib 全件から外し、
  リリース前の test-full でだけ流す。全体で約 30 秒。**master への取り込みの後の全件では見張らなくなる**（性能の退行の発見が
  リリース前まで遅れる）。
- `video::upscale::job::`（111 件・954 秒）と環境設定の配置（`ui_dialogs::preferences::`）は、1 件を細かく分けても仕事量は減らない。
  中身を軽くするには各テストの設計を見直すことになり、範囲が狭まるかどうかはテストごとに決まる。今回は中を調べていない。

**案 3**: 依存 crate（`image`・`png`・`egui`・`wgpu`・`rusqlite` の C 部分など）は、テストのビルドでは最適化なし。
`[profile.test.package."*"] opt-level = 1〜2` にすると、多くのテストの計算が速くなる可能性がある。本体 crate は最適化しないので
`debug_assertions` やテストの書き方は変わらない。代わりに、依存をコンパイルし直すとき（16:33 のような 541 本の再コンパイル）が長くなる。
効果は試しの全件 1 回で測るまで分からない。

**案 4**: ビルドは実行（25 分）の半分ほどの長さがあり、全件 1 回の待ち時間を縮めるには実行と同じくらい効く。先に計測する:
`cargo nextest run --no-run --timings`（crate ごとの時間）と、test-lib-full の `cargo check --lib --bins` の時間を run ディレクトリに残すこと。
その結果を見て、本体 crate のコンパイルのどこが重いか（型検査・コード生成・リンク）を分け、手を考える。16:33 の 541 本の
コンパイルし直しの原因も、ほかのセッションのビルドとの共有（同じ `target\`）を含めて調べる。

### 分からなかったこと

- GPU の組の待ちは開始時刻からの推定で、nextest の内部の待ち行列は見ていない。
- 1 件あたり 0.11 秒前後の底のうち、nextest 自身の処理と全件実行中の負荷の内訳。
- 16:33 の記録の 1 件あたりの時間が 17% 長かった理由（v6.5 の作業との重なりと見られるが、PC の負荷は記録していない）。
- ビルドの中の内訳と、16:33 のコンパイルし直しの原因。

## 案 1 の実装と、重いテストの段分けの案（2026-12-20）

上の節の続き。利用者の決定（12-20）: 「テストの並べ方を変える案は取り入れてOKです」「重いテストは、普段は実行せず、
リリース前などのまとまったタイミングでだけ実行するのもよさそうです」。案 1 は実装した。段分けは 2026-12-21 に実装した（`test-lib-full.ps1 -ExcludeReleaseOnly`。一覧は `.config/nextest-release-only.txt`、運用の正本は開発ビルドとテストの「②で外す重いテスト」）。

### 案 1 の実装

- `.config/nextest.toml`: GPU の組の override に `priority = 90`、`test(/^video::upscale::job::/)` の override を足して `priority = 80`
  （コミット `7c2bff203`、コメントの訂正 `071a17a47`）。最初の override の priority 100 の一覧はそのまま。
- 独立レビュー（GPT-6.3 Astra / high、read-only）: **ACCEPT**、P3 1 件（コメントの「最後の 195〜263 秒」は、その区間の
  初めに動画のテストもまだ走っていた。GPU だけが走っていたのは最後の 157〜218 秒）を `071a17a47` で直した。
  レビューが確かめたこと: nextest（ローカルの 0.9.148、nextest-runner 0.126.0）は一致した override を順に見て、項目ごとに
  まだ決まっていないものだけを採る。priority の範囲は −100〜100 で、0.9.91 から使える。GPU の組の所属・timeout・retry は変わらない
  （2 つの記録で、変更前後の GPU の組の所属の差は 0 件）。`test()` は該当のない graph でも設定エラーにならない。
  `.config/` は source の hash に入るので、変更前の成功の記録は再利用されない。
- 設定を nextest が読めることは、12-21 の計測で `cargo nextest show-config test-groups -p mimageviewer --lib --cargo-profile test` が
  exit 0 で終わったことで確かめた（`gpu (max threads = 2)` の組と、その override の filter が表示された）。
- 効果は、次の master の lib 全件の記録を `scripts/analyze_nextest_junit.py` で集計して確かめる（統括が流す）。
  模擬の見込みは 1,521 → 1,361 秒、1,815 → 1,599 秒。並べ方が変わったことによる 1 件の時間の伸びは模擬に入っていない。

### 今の決まり（2026-11-20 の利用者決定、[開発ビルドとテスト](development-build-and-test.md#テストの段階分け-2026-11-20-利用者決定)）

| 段階 | 流すテスト | 担当 |
| --- | --- | --- |
| ① ブランチ | 変えたモジュールのテスト + 足したテスト + 指示書が名指しした関連テスト（共有の土台を変えるブランチだけ lib 全件） | 各ブランチの担当 |
| ② master への取り込みの後 | lib 全件 1 回（`test-lib-full.ps1`） | 統括 |
| ③ リリース前 | `test-full.ps1`（workspace 全体。lib のテストも全件入る）と `test-lib-full.ps1 -Features test-script` | 統括 |

`#[ignore]` は、実機の Windows が要るテスト（`test-live-windows.ps1` が `--run-ignored only` で流す）に使われている。
どのスクリプトも `--ignore-default-filter` を付けていて、nextest の `default-filter` は使っていない。

### 段分けの案: 「重いテスト」を②から外して③だけにする

**外す一覧の案（43 件、2 つの記録のどちらかで 30 秒以上）**。性質で 3 つに分けた。

(a) 実データ・実処理を通す網羅（21 件、合計 1,155 秒 / 1,411 秒）

| テスト | 10:42 | 16:33 |
| --- | ---: | ---: |
| `raw::tests::all_cc0_samples_info_develop_and_preview_orientation` | 167.2 秒 | 230.3 秒 |
| `video::upscale::job::sequential::tests::sequential_long_gop` | 116.6 秒 | 140.2 秒 |
| `video::upscale::job::sequential::tests::mjpeg_damaged_roundtrip_resume_hashes_timing_and_notice_counts` | 83.9 秒 | 103.9 秒 |
| `video::upscale::job::sequential::tests::sequential_legacy_manifest_changed_settings_restarts_with_current_settings` | 86.8 秒 | 103.3 秒 |
| `video::tests::real_decoder_eof_full_loop_preserves_single_tail_burst_per_epoch` | 75.2 秒 | 75.9 秒 |
| `video::upscale::job::sequential::tests::sequential_legacy_manifest_stale_source_or_foreign_owner_preserves_data` | 57.5 秒 | 68.6 秒 |
| `video::upscale::job::sequential::tests::sequential_mpeg2_large` | 43.7 秒 | 54.8 秒 |
| `video::upscale::job::sequential::tests::sequential_mpeg2_missing_pts` | 43.3 秒 | 54.0 秒 |
| `video::upscale::job::sequential::tests::sequential_mid_gop_ts` | 41.9 秒 | 53.4 秒 |
| `video::upscale::job::sequential::tests::sequential_mid_gop_ps` | 41.6 秒 | 52.4 秒 |
| `video::upscale::job::sequential::tests::sequential_h264_small` | 44.7 秒 | 49.9 秒 |
| `video::upscale::job::sequential::tests::sequential_hevc_open` | 44.6 秒 | 49.8 秒 |
| `video::upscale::job::sequential::tests::sequential_control_mp4` | 44.7 秒 | 49.5 秒 |
| `video::upscale::job::sequential::tests::sequential_pts_delayed` | 42.3 秒 | 49.0 秒 |
| `video::upscale::job::sequential::tests::sequential_short_key_gap` | 39.6 秒 | 44.0 秒 |
| `video::upscale::job::sequential::tests::mid_stream_damaged_sof_height` | 38.0 秒 | 42.4 秒 |
| `video::upscale::job::sequential::tests::mid_stream_damaged_sof_sampling` | 38.0 秒 | 42.3 秒 |
| `agent_ipc::tests::stdio_exe_uses_real_core_fixture_handlers` | 15.5 秒 | 39.3 秒 |
| `video::upscale::job::sequential::tests::sequential_legacy_manifest_same_settings_restarts_from_first_frame` | 33.1 秒 | 37.2 秒 |
| `ai::upscale::mangajanai_cpu_tests::pipeline_scale_matches_vendor_models_cpu_output_sizes` | 22.1 秒 | 36.5 秒 |
| `mangajanai_addon::tests::mangajanai_invalid_index_size_or_hash_never_publishes` | 34.2 秒 | 34.3 秒 |

(b) 性能を測るテスト（5 件、合計 398 秒 / 490 秒）

| テスト | 10:42 | 16:33 |
| --- | ---: | ---: |
| `ui_music_timeline::tests::key_synthetic_harmonic_major_minor_progressions_and_percussion_comparison` | 106.4 秒 | 156.1 秒 |
| `app::folder_scan::section1375_scan_perf_tests::section1375_large_physical_scan_10k_100k` | 84.8 秒 | 114.2 秒 |
| `book_append_undo::tests::section1373_metadata_database_cold_and_warm_per_file_benchmark` | 108.7 秒 | 91.4 秒 |
| `agent_ipc::folder::tests::recursive::recursive_near_limit_performance_and_over_limit_rejection` | 71.1 秒 | 95.2 秒 |
| `ai::upscale::upscale_926_tests::upscale_926_cpu_pipeline_dimensions_pixels_and_perf` | 26.9 秒 | 33.4 秒 |

(c) UI・状態の網羅（17 件、合計 796 秒 / 1,014 秒）

| テスト | 10:42 | 16:33 |
| --- | ---: | ---: |
| `ui_dialogs::preferences::tests::preferences_context_menu_layout_fractional_scale_fit_and_controls_work` | 92.7 秒 | 140.0 秒 |
| `ui_dialogs::preferences::tests::preferences_context_menu_layout_default_and_minimum_width_fit_and_controls_work` | 91.8 秒 | 139.2 秒 |
| `ui_dialogs::preferences::pages::tests::hover811_rows_match_original_overview_and_list_for_all_contexts_and_filters` | 76.1 秒 | 91.7 秒 |
| `ui_dialogs::preferences::pages::tests::command_chords_keep_one_line_and_reserve_measured_column_width` | 77.0 秒 | 91.1 秒 |
| `ui_adjustment_panel::panel_slider_tests::panel_slider_all_local_effects_accept_each_character_with_preceding_ui_changes` | 79.3 秒 | 89.1 秒 |
| `ui_dialogs::cover_crop::automatic_tests::cover_crop_worker_and_dialog_match_all_four_angles_for_png_jpeg_and_binding` | 48.0 秒 | 49.6 秒 |
| `app::tests::history_parent_1473::section1473_other_synthetic_roots_parent_inventory` | 37.6 秒 | 47.8 秒 |
| `plane_view::revision_tests::plane_revision_all_pixel_centers_and_dense_boundary_match_sixteen_inequalities` | 34.8 秒 | 44.2 秒 |
| `auto_tag_panel::tests::auto_tag_panel_group_chip_actions_capture_all_terms_and_representative_name` | 39.1 秒 | 42.6 秒 |
| `ui_dialogs::whats_new::tests::version_highlights_initial_width_respects_037_window_budget` | 20.9 秒 | 39.5 秒 |
| `ui_fullscreen::tests::still_seek_f4_screen_last_pixel_closes_strip_with_real_geometry` | 31.2 秒 | 37.3 秒 |
| `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1041b_cached_pending_inputs_recover` | 25.9 秒 | 35.1 秒 |
| `ui_dialogs::preferences::pages::tests::command_chords_catalog_snapshot_dark` | 27.0 秒 | 34.7 秒 |
| `remote_ipc::container::tests::spread_page_uses_both_raw_pins_after_third_completion_evicts_cache` | 30.6 秒 | 34.3 秒 |
| `app::tests::section1328_session::section1328_session_reading_tall_return_destination_layout_and_late_samples` | 33.0 秒 | 32.5 秒 |
| `app::tests::manual_nav_wrap::rar_boundary_tests::boundary_advance_1023_section1041b_direct_pending_inputs_recover` | 24.5 秒 | 32.9 秒 |
| `app::tests::history_parent_1473::section1473_reading_history_root_parent_never_opens_internal_data` | 26.2 秒 | 32.7 秒 |

**時間の見込み（案 1 の並べ方のうえでの模擬）**

| 外すもの | 件数 | 10:42 | 16:33 |
| --- | ---: | ---: | ---: |
| 外さない（案 1 だけ） | 0 | 1,361 秒 | 1,599 秒 |
| 30 秒以上（上の一覧） | 43 | 1,166 秒（−195 秒） | 1,390 秒（−209 秒） |
| （参考）10 秒以上 | 135 | 1,070 秒 | 1,271 秒 |
| （参考）5 秒以上 | 388 | 953 秒 | 1,099 秒 |

案 1 と合わせると、10:42 の記録では 1,521 → 1,166 秒（−355 秒、−23%）、16:33 では 1,815 → 1,390 秒（−425 秒）。
10 秒・5 秒で線を引くと件数が急に増え、外れる範囲も広くなるので、案は 30 秒にした。

**取り込みの後に見張らなくなる範囲**

- 共通: この 43 件が壊れたことに気付くのが、③（リリース前）まで遅れる。そのとき、どの取り込みで壊れたかを探す手間が増える。
  ①では、そのテストのモジュールを変えたブランチなら今までどおり流れる（`test-focused.ps1` と指示書の filter は変えない）。
  見張らなくなるのは「ほかのモジュールの変更が、遠くのこの 43 件を壊す」場合。
- (a) 実データを通す網羅（RAW の全見本の現像、動画アップスケールの実動画の一連、実デコーダの EOF の繰り返し、AI の CPU パイプライン）:
  FFmpeg・LibRaw・ONNX Runtime などの依存や vendor の更新、共通のデコード経路の変更で壊れたとき、気付くのが遅れる。
  依存の更新は①で lib 全件を流す例外（共有の土台）に入るので、そのブランチでは今までどおり流れる（`test-lib-full.ps1` を `-ExcludeReleaseOnly` なしで流す。下）。
- (b) 性能を測るテスト（`..._benchmark`、`..._10k_100k`、`..._near_limit_performance...`、`..._comparison`）:
  性能の退行に気付くのがリリース前まで遅れる。予算の判定は PC の負荷で揺れるので、まとまった時期に流すほうが向いている面もある。
- (c) UI の網羅（環境設定の配置の全幅・全倍率、全モジュール・全フィルタの行、全効果の各文字、表紙の 4 方向など）:
  egui・`os_theme`・共通の UI helper の変更で配置が崩れたとき、気付くのが遅れる。**範囲が一番広く失われる組**。
  代わりに、各テストを「代表の 1 条件（既定の幅・倍率 1.0 など）」と「全条件」に分け、代表だけを②に残す手がある
  （テストのコードの変更になる。今回は案だけ）。

**仕組みの案**

1. 外す一覧を 1 か所に置く: `.config/nextest-release-only.txt`（nextest の filterset の式。`test(=完全名)` か、まとまりなら
   `test(/^モジュール::/)`）。nextest の設定ファイルには名前付きの filterset が無いので、別ファイルにしてスクリプトが読む。
2. `test-lib-full.ps1` に `-ExcludeReleaseOnly` を足す。付けたときだけ `-E 'all() - (<一覧の式>)'` で流す。
   **既定（何も付けない）は今までどおり全件**にして、③の `test-lib-full.ps1 -Features test-script` やほかの呼び出しが黙って狭まらないようにする。
   統括が②で流すときだけ `-ExcludeReleaseOnly` を付ける。
   再利用の記録の鍵（`$commandId`）には選び方（`$selection`）が入っているので、外した実行の成功が、全件の実行の成功として再利用されることはない。
   外した件数を、実行の始めと終わりに表示する。
3. `test-full.ps1`（③）は変えない（全部流す）。
4. 一覧の名前が変わって一致しなくなったテストは、②で流れる側に戻る（外れすぎない向きに失敗する）。`test()` は一致が 0 件でも
   エラーにならないので、一覧の式ごとに 1 件以上一致することを、`test-test-tools.ps1` の検査か、実行時の表示で確かめる。
5. 文書: `docs/development-build-and-test.md` の段階分けの表に「②は重いテストを除く」と一覧の場所を書き、
   `docs/release-checklist.md` の 9.8 に「③で重いテストも流れる」と書く。CLAUDE.md の段階分けの要約も 1 行直す。
6. 新しく重いテストを書いたときの決まり: 30 秒を超えるものは一覧に足すかを統括が決める（自動では足さない）。

nextest の profile（`[profile.daily]` に `default-filter` を置く）でも分けられるが、どのスクリプトも `--ignore-default-filter` を付けていて
（既定の絞り込みでテストが落ちないように）、その前提を崩すことになる。スクリプトの引数で分けるほうが、今の作りに合う。

### LibRaw をテストのビルドでも最適化する件（計測、2026-12-21）

- `crates/libraw-sys/build.rs` は `cc::Build::new()` に `opt_level` を指定していない。cc は Cargo の `OPT_LEVEL` に従うので、
  test のビルド（`[profile.dev]` を継ぐ。opt-level 0）では LibRaw と同梱の zlib が最適化なしでコンパイルされる
  （コードからの推論）。`dev-runtime` と `release` は `release` を継ぐので最適化されている。
- 計測（`scripts/measure-lib-test-build-timings.ps1 -Jobs 4 -SkipCold`、run-heavy `-Priority other`、12-21 04:54〜05:27、
  同じ時間に run-heavy の別の作業が 1 本動いていた）:

| | `raw::` の 24 件（`cargo nextest run -E 'test(/^raw::/)'`） | 最長の 1 件 |
| --- | --- | --- |
| 今の設定（LibRaw は opt-level 0） | 119.7 秒 | （記録は上書きされた。全体の時間からほぼこの 1 件） |
| `--config profile.test.package.libraw-sys.opt-level=3` | 34.9 秒 | `raw::tests::all_cc0_samples_info_develop_and_preview_orientation` 34.5 秒 |

- 24 件とも両方で成功した。最長の 1 件は 12-20 の lib 全件の記録では 167 秒 / 230 秒（ほかのテストと並んだ負荷の下）。
  最適化すると単独で 34.5 秒なので、全件の中でも 30 秒台〜50 秒程度になると見込む（**全件の中では未計測**）。
- 掛かる費用:
  - LibRaw の build script の実行は opt-level 0 で 26.0 秒（12-21 04:32 の cold check）、3 で 22.6 秒。遅くはならない（負荷の差の範囲）。
  - 設定を変えると、本体 lib の test のビルドが 1 回まるごとやり直しになった（743 秒）。libraw-sys が変わると
    本体 crate の incremental がほぼ効かないため。worktree ごとに最初の 1 回だけ掛かり、その後は LibRaw を変えたときだけ。
- 範囲は狭まらない（同じテストが同じ条件で流れる。C 側の最適化の有無だけが違う）。
- 段分けとの関係: このテストは②で外す 43 件に入っている。最適化すれば③（リリース前）の時間が縮む。
  ②に戻すかどうかは、全件の中での時間を見てから決める（30 秒を超えたままなら外したまま）。
- 入れるなら `Cargo.toml` に `[profile.dev.package.libraw-sys]` `opt-level = 3`（test は dev を継ぐので両方に効く）。
  計測は `profile.test` だけに付けたので、`dev` に付けた場合の check などのやり直しは別に 1 回掛かる。決めるのは統括。

### テストのビルドの内訳（`--timings`、計測、2026-12-21）

cold の test build（`-Jobs 8`）は、PC 全体の commit charge が 128.8 GB（上限 146.3 GB の 88%）を超えたため、
`measure-test-build.ps1` の安全弁が 433 秒の時点で止めた（始めの commit は 77.5 GB、このビルドで 51.3 GB 増えた。
rustc 1 本で最大 34.0 GB、同時に最大 9 本）。依存 crate はそこまででできていたので、cold の test build の時間は取れていない。

| 手順 | 所要時間 | 内訳 | commit の増え |
| --- | --- | --- | --- |
| cold check（`check -p mimageviewer --lib --bins`、`-j 8`） | 205 秒 | `mimageviewer` 114 秒、`windows` 42 秒、`unrar_sys` build script 41 秒、`turbojpeg-sys` build script 30 秒 | 2.4 GB |
| 本体 lib の test をはじめからコンパイル（依存はできた状態、`-j 4`） | 858 秒 | `mimageviewer` lib (test) の 1 単位で 856 秒 | 28.8 GB |
| `src/lib.rs` の更新時刻だけ変えて check | 21 秒 | `mimageviewer` 19 秒（frontend 15.8 秒、codegen 3.3 秒） | 6.8 GB |
| 同じく test build | 132 秒 | `mimageviewer` lib (test) 131 秒 | 25.5 GB |
| libraw-sys を opt-level 3 にして test build | 769 秒 | `mimageviewer` lib (test) 743 秒、LibRaw の build script 23 秒 | 18.9 GB |

- 本体を少し変えたときの lib 全件の前のビルドは約 2 分、依存や `Cargo.lock` が変わって本体をはじめからコンパイルし直すときは
  12〜14 分。12-20 の「1 crate だけで 14 分 15 秒」の記録と合う。
- test の単位は cargo が frontend と codegen を分けて記録しない。check の frontend が 15.8 秒なので、test の 131 秒の大半は
  codegen とリンクだと推定する（推定。分けて測っていない）。
- ここから考えられる短縮（どれも未計測、試すかどうかは統括が決める）:
  - test のビルドの debug 情報を減らす（`[profile.test] debug = "line-tables-only"` など）。codegen とリンクの両方に効く見込み。
    panic の backtrace の行番号は残る。
  - 本体 crate を分ける。効果は一番大きいはずだが構造の変更で、この報告の範囲を超える。
- 計測の手順の不具合: 止まった cargo は timing の報告を書かないのに、スクリプトが手順 1 の報告を手順 2 のものとして写していた。
  手順を始めた後に書かれた報告だけを写すように直した（`bd9f4645a`）。
