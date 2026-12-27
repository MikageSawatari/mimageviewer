//! The reconfiguration worker owns place threads; sinks hold immutable routing snapshots.
use crate::{
    file_list_db::FileListDb,
    file_list_places::{self, ListTarget, Place, Places},
    file_list_supervisor::{
        self, Command, ListPlan, PlaceConfig, PlaceControl, PlaceEvent, PlaceSink, Startup,
    },
    index_list_feed::Event,
    metadata_ownership::{MetadataOwnership, contains, overlaps, root_key},
    metadata_reconfiguration::{Configuration, Stores},
    similar_index::{SimilarIndexNotifier, SimilarWatchRegistration},
};
use crossbeam_channel::Sender;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Instant,
};
use uuid::Uuid;
type Registration = (Uuid, PathBuf, SimilarWatchRegistration);
#[derive(Clone)]
struct Route {
    place: Place,
    cancel: Arc<std::sync::atomic::AtomicBool>,
    commands: Sender<Command>,
    notifier: Option<SimilarIndexNotifier>,
    registrations: Vec<Registration>,
}
#[derive(Clone, Default)]
pub(crate) struct Router(Arc<Mutex<Vec<Route>>>);
impl Router {
    pub(crate) fn callback(&self) -> Arc<dyn Fn(Command) + Send + Sync> {
        let this = self.clone();
        Arc::new(move |c| this.request(c))
    }
    pub(crate) fn request(&self, command: Command) {
        let routes = self.0.lock().unwrap().clone();
        for route in routes {
            let selected = match &command {
                Command::Walk(p) | Command::Recheck(p) => overlaps(&route.place.root, &root_key(p)),
                _ => true,
            };
            if !selected {
                continue;
            }
            let c = match &command {
                Command::Walk(p) => Command::Walk(p.clone()),
                Command::Recheck(p) => Command::Recheck(p.clone()),
                Command::Full => Command::Full,
                Command::Stop => Command::Stop,
                Command::Start => Command::Start,
                Command::Pulse => continue,
            };
            if matches!(&command, Command::Stop) {
                route
                    .cancel
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                if let Some(n) = &route.notifier {
                    for (_, _, registration) in &route.registrations {
                        n.revoke_watch(registration);
                    }
                }
            }
            let _ = route.commands.send(c);
        }
    }
}
struct Entry {
    place: Place,
    ids: HashSet<Uuid>,
    control: PlaceControl,
    registrations: Vec<Registration>,
}
pub(crate) struct Owner {
    pub(crate) places: Places,
    entries: Vec<Entry>,
    unavailable: Vec<(Sender<Event>, crate::metadata_ownership::OwnedRange)>,
    router: Router,
    notifier: Option<SimilarIndexNotifier>,
}
fn is_link(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| {
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            m.file_type().is_symlink() || m.file_attributes() & 0x400 != 0
        }
        #[cfg(not(windows))]
        {
            m.file_type().is_symlink()
        }
    })
}
pub(crate) fn plan(config: &Configuration) -> Places {
    let targets = config
        .favorites
        .iter()
        .map(|f| ListTarget {
            favorite_id: f.id,
            path: f.path.clone(),
            wants_list: config
                .ownership
                .favorites
                .get(&f.id)
                .is_some_and(|o| o.effective_metadata),
            wants_similar_watch: f.auto_index_similar,
        })
        .collect::<Vec<_>>();
    file_list_places::plan_places(&targets, &config.excluded, is_link)
}
fn fingerprint(root: &str, config: &Configuration, extensions: &[String]) -> String {
    serde_json::to_string(&(
        root,
        config
            .excluded
            .iter()
            .map(|p| root_key(p))
            .collect::<Vec<_>>(),
        extensions,
        1,
    ))
    .expect("fingerprint")
}
fn unavailable_deliveries(
    config: &Configuration,
    feeds: &HashMap<Uuid, Sender<Event>>,
    ids: &HashSet<Uuid>,
    lists: &[ListPlan],
) -> Vec<(Sender<Event>, crate::metadata_ownership::OwnedRange)> {
    let mut out = vec![];
    for plan in lists {
        let range = crate::metadata_ownership::OwnedRange {
            root: plan.place.root.clone(),
            exclusions: plan.place.excluded_roots.clone(),
        };
        for id in ids {
            if config
                .ownership
                .favorites
                .get(id)
                .and_then(|o| o.owned_range.as_ref())
                .is_some_and(|own| own.contains(&range.root) || range.contains(&own.root))
            {
                if let Some(feed) = feeds.get(id) {
                    out.push((feed.clone(), range.clone()));
                }
            }
        }
    }
    out
}
fn bound_list_place<'a>(places: &'a Places, root: &str) -> Option<&'a Place> {
    places
        .list
        .iter()
        .filter(|p| contains(&p.root, root) && !p.excluded_roots.iter().any(|e| contains(e, root)))
        .max_by_key(|p| p.root.len())
}

impl Owner {
    pub(crate) fn prepare_group_with_source(
        config: &Configuration,
        feeds: HashMap<Uuid, Sender<Event>>,
        stores: &Stores,
        force_walk: bool,
        router: Router,
        selected: Option<&HashSet<Uuid>>,
        source: Option<&rusqlite::Connection>,
    ) -> Result<Self, String> {
        let places = plan(config);
        for (id, feed) in &feeds {
            if selected.is_some_and(|ids| !ids.contains(id)) {
                continue;
            }
            if let Some(owner) = config.ownership.favorites.get(id) {
                if let Some(place) = bound_list_place(&places, &owner.root) {
                    let _ = feed.send(Event::Attached {
                        place: place.path.clone(),
                    });
                }
            }
        }
        let data = stores
            .derived_text_paths
            .path(crate::derived_text::DerivedTextKind::Caption)
            .parent()
            .ok_or("missing data directory")?;
        let db_path = data.join("file_list.db");
        let db = if places.list.is_empty() {
            None
        } else {
            let result = if selected.is_none() {
                FileListDb::open_recovering(&db_path, |message| crate::logger::log(message))
            } else {
                FileListDb::open_at(&db_path).map_err(|e| e.to_string())
            };
            match result {
                Ok(db) => Some(db),
                Err(e) => {
                    crate::logger::log(format!("file_list initialization failed: {e}"));
                    None
                }
            }
        };
        let extensions = crate::indexer_supervisor::fts_scan_extensions();
        let mut owner = Self {
            places: places.clone(),
            entries: vec![],
            unavailable: vec![],
            router,
            notifier: stores.similar.clone(),
        };
        let similar = if stores.similar.is_some() {
            config
                .favorites
                .iter()
                .filter(|f| f.auto_index_similar)
                .map(|f| (f.id, f.path.clone()))
                .collect::<Vec<_>>()
        } else {
            vec![]
        };
        for watch in &places.watches {
            let ids = places
                .targets
                .iter()
                .filter(|t| {
                    contains(&watch.root, &root_key(&t.path))
                        && !watch
                            .excluded_roots
                            .iter()
                            .any(|x| contains(x, &root_key(&t.path)))
                })
                .map(|t| t.favorite_id)
                .collect::<HashSet<_>>();
            if selected.is_some_and(|g| ids.is_disjoint(g)) {
                continue;
            }
            let registrations = similar
                .iter()
                .filter(|(id, _)| ids.contains(id))
                .filter_map(|(id, path)| {
                    stores
                        .similar
                        .as_ref()?
                        .begin_watch(*id, path)
                        .map(|r| (*id, path.clone(), r))
                })
                .collect::<Vec<_>>();
            let lists: Vec<_> = places
                .list
                .iter()
                .filter(|p| {
                    contains(&watch.root, &p.root)
                        && !watch.excluded_roots.iter().any(|x| contains(x, &p.root))
                })
                .map(|p| ListPlan {
                    place: p.clone(),
                    roots: places
                        .walks
                        .iter()
                        .filter(|w| w.place == p.root)
                        .cloned()
                        .collect(),
                    fingerprint: fingerprint(&p.root, config, &extensions),
                })
                .collect();
            let unavailable = unavailable_deliveries(config, &feeds, &ids, &lists);
            let lists = if db.is_some() { lists } else { vec![] };
            let sink = RoutingSink {
                watch: watch.clone(),
                places: places.clone(),
                ownership: config.ownership.clone(),
                feeds: feeds.clone(),
                similar: similar.clone(),
                registrations: registrations.clone(),
                notifier: stores.similar.clone(),
            };
            let gate = stores.gate.clone();
            match file_list_supervisor::spawn(
                db_path.clone(),
                PlaceConfig {
                    watch: watch.clone(),
                    lists,
                    common_excluded: config.excluded.clone(),
                    startup: if config.skip_offline_change_scan && !force_walk {
                        Startup::SkipMatching
                    } else {
                        Startup::Check
                    },
                },
                sink,
                stores.io.clone(),
                move || gate.is_paused() || !gate.is_idle(),
            ) {
                Ok(control) => {
                    if db.is_none() {
                        owner.unavailable.extend(unavailable);
                    }
                    owner.router.0.lock().unwrap().push(Route {
                        place: watch.clone(),
                        cancel: control.cancellation(),
                        commands: control.commands.clone(),
                        notifier: stores.similar.clone(),
                        registrations: registrations.clone(),
                    });
                    owner.entries.push(Entry {
                        place: watch.clone(),
                        ids,
                        control,
                        registrations,
                    });
                }
                Err(e) => {
                    if let Some(n) = &stores.similar {
                        for (_, _, r) in &registrations {
                            n.watch_unavailable(r, e.to_string());
                            n.revoke_watch(r);
                        }
                    }
                    owner.unavailable.extend(unavailable);
                }
            }
        }
        if let Some(db) = db {
            let migration = if let Some(source) = source {
                crate::file_list_migration::migrate_from_connection(
                    &db,
                    source,
                    &places,
                    &config.ownership,
                    &extensions,
                    |root| fingerprint(root, config, &extensions),
                )
            } else {
                stores.meta.database_path().and_then(|path| {
                    crate::file_list_migration::migrate(
                        &db,
                        &path,
                        &places,
                        &config.ownership,
                        &extensions,
                        |root| fingerprint(root, config, &extensions),
                    )
                })
            };
            if let Err(e) = migration {
                crate::logger::log(format!("file list migration failed; walking instead: {e}"));
                for place in &places.list {
                    if let Err(error) = db.clear_walked(&place.path) {
                        crate::logger::log(format!("file list migration invalidation: {error}"));
                    }
                }
                if let Err(error) = db.set_state(crate::file_list_migration::MIGRATED, "1") {
                    crate::logger::log(format!("file list migration marker: {error}"));
                }
            }
        }
        Ok(owner)
    }
    pub(crate) fn request_favorite(&self, id: Uuid) {
        if let Some(notifier) = &self.notifier {
            if let Some((_, _, registration)) = self
                .entries
                .iter()
                .flat_map(|e| &e.registrations)
                .find(|(favorite, _, _)| *favorite == id)
            {
                notifier.request_full(registration);
            }
        }
    }
    pub(crate) fn start(&mut self) {
        for (feed, range) in self.unavailable.drain(..) {
            let _ = feed.send(Event::Initial {
                range: range.clone(),
                walk: false,
                available: false,
            });
        }
        for e in &self.entries {
            let _ = e.control.commands.send(Command::Start);
        }
    }
    pub(crate) fn signal_stop(&self) {
        for e in &self.entries {
            e.control.signal_stop();
            if let Some(n) = &self.notifier {
                for (_, _, r) in &e.registrations {
                    n.revoke_watch(r);
                }
            }
        }
    }
    pub(crate) fn signal_group(&self, group: &HashSet<Uuid>) {
        for e in self.entries.iter().filter(|e| !e.ids.is_disjoint(group)) {
            e.control.signal_stop();
            if let Some(n) = &self.notifier {
                for (_, _, r) in &e.registrations {
                    n.revoke_watch(r);
                }
            }
        }
    }
    pub(crate) fn join_group(&mut self, group: &HashSet<Uuid>, deadline: Instant) -> bool {
        let mut keep = vec![];
        let mut ok = true;
        for e in self.entries.drain(..) {
            if !e.ids.is_disjoint(group) {
                self.router
                    .0
                    .lock()
                    .unwrap()
                    .retain(|r| r.place.root != e.place.root);
                ok &= e.control.join_until(deadline);
            } else {
                keep.push(e);
            }
        }
        self.entries = keep;
        ok
    }
    pub(crate) fn join_until(mut self, deadline: Instant) -> bool {
        self.signal_stop();
        let mut ok = true;
        for e in self.entries.drain(..) {
            self.router
                .0
                .lock()
                .unwrap()
                .retain(|r| r.place.root != e.place.root);
            ok &= e.control.join_until(deadline);
        }
        ok
    }
    pub(crate) fn absorb(&mut self, mut other: Self) {
        self.places = other.places.clone();
        self.entries.append(&mut other.entries);
        self.unavailable.append(&mut other.unavailable);
    }
}
struct RoutingSink {
    watch: Place,
    places: Places,
    ownership: MetadataOwnership,
    feeds: HashMap<Uuid, Sender<Event>>,
    similar: Vec<(Uuid, PathBuf)>,
    registrations: Vec<Registration>,
    notifier: Option<SimilarIndexNotifier>,
}
impl RoutingSink {
    fn broadcast(&self, range: &crate::metadata_ownership::OwnedRange, event: impl Fn() -> Event) {
        for o in self.ownership.favorites.values().filter(|o| {
            o.effective_metadata
                && o.owned_range
                    .as_ref()
                    .is_some_and(|own| own.contains(&range.root) || range.contains(&own.root))
        }) {
            if let Some(f) = self.feeds.get(&o.id) {
                let _ = f.send(event());
            }
        }
    }
}
impl Drop for RoutingSink {
    fn drop(&mut self) {
        // The inbox must close even if the place exits before Start or without a walk.
        let range = crate::metadata_ownership::OwnedRange {
            root: self.watch.root.clone(),
            exclusions: self.watch.excluded_roots.clone(),
        };
        self.broadcast(&range, || Event::Stop);
    }
}
impl PlaceSink for RoutingSink {
    fn event(&mut self, event: PlaceEvent) {
        let directory = matches!(&event, PlaceEvent::FolderChange { .. });
        match event {
            PlaceEvent::WatchReady => {
                if let Some(n) = &self.notifier {
                    for (_, _, r) in &self.registrations {
                        n.watch_ready(r);
                    }
                }
            }
            PlaceEvent::WatchUnavailable(reason) => {
                if let Some(n) = &self.notifier {
                    for (_, _, r) in &self.registrations {
                        n.watch_unavailable(r, reason.clone());
                    }
                }
            }
            PlaceEvent::Change { path, kind } | PlaceEvent::FolderChange { path, kind, .. } => {
                let recipients = file_list_places::route_change(
                    &self.places,
                    &self.ownership,
                    &self.similar,
                    &path,
                    directory,
                );
                for d in recipients.metadata {
                    if let Some(f) = self.feeds.get(&d.favorite_id) {
                        let p = PathBuf::from(d.path);
                        let message = if directory {
                            Event::FolderChange {
                                path: p.clone(),
                                kind,
                                range: crate::metadata_ownership::OwnedRange {
                                    root: root_key(&p),
                                    exclusions: vec![],
                                },
                            }
                        } else {
                            Event::Change { path: p, kind }
                        };
                        let _ = f.send(message);
                    }
                }
                if let Some(n) = &self.notifier {
                    for d in recipients.similar {
                        if let Some((_, _, r)) = self
                            .registrations
                            .iter()
                            .find(|(id, _, _)| *id == d.favorite_id)
                        {
                            n.request_change(r, PathBuf::from(d.path), kind);
                        }
                    }
                }
            }
            PlaceEvent::Initial {
                range,
                walk,
                available,
            } => self.broadcast(&range, || Event::Initial {
                range: range.clone(),
                walk,
                available,
            }),
            PlaceEvent::WalkStarted(range) => {
                self.broadcast(&range, || Event::WalkStarted(range.clone()))
            }
            PlaceEvent::OriginFinished { range, outcome } => {
                self.broadcast(&range, || Event::OriginFinished {
                    range: range.clone(),
                    outcome,
                })
            }
            PlaceEvent::WalkFinished { range, outcome } => {
                self.broadcast(&range, || Event::WalkFinished {
                    range: range.clone(),
                    outcome,
                })
            }
            PlaceEvent::WalkObservation {
                range,
                observations,
                total_scanned,
                diag,
            } => {
                debug_assert_eq!(
                    total_scanned,
                    observations.iter().map(|(_, n, _)| n).sum::<usize>()
                );
                debug_assert!(
                    observations
                        .iter()
                        .all(|(_, _, d)| diag.read_dir_errors >= d.read_dir_errors)
                );
                for o in self.ownership.favorites.values().filter(|o| {
                    o.effective_metadata
                        && o.owned_range.as_ref().is_some_and(|own| {
                            own.contains(&range.root) || range.contains(&own.root)
                        })
                }) {
                    let Some(owned) = &o.owned_range else {
                        continue;
                    };
                    let mut total_scanned = 0;
                    let mut diag = crate::search_walker::ScanDiag::default();
                    for (origin, count, d) in &observations {
                        if owned.contains(&origin.root) || origin.contains(&owned.root) {
                            total_scanned += count;
                            diag.read_dir_errors += d.read_dir_errors;
                            diag.entry_errors += d.entry_errors;
                            diag.file_type_errors += d.file_type_errors;
                            diag.classification_errors += d.classification_errors;
                            diag.metadata_errors += d.metadata_errors;
                            diag.depth_limit_hits += d.depth_limit_hits;
                        }
                    }
                    if let Some(feed) = self.feeds.get(&o.id) {
                        let _ = feed.send(Event::WalkObservation {
                            range: range.clone(),
                            total_scanned,
                            diag,
                        });
                    }
                }
            }
            PlaceEvent::Overflow => {
                let range = crate::metadata_ownership::OwnedRange {
                    root: self.watch.root.clone(),
                    exclusions: self.watch.excluded_roots.clone(),
                };
                self.broadcast(&range, || Event::Overflow);
                if let Some(n) = &self.notifier {
                    for (_, _, r) in &self.registrations {
                        n.request_overflow(r);
                    }
                }
            }
            PlaceEvent::WriteFailed { place, error } => {
                crate::logger::log(format!("file_list write {}: {error}", place.display()))
            }
        }
    }
}

pub(crate) fn cleanup_removed(
    old: &Configuration,
    next: &Configuration,
    stores: &Stores,
) -> Result<(), String> {
    let a = plan(old);
    let b = plan(next);
    let delta = file_list_places::diff_places(&a, &b, false);
    if delta.delete_ranges.is_empty() && delta.clear_walked.is_empty() {
        return Ok(());
    }
    let path = stores
        .derived_text_paths
        .path(crate::derived_text::DerivedTextKind::Caption)
        .parent()
        .ok_or("missing data directory")?
        .join("file_list.db");
    if !path.exists() {
        return Ok(());
    }
    let db = FileListDb::open_at(&path).map_err(|e| e.to_string())?;
    for range in delta.delete_ranges {
        db.delete_range(&range).map_err(|e| e.to_string())?;
    }
    for root in delta.clear_walked {
        db.clear_walked(Path::new(&root))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn item_binding_selects_outer_place_or_independent_link_place_without_changing_owner_root() {
        let outer = PathBuf::from("D:/Photos");
        let inner = outer.join("Link/Inner");
        let targets = [
            ListTarget {
                favorite_id: Uuid::from_u128(1),
                path: outer.clone(),
                wants_list: true,
                wants_similar_watch: false,
            },
            ListTarget {
                favorite_id: Uuid::from_u128(2),
                path: inner.clone(),
                wants_list: true,
                wants_similar_watch: false,
            },
        ];
        for linked in [false, true] {
            let places = file_list_places::plan_places(&targets, &[], |p| {
                linked && root_key(p) == "d:/photos/link"
            });
            assert_eq!(
                bound_list_place(&places, &root_key(&inner)).unwrap().path,
                if linked { inner.clone() } else { outer.clone() }
            );
        }
    }

    #[test]
    fn router_stop_sets_cancellation_before_the_receiver_can_process_the_command() {
        let router = Router::default();
        let (commands, rx) = crossbeam_channel::unbounded();
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        router.0.lock().unwrap().push(Route {
            place: Place {
                path: "D:/Photos".into(),
                root: "d:/photos".into(),
                excluded_roots: vec![],
            },
            cancel: cancel.clone(),
            commands,
            notifier: None,
            registrations: vec![],
        });
        router.request(Command::Stop);
        assert!(cancel.load(std::sync::atomic::Ordering::SeqCst));
        assert!(matches!(rx.try_recv(), Ok(Command::Stop)));
    }
    #[test]
    fn recheck_and_walk_route_only_to_overlapping_place_threads_with_original_path() {
        let router = Router::default();
        let (a, rx_a) = crossbeam_channel::unbounded();
        let (b, rx_b) = crossbeam_channel::unbounded();
        for (path, commands) in [("D:/Photos", a), ("E:/Other", b)] {
            router.0.lock().unwrap().push(Route {
                place: Place {
                    path: path.into(),
                    root: root_key(Path::new(path)),
                    excluded_roots: vec![],
                },
                cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                commands,
                notifier: None,
                registrations: vec![],
            });
        }
        let path = PathBuf::from("D:/Photos/New.JPG");
        router.request(Command::Recheck(path.clone()));
        assert!(matches!(rx_a.try_recv(),Ok(Command::Recheck(p)) if p==path));
        assert!(rx_b.try_recv().is_err());
        router.request(Command::Walk(path.clone()));
        assert!(matches!(rx_a.try_recv(),Ok(Command::Walk(p)) if p==path));
        assert!(rx_b.try_recv().is_err());
    }
    #[test]
    fn place_initial_and_walk_events_do_not_reach_an_independent_inner_place() {
        let favorite = |id, path: &str| crate::settings::FavoriteEntry {
            id: Uuid::from_u128(id),
            name: String::new(),
            path: path.into(),
            cover_auto_crop: Default::default(),
            auto_index_metadata: true,
            auto_index_structure: false,
            auto_index_similar: false,
            auto_index_thumbs: false,
        };
        let config = Configuration::new(
            &[favorite(1, "C:/photos"), favorite(2, "C:/photos/link")],
            vec![],
        );
        let targets = config
            .favorites
            .iter()
            .map(|f| ListTarget {
                favorite_id: f.id,
                path: f.path.clone(),
                wants_list: true,
                wants_similar_watch: false,
            })
            .collect::<Vec<_>>();
        let places =
            file_list_places::plan_places(&targets, &[], |p| root_key(p) == "c:/photos/link");
        let (a, rx_a) = crossbeam_channel::unbounded();
        let (b, rx_b) = crossbeam_channel::unbounded();
        let outer = places
            .list
            .iter()
            .find(|p| p.root == "c:/photos")
            .unwrap()
            .clone();
        let mut sink = RoutingSink {
            watch: outer.clone(),
            places,
            ownership: config.ownership,
            feeds: HashMap::from([(Uuid::from_u128(1), a), (Uuid::from_u128(2), b)]),
            similar: vec![],
            registrations: vec![],
            notifier: None,
        };
        let range = crate::metadata_ownership::OwnedRange {
            root: outer.root,
            exclusions: outer.excluded_roots,
        };
        sink.event(PlaceEvent::Initial {
            range: range.clone(),
            walk: true,
            available: true,
        });
        sink.event(PlaceEvent::WalkStarted(range));
        assert!(matches!(rx_a.try_recv(), Ok(Event::Initial { .. })));
        assert!(matches!(rx_a.try_recv(), Ok(Event::WalkStarted(_))));
        assert!(rx_b.try_recv().is_err());
    }

    #[test]
    fn unavailable_decisions_are_filtered_per_list_place_within_a_shared_watch() {
        let favorite = |id, path: &str| crate::settings::FavoriteEntry {
            id: Uuid::from_u128(id),
            name: String::new(),
            path: path.into(),
            cover_auto_crop: Default::default(),
            auto_index_metadata: true,
            auto_index_structure: false,
            auto_index_similar: false,
            auto_index_thumbs: false,
        };
        let config = Configuration::new(
            &[favorite(1, "C:/photos/a"), favorite(2, "C:/photos/b")],
            vec![],
        );
        let (a, rx_a) = crossbeam_channel::unbounded();
        let (b, rx_b) = crossbeam_channel::unbounded();
        let feeds = HashMap::from([(Uuid::from_u128(1), a), (Uuid::from_u128(2), b)]);
        let lists = ["c:/photos/a", "c:/photos/b"]
            .into_iter()
            .map(|root| ListPlan {
                place: Place {
                    root: root.into(),
                    path: root.into(),
                    excluded_roots: vec![],
                },
                roots: vec![],
                fingerprint: String::new(),
            })
            .collect::<Vec<_>>();
        let deliveries = unavailable_deliveries(
            &config,
            &feeds,
            &HashSet::from([Uuid::from_u128(1), Uuid::from_u128(2)]),
            &lists,
        );
        assert_eq!(deliveries.len(), 2);
        for (feed, range) in deliveries {
            feed.send(Event::Initial {
                range,
                walk: false,
                available: false,
            })
            .unwrap();
        }
        assert!(
            matches!(rx_a.try_recv(),Ok(Event::Initial {range,..}) if range.root=="c:/photos/a")
        );
        assert!(
            matches!(rx_b.try_recv(),Ok(Event::Initial {range,..}) if range.root=="c:/photos/b")
        );
        assert!(rx_a.try_recv().is_err());
        assert!(rx_b.try_recv().is_err());
    }

    #[test]
    fn stopping_a_held_place_with_no_work_stops_its_item_inbox() {
        let id = Uuid::from_u128(1);
        let f = crate::settings::FavoriteEntry {
            id,
            name: String::new(),
            path: "D:/Photos".into(),
            cover_auto_crop: Default::default(),
            auto_index_metadata: true,
            auto_index_structure: false,
            auto_index_similar: false,
            auto_index_thumbs: false,
        };
        let config = Configuration::new(&[f], vec![]);
        let (feed, rx) = crossbeam_channel::unbounded();
        let places = file_list_places::plan_places(
            &[ListTarget {
                favorite_id: id,
                path: "D:/Photos".into(),
                wants_list: true,
                wants_similar_watch: false,
            }],
            &[],
            |_| false,
        );
        let sink = RoutingSink {
            watch: places.watches[0].clone(),
            places,
            ownership: config.ownership,
            feeds: HashMap::from([(id, feed)]),
            similar: vec![],
            registrations: vec![],
            notifier: None,
        };
        crate::file_list_supervisor::tests::stop_held_sink_for_test(sink);
        assert!(matches!(rx.try_recv(), Ok(Event::Stop)));
        assert!(rx.try_recv().is_err());
    }
    include!("file_list_runtime_fixes_tests.rs");
}
