//! Permission belongs to a visible presentation episode, never to a decoded image.
use std::{path::PathBuf, sync::Arc};

use super::{CompositionPageRef, CompositionSnapshot, CompositionToken, PageDomain};
use crate::{book_resume_db::PageIdentity, book_scope::BookScopeKey, zip_tree::ZipTree};

/// Timings are opt-in, and never filtered by the measured duration.
pub(crate) struct CompositionPerf {
    kind: &'static str,
    started: Option<std::time::Instant>,
}
impl CompositionPerf {
    pub(crate) fn start(kind: &'static str) -> Self {
        Self {
            kind,
            started: crate::perf::is_enabled().then(std::time::Instant::now),
        }
    }
}
impl Drop for CompositionPerf {
    fn drop(&mut self) {
        if let Some(started) = self.started {
            crate::perf::event(
                "book_composition",
                self.kind,
                None,
                0,
                &[(
                    "elapsed_ms",
                    started.elapsed().as_secs_f64().mul_add(1000.0, 0.0).into(),
                )],
            );
        }
    }
}

/// Diagnostic-only request stamp: the captured id/clock survive FIFO and UI polls.
#[derive(Clone, Debug, Default)]
pub(crate) struct CompositionTrace {
    stamp: Option<(std::time::Instant, u64)>,
}
impl CompositionTrace {
    pub(crate) fn start(kind: &str, key: impl FnOnce() -> String) -> Self {
        if !crate::perf::is_enabled() {
            return Self::default();
        }
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let trace = Self {
            stamp: Some((
                std::time::Instant::now(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            )),
        };
        trace.event(kind, key);
        trace
    }
    pub(crate) fn event(&self, kind: &str, key: impl FnOnce() -> String) {
        if let Some((started, id)) = self.stamp {
            crate::perf::event(
                "book_composition",
                kind,
                Some(&key()),
                0,
                &[
                    ("trace_id", id.into()),
                    (
                        "elapsed_ms",
                        (started.elapsed().as_secs_f64() * 1000.0).into(),
                    ),
                ],
            );
        }
    }
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ScopeWork {
    pub(crate) builds: usize,
    pub(crate) visited: usize,
    pub(crate) enumerations: usize,
}
#[cfg(test)]
thread_local! {
    static SCOPE_WORK: std::cell::Cell<ScopeWork> = const { std::cell::Cell::new(ScopeWork { builds: 0, visited: 0, enumerations: 0 }) };
}
#[cfg(test)]
pub(crate) fn take_scope_work() -> ScopeWork {
    SCOPE_WORK.with(|work| work.replace(ScopeWork::default()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PresentationRole {
    Navigation,
    Supplement,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PresentationSlice {
    Full,
    Left,
    Right,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PresentationSlot {
    Center,
    Left,
    Right,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct PresentationOccurrence {
    pub(crate) item_index: usize,
    pub(crate) navigation_anchor: usize,
    pub(crate) role: PresentationRole,
    pub(crate) slice: PresentationSlice,
    pub(crate) slot: PresentationSlot,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PresentationDecision {
    Checking,
    Allowed(Vec<bool>),
    Hidden,
}

#[derive(Clone, Debug)]
pub(crate) struct CandidatePage {
    pub(crate) identity: PageIdentity,
    pub(crate) physical_archive: Option<PathBuf>,
    /// Only an unfiltered tree can prove the effective owning level.
    pub(crate) raw_tree: Option<Arc<ZipTree>>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CandidateOccurrence {
    Presented(PresentationOccurrence),
    IdentityOnly,
}
impl CandidateOccurrence {
    pub(crate) fn presented(&self) -> Option<PresentationOccurrence> {
        match self {
            Self::Presented(occurrence) => Some(*occurrence),
            Self::IdentityOnly => None,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CandidateCorrelation {
    pub(crate) context_id: u64,
    pub(crate) request_id: u64,
    pub(crate) items_generation: u64,
    pub(crate) occurrence: CandidateOccurrence,
    pub(crate) identity: PageIdentity,
}
impl CandidateCorrelation {
    pub(crate) fn perf_event(&self, kind: &str) {
        if crate::perf::is_enabled() {
            crate::perf::event(
                "book_composition",
                kind,
                None,
                0,
                &[
                    ("context_id", self.context_id.into()),
                    ("request_id", self.request_id.into()),
                    ("items_generation", self.items_generation.into()),
                ],
            );
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ScopePermissionToken {
    pub(crate) scope: BookScopeKey,
    pub(crate) token: CompositionToken,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CandidatePermission {
    #[expect(
        dead_code,
        reason = "Section 1.364 G3 readiness construction is not integrated; CandidatePermission::Checking remains part of live production permission/adoption comparisons and is not constructed by tests"
    )]
    Checking,
    Allowed(Option<ScopePermissionToken>),
    /// No owning level was inferred. This publication proves absence throughout
    /// the archive family, and expires on any composition publication.
    AbsentArchive(CompositionToken),
    Hidden(ScopePermissionToken),
}
#[derive(Debug)]
pub(crate) struct CandidatePermissionReply {
    pub(crate) trace: CompositionTrace,
    pub(crate) correlation: CandidateCorrelation,
    pub(crate) status: Result<CandidatePermission, CandidatePermissionError>,
}
impl CandidatePermissionReply {
    pub(crate) fn received(&self) {
        self.correlation.perf_event("candidate_received");
        self.trace.event("candidate_rtt", || {
            format!(
                "{}:{}",
                self.correlation.context_id, self.correlation.request_id
            )
        });
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CandidatePermissionError {
    UnsupportedSource(String),
    Unavailable(String),
}
impl From<String> for CandidatePermissionError {
    fn from(error: String) -> Self {
        Self::UnsupportedSource(error)
    }
}
impl From<&str> for CandidatePermissionError {
    fn from(error: &str) -> Self {
        Self::UnsupportedSource(error.into())
    }
}
impl std::fmt::Display for CandidatePermissionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsupportedSource(error) | Self::Unavailable(error) => f.write_str(error),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct CompositionTarget {
    pub(crate) scope: BookScopeKey,
    pub(crate) page: CompositionPageRef,
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum CompositionBindingWriteKind {
    #[default]
    Binding,
    AutomaticRule,
    /// Retain the requested binding so a later composition change is rechecked.
    LegacySpread(crate::settings::SpreadMode),
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CompositionWriteAdmission {
    pub(crate) targets: Vec<CompositionTarget>,
    pub(crate) binding_scope: Option<BookScopeKey>,
    pub(crate) binding_kind: CompositionBindingWriteKind,
    /// Worker receipts from the exact source that cannot support composition.
    pub(crate) unsupported_scopes: Vec<ScopePermissionToken>,
    pub(crate) unsupported_pages: Vec<PageIdentity>,
}
impl CompositionWriteAdmission {
    /// A qualified legacy Spread request can reuse the mode-only writer only when
    /// it matches the latest active composition. Unsupported source proofs retain
    /// their existing binding-write behavior instead of consuming a saved record.
    pub(crate) fn legacy_spread_view_mode(
        &self,
        snapshot: &CompositionSnapshot,
    ) -> Result<Option<crate::settings::SpreadMode>, String> {
        let CompositionBindingWriteKind::LegacySpread(requested) = self.binding_kind else {
            return Ok(None);
        };
        let Some(scope) = &self.binding_scope else {
            return Ok(None);
        };
        snapshot.status.clone()?;
        if self
            .unsupported_scopes
            .iter()
            .any(|proof| &proof.scope == scope)
        {
            return Ok(None);
        }
        let Some(row) = snapshot.rows.get(&scope.storage_key()) else {
            return Ok(None);
        };
        let expected = super::composition_spread_mode(
            row.composition.direction,
            row.composition.cover_enabled,
        );
        if requested == expected {
            return Ok(Some(expected));
        }
        let key = match expected {
            crate::settings::SpreadMode::Ltr => "2",
            crate::settings::SpreadMode::LtrCover => "3",
            crate::settings::SpreadMode::Rtl => "4",
            crate::settings::SpreadMode::RtlCover => "5",
            _ => unreachable!("a composition always derives a Spread binding"),
        };
        Err(format!(
            "この本の見開き表示は {} キーです。読む方向・表紙を変えるにはPCで本の構成を編集してください",
            crate::keymap::format_shortcut_key_token(key)
        ))
    }

    pub(crate) fn validate(&self, snapshot: &CompositionSnapshot) -> Result<(), String> {
        // An outside-scope write has no composition resource to protect.
        if self.targets.is_empty()
            && self.binding_scope.is_none()
            && self.unsupported_scopes.is_empty()
            && self.unsupported_pages.is_empty()
        {
            return Ok(());
        }
        snapshot.status.clone()?;
        for proof in &self.unsupported_scopes {
            if snapshot.token_for(&proof.scope) != proof.token {
                return Err("本の構成が更新されました。もう一度操作してください".into());
            }
        }
        self.legacy_spread_view_mode(snapshot)?;
        if self.binding_kind == CompositionBindingWriteKind::Binding
            && self.binding_scope.as_ref().is_some_and(|scope| {
                snapshot.rows.contains_key(&scope.storage_key())
                    && !self
                        .unsupported_scopes
                        .iter()
                        .any(|proof| &proof.scope == scope)
            })
        {
            return Err("本の構成で設定されています".into());
        }
        for target in &self.targets {
            if snapshot
                .rows
                .get(&target.scope.storage_key())
                .is_some_and(|row| {
                    row.composition
                        .hidden_pages
                        .iter()
                        .any(|page| page.matching_key() == target.page.matching_key())
                })
            {
                return Err("本の構成で非表示に設定されています".into());
            }
        }
        Ok(())
    }
}

/// Only the owning raw level is inspected; child books remain independent.
pub(crate) fn validate_archive_scope_in_tree(
    scope: &BookScopeKey,
    tree: &ZipTree,
) -> Result<(), CandidatePermissionError> {
    let raw = tree.raw_source();
    let mut node = &raw.root;
    for segment in scope
        .level_prefix
        .split('/')
        .filter(|value| !value.is_empty())
    {
        let matches = node
            .dirs
            .iter()
            .filter(|(name, _)| name.to_lowercase() == segment.to_lowercase())
            .collect::<Vec<_>>();
        if matches.is_empty() {
            return Err(CandidatePermissionError::Unavailable(
                "archive level is unavailable".into(),
            ));
        }
        if matches.len() != 1 {
            return Err("archive level is ambiguous".into());
        }
        node = matches[0].1;
    }
    let domain = PageDomain::ArchiveLevel {
        prefix: scope.level_prefix.clone(),
    };
    let mut identities = std::collections::HashSet::new();
    for entry in &node.images {
        let page = CompositionPageRef::ArchiveEntry {
            entry_name: entry.entry_name.clone(),
        };
        domain
            .validate_page(&page)
            .map_err(|error| CandidatePermissionError::UnsupportedSource(error.to_string()))?;
        if !identities.insert(page.matching_key()) {
            return Err("archive pages have ambiguous normalized identities".into());
        }
    }
    Ok(())
}

pub(crate) fn validate_archive_scope_source(
    scope: &BookScopeKey,
    physical: &std::path::Path,
) -> Result<(), CandidatePermissionError> {
    let entries = if physical.is_dir()
        && crate::path_key::normalize_keep_drive(physical)
            != crate::path_key::normalize_keep_drive(&scope.logical_root)
    {
        crate::zip_loader::enumerate_converted_image_entries_detailed_readonly_with_cancel(
            physical, None,
        )
    } else {
        crate::zip_loader::enumerate_image_entries_detailed_readonly_with_cancel(physical, None)
    }
    .map_err(|error| CandidatePermissionError::Unavailable(error.to_string()))?;
    validate_archive_scope_in_tree(scope, &ZipTree::build(physical.to_owned(), entries.entries))
}

impl CandidatePermission {
    pub(crate) fn is_current(&self, snapshot: &CompositionSnapshot) -> bool {
        match self {
            Self::Checking => false,
            Self::Allowed(None) => true,
            Self::AbsentArchive(token) => {
                snapshot.status.is_ok() && snapshot.publication_token() == *token
            }
            Self::Allowed(Some(proof)) | Self::Hidden(proof) => {
                snapshot.status.is_ok() && snapshot.token_for(&proof.scope) == proof.token
            }
        }
    }
}

/// Pure, bounded snapshot lookup. Never infer a ZIP's effective owning level
/// from the textual parent; only the entire family's absence can bypass it.
pub(crate) fn permission_without_composition(
    snapshot: &CompositionSnapshot,
    candidate: &CandidatePage,
) -> Option<CandidatePermission> {
    snapshot.status.as_ref().ok()?;
    match &candidate.identity {
        PageIdentity::Archive { container, .. } => {
            let root = BookScopeKey::archive(container, &[]).ok()?.storage_key();
            (!snapshot.archive_has_rows(&root))
                .then(|| CandidatePermission::AbsentArchive(snapshot.publication_token()))
        }
        PageIdentity::Document { .. } => {
            let (scope, _, _) = resolve_candidate_scope(candidate).ok()?;
            (!snapshot.rows.contains_key(&scope.storage_key())).then(|| {
                CandidatePermission::Allowed(Some(ScopePermissionToken {
                    token: snapshot.token_for(&scope),
                    scope,
                }))
            })
        }
        PageIdentity::Image { .. } => None,
    }
}

#[derive(Default)]
pub(crate) struct CandidateScopeCache {
    archives: std::collections::VecDeque<((String, String, usize), CachedCandidateArchive)>,
}
struct CachedCandidateArchive {
    _tree: Option<Arc<ZipTree>>,
    // Physical result-list sources have no immutable tree. Recheck file identity
    // and publications in the worker; errors are never retained in this cache.
    stamp: Option<(u64, std::time::SystemTime, CompositionToken)>,
    index: ArchiveScopeIndex,
}
impl CandidateScopeCache {
    #[cfg(test)]
    pub(crate) fn source_count_for_test(&self) -> usize {
        self.archives.len()
    }
    fn resolve(
        &mut self,
        snapshot: &CompositionSnapshot,
        candidate: &CandidatePage,
    ) -> Result<(BookScopeKey, PageDomain, CompositionPageRef), CandidatePermissionError> {
        let PageIdentity::Archive {
            container,
            entry_name,
        } = &candidate.identity
        else {
            return resolve_candidate_scope(candidate);
        };
        let _perf = CompositionPerf::start("candidate_scope");
        crate::book_scope::validate_relative_reference(entry_name)?;
        let physical = candidate
            .physical_archive
            .as_deref()
            .unwrap_or_else(|| std::path::Path::new(container));
        let physical_key = crate::path_key::normalize_keep_drive(physical);
        let tree = candidate
            .raw_tree
            .as_ref()
            .filter(|tree| crate::path_key::normalize_keep_drive(&tree.zip_path) == physical_key);
        let pointer = tree.map_or(0, |tree| Arc::as_ptr(tree) as usize);
        let stamp = if tree.is_some() {
            None
        } else {
            let meta = std::fs::metadata(physical)
                .map_err(|error| CandidatePermissionError::Unavailable(error.to_string()))?;
            // Converted directory trees have no single immutable file stamp.
            if !meta.is_file() {
                return resolve_candidate_scope(candidate);
            }
            Some((
                meta.len(),
                meta.modified()
                    .map_err(|error| CandidatePermissionError::Unavailable(error.to_string()))?,
                snapshot.publication_token(),
            ))
        };
        let root = BookScopeKey::archive(container, &[])?.storage_key();
        let key = (root, physical_key, pointer);
        let existing = self
            .archives
            .iter()
            .position(|(cached_key, _)| *cached_key == key);
        if let Some(position) = existing {
            let entry = self.archives.remove(position).unwrap();
            if entry.1.stamp == stamp {
                self.archives.push_back(entry);
            }
        }
        if self
            .archives
            .back()
            .is_none_or(|(cached_key, cached)| *cached_key != key || cached.stamp != stamp)
        {
            let index = prepare_archive_scope_index(candidate, container, physical)?;
            // A result list can traverse arbitrarily many books in one lease.
            // Bound its working set; retain one oversized book so its next page
            // still reuses the index. All eviction/destruction stays here.
            while !self.archives.is_empty()
                && (self.archives.len() >= 16
                    || self
                        .archives
                        .iter()
                        .map(|(_, entry)| entry.index.entries.len())
                        .sum::<usize>()
                        .saturating_add(index.entries.len())
                        > 65_536)
            {
                self.archives.pop_front();
            }
            self.archives.push_back((
                key.clone(),
                CachedCandidateArchive {
                    _tree: tree.cloned(),
                    stamp,
                    index,
                },
            ));
        }
        let (scope, domain) = self
            .archives
            .back()
            .unwrap()
            .1
            .index
            .scope_for(entry_name)?;
        let page = CompositionPageRef::ArchiveEntry {
            entry_name: entry_name.clone(),
        };
        domain
            .validate_page(&page)
            .map_err(|error| error.to_string())?;
        Ok((scope, domain, page))
    }

    pub(crate) fn permission(
        &mut self,
        snapshot: &CompositionSnapshot,
        candidate: &CandidatePage,
    ) -> Result<CandidatePermission, CandidatePermissionError> {
        let _perf = CompositionPerf::start("candidate_permission");
        snapshot
            .status
            .clone()
            .map_err(CandidatePermissionError::Unavailable)?;
        if let Some(permission) = permission_without_composition(snapshot, candidate) {
            return Ok(permission);
        }
        let resolved = self.resolve(snapshot, candidate)?;
        permission_for_scope(snapshot, resolved)
    }
}

/// Worker-only logical scope resolution. An archive entry's textual parent alone
/// cannot prove a collapsed/nested book boundary; use the safe raw tree.
pub(crate) fn resolve_candidate_scope(
    candidate: &CandidatePage,
) -> Result<(BookScopeKey, PageDomain, CompositionPageRef), CandidatePermissionError> {
    let _perf = CompositionPerf::start("candidate_scope");
    match &candidate.identity {
        PageIdentity::Document {
            container,
            page_num,
        } => {
            let page = CompositionPageRef::PdfPage {
                page_num: u32::try_from(*page_num).map_err(|_| "document page exceeds limit")?,
            };
            Ok((
                BookScopeKey::document(container)?,
                PageDomain::Document,
                page,
            ))
        }
        PageIdentity::Image { path } => {
            let path = std::path::Path::new(path);
            let parent = path.parent().ok_or("image has no parent folder")?;
            let name = path
                .file_name()
                .and_then(|value| value.to_str())
                .ok_or("invalid image filename")?;
            let page = CompositionPageRef::RelativePath { path: name.into() };
            PageDomain::ImageFolder
                .validate_page(&page)
                .map_err(|error| error.to_string())?;
            Ok((BookScopeKey::folder(parent)?, PageDomain::ImageFolder, page))
        }
        PageIdentity::Archive {
            container,
            entry_name,
        } => {
            crate::book_scope::validate_relative_reference(entry_name)?;
            let physical = candidate
                .physical_archive
                .as_deref()
                .unwrap_or_else(|| std::path::Path::new(container));
            let index = prepare_archive_scope_index(candidate, container, physical)?;
            let (scope, domain) = index.scope_for(entry_name)?;
            let page = CompositionPageRef::ArchiveEntry {
                entry_name: entry_name.clone(),
            };
            domain
                .validate_page(&page)
                .map_err(|error| error.to_string())?;
            Ok((scope, domain, page))
        }
    }
}

/// Identity-to-owning-scope index for one captured archive source. Every raw
/// node/page is inspected once; direct-level validation is shared by its pages.
struct ArchiveScopeIndex {
    entries: std::collections::HashMap<String, Result<usize, CandidatePermissionError>>,
    scopes: Vec<Result<(BookScopeKey, PageDomain), CandidatePermissionError>>,
    #[cfg(test)]
    visited_pages: usize,
}

impl ArchiveScopeIndex {
    fn prepare(container: &str, tree: &ZipTree) -> Self {
        let _perf = CompositionPerf::start("scope_index");
        #[cfg(test)]
        SCOPE_WORK.with(|work| {
            let mut next = work.get();
            next.builds += 1;
            work.set(next);
        });
        fn walk(
            index: &mut ArchiveScopeIndex,
            container: &str,
            node: &crate::zip_tree::ZipTreeNode,
            prefix: &mut Vec<String>,
            ambiguous: bool,
        ) {
            let result = (|| {
                if ambiguous {
                    return Err(CandidatePermissionError::UnsupportedSource(
                        "archive level is ambiguous".into(),
                    ));
                }
                let scope = BookScopeKey::archive(container, prefix)?;
                let domain = PageDomain::ArchiveLevel {
                    prefix: scope.level_prefix.clone(),
                };
                let mut identities = std::collections::HashSet::with_capacity(node.images.len());
                for entry in &node.images {
                    let page = CompositionPageRef::ArchiveEntry {
                        entry_name: entry.entry_name.clone(),
                    };
                    domain
                        .validate_page(&page)
                        .map_err(|error| error.to_string())?;
                    if !identities.insert(page.matching_key()) {
                        return Err(CandidatePermissionError::UnsupportedSource(
                            "archive pages have ambiguous normalized identities".into(),
                        ));
                    }
                }
                Ok((scope, domain))
            })();
            let scope_index = index.scopes.len();
            index.scopes.push(result);
            for entry in &node.images {
                #[cfg(test)]
                {
                    index.visited_pages += 1;
                    SCOPE_WORK.with(|work| {
                        let mut next = work.get();
                        next.visited += 1;
                        work.set(next);
                    });
                }
                let key = crate::book_bookmarks::normalize_page_path(&entry.entry_name);
                index
                    .entries
                    .entry(key)
                    .and_modify(|entry| {
                        *entry = Err(CandidatePermissionError::UnsupportedSource(
                            "archive page has no unambiguous owning level".into(),
                        ))
                    })
                    .or_insert(Ok(scope_index));
            }
            let mut child_counts = std::collections::HashMap::<String, usize>::new();
            for name in node.dirs.keys() {
                *child_counts.entry(name.to_lowercase()).or_default() += 1;
            }
            for (name, child) in &node.dirs {
                prefix.push(name.clone());
                walk(
                    index,
                    container,
                    child,
                    prefix,
                    ambiguous || child_counts[&name.to_lowercase()] > 1,
                );
                prefix.pop();
            }
        }
        let mut index = Self {
            entries: Default::default(),
            scopes: Vec::new(),
            #[cfg(test)]
            visited_pages: 0,
        };
        walk(
            &mut index,
            container,
            &tree.raw_source().root,
            &mut Vec::new(),
            false,
        );
        index
    }
    fn scope_for(
        &self,
        entry: &str,
    ) -> Result<(BookScopeKey, PageDomain), CandidatePermissionError> {
        let key = crate::book_bookmarks::normalize_page_path(entry);
        let scope_index = self
            .entries
            .get(&key)
            .ok_or_else(|| {
                CandidatePermissionError::Unavailable(
                    "archive page owning level is unavailable".into(),
                )
            })?
            .clone()?;
        self.scopes[scope_index].clone()
    }
}

fn prepare_archive_scope_index(
    candidate: &CandidatePage,
    container: &str,
    physical: &std::path::Path,
) -> Result<ArchiveScopeIndex, CandidatePermissionError> {
    if let Some(tree) = candidate.raw_tree.as_deref().filter(|tree| {
        crate::path_key::normalize_keep_drive(&tree.zip_path)
            == crate::path_key::normalize_keep_drive(physical)
    }) {
        return Ok(ArchiveScopeIndex::prepare(container, tree));
    }
    let perf = CompositionPerf::start("candidate_enumerate");
    #[cfg(test)]
    SCOPE_WORK.with(|work| {
        let mut next = work.get();
        next.enumerations += 1;
        work.set(next);
    });
    let entries = if physical.is_dir()
        && crate::path_key::normalize_keep_drive(physical)
            != crate::path_key::normalize_keep_drive(std::path::Path::new(container))
    {
        crate::zip_loader::enumerate_converted_image_entries_detailed_readonly_with_cancel(
            physical, None,
        )
    } else {
        crate::zip_loader::enumerate_image_entries_detailed_readonly_with_cancel(physical, None)
    }
    .map_err(|error| CandidatePermissionError::Unavailable(error.to_string()))?;
    drop(perf);
    Ok(ArchiveScopeIndex::prepare(
        container,
        &ZipTree::build(physical.to_owned(), entries.entries),
    ))
}

pub(crate) fn candidate_permission(
    snapshot: &CompositionSnapshot,
    candidate: &CandidatePage,
) -> Result<CandidatePermission, CandidatePermissionError> {
    CandidateScopeCache::default().permission(snapshot, candidate)
}

fn permission_for_scope(
    snapshot: &CompositionSnapshot,
    (scope, domain, page): (BookScopeKey, PageDomain, CompositionPageRef),
) -> Result<CandidatePermission, CandidatePermissionError> {
    let proof = ScopePermissionToken {
        token: snapshot.token_for(&scope),
        scope,
    };
    if let Some(row) = snapshot.rows.get(&proof.scope.storage_key()) {
        if row.domain != domain {
            return Err(CandidatePermissionError::Unavailable(
                "saved composition kind does not match candidate".into(),
            ));
        }
        if row
            .composition
            .hidden_pages
            .iter()
            .any(|hidden| hidden.matching_key() == page.matching_key())
        {
            return Ok(CandidatePermission::Hidden(proof));
        }
    }
    Ok(CandidatePermission::Allowed(Some(proof)))
}

/// Output admission is checked in its worker when a real source is accepted.
/// Capturing a source or displaying a cached thumbnail is not an output permit.
#[derive(Clone)]
pub struct CompositionOutputCheck {
    service: super::BookCompositionService,
    candidate: CandidatePage,
}

pub(crate) const COMPOSITION_OUTPUT_HIDDEN_NOTICE: &str =
    "本の構成で非表示に設定されているため、出力から除外しました";

impl CompositionOutputCheck {
    pub(crate) fn identity(&self) -> &crate::book_resume_db::PageIdentity {
        &self.candidate.identity
    }

    pub(crate) fn with_identity(mut self, identity: crate::book_resume_db::PageIdentity) -> Self {
        self.candidate.identity = identity;
        self
    }

    pub(crate) fn new(service: super::BookCompositionService, candidate: CandidatePage) -> Self {
        Self { service, candidate }
    }

    /// Single-candidate adapter; multi-page workers share a run resolver.
    pub(crate) fn permits(&self) -> Result<bool, String> {
        self.permits_with(&mut CompositionOutputResolver::default())
    }

    pub(crate) fn permits_with(
        &self,
        resolver: &mut CompositionOutputResolver,
    ) -> Result<bool, String> {
        let snapshot = self.service.snapshot();
        snapshot.status.clone()?;
        match resolver.permission(&snapshot, &self.candidate, || self.service.snapshot()) {
            Ok(value) => Ok(value),
            Err(CandidatePermissionError::UnsupportedSource(reason)) => {
                crate::logger::log(format!(
                    "composition output: unsupported source, preserving ordinary output: {reason}"
                ));
                Ok(true)
            }
            Err(CandidatePermissionError::Unavailable(reason)) => Err(reason),
        }
    }
}

/// Static source indexes and revision-scoped hidden sets belong to one output
/// run. No permission result or source index is shared across worker lifetimes.
#[derive(Default)]
pub(crate) struct CompositionOutputResolver {
    archives: std::collections::HashMap<(String, String, usize), PreparedOutputArchive>,
    hidden: std::collections::HashMap<
        String,
        (
            CompositionToken,
            PageDomain,
            std::collections::HashSet<CompositionPageRef>,
        ),
    >,
    #[cfg(test)]
    pub(crate) prepared_sources: usize,
    #[cfg(test)]
    pub(crate) visited_pages: usize,
}

struct PreparedOutputArchive {
    // Keep the captured Arc alive alongside its pointer key; pointer reuse must
    // never alias another context's raw source within a run.
    _raw_tree: Option<Arc<ZipTree>>,
    index: Result<ArchiveScopeIndex, CandidatePermissionError>,
}

impl CompositionOutputResolver {
    pub(crate) fn permission(
        &mut self,
        snapshot: &CompositionSnapshot,
        candidate: &CandidatePage,
        fresh_snapshot: impl FnOnce() -> Arc<CompositionSnapshot>,
    ) -> Result<bool, CandidatePermissionError> {
        if snapshot.rows.is_empty() {
            return Ok(true);
        }
        let (scope, domain, page) = if let PageIdentity::Archive {
            container,
            entry_name,
        } = &candidate.identity
        {
            let root = crate::path_key::normalize_keep_drive(std::path::Path::new(container));
            let prefix = format!("{root}/");
            // BTreeMap's range gives O(log scopes) root membership, without
            // scanning all stored books for every selected page.
            let has_rows = snapshot.rows.contains_key(&root)
                || snapshot
                    .rows
                    .range(prefix.clone()..)
                    .next()
                    .is_some_and(|(key, _)| key.starts_with(&prefix));
            if !has_rows {
                return Ok(true);
            }
            crate::book_scope::validate_relative_reference(entry_name)?;
            let physical = candidate
                .physical_archive
                .as_deref()
                .unwrap_or_else(|| std::path::Path::new(container));
            let physical_key = crate::path_key::normalize_keep_drive(physical);
            let tree_ptr = candidate
                .raw_tree
                .as_ref()
                .filter(|tree| {
                    crate::path_key::normalize_keep_drive(&tree.zip_path) == physical_key
                })
                .map_or(0, |tree| Arc::as_ptr(tree) as usize);
            let key = (root, physical_key, tree_ptr);
            if !self.archives.contains_key(&key) {
                let index = prepare_archive_scope_index(candidate, container, physical);
                #[cfg(test)]
                {
                    self.prepared_sources += 1;
                    if let Ok(index) = &index {
                        self.visited_pages += index.visited_pages;
                    }
                }
                self.archives.insert(
                    key.clone(),
                    PreparedOutputArchive {
                        _raw_tree: candidate.raw_tree.clone(),
                        index,
                    },
                );
            }
            let index = self.archives[&key].index.as_ref().map_err(Clone::clone)?;
            let (scope, domain) = index.scope_for(entry_name)?;
            let page = CompositionPageRef::ArchiveEntry {
                entry_name: entry_name.clone(),
            };
            domain
                .validate_page(&page)
                .map_err(|error| error.to_string())?;
            (scope, domain, page)
        } else {
            resolve_candidate_scope(candidate)?
        };
        // Source preparation above may enumerate physical ZIP bytes. Accept the
        // real output source only against the publication after that work, also
        // when this run already owns an index. No pre-I/O permit is reused.
        let snapshot = fresh_snapshot();
        snapshot
            .status
            .clone()
            .map_err(CandidatePermissionError::Unavailable)?;
        let storage_key = scope.storage_key();
        let Some(row) = snapshot.rows.get(&storage_key) else {
            return Ok(true);
        };
        let token = snapshot.token_for(&scope);
        if self
            .hidden
            .get(&storage_key)
            .is_none_or(|(cached, _, _)| *cached != token)
        {
            self.hidden.insert(
                storage_key.clone(),
                (
                    token,
                    row.domain.clone(),
                    row.composition
                        .hidden_pages
                        .iter()
                        .map(CompositionPageRef::matching_key)
                        .collect(),
                ),
            );
        }
        let (_, stored_domain, hidden) = &self.hidden[&storage_key];
        if stored_domain != &domain {
            return Err(CandidatePermissionError::Unavailable(
                "saved composition kind does not match candidate".into(),
            ));
        }
        Ok(!hidden.contains(&page.matching_key()))
    }
}
