//! Cloneable admission/snapshots. Only the process owner joins any worker.
use super::{
    board_state::{self, Command, Event, PlaceRequest, RuntimeDisplayState},
    hotkey::{Hotkey, Hotkeys},
    model::*,
    notices::{NoticeSource, SourcedNotice},
    prepare_worker::{PlacementMaterial, PreparationControl, PrepareWorker, PreparedPlacement},
    store_worker::{Request, Response, StoreClient, StoreWorker, WorkerResult},
};
use crate::settings::NotificationDuration;
use std::{
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicIsize, AtomicU8, AtomicU64, AtomicUsize, Ordering},
        mpsc,
    },
    thread::JoinHandle,
};

#[derive(Clone)]
pub(crate) enum ServiceCommand {
    /// Start the board owner and its initial read without changing any state.
    EnsureStarted,
    CaptureRegion,
    Show,
    Hide,
    ToggleDisplay,
    Switch(WorkspaceId),
    NextBoard,
    PreviousBoard,
    SetMode(OperationMode),
    ToggleMode,
    RecallOffscreen,
    GatherAll,
    BringToFront,
    CreateWorkspace(String),
    RenameWorkspace {
        workspace: WorkspaceId,
        name: String,
    },
    DeleteWorkspace(WorkspaceId),
    SetTopmost {
        workspace: WorkspaceId,
        topmost: bool,
    },
    ApplyHotkeys(Hotkeys),
    ApplyHistory(super::image_history::Config),
    ApplyBorder(bool),
    Place {
        request: PlaceRequest,
        material: PlacementMaterial,
        budget_bytes: u64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Availability {
    Unloaded,
    Available,
    ChangesStopped,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HotkeyAction {
    Menu,
    ToggleDisplay,
    ToggleMode,
    NextBoard,
    PreviousBoard,
    CaptureRegion,
}

impl HotkeyAction {
    pub const ALL: [Self; 6] = [
        Self::Menu,
        Self::ToggleDisplay,
        Self::ToggleMode,
        Self::NextBoard,
        Self::PreviousBoard,
        Self::CaptureRegion,
    ];
    pub fn from_id(id: usize) -> Option<Self> {
        id.checked_sub(1)
            .and_then(|index| Self::ALL.get(index))
            .copied()
    }
    pub fn command(self) -> Command {
        use board_state::DirectHotkey as D;
        match self {
            Self::CaptureRegion => Command::CaptureRegion,
            Self::Menu => Command::MenuKey,
            Self::ToggleDisplay => Command::Direct(D::ToggleDisplay),
            Self::ToggleMode => Command::Direct(D::ToggleMode),
            Self::NextBoard => Command::Direct(D::NextBoard),
            Self::PreviousBoard => Command::Direct(D::PreviousBoard),
        }
    }
}

pub(super) fn hotkey_entries(keys: Hotkeys) -> [(HotkeyAction, Hotkey); 6] {
    let values = [
        keys.menu,
        keys.toggle_display,
        keys.toggle_mode,
        keys.next_board,
        keys.previous_board,
        keys.capture_region,
    ];
    std::array::from_fn(|index| (HotkeyAction::ALL[index], values[index]))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HotkeyRegistration {
    pub action: HotkeyAction,
    pub key: Hotkey,
    /// None means disabled; false means attempted registration failed.
    pub registered: Option<bool>,
    pub error_code: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum OpenMain {
    Manager = 1,
    Settings = 2,
}

#[derive(Clone, Debug)]
pub(crate) struct RefBoardSnapshot {
    pub workspaces: Vec<Workspace>,
    pub display: Option<RuntimeDisplayState>,
    pub mode: OperationMode,
    pub hotkeys: Vec<HotkeyRegistration>,
    pub availability: Availability,
    pub capture_available: bool,
    pub shown_item_count: usize,
    pub offscreen_item_count: usize,
}

impl Default for RefBoardSnapshot {
    fn default() -> Self {
        Self {
            workspaces: Vec::new(),
            display: None,
            mode: OperationMode::Movable,
            hotkeys: Vec::new(),
            availability: Availability::Unloaded,
            capture_available: false,
            shown_item_count: 0,
            offscreen_item_count: 0,
        }
    }
}

impl RefBoardSnapshot {
    pub fn can_bring_to_front(&self) -> bool {
        matches!(
            self.availability,
            Availability::Available | Availability::ChangesStopped
        ) && board_state::bring_to_front_available(
            self.display,
            self.display
                .and_then(|display| display.selected())
                .and_then(|id| self.workspaces.iter().find(|ws| ws.id == id))
                .map(|ws| ws.topmost),
            self.shown_item_count,
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RefBoardNotification {
    FirstItemHint,
    SettingsSaveFailed,
    HistorySaveFailed(String),
    Board(board_state::Notification),
    HotkeyFailed {
        action: HotkeyAction,
        key: Hotkey,
    },
    Unavailable,
    ChangesStopped,
    PreparationFailed(String),
    PlacementFailed,
    MenuFailed,
    /// P2b presents this on the cursor's monitor without activation, including
    /// the current menu-key name from the service snapshot.
    OffscreenItems {
        count: usize,
    },
    ViewOnly,
    DropFilesSkipped,
}

pub(super) struct DropPathsReady {
    pub paths: Vec<std::path::PathBuf>,
    pub skipped: bool,
    pub point: super::geometry::Point,
    pub monitor: board_state::Monitor,
    pub origin: board_state::Origin,
}

pub(super) enum Input {
    WithNoticeSource {
        source: NoticeSource,
        input: Box<Input>,
    },
    Service(ServiceCommand),
    /// Already published to App; the board must only present this, never notify again.
    Notice(SourcedNotice),
    Event(Event),
    Store(super::board_thread::StoreReply, WorkerResult),
    Display {
        key: super::display_materials::DisplayKey,
        result: WorkerResult,
    },
    Prepared(PreparedPlacement),
    ClipboardRead(super::clipboard_read::ClipboardRead),
    CaptureRead {
        id: board_state::RequestId,
        menu: bool,
        started: Option<std::time::Instant>,
        result: Result<Arc<super::capture_pixels::Desktop>, String>,
    },
    MenuReadClosed(board_state::RequestId),
    CaptureInputFinished(board_state::RequestId),
    MenuCapture {
        request: board_state::RequestId,
        desktop: Arc<super::capture_pixels::Desktop>,
    },
    DropPathsReady(DropPathsReady),
    RefreshWindows {
        notify: bool,
    },
    #[cfg(test)]
    Barrier(mpsc::Sender<()>),
    #[cfg(test)]
    Panic,
}

impl Input {
    pub fn unsourced(&self) -> &Self {
        match self {
            Self::WithNoticeSource { input, .. } => input.unsourced(),
            input => input,
        }
    }
    pub fn into_source(self) -> (Self, NoticeSource) {
        let source = NoticeSource::input(&self);
        match self {
            Self::WithNoticeSource { input, .. } => (input.into_source().0, source),
            input => (input, source),
        }
    }
    pub fn with_notice_source(self, source: NoticeSource) -> Self {
        if NoticeSource::input(&self) == source {
            self
        } else {
            Self::WithNoticeSource {
                source,
                input: Box::new(self.into_source().0),
            }
        }
    }
}

enum Lifecycle {
    Dormant(mpsc::Receiver<Input>),
    Started,
    Unavailable,
    Retired,
}
struct Admission {
    lifecycle: Lifecycle,
    hotkeys: Hotkeys,
    history: super::image_history::Config,
    board: Option<JoinHandle<()>>,
}

/// Registered atomically only after App has all three parts. The slot is the
/// same owner used by tray/second-instance restoration, never a copied placement.
#[derive(Clone)]
pub(crate) struct MainWindowTarget {
    pub hwnd: isize,
    pub placement: crate::tray::PlacementSlot,
    pub context: egui::Context,
}
impl MainWindowTarget {
    /// Return the actual visibility immediately after the one native activation.
    pub(crate) fn activate(&self) -> bool {
        crate::window_activation::activate_main_window(
            self.hwnd,
            &self.placement,
            &self.context,
            "[RefBoard] open manager",
        );
        #[cfg(windows)]
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(
                windows::Win32::Foundation::HWND(self.hwnd as *mut _),
            )
            .as_bool()
        }
        #[cfg(not(windows))]
        {
            true
        }
    }
}

pub(super) struct Shared {
    admission: Mutex<Admission>,
    sender: mpsc::Sender<Input>,
    pub hwnd: AtomicIsize,
    main_visible: AtomicBool,
    // Single presentation value. Frames read it; it is not reducer state.
    border_enabled: AtomicBool,
    notification_duration: Mutex<NotificationDuration>,
    snapshot: Mutex<Arc<RefBoardSnapshot>>,
    notices: mpsc::Sender<SourcedNotice>,
    receiver: Mutex<mpsc::Receiver<SourcedNotice>>,
    repaint: Mutex<Option<egui::Context>>,
    main_target: Mutex<Option<MainWindowTarget>>,
    open_main: AtomicU8,
    item_added: AtomicBool,
    pub store: Option<StoreClient>,
    pub preparation: PreparationControl,
    prepare_worker: Mutex<Option<PrepareWorker>>,
    raw: Option<crate::raw::RawDecodeContext>,
    start_mode: StartMode,
    request_sequence: AtomicU64,
    pub queued_inputs: AtomicUsize,
    #[cfg(test)]
    sent_commands: Mutex<Vec<ServiceCommand>>,
    #[cfg(test)]
    history_time: Mutex<Option<mimageviewer_capture_file::CaptureTimestamp>>,
}

#[derive(Clone, Copy)]
enum StartMode {
    Native,
    #[cfg(test)]
    Headless,
    Inert,
}

#[derive(Clone)]
pub(crate) struct RefBoardService(pub(super) Arc<Shared>);

/// A delayed external reader must not retain Shared (including App's Context).
#[derive(Clone)]
pub(super) struct BoardReply(Weak<Shared>);
impl BoardReply {
    pub(super) fn capture_read(
        &self,
        id: board_state::RequestId,
        menu: bool,
        started: Option<std::time::Instant>,
        source: NoticeSource,
        result: Result<Arc<super::capture_pixels::Desktop>, String>,
    ) -> bool {
        self.enqueue(
            Input::CaptureRead {
                id,
                menu,
                started,
                result,
            }
            .with_notice_source(source),
        )
    }

    pub(super) fn history_failed(&self, error: String) {
        if let Some(shared) = self.0.upgrade() {
            RefBoardService(shared).notify_from(
                RefBoardNotification::HistorySaveFailed(error),
                NoticeSource::Board,
            );
        }
    }
    pub fn enqueue(&self, input: Input) -> bool {
        let Some(shared) = self.0.upgrade() else {
            return false;
        };
        let service = RefBoardService(shared);
        let sent = service.send_input(input);
        if sent {
            service.wake();
        }
        sent
    }
}

impl RefBoardService {
    pub(super) fn reply(&self) -> BoardReply {
        BoardReply(Arc::downgrade(&self.0))
    }
    fn new(
        store: Option<StoreClient>,
        hotkeys: Hotkeys,
        raw: Option<crate::raw::RawDecodeContext>,
        start_mode: StartMode,
    ) -> Self {
        let (sender, commands) = mpsc::channel();
        let (notices, receiver) = mpsc::channel();
        Self(Arc::new(Shared {
            admission: Mutex::new(Admission {
                lifecycle: Lifecycle::Dormant(commands),
                hotkeys,
                // Test/inert constructors never write into the real Pictures folder.
                // The process owner installs initial preferences before startup.
                history: super::image_history::Config::Disabled,
                board: None,
            }),
            sender,
            hwnd: AtomicIsize::new(0),
            main_visible: AtomicBool::new(false),
            border_enabled: AtomicBool::new(true),
            notification_duration: Mutex::new(NotificationDuration::default()),
            snapshot: Mutex::new(Arc::new(RefBoardSnapshot::default())),
            notices,
            receiver: Mutex::new(receiver),
            repaint: Mutex::new(None),
            main_target: Mutex::new(None),
            open_main: AtomicU8::new(0),
            item_added: AtomicBool::new(false),
            store,
            preparation: PreparationControl::default(),
            prepare_worker: Mutex::new(None),
            raw,
            start_mode,
            request_sequence: AtomicU64::new(1),
            queued_inputs: AtomicUsize::new(0),
            #[cfg(test)]
            sent_commands: Mutex::new(Vec::new()),
            #[cfg(test)]
            history_time: Mutex::new(None),
        }))
    }

    /// Constructors/tests have no process owner and must never create native windows.
    pub fn inert() -> Self {
        Self::new(None, Hotkeys::default(), None, StartMode::Inert)
    }
    pub fn inert_with_hotkeys(keys: Hotkeys) -> Self {
        Self::new(None, keys, None, StartMode::Inert)
    }
    pub fn inert_with_preferences(
        keys: Hotkeys,
        history: super::image_history::Config,
        border: bool,
    ) -> Self {
        let service = Self::inert_with_hotkeys(keys);
        service.0.admission.lock().unwrap().history = history;
        service.0.border_enabled.store(border, Ordering::Release);
        service
    }
    pub(crate) fn border_enabled(&self) -> bool {
        self.0.border_enabled.load(Ordering::Acquire)
    }
    pub(super) fn history_request(&self) -> Option<super::image_history::Request> {
        self.history_request_kind(super::image_history::Kind::Paste)
    }
    pub(super) fn history_request_kind(
        &self,
        kind: super::image_history::Kind,
    ) -> Option<super::image_history::Request> {
        let admission = self.0.admission.lock().unwrap();
        if matches!(admission.history, super::image_history::Config::Disabled) {
            return None;
        }
        #[cfg(test)]
        let timestamp = self
            .0
            .history_time
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(mimageviewer_capture_file::CaptureTimestamp::now);
        #[cfg(not(test))]
        let timestamp = mimageviewer_capture_file::CaptureTimestamp::now();
        super::image_history::Request::capture(&admission.history, timestamp, kind)
    }
    #[cfg(test)]
    pub(crate) fn set_history_time_for_test(
        &self,
        timestamp: mimageviewer_capture_file::CaptureTimestamp,
    ) {
        *self.0.history_time.lock().unwrap() = Some(timestamp);
    }
    #[cfg(test)]
    pub(crate) fn requested_history_for_test(&self) -> super::image_history::Config {
        self.0.admission.lock().unwrap().history.clone()
    }

    fn start_locked(&self, admission: &mut Admission, source: NoticeSource) {
        if matches!(self.0.start_mode, StartMode::Inert) {
            return;
        }
        if !matches!(admission.lifecycle, Lifecycle::Dormant(_)) {
            return;
        }
        let Lifecycle::Dormant(receiver) =
            std::mem::replace(&mut admission.lifecycle, Lifecycle::Started)
        else {
            unreachable!()
        };
        // This is the first command even if a caller beats startup's summary reply.
        self.enqueue(
            Input::Service(ServiceCommand::ApplyHotkeys(admission.hotkeys))
                .with_notice_source(source),
        );
        let service = self.clone();
        let spawn = std::thread::Builder::new()
            .name("ref-board".into())
            .spawn(move || {
                let result =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        match service.0.start_mode {
                            #[cfg(test)]
                            StartMode::Headless => {
                                super::board_thread::run_headless(service.clone(), receiver)
                            }
                            _ => super::board_thread::run(service.clone(), receiver),
                        }
                    }));
                match result {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => {
                        crate::logger::log(format!("[RefBoard] board stopped: {error}"));
                        service.unavailable();
                    }
                    Err(_) => {
                        crate::logger::log("[RefBoard] board thread panicked");
                        service.unavailable();
                    }
                }
                service.0.hwnd.store(0, Ordering::Release);
            });
        match spawn {
            Ok(thread) => admission.board = Some(thread),
            Err(error) => {
                crate::logger::log(format!("[RefBoard] cannot start board: {error}"));
                admission.lifecycle = Lifecycle::Unavailable;
                self.mark_unavailable();
            }
        }
    }

    /// No worker wait or I/O. All clones share this single admission boundary.
    pub fn send(&self, command: ServiceCommand) -> bool {
        self.send_from(command, NoticeSource::MainWindow)
    }
    pub(crate) fn send_from(&self, command: ServiceCommand, source: NoticeSource) -> bool {
        let mut admission = self.0.admission.lock().unwrap();
        if matches!(
            admission.lifecycle,
            Lifecycle::Unavailable | Lifecycle::Retired
        ) {
            return false;
        }
        #[cfg(test)]
        self.0.sent_commands.lock().unwrap().push(command.clone());
        if let ServiceCommand::ApplyHistory(history) = &command {
            admission.history = history.clone();
            // History alone never starts a Dormant board, even when enabled.
            return true;
        }
        if let ServiceCommand::ApplyBorder(enabled) = &command {
            let previous = self.0.border_enabled.swap(*enabled, Ordering::AcqRel);
            if previous == *enabled || matches!(admission.lifecycle, Lifecycle::Dormant(_)) {
                return true;
            }
            // Drawing only. Never start Dormant, cancel a gesture, or persist z/placement.
            let accepted = self.send_input(Input::Service(command).with_notice_source(source));
            self.wake();
            return accepted;
        }
        if let ServiceCommand::ApplyHotkeys(keys) = &command {
            if admission.hotkeys == *keys {
                return true;
            }
            admission.hotkeys = *keys;
            if matches!(admission.lifecycle, Lifecycle::Dormant(_)) {
                if keys.any_enabled() {
                    self.start_locked(&mut admission, source);
                }
                return !matches!(admission.lifecycle, Lifecycle::Unavailable);
            }
        }
        self.start_locked(&mut admission, source);
        if matches!(command, ServiceCommand::EnsureStarted) {
            return !matches!(admission.lifecycle, Lifecycle::Unavailable);
        }
        let accepted = self.send_input(Input::Service(command).with_notice_source(source));
        self.wake();
        accepted
    }

    fn startup_summary(&self, result: WorkerResult) {
        match result {
            Ok(Response::Summary(summary)) => {
                let mut admission = self.0.admission.lock().unwrap();
                if admission.hotkeys.any_enabled()
                    || matches!(summary.display_state.resolved(), DisplayState::Shown(_))
                {
                    self.start_locked(&mut admission, NoticeSource::Background);
                }
            }
            _ => self.unavailable(),
        }
    }

    pub fn snapshot(&self) -> Arc<RefBoardSnapshot> {
        self.0.snapshot.lock().unwrap().clone()
    }
    #[cfg(test)]
    pub(crate) fn take_commands_for_test(&self) -> Vec<ServiceCommand> {
        std::mem::take(&mut *self.0.sent_commands.lock().unwrap())
    }
    #[cfg(test)]
    pub(crate) fn publish_for_test(&self, snapshot: RefBoardSnapshot) {
        self.publish(snapshot);
    }
    #[cfg(test)]
    pub(crate) fn notify_for_test(&self, notice: RefBoardNotification) {
        self.notify(notice);
    }
    #[cfg(test)]
    pub(crate) fn notify_from_for_test(&self, notice: RefBoardNotification, source: NoticeSource) {
        self.notify_from(notice, source);
    }
    pub fn next_request_id(&self) -> board_state::RequestId {
        board_state::RequestId(
            self.0
                .request_sequence
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
                    value.checked_add(1)
                })
                .expect("board request ID exhausted"),
        )
    }
    pub fn set_repaint_context(&self, context: egui::Context) {
        *self.0.repaint.lock().unwrap() = Some(context);
    }
    pub(crate) fn register_main_window(&self, target: MainWindowTarget) {
        *self.0.main_target.lock().unwrap() = Some(target);
    }
    pub(crate) fn request_open_main_with(
        &self,
        kind: OpenMain,
        activate: impl FnOnce(&MainWindowTarget) -> bool,
    ) {
        let target = self.0.main_target.lock().unwrap().clone();
        let Some(target) = target else {
            crate::logger::log("[RefBoard] cannot open board dialog: main window not registered");
            return;
        };
        // Native restoration can wake App. Publish first; hold no mutex across it.
        self.0.open_main.store(kind as u8, Ordering::Release);
        if !activate(&target) {
            crate::logger::log(
                "[RefBoard] open board dialog: main window still hidden after activation; request cancelled",
            );
            self.cancel_open_main_request();
        }
        target.context.request_repaint_of(egui::ViewportId::ROOT);
    }
    pub(crate) fn cancel_open_main_request(&self) {
        self.0.open_main.store(0, Ordering::Release);
    }
    pub(crate) fn take_open_main_request(&self) -> Option<OpenMain> {
        match self.0.open_main.swap(0, Ordering::AcqRel) {
            1 => Some(OpenMain::Manager),
            2 => Some(OpenMain::Settings),
            _ => None,
        }
    }
    pub(crate) fn open_main_requested(&self) -> bool {
        self.0.open_main.load(Ordering::Acquire) != 0
    }
    pub fn drain_notices(&self) -> Vec<SourcedNotice> {
        self.0.receiver.lock().unwrap().try_iter().collect()
    }
    pub(super) fn item_added(&self) {
        // A pending fact, not a board-owned "already guided" flag.
        self.0.item_added.store(true, Ordering::Release);
        let context = self.0.repaint.lock().unwrap().clone();
        if let Some(context) = context {
            context.request_repaint_of(egui::ViewportId::ROOT);
        }
    }
    pub(crate) fn take_item_added(&self) -> bool {
        self.0.item_added.swap(false, Ordering::AcqRel)
    }
    #[cfg(test)]
    pub(crate) fn item_added_for_test(&self) {
        self.item_added();
    }
    pub(crate) fn notify_first_item_hint(&self) {
        self.notify_from(
            RefBoardNotification::FirstItemHint,
            NoticeSource::MainWindow,
        );
    }
    #[cfg(test)]
    pub fn drain_notifications(&self) -> Vec<RefBoardNotification> {
        self.drain_notices()
            .into_iter()
            .map(|notice| notice.notice)
            .collect()
    }
    /// App is the sole writer, once per notification poll. No board-to-App query.
    pub fn set_main_visible(&self, visible: bool) {
        self.0.main_visible.store(visible, Ordering::Relaxed);
    }
    /// App supplies applied settings; renderers receive resolved lifetimes.
    pub fn set_notification_duration(&self, setting: NotificationDuration) {
        *self.0.notification_duration.lock().unwrap() = setting;
    }
    pub(crate) fn notification_duration(&self) -> NotificationDuration {
        *self.0.notification_duration.lock().unwrap()
    }
    /// Board-only reader; a one-frame-old value is acceptable for notifications.
    pub(super) fn main_visible(&self) -> bool {
        self.0.main_visible.load(Ordering::Relaxed)
    }
    #[cfg(test)]
    pub(crate) fn main_visible_for_test(&self) -> bool {
        self.main_visible()
    }
    pub fn retire(&self) {
        self.cancel_open_main_request();
        self.0.admission.lock().unwrap().lifecycle = Lifecycle::Retired;
        self.0.preparation.cancel(true);
    }
    pub(super) fn enqueue(&self, input: Input) {
        self.send_input(input);
        self.wake();
    }
    fn send_input(&self, input: Input) -> bool {
        self.0.queued_inputs.fetch_add(1, Ordering::AcqRel);
        if self.0.sender.send(input).is_ok() {
            true
        } else {
            self.0.queued_inputs.fetch_sub(1, Ordering::AcqRel);
            false
        }
    }
    pub(super) fn input_received(&self) {
        self.0.queued_inputs.fetch_sub(1, Ordering::AcqRel);
    }
    pub(super) fn wake(&self) {
        super::board_thread::wake(self.0.hwnd.load(Ordering::Acquire));
    }
    pub(super) fn publish(&self, snapshot: RefBoardSnapshot) {
        let mut published = self.0.snapshot.lock().unwrap();
        if published.availability == Availability::Unavailable
            && snapshot.availability != Availability::Unavailable
        {
            return;
        }
        *published = Arc::new(snapshot);
        drop(published);
        self.repaint();
    }
    fn repaint(&self) {
        let context = self.0.repaint.lock().unwrap().clone();
        if let Some(ctx) = context {
            ctx.request_repaint();
        }
    }
    pub(super) fn notify(&self, notice: RefBoardNotification) {
        self.notify_from(notice, NoticeSource::Background);
    }
    pub(crate) fn notify_settings_save_failed(&self) {
        self.notify_from(
            RefBoardNotification::SettingsSaveFailed,
            NoticeSource::MainWindow,
        );
    }
    pub(super) fn notify_from(&self, notice: RefBoardNotification, source: NoticeSource) {
        let notice = SourcedNotice { notice, source };
        let _ = self.0.notices.send(notice.clone());
        self.enqueue(Input::Notice(notice));
        self.repaint();
    }
    fn mark_unavailable(&self) {
        self.0.preparation.cancel(true);
        let mut snapshot = (*self.snapshot()).clone();
        if snapshot.availability == Availability::Unavailable {
            return;
        }
        snapshot.availability = Availability::Unavailable;
        self.publish(snapshot);
        self.notify(RefBoardNotification::Unavailable);
    }
    pub(super) fn unavailable(&self) {
        self.0
            .admission
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .lifecycle = Lifecycle::Unavailable;
        self.mark_unavailable();
    }

    pub(super) fn prepare(
        &self,
        placement: board_state::AcceptedPlacement,
        material: PlacementMaterial,
        budget_bytes: u64,
    ) {
        let paste = matches!(
            placement.request.source,
            board_state::PlaceSource::Paste | board_state::PlaceSource::Capture
        )
        .then_some(placement.request.id);
        let source = NoticeSource::placement(&placement.request);
        match self.with_prepare_worker(source, |worker| {
            worker.send(placement, material, budget_bytes)
        }) {
            Some(true) => {}
            failed => {
                if let Some(request) = paste {
                    if failed == Some(false) {
                        self.notify_from(
                            RefBoardNotification::PreparationFailed(
                                "付箋の画像の準備に失敗しました".into(),
                            ),
                            source,
                        );
                    }
                    self.paste_finished(request);
                }
            }
        }
    }

    pub(super) fn paste_finished(&self, request: board_state::RequestId) {
        self.enqueue(Input::Event(Event::PasteFinished(request)));
    }

    pub(super) fn inspect_drop(
        &self,
        paths: Vec<std::path::PathBuf>,
        point: super::geometry::Point,
        monitor: board_state::Monitor,
        origin: board_state::Origin,
    ) {
        let service = self.clone();
        let _ = self.with_prepare_worker(NoticeSource::Placement(point), |worker| {
            worker.inspect_drop(paths, move |paths, skipped| {
                service.enqueue(Input::DropPathsReady(DropPathsReady {
                    paths,
                    skipped,
                    point,
                    monitor,
                    origin,
                }));
            })
        });
    }

    fn with_prepare_worker<T>(
        &self,
        source: NoticeSource,
        use_worker: impl FnOnce(&PrepareWorker) -> T,
    ) -> Option<T> {
        let mut worker = self.0.prepare_worker.lock().unwrap();
        if worker.is_none() {
            let service = self.clone();
            let history_reply = self.reply();
            match PrepareWorker::start_reporting(
                self.0.preparation.clone(),
                self.0.raw.clone(),
                move |result| service.enqueue(Input::Prepared(result)),
                move |error| history_reply.history_failed(error),
            ) {
                Ok(started) => *worker = Some(started),
                Err(error) => {
                    self.notify_from(
                        RefBoardNotification::PreparationFailed(error.to_string()),
                        source,
                    );
                    return None;
                }
            }
        }
        Some(use_worker(worker.as_ref().unwrap()))
    }

    #[cfg(test)]
    pub(super) fn replace_prepare_worker_for_test(
        &self,
        worker: Option<PrepareWorker>,
    ) -> Option<PrepareWorker> {
        std::mem::replace(&mut *self.0.prepare_worker.lock().unwrap(), worker)
    }

    #[cfg(test)]
    pub(crate) fn requested_hotkeys_for_test(&self) -> Hotkeys {
        self.0.admission.lock().unwrap().hotkeys
    }

    #[cfg(test)]
    pub(crate) fn started_for_test(&self) -> bool {
        self.0.admission.lock().unwrap().board.is_some()
    }
}

#[cfg(test)]
pub(super) fn test_channel(store: StoreClient) -> (RefBoardService, mpsc::Receiver<Input>) {
    let service = RefBoardService::new(Some(store), Hotkeys::default(), None, StartMode::Inert);
    let receiver = {
        let mut admission = service.0.admission.lock().unwrap();
        let Lifecycle::Dormant(receiver) =
            std::mem::replace(&mut admission.lifecycle, Lifecycle::Started)
        else {
            unreachable!()
        };
        receiver
    };
    (service, receiver)
}

#[cfg(test)]
mod tests {
    #[test]
    fn border_updates_keep_dormant_board_unstarted_and_initial_value_is_retained() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join(DB_NAME);
        let mut store = Store::open_at(&path).unwrap();
        let workspace = store.create_workspace("hidden").unwrap().id;
        store
            .set_display_state(DisplayState::Hidden(workspace))
            .unwrap();
        drop(store);
        let mut owner = RefBoardProcessOwner::with_store_history(
            StoreWorker::start_at(path),
            none(),
            None,
            StartMode::Headless,
            NotificationDuration::Standard,
            super::super::image_history::Config::Disabled,
            false,
        );
        let service = owner.client();
        let (reply, result) = mpsc::channel();
        service
            .0
            .store
            .as_ref()
            .unwrap()
            .send(Request::LoadSummary, reply, Box::new(|| {}))
            .unwrap();
        result
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap();
        assert!(!service.border_enabled());
        for enabled in [true, false, false] {
            assert!(service.send(ServiceCommand::ApplyBorder(enabled)));
            assert_eq!(service.border_enabled(), enabled);
            assert!(!service.started_for_test());
        }
        let admission = service.0.admission.lock().unwrap();
        let Lifecycle::Dormant(receiver) = &admission.lifecycle else {
            panic!("Dormant")
        };
        assert!(
            receiver.try_recv().is_err(),
            "no queued redraw for a dormant board"
        );
        drop(admission);
        owner.shutdown_and_join();
    }
    #[test]
    fn history_preferences_are_installed_before_start_and_never_start_a_hidden_dormant_board() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join(DB_NAME);
        let mut store = Store::open_at(&path).unwrap();
        let ws = store.create_workspace("hidden").unwrap().id;
        store.set_display_state(DisplayState::Hidden(ws)).unwrap();
        drop(store);
        let history = super::super::image_history::Config::Enabled(
            super::super::image_history::Destination::Explicit(temp.path().join("initial")),
        );
        let mut owner = RefBoardProcessOwner::with_store_history(
            StoreWorker::start_at(path),
            none(),
            None,
            StartMode::Headless,
            NotificationDuration::Standard,
            history.clone(),
            true,
        );
        let service = owner.client();
        let (tx, rx) = mpsc::channel();
        service
            .0
            .store
            .as_ref()
            .unwrap()
            .send(Request::LoadSummary, tx, Box::new(|| {}))
            .unwrap();
        rx.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
        assert_eq!(service.requested_history_for_test(), history);
        for history in [
            super::super::image_history::Config::Disabled,
            super::super::image_history::Config::Enabled(
                super::super::image_history::Destination::Default,
            ),
            super::super::image_history::Config::Enabled(
                super::super::image_history::Destination::Explicit(temp.path().join("new")),
            ),
        ] {
            assert!(service.send(ServiceCommand::ApplyHistory(history.clone())));
            assert_eq!(service.requested_history_for_test(), history);
            assert!(matches!(
                service.0.admission.lock().unwrap().lifecycle,
                Lifecycle::Dormant(_)
            ));
            assert!(!service.started_for_test());
            assert_eq!(service.0.queued_inputs.load(Ordering::Acquire), 0);
        }
        assert!(service.0.prepare_worker.lock().unwrap().is_none());
        assert!(!temp.path().join("initial").exists());
        assert!(!temp.path().join("new").exists());
        owner.shutdown_and_join();
    }
    use super::super::store::{DB_NAME, Store};
    use super::*;
    use std::time::Duration;

    #[test]
    fn manager_request_publishes_before_activation_consumes_once_and_wakes_root() {
        let service = RefBoardService::inert();
        let context = egui::Context::default();
        let wakes = Arc::new(Mutex::new(Vec::new()));
        let seen = wakes.clone();
        context.set_repaint_observer(move |event| seen.lock().unwrap().push(event.viewport_id));
        service.register_main_window(MainWindowTarget {
            hwnd: 1,
            placement: crate::tray::new_placement_slot(),
            context: context.clone(),
        });
        let mut input = egui::RawInput::default();
        input.viewport_id = egui::ViewportId::from_hash_of("manager-request-non-root");
        input.viewports.entry(input.viewport_id).or_default();
        let output = context.run_pass(input, |_| {
            for _ in 0..2 {
                wakes.lock().unwrap().clear();
                for _ in 0..2 {
                    service.request_open_main_with(
                        crate::ref_board::service::OpenMain::Manager,
                        |_| {
                            assert!(service.open_main_requested());
                            assert!(service.0.main_target.try_lock().is_ok());
                            true
                        },
                    );
                }
                assert!(service.take_open_main_request().is_some());
                assert!(!service.take_open_main_request().is_some());
                let wakes = wakes.lock().unwrap();
                assert!(!wakes.is_empty());
                assert!(wakes.iter().all(|id| *id == egui::ViewportId::ROOT));
            }
        });
        output.drop_without_applying_deltas();
    }

    #[test]
    fn manager_activation_still_hidden_cancels_request_and_allows_fresh_request() {
        let service = RefBoardService::inert();
        service.register_main_window(MainWindowTarget {
            hwnd: 1,
            placement: crate::tray::new_placement_slot(),
            context: egui::Context::default(),
        });
        service.request_open_main_with(crate::ref_board::service::OpenMain::Manager, |_| {
            assert!(service.open_main_requested());
            false
        });
        assert!(!service.open_main_requested());
        assert!(!service.take_open_main_request().is_some());

        service.request_open_main_with(crate::ref_board::service::OpenMain::Manager, |_| {
            // A new explicit hide during native activation also wins when
            // activation's final visibility sample happens to be true.
            service.cancel_open_main_request();
            true
        });
        assert!(
            !service.open_main_requested(),
            "completion must not republish"
        );
        service.request_open_main_with(crate::ref_board::service::OpenMain::Manager, |_| true);
        assert!(service.take_open_main_request().is_some());
        assert!(!service.take_open_main_request().is_some());
    }

    #[test]
    fn notice_transport_publishes_once_per_surface_and_visibility_is_shared() {
        let service = RefBoardService::inert();
        assert!(!service.main_visible());
        service.set_main_visible(true);
        assert!(service.clone().main_visible());
        let notice = RefBoardNotification::PlacementFailed;
        service.notify(notice.clone());
        assert_eq!(service.drain_notifications(), vec![notice.clone()]);
        assert!(service.drain_notifications().is_empty());
        let admission = service.0.admission.lock().unwrap();
        let Lifecycle::Dormant(receiver) = &admission.lifecycle else {
            panic!("notification started the inert board")
        };
        assert!(
            matches!(receiver.try_recv().unwrap(), Input::Notice(received) if received.notice == notice && received.source == NoticeSource::Background)
        );
        service.input_received();
        assert!(receiver.try_recv().is_err());
        assert_eq!(service.0.queued_inputs.load(Ordering::Relaxed), 0);
        service.set_main_visible(false);
        assert!(!service.main_visible());
    }

    fn none() -> Hotkeys {
        Hotkeys {
            menu: Hotkey::None,
            ..Hotkeys::default()
        }
    }
    fn barrier(service: &RefBoardService) {
        let (tx, rx) = mpsc::channel();
        service.enqueue(Input::Barrier(tx));
        rx.recv_timeout(Duration::from_secs(10)).unwrap();
    }

    #[test]
    fn initial_notice_duration_reaches_dormant_and_started_board() {
        let temp = tempfile::tempdir().unwrap();
        let mut owner = RefBoardProcessOwner::with_store(
            StoreWorker::start_at(temp.path().join(DB_NAME)),
            none(),
            None,
            StartMode::Headless,
            NotificationDuration::Long,
        );
        let service = owner.client();
        assert_eq!(service.notification_duration(), NotificationDuration::Long);
        assert!(service.send(ServiceCommand::EnsureStarted));
        barrier(&service);
        assert_eq!(service.notification_duration(), NotificationDuration::Long);
        owner.shutdown_and_join();
    }

    #[test]
    fn dormant_preferences_hotkey_enable_preserves_source_and_startup_is_background() {
        use crate::ref_board::hotkey::{Key, Modifiers};
        // Trigger the existing validation-failure notice on the headless path,
        // without relying on a real OS registration conflict or a new test seam.
        let keys = Hotkeys {
            toggle_mode: Hotkey::Chord {
                modifiers: Modifiers::NONE,
                key: Key::A,
            },
            ..Hotkeys::default()
        };
        for preferences in [true, false] {
            let temp = tempfile::tempdir().unwrap();
            let mut owner = RefBoardProcessOwner::with_store(
                StoreWorker::start_at(temp.path().join(DB_NAME)),
                if preferences { none() } else { keys },
                None,
                StartMode::Headless,
                NotificationDuration::Standard,
            );
            let service = owner.client();
            // Runs after startup_summary's decision, without sleep or windows.
            let (tx, rx) = mpsc::channel();
            service
                .0
                .store
                .as_ref()
                .unwrap()
                .send(Request::LoadSummary, tx, Box::new(|| {}))
                .unwrap();
            rx.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
            if preferences {
                assert!(!service.started_for_test());
                // Use the same public entry as preferences; do not attach
                // MainWindow directly to the ApplyHotkeys input in this test.
                assert!(service.send(ServiceCommand::ApplyHotkeys(keys)));
            }
            barrier(&service);
            assert!(service.started_for_test());
            let notices = service.drain_notices();
            assert_eq!(notices.len(), 1);
            assert_eq!(
                notices[0].notice,
                RefBoardNotification::HotkeyFailed {
                    action: HotkeyAction::ToggleMode,
                    key: keys.toggle_mode,
                }
            );
            assert_eq!(
                notices[0].source,
                if preferences {
                    NoticeSource::MainWindow
                } else {
                    NoticeSource::Background
                }
            );
            owner.shutdown_and_join();
        }
    }

    #[test]
    fn ensure_started_loads_dormant_board_without_state_commands_or_saves() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join(DB_NAME);
        let ws = {
            let mut store = Store::open_at(&path).unwrap();
            let ws = store.create_workspace("saved board").unwrap().id;
            store.set_display_state(DisplayState::Hidden(ws)).unwrap();
            store.set_operation_mode(OperationMode::ViewOnly).unwrap();
            ws
        };
        let audit = rusqlite::Connection::open(&path).unwrap();
        audit.execute_batch("CREATE TABLE mutation_audit (value TEXT);
            CREATE TRIGGER audit_state_insert AFTER INSERT ON state BEGIN INSERT INTO mutation_audit VALUES ('insert'); END;
            CREATE TRIGGER audit_state_update AFTER UPDATE ON state BEGIN INSERT INTO mutation_audit VALUES ('update'); END;
            CREATE TRIGGER audit_state_delete AFTER DELETE ON state BEGIN INSERT INTO mutation_audit VALUES ('delete'); END;").unwrap();
        let mut owner = RefBoardProcessOwner::with_store(
            StoreWorker::start_at(path.clone()),
            none(),
            None,
            StartMode::Headless,
            NotificationDuration::Standard,
        );
        let service = owner.client();
        // Synchronize startup's read callback without starting the board.
        let (tx, rx) = mpsc::channel();
        service
            .0
            .store
            .as_ref()
            .unwrap()
            .send(Request::LoadSummary, tx, Box::new(|| {}))
            .unwrap();
        rx.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
        assert!(!service.started_for_test());
        assert_eq!(service.snapshot().availability, Availability::Unloaded);
        assert!(service.send(ServiceCommand::EnsureStarted));
        barrier(&service);
        assert!(service.started_for_test());
        for _ in 0..3 {
            assert!(service.send(ServiceCommand::EnsureStarted));
        }
        barrier(&service);
        let snapshot = service.snapshot();
        assert_eq!(snapshot.availability, Availability::Available);
        assert_eq!(snapshot.display, Some(RuntimeDisplayState::Hidden(ws)));
        assert_eq!(snapshot.mode, OperationMode::ViewOnly);
        assert_eq!(snapshot.workspaces[0].name, "saved board");
        let (tx, rx) = mpsc::channel();
        service
            .0
            .store
            .as_ref()
            .unwrap()
            .send(Request::LoadSummary, tx, Box::new(|| {}))
            .unwrap();
        rx.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
        let writes: i64 = audit
            .query_row("SELECT count(*) FROM mutation_audit", [], |row| row.get(0))
            .unwrap();
        assert_eq!(writes, 0);
        owner.shutdown_and_join();

        // The admission-only command must never enter the state-command FIFO.
        let inert = RefBoardService::inert();
        inert.send(ServiceCommand::EnsureStarted);
        let admission = inert.0.admission.lock().unwrap();
        let Lifecycle::Dormant(receiver) = &admission.lifecycle else {
            panic!("inert service started")
        };
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn lazy_send_preserves_commands_and_retire_rejects_every_clone() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join(DB_NAME);
        let mut owner = RefBoardProcessOwner::with_store(
            StoreWorker::start_at(path.clone()),
            none(),
            None,
            StartMode::Headless,
            NotificationDuration::Standard,
        );
        let service = owner.client();
        assert!(!service.started_for_test());
        assert!(service.send(ServiceCommand::ApplyHotkeys(none())));
        assert!(!service.started_for_test());
        assert!(service.send(ServiceCommand::CreateWorkspace("accepted".into())));
        assert!(service.started_for_test());
        barrier(&service);
        let clone = service.clone();
        service.retire();
        assert!(!clone.send(ServiceCommand::CreateWorkspace("rejected".into())));
        owner.shutdown_and_join();
        let summary = Store::open_at(&path).unwrap().load_summary().unwrap();
        assert_eq!(summary.workspaces.len(), 1);
        assert_eq!(summary.workspaces[0].name, "accepted");
    }

    #[test]
    fn startup_shown_or_enabled_hotkey_starts_and_none_hidden_stays_dormant() {
        for (shown, keys, expected) in [
            (true, none(), true),
            (
                false,
                Hotkeys {
                    menu: "F13".parse().unwrap(),
                    ..Hotkeys::default()
                },
                true,
            ),
            (false, Hotkeys::default(), false),
            (false, none(), false),
        ] {
            let temp = tempfile::tempdir().unwrap();
            let path = temp.path().join(DB_NAME);
            {
                let mut store = Store::open_at(&path).unwrap();
                let ws = store.create_workspace("board").unwrap();
                store
                    .set_display_state(if shown {
                        DisplayState::Shown(ws.id)
                    } else {
                        DisplayState::Hidden(ws.id)
                    })
                    .unwrap();
            }
            let mut owner = RefBoardProcessOwner::with_store(
                StoreWorker::start_at(path),
                keys,
                None,
                StartMode::Headless,
                NotificationDuration::Standard,
            );
            // A second store request runs after startup's wake callback has made
            // its decision. No sleep or desktop/window creation.
            let (tx, rx) = mpsc::channel();
            owner
                .service
                .0
                .store
                .as_ref()
                .unwrap()
                .send(Request::LoadSummary, tx, Box::new(|| {}))
                .unwrap();
            rx.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
            assert_eq!(owner.service.started_for_test(), expected);
            if expected {
                barrier(&owner.service);
            }
            owner.shutdown_and_join();
        }
    }

    #[test]
    fn board_panic_disables_session_without_restart() {
        let temp = tempfile::tempdir().unwrap();
        let mut owner = RefBoardProcessOwner::with_store(
            StoreWorker::start_at(temp.path().join(DB_NAME)),
            none(),
            None,
            StartMode::Headless,
            NotificationDuration::Standard,
        );
        let service = owner.client();
        service.send(ServiceCommand::Show);
        barrier(&service);
        service.enqueue(Input::Panic);
        let thread = service.0.admission.lock().unwrap().board.take().unwrap();
        thread.join().unwrap();
        assert_eq!(service.snapshot().availability, Availability::Unavailable);
        assert!(
            service
                .drain_notifications()
                .contains(&RefBoardNotification::Unavailable)
        );
        assert!(!service.send(ServiceCommand::Show));
        owner.shutdown_and_join();
    }

    #[test]
    fn shutdown_drains_accepted_display_and_mode_writes() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join(DB_NAME);
        let ws = {
            let mut store = Store::open_at(&path).unwrap();
            let ws = store.create_workspace("board").unwrap().id;
            store.set_display_state(DisplayState::Hidden(ws)).unwrap();
            ws
        };
        let mut owner = RefBoardProcessOwner::with_store(
            StoreWorker::start_at(path.clone()),
            none(),
            None,
            StartMode::Headless,
            NotificationDuration::Standard,
        );
        let service = owner.client();
        service.send(ServiceCommand::Show);
        service.send(ServiceCommand::SetMode(OperationMode::ViewOnly));
        barrier(&service);
        owner.shutdown_and_join();
        let summary = Store::open_at(&path).unwrap().load_summary().unwrap();
        assert_eq!(summary.display_state.resolved(), DisplayState::Shown(ws));
        assert_eq!(summary.operation_mode, OperationMode::ViewOnly);
    }
}

pub(crate) struct RefBoardProcessOwner {
    service: RefBoardService,
    store: Option<StoreWorker>,
}

impl RefBoardProcessOwner {
    pub fn start(
        keys: Hotkeys,
        history: super::image_history::Config,
        border: bool,
        raw: Option<crate::raw::RawDecodeContext>,
        notification_duration: NotificationDuration,
    ) -> Self {
        Self::with_store_history(
            StoreWorker::start(),
            keys,
            raw,
            StartMode::Native,
            notification_duration,
            history,
            border,
        )
    }

    fn with_store(
        store: std::io::Result<StoreWorker>,
        keys: Hotkeys,
        raw: Option<crate::raw::RawDecodeContext>,
        mode: StartMode,
        notification_duration: NotificationDuration,
    ) -> Self {
        Self::with_store_history(
            store,
            keys,
            raw,
            mode,
            notification_duration,
            super::image_history::Config::Disabled,
            true,
        )
    }
    fn with_store_history(
        store: std::io::Result<StoreWorker>,
        keys: Hotkeys,
        raw: Option<crate::raw::RawDecodeContext>,
        mode: StartMode,
        notification_duration: NotificationDuration,
        history: super::image_history::Config,
        border: bool,
    ) -> Self {
        match store {
            Ok(store) => {
                let service = RefBoardService::new(Some(store.client()), keys, raw, mode);
                service.0.admission.lock().unwrap().history = history;
                service.0.border_enabled.store(border, Ordering::Release);
                // Set before the startup read's callback can create the board.
                service.set_notification_duration(notification_duration);
                let (reply, result) = mpsc::channel();
                let wake = service.clone();
                if service
                    .0
                    .store
                    .as_ref()
                    .unwrap()
                    .send(
                        Request::LoadSummary,
                        reply,
                        Box::new(move || {
                            if let Ok(result) = result.try_recv() {
                                wake.startup_summary(result);
                            }
                        }),
                    )
                    .is_err()
                {
                    service.unavailable();
                }
                Self {
                    service,
                    store: Some(store),
                }
            }
            Err(error) => {
                crate::logger::log(format!("[RefBoard] cannot start store: {error}"));
                let service = RefBoardService::inert();
                service.set_notification_duration(notification_duration);
                service.unavailable();
                Self {
                    service,
                    store: None,
                }
            }
        }
    }

    pub fn client(&self) -> RefBoardService {
        self.service.clone()
    }

    pub fn shutdown_and_join(&mut self) {
        self.service.retire();
        let board = self.service.0.admission.lock().unwrap().board.take();
        if let Some(board) = board {
            self.service
                .enqueue(Input::Event(Event::Command(Command::Shutdown)));
            if board.join().is_err() {
                self.service.unavailable();
            }
        }
        // Release any raster/ACK left behind by panic or shutdown before joining
        // preparation. The board receiver has now been dropped.
        if let Some(mut worker) = self.service.0.prepare_worker.lock().unwrap().take() {
            worker.shutdown_and_join();
        }
        if let Some(mut store) = self.store.take() {
            store.shutdown_and_join();
        }
    }
}

impl Drop for RefBoardProcessOwner {
    fn drop(&mut self) {
        self.shutdown_and_join();
    }
}
