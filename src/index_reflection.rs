//! Pending-row loop shared by the supervisor and deterministic uncertainty tests.
use crate::{
    ai_caption_db::CaptionDb,
    derived_text::PendingStore,
    index_candidate,
    metadata_ownership::PathRange,
    path_key::ExistingPathCasingCache,
    search_walker::{CandidateFile, WalkerIo},
};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn reflect_pending(
    db: &PendingStore,
    ranges: &[PathRange],
    place: &Path,
    captions: Option<&CaptionDb>,
    excluded: &[PathBuf],
    cancel: &AtomicBool,
    io: &impl WalkerIo,
    label: &str,
    apply: impl FnMut(Vec<CandidateFile>, Vec<String>) -> bool,
) -> rusqlite::Result<usize> {
    reflect_pending_with_gate(
        db, ranges, place, captions, excluded, cancel, io, label, None, apply,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn reflect_pending_with_gate(
    db: &PendingStore,
    ranges: &[PathRange],
    place: &Path,
    captions: Option<&CaptionDb>,
    excluded: &[PathBuf],
    cancel: &AtomicBool,
    io: &impl WalkerIo,
    label: &str,
    gate: Option<&crate::activity_gate::ActivityGate>,
    mut apply: impl FnMut(Vec<CandidateFile>, Vec<String>) -> bool,
) -> rusqlite::Result<usize> {
    let mut acknowledged = 0;
    let mut cursor = None;
    loop {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let pending = match db.pending_in_ranges_after(ranges, 500, cursor.as_ref()) {
            Ok(p) => p,
            Err(e) => {
                crate::logger::log(format!("{label}: pending read failed: {e}"));
                break;
            }
        };
        if pending.is_empty() {
            break;
        }
        cursor = pending.last().cloned();
        let batch = index_candidate::reflection_batch_with_gate(
            &pending,
            place,
            captions,
            excluded,
            &mut ExistingPathCasingCache::default(),
            io,
            cancel,
            gate,
        )?;
        // Advance past this batch even when all its revisions remain pending.
        // The cursor lives only in this call; the next notification starts over.
        if batch.acknowledged.is_empty() {
            continue;
        }
        if !apply(batch.ingest, batch.delete) || cancel.load(Ordering::Relaxed) {
            break;
        }
        if let Err(e) = db.mark_reflected(&batch.acknowledged) {
            crate::logger::log(format!("{label}: acknowledgement failed: {e}"));
            break;
        }
        acknowledged += batch.acknowledged.len();
    }
    Ok(acknowledged)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        derived_text::DerivedTextKind,
        metadata_ownership::{OwnedRange, root_key},
    };
    use std::{cell::Cell, fs, io};

    struct UnavailableIo {
        probes: Cell<usize>,
        max_probes: usize,
        available: Option<PathBuf>,
    }
    impl WalkerIo for UnavailableIo {
        type Entries = std::vec::IntoIter<io::Result<fs::DirEntry>>;
        fn try_exists(&self, p: &Path) -> io::Result<bool> {
            self.probes.set(self.probes.get() + 1);
            assert!(
                self.probes.get() <= self.max_probes,
                "repeated a batch without progress"
            );
            if self
                .available
                .as_ref()
                .is_some_and(|a| root_key(a) == root_key(p))
            {
                Ok(true)
            } else {
                Err(io::ErrorKind::PermissionDenied.into())
            }
        }
        fn read_dir(&self, _: &Path) -> io::Result<Self::Entries> {
            panic!("must not enumerate folders")
        }
        fn file_type(&self, _: &fs::DirEntry) -> io::Result<fs::FileType> {
            unreachable!()
        }
        fn metadata(&self, _: &fs::DirEntry) -> io::Result<fs::Metadata> {
            unreachable!()
        }
    }

    fn fixture(count: usize) -> (tempfile::TempDir, PathBuf, PendingStore, Vec<PathRange>) {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("photos");
        fs::create_dir(&root).unwrap();
        let db_path = t.path().join("captions.db");
        let _db = CaptionDb::open_at(&db_path).unwrap();
        for i in 0..count {
            crate::index_candidate::tests::save_caption(
                &db_path,
                &crate::search_index_db::normalize_path(&root.join(format!("{i:04}.jpg"))),
            );
        }
        let pending = PendingStore::open(DerivedTextKind::Caption, &db_path).unwrap();
        let ranges = OwnedRange {
            root: root_key(&root),
            exclusions: vec![],
        }
        .sql_ranges();
        (t, root, pending, ranges)
    }

    #[test]
    fn zero_acknowledgements_visit_every_row_once_and_restart_next_notification() {
        for count in [1, 501, 1001] {
            let (_t, root, pending, ranges) = fixture(count);
            for _notification in 0..2 {
                let io = UnavailableIo {
                    probes: Cell::new(0),
                    max_probes: count,
                    available: None,
                };
                let acknowledged = reflect_pending(
                    &pending,
                    &ranges,
                    &root,
                    None,
                    &[],
                    &AtomicBool::new(false),
                    &io,
                    "test",
                    |_, _| panic!("no resolved rows"),
                )
                .unwrap();
                assert_eq!(acknowledged, 0);
                assert_eq!(io.probes.get(), count);
                assert_eq!(
                    pending.pending_in_ranges(&ranges, 2000).unwrap().len(),
                    count
                );
            }
        }
    }

    #[test]
    fn partial_progress_acknowledges_only_resolved_rows_without_revisiting_uncertain_rows() {
        let (_t, root, pending, ranges) = fixture(501);
        let file = root.join("0000.jpg");
        fs::write(&file, b"image").unwrap();
        let io = UnavailableIo {
            probes: Cell::new(0),
            max_probes: 501,
            available: Some(file),
        };
        let mut calls = 0;
        let acknowledged = reflect_pending(
            &pending,
            &ranges,
            &root,
            None,
            &[],
            &AtomicBool::new(false),
            &io,
            "test",
            |ingest, delete| {
                calls += 1;
                assert_eq!(ingest.len(), 1);
                assert!(delete.is_empty());
                true
            },
        )
        .unwrap();
        assert_eq!(calls, 1);
        assert_eq!(acknowledged, 1);
        assert_eq!(io.probes.get(), 501);
        assert_eq!(pending.pending_in_ranges(&ranges, 2000).unwrap().len(), 500);
    }

    #[test]
    fn failed_or_cancelled_apply_never_acknowledges_a_revision() {
        let (_t, root, pending, ranges) = fixture(1);
        let file = root.join("0000.jpg");
        fs::write(&file, b"image").unwrap();
        for cancel_during_apply in [false, true] {
            let io = UnavailableIo {
                probes: Cell::new(0),
                max_probes: 1,
                available: Some(file.clone()),
            };
            let cancel = AtomicBool::new(false);
            let acknowledged = reflect_pending(
                &pending,
                &ranges,
                &root,
                None,
                &[],
                &cancel,
                &io,
                "test",
                |_, _| {
                    cancel.store(cancel_during_apply, Ordering::Relaxed);
                    cancel_during_apply
                },
            )
            .unwrap();
            assert_eq!(acknowledged, 0);
            assert_eq!(pending.pending_in_ranges(&ranges, 2).unwrap().len(), 1);
        }
    }

    #[test]
    fn eligible_tail_after_1000_uncertain_rows_is_reflected_in_the_same_call() {
        let (_t, root, pending, ranges) = fixture(1001);
        let last = root.join("1000.jpg");
        fs::write(&last, b"image").unwrap();
        let io = UnavailableIo {
            probes: Cell::new(0),
            max_probes: 1001,
            available: Some(last.clone()),
        };
        let mut calls = 0;
        let ack = reflect_pending(
            &pending,
            &ranges,
            &root,
            None,
            &[],
            &AtomicBool::new(false),
            &io,
            "test",
            |ingest, delete| {
                calls += 1;
                assert_eq!(ingest.len(), 1);
                assert_eq!(root_key(&ingest[0].abs_path), root_key(&last));
                assert!(delete.is_empty());
                true
            },
        )
        .unwrap();
        assert_eq!(ack, 1);
        assert_eq!(calls, 1);
        assert_eq!(io.probes.get(), 1001);
        assert_eq!(
            pending.pending_in_ranges(&ranges, 2000).unwrap().len(),
            1000
        );
        let io = UnavailableIo {
            probes: Cell::new(0),
            max_probes: 1000,
            available: None,
        };
        assert_eq!(
            reflect_pending(
                &pending,
                &ranges,
                &root,
                None,
                &[],
                &AtomicBool::new(false),
                &io,
                "test",
                |_, _| panic!("all remain uncertain")
            )
            .unwrap(),
            0
        );
        assert_eq!(io.probes.get(), 1000);
    }

    #[test]
    fn pending_cursor_keeps_same_key_revisions_and_removed_ties_across_pages() {
        let (t, root, pending, mut ranges) = fixture(1);
        let key = crate::search_index_db::normalize_path(&root.join("0000.jpg"));
        let connection = rusqlite::Connection::open(t.path().join("captions.db")).unwrap();
        let rev: i64 = connection
            .query_row("SELECT rev FROM captions WHERE item_key=?1", [&key], |r| {
                r.get(0)
            })
            .unwrap();
        for n in rev..rev + 502 {
            connection
                .execute(
                    "INSERT INTO caption_removed(item_key,rev) VALUES(?1,?2)",
                    rusqlite::params![key, n],
                )
                .unwrap();
        }
        ranges.reverse();
        let mut after = None;
        let mut all = Vec::new();
        loop {
            let page = pending
                .pending_in_ranges_after(&ranges, 1, after.as_ref())
                .unwrap();
            if page.is_empty() {
                break;
            }
            assert!(all.len() < 503, "cursor repeated a pending row");
            after = page.last().cloned();
            all.extend(page);
        }
        assert_eq!(all.len(), 503);
        assert_eq!(all[0], (key.clone(), rev, false));
        assert_eq!(all[1], (key.clone(), rev, true));
        assert!(all.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(
            pending.pending_in_ranges(&ranges, 1).unwrap(),
            vec![all[0].clone()]
        );
    }
}
