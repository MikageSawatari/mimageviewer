//! Caption-qualified books observed once for both the feed and scan test adapter.
use crate::{
    ai_caption_db::CaptionDb,
    file_list_db::FileListDb,
    fts_meta::FtsMetaDb,
    index_list_compare::CompareError,
    metadata_ownership::{OwnedRange, root_key},
    search_walker::{CandidateFile, CandidateKind, WalkerIo},
};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
#[derive(Default)]
pub(crate) struct BookCandidates {
    pub eligible: HashSet<String>,
    pub changed: Vec<CandidateFile>,
    pub scanned: usize,
}
pub(crate) struct BookScope<'a> {
    pub owned: &'a OwnedRange,
    pub place: &'a Path,
    pub favorite_root: &'a Path,
    pub favorite_id: uuid::Uuid,
    pub captions: Option<&'a CaptionDb>,
    pub gate: Option<&'a crate::activity_gate::ActivityGate>,
    pub missing_only: bool,
    pub cancel: &'a AtomicBool,
}
pub(crate) fn collect(
    list: &FileListDb,
    meta: &FtsMetaDb,
    scope: BookScope<'_>,
    sem: &crate::io_semaphore::GlobalIoSemaphore,
    io: &impl WalkerIo,
) -> Result<BookCandidates, CompareError> {
    let Some(captions) = scope.captions else {
        return Ok(BookCandidates::default());
    };
    let keys = captions
        .ok_keys_in_ranges(&scope.owned.sql_ranges())
        .map_err(CompareError::DerivedText)?;
    let mut cache = crate::path_key::ExistingPathCasingCache::default();
    let excluded = scope
        .owned
        .exclusions
        .iter()
        .map(PathBuf::from)
        .collect::<Vec<_>>();
    let mut books = BookCandidates::default();
    for key in keys {
        if scope.cancel.load(Ordering::Relaxed) {
            break;
        }
        if list.contains_file(&key).map_err(CompareError::Inventory)? {
            continue;
        }
        let previous = meta.get(&key).map_err(CompareError::IndexMetadata)?;
        if scope.missing_only && previous.is_some() {
            continue;
        }
        if crate::activity_gate::wait_and_check_cancel(scope.gate, scope.cancel) {
            break;
        }
        let Some(permit) =
            sem.acquire_cancellable(crate::io_semaphore::IoPriority::Low, scope.cancel)
        else {
            break;
        };
        if let crate::index_candidate::CandidateObservation::Eligible(candidate) =
            crate::index_candidate::observe_candidate_in_place(
                scope.place,
                Path::new(&key),
                key.clone(),
                Some(captions),
                &excluded,
                &mut cache,
                io,
            )
            .map_err(CompareError::DerivedText)?
        {
            if matches!(candidate.kind, CandidateKind::Book(_)) {
                books.scanned += 1;
                books.eligible.insert(candidate.key.clone());
                let same = previous.is_some_and(|old| {
                    crate::index_list_feed::matches_metadata(
                        old,
                        &candidate,
                        scope.favorite_id,
                        &root_key(scope.favorite_root),
                    )
                });
                if !same {
                    books.changed.push(candidate);
                }
            }
        }
        drop(permit);
    }
    Ok(books)
}
