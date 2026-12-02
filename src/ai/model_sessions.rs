//! Session storage and request pinning, owned by the runtime's sessions mutex.

use std::collections::{HashMap, VecDeque};

use super::ModelKind;

const MANGAJANAI_SESSION_LIMIT: usize = 2;

struct MangaSessionUse {
    kind: ModelKind,
    pins: usize,
}

/// Ordinary models remain cached until explicitly removed. MangaJaNai models
/// additionally have request pins and a most-recently-acquired-first LRU.
/// All access, including creation and session destruction, uses the owning
/// runtime's existing sessions mutex; this store does not add another lock.
pub(super) struct ModelSessions<S> {
    sessions: HashMap<ModelKind, S>,
    manga_lru: VecDeque<MangaSessionUse>,
}

impl<S> ModelSessions<S> {
    pub(super) fn new() -> Self {
        Self {
            sessions: HashMap::new(),
            manga_lru: VecDeque::new(),
        }
    }

    pub(super) fn contains_key(&self, kind: &ModelKind) -> bool {
        self.sessions.contains_key(kind)
    }

    /// Tile access does not change recency: the request acquisition owns it.
    pub(super) fn get_mut(&mut self, kind: &ModelKind) -> Option<&mut S> {
        self.sessions.get_mut(kind)
    }

    /// Test fixtures for ordinary models need no MangaJaNai lease metadata.
    #[cfg(test)]
    pub(super) fn insert(&mut self, kind: ModelKind, session: S) -> Option<S> {
        assert!(!kind.is_mangajanai(), "MangaJaNai requires acquire_with");
        self.sessions.insert(kind, session)
    }

    #[cfg(test)]
    pub(super) fn lease_count(&self, kind: ModelKind) -> usize {
        self.manga_lru
            .iter()
            .find(|entry| entry.kind == kind)
            .map_or(0, |entry| entry.pins)
    }

    /// Explicit unload must preserve a session still owned by a request.
    pub(super) fn remove(&mut self, kind: &ModelKind) -> Option<S> {
        if let Some(position) = self.manga_lru.iter().position(|entry| entry.kind == *kind) {
            if self.manga_lru[position].pins != 0 {
                return None;
            }
            self.manga_lru.remove(position);
        }
        self.sessions.remove(kind)
    }

    /// Acquire one request pin, loading only when the session is absent.
    /// Non-MangaJaNai sessions deliberately have neither pins nor LRU metadata.
    pub(super) fn acquire_with<E>(
        &mut self,
        kind: ModelKind,
        create: impl FnOnce() -> Result<S, E>,
    ) -> Result<(), E> {
        if self.sessions.contains_key(&kind) {
            if kind.is_mangajanai() {
                let position = self
                    .manga_lru
                    .iter()
                    .position(|entry| entry.kind == kind)
                    .expect("cached MangaJaNai session has lease metadata");
                let mut entry = self.manga_lru.remove(position).unwrap();
                entry.pins += 1;
                self.manga_lru.push_front(entry);
            }
            return Ok(());
        }

        if kind.is_mangajanai() {
            // Drop unused sessions before allocating the new one, avoiding an
            // unnecessary N+1 memory peak. All-pinned entries may exceed N.
            self.trim_manga_to(MANGAJANAI_SESSION_LIMIT - 1);
        }
        let session = create()?;
        self.sessions.insert(kind, session);
        if kind.is_mangajanai() {
            self.manga_lru.push_front(MangaSessionUse { kind, pins: 1 });
        }
        Ok(())
    }

    /// Legacy non-MangaJaNai loading keeps its existing unleased lifetime.
    pub(super) fn load_unleased_with<E>(
        &mut self,
        kind: ModelKind,
        create: impl FnOnce() -> Result<S, E>,
    ) -> Result<(), E> {
        assert!(!kind.is_mangajanai(), "MangaJaNai requires acquire_with");
        self.acquire_with(kind, create)
    }

    /// Called by the request lease's Drop, including during unwinding. Releasing
    /// an ordinary model or an already absent entry has no bookkeeping effect.
    pub(super) fn release(&mut self, kind: ModelKind) {
        if let Some(entry) = self.manga_lru.iter_mut().find(|entry| entry.kind == kind) {
            if entry.pins != 0 {
                entry.pins -= 1;
            }
            self.trim_manga_to(MANGAJANAI_SESSION_LIMIT);
        }
    }

    fn trim_manga_to(&mut self, limit: usize) {
        while self.manga_lru.len() > limit {
            let Some(position) = self.manga_lru.iter().rposition(|entry| entry.pins == 0) else {
                break;
            };
            let entry = self.manga_lru.remove(position).unwrap();
            // Complete session destruction here, before a caller can create
            // another session. Do not retain the removed value for logging.
            drop(self.sessions.remove(&entry.kind));
            crate::logger::log(&format!(
                "[AI] MangaJaNai session evicted {:?} (kept: {})",
                entry.kind,
                self.manga_lru
                    .iter()
                    .map(|entry| format!("{:?}", entry.kind))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;

    const A: ModelKind = ModelKind::UpscaleMangaJaNai2x1200p;
    const B: ModelKind = ModelKind::UpscaleMangaJaNai2x1300p;
    const C: ModelKind = ModelKind::UpscaleMangaJaNai4x1400p;
    const D: ModelKind = ModelKind::UpscaleMangaJaNai4x1500p;
    const COLOR: ModelKind = ModelKind::UpscaleRealEsrganX4Plus;

    #[derive(Default)]
    struct Lifetime {
        live: usize,
        peak: usize,
        events: Vec<(ModelKind, &'static str)>,
    }

    struct FakeSession {
        kind: ModelKind,
        lifetime: Rc<RefCell<Lifetime>>,
        tiles: usize,
    }

    impl FakeSession {
        fn new(kind: ModelKind, lifetime: &Rc<RefCell<Lifetime>>) -> Self {
            let mut state = lifetime.borrow_mut();
            state.live += 1;
            state.peak = state.peak.max(state.live);
            state.events.push((kind, "create"));
            Self {
                kind,
                lifetime: lifetime.clone(),
                tiles: 0,
            }
        }
    }

    impl Drop for FakeSession {
        fn drop(&mut self) {
            let mut state = self.lifetime.borrow_mut();
            state.live -= 1;
            state.events.push((self.kind, "drop"));
        }
    }

    fn acquire(
        sessions: &mut ModelSessions<FakeSession>,
        kind: ModelKind,
        lifetime: &Rc<RefCell<Lifetime>>,
    ) {
        sessions
            .acquire_with(kind, || Ok::<_, ()>(FakeSession::new(kind, lifetime)))
            .unwrap();
    }

    fn cache(
        sessions: &mut ModelSessions<FakeSession>,
        kind: ModelKind,
        lifetime: &Rc<RefCell<Lifetime>>,
    ) {
        acquire(sessions, kind, lifetime);
        sessions.release(kind);
    }

    #[test]
    fn oldest_unleased_session_is_evicted() {
        let lifetime = Rc::default();
        let mut sessions = ModelSessions::new();
        cache(&mut sessions, A, &lifetime);
        cache(&mut sessions, B, &lifetime);
        cache(&mut sessions, C, &lifetime);
        assert!(!sessions.contains_key(&A));
        assert!(sessions.contains_key(&B));
        assert!(sessions.contains_key(&C));
        assert_eq!(lifetime.borrow().live, 2);
    }

    #[test]
    fn cycling_all_fourteen_models_keeps_two_live_sessions() {
        let lifetime = Rc::default();
        let mut sessions = ModelSessions::new();
        for _ in 0..2 {
            for model in crate::mangajanai_addon::MODELS {
                cache(&mut sessions, model.kind, &lifetime);
                assert!(lifetime.borrow().live <= MANGAJANAI_SESSION_LIMIT);
            }
        }
        assert_eq!(lifetime.borrow().peak, MANGAJANAI_SESSION_LIMIT);
        assert_eq!(sessions.manga_lru.len(), MANGAJANAI_SESSION_LIMIT);
        assert_eq!(
            lifetime
                .borrow()
                .events
                .iter()
                .filter(|(_, event)| *event == "create")
                .count(),
            28
        );
    }

    #[test]
    fn reacquisition_updates_lru_without_recreating_session() {
        let lifetime = Rc::default();
        let mut sessions = ModelSessions::new();
        cache(&mut sessions, A, &lifetime);
        cache(&mut sessions, B, &lifetime);
        sessions
            .acquire_with(A, || -> Result<FakeSession, ()> {
                panic!("already loaded")
            })
            .unwrap();
        sessions.release(A);
        cache(&mut sessions, C, &lifetime);
        assert!(sessions.contains_key(&A));
        assert!(!sessions.contains_key(&B));
        assert!(sessions.contains_key(&C));
    }

    #[test]
    fn tile_access_does_not_replace_request_recency() {
        let lifetime = Rc::default();
        let mut sessions = ModelSessions::new();
        cache(&mut sessions, A, &lifetime);
        cache(&mut sessions, B, &lifetime);
        sessions.get_mut(&A).unwrap().tiles += 1;
        cache(&mut sessions, C, &lifetime);
        assert!(!sessions.contains_key(&A));
        assert!(sessions.contains_key(&B));
    }

    #[test]
    fn leased_oldest_session_is_skipped_and_remains_usable() {
        let lifetime = Rc::default();
        let mut sessions = ModelSessions::new();
        acquire(&mut sessions, A, &lifetime);
        sessions.get_mut(&A).unwrap().tiles += 1;
        cache(&mut sessions, B, &lifetime);
        cache(&mut sessions, C, &lifetime);
        assert!(!sessions.contains_key(&B));
        sessions.get_mut(&A).unwrap().tiles += 1;
        assert_eq!(sessions.get_mut(&A).unwrap().tiles, 2);
        sessions.release(A);
    }

    #[test]
    fn all_pinned_sessions_can_exceed_limit_and_release_trims_them() {
        let lifetime = Rc::default();
        let mut sessions = ModelSessions::new();
        for kind in [A, B, C, D] {
            acquire(&mut sessions, kind, &lifetime);
        }
        assert_eq!(lifetime.borrow().live, 4);
        sessions.release(B);
        assert!(!sessions.contains_key(&B));
        assert_eq!(lifetime.borrow().live, 3);
        sessions.release(A);
        assert!(!sessions.contains_key(&A));
        assert_eq!(lifetime.borrow().live, 2);
        sessions.release(C);
        sessions.release(D);
        assert!(sessions.contains_key(&C));
        assert!(sessions.contains_key(&D));
    }

    #[test]
    fn two_leases_for_one_kind_require_two_releases() {
        let lifetime = Rc::default();
        let mut sessions = ModelSessions::new();
        for kind in [A, A, B, C] {
            acquire(&mut sessions, kind, &lifetime);
        }
        sessions.release(A);
        assert!(sessions.contains_key(&A));
        assert_eq!(lifetime.borrow().live, 3);
        assert!(sessions.remove(&A).is_none());
        sessions.release(A);
        assert!(!sessions.contains_key(&A));
        assert_eq!(lifetime.borrow().live, 2);
    }

    #[test]
    fn eviction_drops_old_session_before_creating_replacement() {
        let lifetime = Rc::default();
        let mut sessions = ModelSessions::new();
        cache(&mut sessions, A, &lifetime);
        cache(&mut sessions, B, &lifetime);
        acquire(&mut sessions, C, &lifetime);
        let state = lifetime.borrow();
        assert_eq!(state.peak, 2);
        assert_eq!(
            state.events,
            [(A, "create"), (B, "create"), (A, "drop"), (C, "create")]
        );
    }

    #[test]
    fn failed_creation_does_not_pin_or_restore_evicted_session() {
        let lifetime = Rc::default();
        let mut sessions = ModelSessions::new();
        cache(&mut sessions, A, &lifetime);
        cache(&mut sessions, B, &lifetime);
        assert_eq!(
            sessions.acquire_with(C, || Err("creation failed")),
            Err("creation failed")
        );
        assert!(!sessions.contains_key(&A));
        assert!(!sessions.contains_key(&C));
        assert_eq!(sessions.manga_lru.len(), 1);
        assert_eq!(lifetime.borrow().live, 1);
        sessions.release(C);
        cache(&mut sessions, C, &lifetime);
        assert_eq!(sessions.manga_lru.front().unwrap().pins, 0);
    }

    #[test]
    fn ordinary_sessions_have_no_pin_or_lru_metadata_and_are_never_evicted() {
        let lifetime = Rc::default();
        let mut sessions = ModelSessions::new();
        for kind in [COLOR, ModelKind::DenoiseRealplksr, ModelKind::SubjectMatte] {
            acquire(&mut sessions, kind, &lifetime);
        }
        assert!(sessions.manga_lru.is_empty());
        for kind in [A, B, C, D] {
            cache(&mut sessions, kind, &lifetime);
        }
        for kind in [COLOR, ModelKind::DenoiseRealplksr, ModelKind::SubjectMatte] {
            assert!(sessions.contains_key(&kind));
            sessions.release(kind);
        }
        assert_eq!(sessions.manga_lru.len(), 2);
        assert_eq!(lifetime.borrow().live, 5);
    }

    #[test]
    fn alternating_color_and_mono_loads_each_only_once() {
        let lifetime = Rc::default();
        let mut sessions = ModelSessions::new();
        for kind in [COLOR, A, COLOR, A, COLOR, A] {
            cache(&mut sessions, kind, &lifetime);
            sessions.get_mut(&kind).unwrap().tiles += 1;
        }
        assert_eq!(lifetime.borrow().events, [(COLOR, "create"), (A, "create")]);
        assert_eq!(sessions.get_mut(&COLOR).unwrap().tiles, 3);
        assert_eq!(sessions.get_mut(&A).unwrap().tiles, 3);
    }

    #[test]
    fn explicit_unload_preserves_pinned_session_then_removes_its_metadata() {
        let lifetime = Rc::default();
        let mut sessions = ModelSessions::new();
        acquire(&mut sessions, A, &lifetime);
        assert!(sessions.remove(&A).is_none());
        assert_eq!(lifetime.borrow().live, 1);
        sessions.release(A);
        drop(sessions.remove(&A).unwrap());
        assert!(sessions.manga_lru.is_empty());
        assert_eq!(lifetime.borrow().live, 0);
        cache(&mut sessions, A, &lifetime);
        assert_eq!(sessions.manga_lru.front().unwrap().pins, 0);
    }

    #[test]
    fn unleased_ordinary_loading_reuses_and_can_unload_session() {
        let lifetime = Rc::default();
        let mut sessions = ModelSessions::new();
        sessions
            .load_unleased_with(COLOR, || Ok::<_, ()>(FakeSession::new(COLOR, &lifetime)))
            .unwrap();
        sessions
            .load_unleased_with(COLOR, || -> Result<FakeSession, ()> {
                panic!("already loaded")
            })
            .unwrap();
        assert!(sessions.manga_lru.is_empty());
        drop(sessions.remove(&COLOR));
        assert_eq!(lifetime.borrow().live, 0);
    }

    #[test]
    fn dropping_store_destroys_every_session_including_pinned_ones() {
        let lifetime = Rc::default();
        let mut sessions = ModelSessions::new();
        for kind in [COLOR, A, B, C] {
            acquire(&mut sessions, kind, &lifetime);
        }
        assert_eq!(lifetime.borrow().live, 4);
        drop(sessions);
        assert_eq!(lifetime.borrow().live, 0);
    }

    struct WorkerLease {
        sessions: Rc<RefCell<ModelSessions<FakeSession>>>,
        kind: ModelKind,
    }

    impl Drop for WorkerLease {
        fn drop(&mut self) {
            self.sessions.borrow_mut().release(self.kind);
        }
    }

    fn worker_acquire(
        sources: &mut crate::ai::trt_model_source::LoadedTrtSources,
        sessions: &Rc<RefCell<ModelSessions<FakeSession>>>,
        lifetime: &Rc<RefCell<Lifetime>>,
        source: &crate::ai::trt_model_source::TrtModelSource,
    ) -> WorkerLease {
        let kind = source.kind();
        sources
            .acquire_with(
                source,
                || sessions.borrow().contains_key(&kind),
                || {
                    let mut store = sessions.borrow_mut();
                    drop(store.remove(&kind));
                    acquire(&mut store, kind, lifetime);
                    Ok::<_, ()>(WorkerLease {
                        sessions: sessions.clone(),
                        kind,
                    })
                },
                || {
                    sessions
                        .borrow_mut()
                        .acquire_with(kind, || -> Result<FakeSession, ()> {
                            panic!("a live source hit must acquire without creating")
                        })
                        .unwrap();
                    Ok(WorkerLease {
                        sessions: sessions.clone(),
                        kind,
                    })
                },
            )
            .unwrap()
    }

    fn worker_source(
        kind: ModelKind,
        admission: &str,
    ) -> crate::ai::trt_model_source::TrtModelSource {
        crate::ai::trt_model_source::TrtModelSource::MangaJaNai {
            kind,
            onnx_path: format!("{admission}/{}.onnx", kind.as_str()).into(),
            engine_dir: format!("{admission}/engines").into(),
        }
    }

    #[test]
    fn worker_infer_reloads_evicted_session_even_when_parent_source_cache_hits() {
        use crate::ai::trt_model_source::LoadedTrtSources;

        let lifetime = Rc::default();
        let sessions = Rc::new(RefCell::new(ModelSessions::new()));
        let mut parent = LoadedTrtSources::default();
        let mut worker = LoadedTrtSources::default();
        let mut load_commands = 0;
        // Each request first uses the parent's LoadModel optimization, then
        // repeats its source on Infer, as the production pool does.
        for kind in [A, B, A, C, B] {
            let source = worker_source(kind, "admission-a");
            parent
                .load_if_needed(
                    &source,
                    || true,
                    || {
                        load_commands += 1;
                        drop(worker_acquire(&mut worker, &sessions, &lifetime, &source));
                        Ok::<_, ()>(())
                    },
                )
                .unwrap();
            let lease = worker_acquire(&mut worker, &sessions, &lifetime, &source);
            let mut store = sessions.borrow_mut();
            assert_eq!(store.lease_count(kind), 1);
            store.get_mut(&kind).unwrap().tiles += 1;
            drop(store);
            drop(lease);
            assert!(lifetime.borrow().live <= 2);
        }
        assert_eq!(
            load_commands, 3,
            "the final B request was a stale parent hit"
        );
        assert_eq!(lifetime.borrow().peak, 2);
        assert_eq!(
            lifetime
                .borrow()
                .events
                .iter()
                .filter(|(_, event)| *event == "create")
                .count(),
            4
        );
        assert!(sessions.borrow().contains_key(&B));
        assert!(sessions.borrow().contains_key(&C));
        assert!(!sessions.borrow().contains_key(&A));
        assert_eq!(sessions.borrow().lease_count(B), 0);
    }

    #[test]
    fn worker_infer_replaces_same_kind_source_after_another_request_changed_it() {
        use crate::ai::trt_model_source::LoadedTrtSources;

        let lifetime = Rc::default();
        let sessions = Rc::new(RefCell::new(ModelSessions::new()));
        let mut worker = LoadedTrtSources::default();
        let source_a = worker_source(A, "admission-a");
        let source_b = worker_source(A, "admission-b");
        for source in [&source_a, &source_b, &source_a] {
            let lease = worker_acquire(&mut worker, &sessions, &lifetime, source);
            assert_eq!(sessions.borrow().lease_count(A), 1);
            drop(lease);
        }
        assert_eq!(lifetime.borrow().peak, 1);
        assert_eq!(
            lifetime.borrow().events,
            [
                (A, "create"),
                (A, "drop"),
                (A, "create"),
                (A, "drop"),
                (A, "create")
            ]
        );
    }

    #[test]
    fn main_and_worker_manga_limits_remain_independent_across_fourteen_model_cycles() {
        use crate::ai::trt_model_source::LoadedTrtSources;

        let main_lifetime = Rc::default();
        let worker_lifetime = Rc::default();
        let mut main = ModelSessions::new();
        cache(&mut main, A, &main_lifetime);
        cache(&mut main, B, &main_lifetime);
        let worker = Rc::new(RefCell::new(ModelSessions::new()));
        let mut worker_sources = LoadedTrtSources::default();
        for _ in 0..2 {
            for model in crate::mangajanai_addon::MODELS {
                let source = worker_source(model.kind, "worker-admission");
                let lease = worker_acquire(&mut worker_sources, &worker, &worker_lifetime, &source);
                assert_eq!(worker.borrow().lease_count(model.kind), 1);
                drop(lease);
                assert!(worker_lifetime.borrow().live <= 2);
                assert!(main.contains_key(&A));
                assert!(main.contains_key(&B));
            }
        }
        assert_eq!(main_lifetime.borrow().peak, 2);
        assert_eq!(
            main_lifetime.borrow().events,
            [(A, "create"), (B, "create")]
        );
        assert_eq!(worker_lifetime.borrow().peak, 2);
        assert_eq!(
            worker_lifetime
                .borrow()
                .events
                .iter()
                .filter(|(_, event)| *event == "create")
                .count(),
            28
        );
        assert_eq!(
            main_lifetime.borrow().live + worker_lifetime.borrow().live,
            4
        );
        drop(worker);
        assert_eq!(worker_lifetime.borrow().live, 0);
        assert_eq!(main_lifetime.borrow().live, 2);
    }
}
