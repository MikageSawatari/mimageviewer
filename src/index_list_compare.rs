//! Bounded comparison of one index ownership scope with the independent inventory.
use crate::{
    ai_caption_db::CaptionDb,
    file_list_db::{FileListDb, ListStamp},
    fts_index::IndexKind,
    fts_meta::{FtsMetaDb, RangeFileStamp},
    index_candidate::{self, CandidateObservation, DeleteDecision},
    ingest_worker::IngestStats,
    metadata_ownership::{OwnedRange, contains, root_key},
    path_key::ExistingPathCasingCache,
    search_walker::{CandidateFile, WalkerIo},
};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    ops::ControlFlow,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
/// A rebuild must never be reserved for an independent inventory failure.
#[derive(Debug)]
pub(crate) enum CompareError {
    Inventory(rusqlite::Error),
    IndexMetadata(rusqlite::Error),
    DerivedText(rusqlite::Error),
    ApplyAlreadyReported(tantivy::TantivyError),
}
impl std::fmt::Display for CompareError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Inventory(e) => write!(f, "inventory: {e}"),
            Self::IndexMetadata(e) => write!(f, "index metadata: {e}"),
            Self::DerivedText(e) => write!(f, "derived text: {e}"),
            Self::ApplyAlreadyReported(e) => write!(f, "apply: {e}"),
        }
    }
}
impl std::error::Error for CompareError {}
impl From<rusqlite::Error> for CompareError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Inventory(e)
    }
}
impl CompareError {
    pub(crate) fn report(&self, writer: &crate::fts_writer_dispatcher::FtsWriterDispatcher) {
        match self {
            Self::IndexMetadata(e) => writer.report_failure("index comparison metadata read", e),
            Self::DerivedText(e) => writer.report_failure("index comparison derived text read", e),
            Self::Inventory(_) | Self::ApplyAlreadyReported(_) => {}
        }
    }
}

pub(crate) const BATCH: usize = 500;

/// The exact legacy walker comparison, including owner/root and failed status.
pub(crate) fn stamp_matches(
    row: &RangeFileStamp,
    kind: IndexKind,
    mtime: i64,
    size: i64,
    id: uuid::Uuid,
    root: &str,
) -> bool {
    row.status == 0
        && row.kind == kind
        && row.favorite_id == id.to_string()
        && root_key(Path::new(&row.favorite_root)) == root
        && row.mtime == mtime
        && row.file_size == size
}
pub(crate) fn intersection(a: &OwnedRange, b: &OwnedRange) -> Option<OwnedRange> {
    let root = if contains(&a.root, &b.root) {
        b.root.clone()
    } else if contains(&b.root, &a.root) {
        a.root.clone()
    } else {
        return None;
    };
    let range = OwnedRange {
        root,
        exclusions: a
            .exclusions
            .iter()
            .chain(&b.exclusions)
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect(),
    };
    range.contains(&range.root).then_some(range)
}
#[derive(Default, Debug)]
pub(crate) struct CompareResult {
    /// Number of differing inventory rows at comparison start, before any batch is applied.
    pub total_reread: usize,
    pub reread: usize,
    pub failed: usize,
    /// The apply transaction itself failed; unlike an individual bad file, stop submissions.
    pub apply_failed: bool,
    pub deleted: usize,
    pub skipped: usize,
    pub recheck_paths: BTreeSet<PathBuf>,
    pub cancelled: bool,
}
pub(crate) struct CompareScope<'a> {
    pub owned: &'a OwnedRange,
    pub changed: &'a OwnedRange,
    pub favorite_id: uuid::Uuid,
    pub favorite_root: &'a Path,
    pub list_place: &'a Path,
    pub gate: Option<&'a crate::activity_gate::ActivityGate>,
    pub captions: Option<&'a CaptionDb>,
    pub keep_existing_books: bool,
    pub observed_books: Option<&'a HashSet<String>>,
    pub cancel: &'a AtomicBool,
}

#[cfg(test)]
pub(crate) fn compare<E: std::fmt::Display>(
    list: &FileListDb,
    meta: &FtsMetaDb,
    scope: CompareScope<'_>,
    io: &impl WalkerIo,
    apply: impl FnMut(Vec<CandidateFile>, Vec<String>) -> Result<IngestStats, E>,
) -> Result<CompareResult, CompareError> {
    compare_with_total(list, meta, scope, io, |_| {}, apply)
}

/// Publish the whole inventory reread count before the first 500-row batch.
/// The feed uses it as the denominator of the overall ingest progress.
pub(crate) fn compare_with_total<E: std::fmt::Display>(
    list: &FileListDb,
    meta: &FtsMetaDb,
    scope: CompareScope<'_>,
    io: &impl WalkerIo,
    mut total: impl FnMut(usize),
    mut apply: impl FnMut(Vec<CandidateFile>, Vec<String>) -> Result<IngestStats, E>,
) -> Result<CompareResult, CompareError> {
    let mut result = CompareResult::default();
    let empty_owned = !scope.owned.contains(&scope.owned.root);
    let physical = OwnedRange {
        root: scope.owned.root.clone(),
        exclusions: vec![],
    };
    let physical_changed = OwnedRange {
        root: scope.changed.root.clone(),
        exclusions: vec![],
    };
    let (owned, changed) = if empty_owned {
        (&physical, &physical_changed)
    } else {
        (scope.owned, scope.changed)
    };
    let Some(range) = intersection(owned, changed) else {
        return Ok(result);
    };
    if scope.cancel.load(Ordering::Relaxed) {
        result.cancelled = true;
        return Ok(result);
    }
    let favorite_key = root_key(scope.favorite_root);
    let mut remaining: HashMap<_, _> = meta
        .list_range_files(&range)
        .map_err(CompareError::IndexMetadata)?
        .into_iter()
        .map(|r| (r.path.clone(), r))
        .collect();
    let inventory_range = if empty_owned { scope.owned } else { &range };
    // Keep the metadata map intact during the count; buffer no inventory rows.
    list.visit_range_until(inventory_range, |stamp| {
        if scope.cancel.load(Ordering::Relaxed) {
            result.cancelled = true;
            return ControlFlow::Break(());
        }
        if !remaining.get(&stamp.path).is_some_and(|r| {
            stamp_matches(
                r,
                stamp.kind,
                stamp.sig_mtime,
                stamp.sig_size,
                scope.favorite_id,
                &favorite_key,
            )
        }) {
            result.total_reread += 1;
        }
        ControlFlow::Continue(())
    })?;
    total(result.total_reread);
    if result.cancelled {
        return Ok(result);
    }
    let mut batch = Vec::with_capacity(BATCH);
    let mut error = None;
    let mut running = true;
    list.visit_range_until(inventory_range, |stamp| {
        if scope.cancel.load(Ordering::Relaxed) {
            result.cancelled = true;
            return ControlFlow::Break(());
        }
        let old = remaining.remove(&stamp.path);
        if !old.as_ref().is_some_and(|r| {
            stamp_matches(
                r,
                stamp.kind,
                stamp.sig_mtime,
                stamp.sig_size,
                scope.favorite_id,
                &favorite_key,
            )
        }) {
            batch.push(stamp);
        }
        if batch.len() == BATCH {
            match reread(list, &mut batch, &scope, io, &mut result, &mut apply) {
                Ok(ok) => running = ok,
                Err(e) => {
                    error = Some(e);
                    running = false;
                }
            }
        }
        if running {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        }
    })?;
    if let Some(error) = error {
        return Err(error);
    }
    if running && !batch.is_empty() {
        running = reread(list, &mut batch, &scope, io, &mut result, &mut apply)?;
    }
    let excluded: Vec<_> = scope.owned.exclusions.iter().map(PathBuf::from).collect();
    let mut candidates = Vec::new();
    let mut deletes = Vec::new();
    let mut cache = ExistingPathCasingCache::default();
    let mut presence = crate::file_list_observation::ComparePresence::default();
    let mut observed = 0;
    if running && !result.cancelled {
        for (key, row) in remaining {
            if scope
                .observed_books
                .is_some_and(|books| books.contains(&key))
            {
                continue;
            }

            if scope.cancel.load(Ordering::Relaxed) {
                result.cancelled = true;
                break;
            }
            let actual = io_path(scope.favorite_root, &key);
            if observed == BATCH {
                presence = Default::default();
                observed = 0;
            }
            observed += 1;
            match index_candidate::compare_before_delete(
                &mut presence,
                scope.list_place,
                &actual,
                key.clone(),
                scope.keep_existing_books && matches!(row.kind, IndexKind::Zip | IndexKind::Folder),
                scope.captions,
                &excluded,
                &mut cache,
                io,
                scope.gate,
                scope.cancel,
            )
            .map_err(CompareError::DerivedText)?
            {
                DeleteDecision::Delete => deletes.push(key),
                DeleteDecision::Ingest(c) => {
                    result.recheck_paths.insert(c.abs_path.clone());
                    if !stamp_matches(
                        &row,
                        c.kind.index_kind(),
                        c.diff_mtime,
                        c.diff_size,
                        scope.favorite_id,
                        &favorite_key,
                    ) {
                        result.total_reread += 1;
                        total(result.total_reread);
                        candidates.push(c);
                    }
                }
                DeleteDecision::Keep => {}
                DeleteDecision::Uncertain => {
                    result.skipped += 1;
                    result.recheck_paths.insert(actual);
                }
            }
            if candidates.len() + deletes.len() >= BATCH {
                if !submit(
                    &mut candidates,
                    &mut deletes,
                    &scope,
                    &mut result,
                    &mut apply,
                ) {
                    running = false;
                    break;
                }
                cache = ExistingPathCasingCache::default();
                presence = Default::default();
                observed = 0;
            }
        }
    }
    if running {
        submit(
            &mut candidates,
            &mut deletes,
            &scope,
            &mut result,
            &mut apply,
        );
    }
    result.cancelled |= scope.cancel.load(Ordering::Relaxed);
    Ok(result)
}
fn io_path(root: &Path, key: &str) -> PathBuf {
    let root_key = root_key(root);
    if contains(&root_key, key) {
        root.join(key.strip_prefix(&root_key).unwrap().trim_start_matches('/'))
    } else {
        PathBuf::from(key)
    }
}
fn reread<E: std::fmt::Display>(
    list: &FileListDb,
    batch: &mut Vec<ListStamp>,
    scope: &CompareScope<'_>,
    io: &impl WalkerIo,
    result: &mut CompareResult,
    apply: &mut impl FnMut(Vec<CandidateFile>, Vec<String>) -> Result<IngestStats, E>,
) -> Result<bool, CompareError> {
    let mut candidates = Vec::with_capacity(batch.len());
    let mut cache = ExistingPathCasingCache::default();
    for stamp in batch.drain(..) {
        if scope.cancel.load(Ordering::Relaxed) {
            result.cancelled = true;
            return Ok(false);
        }
        let (spelling, has_sidecar) = list.observation_hint(&stamp.path)?;
        let actual = spelling
            .map(PathBuf::from)
            .unwrap_or_else(|| io_path(scope.favorite_root, &stamp.path));
        let observed =
            crate::file_list_observation::observe_presence(scope.list_place, &actual, |p| {
                io.try_exists(p)
            });
        if observed != crate::file_list_observation::Presence::Present {
            result.skipped += 1;
            result.recheck_paths.insert(actual.clone());
            continue;
        }
        match index_candidate::observe_candidate_with_sidecar_hint(
            scope.list_place,
            &actual,
            stamp.path.clone(),
            scope.captions,
            &scope
                .owned
                .exclusions
                .iter()
                .map(PathBuf::from)
                .collect::<Vec<_>>(),
            &mut cache,
            io,
            has_sidecar,
        )
        .map_err(CompareError::DerivedText)?
        {
            CandidateObservation::Eligible(c) => {
                if c.kind.index_kind() != stamp.kind
                    || c.diff_mtime != stamp.sig_mtime
                    || c.diff_size != stamp.sig_size
                {
                    result.recheck_paths.insert(c.abs_path.clone());
                }
                candidates.push(c);
            }
            CandidateObservation::Excluded | CandidateObservation::Uncertain => {
                result.skipped += 1;
                result.recheck_paths.insert(actual.clone());
            }
        }
    }
    Ok(submit(
        &mut candidates,
        &mut Vec::new(),
        scope,
        result,
        apply,
    ))
}
fn submit<E: std::fmt::Display>(
    candidates: &mut Vec<CandidateFile>,
    deletes: &mut Vec<String>,
    scope: &CompareScope<'_>,
    result: &mut CompareResult,
    apply: &mut impl FnMut(Vec<CandidateFile>, Vec<String>) -> Result<IngestStats, E>,
) -> bool {
    if scope.cancel.load(Ordering::Relaxed) {
        result.cancelled = true;
        return false;
    }
    if candidates.is_empty() && deletes.is_empty() {
        return true;
    }
    let count = candidates.len() + deletes.len();
    match apply(std::mem::take(candidates), std::mem::take(deletes)) {
        Ok(stats) => {
            result.reread += stats.ingested_ok + stats.ingested_failed;
            result.failed += stats.ingested_failed + stats.derived_text_read_errors;
            result.deleted += stats.deleted;
            result.skipped += stats.skipped_unsupported;
            result.cancelled |= stats.cancelled;
            !stats.cancelled
        }
        Err(e) => {
            crate::logger::log(format!("index list comparison apply: {e}"));
            result.failed += count;
            result.apply_failed = true;
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        file_list_db::ListFile,
        file_list_scan::tests::{CountingIo, Fault},
        search_walker::FsWalkerIo,
    };
    fn fixture() -> (tempfile::TempDir, PathBuf, FileListDb, FtsMetaDb) {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("photos");
        std::fs::create_dir(&root).unwrap();
        let list = FileListDb::open_at(&t.path().join("list.db")).unwrap();
        let meta = FtsMetaDb::open_at(&t.path().join("fts_meta.db")).unwrap();
        (t, root, list, meta)
    }
    fn range(path: &Path) -> OwnedRange {
        OwnedRange {
            root: root_key(path),
            exclusions: vec![],
        }
    }
    fn listed(list: &FileListDb, path: &Path) -> CandidateFile {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"image").unwrap();
        let CandidateObservation::Eligible(c) = index_candidate::observe_candidate(
            path,
            crate::search_index_db::normalize_path(path),
            None,
            &mut ExistingPathCasingCache::default(),
            &FsWalkerIo,
        )
        .unwrap() else {
            panic!("candidate")
        };
        list.upsert_file(&ListFile {
            path: c.key.clone(),
            real_path: Some(path.to_string_lossy().replace('\\', "/")),
            kind: c.kind.index_kind(),
            sig_mtime: c.diff_mtime,
            sig_size: c.diff_size,
            body_mtime_ms: None,
            body_size: None,
        })
        .unwrap();
        c
    }
    fn stats(c: Vec<CandidateFile>, d: Vec<String>) -> Result<IngestStats, String> {
        Ok(IngestStats {
            ingested_ok: c.len(),
            deleted: d.len(),
            ..Default::default()
        })
    }
    #[cfg(windows)]
    #[test]
    fn inventory_reread_preserves_device_prefix_and_native_display_separators() {
        let (_t, root, list, meta) = fixture();
        assert!(
            matches!(root.components().next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)))
        );
        let root = PathBuf::from(format!(r"\\.\{}", root.display()));
        let image = root.join("A.JPG");
        let c = listed(&list, &image);
        let spelling = list.observation_hint(&c.key).unwrap().0.unwrap();
        assert!(spelling.starts_with("//./"));
        assert!(!spelling.contains('\\'));
        assert!(
            ExistingPathCasingCache::default()
                .restore(Path::new(&spelling))
                .is_none()
        );
        let own = range(&root);
        let cancel = AtomicBool::new(false);
        let mut paths = Vec::new();
        let result = compare(
            &list,
            &meta,
            context(&own, &own, &root, &cancel),
            &FsWalkerIo,
            |c, d| {
                paths.extend(c.iter().map(|c| c.abs_path.to_string_lossy().into_owned()));
                stats(c, d)
            },
        )
        .unwrap();
        assert_eq!(result.reread, 1);
        assert_eq!(paths, vec![image.to_string_lossy().into_owned()]);
        assert!(
            paths
                .iter()
                .all(|p| p.starts_with(r"\\.\") && !p.contains('/'))
        );
    }
    fn context<'a>(
        own: &'a OwnedRange,
        changed: &'a OwnedRange,
        root: &'a Path,
        cancel: &'a AtomicBool,
    ) -> CompareScope<'a> {
        CompareScope {
            owned: own,
            changed,
            favorite_id: uuid::Uuid::from_u128(1),
            favorite_root: root,
            list_place: root,
            gate: None,
            captions: None,
            keep_existing_books: true,
            observed_books: None,
            cancel,
        }
    }
    #[test]
    fn fully_excluded_owner_compares_residual_rows_even_when_inventory_still_contains_them() {
        let (_t, root, list, meta) = fixture();
        let path = root.join("old.jpg");
        let c = listed(&list, &path);
        meta.upsert_meta_ok(
            &c.key,
            uuid::Uuid::from_u128(1),
            &root,
            c.kind.index_kind(),
            c.diff_mtime,
            c.diff_size,
        )
        .unwrap();
        let own = OwnedRange {
            root: root_key(&root),
            exclusions: vec![root_key(&root)],
        };
        let cancel = AtomicBool::new(false);
        let io = crate::file_list_scan::tests::CountingIo::default();
        let result = compare(
            &list,
            &meta,
            context(&own, &own, &root, &cancel),
            &io,
            |c, d| {
                assert!(c.is_empty());
                assert_eq!(d, vec![crate::search_index_db::normalize_path(&path)]);
                meta.delete_paths(&d).unwrap();
                Ok::<_, String>(IngestStats {
                    deleted: d.len(),
                    ..Default::default()
                })
            },
        )
        .unwrap();
        assert_eq!(result.deleted, 1);
        assert!(meta.get(&c.key).unwrap().is_none());
        assert!(io.reads.borrow().is_empty());
    }
    #[test]
    fn legacy_conditions_include_status_kind_owner_root_and_both_signature_values() {
        let (_t, root, list, meta) = fixture();
        let c = listed(&list, &root.join("a.jpg"));
        let own = range(&root);
        let cancel = AtomicBool::new(false);
        let io = CountingIo::default();
        for mismatch in 0..7 {
            meta.upsert_meta_ok(
                &c.key,
                uuid::Uuid::from_u128(if mismatch == 1 { 2 } else { 1 }),
                if mismatch == 2 {
                    root.parent().unwrap()
                } else {
                    &root
                },
                if mismatch == 3 {
                    IndexKind::Pdf
                } else {
                    IndexKind::Image
                },
                c.diff_mtime + i64::from(mismatch == 4),
                c.diff_size + i64::from(mismatch == 5),
            )
            .unwrap();
            if mismatch == 6 {
                meta.mark_failed(&c.key).unwrap();
            }
            let result = compare(
                &list,
                &meta,
                context(&own, &own, &root, &cancel),
                &io,
                stats,
            )
            .unwrap();
            assert_eq!(result.reread, usize::from(mismatch != 0));
            assert_eq!(result.deleted, 0);
            assert!(!result.cancelled);
        }
        assert!(io.reads.borrow().is_empty());
    }
    #[test]
    fn changed_scope_intersection_handles_inside_outside_crossing_and_exclusions() {
        let (_t, root, list, meta) = fixture();
        listed(&list, &root.join("a/a.jpg"));
        listed(&list, &root.join("inner/b.jpg"));
        listed(&list, &root.join("inner/private/c.jpg"));
        let mut own = range(&root);
        own.exclusions.push(root_key(&root.join("inner/private")));
        let cancel = AtomicBool::new(false);
        let io = CountingIo::default();
        let crossing = OwnedRange {
            root: root_key(root.parent().unwrap()),
            exclusions: vec![root_key(&root.join("a")), root_key(&root.join("inner"))],
        };
        for (scope, expected) in [
            (range(root.parent().unwrap()), 2),
            (range(&root.join("inner")), 1),
            (range(&root.with_file_name("photos2")), 0),
            (crossing, 0),
        ] {
            let result = compare(
                &list,
                &meta,
                context(&own, &scope, &root, &cancel),
                &io,
                stats,
            )
            .unwrap();
            assert_eq!(result.reread, expected);
        }
        assert!(io.reads.borrow().is_empty());
    }
    #[test]
    fn index_only_deletions_are_limited_to_the_intersection_including_exclusions() {
        let (_t, root, list, meta) = fixture();
        let mut own = range(&root);
        own.exclusions.push(root_key(&root.join("child/private")));
        let mut changed = range(&root.join("child"));
        changed.exclusions.push(root_key(&root.join("child/skip")));
        let paths = [
            "child/gone.jpg",
            "child/private/gone.jpg",
            "child/skip/gone.jpg",
            "other/gone.jpg",
        ];
        for path in paths {
            meta.upsert_meta_ok(
                &crate::search_index_db::normalize_path(&root.join(path)),
                uuid::Uuid::from_u128(1),
                &root,
                IndexKind::Image,
                1,
                1,
            )
            .unwrap();
        }
        let io = CountingIo::default();
        let cancel = AtomicBool::new(false);
        let result = compare(
            &list,
            &meta,
            context(&own, &changed, &root, &cancel),
            &io,
            |c, d| {
                assert!(c.is_empty());
                assert_eq!(
                    d,
                    vec![crate::search_index_db::normalize_path(
                        &root.join("child/gone.jpg")
                    )]
                );
                stats(c, d)
            },
        )
        .unwrap();
        assert_eq!(result.deleted, 1);
        assert!(io.reads.borrow().is_empty());
    }

    #[test]
    fn missing_parent_proof_is_reused_only_within_each_comparison_batch() {
        for mode in ["missing", "present", "parent-error", "place-error"] {
            let (_t, root, list, meta) = fixture();
            let parent = root.join("fictional-folder");
            if mode == "present" {
                std::fs::create_dir(&parent).unwrap();
            }
            let count = if mode == "missing" { BATCH + 1 } else { 12 };
            for i in 0..count {
                meta.upsert_meta_ok(
                    &root_key(&parent.join(format!("{i}.png"))),
                    uuid::Uuid::from_u128(1),
                    &root,
                    IndexKind::Image,
                    1,
                    1,
                )
                .unwrap();
            }
            let fault = match mode {
                "parent-error" => Fault::Exists(parent.clone()),
                "place-error" => Fault::Exists(root.clone()),
                _ => Fault::default(),
            };
            let io = CountingIo {
                fault,
                ..Default::default()
            };
            let range = range(&root);
            let cancel = AtomicBool::new(false);
            let result = compare(
                &list,
                &meta,
                context(&range, &range, &root, &cancel),
                &io,
                stats,
            )
            .unwrap();
            let calls = io.exists.borrow();
            let parents = calls
                .iter()
                .filter(|p| root_key(p) == root_key(&parent))
                .count();
            let places = calls
                .iter()
                .filter(|p| root_key(p) == root_key(&root))
                .count();
            let files = calls.len() - parents - places;
            match mode {
                "missing" => {
                    assert_eq!(result.deleted, count);
                    assert_eq!((files, parents, places), (2, 2, 2));
                    for proof in calls.chunks_exact(3) {
                        assert_eq!(root_key(proof[0].parent().unwrap()), root_key(&parent));
                        assert_eq!(root_key(&proof[1]), root_key(&parent));
                        assert_eq!(root_key(&proof[2]), root_key(&root));
                    }
                }
                "present" => {
                    assert_eq!(result.deleted, count);
                    assert_eq!((files, parents, places), (count, 1, count));
                }
                "parent-error" => {
                    assert_eq!(result.deleted, 0);
                    assert_eq!(result.skipped, count);
                    assert_eq!((files, parents), (count, 1));
                }
                "place-error" => {
                    assert_eq!(result.deleted, 0);
                    assert_eq!(result.skipped, count);
                    assert_eq!((files, parents, places), (count, 1, count));
                }
                _ => unreachable!(),
            }
            assert!(io.reads.borrow().is_empty());
        }
    }
    #[test]
    fn real_files_are_rechecked_at_each_bounded_batch_without_deleting_skipped_rows() {
        let (_t, root, list, meta) = fixture();
        let mut paths = Vec::new();
        for i in 0..502 {
            let p = root.join(format!("{i:04}.jpg"));
            listed(&list, &p);
            paths.push(p);
        }
        let own = range(&root);
        let cancel = AtomicBool::new(false);
        let io = CountingIo::default();
        let mut removed = None;
        let mut changed = None;
        let mut calls = 0;
        let result = compare(
            &list,
            &meta,
            context(&own, &own, &root, &cancel),
            &io,
            |c, d| -> Result<IngestStats, String> {
                assert!(c.len() <= BATCH);
                assert!(d.is_empty());
                calls += 1;
                if calls == 1 {
                    let keys = c
                        .iter()
                        .map(|c| c.key.as_str())
                        .collect::<std::collections::HashSet<_>>();
                    let rest = paths
                        .iter()
                        .filter(|p| {
                            !keys.contains(crate::search_index_db::normalize_path(p).as_str())
                        })
                        .collect::<Vec<_>>();
                    std::fs::remove_file(rest[0]).unwrap();
                    std::fs::write(rest[1], b"a different body size").unwrap();
                    removed = Some(rest[0].clone());
                    changed = Some(rest[1].clone());
                }
                stats(c, d)
            },
        )
        .unwrap();
        assert_eq!(result.reread, 501);
        assert_eq!(result.skipped, 1);
        assert_eq!(result.deleted, 0);
        assert_eq!(calls, 2);
        assert!(
            result
                .recheck_paths
                .iter()
                .any(|p| root_key(p) == root_key(removed.as_ref().unwrap()))
        );
        assert!(
            result
                .recheck_paths
                .iter()
                .any(|p| root_key(p) == root_key(changed.as_ref().unwrap()))
        );
        assert!(io.reads.borrow().is_empty());
    }
    #[test]
    fn index_only_presence_recovers_files_keeps_books_and_deletes_only_proven_absence() {
        let (_t, root, list, meta) = fixture();
        let existing = root.join("present.jpg");
        std::fs::write(&existing, b"image").unwrap();
        let book = root.join("book.zip");
        std::fs::write(&book, b"book").unwrap();
        let folder = root.join("book_folder");
        std::fs::create_dir(&folder).unwrap();
        let absent = root.join("gone.jpg");
        for (p, kind) in [
            (&existing, IndexKind::Image),
            (&book, IndexKind::Zip),
            (&folder, IndexKind::Folder),
            (&absent, IndexKind::Image),
        ] {
            meta.upsert_meta_ok(
                &crate::search_index_db::normalize_path(p),
                uuid::Uuid::from_u128(1),
                &root,
                kind,
                1,
                1,
            )
            .unwrap();
        }
        let own = range(&root);
        let io = CountingIo::default();
        let cancel = AtomicBool::new(false);
        let result = compare(
            &list,
            &meta,
            context(&own, &own, &root, &cancel),
            &io,
            stats,
        )
        .unwrap();
        assert_eq!(result.reread, 1);
        assert_eq!(result.deleted, 1);
        assert_eq!(result.recheck_paths.len(), 1);
        assert!(io.reads.borrow().is_empty());
        std::fs::remove_file(&existing).unwrap();
        let uncertain = CountingIo {
            fault: Fault::Exists(root.clone()),
            ..Default::default()
        };
        let result = compare(
            &list,
            &meta,
            context(&own, &own, &root, &cancel),
            &uncertain,
            stats,
        )
        .unwrap();
        assert_eq!(result.deleted, 0);
        assert_eq!(result.skipped, 2);
    }
    #[test]
    fn uncertainty_cancellation_and_apply_failure_are_reported_without_read_dir() {
        let (_t, root, list, meta) = fixture();
        let image = root.join("a.jpg");
        listed(&list, &image);
        let own = range(&root);
        let cancel = AtomicBool::new(false);
        let io = CountingIo {
            fault: Fault::Metadata(image),
            ..Default::default()
        };
        let result = compare(
            &list,
            &meta,
            context(&own, &own, &root, &cancel),
            &io,
            stats,
        )
        .unwrap();
        assert_eq!(result.skipped, 1);
        assert_eq!(result.recheck_paths.len(), 1);
        assert_eq!(result.deleted, 0);
        cancel.store(true, Ordering::Relaxed);
        let result = compare(
            &list,
            &meta,
            context(&own, &own, &root, &cancel),
            &io,
            stats,
        )
        .unwrap();
        assert!(result.cancelled);
        assert_eq!(result.reread, 0);
        cancel.store(false, Ordering::Relaxed);
        let result = compare(
            &list,
            &meta,
            context(&own, &own, &root, &cancel),
            &FsWalkerIo,
            |_, _| Err::<IngestStats, _>("injected apply failure"),
        )
        .unwrap();
        assert_eq!(result.failed, 1);
        assert_eq!(result.reread, 0);
        assert!(io.reads.borrow().is_empty());
    }
    #[test]
    fn cancellation_between_batches_stops_further_reads_and_deletes() {
        let (_t, root, list, meta) = fixture();
        for i in 0..501 {
            listed(&list, &root.join(format!("{i:04}.jpg")));
        }
        meta.upsert_meta_ok(
            &crate::search_index_db::normalize_path(&root.join("gone.jpg")),
            uuid::Uuid::from_u128(1),
            &root,
            IndexKind::Image,
            1,
            1,
        )
        .unwrap();
        let own = range(&root);
        let io = CountingIo::default();
        let cancel = AtomicBool::new(false);
        let mut calls = 0;
        let result = compare(
            &list,
            &meta,
            context(&own, &own, &root, &cancel),
            &io,
            |c, d| {
                calls += 1;
                assert_eq!(c.len(), 500);
                assert!(d.is_empty());
                cancel.store(true, Ordering::Relaxed);
                stats(c, d)
            },
        )
        .unwrap();
        assert_eq!(calls, 1);
        assert_eq!(result.reread, 500);
        assert!(result.cancelled);
        assert_eq!(result.deleted, 0);
        assert!(io.reads.borrow().is_empty());
    }

    #[test]
    fn per_file_failures_continue_later_batches_and_index_only_deletions_with_whole_total() {
        use std::cell::Cell;
        let (_t, root, list, meta) = fixture();
        for i in 0..501 {
            listed(&list, &root.join(format!("{i:04}.jpg")));
        }
        let unchanged = listed(&list, &root.join("unchanged.jpg"));
        meta.upsert_meta_ok(
            &unchanged.key,
            uuid::Uuid::from_u128(1),
            &root,
            unchanged.kind.index_kind(),
            unchanged.diff_mtime,
            unchanged.diff_size,
        )
        .unwrap();
        meta.upsert_meta_ok(
            &crate::search_index_db::normalize_path(&root.join("gone.jpg")),
            uuid::Uuid::from_u128(1),
            &root,
            IndexKind::Image,
            1,
            1,
        )
        .unwrap();
        let own = range(&root);
        let io = CountingIo::default();
        let cancel = AtomicBool::new(false);
        let announced = Cell::new(None);
        let mut calls = 0;
        let mut later_ingested = 0;
        let mut deleted = 0;
        let result = compare_with_total(
            &list,
            &meta,
            context(&own, &own, &root, &cancel),
            &io,
            |n| {
                assert_eq!(announced.replace(Some(n)), None);
            },
            |c, d| -> Result<IngestStats, String> {
                assert_eq!(announced.get(), Some(501));
                calls += 1;
                if calls == 1 {
                    assert_eq!(c.len(), 500);
                    assert!(d.is_empty());
                    return Ok(IngestStats {
                        ingested_ok: 499,
                        ingested_failed: 1,
                        derived_text_read_errors: 1,
                        ..Default::default()
                    });
                }
                later_ingested += c.len();
                deleted += d.len();
                stats(c, d)
            },
        )
        .unwrap();
        assert_eq!(result.total_reread, 501);
        assert_eq!(result.failed, 2);
        assert_eq!(result.reread, 501);
        assert_eq!(later_ingested, 1);
        assert_eq!(deleted, 1);
        assert_eq!(result.deleted, 1);
        assert_eq!(calls, 3);
        assert!(!result.cancelled);
        assert!(io.reads.borrow().is_empty());
    }

    #[test]
    fn total_is_counted_without_consuming_metadata_or_reading_files_before_announcement() {
        let (_t, root, list, meta) = fixture();
        let c = listed(&list, &root.join("same.jpg"));
        meta.upsert_meta_ok(
            &c.key,
            uuid::Uuid::from_u128(1),
            &root,
            c.kind.index_kind(),
            c.diff_mtime,
            c.diff_size,
        )
        .unwrap();
        let differing = root.join("changed.jpg");
        listed(&list, &differing);
        let own = range(&root);
        let cancel = AtomicBool::new(false);
        let io = CountingIo::default();
        let result = compare_with_total(
            &list,
            &meta,
            context(&own, &own, &root, &cancel),
            &io,
            |n| {
                assert_eq!(n, 1);
                // Counting can complete even after the file disappears. The reread
                // following this callback must observe its current absence instead.
                std::fs::remove_file(&differing).unwrap();
            },
            |_, _| -> Result<IngestStats, String> {
                panic!("unchanged row was consumed or absent row ingested")
            },
        )
        .unwrap();
        assert_eq!(result.total_reread, 1);
        assert_eq!(result.skipped, 1);
        assert_eq!(result.deleted, 0);
        assert_eq!(result.reread, 0);
        assert!(io.reads.borrow().is_empty());
    }

    #[test]
    fn unchanged_index_only_file_requests_inventory_recheck_without_reingest() {
        let (_t, root, list, meta) = fixture();
        let path = root.join("present.jpg");
        let c = listed(&list, &path);
        list.delete_file(&path).unwrap();
        meta.upsert_meta_ok(
            &c.key,
            uuid::Uuid::from_u128(1),
            &root,
            c.kind.index_kind(),
            c.diff_mtime,
            c.diff_size,
        )
        .unwrap();
        let own = range(&root);
        let cancel = AtomicBool::new(false);
        let result = compare(
            &list,
            &meta,
            context(&own, &own, &root, &cancel),
            &FsWalkerIo,
            |_, _| -> Result<IngestStats, String> {
                panic!("unchanged file must not be reingested")
            },
        )
        .unwrap();
        assert_eq!(result.reread, 0);
        assert_eq!(result.deleted, 0);
        assert_eq!(result.recheck_paths.len(), 1);
    }
    #[test]
    fn removed_nested_favorite_is_deleted_only_when_its_list_place_is_visible() {
        for independent in [false, true] {
            let (_t, root, list, meta) = fixture();
            let inner = root.join("inner");
            std::fs::create_dir(&inner).unwrap();
            let c = listed(&list, &inner.join("a.jpg"));
            meta.upsert_meta_ok(
                &c.key,
                uuid::Uuid::from_u128(1),
                &inner,
                c.kind.index_kind(),
                c.diff_mtime,
                c.diff_size,
            )
            .unwrap();
            list.delete_range(&range(&inner)).unwrap();
            std::fs::remove_dir_all(&inner).unwrap();
            let own = range(&inner);
            let cancel = AtomicBool::new(false);
            let mut scope = context(&own, &own, &inner, &cancel);
            scope.list_place = if independent { &inner } else { &root };
            let result = compare(&list, &meta, scope, &FsWalkerIo, stats).unwrap();
            assert_eq!(result.deleted, usize::from(!independent));
            assert_eq!(result.skipped, usize::from(independent));
        }
    }
    #[test]
    fn fallback_io_path_retains_registered_drive_root_and_spelling() {
        assert_eq!(
            io_path(Path::new(r"D:\"), "d:/photos/a.jpg"),
            Path::new(r"D:\").join("photos/a.jpg")
        );
        assert_eq!(
            io_path(Path::new("D:/Photos"), "d:/photos/a.jpg"),
            Path::new("D:/Photos").join("a.jpg")
        );
    }
}
