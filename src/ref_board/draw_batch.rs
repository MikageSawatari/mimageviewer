//! One presentation owner; stage IDs only, then read the latest applied frame.
//! Shared by the native executor and the native-free recording executor.
use super::{
    display_materials::MaterialStatus,
    geometry::{Rect, WindowGeometry},
    item_window::WindowOp,
    model::{ImageHash, ItemId, ItemView, NormRect},
};
use std::collections::HashSet;

#[derive(Default)]
pub(crate) struct DirtyItems(HashSet<ItemId>);
impl DirtyItems {
    pub fn mark(&mut self, item: ItemId) {
        self.0.insert(item);
    }
    pub fn remove(&mut self, item: ItemId) {
        self.0.remove(&item);
    }
    pub fn clear(&mut self) {
        self.0.clear();
    }
    pub fn is_dirty(&self) -> bool {
        !self.0.is_empty()
    }
    fn take(&mut self) -> Vec<ItemId> {
        let mut items: Vec<_> = std::mem::take(&mut self.0).into_iter().collect();
        items.sort_by_key(|item| item.0);
        items
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Frame {
    pub item: ItemId,
    pub image_hash: ImageHash,
    pub memo: String,
    pub marks: Vec<super::marks::Mark>,
    pub revision: u64,
    pub image_size: super::geometry::ImageSize,
    pub mark_preview: Option<super::marks::Mark>,
    pub toolbar: Option<super::marks::ToolbarView>,
    pub view: ItemView,
    pub preview: Option<NormRect>,
    pub border: bool,
    pub permanent_border: bool,
    pub window: WindowGeometry,
    pub dpi: u32,
    pub grips: super::geometry::GripMetrics,
    pub status: MaterialStatus,
}
pub(crate) trait Target {
    type Error;
    fn dirty(&mut self) -> &mut DirtyItems;
    fn frame(&self, item: ItemId) -> Option<Frame>;
    fn apply(&mut self, op: WindowOp) -> Result<(), Self::Error>;
    fn draw(&mut self, frame: Frame) -> Result<(), Self::Error>;
    fn commit(&mut self) -> Result<(), Self::Error>;
    fn drawing_allowed(&self) -> bool {
        true
    }
}

/// Window operations stay immediate and keep their existing order. Show is
/// the initial-presentation barrier: all created HWNDs are drawn before any of
/// them is exposed. There is no show-pending state or WM_PAINT/timer fallback.
pub(crate) fn run<T: Target>(target: &mut T, ops: Vec<WindowOp>) -> Result<(), T::Error> {
    for op in ops {
        match op {
            WindowOp::Redraw(item) => target.dirty().mark(item),
            WindowOp::Create { item, .. } => {
                target.apply(op)?;
                target.dirty().mark(item);
            }
            WindowOp::Destroy(item) => {
                target.dirty().remove(item);
                target.apply(op)?;
            }
            WindowOp::Show(_) => {
                flush(target)?;
                if target.drawing_allowed() {
                    target.apply(op)?;
                }
            }
            _ => target.apply(op)?,
        }
    }
    Ok(())
}

/// Every draw finishes its surface before the single device transaction. On
/// failure, discard this batch; only the reducer's existing rebuild may retry.
pub(crate) fn flush<T: Target>(target: &mut T) -> Result<(), T::Error> {
    let items = target.dirty().take();
    let mut drawn = false;
    for item in items {
        if !target.drawing_allowed() {
            return Ok(());
        }
        if let Some(frame) = target.frame(item) {
            target.draw(frame)?;
            drawn = true;
        }
    }
    if drawn && target.drawing_allowed() {
        target.commit()?;
    }
    Ok(())
}

/// Same native integer conversion as before batching; window geometry policy
/// remains in geometry/reducer. Recorders use this exact applied-size boundary.
pub(crate) fn physical(window: WindowGeometry) -> WindowGeometry {
    WindowGeometry {
        rect: Rect {
            x: (window.rect.x.round() as i32) as f64,
            y: (window.rect.y.round() as i32) as f64,
            width: (window.rect.width.round().clamp(1.0, i32::MAX as f64) as i32) as f64,
            height: (window.rect.height.round().clamp(1.0, i32::MAX as f64) as i32) as f64,
        },
        ..window
    }
}
