//! 隠蔽加工 (Conceal) モード: フルスクリーン画像の任意領域に
//! モザイク / 白塗り / 黒塗り / ぼかし を適用する。
//!
//! 詳細仕様: [docs/conceal-feature-plan.md](../../docs/conceal-feature-plan.md)
//!
//! # Phase 進捗 (Phase 2 時点)
//!
//! - 8 ツールパレット (Select / Brush / Lasso / Line / VertLine / HorizLine /
//!   Rect / Ellipse) と `D` / `F` (描画 / 消去) 切替を実装
//! - マスクオーバーレイ (紫半透明、消しゴムの赤系と区別)
//! - Select ツールは [`crate::vector_edit`] 経由で handle 編集 (角・辺中点・
//!   回転ハンドル + 端点)。Shift で軸拘束 / 等比 / 角度スナップ、Alt で中心固定
//! - Brush / Lasso はビットマップ塗り (消しゴムと同じ scanline ロジック)
//! - Line / VertLine / HorizLine / Rect / Ellipse はベクタ Shape を新規作成
//! - Undo / Redo: `ConcealSnapshot` で mask + shapes をまとめて記録
//!
//! Phase 3 以降で合成 (Mosaic / Fill / Blur) と DB 永続化を追加する。

use crate::ui_erase::EditActionBodyOutcome;
use eframe::egui;
use std::sync::Arc;

use crate::app::{App, ConcealSnapshot, MaskDirtyRect, PageEditTool};
use crate::conceal::ConcealTool;
use crate::displayed_image_transform::DisplayedImageTransform;
use crate::keymap::KeyAction;
use crate::mask_db::{LineKind, Shape, ShapeOp};
use crate::ui_fullscreen::FsKeyAction;
use crate::ui_fullscreen::draw_icons::{PanelToggleColors, panel_toggle_button};
use crate::vector_edit;

// ── 定数 ────────────────────────────────────────────────────────────────

/// ツールパネルの幅。消しゴムパネル ([`crate::ui_erase::PANEL_W`]) と統一して
/// 200px。実機 FB R4 で「マスク全削除ボタンの幅を揃えたい」要望に対応。
const PANEL_W: f32 = 200.0;
/// ツールパネルの左上マージン。
const PANEL_MARGIN_X: f32 = 16.0;
const PANEL_MARGIN_Y: f32 = 60.0;
/// パネル下端をウィンドウ下端から少し浮かせる余白。
const PANEL_BOTTOM_MARGIN: f32 = 20.0;
/// ScrollArea の最低高さ。極端に低いウィンドウでも操作領域を潰しすぎない。
const PANEL_MIN_BODY_H: f32 = 120.0;

/// Undo スタックの最大エントリ数。
const UNDO_MAX: usize = 20;

/// Undo throttle (キーリピート連打中のスナップショット間引き)。
const UNDO_COALESCE_MS: u128 = 500;

/// マスクオーバーレイの色 (紫半透明、消しゴムの赤系 [255, 60, 60, 140] と区別)。
const MASK_OVERLAY_R: u8 = 180;
const MASK_OVERLAY_G: u8 = 80;
const MASK_OVERLAY_B: u8 = 220;
const MASK_OVERLAY_A: u8 = 140;

/// 矢印キー 1 回あたりの平行移動量 (画像 px)。
const NUDGE_PIXELS: f32 = 1.0;
const NUDGE_PIXELS_FAST: f32 = 10.0;

fn conceal_panel_outer_height(full_rect: egui::Rect, panel_pos: egui::Pos2) -> f32 {
    (full_rect.max.y - panel_pos.y - PANEL_BOTTOM_MARGIN).max(PANEL_MIN_BODY_H + 40.0)
}

impl App {
    /// Read the existing mode fields at the point of admission, not once per pass.
    pub(crate) fn active_page_edit_tool(&self) -> Option<PageEditTool> {
        if self.erase_mode {
            Some(PageEditTool::Erase)
        } else if self.local_adjust_mode {
            Some(PageEditTool::LocalAdjustment)
        } else if self.conceal_mode {
            Some(PageEditTool::Conceal)
        } else if self.export_crop_mode {
            Some(PageEditTool::Crop)
        } else if self.text_mode {
            Some(PageEditTool::Text)
        } else if self.sns_split.is_some() {
            Some(PageEditTool::SnsSplit)
        } else {
            None
        }
    }

    /// Re-entering the same tool is necessary when changing the target page in a spread.
    /// A pending material worker does not reserve a mode; completion must recheck admission.
    pub(crate) fn page_edit_tool_entry_allowed(&self, tool: PageEditTool) -> bool {
        self.active_page_edit_tool()
            .is_none_or(|active| active == tool)
    }

    pub(crate) fn apply_mask_detect_to_conceal(
        &mut self,
        mut shapes: Vec<Shape>,
        patches: &[crate::ai::detect::MaskPatch],
        image_size: [usize; 2],
    ) {
        self.push_conceal_undo();
        let size = self.conceal_mask_size;
        if !patches.is_empty()
            && let Some(mask) = self.conceal_mask.as_mut()
        {
            if size == image_size {
                Self::apply_detect_mask_patches(patches, image_size, |index| mask[index] = true);
            } else {
                Self::apply_detect_mask_patches(patches, image_size, |index| {
                    let x = index % image_size[0];
                    let y = index / image_size[0];
                    let xs = crate::conceal_db::overlap_range(x, x + 1, size[0], image_size[0]);
                    let ys = crate::conceal_db::overlap_range(y, y + 1, size[1], image_size[1]);
                    for my in ys {
                        mask[my * size[0] + xs.start..my * size[0] + xs.end].fill(true);
                    }
                });
            }
        }
        for shape in &mut shapes {
            shape.scale_xy(
                size[0] as f32 / image_size[0] as f32,
                size[1] as f32 / image_size[1] as f32,
            );
        }
        self.conceal_shapes.extend(shapes);
        self.conceal_selected_shape = None;
        self.mark_conceal_mask_texture_dirty(None);
        if let Some(idx) = self.fullscreen_idx {
            self.clear_conceal_caches(idx);
        }
    }

    /// 「フルスクリーン上の主要 UI (メタデータパネル / 上部ホバーバー / カーソル自動隠し /
    /// マウスホイールでのページ送り 等) を抑制すべき編集モード」が現在 active か判定する
    /// (= 消しゴム / 補正レイヤー / 隠蔽加工 / 最後段 crop / SNS 分割)。Phase 4 で追加。
    ///
    /// 既存コード (ui_fullscreen.rs) に散らばっている `!self.erase_mode` 判定の多くは
    /// 「左側の編集パネル中の UI を邪魔するな」という同じ意図なので、本ヘルパーで統一する。
    /// 将来別の overlay edit mode (例: 切り抜き / ワイヤフレーム) を追加するときも
    /// この 1 箇所を拡張するだけで済む。
    pub(crate) fn is_overlay_edit_mode_active(&self) -> bool {
        self.active_page_edit_tool().is_some()
    }

    // ── モード入退場 ────────────────────────────────────────────────

    /// 隠蔽加工モードに入る。
    ///
    /// 動作は [`App::enter_erase_mode`] をベースに、Conceal 専用フィールド
    /// (`conceal_*`) を初期化する。`conceal_db` から該当ページのマスクを
    /// hydrate し、ベクタ群 (`conceal_shapes`) も復元する。
    ///
    /// 見開き表示中に呼ばれた場合は spread_mode を一時的に Single へ落とし
    /// (消しゴムと同じ振る舞い、`conceal_spread_ctx` に元状態を保存)、
    /// `reset_conceal_mode` で復元する。
    pub(crate) fn enter_conceal_mode(&mut self, ctx: &egui::Context, fs_idx: usize) {
        // Both LocalReady and LocalInactive EnterConceal continuations re-enter here.
        if !self.page_edit_tool_entry_allowed(PageEditTool::Conceal)
            || !self.fullscreen_edit_mode_entry_allowed(fs_idx)
        {
            return;
        }
        let (target_idx, _) = self.plan_page_edit_pivot(fs_idx);
        if !self.raw_edit_target_entry_allowed(target_idx) {
            return;
        }
        self.cancel_prepared_edit_for_entry(target_idx);
        self.cancel_original_material_entry_intents(None);
        // A current edit-chain result is already the correct conceal input.
        // Only hydrate the original when neither that result nor the input for
        // the preceding local-adjustment stage is available.
        if self.current_conceal_source_pixels(target_idx).is_none()
            && self
                .current_local_adjust_source_pixels(target_idx)
                .is_none()
            && !self.ensure_erase_stage_for_entry(
                ctx,
                target_idx,
                crate::app::OriginalMaterialEntry::Conceal {
                    requested_fs_idx: fs_idx,
                },
            )
        {
            return;
        }
        if self.local_adjust_pages.contains(&target_idx)
            && !self.local_adjust_page_layers.contains_key(&target_idx)
            || self.has_active_local_adjust_layers(target_idx)
                && self.current_local_adjust_pixels(target_idx).is_none()
        {
            self.maybe_start_local_adjust_render_with_continuation(
                target_idx,
                crate::app::LocalMaterializeContinuation::EnterConceal {
                    requested_fs_idx: fs_idx,
                },
            );
            return;
        }
        if self.current_conceal_source_pixels(target_idx).is_none() {
            crate::log!("conceal: enter deferred (no base pixels)");
            return;
        }
        self.maybe_start_conceal_materialize(
            target_idx,
            crate::app::ConcealMaterializePurpose::EnterMode {
                requested_fs_idx: fs_idx,
            },
        );
    }

    #[cfg(test)]
    pub(crate) fn complete_conceal_mode_entry(
        &mut self,
        requested_fs_idx: usize,
        pixels: Arc<egui::ColorImage>,
        source_kind: &'static str,
        loaded_mask: Vec<bool>,
        loaded_shapes: Vec<Shape>,
    ) -> bool {
        let size = pixels.resolution();
        self.complete_conceal_mode_entry_sized(
            requested_fs_idx,
            pixels,
            source_kind,
            loaded_mask,
            loaded_shapes,
            size,
        )
    }

    pub(crate) fn complete_conceal_mode_entry_sized(
        &mut self,
        requested_fs_idx: usize,
        pixels: Arc<egui::ColorImage>,
        source_kind: &'static str,
        loaded_mask: Vec<bool>,
        loaded_shapes: Vec<crate::mask_db::Shape>,
        size: [usize; 2],
    ) -> bool {
        if !self.page_edit_tool_entry_allowed(PageEditTool::Conceal)
            || !self.fullscreen_edit_mode_entry_allowed(requested_fs_idx)
        {
            return false;
        }
        let (target_idx, pivot) = self.plan_page_edit_pivot(requested_fs_idx);
        if !self.raw_edit_target_entry_allowed(target_idx) {
            return false;
        }
        let current_target = self
            .fullscreen_idx
            .map(|idx| self.plan_page_edit_pivot(idx).0);
        if current_target != Some(target_idx) {
            return false;
        }
        self.conceal_base_cache
            .insert(target_idx, Arc::clone(&pixels));

        if let Some(pivot) = pivot {
            self.conceal_spread_ctx = Some(pivot);
            self.enter_page_edit_single_view(target_idx);
        }
        let fs_idx = target_idx;
        let [w, h] = pixels.resolution();

        // Entry/navigation checks and material acceptance above must succeed before
        // stopping playback or replacing this tool's detection/edit session.
        self.stop_projected_slideshow_playback();
        self.cancel_mask_detect_for_tool(crate::app::MaskDetectTool::Conceal);
        self.mask_detect.context.conceal_session =
            self.mask_detect.context.conceal_session.wrapping_add(1);
        self.conceal_mode = true;
        self.conceal_preview_active = false;
        self.conceal_preview_hold = Default::default();
        self.conceal_preview_button_rect = None;
        self.clear_meta_undo();
        if !self.post_filter_bypassed {
            self.post_filter_bypassed = true;
            if self.effective_params(fs_idx).post_filter != crate::adjustment::PostFilter::None {
                self.clear_adjustment_render_caches_for_bypass(fs_idx);
            }
        }

        self.conceal_mask_size = size;
        self.conceal_entry_image_size = [w, h];
        self.conceal_overlay_image_size = [0, 0];
        self.conceal_mask_texture = None;
        self.conceal_mask_texture_dirty_rect = None;
        self.conceal_paint_mode = true;
        self.conceal_undo_stack.clear();
        self.conceal_redo_stack.clear();
        self.conceal_last_undo_at = None;
        self.conceal_shapes.clear();
        self.conceal_selected_shape = None;
        self.conceal_drag = None;
        self.conceal_last_paint_pos = None;
        self.conceal_lasso_points.clear();
        self.conceal_line_start = None;
        self.conceal_line_end = None;
        self.conceal_shape_drag_start = None;
        self.conceal_shape_drag_end = None;

        if self.settings.conceal_brush_radius <= 0.0 {
            self.settings.conceal_brush_radius = (w.max(h) as f32 / 100.0).max(2.0);
        }
        if self.settings.conceal_line_width <= 0.0 {
            self.settings.conceal_line_width = (w.max(h) as f32 / 500.0).max(2.0);
        }

        self.conceal_mask = Some(loaded_mask);
        self.conceal_shapes = loaded_shapes;
        crate::log!(
            "conceal: enter mode, source={source_kind}, image={w}x{h}, shapes={}, type={:?}, tool={:?}",
            self.conceal_shapes.len(),
            self.settings.conceal_type,
            self.conceal_tool,
        );
        true
    }

    /// The working mask may be a resized view of the saved one, so compare at the
    /// working resolution. A missing row matches an empty draft; unreadable rows differ.
    pub(crate) fn conceal_draft_matches_saved(&self, idx: usize) -> bool {
        let Some(mask) = self.conceal_mask.as_ref() else {
            return true;
        };
        let [w, h] = self.conceal_mask_size;
        let start = std::time::Instant::now();
        let saved = self
            .page_path_key(idx)
            .and_then(|key| self.conceal_db.as_ref().map(|db| db.get_raw_checked(&key)));
        let matches = match saved {
            Some(Ok(Some(raw))) => {
                let decode_start = std::time::Instant::now();
                let decoded = crate::conceal_db::ConcealDb::decode_raw(raw, None);
                crate::conceal_db::perf_mask("conceal_compare_decode", [w, h], decode_start);
                match decoded {
                    Ok((saved, None)) => crate::conceal_db::ConcealDb::saved_matches_working(
                        saved,
                        mask,
                        &self.conceal_shapes,
                        [w, h],
                    ),
                    _ => false,
                }
            }
            Some(Ok(None)) => !mask.iter().any(|&bit| bit) && self.conceal_shapes.is_empty(),
            _ => false,
        };
        crate::conceal_db::perf_mask("conceal_compare", [w, h], start);
        matches
    }

    pub(crate) fn commit_conceal_page_for_exit(&mut self) -> bool {
        self.finish_conceal_edit_for_current()
    }

    pub(crate) fn finish_conceal_edit_for_current(&mut self) -> bool {
        let Some(idx) = self.fullscreen_idx else {
            return false;
        };
        self.cancel_conceal_tool_operation();
        if self.conceal_draft_matches_saved(idx) {
            self.clear_conceal_caches(idx);
            return false;
        }
        let [w, h] = self.conceal_mask_size;
        let start = std::time::Instant::now();
        if let Some(mask) = self.conceal_mask.clone() {
            let shapes = self.conceal_shapes.clone();
            self.save_conceal_with_sidecar(idx, &mask, &shapes, w, h);
        }
        crate::conceal_db::perf_mask("conceal_save", [w, h], start);
        self.clear_conceal_caches(idx);
        true
    }

    /// 隠蔽加工モードを終了する (Esc / Ctrl+M 再押下)。
    ///
    /// 変更があれば作業用寸法のまま DB・サイドカーへ保存する。
    /// 合成して空で足す図形の無いマスクは記録と印を削除する。未変更なら保存を省く。
    /// 編集用の状態と合成キャッシュを片付け、見開きから入った場合は元の表示に戻す。
    pub(crate) fn reset_conceal_mode(&mut self) {
        self.cancel_mask_detect_for_tool(crate::app::MaskDetectTool::Conceal);
        self.cancel_original_material_entry_intents(None);
        let restore_idx = self.fullscreen_idx;
        let was_conceal_mode = self.conceal_mode;

        // DB / サイドカー書き込みは state mutation の前に行う (page_path_key は
        // fullscreen_idx を必要とするため、`conceal_mode = false` 後でも値は残るが
        // 順序保証のためここで実施する)。
        if was_conceal_mode {
            self.finish_conceal_edit_for_current();
        }

        self.conceal_mode = false;
        self.conceal_preview_active = false;
        self.conceal_preview_hold = Default::default();
        self.conceal_preview_button_rect = None;

        if was_conceal_mode {
            self.clear_meta_undo();
        }

        // post-filter バイパス解除 (analysis_mode が同時にアクティブでない場合)
        if self.post_filter_bypassed && !self.analysis_mode {
            let needs_post_filter_restore = restore_idx
                .map(|idx| {
                    self.effective_params(idx).post_filter != crate::adjustment::PostFilter::None
                })
                .unwrap_or(false);
            self.post_filter_bypassed = false;
            if needs_post_filter_restore {
                if let Some(idx) = restore_idx {
                    self.clear_adjustment_render_caches_for_bypass(idx);
                }
            }
        }

        self.conceal_mask = None;
        self.conceal_mask_size = [0, 0];
        self.conceal_entry_image_size = [0, 0];
        self.conceal_overlay_image_size = [0, 0];
        self.conceal_mask_texture = None;
        self.conceal_mask_texture_dirty_rect = None;
        self.conceal_shapes.clear();
        self.conceal_selected_shape = None;
        self.conceal_undo_stack.clear();
        self.conceal_redo_stack.clear();
        self.conceal_last_undo_at = None;
        self.conceal_drag = None;
        self.conceal_last_paint_pos = None;
        self.conceal_lasso_points.clear();
        self.conceal_line_start = None;
        self.conceal_line_end = None;
        self.conceal_shape_drag_start = None;
        self.conceal_shape_drag_end = None;
        self.fs_canvas_drag.set_pan_start(None);

        // 見開きから入っていた場合は spread_mode と表示ページを復元
        let pivot = self.conceal_spread_ctx.take();
        self.leave_page_edit_single_view(pivot);
        crate::log!("conceal: reset mode");
    }

    /// 見開き隠蔽加工中に「左ページ」「右ページ」ボタンで編集対象を切り替える。
    /// 現ページのマスクを保存してから単ページ状態のままもう一方へ入り直す。
    pub(crate) fn switch_conceal_target_in_spread(&mut self, ctx: &egui::Context, new_idx: usize) {
        if !self.raw_edit_target_entry_allowed(new_idx) {
            return;
        }
        self.cancel_prepared_edit_for_entry(new_idx);
        if self.fullscreen_idx == Some(new_idx) {
            return;
        }
        let Some(request) = self.page_edit_target_switch_request(
            crate::app::PageEditTargetSwitchTool::Conceal,
            new_idx,
        ) else {
            return;
        };
        self.cancel_original_material_entry_intents(None);
        if self.current_conceal_source_pixels(new_idx).is_none()
            && !self.ensure_erase_stage_for_entry(
                ctx,
                new_idx,
                crate::app::OriginalMaterialEntry::Switch { request },
            )
        {
            return;
        }
        self.maybe_start_conceal_materialize(
            new_idx,
            crate::app::ConcealMaterializePurpose::Switch { request },
        );
    }

    pub(crate) fn complete_conceal_target_switch(
        &mut self,
        request: crate::app::PageEditTargetSwitchRequest,
        pixels: Arc<egui::ColorImage>,
        source_kind: &'static str,
        mask: Vec<bool>,
        shapes: Vec<crate::mask_db::Shape>,
        size: [usize; 2],
    ) -> bool {
        if !self.page_edit_target_switch_is_current(request)
            || !self.raw_edit_target_entry_allowed(request.target_idx)
        {
            return false;
        }
        let same_page_key = self
            .page_path_key(request.from_idx)
            .is_some_and(|key| self.page_path_key(request.target_idx).as_ref() == Some(&key));
        self.finish_conceal_edit_for_current();
        let (mask, shapes, size) = if same_page_key {
            let Some(mask) = self.conceal_mask.take() else {
                return false;
            };
            (
                mask,
                std::mem::take(&mut self.conceal_shapes),
                self.conceal_mask_size,
            )
        } else {
            (mask, shapes, size)
        };
        // Both source and saved target mask are ready: commit the old editor and
        // install the new editor in the same pass.
        self.cancel_mask_detect_for_tool(crate::app::MaskDetectTool::Conceal);
        self.conceal_mode = false;
        self.conceal_preview_active = false;
        self.conceal_preview_hold = Default::default();
        self.conceal_mask = None;
        self.conceal_mask_size = [0, 0];
        self.conceal_entry_image_size = [0, 0];
        self.conceal_overlay_image_size = [0, 0];
        self.conceal_mask_texture = None;
        self.conceal_shapes.clear();
        self.enter_page_edit_single_view(request.target_idx);
        self.complete_conceal_mode_entry_sized(
            request.target_idx,
            pixels,
            source_kind,
            mask,
            shapes,
            size,
        )
    }

    // ── Undo ────────────────────────────────────────────────────────

    fn current_conceal_snapshot(&self) -> Option<ConcealSnapshot> {
        Some(ConcealSnapshot {
            size: self.conceal_mask_size,
            mask: self.conceal_mask.as_ref()?.clone(),
            shapes: self.conceal_shapes.clone(),
        })
    }

    fn push_conceal_undo_snapshot(&mut self, snapshot: ConcealSnapshot) {
        self.conceal_undo_stack.push_back(snapshot);
        while self.conceal_undo_stack.len() > UNDO_MAX {
            self.conceal_undo_stack.pop_front();
        }
    }

    fn push_conceal_redo_snapshot(&mut self, snapshot: ConcealSnapshot) {
        self.conceal_redo_stack.push_back(snapshot);
        while self.conceal_redo_stack.len() > UNDO_MAX {
            self.conceal_redo_stack.pop_front();
        }
    }

    fn restore_conceal_snapshot(&mut self, snapshot: ConcealSnapshot) {
        self.cancel_conceal_tool_operation();
        self.conceal_mask = Some(snapshot.mask);
        self.conceal_shapes = snapshot.shapes;
        self.conceal_mask_size = snapshot.size;
        self.conceal_selected_shape = None;
        self.mark_conceal_mask_texture_dirty(None);
        // mask / shapes が変わったので合成 cache を失効させる。
        if let Some(fs_idx) = self.fullscreen_idx {
            self.clear_conceal_caches(fs_idx);
        }
    }

    pub(crate) fn push_conceal_undo(&mut self) {
        if let Some(snapshot) = self.current_conceal_snapshot() {
            // この関数は新しい編集の共通入口。Undo/Redo 自身は専用 helper を使い、
            // 分岐後の編集だけが redo 履歴を破棄する。
            self.conceal_redo_stack.clear();
            self.push_conceal_undo_snapshot(snapshot);
            self.conceal_last_undo_at = Some(std::time::Instant::now());
        }
    }

    /// キーリピート連打中にスナップショットを毎フレーム取らないための版。
    fn push_conceal_undo_throttled(&mut self) {
        if let Some(last) = self.conceal_last_undo_at {
            if last.elapsed().as_millis() < UNDO_COALESCE_MS {
                return;
            }
        }
        self.push_conceal_undo();
    }

    pub(crate) fn undo_conceal(&mut self) -> bool {
        if self.conceal_undo_stack.is_empty() {
            return false;
        }
        let Some(current) = self.current_conceal_snapshot() else {
            return false;
        };
        if !self.admit_book_append_followup_mutation() {
            return false;
        }
        let Some(prev) = self.conceal_undo_stack.pop_back() else {
            return false;
        };
        self.push_conceal_redo_snapshot(current);
        self.restore_conceal_snapshot(prev);
        self.conceal_last_undo_at = None;
        true
    }

    pub(crate) fn redo_conceal(&mut self) -> bool {
        if self.conceal_redo_stack.is_empty() {
            return false;
        }
        let Some(current) = self.current_conceal_snapshot() else {
            return false;
        };
        if !self.admit_book_append_followup_mutation() {
            return false;
        }
        let Some(next) = self.conceal_redo_stack.pop_back() else {
            return false;
        };
        self.push_conceal_undo_snapshot(current);
        self.restore_conceal_snapshot(next);
        self.conceal_last_undo_at = None;
        true
    }

    // ── マスクスロット (差分画像生成サポート、消しゴム save_mask_to_slot と対称) ──

    /// 現在のマスク (ビットマップ + Shape) をスロットに保存する。
    /// スロット番号は 1 か 2 (`conceal_db::slot_key` 経由で `__slot_N` キーへ)。
    pub(crate) fn save_conceal_mask_to_slot(&mut self, slot: usize) {
        if self.conceal_mask.is_some()
            && self.conceal_db.is_some()
            && !self.admit_book_append_followup_mutation()
        {
            return;
        }
        let [w, h] = self.conceal_mask_size;
        let saved = if let (Some(mask), Some(db)) = (&self.conceal_mask, &self.conceal_db) {
            db.set_slot(slot, mask, &self.conceal_shapes, w, h).is_ok()
        } else {
            false
        };
        if saved {
            self.show_feedback_toast(format!("[隠蔽スロット{}に保存]", slot));
        } else {
            self.show_feedback_error(format!("[隠蔽スロット{}保存失敗]", slot));
        }
    }

    /// スロットからマスクをロードし、現在のマスクを **差し替える** (消しゴムと同じ仕様)。
    /// 直前の状態は Ctrl+Z で戻せるので、取り違えロードを安全に巻き戻せる。
    pub(crate) fn load_conceal_mask_from_slot(&mut self, slot: usize) {
        let image = self.conceal_tool_image_size();
        let slot_data = self
            .conceal_db
            .as_ref()
            .and_then(|db| {
                db.get_full_checked(&crate::conceal_db::slot_key(slot))
                    .ok()
                    .flatten()
            })
            .and_then(|saved| crate::conceal_db::ConcealDb::working_mask(Some(saved), image, None));
        let Some((slot_mask, slot_shapes, size)) = slot_data else {
            self.show_feedback_warning(format!("[隠蔽スロット{}は空です]", slot));
            return;
        };
        if !slot_mask.iter().any(|&m| m) && slot_shapes.is_empty() {
            self.show_feedback_warning(format!("[隠蔽スロット{}は空です]", slot));
            return;
        }
        if !self.admit_book_append_followup_mutation() {
            return;
        }
        self.push_conceal_undo();
        self.restore_conceal_snapshot(ConcealSnapshot {
            mask: slot_mask,
            shapes: slot_shapes,
            size,
        });
        self.show_feedback_toast(format!("[隠蔽スロット{}をロード]", slot));
    }

    // ── マスク全削除 (パネルボタンから呼ぶ) ──────────────────────────────

    /// 現在ページの隠蔽マスクを全消去する (消しゴムの delete-all と対称)。
    /// DB / サイドカーからも削除し、`conceal_pages` バッジ集合からも除外する。
    /// `conceal_mode` 自体は維持 (= モードに留まり、そのまま続きの編集ができる)。
    pub(crate) fn delete_all_conceal_mask(&mut self) {
        let [w, h] = self.conceal_mask_size;
        if w == 0 || h == 0 {
            return;
        }
        if !self.admit_book_append_followup_mutation() {
            return;
        }
        self.push_conceal_undo();
        self.conceal_mask = Some(vec![false; w * h]);
        self.conceal_shapes.clear();
        self.conceal_selected_shape = None;
        self.conceal_drag = None;
        self.mark_conceal_mask_texture_dirty(None);
        // 編集中の一時状態も破棄
        self.conceal_last_paint_pos = None;
        self.conceal_lasso_points.clear();
        self.conceal_line_start = None;
        self.conceal_line_end = None;
        self.conceal_shape_drag_start = None;
        self.conceal_shape_drag_end = None;
        if let Some(idx) = self.fullscreen_idx {
            self.delete_conceal_with_sidecar(idx);
            // 表示パイプラインの該当 idx エントリは次フレームの compose で空マスク扱いに
            // なるため、明示的な invalidate は不要 (compose_conceal_for_idx 側で
            // composite_mask が空のとき bypass する)。
            self.clear_conceal_caches(idx);
        }
    }

    // ── パラメータプリセット (4 スロット、settings 永続化) ──────────────────

    /// スロット番号 (0..4) のプリセットを現在の settings に適用する。
    /// 隠蔽タイプとすべてのパラメータが一度に変わるため、`conceal_cache` の世代を
    /// bump して全 idx を stale 扱いにする (次回 compose で再生成)。
    pub(crate) fn apply_conceal_preset(&mut self, slot: usize) {
        let Some(preset) = self.settings.conceal_presets.get(slot).cloned().flatten() else {
            self.show_feedback_warning(format!("[プリセット{}は空]", slot + 1));
            return;
        };
        self.settings.conceal_type = preset.conceal_type;
        self.settings.conceal_mosaic_tile_mode = preset.mosaic_tile_mode;
        self.settings.conceal_mosaic_boundary = preset.mosaic_boundary;
        self.settings.conceal_fill_opacity_percent = preset.fill_opacity_percent;
        self.settings.conceal_fill_edge = preset.fill_edge;
        self.settings.conceal_blur_radius_px = preset.blur_radius_px;
        self.settings.conceal_blur_mode = preset.blur_mode;
        self.settings.conceal_blur_feather = preset.blur_feather;
        self.bump_conceal_generation();
        let label = if preset.name.is_empty() {
            format!("プリセット{}", slot + 1)
        } else {
            preset.name.clone()
        };
        self.show_feedback_toast(format!("[適用: {}]", label));
    }

    /// 現在の settings をスロット番号 (0..4) に保存する。既存名は保持。
    pub(crate) fn save_conceal_preset_to_slot(&mut self, slot: usize) {
        if slot >= 4 {
            return;
        }
        let prev_name = self
            .settings
            .conceal_presets
            .get(slot)
            .and_then(|p| p.as_ref())
            .map(|p| p.name.clone())
            .unwrap_or_default();
        let preset = crate::conceal::ConcealPreset {
            name: prev_name,
            conceal_type: self.settings.conceal_type,
            mosaic_tile_mode: self.settings.conceal_mosaic_tile_mode,
            mosaic_boundary: self.settings.conceal_mosaic_boundary,
            fill_opacity_percent: self.settings.conceal_fill_opacity_percent,
            fill_edge: self.settings.conceal_fill_edge,
            blur_radius_px: self.settings.conceal_blur_radius_px,
            blur_mode: self.settings.conceal_blur_mode,
            blur_feather: self.settings.conceal_blur_feather,
        };
        self.settings.conceal_presets[slot] = Some(preset);
        self.show_feedback_toast(format!("[プリセット{}に保存]", slot + 1));
    }

    // ── キー入力 ────────────────────────────────────────────────────

    /// Execute a resolved Press action. Input ownership and key consumption stay in the handler.
    pub(crate) fn apply_conceal_key_action(
        &mut self,
        _ctx: &egui::Context,
        _fs_idx: usize,
        action: KeyAction,
    ) -> EditActionBodyOutcome {
        match action {
            KeyAction::ConcealConfirmPolygon => {
                if self.conceal_tool == ConcealTool::Polygon
                    && let Some(pts) = crate::manual_mask_tools::take_completed_polygon(
                        &mut self.conceal_lasso_points,
                    )
                {
                    self.push_conceal_undo();
                    self.paint_polygon_conceal(&pts, self.conceal_paint_mode);
                    self.show_feedback_toast("[多角形を確定]".to_string());
                    return EditActionBodyOutcome::EndKeys;
                }
            }
            KeyAction::ConcealExit => {
                self.reset_conceal_mode();
                return EditActionBodyOutcome::EndKeys;
            }
            KeyAction::ConcealPixelGrid => {
                self.fs_pixel_grid_enabled = !self.fs_pixel_grid_enabled;
                self.show_feedback_toast(if self.fs_pixel_grid_enabled {
                    "[ピクセルグリッド ON]".to_string()
                } else {
                    "[ピクセルグリッド OFF]".to_string()
                });
            }
            KeyAction::ConcealRedo => {
                if self.redo_conceal() {
                    self.show_feedback_toast("[やり直す]".to_string());
                } else {
                    self.show_feedback_warning("[履歴なし]".to_string());
                }
            }
            KeyAction::ConcealUndo => {
                if self.conceal_tool == ConcealTool::Polygon
                    && !self.conceal_lasso_points.is_empty()
                {
                    if !self.admit_book_append_followup_mutation() {
                        return EditActionBodyOutcome::EndKeys;
                    }
                    self.conceal_lasso_points.pop();
                    self.show_feedback_toast("[頂点を戻す]".to_string());
                    return EditActionBodyOutcome::EndKeys;
                }
                if self.undo_conceal() {
                    self.show_feedback_toast("[元に戻す]".to_string());
                } else {
                    self.show_feedback_warning("[履歴なし]".to_string());
                }
            }
            KeyAction::ConcealDeleteShape => {
                if let Some(idx) = self.conceal_selected_shape
                    && idx < self.conceal_shapes.len()
                {
                    if !self.admit_book_append_followup_mutation() {
                        return EditActionBodyOutcome::EndKeys;
                    }
                    self.push_conceal_undo();
                    self.conceal_shapes.remove(idx);
                    self.conceal_selected_shape = None;
                    self.conceal_drag = None;
                    self.mark_conceal_mask_texture_dirty(None);
                    // shape 構成が変わったので合成 cache を失効させる (Codex P2 R3 #1)。
                    if let Some(fs_idx) = self.fullscreen_idx {
                        self.clear_conceal_caches(fs_idx);
                    }
                    self.show_feedback_toast("[ベクタ削除]".to_string());
                }
            }
            KeyAction::ConcealToolSelect
            | KeyAction::ConcealToolBrush
            | KeyAction::ConcealToolBucket
            | KeyAction::ConcealToolLasso
            | KeyAction::ConcealToolPolygon
            | KeyAction::ConcealToolLine
            | KeyAction::ConcealToolVLine
            | KeyAction::ConcealToolHLine
            | KeyAction::ConcealToolRect
            | KeyAction::ConcealToolEllipse => {
                let tool = match action {
                    KeyAction::ConcealToolSelect => ConcealTool::Select,
                    KeyAction::ConcealToolBrush => ConcealTool::Brush,
                    KeyAction::ConcealToolBucket => ConcealTool::Bucket,
                    KeyAction::ConcealToolLasso => ConcealTool::Lasso,
                    KeyAction::ConcealToolPolygon => ConcealTool::Polygon,
                    KeyAction::ConcealToolLine => ConcealTool::Line,
                    KeyAction::ConcealToolVLine => ConcealTool::VertLine,
                    KeyAction::ConcealToolHLine => ConcealTool::HorizLine,
                    KeyAction::ConcealToolRect => ConcealTool::Rect,
                    _ => ConcealTool::Ellipse,
                };
                if self.switch_conceal_tool(tool) {
                    let toast = self.conceal_tool_toast(Self::conceal_tool_base_label(tool), tool);
                    self.show_feedback_toast(toast);
                }
            }
            KeyAction::ConcealPaintMode => {
                self.conceal_paint_mode = true;
                self.show_feedback_toast("[描画モード]".to_string());
            }
            KeyAction::ConcealEraseMode => {
                self.conceal_paint_mode = false;
                self.show_feedback_toast("[消去モード]".to_string());
            }
            KeyAction::ConcealTypeCycle => {
                let next = self.settings.conceal_type.next();
                self.settings.conceal_type = next;
                self.bump_conceal_generation();
                self.show_feedback_toast(format!("[処理: {}]", next.label()));
            }
            KeyAction::ConcealPreset1 => {
                self.apply_conceal_preset(0);
            }
            KeyAction::ConcealPreset2 => {
                self.apply_conceal_preset(1);
            }
            KeyAction::ConcealPreset3 => {
                self.apply_conceal_preset(2);
            }
            KeyAction::ConcealPreset4 => {
                self.apply_conceal_preset(3);
            }
            _ => return EditActionBodyOutcome::NotForScreen,
        }
        EditActionBodyOutcome::Continue
    }

    /// 隠蔽加工モード中のキー入力を処理する。
    pub(crate) fn handle_conceal_keys(
        &mut self,
        ctx: &egui::Context,
        _fs_idx: usize,
    ) -> FsKeyAction {
        self.prepare_edit_key_pass(ctx);
        if self.conceal_input_blocked() {
            return Default::default();
        }
        let action = FsKeyAction {
            #[cfg(windows)]
            detached_close_owner: None,
            script_slot: None,
            page_transition: Default::default(),
            close: false,
            close_to_page_list: false,
            page_nav: crate::ui_fullscreen::FsPageNavRequest::default(),
            ctrl_nav: None,
            book_nav: None,
            mouse_nav: None,
            jump_to: None,
            music_ctrl_wheel_gate_reached: false,
        };

        if !self.ime_input_active(ctx) && self.consume_context_shortcuts_help_key(ctx) {
            self.show_context_shortcuts_help = true;
            return action;
        }

        // ESC: 選択中があればまず解除、無ければモード終了
        let esc = crate::keyboard_input::consume_fixed_escape(ctx, ctx.viewport_id());
        if esc {
            if self.conceal_tool == ConcealTool::Polygon && !self.conceal_lasso_points.is_empty() {
                self.conceal_lasso_points.clear();
                self.show_feedback_toast("[多角形をキャンセル]".to_string());
                return action;
            }
            if self.conceal_selected_shape.is_some() {
                self.conceal_selected_shape = None;
                self.conceal_drag = None;
                return action;
            }
            self.reset_conceal_mode();
            return action;
        }

        // 既定 Enter: 多角形ツールの頂点列を確定。
        let confirm_polygon = self
            .keymap
            .consume_action(ctx, KeyAction::ConcealConfirmPolygon);
        if confirm_polygon
            && self.apply_conceal_key_action(ctx, _fs_idx, KeyAction::ConcealConfirmPolygon)
                == EditActionBodyOutcome::EndKeys
        {
            return action;
        }

        // Ctrl+M: モード終了 (再押下で抜ける、ui_fullscreen から委譲済み判定用)
        let ctrl_m = self.keymap.consume_action(ctx, KeyAction::ConcealExit);
        if ctrl_m {
            if self.apply_conceal_key_action(ctx, _fs_idx, KeyAction::ConcealExit)
                == EditActionBodyOutcome::EndKeys
            {
                return action;
            }
        }

        // G: 通常フルスクリーンと同じピクセル境界グリッドの表示切替。
        let key_g = self.keymap.consume_action(ctx, KeyAction::ConcealPixelGrid);
        if key_g {
            self.apply_conceal_key_action(ctx, _fs_idx, KeyAction::ConcealPixelGrid);
        }

        // Redo は Ctrl+Shift+Z → Ctrl+Y → Ctrl+Z (Undo) の順に consume する。
        // Undo を先にすると Ctrl+Shift+Z が Undo 側へ流れ得る。
        let history_permit = self.edit_history_key_permit(ctx);
        let redo = history_permit.is_some_and(|permit| {
            self.keymap.consume_edit_history_key(
                ctx,
                permit,
                crate::keymap::EditHistoryKey::Action(KeyAction::ConcealRedo),
            )
        });
        if redo {
            self.apply_conceal_key_action(ctx, _fs_idx, KeyAction::ConcealRedo);
        }

        // Ctrl+Z: Undo
        let ctrl_z = history_permit.is_some_and(|permit| {
            self.keymap.consume_edit_history_key(
                ctx,
                permit,
                crate::keymap::EditHistoryKey::Action(KeyAction::ConcealUndo),
            )
        });
        if ctrl_z {
            if self.apply_conceal_key_action(ctx, _fs_idx, KeyAction::ConcealUndo)
                == EditActionBodyOutcome::EndKeys
            {
                return action;
            }
        }

        // Delete: 選択中の Shape を削除
        let key_del = self
            .keymap
            .consume_action(ctx, KeyAction::ConcealDeleteShape);
        if key_del {
            if self.apply_conceal_key_action(ctx, _fs_idx, KeyAction::ConcealDeleteShape)
                == EditActionBodyOutcome::EndKeys
            {
                return action;
            }
        }

        // フルスクリーンビューポートでは egui の modifier 状態が stale になり得るため、
        // 補正レイヤーと同じく Windows では OS の実キー状態を正にする。
        #[cfg(windows)]
        let ctrl_held = crate::keyboard_input::focused_key_state_permit(ctx)
            .is_some_and(crate::ui_fullscreen::ctrl_held_via_os);
        #[cfg(not(windows))]
        let ctrl_held = ctx.input(|i| i.modifiers.ctrl);

        // 矢印キー: 平行移動 (Ctrl で 10px)
        let step = if ctrl_held {
            NUDGE_PIXELS_FAST
        } else {
            NUDGE_PIXELS
        };
        let (mut dx, mut dy) = (0.0f32, 0.0f32);
        ctx.input_mut(|i| {
            if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft)
                || i.consume_key(egui::Modifiers::CTRL, egui::Key::ArrowLeft)
            {
                dx -= step;
            }
            if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight)
                || i.consume_key(egui::Modifiers::CTRL, egui::Key::ArrowRight)
            {
                dx += step;
            }
            if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)
                || i.consume_key(egui::Modifiers::CTRL, egui::Key::ArrowUp)
            {
                dy -= step;
            }
            if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)
                || i.consume_key(egui::Modifiers::CTRL, egui::Key::ArrowDown)
            {
                dy += step;
            }
        });
        if dx != 0.0 || dy != 0.0 {
            self.nudge_conceal(dx, dy);
        }

        // ツール切替: S/B/K/L/P/I/V/H/R/O
        let mut switched: Option<KeyAction> = None;
        if self
            .keymap
            .consume_action(ctx, KeyAction::ConcealToolSelect)
        {
            switched = Some(KeyAction::ConcealToolSelect);
        }
        if self.keymap.consume_action(ctx, KeyAction::ConcealToolBrush) {
            switched = Some(KeyAction::ConcealToolBrush);
        }
        if self
            .keymap
            .consume_action(ctx, KeyAction::ConcealToolBucket)
        {
            switched = Some(KeyAction::ConcealToolBucket);
        }
        if self.keymap.consume_action(ctx, KeyAction::ConcealToolLasso) {
            switched = Some(KeyAction::ConcealToolLasso);
        }
        if self
            .keymap
            .consume_action(ctx, KeyAction::ConcealToolPolygon)
        {
            switched = Some(KeyAction::ConcealToolPolygon);
        }
        if self.keymap.consume_action(ctx, KeyAction::ConcealToolLine) {
            switched = Some(KeyAction::ConcealToolLine);
        }
        if self.keymap.consume_action(ctx, KeyAction::ConcealToolVLine) {
            switched = Some(KeyAction::ConcealToolVLine);
        }
        if self.keymap.consume_action(ctx, KeyAction::ConcealToolHLine) {
            switched = Some(KeyAction::ConcealToolHLine);
        }
        if self.keymap.consume_action(ctx, KeyAction::ConcealToolRect) {
            switched = Some(KeyAction::ConcealToolRect);
        }
        if self
            .keymap
            .consume_action(ctx, KeyAction::ConcealToolEllipse)
        {
            switched = Some(KeyAction::ConcealToolEllipse);
        }
        if let Some(tool_action) = switched {
            self.apply_conceal_key_action(ctx, _fs_idx, tool_action);
        }

        // D: 描画モード, F: 消去モード
        let key_d = self.keymap.consume_action(ctx, KeyAction::ConcealPaintMode);
        let key_f = self.keymap.consume_action(ctx, KeyAction::ConcealEraseMode);
        if key_d {
            self.apply_conceal_key_action(ctx, _fs_idx, KeyAction::ConcealPaintMode);
        }
        if key_f {
            self.apply_conceal_key_action(ctx, _fs_idx, KeyAction::ConcealEraseMode);
        }

        // T: 隠蔽タイプを順次切替 (Mosaic → WhiteFill → BlackFill → Blur → Mosaic …)。
        // タイプ変更はグローバルパラメータの変更なので世代を bump。
        let key_t = self.keymap.consume_action(ctx, KeyAction::ConcealTypeCycle);
        if key_t {
            self.apply_conceal_key_action(ctx, _fs_idx, KeyAction::ConcealTypeCycle);
        }

        // 1/2/3/4: プリセット適用 (modifier なし)。consume_key の結果を一旦ローカル
        // 変数に集めてから input_mut の借用を解放したあと `apply_conceal_preset` を呼ぶ
        // (self mut + input mut の同時借用を避ける)。
        let preset_slot = [
            KeyAction::ConcealPreset1,
            KeyAction::ConcealPreset2,
            KeyAction::ConcealPreset3,
            KeyAction::ConcealPreset4,
        ]
        .iter()
        .position(|action| self.keymap.consume_action(ctx, *action));
        if let Some(slot) = preset_slot {
            self.apply_conceal_key_action(
                ctx,
                _fs_idx,
                [
                    KeyAction::ConcealPreset1,
                    KeyAction::ConcealPreset2,
                    KeyAction::ConcealPreset3,
                    KeyAction::ConcealPreset4,
                ][slot],
            );
        }

        // 未使用キーを消費してフルスクリーン共通ショートカットの動作を抑止する
        // (T / Num1..4 は上で処理済みなのでここには含めない)。
        const SINGLE_KEYS: &[egui::Key] = &[
            egui::Key::Space,
            egui::Key::Tab,
            egui::Key::G,
            egui::Key::U,
            egui::Key::N,
            egui::Key::Z,
            egui::Key::F1,
            egui::Key::F2,
            egui::Key::F3,
            egui::Key::F4,
            egui::Key::F5,
            egui::Key::F6,
        ];
        ctx.input_mut(|i| {
            for &k in SINGLE_KEYS {
                let _ = i.consume_key(egui::Modifiers::NONE, k);
            }
        });

        action
    }

    /// 矢印キー / Ctrl+矢印キーでマスクをシフトする。
    /// 選択中の Shape があればそれだけ、無ければ全 Shape を動かす。
    fn nudge_conceal(&mut self, dx: f32, dy: f32) {
        if (dx == 0.0 && dy == 0.0) || self.conceal_shapes.is_empty() {
            return;
        }
        if !self.admit_book_append_followup_mutation() {
            return;
        }
        self.push_conceal_undo_throttled();
        let [sx, sy] = self.conceal_tool_ratio();
        let (dx, dy) = (dx * sx, dy * sy);
        let range = match self.conceal_selected_shape {
            Some(idx) if idx < self.conceal_shapes.len() => idx..idx + 1,
            _ => 0..self.conceal_shapes.len(),
        };
        let mut dirty: Option<MaskDirtyRect> = None;
        let mut changed = false;
        for idx in range {
            let old = self.conceal_shapes[idx];
            let mut shape = old;
            shape.translate(dx, dy);
            if old != shape {
                changed = true;
                if let Some(rect) = self.conceal_shape_change_bounds(old, shape) {
                    dirty = Some(dirty.map_or(rect, |previous| previous.union(rect)));
                }
                self.conceal_shapes[idx] = shape;
            }
        }
        if changed {
            self.publish_conceal_shape_change(dirty);
        }
    }

    // ── 座標変換 ──────────────────────────────────────────────────

    pub(crate) fn conceal_tool_image_size(&self) -> [usize; 2] {
        if self.conceal_entry_image_size.contains(&0) {
            self.conceal_mask_size
        } else {
            self.conceal_entry_image_size
        }
    }

    fn conceal_tool_ratio(&self) -> [f32; 2] {
        let image = self.conceal_tool_image_size();
        [
            self.conceal_mask_size[0] as f32 / image[0].max(1) as f32,
            self.conceal_mask_size[1] as f32 / image[1].max(1) as f32,
        ]
    }

    fn conceal_tool_mean_ratio(&self) -> f32 {
        let [x, y] = self.conceal_tool_ratio();
        (x + y) * 0.5
    }

    /// Convert image-pixel width along the line normal to mask-pixel width.
    fn conceal_new_line_thickness(&self, p0: (f32, f32), p1: (f32, f32), paint: bool) -> f32 {
        let [rx, ry] = self.conceal_tool_ratio();
        let width = self.settings.conceal_line_width.max(1.0);
        let dx = (p1.0 - p0.0) / rx;
        let dy = (p1.1 - p0.1) / ry;
        let len = dx.hypot(dy);
        let thickness = if rx == ry {
            width * rx
        } else if len == 0.0 {
            width * self.conceal_tool_mean_ratio()
        } else {
            let nx = -dy / len;
            let ny = dx / len;
            width / (nx / rx).hypot(ny / ry)
        };
        if paint && [rx, ry] != [1.0, 1.0] {
            // Keep a full pixel of thickness on either side of the center so
            // polygon scanline rounding cannot lose an Add line at the image edge.
            thickness.max(2.0)
        } else {
            thickness
        }
    }

    fn conceal_brush_radii(&self) -> [f32; 2] {
        let radius = self.settings.conceal_brush_radius.max(1.0);
        self.conceal_tool_ratio()
            .map(|ratio| (radius * ratio).max(1.0))
    }

    fn conceal_image_layout(
        &self,
        transform: &DisplayedImageTransform,
    ) -> Option<(f32, egui::Rect)> {
        let [iw, ih] = self.conceal_mask_size;
        if iw == 0 || ih == 0 {
            return None;
        }
        Some((
            transform.screen_px_per_source_px(egui::vec2(iw as f32, ih as f32)),
            transform.full_image_rect,
        ))
    }

    fn conceal_screen_to_image(
        &self,
        screen_pos: egui::Pos2,
        transform: &DisplayedImageTransform,
        clamp_inside: bool,
    ) -> Option<(f32, f32)> {
        let [iw, ih] = self.conceal_mask_size;
        if iw == 0 || ih == 0 || (clamp_inside && !transform.contains_screen(screen_pos)) {
            return None;
        }
        let p = transform.screen_to_source_normalized(screen_pos);
        Some((p.x * iw as f32, p.y * ih as f32))
    }

    fn conceal_image_to_screen(
        &self,
        img: (f32, f32),
        transform: &DisplayedImageTransform,
    ) -> egui::Pos2 {
        let [iw, ih] = self.conceal_mask_size;
        transform.source_normalized_to_screen(egui::pos2(
            img.0 / iw.max(1) as f32,
            img.1 / ih.max(1) as f32,
        ))
    }

    // ── ビットマップ塗り (Brush / Lasso 用) ────────────────────────────

    fn paint_brush_line_conceal(&mut self, from: (f32, f32), to: (f32, f32), paint: bool) {
        if self.book_append_undo_in_progress() {
            self.admit_book_append_followup_mutation();
            return;
        }
        let radius = self.conceal_brush_radii();
        let [w, h] = self.conceal_mask_size;
        let Some(mask) = self.conceal_mask.as_mut() else {
            return;
        };
        let dirty = crate::mask_db::brush_line_bbox(w, h, from, to, radius[0].max(radius[1]))
            .and_then(|(x0, y0, x1, y1)| MaskDirtyRect::new(x0, y0, x1, y1));
        if crate::mask_db::paint_brush_line_ellipse(mask, w, h, from, to, radius, paint) {
            // This call cannot reenter receipt publication before the boundary.
            self.invalidate_book_append_undo();
            self.mark_conceal_mask_texture_dirty(dirty);
            // brush もマスクを変えるので conceal_cache 失効が必要 (= preview 時に
            // 最新マスクで再合成される、commit_conceal_shape と同じ理由)。
            if let Some(fs_idx) = self.fullscreen_idx {
                self.clear_conceal_caches(fs_idx);
            }
        }
    }

    fn paint_polygon_conceal(&mut self, points: &[(f32, f32)], paint: bool) {
        let [w, h] = self.conceal_mask_size;
        if points.len() < 3 || w == 0 || h == 0 || self.conceal_mask.is_none() {
            return;
        }
        if !self.admit_book_append_followup_mutation() {
            return;
        }
        let Some(mask) = self.conceal_mask.as_mut() else {
            return;
        };
        crate::mask_db::scanline_fill_polygon(mask, points, w, h, paint);
        self.conceal_mask_texture = None;
        self.conceal_mask_texture_dirty_rect = None;
        // lasso もマスクを変えるので conceal_cache 失効が必要。
        if let Some(fs_idx) = self.fullscreen_idx {
            self.clear_conceal_caches(fs_idx);
        }
    }

    fn apply_conceal_bitmap_morph_1px(&mut self, dilate: bool) {
        let [w, h] = self.conceal_mask_size;
        let Some(mask) = self.conceal_mask.as_ref() else {
            return;
        };
        let steps = self.conceal_tool_mean_ratio().round().max(1.0) as usize;
        let next = crate::mask_db::morph_bitmap_mask(mask, w, h, steps, dilate);
        if mask.as_slice() == next.as_slice() {
            return;
        }

        if !self.admit_book_append_followup_mutation() {
            return;
        }
        self.push_conceal_undo();
        self.conceal_mask = Some(next);
        self.mark_conceal_mask_texture_dirty(None);
        if let Some(fs_idx) = self.fullscreen_idx {
            self.clear_conceal_caches(fs_idx);
        }
        self.show_feedback_toast(
            if dilate {
                "手動マスクを1px拡張しました。"
            } else {
                "手動マスクを1px縮小しました。"
            }
            .to_string(),
        );
    }

    fn apply_conceal_bucket(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        seed_x: f32,
        seed_y: f32,
    ) {
        let Some((source, _)) = self.current_conceal_source_pixels(fs_idx) else {
            self.show_feedback_warning(
                "バケツに使う加工前の画像を準備中です。少し待ってからもう一度クリックしてください。"
                    .to_string(),
            );
            return;
        };
        let [w, h] = self.conceal_mask_size;
        let Some(mask) = self.conceal_mask.as_ref() else {
            self.show_feedback_warning(
                "バケツに使うマスクを準備中です。少し待ってからもう一度クリックしてください。"
                    .to_string(),
            );
            return;
        };

        let mut next = mask.clone();
        let fill = crate::mask_db::BucketFill {
            tolerance: self.conceal_bucket_tolerance.round().clamp(0.0, 255.0) as u8,
            region: self.conceal_bucket_region,
            value: self.conceal_paint_mode,
            leak_stop: self.conceal_bucket_leak_stop.max(0.0),
            outset: self.conceal_bucket_outset.max(0.0),
            gap_tolerance: self.conceal_bucket_gap_tolerance.clamp(0.0, 50.0),
        };
        let outcome = match self.conceal_bucket_source {
            crate::mask_db::BucketSource::ImageColor => {
                let image_size = source.resolution();
                let x = (seed_x * image_size[0] as f32 / w as f32).floor() as usize;
                let y = (seed_y * image_size[1] as f32 / h as f32).floor() as usize;
                if image_size == [w, h] {
                    crate::mask_db::flood_fill_bitmap_mask(&mut next, &source, x, y, fill)
                } else {
                    let mut region = vec![!fill.value; image_size[0] * image_size[1]];
                    let outcome =
                        crate::mask_db::flood_fill_bitmap_mask(&mut region, &source, x, y, fill);
                    if matches!(outcome, crate::mask_db::BucketFillOutcome::Filled) {
                        for bit in &mut region {
                            *bit = *bit == fill.value;
                        }
                        if let Some(mapped) = crate::conceal_db::transfer_region(
                            &region,
                            image_size,
                            [w, h],
                            fill.value,
                            None,
                        ) {
                            for (bit, covered) in next.iter_mut().zip(mapped) {
                                if covered {
                                    *bit = fill.value;
                                }
                            }
                        }
                        if next == *mask {
                            return;
                        }
                    }
                    outcome
                }
            }
            crate::mask_db::BucketSource::DrawnMask => {
                let ratio = self.conceal_tool_mean_ratio();
                let fill = crate::mask_db::BucketFill {
                    leak_stop: fill.leak_stop * ratio,
                    outset: fill.outset * ratio,
                    ..fill
                };
                crate::mask_db::flood_fill_drawn_mask(
                    &mut next,
                    &self.conceal_shapes,
                    [w, h],
                    seed_x.floor() as usize,
                    seed_y.floor() as usize,
                    fill,
                )
            }
        };
        match outcome {
            crate::mask_db::BucketFillOutcome::Filled => {}
            crate::mask_db::BucketFillOutcome::SeedAlreadyValue => {
                self.show_feedback_warning(
                    crate::ui_helpers::bucket_seed_already_value_message().to_string(),
                );
                return;
            }
            crate::mask_db::BucketFillOutcome::SeedTooThin => {
                self.show_feedback_warning(
                    "漏れ止めより細い場所です。漏れ止めを小さくしてください。".to_string(),
                );
                return;
            }
            crate::mask_db::BucketFillOutcome::ShapeFitFailed(preview) => {
                self.start_bucket_region_flash(ctx, fs_idx, preview);
                if let Some(message) = crate::ui_helpers::bucket_shape_fit_failed_message(
                    self.conceal_bucket_region,
                    self.conceal_bucket_source,
                ) {
                    self.show_feedback_warning(message.to_string());
                }
                return;
            }
            crate::mask_db::BucketFillOutcome::NoChange
            | crate::mask_db::BucketFillOutcome::Invalid => return,
        }

        if !self.admit_book_append_followup_mutation() {
            return;
        }
        self.push_conceal_undo();
        self.conceal_mask = Some(next);
        self.mark_conceal_mask_texture_dirty(None);
        self.clear_conceal_caches(fs_idx);
    }

    // ── マスクテクスチャ ──────────────────────────────────────────

    fn conceal_shape_bounds(&self, shape: Shape) -> Option<MaskDirtyRect> {
        let [w, h] = self.conceal_mask_size;
        let (x0, y0, x1, y1) = match shape {
            Shape::Line {
                p0, p1, thickness, ..
            } => {
                let r = thickness.abs() / 2.0 + 1.0;
                (
                    p0.0.min(p1.0) - r,
                    p0.1.min(p1.1) - r,
                    p0.0.max(p1.0) + r,
                    p0.1.max(p1.1) + r,
                )
            }
            Shape::Rect {
                center,
                half_w,
                half_h,
                rotation_rad,
                ..
            } => {
                let (sin, cos) = rotation_rad.sin_cos();
                let rx = half_w.abs() * cos.abs() + half_h.abs() * sin.abs() + 1.0;
                let ry = half_w.abs() * sin.abs() + half_h.abs() * cos.abs() + 1.0;
                (center.0 - rx, center.1 - ry, center.0 + rx, center.1 + ry)
            }
            Shape::Ellipse {
                center,
                rx,
                ry,
                rotation_rad,
                ..
            } => {
                let (sin, cos) = rotation_rad.sin_cos();
                let x = ((rx * cos).powi(2) + (ry * sin).powi(2)).sqrt() + 1.0;
                let y = ((rx * sin).powi(2) + (ry * cos).powi(2)).sqrt() + 1.0;
                (center.0 - x, center.1 - y, center.0 + x, center.1 + y)
            }
        };
        MaskDirtyRect::new(
            x0.floor().clamp(0.0, w as f32) as usize,
            y0.floor().clamp(0.0, h as f32) as usize,
            x1.ceil().clamp(0.0, w as f32) as usize,
            y1.ceil().clamp(0.0, h as f32) as usize,
        )
    }

    fn update_conceal_shape(&mut self, idx: usize, new_shape: Shape) {
        let old = self.conceal_shapes[idx];
        if old == new_shape {
            return;
        }
        let dirty = self.conceal_shape_change_bounds(old, new_shape);
        self.conceal_shapes[idx] = new_shape;
        self.publish_conceal_shape_change(dirty);
    }

    fn conceal_shape_change_bounds(&self, old: Shape, new_shape: Shape) -> Option<MaskDirtyRect> {
        match (
            self.conceal_shape_bounds(old),
            self.conceal_shape_bounds(new_shape),
        ) {
            (Some(a), Some(b)) => Some(a.union(b)),
            (a, b) => a.or(b),
        }
    }

    fn publish_conceal_shape_change(&mut self, dirty: Option<MaskDirtyRect>) {
        if let Some(rect) = dirty {
            self.mark_conceal_mask_texture_dirty(Some(rect));
        }
        if let Some(idx) = self.fullscreen_idx {
            self.clear_conceal_caches(idx);
        }
    }

    fn mark_conceal_mask_texture_dirty(&mut self, dirty: Option<MaskDirtyRect>) {
        match (self.conceal_mask_texture.is_some(), dirty) {
            (true, Some(rect)) => {
                self.conceal_mask_texture_dirty_rect = Some(
                    self.conceal_mask_texture_dirty_rect
                        .map_or(rect, |prev| prev.union(rect)),
                );
            }
            _ => {
                self.conceal_mask_texture = None;
                self.conceal_mask_texture_dirty_rect = None;
            }
        }
    }

    fn conceal_overlay_source_size(&self) -> [usize; 2] {
        self.fullscreen_idx
            .and_then(|idx| {
                self.current_conceal_source_pixels(idx)
                    .map(|(pixels, _)| pixels.resolution())
                    .or_else(|| {
                        self.conceal_base_cache
                            .get(&idx)
                            .map(|pixels| pixels.resolution())
                    })
            })
            .unwrap_or(self.conceal_mask_size)
    }

    fn conceal_overlay_size(&self) -> [usize; 2] {
        let mask = self.conceal_mask_size;
        let image = self.conceal_overlay_source_size();
        if mask[0] > image[0] || mask[1] > image[1] {
            image
        } else {
            mask
        }
    }

    fn conceal_mask_region_image(&self, rect: MaskDirtyRect) -> Option<egui::ColorImage> {
        let mask = self.conceal_mask.as_ref()?;
        let [w, h] = self.conceal_mask_size;
        let [tw, th] = self.conceal_overlay_size();
        let rgba = if [w, h] == [tw, th] {
            let composite = crate::mask_db::composite_conceal_region(
                mask,
                &self.conceal_shapes,
                w,
                h,
                (rect.x0, rect.y0, rect.x1, rect.y1),
            )?;
            let mut rgba = vec![0u8; composite.len() * 4];
            for (i, masked) in composite.iter().copied().enumerate() {
                if masked {
                    rgba[i * 4] = MASK_OVERLAY_R;
                    rgba[i * 4 + 1] = MASK_OVERLAY_G;
                    rgba[i * 4 + 2] = MASK_OVERLAY_B;
                    rgba[i * 4 + 3] = MASK_OVERLAY_A;
                }
            }
            rgba
        } else {
            let xs = crate::conceal_db::overlap_range(rect.x0, rect.x1, w, tw);
            let ys = crate::conceal_db::overlap_range(rect.y0, rect.y1, h, th);
            let composite = crate::mask_db::composite_conceal_region(
                mask,
                &self.conceal_shapes,
                w,
                h,
                (xs.start, ys.start, xs.end, ys.end),
            )?;
            let columns: Vec<_> = (rect.x0..rect.x1)
                .map(|x| crate::conceal_db::overlap_range(x, x + 1, w, tw))
                .collect();
            let [rw, rh] = rect.size();
            let mut rgba = vec![0u8; rw * rh * 4];
            for y in rect.y0..rect.y1 {
                let yr = crate::conceal_db::overlap_range(y, y + 1, h, th);
                for (x, xr) in columns.iter().enumerate() {
                    let covered = yr.clone().any(|sy| {
                        xr.clone()
                            .any(|sx| composite[(sy - ys.start) * xs.len() + sx - xs.start])
                    });
                    if covered {
                        let i = ((y - rect.y0) * rw + x) * 4;
                        rgba[i..i + 4].copy_from_slice(&[
                            MASK_OVERLAY_R,
                            MASK_OVERLAY_G,
                            MASK_OVERLAY_B,
                            MASK_OVERLAY_A,
                        ]);
                    }
                }
            }
            rgba
        };
        Some(egui::ColorImage::from_rgba_unmultiplied(rect.size(), &rgba))
    }

    fn conceal_mask_partial_update(
        &self,
        dirty: MaskDirtyRect,
    ) -> Option<(MaskDirtyRect, egui::ColorImage)> {
        let [w, h] = self.conceal_overlay_size();
        let [mw, mh] = self.conceal_mask_size;
        let xs = crate::conceal_db::overlap_range(dirty.x0, dirty.x1, w, mw);
        let ys = crate::conceal_db::overlap_range(dirty.y0, dirty.y1, h, mh);
        let rect = MaskDirtyRect::new(xs.start, ys.start, xs.end, ys.end)?;
        Some((rect, self.conceal_mask_region_image(rect)?))
    }

    fn ensure_conceal_mask_texture(&mut self, ctx: &egui::Context) {
        let source_size = self.conceal_overlay_source_size();
        if source_size != self.conceal_overlay_image_size {
            self.mark_conceal_mask_texture_dirty(None);
            self.conceal_overlay_image_size = source_size;
        }
        let [w, h] = self.conceal_overlay_size();
        if w == 0 || h == 0 {
            return;
        }
        if self
            .conceal_mask_texture
            .as_ref()
            .is_some_and(|tex| tex.resolution() != [w, h])
        {
            self.mark_conceal_mask_texture_dirty(None);
        }
        if let Some(rect) = self.conceal_mask_texture_dirty_rect.take() {
            if let Some((rect, ci)) = self.conceal_mask_partial_update(rect)
                && let Some(tex) = self.conceal_mask_texture.as_mut()
            {
                tex.set_partial([rect.x0, rect.y0], ci, egui::TextureOptions::NEAREST);
                return;
            }
            self.mark_conceal_mask_texture_dirty(None);
        }
        if self.conceal_mask_texture.is_some() {
            return;
        }
        let start = std::time::Instant::now();
        let Some(ci) = self.conceal_mask_region_image(MaskDirtyRect::new(0, 0, w, h).unwrap())
        else {
            return;
        };
        self.conceal_mask_texture =
            Some(ctx.load_texture("conceal_mask", ci, egui::TextureOptions::NEAREST));
        crate::conceal_db::perf_mask("texture_rebuild", self.conceal_mask_size, start);
    }

    fn conceal_tool_base_label(tool: ConcealTool) -> &'static str {
        match tool {
            ConcealTool::Select => "選択",
            ConcealTool::Brush => "筆",
            ConcealTool::Bucket => "バケツ",
            ConcealTool::Lasso => "囲み",
            ConcealTool::Polygon => "多角形",
            ConcealTool::Line => "直線",
            ConcealTool::VertLine => "縦線",
            ConcealTool::HorizLine => "横線",
            ConcealTool::Rect => "矩形",
            ConcealTool::Ellipse => "楕円",
        }
    }

    fn conceal_tool_key_action(tool: ConcealTool) -> KeyAction {
        match tool {
            ConcealTool::Select => KeyAction::ConcealToolSelect,
            ConcealTool::Brush => KeyAction::ConcealToolBrush,
            ConcealTool::Bucket => KeyAction::ConcealToolBucket,
            ConcealTool::Lasso => KeyAction::ConcealToolLasso,
            ConcealTool::Polygon => KeyAction::ConcealToolPolygon,
            ConcealTool::Line => KeyAction::ConcealToolLine,
            ConcealTool::VertLine => KeyAction::ConcealToolVLine,
            ConcealTool::HorizLine => KeyAction::ConcealToolHLine,
            ConcealTool::Rect => KeyAction::ConcealToolRect,
            ConcealTool::Ellipse => KeyAction::ConcealToolEllipse,
        }
    }

    fn conceal_tool_label(&self, label: &str, tool: ConcealTool) -> String {
        self.keymap
            .compact_action_label(label, Self::conceal_tool_key_action(tool))
    }

    fn conceal_tool_toast(&self, label: &str, tool: ConcealTool) -> String {
        format!("[{}]", self.conceal_tool_label(label, tool))
    }

    // ── ヒットテスト (Select ツール用) ─────────────────────────────

    /// 画像座標 `pos` から、shape のホバーターゲットを判定する。
    ///
    /// ルール (Codex P2 #4 対応):
    ///
    /// 1. **選択中の shape のハンドル (= Body 以外) は最優先**: 角・辺中点・回転・
    ///    端点が見える状態なので、それらを掴みに行く操作を阻害させない
    /// 2. **新しい順 (添字大→小) に走査**: 上に重なっているものを優先
    ///    - 選択中 shape は全ハンドル + Body
    ///    - 他の shape は Body のみ (ハンドルは描画されていないので、間違って端点に
    ///      乗ったクリックは Body 判定にフォールバックさせるべき)
    /// 3. すべて外れたら None (= 空クリック → 選択解除)
    fn hit_test_conceal(
        &self,
        pos: (f32, f32),
        scale: f32,
    ) -> Option<(usize, vector_edit::HoverTarget)> {
        // 1. 選択中の shape のハンドル (Body 以外) を最優先で判定
        if let Some(sel) = self.conceal_selected_shape {
            if let Some(s) = self.conceal_shapes.get(sel) {
                let layout = vector_edit::compute_handle_layout(s, scale);
                if let Some(t) = vector_edit::hit_test(&layout, pos, scale) {
                    if !matches!(t, vector_edit::HoverTarget::Body) {
                        return Some((sel, t));
                    }
                }
            }
        }
        // 2. 新しい順に Body 判定 (選択中含む全 shape を対象)
        for (i, s) in self.conceal_shapes.iter().enumerate().rev() {
            let layout = vector_edit::compute_handle_layout(s, scale);
            // 選択中以外は hit_test が Endpoint / Corner を返す可能性があるので、
            // Body 領域 (= body_corners 多角形) に対して別途判定する。
            if point_in_polygon_local(pos, &layout.body_corners) {
                let target = if Some(i) == self.conceal_selected_shape {
                    // 選択中 shape の Body
                    vector_edit::HoverTarget::Body
                } else {
                    vector_edit::HoverTarget::Body
                };
                return Some((i, target));
            }
        }
        None
    }

    // ── 入力処理 ──────────────────────────────────────────────────

    /// 退出・ページ切替と同じく、反映済みの筆跡・図形の変形は残し、未確定形状を破棄する。
    fn cancel_conceal_tool_operation(&mut self) {
        self.conceal_drag = None;
        self.conceal_last_paint_pos = None;
        self.conceal_lasso_points.clear();
        self.conceal_line_start = None;
        self.conceal_line_end = None;
        self.conceal_shape_drag_start = None;
        self.conceal_shape_drag_end = None;
    }

    /// キー・パネル共通のツール切替。旧ツールの操作所有は次のツールへ持ち越さない。
    fn switch_conceal_tool(&mut self, tool: ConcealTool) -> bool {
        if tool == self.conceal_tool {
            return false;
        }
        self.cancel_conceal_tool_operation();
        self.conceal_tool = tool;
        // Select 入場時は自動選択した図形をそのまま編集できるよう保持する。
        if tool != ConcealTool::Select {
            self.conceal_selected_shape = None;
        }
        self.conceal_mask_texture = None;
        true
    }

    pub(crate) fn conceal_drawing_in_progress(&self) -> bool {
        self.conceal_pointer_operation_in_progress() || !self.conceal_lasso_points.is_empty()
    }

    /// 継続中の左ドラッグの所有者。多角形の頂点待ちは次の押下を所有しない。
    fn conceal_pointer_operation_in_progress(&self) -> bool {
        self.conceal_last_paint_pos.is_some()
            || self.conceal_line_start.is_some()
            || self.conceal_shape_drag_start.is_some()
            || self.conceal_drag.is_some()
            || (self.conceal_tool == ConcealTool::Lasso && !self.conceal_lasso_points.is_empty())
    }

    /// ドラッグ入力を処理する (ツール別 dispatch)。
    pub(crate) fn handle_conceal_paint(
        &mut self,
        ctx: &egui::Context,
        transform: &DisplayedImageTransform,
        overflow_pointer_input: crate::ui_fullscreen::FsFrontPointerFrameInput,
    ) {
        // 解放処理より前に読み、描画終了フレームの押下も持ち越さない。
        let drawing_in_progress = self.conceal_drawing_in_progress();
        self.conceal_preview_hold.read(
            ctx,
            &self.keymap,
            KeyAction::ConcealPreviewHold,
            drawing_in_progress,
        );
        let full_rect = transform.viewport_rect;
        if self.fs_primary_suppression.is_active() {
            return;
        }
        let scope = self.canvas_gesture_scope(
            self.fullscreen_idx.unwrap_or(usize::MAX),
            crate::app::canvas_gesture::CanvasTool::Conceal(self.conceal_tool),
        );
        let panel = self.conceal_panel_rect(full_rect);
        // Preview owns a press even over a panel, until its physical release.
        // Let the existing preview handler accept it before panel tool rejection.
        let preview_owns_pointer = self.conceal_preview_active;
        let inputs = crate::app::canvas_gesture::canvas_pointer_inputs(
            ctx,
            scope,
            overflow_pointer_input,
            !self.conceal_input_blocked(),
            |pos| preview_owns_pointer || !panel.contains(pos),
        );
        for input in inputs {
            self.dispatch_canvas_gesture_input(
                ctx,
                input,
                |app, input| {
                    app.handle_conceal_canvas_pointer(ctx, transform, input);
                    // Observe drawing before a same-pass release removes it.
                    let drawing = app.conceal_drawing_in_progress();
                    let _ =
                        app.conceal_preview_hold
                            .merge(false, app.conceal_preview_active, drawing);
                },
                Self::cancel_conceal_tool_operation,
            );
        }
    }

    fn handle_conceal_canvas_pointer(
        &mut self,
        ctx: &egui::Context,
        transform: &DisplayedImageTransform,
        input: crate::app::canvas_gesture::CanvasPointerInput,
    ) {
        let full_rect = transform.viewport_rect;
        let primary_pressed = input.pressed();
        let primary_down = input.down();
        let primary_released = input.released();
        let secondary_pressed =
            input.secondary() && self.settings.ring_shortcuts.edit_secondary_click_allowed();
        let pointer_pos = input.position();
        let paint = self.conceal_paint_mode;
        // KeyHold は keymap 経由。Windows では内部で OS 状態も読むので、
        // FS ビューポートの stale key_down 問題を避けられる。
        let space_held =
            crate::keyboard_input::focused_key_state_permit(ctx).is_some_and(|permit| {
                self.keymap
                    .key_held_action(ctx, permit, KeyAction::ConcealSpacePan)
            });
        let modifiers = input.modifiers();

        // パネル上のクリックはツール操作に使わない。ただし、画像上で進行中のドラッグを
        // パネル上で離した場合は state を片付けないとリーク (Codex P2 #6) する。
        // → release 検知時は通常 dispatch を通し、各 tool ハンドラが state リセットする。
        let panel_rect = self.conceal_panel_rect(full_rect);
        let drawing_in_progress = self.conceal_drawing_in_progress();
        let pointer_over_panel = pointer_pos.is_some_and(|pos| panel_rect.contains(pos));
        if !drawing_in_progress
            && self.handle_overlay_space_pan_drag(
                ctx,
                space_held,
                crate::keyboard_input::focused_key_state_permit(ctx).is_some_and(|permit| {
                    self.keymap
                        .key_held_action(ctx, permit, KeyAction::ConcealScrubZoomHold)
                }),
                full_rect.center(),
                !pointer_over_panel,
                primary_pressed,
                primary_down,
                primary_released,
                pointer_pos,
            )
        {
            return;
        }

        // Drawing samples and a physical hold remaining after this pass are
        // different facts: a completed click must not latch primary suppression.
        if self.edit_preview_owns_canvas(
            ctx,
            self.conceal_preview_active,
            primary_down && ctx.input(|i| i.pointer.primary_down()),
        ) {
            return;
        }

        if pointer_over_panel && !drawing_in_progress && !primary_released {
            return;
        }

        let primary_down = primary_down && (primary_pressed || self.conceal_drawing_in_progress());

        if self.book_append_undo_in_progress() {
            if primary_down || primary_pressed || primary_released || secondary_pressed {
                self.admit_book_append_followup_mutation();
            }
            return;
        }

        // ⚠ 旧版は「Select 以外のツール開始時に選択を解除」していたが、これだと
        // `commit_conceal_shape` で自動選択した直後のフレームで選択が消されて
        // 「ハンドルが一瞬だけ出る」現象になっていた (Codex P1 / 実機 FB R3)。
        //
        // 新方針: 選択は ツール切替時 (`tool` enum 値が変わったとき) のみクリア。
        // ツールを切り替えずに描き続けている間は、直近 shape の選択を保持して
        // ハンドル操作 (= 太さ・サイズ・回転の微調整) を許可する。

        // バケツは明示クリック 1 回だけを処理する。共通ハンドル処理より先に分岐し、
        // 選択中のベクタ図形を障壁にも編集対象にもしない。
        if self.conceal_tool == ConcealTool::Bucket {
            if primary_pressed
                && let Some(pos) = pointer_pos
                && let Some(img_pos) = self.conceal_screen_to_image(pos, transform, true)
            {
                if let Some(fs_idx) = self.fullscreen_idx {
                    self.apply_conceal_bucket(ctx, fs_idx, img_pos.0, img_pos.1);
                } else {
                    self.show_feedback_warning(
                        "バケツの対象画像を確認できません。画像を開き直してからもう一度クリックしてください。"
                            .to_string(),
                    );
                }
            }
            return;
        }

        // ── 共通ハンドル処理 (ツール非依存): 直近 shape のハンドルが操作中なら
        //    そちらを優先処理して、新規 shape 作成側に流さない。
        //
        // - 既に conceal_drag があれば apply_drag で更新 → release で完了
        // - 新規 press のとき、選択中 shape のハンドル (= Body 以外) なら
        //   begin_drag を仕込んで return (= 通常ツール処理をスキップ)
        let polygon_in_progress =
            self.conceal_tool == ConcealTool::Polygon && !self.conceal_lasso_points.is_empty();
        if !polygon_in_progress
            && input.primary_sample()
            && self.try_handle_active_drag_or_handle_hit(
                primary_pressed,
                primary_released,
                pointer_pos,
                transform,
                modifiers,
            )
        {
            return;
        }

        match self.conceal_tool {
            ConcealTool::Select => {
                // A hover from another viewport must not update this drag or
                // invalidate its preview. Only its accepted primary samples do.
                if input.primary_sample() {
                    self.handle_select_tool(
                        primary_pressed,
                        primary_released,
                        pointer_pos,
                        transform,
                        modifiers,
                    );
                }
            }
            ConcealTool::Brush => {
                self.handle_brush_tool(
                    primary_down,
                    primary_released,
                    pointer_pos,
                    paint,
                    transform,
                );
            }
            ConcealTool::Bucket => {}
            ConcealTool::Lasso => {
                self.handle_lasso_tool(
                    primary_down,
                    primary_released,
                    pointer_pos,
                    paint,
                    transform,
                );
            }
            ConcealTool::Polygon => {
                self.handle_polygon_tool(
                    primary_pressed,
                    secondary_pressed,
                    pointer_pos,
                    paint,
                    transform,
                );
            }
            ConcealTool::Line | ConcealTool::VertLine | ConcealTool::HorizLine => {
                self.handle_line_tool(
                    primary_down,
                    primary_released,
                    pointer_pos,
                    paint,
                    transform,
                );
            }
            ConcealTool::Rect | ConcealTool::Ellipse => {
                self.handle_rect_ellipse_tool(
                    primary_down,
                    primary_released,
                    pointer_pos,
                    paint,
                    transform,
                );
            }
        }
    }

    /// Select 以外のツールでも「直近の選択 shape のハンドル」を操作できるよう、
    /// ツール dispatch の前に走らせる共通処理。
    ///
    /// 戻り値 `true` のときは呼び出し側で `return` して通常ツール処理を skip する:
    /// - 既に `conceal_drag` が立っている (= 進行中のハンドル操作) → 更新して継続
    /// - 新規 primary_pressed で選択中 shape の **ハンドル (= Body 以外)** に
    ///   ヒットした → drag を仕込む
    ///
    /// 戻り値 `false` のときは通常ツール処理 (= 新規 shape 作成) に進む。
    /// 選択中 shape の **Body 上クリック** はここでは消費せず、通常ツール側で
    /// 新規 shape ドラッグ開始扱いになる (= 関係ない場所のクリックと同じ動作)。
    fn try_handle_active_drag_or_handle_hit(
        &mut self,
        primary_pressed: bool,
        primary_released: bool,
        pointer_pos: Option<egui::Pos2>,
        transform: &DisplayedImageTransform,
        modifiers: egui::Modifiers,
    ) -> bool {
        // ① 進行中のドラッグがあれば最優先で処理
        if let Some(drag) = self.conceal_drag {
            // ポインタが取れないと apply_drag は走らせない (落としてしまうので
            // primary_released だけは検出して drag を片付ける)。
            let img_pos_opt =
                pointer_pos.and_then(|p| self.conceal_screen_to_image(p, transform, false));
            if let Some(img_pos) = img_pos_opt {
                let new_shape = vector_edit::apply_drag_with_minimum(
                    &drag,
                    img_pos,
                    &modifiers,
                    self.conceal_tool_mean_ratio(),
                );
                let drag_idx = drag.idx();
                if drag_idx < self.conceal_shapes.len() {
                    if self.conceal_shapes[drag_idx] != new_shape
                        && !self.admit_book_append_followup_mutation()
                    {
                        return true;
                    }
                    self.update_conceal_shape(drag_idx, new_shape);
                }
            }
            if primary_released {
                self.conceal_drag = None;
            }
            return true;
        }
        // ② 新規 primary_pressed で、選択中 shape の handle (Body 以外) なら drag 開始
        if !primary_pressed {
            return false;
        }
        let Some(sel) = self.conceal_selected_shape else {
            return false;
        };
        let Some(screen) = pointer_pos else {
            return false;
        };
        let Some((scale, _img_rect)) = self.conceal_image_layout(transform) else {
            return false;
        };
        let Some(img_pos) = self.conceal_screen_to_image(screen, transform, false) else {
            return false;
        };
        let Some(shape) = self.conceal_shapes.get(sel).copied() else {
            return false;
        };
        let layout = vector_edit::compute_handle_layout(&shape, scale);
        let Some(target) = vector_edit::hit_test(&layout, img_pos, scale) else {
            return false;
        };
        // 選択中 shape の **Body** クリックは描画モード時のみ Pan ドラッグとして
        // 消費する。**消去モード (F)** では fallthrough して新規消去 shape の
        // 作成へ流す (Codex P2 R4 #2、消しゴム側と同じ条件)。
        //
        // ⚠ 非選択 shape の Body クリックはここに来ない (= layout は選択中 shape
        // 限定で計算しているため)。
        if matches!(target, vector_edit::HoverTarget::Body) && !self.conceal_paint_mode {
            return false;
        }
        self.push_conceal_undo();
        self.conceal_drag = Some(vector_edit::begin_drag(target, sel, shape, img_pos));
        true
    }

    fn handle_select_tool(
        &mut self,
        primary_pressed: bool,
        primary_released: bool,
        pointer_pos: Option<egui::Pos2>,
        transform: &DisplayedImageTransform,
        modifiers: egui::Modifiers,
    ) {
        let Some(screen) = pointer_pos else {
            // ポインタが取れない瞬間に release が来た場合、drag は次フレームに持ち越して
            // しまうので、ここで明示的に drag だけ片付ける (P2 #6 補強)。
            if primary_released && self.conceal_drag.is_some() {
                self.conceal_drag = None;
            }
            return;
        };
        let Some((scale, _img_rect)) = self.conceal_image_layout(transform) else {
            return;
        };
        let Some(img_pos) = self.conceal_screen_to_image(screen, transform, false) else {
            return;
        };

        if primary_pressed {
            if let Some((idx, target)) = self.hit_test_conceal(img_pos, scale) {
                self.push_conceal_undo();
                self.conceal_selected_shape = Some(idx);
                let base = self.conceal_shapes[idx];
                self.conceal_drag = Some(vector_edit::begin_drag(target, idx, base, img_pos));
            } else if self.conceal_selected_shape.is_some() {
                self.conceal_selected_shape = None;
                self.conceal_drag = None;
            }
        }

        if let Some(drag) = self.conceal_drag {
            let new_shape = vector_edit::apply_drag_with_minimum(
                &drag,
                img_pos,
                &modifiers,
                self.conceal_tool_mean_ratio(),
            );
            if drag.idx() < self.conceal_shapes.len() {
                if self.conceal_shapes[drag.idx()] != new_shape
                    && !self.admit_book_append_followup_mutation()
                {
                    return;
                }
                // ドラッグ中も変更範囲の重ね表示とプレビュー合成を更新する。
                self.update_conceal_shape(drag.idx(), new_shape);
            }
            if primary_released {
                self.conceal_drag = None;
            }
        }
    }

    fn handle_brush_tool(
        &mut self,
        primary_down: bool,
        primary_released: bool,
        pointer_pos: Option<egui::Pos2>,
        paint: bool,
        transform: &DisplayedImageTransform,
    ) {
        if primary_down {
            if let Some(pos) = pointer_pos {
                if let Some(img_pos) = self.conceal_screen_to_image(pos, transform, false) {
                    if self.conceal_last_paint_pos.is_none() {
                        self.push_conceal_undo();
                    }
                    let prev = self
                        .conceal_last_paint_pos
                        .and_then(|p| self.conceal_screen_to_image(p, transform, false))
                        .unwrap_or(img_pos);
                    self.paint_brush_line_conceal(prev, img_pos, paint);
                }
                self.conceal_last_paint_pos = Some(pos);
            }
        }
        if primary_released {
            self.conceal_last_paint_pos = None;
        }
    }

    fn handle_lasso_tool(
        &mut self,
        primary_down: bool,
        primary_released: bool,
        pointer_pos: Option<egui::Pos2>,
        paint: bool,
        transform: &DisplayedImageTransform,
    ) {
        if primary_down {
            if let Some(pos) = pointer_pos {
                if let Some(img_pos) = self.conceal_screen_to_image(pos, transform, false) {
                    // サンプリング間引き (~2px 離れたら追加)
                    let ratio = self.conceal_tool_mean_ratio();
                    let changed = crate::manual_mask_tools::push_freehand_point_scaled(
                        &mut self.conceal_lasso_points,
                        img_pos,
                        ratio,
                    );
                    if changed {
                        self.invalidate_book_append_undo();
                    }
                }
            }
        }
        if primary_released {
            if self.conceal_lasso_points.len() >= 3 {
                self.push_conceal_undo();
                let pts: Vec<(f32, f32)> = self.conceal_lasso_points.drain(..).collect();
                self.paint_polygon_conceal(&pts, paint);
            } else {
                self.conceal_lasso_points.clear();
            }
        }
    }

    fn handle_polygon_tool(
        &mut self,
        primary_pressed: bool,
        secondary_pressed: bool,
        pointer_pos: Option<egui::Pos2>,
        paint: bool,
        transform: &DisplayedImageTransform,
    ) {
        if secondary_pressed {
            if let Some(pts) =
                crate::manual_mask_tools::take_completed_polygon(&mut self.conceal_lasso_points)
            {
                self.push_conceal_undo();
                self.paint_polygon_conceal(&pts, paint);
                self.show_feedback_toast("[多角形を確定]".to_string());
            }
            return;
        }
        if !primary_pressed {
            return;
        }
        let Some(screen) = pointer_pos else {
            return;
        };
        let Some((scale, _img_rect)) = self.conceal_image_layout(transform) else {
            return;
        };
        let Some(img_pos) = self.conceal_screen_to_image(screen, transform, false) else {
            return;
        };
        if crate::manual_mask_tools::should_close_polygon(
            &self.conceal_lasso_points,
            img_pos,
            scale,
        ) {
            if let Some(pts) =
                crate::manual_mask_tools::take_completed_polygon(&mut self.conceal_lasso_points)
            {
                self.push_conceal_undo();
                self.paint_polygon_conceal(&pts, paint);
                self.show_feedback_toast("[多角形を確定]".to_string());
            }
        } else {
            let changed = crate::manual_mask_tools::push_polygon_vertex(
                &mut self.conceal_lasso_points,
                img_pos,
                scale,
            );
            if changed {
                self.invalidate_book_append_undo();
            }
        }
    }

    /// 直線 / 縦線 / 横線ツール共通。Line は始点 → 終点をそのまま、
    /// VertLine / HorizLine は始点 → 終点の bbox から軸並行な線を作る。
    fn handle_line_tool(
        &mut self,
        primary_down: bool,
        primary_released: bool,
        pointer_pos: Option<egui::Pos2>,
        paint: bool,
        transform: &DisplayedImageTransform,
    ) {
        if primary_down {
            if let Some(pos) = pointer_pos {
                if let Some(img_pos) = self.conceal_screen_to_image(pos, transform, false) {
                    if self.conceal_line_start.is_none() || self.conceal_line_end != Some(img_pos) {
                        if !self.admit_book_append_followup_mutation() {
                            return;
                        }
                    }
                    if self.conceal_line_start.is_none() {
                        self.conceal_line_start = Some(img_pos);
                    }
                    self.conceal_line_end = Some(img_pos);
                }
            }
        }
        if primary_released {
            if let (Some(start), Some(end)) = (self.conceal_line_start, self.conceal_line_end)
                && (self.conceal_tool != ConcealTool::Line || start != end)
            {
                let [w, h] = self.conceal_mask_size;
                self.push_conceal_undo();
                let shape = match self.conceal_tool {
                    ConcealTool::Line => Shape::Line {
                        op: ShapeOp::Add,
                        kind: LineKind::Diagonal,
                        p0: start,
                        p1: end,
                        thickness: self.conceal_new_line_thickness(start, end, paint),
                    },
                    ConcealTool::VertLine => {
                        let lx = start.0.min(end.0);
                        let rx = start.0.max(end.0);
                        let cx = (lx + rx) * 0.5;
                        let thick = (rx - lx).max(self.conceal_new_line_thickness(
                            (cx, 0.0),
                            (cx, h as f32),
                            paint,
                        ));
                        Shape::Line {
                            op: ShapeOp::Add,
                            kind: LineKind::Vertical,
                            p0: (cx, 0.0),
                            p1: (cx, h as f32),
                            thickness: thick,
                        }
                    }
                    ConcealTool::HorizLine => {
                        let ty = start.1.min(end.1);
                        let by = start.1.max(end.1);
                        let cy = (ty + by) * 0.5;
                        let thick = (by - ty).max(self.conceal_new_line_thickness(
                            (0.0, cy),
                            (w as f32, cy),
                            paint,
                        ));
                        Shape::Line {
                            op: ShapeOp::Add,
                            kind: LineKind::Horizontal,
                            p0: (0.0, cy),
                            p1: (w as f32, cy),
                            thickness: thick,
                        }
                    }
                    _ => unreachable!(),
                };
                self.commit_conceal_shape(shape, paint);
            }
            self.conceal_line_start = None;
            self.conceal_line_end = None;
        }
    }

    /// 矩形 / 楕円ツール: 始点 → 終点の bbox で Shape::Rect / Shape::Ellipse を作る。
    fn handle_rect_ellipse_tool(
        &mut self,
        primary_down: bool,
        primary_released: bool,
        pointer_pos: Option<egui::Pos2>,
        paint: bool,
        transform: &DisplayedImageTransform,
    ) {
        if primary_down {
            if let Some(pos) = pointer_pos {
                if let Some(img_pos) = self.conceal_screen_to_image(pos, transform, false) {
                    if self.conceal_shape_drag_start.is_none()
                        || self.conceal_shape_drag_end != Some(img_pos)
                    {
                        if !self.admit_book_append_followup_mutation() {
                            return;
                        }
                    }
                    if self.conceal_shape_drag_start.is_none() {
                        self.conceal_shape_drag_start = Some(img_pos);
                    }
                    self.conceal_shape_drag_end = Some(img_pos);
                }
            }
        }
        if primary_released {
            if let (Some(start), Some(end)) =
                (self.conceal_shape_drag_start, self.conceal_shape_drag_end)
            {
                let dx = end.0 - start.0;
                let dy = end.1 - start.1;
                let min = self.conceal_tool_mean_ratio();
                if dx.abs() > min && dy.abs() > min {
                    self.push_conceal_undo();
                    let cx = (start.0 + end.0) * 0.5;
                    let cy = (start.1 + end.1) * 0.5;
                    let hw = dx.abs() * 0.5;
                    let hh = dy.abs() * 0.5;
                    let shape = match self.conceal_tool {
                        ConcealTool::Rect => Shape::Rect {
                            op: ShapeOp::Add,
                            center: (cx, cy),
                            half_w: hw,
                            half_h: hh,
                            rotation_rad: 0.0,
                        },
                        ConcealTool::Ellipse => Shape::Ellipse {
                            op: ShapeOp::Add,
                            center: (cx, cy),
                            rx: hw,
                            ry: hh,
                            rotation_rad: 0.0,
                        },
                        _ => unreachable!(),
                    };
                    self.commit_conceal_shape(shape, paint);
                }
            }
            self.conceal_shape_drag_start = None;
            self.conceal_shape_drag_end = None;
        }
    }

    /// 描画モードなら Add Shape、消去モードなら Subtract Shape を追加する。
    ///
    /// ビットマップマスクを下地にし、その上に Shape を作成順で重ねる。
    /// 消去モードの矩形/楕円/線は既存 Shape を丸ごと削除せず、上から削る
    /// ベクターオブジェクトとして残る。
    fn commit_conceal_shape(&mut self, shape: Shape, paint: bool) {
        if !self.admit_book_append_followup_mutation() {
            return;
        }
        let op = if paint {
            ShapeOp::Add
        } else {
            ShapeOp::Subtract
        };
        self.conceal_shapes.push(shape.with_op(op));
        crate::log!(
            "conceal: shape commit tool={:?} op={op:?} mask={}x{} shapes={}",
            self.conceal_tool,
            self.conceal_mask_size[0],
            self.conceal_mask_size[1],
            self.conceal_shapes.len(),
        );
        // 新規 shape を自動選択 (実機 FB)。コミット直後にハンドルが描画される
        // ので、ユーザーは [S] で選択ツールへ切替→ハンドル操作で太さ/サイズを
        // 微調整できる (= 「線幅をパネルで設定 → 引いた線にハンドルで調整」
        // ワークフロー)。
        self.conceal_selected_shape = Some(self.conceal_shapes.len() - 1);
        self.mark_conceal_mask_texture_dirty(None);
        // 新規 shape / shape 削除は conceal_cache の composite 内容を変えるので、
        // 現在編集中の idx 分だけ cache を破棄して次回 preview / 隠蔽合成時に
        // 再計算させる (実機 FB: 矩形/楕円描画後にプレビューしてもモザイクが
        // 反映されず、再エントリして初めて反映された問題への対応)。
        // `bump_conceal_generation` だと全 idx の cache を stale 化してしまい
        // 他ページの composite も無駄に再計算するので、idx-specific な
        // `clear_conceal_caches` を使う。
        if let Some(fs_idx) = self.fullscreen_idx {
            self.clear_conceal_caches(fs_idx);
        }
    }

    // ── 描画 ──────────────────────────────────────────────────────

    /// パネルより先に解決される画像パイプラインへ、現在フレームの目アイコン押下を反映する。
    ///
    /// 従来は `draw_conceal_overlay` の末尾でだけ preview 状態を更新していたため、短い
    /// クリックではパイプラインが設定変更後の世代を解決する前にボタンが離され得た。
    /// 前フレームの安定したボタン矩形を使って先に状態を確定し、描画順依存をなくす。
    pub(crate) fn sync_conceal_preview_before_pipeline(
        &mut self,
        ctx: &egui::Context,
        viewport_id: egui::ViewportId,
    ) {
        let (pointer_pos, primary_down) = conceal_preview_pointer_state(ctx, viewport_id);
        // This pipeline read precedes the target viewport's per-pass input capture. A held
        // press already has its canonical owner from the previous pass; do not reinterpret
        // that overflow press as an eye-button hold after entering conceal mode by key.
        let primary_down = primary_down && !self.fs_front_pointer.owns_primary_in(viewport_id);
        // An editing drag keeps its owner while crossing the panel. Do not let the
        // geometric eye pre-read turn that stream into preview suppression.
        let continuing_hold = self.conceal_preview_active
            && !ctx.input_for(viewport_id, |input| input.pointer.primary_pressed());
        let pointer_active = !self.conceal_pointer_operation_in_progress()
            && if self.conceal_input_blocked() {
                // A Response accepted before disabling the panel owns this hold
                // until release, including movement outside the eye rectangle.
                continuing_hold && primary_down
            } else {
                conceal_preview_pointer_active(
                    self.conceal_mode,
                    self.conceal_preview_button_rect,
                    pointer_pos,
                    primary_down,
                )
            };
        // キー受付は所有 viewport の canvas が担当する。ROOT の入力で読み直さず、
        // 前 pass で受付済みの保持を目ボタンと合成して pipeline の前に確定する。
        self.conceal_preview_active =
            self.conceal_mode && self.conceal_preview_hold.active(pointer_active);
        #[cfg(test)]
        ctx.data_mut(|data| {
            data.insert_temp(
                egui::Id::unique("conceal_pipeline_preview_test_active"),
                self.conceal_preview_active,
            )
        });
    }

    /// マスクオーバーレイ + ハンドル + ツールプレビュー + パネルを描画する。
    pub(crate) fn draw_conceal_overlay(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        transform: &DisplayedImageTransform,
    ) {
        let full_rect = transform.viewport_rect;
        // マスクオーバーレイ (紫半透明)。プレビュー押下中はマスクを隠して
        // 「合成後の結果」だけが見えるようにする (= ユーザー要望: プレビューでは
        // マスク表示オフ)。
        if !self.conceal_preview_active {
            self.ensure_conceal_mask_texture(ctx);
            if let Some(ref tex) = self.conceal_mask_texture {
                if let Some((_total_scale, _img_rect)) = self.conceal_image_layout(transform) {
                    let painter = ui.painter().with_clip_rect(full_rect);
                    transform.paint_texture(&painter, tex.id(), egui::Color32::WHITE);
                }
            }
        }
        self.draw_bucket_region_flash(ui, ctx, transform);

        // ツールプレビュー (ドラッグ中)
        self.draw_conceal_tool_preview(ui, transform);

        // 選択ツール中は、最終マスクでは透明になる削除オブジェクトも編集対象として
        // 見えるように全ベクタのアウトラインを表示する。
        self.draw_conceal_shape_outlines(ui, transform);

        // カーソルを Crosshair に。`draw_selected_handles` 内でハンドル上にホバー時のみ
        // 専用カーソル (Resize* / PointingHand) へ上書きする。順序を逆にしないこと
        // (Codex P2 #5: 旧版は Crosshair が後勝ちでハンドルカーソルが見えなかった)。
        ctx.output_mut(|o| o.cursor_icon = egui::CursorIcon::Crosshair);

        // 筆ツール中はブラシ範囲の点線サークル (消しゴムと同じ表示)
        self.draw_conceal_brush_cursor(ui, ctx, transform);

        // 選択中の shape のハンドル
        self.draw_selected_handles(ui, ctx, transform);

        // パネル
        self.draw_conceal_panel(ctx, full_rect);
    }

    /// 筆ツールのブラシ範囲サークル。消しゴムの `draw_brush_cursor` と同型
    /// (`conceal_brush_radius` は画像ピクセル単位なので表示倍率を掛けて screen 半径にする)。
    fn draw_conceal_brush_cursor(
        &self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        transform: &DisplayedImageTransform,
    ) {
        if self.conceal_tool != ConcealTool::Brush {
            return;
        }
        if let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) {
            if transform.contains_screen(pos) {
                let [rx, ry] = self.conceal_brush_radii();
                let [w, h] = self.conceal_mask_size;
                if w == 0 || h == 0 {
                    return;
                }
                let center = transform.screen_to_source_normalized(pos);
                let point = |angle: f32| {
                    transform.source_normalized_to_screen(egui::pos2(
                        center.x + rx * angle.cos() / w as f32,
                        center.y + ry * angle.sin() / h as f32,
                    ))
                };
                let screen_rx = pos.distance(point(0.0));
                let screen_ry = pos.distance(point(std::f32::consts::FRAC_PI_2));
                let radius = (screen_rx + screen_ry) * 0.5;
                if (screen_rx - screen_ry).abs() < 0.001 || radius < 1.5 {
                    crate::ui_erase::draw_dashed_circle(ui.painter(), pos, radius);
                    return;
                }
                let n = ((std::f32::consts::TAU * radius / 8.0).round() as usize)
                    .clamp(32, 128)
                    .div_ceil(2)
                    * 2;
                let painter = ui.painter();
                let step = std::f32::consts::TAU / n as f32;
                for segment in 0..n {
                    let points = [
                        point(segment as f32 * step),
                        point((segment + 1) as f32 * step),
                    ];
                    painter.line_segment(points, egui::Stroke::new(2.5, egui::Color32::BLACK));
                    if segment % 2 == 0 {
                        painter.line_segment(points, egui::Stroke::new(1.5, egui::Color32::WHITE));
                    }
                }
            }
        }
    }

    fn draw_conceal_tool_preview(&self, ui: &mut egui::Ui, transform: &DisplayedImageTransform) {
        let painter = ui.painter().with_clip_rect(transform.viewport_rect);
        let preview_color = egui::Color32::from_rgba_unmultiplied(
            MASK_OVERLAY_R,
            MASK_OVERLAY_G,
            MASK_OVERLAY_B,
            200,
        );
        let stroke = egui::Stroke::new(1.5, preview_color);

        // Lasso / Polygon 多角形ライン
        if self.conceal_lasso_points.len() >= 2 {
            let pts: Vec<egui::Pos2> = self
                .conceal_lasso_points
                .iter()
                .map(|&p| self.conceal_image_to_screen(p, transform))
                .collect();
            painter.add(egui::Shape::line(pts.clone(), stroke));
            if matches!(self.conceal_tool, ConcealTool::Lasso | ConcealTool::Polygon) {
                painter.line_segment(
                    [*pts.last().unwrap(), pts[0]],
                    egui::Stroke::new(
                        1.0,
                        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 100),
                    ),
                );
            }
            if self.conceal_tool == ConcealTool::Polygon {
                for (idx, p) in pts.into_iter().enumerate() {
                    let fill = if idx == 0 {
                        egui::Color32::from_rgb(255, 245, 120)
                    } else {
                        preview_color
                    };
                    painter.circle_filled(p, 4.0, fill);
                    painter.circle_stroke(p, 4.0, egui::Stroke::new(1.0, egui::Color32::BLACK));
                }
            }
        } else if self.conceal_tool == ConcealTool::Polygon && self.conceal_lasso_points.len() == 1
        {
            let p = self.conceal_image_to_screen(self.conceal_lasso_points[0], transform);
            painter.circle_filled(p, 4.0, egui::Color32::from_rgb(255, 245, 120));
            painter.circle_stroke(p, 4.0, egui::Stroke::new(1.0, egui::Color32::BLACK));
        }
        // Line / VertLine / HorizLine プレビュー
        if let (Some(start), Some(end)) = (self.conceal_line_start, self.conceal_line_end) {
            let [w, h] = self.conceal_mask_size;
            let (p0, p1) = match self.conceal_tool {
                ConcealTool::VertLine => {
                    let lx = start.0.min(end.0);
                    let rx = start.0.max(end.0);
                    let cx = (lx + rx) * 0.5;
                    ((cx, 0.0), (cx, h as f32))
                }
                ConcealTool::HorizLine => {
                    let ty = start.1.min(end.1);
                    let by = start.1.max(end.1);
                    let cy = (ty + by) * 0.5;
                    ((0.0, cy), (w as f32, cy))
                }
                _ => (start, end),
            };
            let s0 = self.conceal_image_to_screen(p0, transform);
            let s1 = self.conceal_image_to_screen(p1, transform);
            painter.line_segment([s0, s1], stroke);
        }
        // Rect / Ellipse プレビュー
        if let (Some(start), Some(end)) =
            (self.conceal_shape_drag_start, self.conceal_shape_drag_end)
        {
            match self.conceal_tool {
                ConcealTool::Rect => {
                    let pts = vec![
                        self.conceal_image_to_screen(start, transform),
                        self.conceal_image_to_screen((end.0, start.1), transform),
                        self.conceal_image_to_screen(end, transform),
                        self.conceal_image_to_screen((start.0, end.1), transform),
                        self.conceal_image_to_screen(start, transform),
                    ];
                    painter.add(egui::Shape::line(pts, stroke));
                }
                ConcealTool::Ellipse => {
                    // egui に楕円 stroke が無いので円周点列で代用
                    let center = ((start.0 + end.0) * 0.5, (start.1 + end.1) * 0.5);
                    let r = ((end.0 - start.0).abs() * 0.5, (end.1 - start.1).abs() * 0.5);
                    const N: usize = 36;
                    let mut pts = Vec::with_capacity(N + 1);
                    for i in 0..=N {
                        let theta = i as f32 * std::f32::consts::TAU / N as f32;
                        pts.push(self.conceal_image_to_screen(
                            (center.0 + r.0 * theta.cos(), center.1 + r.1 * theta.sin()),
                            transform,
                        ));
                    }
                    painter.add(egui::Shape::line(pts, stroke));
                }
                _ => {}
            }
        }
    }

    /// 選択ツール中、全ベクタオブジェクトの存在を示す編集用アウトラインを描く。
    ///
    /// `Subtract` Shape は合成済みのマスク上では透明になるため、選択・編集のための
    /// 補助表示として add/subtract を色分けした枠を別レイヤーに描く。
    fn draw_conceal_shape_outlines(&self, ui: &mut egui::Ui, transform: &DisplayedImageTransform) {
        if self.conceal_preview_active
            || self.conceal_tool != ConcealTool::Select
            || self.conceal_shapes.is_empty()
        {
            return;
        }
        let Some((scale, _img_rect)) = self.conceal_image_layout(transform) else {
            return;
        };

        let painter = ui.painter().with_clip_rect(transform.viewport_rect);
        let to_screen = |p: (f32, f32)| self.conceal_image_to_screen(p, transform);
        for (idx, shape) in self.conceal_shapes.iter().enumerate() {
            if Some(idx) == self.conceal_selected_shape {
                continue;
            }
            let layout = vector_edit::compute_handle_layout(shape, scale);
            vector_edit::draw_shape_outline(&painter, &layout, shape.op(), &to_screen);
        }
    }

    fn draw_selected_handles(
        &self,
        ui: &mut egui::Ui,
        _ctx: &egui::Context,
        transform: &DisplayedImageTransform,
    ) {
        let Some(sel) = self.conceal_selected_shape else {
            return;
        };
        let Some(shape) = self.conceal_shapes.get(sel) else {
            return;
        };
        let Some((scale, _img_rect)) = self.conceal_image_layout(transform) else {
            return;
        };
        let layout = vector_edit::compute_handle_layout(shape, scale);
        let painter = ui.painter().with_clip_rect(transform.viewport_rect);

        // ホバー判定はカーソル位置を画像座標に変換してから
        let hovered = ui.ctx().input(|i| i.pointer.hover_pos()).and_then(|p| {
            let img_pos = self.conceal_screen_to_image(p, transform, false)?;
            vector_edit::hit_test(&layout, img_pos, scale)
        });

        // カーソル変更 (本体ヒット以外で意味あり)
        if let Some(h) = hovered {
            if !matches!(h, vector_edit::HoverTarget::Body) {
                ui.ctx()
                    .set_cursor_icon(vector_edit::cursor_icon_for(h, shape));
            }
        }

        let to_screen = |p: (f32, f32)| self.conceal_image_to_screen(p, transform);
        vector_edit::draw_handles(&painter, &layout, true, hovered, &to_screen);
    }

    // ── ツールパネル ──────────────────────────────────────────────

    /// ツールパネルの矩形を返す。
    pub(crate) fn conceal_panel_rect(&self, full_rect: egui::Rect) -> egui::Rect {
        let panel_pos = egui::pos2(
            full_rect.min.x + PANEL_MARGIN_X,
            full_rect.min.y + PANEL_MARGIN_Y,
        );
        // 可視パネルはウィンドウ下端近くまで伸びるため、入力抑制領域も同じ高さに
        // 揃える。固定見積もりにすると、パネル下半分のクリックがキャンバス操作へ
        // 抜けてしまう。
        let h = conceal_panel_outer_height(full_rect, panel_pos);
        egui::Rect::from_min_size(panel_pos, egui::vec2(PANEL_W, h))
    }

    /// 隠蔽加工モードの左パネル。Phase 2 では 8 ツール + 描画/消去 + サイズスライダを描く。
    pub(crate) fn draw_conceal_panel(&mut self, ctx: &egui::Context, full_rect: egui::Rect) {
        if !self.conceal_mode {
            return;
        }
        // 描画後に reset_conceal_mode を発火するフラグ (closure 内で直接 reset すると
        // モード state が描画中に変わって widget の借用問題が起こりうる)。
        let mut should_close_after_draw = false;
        let mut switch_to: Option<usize> = None;
        let panel_pos = egui::pos2(
            full_rect.min.x + PANEL_MARGIN_X,
            full_rect.min.y + PANEL_MARGIN_Y,
        );

        // クリック吸収用に generous な sink rect を Frame::popup より先に登録する。
        // egui の hit test ルール「同じ rect の Response は後勝ち」のもと:
        // - widget の click は widget 側 (= 後登録) で勝ち取る
        // - widget 外 (パネル内の隙間 + sink rect が visible Frame より少しはみ出す
        //   部分) は sink が吸収
        //
        // 旧実装の固定 1000px sink は 1440p/4K/縦長環境でパネル下端まで届かない
        // ことがあるため、可視パネルと同じ高さから動的に作る。
        let panel_h = conceal_panel_outer_height(full_rect, panel_pos);
        let sink_rect =
            egui::Rect::from_min_size(panel_pos, egui::vec2(PANEL_W + 4.0, panel_h + 8.0));

        let cvd_panel = egui::Area::new(egui::Id::unique("conceal_panel"))
            .fixed_pos(panel_pos)
            .order(egui::Order::Foreground)
            .interactable(true)
            .show(ctx, |ui| {
                crate::cvd_sim::mark_indicator_surface(ctx, ui.layer_id());
                if self.conceal_input_blocked() { ui.disable(); }
                #[cfg(test)]
                ctx.data_mut(|data| data.insert_temp(egui::Id::unique("mask_detect_conceal_panel_enabled"), ui.is_enabled()));
                // 1. sink を widget より前に登録 (egui の hit test 後勝ちルール対策)
                ui.interact(
                    sink_rect,
                    egui::Id::unique("conceal_panel_click_sink"),
                    egui::Sense::click_and_drag(),
                );
                // 2. Frame::popup で背景 + 内容を描く (auto-size、clipping なし)
                egui::Frame::popup(ui.style())
                    .fill(egui::Color32::from_rgba_unmultiplied(20, 20, 20, 230))
                    .stroke(egui::Stroke::new(
                        1.0,
                        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 40),
                    ))
                    .corner_radius(6.0)
                    .show(ui, |ui| {
                        // 幅キャップ (= 内容が広い widget で auto-size 拡大しないように)。
                        ui.set_min_width(PANEL_W);
                        ui.set_max_width(PANEL_W);
                        // ⚠ 重要: テーマに依存せず常に DARK visuals を使う (R3 FB)。
                        crate::os_theme::apply_dark_ui(ui);

                        // ── ヘッダ (タイトル + プレビュー + 閉じる × ボタン) ──
                        // R5: ヘッダは **ScrollArea の外** に出す。旧版はスクロールバー
                        // が × ボタンに重なる + × が縦スクロールに巻き込まれる現象が
                        // あったため (実機 FB R5、消しゴム側と同じ対応)。
                        let mut preview_pressed = false;
                        let mut close_clicked = false;
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new("隠蔽加工")
                                    .size(15.0)
                                    .strong()
                                    .color(egui::Color32::WHITE),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    // 閉じる × ボタン
                                    let (close_rect, close_resp) = ui.allocate_exact_size(
                                        egui::vec2(26.0, 22.0),
                                        egui::Sense::click(),
                                    );
                                    let close_bg = if close_resp.hovered() {
                                        egui::Color32::from_rgba_unmultiplied(220, 80, 80, 200)
                                    } else {
                                        egui::Color32::from_rgba_unmultiplied(80, 80, 80, 120)
                                    };
                                    ui.painter().rect_filled(close_rect, 4.0, close_bg);
                                    crate::ui_fullscreen::draw_icons::draw_close_icon(
                                        ui.painter(),
                                        close_rect.center(),
                                        8.0,
                                    );
                                    if close_resp.clicked() {
                                        close_clicked = true;
                                    }
                                    close_resp.on_hover_text(self.keymap.ui_chord_label(crate::keymap::KeyAction::ConcealExit).map(|key| format!("閉じる (Esc / {key})")).unwrap_or_else(|| "閉じる (Esc)".to_owned()));
                                    ui.add_space(2.0);
                                    // プレビュー 目アイコン (= while held)
                                    let (eye_rect, eye_resp) = ui.allocate_exact_size(
                                        egui::vec2(26.0, 22.0),
                                        egui::Sense::click_and_drag(),
                                    );
                                    self.conceal_preview_button_rect = Some(eye_rect);
                                    let eye_bg = if eye_resp.is_pointer_button_down_on() {
                                        // 押下中 = アクセント青
                                        egui::Color32::from_rgb(60, 120, 200)
                                    } else if eye_resp.hovered() {
                                        egui::Color32::from_rgba_unmultiplied(100, 100, 100, 220)
                                    } else {
                                        egui::Color32::from_rgba_unmultiplied(80, 80, 80, 120)
                                    };
                                    ui.painter().rect_filled(eye_rect, 4.0, eye_bg);
                                    crate::ui_fullscreen::draw_icons::draw_eye_icon(
                                        ui.painter(),
                                        eye_rect.center(),
                                        8.0,
                                    );
                                    if eye_resp.is_pointer_button_down_on() {
                                        preview_pressed = true;
                                    }
                                    eye_resp.on_hover_text(self.keymap.chord_list_bracket_label(
                                        "押している間: モザイク反映後の最終結果プレビュー",
                                        KeyAction::ConcealPreviewHold,
                                    ));
                                },
                            );
                        });
                        let drawing_in_progress = self.conceal_drawing_in_progress();
                        // Disabled Responses cannot retain pointer-down ownership. The
                        // pipeline pre-read already admitted only an existing hold.
                        if self.conceal_input_blocked() {
                            preview_pressed = self.conceal_preview_active
                                && ctx.input(|input| input.pointer.primary_down());
                        }
                        self.conceal_preview_active = self.conceal_preview_hold.merge(
                            preview_pressed,
                            self.conceal_preview_active,
                            drawing_in_progress,
                        );
                        if close_clicked {
                            should_close_after_draw = true;
                        }
                        ui.label(
                            egui::RichText::new(format!(
                                "処理: {}",
                                self.settings.conceal_type.label()
                            ))
                            .color(egui::Color32::from_gray(200)),
                        );
                        ui.separator();

                        // ── 残りを ScrollArea で囲む ──
                        // R5+: ScrollArea は親 UI の available_rect を上限にするため、
                        // `max_height` だけでは Area + Frame::popup 内で content 高に
                        // 縮むことがある。先に親領域を明示確保してから、その中で
                        // ScrollArea を下端近くまで伸ばす。
                        let body_height =
                            (full_rect.max.y - ui.cursor().top() - PANEL_BOTTOM_MARGIN)
                                .max(PANEL_MIN_BODY_H);
                        ui.allocate_ui_with_layout(
                            egui::vec2(PANEL_W, body_height),
                            egui::Layout::top_down(egui::Align::LEFT),
                            |ui| {
                                ui.set_min_width(PANEL_W);
                                ui.set_max_width(PANEL_W);
                                ui.set_min_height(body_height);
                                egui::ScrollArea::vertical().scroll_source(egui::scroll_area::ScrollSource { drag: egui::scroll_area::DragScroll::Always, ..Default::default() })
                                    .max_height(body_height)
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        let btn_w = ((PANEL_W - 16.0 - 4.0) / 2.0).max(60.0);
                                        let btn_size = egui::vec2(btn_w, 24.0);

                                        // 見開きペアの左/右切替 (見開きから入った場合のみ)。
                                        if let Some((left_idx, right_idx)) =
                                            self.conceal_spread_ctx.map(|c| c.pair)
                                        {
                                            let pages =
                                                [("左ページ", left_idx), ("右ページ", right_idx)];
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 4.0;
                                                for &(label, target_idx) in pages.iter() {
                                                    let is_active =
                                                        self.fullscreen_idx == Some(target_idx);
                                                    if ui.add_enabled_ui(self.raw_edit_target_gate(target_idx), |ui| panel_toggle_button(
                                                        ui,
                                                        label,
                                                        is_active,
                                                        Some(btn_size),
                                                        None,
                                                    )).inner
                                                    .clicked()
                                                        && !is_active
                                                    {
                                                        switch_to = Some(target_idx);
                                                    }
                                                }
                                            });
                                            ui.separator();
                                        }

                                        // 描画 / 消去 (active=赤/青、inactive=暗灰、hover=やや明灰)
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 4.0;
                                            if panel_toggle_button(
                                                ui,
                                                self.keymap.compact_action_label(
                                                    "描画",
                                                    KeyAction::ConcealPaintMode,
                                                ),
                                                self.conceal_paint_mode,
                                                Some(btn_size),
                                                Some(PanelToggleColors::paint_red()),
                                            )
                                            .clicked()
                                            {
                                                self.conceal_paint_mode = true;
                                            }
                                            if panel_toggle_button(
                                                ui,
                                                self.keymap.compact_action_label(
                                                    "消去",
                                                    KeyAction::ConcealEraseMode,
                                                ),
                                                !self.conceal_paint_mode,
                                                Some(btn_size),
                                                Some(PanelToggleColors::erase_blue()),
                                            )
                                            .clicked()
                                            {
                                                self.conceal_paint_mode = false;
                                            }
                                        });
                                        ui.separator();

                                        let detect = ui.add_enabled(self.mask_detect_available(crate::app::MaskDetectTool::Conceal), egui::Button::new("自動検出…"));
                                        #[cfg(test)]
                                        {
                                            let test_response = (detect.id, detect.rect, detect.clicked());
                                            ctx.data_mut(|data| data.insert_temp(egui::Id::unique("mask_detect_conceal_start_rect"), test_response));
                                        }
                                        if detect.clicked() {
                                            self.open_mask_detect_dialog(crate::app::MaskDetectTool::Conceal);
                                        }
                                        // ツールパレット。筆/囲みはビットマップ下地、線/矩形/楕円は
                                        // その上に作成順で重なるオブジェクト。消去モードの
                                        // オブジェクトは Subtract Shape として残る。
                                        ui.label(
                                            egui::RichText::new("ビットマップ:")
                                                .color(egui::Color32::from_gray(200)),
                                        );
                                        let mut tool = self.conceal_tool;
                                        let bitmap_rows: &[&[(ConcealTool, &str)]] = &[
                                            &[
                                                (ConcealTool::Brush, "筆"),
                                                (ConcealTool::Bucket, "バケツ"),
                                            ],
                                            &[
                                                (ConcealTool::Lasso, "囲み"),
                                                (ConcealTool::Polygon, "多角形"),
                                            ],
                                        ];
                                        for row in bitmap_rows {
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 4.0;
                                                for &(kind, base_label) in *row {
                                                    let label =
                                                        self.conceal_tool_label(base_label, kind);
                                                    let response = panel_toggle_button(
                                                        ui,
                                                        label.as_str(),
                                                        tool == kind,
                                                        Some(btn_size),
                                                        None,
                                                    );
                                                    #[cfg(test)]
                                                    if kind == ConcealTool::Brush {
                                                        // Response::clicked may lock its Context; snapshot before data_mut.
                                                        let test_response = (response.id, response.rect, response.clicked());
                                                        ctx.data_mut(|data| data.insert_temp(egui::Id::unique("mask_detect_conceal_brush_rect"), test_response));
                                                    }
                                                    if response.clicked()
                                                    {
                                                        tool = kind;
                                                    }
                                                }
                                            });
                                        }
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 4.0;
                                            if ui
                                                .add_sized(btn_size, egui::Button::new("1px拡張"))
                                                .clicked()
                                            {
                                                self.apply_conceal_bitmap_morph_1px(true);
                                            }
                                            if ui
                                                .add_sized(btn_size, egui::Button::new("1px縮小"))
                                                .clicked()
                                            {
                                                self.apply_conceal_bitmap_morph_1px(false);
                                            }
                                        });
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(
                                                    "ビットマップ本体のみ。オブジェクトには影響しません。",
                                                )
                                                .size(10.0)
                                                .color(egui::Color32::from_gray(150)),
                                            )
                                            .wrap(),
                                        );
                                        ui.label(
                                            egui::RichText::new("オブジェクト:")
                                                .color(egui::Color32::from_gray(200)),
                                        );
                                        let object_rows: [[(ConcealTool, &str); 2]; 3] = [
                                            [
                                                (ConcealTool::Select, "選択"),
                                                (ConcealTool::Line, "直線"),
                                            ],
                                            [
                                                (ConcealTool::VertLine, "縦線"),
                                                (ConcealTool::HorizLine, "横線"),
                                            ],
                                            [
                                                (ConcealTool::Rect, "矩形"),
                                                (ConcealTool::Ellipse, "楕円"),
                                            ],
                                        ];
                                        for row in object_rows.iter() {
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 4.0;
                                                for &(kind, base_label) in row.iter() {
                                                    let label =
                                                        self.conceal_tool_label(base_label, kind);
                                                    let response = panel_toggle_button(
                                                        ui,
                                                        label.as_str(),
                                                        tool == kind,
                                                        Some(btn_size),
                                                        None,
                                                    );
                                                    #[cfg(test)]
                                                    if kind == ConcealTool::Select {
                                                        ctx.data_mut(|data| data.insert_temp(
                                                            egui::Id::unique("conceal_select_button_test_rect"),
                                                            response.rect,
                                                        ));
                                                    }
                                                    if response.clicked() {
                                                        tool = kind;
                                                    }
                                                }
                                            });
                                        }
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(
                                                    "オブジェクトは下地の上に作成順で反映",
                                                )
                                                .size(10.0)
                                                .color(egui::Color32::from_gray(150)),
                                            )
                                            .wrap(),
                                        );
                                        self.switch_conceal_tool(tool);

                                        // ツール固有設定。設定を持たないツールでは区切りも見出しも出さない。
                                        let settings_tool_name = match self.conceal_tool {
                                            ConcealTool::Brush => Some("筆"),
                                            ConcealTool::Bucket => Some("バケツ"),
                                            ConcealTool::Line => Some("直線"),
                                            ConcealTool::VertLine => Some("縦線"),
                                            ConcealTool::HorizLine => Some("横線"),
                                            _ => None,
                                        };
                                        crate::ui_helpers::draw_tool_settings_heading(
                                            ui,
                                            settings_tool_name,
                                            egui::Color32::from_gray(200),
                                        );

                                        // サイズスライダ (Brush は半径、Line 系は太さ)
                                        let [w, h] = self.conceal_tool_image_size();
                                        let long_edge = w.max(h).max(1) as f32;
                                        match self.conceal_tool {
                                            ConcealTool::Brush => {
                                                let mut r = self.settings.conceal_brush_radius;
                                                ui.add(
                                                    crate::ui_helpers::PanelSlider::new(
                                                        &mut r,
                                                        1.0..=long_edge / 5.0,
                                                    ).id_salt("conceal_brush_radius")
                                                    .text("ブラシ半径"),
                                                );
                                                self.settings.conceal_brush_radius = r;
                                            }
                                            ConcealTool::Bucket => {
                                                crate::ui_helpers::draw_bucket_source_controls(ui, &mut self.conceal_bucket_source, &mut self.conceal_bucket_tolerance);
                                                crate::ui_helpers::draw_bucket_region_controls(
                                                    ui,
                                                    &mut self.conceal_bucket_region,
                                                    &mut self.conceal_bucket_leak_stop,
                                                    &mut self.conceal_bucket_outset,
                                                    &mut self.conceal_bucket_gap_tolerance,
                                                );
                                                ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(
                                                            "画像をクリックしたときに1回だけ塗りつぶします。",
                                                        )
                                                        .size(10.0)
                                                        .color(egui::Color32::from_gray(150)),
                                                    )
                                                    .wrap(),
                                                );
                                            }
                                            ConcealTool::Line
                                            | ConcealTool::VertLine
                                            | ConcealTool::HorizLine => {
                                                let mut t = self.settings.conceal_line_width;
                                                ui.add(
                                                    crate::ui_helpers::PanelSlider::new(
                                                        &mut t,
                                                        1.0..=long_edge / 5.0,
                                                    ).id_salt("conceal_line_width")
                                                    .text("線幅"),
                                                );
                                                self.settings.conceal_line_width = t;
                                            }
                                            _ => {}
                                        }

                                        // ── 隠蔽タイプ + パラメータ (Phase 4) ─────────────────
                                        ui.separator();
                                        ui.label(
                                            egui::RichText::new(self.keymap.ui_action_label("処理タイプ", crate::keymap::KeyAction::ConcealTypeCycle) + ":")
                                                .color(egui::Color32::from_gray(200)),
                                        );
                                        let mut type_changed = false;
                                        let mut new_type = self.settings.conceal_type;
                                        let type_rows: [[crate::conceal::ConcealType; 2]; 2] = [
                                            [
                                                crate::conceal::ConcealType::Mosaic,
                                                crate::conceal::ConcealType::WhiteFill,
                                            ],
                                            [
                                                crate::conceal::ConcealType::BlackFill,
                                                crate::conceal::ConcealType::Blur,
                                            ],
                                        ];
                                        for row in type_rows.iter() {
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 4.0;
                                                for &t in row.iter() {
                                                    if panel_toggle_button(
                                                        ui,
                                                        t.label(),
                                                        new_type == t,
                                                        Some(btn_size),
                                                        None,
                                                    )
                                                    .clicked()
                                                    {
                                                        new_type = t;
                                                    }
                                                }
                                            });
                                        }
                                        if new_type != self.settings.conceal_type {
                                            self.settings.conceal_type = new_type;
                                            type_changed = true;
                                        }

                                        // Mosaic パラメータ (Phase 3a のみ実装、Fill/Blur は Phase 3b/3c)
                                        if matches!(
                                            self.settings.conceal_type,
                                            crate::conceal::ConcealType::Mosaic
                                        ) {
                                            ui.separator();
                                            ui.label(
                                                egui::RichText::new("タイルサイズ:")
                                                    .color(egui::Color32::from_gray(200)),
                                            );
                                            let mut tile_mode =
                                                self.settings.conceal_mosaic_tile_mode;
                                            let mut tile_changed = false;
                                            let is_ratio = matches!(
                                                tile_mode,
                                                crate::conceal::TileSizeMode::LongEdgeRatio(_)
                                            );
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 4.0;
                                                if panel_toggle_button(
                                                    ui,
                                                    "長辺比率",
                                                    is_ratio,
                                                    Some(btn_size),
                                                    None,
                                                )
                                                .clicked()
                                                    && !is_ratio
                                                {
                                                    tile_mode =
                                                        crate::conceal::TileSizeMode::LongEdgeRatio(
                                                            1.0,
                                                        );
                                                    tile_changed = true;
                                                }
                                                if panel_toggle_button(
                                                    ui,
                                                    "固定 px",
                                                    !is_ratio,
                                                    Some(btn_size),
                                                    None,
                                                )
                                                .clicked()
                                                    && is_ratio
                                                {
                                                    tile_mode =
                                                        crate::conceal::TileSizeMode::FixedPx(16);
                                                    tile_changed = true;
                                                }
                                            });
                                            match tile_mode {
                                                crate::conceal::TileSizeMode::LongEdgeRatio(
                                                    mut m,
                                                ) => {
                                                    let prev = m;
                                                    ui.add(
                                                        crate::ui_helpers::PanelSlider::new(
                                                            &mut m,
                                                            crate::conceal::TILE_RATIO_MIN
                                                                ..=crate::conceal::TILE_RATIO_MAX,
                                                        ).id_salt("conceal_tile_ratio")
                                                        .step_by(
                                                            crate::conceal::TILE_RATIO_STEP as f64,
                                                        )
                                                        .text("倍率"),
                                                    );
                                                    if (m - prev).abs() > 1e-6 {
                                                        tile_mode =
                                                    crate::conceal::TileSizeMode::LongEdgeRatio(m);
                                                        tile_changed = true;
                                                    }
                                                    let long_edge_u = w.max(h) as u32;
                                                    let tile_px = crate::conceal::compute_tile_size(
                                                        long_edge_u,
                                                        tile_mode,
                                                    );
                                                    ui.label(
                                                        egui::RichText::new(format!(
                                                            "= {}px @ {}px 長辺",
                                                            tile_px, long_edge_u
                                                        ))
                                                        .size(10.0)
                                                        .color(egui::Color32::from_gray(170)),
                                                    );
                                                }
                                                crate::conceal::TileSizeMode::FixedPx(mut px) => {
                                                    let prev = px;
                                                    ui.add(
                                                        crate::ui_helpers::PanelSlider::new(
                                                            &mut px,
                                                            crate::conceal::TILE_FIXED_MIN
                                                                ..=crate::conceal::TILE_FIXED_MAX,
                                                        ).id_salt("conceal_tile_px")
                                                        .text("px"),
                                                    );
                                                    if px != prev {
                                                        tile_mode =
                                                            crate::conceal::TileSizeMode::FixedPx(
                                                                px,
                                                            );
                                                        tile_changed = true;
                                                    }
                                                }
                                            }
                                            if tile_changed {
                                                self.settings.conceal_mosaic_tile_mode = tile_mode;
                                            }

                                            ui.label(
                                                egui::RichText::new("境界処理:")
                                                    .color(egui::Color32::from_gray(200)),
                                            );
                                            let mut bnd = self.settings.conceal_mosaic_boundary;
                                            let mut bnd_changed = false;
                                            for b in [
                                                crate::conceal::MosaicBoundary::Opaque,
                                                crate::conceal::MosaicBoundary::Translucent,
                                                crate::conceal::MosaicBoundary::MaskShape,
                                            ] {
                                                let label =
                                                    egui::RichText::new(b.process_description())
                                                        .size(11.0);
                                                if ui.radio(bnd == b, label).clicked() {
                                                    bnd = b;
                                                    bnd_changed = true;
                                                }
                                            }
                                            if bnd_changed {
                                                self.settings.conceal_mosaic_boundary = bnd;
                                            }

                                            if tile_changed || bnd_changed || type_changed {
                                                self.bump_conceal_generation();
                                            }
                                        } else if matches!(
                                            self.settings.conceal_type,
                                            crate::conceal::ConcealType::WhiteFill
                                                | crate::conceal::ConcealType::BlackFill
                                        ) {
                                            // ── WhiteFill / BlackFill パラメータ (Phase 3b) ──
                                            ui.separator();
                                            ui.label(
                                                egui::RichText::new("不透明度:")
                                                    .color(egui::Color32::from_gray(200)),
                                            );
                                            let mut opacity =
                                                self.settings.conceal_fill_opacity_percent;
                                            let prev_opacity = opacity;
                                            ui.add(
                                                crate::ui_helpers::PanelSlider::new(&mut opacity, 1..=100).id_salt("conceal_opacity")
                                                    .text("%")
                                                    .step_by(1.0),
                                            );
                                            let mut fill_changed = false;
                                            if opacity != prev_opacity {
                                                self.settings.conceal_fill_opacity_percent =
                                                    opacity;
                                                fill_changed = true;
                                            }
                                            ui.label(
                                                egui::RichText::new("境界処理:")
                                                    .color(egui::Color32::from_gray(200)),
                                            );
                                            let mut edge = self.settings.conceal_fill_edge;
                                            for e in [
                                                crate::conceal::FillEdge::Sharp,
                                                crate::conceal::FillEdge::Feathered,
                                            ] {
                                                let label =
                                                    egui::RichText::new(e.process_description())
                                                        .size(11.0);
                                                if ui.radio(edge == e, label).clicked() && edge != e
                                                {
                                                    edge = e;
                                                    self.settings.conceal_fill_edge = e;
                                                    fill_changed = true;
                                                }
                                            }
                                            let _ = edge;
                                            if fill_changed || type_changed {
                                                self.bump_conceal_generation();
                                            }
                                        } else if matches!(
                                            self.settings.conceal_type,
                                            crate::conceal::ConcealType::Blur
                                        ) {
                                            // ── Blur パラメータ (Phase 3c) ──────────────────
                                            ui.separator();
                                            ui.label(
                                                egui::RichText::new("ぼかし半径:")
                                                    .color(egui::Color32::from_gray(200)),
                                            );
                                            let mut blur_radius =
                                                self.settings.conceal_blur_radius_px;
                                            let prev = blur_radius;
                                            ui.add(
                                                crate::ui_helpers::PanelSlider::new(&mut blur_radius, 5.0..=100.0).id_salt("conceal_blur_radius")
                                                    .text("px")
                                                    .step_by(1.0),
                                            );
                                            let mut blur_changed = false;
                                            if (blur_radius - prev).abs() > 0.01 {
                                                self.settings.conceal_blur_radius_px = blur_radius;
                                                blur_changed = true;
                                            }
                                            ui.label(
                                                egui::RichText::new("ぼかしモード:")
                                                    .color(egui::Color32::from_gray(200)),
                                            );
                                            let mut bmode = self.settings.conceal_blur_mode;
                                            for m in [
                                                crate::conceal::BlurMode::AsMask,
                                                crate::conceal::BlurMode::ExtendByRadius,
                                                crate::conceal::BlurMode::InsideOnly,
                                            ] {
                                                let label =
                                                    egui::RichText::new(m.process_description())
                                                        .size(11.0);
                                                if ui.radio(bmode == m, label).clicked()
                                                    && bmode != m
                                                {
                                                    bmode = m;
                                                    self.settings.conceal_blur_mode = m;
                                                    blur_changed = true;
                                                }
                                            }
                                            let _ = bmode;
                                            let mut feather = self.settings.conceal_blur_feather;
                                            let prev_feather = feather;
                                            ui.checkbox(&mut feather, "境界フェードを掛ける");
                                            if feather != prev_feather {
                                                self.settings.conceal_blur_feather = feather;
                                                blur_changed = true;
                                            }
                                            if blur_changed || type_changed {
                                                self.bump_conceal_generation();
                                            }
                                        }

                                        // ── プリセット 4 スロット (= 保存/読込ボタン、消しゴムマスクスロットと同じ見た目) ──
                                        //
                                        // 旧 UI は「1: (未保存) 1」+ 小さな保存ボタン で構成していたが、
                                        // 名称を編集する機能が無いため「1: ...」のような番号付きラベルは
                                        // ノイズになっていた (実機 FB)。マスクスロットと同じ
                                        // 「保存N / 読込N」グリッドに統一する。
                                        ui.separator();
                                        ui.label(
                                            egui::RichText::new("プリセット (1-4 で適用):")
                                                .color(egui::Color32::from_gray(200)),
                                        );
                                        // 4 列 × 2 行: 上段 [保存 1..4]、下段 [読込 1..4]
                                        let preset_btn_w =
                                            ((PANEL_W - 16.0 - 12.0) / 4.0).max(40.0);
                                        let preset_btn_size = egui::vec2(preset_btn_w, 22.0);
                                        for (row, action_label) in
                                            ["保存", "読込"].iter().enumerate()
                                        {
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 4.0;
                                                for slot in 0..4usize {
                                                    let label =
                                                        format!("{}{}", action_label, slot + 1);
                                                    let has = self.settings.conceal_presets[slot]
                                                        .is_some();
                                                    // 読込は has==false (= 未保存) のとき押せないようにする
                                                    let enabled = if row == 0 { true } else { has };
                                                    let resp = ui
                                                        .add_enabled_ui(enabled, |ui| {
                                                            panel_toggle_button(
                                                                ui,
                                                                label,
                                                                false,
                                                                Some(preset_btn_size),
                                                                None,
                                                            )
                                                        })
                                                        .inner;
                                                    if resp.clicked() {
                                                        if row == 0 {
                                                            self.save_conceal_preset_to_slot(slot);
                                                        } else {
                                                            self.apply_conceal_preset(slot);
                                                        }
                                                    }
                                                }
                                            });
                                        }

                                        // ── マスクスロット (= 消しゴムと同じ「保存N / 読込N」2x2 grid) ──
                                        ui.separator();
                                        ui.label(
                                            egui::RichText::new("マスクスロット:")
                                                .color(egui::Color32::from_gray(200)),
                                        );
                                        let mask_btn_w = ((PANEL_W - 16.0 - 4.0) / 2.0).max(60.0);
                                        let mask_btn_size = egui::vec2(mask_btn_w, 22.0);
                                        for (row, action_label) in
                                            ["保存", "読込"].iter().enumerate()
                                        {
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 4.0;
                                                for slot in 1..=2usize {
                                                    let label = format!("{}{}", action_label, slot);
                                                    if panel_toggle_button(
                                                        ui,
                                                        label,
                                                        false,
                                                        Some(mask_btn_size),
                                                        None,
                                                    )
                                                    .clicked()
                                                    {
                                                        if row == 0 {
                                                            self.save_conceal_mask_to_slot(slot);
                                                        } else {
                                                            self.load_conceal_mask_from_slot(slot);
                                                        }
                                                    }
                                                }
                                            });
                                        }
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(
                                                    self.keymap.saved_mask_slots_hint("隠蔽", [crate::keymap::KeyAction::FsApplyConceal1,crate::keymap::KeyAction::FsApplyConceal2]),
                                                )
                                                .size(10.0)
                                                .color(egui::Color32::from_gray(150)),
                                            )
                                            .wrap(),
                                        );

                                        // ── マスク全削除 ───────────────────────────────────
                                        // 消しゴムパネル側と同じ幅 (= PANEL_W - 20) で揃える (実機 FB R4)。
                                        ui.separator();
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    egui::RichText::new("マスク全削除")
                                                        .color(egui::Color32::WHITE),
                                                )
                                                .fill(egui::Color32::from_rgb(120, 50, 50))
                                                .min_size(egui::vec2(PANEL_W - 20.0, 22.0)),
                                            )
                                            .clicked()
                                        {
                                            self.delete_all_conceal_mask();
                                        }

                                        ui.separator();
                                        let help = format!("{hint0}\n\
                                            Ctrl+ホイール:ズーム\n\
                                            矢印:選択/全体を移動 (Ctrl:10倍)\n\
                                            Shift+ハンドル:拘束/等比/15°snap\n\
                                            Alt+ハンドル:中心固定\n\
                                            {hint1}  {hint2}  {preset_hint}\n\
                                            多角形:始点クリック{polygon_mouse}{polygon_key}で確定 Escで取消\n\
                                            {hint4}  {hint5}\n\
                                            {hint6}\n\
                                            Esc:解除/終了  {hint7}\n\
                                            終了時に保存", preset_hint = {
                                                let keys = [crate::keymap::KeyAction::ConcealPreset1, crate::keymap::KeyAction::ConcealPreset2, crate::keymap::KeyAction::ConcealPreset3, crate::keymap::KeyAction::ConcealPreset4].iter().filter_map(|action| self.keymap.ui_chord_label(*action)).collect::<Vec<_>>();
                                                if keys.is_empty() { String::new() } else { format!("{}:プリセット", if keys == ["1", "2", "3", "4"] { "1-4".to_owned() } else { keys.join("/") }) }
                                            }, polygon_mouse = if self.settings.ring_shortcuts.edit_secondary_click_allowed() { "/右クリック" } else { "" }, polygon_key = self.keymap.ui_chord_label(crate::keymap::KeyAction::ConcealConfirmPolygon).map(|key| format!("/{key}")).unwrap_or_default(), hint0 = self.keymap.ui_chord_label(crate::keymap::KeyAction::ConcealSpacePan).map(|key| format!("{key}+ドラッグ:一時パン")).unwrap_or_default(), hint1 = self.keymap.ui_chord_label(crate::keymap::KeyAction::ConcealTypeCycle).map(|key| format!("{key}:タイプ")).unwrap_or_default(), hint2 = self.keymap.ui_chord_label(crate::keymap::KeyAction::ConcealPixelGrid).map(|key| format!("{key}:グリッド")).unwrap_or_default(), hint4 = self.keymap.ui_chord_label(crate::keymap::KeyAction::ConcealUndo).map(|key| format!("{key}:戻す")).unwrap_or_default(), hint5 = Some(self.keymap.chord_labels(crate::keymap::KeyAction::ConcealRedo).join("/" )).filter(|keys| !keys.is_empty()).map(|key| format!("{key}:やり直す")).unwrap_or_default(), hint6 = self.keymap.ui_chord_label(crate::keymap::KeyAction::ConcealDeleteShape).map(|key| format!("{key}:選択削除")).unwrap_or_default(), hint7 = self.keymap.ui_chord_label(crate::keymap::KeyAction::ConcealExit).map(|key| format!("{key}:終了")).unwrap_or_default());
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(help)
                                                    .size(10.5)
                                                    .color(egui::Color32::from_gray(190)),
                                            )
                                            .wrap(),
                                        );
                                    }); // ScrollArea::show
                            },
                        ); // allocate_ui_with_layout
                    }); // Frame::popup .show
                // クリック吸収 sink は Area::show の冒頭で登録済み (= widget より前)。
                // 後追いで sink を足すと egui の hit test ルール (= 同じ rect の Response
                // は後勝ち) で widget が click を受け取れなくなる。
            });
        crate::cvd_sim::exclude_indicator_left_panel(ctx, cvd_panel.response.rect);
        if let Some(target) = switch_to {
            self.switch_conceal_target_in_spread(ctx, target);
        }
        if should_close_after_draw {
            self.reset_conceal_mode();
        }
    }
}

// ── 純関数ヘルパー ────────────────────────────────────────────────

/// 多角形内判定 (奇数交差判定、本体ヒット用)。`vector_edit::point_in_polygon` は
/// private なのでここに同等版を置く。
fn point_in_polygon_local(p: (f32, f32), poly: &[(f32, f32)]) -> bool {
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi) = poly[i];
        let (xj, yj) = poly[j];
        if (yi > p.1) != (yj > p.1) {
            let x_intersect = (xj - xi) * (p.1 - yi) / (yj - yi + 1e-9) + xi;
            if p.0 < x_intersect {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

fn conceal_preview_pointer_active(
    conceal_mode: bool,
    button_rect: Option<egui::Rect>,
    pointer_pos: Option<egui::Pos2>,
    primary_down: bool,
) -> bool {
    conceal_mode
        && primary_down
        && button_rect
            .zip(pointer_pos)
            .is_some_and(|(rect, pos)| rect.contains(pos))
}

fn conceal_preview_pointer_state(
    ctx: &egui::Context,
    viewport_id: egui::ViewportId,
) -> (Option<egui::Pos2>, bool) {
    ctx.input_for(viewport_id, |input| {
        (input.pointer.interact_pos(), input.pointer.primary_down())
    })
}

#[cfg(test)]
mod tests {
    use super::{
        App, Arc, ConcealTool, DisplayedImageTransform, KeyAction, MASK_OVERLAY_A, MASK_OVERLAY_B,
        MASK_OVERLAY_G, MASK_OVERLAY_R, MaskDirtyRect, UNDO_MAX, conceal_preview_pointer_active,
        conceal_preview_pointer_state, egui,
    };
    use crate::mask_db::{Shape, ShapeOp};

    #[test]
    fn section1453_brush_and_history_keep_distant_pixels_and_dimensions() {
        let mut app = crate::app::setup_app_for_test();
        app.conceal_mask_size = [16, 12];
        app.conceal_entry_image_size = [8, 4];
        let mut bitmap = vec![false; 192];
        bitmap[191] = true;
        app.conceal_mask = Some(bitmap.clone());
        app.settings.conceal_brush_radius = 1.0;
        assert_eq!(app.conceal_brush_radii(), [2.0, 3.0]);
        app.push_conceal_undo();
        app.paint_brush_line_conceal((4.0, 4.0), (4.0, 4.0), true);
        assert!(app.conceal_mask.as_ref().unwrap()[191]);
        let painted = app.conceal_mask.clone();
        assert!(painted.as_ref().unwrap().iter().filter(|&&bit| bit).count() > 1);
        app.push_conceal_undo();
        app.paint_brush_line_conceal((4.0, 4.0), (4.0, 4.0), false);
        assert_eq!(app.conceal_mask.as_ref(), Some(&bitmap));
        assert!(app.undo_conceal());
        assert_eq!(app.conceal_mask, painted);
        assert!(app.redo_conceal());
        assert_eq!(app.conceal_mask.as_ref(), Some(&bitmap));
        assert_eq!(app.conceal_mask_size, [16, 12]);
    }

    fn conceal_test_line_transform(edge: f32) -> DisplayedImageTransform {
        use crate::displayed_image_transform::{
            DisplayedImageTransformInput, FullscreenFitScaleLimits, RectPixelFit,
            ResolvedDisplayPlacement,
        };
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(edge, edge));
        DisplayedImageTransform::from_resolved_rect(
            DisplayedImageTransformInput {
                mirror_x: false,
                page_idx: 0,
                viewport_rect: rect,
                source_size: egui::vec2(edge, edge),
                texture_size: egui::vec2(edge, edge),
                rotation: crate::rotation_db::Rotation::None,
                free_rotation_rad: 0.0,
                content_bbox: None,
                fit_mode: crate::fullscreen_specified_scale::FullscreenFitInput::legacy(
                    crate::settings::FullscreenFitMode::Page,
                ),
                fit_scale_limits: FullscreenFitScaleLimits::default(),
                pixels_per_point: 1.0,
                placement: ResolvedDisplayPlacement::Normal { zoom_pan: None },
                pixel_fit: RectPixelFit::Texels,
            },
            rect,
        )
        .unwrap()
    }

    #[test]
    fn section1453_screen_line_width_and_handle_minimum_follow_entry_scale() {
        let mut app = crate::app::setup_app_for_test();
        app.conceal_mask_size = [40, 40];
        app.conceal_entry_image_size = [20, 20];
        app.conceal_mask = Some(vec![false; 1600]);
        app.settings.conceal_line_width = 3.0;
        app.settings.conceal_brush_radius = 3.0;
        app.conceal_tool = ConcealTool::Line;
        let transform = conceal_test_line_transform(20.0);
        let scale = app.conceal_image_layout(&transform).unwrap().0;
        assert_eq!(app.conceal_brush_radii()[0] * scale, 3.0);
        app.conceal_line_start = Some((8.0, 20.0));
        app.conceal_line_end = Some((32.0, 20.0));
        app.handle_line_tool(false, true, None, true, &transform);
        let line = app.conceal_shapes[0];
        let Shape::Line { thickness, .. } = line else {
            panic!("expected line")
        };
        assert_eq!(thickness * scale, 3.0);
        let layout = crate::vector_edit::compute_handle_layout(&line, scale);
        let origin = layout.line_thickness_handle.unwrap();
        let drag = crate::vector_edit::begin_drag(
            crate::vector_edit::HoverTarget::LineThickness,
            0,
            line,
            origin,
        );
        let cur = (origin.0, 20.0);
        let smaller = crate::vector_edit::apply_drag_with_minimum(
            &drag,
            cur,
            &egui::Modifiers::NONE,
            app.conceal_tool_mean_ratio(),
        );
        let Shape::Line { thickness, .. } = smaller else {
            panic!("expected line")
        };
        assert_eq!(thickness * scale, 1.0);
    }

    #[test]
    fn section1453_thin_new_horizontal_add_line_survives_save_and_all_sizes() {
        let mut env = crate::app::setup_app_for_test();
        let page = env.tmp.path().join("thin-line.png");
        image::RgbaImage::from_pixel(20, 20, image::Rgba([255; 4]))
            .save(&page)
            .unwrap();
        let app = &mut env.app;
        app.items = vec![crate::grid_item::GridItem::Image(page)];
        app.fullscreen_idx = Some(0);
        app.spread_mode = crate::settings::SpreadMode::Single;
        let key = app.page_path_key(0).unwrap();
        let ctx = egui::Context::default();
        let pixels = Arc::new(egui::ColorImage::filled([20, 20], egui::Color32::WHITE));
        app.fs_cache.insert(
            0,
            crate::fs_animation::FsCacheEntry::Static {
                pdf_metadata: None,
                preview: None,
                pdf_rerender_failures: Vec::new(),
                tex: ctx.load_texture("thin-line", (*pixels).clone(), Default::default()),
                pixels: pixels.clone(),
                source_dims: Some([20, 20]),
                load_seq: 0,
                animation: crate::fs_animation::StaticAnimationState::Still,
            },
        );
        let transform = conceal_test_line_transform(20.0);
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let size = [16, 16]; // 1000 -> 1250 keeps k=1 and gives a ratio of 0.8.
        // In mask coordinates 16.0 is the bottom edge of the 20-pixel image.
        for y in [0.0, 0.125, 0.24, 3.0, 3.2, 3.5, 3.8, 9.0, 9.7, 16.0] {
            app.conceal_db
                .as_ref()
                .unwrap()
                .set_raw(
                    &key,
                    &crate::mask_db::compress_mask(&[false; 256]),
                    None,
                    16,
                    16,
                )
                .unwrap();
            let saved = app
                .conceal_db
                .as_ref()
                .unwrap()
                .get_full_checked(&key)
                .unwrap();
            let (mask, shapes, working_size) =
                crate::conceal_db::ConcealDb::working_mask(saved, [20, 20], None).unwrap();
            assert_eq!(working_size, size);
            assert!(app.complete_conceal_mode_entry_sized(
                0,
                pixels.clone(),
                "test",
                mask,
                shapes,
                working_size
            ));
            app.conceal_tool = ConcealTool::HorizLine;
            app.settings.conceal_line_width = 1.0;
            app.conceal_line_start = Some((2.0, y));
            app.conceal_line_end = Some((12.0, y));
            app.handle_line_tool(false, true, None, true, &transform);
            let Shape::Line { thickness, .. } = app.conceal_shapes[0] else {
                panic!("expected horizontal line")
            };
            assert_eq!(thickness, 2.0);
            app.reset_conceal_mode();
            let saved = app
                .conceal_db
                .as_ref()
                .unwrap()
                .get_full_checked(&key)
                .unwrap()
                .expect("new Add line must survive save");
            let (mask, shapes, working_size) =
                crate::conceal_db::ConcealDb::working_mask(Some(saved), [20, 20], None).unwrap();
            assert!(app.complete_conceal_mode_entry_sized(
                0,
                pixels.clone(),
                "test",
                mask,
                shapes,
                working_size
            ));
            for target in [[16, 16], [8, 8], [20, 20], [32, 32]] {
                let composed = crate::conceal_db::composite_for_image(
                    app.conceal_mask.as_ref().unwrap(),
                    &app.conceal_shapes,
                    app.conceal_mask_size,
                    target,
                    &cancel,
                )
                .unwrap();
                assert!(
                    composed.iter().any(|&bit| bit),
                    "line y={y}, target={target:?}"
                );
            }
            app.reset_conceal_mode();
        }
    }

    #[test]
    fn section1453_line_click_without_motion_only_creates_axis_spanning_lines() {
        for tool in [
            ConcealTool::Line,
            ConcealTool::HorizLine,
            ConcealTool::VertLine,
        ] {
            let mut env = crate::app::setup_app_for_test();
            let page = env.tmp.path().join("line-click.png");
            image::RgbaImage::from_pixel(20, 20, image::Rgba([255; 4]))
                .save(&page)
                .unwrap();
            let app = &mut env.app;
            app.items = vec![crate::grid_item::GridItem::Image(page)];
            app.fullscreen_idx = Some(0);
            app.spread_mode = crate::settings::SpreadMode::Single;
            let key = app.page_path_key(0).unwrap();
            let source = Arc::new(egui::ColorImage::filled([20, 20], egui::Color32::WHITE));
            assert!(app.complete_conceal_mode_entry_sized(
                0,
                source,
                "test",
                vec![false; 400],
                vec![],
                [20, 20]
            ));
            app.conceal_tool = tool;
            app.settings.conceal_line_width = 2.0;
            let transform = conceal_test_line_transform(20.0);
            let pos = Some(egui::pos2(10.0, 10.0));
            app.handle_line_tool(true, false, pos, true, &transform);
            app.handle_line_tool(false, true, pos, true, &transform);
            assert!(app.conceal_line_start.is_none() && app.conceal_line_end.is_none());
            if tool == ConcealTool::Line {
                assert!(app.conceal_shapes.is_empty());
                assert!(app.conceal_undo_stack.is_empty());
            } else {
                assert_eq!(app.conceal_shapes.len(), 1);
                assert_eq!(app.conceal_undo_stack.len(), 1);
                let Shape::Line { p0, p1, .. } = app.conceal_shapes[0] else {
                    panic!("expected line")
                };
                match tool {
                    ConcealTool::HorizLine => assert_eq!((p0, p1), ((0.0, 10.0), (20.0, 10.0))),
                    ConcealTool::VertLine => assert_eq!((p0, p1), ((10.0, 0.0), (10.0, 20.0))),
                    _ => unreachable!(),
                }
            }
            app.reset_conceal_mode();
            assert_eq!(
                app.conceal_db.as_ref().unwrap().dimensions(&key).is_some(),
                tool != ConcealTool::Line
            );
            assert_eq!(app.conceal_pages.contains(&0), tool != ConcealTool::Line);
            assert_eq!(
                app.conceal_page_keys.contains(&key),
                tool != ConcealTool::Line
            );
        }
    }

    #[test]
    fn section1453_full_overlay_invalidation_also_discards_pending_region() {
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        app.conceal_mask_size = [8, 8];
        app.conceal_entry_image_size = [8, 8];
        app.conceal_mask = Some(vec![true; 64]);
        let shape = Shape::Rect {
            op: ShapeOp::Add,
            center: (4.0, 4.0),
            half_w: 1.0,
            half_h: 1.0,
            rotation_rad: 0.0,
        };
        for operation in 0..4 {
            app.conceal_shapes = vec![shape];
            app.conceal_selected_shape = Some(0);
            app.ensure_conceal_mask_texture(&ctx);
            app.mark_conceal_mask_texture_dirty(MaskDirtyRect::new(2, 2, 4, 4));
            assert!(app.conceal_mask_texture_dirty_rect.is_some());
            match operation {
                0 => app.apply_mask_detect_to_conceal(vec![shape], &[], [8, 8]),
                1 => app.delete_all_conceal_mask(),
                2 => {
                    app.apply_conceal_key_action(&ctx, 0, KeyAction::ConcealDeleteShape);
                }
                3 => app.commit_conceal_shape(shape, true),
                _ => unreachable!(),
            }
            assert!(app.conceal_mask_texture.is_none());
            assert!(app.conceal_mask_texture_dirty_rect.is_none());
        }
    }

    #[test]
    fn section1453_tool_scale_moves_shapes_and_morphs_in_entry_image_pixels() {
        let mut app = crate::app::setup_app_for_test();
        app.conceal_mask_size = [24, 24];
        app.conceal_entry_image_size = [12, 8];
        app.conceal_mask = Some(vec![false; 576]);
        app.conceal_mask.as_mut().unwrap()[12 * 24 + 12] = true;
        let shape = Shape::Rect {
            op: ShapeOp::Add,
            center: (6.0, 6.0),
            half_w: 2.0,
            half_h: 2.0,
            rotation_rad: 0.0,
        };
        app.conceal_shapes = vec![shape];
        app.conceal_selected_shape = Some(0);
        assert_eq!(app.conceal_tool_mean_ratio(), 2.5);
        app.nudge_conceal(1.0, 1.0);
        assert_eq!(app.conceal_shapes[0].center(), (8.0, 9.0));
        app.apply_conceal_bitmap_morph_1px(true);
        assert_eq!(
            app.conceal_mask
                .as_ref()
                .unwrap()
                .iter()
                .filter(|b| **b)
                .count(),
            49
        );
        app.apply_conceal_bitmap_morph_1px(false);
        assert_eq!(
            app.conceal_mask
                .as_ref()
                .unwrap()
                .iter()
                .filter(|b| **b)
                .count(),
            1
        );
    }

    #[test]
    fn section1453_overlay_partial_matches_full_for_brush_and_shape_changes() {
        let mut env = crate::app::setup_app_for_test();
        let page = env.tmp.path().join("overlay-mask.png");
        let app = &mut env.app;
        app.items = vec![crate::grid_item::GridItem::Image(page)];
        app.fullscreen_idx = Some(0);
        app.conceal_mask_size = [160, 120];
        app.conceal_entry_image_size = [64, 48];
        app.settings.conceal_brush_radius = 2.0;
        let pixels = egui::ColorImage::filled([64, 48], egui::Color32::WHITE);
        let ctx = egui::Context::default();
        app.fs_cache.insert(
            0,
            crate::fs_animation::FsCacheEntry::Static {
                pdf_metadata: None,
                preview: None,
                pdf_rerender_failures: Vec::new(),
                tex: ctx.load_texture("overlay", pixels.clone(), Default::default()),
                pixels: Arc::new(pixels),
                source_dims: Some([64, 48]),
                load_seq: 0,
                animation: crate::fs_animation::StaticAnimationState::Still,
            },
        );
        let rectangle = |op, center| Shape::Rect {
            op,
            center,
            half_w: 9.0,
            half_h: 7.0,
            rotation_rad: 0.0,
        };
        let cases = [
            (None, (0.0, 0.0)),
            (Some(rectangle(ShapeOp::Add, (65.0, 50.0))), (12.0, 7.0)),
            (
                Some(rectangle(ShapeOp::Subtract, (65.0, 50.0))),
                (12.0, 7.0),
            ),
            (
                Some(Shape::Ellipse {
                    op: ShapeOp::Add,
                    center: (65.0, 50.0),
                    rx: 9.0,
                    ry: 7.0,
                    rotation_rad: 0.48,
                }),
                (12.0, 7.0),
            ),
            (Some(rectangle(ShapeOp::Add, (137.0, 65.0))), (22.0, 4.0)),
        ];
        let full_rect = MaskDirtyRect::new(0, 0, 64, 48).unwrap();
        for (shape, (dx, dy)) in cases {
            app.conceal_mask = Some(vec![
                shape.is_some_and(|s| s.op() == ShapeOp::Subtract);
                160 * 120
            ]);
            app.conceal_shapes = shape.into_iter().collect();
            app.mark_conceal_mask_texture_dirty(None);
            let before = app.conceal_mask_region_image(full_rect).unwrap();
            app.ensure_conceal_mask_texture(&ctx);
            if let Some(mut moved) = shape {
                moved.translate(dx, dy);
                app.update_conceal_shape(0, moved);
            } else {
                app.paint_brush_line_conceal((65.0, 50.0), (74.0, 57.0), true);
            }
            let dirty = app.conceal_mask_texture_dirty_rect.unwrap();
            let (rect, partial) = app.conceal_mask_partial_update(dirty).unwrap();
            let [rw, rh] = rect.size();
            assert!(rect.x0 > 0 && rect.y0 > 0);
            assert!(rw < 64 && rh < 48);
            let mut patched = before.clone();
            for y in 0..rh {
                let offset = (rect.y0 + y) * 64 + rect.x0;
                patched.pixels_mut()[offset..offset + rw]
                    .copy_from_slice(&partial.pixels()[y * rw..(y + 1) * rw]);
            }
            let full = app.conceal_mask_region_image(full_rect).unwrap();
            assert_ne!(before.pixels(), full.pixels());
            assert_eq!(patched.pixels(), full.pixels());
            app.ensure_conceal_mask_texture(&ctx);
            assert!(app.conceal_mask_texture_dirty_rect.is_none());
        }
        app.conceal_mask = Some(vec![false; 160 * 120]);
        app.conceal_shapes = vec![
            rectangle(ShapeOp::Add, (45.0, 40.0)),
            rectangle(ShapeOp::Add, (85.0, 60.0)),
        ];
        app.conceal_selected_shape = None;
        app.mark_conceal_mask_texture_dirty(None);
        let mut patched = app.conceal_mask_region_image(full_rect).unwrap();
        app.ensure_conceal_mask_texture(&ctx);
        app.nudge_conceal(2.0, 3.0);
        assert_eq!(app.conceal_shapes[0].center(), (50.0, 47.5));
        assert_eq!(app.conceal_shapes[1].center(), (90.0, 67.5));
        let (rect, partial) = app
            .conceal_mask_partial_update(app.conceal_mask_texture_dirty_rect.unwrap())
            .unwrap();
        let [rw, rh] = rect.size();
        assert!(rect.x0 > 0 && rect.y0 > 0 && rw < 64 && rh < 48);
        for y in 0..rh {
            let offset = (rect.y0 + y) * 64 + rect.x0;
            patched.pixels_mut()[offset..offset + rw]
                .copy_from_slice(&partial.pixels()[y * rw..(y + 1) * rw]);
        }
        assert_eq!(
            patched.pixels(),
            app.conceal_mask_region_image(full_rect).unwrap().pixels()
        );
    }

    // The overlay calculation before the redraw optimization.
    fn section1453_overlay_before(app: &App, rect: MaskDirtyRect) -> Option<egui::ColorImage> {
        let mask = app.conceal_mask.as_ref()?;
        let [w, h] = app.conceal_mask_size;
        let [tw, th] = app.conceal_overlay_size();
        let xs = crate::conceal_db::overlap_range(rect.x0, rect.x1, w, tw);
        let ys = crate::conceal_db::overlap_range(rect.y0, rect.y1, h, th);
        let composite = crate::mask_db::composite_conceal_region(
            mask,
            &app.conceal_shapes,
            w,
            h,
            (xs.start, ys.start, xs.end, ys.end),
        )?;
        let [rw, rh] = rect.size();
        let mut rgba = vec![0u8; rw * rh * 4];
        for y in rect.y0..rect.y1 {
            let yr = crate::conceal_db::overlap_range(y, y + 1, h, th);
            for x in rect.x0..rect.x1 {
                let xr = crate::conceal_db::overlap_range(x, x + 1, w, tw);
                let covered = yr.clone().any(|sy| {
                    xr.clone()
                        .any(|sx| composite[(sy - ys.start) * xs.len() + sx - xs.start])
                });
                if covered {
                    let i = ((y - rect.y0) * rw + x - rect.x0) * 4;
                    rgba[i..i + 4].copy_from_slice(&[
                        MASK_OVERLAY_R,
                        MASK_OVERLAY_G,
                        MASK_OVERLAY_B,
                        MASK_OVERLAY_A,
                    ]);
                }
            }
        }
        Some(egui::ColorImage::from_rgba_unmultiplied([rw, rh], &rgba))
    }

    #[test]
    fn section1453_overlay_redraw_matches_reference() {
        let mut env = crate::app::setup_app_for_test();
        let page = env.tmp.path().join("overlay-redraw.png");
        let app = &mut env.app;
        app.items = vec![crate::grid_item::GridItem::Image(page)];
        app.fullscreen_idx = Some(0);
        let ctx = egui::Context::default();
        let painted = egui::Color32::from_rgba_unmultiplied(
            MASK_OVERLAY_R,
            MASK_OVERLAY_G,
            MASK_OVERLAY_B,
            MASK_OVERLAY_A,
        );
        let transparent = egui::Color32::TRANSPARENT;
        for (size, image_size, overlay_size) in [
            ([31, 27], [31, 27], [31, 27]),
            ([31, 27], [19, 17], [19, 17]),
            ([19, 17], [31, 27], [19, 17]),
            ([31, 17], [19, 27], [19, 27]),
            ([19, 27], [31, 17], [31, 17]),
            // One equal side must not select the same-size path.
            ([31, 27], [31, 17], [31, 17]),
            ([31, 27], [19, 27], [19, 27]),
        ] {
            app.conceal_mask_size = size;
            app.conceal_entry_image_size = image_size;
            let pixels = egui::ColorImage::filled(image_size, egui::Color32::WHITE);
            app.fs_cache.insert(
                0,
                crate::fs_animation::FsCacheEntry::Static {
                    pdf_metadata: None,
                    pdf_rerender_failures: Vec::new(),
                    tex: ctx.load_texture("overlay-redraw", pixels.clone(), Default::default()),
                    pixels: Arc::new(pixels),
                    source_dims: Some(image_size),
                    preview: None,
                    load_seq: 0,
                    animation: crate::fs_animation::StaticAnimationState::Still,
                },
            );
            assert_eq!(app.conceal_overlay_source_size(), image_size);
            assert_eq!(app.conceal_overlay_size(), overlay_size);
            let [tw, th] = overlay_size;
            let regions = [
                (0, 0, tw, th),
                (2, 3, tw - 4, th - 5),
                (0, 0, 1, 1),
                (tw - 1, 0, tw, 1),
                (0, th - 1, 1, th),
                (tw - 1, th - 1, tw, th),
                (2, 0, tw - 2, 3),
                (2, th - 3, tw - 2, th),
                (0, 2, 3, th - 2),
                (tw - 3, 2, tw, th - 2),
                (0, th / 2, tw, th / 2 + 1),
                (tw / 2, 0, tw / 2 + 1, th),
            ];
            let check_regions = |app: &App, uniform: Option<bool>| {
                for (x0, y0, x1, y1) in regions {
                    let rect = MaskDirtyRect::new(x0, y0, x1, y1).unwrap();
                    let expected = section1453_overlay_before(app, rect).unwrap();
                    let actual = app.conceal_mask_region_image(rect).unwrap();
                    let context = format!(
                        "mask={size:?}, image={image_size:?}, shapes={}, rect={rect:?}",
                        app.conceal_shapes.len()
                    );
                    assert_eq!(actual.resolution(), rect.size(), "{context}");
                    assert_eq!(actual.resolution(), expected.resolution(), "{context}");
                    assert_eq!(actual.pixels(), expected.pixels(), "{context}");
                    if let Some(value) = uniform {
                        let color = if value { painted } else { transparent };
                        assert!(actual.pixels().iter().all(|&p| p == color), "{context}");
                    } else if (x0, y0, x1, y1) == (0, 0, tw, th) {
                        assert!(actual.pixels().contains(&painted), "{context}");
                        assert!(actual.pixels().contains(&transparent), "{context}");
                    }
                }
            };

            let [w, h] = size;
            app.conceal_shapes.clear();
            for value in [false, true] {
                app.conceal_mask = Some(vec![value; w * h]);
                check_regions(app, Some(value));
            }
            let mut bitmap = vec![false; w * h];
            let mut seed = 0x1453_0001_u32;
            let mut random = || {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 8) as f32 / 16777216.0
            };
            let (wf, hf) = (w as f32, h as f32);
            for _ in 0..12 {
                let point = (random() * wf, random() * hf);
                crate::mask_db::paint_brush_line_bitmap(&mut bitmap, w, h, point, point, 1.0, true);
            }
            app.conceal_mask = Some(bitmap);
            check_regions(app, None);

            // Include additions and erasures of each shape type, also crossing image edges.
            let shapes = [
                Shape::Rect {
                    op: ShapeOp::Add,
                    center: (wf * 0.15, hf * 0.35),
                    half_w: wf * 0.25,
                    half_h: hf * 0.18,
                    rotation_rad: 0.41,
                },
                Shape::Rect {
                    op: ShapeOp::Subtract,
                    center: (wf * 0.05, hf * 0.35),
                    half_w: wf * 0.12,
                    half_h: hf * 0.10,
                    rotation_rad: -0.28,
                },
                Shape::Ellipse {
                    op: ShapeOp::Add,
                    center: (wf * 0.82, hf * 0.75),
                    rx: wf * 0.23,
                    ry: hf * 0.14,
                    rotation_rad: 0.63,
                },
                Shape::Ellipse {
                    op: ShapeOp::Subtract,
                    center: (wf * 0.84, hf * 0.75),
                    rx: wf * 0.13,
                    ry: hf * 0.09,
                    rotation_rad: -0.51,
                },
                Shape::Line {
                    op: ShapeOp::Add,
                    kind: crate::mask_db::LineKind::Diagonal,
                    p0: (wf * 0.35, -2.0),
                    p1: (wf * 0.65, hf + 2.0),
                    thickness: 2.5,
                },
                Shape::Line {
                    op: ShapeOp::Subtract,
                    kind: crate::mask_db::LineKind::Diagonal,
                    p0: (wf * 0.2, hf * 0.7),
                    p1: (wf * 0.8, hf * 0.3),
                    thickness: 3.0,
                },
            ];
            for shape in shapes {
                app.conceal_shapes.push(shape);
                check_regions(app, None);
            }
        }
    }

    // Full redraw in c98f35c96 (v6.9), excluding texture creation.
    fn section1453_composite_v690(app: &App) -> Option<Vec<bool>> {
        let mask = app.conceal_mask.as_ref()?;
        let [w, h] = app.conceal_mask_size;
        if w == 0 || h == 0 {
            return None;
        }
        if app.conceal_shapes.is_empty() && !mask.iter().any(|&b| b) {
            return Some(vec![false; w * h]);
        }
        let mut out = mask.clone();
        crate::mask_db::rasterize_shapes_into(&mut out, &app.conceal_shapes, w, h);
        Some(out)
    }

    fn section1453_overlay_v690(app: &App) -> Option<egui::ColorImage> {
        let [w, h] = app.conceal_mask_size;
        let composite = section1453_composite_v690(app)?;
        let mut rgba = vec![0u8; w * h * 4];
        for i in 0..composite.len() {
            if composite[i] {
                rgba[i * 4] = MASK_OVERLAY_R;
                rgba[i * 4 + 1] = MASK_OVERLAY_G;
                rgba[i * 4 + 2] = MASK_OVERLAY_B;
                rgba[i * 4 + 3] = MASK_OVERLAY_A;
            }
        }
        Some(egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba))
    }

    #[test]
    #[ignore]
    fn section1453_measure_overlay_redraw() {
        let mut env = crate::app::setup_app_for_test();
        let page = env.tmp.path().join("overlay-redraw-measure.png");
        let app = &mut env.app;
        app.items = vec![crate::grid_item::GridItem::Image(page)];
        app.fullscreen_idx = Some(0);
        for (size, target) in [
            ([5789, 8192], [5789, 8192]),
            ([2400, 3200], [2400, 3200]),
            ([5789, 8192], [883, 1249]),
        ] {
            app.conceal_mask_size = size;
            app.conceal_entry_image_size = target;
            app.conceal_base_cache.insert(
                0,
                Arc::new(egui::ColorImage::filled(target, egui::Color32::WHITE)),
            );
            assert_eq!(app.conceal_overlay_source_size(), target);
            assert_eq!(app.conceal_overlay_size(), target);
            let [w, h] = size;
            let (wf, hf) = (w as f32, h as f32);
            let mut bitmap = vec![false; w * h];
            for fraction in [0.1, 0.3, 0.5, 0.7, 0.9] {
                crate::mask_db::paint_brush_line_bitmap(
                    &mut bitmap,
                    w,
                    h,
                    (wf * 0.05, hf * fraction),
                    (wf * 0.95, hf * (1.0 - fraction)),
                    2.0,
                    true,
                );
            }
            app.conceal_mask = Some(bitmap);
            app.conceal_shapes = [(0.25, 0.25), (0.75, 0.25), (0.5, 0.75)]
                .into_iter()
                .map(|(x, y)| Shape::Rect {
                    op: ShapeOp::Add,
                    center: (wf * x, hf * y),
                    half_w: wf * 0.25,
                    half_h: hf * 0.25,
                    rotation_rad: 0.0,
                })
                .collect();
            let rect = MaskDirtyRect::new(0, 0, target[0], target[1]).unwrap();
            for name in ["v6.9", "before", "new"] {
                if name == "v6.9" && size != target {
                    continue;
                }
                let mut times = Vec::with_capacity(5);
                for _ in 0..5 {
                    let start = std::time::Instant::now();
                    let result = match name {
                        "v6.9" => section1453_overlay_v690(app).unwrap(),
                        "before" => section1453_overlay_before(app, rect).unwrap(),
                        _ => app.conceal_mask_region_image(rect).unwrap(),
                    };
                    times.push(start.elapsed().as_secs_f64() * 1000.0);
                    let result = std::hint::black_box(result);
                    assert_eq!(result.resolution(), target);
                    assert!(result.pixels().iter().any(|p| p.a() != 0));
                }
                times.sort_by(f64::total_cmp);
                eprintln!(
                    "{size:?}->{target:?} {name} median={:.2}ms max={:.2}ms",
                    times[2], times[4]
                );
            }
        }
    }

    #[test]
    fn section1453_detect_patches_match_overlap_transfer() {
        let mut app = crate::app::setup_app_for_test();
        let image_size = [5, 7];
        let patches = [
            crate::ai::detect::MaskPatch {
                x: 1,
                y: 2,
                w: 3,
                h: 2,
                bits: vec![true, false, true, false, true, true],
            },
            crate::ai::detect::MaskPatch {
                x: 4,
                y: 6,
                w: 1,
                h: 1,
                bits: vec![true],
            },
        ];
        let mut image_mask = vec![false; image_size[0] * image_size[1]];
        App::apply_detect_mask_patches(&patches, image_size, |idx| image_mask[idx] = true);
        for size in [[5, 7], [10, 14], [3, 4], [8, 11], [8, 3]] {
            app.conceal_mask_size = size;
            let mut initial = vec![false; size[0] * size[1]];
            initial[0] = true;
            app.conceal_mask = Some(initial.clone());
            app.apply_mask_detect_to_conceal(vec![], &patches, image_size);
            let expected: Vec<_> =
                crate::conceal_db::transfer_region(&image_mask, image_size, size, true, None)
                    .unwrap()
                    .into_iter()
                    .zip(initial)
                    .map(|(a, b)| a || b)
                    .collect();
            assert_eq!(app.conceal_mask.as_ref(), Some(&expected));
            app.apply_mask_detect_to_conceal(vec![], &[], image_size);
            assert_eq!(app.conceal_mask.as_ref(), Some(&expected));
        }
    }

    #[test]
    fn section1453_anisotropic_new_line_width_is_measured_along_image_normal() {
        let mut app = crate::app::setup_app_for_test();
        app.conceal_mask_size = [40, 10];
        app.conceal_entry_image_size = [20, 20];
        app.settings.conceal_line_width = 4.0;
        let p0 = (10.0, 2.0);
        for p1 in [(30.0, 2.0), (10.0, 8.0), (30.0, 7.0)] {
            let thickness = app.conceal_new_line_thickness(p0, p1, true);
            let line = crate::mask_db::LineObject {
                kind: crate::mask_db::LineKind::Diagonal,
                p0,
                p1,
                thickness,
            };
            let corners = line.corners(0.0).map(|(x, y)| (x / 2.0, y / 0.5));
            let along = (corners[1].0 - corners[0].0, corners[1].1 - corners[0].1);
            let across = (corners[3].0 - corners[0].0, corners[3].1 - corners[0].1);
            let width = (along.0 * across.1 - along.1 * across.0).abs() / along.0.hypot(along.1);
            assert!((width - 4.0).abs() < 1e-5, "image width {width}");
        }
        app.settings.conceal_line_width = 1.0;
        assert_eq!(app.conceal_new_line_thickness(p0, (30.0, 2.0), true), 2.0);
        assert_eq!(app.conceal_new_line_thickness(p0, (30.0, 2.0), false), 0.5);
        assert_eq!(app.conceal_new_line_thickness(p0, p0, false), 1.25);
    }

    #[test]
    fn section1453_replacing_snapshot_cancels_polygon_and_restores_size() {
        let mut app = crate::app::setup_app_for_test();
        app.conceal_mask_size = [8, 4];
        app.conceal_entry_image_size = [8, 4];
        app.conceal_mask = Some(vec![false; 32]);
        app.conceal_tool = ConcealTool::Polygon;
        app.conceal_lasso_points = vec![(1.0, 1.0), (2.0, 3.0)];
        let shape = conceal_test_shape(1);
        app.conceal_db
            .as_ref()
            .unwrap()
            .set_slot(1, &vec![true; 36], &[shape], 6, 6)
            .unwrap();
        app.load_conceal_mask_from_slot(1);
        assert_eq!(app.conceal_mask_size, [6, 6]);
        assert_eq!(app.conceal_shapes, vec![shape]);
        assert!(app.conceal_lasso_points.is_empty());
        app.conceal_lasso_points.push((1.0, 1.0));
        assert!(app.undo_conceal());
        assert_eq!(app.conceal_mask_size, [8, 4]);
        assert!(app.conceal_lasso_points.is_empty());
        app.conceal_lasso_points.push((2.0, 1.0));
        assert!(app.redo_conceal());
        assert_eq!(app.conceal_mask_size, [6, 6]);
        assert_eq!(app.conceal_shapes, vec![shape]);
        assert!(app.conceal_lasso_points.is_empty());
    }

    #[test]
    fn section1373_conceal_draft_changes_invalidate_but_noop_and_history_capture_do_not() {
        let mut app = crate::app::setup_app_for_test();
        app.conceal_mask_size = [4, 4];
        app.conceal_mask = Some(vec![false; 16]);
        app.settings.conceal_brush_radius = 1.0;
        let before = app.book_append_undo_revision;
        app.push_conceal_undo();
        assert_eq!(app.book_append_undo_revision, before);
        app.paint_brush_line_conceal((1.0, 1.0), (1.0, 1.0), false);
        app.apply_conceal_bitmap_morph_1px(false);
        assert_eq!(app.book_append_undo_revision, before);
        app.paint_brush_line_conceal((1.0, 1.0), (1.0, 1.0), true);
        assert_eq!(app.book_append_undo_revision, before + 1);
        assert!(
            app.conceal_mask
                .as_ref()
                .unwrap()
                .iter()
                .any(|value| *value)
        );
        app.paint_brush_line_conceal((1.0, 1.0), (1.0, 1.0), true);
        assert_eq!(app.book_append_undo_revision, before + 1);
    }

    #[test]
    fn section1373_conceal_bitmap_only_nudge_remains_a_noop_without_revision_change() {
        let mut app = crate::app::setup_app_for_test();
        app.conceal_mask_size = [2, 2];
        app.conceal_mask = Some(vec![true, false, false, false]);
        app.conceal_shapes.clear();
        let before = app.book_append_undo_revision;
        app.nudge_conceal(1.0, 0.0);
        assert_eq!(
            app.conceal_mask.as_deref(),
            Some([true, false, false, false].as_slice())
        );
        assert_eq!(app.book_append_undo_revision, before);
    }

    fn conceal_test_shape(revision: usize) -> Shape {
        Shape::Rect {
            op: ShapeOp::Add,
            center: (revision as f32, 10.0),
            half_w: 4.0,
            half_h: 3.0,
            rotation_rad: 0.0,
        }
    }

    #[test]
    fn conceal_edit_undo_redo_restores_mask_and_shapes() {
        let mut app = crate::app::setup_app_for_test();
        app.conceal_mask = Some(vec![false, false]);
        app.conceal_shapes.clear();

        app.push_conceal_undo();
        app.conceal_mask = Some(vec![true, false]);
        app.conceal_shapes = vec![conceal_test_shape(1)];

        assert!(app.undo_conceal());
        assert_eq!(app.conceal_mask.as_deref(), Some([false, false].as_slice()));
        assert!(app.conceal_shapes.is_empty());
        assert!(app.redo_conceal());
        assert_eq!(app.conceal_mask.as_deref(), Some([true, false].as_slice()));
        assert_eq!(app.conceal_shapes, vec![conceal_test_shape(1)]);
    }

    #[test]
    fn conceal_new_edit_after_undo_discards_redo() {
        let mut app = crate::app::setup_app_for_test();
        app.conceal_mask = Some(vec![false]);
        app.conceal_shapes.clear();
        app.push_conceal_undo();
        app.conceal_mask = Some(vec![true]);
        app.conceal_shapes = vec![conceal_test_shape(1)];
        assert!(app.undo_conceal());

        app.push_conceal_undo();
        app.conceal_mask = Some(vec![false]);
        app.conceal_shapes = vec![conceal_test_shape(2)];

        assert!(!app.redo_conceal());
        assert_eq!(app.conceal_mask.as_deref(), Some([false].as_slice()));
        assert_eq!(app.conceal_shapes, vec![conceal_test_shape(2)]);
    }

    #[test]
    fn conceal_undo_redo_limit_stays_bounded_and_symmetric() {
        let mut app = crate::app::setup_app_for_test();
        app.conceal_mask = Some(vec![false]);
        app.conceal_shapes = vec![conceal_test_shape(0)];
        let final_revision = UNDO_MAX + 5;
        for revision in 1..=final_revision {
            app.push_conceal_undo();
            app.conceal_mask = Some(vec![revision % 2 == 1]);
            app.conceal_shapes = vec![conceal_test_shape(revision)];
        }

        assert_eq!(app.conceal_undo_stack.len(), UNDO_MAX);
        assert_eq!(
            (0..=UNDO_MAX).filter(|_| app.undo_conceal()).count(),
            UNDO_MAX
        );
        assert_eq!(app.conceal_redo_stack.len(), UNDO_MAX);
        assert_eq!(
            (0..=UNDO_MAX).filter(|_| app.redo_conceal()).count(),
            UNDO_MAX
        );
        assert_eq!(
            app.conceal_mask.as_deref(),
            Some([final_revision % 2 == 1].as_slice())
        );
        assert_eq!(app.conceal_shapes, vec![conceal_test_shape(final_revision)]);
    }

    #[test]
    fn conceal_bucket_tool_maps_to_bucket_key_action() {
        assert_eq!(
            App::conceal_tool_key_action(ConcealTool::Bucket),
            KeyAction::ConcealToolBucket
        );
    }

    #[test]
    fn conceal_preview_pointer_state_is_available_before_panel_draw() {
        let rect = egui::Rect::from_min_max(egui::pos2(10.0, 20.0), egui::pos2(40.0, 50.0));

        assert!(conceal_preview_pointer_active(
            true,
            Some(rect),
            Some(egui::pos2(25.0, 35.0)),
            true,
        ));
        assert!(!conceal_preview_pointer_active(
            true,
            Some(rect),
            Some(egui::pos2(25.0, 35.0)),
            false,
        ));
        assert!(!conceal_preview_pointer_active(
            false,
            Some(rect),
            Some(egui::pos2(25.0, 35.0)),
            true,
        ));
        assert!(!conceal_preview_pointer_active(
            true,
            Some(rect),
            Some(egui::pos2(60.0, 35.0)),
            true,
        ));
    }

    #[test]
    fn conceal_preview_reads_pointer_from_requested_viewport() {
        let ctx = egui::Context::default();
        let fullscreen_id = egui::ViewportId::from_hash_of("conceal-preview-fullscreen");
        let pointer_pos = egui::pos2(25.0, 35.0);
        let viewports = [
            (egui::ViewportId::ROOT, egui::ViewportInfo::default()),
            (fullscreen_id, egui::ViewportInfo::default()),
        ]
        .into_iter()
        .collect();

        ctx.begin_pass(egui::RawInput {
            viewport_id: fullscreen_id,
            viewports,
            events: vec![
                egui::Event::PointerMoved(pointer_pos),
                egui::Event::PointerButton {
                    pos: pointer_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::default(),
                },
            ],
            ..Default::default()
        });
        let _ = ctx.end_pass().drop_without_applying_deltas();

        assert_eq!(
            conceal_preview_pointer_state(&ctx, fullscreen_id),
            (Some(pointer_pos), true),
            "専用 fullscreen viewport の押下状態を読む"
        );
        assert_eq!(
            conceal_preview_pointer_state(&ctx, egui::ViewportId::ROOT),
            (None, false),
            "メイン viewport の入力と混同しない"
        );
    }
}

#[cfg(test)]
#[path = "ui_conceal/mask_bucket_1673_tests.rs"]
mod mask_bucket_1673_tests;

#[cfg(test)]
mod panel_slider_g_tests {
    use super::*;
    use crate::ui_helpers::panel_slider::assert_numeric_entry_survives_conditional_rows;

    #[test]
    fn panel_slider_g_conceal_real_panel_keeps_each_character_in_all_numeric_modes() {
        use crate::conceal::{ConcealType, TileSizeMode};
        for (tool, kind, tile, label, input, expected) in [
            (
                ConcealTool::Brush,
                ConcealType::Mosaic,
                TileSizeMode::FixedPx(16),
                "ブラシ半径",
                "125",
                125.0,
            ),
            (
                ConcealTool::Line,
                ConcealType::Mosaic,
                TileSizeMode::FixedPx(16),
                "線幅",
                "125",
                125.0,
            ),
            (
                ConcealTool::Select,
                ConcealType::Mosaic,
                TileSizeMode::LongEdgeRatio(1.0),
                "倍率",
                "1.25",
                1.25,
            ),
            (
                ConcealTool::Select,
                ConcealType::Mosaic,
                TileSizeMode::FixedPx(16),
                "px",
                "128",
                128.0,
            ),
            (
                ConcealTool::Select,
                ConcealType::WhiteFill,
                TileSizeMode::FixedPx(16),
                "%",
                "100",
                100.0,
            ),
            (
                ConcealTool::Select,
                ConcealType::Blur,
                TileSizeMode::FixedPx(16),
                "px",
                "75.0",
                75.0,
            ),
        ] {
            let mut app = crate::app::setup_app_for_test();
            app.conceal_mode = true;
            app.items = vec![
                crate::grid_item::GridItem::Image(app.tmp.path().join("left.png")),
                crate::grid_item::GridItem::Image(app.tmp.path().join("right.png")),
            ];
            app.fullscreen_idx = Some(0);
            app.conceal_mask_size = [2000, 2000];
            app.conceal_tool = tool;
            app.settings.conceal_type = kind;
            app.settings.conceal_mosaic_tile_mode = tile;
            assert_numeric_entry_survives_conditional_rows(
                app,
                label,
                input,
                expected,
                |ui, app, row| {
                    app.conceal_spread_ctx = row.then_some(crate::app::PageEditSpreadPivot {
                        saved_mode: crate::settings::SpreadMode::Ltr,
                        pair: (0, 1),
                        navigation_anchor_idx: 0,
                    });
                    app.draw_conceal_panel(ui.ctx(), ui.ctx().content_rect());
                },
            );
        }
    }
}
