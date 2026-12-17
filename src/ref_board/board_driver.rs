//! The production drive/execute path, with only OS effects substituted in tests.
//! In particular, no engine or menu borrow spans the native modal loop.
use super::super::hotkey_runtime::{
    HotkeyRegistrar, MenuEntry, MenuLoop, MenuSelection, Registrations, apply_hotkeys,
    menu_entries, menu_selection,
};
use super::*;
use std::{
    cell::{Cell, RefCell},
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
};

pub(super) trait Platform {
    fn start_capture_read(&self, job: super::super::capture_read::ReadJob, _: &Rc<Driver>) {
        job.finish(Err("Screen capture is unavailable".into()));
    }
    fn show_capture(
        &self,
        _: std::sync::Arc<super::super::capture_pixels::Desktop>,
        _: RequestId,
        _: &Rc<Driver>,
    ) -> Result<(), String> {
        Ok(())
    }
    fn draw_capture(&self, _: Option<super::super::capture_pixels::CaptureRect>) {}
    fn end_capture(&self) {}
    fn capture_input_finished(&self, _: RequestId) {}
    fn hide_capture_feedback(&self) {}
    fn observe_pointer(&self, _driver: &Driver) -> Result<PointerObservation, String> {
        Ok(PointerObservation {
            item: None,
            point: super::super::geometry::Point { x: 0.0, y: 0.0 },
        })
    }
    /// The monitor is resolved from the hint point at effect execution, never
    /// from the item's runtime/saved placement or a later cursor sample.
    fn edge_hint(&self, _hint: Option<(&EdgeHint, &Monitor)>) {}
    fn show_menu(
        &self,
        entries: &[MenuEntry],
        driver: &Rc<Driver>,
        resolve: &mut dyn FnMut(u32) -> MenuSelection,
    ) -> Result<MenuSelection, String>;
    fn show_menu_timed(
        &self,
        entries: &[MenuEntry],
        driver: &Rc<Driver>,
        resolve: &mut dyn FnMut(u32) -> MenuSelection,
        started: Option<std::time::Instant>,
    ) -> Result<MenuSelection, String> {
        super::super::board_perf::capture_menu_opened(started);
        self.show_menu(entries, driver, resolve)
    }
    fn activate_main(&self, target: &MainWindowTarget, _: &Rc<Driver>) -> bool {
        target.activate()
    }
    fn end_menu(&self);
    fn stop(&self);
    fn notices_enabled(&self) -> bool {
        false
    }
    fn keep_notice_on_top(&self) {}
    /// Starts only. The worker receives neither Driver nor platform ownership.
    fn start_clipboard_read(&self, job: super::super::clipboard_read::ReadJob, _: &Rc<Driver>) {
        job.finish(Err("クリップボードに画像がありません".into()));
    }
    fn notice(
        &self,
        _text: &str,
        _anchor: super::super::geometry::Point,
        _work: super::super::geometry::Rect,
        _dpi: u32,
        _lifetime: std::time::Duration,
    ) -> Result<(), String> {
        Ok(())
    }
    fn decode_display(
        &self,
        key: super::super::display_materials::DisplayKey,
        max_long_edge: u32,
        driver: &Driver,
    ) {
        driver.submit_display(key, max_long_edge);
    }
    fn copy_image(
        &self,
        image_hash: ImageHash,
        view: ItemView,
        seq: u64,
        driver: &Rc<Driver>,
        source: NoticeSource,
    ) {
        submit_from(
            &driver.service,
            Request::CopyItem {
                image_hash,
                view,
                seq,
            },
            StoreReply::Copied,
            None,
            source,
        );
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MenuPhase {
    Acquiring,
    Native,
}

#[derive(Clone, Copy)]
struct MenuSession {
    request: RequestId,
    owner: MenuOwner,
    phase: MenuPhase,
}

struct ActiveMenu {
    session: MenuSession,
    read_lifetime: std::sync::Arc<()>,
}

/// The menu and the acquisition's request lifetime have one owner. Returning a
/// copy of its metadata never prolongs acquisition after the menu is canceled.
#[derive(Default)]
struct MenuSlot(RefCell<Option<ActiveMenu>>);
impl MenuSlot {
    fn get(&self) -> Option<MenuSession> {
        self.0.borrow().as_ref().map(|menu| menu.session)
    }
    fn set(&self, session: Option<MenuSession>) {
        let mut slot = self.0.borrow_mut();
        if let (Some(active), Some(session)) = (slot.as_mut(), session) {
            if active.session.request == session.request {
                active.session = session;
                return;
            }
        }
        *slot = session.map(|session| ActiveMenu {
            session,
            read_lifetime: std::sync::Arc::new(()),
        });
    }
    fn read_scope(&self, request: RequestId) -> super::super::capture_read::ReadScope {
        let slot = self.0.borrow();
        let menu = slot
            .as_ref()
            .filter(|menu| menu.session.request == request)
            .expect("menu acquisition owns its matching session");
        super::super::capture_read::ReadScope::Menu(std::sync::Arc::downgrade(&menu.read_lifetime))
    }
}

pub(in crate::ref_board) struct Driver {
    clipboard_reads: super::super::clipboard_read::ReadGate,
    capture_reads: super::super::capture_read::ReadGate,
    menu: MenuSlot,
    pub(super) engine: RefCell<Engine>,
    receiver: RefCell<mpsc::Receiver<Input>>,
    host: RefCell<Box<dyn ItemWindowHost>>,
    screens: RefCell<Box<dyn ScreenSource>>,
    service: RefBoardService,
    registrations: RefCell<Registrations>,
    registrar: RefCell<Box<dyn HotkeyRegistrar>>,
    platform: Box<dyn Platform>,
    panicked: Cell<bool>,
    executing: Cell<bool>,
    effect_results: RefCell<VecDeque<Event>>,
    materials: RefCell<super::super::display_materials::DisplayMaterials>,
}

impl Driver {
    pub fn permanent_border(&self) -> bool {
        self.service.border_enabled()
    }
    pub(super) fn new(
        service: RefBoardService,
        receiver: mpsc::Receiver<Input>,
        host: Box<dyn ItemWindowHost>,
        screens: Box<dyn ScreenSource>,
        registrar: Box<dyn HotkeyRegistrar>,
        platform: Box<dyn Platform>,
    ) -> Rc<Self> {
        let history_owner = service.clone();
        let mut engine = Engine::new();
        engine.history = Box::new(move || history_owner.history_request());
        let capture_owner = service.clone();
        engine.capture_history = Box::new(move || {
            capture_owner.history_request_kind(super::super::image_history::Kind::Capture)
        });
        Rc::new(Self {
            clipboard_reads: Default::default(),
            capture_reads: Default::default(),
            menu: MenuSlot::default(),
            engine: RefCell::new(engine),
            receiver: RefCell::new(receiver),
            host: RefCell::new(host),
            screens: RefCell::new(screens),
            service,
            registrations: RefCell::new(Registrations::default()),
            registrar: RefCell::new(registrar),
            platform,
            panicked: Cell::new(false),
            executing: Cell::new(false),
            effect_results: RefCell::new(VecDeque::new()),
            materials: RefCell::new(super::super::display_materials::DisplayMaterials::default()),
        })
    }

    pub fn hotkey(self: &Rc<Self>, id: usize) {
        if let Some(action) = HotkeyAction::from_id(id) {
            self.dispatch_hotkey(action);
        }
    }
    pub fn dispatch_hotkey(self: &Rc<Self>, action: HotkeyAction) {
        self.service
            .enqueue(Input::Event(Event::Command(action.command())));
        self.drive();
    }
    /// Opaque identity only. The driver performs no native window operations.
    pub fn control_window(&self) -> isize {
        self.service
            .0
            .hwnd
            .load(std::sync::atomic::Ordering::Acquire)
    }
    pub fn menu_owner(&self) -> Option<MenuOwner> {
        self.engine
            .borrow()
            .state
            .as_ref()
            .and_then(|state| match state.modal() {
                ModalState::Open { owner, .. } | ModalState::Closing { owner, .. } => Some(*owner),
                ModalState::None | ModalState::Reject(_) => None,
            })
    }
    pub fn display_changed(self: &Rc<Self>) {
        // A prefetched menu frame must not survive a display reconfiguration.
        // Close this menu through the existing owner, even before native show.
        if self.menu_owner() == Some(MenuOwner::Hotkey) {
            self.dispatch_event(Event::Command(Command::MenuKey));
        }
        let request = self
            .engine
            .borrow()
            .state
            .as_ref()
            .and_then(BoardState::capture_request);
        if let Some(id) = request {
            self.service.enqueue(Input::Event(Event::CaptureCancel(id)));
        }
        self.service.enqueue(Input::RefreshWindows { notify: true });
        self.drive();
    }
    pub fn monitor_for(
        &self,
        window: super::super::geometry::WindowGeometry,
    ) -> Result<Monitor, String> {
        self.screens.borrow_mut().monitor_for(window)
    }
    pub fn monitor_for_editor(
        &self,
        edit: super::super::memo::Edit,
        window: super::super::geometry::WindowGeometry,
    ) -> Result<Monitor, String> {
        let point = {
            let engine = self.engine.borrow();
            let view = engine
                .state
                .as_ref()
                .and_then(|state| state.shown_items().iter().find(|item| item.id == edit.item))
                .map(|item| &item.view);
            view.and_then(|view| super::super::memo::text_point(edit.target, window.rect, view))
        };
        match (edit.target, point) {
            (super::super::memo::Target::Memo, _) => self.monitor_for(window),
            (_, Some(point)) => self.monitor_at(point),
            _ => Err("text mark image unavailable".into()),
        }
    }
    pub fn monitor_at(&self, point: super::super::geometry::Point) -> Result<Monitor, String> {
        self.screens
            .borrow_mut()
            .monitor_for(super::super::geometry::WindowGeometry {
                rect: super::super::geometry::Rect {
                    x: point.x,
                    y: point.y,
                    width: 1.0,
                    height: 1.0,
                },
                scale: 1.0,
            })
    }
    pub fn place_drop_paths(
        self: &Rc<Self>,
        paths: Vec<std::path::PathBuf>,
        point: super::super::geometry::Point,
        monitor: Monitor,
        origin: Origin,
    ) {
        self.service.inspect_drop(paths, point, monitor, origin);
    }
    pub fn place_external(
        self: &Rc<Self>,
        source: PlaceSource,
        position: PlacePosition,
        origin: Origin,
        material: super::super::prepare_worker::PlacementMaterial,
    ) {
        self.place_material(
            PlaceRequest {
                id: self.service.next_request_id(),
                source,
                position,
                origin: Some(origin),
            },
            material,
        );
    }
    fn place_material(
        self: &Rc<Self>,
        request: PlaceRequest,
        material: super::super::prepare_worker::PlacementMaterial,
    ) {
        let source = NoticeSource::placement(&request);
        self.place_material_from(request, material, source);
    }
    fn place_material_from(
        self: &Rc<Self>,
        request: PlaceRequest,
        material: super::super::prepare_worker::PlacementMaterial,
        source: NoticeSource,
    ) {
        // Normal FIFO, not an effect result: input pumped by GetData or a
        // clipboard read must precede the final reducer acceptance.
        self.service.enqueue(
            Input::Service(ServiceCommand::Place {
                request,
                material,
                budget_bytes: super::super::DISPLAY_BUDGET_BYTES,
            })
            .with_notice_source(source),
        );
        self.drive();
    }
    pub fn report_drop_files_skipped(&self, point: super::super::geometry::Point) {
        self.service.notify_from(
            RefBoardNotification::DropFilesSkipped,
            NoticeSource::Placement(point),
        );
    }
    /// Native Z-order fact. Must not borrow the host or reducer: USER32 may
    /// call it during an effect, or before any asynchronous Raised response.
    pub fn keep_notice_on_top(&self) {
        self.platform.keep_notice_on_top();
    }
    pub(super) fn item_for_window(&self, hwnd: isize) -> Option<ItemId> {
        self.host.borrow().item_for_window(hwnd)
    }
    pub fn has_panicked(&self) -> bool {
        self.panicked.get()
    }
    pub fn stopped(&self) -> bool {
        self.panicked.get() || self.engine.borrow().stop
    }
    pub fn fail(&self) {
        if self.panicked.replace(true) {
            return;
        }
        self.service.unavailable();
        self.show_notice(&SourcedNotice {
            notice: RefBoardNotification::Unavailable,
            source: NoticeSource::Background,
        });
        self.platform.end_menu();
        self.platform.stop();
    }

    pub fn report_placement_failure(&self, source: NoticeSource, error: &str) {
        crate::logger::log(format!("[RefBoard] window monitor: {error}"));
        self.service
            .notify_from(RefBoardNotification::PlacementFailed, source);
    }

    fn show_notice(&self, notice: &SourcedNotice) {
        if !self.platform.notices_enabled()
            || self.engine.try_borrow().is_ok_and(|e| {
                e.state
                    .as_ref()
                    .is_some_and(|s| s.capture_session().is_some())
            })
        {
            return;
        }
        let snapshot = self
            .engine
            .try_borrow()
            .ok()
            .map(|engine| engine.snapshot.clone())
            .unwrap_or_else(|| (*self.service.snapshot()).clone());
        let Some(plan) = super::super::notices::plan(
            &notice.notice,
            notice.source,
            &snapshot,
            self.service.main_visible(),
        ) else {
            return;
        };
        let position = (|| {
            let mut screens = self
                .screens
                .try_borrow_mut()
                .map_err(|_| "monitor query in progress".to_string())?;
            if matches!(
                plan.anchor,
                super::super::notices::NoticeAnchor::ShownItem
                    | super::super::notices::NoticeAnchor::Item(_)
            ) && let Some(window) = self.host.try_borrow().ok().and_then(|host| {
                host.current_windows()
                    .into_iter()
                    .find(|window| match plan.anchor {
                        super::super::notices::NoticeAnchor::Item(item) => window.item == item,
                        _ => true,
                    })
            }) {
                let monitor = screens.monitor_for(window.window)?;
                return Ok((
                    super::super::geometry::Point {
                        x: window.window.rect.x,
                        y: window.window.rect.y + window.window.rect.height,
                    },
                    monitor,
                ));
            }
            if let super::super::notices::NoticeAnchor::Point(point) = plan.anchor {
                return Ok((
                    point,
                    screens.monitor_for(super::super::geometry::WindowGeometry {
                        rect: super::super::geometry::Rect {
                            x: point.x,
                            y: point.y,
                            width: 1.0,
                            height: 1.0,
                        },
                        scale: 1.0,
                    })?,
                ));
            }
            let point = screens.cursor_position()?;
            let monitor = screens.cursor_monitor()?;
            Ok::<_, String>((point, monitor))
        })();
        match position {
            Ok((point, monitor)) => {
                if let Err(error) = self.platform.notice(
                    &plan.text,
                    point,
                    monitor.work_area(),
                    monitor.dpi,
                    super::super::notices::lifetime(
                        self.service.notification_duration(),
                        &plan.text,
                    ),
                ) {
                    crate::logger::log(format!("[RefBoard] notice: {error}"));
                }
            }
            Err(error) => crate::logger::log(format!("[RefBoard] notice position: {error}")),
        }
    }

    pub fn drive(self: &Rc<Self>) {
        if self.executing.get() {
            return;
        }
        loop {
            if self.panicked.get() {
                self.host.borrow_mut().discard_draws();
                return;
            }
            if self.engine.borrow().stop {
                self.host.borrow_mut().discard_draws();
                self.platform.end_menu();
                self.platform.stop();
                return;
            }
            let action = { self.engine.borrow_mut().actions.pop_front() };
            if let Some(action) = action {
                self.execute(action);
            } else {
                let pending = {
                    let mut engine = self.engine.borrow_mut();
                    engine.discard_unused_materials();
                    engine.take_pending()
                };
                let input = pending.or_else(|| {
                    let input = self.receiver.borrow_mut().try_recv().ok();
                    if input.is_some() {
                        self.service.input_received();
                    }
                    input
                });
                if let Some(input) = input {
                    self.engine.borrow_mut().accept(input, &self.service);
                } else if self.host.borrow().has_pending_draws() {
                    self.execute(Action::FlushDrawing);
                } else {
                    break;
                }
            }
            if self.panicked.get() {
                self.host.borrow_mut().discard_draws();
                return;
            }
            self.finish_invalid_menu_acquisition();
            let (stop, snapshot) = {
                let engine = self.engine.borrow();
                (engine.stop, engine.snapshot.clone())
            };
            if stop {
                self.host.borrow_mut().discard_draws();
                self.platform.end_menu();
                self.platform.stop();
                return;
            }
            self.service.publish(snapshot);
        }
    }

    /// Only the headless board thread calls this, after drive has drained all
    /// ready work. Never used on a GUI thread or inside a modal loop.
    pub(super) fn receive(&self) -> Result<Input, mpsc::RecvError> {
        let input = self.receiver.borrow_mut().recv()?;
        self.service.input_received();
        Ok(input)
    }
    pub(super) fn accept(&self, input: Input) {
        if self.executing.get() {
            self.service.enqueue(input);
            return;
        }
        self.engine.borrow_mut().accept(input, &self.service);
    }

    pub fn dispatch_event(self: &Rc<Self>, event: Event) {
        self.service.enqueue(Input::Event(event));
        self.drive();
    }
    pub fn memo_failed(&self, edit: super::super::memo::Edit, error: &str) {
        self.post_event(
            Event::MemoFailed {
                session: edit.session,
                error: error.into(),
            }
            .with_notice_source(NoticeSource::Item(edit.item)),
        );
    }
    pub fn post_memo_finished(&self, edit: super::super::memo::Edit, text: Option<String>) {
        self.post_event(
            Event::MemoFinished {
                session: edit.session,
                text,
            }
            .with_notice_source(NoticeSource::Item(edit.item)),
        );
    }
    /// EDIT callbacks only publish; never inline-drive from focus notification.
    pub fn post_event(&self, event: Event) {
        self.service.enqueue(Input::Event(event));
    }
    pub fn post_capture_input_finished(&self, request: RequestId) {
        self.service.enqueue(Input::CaptureInputFinished(request));
    }

    /// Call only for window events synchronously caused by a host operation.
    /// User input stays in the FIFO; EDIT callbacks must use post_event.
    pub fn window_event(self: &Rc<Self>, event: Event) {
        if let Event::DpiChanged { monitor, .. } = &event {
            let resolved = self.resolve_grip_metrics(monitor.dpi);
            if self.executing.get() {
                self.effect_results.borrow_mut().push_back(resolved);
            } else {
                self.service.enqueue(Input::Event(resolved));
            }
        }
        if self.executing.get() {
            self.effect_results.borrow_mut().push_back(event);
        } else {
            self.dispatch_event(event);
        }
    }
    pub fn grip_metrics(&self, dpi: u32) -> super::super::geometry::GripMetrics {
        self.engine
            .borrow()
            .state
            .as_ref()
            .map(|state| state.grip_metrics(dpi))
            .unwrap_or_else(|| super::super::geometry::GripMetrics::assumed(dpi))
    }

    fn resolve_grip_metrics(&self, dpi: u32) -> Event {
        // Native calls never span a reducer borrow. Publish ahead of the DPI
        // or monitor result; all input and drawing consume the adopted value.
        let metrics = self.screens.borrow_mut().grip_metrics(dpi);
        Event::GripMetricsResolved { dpi, metrics }
    }
    pub fn cursor_for(&self, item: ItemId, point: super::super::geometry::Point) -> CursorKind {
        if self.panicked.get() || self.executing.get() {
            return CursorKind::Arrow;
        }
        self.engine
            .try_borrow()
            .ok()
            .and_then(|engine| {
                engine
                    .state
                    .as_ref()
                    .map(|state| state.cursor_for(item, point))
            })
            .unwrap_or_default()
    }
    pub fn press_activates(&self, item: ItemId, button: PointerButton) -> bool {
        if self.panicked.get() || self.executing.get() {
            return false;
        }
        self.engine
            .try_borrow()
            .ok()
            .and_then(|engine| {
                engine
                    .state
                    .as_ref()
                    .map(|state| state.press_activates(item, button))
            })
            .unwrap_or(false)
    }
    pub fn accepts_external_input(&self, kind: ExternalInputKind) -> Option<Origin> {
        if self.panicked.get()
            || self.executing.get()
            || self
                .service
                .0
                .queued_inputs
                .load(std::sync::atomic::Ordering::Acquire)
                != 0
        {
            return None;
        }
        let engine = self.engine.try_borrow().ok()?;
        if !engine.pending.is_empty() || !engine.actions.is_empty() {
            return None;
        }
        engine.state.as_ref()?.accepts_external_input(kind)
    }

    fn apply_result(&self, event: Event) {
        // The previous transition's continuation/effects stay behind every
        // effect-result transition, including effects produced by that result.
        let mut engine = self.engine.borrow_mut();
        let tail = std::mem::take(&mut engine.actions);
        engine.accept(Input::Event(event), &self.service);
        engine.actions.extend(tail);
    }

    fn execute(self: &Rc<Self>, action: Action) {
        let (action, source) = action.into_source();
        // A native menu pumps this Driver recursively, exactly like OpenMenu.
        // Never enter it under the synchronous-effect executing guard.
        let action = match action {
            Action::CaptureRead {
                id,
                menu: true,
                started,
                result,
            } => {
                let Some(menu) = self
                    .menu
                    .get()
                    .filter(|menu| menu.request == id && menu.phase == MenuPhase::Acquiring)
                else {
                    return;
                };
                if !self
                    .engine
                    .borrow()
                    .state
                    .as_ref()
                    .is_some_and(BoardState::menu_capture_is_current)
                {
                    self.finish_menu(id);
                    return;
                }
                let desktop = result
                    .map_err(|error| {
                        crate::logger::log(format!("[RefBoard] capture menu: {error}"));
                        self.service.notify_from(
                            RefBoardNotification::PreparationFailed(error.clone()),
                            NoticeSource::Board,
                        );
                        error
                    })
                    .ok();
                self.open_menu(menu, desktop, started);
                return;
            }
            action => action,
        };
        if let Action::Effect(Effect::OpenMenu(owner)) = action {
            if self.host.borrow().has_pending_draws() {
                // Replay this continuation after flush results and their effects;
                // it checks dirty again before entering the native modal loop.
                self.engine
                    .borrow_mut()
                    .actions
                    .push_front(Action::Effect(Effect::OpenMenu(owner)).with_notice_source(source));
                self.execute(Action::FlushDrawing.with_notice_source(source));
                return;
            }
            let menu = MenuSession {
                request: self.service.next_request_id(),
                owner,
                phase: if owner == MenuOwner::Hotkey {
                    MenuPhase::Acquiring
                } else {
                    MenuPhase::Native
                },
            };
            self.menu.set(Some(menu));
            if owner == MenuOwner::Hotkey {
                self.start_capture_read(menu.request, true, NoticeSource::Board);
            } else {
                self.open_menu(menu, None, None);
            }
            return;
        }
        self.executing.set(true);
        struct Executing<'a>(&'a Cell<bool>);
        impl Drop for Executing<'_> {
            fn drop(&mut self) {
                self.0.set(false);
            }
        }
        let guard = Executing(&self.executing);
        self.execute_inner(action, source);
        if let Some(failure) = self.host.borrow_mut().take_failure() {
            crate::logger::log(format!(
                "[RefBoard] {}: HRESULT/Win32=0x{:08X}",
                failure.operation, failure.code as u32
            ));
            self.effect_results
                .borrow_mut()
                .push_back(Event::RenderingFailed(failure.kind));
        }
        drop(guard);
        let results = std::mem::take(&mut *self.effect_results.borrow_mut());
        // Each result's transition/effects finishes before the next result.
        let mut engine = self.engine.borrow_mut();
        let tail = std::mem::take(&mut engine.actions);
        engine.actions.extend(results.into_iter().map(|event| {
            let source = if matches!(event.unsourced(), Event::RenderingFailed(_)) {
                NoticeSource::Background
            } else {
                source
            };
            Action::Result(event.with_notice_source(source))
        }));
        engine.actions.extend(tail);
    }

    fn execute_inner(self: &Rc<Self>, action: Action, source: NoticeSource) {
        match action {
            Action::MenuReadClosed(request) => {
                if let Some(menu) = self
                    .menu
                    .get()
                    .filter(|menu| menu.request == request && menu.phase == MenuPhase::Acquiring)
                {
                    self.menu.set(None);
                    self.effect_results
                        .borrow_mut()
                        .push_back(Event::MenuClosed(menu.owner));
                }
            }
            Action::CaptureInputFinished(request) => self.platform.capture_input_finished(request),
            Action::CaptureRead {
                id,
                menu: false,
                result,
                ..
            } => {
                if self
                    .engine
                    .borrow()
                    .state
                    .as_ref()
                    .and_then(BoardState::capture_request)
                    != Some(id)
                {
                    return;
                }
                match result {
                    Ok(desktop) => {
                        if let Err(error) = desktop.validate() {
                            self.capture_failure(id, error);
                            return;
                        }
                        let outputs = desktop.outputs.iter().map(|o| o.rect).collect();
                        if self.service.0.preparation.store_capture(id, desktop) {
                            self.effect_results
                                .borrow_mut()
                                .push_back(Event::CaptureReady {
                                    request: id,
                                    outputs,
                                });
                        }
                    }
                    Err(error) => self.capture_failure(id, error),
                }
            }
            Action::CaptureRead { menu: true, .. } => unreachable!(),
            Action::PrepareCapture {
                request,
                origin,
                output,
                rect,
                history,
            } => {
                if self
                    .engine
                    .borrow()
                    .state
                    .as_ref()
                    .and_then(BoardState::capture_request)
                    != Some(request)
                {
                    return;
                }
                // Query an integer pixel inside the half-open selection. A
                // fractional center at its final pixel must not round across
                // the monitor edge when NativeScreens builds its RECT.
                let point = super::super::geometry::Point {
                    x: (f64::from(rect.x) + f64::from(rect.width) / 2.0).floor(),
                    y: (f64::from(rect.y) + f64::from(rect.height) / 2.0).floor(),
                };
                let monitor = match self.monitor_at(point) {
                    Ok(m) => m,
                    Err(error) => {
                        self.capture_failure(request, error);
                        return;
                    }
                };
                let position = PlacePosition::Capture {
                    rect: super::super::geometry::Rect {
                        x: f64::from(rect.x),
                        y: f64::from(rect.y),
                        width: f64::from(rect.width),
                        height: f64::from(rect.height),
                    },
                    monitor,
                };
                if let Some(material) = self
                    .service
                    .0
                    .preparation
                    .capture_material(request, output, rect, history)
                {
                    self.place_material_from(
                        PlaceRequest {
                            id: request,
                            source: PlaceSource::Capture,
                            origin: Some(origin),
                            position,
                        },
                        material,
                        source,
                    );
                } else {
                    self.capture_failure(request, "Captured pixels are unavailable".into());
                }
            }
            Action::Effect(Effect::ReserveCapture) => {
                self.effect_results
                    .borrow_mut()
                    .push_back(Event::Command(Command::BeginCapture {
                        request: self.service.next_request_id(),
                        preloaded: false,
                    }))
            }
            Action::Effect(Effect::SuspendCaptureFeedback) => self.platform.hide_capture_feedback(),
            Action::Effect(Effect::NotifyCaptureFailure(error)) => self
                .service
                .notify_from(RefBoardNotification::PreparationFailed(error), source),
            Action::Effect(Effect::AcquireDesktop { request, preloaded }) => {
                let reply = self.service.reply();
                if !self
                    .service
                    .0
                    .preparation
                    .begin_capture(request, move |id| {
                        reply.enqueue(Input::Event(Event::PasteFinished(id)));
                    })
                {
                    self.capture_failure(request, "Cannot begin screen capture".into());
                    return;
                }
                if preloaded {
                    let desktop = self.engine.borrow_mut().capture_seeds.remove(&request.0);
                    self.accept(Input::CaptureRead {
                        id: request,
                        menu: false,
                        started: None,
                        result: desktop.ok_or_else(|| "No captured desktop is available".into()),
                    });
                } else {
                    self.start_capture_read(request, false, source);
                }
            }
            Action::Effect(Effect::ShowCapture(request)) => {
                if let Some(desktop) = self.service.0.preparation.capture_desktop(request) {
                    if let Err(error) = self.platform.show_capture(desktop, request, self) {
                        self.capture_failure(request, error);
                    }
                }
            }
            Action::Effect(Effect::DrawCapture(rect)) => self.platform.draw_capture(rect),
            Action::Effect(Effect::EndCapture) => self.platform.end_capture(),
            Action::FlushDrawing => self.host.borrow_mut().flush_draws(self),
            Action::RedrawItems => self.host.borrow_mut().redraw_items(),
            Action::Effect(Effect::HitMark {
                item,
                point,
                revision,
            }) => {
                let index = self.host.borrow().hit_mark(item, point, revision);
                self.effect_results.borrow_mut().push_back(Event::MarkHit {
                    item,
                    revision,
                    index,
                });
            }
            Action::Effect(Effect::BeginMemoEdit { edit, text }) => {
                let window = self
                    .host
                    .borrow()
                    .current_windows()
                    .into_iter()
                    .find(|window| window.item == edit.item);
                let monitor = window
                    .ok_or_else(|| "memo image window unavailable".to_string())
                    .and_then(|window| self.monitor_for_editor(edit, window.window));
                match monitor {
                    Ok(monitor) => self.host.borrow_mut().begin_memo(edit, text, monitor, self),
                    Err(error) => {
                        crate::logger::log(format!("[RefBoard] memo monitor: {error}"));
                        self.effect_results
                            .borrow_mut()
                            .push_back(Event::MemoFailed {
                                session: edit.session,
                                error,
                            });
                    }
                }
            }
            Action::Effect(Effect::NotifyMemoFailure { error }) => self
                .service
                .notify_from(RefBoardNotification::PreparationFailed(error), source),
            Action::ClipboardRead(read) => {
                let id = read.request.id;
                let current = self
                    .engine
                    .borrow()
                    .state
                    .as_ref()
                    .and_then(BoardState::paste_request);
                if current != Some(id) || read.token.ensure_current().is_err() {
                    crate::logger::log(format!(
                        "[RefBoard] stale clipboard completion skipped: {id:?}"
                    ));
                    self.service.0.preparation.release_clipboard(id);
                    if current == Some(id) {
                        self.effect_results
                            .borrow_mut()
                            .push_back(Event::PasteFinished(id));
                    }
                    return;
                }
                match read.result {
                    Ok(Some(material)) => self.place_material_from(read.request, material, source),
                    Ok(None) => self
                        .effect_results
                        .borrow_mut()
                        .push_back(Event::PasteFinished(id)),
                    Err(error) => {
                        crate::logger::log(format!("[RefBoard] read clipboard: {error}"));
                        self.service
                            .notify_from(RefBoardNotification::PreparationFailed(error), source);
                        self.effect_results
                            .borrow_mut()
                            .push_back(Event::PasteFinished(id));
                    }
                }
            }
            Action::Effect(Effect::CollectPointer) => match self.platform.observe_pointer(self) {
                Ok(pointer) => self
                    .effect_results
                    .borrow_mut()
                    .push_back(Event::PointerObserved(pointer)),
                Err(error) => crate::logger::log(format!("[RefBoard] pointer survey: {error}")),
            },
            Action::Effect(Effect::SetEdgeHint(hint)) => {
                if let Some(hint) = hint {
                    let monitor = self.screens.borrow_mut().monitor_for(
                        super::super::geometry::WindowGeometry {
                            rect: super::super::geometry::Rect {
                                x: hint.point.x,
                                y: hint.point.y,
                                width: 1.0,
                                height: 1.0,
                            },
                            scale: 1.0,
                        },
                    );
                    // No ScreenSource/engine/host borrow spans native display.
                    match monitor {
                        Ok(monitor) => self.platform.edge_hint(Some((&hint, &monitor))),
                        Err(error) => {
                            crate::logger::log(format!("[RefBoard] hint monitor: {error}"));
                            self.platform.edge_hint(None);
                        }
                    }
                } else {
                    self.platform.edge_hint(None);
                }
            }
            Action::Effect(Effect::ItemAdded) => self.service.item_added(),
            Action::WithNoticeSource(..) => unreachable!(),
            Action::DropPathsReady(batch) => {
                if batch.skipped {
                    self.report_drop_files_skipped(batch.point);
                }
                for (index, path) in batch.paths.into_iter().enumerate() {
                    let point = super::super::drop_input::staggered_point(
                        batch.point,
                        index,
                        batch.monitor.dpi,
                    );
                    self.place_external(
                        PlaceSource::Drop,
                        PlacePosition::Drop {
                            point,
                            monitor: batch.monitor.clone(),
                        },
                        batch.origin,
                        super::super::prepare_worker::PlacementMaterial::file(path),
                    );
                }
            }
            Action::Notice(notice) => self.show_notice(&notice),
            Action::CopyImage {
                image_hash,
                view,
                seq,
            } => self
                .platform
                .copy_image(image_hash, view, seq, self, source),
            Action::Result(event) => self.apply_result(event),
            Action::Display(key, result) => {
                use super::super::display_materials::MaterialStatus;
                if matches!(result, Err(WorkerError::Unavailable | WorkerError::Stopped)) {
                    self.fail();
                    return;
                }
                let image = match result {
                    Ok(Response::DisplayImage(image)) => image,
                    other => {
                        crate::logger::log(format!(
                            "[RefBoard] display image {}: {other:?}",
                            key.hash
                        ));
                        None
                    }
                };
                let valid = image.is_some();
                if self.materials.borrow_mut().complete(key, valid) {
                    self.host.borrow_mut().material(
                        key.hash,
                        if valid {
                            MaterialStatus::Ready
                        } else {
                            MaterialStatus::Failed
                        },
                        image,
                    );
                }
                self.sync_materials();
            }
            Action::RefreshWindows { notify } => {
                self.refresh_windows(notify);
                let origin = self
                    .engine
                    .borrow()
                    .state
                    .as_ref()
                    .and_then(BoardState::origin);
                if let Some(origin) = origin {
                    self.refresh_item_monitors(origin);
                }
            }
            Action::RefreshItemMonitors(origin) => self.refresh_item_monitors(origin),
            Action::Store(request, kind) => submit_from(&self.service, request, kind, None, source),
            Action::Loaded(workspace, ticket, items) => {
                self.host.borrow_mut().loaded(workspace, ticket, &items)
            }
            Action::Hotkeys(keys) => {
                let mut snapshot = { self.engine.borrow().snapshot.clone() };
                apply_hotkeys(
                    keys,
                    &mut self.registrations.borrow_mut(),
                    &mut **self.registrar.borrow_mut(),
                    &mut snapshot,
                    &self.service,
                    source,
                );
                self.engine.borrow_mut().snapshot.hotkeys = snapshot.hotkeys;
            }
            Action::Effect(effect) if execute_store_effect_from(&self.service, &effect, source) => {
            }
            Action::Effect(Effect::PreparePlacement(placement)) => {
                let material = { self.engine.borrow_mut().take_material(&placement) };
                if let Some((material, budget)) = material {
                    self.service.prepare(placement, material, budget);
                } else if matches!(
                    placement.request.source,
                    PlaceSource::Paste | PlaceSource::Capture
                ) {
                    self.effect_results
                        .borrow_mut()
                        .push_back(Event::PasteFinished(placement.request.id));
                }
            }
            Action::Effect(Effect::StorePreparedPlacement(request)) => {
                let result = { self.engine.borrow_mut().take_prepared(request) };
                if let Some(result) = result {
                    prepared(&self.service, result);
                } else {
                    self.effect_results
                        .borrow_mut()
                        .push_back(Event::PasteFinished(request));
                }
            }
            Action::Effect(Effect::CancelPreparation) => {
                self.service.0.preparation.cancel(false);
                self.engine.borrow_mut().cancel_preparation();
            }
            Action::Effect(Effect::DrainStoreAndStop) => self.engine.borrow_mut().stop = true,
            Action::Effect(Effect::Notify(Notification::ChangesStopped)) => self
                .service
                .notify_from(RefBoardNotification::ChangesStopped, source),
            Action::Effect(Effect::Notify(notice)) => self
                .service
                .notify_from(RefBoardNotification::Board(notice), source),
            Action::Effect(Effect::DispatchDeferred(events)) => {
                self.engine.borrow_mut().prepend_deferred(events)
            }
            Action::Effect(Effect::OpenMenu(_)) => unreachable!(),
            Action::Effect(Effect::CloseMenu(owner)) => {
                if let Some(menu) = self.menu.get().filter(|menu| menu.owner == owner) {
                    match menu.phase {
                        MenuPhase::Acquiring => {
                            self.menu.set(None);
                            self.effect_results
                                .borrow_mut()
                                .push_back(Event::MenuClosed(owner));
                        }
                        MenuPhase::Native => self.platform.end_menu(),
                    }
                }
            }
            Action::Effect(Effect::ReleaseClipboard(request)) => {
                self.service.0.preparation.release_clipboard(request)
            }
            Action::Effect(Effect::CollectItemMonitors(origin)) => {
                self.refresh_item_monitors(origin)
            }
            Action::Effect(Effect::CollectPlacement { item, kind }) => {
                let window = {
                    self.engine.borrow().state.as_ref().and_then(|state| {
                        state
                            .shown_items()
                            .iter()
                            .find(|shown| shown.id == item)
                            .map(|shown| shown.window)
                    })
                };
                if let Some(window) = window {
                    match self.screens.borrow_mut().monitor_for(window) {
                        Ok(monitor) => self.effect_results.borrow_mut().push_back(Event::Command(
                            Command::SaveCurrentPlacement {
                                item,
                                monitor,
                                kind,
                            },
                        )),
                        Err(error) => {
                            crate::logger::log(format!("[RefBoard] collect placement: {error}"));
                            self.service
                                .notify_from(RefBoardNotification::PlacementFailed, source);
                        }
                    }
                }
            }
            Action::ReadClipboard {
                request,
                origin,
                position,
                history,
            } => {
                if self
                    .engine
                    .borrow()
                    .state
                    .as_ref()
                    .and_then(BoardState::paste_request)
                    != Some(request)
                {
                    crate::logger::log(format!(
                        "[RefBoard] stale clipboard read skipped: {request:?}"
                    ));
                    return;
                }
                let reply = self.service.reply();
                if !self
                    .service
                    .0
                    .preparation
                    .begin_clipboard(request, move |id| {
                        reply.enqueue(Input::Event(Event::PasteFinished(id)));
                    })
                {
                    self.effect_results
                        .borrow_mut()
                        .push_back(Event::PasteFinished(request));
                    return;
                }
                let request = PlaceRequest {
                    id: request,
                    source: PlaceSource::Paste,
                    position,
                    origin: Some(origin),
                };
                let completion = super::super::clipboard_read::Completion {
                    history,
                    request,
                    token: self.service.0.preparation.token(),
                    control: self.service.0.preparation.clone(),
                    reply: self.service.reply(),
                    source,
                };
                if let Some(permit) = self.clipboard_reads.acquire() {
                    self.platform.start_clipboard_read(
                        super::super::clipboard_read::ReadJob::new(completion, permit),
                        self,
                    );
                } else {
                    completion.finish(Err("clipboard reader is still occupied".into()));
                }
            }
            Action::Effect(Effect::CopyImage { .. }) => {
                unreachable!("copy reservation belongs to transition admission")
            }
            Action::Effect(Effect::CollectClipboard(origin)) => {
                let request = self.service.next_request_id();
                let position = {
                    let mut screens = self.screens.borrow_mut();
                    screens.cursor_position().and_then(|point| {
                        screens
                            .cursor_monitor()
                            .map(|monitor| PlacePosition::Drop { point, monitor })
                    })
                };
                match position {
                    Ok(position) => self.effect_results.borrow_mut().push_back(Event::Command(
                        Command::ReadClipboard {
                            request,
                            origin,
                            position,
                        },
                    )),
                    Err(error) => {
                        crate::logger::log(format!("[RefBoard] clipboard position: {error}"));
                        self.service
                            .notify_from(RefBoardNotification::PlacementFailed, source);
                    }
                }
            }
            Action::Effect(Effect::CollectArrangement(context)) => {
                let command = collect_arrangement(
                    context,
                    &**self.host.borrow(),
                    &mut **self.screens.borrow_mut(),
                );
                match command {
                    Ok(command) => self
                        .effect_results
                        .borrow_mut()
                        .push_back(Event::Command(command)),
                    Err(error) => {
                        crate::logger::log(format!("[RefBoard] collect windows: {error}"));
                        self.service
                            .notify_from(RefBoardNotification::PlacementFailed, source);
                    }
                }
            }
            Action::Effect(effect) => {
                let notification = matches!(effect, Effect::CreateWindows { .. });
                let created = matches!(
                    effect,
                    Effect::CreateWindows { .. } | Effect::CreateItemWindow { .. }
                );
                let closed = matches!(effect, Effect::CloseAllItems);
                let material_change = matches!(
                    effect,
                    Effect::CreateWindows { .. }
                        | Effect::CreateItemWindow { .. }
                        | Effect::CloseItem(_)
                        | Effect::ApplyZOrder(_)
                );
                if closed {
                    self.materials.borrow_mut().close_all();
                }
                if matches!(
                    effect,
                    Effect::CreateWindows { .. }
                        | Effect::CreateItemWindow { .. }
                        | Effect::ApplyZOrder(_)
                        | Effect::ApplyTopmost(_)
                        | Effect::ReapplyTopmost
                        | Effect::BringToFront
                ) {
                    let order = self
                        .engine
                        .borrow()
                        .state
                        .as_ref()
                        .map(BoardState::z_order)
                        .unwrap_or_default();
                    self.host.borrow_mut().order(&order);
                }
                self.host.borrow_mut().execute(&effect, self);
                if matches!(effect, Effect::ApplyMode(OperationMode::ViewOnly)) {
                    self.service
                        .notify_from(RefBoardNotification::ViewOnly, source);
                }
                if closed {
                    self.engine.borrow_mut().windows_closed();
                }
                if material_change {
                    self.sync_materials();
                }
                self.refresh_windows(notification);
                if created {
                    let mut engine = self.engine.borrow_mut();
                    if let Some(origin) = engine.state.as_ref().and_then(BoardState::origin) {
                        // execute prepends synchronous results before this
                        // continuation, including any DPI-induced SetWindow.
                        engine
                            .actions
                            .push_front(Action::RefreshItemMonitors(origin));
                    }
                }
            }
        }
    }

    fn sync_materials(&self) {
        let items = self
            .engine
            .borrow()
            .state
            .as_ref()
            .map(|state| state.shown_items().to_vec())
            .unwrap_or_default();
        let limit = self.host.borrow().maximum_bitmap_size();
        let changes = self.materials.borrow_mut().reconcile(&items, limit);
        for (hash, status) in changes {
            self.host.borrow_mut().material(hash, status, None);
        }
        let request = self.materials.borrow_mut().take_request();
        if let Some((key, max_long_edge)) = request {
            self.platform.decode_display(key, max_long_edge, self);
        }
    }

    fn submit_display(&self, key: super::super::display_materials::DisplayKey, max_long_edge: u32) {
        let Some(store) = &self.service.0.store else {
            self.materials.borrow_mut().complete(key, false);
            self.host.borrow_mut().material(
                key.hash,
                super::super::display_materials::MaterialStatus::Failed,
                None,
            );
            return;
        };
        let (reply, result) = mpsc::channel();
        let service = self.service.clone();
        if let Err(error) = store.send(
            Request::DecodeDisplay {
                hash: key.hash,
                max_long_edge,
            },
            reply,
            Box::new(move || {
                if let Ok(result) = result.try_recv() {
                    service.enqueue(Input::Display { key, result });
                }
            }),
        ) {
            self.service.enqueue(Input::Display {
                key,
                result: Err(error),
            });
        }
    }

    fn refresh_item_monitors(&self, origin: Origin) {
        if self
            .engine
            .borrow()
            .state
            .as_ref()
            .and_then(BoardState::origin)
            != Some(origin)
        {
            return;
        }
        let windows = self.host.borrow().current_windows();
        let mut monitors = Vec::with_capacity(windows.len());
        let mut resolved_dpis = std::collections::HashSet::new();
        for window in windows {
            let monitor = self.screens.borrow_mut().monitor_for(window.window);
            match monitor {
                Ok(monitor) => {
                    if resolved_dpis.insert(monitor.dpi) {
                        let resolved = self.resolve_grip_metrics(monitor.dpi);
                        self.effect_results.borrow_mut().push_back(resolved);
                    }
                    monitors.push((window.item, monitor));
                }
                Err(error) => {
                    crate::logger::log(format!("[RefBoard] current item monitor: {error}"))
                }
            }
        }
        self.effect_results
            .borrow_mut()
            .push_back(Event::MonitorsResolved { origin, monitors });
    }

    fn refresh_windows(&self, notify: bool) {
        let survey = survey_windows(&**self.host.borrow(), &mut **self.screens.borrow_mut());
        match survey {
            Ok((windows, monitors)) => {
                self.engine
                    .borrow_mut()
                    .refresh_windows(&windows, &monitors, notify, &self.service)
            }
            Err(error) => crate::logger::log(format!("[RefBoard] survey windows: {error}")),
        }
    }

    fn start_capture_read(self: &Rc<Self>, id: RequestId, menu: bool, source: NoticeSource) {
        let completion = super::super::capture_read::Completion {
            id,
            scope: if menu {
                self.menu.read_scope(id)
            } else {
                super::super::capture_read::ReadScope::Capture
            },
            source,
            started: super::super::board_perf::enabled().then(std::time::Instant::now),
            token: self.service.0.preparation.token(),
            reply: self.service.reply(),
        };
        if let Some(permit) = self.capture_reads.acquire() {
            self.platform.start_capture_read(
                super::super::capture_read::ReadJob::new(completion, permit),
                self,
            );
        } else {
            completion.finish(Err("Screen capture worker is still active".into()));
        }
    }
    fn capture_failure(&self, id: RequestId, error: String) {
        crate::logger::log(format!("[RefBoard] capture: {error}"));
        self.effect_results
            .borrow_mut()
            .push_back(Event::CaptureFailed { request: id, error });
    }
    fn finish_menu(&self, request: RequestId) {
        if let Some(menu) = self.menu.get().filter(|menu| menu.request == request) {
            self.menu.set(None);
            self.accept(Input::Event(Event::MenuClosed(menu.owner)));
        }
    }

    fn finish_invalid_menu_acquisition(&self) {
        let Some(menu) = self
            .menu
            .get()
            .filter(|menu| menu.phase == MenuPhase::Acquiring)
        else {
            return;
        };
        let externally_closed = self.engine.borrow().state.as_ref().is_some_and(|state| {
            matches!(state.modal(), ModalState::Open { .. }) && !state.menu_capture_is_current()
        });
        if externally_closed {
            // Deferred external exits must not wait for a worker whose native
            // menu does not exist yet. The ReadJob keeps its physical permit.
            self.finish_menu(menu.request);
        }
    }

    fn open_menu(
        self: &Rc<Self>,
        mut menu: MenuSession,
        desktop: Option<std::sync::Arc<super::super::capture_pixels::Desktop>>,
        started: Option<std::time::Instant>,
    ) {
        let owner = menu.owner;
        self.refresh_windows(false);
        let mut snapshot = { self.engine.borrow().snapshot.clone() };
        if owner == MenuOwner::Hotkey && desktop.is_none() {
            snapshot.capture_available = false;
        }
        let entries = match owner {
            MenuOwner::Hotkey => menu_entries(&snapshot),
            MenuOwner::Item { item, .. } => self
                .engine
                .borrow()
                .state
                .as_ref()
                .map(|state| state.item_menu_entries(item, &snapshot.workspaces))
                .unwrap_or_default(),
        };
        if entries.is_empty() {
            self.finish_menu(menu.request);
            return;
        }
        menu.phase = MenuPhase::Native;
        self.menu.set(Some(menu));
        let result = DriverMenu(self, NoticeSource::menu(owner), started)
            .show(&entries, &mut |id| menu_selection(&entries, id));
        // Pumped input and channel replies precede the menu's selection, even
        // if the last wake was still queued when the native loop returned.
        self.drive();
        if self.panicked.get() {
            return;
        }
        if !self
            .menu
            .get()
            .is_some_and(|current| current.request == menu.request)
        {
            return;
        }
        let capture_selection_valid = self
            .engine
            .borrow()
            .state
            .as_ref()
            .is_some_and(BoardState::menu_capture_is_current);
        match result {
            Ok(MenuSelection::Board(Command::CaptureRegion)) => {
                if let Some(desktop) = desktop.filter(|_| capture_selection_valid) {
                    self.accept(Input::MenuCapture {
                        request: self.service.next_request_id(),
                        desktop,
                    });
                }
            }
            Ok(MenuSelection::Board(command)) => {
                self.accept(Input::Event(
                    Event::Command(command).with_notice_source(NoticeSource::menu(owner)),
                ));
            }
            Ok(MenuSelection::OpenMain(_) | MenuSelection::None) => {}
            Err(error) => crate::logger::log(format!("[RefBoard] menu: {error}")),
        }
        self.finish_menu(menu.request);
    }

    pub fn request_open_main(self: &Rc<Self>, kind: super::super::service::OpenMain) {
        self.service
            .request_open_main_with(kind, |target| self.platform.activate_main(target, self));
    }

    pub fn cleanup(self: &Rc<Self>) {
        self.menu.set(None);
        self.platform.end_capture();
        self.host.borrow_mut().discard_draws();
        self.service.0.preparation.cancel(true);
        let release_mouse_capture = {
            let mut engine = self.engine.borrow_mut();
            if let Some(edit) = engine.state.as_ref().and_then(BoardState::memo_edit) {
                engine.accept(
                    Input::Event(Event::MemoFinished {
                        session: edit.session,
                        text: None,
                    }),
                    &self.service,
                );
            }
            if let Some(click) = engine.state.as_ref().and_then(BoardState::memo_click) {
                engine.accept(
                    Input::Event(Event::CaptureLost { token: click.token }),
                    &self.service,
                );
            }
            if let Some(request) = engine.state.as_ref().and_then(BoardState::resource_request) {
                engine.accept(Input::Event(Event::PasteFinished(request)), &self.service);
            }
            engine.cancel_preparation();
            // Discard ordinary work, but perform the reducer's native mouse
            // capture teardown before CloseAllItems destroys its HWND owner.
            let release = engine.actions.drain(..).any(|action| {
                matches!(
                    action.into_source().0,
                    Action::Effect(Effect::ReleaseCapture)
                )
            });
            engine.pending.clear();
            release
        };
        if release_mouse_capture {
            // ReleaseCapture may synchronously reenter WndProc while the host
            // is borrowed. Use the production execute guard for this teardown.
            self.execute(Action::Effect(Effect::ReleaseCapture));
            self.engine.borrow_mut().actions.clear();
        }
        self.registrations
            .borrow_mut()
            .clear(&mut **self.registrar.borrow_mut());
        let _ = catch_unwind(AssertUnwindSafe(|| {
            self.host.borrow_mut().effect(&Effect::CloseAllItems)
        }));
    }
}

struct DriverMenu<'a>(&'a Rc<Driver>, NoticeSource, Option<std::time::Instant>);
impl MenuLoop for DriverMenu<'_> {
    fn show(
        &mut self,
        entries: &[MenuEntry],
        resolve: &mut dyn FnMut(u32) -> MenuSelection,
    ) -> Result<MenuSelection, String> {
        let result = self
            .0
            .platform
            .show_menu_timed(entries, self.0, resolve, self.2);
        if result.is_err() {
            self.0
                .service
                .notify_from(RefBoardNotification::MenuFailed, self.1);
        }
        result
    }
}

#[cfg(any(test, not(windows)))]
pub(super) struct HeadlessPlatform;
#[cfg(any(test, not(windows)))]
impl Platform for HeadlessPlatform {
    fn show_menu(
        &self,
        _: &[MenuEntry],
        _: &Rc<Driver>,
        resolve: &mut dyn FnMut(u32) -> MenuSelection,
    ) -> Result<MenuSelection, String> {
        Ok(resolve(0))
    }
    fn end_menu(&self) {}
    fn stop(&self) {}
}
#[cfg(any(test, not(windows)))]
pub(super) struct HeadlessRegistrar;
#[cfg(any(test, not(windows)))]
impl HotkeyRegistrar for HeadlessRegistrar {
    fn unregister(&mut self, _: i32) {}
    fn register(&mut self, _: i32, _: u32, _: u32) -> Result<(), u32> {
        Ok(())
    }
}

#[cfg(test)]
#[path = "board_driver_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "board_contract_tests.rs"]
mod contracts;

#[cfg(test)]
pub(crate) fn border_fixture_for_test() -> (
    RefBoardService,
    impl Fn() -> Vec<super::super::draw_batch::Frame>,
) {
    contracts::border_fixture_for_test()
}
