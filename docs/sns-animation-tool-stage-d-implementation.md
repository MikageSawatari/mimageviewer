# §1.1094 段 D 実装記録

対象はHEAD `5cc3fdccf`からの色と光・粒子・組み込みプリセット。正本は[sns-animation-tool-plan.md](sns-animation-tool-plan.md) §2.1・§4.2・§7・§8・§12.2・§16・§17・§19・§27。

実装担当はcargo・ビルド・テスト・製品起動・コミット・ブランチ切替・PNG生成を行っていない。以下の「検査する」は追加テストの内容であり、実行結果ではない。初回実装時点では独立レビューも未実施。レビュー指摘への対応と統括の検証結果は末尾に追記する。

## 変更ファイル

| ファイル | 変更 |
| --- | --- |
| `src/loop_anim/model.rs` | 明滅・きらめき・光の走り・色の循環・粒子、enum/limits/既定値、EffectKind全11種、JSONの検査 |
| `src/loop_anim/derive.rs` | 新効果のuniform snapshot、変位の警告から除外、不要になった場を外す回帰 |
| `src/loop_anim/presets.rs`（新規）/ `mod.rs` | 8プリセットの純粋な文書生成、層上限/ID/カメラと後続操作 |
| `src/loop_anim/render.rs` / `render.wgsl` | 既存uniformへのpacking、色と光→粒子→編集mask overlay |
| `src/loop_anim/render/gpu_tests/stage_d.rs`（新規） | GPU式・継ぎ目・マスク・支持範囲・合成・preview/exportの回帰 |
| `src/ui_loop_anim.rs` | 効果の追加とつまみ、プリセットメニュー、popup所有、型付きマスク要求の接続 |
| `src/ui_loop_anim/stage_d.rs`（新規） | 新効果のつまみ、色picker、プリセットの採用と選択/筆/subjectの後続要求 |
| `src/ui_loop_anim/jobs.rs` | 通常のマスク操作とプリセットの完了を分ける型付き履歴方針 |
| `src/ui_loop_anim/stage_d_tests.rs`（新規） | UI/数値入力/小画面/プリセットとsnapshot定義 |
| `src/ui_loop_anim/stage_d_mask_tests.rs`（新規） | subject完了/取消/失敗とプリセットの1 Undo |
| `src/ui_loop_anim/export_tests.rs` | 既存C3の実worker往復を共有し、新5効果のGIF/recipe/Reopen往復を追加 |
| `src/ui_loop_anim/canvas_tests.rs` / `lifecycle_tests.rs` | 既存MaskJobPending fixtureに通常の履歴方針を明示。既存の期待は変更しない |
| 文書 | 正本§7.3/§7.6/§27、本記録、architecture-overview、async-architecture、preset-and-adjustment、ui-snapshot-policy、docs/README |

## 前提のコード照合

1. **uniform**：既存Layerはvec4を10個分（160 bytes）、Frameはヘッダ/編集6個＋8層で`(6 + 8*10)*16 = 1376 bytes`。既存のparams/field/aux/centersを効果ごとに使い分け、サイズ・binding・配列数を増やしていない。vec4の16-byte alignmentを保ち、最低16 KiBのuniform上限を下回る。GPUテストにも1376/160と実deviceの上限のassertを置く。実GPUでは未実行。
2. **描画順**：既存fs_mainは変位/流れ→下地合成の後に不透明RGBを持つ。そこへ色と光を一覧の逆順（一覧の上が後）、次に粒子を逆順、最後に編集中mask overlayを接続した。freezeは変位/流れだけに掛かり、新効果には渡さない。
3. **派生/会計**：きらめき・粒子はWGSLで点を決める。場・texture・binding・中間passを増やさず、既存のマスクとuniformだけを派生/アップロードする。LoopAnimationのVRAM式も変更不要。
4. **保存/書き出し**：新enumとlimitsを既存の検査済みrecipe/draft入口へ追加。C3の同じfrozen doc/gpu・offscreen WGSL・encoder・recipe保存・Reopenを通す。DB schema/IPC/Settings/KeyActionは変更しない。

主要な前提に停止を要する矛盾は見つからなかった。以下は未指定だった細部の具体化で、見た目の決定は§19の確認用ビルド2で利用者が行う。

## 設計との照合と仮の細部

| 正本 | 実装と判断 |
| --- | --- |
| §7.3 明滅 | 強さ0〜0.5、既定0.15。正弦はsin θ、脈打ちはmax(0,sin θ)^8。不透明encoded-sRGB RGBへ掛け、その層ごとに0〜1へ止める |
| §7.3 きらめき | 格子2〜12%（既定6%）、閾値60〜100%（85%）、強さ0〜2（0.65）、長さ0〜格子（既定格子の0.6倍）。GPUで点の素材を読み、PM.rgb+underlay*(1-a)を閾値/素材色に使う。3×3、有限の十字/斜め光、最後に画素pのMを掛ける。CPUの点/閾値場は作らない |
| §7.3 光の走り | 幅2〜40%（12%）、柔らかさ0〜20%（6%）、強さ0〜2（0.35）、向き/色/cycles。射影のmin/maxと有限帯、φ=0/1で画像外。「合成」は加算/スクリーン、既定スクリーン。比較後に片方へ絞る可能性を正本にも記載 |
| §7.3 色の循環 | 往復/一周、往復の量0〜π（π/3）、彩度保持既定ON。0.2126/0.7152/0.0722の等輝度平面で回転し、灰色からのRGB距離を彩度として扱う。色域外はchroma全体を同倍率で縮める（輝度を壊すチャンネル別clipを避ける） |
| §4.2/§7.3 粒子 | 4粒/タイル固定、T=max(short*sqrt(4/density), distance+sway+radius)。密度1〜256（64）は短辺平方あたりの希望数。Tが支持範囲で広がると実密度が下がることをtooltipへ表示。9×4の固定36候補で、粒数のための可変長ループを足さない。世代はfloor(cycles*φ+ψ) mod cycles。雪は横揺れ、雨は有限の線、光/雪は有限の柔らかい円。PM over |
| 粒子の暫定範囲 | 大きさ0.1〜5%（0.6%）：雨では全長、雪/光では半径。寿命距離0〜100%（25%）、雪の揺れ0〜25%（3%）、不透明度0〜1（0.7）。env=sin(πa)^2、光はさらに0.5+0.5sin(2πa)。全効果cycles=1〜16 |
| 数値/色/seed | 段Dの向きは0〜360度、色の循環の量は0〜180度で表示・入力し、構成/uniformはラジアンを維持。変換は共通のangle_knobへ集約し、未変更の表示/確定では保存値を丸めない。seedは通常追加/プリセットともstable ID由来で、uniformは上下16bitを有限f32へ分けて32bitを保つ。色pickerは自前のスクロール可能なpopupを使い、Foreground sublayer・native Esc・wheelの既存所有へ接続 |
| §7.6 プリセット | 上へprepend、既存層保持、空きstable ID、8層を超える組全体を拒否して通知。カメラは層数を増やさず既存を置換。各選択を1 Undoとして記録。名前/値は仮 |
| 呼吸のsubject | アドオンがあれば受付で既存lease/jobへ渡す。MaskJobHistory::ExtendPresetで完了だけを追加時の履歴に含め、別のUndoを作らない。要求を受け付けたframeの残りも既存の入力無しcanvas描画にし、Appがpending phaseを設置する前の後続Pressを配送しない。モーダルの間は別編集が入らない。取消/失敗はFullの追加層を残し、元のBの通常マスク操作はRecordのまま |
| 水面の手動mask | 揺らぎと光の走りは独立した空マスク。追加直後は揺らぎを選択してBrush/塗る/Baseにし、「動かす所を塗ってください」。光の走りも層を選んで塗る。2層を自動連動する状態は追加しない |
| §12.2 UI | 固定見出し/閉じる・固定footerを保ち、本文だけscroll。5効果×1093×614と200%相当を検査する。日本語名入力のIME helperと数値のfocus wrapperを維持。新しい固定キー無し |

## 追加テスト定義（実装担当は未実行）

追加は37件。うちGPU groupが25件（snapshot 11件を含む）、非GPUが12件。次の名前はテスト定義の一覧で、通過の証拠ではない。

### モデル/派生/プリセット（非GPU：8件）

- `loop_anim::model::tests::every_effect_default_and_stage_d_choices_roundtrip_through_checked_readers`
- `loop_anim::model::tests::stage_d_ranges_cycles_and_sparkle_support_are_checked`
- `loop_anim::derive::tests::color_and_particles_need_only_uniforms_and_do_not_warn_about_displacement`
- `loop_anim::derive::tests::replacing_flow_with_light_removes_its_field_and_preserves_unchanged_mask`
- `loop_anim::presets::tests::all_presets_create_valid_documents_and_expected_followups`
- `loop_anim::presets::tests::preset_prepends_preserves_document_and_allocates_existing_id_gaps`
- `loop_anim::presets::tests::preset_capacity_rejects_whole_composition_and_camera_still_replaces`
- `loop_anim::presets::tests::preset_masks_and_breath_are_the_specified_sources`

### 描画（GPU：8件）

接頭辞は`loop_anim::render::gpu_tests::stage_d::`。

- `flicker_sine_pulse_and_underlay_are_encoded_srgb`
- `sweep_screen_add_formula_and_diagonal_endpoints`
- `hue_preserves_luminance_neutrals_and_optional_chroma_norm`
- `stage_d_masks_freeze_loops_and_preview_export_bytes`
- `sparkle_threshold_color_pulse_and_finite_length_are_gpu_sampled`
- `sparkle_and_particle_three_by_three_cover_tile_borders`
- `particles_are_premultiplied_over_and_color_layers_follow_ui_order`
- `editing_mask_overlay_is_above_color_and_particles`

3×3の支持範囲は、同じWGSLの近傍だけ5×5へ広げたGPU pipelineとの全byte比較で検査する。雨/雪/光、斜め移動、最大サイズ/雪揺れ、u32::MAXのseedを含む。式の期待は小さな画像の数点だけ計算し、CPU描画の参照実装は作らない。

### UI（非GPU：4件）

接頭辞は`ui_loop_anim::stage_d_tests::`。

- `stage_d_numeric_controls_accept_each_character_and_keep_focus`
- `stage_d_preset_menu_dispatches_all_eight_entries`
- `stage_d_numeric_editors_own_space_and_escape_for_every_effect`
- `stage_d_all_effect_panels_keep_fixed_controls_and_scroll_to_end_at_200_percent`

scroll到達の回帰は8層の最大容量の一覧を使い、短い明滅のつまみでも明確にoverflowする条件で検査する。新snapshotは1層の通常のつまみ表示とする。

### 編集/書き出し（GPU：6件）

接頭辞`ui_loop_anim::stage_d_tests::gpu_tests::`の4件：

- `stage_d_all_presets_adopt_once_preserve_existing_layers_and_undo_once`
- `stage_d_preset_rejection_preserves_document_selection_and_history`
- `stage_d_camera_preset_replaces_camera_at_layer_limit_as_one_separate_undo`
- `stage_d_breath_and_water_presets_route_follow_up_without_extra_undo`

別の2件：

- `ui_loop_anim::stage_d_mask_tests::gpu_tests::stage_d_breath_subject_completion_is_part_of_the_single_preset_undo`
- `ui_loop_anim::export_tests::gpu_tests::stage_d_actual_app_export_and_recipe_reopen_preserve_all_color_light_and_particle_layers`

### 新しいsnapshot（GPU：11件）

接頭辞は`ui_loop_anim::stage_d_tests::gpu_tests::`。PNGは統括が生成して目視する。200%相当は既存と同じ論理画面半分のfixtureを使う。

| テスト名 | baseline名 |
| --- | --- |
| `stage_d_snapshot_flicker_dark` | `loop_anim_stage_d_flicker_dark` |
| `stage_d_snapshot_flicker_light_200_percent` | `loop_anim_stage_d_flicker_light_200_percent` |
| `stage_d_snapshot_sparkle_dark` | `loop_anim_stage_d_sparkle_dark` |
| `stage_d_snapshot_sparkle_light_200_percent` | `loop_anim_stage_d_sparkle_light_200_percent` |
| `stage_d_snapshot_light_sweep_dark` | `loop_anim_stage_d_light_sweep_dark` |
| `stage_d_snapshot_light_sweep_light_200_percent` | `loop_anim_stage_d_light_sweep_light_200_percent` |
| `stage_d_snapshot_hue_cycle_dark` | `loop_anim_stage_d_hue_cycle_dark` |
| `stage_d_snapshot_hue_cycle_light_200_percent` | `loop_anim_stage_d_hue_cycle_light_200_percent` |
| `stage_d_snapshot_particles_dark` | `loop_anim_stage_d_particles_dark` |
| `stage_d_snapshot_particles_light_200_percent` | `loop_anim_stage_d_particles_light_200_percent` |
| `stage_d_snapshot_preset_menu_dark` | `loop_anim_stage_d_preset_menu_dark` |

既存のPNG/スナップショット期待は変更していない。既存パラパラ/画像の結合/3D写真/補正レイヤーの製品コードも変更しない。新プリセットメニューと11種の追加一覧はUI差分になるため、統括の既存snapshot比較で差が見つかれば、更新せず差の範囲を判断する。

## 既存テストへの追従

- ALLが11種になるため、1文書へ全部入れていたモデルの量子化回帰は8層以内へ絞る。全11種と新enumの往復は追加したchecked-reader回帰で検査する。
- 描画のALL依存2件は元の目的の変位/flow6種、連続5種を明示する。既存の期待画素と許容幅は変更しない。
- MaskJobPendingの既存fixtureへRecordを明示。Bのキャンセル/lease/stroke/履歴の期待は維持する。
- C3の実App書き出し回帰は従来のケースと新5層のケースで同じ関数を使う。保存/開き直しの比較・量子化幅の期待を維持する。

## 統括へ渡すfilterと未実施

```powershell
# 新規だけ（snapshotは初回PNG生成が必要）
cargo nextest run -p mimageviewer --lib -E 'test(stage_d) | test(loop_anim::presets) | test(color_and_particles_need_only_uniforms) | test(replacing_flow_with_light)'
# 既存のマスク/書き出し/保存経路を含む関連範囲
cargo nextest run -p mimageviewer --lib -E 'test(loop_anim) | test(anim_export) | test(depth_export) | test(ime_focus) | test(panel_slider)'
```

GPUの追加25件はすべて`gpu_tests`配下にあるため既存nextest groupの名前規則に入る。新snapshot 11件のbaseline生成・目視と、更新指定なしの再比較を統括が行う。

実装担当の検証は直接rustfmtによる整形/静的構文確認、`git diff --check`、`python scripts/check_ui_glyphs.py`の静的lintだけ。Rustの型検査・WGSLのコンパイル・テストの実行結果、画素・性能・実画面の見た目の確認は無い。§19の確認用ビルド2による式/合成/プリセットの見た目の選択も未実施。

## 統括の関連テスト結果と3件の修正

統括が`test(loop_anim) | test(anim_export) | test(depth_export) | test(ime_focus) | test(panel_slider)`を実行。型検査とWGSLは通過し、357件中354件成功・3件失敗と報告した。新snapshotのうち効果パネル10件のPNGは統括が作成済みで、プリセットメニュー1件は未作成。実装担当はこれらを実行/生成していない。今回の修正後のcargoテストと未作成PNGの生成も統括が担当する。

| 失敗テスト | 原因と対応 |
| --- | --- |
| `ui_loop_anim::stage_d_tests::stage_d_preset_menu_dispatches_all_eight_entries` / `ui_loop_anim::stage_d_tests::gpu_tests::stage_d_snapshot_preset_menu_dark` | 製品の`draw_session_with_input`は既にForegroundのArea。段Bの効果追加/ComboBoxと同じown_popupが、同じForegroundのpopupをその子へ登録する。一方、この2つの単体fixtureだけがbuild_uiのBackgroundへ直接menuを描き、異なるorder間のset_sublayerを呼んでいた。製品のレイヤーID/orderを`modal_layer`へ共通化し、fixtureもそれでForegroundのAreaを作る。実際のlayer ID/orderのassertを追加し、popupの検査を無効化したり、例外guardを足したりしない。製品のID/order/位置/移動可否は同じ。既に作成された10件のsnapshot fixtureは変更しない |
| `loop_anim::render::gpu_tests::stage_d::hue_preserves_luminance_neutrals_and_optional_chroma_norm` | 製品の彩度補正はpackingからWGSLまで接続されていた。旧入力[150,120,110]、φ=.25（一周の90°回転）の等輝度chroma補正倍率は約.989485。OFFのRGBは[141.312,118.544559,150]、ONは[141.147384,118.619333,149.744033]で、両方[141,119,150]へ丸められる。入力を[220,60,200]へ変更。倍率は約1.035705、OFFは[8.248,120.926280,220]、ONは[4.824749,121.526205,224.137350]で、色域内のまま[8,121,220]と[5,122,224]に分かれる。luma/灰色/chromaの許容幅とassert_neは維持し、製品の式は変更しない |

配色は通常のROOT画面の既存`os_theme::apply_resolved_with_contrast`と`ui.visuals()`を継承するmenu_buttonのまま。暗色固定のfullscreen用`dark_menu_popup`へ置き換えず、通常テーマを強制的に暗色化しない。プリセットのdark snapshotも既存のos_theme::apply_resolvedを使う。文字色の固定値は追加しない。

今回の変更は`src/ui_loop_anim.rs`、`src/ui_loop_anim/stage_d_tests.rs`、`src/loop_anim/render/gpu_tests/stage_d.rs`、本記録の4ファイル。変更したテスト名は上の3件で、追加/削除は無し。実装担当はスカラーの式の計算とソース照合、直接rustfmt、差分検査のみで、cargo・ビルド・テスト・製品起動・コミット・ブランチ切替・PNGの作成/更新は行っていない。

## 統括のsnapshot確認からの追加: 角度を度で表示・入力

統括が作成した光の走り/粒子のPNGでラジアンの表示が分かりにくいとの指示を受け、段Dの角度を度へ統一した。段Bの揺れはコード上「角度 (ラジアン)」であり、流用できる度のUIではなかったため、今回は変更しない。

変更ファイルは`src/ui_loop_anim/stage_d.rs`、`src/ui_loop_anim/stage_d_tests.rs`、正本§7.3/§27、本記録。

- 光の走り/粒子は「向き (度)」0〜360（既定45/90）、色の循環の往復は「量 (度)」0〜180（既定60）。
- 度とラジアンの境界を`AngleControl`と`angle_knob`へ集約。構成JSON/limits/uniform/WGSLは変更しない。向きが180より大きい入力は360を引いて既存の−π〜πへ収め、360は0と同じ向きになる。既存の負の値は正の度で表示する。
- 表示は小数1桁に整えるが、`fixed_decimals`による保存値の丸めは使わない。`SliderClamping::Edits`で描画時の書込みを止め、get/setは実際のf32保存値を返す。vendorのDragValueがフォーカス喪失時に元の表示文字列を再解析しても、未変更なら元の精度の値を返し、保存値を変更しない。同じ度の読み戻しもラジアンを再計算しない。既存の`numeric_slider`を通してIME/数値欄の保護を維持する。

追加テストは非GPUの3件。初回37件と合わせ新規40件（GPU25件、非GPU15件）となる。

| テスト名 | 検査内容 |
| --- | --- |
| `ui_loop_anim::stage_d::tests::stage_d_angle_degree_input_preserves_checked_radian_ranges` | 0/45/90/180/225/270/360度から保存ラジアンへの変換、向き/量の既存範囲 |
| `ui_loop_anim::stage_d::tests::stage_d_angle_degree_roundtrip_preserves_original_radian_bits` | 負値・ゼロ・±π・任意の小数を含む度への変換/読み戻し1000回でビット値が同じ |
| `ui_loop_anim::stage_d_tests::stage_d_angle_display_focus_and_blur_preserve_radian_bits` | 本番の効果つまみを描画し、3つの角度欄へ繰り返しフォーカス/未編集のEnter・フォーカス喪失を送って、角度のビット値と変更なしを検査 |

既存`stage_d_numeric_controls_accept_each_character_and_keep_focus`は度の小数入力（270.5/225.5/90.5）へ追従し、フォーカス維持/条件行の出入り/即時入力の比較に加えて、効果の実フィールドが期待するラジアンへ変わることを検査する。

統括が再生成するPNGは次の6件。実装担当はPNGを変更しない。

- `loop_anim_stage_d_light_sweep_dark.png`
- `loop_anim_stage_d_light_sweep_light_200_percent.png`
- `loop_anim_stage_d_particles_dark.png`
- `loop_anim_stage_d_particles_light_200_percent.png`
- `loop_anim_stage_d_hue_cycle_dark.png`
- `loop_anim_stage_d_hue_cycle_light_200_percent.png`

```powershell
# 今回の数値入力と保存値保持（非GPU）
cargo nextest run -p mimageviewer --lib -E 'test(stage_d_angle) | test(stage_d_numeric_controls_accept_each_character_and_keep_focus)'
# PNG再生成後のレイアウト/キー/描画を含む段D
cargo nextest run -p mimageviewer --lib -E 'test(stage_d)'
```

今回の型検査・テスト・PNG再生成は未実施で統括が担当する。実装担当はソースの照合、直接rustfmt、差分検査とUIグリフの静的lintのみ行い、cargo・ビルド・テスト・製品起動・コミット・ブランチ切替を行っていない。


## 1 回目の独立レビューへの対応（fix3）

段Dは734f025d9でコミット済み。統括から関連テスト360件成功・snapshot11件の報告を受けた。その後の独立レビュー3者の指摘を統括がコードで照合し、以下11件を修正対象と判断した。今回の実装担当はレビューを実施していない。修正後の型検査・WGSL・テスト・PNG生成/更新は未実行で、統括へ渡す。

| 項目 | なぜ起きたか / 直し方 | 回帰テスト（名前のstage_d接頭辞は省略しない） |
| --- | --- | --- |
| 1 水面で塗れない | Brush後続が道具だけ変更しexport_viewを残した。編集表示へ戻してから筆を有効化。書き出し表示中の編集禁止は維持 | GPU `stage_d_water_preset_leaves_export_view_and_accepts_canvas_brush`（本番canvasへ押す/動かす/離す） |
| 2 pickerが閉じる | revisionに伴う条件行の出入りが後続auto IDに混ざった。`editing_controls`で状態/notice行の後の操作全体を固定scope_idに入れる。メニュー・ComboBox・数値欄も同じ境界で安定化 | `stage_d_color_popup_survives_derive_status_and_notice_changes` |
| 3 小画面のpicker | vendorの固定275px面とRGB行が307pxの高さを超えた。vendorを変えず自前Popup+高さ制限ScrollAreaにcolor_picker_color32を置く。ROOTのテーマを継承、own_popup_idの所有を維持 | `stage_d_color_popup_fits_small_screen_and_200_percent_and_scrolls`（1093×614/546.5×307の画面内・スクロール・末尾のHue操作到達。PNG追加ではなくレイアウト検査） |
| 4 通知が見えない | edit.noticeを長い本文末尾で表示していた。全noticeの唯一の表示を本文先頭、プリセットの直前へ移動 | `stage_d_rejected_preset_notice_is_visible_before_eight_layer_panel` |
| 5 入力で光の長さが縮む | 格子の入力途中の下限を兄弟のlengthへ破壊的に適用していた。要求lengthは独立して保持/検査し、実際の支持範囲だけWGSLでmin(length,grain)。UI上限も独立のSPARKLE_LENGTH | `stage_d_sparkle_grain_typed_and_pasted_inputs_preserve_sibling_length`、`stage_d_sparkle_checked_json_preserves_requested_length_above_grain`、GPU `stage_d_sparkle_requested_length_clamps_only_rendered_support` |
| 6 seedのFTZ/NaN | u32のビット列をf32として評価させていた。上下16bitを整数値として有限f32へ格納しWGSLで復元。Sparkleはfield.y/z、Particlesはcenters[0].x/w。uniformサイズ不変 | GPU `stage_d_seed_halves_are_finite_exact_and_change_gpu_patterns`（1/2/9/MAXの全32bit復元と全ペア配置差） |
| 7 envelopeのpow | sinの丸めで負の底になり得た。`particle_envelope`でs*s。他のpowはmax(0,...)または非負距離textureが底で、同じ負底は無し | GPU `stage_d_particle_envelope_is_finite_at_lifetime_boundaries` |
| 8 揺れのラジアン | 前回の度変換を段Dだけへ適用した。段Bの手動の角度も同じangle_knobへ接続。保存はラジアン、未編集の確定で元のbitsを保持 | 既存`stage_d_numeric_controls_accept_each_character_and_keep_focus`と`stage_d_angle_display_focus_and_blur_preserve_radian_bits`をSwayまで拡張 |
| 9 閉じるフレームの所有 | liveなis_openだけを見るとvendorが閉じた同じpassを所有しなかった。was_openとPopup::showの戻り値のORで、そのフレームに表示されたpopupをown_popup_idへ渡す | `stage_d_color_popup_modified_escape_claims_both_deliveries_on_close_frame`（Ctrl+Escのegui/native両方） |
| 10 無変更Undo | vendorはHSV変更でchangedを返すが、RGBが同じ場合もあった。RGB配列の前後の差だけをcolorの戻り値にする | `stage_d_white_hue_edits_do_not_report_a_document_change`（白でHueバーのマーカー色が実際に変わることも検査）、GPU `stage_d_white_hue_edits_preserve_undo_and_existing_redo` |
| 11 呼吸の対象 | 前のmanual Base/OverrideSubtractを新しいFull/Subjectへ引き継いだ。プリセットで新規層を選ぶ受付時にmanualならBase、それ以外はNone（元の範囲）へそろえ、ExtendPreset成功時もNoneへそろえる。カメラだけのプリセットは対象を変えない。通常の層切替/Recordは維持 | GPU `stage_d_every_preset_selects_the_target_of_its_new_mask`、`stage_d_breath_preset_selects_original_range_for_every_previous_target`、既存GPU `stage_d_breath_subject_completion_is_part_of_the_single_preset_undo`を4対象×成功/取消/失敗へ拡張 |

新規テスト14件（GPU7件、非GPU7件）を追加。既存の数値入力/角度の未変更確定/被写体完了の3件を拡張し、描画probeのseed復元2か所を追従した。

### 変更ファイル

- `src/ui_loop_anim.rs`（状態/noticeと固定IDの境界、揺れの度表示、テストmodule登録）
- `src/ui_loop_anim/stage_d.rs`（picker/長さ/プリセット後続）
- `src/ui_loop_anim/jobs.rs`（プリセットの被写体成功時の対象）
- `src/ui_loop_anim/stage_d_tests.rs`（長さ入力、揺れ、modal背景のfixture）
- `src/ui_loop_anim/stage_d_fix3_tests.rs`（新規、popup/notice/履歴の回帰）
- `src/ui_loop_anim/stage_d_mask_tests.rs`（プリセットと本番canvas）
- `src/loop_anim/model.rs`（length要求値と検査境界）
- `src/loop_anim/render.rs` / `render.wgsl`（seed、support、envelope）
- `src/loop_anim/render/gpu_tests/stage_d.rs`（描画回帰）
- 正本§7.3/§27.1と本記録

### PNGと検証の引き継ぎ

presetメニューの`on_modal_layer` fixtureに、製品と同じscreen全体の`ui.visuals().window_fill()`を追加した。透明だった背景を直し、製品の配色と同じ所有にする。

更新対象のbaseline（実装担当はPNGを触らない）:

- `loop_anim_stage_d_preset_menu_dark.png`（modal背景）
- `loop_anim_stage_d_sparkle_dark.png` / `loop_anim_stage_d_sparkle_light_200_percent.png`（長さつまみの独立上限）
- `loop_anim_stage_d_light_sweep_dark.png` / `loop_anim_stage_d_light_sweep_light_200_percent.png`（色ボタン/スウォッチ）
- `loop_anim_stage_d_particles_dark.png` / `loop_anim_stage_d_particles_light_200_percent.png`（色ボタン/スウォッチ）

新規PNGは無し。pickerを開いた小画面はレイアウト検査で扱う。その他の既存PNGは更新せず、差があれば統括が判断する。

```powershell
# 今回の回帰と既存の段D（GPUテストはすべてgpu_tests配下）
cargo nextest run -p mimageviewer --lib -E 'test(stage_d)'
# Undo/入力/保存/書き出しの既存経路を含める
cargo nextest run -p mimageviewer --lib -E 'test(loop_anim) | test(anim_export) | test(depth_export) | test(ime_focus) | test(panel_slider)'
```

実装担当の検証は直接rustfmt、git diff --check、UI文言のグリフlintのみ。cargo・ビルド・テスト・製品起動・コミット・ブランチ切替・PNG生成/更新を行っていない。


## 再レビューへの対応（fix4）

fix3は91f1b5750でコミット済み。統括から関連374件成功と、MouseWheelのphase/sourceを既存の形へ統括が補った旨の報告を受領した。再レビューでは前回11件が修正されたと判定され、新たな3件を統括がコード照合して採用した。以下はその修正であり、実装担当はレビューとテストを実行していない。

| 項目 | 原因と直し方 | 新規回帰（すべて非GPU） |
| --- | --- | --- |
| 1 popupのホイール残量 | own_popup_idがraw消費を毎pass呼び、ScrollAreaが使う平滑化残量まで終えていた。共通所有でconsume_popup_wheel_inputを使い、Memory上で閉じた境界だけdiscard_pending_scrollを呼ぶ。色picker/ComboBox/効果追加/プリセットが同じ規則。wheel-smoothing-tail-plan §2.1とui_fullscreen.rsのHUD既存経路に合わせる | `stage_d_popup_line_notch_keeps_smoothing_tail_until_close`。Line1ノッチ後の1passと20idlepassのoffsetを比較。閉じる直前に新しいノッチを積み、閉じた後20passの背景向けsmooth deltaがゼロ |
| 2 状態行でpickerが移動 | 固定IDだけでは状態行の高さ分ボタンとmenu anchorが動いた。ModalLayoutに常に1行のstatus帯を確保し、editing_statusをスクロールの外へ分離。editing_controlsから未使用になった状態引数を削除して固定IDだけの責務にする | `stage_d_status_changes_do_not_move_color_picker_or_held_color`。実際の色選択面を押してRGBが変わったことを確かめた後、押下位置を動かさず状態/noticeの出入りを送り、ボタン/popup/色面の位置とRGBが同じ |
| 3 スクロール後に通知が見えない | 通知を本文先頭に置いたため、下部の操作から見えなかった。全edit.noticeは同じ固定status帯へ表示。帯は通知の有無にかかわらず1行、通知優先、長い内容はtruncateしhoverで全文。折り返しと可変高さを持たない | `stage_d_mask_notice_stays_visible_at_both_scroll_ends_and_ui_scales`。1093×614/546.5×307で先頭の無変更通知、実wheelで末尾へ移動後の取消通知が固定帯内に見え、操作末尾も到達できる |

固定帯はrow_height（interact_sizeと見出し文字高の最大）で予約する。外側8pt、header/status/body間のitem_spacing、body/footer間のitem_spacing、footerの3行と2間隔をModalLayoutの計算へ含め、Frameのpaddingは追加しない。通知がないときもbodyの開始位置は変わらない。状態と通知が同時なら通知を優先する。

変更ファイル:

- `src/ui_loop_anim.rs`: popupの残量所有、固定status帯と高さ、本文の状態引数の除去
- `src/ui_loop_anim/stage_d_fix3_tests.rs`: 上記3回帰、pickerの本番レイアウトfixture追従、既存拒否notice検査の固定帯化
- `src/ui_loop_anim/tests.rs`: 既存`loop_anim_fixed_header_footer_and_scroll_body_fit_small_screen`に固定帯/長文通知/spacing/スクロール後の帯の不動を追加
- `src/ui_loop_anim/stage_d_tests.rs`: 既存`stage_d_all_effect_panels_keep_fixed_controls_and_scroll_to_end_at_200_percent`とsnapshot fixtureへ空の固定帯を反映し、header/status/body/footerの範囲と順序を検査
- 正本§12.2/§27.2、本記録

既存pickerテストの`stage_d_color_popup_survives_derive_status_and_notice_changes`、`stage_d_color_popup_fits_small_screen_and_200_percent_and_scrolls`、`stage_d_color_popup_modified_escape_claims_both_deliveries_on_close_frame`、`stage_d_white_hue_edits_do_not_report_a_document_change`（とそのGPU履歴テスト）は、同じ固定帯付きfixtureを通る。`stage_d_rejected_preset_notice_is_visible_before_eight_layer_panel`は本文先頭ではなく固定帯内を検査する。MouseWheelを生成する箇所はunit/delta/modifiers/phase/sourceをすべて指定する。

PNGの新規追加はない。空の固定帯の予約で本文の開始位置/表示高が変わるため、統括の更新対象は段Dの既存11件:

- `loop_anim_stage_d_flicker_dark.png`
- `loop_anim_stage_d_flicker_light_200_percent.png`
- `loop_anim_stage_d_sparkle_dark.png`
- `loop_anim_stage_d_sparkle_light_200_percent.png`
- `loop_anim_stage_d_light_sweep_dark.png`
- `loop_anim_stage_d_light_sweep_light_200_percent.png`
- `loop_anim_stage_d_hue_cycle_dark.png`
- `loop_anim_stage_d_hue_cycle_light_200_percent.png`
- `loop_anim_stage_d_particles_dark.png`
- `loop_anim_stage_d_particles_light_200_percent.png`
- `loop_anim_stage_d_preset_menu_dark.png`

```powershell
# 新規3回帰、既存picker/段D、Bの固定パネルとwheelの契約
cargo nextest run -p mimageviewer --lib -E 'test(loop_anim) | test(wheel_input)'
```

実装担当の検査は直接rustfmt、git diff --check、python scripts/check_ui_glyphs.pyのみ。修正後のcargo・ビルド・テスト・製品起動・コミット・ブランチ切替・PNG生成/更新は行っていない。検証とPNGの生成/目視は統括が担当する。

### fix4の統括テスト結果と選択面の記録時点の修正

統括が関連390件を実行し389件成功、`stage_d_status_changes_do_not_move_color_picker_or_held_color`だけが選択面探索で失敗した。snapshot11件は統括が再生成し成功。実装担当はテストとPNG操作を行っていない。

原因は形の種類やlayerの不一致ではなく、探索がフレーム終了後だったこと。vendorの`color_slider_2d`→`paint_gradient`はテクスチャ付きRectShapeを同じForeground popup層へ描き、ScrollAreaはそのclipを変える。`Context::end_pass`は`graphics.drain`で全shapeをFullOutputへ移すため、Harness実行後にctx.graphicsを走査しても選択面は残っていなかった。

既存Hueバーの検査と同じく、fixtureの描画中に選択面とclipを記録する。`picker_surface`はShape::Vecを再帰走査し、テクスチャのUVが両軸とも正の長さで半texel内側にあるRectを一意に探す。UVの高さが0のHueバー、UVが0から始まる市松模様とは区別し、サイズの正方形判定には依存しない。検査時には記録済みの矩形を使い、clip内に面が収まることも検査する。実押下でRGBが変わること、状態切替後のボタン/popup/選択面/clip/RGBが同じであることは維持する。製品コードの変更は不要。

今回の変更は`src/ui_loop_anim/stage_d_fix3_tests.rs`と本記録のみ。修正後のテストは未実行。統括の再実行filterは`test(stage_d_status_changes_do_not_move_color_picker_or_held_color)`。


## 再レビュー3回目への対応（fix5）

fix4のf7b05fe65を基点とする。独立レビュー（Astra）の2件を統括がvendorと照合して採用し、実装担当は以下を修正した。実装担当によるレビューやテスト実行の結果ではない。

| 項目 | 原因 / 対応 | 回帰テスト（非GPU） |
| --- | --- | --- |
| P2 Toggle閉じ・別popupへの置換のwheel残量 | Popup::showはToggleでMemoryを更新してから、閉じていればNoneを返す。inner.is_someだけでは閉じたパスの所有を見落とした。既存PopupEscapeInputPolicyのviewport/pass付きスナップショットを`keyboard_input::popup_at_pass_start`として共用する（従来のEscape読取りも同じ関数を読む）。own_popup_idはパス開始時の所有者も含めて処理し、開始時と描画後のMemory所有者が異なる境界でconsume_popup_wheel_input+discard_pending_scrollを呼ぶ。保持中は残量を保つ。色pickerの個別was_openを削除し、ComboBox・効果追加・プリセットも同じhelperを通す | `stage_d_popup_toggle_close_ends_tail_before_body_scroll`、`stage_d_popup_replacement_ends_previous_tail_before_new_owner_scrolls` |
| P3 通知tooltipの二重表示 | Labelはshow_tooltip_when_elidedが既定trueで、省略時に自分でon_hover_textを呼ぶ。editing_statusの明示on_hover_textを削除し標準に統一 | `stage_d_status_has_one_elided_tooltip_and_none_for_short_notice`。描画中にTooltip層の全文TextShapeを数え、長文は1、短文は0 |

新しい保持bool、popup registry、入力hookは足さない。既存のviewport別・pass別の記録を使うため、異なる窓や古いpassの状態を混ぜない。Escapeの先取り/claim規則は維持する。既存のEsc閉じの回帰`stage_d_popup_line_notch_keeps_smoothing_tail_until_close`と`stage_d_color_popup_modified_escape_claims_both_deliveries_on_close_frame`は変更せず残す。

変更ファイル:

- `src/keyboard_input.rs`: 既存のパス開始スナップショットの読取りを共用APIとして公開。記録方法とEscapeの意味論は不変
- `src/ui_loop_anim.rs`: 共通popup所有の境界判定、通知tooltipの重複除去、テストmodule登録
- `src/ui_loop_anim/stage_d.rs`: 色picker独自の開始時フラグを削除し共通helperへ統合
- `src/ui_loop_anim/stage_d_fix5_tests.rs`（新規）: 上記3回帰
- 正本§27.3、本記録

```powershell
# 新規回帰
cargo nextest run -p mimageviewer --lib -E 'test(stage_d_fix5_tests)'
# 既存のEsc・色picker・popup・wheel/共有snapshotの回帰
cargo nextest run -p mimageviewer --lib -E 'test(loop_anim) | test(wheel_input) | test(keyboard_input)'
```

スナップショットのPNGの追加/更新対象はない見込み。通知帯の文字/寸法とpopup描画は同じで、変わるのはtooltipの所有と入力の境界のみ。実装担当はPNGを操作していない。

実装担当は直接rustfmt、差分検査、UIグリフの静的lintのみ行う。cargo・ビルド・テスト・製品起動・コミット・ブランチ切替は行っていない。修正後の実行検証は統括へ引き継ぐ。


## 再レビュー4回目への対応（fix6）

11a3e2f42（fix5）を基点とする。独立レビュー（Astra）の3指摘を統括がコードで照合し、部品ごとの判定を増やさずパネル先頭へ所有の確定を集約する方針に従った。実装担当はテスト/レビューを実行していない。

### 原因と採用した所有の境界

- fix5のwheelテスト2件は既定step_dt=.25秒で、press/releaseの前に残量が尽きていた。fixtureを1/60秒へ変更し、clickを明示的なpress/releaseの2passにする。同じ時間でpopupを保持した対照ではoffsetがさらに進み、panel処理前のincoming_smooth.yが−0.1未満であることも検査する。単なるScrollArea内のoffsetアニメーションではなく、平滑化残量が実際に境界時刻まで残る対照とする。
- 部品ごとのown_popup_idは、層切替等で元の部品が描かれないと到達しない。またフッターのComboBoxでは本文のScrollAreaの後に到達する。描画後のMemoryを読む方式は、Memory::end_passが未描画popupを消す前に本文がdeltaを読めるため、閉じる境界の確定として不十分だった。
- 新しいpanel_wheel_inputをdraw_session_with_inputの先頭で1回呼ぶ。開始時にpopupがあるパスでは非popupのScrollAreaにmouse_wheel=falseを渡す。本文/フッターの順序に依存せず、bodyやExportDoneのScrollAreaへ同じ決定を渡す。popup内のScrollAreaは変更しない。
- Context dataのviewport別PanelWheelPassが前パスの開始IDとpass番号を1件持つ。隣接パスでSomeから別値になった境界だけ、本文を描く前にconsume_popup_wheel_inputとdiscard_pending_scrollで当該passへ出たdeltaと未処理残量を終える。panelの再開時など古いpassの値は使わない。新しいpopup registry、部品ごとのwheel状態は持たない。
- own_popup_idからwheelの処理をすべて削除し、Escのclaimとsublayerだけにする。finish_panel_wheel_inputは先頭の不変な決定に従い、popupがそのpassを所有する場合に描画後の生イベント/現在deltaを消費するだけ。canvasの筆サイズ/zoomが生wheelを読むために必要で、所有の再判定やpending残量の破棄は行わない。

### vendorとの照合

keyboard_inputの既存入力policyはinput_hookで開始前のviewportを明示してMemory popupを捕捉し、popup_at_pass_startは同じviewport/passの値だけを返す。ScrollAreaはscroll_source.mouse_wheelがfalseならwheel deltaを受け取るブロックへ入らず、trueでもホバー/drag中の領域だけが平滑化deltaを受け取る。Memory::end_passはkeepされなかったpopupを消す。これらは提案の前提と一致しており、別方式へ変える必要はなかった。

### テストと変更ファイル

変更ファイルは`src/ui_loop_anim.rs`、`src/ui_loop_anim/stage_d_fix5_tests.rs`、`src/ui_loop_anim/stage_d_fix3_tests.rs`、正本§27.3/§27.4、本記録。

| テスト | 変更/検査内容 |
| --- | --- |
| `stage_d_popup_toggle_close_ends_tail_before_body_scroll` | 既存を置換。1/60秒の同時間対照で残量の生存を検査し、再クリックで閉じた後の本文offsetは不動 |
| `stage_d_popup_replacement_ends_previous_tail_before_new_owner_scrolls` | 既存を置換。両描画順、同時間対照、Memoryの置換後に新popupと本文へ残量が渡らない |
| `stage_d_removed_popup_widget_cannot_scroll_body_on_its_last_pass` | 新規・非GPU。層切替と同じ条件描画の消失を再現し、own_popup自体が呼ばれないパスと次のパスでも本文は不動 |
| `stage_d_footer_popup_owns_wheel_before_the_earlier_body_scrollarea` | 新規・非GPU。実choiceを本文後に描き、開いた状態で本文上に送ったLine wheelが本文を動かさない |
| `stage_d_body_without_popup_keeps_normal_smooth_wheel_scrolling` | 新規・非GPU。popupなしの本文はLine wheel後の無入力passでも移動量が増える対照 |

fix3のpicker fixtureもパネル先頭/終了の共通経路へ追従し、1/60秒に変更する。既存Esc・色選択面・tooltipの検査は残す。すべてのMouseWheelはphase/sourceを含め全欄を指定している。

```powershell
# 新規/置換した所有テストと既存picker
cargo nextest run -p mimageviewer --lib -E 'test(stage_d_fix5_tests) | test(stage_d_fix3_tests)'
# 本番canvas/パネル/既存入力の関連範囲
cargo nextest run -p mimageviewer --lib -E 'test(loop_anim) | test(wheel_input) | test(keyboard_input)'
```

レイアウト/文字/配色/描画順は変更していないためPNGの追加/更新は不要の見込み。実装担当は直接rustfmt、差分検査、グリフlintのみで、cargo・ビルド・テスト・製品起動・コミット・ブランチ切替・PNG操作は行っていない。旧実装への実際の差し戻し実行も行っておらず、対照の成立と旧方式での不変条件の破れは追加テストとソース照合として引き継ぐ。


### fix6b: 本文のwheel対照fixtureの幅を修正

統括がfix6の関連426件を実行し424件成功。`stage_d_body_without_popup_keeps_normal_smooth_wheel_scrolling`と`stage_d_footer_popup_owns_wheel_before_the_earlier_body_scrollarea`は、共通対照helperの最初のoffset増加で失敗した。実装担当は実行していない。

原因はfixtureの本文ScrollAreaがauto_shrink既定[true,true]だったこと。vendorのshow_viewport_dynはbegin時のinner_rectをScrollAreaOutputへ返すが、Prepared::endは非スクロール軸のauto_shrink=trueで実際のinner幅をcontent_size.x（短いラベル幅）へ縮め、その後のouter_rectでwheelのhover判定をする。返された広いinner_rectの中心/右端へ送ったポインタは、実際のwheel受付範囲外だった。本文には100行のoverflowがあり、step_dtも1/60秒。新しいContextにpopupはなく、panel_wheel_inputはmouse_wheel=trueを返し、境界の破棄/finishの消費も走らないため、製品側の所有判定が原因ではない。

fixtureを製品本文と同じauto_shrink([false,false])へ変更し、記録されるviewportとwheel受付幅を一致させた。対照にはoverflowとpopup不在のassertを追加し、footer/idle-body検査と同じ右側の空白領域へポインタを送る。最初のpassでoffset>0、後続3passでさらに増加、incoming_smooth.y<−0.1の期待は維持する。凍結側も有効なwheel受付領域を使うので、単にhover外だったために不動という偽陽性を防ぐ。

今回の変更は`src/ui_loop_anim/stage_d_fix5_tests.rs`と本記録のみ。製品コード/PNGは変更しない。直接rustfmt・差分検査のみ実施し、cargo・テスト・ビルド・起動・コミット・ブランチ切替は行っていない。統括の再実行filterは`test(stage_d_fix5_tests)`（共通fixtureを使うwheel回帰全体）。


## 再レビュー5回目への対応（fix7）

f71246a47（fix6）を基点とし、統括がvendor照合で採用した3指摘へ対応する。実装担当は実行検証/独立レビューを行っていない。

### 原因と修正

1. panel_wheel_inputの実行時点では、新RawInputはInputState::begin_passで既に前の残量へ合成済みだった。その場所でconsume/discardすると次の新しいノッチも消えた。所有判定は同じ先頭のまま、破棄はloop専用LoopAnimPopupWheelPolicy::input_hookへ移す。viewport別PanelWheelOwnerのpopupと、前パス終了後のMemoryを比較し、所有が終わった場合に前のInputStateのpendingだけを終了する。RawInputのイベントは削除しない。パス先頭のconsume/discardと旧pass番号の比較は削除した。
2. fixtureのpopupもauto_shrink既定のままだった。固定寸法の親UIをallocate_ui_with_layoutで確保しauto_shrink([false,false])へそろえ、sizing後の実viewportを取得する。置換先のその位置に新しいLineを送れば移動する対照も同じ検査内に置く。
3. ×でモーダルが閉じると次パスはパネル関数に到達しない。終了判定を描画関数への再到達に依存させず、input_hookが常に境界を扱う形へ移した。UIの×/Esc・読み込み失敗、root終了の入口では、閉じるパス内のend_panel_wheel_ownerも当該popupとpendingを閉じる。次パスにパネルがなく別のScrollAreaだけあっても旧残量を持ち込まない。

### vendorの前提

- Context::begin_passはplugins.on_inputを呼んでから内部begin_pass(new_input)を呼ぶ。input_hookでは新RawInputが未処理であり、input_mut_for(incoming viewport)で前のInputStateを変更できる。
- 前のContext::end_passではMemory::end_passにより未描画popupが既に削除されている。input_hookのMemory比較はその終了後の状態を読む。
- discard_pending_scrollはunprocessed_wheel_deltaだけを消し、eventsや現在のdeltaは変えない。今回の実装は新RawInputを一切変更せず、その後のbegin_passで新ノッチは通常処理される。
- on_end_passはMemory::end_passより前のため、未描画部品を検出する場所として使わない。output_hookでは既にviewport_stackがpopされ、即時子viewportの場合ctx.viewport_idが親へ戻り得る。incoming viewportが明確なinput_hookを採用した。
- Plugin登録は型単位で重複を抑止される。loop専用の記録がない場合hookは何もせず、他機能のpopupのwheelへ影響させない。keyboard_input.rsや既存共有keyboard policyの実装変更はない。

### 回帰と変更ファイル

新規（非GPU）:

- `stage_d_escape_close_preserves_next_pass_new_body_notch`: 旧tailの有無の両方で、Escで閉じた直後の新しいLineが本文へ届く。
- `stage_d_replacement_preserves_next_pass_new_popup_notch`: 両描画順で、置換直後の新Lineが置換先へ届く。
- `stage_d_modal_close_ends_popup_tail_without_another_panel_pass`: wheel直後にモーダルを閉じ、次からpanel関数を呼ばない別ScrollAreaへ旧残量が漏れず、新Lineは届く。
- `stage_d_wheel_policy_leaves_unrecorded_application_popup_tail_untouched`: loop専用Pluginだけを登録し、loop panelの所有記録がない他画面のpopupは残量と平滑スクロールを維持する。

既存`stage_d_popup_replacement_ends_previous_tail_before_new_owner_scrolls`にもsizing後の実矩形を使う検査と、同じ位置の新Lineでoffsetが増える対照を追加。fix6の所有継続対照・1/60秒・本文通常スクロール・部品消失・footerの検査は維持する。

変更ファイルは`src/ui_loop_anim.rs`（loop専用Pluginと終了境界）、`src/ui_loop_anim/stage_d_fix5_tests.rs`（fixture/回帰）、正本§27.4/§27.5、本記録。共有Contextへloop専用Pluginを登録するが、共有keyboard_inputのpolicy/記録方法は変更しない。通常の画面構成を変えないのでPNGの追加/更新は不要の見込み。

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(stage_d_fix5_tests) | test(stage_d_fix3_tests)'
cargo nextest run -p mimageviewer --lib -E 'test(loop_anim) | test(wheel_input) | test(keyboard_input)'
```

実装担当は直接rustfmt・git diff --check・グリフlintのみ実施。cargo・ビルド・テスト・製品起動・コミット・ブランチ切替・PNG操作は行っていない。型検査・テスト実行・旧実装との実行比較は統括へ引き継ぐ。


## 再レビュー6回目への対応（fix8、テストのみ）

bd37a198e（fix7）を基点とする。独立レビュー（Astra）は製品コードの新しい不具合はなく前回3件は修正済みと判定し、統括がkittestのイベント配送の指摘を照合して採用した。製品コードと正本の設計は変更しない。

### 原因と入力のパス順

使用中のegui_kittest 0.37.0のHarness::stepはqueued_eventsを取り出し、各イベントをinput.eventsへ1件足すたびstep_implする。key_pressもdown/upをキューへ2件入れるので、run_steps(1)で両方のフレームが先に済んでいた。PointerMovedとMouseWheelをh.eventで続けても別フレームになり、旧方式の破棄が先の移動パスで済んでから新ノッチが届く偽陽性だった。

step_eventsでh.input_mut().eventsへ同じRawInputのイベント列を直接入れ、h.stepを1回だけ呼ぶ。クリックhelperも移動+押下のRawInput、移動+解放のRawInputの計2stepにする。Escはkey_downだけで閉じ、解放は新ノッチの検査後へ遅らせる。所有変更後にアイドルや単独PointerMovedのパスを挟まない。

fixtureは入力pass番号とpanel_wheel_inputの直後のMouseWheelイベント残存を、incoming wheelのあるパスだけ記録する。これでsizing/repaintによる後続パスと最初の入力受理を区別し、記録のpass番号が新入力前のcumulative_pass_nrと一致することを検査する。置換テストは最初のパスでイベントが消えないこと、実viewport内への入力であること、その後3passでoffsetが増えることを分けて検査する。

旧f71246a47では、この最初のパスに新ノッチを含むRawInputが既に取り込まれている状態でpanel_wheel_inputがconsume_popup_wheel_inputを呼ぶため、直後のイベント残存がfalseとなる。今回は前に単独移動/keyupのパスを挟まないので、新入力が消えてpass番号付きの受理assertで失敗する（旧実装へ戻した実行検証は行っていない）。

### 変更したテスト

- `stage_d_escape_close_preserves_next_pass_new_body_notch`: key_downの閉じるパスの直後に、移動とwheelを同じRawInputで投入。旧tail有無両方のケース、最初のoffset増加を維持。
- `stage_d_replacement_preserves_next_pass_new_popup_notch`: クリック解放の次のRawInputで新入力を投入。最初のパスのイベント受理とsizing後のoffset増加を別々に検査。両描画順と実矩形の検査を維持。
- `stage_d_footer_popup_owns_wheel_before_the_earlier_body_scrollarea`: 同じパスのつもりで並べていた移動+wheelを直接RawInputへ変更し、そのパスの入力受理後も本文が動かないことを維持。
- `stage_d_modal_close_ends_popup_tail_without_another_panel_pass`: モーダル閉鎖後の新しい移動+wheelも同じRawInputへ統一。古い残量が別画面へ漏れない期待は維持。

共有click helperを通る既存の再クリック閉鎖、置換後の不動、部品消失、所有継続の対照も、正しい2パスのクリックへ追従する。line_notchとpopupなし本文対照の移動→明示1step→wheelは意図的な別パスなので変更しない。入力キューを使う他画面popup/tooltipの検査は所有境界直後の入力を検査しておらず変更不要。1/60秒、同時間の所有継続対照、旧tailの非流入検査は残す。

変更ファイルは`src/ui_loop_anim/stage_d_fix5_tests.rs`と本記録のみ。製品コード、PNG、正本の設計は変更しない。新しいテスト名やテストの削除はなく、既存回帰の入力列と観測を修正した。

```powershell
cargo nextest run -p mimageviewer --lib -E 'test(stage_d_fix5_tests)'
```

直接rustfmtとgit diff --checkのみ実施。cargo・ビルド・テスト・旧実装での実行比較・製品起動・コミット・ブランチ切替・PNG操作は行っていない。実行検証は統括へ引き継ぐ。
