use eframe::egui;

use crate::app::App;
use crate::app::view_trim_books::PendingViewTrimSave;
use crate::settings::FullscreenFitMode;
use crate::ui_fullscreen::SpreadPair;
use crate::ui_fullscreen::draw_icons::draw_close_icon;
use crate::view_trim::{
    MAX_VIEW_TRIM_MARGIN, ViewTrimApplyMode, ViewTrimBookPreference, ViewTrimBookSettings,
    ViewTrimBookState, ViewTrimLinkedMargins, ViewTrimMargins, ViewTrimPageOverride,
    ViewTrimSpreadSide,
};

const PANEL_W: f32 = 260.0;
const PANEL_MARGIN: f32 = 14.0;
const PANEL_TOP: f32 = 72.0;
const PANEL_MIN_H: f32 = 250.0;
const PANEL_MAX_H: f32 = 560.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OriginalViewTrimAction {
    SeedPage,
    DetectBook,
    DetectPage,
}

/// A single existing source load owns the action. If its partner is still
/// loading, that same value moves to the partner's pending/upload purpose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OriginalViewTrimRequest {
    pub(crate) requested_fs_idx: usize,
    pub(crate) spread_pair: SpreadPair,
    pub(crate) action: OriginalViewTrimAction,
    state_fingerprint: u64,
}

pub(crate) struct PendingViewTrimTransfer {
    pub(crate) batch: crate::view_trim_db::ViewTrimWriteBatch,
    pub(crate) dirty_page_indices: Vec<usize>,
    // From publication until the worker writes (or the draft is restored). The
    // FIFO read must not adopt a DB snapshot in the handoff gap.
    book_write: Option<crate::page_edit_write_epoch::EditWriteGuard<'static>>,
    book_save: Option<crate::book_composition::PendingViewTrimBookSave>,
}

impl PendingViewTrimTransfer {
    pub(crate) fn detached_write(&self) -> crate::view_trim_db::DetachedViewTrimWrite {
        crate::view_trim_db::DetachedViewTrimWrite {
            batch: self.batch.clone(),
            ticket: self.book_save.clone(),
        }
    }
}

fn panel_outer_height(full_rect: egui::Rect, panel_pos: egui::Pos2) -> f32 {
    (full_rect.bottom() - panel_pos.y - PANEL_MARGIN).clamp(PANEL_MIN_H, PANEL_MAX_H)
}

fn linked_from_detected(
    left: Option<ViewTrimMargins>,
    right: Option<ViewTrimMargins>,
) -> Option<ViewTrimLinkedMargins> {
    if left.is_none() && right.is_none() {
        return None;
    }
    let l = left.unwrap_or_default().clamped();
    let r = right.unwrap_or_default().clamped();
    let linked = ViewTrimLinkedMargins {
        top: l.top.min(r.top),
        bottom: l.bottom.min(r.bottom),
        inner: l.right.min(r.left),
        outer: l.left.min(r.right),
    }
    .clamped();
    (!linked.is_zero()).then_some(linked)
}

fn page_override_from_display_bbox(bbox: Option<egui::Rect>) -> ViewTrimPageOverride {
    ViewTrimPageOverride::from_margins(bbox.map(ViewTrimMargins::from_bbox).unwrap_or_default())
}

fn page_overrides_from_auto_spread_bboxes(
    left: Option<egui::Rect>,
    right: Option<egui::Rect>,
) -> (ViewTrimPageOverride, ViewTrimPageOverride) {
    let (left, right) = crate::view_trim::harmonize_spread_auto_bboxes(left, right);
    (
        page_override_from_display_bbox(left),
        page_override_from_display_bbox(right),
    )
}

/// ページ範囲を選んだときの編集値を解決する唯一の優先順位。
///
/// 保存済み個別値が正本で、未作成のページだけ自動検出値、最後に本全体値を初期値として使う。
/// 見開きでは保存時の左右 semantics を現在の表示側へ変換してから返す。
fn resolve_page_override_for_scope(
    existing: Option<ViewTrimPageOverride>,
    book_fallback: ViewTrimMargins,
    auto_seed: Option<ViewTrimPageOverride>,
    spread_side: Option<ViewTrimSpreadSide>,
) -> ViewTrimPageOverride {
    let page_override = existing
        .or(auto_seed)
        .unwrap_or_else(|| ViewTrimPageOverride::from_margins(book_fallback));
    spread_side
        .map(|side| page_override.for_spread_side(side))
        .unwrap_or(page_override)
}

fn book_spread_margins(book: ViewTrimBookSettings, side: ViewTrimSpreadSide) -> ViewTrimMargins {
    if book.spread_separate {
        match side {
            ViewTrimSpreadSide::Left => book.spread_left,
            ViewTrimSpreadSide::Right => book.spread_right,
        }
    } else {
        book.spread_linked.margins_for(side)
    }
}

fn enabled_page_override(
    page_override: Option<ViewTrimPageOverride>,
) -> Option<ViewTrimPageOverride> {
    page_override.filter(|page_override| page_override.enabled)
}

fn view_trim_page_scope_selected(
    page_overrides: &std::collections::HashMap<usize, ViewTrimPageOverride>,
    editor_root_idx: usize,
    spread_pair: SpreadPair,
) -> bool {
    match spread_pair {
        SpreadPair::Single => {
            enabled_page_override(page_overrides.get(&editor_root_idx).copied()).is_some()
        }
        SpreadPair::Double { left, right } => {
            enabled_page_override(page_overrides.get(&left).copied()).is_some()
                || enabled_page_override(page_overrides.get(&right).copied()).is_some()
        }
    }
}

fn page_override_for_editor(
    existing: Option<ViewTrimPageOverride>,
    book_fallback: ViewTrimMargins,
    spread_side: Option<ViewTrimSpreadSide>,
) -> ViewTrimPageOverride {
    let existing = enabled_page_override(existing);
    let mut page_override =
        resolve_page_override_for_scope(existing, book_fallback, None, spread_side);
    page_override.enabled = existing.is_some();
    page_override
}

fn page_spread_separate_from_overrides(
    left: Option<ViewTrimPageOverride>,
    right: Option<ViewTrimPageOverride>,
    book_fallback: bool,
) -> bool {
    let enabled = [enabled_page_override(left), enabled_page_override(right)];
    if enabled.iter().all(Option::is_none) {
        book_fallback
    } else {
        enabled
            .into_iter()
            .flatten()
            .any(|page_override| page_override.spread_side.is_none())
    }
}

fn store_page_scope_overrides(
    page_overrides: &mut std::collections::HashMap<usize, ViewTrimPageOverride>,
    dirty_page_overrides: &mut std::collections::HashSet<usize>,
    editor_root_idx: usize,
    spread_pair: SpreadPair,
    page_single: ViewTrimPageOverride,
    page_left: ViewTrimPageOverride,
    page_right: ViewTrimPageOverride,
    spread_separate: bool,
) {
    match spread_pair {
        SpreadPair::Single => {
            if page_single.enabled {
                page_overrides.insert(editor_root_idx, page_single);
                dirty_page_overrides.insert(editor_root_idx);
            }
        }
        SpreadPair::Double { left, right } => {
            let mut stored_left = page_left;
            let mut stored_right = page_right;
            if spread_separate {
                stored_left.spread_side = None;
                stored_right.spread_side = None;
            }
            if stored_left.enabled {
                page_overrides.insert(left, stored_left);
                dirty_page_overrides.insert(left);
            }
            if stored_right.enabled {
                page_overrides.insert(right, stored_right);
                dirty_page_overrides.insert(right);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section1373_pending_trim_flush_and_removal_reject_only_undo_without_dropping_drafts() {
        for undo_pending in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let root = app.tmp.path().join("trim-append-books");
            let folder = root.join("book");
            std::fs::create_dir_all(&folder).unwrap();
            let mut builder =
                crate::book_append_undo::AppendReceiptBuilder::begin(&root, &folder, "book".into())
                    .unwrap();
            let page = folder.join("0001_page.jpg");
            std::fs::write(&page, b"generated page").unwrap();
            builder.record(&page).unwrap();
            let receipt = crate::book_append_undo::BookAppendUndoReceipt {
                files: builder.finish().unwrap(),
                operation_id: 1,
                source_context: app.virtual_list_context_id(),
                accepted_revision: app.book_append_undo_revision,
            };
            app.book_append_undo_receipt = Some(receipt.clone());
            app.items = vec![crate::grid_item::GridItem::Image(page)];
            let override_value = ViewTrimPageOverride::from_margins(ViewTrimMargins {
                top: 0.15,
                ..Default::default()
            });
            app.view_trim_page_overrides.insert(0, override_value);
            app.view_trim_dirty_page_overrides.insert(0);
            app.view_trim_save_pending =
                crate::app::view_trim_books::PendingViewTrimSave::CurrentBook;
            let (_tx, rx) = std::sync::mpsc::channel();
            app.book_op_pending = Some(crate::books::BookOpPending {
                shelf_scope: None,
                rx,
                intent: if undo_pending {
                    crate::books::BookOpIntent::UndoAppend { receipt }
                } else {
                    crate::books::BookOpIntent::SourceMutation
                },
            });
            let revision = app.book_append_undo_revision;
            app.persist_pending_view_trim_state();
            app.remove_view_trim_page_overrides_for_spread(0, SpreadPair::Single);
            if undo_pending {
                assert!(app.view_trim_save_pending.is_pending());
                assert!(app.view_trim_dirty_page_overrides.contains(&0));
                assert_eq!(app.view_trim_page_overrides.get(&0), Some(&override_value));
                assert_eq!(app.book_append_undo_revision, revision);
            } else {
                assert!(!app.view_trim_save_pending.is_pending());
                assert!(app.view_trim_dirty_page_overrides.is_empty());
                assert!(!app.view_trim_page_overrides.contains_key(&0));
                assert!(app.book_append_undo_revision > revision);
                assert!(app.book_append_undo_receipt.is_none());
            }
        }
    }

    fn assert_close(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 1e-6,
            "actual={actual}, expected={expected}"
        );
    }

    #[test]
    fn page_linked_margins_map_inner_and_outer_to_spread_sides() {
        let mut left = ViewTrimPageOverride::default();
        let mut right = ViewTrimPageOverride::default();
        let linked = ViewTrimLinkedMargins {
            top: 0.01,
            bottom: 0.02,
            inner: 0.08,
            outer: 0.03,
        };

        set_page_spread_linked_margins(&mut left, &mut right, linked);

        assert!(left.enabled);
        assert!(right.enabled);
        assert_close(left.margins.left, 0.03);
        assert_close(left.margins.right, 0.08);
        assert_close(right.margins.left, 0.08);
        assert_close(right.margins.right, 0.03);
        assert_close(left.margins.top, 0.01);
        assert_close(right.margins.bottom, 0.02);
        assert_eq!(left.spread_side, Some(ViewTrimSpreadSide::Left));
        assert_eq!(right.spread_side, Some(ViewTrimSpreadSide::Right));
    }

    #[test]
    fn page_switch_to_linked_preserves_inner_and_outer_semantics() {
        let mut left = ViewTrimPageOverride::from_margins(ViewTrimMargins {
            left: 0.02,
            top: 0.04,
            right: 0.08,
            bottom: 0.10,
        });
        let mut right = ViewTrimPageOverride::from_margins(ViewTrimMargins {
            left: 0.12,
            top: 0.06,
            right: 0.16,
            bottom: 0.14,
        });

        set_page_spread_separate(&mut left, &mut right, false);

        assert_close(left.margins.left, 0.09);
        assert_close(left.margins.right, 0.10);
        assert_close(right.margins.left, 0.10);
        assert_close(right.margins.right, 0.09);
        assert_close(left.margins.top, 0.05);
        assert_close(right.margins.top, 0.05);
        assert_close(left.margins.bottom, 0.12);
        assert_close(right.margins.bottom, 0.12);
        assert_eq!(left.spread_side, Some(ViewTrimSpreadSide::Left));
        assert_eq!(right.spread_side, Some(ViewTrimSpreadSide::Right));
    }

    #[test]
    fn page_switch_to_separate_clears_spread_side_semantics() {
        let mut left = ViewTrimPageOverride::from_spread_margins(
            ViewTrimMargins {
                left: 0.02,
                top: 0.04,
                right: 0.08,
                bottom: 0.10,
            },
            ViewTrimSpreadSide::Left,
        );
        let mut right = ViewTrimPageOverride::from_spread_margins(
            ViewTrimMargins {
                left: 0.12,
                top: 0.06,
                right: 0.16,
                bottom: 0.14,
            },
            ViewTrimSpreadSide::Right,
        );

        set_page_spread_separate(&mut left, &mut right, true);

        assert_eq!(left.spread_side, None);
        assert_eq!(right.spread_side, None);
    }

    #[test]
    fn linked_auto_detect_uses_less_aggressive_shared_margins() {
        let linked = linked_from_detected(
            Some(ViewTrimMargins {
                left: 0.02,
                top: 0.12,
                right: 0.08,
                bottom: 0.07,
            }),
            Some(ViewTrimMargins {
                left: 0.04,
                top: 0.03,
                right: 0.10,
                bottom: 0.15,
            }),
        )
        .unwrap();

        assert_close(linked.top, 0.03);
        assert_close(linked.bottom, 0.07);
        assert_close(linked.inner, 0.04);
        assert_close(linked.outer, 0.02);
    }

    #[test]
    fn linked_auto_detect_requires_safe_margins_for_both_pages() {
        let linked = linked_from_detected(
            Some(ViewTrimMargins {
                left: 0.02,
                top: 0.12,
                right: 0.08,
                bottom: 0.07,
            }),
            None,
        );

        assert!(linked.is_none());
    }

    #[test]
    fn page_apply_seed_from_auto_spread_freezes_displayed_auto_trim() {
        let left_bbox = egui::Rect::from_min_max(egui::pos2(0.02, 0.12), egui::pos2(0.92, 0.93));
        let right_bbox = egui::Rect::from_min_max(egui::pos2(0.06, 0.03), egui::pos2(0.98, 0.84));

        let (left, right) =
            page_overrides_from_auto_spread_bboxes(Some(left_bbox), Some(right_bbox));

        assert!(left.enabled);
        assert!(right.enabled);
        assert_close(left.margins.left, 0.02);
        assert_close(left.margins.right, 0.08);
        assert_close(right.margins.left, 0.06);
        assert_close(right.margins.right, 0.02);
        assert_close(left.margins.top, 0.03);
        assert_close(right.margins.top, 0.03);
        assert_close(left.margins.bottom, 0.07);
        assert_close(right.margins.bottom, 0.07);
    }

    #[test]
    fn page_scope_reselection_restores_existing_single_override() {
        let saved = ViewTrimPageOverride::from_margins(ViewTrimMargins {
            left: 0.11,
            top: 0.04,
            right: 0.07,
            bottom: 0.03,
        });
        let changed_book = ViewTrimMargins {
            left: 0.02,
            ..Default::default()
        };

        let restored = resolve_page_override_for_scope(Some(saved), changed_book, None, None);

        assert_eq!(restored, saved);
    }

    #[test]
    fn book_edit_on_other_page_does_not_change_page_override() {
        let original_page = ViewTrimPageOverride::from_margins(ViewTrimMargins {
            left: 0.13,
            bottom: 0.06,
            ..Default::default()
        });
        let book_after_other_page_edit = ViewTrimMargins {
            top: 0.09,
            right: 0.08,
            ..Default::default()
        };

        let restored = resolve_page_override_for_scope(
            Some(original_page),
            book_after_other_page_edit,
            None,
            None,
        );

        assert_eq!(restored, original_page);
    }

    #[test]
    fn page_scope_reselection_restores_double_overrides() {
        let left = ViewTrimPageOverride::from_spread_margins(
            ViewTrimMargins {
                left: 0.03,
                top: 0.04,
                right: 0.12,
                bottom: 0.05,
            },
            ViewTrimSpreadSide::Left,
        );
        let right = ViewTrimPageOverride::from_spread_margins(
            ViewTrimMargins {
                left: 0.14,
                top: 0.06,
                right: 0.02,
                bottom: 0.07,
            },
            ViewTrimSpreadSide::Right,
        );

        let restored_left = resolve_page_override_for_scope(
            Some(left),
            ViewTrimMargins::default(),
            None,
            Some(ViewTrimSpreadSide::Left),
        );
        let restored_right = resolve_page_override_for_scope(
            Some(right),
            ViewTrimMargins::default(),
            None,
            Some(ViewTrimSpreadSide::Right),
        );

        assert_eq!(restored_left, left);
        assert_eq!(restored_right, right);
    }

    #[test]
    fn auto_page_seed_never_overwrites_existing_override() {
        let saved = ViewTrimPageOverride::from_margins(ViewTrimMargins {
            left: 0.05,
            top: 0.03,
            ..Default::default()
        });
        let auto_seed = ViewTrimPageOverride::from_margins(ViewTrimMargins {
            left: 0.18,
            top: 0.17,
            right: 0.16,
            bottom: 0.15,
        });

        let restored = resolve_page_override_for_scope(
            Some(saved),
            ViewTrimMargins::default(),
            Some(auto_seed),
            None,
        );

        assert_eq!(restored, saved);
        assert_eq!(
            resolve_page_override_for_scope(
                None,
                ViewTrimMargins::default(),
                Some(auto_seed),
                None,
            ),
            auto_seed
        );
    }

    #[test]
    fn page_scope_selection_is_derived_from_enabled_override() {
        let editor_root_idx = 12;
        let mut page_overrides = std::collections::HashMap::new();
        page_overrides.insert(
            editor_root_idx,
            ViewTrimPageOverride::from_margins(ViewTrimMargins::default()),
        );

        assert!(view_trim_page_scope_selected(
            &page_overrides,
            editor_root_idx,
            SpreadPair::Single,
        ));
        page_overrides.get_mut(&editor_root_idx).unwrap().enabled = false;
        assert!(!view_trim_page_scope_selected(
            &page_overrides,
            editor_root_idx,
            SpreadPair::Single,
        ));
    }

    #[test]
    fn page_scope_edit_with_distinct_fullscreen_idx_stores_only_page_override() {
        let editor_root_idx = 12;
        let fullscreen_idx = 4;
        let book = ViewTrimBookSettings {
            enabled: true,
            single: ViewTrimMargins {
                left: 0.02,
                ..Default::default()
            },
            ..Default::default()
        };
        let original_book = book;
        let page = ViewTrimPageOverride::from_margins(ViewTrimMargins {
            top: 0.11,
            right: 0.07,
            ..Default::default()
        });
        let mut page_overrides = std::collections::HashMap::new();
        let mut dirty = std::collections::HashSet::new();

        assert_ne!(editor_root_idx, fullscreen_idx);
        store_page_scope_overrides(
            &mut page_overrides,
            &mut dirty,
            editor_root_idx,
            SpreadPair::Single,
            page,
            ViewTrimPageOverride::default(),
            ViewTrimPageOverride::default(),
            false,
        );

        assert_eq!(book, original_book);
        assert_eq!(page_overrides.get(&editor_root_idx), Some(&page));
        assert!(dirty.contains(&editor_root_idx));
        assert!(!page_overrides.contains_key(&fullscreen_idx));
    }

    #[test]
    fn page_scope_selection_follows_overrides_across_navigation() {
        let old_editor_root_idx = 12;
        let new_editor_root_idx = 13;
        let page_overrides = std::collections::HashMap::from([(
            old_editor_root_idx,
            ViewTrimPageOverride::from_margins(ViewTrimMargins::default()),
        )]);

        // 旧仕様の「移動したら一時スコープを解除」ではなく、各ページの保存行から
        // 毎回導出するため、戻ったときは選択操作なしで Page に戻る。
        assert!(view_trim_page_scope_selected(
            &page_overrides,
            old_editor_root_idx,
            SpreadPair::Single,
        ));
        assert!(!view_trim_page_scope_selected(
            &page_overrides,
            new_editor_root_idx,
            SpreadPair::Single,
        ));
        assert!(view_trim_page_scope_selected(
            &page_overrides,
            old_editor_root_idx,
            SpreadPair::Single,
        ));
    }

    #[test]
    fn double_page_scope_stores_and_restores_both_sides_after_navigation() {
        let left_idx = 20;
        let right_idx = 21;
        let left = ViewTrimPageOverride::from_spread_margins(
            ViewTrimMargins {
                left: 0.03,
                top: 0.04,
                right: 0.12,
                bottom: 0.05,
            },
            ViewTrimSpreadSide::Left,
        );
        let right = ViewTrimPageOverride::from_spread_margins(
            ViewTrimMargins {
                left: 0.14,
                top: 0.06,
                right: 0.02,
                bottom: 0.07,
            },
            ViewTrimSpreadSide::Right,
        );
        let mut page_overrides = std::collections::HashMap::new();
        let mut dirty = std::collections::HashSet::new();

        store_page_scope_overrides(
            &mut page_overrides,
            &mut dirty,
            left_idx,
            SpreadPair::Double {
                left: left_idx,
                right: right_idx,
            },
            ViewTrimPageOverride::default(),
            left,
            right,
            false,
        );
        let restored_left = resolve_page_override_for_scope(
            page_overrides.get(&left_idx).copied(),
            ViewTrimMargins::default(),
            None,
            Some(ViewTrimSpreadSide::Left),
        );
        let restored_right = resolve_page_override_for_scope(
            page_overrides.get(&right_idx).copied(),
            ViewTrimMargins::default(),
            None,
            Some(ViewTrimSpreadSide::Right),
        );

        assert_eq!(restored_left, left);
        assert_eq!(restored_right, right);
        assert_eq!(
            dirty,
            std::collections::HashSet::from([left_idx, right_idx])
        );
    }

    #[test]
    fn double_page_scope_preserves_one_sided_override() {
        let left_idx = 20;
        let right_idx = 21;
        let left = ViewTrimPageOverride::from_margins(ViewTrimMargins {
            left: 0.08,
            ..Default::default()
        });
        let mut page_overrides = std::collections::HashMap::new();
        let mut dirty = std::collections::HashSet::new();

        store_page_scope_overrides(
            &mut page_overrides,
            &mut dirty,
            left_idx,
            SpreadPair::Double {
                left: left_idx,
                right: right_idx,
            },
            ViewTrimPageOverride::default(),
            left,
            ViewTrimPageOverride::default(),
            true,
        );

        assert!(view_trim_page_scope_selected(
            &page_overrides,
            left_idx,
            SpreadPair::Double {
                left: left_idx,
                right: right_idx,
            },
        ));
        assert_eq!(page_overrides.get(&left_idx), Some(&left));
        assert!(!page_overrides.contains_key(&right_idx));
        assert_eq!(dirty, std::collections::HashSet::from([left_idx]));
    }
}

fn set_book_spread_separate(book: &mut ViewTrimBookSettings, separate: bool) {
    *book = book.with_spread_separate(separate);
}

fn set_page_spread_separate(
    left: &mut ViewTrimPageOverride,
    right: &mut ViewTrimPageOverride,
    separate: bool,
) {
    if separate {
        left.spread_side = None;
        right.spread_side = None;
    } else {
        let linked = ViewTrimLinkedMargins::average_from_separate(left.margins, right.margins);
        let enabled = left.enabled || right.enabled;
        *left = ViewTrimPageOverride::from_spread_margins(
            linked.margins_for(ViewTrimSpreadSide::Left),
            ViewTrimSpreadSide::Left,
        );
        *right = ViewTrimPageOverride::from_spread_margins(
            linked.margins_for(ViewTrimSpreadSide::Right),
            ViewTrimSpreadSide::Right,
        );
        left.enabled = enabled;
        right.enabled = enabled;
    }
}

fn set_page_spread_linked_margins(
    left: &mut ViewTrimPageOverride,
    right: &mut ViewTrimPageOverride,
    linked: ViewTrimLinkedMargins,
) {
    *left = ViewTrimPageOverride::from_spread_margins(
        linked.margins_for(ViewTrimSpreadSide::Left),
        ViewTrimSpreadSide::Left,
    );
    *right = ViewTrimPageOverride::from_spread_margins(
        linked.margins_for(ViewTrimSpreadSide::Right),
        ViewTrimSpreadSide::Right,
    );
}

fn margin_slider(ui: &mut egui::Ui, group: &str, label: &str, value: &mut f32) -> bool {
    let mut pct = (*value * 100.0).clamp(0.0, MAX_VIEW_TRIM_MARGIN * 100.0);
    let changed = ui
        .add(
            crate::ui_helpers::PanelSlider::new(&mut pct, 0.0..=MAX_VIEW_TRIM_MARGIN * 100.0)
                .id_salt(("view_trim_margin", group, label))
                .text(label)
                .suffix(" %"),
        )
        .changed();
    if changed {
        *value = (pct / 100.0).clamp(0.0, MAX_VIEW_TRIM_MARGIN);
    }
    changed
}

fn margins_controls(ui: &mut egui::Ui, title: &str, margins: &mut ViewTrimMargins) -> bool {
    let mut changed = false;
    ui.label(egui::RichText::new(title).color(egui::Color32::from_gray(210)));
    changed |= margin_slider(ui, title, "上", &mut margins.top);
    changed |= margin_slider(ui, title, "下", &mut margins.bottom);
    changed |= margin_slider(ui, title, "左", &mut margins.left);
    changed |= margin_slider(ui, title, "右", &mut margins.right);
    *margins = margins.clamped();
    changed
}

fn linked_controls(ui: &mut egui::Ui, margins: &mut ViewTrimLinkedMargins) -> bool {
    let mut changed = false;
    ui.label(egui::RichText::new("見開き連動").color(egui::Color32::from_gray(210)));
    changed |= margin_slider(ui, "linked", "上", &mut margins.top);
    changed |= margin_slider(ui, "linked", "下", &mut margins.bottom);
    changed |= margin_slider(ui, "linked", "中央側", &mut margins.inner);
    changed |= margin_slider(ui, "linked", "外側", &mut margins.outer);
    *margins = margins.clamped();
    changed
}

fn close_button(ui: &mut egui::Ui) -> bool {
    let (close_rect, close_resp) =
        ui.allocate_exact_size(egui::vec2(26.0, 22.0), egui::Sense::click());
    let close_bg = if close_resp.hovered() {
        egui::Color32::from_rgba_unmultiplied(220, 80, 80, 200)
    } else {
        egui::Color32::from_rgba_unmultiplied(80, 80, 80, 120)
    };
    ui.painter().rect_filled(close_rect, 4.0, close_bg);
    draw_close_icon(ui.painter(), close_rect.center(), 8.0);
    let clicked = close_resp.clicked();
    close_resp.on_hover_text("閉じる");
    clicked
}

impl App {
    pub(crate) fn view_trim_panel_rect(&self, full_rect: egui::Rect) -> egui::Rect {
        let pos = egui::pos2(full_rect.left() + PANEL_MARGIN, full_rect.top() + PANEL_TOP);
        let h = panel_outer_height(full_rect, pos);
        egui::Rect::from_min_size(pos, egui::vec2(PANEL_W, h))
    }

    fn legacy_margin_fit_active_for_view_trim(&self) -> bool {
        matches!(
            self.settings.fullscreen_fit_mode,
            FullscreenFitMode::MarginFit
        ) || self.settings.margin_fit_enabled
    }

    pub(crate) fn resolved_view_trim_base_mode_for_idx(&self, idx: usize) -> ViewTrimApplyMode {
        crate::view_trim::resolve_view_trim_apply_mode(
            self.view_trim_book_state_for_idx(idx).preference,
            self.settings.auto_view_trim_default_enabled,
            false,
            None,
        )
    }

    pub(crate) fn effective_view_trim_apply_mode_for_idx(&self, idx: usize) -> ViewTrimApplyMode {
        // 手動設定時は enabled なページ個別行そのものを永続 Page 選択として扱い、
        // ページを表示するたび自動適用する。一時状態で「今このページを編集中か」を持つと、
        // ページ移動で個別設定が黙って無効化され、ページごとに設定を持つ意味が失われる
        // (表示トリム実装時の見落とし。2026-07-28 修正)。
        // view_trim_pages はリリース済みデータなので削除・移行はしない。旧実装では
        // 「チェックしている間だけ効く」値だった行が、以後は常に効くようになる。
        self.view_trim_apply_mode_for_state(idx, self.view_trim_book_state_for_idx(idx))
    }

    fn view_trim_apply_mode_for_state(
        &self,
        idx: usize,
        state: ViewTrimBookState,
    ) -> ViewTrimApplyMode {
        crate::view_trim::resolve_view_trim_apply_mode(
            state.preference,
            self.settings.auto_view_trim_default_enabled,
            false,
            self.view_trim_page_overrides.get(&idx).copied(),
        )
    }

    pub(crate) fn view_trim_single_bbox(&self, idx: usize) -> Option<egui::Rect> {
        self.stored_view_trim_bbox_for_idx(idx, None)
    }

    pub(crate) fn view_trim_spread_bbox(
        &self,
        idx: usize,
        side: ViewTrimSpreadSide,
    ) -> Option<egui::Rect> {
        self.stored_view_trim_bbox_for_idx(idx, Some(side))
    }

    /// 保存値からの bbox 解決は remote 表示と共有する。ここに本体専用の枝を足すと
    /// 端末側だけ違う位置で切れるので、優先順位は `view_trim::stored_view_trim_bbox`
    /// 側だけで持つ。
    fn stored_view_trim_bbox_for_idx(
        &self,
        idx: usize,
        side: Option<ViewTrimSpreadSide>,
    ) -> Option<egui::Rect> {
        let state = self.view_trim_book_state_for_idx(idx);
        let page = self.view_trim_page_overrides.get(&idx).copied();
        let mode = crate::view_trim::resolve_view_trim_apply_mode(
            state.preference,
            self.settings.auto_view_trim_default_enabled,
            false,
            page,
        );
        crate::view_trim::stored_view_trim_bbox(mode, state.book_settings, page, side)
    }

    pub(crate) fn view_trim_single_content_bbox(&mut self, idx: usize) -> Option<egui::Rect> {
        if let Some(side) = self.composed_blank_spread_side(idx) {
            return self.view_trim_spread_content_bbox(idx, side);
        }
        let state = self.view_trim_book_state_for_idx(idx);
        self.view_trim_content_bbox_for_state(idx, state, None, "single")
    }

    pub(crate) fn view_trim_spread_content_bbox(
        &mut self,
        idx: usize,
        side: ViewTrimSpreadSide,
    ) -> Option<egui::Rect> {
        let state = self.view_trim_book_state_for_idx(idx);
        self.view_trim_content_bbox_for_state(idx, state, Some(side), "spread")
    }

    fn view_trim_content_bbox_for_state(
        &mut self,
        idx: usize,
        state: ViewTrimBookState,
        side: Option<ViewTrimSpreadSide>,
        reason: &'static str,
    ) -> Option<egui::Rect> {
        let mode = self.view_trim_apply_mode_for_state(idx, state);
        match mode {
            ViewTrimApplyMode::None => None,
            ViewTrimApplyMode::Auto => self.view_trim_auto_content_bbox(idx, reason),
            ViewTrimApplyMode::Book | ViewTrimApplyMode::Page => {
                crate::view_trim::stored_view_trim_bbox(
                    mode,
                    state.book_settings,
                    self.view_trim_page_overrides.get(&idx).copied(),
                    side,
                )
            }
        }
    }

    pub(crate) fn view_trim_spread_content_bboxes(
        &mut self,
        left_idx: usize,
        right_idx: usize,
    ) -> (Option<egui::Rect>, Option<egui::Rect>) {
        let left = self.view_trim_book_state_for_idx(left_idx);
        let right = self.view_trim_book_state_for_idx(right_idx);
        if self.view_trim_apply_mode_for_state(left_idx, left) == ViewTrimApplyMode::Auto
            && self.view_trim_apply_mode_for_state(right_idx, right) == ViewTrimApplyMode::Auto
        {
            crate::view_trim::harmonize_spread_auto_bboxes(
                self.view_trim_auto_content_bbox(left_idx, "spread_pair_left"),
                self.view_trim_auto_content_bbox(right_idx, "spread_pair_right"),
            )
        } else {
            (
                self.view_trim_content_bbox_for_state(
                    left_idx,
                    left,
                    Some(ViewTrimSpreadSide::Left),
                    "spread",
                ),
                self.view_trim_content_bbox_for_state(
                    right_idx,
                    right,
                    Some(ViewTrimSpreadSide::Right),
                    "spread",
                ),
            )
        }
    }

    fn view_trim_auto_content_bbox(
        &mut self,
        idx: usize,
        reason: &'static str,
    ) -> Option<egui::Rect> {
        #[cfg(windows)]
        if let Some(window_id) = self.detached_view_trim_runtime_window_id() {
            return self.detached_view_trim_auto_content_bbox(window_id, idx, reason);
        }
        self.cached_margin_bbox(idx)
    }

    #[cfg(windows)]
    fn detached_view_trim_runtime_window_id(&self) -> Option<u64> {
        self.viewer_session_is_detached()
            .then_some(self.detached_viewer_window_id())
            .flatten()
    }

    #[cfg(windows)]
    fn detached_view_trim_auto_content_bbox(
        &mut self,
        window_id: u64,
        idx: usize,
        reason: &'static str,
    ) -> Option<egui::Rect> {
        if let Some(baked) = self.detached_window_runtime_trim_bbox(window_id, idx) {
            return baked;
        }

        self.log_detached_image_window_debug(crate::safe_format!(
            "detached_trim_bbox_fallback window_id={window_id} idx={idx} reason={reason}"
        ));

        let has_static_pixels = matches!(
            self.fs_cache.get(&idx),
            Some(crate::fs_animation::FsCacheEntry::Static { .. })
        );
        let bbox = self.cached_margin_bbox(idx);
        if has_static_pixels {
            self.set_detached_window_runtime_trim_bbox(window_id, idx, bbox, reason);
        } else {
            self.log_detached_image_window_debug(crate::safe_format!(
                "detached_trim_bbox_no_bake window_id={window_id} idx={idx} \
                 reason={reason} cause=no_static_pixels"
            ));
        }
        bbox
    }

    pub(crate) fn view_trim_active_for_display(
        &self,
        fs_idx: usize,
        spread_pair: SpreadPair,
    ) -> bool {
        match spread_pair {
            SpreadPair::Single => {
                self.resolved_view_trim_base_mode_for_idx(fs_idx) != ViewTrimApplyMode::None
            }
            SpreadPair::Double { left, right } => {
                self.resolved_view_trim_base_mode_for_idx(left) != ViewTrimApplyMode::None
                    || self.resolved_view_trim_base_mode_for_idx(right) != ViewTrimApplyMode::None
            }
        }
    }

    fn view_trim_editor_indices(
        &self,
        anchor: usize,
        pair: SpreadPair,
    ) -> impl Iterator<Item = usize> + '_ {
        let indices = match pair {
            SpreadPair::Single => [Some(anchor), None],
            SpreadPair::Double { left, right } => [Some(left), Some(right)],
        };
        indices
            .into_iter()
            .flatten()
            .filter(move |&idx| self.view_trim_same_editor_book(anchor, idx))
    }

    fn view_trim_editor_page_scope_selected(&self, anchor: usize, pair: SpreadPair) -> bool {
        if !self.view_trim_uses_source_books() {
            return view_trim_page_scope_selected(&self.view_trim_page_overrides, anchor, pair);
        }
        self.view_trim_editor_indices(anchor, pair).any(|idx| {
            enabled_page_override(self.view_trim_page_overrides.get(&idx).copied()).is_some()
        })
    }

    fn view_trim_auto_page_seed_pending_id(&self, idx: usize) -> egui::Id {
        if self.view_trim_uses_source_books() {
            egui::Id::unique((
                "view_trim_auto_page_seed_pending",
                self.edit_request_owner_context(),
                self.view_trim_source_book(idx)
                    .map(|key| crate::path_key::normalize(&key.exact)),
                idx,
            ))
        } else {
            egui::Id::unique(("view_trim_auto_page_seed_pending", idx))
        }
    }

    fn view_trim_original_state_fingerprint(&self, anchor: usize, pair: SpreadPair) -> u64 {
        use std::hash::{Hash, Hasher};
        let (left, right) = match pair {
            SpreadPair::Single => (anchor, anchor),
            SpreadPair::Double { left, right } => (left, right),
        };
        // The existing settings have float margins and therefore no Eq/Hash.
        // Only the small, currently edited scope is included; caches and raw
        // adoption are deliberately absent from this settings signature.
        let state = format!(
            "{:?}",
            (
                self.view_trim_book_state_for_idx(anchor),
                self.view_trim_book_state_for_idx(left),
                self.view_trim_book_state_for_idx(right),
                self.view_trim_uses_source_books().then(|| (
                    self.view_trim_source_book(anchor),
                    crate::page_edit_write_epoch::VIEW_TRIM_BOOK_WRITES.sample()
                )),
                self.view_trim_page_spread_separate,
                self.view_trim_page_overrides.get(&left),
                self.view_trim_page_overrides.get(&right),
            )
        );
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        state.hash(&mut hasher);
        hasher.finish()
    }

    fn view_trim_original_request_is_current(&mut self, request: OriginalViewTrimRequest) -> bool {
        let anchor = request.requested_fs_idx;
        if self.fullscreen_idx != Some(anchor)
            || self.saved_page_edits_pending()
            || !self.view_trim_source_controls_ready(anchor)
            || self.resolve_visible_spread_pair(anchor) != request.spread_pair
            || self.view_trim_original_state_fingerprint(anchor, request.spread_pair)
                != request.state_fingerprint
            || self.any_modal_dialog_open_for_fullscreen_keys()
            || self.remote_session_blocks_local_control()
            || self.fs_exclusive_view_active(anchor).is_some()
            || self.analysis_mode
            || self.erase_mode
            || self.conceal_mode
            || self.text_mode
            || self.local_adjust_mode
            || self.export_crop_mode
            || self.sns_split.is_some()
        {
            return false;
        }
        let base_mode = self.resolved_view_trim_base_mode_for_idx(anchor);
        let page = self.view_trim_editor_page_scope_selected(anchor, request.spread_pair);
        match request.action {
            OriginalViewTrimAction::SeedPage | OriginalViewTrimAction::DetectBook => {
                base_mode == ViewTrimApplyMode::Book && !page
            }
            OriginalViewTrimAction::DetectPage => page && base_mode == ViewTrimApplyMode::Book,
        }
    }

    /// Button and Auto-to-page seed share one entry, so pending original pixels
    /// cannot be mistaken for an image with no margins.
    pub(crate) fn request_view_trim_original_action(
        &mut self,
        ctx: &egui::Context,
        anchor: usize,
        pair: SpreadPair,
        action: OriginalViewTrimAction,
    ) {
        if self.book_structural_op.is_some() || !self.view_trim_source_controls_ready(anchor) {
            return;
        }
        self.cancel_original_material_entry_intents(None);
        let request = OriginalViewTrimRequest {
            requested_fs_idx: anchor,
            spread_pair: pair,
            action,
            state_fingerprint: self.view_trim_original_state_fingerprint(anchor, pair),
        };
        self.resume_view_trim_after_original(ctx, anchor, request);
    }

    fn view_trim_original_pixels_ready(&self, idx: usize) -> bool {
        matches!(
            self.fs_cache.get(&idx),
            Some(crate::fs_animation::FsCacheEntry::Static { .. })
                | Some(crate::fs_animation::FsCacheEntry::RawPreview {
                    preview: Some(_),
                    ..
                })
        )
    }

    pub(crate) fn resume_view_trim_after_original(
        &mut self,
        ctx: &egui::Context,
        _completed_idx: usize,
        request: OriginalViewTrimRequest,
    ) {
        if !self.view_trim_original_request_is_current(request) {
            return;
        }
        let anchor = request.requested_fs_idx;
        let indices = match request.spread_pair {
            SpreadPair::Single => vec![anchor],
            SpreadPair::Double { left, right } => vec![left, right],
        };
        if indices.iter().any(|&idx| {
            self.fs_entry_is_animated(idx)
                || matches!(
                    self.items.get(idx),
                    Some(
                        crate::grid_item::GridItem::Video(_) | crate::grid_item::GridItem::Audio(_)
                    )
                )
        }) {
            return;
        }
        if indices.iter().any(|idx| {
            matches!(
                self.fs_cache.get(idx),
                Some(crate::fs_animation::FsCacheEntry::Failed)
            )
        }) {
            self.show_feedback_error("画像の読み込みに失敗しました".to_string());
            return;
        }
        for &idx in &indices {
            self.ensure_original_material_for_entry(
                idx,
                crate::app::OriginalMaterialEntry::MaterialOnly,
            );
        }
        if let Some(&missing) = indices
            .iter()
            .find(|&&idx| !self.view_trim_original_pixels_ready(idx))
        {
            self.ensure_original_material_for_entry(
                missing,
                crate::app::OriginalMaterialEntry::ViewTrim { request },
            );
            ctx.request_repaint();
            return;
        }

        if !self.view_trim_prepare_draft(anchor) {
            return;
        }
        let state = self.view_trim_book_state_for_idx(anchor);
        let mut book = state.book_settings;
        let mut single = page_override_for_editor(
            self.view_trim_page_overrides.get(&anchor).copied(),
            book.single,
            None,
        );
        let (left, right) = match request.spread_pair {
            SpreadPair::Single => (anchor, anchor),
            SpreadPair::Double { left, right } => (left, right),
        };
        let mut left_page = page_override_for_editor(
            self.view_trim_page_overrides.get(&left).copied(),
            book_spread_margins(
                self.view_trim_book_state_for_idx(left).book_settings,
                ViewTrimSpreadSide::Left,
            ),
            Some(ViewTrimSpreadSide::Left),
        );
        let mut right_page = page_override_for_editor(
            self.view_trim_page_overrides.get(&right).copied(),
            book_spread_margins(
                self.view_trim_book_state_for_idx(right).book_settings,
                ViewTrimSpreadSide::Right,
            ),
            Some(ViewTrimSpreadSide::Right),
        );
        let page_separate = page_spread_separate_from_overrides(
            self.view_trim_page_overrides.get(&left).copied(),
            self.view_trim_page_overrides.get(&right).copied(),
            book.spread_separate,
        );
        let left_bbox = self.cached_margin_bbox(left);
        let right_bbox = if left == right {
            left_bbox
        } else {
            self.cached_margin_bbox(right)
        };
        let left_m = left_bbox.map(ViewTrimMargins::from_bbox);
        let right_m = right_bbox.map(ViewTrimMargins::from_bbox);
        let mut changed = false;
        let mut page_changed = false;
        match (request.action, request.spread_pair) {
            (OriginalViewTrimAction::SeedPage, SpreadPair::Single) => {
                single = resolve_page_override_for_scope(
                    enabled_page_override(self.view_trim_page_overrides.get(&anchor).copied()),
                    book.single,
                    Some(page_override_from_display_bbox(left_bbox)),
                    None,
                );
                changed = true;
                page_changed = true;
            }
            (OriginalViewTrimAction::SeedPage, SpreadPair::Double { .. }) => {
                let partner = if anchor == left { right } else { left };
                let (auto_left, auto_right) = if self.view_trim_same_editor_book(anchor, partner)
                    || self.resolved_view_trim_base_mode_for_idx(partner) == ViewTrimApplyMode::Auto
                {
                    let (left, right) =
                        page_overrides_from_auto_spread_bboxes(left_bbox, right_bbox);
                    (Some(left), Some(right))
                } else if anchor == left {
                    (Some(page_override_from_display_bbox(left_bbox)), None)
                } else {
                    (None, Some(page_override_from_display_bbox(right_bbox)))
                };
                left_page = resolve_page_override_for_scope(
                    enabled_page_override(self.view_trim_page_overrides.get(&left).copied()),
                    book_spread_margins(
                        self.view_trim_book_state_for_idx(left).book_settings,
                        ViewTrimSpreadSide::Left,
                    ),
                    auto_left,
                    Some(ViewTrimSpreadSide::Left),
                );
                right_page = resolve_page_override_for_scope(
                    enabled_page_override(self.view_trim_page_overrides.get(&right).copied()),
                    book_spread_margins(
                        self.view_trim_book_state_for_idx(right).book_settings,
                        ViewTrimSpreadSide::Right,
                    ),
                    auto_right,
                    Some(ViewTrimSpreadSide::Right),
                );
                changed = true;
                page_changed = true;
            }
            (OriginalViewTrimAction::DetectBook, SpreadPair::Single) => {
                if let Some(margins) = left_m {
                    book.single = margins;
                    changed = true;
                }
            }
            (OriginalViewTrimAction::DetectBook, SpreadPair::Double { .. }) => {
                if book.spread_separate {
                    if let Some(margins) = left_m {
                        book.spread_left = margins;
                        changed = true;
                    }
                    if let Some(margins) = right_m {
                        book.spread_right = margins;
                        changed = true;
                    }
                } else if let Some(linked) = linked_from_detected(left_m, right_m) {
                    book.spread_linked = linked;
                    changed = true;
                }
            }
            (OriginalViewTrimAction::DetectPage, SpreadPair::Single) => {
                if let Some(margins) = left_m {
                    single = ViewTrimPageOverride::from_margins(margins);
                    changed = true;
                    page_changed = true;
                }
            }
            (OriginalViewTrimAction::DetectPage, SpreadPair::Double { .. }) => {
                if page_separate {
                    if let Some(margins) = left_m {
                        left_page = ViewTrimPageOverride::from_margins(margins);
                        changed = true;
                        page_changed = true;
                    }
                    if let Some(margins) = right_m {
                        right_page = ViewTrimPageOverride::from_margins(margins);
                        changed = true;
                        page_changed = true;
                    }
                } else if let Some(linked) = linked_from_detected(left_m, right_m) {
                    set_page_spread_linked_margins(&mut left_page, &mut right_page, linked);
                    changed = true;
                    page_changed = true;
                }
            }
        }
        if !changed {
            self.show_feedback_warning("自動検出できる余白がありません".to_string());
            return;
        }
        if request.action == OriginalViewTrimAction::DetectBook {
            book.enabled = true;
        }
        self.set_view_trim_editor_state(
            anchor,
            ViewTrimBookState {
                preference: state.preference,
                book_settings: book,
            },
            true,
        );
        if page_changed {
            self.view_trim_page_spread_separate = page_separate;
            store_page_scope_overrides(
                &mut self.view_trim_page_overrides,
                &mut self.view_trim_dirty_page_overrides,
                anchor,
                request.spread_pair,
                single,
                left_page,
                right_page,
                page_separate,
            );
            for idx in indices {
                self.sync_prepared_page_edit_key_for_idx(idx);
            }
        }
        ctx.data_mut(|data| {
            data.insert_temp(self.view_trim_auto_page_seed_pending_id(anchor), false)
        });
        if !ctx.input(|input| input.pointer.primary_down()) {
            self.persist_pending_view_trim_state();
        }
        self.reanchor_continuous_reading_after_view_trim_change(anchor);
        ctx.request_repaint();
    }

    pub(crate) fn remove_view_trim_page_overrides_for_spread(
        &mut self,
        editor_root_idx: usize,
        spread_pair: SpreadPair,
    ) {
        if self.book_structural_op.is_some() {
            return;
        }
        self.cancel_original_material_entry_intents(None);
        let indices = self
            .view_trim_editor_indices(editor_root_idx, spread_pair)
            .collect::<Vec<_>>();
        if indices
            .iter()
            .any(|idx| self.view_trim_page_overrides.contains_key(idx))
            && !self.admit_book_append_followup_mutation()
        {
            return;
        }
        let removed_keys = indices
            .iter()
            .filter_map(|&idx| self.page_path_key(idx))
            .collect::<Vec<_>>();
        for idx in indices {
            self.remove_view_trim_page_override(idx);
            self.view_trim_page_overrides.remove(&idx);
            self.sync_prepared_page_edit_key_for_idx(idx);
            self.view_trim_dirty_page_overrides.remove(&idx);
        }
        if self.view_trim_db.is_some() {
            self.publish_saved_view_trim(
                None,
                removed_keys.iter().map(|key| (key.as_str(), None)),
                false,
            );
        }
    }

    pub(crate) fn persist_pending_view_trim_state(&mut self) {
        if !self.view_trim_save_pending.is_pending() {
            return;
        }
        if !self.admit_book_append_followup_mutation() {
            return;
        }
        let pending = self.pending_view_trim_transfer(false);
        self.persist_current_view_trim_book_state();
        let dirty_pages = std::mem::take(&mut self.view_trim_dirty_page_overrides);
        for idx in dirty_pages {
            if let Some(page_override) = self.view_trim_page_overrides.get(&idx).copied() {
                self.persist_view_trim_page_override(idx, page_override);
            }
        }
        self.view_trim_save_pending = PendingViewTrimSave::None;
        if self.view_trim_db.is_some()
            && let Some(pending) = pending
        {
            self.publish_saved_view_trim(
                pending
                    .batch
                    .book
                    .as_ref()
                    .map(|(key, fallback, state)| (key.as_path(), fallback.as_deref(), *state)),
                pending
                    .batch
                    .pages
                    .iter()
                    .map(|(key, value)| (key.as_str(), Some(*value))),
                false,
            );
        }
    }

    /// 明示メタ情報転送用に未保存値をメモリだけで切り離す。SQLite への書き込みは
    /// transfer worker が行う。spawn / worker preparation が失敗した場合は
    /// [`Self::restore_pending_view_trim_transfer`] で dirty 状態を戻す。
    pub(crate) fn take_pending_view_trim_transfer(&mut self) -> Option<PendingViewTrimTransfer> {
        let mut pending = self.pending_view_trim_transfer(true)?;
        pending.book_write = pending
            .batch
            .book
            .is_some()
            .then(|| crate::page_edit_write_epoch::VIEW_TRIM_BOOK_WRITES.begin());
        pending.book_save = self
            .book_composition_service
            .as_ref()
            .and_then(|service| service.register_pending_view_trim_book(&pending.batch));
        self.view_trim_dirty_page_overrides.clear();
        self.view_trim_save_pending = PendingViewTrimSave::None;
        self.publish_saved_view_trim(
            pending
                .batch
                .book
                .as_ref()
                .map(|(key, fallback, state)| (key.as_path(), fallback.as_deref(), *state)),
            pending
                .batch
                .pages
                .iter()
                .map(|(key, value)| (key.as_str(), Some(*value))),
            false,
        );
        Some(pending)
    }

    pub(crate) fn pending_view_trim_transfer(
        &self,
        sort_indices: bool,
    ) -> Option<PendingViewTrimTransfer> {
        if !self.view_trim_save_pending.is_pending() {
            return None;
        }
        let book = self
            .pending_view_trim_book()
            .map(|(key, state)| (key.exact, key.fallback, state));
        let mut dirty_page_indices = self
            .view_trim_dirty_page_overrides
            .iter()
            .copied()
            .collect::<Vec<_>>();
        // Transfers have always used sorted indices. Ordinary saves iterate
        // the dirty set directly; publish those values in that same order.
        if sort_indices {
            dirty_page_indices.sort_unstable();
        }
        let pages = dirty_page_indices
            .iter()
            .filter_map(|&idx| {
                Some((
                    self.page_path_key(idx)?,
                    *self.view_trim_page_overrides.get(&idx)?,
                ))
            })
            .collect();

        Some(PendingViewTrimTransfer {
            batch: crate::view_trim_db::ViewTrimWriteBatch { book, pages },
            dirty_page_indices,
            book_write: None,
            book_save: None,
        })
    }

    pub(crate) fn restore_pending_view_trim_transfer(&mut self, pending: PendingViewTrimTransfer) {
        if let Some(ticket) = pending.book_save {
            ticket.complete();
        }
        self.view_trim_dirty_page_overrides
            .extend(pending.dirty_page_indices);
        self.view_trim_save_pending = match pending.batch.book {
            Some((exact, fallback, state)) => {
                if !self.view_trim_uses_source_books()
                    && self
                        .spread_container_key_with_fallback()
                        .is_some_and(|current| {
                            crate::path_key::normalize(&current.exact)
                                == crate::path_key::normalize(&exact)
                        })
                {
                    PendingViewTrimSave::CurrentBook
                } else {
                    PendingViewTrimSave::source_book(
                        crate::spread_db::SpreadContainerKey { exact, fallback },
                        state,
                    )
                }
            }
            None => PendingViewTrimSave::CurrentBook,
        };
    }

    /// The toolbar button's result. Closing is always allowed.
    pub(crate) fn apply_view_trim_mode_toggle(&mut self, active: bool) {
        if active && !self.view_trim_mode {
            if self.fs_exclusive_view.is_plane_view() {
                self.show_feedback_toast("魚眼を終了してから表示トリムを編集してください".into());
                return;
            }
            if !self.admit_saved_page_edits() {
                return;
            }
        }
        self.view_trim_mode = active;
    }

    #[allow(clippy::too_many_lines)]
    pub(crate) fn draw_view_trim_controls(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        fs_idx: usize,
        spread_pair: SpreadPair,
        body_width: f32,
        body_height: f32,
    ) {
        let source_controls_ready = self.view_trim_source_controls_ready(fs_idx);
        if self.book_structural_op.is_some() || !source_controls_ready {
            ui.disable();
        }
        let is_spread = matches!(spread_pair, SpreadPair::Double { .. });
        let had_any_page_override = self
            .view_trim_editor_indices(fs_idx, spread_pair)
            .any(|idx| self.view_trim_page_overrides.contains_key(&idx));
        let page_single_existing = self.view_trim_page_overrides.get(&fs_idx).copied();
        let (page_left_existing, page_right_existing) = match spread_pair {
            SpreadPair::Double { left, right } => (
                self.view_trim_page_overrides.get(&left).copied(),
                self.view_trim_page_overrides.get(&right).copied(),
            ),
            SpreadPair::Single => (page_single_existing, page_single_existing),
        };

        let state = self.view_trim_book_state_for_idx(fs_idx);
        let mut base_apply_mode = self.resolved_view_trim_base_mode_for_idx(fs_idx);
        let page_scope_selected = self.view_trim_editor_page_scope_selected(fs_idx, spread_pair);
        let mut page_apply =
            matches!(base_apply_mode, ViewTrimApplyMode::Book) && page_scope_selected;
        let mut ui_mode = state.preference;
        let mut base_mode_changed = false;
        let mut page_spread_separate = match spread_pair {
            SpreadPair::Double { .. } if page_apply => page_spread_separate_from_overrides(
                page_left_existing,
                page_right_existing,
                state.book_settings.spread_separate,
            ),
            _ => state.book_settings.spread_separate,
        };
        // Auto → Manual → このページは 2 クリックになるため、Auto から Manual へ入った
        // 事実だけ UI 一時状態に保持し、次の page_apply ON で従来の自動余白シードを使う。
        let auto_page_seed_pending_id = self.view_trim_auto_page_seed_pending_id(fs_idx);
        let mut auto_page_seed_pending = ui.ctx().data(|data| {
            data.get_temp::<bool>(auto_page_seed_pending_id)
                .unwrap_or(false)
        });
        let mut apply_mode = if page_apply {
            ViewTrimApplyMode::Page
        } else {
            base_apply_mode
        };
        let mut book = state.book_settings;
        let mut page_single = page_override_for_editor(page_single_existing, book.single, None);
        let mut page_left = match spread_pair {
            SpreadPair::Double { left, .. } => page_override_for_editor(
                page_left_existing,
                book_spread_margins(
                    self.view_trim_book_state_for_idx(left).book_settings,
                    ViewTrimSpreadSide::Left,
                ),
                Some(ViewTrimSpreadSide::Left),
            ),
            SpreadPair::Single => page_single,
        };
        let mut page_right = match spread_pair {
            SpreadPair::Double { right, .. } => page_override_for_editor(
                page_right_existing,
                book_spread_margins(
                    self.view_trim_book_state_for_idx(right).book_settings,
                    ViewTrimSpreadSide::Right,
                ),
                Some(ViewTrimSpreadSide::Right),
            ),
            SpreadPair::Single => page_single,
        };

        let mut changed = false;
        let mut repaint_requested = false;
        let mut auto_requested = false;
        let mut reset_requested = false;
        let mut clear_page_requested = false;
        let mut create_page_requested = false;
        let mut page_values_changed = false;
        let append_undo_pending = self.book_append_undo_in_progress();

        let spread_owners = match spread_pair {
            SpreadPair::Single => None,
            SpreadPair::Double { left, right } => Some((
                self.still_panel_control_owner(left),
                self.still_panel_control_owner(right),
            )),
        };
        let control_owner = (self.still_panel_control_owner(fs_idx), spread_owners);
        egui::ScrollArea::vertical()
            .scroll_source(egui::scroll_area::ScrollSource {
                drag: egui::scroll_area::DragScroll::Always,
                ..Default::default()
            })
            .max_height(body_height.max(160.0))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if append_undo_pending {
                    ui.disable();
                }
                ui.set_min_width(body_width);
                ui.set_max_width(body_width);

                // 旧 UI はモード (何をするか) と適用範囲 (どこへ保存するか) を
                // 同じラジオ列と独立 checkbox に混在させ、間に scope control が
                // 挟まるため、続くスライダーの書き込み先が読み取りにくかった。
                let ui_mode_before = ui_mode;
                let inherited_mode = crate::view_trim::resolve_view_trim_apply_mode(
                    ViewTrimBookPreference::FollowGlobal,
                    self.settings.auto_view_trim_default_enabled,
                    false,
                    None,
                );
                ui.radio_value(
                    &mut ui_mode,
                    ViewTrimBookPreference::FollowGlobal,
                    format!(
                        "全体設定に従う（現在: {}）",
                        if inherited_mode == ViewTrimApplyMode::Auto {
                            "自動余白カット"
                        } else {
                            "トリムなし"
                        }
                    ),
                );
                ui.radio_value(&mut ui_mode, ViewTrimBookPreference::None, "トリムなし");
                ui.radio_value(
                    &mut ui_mode,
                    ViewTrimBookPreference::Auto,
                    "自動余白カット（本全体）",
                )
                .on_hover_text("本全体に適用します。余白量はページごとに自動検出します");
                ui.radio_value(&mut ui_mode, ViewTrimBookPreference::Manual, "手動設定");

                if ui_mode != ui_mode_before {
                    auto_page_seed_pending = ui_mode == ViewTrimBookPreference::Manual
                        && base_apply_mode == ViewTrimApplyMode::Auto;
                    base_mode_changed = true;
                    base_apply_mode = crate::view_trim::resolve_view_trim_apply_mode(
                        ui_mode,
                        self.settings.auto_view_trim_default_enabled,
                        false,
                        None,
                    );
                    page_apply = ui_mode == ViewTrimBookPreference::Manual && page_scope_selected;
                    repaint_requested = true;
                }

                if ui_mode == ViewTrimBookPreference::Manual {
                    ui.horizontal(|ui| {
                        ui.add_space(12.0);
                        ui.label("適用範囲：");
                        let book_clicked = ui.selectable_label(!page_apply, "本全体").clicked();
                        let page_clicked = ui.selectable_label(page_apply, "このページ").clicked();
                        if book_clicked && (page_apply || had_any_page_override) {
                            page_apply = false;
                            clear_page_requested = true;
                            repaint_requested = true;
                        } else if page_clicked && !page_apply {
                            page_apply = true;
                            create_page_requested = true;
                            repaint_requested = true;
                        }
                    });
                }
                apply_mode = if page_apply {
                    ViewTrimApplyMode::Page
                } else {
                    base_apply_mode
                };
                ui.add_space(6.0);

                let scope_owner = if apply_mode == ViewTrimApplyMode::Book {
                    if self.view_trim_uses_source_books() {
                        egui::Id::unique((
                            "book_trim_controls",
                            self.edit_request_owner_context(),
                            self.view_trim_source_book(fs_idx)
                                .map(|key| crate::path_key::normalize(&key.exact)),
                        ))
                    } else {
                        egui::Id::unique((
                            "book_trim_controls",
                            self.edit_request_owner_context(),
                            self.spread_container_key(),
                        ))
                    }
                } else {
                    egui::Id::unique(control_owner)
                };
                ui.push_id(scope_owner, |ui| match apply_mode {
                    ViewTrimApplyMode::None | ViewTrimApplyMode::Auto => {}
                    ViewTrimApplyMode::Book => {
                        book.enabled = true;
                        if is_spread {
                            let mut spread_separate = book.spread_separate;
                            if ui
                                .checkbox(&mut spread_separate, "見開きの左右を別々に調整")
                                .changed()
                            {
                                set_book_spread_separate(&mut book, spread_separate);
                                changed = true;
                            }
                            ui.add_space(4.0);
                            if book.spread_separate {
                                let left_changed =
                                    margins_controls(ui, "左ページ", &mut book.spread_left);
                                if left_changed {
                                    book.enabled = true;
                                    changed = true;
                                }
                                ui.separator();
                                let right_changed =
                                    margins_controls(ui, "右ページ", &mut book.spread_right);
                                if right_changed {
                                    book.enabled = true;
                                    changed = true;
                                }
                            } else {
                                if linked_controls(ui, &mut book.spread_linked) {
                                    book.enabled = true;
                                    changed = true;
                                }
                            }
                        } else {
                            if margins_controls(ui, "単ページ", &mut book.single) {
                                book.enabled = true;
                                changed = true;
                            }
                        }
                    }
                    ViewTrimApplyMode::Page => {
                        if is_spread {
                            let mut spread_separate = page_spread_separate;
                            if ui
                                .checkbox(&mut spread_separate, "見開きの左右を別々に調整")
                                .changed()
                            {
                                set_page_spread_separate(
                                    &mut page_left,
                                    &mut page_right,
                                    spread_separate,
                                );
                                page_spread_separate = spread_separate;
                                changed = true;
                                page_values_changed = true;
                            }
                            ui.add_space(4.0);
                            if page_spread_separate {
                                let left_changed =
                                    margins_controls(ui, "左ページ", &mut page_left.margins);
                                if left_changed {
                                    page_left.enabled = true;
                                    changed = true;
                                    page_values_changed = true;
                                }
                                ui.separator();
                                let right_changed =
                                    margins_controls(ui, "右ページ", &mut page_right.margins);
                                if right_changed {
                                    page_right.enabled = true;
                                    changed = true;
                                    page_values_changed = true;
                                }
                            } else {
                                let mut linked = ViewTrimLinkedMargins::average_from_separate(
                                    page_left.margins,
                                    page_right.margins,
                                );
                                if linked_controls(ui, &mut linked) {
                                    set_page_spread_linked_margins(
                                        &mut page_left,
                                        &mut page_right,
                                        linked,
                                    );
                                    changed = true;
                                    page_values_changed = true;
                                }
                            }
                        } else {
                            if margins_controls(ui, "このページ", &mut page_single.margins) {
                                page_single.enabled = true;
                                changed = true;
                                page_values_changed = true;
                            }
                        }
                    }
                });

                if matches!(
                    apply_mode,
                    ViewTrimApplyMode::Book | ViewTrimApplyMode::Page
                ) {
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("自動検出").clicked() {
                            auto_requested = true;
                        }
                        if ui.button("リセット").clicked() {
                            reset_requested = true;
                        }
                    });
                    if matches!(apply_mode, ViewTrimApplyMode::Page)
                        && ui.button("このページの個別設定を解除").clicked()
                    {
                        clear_page_requested = true;
                    }
                }
            });

        // The left panel tab, and a panel left open when rows are re-read, reach here without
        // the toolbar. A change stores the whole page value, so its base must be the saved one.
        if (base_mode_changed
            || changed
            || auto_requested
            || reset_requested
            || clear_page_requested
            || create_page_requested)
            && !self.admit_saved_page_edits()
        {
            return;
        }
        if base_mode_changed {
            if !self.admit_book_append_followup_mutation() {
                return;
            }
            changed = true;
            if base_apply_mode == ViewTrimApplyMode::Book {
                book.enabled = true;
            }
            if self.legacy_margin_fit_active_for_view_trim() {
                self.set_fullscreen_fit_mode_for_current(ctx, fs_idx, FullscreenFitMode::Page);
            }
        }
        let original_action = if reset_requested || clear_page_requested {
            None
        } else if create_page_requested && auto_page_seed_pending {
            // Keep the page scope unchanged until its original sources arrive.
            page_apply = false;
            create_page_requested = false;
            page_values_changed = false;
            Some(OriginalViewTrimAction::SeedPage)
        } else if auto_requested {
            match apply_mode {
                ViewTrimApplyMode::Book => Some(OriginalViewTrimAction::DetectBook),
                ViewTrimApplyMode::Page => Some(OriginalViewTrimAction::DetectPage),
                ViewTrimApplyMode::None | ViewTrimApplyMode::Auto => None,
            }
        } else {
            None
        };
        if create_page_requested {
            page_single.enabled = true;
            page_left.enabled = true;
            page_right.enabled = true;
            page_values_changed = true;
            changed = true;
        }
        if changed || reset_requested || clear_page_requested {
            self.cancel_original_material_entry_intents(None);
        }
        if reset_requested {
            match (apply_mode, spread_pair) {
                (ViewTrimApplyMode::Book, SpreadPair::Single) => {
                    book.single = ViewTrimMargins::default();
                    book.enabled = true;
                    changed = true;
                }
                (ViewTrimApplyMode::Book, SpreadPair::Double { .. }) => {
                    if book.spread_separate {
                        book.spread_left = ViewTrimMargins::default();
                        book.spread_right = ViewTrimMargins::default();
                    } else {
                        book.spread_linked = ViewTrimLinkedMargins::default();
                    }
                    book.enabled = true;
                    changed = true;
                }
                (ViewTrimApplyMode::Page, SpreadPair::Single) => {
                    page_single.margins = ViewTrimMargins::default();
                    page_single.enabled = true;
                    changed = true;
                    page_values_changed = true;
                }
                (ViewTrimApplyMode::Page, SpreadPair::Double { .. }) => {
                    page_left.margins = ViewTrimMargins::default();
                    page_right.margins = ViewTrimMargins::default();
                    page_left.enabled = true;
                    page_right.enabled = true;
                    changed = true;
                    page_values_changed = true;
                }
                (ViewTrimApplyMode::None | ViewTrimApplyMode::Auto, _) => {}
            }
        }
        // Controls, auto detection, and reset above edit only local values.
        // Admit a successful edit before its first live draft/publication.
        // A mode change already admitted before its legacy fit migration.
        if (changed || clear_page_requested)
            && !base_mode_changed
            && !self.admit_book_append_followup_mutation()
        {
            return;
        }
        if (changed || clear_page_requested) && !self.view_trim_prepare_draft(fs_idx) {
            return;
        }
        if clear_page_requested {
            self.remove_view_trim_page_overrides_for_spread(fs_idx, spread_pair);
            self.view_trim_page_spread_separate = book.spread_separate;
            changed = true;
            repaint_requested = true;
        } else {
            self.view_trim_page_spread_separate = if page_apply {
                page_spread_separate
            } else {
                book.spread_separate
            };
            if page_apply && page_values_changed {
                store_page_scope_overrides(
                    &mut self.view_trim_page_overrides,
                    &mut self.view_trim_dirty_page_overrides,
                    fs_idx,
                    spread_pair,
                    page_single,
                    page_left,
                    page_right,
                    page_spread_separate,
                );
                self.sync_prepared_page_edit_key_for_idx(fs_idx);
                if let SpreadPair::Double { left, right } = spread_pair {
                    self.sync_prepared_page_edit_key_for_idx(left);
                    self.sync_prepared_page_edit_key_for_idx(right);
                }
            }
        }

        // Manual の本全体を実際に編集したら、Auto 由来の一時シード候補は古くなる。
        if changed
            && ui_mode == ViewTrimBookPreference::Manual
            && !page_apply
            && !base_mode_changed
            && original_action.is_none()
        {
            auto_page_seed_pending = false;
        }
        ui.ctx()
            .data_mut(|data| data.insert_temp(auto_page_seed_pending_id, auto_page_seed_pending));

        if source_controls_ready {
            self.set_view_trim_editor_state(
                fs_idx,
                ViewTrimBookState {
                    preference: ui_mode,
                    book_settings: book,
                },
                changed,
            );
        }
        if let Some(action) = original_action {
            self.request_view_trim_original_action(ctx, fs_idx, spread_pair, action);
        }

        if self.view_trim_save_pending.is_pending() && !ctx.input(|i| i.pointer.primary_down()) {
            self.persist_pending_view_trim_state();
        }

        if changed || repaint_requested {
            self.reanchor_continuous_reading_after_view_trim_change(fs_idx);
            ctx.request_repaint();
        }
    }

    pub(crate) fn draw_view_trim_panel(
        &mut self,
        ctx: &egui::Context,
        full_rect: egui::Rect,
        fs_idx: usize,
        spread_pair: SpreadPair,
    ) {
        if !self.view_trim_mode {
            return;
        }

        let panel_rect = self.view_trim_panel_rect(full_rect);
        let panel_pos = panel_rect.min;
        let panel_h = panel_rect.height();
        let mut close = false;

        let cvd_panel = egui::Area::new(egui::Id::unique("view_trim_panel"))
            .order(egui::Order::Foreground)
            .fixed_pos(panel_pos)
            .show(ctx, |ui| {
                crate::cvd_sim::mark_indicator_surface(ctx, ui.layer_id());
                ui.interact(
                    egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(PANEL_W + 12.0, panel_h + 12.0),
                    ),
                    egui::Id::unique("view_trim_panel_click_sink"),
                    egui::Sense::click_and_drag(),
                );
                egui::Frame::popup(ui.style())
                    .fill(egui::Color32::from_rgba_unmultiplied(20, 20, 20, 230))
                    .stroke(egui::Stroke::new(
                        1.0,
                        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 40),
                    ))
                    .corner_radius(6.0)
                    .show(ui, |ui| {
                        ui.set_min_width(PANEL_W);
                        ui.set_max_width(PANEL_W);
                        ui.set_max_height(panel_h);
                        crate::os_theme::apply_dark_ui(ui);

                        ui.horizontal(|ui| {
                            ui.heading("表示トリム");
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if close_button(ui) {
                                        close = true;
                                    }
                                },
                            );
                        });
                        ui.separator();
                        self.draw_view_trim_controls(
                            ui,
                            ctx,
                            fs_idx,
                            spread_pair,
                            PANEL_W,
                            (panel_h - 42.0).max(160.0),
                        );
                    });
            });
        crate::cvd_sim::exclude_indicator_left_panel(ctx, cvd_panel.response.rect);

        if close {
            self.view_trim_mode = false;
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod panel_slider_g_tests {
    use super::*;
    use crate::ui_helpers::panel_slider::assert_numeric_entry_survives_conditional_rows;

    #[test]
    fn panel_slider_g_trim_real_margin_groups_keep_each_character_and_distinct_ids() {
        for linked in [false, true] {
            for label in if linked {
                ["上", "下", "中央側", "外側"]
            } else {
                ["上", "下", "左", "右"]
            } {
                let state = assert_numeric_entry_survives_conditional_rows(
                    (ViewTrimMargins::default(), ViewTrimLinkedMargins::default()),
                    label,
                    "1.25",
                    1.25,
                    move |ui, state, _| {
                        if linked {
                            linked_controls(ui, &mut state.1);
                        } else {
                            margins_controls(ui, "左ページ", &mut state.0);
                        }
                    },
                );
                let actual = match (linked, label) {
                    (true, "上") => state.1.top,
                    (true, "下") => state.1.bottom,
                    (true, "中央側") => state.1.inner,
                    (true, _) => state.1.outer,
                    (false, "上") => state.0.top,
                    (false, "下") => state.0.bottom,
                    (false, "左") => state.0.left,
                    (false, _) => state.0.right,
                };
                assert!((actual - 0.0125).abs() < 1e-6);
            }
        }
        let ctx = egui::Context::default();
        crate::ui_helpers::panel_slider::begin_panel_slider_recording();
        ctx.run_ui(Default::default(), |ui| {
            margins_controls(ui, "左ページ", &mut ViewTrimMargins::default());
            margins_controls(ui, "右ページ", &mut ViewTrimMargins::default());
        })
        .drop_without_applying_deltas();
        let records = crate::ui_helpers::panel_slider::take_panel_slider_records();
        assert_eq!(records.len(), 8);
        assert_eq!(
            records
                .iter()
                .map(|r| r.id)
                .collect::<std::collections::HashSet<_>>()
                .len(),
            8
        );
        assert!(records.iter().all(|r| r.reset_to.is_none()));
    }
}
