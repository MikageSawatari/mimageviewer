//! The order supplied by the reducer is bottom-to-top. USER32's insert-after
//! names the window immediately ABOVE the target (not below it).
use super::model::ItemId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InsertAfter {
    Item(ItemId),
    Top,
    Topmost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Image(ItemId),
    Memo(ItemId),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PairAfter {
    Window(Part),
    Top,
    Topmost,
    NormalBand,
}

/// Top-to-bottom operations. The upper neighbour is always its IMAGE (the
/// bottom of that neighbour's pair). Never insert behind its upper memo.
pub(crate) fn pair(item: ItemId, after: PairAfter, has_memo: bool) -> Vec<(Part, PairAfter)> {
    if has_memo {
        vec![
            (Part::Memo(item), after),
            (Part::Image(item), PairAfter::Window(Part::Memo(item))),
        ]
    } else {
        vec![(Part::Image(item), after)]
    }
}
impl From<InsertAfter> for PairAfter {
    fn from(after: InsertAfter) -> Self {
        match after {
            InsertAfter::Item(item) => Self::Window(Part::Image(item)),
            InsertAfter::Top => Self::Top,
            InsertAfter::Topmost => Self::Topmost,
        }
    }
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
    fn memo_pairs_keep_lower_memos_below_the_upper_image_in_each_band() {
        let low = ItemId(1);
        let high = ItemId(2);
        assert_eq!(
            pair(low, InsertAfter::Item(high).into(), true),
            vec![
                (Part::Memo(low), PairAfter::Window(Part::Image(high))),
                (Part::Image(low), PairAfter::Window(Part::Memo(low))),
            ]
        );
        for after in [PairAfter::Top, PairAfter::Topmost, PairAfter::NormalBand] {
            assert_eq!(
                pair(high, after, true),
                vec![
                    (Part::Memo(high), after),
                    (Part::Image(high), PairAfter::Window(Part::Memo(high)))
                ]
            );
            assert_eq!(pair(high, after, false), vec![(Part::Image(high), after)]);
        }
    }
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
