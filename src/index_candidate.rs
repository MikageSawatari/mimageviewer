//! Worker-only candidate and deletion decisions, shared by existing and list-based paths.
use crate::{
    ai_caption_db::{CaptionDb, CaptionStatus},
    file_list_observation::{Presence, observe_presence},
    path_key::ExistingPathCasingCache,
    search_walker::{self, BookIndexKind, CandidateFile, CandidateKind, WalkerIo},
};
use std::path::{Path, PathBuf};

pub(crate) enum CandidateObservation {
    Eligible(CandidateFile),
    Excluded,
    Uncertain,
}
/// Keep restored spelling; otherwise standardize separators without filesystem I/O.
fn candidate_path(path: &Path, restored: Option<PathBuf>) -> PathBuf {
    restored.unwrap_or_else(|| crate::path_key::normalize_input_path(path))
}
pub(crate) fn book_kind(path: &Path, metadata: &std::fs::Metadata) -> Option<BookIndexKind> {
    if metadata.is_dir() {
        Some(BookIndexKind::Folder)
    } else if metadata.is_file()
        && path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
            crate::archive_converter::ArchiveFormat::nested_from_extension(e).is_some()
        })
    {
        Some(BookIndexKind::Archive)
    } else {
        None
    }
}
#[cfg(test)]
pub(crate) fn observe_candidate(
    path: &Path,
    key: String,
    captions: Option<&CaptionDb>,
    cache: &mut ExistingPathCasingCache,
    io: &impl WalkerIo,
) -> rusqlite::Result<CandidateObservation> {
    observe_candidate_in_place(
        path.parent().unwrap_or(path),
        path,
        key,
        captions,
        &[],
        cache,
        io,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn observe_candidate_in_place(
    place: &Path,
    path: &Path,
    key: String,
    captions: Option<&CaptionDb>,
    excluded: &[PathBuf],
    cache: &mut ExistingPathCasingCache,
    io: &impl WalkerIo,
) -> rusqlite::Result<CandidateObservation> {
    observe_candidate_with_sidecar_hint(place, path, key, captions, excluded, cache, io, true)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn observe_candidate_with_sidecar_hint(
    place: &Path,
    path: &Path,
    key: String,
    captions: Option<&CaptionDb>,
    excluded: &[PathBuf],
    cache: &mut ExistingPathCasingCache,
    io: &impl WalkerIo,
    has_possible_sidecar: bool,
) -> rusqlite::Result<CandidateObservation> {
    if crate::file_list_eligibility::is_excluded(place, path, excluded) {
        return Ok(CandidateObservation::Excluded);
    }
    let actual = candidate_path(path, cache.restore(path));
    let path = actual.as_path();
    let metadata = match io.path_metadata(path) {
        Ok(m) => m,
        Err(_) => return Ok(CandidateObservation::Uncertain),
    };
    let book = match (captions, book_kind(path, &metadata)) {
        (Some(db), Some(kind))
            if db
                .get(&crate::search_index_db::normalize_path(path))?
                .is_some_and(|r| r.status == CaptionStatus::Ok) =>
        {
            Some(kind)
        }
        _ => None,
    };
    let kind = if let Some(book) = book {
        CandidateKind::Book(book)
    } else {
        if !metadata.is_file() {
            return Ok(CandidateObservation::Excluded);
        }
        let Some(kind) = search_walker::inventory_kind(path) else {
            return Ok(CandidateObservation::Excluded);
        };
        kind
    };
    let (mut candidate, ms) = if has_possible_sidecar {
        search_walker::candidate_from_metadata(
            path,
            kind,
            &metadata,
            true,
            &mut search_walker::ScanDiag::default(),
        )
    } else {
        search_walker::candidate_from_metadata_without_sidecar(
            path,
            kind,
            &metadata,
            &mut search_walker::ScanDiag::default(),
        )
    };
    if ms.is_none() {
        return Ok(CandidateObservation::Uncertain);
    }
    candidate.key = key;
    if kind == CandidateKind::Book(BookIndexKind::Folder) {
        candidate.file_size = 0;
        candidate.diff_size = 0;
    }
    Ok(CandidateObservation::Eligible(candidate))
}
pub(crate) enum DeleteDecision {
    Delete,
    Ingest(CandidateFile),
    Keep,
    Uncertain,
}
/// Compare-only books are absent from the inventory by definition, so their
/// existence alone keeps them. Watch/reflection uses current caption eligibility.
#[allow(clippy::too_many_arguments)]
pub(crate) fn before_delete_with_gate(
    place: &Path,
    path: &Path,
    key: String,
    keep_existing_book: bool,
    captions: Option<&CaptionDb>,
    excluded: &[PathBuf],
    cache: &mut ExistingPathCasingCache,
    io: &impl WalkerIo,
    gate: Option<&crate::activity_gate::ActivityGate>,
    cancel: &std::sync::atomic::AtomicBool,
) -> rusqlite::Result<DeleteDecision> {
    if crate::activity_gate::wait_and_check_cancel(gate, cancel) {
        return Ok(DeleteDecision::Uncertain);
    }
    before_delete(
        place,
        path,
        key,
        keep_existing_book,
        captions,
        excluded,
        cache,
        io,
    )
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn before_delete(
    place: &Path,
    path: &Path,
    key: String,
    keep_existing_book: bool,
    captions: Option<&CaptionDb>,
    excluded: &[PathBuf],
    cache: &mut ExistingPathCasingCache,
    io: &impl WalkerIo,
) -> rusqlite::Result<DeleteDecision> {
    after_presence(
        observe_presence(place, path, |p| io.try_exists(p)),
        place,
        path,
        key,
        keep_existing_book,
        captions,
        excluded,
        cache,
        io,
    )
}

/// Only the bounded list comparison can reuse a proven missing parent.
#[allow(clippy::too_many_arguments)]
pub(crate) fn compare_before_delete(
    presence: &mut crate::file_list_observation::ComparePresence,
    place: &Path,
    path: &Path,
    key: String,
    keep_existing_book: bool,
    captions: Option<&CaptionDb>,
    excluded: &[PathBuf],
    cache: &mut ExistingPathCasingCache,
    io: &impl WalkerIo,
    gate: Option<&crate::activity_gate::ActivityGate>,
    cancel: &std::sync::atomic::AtomicBool,
) -> rusqlite::Result<DeleteDecision> {
    if crate::activity_gate::wait_and_check_cancel(gate, cancel) {
        return Ok(DeleteDecision::Uncertain);
    }
    after_presence(
        presence.observe(place, path, |p| io.try_exists(p)),
        place,
        path,
        key,
        keep_existing_book,
        captions,
        excluded,
        cache,
        io,
    )
}

#[allow(clippy::too_many_arguments)]
fn after_presence(
    presence: Presence,
    place: &Path,
    path: &Path,
    key: String,
    keep_existing_book: bool,
    captions: Option<&CaptionDb>,
    excluded: &[PathBuf],
    cache: &mut ExistingPathCasingCache,
    io: &impl WalkerIo,
) -> rusqlite::Result<DeleteDecision> {
    match presence {
        Presence::Absent => return Ok(DeleteDecision::Delete),
        Presence::Uncertain => return Ok(DeleteDecision::Uncertain),
        Presence::Present => {}
    }
    if crate::file_list_eligibility::is_excluded(place, path, excluded) {
        return Ok(DeleteDecision::Delete);
    }
    if keep_existing_book {
        return Ok(DeleteDecision::Keep);
    }
    Ok(
        match observe_candidate_in_place(place, path, key, captions, excluded, cache, io)? {
            CandidateObservation::Eligible(c) => DeleteDecision::Ingest(c),
            CandidateObservation::Excluded => DeleteDecision::Delete,
            CandidateObservation::Uncertain => DeleteDecision::Uncertain,
        },
    )
}

pub(crate) struct ReflectionBatch {
    pub ingest: Vec<CandidateFile>,
    pub delete: Vec<String>,
    pub acknowledged: Vec<(String, i64, bool)>,
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn reflection_batch_with_gate(
    pending: &[(String, i64, bool)],
    place: &Path,
    captions: Option<&CaptionDb>,
    excluded: &[PathBuf],
    cache: &mut ExistingPathCasingCache,
    io: &impl WalkerIo,
    cancel: &std::sync::atomic::AtomicBool,
    gate: Option<&crate::activity_gate::ActivityGate>,
) -> rusqlite::Result<ReflectionBatch> {
    let mut batch = ReflectionBatch {
        ingest: Vec::new(),
        delete: Vec::new(),
        acknowledged: Vec::new(),
    };
    let mut seen = std::collections::HashSet::new();
    let mut ready = std::collections::HashSet::new();
    for (key, _, _) in pending {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        if !seen.insert(key) {
            continue;
        }
        match before_delete_with_gate(
            place,
            Path::new(key),
            key.clone(),
            false,
            captions,
            excluded,
            cache,
            io,
            gate,
            cancel,
        )? {
            DeleteDecision::Ingest(c) => {
                batch.ingest.push(c);
                ready.insert(key.as_str());
            }
            DeleteDecision::Delete => {
                batch.delete.push(key.clone());
                ready.insert(key.as_str());
            }
            DeleteDecision::Keep | DeleteDecision::Uncertain => {}
        }
    }
    batch.acknowledged = pending
        .iter()
        .filter(|(key, _, _)| ready.contains(key.as_str()))
        .cloned()
        .collect();
    Ok(batch)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{
        file_list_scan::tests::{CountingIo, Fault},
        search_walker::FsWalkerIo,
    };

    pub(crate) fn save_caption(db: &Path, key: &str) {
        rusqlite::Connection::open(db).unwrap().execute(
            "INSERT INTO captions (item_key,mtime_ms,size,model_id,prompt_version,lang,caption,visible_text,keywords,cover_ref,status,created_at)
             VALUES (?1,0,0,'test',1,'ja','caption','','[]','','ok',0)", [key]
        ).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn candidate_fallback_preserves_namespace_prefixes_and_uses_windows_separators() {
        for (input, expected) in [
            ("C:/Photos/A.JPG", r"C:\Photos\A.JPG"),
            (
                "//server/share/Photos/A.JPG",
                r"\\server\share\Photos\A.JPG",
            ),
            ("//?/C:/Photos/A.JPG", r"\\?\C:\Photos\A.JPG"),
            ("//?/UNC/server/share/A.JPG", r"\\?\UNC\server\share\A.JPG"),
        ] {
            assert_eq!(
                candidate_path(Path::new(input), None).to_string_lossy(),
                expected
            );
            let restored = PathBuf::from("D:/Restored/A.JPG");
            assert_eq!(
                candidate_path(Path::new(input), Some(restored.clone())).to_string_lossy(),
                restored.to_string_lossy()
            );
        }
    }

    fn decide(root: &Path, path: &Path, io: &impl WalkerIo) -> DeleteDecision {
        before_delete(
            root,
            path,
            crate::search_index_db::normalize_path(path),
            false,
            None,
            &[],
            &mut ExistingPathCasingCache::default(),
            io,
        )
        .unwrap()
    }

    #[test]
    fn internal_ancestors_are_excluded_in_candidates_deletion_and_reflection() {
        let t = tempfile::tempdir().unwrap();
        let place = t.path().join("._outside/photos");
        for child in ["._inside/a.jpg", "mimageviewer.meta.miv/a.jpg"] {
            let path = place.join(child);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, b"image").unwrap();
            let key = crate::search_index_db::normalize_path(&path);
            assert!(matches!(
                observe_candidate_in_place(
                    &place,
                    &path,
                    key.clone(),
                    None,
                    &[],
                    &mut ExistingPathCasingCache::default(),
                    &FsWalkerIo
                )
                .unwrap(),
                CandidateObservation::Excluded
            ));
            assert!(matches!(
                before_delete(
                    &place,
                    &path,
                    key.clone(),
                    true,
                    None,
                    &[],
                    &mut ExistingPathCasingCache::default(),
                    &FsWalkerIo
                )
                .unwrap(),
                DeleteDecision::Delete
            ));
            let batch = reflection_batch_with_gate(
                &[(key.clone(), 1, false)],
                &place,
                None,
                &[],
                &mut ExistingPathCasingCache::default(),
                &FsWalkerIo,
                &std::sync::atomic::AtomicBool::new(false),
                None,
            )
            .unwrap();
            assert_eq!(batch.delete, vec![key]);
        }
        let allowed = place.join("a.jpg");
        std::fs::write(&allowed, b"image").unwrap();
        assert!(matches!(
            decide(&place, &allowed, &FsWalkerIo),
            DeleteDecision::Ingest(_)
        ));
    }

    #[test]
    fn confirmed_no_sidecar_observation_does_not_repeat_short_name_probes() {
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("IMG_0001.jpg");
        std::fs::write(&path, b"image").unwrap();
        let (candidate, probes) = crate::external_metadata::count_sidecar_probes(|| {
            observe_candidate_with_sidecar_hint(
                t.path(),
                &path,
                crate::search_index_db::normalize_path(&path),
                None,
                &[],
                &mut ExistingPathCasingCache::default(),
                &FsWalkerIo,
                false,
            )
            .unwrap()
        });
        assert_eq!(probes, 0);
        let CandidateObservation::Eligible(c) = candidate else {
            panic!("image")
        };
        assert_eq!(c.diff_size, c.file_size);
        assert_eq!(c.diff_mtime, c.mtime);
    }

    #[test]
    fn restored_file_is_observed_after_the_pause_checkpoint_not_before_it() {
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("a.jpg");
        let gate = crate::activity_gate::ActivityGate::new(0);
        gate.set_paused(true);
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let (ready, ready_rx) = std::sync::mpsc::channel();
        let (resume, resume_rx) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| {
                crate::activity_gate::set_wait_checkpoint(move || {
                    ready.send(()).unwrap();
                    resume_rx
                        .recv_timeout(std::time::Duration::from_secs(5))
                        .unwrap();
                });
                before_delete_with_gate(
                    t.path(),
                    &path,
                    crate::search_index_db::normalize_path(&path),
                    false,
                    None,
                    &[],
                    &mut ExistingPathCasingCache::default(),
                    &FsWalkerIo,
                    Some(&gate),
                    &cancel,
                )
                .unwrap()
            });
            ready_rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap();
            std::fs::write(&path, b"restored").unwrap();
            gate.set_paused(false);
            resume.send(()).unwrap();
            assert!(matches!(worker.join().unwrap(), DeleteDecision::Ingest(_)));
        });
    }
    #[test]
    fn paused_cancelled_delete_decision_never_observes_the_filesystem() {
        struct NoIo;
        impl WalkerIo for NoIo {
            type Entries = std::iter::Empty<std::io::Result<std::fs::DirEntry>>;
            fn try_exists(&self, _: &Path) -> std::io::Result<bool> {
                panic!("decision preceded gate/cancel check")
            }
            fn read_dir(&self, _: &Path) -> std::io::Result<Self::Entries> {
                unreachable!()
            }
            fn file_type(&self, _: &std::fs::DirEntry) -> std::io::Result<std::fs::FileType> {
                unreachable!()
            }
            fn metadata(&self, _: &std::fs::DirEntry) -> std::io::Result<std::fs::Metadata> {
                unreachable!()
            }
        }
        let gate = crate::activity_gate::ActivityGate::new(0);
        gate.set_paused(true);
        let cancel = std::sync::atomic::AtomicBool::new(true);
        assert!(matches!(
            before_delete_with_gate(
                Path::new("D:/photos"),
                Path::new("D:/photos/a.jpg"),
                "d:/photos/a.jpg".into(),
                false,
                None,
                &[],
                &mut ExistingPathCasingCache::default(),
                &NoIo,
                Some(&gate),
                &cancel
            )
            .unwrap(),
            DeleteDecision::Uncertain
        ));
    }

    #[test]
    fn deletion_requires_proven_absence_or_exclusion_and_preserves_unreadable_files() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        let image = root.join("present.jpg");
        std::fs::write(&image, b"image").unwrap();
        assert!(matches!(
            decide(root, &image, &FsWalkerIo),
            DeleteDecision::Ingest(_)
        ));
        let denied = CountingIo {
            fault: Fault::Metadata(image.clone()),
            ..Default::default()
        };
        assert!(matches!(
            decide(root, &image, &denied),
            DeleteDecision::Uncertain
        ));
        let denied_exists = CountingIo {
            fault: Fault::Exists(image.clone()),
            ..Default::default()
        };
        assert!(matches!(
            decide(root, &image, &denied_exists),
            DeleteDecision::Uncertain
        ));
        let unsupported = root.join("present.unrecognized");
        std::fs::write(&unsupported, b"other").unwrap();
        assert!(matches!(
            decide(root, &unsupported, &FsWalkerIo),
            DeleteDecision::Delete
        ));
        assert!(matches!(
            before_delete(
                root,
                &image,
                crate::search_index_db::normalize_path(&image),
                false,
                None,
                &[root.to_path_buf()],
                &mut ExistingPathCasingCache::default(),
                &FsWalkerIo
            )
            .unwrap(),
            DeleteDecision::Delete
        ));
        std::fs::remove_file(&image).unwrap();
        assert!(matches!(
            decide(root, &image, &FsWalkerIo),
            DeleteDecision::Delete
        ));
        let unavailable = CountingIo {
            fault: Fault::Exists(root.to_path_buf()),
            ..Default::default()
        };
        assert!(matches!(
            decide(root, &image, &unavailable),
            DeleteDecision::Uncertain
        ));
        assert!(denied.reads.borrow().is_empty());
        assert!(unavailable.reads.borrow().is_empty());
    }

    #[test]
    fn late_remove_reingests_current_spelling_and_shared_sidecar_signature() {
        let t = tempfile::tempdir().unwrap();
        let image = t.path().join("Photo.JPG");
        std::fs::write(&image, b"image").unwrap();
        std::fs::write(image.with_extension("txt"), b"sidecar").unwrap();
        #[cfg(windows)]
        let event_path = t.path().join("photo.jpg");
        #[cfg(not(windows))]
        let event_path = image.clone();
        let DeleteDecision::Ingest(c) = decide(t.path(), &event_path, &FsWalkerIo) else {
            panic!("still present")
        };
        assert_eq!(c.abs_path.file_name(), image.file_name());
        let sig = crate::external_metadata::sidecar_signature(&image).unwrap();
        assert_eq!(c.diff_size, c.file_size + sig.fingerprint);
        assert_eq!(c.diff_mtime, c.mtime.max(sig.mtime));
    }

    #[test]
    fn comparison_keeps_existing_books_but_reflection_removes_caption_ineligible_books() {
        let t = tempfile::tempdir().unwrap();
        let db_path = t.path().join("captions.db");
        let captions = CaptionDb::open_at(&db_path).unwrap();
        for name in ["book.zip", "folder.txt"] {
            let path = t.path().join(name);
            if name.ends_with("zip") {
                std::fs::write(&path, b"archive").unwrap();
            } else {
                std::fs::create_dir(&path).unwrap();
            }
            let key = crate::search_index_db::normalize_path(&path);
            save_caption(&db_path, &key);
            let observe = |keep| {
                before_delete(
                    t.path(),
                    &path,
                    key.clone(),
                    keep,
                    Some(&captions),
                    &[],
                    &mut ExistingPathCasingCache::default(),
                    &FsWalkerIo,
                )
                .unwrap()
            };
            assert!(
                matches!(observe(false), DeleteDecision::Ingest(c) if matches!(c.kind, CandidateKind::Book(_)))
            );
            rusqlite::Connection::open(&db_path)
                .unwrap()
                .execute("DELETE FROM captions WHERE item_key=?1", [&key])
                .unwrap();
            assert!(matches!(observe(true), DeleteDecision::Keep));
            assert!(matches!(observe(false), DeleteDecision::Delete));
            if path.is_dir() {
                std::fs::remove_dir(&path).unwrap();
            } else {
                std::fs::remove_file(&path).unwrap();
            }
            assert!(matches!(observe(true), DeleteDecision::Delete));
        }
    }
}
