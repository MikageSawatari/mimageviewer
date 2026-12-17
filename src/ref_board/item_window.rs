//! Native-free translation of reducer effects into window operations. The model
//! mirrors applied presentation values; all input and persistence decisions stay
//! in BoardState. Reducer order is confirmed, bottom to top; a Focus projection
//! temporarily follows its accepted Raise intent before the store reply.
use super::{
    board_state::{CaptureToken, Effect, ShownItem},
    display_materials::MaterialStatus,
    geometry::{ItemWindowGeometry, WindowGeometry},
    model::*,
    window_order::{self, InsertAfter},
};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WindowStyle {
    pub mode: OperationMode,
    pub topmost: bool,
}
impl WindowStyle {
    pub fn extended_bits(self) -> u32 {
        0x80 | 0x0020_0000
            | if self.topmost { 0x8 } else { 0 }
            | if self.mode == OperationMode::ViewOnly {
                0x0008_0000 | 0x20 | 0x0800_0000
            } else {
                0
            }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum WindowOp {
    BeginMemo {
        edit: super::memo::Edit,
        text: String,
        monitor: super::board_state::Monitor,
    },
    ReadMemo(super::memo::Session),
    EndMemo(super::memo::Session),
    Create {
        item: ItemId,
        window: WindowGeometry,
        style: WindowStyle,
        flash: bool,
    },
    Show(ItemId),
    Focus(ItemId),
    Destroy(ItemId),
    Position {
        item: ItemId,
        after: InsertAfter,
    },
    NormalBand(ItemId),
    SetWindow {
        item: ItemId,
        window: WindowGeometry,
    },
    Style {
        item: ItemId,
        style: WindowStyle,
    },
    Redraw(ItemId),
    ReleaseMaterial(ImageHash),
    ClearMaterials,
    AcquireCapture {
        item: ItemId,
        token: CaptureToken,
    },
    ReleaseCapture,
}

#[derive(Clone, Debug)]
pub(crate) struct PresentedItem {
    pub shown: ShownItem,
    pub preview: Option<NormRect>,
    pub border: bool,
    pub mark_preview: Option<super::marks::Mark>,
    pub toolbar: Option<super::marks::ToolbarView>,
}
#[derive(Default)]
pub(crate) struct WindowModel {
    pending: HashMap<ItemId, ItemRow>,
    items: HashMap<ItemId, PresentedItem>,
    order: Vec<ItemId>,
    topmost: bool,
    editor: Option<super::memo::Edit>,
    mode: OperationMode,
    materials: HashMap<ImageHash, MaterialStatus>,
}
impl WindowModel {
    pub fn loaded(&mut self, rows: &[ItemRow]) {
        self.pending
            .extend(rows.iter().map(|row| (row.id, row.clone())));
    }
    pub fn order(&mut self, order: &[ItemId]) {
        self.order = order.to_vec();
    }
    pub fn memo_edit(&self) -> Option<super::memo::Edit> {
        self.editor
    }
    pub fn item(&self, id: ItemId) -> Option<&PresentedItem> {
        self.items.get(&id)
    }
    pub fn frame(
        &self,
        id: ItemId,
        applied: WindowGeometry,
        dpi: u32,
        grips: super::geometry::GripMetrics,
        permanent_border: bool,
    ) -> Option<super::draw_batch::Frame> {
        let current = self.items.get(&id)?;
        Some(super::draw_batch::Frame {
            item: id,
            image_hash: current.shown.image_hash,
            memo: current.shown.memo.clone(),
            marks: current.shown.marks.clone(),
            revision: current.shown.revision,
            image_size: current.shown.image_size,
            mark_preview: current.mark_preview.clone(),
            toolbar: current.toolbar,
            view: current.shown.view.clone(),
            preview: current.preview,
            border: current.border,
            window: applied,
            dpi,
            grips,
            permanent_border,
            status: self.status(current.shown.image_hash),
        })
    }
    pub fn status(&self, hash: ImageHash) -> MaterialStatus {
        self.materials
            .get(&hash)
            .copied()
            .unwrap_or(MaterialStatus::Loading)
    }
    pub fn current_windows(&self) -> Vec<ItemWindowGeometry> {
        self.order
            .iter()
            .filter_map(|id| {
                self.items.get(id).map(|item| ItemWindowGeometry {
                    item: *id,
                    window: item.shown.window,
                })
            })
            .collect()
    }
    pub fn insertion(&self, item: ItemId) -> Option<InsertAfter> {
        window_order::insert_after(&self.order, item, self.topmost)
    }
    fn front(&self, item: ItemId) -> Option<WindowOp> {
        window_order::insert_after(&self.order, item, self.topmost)
            .map(|after| WindowOp::Position { item, after })
    }
    fn reassert(&self) -> Vec<WindowOp> {
        // Each HWND_TOPMOST inserts at the front of its band. Applying bottom
        // first leaves the last (highest) item in front, preserving reducer z.
        window_order::reapply_topmost(&self.order)
            .filter(|id| self.items.contains_key(id))
            .map(|item| WindowOp::Position {
                item,
                after: InsertAfter::Topmost,
            })
            .collect()
    }
    fn create(
        &mut self,
        ids: &[ItemId],
        mode: OperationMode,
        topmost: bool,
        flash: bool,
    ) -> Vec<WindowOp> {
        self.mode = mode;
        self.topmost = topmost;
        let ids: Vec<_> = self
            .order
            .iter()
            .copied()
            .filter(|id| ids.contains(id))
            .collect();
        let mut ops = Vec::new();
        let mut created = Vec::new();
        for item in ids {
            if let Some(row) = self.pending.remove(&item)
                && let Some(shown) = ShownItem::from_row(&row)
            {
                ops.push(WindowOp::Create {
                    item,
                    window: shown.window,
                    style: WindowStyle { mode, topmost },
                    flash,
                });
                self.items.insert(
                    item,
                    PresentedItem {
                        shown,
                        preview: None,
                        border: false,
                        mark_preview: None,
                        toolbar: None,
                    },
                );
                created.push(item);
            }
        }
        // All HWNDs exist before any insert-after references the next higher HWND.
        if topmost {
            ops.extend(created.into_iter().map(WindowOp::Show));
            ops.extend(self.reassert());
        } else {
            // Anchor the highest HWND at Top, then insert each lower HWND
            // behind its already-positioned neighbour. Position hidden windows
            // before showing them, so they do not first appear behind another app.
            for item in created.into_iter().rev() {
                if let Some(op) = self.front(item) {
                    ops.push(op);
                }
                ops.push(WindowOp::Show(item));
            }
        }
        ops
    }
    pub fn material(&mut self, hash: ImageHash, status: MaterialStatus) -> Vec<WindowOp> {
        if status == MaterialStatus::Released {
            return if self.materials.remove(&hash).is_some() {
                vec![WindowOp::ReleaseMaterial(hash)]
            } else {
                vec![]
            };
        }
        self.materials.insert(hash, status);
        let mut ops = if matches!(status, MaterialStatus::OverBudget | MaterialStatus::Failed) {
            vec![WindowOp::ReleaseMaterial(hash)]
        } else {
            vec![]
        };
        ops.extend(
            self.order
                .iter()
                .filter(|id| {
                    self.items
                        .get(id)
                        .is_some_and(|item| item.shown.image_hash == hash)
                })
                .map(|id| WindowOp::Redraw(*id)),
        );
        ops
    }
    /// Presentation follows the already accepted Raise intent immediately;
    /// store remains the only allocator of persisted z values.
    fn focus_intent(&mut self, item: ItemId) {
        self.order.retain(|id| *id != item);
        self.order.push(item);
    }
    pub fn front_band(&self) -> InsertAfter {
        if self.topmost {
            InsertAfter::Topmost
        } else {
            InsertAfter::Top
        }
    }
    pub fn begin_memo(
        &mut self,
        edit: super::memo::Edit,
        text: String,
        monitor: super::board_state::Monitor,
    ) -> Vec<WindowOp> {
        self.focus_intent(edit.item);
        self.editor = Some(edit);
        vec![
            WindowOp::BeginMemo {
                edit,
                text,
                monitor,
            },
            WindowOp::Redraw(edit.item),
        ]
    }
    pub fn effect(&mut self, effect: &Effect) -> Vec<WindowOp> {
        match effect {
            Effect::ApplyMarks {
                item,
                marks,
                revision,
            } => {
                if let Some(current) = self.items.get_mut(item) {
                    current.shown.marks = marks.clone();
                    current.shown.revision = *revision;
                    vec![WindowOp::Redraw(*item)]
                } else {
                    vec![]
                }
            }
            Effect::PreviewMark { item, mark } => {
                if let Some(current) = self.items.get_mut(item) {
                    current.mark_preview = mark.clone();
                    vec![WindowOp::Redraw(*item)]
                } else {
                    vec![]
                }
            }
            Effect::SetToolbar { item, toolbar } => {
                if let Some(current) = self.items.get_mut(item) {
                    if current.toolbar == *toolbar {
                        return vec![];
                    }
                    current.toolbar = *toolbar;
                    vec![WindowOp::Redraw(*item)]
                } else {
                    vec![]
                }
            }
            Effect::BeginMemoEdit { .. } => {
                unreachable!("Driver resolves memo monitor before projection")
            }
            Effect::CollectMemoText(session) => vec![WindowOp::ReadMemo(*session)],
            Effect::EndMemoEdit(session) => {
                let edit = self.editor.filter(|edit| edit.session == *session);
                if let Some(edit) = edit {
                    self.editor = None;
                    vec![WindowOp::EndMemo(*session), WindowOp::Redraw(edit.item)]
                } else {
                    vec![]
                }
            }
            Effect::ApplyMemo { item, text } => {
                if let Some(current) = self.items.get_mut(item) {
                    current.shown.memo = text.clone();
                    vec![WindowOp::Redraw(*item)]
                } else {
                    vec![]
                }
            }

            Effect::SetBorder { item, visible } => {
                if let Some(current) = self.items.get_mut(item) {
                    if current.border != *visible {
                        current.border = *visible;
                        return vec![WindowOp::Redraw(*item)];
                    }
                }
                vec![]
            }
            Effect::CreateWindows {
                items,
                mode,
                topmost,
                ..
            } => self.create(items, *mode, *topmost, false),
            Effect::CreateItemWindow {
                item,
                mode,
                topmost,
                flash,
                ..
            } => self.create(&[*item], *mode, *topmost, *flash),
            Effect::CloseAllItems => {
                self.editor = None;
                let mut ops: Vec<_> = self
                    .order
                    .iter()
                    .filter(|id| self.items.contains_key(id))
                    .map(|id| WindowOp::Destroy(*id))
                    .collect();
                self.items.clear();
                self.pending.clear();
                self.materials.clear();
                self.order.clear();
                ops.push(WindowOp::ClearMaterials);
                ops
            }
            Effect::CloseItem(id) => {
                let Some(item) = self.items.remove(id) else {
                    return vec![];
                };
                let mut ops = vec![WindowOp::Destroy(*id)];
                let hash = item.shown.image_hash;
                if !self
                    .items
                    .values()
                    .any(|item| item.shown.image_hash == hash)
                {
                    self.materials.remove(&hash);
                    ops.push(WindowOp::ReleaseMaterial(hash));
                }
                self.order.retain(|item| item != id);
                ops
            }
            Effect::ApplyMode(mode) => {
                self.mode = *mode;
                self.order
                    .iter()
                    .filter(|id| self.items.contains_key(id))
                    .map(|id| WindowOp::Style {
                        item: *id,
                        style: WindowStyle {
                            mode: *mode,
                            topmost: self.topmost,
                        },
                    })
                    .collect()
            }
            Effect::ApplyTopmost(topmost) => {
                self.topmost = *topmost;
                let mut ops: Vec<_> = self
                    .order
                    .iter()
                    .filter(|id| self.items.contains_key(id))
                    .map(|id| WindowOp::Style {
                        item: *id,
                        style: WindowStyle {
                            mode: self.mode,
                            topmost: *topmost,
                        },
                    })
                    .collect();
                if *topmost {
                    ops.extend(self.reassert());
                } else {
                    // HWND_NOTOPMOST puts each item at the front of the normal
                    // band; bottom-to-top preserves z just like reassert().
                    ops.extend(
                        self.order
                            .iter()
                            .filter(|id| self.items.contains_key(id))
                            .map(|id| WindowOp::NormalBand(*id)),
                    );
                }
                ops
            }
            Effect::ReapplyTopmost => self.reassert(),
            Effect::ApplyZOrder(item) => self.front(*item).into_iter().collect(),
            Effect::FocusItem(item) => {
                if self.items.contains_key(item) {
                    self.focus_intent(*item);
                    vec![WindowOp::Focus(*item)]
                } else {
                    vec![]
                }
            }
            Effect::BringToFront => {
                let mut items = self
                    .order
                    .iter()
                    .rev()
                    .copied()
                    .filter(|item| self.items.contains_key(item));
                let Some(top) = items.next() else {
                    return vec![];
                };
                // Foreground rights must be obtained BEFORE positioning siblings.
                // front() shares create()'s immediately-above HWND direction.
                let mut ops = vec![WindowOp::Focus(top)];
                ops.extend(items.filter_map(|item| self.front(item)));
                ops
            }
            Effect::SetWindow { item, window } => {
                if let Some(current) = self.items.get_mut(item) {
                    current.shown.window = *window;
                    vec![
                        WindowOp::SetWindow {
                            item: *item,
                            window: *window,
                        },
                        WindowOp::Redraw(*item),
                    ]
                } else {
                    vec![]
                }
            }
            Effect::ApplyView { item, view } | Effect::EndCropPreview { item, view } => {
                if let Some(current) = self.items.get_mut(item) {
                    current.shown.view = view.clone();
                    current.preview = None;
                    vec![WindowOp::Redraw(*item)]
                } else {
                    vec![]
                }
            }
            Effect::BeginCropPreview { item, crop } | Effect::PreviewCrop { item, crop } => {
                if let Some(current) = self.items.get_mut(item) {
                    current.preview = Some(*crop);
                    vec![WindowOp::Redraw(*item)]
                } else {
                    vec![]
                }
            }
            Effect::AcquireCapture { item, token } => vec![WindowOp::AcquireCapture {
                item: *item,
                token: *token,
            }],
            Effect::ReleaseCapture => vec![WindowOp::ReleaseCapture],
            _ => vec![],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hover_border_redraws_only_changes_without_preview_or_material_requests() {
        let mut model = WindowModel::default();
        let row = row(1);
        model.loaded(&[row.clone()]);
        model.order(&[row.id]);
        model.effect(&Effect::CreateWindows {
            workspace: row.workspace_id,
            items: vec![row.id],
            mode: OperationMode::Movable,
            topmost: true,
        });
        for visible in [true, false] {
            assert_eq!(
                model.effect(&Effect::SetBorder {
                    item: row.id,
                    visible
                }),
                [WindowOp::Redraw(row.id)]
            );
            assert!(
                model
                    .effect(&Effect::SetBorder {
                        item: row.id,
                        visible
                    })
                    .is_empty()
            );
            let shown = model.item(row.id).unwrap();
            assert_eq!(shown.preview, None);
            assert_eq!(shown.shown.view, row.view);
            assert_eq!(shown.border, visible);
        }
    }
    fn row(id: i64) -> ItemRow {
        ItemRow {
            memo: String::new(),
            marks: Vec::new(),
            id: ItemId(id),
            workspace_id: WorkspaceId(1),
            image_hash: ImageHash([1; 32]),
            image_size: super::super::geometry::ImageSize {
                width: 80,
                height: 40,
            },
            placement: Placement::default(),
            view: ItemView::default(),
            z: id,
        }
    }
    fn host() -> WindowModel {
        let mut host = WindowModel::default();
        host.loaded(&[row(1), row(2)]);
        host.order(&[ItemId(1), ItemId(2)]);
        host
    }
    #[test]
    fn crop_focus_effect_maps_to_existing_window_without_changing_presentation() {
        let mut host = host();
        let item = ItemId(2);
        assert!(host.effect(&Effect::FocusItem(item)).is_empty());
        host.effect(&Effect::CreateWindows {
            workspace: WorkspaceId(1),
            items: vec![ItemId(1), item],
            mode: OperationMode::Movable,
            topmost: false,
        });
        host.effect(&Effect::BeginCropPreview {
            item,
            crop: NormRect::default(),
        });
        let windows = host.current_windows();
        let shown = host.item(item).unwrap().shown.clone();
        assert_eq!(
            host.effect(&Effect::FocusItem(item)),
            vec![WindowOp::Focus(item)]
        );
        assert_eq!(host.current_windows(), windows);
        assert_eq!(host.item(item).unwrap().shown, shown);
        assert_eq!(host.item(item).unwrap().preview, Some(NormRect::default()));
        host.effect(&Effect::CloseItem(item));
        assert!(host.effect(&Effect::FocusItem(item)).is_empty());
    }
    #[test]
    fn normal_create_positions_top_to_bottom_before_showing_each_item() {
        let mut host = host();
        host.loaded(&[row(3)]);
        host.order(&[ItemId(1), ItemId(2), ItemId(3)]);
        let ops = host.effect(&Effect::CreateWindows {
            workspace: WorkspaceId(1),
            items: vec![ItemId(1), ItemId(2), ItemId(3)],
            mode: OperationMode::Movable,
            topmost: false,
        });
        assert!(
            ops[..3]
                .iter()
                .all(|op| matches!(op, WindowOp::Create { .. }))
        );
        assert_eq!(
            &ops[3..],
            &[
                WindowOp::Position {
                    item: ItemId(3),
                    after: InsertAfter::Top
                },
                WindowOp::Show(ItemId(3)),
                WindowOp::Position {
                    item: ItemId(2),
                    after: InsertAfter::Item(ItemId(3))
                },
                WindowOp::Show(ItemId(2)),
                WindowOp::Position {
                    item: ItemId(1),
                    after: InsertAfter::Item(ItemId(2))
                },
                WindowOp::Show(ItemId(1)),
            ]
        );
    }

    // Native Z order is top-to-bottom here. Model only the operations emitted
    // by production create()/BringToFront; Focus lifts only its own window.
    // Never look at WindowModel's order to repair the resulting stack.
    fn apply_normal_z_ops(mut native: Vec<ItemId>, ops: &[WindowOp]) -> Vec<ItemId> {
        for op in ops {
            if let WindowOp::Focus(item) = op {
                native.retain(|id| id != item);
                native.insert(0, *item);
            }
            if let WindowOp::Position { item, after } = op {
                native.retain(|id| id != item);
                let index = match after {
                    InsertAfter::Top => 0,
                    InsertAfter::Item(above) => {
                        native.iter().position(|id| id == above).unwrap() + 1
                    }
                    InsertAfter::Topmost => panic!("normal board must stay in its band"),
                };
                native.insert(index, *item);
            }
        }
        native
    }

    #[test]
    fn bring_to_front_focuses_before_positioning_siblings_above_foreign_window() {
        let mut host = host();
        assert!(host.effect(&Effect::BringToFront).is_empty());
        host.loaded(&[row(3)]);
        host.order(&[ItemId(1), ItemId(2), ItemId(3)]);
        host.effect(&Effect::CreateWindows {
            workspace: WorkspaceId(1),
            items: vec![ItemId(1), ItemId(2), ItemId(3)],
            mode: OperationMode::Movable,
            topmost: false,
        });
        let windows = host.current_windows();
        let ops = host.effect(&Effect::BringToFront);
        assert_eq!(
            ops,
            vec![
                WindowOp::Focus(ItemId(3)),
                WindowOp::Position {
                    item: ItemId(2),
                    after: InsertAfter::Item(ItemId(3))
                },
                WindowOp::Position {
                    item: ItemId(1),
                    after: InsertAfter::Item(ItemId(2))
                }
            ]
        );
        assert_eq!(host.current_windows(), windows);
        let expected = vec![ItemId(3), ItemId(2), ItemId(1), ItemId(99)];
        for initial in [[99, 1, 3, 2], [99, 3, 2, 1], [99, 2, 1, 3]] {
            let native = initial.map(ItemId).to_vec();
            assert_eq!(apply_normal_z_ops(native.clone(), &ops), expected);
            let mut reversed = ops[1..].to_vec();
            reversed.push(ops[0].clone());
            assert_ne!(
                apply_normal_z_ops(native, &reversed),
                expected,
                "positioning below F then focusing only the top cannot lift siblings"
            );
        }
        host.effect(&Effect::CloseItem(ItemId(1)));
        host.effect(&Effect::CloseItem(ItemId(2)));
        assert_eq!(
            host.effect(&Effect::BringToFront),
            vec![WindowOp::Focus(ItemId(3))]
        );
    }

    #[test]
    fn normal_create_z_ops_raise_all_items_above_foreign_window_from_arbitrary_orders() {
        let mut host = host();
        host.loaded(&[row(3)]);
        host.order(&[ItemId(1), ItemId(2), ItemId(3)]);
        let ops = host.effect(&Effect::CreateWindows {
            workspace: WorkspaceId(1),
            items: vec![ItemId(1), ItemId(2), ItemId(3)],
            mode: OperationMode::Movable,
            topmost: false,
        });
        let foreign = 99;
        for initial in [
            [foreign, 1, 2, 3],
            [1, foreign, 2, 3],
            [3, 2, foreign, 1],
            [1, 2, 3, foreign],
            [3, 2, 1, foreign],
            [2, foreign, 3, 1],
        ] {
            assert_eq!(
                apply_normal_z_ops(initial.map(ItemId).to_vec(), &ops),
                vec![ItemId(3), ItemId(2), ItemId(1), ItemId(foreign)],
                "initial={initial:?}"
            );
        }
    }

    #[test]
    fn single_item_create_keeps_its_confirmed_insert_after_and_other_bands_keep_ascending_order() {
        let mut host = host();
        for (item, after) in [
            (ItemId(2), InsertAfter::Top),
            (ItemId(1), InsertAfter::Item(ItemId(2))),
        ] {
            let ops = host.effect(&Effect::CreateItemWindow {
                workspace: WorkspaceId(1),
                item,
                mode: OperationMode::Movable,
                topmost: false,
                flash: false,
            });
            assert!(matches!(ops[0], WindowOp::Create { item: id, .. } if id == item));
            assert_eq!(
                &ops[1..],
                &[WindowOp::Position { item, after }, WindowOp::Show(item)]
            );
        }
        let expected = [ItemId(1), ItemId(2)];
        for effect in [Effect::ApplyTopmost(true), Effect::ReapplyTopmost] {
            let positioned: Vec<_> = host
                .effect(&effect)
                .into_iter()
                .filter_map(|op| match op {
                    WindowOp::Position {
                        item,
                        after: InsertAfter::Topmost,
                    } => Some(item),
                    _ => None,
                })
                .collect();
            assert_eq!(positioned, expected);
        }
        let normal: Vec<_> = host
            .effect(&Effect::ApplyTopmost(false))
            .into_iter()
            .filter_map(|op| match op {
                WindowOp::NormalBand(item) => Some(item),
                _ => None,
            })
            .collect();
        assert_eq!(normal, expected);
    }
    #[test]
    fn generation_styles_and_reassert_are_ordered_after_every_window_exists() {
        let mut host = host();
        let ops = host.effect(&Effect::CreateWindows {
            workspace: WorkspaceId(1),
            items: vec![ItemId(1), ItemId(2)],
            mode: OperationMode::ViewOnly,
            topmost: true,
        });
        assert!(matches!(
            ops[0],
            WindowOp::Create {
                item: ItemId(1),
                style: WindowStyle {
                    mode: OperationMode::ViewOnly,
                    topmost: true
                },
                ..
            }
        ));
        assert!(matches!(
            ops[1],
            WindowOp::Create {
                item: ItemId(2),
                ..
            }
        ));
        assert_eq!(
            ops.iter()
                .filter(|op| matches!(
                    op,
                    WindowOp::Position {
                        after: InsertAfter::Topmost,
                        ..
                    }
                ))
                .count(),
            2
        );
        assert_eq!(
            &ops[ops.len() - 2..],
            &[
                WindowOp::Position {
                    item: ItemId(1),
                    after: InsertAfter::Topmost
                },
                WindowOp::Position {
                    item: ItemId(2),
                    after: InsertAfter::Topmost
                }
            ]
        );
        let bits = WindowStyle {
            mode: OperationMode::ViewOnly,
            topmost: true,
        }
        .extended_bits();
        assert_eq!(bits, 0x80 | 0x00200000 | 8 | 0x80000 | 0x20 | 0x08000000);
        let ops = host.effect(&Effect::ApplyMode(OperationMode::Movable));
        assert!(ops.iter().all(|op| matches!(
            op,
            WindowOp::Style {
                style: WindowStyle {
                    mode: OperationMode::Movable,
                    topmost: true
                },
                ..
            }
        )));
        assert_eq!(
            WindowStyle {
                mode: OperationMode::Movable,
                topmost: true
            }
            .extended_bits(),
            0x00200088
        );
    }
    #[test]
    fn close_releases_only_the_last_reference_and_clear_keeps_device_outside_model() {
        let mut host = host();
        let created = host.effect(&Effect::CreateWindows {
            workspace: WorkspaceId(1),
            items: vec![ItemId(1), ItemId(2)],
            mode: OperationMode::Movable,
            topmost: false,
        });
        assert!(created.contains(&WindowOp::Position {
            item: ItemId(1),
            after: InsertAfter::Item(ItemId(2))
        }));
        host.material(ImageHash([1; 32]), MaterialStatus::Ready);
        assert_eq!(
            host.effect(&Effect::CloseItem(ItemId(1))),
            vec![WindowOp::Destroy(ItemId(1))]
        );
        assert_eq!(
            host.effect(&Effect::CloseItem(ItemId(2))),
            vec![
                WindowOp::Destroy(ItemId(2)),
                WindowOp::ReleaseMaterial(ImageHash([1; 32]))
            ]
        );
        assert!(
            host.material(ImageHash([1; 32]), MaterialStatus::Released)
                .is_empty()
        );
        assert_eq!(
            host.effect(&Effect::CloseAllItems),
            vec![WindowOp::ClearMaterials]
        );
    }
    #[test]
    fn confirmed_order_and_preview_are_application_snapshots() {
        let mut host = host();
        host.effect(&Effect::CreateWindows {
            workspace: WorkspaceId(1),
            items: vec![ItemId(1), ItemId(2)],
            mode: OperationMode::Movable,
            topmost: false,
        });
        host.order(&[ItemId(2), ItemId(1)]);
        assert_eq!(
            host.effect(&Effect::ApplyZOrder(ItemId(2))),
            vec![WindowOp::Position {
                item: ItemId(2),
                after: InsertAfter::Item(ItemId(1))
            }]
        );
        assert_eq!(
            host.current_windows()
                .iter()
                .map(|entry| entry.item)
                .collect::<Vec<_>>(),
            vec![ItemId(2), ItemId(1)]
        );
        host.effect(&Effect::ApplyTopmost(true));
        let window = host.item(ItemId(1)).unwrap().shown.window;
        let moved = host.effect(&Effect::SetWindow {
            item: ItemId(1),
            window,
        });
        assert!(
            !moved
                .iter()
                .any(|op| matches!(op, WindowOp::Position { .. }))
        );
        assert_eq!(
            host.effect(&Effect::ReapplyTopmost),
            vec![
                WindowOp::Position {
                    item: ItemId(2),
                    after: InsertAfter::Topmost
                },
                WindowOp::Position {
                    item: ItemId(1),
                    after: InsertAfter::Topmost
                },
            ]
        );
        host.effect(&Effect::BeginCropPreview {
            item: ItemId(1),
            crop: NormRect::default(),
        });
        assert!(host.item(ItemId(1)).unwrap().preview.is_some());
        host.effect(&Effect::EndCropPreview {
            item: ItemId(1),
            view: ItemView::default(),
        });
        assert!(host.item(ItemId(1)).unwrap().preview.is_none());
    }
}
