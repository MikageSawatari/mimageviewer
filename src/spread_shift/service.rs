//! One writable connection, ordered admission, immutable read publication, and
//! worker-only maintenance leases. The cloneable front handle never joins.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, Weak, mpsc};

use super::ShiftCountReply;
use crate::book_scope::BookScopeKey;
use crate::content_identity::{
    ContentIdentityProducer, ContentIdentityRecorder, ContentIdentityTrigger,
};

use super::{
    ShiftClearAllReply, ShiftOperation, ShiftReadReply, ShiftWatermarks, ShiftWriteKind,
    ShiftWriteReply, SpreadShiftPageRef, store,
};

#[derive(Clone)]
struct Snapshot {
    completed_through: u64,
    maintenance_epoch: u64,
    scope_epochs: Arc<ScopeMaintenanceEpochs>,
    rows: BTreeMap<String, SpreadShiftPageRef>,
    status: Result<(), String>,
}

impl Snapshot {
    fn read(&self, request: ReadRequest) -> ShiftReadReply {
        ShiftReadReply {
            cutoff: request.cutoff,
            completed_through: self.completed_through,
            maintenance_epoch: self.scope_epochs.for_key(&request.scope.storage_key()),
            row: self.rows.get(&request.scope.storage_key()).cloned(),
            status: self.status.clone(),
        }
    }

    fn count(&self, cutoff: u64) -> ShiftCountReply {
        ShiftCountReply {
            cutoff,
            completed_through: self.completed_through,
            maintenance_epoch: self.maintenance_epoch,
            count: self.rows.len(),
            status: self.status.clone(),
        }
    }
}

/// Immutable maintenance qualification, shared by the read snapshot and the
/// admission publication. Ordinary writes never advance these stamps.
#[derive(Clone, Default)]
struct ScopeMaintenanceEpochs {
    global: u64,
    exact: BTreeMap<String, u64>,
    families: BTreeMap<String, u64>,
}

impl ScopeMaintenanceEpochs {
    fn for_key(&self, key: &str) -> u64 {
        let mut epoch = self.global.max(self.exact.get(key).copied().unwrap_or(0));
        epoch = epoch.max(self.families.get(key).copied().unwrap_or(0));
        // Probe only separator boundaries in this key, never historical roots.
        // Include the slash itself for drive/filesystem roots.
        for (index, separator) in key.char_indices() {
            if separator == '/' {
                for ancestor in [&key[..index], &key[..index + 1]] {
                    epoch = epoch.max(self.families.get(ancestor).copied().unwrap_or(0));
                }
            } else if separator == ':' && key[index..].starts_with("::") {
                epoch = epoch.max(self.families.get(&key[..index]).copied().unwrap_or(0));
            }
        }
        epoch
    }

    fn advance(&mut self, epoch: u64, changed: &[String], hints: &MaintenanceHints) {
        match hints {
            MaintenanceHints::All => {
                self.global = epoch;
                self.exact.clear();
                self.families.clear();
            }
            MaintenanceHints::Scoped(root_families) => {
                for key in changed {
                    self.exact.insert(key.clone(), epoch);
                }
                for root in root_families {
                    self.families.insert(root.clone(), epoch);
                }
            }
        }
    }

    fn advanced(
        previous: &Arc<Self>,
        epoch: u64,
        changed: &[String],
        hints: &MaintenanceHints,
    ) -> Arc<Self> {
        match hints {
            MaintenanceHints::All => Arc::new(Self {
                global: epoch,
                ..Self::default()
            }),
            MaintenanceHints::Scoped(roots) if roots.is_empty() && changed.is_empty() => {
                Arc::clone(previous)
            }
            MaintenanceHints::Scoped(_) => {
                let mut next = (**previous).clone();
                next.advance(epoch, changed, hints);
                Arc::new(next)
            }
        }
    }
}

enum MaintenanceHints {
    Scoped(BTreeSet<String>),
    All,
}

impl Default for MaintenanceHints {
    fn default() -> Self {
        Self::Scoped(BTreeSet::new())
    }
}

impl MaintenanceHints {
    fn add_root(&mut self, key: String) {
        if let Self::Scoped(roots) = self {
            roots.insert(key);
        }
    }
}

struct ReadRequest {
    scope: BookScopeKey,
    cutoff: u64,
    reply: mpsc::Sender<ShiftReadReply>,
}

struct CountRequest {
    cutoff: u64,
    reply: mpsc::Sender<ShiftCountReply>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AdmissionMode {
    Running,
    StartingAfterMaintenance,
    Maintenance,
    Closed,
    ClosedStartingAfterMaintenance,
    ClosedMaintenance,
}

impl AdmissionMode {
    fn is_closed(self) -> bool {
        matches!(
            self,
            Self::Closed | Self::ClosedStartingAfterMaintenance | Self::ClosedMaintenance
        )
    }

    fn close(self) -> Self {
        match self {
            Self::StartingAfterMaintenance => Self::ClosedStartingAfterMaintenance,
            Self::Maintenance => Self::ClosedMaintenance,
            Self::Running => Self::Closed,
            closed => closed,
        }
    }
}

struct Admission {
    tx: Option<mpsc::Sender<Command>>,
    mode: AdmissionMode,
    watermarks: ShiftWatermarks,
    // Published independently of the snapshot, which the worker temporarily
    // takes for COW/DB work outside this lock.
    maintenance_epoch: u64,
    scope_epochs: Arc<ScopeMaintenanceEpochs>,
    snapshot: Option<Arc<Snapshot>>,
    deferred_commands: VecDeque<Command>,
    results: VecDeque<ShiftWriteReply>,
    clear_results: VecDeque<ShiftClearAllReply>,
    changed_scope_keys: Vec<String>,
    errors: Vec<String>,
}

struct Shared {
    admission: Mutex<Admission>,
    pending: AtomicUsize,
    #[cfg(test)]
    phase_changed: Condvar,
    #[cfg(test)]
    write_pause: Mutex<StartupPause>,
}

#[cfg(test)]
type StartupPause = Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>;
#[cfg(not(test))]
type StartupPause = ();

enum Mutation {
    Set(SpreadShiftPageRef),
    Clear,
}

enum MaintenanceAction {
    PagePaths(Vec<(PathBuf, PathBuf)>, store::OutsideScopePolicy),
    RenameBookRoot {
        source: String,
        target: String,
        collision: crate::rename_key_migration::PathMigrationCollision,
    },
    #[cfg(test)]
    PurgeBookRoot(String),
}

enum Command {
    Write {
        sequence: u64,
        scope: BookScopeKey,
        operation: ShiftOperation,
        mutation: Mutation,
    },
    Read(ReadRequest),
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Section 1.364 G3 is not integrated; retain the production layout/adoption contract and its correctness checks"
        )
    )]
    Count(CountRequest),
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Section 1.364 G3 is not integrated; retain the production layout/adoption contract and its correctness checks"
        )
    )]
    ClearAll {
        sequence: u64,
    },
    Maintain {
        sequence: u64,
        action: MaintenanceAction,
    },
    BeginMaintenance(mpsc::Sender<Result<(), String>>),
    EndMaintenance(MaintenanceHints, mpsc::Sender<Result<(), String>>),
    #[cfg(test)]
    Pause(mpsc::Sender<()>, mpsc::Receiver<()>),
}

/// The registry keeps weak portals; a service or one current lease owns a portal.
struct MaintenancePortal {
    state: Mutex<PortalState>,
    released: Condvar,
}

#[derive(Default)]
struct PortalState {
    lease: PortalLease,
    next_generation: u64,
    service: Weak<Shared>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum PortalLease {
    #[default]
    Idle,
    Leased(u64),
}

static PORTALS: OnceLock<Mutex<HashMap<String, Weak<MaintenancePortal>>>> = OnceLock::new();

fn portal_at(data_dir: &Path) -> Result<Arc<MaintenancePortal>, String> {
    // --data-dir keeps released relative-path support. Capture its lexical
    // absolute spelling without canonicalization or filesystem probing.
    let absolute = std::path::absolute(data_dir).map_err(|error| error.to_string())?;
    let key = crate::path_key::physical_path_spelling(&absolute)
        .ok_or("invalid spread shift data directory")?;
    let mut portals = PORTALS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap();
    if let Some(portal) = portals.get(&key).and_then(Weak::upgrade) {
        return Ok(portal);
    }
    let portal = Arc::new(MaintenancePortal {
        state: Mutex::new(PortalState::default()),
        released: Condvar::new(),
    });
    portals.insert(key, Arc::downgrade(&portal));
    Ok(portal)
}

#[derive(Clone)]
pub(crate) struct SpreadShiftService {
    shared: Arc<Shared>,
    // Keep the registry portal alive as long as a service front handle exists.
    _portal: Arc<MaintenancePortal>,
}

pub(crate) struct SpreadShiftProcessOwner {
    shared: Arc<Shared>,
    _portal: Arc<MaintenancePortal>,
    handle: Option<std::thread::JoinHandle<()>>,
    recorder: Option<ContentIdentityRecorder>,
}

impl SpreadShiftService {
    pub(crate) fn spawn_at(
        data_dir: PathBuf,
        observer: Option<ContentIdentityProducer>,
    ) -> Result<(Self, SpreadShiftProcessOwner), String> {
        Self::spawn_inner(data_dir, observer, StartupPause::default())
    }

    fn spawn_inner(
        data_dir: PathBuf,
        observer: Option<ContentIdentityProducer>,
        startup_pause: StartupPause,
    ) -> Result<(Self, SpreadShiftProcessOwner), String> {
        // Capture before worker launch so a later cwd change cannot retarget DB I/O.
        let data_dir = std::path::absolute(data_dir).map_err(|error| error.to_string())?;
        let portal = portal_at(&data_dir)?;
        let (tx, rx) = mpsc::channel();
        let shared = Arc::new(Shared {
            admission: Mutex::new(Admission {
                tx: Some(tx),
                mode: AdmissionMode::Running,
                watermarks: ShiftWatermarks {
                    admitted: 0,
                    completed_through: 0,
                },
                maintenance_epoch: 0,
                scope_epochs: Arc::new(ScopeMaintenanceEpochs::default()),
                snapshot: None,
                deferred_commands: VecDeque::new(),
                results: VecDeque::new(),
                clear_results: VecDeque::new(),
                changed_scope_keys: Vec::new(),
                errors: Vec::new(),
            }),
            pending: AtomicUsize::new(0),
            #[cfg(test)]
            phase_changed: Condvar::new(),
            #[cfg(test)]
            write_pause: Mutex::new(None),
        });
        let startup_wait = {
            let mut state = portal.state.lock().unwrap();
            if state.service.upgrade().is_some() {
                return Err("a spread shift service already owns this data directory".into());
            }
            let wait = match state.lease {
                PortalLease::Idle => None,
                PortalLease::Leased(generation) => Some(generation),
            };
            if wait.is_some() {
                shared.admission.lock().unwrap().mode = AdmissionMode::StartingAfterMaintenance;
            }
            state.service = Arc::downgrade(&shared);
            wait
        };
        let worker_shared = Arc::clone(&shared);
        let worker_portal = Arc::clone(&portal);
        let handle = std::thread::Builder::new()
            .name("spread-shift-writer".into())
            .spawn(move || {
                run_worker(
                    data_dir,
                    worker_shared,
                    worker_portal,
                    startup_wait,
                    observer,
                    rx,
                    startup_pause,
                )
            })
            .map_err(|error| error.to_string())?;
        Ok((
            Self {
                shared: Arc::clone(&shared),
                _portal: Arc::clone(&portal),
            },
            SpreadShiftProcessOwner {
                shared,
                _portal: portal,
                handle: Some(handle),
                recorder: None,
            },
        ))
    }

    pub(crate) fn watermarks(&self) -> ShiftWatermarks {
        self.shared.admission.lock().unwrap().watermarks
    }

    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Section 1.364 G3 is not integrated; retain the production layout/adoption contract and its correctness checks"
        )
    )]
    pub(crate) fn maintenance_epoch(&self) -> u64 {
        self.shared.admission.lock().unwrap().maintenance_epoch
    }

    pub(crate) fn maintenance_epoch_for(&self, scope: &BookScopeKey) -> u64 {
        self.shared
            .admission
            .lock()
            .unwrap()
            .scope_epochs
            .for_key(&scope.storage_key())
    }

    /// HUD-only observation. This is not a completion proof for open/restore.
    pub(crate) fn observed_row(&self, scope: &BookScopeKey) -> Option<SpreadShiftPageRef> {
        self.shared
            .admission
            .lock()
            .unwrap()
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.rows.get(&scope.storage_key()).cloned())
    }

    pub(crate) fn read_after(
        &self,
        scope: BookScopeKey,
        cutoff: u64,
    ) -> mpsc::Receiver<ShiftReadReply> {
        let (reply, rx) = mpsc::channel();
        let request = ReadRequest {
            scope,
            cutoff,
            reply,
        };
        let mut admission = self.shared.admission.lock().unwrap();
        if let Err(error) = request.scope.validate() {
            send_read_error(&admission, request, error);
        } else if cutoff > admission.watermarks.admitted || admission.mode.is_closed() {
            send_read_error(
                &admission,
                request,
                "spread shift admission closed or cutoff not admitted".into(),
            );
        } else if matches!(
            admission.mode,
            AdmissionMode::Maintenance | AdmissionMode::StartingAfterMaintenance
        ) {
            self.shared.pending.fetch_add(1, Ordering::AcqRel);
            admission
                .deferred_commands
                .push_back(Command::Read(request));
        } else if admission.watermarks.admitted == admission.watermarks.completed_through
            && let Some(snapshot) = &admission.snapshot
            && snapshot.completed_through >= cutoff
        {
            let tx = request.reply.clone();
            let _ = tx.send(snapshot.read(request));
        } else {
            let backup = request.reply.clone();
            let error_scope = request.scope.clone();
            if let Err(error) = send_command(&self.shared, &mut admission, Command::Read(request)) {
                send_read_error(
                    &admission,
                    ReadRequest {
                        scope: error_scope,
                        cutoff,
                        reply: backup,
                    },
                    error,
                );
            }
        }
        rx
    }

    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Section 1.364 G3 is not integrated; retain the production layout/adoption contract and its correctness checks"
        )
    )]
    pub(crate) fn count_after(&self, cutoff: u64) -> mpsc::Receiver<ShiftCountReply> {
        let (reply, rx) = mpsc::channel();
        let request = CountRequest { cutoff, reply };
        let mut admission = self.shared.admission.lock().unwrap();
        if cutoff > admission.watermarks.admitted || admission.mode.is_closed() {
            send_count_error(
                &admission,
                request,
                "spread shift admission closed or cutoff not admitted".into(),
            );
        } else if matches!(
            admission.mode,
            AdmissionMode::Maintenance | AdmissionMode::StartingAfterMaintenance
        ) {
            self.shared.pending.fetch_add(1, Ordering::AcqRel);
            admission
                .deferred_commands
                .push_back(Command::Count(request));
        } else if admission.watermarks.admitted == admission.watermarks.completed_through
            && let Some(snapshot) = &admission.snapshot
            && snapshot.completed_through >= cutoff
        {
            let _ = request.reply.send(snapshot.count(cutoff));
        } else {
            let backup = request.reply.clone();
            if let Err(error) = send_command(&self.shared, &mut admission, Command::Count(request))
            {
                send_count_error(
                    &admission,
                    CountRequest {
                        cutoff,
                        reply: backup,
                    },
                    error,
                );
            }
        }
        rx
    }

    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Section 1.364 G3 is not integrated; retain the production layout/adoption contract and its correctness checks"
        )
    )]
    pub(crate) fn clear_all(&self) -> Result<u64, String> {
        let mut admission = self.shared.admission.lock().unwrap();
        require_write_admission(&admission)?;
        let sequence = admission
            .watermarks
            .admitted
            .checked_add(1)
            .ok_or("spread shift sequence exhausted")?;
        send_command(&self.shared, &mut admission, Command::ClearAll { sequence })?;
        admission.watermarks.admitted = sequence;
        Ok(sequence)
    }

    pub(crate) fn set_shift(
        &self,
        scope: BookScopeKey,
        anchor: SpreadShiftPageRef,
        operation: ShiftOperation,
    ) -> Result<u64, String> {
        scope.validate()?;
        anchor.validate()?;
        self.write(scope, operation, Mutation::Set(anchor))
    }

    pub(crate) fn clear_shift(
        &self,
        scope: BookScopeKey,
        operation: ShiftOperation,
    ) -> Result<u64, String> {
        scope.validate()?;
        self.write(scope, operation, Mutation::Clear)
    }

    fn write(
        &self,
        scope: BookScopeKey,
        operation: ShiftOperation,
        mutation: Mutation,
    ) -> Result<u64, String> {
        let mut admission = self.shared.admission.lock().unwrap();
        if admission.mode.is_closed() {
            return Err("spread shift writes unavailable during exit".into());
        }
        if let Some(snapshot) = &admission.snapshot {
            snapshot.status.clone()?;
        }
        let sequence = admission
            .watermarks
            .admitted
            .checked_add(1)
            .ok_or("spread shift sequence exhausted")?;
        let command = Command::Write {
            sequence,
            scope,
            operation,
            mutation,
        };
        if matches!(
            admission.mode,
            AdmissionMode::Maintenance | AdmissionMode::StartingAfterMaintenance
        ) {
            // Ordinary edits in unaffected sibling viewers remain admitted.
            // Reuse the lease's ordered dependency FIFO; the DB stays closed.
            self.shared.pending.fetch_add(1, Ordering::AcqRel);
            admission.deferred_commands.push_back(command);
        } else {
            send_command(&self.shared, &mut admission, command)?;
        }
        // Publication is after successful acceptance, while every &self sender and
        // completion publisher still share this same short admission lock.
        admission.watermarks.admitted = sequence;
        Ok(sequence)
    }

    /// Reports admission only; the worker closes its connection before applying
    /// the mapping and publishes terminal errors through drain_errors().
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Section 1.364 G3 is not integrated; retain the production layout/adoption contract and its correctness checks"
        )
    )]
    pub(crate) fn migrate_page_paths(
        &self,
        mappings: Vec<(PathBuf, PathBuf)>,
    ) -> Result<(), String> {
        self.maintain(MaintenanceAction::PagePaths(
            mappings,
            store::OutsideScopePolicy::PreserveMissing,
        ))
    }

    /// Book transfers must remove references to pages that leave their source scope
    /// before another page can reuse the vacated name.
    pub(crate) fn migrate_book_page_paths(
        &self,
        mappings: Vec<(PathBuf, PathBuf)>,
    ) -> Result<(), String> {
        self.maintain(MaintenanceAction::PagePaths(
            mappings,
            store::OutsideScopePolicy::RemoveMovedOutside,
        ))
    }

    #[cfg(test)]
    pub(crate) fn rename_book_root(&self, source: &Path, target: &Path) -> Result<(), String> {
        self.rename_book_root_with_collision(
            source,
            target,
            crate::rename_key_migration::PathMigrationCollision::DestinationWins,
        )
    }

    pub(crate) fn rename_book_root_with_collision(
        &self,
        source: &Path,
        target: &Path,
        collision: crate::rename_key_migration::PathMigrationCollision,
    ) -> Result<(), String> {
        self.maintain(MaintenanceAction::RenameBookRoot {
            source: BookScopeKey::folder(source)?.storage_key(),
            target: BookScopeKey::folder(target)?.storage_key(),
            collision,
        })
    }

    #[cfg(test)]
    pub(crate) fn purge_book_root(&self, root: &Path) -> Result<(), String> {
        self.maintain(MaintenanceAction::PurgeBookRoot(
            BookScopeKey::folder(root)?.storage_key(),
        ))
    }

    fn maintain(&self, action: MaintenanceAction) -> Result<(), String> {
        let mut admission = self.shared.admission.lock().unwrap();
        let root_operation = match &action {
            MaintenanceAction::RenameBookRoot { .. } => true,
            #[cfg(test)]
            MaintenanceAction::PurgeBookRoot(_) => true,
            MaintenanceAction::PagePaths(..) => false,
        };
        let defer = root_operation
            && matches!(
                admission.mode,
                AdmissionMode::Maintenance | AdmissionMode::StartingAfterMaintenance
            );
        if !defer {
            require_write_admission(&admission)?;
        }
        let sequence = admission
            .watermarks
            .admitted
            .checked_add(1)
            .ok_or("spread shift sequence exhausted")?;
        let command = Command::Maintain { sequence, action };
        if defer {
            // The filesystem operation already succeeded. Accept it as a lease
            // dependency, in the same FIFO as reads, without touching the DB.
            self.shared.pending.fetch_add(1, Ordering::AcqRel);
            admission.deferred_commands.push_back(command);
        } else {
            send_command(&self.shared, &mut admission, command)?;
        }
        admission.watermarks.admitted = sequence;
        Ok(())
    }

    pub(crate) fn drain_results(&self) -> Vec<ShiftWriteReply> {
        self.shared
            .admission
            .lock()
            .unwrap()
            .results
            .drain(..)
            .collect()
    }

    pub(crate) fn drain_errors(&self) -> Vec<String> {
        std::mem::take(&mut self.shared.admission.lock().unwrap().errors)
    }

    pub(crate) fn drain_clear_results(&self) -> Vec<ShiftClearAllReply> {
        self.shared
            .admission
            .lock()
            .unwrap()
            .clear_results
            .drain(..)
            .collect()
    }

    /// Exact storage keys of actual row changes, for context-scoped D2 refresh.
    pub(crate) fn drain_changed_scope_keys(&self) -> Vec<String> {
        let keys = std::mem::take(&mut self.shared.admission.lock().unwrap().changed_scope_keys);
        keys.into_iter()
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    pub(crate) fn is_busy(&self) -> bool {
        let admission = self.shared.admission.lock().unwrap();
        self.shared.pending.load(Ordering::Acquire) > 0
            || !admission.results.is_empty()
            || !admission.clear_results.is_empty()
            || !admission.errors.is_empty()
    }

    pub(crate) fn is_ready(&self) -> bool {
        let admission = self.shared.admission.lock().unwrap();
        admission.mode == AdmissionMode::Running && admission.snapshot.is_some()
    }

    pub(crate) fn close_admission(&self) {
        let mut admission = self.shared.admission.lock().unwrap();
        admission.mode = admission.mode.close();
    }

    #[cfg(test)]
    pub(crate) fn pause_for_test(&self) -> mpsc::Sender<()> {
        let (entered_tx, entered_rx) = mpsc::channel();
        let (resume_tx, resume_rx) = mpsc::channel();
        let mut admission = self.shared.admission.lock().unwrap();
        send_command(
            &self.shared,
            &mut admission,
            Command::Pause(entered_tx, resume_rx),
        )
        .unwrap();
        drop(admission);
        entered_rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        resume_tx
    }

    #[cfg(test)]
    fn pause_next_write_snapshot_for_test(&self) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (entered_tx, entered_rx) = mpsc::channel();
        let (resume_tx, resume_rx) = mpsc::channel();
        *self.shared.write_pause.lock().unwrap() = Some((entered_tx, resume_rx));
        (entered_rx, resume_tx)
    }
}

fn require_write_admission(admission: &Admission) -> Result<(), String> {
    if admission.mode != AdmissionMode::Running {
        return Err("spread shift writes unavailable during maintenance or exit".into());
    }
    if let Some(snapshot) = &admission.snapshot {
        snapshot.status.clone()?;
    }
    Ok(())
}

fn send_command(
    shared: &Shared,
    admission: &mut Admission,
    command: Command,
) -> Result<(), String> {
    shared.pending.fetch_add(1, Ordering::AcqRel);
    if admission
        .tx
        .as_ref()
        .is_some_and(|tx| tx.send(command).is_ok())
    {
        Ok(())
    } else {
        shared.pending.fetch_sub(1, Ordering::Release);
        Err("spread shift worker unavailable".into())
    }
}

fn send_read_error(admission: &Admission, request: ReadRequest, error: String) {
    let _ = request.reply.send(ShiftReadReply {
        cutoff: request.cutoff,
        completed_through: admission.watermarks.completed_through,
        maintenance_epoch: admission.scope_epochs.for_key(&request.scope.storage_key()),
        row: None,
        status: Err(error),
    });
}

fn send_count_error(admission: &Admission, request: CountRequest, error: String) {
    let _ = request.reply.send(ShiftCountReply {
        cutoff: request.cutoff,
        completed_through: admission.watermarks.completed_through,
        maintenance_epoch: admission.maintenance_epoch,
        count: 0,
        status: Err(error),
    });
}

impl SpreadShiftProcessOwner {
    pub(crate) fn retain_recorder_for_exit(&mut self, recorder: Option<ContentIdentityRecorder>) {
        if recorder.is_some() {
            self.recorder = recorder;
        }
    }

    /// Process-exit owner only. Close all front admission, drain FIFO, close the
    /// SQLite connection/producer, then join before releasing the recorder.
    pub(crate) fn shutdown_and_join(mut self) -> Vec<ShiftWriteReply> {
        {
            let mut admission = self.shared.admission.lock().unwrap();
            admission.mode = admission.mode.close();
            admission.tx = None;
            #[cfg(test)]
            self.shared.phase_changed.notify_all();
        }
        if let Some(handle) = self.handle.take() {
            if handle.join().is_err() {
                crate::logger::log("spread shift writer panicked during exit");
            }
        }
        let mut portal = self._portal.state.lock().unwrap();
        if portal
            .service
            .upgrade()
            .is_some_and(|service| Arc::ptr_eq(&service, &self.shared))
        {
            portal.service = Weak::new();
        }
        drop(portal);
        let results = self
            .shared
            .admission
            .lock()
            .unwrap()
            .results
            .drain(..)
            .collect();
        // The recorder is deliberately retained until all successful Set edits
        // have been sent and the producer's sender has been dropped.
        self.recorder = None;
        results
    }
}

impl Drop for SpreadShiftProcessOwner {
    fn drop(&mut self) {
        // Only explicit shutdown_and_join waits. Dropping an App-facing guard
        // must not add a UI join; process owner handoff provides the normal drain.
        let mut admission = self.shared.admission.lock().unwrap();
        admission.mode = admission.mode.close();
        admission.tx = None;
    }
}

/// Call and drop this lease only inside the existing maintenance worker. Its
/// ACKs close/reload the single writer connection; frontend service Drop never waits.
pub(crate) struct SpreadShiftMaintenanceLease {
    portal: Arc<MaintenancePortal>,
    service: Option<(Arc<Shared>, mpsc::Sender<Command>)>,
    hints: RefCell<MaintenanceHints>,
}

impl SpreadShiftMaintenanceLease {
    /// Successful filesystem root operations affect old/new scopes even when
    /// their shift rows are absent or the destination row wins unchanged.
    pub(crate) fn invalidate_root_family(&self, root: &Path) {
        let mut hints = self.hints.borrow_mut();
        match BookScopeKey::folder(root) {
            Ok(scope) => {
                hints.add_root(scope.storage_key());
            }
            Err(_) => *hints = MaintenanceHints::All,
        }
    }

    pub(crate) fn invalidate_unknown_failure(&self) {
        *self.hints.borrow_mut() = MaintenanceHints::All;
    }
}

pub(crate) fn maintenance_at(data_dir: &Path) -> Result<SpreadShiftMaintenanceLease, String> {
    let portal = portal_at(data_dir)?;
    let service = {
        let mut state = portal.state.lock().unwrap();
        while state.lease != PortalLease::Idle {
            state = portal.released.wait(state).unwrap();
        }
        state.next_generation = state
            .next_generation
            .checked_add(1)
            .expect("maintenance generation exhausted");
        state.lease = PortalLease::Leased(state.next_generation);
        state.service.upgrade()
    };
    let service = if let Some(service) = service {
        let (reply, rx) = mpsc::channel();
        let begin = {
            let mut admission = service.admission.lock().unwrap();
            if admission.mode.is_closed() {
                Err("spread shift service is closing".into())
            } else {
                admission.mode = AdmissionMode::Maintenance;
                let result =
                    send_command(&service, &mut admission, Command::BeginMaintenance(reply))
                        .map(|()| admission.tx.as_ref().unwrap().clone());
                #[cfg(test)]
                service.phase_changed.notify_all();
                result
            }
        };
        match begin.and_then(|tx| {
            rx.recv().map_err(|error| error.to_string())??;
            Ok(tx)
        }) {
            Ok(tx) => Some((service, tx)),
            Err(error) => {
                portal.state.lock().unwrap().lease = PortalLease::Idle;
                portal.released.notify_all();
                return Err(error);
            }
        }
    } else {
        None
    };
    Ok(SpreadShiftMaintenanceLease {
        portal,
        service,
        hints: RefCell::new(MaintenanceHints::default()),
    })
}

impl Drop for SpreadShiftMaintenanceLease {
    fn drop(&mut self) {
        if let Some((service, tx)) = &self.service {
            let (reply, rx) = mpsc::channel();
            // Keep the actor alive through lease release even after process-exit
            // admission closes, so accepted dependencies still drain normally.
            service.pending.fetch_add(1, Ordering::AcqRel);
            let hints = std::mem::take(self.hints.get_mut());
            let sent = tx
                .send(Command::EndMaintenance(hints, reply))
                .map_err(|error| {
                    service.pending.fetch_sub(1, Ordering::Release);
                    error.to_string()
                });
            let result = sent.and_then(|()| rx.recv().map_err(|error| error.to_string())?);
            if let Err(error) = result {
                crate::logger::log(format!("spread shift maintenance end failed: {error}"));
            }
        }
        self.portal.state.lock().unwrap().lease = PortalLease::Idle;
        self.portal.released.notify_all();
    }
}

fn open_snapshot(
    data_dir: &Path,
    completed_through: u64,
    maintenance_epoch: u64,
    scope_epochs: Arc<ScopeMaintenanceEpochs>,
) -> (Option<rusqlite::Connection>, Arc<Snapshot>) {
    let loaded = (|| {
        let connection = store::open_existing(&data_dir.join("spread_shift.db"))?;
        let rows = match &connection {
            Some(connection) => store::load_rows(connection)?,
            None => BTreeMap::new(),
        };
        Ok::<_, String>((connection, rows))
    })();
    let (connection, rows, status) = match loaded {
        Ok((connection, rows)) => (connection, rows, Ok(())),
        Err(error) => {
            crate::logger::log(format!("spread shift load failed: {error}"));
            (None, BTreeMap::new(), Err(error))
        }
    };
    (
        connection,
        Arc::new(Snapshot {
            completed_through,
            maintenance_epoch,
            scope_epochs,
            rows,
            status,
        }),
    )
}

fn changed_keys(before: &Snapshot, after: &Snapshot) -> Vec<String> {
    if before.status.is_err() || after.status.is_err() {
        // An unreadable snapshot does not prove deletion of any stored row.
        return Vec::new();
    }
    before
        .rows
        .iter()
        .filter_map(|(key, value)| (after.rows.get(key) != Some(value)).then(|| key.clone()))
        .chain(
            after
                .rows
                .keys()
                .filter(|key| !before.rows.contains_key(*key))
                .cloned(),
        )
        .collect()
}

fn run_worker(
    data_dir: PathBuf,
    shared: Arc<Shared>,
    portal: Arc<MaintenancePortal>,
    startup_wait: Option<u64>,
    observer: Option<ContentIdentityProducer>,
    rx: mpsc::Receiver<Command>,
    startup_pause: StartupPause,
) {
    #[cfg(test)]
    if let Some((entered, resume)) = startup_pause {
        let _ = entered.send(());
        let _ = resume.recv();
    }
    #[cfg(not(test))]
    let _ = startup_pause;
    if let Some(generation) = startup_wait {
        let mut state = portal.state.lock().unwrap();
        // Only the pre-registration external lease blocks bootstrap. A later
        // lease already references this actor and awaits its FIFO Begin ACK;
        // waiting for that later lease would deadlock its requester.
        while state.lease == PortalLease::Leased(generation) {
            state = portal.released.wait(state).unwrap();
        }
    }
    let initial_epochs = Arc::clone(&shared.admission.lock().unwrap().scope_epochs);
    let (mut connection, snapshot) = open_snapshot(&data_dir, 0, 0, initial_epochs);
    let mut ready_commands = {
        let mut admission = shared.admission.lock().unwrap();
        if let Err(error) = &snapshot.status {
            admission.errors.push(error.clone());
        }
        admission.snapshot = Some(Arc::clone(&snapshot));
        if matches!(
            admission.mode,
            AdmissionMode::StartingAfterMaintenance | AdmissionMode::ClosedStartingAfterMaintenance
        ) {
            if !admission.mode.is_closed() {
                admission.mode = AdmissionMode::Running;
            } else {
                admission.mode = AdmissionMode::Closed;
            }
            std::mem::take(&mut admission.deferred_commands)
        } else {
            VecDeque::new()
        }
    };
    drop(snapshot);
    // Lease dependencies run before any commands admitted after the release.
    while let Some(command) = ready_commands.pop_front().or_else(|| rx.recv().ok()) {
        match command {
            Command::Write {
                sequence,
                scope,
                operation,
                mutation,
            } => {
                let mut snapshot = shared.admission.lock().unwrap().snapshot.take().unwrap();
                #[cfg(test)]
                {
                    let pause = shared.write_pause.lock().unwrap().take();
                    if let Some((entered, resume)) = pause {
                        let _ = entered.send(());
                        let _ = resume.recv();
                    }
                }
                let kind = match &mutation {
                    Mutation::Set(_) => ShiftWriteKind::Set,
                    Mutation::Clear => ShiftWriteKind::Clear,
                };
                // COW and all DB/observer work happen outside the UI admission lock.
                let state = Arc::make_mut(&mut snapshot);
                let key = scope.storage_key();
                let result = (|| {
                    state.status.clone()?;
                    match &mutation {
                        Mutation::Set(reference) => {
                            if connection.is_none() {
                                store::initialize_database_at(&data_dir.join("spread_shift.db"))?;
                                connection =
                                    store::open_existing(&data_dir.join("spread_shift.db"))?;
                            }
                            store::set(
                                connection
                                    .as_mut()
                                    .ok_or("spread shift database unavailable")?,
                                &key,
                                reference,
                            )
                        }
                        Mutation::Clear => match connection.as_mut() {
                            Some(connection) => store::clear(connection, &key),
                            None => Ok(false),
                        },
                    }
                })();
                let (changed, status) = match result {
                    Ok(changed) => {
                        match mutation {
                            Mutation::Set(reference) => {
                                // Source kind comes from the accepted relative-reference
                                // domain, not the extension of a folder named e.g. book.zip.
                                let observes_file =
                                    !matches!(reference, SpreadShiftPageRef::RelativePath(_));
                                state.rows.insert(key, reference);
                                if changed
                                    && observes_file
                                    && let Some(observer) = &observer
                                {
                                    observer.record_for_path(
                                        &scope.logical_root,
                                        ContentIdentityTrigger::Edit,
                                    );
                                }
                            }
                            Mutation::Clear => {
                                state.rows.remove(&key);
                            }
                        }
                        (changed, Ok(()))
                    }
                    Err(error) => {
                        crate::logger::log(format!("spread shift write failed: {error}"));
                        state.status = Err(error.clone());
                        (false, Err(error))
                    }
                };
                state.completed_through = sequence;
                let mut admission = shared.admission.lock().unwrap();
                admission.snapshot = Some(snapshot);
                admission.watermarks.completed_through = sequence;
                if changed {
                    admission.changed_scope_keys.push(scope.storage_key());
                }
                admission.results.push_back(ShiftWriteReply {
                    sequence,
                    scope,
                    operation,
                    kind,
                    changed,
                    status,
                });
            }
            Command::Read(request) => {
                let snapshot = shared
                    .admission
                    .lock()
                    .unwrap()
                    .snapshot
                    .as_ref()
                    .unwrap()
                    .clone();
                let tx = request.reply.clone();
                let _ = tx.send(snapshot.read(request));
            }
            Command::Count(request) => {
                let snapshot = shared
                    .admission
                    .lock()
                    .unwrap()
                    .snapshot
                    .as_ref()
                    .unwrap()
                    .clone();
                let _ = request.reply.send(snapshot.count(request.cutoff));
            }
            Command::ClearAll { sequence } => {
                let mut snapshot = shared.admission.lock().unwrap().snapshot.take().unwrap();
                let state = Arc::make_mut(&mut snapshot);
                let result = state
                    .status
                    .clone()
                    .and_then(|()| match connection.as_mut() {
                        Some(connection) => store::clear_all(connection),
                        None => Ok(0),
                    });
                let (removed, status, changed_keys) = match result {
                    Ok(removed) => {
                        let keys = if removed > 0 {
                            state.rows.keys().cloned().collect()
                        } else {
                            Vec::new()
                        };
                        state.rows.clear();
                        (removed, Ok(()), keys)
                    }
                    Err(error) => {
                        crate::logger::log(format!("spread shift clear all failed: {error}"));
                        state.status = Err(error.clone());
                        (0, Err(error), Vec::new())
                    }
                };
                state.completed_through = sequence;
                let epoch = state.maintenance_epoch + 1;
                state.maintenance_epoch = epoch;
                state.scope_epochs = ScopeMaintenanceEpochs::advanced(
                    &state.scope_epochs,
                    epoch,
                    &[],
                    &MaintenanceHints::All,
                );
                let published_epochs = Arc::clone(&state.scope_epochs);
                let mut admission = shared.admission.lock().unwrap();
                admission.snapshot = Some(snapshot);
                let previous_epochs =
                    std::mem::replace(&mut admission.scope_epochs, published_epochs);
                admission.maintenance_epoch = epoch;
                admission.watermarks.completed_through = sequence;
                admission.changed_scope_keys.extend(changed_keys);
                admission.clear_results.push_back(ShiftClearAllReply {
                    sequence,
                    removed,
                    status,
                });
                drop(admission);
                drop(previous_epochs);
            }
            Command::Maintain { sequence, action } => {
                // All book completion operations share the actor's admission order.
                // Page mapping reuses an external primitive only after closing its connection.
                let mut hints = MaintenanceHints::default();
                let result = match action {
                    MaintenanceAction::PagePaths(mappings, outside_scope) => {
                        drop(connection.take());
                        store::migrate_page_paths_with_policy_at(
                            &data_dir,
                            &mappings,
                            outside_scope,
                        )
                        .map(|_| ())
                    }
                    MaintenanceAction::RenameBookRoot {
                        source,
                        target,
                        collision,
                    } => {
                        hints.add_root(source.clone());
                        hints.add_root(target.clone());
                        connection.as_mut().map_or(Ok(()), |connection| {
                            store::rename_book_root_with_collision(
                                connection, &source, &target, collision,
                            )
                            .map(|_| ())
                        })
                    }
                    #[cfg(test)]
                    MaintenanceAction::PurgeBookRoot(root) => {
                        hints.add_root(root.clone());
                        connection.as_mut().map_or(Ok(()), |connection| {
                            store::purge_book_root(connection, &root).map(|_| ())
                        })
                    }
                };
                drop(connection.take());
                let previous = shared.admission.lock().unwrap().snapshot.take().unwrap();
                let epoch = previous.maintenance_epoch;
                let (opened, mut snapshot) = open_snapshot(
                    &data_dir,
                    sequence,
                    epoch + 1,
                    Arc::clone(&previous.scope_epochs),
                );
                connection = opened;
                if let Err(error) = &result {
                    crate::logger::log(format!("spread shift book maintenance failed: {error}"));
                    Arc::make_mut(&mut snapshot).status = Err(error.clone());
                }
                let changed = changed_keys(&previous, &snapshot);
                if previous.status.is_err() || snapshot.status.is_err() {
                    hints = MaintenanceHints::All;
                }
                let published_epochs = ScopeMaintenanceEpochs::advanced(
                    &previous.scope_epochs,
                    epoch + 1,
                    &changed,
                    &hints,
                );
                Arc::make_mut(&mut snapshot).scope_epochs = Arc::clone(&published_epochs);
                let mut admission = shared.admission.lock().unwrap();
                if let Err(error) = &snapshot.status {
                    admission.errors.push(error.clone());
                }
                admission.snapshot = Some(snapshot);
                let previous_epochs =
                    std::mem::replace(&mut admission.scope_epochs, published_epochs);
                admission.watermarks.completed_through = sequence;
                admission.changed_scope_keys.extend(changed);
                admission.maintenance_epoch = epoch + 1;
                drop(admission);
                drop(previous_epochs);
                drop(previous);
            }
            Command::BeginMaintenance(reply) => {
                connection = None;
                // Earlier successful Sets already published Edit to the observer
                // before their terminal result. Connection drop precedes this ACK.
                let _ = reply.send(Ok(()));
            }
            Command::EndMaintenance(mut hints, reply) => {
                let previous = shared.admission.lock().unwrap().snapshot.take().unwrap();
                let (completed, epoch) = (previous.completed_through, previous.maintenance_epoch);
                let (opened, mut snapshot) = open_snapshot(
                    &data_dir,
                    completed,
                    epoch + 1,
                    Arc::clone(&previous.scope_epochs),
                );
                connection = opened;
                let status = snapshot.status.clone();
                let changed = changed_keys(&previous, &snapshot);
                if previous.status.is_err() || snapshot.status.is_err() {
                    hints = MaintenanceHints::All;
                }
                let published_epochs = ScopeMaintenanceEpochs::advanced(
                    &previous.scope_epochs,
                    epoch + 1,
                    &changed,
                    &hints,
                );
                Arc::make_mut(&mut snapshot).scope_epochs = Arc::clone(&published_epochs);
                let mut admission = shared.admission.lock().unwrap();
                if let Err(error) = &status {
                    admission.errors.push(error.clone());
                }
                admission.snapshot = Some(Arc::clone(&snapshot));
                let previous_epochs =
                    std::mem::replace(&mut admission.scope_epochs, published_epochs);
                admission.changed_scope_keys.extend(changed);
                admission.maintenance_epoch = epoch + 1;
                admission.mode = if admission.mode.is_closed() {
                    AdmissionMode::Closed
                } else {
                    AdmissionMode::Running
                };
                // Preserve root-operation/read order. Each read captures the
                // snapshot after its preceding roots, before any later mutation.
                ready_commands.extend(std::mem::take(&mut admission.deferred_commands));
                drop(admission);
                drop(previous_epochs);
                drop(previous);
                let _ = reply.send(status);
            }
            #[cfg(test)]
            Command::Pause(entered, resume) => {
                let _ = entered.send(());
                let _ = resume.recv();
            }
        }
        shared.pending.fetch_sub(1, Ordering::Release);
    }
    connection = None;
    drop(connection);
    let mut admission = shared.admission.lock().unwrap();
    let deferred = std::mem::take(&mut admission.deferred_commands);
    for request in deferred {
        match request {
            Command::Read(request) => send_read_error(
                &admission,
                request,
                "spread shift service exited during maintenance".into(),
            ),
            Command::Count(request) => send_count_error(
                &admission,
                request,
                "spread shift service exited during maintenance".into(),
            ),
            _ => crate::logger::log(
                "spread shift worker exited with unprocessed maintenance dependencies",
            ),
        }
        shared.pending.fetch_sub(1, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::ViewerContextId;
    use std::time::Duration;

    fn operation(sequence: u64) -> ShiftOperation {
        ShiftOperation {
            context_id: ViewerContextId::for_test(1),
            items_generation: 4,
            operation_sequence: sequence,
        }
    }

    fn scope() -> BookScopeKey {
        BookScopeKey::new("C:/books/book.zip", "chapter").unwrap()
    }

    fn anchor(page: u32) -> SpreadShiftPageRef {
        SpreadShiftPageRef::ArchiveEntry(format!("chapter/page{page}.png"))
    }

    fn read(service: &SpreadShiftService, scope: BookScopeKey, cutoff: u64) -> ShiftReadReply {
        service
            .read_after(scope, cutoff)
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
    }

    #[test]
    fn fifo_pending_set_clear_and_later_sibling_do_not_replace_read() {
        let temp = tempfile::tempdir().unwrap();
        let (service, owner) = SpreadShiftService::spawn_at(temp.path().into(), None).unwrap();
        assert_eq!(read(&service, scope(), 0).row, None);
        let paused = service.pause_for_test();
        let first = service.set_shift(scope(), anchor(2), operation(1)).unwrap();
        assert_eq!(
            service.watermarks(),
            ShiftWatermarks {
                admitted: first,
                completed_through: 0
            }
        );
        let pending = service.read_after(scope(), first);
        assert!(matches!(pending.try_recv(), Err(mpsc::TryRecvError::Empty)));
        let cleared = service.clear_shift(scope(), operation(2)).unwrap();
        let clear_read = service.read_after(scope(), cleared);
        let later = service.set_shift(scope(), anchor(8), operation(3)).unwrap();
        drop(service.clone()); // Front handle drop never joins the paused writer.
        paused.send(()).unwrap();
        let first_read = pending.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(first_read.row, Some(anchor(2)));
        assert_eq!(first_read.completed_through, first);
        assert_eq!(first_read.status, Ok(()));
        let cleared_read = clear_read.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(cleared_read.row, None);
        assert_eq!(cleared_read.completed_through, cleared);
        assert_eq!(read(&service, scope(), later).row, Some(anchor(8)));
        assert!(service.is_busy()); // Completed results still belong to their operations.
        let replies = service.drain_results();
        assert_eq!(
            replies
                .iter()
                .map(|reply| reply.sequence)
                .collect::<Vec<_>>(),
            vec![first, cleared, later]
        );
        assert!(
            replies
                .iter()
                .all(|reply| reply.changed && reply.status.is_ok())
        );
        assert_eq!(replies[2].operation, operation(3));
        assert_eq!(
            replies.iter().map(|reply| reply.kind).collect::<Vec<_>>(),
            vec![
                ShiftWriteKind::Set,
                ShiftWriteKind::Clear,
                ShiftWriteKind::Set
            ]
        );
        owner.shutdown_and_join();
    }

    #[test]
    fn warm_reads_and_noop_clear_do_not_create_database() {
        let temp = tempfile::tempdir().unwrap();
        let (service, owner) = SpreadShiftService::spawn_at(temp.path().into(), None).unwrap();
        assert_eq!(read(&service, scope(), 0).status, Ok(()));
        assert!(!temp.path().join("spread_shift.db").exists());
        let clear = service.clear_shift(scope(), operation(1)).unwrap();
        assert_eq!(read(&service, scope(), clear).row, None);
        let reply = service.drain_results().pop().unwrap();
        assert!(!reply.changed);
        assert_eq!(reply.kind, ShiftWriteKind::Clear);
        assert!(!temp.path().join("spread_shift.db").exists());
        assert!(service.is_ready());
        owner.shutdown_and_join();
    }

    #[test]
    fn relative_data_directory_alias_uses_one_portal_and_captured_worker_database() {
        let target = std::env::current_dir().unwrap().join("target");
        std::fs::create_dir_all(&target).unwrap();
        let temp = tempfile::Builder::new()
            .prefix("relative-shift-")
            .tempdir_in(&target)
            .unwrap();
        let relative = Path::new("target").join(temp.path().file_name().unwrap());
        let absolute_portal = portal_at(temp.path()).unwrap();
        let relative_portal = portal_at(&relative).unwrap();
        assert!(Arc::ptr_eq(&absolute_portal, &relative_portal));
        let (service, owner) = SpreadShiftService::spawn_at(relative, None).unwrap();
        assert!(read(&service, scope(), 0).status.is_ok());
        assert!(SpreadShiftService::spawn_at(temp.path().into(), None).is_err());
        let saved = service.set_shift(scope(), anchor(3), operation(1)).unwrap();
        assert_eq!(read(&service, scope(), saved).row, Some(anchor(3)));
        let lease = maintenance_at(temp.path()).unwrap();
        assert!(!service.is_ready());
        let count = service.count_after(saved);
        assert!(matches!(count.try_recv(), Err(mpsc::TryRecvError::Empty)));
        drop(lease);
        assert_eq!(
            count.recv_timeout(Duration::from_secs(10)).unwrap().count,
            1
        );
        owner.shutdown_and_join();
        let connection = store::open_existing(&temp.path().join("spread_shift.db"))
            .unwrap()
            .unwrap();
        assert_eq!(
            store::load_rows(&connection).unwrap()[&scope().storage_key()],
            anchor(3)
        );
    }

    #[test]
    fn process_owner_closes_admission_and_drains_normal_exit() {
        let temp = tempfile::tempdir().unwrap();
        let (service, owner) = SpreadShiftService::spawn_at(temp.path().into(), None).unwrap();
        let paused = service.pause_for_test();
        service.set_shift(scope(), anchor(1), operation(1)).unwrap();
        service.clear_shift(scope(), operation(2)).unwrap();
        let final_sequence = service.set_shift(scope(), anchor(9), operation(3)).unwrap();
        service.close_admission();
        assert!(
            service
                .set_shift(scope(), anchor(10), operation(4))
                .is_err()
        );
        paused.send(()).unwrap();
        let replies = owner.shutdown_and_join();
        assert_eq!(replies.len(), 3);
        assert_eq!(replies.last().unwrap().sequence, final_sequence);
        let connection = store::open_existing(&temp.path().join("spread_shift.db"))
            .unwrap()
            .unwrap();
        assert_eq!(
            store::load_rows(&connection).unwrap()[&scope().storage_key()],
            anchor(9)
        );
        // Old frontend handles remain harmless after the process owner retired.
        assert!(read(&service, scope(), final_sequence).status.is_err());
    }

    #[test]
    fn maintenance_closes_writer_and_defers_reads_until_refreshed_epoch() {
        let temp = tempfile::tempdir().unwrap();
        let (service, owner) = SpreadShiftService::spawn_at(temp.path().into(), None).unwrap();
        let saved = service.set_shift(scope(), anchor(1), operation(1)).unwrap();
        assert_eq!(read(&service, scope(), saved).row, Some(anchor(1)));
        service.drain_results();
        service.drain_changed_scope_keys();
        let lease = maintenance_at(temp.path()).unwrap();
        assert!(!service.is_ready());
        let deferred = service.read_after(scope(), saved);
        let count = service.count_after(saved);
        assert!(matches!(
            deferred.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        let mut connection = store::open_existing(&temp.path().join("spread_shift.db"))
            .unwrap()
            .unwrap();
        store::set(&mut connection, &scope().storage_key(), &anchor(6)).unwrap();
        drop(connection);
        drop(lease);
        let restored = deferred.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(restored.row, Some(anchor(6)));
        assert_eq!(restored.maintenance_epoch, 1);
        assert_eq!(restored.completed_through, saved);
        let counted = count.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(counted.count, 1);
        assert_eq!(counted.maintenance_epoch, 1);
        assert_eq!(
            service.drain_changed_scope_keys(),
            vec![scope().storage_key()]
        );
        assert!(service.is_ready());
        assert_eq!(read(&service, scope(), saved).maintenance_epoch, 1);
        owner.shutdown_and_join();
    }

    #[test]
    fn real_lease_preserves_set_clear_root_read_count_fifo() {
        let temp = tempfile::tempdir().unwrap();
        let (service, owner) = SpreadShiftService::spawn_at(temp.path().into(), None).unwrap();
        let saved = service.set_shift(scope(), anchor(1), operation(1)).unwrap();
        assert_eq!(read(&service, scope(), saved).row, Some(anchor(1)));
        service.drain_results();
        let lease = maintenance_at(temp.path()).unwrap();
        let before = service.read_after(scope(), saved);
        let set = service.set_shift(scope(), anchor(5), operation(2)).unwrap();
        let after_set = service.read_after(scope(), set);
        let set_count = service.count_after(set);
        service
            .rename_book_root(
                Path::new("C:/books/book.zip"),
                Path::new("C:/books/new.zip"),
            )
            .unwrap();
        let renamed = BookScopeKey::new("C:/books/new.zip", "chapter").unwrap();
        let after_rename = service.read_after(renamed.clone(), set + 1);
        let clear = service.clear_shift(renamed.clone(), operation(3)).unwrap();
        let after_clear = service.read_after(renamed.clone(), clear);
        let clear_count = service.count_after(clear);
        let final_set = service
            .set_shift(renamed.clone(), anchor(9), operation(4))
            .unwrap();
        let after_final_set = service.read_after(renamed.clone(), final_set);
        service
            .purge_book_root(Path::new("C:/books/new.zip"))
            .unwrap();
        let final_cutoff = service.watermarks().admitted;
        let after_purge = service.read_after(renamed, final_cutoff);
        let purge_count = service.count_after(final_cutoff);
        assert_eq!(service.watermarks().completed_through, saved);
        for receiver in [
            &before,
            &after_set,
            &after_rename,
            &after_clear,
            &after_final_set,
            &after_purge,
        ] {
            assert!(matches!(
                receiver.try_recv(),
                Err(mpsc::TryRecvError::Empty)
            ));
        }
        drop(lease);
        for (receiver, row, cutoff) in [
            (before, Some(anchor(1)), saved),
            (after_set, Some(anchor(5)), set),
            (after_rename, Some(anchor(5)), set + 1),
            (after_clear, None, clear),
            (after_final_set, Some(anchor(9)), final_set),
            (after_purge, None, final_cutoff),
        ] {
            let reply = receiver.recv_timeout(Duration::from_secs(10)).unwrap();
            assert_eq!(reply.row, row);
            assert_eq!(reply.completed_through, cutoff);
            assert_eq!(reply.status, Ok(()));
        }
        for (receiver, count, cutoff) in [
            (set_count, 1, set),
            (clear_count, 0, clear),
            (purge_count, 0, final_cutoff),
        ] {
            let reply = receiver.recv_timeout(Duration::from_secs(10)).unwrap();
            assert_eq!(reply.count, count);
            assert_eq!(reply.completed_through, cutoff);
            assert_eq!(reply.status, Ok(()));
        }
        let replies = service.drain_results();
        assert_eq!(
            replies
                .iter()
                .map(|reply| (reply.sequence, reply.kind))
                .collect::<Vec<_>>(),
            vec![
                (set, ShiftWriteKind::Set),
                (clear, ShiftWriteKind::Clear),
                (final_set, ShiftWriteKind::Set)
            ]
        );
        assert!(
            replies
                .iter()
                .all(|reply| reply.changed && reply.status.is_ok())
        );
        owner.shutdown_and_join();
        assert!(!service.is_busy());
    }

    #[test]
    fn restore_epoch_stays_published_while_other_book_write_owns_snapshot() {
        use super::super::{RestoreReadDependencies, RestoreReceipt};
        let temp = tempfile::tempdir().unwrap();
        let (service, owner) = SpreadShiftService::spawn_at(temp.path().into(), None).unwrap();
        let saved = service.set_shift(scope(), anchor(1), operation(1)).unwrap();
        read(&service, scope(), saved);
        drop(maintenance_at(temp.path()).unwrap());
        assert_eq!(service.maintenance_epoch(), 1);
        let receipt = RestoreReceipt::capture(
            8,
            ViewerContextId::for_test(2),
            scope(),
            4,
            5,
            &service,
            None,
        );
        let mut reads = RestoreReadDependencies::admit(receipt.clone(), Some(&service), None, None);
        let (entered, resume) = service.pause_next_write_snapshot_for_test();
        let other = BookScopeKey::new("C:/books/other.zip", "").unwrap();
        let other_set = service
            .set_shift(other.clone(), anchor(9), operation(2))
            .unwrap();
        entered.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(service.shared.admission.lock().unwrap().snapshot.is_none());
        let epoch = service.maintenance_epoch_for(&scope());
        assert_eq!(epoch, 0);
        let complete = reads.try_complete(&receipt, epoch).unwrap().unwrap();
        let super::super::CompletedShiftRead::Captured(shift) = complete.shift else {
            panic!("unaffected shift read was not retained");
        };
        assert_eq!(shift.row, Some(anchor(1)));
        // Invalid requests also report the published epoch while no snapshot is present.
        assert_eq!(
            read(&service, scope(), other_set + 1).maintenance_epoch,
            epoch
        );
        let count_error = service
            .count_after(other_set + 1)
            .recv_timeout(Duration::from_secs(10))
            .unwrap();
        assert_eq!(count_error.maintenance_epoch, service.maintenance_epoch());
        assert!(count_error.status.is_err());
        resume.send(()).unwrap();
        assert_eq!(read(&service, other, other_set).maintenance_epoch, epoch);
        owner.shutdown_and_join();
    }

    #[test]
    fn scoped_epochs_match_only_separator_drive_and_virtual_families() {
        let mut epochs = ScopeMaintenanceEpochs::default();
        epochs.families.insert("c:/books/a".into(), 2);
        epochs.families.insert("d:/".into(), 4);
        epochs.exact.insert("c:/books/exact.zip/chapter".into(), 3);
        for key in ["c:/books/a", "c:/books/a/chapter", "c:/books/a::page_1"] {
            assert_eq!(epochs.for_key(key), 2, "{key}");
        }
        for key in ["c:/books/ab", "c:/books/a.zip", "e:/books/a"] {
            assert_eq!(epochs.for_key(key), 0, "{key}");
        }
        assert_eq!(epochs.for_key("d:/"), 4);
        assert_eq!(epochs.for_key("d:/books/a"), 4);
        assert_eq!(epochs.for_key("c:/books/exact.zip/chapter"), 3);
        assert_eq!(epochs.for_key("c:/books/exact.zip/chapter/sub"), 0);
        epochs.advance(5, &[], &MaintenanceHints::All);
        assert_eq!(epochs.for_key("c:/books/a"), 5);
        assert_eq!(epochs.for_key("e:/unrelated"), 5);
    }

    #[test]
    fn read_only_lease_keeps_original_read_stamp_and_row() {
        let temp = tempfile::tempdir().unwrap();
        let (service, owner) = SpreadShiftService::spawn_at(temp.path().into(), None).unwrap();
        let saved = service.set_shift(scope(), anchor(1), operation(1)).unwrap();
        let original = read(&service, scope(), saved);
        service.drain_changed_scope_keys();
        drop(maintenance_at(temp.path()).unwrap());
        let after = read(&service, scope(), saved);
        assert_eq!(service.maintenance_epoch(), 1);
        assert_eq!(after.maintenance_epoch, original.maintenance_epoch);
        assert_eq!(
            service.maintenance_epoch_for(&scope()),
            original.maintenance_epoch
        );
        assert_eq!(after.row, original.row);
        assert!(service.drain_changed_scope_keys().is_empty());
        owner.shutdown_and_join();
    }

    #[test]
    fn unrelated_root_rename_retains_read_but_stamps_absent_old_new_families() {
        let temp = tempfile::tempdir().unwrap();
        let (service, owner) = SpreadShiftService::spawn_at(temp.path().into(), None).unwrap();
        let saved = service.set_shift(scope(), anchor(1), operation(1)).unwrap();
        let original = read(&service, scope(), saved);
        let old = BookScopeKey::folder("C:/books/old").unwrap();
        let new = BookScopeKey::folder("C:/books/new").unwrap();
        let old_chapter = BookScopeKey::new(&old.logical_root, "chapter").unwrap();
        let new_chapter = BookScopeKey::new(&new.logical_root, "chapter").unwrap();
        let absent_old = read(&service, old_chapter.clone(), saved);
        let absent_new = read(&service, new_chapter.clone(), saved);
        service
            .rename_book_root(&old.logical_root, &new.logical_root)
            .unwrap();
        let cutoff = service.watermarks().admitted;
        read(&service, scope(), cutoff);
        assert_eq!(
            service.maintenance_epoch_for(&scope()),
            original.maintenance_epoch
        );
        assert_eq!(service.maintenance_epoch_for(&old), 1);
        assert_eq!(service.maintenance_epoch_for(&new), 1);
        assert_ne!(
            service.maintenance_epoch_for(&old_chapter),
            absent_old.maintenance_epoch
        );
        assert_ne!(
            service.maintenance_epoch_for(&new_chapter),
            absent_new.maintenance_epoch
        );
        assert_eq!(read(&service, old_chapter, cutoff).row, None);
        assert_eq!(read(&service, new_chapter, cutoff).row, None);
        owner.shutdown_and_join();
    }

    #[test]
    fn root_rename_source_priority_is_carried_through_the_fifo_request() {
        let temp = tempfile::tempdir().unwrap();
        let (service, owner) = SpreadShiftService::spawn_at(temp.path().into(), None).unwrap();
        let source = scope();
        // scope() owns chapter within book.zip: a root rename retains that
        // scope suffix, so the actual collision is destination.zip/chapter.
        let destination = BookScopeKey::new("C:/books/destination.zip", "chapter").unwrap();
        service
            .set_shift(source.clone(), anchor(1), operation(1))
            .unwrap();
        let saved = service
            .set_shift(destination.clone(), anchor(8), operation(2))
            .unwrap();
        assert_eq!(read(&service, source.clone(), saved).row, Some(anchor(1)));
        assert_eq!(
            read(&service, destination.clone(), saved).row,
            Some(anchor(8))
        );
        service
            .rename_book_root_with_collision(
                &source.logical_root,
                &destination.logical_root,
                crate::rename_key_migration::PathMigrationCollision::SourceWins,
            )
            .unwrap();
        assert_eq!(
            read(&service, destination.clone(), service.watermarks().admitted).row,
            Some(anchor(1))
        );
        service
            .rename_book_root_with_collision(
                &source.logical_root,
                &destination.logical_root,
                crate::rename_key_migration::PathMigrationCollision::SourceWins,
            )
            .unwrap();
        assert_eq!(
            read(&service, destination, service.watermarks().admitted).row,
            None
        );
        owner.shutdown_and_join();
    }

    #[test]
    fn root_rename_stamps_unchanged_destination_and_preserves_original_reply() {
        let temp = tempfile::tempdir().unwrap();
        let (service, owner) = SpreadShiftService::spawn_at(temp.path().into(), None).unwrap();
        let destination = BookScopeKey::folder("C:/books/destination").unwrap();
        service.set_shift(scope(), anchor(1), operation(1)).unwrap();
        let saved = service
            .set_shift(destination.clone(), anchor(8), operation(2))
            .unwrap();
        let original = read(&service, destination.clone(), saved);
        service
            .rename_book_root(&scope().logical_root, &destination.logical_root)
            .unwrap();
        let after = read(&service, destination.clone(), service.watermarks().admitted);
        assert_eq!(after.row, original.row);
        assert_eq!(original.maintenance_epoch, 0);
        assert_eq!(after.maintenance_epoch, 1);
        assert_eq!(service.maintenance_epoch_for(&destination), 1);
        owner.shutdown_and_join();
    }

    #[test]
    fn lease_root_hints_cover_absent_scopes_and_unknown_failure_is_global() {
        let temp = tempfile::tempdir().unwrap();
        let (service, owner) = SpreadShiftService::spawn_at(temp.path().into(), None).unwrap();
        let root = BookScopeKey::folder("C:/books/absent").unwrap();
        let original = read(&service, root.clone(), 0);
        let sibling = read(&service, scope(), 0);
        let lease = maintenance_at(temp.path()).unwrap();
        lease.invalidate_root_family(Path::new("C:/books/absent/"));
        drop(lease);
        assert_ne!(
            service.maintenance_epoch_for(&root),
            original.maintenance_epoch
        );
        assert_eq!(
            service.maintenance_epoch_for(&scope()),
            sibling.maintenance_epoch
        );
        assert!(service.drain_changed_scope_keys().is_empty());
        let lease = maintenance_at(temp.path()).unwrap();
        lease.invalidate_unknown_failure();
        drop(lease);
        assert_eq!(service.maintenance_epoch_for(&scope()), 2);
        assert_eq!(service.maintenance_epoch_for(&root), 2);
        owner.shutdown_and_join();
    }

    #[test]
    fn ordinary_writes_preserve_scope_stamps_but_clear_all_invalidates_globally() {
        let temp = tempfile::tempdir().unwrap();
        let (service, owner) = SpreadShiftService::spawn_at(temp.path().into(), None).unwrap();
        let saved = service.set_shift(scope(), anchor(1), operation(1)).unwrap();
        let original = read(&service, scope(), saved);
        let saved = service.set_shift(scope(), anchor(2), operation(2)).unwrap();
        assert_eq!(
            read(&service, scope(), saved).maintenance_epoch,
            original.maintenance_epoch
        );
        let cleared = service.clear_shift(scope(), operation(3)).unwrap();
        assert_eq!(
            read(&service, scope(), cleared).maintenance_epoch,
            original.maintenance_epoch
        );
        let all = service.clear_all().unwrap();
        assert_eq!(read(&service, scope(), all).maintenance_epoch, 1);
        let unrelated = BookScopeKey::folder("D:/unrelated").unwrap();
        assert_eq!(service.maintenance_epoch_for(&unrelated), 1);
        owner.shutdown_and_join();
    }

    #[test]
    fn purge_invalidates_only_deleted_root_family_including_absent_chapters() {
        let temp = tempfile::tempdir().unwrap();
        let (service, owner) = SpreadShiftService::spawn_at(temp.path().into(), None).unwrap();
        let root = BookScopeKey::folder("C:/books/deleted").unwrap();
        let chapter = BookScopeKey::new(&root.logical_root, "chapter").unwrap();
        let saved = service
            .set_shift(root.clone(), anchor(1), operation(1))
            .unwrap();
        let absent = read(&service, chapter.clone(), saved);
        let parent = BookScopeKey::folder("C:/books").unwrap();
        let parent_read = read(&service, parent.clone(), saved);
        service.purge_book_root(&root.logical_root).unwrap();
        let deleted = read(&service, root.clone(), service.watermarks().admitted);
        assert_eq!(deleted.row, None);
        assert_eq!(deleted.maintenance_epoch, 1);
        assert_ne!(
            service.maintenance_epoch_for(&chapter),
            absent.maintenance_epoch
        );
        assert_eq!(
            service.maintenance_epoch_for(&parent),
            parent_read.maintenance_epoch
        );
        assert_eq!(service.maintenance_epoch_for(&scope()), 0);
        owner.shutdown_and_join();
    }

    #[test]
    fn external_row_delta_stamps_only_changed_scope() {
        let temp = tempfile::tempdir().unwrap();
        let (service, owner) = SpreadShiftService::spawn_at(temp.path().into(), None).unwrap();
        let saved = service.set_shift(scope(), anchor(1), operation(1)).unwrap();
        let original = read(&service, scope(), saved);
        let imported = BookScopeKey::new("C:/books/imported.zip", "chapter").unwrap();
        let absent = read(&service, imported.clone(), saved);
        let lease = maintenance_at(temp.path()).unwrap();
        let mut connection = store::open_existing(&temp.path().join("spread_shift.db"))
            .unwrap()
            .unwrap();
        store::set(&mut connection, &imported.storage_key(), &anchor(8)).unwrap();
        drop(connection);
        drop(lease);
        assert_eq!(
            service.maintenance_epoch_for(&scope()),
            original.maintenance_epoch
        );
        assert_ne!(
            service.maintenance_epoch_for(&imported),
            absent.maintenance_epoch
        );
        assert_eq!(read(&service, imported, saved).row, Some(anchor(8)));
        owner.shutdown_and_join();
    }

    #[test]
    fn lease_dependencies_preserve_root_read_count_fifo_and_completion_proofs() {
        let temp = tempfile::tempdir().unwrap();
        let (service, owner) = SpreadShiftService::spawn_at(temp.path().into(), None).unwrap();
        let saved = service.set_shift(scope(), anchor(1), operation(1)).unwrap();
        assert_eq!(read(&service, scope(), saved).row, Some(anchor(1)));
        let retained = service
            .shared
            .admission
            .lock()
            .unwrap()
            .snapshot
            .clone()
            .unwrap();
        let lease = maintenance_at(temp.path()).unwrap();
        let before = service.read_after(scope(), saved);
        service
            .rename_book_root(
                Path::new("C:/books/book.zip"),
                Path::new("C:/books/new.zip"),
            )
            .unwrap();
        let renamed = BookScopeKey::new("C:/books/new.zip", "chapter").unwrap();
        let after_rename = service.read_after(renamed.clone(), saved + 1);
        let rename_count = service.count_after(saved + 1);
        service
            .purge_book_root(Path::new("C:/books/new.zip"))
            .unwrap();
        let after_delete = service.read_after(renamed.clone(), saved + 2);
        let delete_count = service.count_after(saved + 2);
        assert_eq!(service.watermarks().admitted, saved + 2);
        assert_eq!(service.watermarks().completed_through, saved);
        assert!(retained.completed_through < saved + 1);
        for receiver in [&before, &after_rename, &after_delete] {
            assert!(matches!(
                receiver.try_recv(),
                Err(mpsc::TryRecvError::Empty)
            ));
        }
        drop(lease);
        let before = before.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(before.row, Some(anchor(1)));
        assert_eq!(before.completed_through, saved);
        let renamed_reply = after_rename.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(renamed_reply.row, Some(anchor(1)));
        assert_eq!(renamed_reply.completed_through, saved + 1);
        let counted = rename_count.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(counted.count, 1);
        assert_eq!(counted.completed_through, saved + 1);
        let deleted = after_delete.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(deleted.row, None);
        assert_eq!(deleted.completed_through, saved + 2);
        assert!(deleted.status.is_ok());
        let counted = delete_count.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(counted.count, 0);
        assert_eq!(counted.completed_through, saved + 2);
        assert_eq!(read(&service, scope(), saved + 2).row, None);
        owner.shutdown_and_join();
        assert!(!service.is_busy());
    }

    #[test]
    fn normal_exit_during_real_lease_drains_accepted_root_and_read() {
        let temp = tempfile::tempdir().unwrap();
        let (service, owner) = SpreadShiftService::spawn_at(temp.path().into(), None).unwrap();
        let saved = service.set_shift(scope(), anchor(1), operation(1)).unwrap();
        read(&service, scope(), saved);
        service.drain_results();
        let lease = maintenance_at(temp.path()).unwrap();
        let set = service.set_shift(scope(), anchor(6), operation(2)).unwrap();
        let clear = service.clear_shift(scope(), operation(3)).unwrap();
        let final_set = service.set_shift(scope(), anchor(8), operation(4)).unwrap();
        service
            .purge_book_root(Path::new("C:/books/book.zip"))
            .unwrap();
        let cutoff = service.watermarks().admitted;
        let pending = service.read_after(scope(), cutoff);
        service.close_admission();
        assert!(service.set_shift(scope(), anchor(9), operation(5)).is_err());
        assert!(service.clear_shift(scope(), operation(6)).is_err());
        assert!(
            service
                .purge_book_root(Path::new("C:/books/book.zip"))
                .is_err()
        );
        let (done_tx, done_rx) = mpsc::channel();
        let exit = std::thread::spawn(move || {
            done_tx.send(owner.shutdown_and_join()).unwrap();
        });
        {
            let mut admission = service.shared.admission.lock().unwrap();
            while admission.tx.is_some() {
                admission = service.shared.phase_changed.wait(admission).unwrap();
            }
        }
        drop(lease);
        let deleted = pending.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(deleted.row, None);
        assert_eq!(deleted.completed_through, cutoff);
        assert!(deleted.status.is_ok());
        let replies = done_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(
            replies
                .iter()
                .map(|reply| (reply.sequence, reply.kind))
                .collect::<Vec<_>>(),
            vec![
                (set, ShiftWriteKind::Set),
                (clear, ShiftWriteKind::Clear),
                (final_set, ShiftWriteKind::Set)
            ]
        );
        assert!(
            replies
                .iter()
                .all(|reply| reply.changed && reply.status.is_ok())
        );
        exit.join().unwrap();
        let (reopened, owner) = SpreadShiftService::spawn_at(temp.path().into(), None).unwrap();
        assert_eq!(read(&reopened, scope(), 0).row, None);
        owner.shutdown_and_join();
    }

    #[test]
    fn startup_lease_accepts_set_clear_and_retains_typed_failed_results() {
        let temp = tempfile::tempdir().unwrap();
        let lease = maintenance_at(temp.path()).unwrap();
        let (service, owner) = SpreadShiftService::spawn_at(temp.path().into(), None).unwrap();
        let set = service.set_shift(scope(), anchor(1), operation(1)).unwrap();
        let after_set = service.read_after(scope(), set);
        let clear = service.clear_shift(scope(), operation(2)).unwrap();
        let after_clear = service.read_after(scope(), clear);
        assert_eq!(service.watermarks().admitted, clear);
        assert_eq!(service.watermarks().completed_through, 0);
        drop(lease);
        assert_eq!(
            after_set.recv_timeout(Duration::from_secs(10)).unwrap().row,
            Some(anchor(1))
        );
        assert_eq!(
            after_clear
                .recv_timeout(Duration::from_secs(10))
                .unwrap()
                .row,
            None
        );
        let replies = service.drain_results();
        assert_eq!(
            replies.iter().map(|reply| reply.kind).collect::<Vec<_>>(),
            vec![ShiftWriteKind::Set, ShiftWriteKind::Clear]
        );
        assert!(replies.iter().all(|reply| reply.status.is_ok()));

        // Both kinds remain available for notification even if the maintenance
        // reload finds an unreadable original after the writes were admitted.
        let lease = maintenance_at(temp.path()).unwrap();
        let set = service.set_shift(scope(), anchor(3), operation(3)).unwrap();
        let clear = service.clear_shift(scope(), operation(4)).unwrap();
        let original = b"invalid sqlite original";
        std::fs::write(temp.path().join("spread_shift.db"), original).unwrap();
        drop(lease);
        assert!(read(&service, scope(), clear).status.is_err());
        let replies = service.drain_results();
        assert_eq!(
            replies
                .iter()
                .map(|reply| (reply.sequence, reply.kind))
                .collect::<Vec<_>>(),
            vec![(set, ShiftWriteKind::Set), (clear, ShiftWriteKind::Clear)]
        );
        assert!(
            replies
                .iter()
                .all(|reply| !reply.changed && reply.status.is_err())
        );
        assert_eq!(
            std::fs::read(temp.path().join("spread_shift.db")).unwrap(),
            original
        );
        owner.shutdown_and_join();
    }

    #[test]
    fn root_dependency_at_bootstrap_survives_closed_admission() {
        let temp = tempfile::tempdir().unwrap();
        let lease = maintenance_at(temp.path()).unwrap();
        store::initialize_database_at(&temp.path().join("spread_shift.db")).unwrap();
        let mut connection = store::open_existing(&temp.path().join("spread_shift.db"))
            .unwrap()
            .unwrap();
        store::set(&mut connection, &scope().storage_key(), &anchor(1)).unwrap();
        drop(connection);
        let (service, owner) = SpreadShiftService::spawn_at(temp.path().into(), None).unwrap();
        service
            .rename_book_root(
                Path::new("C:/books/book.zip"),
                Path::new("C:/books/new.zip"),
            )
            .unwrap();
        let renamed = BookScopeKey::new("C:/books/new.zip", "chapter").unwrap();
        let pending = service.read_after(renamed.clone(), 1);
        service.close_admission();
        drop(lease);
        let reply = pending.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(reply.row, Some(anchor(1)));
        assert_eq!(reply.completed_through, 1);
        assert!(reply.status.is_ok());
        owner.shutdown_and_join();
        let (reopened, owner) = SpreadShiftService::spawn_at(temp.path().into(), None).unwrap();
        assert_eq!(read(&reopened, renamed, 0).row, Some(anchor(1)));
        assert_eq!(read(&reopened, scope(), 0).row, None);
        owner.shutdown_and_join();
    }

    #[test]
    fn portal_serializes_maintenance_without_a_running_service() {
        let temp = tempfile::tempdir().unwrap();
        let first = maintenance_at(temp.path()).unwrap();
        let data_dir = temp.path().to_path_buf();
        let (started_tx, started_rx) = mpsc::channel();
        let (acquired_tx, acquired_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            let second = maintenance_at(&data_dir).unwrap();
            acquired_tx.send(()).unwrap();
            release_rx.recv().unwrap();
            drop(second);
        });
        started_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(matches!(
            acquired_rx.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        drop(first);
        acquired_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        release_tx.send(()).unwrap();
        worker.join().unwrap();
        assert!(Arc::ptr_eq(
            &portal_at(temp.path()).unwrap(),
            &portal_at(&temp.path().join(".")).unwrap()
        ));
    }

    #[test]
    fn service_starting_during_external_lease_waits_on_worker_only() {
        let temp = tempfile::tempdir().unwrap();
        let lease = maintenance_at(temp.path()).unwrap();
        let (service, owner) = SpreadShiftService::spawn_at(temp.path().into(), None).unwrap();
        let deferred = service.read_after(scope(), 0);
        assert!(matches!(
            deferred.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        assert!(!service.is_ready());
        store::initialize_database_at(&temp.path().join("spread_shift.db")).unwrap();
        let mut connection = store::open_existing(&temp.path().join("spread_shift.db"))
            .unwrap()
            .unwrap();
        store::set(&mut connection, &scope().storage_key(), &anchor(3)).unwrap();
        drop(connection);
        drop(lease);
        assert_eq!(
            deferred.recv_timeout(Duration::from_secs(10)).unwrap().row,
            Some(anchor(3))
        );
        assert!(service.is_ready());
        owner.shutdown_and_join();
    }

    #[test]
    fn second_lease_before_bootstrap_wake_does_not_deadlock_or_resume_admission() {
        let temp = tempfile::tempdir().unwrap();
        let first_lease = maintenance_at(temp.path()).unwrap();
        let (entered_tx, entered_rx) = mpsc::channel();
        let (resume_tx, resume_rx) = mpsc::channel();
        let (service, owner) = SpreadShiftService::spawn_inner(
            temp.path().into(),
            None,
            Some((entered_tx, resume_rx)),
        )
        .unwrap();
        entered_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        let deferred = service.read_after(scope(), 0);
        drop(first_lease);
        let data_dir = temp.path().to_path_buf();
        let (acquired_tx, acquired_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let second_worker = std::thread::spawn(move || {
            let lease = maintenance_at(&data_dir).unwrap();
            acquired_tx.send(()).unwrap();
            store::initialize_database_at(&data_dir.join("spread_shift.db")).unwrap();
            let mut connection = store::open_existing(&data_dir.join("spread_shift.db"))
                .unwrap()
                .unwrap();
            store::set(&mut connection, &scope().storage_key(), &anchor(12)).unwrap();
            drop(connection);
            release_rx.recv().unwrap();
            drop(lease);
        });
        {
            let mut admission = service.shared.admission.lock().unwrap();
            while admission.mode != AdmissionMode::Maintenance {
                admission = service.shared.phase_changed.wait(admission).unwrap();
            }
        }
        // The second lease's Begin is in the actor FIFO before bootstrap wakes.
        resume_tx.send(()).unwrap();
        acquired_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(!service.is_ready());
        assert!(matches!(
            deferred.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        release_tx.send(()).unwrap();
        second_worker.join().unwrap();
        let reply = deferred.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(reply.row, Some(anchor(12)));
        assert_eq!(reply.maintenance_epoch, 1);
        owner.shutdown_and_join();
    }

    #[test]
    fn count_and_clear_all_share_mutation_cutoff_and_report_exact_changes() {
        let temp = tempfile::tempdir().unwrap();
        let (service, owner) = SpreadShiftService::spawn_at(temp.path().into(), None).unwrap();
        let other = BookScopeKey::new("C:/books/other.zip", "").unwrap();
        service.set_shift(scope(), anchor(1), operation(1)).unwrap();
        let saved = service
            .set_shift(other.clone(), anchor(2), operation(2))
            .unwrap();
        assert_eq!(
            service
                .count_after(saved)
                .recv_timeout(Duration::from_secs(10))
                .unwrap()
                .count,
            2
        );
        service.drain_results();
        assert_eq!(service.drain_changed_scope_keys().len(), 2);
        let paused = service.pause_for_test();
        let cleared = service.clear_all().unwrap();
        let counted = service.count_after(cleared);
        let restored = service.read_after(scope(), cleared);
        assert!(matches!(counted.try_recv(), Err(mpsc::TryRecvError::Empty)));
        assert!(matches!(
            restored.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        paused.send(()).unwrap();
        let count = counted.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(count.count, 0);
        assert_eq!(count.completed_through, cleared);
        assert_eq!(count.status, Ok(()));
        assert_eq!(
            restored.recv_timeout(Duration::from_secs(10)).unwrap().row,
            None
        );
        let clear = service.drain_clear_results();
        assert_eq!(clear.len(), 1);
        assert_eq!(clear[0].sequence, cleared);
        assert_eq!(clear[0].removed, 2);
        assert_eq!(clear[0].status, Ok(()));
        assert_eq!(
            service.drain_changed_scope_keys(),
            vec![scope().storage_key(), other.storage_key()]
        );
        let noop = service.clear_all().unwrap();
        service
            .count_after(noop)
            .recv_timeout(Duration::from_secs(10))
            .unwrap();
        assert_eq!(service.drain_clear_results()[0].removed, 0);
        assert!(service.drain_changed_scope_keys().is_empty());
        owner.shutdown_and_join();
    }

    #[test]
    fn unreadable_original_is_terminal_not_successful_absence_or_recreated() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("spread_shift.db");
        let original = b"invalid sqlite original";
        std::fs::write(&path, original).unwrap();
        let (service, owner) = SpreadShiftService::spawn_at(temp.path().into(), None).unwrap();
        let reply = read(&service, scope(), 0);
        assert!(reply.status.is_err());
        assert!(service.is_ready());
        assert_eq!(service.drain_errors().len(), 1);
        assert!(service.set_shift(scope(), anchor(1), operation(1)).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        owner.shutdown_and_join();
    }

    #[test]
    fn page_migration_is_async_and_next_fenced_read_sees_mapped_anchor() {
        let temp = tempfile::tempdir().unwrap();
        let (service, owner) = SpreadShiftService::spawn_at(temp.path().into(), None).unwrap();
        let folder = BookScopeKey::folder("C:/books/folder").unwrap();
        let saved = service
            .set_shift(
                folder.clone(),
                SpreadShiftPageRef::RelativePath("old.png".into()),
                operation(1),
            )
            .unwrap();
        assert!(read(&service, folder.clone(), saved).status.is_ok());
        let paused = service.pause_for_test();
        service
            .migrate_page_paths(vec![(
                "C:/books/folder/old.png".into(),
                "C:/books/folder/new.png".into(),
            )])
            .unwrap();
        let cutoff = service.watermarks().admitted;
        let next = service.read_after(folder, cutoff);
        assert!(matches!(next.try_recv(), Err(mpsc::TryRecvError::Empty)));
        paused.send(()).unwrap();
        let reply = next.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(
            reply.row,
            Some(SpreadShiftPageRef::RelativePath("new.png".into()))
        );
        assert_eq!(reply.maintenance_epoch, 1);
        assert_eq!(reply.completed_through, cutoff);
        assert_eq!(reply.status, Ok(()));
        owner.shutdown_and_join();
    }

    #[test]
    fn book_page_transfer_request_clears_departed_anchor_before_name_reuse() {
        for existing_destination in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let (service, owner) = SpreadShiftService::spawn_at(temp.path().into(), None).unwrap();
            let source = BookScopeKey::folder("C:/books/source").unwrap();
            let destination = BookScopeKey::folder("C:/books/destination").unwrap();
            let saved = service
                .set_shift(
                    source.clone(),
                    SpreadShiftPageRef::RelativePath("0001_same.jpg".into()),
                    operation(1),
                )
                .unwrap();
            assert!(read(&service, source.clone(), saved).status.is_ok());
            if existing_destination {
                let saved = service
                    .set_shift(
                        destination.clone(),
                        SpreadShiftPageRef::RelativePath("existing.jpg".into()),
                        operation(2),
                    )
                    .unwrap();
                assert!(read(&service, destination.clone(), saved).status.is_ok());
            }
            let before_destination =
                read(&service, destination.clone(), service.watermarks().admitted);
            service.drain_changed_scope_keys();
            let paused = service.pause_for_test();
            service
                .migrate_book_page_paths(vec![
                    (
                        "C:/books/source/0001_same.jpg".into(),
                        "C:/books/destination/0001_same.jpg".into(),
                    ),
                    (
                        "C:/books/source/0002_same.jpg".into(),
                        "C:/books/source/0001_same.jpg".into(),
                    ),
                ])
                .unwrap();
            let cutoff = service.watermarks().admitted;
            let result = service.read_after(source.clone(), cutoff);
            assert!(matches!(result.try_recv(), Err(mpsc::TryRecvError::Empty)));
            paused.send(()).unwrap();
            let result = result.recv_timeout(Duration::from_secs(10)).unwrap();
            assert_eq!(result.status, Ok(()));
            assert_eq!(result.completed_through, cutoff);
            assert_eq!(result.row, None);
            assert_eq!(
                read(&service, destination, cutoff).row,
                before_destination.row
            );
            assert_eq!(
                service.drain_changed_scope_keys(),
                vec![source.storage_key()]
            );
            assert!(service.drain_errors().is_empty());
            owner.shutdown_and_join();
        }
    }

    #[test]
    fn book_page_reorder_request_maps_once_and_generic_move_keeps_missing_anchor() {
        let temp = tempfile::tempdir().unwrap();
        let (service, owner) = SpreadShiftService::spawn_at(temp.path().into(), None).unwrap();
        let folder = BookScopeKey::folder("C:/books/source").unwrap();
        let saved = service
            .set_shift(
                folder.clone(),
                SpreadShiftPageRef::RelativePath("A.jpg".into()),
                operation(1),
            )
            .unwrap();
        assert!(read(&service, folder.clone(), saved).status.is_ok());
        service
            .migrate_book_page_paths(vec![
                (
                    "C:/books/source/A.jpg".into(),
                    "C:/books/source/B.jpg".into(),
                ),
                (
                    "C:/books/source/B.jpg".into(),
                    "C:/books/source/A.jpg".into(),
                ),
            ])
            .unwrap();
        assert_eq!(
            read(&service, folder.clone(), service.watermarks().admitted).row,
            Some(SpreadShiftPageRef::RelativePath("B.jpg".into()))
        );
        service
            .migrate_page_paths(vec![(
                "C:/books/source/B.jpg".into(),
                "C:/books/other/B.jpg".into(),
            )])
            .unwrap();
        let result = read(&service, folder, service.watermarks().admitted);
        assert_eq!(result.status, Ok(()));
        assert_eq!(
            result.row,
            Some(SpreadShiftPageRef::RelativePath("B.jpg".into()))
        );
        assert!(service.drain_errors().is_empty());
        owner.shutdown_and_join();
    }
}
