//! Exact page-key edit state prepared off the UI thread for cross-folder grids.
//!
//! The keyed snapshot owns values for one accepted item generation. Index maps are only a
//! projection of those values onto that generation's order; absence from an index map does not
//! prove that a page has no durable edit.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::grid_item::GridItem;
use crate::page_edit_write_epoch::{PAGE_EDIT_WRITES, WriteStamp};

pub(crate) struct StablePageEditProjection {
    pub snapshot: PageEditSnapshot,
    pub projection: PageEditProjection,
    pub stamp: WriteStamp,
}

pub(crate) enum ReconcileReady {
    Full(StablePageEditProjection),
    Keys {
        prepared: StablePageEditProjection,
        indices: Vec<usize>,
    },
}

impl ReconcileReady {
    pub(crate) fn stamp(&self) -> WriteStamp {
        match self {
            Self::Full(prepared) | Self::Keys { prepared, .. } => prepared.stamp,
        }
    }
}

pub(crate) struct ReconcilePending {
    pub context_id: super::viewer_context_registry::ViewerContextId,
    pub items_generation: u64,
    pub page_edit_revision: u64,
    pub order: Option<Arc<PageKeyOrder>>,
    pub cancel: Arc<AtomicBool>,
    pub receiver: std::sync::mpsc::Receiver<Result<Option<ReconcileReady>, String>>,
    pub started_stamp: WriteStamp,
    pub retry_attempt: u8,
}

pub(crate) enum ReconcileStatus {
    Building(ReconcileBuild),
    Running(ReconcilePending),
    Failed {
        context_id: super::viewer_context_registry::ViewerContextId,
        items_generation: u64,
        page_edit_revision: u64,
        completed_writes: u64,
        retry_attempt: u8,
        retry_at: std::time::Instant,
    },
}

/// Repeated transient DB failures keep retrying, but never busy-poll the UI thread.
pub(crate) fn reconcile_retry_delay(attempt: u8) -> std::time::Duration {
    let shift = attempt.saturating_sub(1).min(6);
    std::time::Duration::from_millis((100_u64 << shift).min(4_000))
}

pub(crate) struct ReconcileBuild {
    pub context_id: super::viewer_context_registry::ViewerContextId,
    pub items_generation: u64,
    pub page_edit_revision: u64,
    pub item_count: usize,
    pub builder: PageKeyOrderBuilder,
    pub overlay: Option<PageEditSnapshot>,
    pub availability: PageEditAvailability,
    pub retry_attempt: u8,
}

impl Drop for ReconcilePending {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct PageEditAvailability {
    pub adjustment: bool,
    pub export_crop: bool,
    pub view_trim: bool,
    pub mask: bool,
    pub conceal: bool,
    pub comic: bool,
    pub local_adjust: bool,
}

impl PageEditAvailability {
    pub(crate) fn for_app(app: &super::App) -> Self {
        Self {
            adjustment: app.adjustment_db.is_some(),
            export_crop: app.export_crop_db.is_some(),
            view_trim: app.view_trim_db.is_some(),
            mask: app.mask_db.is_some(),
            conceal: app.conceal_db.is_some(),
            comic: app.comic_db.is_some(),
            local_adjust: app.local_adjust_db.is_some(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct PageEditSnapshot {
    pub adjustment: HashMap<String, crate::adjustment::AdjustParams>,
    pub export_crop: HashMap<String, crate::export_crop::CropSettings>,
    pub view_trim: HashMap<String, crate::view_trim::ViewTrimPageOverride>,
    pub mask: HashSet<String>,
    pub conceal: HashSet<String>,
    pub comic: HashSet<String>,
    pub local_adjust: HashSet<String>,
    pub(crate) order: Arc<PageKeyOrder>,
    pub(crate) stamp: Option<WriteStamp>,
    /// Unsaved local-adjust layers take precedence over a later DB read until write completion.
    pub(crate) volatile_keys: HashSet<String>,
}

/// The accepted page order without another key-to-index map or a clone of `GridItem`.
/// Empty adjacent offsets denote structural items, which have no page edit key.
#[derive(Clone, Debug, Default)]
pub(crate) struct PageKeyOrder {
    pub(super) bytes: Vec<u8>,
    pub(super) offsets: Vec<u32>,
}

#[derive(Default)]
pub(crate) struct PageKeyOrderBuilder {
    bytes: Vec<u8>,
    offsets: Vec<u32>,
}

impl PageKeyOrderBuilder {
    pub(crate) fn new() -> Self {
        Self {
            bytes: Vec::new(),
            offsets: vec![0],
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.offsets.len().saturating_sub(1)
    }

    pub(crate) fn push(&mut self, item: &GridItem) -> Result<(), String> {
        if let Some(key) = crate::edit_source::page_key_for_grid_item(item) {
            self.bytes.extend_from_slice(key.as_bytes());
        }
        self.offsets.push(
            u32::try_from(self.bytes.len())
                .map_err(|_| "page-key order exceeds 4 GiB".to_owned())?,
        );
        Ok(())
    }

    pub(crate) fn finish(mut self) -> PageKeyOrder {
        self.bytes.shrink_to_fit();
        self.offsets.shrink_to_fit();
        PageKeyOrder {
            bytes: self.bytes,
            offsets: self.offsets,
        }
    }
}

impl PageKeyOrder {
    pub(crate) fn from_items(items: &[GridItem]) -> Result<Self, String> {
        let mut order = PageKeyOrderBuilder::new();
        for item in items {
            order.push(item)?;
        }
        Ok(order.finish())
    }

    pub(crate) fn len(&self) -> usize {
        self.offsets.len().saturating_sub(1)
    }

    pub(crate) fn key_at(&self, index: usize) -> Option<&str> {
        let start = *self.offsets.get(index)? as usize;
        let end = *self.offsets.get(index + 1)? as usize;
        (start != end).then(|| std::str::from_utf8(&self.bytes[start..end]).expect("UTF-8 key"))
    }

    #[cfg(test)]
    pub(crate) fn retained_bytes(&self) -> usize {
        self.bytes.capacity() + self.offsets.capacity() * std::mem::size_of::<u32>()
    }

    /// Follow a removal of listing rows. `removed` is ascending.
    pub(crate) fn without_indices(&self, removed: &[usize]) -> Self {
        let mut next = Self {
            bytes: Vec::with_capacity(self.bytes.len()),
            offsets: Vec::with_capacity(self.offsets.len()),
        };
        next.offsets.push(0);
        for index in 0..self.len() {
            if removed.binary_search(&index).is_ok() {
                continue;
            }
            let (start, end) = (self.offsets[index], self.offsets[index + 1]);
            next.bytes
                .extend_from_slice(&self.bytes[start as usize..end as usize]);
            next.offsets
                .push(next.offsets[next.offsets.len() - 1] + (end - start));
        }
        next
    }

    pub(crate) fn subset_for_keys(
        &self,
        keys: &HashSet<String>,
    ) -> Result<(Arc<Self>, Vec<usize>), String> {
        let mut subset = Self {
            bytes: Vec::new(),
            offsets: vec![0],
        };
        let mut indices = Vec::new();
        for index in 0..self.len() {
            let Some(key) = self.key_at(index) else {
                continue;
            };
            if !keys.contains(key) {
                continue;
            }
            subset.bytes.extend_from_slice(key.as_bytes());
            subset.offsets.push(
                u32::try_from(subset.bytes.len())
                    .map_err(|_| "page-key subset exceeds 4 GiB".to_owned())?,
            );
            indices.push(index);
        }
        Ok((Arc::new(subset), indices))
    }
}

#[derive(Debug, Default)]
pub(crate) struct PageEditProjection {
    pub adjustment: HashMap<usize, crate::adjustment::AdjustParams>,
    pub export_crop: HashMap<usize, crate::export_crop::CropSettings>,
    pub export_crop_pages: HashSet<usize>,
    pub view_trim: HashMap<usize, crate::view_trim::ViewTrimPageOverride>,
    pub mask: HashSet<usize>,
    pub conceal: HashSet<usize>,
    pub comic: HashSet<usize>,
    pub local_adjust: HashSet<usize>,
}

impl PageEditSnapshot {
    pub(crate) fn apply_view_trim_overlay(
        &mut self,
        overrides: &[(String, Option<crate::view_trim::ViewTrimPageOverride>)],
    ) {
        for (key, value) in overrides {
            Self::set_value(&mut self.view_trim, key, value.as_ref());
        }
    }

    pub(crate) fn apply_read_key_values(
        &mut self,
        read: &Self,
        key: &str,
        preserve_view_trim: bool,
    ) {
        Self::set_value(&mut self.adjustment, key, read.adjustment.get(key));
        Self::set_value(&mut self.export_crop, key, read.export_crop.get(key));
        if !preserve_view_trim {
            Self::set_value(&mut self.view_trim, key, read.view_trim.get(key));
        }
        Self::set_presence(&mut self.mask, key, read.mask.contains(key));
        Self::set_presence(&mut self.conceal, key, read.conceal.contains(key));
        Self::set_presence(&mut self.comic, key, read.comic.contains(key));
        if !self.volatile_keys.contains(key) {
            Self::set_presence(&mut self.local_adjust, key, read.local_adjust.contains(key));
        }
    }

    pub(crate) fn volatile_overlay(&self) -> Self {
        let mut overlay = Self::default();
        overlay.volatile_keys = self.volatile_keys.clone();
        for key in &self.volatile_keys {
            Self::set_presence(
                &mut overlay.local_adjust,
                key,
                self.local_adjust.contains(key),
            );
        }
        overlay
    }

    pub(crate) fn apply_volatile_overlay(&mut self, overlay: &Self) {
        for key in &overlay.volatile_keys {
            Self::set_presence(
                &mut self.local_adjust,
                key,
                overlay.local_adjust.contains(key),
            );
        }
        self.volatile_keys
            .extend(overlay.volatile_keys.iter().cloned());
    }

    pub(crate) fn load_and_project(
        items: &[GridItem],
        available: PageEditAvailability,
        cancel: &AtomicBool,
    ) -> Result<Option<(Self, PageEditProjection)>, String> {
        let order = Arc::new(PageKeyOrder::from_items(items)?);
        Self::load_and_project_order(order, available, cancel)
    }

    fn load_and_project_order(
        order: Arc<PageKeyOrder>,
        available: PageEditAvailability,
        cancel: &AtomicBool,
    ) -> Result<Option<(Self, PageEditProjection)>, String> {
        let keys = (0..order.len())
            .filter_map(|index| order.key_at(index).map(str::to_owned))
            .collect::<Vec<_>>();
        let key_refs = keys.iter().map(String::as_str).collect::<Vec<_>>();
        let mut snapshot = Self::default();
        snapshot.order = order;
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        if !keys.is_empty() {
            if available.adjustment {
                snapshot.adjustment = crate::adjustment_db::AdjustmentDb::open_readonly()
                    .map_err(|e| format!("補正 DB を読み込めませんでした: {e}"))?
                    .load_page_params_many(&key_refs);
            }
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            if available.export_crop {
                snapshot.export_crop = crate::export_crop::CropDb::open_readonly(
                    &crate::export_crop::CropDb::db_path(),
                )
                .map_err(|e| format!("切り取り DB を読み込めませんでした: {e}"))?
                .load_many(&key_refs);
            }
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            if available.view_trim {
                snapshot.view_trim = crate::view_trim_db::ViewTrimDb::open_existing_read_only_at(
                    &crate::data_dir::get().join("view_trim.db"),
                )
                .map_err(|e| format!("表示トリミング DB を読み込めませんでした: {e}"))?
                .map(|db| db.load_page_overrides_many(&key_refs))
                .unwrap_or_default();
            }
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            if available.mask {
                snapshot.mask = crate::mask_db::MaskDb::open_readonly()
                    .map_err(|e| format!("消しゴム DB を読み込めませんでした: {e}"))?
                    .load_existing_mask_keys(&key_refs);
            }
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            if available.conceal {
                snapshot.conceal = crate::conceal_db::ConcealDb::open_readonly(
                    &crate::conceal_db::ConcealDb::db_path(),
                )
                .map_err(|e| format!("隠蔽加工 DB を読み込めませんでした: {e}"))?
                .load_existing_conceal_keys(&key_refs);
            }
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            if available.comic {
                snapshot.comic = crate::comic_db::ComicDb::open_readonly()
                    .map_err(|e| format!("注釈 DB を読み込めませんでした: {e}"))?
                    .load_existing_comic_keys(&key_refs);
            }
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            if available.local_adjust {
                snapshot.local_adjust = crate::local_adjust_db::LocalAdjustDb::open_readonly(
                    &crate::local_adjust_db::LocalAdjustDb::db_path(),
                )
                .map_err(|e| format!("補正レイヤー DB を読み込めませんでした: {e}"))?
                .load_existing_layer_keys(&keys);
            }
        }
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let projection = snapshot.project_order();
        Ok((!cancel.load(Ordering::Relaxed)).then_some((snapshot, projection)))
    }

    /// Only call for a prepared view. Large projection stays in its prepare worker.
    pub(crate) fn project(&self, items: &[GridItem]) -> PageEditProjection {
        let mut projection = PageEditProjection::default();
        for (index, item) in items.iter().enumerate() {
            let Some(key) = crate::edit_source::page_key_for_grid_item(item) else {
                continue;
            };
            if let Some(value) = self.adjustment.get(&key) {
                projection.adjustment.insert(index, value.clone());
            }
            if let Some(value) = self.export_crop.get(&key) {
                projection.export_crop.insert(index, *value);
                projection.export_crop_pages.insert(index);
            }
            if let Some(value) = self.view_trim.get(&key) {
                projection.view_trim.insert(index, *value);
            }
            if self.mask.contains(&key) {
                projection.mask.insert(index);
            }
            if self.conceal.contains(&key) {
                projection.conceal.insert(index);
            }
            if self.comic.contains(&key) {
                projection.comic.insert(index);
            }
            if self.local_adjust.contains(&key) {
                projection.local_adjust.insert(index);
            }
        }
        projection
    }

    pub(crate) fn project_order(&self) -> PageEditProjection {
        let mut projection = PageEditProjection::default();
        for index in 0..self.order.len() {
            let Some(key) = self.order.key_at(index) else {
                continue;
            };
            if let Some(value) = self.adjustment.get(key) {
                projection.adjustment.insert(index, value.clone());
            }
            if let Some(value) = self.export_crop.get(key) {
                projection.export_crop.insert(index, *value);
                projection.export_crop_pages.insert(index);
            }
            if let Some(value) = self.view_trim.get(key) {
                projection.view_trim.insert(index, *value);
            }
            if self.mask.contains(key) {
                projection.mask.insert(index);
            }
            if self.conceal.contains(key) {
                projection.conceal.insert(index);
            }
            if self.comic.contains(key) {
                projection.comic.insert(index);
            }
            if self.local_adjust.contains(key) {
                projection.local_adjust.insert(index);
            }
        }
        projection
    }

    pub(crate) fn project_local_adjust(&self) -> HashSet<usize> {
        (0..self.order.len())
            .filter(|&index| {
                self.order
                    .key_at(index)
                    .is_some_and(|key| self.local_adjust.contains(key))
            })
            .collect()
    }

    pub(crate) fn merge_from(&mut self, other: Self) {
        self.adjustment.extend(other.adjustment);
        self.export_crop.extend(other.export_crop);
        self.view_trim.extend(other.view_trim);
        self.mask.extend(other.mask);
        self.conceal.extend(other.conceal);
        self.comic.extend(other.comic);
        self.local_adjust.extend(other.local_adjust);
    }

    pub(crate) fn load_and_project_stable(
        items: &[GridItem],
        available: PageEditAvailability,
        cancel: &AtomicBool,
    ) -> Result<Option<StablePageEditProjection>, String> {
        let before = PAGE_EDIT_WRITES.sample();
        if before.active_writers != 0 {
            return Ok(None);
        }
        let Some((snapshot, projection)) = Self::load_and_project(items, available, cancel)? else {
            return Ok(None);
        };
        let after = PAGE_EDIT_WRITES.sample();
        Ok(Self::stable_projection(before, after, snapshot, projection))
    }

    pub(crate) fn load_and_project_order_stable(
        order: Arc<PageKeyOrder>,
        available: PageEditAvailability,
        cancel: &AtomicBool,
    ) -> Result<Option<StablePageEditProjection>, String> {
        let before = PAGE_EDIT_WRITES.sample();
        if before.active_writers != 0 {
            return Ok(None);
        }
        let Some((snapshot, projection)) = Self::load_and_project_order(order, available, cancel)?
        else {
            return Ok(None);
        };
        let after = PAGE_EDIT_WRITES.sample();
        Ok(Self::stable_projection(before, after, snapshot, projection))
    }

    pub(crate) fn stable_projection(
        before: WriteStamp,
        after: WriteStamp,
        mut snapshot: Self,
        projection: PageEditProjection,
    ) -> Option<StablePageEditProjection> {
        snapshot.stamp = Some(after);
        crate::page_edit_write_epoch::EditWriteEpoch::read_is_stable(before, after).then_some(
            StablePageEditProjection {
                snapshot,
                projection,
                stamp: after,
            },
        )
    }

    fn set_value<T: Clone>(map: &mut HashMap<String, T>, key: &str, value: Option<&T>) {
        if let Some(value) = value {
            map.insert(key.to_owned(), value.clone());
        } else {
            map.remove(key);
        }
    }

    fn set_presence(set: &mut HashSet<String>, key: &str, present: bool) {
        if present {
            set.insert(key.to_owned());
        } else {
            set.remove(key);
        }
    }

    pub(super) fn sync_key(&mut self, key: &str, index: usize, app: &super::App) {
        Self::set_value(
            &mut self.adjustment,
            key,
            app.adjustment_page_params.get(&index),
        );
        Self::set_value(
            &mut self.export_crop,
            key,
            app.export_crop_page_settings.get(&index),
        );
        Self::set_value(
            &mut self.view_trim,
            key,
            app.view_trim_page_overrides.get(&index),
        );
        Self::set_presence(&mut self.mask, key, app.mask_pages.contains(&index));
        Self::set_presence(&mut self.conceal, key, app.conceal_pages.contains(&index));
        Self::set_presence(&mut self.comic, key, app.comic_pages.contains(&index));
        Self::set_presence(
            &mut self.local_adjust,
            key,
            app.local_adjust_pages.contains(&index),
        );
    }
}
