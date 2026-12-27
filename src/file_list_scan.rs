//! Incremental inventory traversal owned by the place worker.
use crate::file_list_db::{FileListDb, ListFile};
use crate::file_list_places::WalkRoot;
use crate::io_semaphore::{GlobalIoSemaphore, IoPriority};
use crate::metadata_ownership::{OwnedRange, contains, root_key};
use crate::search_index_db::normalize_path;
use crate::search_walker::{self, CandidateFile, ObservationCompleteness, ScanDiag, WalkerIo};
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) enum WalkExtent {
    Full { fingerprint: String },
    Partial,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OriginSnapshot {
    pub range: OwnedRange,
    pub outcome: Option<crate::file_list_supervisor::WalkOutcome>,
    pub total_scanned: usize,
    pub diag: ScanDiag,
}

struct QueuedDirectory {
    origin: usize,
    path: PathBuf,
    key: String,
    depth: u32,
}

/// All in-progress work has one owner; dropping it leaves the mark invalid.
pub(crate) struct ScanSession<'a> {
    db: &'a FileListDb,
    place: PathBuf,
    restore_mark: Option<String>,
    roots: Vec<WalkRoot>,
    queue: VecDeque<QueuedDirectory>,
    visited: Vec<HashSet<String>>,
    pub failures: usize,
    pub total_scanned: usize,
    pub diag: ScanDiag,
    origin_stats: Vec<(usize, ScanDiag)>,
    reported_origins: HashSet<usize>,
    failed_origins: HashSet<usize>,
    common_excluded: Vec<PathBuf>,
    protected: Vec<String>,
    coalesced: BTreeMap<String, WalkRoot>,
}

pub(crate) struct FolderStep {
    pub path: PathBuf,
    #[cfg(test)]
    pub changed: usize,
}

impl<'a> ScanSession<'a> {
    pub(crate) fn begin(
        db: &'a FileListDb,
        place: &Path,
        mut roots: Vec<WalkRoot>,
        common_excluded: Vec<PathBuf>,
        extent: WalkExtent,
    ) -> rusqlite::Result<Self> {
        roots.sort_by(|a, b| {
            b.range
                .root
                .split('/')
                .count()
                .cmp(&a.range.root.split('/').count())
                .then_with(|| a.range.root.cmp(&b.range.root))
        });
        roots.retain(|r| {
            !crate::file_list_eligibility::is_excluded(place, &r.path, &common_excluded)
        });
        roots.dedup_by(|a, b| a.range.root == b.range.root);
        if roots.is_empty()
            || roots
                .iter()
                .any(|r| r.place != root_key(place) || !contains(&root_key(place), &r.range.root))
        {
            return Err(rusqlite::Error::InvalidQuery);
        }
        let restore_mark = match extent {
            WalkExtent::Full { fingerprint } => Some(fingerprint),
            WalkExtent::Partial => db.walked(place)?,
        };
        db.clear_walked(place)?;
        let queue = roots
            .iter()
            .enumerate()
            .map(|(origin, r)| QueuedDirectory {
                origin,
                path: r.path.clone(),
                key: r.range.root.clone(),
                depth: 0,
            })
            .collect();
        let visited = roots.iter().map(|_| HashSet::new()).collect();
        let origin_stats = roots.iter().map(|_| (0, ScanDiag::default())).collect();
        Ok(Self {
            db,
            place: place.to_path_buf(),
            restore_mark,
            roots,
            queue,
            visited,
            failures: 0,
            total_scanned: 0,
            diag: ScanDiag::default(),
            origin_stats,
            reported_origins: HashSet::new(),
            failed_origins: HashSet::new(),
            common_excluded,
            protected: Vec::new(),
            coalesced: BTreeMap::new(),
        })
    }

    /// Return after at most one directory read. Caller may process events or
    /// pause before the next step; this function never waits for ActivityGate.
    pub(crate) fn step(
        &mut self,
        io: &impl WalkerIo,
        sem: &GlobalIoSemaphore,
        cancel: &AtomicBool,
    ) -> rusqlite::Result<Option<FolderStep>> {
        let result = self.step_inner(io, sem, cancel);
        if result.is_err() {
            self.fail_unreported_origins();
            self.failures += 1;
            self.queue.clear();
            self.coalesced.clear();
        }
        result
    }
    pub(crate) fn has_unread(&self, key: &str) -> bool {
        self.queue.iter().any(|entry| {
            contains(&entry.key, key)
                && self.roots[entry.origin].range.contains(key)
                && !self.visited[entry.origin]
                    .contains(&crate::fs_entry::directory_visit_key(&entry.path))
        })
    }
    pub(crate) fn is_finished(&self) -> bool {
        self.queue.is_empty() && self.coalesced.is_empty()
    }
    fn covered_origin(&self, index: usize) -> bool {
        self.visited[index].is_empty()
            && !self.queue.iter().any(|e| e.origin == index)
            && !self.coalesced.contains_key(&self.roots[index].range.root)
            && self.roots.iter().enumerate().any(|(other, root)| {
                other != index
                    && root.range.contains(&self.roots[index].range.root)
                    && self.visited[other].contains(&crate::fs_entry::directory_visit_key(
                        &self.roots[index].path,
                    ))
            })
    }
    /// Drain only origins whose work has settled, without waiting for the place.
    pub(crate) fn take_finished_roots(&mut self) -> Vec<(OwnedRange, bool)> {
        let mut done = Vec::new();
        for (index, root) in self.roots.iter().enumerate() {
            if self.covered_origin(index) {
                self.reported_origins.insert(index);
                continue;
            }
            if self.reported_origins.contains(&index)
                || self.queue.iter().any(|entry| entry.origin == index)
                || self.coalesced.keys().any(|key| root.range.contains(key))
            {
                continue;
            }
            let complete = !self.failed_origins.contains(&index)
                && !self.visited[index].is_empty()
                && self.origin_stats[index].1.completeness() == ObservationCompleteness::Complete;
            self.reported_origins.insert(index);
            done.push((root.range.clone(), complete));
        }
        done
    }
    pub(crate) fn origin_snapshots(&self) -> Vec<OriginSnapshot> {
        use crate::file_list_supervisor::WalkOutcome;
        self.roots
            .iter()
            .enumerate()
            .filter(|(i, _)| !self.covered_origin(*i))
            .map(|(i, r)| {
                let pending = self.queue.iter().any(|e| e.origin == i)
                    || self.coalesced.keys().any(|k| r.range.contains(k));
                let (total_scanned, diag) = self.origin_stats[i];
                let outcome = if pending {
                    None
                } else if self.failed_origins.contains(&i)
                    || self.visited[i].is_empty()
                    || diag.completeness() != ObservationCompleteness::Complete
                {
                    Some(WalkOutcome::Incomplete)
                } else {
                    Some(WalkOutcome::Complete)
                };
                OriginSnapshot {
                    range: r.range.clone(),
                    outcome,
                    total_scanned,
                    diag,
                }
            })
            .collect()
    }
    pub(crate) fn cancel_pending(&mut self) {
        self.fail_unreported_origins();
        self.failures += 1;
        self.queue.clear();
        self.coalesced.clear();
        self.restore_mark = None;
    }
    pub(crate) fn set_protected_roots(&mut self, roots: Vec<String>) {
        self.protected = roots;
    }
    fn fail_unreported_origins(&mut self) {
        let reported = &self.reported_origins;
        self.failed_origins
            .extend((0..self.roots.len()).filter(|i| !reported.contains(i)));
    }
    pub(crate) fn record_failure(&mut self) {
        self.fail_unreported_origins();
        self.failures += 1;
        self.restore_mark = None;
    }
    fn replenish(&mut self, io: &impl WalkerIo) {
        if !self.queue.is_empty() {
            return;
        }
        for (_, root) in std::mem::take(&mut self.coalesced) {
            if crate::file_list_observation::observe_presence(&self.place, &root.path, |p| {
                io.try_exists(p)
            }) == crate::file_list_observation::Presence::Absent
            {
                continue;
            }
            self.extend_roots(vec![root]);
        }
    }
    fn append_root(&mut self, root: WalkRoot) {
        let index = self.roots.len();
        self.queue.push_back(QueuedDirectory {
            origin: index,
            path: root.path.clone(),
            key: root.range.root.clone(),
            depth: 0,
        });
        self.roots.push(root);
        self.visited.push(HashSet::new());
        self.origin_stats.push((0, ScanDiag::default()));
    }
    pub(crate) fn extend_roots(&mut self, mut roots: Vec<WalkRoot>) {
        roots.sort_by(|a, b| {
            b.range
                .root
                .split('/')
                .count()
                .cmp(&a.range.root.split('/').count())
                .then_with(|| a.range.root.cmp(&b.range.root))
        });
        for root in roots {
            if self.has_unread(&root.range.root) {
                self.coalesced.insert(root.range.root.clone(), root);
                continue;
            }
            let mut retained = VecDeque::new();
            for entry in self.queue.drain(..) {
                if root.range.contains(&entry.key) {
                    // A queued origin is an explicit request, unlike a child
                    // discovered by recursion. A wider request may not reach it.
                    if entry.depth == 0 {
                        let mut request = self.roots[entry.origin].clone();
                        request.path = entry.path;
                        self.coalesced.entry(entry.key).or_insert(request);
                    }
                } else {
                    retained.push_back(entry);
                }
            }
            self.queue = retained;
            self.append_root(root);
        }
    }
    pub(crate) fn complete_as_full(&mut self, fingerprint: String) {
        self.restore_mark = Some(fingerprint);
    }
    fn step_inner(
        &mut self,
        io: &impl WalkerIo,
        sem: &GlobalIoSemaphore,
        cancel: &AtomicBool,
    ) -> rusqlite::Result<Option<FolderStep>> {
        if cancel.load(Ordering::Relaxed) {
            self.fail_unreported_origins();
            self.queue.clear();
            self.coalesced.clear();
            self.failures += 1;
            return Ok(None);
        }
        self.replenish(io);
        let Some(QueuedDirectory {
            origin,
            path,
            key,
            depth,
        }) = self.queue.pop_front()
        else {
            return Ok(None);
        };
        let path = self
            .coalesced
            .get(&key)
            .map(|r| r.path.clone())
            .unwrap_or(path);
        let mut _changed = 0;
        if depth > search_walker::MAX_DEPTH {
            self.diag.depth_limit_hits += 1;
            self.origin_stats[origin].1.depth_limit_hits += 1;
            self.failures += 1;
        } else if !self.roots[origin].range.contains(&key) {
        } else if io.mark_visited(&path, &mut self.visited[origin]) {
            let actual = if depth == 0 {
                io.restore_casing(&path).unwrap_or_else(|| path.clone())
            } else {
                path.clone()
            };
            self.coalesced.remove(&key);
            let mut diag = ScanDiag::default();
            let listing = search_walker::read_directory(
                &actual,
                sem,
                IoPriority::Low,
                cancel,
                &mut diag,
                &self.common_excluded,
                io,
            )
            .map_err(|_| rusqlite::Error::InvalidQuery)?;
            self.origin_stats[origin].0 += listing.files.len();
            self.origin_stats[origin].1.read_dir_errors += diag.read_dir_errors;
            self.origin_stats[origin].1.entry_errors += diag.entry_errors;
            self.origin_stats[origin].1.file_type_errors += diag.file_type_errors;
            self.origin_stats[origin].1.classification_errors += diag.classification_errors;
            self.origin_stats[origin].1.metadata_errors += diag.metadata_errors;
            self.origin_stats[origin].1.depth_limit_hits += diag.depth_limit_hits;
            self.total_scanned += listing.files.len();
            self.diag.read_dir_errors += diag.read_dir_errors;
            self.diag.entry_errors += diag.entry_errors;
            self.diag.file_type_errors += diag.file_type_errors;
            self.diag.classification_errors += diag.classification_errors;
            self.diag.metadata_errors += diag.metadata_errors;
            self.diag.depth_limit_hits += diag.depth_limit_hits;
            if cancel.load(Ordering::Relaxed) {
                self.fail_unreported_origins();
                self.failures += 1;
                self.queue.clear();
                self.coalesced.clear();
                return Ok(None);
            }
            let files: Vec<_> = listing
                .files
                .into_iter()
                .filter_map(|(candidate, ms)| ms.map(|ms| list_file(candidate, ms)))
                .collect();
            if !listing.readable
                || diag.completeness() != ObservationCompleteness::Complete
                || cancel.load(Ordering::Relaxed)
            {
                self.failures += 1;
                for file in &files {
                    _changed += self.db.upsert_file_protected(file, &self.protected)?;
                }
            } else {
                // Independent roots are present children even when traversal is
                // excluded. Common/internal exclusions were removed by read_directory.
                let children: Vec<_> = listing
                    .subdirs
                    .iter()
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect();
                _changed += self.db.reconcile_directory_protected(
                    &actual,
                    &children,
                    &files,
                    &self.protected,
                )?;
            }
            // Reverse insertion preserves read_dir order while finishing each
            // subtree before the next sibling or independent inner origin.
            for child in listing.subdirs.into_iter().rev() {
                let key = root_key(&child);
                if self.roots[origin].range.contains(&key) {
                    self.queue.push_front(QueuedDirectory {
                        origin,
                        path: child,
                        key,
                        depth: depth + 1,
                    });
                }
            }
        }
        self.replenish(io);
        if self.is_finished() && self.failures == 0 && !cancel.load(Ordering::Relaxed) {
            if let Some(fingerprint) = &self.restore_mark {
                self.db.mark_walked(&self.place, fingerprint)?;
            }
        }
        Ok(Some(FolderStep {
            #[cfg(test)]
            path,
            #[cfg(test)]
            changed: _changed,
        }))
    }
}

fn list_file(c: CandidateFile, ms: i64) -> ListFile {
    ListFile {
        path: c.key,
        real_path: Some(c.abs_path.to_string_lossy().replace('\\', "/")),
        kind: c.kind.index_kind(),
        sig_mtime: c.diff_mtime,
        sig_size: c.diff_size,
        body_mtime_ms: Some(ms),
        body_size: Some(c.file_size),
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ChangeResult {
    Changed(Vec<String>),
    Unchanged,
    Removed(OwnedRange),
    /// Known absence, with no inventory mutation. Only watcher delivery needs comparison.
    Absent(OwnedRange),
    Walk {
        range: OwnedRange,
        path: PathBuf,
    },
    Uncertain,
    Excluded,
}

/// Observe current existence, independently of the watcher's event kind. The
/// added/rename flag only controls whether an existing directory needs a walk.
#[cfg(test)]
pub(crate) fn apply_change(
    db: &FileListDb,
    place: &Path,
    path: &Path,
    added_or_renamed: bool,
    common: &[PathBuf],
    io: &impl WalkerIo,
    casing: &mut crate::path_key::ExistingPathCasingCache,
) -> rusqlite::Result<ChangeResult> {
    apply_change_protected(db, place, path, added_or_renamed, common, &[], io, casing)
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_change_protected(
    db: &FileListDb,
    place: &Path,
    path: &Path,
    added_or_renamed: bool,
    common: &[PathBuf],
    protected: &[String],
    io: &impl WalkerIo,
    casing: &mut crate::path_key::ExistingPathCasingCache,
) -> rusqlite::Result<ChangeResult> {
    apply_change_cancellable(
        db,
        place,
        path,
        added_or_renamed,
        common,
        protected,
        io,
        casing,
        &AtomicBool::new(false),
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_change_cancellable(
    db: &FileListDb,
    place: &Path,
    path: &Path,
    added_or_renamed: bool,
    common: &[PathBuf],
    protected: &[String],
    io: &impl WalkerIo,
    casing: &mut crate::path_key::ExistingPathCasingCache,
    cancel: &AtomicBool,
) -> rusqlite::Result<ChangeResult> {
    macro_rules! writing {
        ($operation:expr) => {{
            if cancel.load(Ordering::SeqCst) {
                return Ok(ChangeResult::Uncertain);
            }
            $operation
        }};
    }
    let key = root_key(path);
    if !contains(&root_key(place), &key) {
        return Ok(ChangeResult::Excluded);
    }
    if protected.iter().any(|p| contains(p, &key)) {
        return Ok(ChangeResult::Excluded);
    }
    let scope = OwnedRange {
        root: key.clone(),
        exclusions: protected.to_vec(),
    };
    let exists = match crate::file_list_observation::observe_presence(place, path, |p| {
        io.try_exists(p)
    }) {
        crate::file_list_observation::Presence::Present => true,
        crate::file_list_observation::Presence::Absent => false,
        crate::file_list_observation::Presence::Uncertain => return Ok(ChangeResult::Uncertain),
    };
    let removed_absent = if !exists {
        writing!(db.delete_range(&scope)?)
    } else {
        0
    };
    if crate::file_list_eligibility::is_excluded(place, path, common) {
        let removed = if exists {
            writing!(db.delete_range(&scope)?)
        } else {
            removed_absent
        };
        return Ok(if removed > 0 {
            ChangeResult::Removed(scope)
        } else if !exists {
            ChangeResult::Absent(scope)
        } else {
            ChangeResult::Excluded
        });
    }
    let actual = if exists {
        casing.restore(path).unwrap_or_else(|| path.to_path_buf())
    } else {
        path.to_path_buf()
    };
    let metadata = if exists {
        match io.path_metadata(&actual) {
            Ok(m) => Some(m),
            Err(_) => return Ok(ChangeResult::Uncertain),
        }
    } else {
        None
    };
    if metadata.as_ref().is_some_and(|m| m.is_dir()) {
        let removed = writing!(db.delete_file(path)?);
        return Ok(if added_or_renamed {
            ChangeResult::Walk {
                range: scope,
                path: path.to_path_buf(),
            }
        } else if removed > 0 {
            ChangeResult::Changed(vec![key])
        } else {
            ChangeResult::Unchanged
        });
    }
    // Resolve affected images from the inventory, never read_dir for a sidecar.
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    if ext.eq_ignore_ascii_case("txt") || ext.eq_ignore_ascii_case("json") {
        // The sidecar may have replaced a directory, including one whose
        // ancestor row was omitted by migration. Still refresh sibling images.
        let removed = if exists {
            writing!(db.delete_range(&scope)?)
        } else {
            removed_absent
        };
        let Some(parent) = path.parent() else {
            return Ok(ChangeResult::Excluded);
        };
        let stem = normalize_path(&path.with_extension(""));
        let mut changed = Vec::new();
        for row in db.directory_images(parent)? {
            if row.path != stem && normalize_path(&Path::new(&row.path).with_extension("")) != stem
            {
                continue;
            }
            let actual = row
                .real_path
                .as_deref()
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(&row.path));
            if let Some(file) = observe_file(&actual, io, casing) {
                if writing!(db.upsert_file_protected(&file, protected)?) > 0 {
                    changed.push(file.path);
                }
            }
        }
        return Ok(if removed > 0 {
            ChangeResult::Removed(scope)
        } else if !exists {
            if changed.is_empty() {
                ChangeResult::Absent(scope)
            } else {
                ChangeResult::Removed(scope)
            }
        } else if changed.is_empty() {
            ChangeResult::Unchanged
        } else {
            ChangeResult::Changed(changed)
        });
    }
    if !exists {
        return Ok(if removed_absent > 0 {
            ChangeResult::Removed(scope)
        } else {
            ChangeResult::Absent(scope)
        });
    }
    let path = actual.as_path();
    let metadata = metadata.expect("existing path was observed above");
    let Some(kind) = search_walker::inventory_kind(path) else {
        return Ok(if writing!(db.delete_range(&scope)?) > 0 {
            ChangeResult::Removed(scope)
        } else {
            ChangeResult::Excluded
        });
    };
    if !metadata.is_file() {
        return Ok(ChangeResult::Excluded);
    }
    let (candidate, ms) = search_walker::candidate_from_metadata(
        path,
        kind,
        &metadata,
        true,
        &mut ScanDiag::default(),
    );
    let Some(ms) = ms else {
        return Ok(ChangeResult::Uncertain);
    };
    let file = list_file(candidate, ms);
    let removed_scope = db.has_descendants(&key)?;
    let changed = writing!(db.upsert_file_protected(&file, protected)?);
    Ok(if removed_scope && changed > 0 {
        ChangeResult::Removed(scope)
    } else if changed > 0 {
        ChangeResult::Changed(vec![file.path])
    } else {
        ChangeResult::Unchanged
    })
}

fn observe_file(
    path: &Path,
    io: &impl WalkerIo,
    casing: &mut crate::path_key::ExistingPathCasingCache,
) -> Option<ListFile> {
    let actual = casing.restore(path).unwrap_or_else(|| path.to_path_buf());
    let path = actual.as_path();
    let metadata = io.path_metadata(path).ok()?;
    if !metadata.is_file() {
        return None;
    }
    let kind = search_walker::inventory_kind(path)?;
    let (candidate, ms) = search_walker::candidate_from_metadata(
        path,
        kind,
        &metadata,
        true,
        &mut ScanDiag::default(),
    );
    Some(list_file(candidate, ms?))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::search_walker::FsWalkerIo;
    use std::{cell::RefCell, fs, io};
    #[derive(Default)]
    pub(crate) enum Fault {
        #[default]
        None,
        Read(PathBuf),
        Entry(PathBuf),
        Type(PathBuf),
        Metadata(PathBuf),
        Classification(PathBuf),
        Exists(PathBuf),
        Visited(PathBuf),
        Alias {
            path: PathBuf,
            target: PathBuf,
        },
    }
    #[derive(Default)]
    pub(crate) struct CountingIo {
        pub reads: RefCell<Vec<PathBuf>>,
        pub restores: RefCell<Vec<PathBuf>>,
        pub fault: Fault,
    }
    fn same(a: &Path, b: &Path) -> bool {
        root_key(a) == root_key(b)
    }
    #[test]
    fn depth_first_preserves_siblings_and_inner_before_outer_origin_order_with_cached_keys() {
        #[derive(Default)]
        struct OrderedIo {
            reads: RefCell<Vec<PathBuf>>,
        }
        impl WalkerIo for OrderedIo {
            type Entries = std::vec::IntoIter<io::Result<fs::DirEntry>>;
            fn read_dir(&self, p: &Path) -> io::Result<Self::Entries> {
                self.reads.borrow_mut().push(p.to_path_buf());
                let mut entries = fs::read_dir(p)?.collect::<io::Result<Vec<_>>>()?;
                entries.sort_by_key(|e| e.path());
                Ok(entries.into_iter().map(Ok).collect::<Vec<_>>().into_iter())
            }
            fn file_type(&self, e: &fs::DirEntry) -> io::Result<fs::FileType> {
                e.file_type()
            }
            fn metadata(&self, e: &fs::DirEntry) -> io::Result<fs::Metadata> {
                e.metadata()
            }
        }
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        let inner = root.join("inner");
        for directory in [root.join("a/deep"), root.join("b/deep"), inner.join("deep")] {
            fs::create_dir_all(directory).unwrap();
        }
        let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
        let mut session = ScanSession::begin(
            &db,
            &root,
            vec![
                origin(&root, &inner, vec![]),
                origin(&root, &root, vec![root_key(&inner)]),
            ],
            vec![],
            WalkExtent::Full {
                fingerprint: "f".into(),
            },
        )
        .unwrap();
        let io = OrderedIo::default();
        let sem = GlobalIoSemaphore::new(1);
        let cancel = AtomicBool::new(false);
        while session.step(&io, &sem, &cancel).unwrap().is_some() {
            assert!(
                session
                    .queue
                    .iter()
                    .all(|entry| entry.key == root_key(&entry.path))
            );
        }
        let expected = [
            inner.clone(),
            inner.join("deep"),
            root.clone(),
            root.join("a"),
            root.join("a/deep"),
            root.join("b"),
            root.join("b/deep"),
        ];
        assert_eq!(
            io.reads
                .borrow()
                .iter()
                .map(|p| root_key(p))
                .collect::<Vec<_>>(),
            expected.iter().map(|p| root_key(p)).collect::<Vec<_>>()
        );
    }
    #[test]
    fn children_keep_listed_spelling_without_repeating_parent_casing_probes() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("MiXeD");
        fs::create_dir_all(root.join("Child/Deep")).unwrap();
        let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
        let io = CountingIo::default();
        let mut scan = ScanSession::begin(
            &db,
            &root,
            vec![origin(&root, &root, vec![])],
            vec![],
            WalkExtent::Full {
                fingerprint: "f".into(),
            },
        )
        .unwrap();
        drain(&mut scan, &io);
        assert_eq!(io.reads.borrow().len(), 3);
        assert_eq!(io.restores.borrow().len(), 1);
    }
    #[test]
    fn casing_restoration_failure_falls_back_to_the_supplied_path() {
        let cwd = std::env::current_dir().unwrap();
        let temp = tempfile::tempdir_in(&cwd).unwrap();
        let relative = temp.path().strip_prefix(&cwd).unwrap();
        let image = relative.join("image.jpg");
        fs::write(&image, b"image").unwrap();
        let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
        let mut cache = crate::path_key::ExistingPathCasingCache::default();
        assert!(cache.restore(&image).is_none());
        assert!(matches!(
            apply_change(&db, relative, &image, false, &[], &FsWalkerIo, &mut cache).unwrap(),
            ChangeResult::Changed(_)
        ));
    }

    #[test]
    fn registered_drive_root_is_read_as_absolute_and_casing_is_restored_only_at_origin() {
        #[derive(Default)]
        struct DriveIo {
            reads: RefCell<Vec<PathBuf>>,
            restores: RefCell<Vec<PathBuf>>,
        }
        impl WalkerIo for DriveIo {
            type Entries = std::vec::IntoIter<io::Result<fs::DirEntry>>;
            fn read_dir(&self, p: &Path) -> io::Result<Self::Entries> {
                self.reads.borrow_mut().push(p.to_path_buf());
                Ok(vec![].into_iter())
            }
            fn file_type(&self, _: &fs::DirEntry) -> io::Result<fs::FileType> {
                unreachable!()
            }
            fn metadata(&self, _: &fs::DirEntry) -> io::Result<fs::Metadata> {
                unreachable!()
            }
            fn mark_visited(&self, p: &Path, v: &mut HashSet<String>) -> bool {
                v.insert(root_key(p))
            }
            fn restore_casing(&self, p: &Path) -> Option<PathBuf> {
                self.restores.borrow_mut().push(p.to_path_buf());
                None
            }
        }
        let temp = tempfile::tempdir().unwrap();
        let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
        let path = Path::new("D:\\");
        let places = crate::file_list_places::plan_places(
            &[crate::file_list_places::ListTarget {
                favorite_id: uuid::Uuid::nil(),
                path: path.to_path_buf(),
                wants_list: true,
                wants_similar_watch: false,
            }],
            &[],
            |_| false,
        );
        assert_eq!(places.list[0].path, path);
        let mut s = ScanSession::begin(
            &db,
            path,
            places.walks,
            vec![],
            WalkExtent::Full {
                fingerprint: "f".into(),
            },
        )
        .unwrap();
        let io = DriveIo::default();
        drain(&mut s, &io);
        assert_eq!(io.reads.borrow().as_slice(), &[path.to_path_buf()]);
        assert_eq!(io.restores.borrow().len(), 1);
    }

    #[test]
    fn deleted_sidecar_named_folder_is_removed_and_internal_ancestors_above_place_are_allowed() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("._registered");
        fs::create_dir(&root).unwrap();
        let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
        let image = root.join("ok.jpg");
        fs::write(&image, b"image").unwrap();
        let mut cache = crate::path_key::ExistingPathCasingCache::default();
        assert!(matches!(
            apply_change(&db, &root, &image, false, &[], &FsWalkerIo, &mut cache).unwrap(),
            ChangeResult::Changed(_)
        ));
        for name in ["gone.txt", "gone.json"] {
            let path = root.join(name);
            seed(&db, &path.join("old.jpg"));
            assert!(matches!(
                apply_change(&db, &root, &path, false, &[], &FsWalkerIo, &mut cache).unwrap(),
                ChangeResult::Removed(_)
            ));
            assert!(db.read_range(&scope(&path)).unwrap().is_empty());
        }
        let apple = root.join("._hidden");
        fs::create_dir(&apple).unwrap();
        let hidden = apple.join("no.jpg");
        fs::write(&hidden, b"image").unwrap();
        assert_eq!(
            apply_change(&db, &root, &hidden, true, &[], &FsWalkerIo, &mut cache).unwrap(),
            ChangeResult::Excluded
        );
    }
    fn denied<T>() -> io::Result<T> {
        Err(io::Error::from(io::ErrorKind::PermissionDenied))
    }
    impl WalkerIo for CountingIo {
        type Entries = std::vec::IntoIter<io::Result<fs::DirEntry>>;
        fn restore_casing(&self, path: &Path) -> Option<PathBuf> {
            self.restores.borrow_mut().push(path.to_path_buf());
            crate::path_key::ExistingPathCasingCache::default().restore(path)
        }
        fn read_dir(&self, path: &Path) -> io::Result<Self::Entries> {
            self.reads.borrow_mut().push(path.to_path_buf());
            if matches!(&self.fault, Fault::Read(p) if same(p,path)) {
                return denied();
            }
            let mut entries: Vec<_> = fs::read_dir(path)?.collect();
            if matches!(&self.fault, Fault::Entry(p) if same(p,path)) {
                entries.push(denied());
            }
            Ok(entries.into_iter())
        }
        fn file_type(&self, e: &fs::DirEntry) -> io::Result<fs::FileType> {
            if matches!(&self.fault, Fault::Type(p) if same(p,&e.path())) {
                denied()
            } else {
                e.file_type()
            }
        }
        fn metadata(&self, e: &fs::DirEntry) -> io::Result<fs::Metadata> {
            self.path_metadata(&e.path())
        }
        fn path_metadata(&self, p: &Path) -> io::Result<fs::Metadata> {
            if matches!(&self.fault, Fault::Metadata(q) if same(q,p)) {
                denied()
            } else {
                fs::metadata(p)
            }
        }
        fn try_exists(&self, p: &Path) -> io::Result<bool> {
            if matches!(&self.fault, Fault::Exists(q) if same(q,p)) {
                denied()
            } else {
                p.try_exists()
            }
        }
        fn classify(
            &self,
            e: &fs::DirEntry,
            t: &fs::FileType,
        ) -> io::Result<crate::fs_entry::DirEntryKind> {
            if matches!(&self.fault, Fault::Classification(p) if same(p,&e.path())) {
                denied()
            } else {
                crate::fs_entry::try_classify_dir_entry(e, t)
            }
        }
        fn mark_visited(&self, p: &Path, v: &mut HashSet<String>) -> bool {
            if matches!(&self.fault, Fault::Visited(q) if same(q,p)) {
                false
            } else if let Fault::Alias { path, target } = &self.fault {
                crate::fs_entry::mark_directory_visited(if same(path, p) { target } else { p }, v)
            } else {
                crate::fs_entry::mark_directory_visited(p, v)
            }
        }
    }
    fn scope(p: &Path) -> OwnedRange {
        OwnedRange {
            root: root_key(p),
            exclusions: vec![],
        }
    }
    fn origin(place: &Path, root: &Path, exclusions: Vec<String>) -> WalkRoot {
        WalkRoot {
            path: root.to_path_buf(),
            place: root_key(place),
            range: OwnedRange {
                root: root_key(root),
                exclusions,
            },
        }
    }
    fn seed(db: &FileListDb, p: &Path) {
        db.upsert_file(&ListFile {
            path: normalize_path(p),
            real_path: None,
            kind: crate::fts_index::IndexKind::Image,
            sig_mtime: 1,
            sig_size: 1,
            body_mtime_ms: None,
            body_size: None,
        })
        .unwrap();
    }
    fn drain(s: &mut ScanSession<'_>, io: &impl WalkerIo) {
        let sem = GlobalIoSemaphore::new(1);
        let cancel = AtomicBool::new(false);
        while let Some(step) = s.step(io, &sem, &cancel).unwrap() {
            assert!(!step.path.as_os_str().is_empty());
            let _ = step.changed;
        }
    }

    #[test]
    fn independent_children_retained_common_and_internal_children_removed() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        fs::create_dir(&root).unwrap();
        let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
        let children = [
            root.join("inner"),
            root.join("linked"),
            root.join("excluded"),
            root.join(crate::fs_entry::PORTABLE_METADATA_BUNDLE_DIRNAME),
        ];
        for child in &children {
            fs::create_dir(child).unwrap();
            seed(&db, &child.join("keep.jpg"));
        }
        let io = CountingIo::default();
        let mut scan = ScanSession::begin(
            &db,
            &root,
            vec![origin(
                &root,
                &root,
                children[..2].iter().map(|p| root_key(p)).collect(),
            )],
            vec![children[2].clone()],
            WalkExtent::Full {
                fingerprint: "f".into(),
            },
        )
        .unwrap();
        drain(&mut scan, &io);
        assert_eq!(
            io.reads
                .borrow()
                .iter()
                .map(|p| root_key(p))
                .collect::<Vec<_>>(),
            vec![root_key(&root)]
        );
        for (i, child) in children.iter().enumerate() {
            assert_eq!(
                db.read_range(&scope(child)).unwrap().len(),
                usize::from(i < 2)
            );
        }
        assert_eq!(db.walked(&root).unwrap().as_deref(), Some("f"));
    }

    #[test]
    fn unreadable_visited_and_depth_limited_children_keep_their_rows() {
        for mode in 0..3 {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().join("root");
            let child = root.join("child");
            fs::create_dir_all(&child).unwrap();
            let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
            seed(&db, &child.join("keep.jpg"));
            let io = CountingIo {
                fault: if mode == 0 {
                    Fault::Read(child.clone())
                } else if mode == 1 {
                    Fault::Visited(child.clone())
                } else {
                    Fault::None
                },
                ..Default::default()
            };
            let mut scan = ScanSession::begin(
                &db,
                &root,
                vec![origin(&root, &root, vec![])],
                vec![],
                WalkExtent::Full {
                    fingerprint: "f".into(),
                },
            )
            .unwrap();
            scan.step(&io, &GlobalIoSemaphore::new(1), &AtomicBool::new(false))
                .unwrap();
            if mode == 2 {
                scan.queue.front_mut().unwrap().depth = 41;
            }
            drain(&mut scan, &io);
            assert_eq!(db.read_range(&scope(&child)).unwrap().len(), 1);
            assert_eq!(scan.failures == 0, mode == 1);
        }
    }

    #[test]
    fn incomplete_entry_type_classification_metadata_and_unreadable_root_never_prune() {
        for mode in 0..5 {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().join("root");
            fs::create_dir(&root).unwrap();
            let image = root.join("a.jpg");
            fs::write(&image, b"image").unwrap();
            let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
            seed(&db, &root.join("old.jpg"));
            let fault = match mode {
                0 => Fault::Read(root.clone()),
                1 => Fault::Entry(root.clone()),
                2 => Fault::Type(image.clone()),
                3 => Fault::Classification(image.clone()),
                _ => Fault::Metadata(image),
            };
            let io = CountingIo {
                fault,
                ..Default::default()
            };
            db.mark_walked(&root, "before").unwrap();
            let mut scan = ScanSession::begin(
                &db,
                &root,
                vec![origin(&root, &root, vec![])],
                vec![],
                WalkExtent::Full {
                    fingerprint: "after".into(),
                },
            )
            .unwrap();
            drain(&mut scan, &io);
            assert!(
                db.read_range(&scope(&root))
                    .unwrap()
                    .iter()
                    .any(|r| r.path.ends_with("/old.jpg"))
            );
            assert!(db.walked(&root).unwrap().is_none());
        }
    }

    #[test]
    fn full_partial_cancel_drop_and_write_failure_marks() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        let child = root.join("child");
        fs::create_dir_all(&child).unwrap();
        let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
        let roots = vec![origin(&root, &child, vec![])];
        let mut partial =
            ScanSession::begin(&db, &root, roots.clone(), vec![], WalkExtent::Partial).unwrap();
        drain(&mut partial, &FsWalkerIo);
        assert!(db.walked(&root).unwrap().is_none());
        db.mark_walked(&root, "old").unwrap();
        let mut partial =
            ScanSession::begin(&db, &root, roots.clone(), vec![], WalkExtent::Partial).unwrap();
        assert!(db.walked(&root).unwrap().is_none());
        drain(&mut partial, &FsWalkerIo);
        assert_eq!(db.walked(&root).unwrap().as_deref(), Some("old"));
        drop(ScanSession::begin(&db, &root, roots.clone(), vec![], WalkExtent::Partial).unwrap());
        assert!(db.walked(&root).unwrap().is_none());
        db.mark_walked(&root, "old").unwrap();
        let mut cancelled =
            ScanSession::begin(&db, &root, roots.clone(), vec![], WalkExtent::Partial).unwrap();
        cancelled
            .step(
                &FsWalkerIo,
                &GlobalIoSemaphore::new(1),
                &AtomicBool::new(true),
            )
            .unwrap();
        assert!(db.walked(&root).unwrap().is_none());
        db.mark_walked(&root, "old").unwrap();
        db.write(|tx|tx.execute_batch("CREATE TRIGGER deny_folder BEFORE INSERT ON folders BEGIN SELECT RAISE(FAIL,'test'); END;")).unwrap();
        let mut failed =
            ScanSession::begin(&db, &root, roots, vec![], WalkExtent::Partial).unwrap();
        assert!(
            failed
                .step(
                    &FsWalkerIo,
                    &GlobalIoSemaphore::new(1),
                    &AtomicBool::new(false)
                )
                .is_err()
        );
        assert!(db.walked(&root).unwrap().is_none());
    }

    #[test]
    fn per_root_visited_sets_reset_and_each_step_reads_one_folder() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        let child = root.join("child");
        fs::create_dir_all(&child).unwrap();
        fs::write(child.join("a.jpg"), b"image").unwrap();
        let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
        let io = CountingIo::default();
        let mut scan = ScanSession::begin(
            &db,
            &root,
            vec![
                origin(&root, &root, vec![root_key(&child)]),
                origin(&root, &child, vec![]),
                origin(&root, &child, vec![]),
            ],
            vec![],
            WalkExtent::Full {
                fingerprint: "f".into(),
            },
        )
        .unwrap();
        let sem = GlobalIoSemaphore::new(1);
        let cancel = AtomicBool::new(false);
        while {
            let before = io.reads.borrow().len();
            let more = scan.step(&io, &sem, &cancel).unwrap().is_some();
            assert!(io.reads.borrow().len() <= before + 1);
            more
        } {}
        assert_eq!(io.reads.borrow().len(), 2);
        assert_eq!(db.read_range(&scope(&root)).unwrap().len(), 1);
    }

    #[test]
    fn change_sidecar_folder_rename_delete_and_internal_staging() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        fs::create_dir(&root).unwrap();
        let image = root.join("a.jpg");
        fs::write(&image, b"image").unwrap();
        let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
        let io = CountingIo::default();
        assert!(matches!(
            apply_change(
                &db,
                &root,
                &image,
                false,
                &[],
                &io,
                &mut crate::path_key::ExistingPathCasingCache::default()
            )
            .unwrap(),
            ChangeResult::Changed(_)
        ));
        assert_eq!(
            apply_change(
                &db,
                &root,
                &image,
                false,
                &[],
                &io,
                &mut crate::path_key::ExistingPathCasingCache::default()
            )
            .unwrap(),
            ChangeResult::Unchanged
        );
        let side = root.join("a.jpg.txt");
        fs::write(&side, b"caption").unwrap();
        assert!(matches!(
            apply_change(
                &db,
                &root,
                &side,
                false,
                &[],
                &io,
                &mut crate::path_key::ExistingPathCasingCache::default()
            )
            .unwrap(),
            ChangeResult::Changed(_)
        ));
        let with_side = db.read_range(&scope(&root)).unwrap().pop().unwrap();
        fs::remove_file(&side).unwrap();
        apply_change(
            &db,
            &root,
            &side,
            false,
            &[],
            &io,
            &mut crate::path_key::ExistingPathCasingCache::default(),
        )
        .unwrap();
        assert_ne!(
            db.read_range(&scope(&root)).unwrap()[0].sig_size,
            with_side.sig_size
        );
        let folder = root.join("folder");
        fs::create_dir(&folder).unwrap();
        assert_eq!(
            apply_change(
                &db,
                &root,
                &folder,
                false,
                &[],
                &io,
                &mut crate::path_key::ExistingPathCasingCache::default()
            )
            .unwrap(),
            ChangeResult::Unchanged
        );
        assert!(matches!(
            apply_change(
                &db,
                &root,
                &folder,
                true,
                &[],
                &io,
                &mut crate::path_key::ExistingPathCasingCache::default()
            )
            .unwrap(),
            ChangeResult::Walk { .. }
        ));
        let new = folder.join("a.jpg");
        fs::rename(&image, &new).unwrap();
        apply_change(
            &db,
            &root,
            &image,
            false,
            &[],
            &io,
            &mut crate::path_key::ExistingPathCasingCache::default(),
        )
        .unwrap();
        apply_change(
            &db,
            &root,
            &new,
            true,
            &[],
            &io,
            &mut crate::path_key::ExistingPathCasingCache::default(),
        )
        .unwrap();
        let staging = root.join(format!(".miv-book-delete-{}", uuid::Uuid::new_v4()));
        fs::rename(&folder, &staging).unwrap();
        assert!(matches!(
            apply_change(
                &db,
                &root,
                &folder,
                false,
                &[],
                &io,
                &mut crate::path_key::ExistingPathCasingCache::default()
            )
            .unwrap(),
            ChangeResult::Removed(_)
        ));
        assert_eq!(
            apply_change(
                &db,
                &root,
                &staging,
                true,
                &[],
                &io,
                &mut crate::path_key::ExistingPathCasingCache::default()
            )
            .unwrap(),
            ChangeResult::Excluded
        );
        assert!(db.read_range(&scope(&root)).unwrap().is_empty());
        assert!(io.reads.borrow().is_empty());
    }

    #[test]
    fn changes_with_unavailable_root_or_uncertain_existence_preserve_inventory() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        fs::create_dir(&root).unwrap();
        let missing = root.join("old.jpg");
        let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
        seed(&db, &missing);
        for fault in [Fault::Exists(root.clone()), Fault::Exists(missing.clone())] {
            let io = CountingIo {
                fault,
                ..Default::default()
            };
            assert_eq!(
                apply_change(
                    &db,
                    &root,
                    &missing,
                    false,
                    &[],
                    &io,
                    &mut crate::path_key::ExistingPathCasingCache::default()
                )
                .unwrap(),
                ChangeResult::Uncertain
            );
            assert_eq!(db.read_range(&scope(&root)).unwrap().len(), 1);
        }
        fs::remove_dir(&root).unwrap();
        assert_eq!(
            apply_change(
                &db,
                &root,
                &missing,
                false,
                &[],
                &FsWalkerIo,
                &mut crate::path_key::ExistingPathCasingCache::default()
            )
            .unwrap(),
            ChangeResult::Uncertain
        );
        assert_eq!(db.read_range(&scope(&root)).unwrap().len(), 1);
    }

    #[test]
    fn changes_between_steps_and_recursive_folder_move_use_current_filesystem_state() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        let deep = root.join("old/deep");
        fs::create_dir_all(&deep).unwrap();
        fs::write(deep.join("a.jpg"), b"image").unwrap();
        let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
        let roots = vec![origin(&root, &root, vec![])];
        let sem = GlobalIoSemaphore::new(1);
        let cancel = AtomicBool::new(false);
        let mut initial = ScanSession::begin(
            &db,
            &root,
            roots.clone(),
            vec![],
            WalkExtent::Full {
                fingerprint: "f".into(),
            },
        )
        .unwrap();
        drain(&mut initial, &FsWalkerIo);
        let mut running = ScanSession::begin(
            &db,
            &root,
            roots,
            vec![],
            WalkExtent::Full {
                fingerprint: "f".into(),
            },
        )
        .unwrap();
        running.step(&FsWalkerIo, &sem, &cancel).unwrap();
        let added = root.join("new.jpg");
        fs::write(&added, b"new").unwrap();
        apply_change(
            &db,
            &root,
            &added,
            false,
            &[],
            &FsWalkerIo,
            &mut crate::path_key::ExistingPathCasingCache::default(),
        )
        .unwrap();
        fs::remove_file(deep.join("a.jpg")).unwrap();
        apply_change(
            &db,
            &root,
            &deep.join("a.jpg"),
            false,
            &[],
            &FsWalkerIo,
            &mut crate::path_key::ExistingPathCasingCache::default(),
        )
        .unwrap();
        drain(&mut running, &FsWalkerIo);
        assert_eq!(db.read_range(&scope(&root)).unwrap().len(), 1);
        fs::write(deep.join("b.jpg"), b"image").unwrap();
        fs::rename(root.join("old"), root.join("moved")).unwrap();
        apply_change(
            &db,
            &root,
            &root.join("old"),
            false,
            &[],
            &FsWalkerIo,
            &mut crate::path_key::ExistingPathCasingCache::default(),
        )
        .unwrap();
        let ChangeResult::Walk { range, path: _ } = apply_change(
            &db,
            &root,
            &root.join("moved"),
            true,
            &[],
            &FsWalkerIo,
            &mut crate::path_key::ExistingPathCasingCache::default(),
        )
        .unwrap() else {
            panic!("directory addition must request a walk")
        };
        let mut partial = ScanSession::begin(
            &db,
            &root,
            vec![WalkRoot {
                path: root.join("moved"),
                place: root_key(&root),
                range,
            }],
            vec![],
            WalkExtent::Partial,
        )
        .unwrap();
        let io = CountingIo::default();
        drain(&mut partial, &io);
        assert_eq!(db.read_range(&scope(&root)).unwrap().len(), 2);
        assert_eq!(io.reads.borrow().len(), 2);
        assert_eq!(db.walked(&root).unwrap().as_deref(), Some("f"));
    }

    #[test]
    fn directory_file_transitions_and_sidecar_named_directory() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        fs::create_dir(&root).unwrap();
        let path = root.join("item.jpg");
        fs::create_dir(&path).unwrap();
        let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
        seed(&db, &path.join("old.jpg"));
        fs::remove_dir(&path).unwrap();
        fs::write(&path, b"image").unwrap();
        apply_change(
            &db,
            &root,
            &path,
            true,
            &[],
            &FsWalkerIo,
            &mut crate::path_key::ExistingPathCasingCache::default(),
        )
        .unwrap();
        assert_eq!(db.read_range(&scope(&root)).unwrap().len(), 1);
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(matches!(
            apply_change(
                &db,
                &root,
                &path,
                true,
                &[],
                &FsWalkerIo,
                &mut crate::path_key::ExistingPathCasingCache::default()
            )
            .unwrap(),
            ChangeResult::Walk { .. }
        ));
        assert!(db.read_range(&scope(&root)).unwrap().is_empty());
        let txt = root.join("folder.txt");
        fs::create_dir(&txt).unwrap();
        assert!(matches!(
            apply_change(
                &db,
                &root,
                &txt,
                true,
                &[],
                &FsWalkerIo,
                &mut crate::path_key::ExistingPathCasingCache::default()
            )
            .unwrap(),
            ChangeResult::Walk { .. }
        ));
    }

    #[test]
    fn an_alias_elsewhere_does_not_suppress_an_independent_root() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        let child = root.join("inner");
        let alias = root.join("alias");
        fs::create_dir_all(&child).unwrap();
        fs::create_dir(&alias).unwrap();
        for directory in [&child, &alias] {
            fs::write(directory.join("a.jpg"), b"image").unwrap();
        }
        let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
        let io = CountingIo {
            fault: Fault::Alias {
                path: alias.clone(),
                target: child.clone(),
            },
            ..Default::default()
        };
        let mut session = ScanSession::begin(
            &db,
            &root,
            vec![
                origin(&root, &root, vec![root_key(&child)]),
                origin(&root, &child, vec![]),
            ],
            vec![],
            WalkExtent::Full {
                fingerprint: "f".into(),
            },
        )
        .unwrap();
        drain(&mut session, &io);
        assert_eq!(db.read_range(&scope(&root)).unwrap().len(), 2);
        assert_eq!(io.reads.borrow().len(), 3);
    }

    #[cfg(windows)]
    #[test]
    fn case_only_rename_keeps_latest_spelling_in_both_event_orders() {
        for old_first in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let image = temp.path().join("before.JPG");
            let db = FileListDb::open_at(&temp.path().join("list.db")).unwrap();
            fs::write(&image, b"image").unwrap();
            apply_change(
                &db,
                temp.path(),
                &image,
                true,
                &[],
                &FsWalkerIo,
                &mut crate::path_key::ExistingPathCasingCache::default(),
            )
            .unwrap();
            let renamed = temp.path().join("BEFORE.jpg");
            fs::rename(&image, &renamed).unwrap();
            let order = if old_first {
                [&image, &renamed]
            } else {
                [&renamed, &image]
            };
            for path in order {
                apply_change(
                    &db,
                    temp.path(),
                    path,
                    false,
                    &[],
                    &FsWalkerIo,
                    &mut crate::path_key::ExistingPathCasingCache::default(),
                )
                .unwrap();
            }
            let rows = db.read_range(&scope(temp.path())).unwrap();
            assert_eq!(rows.len(), 1);
            assert!(rows[0].real_path.as_ref().unwrap().ends_with("/BEFORE.jpg"));
        }
    }
    include!("file_list_scan_review_tests.rs");
}
