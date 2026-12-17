//! Marking owns one edit session; text hands off to the existing memo modal.
use super::*;
use crate::ref_board::{
    marks::{self, Mark, MarkDrag, Tool, ToolbarView},
    memo,
};

impl BoardState {
    pub(super) fn edit_session_item(&self) -> Option<ItemId> {
        match &self.gesture {
            Gesture::Cropping { edit, .. } => Some(edit.item),
            Gesture::Marking { item, .. } => Some(*item),
            _ => None,
        }
    }
    pub fn toolbar_presentation(&self) -> Option<(ItemId, ToolbarView)> {
        if self.run != RunState::Running
            || !self.edits_available()
            || self.modal != ModalState::None
        {
            return None;
        }
        let (item, selected) = match self.gesture {
            Gesture::Idle => (self.pointer.item?, None),
            Gesture::Marking { item, tool, .. } => (item, Some(tool)),
            _ => return None,
        };
        let shown = self.item(item)?;
        let rect = super::super::draw_batch::physical(shown.window).rect;
        if selected.is_none()
            && geometry::hit_test(
                shown.window.rect,
                self.pointer.point,
                self.grip_metrics(shown.monitor.dpi),
            ) == geometry::Hit::Outside
        {
            return None;
        }
        marks::toolbar_layout(
            rect,
            shown.monitor.dpi,
            self.grip_metrics(shown.monitor.dpi),
        )?;
        Some((item, ToolbarView { selected }))
    }
    /// Background and padding swallow presses too, not just the four buttons.
    pub(super) fn toolbar_at(&self, item: ItemId, point: Point) -> Option<marks::ToolbarLayout> {
        if self.toolbar_presentation()?.0 != item {
            return None;
        }
        let shown = self.item(item)?;
        let layout = marks::toolbar_layout(
            super::super::draw_batch::physical(shown.window).rect,
            shown.monitor.dpi,
            self.grip_metrics(shown.monitor.dpi),
        )?;
        marks::contains(layout.bounds, point).then_some(layout)
    }
    pub(super) fn mark_plan(
        &self,
        item: ItemId,
    ) -> Option<(super::super::render_plan::RenderPlan, Rect)> {
        let shown = self.item(item)?;
        let rect = super::super::draw_batch::physical(shown.window).rect;
        let plan = super::super::render_plan::render_plan(
            &shown.view,
            None,
            rect.width as u32,
            rect.height as u32,
        )?;
        Some((plan, rect))
    }
    pub(super) fn mark_source(&self, item: ItemId, point: Point) -> Option<marks::NormPoint> {
        if !point.x.is_finite() || !point.y.is_finite() {
            return None;
        }
        let (plan, rect) = self.mark_plan(item)?;
        Some(marks::from_client(
            &plan,
            Point {
                x: point.x - rect.x,
                y: point.y - rect.y,
            },
        ))
    }
    pub(super) fn select_mark_tool(&mut self, item: ItemId, tool: Tool, effects: &mut Vec<Effect>) {
        self.select_mark_tool_pressed(item, tool, effects, false);
    }
    pub(super) fn select_mark_tool_pressed(
        &mut self,
        item: ItemId,
        tool: Tool,
        effects: &mut Vec<Effect>,
        pressed: bool,
    ) {
        if !self.edits_available() || self.modal != ModalState::None {
            return;
        }
        match self.gesture {
            Gesture::Idle if self.item(item).is_some() => {
                if !pressed {
                    self.command(Command::Raise(item), effects);
                }
                self.gesture = Gesture::Marking {
                    item,
                    tool,
                    drag: None,
                };
                effects.push(Effect::FocusItem(item));
            }
            Gesture::Marking {
                item: owner,
                tool: selected,
                drag: None,
            } if owner == item => {
                if selected == tool {
                    self.cancel_gesture(effects);
                } else {
                    self.gesture = Gesture::Marking {
                        item,
                        tool,
                        drag: None,
                    };
                }
            }
            _ => {}
        }
    }
    fn room_for_mark(&self, item: ItemId, effects: &mut Vec<Effect>) -> bool {
        if self
            .item(item)
            .is_some_and(|shown| shown.marks.len() < marks::LIMIT)
        {
            true
        } else {
            effects.push(Effect::Notify(Notification::InputRejected));
            false
        }
    }
    pub(super) fn mark_down(
        &mut self,
        item: ItemId,
        point: Point,
        button: PointerButton,
        double: bool,
        effects: &mut Vec<Effect>,
    ) {
        let Gesture::Marking {
            item: owner,
            tool,
            drag: None,
        } = self.gesture
        else {
            return;
        };
        if owner != item
            || button != PointerButton::Left
            || (double && matches!(tool, Tool::Ellipse | Tool::Box))
        {
            return;
        }
        let Some((plan, rect)) = self.mark_plan(item) else {
            return;
        };
        if !marks::contains(rect, point) {
            return;
        }
        let Some(at) = self.mark_source(item, point) else {
            return;
        };
        let at = Point {
            x: at.x.clamp(plan.source.left, plan.source.right),
            y: at.y.clamp(plan.source.top, plan.source.bottom),
        };
        match tool {
            Tool::Eraser => {
                if let Some(shown) = self.item(item) {
                    effects.push(Effect::HitMark {
                        item,
                        point,
                        revision: shown.revision,
                    });
                }
            }
            Tool::Text => {
                if !self.room_for_mark(item, effects) {
                    return;
                }
                let shown = self.item(item).unwrap();
                let size = (16.0 * f64::from(shown.monitor.dpi)
                    / 96.0
                    / marks::image_scale(&plan, shown.image_size))
                    as f32;
                self.gesture = Gesture::Idle;
                self.begin_memo_target_pressed(
                    item,
                    memo::Target::TextMark { at, size },
                    String::new(),
                    effects,
                    true,
                );
            }
            Tool::Ellipse | Tool::Box => {
                if !self.room_for_mark(item, effects) {
                    return;
                }
                let token = self.next_capture();
                self.gesture = Gesture::Marking {
                    item,
                    tool,
                    drag: Some(MarkDrag {
                        token,
                        anchor: at,
                        current: at,
                        physical_anchor: point,
                        physical_current: point,
                    }),
                };
                effects.push(Effect::AcquireCapture { item, token });
                self.preview_mark(effects);
            }
        }
    }
    fn preview_mark(&self, effects: &mut Vec<Effect>) {
        if let Gesture::Marking {
            item,
            tool,
            drag: Some(drag),
        } = self.gesture
            && let Some(shown) = self.item(item)
            && let Some((plan, _)) = self.mark_plan(item)
        {
            effects.push(Effect::PreviewMark {
                item,
                mark: Some(marks::shape(
                    tool,
                    drag,
                    &plan,
                    shown.image_size,
                    shown.monitor.dpi,
                )),
            });
        }
    }
    pub(super) fn mark_move(&mut self, item: ItemId, point: Point, effects: &mut Vec<Effect>) {
        let Some(current) = self.mark_source(item, point) else {
            return;
        };
        if let Gesture::Marking {
            item: owner,
            drag: Some(drag),
            ..
        } = &mut self.gesture
            && *owner == item
            && drag.physical_current != point
        {
            drag.current = current;
            drag.physical_current = point;
            self.preview_mark(effects);
        }
    }
    pub(super) fn release_mark(&mut self, item: ItemId, point: Point, effects: &mut Vec<Effect>) {
        let Gesture::Marking {
            item: owner,
            tool,
            drag: Some(mut drag),
        } = self.gesture
        else {
            return;
        };
        if owner != item {
            return;
        }
        let current = self.mark_source(item, point);
        self.gesture = Gesture::Marking {
            item,
            tool,
            drag: None,
        };
        effects.push(Effect::PreviewMark { item, mark: None });
        effects.push(Effect::ReleaseCapture);
        if let Some(current) = current
            && let Some(shown) = self.item(item)
            && let Some((plan, _)) = self.mark_plan(item)
        {
            drag.current = current;
            drag.physical_current = point;
            let mark = marks::shape(tool, drag, &plan, shown.image_size, shown.monitor.dpi);
            self.append_mark(item, mark, effects);
        }
    }
    pub(super) fn publish_marks(&mut self, item: ItemId, effects: &mut Vec<Effect>) {
        if let Some(shown) = self.item_mut(item) {
            shown.revision = shown
                .revision
                .checked_add(1)
                .expect("marks revision exhausted");
            effects.push(Effect::ApplyMarks {
                item,
                marks: shown.marks.clone(),
                revision: shown.revision,
            });
            effects.push(Effect::SaveMarks {
                item,
                marks: shown.marks.clone(),
            });
        }
    }
    pub(super) fn append_mark(&mut self, item: ItemId, mark: Mark, effects: &mut Vec<Effect>) {
        if !self.edits_available() {
            return;
        }
        if !marks::valid(&mark) {
            effects.push(Effect::Notify(Notification::InputRejected));
            return;
        }
        if !self.room_for_mark(item, effects) {
            return;
        }
        if let Some(shown) = self.item_mut(item) {
            shown.marks.push(mark);
            self.publish_marks(item, effects);
        }
    }
    pub(super) fn mark_hit(
        &mut self,
        item: ItemId,
        revision: u64,
        index: Option<usize>,
        effects: &mut Vec<Effect>,
    ) {
        if !self.edits_available()
            || self.modal != ModalState::None
            || !matches!(self.gesture, Gesture::Marking { item: owner, tool: Tool::Eraser, .. } if owner == item)
        {
            return;
        }
        if let Some(index) = index
            && let Some(shown) = self.item_mut(item)
            && shown.revision == revision
            && index < shown.marks.len()
        {
            shown.marks.remove(index);
            self.publish_marks(item, effects);
        }
    }
    pub(super) fn begin_memo_target(
        &mut self,
        item: ItemId,
        target: memo::Target,
        text: String,
        effects: &mut Vec<Effect>,
    ) {
        self.begin_memo_target_pressed(item, target, text, effects, false);
    }
    fn begin_memo_target_pressed(
        &mut self,
        item: ItemId,
        target: memo::Target,
        text: String,
        effects: &mut Vec<Effect>,
        pressed: bool,
    ) {
        if self.modal != ModalState::None || !self.can_edit() || self.item(item).is_none() {
            return;
        }
        self.right_menu_press = RightMenuPress::Idle;
        if !pressed {
            self.command(Command::Raise(item), effects);
        }
        self.memo_serial = self
            .memo_serial
            .checked_add(1)
            .expect("memo session exhausted");
        let edit = memo::Edit {
            item,
            session: memo::Session(self.memo_serial),
            target,
        };
        self.modal = ModalState::Reject(memo::RejectModal::MemoEdit(edit));
        effects.push(Effect::BeginMemoEdit { edit, text });
    }
}
