//! Main-window modal owner for a single clipboard HTML snapshot.
use crate::app::{ActionSurface, App};
use crate::clipboard_capture::{
    CaptureIntent, SelectionSnapshot,
    fetch::{CaptureDestination, CaptureFetchEvent, CaptureFetchSession, FetchedImage},
};
use egui::{self, TextureHandle};
use std::collections::HashSet;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SelectionPhase {
    Fetching,
    Saving { completed: usize, total: usize },
}

impl SelectionPhase {
    fn can_close(self) -> bool {
        matches!(self, Self::Fetching)
    }
}

enum CaptureCell {
    Pending,
    Ready {
        image: FetchedImage,
        texture: TextureHandle,
        selected: bool,
    },
    Failed(String),
    Duplicate,
}

pub(crate) struct CaptureSelection {
    snapshot: Arc<SelectionSnapshot>,
    session: CaptureFetchSession,
    phase: SelectionPhase,
    cells: Vec<CaptureCell>,
    hashes: HashSet<[u8; 32]>,
    minimum: u32,
    fetched: usize,
    fetch_complete: bool,
}

impl CaptureSelection {
    fn selected_images(&self) -> Vec<FetchedImage> {
        self.cells
            .iter()
            .filter_map(|cell| match cell {
                CaptureCell::Ready {
                    image,
                    selected: true,
                    ..
                } if image.width.min(image.height) >= self.minimum => Some(image.clone()),
                _ => None,
            })
            .collect()
    }
}

impl App {
    pub(crate) fn capture_selection_open(&self) -> bool {
        self.capture_selection.is_some()
    }

    #[cfg(all(windows, feature = "test-script"))]
    pub(crate) fn clipboard_capture_smoke_selection(&self) -> Option<(bool, usize, String, u32)> {
        let selection = self.capture_selection.as_ref()?;
        let destination = match &selection.snapshot.intent {
            CaptureIntent::Manual { destination } => destination.display().to_string(),
            CaptureIntent::Automatic { snapshot } => snapshot
                .config
                .destination
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_default(),
        };
        Some((
            selection.fetch_complete,
            selection.selected_images().len(),
            destination,
            selection.minimum,
        ))
    }

    pub(crate) fn handle_capture_selection(
        &mut self,
        snapshot: Arc<SelectionSnapshot>,
        ctx: &egui::Context,
        activate: impl FnOnce(&mut Self, &egui::Context),
    ) {
        let automatic = matches!(&snapshot.intent, CaptureIntent::Automatic { .. });
        if automatic && self.capture_selection_open() {
            return;
        }
        if !self.clipboard_capture_admission_allowed() {
            if automatic {
                self.clipboard_capture_service
                    .resolve_selection(snapshot.token, false);
            } else {
                self.show_feedback_warning_on(
                    "一覧画面で Ctrl+V を押すと開けます".into(),
                    ActionSurface::MainWindow,
                );
            }
            return;
        }
        if snapshot.html.candidates.is_empty() {
            self.show_feedback_warning_on(
                "取り込める画像がありません".into(),
                ActionSurface::MainWindow,
            );
            return;
        }
        let destination = match &snapshot.intent {
            CaptureIntent::Manual { destination } => {
                CaptureDestination::Direct(destination.clone())
            }
            CaptureIntent::Automatic { snapshot } => {
                // The resolver is already started by S1. A pending default is
                // resolved on the fetch worker, never by a shell call in UI.
                CaptureDestination::Monthly(snapshot.config.destination.clone())
            }
        };
        if self.capture_fetch_service.is_none() {
            self.capture_fetch_service =
                crate::clipboard_capture::fetch::CaptureFetchService::new(crate::data_dir::get())
                    .map_err(|error| crate::logger::log(format!("clipboard_capture: {error}")))
                    .ok();
        }
        let Some(service) = &self.capture_fetch_service else {
            self.show_feedback_warning_on(
                "画像の取得を開始できませんでした".into(),
                ActionSurface::MainWindow,
            );
            return;
        };
        let session = service.start_with_idle_activity(
            snapshot.html.page_url.clone(),
            snapshot.html.candidates.clone(),
            destination,
            snapshot.timestamp.clone(),
            ctx.clone(),
            Some(self.idle_prepare.owner.activity_source()),
        );
        if automatic {
            self.clipboard_capture_service
                .resolve_selection(snapshot.token, true);
        }
        self.clipboard_capture_service.set_selection_open(true);
        self.capture_selection = Some(CaptureSelection {
            cells: (0..snapshot.html.candidates.len())
                .map(|_| CaptureCell::Pending)
                .collect(),
            snapshot,
            session,
            phase: SelectionPhase::Fetching,
            hashes: HashSet::new(),
            minimum: self.settings.clipboard_capture_min_short_side_px,
            fetched: 0,
            fetch_complete: false,
        });
        if automatic {
            activate(self, ctx);
        }
        ctx.request_repaint();
    }

    pub(crate) fn poll_capture_selection(&mut self, ctx: &egui::Context) {
        let Some(selection) = self.capture_selection.as_mut() else {
            return;
        };
        let mut uploads = 0;
        let mut finished = None;
        while uploads < 2 {
            let Ok(event) = selection.session.results.try_recv() else {
                break;
            };
            match event {
                CaptureFetchEvent::Fetched { index, result } => {
                    selection.fetched += 1;
                    let cell = match result {
                        Ok(mut image) => {
                            if !selection.hashes.insert(image.content_hash) {
                                CaptureCell::Duplicate
                            } else {
                                let thumbnail = std::mem::replace(
                                    &mut image.thumbnail,
                                    egui::ColorImage::new([0, 0], Vec::new()),
                                );
                                let texture = ctx.load_texture(
                                    format!(
                                        "clipboard-capture-{}-{index}",
                                        selection.snapshot.token
                                    ),
                                    thumbnail,
                                    egui::TextureOptions::LINEAR,
                                );
                                uploads += 1;
                                CaptureCell::Ready {
                                    image,
                                    texture,
                                    selected: true,
                                }
                            }
                        }
                        Err(error) => CaptureCell::Failed(error),
                    };
                    if let Some(slot) = selection.cells.get_mut(index) {
                        *slot = cell;
                    }
                }
                CaptureFetchEvent::FetchComplete => selection.fetch_complete = true,
                CaptureFetchEvent::SaveProgress { completed, total } => {
                    selection.phase = SelectionPhase::Saving { completed, total };
                }
                CaptureFetchEvent::SaveComplete(summary) => {
                    finished = Some(summary);
                    break;
                }
            }
        }
        if !selection.session.results.is_empty() {
            ctx.request_repaint();
        }
        if let Some(summary) = finished {
            let mut text = format!("{} 枚保存しました", summary.saved);
            if summary.failed > 0 {
                text.push_str(&format!(" (保存失敗 {} 枚)", summary.failed));
            }
            if summary.metadata_failed > 0 {
                text.push_str(&format!(
                    " (出どころの記録失敗 {} 件)",
                    summary.metadata_failed
                ));
            }
            if let Some(error) = summary.errors.first() {
                text.push_str(&format!(": {error}"));
            }
            self.capture_selection = None;
            self.clipboard_capture_service.set_selection_open(false);
            self.show_feedback_result_on(
                text,
                ActionSurface::MainWindow,
                crate::feedback::FeedbackKind::result(
                    summary.failed > 0 || summary.metadata_failed > 0 || !summary.errors.is_empty(),
                ),
            );
            ctx.request_repaint();
        }
    }

    pub(crate) fn show_capture_selection_dialog(&mut self, ctx: &egui::Context) {
        let escape = self.dialog_escape_pressed(ctx);
        let Some(selection) = self.capture_selection.as_mut() else {
            return;
        };
        let can_close = selection.phase.can_close();
        let mut open = true;
        let mut close = can_close && escape;
        let mut save = false;
        let style = ctx.global_style();
        let text_height = super::text_row_height(ctx, &egui::TextStyle::Body);
        let button_height = style
            .spacing
            .interact_size
            .y
            .max(text_height + 2.0 * style.spacing.button_padding.y);
        let label_rows = if selection.snapshot.html.omitted > 0 {
            3.0
        } else {
            2.0
        };
        let footer_height = 6.0 + button_height + 2.0 * style.spacing.item_spacing.y;
        let initial_height = (ctx.content_rect().height() - 260.0).clamp(160.0, 460.0)
            + label_rows * (text_height + style.spacing.item_spacing.y)
            + button_height
            + 6.0
            + 2.0 * style.spacing.item_spacing.y
            + footer_height
            + super::window_decoration_height(ctx);
        let default_pos = ctx.content_rect().min + egui::vec2(60.0, 40.0);
        let window = egui::Window::new("クリップボードの画像を選んで保存")
            .drag_area(egui::WindowDrag::Anywhere)
            .id(egui::Id::unique("clipboard-capture-selection"))
            .default_pos(default_pos)
            .default_width(720.0)
            .default_height(initial_height.min(ctx.content_rect().bottom() - default_pos.y))
            .min_width(450.0)
            .resizable(true)
            .collapsible(false)
            // Removing the button while saving would also change the title height.
            .open(&mut open)
            .close_button_enabled(can_close);
        let domain = url::Url::parse(&selection.snapshot.html.page_url)
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned))
            .unwrap_or_default();
        window.show(ctx, |ui| {
            let actions = draw_selection_contents(
                ui,
                ctx,
                &domain,
                selection.snapshot.html.omitted,
                &mut selection.cells,
                &mut selection.minimum,
                selection.phase,
                selection.fetched,
                selection.fetch_complete,
            );
            save = actions.save;
            close |= actions.close;
        });
        // Drawing only updates the live preference; settings persistence belongs
        // to the settings save boundary rather than the UI frame.
        self.settings.clipboard_capture_min_short_side_px = selection.minimum;
        if save {
            let images = selection.selected_images();
            let total = images.len();
            match selection.session.save(images) {
                Ok(()) => {
                    selection.phase = SelectionPhase::Saving {
                        completed: 0,
                        total,
                    }
                }
                Err(error) => {
                    self.show_feedback_warning_on(error, ActionSurface::MainWindow);
                    return;
                }
            }
        }
        // Save can enter Saving in this same frame as Esc or a close click.
        // Permission belongs to the phase at the final transition boundary.
        if selection.phase.can_close() && (close || !open) {
            self.capture_selection = None;
            self.clipboard_capture_service.set_selection_open(false);
            ctx.request_repaint();
        }
    }
}

#[derive(Default)]
struct SelectionActions {
    save: bool,
    close: bool,
}

fn selected_count(cells: &[CaptureCell], minimum: u32) -> usize {
    cells.iter().filter(|cell| matches!(cell,
        CaptureCell::Ready { image, selected: true, .. } if image.width.min(image.height) >= minimum
    )).count()
}

#[allow(clippy::too_many_arguments)]
fn draw_selection_contents(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    domain: &str,
    omitted: usize,
    cells: &mut [CaptureCell],
    minimum: &mut u32,
    phase: SelectionPhase,
    fetched: usize,
    fetch_complete: bool,
) -> SelectionActions {
    let can_close = phase.can_close();
    let mut actions = SelectionActions::default();
    ui.label(format!("出どころ: {domain}"));
    ui.label(format!("取得: {} / {} 件", fetched, cells.len()));
    if omitted > 0 {
        ui.label(format!("上限のため省略: {} 件", omitted));
    }
    ui.add_enabled_ui(can_close, |ui| {
        ui.horizontal_wrapped(|ui| {
            let label = ui.label("最小サイズ (短辺 px)");
            ui.add(
                egui::DragValue::new(minimum)
                    .range(0..=crate::settings::CLIPBOARD_CAPTURE_MIN_SHORT_SIDE_MAX_PX),
            )
            .labelled_by(label.id);
            for (label, selected) in [("全選択", true), ("全解除", false)] {
                if ui.button(label).clicked() {
                    for cell in cells.iter_mut() {
                        if let CaptureCell::Ready {
                            selected: checked, ..
                        } = cell
                        {
                            *checked = selected;
                        }
                    }
                }
            }
        });
    });
    ui.separator();
    let visible: Vec<usize> = cells
        .iter()
        .enumerate()
        .filter_map(|(index, cell)| match cell {
            CaptureCell::Duplicate => None,
            CaptureCell::Ready { image, .. } if image.width.min(image.height) < *minimum => None,
            _ => Some(index),
        })
        .collect();
    let columns = ((ui.available_width() / 150.0) as usize).max(1);
    let rows = visible.len().div_ceil(columns);
    let text_height = super::text_row_height(ui.ctx(), &egui::TextStyle::Body);
    let button_height = ui
        .spacing()
        .interact_size
        .y
        .max(text_height + 2.0 * ui.spacing().button_padding.y);
    let footer_height = 6.0 + button_height + 2.0 * ui.spacing().item_spacing.y;
    let height = (ctx.content_rect().height() - 260.0)
        .clamp(160.0, 460.0)
        .min((ui.available_height() - footer_height).max(1.0));
    ui.style_mut().spacing.scroll =
        super::non_overlapping_dialog_scroll_style(ui.style().spacing.scroll);
    egui::ScrollArea::vertical()
        .scroll_source(egui::scroll_area::ScrollSource {
            drag: egui::scroll_area::DragScroll::Always,
            ..Default::default()
        })
        .id_salt("clipboard-capture-cells")
        .auto_shrink([false, false])
        .max_height(height)
        .show_rows(ui, 166.0, rows, |ui, range| {
            for row in range {
                ui.horizontal(|ui| {
                    for &index in visible.iter().skip(row * columns).take(columns) {
                        ui.allocate_ui_with_layout(
                            egui::vec2(142.0, 160.0),
                            egui::Layout::top_down(egui::Align::Center),
                            |ui| {
                                draw_capture_cell(ui, &mut cells[index], can_close);
                            },
                        );
                    }
                });
            }
        });
    ui.separator();
    let selected = selected_count(cells, *minimum);
    ui.horizontal(|ui| {
        let label = format!("選んだ {selected} 枚を保存");
        let save = ui.add_enabled(
            can_close && fetch_complete && selected > 0,
            egui::Button::new(label.as_str()),
        );
        #[cfg(all(windows, feature = "test-script"))]
        crate::test_script::register_clickable_widget(&label, &save);
        actions.save = save.clicked();
        actions.close |= ui
            .add_enabled(can_close, egui::Button::new("閉じる"))
            .clicked();
        if let SelectionPhase::Saving { completed, total } = phase {
            ui.label(format!("保存中: {completed} / {total} 枚"));
        }
    });

    actions
}

#[doc(hidden)]
pub fn draw_capture_selection_snapshot_fixture(ui: &mut egui::Ui, saving: bool) {
    let ctx = ui.ctx().clone();
    let mut preview = FetchedImage::snapshot_preview();
    let texture = crate::ui_helpers::load_snapshot_texture(
        &ctx,
        "clipboard-capture-snapshot-preview",
        std::mem::replace(
            &mut preview.thumbnail,
            egui::ColorImage::new([0, 0], Vec::new()),
        ),
        egui::TextureOptions::LINEAR,
    );
    let second = if saving {
        let mut image = FetchedImage::snapshot_preview();
        image.width = 640;
        image.height = 480;
        image.content_hash = [1; 32];
        let texture = crate::ui_helpers::load_snapshot_texture(
            &ctx,
            "clipboard-capture-snapshot-second",
            std::mem::replace(
                &mut image.thumbnail,
                egui::ColorImage::new([0, 0], Vec::new()),
            ),
            egui::TextureOptions::LINEAR,
        );
        CaptureCell::Ready {
            image,
            texture,
            selected: true,
        }
    } else {
        CaptureCell::Pending
    };
    let mut cells = vec![
        CaptureCell::Ready {
            image: preview,
            texture,
            selected: true,
        },
        second,
        CaptureCell::Failed("取得できませんでした (403)".into()),
        CaptureCell::Failed("画像が大きすぎます".into()),
    ];
    let phase = if saving {
        SelectionPhase::Saving {
            completed: 1,
            total: 2,
        }
    } else {
        SelectionPhase::Fetching
    };
    ui.heading("クリップボードの画像を選んで保存");
    draw_selection_contents(
        ui,
        &ctx,
        "www.example.com",
        3,
        &mut cells,
        &mut 100,
        phase,
        if saving { 4 } else { 3 },
        saving,
    );
}

fn draw_capture_cell(ui: &mut egui::Ui, cell: &mut CaptureCell, enabled: bool) {
    match cell {
        CaptureCell::Pending => {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_min_size(egui::vec2(128.0, 120.0));
                ui.label("取得中");
            });
        }
        CaptureCell::Failed(error) => {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_min_size(egui::vec2(128.0, 120.0));
                ui.colored_label(ui.visuals().error_fg_color, error.as_str());
            });
            ui.add_enabled(false, egui::Checkbox::new(&mut false, "選択不可"));
        }
        CaptureCell::Ready {
            image,
            texture,
            selected,
        } => {
            ui.add(
                egui::Image::new(&*texture)
                    .fit_to_exact_size(egui::vec2(128.0, 120.0))
                    .maintain_aspect_ratio(true),
            );
            ui.add_enabled(
                enabled,
                egui::Checkbox::new(selected, format!("{} × {}", image.width, image.height)),
            );
        }
        CaptureCell::Duplicate => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use egui_kittest::kittest::{NodeT, Queryable};

    #[test]
    fn clipboard_saving_buttons_are_disabled_and_do_not_request_actions() {
        let app = crate::app::setup_app_for_test();
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(900.0, 700.0))
            .build_ui_state(
                |ui, (app, actions): &mut (crate::app::AppTestEnvForTest, SelectionActions)| {
                    let ctx = ui.ctx().clone();
                    if app.capture_selection.is_none() {
                        app.dialog_stability_clipboard(&ctx, true);
                    }
                    let selection = app.capture_selection.as_mut().unwrap();
                    let next = draw_selection_contents(
                        ui,
                        &ctx,
                        "example.invalid",
                        0,
                        &mut selection.cells,
                        &mut selection.minimum,
                        selection.phase,
                        selection.fetched,
                        selection.fetch_complete,
                    );
                    actions.save |= next.save;
                    actions.close |= next.close;
                },
                (app, SelectionActions::default()),
            );
        harness.run_steps(4);
        for label in ["選んだ 1 枚を保存", "閉じる"] {
            assert!(harness.get_by_label(label).accesskit_node().is_disabled());
            harness.get_by_label(label).click();
            harness.run_steps(2);
            assert!(!harness.state().1.save);
            assert!(!harness.state().1.close);
        }
    }

    #[test]
    fn clipboard_saving_keeps_both_action_buttons_in_place() {
        assert_saving_keeps_action_buttons_in_place(false);
    }

    #[test]
    fn clipboard_saving_keeps_both_action_buttons_in_place_after_dragging_taller() {
        assert_saving_keeps_action_buttons_in_place(true);
    }

    fn assert_saving_keeps_action_buttons_in_place(drag_taller: bool) {
        let app = crate::app::setup_app_for_test();
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(900.0, if drag_taller { 1200.0 } else { 700.0 }))
            .build_ui_state(
                |ui, app: &mut crate::app::AppTestEnvForTest| {
                    if app.capture_selection.is_none() {
                        app.dialog_stability_clipboard(ui.ctx(), false);
                        let selection = app.capture_selection.as_mut().unwrap();
                        let CaptureCell::Ready { image, texture, .. } = &selection.cells[0] else {
                            unreachable!()
                        };
                        let (image, texture) = (image.clone(), texture.clone());
                        selection.cells.extend((1..20).map(|_| CaptureCell::Ready {
                            image: image.clone(),
                            texture: texture.clone(),
                            selected: false,
                        }));
                        selection.fetched = selection.cells.len();
                    }
                    app.show_capture_selection_dialog(ui.ctx());
                },
                app,
            );
        harness.run_steps(8);
        let id = egui::Id::unique("clipboard-capture-selection");
        let window_rect = |harness: &egui_kittest::Harness<'_, crate::app::AppTestEnvForTest>| {
            harness.ctx.memory(|memory| memory.area_rect(id)).unwrap()
        };
        if drag_taller {
            // Drag the real bottom edge; do not seed remembered Window sizes. The drawn
            // frame follows its contents and the list stops at 460 points, so the frame
            // itself cannot get taller. The size asked for by the drag is still kept, and
            // that spare room is what used to let an added row push the buttons down.
            // Shrinking first shows that the drag really holds the edge.
            let opened = window_rect(&harness);
            let start = opened.center_bottom();
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            harness.hover_at(start);
            harness.run_steps(2);
            harness.event(button(start, true));
            harness.run_steps(1);
            harness.event(egui::Event::PointerMoved(start - egui::vec2(0.0, 120.0)));
            harness.run_steps(4);
            let shrunk = window_rect(&harness);
            assert!(
                (opened.height() - shrunk.height() - 120.0).abs() <= 2.0,
                "dragging the bottom edge up 120 must shrink the window: opened={} shrunk={}",
                opened.height(),
                shrunk.height()
            );
            let end = start + egui::vec2(0.0, 220.0);
            harness.event(egui::Event::PointerMoved(end));
            harness.run_steps(4);
            harness.event(button(end, false));
            harness.run_steps(8);
            let dragged = window_rect(&harness);
            assert!(
                (dragged.height() - opened.height()).abs() <= 2.0,
                "the frame must follow its contents: opened={} dragged={}",
                opened.height(),
                dragged.height()
            );
        }
        let window = window_rect(&harness);
        let save = harness.get_by_label("選んだ 1 枚を保存").rect();
        let close = harness.get_by_label("閉じる").rect();
        let list = harness.get_by_role(egui::accesskit::Role::ScrollBar).rect();
        if drag_taller {
            assert!(
                (list.height() - 460.0).abs() <= 1.0,
                "the list must be at its limit: height={}",
                list.height()
            );
        }
        harness
            .state_mut()
            .capture_selection
            .as_mut()
            .unwrap()
            .phase = SelectionPhase::Saving {
            completed: 0,
            total: 1,
        };
        harness.run_steps(8);
        assert_eq!(
            harness.get_by_label("閉じる").rect(),
            close,
            "saving moved the close button"
        );
        assert_eq!(
            harness.get_by_label("選んだ 1 枚を保存").rect(),
            save,
            "saving moved the save button"
        );
        assert_eq!(
            window_rect(&harness),
            window,
            "saving changed the window (heights: {} -> {})",
            window.height(),
            window_rect(&harness).height()
        );
        assert_eq!(
            harness.get_by_role(egui::accesskit::Role::ScrollBar).rect(),
            list,
            "saving changed the list"
        );
        for label in ["選んだ 1 枚を保存", "閉じる"] {
            assert!(
                harness.get_by_label(label).accesskit_node().is_disabled(),
                "{label} must be disabled while saving"
            );
        }
    }

    #[test]
    fn clipboard_saving_thousand_images_progress_fits_450_point_body() {
        let app = crate::app::setup_app_for_test();
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(600.0, 700.0))
            .build_ui_state(
                |ui, (app, bounds): &mut (crate::app::AppTestEnvForTest, egui::Rect)| {
                    let ctx = ui.ctx().clone();
                    if app.capture_selection.is_none() {
                        app.dialog_stability_clipboard(&ctx, true);
                        let selection = app.capture_selection.as_mut().unwrap();
                        let CaptureCell::Ready { image, texture, .. } = &selection.cells[0] else {
                            unreachable!()
                        };
                        let (mut image, texture) = (image.clone(), texture.clone());
                        image.thumbnail = egui::ColorImage::new([0, 0], Vec::new());
                        selection
                            .cells
                            .extend((1..1000).map(|_| CaptureCell::Ready {
                                image: image.clone(),
                                texture: texture.clone(),
                                selected: true,
                            }));
                        selection.phase = SelectionPhase::Saving {
                            completed: 1000,
                            total: 1000,
                        };
                        selection.fetched = 1000;
                    }
                    let response = egui::Window::new("クリップボードの画像を選んで保存")
                        .id(egui::Id::unique("clipboard-capture-width-fixture"))
                        .default_width(450.0)
                        .min_width(450.0)
                        .max_width(450.0)
                        .default_height(650.0)
                        .collapsible(false)
                        .show(&ctx, |ui| {
                            let selection = app.capture_selection.as_mut().unwrap();
                            let actions = draw_selection_contents(
                                ui,
                                &ctx,
                                "example.invalid",
                                0,
                                &mut selection.cells,
                                &mut selection.minimum,
                                selection.phase,
                                selection.fetched,
                                selection.fetch_complete,
                            );
                            assert!(!actions.save && !actions.close);
                        })
                        .unwrap();
                    *bounds = response.response.rect;
                },
                (app, egui::Rect::NOTHING),
            );
        harness.run_steps(8);
        let bounds = harness.state().1;
        assert!(bounds.width() <= 450.5, "window={bounds:?}");
        let save = harness.get_by_label("選んだ 1000 枚を保存").rect();
        let close = harness.get_by_label("閉じる").rect();
        let progress = harness.get_by_label("保存中: 1000 / 1000 枚").rect();
        for rect in [save, close, progress] {
            assert!(
                bounds.contains_rect(rect),
                "bounds={bounds:?}, rect={rect:?}"
            );
        }
        assert!(progress.left() >= close.right());
        assert!(progress.top() >= save.top() && progress.bottom() <= save.bottom());
        assert!(
            harness
                .get_by_label("選んだ 1000 枚を保存")
                .accesskit_node()
                .is_disabled()
        );
        assert!(
            harness
                .get_by_label("閉じる")
                .accesskit_node()
                .is_disabled()
        );
    }

    fn settle_pointer_target(
        harness: &mut egui_kittest::Harness<'_, crate::app::AppTestEnvForTest>,
        label: &str,
    ) {
        // `run` only waits for repaint requests; it does not establish that this
        // layout has converged. Keep the real pointer route, but measure its target
        // after convergence. A dialog that keeps growing must fail here.
        let mut previous = harness.get_by_label(label).rect();
        let mut stable_passes = 0;
        for _ in 0..16 {
            harness.step();
            let rect = harness.get_by_label(label).rect();
            stable_passes = if rect == previous {
                stable_passes + 1
            } else {
                0
            };
            if stable_passes == 2 {
                assert!(
                    harness.ctx.content_rect().contains_rect(rect),
                    "pointer target must be visible: {label}: {rect:?}"
                );
                return;
            }
            previous = rect;
        }
        panic!("pointer target never settled: {label}: {previous:?}");
    }

    fn ready_dialog() -> crate::app::AppTestEnvForTest {
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, 120, 100);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&vec![255; 120 * 100 * 4])
                .unwrap();
        }
        let url = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        );
        let app = ready_dialog_with_urls(vec![url]);
        assert_eq!(
            app.capture_selection
                .as_ref()
                .unwrap()
                .selected_images()
                .len(),
            1
        );
        app
    }

    fn ready_dialog_with_urls(urls: Vec<String>) -> crate::app::AppTestEnvForTest {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let snapshot = Arc::new(SelectionSnapshot {
            token: 77,
            html_epoch: 0,
            html: crate::clipboard_capture::html::HtmlCapture {
                page_url: "https://example.com/page".into(),
                candidates: urls,
                omitted: 0,
            },
            intent: CaptureIntent::Manual {
                destination: app.tmp.path().join("paste"),
            },
            timestamp: crate::clipboard_capture::data::CaptureTimestamp {
                stamp: "20261006-120000-000".into(),
                month: "2026-10".into(),
            },
        });
        app.handle_capture_selection(snapshot, &ctx, |_, _| panic!("manual activation"));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !app.capture_selection.as_ref().unwrap().fetch_complete {
            app.poll_capture_selection(&ctx);
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        app
    }

    #[test]
    fn clipboard_animations_with_same_first_frame_are_both_selectable() {
        use image::AnimationDecoder;

        fn animation(second: [u8; 4]) -> Vec<u8> {
            let mut bytes = Vec::new();
            {
                let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
                for color in [[255, 0, 0, 255], second] {
                    encoder
                        .encode_frame(image::Frame::new(image::RgbaImage::from_pixel(
                            120,
                            100,
                            image::Rgba(color),
                        )))
                        .unwrap();
                }
            }
            bytes
        }

        let first = animation([0, 255, 0, 255]);
        let second = animation([0, 0, 255, 255]);
        let frames = |bytes: &[u8]| {
            image::codecs::gif::GifDecoder::new(std::io::Cursor::new(bytes))
                .unwrap()
                .into_frames()
                .collect_frames()
                .unwrap()
        };
        let first_frames = frames(&first);
        let second_frames = frames(&second);
        assert_eq!(first_frames.len(), 2);
        assert_eq!(second_frames.len(), 2);
        assert_eq!(first_frames[0].buffer(), second_frames[0].buffer());
        assert_ne!(first_frames[1].buffer(), second_frames[1].buffer());
        let url = |bytes: &[u8]| {
            format!(
                "data:image/gif;base64,{}",
                base64::engine::general_purpose::STANDARD.encode(bytes)
            )
        };
        // The repeated original still merges even when its fetch completes first.
        let app = ready_dialog_with_urls(vec![url(&first), url(&second), url(&first)]);
        let selection = app.capture_selection.as_ref().unwrap();
        let selected = selection.selected_images();
        assert_eq!(selected.len(), 2);
        assert_eq!(selected_count(&selection.cells, 100), 2);
        assert_eq!(
            selection
                .cells
                .iter()
                .filter(|cell| matches!(cell, CaptureCell::Duplicate))
                .count(),
            1
        );
        assert_ne!(selected[0].content_hash, selected[1].content_hash);
        assert_eq!(selected[0].extension, "gif");
        assert_eq!(selected[1].extension, "gif");
        let output = app.tmp.path().join("paste");
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(900.0, 700.0))
            .build_ui_state(
                |root_ui, app: &mut crate::app::AppTestEnvForTest| {
                    let ctx = &root_ui.ctx().clone();
                    app.show_capture_selection_dialog(ctx)
                },
                app,
            );
        harness.run();
        assert_eq!(harness.get_all_by_label("120 × 100").count(), 2);
        settle_pointer_target(&mut harness, "選んだ 2 枚を保存");
        harness.get_by_label("選んだ 2 枚を保存").click();
        harness.run();
        let ctx = harness.ctx.clone();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while harness.state().capture_selection_open() {
            harness.state_mut().poll_capture_selection(&ctx);
            assert!(
                std::time::Instant::now() < deadline,
                "save did not complete: phase={:?}",
                harness
                    .state()
                    .capture_selection
                    .as_ref()
                    .map(|selection| selection.phase)
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let saved: Vec<_> = std::fs::read_dir(output)
            .unwrap()
            .map(|entry| std::fs::read(entry.unwrap().path()).unwrap())
            .collect();
        assert_eq!(saved.len(), 2);
        assert!(saved.contains(&first));
        assert!(saved.contains(&second));
    }

    #[test]
    fn clipboard_fetching_all_three_close_routes_cancel_modal() {
        for route in ["button", "escape", "title"] {
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(900.0, 700.0))
                .build_ui_state(
                    |root_ui, app: &mut crate::app::AppTestEnvForTest| {
                        let ctx = &root_ui.ctx().clone();
                        app.show_capture_selection_dialog(ctx)
                    },
                    ready_dialog(),
                );
            harness.run();
            settle_pointer_target(&mut harness, "閉じる");
            match route {
                "button" => harness.get_by_label("閉じる").click(),
                "escape" => harness.key_press(egui::Key::Escape),
                "title" => harness.get_by_label("Close window").click(),
                _ => unreachable!(),
            }
            harness.run();
            assert!(
                !harness.state().capture_selection_open(),
                "{route}: phase={:?}",
                harness
                    .state()
                    .capture_selection
                    .as_ref()
                    .map(|selection| selection.phase)
            );
        }
    }

    #[test]
    fn clipboard_minimum_dialog_edit_save_reload_sets_next_dialog_initial_value() {
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(900.0, 700.0))
            .build_ui_state(
                |root_ui, app: &mut crate::app::AppTestEnvForTest| {
                    let ctx = &root_ui.ctx().clone();
                    app.show_capture_selection_dialog(ctx)
                },
                ready_dialog(),
            );
        harness.run();
        let snapshot = harness
            .state()
            .capture_selection
            .as_ref()
            .unwrap()
            .snapshot
            .clone();
        harness
            .get_by(|node| {
                node.min_numeric_value() == Some(0.0)
                    && node.max_numeric_value()
                        == Some(f64::from(
                            crate::settings::CLIPBOARD_CAPTURE_MIN_SHORT_SIDE_MAX_PX,
                        ))
            })
            .focus();
        harness.run();
        harness
            .get_by(|node| {
                node.min_numeric_value() == Some(0.0)
                    && node.max_numeric_value()
                        == Some(f64::from(
                            crate::settings::CLIPBOARD_CAPTURE_MIN_SHORT_SIDE_MAX_PX,
                        ))
            })
            .type_text("240");
        harness.run();
        harness.get_by_label("閉じる").click();
        harness.run();
        assert_eq!(
            harness.state().settings.clipboard_capture_min_short_side_px,
            240
        );
        // AppTestEnv keeps the data-dir override and serialized test lease alive
        // across the production save/load calls and the next dialog.
        assert_eq!(crate::data_dir::get(), harness.state().tmp.path());
        assert!(!crate::settings_db::save_suppressed());
        assert!(harness.state().settings.save_checked());
        let loaded = crate::settings::Settings::load_with_meta();
        assert!(loaded.meta.db_loaded);
        assert_eq!(loaded.settings.clipboard_capture_min_short_side_px, 240);
        *harness.state_mut().settings = loaded.settings;
        let ctx = harness.ctx.clone();
        harness
            .state_mut()
            .handle_capture_selection(snapshot, &ctx, |_, _| {});
        assert_eq!(
            harness.state().capture_selection.as_ref().unwrap().minimum,
            240
        );
    }

    #[test]
    fn clipboard_save_and_escape_in_same_frame_keeps_saving_modal() {
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(900.0, 700.0))
            .build_ui_state(
                |root_ui, app: &mut crate::app::AppTestEnvForTest| {
                    let ctx = &root_ui.ctx().clone();
                    app.show_capture_selection_dialog(ctx)
                },
                ready_dialog(),
            );
        harness.run();
        settle_pointer_target(&mut harness, "選んだ 1 枚を保存");
        // Follow the Harness click sequence: establish the hovered window and
        // widget in a separate frame before pressing. Only release + Esc are
        // combined; merging the initial hover with press can miss the hit.
        harness.get_by_label("選んだ 1 枚を保存").hover();
        harness.step();
        let pos = harness.get_by_label("選んだ 1 枚を保存").rect().center();
        harness.input_mut().events.push(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        });
        harness.step();
        harness.input_mut().events.extend([
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        harness.step();
        assert!(
            harness.state().capture_selection_open(),
            "save + Escape must retain the Saving modal"
        );
        assert!(
            !harness
                .state()
                .capture_selection
                .as_ref()
                .unwrap()
                .phase
                .can_close()
        );
        assert!(harness.state().common_modal_dialog_open());
        assert!(harness.state().document_open_modal_admission_blocked());
        // Completion is deliberately not polled by this harness: all close
        // routes must preserve the modal while it is awaiting SaveComplete.
        harness.key_press(egui::Key::Escape);
        harness.get_by_label("閉じる").click();
        harness.run();
        assert!(harness.state().capture_selection_open());
        assert!(
            harness
                .get_by_label("Close window")
                .accesskit_node()
                .is_disabled()
        );
        let ctx = harness.ctx.clone();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while harness.state().capture_selection_open() {
            harness.state_mut().poll_capture_selection(&ctx);
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(
            harness.state().fs_feedback_toast.as_ref().unwrap().0,
            "1 枚保存しました"
        );
    }
}

#[cfg(test)]
impl App {
    pub(crate) fn dialog_stability_clipboard(&mut self, ctx: &egui::Context, saving: bool) {
        let image = FetchedImage::snapshot_preview();
        let texture = ctx.load_texture(
            "ds_clipboard",
            image.thumbnail.clone(),
            egui::TextureOptions::LINEAR,
        );
        self.capture_selection = Some(CaptureSelection {
            snapshot: Arc::new(SelectionSnapshot {
                token: 1249,
                html_epoch: 0,
                html: crate::clipboard_capture::html::HtmlCapture {
                    page_url: "https://example.invalid/".into(),
                    candidates: vec!["https://example.invalid/image.png".into()],
                    omitted: 0,
                },
                intent: CaptureIntent::Manual {
                    destination: crate::data_dir::get().join("capture"),
                },
                timestamp: crate::clipboard_capture::data::CaptureTimestamp::now(),
            }),
            session: CaptureFetchSession::dialog_stability_fixture(ctx.clone()),
            phase: if saving {
                SelectionPhase::Saving {
                    completed: 0,
                    total: 1,
                }
            } else {
                SelectionPhase::Fetching
            },
            cells: vec![CaptureCell::Ready {
                image,
                texture,
                selected: true,
            }],
            hashes: HashSet::new(),
            minimum: 0,
            fetched: 1,
            fetch_complete: true,
        });
    }
}
