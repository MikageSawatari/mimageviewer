//! Per-path recording shared with manager startup tests across worker threads.
use std::{
    collections::HashMap,
    path::Path,
    sync::{Mutex, OnceLock},
};
fn reads() -> &'static Mutex<HashMap<String, usize>> {
    static READS: OnceLock<Mutex<HashMap<String, usize>>> = OnceLock::new();
    READS.get_or_init(Default::default)
}
pub(crate) fn record(path: &Path) {
    *reads()
        .lock()
        .unwrap()
        .entry(crate::metadata_ownership::root_key(path))
        .or_default() += 1;
}
pub(crate) fn count(root: &Path) -> usize {
    let key = crate::metadata_ownership::root_key(root);
    reads()
        .lock()
        .unwrap()
        .iter()
        .filter(|(p, _)| crate::metadata_ownership::contains(&key, p))
        .map(|(_, n)| n)
        .sum()
}
