//! UI glue for the left filesystem folder tree pane.

use eframe::egui;

use crate::app::App;
use crate::folder_pane::{
    self, FolderPaneActivation, FolderPaneCommand, FolderPaneCursorScroll,
    FolderPaneGestureContinuationGate as ContinuationGate,
    FolderPaneGestureInputDiscard as InputDiscard, FolderPaneGestureReset as GestureReset,
    FolderPaneLabelDisplay, FolderPaneLabelResult, FolderPaneLabelWidgets,
    FolderPaneListingOptions, FolderPaneTreeKey,
};
use crate::ui_main::AddressBarNav;

const FOLDER_PANE_MIN_WIDTH: f32 = 180.0;
const FOLDER_PANE_MAX_WIDTH: f32 = 900.0;
const FOLDER_PANE_PANEL_ID: &str = "folder_tree_pane";
const FOLDER_PANE_ROW_HEIGHT: f32 = 24.0;
const FOLDER_PANE_INDENT_WIDTH: f32 = 14.0;
const FOLDER_PANE_ARROW_WIDTH: f32 = 24.0;

/// The final visibility requested by this frame's accepted commands.
#[derive(Clone, Copy, Debug)]
pub(crate) enum FolderPaneVisibilityRequest {
    Show,
    Hide,
    HideAndNavigate,
}

#[derive(Clone, Copy)]
pub(crate) enum FolderPaneToggleKind {
    CommitCursorOnClose,
    VisibilityOnly,
}

fn show_folder_pane_panel<R>(
    root_ui: &mut egui::Ui,
    saved_ratio: f32,
    resizable: bool,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> (egui::InnerResponse<R>, Option<f32>) {
    let content_width = root_ui.ctx().content_rect().width().max(1.0);
    let max_width = FOLDER_PANE_MAX_WIDTH.min((content_width - 240.0).max(FOLDER_PANE_MIN_WIDTH));
    let preferred_width = (saved_ratio * content_width).clamp(FOLDER_PANE_MIN_WIDTH, max_width);
    // Panel's returned response belongs to its frame, not its resize handle.
    // Match vendor/egui/src/containers/panel.rs::resize_widget_id, using the
    // parent scope just as Panel::id does. The input tests exercise the actual
    // handle so an egui ID change cannot silently disable width persistence.
    let panel_id = root_ui.make_persistent_id(FOLDER_PANE_PANEL_ID);
    let resize_id = panel_id.with("__resize");
    let handle_drag = resizable
        && root_ui
            .read_response(resize_id)
            .is_some_and(|response| response.dragged() || response.drag_stopped());
    // The saved ratio owns the width, including after startup maximization and
    // later window resizes. Panel::default_size alone cannot replace its cached
    // PanelState. Use the public state/data APIs to synchronize that cache before
    // layout; leave live/released pointer geometry to Panel's resize handling.
    if !handle_drag && let Some(mut state) = egui::PanelState::load(root_ui.ctx(), panel_id) {
        state.outer_rect.max.x = state.outer_rect.min.x + preferred_width;
        root_ui.data_mut(|data| data.insert_persisted(panel_id, state));
    }
    // Match Panel::accesskit_resize_request: opposing steps cancel, and only
    // numeric SetValue requests are accepted. Read before drawing contents,
    // at the same input boundary where Panel applies these requests.
    let accesskit_resize_requested = root_ui.input(|input| {
        use egui::accesskit::{Action, ActionData};
        input.num_accesskit_action_requests(resize_id, Action::Increment)
            != input.num_accesskit_action_requests(resize_id, Action::Decrement)
            || input
                .accesskit_action_requests(resize_id, Action::SetValue)
                .any(|request| matches!(request.data, Some(ActionData::NumericValue(_))))
    });
    let panel = egui::Panel::left(FOLDER_PANE_PANEL_ID)
        .resizable(resizable)
        .default_size(preferred_width)
        .size_range(FOLDER_PANE_MIN_WIDTH..=max_width)
        .show(root_ui, add_contents);
    // Layout constraints and startup/window size changes must not overwrite
    // the user's preferred ratio. Include the release frame: Panel also uses
    // its final pointer position there when committing the resized width.
    let resized_by_user = resizable
        && (accesskit_resize_requested
            || root_ui
                .ctx()
                .read_response(resize_id)
                .is_some_and(|response| response.dragged() || response.drag_stopped()));
    // Panel's size_range is the single width limit for pointer, AccessKit and
    // ratio-derived layout. A second ratio clamp would undo accepted resizing
    // on the next frame. Preserve even small accepted changes in the ratio.
    let width_ratio = panel.response.rect.width() / content_width;
    let changed_ratio = (resized_by_user
        && width_ratio.is_finite()
        && width_ratio > 0.0
        && saved_ratio != width_ratio)
        .then_some(width_ratio);
    (panel, changed_ratio)
}

pub(crate) fn folder_pane_hover_blocks_grid_scroll(
    pane_visible: bool,
    pane_rect: Option<egui::Rect>,
    pointer_pos: Option<egui::Pos2>,
) -> bool {
    pane_visible
        && pane_rect
            .zip(pointer_pos)
            .is_some_and(|(rect, pos)| rect.contains(pos))
}

fn folder_pane_trailing_width(ui: &egui::Ui, has_trailing_widget: bool) -> f32 {
    if has_trailing_widget {
        ui.spacing().item_spacing.x + ui.spacing().interact_size.y
    } else {
        0.0
    }
}

fn folder_tree_sort_combo(
    ui: &mut egui::Ui,
    current: crate::settings::FolderTreeSortOrder,
) -> crate::settings::FolderTreeSortOrder {
    let mut next = current;
    egui::ComboBox::from_id_salt("folder_pane_sort_combo")
        .width(72.0)
        .selected_text(crate::i18n::tr(current.short_label()))
        .show_ui(ui, |ui| {
            for option in crate::settings::FolderTreeSortOrder::ALL {
                ui.selectable_value(&mut next, option, crate::i18n::tr(option.label()));
            }
        })
        .response
        .on_hover_text(crate::i18n::tr("フォルダツリーの並び順"));
    next
}

fn show_bounded_folder_pane_body<R>(
    ui: &mut egui::Ui,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    // SidePanel stores its content rect as the next frame's width. Allocate the remaining body
    // exactly once in the parent Ui so a child ScrollArea can never grow that persisted rect from
    // content width, even if a future row widget accidentally asks for too much horizontal space.
    let body_size = ui.available_size();
    let (body_rect, _) = ui.allocate_exact_size(body_size, egui::Sense::hover());
    let mut body_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(body_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    body_ui.set_clip_rect(body_rect.intersect(ui.clip_rect()));
    add_contents(&mut body_ui)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FolderPaneRowBackground {
    None,
    ActiveLocation,
    FocusedCursor,
}

fn folder_pane_row_background(
    is_active: bool,
    is_cursor: bool,
    has_focus: bool,
) -> FolderPaneRowBackground {
    if is_cursor && has_focus {
        FolderPaneRowBackground::FocusedCursor
    } else if is_active {
        FolderPaneRowBackground::ActiveLocation
    } else {
        FolderPaneRowBackground::None
    }
}

fn folder_pane_row_fill(
    visuals: &egui::Visuals,
    background: FolderPaneRowBackground,
) -> Option<egui::Color32> {
    match background {
        FolderPaneRowBackground::None => None,
        FolderPaneRowBackground::ActiveLocation => {
            Some(visuals.selection.bg_fill.gamma_multiply(0.35))
        }
        FolderPaneRowBackground::FocusedCursor => Some(visuals.selection.bg_fill),
    }
}

/// Resolve all row widget minima before show_rows computes this pass's range.
/// Frameless disclosure buttons have no padding in vendored egui's theme.
fn folder_pane_row_height(ui: &egui::Ui) -> f32 {
    use egui::emath::GuiRounding as _;

    let pixels_per_point = ui.pixels_per_point();
    let text_height = |text: egui::RichText, fallback| {
        let job =
            egui::WidgetText::from(text).into_layout_job(ui.style(), fallback, egui::Align::Center);
        // epaint::galley_from_rows rounds the line height to physical pixels,
        // then Galley::round_output_to_gui rounds its rect to GUI points.
        ui.fonts_mut(|fonts| fonts.row_height(&job.sections[0].format.font_id))
            .round_to_pixels(pixels_per_point)
            .round_ui()
    };
    // Ui/layout allocations use GUI rounding only. In particular, rounding the
    // final maximum to physical pixels could shrink a fractional interact_size.
    FOLDER_PANE_ROW_HEIGHT
        .round_ui()
        .max(ui.spacing().interact_size.y.round_ui())
        .max(text_height(
            egui::RichText::new("arrow").size(16.0).strong(),
            egui::FontSelection::Style(egui::TextStyle::Body),
        ))
        .max(text_height(
            egui::RichText::new("name"),
            egui::FontSelection::Default,
        ))
        .max(text_height(
            egui::RichText::new("!"),
            egui::FontSelection::Default,
        ))
}

fn folder_pane_row_ids_id() -> egui::Id {
    egui::Id::unique("folder_pane_row_ids")
}

fn folder_pane_extra_row_indices(
    row_indices: &std::collections::HashMap<String, usize>,
    requested_paths: &std::collections::HashSet<String>,
) -> Vec<usize> {
    requested_paths
        .iter()
        .filter_map(|key| row_indices.get(key).copied())
        .collect()
}

/// An explicit scope_id is also the scope Ui's widget ID (egui ui.rs). Its
/// registration precedes every child, so its order marks this row's suffix in
/// the tree layer. No lookup enumerates historical layers.
fn register_folder_pane_row_ids(
    ctx: &egui::Context,
    index: &folder_pane::FolderPaneRowIds,
    scope_id: egui::Id,
    path: &std::path::Path,
) {
    let path = std::sync::Arc::new(path.to_path_buf());
    ctx.viewport(|viewport| {
        let widgets = &viewport.this_pass.widgets;
        let (layer, start) = widgets
            .order(scope_id)
            .expect("folder row scope is registered");
        let mut index = index.0.lock().unwrap();
        for widget in widgets.get_layer(layer).skip(start) {
            index.insert(widget.id.accesskit_id(), path.clone());
        }
    });
}

/// TooltipPassState is cleared each pass, unlike WidgetRects' layer storage.
/// Tooltip::show derives each Area layer with Tooltip::tooltip_id(owner, ordinal).
/// Traverse these current-pass layers from the tree, including nested tooltips
/// and Label's automatic elision tooltip, after all tree IDs have been indexed.
fn register_folder_pane_tooltip_ids(
    ctx: &egui::Context,
    index: &folder_pane::FolderPaneRowIds,
    tree_layer: egui::LayerId,
) {
    ctx.viewport(|viewport| {
        let widgets = &viewport.this_pass.widgets;
        let mut children: std::collections::HashMap<_, Vec<_>> = std::collections::HashMap::new();
        for (&owner, state) in &viewport.this_pass.tooltips.widget_tooltips {
            if let Some(widget) = widgets.get(owner) {
                children
                    .entry(widget.layer_id)
                    .or_default()
                    .push((owner, state.tooltip_count));
            }
        }
        let mut layers = vec![tree_layer];
        let mut index = index.0.lock().unwrap();
        while let Some(layer) = layers.pop() {
            let Some(owners) = children.remove(&layer) else {
                continue;
            };
            for (owner, count) in owners {
                let Some(path) = index.get(&owner.accesskit_id()).cloned() else {
                    continue;
                };
                for ordinal in 0..count {
                    let tooltip_layer = egui::LayerId::new(
                        egui::Order::Tooltip,
                        egui::Tooltip::tooltip_id(owner, ordinal),
                    );
                    for widget in widgets.get_layer(tooltip_layer) {
                        index.insert(widget.id.accesskit_id(), path.clone());
                    }
                    layers.push(tooltip_layer);
                }
            }
        }
    });
}

/// Pure row drawing shared by the live tree and snapshots. Commands remain with the pane owner.
fn draw_folder_pane_row(
    ui: &mut egui::Ui,
    row: &folder_pane::FolderPaneRow,
    has_focus: bool,
    drop_target: bool,
    row_height: f32,
) -> (egui::Response, egui::Response, egui::Rect) {
    let drop_background = ui.painter().add(egui::Shape::Noop);
    let drawn = ui.horizontal(|ui| {
        ui.set_height(row_height);
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.add_space(row.depth as f32 * FOLDER_PANE_INDENT_WIDTH);
        let arrow_size = egui::vec2(FOLDER_PANE_ARROW_WIDTH, row_height);
        let arrow_resp = if row.expanded || row.has_children_or_unknown {
            let arrow = if row.expanded { "▼" } else { "▶" };
            ui.add_sized(
                arrow_size,
                egui::Button::new(egui::RichText::new(arrow).size(16.0).strong()).frame(false),
            )
        } else {
            // Retain the same sized child scope and label position without an
            // empty, focusable disclosure button for a confirmed leaf.
            ui.add_sized(arrow_size, |ui: &mut egui::Ui| {
                ui.allocate_response(arrow_size, egui::Sense::hover())
            })
        };

        let label = folder_pane::folder_label(&row.path);
        let mut text = egui::RichText::new(label);
        if row.is_active {
            text = text.strong();
        }
        if row.error.is_some() {
            text = text.color(ui.visuals().warn_fg_color);
        }
        let background = folder_pane_row_background(row.is_active, row.is_cursor, has_focus);
        let trailing_width = folder_pane_trailing_width(ui, row.loading || row.error.is_some());
        let label_width = (ui.available_width() - trailing_width).max(16.0);
        // Preserve the original selection fill and label clipping dimensions;
        // the horizontal and disclosure button use the virtual row height.
        let (label_rect, label_resp) = ui.allocate_exact_size(
            egui::vec2(label_width, FOLDER_PANE_ROW_HEIGHT),
            egui::Sense::click(),
        );
        if !drop_target && let Some(fill) = folder_pane_row_fill(ui.visuals(), background) {
            ui.painter()
                .rect_filled(label_rect, ui.visuals().widgets.active.corner_radius, fill);
        }
        let mut label_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(label_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        label_ui.set_clip_rect(label_rect.intersect(ui.clip_rect()));
        label_ui.add(
            egui::Label::new(text)
                .truncate()
                .selectable(false)
                .halign(egui::Align::Min),
        );
        let resp = label_resp.on_hover_text(row.path.display().to_string());

        if row.loading {
            ui.spinner();
        } else if row.error.is_some() {
            ui.label(egui::RichText::new("!").color(ui.visuals().warn_fg_color));
        }
        (arrow_resp, resp)
    });
    // Leading indentation is pane background, not a drop/paste destination.
    let mut row_rect = drawn.response.rect;
    row_rect.min.x = drawn.inner.0.rect.left();
    if drop_target {
        ui.painter().set(
            drop_background,
            egui::Shape::rect_filled(
                row_rect,
                ui.visuals().widgets.active.corner_radius,
                ui.visuals().selection.bg_fill,
            ),
        );
        ui.painter().rect_stroke(
            row_rect,
            ui.visuals().widgets.active.corner_radius,
            ui.visuals().selection.stroke,
            egui::StrokeKind::Inside,
        );
    }
    debug_assert!(
        (row_rect.height() - row_height).abs() < 0.1,
        "folder pane row allocation differs from its virtual height: {} != {row_height}",
        row_rect.height()
    );
    (drawn.inner.0, drawn.inner.1, row_rect)
}

#[derive(Clone)]
struct FolderPanePasteMenu {
    path: std::path::PathBuf,
    position: egui::Pos2,
    files_available: bool,
    opened_frame: u64,
}

pub(crate) fn folder_pane_paste_menu_id() -> egui::Id {
    egui::Id::unique("folder_pane_paste_menu")
}

/// The tree context menu owns ROOT input just like the grid's context menu.
/// Reuse the pre-input Escape owner if this menu closed earlier in the pass.
pub(crate) fn folder_pane_paste_menu_owns_keyboard(ctx: &egui::Context) -> bool {
    ctx.viewport_id() == egui::ViewportId::ROOT
        && (egui::Popup::is_id_open(ctx, folder_pane_paste_menu_id())
            || crate::keyboard_input::popup_owned_escape_at_pass_start(
                ctx,
                folder_pane_paste_menu_id(),
            ))
}

fn close_folder_pane_paste_menu(ctx: &egui::Context) {
    let id = folder_pane_paste_menu_id();
    egui::Popup::close_id(ctx, id);
    ctx.data_mut(|data| data.remove::<FolderPanePasteMenu>(id));
}

fn folder_pane_paste_enabled(
    files_available: bool,
    admission: Result<(), String>,
) -> Result<(), String> {
    admission?;
    if files_available {
        Ok(())
    } else {
        Err(crate::i18n::tr_owned(
            "クリップボードにファイルがありません",
        ))
    }
}

fn show_folder_pane_paste_menu(
    ui: &mut egui::Ui,
    menu: &FolderPanePasteMenu,
    admission: Result<(), String>,
) -> bool {
    let popup_id = folder_pane_paste_menu_id();
    let enabled = folder_pane_paste_enabled(menu.files_available, admission);
    let visuals = crate::os_theme::popup_visuals_for_ui(ui);
    let frame = crate::os_theme::popup_frame_with_visuals(ui.ctx(), visuals.clone());
    let response = egui::Popup::new(popup_id, ui.ctx().clone(), menu.position, ui.layer_id())
        .kind(egui::PopupKind::Menu)
        .layout(egui::Layout::top_down_justified(egui::Align::Min))
        .style(move |style: &mut egui::Style| {
            style.visuals = visuals.clone();
            egui::containers::menu::menu_style(style);
        })
        .frame(frame)
        .open_memory(None)
        .show(|ui| {
            let response = ui.add_enabled(
                enabled.is_ok(),
                egui::Button::new(crate::i18n::tr("貼り付け")),
            );
            #[cfg(test)]
            ui.ctx().data_mut(|data| {
                data.insert_temp(
                    egui::Id::unique("folder_pane_test_paste_button"),
                    (response.rect, enabled.is_ok()),
                )
            });
            let clicked = response.clicked();
            if let Err(reason) = &enabled {
                response.on_disabled_hover_text(reason);
            }
            if clicked {
                ui.close();
            }
            clicked
        });
    let shown = response.is_some();
    let selected = response.is_some_and(|response| response.inner);
    if shown || egui::Popup::is_id_open(ui.ctx(), popup_id) {
        crate::wheel_input::consume_popup_wheel_input(ui.ctx());
    }
    selected
}

fn folder_pane_has_label_input_to_discard(ctx: &egui::Context) -> bool {
    ctx.input(|input| {
        input.events.iter().any(|event| {
            matches!(
                event,
                egui::Event::PointerButton { .. }
                    | egui::Event::WindowFocused(false)
                    | egui::Event::Touch {
                        phase: egui::TouchPhase::Cancel,
                        ..
                    }
            )
        })
    })
}

impl App {
    /// Observe ROOT before sidecar restore discards semantic input and pointer history.
    pub(crate) fn begin_folder_pane_label_input(&mut self, ctx: &egui::Context) {
        use folder_pane::{
            FolderPaneLabelInput as Input, FolderPanePointerHit as Hit,
            FolderPanePointerSource as Source,
        };
        if ctx.viewport_id() != egui::ViewportId::ROOT {
            // No input to discard on an idle repaint of a sibling viewport.
            if folder_pane_has_label_input_to_discard(ctx) {
                self.folder_pane.log_label_input_discard(
                    InputDiscard::NonRootViewport,
                    ctx.cumulative_pass_nr(),
                    ctx.input(|input| input.time),
                    format_args!("viewport={:?}", ctx.viewport_id()),
                );
            }
            return;
        }
        let pass = ctx.cumulative_pass_nr();
        let diagnostic_time = ctx.input(|input| input.time);
        self.folder_pane.set_label_diagnostic_time(diagnostic_time);
        if !self.folder_pane.begin_label_input(pass) {
            if folder_pane_has_label_input_to_discard(ctx) {
                self.folder_pane.log_label_input_discard(
                    InputDiscard::PassAlreadyRecognized,
                    pass,
                    diagnostic_time,
                    format_args!(""),
                );
            }
            return;
        }
        // Provenance observes even a hidden/disabled interval without driving the grid.
        let touch = crate::touch_correlation::observe_primary_pointer_provenance(ctx);
        let visible = self.folder_pane_main_chrome_visible_now(ctx);
        let fresh = self
            .folder_pane
            .label_display
            .as_ref()
            .is_some_and(|display| display.pass.checked_add(1) == Some(pass));
        if !visible || !fresh {
            self.folder_pane.invalidate_label_display(if !visible {
                GestureReset::DisplayNotVisible
            } else {
                GestureReset::DisplayNotFresh
            });
            return;
        }
        if !self.folder_pane.has_focus && self.folder_pane.label_gesture_requires_tree_focus() {
            self.folder_pane
                .clear_label_click(GestureReset::TreeFocusLost);
        }
        // Actual tree-key execution stays at its old checkpoint; only end the
        // old mouse gesture before recognizing this batch's new pointer input.
        if self.folder_pane.has_focus
            && ctx.input(|input| {
                input.events.iter().any(|event| {
                    let egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } = event
                    else {
                        return false;
                    };
                    use crate::keymap::{Chord, KeyName};
                    [
                        KeyName::Up,
                        KeyName::Down,
                        KeyName::Left,
                        KeyName::Right,
                        KeyName::Enter,
                    ]
                    .into_iter()
                    .any(|key_name| {
                        [false, true].into_iter().any(|shift| {
                            [false, true].into_iter().any(|alt| {
                                Chord::new(false, shift, alt, key_name)
                                    .matches_egui(*key, *modifiers)
                            })
                        })
                    })
                })
            })
        {
            self.folder_pane
                .clear_label_click(GestureReset::TreeKeyPressed);
        }
        let start_allowed = !self.main_chrome_pointer_blocked();
        let continue_allowed = !self.main_chrome_pointer_blocked_except_sidecar_restore();
        if !continue_allowed {
            let reason = self.folder_pane_continuation_block_diagnostic();
            self.folder_pane
                .clear_label_click(GestureReset::ContinuationMainChromeBlocked {
                    block_reason: reason,
                });
        }
        let mut witnesses = ctx.pointer_button_targets().into_iter();
        let (events, edges, time) = ctx.input(|input| {
            (
                input.events.clone(),
                input.pointer.button_edges().collect::<Vec<_>>(),
                input.time,
            )
        });
        let has_touch = events
            .iter()
            .any(|event| matches!(event, egui::Event::Touch { .. }));
        let (max_dist, max_delay) = ctx.options(|options| {
            (
                options.input_options.max_click_dist,
                options.input_options.max_double_click_delay,
            )
        });
        let mut edges = edges.into_iter();
        let mut ordinal = 0;
        enum Diagnostic {
            Continuation(ContinuationGate, String),
            Discard(InputDiscard),
        }
        let mut resolved = Vec::new();
        let display = self.folder_pane.label_display.as_ref().unwrap();
        for event in events {
            match event {
                egui::Event::WindowFocused(false)
                | egui::Event::Touch {
                    phase: egui::TouchPhase::Cancel,
                    ..
                } => {
                    let reason = if matches!(event, egui::Event::WindowFocused(false)) {
                        InputDiscard::WindowFocusLost
                    } else {
                        InputDiscard::TouchCancelled
                    };
                    resolved.push((
                        Input::Cancel,
                        None,
                        Some(Diagnostic::Discard(reason)),
                        egui::EdgeTime::from(time),
                    ));
                }
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    ..
                } => {
                    let Some((p, b, down, widget, allowed)) = witnesses.next() else {
                        self.folder_pane
                            .clear_label_click(GestureReset::PointerWitnessMissing);
                        return;
                    };
                    if (p, b, down) != (pos, button, pressed) {
                        self.folder_pane
                            .clear_label_click(GestureReset::PointerWitnessMismatch);
                        return;
                    }
                    let Some(button_edge) = edges.next() else {
                        self.folder_pane
                            .clear_label_click(GestureReset::ReleaseWitnessMissing);
                        return;
                    };
                    if (button_edge.button, button_edge.pressed, button_edge.pos)
                        != (button, pressed, Some(pos))
                    {
                        self.folder_pane
                            .clear_label_click(GestureReset::ReleaseButtonMismatch);
                        return;
                    }
                    let click = button_edge.click;
                    if button != egui::PointerButton::Primary {
                        if pressed {
                            resolved.push((
                                Input::Cancel,
                                None,
                                Some(Diagnostic::Discard(InputDiscard::NonPrimaryButton)),
                                button_edge.time,
                            ));
                        } else {
                            self.folder_pane.log_label_input_discard(
                                InputDiscard::NonPrimaryButton,
                                pass,
                                time,
                                format_args!("button={button:?} pressed={pressed}"),
                            );
                        }
                        continue;
                    }
                    let edge = touch.grid_primary_edge(ordinal, pressed);
                    if !pressed {
                        ordinal += 1;
                    }
                    // A mixed/ambiguous touch batch cannot be reclassified as mouse.
                    if (has_touch && !edge.touch_derived)
                        || (edge.suppressed && !edge.touch_derived)
                    {
                        let reason = if has_touch && !edge.touch_derived {
                            InputDiscard::AmbiguousTouchBatch
                        } else {
                            InputDiscard::SuppressedPointerEdge
                        };
                        resolved.push((
                            Input::Cancel,
                            None,
                            Some(Diagnostic::Discard(reason)),
                            button_edge.time,
                        ));
                        continue;
                    }
                    let source = if edge.touch_derived {
                        Source::Touch
                    } else {
                        Source::Mouse
                    };
                    let label = display.rows.iter().find(|row| Some(row.label) == widget);
                    let arrow = display.rows.iter().find(|row| Some(row.arrow) == widget);
                    let hit = if let Some(row) =
                        label.filter(|row| pressed || row.label_rect.contains(pos))
                    {
                        Hit::Label(row.path.clone())
                    } else if let Some(row) =
                        arrow.filter(|row| pressed || row.arrow_rect.contains(pos))
                    {
                        Hit::Arrow(row.path.clone())
                    } else {
                        Hit::None
                    };
                    if pressed {
                        let continuation_layer = ctx.layer_id_at(pos).is_none_or(|layer| {
                            layer == display.layer || layer == Self::sidecar_restore_modal_layer()
                        });
                        let continuation_hit = widget.is_none()
                            || label.is_some()
                            || widget.is_some_and(|widget| {
                                Self::is_sidecar_restore_modal_widget(ctx, widget)
                            });
                        // Snapshot diagnostics here, emit in resolved input order below.
                        // These repeated geometry/boolean reads are pure; the original
                        // short-circuit expression in Input::Press remains unchanged.
                        let diagnostic = if !(continue_allowed
                            && continuation_layer
                            && display.rect.contains(pos)
                            && continuation_hit)
                        {
                            let reason = if !continue_allowed {
                                ContinuationGate::MainChromeBlocked
                            } else if !continuation_layer {
                                ContinuationGate::LayerRejected
                            } else if !display.rect.contains(pos) {
                                ContinuationGate::OutsideDisplayRect
                            } else {
                                ContinuationGate::HitRejected
                            };
                            Some(Diagnostic::Continuation(
                                reason,
                                format!(
                                    "main_chrome_blocked={} block_reason={:?} continuation_layer={} display_contains={} continuation_hit={} pos={pos:?} layer_at={:?} display_layer={:?} display_rect={:?} widget={widget:?}",
                                    !continue_allowed,
                                    if continue_allowed {
                                        None
                                    } else {
                                        self.folder_pane_continuation_block_diagnostic()
                                    },
                                    continuation_layer,
                                    display.rect.contains(pos),
                                    continuation_hit,
                                    ctx.layer_id_at(pos),
                                    display.layer,
                                    display.rect,
                                ),
                            ))
                        } else {
                            None
                        };
                        resolved.push((
                            Input::Press {
                                pos,
                                hit,
                                source,
                                start_allowed: start_allowed && allowed,
                                continue_allowed: continue_allowed
                                    && continuation_layer
                                    && display.rect.contains(pos)
                                    && continuation_hit,
                                arrow_rect: display
                                    .rows
                                    .iter()
                                    .any(|row| {
                                        row.arrow_rect.contains(pos)
                                            // An inert leaf column must still terminate a
                                            // preceding name click instead of continuing it.
                                            || (!row.arrow_rect.is_positive()
                                                && row.row_rect.contains(pos)
                                                && pos.x < row.row_rect.left() + FOLDER_PANE_ARROW_WIDTH)
                                    }),
                            },
                            widget,
                            diagnostic,
                            button_edge.time,
                        ));
                    } else {
                        resolved.push((
                            Input::Release {
                                hit,
                                source,
                                start_allowed: start_allowed && allowed,
                                clicked: click.is_some(),
                            },
                            widget,
                            None,
                            button_edge.time,
                        ));
                    }
                }
                // Release adjudication includes the whole movement/hold history.
                egui::Event::PointerMoved(_) => {}
                _ => {}
            }
        }
        if witnesses.next().is_some() || edges.next().is_some() {
            self.folder_pane
                .clear_label_click(GestureReset::ExtraPointerOrReleaseWitness);
            return;
        }
        for (event, widget, diagnostic, at) in resolved {
            match diagnostic {
                Some(Diagnostic::Continuation(reason, details)) => {
                    self.folder_pane
                        .log_label_continuation_gate(reason, &details);
                }
                Some(Diagnostic::Discard(reason)) => {
                    self.folder_pane
                        .log_label_input_discard(reason, pass, time, format_args!(""));
                }
                None => {}
            }
            if self
                .folder_pane
                .process_label_input(event, at, max_dist, max_delay)
                && let Some(widget) = widget
            {
                self.folder_pane.record_label_pointer_activation(widget);
            }
        }
    }

    /// Read-only explanation of the same table used by the continuation blocker.
    fn folder_pane_continuation_block_diagnostic(&self) -> Option<&'static str> {
        self.modal_dialog_block_reason_filtered(false, false)
            .or_else(|| {
                self.omitted_entries_dialog_visible()
                    .then_some("omitted_entries")
            })
    }

    fn folder_pane_start_block_diagnostic(&self) -> Option<&'static str> {
        self.modal_dialog_block_reason_filtered(false, true)
            .or_else(|| {
                self.omitted_entries_dialog_visible()
                    .then_some("omitted_entries")
            })
    }

    pub(crate) fn request_folder_tree_pane_toggle(&mut self, kind: FolderPaneToggleKind) {
        use FolderPaneVisibilityRequest::{Hide, HideAndNavigate, Show};
        let visible = self
            .folder_pane_visibility_request
            .map_or(self.settings.folder_tree_pane_visible, |request| {
                matches!(request, Show)
            });
        // Compose accepted toggles against the projected state. Even toggles
        // retain Show so reopening refocuses without committing an intermediate close.
        self.folder_pane_visibility_request = Some(if !visible {
            Show
        } else {
            match kind {
                FolderPaneToggleKind::CommitCursorOnClose => HideAndNavigate,
                FolderPaneToggleKind::VisibilityOnly => Hide,
            }
        });
    }

    pub(crate) fn request_folder_tree_pane_close(&mut self) {
        // Gamepad A has already started its Open; closing must not commit again.
        self.folder_pane_visibility_request = Some(FolderPaneVisibilityRequest::Hide);
    }

    pub(crate) fn folder_tree_pane_close_navigation_pending(&self) -> bool {
        matches!(
            self.folder_pane_visibility_request,
            Some(FolderPaneVisibilityRequest::HideAndNavigate)
        )
    }

    /// An explicit main navigation retires the commit, preserving visibility.
    pub(crate) fn retire_folder_tree_pane_close_navigation(&mut self) {
        if self.folder_tree_pane_close_navigation_pending() {
            self.folder_pane_visibility_request = Some(FolderPaneVisibilityRequest::Hide);
        }
    }

    /// Only the main navigation arbiter may accept the cursor commit.
    pub(crate) fn take_folder_tree_pane_close_navigation(&mut self) -> Option<std::path::PathBuf> {
        if !self.folder_tree_pane_close_navigation_pending() {
            return None;
        }
        self.retire_folder_tree_pane_close_navigation();
        self.settings
            .folder_tree_pane_visible
            .then(|| self.folder_pane.cursor_nav_target_if_moved())
            .flatten()
    }

    fn apply_folder_tree_pane_visibility_request(&mut self, ctx: &egui::Context) {
        use FolderPaneVisibilityRequest::{Hide, HideAndNavigate, Show};
        match self.folder_pane_visibility_request.take() {
            Some(Show) => self.set_folder_tree_pane_visible(true),
            // Cursor commits belong to navigation arbitration. A frame without
            // main chrome still closes, but cannot start an unarbitrated Open.
            Some(Hide | HideAndNavigate) if self.settings.folder_tree_pane_visible => {
                self.set_folder_tree_pane_visible(false);
            }
            _ => return,
        }
        ctx.request_repaint();
    }

    pub(crate) fn set_folder_tree_pane_visible(&mut self, visible: bool) {
        self.settings.folder_tree_pane_visible = visible;
        if visible {
            let active = self.effective_folder();
            self.folder_pane.sync_to_active(
                active.as_deref(),
                FolderPaneListingOptions::from_settings(&self.settings),
            );
            self.folder_pane.set_focus_tree_at_active();
        } else {
            self.folder_pane.suspend_display();
            self.folder_pane.set_focus_grid();
        }
        self.settings.save();
    }

    pub(crate) fn sync_folder_pane_state(&mut self, ctx: &egui::Context) {
        if !self.settings.folder_tree_pane_visible {
            self.folder_pane.suspend_display();
            self.folder_pane.set_focus_grid();
            return;
        }
        let active = self.effective_folder();
        self.folder_pane.sync_to_active(
            active.as_deref(),
            FolderPaneListingOptions::from_settings(&self.settings),
        );
        if self.folder_pane.poll_pending() {
            ctx.request_repaint();
        }
        if self.folder_pane.has_pending() {
            ctx.request_repaint_after(std::time::Duration::from_millis(80));
        }
    }

    pub(crate) fn folder_pane_disabled(&self) -> bool {
        self.is_snapshot_active()
    }

    pub(crate) fn folder_pane_blocks_grid_keyboard(&self) -> bool {
        self.settings.folder_tree_pane_visible
            && self.folder_pane.has_focus
            && !self.folder_pane_disabled()
    }

    fn consume_folder_pane_fixed_key(
        &self,
        ctx: &egui::Context,
        key: crate::keymap::KeyName,
    ) -> bool {
        use crate::keymap::{Chord, KeyName};

        let mut consumed = false;
        // The old consume_key(NONE, key) accepts extra Shift/Alt and coalesces
        // every matching press into one tree action. Claim both native and egui
        // queues here before an Enter can transfer focus back to the grid.
        for physical_key in [
            Some(key),
            (key == KeyName::Enter).then_some(KeyName::NumpadEnter),
        ]
        .into_iter()
        .flatten()
        {
            for shift in [false, true] {
                for alt in [false, true] {
                    while self
                        .keymap
                        .consume_fixed_chord(ctx, Chord::new(false, shift, alt, physical_key))
                    {
                        consumed = true;
                    }
                }
            }
        }
        if consumed && let Some(logical_key) = key.to_egui() {
            // egui folds NumpadEnter into Enter. Its physical native slot was
            // claimed above; retire that logical twin at the same boundary.
            ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, logical_key));
        }
        consumed
    }

    pub(crate) fn handle_folder_pane_keyboard(
        &mut self,
        ctx: &egui::Context,
    ) -> Option<AddressBarNav> {
        if !self.settings.folder_tree_pane_visible {
            self.folder_pane.set_focus_grid();
            return None;
        }
        self.sync_folder_pane_state(ctx);

        if self.folder_pane_disabled() {
            self.folder_pane.set_focus_grid();
            return None;
        }

        if self.folder_pane.has_focus {
            use crate::keymap::KeyName;
            let key = [
                (KeyName::Up, FolderPaneTreeKey::Up),
                (KeyName::Down, FolderPaneTreeKey::Down),
                (KeyName::Left, FolderPaneTreeKey::Left),
                (KeyName::Right, FolderPaneTreeKey::Right),
                (KeyName::Enter, FolderPaneTreeKey::Enter),
            ]
            .into_iter()
            .find_map(|(key, action)| {
                self.consume_folder_pane_fixed_key(ctx, key)
                    .then_some(action)
            });
            if let Some(key) = key {
                if let Some(FolderPaneCommand::Open(path)) = self.folder_pane.handle_tree_key(key) {
                    self.folder_pane.release_tree_keyboard_focus();
                    // クリック経路と同じく worker scan 経由で開く (UI スレッドの
                    // read_dir ブロック回避)。Enter は consume 済みなので、この後
                    // grid keyboard へ抜けても二重発火しない。
                    self.start_user_folder_pane_open(path);
                    return None;
                }
            }
            return None;
        }

        let esc_to_tree_allowed = self.fullscreen_idx.is_none()
            && !self.any_dialog_open()
            && !self.show_search_bar
            && !self.favsearch.active
            && !self.global_search.active
            && !self.address_has_focus
            && !self.search_has_focus
            && !self.favsearch.has_focus
            && !self.global_search.has_focus;
        if esc_to_tree_allowed
            && self.consume_folder_pane_fixed_key(ctx, crate::keymap::KeyName::Esc)
        {
            self.folder_pane.set_focus_tree_at_active();
            return None;
        }

        None
    }

    /// Notifications only: no active-folder resolution, viewer mount, I/O or waiting.
    pub(crate) fn service_folder_pane_visibility(&mut self, ctx: &egui::Context) {
        let root_visible = ctx.input(|input| {
            input
                .raw
                .viewports
                .get(&egui::ViewportId::ROOT)
                .is_none_or(|root| !root.minimized.unwrap_or(false))
        });
        if !self.settings.folder_tree_pane_visible || !self.window_visible || !root_visible {
            self.folder_pane.suspend_display();
        }
    }

    pub(crate) fn finish_folder_pane_presentation(
        &mut self,
        ctx: &egui::Context,
        main_chrome_drawn: bool,
    ) {
        if ctx.viewport_id() != egui::ViewportId::ROOT {
            return;
        }
        self.folder_pane.finish_label_input();
        if !main_chrome_drawn {
            self.folder_pane.suspend_display();
        }
        self.apply_folder_tree_pane_visibility_request(ctx);
        self.service_folder_pane_visibility(ctx);
        if !main_chrome_drawn
            || !self.settings.folder_tree_pane_visible
            || self.folder_pane_disabled()
        {
            close_folder_pane_paste_menu(ctx);
        }
    }

    pub(crate) fn render_folder_pane(
        &mut self,
        root_ui: &mut egui::Ui,
    ) -> (Option<FolderPaneActivation>, Option<egui::Rect>) {
        let ctx = &root_ui.ctx().clone();
        if !self.settings.folder_tree_pane_visible {
            close_folder_pane_paste_menu(ctx);
            return (None, None);
        }

        self.service_folder_pane_visibility(ctx);
        if self.window_visible && !ctx.input(|input| input.viewport().minimized.unwrap_or(false)) {
            self.folder_pane.resume_display();
        }
        self.sync_folder_pane_state(ctx);
        let disabled = self.folder_pane_disabled();
        if disabled {
            self.folder_pane.set_focus_grid();
        }

        let mut nav = None;
        let (panel, changed_ratio) = show_folder_pane_panel(
            root_ui,
            self.settings.folder_tree_pane_width_ratio,
            !self.main_chrome_pointer_blocked(),
            |ui| {
                self.gate_main_chrome(ui);
                ui.add_enabled_ui(!disabled, |ui| {
                    self.render_folder_pane_header(ui);
                    ui.separator();
                    nav = show_bounded_folder_pane_body(ui, |ui| self.render_folder_pane_tree(ui));
                });
            },
        );
        if let Some(width_ratio) = changed_ratio {
            self.settings.folder_tree_pane_width_ratio = width_ratio;
        }
        // Keep the whole pane a non-target even when no drives/rows have arrived yet.
        if self
            .folder_pane
            .label_display
            .as_ref()
            .is_none_or(|display| display.pass != ctx.cumulative_pass_nr())
        {
            self.folder_pane.label_display = Some(FolderPaneLabelDisplay {
                pass: ctx.cumulative_pass_nr(),
                layer: panel.response.layer_id,
                pane_rect: panel.response.rect,
                rect: egui::Rect::NOTHING,
                rows: Vec::new(),
            });
        }
        if let Some(display) = &mut self.folder_pane.label_display {
            display.pane_rect = panel.response.rect;
        }
        (nav, Some(panel.response.rect))
    }

    fn render_folder_pane_header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let selected_drive = self
                .folder_pane
                .selected_drive()
                .map(std::path::Path::to_path_buf);
            let selected_text = selected_drive
                .as_deref()
                .map(folder_pane::drive_label)
                .unwrap_or_else(|| "Drive".to_string());
            let mut next_drive = None;
            let drives = self.folder_pane.drives().to_vec();
            let named_combo = egui::ComboBox::from_id_salt("folder_pane_drive_combo")
                .width(54.0)
                .selected_text(selected_text)
                .show_ui(ui, |ui| {
                    for drive in drives {
                        let label = folder_pane::drive_label(&drive);
                        let selected = selected_drive
                            .as_ref()
                            .is_some_and(|current| crate::folder_tree::path_eq(current, &drive));
                        if ui.selectable_label(selected, label).clicked() {
                            next_drive = Some(drive);
                        }
                    }
                });
            crate::ui_helpers::set_accessibility_label(&named_combo.response, "Drive");
            if let Some(drive) = next_drive {
                self.folder_pane.select_drive(drive);
            }

            let previous_sort = self.settings.folder_tree_sort_order;
            let next_sort = folder_tree_sort_combo(ui, previous_sort);
            if next_sort != previous_sort {
                // The in-flight DFS/sibling/smart-folder result owns the previous tree-order
                // snapshot. Drop it before publishing the new authoritative order; an exact-path
                // pane open does not depend on ordering and remains valid.
                self.cancel_inflight_order_dependent_folder_nav();
                self.settings.folder_tree_sort_order = next_sort;
                let active = self.effective_folder();
                self.folder_pane.sync_to_active(
                    active.as_deref(),
                    FolderPaneListingOptions::from_settings(&self.settings),
                );
                self.settings.save();
            }

            let reload = ui
                .small_button("↻")
                .on_hover_text(crate::i18n::tr("フォルダツリーを再読み込み"));
            if reload.clicked() {
                let active = self.effective_folder();
                self.folder_pane.reload_for_active(
                    active.as_deref(),
                    FolderPaneListingOptions::from_settings(&self.settings),
                );
            }
        });
    }

    fn apply_folder_pane_branch_click(&mut self, path: &std::path::Path, expanded: bool) {
        self.folder_pane.set_focus_tree();
        self.folder_pane.set_cursor(path.to_path_buf());
        self.folder_pane.set_branch_expanded(path, expanded);
    }

    fn folder_pane_name_activation(&self, path: std::path::PathBuf) -> FolderPaneActivation {
        if self
            .folder_pane
            .active_path()
            .is_some_and(|active| crate::folder_tree::path_eq(active, &path))
        {
            FolderPaneActivation::RefreshActive(path)
        } else {
            FolderPaneActivation::Open(path)
        }
    }

    fn render_folder_pane_tree(&mut self, ui: &mut egui::Ui) -> Option<FolderPaneActivation> {
        self.render_folder_pane_tree_with(
            ui,
            crate::app::main_drop::clipboard_has_drop_files,
            |app, ctx, path| app.paste_tree_files_to_folder(ctx, path),
        )
    }

    fn render_folder_pane_tree_with(
        &mut self,
        ui: &mut egui::Ui,
        mut clipboard_files: impl FnMut() -> bool,
        mut paste: impl FnMut(&mut Self, &egui::Context, std::path::PathBuf),
    ) -> Option<FolderPaneActivation> {
        if ui.ctx().viewport_id() != egui::ViewportId::ROOT {
            return None;
        }
        if self.folder_pane_disabled() {
            close_folder_pane_paste_menu(ui.ctx());
            self.folder_pane
                .invalidate_label_display(GestureReset::PaneDisabled);
        }
        let mut nav = None;
        let mut pointer_row_clicked = false;
        // The keyboard phase has completed. Apply each pointer outcome once,
        // including arrows, before drawing the resulting pane state.
        for result in self
            .folder_pane
            .take_label_results(ui.ctx().cumulative_pass_nr())
        {
            match result {
                FolderPaneLabelResult::Single(path) => {
                    if self.main_chrome_pointer_blocked() {
                        let block_reason = self.folder_pane_start_block_diagnostic();
                        self.folder_pane
                            .clear_label_click(GestureReset::SingleMainChromeBlocked {
                                block_reason,
                            });
                        continue;
                    }
                    self.folder_pane.set_focus_tree();
                    self.folder_pane.set_cursor(path.clone());
                    // The last name activation replaces even an earlier move
                    // candidate when it selects the current location.
                    nav = Some(self.folder_pane_name_activation(path));
                    pointer_row_clicked = true;
                    self.folder_pane.cursor_scroll = FolderPaneCursorScroll::Idle;
                }
                FolderPaneLabelResult::Arrow(path) => {
                    if self.main_chrome_pointer_blocked() {
                        let block_reason = self.folder_pane_start_block_diagnostic();
                        self.folder_pane
                            .clear_label_click(GestureReset::ArrowMainChromeBlocked {
                                block_reason,
                            });
                        continue;
                    }
                    if let Some(row) = self
                        .folder_pane
                        .visible_rows()
                        .into_iter()
                        .find(|row| crate::folder_tree::path_eq(&row.path, &path))
                        && (row.expanded || row.has_children_or_unknown)
                    {
                        self.apply_folder_pane_branch_click(&path, !row.expanded);
                        pointer_row_clicked = true;
                        self.folder_pane.cursor_scroll = FolderPaneCursorScroll::Idle;
                    }
                }
                FolderPaneLabelResult::Toggle { path, expanded } => {
                    if self.main_chrome_pointer_blocked_except_sidecar_restore() {
                        let block_reason = self.folder_pane_continuation_block_diagnostic();
                        self.folder_pane
                            .clear_label_click(GestureReset::ToggleMainChromeBlocked {
                                block_reason,
                            });
                        continue;
                    }
                    if self
                        .folder_pane
                        .visible_rows()
                        .iter()
                        .any(|row| crate::folder_tree::path_eq(&row.path, &path))
                    {
                        self.folder_pane.set_branch_expanded(&path, expanded);
                    }
                }
            }
        }
        let (rows, row_indices) = self.folder_pane.visible_rows_indexed();
        if rows.is_empty() {
            close_folder_pane_paste_menu(ui.ctx());
            ui.centered_and_justified(|ui| {
                ui.label(crate::i18n::tr("ドライブが見つかりません"));
            });
            return None;
        }

        // Take the old request so clicks/arrows during this draw can publish a
        // new Requested without the old draw's completion overwriting it.
        let mut cursor_scroll = std::mem::take(&mut self.folder_pane.cursor_scroll);
        if cursor_scroll == FolderPaneCursorScroll::FollowingRefresh
            && ui.is_enabled()
            && ui.rect_contains_pointer(ui.clip_rect())
            && ui.input(|input| {
                input.pointer.any_pressed()
                    || input.smooth_scroll_delta() != egui::Vec2::ZERO
                    || input
                        .events
                        .iter()
                        .any(|event| matches!(event, egui::Event::MouseWheel { .. }))
            })
        {
            // A press starts scrollbar/content dragging (or a new row action).
            // Explicit input in this pane takes ownership from automatic reveal.
            cursor_scroll = FolderPaneCursorScroll::Idle;
        }
        let mut cursor_drawn = false;
        let mut label_widgets = Vec::new();
        // Compare in place before cloning paths. Keep the same Arc on unchanged passes.
        let memory_id = ui.make_persistent_id("folder_pane_tree_anchor");
        let previous = ui
            .ctx()
            .data(|data| data.get_temp::<FolderPaneScrollMemory>(memory_id));
        let paths_changed = previous.as_ref().is_none_or(|previous| {
            previous.paths.len() != rows.len()
                || !previous
                    .paths
                    .iter()
                    .zip(&rows)
                    .all(|(path, row)| path == &row.path)
        });
        let paths: std::sync::Arc<[std::path::PathBuf]> = if paths_changed {
            rows.iter().map(|row| row.path.clone()).collect()
        } else {
            previous.as_ref().unwrap().paths.clone()
        };
        let row_height = folder_pane_row_height(ui);
        let pitch = row_height + ui.spacing().item_spacing.y;
        let pitch_changed = previous
            .as_ref()
            .is_none_or(|previous| (previous.pitch - pitch).abs() > 0.1);
        let restore = previous
            .as_ref()
            .filter(|_| paths_changed)
            .map(|previous| previous.restore(&paths, pitch));

        // The index retains every widget ever drawn in this display lifetime.
        // Lifecycle resets clear the same shared index; freshness gates do not.
        let row_ids = self.folder_pane.row_ids.clone();
        ui.ctx()
            .data_mut(|data| data.insert_temp(folder_pane_row_ids_id(), row_ids.clone()));
        let requested_paths: std::collections::HashSet<_> = {
            let focused = ui
                .memory(|memory| memory.focused())
                .map(|id| id.accesskit_id());
            let index = row_ids.0.lock().unwrap();
            ui.input(|input| {
                input
                    .events
                    .iter()
                    .filter_map(|event| match event {
                        egui::Event::AccessKitActionRequest(request) => Some(request.target_node),
                        _ => None,
                    })
                    .chain(focused)
                    .filter_map(|id| index.get(&id))
                    .map(|path| crate::path_key::normalize_keep_drive(path))
                    .collect()
            })
        };
        let extra_rows = folder_pane_extra_row_indices(&row_indices, &requested_paths);
        let mut scroll = egui::ScrollArea::vertical()
            // Commit a one-shot reveal in this layout, with no absolute native
            // animation target left alive across later cache replacements.
            .animated(false)
            .scroll_source(egui::scroll_area::ScrollSource {
                drag: egui::scroll_area::DragScroll::Always,
                ..Default::default()
            })
            .id_salt("folder_pane_tree_scroll")
            .auto_shrink([false, false]);
        if cursor_scroll == FolderPaneCursorScroll::Idle
            && let Some(offset) = restore
        {
            scroll = scroll.vertical_scroll_offset(offset);
        }
        let mut probe_window = Vec::new();
        let mut output = scroll.show_rows(ui, row_height, rows.len(), |ui, range| {
            // Only the viewport range owns probe demand. Extra AccessKit/focus
            // rows below may be drawn while outside that range.
            probe_window = range
                .clone()
                .map(|index| crate::path_key::normalize_keep_drive(&rows[index].path))
                .collect();
            let mut cursor_revealed = false;
            ui.set_width(ui.available_width());
            let content_origin = ui.max_rect().top() - range.start as f32 * pitch;
            let logical_rect = |index: usize| {
                egui::Rect::from_min_size(
                    egui::pos2(ui.max_rect().left(), content_origin + index as f32 * pitch),
                    egui::vec2(ui.available_width(), row_height),
                )
            };
            let cursor = rows.iter().position(|row| row.is_cursor);
            // Build the union in logical order, so egui retains input ordering.
            let mut draw_rows: Vec<_> = range.collect();
            draw_rows.extend(extra_rows.iter().copied());
            draw_rows.sort_unstable();
            draw_rows.dedup();
            let mut row_events = draw_rows.clone();
            row_events.extend(cursor.filter(|_| cursor_scroll != FolderPaneCursorScroll::Idle));
            row_events.sort_unstable();
            row_events.dedup();
            let row_rects: Vec<_> = row_events
                .iter()
                .map(|&index| logical_rect(index))
                .collect();
            for (index, logical_rect) in row_events.into_iter().zip(row_rects) {
                if draw_rows.binary_search(&index).is_ok() {
                    let row = &rows[index];
                    // Expansion can add rows before an AccessKit target in this
                    // same pass. Component identity belongs to the path, not its
                    // current ordinal in the tree.
                    let row_id = ui.make_persistent_id((
                        "folder_pane_row",
                        crate::path_key::normalize_keep_drive(&row.path),
                    ));
                    let (arrow_resp, resp, row_rect) = ui
                        .scope_builder(
                            egui::UiBuilder::new()
                                .scope_id(row_id)
                                .max_rect(logical_rect),
                            |ui| {
                                draw_folder_pane_row(
                                    ui,
                                    row,
                                    self.folder_pane.has_focus,
                                    self.main_drop_hover_matches(
                                        &row.path,
                                        crate::main_drop_target::DropPlace::Tree,
                                    ),
                                    row_height,
                                )
                            },
                        )
                        .inner;
                    register_folder_pane_row_ids(ui.ctx(), &row_ids, row_id, &row.path);
                    label_widgets.push(FolderPaneLabelWidgets {
                        path: row.path.clone(),
                        row_rect,
                        label: resp.id,
                        label_rect: resp.rect,
                        arrow: arrow_resp.id,
                        arrow_rect: if row.expanded || row.has_children_or_unknown {
                            arrow_resp.rect
                        } else {
                            egui::Rect::NOTHING
                        },
                    });
                    if ui.is_enabled()
                        && ui.rect_contains_pointer(row_rect)
                        && ui.input(|input| {
                            input.pointer.button_clicked(egui::PointerButton::Secondary)
                        })
                    {
                        let frame = ui.ctx().cumulative_frame_nr();
                        let already_opened = ui
                            .ctx()
                            .data(|data| {
                                data.get_temp::<FolderPanePasteMenu>(folder_pane_paste_menu_id())
                            })
                            .is_some_and(|menu| menu.opened_frame == frame);
                        if !already_opened {
                            let menu = FolderPanePasteMenu {
                                path: row.path.clone(),
                                position: ui
                                    .ctx()
                                    .pointer_hover_pos()
                                    .unwrap_or(row_rect.left_bottom()),
                                files_available: clipboard_files(),
                                opened_frame: frame,
                            };
                            ui.ctx().data_mut(|data| {
                                data.insert_temp(folder_pane_paste_menu_id(), menu)
                            });
                            egui::Popup::open_id(ui.ctx(), folder_pane_paste_menu_id());
                        }
                    }
                    #[cfg(test)]
                    ui.ctx().data_mut(|data| {
                        data.insert_temp(folder_pane_test_row_rect_id(&row.path), row_rect);
                        data.insert_temp(
                            egui::Id::unique(("folder_pane_test_label_id", row.path.as_path())),
                            resp.id,
                        );
                        data.insert_temp(
                            egui::Id::unique(("folder_pane_test_label_rect", row.path.as_path())),
                            resp.rect,
                        );
                    });
                    if (row.expanded || row.has_children_or_unknown)
                        && arrow_resp.clicked()
                        && !arrow_resp.clicked_by(egui::PointerButton::Primary)
                        && !arrow_resp.clicked_by(egui::PointerButton::Secondary)
                        && !self
                            .folder_pane
                            .label_pointer_activation_owned(arrow_resp.id)
                    {
                        self.folder_pane
                            .clear_label_click(GestureReset::NonPrimaryArrowActivation);
                        self.apply_folder_pane_branch_click(&row.path, !row.expanded);
                    }
                    if resp.clicked()
                        && !resp.clicked_by(egui::PointerButton::Primary)
                        && !resp.clicked_by(egui::PointerButton::Secondary)
                        && !self.folder_pane.label_pointer_activation_owned(resp.id)
                    {
                        self.folder_pane
                            .clear_label_click(GestureReset::NonPrimaryLabelActivation);
                        self.folder_pane.set_focus_tree();
                        self.folder_pane.set_cursor(row.path.clone());
                        nav = Some(self.folder_pane_name_activation(row.path.clone()));
                    }
                }
                // Reveal at the cursor's place in logical order, even without drawing
                // that row. Later row responses retain their ScrollIntoView priority.
                if cursor_scroll != FolderPaneCursorScroll::Idle && cursor == Some(index) {
                    cursor_drawn = true;
                    if cursor_scroll == FolderPaneCursorScroll::Requested
                        || paths_changed
                        || pitch_changed
                    {
                        ui.scroll_to_rect(logical_rect, Some(egui::Align::Center));
                        cursor_revealed = true;
                        #[cfg(test)]
                        ui.ctx().data_mut(|data| {
                            let id = egui::Id::unique("folder_pane_test_cursor_scrolls");
                            let count = data.get_temp::<usize>(id).unwrap_or_default();
                            data.insert_temp(id, count + 1);
                        });
                    }
                }
            }
            cursor_revealed
        });
        if self.folder_pane.set_probe_window(probe_window) {
            ui.ctx().request_repaint();
        }
        register_folder_pane_tooltip_ids(ui.ctx(), &row_ids, ui.layer_id());
        for widget in &mut label_widgets {
            widget.row_rect = widget.row_rect.intersect(output.inner_rect);
            widget.label_rect = widget.label_rect.intersect(output.inner_rect);
            widget.arrow_rect = widget.arrow_rect.intersect(output.inner_rect);
        }
        self.folder_pane.label_display = Some(FolderPaneLabelDisplay {
            pass: ui.ctx().cumulative_pass_nr(),
            layer: ui.layer_id(),
            pane_rect: ui.clip_rect(),
            rect: output.inner_rect,
            rows: label_widgets,
        });
        if let Some(menu) = ui
            .ctx()
            .data(|data| data.get_temp::<FolderPanePasteMenu>(folder_pane_paste_menu_id()))
        {
            let admission = self.shell_transfer_admission(ui.ctx());
            if show_folder_pane_paste_menu(ui, &menu, admission) {
                // Recheck at invocation: a menu's enabled state is not an admission ticket.
                match self.shell_transfer_admission(ui.ctx()) {
                    Ok(()) => paste(self, &ui.ctx().clone(), menu.path),
                    Err(reason) => self.show_feedback_warning(reason),
                }
            }
        }
        if !egui::Popup::is_id_open(ui.ctx(), folder_pane_paste_menu_id()) {
            ui.ctx()
                .data_mut(|data| data.remove::<FolderPanePasteMenu>(folder_pane_paste_menu_id()));
        }
        if output.inner {
            // The new reveal owns this vertical position. Retire the previous
            // drag/animation motion even when the reveal's delta was zero.
            output.state.stop_vertical_scroll_motion();
            output.state.store(ui.ctx(), output.id);
        }
        #[cfg(test)]
        ui.ctx().data_mut(|data| {
            data.insert_temp(
                egui::Id::unique("folder_pane_test_viewport"),
                output.inner_rect,
            );
            data.insert_temp(
                egui::Id::unique("folder_pane_test_scroll_state"),
                output.state,
            );
        });
        ui.ctx().data_mut(|data| {
            data.insert_temp(
                memory_id,
                FolderPaneScrollMemory {
                    paths,
                    offset: output.state.unclamped_offset().y,
                    pitch,
                },
            )
        });
        if pointer_row_clicked {
            // Neither the old request nor refresh-following belongs to this cursor.
            self.folder_pane.cursor_scroll = FolderPaneCursorScroll::Idle;
        } else if self.folder_pane.cursor_scroll == FolderPaneCursorScroll::Idle {
            self.folder_pane.cursor_scroll = if cursor_drawn {
                if self.folder_pane.has_demand_pending() {
                    FolderPaneCursorScroll::FollowingRefresh
                } else {
                    FolderPaneCursorScroll::Idle
                }
            } else {
                cursor_scroll
            };
        }
        nav
    }
}

#[derive(Clone)]
struct FolderPaneScrollMemory {
    paths: std::sync::Arc<[std::path::PathBuf]>,
    offset: f32,
    pitch: f32,
}

#[cfg(test)]
fn folder_pane_test_row_rect_id(path: &std::path::Path) -> egui::Id {
    egui::Id::unique(("folder_pane_test_row_rect", path))
}

impl FolderPaneScrollMemory {
    fn restore(&self, paths: &[std::path::PathBuf], pitch: f32) -> f32 {
        if self.paths.is_empty() {
            return self.offset;
        }
        let index = ((self.offset / self.pitch).floor() as usize).min(self.paths.len() - 1);
        let offset_in_row = self.offset - index as f32 * self.pitch;
        // Prefer the top row, then a nearby surviving row, then a visible ancestor.
        let positions: std::collections::HashMap<_, _> = paths
            .iter()
            .enumerate()
            .map(|(index, path)| (crate::path_key::normalize_keep_drive(path), index))
            .collect();
        let remaining = self.paths[index..]
            .iter()
            .chain(self.paths[..index].iter().rev());
        for path in remaining {
            if let Some(&next) = positions.get(&crate::path_key::normalize_keep_drive(path)) {
                return (next as f32 * pitch + offset_in_row).max(0.0);
            }
        }
        for ancestor in self.paths[index].ancestors().skip(1) {
            if let Some(next) = paths
                .iter()
                .position(|candidate| crate::folder_tree::path_eq(candidate, ancestor))
            {
                return next as f32 * pitch;
            }
        }
        self.offset
    }
}

#[doc(hidden)]
pub fn draw_drop_hover_snapshot_fixture(ui: &mut egui::Ui) {
    ui.label(crate::i18n::tr("外からのドラッグの落とし先"));
    for (path, drop_target) in [("通常のフォルダ", false), ("落とし先のフォルダ", true)]
    {
        let row = folder_pane::FolderPaneRow {
            path: path.into(),
            depth: 0,
            expanded: false,
            loading: false,
            has_children_or_unknown: true,
            is_active: false,
            is_cursor: false,
            error: None,
        };
        draw_folder_pane_row(ui, &row, false, drop_target, folder_pane_row_height(ui));
    }
    ui.separator();
    crate::app::draw_drop_hover_snapshot_cells(ui);
    ui.separator();
    crate::ui_main::draw_details_drop_hover_snapshot_rows(ui);
}

#[doc(hidden)]
pub fn draw_folder_tree_paste_menu_snapshot_fixture(
    ui: &mut egui::Ui,
    enabled: bool,
) -> egui::Rect {
    // Only fixed presentation data: no App, clipboard query, filesystem or Shell.
    let row = folder_pane::FolderPaneRow {
        path: "C:/Pictures/貼り付け先".into(),
        depth: 0,
        expanded: false,
        loading: false,
        has_children_or_unknown: true,
        is_active: false,
        is_cursor: false,
        error: None,
    };
    let (_, _, row_rect) = draw_folder_pane_row(ui, &row, false, false, folder_pane_row_height(ui));
    if ui.rect_contains_pointer(row_rect)
        && ui.input(|input| input.pointer.button_clicked(egui::PointerButton::Secondary))
    {
        egui::Popup::open_id(ui.ctx(), folder_pane_paste_menu_id());
    }
    let menu = FolderPanePasteMenu {
        path: row.path,
        position: row_rect.left_bottom(),
        files_available: enabled,
        opened_frame: ui.ctx().cumulative_frame_nr(),
    };
    // Use the production popup, including its theme, button and disabled appearance.
    let _ = show_folder_pane_paste_menu(ui, &menu, Ok(()));
    row_rect
}

#[doc(hidden)]
pub fn draw_folder_pane_location_snapshot_fixture(ui: &mut egui::Ui) {
    for (title, has_focus, cursor) in [
        ("現在地のみ（フォーカスなし）", false, 1),
        ("操作カーソル ≠ 現在地（フォーカスあり）", true, 2),
        ("同じ行（フォーカスあり）", true, 1),
    ] {
        ui.push_id(title, |ui| {
            ui.label(crate::i18n::tr(title));
            for (index, path) in [
                r"C:\Pictures",
                r"C:\Pictures\現在のフォルダ",
                r"C:\Pictures\次のフォルダ",
            ]
            .into_iter()
            .enumerate()
            {
                let row = folder_pane::FolderPaneRow {
                    path: path.into(),
                    depth: usize::from(index != 0),
                    expanded: index == 0,
                    loading: false,
                    // Unloaded branches have a named disclosure arrow, like the live tree.
                    has_children_or_unknown: true,
                    is_active: index == 1,
                    is_cursor: index == cursor,
                    error: None,
                };
                draw_folder_pane_row(ui, &row, has_focus, false, folder_pane_row_height(ui));
            }
        });
        ui.separator();
    }
}

#[doc(hidden)]
pub fn draw_folder_pane_refresh_snapshot_fixture(ui: &mut egui::Ui) {
    for (name, expanded, has_children_or_unknown, loading, error) in [
        ("空フォルダ（展開中）", true, false, false, None),
        ("空フォルダ（折りたたみ後）", false, false, false, None),
        ("未確認・子あり（折りたたみ）", false, true, false, None),
        ("再確認中・前の表示を保持", true, true, true, None),
        (
            "列挙失敗・前の表示を保持",
            true,
            true,
            false,
            Some("列挙に失敗しました".into()),
        ),
    ] {
        draw_folder_pane_row(
            ui,
            &folder_pane::FolderPaneRow {
                path: std::path::PathBuf::from(name),
                depth: 0,
                expanded,
                loading,
                has_children_or_unknown,
                is_active: false,
                is_cursor: false,
                error,
            },
            false,
            false,
            folder_pane_row_height(ui),
        );
    }
}

#[cfg(test)]
#[path = "ui_folder_pane_drop_tests.rs"]
mod drop_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::Queryable;

    #[test]
    fn virtual_tree_leaf_disclosure_space_is_not_a_button_or_focus_target() {
        let mut test = VirtualTreeTest::new(3);
        test.settle();
        let target = test.paths[0].clone();
        let old_label = test.row(&target).label;
        let old_label_rect = test.row(&target).label_rect;
        let old_row_rect = test.row(&target).row_rect;
        let old_arrow_rect = test.row(&target).arrow_rect;
        assert!(old_arrow_rect.is_positive());

        test.app
            .folder_pane
            .test_seed_listing(&target, vec![], false);
        test.frame(vec![]);
        let arrow = test.row(&target).arrow;
        assert!(!test.row(&target).arrow_rect.is_positive());
        assert_eq!(test.row(&target).label, old_label);
        assert_eq!(test.row(&target).label_rect, old_label_rect);
        assert_eq!(test.row(&target).row_rect, old_row_rect);
        let empty_rect = test.ctx.viewport(|viewport| {
            let widgets = &viewport.prev_pass.widgets;
            let empty = widgets.get(arrow).expect("leaf column allocation");
            assert_eq!(empty.sense, egui::Sense::hover());
            assert!(!empty.sense.is_focusable());
            assert!(!empty.sense.interactive());
            assert!(
                widgets
                    .info(arrow)
                    .is_none_or(|info| info.role != egui::Role::Button)
            );
            empty.rect
        });
        assert_eq!(empty_rect, old_arrow_rect);
        test.frame(vec![VirtualTreeTest::action(
            arrow,
            egui::accesskit::Action::Focus,
        )]);
        assert_ne!(test.ctx.memory(|memory| memory.focused()), Some(arrow));

        test.click(empty_rect.center(), egui::PointerButton::Primary);
        assert!(test.navigation.is_none());
        assert!(
            !test
                .app
                .folder_pane
                .visible_rows()
                .iter()
                .find(|row| row.path == target)
                .unwrap()
                .expanded
        );
        assert!(!test.ctx.read_response(arrow).unwrap().clicked());

        // A nearby name click followed by a blank-column click remains inert.
        let name_pos = egui::pos2(old_label_rect.left() + 0.1, old_label_rect.center().y);
        let empty_pos = egui::pos2(empty_rect.right() - 0.1, empty_rect.center().y);
        assert!(name_pos.distance(empty_pos) < 6.0);
        test.click(name_pos, egui::PointerButton::Primary);
        assert_eq!(
            test.navigation,
            Some(FolderPaneActivation::Open(target.clone()))
        );
        test.click(empty_pos, egui::PointerButton::Primary);
        assert!(test.navigation.is_none());
        assert!(
            !test
                .app
                .folder_pane
                .visible_rows()
                .iter()
                .find(|row| row.path == target)
                .unwrap()
                .expanded
        );

        test.click(empty_rect.center(), egui::PointerButton::Secondary);
        assert_eq!(
            test.ctx
                .data(|data| data.get_temp::<FolderPanePasteMenu>(folder_pane_paste_menu_id()))
                .unwrap()
                .path,
            target
        );
        close_folder_pane_paste_menu(&test.ctx);
        test.click(name_pos, egui::PointerButton::Primary);
        test.click(name_pos, egui::PointerButton::Primary);
        assert!(
            test.app
                .folder_pane
                .visible_rows()
                .iter()
                .find(|row| row.path == target)
                .unwrap()
                .expanded
        );
    }

    #[test]
    fn actual_folder_pane_empty_branch_can_collapse_and_mouse_reexpand_after_external_add() {
        use std::{cell::RefCell, rc::Rc};
        let app = Rc::new(RefCell::new(crate::app::setup_app_for_test()));
        // This harness draws the main pane after startup, without running the
        // indexer initialization driver or its startup overlay.
        app.borrow_mut()
            .indexer_init
            .mark_unavailable_if_not_ready();
        app.borrow_mut().settings.folder_tree_pane_visible = true;
        let root = app.borrow().tmp.path().join("tree");
        let branch = root.join("empty");
        std::fs::create_dir_all(&branch).unwrap();
        *app.borrow_mut().folder_pane =
            folder_pane::FolderPaneState::test_tree(&root, vec![branch.clone()]);
        app.borrow_mut().folder_pane.test_scan_subtree(root.clone());
        app.borrow_mut()
            .folder_pane
            .test_seed_listing(&branch, vec![], true);
        let captured = app.clone();
        let mut fonts = false;
        let mut h = crate::test_ui::builder()
            .with_size(egui::vec2(480.0, 300.0))
            // Each queued hover/press/release is a separate harness frame.
            .with_step_dt(1.0 / 60.0)
            .build_ui(move |ui| {
                if !fonts {
                    crate::ui_fonts::configure_fonts(ui.ctx());
                    crate::egui_focus_policy::install_tab_shortcut_focus_policy(ui.ctx());
                    fonts = true;
                    ui.ctx().request_repaint();
                    return;
                }
                crate::test_ui::full_viewport_ui(ui, |ui| {
                    captured
                        .borrow_mut()
                        .begin_folder_pane_label_input(ui.ctx());
                    captured.borrow_mut().render_folder_pane_tree(ui);
                    captured
                        .borrow_mut()
                        .finish_folder_pane_presentation(ui.ctx(), true);
                });
            });
        h.run_steps(3);
        h.get_all_by_label("▼")
            .nth(1)
            .expect("expanded empty disclosure")
            .click();
        h.run_steps(2);
        app.borrow_mut().folder_pane.test_settle();
        h.run_steps(2);
        assert!(
            !app.borrow()
                .folder_pane
                .visible_rows()
                .iter()
                .find(|row| row.path == branch)
                .unwrap()
                .expanded
        );
        let closed = app
            .borrow()
            .folder_pane
            .visible_rows()
            .into_iter()
            .find(|row| row.path == branch)
            .unwrap();
        assert!(!closed.has_children_or_unknown);
        assert!(
            !app.borrow()
                .folder_pane
                .label_display
                .as_ref()
                .unwrap()
                .rows
                .iter()
                .find(|row| row.path == branch)
                .unwrap()
                .arrow_rect
                .is_positive()
        );
        std::fs::create_dir(branch.join("new")).unwrap();
        // A confirmed leaf has no arrow hit target, but its name remains a
        // disclosure entry point after external children have appeared.
        h.get_by_label("empty").click();
        h.run_steps(1);
        h.get_by_label("empty").click();
        h.run_steps(2);
        assert!(
            app.borrow()
                .folder_pane
                .visible_rows()
                .iter()
                .any(|row| { row.path == branch && row.expanded && row.loading }),
            "double click must demand a new listing despite the old empty cache"
        );
        app.borrow_mut().folder_pane.test_settle();
        h.run_steps(2);
        assert_eq!(
            app.borrow().folder_pane.test_children(&branch),
            vec![branch.join("new")]
        );
        assert!(
            app.borrow()
                .folder_pane
                .visible_rows()
                .iter()
                .any(|row| { row.path == branch.join("new") })
        );
    }

    #[test]
    fn actual_folder_pane_same_drive_selection_explicitly_refreshes_unchanged_root() {
        use std::{cell::RefCell, rc::Rc};
        let app = Rc::new(RefCell::new(crate::app::setup_app_for_test()));
        let root = app.borrow().tmp.path().join("tree");
        std::fs::create_dir(&root).unwrap();
        *app.borrow_mut().folder_pane = folder_pane::FolderPaneState::test_tree(&root, vec![]);
        // This fixture draws only the header (no live-drive synchronization).
        app.borrow_mut()
            .folder_pane
            .test_set_drive_choices(vec![root.clone()]);
        let captured = app.clone();
        let mut fonts = false;
        let mut h = crate::test_ui::builder()
            .with_size(egui::vec2(480.0, 300.0))
            .build_ui(move |ui| {
                if !fonts {
                    crate::ui_fonts::configure_fonts(ui.ctx());
                    crate::egui_focus_policy::install_tab_shortcut_focus_policy(ui.ctx());
                    fonts = true;
                    ui.ctx().request_repaint();
                    return;
                }
                crate::test_ui::full_viewport_ui(ui, |ui| {
                    captured.borrow_mut().render_folder_pane_header(ui)
                });
            });
        h.run_steps(3);
        std::fs::create_dir(root.join("new")).unwrap();
        h.get_by_label("Drive").click();
        h.run_steps(2);
        h.get_all_by_label(&folder_pane::drive_label(&root))
            .last()
            .expect("selected drive popup item")
            .click();
        h.run_steps(2);
        assert!(
            app.borrow().folder_pane.test_unverified(&root),
            "same-drive actual click must enqueue a recheck"
        );
        app.borrow_mut().folder_pane.test_settle();
        assert_eq!(
            app.borrow().folder_pane.test_children(&root),
            vec![root.join("new")]
        );
    }

    #[test]
    fn actual_folder_pane_deep_scroll_anchor_keeps_real_coordinate_and_cursor_scroll_wins() {
        use std::{cell::RefCell, rc::Rc};
        let app = Rc::new(RefCell::new(crate::app::setup_app_for_test()));
        let root = app.borrow().tmp.path().join("tree");
        let children: Vec<_> = (0..6000)
            .map(|i| root.join(format!("row-{i:04}")))
            .collect();
        *app.borrow_mut().folder_pane =
            folder_pane::FolderPaneState::test_tree(&root, children.clone());
        let captured = app.clone();
        let mut fonts = false;
        let once = Rc::new(RefCell::new(Some(1800.5)));
        let requested = once.clone();
        let mut h = crate::test_ui::builder()
            .with_size(egui::vec2(480.0, 300.0))
            .build_ui(move |ui| {
                if !fonts {
                    crate::ui_fonts::configure_fonts(ui.ctx());
                    crate::egui_focus_policy::install_tab_shortcut_focus_policy(ui.ctx());
                    fonts = true;
                    ui.ctx().request_repaint();
                    return;
                }
                crate::test_ui::full_viewport_ui(ui, |ui| {
                    // Seed the real ScrollArea state, then exercise the live pane unchanged.
                    if let Some(offset) = requested.borrow_mut().take() {
                        let id = ui.make_persistent_id("folder_pane_tree_anchor");
                        ui.ctx().data_mut(|data| {
                            data.insert_temp(
                                id,
                                FolderPaneScrollMemory {
                                    paths: std::sync::Arc::from([]),
                                    offset,
                                    pitch: 27.0,
                                },
                            )
                        });
                    }
                    captured.borrow_mut().render_folder_pane_tree(ui);
                });
            });
        h.run_steps(3);
        let rect = |ctx: &egui::Context, path: &std::path::Path| {
            ctx.data(|data| data.get_temp::<egui::Rect>(folder_pane_test_row_rect_id(path)))
                .unwrap()
        };
        // AccessKit clips partly visible labels. Use the real allocation rectangles,
        // including the portion above the viewport, for the path anchor assertion.
        let anchor = app
            .borrow()
            .folder_pane
            .label_display
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .find(|row| row.row_rect.is_positive())
            .unwrap()
            .path
            .clone();
        let anchor_index = children.iter().position(|path| path == &anchor).unwrap();
        let anchor = children[anchor_index].clone();
        let target = rect(&h.ctx, &anchor);
        let adjacent = rect(&h.ctx, &children[anchor_index + 1]);
        assert!(
            (adjacent.top()
                - target.top()
                - target.height()
                - h.ctx.global_style().spacing.item_spacing.y)
                .abs()
                < 0.1,
            "actual allocation height and spacing must match the drawn pitch: {target:?} {adjacent:?}"
        );
        let mut added = children.clone();
        added.insert(0, root.join("aaa"));
        app.borrow_mut()
            .folder_pane
            .test_seed_listing(&root, added, true);
        h.run_steps(2);
        assert!(
            app.borrow()
                .folder_pane
                .label_display
                .as_ref()
                .unwrap()
                .rows
                .iter()
                .any(|row| row.path == anchor && row.row_rect.is_positive()),
            "anchor must be drawn in the updated pass before reading its temp rect"
        );
        assert!((rect(&h.ctx, &anchor).top() - target.top()).abs() < 0.1);
        let mut reversed = children.clone();
        reversed.reverse();
        app.borrow_mut()
            .folder_pane
            .test_seed_listing(&root, reversed, true);
        h.run_steps(2);
        assert!(
            app.borrow()
                .folder_pane
                .label_display
                .as_ref()
                .unwrap()
                .rows
                .iter()
                .any(|row| row.path == anchor && row.row_rect.is_positive()),
            "reordered anchor must be drawn before reading its temp rect"
        );
        assert!((rect(&h.ctx, &anchor).top() - target.top()).abs() < 0.1);
        app.borrow_mut()
            .folder_pane
            .set_cursor(children[5000].clone());
        h.run_steps(30);
        let cursor = h.get_by_label("row-5000").rect();
        assert!(cursor.center().y > 0.0 && cursor.center().y < 300.0);
    }

    /// No scanner, native window, clipboard or normal-profile data is used.
    struct VirtualTreeTest {
        app: crate::app::AppTestEnvForTest,
        ctx: egui::Context,
        root: std::path::PathBuf,
        paths: Vec<std::path::PathBuf>,
        time: f64,
        height: f32,
        native_pixels_per_point: f32,
        offset: Option<f32>,
        disabled: bool,
        modal: bool,
        memory_id: egui::Id,
        navigation: Option<FolderPaneActivation>,
        pasted: Vec<std::path::PathBuf>,
        pad_y: Option<f32>,
    }

    impl VirtualTreeTest {
        fn new(count: usize) -> Self {
            let mut app = crate::app::setup_app_for_test();
            app.indexer_init.mark_unavailable_if_not_ready();
            app.main_hwnd = Some(1);
            app.settings.folder_tree_pane_visible = true;
            let root = app.tmp.path().join("virtual-tree");
            let paths = (0..count)
                .map(|i| root.join(format!("row-{i:04}")))
                .collect::<Vec<_>>();
            *app.folder_pane = folder_pane::FolderPaneState::test_tree(&root, paths.clone());
            let ctx = egui::Context::default();
            crate::egui_focus_policy::install_tab_shortcut_focus_policy(&ctx);
            crate::ui_fonts::configure_fonts(&ctx);
            ctx.enable_accesskit();
            ctx.options_mut(|options| options.max_passes = 1.try_into().unwrap());
            Self {
                app,
                ctx,
                root,
                paths,
                time: 0.0,
                height: 300.0,
                native_pixels_per_point: 1.0,
                offset: None,
                disabled: false,
                modal: false,
                memory_id: egui::Id::NULL,
                navigation: None,
                pasted: vec![],
                pad_y: None,
            }
        }

        fn input(&mut self, events: Vec<egui::Event>) -> egui::RawInput {
            // Every pass using this Context, including geometry-only passes,
            // advances this one f64 clock instead of mixing egui's implicit dt
            // (an f32) with a separately calculated frame ordinal / 60.
            self.time += 1.0 / 60.0;
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(480.0, self.height),
                )),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            // Change DPI at a fixed logical viewport size. set_pixels_per_point
            // changes zoom and rescales screen_rect on its first pass instead.
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(self.native_pixels_per_point);
            input
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> usize {
            let ctx = self.ctx.clone();
            let input = self.input(events);
            let output = ctx.run_ui(input, |ui| {
                if self.modal {
                    egui::Modal::new(egui::Id::unique("virtual_tree_modal")).show(&ctx, |ui| {
                        ui.label("modal");
                    });
                }
                if let Some(y) = self.pad_y.take() {
                    // Reuse the existing headless admission helper; no foreground
                    // HWND or physical controller is involved. stick_pair reads
                    // physical axes; set_axis seeds both physical and delivered
                    // levels. Neutral resets the repeat gate before each step.
                    self.app
                        .gamepad
                        .state
                        .set_axis(crate::gamepad::PadAxis::LeftY, 0.0);
                    self.app.dispatch_neutral_gamepad_poll_for_test(&ctx);
                    self.app
                        .gamepad
                        .state
                        .set_axis(crate::gamepad::PadAxis::LeftY, y);
                    self.app.dispatch_neutral_gamepad_poll_for_test(&ctx);
                }
                self.app.begin_folder_pane_label_input(&ctx);
                crate::test_ui::full_viewport_ui(ui, |ui| {
                    if self.disabled {
                        ui.disable();
                    }
                    self.memory_id = ui.make_persistent_id("folder_pane_tree_anchor");
                    if let Some(offset) = self.offset.take() {
                        self.app.folder_pane.cursor_scroll = FolderPaneCursorScroll::Idle;
                        ctx.data_mut(|data| {
                            data.insert_temp(
                                self.memory_id,
                                FolderPaneScrollMemory {
                                    paths: std::sync::Arc::from([]),
                                    offset,
                                    pitch: 1.0,
                                },
                            )
                        });
                    }
                    let pasted = &mut self.pasted;
                    self.navigation = self.app.render_folder_pane_tree_with(
                        ui,
                        || true,
                        |_, _, path| pasted.push(path),
                    );
                });
            });
            let count = output
                .platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .len();
            output.drop_without_applying_deltas();
            count
        }

        fn settle(&mut self) {
            for _ in 0..3 {
                self.frame(vec![]);
            }
        }
        fn memory(&self) -> FolderPaneScrollMemory {
            self.ctx.data(|data| data.get_temp(self.memory_id)).unwrap()
        }
        fn display(&self) -> &FolderPaneLabelDisplay {
            self.app.folder_pane.label_display.as_ref().unwrap()
        }
        fn row(&self, path: &std::path::Path) -> &FolderPaneLabelWidgets {
            self.display()
                .rows
                .iter()
                .find(|row| row.path == path)
                .expect("row drawn this pass")
        }
        fn allocation(&self, path: &std::path::Path) -> egui::Rect {
            // Assert current membership first: temp data can retain older draws.
            self.row(path);
            self.ctx
                .data(|data| data.get_temp(folder_pane_test_row_rect_id(path)))
                .unwrap()
        }
        fn centered(&self, path: &std::path::Path) {
            let rect = self.allocation(path);
            assert!(
                self.display().rect.contains_rect(rect),
                "{rect:?} / {:?}",
                self.display().rect
            );
            assert!(
                (rect.center().y - self.display().rect.center().y).abs() < 2.0,
                "{rect:?} / {:?}",
                self.display().rect
            );
        }
        fn scroll_to(&mut self, index: usize) {
            self.offset = Some(index as f32 * self.memory().pitch + 0.5);
            self.settle();
        }
        fn action(id: egui::Id, action: egui::accesskit::Action) -> egui::Event {
            Self::node_action(id.accesskit_id(), action)
        }
        fn node_action(
            id: egui::accesskit::NodeId,
            action: egui::accesskit::Action,
        ) -> egui::Event {
            egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
                action,
                target_tree: egui::accesskit::TreeId::ROOT,
                target_node: id,
                data: None,
            })
        }
        fn click(&mut self, pos: egui::Pos2, button: egui::PointerButton) {
            self.frame(vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                self.frame(vec![egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }]);
            }
        }
        fn assert_bound(&self, extra: usize) {
            assert!(
                self.display().rows.len()
                    <= (self.display().rect.height() / self.memory().pitch).ceil() as usize
                        + 3
                        + extra
            );
            let logical = self.app.folder_pane.visible_rows();
            let indices: Vec<_> = self
                .display()
                .rows
                .iter()
                .map(|row| {
                    logical
                        .iter()
                        .position(|candidate| candidate.path == row.path)
                        .unwrap()
                })
                .collect();
            assert!(indices.windows(2).all(|pair| pair[0] < pair[1]));
        }
        fn assert_coverage(&self) {
            let display = self.display();
            let drawn: Vec<_> = display
                .rows
                .iter()
                .filter(|row| row.row_rect.is_positive())
                .collect();
            assert!(!drawn.is_empty());
            let spacing = self.ctx.global_style().spacing.item_spacing.y;
            assert!(drawn[0].row_rect.top() <= display.rect.top() + spacing + 0.1);
            assert!(
                drawn.last().unwrap().row_rect.bottom() >= display.rect.bottom() - spacing - 0.1
            );
            assert!(drawn.windows(2).all(|pair| pair[1].row_rect.top() - pair[0].row_rect.bottom() <= spacing + 0.1));
            for row in drawn {
                assert!(
                    (self.allocation(&row.path).height()
                        + self.ctx.global_style().spacing.item_spacing.y
                        - self.memory().pitch)
                        .abs()
                        < 0.1
                );
            }
        }
    }

    #[test]
    fn virtual_tree_new_probe_window_requests_another_render_pass() {
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        let mut test = VirtualTreeTest::new(60);
        for _ in 0..8 {
            test.frame(vec![]);
        }
        let repaint_requests = Arc::new(AtomicUsize::new(0));
        let requests = repaint_requests.clone();
        test.ctx.set_request_repaint_callback(move |request| {
            if request.delay.is_zero() {
                requests.fetch_add(1, Ordering::Relaxed);
            }
        });
        test.app.folder_pane.set_probe_window(Vec::new());
        assert!(test.app.folder_pane.test_probe_paths().is_empty());
        test.frame(vec![]);
        assert!(!test.app.folder_pane.test_probe_paths().is_empty());
        assert!(
            repaint_requests.load(Ordering::Relaxed) > 0,
            "new probes must schedule the next pass that starts their workers"
        );
        assert_eq!(
            test.ctx.miv_requested_repaint_delay(),
            Some(std::time::Duration::ZERO)
        );
    }

    #[test]
    fn virtual_tree_lifecycle_clears_probes_and_rebuilds_the_drawing_window() {
        for transition in ["suspend", "drive", "reload"] {
            let mut test = VirtualTreeTest::new(60);
            test.frame(vec![]);
            assert!(!test.app.folder_pane.test_probe_paths().is_empty());
            match transition {
                "suspend" => test.app.folder_pane.suspend_display(),
                "drive" => test.app.folder_pane.select_drive(test.root.clone()),
                "reload" => test
                    .app
                    .folder_pane
                    .reload_for_active(None, FolderPaneListingOptions::default()),
                _ => unreachable!(),
            }
            assert!(
                test.app.folder_pane.test_probe_window().is_empty(),
                "{transition}"
            );
            assert!(
                test.app.folder_pane.test_probe_paths().is_empty(),
                "{transition}"
            );
            test.app.folder_pane.resume_display();
            test.frame(vec![]);
            assert!(
                !test.app.folder_pane.test_probe_window().is_empty(),
                "{transition}"
            );
        }
    }

    #[test]
    fn virtual_tree_draw_and_accesskit_counts_are_bounded_on_first_pass() {
        let mut counts = vec![];
        for count in [1000, 6000] {
            let mut test = VirtualTreeTest::new(count);
            counts.push(test.frame(vec![]));
            test.assert_bound(0);
            test.assert_coverage();
            assert!(
                test.display().rows.last().unwrap().row_rect.bottom()
                    >= test.display().rect.bottom() - 1.0
            );
            let first = test.memory().paths;
            test.frame(vec![]);
            assert!(std::sync::Arc::ptr_eq(&first, &test.memory().paths));
        }
        assert!(
            counts[1].abs_diff(counts[0]) <= 8,
            "nodes must depend on drawn rows, not logical rows: {counts:?}"
        );
    }

    #[test]
    fn virtual_tree_offscreen_cursor_and_open_active_reveal_logical_position() {
        let mut test = VirtualTreeTest::new(6000);
        test.frame(vec![]);
        let target = test.paths[5000].clone();
        assert!(!test.display().rows.iter().any(|row| row.path == target));
        test.app.folder_pane.set_cursor(target.clone());
        test.settle();
        test.centered(&target);
        // The real open policy resolves active ancestors; seed a synthetic root
        // with the same selected drive so no host-drive scan participates.
        let ancestors: Vec<_> = test
            .root
            .ancestors()
            .map(std::path::Path::to_path_buf)
            .collect();
        for pair in ancestors.windows(2) {
            test.app
                .folder_pane
                .test_seed_listing(&pair[1], vec![pair[0].clone()], true);
        }
        test.app
            .folder_pane
            .sync_to_active(Some(&target), FolderPaneListingOptions::default());
        test.app.folder_pane.set_focus_tree_at_active();
        test.settle();
        test.centered(&target);
    }

    #[test]
    fn virtual_tree_keyboard_walk_crosses_draw_boundary_and_returns_in_logical_order() {
        let mut test = VirtualTreeTest::new(80);
        test.settle();
        let logical: Vec<_> = test
            .app
            .folder_pane
            .visible_rows()
            .into_iter()
            .map(|row| row.path)
            .collect();
        test.app.folder_pane.set_cursor(logical[0].clone());
        for expected in logical.iter().skip(1) {
            test.app
                .folder_pane
                .handle_tree_key(FolderPaneTreeKey::Down);
            test.settle();
            assert!(test.display().rect.contains_rect(test.allocation(expected)));
        }
        for expected in logical.iter().rev().skip(1) {
            test.app.folder_pane.handle_tree_key(FolderPaneTreeKey::Up);
            test.settle();
            assert!(test.display().rect.contains_rect(test.allocation(expected)));
        }
        assert_eq!(
            test.app
                .folder_pane
                .visible_rows()
                .into_iter()
                .map(|row| row.path)
                .collect::<Vec<_>>(),
            logical
        );
    }

    #[test]
    fn virtual_tree_gamepad_up_down_reveal_across_the_visible_boundary() {
        let mut test = VirtualTreeTest::new(6000);
        test.settle();
        let start = test.paths[3000].clone();
        let logical = test.app.folder_pane.visible_rows();
        let index = logical.iter().position(|row| row.path == start).unwrap();
        test.app.folder_pane.set_cursor(start.clone());
        test.settle();
        for (y, expected) in [(-1.0, logical[index + 1].path.clone()), (1.0, start)] {
            let cursor = test
                .app
                .folder_pane
                .visible_rows()
                .into_iter()
                .find(|row| row.is_cursor)
                .unwrap()
                .path;
            test.scroll_to(0);
            assert!(
                test.app
                    .folder_pane
                    .visible_rows()
                    .iter()
                    .any(|row| row.is_cursor && row.path == cursor),
                "scroll must keep the cursor"
            );
            assert!(
                !test.display().rows.iter().any(|row| row.path == expected),
                "the next gamepad target must be outside this pass's draw set"
            );
            test.pad_y = Some(y);
            test.frame(vec![]);
            test.settle();
            assert!(
                test.app
                    .folder_pane
                    .visible_rows()
                    .iter()
                    .any(|row| row.is_cursor && row.path == expected)
            );
            test.centered(&expected);
        }
    }

    #[test]
    fn virtual_tree_collapse_and_reopen_above_viewport_preserve_path_and_fraction() {
        let mut test = VirtualTreeTest::new(6000);
        let branch = test.paths[0].clone();
        let children = (0..200)
            .map(|i| branch.join(format!("child-{i:03}")))
            .collect::<Vec<_>>();
        test.app
            .folder_pane
            .test_seed_listing(&branch, children, true);
        test.settle();
        test.scroll_to(3000);
        let anchor = test
            .display()
            .rows
            .iter()
            .find(|row| row.row_rect.is_positive())
            .unwrap()
            .path
            .clone();
        let before = test.allocation(&anchor).top();
        for expanded in [false, true] {
            test.app.folder_pane.set_branch_expanded(&branch, expanded);
            test.settle();
            assert!((test.allocation(&anchor).top() - before).abs() < 0.1);
            test.assert_bound(0);
        }
    }

    #[test]
    fn virtual_tree_every_row_widget_fits_the_precomputed_height() {
        for configured_fonts in [false, true] {
            let ctx = egui::Context::default();
            crate::egui_focus_policy::install_tab_shortcut_focus_policy(&ctx);
            if configured_fonts {
                crate::ui_fonts::configure_fonts(&ctx);
            }
            for pixels_per_point in [1.0, 1.25, 1.3, 1.5, 2.0] {
                for size in [13.0, 42.0, 72.0] {
                    // Fractional Ui minima must not be rounded to physical pixels.
                    for interact_height in [18.0, 25.65625, 55.203125] {
                        ctx.all_styles_mut(|style| {
                            style.override_font_id = Some(egui::FontId::proportional(size));
                            style.spacing.interact_size.y = interact_height;
                        });
                        let mut input = egui::RawInput::default();
                        input
                            .viewports
                            .get_mut(&egui::ViewportId::ROOT)
                            .unwrap()
                            .native_pixels_per_point = Some(pixels_per_point);
                        ctx.run_ui(input, |ui| {
                            assert_eq!(ui.pixels_per_point(), pixels_per_point);
                            let height = folder_pane_row_height(ui);
                            if size > 24.0 { assert!(height > 24.0); }
                            for (index, (loading, error)) in [
                                (false, None), (true, None), (false, Some("error".to_owned())),
                            ].into_iter().enumerate() {
                                let row = folder_pane::FolderPaneRow {
                                    path: std::path::PathBuf::from(format!("row-{index}")),
                                    depth: index, expanded: index == 0,
                                    has_children_or_unknown: true,
                                    is_active: index == 1, is_cursor: index == 2,
                                    loading, error,
                                };
                                let (arrow, label, rect) = draw_folder_pane_row(ui, &row, true, false, height);
                                assert_eq!(rect.height(), height,
                                    "fonts={configured_fonts} ppp={pixels_per_point} size={size} interact={interact_height}");
                                assert_eq!(label.rect.height(), FOLDER_PANE_ROW_HEIGHT);
                                assert_eq!(arrow.rect.height(), height);
                            }
                        }).drop_without_applying_deltas();
                    }
                }
            }
        }
    }

    #[test]
    fn virtual_tree_height_changes_cover_viewport_and_reveal_with_new_pitch() {
        let mut test = VirtualTreeTest::new(6000);
        test.ctx.all_styles_mut(|style| {
            style.override_font_id = Some(egui::FontId::proportional(42.0));
            style.spacing.interact_size.y = 55.0;
        });
        test.frame(vec![]);
        assert!(test.memory().pitch > 55.0);
        test.assert_coverage();
        let target = test.paths[5000].clone();
        test.app.folder_pane.set_cursor(target.clone());
        test.settle();
        test.centered(&target);
        let mut paths = test.paths.clone();
        paths.insert(0, test.root.join("inserted"));
        test.app
            .folder_pane
            .test_seed_listing(&test.root, paths, true);
        test.app.folder_pane.cursor_scroll = FolderPaneCursorScroll::FollowingRefresh;
        test.ctx.all_styles_mut(|style| {
            style.override_font_id = Some(egui::FontId::proportional(13.0));
            style.spacing.interact_size.y = 18.0;
        });
        test.native_pixels_per_point = 1.5;
        for _ in 0..3 {
            test.frame(vec![]);
            assert_eq!(test.display().rect.height(), test.height);
        }
        assert_eq!(test.ctx.pixels_per_point(), 1.5);
        test.centered(&target);
        test.assert_coverage();
        assert!(test.memory().pitch < 40.0);
        test.scroll_to(6000);
        assert!(
            test.display()
                .rows
                .iter()
                .any(|row| row.path == test.paths[5999])
        );
        for height in [0.0, 1.0, 12.0] {
            test.height = height;
            test.frame(vec![]);
            test.assert_bound(0);
        }
    }

    #[test]
    fn virtual_tree_focus_resolves_extra_rows_from_precomputed_key_index() {
        let mut test = VirtualTreeTest::new(6000);
        test.settle();
        let target = test.paths[7].clone();
        let id = test.row(&target).label;
        test.frame(vec![VirtualTreeTest::action(
            id,
            egui::accesskit::Action::Focus,
        )]);
        test.scroll_to(3000);
        test.frame(vec![]);
        assert_eq!(test.ctx.memory(|memory| memory.focused()), Some(id));
        assert_eq!(test.row(&target).label, id);
        assert!(
            !test.row(&target).row_rect.is_positive(),
            "the focused row must be an off-screen extra, not a visible row"
        );
        test.assert_bound(1);
        let probe_window = test.app.folder_pane.test_probe_window();
        assert!(
            !probe_window.contains(&crate::path_key::normalize_keep_drive(&target)),
            "offscreen focus/accessibility draw must not request a probe"
        );
        let logical = test.app.folder_pane.visible_rows();
        let indices: Vec<_> = probe_window
            .iter()
            .map(|key| {
                logical
                    .iter()
                    .position(|row| crate::path_key::normalize_keep_drive(&row.path) == *key)
                    .unwrap()
            })
            .collect();
        assert!(
            indices.windows(2).all(|pair| pair[1] == pair[0] + 1),
            "probe window preserves the contiguous show_rows range in display order"
        );

        // Structural cost contract: extra-row resolution accepts only keys and
        // the prebuilt index, iterates the requests, and cannot normalize paths
        // or enumerate the logical-row index just because focus stays active.
        let source = include_str!("ui_folder_pane.rs").replace("\r\n", "\n");
        let resolver = source
            .split_once("\nfn folder_pane_extra_row_indices(")
            .unwrap()
            .1
            .split_once("\n}\n")
            .unwrap()
            .0;
        let resolver: String = resolver.chars().filter(|ch| !ch.is_whitespace()).collect();
        assert!(resolver.contains("requested_paths.iter()"));
        assert!(resolver.contains("row_indices.get(key)"));
        assert!(!resolver.contains("normalize_keep_drive"));
        assert!(!resolver.contains("row_indices.iter()"));
        assert!(!resolver.contains("row_indices.keys()"));
        assert!(!resolver.contains("row_indices.values()"));
    }

    #[test]
    fn virtual_tree_delayed_accesskit_actions_and_focus_draw_only_target_extras() {
        for action in [
            egui::accesskit::Action::Click,
            egui::accesskit::Action::ScrollIntoView,
            egui::accesskit::Action::Focus,
        ] {
            let mut test = VirtualTreeTest::new(6000);
            test.settle();
            let target = test.paths[7].clone();
            let id = test.row(&target).label;
            test.scroll_to(3000);
            assert!(!test.display().rows.iter().any(|row| row.path == target));
            test.frame(vec![VirtualTreeTest::action(id, action)]);
            test.row(&target);
            test.assert_bound(1);
            match action {
                egui::accesskit::Action::Click => {
                    assert_eq!(test.navigation, Some(FolderPaneActivation::Open(target)))
                }
                egui::accesskit::Action::ScrollIntoView => {
                    test.settle();
                    test.centered(&target);
                }
                egui::accesskit::Action::Focus => {
                    assert_eq!(test.ctx.memory(|memory| memory.focused()), Some(id));
                    test.settle();
                    test.row(&target);
                    assert_eq!(test.ctx.memory(|memory| memory.focused()), Some(id));
                    test.assert_bound(1);
                    test.frame(vec![egui::Event::Key {
                        key: egui::Key::Space,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }]);
                    assert_eq!(test.navigation, Some(FolderPaneActivation::Open(target)));
                }
                _ => unreachable!(),
            }
        }
    }

    #[test]
    fn virtual_tree_delayed_request_survives_collapse_reopen_and_freshness_reset() {
        let mut test = VirtualTreeTest::new(6000);
        test.settle();
        let target = test.paths[2].clone();
        let id = test.row(&target).label;
        test.app.folder_pane.set_branch_expanded(&test.root, false);
        test.frame(vec![]);
        test.app.folder_pane.set_branch_expanded(&test.root, true);
        test.scroll_to(3000);
        test.app
            .folder_pane
            .invalidate_label_display(GestureReset::DisplayNotFresh);
        test.frame(vec![VirtualTreeTest::action(
            id,
            egui::accesskit::Action::Click,
        )]);
        assert_eq!(
            test.navigation,
            Some(FolderPaneActivation::Open(target.clone()))
        );
        test.app.folder_pane.set_branch_expanded(&test.root, false);
        test.frame(vec![VirtualTreeTest::action(
            id,
            egui::accesskit::Action::Click,
        )]);
        assert!(
            test.navigation.is_none(),
            "a logically removed target must not activate"
        );
        assert!(!test.display().rows.iter().any(|row| row.path == target));
    }

    #[test]
    fn virtual_tree_delayed_request_matches_normalized_path_identity() {
        let mut test = VirtualTreeTest::new(6000);
        test.settle();
        let id = test.row(&test.paths[2]).label;
        test.scroll_to(3000);
        let target = test.root.join("ROW-0002");
        let mut paths = test.paths.clone();
        paths[2] = target.clone();
        test.app
            .folder_pane
            .test_seed_listing(&test.root, paths, true);
        test.frame(vec![VirtualTreeTest::action(
            id,
            egui::accesskit::Action::Click,
        )]);
        assert_eq!(test.navigation, Some(FolderPaneActivation::Open(target)));
        test.assert_bound(1);
    }

    fn virtual_tree_tooltip_index_scenario(historical_layers: usize, long_name: bool) {
        let mut test = VirtualTreeTest::new(6000);
        if long_name {
            test.paths[2] = test.root.join("very-long-elided-name-".repeat(20));
            test.app
                .folder_pane
                .test_seed_listing(&test.root, test.paths.clone(), true);
        }
        if historical_layers > 0 {
            // Seed both pass buffers. WidgetRects::clear retains these layer
            // keys even after their widgets disappear from later passes.
            for _ in 0..2 {
                let ctx = test.ctx.clone();
                let input = test.input(vec![]);
                ctx.run_ui(input, |ui| {
                    for i in 0..historical_layers {
                        let id = egui::Id::unique(("historical_folder_tooltip", i));
                        let mut old = ui.new_child(
                            egui::UiBuilder::new()
                                .scope_id(id)
                                .layer_id(egui::LayerId::new(egui::Order::Tooltip, id)),
                        );
                        old.label("historical tooltip");
                    }
                })
                .drop_without_applying_deltas();
            }
        }
        test.settle();
        assert!(
            test.ctx
                .viewport(|viewport| viewport.prev_pass.widgets.layer_ids().len())
                >= historical_layers
        );
        if historical_layers > 0 {
            let old_layer = egui::LayerId::new(
                egui::Order::Tooltip,
                egui::Id::unique(("historical_folder_tooltip", 0_usize)),
            );
            assert!(
                test.ctx.viewport(|viewport| viewport
                    .prev_pass
                    .widgets
                    .get_layer(old_layer)
                    .next()
                    .is_none()),
                "historical layers must be retained but empty"
            );
        }
        let target = test.paths[2].clone();
        let pos = test.row(&target).label_rect.center();
        test.frame(vec![egui::Event::PointerMoved(pos)]);
        for _ in 0..90 {
            test.frame(vec![]);
        }
        let widgets = test.ctx.viewport(|viewport| {
            viewport
                .prev_pass
                .widgets
                .layers()
                .flat_map(|(layer, widgets)| widgets.iter().map(move |widget| (*layer, widget.id)))
                .collect::<Vec<_>>()
        });
        let index = test
            .ctx
            .data(|data| data.get_temp::<folder_pane::FolderPaneRowIds>(folder_pane_row_ids_id()))
            .unwrap();
        // This fixture has only the hovered row's active tooltip layers.
        // Check every widget on every such layer, not merely a minimum count;
        // this includes automatic elision and any nested tooltip contents.
        let tooltip_ids: Vec<_> = widgets
            .iter()
            .filter_map(|(layer, id)| (layer.order == egui::Order::Tooltip).then_some(*id))
            .collect();
        assert!(!tooltip_ids.is_empty());
        {
            let index = index.0.lock().unwrap();
            for id in tooltip_ids {
                assert!(
                    index
                        .get(&id.accesskit_id())
                        .is_some_and(|path| **path == target),
                    "every current tooltip widget must belong to the hovered row: {id:?}"
                );
            }
        }
        let ids: Vec<_> = {
            let index = index.0.lock().unwrap();
            widgets
                .iter()
                .filter(|(_, id)| {
                    index
                        .get(&id.accesskit_id())
                        .is_some_and(|path| **path == target)
                })
                .copied()
                .collect()
        };
        assert!(
            ids.iter()
                .any(|(layer, _)| layer.order == egui::Order::Tooltip),
            "tooltip's Ui and Label must belong to the row: {ids:?}"
        );
        assert!(
            ids.len() >= 7,
            "row scopes, arrow, outer label, inner Ui/text and tooltip"
        );
        for (_, id) in ids {
            test.scroll_to(3000);
            test.frame(vec![VirtualTreeTest::action(
                id,
                egui::accesskit::Action::ScrollIntoView,
            )]);
            test.row(&target);
            test.assert_bound(1);
        }
    }

    #[test]
    fn virtual_tree_noninteractive_child_ids_and_tooltip_layers_are_indexed() {
        virtual_tree_tooltip_index_scenario(0, false);
    }

    #[test]
    fn virtual_tree_widget_index_ignores_historical_tooltip_layers() {
        virtual_tree_tooltip_index_scenario(1000, true);
        let source = include_str!("ui_folder_pane.rs").replace("\r\n", "\n");
        let registration = source
            .split_once("\nfn register_folder_pane_row_ids(")
            .unwrap()
            .1
            .split_once("/// Pure row drawing")
            .unwrap()
            .0;
        let registration: String = registration
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect();
        assert!(!registration.contains(".layers()"));
        assert!(!registration.contains(".layer_ids()"));
        assert!(registration.contains("tooltips.widget_tooltips"));
        assert!(registration.contains("Tooltip::tooltip_id(owner,ordinal)"));
    }

    #[test]
    fn virtual_tree_duplicate_requests_and_focus_count_as_one_extra_row() {
        let mut test = VirtualTreeTest::new(6000);
        test.settle();
        let target = test.paths[2].clone();
        let (label, arrow) = {
            let row = test.row(&target);
            (row.label, row.arrow)
        };
        test.frame(vec![VirtualTreeTest::action(
            label,
            egui::accesskit::Action::Focus,
        )]);
        test.scroll_to(3000);
        test.frame(vec![
            VirtualTreeTest::action(label, egui::accesskit::Action::Focus),
            VirtualTreeTest::action(arrow, egui::accesskit::Action::Focus),
        ]);
        test.assert_bound(1);
        assert_eq!(
            test.display()
                .rows
                .iter()
                .filter(|row| row.path == target)
                .count(),
            1
        );
    }

    #[test]
    fn virtual_tree_same_pass_expansion_preserves_accesskit_click_and_focused_space() {
        for space in [false, true] {
            let mut test = VirtualTreeTest::new(6000);
            let branch = test.paths[0].clone();
            let target = test.paths[1].clone();
            let children = (0..100)
                .map(|i| branch.join(format!("child-{i:03}")))
                .collect();
            test.app
                .folder_pane
                .test_seed_listing(&branch, children, false);
            test.settle();
            let id = test.row(&target).label;
            if space {
                test.frame(vec![VirtualTreeTest::action(
                    id,
                    egui::accesskit::Action::Focus,
                )]);
            }
            let arrow = test.row(&branch).arrow_rect.center();
            test.frame(vec![
                egui::Event::PointerMoved(arrow),
                pointer_button(arrow, true),
            ]);
            let activation = if space {
                egui::Event::Key {
                    key: egui::Key::Space,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }
            } else {
                VirtualTreeTest::action(id, egui::accesskit::Action::Click)
            };
            test.frame(vec![pointer_button(arrow, false), activation]);
            assert_eq!(
                test.navigation,
                Some(FolderPaneActivation::Open(target.clone()))
            );
            assert!(test.allocation(&target).top() > test.display().rect.bottom());
            test.assert_bound(1);
        }
    }

    #[test]
    fn virtual_tree_same_pass_collapse_drops_logically_removed_accesskit_target() {
        let mut test = VirtualTreeTest::new(6000);
        let branch = test.paths[0].clone();
        let target = branch.join("target");
        test.app
            .folder_pane
            .test_seed_listing(&branch, vec![target.clone()], true);
        test.settle();
        let id = test.row(&target).label;
        let arrow = test.row(&branch).arrow_rect.center();
        test.frame(vec![
            egui::Event::PointerMoved(arrow),
            pointer_button(arrow, true),
        ]);
        test.frame(vec![
            pointer_button(arrow, false),
            VirtualTreeTest::action(id, egui::accesskit::Action::Click),
        ]);
        assert!(test.navigation.is_none());
        assert!(!test.display().rows.iter().any(|row| row.path == target));
    }

    #[test]
    fn virtual_tree_offscreen_space_and_click_keep_logical_row_order() {
        let mut test = VirtualTreeTest::new(6000);
        test.settle();
        let upper = test.paths[2].clone();
        let lower = test.paths[4].clone();
        let upper_id = test.row(&upper).label;
        let lower_id = test.row(&lower).label;
        test.frame(vec![VirtualTreeTest::action(
            upper_id,
            egui::accesskit::Action::Focus,
        )]);
        test.scroll_to(3000);
        test.frame(vec![
            VirtualTreeTest::action(lower_id, egui::accesskit::Action::Click),
            egui::Event::Key {
                key: egui::Key::Space,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        assert_eq!(test.navigation, Some(FolderPaneActivation::Open(lower)));
        test.assert_bound(2);
    }

    #[test]
    fn virtual_tree_scroll_into_view_and_requested_keep_logical_priority() {
        for cursor_above in [false, true] {
            let mut test = VirtualTreeTest::new(6000);
            test.settle();
            let (cursor, access) = if cursor_above {
                (test.paths[6].clone(), test.paths[9].clone())
            } else {
                (test.paths[9].clone(), test.paths[6].clone())
            };
            let access_id = test.row(&access).label;
            test.scroll_to(3000);
            test.app.folder_pane.set_cursor(cursor.clone());
            test.frame(vec![VirtualTreeTest::action(
                access_id,
                egui::accesskit::Action::ScrollIntoView,
            )]);
            test.settle();
            test.centered(if cursor_above { &access } else { &cursor });
        }
    }

    #[test]
    fn virtual_tree_scrolled_pointer_hits_and_drop_geometry_use_drawn_paths() {
        let mut test = VirtualTreeTest::new(6000);
        test.settle();
        test.scroll_to(3000);
        let target = test
            .display()
            .rows
            .iter()
            .find(|row| {
                test.display().rect.contains_rect(row.label_rect) && row.label_rect.height() > 20.0
            })
            .unwrap()
            .path
            .clone();
        let pos = test.row(&target).label_rect.center();
        test.click(pos, egui::PointerButton::Primary);
        assert_eq!(
            test.navigation,
            Some(FolderPaneActivation::Open(target.clone()))
        );
        test.click(pos, egui::PointerButton::Primary);
        assert!(
            test.navigation.is_none(),
            "a double click toggles instead of opening twice"
        );
        assert!(
            test.app
                .folder_pane
                .visible_rows()
                .iter()
                .any(|row| row.path == target && row.expanded)
        );
        let arrow = test.row(&target).arrow_rect.center();
        test.click(arrow, egui::PointerButton::Primary);
        assert!(
            !test
                .app
                .folder_pane
                .visible_rows()
                .iter()
                .find(|row| row.path == target)
                .unwrap()
                .expanded
        );
        let ctx = test.ctx.clone();
        let input = test.input(vec![]);
        ctx.run_ui(input, |ui| {
            crate::test_ui::full_viewport_ui(ui, |ui| {
                test.app.render_folder_pane_tree(ui);
                let geometry = test.app.main_drop_geometry(
                    ui.ctx(),
                    crate::main_drop_target::WindowMetrics {
                        client_size_px: [480, 300],
                        dpi: 96,
                    },
                );
                let expected: Vec<_> = test
                    .display()
                    .rows
                    .iter()
                    .filter(|row| row.row_rect.is_positive())
                    .map(|row| (row.path.clone(), row.row_rect))
                    .collect();
                assert!(!expected.is_empty());
                assert_eq!(
                    geometry
                        .rows
                        .iter()
                        .map(|row| (row.path.clone(), row.rect))
                        .collect::<Vec<_>>(),
                    expected
                );
            });
        })
        .drop_without_applying_deltas();
        let target = test
            .display()
            .rows
            .iter()
            .find(|row| row.label_rect.height() > 20.0)
            .unwrap()
            .path
            .clone();
        let pos = test.row(&target).label_rect.center();
        test.click(pos, egui::PointerButton::Secondary);
        assert_eq!(
            test.ctx
                .data(|data| data.get_temp::<FolderPanePasteMenu>(folder_pane_paste_menu_id()))
                .unwrap()
                .path,
            target
        );
    }

    #[test]
    fn virtual_tree_modal_and_disabled_pane_keep_egui_activation_policy() {
        for modal in [false, true] {
            let mut test = VirtualTreeTest::new(6000);
            test.settle();
            let target = test.paths[2].clone();
            let id = test.row(&target).label;
            test.scroll_to(3000);
            test.modal = modal;
            test.disabled = !modal;
            test.settle();
            test.frame(vec![VirtualTreeTest::action(
                id,
                egui::accesskit::Action::Click,
            )]);
            test.row(&target);
            assert!(test.navigation.is_none());
        }
    }

    #[test]
    fn virtual_tree_paste_menu_outlives_virtualized_source_row() {
        let mut test = VirtualTreeTest::new(6000);
        test.app.current_folder = Some(test.root.clone());
        test.settle();
        let target = test.paths[2].clone();
        let position = test.row(&target).label_rect.center();
        test.click(position, egui::PointerButton::Secondary);
        let original = test
            .ctx
            .data(|data| data.get_temp::<FolderPanePasteMenu>(folder_pane_paste_menu_id()))
            .unwrap();
        assert_eq!(original.path, target);
        test.scroll_to(3000);
        assert!(!test.display().rows.iter().any(|row| row.path == target));
        let menu = test
            .ctx
            .data(|data| data.get_temp::<FolderPanePasteMenu>(folder_pane_paste_menu_id()))
            .unwrap();
        assert_eq!(menu.path, target);
        assert_eq!(menu.position, original.position);
        let (button, enabled) = test
            .ctx
            .data(|data| {
                data.get_temp::<(egui::Rect, bool)>(egui::Id::unique(
                    "folder_pane_test_paste_button",
                ))
            })
            .unwrap();
        assert!(enabled);
        test.click(button.center(), egui::PointerButton::Primary);
        assert_eq!(test.pasted, vec![target]);
    }

    struct WidthTest {
        ctx: egui::Context,
        saved_ratio: f32,
        resizable: bool,
        resize_node: Option<egui::accesskit::NodeId>,
    }

    impl WidthTest {
        fn new(saved_ratio: f32) -> Self {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            Self {
                ctx,
                saved_ratio,
                resizable: true,
                resize_node: None,
            }
        }

        fn frame(&mut self, width: f32, events: Vec<egui::Event>) -> egui::Rect {
            let mut rect = egui::Rect::NOTHING;
            let mut output = self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 800.0),
                    )),
                    events,
                    ..Default::default()
                },
                |root_ui| {
                    let (panel, changed_ratio) =
                        show_folder_pane_panel(root_ui, self.saved_ratio, self.resizable, |ui| {
                            // Exercise another drag target as well as the resize handle.
                            ui.allocate_exact_size(ui.available_size(), egui::Sense::drag());
                        });
                    rect = panel.response.rect;
                    if let Some(ratio) = changed_ratio {
                        self.saved_ratio = ratio;
                    }
                },
            );
            // Target the splitter egui actually exposes, without reproducing its ID rule.
            self.resize_node = output
                .platform_output
                .accesskit_update
                .as_ref()
                .expect("AccessKit tree update")
                .nodes
                .iter()
                .find_map(|(id, node)| (node.role() == egui::Role::Splitter).then_some(*id));
            // No renderer is used by these geometry/input tests.
            output.textures_delta.clear();
            rect
        }

        fn drag(&mut self, width: f32, start: egui::Pos2, end: egui::Pos2) -> egui::Rect {
            self.frame(width, vec![egui::Event::PointerMoved(start)]);
            self.frame(width, vec![pointer_button(start, true)]);
            let moved = self.frame(width, vec![egui::Event::PointerMoved(end)]);
            let held = self.frame(width, vec![]);
            assert!((held.width() - moved.width()).abs() < 1.0);
            self.frame(width, vec![pointer_button(end, false)])
        }

        fn assert_width_survives_idle_and_restart(&mut self, width: f32, expected: f32) {
            let ratio = self.saved_ratio;
            assert!((ratio - expected / width).abs() < 0.0001);
            for _ in 0..3 {
                assert!((self.frame(width, vec![]).width() - expected).abs() < 1.0);
                assert_eq!(self.saved_ratio, ratio);
            }
            let mut restarted = Self::new(ratio);
            for _ in 0..3 {
                assert!((restarted.frame(width, vec![]).width() - expected).abs() < 1.0);
                assert_eq!(restarted.saved_ratio, ratio);
            }
        }
    }

    fn pointer_button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn accesskit_resize_event(
        target_node: egui::accesskit::NodeId,
        action: egui::accesskit::Action,
        data: Option<egui::accesskit::ActionData>,
    ) -> egui::Event {
        egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
            action,
            target_tree: egui::accesskit::TreeId::ROOT,
            target_node,
            data,
        })
    }

    fn assert_accesskit_resize_persists(action: egui::accesskit::Action, fraction: Option<f64>) {
        let mut pane = WidthTest::new(0.25);
        let initial = pane.frame(1920.0, vec![]);
        let step = pane.ctx.global_style().spacing.interact_size.x;
        let expected_width = match action {
            egui::accesskit::Action::Increment => initial.width() + step,
            egui::accesskit::Action::Decrement => initial.width() - step,
            egui::accesskit::Action::SetValue => fraction.unwrap() as f32 * 1920.0,
            _ => unreachable!(),
        };
        let request = accesskit_resize_event(
            pane.resize_node.expect("real panel splitter"),
            action,
            fraction.map(egui::accesskit::ActionData::NumericValue),
        );
        let resized = pane.frame(1920.0, vec![request]);
        assert!((resized.width() - expected_width).abs() < 1.0);
        assert!((pane.saved_ratio - expected_width / 1920.0).abs() < 0.0001);
        let ratio = pane.saved_ratio;
        let grown = pane.frame(2560.0, vec![]);
        assert!((grown.width() - (ratio * 2560.0).min(FOLDER_PANE_MAX_WIDTH)).abs() < 1.0);
        assert_eq!(pane.saved_ratio, ratio);
        let mut restarted = WidthTest::new(ratio);
        assert!((restarted.frame(1920.0, vec![]).width() - resized.width()).abs() < 1.0);
        assert_eq!(restarted.saved_ratio, ratio);
    }

    #[test]
    fn section1472_accesskit_increment_persists_across_restart() {
        assert_accesskit_resize_persists(egui::accesskit::Action::Increment, None);
    }

    #[test]
    fn section1472_accesskit_decrement_persists_across_restart() {
        assert_accesskit_resize_persists(egui::accesskit::Action::Decrement, None);
    }

    #[test]
    fn section1472_accesskit_set_value_persists_across_restart() {
        assert_accesskit_resize_persists(egui::accesskit::Action::SetValue, Some(0.4));
    }

    #[test]
    fn section1044_accesskit_repeated_increment_reaches_width_limit_without_snapback() {
        for (width, max_width) in [(1280.0, 900.0), (640.0, 400.0), (1920.0, 900.0)] {
            let mut pane = WidthTest::new(0.45);
            let initial = pane.frame(width, vec![]);
            let step = pane.ctx.global_style().spacing.interact_size.x;
            let steps = ((max_width - initial.width()) / step).ceil() as usize + 2;
            let mut expected = initial.width();
            for _ in 0..steps {
                let request = accesskit_resize_event(
                    pane.resize_node.expect("real panel splitter"),
                    egui::accesskit::Action::Increment,
                    None,
                );
                expected = (expected + step).min(max_width);
                let resized = pane.frame(width, vec![request]);
                assert!((resized.width() - expected).abs() < 1.0);
                // Insert idle frames between requests: each Increment must
                // continue from the last accepted width, even above ratio 0.45.
                for _ in 0..3 {
                    assert!((pane.frame(width, vec![]).width() - expected).abs() < 1.0);
                }
            }
            assert!((expected - max_width).abs() < 1.0);
            pane.assert_width_survives_idle_and_restart(width, max_width);
        }
    }

    #[test]
    fn section1044_accesskit_set_value_and_decrement_preserve_full_width_range() {
        for (width, target) in [
            (1280.0, 800.0),
            (640.0, 400.0),
            (1920.0, 180.0),
            (1920.0, 900.0),
        ] {
            let mut pane = WidthTest::new(0.25);
            pane.frame(width, vec![]);
            let request = accesskit_resize_event(
                pane.resize_node.expect("real panel splitter"),
                egui::accesskit::Action::SetValue,
                Some(egui::accesskit::ActionData::NumericValue(
                    f64::from(target) / f64::from(width),
                )),
            );
            assert!((pane.frame(width, vec![request]).width() - target).abs() < 1.0);
            pane.assert_width_survives_idle_and_restart(width, target);
            let request = accesskit_resize_event(
                pane.resize_node.expect("real panel splitter"),
                egui::accesskit::Action::Decrement,
                None,
            );
            let step = pane.ctx.global_style().spacing.interact_size.x;
            let expected = (target - step).max(FOLDER_PANE_MIN_WIDTH);
            assert!((pane.frame(width, vec![request]).width() - expected).abs() < 1.0);
            pane.assert_width_survives_idle_and_restart(width, expected);
        }
    }

    #[test]
    fn section1472_accesskit_unapplied_requests_do_not_save_constrained_width() {
        use egui::accesskit::Action;
        let mut pane = WidthTest::new(0.12);
        pane.frame(1280.0, vec![]);
        let target = pane.resize_node.unwrap();
        for requests in [
            vec![accesskit_resize_event(
                egui::accesskit_root_id().accesskit_id(),
                Action::Increment,
                None,
            )],
            vec![accesskit_resize_event(target, Action::SetValue, None)],
            vec![
                accesskit_resize_event(target, Action::Increment, None),
                accesskit_resize_event(target, Action::Decrement, None),
            ],
        ] {
            let rect = pane.frame(1280.0, requests);
            assert!((rect.width() - FOLDER_PANE_MIN_WIDTH).abs() < 1.0);
            assert_eq!(pane.saved_ratio, 0.12);
        }
    }

    #[test]
    fn section1472_accesskit_blocked_resize_does_not_change_width_or_ratio() {
        let mut pane = WidthTest::new(0.12);
        let initial = pane.frame(1280.0, vec![]);
        let target = pane.resize_node.unwrap();
        pane.resizable = false;
        let resized = pane.frame(
            1280.0,
            vec![accesskit_resize_event(
                target,
                egui::accesskit::Action::Increment,
                None,
            )],
        );
        assert_eq!(resized.width(), initial.width());
        assert_eq!(pane.saved_ratio, 0.12);
    }

    #[test]
    fn section1044_section1472_startup_growth_restores_proportional_width_across_restarts() {
        let mut ratio = 0.35;
        let mut widths = Vec::new();
        for _ in 0..5 {
            let mut pane = WidthTest::new(ratio);
            // Unlike the old section1472 expectation, the same Context must
            // follow the saved ratio rather than retain the first pixel width.
            for _ in 0..3 {
                assert!((pane.frame(1280.0, vec![]).width() - 448.0).abs() < 1.0);
            }
            for _ in 0..3 {
                let grown = pane.frame(1920.0, vec![]);
                widths.push(grown.width());
                assert!((grown.width() - 672.0).abs() < 1.0);
                assert_eq!(pane.saved_ratio, 0.35);
            }
            ratio = pane.saved_ratio;
        }
        assert_eq!(ratio, 0.35, "startup widths: {widths:?}");
        assert!(widths.iter().all(|width| (*width - 672.0).abs() < 1.0));
    }

    #[test]
    fn section1044_section1472_same_size_startup_preserves_ratio_and_width() {
        let mut ratio = 0.35;
        for _ in 0..5 {
            let mut pane = WidthTest::new(ratio);
            pane.frame(1920.0, vec![]);
            let rect = pane.frame(1920.0, vec![]);
            assert!((rect.width() - 672.0).abs() < 1.0);
            ratio = pane.saved_ratio;
        }
        assert_eq!(ratio, 0.35);
    }

    #[test]
    fn section1044_section1472_window_and_initial_width_limits_do_not_change_ratio() {
        for (ratio, width, expected) in [
            (0.12, 1280.0, 180.0),
            (0.45, 3840.0, 900.0),
            (0.45, 430.0, 190.0),
        ] {
            let mut pane = WidthTest::new(ratio);
            assert!((pane.frame(width, vec![]).width() - expected).abs() < 1.0);
            pane.frame(1920.0, vec![]);
            assert!((pane.frame(width, vec![]).width() - expected).abs() < 1.0);
            assert_eq!(pane.saved_ratio, ratio);
        }
        let mut pane = WidthTest::new(0.35);
        pane.frame(1920.0, vec![]);
        assert!((pane.frame(1280.0, vec![]).width() - 448.0).abs() < 1.0);
        let shrunk = pane.frame(640.0, vec![]);
        assert!((shrunk.width() - 224.0).abs() < 1.0);
        assert!((pane.frame(1920.0, vec![]).width() - 672.0).abs() < 1.0);
        assert_eq!(pane.saved_ratio, 0.35);
    }

    #[test]
    fn section1044_section1472_handle_drag_preserves_full_width_range_after_release_and_restart() {
        for (width, target, expected_width) in [
            (1280.0, 800.0, 800.0),
            (640.0, 400.0, 400.0),
            (1920.0, 180.0, 180.0),
            (1920.0, 900.0, 900.0),
            (1920.0, 600.0, 600.0),
            (1920.0, 100.0, 180.0),
            (1920.0, 1100.0, 900.0),
            (640.0, 600.0, 400.0),
        ] {
            let mut pane = WidthTest::new(0.25);
            let initial = pane.frame(width, vec![]);
            let start = egui::pos2(initial.right(), initial.center().y);
            let end = egui::pos2(target, start.y);
            let resized = pane.drag(width, start, end);
            assert!(
                (resized.width() - expected_width).abs() < 1.0,
                "{resized:?}"
            );
            // r1: accepted pointer widths must survive release, including
            // ratios outside the former 0.12..=0.45 persistence limits.
            pane.assert_width_survives_idle_and_restart(width, expected_width);
        }
    }

    #[test]
    fn section1044_section1472_handle_release_then_window_growth_uses_new_ratio() {
        let mut pane = WidthTest::new(0.25);
        let initial = pane.frame(1920.0, vec![]);
        let start = egui::pos2(initial.right(), initial.center().y);
        pane.frame(1920.0, vec![egui::Event::PointerMoved(start)]);
        pane.frame(1920.0, vec![pointer_button(start, true)]);
        pane.frame(
            1920.0,
            vec![egui::Event::PointerMoved(egui::pos2(550.0, start.y))],
        );
        let end = egui::pos2(630.0, start.y);
        let released = pane.frame(
            1920.0,
            vec![egui::Event::PointerMoved(end), pointer_button(end, false)],
        );
        assert!((released.width() - 630.0).abs() < 1.0);
        assert!((pane.saved_ratio - 630.0 / 1920.0).abs() < 0.0001);
        assert!((pane.frame(1920.0, vec![]).width() - 630.0).abs() < 1.0);
        // section1044 changes the old same-session pixel-width retention:
        // resizing the window now follows the ratio just chosen by the user.
        assert!((pane.frame(2560.0, vec![]).width() - 840.0).abs() < 1.0);
        assert!((pane.saved_ratio - 630.0 / 1920.0).abs() < 0.0001);
    }

    #[test]
    fn section1044_small_handle_adjustment_preserves_exact_ratio_after_release() {
        let mut pane = WidthTest::new(0.25);
        let initial = pane.frame(2560.0, vec![]);
        let start = egui::pos2(initial.right(), initial.center().y);
        pane.frame(2560.0, vec![egui::Event::PointerMoved(start)]);
        pane.frame(2560.0, vec![pointer_button(start, true)]);
        // Cross the drag threshold before returning to a one-point adjustment.
        pane.frame(
            2560.0,
            vec![egui::Event::PointerMoved(start + egui::vec2(20.0, 0.0))],
        );
        pane.frame(2560.0, vec![egui::Event::PointerMoved(start)]);
        assert_eq!(pane.saved_ratio, 0.25);
        let end = start + egui::vec2(1.0, 0.0);
        let released = pane.frame(
            2560.0,
            vec![egui::Event::PointerMoved(end), pointer_button(end, false)],
        );
        assert!((released.width() - 641.0).abs() < 1.0);
        assert_eq!(pane.saved_ratio, released.width() / 2560.0);
        pane.assert_width_survives_idle_and_restart(2560.0, 641.0);
    }

    #[test]
    fn section1044_window_resize_during_handle_drag_keeps_pointer_geometry() {
        for (window_width, dragged_width, released_width) in [
            (2560.0, 550.0, 580.0),
            (1280.0, 550.0, 560.0),
            (640.0, 400.0, 400.0),
        ] {
            let mut pane = WidthTest::new(0.25);
            let initial = pane.frame(1920.0, vec![]);
            let start = egui::pos2(initial.right(), initial.center().y);
            pane.frame(1920.0, vec![egui::Event::PointerMoved(start)]);
            pane.frame(1920.0, vec![pointer_button(start, true)]);
            let pointer = egui::pos2(550.0, start.y);
            let moved = pane.frame(1920.0, vec![egui::Event::PointerMoved(pointer)]);
            assert!((moved.width() - 550.0).abs() < 1.0);
            assert!((pane.saved_ratio - 550.0 / 1920.0).abs() < 0.0001);
            for _ in 0..3 {
                let held = pane.frame(window_width, vec![]);
                assert!((held.width() - dragged_width).abs() < 1.0);
                let ratio = dragged_width / window_width;
                assert!((pane.saved_ratio - ratio).abs() < 0.0001);
            }
            let end = egui::pos2(released_width, start.y);
            let released = pane.frame(
                window_width,
                vec![egui::Event::PointerMoved(end), pointer_button(end, false)],
            );
            assert!((released.width() - released_width).abs() < 1.0);
            let ratio = released_width / window_width;
            assert!((pane.saved_ratio - ratio).abs() < 0.0001);
            pane.assert_width_survives_idle_and_restart(window_width, released_width);
            let expected = (ratio * 1920.0).clamp(FOLDER_PANE_MIN_WIDTH, FOLDER_PANE_MAX_WIDTH);
            assert!((pane.frame(1920.0, vec![]).width() - expected).abs() < 1.0);
        }
    }

    #[test]
    fn section1044_blocked_handle_drag_preserves_ratio_while_window_resizes() {
        let mut pane = WidthTest::new(0.35);
        let initial = pane.frame(1280.0, vec![]);
        pane.resizable = false;
        pane.frame(1280.0, vec![]);
        let start = egui::pos2(initial.right(), initial.center().y);
        pane.drag(1280.0, start, start + egui::vec2(100.0, 0.0));
        assert_eq!(pane.saved_ratio, 0.35);
        assert!((pane.frame(1920.0, vec![]).width() - 672.0).abs() < 1.0);
        assert_eq!(pane.saved_ratio, 0.35);
        pane.resizable = true;
        assert!((pane.frame(1280.0, vec![]).width() - 448.0).abs() < 1.0);
        assert_eq!(pane.saved_ratio, 0.35);
    }

    #[test]
    fn section1472_body_drag_does_not_save_constrained_width() {
        let mut pane = WidthTest::new(0.12);
        let initial = pane.frame(1280.0, vec![]);
        let start = initial.center();
        let end = start + egui::vec2(40.0, 0.0);
        pane.drag(1280.0, start, end);
        assert_eq!(pane.saved_ratio, 0.12);
    }

    #[test]
    fn section1451_current_location_and_focused_cursor_backgrounds() {
        use FolderPaneRowBackground::*;
        for (active, cursor, focus, expected) in [
            (false, false, false, None),
            (false, false, true, None),
            (false, true, false, None),
            (false, true, true, FocusedCursor),
            (true, false, false, ActiveLocation),
            (true, false, true, ActiveLocation),
            (true, true, false, ActiveLocation),
            (true, true, true, FocusedCursor),
        ] {
            assert_eq!(folder_pane_row_background(active, cursor, focus), expected);
        }
    }

    #[test]
    fn sort_control_and_reload_fit_the_minimum_folder_pane_width() {
        use std::sync::{Arc, Mutex};

        let extents = Arc::new(Mutex::new(Vec::new()));
        let captured = Arc::clone(&extents);
        let mut fonts_ready = false;
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(480.0, 240.0))
            .build_ui(move |root_ui| {
                crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                    let ctx = &root_ui.ctx().clone();
                    if !fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    let panel = egui::Panel::left("folder_tree_pane_sort_min_width_test")
                        .resizable(false)
                        .exact_size(FOLDER_PANE_MIN_WIDTH)
                        .show(root_ui, |ui| {
                            ui.horizontal(|ui| {
                                let drive =
                                    egui::ComboBox::from_id_salt("folder_pane_drive_combo_test")
                                        .width(54.0)
                                        .selected_text("C:")
                                        .show_ui(ui, |_| {});
                                crate::ui_helpers::set_accessibility_label(
                                    &drive.response,
                                    "Drive",
                                );
                                let selected = folder_tree_sort_combo(
                                    ui,
                                    crate::settings::FolderTreeSortOrder::NameAsc,
                                );
                                assert_eq!(selected, crate::settings::FolderTreeSortOrder::NameAsc);
                                ui.small_button("↻")
                            })
                            .inner
                            .rect
                        });
                    captured
                        .lock()
                        .unwrap()
                        .push((panel.response.rect, panel.inner));
                });
            });

        harness.run_steps(3);
        let extents = extents.lock().unwrap();
        assert!(!extents.is_empty());
        for (panel, header) in extents.iter() {
            assert!(
                header.right() <= panel.right() + 0.1,
                "minimum pane header overflowed: panel={panel:?}, header={header:?}"
            );
        }
        harness.snapshot("folder_tree_sort_header_min_width");
    }

    #[test]
    fn loading_row_does_not_grow_folder_pane_across_frames() {
        use std::sync::{Arc, Mutex};
        let widths = Arc::new(Mutex::new(Vec::new()));
        let captured = Arc::clone(&widths);
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(800.0, 480.0))
            .build_ui(move |root_ui| {
                captured
                    .lock()
                    .unwrap()
                    .push(draw_loading_width_test_panel(root_ui));
            });
        harness.run_steps(8);
        assert_loading_width_stable(&widths.lock().unwrap());
    }

    fn assert_loading_width_stable(widths: &[f32]) {
        assert!(widths.len() >= 8);
        let first = widths[0];
        assert!(widths.iter().all(|width| (*width - first).abs() <= 0.1));
    }

    fn draw_loading_width_test_panel(root_ui: &mut egui::Ui) -> f32 {
        {
            egui::Panel::left("folder_tree_pane_loading_width_test")
                .resizable(true)
                .default_size(240.0)
                .size_range(FOLDER_PANE_MIN_WIDTH..=FOLDER_PANE_MAX_WIDTH)
                .show(root_ui, |ui| {
                    ui.label("Folder");
                    ui.separator();
                    show_bounded_folder_pane_body(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .scroll_source(egui::scroll_area::ScrollSource {
                                drag: egui::scroll_area::DragScroll::Always,
                                ..Default::default()
                            })
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.set_height(FOLDER_PANE_ROW_HEIGHT);
                                    ui.spacing_mut().item_spacing.x = 2.0;
                                    ui.add_space(FOLDER_PANE_ARROW_WIDTH);
                                    let trailing_width = folder_pane_trailing_width(ui, true);
                                    let label_width =
                                        (ui.available_width() - trailing_width).max(16.0);
                                    ui.allocate_exact_size(
                                        egui::vec2(label_width, FOLDER_PANE_ROW_HEIGHT),
                                        egui::Sense::hover(),
                                    );
                                    ui.spinner();
                                });
                            });
                    });
                })
        }
        .response
        .rect
        .width()
    }

    #[test]
    fn folder_pane_hover_gates_only_pointer_inside_visible_pane() {
        let pane_rect = egui::Rect::from_min_max(egui::pos2(0.0, 40.0), egui::pos2(240.0, 720.0));

        assert!(folder_pane_hover_blocks_grid_scroll(
            true,
            Some(pane_rect),
            Some(egui::pos2(120.0, 200.0)),
        ));
        assert!(!folder_pane_hover_blocks_grid_scroll(
            true,
            Some(pane_rect),
            Some(egui::pos2(600.0, 200.0)),
        ));
        assert!(!folder_pane_hover_blocks_grid_scroll(
            false,
            Some(pane_rect),
            Some(egui::pos2(120.0, 200.0)),
        ));
        assert!(!folder_pane_hover_blocks_grid_scroll(
            true,
            Some(pane_rect),
            None,
        ));
    }
}
