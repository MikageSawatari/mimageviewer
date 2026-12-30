//! App-global connection to the idle worker. No display/viewport ownership.
use super::App;
use crate::idle_prepare::{
    decision::{AppReason, Kind, Policy},
    inventory::InventoryChanges,
    observations::SystemConditions,
    owner::{IdleHold, IdlePrepareOwner, Status},
    review::{PrepareWork, Progress, ProgressReader},
    thumbnails::{SettingsSnapshot, SharedSettings},
};
use std::{collections::BTreeSet, path::PathBuf, sync::Arc};

pub(crate) struct IdlePrepareApp {
    pub(crate) owner: IdlePrepareOwner,
    settings: Option<SharedSettings>,
    inventory: Option<InventoryChanges>,
    progress: Option<ProgressReader>,
    resolved_books_root: Option<PathBuf>,
    pub(crate) remote_hold: Option<IdleHold>,
}
impl Default for IdlePrepareApp {
    fn default() -> Self {
        Self {
            owner: IdlePrepareOwner::new(Policy::default(), &[]),
            settings: None,
            inventory: None,
            progress: None,
            resolved_books_root: None,
            remote_hold: None,
        }
    }
}
impl IdlePrepareApp {
    fn can_start(&self, index_ready: bool) -> bool {
        index_ready && self.owner.status() == Status::NotStarted
    }
    fn start_work(
        &self,
        index_ready: bool,
        work: impl crate::idle_prepare::owner::Work,
        data: PathBuf,
    ) -> bool {
        self.can_start(index_ready) && self.owner.start(work, data).is_ok()
    }
    #[cfg(test)]
    pub(crate) fn status(&self) -> Status {
        self.owner.status()
    }
    pub(crate) fn progress_for(&self, kind: Kind) -> Option<Progress> {
        let mut progress = self.progress.as_ref()?.snapshot(kind)?;
        if self
            .settings
            .as_ref()
            .is_some_and(|s| s.latest().targets_for(kind) != progress.targets.as_slice())
        {
            progress.counts.clear();
        }
        Some(progress)
    }
    pub(crate) fn retry_skipped(&self) {
        self.owner.retry_skipped();
    }
    pub(crate) fn stop(&mut self) {
        self.owner.stop();
        if let Some(inventory) = self.inventory.take() {
            inventory.set_waker(None);
        }
        self.remote_hold.take();
    }
    pub(crate) fn remember_books_root(&mut self, root: PathBuf) {
        self.resolved_books_root = Some(root);
    }

    #[cfg(test)]
    pub(in crate::app) fn seed_settings_for_test(
        &mut self,
        settings: &crate::settings::Settings,
        root: PathBuf,
    ) {
        self.settings = Some(SharedSettings::new(SettingsSnapshot::from_settings(
            settings, &root,
        )));
        self.remember_books_root(root);
    }
    #[cfg(test)]
    pub(in crate::app) fn latest_settings_for_test(&self) -> Arc<SettingsSnapshot> {
        self.settings.as_ref().unwrap().latest()
    }
}

impl App {
    pub(crate) fn idle_list_state(
        &self,
        path: &std::path::Path,
    ) -> crate::idle_prepare::inventory::ListState {
        self.indexer_init.as_ref().map_or(
            crate::idle_prepare::inventory::ListState::Missing,
            |manager| manager.idle_prepare_router().list_state(path),
        )
    }

    fn idle_prepare_policy(&self) -> Policy {
        Policy {
            enabled: self.settings.idle_prepare_enabled,
            in_tray: !self.window_visible,
            allow_in_tray: self.settings.idle_prepare_while_minimized,
            allow_battery: self.settings.idle_prepare_on_battery,
            wait_for_gpu: self.settings.idle_prepare_wait_for_gpu,
            app_reasons: self.idle_prepare.owner.policy().app_reasons,
        }
    }

    pub(crate) fn sync_idle_prepare_settings(&mut self) {
        let started = crate::perf::is_enabled().then(std::time::Instant::now);
        let Some(shared) = self.idle_prepare.settings.as_ref() else {
            return;
        };
        let Some(root) = self.idle_prepare.resolved_books_root.as_ref() else {
            return;
        };
        let snapshot = SettingsSnapshot::from_settings(&self.settings, root);
        let old = shared.latest();
        let policy = self.idle_prepare_policy();
        if *old == snapshot {
            self.idle_prepare
                .owner
                .set_policy(policy, snapshot.enabled_kinds());
        } else {
            let changed = Kind::PRIORITY
                .iter()
                .copied()
                .filter(|kind| {
                    old.books_root != snapshot.books_root
                        || old.targets_for(*kind) != snapshot.targets_for(*kind)
                })
                .collect::<Vec<_>>();
            self.idle_prepare.owner.update_settings(
                policy,
                snapshot.enabled_kinds(),
                &changed,
                || shared.replace(snapshot),
            );
        }
        if let Some(started) = started {
            crate::perf::emit_ms("idle_prepare", "settings", 0, started);
        }
    }

    pub(super) fn start_idle_prepare_after_index_ready(&mut self) {
        // Both sides are compiled in tests; ordinary App tests never start the worker.
        if cfg!(test) {
            return;
        }
        if !self.idle_prepare.can_start(self.indexer_init.is_some()) {
            if self.indexer_init.is_none() {
                crate::logger::log("idle_prepare: index manager unavailable");
            }
            return;
        }
        let Some(manager) = self.indexer_init.as_ref() else {
            crate::logger::log("idle_prepare: index manager unavailable");
            return;
        };
        let Some(root) = self.idle_prepare.resolved_books_root.as_ref() else {
            return;
        };
        let snapshot = SettingsSnapshot::from_settings(&self.settings, root);
        let targets = snapshot.enabled_kinds();
        let settings = SharedSettings::new(snapshot);
        let router = manager.idle_prepare_router();
        let inventory = router.inventory_changes();
        let list_router = router.clone();
        let mut work = PrepareWork::new(
            crate::data_dir::get(),
            crate::catalog::default_cache_dir(),
            settings.clone(),
            inventory.clone(),
            Arc::new(move |p| router.request_body_recheck(p)),
            Arc::new(move |p| list_router.list_state_and_full(p)),
            Box::new(SystemConditions::new(self.activity_gate.clone())),
            manager.io_sem(),
            self.raw_develop_executor.clone(),
            self.ai_runtime_init.clone(),
        );
        work.set_derived_text_epoch(manager.derived_text_epoch());
        work.set_stopping(self.idle_prepare.owner.stopping_flag());
        self.idle_prepare.progress = Some(work.progress());
        self.idle_prepare.settings = Some(settings);
        self.idle_prepare
            .owner
            .set_policy(self.idle_prepare_policy(), targets);
        self.sync_idle_prepare_reasons();
        inventory.set_waker(Some(self.idle_prepare.owner.inventory_waker()));
        self.idle_prepare.inventory = Some(inventory);
        self.idle_prepare
            .start_work(true, work, crate::data_dir::get());
    }

    pub(crate) fn idle_file_activity(&self) -> crate::idle_prepare::owner::IdleActivity {
        self.idle_prepare.owner.activity(AppReason::FileOperation)
    }

    pub(crate) fn sync_idle_prepare_reasons(&mut self) {
        if self.idle_prepare.settings.is_none() {
            return;
        }
        let started = crate::perf::is_enabled().then(std::time::Instant::now);
        let mut clocks = Vec::new();
        let mut reasons = BTreeSet::new();
        if let Some(super::FsCacheEntry::Video { player, .. }) =
            self.fullscreen_idx.and_then(|i| self.fs_cache.get(&i))
        {
            clocks.push(player.idle_prepare_playback_source());
        }
        if self.window_visible && self.slideshow_playing {
            reasons.insert(AppReason::Slideshow);
        }
        if self.window_visible
            && ((self.fullscreen_idx.is_none()
                && self.requested.idle_visible_pending(&self.keep_set))
                || self.fullscreen_idx.is_some_and(|i| {
                    self.requested
                        .idle_visible_pending(&self.still_seek_thumbnail_pages)
                        || self.fs_pending.contains_key(&i)
                        || self
                            .fullscreen_page_layout
                            .page_indices()
                            .any(|page| self.fs_pending.contains_key(&page))
                }))
        {
            reasons.insert(AppReason::VisibleLoading);
        }
        #[cfg(windows)]
        for id in self.other_viewer_context_ids() {
            let _ = self.with_viewer_context_ref(id, |context| {
                context.idle_prepare_reasons(self.window_visible, &mut clocks, &mut reasons)
            });
        }

        let mut policy = self.idle_prepare_policy();
        policy.app_reasons = reasons;
        let targets = self
            .idle_prepare
            .settings
            .as_ref()
            .map_or(&[][..], |s| s.latest().enabled_kinds());
        self.idle_prepare
            .owner
            .publish_app_conditions(policy, targets, clocks);
        if let Some(started) =
            started.filter(|started| started.elapsed() >= std::time::Duration::from_millis(1))
        {
            crate::perf::emit_ms("idle_prepare", "reasons", 0, started);
        }
    }
}

#[cfg(test)]
impl App {
    pub(crate) fn start_blocked_idle_prepare_for_test(
        &mut self,
    ) -> (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>) {
        tests::running(self)
    }
}

#[cfg(test)]
pub(in crate::app) mod tests {
    use super::*;
    use crate::idle_prepare::{
        db::IdlePrepareDb,
        decision::{Failure, Observation, Power},
        owner::{CreateOutcome, Search, Work},
    };
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    const LIMIT: Duration = Duration::from_secs(10);
    struct FixedClock(Instant);
    impl crate::idle_prepare::owner::Clock for FixedClock {
        fn now(&self) -> Instant {
            self.0
        }
    }
    struct FakeWork {
        entered: mpsc::Sender<()>,
        release: mpsc::Receiver<()>,
        done: mpsc::Sender<()>,
        _dir: tempfile::TempDir,
        created: bool,
    }
    impl Work for FakeWork {
        type Candidate = ();
        fn observe(&mut self, _: &Policy, now: Instant) -> Observation {
            Observation {
                idle_until: now,
                power: Power::Ac,
                drive_problem: None,
            }
        }
        fn reset_plan(
            &mut self,
            _: crate::idle_prepare::decision::KindSet,
            _: &mut IdlePrepareDb,
        ) -> Result<(), Failure> {
            Ok(())
        }
        fn discard_checks(&mut self) {}
        fn find_step(&mut self, _: Kind, _: &mut IdlePrepareDb) -> Result<Search<()>, Failure> {
            Ok(if self.created {
                Search::Exhausted
            } else {
                Search::Found(())
            })
        }
        fn create(
            &mut self,
            _: Kind,
            _: (),
            _: &crate::idle_prepare::owner::Admission,
            _: &mut IdlePrepareDb,
        ) -> Result<CreateOutcome, Failure> {
            let _ = self.entered.send(());
            let _ = self.release.recv();
            self.created = true;
            Ok(CreateOutcome::Created)
        }
    }
    impl Drop for FakeWork {
        fn drop(&mut self) {
            let _ = self.done.send(());
        }
    }

    fn fake() -> (
        FakeWork,
        PathBuf,
        mpsc::Receiver<()>,
        mpsc::Sender<()>,
        mpsc::Receiver<()>,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_owned();
        let (entered, entry) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let (done, exit) = mpsc::channel();
        (
            FakeWork {
                entered,
                release: gate,
                done,
                _dir: dir,
                created: false,
            },
            path,
            entry,
            release,
            exit,
        )
    }
    pub(super) fn running(app: &mut App) -> (mpsc::Sender<()>, mpsc::Receiver<()>) {
        running_with_targets(app, &[Kind::Thumbnail])
    }

    fn running_with_targets(
        app: &mut App,
        targets: &[Kind],
    ) -> (mpsc::Sender<()>, mpsc::Receiver<()>) {
        let (work, path, entry, release, exit) = fake();
        app.idle_prepare.owner = IdlePrepareOwner::with_clock(
            Policy {
                enabled: true,
                allow_in_tray: true,
                allow_battery: true,
                ..Policy::default()
            },
            targets,
            Arc::new(FixedClock(Instant::now())),
        );
        assert!(app.idle_prepare.start_work(true, work, path));
        entry.recv_timeout(LIMIT).unwrap();
        (release, exit)
    }

    #[test]
    fn idle_prepare_rotation_reset_is_requested_only_for_changed_keys() {
        use crate::idle_prepare::decision::KindSet;
        let ai = KindSet::one(Kind::AutoTag).union(KindSet::one(Kind::Caption));
        let mut app = crate::app::setup_app_for_test();
        let (release, exit) = running(&mut app);
        assert!(!app.idle_prepare.owner.auto_tag_reset_pending_for_test());
        app.rotation_page_owner_changed(Vec::new());
        assert!(!app.idle_prepare.owner.auto_tag_reset_pending_for_test());
        app.rotation_page_owner_changed(vec!["fiction.png".into()]);
        assert!(app.idle_prepare.owner.review_pending_for_test(ai));
        app.rotation_page_owner_changed(vec!["another-fiction.png".into()]);
        assert!(app.idle_prepare.owner.review_pending_for_test(ai));
        assert!(!app.idle_prepare.owner.reset_pending_for_test());
        app.idle_prepare.stop();
        release.send(()).unwrap();
        exit.recv_timeout(LIMIT).unwrap();
    }

    #[test]
    fn idle_prepare_app_ready_starts_once_and_exit_does_not_join() {
        let mut app = crate::app::setup_app_for_test();
        let (work, path, _, _, _) = fake();
        assert!(!app.idle_prepare.start_work(false, work, path));
        assert_eq!(app.idle_prepare.status(), Status::NotStarted);
        let (release, exit) = running(&mut app);
        let (work, path, _, _, _) = fake();
        assert!(!app.idle_prepare.start_work(true, work, path));
        app.idle_prepare.stop();
        assert!(matches!(
            app.idle_prepare.status(),
            Status::Stopping(Kind::Thumbnail)
        ));
        release.send(()).unwrap();
        exit.recv_timeout(LIMIT).unwrap();
        // Work is gone before the owner reports Stopped, not after.
        app.idle_prepare
            .owner
            .wait_for_status_for_test(|status| *status == Status::Stopped);
    }

    #[test]
    fn idle_prepare_favorite_ui_saves_and_starts_waiting_work() {
        use egui_kittest::kittest::Queryable;
        let mut app = crate::app::setup_app_for_test();
        let root = app.tmp.path().join("fictional-books");
        app.settings.book_root = Some(root.clone());
        let favorite = crate::settings::FavoriteEntry::new(
            "fictional".into(),
            app.tmp.path().join("fictional-images"),
        );
        app.settings.favorites.push(favorite);
        app.settings.idle_prepare_enabled = true;
        app.settings.idle_prepare_while_minimized = true;
        let settings = (*app.settings).clone();
        app.idle_prepare.seed_settings_for_test(&settings, root);
        app.sync_idle_prepare_settings();
        let (work, path, entry, release, exit) = fake();
        assert!(app.idle_prepare.start_work(true, work, path));
        app.idle_prepare.owner.wait_for_status_for_test(|s| {
            matches!(
                s,
                Status::Waiting {
                    reason: crate::idle_prepare::decision::WaitReason::NoTarget,
                    ..
                }
            )
        });
        app.show_favorites_editor = true;
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 614.0))
            .build_ui_state(
                |ui, app: &mut crate::app::AppTestEnvForTest| {
                    app.show_favorites_editor_dialog(&ui.ctx().clone())
                },
                app,
            );
        h.run_steps(3);
        h.get_by_label("サムネイルをオン").scroll_to_me();
        h.run_steps(3);
        let saved = crate::settings::save_generation();
        h.get_by_label("サムネイルをオン").click();
        h.run_steps(3);
        entry.recv_timeout(LIMIT).unwrap();
        assert_eq!(crate::settings::save_generation(), saved + 1);
        assert!(h.state().settings.favorites[0].auto_index_thumbs);
        let saved_db = crate::settings_db::SettingsDb::open(h.state().tmp.path()).unwrap();
        assert!(saved_db.load_into_settings().unwrap().favorites[0].auto_index_thumbs);
        h.state_mut().idle_prepare.stop();
        release.send(()).unwrap();
        exit.recv_timeout(LIMIT).unwrap();
    }

    #[test]
    fn idle_prepare_app_cache_creation_wait_cancel_and_return() {
        let mut app = crate::app::setup_app_for_test();
        let (release, exit) = running(&mut app);
        let hold = app.idle_prepare.owner.hold();
        let (launched, receiver) = mpsc::channel();
        let worker = app
            .spawn_cache_creation_worker(hold, move || {
                launched.send(()).unwrap();
            })
            .unwrap();
        use std::sync::atomic::Ordering;
        assert!(app.cc.worker_active.load(Ordering::Acquire));
        assert!(app.cc.preparing.load(Ordering::Acquire));
        assert!(receiver.try_recv().is_err());
        app.cc.cancel.store(true, Ordering::Release);
        assert!(!app.cc.finished.load(Ordering::Acquire));
        assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 1);
        release.send(()).unwrap();
        worker.join().unwrap();
        assert!(receiver.try_recv().is_err());
        assert!(app.cc.finished.load(Ordering::Acquire));
        assert!(!app.cc.preparing.load(Ordering::Acquire));
        assert!(!app.cc.worker_active.load(Ordering::Acquire));
        assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 0);
        app.idle_prepare.stop();
        exit.recv_timeout(LIMIT).unwrap();
    }

    #[test]
    fn idle_prepare_app_remote_hold_is_carried_and_released() {
        let mut app = crate::app::setup_app_for_test();
        let (release, exit) = running(&mut app);
        let ctx = egui::Context::default();
        let resume = app.begin_local_ai_remote_barrier(&ctx);
        assert!(!app.local_ai_remote_barrier_snapshot().is_quiesced());
        assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 1);
        let _ = app.begin_local_ai_remote_barrier(&ctx);
        assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 1);
        app.release_local_ai_remote_barrier(resume);
        assert!(app.idle_prepare.remote_hold.is_none());
        assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 0);
        let _ = app.begin_local_ai_remote_barrier(&ctx);
        app.idle_prepare.stop();
        assert!(app.idle_prepare.remote_hold.is_none());
        release.send(()).unwrap();
        exit.recv_timeout(LIMIT).unwrap();
    }

    #[test]
    fn idle_prepare_app_settings_snapshot_target_and_quality_changes() {
        let mut app = crate::app::setup_app_for_test();
        let root = app.tmp.path().join("fictional-books");
        app.settings.book_root = Some(root.clone());
        app.settings.favorites.clear();
        app.idle_prepare.remember_books_root(root.clone());
        app.idle_prepare.settings = Some(SharedSettings::new(SettingsSnapshot::from_settings(
            &app.settings,
            &root,
        )));
        let folder = app.tmp.path().join("images");
        std::fs::create_dir_all(&folder).unwrap();
        app.commit_favorite_add(
            "Example".into(),
            folder,
            crate::ui_dialogs::FavoriteAddFlags {
                item_index: false,
                container_index: false,
                thumbs: true,
                similar: false,
            },
        )
        .unwrap();
        assert_eq!(
            app.idle_prepare
                .settings
                .as_ref()
                .unwrap()
                .latest()
                .targets
                .len(),
            1
        );
        let before = app.idle_prepare.settings.as_ref().unwrap().latest();
        let mut edited = (*app.settings).clone();
        edited.thumb_quality = 63;
        app.install_preferences_settings(edited);
        let after = app.idle_prepare.settings.as_ref().unwrap().latest();
        assert_eq!(before.targets, after.targets);
        assert_eq!(after.thumb_quality, 63);
        let mut edited = (*app.settings).clone();
        edited.favorites[0].idle_prepare_range = crate::settings::IdlePrepareRange::Days7;
        app.install_preferences_settings(edited);
        assert_eq!(
            app.idle_prepare.settings.as_ref().unwrap().latest().targets[0].range,
            crate::settings::IdlePrepareRange::Days7
        );
    }
    #[test]
    fn idle_prepare_app_settings_snapshot_enables_each_kind_and_shares_range() {
        let mut app = crate::app::setup_app_for_test();
        let root = app.tmp.path().join("fictional-books");
        let folder = app.tmp.path().join("images");
        let mut favorite = crate::settings::FavoriteEntry::new("Example".into(), folder);
        favorite.idle_prepare_auto_tags = true;
        app.settings.favorites = vec![favorite];
        app.settings.idle_prepare_wait_for_gpu = false;
        app.idle_prepare.remember_books_root(root.clone());
        app.idle_prepare.settings = Some(SharedSettings::new(SettingsSnapshot::from_settings(
            &app.settings,
            &root,
        )));
        app.sync_idle_prepare_settings();
        assert!(!app.idle_prepare.owner.policy().wait_for_gpu);
        let snapshot = app.idle_prepare.settings.as_ref().unwrap().latest();
        assert_eq!(snapshot.enabled_kinds(), &[Kind::AutoTag]);
        app.settings.favorites[0].auto_index_thumbs = true;
        app.sync_idle_prepare_settings();
        let snapshot = app.idle_prepare.settings.as_ref().unwrap().latest();
        assert_eq!(snapshot.enabled_kinds(), &[Kind::Thumbnail, Kind::AutoTag]);
        app.settings.favorites[0].idle_prepare_captions = true;
        app.sync_idle_prepare_settings();
        assert_eq!(
            app.idle_prepare
                .settings
                .as_ref()
                .unwrap()
                .latest()
                .enabled_kinds(),
            Kind::PRIORITY
        );
        app.settings.favorites[0].idle_prepare_range = crate::settings::IdlePrepareRange::Days7;
        app.sync_idle_prepare_settings();
        let snapshot = app.idle_prepare.settings.as_ref().unwrap().latest();
        for &kind in Kind::PRIORITY {
            assert_eq!(
                snapshot.targets_for(kind)[0].range,
                crate::settings::IdlePrepareRange::Days7
            );
        }
        app.settings.favorites[0].idle_prepare_auto_tags = false;
        app.settings.favorites[0].idle_prepare_captions = false;
        app.sync_idle_prepare_settings();
        let snapshot = app.idle_prepare.settings.as_ref().unwrap().latest();
        assert_eq!(snapshot.enabled_kinds(), &[Kind::Thumbnail]);
    }

    #[test]
    fn idle_prepare_caption_settings_publish_only_changed_kind_and_range() {
        use crate::idle_prepare::decision::KindSet;
        for change in ["enable", "disable", "range"] {
            let mut app = crate::app::setup_app_for_test();
            let mut favorite = crate::settings::FavoriteEntry::new(
                "fiction".into(),
                app.tmp.path().join("images"),
            );
            favorite.auto_index_thumbs = true;
            favorite.idle_prepare_auto_tags = true;
            favorite.idle_prepare_captions = change != "enable";
            app.settings.favorites.push(favorite);
            let settings = app.settings.clone();
            let books = app.tmp.path().join("books");
            app.idle_prepare.seed_settings_for_test(&settings, books);
            let before = app.idle_prepare.latest_settings_for_test().enabled_kinds();
            let (release, exit) = running_with_targets(&mut app, before);
            if change == "range" {
                app.settings.favorites[0].idle_prepare_range =
                    crate::settings::IdlePrepareRange::Days7;
            } else {
                app.settings.favorites[0].idle_prepare_captions = change == "enable";
            }
            app.sync_idle_prepare_settings();
            assert!(
                app.idle_prepare
                    .owner
                    .review_pending_for_test(if change == "range" {
                        KindSet::all()
                    } else {
                        KindSet::one(Kind::Caption)
                    })
            );
            assert_eq!(
                app.idle_prepare.latest_settings_for_test().enabled_kinds(),
                if change == "disable" {
                    &[Kind::Thumbnail, Kind::AutoTag][..]
                } else {
                    Kind::PRIORITY
                }
            );
            app.idle_prepare.stop();
            release.send(()).unwrap();
            exit.recv_timeout(LIMIT).unwrap();
        }
    }

    #[test]
    fn idle_prepare_books_root_change_resets_both_kinds() {
        let mut app = crate::app::setup_app_for_test();
        let root = app.tmp.path().join("fictional-books");
        app.settings.book_root = Some(root.clone());
        let mut favorite =
            crate::settings::FavoriteEntry::new("fiction".into(), app.tmp.path().join("images"));
        favorite.auto_index_thumbs = true;
        favorite.idle_prepare_auto_tags = true;
        app.settings.favorites = vec![favorite];
        let settings = (*app.settings).clone();
        app.idle_prepare.seed_settings_for_test(&settings, root);
        let (work, path, entry, release, exit) = fake();
        app.idle_prepare.owner = IdlePrepareOwner::with_clock(
            Policy {
                enabled: true,
                allow_in_tray: true,
                allow_battery: true,
                ..Policy::default()
            },
            &[Kind::Thumbnail, Kind::AutoTag],
            Arc::new(FixedClock(Instant::now())),
        );
        assert!(app.idle_prepare.start_work(true, work, path));
        entry.recv_timeout(LIMIT).unwrap();
        assert!(!app.idle_prepare.owner.reset_pending_for_test());
        let next_root = app.tmp.path().join("other-books");
        app.settings.book_root = Some(next_root.clone());
        app.sync_idle_prepare_settings();
        assert_eq!(
            app.idle_prepare.latest_settings_for_test().books_root,
            next_root
        );
        assert!(app.idle_prepare.owner.reset_pending_for_test());
        app.idle_prepare.stop();
        release.send(()).unwrap();
        exit.recv_timeout(LIMIT).unwrap();
    }

    #[test]
    fn idle_prepare_app_delete_admits_immediately_and_resets_at_worker_end() {
        use crate::cache_maintenance::CacheMaintTask;
        let mut app = crate::app::setup_app_for_test();
        let (release, exit) = running(&mut app);
        let cache = app.tmp.path().join("fictional-catalogs");
        std::fs::create_dir_all(&cache).unwrap();
        let pending = app.spawn_cache_maintenance(CacheMaintTask::DeleteAll, cache);
        // The blocked fake idle unit owns no catalog lease. Deletion must finish
        // while it remains blocked, with no quiet wait or UI result adoption.
        pending.rx.recv_timeout(LIMIT).unwrap();
        assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 0);
        assert!(app.idle_prepare.owner.reset_pending_for_test());
        app.idle_prepare.stop();
        release.send(()).unwrap();
        exit.recv_timeout(LIMIT).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn idle_prepare_app_collects_other_context_loading_and_slideshow() {
        let mut app = crate::app::setup_app_for_test();
        let root = app.tmp.path().join("fictional-books");
        app.idle_prepare.remember_books_root(root.clone());
        app.idle_prepare.settings = Some(SharedSettings::new(SettingsSnapshot::from_settings(
            &app.settings,
            &root,
        )));
        let child = app.build_window_context_for_test(201268, |owner| {
            owner.slideshow_playing = true;
            owner
                .requested
                .begin(
                    0,
                    owner.items_generation,
                    super::super::thumbnail_requests::ThumbnailRequestKind::Normal,
                    None,
                )
                .unwrap();
            owner.requested.set_idle_visible([0]);
            owner.keep_set.insert(0);
        });
        app.sync_idle_prepare_reasons();
        assert!(
            app.idle_prepare
                .owner
                .policy()
                .app_reasons
                .contains(&AppReason::Slideshow)
        );
        assert!(
            app.idle_prepare
                .owner
                .policy()
                .app_reasons
                .contains(&AppReason::VisibleLoading)
        );
        assert!(!app.slideshow_playing);
        assert!(app.keep_set.is_empty());
        app.window_visible = false;
        app.sync_idle_prepare_reasons();
        assert!(app.idle_prepare.owner.policy().app_reasons.is_empty());
        app.with_window_context_for_test(child, |owner| {
            assert!(owner.slideshow_playing);
            owner.slideshow_playing = false;
            owner.requested.clear();
        });
        app.window_visible = true;
        app.sync_idle_prepare_reasons();
        assert!(app.idle_prepare.owner.policy().app_reasons.is_empty());
    }
    #[test]
    fn idle_prepare_app_cache_creation_quiet_launches_once_and_worker_returns_hold() {
        use std::sync::atomic::Ordering;
        let mut app = crate::app::setup_app_for_test();
        let (release, exit) = running(&mut app);
        let hold = app.idle_prepare.owner.hold();
        let probe = app.idle_prepare.owner.hold();
        let (launched, receiver) = mpsc::channel();
        let (finish, finish_rx) = mpsc::channel();
        let worker = app
            .spawn_cache_creation_worker(hold, move || {
                assert!(probe.is_quiet());
                drop(probe);
                launched.send(()).unwrap();
                finish_rx.recv_timeout(LIMIT).unwrap();
            })
            .unwrap();
        assert!(app.cc.worker_active.load(Ordering::Acquire));
        assert!(app.cc.preparing.load(Ordering::Acquire));
        assert!(receiver.try_recv().is_err());
        let duplicate = app.idle_prepare.owner.hold();
        assert!(
            app.spawn_cache_creation_worker(duplicate, || panic!("duplicate cache creator"))
                .is_none()
        );
        release.send(()).unwrap();
        // No App poll or frame: the quiet notification wakes the worker.
        receiver.recv_timeout(LIMIT).unwrap();
        assert!(!app.cc.preparing.load(Ordering::Acquire));
        assert!(!app.cc.finished.load(Ordering::Acquire));
        assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 1);
        finish.send(()).unwrap();
        worker.join().unwrap();
        assert!(app.cc.finished.load(Ordering::Acquire));
        assert!(!app.cc.worker_active.load(Ordering::Acquire));
        assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 0);
        app.idle_prepare.stop();
        exit.recv_timeout(LIMIT).unwrap();
    }

    #[test]
    fn idle_prepare_app_cache_creation_panic_returns_hold_and_finishes() {
        use std::sync::atomic::Ordering;
        let mut app = crate::app::setup_app_for_test();
        let hold = app.idle_prepare.owner.hold();
        let worker = app
            .spawn_cache_creation_worker(hold, || panic!("fictional cache creation failure"))
            .unwrap();
        assert!(worker.join().is_err());
        assert!(app.cc.finished.load(Ordering::Acquire));
        assert!(!app.cc.preparing.load(Ordering::Acquire));
        assert!(!app.cc.counting.load(Ordering::Acquire));
        assert!(!app.cc.worker_active.load(Ordering::Acquire));
        assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 0);
    }

    #[test]
    fn idle_prepare_app_rejected_cache_delete_does_not_leave_hold_or_reset() {
        use crate::cache_maintenance::CacheMaintTask;
        let mut app = crate::app::setup_app_for_test();
        let (release, exit) = running(&mut app);
        let cache = app.tmp.path().join("fictional-catalogs");
        std::fs::create_dir_all(&cache).unwrap();
        let access = crate::catalog::CatalogAccess::for_cache_dir(&cache);
        let deletion = access
            .begin_delete(crate::catalog::CatalogDeleteOperation::All)
            .unwrap();
        let pending = app.spawn_cache_maintenance(CacheMaintTask::DeleteAll, cache);
        assert!(matches!(
            pending.rx.recv_timeout(LIMIT).unwrap(),
            crate::cache_maintenance::CacheMaintResult::Error(_)
        ));
        assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 0);
        assert!(!app.idle_prepare.owner.reset_pending_for_test());
        drop(deletion);
        app.idle_prepare.stop();
        release.send(()).unwrap();
        exit.recv_timeout(LIMIT).unwrap();
    }

    #[test]
    fn idle_prepare_app_ai_worker_terminal_releases_reason_before_remote_adoption() {
        use crate::idle_prepare::decision::WaitReason;
        let mut app = crate::app::setup_app_for_test();
        let (release, exit) = running(&mut app);
        let retained = Arc::new(app.local_ai_activity_lease());
        let worker = retained.worker_execution();
        release.send(()).unwrap();
        app.idle_prepare.owner.wait_for_status_for_test(|status| {
            matches!(
                status,
                Status::Waiting {
                    reason: WaitReason::App(AppReason::LocalAi),
                    ..
                }
            )
        });
        drop(worker);
        assert_eq!(
            app.local_ai_activity
                .load(std::sync::atomic::Ordering::Acquire),
            1
        );
        app.idle_prepare.owner.wait_for_status_for_test(|status| {
            matches!(
                status,
                Status::Waiting {
                    reason: WaitReason::NoRemaining,
                    ..
                }
            )
        });
        drop(retained);
        app.idle_prepare.stop();
        exit.recv_timeout(LIMIT).unwrap();
    }

    #[test]
    fn idle_prepare_app_remote_acquire_abort_returns_hold_without_waiting_for_idle_unit() {
        use crate::remote_ipc::session::{RemoteControlPhase, SessionHandle};
        let mut app = crate::app::setup_app_for_test();
        let writer = app.book_resume_writer.as_ref().unwrap();
        let cutoff = writer.watermarks().admitted;
        writer
            .read_position_after("fictional-startup", cutoff)
            .recv_timeout(LIMIT)
            .unwrap()
            .status
            .unwrap();
        let (release, exit) = running(&mut app);
        let ctx = egui::Context::default();
        let session = SessionHandle::new();
        app.set_remote_session_handle(session.clone());
        session.acquire(mimageviewer_ipc::SessionAcquireRequest {
            client_id: "fictional-remote".into(),
            peer: mimageviewer_ipc::SessionPeerInfo {
                connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
                device_name: None,
            },
        });
        app.poll_remote_session(&ctx);
        assert_eq!(
            session.snapshot().phase,
            RemoteControlPhase::AcquiringRemote
        );
        assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 1);
        assert!(session.abort_acquire_barrier(session.snapshot().generation));
        app.poll_remote_session(&ctx);
        assert_eq!(session.snapshot().phase, RemoteControlPhase::Local);
        assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 0);
        app.idle_prepare.stop();
        release.send(()).unwrap();
        exit.recv_timeout(LIMIT).unwrap();
    }
}
