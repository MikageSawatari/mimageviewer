//! Native-free interpretation of item input. Native adapters pass screen points,
//! never a computed view, crop, scale, or drag rectangle.
use super::*;
use crate::ref_board::model::Rotation90;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PointerButton {
    Left,
    Right,
    Middle,
    X,
}

/// One read-only admission for both native activation and store-backed Raise.
enum PressAdmission {
    Rejected,
    Raise(Origin),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ItemKey {
    Left,
    Right,
    Up,
    Down,
    One,
    Two,
    Three,
    Four,
    C,
    V,
    Delete,
    Enter,
    Escape,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExternalInputKind {
    Drop,
    Paste,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum CursorKind {
    #[default]
    Arrow,
    Move,
    Horizontal,
    Vertical,
    DiagonalDown,
    DiagonalUp,
    Cross,
}

fn cursor(hit: geometry::Hit) -> CursorKind {
    match hit {
        geometry::Hit::Outside => CursorKind::Cross,
        geometry::Hit::Inside => CursorKind::Move,
        geometry::Hit::Edge {
            left,
            right,
            top,
            bottom,
        } => {
            if (left || right) && (top || bottom) {
                if left == top {
                    CursorKind::DiagonalDown
                } else {
                    CursorKind::DiagonalUp
                }
            } else if left || right {
                CursorKind::Horizontal
            } else {
                CursorKind::Vertical
            }
        }
    }
}

impl BoardState {
    pub fn shown_items(&self) -> &[ShownItem] {
        &self.shown
    }
    pub fn z_order(&self) -> Vec<ItemId> {
        let mut items: Vec<_> = self.shown.iter().collect();
        items.sort_by_key(|item| (item.z, item.id.0));
        items.into_iter().map(|item| item.id).collect()
    }
    pub fn can_bring_to_front(&self) -> bool {
        self.run == RunState::Running
            && self.rendering != RenderRecovery::Disabled
            && bring_to_front_available(
                Some(self.display),
                self.display.selected().map(|ws| self.is_topmost(ws)),
                self.shown.len(),
            )
    }
    pub fn origin(&self) -> Option<Origin> {
        if self.ready() {
            Some(Origin {
                workspace: self.display.selected()?,
                ticket: self.ticket,
            })
        } else {
            None
        }
    }
    /// Menu admission includes the stopped/read-only-copy exception. It is
    /// independent of mutation/activation admission, and checked again at UP.
    pub(super) fn item_menu_available(&self, item: ItemId) -> bool {
        self.run == RunState::Running
            && self.ready()
            && self.mode == OperationMode::Movable
            && self.modal == ModalState::None
            && self.item(item).is_some()
            && self.edit_session_item().is_none_or(|owner| owner == item)
    }
    fn press_admission(&self, item: ItemId, button: PointerButton) -> PressAdmission {
        if button == PointerButton::X
            || self.run != RunState::Running
            || !(self.modal == ModalState::None
                || matches!(self.modal, ModalState::Reject(super::super::memo::RejectModal::ConsumedClick(held)) if held.button == button))
            || !self.edits_available()
            || self.item(item).is_none()
        {
            return PressAdmission::Rejected;
        }
        let Some(origin) = self.origin() else {
            return PressAdmission::Rejected;
        };
        match &self.gesture {
            Gesture::Idle => PressAdmission::Raise(origin),
            _ if self.edit_session_item() == Some(item) => PressAdmission::Raise(origin),
            _ => PressAdmission::Rejected,
        }
    }
    pub fn press_activates(&self, item: ItemId, button: PointerButton) -> bool {
        !matches!(self.press_admission(item, button), PressAdmission::Rejected)
    }
    pub(super) fn raise_origin(&self, item: ItemId) -> Option<Origin> {
        match self.press_admission(item, PointerButton::Left) {
            PressAdmission::Raise(origin) => Some(origin),
            PressAdmission::Rejected => None,
        }
    }
    pub fn accepts_external_input(&self, kind: ExternalInputKind) -> Option<Origin> {
        if self.run == RunState::Running
            && self.changes == ChangeState::Writable
            && self.can_edit()
            && self.modal == ModalState::None
            && (kind != ExternalInputKind::Paste || self.resource_request().is_none())
        {
            self.origin()
        } else {
            None
        }
    }
    pub fn cursor_for(&self, item: ItemId, point: Point) -> CursorKind {
        if !self.ready()
            || self.changes != ChangeState::Writable
            || self.mode != OperationMode::Movable
            || self.modal != ModalState::None
        {
            return CursorKind::Arrow;
        }
        let Some(shown) = self.item(item) else {
            return CursorKind::Arrow;
        };
        if self.toolbar_at(item, point).is_some() {
            return CursorKind::Arrow;
        }
        if let Gesture::Marking { item: owner, .. } = self.gesture {
            return if owner == item {
                CursorKind::Cross
            } else {
                CursorKind::Arrow
            };
        }
        if let Gesture::Cropping { edit, .. } = &self.gesture {
            if edit.item != item {
                return CursorKind::Arrow;
            }
            return geometry::crop_frame(&edit.session, edit.crop)
                .map(|rect| {
                    cursor(geometry::hit_test(
                        rect,
                        point,
                        self.grip_metrics(shown.monitor.dpi),
                    ))
                })
                .unwrap_or_default();
        }
        cursor(geometry::hit_test(
            shown.window.rect,
            point,
            self.grip_metrics(shown.monitor.dpi),
        ))
    }
    pub(super) fn item(&self, id: ItemId) -> Option<&ShownItem> {
        self.shown.iter().find(|item| item.id == id)
    }
    pub(super) fn item_mut(&mut self, id: ItemId) -> Option<&mut ShownItem> {
        self.shown.iter_mut().find(|item| item.id == id)
    }
    pub(super) fn set_window(&mut self, id: ItemId, window: WindowGeometry) {
        if let Some(item) = self.item_mut(id) {
            item.window = window;
        }
    }
    pub(crate) fn is_topmost(&self, workspace: WorkspaceId) -> bool {
        self.topmost.get(&workspace).copied().unwrap_or(true)
    }
    pub fn set_workspace_properties(&mut self, workspaces: &[super::super::model::Workspace]) {
        for workspace in workspaces {
            self.topmost.insert(workspace.id, workspace.topmost);
        }
    }
    pub(super) fn next_capture(&mut self) -> CaptureToken {
        self.capture_serial = self
            .capture_serial
            .checked_add(1)
            .expect("capture token exhausted");
        CaptureToken(self.capture_serial)
    }
    pub fn capture_token(&self) -> Option<CaptureToken> {
        if let Some(click) = self.memo_click() {
            return Some(click.token);
        }
        match &self.gesture {
            Gesture::Moving(drag) | Gesture::Resizing(drag, _) => Some(drag.token),
            Gesture::Marking {
                drag: Some(drag), ..
            } => Some(drag.token),
            Gesture::Cropping {
                drag: Some(drag), ..
            } => Some(drag.token),
            _ => None,
        }
    }
    pub(super) fn pointer_down(
        &mut self,
        item: ItemId,
        point: Point,
        button: PointerButton,
        modifiers: Modifiers,
        double_click: bool,
        effects: &mut Vec<Effect>,
    ) {
        // Match activation admission before hit-test/gesture early returns.
        // X never activates or mutates; right only raises (menu opens on up).
        if button == PointerButton::X {
            return;
        }
        if self.press_activates(item, button) {
            self.command(Command::Raise(item), effects);
        }
        if button == PointerButton::Right {
            return;
        }
        if let Some(layout) = self.toolbar_at(item, point) {
            if button == PointerButton::Left && !double_click {
                if let Some(tool) = layout.tool_at(point) {
                    self.select_mark_tool(item, tool, effects);
                }
            }
            return;
        }
        if matches!(self.gesture, Gesture::Marking { .. }) {
            self.mark_down(item, point, button, double_click, effects);
            return;
        }
        if let Gesture::Cropping { edit, drag } = &self.gesture {
            if edit.item != item || drag.is_some() {
                return;
            }
            let frame = geometry::crop_frame(&edit.session, edit.crop);
            if button == PointerButton::Left
                && double_click
                && frame.is_some_and(|frame| {
                    geometry::hit_test(frame, point, self.grip_metrics(edit.monitor.dpi))
                        != geometry::Hit::Outside
                })
            {
                self.command(Command::ConfirmCrop, effects);
                return;
            }
            if button != PointerButton::Left {
                return;
            }
            if geometry::hit_test(
                edit.session.editor.rect,
                point,
                self.grip_metrics(edit.monitor.dpi),
            ) == geometry::Hit::Outside
            {
                return;
            }
            let source =
                geometry::source_point(edit.session.editor, &edit.session.original_view, point);
            // Hit the same physical frame as cursor/handles, then invert the
            // selected edges. In particular, anisotropic OS widths rotate too.
            let hit = geometry::source_hit(
                &edit.session.original_view,
                frame
                    .map(|rect| {
                        geometry::hit_test(rect, point, self.grip_metrics(edit.monitor.dpi))
                    })
                    .unwrap_or(geometry::Hit::Outside),
            );
            let token = self.next_capture();
            self.pointer = PointerObservation {
                item: Some(item),
                point,
            };
            if let Gesture::Cropping { edit, drag } = &mut self.gesture {
                *drag = Some(CropDrag {
                    before: edit.crop,
                    token,
                    anchor: source,
                    hit,
                });
            }
            effects.push(Effect::AcquireCapture { item, token });
            return;
        }
        if !self.can_edit() {
            return;
        }
        let Some(shown) = self.item(item).cloned() else {
            return;
        };
        let hit = geometry::hit_test(
            shown.window.rect,
            point,
            self.grip_metrics(shown.monitor.dpi),
        );
        if hit == geometry::Hit::Outside {
            return;
        }
        self.pointer = PointerObservation {
            item: Some(item),
            point,
        };
        if button == PointerButton::Middle {
            self.command(
                Command::ResetActualSize {
                    item,
                    window: shown.window,
                    cursor: point,
                    monitor: shown.monitor,
                    view: shown.view,
                },
                effects,
            );
            return;
        }
        let drag = Drag {
            item,
            original: shown.window,
            baseline: shown.window,
            current: shown.window,
            monitor: shown.monitor.clone(),
            original_monitor: shown.monitor,
            token: CaptureToken(0),
            anchor: point,
            hit,
        };
        if hit == geometry::Hit::Inside {
            self.begin_drag(drag, Gesture::Moving, effects);
        } else {
            let kind = if modifiers.ctrl {
                ResizeKind::Crop {
                    original: shown.view.crop,
                    baseline: shown.view.crop,
                }
            } else {
                ResizeKind::Normal
            };
            self.begin_drag(drag, |drag| Gesture::Resizing(drag, kind), effects);
        }
    }
    pub(super) fn pointer_move(&mut self, item: ItemId, point: Point, effects: &mut Vec<Effect>) {
        if !point.x.is_finite() || !point.y.is_finite() {
            return;
        }
        if matches!(&self.gesture,Gesture::Moving(drag)|Gesture::Resizing(drag,_) if drag.item!=item)
        {
            return;
        }
        if self.edit_session_item().is_some_and(|owner| owner != item) {
            return;
        }
        self.pointer = PointerObservation {
            item: Some(item),
            point,
        };
        if self.gesture == Gesture::Idle {
            return;
        }
        match self.gesture.clone() {
            Gesture::Marking { .. } => self.mark_move(item, point, effects),
            Gesture::Moving(drag) => {
                let window = WindowGeometry {
                    rect: Rect {
                        x: drag.baseline.rect.x + point.x - drag.anchor.x,
                        y: drag.baseline.rect.y + point.y - drag.anchor.y,
                        ..drag.baseline.rect
                    },
                    ..drag.baseline
                };
                self.command(Command::DragTo(window), effects);
            }
            Gesture::Resizing(drag, ResizeKind::Crop { baseline, .. }) => {
                let Some(shown) = self.item(drag.item).cloned() else {
                    return;
                };
                let view = ItemView {
                    crop: baseline,
                    ..shown.view
                };
                if let Some((crop, window)) = geometry::edge_crop_from(
                    shown.image_size,
                    &view,
                    drag.baseline,
                    drag.anchor,
                    point,
                    drag.hit,
                ) {
                    if let Some(shown) = self.item_mut(drag.item) {
                        shown.view.crop = crop;
                    }
                    effects.push(Effect::ApplyView {
                        item: drag.item,
                        view: ItemView { crop, ..view },
                    });
                    self.command(Command::DragTo(window), effects);
                }
            }
            Gesture::Resizing(drag, ResizeKind::Normal) => {
                if let Some(window) =
                    geometry::resize_from(drag.baseline, drag.anchor, point, drag.hit)
                {
                    self.command(Command::DragTo(window), effects);
                }
            }
            Gesture::Cropping {
                edit,
                drag: Some(drag),
            } => {
                let source =
                    geometry::source_point(edit.session.editor, &edit.session.original_view, point);
                let crop = geometry::drag_crop(
                    drag.before,
                    drag.anchor,
                    source,
                    drag.hit,
                    Point {
                        x: 1.0 / f64::from(edit.session.size.width),
                        y: 1.0 / f64::from(edit.session.size.height),
                    },
                );
                self.command(Command::CropTo(crop), effects);
            }
            _ => {}
        }
    }
    pub(super) fn wheel(
        &mut self,
        item: ItemId,
        notches: i32,
        point: Point,
        ctrl: bool,
        effects: &mut Vec<Effect>,
    ) {
        if !self.can_edit() {
            return;
        }
        let Some(shown) = self.item(item).cloned() else {
            return;
        };
        if ctrl {
            let view = ItemView {
                opacity: geometry::wheel_opacity(shown.view.opacity, notches),
                ..shown.view
            };
            self.command(Command::SetView { item, view }, effects);
        } else if let Some(window) = geometry::wheel_zoom(shown.window, point, f64::from(notches)) {
            self.command(
                Command::CommitPlacement {
                    item,
                    window,
                    monitor: shown.monitor,
                },
                effects,
            );
        }
    }
    pub(super) fn start_crop(&mut self, item: ItemId, effects: &mut Vec<Effect>) {
        if !self.can_edit() || self.raise_origin(item).is_none() {
            return;
        }
        let Some(shown) = self.item(item) else { return };
        if let Some(session) = geometry::enter_crop(
            shown.image_size,
            &shown.view,
            shown.window,
            shown.monitor.work_area(),
        ) {
            let edit = CropEdit {
                item,
                session,
                crop: shown.view.crop,
                monitor: shown.monitor.clone(),
            };
            // Raise at entry while still Idle, before BeginCrop changes the
            // gesture. Later editor presses share activation/Raise admission too.
            self.command(Command::Raise(item), effects);
            self.command(Command::BeginCrop(edit), effects);
            // The menu may have restored another item (right down/up can land
            // on different HWNDs). Focus the accepted editor explicitly.
            effects.push(Effect::FocusItem(item));
        }
    }
    pub(super) fn key(
        &mut self,
        item: ItemId,
        key: ItemKey,
        modifiers: Modifiers,
        effects: &mut Vec<Effect>,
    ) {
        if key == ItemKey::Escape
            && matches!(&self.gesture, Gesture::Moving(drag) | Gesture::Resizing(drag, _) if drag.item == item)
        {
            self.cancel_gesture(effects);
            return;
        }
        if key == ItemKey::C && modifiers.ctrl {
            self.command(Command::CopyItem(item), effects);
            return;
        }
        if let Gesture::Marking { item: owner, .. } = self.gesture {
            if owner == item && key == ItemKey::Escape {
                self.cancel_gesture(effects);
            }
            return;
        }
        if let Gesture::Cropping { edit, .. } = &self.gesture {
            if edit.item == item {
                match key {
                    ItemKey::Enter => self.command(Command::ConfirmCrop, effects),
                    ItemKey::Escape => self.cancel_gesture(effects),
                    _ => {}
                }
            }
            return;
        }
        if !self.can_edit() {
            return;
        }
        let Some(shown) = self.item(item).cloned() else {
            return;
        };
        let mut view = shown.view;
        match key {
            ItemKey::V if modifiers.ctrl => {
                if let Some(origin) = self.accepts_external_input(ExternalInputKind::Paste) {
                    effects.push(Effect::CollectClipboard(origin));
                }
            }
            ItemKey::C => self.start_crop(item, effects),
            ItemKey::Delete => self.command(Command::RemoveItem(item), effects),
            ItemKey::One | ItemKey::Two => {
                let degrees =
                    (view.rotation as i32 + if key == ItemKey::One { 270 } else { 90 }) % 360;
                view.rotation = Rotation90::try_from(degrees).unwrap();
                self.command(Command::SetView { item, view }, effects);
            }
            ItemKey::Three | ItemKey::Four => {
                if key == ItemKey::Three {
                    view.flip_h = !view.flip_h;
                } else {
                    view.flip_v = !view.flip_v;
                }
                self.command(Command::SetView { item, view }, effects);
            }
            ItemKey::Left | ItemKey::Right | ItemKey::Up | ItemKey::Down => {
                let step = if modifiers.shift { 10.0 } else { 1.0 };
                let mut window = shown.window;
                match key {
                    ItemKey::Left => window.rect.x -= step,
                    ItemKey::Right => window.rect.x += step,
                    ItemKey::Up => window.rect.y -= step,
                    _ => window.rect.y += step,
                }
                self.command(
                    Command::CommitPlacement {
                        item,
                        window,
                        monitor: shown.monitor,
                    },
                    effects,
                );
            }
            _ => {}
        }
    }
}
