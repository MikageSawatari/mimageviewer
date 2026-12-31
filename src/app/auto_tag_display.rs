//! Initial availability and display-settings revisions have distinct UI intents.
use super::App;
use crate::auto_tags::{AutoTagDisplayStartup, AutoTagReadContext, AutoTagReadPolicy};

enum ContextChange {
    InitiallyAvailable,
    Revised,
}

impl App {
    pub(crate) fn auto_tag_read_context(&self) -> Option<AutoTagReadContext> {
        self.auto_tag_dictionary
            .as_deref()?
            .display()
            .map(|display| display.context())
    }

    pub(crate) fn apply_auto_tag_display_settings(&mut self) {
        if self
            .auto_tag_dictionary
            .as_deref_mut()
            .is_some_and(|owner| owner.update_from_settings(&self.settings))
        {
            self.publish_auto_tag_read_context();
            self.auto_tag_display_settings_changed(ContextChange::Revised);
        }
    }

    pub(crate) fn publish_auto_tag_read_context(&self) {
        if let Some(readers) = &self.agent_readers {
            readers.install_auto_tag_context(self.auto_tag_read_context().map(std::sync::Arc::new));
        }
    }

    fn auto_tag_display_settings_changed(&mut self, change: ContextChange) {
        self.auto_tag_display.clear();
        self.invalidate_tag_apply_suggestions();
        if self.tag_view.active {
            match change {
                ContextChange::InitiallyAvailable => {
                    // run is the existing execution identity, including an
                    // executed empty query. A merely unsubmitted state has none.
                    if self.tag_view.run != 0 {
                        let draft_kind = std::mem::replace(
                            &mut self.tag_view.kind_filter,
                            self.tag_view.last_executed_kind_filter,
                        );
                        self.refresh_executed_tag_view();
                        self.tag_view.kind_filter = draft_kind;
                    }
                }
                // Explicit display changes retain the established close/return route.
                ContextChange::Revised => self.close_tag_view(),
            }
        }
    }

    pub(crate) fn request_auto_tag_dictionary_reload(&mut self, ctx: &egui::Context) {
        let path = crate::data_dir::get();
        if let Some(owner) = self.auto_tag_dictionary.as_deref_mut()
            && !matches!(owner, AutoTagDisplayStartup::Failed(_))
        {
            match owner.request_reload(path, ctx.clone()) {
                Ok(_) => {}
                Err(error) => {
                    crate::logger::log(format!("auto_tag dictionary reload: {error}"));
                    self.show_feedback_warning(format!(
                        "AI タグの辞書を読み直せませんでした: {error}"
                    ));
                }
            }
            return;
        }
        self.auto_tag_dictionary = Some(Box::new(AutoTagDisplayStartup::start(
            path,
            AutoTagReadPolicy::from_settings(&self.settings),
            self.settings.auto_tag_name_mode,
            ctx.clone(),
        )));
    }

    pub(crate) fn poll_auto_tag_display_state(&mut self, ctx: &egui::Context) {
        let previous_version = self
            .auto_tag_read_context()
            .map(|context| context.settings_version);
        if let Some(owner) = self.auto_tag_dictionary.as_deref_mut() {
            owner.poll();
        } else {
            self.auto_tag_dictionary = Some(Box::new(AutoTagDisplayStartup::start(
                crate::data_dir::get(),
                AutoTagReadPolicy::from_settings(&self.settings),
                self.settings.auto_tag_name_mode,
                ctx.clone(),
            )));
        }
        let current_version = self
            .auto_tag_read_context()
            .map(|context| context.settings_version);
        if current_version != previous_version {
            self.publish_auto_tag_read_context();
            let change = if previous_version.is_none() && current_version.is_some() {
                ContextChange::InitiallyAvailable
            } else {
                ContextChange::Revised
            };
            self.auto_tag_display_settings_changed(change);
        }
        self.apply_auto_tag_display_settings();
        let warning = self
            .auto_tag_dictionary
            .as_deref_mut()
            .and_then(AutoTagDisplayStartup::take_warning);
        if let Some(warning) = warning {
            self.show_feedback_warning(warning);
        }
        for warning in self.auto_tag_display.poll() {
            self.show_feedback_warning(format!("AI のタグを読み込めませんでした: {warning}"));
        }
    }

    pub(super) fn sync_auto_tag_display_generation(&mut self) {
        let writes = &crate::auto_tags::AUTO_TAG_WRITES;
        let generation = writes.completed_generation();
        if generation == self.auto_tag_display_generation {
            return;
        }
        match writes.changed_keys_since(self.auto_tag_display_generation, generation) {
            Some(keys) => {
                for key in keys {
                    self.auto_tag_display.invalidate(&key);
                }
            }
            None => self.auto_tag_display.clear(),
        }
        self.auto_tag_display_generation = generation;
        self.invalidate_tag_apply_suggestions();
    }

    pub(crate) fn on_auto_tags_changed(&mut self, item_key: &str) {
        self.auto_tag_display.invalidate(item_key);
        self.invalidate_tag_apply_suggestions();
        self.mark_main_auto_tag_listing_dirty();
    }
    pub(crate) fn apply_auto_tag_store_effects(
        &mut self,
        effects: &crate::rename_key_migration::StoreMutationEffects,
    ) {
        self.auto_tag_display
            .invalidate_rotation_keys(effects.rotation_keys().iter().map(String::as_str));
        if effects.auto_tag_display_stale() {
            self.auto_tag_display.clear();
            self.invalidate_tag_apply_suggestions();
            self.mark_main_auto_tag_listing_dirty();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_tag_read_context_publication_shares_current_immutable_policy_without_mcp_permission() {
        use std::sync::Arc;
        let mut env = crate::app::setup_app_for_test();
        env.auto_tag_dictionary = Some(Box::new(AutoTagDisplayStartup::Ready {
            display: crate::auto_tags::AutoTagDisplaySettings::new(
                AutoTagReadPolicy::from_settings(&env.settings),
                Arc::new(crate::tag_dictionary::TagDictionary::bundled(0)),
                env.settings.auto_tag_name_mode,
            ),
            warning: None,
        }));
        let readers = crate::remote_ipc::SharedReaders::open(&env.settings).unwrap();
        env.install_agent_readers(readers.clone());
        let before = readers.auto_tag_context().unwrap();
        let private_mcp = before.for_mcp(false);
        assert_eq!(private_mcp.policy.ai_visible, Some(false));
        assert_eq!(readers.auto_tag_context().unwrap().policy.ai_visible, None);
        env.settings.auto_tag_threshold_general = 0.7;
        env.settings.auto_tag_name_mode = crate::settings::AutoTagNameMode::English;
        env.tag_view.active = true;
        env.tag_view.query = "draft before preferences OK".into();
        env.apply_auto_tag_display_settings();
        assert!(
            !env.tag_view.active,
            "a settings revision still closes the tag view"
        );
        let after = readers.auto_tag_context().unwrap();
        assert!(!Arc::ptr_eq(&before, &after));
        assert_eq!(after.settings_version, before.settings_version + 1);
        assert_eq!(
            after.policy.thresholds.general,
            f64::from(env.settings.auto_tag_threshold_general)
        );
        assert_eq!(after.name_mode, crate::settings::AutoTagNameMode::English);
        assert_eq!(before.name_mode, crate::settings::AutoTagNameMode::Both);
        assert_eq!(after.policy.ai_visible, None);
    }

    #[test]
    fn idle_auto_tag_display_generation_invalidates_only_changed_keys_once_without_repaint() {
        use crate::ai::{
            auto_tag_job_worker::{self, AutoTagOutcome, AutoTagWorkerConfig},
            caption_job_worker::CaptionTarget,
            tagger::TaggerOutput,
        };
        use std::sync::{
            Arc,
            atomic::{AtomicBool, AtomicUsize, Ordering},
        };
        let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut env = crate::app::setup_app_for_test();
        let data = env.tmp.path().join("fictional-tag-write");
        std::fs::create_dir(&data).unwrap();
        let path = data.join("changed.png");
        image::RgbImage::new(8, 8).save(&path).unwrap();
        let key = crate::tags_db::item_key_for_path(&path);
        let config = AutoTagWorkerConfig {
            model_path: data.join("fictional.onnx"),
            metadata_path: data.join("fictional.json"),
            tags_db_path: data.join("tags.db"),
            rotation_db_path: data.join("rotation.db"),
            raw: crate::raw::RawDecodeContext::new(
                env.raw_develop_executor.clone(),
                Default::default(),
            ),
            book_cover_env: crate::app::book_cover::BookCoverEnv {
                books_root: Some(data.join("books")),
                ..Default::default()
            },
            input_seq: 0,
        };
        let mut tags = crate::tags_db::TagsDb::open_at(&config.tags_db_path).unwrap();
        let run_id = auto_tag_job_worker::next_run_id(tags.connection_mut(), false).unwrap();
        // Observe the allocation's Full before testing the actual keyed save.
        let ctx = egui::Context::default();
        env.service_update_registered_writers(&ctx);
        let repaints = Arc::new(AtomicUsize::new(0));
        let notified = repaints.clone();
        ctx.set_request_repaint_callback(move |_| {
            notified.fetch_add(1, Ordering::SeqCst);
        });
        env.auto_tag_display.seed_for_test(&key);
        env.auto_tag_display.seed_for_test("sibling");
        env.tag_apply_suggestion_key = Some("fictional".into());
        env.tag_view.active = true;
        let run = env.tag_view.run;
        assert_eq!(
            auto_tag_job_worker::process_target(
                &config,
                tags.connection_mut(),
                None,
                &Arc::new(AtomicBool::new(false)),
                &CaptionTarget::Image(path),
                run_id,
                false,
                None,
                &mut |_| Ok(TaggerOutput {
                    ratings: [0.1, 0.2, 0.3, 0.4],
                    tags: vec![]
                }),
            )
            .unwrap(),
            AutoTagOutcome::Created
        );
        assert_eq!(repaints.load(Ordering::SeqCst), 0);
        env.service_update_registered_writers(&ctx);
        assert!(!env.auto_tag_display.contains_for_test(&key));
        assert!(env.auto_tag_display.contains_for_test("sibling"));
        assert!(env.tag_apply_suggestion_key.is_none());
        assert!(env.tag_view.active);
        assert_eq!(env.tag_view.run, run);
        assert_eq!(repaints.load(Ordering::SeqCst), 0);
        env.auto_tag_display.seed_for_test(&key);
        env.tag_apply_suggestion_key = Some("again".into());
        env.sync_auto_tag_display_generation();
        assert!(env.auto_tag_display.contains_for_test(&key));
        assert!(env.tag_apply_suggestion_key.is_some());
        drop(crate::auto_tags::AUTO_TAG_WRITES.begin_quiet(None));
        env.sync_auto_tag_display_generation();
        assert!(!env.auto_tag_display.contains_for_test("sibling"));
        assert!(env.tag_apply_suggestion_key.is_none());
    }

    #[test]
    fn auto_tag_writers_are_registered_for_root_completion_repaints() {
        let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut env = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        env.service_update_registered_writers(&ctx);
        assert!(
            crate::auto_tags::AUTO_TAG_WRITES
                .repaint_context()
                .is_some()
        );
    }

    #[test]
    fn auto_tag_display_store_effects_and_changed_events_preserve_manual_and_sibling_caches() {
        use crate::rename_key_migration::{STORES, StoreMutationEffects};
        let mut env = crate::app::setup_app_for_test();
        env.auto_tag_display.seed_for_test("changed");
        env.auto_tag_display.seed_for_test("sibling");
        env.caption_display.seed_for_test("manual-independent");
        env.tag_apply_suggestion_key = Some("seeded".into());
        env.on_auto_tags_changed("changed");
        assert!(!env.auto_tag_display.contains_for_test("changed"));
        assert!(env.auto_tag_display.contains_for_test("sibling"));
        assert!(env.caption_display.contains_for_test("manual-independent"));
        assert!(env.tag_apply_suggestion_key.is_none());
        for table in ["auto_tag_items", "auto_tag_hidden"] {
            let descriptor = STORES.iter().find(|store| store.table == table).unwrap();
            let mut effects = StoreMutationEffects::default();
            effects.record_rows_changed(descriptor, 0);
            env.apply_auto_tag_store_effects(&effects);
            assert!(env.auto_tag_display.contains_for_test("sibling"));
            effects.record_rows_changed(descriptor, 1);
            let mut combined = StoreMutationEffects::default();
            combined.merge(effects);
            env.apply_auto_tag_store_effects(&combined);
            assert!(
                !env.auto_tag_display.contains_for_test("sibling"),
                "{table}"
            );
            assert!(env.caption_display.contains_for_test("manual-independent"));
            env.auto_tag_display.seed_for_test("sibling");
        }
    }

    #[test]
    fn auto_tag_initial_dictionary_availability_restarts_manual_only_search_and_caches() {
        use crate::tag_dictionary::{DictionaryLoad, TagDictionary};
        use crate::tag_view::{
            PreparedTagViewResult, TagViewEntry, TagViewItemKind, TagViewKindFilter,
            TagViewPending, TagViewResult,
        };
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
            mpsc,
        };

        // Cover both an already queued completion and a worker that finishes
        // after the dictionary becomes available. Neither may adopt old rows.
        for queued in [false, true] {
            let mut env = crate::app::setup_app_for_test();
            let (loaded, result) = mpsc::channel();
            env.auto_tag_dictionary = Some(Box::new(AutoTagDisplayStartup::Loading {
                policy: AutoTagReadPolicy::from_settings(&env.settings),
                name_mode: env.settings.auto_tag_name_mode,
                result,
            }));
            let readers = crate::remote_ipc::SharedReaders::open(&env.settings).unwrap();
            env.install_agent_readers(readers.clone());
            assert!(env.auto_tag_read_context().is_none());
            assert!(readers.auto_tag_context().is_none());

            env.tag_view.active = true;
            env.tag_view.run = 1;
            env.tag_view.has_focus = true;
            env.tag_view.query = "unsubmitted draft".into();
            env.tag_view.last_executed = "manual-only".into();
            env.tag_view.kind_filter = TagViewKindFilter::PdfFile;
            env.tag_view.last_executed_kind_filter = TagViewKindFilter::All;
            let cancel = Arc::new(AtomicBool::new(false));
            let (finished, result) = mpsc::channel();
            env.tag_view_pending = Some(TagViewPending::for_test(cancel.clone(), result));
            let stale_path = env.tmp.path().join("manual-only.jpg");
            let found = TagViewResult {
                query: "manual-only".into(),
                kind_filter: TagViewKindFilter::All,
                summaries: Vec::new(),
                auto_summaries: Vec::new(),
                entries: vec![TagViewEntry {
                    path: stale_path.clone(),
                    kind: TagViewItemKind::Image,
                    mtime: 17,
                    file_size: 23,
                    applied_at_ms: Some(20),
                }],
                truncated: false,
                video_thumb_overrides: Default::default(),
            };
            let prepared = PreparedTagViewResult::prepare(found.clone(), &env.settings);
            if queued {
                let first = PreparedTagViewResult::prepare(found, &env.settings);
                assert!(finished.send(Ok(first)).is_ok());
            }
            env.tag_apply_suggestion_key = Some("manual-only".into());
            let suggestion = env.auto_tag_suggestions.pending_for_test("manual-only", 0);
            env.auto_tag_display.seed_for_test("old-panel");
            env.caption_display.seed_for_test("manual-independent");

            let ctx = egui::Context::default();
            env.poll_auto_tag_display_state(&ctx);
            assert!(env.tag_view.active);
            assert!(env.tag_view_pending.is_some());
            assert!(!cancel.load(Ordering::Relaxed));
            assert!(env.tag_apply_suggestion_key.is_some());
            assert!(env.auto_tag_display.contains_for_test("old-panel"));
            assert!(readers.auto_tag_context().is_none());

            loaded
                .send(DictionaryLoad {
                    dictionary: Arc::new(TagDictionary::bundled(0)),
                    warning: None,
                })
                .unwrap();
            env.poll_auto_tag_display_state(&ctx);
            assert!(cancel.load(Ordering::Relaxed));
            assert!(
                env.tag_view_pending.is_some(),
                "the same submitted query is restarted"
            );
            assert!(env.tag_view.active);
            assert!(env.tag_view.has_focus);
            assert_eq!(env.tag_view.run, 2);
            assert_eq!(env.tag_view.query, "unsubmitted draft");
            assert_eq!(env.tag_view.last_executed, "manual-only");
            assert_eq!(env.tag_view.kind_filter, TagViewKindFilter::PdfFile);
            assert_eq!(
                env.tag_view.last_executed_kind_filter,
                TagViewKindFilter::All
            );
            assert!(finished.send(Ok(prepared)).is_err());
            env.poll_tag_view();
            assert!(env.tag_view.active);
            assert_eq!(env.tag_view.result_count, 0);
            assert!(!env.items.iter().any(|item| matches!(item,
                crate::grid_item::GridItem::Image(path) if path == &stale_path)));
            assert!(env.tag_apply_suggestion_key.is_none());
            assert!(suggestion.send(Ok(Vec::new())).is_err());
            assert!(!env.auto_tag_display.contains_for_test("old-panel"));
            assert!(env.caption_display.contains_for_test("manual-independent"));
            let published = readers.auto_tag_context().unwrap();
            assert_eq!(published.settings_version, 0);
            assert_eq!(published.policy.ai_visible, None);
            env.poll_auto_tag_display_state(&ctx);
            assert_eq!(env.tag_view.run, 2, "availability publishes only once");
            assert!(Arc::ptr_eq(
                &published,
                &readers.auto_tag_context().unwrap()
            ));
        }
    }

    #[test]
    fn auto_tag_initial_dictionary_availability_refreshes_completed_search_but_not_unsubmitted_state()
     {
        use crate::tag_dictionary::{DictionaryLoad, TagDictionary};
        use crate::tag_view::TagViewKindFilter;
        use std::sync::{Arc, mpsc};
        for executed in [false, true] {
            let mut env = crate::app::setup_app_for_test();
            let (loaded, result) = mpsc::channel();
            env.auto_tag_dictionary = Some(Box::new(AutoTagDisplayStartup::Loading {
                policy: AutoTagReadPolicy::from_settings(&env.settings),
                name_mode: env.settings.auto_tag_name_mode,
                result,
            }));
            env.tag_view.active = true;
            env.tag_view.run = if executed { 1 } else { 0 };
            env.items_are_tag_view = executed;
            env.tag_view.query = "unsent draft".into();
            env.tag_view.last_executed = if executed {
                "submitted".into()
            } else {
                String::new()
            };
            env.tag_view.kind_filter = TagViewKindFilter::PdfFile;
            env.tag_view.last_executed_kind_filter = TagViewKindFilter::All;
            env.show_tag_apply = true;
            env.tag_apply_input = "completion draft".into();
            env.facet_tag_search_query = "facet draft".into();
            let selected = env.selected;
            let scroll = env.grid_scroll.clone();
            loaded
                .send(DictionaryLoad {
                    dictionary: Arc::new(
                        TagDictionary::from_json(
                            br#"{"format":1,"vocab":"fixture","entries":{}}"#,
                            None,
                            0,
                        )
                        .unwrap(),
                    ),
                    warning: None,
                })
                .unwrap();
            env.poll_auto_tag_display_state(&egui::Context::default());
            assert!(env.tag_view.active);
            assert_eq!(env.tag_view.query, "unsent draft");
            assert_eq!(env.tag_view.run, if executed { 2 } else { 0 });
            assert_eq!(env.tag_view_pending.is_some(), executed);
            assert_eq!(
                env.tag_view.last_executed,
                if executed { "submitted" } else { "" }
            );
            assert_eq!(env.tag_view.kind_filter, TagViewKindFilter::PdfFile);
            assert_eq!(
                env.tag_view.last_executed_kind_filter,
                TagViewKindFilter::All
            );
            assert_eq!(env.selected, selected);
            assert_eq!(env.grid_scroll, scroll);
            assert!(env.show_tag_apply);
            assert_eq!(env.tag_apply_input, "completion draft");
            assert_eq!(env.facet_tag_search_query, "facet draft");
            assert!(matches!(
                env.auto_tag_dictionary.as_deref(),
                Some(AutoTagDisplayStartup::Ready { .. })
            ));
        }
    }

    #[test]
    fn auto_tag_dictionary_reload_publishes_one_revision_and_uses_the_settings_invalidation_route()
    {
        use crate::auto_tags::AutoTagDisplaySettings;
        use crate::tag_dictionary::{DictionaryLoad, TagDictionary};
        use std::sync::{Arc, mpsc};
        let mut env = crate::app::setup_app_for_test();
        let display = AutoTagDisplaySettings::new(
            AutoTagReadPolicy::from_settings(&env.settings),
            Arc::new(TagDictionary::bundled(0)),
            env.settings.auto_tag_name_mode,
        );
        let (tx, result) = mpsc::channel();
        env.auto_tag_dictionary = Some(Box::new(AutoTagDisplayStartup::Reloading {
            display,
            warning: None,
            result,
        }));
        env.auto_tag_display.seed_for_test("pending-reload");
        env.tag_apply_suggestion_key = Some("seeded".into());
        env.tag_view.active = true;
        env.tag_view.last_executed = "unchanged query".into();
        let ctx = egui::Context::default();
        env.poll_auto_tag_display_state(&ctx);
        assert_eq!(env.auto_tag_read_context().unwrap().settings_version, 0);
        assert!(env.auto_tag_display.contains_for_test("pending-reload"));
        tx.send(DictionaryLoad {
            dictionary: Arc::new(TagDictionary::bundled(1)),
            warning: None,
        })
        .unwrap();
        env.poll_auto_tag_display_state(&ctx);
        assert_eq!(env.auto_tag_read_context().unwrap().settings_version, 1);
        assert!(!env.auto_tag_display.contains_for_test("pending-reload"));
        assert!(env.tag_apply_suggestion_key.is_none());
        assert!(!env.tag_view.active);
        env.poll_auto_tag_display_state(&ctx);
        assert_eq!(env.auto_tag_read_context().unwrap().settings_version, 1);
    }
}
