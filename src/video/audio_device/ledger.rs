//! Endpoint ownership is mutated only by the FIFO owner, after physical open/drop.
use super::*;
use std::cell::RefCell;
#[derive(Default)]
struct Counts {
    shared: usize,
    exclusive: bool,
}
#[derive(Default)]
pub(super) struct Ledger(HashMap<String, Counts>);
#[derive(Debug, PartialEq, Eq)]
pub(in crate::video) enum Plan {
    Shared,
    Exclusive,
    SharedFallback,
}
impl Ledger {
    fn plan(&self, id: &str, exclusive: bool) -> Result<Plan, ()> {
        let state = self.0.get(id);
        if state.is_some_and(|s| s.exclusive) {
            return Err(());
        }
        Ok(if !exclusive {
            Plan::Shared
        } else if state.is_some_and(|s| s.shared > 0) {
            Plan::SharedFallback
        } else {
            Plan::Exclusive
        })
    }
    fn add(&mut self, id: &str, kind: BackendKind) {
        let s = self.0.entry(id.into()).or_default();
        if kind == BackendKind::WasapiExclusive {
            s.exclusive = true;
        } else {
            s.shared += 1;
        }
    }
    fn release(&mut self, id: &str, kind: BackendKind) {
        if let Some(s) = self.0.get_mut(id) {
            if kind == BackendKind::WasapiExclusive {
                s.exclusive = false;
            } else {
                s.shared -= 1;
            }
            if !s.exclusive && s.shared == 0 {
                self.0.remove(id);
            }
        }
    }
}
thread_local! { static LEDGER: RefCell<Ledger> = RefCell::new(Ledger::default()); }
pub(in crate::video) fn plan(id: &str, exclusive: bool) -> Result<Plan, ()> {
    assert!(running_rate::on_device_thread());
    LEDGER.with(|l| l.borrow().plan(id, exclusive))
}
struct Leased {
    stream: Option<PhysicalStream>,
    id: String,
    kind: BackendKind,
    drain: Option<(Arc<Mutex<crate::video::audio::AudioBuffer>>, Duration)>,
}
impl PhysicalOutput for Leased {
    fn wait_for_silence(&self) -> &'static str {
        match &self.drain {
            Some((source, duration)) => {
                crate::video::audio::wait_for_candidate_silence(source, *duration)
            }
            None => "skipped",
        }
    }
}
impl Drop for Leased {
    fn drop(&mut self) {
        self.stream.take();
        LEDGER.with(|l| l.borrow_mut().release(&self.id, self.kind));
    }
}
pub(in crate::video) fn lease(
    stream: PhysicalStream,
    id: String,
    kind: BackendKind,
) -> PhysicalStream {
    lease_with_drain(stream, id, kind, None)
}
pub(in crate::video) fn lease_with_drain(
    stream: PhysicalStream,
    id: String,
    kind: BackendKind,
    drain: Option<(Arc<Mutex<crate::video::audio::AudioBuffer>>, Duration)>,
) -> PhysicalStream {
    assert!(running_rate::on_device_thread());
    LEDGER.with(|l| l.borrow_mut().add(&id, kind));
    Box::new(Leased {
        stream: Some(stream),
        id,
        kind,
        drain,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn endpoint_table_counts_siblings_and_preserves_other_endpoints() {
        let mut l = Ledger::default();
        assert_eq!(l.plan("a", true), Ok(Plan::Exclusive));
        l.add("a", BackendKind::SharedCpal);
        l.add("a", BackendKind::SharedCpal);
        assert_eq!(l.plan("a", true), Ok(Plan::SharedFallback));
        assert_eq!(l.plan("a", false), Ok(Plan::Shared));
        l.release("a", BackendKind::SharedCpal);
        assert_eq!(l.plan("a", true), Ok(Plan::SharedFallback));
        l.release("a", BackendKind::SharedCpal);
        l.add("a", BackendKind::WasapiExclusive);
        assert_eq!(l.plan("a", false), Err(()));
        assert_eq!(l.plan("a", true), Err(()));
        assert_eq!(l.plan("b", true), Ok(Plan::Exclusive));
        l.release("a", BackendKind::WasapiExclusive);
        assert_eq!(l.plan("a", true), Ok(Plan::Exclusive));
    }
}
