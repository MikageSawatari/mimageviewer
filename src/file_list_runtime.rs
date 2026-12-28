//! The reconfiguration worker owns place threads; sinks hold immutable routing snapshots.
use crate::{
    file_list_db::FileListDb,
    file_list_places::{self, ListTarget, Place, Places},
    file_list_supervisor::{
        self, Command, ListPlan, PlaceConfig, PlaceControl, PlaceEvent, PlaceSink, Startup,
    },
    index_list_feed::Event,
    metadata_ownership::{MetadataOwnership, contains, root_key},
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
pub(crate) struct Router(
    Arc<Mutex<Vec<Route>>>,
    #[cfg(test)] Arc<Mutex<HashMap<String, usize>>>,
);
impl Router {
    #[cfg(test)]
    pub(crate) fn reconfigure_count_for_test(&self, root: &str) -> usize {
        self.1.lock().unwrap().get(root).copied().unwrap_or(0)
    }
    #[cfg(test)]
    pub(crate) fn workers_for_test(&self) -> HashMap<String, Arc<std::sync::atomic::AtomicBool>> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .map(|r| (r.place.root.clone(), r.cancel.clone()))
            .collect()
    }
    pub(crate) fn callback(&self) -> Arc<dyn Fn(Command) + Send + Sync> {
        let this = self.clone();
        Arc::new(move |c| this.request(c))
    }
    pub(crate) fn request(&self, command: Command) {
        let routes = self.0.lock().unwrap().clone();
        for route in routes {
            let selected = match &command {
                Command::Walk(p) | Command::Recheck(p) => {
                    contains(&route.place.root, &root_key(p))
                        && !route
                            .place
                            .excluded_roots
                            .iter()
                            .any(|e| contains(e, &root_key(p)))
                }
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
                Command::Start(hints) => Command::Start(hints.clone()),
                Command::Pulse | Command::Reconfigure(_) => continue,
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
    lists: Vec<ListPlan>,
}
/// Build the immutable inventory assigned to one monitor without I/O.
fn watch_plan(
    places: &Places,
    watch: &Place,
    config: &Configuration,
    extensions: &[String],
) -> (HashSet<Uuid>, Vec<ListPlan>) {
    let belongs = |key: &str| {
        contains(&watch.root, key) && !watch.excluded_roots.iter().any(|e| contains(e, key))
    };
    let ids = places
        .targets
        .iter()
        .filter(|t| belongs(&root_key(&t.path)))
        .map(|t| t.favorite_id)
        .collect();
    let lists = places
        .list
        .iter()
        .filter(|p| belongs(&p.root))
        .map(|p| ListPlan {
            place: p.clone(),
            roots: places
                .walks
                .iter()
                .filter(|r| r.place == p.root)
                .cloned()
                .collect(),
            fingerprint: fingerprint(&p.root, config, extensions),
        })
        .collect();
    (ids, lists)
}
fn empty_targets(places: &Places) -> HashSet<(Uuid, String)> {
    places
        .targets
        .iter()
        .filter(|t| {
            places
                .common_excluded
                .iter()
                .any(|e| contains(e, &root_key(&t.path)))
        })
        .map(|t| {
            (
                t.favorite_id,
                crate::search_index_db::normalize_path(&t.path),
            )
        })
        .collect()
}
pub(crate) struct Owner {
    pub(crate) places: Places,
    entries: Vec<Entry>,
    unavailable: Vec<(Sender<Event>, crate::metadata_ownership::OwnedRange)>,
    router: Router,
    notifier: Option<SimilarIndexNotifier>,
    empty: Vec<Registration>,
    empty_initial: Vec<(Sender<Event>, crate::metadata_ownership::OwnedRange)>,
    handoffs: Vec<(String, String)>,
    #[cfg(test)]
    extension_override: Option<Vec<String>>,
}
#[cfg(test)]
fn link_boundaries() -> &'static Mutex<HashSet<String>> {
    static PATHS: std::sync::OnceLock<Mutex<HashSet<String>>> = std::sync::OnceLock::new();
    PATHS.get_or_init(Default::default)
}
#[cfg(test)]
pub(crate) fn set_link_boundary_for_test(path: &Path, linked: bool) {
    let mut paths = link_boundaries().lock().unwrap();
    if linked {
        paths.insert(root_key(path));
    } else {
        paths.remove(&root_key(path));
    }
}
fn is_link(path: &Path) -> bool {
    #[cfg(test)]
    if link_boundaries().lock().unwrap().contains(&root_key(path)) {
        return true;
    }
    std::fs::symlink_metadata(path).map_or(true, |m| {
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
pub(crate) fn migration_needed(stores: &Stores) -> bool {
    let Some(data) = stores
        .derived_text_paths
        .path(crate::derived_text::DerivedTextKind::Caption)
        .parent()
    else {
        return true;
    };
    match FileListDb::open_recovering(&data.join("file_list.db"), |m| crate::logger::log(m)) {
        Ok(db) => db
            .state(crate::file_list_migration::MIGRATED)
            .map_or(true, |v| v.is_none()),
        Err(e) => {
            crate::logger::log(format!("file list migration preflight: {e}"));
            true
        }
    }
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
fn extensions_for_places(places: &Places, load: impl FnOnce() -> Vec<String>) -> Vec<String> {
    if places.list.is_empty() {
        Vec::new()
    } else {
        load()
    }
}
fn fingerprint(root: &str, config: &Configuration, extensions: &[String]) -> String {
    let mut excluded = config
        .excluded
        .iter()
        .map(|p| root_key(p))
        .collect::<Vec<_>>();
    excluded.sort();
    excluded.dedup();
    let mut extensions = extensions
        .iter()
        .map(|s| s.trim().trim_start_matches('.').to_lowercase())
        .collect::<Vec<_>>();
    extensions.sort();
    extensions.dedup();
    serde_json::to_string(&(root, excluded, extensions, 1)).expect("fingerprint")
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
                .is_some_and(|own| crate::index_list_compare::intersection(own, &range).is_some())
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
    #[cfg(test)]
    pub(crate) fn prepare_group_with_source(
        config: &Configuration,
        feeds: HashMap<Uuid, Sender<Event>>,
        stores: &Stores,
        force_walk: bool,
        router: Router,
        selected: Option<&HashSet<Uuid>>,
        source: Option<&rusqlite::Connection>,
    ) -> Result<Self, String> {
        if selected.is_none() && !plan(config).list.is_empty() {
            let _ = migration_needed(stores);
        }
        Self::prepare_group(
            config, feeds, stores, force_walk, router, selected, source, false,
        )
    }
    #[cfg(test)]
    pub(crate) fn prepare_group(
        config: &Configuration,
        feeds: HashMap<Uuid, Sender<Event>>,
        stores: &Stores,
        force_walk: bool,
        router: Router,
        selected: Option<&HashSet<Uuid>>,
        source: Option<&rusqlite::Connection>,
        source_failed: bool,
    ) -> Result<Self, String> {
        Self::prepare_planned(
            config,
            feeds,
            stores,
            force_walk,
            router,
            selected,
            source,
            source_failed,
            plan(config),
        )
    }
    pub(crate) fn prepare_planned(
        config: &Configuration,
        feeds: HashMap<Uuid, Sender<Event>>,
        stores: &Stores,
        force_walk: bool,
        router: Router,
        selected: Option<&HashSet<Uuid>>,
        source: Option<&rusqlite::Connection>,
        source_failed: bool,
        places: Places,
    ) -> Result<Self, String> {
        Self::prepare_missing(
            config,
            feeds,
            stores,
            force_walk,
            router,
            selected,
            source,
            source_failed,
            &HashSet::new(),
            &HashSet::new(),
            places,
        )
    }
    fn prepare_missing(
        config: &Configuration,
        feeds: HashMap<Uuid, Sender<Event>>,
        stores: &Stores,
        force_walk: bool,
        router: Router,
        selected: Option<&HashSet<Uuid>>,
        source: Option<&rusqlite::Connection>,
        source_failed: bool,
        existing: &HashSet<String>,
        existing_empty: &HashSet<Uuid>,
        places: Places,
    ) -> Result<Self, String> {
        for (id, feed) in &feeds {
            if selected.is_some_and(|ids| !ids.contains(id))
                || places.watches.iter().any(|w| {
                    existing.contains(&w.root)
                        && contains(&w.root, &config.ownership.favorites[id].root)
                        && !w
                            .excluded_roots
                            .iter()
                            .any(|e| contains(e, &config.ownership.favorites[id].root))
                })
            {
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
        let needs_inventory = places.list.iter().any(|p| {
            places.watches.iter().any(|w| {
                !existing.contains(&w.root)
                    && contains(&w.root, &p.root)
                    && !w.excluded_roots.iter().any(|e| contains(e, &p.root))
            })
        });
        let db = if !needs_inventory {
            None
        } else {
            let result = FileListDb::open_at(&db_path).map_err(|e| e.to_string());
            match result {
                Ok(db) => Some(db),
                Err(e) => {
                    crate::logger::log(format!("file_list initialization failed: {e}"));
                    None
                }
            }
        };
        let extensions = if needs_inventory {
            extensions_for_places(&places, crate::indexer_supervisor::fts_scan_extensions)
        } else {
            vec![]
        };
        let mut owner = Self {
            places: places.clone(),
            entries: vec![],
            unavailable: vec![],
            router,
            notifier: stores.similar.clone(),
            empty: vec![],
            empty_initial: vec![],
            handoffs: vec![],
            #[cfg(test)]
            extension_override: None,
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
        for watch in places
            .watches
            .iter()
            .filter(|w| !existing.contains(&w.root))
        {
            let (ids, lists) = watch_plan(&places, watch, config, &extensions);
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
                added: vec![],
            };
            let gate = stores.gate.clone();
            match file_list_supervisor::spawn(
                db_path.clone(),
                PlaceConfig {
                    watch: watch.clone(),
                    lists: lists.clone(),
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
                        lists,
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
        for target in places
            .targets
            .iter()
            .filter(|t| !existing_empty.contains(&t.favorite_id))
        {
            if selected.is_some_and(|ids| !ids.contains(&target.favorite_id)) {
                continue;
            }
            if owner
                .entries
                .iter()
                .any(|e| e.ids.contains(&target.favorite_id))
            {
                continue;
            }
            if !config
                .excluded
                .iter()
                .any(|p| contains(&root_key(p), &root_key(&target.path)))
            {
                continue;
            }
            if let Some(n) = &stores.similar {
                if target.wants_similar_watch {
                    if let Some(r) = n.begin_watch(target.favorite_id, &target.path) {
                        n.watch_ready(&r);
                        owner
                            .empty
                            .push((target.favorite_id, target.path.clone(), r));
                    }
                }
            }
            if let Some(own) = config
                .ownership
                .favorites
                .get(&target.favorite_id)
                .and_then(|o| o.owned_range.clone())
            {
                if let Some(feed) = feeds.get(&target.favorite_id) {
                    owner.empty_initial.push((feed.clone(), own));
                }
            }
        }
        if let Some(db) = db {
            let migration = if source_failed {
                db.set_state(crate::file_list_migration::MIGRATED, "1")
                    .and_then(|_| Err(rusqlite::Error::InvalidQuery))
            } else if let Some(source) = source {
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
            match migration {
                Ok(result) => {
                    crate::logger::log(format!(
                        "file list migration copied {} rows",
                        result.copied
                    ));
                    owner.handoffs = result.handoffs;
                }
                Err(e) => {
                    crate::logger::log(format!("file list migration failed; walking instead: {e}"));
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
                .chain(self.empty.iter())
                .find(|(favorite, _, _)| *favorite == id)
            {
                notifier.request_full(registration);
            }
        }
    }
    pub(crate) fn start(&mut self) {
        for (feed, range) in self.empty_initial.drain(..) {
            let _ = feed.send(Event::Initial {
                range,
                walk: false,
                available: true,
            });
        }
        for (feed, range) in self.unavailable.drain(..) {
            let _ = feed.send(Event::Initial {
                range: range.clone(),
                walk: false,
                available: false,
            });
        }
        for e in &self.entries {
            let _ = e.control.commands.send(Command::Start(
                self.handoffs
                    .iter()
                    .filter(|(root, _)| {
                        contains(&e.place.root, root)
                            && !e.place.excluded_roots.iter().any(|x| contains(x, root))
                    })
                    .cloned()
                    .collect(),
            ));
        }
        self.handoffs.clear();
    }
    pub(crate) fn signal_stop(&self) {
        if let Some(n) = &self.notifier {
            for (_, _, r) in &self.empty {
                n.revoke_watch(r);
            }
        }
        for e in &self.entries {
            e.control.signal_stop();
            if let Some(n) = &self.notifier {
                for (_, _, r) in &e.registrations {
                    n.revoke_watch(r);
                }
            }
        }
    }
    /// Only disappearing watch roots end their OS watch lifecycle.
    pub(crate) fn stop_removed(&mut self, next_places: &Places) {
        let (keep, stopped): (Vec<_>, Vec<_>) = self.entries.drain(..).partition(|entry| {
            next_places
                .watches
                .iter()
                .any(|w| w.root == entry.place.root)
        });
        self.entries = keep;
        for entry in &stopped {
            entry.control.signal_stop();
            if let Some(n) = &self.notifier {
                for (_, _, r) in &entry.registrations {
                    n.revoke_watch(r);
                }
            }
        }
        for entry in stopped {
            self.router
                .0
                .lock()
                .unwrap()
                .retain(|r| r.place.root != entry.place.root);
            entry.control.join();
        }
    }
    /// Called after replacement item inboxes exist. Each retained worker swaps
    /// its own plan and is the only writer deleting rows beneath its watch.
    pub(crate) fn reconfigure(
        &mut self,
        config: &Configuration,
        places: Places,
        feeds: HashMap<Uuid, Sender<Event>>,
        stores: &Stores,
        group: &HashSet<Uuid>,
        should_stop: impl Fn() -> bool,
        shutdown: &crossbeam_channel::Receiver<()>,
        on_sent: impl FnOnce(),
    ) -> bool {
        let delta = file_list_places::diff_places(&self.places, &places, false);
        if self.places.list.is_empty() && !places.list.is_empty() && migration_needed(stores) {
            // The first live inventory is built by Full, not a legacy copy.
            // Reserve the one-time migration attempt before workers can finish
            // that inventory, so a later startup cannot overwrite it with old rows.
            let path = stores
                .derived_text_paths
                .path(crate::derived_text::DerivedTextKind::Caption)
                .parent()
                .expect("data directory")
                .join("file_list.db");
            if let Err(error) = FileListDb::open_at(&path)
                .and_then(|db| db.set_state(crate::file_list_migration::MIGRATED, "1"))
            {
                crate::logger::log(format!("file list live initialization marker: {error}"));
            }
        }
        let extensions =
            extensions_for_places(&places, crate::indexer_supervisor::fts_scan_extensions);
        #[cfg(test)]
        let extensions = self.extension_override.clone().unwrap_or(extensions);
        let similar: Vec<_> = config
            .favorites
            .iter()
            .filter(|f| f.auto_index_similar)
            .map(|f| (f.id, f.path.clone()))
            .collect();
        let mut replies = Vec::new();
        let mut send_failed = false;
        for entry in &mut self.entries {
            let watch = places
                .watches
                .iter()
                .find(|w| w.root == entry.place.root)
                .expect("removed watches joined before reconfiguration")
                .clone();
            let (ids, lists) = watch_plan(&places, &watch, config, &extensions);
            let unchanged = entry.place == watch
                && entry.ids == ids
                && ids.is_disjoint(group)
                && entry.lists.len() == lists.len()
                && entry.lists.iter().zip(&lists).all(|(a, b)| {
                    a.place == b.place && a.roots == b.roots && a.fingerprint == b.fingerprint
                })
                && self.places.common_excluded == places.common_excluded;
            if unchanged {
                continue;
            }
            let mut added = vec![];
            let mut registrations = vec![];
            for (id, path) in similar.iter().filter(|(id, _)| ids.contains(id)) {
                if let Some(r) = entry.registrations.iter().find(|(old, p, _)| {
                    old == id
                        && crate::search_index_db::normalize_path(p)
                            == crate::search_index_db::normalize_path(path)
                }) {
                    registrations.push(r.clone());
                } else if let Some(r) = self
                    .notifier
                    .as_ref()
                    .and_then(|n| n.begin_watch(*id, path))
                {
                    let r = (*id, path.clone(), r);
                    added.push(r.clone());
                    registrations.push(r);
                }
            }
            if let Some(n) = &self.notifier {
                for (id, path, r) in &entry.registrations {
                    if !registrations.iter().any(|(i, p, _)| {
                        i == id
                            && crate::search_index_db::normalize_path(p)
                                == crate::search_index_db::normalize_path(path)
                    }) {
                        n.revoke_watch(r);
                    }
                }
            }
            for id in &ids {
                if let (Some(feed), Some(own)) = (feeds.get(id), config.ownership.favorites.get(id))
                {
                    if let Some(p) = bound_list_place(&places, &own.root) {
                        let _ = feed.send(Event::Attached {
                            place: p.path.clone(),
                        });
                    }
                }
            }
            let owned =
                |key: &str| cleanup_watch(&self.places, key) == Some(entry.place.root.as_str());
            let delete_ranges = delta
                .delete_ranges
                .iter()
                .filter(|r| owned(&r.root))
                .cloned()
                .collect();
            let clear_walked = delta
                .clear_walked
                .iter()
                .filter(|r| owned(r))
                .cloned()
                .collect();
            let walks = delta
                .walks
                .iter()
                .filter(|r| {
                    contains(&watch.root, &r.place)
                        && !watch.excluded_roots.iter().any(|e| contains(e, &r.place))
                })
                .cloned()
                .collect();
            let sink = RoutingSink {
                watch: watch.clone(),
                places: places.clone(),
                ownership: config.ownership.clone(),
                feeds: feeds.clone(),
                similar: similar.clone(),
                registrations: registrations.clone(),
                notifier: self.notifier.clone(),
                added,
            };
            #[cfg(test)]
            {
                *self
                    .router
                    .1
                    .lock()
                    .unwrap()
                    .entry(watch.root.clone())
                    .or_default() += 1;
            }
            let (reply, response) = crossbeam_channel::bounded(1);
            let sent = entry
                .control
                .commands
                .send(Command::Reconfigure(Box::new(
                    file_list_supervisor::Reconfiguration {
                        config: PlaceConfig {
                            watch: watch.clone(),
                            lists: lists.clone(),
                            common_excluded: config.excluded.clone(),
                            startup: Startup::SkipMatching,
                        },
                        sink: Box::new(sink),
                        delete_ranges,
                        clear_walked,
                        walks,
                        reply,
                    },
                )))
                .is_ok();
            if sent {
                replies.push(response);
            } else {
                send_failed = true;
            }
            if let Some(route) = self
                .router
                .0
                .lock()
                .unwrap()
                .iter_mut()
                .find(|r| r.place.root == watch.root)
            {
                route.place = watch.clone();
                route.registrations = registrations.clone();
            }
            entry.place = watch;
            entry.ids = ids;
            entry.registrations = registrations;
            entry.lists = lists;
        }
        on_sent();
        let mut reply_failed = send_failed;
        for reply in replies {
            crossbeam_channel::select_biased! {
                recv(shutdown) -> _ => return false,
                recv(reply) -> result => { if result.is_err() { reply_failed = true; } }
            }
        }
        if should_stop() {
            return false;
        }
        if reply_failed {
            crate::logger::log("file list reconfiguration worker ended without acknowledgement");
        }
        // Excluded registrations have no watch worker, but retain exactly the
        // same lifecycle identity while their key remains configured.
        let empty_target = |id: &Uuid, path: &Path| {
            places.targets.iter().any(|t| {
                t.favorite_id == *id
                    && crate::search_index_db::normalize_path(&t.path)
                        == crate::search_index_db::normalize_path(path)
                    && t.wants_similar_watch
                    && places
                        .common_excluded
                        .iter()
                        .any(|e| contains(e, &root_key(path)))
            })
        };
        self.empty.retain(|(id, path, r)| {
            if empty_target(id, path) {
                true
            } else {
                if let Some(n) = &self.notifier {
                    n.revoke_watch(r);
                }
                false
            }
        });
        let existing: HashSet<_> = self.entries.iter().map(|e| e.place.root.clone()).collect();
        let old_empty = empty_targets(&self.places);
        let next_empty = empty_targets(&places);
        let existing_empty: HashSet<_> = old_empty
            .intersection(&next_empty)
            .map(|(id, _)| *id)
            .collect();
        // A newly enabled similar registration in an already excluded target
        // has no worker to announce readiness.
        if let Some(n) = &self.notifier {
            for target in places
                .targets
                .iter()
                .filter(|t| t.wants_similar_watch && existing_empty.contains(&t.favorite_id))
            {
                if !self
                    .empty
                    .iter()
                    .any(|(id, _, _)| *id == target.favorite_id)
                {
                    if let Some(r) = n.begin_watch(target.favorite_id, &target.path) {
                        n.watch_ready(&r);
                        self.empty
                            .push((target.favorite_id, target.path.clone(), r));
                    }
                }
            }
        }
        match Self::prepare_missing(
            config,
            feeds.clone(),
            stores,
            true,
            self.router.clone(),
            None,
            None,
            false,
            &existing,
            &existing_empty,
            places.clone(),
        ) {
            Ok(mut new) => {
                new.start();
                self.absorb(new);
            }
            Err(error) => crate::logger::log(format!("file list reconfiguration failed: {error}")),
        }
        for target in &places.targets {
            if group.contains(&target.favorite_id) && existing_empty.contains(&target.favorite_id) {
                if let (Some(feed), Some(range)) = (
                    feeds.get(&target.favorite_id),
                    config
                        .ownership
                        .favorites
                        .get(&target.favorite_id)
                        .and_then(|o| o.owned_range.clone()),
                ) {
                    let _ = feed.send(Event::Initial {
                        range,
                        walk: false,
                        available: true,
                    });
                }
            }
        }
        self.places = places;
        true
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
        self.empty.append(&mut other.empty);
        self.empty_initial.append(&mut other.empty_initial);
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
    added: Vec<Registration>,
}
impl RoutingSink {
    fn broadcast(&self, range: &crate::metadata_ownership::OwnedRange, event: impl Fn() -> Event) {
        for o in self.ownership.favorites.values().filter(|o| {
            o.effective_metadata
                && o.owned_range.as_ref().is_some_and(|own| {
                    crate::index_list_compare::intersection(own, range).is_some()
                })
        }) {
            if let Some(f) = self.feeds.get(&o.id) {
                let _ = f.send(event());
            }
        }
    }
}
impl PlaceSink for RoutingSink {
    fn stopped(&mut self) {
        let range = crate::metadata_ownership::OwnedRange {
            root: self.watch.root.clone(),
            exclusions: self.watch.excluded_roots.clone(),
        };
        self.broadcast(&range, || Event::Stop);
    }
    fn watch_status(&mut self, status: Result<(), String>) {
        if let Some(n) = &self.notifier {
            for (_, _, r) in self.added.drain(..) {
                match &status {
                    Ok(()) => n.watch_ready(&r),
                    Err(reason) => n.watch_unavailable(&r, reason.clone()),
                }
            }
        }
    }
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
            PlaceEvent::Change {
                path,
                kind,
                from_watch,
            }
            | PlaceEvent::FolderChange {
                path,
                kind,
                from_watch,
                ..
            } => {
                let recipients = file_list_places::route_change(
                    &self.places,
                    &self.ownership,
                    &self.similar,
                    &path,
                    directory,
                );
                // The recursive watch also sees into an inner place it does not own;
                // that place reports its own contents.
                let foreign = self
                    .watch
                    .excluded_roots
                    .iter()
                    .any(|x| *x != root_key(&path) && contains(x, &root_key(&path)));
                for d in recipients.metadata.into_iter().filter(|_| !foreign) {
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
                    for d in recipients.similar.into_iter().filter(|_| from_watch) {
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
            PlaceEvent::RangeFinished { range, origins } => {
                for owner in self
                    .ownership
                    .favorites
                    .values()
                    .filter(|o| o.effective_metadata)
                {
                    let Some(own) = &owner.owned_range else {
                        continue;
                    };
                    if crate::index_list_compare::intersection(own, &range).is_none() {
                        continue;
                    }
                    let relevant: Vec<_> = origins
                        .iter()
                        .filter(|o| {
                            crate::index_list_compare::intersection(own, &o.range).is_some()
                        })
                        .collect();
                    let finish = if relevant.iter().any(|o| o.outcome.is_none()) {
                        None
                    } else {
                        let mut outcome = file_list_supervisor::WalkOutcome::Complete;
                        let mut total_scanned = 0;
                        let mut diag = crate::search_walker::ScanDiag::default();
                        for o in relevant {
                            if o.outcome == Some(file_list_supervisor::WalkOutcome::Cancelled) {
                                outcome = file_list_supervisor::WalkOutcome::Cancelled;
                            } else if o.outcome
                                == Some(file_list_supervisor::WalkOutcome::Incomplete)
                                && outcome != file_list_supervisor::WalkOutcome::Cancelled
                            {
                                outcome = file_list_supervisor::WalkOutcome::Incomplete;
                            }
                            total_scanned += o.total_scanned;
                            diag.read_dir_errors += o.diag.read_dir_errors;
                            diag.entry_errors += o.diag.entry_errors;
                            diag.file_type_errors += o.diag.file_type_errors;
                            diag.classification_errors += o.diag.classification_errors;
                            diag.metadata_errors += o.diag.metadata_errors;
                            diag.depth_limit_hits += o.diag.depth_limit_hits;
                        }
                        Some(crate::index_list_feed::OwnerFinish {
                            outcome,
                            total_scanned,
                            diag,
                        })
                    };
                    if let Some(feed) = self.feeds.get(&owner.id) {
                        let _ = feed.send(Event::RangeFinished {
                            range: range.clone(),
                            finish,
                        });
                    }
                }
            }
            PlaceEvent::PartialFinished(range) => {
                self.broadcast(&range, || Event::CompareRange(range.clone()))
            }
            PlaceEvent::WalkProgress { path, origins } => {
                let key = root_key(&path);
                for owner in self
                    .ownership
                    .favorites
                    .values()
                    .filter(|o| o.effective_metadata)
                {
                    let Some(own) = &owner.owned_range else {
                        continue;
                    };
                    if !own.contains(&key) {
                        continue;
                    }
                    let total_scanned = origins
                        .iter()
                        .filter(|o| {
                            crate::index_list_compare::intersection(own, &o.range).is_some()
                        })
                        .map(|o| o.total_scanned)
                        .sum();
                    if let Some(feed) = self.feeds.get(&owner.id) {
                        let _ = feed.send(Event::WalkProgress {
                            path: path.clone(),
                            total_scanned,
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

fn cleanup_watch<'a>(places: &'a Places, key: &str) -> Option<&'a str> {
    let place = places
        .list
        .iter()
        .filter(|p| contains(&p.root, key))
        .max_by_key(|p| p.root.len())?;
    places
        .watches
        .iter()
        .filter(|w| {
            contains(&w.root, &place.root)
                && !w.excluded_roots.iter().any(|e| contains(e, &place.root))
        })
        .max_by_key(|w| w.root.len())
        .map(|w| w.root.as_str())
}

pub(crate) fn cleanup_removed_stopped(
    a: &Places,
    b: &Places,
    stores: &Stores,
) -> Result<(), String> {
    let mut delta = file_list_places::diff_places(a, b, false);
    delta.clear_walked.retain(|root| {
        !cleanup_watch(a, root).is_some_and(|watch| delta.reuse_watches.iter().any(|r| r == watch))
    });
    delta.delete_ranges.retain(|range| {
        !cleanup_watch(a, &range.root)
            .is_some_and(|watch| delta.reuse_watches.iter().any(|r| r == watch))
    });
    cleanup_delta(delta, stores)
}
/// All place writers have joined. Saved settings may have outlived their
/// application; invalidate only their marks, without changing inventory rows.
pub(crate) fn clear_unapplied_marks(
    old: &Places,
    next: &Configuration,
    stores: &Stores,
) -> Result<(), String> {
    let delta = file_list_places::diff_places(old, &plan(next), false);
    cleanup_delta(
        file_list_places::PlacesDelta {
            clear_walked: delta
                .clear_walked
                .into_iter()
                .chain(delta.walks.into_iter().map(|w| w.place))
                .collect::<HashSet<_>>()
                .into_iter()
                .collect(),
            ..Default::default()
        },
        stores,
    )
}
fn cleanup_delta(delta: file_list_places::PlacesDelta, stores: &Stores) -> Result<(), String> {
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
    // Marks go first: rows must never be missing under a mark.
    for root in delta.clear_walked {
        db.clear_walked(Path::new(&root))
            .map_err(|e| e.to_string())?;
    }
    for range in delta.delete_ranges {
        db.delete_range(&range).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn similar_test_sink(
    config: &Configuration,
    feed: Sender<Event>,
    notifier: SimilarIndexNotifier,
    registration: SimilarWatchRegistration,
) -> impl PlaceSink + 'static + use<> {
    let places = plan(config);
    let favorite = &config.favorites[0];
    RoutingSink {
        watch: places.watches[0].clone(),
        places,
        ownership: config.ownership.clone(),
        feeds: HashMap::from([(favorite.id, feed)]),
        similar: vec![(favorite.id, favorite.path.clone())],
        registrations: vec![(favorite.id, favorite.path.clone(), registration)],
        notifier: Some(notifier),
        added: vec![],
    }
}
#[cfg(test)]
pub(crate) fn single_test_sink(
    config: &Configuration,
    feed: Sender<Event>,
) -> impl PlaceSink + 'static + use<> {
    let places = plan(config);
    RoutingSink {
        watch: places.watches[0].clone(),
        places,
        ownership: config.ownership.clone(),
        feeds: config
            .favorites
            .iter()
            .map(|f| (f.id, feed.clone()))
            .collect(),
        similar: vec![],
        registrations: vec![],
        notifier: None,
        added: vec![],
    }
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
            added: vec![],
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
            added: vec![],
        };
        crate::file_list_supervisor::tests::stop_held_sink_for_test(sink);
        assert!(matches!(rx.try_recv(), Ok(Event::Stop)));
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn extension_lookup_is_skipped_for_empty_and_watch_only_places() {
        let t = tempfile::tempdir().unwrap();
        let config = Configuration::new(&[], vec![]);
        assert!(
            extensions_for_places(&plan(&config), || panic!("empty preparation queried Susie"))
                .is_empty()
        );
        let mut favorite =
            crate::settings::FavoriteEntry::new("watch".into(), t.path().to_path_buf());
        favorite.auto_index_metadata = false;
        favorite.auto_index_similar = true;
        assert!(
            extensions_for_places(
                &plan(&Configuration::new(&[favorite.clone()], vec![])),
                || panic!("watch-only preparation queried Susie")
            )
            .is_empty()
        );
        favorite.auto_index_metadata = true;
        let calls = std::cell::Cell::new(0);
        assert_eq!(
            extensions_for_places(&plan(&Configuration::new(&[favorite], vec![])), || {
                calls.set(calls.get() + 1);
                vec!["png".into()]
            }),
            vec!["png"]
        );
        assert_eq!(calls.get(), 1);
    }
    include!("file_list_runtime_reconfigure_tests.rs");
    include!("file_list_runtime_fixes_tests.rs");
    include!("file_list_routing_review_tests.rs");
}
