# §1.1094 段 A の実装と引継ぎ (2026-12-15 更新)

対象は `loopanim-1094-stageA-brief.md` と [正本の設計](sns-animation-tool-plan.md)。
専用ツリー `G:\home\mimageviewer-loopanim1094`、`feat/loop-anim-1094`。段A本体は統括が`e96b17105`としてコミット済みで、以下のレビュー指摘対応はその後の未コミット差分。
実装担当はcargo・整形・製品起動・コミットを実行していない。統括が`render.rs`のテスト内クロージャへ`x: usize, y: usize`の型を付け、ワークスペース全体を整形した。
統括の対象122件の実行結果は113件成功・9件失敗。以下の追加修正は再検査待ちで、成功の記録ではない。
確認用バイナリもこのセッションでは作らない。実行時の見た目・応答時間について実装担当の観測は無い。

## 統括の決定 (2026-12-15)

1. 正本§13のfs_upload_backlogの「1フレーム1枚」は現コードと違う。
   `src/app.rs:106488`付近の注釈と`:106738`付近の選択は、現在ページと先読み1枚を扱う。
   viewerのindexに結び付いた型であり、汎用の予約APIは無い。現差分はsourceと派生textureで専用の1枚枠を共有する。小さいuniformは枠を使わず即時反映する。
   統括は専用の1フレーム1枚枠を維持すると決定した。正本§13をこの規律に更新し、既存backlogは変更しない。
2. `JiggleKind`が式を決める。弾むと呼吸は縦、柔らかく揺れるは横の式で描く。`JiggleAxis`は型・UI・JSONから廃止した。
   弾むと呼吸の違いは既定値だけ。仮に弾む／柔らかく揺れるは強さ4%・2周回、呼吸は1.5%・1周回とした。
   種類を選び直すと強さと周回数の既定を反映し、固定する側は保持する。未リリースのため旧JSONからの移行は行わない。

この2点は決定済みで、利用者への未回答の質問は無い。

9失敗への対応で変更したファイルは `src/loop_anim/model.rs`、`derive.rs`、`render.rs`、`src/ui_loop_anim.rs`、
`src/ui_loop_anim/tests.rs`、`src/context_menu_model.rs` と、`docs/` の本書・`sns-animation-tool-plan.md`・
`README.md`・`architecture-overview.md`・`async-architecture.md`・`keymap-spec.md`・`ui-responsiveness.md`。

## 統括から渡された独立実装レビューの3指摘への対応

統括が3件とも事実と判断した指摘への修正。実装担当はcargo・コミット・ブランチ切り替えを行わず、変更後の実行検証は統括に引き継ぐ。

- カメラ: 書き出しの基準枠と始まり／途中の枠について、X・Yの倍率比が等しいことを検査する。draftでは始まりの枠から推定した一つの基準を両方に使う。
  比較は倍率比の相対誤差`1e-4`を基本とする。境界はf64で引き算し、f32座標の丸め幅を枠の幅・高さで割った誤差分だけ考慮する。
  これにより1×2560／2560×1の狭い切り取りでも等方拡大を受け付け、X=1・Y=1.25などの非等方な枠は拒否する。
- 波紋: 半径5 logical pointsのつまみの押下で既存中心を捕捉し、ドラッグで移動する。つかんだ位置と中心のずれを保ち、画像外へドラッグしたときは0〜1に制限する。
  空の場所のクリックは4点まで追加し、つまみ上のクリックやドラッグ終了では点を追加しない。削除は1点を下限とする。
  選択変更・枠プレビュー・フォーカス喪失では捕捉を解除する。描画とhit判定は同じ半径・同じcanvas_from_work相当の変換を使う。
- 同型入力の確認: 流れのpathsと揺れのrootsの既定は空で、「線を消す」で全削除できる。線形／円形マスクとカメラは数値で位置を変更できる。
  既定の点や線を変更できない同型の入力は他に見つからなかった。流れ／揺れの空の既定から線を作るhandler回帰も追加した。

今回の変更ファイルは `src/loop_anim/model.rs`、`src/ui_loop_anim.rs`、`src/ui_loop_anim/tests.rs`、本書と`docs/sns-animation-tool-plan.md`。
追加したテストは以下の6件（未実行）。

- `camera_requires_uniform_zoom_for_the_export_aspect`
- `camera_relative_comparison_accepts_uniform_extreme_crops`
- `ripple_handler_moves_the_default_center_in_work_coordinates_without_adding`
- `ripple_handler_limits_addition_keeps_handles_movable_and_deletes_to_one`
- `ripple_handler_cancels_capture_on_selection_readonly_and_focus_changes`
- `flow_and_sway_handlers_start_without_fixed_default_lines`

絞ったnextest filterは `test(/loop_anim::model::tests::camera_/) | test(/ui_loop_anim::tests::ripple_handler_/) | test(/ui_loop_anim::tests::flow_and_sway_handlers_/)`。

## 第3の意見から渡された4指摘への対応

- 縮小: 使用中のfast_image_resize 5.5.0では`ResizeOptions::default().mul_div_alpha`がtrueで、U8x4の畳み込み前後にMulDivを実行する。旧ラッパーの「プレマルしない」というコメントは事実と違っていた。
  `use_alpha(true)`を明示してコメントを直した。素材準備の画素処理を切り出し、半透明の白い境界・透明部分の黒／ゴミ色を持つ8×2画像の縮小でRGBが暗くならず、previewとmaskが同じ縮小結果から作られることを検査する。
- ハッシュ: 作業画像の幅→高さ (各u64 little-endian) →行順のpremultiplied RGBA8画素をSHA-256に入れ、先頭8byteをu64 little-endianで読む固定規則に変更した。縮小前のcomposed_sizeは維持する。
  固定digestのfixtureと、寸法・画素順が異なる場合の回帰を追加した。
- Flow seed: u32の全bitをxorで0〜1023へ畳んでからf32に変換する。異なるseedの模様、高位bitの寄与、u32::MAX等でcellごとの寄与が残ることをWGSLのhash4と同じ式のCPU評価で検査する。
- uniform: `UploadState::upload_uniforms`で未反映のuniformを全件書き、各成功を同じresidentへ記録する。UIはlayout変更→uniform全件→許可が残っていればtexture1枚→preview更新の順に進む。
  セッション全体にあった同一フレームのearly returnをtextureの箇所へ移し、sourceや別textureが枠を使った再passでもuniformを反映する。
  空間マスクから定数への切り替えを効果とfreezeで同時に行い、別層のFlow textureが待機中でも両方のmask_constantが反映され、appliedはtexture完了まで進まない状態遷移を検査する。再passでは同じuniformを重複して書かないことも検査する。

今回の変更ファイルは `src/fast_resize.rs`、`src/loop_anim/source.rs`、`derive.rs`、`render.rs`、`render.wgsl`、`src/ui_loop_anim.rs`、本書と`docs/sns-animation-tool-plan.md`。
追加した以下の5件は未実行で、統括がcargoで再検査する。

- `source_resize_preserves_translucent_edges_and_matching_mask_pixels`
- `composed_hash_has_a_fixed_dimensions_then_pixels_byte_contract`
- `flow_seed_changes_the_spatial_pattern_and_uses_high_bits`
- `large_flow_seeds_preserve_the_cell_contribution`
- `removed_mask_slots_apply_all_constants_before_pending_textures`

絞ったnextest filterは `test(/loop_anim::source::tests::/) | test(/loop_anim::render::tests::/) | test(/loop_anim::derive::tests::removed_mask_slots_/)`。既存のupload状態遷移とGPU回帰も統括の再検査対象とする。

## 第3の意見の画面・App接続に関する4指摘への対応

- 数値入力: `knob`・回数・線の揺れの枚数・1ループの秒数を画面内の`numeric_slider`へ通し、DragValueの応答を`track_drag_value_focus`へ登録した。
  Slider全体の応答はレールと数字のsenseを合成するため、`read_response`で対象widget自身の応答を読み、drag-onlyのレールは除外する。PanelSlider本体と他画面の呼び出し元は変更していない。
  モーダルのキー処理を描画前の所有取得／描画後のhandlerへ分け、Escのbegin_passやlost_focusで契約が消えた後もその押下をモーダルの閉鎖へ使わない。編集へ渡したSpaceは再生操作へ取らず、Escのnativeの残りはwidget処理後にclaimする。
  4種類の実描画を通る数値編集、Escの編集終了、Spaceの入力欄への配送、編集終了後の固定キーをheadless handlerテストへ追加した。レールだけにfocusがある場合の固定キーも別に検査する。
- カメラ: 縦横比変更のzoomを`CAMERA_ZOOM`へ制限した。`camera_frame_at`に枠生成を集約し、extentを0〜1に制限してから中心をclampする。
  同じ計算を使っていた`camera_frame_controls`もこの関数へ通した。他のclampは固定の定数範囲で、この形の可変上下限は他に無い。1の直前／直後のf32、参照枠より1ULP広い枠、極端な画像寸法と全縦横比の組み合わせを検査する。
- 線の確定: ダブルクリックの2打目では点を追加せず`finish_path`だけを呼ぶ。2点未満・全点が同一位置の線は下書きを捨て、線数の上限を消費しない。
  流れ・揺れの両方で実際のclick→click→double-clickの順と、1点だけのダブルクリックの反復、ボタンからの長さ0の確定を検査する。
- メニュープレビュー: 全画面／余白／複数選択／種類の順で実画面の受付条件へ合わせた。ZIP本体・スタック・音声・見つからない項目は「1 枚の静止画を選んでください」、余白／複数選択は「1 枚の画像を選んでください」とする。
  全preview scenarioの理由・有効状態を検査し、全画面と余白では実メニュー同様に項目が無いことも検査する。

今回の変更ファイルは`src/ui_loop_anim.rs`、`src/ui_loop_anim/tests.rs`、`src/context_menu_model.rs`、本書と`docs/sns-animation-tool-plan.md`、`docs/keymap-spec.md`。
追加した以下の5件と、入力列を直した`flow_and_sway_handlers_start_without_fixed_default_lines`は未実行。

- `loop_anim_numeric_editing_owns_escape_and_space_until_editing_ends`
- `loop_anim_focused_slider_rail_keeps_modal_escape_and_space`
- `camera_frame_edits_and_aspect_changes_bound_roundoff_before_center_clamp`
- `flow_and_sway_handlers_discard_single_point_and_zero_length_paths`
- `loop_anim_preview_matches_grid_admission_conditions_and_reasons`

統括へのfilterは`test(/ui_loop_anim::tests::/) | test(/context_menu_model::tests::loop_anim_/)`。cargo・製品起動・コミット・ブランチ切り替えは実行せず、PNGの追加／更新も行っていない。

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
- 統括から受け取った3指摘への対応内容は上記。実行結果・再レビュー結果は未受領。

製品起動・実機確認の承認は求めていない。設計担当が自動検査を通した後にビルドを用意し、利用者へ見た目確認を引き継ぐ。
