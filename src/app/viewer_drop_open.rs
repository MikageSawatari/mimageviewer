//! Viewer drop opening.
use super::*;
use std::{
    path::{Path, PathBuf},
    sync::mpsc,
};
#[derive(Default)]
pub(super) struct ViewerDropOpen {
    pub(super) probe: Option<ViewerDropProbe>,
    #[cfg(windows)]
    registrations: Vec<eframe::native_window_input::NativeWindowAllocationWitness>,
}
pub(super) struct ViewerDropProbe {
    pub(super) path: PathBuf,
    pub(super) rx: mpsc::Receiver<Result<(), String>>,
}
pub(super) fn resolve_viewer_drop_path(
    path: &Path,
) -> Result<crate::folder_tree::OpenablePathResolution, String> {
    let resolution = crate::folder_tree::resolve_openable_path_detailed(path)
        .ok_or_else(|| "ファイルが見つかりません".to_owned())?;
    if !resolution.requested_is_file {
        if !crate::folder_tree::path_eq(
            &resolution.path,
            &crate::path_key::normalize_input_path(path),
        ) {
            return Err("ファイルが見つかりません".into());
        }
    } else if path
        .extension()
        .and_then(|ext| ext.to_str())
        .and_then(crate::file_type_visibility::category_for_extension)
        .is_none()
    {
        return Err("この種類のファイルは開けません".into());
    }
    Ok(resolution)
}
impl App {
    pub(super) fn viewer_drop_open_admission(&self, ctx: &egui::Context) -> Result<(), String> {
        if self.active_page_edit_tool().is_some() {
            return Err("編集中のため開けません".into());
        }
        self.shell_transfer_common_admission(ctx)
            .map_err(|_| "操作中のため開けません".to_owned())?;
        if self.document_open_modal_admission_blocked()
            || self.composition_editor_modal_active()
            || !self.drop_copy_pending.is_empty()
            || self.rename_pending.is_some()
            || self.new_folder_pending.is_some()
        {
            return Err("操作中のため開けません".into());
        }
        Ok(())
    }
    pub(super) fn notify_viewer_drop(&mut self, message: impl Into<String>) {
        let message = message.into();
        crate::logger::log(format!("viewer_drop: {message}"));
        self.show_feedback_toast(message);
    }
}
impl App {
    pub(super) fn consume_viewer_drops(&mut self, ctx: &egui::Context) {
        if ctx.viewport_id() != egui::ViewportId::ROOT {
            return;
        }
        let latest = std::mem::take(&mut self.main_drop.borrow_mut().viewer_drops).pop();
        if let Some(paths) = latest {
            self.viewer_drop_open.probe = None;
            match paths {
                Err(reason) => self.notify_viewer_drop(reason),
                Ok(paths) => self.start_viewer_drop_probe(ctx, paths),
            }
        }
        self.poll_viewer_drop_probe(ctx);
    }
    pub(super) fn start_viewer_drop_probe(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>) {
        if let Err(reason) = self.viewer_drop_open_admission(ctx) {
            self.notify_viewer_drop(reason);
            return;
        }
        let Some(path) = paths.first().cloned() else {
            return;
        };
        if paths.len() > 1 {
            self.notify_viewer_drop(format!("{} 件のうち最初の 1 件を開きます", paths.len()));
        }
        let (tx, rx) = mpsc::channel();
        let worker_path = path.clone();
        let wake = ctx.clone();
        match std::thread::Builder::new()
            .name("viewer-drop-probe".into())
            .spawn(move || {
                let result = resolve_viewer_drop_path(&worker_path).map(|_| ());
                let _ = tx.send(result);
                wake.request_repaint_of(egui::ViewportId::ROOT);
            }) {
            Ok(_) => self.viewer_drop_open.probe = Some(ViewerDropProbe { path, rx }),
            Err(error) => {
                crate::logger::log(format!("viewer_drop: probe start failed: {error}"));
                self.notify_viewer_drop("ファイルを確認できませんでした");
            }
        }
    }
}
impl App {
    pub(super) fn poll_viewer_drop_probe(&mut self, ctx: &egui::Context) {
        self.poll_viewer_drop_probe_with(ctx, Self::activate_clipboard_capture_main);
    }
    pub(super) fn poll_viewer_drop_probe_with(
        &mut self,
        ctx: &egui::Context,
        activate: impl FnOnce(&mut Self, &egui::Context),
    ) {
        let Some(probe) = self.viewer_drop_open.probe.as_ref() else {
            return;
        };
        if let Err(reason) = self.viewer_drop_open_admission(ctx) {
            self.viewer_drop_open.probe = None;
            self.notify_viewer_drop(reason);
            return;
        }
        let result = match probe.rx.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("ファイルを確認できませんでした".into()),
        };
        let probe = self.viewer_drop_open.probe.take().unwrap();
        match result {
            Err(reason) => self.notify_viewer_drop(reason),
            Ok(()) => {
                activate(self, ctx);
                self.start_startup_open_request_with_navigation(
                    ExplicitOpenPath::new(
                        probe.path,
                        ViewerOpenRequest::new(ViewerOpenIntent::ViewerDrop),
                    ),
                    StartupOpenPathSource::Activation,
                    ctx,
                    None,
                );
            }
        }
    }
}
impl App {
    pub(crate) fn register_viewer_drop_viewport(
        &mut self,
        ctx: &egui::Context,
        viewport_id: egui::ViewportId,
    ) {
        #[cfg(windows)]
        {
            let shared = self.main_drop.clone();
            let context = ctx.clone();
            self.register_viewer_drop_viewport_with(ctx, viewport_id, |hwnd, owner| {
                crate::main_drop_target::register_viewer_drop_target(hwnd, context, shared, owner)
            });
        }
        #[cfg(not(windows))]
        let _ = (ctx, viewport_id);
    }
    #[cfg(windows)]
    pub(super) fn register_viewer_drop_viewport_with(
        &mut self,
        ctx: &egui::Context,
        viewport_id: egui::ViewportId,
        register: impl FnOnce(
            isize,
            eframe::native_window_input::NativeWindowAllocationWitness,
        ) -> Result<(), String>,
    ) {
        let Some(owner) =
            eframe::native_window_input::native_window_allocation_witness(ctx, viewport_id)
        else {
            return;
        };
        let allocation = owner.allocation();
        if viewport_id == egui::ViewportId::ROOT
            || !owner.is_alive()
            || ctx.viewport_registration(viewport_id) != Some(allocation.registration)
        {
            return;
        }
        let Some(hwnd) = allocation.windows_hwnd else {
            return;
        };
        self.viewer_drop_open
            .registrations
            .retain(|old| old.is_alive());
        if self.viewer_drop_open.registrations.contains(&owner) {
            return;
        }
        self.viewer_drop_open.registrations.push(owner.clone());
        if let Err(error) = register(hwnd, owner) {
            crate::logger::log(format!("viewer_drop: registration failed: {error}"));
            self.notify_viewer_drop("ドロップの準備ができませんでした");
        }
    }
}
#[cfg(all(test, windows))]
mod registration_tests {
    use super::*;
    use eframe::native_window_input::{
        NativeWindowAllocation, NativeWindowId, register_native_window_allocation,
    };

    #[test]
    fn viewer_drop_1294_registration_once_per_allocation_and_recreated() {
        let mut app = setup_app_for_test();
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        let id = egui::ViewportId::from_hash_of("viewer-drop-allocation-test");
        ctx.run_ui(Default::default(), |ui| {
            ui.ctx()
                .show_viewport_deferred(id, Default::default(), |_, _| {});
        })
        .drop_without_applying_deltas();
        let allocation = NativeWindowAllocation {
            viewport_id: id,
            registration: ctx.viewport_registration(id).unwrap(),
            window_id: NativeWindowId::from(1294),
            windows_hwnd: Some(1294),
        };
        let mut lease = register_native_window_allocation(&ctx, allocation);
        let mut calls = 0;
        for _ in 0..2 {
            app.register_viewer_drop_viewport_with(&ctx, id, |hwnd, _| {
                assert_eq!(hwnd, 1294);
                calls += 1;
                Ok(())
            });
        }
        assert_eq!(calls, 1);
        lease.retire();
        app.register_viewer_drop_viewport_with(&ctx, id, |_, _| panic!("retired allocation"));
        let _new_lease = register_native_window_allocation(&ctx, allocation);
        app.register_viewer_drop_viewport_with(&ctx, id, |_, _| {
            calls += 1;
            Ok(())
        });
        assert_eq!(calls, 2);
    }
}
