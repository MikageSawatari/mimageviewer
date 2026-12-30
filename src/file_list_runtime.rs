//! The reconfiguration worker owns place threads; sinks hold immutable routing snapshots.
use crate::{
    file_list_db::FileListDb,
    file_list_places::{self, ListTarget, Place, Places},
    file_list_supervisor::{
        self, Command, ListPlan, PlaceConfig, PlaceControl, PlaceEvent, PlaceSink, Startup,
    },
    idle_prepare::inventory::{Changes, InventoryChanges, ListState, Scope},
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
    // A watch-only inner place can be separate while its inventory is owned
    // by the outer place. Body requests follow the list writer.
    list_places: Arc<[Place]>,
    cancel: Arc<std::sync::atomic::AtomicBool>,
    commands: Sender<Command>,
    notifier: Option<SimilarIndexNotifier>,
    registrations: Vec<Registration>,
}
impl Route {
    fn list_place(&self, key: &str) -> Option<&Place> {
        if self.cancel.load(std::sync::atomic::Ordering::SeqCst) {
            return None;
        }
        self.list_places
            .iter()
            .find(|p| contains(&p.root, key) && !p.excluded_roots.iter().any(|e| contains(e, key)))
    }
}
#[derive(Clone, Default)]
pub(crate) struct Router(Arc<Mutex<Vec<Route>>>, InventoryChanges);
impl Router {
    pub(crate) fn inventory_changes(&self) -> InventoryChanges {
        self.1.clone()
    }

    pub(crate) fn list_state(&self, path: &Path) -> ListState {
        self.list_state_and_full(path).0
    }

    pub(crate) fn list_state_and_full(&self, path: &Path) -> (ListState, bool) {
        let key = root_key(path);
        let routes = self.0.lock().unwrap();
        let owner = routes
            .iter()
            .find_map(|r| r.list_place(&key))
            .map(|p| p.root.as_str());
        let inner = routes
            .iter()
            .filter(|r| !r.cancel.load(std::sync::atomic::Ordering::SeqCst))
            .flat_map(|r| r.list_places.iter())
            .filter(|p| contains(&key, &p.root))
            .map(|p| p.root.as_str());
        self.1.list_state_and_full(owner, inner)
    }

    /// B2b requests a single observation of an existing row from its writer.
    /// Outstanding paths are deduplicated across all places.
    pub(crate) fn request_body_recheck(&self, path: PathBuf) -> bool {
        let key = root_key(&path);
        let commands = self
            .0
            .lock()
            .unwrap()
            .iter()
            .find(|r| r.list_place(&key).is_some())
            .map(|r| r.commands.clone());
        let Some(commands) = commands else {
            return false;
        };
        let Some(request) = self.1.begin_recheck(path) else {
            return false;
        };
        // If the place stopped concurrently, dropping the request releases its path.
        let _ = commands.send(Command::RecheckBody(request));
        true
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
                Command::RecheckBody(_) => continue,
                Command::Full => Command::Full,
                Command::Stop => Command::Stop,
                Command::Start(hints) => Command::Start(hints.clone()),
                #[cfg(test)]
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
pub(crate) type ChangeGroup = HashSet<Uuid>;
fn effective_metadata(config: &Configuration, id: Uuid) -> bool {
    config
        .ownership
        .favorites
        .get(&id)
        .is_some_and(|o| o.effective_metadata)
}

fn wants_list(config: &Configuration, favorite: &crate::settings::FavoriteEntry) -> bool {
    effective_metadata(config, favorite.id)
        || favorite.auto_index_thumbs
        || favorite.idle_prepare_auto_tags
        || favorite.idle_prepare_captions
}

fn signature(config: &Configuration, id: Uuid) -> Option<(String, bool, bool, Option<String>)> {
    let f = config.favorites.iter().find(|f| f.id == id)?;
    let metadata = effective_metadata(config, id);
    let list = wants_list(config, f);
    // Match the scheduler's registration key: discarding it must rebuild the group.
    (list || f.auto_index_similar).then(|| {
        (
            root_key(&f.path),
            metadata,
            list,
            f.auto_index_similar
                .then(|| crate::search_index_db::normalize_path(&f.path)),
        )
    })
}
/// False for names, order and other values that no watch or list depends on.
pub(crate) fn relevant_changed(old: &Configuration, next: &Configuration) -> bool {
    !change_group(old, next, &ChangeGroup::default()).is_empty()
}
fn active_paths(old: &Configuration, next: &Configuration) -> Vec<(Uuid, String)> {
    [old, next]
        .into_iter()
        .flat_map(|config| {
            config
                .favorites
                .iter()
                .filter_map(|f| signature(config, f.id).map(|(path, _, _, _)| (f.id, path)))
        })
        .collect()
}
/// Transitive nesting across old and new active favorites, independent of plans.
pub(crate) fn change_group(
    old: &Configuration,
    next: &Configuration,
    seeds: &ChangeGroup,
) -> ChangeGroup {
    let paths = active_paths(old, next);
    let active: ChangeGroup = paths.iter().map(|(id, _)| *id).collect();
    let mut group: ChangeGroup = seeds.intersection(&active).copied().collect();
    let common = old
        .excluded
        .iter()
        .map(|p| root_key(p))
        .collect::<HashSet<_>>()
        != next
            .excluded
            .iter()
            .map(|p| root_key(p))
            .collect::<HashSet<_>>();
    group.extend(
        active
            .into_iter()
            .filter(|id| common || signature(old, *id) != signature(next, *id)),
    );
    loop {
        let before = group.len();
        let roots: Vec<_> = paths
            .iter()
            .filter(|(id, _)| group.contains(id))
            .map(|(_, path)| path)
            .collect();
        for (id, path) in &paths {
            if roots
                .iter()
                .any(|root| contains(root, path) || contains(path, root))
            {
                group.insert(*id);
            }
        }
        if group.len() == before {
            return group;
        }
    }
}
/// A watch is selected exactly when one of its active registrations is selected.
fn watch_in_group(places: &Places, watch: &Place, group: &ChangeGroup) -> bool {
    places.targets.iter().any(|t| {
        group.contains(&t.favorite_id)
            && t.is_active()
            && contains(&watch.root, &root_key(&t.path))
            && !watch
                .excluded_roots
                .iter()
                .any(|e| contains(e, &root_key(&t.path)))
    })
}

struct Entry {
    place: Place,
    control: PlaceControl,
    registrations: Vec<Registration>,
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
        .filter(|t| t.is_active() && belongs(&root_key(&t.path)))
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
pub(crate) struct Owner {
    pub(crate) places: Places,
    entries: Vec<Entry>,
    unavailable: Vec<(Sender<Event>, crate::metadata_ownership::OwnedRange)>,
    router: Router,
    notifier: Option<SimilarIndexNotifier>,
    empty: Vec<Registration>,
    empty_initial: Vec<(Sender<Event>, crate::metadata_ownership::OwnedRange)>,
    handoffs: Vec<(String, String)>,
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
    let path = data.join("file_list.db");
    match FileListDb::open_recovering(&path, |m| crate::logger::log(m)) {
        Ok(db) => match db.state(crate::file_list_migration::MIGRATED) {
            Ok(value) => value.is_none(),
            Err(error) => {
                crate::file_list_db::mark_for_rebuild(&path, &error);
                if crate::file_list_db::sqlite_corrupt(&error) {
                    stores.reporter.report_file_list_failure();
                }
                true
            }
        },
        Err(e) => {
            crate::logger::log(format!("file list migration preflight: {e}"));
            stores.reporter.report_file_list_failure();
            true
        }
    }
}
pub(crate) fn plan(config: &Configuration) -> Places {
    plan_using(config, is_link)
}
/// Keep unrelated boundaries from the applied plan; settings changes only
/// inspect links in the ranges whose relevant settings actually changed.
pub(crate) fn plan_change(
    old: &Configuration,
    next: &Configuration,
    previous: &Places,
    group: &ChangeGroup,
) -> Places {
    let affected: HashSet<_> = active_paths(old, next)
        .into_iter()
        .filter(|(id, _)| group.contains(id))
        .map(|(_, path)| path)
        .collect();
    // Every listed place is also watched: a link boundary must split the watch.
    // A list-only root inside a shared watch is not a link boundary.
    let boundaries: HashSet<_> = previous.watches.iter().map(|p| p.root.clone()).collect();
    plan_using(next, |path| {
        let key = root_key(path);
        if affected
            .iter()
            .any(|root| contains(root, &key) || contains(&key, root))
        {
            is_link(path)
        } else {
            boundaries.contains(&key)
        }
    })
}
fn plan_using(config: &Configuration, is_link: impl Fn(&Path) -> bool) -> Places {
    let targets = config
        .favorites
        .iter()
        .map(|f| ListTarget {
            favorite_id: f.id,
            path: f.path.clone(),
            wants_list: wants_list(config, f),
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
        router: Router,
        selected: Option<&HashSet<Uuid>>,
        source: Option<&rusqlite::Connection>,
    ) -> Result<Self, String> {
        if selected.is_none() && !plan(config).list.is_empty() {
            let _ = migration_needed(stores);
        }
        Self::prepare_group(config, feeds, stores, router, selected, source, false)
    }
    #[cfg(test)]
    pub(crate) fn prepare_group(
        config: &Configuration,
        feeds: HashMap<Uuid, Sender<Event>>,
        stores: &Stores,
        router: Router,
        selected: Option<&HashSet<Uuid>>,
        source: Option<&rusqlite::Connection>,
        source_failed: bool,
    ) -> Result<Self, String> {
        Self::prepare_planned(
            config,
            feeds,
            stores,
            router,
            selected,
            Some((source, source_failed)),
            plan(config),
            || false,
        )
    }
    pub(crate) fn prepare_planned(
        config: &Configuration,
        feeds: HashMap<Uuid, Sender<Event>>,
        stores: &Stores,
        router: Router,
        selected: Option<&HashSet<Uuid>>,
        migration: Option<(Option<&rusqlite::Connection>, bool)>,
        places: Places,
        shutdown: impl Fn() -> bool,
    ) -> Result<Self, String> {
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
        let needs_inventory = !places.list.is_empty();
        let db = if !needs_inventory {
            None
        } else {
            let result = FileListDb::open_at(&db_path);
            match result {
                Ok(db) => Some(db),
                Err(e) => {
                    crate::logger::log(format!("file_list initialization failed: {e}"));
                    crate::file_list_db::mark_for_rebuild(&db_path, &e);
                    stores.reporter.report_file_list_failure();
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
            if selected.is_some_and(|group| !watch_in_group(&places, watch, group)) {
                continue;
            }
            let (ids, lists) = watch_plan(&places, watch, config, &extensions);
            if shutdown() {
                return Ok(owner);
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
                inventory: owner.router.inventory_changes(),
                reporter: stores.reporter.clone(),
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
                    lists: lists.clone(),
                    common_excluded: config.excluded.clone(),
                    startup: if migration.is_some() && config.skip_offline_change_scan {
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
                        list_places: lists
                            .iter()
                            .map(|p| p.place.clone())
                            .collect::<Vec<_>>()
                            .into(),
                        cancel: control.cancellation(),
                        commands: control.commands.clone(),
                        notifier: stores.similar.clone(),
                        registrations: registrations.clone(),
                    });
                    owner.entries.push(Entry {
                        place: watch.clone(),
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
        for target in &places.targets {
            if selected.is_some_and(|ids| !ids.contains(&target.favorite_id)) {
                continue;
            }
            if owner.entries.iter().any(|e| {
                contains(&e.place.root, &root_key(&target.path))
                    && !e
                        .place
                        .excluded_roots
                        .iter()
                        .any(|x| contains(x, &root_key(&target.path)))
            }) {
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
        if shutdown() {
            return Ok(owner);
        }
        if let (Some(db), Some((source, source_failed))) = (db, migration) {
            let migration = if source_failed {
                db.set_state(crate::file_list_migration::MIGRATED, "1")
                    .inspect_err(|error| {
                        crate::file_list_db::mark_for_rebuild(&db_path, error);
                    })
                    .and_then(|_| Err(rusqlite::Error::InvalidQuery))
            } else if let Some(source) = source {
                crate::file_list_migration::migrate_from_connection(
                    &db,
                    source,
                    &places,
                    &config.ownership,
                    &extensions,
                    |root| fingerprint(root, config, &extensions),
                    &shutdown,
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
                        &shutdown,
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
                Err(rusqlite::Error::SqliteFailure(code, _))
                    if code.code == rusqlite::ErrorCode::OperationInterrupted && shutdown() =>
                {
                    crate::logger::log("file list migration cancelled by shutdown");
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
    pub(crate) fn signal_group(&self, group: &ChangeGroup) {
        for entry in self
            .entries
            .iter()
            .filter(|e| watch_in_group(&self.places, &e.place, group))
        {
            entry.control.signal_stop();
        }
        if let Some(n) = &self.notifier {
            for (_, _, r) in self
                .entries
                .iter()
                .filter(|e| watch_in_group(&self.places, &e.place, group))
                .flat_map(|e| &e.registrations)
                .chain(self.empty.iter().filter(|(id, _, _)| group.contains(id)))
            {
                n.revoke_watch(r);
            }
        }
    }
    pub(crate) fn join_group(
        &mut self,
        group: &ChangeGroup,
        shutdown: &crossbeam_channel::Receiver<()>,
    ) -> bool {
        let (stopped, keep): (Vec<_>, Vec<_>) = self
            .entries
            .drain(..)
            .partition(|e| watch_in_group(&self.places, &e.place, group));
        self.entries = keep;
        let mut stopped = stopped.into_iter();
        while let Some(entry) = stopped.next() {
            self.router
                .0
                .lock()
                .unwrap()
                .retain(|r| r.place.root != entry.place.root);
            if let Err(control) = entry.control.join_or_shutdown(shutdown) {
                self.entries.push(Entry { control, ..entry });
                self.entries.extend(stopped);
                return false;
            }
        }
        self.empty.retain(|(id, _, _)| !group.contains(id));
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
    inventory: InventoryChanges,
    reporter: Arc<crate::fts_integrity::FailureReporter>,
    watch: Place,
    places: Places,
    ownership: MetadataOwnership,
    feeds: HashMap<Uuid, Sender<Event>>,
    similar: Vec<(Uuid, PathBuf)>,
    registrations: Vec<Registration>,
    notifier: Option<SimilarIndexNotifier>,
}
impl Drop for RoutingSink {
    fn drop(&mut self) {
        self.clear_list_states();
    }
}
impl RoutingSink {
    fn clear_list_states(&self) {
        for place in &self.places.list {
            if contains(&self.watch.root, &place.root)
                && !self
                    .watch
                    .excluded_roots
                    .iter()
                    .any(|e| contains(e, &place.root))
            {
                self.inventory
                    .set_list_state(&place.root, ListState::Missing);
            }
        }
    }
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
    fn list_initial(&mut self, key: &str, building: bool) {
        self.inventory.set_list_state(
            key,
            if building {
                ListState::Building
            } else {
                ListState::Ready
            },
        );
    }
    fn list_finished(&mut self, key: &str) {
        if self.inventory.list_state(key) == ListState::Building {
            self.inventory.set_list_state(key, ListState::Ready);
        }
    }
    fn inventory_changed(&mut self, changes: Changes) {
        let mut changes = changes;
        if let Changes::Paths(paths) = &mut changes {
            paths.retain(|path, scope| {
                file_list_places::notifies_list(&self.places, path, *scope == Scope::Folder)
            });
        }
        self.inventory.publish(changes);
    }
    fn stopped(&mut self) {
        self.clear_list_states();
        let range = crate::metadata_ownership::OwnedRange {
            root: self.watch.root.clone(),
            exclusions: self.watch.excluded_roots.clone(),
        };
        self.broadcast(&range, || Event::Stop);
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
                crate::logger::log(format!("file_list write {}: {error}", place.display()));
                self.reporter.report_file_list_failure();
            }
        }
    }
}

pub(crate) fn clear_group_marks(
    old: &Places,
    next: &Places,
    group: &ChangeGroup,
    stores: &Stores,
) -> Result<(), String> {
    let indexed_roots: HashSet<_> = [old, next]
        .into_iter()
        .flat_map(|places| places.targets.iter())
        .filter(|target| target.is_active() && group.contains(&target.favorite_id))
        .map(|target| root_key(&target.path))
        .collect();
    for root in indexed_roots {
        if let Err(error) = stores.meta.clear_scanned_once_for_root(&root) {
            crate::logger::log(format!(
                "file list clearing index scan mark {root}: {error}"
            ));
        }
    }
    let roots: HashSet<_> = [old, next]
        .into_iter()
        .flat_map(|places| {
            places
                .list
                .iter()
                .filter(move |p| {
                    places.watches.iter().any(|w| {
                        watch_in_group(places, w, group)
                            && contains(&w.root, &p.root)
                            && !w.excluded_roots.iter().any(|e| contains(e, &p.root))
                    })
                })
                .map(|p| p.root.clone())
        })
        .collect();
    if roots.is_empty() {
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
    let report = |error: rusqlite::Error| {
        crate::file_list_db::mark_for_rebuild(&path, &error);
        stores.reporter.report_file_list_failure();
        error.to_string()
    };
    let db = FileListDb::open_at(&path).map_err(&report)?;
    for root in roots {
        db.clear_walked(Path::new(&root)).map_err(&report)?;
    }
    Ok(())
}
pub(crate) fn cleanup(
    old: &Places,
    next: &Places,
    group: &ChangeGroup,
    stores: &Stores,
) -> Result<(), String> {
    clear_group_marks(old, next, group, stores)?;
    let path = stores
        .derived_text_paths
        .path(crate::derived_text::DerivedTextKind::Caption)
        .parent()
        .ok_or("missing data directory")?
        .join("file_list.db");
    if !path.exists() && next.list.is_empty() {
        return Ok(());
    }
    let report = |error: rusqlite::Error| {
        crate::file_list_db::mark_for_rebuild(&path, &error);
        stores.reporter.report_file_list_failure();
        error.to_string()
    };
    let db = FileListDb::open_at(&path).map_err(&report)?;
    for range in file_list_places::diff_places(old, next) {
        db.delete_range(&range).map_err(&report)?;
    }
    db.set_state(crate::file_list_migration::MIGRATED, "1")
        .map_err(&report)?;
    Ok(())
}

#[cfg(test)]
pub(crate) fn test_failure_reporter() -> Arc<crate::fts_integrity::FailureReporter> {
    crate::fts_integrity::FailureReporter::new(Arc::new(
        crate::fts_meta::FtsMetaDb::open_at(Path::new(":memory:")).unwrap(),
    ))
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
        inventory: InventoryChanges::default(),
        reporter: test_failure_reporter(),
        watch: places.watches[0].clone(),
        places,
        ownership: config.ownership.clone(),
        feeds: HashMap::from([(favorite.id, feed)]),
        similar: vec![(favorite.id, favorite.path.clone())],
        registrations: vec![(favorite.id, favorite.path.clone(), registration)],
        notifier: Some(notifier),
    }
}
#[cfg(test)]
pub(crate) fn single_test_sink(
    config: &Configuration,
    feed: Sender<Event>,
) -> impl PlaceSink + 'static + use<> {
    single_test_sink_with_inventory(config, feed, InventoryChanges::default())
}
#[cfg(test)]
pub(crate) fn single_test_sink_with_inventory(
    config: &Configuration,
    feed: Sender<Event>,
    inventory: InventoryChanges,
) -> impl PlaceSink + 'static + use<> {
    let places = plan(config);
    RoutingSink {
        inventory,
        reporter: test_failure_reporter(),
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
            list_places: Arc::from([]),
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
                list_places: Arc::from([]),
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
    fn idle_prepare_body_recheck_router_deduplicates_requests_and_releases_on_cancellation() {
        let router = Router::default();
        let (a, rx_a) = crossbeam_channel::unbounded();
        let (b, rx_b) = crossbeam_channel::unbounded();
        // A separate similar-only inner watch is not the list writer.
        let outer = Place {
            path: "Q:/fiction".into(),
            root: "q:/fiction".into(),
            excluded_roots: vec![],
        };
        let inner = Place {
            path: "Q:/fiction/inner".into(),
            root: "q:/fiction/inner".into(),
            excluded_roots: vec![],
        };
        let mut outer_watch = outer.clone();
        outer_watch.excluded_roots.push(inner.root.clone());
        router.0.lock().unwrap().extend([
            Route {
                place: outer_watch,
                list_places: vec![outer].into(),
                cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                commands: a,
                notifier: None,
                registrations: vec![],
            },
            Route {
                place: inner,
                list_places: Arc::from([]),
                cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                commands: b,
                notifier: None,
                registrations: vec![],
            },
        ]);
        let path = PathBuf::from("Q:/fiction/inner/one.jpg");
        assert!(router.request_body_recheck(path.clone()));
        assert!(!router.request_body_recheck(path.clone()));
        let second = PathBuf::from("Q:/fiction/two.jpg");
        assert!(router.request_body_recheck(second.clone()));
        let Ok(Command::RecheckBody(request)) = rx_a.try_recv() else {
            panic!("missing body recheck")
        };
        assert_eq!(request.path(), path.as_path());
        assert!(rx_b.try_recv().is_err());
        drop(request); // stopped place drops the queued request
        let Ok(Command::RecheckBody(request)) = rx_a.try_recv() else {
            panic!("missing second body recheck")
        };
        assert_eq!(request.path(), second.as_path());
        assert!(!router.request_body_recheck(second));
        drop(request);
        assert!(router.inventory_changes().take().is_empty());
        assert!(!router.request_body_recheck(PathBuf::from("Q:/outside/one.jpg")));
        assert!(router.request_body_recheck(path));
        assert!(matches!(rx_a.try_recv(), Ok(Command::RecheckBody(_))));

        for n in 0..5001 {
            assert!(router.request_body_recheck(PathBuf::from(format!("Q:/fiction/{n}.jpg"))));
        }
        let first = PathBuf::from("Q:/fiction/0.jpg");
        assert!(!router.request_body_recheck(first.clone()));
        let Ok(Command::RecheckBody(request)) = rx_a.try_recv() else {
            panic!("missing queued body recheck")
        };
        assert_eq!(request.path(), first.as_path());
        drop(request);
        assert!(router.request_body_recheck(first));
        assert_eq!(rx_a.len(), 5001);
    }
    #[test]
    fn shutdown_during_place_preparation_skips_remaining_watches_and_migration() {
        use crate::file_list_migration::MIGRATED;
        for watch_count in [1, 2] {
            let temp = tempfile::tempdir().unwrap();
            let stores = crate::metadata_reconfiguration::tests::stores(temp.path());
            let mut favorites = Vec::new();
            for (id, name) in [(1, "first"), (2, "second")].into_iter().take(watch_count) {
                let root = temp.path().join(name);
                std::fs::create_dir(&root).unwrap();
                let mut favorite = crate::settings::FavoriteEntry::new(name.into(), root.clone());
                favorite.id = Uuid::from_u128(id);
                favorite.auto_index_metadata = true;
                stores
                    .meta
                    .upsert_meta_ok(
                        &root_key(&root.join("legacy.png")),
                        favorite.id,
                        &root,
                        crate::fts_index::IndexKind::Image,
                        1,
                        1,
                    )
                    .unwrap();
                favorites.push(favorite);
            }
            let config = Configuration::new(&favorites, vec![]);
            assert_eq!(plan(&config).watches.len(), watch_count);
            let router = Router::default();
            // Signal shutdown at the boundary immediately after the first registration.
            let stopped = std::cell::Cell::new(false);
            let owner = Owner::prepare_planned(
                &config,
                HashMap::new(),
                &stores,
                router.clone(),
                None,
                Some((None, false)),
                plan(&config),
                || {
                    if !router.workers_for_test().is_empty() {
                        stopped.set(true);
                    }
                    stopped.get()
                },
            )
            .unwrap();
            assert!(stopped.get());
            assert_eq!(router.workers_for_test().len(), 1);
            assert!(owner.join_until(Instant::now() + std::time::Duration::from_secs(4)));
            let list = FileListDb::open_at(&temp.path().join("file_list.db")).unwrap();
            assert_eq!(list.state(MIGRATED).unwrap(), None);
            for f in &favorites {
                assert!(list.directory_images(&f.path).unwrap().is_empty());
            }
            drop(list);
            let owner = Owner::prepare_planned(
                &config,
                HashMap::new(),
                &stores,
                router,
                None,
                Some((None, false)),
                plan(&config),
                || false,
            )
            .unwrap();
            let list = FileListDb::open_at(&temp.path().join("file_list.db")).unwrap();
            assert_eq!(list.state(MIGRATED).unwrap().as_deref(), Some("1"));
            for f in &favorites {
                let rows = list.directory_images(&f.path).unwrap();
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0].path, root_key(&f.path.join("legacy.png")));
                assert!(rows[0].body_mtime_ms.is_none());
            }
            assert!(owner.join_until(Instant::now() + std::time::Duration::from_secs(4)));
        }
    }

    #[test]
    fn idle_list_state_follows_list_writer_not_watch_and_clears_on_stop() {
        let router = Router::default();
        let (commands, _rx) = crossbeam_channel::unbounded();
        let outer = Place {
            path: "Q:/fiction".into(),
            root: "q:/fiction".into(),
            excluded_roots: vec!["q:/fiction/separate".into()],
        };
        let inner = Place {
            path: "Q:/fiction/inner".into(),
            root: "q:/fiction/inner".into(),
            excluded_roots: vec![],
        };
        let separate = Place {
            path: "Q:/fiction/separate".into(),
            root: "q:/fiction/separate".into(),
            excluded_roots: vec![],
        };
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        router.0.lock().unwrap().extend([
            Route {
                place: outer.clone(),
                list_places: vec![outer.clone()].into(),
                cancel: cancel.clone(),
                commands: commands.clone(),
                notifier: None,
                registrations: vec![],
            },
            Route {
                place: inner,
                list_places: Arc::from([]),
                cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                commands: commands.clone(),
                notifier: None,
                registrations: vec![],
            },
            Route {
                place: separate.clone(),
                list_places: vec![separate.clone()].into(),
                cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                commands,
                notifier: None,
                registrations: vec![],
            },
        ]);
        let path = Path::new("Q:/fiction/inner/photo.jpg");
        assert_eq!(router.list_state(path), ListState::Missing);
        router.1.set_list_state(&outer.root, ListState::Building);
        router.1.set_list_state(&separate.root, ListState::Ready);
        assert_eq!(router.list_state(path), ListState::Building);
        assert_eq!(router.list_state(&separate.path), ListState::Ready);
        router.1.set_list_state(&outer.root, ListState::Ready);
        assert_eq!(router.list_state(path), ListState::Ready);
        cancel.store(true, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(router.list_state(path), ListState::Missing);
        router.1.set_list_state(&outer.root, ListState::Missing);
        assert_eq!(router.1.list_state(&outer.root), ListState::Missing);
    }
    #[test]
    fn idle_list_state_includes_building_inner_places_but_ignores_missing_and_stopped() {
        let router = Router::default();
        let (commands, _rx) = crossbeam_channel::unbounded();
        let outer = Place {
            path: "Q:/fiction".into(),
            root: "q:/fiction".into(),
            excluded_roots: vec!["q:/fiction/link".into()],
        };
        let inner = Place {
            path: "Q:/fiction/link".into(),
            root: "q:/fiction/link".into(),
            excluded_roots: vec![],
        };
        let neighbor = Place {
            path: "Q:/fiction-other".into(),
            root: "q:/fiction-other".into(),
            excluded_roots: vec![],
        };
        let controls: Vec<_> = [&outer, &inner, &neighbor]
            .into_iter()
            .map(|place| {
                let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
                router.0.lock().unwrap().push(Route {
                    place: place.clone(),
                    list_places: vec![place.clone()].into(),
                    cancel: cancel.clone(),
                    commands: commands.clone(),
                    notifier: None,
                    registrations: vec![],
                });
                cancel
            })
            .collect();
        let inbox = router.inventory_changes();
        inbox.set_list_state(&inner.root, ListState::Building);
        assert_eq!(router.list_state(&outer.path), ListState::Missing);
        inbox.set_list_state(&outer.root, ListState::Ready);
        inbox.set_list_state(&neighbor.root, ListState::Building);
        assert_eq!(router.list_state(&outer.path), ListState::Building);
        inbox.set_list_state(&inner.root, ListState::Ready);
        assert_eq!(router.list_state(&outer.path), ListState::Ready);
        inbox.set_list_state(&inner.root, ListState::Missing);
        assert_eq!(router.list_state(&outer.path), ListState::Ready);
        inbox.set_list_state(&inner.root, ListState::Building);
        controls[1].store(true, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(router.list_state(&outer.path), ListState::Ready);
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
            idle_prepare_auto_tags: false,
            idle_prepare_captions: false,
            idle_prepare_range: crate::settings::IdlePrepareRange::All,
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
            inventory: InventoryChanges::default(),
            reporter: test_failure_reporter(),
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
            idle_prepare_auto_tags: false,
            idle_prepare_captions: false,
            idle_prepare_range: crate::settings::IdlePrepareRange::All,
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
            idle_prepare_auto_tags: false,
            idle_prepare_captions: false,
            idle_prepare_range: crate::settings::IdlePrepareRange::All,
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
            inventory: InventoryChanges::default(),
            reporter: test_failure_reporter(),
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
    include!("file_list_notice_tests.rs");
}
