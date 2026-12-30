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
type BeforeReconcile = std::sync::Arc<dyn Fn(&Path) + Send + Sync>;
fn reconcile_hooks() -> &'static Mutex<HashMap<String, BeforeReconcile>> {
    static HOOKS: OnceLock<Mutex<HashMap<String, BeforeReconcile>>> = OnceLock::new();
    HOOKS.get_or_init(Default::default)
}
pub(crate) fn set_before_reconcile_hook(root: &Path, hook: BeforeReconcile) {
    reconcile_hooks()
        .lock()
        .unwrap()
        .insert(crate::metadata_ownership::root_key(root), hook);
}
pub(crate) fn clear_before_reconcile_hook(root: &Path) {
    reconcile_hooks()
        .lock()
        .unwrap()
        .remove(&crate::metadata_ownership::root_key(root));
}
pub(crate) fn before_reconcile(path: &Path) {
    let key = crate::metadata_ownership::root_key(path);
    let hooks: Vec<_> = reconcile_hooks()
        .lock()
        .unwrap()
        .iter()
        .filter(|(root, _)| crate::metadata_ownership::contains(root, &key))
        .map(|(_, hook)| hook.clone())
        .collect();
    for hook in hooks {
        hook(path);
    }
}
fn change_hooks() -> &'static Mutex<HashMap<String, BeforeReconcile>> {
    static HOOKS: OnceLock<Mutex<HashMap<String, BeforeReconcile>>> = OnceLock::new();
    HOOKS.get_or_init(Default::default)
}
pub(crate) fn set_before_change_hook(path: &Path, hook: BeforeReconcile) {
    change_hooks()
        .lock()
        .unwrap()
        .insert(crate::metadata_ownership::root_key(path), hook);
}
pub(crate) fn clear_before_change_hook(path: &Path) {
    change_hooks()
        .lock()
        .unwrap()
        .remove(&crate::metadata_ownership::root_key(path));
}
pub(crate) fn before_change(path: &Path) {
    let hook = change_hooks()
        .lock()
        .unwrap()
        .get(&crate::metadata_ownership::root_key(path))
        .cloned();
    if let Some(hook) = hook {
        hook(path);
    }
}
