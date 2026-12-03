//! The order supplied by the reducer is bottom-to-top. USER32's insert-after
//! names the window immediately ABOVE the target (not below it).
use super::model::ItemId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InsertAfter {
    Item(ItemId),
    Top,
    Topmost,
}

pub(crate) fn insert_after(order: &[ItemId], item: ItemId, topmost: bool) -> Option<InsertAfter> {
    let index = order.iter().position(|id| *id == item)?;
    Some(match order.get(index + 1) {
        Some(above) => InsertAfter::Item(*above),
        None if topmost => InsertAfter::Topmost,
        None => InsertAfter::Top,
    })
}

/// Reapplying HWND_TOPMOST in this order leaves the confirmed order intact.
pub(crate) fn reapply_topmost(order: &[ItemId]) -> impl Iterator<Item = ItemId> + '_ {
    order.iter().copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn insert_after_is_the_next_higher_window_and_topmost_reapply_preserves_order() {
        let order = [ItemId(3), ItemId(1), ItemId(2)];
        assert_eq!(
            insert_after(&order, ItemId(3), false),
            Some(InsertAfter::Item(ItemId(1)))
        );
        assert_eq!(
            insert_after(&order, ItemId(1), true),
            Some(InsertAfter::Item(ItemId(2)))
        );
        assert_eq!(
            insert_after(&order, ItemId(2), false),
            Some(InsertAfter::Top)
        );
        assert_eq!(
            insert_after(&order, ItemId(2), true),
            Some(InsertAfter::Topmost)
        );
        let mut native = vec![ItemId(1), ItemId(2), ItemId(3)];
        for item in reapply_topmost(&order) {
            native.retain(|id| *id != item);
            native.push(item); // recording HWND_TOPMOST
        }
        assert_eq!(native, order);
    }
}
