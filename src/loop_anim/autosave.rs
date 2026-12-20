use super::{draft_writer::LoopAnimDraftWriter, model::LoopAnimDoc};
use std::{
    sync::{Arc, atomic::AtomicBool},
    time::{Duration, Instant},
};
pub(crate) struct LoopAnimAutosave {
    pub source_key: String,
    pub written: u64,
    pub due: Option<Instant>,
    observed: u64,
    notice: Arc<AtomicBool>,
}
impl LoopAnimAutosave {
    pub(crate) fn new(source_key: String, revision: u64) -> Self {
        Self {
            source_key,
            written: revision,
            observed: revision,
            due: None,
            notice: Arc::new(AtomicBool::new(false)),
        }
    }
    pub(crate) fn observe(&mut self, revision: u64, now: Instant) {
        if revision != self.observed {
            self.observed = revision;
            self.due = Some(now + Duration::from_millis(1500));
        }
    }
    pub(crate) fn flush(
        &mut self,
        writer: &LoopAnimDraftWriter,
        doc: Arc<LoopAnimDoc>,
        revision: u64,
        now: Instant,
        closing: bool,
    ) -> Result<(), String> {
        self.observe(revision, now);
        if revision != self.written && (closing || self.due.is_some_and(|due| now >= due)) {
            let result = writer.save(self.source_key.clone(), doc, self.notice.clone());
            self.written = revision;
            self.due = None;
            if let Err(error) = result {
                if !self.notice.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    return Err(error);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{draft_writer::LoopAnimDraftProcessOwner, store};
    use super::*;
    #[test]
    fn loop_anim_autosave_deadline_extends_and_unchanged_close_never_writes() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut owner, release) = LoopAnimDraftProcessOwner::paused(tmp.path().to_owned());
        let writer = owner.client();
        let doc = Arc::new(store::test_doc(&tmp.path().join("a.png")));
        let key = "key".to_string();
        let now = Instant::now();
        let mut save = LoopAnimAutosave::new(key.clone(), 0);
        save.flush(&writer, doc.clone(), 0, now, true).unwrap();
        assert!(!writer.is_busy());
        save.flush(&writer, doc.clone(), 1, now, false).unwrap();
        save.flush(
            &writer,
            doc.clone(),
            1,
            now + Duration::from_millis(1499),
            false,
        )
        .unwrap();
        assert!(!writer.is_busy());
        save.flush(&writer, doc.clone(), 2, now + Duration::from_secs(1), false)
            .unwrap();
        assert_eq!(save.due, Some(now + Duration::from_millis(2500)));
        save.flush(
            &writer,
            doc.clone(),
            2,
            now + Duration::from_millis(2499),
            false,
        )
        .unwrap();
        assert!(!writer.is_busy());
        save.flush(
            &writer,
            doc.clone(),
            2,
            now + Duration::from_millis(2500),
            false,
        )
        .unwrap();
        assert!(writer.is_busy());
        assert_eq!(save.written, 2);
        save.flush(
            &writer,
            doc.clone(),
            3,
            now + Duration::from_millis(2501),
            true,
        )
        .unwrap();
        assert_eq!(save.written, 3);
        assert!(save.due.is_none());
        release.send(()).unwrap();
        owner.shutdown_and_join();
        assert!(
            store::read_draft(tmp.path(), &key, doc.source.clone())
                .unwrap()
                .is_some()
        );
    }
}
