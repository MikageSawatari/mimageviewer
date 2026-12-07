//! Scoped handler tests observe external submissions without doing OS clipboard
//! I/O or writing pipeline-debug/capture files. Inactive outside an explicit capture.
use std::cell::RefCell;

thread_local! {
    static EFFECTS: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}

pub(crate) fn record(effect: String) -> bool {
    EFFECTS.with_borrow_mut(|slot| {
        if let Some(effects) = slot {
            effects.push(effect);
            true
        } else {
            false
        }
    })
}

pub(crate) fn capture<R>(run: impl FnOnce() -> R) -> (R, Vec<String>) {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            EFFECTS.with_borrow_mut(|slot| *slot = None);
        }
    }
    EFFECTS.with_borrow_mut(|slot| {
        assert!(slot.replace(Vec::new()).is_none());
    });
    let _reset = Reset;
    let result = run();
    let effects = EFFECTS.with_borrow_mut(|slot| slot.take().unwrap());
    (result, effects)
}
