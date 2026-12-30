//! Scoped handler tests observe external submissions without doing OS clipboard
//! I/O or writing pipeline-debug/capture files. Inactive outside an explicit capture.
use std::cell::{Cell, RefCell};

thread_local! {
    static EFFECTS: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
    static PAGE_SEQUENCES: Cell<bool> = const { Cell::new(false) };
}

/// Opt in at the actual sequence owner without changing existing effect captures.
pub(crate) fn record_page_sequence(target: usize) {
    if PAGE_SEQUENCES.get() {
        let _ = record(format!("page_sequence:{target}"));
    }
}

pub(crate) fn capture_with_page_sequences<R>(run: impl FnOnce() -> R) -> (R, Vec<String>) {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            PAGE_SEQUENCES.set(false);
        }
    }
    assert!(!PAGE_SEQUENCES.replace(true));
    let _reset = Reset;
    capture(run)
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

// Admission-only captures stop before effects, so table-wide handler comparisons
// can include destructive actions and external processes without invoking them.
thread_local! { static ADMISSIONS: Cell<bool> = const { Cell::new(false) }; }
pub(crate) fn admission(action: crate::keymap::KeyAction) -> bool {
    if !ADMISSIONS.get() {
        return false;
    }
    record(format!("admit:{action:?}"));
    true
}
pub(crate) fn capture_admissions<R>(run: impl FnOnce() -> R) -> (R, Vec<String>) {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            ADMISSIONS.set(false);
        }
    }
    assert!(!ADMISSIONS.replace(true));
    let _reset = Reset;
    capture(run)
}

/// Normalize both ordinary and Debug-escaped fixture paths in captured requests.
pub(crate) fn normalize_fixture_effects(
    effects: Vec<String>,
    root: &std::path::Path,
) -> Vec<String> {
    let debug = format!("{root:?}");
    let debug = debug.trim_matches('"');
    let plain = root.to_string_lossy();
    effects
        .into_iter()
        .map(|effect| {
            effect
                .replace(debug, "<fixture>")
                .replace(plain.as_ref(), "<fixture>")
        })
        .collect()
}

/// Inventory from the same scopes as the physical key collector; no hand-picked peers.
pub(crate) fn press_peers(
    scopes: &[crate::keymap::KeyContext],
    excluded: &[crate::keymap::KeyAction],
) -> Vec<crate::keymap::KeyAction> {
    crate::keymap::KeyAction::all()
        .iter()
        .copied()
        .filter(|a| {
            a.is_user_facing()
                && a.trigger() == crate::keymap::KeyTrigger::Press
                && scopes.contains(&a.context())
                && !excluded.contains(a)
        })
        .collect()
}

pub(crate) fn admissions_active() -> bool {
    ADMISSIONS.get()
}
