//! Immediate application of a favorite edit to a fixed set of UUIDs.
use crate::app::App;
use crate::cover_auto_crop::CoverAutoCropScope;
use crate::settings::FavoriteCoverAutoCropPreference;
use uuid::Uuid;

pub(super) struct FavoriteChangeRequest {
    pub targets: Vec<Uuid>,
    pub change: FavoriteChange,
}

#[derive(Clone, Copy)]
pub(super) enum FavoriteChange {
    ContainerIndex(bool),
    ItemIndex(bool),
    SimilarIndex(bool),
    IdleThumbnail(bool),
    IdleAutoTag(bool),
    IdleCaption(bool),
    IdleRange(crate::settings::IdlePrepareRange),
    IdleSettingsChanged,
    CoverAutoCrop(FavoriteCoverAutoCropPreference),
    SeparateStandard(bool),
    ResetViewState,
    Delete,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
enum IndexSync {
    #[default]
    None,
    Container,
    Shared,
}

#[derive(Default)]
pub(super) struct FavoriteChangeEffects {
    settings_dirty: bool,
    index_sync: IndexSync,
    idle_sync: bool,
    view_reload: bool,
}

impl App {
    /// Apply all edits from one frame, then publish the final configuration once.
    pub(super) fn apply_favorite_editor_changes(
        &mut self,
        ctx: &egui::Context,
        requests: Vec<FavoriteChangeRequest>,
        settings_dirty: bool,
        cover_before: CoverAutoCropScope,
    ) -> FavoriteChangeEffects {
        let mut effects = FavoriteChangeEffects {
            settings_dirty,
            ..Default::default()
        };
        for FavoriteChangeRequest { targets, change } in requests {
            match change {
                FavoriteChange::IdleSettingsChanged => {
                    effects.settings_dirty = true;
                    effects.idle_sync = true;
                }
                FavoriteChange::SeparateStandard(enabled) => {
                    // This editor has no current page. Both the seed and fallback are global.
                    let global = self.settings.global_preset.clone();
                    if enabled {
                        self.create_favorite_specific_default(&targets, global);
                    } else {
                        self.request_favorite_specific_default_clear(&targets, global);
                    }
                }
                FavoriteChange::ResetViewState => {
                    let targets: Vec<_> = self
                        .settings
                        .favorites
                        .iter()
                        .filter(|favorite| {
                            targets.contains(&favorite.id)
                                && self.favorite_view_states.contains_key(&favorite.id)
                        })
                        .map(|favorite| favorite.id)
                        .collect();
                    if !targets.is_empty() && self.admit_book_append_followup_mutation() {
                        let (removed, reload) =
                            self.remove_favorite_view_states_after_admission(&targets);
                        effects.view_reload |= reload;
                        if removed != 0 {
                            self.show_feedback_toast(
                                "お気に入りの表示状態をリセットしました".to_owned(),
                            );
                        }
                    }
                }
                FavoriteChange::Delete => {
                    self.delete_favorite_targets(&targets, &mut effects);
                }
                _ => {
                    for favorite in &mut self.settings.favorites {
                        if !targets.contains(&favorite.id) {
                            continue;
                        }
                        let sync = match change {
                            FavoriteChange::ContainerIndex(value)
                                if favorite.auto_index_structure != value =>
                            {
                                favorite.auto_index_structure = value;
                                IndexSync::Container
                            }
                            FavoriteChange::ItemIndex(value)
                                if favorite.auto_index_metadata != value =>
                            {
                                favorite.auto_index_metadata = value;
                                IndexSync::Shared
                            }
                            FavoriteChange::SimilarIndex(value)
                                if favorite.auto_index_similar != value =>
                            {
                                favorite.auto_index_similar = value;
                                IndexSync::Shared
                            }
                            FavoriteChange::IdleThumbnail(value)
                                if favorite.auto_index_thumbs != value =>
                            {
                                favorite.auto_index_thumbs = value;
                                IndexSync::Shared
                            }
                            FavoriteChange::IdleAutoTag(value)
                                if favorite.idle_prepare_auto_tags != value =>
                            {
                                favorite.idle_prepare_auto_tags = value;
                                IndexSync::Shared
                            }
                            FavoriteChange::IdleCaption(value)
                                if favorite.idle_prepare_captions != value =>
                            {
                                favorite.idle_prepare_captions = value;
                                IndexSync::Shared
                            }
                            FavoriteChange::IdleRange(value)
                                if favorite.idle_prepare_range != value =>
                            {
                                favorite.idle_prepare_range = value;
                                effects.idle_sync = true;
                                IndexSync::None
                            }
                            FavoriteChange::CoverAutoCrop(value)
                                if favorite.cover_auto_crop != value =>
                            {
                                favorite.cover_auto_crop = value;
                                IndexSync::None
                            }
                            _ => continue,
                        };
                        effects.settings_dirty = true;
                        effects.index_sync = effects.index_sync.max(sync);
                    }
                }
            }
        }
        match effects.index_sync {
            IndexSync::None => {}
            IndexSync::Container => self.sync_name_index_supervisors(),
            IndexSync::Shared => self.sync_shared_favorite_indexers(),
        }
        if effects.idle_sync && effects.index_sync != IndexSync::Shared {
            self.sync_idle_prepare_settings();
        }
        if effects.settings_dirty {
            self.settings.save();
        }
        if cover_before != CoverAutoCropScope::from_settings(&self.settings) {
            // Crop reload also reflects the removal of an active favorite's view state.
            self.apply_file_type_visibility_change(ctx);
        } else if effects.view_reload {
            self.apply_sort_change_reload();
        }
        effects
    }

    fn delete_favorite_targets(&mut self, targets: &[Uuid], effects: &mut FavoriteChangeEffects) {
        let targets: Vec<_> = self
            .settings
            .favorites
            .iter()
            .filter(|favorite| targets.contains(&favorite.id))
            .map(|favorite| favorite.id)
            .collect();
        if !targets.is_empty() && self.admit_book_append_followup_mutation() {
            self.settings
                .favorites
                .retain(|favorite| !targets.contains(&favorite.id));
            // Also clean up any stored rows left by older versions.
            self.apply_favorite_defaults_after_admission(targets.iter().map(|id| (*id, None)));
            effects.view_reload |= self.remove_favorite_view_states_after_admission(&targets).1;
            effects.settings_dirty = true;
            effects.index_sync = IndexSync::Shared;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adjustment::AdjustParams;
    use crate::app::{AppTestEnvForTest, setup_app_for_test};
    use crate::settings::{FavoriteEntry, FavoriteViewState, save_generation};
    use egui_kittest::kittest::Queryable;

    fn fixture() -> (AppTestEnvForTest, Vec<Uuid>) {
        let mut app = setup_app_for_test();
        for name in ["alpha", "beta", "gamma"] {
            let path = app.tmp.path().join(name);
            app.settings
                .favorites
                .push(FavoriteEntry::new(name.into(), path));
        }
        let ids = app
            .settings
            .favorites
            .iter()
            .map(|favorite| favorite.id)
            .collect();
        (app, ids)
    }

    fn apply(app: &mut App, targets: Vec<Uuid>, change: FavoriteChange) -> FavoriteChangeEffects {
        let before = CoverAutoCropScope::from_settings(&app.settings);
        app.apply_favorite_editor_changes(
            &egui::Context::default(),
            vec![FavoriteChangeRequest { targets, change }],
            false,
            before,
        )
    }

    #[test]
    fn favorite_index_batch_changes_only_targets_and_publishes_once() {
        let (mut app, ids) = fixture();
        app.settings.favorites[0].auto_index_structure = true;
        for (change, expected) in [
            (FavoriteChange::ContainerIndex(true), IndexSync::Container),
            (FavoriteChange::ContainerIndex(false), IndexSync::Container),
            (FavoriteChange::ItemIndex(true), IndexSync::Shared),
            (FavoriteChange::ItemIndex(false), IndexSync::Shared),
            (FavoriteChange::SimilarIndex(true), IndexSync::Shared),
            (FavoriteChange::SimilarIndex(false), IndexSync::Shared),
            (FavoriteChange::IdleAutoTag(true), IndexSync::Shared),
            (FavoriteChange::IdleAutoTag(false), IndexSync::Shared),
            (FavoriteChange::IdleCaption(true), IndexSync::Shared),
            (FavoriteChange::IdleCaption(false), IndexSync::Shared),
        ] {
            let saved = save_generation();
            let effects = apply(&mut app, ids[..2].to_vec(), change);
            assert!(effects.settings_dirty);
            assert_eq!(effects.index_sync, expected);
            assert_eq!(save_generation(), saved + 1);
            let flags: Vec<_> = app
                .settings
                .favorites
                .iter()
                .map(|favorite| match change {
                    FavoriteChange::ContainerIndex(_) => favorite.auto_index_structure,
                    FavoriteChange::ItemIndex(_) => favorite.auto_index_metadata,
                    FavoriteChange::SimilarIndex(_) => favorite.auto_index_similar,
                    FavoriteChange::IdleAutoTag(_) => favorite.idle_prepare_auto_tags,
                    FavoriteChange::IdleCaption(_) => favorite.idle_prepare_captions,
                    _ => unreachable!(),
                })
                .collect();
            let on = matches!(
                change,
                FavoriteChange::ContainerIndex(true)
                    | FavoriteChange::ItemIndex(true)
                    | FavoriteChange::SimilarIndex(true)
                    | FavoriteChange::IdleAutoTag(true)
                    | FavoriteChange::IdleCaption(true)
            );
            assert_eq!(flags, [on, on, false]);
            let effects = apply(&mut app, ids[..2].to_vec(), change);
            assert!(!effects.settings_dirty);
            assert_eq!(effects.index_sync, IndexSync::None);
            assert_eq!(save_generation(), saved + 1);
        }
    }

    #[test]
    fn idle_range_batches_with_container_without_rewalking_shared_list() {
        let (mut app, ids) = fixture();
        app.settings.favorites[0].auto_index_thumbs = true;
        let old =
            crate::metadata_reconfiguration::Configuration::new(&app.settings.favorites, vec![]);
        let saved = save_generation();
        let before = CoverAutoCropScope::from_settings(&app.settings);
        let effects = app.apply_favorite_editor_changes(
            &egui::Context::default(),
            vec![
                FavoriteChangeRequest {
                    targets: ids[..2].to_vec(),
                    change: FavoriteChange::IdleRange(crate::settings::IdlePrepareRange::Days7),
                },
                FavoriteChangeRequest {
                    targets: ids[..2].to_vec(),
                    change: FavoriteChange::ContainerIndex(true),
                },
            ],
            false,
            before,
        );
        assert_eq!(effects.index_sync, IndexSync::Container);
        assert!(effects.idle_sync);
        assert_eq!(save_generation(), saved + 1);
        let next =
            crate::metadata_reconfiguration::Configuration::new(&app.settings.favorites, vec![]);
        assert!(!crate::file_list_runtime::relevant_changed(&old, &next));
        let effects = apply(
            &mut app,
            ids[..2].to_vec(),
            FavoriteChange::IdleRange(crate::settings::IdlePrepareRange::Days7),
        );
        assert!(!effects.settings_dirty);
        assert_eq!(save_generation(), saved + 1);
        let effects = apply(
            &mut app,
            ids[..2].to_vec(),
            FavoriteChange::IdleThumbnail(false),
        );
        assert_eq!(effects.index_sync, IndexSync::Shared);
        assert_eq!(save_generation(), saved + 2);
    }

    #[test]
    fn favorite_unchanged_or_missing_targets_skip_save_and_index_sync() {
        let (mut app, ids) = fixture();
        let saved = save_generation();
        let revision = app.book_append_undo_revision;
        for change in [
            FavoriteChange::ContainerIndex(false),
            FavoriteChange::ItemIndex(false),
            FavoriteChange::SimilarIndex(false),
            FavoriteChange::CoverAutoCrop(FavoriteCoverAutoCropPreference::FollowGlobal),
            FavoriteChange::SeparateStandard(false),
            FavoriteChange::ResetViewState,
        ] {
            let effects = apply(&mut app, ids.clone(), change);
            assert!(!effects.settings_dirty);
            assert_eq!(effects.index_sync, IndexSync::None);
            assert!(!effects.view_reload);
        }
        let deleted_id = Uuid::new_v4();
        for change in [
            FavoriteChange::ItemIndex(true),
            FavoriteChange::SeparateStandard(true),
            FavoriteChange::Delete,
        ] {
            let effects = apply(&mut app, vec![deleted_id], change);
            assert!(!effects.settings_dirty);
            assert_eq!(effects.index_sync, IndexSync::None);
        }
        assert_eq!(save_generation(), saved);
        assert_eq!(app.book_append_undo_revision, revision);
        assert_eq!(app.meta_undo.undo_len(), 0);
        assert!(app.favorite_default_clear_confirm.is_none());
    }

    #[test]
    fn favorite_change_request_survives_reorder_and_removed_target() {
        let (mut app, ids) = fixture();
        let request = FavoriteChangeRequest {
            targets: ids[..2].to_vec(),
            change: FavoriteChange::ItemIndex(true),
        };
        app.settings.favorites.swap(0, 2);
        app.settings
            .favorites
            .retain(|favorite| favorite.id != ids[1]);
        let before = CoverAutoCropScope::from_settings(&app.settings);
        app.apply_favorite_editor_changes(&egui::Context::default(), vec![request], false, before);
        assert!(
            app.settings
                .favorite_by_id(ids[0])
                .unwrap()
                .auto_index_metadata
        );
        assert!(
            !app.settings
                .favorite_by_id(ids[2])
                .unwrap()
                .auto_index_metadata
        );
        assert!(app.settings.favorite_by_id(ids[1]).is_none());
    }

    #[test]
    fn favorite_standard_batch_create_and_identical_clear_each_have_one_undo() {
        let (mut app, ids) = fixture();
        let revision = app.book_append_undo_revision;
        apply(
            &mut app,
            ids[..2].to_vec(),
            FavoriteChange::SeparateStandard(true),
        );
        assert_eq!(app.book_append_undo_revision, revision + 1);
        assert_eq!(app.meta_undo.undo_len(), 1);
        assert_eq!(
            app.meta_undo.peek_undo().unwrap().summary(),
            "お気に入り 2 件用の標準を作成"
        );
        assert_eq!(app.adjustment_favorite_params.len(), 2);
        for id in &ids[..2] {
            assert_eq!(
                app.adjustment_favorite_params.get(id),
                Some(&app.settings.global_preset)
            );
        }
        app.apply_meta_undo();
        assert!(app.adjustment_favorite_params.is_empty());
        app.apply_meta_redo();
        assert_eq!(app.adjustment_favorite_params.len(), 2);
        apply(
            &mut app,
            ids.clone(),
            FavoriteChange::SeparateStandard(false),
        );
        assert!(app.favorite_default_clear_confirm.is_none());
        assert!(app.adjustment_favorite_params.is_empty());
        assert_eq!(app.meta_undo.undo_len(), 2);
        app.apply_meta_undo();
        assert_eq!(app.adjustment_favorite_params.len(), 2);
    }

    #[test]
    fn favorite_standard_batch_create_skips_existing_and_missing_defaults() {
        let (mut app, ids) = fixture();
        let custom = AdjustParams {
            brightness: 23.0,
            ..Default::default()
        };
        app.set_favorite_default(ids[0], custom.clone());
        let revision = app.book_append_undo_revision;
        apply(
            &mut app,
            vec![ids[0], ids[1], ids[2], Uuid::new_v4()],
            FavoriteChange::SeparateStandard(true),
        );
        assert_eq!(app.book_append_undo_revision, revision + 1);
        assert_eq!(app.adjustment_favorite_params[&ids[0]], custom);
        assert_eq!(app.adjustment_favorite_params.len(), 3);
        assert_eq!(app.meta_undo.undo_len(), 1);
        assert_eq!(
            app.meta_undo.peek_undo().unwrap().summary(),
            "お気に入り 2 件用の標準を作成"
        );
        assert_eq!(
            app.feedback_toasts_for_test.last().unwrap().0,
            "お気に入り 2 件用の標準を作成"
        );
        apply(&mut app, ids, FavoriteChange::SeparateStandard(true));
        assert_eq!(app.book_append_undo_revision, revision + 1);
        assert_eq!(app.meta_undo.undo_len(), 1);
        app.apply_meta_undo();
        assert_eq!(app.adjustment_favorite_params.len(), 1);
        assert_eq!(
            app.adjustment_favorite_params[&app.settings.favorites[0].id],
            custom
        );
    }

    #[test]
    fn favorite_standard_batch_clear_confirmation_cancels_or_clears_with_one_undo() {
        let (mut app, ids) = fixture();
        let global = app.settings.global_preset.clone();
        app.set_favorite_default(ids[0], global);
        let custom = AdjustParams {
            brightness: 23.0,
            ..app.settings.global_preset.clone()
        };
        app.set_favorite_default(ids[1], custom);
        let before = app.adjustment_favorite_params.clone();
        apply(
            &mut app,
            ids.clone(),
            FavoriteChange::SeparateStandard(false),
        );
        let pending = app.favorite_default_clear_confirm.as_ref().unwrap();
        assert_eq!(
            pending
                .targets
                .iter()
                .map(|target| target.id)
                .collect::<Vec<_>>(),
            ids[..2]
        );
        assert_eq!(pending.disappearing_count, 1);
        assert_eq!(app.adjustment_favorite_params, before);
        assert_eq!(app.meta_undo.undo_len(), 0);
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 614.0))
            .build_ui_state(
                |root_ui, app: &mut AppTestEnvForTest| {
                    app.draw_favorite_default_clear_confirm_dialog(&root_ui.ctx().clone());
                },
                app,
            );
        harness.run_steps(3);
        harness.get_by_label("選んだ 2 件のお気に入りの標準設定を解除します。");
        harness.get_by_label("1 件の専用の標準設定が消えます");
        for label in ["OK", "キャンセル"] {
            let action = harness.get_by_role_and_label(egui::accesskit::Role::Button, label);
            assert!(harness.ctx.content_rect().contains_rect(action.rect()));
        }
        harness.get_by_label("キャンセル").click();
        harness.run_steps(3);
        assert!(harness.state().favorite_default_clear_confirm.is_none());
        assert_eq!(harness.state().adjustment_favorite_params, before);
        assert_eq!(harness.state().meta_undo.undo_len(), 0);
        apply(
            harness.state_mut(),
            ids.clone(),
            FavoriteChange::SeparateStandard(false),
        );
        harness.state_mut().settings.favorites.reverse();
        // A later addition of a dedicated default must not expand the confirmed targets.
        harness
            .state_mut()
            .set_favorite_default(ids[2], AdjustParams::default());
        let new_default = harness.state().adjustment_favorite_params[&ids[2]].clone();
        harness.run_steps(3);
        let revision = harness.state().book_append_undo_revision;
        harness.get_by_label("OK").click();
        harness.run_steps(3);
        assert!(harness.state().favorite_default_clear_confirm.is_none());
        assert_eq!(harness.state().book_append_undo_revision, revision + 1);
        assert_eq!(harness.state().adjustment_favorite_params.len(), 1);
        assert_eq!(
            harness.state().adjustment_favorite_params[&ids[2]],
            new_default
        );
        assert_eq!(harness.state().meta_undo.undo_len(), 1);
        assert_eq!(
            harness.state().meta_undo.peek_undo().unwrap().summary(),
            "お気に入り 2 件用の標準を解除"
        );
        harness.state_mut().apply_meta_undo();
        for id in &ids[..2] {
            assert_eq!(
                harness.state().adjustment_favorite_params.get(id),
                before.get(id)
            );
        }
        assert_eq!(
            harness.state().adjustment_favorite_params[&ids[2]],
            new_default
        );
    }

    #[test]
    fn favorite_nested_standard_batch_preserves_page_override_through_undo() {
        use crate::grid_item::GridItem;
        let (mut app, ids) = fixture();
        let outer = app.tmp.path().join("outer");
        let inner = outer.join("inner");
        app.settings.favorites[0].path = inner.clone();
        app.settings.favorites[1].path = outer;
        app.items = vec![GridItem::Image(inner.join("page.png"))];
        app.thumbnails
            .push(crate::grid_item::ThumbnailState::Pending);
        app.settings.global_preset = AdjustParams::default();
        let outer_default = AdjustParams {
            brightness: 23.0,
            ..Default::default()
        };
        let inner_default = AdjustParams {
            brightness: 42.0,
            ..Default::default()
        };
        app.set_favorite_default(ids[0], inner_default.clone());
        app.set_favorite_default(ids[1], outer_default.clone());
        app.set_page_params(0, outer_default.clone());
        assert_eq!(app.adjustment_page_params.get(&0), Some(&outer_default));
        let before = app.adjustment_favorite_params.clone();
        // Exercise the same clear request and confirmation as the editor.
        apply(
            &mut app,
            ids[..2].to_vec(),
            FavoriteChange::SeparateStandard(false),
        );
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 614.0))
            .build_ui_state(
                |root_ui, app: &mut AppTestEnvForTest| {
                    app.draw_favorite_default_clear_confirm_dialog(&root_ui.ctx().clone());
                },
                app,
            );
        harness.run_steps(3);
        harness.get_by_label("OK").click();
        harness.run_steps(3);
        assert!(harness.state().adjustment_favorite_params.is_empty());
        assert_eq!(
            harness.state().adjustment_page_params.get(&0),
            Some(&outer_default)
        );
        harness.state_mut().apply_meta_undo();
        assert_eq!(harness.state().adjustment_favorite_params, before);
        assert_eq!(
            harness.state().adjustment_page_params.get(&0),
            Some(&outer_default)
        );
    }

    #[test]
    fn favorite_batch_delete_cleans_all_targets_once() {
        let (mut app, ids) = fixture();
        for &id in &ids {
            app.set_favorite_default(id, AdjustParams::default());
            let view = FavoriteViewState::from_settings(&app.settings);
            app.favorite_view_states.insert(id, view);
        }
        let revision = app.book_append_undo_revision;
        let saved = save_generation();
        let effects = apply(&mut app, ids[..2].to_vec(), FavoriteChange::Delete);
        assert_eq!(effects.index_sync, IndexSync::Shared);
        assert_eq!(save_generation(), saved + 1);
        assert_eq!(app.book_append_undo_revision, revision + 1);
        assert_eq!(app.settings.favorites.len(), 1);
        assert_eq!(app.settings.favorites[0].id, ids[2]);
        assert_eq!(app.adjustment_favorite_params.len(), 1);
        assert!(app.adjustment_favorite_params.contains_key(&ids[2]));
        assert_eq!(app.favorite_view_states.len(), 1);
        assert!(app.favorite_view_states.contains_key(&ids[2]));
    }

    #[test]
    fn favorite_standard_confirmed_clear_refused_during_book_order_save() {
        let (mut app, ids) = fixture();
        let global = app.settings.global_preset.clone();
        app.set_favorite_default(ids[0], global);
        app.set_favorite_default(
            ids[1],
            AdjustParams {
                brightness: 23.0,
                ..Default::default()
            },
        );
        let before = app.adjustment_favorite_params.clone();
        apply(&mut app, ids, FavoriteChange::SeparateStandard(false));
        assert!(app.favorite_default_clear_confirm.is_some());
        let root = app.tmp.path().join("books");
        std::fs::create_dir_all(root.join("book-a")).unwrap();
        app.settings.book_root = Some(root.clone());
        app.book_shelf.snapshot = Some(crate::book_order::read_snapshot(&root).unwrap());
        let writes = app.book_order_writes_for_test();
        app.fix_book_order(&egui::Context::default());
        let _request = writes.try_recv().unwrap();
        assert!(app.book_order_saving());
        let revision = app.book_append_undo_revision;
        let notices = app.feedback_toasts_for_test.len();
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 614.0))
            .build_ui_state(
                |root_ui, app: &mut AppTestEnvForTest| {
                    app.draw_favorite_default_clear_confirm_dialog(&root_ui.ctx().clone());
                },
                app,
            );
        harness.run_steps(3);
        harness.get_by_label("OK").click();
        harness.run_steps(3);
        assert!(harness.state().favorite_default_clear_confirm.is_none());
        assert_eq!(harness.state().adjustment_favorite_params, before);
        assert_eq!(harness.state().meta_undo.undo_len(), 0);
        assert_eq!(harness.state().book_append_undo_revision, revision);
        assert_eq!(harness.state().feedback_toasts_for_test.len(), notices + 1);
        assert_eq!(
            harness.state().feedback_toasts_for_test.last().unwrap().0,
            "本の順序を保存中です"
        );
    }

    #[test]
    fn favorite_batch_delete_and_standard_changes_refused_during_book_order_save() {
        let (mut app, ids) = fixture();
        let global = app.settings.global_preset.clone();
        app.set_favorite_default(ids[0], global);
        let view = FavoriteViewState::from_settings(&app.settings);
        app.favorite_view_states.insert(ids[0], view);
        let root = app.tmp.path().join("books");
        std::fs::create_dir_all(root.join("book-a")).unwrap();
        app.settings.book_root = Some(root.clone());
        app.book_shelf.snapshot = Some(crate::book_order::read_snapshot(&root).unwrap());
        let writes = app.book_order_writes_for_test();
        app.fix_book_order(&egui::Context::default());
        let _request = writes.try_recv().unwrap();
        assert!(app.book_order_saving());
        let revision = app.book_append_undo_revision;
        let saved = save_generation();
        let before = app.adjustment_favorite_params.clone();
        for change in [
            FavoriteChange::Delete,
            FavoriteChange::SeparateStandard(true),
            FavoriteChange::SeparateStandard(false),
            FavoriteChange::ResetViewState,
        ] {
            let notices = app.feedback_toasts_for_test.len();
            let effects = apply(&mut app, ids.clone(), change);
            assert_eq!(effects.index_sync, IndexSync::None);
            assert_eq!(app.settings.favorites.len(), 3);
            assert_eq!(app.adjustment_favorite_params, before);
            assert_eq!(app.favorite_view_states.len(), 1);
            assert_eq!(app.meta_undo.undo_len(), 0);
            assert_eq!(app.book_append_undo_revision, revision);
            assert_eq!(save_generation(), saved);
            assert_eq!(app.feedback_toasts_for_test.len(), notices + 1);
            assert_eq!(
                app.feedback_toasts_for_test.last().unwrap().0,
                "本の順序を保存中です"
            );
        }
    }
}
