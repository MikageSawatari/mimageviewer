//! Undo/Redo の積み込み・適用ロジック (App 側ファサード)。
//!
//! [`crate::undo_stack`] は純粋なデータ構造で、実際にレーティング DB やタグ worker と
//! やり取りするのはここ。スタック自体に App を持ち込まないことで undo_stack 単体で
//! テストしやすくしている。
//!
//! # キー設計
//!
//! - **Rating**: rating_db のキー (lowercased path) で記録。Undo 時に
//!   `apply_rating_changes_to_app` が DB をトランザクションで書き換え、grid 内に該当 idx があれば
//!   `rating_cache` も同期する。
//! - **Tag**: パスと mIV タグの完全リストで記録。Undo 時は
//!   `TagJobKind::SetTags(target)` を worker に積むだけ。worker が単一スレッド + FIFO
//!   なので、ユーザーの操作順序を超えた race は発生しない (詳細は
//!   `tag_write_worker.rs` 冒頭参照)。

use std::path::PathBuf;

use crate::adjustment::AdjustParams;
use crate::app::App;
use crate::rating_membership::RatingAdoptionIntent;
use crate::tag_write_worker::{TagJobKind, TagWriteJob};
use crate::undo_stack::{
    AdjustUndoScope, AdjustmentChange, LocalAdjustmentChange, RatingChange, TagChange, UndoEntry,
};

/// Ordinary edits have only memory differences; bulk edits can also return
/// authoritative changes captured by the store's write transaction.
#[derive(Default)]
pub(crate) struct AdjustmentStoreChanges {
    /// All committed keys, including those whose persisted value did not change.
    pub(crate) keys: std::collections::HashSet<String>,
    pub(crate) changes: Vec<AdjustmentChange>,
}

/// Page values the user cannot see yet are not reverted. Standards are always loaded.
fn entry_changes_page_params(entry: Option<&UndoEntry>) -> bool {
    matches!(entry, Some(UndoEntry::Adjustment { changes, .. }) if changes.iter().any(|change| {
        matches!(change.scope, AdjustUndoScope::PageKey(_) | AdjustUndoScope::Page(_))
    }))
}

pub(crate) trait AdjustCaptureResult {
    fn take_store_changes(&mut self) -> AdjustmentStoreChanges;
    fn record_capture_perf(&self, _started: std::time::Instant) {}
}

impl AdjustCaptureResult for () {
    fn take_store_changes(&mut self) -> AdjustmentStoreChanges {
        AdjustmentStoreChanges::default()
    }
}

impl App {
    // ── 積み込み (操作直後に呼ぶ) ────────────────────────────────────

    /// 1 回のレーティング操作 (単発 / バルク / コンテナ) を Undo スタックに積む。
    /// `before == after` の変更はフィルタ済みで OK。空エントリは undo_stack 側で破棄される。
    pub(crate) fn push_rating_undo_entry(&mut self, changes: Vec<RatingChange>, summary: String) {
        let origin = self.capture_rating_origin();
        self.push_rating_undo_entry_with_origin(changes, summary, origin);
    }

    pub(crate) fn push_rating_undo_entry_with_origin(
        &mut self,
        changes: Vec<RatingChange>,
        summary: String,
        origin: Option<crate::rating_membership::RatingOrigin>,
    ) {
        // 実質変化のないものは積まない (Ctrl+Z 1 回が "見た目変化なし" になるのを防ぐ)
        let filtered: Vec<RatingChange> = changes
            .into_iter()
            .filter(|c| c.before != c.after)
            .collect();
        if filtered.is_empty() {
            return;
        }
        self.meta_undo.push(UndoEntry::Rating {
            changes: filtered,
            summary,
            origin,
        });
    }

    /// 1 回のタグ操作 (Toggle / ClearMiv / バルク) を Undo スタックに積む。
    /// `before == after` (= DB 更新しても見た目が変わらない変更) はフィルタ済み。
    pub(crate) fn push_tag_undo_entry(&mut self, changes: Vec<TagChange>, summary: String) {
        let filtered: Vec<TagChange> = changes
            .into_iter()
            .filter(|c| c.before != c.after)
            .collect();
        if filtered.is_empty() {
            return;
        }
        self.meta_undo.push(UndoEntry::Tag {
            changes: filtered,
            summary,
        });
    }

    /// 1 回の画像補正操作 (スライダー drag-release / U・N・P / Q / Ctrl+1-9 / パネルの
    /// アクションボタン) を Undo スタックに積む。
    pub(crate) fn push_adjustment_undo_entry(
        &mut self,
        changes: Vec<AdjustmentChange>,
        summary: String,
    ) {
        let filtered: Vec<AdjustmentChange> = changes
            .into_iter()
            .filter(|c| c.before != c.after)
            .collect();
        if filtered.is_empty() {
            return;
        }
        self.meta_undo.push(UndoEntry::Adjustment {
            changes: filtered,
            summary,
        });
    }

    /// 1 回の補正レイヤー操作を Undo スタックに積む。
    pub(crate) fn push_local_adjustment_undo_entry(
        &mut self,
        changes: Vec<LocalAdjustmentChange>,
        summary: String,
    ) {
        let filtered: Vec<LocalAdjustmentChange> = changes
            .into_iter()
            .filter(|c| c.before != c.after)
            .collect();
        if filtered.is_empty() {
            return;
        }
        self.meta_undo.push(UndoEntry::LocalAdjustment {
            changes: filtered,
            summary,
        });
    }

    /// Undo/Redo スタック両方を破棄。フォルダ移動・フルスクリーン遷移・フルスクリーン
    /// 中の画像移動など「コンテキストが切り替わる境界」で呼ぶ。
    pub(crate) fn clear_meta_undo(&mut self) {
        self.invalidate_book_append_undo();
        self.prepare_page_edit_history_boundary();
        self.cancel_rating_membership_restore();
        if self.meta_undo.can_undo() || self.meta_undo.can_redo() {
            crate::logger::log(format!(
                "[UNDO] clear_meta_undo: drop {} undo, {} redo entries",
                self.meta_undo.undo_len(),
                self.meta_undo.redo_len(),
            ));
            self.meta_undo.clear();
        }
        self.finish_meta_undo_boundary_cleanup();
    }

    /// Only the accepted append's own refresh preserves its receipt and history.
    pub(crate) fn clear_meta_undo_preserving_book_append(
        &mut self,
        operation: crate::book_append_undo::AppendOperation,
    ) {
        if !self.book_append_operation_is_live(operation) {
            self.clear_meta_undo();
            return;
        }
        self.finish_meta_undo_boundary_cleanup();
    }

    /// Automatic rating membership landing changes the page, but its rating
    /// operation must remain undoable from the new page or the returned grid.
    /// Index-scoped editing entries and unfinished drag/tag sessions still end.
    pub(crate) fn clear_meta_undo_for_rating_move(&mut self) {
        self.invalidate_book_append_undo();
        self.prepare_page_edit_history_boundary();
        self.meta_undo.retain_rating();
        self.finish_meta_undo_boundary_cleanup();
    }

    fn finish_meta_undo_boundary_cleanup(&mut self) {
        // 進行中のタグ操作の保留 Undo entry を破棄する。worker 結果は引き続き来るが、
        // poll_tag_write_results 側で「対応する pending が無い」ことを検出して
        // tags_cache 更新だけ行い undo push をスキップする。boundary を跨いだ操作の
        // 結果が古いコンテキストの Undo として残らないようにするのが目的。
        if !self.pending_tag_undos.is_empty() {
            crate::logger::log(format!(
                "[UNDO] clear_meta_undo: drop {} pending_tag_undos",
                self.pending_tag_undos.len()
            ));
            self.pending_tag_undos.clear();
        }
    }

    // ── 適用 (Ctrl+Z / Ctrl+Y で呼ぶ) ────────────────────────────────

    /// 確定済み履歴と、受付済みで結果を待っているタグ履歴を同じ順序で更新する。
    pub(crate) fn apply_undo_path_moves(&mut self, moves: &[crate::undo_stack::UndoPathMove]) {
        if moves.is_empty() {
            return;
        }
        let event = std::sync::Arc::new(crate::undo_stack::UndoPathEvent::moves(moves));
        self.meta_undo.apply_path_event(&event);
        for pending in self.pending_tag_undos.values_mut() {
            pending.path_events.push(std::sync::Arc::clone(&event));
        }
    }

    pub(crate) fn discard_undo_paths(&mut self, paths: &[std::path::PathBuf]) {
        if paths.is_empty() {
            return;
        }
        let event = std::sync::Arc::new(crate::undo_stack::UndoPathEvent::discard(paths));
        self.meta_undo.apply_path_event(&event);
        for pending in self.pending_tag_undos.values_mut() {
            pending.path_events.push(std::sync::Arc::clone(&event));
        }
    }

    fn meta_history_path_migration_busy(&mut self, undo: bool, redo: bool) -> bool {
        if !(undo && self.meta_undo.can_undo() || redo && self.meta_undo.can_redo()) {
            return false;
        }
        let busy = self.rename_pending.is_some()
            || self
                .rename_migration_queue
                .iter()
                .any(|job| job.generic_pending)
            || matches!(
                self.rename_migration_in_flight,
                Some(crate::app::RenameMigrationInFlight::Generic { .. })
            );
        if busy {
            self.show_feedback_warning(
                "名前変更の引き継ぎ中です。少し待ってから、もう一度お試しください".to_owned(),
            );
        }
        busy
    }

    /// Ctrl+Z ハンドラ。スタック先頭を取り出し、`before` 状態を再適用してから
    /// Redo スタックへ移す。スタックが空なら no-op。
    pub(crate) fn apply_meta_undo(&mut self) {
        if entry_changes_page_params(self.meta_undo.peek_undo()) && !self.admit_saved_page_edits() {
            return;
        }
        if self.meta_history_path_migration_busy(true, false) {
            return;
        }
        let adjust_started = crate::perf::is_enabled().then(std::time::Instant::now);
        if self.tag_maintenance_in_progress()
            && matches!(self.meta_undo.peek_undo(), Some(UndoEntry::Tag { .. }))
        {
            return;
        }
        if self.book_append_undo_in_progress() {
            self.admit_book_append_followup_mutation();
            return;
        }
        self.prepare_page_edit_history_boundary();
        self.local_adjust_mask_lasso_points.clear();
        self.local_adjust_mask_shape_drag_start = None;
        self.local_adjust_mask_shape_drag_end = None;
        if !self.meta_undo.can_undo() || !self.admit_book_append_followup_mutation() {
            return;
        }
        let Some(mut entry) = self.meta_undo.pop_undo() else {
            return;
        };
        let is_adjustment = matches!(&entry, UndoEntry::Adjustment { .. });
        let summary = entry.summary().to_string();
        crate::logger::log(format!("[UNDO] applying undo: {summary}"));
        let mut notice = None;
        match &mut entry {
            UndoEntry::Rating {
                changes, origin, ..
            } => {
                match self.apply_rating_undo_to_origin(
                    changes,
                    /* use_before */ true,
                    origin.as_ref(),
                ) {
                    Ok(origin_notice) => notice = origin_notice,
                    Err(error) => {
                        crate::logger::log(format!("[UNDO] rating undo failed: {error}"));
                        self.report_rating_write_error(&error);
                        // The entry was only borrowed, not applied. Restore it to
                        // the same side; Redo must remain untouched.
                        self.meta_undo.push_undo_from_redo(entry);
                        return;
                    }
                }
            }
            UndoEntry::Tag { changes, .. } => {
                self.submit_tag_restore_jobs(changes, /* use_before */ true);
            }
            UndoEntry::Adjustment { changes, .. } => {
                // 復元先は、いまの一覧に対して 1 回だけ解決する (レビュー U01)。
                let resolved = self.resolve_restore_scopes(changes);
                for (change, scope) in changes.iter_mut().zip(resolved) {
                    change.scope = scope;
                }
                // カスケード復元順序: Global → Favorite → Page
                // (Page を先に書くと set_page_params の "matches default → prune" が
                //  古い Favorite 標準で発火して entry が消える事故が起きる。Codex P1)
                let mut order: Vec<usize> = (0..changes.len()).collect();
                order.sort_by_key(|&i| adjust_scope_priority(&changes[i].scope));
                self.apply_adjustment_changes_in_order(changes, &order, true);
            }
            UndoEntry::LocalAdjustment { changes, .. } => {
                self.resolve_local_restore_targets(changes);
                for c in changes {
                    self.apply_local_adjustment_change_to_app(c, true);
                }
            }
        }
        let mut feedback = format!("元に戻す: {summary}");
        let kind = crate::feedback::FeedbackKind::result(notice.is_some());
        if let Some(notice) = notice {
            feedback.push_str(&format!(" ({notice})"));
        }
        self.show_feedback_result(feedback, kind);
        self.meta_undo.push_redo(entry);
        if is_adjustment {
            record_adjust_history_perf("undo", adjust_started);
        }
    }

    /// Ctrl+Y / Ctrl+Shift+Z ハンドラ。Redo スタック先頭を取り出し、`after` 状態を
    /// 再適用してから Undo スタックへ戻す。
    pub(crate) fn apply_meta_redo(&mut self) {
        if entry_changes_page_params(self.meta_undo.peek_redo()) && !self.admit_saved_page_edits() {
            return;
        }
        if self.meta_history_path_migration_busy(false, true) {
            return;
        }
        let adjust_started = crate::perf::is_enabled().then(std::time::Instant::now);
        if self.tag_maintenance_in_progress()
            && matches!(self.meta_undo.peek_redo(), Some(UndoEntry::Tag { .. }))
        {
            return;
        }
        if self.book_append_undo_in_progress() {
            self.admit_book_append_followup_mutation();
            return;
        }
        self.prepare_page_edit_history_boundary();
        self.local_adjust_mask_lasso_points.clear();
        self.local_adjust_mask_shape_drag_start = None;
        self.local_adjust_mask_shape_drag_end = None;
        if self.meta_undo.can_redo() && !self.admit_book_append_followup_mutation() {
            return;
        }
        // An accepted Redo replaces any outstanding Undo restoration, including
        // when the after-value write fails or there is no entry left to replay.
        self.cancel_pending_rating_membership_restore();
        let Some(mut entry) = self.meta_undo.pop_redo() else {
            return;
        };
        let is_adjustment = matches!(&entry, UndoEntry::Adjustment { .. });
        let summary = entry.summary().to_string();
        crate::logger::log(format!("[UNDO] applying redo: {summary}"));
        let mut notice = None;
        match &mut entry {
            UndoEntry::Rating {
                changes, origin, ..
            } => {
                match self.apply_rating_undo_to_origin(
                    changes,
                    /* use_before */ false,
                    origin.as_ref(),
                ) {
                    Ok(origin_notice) => notice = origin_notice,
                    Err(error) => {
                        crate::logger::log(format!("[UNDO] rating redo failed: {error}"));
                        self.report_rating_write_error(&error);
                        // Keep the failed operation retryable on the Redo side.
                        self.meta_undo.push_redo(entry);
                        return;
                    }
                }
            }
            UndoEntry::Tag { changes, .. } => {
                self.submit_tag_restore_jobs(changes, /* use_before */ false);
            }
            UndoEntry::Adjustment { changes, .. } => {
                // Undo と同じく、復元先は 1 回だけ解決する (レビュー U01)。
                let resolved = self.resolve_restore_scopes(changes);
                for (change, scope) in changes.iter_mut().zip(resolved) {
                    change.scope = scope;
                }
                // Redo は元操作の自然順 (Page → Favorite → Global、つまり下層から上層)
                let mut order: Vec<usize> = (0..changes.len()).collect();
                order.sort_by_key(|&i| std::cmp::Reverse(adjust_scope_priority(&changes[i].scope)));
                self.apply_adjustment_changes_in_order(changes, &order, false);
            }
            UndoEntry::LocalAdjustment { changes, .. } => {
                self.resolve_local_restore_targets(changes);
                for c in changes {
                    self.apply_local_adjustment_change_to_app(c, false);
                }
            }
        }
        let mut feedback = format!("やり直し: {summary}");
        let kind = crate::feedback::FeedbackKind::result(notice.is_some());
        if let Some(notice) = notice {
            feedback.push_str(&format!(" ({notice})"));
        }
        self.show_feedback_result(feedback, kind);
        self.meta_undo.push_undo_from_redo(entry);
        if is_adjustment {
            record_adjust_history_perf("redo", adjust_started);
        }
    }

    /// All edit-history consumers share this owner/popup issuance boundary.
    pub(crate) fn edit_history_key_permit(
        &self,
        ctx: &egui::Context,
    ) -> Option<crate::keyboard_input::EditHistoryKeyPermit> {
        self.keyboard_owner_for_pass(ctx).edit_history_key_permit(
            ctx.viewport_id(),
            crate::keyboard_input::popup_owns_keyboard(ctx),
            ctx.text_edit_focused(),
        )
    }

    /// グリッドとフルスクリーンの両ハンドラ共通。専用 permit により非テキスト
    /// widget focus を追加で通す。旧 keymap の許可範囲と呼び出し元の外側 gate は維持する。
    ///
    /// **consume 順序の注意**: Ctrl+Shift+Z (Redo) → Ctrl+Y (Redo) → Ctrl+Z (Undo)
    /// の順で consume することで、Ctrl+Shift+Z が Undo 側に流れない。
    pub(crate) fn handle_meta_undo_keys(&mut self, ctx: &egui::Context) {
        let Some(permit) = self.edit_history_key_permit(ctx) else {
            return;
        };
        let redo = self.keymap.consume_edit_history_key(
            ctx,
            permit,
            crate::keymap::EditHistoryKey::MetaRedo,
        );
        let undo = self.keymap.consume_edit_history_key(
            ctx,
            permit,
            crate::keymap::EditHistoryKey::Action(crate::keymap::KeyAction::UndoLastAction),
        );
        #[cfg(test)]
        let undo = undo
            && !crate::ui_fullscreen::root_key_effect_probe::admission(
                crate::keymap::KeyAction::UndoLastAction,
            );
        self.execute_meta_history_action(ctx, undo, redo);
    }

    pub(crate) fn execute_meta_history_action(
        &mut self,
        ctx: &egui::Context,
        undo: bool,
        redo: bool,
    ) {
        if undo && self.try_undo_book_append(ctx) {
            return;
        }
        if self.meta_history_path_migration_busy(undo, redo) {
            return;
        }
        // タグ書き込み worker が in-flight の間に Undo/Redo を通すと、未確定のタグ
        // 操作が `pending_tag_undos` に居座ったまま直前の別操作を pop してしまい、
        // worker 結果が遅れて到着するとスタック順がユーザー操作順と入れ替わる。
        // 完了 (= pending 空 + worker idle) まで待つ。consume はしているのでキーは
        // ここで握り潰し、ユーザーが再度押してもらう運用 (非常に短いウィンドウ)。
        if undo || redo {
            let tag_busy = self
                .tag_write_handle
                .as_ref()
                .is_some_and(|h| h.has_unconsumed_batch())
                || !self.pending_tag_undos.is_empty();
            if tag_busy {
                crate::logger::log(
                    "[UNDO] suppressed: tag-write worker in flight (pending tag op not yet finalized)",
                );
                return;
            }
        }
        if undo {
            self.apply_meta_undo();
        }
        if redo {
            self.apply_meta_redo();
        }
    }

    // ── 内部: 1 件適用 ──────────────────────────────────────────────

    /// Apply a rating Undo/Redo entry as one SQLite transaction. Durable DB
    /// success is the publication boundary for caches, generations, XMP jobs,
    /// and the caller's stack transition.
    pub(crate) fn apply_rating_changes_to_app(
        &mut self,
        changes: &[RatingChange],
        use_before: bool,
        intent: RatingAdoptionIntent,
    ) -> Result<(), String> {
        let mut writes = Vec::with_capacity(changes.len());
        let mut seen = std::collections::HashSet::with_capacity(changes.len());
        for change in changes {
            if !seen.insert(change.path_key.clone()) {
                continue;
            }
            let target = if use_before {
                change.before
            } else {
                change.after
            };
            let meta = change.meta.clone().or_else(|| {
                self.rating_meta_for_key_and_source(&change.path_key, &change.source_path)
            });
            writes.push((change.path_key.clone(), target, meta));
        }
        self.write_user_ratings_shared_deferred_from(
            &writes,
            if use_before { "undo" } else { "redo" },
        )?;
        for change in changes {
            self.record_content_identity_for_path(
                &change.source_path,
                crate::content_identity::ContentIdentityTrigger::Edit,
            );
        }

        self.invalidate_rating_counts_cache();
        for change in changes {
            let old = if use_before {
                change.after
            } else {
                change.before
            };
            let target = if use_before {
                change.before
            } else {
                change.after
            };
            let is_leaf = (0..self.items.len()).any(|idx| {
                self.rating_path_key(idx).as_deref() == Some(change.path_key.as_str())
                    && self.items[idx].is_rating_leaf()
            });
            if is_leaf {
                self.apply_rating_delta_to_folder_counts(&change.path_key, old, target);
            }
            if self.settings.write_rating_to_xmp
                && let Some(xmp_target) = change.xmp_target.as_ref()
            {
                self.ensure_rating_write_handle();
                if let Some(handle) = self.rating_write_handle.as_ref() {
                    handle.submit(crate::rating_write_worker::RatingWriteJob {
                        path: xmp_target.clone(),
                        rating: (target != 0).then_some(target),
                    });
                }
            }
        }
        if !changes.is_empty() {
            self.schedule_current_smart_folder_metadata_refresh(
                crate::app::smart_folder::SmartFolderMetadataDependency::Rating,
            );
        }
        self.publish_current_context_rating_writes_with_intent(intent);
        Ok(())
    }

    fn apply_adjustment_changes_in_order(
        &mut self,
        changes: &[AdjustmentChange],
        order: &[usize],
        use_before: bool,
    ) {
        let mut pages = Vec::new();
        let mut favorites = Vec::new();
        for &i in order {
            let change = &changes[i];
            let value = if use_before {
                &change.before
            } else {
                &change.after
            };
            if let AdjustUndoScope::Favorite(id) = &change.scope {
                // Preserve the existing layer order while applying each Favorite interval together.
                self.restore_page_params_for_targets(&pages);
                pages.clear();
                favorites.push((*id, value.clone()));
                continue;
            }
            if !favorites.is_empty() {
                self.apply_favorite_defaults_after_admission(std::mem::take(&mut favorites));
            }
            let page = match &change.scope {
                AdjustUndoScope::PageKey(target) => Some(target.clone()),
                AdjustUndoScope::Page(idx) => self
                    .page_adjustment_target_for_idx(*idx)
                    .filter(|_| value.is_some() || self.adjustment_page_params.contains_key(idx)),
                _ => None,
            };
            if matches!(
                change.scope,
                AdjustUndoScope::Page(_) | AdjustUndoScope::PageKey(_)
            ) {
                if let Some(target) = page {
                    pages.push((target, value.clone()));
                }
                continue;
            }
            // 標準を変更する前に、その時点の標準で Page 区間を確定する。
            self.restore_page_params_for_targets(&pages);
            pages.clear();
            match &change.scope {
                AdjustUndoScope::Global => {
                    self.copy_params_to_global(value.clone().unwrap_or_default())
                }
                _ => unreachable!(),
            }
        }
        if !favorites.is_empty() {
            self.apply_favorite_defaults_after_admission(favorites);
        }
        self.restore_page_params_for_targets(&pages);
    }

    /// 補正レイヤー Undo/Redo の 1 件適用。
    fn apply_local_adjustment_change_to_app(
        &mut self,
        c: &LocalAdjustmentChange,
        use_before: bool,
    ) {
        let target = if use_before { &c.before } else { &c.after };
        self.set_local_adjust_layers_for_target(&c.target, target.clone());
    }

    /// 補正 Undo の **ページ側の復元先**。index ではなくページの識別子で持つ。
    ///
    /// `AdjustUndoScope::Page` は表示上の座標でしかない。`Page` のまま積むと、別の窓で
    /// Ctrl+Z を押したときに **同じ index に居る別の画像**を、この窓の変更前値で上書きする
    /// (v3.5.0 レビュー T01)。`PageKey` は取り消す直前に一覧から居場所を引き直すので、
    /// 別の窓では runtime を触らず正本 (DB) だけを戻し、同じ窓では今までどおり動く。
    /// ページキーを持たない項目 (画像でない等) だけ、従来の index 表現へ落ちる。
    pub(crate) fn page_adjust_undo_scope(&self, idx: usize) -> AdjustUndoScope {
        match self.page_adjustment_target_for_idx(idx) {
            Some(mut target) => {
                // 居場所は焼き付けない。取り消すのは後なので、並べ替えで番号が動いていたり、
                // 別の窓には最初から居なかったりする。適用の直前に
                // [`Self::resolve_restore_scopes`] がまとめて解決する。
                target.idx_hint = crate::app::PageIndexHint::Unresolved;
                AdjustUndoScope::PageKey(target)
            }
            None => AdjustUndoScope::Page(idx),
        }
    }

    #[cfg(test)]
    pub(crate) fn resolve_restore_scopes_for_test(
        &self,
        changes: &[AdjustmentChange],
    ) -> Vec<AdjustUndoScope> {
        self.resolve_restore_scopes(changes)
    }

    /// 復元先を、**適用のたびに、いまの一覧に対して 1 回だけ**解決する。
    ///
    /// `PageKey` は復元先をページ識別子で持つ (レビュー T01)。未解決のまま 1 件ずつ復元すると
    /// `page_adjustment_indices` がページごとに一覧を最後まで走査し、全項目のキー文字列を
    /// 作り直す。一括補正の Undo では対象件数 × 一覧件数になり、1 万件の一覧で UI が秒単位で
    /// 止まる (v3.5.0 レビュー U01)。ここで一覧を 1 回だけ走査して各ページの居場所を決め、
    /// 見つからなければ `Absent` を入れて後段に探し直させない。
    ///
    /// **前に解決した居場所は使わない。** それは前回適用したときの一覧での話で、Undo と Redo の
    /// 間に並べ替えや窓の切り替えが入り得る。エントリが持つ正本は識別子だけ。
    ///
    /// 同じキーが複数の番号に居る一覧では `Unresolved` のまま残す。1 つの番号では表しきれず、
    /// 全部へ書く必要があるため。通常の一覧では起きない。
    fn resolve_restore_scopes(&self, changes: &[AdjustmentChange]) -> Vec<AdjustUndoScope> {
        use crate::app::PageIndexHint;
        let page_key = |scope: &AdjustUndoScope| match scope {
            AdjustUndoScope::PageKey(target) => Some(target.page_key.clone()),
            _ => None,
        };
        let wanted: std::collections::HashSet<String> = changes
            .iter()
            .filter_map(|change| page_key(&change.scope))
            .collect();
        if wanted.is_empty() {
            return changes.iter().map(|change| change.scope.clone()).collect();
        }
        let mut found: std::collections::HashMap<String, Vec<usize>> =
            std::collections::HashMap::new();
        for idx in 0..self.items.len() {
            let Some(key) = self.page_path_key(idx) else {
                continue;
            };
            if wanted.contains(&key) {
                found.entry(key).or_default().push(idx);
            }
        }
        changes
            .iter()
            .map(|change| match &change.scope {
                AdjustUndoScope::PageKey(target) => {
                    let mut target = target.clone();
                    target.idx_hint = match found.get(&target.page_key).map(Vec::as_slice) {
                        Some([idx]) => PageIndexHint::At(*idx),
                        Some(_) => PageIndexHint::Unresolved,
                        None => PageIndexHint::Absent,
                    };
                    AdjustUndoScope::PageKey(target)
                }
                other => other.clone(),
            })
            .collect()
    }

    /// Resolve local documents once against the current list, just like the
    /// existing PageKey adjustment path. Undo/Redo never reuse an old slot hint.
    fn resolve_local_restore_targets(&self, changes: &mut [LocalAdjustmentChange]) {
        use crate::app::PageIndexHint;
        let wanted: std::collections::HashSet<&str> = changes
            .iter()
            .map(|change| change.target.page_key.as_str())
            .collect();
        let mut found: std::collections::HashMap<String, Vec<usize>> =
            std::collections::HashMap::new();
        for idx in 0..self.items.len() {
            let Some(key) = self.page_path_key(idx) else {
                continue;
            };
            if wanted.contains(key.as_str()) {
                found.entry(key).or_default().push(idx);
            }
        }
        for change in changes {
            change.target.idx_hint = match found.get(&change.target.page_key).map(Vec::as_slice) {
                Some([idx]) => PageIndexHint::At(*idx),
                Some(_) => PageIndexHint::Unresolved,
                None => PageIndexHint::Absent,
            };
        }
    }

    /// 単一スコープの単一変更を Undo スタックに積む共通ヘルパー。`before == after`
    /// は捨てられるので、呼び出し側で抑止判定を書かなくて済む。
    pub(crate) fn capture_adjustment_undo(
        &mut self,
        scope: AdjustUndoScope,
        before: Option<AdjustParams>,
        after: Option<AdjustParams>,
        summary: String,
    ) {
        self.push_adjustment_undo_entry(
            vec![AdjustmentChange {
                scope,
                before,
                after,
            }],
            summary,
        );
    }

    #[cfg(test)]
    pub(crate) fn capture_local_adjustment_undo(
        &mut self,
        idx: usize,
        before: local_adjust_core::LocalAdjustmentLayers,
        after: local_adjust_core::LocalAdjustmentLayers,
        summary: String,
    ) {
        let Some(target) = self.page_adjustment_target_for_idx(idx) else {
            return;
        };
        self.capture_local_adjustment_undo_for_target(target, before, after, summary);
    }

    /// Record an already owned document without resolving its former index or
    /// re-entering the shared history boundary from an edit-session finish.
    pub(crate) fn capture_local_adjustment_undo_for_target(
        &mut self,
        mut target: crate::app::PageAdjustmentTarget,
        before: local_adjust_core::LocalAdjustmentLayers,
        after: local_adjust_core::LocalAdjustmentLayers,
        summary: String,
    ) {
        target.idx_hint = crate::app::PageIndexHint::Unresolved;
        self.push_local_adjustment_undo_entry(
            vec![LocalAdjustmentChange {
                target,
                before,
                after,
            }],
            summary,
        );
    }

    /// Finish a captured edit with its own before/after document. This low-level
    /// dispatch is also used by history-boundary cleanup and must not call that
    /// boundary again.
    pub(crate) fn set_local_adjust_layers_for_target_with_undo(
        &mut self,
        target: &crate::app::PageAdjustmentTarget,
        before: local_adjust_core::LocalAdjustmentLayers,
        layers: local_adjust_core::LocalAdjustmentLayers,
        summary: String,
    ) {
        // Keep the pre-owner release order: a pending key run is recorded
        // before the pointer operation, using the current document as its after.
        // The key terminal takes its session before entering this helper, so
        // its own dispatch cannot recurse. Do not re-enter the history boundary.
        self.persist_local_adjust_shape_key_edit();
        self.set_local_adjust_layers_for_target(target, layers.clone());
        self.capture_local_adjustment_undo_for_target(target.clone(), before, layers, summary);
    }

    pub(crate) fn set_local_adjust_layers_for_idx_with_undo(
        &mut self,
        idx: usize,
        before: local_adjust_core::LocalAdjustmentLayers,
        layers: local_adjust_core::LocalAdjustmentLayers,
        summary: String,
    ) {
        // 保留中のキー編集は、別の変更が Undo に載る**前に**閉じる。開いたままだと、
        // 後から確定するセッションの before が別操作より前まで遡り、Undo 1 回で
        // その別操作まで巻き戻る (2026-08-31 Codex P1)。
        //
        // セッションの確定自身もここへ来るが、あちらは先に `take` してから呼ぶので
        // ここでは `None` を見て即戻る (再入しない)。
        self.persist_local_adjust_shape_key_edit();
        let Some(target) = self.page_adjustment_target_for_idx(idx) else {
            return;
        };
        self.set_local_adjust_layers_for_target_with_undo(&target, before, layers, summary);
    }

    /// 補正書き込み操作の **直前 → 直後** で 3 層 (Page / Favorite / Global) すべての
    /// スナップショットを取り、差分を 1 つの `UndoEntry::Adjustment` にまとめて積む。
    ///
    /// 単に `(scope, before, after)` を 1 件積むだけだと不足するケース:
    /// - `set_favorite_default` は内部で「お気に入り標準と一致する個別ページを冗長判定で
    ///   削除」する。Favorite スコープの 1 件だけ Undo に積むと、削除された個別ページが
    ///   復元されない (Codex P1)。
    /// - `apply_params_to_all_pages` / `clear_all_page_params` は多数のページを 1 操作で
    ///   書き換える。スコープ 1 件では表現できない (Codex P2)。
    ///
    /// このヘルパーは write_op 前後の `adjustment_page_params` / `adjustment_favorite_params`
    /// / `settings.global_preset` をそれぞれ比較し、変化したエントリすべてを
    /// `AdjustmentChange` として記録する。
    pub(crate) fn capture_adjust_full<F, R>(&mut self, summary: String, write_op: F) -> R
    where
        F: FnOnce(&mut App) -> R,
        R: AdjustCaptureResult,
    {
        let started = crate::perf::is_enabled().then(std::time::Instant::now);
        let result = self.capture_adjust_full_with_store_changes(summary, |app| {
            let mut result = write_op(app);
            let changes = result.take_store_changes();
            (result, changes)
        });
        if let Some(started) = started {
            result.record_capture_perf(started);
        }
        result
    }

    /// mount されていない remote ページも、上層スコープの副作用と同じ Undo 1 件へまとめる。
    pub(crate) fn capture_adjust_full_for_target<F>(
        &mut self,
        target: crate::app::PageAdjustmentTarget,
        summary: String,
        write_op: F,
    ) where
        F: FnOnce(&mut App),
    {
        self.capture_adjust_full_with_store_changes(summary, |app| {
            let before = app.stored_page_params_for_target(&target);
            let mounted_before: Vec<_> = app
                .page_adjustment_indices(&target)
                .into_iter()
                .map(|idx| (idx, app.adjustment_page_params.get(&idx).cloned()))
                .collect();
            write_op(app);
            // This legacy single-target entry is not a transaction receipt.
            // A rejected mounted edit still owns a runtime change (in
            // particular, clearing must not read the unchanged DB as after).
            let memory_change = mounted_before.into_iter().find_map(|(idx, before)| {
                let after = app.adjustment_page_params.get(&idx).cloned();
                (before != after).then_some((before, after))
            });
            let (before, after) = memory_change
                .unwrap_or_else(|| (before, app.stored_page_params_for_target(&target)));
            (
                (),
                AdjustmentStoreChanges {
                    keys: std::collections::HashSet::from([target.page_key.clone()]),
                    changes: vec![AdjustmentChange {
                        scope: AdjustUndoScope::PageKey(target),
                        before,
                        after,
                    }],
                },
            )
        });
    }

    pub(crate) fn capture_adjust_full_with_store_changes<F, R>(
        &mut self,
        summary: String,
        write_op: F,
    ) -> R
    where
        F: FnOnce(&mut App) -> (R, AdjustmentStoreChanges),
    {
        self.capture_adjust_full_inner(summary, write_op)
    }

    fn capture_adjust_full_inner<F, R>(&mut self, summary: String, write_op: F) -> R
    where
        F: FnOnce(&mut App) -> (R, AdjustmentStoreChanges),
    {
        self.prepare_page_edit_history_boundary();
        let pages_before = self.adjustment_page_params.clone();
        let favs_before = self.adjustment_favorite_params.clone();
        let global_before = self.settings.global_preset.clone();
        let (result, store_changes) = write_op(self);
        // The complete committed key set is independent of the changed values:
        // unchanged keys must suppress stale memory differences too, without
        // constructing restore targets for those keys.
        let store_keys = &store_changes.keys;
        let covered_indices: std::collections::HashSet<_> = if store_keys.is_empty() {
            std::collections::HashSet::new()
        } else {
            pages_before
                .keys()
                .chain(self.adjustment_page_params.keys())
                .filter(|idx| {
                    self.page_path_key(**idx)
                        .is_some_and(|key| store_keys.contains(key.as_str()))
                })
                .copied()
                .collect()
        };

        let mut changes: Vec<AdjustmentChange> = Vec::new();

        // Page 差分: 旧側のキー全部走査 (削除と更新)
        for (idx, before_p) in &pages_before {
            if covered_indices.contains(idx) {
                continue;
            }
            let after_p = self.adjustment_page_params.get(idx);
            if Some(before_p) != after_p {
                changes.push(AdjustmentChange {
                    scope: self.page_adjust_undo_scope(*idx),
                    before: Some(before_p.clone()),
                    after: after_p.cloned(),
                });
            }
        }
        // 新規追加された Page (旧側に無かったキー)
        let added: Vec<usize> = self
            .adjustment_page_params
            .keys()
            .filter(|idx| !pages_before.contains_key(idx) && !covered_indices.contains(idx))
            .copied()
            .collect();
        for idx in added {
            let after_p = self.adjustment_page_params.get(&idx).cloned();
            changes.push(AdjustmentChange {
                scope: self.page_adjust_undo_scope(idx),
                before: None,
                after: after_p,
            });
        }

        // Favorite 差分
        for (id, before_p) in &favs_before {
            let after_p = self.adjustment_favorite_params.get(id);
            if Some(before_p) != after_p {
                changes.push(AdjustmentChange {
                    scope: AdjustUndoScope::Favorite(*id),
                    before: Some(before_p.clone()),
                    after: after_p.cloned(),
                });
            }
        }
        for (id, after_p) in &self.adjustment_favorite_params {
            if !favs_before.contains_key(id) {
                changes.push(AdjustmentChange {
                    scope: AdjustUndoScope::Favorite(*id),
                    before: None,
                    after: Some(after_p.clone()),
                });
            }
        }

        // Global 差分
        if global_before != self.settings.global_preset {
            changes.push(AdjustmentChange {
                scope: AdjustUndoScope::Global,
                before: Some(global_before),
                after: Some(self.settings.global_preset.clone()),
            });
        }

        changes.extend(store_changes.changes);

        self.push_adjustment_undo_entry(changes, summary);
        result
    }

    /// タグ Undo/Redo の worker 投入。`use_before=true` なら各 path の `before` を
    /// SetTags で復元、false なら `after` を再適用。
    ///
    /// `capture_tag_undo` と同じく `tags_cache` を即時反映する (Codex P1)。
    /// 次の操作 (続けて Ctrl+Z や別トグル) が古いキャッシュを見ない。
    fn submit_tag_restore_jobs(&mut self, changes: &[TagChange], use_before: bool) {
        debug_assert!(!self.tag_maintenance_in_progress());
        self.ensure_tag_write_handle();
        let Some(h) = self.tag_write_handle.as_ref() else {
            self.show_feedback_warning(
                "タグ書き込みが初期化されていないため Undo できません".to_string(),
            );
            return;
        };
        if !changes.is_empty() {
            self.tag_write_completion.record_restore();
        }
        for c in changes {
            let target = if use_before { &c.before } else { &c.after };
            // tx_id=0 は「Undo entry を pending 経由で確定しない」signal。Undo/Redo の
            // SetTags ジョブ自体は新しい undo entry を生まないので 0 で十分。
            h.submit(TagWriteJob {
                path: c.path.clone(),
                tag_sidecar: c.tag_sidecar.clone(),
                kind: TagJobKind::SetTags(target.clone()),
                tx_id: 0,
            });
        }
        // tags_cache 楽観的更新は h の借用を解放してから実施 (`&mut self`/`&self` 衝突回避)。
        for c in changes {
            let target = if use_before { &c.before } else { &c.after };
            let key = crate::adjustment_db::normalize_path(&c.path);
            self.set_tags_cache_entry(key, target.clone());
        }
    }
}

/// AdjustUndoScope のカスケード優先度。
/// Undo (use_before) は **昇順** に適用 (Global=0 が最初、Page=2 が最後)。
/// Redo (use_after) は **降順** に適用 (Page=2 が最初、Global=0 が最後)。
/// これで `set_page_params` の冗長判定 (matches_default → prune) が
/// 既に正しい上層状態の下で動く (Codex P1)。
fn adjust_scope_priority(scope: &AdjustUndoScope) -> u8 {
    match scope {
        AdjustUndoScope::Global => 0,
        AdjustUndoScope::Favorite(_) => 1,
        AdjustUndoScope::Page(_) | AdjustUndoScope::PageKey(_) => 2,
    }
}

fn record_adjust_history_perf(operation: &'static str, started: Option<std::time::Instant>) {
    if let Some(started) = started {
        crate::perf::event(
            "adjust",
            "history_apply",
            None,
            0,
            &[
                ("operation", serde_json::json!(operation)),
                (
                    "total_ms",
                    serde_json::json!(started.elapsed().as_secs_f64() * 1000.0),
                ),
            ],
        );
    }
}

#[cfg(test)]
mod local_adjustment_target_tests {
    use super::*;
    use crate::app::PageIndexHint;
    use local_adjust_core::{LocalAdjustmentLayer, LocalAdjustmentLayers, LocalEffect, LocalMask};

    fn document(name: &str) -> LocalAdjustmentLayers {
        LocalAdjustmentLayers::new(vec![LocalAdjustmentLayer::new(
            name,
            LocalMask::Full,
            LocalEffect::None,
        )])
    }

    fn assert_saved_document(
        app: &App,
        db: &crate::local_adjust_db::LocalAdjustDb,
        target: &crate::app::PageAdjustmentTarget,
        expected: &LocalAdjustmentLayers,
    ) {
        assert_eq!(
            db.get_layers(&target.page_key).as_deref(),
            Some(expected.as_slice())
        );
        let (folder, item_key) = target.sidecar_coords.as_ref().unwrap();
        assert_eq!(
            app.sidecars
                .get(folder)
                .unwrap()
                .items()
                .get(item_key)
                .and_then(|item| item.local_adjust_layers.as_ref()),
            Some(expected),
        );
    }

    #[test]
    fn local_undo_redo_keeps_captured_target_when_index_moves_or_disappears() {
        for resident in [true, false] {
            let mut app = crate::app::tests::phase_c_support::setup_app();
            app.settings.sidecar_backup_enabled = true;
            let folder_a = app.tmp.path().join("a");
            let folder_b = app.tmp.path().join("b");
            std::fs::create_dir_all(&folder_a).unwrap();
            std::fs::create_dir_all(&folder_b).unwrap();
            let path_a = folder_a.join("page.png");
            let path_b = folder_b.join("page.png");
            std::fs::write(&path_a, b"a").unwrap();
            std::fs::write(&path_b, b"b").unwrap();
            app.items = vec![
                crate::grid_item::GridItem::Image(path_a.clone()),
                crate::grid_item::GridItem::Image(path_b.clone()),
            ];
            app.image_metas = vec![None, None];
            app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending; 2];
            let target_a = app.page_adjustment_target_for_idx(0).unwrap();
            let target_b = app.page_adjustment_target_for_idx(1).unwrap();
            let before = document("a-before");
            let after = document("a-after");
            let sibling = document("b-unchanged");
            app.set_local_adjust_layers_for_target(&target_a, before.clone());
            app.set_local_adjust_layers_for_target(&target_b, sibling.clone());
            app.set_local_adjust_layers_for_target_with_undo(
                &target_a,
                before.clone(),
                after.clone(),
                "stable local".into(),
            );
            let UndoEntry::LocalAdjustment { changes, .. } = app.meta_undo.peek_undo().unwrap()
            else {
                panic!("local entry expected");
            };
            assert_eq!(changes[0].target.page_key, target_a.page_key);
            assert_eq!(changes[0].target.idx_hint, PageIndexHint::Unresolved);

            // Simulate an adopted projection: B reuses A's old index, while A
            // either moves to another slot or is no longer in this list.
            app.items = vec![crate::grid_item::GridItem::Image(path_b)];
            if resident {
                app.items.push(crate::grid_item::GridItem::Image(path_a));
            }
            app.local_adjust_page_layers.clear();
            app.local_adjust_pages.clear();
            app.set_local_adjust_layers_for_idx_memory_only(0, sibling.clone());
            if resident {
                app.set_local_adjust_layers_for_idx_memory_only(1, after.clone());
            }

            app.apply_meta_undo();
            app.finish_local_adjust_writes();
            let db = crate::local_adjust_db::LocalAdjustDb::open_at(
                &app.tmp.path().join("local_adjust.db"),
            )
            .unwrap();
            assert_saved_document(&app, &db, &target_a, &before);
            assert_saved_document(&app, &db, &target_b, &sibling);
            assert_eq!(app.local_adjust_page_layers.get(&0), Some(&sibling));
            if resident {
                assert_eq!(app.local_adjust_page_layers.get(&1), Some(&before));
            }
            assert_eq!(app.meta_undo.redo_len(), 1);

            app.apply_meta_redo();
            app.finish_local_adjust_writes();
            assert_saved_document(&app, &db, &target_a, &after);
            assert_saved_document(&app, &db, &target_b, &sibling);
            assert_eq!(app.local_adjust_page_layers.get(&0), Some(&sibling));
            if resident {
                assert_eq!(app.local_adjust_page_layers.get(&1), Some(&after));
            }
            assert_eq!(app.meta_undo.undo_len(), 1);
        }
    }

    #[test]
    fn local_restore_targets_resolve_duplicate_and_absent_keys_in_current_list() {
        let mut app = crate::app::tests::phase_c_support::setup_app();
        let path_a = app.tmp.path().join("a.png");
        let path_b = app.tmp.path().join("b.png");
        app.items = vec![
            crate::grid_item::GridItem::Image(path_a.clone()),
            crate::grid_item::GridItem::Image(path_b.clone()),
        ];
        let target_a = app.page_adjustment_target_for_idx(0).unwrap();
        let target_b = app.page_adjustment_target_for_idx(1).unwrap();
        let mut changes = vec![target_a, target_b]
            .into_iter()
            .map(|target| LocalAdjustmentChange {
                target,
                before: document("before"),
                after: document("after"),
            })
            .collect::<Vec<_>>();
        app.items = vec![
            crate::grid_item::GridItem::Image(path_a.clone()),
            crate::grid_item::GridItem::Image(path_a),
        ];
        app.resolve_local_restore_targets(&mut changes);
        assert_eq!(changes[0].target.idx_hint, PageIndexHint::Unresolved);
        assert_eq!(changes[1].target.idx_hint, PageIndexHint::Absent);
    }

    #[test]
    fn local_undo_capture_without_page_key_does_not_push_history() {
        let mut app = crate::app::tests::phase_c_support::setup_app();
        app.capture_local_adjustment_undo(
            0,
            document("before"),
            document("after"),
            "absent".into(),
        );
        assert_eq!(app.meta_undo.undo_len(), 0);
    }
}

#[cfg(test)]
mod rating_origin_tests {
    use super::*;

    fn change(path: PathBuf) -> RatingChange {
        RatingChange {
            path_key: crate::adjustment_db::normalize_path(&path),
            source_path: path,
            meta: None,
            xmp_target: None,
            before: 3,
            after: 4,
        }
    }

    #[test]
    fn tag_maintenance_preserves_rating_and_adjustment_history_but_blocks_tag_restores() {
        let mut app = crate::app::tests::phase_c_support::setup_app();
        let path = app.tmp.path().join("maintenance.jpg");
        let key = crate::adjustment_db::normalize_path(&path);
        app.rating_db.as_ref().unwrap().set(&key, 4).unwrap();
        app.push_rating_undo_entry(vec![change(path.clone())], "rating".into());
        let (_sender, receiver) = std::sync::mpsc::channel();
        app.tag_maintenance_rx = Some(receiver);
        app.apply_meta_undo();
        assert_eq!(app.rating_db.as_ref().unwrap().get(&key), 3);
        assert_eq!(app.meta_undo.redo_len(), 1);
        app.apply_meta_redo();
        assert_eq!(app.rating_db.as_ref().unwrap().get(&key), 4);
        assert_eq!(app.meta_undo.undo_len(), 1);

        let before = app.settings.global_preset.clone();
        let mut after = before.clone();
        after.brightness = before.brightness + 5.0;
        app.settings.global_preset = after.clone();
        app.push_adjustment_undo_entry(
            vec![AdjustmentChange {
                scope: AdjustUndoScope::Global,
                before: Some(before.clone()),
                after: Some(after.clone()),
            }],
            "adjustment".into(),
        );
        app.apply_meta_undo();
        assert_eq!(app.settings.global_preset, before);
        app.apply_meta_redo();
        assert_eq!(app.settings.global_preset, after);

        app.push_tag_undo_entry(
            vec![TagChange {
                path,
                tag_sidecar: None,
                before: vec![],
                after: vec!["#tag".into()],
            }],
            "tag".into(),
        );
        let undo_count = app.meta_undo.undo_len();
        app.apply_meta_undo();
        assert_eq!(app.meta_undo.undo_len(), undo_count);
        assert!(matches!(
            app.meta_undo.peek_undo(),
            Some(UndoEntry::Tag { .. })
        ));
        assert!(app.tag_write_handle.is_none());
        let tag = app.meta_undo.pop_undo().unwrap();
        app.meta_undo.push_redo(tag);
        app.apply_meta_redo();
        assert_eq!(app.meta_undo.redo_len(), 1);
        assert!(matches!(
            app.meta_undo.peek_redo(),
            Some(UndoEntry::Tag { .. })
        ));
        assert!(app.tag_write_handle.is_none());
    }

    #[test]
    fn rating_undo_captures_origin_before_reader_moves() {
        let mut app = crate::app::tests::phase_c_support::setup_app();
        let path = app.tmp.path().join("origin.jpg");
        app.items = vec![crate::grid_item::GridItem::Image(path.clone())];
        app.visible_indices = vec![0];
        app.selected = Some(0);
        app.fullscreen_idx = Some(0);
        app.viewer_presentation = crate::app::ViewerPresentation::Fullscreen;
        let expected = app.capture_rating_origin();
        assert!(expected.is_some());
        app.push_rating_undo_entry(vec![change(path)], "rating".into());
        app.fullscreen_idx = None;
        let UndoEntry::Rating { origin, .. } = app.meta_undo.peek_undo().unwrap() else {
            panic!("rating entry expected");
        };
        assert_eq!(origin, &expected);
    }

    #[test]
    fn automatic_rating_move_retains_rating_stacks_and_ends_tag_cleanup() {
        let mut app = crate::app::tests::phase_c_support::setup_app();
        let path = app.tmp.path().join("retained.jpg");
        app.push_rating_undo_entry(vec![change(path.clone())], "rating redo".into());
        let redo = app.meta_undo.pop_undo().unwrap();
        app.push_rating_undo_entry(vec![change(path.clone())], "rating undo".into());
        app.push_tag_undo_entry(
            vec![TagChange {
                path,
                tag_sidecar: None,
                before: vec![],
                after: vec!["tag".into()],
            }],
            "tag".into(),
        );
        app.meta_undo.push_redo(redo);
        app.register_pending_tag_op(1, "pending tag".into(), 1);
        app.clear_meta_undo_for_rating_move();
        assert_eq!(app.meta_undo.undo_len(), 1);
        assert_eq!(app.meta_undo.redo_len(), 1);
        assert!(matches!(
            app.meta_undo.peek_undo(),
            Some(UndoEntry::Rating { .. })
        ));
        assert!(matches!(
            app.meta_undo.peek_redo(),
            Some(UndoEntry::Rating { .. })
        ));
        assert!(app.pending_tag_undos.is_empty());
        app.clear_meta_undo();
        assert_eq!(app.meta_undo.undo_len(), 0);
        assert_eq!(app.meta_undo.redo_len(), 0);
    }

    #[test]
    fn failed_rating_origin_dispatch_keeps_entry_on_same_stack() {
        let mut app = crate::app::tests::phase_c_support::setup_app();
        let path = app.tmp.path().join("failed-origin.jpg");
        app.items = vec![crate::grid_item::GridItem::Image(path.clone())];
        app.visible_indices = vec![0];
        app.selected = Some(0);
        app.fullscreen_idx = Some(0);
        app.viewer_presentation = crate::app::ViewerPresentation::Fullscreen;
        let expected = app.capture_rating_origin();
        app.push_rating_undo_entry(vec![change(path)], "rating".into());
        app.rating_db = None;
        let generation = app.rating_session_write_generation;
        app.apply_meta_undo();
        assert_eq!(app.meta_undo.undo_len(), 1);
        assert_eq!(app.meta_undo.redo_len(), 0);
        let UndoEntry::Rating { origin, .. } = app.meta_undo.peek_undo().unwrap() else {
            panic!("failed Undo must retain rating origin");
        };
        assert_eq!(origin, &expected);
        let redo = app.meta_undo.pop_undo().unwrap();
        app.meta_undo.push_redo(redo);
        app.apply_meta_redo();
        assert_eq!(app.meta_undo.undo_len(), 0);
        assert_eq!(app.meta_undo.redo_len(), 1);
        let UndoEntry::Rating { origin, .. } = app.meta_undo.peek_redo().unwrap() else {
            panic!("failed Redo must retain rating origin");
        };
        assert_eq!(origin, &expected);
        assert_eq!(app.rating_session_write_generation, generation);
        assert_eq!(app.fullscreen_idx, Some(0));
    }
}

// ── 操作キャプチャ ──────────────────────────────────────────────────
//
// レーティング/タグ操作の **直前** に呼ぶ snapshot ヘルパー。各操作のエントリポイント
// (`apply_rating_to_selection` 等) から呼ばれる。

impl App {
    /// レーティング操作をスタックに積むためのスナップショットを作る。
    /// `records` は (idx, before, after) の列。`before == after` は呼び出し側で
    /// 弾いていなくても [`Self::push_rating_undo_entry`] が落としてくれる。
    pub(crate) fn capture_rating_undo(&mut self, records: Vec<(usize, u8, u8)>, summary: String) {
        let mut changes = Vec::with_capacity(records.len());
        for (idx, before, after) in records {
            let Some(path_key) = self.rating_path_key(idx) else {
                continue;
            };
            let Some(source_path) = self.rating_source_path(idx) else {
                continue;
            };
            changes.push(RatingChange {
                path_key,
                source_path,
                meta: self.rating_meta_for_idx(idx),
                xmp_target: self.rating_xmp_target_for_idx(idx),
                before,
                after,
            });
        }
        self.push_rating_undo_entry(changes, summary);
    }

    /// **保存先を名指しで** Undo を積む。
    ///
    /// リングは開いた時点の保存先を持ち回る。ここで「いまのフォルダ」を引き直すと、
    /// 別の窓のフォルダ宛てに、操作した窓の変更前値を記録してしまう。Undo しても
    /// どちらも元へ戻らない (v3.5.0 レビュー N01 / Q01)。
    pub(crate) fn capture_container_rating_undo_for_target(
        &mut self,
        path_key: &str,
        source_path: &std::path::Path,
        meta: &crate::rating_db::RatingMeta,
        before: u8,
        after: u8,
    ) {
        let path_key = path_key.to_string();
        let source_path = source_path.to_path_buf();
        let meta = meta.clone();
        let summary = if after == 0 {
            "コンテナの★解除".to_string()
        } else {
            format!("コンテナを★{after}")
        };
        let origin = self.capture_rating_origin().map(|mut origin| {
            origin.target = crate::rating_membership::RatingOriginTarget::ValueOnly;
            origin
        });
        self.push_rating_undo_entry_with_origin(
            vec![RatingChange {
                path_key,
                source_path,
                meta: Some(meta),
                xmp_target: None,
                before,
                after,
            }],
            summary,
            origin,
        );
    }

    /// タグ操作の **直前** に呼ぶ optimistic UI 更新。`paths` の各ファイルについて
    /// 現在の `tags_cache` 値から「操作後の期待状態」を `after_for` で計算し、
    /// **キャッシュだけ** 先に更新する (UI バッジを即時反映するため)。
    ///
    /// **Undo entry はここでは push しない** (Codex P3 完全対応)。Undo entry は
    /// `register_pending_tag_op` + worker 結果集計を経由して、worker が読み出した
    /// **実 disk 状態** を `before` に持つ形で `poll_tag_write_results` が確定させる。
    /// これで stale cache + Ctrl+Z 連打で他タグを破壊するシナリオを排除する。
    ///
    /// tags_cache に値が無い path は楽観更新だけスキップ (worker 結果到着時の通常パスで
    /// cache が初期化される)。
    pub(crate) fn optimistic_update_tags_cache(
        &mut self,
        paths: &[PathBuf],
        mut after_for: impl FnMut(&[String]) -> Vec<String>,
    ) {
        for p in paths {
            let key = crate::adjustment_db::normalize_path(p);
            let Some(before) = self.tags_cache.get(&key).cloned() else {
                continue;
            };
            let after = after_for(&before);
            self.set_tags_cache_entry(key, after);
        }
    }

    /// 1 トランザクション分の `PendingTagUndo` を `pending_tag_undos` に登録する。
    /// `tx_id` は呼び出し側が `App::next_tag_tx_id` から発行する。0 は予約値なので使えない。
    pub(crate) fn register_pending_tag_op(
        &mut self,
        tx_id: u64,
        summary: String,
        expected_total: usize,
    ) {
        debug_assert!(tx_id != 0, "tx_id 0 は Undo 確定不要の予約値");
        debug_assert!(
            !self.pending_tag_undos.contains_key(&tx_id),
            "tx_id 衝突 (next_tag_tx_id の単調増加が壊れている?)"
        );
        self.pending_tag_undos.insert(
            tx_id,
            crate::app::PendingTagUndo {
                path_events: Vec::new(),
                summary,
                expected_total,
                failures: 0,
                accumulated: Vec::with_capacity(expected_total),
            },
        );
    }

    /// 新しいタグ操作の tx_id を発行する (1, 2, 3, ...)。
    pub(crate) fn next_tag_tx_id(&mut self) -> u64 {
        let id = self.next_tag_tx_id;
        self.next_tag_tx_id = self
            .next_tag_tx_id
            .checked_add(1)
            .expect("tag transaction id exhausted");
        id
    }
}
