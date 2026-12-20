# §1.1165 実装引き継ぎ

基点 `29759d83d`、作業ブランチ `claude/fs-shown-1165`。コンパイル・テスト・実機確認・独立実装レビューは未実施。利用者指定で cargo は引数なしの fmt のみ実行した。コミットはしていない。

変更ファイルの全一覧は [ファイル一覧](section1165-changed-files.txt)。製品の変更と、旧フィールドを直接参照していたテスト fixture の移行を含む。

## 変更範囲と条件の対応

| 条件 | 実装 |
| --- | --- |
| 型・owner・generation・same_output | `src/app/shown_viewport_output.rs`: `ShownViewportOutput` と各読み取り helper |
| S1/R1 表示開始時の成立・末尾再公開の廃止 | `src/ui_fullscreen.rs`: `render_fullscreen_viewport_with_outcome` / loading shell / `show_native_video_black_backdrop` の `claim_shown_viewport_output` |
| S5 既存出力への hide | `src/ui_fullscreen.rs`: `hide_owned_viewport_output`。保存 ID・種類・window_id の HWND を使用 |
| R2/S2 退役と解放 | `src/app/viewer_context_registry.rs`: `retire_context_with_close_owner` → `release_retiring_context_output`。Standalone は正確な binding を移譲、hidden 描画なし |
| R4 standalone callback | `src/app/viewport_retirement.rs`: `accept_viewport_close_request` の出力 ID 照合と owner mount |
| Building 公開・Abort | `src/app.rs`: `adopt_active_detached_viewport_runtime_from_passive` と各復帰 commit 後の明示 ID claim |
| S4 always-new | `src/app.rs`: `finish_active_detached_session_handoff` / `prepare_detached_image_windows_for_open`。旧出力の解放と新 runtime reset の条件を分離 |
| R3/S3 末尾 | `src/app/gamepad_input.rs`: `ActiveContextUpdate.cleanup_output`、`src/app.rs`: mount 最後の計算と root への受渡し、`shown_viewport_output.rs`: `fs_viewport_cleanup_pending` |
| 共通継続条件 | `src/ui_fullscreen.rs`: `shown_viewport_holdover_wanted`。keep-alive と `shown_viewport_cleanup_pending` が共有 |
| R5 Closing の保護解除 | `src/app.rs`: `active_detached_session_owns_visible_fullscreen_viewport` |
| 所有 Standalone の recreate | `src/app.rs`: content teardown / folder-nav 保存復帰 |
| その他の読み手 | `src/tray_integration.rs`, `src/app/native_video.rs`, `src/app/test_script_support.rs`, `src/app/update_phases.rs` と App の focus / close 対象 / ログ。全部閉じる・remote の既存 lifetime 判定は維持 |

## 追加・補強テスト

すべて実行前。下記は実装した検査の対応であり、合格記録ではない。

| T | テスト名 / 所在 |
| --- | --- |
| T1/T2 | `multiwindow_scenario_tests::section1165_t1_t2_root_idle_detached_output_is_not_main_cleanup` (本物 root、main/子/出力の前提、4フレーム) |
| T2/型 | `shown_viewport_output::identity_tests::section1165_same_output_ignores_recreate_but_compares_owner_and_generation`、`tests::section1165_output_identity_preserves_its_standalone_recreate_request` |
| T3 | `viewport_retirement_tests::section1165_t3_child_standalone_retirement_never_reacquires_binding` (GC有無・正確な1回移譲)、`section1165_t3_pre_session_detached_retirement_releases_only_its_output`。既存 remote acquire GC有無テストは移行して維持 |
| T4 | `ui_fullscreen::shown_viewport_output_1165_tests::t4_rendered_f12_first_and_existing_outputs` (実render中F12、初回/表示済×双方向)、`t4_initial_claim_survives_destination_change_until_exact_hide` |
| T5 | `shown_viewport_lifecycle_tests::section1165_t5_handoff_adopt_preserves_passive_identity` (実A→B→A、Visible(false)なし)、`section1165_t5_always_new_rebind_resets_new_window_transients` |
| T6 | `viewport_retirement_tests::section1165_t6_child_standalone_callback_uses_owner_and_generation` |
| T7 | `shown_viewport_lifecycle_tests::section1165_t7_building_adopt_abort_never_publishes_output` |
| T8 | `section1165_t8_sessionless_retirement_releases_only_its_output`、既存 `always_new_detached_video_survives_main_context_change` / `parked_live_native_activation_waits_until_passive_render_handoff` に ID・owner assert 追加 |
| T9 | `tests::shown_output_transition_1165::t9_precommit_video_host_failure_retires_its_actual_output_without_hidden_recreation` (host前commit実render→NativeFailed→retirement)、`ui_fullscreen::shown_viewport_output_1165_tests::t9_failed_switch_cleanup_uses_saved_output_id_and_hwnd` |
| T10 embedded | `t10_embedded_hide_leaves_unowned_detached_output_untouched` |
| T10 tray | 既存 `tray_restore_retains_detached_visibility_until_the_host_is_placed` / `tray_restore_keeps_plain_viewport_visibility_immediate` と関連 tray テストを型付き出力へ移行 |
| T10 folder-nav | 既存 `detached_folder_nav_close_preserves_viewport_host_for_reopen` / `fullscreen_folder_nav_close_preserves_still_viewport_for_reopen` を所有出力・generation の fixture へ移行 |
| T11 | `t11_cleanup_is_consumed_once_by_keepalive`、既存 `finalized_active_detached_close_skips_hidden_cleanup_frame` (退役後0回) |
| T12 | `section1165_t12_password_holdover_uses_child_mount_and_cancel` (main pending非干渉)、既存 `archive_root_list_fallback_tests::section1936_settings_dialog_at_take_preserves_main_and_history` (mount結果→unmount後Closing→製品root述語) |

既存 fixture の全移行一覧は [135件の一覧](section1165-migrated-tests.txt)。削除したテストはない。特に次の変更を確認すること:

- `reactivating_paused_detached_book_reuses_bundle_without_reenumerating`: 型で表現不能な Detached+recreate を除き、generation 202 の保持・復帰出力 Detached(10) を検査。
- `finalized_active_detached_close_skips_hidden_cleanup_frame`: 同じ不可能な組合せを除き、generation 202 維持・hidden cleanup なしの目的を保持。
- `fullscreen_viewport_id_stays_detached_for_failed_switch_cleanup` は `output_identity_stays_detached_for_failed_switch_cleanup` に改名。新描画先の推測 ID ではなく既存出力の ID を直接検査。
- dynamic presentation fixture のみ `shown_viewport_fixture_output` を使用。既存 lease を参照し、新規 allocate/bind はしない。embedded・grid・明示的な未表示 fixture は None を保つ。presentationだけ設定していた builder fixture は表示管理開始済みの出力として明示した。

## RED 確認・未確認事項

T1 は [legacy RED patch](section1165-t1-legacy-red.patch) を基点の使い捨て checkout に適用し、まず旧式抽出だけの段階で実行する。その後に全実装を反映して同じテストを実行する。詳細手順は設計書 §9.10。patch の基点への適用可能性は確認済みだが、RED 自体は未観測。

実装上の具体化は、false の mount 判定にも出力を添える tuple、出力の種類で hide builder を選ぶこと、描画の detached 述語と proposed 出力を合わせること。設計方針の変更はしていない。正常操作の機能制限・永続データ変更はない。範囲外のコード修正は行っていない。

共通の holdover 述語も当該出力の Closing を優先する。キャンセル後に pending がまだ残る場合でも、root の末尾だけが cleanup を要求し続け、keep-alive が継続描画する食い違いを作らない。T12 は password request を残した Closing についてもこの共通述語を検査する。

型・借用・実renderのテスト前提を含め、コンパイルと全テストの成立は共有 runner の確認待ち。実装の独立レビュー ACCEPT はまだない。
