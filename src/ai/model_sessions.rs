//! Session storage and request pinning, owned by the runtime's sessions mutex.

use std::collections::{HashMap, VecDeque};

use super::ModelKind;
use crate::ai::model_catalog::UpscaleModelRef;
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};

const MANGAJANAI_SESSION_LIMIT: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionGroup {
    Upscale = 0,
    MangaJaNai = 1,
    Retained = 2,
}

impl SessionGroup {
    fn limit(self, upscale_limit: &AtomicU32) -> usize {
        match self {
            Self::Upscale => upscale_limit.load(Ordering::Relaxed).clamp(1, 5) as usize,
            Self::MangaJaNai => MANGAJANAI_SESSION_LIMIT,
            Self::Retained => usize::MAX,
        }
    }
}

/// The sole group membership table, shared by main and TensorRT runtimes.
pub(super) fn session_group(kind: impl Into<UpscaleModelRef>) -> Option<SessionGroup> {
    let UpscaleModelRef::Builtin(kind) = kind.into() else {
        return Some(SessionGroup::Upscale);
    };
    if let Some(entry) = super::super::model_catalog::builtin(kind) {
        return Some(if entry.upscale_session {
            SessionGroup::Upscale
        } else {
            SessionGroup::Retained
        });
    }
    if kind == ModelKind::SubjectMatte {
        None
    } else {
        Some(if kind.is_mangajanai() {
            SessionGroup::MangaJaNai
        } else {
            SessionGroup::Retained
        })
    }
}

struct SessionUse {
    kind: UpscaleModelRef,
    pins: usize,
}

/// Each group has request pins and a most-recently-acquired-first LRU.
/// Retained sessions have no capacity limit. All creation/destruction
/// and bookkeeping use the runtime's existing sessions mutex; no extra lock.
pub(super) struct ModelSessions<S> {
    pub(super) seen_epoch: u64,
    sessions: HashMap<UpscaleModelRef, S>,
    group_lru: [VecDeque<SessionUse>; 3],
    upscale_resident_limit: Arc<AtomicU32>,
}

impl<S> ModelSessions<S> {
    #[cfg(test)]
    pub(super) fn new() -> Self {
        Self::with_upscale_resident_limit(Arc::new(AtomicU32::new(
            crate::settings::AI_UPSCALE_RESIDENT_LIMIT_DEFAULT,
        )))
    }

    pub(super) fn with_upscale_resident_limit(upscale_resident_limit: Arc<AtomicU32>) -> Self {
        Self {
            seen_epoch: 0,
            upscale_resident_limit,
            sessions: HashMap::new(),
            group_lru: std::array::from_fn(|_| VecDeque::new()),
        }
    }

    pub(super) fn sync(&mut self, current: u64) {
        if self.seen_epoch != current {
            self.sessions.clear();
            for lru in &mut self.group_lru {
                lru.clear();
            }
            self.seen_epoch = current;
        }
    }

    pub(super) fn release_epoch(&mut self, kind: impl Into<UpscaleModelRef>, epoch: u64) {
        if self.seen_epoch == epoch {
            self.release(kind);
        }
    }

    #[cfg(test)]
    pub(super) fn len_for_test(&self) -> usize {
        self.sessions.len()
    }

    pub(super) fn contains_key(&self, kind: &(impl Copy + Into<UpscaleModelRef>)) -> bool {
        let kind: UpscaleModelRef = (*kind).into();
        self.sessions.contains_key(&kind)
    }

    /// Tile access does not change recency: the request acquisition owns it.
    pub(super) fn get_mut(&mut self, kind: &(impl Copy + Into<UpscaleModelRef>)) -> Option<&mut S> {
        let kind: UpscaleModelRef = (*kind).into();
        self.sessions.get_mut(&kind)
    }

    /// Test fixtures insert an unpinned cached session.
    #[cfg(test)]
    pub(super) fn insert(&mut self, kind: impl Into<UpscaleModelRef>, session: S) -> Option<S> {
        let kind: UpscaleModelRef = kind.into();
        assert_ne!(
            kind,
            UpscaleModelRef::Builtin(ModelKind::SubjectMatte),
            "SubjectMatte is transient"
        );
        let previous = self.sessions.insert(kind, session);
        if let Some(group) = session_group(kind) {
            let lru = &mut self.group_lru[group as usize];
            if !lru.iter().any(|entry| entry.kind == kind) {
                lru.push_front(SessionUse { kind, pins: 0 });
            }
        }
        previous
    }

    #[cfg(test)]
    pub(super) fn lease_count(&self, kind: impl Into<UpscaleModelRef>) -> usize {
        let kind: UpscaleModelRef = kind.into();
        session_group(kind)
            .and_then(|group| {
                self.group_lru[group as usize]
                    .iter()
                    .find(|entry| entry.kind == kind)
            })
            .map_or(0, |entry| entry.pins)
    }

    /// Explicit unload must preserve a session still owned by a request.
    pub(super) fn remove(&mut self, kind: &(impl Copy + Into<UpscaleModelRef>)) -> Option<S> {
        let kind: UpscaleModelRef = (*kind).into();
        if let Some(group) = session_group(kind) {
            let lru = &mut self.group_lru[group as usize];
            if let Some(position) = lru.iter().position(|entry| entry.kind == kind) {
                if lru[position].pins != 0 {
                    return None;
                }
                lru.remove(position);
            }
        }
        self.sessions.remove(&kind)
    }

    /// Acquire one request pin, loading only when the session is absent.
    pub(super) fn acquire_with<E>(
        &mut self,
        kind: impl Into<UpscaleModelRef>,
        create: impl FnOnce() -> Result<S, E>,
    ) -> Result<(), E> {
        let kind: UpscaleModelRef = kind.into();
        assert_ne!(
            kind,
            UpscaleModelRef::Builtin(ModelKind::SubjectMatte),
            "SubjectMatte is transient"
        );
        let group = session_group(kind);
        if self.sessions.contains_key(&kind) {
            if let Some(group) = group {
                let lru = &mut self.group_lru[group as usize];
                let position = lru
                    .iter()
                    .position(|entry| entry.kind == kind)
                    .expect("cached grouped session has lease metadata");
                let mut entry = lru.remove(position).unwrap();
                entry.pins += 1;
                lru.push_front(entry);
            }
            return Ok(());
        }
        if let Some(group) = group {
            // Destroy unpinned sessions before allocating. Only all-pinned
            // entries may temporarily require more than the group's limit.
            self.trim_to(group, group.limit(&self.upscale_resident_limit) - 1);
        }
        let session = create()?;
        self.sessions.insert(kind, session);
        if let Some(group) = group {
            self.group_lru[group as usize].push_front(SessionUse { kind, pins: 1 });
        }
        Ok(())
    }

    /// Called by the request lease's Drop, including during unwinding.
    pub(super) fn release(&mut self, kind: impl Into<UpscaleModelRef>) {
        let kind: UpscaleModelRef = kind.into();
        if let Some(group) = session_group(kind) {
            if let Some(entry) = self.group_lru[group as usize]
                .iter_mut()
                .find(|entry| entry.kind == kind)
            {
                if entry.pins != 0 {
                    entry.pins -= 1;
                }
                self.trim_to(group, group.limit(&self.upscale_resident_limit));
            }
        }
    }

    pub(super) fn release_unpinned(&mut self) -> Vec<UpscaleModelRef> {
        let mut removed = Vec::new();
        for lru in &mut self.group_lru {
            lru.retain(|entry| {
                if entry.pins != 0 {
                    return true;
                }
                self.sessions.remove(&entry.kind);
                removed.push(entry.kind);
                false
            });
        }
        removed
    }

    fn trim_to(&mut self, group: SessionGroup, limit: usize) {
        let lru = &mut self.group_lru[group as usize];
        while lru.len() > limit {
            let Some(position) = lru.iter().rposition(|entry| entry.pins == 0) else {
                break;
            };
            let entry = lru.remove(position).unwrap();
            drop(self.sessions.remove(&entry.kind));
            crate::log!(
                "[AI] session evicted {:?} group={group:?} (kept: {})",
                entry.kind.log_label().as_ref(),
                mimageviewer_safe_log::SafeValue::array(
                    lru.iter()
                        .map(|entry| { crate::perf_value!(entry.kind.log_label().as_ref()) })
                )
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;

    #[test]
    fn ai_1126_epoch_sync_drops_pinned_sessions_and_old_release_preserves_new_pin() {
        let lifetime = Rc::default();
        let mut sessions = ModelSessions::new();
        acquire(&mut sessions, A, &lifetime);
        cache(&mut sessions, COLOR, &lifetime);
        sessions.sync(1);
        assert_eq!(lifetime.borrow().live, 0);
        assert!(sessions.group_lru.iter().all(VecDeque::is_empty));
        assert!(!sessions.contains_key(&A));
        acquire(&mut sessions, A, &lifetime);
        sessions.release_epoch(A, 0);
        assert_eq!(sessions.lease_count(A), 1);
        sessions.sync(1);
        assert_eq!(lifetime.borrow().live, 1);
        sessions.release_epoch(A, 1);
        assert_eq!(sessions.lease_count(A), 0);
        assert_eq!(
            lifetime
                .borrow()
                .events
                .iter()
                .filter(|(_, event)| *event == "create")
                .count(),
            3
        );
    }

    #[test]
    fn user_models_share_ordinary_lru_and_keep_request_pins_independent() {
        use crate::ai::model_catalog::UserModelId;
        let limit = Arc::new(AtomicU32::new(1));
        let mut sessions = ModelSessions::with_upscale_resident_limit(limit);
        let user = UpscaleModelRef::User(UserModelId([1; 16]));
        let other = UpscaleModelRef::User(UserModelId([2; 16]));
        let builtin = ModelKind::UpscaleRealEsrGeneralV3;
        assert_eq!(session_group(user), session_group(builtin));
        sessions.acquire_with(user, || Ok::<_, ()>(10)).unwrap();
        sessions
            .acquire_with(user, || -> Result<i32, ()> { panic!("reuse user session") })
            .unwrap();
        sessions.acquire_with(builtin, || Ok::<_, ()>(20)).unwrap();
        sessions.release(builtin);
        assert!(!sessions.contains_key(&builtin));
        assert_eq!(sessions.lease_count(user), 2);
        assert!(sessions.remove(&user).is_none());
        sessions.release(user);
        assert_eq!(sessions.lease_count(user), 1);
        sessions.acquire_with(other, || Ok::<_, ()>(30)).unwrap();
        sessions.release(user);
        assert!(!sessions.contains_key(&user));
        assert_eq!(sessions.get_mut(&other), Some(&mut 30));
        sessions.release(other);
        assert_eq!(sessions.lease_count(other), 0);
    }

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
        assert_eq!(
            sessions.group_lru[SessionGroup::MangaJaNai as usize].len(),
            MANGAJANAI_SESSION_LIMIT
        );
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
        assert_eq!(
            sessions.group_lru[SessionGroup::MangaJaNai as usize].len(),
            1
        );
        assert_eq!(lifetime.borrow().live, 1);
        sessions.release(C);
        cache(&mut sessions, C, &lifetime);
        assert_eq!(
            sessions.group_lru[SessionGroup::MangaJaNai as usize]
                .front()
                .unwrap()
                .pins,
            0
        );
    }

    #[test]
    fn idle_1308_retained_models_are_pinned_and_have_no_capacity_eviction() {
        let lifetime = Rc::default();
        let mut sessions = ModelSessions::new();
        for kind in [
            ModelKind::InpaintMiGan,
            ModelKind::DenoiseRealplksr,
            ModelKind::DepthDa3MonoLarge,
        ] {
            acquire(&mut sessions, kind, &lifetime);
        }
        assert_eq!(sessions.group_lru[SessionGroup::Retained as usize].len(), 3);
        for kind in ORDINARY.into_iter().chain([A, B, C, D]) {
            cache(&mut sessions, kind, &lifetime);
        }
        for kind in [
            ModelKind::InpaintMiGan,
            ModelKind::DenoiseRealplksr,
            ModelKind::DepthDa3MonoLarge,
        ] {
            assert!(sessions.contains_key(&kind));
            sessions.release(kind);
        }
        assert_eq!(
            sessions.group_lru[SessionGroup::MangaJaNai as usize].len(),
            2
        );
        assert_eq!(lifetime.borrow().live, 8);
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
        assert!(sessions.group_lru[SessionGroup::MangaJaNai as usize].is_empty());
        assert_eq!(lifetime.borrow().live, 0);
        cache(&mut sessions, A, &lifetime);
        assert_eq!(
            sessions.group_lru[SessionGroup::MangaJaNai as usize]
                .front()
                .unwrap()
                .pins,
            0
        );
    }

    #[test]
    fn idle_1308_retained_double_acquisition_keeps_session_until_both_return() {
        let lifetime = Rc::default();
        let mut sessions = ModelSessions::new();
        sessions
            .acquire_with(ModelKind::DenoiseRealplksr, || {
                Ok::<_, ()>(FakeSession::new(ModelKind::DenoiseRealplksr, &lifetime))
            })
            .unwrap();
        sessions
            .acquire_with(
                ModelKind::DenoiseRealplksr,
                || -> Result<FakeSession, ()> { panic!("already loaded") },
            )
            .unwrap();
        assert!(sessions.group_lru[SessionGroup::MangaJaNai as usize].is_empty());
        assert!(sessions.release_unpinned().is_empty());
        sessions.release(ModelKind::DenoiseRealplksr);
        assert!(sessions.release_unpinned().is_empty());
        sessions.release(ModelKind::DenoiseRealplksr);
        assert_eq!(
            sessions.release_unpinned(),
            vec![ModelKind::DenoiseRealplksr.into()]
        );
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

    #[test]
    fn idle_1308_release_all_groups_recreate_and_reject_old_epoch_return() {
        let lifetime = Rc::default();
        let mut sessions = ModelSessions::new();
        let kinds = [COLOR, A, ModelKind::DepthDa3MonoLarge];
        for kind in kinds {
            acquire(&mut sessions, kind, &lifetime);
        }
        assert!(sessions.release_unpinned().is_empty());
        for kind in kinds {
            sessions.release(kind);
        }
        assert_eq!(sessions.release_unpinned().len(), 3);
        assert_eq!(lifetime.borrow().live, 0);
        for kind in kinds {
            acquire(&mut sessions, kind, &lifetime);
        }
        assert_eq!(lifetime.borrow().live, 3);
        sessions.sync(1);
        for kind in kinds {
            acquire(&mut sessions, kind, &lifetime);
            sessions.release_epoch(kind, 0);
            assert_eq!(sessions.lease_count(kind), 1);
        }
        assert!(sessions.release_unpinned().is_empty());
    }

    const ORDINARY: [ModelKind; 6] = [
        ModelKind::UpscaleRealEsrganX4Plus,
        ModelKind::UpscaleRealEsrganAnime6B,
        ModelKind::UpscaleRealEsrGeneralV3,
        ModelKind::UpscaleRealCugan4x,
        ModelKind::UpscaleNmkdSiax4x,
        ModelKind::UpscaleNomosUni2x,
    ];

    #[test]
    fn both_groups_evict_oldest_before_create_and_refresh_only_on_acquire() {
        for (kinds, limit) in [(&ORDINARY[..], 3), (&[A, B, C, D][..], 2)] {
            let lifetime = Rc::default();
            let mut sessions = ModelSessions::new();
            for &kind in &kinds[..limit] {
                cache(&mut sessions, kind, &lifetime);
            }
            // Merely running a tile does not update acquisition recency.
            sessions.get_mut(&kinds[0]).unwrap().tiles += 1;
            cache(&mut sessions, kinds[0], &lifetime);
            cache(&mut sessions, kinds[limit], &lifetime);
            assert!(sessions.contains_key(&kinds[0]));
            assert!(!sessions.contains_key(&kinds[1]));
            assert_eq!(lifetime.borrow().peak, limit);
            assert_eq!(lifetime.borrow().events[limit], (kinds[1], "drop"));
            assert_eq!(
                lifetime.borrow().events[limit + 1],
                (kinds[limit], "create")
            );
            drop(sessions);
            assert_eq!(lifetime.borrow().live, 0);
        }
    }

    #[test]
    fn both_groups_skip_pins_allow_all_pinned_overflow_and_count_duplicate_leases() {
        for (kinds, limit) in [(&ORDINARY[..], 3), (&[A, B, C, D][..], 2)] {
            let lifetime = Rc::default();
            let mut sessions = ModelSessions::new();
            acquire(&mut sessions, kinds[0], &lifetime);
            for &kind in &kinds[1..=limit] {
                cache(&mut sessions, kind, &lifetime);
            }
            assert!(sessions.contains_key(&kinds[0]));
            assert!(!sessions.contains_key(&kinds[1]));
            sessions.get_mut(&kinds[0]).unwrap().tiles += 1;
            drop(sessions);
            assert_eq!(lifetime.borrow().live, 0);

            let mut sessions = ModelSessions::new();
            for &kind in &kinds[..=limit] {
                acquire(&mut sessions, kind, &lifetime);
            }
            acquire(&mut sessions, kinds[0], &lifetime);
            assert_eq!(sessions.lease_count(kinds[0]), 2);
            assert_eq!(lifetime.borrow().live, limit + 1);
            sessions.release(kinds[0]);
            assert_eq!(lifetime.borrow().live, limit + 1);
            assert!(sessions.remove(&kinds[0]).is_none());
            sessions.release(kinds[0]);
            assert!(!sessions.contains_key(&kinds[0]));
            assert_eq!(lifetime.borrow().live, limit);
            for &kind in &kinds[1..=limit] {
                sessions.release(kind);
            }
            drop(sessions);
            assert_eq!(lifetime.borrow().live, 0);
        }
    }

    #[test]
    fn both_groups_failed_creation_leaves_no_pin_and_does_not_restore_eviction() {
        for (kinds, limit) in [(&ORDINARY[..], 3), (&[A, B, C, D][..], 2)] {
            let lifetime = Rc::default();
            let mut sessions = ModelSessions::new();
            for &kind in &kinds[..limit] {
                cache(&mut sessions, kind, &lifetime);
            }
            let missing = kinds[limit];
            assert_eq!(
                sessions.acquire_with(missing, || Err("failed")),
                Err("failed")
            );
            assert_eq!(sessions.lease_count(missing), 0);
            assert!(!sessions.contains_key(&missing));
            assert!(!sessions.contains_key(&kinds[0]));
            assert_eq!(lifetime.borrow().live, limit - 1);
            sessions.release(missing);
            cache(&mut sessions, missing, &lifetime);
            assert_eq!(sessions.lease_count(missing), 0);
            assert_eq!(lifetime.borrow().peak, limit);
            drop(sessions);
            assert_eq!(lifetime.borrow().live, 0);
        }
    }

    #[test]
    fn groups_remain_independent_for_mono_only_and_ordinary_model_pressure() {
        let lifetime = Rc::default();
        let mut sessions = ModelSessions::new();
        for _ in 0..3 {
            for kind in [ORDINARY[0], A, ORDINARY[1], B, ORDINARY[2], A] {
                cache(&mut sessions, kind, &lifetime);
            }
        }
        assert_eq!(lifetime.borrow().events.len(), 5);
        assert_eq!(lifetime.borrow().live, 5);
        for &kind in &ORDINARY {
            cache(&mut sessions, kind, &lifetime);
        }
        assert!(sessions.contains_key(&A));
        assert!(sessions.contains_key(&B));
        for model in crate::mangajanai_addon::MODELS {
            cache(&mut sessions, model.kind, &lifetime);
        }
        for &kind in &ORDINARY[ORDINARY.len() - 3..] {
            assert!(sessions.contains_key(&kind));
        }
        for &kind in &ORDINARY[..ORDINARY.len() - 3] {
            assert!(!sessions.contains_key(&kind));
        }
        assert_eq!(lifetime.borrow().peak, 5);
    }

    #[test]
    fn auto_light_hq_and_video_sets_fix_reload_cost_at_three_sessions() {
        use crate::ai::ImageCategory::{Comic, Illustration, RealLife};
        use crate::settings::AiFeatureMode;
        let video = crate::video::upscale::job::VideoUpscaleOptions::default()
            .normalized_for_video_export()
            .model
            .model_kind();
        assert_eq!(video, ModelKind::UpscaleRealEsrGeneralV3);
        for (mode, with_video, unique, creations) in [
            (AiFeatureMode::Light, false, 2, 2),
            (AiFeatureMode::HighQuality, false, 3, 3),
            (AiFeatureMode::Light, true, 2, 2),
            (AiFeatureMode::HighQuality, true, 4, 12),
        ] {
            let lifetime = Rc::default();
            let mut sessions = ModelSessions::new();
            for _ in 0..3 {
                for category in [Illustration, Comic, RealLife] {
                    cache(
                        &mut sessions,
                        mode.auto_upscale_model(category).unwrap(),
                        &lifetime,
                    );
                }
                if with_video {
                    cache(&mut sessions, video, &lifetime);
                }
            }
            assert_eq!(
                lifetime
                    .borrow()
                    .events
                    .iter()
                    .filter(|(_, e)| *e == "create")
                    .count(),
                creations,
                "mode={mode:?}, video={with_video}, unique={unique}"
            );
            assert_eq!(lifetime.borrow().peak, unique.min(3));
        }
    }

    #[test]
    fn auto_hq_and_video_pins_preserve_all_four_until_requests_finish() {
        use crate::ai::ImageCategory::{Comic, Illustration, RealLife};
        use crate::settings::AiFeatureMode;
        let lifetime = Rc::default();
        let mut sessions = ModelSessions::new();
        let video = crate::video::upscale::job::VideoUpscaleOptions::default()
            .normalized_for_video_export()
            .model
            .model_kind();
        acquire(&mut sessions, video, &lifetime);
        let hq = [Illustration, Comic, RealLife].map(|category| {
            AiFeatureMode::HighQuality
                .auto_upscale_model(category)
                .unwrap()
        });
        for &kind in &hq {
            acquire(&mut sessions, kind, &lifetime);
        }
        assert_eq!(lifetime.borrow().live, 4);
        for kind in hq.into_iter().chain([video]) {
            acquire(&mut sessions, kind, &lifetime);
            sessions.get_mut(&kind).unwrap().tiles += 1;
            sessions.release(kind);
            assert_eq!(sessions.lease_count(kind), 1);
        }
        assert_eq!(
            lifetime.borrow().events.len(),
            4,
            "pins prevent reloads during requests"
        );
        sessions.release(video);
        assert!(!sessions.contains_key(&video));
        assert_eq!(lifetime.borrow().live, 3);
        for kind in hq {
            sessions.release(kind);
        }
        cache(&mut sessions, video, &lifetime);
        assert_eq!(
            lifetime
                .borrow()
                .events
                .iter()
                .filter(|(_, e)| *e == "create")
                .count(),
            5,
            "the next frame must reload a session evicted on prior release"
        );
    }

    #[test]
    fn main_and_worker_ordinary_limits_are_counted_separately() {
        use crate::ai::trt_model_source::{LoadedTrtSources, TrtModelSource};
        let main_lifetime = Rc::default();
        let worker_lifetime = Rc::default();
        let mut main = ModelSessions::new();
        for &kind in &ORDINARY[..3] {
            cache(&mut main, kind, &main_lifetime);
        }
        let worker = Rc::new(RefCell::new(ModelSessions::new()));
        let mut sources = LoadedTrtSources::default();
        for _ in 0..2 {
            for index in [0, 1, 3, 4] {
                drop(worker_acquire(
                    &mut sources,
                    &worker,
                    &worker_lifetime,
                    &TrtModelSource::Builtin(ORDINARY[index]),
                ));
                assert!(worker_lifetime.borrow().live <= 3);
                for &kind in &ORDINARY[..3] {
                    assert!(main.contains_key(&kind));
                }
            }
        }
        assert_eq!(main_lifetime.borrow().events.len(), 3);
        assert_eq!(main_lifetime.borrow().peak, 3);
        assert_eq!(worker_lifetime.borrow().peak, 3);
        assert_eq!(
            main_lifetime.borrow().live + worker_lifetime.borrow().live,
            6
        );
        drop(worker);
        assert_eq!(worker_lifetime.borrow().live, 0);
        assert_eq!(main_lifetime.borrow().live, 3);
    }

    #[test]
    fn configured_limit_decrease_waits_for_next_creation_or_lease_release() {
        for trim_on_release in [false, true] {
            let limit = Arc::new(AtomicU32::new(5));
            let mut sessions = ModelSessions::with_upscale_resident_limit(limit.clone());
            let lifetime = Rc::default();
            for &kind in &ORDINARY[..4] {
                cache(&mut sessions, kind, &lifetime);
            }
            // Keep MangaJaNai independent of the configurable ordinary group.
            cache(&mut sessions, A, &lifetime);
            cache(&mut sessions, B, &lifetime);
            acquire(&mut sessions, ORDINARY[3], &lifetime);
            limit.store(1, Ordering::Relaxed);
            assert_eq!(
                lifetime.borrow().live,
                6,
                "an atomic store must not destroy sessions"
            );
            if trim_on_release {
                sessions.release(ORDINARY[3]);
                assert!(sessions.contains_key(&ORDINARY[3]));
            } else {
                cache(&mut sessions, ORDINARY[4], &lifetime);
                assert!(
                    sessions.contains_key(&ORDINARY[3]),
                    "the active request remains pinned"
                );
                sessions.release(ORDINARY[3]);
            }
            assert_eq!(lifetime.borrow().live, 3);
            assert!(sessions.contains_key(&A));
            assert!(sessions.contains_key(&B));
        }
    }

    #[test]
    fn configured_five_keeps_five_released_ordinary_models_without_reloads() {
        let limit = Arc::new(AtomicU32::new(1));
        let mut sessions = ModelSessions::with_upscale_resident_limit(limit.clone());
        let lifetime = Rc::default();
        cache(&mut sessions, ORDINARY[0], &lifetime);
        limit.store(5, Ordering::Relaxed);
        for _ in 0..3 {
            for &kind in &ORDINARY[..5] {
                cache(&mut sessions, kind, &lifetime);
            }
        }
        assert_eq!(lifetime.borrow().events.len(), 5);
        assert_eq!(lifetime.borrow().live, 5);
        assert_eq!(lifetime.borrow().peak, 5);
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
        use crate::ai::trt_model_source::{LoadedTrtSources, TrtModelSource};
        // GeneralV3 is DirectML-only. Exercise all four TRT ordinary models.
        for (sequence, limit, loads, creates) in [
            (vec![A, B, A, C, B], 2, 3, 4),
            (
                vec![
                    ORDINARY[0],
                    ORDINARY[1],
                    ORDINARY[3],
                    ORDINARY[4],
                    ORDINARY[0],
                ],
                3,
                4,
                5,
            ),
        ] {
            let lifetime = Rc::default();
            let sessions = Rc::new(RefCell::new(ModelSessions::new()));
            let mut parent = LoadedTrtSources::default();
            let mut worker = LoadedTrtSources::default();
            let mut load_commands = 0;
            for &kind in &sequence {
                let source = if kind.is_mangajanai() {
                    worker_source(kind, "admission-a")
                } else {
                    TrtModelSource::Builtin(kind)
                };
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
                assert!(lifetime.borrow().live <= limit);
            }
            assert_eq!(
                load_commands, loads,
                "last Infer must be a stale parent hit"
            );
            assert_eq!(lifetime.borrow().peak, limit);
            assert_eq!(
                lifetime
                    .borrow()
                    .events
                    .iter()
                    .filter(|(_, e)| *e == "create")
                    .count(),
                creates
            );
            assert!(sessions.borrow().contains_key(sequence.last().unwrap()));
            assert_eq!(sessions.borrow().lease_count(*sequence.last().unwrap()), 0);
            drop(sessions);
            assert_eq!(lifetime.borrow().live, 0);
        }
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
