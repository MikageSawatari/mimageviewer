//! The production drive/execute path, with only OS effects substituted in tests.
//! In particular, no engine or menu borrow spans the native modal loop.
use super::super::hotkey_runtime::{
    HotkeyRegistrar, MenuEntry, MenuLoop, Registrations, apply_hotkeys, menu_entries,
    run_hotkey_menu,
};
use super::*;
use std::{
    cell::{Cell, RefCell},
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
};

pub(super) trait Platform {
    fn show_menu(&self, entries: &[MenuEntry], driver: &Rc<Driver>) -> Result<u32, String>;
    fn end_menu(&self);
    fn stop(&self);
}

pub(super) struct Driver {
    pub engine: RefCell<Engine>,
    receiver: RefCell<mpsc::Receiver<Input>>,
    host: RefCell<Box<dyn ItemWindowHost>>,
    screens: RefCell<Box<dyn ScreenSource>>,
    service: RefBoardService,
    registrations: RefCell<Registrations>,
    registrar: RefCell<Box<dyn HotkeyRegistrar>>,
    platform: Box<dyn Platform>,
    panicked: Cell<bool>,
}

impl Driver {
    pub fn new(
        service: RefBoardService,
        receiver: mpsc::Receiver<Input>,
        host: Box<dyn ItemWindowHost>,
        screens: Box<dyn ScreenSource>,
        registrar: Box<dyn HotkeyRegistrar>,
        platform: Box<dyn Platform>,
    ) -> Rc<Self> {
        Rc::new(Self {
            engine: RefCell::new(Engine::new()),
            receiver: RefCell::new(receiver),
            host: RefCell::new(host),
            screens: RefCell::new(screens),
            service,
            registrations: RefCell::new(Registrations::default()),
            registrar: RefCell::new(registrar),
            platform,
            panicked: Cell::new(false),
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
    pub fn display_changed(self: &Rc<Self>) {
        self.service.enqueue(Input::RefreshWindows { notify: true });
        self.drive();
    }
    pub fn has_panicked(&self) -> bool {
        self.panicked.get()
    }
    pub fn stopped(&self) -> bool {
        self.panicked.get() || self.engine.borrow().stop
    }
    pub fn fail(&self) {
        self.panicked.set(true);
        self.service.unavailable();
        self.platform.end_menu();
        self.platform.stop();
    }

    pub fn drive(self: &Rc<Self>) {
        loop {
            if self.panicked.get() {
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
                let input = pending.or_else(|| self.receiver.borrow_mut().try_recv().ok());
                let Some(input) = input else {
                    break;
                };
                self.engine.borrow_mut().accept(input, &self.service);
            }
            if self.panicked.get() {
                return;
            }
            let (stop, snapshot) = {
                let engine = self.engine.borrow();
                (engine.stop, engine.snapshot.clone())
            };
            if stop {
                self.platform.end_menu();
                self.platform.stop();
                return;
            }
            self.service.publish(snapshot);
        }
    }

    /// Only the headless board thread calls this, after drive has drained all
    /// ready work. Never used on a GUI thread or inside a modal loop.
    pub fn receive(&self) -> Result<Input, mpsc::RecvError> {
        self.receiver.borrow_mut().recv()
    }
    pub fn accept(&self, input: Input) {
        self.engine.borrow_mut().accept(input, &self.service);
    }

    fn execute(self: &Rc<Self>, action: Action) {
        match action {
            Action::RefreshWindows { notify } => self.refresh_windows(notify),
            Action::Store(request, kind) => submit(&self.service, request, kind, None),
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
                );
                self.engine.borrow_mut().snapshot.hotkeys = snapshot.hotkeys;
            }
            Action::Effect(effect) if execute_store_effect(&self.service, &effect) => {}
            Action::Effect(Effect::PreparePlacement(placement)) => {
                let material = { self.engine.borrow_mut().take_material(&placement) };
                if let Some((material, budget)) = material {
                    self.service.prepare(placement, material, budget);
                }
            }
            Action::Effect(Effect::StorePreparedPlacement(request)) => {
                let result = { self.engine.borrow_mut().take_prepared(request) };
                if let Some(result) = result {
                    prepared(&self.service, result);
                }
            }
            Action::Effect(Effect::CancelPreparation) => {
                self.service.0.preparation.cancel(false);
                self.engine.borrow_mut().cancel_preparation();
            }
            Action::Effect(Effect::DrainStoreAndStop) => self.engine.borrow_mut().stop = true,
            Action::Effect(Effect::Notify(Notification::ChangesStopped)) => {
                self.service.notify(RefBoardNotification::ChangesStopped)
            }
            Action::Effect(Effect::Notify(notice)) => {
                self.service.notify(RefBoardNotification::Board(notice))
            }
            Action::Effect(Effect::DispatchDeferred(events)) => {
                self.engine.borrow_mut().prepend_deferred(events)
            }
            Action::Effect(Effect::OpenMenu(MenuOwner::Hotkey)) => self.open_menu(),
            Action::Effect(Effect::CloseMenu(MenuOwner::Hotkey)) => self.platform.end_menu(),
            Action::Effect(Effect::CollectArrangement(context)) => {
                let command = collect_arrangement(
                    context,
                    &**self.host.borrow(),
                    &mut **self.screens.borrow_mut(),
                );
                match command {
                    Ok(command) => self
                        .engine
                        .borrow_mut()
                        .prepend_deferred(VecDeque::from([Event::Command(command)])),
                    Err(error) => {
                        log::error!("[RefBoard] collect windows: {error}");
                        self.service.notify(RefBoardNotification::PlacementFailed);
                    }
                }
            }
            Action::Effect(effect) => {
                let notification = matches!(effect, Effect::CreateWindows { .. });
                let closed = matches!(effect, Effect::CloseAllItems);
                self.host.borrow_mut().effect(&effect);
                if closed {
                    self.engine.borrow_mut().windows_closed();
                }
                self.refresh_windows(notification);
            }
        }
    }

    fn refresh_windows(&self, notify: bool) {
        let survey = survey_windows(&**self.host.borrow(), &mut **self.screens.borrow_mut());
        match survey {
            Ok((windows, monitors)) => {
                self.engine
                    .borrow_mut()
                    .refresh_windows(&windows, &monitors, notify, &self.service)
            }
            Err(error) => log::error!("[RefBoard] survey windows: {error}"),
        }
    }

    fn open_menu(self: &Rc<Self>) {
        self.refresh_windows(false);
        let snapshot = { self.engine.borrow().snapshot.clone() };
        let entries = menu_entries(&snapshot);
        run_hotkey_menu(&mut DriverMenu(self), &entries, |event| {
            if !self.panicked.get() {
                self.accept(Input::Event(event));
            }
        });
    }

    pub fn cleanup(&self) {
        self.registrations
            .borrow_mut()
            .clear(&mut **self.registrar.borrow_mut());
        let _ = catch_unwind(AssertUnwindSafe(|| {
            self.host.borrow_mut().effect(&Effect::CloseAllItems)
        }));
    }
}

struct DriverMenu<'a>(&'a Rc<Driver>);
impl MenuLoop for DriverMenu<'_> {
    fn show(&mut self, entries: &[MenuEntry]) -> Result<u32, String> {
        let result = self.0.platform.show_menu(entries, self.0);
        if result.is_err() {
            self.0.service.notify(RefBoardNotification::MenuFailed);
        }
        result
    }
}

#[cfg(any(test, not(windows)))]
pub(super) struct HeadlessPlatform;
#[cfg(any(test, not(windows)))]
impl Platform for HeadlessPlatform {
    fn show_menu(&self, _: &[MenuEntry], _: &Rc<Driver>) -> Result<u32, String> {
        Ok(0)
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
