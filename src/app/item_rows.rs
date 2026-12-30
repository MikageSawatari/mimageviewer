//! The ownership boundary for replacing the mounted listing's row space.
use super::*;
use page_edit_snapshot::PageEditProjection;

pub(super) enum RowPageEdits {
    /// Keep a row's accepted values only while the same page stays on that row.
    Reset,
    Carry(Box<CarriedPageEdits>),
}

pub(super) struct CarriedPageEdits {
    pub(super) projection: PageEditProjection,
    pub(super) local_documents:
        std::collections::HashMap<usize, local_adjust_core::LocalAdjustmentLayers>,
    pub(super) selected_layers: std::collections::HashMap<usize, usize>,
}

impl App {
    /// Returns the old rows. Finish tools at the caller's existing ownership boundary.
    pub(super) fn replace_item_rows(
        &mut self,
        items: Vec<GridItem>,
        edits: RowPageEdits,
    ) -> Vec<GridItem> {
        // 1. Finish while indices still refer to the old rows.
        self.finish_export_crop_drag(crate::ui_crop::OverlayDragEnd::OwnerChanged);
        self.finish_sns_split_drag(crate::ui_crop::OverlayDragEnd::OwnerChanged);
        self.persist_pending_view_trim_state();
        // 2. Discard without projecting back into the departing index space.
        let edits = match edits {
            RowPageEdits::Reset => CarriedPageEdits {
                projection: self.take_unchanged_row_page_edits(&items),
                // Loaded documents are a cache of `local_adjust_pages`; they reload on demand.
                local_documents: Default::default(),
                selected_layers: Default::default(),
            },
            RowPageEdits::Carry(edits) => *edits,
        };
        self.discard_row_page_edits();
        // 3. Publish rows, then install the values that belong to them.
        let previous = std::mem::replace(&mut self.items, items);
        self.bump_items_generation();
        let CarriedPageEdits {
            projection,
            local_documents,
            selected_layers,
        } = edits;
        self.adjustment_page_params = projection.adjustment;
        self.export_crop_page_settings = projection.export_crop;
        self.export_crop_pages = projection.export_crop_pages;
        self.view_trim_page_overrides = projection.view_trim;
        self.mask_pages = projection.mask;
        self.conceal_pages = projection.conceal;
        self.comic_pages = projection.comic;
        self.local_adjust_pages = projection.local_adjust;
        self.local_adjust_page_layers = local_documents;
        self.local_adjust_selected_layers = selected_layers;
        // 4. Live owners and pending writes take precedence over carried/DB values.
        self.reproject_page_edit_owners();
        previous
    }

    /// Readers take a missing value as "not edited", so a row that keeps its page keeps its
    /// values even when the caller does not reread them. Only edited rows compare keys.
    fn take_unchanged_row_page_edits(&mut self, items: &[GridItem]) -> PageEditProjection {
        let mut taken = PageEditProjection {
            adjustment: std::mem::take(&mut self.adjustment_page_params),
            export_crop: std::mem::take(&mut self.export_crop_page_settings),
            export_crop_pages: std::mem::take(&mut self.export_crop_pages),
            view_trim: std::mem::take(&mut self.view_trim_page_overrides),
            mask: std::mem::take(&mut self.mask_pages),
            conceal: std::mem::take(&mut self.conceal_pages),
            comic: std::mem::take(&mut self.comic_pages),
            local_adjust: std::mem::take(&mut self.local_adjust_pages),
        };
        let mut unchanged = std::collections::HashMap::<usize, bool>::new();
        let mut keep = |idx: usize| {
            *unchanged.entry(idx).or_insert_with(|| {
                let (Some(old), Some(new)) = (self.items.get(idx), items.get(idx)) else {
                    return false;
                };
                let key = crate::edit_source::page_key_for_grid_item;
                old.has_page_data() && (old == new || key(old) == key(new))
            })
        };
        taken.adjustment.retain(|&idx, _| keep(idx));
        taken.export_crop.retain(|&idx, _| keep(idx));
        taken.view_trim.retain(|&idx, _| keep(idx));
        for pages in [
            &mut taken.export_crop_pages,
            &mut taken.mask,
            &mut taken.conceal,
            &mut taken.comic,
            &mut taken.local_adjust,
        ] {
            pages.retain(|&idx| keep(idx));
        }
        taken
    }

    pub(super) fn discard_row_page_edits(&mut self) {
        self.page_edit_reconcile_pending = None;
        self.page_edit_snapshot = None;
        self.adjustment_page_params.clear();
        self.local_adjust_page_layers.clear();
        self.local_adjust_load_states.clear();
        self.local_adjust_pages.clear();
        self.local_adjust_selected_layers.clear();
        self.export_crop_page_settings.clear();
        self.export_crop_pages.clear();
        self.view_trim_page_apply_root_idx = None;
        self.view_trim_page_spread_separate = self.view_trim_book_settings.spread_separate;
        self.view_trim_page_overrides.clear();
        self.view_trim_dirty_page_overrides.clear();
        self.mask_pages.clear();
        self.conceal_pages.clear();
        self.comic_pages.clear();
        // 進行中のスタンプ埋め込み worker は別フォルダ/別ページへ移ったので破棄 (R2-6)。
        if let Some(p) = self.stamp_embed_pending.take() {
            p.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// Reads the rows' edits in the background. Accepted values stay until the read is adopted.
    pub(crate) fn schedule_row_page_edit_prepare(
        &mut self,
        retry_attempt: u8,
        overlay: Option<page_edit_snapshot::PageEditSnapshot>,
    ) {
        // Only a fixed batch of GridItem keys is normalized per frame. The compact order is
        // finalized and queried on a worker, without cloning the whole item list on the UI.
        self.page_edit_reconcile_pending = Some(page_edit_snapshot::ReconcileStatus::Building(
            page_edit_snapshot::ReconcileBuild {
                context_id: self.virtual_list_context_id(),
                items_generation: self.items_generation,
                page_edit_revision: self.page_edit_revision,
                item_count: self.items.len(),
                builder: page_edit_snapshot::PageKeyOrderBuilder::new(),
                overlay,
                availability: page_edit_snapshot::PageEditAvailability::for_app(self),
                retry_attempt,
            },
        ));
        if let Some(ctx) = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.repaint_context() {
            ctx.request_repaint();
        }
    }

    pub(super) fn install_prepared_aggregate_items_with_page_edits(
        &mut self,
        recipe: book_materialization::ProjectionRecipe,
        items: Vec<GridItem>,
        image_metas: Vec<Option<(i64, i64)>>,
        page_identity_index: Arc<file_type_resume::PreparedPageIdentityIndex>,
        edits: RowPageEdits,
    ) {
        if !matches!(recipe, book_materialization::ProjectionRecipe::OrdinaryList)
            || !matches!(
                self.top_level_grid_view.surface(),
                top_level_grid_view::TopLevelGridSurface::Folder
            )
        {
            self.retire_folder_order_for_listing();
        }
        // Only a same-document book reprojection retains direction evidence. Other
        // aggregate owners (Search/Collection) keep their existing source retirement.
        let retained_source = match (&recipe, &self.spread_presentation_source) {
            (
                book_materialization::ProjectionRecipe::Book(
                    book_materialization::BookScope::Document(path),
                ),
                SpreadPresentationSource::Document { key, .. },
            ) if crate::folder_tree::path_eq(path, key)
                && self
                    .current_folder
                    .as_deref()
                    .is_some_and(|folder| crate::folder_tree::path_eq(folder, key)) =>
            {
                Some(self.spread_presentation_source.clone())
            }
            _ => None,
        };
        self.install_new_items_inner(items, image_metas, false, edits);
        if let Some(source) = retained_source {
            self.spread_presentation_source = source;
        }
        self.projection_recipe = recipe;
        let previous = std::mem::replace(&mut self.page_identity_index, page_identity_index);
        self.retire_smart_folder_payloads([
            Box::new(previous) as smart_folder::RetiredSmartFolderPayload
        ]);
    }

    pub(super) fn push_tail_item_row(&mut self, item: GridItem) {
        // An order that has not been filled yet stays empty; a lone tail offset would name
        // the first row instead.
        if let Some(snapshot) = self
            .page_edit_snapshot
            .as_mut()
            .filter(|snapshot| snapshot.order.offsets.len() == self.items.len() + 1)
        {
            Arc::make_mut(&mut snapshot.order).append_item_row(&item);
        }
        self.items.push(item);
        self.restart_first_page_edit_read();
    }

    /// Rows changed in place are not the ones the unfinished first read was reserved for.
    fn restart_first_page_edit_read(&mut self) {
        if !self.saved_page_edits_pending() {
            return;
        }
        let overlay = match self.page_edit_reconcile_pending.take() {
            Some(page_edit_snapshot::ReconcileStatus::Building(build)) => build.overlay,
            _ => None,
        };
        self.schedule_row_page_edit_prepare(0, overlay);
    }

    pub(super) fn truncate_item_rows(&mut self, len: usize) {
        // The next tail reuses these indices.
        self.persist_pending_view_trim_state();
        self.adjustment_page_params.retain(|idx, _| *idx < len);
        self.local_adjust_page_layers.retain(|idx, _| *idx < len);
        self.local_adjust_selected_layers
            .retain(|idx, _| *idx < len);
        self.export_crop_page_settings.retain(|idx, _| *idx < len);
        self.view_trim_page_overrides.retain(|idx, _| *idx < len);
        for pages in [
            &mut self.local_adjust_pages,
            &mut self.export_crop_pages,
            &mut self.view_trim_dirty_page_overrides,
            &mut self.mask_pages,
            &mut self.conceal_pages,
            &mut self.comic_pages,
        ] {
            pages.retain(|idx| *idx < len);
        }
        if let Some(snapshot) = self.page_edit_snapshot.as_mut() {
            Arc::make_mut(&mut snapshot.order).truncate_item_rows(len);
        }
        self.items.truncate(len);
        self.restart_first_page_edit_read();
    }
}

impl page_edit_snapshot::PageKeyOrder {
    fn append_item_row(&mut self, item: &GridItem) {
        if let Some(key) = crate::edit_source::page_key_for_grid_item(item) {
            self.bytes.extend_from_slice(key.as_bytes());
        }
        self.offsets
            .push(u32::try_from(self.bytes.len()).expect("page-key order exceeds 4 GiB"));
    }

    fn truncate_item_rows(&mut self, len: usize) {
        if len < self.len() {
            self.bytes.truncate(self.offsets[len] as usize);
            self.offsets.truncate(len + 1);
        }
    }
}

impl App {
    /// Saved rows can diverge after deletion while a direct reader is open.
    /// Returns whether the whole row space, and therefore the generation, was replaced.
    pub(super) fn restore_direct_media_item_rows(&mut self, saved: Vec<GridItem>) -> bool {
        if self.items.get(..saved.len()) == Some(saved.as_slice()) {
            self.truncate_item_rows(saved.len());
            return false;
        }
        let mut old_indices = std::collections::HashMap::<String, Vec<usize>>::new();
        for (index, item) in self.items.iter().enumerate() {
            old_indices.entry(item.perf_key()).or_default().push(index);
        }
        let old_index = |item: &GridItem| {
            old_indices
                .get(&item.perf_key())?
                .iter()
                .copied()
                .find(|&index| self.items[index] == *item)
        };
        let remap_map =
            |map: &std::collections::HashMap<usize, crate::adjustment::AdjustParams>| {
                saved
                    .iter()
                    .enumerate()
                    .filter_map(|(new, item)| Some((new, map.get(&old_index(item)?)?.clone())))
                    .collect()
            };
        let projection = PageEditProjection {
            adjustment: remap_map(&self.adjustment_page_params),
            export_crop: saved
                .iter()
                .enumerate()
                .filter_map(|(new, item)| {
                    Some((new, *self.export_crop_page_settings.get(&old_index(item)?)?))
                })
                .collect(),
            export_crop_pages: saved
                .iter()
                .enumerate()
                .filter_map(|(new, item)| {
                    self.export_crop_pages
                        .contains(&old_index(item)?)
                        .then_some(new)
                })
                .collect(),
            view_trim: saved
                .iter()
                .enumerate()
                .filter_map(|(new, item)| {
                    Some((new, *self.view_trim_page_overrides.get(&old_index(item)?)?))
                })
                .collect(),
            mask: saved
                .iter()
                .enumerate()
                .filter_map(|(new, item)| {
                    self.mask_pages.contains(&old_index(item)?).then_some(new)
                })
                .collect(),
            conceal: saved
                .iter()
                .enumerate()
                .filter_map(|(new, item)| {
                    self.conceal_pages
                        .contains(&old_index(item)?)
                        .then_some(new)
                })
                .collect(),
            comic: saved
                .iter()
                .enumerate()
                .filter_map(|(new, item)| {
                    self.comic_pages.contains(&old_index(item)?).then_some(new)
                })
                .collect(),
            local_adjust: saved
                .iter()
                .enumerate()
                .filter_map(|(new, item)| {
                    self.local_adjust_pages
                        .contains(&old_index(item)?)
                        .then_some(new)
                })
                .collect(),
        };
        let local_documents = saved
            .iter()
            .enumerate()
            .filter_map(|(new, item)| {
                Some((
                    new,
                    self.local_adjust_page_layers
                        .get(&old_index(item)?)?
                        .clone(),
                ))
            })
            .collect();
        let selected_layers = saved
            .iter()
            .enumerate()
            .filter_map(|(new, item)| {
                Some((
                    new,
                    *self.local_adjust_selected_layers.get(&old_index(item)?)?,
                ))
            })
            .collect();
        self.replace_item_rows(
            saved,
            RowPageEdits::Carry(Box::new(CarriedPageEdits {
                projection,
                local_documents,
                selected_layers,
            })),
        );
        true
    }
}

#[cfg(test)]
#[path = "item_rows_tests.rs"]
mod tests;
