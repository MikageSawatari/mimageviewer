//! PDF パスワードの DPAPI 暗号化永続化モジュール。
//!
//! パスワードは Windows DPAPI (`Scope::User`) で暗号化され、
//! `%APPDATA%/mimageviewer/pdf_passwords.json` に保存される。
//! キーは PDF パスの SHA-256 ハッシュ（パス自体は保存しない）。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[cfg(windows)]
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use sha2::{Digest, Sha256};
// windows-dpapi クレートは中身がすべて #[cfg(windows)] で、非 Windows ターゲット
// では空クレートになる (= この use が unresolved import でコンパイル不能になる)。
// 非 Windows ビルド (CI の ubuntu cargo check) を通すため use と暗号化経路を
// cfg(windows) でガードし、非 Windows では get=None / set=no-op にする。
#[cfg(windows)]
use windows_dpapi::{Scope, decrypt_data, encrypt_data};

// -----------------------------------------------------------------------
// PdfPasswordStore
// -----------------------------------------------------------------------

/// PDF パスワードの暗号化ストア。
///
/// `Clone` は Ctrl+F の PDF document info 照合 (`run_metadata_search`) が
/// ワーカースレッドへストアごと渡せるようにするため。
/// 暗号文の表を複写し、メモリ内の復号結果の控えは store ごとに持ち、clone は空の控えから始める。
#[derive(Default)]
pub struct PdfPasswordStore {
    /// path_hash → base64-encoded DPAPI-encrypted password
    entries: HashMap<String, String>,
    /// Process-only plaintext cache keyed by ciphertext; never shared with clones.
    decrypted: Mutex<HashMap<String, String>>,
    #[cfg(test)]
    decrypt_calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    /// path_hash → process-local credential revision.
    ///
    /// This is deliberately not persisted and contains no password-derived data.  It lets
    /// in-memory consumers discard an authentication result after this process saves or removes
    /// a credential for the same PDF.
    credential_revisions: HashMap<String, u64>,
    /// Process-local revision for consumers whose work spans every configured PDF.
    ///
    /// Unlike the per-path revision above this is deliberately coarse: a similar-index
    /// reconcile snapshots the whole credential set, so any successful mutation must retire
    /// that snapshot without exposing password-derived material.
    configuration_revision: u64,
}

impl Clone for PdfPasswordStore {
    fn clone(&self) -> Self {
        Self {
            entries: self.entries.clone(),
            credential_revisions: self.credential_revisions.clone(),
            configuration_revision: self.configuration_revision,
            ..Self::default()
        }
    }
}

/// Immutable preparation input: only selected PDFs' encrypted entries and the
/// already-open session credential. Creating this value never calls DPAPI.
#[derive(Clone, Default)]
pub(crate) struct PdfPasswordSnapshot {
    store: PdfPasswordStore,
    paths: Vec<PathBuf>,
    current_pdf: Option<PathBuf>,
    current_password: Option<String>,
    #[cfg(test)]
    resolve_thread: Option<std::sync::Arc<std::sync::Mutex<Vec<std::thread::ThreadId>>>>,
}

impl PdfPasswordSnapshot {
    /// Must run on a worker. Each selected PDF is resolved exactly once before
    /// its pages are distributed to decoding threads.
    pub(crate) fn resolve(self) -> HashMap<String, Option<String>> {
        #[cfg(test)]
        if let Some(observer) = &self.resolve_thread {
            observer.lock().unwrap().push(std::thread::current().id());
        }
        self.resolve_with(pdf_open_password)
    }

    #[cfg(test)]
    pub(crate) fn observe_resolution_thread(
        mut self,
        observer: std::sync::Arc<std::sync::Mutex<Vec<std::thread::ThreadId>>>,
    ) -> Self {
        self.resolve_thread = Some(observer);
        self
    }
    fn resolve_with(
        self,
        mut resolve: impl FnMut(&PdfPasswordStore, Option<&Path>, Option<&str>, &Path) -> Option<String>,
    ) -> HashMap<String, Option<String>> {
        self.paths
            .into_iter()
            .map(|path| {
                let password = resolve(
                    &self.store,
                    self.current_pdf.as_deref(),
                    self.current_password.as_deref(),
                    &path,
                );
                (crate::path_key::normalize(&path), password)
            })
            .collect()
    }
}

/// Owned worker input. Neither formatting nor constructing it exposes plaintext
/// or invokes DPAPI. Saved values carry only their selected ciphertext.
#[derive(Clone, Default)]
pub enum PdfCredential {
    #[default]
    None,
    Plain(String),
    Saved {
        ciphertext: String,
        fallback: Option<String>,
        #[cfg(test)]
        decrypt_calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    },
}

impl std::fmt::Debug for PdfCredential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PdfCredential([redacted])")
    }
}

impl From<Option<String>> for PdfCredential {
    fn from(password: Option<String>) -> Self {
        password.map_or(Self::None, Self::Plain)
    }
}

impl PdfCredential {
    /// Resolve only on the worker immediately before reading PDF source data.
    pub(crate) fn resolve(&self) -> Option<String> {
        match self {
            Self::None => None,
            Self::Plain(password) => Some(password.clone()),
            Self::Saved {
                ciphertext,
                fallback,
                ..
            } => {
                #[cfg(windows)]
                {
                    let decrypted = BASE64.decode(ciphertext).ok().and_then(|encrypted| {
                        #[cfg(test)]
                        if let Self::Saved { decrypt_calls, .. } = self {
                            decrypt_calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        }
                        decrypt_data(&encrypted, Scope::User, None).ok()
                    });
                    decrypted
                        .and_then(|bytes| String::from_utf8(bytes).ok())
                        .or_else(|| fallback.clone())
                }
                #[cfg(not(windows))]
                {
                    let _ = ciphertext;
                    fallback.clone()
                }
            }
        }
    }

    pub(crate) fn is_saved(&self) -> bool {
        matches!(self, Self::Saved { .. })
    }
}

#[derive(Clone, Copy)]
pub(crate) struct PdfCredentialScope<'a> {
    pub(crate) store: &'a PdfPasswordStore,
    pub(crate) current_pdf: Option<&'a Path>,
    pub(crate) current_password: Option<&'a str>,
}

// Keep single opens and deferred thumbnail requests on one selection policy.
enum CredentialSelection<'a> {
    None,
    Current(&'a str),
    SavedOrFallback(Option<&'a str>),
}

fn credential_selection<'a>(
    current_pdf: Option<&Path>,
    current_password: Option<&'a str>,
    pdf_path: &Path,
) -> CredentialSelection<'a> {
    if !pdf_path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| crate::folder_tree::is_pdf_extension(&ext.to_ascii_lowercase()))
    {
        return CredentialSelection::None;
    }
    if current_pdf.is_some_and(|current| crate::folder_tree::path_eq(current, pdf_path))
        && let Some(password) = current_password
    {
        return CredentialSelection::Current(password);
    }
    CredentialSelection::SavedOrFallback(current_password)
}

impl PdfCredentialScope<'_> {
    pub(crate) fn for_path(self, path: &Path) -> PdfCredential {
        match credential_selection(self.current_pdf, self.current_password, path) {
            CredentialSelection::None => PdfCredential::None,
            CredentialSelection::Current(password) => PdfCredential::Plain(password.to_owned()),
            CredentialSelection::SavedOrFallback(fallback) => {
                let mut credential = self.store.saved_credential(path);
                if let PdfCredential::Saved {
                    fallback: saved_fallback,
                    ..
                } = &mut credential
                {
                    *saved_fallback = fallback.map(str::to_owned);
                    credential
                } else {
                    fallback.map(str::to_owned).into()
                }
            }
        }
    }
}

/// Shared open policy for App and background book-cover readers. A validated
/// current session wins for that PDF; other PDFs prefer their saved password.
pub(crate) fn pdf_open_password(
    store: &PdfPasswordStore,
    current_pdf: Option<&Path>,
    current_password: Option<&str>,
    pdf_path: &Path,
) -> Option<String> {
    match credential_selection(current_pdf, current_password, pdf_path) {
        CredentialSelection::None => None,
        CredentialSelection::Current(password) => Some(password.to_owned()),
        CredentialSelection::SavedOrFallback(fallback) => {
            store.get(pdf_path).or_else(|| fallback.map(str::to_owned))
        }
    }
}

impl PdfPasswordStore {
    /// Copy only this PDF's encrypted memory value, without a session fallback.
    pub(crate) fn saved_credential(&self, path: &Path) -> PdfCredential {
        if !matches!(
            credential_selection(None, None, path),
            CredentialSelection::SavedOrFallback(_)
        ) {
            return PdfCredential::None;
        }
        self.entries
            .get(&Self::path_hash(path))
            .map_or(PdfCredential::None, |ciphertext| PdfCredential::Saved {
                ciphertext: ciphertext.clone(),
                fallback: None,
                #[cfg(test)]
                decrypt_calls: self.decrypt_calls.clone(),
            })
    }

    /// Copy encrypted memory values only; do not decrypt credentials on the UI.
    pub(crate) fn snapshot_for_paths<'a>(
        &self,
        paths: impl IntoIterator<Item = &'a Path>,
        current_pdf: Option<&Path>,
        current_password: Option<&str>,
    ) -> PdfPasswordSnapshot {
        let mut store = Self::default();
        let mut unique = HashMap::new();
        for path in paths {
            let key = crate::path_key::normalize(path);
            if unique.contains_key(&key) {
                continue;
            }
            let hash = Self::path_hash(path);
            if let Some(ciphertext) = self.entries.get(&hash) {
                store.entries.insert(hash, ciphertext.clone());
            }
            unique.insert(key, path.to_path_buf());
        }
        PdfPasswordSnapshot {
            store,
            paths: unique.into_values().collect(),
            current_pdf: current_pdf.map(Path::to_path_buf),
            current_password: current_password.map(str::to_owned),
            #[cfg(test)]
            resolve_thread: None,
        }
    }

    /// ストアファイルから読み込む。ファイルが無ければ空のストアを返す。
    pub fn load() -> Self {
        Self::load_at(&Self::store_path())
    }

    fn load_at(path: &Path) -> Self {
        let entries = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self {
            entries,
            credential_revisions: HashMap::new(),
            configuration_revision: 0,
            ..Self::default()
        }
    }

    /// delete worker 用。保存済みパスワードが 1 件でもある場合だけ、削除前の PDF
    /// path 列挙が必要になる。ファイル不在・空・壊れた JSON は load_at と同じく空扱い。
    pub(crate) fn has_entries_at(data_dir: &Path) -> bool {
        !Self::load_at(&data_dir.join("pdf_passwords.json"))
            .entries
            .is_empty()
    }

    /// ストアファイルに保存する。
    pub fn save(&self) {
        let path = Self::store_path();
        if let Err(e) = self.save_at(&path) {
            eprintln!("pdf_passwords save failed: {e}");
        }
    }

    fn save_at(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(&self.entries)
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        std::fs::write(path, json)
    }

    /// 指定 PDF パスの保存済みパスワードを DPAPI で復号して返す。
    /// 非 Windows では DPAPI が無いので常に None (保存済みパスワード機能は無効)。
    pub fn get(&self, pdf_path: &Path) -> Option<String> {
        #[cfg(windows)]
        {
            let hash = Self::path_hash(pdf_path);
            let b64 = self.entries.get(&hash)?;
            let mut cache = self.decrypted.lock().unwrap();
            if let Some(password) = cache.get(b64) {
                return Some(password.clone());
            }
            let encrypted = BASE64.decode(b64).ok()?;
            #[cfg(test)]
            self.decrypt_calls
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let decrypted = decrypt_data(&encrypted, Scope::User, None).ok()?;
            let password = String::from_utf8(decrypted).ok()?;
            cache.insert(b64.clone(), password.clone());
            Some(password)
        }
        #[cfg(not(windows))]
        {
            let _ = pdf_path;
            None
        }
    }

    /// パスワードを DPAPI で暗号化して保存する。非 Windows では no-op。
    pub fn set(&mut self, pdf_path: &Path, password: &str) {
        #[cfg(windows)]
        {
            let hash = Self::path_hash(pdf_path);
            match encrypt_data(password.as_bytes(), Scope::User, None) {
                Ok(encrypted) => {
                    if let Some(previous) =
                        self.entries.insert(hash.clone(), BASE64.encode(&encrypted))
                    {
                        self.decrypted.lock().unwrap().remove(&previous);
                    }
                    self.bump_credential_revision(&hash);
                }
                Err(e) => {
                    eprintln!("pdf_passwords DPAPI encrypt failed: {e}");
                }
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (pdf_path, password);
        }
    }

    /// 保存済みパスワードを削除する。
    pub fn remove(&mut self, pdf_path: &Path) {
        let hash = Self::path_hash(pdf_path);
        if let Some(previous) = self.entries.remove(&hash) {
            self.decrypted.lock().unwrap().remove(&previous);
            self.bump_credential_revision(&hash);
        }
    }

    /// 指定 PDF の保存済み認証情報に対する、現プロセス内の更新世代。
    ///
    /// 世代の変化は「メモリ上の認証結果が stale」という意味だけを持つ。
    /// 認証情報の有無は表さず、パスワードの fingerprint も含まない。
    // lib / core の両 target で同モジュールを構築するが、世代参照は App を持つ core だけで使う。
    #[allow(dead_code)]
    pub(crate) fn credential_revision(&self, pdf_path: &Path) -> u64 {
        self.credential_revisions
            .get(&Self::path_hash(pdf_path))
            .copied()
            .unwrap_or(0)
    }

    pub(crate) fn configuration_revision(&self) -> u64 {
        self.configuration_revision
    }

    // ── 内部 ────────────────────────────────────────────────

    fn store_path() -> PathBuf {
        crate::data_dir::get().join("pdf_passwords.json")
    }

    pub(crate) fn path_hash(pdf_path: &Path) -> String {
        let normalized = crate::path_key::normalize(pdf_path);
        let mut hasher = Sha256::new();
        hasher.update(normalized.as_bytes());
        format!("{:x}", hasher.finalize())
    }

    fn bump_credential_revision(&mut self, path_hash: &str) {
        let revision = self
            .credential_revisions
            .entry(path_hash.to_owned())
            .or_default();
        *revision = revision.wrapping_add(1);
        self.configuration_revision = self.configuration_revision.wrapping_add(1);
    }

    /// delete worker 用。削除前に列挙した PDF path のハッシュ行だけを hard purge する。
    /// path 自体を保存しない既存形式のため、フォルダ削除では worker が削除前に配下 PDF を
    /// 列挙してからこの関数へ渡す。
    pub(crate) fn purge_paths_at(data_dir: &Path, pdf_paths: &[PathBuf]) -> std::io::Result<usize> {
        if pdf_paths.is_empty() {
            return Ok(0);
        }
        let path = data_dir.join("pdf_passwords.json");
        if !path.exists() {
            return Ok(0);
        }
        let mut store = Self::load_at(&path);
        let mut removed = 0usize;
        for pdf_path in pdf_paths {
            removed += usize::from(store.entries.remove(&Self::path_hash(pdf_path)).is_some());
        }
        if removed > 0 {
            store.save_at(&path)?;
        }
        Ok(removed)
    }
}

#[cfg(test)]
impl PdfPasswordStore {
    /// テスト用: ディスク (data_dir) に触れない空ストア。
    pub fn empty_for_test() -> Self {
        Self {
            entries: HashMap::new(),
            credential_revisions: HashMap::new(),
            configuration_revision: 0,
            ..Self::default()
        }
    }

    pub(crate) fn bump_credential_revision_for_test(&mut self, pdf_path: &Path) {
        self.bump_credential_revision(&Self::path_hash(pdf_path));
    }

    pub(crate) fn decrypt_calls_for_test(&self) -> usize {
        self.decrypt_calls
            .load(std::sync::atomic::Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn pdf_credentials_scope_is_lazy_and_matches_single_open_order() {
        let mut store = PdfPasswordStore::empty_for_test();
        let current = Path::new("c:/books/current.pdf");
        let other = Path::new("c:/books/other.PDF");
        store.set(current, "old");
        store.set(other, "other");
        let scope = PdfCredentialScope {
            store: &store,
            current_pdf: Some(current),
            current_password: Some("session"),
        };
        let credentials: Vec<_> = [
            current,
            other,
            Path::new("c:/books/new.pdf"),
            Path::new("c:/books/book.epub"),
        ]
        .into_iter()
        .map(|path| scope.for_path(path))
        .collect();
        assert_eq!(store.decrypt_calls_for_test(), 0);
        assert!(credentials[0].resolve().as_deref() == Some("session"));
        assert!(credentials[1].resolve().as_deref() == Some("other"));
        assert!(credentials[2].resolve().as_deref() == Some("session"));
        assert!(credentials[3].resolve().is_none());
        assert_eq!(store.decrypt_calls_for_test(), 1);
        assert!(
            store
                .saved_credential(Path::new("c:/books/new.pdf"))
                .resolve()
                .is_none()
        );
        for credential in credentials {
            assert!(format!("{credential:?}") == "PdfCredential([redacted])");
        }
    }

    #[cfg(windows)]
    #[test]
    fn pdf_credentials_saved_decrypt_failure_uses_captured_fallback() {
        let mut store = PdfPasswordStore::empty_for_test();
        let path = Path::new("c:/books/invalid.pdf");
        store.entries.insert(
            PdfPasswordStore::path_hash(path),
            BASE64.encode(b"invalid DPAPI"),
        );
        let credential = PdfCredentialScope {
            store: &store,
            current_pdf: None,
            current_password: Some("fallback"),
        }
        .for_path(path);
        assert_eq!(store.decrypt_calls_for_test(), 0);
        assert!(credential.resolve().as_deref() == Some("fallback"));
        assert_eq!(store.decrypt_calls_for_test(), 1);
        assert!(store.saved_credential(path).resolve().is_none());
        assert_eq!(store.decrypt_calls_for_test(), 2);
    }

    #[test]
    fn flipbook_password_snapshot_copies_only_selected_ciphertext_and_resolves_once() {
        let mut store = PdfPasswordStore::empty_for_test();
        let selected = Path::new("c:/books/selected.pdf");
        let other = Path::new("c:/books/other.pdf");
        store
            .entries
            .insert(PdfPasswordStore::path_hash(selected), "ciphertext".into());
        store
            .entries
            .insert(PdfPasswordStore::path_hash(other), "unrelated".into());
        let snapshot =
            store.snapshot_for_paths([selected, selected], Some(selected), Some("session"));
        assert_eq!(snapshot.paths.len(), 1);
        assert_eq!(snapshot.store.entries.len(), 1);
        assert_eq!(
            snapshot.store.entries.values().next().unwrap(),
            "ciphertext"
        );
        let mut calls = 0;
        let resolved = snapshot.resolve_with(|_, current, password, path| {
            calls += 1;
            assert_eq!(current, Some(selected));
            assert_eq!(path, selected);
            password.map(str::to_owned)
        });
        assert_eq!(calls, 1);
        assert_eq!(
            resolved.get(&crate::path_key::normalize(selected)),
            Some(&Some("session".into()))
        );
        assert!(!resolved.contains_key(&crate::path_key::normalize(other)));
    }

    #[test]
    fn pdf_open_password_keeps_current_session_and_extension_policy() {
        let store = PdfPasswordStore::empty_for_test();
        let current = Path::new("c:/books/current.pdf");
        assert_eq!(
            pdf_open_password(&store, Some(current), Some("session"), current).as_deref(),
            Some("session")
        );
        assert_eq!(
            pdf_open_password(
                &store,
                Some(current),
                Some("session"),
                Path::new("c:/books/next.PDF")
            )
            .as_deref(),
            Some("session")
        );
        assert_eq!(
            pdf_open_password(
                &store,
                Some(current),
                Some("session"),
                Path::new("c:/books/next.epub")
            ),
            None
        );
        assert_eq!(pdf_open_password(&store, None, None, current), None);
    }

    #[cfg(windows)]
    #[test]
    fn pdf_open_password_prefers_saved_for_new_pdf_and_session_for_current_pdf() {
        let mut store = PdfPasswordStore::empty_for_test();
        let current = Path::new("c:/books/current.pdf");
        let next = Path::new("c:/books/next.pdf");
        store.set(current, "older");
        store.set(next, "saved-next");
        assert_eq!(
            pdf_open_password(&store, Some(current), Some("validated"), current).as_deref(),
            Some("validated")
        );
        assert_eq!(
            pdf_open_password(&store, Some(current), Some("validated"), next).as_deref(),
            Some("saved-next")
        );
        assert_eq!(
            pdf_open_password(&store, Some(current), None, current).as_deref(),
            Some("older")
        );
    }

    #[test]
    fn credential_changes_advance_the_global_configuration_revision() {
        let mut store = PdfPasswordStore::empty_for_test();
        let path = Path::new("c:/books/protected.pdf");
        assert_eq!(store.configuration_revision(), 0);
        store.bump_credential_revision_for_test(path);
        assert_eq!(store.credential_revision(path), 1);
        assert_eq!(store.configuration_revision(), 1);
        store.bump_credential_revision_for_test(path);
        assert_eq!(store.configuration_revision(), 2);
    }

    #[cfg(windows)]
    #[test]
    fn pdf_password_1230_cache_reuses_decryption_and_evicts_replaced_removed_values() {
        use std::sync::atomic::Ordering;
        let path = Path::new("c:/books/cache.pdf");
        let mut store = PdfPasswordStore::empty_for_test();
        store.set(path, "first");
        let old = store.entries[&PdfPasswordStore::path_hash(path)].clone();
        assert!(store.get(path).as_deref() == Some("first"));
        assert!(store.get(path).as_deref() == Some("first"));
        assert_eq!(store.decrypt_calls.load(Ordering::Relaxed), 1);
        let cloned = store.clone();
        store.set(path, "second");
        assert!(!store.decrypted.lock().unwrap().contains_key(&old));
        assert!(store.get(path).as_deref() == Some("second"));
        assert!(cloned.get(path).as_deref() == Some("first"));
        let current = store.entries[&PdfPasswordStore::path_hash(path)].clone();
        store.remove(path);
        assert!(store.get(path).is_none());
        assert!(!store.decrypted.lock().unwrap().contains_key(&current));
        assert!(cloned.get(path).as_deref() == Some("first"));
        let snapshot = cloned.snapshot_for_paths([path], None, None);
        assert!(snapshot.store.decrypted.lock().unwrap().is_empty());
        assert_eq!(snapshot.store.decrypt_calls.load(Ordering::Relaxed), 0);
        // Serialization remains ciphertext-only, even after a cache hit.
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("passwords.json");
        cloned.save_at(&file).unwrap();
        let persisted: HashMap<String, String> =
            serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        assert!(persisted == cloned.entries);
    }

    #[cfg(windows)]
    #[test]
    fn pdf_password_1230_clone_cache_cannot_repopulate_removed_store_plaintext() {
        let path = Path::new("c:/books/clone-cache.pdf");
        let mut store = PdfPasswordStore::empty_for_test();
        store.set(path, "saved");
        assert!(store.get(path).is_some());
        let ciphertext = store.entries[&PdfPasswordStore::path_hash(path)].clone();
        let cloned = store.clone();
        assert!(cloned.decrypted.lock().unwrap().is_empty());
        store.decrypted.lock().unwrap().clear();
        assert!(cloned.get(path).as_deref() == Some("saved"));
        assert!(store.decrypted.lock().unwrap().is_empty());
        assert!(store.get(path).is_some());
        store.remove(path);
        assert!(!store.decrypted.lock().unwrap().contains_key(&ciphertext));
        // Force the stale clone to decrypt again, rather than merely return a cached value.
        cloned.decrypted.lock().unwrap().clear();
        assert!(cloned.get(path).as_deref() == Some("saved"));
        assert!(!store.decrypted.lock().unwrap().contains_key(&ciphertext));
        assert!(store.get(path).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn pdf_password_1230_failed_decryption_is_not_cached() {
        let path = Path::new("c:/books/invalid.pdf");
        let mut store = PdfPasswordStore::empty_for_test();
        store.entries.insert(
            PdfPasswordStore::path_hash(path),
            BASE64.encode(b"invalid DPAPI"),
        );
        assert!(store.get(path).is_none());
        assert!(store.get(path).is_none());
        assert!(store.decrypted.lock().unwrap().is_empty());
        assert_eq!(
            store
                .decrypt_calls
                .load(std::sync::atomic::Ordering::Relaxed),
            2
        );
    }
}
