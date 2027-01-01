//! Shared model acquisition and preference management.
use crate::addon::{AddonEvent, AddonOperation, AddonStatus, InstallProgress};
use crate::ai::runtime::directml::AdapterDisplayState;
use crate::ai::runtime::directml::{directml_adapter_display, request_adapter_display};
use crate::app::App;
use crate::stem::StemMode;
use crate::stem_addon::{
    PartAvailability, StemAddon, StemGpuAvailability, StemModelKind, gpu_availability,
    part_availability,
};
use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

fn title(kind: StemModelKind) -> &'static str {
    match kind {
        StemModelKind::Vocal => "歌だけの追加モデル",
        StemModelKind::Four => "4 パートの追加モデル",
    }
}

fn description(kind: StemModelKind) -> &'static str {
    match kind {
        StemModelKind::Vocal => "曲を歌と歌以外に分ける計算を、PC 内で行うモデルを取得します。",
        StemModelKind::Four => {
            "曲を歌・ドラム・ベース・その他に分ける計算を、PC 内で行うモデルを取得します。"
        }
    }
}

fn model_name(kind: StemModelKind) -> &'static str {
    match kind {
        StemModelKind::Vocal => "Mel-Band RoFormer (Kim)",
        StemModelKind::Four => "Stem Fission v1-Small",
    }
}

fn release(kind: StemModelKind) -> &'static str {
    match kind {
        StemModelKind::Vocal => "stem-vocal-model-v1",
        StemModelKind::Four => "stem-four-model-v1",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DownloadOrigin {
    PartPopup,
    Preferences,
}

enum Phase {
    Confirm(DownloadOrigin),
    Running(Option<DownloadOrigin>),
    RemoveConfirm,
    OpeningFolder(mpsc::Receiver<Result<(), String>>),
    Done,
    Cancelled,
    Error(String),
}

pub(crate) struct StemSetup {
    models: [StemAddon; 2],
    dialog: Option<(StemModelKind, Phase)>,
    #[cfg(test)]
    test_adapter: Option<AdapterDisplayState>,
}

impl Default for StemSetup {
    fn default() -> Self {
        Self {
            models: StemModelKind::ALL.map(|kind| {
                StemAddon::new(
                    kind,
                    crate::data_dir::get().join("addons").join(kind.directory()),
                )
            }),
            dialog: None,
            // Tests must not ask the real GPU; those that need one set it.
            #[cfg(test)]
            test_adapter: Some(AdapterDisplayState::Unavailable),
        }
    }
}

#[derive(Clone)]
pub(crate) struct StemPreferencesView {
    status: String,
    path: PathBuf,
    gpu: StemGpuAvailability,
    can_download: bool,
    can_remove: bool,
    can_open_folder: bool,
}

impl Default for StemPreferencesView {
    fn default() -> Self {
        Self {
            status: "確認中...".into(),
            path: PathBuf::new(),
            gpu: StemGpuAvailability::Checking,
            can_download: false,
            can_remove: false,
            can_open_folder: false,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum PreferenceAction {
    Download,
    Remove,
    Folder,
}

impl StemSetup {
    fn adapter(&self) -> AdapterDisplayState {
        #[cfg(test)]
        if let Some(adapter) = &self.test_adapter {
            return adapter.clone();
        }
        directml_adapter_display()
    }

    #[cfg(test)]
    pub(crate) fn dialog_stability_prepare(&mut self) {
        for addon in &mut self.models {
            addon.owner.set_status_for_test(AddonStatus::Missing);
        }
        self.test_adapter = Some(AdapterDisplayState::Unavailable);
    }

    #[cfg(test)]
    pub(crate) fn dialog_stability_confirm(&mut self) {
        self.dialog_stability_prepare();
        self.test_adapter = Some(AdapterDisplayState::Ready(
            crate::ai::runtime::directml::AdapterDisplay {
                name: "fixture".into(),
                device_id: 0,
                dedicated_bytes: 16 * (1 << 30),
                shared_bytes: 0,
                kind: crate::ai::runtime::directml::AdapterKind::Discrete,
            },
        ));
        self.dialog = Some((
            StemModelKind::Vocal,
            Phase::Confirm(DownloadOrigin::Preferences),
        ));
    }

    fn model(&self, kind: StemModelKind) -> &StemAddon {
        &self.models[match kind {
            StemModelKind::Vocal => 0,
            StemModelKind::Four => 1,
        }]
    }

    fn model_mut(&mut self, kind: StemModelKind) -> &mut StemAddon {
        &mut self.models[match kind {
            StemModelKind::Vocal => 0,
            StemModelKind::Four => 1,
        }]
    }

    #[cfg(test)]
    pub(crate) fn part_model_for_test(&mut self, installed: bool) {
        self.part_model_kind_for_test(StemMode::Vocals, installed);
        self.part_model_kind_for_test(StemMode::Four, false);
    }

    #[cfg(test)]
    pub(crate) fn part_model_kind_for_test(&mut self, mode: StemMode, installed: bool) {
        let kind = StemModelKind::from_mode(mode);
        let owner = &mut self.model_mut(kind).owner;
        owner.set_status_for_test(if installed {
            AddonStatus::Valid {
                model_id: kind.model_id().into(),
                bytes: kind.model_bytes(),
                model_path: PathBuf::from("fixture.onnx"),
                mmproj_path: None,
            }
        } else {
            AddonStatus::Missing
        });
        self.test_adapter = Some(AdapterDisplayState::Ready(
            crate::ai::runtime::directml::AdapterDisplay {
                name: "fixture".into(),
                device_id: 0,
                dedicated_bytes: 16 * (1 << 30),
                shared_bytes: 0,
                kind: crate::ai::runtime::directml::AdapterKind::Discrete,
            },
        ));
    }

    #[cfg(test)]
    pub(crate) fn start_part_install_for_test(
        &mut self,
        mode: StemMode,
        popup: bool,
        event: AddonEvent,
        ctx: &egui::Context,
    ) -> Box<dyn FnOnce()> {
        let kind = StemModelKind::from_mode(mode);
        let origin = if popup {
            DownloadOrigin::PartPopup
        } else {
            DownloadOrigin::Preferences
        };
        self.request(
            kind,
            PreferenceAction::Download,
            origin,
            StemGpuAvailability::Available,
            ctx,
        );
        assert!(
            matches!(self.dialog, Some((active, Phase::Confirm(actual))) if active == kind && actual == origin)
        );
        let status = if matches!(event, AddonEvent::Installed { .. }) {
            AddonStatus::Valid {
                model_id: kind.model_id().into(),
                bytes: kind.model_bytes(),
                model_path: PathBuf::from("fixture.onnx"),
                mmproj_path: None,
            }
        } else {
            AddonStatus::Missing
        };
        self.dialog = Some((kind, Phase::Running(Some(origin))));
        self.model_mut(kind)
            .owner
            .pending_install_event_for_test(status, event)
    }

    #[cfg(test)]
    pub(crate) fn close_part_install_for_test(&mut self, mode: StemMode, close: bool) {
        self.model_mut(StemModelKind::from_mode(mode))
            .owner
            .cancel();
        if close {
            self.dialog = None;
        }
    }

    #[cfg(test)]
    pub(crate) fn running_part_install_for_test(&self, mode: StemMode) -> bool {
        matches!(self.dialog, Some((kind, Phase::Running(Some(_)))) if kind == StemModelKind::from_mode(mode))
    }

    #[cfg(test)]
    pub(crate) fn pending_part_install_for_test(&mut self) -> Box<dyn FnOnce()> {
        let kind = StemModelKind::Vocal;
        self.model_mut(kind)
            .owner
            .pending_install_for_test(AddonStatus::Valid {
                model_id: kind.model_id().into(),
                bytes: kind.model_bytes(),
                model_path: PathBuf::from("fixture.onnx"),
                mmproj_path: None,
            })
    }

    /// The first look for both models is still running; the returned call ends it.
    #[cfg(test)]
    pub(crate) fn pending_part_scans_for_test(&mut self, installed: bool) -> Box<dyn FnOnce()> {
        let finish = StemModelKind::ALL.map(|kind| {
            self.model_mut(kind)
                .owner
                .pending_scan_for_test(if installed {
                    AddonStatus::Valid {
                        model_id: kind.model_id().into(),
                        bytes: kind.model_bytes(),
                        model_path: PathBuf::from("fixture.onnx"),
                        mmproj_path: None,
                    }
                } else {
                    AddonStatus::Missing
                })
        });
        Box::new(move || finish.into_iter().for_each(|finish| finish()))
    }

    #[cfg(test)]
    pub(crate) fn part_scan_started_for_test(&self) -> bool {
        self.models
            .iter()
            .any(|addon| addon.owner.has_scanned() || addon.owner.is_scanning())
    }

    pub(crate) fn availability(&self, mode: StemMode) -> PartAvailability {
        let kind = StemModelKind::from_mode(mode);
        part_availability(
            &self.model(kind).owner,
            gpu_availability(kind, &self.adapter()),
        )
    }

    pub(crate) fn request_part_check(&mut self, mode: StemMode, ctx: &egui::Context) {
        let owner = &mut self.model_mut(StemModelKind::from_mode(mode)).owner;
        owner.bind_completion_wake(ctx);
        owner.request_scan();
        #[cfg(test)]
        if self.test_adapter.is_some() {
            return;
        }
        if matches!(self.adapter(), AdapterDisplayState::Checking) {
            request_adapter_display(ctx);
        }
    }

    pub(crate) fn installed_model(&self, mode: StemMode) -> Option<(&Path, &str)> {
        self.model(StemModelKind::from_mode(mode)).installed_model()
    }

    /// None while the asynchronous addon/adapter checks are pending.
    pub(crate) fn preparation_model(
        &mut self,
        mode: StemMode,
    ) -> Option<Option<(PathBuf, String)>> {
        let kind = StemModelKind::from_mode(mode);
        let owner = &mut self.model_mut(kind).owner;
        if !owner.has_scanned() {
            owner.request_scan();
            return None;
        }
        match self.availability(mode) {
            PartAvailability::Checking => None,
            PartAvailability::Available => Some(
                self.installed_model(mode)
                    .map(|(path, version)| (path.to_owned(), version.to_owned())),
            ),
            _ => Some(None),
        }
    }

    pub(crate) fn modal_open(&self) -> bool {
        matches!(
            self.dialog,
            Some((_, Phase::Confirm(_) | Phase::RemoveConfirm))
        )
    }

    /// Close the window that only reports a result, when one is shown.
    pub(super) fn close_result(&mut self) -> bool {
        let shown = matches!(
            self.dialog,
            Some((_, Phase::Done | Phase::Cancelled | Phase::Error(_)))
        );
        if shown {
            self.dialog = None;
        }
        shown
    }

    fn can_open_download(&self) -> bool {
        matches!(
            self.dialog,
            None | Some((_, Phase::Done | Phase::Cancelled | Phase::Error(_)))
        )
    }

    pub(crate) fn popup_availability(&self, mode: StemMode) -> PartAvailability {
        let availability = self.availability(mode);
        if availability == PartAvailability::Missing
            && matches!(self.dialog, Some((_, Phase::Running(_))))
        {
            PartAvailability::Busy
        } else {
            availability
        }
    }

    fn view(&self, kind: StemModelKind, gpu: StemGpuAvailability) -> StemPreferencesView {
        let owner = &self.model(kind).owner;
        let idle = owner.has_scanned()
            && !owner.is_scanning()
            && owner.operation() == AddonOperation::None;
        let status = match owner.operation() {
            AddonOperation::Installing => "ダウンロード中です".into(),
            AddonOperation::Cancelling | AddonOperation::Removing => {
                "前の処理を片付けています".into()
            }
            AddonOperation::None if !idle => "モデルを確認中...".into(),
            AddonOperation::None => match owner.status() {
                AddonStatus::Missing => "未導入です".into(),
                AddonStatus::Valid { .. } => "導入済みです".into(),
                AddonStatus::Corrupt(error) => format!("導入データを確認できません: {error}"),
            },
        };
        StemPreferencesView {
            status,
            path: owner.root().to_owned(),
            gpu,
            can_download: part_availability(owner, gpu) == PartAvailability::Missing
                && self.can_open_download(),
            can_remove: idle
                && !matches!(owner.status(), AddonStatus::Missing)
                && self.dialog.is_none(),
            can_open_folder: self.dialog.is_none(),
        }
    }

    fn request(
        &mut self,
        kind: StemModelKind,
        action: PreferenceAction,
        origin: DownloadOrigin,
        gpu: StemGpuAvailability,
        ctx: &egui::Context,
    ) {
        if (self.dialog.is_some()
            && !(matches!(action, PreferenceAction::Download) && self.can_open_download()))
            || !crate::app::stem_preparation::offered_stem_modes()
                .iter()
                .any(|&mode| StemModelKind::from_mode(mode) == kind)
        {
            return;
        }
        let view = self.view(kind, gpu);
        let phase = match action {
            PreferenceAction::Download if view.can_download => Phase::Confirm(origin),
            PreferenceAction::Remove if view.can_remove => Phase::RemoveConfirm,
            PreferenceAction::Folder => {
                let path = view.path;
                let (tx, rx) = mpsc::channel();
                let repaint = ctx.clone();
                match std::thread::Builder::new()
                    .name("stem-open-folder".into())
                    .spawn(move || {
                        let result = std::fs::create_dir_all(&path).and_then(|_| {
                            std::process::Command::new("explorer.exe")
                                .arg(path)
                                .spawn()
                                .map(|_| ())
                        });
                        let _ = tx.send(result.map_err(|error| error.to_string()));
                        repaint.request_repaint();
                    }) {
                    Ok(_) => Phase::OpeningFolder(rx),
                    Err(error) => {
                        crate::log!("[Stem addon] start open folder: {error}");
                        Phase::Error(error.to_string())
                    }
                }
            }
            _ => return,
        };
        self.dialog = Some((kind, phase));
    }

    // Outer Some reports any installation; its optional origin belongs only
    // to the matching, still-open download that has not been cancelled.
    fn poll_model(
        &mut self,
        kind: StemModelKind,
        ctx: &egui::Context,
    ) -> Option<Option<DownloadOrigin>> {
        let mut installed = None;
        let operation = self.model(kind).owner.operation();
        let event = self.model_mut(kind).owner.poll();
        let running = matches!(self.dialog, Some((active, Phase::Running(_))) if active == kind);
        match event {
            Some(AddonEvent::Installed { .. }) => {
                let origin = match self.dialog {
                    Some((active, Phase::Running(origin)))
                        if active == kind && operation == AddonOperation::Installing =>
                    {
                        origin
                    }
                    _ => None,
                };
                installed = Some(origin);
                if running {
                    self.dialog = Some((kind, Phase::Done));
                }
            }
            Some(AddonEvent::Cancelled) if running => self.dialog = Some((kind, Phase::Cancelled)),
            Some(AddonEvent::Removed) if running => self.dialog = None,
            Some(AddonEvent::Error { message }) => {
                crate::log!("[Stem addon] {message}");
                if running || self.dialog.is_none() {
                    self.dialog = Some((kind, Phase::Error(message)));
                }
            }
            Some(AddonEvent::StatusChanged) => {
                if let AddonStatus::Corrupt(message) = self.model(kind).owner.status() {
                    crate::log!("[Stem addon] {message}");
                }
            }
            _ => {}
        }
        let owner = &self.model(kind).owner;
        if owner.is_scanning() || owner.operation() != AddonOperation::None {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        installed
    }

    fn poll_folder(&mut self, ctx: &egui::Context) {
        if let Some((kind, Phase::OpeningFolder(rx))) = &self.dialog {
            match rx.try_recv() {
                Ok(Ok(())) => self.dialog = None,
                Ok(Err(error)) => {
                    crate::log!("[Stem addon] open folder: {error}");
                    self.dialog = Some((*kind, Phase::Error(error)));
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    crate::log!("[Stem addon] open folder worker stopped");
                    self.dialog = Some((*kind, Phase::Error("フォルダを開けませんでした".into())))
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(100))
                }
            }
        }
    }
}

impl App {
    pub(crate) fn request_stem_download_confirmation(
        &mut self,
        ctx: &egui::Context,
        mode: StemMode,
    ) -> bool {
        if !crate::app::stem_preparation::offered_stem_modes().contains(&mode)
            || !self.stem_setup.can_open_download()
            || self.stem_setup.availability(mode) != PartAvailability::Missing
        {
            return false;
        }
        let kind = StemModelKind::from_mode(mode);
        let gpu = gpu_availability(kind, &self.stem_setup.adapter());
        self.stem_setup.request(
            kind,
            PreferenceAction::Download,
            DownloadOrigin::PartPopup,
            gpu,
            ctx,
        );
        matches!(self.stem_setup.dialog, Some((active, Phase::Confirm(_))) if active == kind)
    }

    pub(crate) fn refresh_stem_preferences(&mut self, ctx: &egui::Context) {
        let adapter = self.stem_setup.adapter();
        if self
            .pref_state
            .as_ref()
            .is_some_and(|state| state.selected == super::preferences::PreferencesPage::StemAddon)
        {
            if matches!(adapter, AdapterDisplayState::Checking) {
                request_adapter_display(ctx);
            }
            for &mode in crate::app::stem_preparation::offered_stem_modes() {
                self.stem_setup
                    .model_mut(StemModelKind::from_mode(mode))
                    .owner
                    .request_scan();
            }
        }
        if let Some(state) = self.pref_state.as_mut() {
            state.stem_views = StemModelKind::ALL
                .map(|kind| self.stem_setup.view(kind, gpu_availability(kind, &adapter)));
        }
    }

    pub(crate) fn process_stem_preferences_requests(&mut self, ctx: &egui::Context) {
        if let Some((kind, action)) = self
            .pref_state
            .as_mut()
            .and_then(|state| state.stem_addon_requested.take())
        {
            let gpu = gpu_availability(kind, &self.stem_setup.adapter());
            self.stem_setup
                .request(kind, action, DownloadOrigin::Preferences, gpu, ctx);
        }
    }

    pub(crate) fn poll_stem_setup(&mut self, ctx: &egui::Context) {
        // The first press on Part must already know whether the model is usable,
        // as Norm does. Nothing is checked until something is being played.
        let playing_screen = self
            .fullscreen_idx
            .is_some_and(|idx| self.fs_video_player(idx).is_some());
        if self.stem_control.configuration.enabled || playing_screen {
            for &mode in crate::app::stem_preparation::offered_stem_modes() {
                self.stem_setup.request_part_check(mode, ctx);
            }
        }
        let installed = StemModelKind::ALL.map(|kind| self.stem_setup.poll_model(kind, ctx));
        #[cfg(windows)]
        {
            // Resolve both model owners before changing configuration or restarting playback.
            let selected = self.stem_control.configuration.mode;
            let requested = StemModelKind::ALL.into_iter().zip(installed).find_map(
                |(kind, result)| match result.flatten() {
                    Some(DownloadOrigin::PartPopup) => Some(kind.mode()),
                    Some(DownloadOrigin::Preferences)
                        if self.stem_setup.availability(selected) == PartAvailability::Missing =>
                    {
                        Some(kind.mode())
                    }
                    _ => None,
                },
            );
            let changed = requested.is_some_and(|mode| self.select_stem_mode(ctx, mode));
            if !changed
                && StemModelKind::ALL
                    .into_iter()
                    .zip(installed)
                    .any(|(kind, result)| kind.mode() == selected && result.is_some())
            {
                self.stem_model_installed(selected);
            }
        }
        #[cfg(not(windows))]
        let _ = installed;
        self.stem_setup.poll_folder(ctx);
    }

    pub(crate) fn show_stem_addon_dialog(&mut self, ctx: &egui::Context) {
        let Some((kind, mut phase)) = self.stem_setup.dialog.take() else {
            return;
        };
        let escape = !self.stem_cache_ui.is_open()
            && (matches!(phase, Phase::Confirm(_) | Phase::RemoveConfirm)
                || !self.show_preferences)
            && self.dialog_escape_pressed(ctx);
        if escape {
            App::consume_dialog_key(ctx, egui::Key::Escape);
        }
        let gpu = gpu_availability(kind, &self.stem_setup.adapter());
        let addon = self.stem_setup.model_mut(kind);
        let action = draw_dialog(
            ctx,
            kind,
            &phase,
            addon.owner.progress(),
            addon.owner.operation(),
            addon.owner.root(),
            gpu,
        );
        match if escape { Action::Close } else { action } {
            Action::Download => {
                let Phase::Confirm(origin) = phase else {
                    return;
                };
                phase = match addon.start_install(gpu) {
                    Ok(()) => Phase::Running(Some(origin)),
                    Err(error) => {
                        crate::log!("[Stem addon] {error}");
                        Phase::Error(error)
                    }
                };
            }
            Action::Remove => {
                phase = match addon.owner.start_remove() {
                    Ok(()) => Phase::Running(None),
                    Err(error) => {
                        crate::log!("[Stem addon] {error}");
                        Phase::Error(error)
                    }
                };
            }
            Action::Cancel => addon.owner.cancel(),
            Action::Close => {
                if matches!(phase, Phase::Running(_)) {
                    addon.owner.cancel();
                }
                return;
            }
            Action::None => {}
        }
        self.stem_setup.dialog = Some((kind, phase));
    }
}

pub(super) fn draw_preferences(
    ui: &mut egui::Ui,
    views: &[StemPreferencesView; 2],
) -> Option<(StemModelKind, PreferenceAction)> {
    let mut intent = None;
    for (i, &mode) in crate::app::stem_preparation::offered_stem_modes()
        .iter()
        .enumerate()
    {
        let kind = StemModelKind::from_mode(mode);
        let view = &views[mode.index()];
        if i != 0 {
            ui.separator();
        }
        ui.strong(title(kind));
        ui.label(&view.status);
        ui.label(format!(
            "{} (約 {:.2} GB)",
            model_name(kind),
            kind.model_bytes() as f64 / 1e9
        ));
        crate::ai::model_footprint::draw_stem_addon(ui, kind);
        if let Some(reason) = view.gpu.reason() {
            ui.label(reason);
        }
        ui.add(egui::Label::new(format!("保存先: {}", view.path.display())).truncate())
            .on_hover_text(view.path.display().to_string());
        let (download, remove, folder) = super::model_addon::draw_actions_with_folder(
            ui,
            !view.can_download,
            view.can_remove,
            view.can_open_folder,
        );
        if download {
            intent = Some((kind, PreferenceAction::Download));
        }
        if remove {
            intent = Some((kind, PreferenceAction::Remove));
        }
        if folder {
            intent = Some((kind, PreferenceAction::Folder));
        }
    }
    intent
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Action {
    #[default]
    None,
    Download,
    Remove,
    Cancel,
    Close,
}

fn draw_dialog(
    ctx: &egui::Context,
    kind: StemModelKind,
    phase: &Phase,
    progress: &InstallProgress,
    operation: AddonOperation,
    root: &Path,
    gpu: StemGpuAvailability,
) -> Action {
    let mut open = true;
    let mut action = Action::None;
    let screen = ctx.content_rect();
    let margin = 16.0;
    egui::Window::new(title(kind))
        .id(egui::Id::unique(("stem_model_dialog", kind.directory())))
        .order(egui::Order::Foreground)
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_pos(screen.min + egui::vec2(margin, margin))
        .default_width(520.0_f32.min((screen.width() - 2.0 * margin).max(160.0)))
        .default_height((screen.height() - 2.0 * margin).min(380.0))
        .max_height((screen.height() - 2.0 * margin).max(120.0))
        .show(ctx, |ui| {
            let draw_footer = |ui: &mut egui::Ui| {
                let mut result = Action::None;
                ui.separator();
                ui.horizontal_wrapped(|ui| match phase {
                    Phase::Confirm(_) | Phase::RemoveConfirm => {
                        let remove = matches!(phase, Phase::RemoveConfirm);
                        if ui.add_enabled(remove || gpu.can_download(), egui::Button::new(if remove { "削除する" } else { "ダウンロード" })).clicked() {
                            result = if remove { Action::Remove } else { Action::Download };
                        }
                        if ui.button("今はしない").clicked() { result = Action::Close; }
                    }
                    Phase::Running(_) => {
                        if super::model_addon::draw_download_cancel(ui, operation) { result = Action::Cancel; }
                    }
                    _ => {
                        if ui.button("閉じる").clicked() { result = Action::Close; }
                    }
                });
                result
            };
            let footer = super::measured_footer::MeasuredFooter::new(ui, draw_footer);
            let height = footer.body_height_at_least(ui, 20.0);
            ui.style_mut().spacing.scroll = super::non_overlapping_dialog_scroll_style(ui.style().spacing.scroll);
            super::measured_footer::MeasuredFooter::observe(ui, |ui| {
                egui::ScrollArea::vertical().max_height(height).auto_shrink([false, true]).show(ui, |ui| {
                    match phase {
                        Phase::Confirm(_) => {
                            ui.label(description(kind));
                            ui.label(format!("取得するもの: {} (約 {:.2} GB)", model_name(kind), kind.model_bytes() as f64 / 1e9));
                            crate::ai::model_footprint::draw_stem_addon(ui, kind);
                            ui.label(match kind {
                                StemModelKind::Vocal => "ライセンス: MIT License (ライセンスと NOTICE を同時に取得)",
                                StemModelKind::Four => "ライセンス: MIT License (著作権表示 2 件と NOTICE を同時に取得)",
                            });
                            ui.label(format!("取得元: mImageViewer の GitHub Releases ({})", release(kind)));
                            ui.label("曲や分けた音は PC の外へ出ません。");
                            if let Some(reason) = gpu.reason() { ui.label(reason); }
                        }
                        Phase::Running(_) => super::model_addon::draw_download_status(ui, progress, operation),
                        Phase::RemoveConfirm => { ui.label("追加モデルを削除しますか？"); ui.label("必要になったら再ダウンロードできます。"); }
                        Phase::OpeningFolder(_) => { ui.label("フォルダを開いています..."); }
                        Phase::Done => { ui.label("モデルを導入しました。"); }
                        Phase::Cancelled => super::model_addon::draw_download_cancelled(ui),
                        Phase::Error(error) => { ui.colored_label(ui.visuals().error_fg_color, format!("モデルの処理に失敗しました: {error}")); }
                    }
                    ui.label(format!("保存先: {}", root.display()));
                })
            });
            action = footer.show(ui, draw_footer);
        });
    if !open { Action::Close } else { action }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::os_theme::ResolvedTheme;
    use egui_kittest::kittest::{NodeT, Queryable};

    fn fixture(installed: bool, gpu: StemGpuAvailability) -> StemSetup {
        let mut setup = StemSetup {
            models: StemModelKind::ALL.map(|kind| {
                StemAddon::new(
                    kind,
                    PathBuf::from("C:/disposable/addons").join(kind.directory()),
                )
            }),
            dialog: None,
            test_adapter: None,
        };
        for kind in StemModelKind::ALL {
            let owner = &mut setup.model_mut(kind).owner;
            let status = if installed {
                AddonStatus::Valid {
                    model_id: kind.model_id().into(),
                    bytes: kind.model_bytes(),
                    model_path: owner
                        .root()
                        .join("packs")
                        .join(kind.model_id())
                        .join(kind.filename()),
                    mmproj_path: None,
                }
            } else {
                AddonStatus::Missing
            };
            owner.set_status_for_test(status);
            assert_eq!(setup.view(kind, gpu).can_remove, installed);
        }
        setup
    }

    #[test]
    fn stem_1406_four_download_dialog_popup_availability() {
        let mut failures = Vec::new();
        let ctx = egui::Context::default();
        for popup in [false, true] {
            for phase in [
                "confirm",
                "remove_confirm",
                "install",
                "remove",
                "done",
                "cancelled",
                "error",
                "folder",
            ] {
                let mut app = crate::app::setup_app_for_test();
                app.stem_setup.part_model_for_test(false);
                let (tx, rx) = mpsc::channel();
                let active = match phase {
                    "confirm" => Phase::Confirm(DownloadOrigin::Preferences),
                    "remove_confirm" => Phase::RemoveConfirm,
                    "install" => Phase::Running(Some(DownloadOrigin::Preferences)),
                    "remove" => Phase::Running(None),
                    "done" => Phase::Done,
                    "cancelled" => Phase::Cancelled,
                    "error" => Phase::Error("fixture".into()),
                    _ => Phase::OpeningFolder(rx),
                };
                app.stem_setup.dialog = Some((StemModelKind::Vocal, active));
                let allowed = matches!(phase, "done" | "cancelled" | "error");
                let expected = if matches!(phase, "install" | "remove") {
                    PartAvailability::Busy
                } else {
                    PartAvailability::Missing
                };
                let actual = app.stem_setup.popup_availability(StemMode::Four);
                let raw = app.stem_setup.availability(StemMode::Four);
                // The popup must show the same answer, not the raw one.
                let state = app.part_popup_state(0);
                if (state.availability, state.other_availability) != (expected, expected) {
                    failures.push(format!(
                        "{phase} popup={popup}: the popup shows {:?} / {:?}",
                        state.availability, state.other_availability
                    ));
                }
                let view = app
                    .stem_setup
                    .view(StemModelKind::Four, StemGpuAvailability::Available);
                let opened = if popup {
                    app.request_stem_download_confirmation(&ctx, StemMode::Four)
                } else {
                    app.stem_setup.request(
                        StemModelKind::Four,
                        PreferenceAction::Download,
                        DownloadOrigin::Preferences,
                        StemGpuAvailability::Available,
                        &ctx,
                    );
                    matches!(
                        app.stem_setup.dialog,
                        Some((
                            StemModelKind::Four,
                            Phase::Confirm(DownloadOrigin::Preferences)
                        ))
                    )
                };
                if (actual, raw, view.can_download, opened)
                    != (expected, PartAvailability::Missing, allowed, allowed)
                {
                    failures.push(format!(
                        "{phase} popup={popup}: {actual:?} raw={raw:?} view={} opened={opened}",
                        view.can_download
                    ));
                }
                if !allowed {
                    // A refused request leaves the shown dialog exactly as it was.
                    let mut kept = match (phase, &app.stem_setup.dialog) {
                        ("confirm", Some((kind, Phase::Confirm(origin)))) => {
                            *kind == StemModelKind::Vocal && *origin == DownloadOrigin::Preferences
                        }
                        ("remove_confirm", Some((kind, Phase::RemoveConfirm)))
                        | ("remove", Some((kind, Phase::Running(None))))
                        | ("folder", Some((kind, Phase::OpeningFolder(_)))) => {
                            *kind == StemModelKind::Vocal
                        }
                        ("install", Some((kind, Phase::Running(Some(origin))))) => {
                            *kind == StemModelKind::Vocal && *origin == DownloadOrigin::Preferences
                        }
                        _ => false,
                    };
                    if phase == "folder" {
                        // The original worker still reports to it.
                        kept &= tx.send(Err("fixture".into())).is_ok();
                        app.stem_setup.poll_folder(&ctx);
                        kept &= matches!(
                            &app.stem_setup.dialog,
                            Some((StemModelKind::Vocal, Phase::Error(error))) if error == "fixture"
                        );
                    }
                    if !kept {
                        failures.push(format!("{phase} popup={popup}: the dialog was replaced"));
                    }
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn stem_1406_part_availability_table() {
        use PartAvailability as A;
        use StemGpuAvailability as G;
        let kind = StemModelKind::Vocal;
        let unscanned = StemAddon::new(kind, PathBuf::from("fixture"));
        assert_eq!(
            part_availability(&unscanned.owner, G::Available),
            A::Checking
        );
        for installed in [false, true] {
            let mut setup = fixture(installed, G::Available);
            let owner = &mut setup.model_mut(kind).owner;
            for (gpu, expected) in [
                (G::Checking, A::Checking),
                (G::Unavailable, A::Gpu(G::Unavailable)),
                (G::NoDedicatedMemory, A::Gpu(G::NoDedicatedMemory)),
                (G::Insufficient(1), A::Gpu(G::Insufficient(1))),
                (
                    G::Available,
                    if installed { A::Available } else { A::Missing },
                ),
            ] {
                assert_eq!(part_availability(owner, gpu), expected);
            }
            owner.set_status_for_test(AddonStatus::Corrupt("fixture".into()));
            assert_eq!(part_availability(owner, G::Available), A::Missing);
            for op in [
                AddonOperation::Installing,
                AddonOperation::Cancelling,
                AddonOperation::Removing,
            ] {
                owner.set_operation_for_test(op);
                assert_eq!(part_availability(owner, G::Available), A::Busy);
            }
        }
    }

    #[test]
    fn stem_1406_insufficient_gpu_allows_installed_remove_and_blocks_download() {
        let gpu = StemGpuAvailability::Insufficient(1);
        let mut setup = fixture(true, gpu);
        for kind in StemModelKind::ALL {
            let view = setup.view(kind, gpu);
            assert!(!view.can_download);
            assert!(view.can_remove);
            assert!(view.can_open_folder);
            setup.request(
                kind,
                PreferenceAction::Download,
                DownloadOrigin::Preferences,
                gpu,
                &egui::Context::default(),
            );
            assert!(setup.dialog.is_none());
            setup.request(
                kind,
                PreferenceAction::Remove,
                DownloadOrigin::Preferences,
                gpu,
                &egui::Context::default(),
            );
            assert!(matches!(setup.dialog, Some((active, Phase::RemoveConfirm)) if active == kind));
            assert_eq!(setup.model(kind).owner.operation(), AddonOperation::None);
            setup.dialog = None;
        }
        for (mode, kind) in [
            (StemMode::Vocals, StemModelKind::Vocal),
            (StemMode::Four, StemModelKind::Four),
        ] {
            let (path, version) = setup.installed_model(mode).unwrap();
            assert!(path.ends_with(kind.filename()));
            assert_eq!(version, kind.model_id());
        }
    }

    #[test]
    fn stem_1406_preferences_download_opens_confirmation_without_install() {
        let gpu = StemGpuAvailability::Available;
        let mut setup = fixture(false, gpu);
        for kind in StemModelKind::ALL {
            setup.request(
                kind,
                PreferenceAction::Download,
                DownloadOrigin::Preferences,
                gpu,
                &egui::Context::default(),
            );
            assert!(matches!(setup.dialog, Some((active, Phase::Confirm(_))) if active == kind));
            assert!(setup.modal_open());
            assert_eq!(setup.model(kind).owner.operation(), AddonOperation::None);
            setup.dialog = None;
        }
    }

    #[test]
    fn stem_1406_one_escape_closes_preferences_and_keeps_the_download_window() {
        for dirty in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            app.stem_setup = fixture(false, StemGpuAvailability::Available);
            app.stem_setup.dialog = Some((StemModelKind::Vocal, Phase::Running(None)));
            app.open_preferences_page(crate::ui_dialogs::preferences::PreferencesPage::Startup);
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(1600.0, 900.0))
                .build_ui_state(
                    |ui, app| {
                        app.show_preferences_dialog(ui.ctx());
                        app.show_stem_addon_dialog(ui.ctx());
                    },
                    app,
                );
            harness.run_steps(3);
            if dirty {
                let settings = &mut harness.state_mut().pref_state.as_mut().unwrap().settings;
                settings.stem_cache_max_bytes += 1;
            }
            harness.key_press(egui::Key::Escape);
            harness.run_steps(1);
            assert_eq!(harness.state().show_preferences, dirty);
            assert_eq!(harness.state().show_preferences_discard_confirm, dirty);
            assert!(matches!(
                harness.state().stem_setup.dialog,
                Some((StemModelKind::Vocal, Phase::Running(None)))
            ));
            if !dirty {
                // On its own the window still cancels with Escape.
                harness.key_press(egui::Key::Escape);
                harness.run_steps(1);
                assert!(harness.state().stem_setup.dialog.is_none());
            }
        }
    }

    #[test]
    fn stem_1406_escape_closes_the_result_window_before_preferences() {
        for phase in [Phase::Done, Phase::Cancelled, Phase::Error("x".into())] {
            let mut app = crate::app::setup_app_for_test();
            app.stem_setup = fixture(false, StemGpuAvailability::Available);
            app.stem_setup.dialog = Some((StemModelKind::Four, phase));
            app.open_preferences_page(crate::ui_dialogs::preferences::PreferencesPage::Startup);
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(1600.0, 900.0))
                .build_ui_state(
                    |ui, app| {
                        app.show_preferences_dialog(ui.ctx());
                        app.show_stem_addon_dialog(ui.ctx());
                    },
                    app,
                );
            harness.run_steps(3);
            harness.key_press(egui::Key::Escape);
            harness.run_steps(1);
            assert!(harness.state().stem_setup.dialog.is_none());
            assert!(harness.state().show_preferences);
            harness.key_press(egui::Key::Escape);
            harness.run_steps(1);
            assert!(!harness.state().show_preferences);
        }
    }

    #[test]
    fn stem_1406_missing_model_cannot_be_downloaded_without_a_known_large_gpu() {
        for gpu in [
            StemGpuAvailability::Insufficient(1),
            StemGpuAvailability::Checking,
            StemGpuAvailability::Unavailable,
            StemGpuAvailability::NoDedicatedMemory,
        ] {
            for kind in StemModelKind::ALL {
                let mut setup = fixture(false, gpu);
                assert!(!setup.view(kind, gpu).can_download);
                setup.request(
                    kind,
                    PreferenceAction::Download,
                    DownloadOrigin::Preferences,
                    gpu,
                    &egui::Context::default(),
                );
                assert!(setup.dialog.is_none());
                let mut harness = crate::test_ui::builder()
                    .with_context_setup(crate::ui_fonts::configure_fonts)
                    .with_size(egui::vec2(1093.0, 614.0))
                    .build_ui(|ui| {
                        draw_dialog(
                            ui.ctx(),
                            kind,
                            &Phase::Confirm(DownloadOrigin::Preferences),
                            &InstallProgress::default(),
                            AddonOperation::None,
                            Path::new("C:/disposable/addons"),
                            gpu,
                        );
                    });
                harness.run_steps(3);
                assert!(
                    harness
                        .get_by_label("ダウンロード")
                        .accesskit_node()
                        .is_disabled()
                );
            }
        }
    }

    #[test]
    fn stem_1406_confirmation_snapshot() {
        let mut snapshots = egui_kittest::SnapshotResults::default();
        for (theme, suffix) in [
            (ResolvedTheme::Dark, "dark"),
            (ResolvedTheme::Light, "light"),
        ] {
            for kind in StemModelKind::ALL {
                let root = PathBuf::from("C:/disposable/addons").join(kind.directory());
                let mut harness = crate::test_ui::builder()
                    .with_context_setup(crate::ui_fonts::configure_fonts)
                    .with_size(egui::vec2(1093.0, 614.0))
                    .build_ui(|ui| {
                        crate::os_theme::apply_resolved(ui.ctx(), theme);
                        draw_dialog(
                            ui.ctx(),
                            kind,
                            &Phase::Confirm(DownloadOrigin::Preferences),
                            &InstallProgress::Idle,
                            AddonOperation::None,
                            &root,
                            StemGpuAvailability::Available,
                        );
                    });
                harness.run_steps(3);
                for label in ["ダウンロード", "今はしない"] {
                    assert!(harness.get_by_label(label).rect().bottom() <= 614.0);
                }
                harness.snapshot(format!("stem_1406_confirm_{}_{suffix}", kind.directory()));
                snapshots.extend(harness.take_snapshot_results());
            }
        }
        snapshots.unwrap();
    }

    #[test]
    fn stem_1406_preferences_snapshot() {
        let mut snapshots = egui_kittest::SnapshotResults::default();
        for (theme, suffix) in [
            (ResolvedTheme::Dark, "dark"),
            (ResolvedTheme::Light, "light"),
        ] {
            for (installed, gpu, state) in [
                (false, StemGpuAvailability::Available, "missing"),
                (true, StemGpuAvailability::Available, "installed"),
                (
                    true,
                    StemGpuAvailability::Insufficient(2 * (1 << 30)),
                    "gpu_insufficient",
                ),
            ] {
                let setup = fixture(installed, gpu);
                let views = StemModelKind::ALL.map(|kind| setup.view(kind, gpu));
                let mut harness = crate::test_ui::builder()
                    .with_context_setup(crate::ui_fonts::configure_fonts)
                    .with_size(egui::vec2(1093.0, 614.0))
                    .build_ui(|ui| {
                        crate::os_theme::apply_resolved(ui.ctx(), theme);
                        ui.heading("パート別の音量の追加モデル");
                        draw_preferences(ui, &views);
                    });
                harness.run_steps(3);
                for label in ["ダウンロード", "削除", "フォルダを開く"] {
                    let nodes: Vec<_> = harness.get_all_by_label(label).collect();
                    assert_eq!(nodes.len(), 2);
                    assert!(nodes.iter().all(|node| node.rect().bottom() <= 614.0));
                }
                harness.snapshot(format!("stem_1406_preferences_{state}_{suffix}"));
                snapshots.extend(harness.take_snapshot_results());
            }
        }
        snapshots.unwrap();
    }
}
