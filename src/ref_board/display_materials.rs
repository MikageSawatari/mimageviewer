//! Native-free ownership of display requests. At most one decoded RGBA may be
//! awaiting collection, including across board closes and generation changes.
use std::collections::{HashMap, HashSet, VecDeque};

use super::{
    DISPLAY_BUDGET_BYTES, board_state::ShownItem, image_codec::MAX_LONG_EDGE, model::ImageHash,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MaterialStatus {
    Loading,
    Ready,
    Failed,
    OverBudget,
    /// The final item referencing this image was removed from this display.
    Released,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DisplayKey {
    pub generation: u64,
    pub hash: ImageHash,
}

/// Original saved dimensions own admission, independently of the device's
/// downscale limit. Process lower z first and count each immutable image once.
pub(crate) fn budget_plan(items: &[ShownItem], budget_bytes: u64) -> Vec<(ImageHash, bool)> {
    let mut ordered = items.iter().collect::<Vec<_>>();
    ordered.sort_by_key(|item| (item.z, item.id.0));
    let mut seen = HashSet::new();
    let mut used = 0_u64;
    ordered
        .into_iter()
        .filter_map(|item| {
            if !seen.insert(item.image_hash) {
                return None;
            }
            let bytes = u64::from(item.image_size.width)
                .checked_mul(u64::from(item.image_size.height))
                .and_then(|pixels| pixels.checked_mul(4));
            let total = bytes.and_then(|bytes| used.checked_add(bytes));
            let allowed = total.is_some_and(|total| total <= budget_bytes);
            if allowed {
                used = total.unwrap();
            }
            Some((item.image_hash, allowed))
        })
        .collect()
}

#[derive(Default)]
pub(crate) struct DisplayMaterials {
    generation: u64,
    statuses: HashMap<ImageHash, MaterialStatus>,
    queue: VecDeque<ImageHash>,
    in_flight: Option<DisplayKey>,
    max_long_edge: u32,
}

impl DisplayMaterials {
    /// Retire display ownership immediately, but keep the unreclaimed slot until
    /// its response is actually collected. Old RGBA must not pile up on switches.
    pub fn close_all(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.statuses.clear();
        self.queue.clear();
    }

    /// Changes are image-scoped. Released/OverBudget also tell the host to drop
    /// any previously retained bitmap for that hash. Failed hashes are not retried
    /// merely because another item or its z changed.
    pub fn reconcile(
        &mut self,
        items: &[ShownItem],
        max_long_edge: u32,
    ) -> Vec<(ImageHash, MaterialStatus)> {
        self.reconcile_with_budget(items, max_long_edge, DISPLAY_BUDGET_BYTES)
    }

    fn reconcile_with_budget(
        &mut self,
        items: &[ShownItem],
        max_long_edge: u32,
        budget_bytes: u64,
    ) -> Vec<(ImageHash, MaterialStatus)> {
        self.max_long_edge = max_long_edge.clamp(1, MAX_LONG_EDGE);
        let previous = std::mem::take(&mut self.statuses);
        let mut changes = Vec::new();
        self.queue.clear();
        for (hash, allowed) in budget_plan(items, budget_bytes) {
            let status = if allowed {
                match previous.get(&hash) {
                    Some(MaterialStatus::Ready) => MaterialStatus::Ready,
                    Some(MaterialStatus::Failed) => MaterialStatus::Failed,
                    _ => MaterialStatus::Loading,
                }
            } else {
                MaterialStatus::OverBudget
            };
            if previous.get(&hash) != Some(&status) {
                changes.push((hash, status));
            }
            self.statuses.insert(hash, status);
            if status == MaterialStatus::Loading
                && self.in_flight
                    != Some(DisplayKey {
                        generation: self.generation,
                        hash,
                    })
            {
                self.queue.push_back(hash);
            }
        }
        for hash in previous.keys() {
            if !self.statuses.contains_key(hash) {
                changes.push((*hash, MaterialStatus::Released));
            }
        }
        changes
    }

    pub fn status(&self, hash: ImageHash) -> Option<MaterialStatus> {
        self.statuses.get(&hash).copied()
    }

    /// Submission failures must also be collected through complete(key, false)
    /// so the single unreclaimed slot cannot remain occupied indefinitely.
    pub fn take_request(&mut self) -> Option<(DisplayKey, u32)> {
        if self.in_flight.is_some() {
            return None;
        }
        let hash = self.queue.pop_front()?;
        let key = DisplayKey {
            generation: self.generation,
            hash,
        };
        self.in_flight = Some(key);
        Some((key, self.max_long_edge))
    }

    /// Return true only when the host may adopt this result (success or its
    /// image-scoped failure). A stale, removed or over-budget image is discarded.
    /// An unrelated key never frees the slot owned by an outstanding request.
    pub fn complete(&mut self, key: DisplayKey, valid: bool) -> bool {
        if self.in_flight != Some(key) {
            return false;
        }
        self.in_flight = None;
        if key.generation != self.generation
            || self.statuses.get(&key.hash) != Some(&MaterialStatus::Loading)
        {
            return false;
        }
        self.statuses.insert(
            key.hash,
            if valid {
                MaterialStatus::Ready
            } else {
                MaterialStatus::Failed
            },
        );
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ref_board::{
        geometry::ImageSize,
        model::{ItemId, ItemRow, ItemView, Placement, WorkspaceId},
    };

    fn item(id: i64, hash: u8, z: i64, width: u32, height: u32) -> ShownItem {
        ShownItem::from_row(&ItemRow {
            memo: String::new(),
            marks: Vec::new(),
            id: ItemId(id),
            workspace_id: WorkspaceId(1),
            image_hash: ImageHash([hash; 32]),
            image_size: ImageSize { width, height },
            placement: Placement::default(),
            view: ItemView::default(),
            z,
        })
        .unwrap()
    }

    #[test]
    fn budget_counts_original_unique_images_in_z_order_and_keeps_smaller_followers() {
        let items = [
            item(1, 1, 30, 2, 2),
            item(2, 2, 10, 3, 2),
            item(3, 2, 20, 3, 2),
            item(4, 3, 40, 1, 1),
        ];
        assert_eq!(
            budget_plan(&items, 28),
            vec![
                (ImageHash([2; 32]), true),
                (ImageHash([1; 32]), false),
                (ImageHash([3; 32]), true),
            ]
        );
        assert_eq!(
            budget_plan(&items, 44)
                .iter()
                .filter(|(_, allowed)| *allowed)
                .count(),
            3
        );
    }

    #[test]
    fn shared_budget_and_device_limit_do_not_admit_by_downscaled_dimensions() {
        let mut materials = DisplayMaterials::default();
        // Eight unique 8192-square images fill the shared 2-GiB budget exactly.
        let items = (1..=9)
            .map(|id| item(id, id as u8, id, 8192, 8192))
            .collect::<Vec<_>>();
        let changes = materials.reconcile(&items, 2);
        assert_eq!(
            changes
                .iter()
                .filter(|(_, status)| *status == MaterialStatus::Loading)
                .count(),
            8
        );
        assert_eq!(
            materials.status(ImageHash([9; 32])),
            Some(MaterialStatus::OverBudget)
        );
        assert_eq!(materials.take_request().unwrap().1, 2);
    }

    #[test]
    fn only_one_unreclaimed_request_and_generation_changes_wait_for_old_reply() {
        let mut materials = DisplayMaterials::default();
        materials.reconcile(&[item(1, 1, 1, 2, 2), item(2, 2, 2, 2, 2)], u32::MAX);
        let (old, limit) = materials.take_request().unwrap();
        assert_eq!(limit, 8192);
        assert!(materials.take_request().is_none());
        materials.close_all();
        materials.reconcile(&[item(3, 3, 1, 2, 2)], 100);
        assert!(materials.take_request().is_none());
        assert!(!materials.complete(
            DisplayKey {
                generation: old.generation,
                hash: ImageHash([2; 32])
            },
            true
        ));
        assert!(materials.take_request().is_none());
        assert!(!materials.complete(old, true));
        let (current, limit) = materials.take_request().unwrap();
        assert_ne!(current.generation, old.generation);
        assert_eq!(current.hash, ImageHash([3; 32]));
        assert_eq!(limit, 100);
        assert!(materials.complete(current, true));
        assert_eq!(materials.status(current.hash), Some(MaterialStatus::Ready));
        assert!(!materials.complete(current, false));
        assert_eq!(materials.status(current.hash), Some(MaterialStatus::Ready));
    }

    #[test]
    fn no_longer_used_and_newly_over_budget_replies_are_discarded() {
        let mut materials = DisplayMaterials::default();
        let first = item(1, 1, 1, 2, 2);
        let second = item(2, 2, 2, 2, 2);
        materials.reconcile(&[first.clone(), second.clone()], 8192);
        let (key, _) = materials.take_request().unwrap();
        assert!(
            materials
                .reconcile(&[second.clone()], 8192)
                .contains(&(first.image_hash, MaterialStatus::Released))
        );
        assert!(!materials.complete(key, true));
        let (second_key, _) = materials.take_request().unwrap();
        materials.reconcile_with_budget(&[second], 8192, 0);
        assert!(!materials.complete(second_key, true));
        assert_eq!(
            materials.status(second_key.hash),
            Some(MaterialStatus::OverBudget)
        );
        assert!(materials.take_request().is_none());
    }

    #[test]
    fn failure_is_image_scoped_and_reconcile_keeps_ready_and_failed_results() {
        let mut materials = DisplayMaterials::default();
        let items = [item(1, 1, 1, 2, 2), item(2, 2, 2, 2, 2)];
        materials.reconcile(&items, 8192);
        let (failed, _) = materials.take_request().unwrap();
        assert!(materials.reconcile(&items, 8192).is_empty());
        assert!(materials.take_request().is_none());
        assert!(materials.complete(failed, false));
        let (ready, _) = materials.take_request().unwrap();
        assert!(materials.complete(ready, true));
        assert!(materials.reconcile(&items, 8192).is_empty());
        assert!(materials.take_request().is_none());
        assert_eq!(materials.status(failed.hash), Some(MaterialStatus::Failed));
        assert_eq!(materials.status(ready.hash), Some(MaterialStatus::Ready));
        materials.close_all();
        materials.reconcile(&items, 8192);
        assert_eq!(materials.take_request().unwrap().0.hash, failed.hash);
    }
}
