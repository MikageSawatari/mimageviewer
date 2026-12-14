# §1.1094 段 A の実装と引継ぎ (2026-12-15 更新)

対象は `loopanim-1094-stageA-brief.md` と [正本の設計](sns-animation-tool-plan.md)。
専用ツリー `G:\home\mimageviewer-loopanim1094`、`feat/loop-anim-1094` の未コミット差分。
実装担当はcargo・整形・製品起動・コミットを実行していない。統括が`render.rs`のテスト内クロージャへ`x: usize, y: usize`の型を付け、ワークスペース全体を整形した。
統括の対象122件の実行結果は113件成功・9件失敗。以下の追加修正は再検査待ちで、成功の記録ではない。
確認用バイナリもこのセッションでは作らない。実行時の見た目・応答時間について実装担当の観測は無い。

## 統括の決定 (2026-12-15)

1. 正本§13のfs_upload_backlogの「1フレーム1枚」は現コードと違う。
   `src/app.rs:106488`付近の注釈と`:106738`付近の選択は、現在ページと先読み1枚を扱う。
   viewerのindexに結び付いた型であり、汎用の予約APIは無い。現差分はsourceと派生データで専用の1枚枠を共有する。
   統括は専用の1フレーム1枚枠を維持すると決定した。正本§13をこの規律に更新し、既存backlogは変更しない。
2. `JiggleKind`が式を決める。弾むと呼吸は縦、柔らかく揺れるは横の式で描く。`JiggleAxis`は型・UI・JSONから廃止した。
   弾むと呼吸の違いは既定値だけ。仮に弾む／柔らかく揺れるは強さ4%・2周回、呼吸は1.5%・1周回とした。
   種類を選び直すと強さと周回数の既定を反映し、固定する側は保持する。未リリースのため旧JSONからの移行は行わない。

この2点は決定済みで、利用者への未回答の質問は無い。

今回の変更ファイルは `src/loop_anim/model.rs`、`derive.rs`、`render.rs`、`src/ui_loop_anim.rs`、
`src/ui_loop_anim/tests.rs`、`src/context_menu_model.rs` と、`docs/` の本書・`sns-animation-tool-plan.md`・
`README.md`・`architecture-overview.md`・`async-architecture.md`・`keymap-spec.md`・`ui-responsiveness.md`。

## 統括の9失敗への対応

- メニュー5件: ラベル列と表示上のoffsetが新項目追加に追随していなかった。`resolved_order`は既存IDの相対順と新IDのcanonical slotを保っていたため、実装は変更せず期待列を更新した。
  旧設定・逆順custom設定をJSONで往復し、CreateAiCaptions／CombineReopenの既定位置・既存の順序・非表示・区切り線・動的グループを保つ回帰を追加した。
- Space repeat: eguiは受信repeatフラグをkeys_downから再計算する。先行press無しのrepeatという不正なテスト列を、press→次frameのrepeat/releaseへ修正した。repeatを再生操作にする変更は無い。
- focused control: テストが`run_ui`のFullOutputを捨て、フォントのTexturesDeltaを未処理のまま破棄していた。既存headless_paint_outputを通して毎frameのdeltaを消費する。
- accessible name: 空ラベルの効果ON/OFF 8個とComboBox 3個に名前が無かった。効果名付きの読み上げ名と、共通choiceの引数labelをAccessKitへ渡す。アクセシビリティ検査は維持する。
- Remote: ループセッションは閉じていたが、Remote所有中の既存`remote_session`モーダルを「無し」と期待していた。閉鎖後の理由を厳密に検査し、切断→Local復帰後に両gateが解除されるまで検査する。

## 変更のまとまり

| ファイル | 内容 |
| --- | --- |
| `src/loop_anim/model.rs` | doc・層・mask・source・basis・effect・camera・recipe v1・export設定。範囲と既定の唯一の表。64MiB preflight、軽いwork_size/層数読取り、DocumentBudget、全mask・数値・線点・絶対path・vの検査。doc/recipeは直接Deserializeしない。保存も型付きサイズエラー |
| `src/loop_anim/timing.rs` | コマ数、位相、周期、ラインボイルの切替、時間の円、カメラ、粒子・きらめき・光の走りの純粋関数 |
| `crates/local-adjust-core/src/lib.rs` | 借用MaskSpec、evaluate_mask、取消版、矩形の前半評価。既存wrapperに不透明度を残す |
| `src/loop_anim/derive.rs` | 完全snapshot、単位Arc再利用、待ち1件、取消、resident/target/applied。流れ場、距離場、外接矩形、折り返し注意、worker内upload bytes準備 |
| `src/loop_anim/render.rs` / `render.wgsl` | 共通WGSL、変位・流れ・freeze・カメラ・下地。独立preview/export pipeline・uniform・bind group。必要な配列層だけ確保し、再配置時は既存層をGPU copy。予算と出力bufferも含む割当量 |
| `src/loop_anim/source.rs` | 元画像のworker読み込み、既存canonicalのアニメーション判定、縮小・hash・mask入力。ZIP/PDFにも対応 |
| `src/ui_loop_anim.rs` / `tests.rs` | phaseを持つモーダル、効果・mask・cameraつまみ、線点入力、pan/zoom、枠表示、再生・位置・周期、固定キー |
| `src/context_menu_model.rs` / `src/ui_dialogs/context_menu.rs` | 右クリック項目と可否理由、共有のnative/egui配送、順序テスト更新 |
| `src/app.rs` / `src/app/update_phases.rs` / `src/remote_ipc/ui.rs` | App所有、2つのモーダル判定、ROOT描画、Remote取得・終了で取消して破棄 |
| `src/vram_budget.rs` / `src/app/vram_accounting.rs` | LoopAnimation subsystem、実GPU割当の会計 |
| `src/lib.rs` / `src/loop_anim/mod.rs` | モジュール登録 |
| `Cargo.toml` / `Cargo.lock` | 既存transitiveのbytemuckを直接依存へ追加。Color32のuploadをコピーなし・unsafeなしで借用 |
| 関連設計文書 | モジュール、worker、応答性、固定キーと本記録の索引 |

## 式と境界の置き方

- 時間だけに依存するsin/cos・周期の位相・時間の円・描き直し番号・カメラの補間係数はRustでuniformへ前計算。
  WGSLは空間のnoise、距離、流れの空間ηと2相の重みを所有する。Rustの流れの重みの式はテスト専用。
- A3の前半は、元mask→手動追加／削除→反転の一箇所。全種類の評価は画素ごとの式と図形coverageで、近傍参照が無いので矩形のhaloは0。
  全体評価も同じ前半を全画像の矩形で呼び、後で拡張・ぼかしを付ける。
- stroke_previewは段Bで追加。段Aではtextureを確保しない。予算式には将来の1枚を含む。
- previewのGPUテストはpaint callbackのprepare/paintをoffscreenへ向けて読み戻す。exportは別DrawResourcesで描き、両方の値を式に照合する。
- ZIPはcanonicalのArchiveEntry、PDFは既存decode_composite_source_for_materialization_with_priorityを使う。
  パスワードはUIでsnapshotだけ取りworkerでresolveする。アニメーションのGIF/APNG/WebPはcanonicalの既存判定で拒否する。
  段Aは保存済み編集・回転等を合成せず元画像を使う。
- 深度の型・視差は段F。DB・自動保存・Undo・全mask道具・La*・終了／トレイの詳細・後片付けはB/C。
  色と光・粒子・プリセットはD、公開文書は正本§17のE。SettingsやDBの追加は無い。

## 追加テストとrunner引継ぎ

以下は**追加した検査内容**で、成功の記録ではない。共有runnerでコンパイル・実行する。

| nextest filter (`-E`) | 主な追加テスト名 |
| --- | --- |
| `test(/loop_anim::model::tests::/)` | `quantized_recipe_and_source_free_draft_are_stable`, `all_nine_masks_with_four_planes_fit_document_budget`, `preflight_bounds_bytes_size_layers_and_decoded_planes`, `checked_readers_reject_version_paths_and_semantic_ranges`, `masks_validate_all_sources_and_override_values`, `pixel_space_shapes_keep_existing_off_canvas_semantics`, `effect_paths_cycles_and_layer_identity_are_bounded`, `limited_writer_returns_typed_size_error`, `export_defaults_and_duration_limits_use_actual_frame_period`, `camera_export_crop_and_tiny_dimensions_are_checked` |
| `test(/loop_anim::timing::tests::/)` | `frame_rounding_and_real_duration_match_half_frame_bound`, `redraws_are_evenly_spaced_and_cyclic`, `flow_weights_sum_to_one_and_wrap_at_zero_weight`, `continuous_time_uniforms_close_at_cycles_boundaries`, `sweep_starts_and_ends_outside_image` |
| `package(local-adjust-core)` | 既存の全mask回帰と、新規`mask_spec_keeps_opacity_in_layer_wrapper`, `mask_rect_add_subtract_then_invert_matches_committed_front_half`, `mask_rect_all_source_kinds_match_full_image_without_halo` |
| `test(/loop_anim::derive::tests::/)` | `skipped_revision_still_uploads_complete_snapshot`, `target_undo_after_mask_only_upload_restores_each_unit`, `newer_target_during_upload_tracks_actual_resident_and_removals`, `unchanged_units_share_arcs_and_mask_change_does_not_rebuild_flow`, `changed_layer_only_recomputes_its_mask_and_keeps_complete_snapshot`, `worker_replaces_one_queued_request_and_discards_stale_result`, `cancel_drops_queue_and_rejects_new_requests`, `source_is_arc_shared_and_upload_bytes_match_cpu_values`, `cancelled_field_builds_return_no_upload_payload_even_with_no_paths`, `straight_flow_field_points_along_line_even_far_away`, `flow_field_interpolates_lines_and_uses_nearest_far_line`, `distance_field_uses_mask_maximum_and_empty_roots_are_zero`, `sway_distance_rebuilds_when_mask_maximum_changes_and_freeze_full_is_constant`, `coincident_ripple_centers_warn_for_summed_folding_and_boundary_motion`, `jiggle_bounds_and_folding_warnings_do_not_modify_document` |
| `test(/loop_anim::render::/)` | CPUのWGSL構文・予算、GPUの色・変位0・mask0・freeze・boil・揺れ・ぷるぷる・複数flow・位相継ぎ目・camera・配列再配置。GPUは`gpu_tests`子module、device生成前のgroup guard付き |
| `test(/ui_loop_anim::tests::/)` | `loop_anim_admission_counts_every_selected_item_without_expanding_stacks`, `loop_anim_modal_registers_both_admission_gates_and_remote_drops_session`, `loop_anim_canvas_points_roundtrip_after_zoom_and_pan`, `loop_anim_fixed_header_footer_and_scroll_body_fit_small_screen`, `loop_anim_fixed_space_consumes_both_edges_and_ignores_repeat`, `loop_anim_space_press_and_repeat_do_not_click_a_focused_control` |
| `test(/loop_anim::source::tests::/)` | `loop_anim_work_size_preserves_small_and_extreme_images`, `source_job_drop_cancels_without_waiting_for_a_worker` |
| `test(/context_menu_model::tests::/)` | `loop_anim_context_entry_follows_flipbook_and_keeps_disabled_reason` と既存catalog・順序・layout回帰 |

最初のまとめたfilterは `test(/loop_anim::/) | test(/ui_loop_anim::/) | test(/context_menu_model::tests::/)`。
2026-12-15に `jiggle_kind_selects_formula_defaults_and_axis_free_json` と
`loop_anim_insertion_preserves_saved_custom_order_and_existing_item_settings` を追加した。
既存GPUテスト `jiggle_inverse_scale_and_horizontal_anchor_match_analytic_points` は3種類すべてを同じ強さ・周期で検査する。
local-adjust-coreは別に全件を実行する。GPUのみは `test(/loop_anim::render::gpu_tests::/)`。
本体の広いgateの要否と再利用は設計担当が判断する。

警告検査は設計担当が `python scripts/check_rust_warnings.py` を実行する。
段C/DのJSON・export・粒子用の未使用APIには理由付きの限定allowを付けた。
他の新規コードのdead_code/unusedと型は、実際のcompilerでの確認がまだ必要。

## 非cargo検査と今後の検証

- `python scripts/check_ui_glyphs.py`: 危険なUIグリフ0件。
- `git diff --check`: 差分の空白エラーなし (既存2ファイルのLF→CRLF予告のみ)。
- 独立実装レビューは今後、統括が別に実施する。実装担当はレビュー結果を記載しない。

製品起動・実機確認の承認は求めていない。設計担当が自動検査を通した後にビルドを用意し、利用者へ見た目確認を引き継ぐ。
