//! Bounded, in-memory delivery of committed inventory changes.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub(super) const LIMIT: usize = 5_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Scope {
    File,
    Folder,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Changes {
    Paths(BTreeMap<String, Scope>),
    Full,
}

impl Default for Changes {
    fn default() -> Self {
        Self::Paths(BTreeMap::new())
    }
}

impl Changes {
    pub(crate) fn is_empty(&self) -> bool {
        matches!(self, Self::Paths(paths) if paths.is_empty())
    }

    /// Use the normalized inventory key so case/spelling variants coalesce.
    pub(crate) fn record(&mut self, path: String, scope: Scope) {
        if let Self::Paths(paths) = self {
            paths
                .entry(path)
                .and_modify(|old| *old = (*old).max(scope))
                .or_insert(scope);
            if paths.len() > LIMIT {
                *self = Self::Full;
            }
        }
    }

    pub(super) fn merge(&mut self, other: Self) {
        match other {
            Self::Full => *self = Self::Full,
            Self::Paths(paths) => {
                for (path, scope) in paths {
                    self.record(path, scope);
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ListState {
    #[default]
    Missing,
    Building,
    Ready,
}

type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RecheckOutcome {
    Checked,
    Failed,
    Cancelled,
}

/// Completion of an explicit request is separate from actual row changes.
/// Even if the row was already updated or gone, the requester can advance.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RecheckFinished {
    pub(crate) path: String,
    pub(crate) outcome: RecheckOutcome,
}

#[derive(Default)]
enum RecheckSlot {
    #[default]
    Free,
    Pending,
    Finished(RecheckFinished),
}

#[derive(Default)]
struct State {
    changes: Changes,
    lists: BTreeMap<String, ListState>,
    recheck: RecheckSlot,
    wake: Option<Wake>,
}

#[derive(Clone, Default)]
pub(crate) struct InventoryChanges(Arc<Mutex<State>>);

impl InventoryChanges {
    pub(crate) fn list_state(&self, key: &str) -> ListState {
        self.list_state_and_full(Some(key), std::iter::empty()).0
    }

    /// Read the owning list, independent inner lists and the pending Full
    /// together. A consumer must not publish counts superseded by Full.
    pub(crate) fn list_state_and_full<'a>(
        &self,
        owner: Option<&str>,
        mut inner: impl Iterator<Item = &'a str>,
    ) -> (ListState, bool) {
        let shared = self.0.lock().unwrap();
        let mut state = owner
            .and_then(|key| shared.lists.get(key).copied())
            .unwrap_or_default();
        if state == ListState::Ready
            && inner.any(|key| shared.lists.get(key) == Some(&ListState::Building))
        {
            state = ListState::Building;
        }
        (state, matches!(shared.changes, Changes::Full))
    }

    pub(crate) fn set_list_state(&self, key: &str, state: ListState) {
        let wake = {
            let mut shared = self.0.lock().unwrap();
            match state {
                ListState::Missing => {
                    shared.lists.remove(key);
                }
                ListState::Building | ListState::Ready => {
                    shared.lists.insert(key.to_owned(), state);
                }
            }
            if state == ListState::Ready {
                let was_empty = shared.changes.is_empty();
                shared.changes = Changes::Full;
                was_empty.then(|| shared.wake.clone()).flatten()
            } else {
                None
            }
        };
        if let Some(wake) = wake {
            wake();
        }
    }

    pub(crate) fn publish(&self, changes: Changes) {
        if changes.is_empty() {
            return;
        }
        let wake = {
            let mut state = self.0.lock().unwrap();
            let was_empty = state.changes.is_empty();
            state.changes.merge(changes);
            was_empty.then(|| state.wake.clone()).flatten()
        };
        if let Some(wake) = wake {
            wake();
        }
    }

    pub(crate) fn full_review(&self) {
        self.publish(Changes::Full);
    }

    /// Register a worker wake, not a repaint. Registration also observes
    /// changes that accumulated before that worker existed.
    pub(crate) fn set_waker(&self, wake: Option<Wake>) {
        let (old, notify) = {
            let mut state = self.0.lock().unwrap();
            let notify =
                if !state.changes.is_empty() || matches!(state.recheck, RecheckSlot::Finished(_)) {
                    wake.clone()
                } else {
                    None
                };
            (std::mem::replace(&mut state.wake, wake), notify)
        };
        drop(old);
        if let Some(wake) = notify {
            wake();
        }
    }

    pub(crate) fn take(&self) -> (Changes, Option<RecheckFinished>) {
        let mut state = self.0.lock().unwrap();
        let changes = std::mem::take(&mut state.changes);
        let finished = if matches!(state.recheck, RecheckSlot::Finished(_)) {
            let RecheckSlot::Finished(finished) = std::mem::take(&mut state.recheck) else {
                unreachable!()
            };
            Some(finished)
        } else {
            None
        };
        (changes, finished)
    }

    /// One outstanding request, including a completed but unconsumed result.
    /// The actual command channel can therefore never grow from these requests.
    pub(crate) fn begin_recheck(&self, path: PathBuf) -> Option<BodyRecheck> {
        let mut state = self.0.lock().unwrap();
        if !matches!(state.recheck, RecheckSlot::Free) {
            return None;
        }
        state.recheck = RecheckSlot::Pending;
        Some(BodyRecheck {
            path,
            recipient: self.clone(),
            outcome: RecheckOutcome::Cancelled,
        })
    }
}

#[cfg(test)]
#[test]
fn ready_is_visible_before_full_wakes_consumer() {
    let inbox = InventoryChanges::default();
    let reader = inbox.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    inbox.set_waker(Some(Arc::new(move || {
        let snapshot = reader.list_state_and_full(Some("q:/fiction"), std::iter::empty());
        tx.send((snapshot, reader.take().0)).unwrap();
    })));
    inbox.set_list_state("q:/fiction", ListState::Building);
    assert!(rx.try_recv().is_err());
    inbox.set_list_state("q:/fiction", ListState::Ready);
    assert_eq!(
        rx.try_recv().unwrap(),
        ((ListState::Ready, true), Changes::Full)
    );
    inbox.set_waker(None);
}

pub(crate) struct BodyRecheck {
    path: PathBuf,
    recipient: InventoryChanges,
    outcome: RecheckOutcome,
}

impl BodyRecheck {
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn finish(mut self, outcome: RecheckOutcome) {
        self.outcome = outcome;
    }
}

impl Drop for BodyRecheck {
    fn drop(&mut self) {
        let wake = {
            let mut state = self.recipient.0.lock().unwrap();
            state.recheck = RecheckSlot::Finished(RecheckFinished {
                path: crate::metadata_ownership::root_key(&self.path),
                outcome: self.outcome,
            });
            state.wake.clone()
        };
        if let Some(wake) = wake {
            wake();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn idle_prepare_inventory_deduplicates_and_caps_without_consumer() {
        let inbox = InventoryChanges::default();
        let mut paths = Changes::default();
        for n in 0..LIMIT {
            let path = format!("q:/fiction/{n}");
            paths.record(path.clone(), Scope::File);
            paths.record(path, Scope::Folder);
        }
        inbox.publish(paths);
        let (wake, notified) = channel();
        inbox.set_waker(Some(Arc::new(move || wake.send(()).unwrap())));
        notified.try_recv().unwrap();
        let (Changes::Paths(paths), None) = inbox.take() else {
            panic!("exactly the limit is permitted")
        };
        assert_eq!(paths.len(), LIMIT);
        assert!(paths.values().all(|s| *s == Scope::Folder));
        inbox.publish(Changes::Paths(paths));
        notified.try_recv().unwrap();
        let mut extra = Changes::default();
        extra.record("q:/fiction/overflow".into(), Scope::File);
        inbox.publish(extra);
        assert_eq!(inbox.take(), (Changes::Full, None));
        assert!(notified.try_recv().is_err());
        assert_eq!(inbox.take(), (Changes::default(), None));
    }

    #[test]
    fn idle_prepare_inventory_recheck_slot_includes_unconsumed_result() {
        let inbox = InventoryChanges::default();
        let path = PathBuf::from("Q:/fiction/one.jpg");
        let request = inbox.begin_recheck(path.clone()).unwrap();
        assert!(inbox.begin_recheck(path.clone()).is_none());
        assert_eq!(inbox.take(), (Changes::default(), None));
        request.finish(RecheckOutcome::Checked);
        assert!(inbox.begin_recheck(path.clone()).is_none());
        let (_, result) = inbox.take();
        assert_eq!(result.unwrap().outcome, RecheckOutcome::Checked);
        drop(inbox.begin_recheck(path).unwrap());
        assert_eq!(inbox.take().1.unwrap().outcome, RecheckOutcome::Cancelled);
    }

    #[test]
    fn idle_prepare_inventory_waker_can_reenter() {
        let inbox = InventoryChanges::default();
        let copy = inbox.clone();
        let (sender, receiver) = channel();
        inbox.set_waker(Some(Arc::new(move || sender.send(copy.take()).unwrap())));
        inbox.full_review();
        assert_eq!(receiver.try_recv().unwrap(), (Changes::Full, None));
        inbox.set_waker(None); // break the closure's deliberate Arc cycle
    }
}
