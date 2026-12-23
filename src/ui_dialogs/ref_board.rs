//! App-side controls. The board service is the sole owner of published boards.
use eframe::egui;

use crate::ref_board::{
    board_state::{Monitor, PlacePosition, PlaceRequest, PlaceSource},
    model::WorkspaceId,
    service::{Availability, RefBoardService, RefBoardSnapshot, ServiceCommand},
};

use crate::ref_board::DISPLAY_BUDGET_BYTES;

#[derive(Default)]
pub(crate) enum ManagerState {
    #[default]
    Closed,
    List,
    Name {
        workspace: Option<WorkspaceId>,
        text: String,
        focus: bool,
    },
    Delete(WorkspaceId),
}

fn menu_latch_id() -> egui::Id {
    egui::Id::unique("ref_board_tools_submenu_open")
}

pub(crate) fn tools_menu_closed(ctx: &egui::Context) {
    ctx.data_mut(|data| data.insert_temp(menu_latch_id(), false));
}

/// Called for the Tools entry on every menu-bar pass, including its closed pass.
pub(crate) fn draw_tools_submenu(
    ui: &mut egui::Ui,
    label: String,
    service: &RefBoardService,
) -> Option<crate::ref_board::service::OpenMain> {
    let mut manage = None;
    let response = ui.menu_button(label, |ui| {
        let first = ui.ctx().data_mut(|data| {
            let was_open = data.get_temp::<bool>(menu_latch_id()).unwrap_or(false);
            data.insert_temp(menu_latch_id(), true);
            !was_open
        });
        if first {
            send(service, ServiceCommand::EnsureStarted);
        }
        let snapshot = service.snapshot();
        manage = draw_board_menu(ui, &snapshot, |command| send(service, command));
        crate::wheel_input::consume_popup_wheel_input(ui.ctx());
    });
    if response.inner.is_none() {
        tools_menu_closed(ui.ctx());
    }
    manage
}

fn send(service: &RefBoardService, command: ServiceCommand) {
    if !service.send(command) {
        crate::logger::log("[RefBoard] command rejected: service unavailable or retired");
    }
}

fn draw_board_menu(
    ui: &mut egui::Ui,
    snapshot: &RefBoardSnapshot,
    mut dispatch: impl FnMut(ServiceCommand),
) -> Option<crate::ref_board::service::OpenMain> {
    use crate::ref_board::board_menu::{
        BoardMenuAction as A, BoardMenuKind as K, board_menu_items,
    };
    let mut open = None;
    for row in board_menu_items(snapshot, snapshot.capture_available) {
        match row.kind {
            K::Header => continue,
            K::Separator => {
                ui.separator();
            }
            K::Disabled => {
                ui.add_enabled(false, egui::Button::new(row.label));
            }
            K::Action(action) => {
                let mut button = egui::Button::new(row.label).selected(row.checked);
                if let Some(key) = row.shortcut {
                    button = button.shortcut_text(key);
                }
                if ui.add(button).clicked() {
                    match action {
                        A::OpenMain(kind) => open = Some(kind),
                        action => dispatch(action.service_command().unwrap()),
                    }
                    ui.close();
                }
            }
        }
    }
    open
}

impl crate::app::App {
    pub(crate) fn request_ref_board_place(&mut self, idx: usize, fullscreen: bool) {
        self.request_ref_board_place_with_monitor(
            idx,
            fullscreen,
            crate::ref_board::board_thread::cursor_monitor,
        );
    }

    fn request_ref_board_place_with_monitor(
        &mut self,
        idx: usize,
        fullscreen: bool,
        monitor: impl FnOnce() -> Result<Monitor, String>,
    ) {
        let result = self
            .prepare_ref_board_material(idx, fullscreen)
            .and_then(|material| {
                let position = PlacePosition::CursorMonitor(monitor()?);
                Ok(ServiceCommand::Place {
                    request: PlaceRequest {
                        origin: None,
                        id: self.ref_board_service.next_request_id(),
                        source: PlaceSource::Main,
                        position,
                    },
                    material,
                    budget_bytes: DISPLAY_BUDGET_BYTES,
                })
            });
        match result {
            Ok(command) => send(&self.ref_board_service, command),
            Err(error) => {
                crate::logger::log(format!("[RefBoard] placement capture failed: {error}"));
                self.show_feedback_error(error);
            }
        }
    }

    pub(crate) fn poll_ref_board_notifications(&mut self, ctx: &egui::Context, main_visible: bool) {
        let visible =
            main_visible && !ctx.input(|input| input.viewport().minimized.unwrap_or(false));
        self.ref_board_service.set_main_visible(visible);
        self.ref_board_service
            .set_notification_duration(self.settings.notification_duration);
        if self.ref_board_service.take_item_added() && !self.settings.ref_board_hotkey_hint_shown {
            // The App is the only owner. Normal settings saves (including exit)
            // persist this mark; notification polling performs no settings I/O.
            self.settings.ref_board_hotkey_hint_shown = true;
            self.ref_board_service.notify_first_item_hint();
        }
        let snapshot = self.ref_board_service.snapshot();
        for notice in self.ref_board_service.drain_notices() {
            crate::logger::log(format!("[RefBoard] {:?}", notice.notice));
            if let Some(text) = crate::ref_board::notices::toast(&notice, &snapshot, visible) {
                self.show_feedback_warning_on(text, crate::app::ActionSurface::MainWindow);
            }
        }
    }

    pub(crate) fn open_ref_board_manager(&mut self) {
        if !self.ref_board_manager_visible() {
            send(&self.ref_board_service, ServiceCommand::EnsureStarted);
            self.ref_board_manager = ManagerState::List;
        }
    }

    pub(crate) fn poll_ref_board_main_request(&mut self, ctx: &egui::Context) {
        if !self.ref_board_service.open_main_requested() {
            return;
        }
        #[cfg(windows)]
        let visible = self.main_hwnd.is_some_and(|hwnd| unsafe {
            windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(
                windows::Win32::Foundation::HWND(hwnd as *mut _),
            )
            .as_bool()
        });
        #[cfg(not(windows))]
        let visible = self.window_visible;
        self.poll_ref_board_main_request_with_visibility(ctx, visible);
    }

    /// The same sampled native visibility is used by external ShowWindow reconciliation.
    /// Publication precedes native activation; do not acknowledge restoration early.
    pub(crate) fn poll_ref_board_main_request_with_visibility(
        &mut self,
        ctx: &egui::Context,
        visible: bool,
    ) {
        if !visible {
            return;
        }
        let Some(kind) = self.ref_board_service.take_open_main_request() else {
            return;
        };
        self.sync_after_restore_with_policy(
            ctx,
            crate::window_activation::MainRestorePolicy::PreserveForeground,
        );
        // Keep Name/Delete intact; other modals and Remote consume without deferral.
        if self.ref_board_manager_visible()
            || self.common_modal_dialog_open()
            || self.remote_session_blocks_local_control()
        {
            return;
        }
        // Read the existing ownership predicate only. No detached transition,
        // viewport lifetime, or detached predicate is changed by this entry.
        if self.fullscreen_idx.is_some() && !self.current_viewer_session_is_detached_or_switching()
        {
            #[cfg(windows)]
            if let Err(error) = self.close_fullscreen_to_completion(ctx) {
                crate::logger::log(format!(
                    "[RefBoard] close main fullscreen for manager: {error:?}"
                ));
                return;
            }
            #[cfg(not(windows))]
            self.close_fullscreen();
        }
        match kind {
            crate::ref_board::service::OpenMain::Manager => self.open_ref_board_manager(),
            crate::ref_board::service::OpenMain::Settings => self.open_ref_board_settings(),
        }
    }

    pub(crate) fn ref_board_manager_visible(&self) -> bool {
        !matches!(self.ref_board_manager, ManagerState::Closed)
    }

    pub(crate) fn show_ref_board_manager(&mut self, ctx: &egui::Context) {
        if !self.ref_board_manager_visible() {
            return;
        }
        let enter = self.dialog_enter_pressed(ctx);
        let escape = self.dialog_escape_pressed(ctx);
        let snapshot = self.ref_board_service.snapshot();
        let command = draw_manager(ctx, &mut self.ref_board_manager, &snapshot, enter, escape);
        if let Some(command) = command {
            send(&self.ref_board_service, command);
        }
    }
}

fn draw_manager(
    ctx: &egui::Context,
    state: &mut ManagerState,
    snapshot: &RefBoardSnapshot,
    enter: bool,
    escape: bool,
) -> Option<ServiceCommand> {
    let mut open = true;
    let mut next = None;
    let mut command = None;
    let writable = snapshot.availability == Availability::Available;
    let max_height = (ctx.content_rect().height() - 100.0).max(160.0);
    egui::Window::new("ボードの管理")
        .id(egui::Id::unique("ref_board_manager"))
        .default_pos(ctx.content_rect().min + egui::vec2(60.0, 40.0))
        .default_width(560.0)
        .default_height(360.0)
        .max_height(max_height)
        .collapsible(false)
        .open(&mut open)
        .show(ctx, |ui| {
            if snapshot.availability == Availability::Unloaded {
                ui.label("読み込み中…");
            } else {
                if snapshot.availability == Availability::Unavailable {
                    ui.label("このセッションでは付箋ボードを使えません");
                }
                if snapshot.availability == Availability::ChangesStopped {
                    ui.label("付箋ボードの変更の受付を停止しました");
                }
                match state {
                    ManagerState::Closed => {}
                    ManagerState::List => {
                        let draw_footer = |ui: &mut egui::Ui| {
                            let create = ui
                                .add_enabled(writable, egui::Button::new("ボードを作成…"))
                                .clicked();
                            ui.separator();
                            let close = ui.button("閉じる").clicked();
                            (create, close)
                        };
                        let footer = super::measured_footer::MeasuredFooter::new(ui, draw_footer);
                        let body_height = footer.body_height_at_least(ui, 60.0);
                        super::measured_footer::MeasuredFooter::observe(ui, |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt("ref_board_list")
                                .max_height(body_height)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    if snapshot.workspaces.is_empty() {
                                        ui.label("ボードはまだありません");
                                    }
                                    for workspace in &snapshot.workspaces {
                                        ui.push_id(workspace.id.0, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.add_sized(
                                                    [180.0, ui.spacing().interact_size.y],
                                                    egui::Label::new(&workspace.name).truncate(),
                                                );
                                                let mut topmost = workspace.topmost;
                                                if ui
                                                    .add_enabled(
                                                        writable,
                                                        egui::Checkbox::new(
                                                            &mut topmost,
                                                            "常に手前",
                                                        ),
                                                    )
                                                    .changed()
                                                {
                                                    command = Some(ServiceCommand::SetTopmost {
                                                        workspace: workspace.id,
                                                        topmost,
                                                    });
                                                }
                                                if ui
                                                    .add_enabled(
                                                        writable,
                                                        egui::Button::new("名前の変更…"),
                                                    )
                                                    .clicked()
                                                {
                                                    next = Some(ManagerState::Name {
                                                        workspace: Some(workspace.id),
                                                        text: workspace.name.clone(),
                                                        focus: true,
                                                    });
                                                }
                                                if ui
                                                    .add_enabled(
                                                        writable,
                                                        egui::Button::new("削除…"),
                                                    )
                                                    .clicked()
                                                {
                                                    next = Some(ManagerState::Delete(workspace.id));
                                                }
                                            });
                                        });
                                    }
                                })
                        });
                        let (create, close) = footer.show(ui, draw_footer);
                        if create {
                            next = Some(ManagerState::Name {
                                workspace: None,
                                text: String::new(),
                                focus: true,
                            });
                        }
                        if close || escape {
                            next = Some(ManagerState::Closed);
                        }
                    }
                    ManagerState::Name {
                        workspace,
                        text,
                        focus,
                    } => {
                        let field_label = ui.label(if workspace.is_some() {
                            "新しい名前"
                        } else {
                            "ボードの名前"
                        });
                        let name_output =
                            crate::ime_focus::show_singleline(ui, text, Some(focus), |edit| {
                                edit.id(egui::Id::unique("ref_board_name"))
                                    .desired_width(f32::INFINITY)
                            });
                        // labelled_by only registers the accessibility relation.
                        let _ = <egui::Response as Clone>::clone(&name_output.response)
                            .labelled_by(field_label.id);
                        ui.horizontal(|ui| {
                            let valid = writable && !text.trim().is_empty();
                            if (ui.add_enabled(valid, egui::Button::new("保存")).clicked() || enter)
                                && valid
                            {
                                command = Some(match workspace {
                                    Some(workspace) => ServiceCommand::RenameWorkspace {
                                        workspace: *workspace,
                                        name: text.trim().to_owned(),
                                    },
                                    None => ServiceCommand::CreateWorkspace(text.trim().to_owned()),
                                });
                                next = Some(ManagerState::List);
                            }
                            if ui.button("キャンセル").clicked() || escape {
                                next = Some(ManagerState::List);
                            }
                        });
                    }
                    ManagerState::Delete(id) => {
                        let name = snapshot
                            .workspaces
                            .iter()
                            .find(|workspace| workspace.id == *id)
                            .map(|workspace| workspace.name.as_str())
                            .unwrap_or("削除済みのボード");
                        ui.label("このボードと、すべての付箋を削除しますか？");
                        ui.add(egui::Label::new(name).truncate())
                            .on_hover_text(name);
                        ui.colored_label(ui.visuals().warn_fg_color, "この操作は元に戻せません。");
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(writable, egui::Button::new("削除する"))
                                .clicked()
                            {
                                command = Some(ServiceCommand::DeleteWorkspace(*id));
                                next = Some(ManagerState::List);
                            }
                            if ui.button("キャンセル").clicked() || escape {
                                next = Some(ManagerState::List);
                            }
                        });
                    }
                }
            }
            if !matches!(state, ManagerState::List)
                || snapshot.availability == Availability::Unloaded
            {
                ui.separator();
                if ui.button("閉じる").clicked() || (escape && matches!(state, ManagerState::List))
                {
                    next = Some(ManagerState::Closed);
                }
            }
        });
    if !open {
        next = Some(ManagerState::Closed);
    }
    if let Some(next) = next {
        *state = next;
    }
    command
}

#[cfg(test)]
#[path = "ref_board_tests.rs"]
mod tests;

#[cfg(test)]
pub(super) fn draw_footer_regression_fixture(ctx: &egui::Context) {
    let snapshot = RefBoardSnapshot {
        availability: Availability::Available,
        workspaces: (0..100)
            .map(|index| crate::ref_board::model::Workspace {
                id: WorkspaceId(index),
                name: format!("Board {index}"),
                sort_order: index,
                topmost: false,
            })
            .collect(),
        ..Default::default()
    };
    let _ = draw_manager(ctx, &mut ManagerState::List, &snapshot, false, false);
}
