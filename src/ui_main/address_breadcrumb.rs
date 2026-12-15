//! Main address-bar breadcrumbs. Filesystem work belongs exclusively to the
//! short-lived listing workers; drawing and cleanup never wait for them.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Instant;

use egui::emath::GuiRounding as _;
use egui::{Key, PointerButton, Response, Ui};

use crate::folder_tree::FolderTreeOptions;

pub(crate) struct AddressBreadcrumbEdit {
    pub entry_address: String,
    pub entry_folder: Option<PathBuf>,
    pub entry_items_generation: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BreadcrumbSegment {
    pub path: PathBuf,
    pub name: String,
    pub has_submenu: bool,
}

/// Components retain the platform's prefix spelling, including UNC and
/// verbatim prefixes. RootDir is folded into the prefix's navigation target.
pub(crate) fn segments(path: &Path, last_is_real_folder: bool) -> Vec<BreadcrumbSegment> {
    let mut result: Vec<BreadcrumbSegment> = Vec::new();
    let mut target = PathBuf::new();
    for component in path.components() {
        target.push(component.as_os_str());
        if component == Component::RootDir && !result.is_empty() {
            result.last_mut().unwrap().path = target.clone();
            continue;
        }
        result.push(BreadcrumbSegment {
            path: target.clone(),
            name: component.as_os_str().to_string_lossy().into_owned(),
            has_submenu: true,
        });
    }
    if let Some(last) = result.last_mut() {
        last.has_submenu = last_is_real_folder;
    }
    result
}

const INPUT_MIN_WIDTH: f32 = 48.0;
const CURRENT_MIN_WIDTH: f32 = 32.0;
const MENU_MAX_WIDTH: f32 = 420.0;
pub(crate) const ARROW_CELL_WIDTH: f32 = 14.0;
const CELL_PADDING_X: f32 = 4.0;
const MENU_MARKER_WIDTH: f32 = 12.0;
const MENU_PADDING_Y: f32 = 1.0;

fn text_cell_width(ui: &Ui, text: &str) -> f32 {
    let width = egui::WidgetText::from(text)
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Body,
        )
        .size()
        .x
        + CELL_PADDING_X * 2.0;
    let grid = egui::emath::GUI_ROUNDING;
    (width / grid).ceil() * grid
}

/// Match the toolbar's ordinary button height, including its actual text and padding.
pub(crate) fn strip_height(ui: &Ui) -> f32 {
    let padding: egui::Margin = ui.spacing().button_padding.into();
    let text = egui::WidgetText::from("").into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Body,
    );
    let height = ui
        .spacing()
        .interact_size
        .y
        .max(text.size().y + padding.sum().y);
    let grid = egui::emath::GUI_ROUNDING;
    (height / grid).ceil() * grid
}

fn triangle_rect(ui: &Ui, center: egui::Pos2, down: bool) -> egui::Rect {
    let text = egui::WidgetText::from("").into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Body,
    );
    let ppp = ui.pixels_per_point();
    let length = (text.size().y * 0.4).min(ARROW_CELL_WIDTH - CELL_PADDING_X);
    let length_px = (length * ppp).round().max(1.0);
    let depth_px = (length_px * 0.75).round().max(1.0);
    let size = if down {
        egui::vec2(length_px, depth_px)
    } else {
        egui::vec2(depth_px, length_px)
    } / ppp;
    let min = (center - size * 0.5).round_to_pixels(ppp);
    egui::Rect::from_min_size(min, size)
}

pub(crate) fn paint_triangle(ui: &Ui, center: egui::Pos2, down: bool, color: egui::Color32) {
    // All strip/menu indicators share this text-relative, device-pixel-aligned box.
    let rect = triangle_rect(ui, center, down);
    let points = if down {
        vec![rect.left_top(), rect.right_top(), rect.center_bottom()]
    } else {
        vec![rect.left_top(), rect.left_bottom(), rect.right_center()]
    };
    ui.painter().add(egui::Shape::convex_polygon(
        points,
        color,
        egui::Stroke::NONE,
    ));
}

pub(crate) fn cell_text_color(ui: &Ui, response: &Response, open: bool) -> egui::Color32 {
    if !response.enabled() {
        ui.visuals().weak_text_color()
    } else if response.is_pointer_button_down_on() {
        ui.visuals().widgets.active.text_color()
    } else if open || response.hovered() || response.has_focus() {
        ui.visuals().widgets.hovered.text_color()
    } else {
        ui.visuals().text_color()
    }
}

/// Shared interaction colors; callers decide whether keyboard focus highlights them.
pub(crate) fn interaction_fill(
    ui: &Ui,
    response: &Response,
    highlighted: bool,
) -> Option<egui::Color32> {
    if !response.enabled() {
        None
    } else if response.is_pointer_button_down_on() {
        Some(ui.visuals().widgets.active.weak_bg_fill)
    } else if highlighted || response.hovered() {
        Some(ui.visuals().widgets.hovered.weak_bg_fill)
    } else {
        None
    }
}

/// Cells share a background and square edges; only 1-physical-pixel rules divide them.
pub(crate) fn paint_strip_cell(
    ui: &Ui,
    response: &Response,
    open: bool,
    right_edge: bool,
    joined_left: bool,
) {
    let rect = response.rect;
    let fill = interaction_fill(ui, response, open || response.has_focus())
        .unwrap_or_else(|| ui.visuals().text_edit_bg_color());
    ui.painter().rect_filled(rect, 0.0, fill);
    let pixel = 1.0 / ui.pixels_per_point();
    let line = rect
        .round_to_pixels(ui.pixels_per_point())
        .shrink(pixel * 0.5);
    let stroke = egui::Stroke::new(pixel, ui.visuals().widgets.noninteractive.bg_stroke.color);
    for points in [
        [line.left_top(), line.right_top()],
        [line.left_bottom(), line.right_bottom()],
    ] {
        ui.painter().line_segment(points, stroke);
    }
    if !joined_left {
        ui.painter()
            .line_segment([line.left_top(), line.left_bottom()], stroke);
    }
    if right_edge {
        ui.painter()
            .line_segment([line.right_top(), line.right_bottom()], stroke);
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.shrink(pixel),
            0.0,
            egui::Stroke::new(pixel, ui.visuals().selection.stroke.color),
            egui::StrokeKind::Inside,
        );
    }
}

fn strip_cell(ui: &mut Ui, width: f32, label: &str) -> Response {
    let (_, response) =
        ui.allocate_exact_size(egui::vec2(width, strip_height(ui)), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
    response
}

fn centered_text_origin(ui: &Ui, galley: &egui::Galley, left: f32, center_y: f32) -> egui::Pos2 {
    // The line box includes descent/leading and font tweaks. Center the painted
    // glyph bounds instead, so text and geometric indicators share a visual axis.
    let bounds = if galley.mesh_bounds.is_positive() {
        galley.mesh_bounds
    } else {
        galley.rect
    };
    egui::pos2(left, center_y - bounds.center().y).round_to_pixels(ui.pixels_per_point())
}

fn paint_cell_text(ui: &Ui, response: &Response, text: &str) {
    let color = cell_text_color(ui, response, false);
    let rect = response.rect.shrink2(egui::vec2(CELL_PADDING_X, 0.0));
    let galley = egui::WidgetText::from(text).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        rect.width().max(0.0),
        egui::TextStyle::Body,
    );
    ui.painter()
        .with_clip_rect(rect.intersect(ui.clip_rect()))
        .galley_with_override_text_color(
            centered_text_origin(ui, &galley, rect.left(), rect.center().y),
            galley,
            color,
        );
}

/// Exact-height candidate and ancestor rows; history uses the same height with a Button.
pub(crate) fn menu_row(
    ui: &mut Ui,
    text: egui::WidgetText,
    selection: Option<bool>,
    submenu: bool,
    height: f32,
) -> Response {
    let label = text.text().to_owned();
    let size = egui::vec2(ui.available_width(), height);
    let (id, rect) = ui.allocate_space(size);
    // show_rows lays out overscan too. Only a row with a visible portion may
    // register keyboard focus interest (including the first Down into a menu).
    let sense = if rect.intersect(ui.clip_rect()).is_positive() {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let mut response = ui.interact(rect, id, sense);
    response.set_intrinsic_size(size);
    if !sense.is_focusable() && response.has_focus() {
        response.surrender_focus();
    }
    response.widget_info(|| match selection {
        Some(selected) => {
            egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, &label)
        }
        None => egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &label),
    });
    let selected = selection == Some(true);
    if response.hovered() || response.has_focus() || response.is_pointer_button_down_on() {
        let visuals = ui.style().interact(&response);
        ui.painter()
            .rect_filled(response.rect, 0.0, visuals.weak_bg_fill);
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            response.rect,
            0.0,
            ui.visuals().selection.stroke,
            egui::StrokeKind::Inside,
        );
    }
    let color = if selected && !response.hovered() && !response.has_focus() {
        ui.visuals().strong_text_color()
    } else {
        cell_text_color(ui, &response, false)
    };
    let rect = response.rect;
    let text_rect = egui::Rect::from_min_max(
        egui::pos2(rect.left() + MENU_MARKER_WIDTH + CELL_PADDING_X, rect.top()),
        egui::pos2(
            (rect.right() - ARROW_CELL_WIDTH - CELL_PADDING_X)
                .max(rect.left() + MENU_MARKER_WIDTH + CELL_PADDING_X),
            rect.bottom(),
        ),
    );
    let galley = text.into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        text_rect.width(),
        egui::TextStyle::Body,
    );
    ui.painter()
        .with_clip_rect(rect.intersect(ui.clip_rect()))
        .galley_with_override_text_color(
            centered_text_origin(ui, &galley, text_rect.left(), rect.center().y),
            galley,
            color,
        );
    if selected {
        paint_triangle(
            ui,
            egui::pos2(rect.left() + MENU_MARKER_WIDTH * 0.5, rect.center().y),
            false,
            color,
        );
    }
    if submenu {
        paint_triangle(
            ui,
            egui::pos2(rect.right() - ARROW_CELL_WIDTH * 0.5, rect.center().y),
            false,
            color,
        );
    }
    response
}

/// Minimum for the outer folder-tail layout, excluding its history suffix.
pub(crate) fn minimum_width(ui: &Ui, last_is_real_folder: bool) -> f32 {
    ARROW_CELL_WIDTH
        + text_cell_width(ui, "…")
        + CURRENT_MIN_WIDTH
        + if last_is_real_folder {
            ARROW_CELL_WIDTH
        } else {
            0.0
        }
        + INPUT_MIN_WIDTH
}

#[derive(Debug)]
struct WidthLayout {
    first_visible: usize,
    current_width: f32,
    input_width: f32,
}

fn fit_widths(widths: &[f32], arrows: &[f32], width: f32, gap: f32, overflow: f32) -> WidthLayout {
    assert!(!widths.is_empty());
    let last = widths.len() - 1;
    let budget = (width - INPUT_MIN_WIDTH - gap).max(0.0);
    let full: f32 = widths
        .iter()
        .zip(arrows)
        .map(|(name, arrow)| name + arrow)
        .sum::<f32>()
        + gap * last as f32;
    if full <= budget {
        return WidthLayout {
            first_visible: 0,
            current_width: widths[last],
            input_width: width - full - gap,
        };
    }
    // Reserve overflow before choosing the visible suffix: hiding another
    // ancestor must never push the current location or input out of the bar.
    let overflow_width = if last > 0 { overflow + gap } else { 0.0 };
    let current_width = widths[last].min((budget - overflow_width - arrows[last]).max(0.0));
    let mut used = current_width + arrows[last];
    let mut first_visible = last;
    while first_visible > 0 {
        let previous = first_visible - 1;
        let reserve = if previous > 0 { overflow + gap } else { 0.0 };
        let candidate = used + gap + widths[previous] + arrows[previous];
        if candidate + reserve > budget {
            break;
        }
        used = candidate;
        first_visible = previous;
    }
    let hidden_width = if first_visible > 0 {
        overflow + gap
    } else {
        0.0
    };
    WidthLayout {
        first_visible,
        current_width,
        input_width: (width - used - hidden_width - gap).max(0.0),
    }
}

#[derive(Clone, Debug)]
struct BreadcrumbEntry {
    path: PathBuf,
    name: String,
    has_submenu: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum BreadcrumbListingKey {
    Dir(PathBuf),
    Drives,
}

impl BreadcrumbListingKey {
    #[cfg(test)]
    fn test_id(&self, label: &str) -> egui::Id {
        match self {
            Self::Dir(path) => egui::Id::unique((label, path)),
            Self::Drives => egui::Id::unique((label, "drives")),
        }
    }
}

fn drive_entries(roots: Vec<PathBuf>) -> Vec<BreadcrumbEntry> {
    roots
        .into_iter()
        .map(|path| BreadcrumbEntry {
            name: segments(&path, true)[0].name.clone(),
            path,
            has_submenu: true,
        })
        .collect()
}

struct ReadyListing {
    entries: Vec<BreadcrumbEntry>,
    scroll: MenuScrollState,
}

#[derive(Clone, Default)]
struct MenuScrollState {
    /// Set only at adoption or an offscreen keyboard step, never on repaint.
    scroll_offset: Option<f32>,
    pending_focus_row: Option<usize>,
}

/// The overflow owns only UI state, for exactly its actual popup lifetime.
#[derive(Clone)]
struct OverflowMenuState {
    popup_id: egui::Id,
    scroll: MenuScrollState,
}

enum BreadcrumbListingState {
    Pending {
        cancel: Arc<AtomicBool>,
        rx: mpsc::Receiver<Result<Vec<BreadcrumbEntry>, String>>,
    },
    Ready(ReadyListing),
    Failed(String),
}

struct BreadcrumbListing {
    seen_frame: u64,
    state: BreadcrumbListingState,
}

impl Drop for BreadcrumbListing {
    fn drop(&mut self) {
        if let BreadcrumbListingState::Pending { cancel, .. } = &self.state {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

/// Lifetime is one chain of open menus. Settings are captured once, and stale
/// submenus are canceled at the ROOT pass boundary, including fullscreen/modal.
pub(crate) struct BreadcrumbListings {
    options: FolderTreeOptions,
    show_hidden_files: bool,
    by_dir: HashMap<BreadcrumbListingKey, BreadcrumbListing>,
    available_drives: fn() -> Vec<PathBuf>,
}

impl BreadcrumbListings {
    fn new(options: &FolderTreeOptions, show_hidden_files: bool) -> Self {
        Self {
            options: options.clone(),
            show_hidden_files,
            by_dir: HashMap::new(),
            available_drives: crate::known_folders::available_drives,
        }
    }

    fn request(&mut self, ctx: &egui::Context, key: &BreadcrumbListingKey, depth: usize) {
        if self.by_dir.contains_key(key) {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let options = self.options.clone();
        let show_hidden = self.show_hidden_files;
        let worker_key = key.clone();
        let available_drives = self.available_drives;
        let ctx = ctx.clone();
        let spawn = std::thread::Builder::new()
            .name("breadcrumb-scan".into())
            .spawn(move || {
                let started = Instant::now();
                let result = match &worker_key {
                    BreadcrumbListingKey::Drives => Ok(drive_entries(available_drives())),
                    BreadcrumbListingKey::Dir(worker_path) => {
                        crate::folder_tree::sorted_nav_candidates_listing(
                            &worker_path,
                            options,
                            show_hidden,
                            Some(&worker_cancel),
                        )
                        .map(|entries| {
                            entries
                                .into_iter()
                                .map(|(path, has_submenu)| {
                                    let name = path
                                        .file_name()
                                        .unwrap_or(path.as_os_str())
                                        .to_string_lossy()
                                        .into_owned();
                                    BreadcrumbEntry {
                                        path,
                                        name,
                                        has_submenu,
                                    }
                                })
                                .collect::<Vec<_>>()
                        })
                        .map_err(|error| error.to_string())
                    }
                };
                let (label, kind) = match &worker_key {
                    BreadcrumbListingKey::Dir(path) => (path.to_string_lossy(), "dir"),
                    BreadcrumbListingKey::Drives => ("drives".into(), "drives"),
                };
                if let Err(error) = &result
                    && !worker_cancel.load(Ordering::Relaxed)
                {
                    crate::logger::log(format!("nav/breadcrumb_list: {}: {error}", label));
                }
                if crate::perf::is_enabled() {
                    crate::perf::event(
                        "nav",
                        "breadcrumb_list",
                        Some(&label),
                        0,
                        &[
                            ("count", result.as_ref().map_or(0, Vec::len).into()),
                            ("ms", (started.elapsed().as_secs_f64() * 1000.0).into()),
                            ("ok", result.is_ok().into()),
                            ("cancelled", worker_cancel.load(Ordering::Relaxed).into()),
                            ("depth", depth.into()),
                            ("kind", kind.into()),
                        ],
                    );
                }
                if !worker_cancel.load(Ordering::Relaxed) {
                    let _ = tx.send(result);
                    ctx.request_repaint_of(egui::ViewportId::ROOT);
                }
            });
        let state = match spawn {
            Ok(_) => BreadcrumbListingState::Pending { cancel, rx },
            Err(error) => {
                crate::logger::log(format!("nav/breadcrumb_list: worker start: {error}"));
                BreadcrumbListingState::Failed(error.to_string())
            }
        };
        self.by_dir.insert(
            key.clone(),
            BreadcrumbListing {
                seen_frame: 0,
                state,
            },
        );
    }
}

/// Must be called at the common ROOT tail, even when the address bar is absent.
pub(crate) fn cleanup(listings: &mut Option<BreadcrumbListings>, pass: u64) {
    if let Some(active) = listings {
        active
            .by_dir
            .retain(|_, listing| listing.seen_frame == pass);
        if active.by_dir.is_empty() {
            *listings = None;
        }
    }
}

fn record_open(path: &Path, source: &str) {
    if crate::perf::is_enabled() {
        crate::perf::event(
            "nav",
            "breadcrumb_open",
            Some(&path.to_string_lossy()),
            0,
            &[("source", source.into())],
        );
    }
}

pub(crate) fn menu_config(ui: &Ui) -> egui::containers::menu::MenuConfig {
    let visuals = crate::os_theme::popup_visuals_for_ui(ui);
    egui::containers::menu::MenuConfig::new().style(move |style: &mut egui::Style| {
        style.visuals = visuals.clone();
        egui::containers::menu::menu_style(style);
        style.spacing.item_spacing.y = 0.0;
        style.spacing.button_padding.y = MENU_PADDING_Y;
        style.spacing.interact_size.y = 0.0;
    })
}

fn children_popup_id(path: &Path) -> egui::Id {
    egui::Id::unique(("address_breadcrumb_children_popup", path))
}

fn overflow_popup_id() -> egui::Id {
    egui::Id::unique("address_breadcrumb_overflow_popup")
}

fn drives_popup_id() -> egui::Id {
    egui::Id::unique("address_breadcrumb_drives_popup")
}

/// The retained ID is the top-level menu ID even while SubMenu::open(bool)
/// draws descendants. Existing listing requests identify its physical owner;
/// no popup registry or extra stored ownership flag is needed.
pub(crate) fn owns_root_popup(ctx: &egui::Context, listings: Option<&BreadcrumbListings>) -> bool {
    if ctx.viewport_id() != egui::ViewportId::ROOT {
        return false;
    }
    let Some(id) = egui::Popup::current_open_id_for(ctx, egui::ViewportId::ROOT) else {
        return false;
    };
    id == overflow_popup_id()
        || id == drives_popup_id()
        || id
            == crate::ui_history_field::breadcrumb_popup_id(egui::Id::unique(
                "folder_address_input",
            ))
        || listings.is_some_and(|listings| {
            listings.by_dir.keys().any(|key| match key {
                BreadcrumbListingKey::Dir(path) => id == children_popup_id(path),
                BreadcrumbListingKey::Drives => false,
            })
        })
}

fn menu_popup<R>(
    ui: &Ui,
    response: &Response,
    id: egui::Id,
    contents: impl FnOnce(&mut Ui, MenuSize) -> R,
) -> Option<egui::InnerResponse<R>> {
    let config = menu_config(ui);
    show_owned_menu(
        egui::Popup::menu(response)
            .id(id)
            .close_behavior(config.close_behavior)
            .style(config.style),
        |ui| {
            // Popup::menu has zero gap; use its button anchor before Area constrain.
            let size = MenuSize {
                width: menu_width(ui),
                max_height: menu_height_below_anchor(ui, response.interact_rect.bottom()),
            };
            contents(ui, size)
        },
    )
}

/// Used only by Section 1.999's main breadcrumb/overflow/history menus.
/// Popup::show applies its open command before entering this closure, and
/// handles closing afterwards. Claim here even for open+Esc or pick+key: the
/// rest of this pass belongs to the menu; the next pass samples retained IDs.
pub(crate) fn show_owned_menu<R>(
    popup: egui::Popup<'_>,
    contents: impl FnOnce(&mut Ui) -> R,
) -> Option<egui::InnerResponse<R>> {
    popup
        .align(egui::RectAlign::BOTTOM_START)
        .align_alternatives(&[egui::RectAlign::BOTTOM_END])
        .show(|ui| {
            crate::keyboard_input::claim_main_popup_for_pass(ui.ctx());
            layout_menu_contents(ui, contents)
        })
}

fn layout_menu_contents<R>(ui: &mut Ui, contents: impl FnOnce(&mut Ui) -> R) -> R {
    let allocated_height = ui.available_height();
    let result = contents(ui);
    // Area remembers its allocation. Pending adoption and resize need a next
    // layout at the new content size. Once allocation matches usage, stop.
    // This affects repaint only; the height budget always comes from the anchor.
    if (ui.min_size().y - allocated_height).abs() > 1.0 / ui.pixels_per_point() {
        ui.ctx().request_repaint();
    }
    result
}

fn set_menu_width(ui: &mut Ui) {
    ui.set_width(menu_width(ui));
}

fn menu_width(ui: &Ui) -> f32 {
    MENU_MAX_WIDTH.min((ui.ctx().content_rect().width() - 32.0).max(64.0))
}

#[derive(Clone, Copy)]
struct MenuSize {
    width: f32,
    max_height: f32,
}

struct SubmenuPlacement {
    size: MenuSize,
    anchor: egui::Rect,
    outer_width: f32,
}

fn menu_content_height(ui: &Ui, row_count: usize, row_height: f32) -> f32 {
    row_count as f32 * row_height + row_count.saturating_sub(1) as f32 * ui.spacing().item_spacing.y
}

fn submenu_placement(ui: &Ui, row: &Response, count: usize) -> SubmenuPlacement {
    let viewport = ui.ctx().content_rect();
    let frame = egui::Frame::popup(ui.style()).total_margin();
    let row_height = menu_row_height(ui, "".into());
    let max_height = (viewport.height() - frame.sum().y).max(0.0);
    let height = menu_content_height(ui, count.max(1), row_height).min(max_height) + frame.sum().y;
    // Use SubMenu's native expanded anchor before shifting by the bottom overflow.
    // Its half-frame expansion aligns the first child row with the parent row.
    let measurement = egui::Frame::menu(ui.style()).total_margin().sum();
    let native_anchor = row
        .interact_rect
        .expand2(egui::vec2(0.0, measurement.y * 0.5));
    let top = native_anchor
        .top()
        .min(viewport.bottom() - height)
        .max(viewport.top());
    let gap = egui::containers::menu::MenuConfig::find(ui).submenu_gap;
    let native_gap = measurement.x * 0.5 + gap;
    let mut width = menu_width(ui);
    let mut outer_width = width + frame.sum().x;
    // The native gap is relative to the row, including when its scroll area
    // reserves a scrollbar. Using the parent frame edge would widen that gap.
    let mut left = native_anchor.left();
    let mut right = native_anchor.right();
    if right + native_gap + outer_width > viewport.right()
        && left - native_gap - outer_width < viewport.left()
    {
        // Neither side fits: pin right, preserving the parent's name start
        // and one text-height of its first character before allowing overlap.
        let name_start = row.rect.left() + MENU_MARKER_WIDTH + CELL_PADDING_X;
        let keep_to = (name_start + row_height - MENU_PADDING_Y * 2.0).min(row.rect.right());
        outer_width = outer_width.min((viewport.right() - keep_to).max(frame.sum().x));
        width = (outer_width - frame.sum().x).max(0.0);
        left = viewport.right() - outer_width - native_gap;
        right = left;
    }
    SubmenuPlacement {
        size: MenuSize { width, max_height },
        anchor: egui::Rect::from_min_max(egui::pos2(left, top), egui::pos2(right, top)),
        outer_width,
    }
}

/// Measure the pixel-rounded galley plus the compact row's vertical padding,
/// not text_style_height's GUI-rounded font metric (e.g. 20.8125 vs 21 pt).
pub(crate) fn menu_row_height(ui: &Ui, text: egui::WidgetText) -> f32 {
    let text_height = text
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Body,
        )
        .size()
        .y;
    let height = text_height + MENU_PADDING_Y * 2.0;
    // add_sized must reserve a GUI-grid slot at least as tall as the galley,
    // including when a physical pixel is not an exact GUI_ROUNDING multiple.
    let grid = egui::emath::GUI_ROUNDING;
    (height / grid).ceil() * grid
}

/// Top-level budgets depend only on their anchor and viewport, never Area placement.
pub(crate) fn menu_height_below_anchor(ui: &Ui, anchor_top: f32) -> f32 {
    (ui.ctx().content_rect().bottom()
        - anchor_top
        - egui::Frame::popup(ui.style()).total_margin().sum().y)
        .max(0.0)
}

/// Size from the rows and caller's budget, not the initially constrained Area position.
pub(crate) fn menu_scroll_area(
    ui: &Ui,
    row_count: usize,
    row_height: f32,
    max_height: f32,
) -> egui::ScrollArea {
    menu_scroll_area_with_offset(ui, row_count, row_height, max_height, None)
}

fn menu_scroll_area_with_offset(
    ui: &Ui,
    row_count: usize,
    row_height: f32,
    max_height: f32,
    offset: Option<f32>,
) -> egui::ScrollArea {
    let content_height = menu_content_height(ui, row_count, row_height);
    let height = content_height.min(max_height);
    let mut area = egui::ScrollArea::vertical()
        .min_scrolled_height(height)
        .max_height(max_height);
    let movement = if ui.ctx().viewport_id() == egui::ViewportId::ROOT {
        ui.ctx()
            .with_plugin(|wheel: &mut MenuWheelInput| {
                if wheel.pending.as_ref().is_some_and(|pending| {
                    pending.menu_id == ui.layer_id().id
                        && pending.pass == ui.ctx().cumulative_pass_nr_for(egui::ViewportId::ROOT)
                }) {
                    wheel.pending.take()
                } else {
                    None
                }
            })
            .flatten()
    } else {
        None
    };
    let offset = if let Some(movement) = movement {
        if let Some(mut state) = egui::scroll_area::State::load(ui.ctx(), movement.scroll_id) {
            // An explicit wheel position supersedes an older keyboard reveal
            // animation, just as egui's native wheel cancels its scroll target.
            state.stop_vertical_scroll_motion();
            state.store(ui.ctx(), movement.scroll_id);
        }
        // Reveal/keyboard requests retain their existing ownership. A wheel
        // in the same pass advances from that requested position, if any.
        Some(
            (offset.unwrap_or(movement.previous_offset) + movement.delta)
                .clamp(0.0, (content_height - height).max(0.0)),
        )
    } else {
        offset
    };
    if let Some(offset) = offset {
        area = area.vertical_scroll_offset(offset);
    }
    area
}

#[derive(Clone, Copy)]
struct MenuWheelTarget {
    layer: egui::LayerId,
    root_popup: egui::Id,
    scroll_id: egui::Id,
    rect: egui::Rect,
    row_stride: f32,
    offset: f32,
    depth: usize,
    pass: u64,
}

struct MenuWheelMove {
    menu_id: egui::Id,
    scroll_id: egui::Id,
    pass: u64,
    previous_offset: f32,
    delta: f32,
}

/// Remove menu-owned Line input before egui can create a smoothing tail.
/// Point input stays in egui; one pass owns each pending immediate movement.
#[derive(Default)]
pub(crate) struct MenuWheelInput {
    targets: Vec<MenuWheelTarget>,
    pending: Option<MenuWheelMove>,
    #[cfg(test)]
    pub(crate) lines_override: Option<u32>,
}

impl egui::plugin::Plugin for MenuWheelInput {
    fn debug_name(&self) -> &'static str {
        "breadcrumb_menu_wheel"
    }

    fn input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        // Breadcrumb menus exist only in the main viewport. Do not use its
        // geometry or pointer state for another viewport's input.
        if input.viewport_id != egui::ViewportId::ROOT {
            return;
        }
        self.pending = None;
        let root = egui::ViewportId::ROOT;
        let open = egui::Popup::current_open_id_for(ctx, root);
        if !open.is_some_and(|id| self.targets.iter().any(|target| target.layer.id == id)) {
            self.targets.clear();
            return;
        }
        // ScrollArea consumes the batch's aggregate delta at the final pointer
        // position, including moves that occur after a wheel in this batch.
        let pointer = input.events.iter().fold(
            ctx.input_for(root, |input| input.pointer.hover_pos()),
            |pointer, event| match event {
                egui::Event::PointerMoved(pos) | egui::Event::PointerButton { pos, .. } => {
                    Some(*pos)
                }
                // PointerState keeps interact_pos on PointerGone until the
                // next pass, and ScrollArea uses interact_pos, not hover_pos.
                _ => pointer,
            },
        );
        let Some(pos) = pointer else { return };
        let Some(target) = self
            .targets
            .iter()
            .filter(|target| {
                Some(target.root_popup) == open
                    && target.pass + 1 == ctx.cumulative_pass_nr_for(root)
                    && target.rect.contains(pos)
            })
            .max_by_key(|target| target.depth)
            .copied()
        else {
            return;
        };
        let options = ctx.options(|options| options.input_options);
        let mut lines = None;
        let mut delta = 0.0;
        let mut consumed = false;
        input.events.retain(|event| {
            match event {
                egui::Event::MouseWheel {
                    unit,
                    delta: wheel_delta,
                    modifiers,
                    phase,
                    ..
                } if *unit == egui::MouseWheelUnit::Line
                    && !modifiers.matches_any(options.zoom_modifier) =>
                {
                    // Match WheelState's modifier-axis mapping. This vertical
                    // menu does not opt into always_scroll_the_only_direction.
                    let horizontal = modifiers.matches_any(options.horizontal_scroll_modifier);
                    let vertical = modifiers.matches_any(options.vertical_scroll_modifier);
                    let wheel_y = if horizontal && !vertical {
                        0.0
                    } else if vertical && !horizontal {
                        wheel_delta.x + wheel_delta.y
                    } else {
                        wheel_delta.y
                    };
                    if wheel_y == 0.0 {
                        return true;
                    }
                    let lines = *lines.get_or_insert_with(|| {
                        #[cfg(test)]
                        if let Some(lines) = self.lines_override {
                            return lines;
                        }
                        wheel_scroll_lines()
                    });
                    let distance = if lines == u32::MAX {
                        target.rect.height()
                    } else {
                        lines as f32 * target.row_stride
                    };
                    if *phase == egui::TouchPhase::Move {
                        delta -= wheel_y * distance;
                    }
                    consumed = true;
                    false
                }
                _ => true,
            }
        });
        if consumed && delta != 0.0 {
            self.pending = Some(MenuWheelMove {
                menu_id: target.layer.id,
                scroll_id: target.scroll_id,
                pass: ctx.cumulative_pass_nr_for(root),
                previous_offset: target.offset,
                delta,
            });
        }
    }
}

fn wheel_scroll_lines() -> u32 {
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{
            SPI_GETWHEELSCROLLLINES, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
        };
        let mut lines = 3u32;
        // Cheap OS setting query, no filesystem work. Keep Windows' default if
        // the query fails; UINT_MAX is WHEEL_PAGESCROLL and zero disables it.
        let _ = unsafe {
            SystemParametersInfoW(
                SPI_GETWHEELSCROLLLINES,
                0,
                Some((&mut lines as *mut u32).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        };
        lines
    }
    #[cfg(not(windows))]
    {
        3
    }
}

pub(crate) fn record_menu_scroll<R>(
    ui: &Ui,
    row_height: f32,
    depth: usize,
    output: &egui::scroll_area::ScrollAreaOutput<R>,
) {
    if ui.ctx().viewport_id() != egui::ViewportId::ROOT {
        return;
    }
    let Some(root_popup) = egui::Popup::current_open_id_for(ui.ctx(), egui::ViewportId::ROOT)
    else {
        return;
    };
    let handle = ui.ctx().plugin_or_default::<MenuWheelInput>();
    let mut wheel = handle.lock();
    let pass = ui.ctx().cumulative_pass_nr();
    // A destination that was not drawn cannot carry input into a later pass
    // or a replacement popup. Deeper menus have already drawn before here.
    wheel.pending = None;
    wheel
        .targets
        .retain(|target| target.pass == pass && target.root_popup == root_popup);
    wheel.targets.push(MenuWheelTarget {
        layer: ui.layer_id(),
        root_popup,
        scroll_id: output.id,
        // ScrollArea accepts wheel input over its scrollbar too. Its inner
        // rect excludes that bar; the allocated UI width includes it.
        rect: egui::Rect::from_min_max(
            output.inner_rect.min,
            egui::pos2(ui.min_rect().right(), output.inner_rect.bottom()),
        )
        .intersect(ui.clip_rect()),
        row_stride: row_height + ui.spacing().item_spacing.y,
        offset: output.state.clamped_offset().y,
        depth,
        pass,
    });
}

fn plain_pressed(ctx: &egui::Context, key: Key) -> bool {
    ctx.input(|input| {
        input.events.iter().any(|event| {
            matches!(event,
        egui::Event::Key { key: candidate, pressed: true, modifiers, .. }
        if *candidate == key && modifiers.is_none())
        })
    })
}

fn next_offscreen_row(
    row: usize,
    range: &std::ops::Range<usize>,
    count: usize,
    key: Key,
) -> Option<usize> {
    match key {
        Key::ArrowDown if row + 1 == range.end && row + 1 < count => Some(row + 1),
        Key::ArrowUp if row == range.start && row > 0 => Some(row - 1),
        _ => None,
    }
}

struct MenuRowNavigation {
    row_height: f32,
    row_stride: f32,
    pending_focus_row: Option<usize>,
    pending_step: Option<(usize, Key)>,
}

impl MenuScrollState {
    fn begin(
        &mut self,
        ui: &mut Ui,
        salt: egui::IdSalt,
        row_count: usize,
        max_height: f32,
    ) -> (egui::ScrollArea, MenuRowNavigation) {
        ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
        let row_height = menu_row_height(ui, "".into());
        let area = menu_scroll_area_with_offset(
            ui,
            row_count,
            row_height,
            max_height,
            self.scroll_offset.take(),
        )
        .id_salt(salt)
        .auto_shrink([false, true]);
        (
            area,
            MenuRowNavigation {
                row_height,
                row_stride: row_height + ui.spacing().item_spacing.y,
                pending_focus_row: self.pending_focus_row.take(),
                pending_step: None,
            },
        )
    }

    fn finish(
        &mut self,
        rows: MenuRowNavigation,
        output: &egui::scroll_area::ScrollAreaOutput<()>,
    ) {
        if let Some((target, key)) = rows.pending_step {
            self.pending_focus_row = Some(target);
            self.scroll_offset = Some(if key == Key::ArrowDown {
                output.state.clamped_offset().y + rows.row_stride
            } else {
                (output.state.clamped_offset().y - rows.row_stride).max(0.0)
            });
        }
    }
}

impl MenuRowNavigation {
    /// show_rows overscans, so use the real clip as well as its row range.
    /// Both menus must cancel egui's deferred move before scheduling our own.
    fn handle_response(
        &mut self,
        ui: &Ui,
        response: &Response,
        row: usize,
        visible: &std::ops::Range<usize>,
        count: usize,
    ) {
        if self.pending_focus_row == Some(row) && response.sense.is_focusable() {
            response.request_focus();
        }
        if !response.has_focus() {
            return;
        }
        for key in [Key::ArrowUp, Key::ArrowDown] {
            let target = next_offscreen_row(row, visible, count, key).or_else(|| match key {
                Key::ArrowDown
                    if row + 1 < count
                        && response.rect.bottom() + self.row_stride > ui.clip_rect().bottom() =>
                {
                    Some(row + 1)
                }
                Key::ArrowUp
                    if row > 0 && response.rect.top() - self.row_stride < ui.clip_rect().top() =>
                {
                    Some(row - 1)
                }
                _ => None,
            });
            if plain_pressed(ui.ctx(), key)
                && let Some(target) = target
            {
                ui.input_mut(|input| {
                    input.consume_key(egui::Modifiers::NONE, key);
                });
                ui.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
                self.pending_step = Some((target, key));
                ui.ctx().request_repaint();
            }
        }
    }
}

fn draw_directory(
    ui: &mut Ui,
    key: &BreadcrumbListingKey,
    segments: &[BreadcrumbSegment],
    listings: &mut BreadcrumbListings,
    depth: usize,
    navigation: &mut Option<PathBuf>,
    size: MenuSize,
) {
    listings.request(ui.ctx(), key, depth);
    // Keep the parent entry locally while recursively drawing children. No
    // reference into the map survives an insertion or child-menu render.
    let mut listing = listings.by_dir.remove(key).unwrap();
    listing.seen_frame = ui.ctx().cumulative_pass_nr();
    let next = match key {
        BreadcrumbListingKey::Drives => segments.first().map(|segment| &segment.path),
        BreadcrumbListingKey::Dir(dir) => segments
            .windows(2)
            .find(|pair| crate::folder_tree::path_eq(&pair[0].path, dir))
            .map(|pair| &pair[1].path),
    };
    let row_height = menu_row_height(ui, "".into());
    let row_stride = row_height + ui.spacing().item_spacing.y;
    if let BreadcrumbListingState::Pending { rx, .. } = &listing.state {
        let received = match rx.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err("列挙処理が終了しました".into())),
        };
        if let Some(result) = received {
            listing.state = match result {
                Ok(entries) => {
                    let current = next.and_then(|next| {
                        entries
                            .iter()
                            .position(|entry| crate::folder_tree::path_eq(&entry.path, next))
                    });
                    BreadcrumbListingState::Ready(ReadyListing {
                        entries,
                        scroll: MenuScrollState {
                            scroll_offset: Some(current.unwrap_or(0) as f32 * row_stride),
                            pending_focus_row: None,
                        },
                    })
                }
                Err(error) => BreadcrumbListingState::Failed(error),
            };
        }
    }
    ui.set_width(size.width);
    match &mut listing.state {
        BreadcrumbListingState::Pending { .. } => {
            ui.add_enabled(false, egui::Button::new("読み込み中…").truncate());
        }
        BreadcrumbListingState::Failed(error) => {
            ui.add_enabled(
                false,
                egui::Button::new(format!("開けません: {error}")).truncate(),
            )
            .on_hover_text(error.as_str());
        }
        BreadcrumbListingState::Ready(ready) if ready.entries.is_empty() => {
            let empty = match key {
                BreadcrumbListingKey::Drives => "ドライブがありません",
                BreadcrumbListingKey::Dir(_) => "フォルダがありません",
            };
            ui.add_enabled(false, egui::Button::new(empty).truncate());
        }
        BreadcrumbListingState::Ready(ready) => {
            let count = ready.entries.len();
            let (area, mut rows) = ready.scroll.begin(
                ui,
                match key {
                    BreadcrumbListingKey::Dir(dir) => egui::IdSalt::new(("breadcrumb_scroll", dir)),
                    BreadcrumbListingKey::Drives => egui::IdSalt::new("breadcrumb_drives_scroll"),
                },
                count,
                size.max_height,
            );
            #[cfg(test)]
            let mut drawn_rows = 0..0;
            let output = area.show_rows(ui, rows.row_height, count, |ui, visible| {
                #[cfg(test)]
                {
                    drawn_rows = visible.clone();
                }
                for row in visible.clone() {
                    let entry = &ready.entries[row];
                    ui.push_id((&entry.path, "breadcrumb_entry"), |ui| {
                        let enter = plain_pressed(ui.ctx(), Key::Enter);
                        let selected =
                            next.is_some_and(|next| crate::folder_tree::path_eq(&entry.path, next));
                        let response = menu_row(
                            ui,
                            entry.name.as_str().into(),
                            Some(selected),
                            entry.has_submenu,
                            row_height,
                        )
                        .on_hover_text_in_popup(entry.path.to_string_lossy());
                        #[cfg(test)]
                        ui.ctx().data_mut(|data| {
                            data.insert_temp(
                                egui::Id::unique(("breadcrumb_test_row", &entry.path)),
                                (response.id, response.rect),
                            )
                        });
                        rows.handle_response(ui, &response, row, &visible, count);
                        let enter = response.has_focus() && enter;
                        if response.clicked_by(PointerButton::Primary) || enter {
                            if enter {
                                ui.input_mut(|input| {
                                    input.consume_key(egui::Modifiers::NONE, Key::Enter);
                                });
                            }
                            record_open(
                                &entry.path,
                                if matches!(key, BreadcrumbListingKey::Drives) {
                                    "drives"
                                } else {
                                    "menu"
                                },
                            );
                            *navigation = Some(entry.path.clone());
                            ui.close();
                            return;
                        }
                        if entry.has_submenu && navigation.is_none() {
                            let mut submenu_response = response.clone();
                            submenu_response.rect = response.rect.intersect(ui.clip_rect());
                            submenu_response.interact_rect =
                                response.interact_rect.intersect(ui.clip_rect());
                            // Scrolling the row wholly out of view stops drawing
                            // its open submenu, closing that branch of the menu.
                            if submenu_response.rect.is_positive() {
                                let child_key = BreadcrumbListingKey::Dir(entry.path.clone());
                                let count = listings.by_dir.get(&child_key).map_or(1, |listing| {
                                    match &listing.state {
                                        BreadcrumbListingState::Ready(ready) => {
                                            ready.entries.len().max(1)
                                        }
                                        _ => 1,
                                    }
                                });
                                let placement = submenu_placement(ui, &submenu_response, count);
                                egui::containers::menu::SubMenu::new()
                                    .side_popup(placement.anchor, placement.outer_width)
                                    .show(ui, &submenu_response, |ui| {
                                        layout_menu_contents(ui, |ui| {
                                            draw_directory(
                                                ui,
                                                &child_key,
                                                segments,
                                                listings,
                                                depth + 1,
                                                navigation,
                                                placement.size,
                                            );
                                        })
                                    });
                            }
                        }
                    });
                }
            });
            #[cfg(test)]
            ui.ctx().data_mut(|data| {
                data.insert_temp(
                    key.test_id("breadcrumb_test_scroll_layout"),
                    crate::test_ui::scroll_layout::ScrollLayout::from_output(&output),
                );
                data.insert_temp(
                    key.test_id("breadcrumb_test_scroll"),
                    (
                        output.state.clamped_offset().y,
                        output.inner_rect,
                        drawn_rows,
                    ),
                )
            });
            record_menu_scroll(ui, rows.row_height, depth, &output);
            ready.scroll.finish(rows, &output);
        }
    }
    listings.by_dir.insert(key.clone(), listing);
}

pub(crate) struct BreadcrumbOutput {
    pub navigation: Option<PathBuf>,
    pub edit_response: Response,
}

/// The parent keeps the existing history suffix at the right edge and starts
/// editing after this returns, so no TextEdit receives the activation pointer.
pub(crate) fn show(
    ui: &mut Ui,
    segments: &[BreadcrumbSegment],
    listings: &mut Option<BreadcrumbListings>,
    options: &FolderTreeOptions,
    show_hidden_files: bool,
) -> BreadcrumbOutput {
    assert!(!segments.is_empty());
    let available = ui.available_width();
    let height = strip_height(ui);
    let gap = 0.0;
    let overflow_width = text_cell_width(ui, "…");
    let arrow_width = ARROW_CELL_WIDTH;
    let widths: Vec<_> = segments
        .iter()
        .map(|segment| text_cell_width(ui, &segment.name))
        .collect();
    let arrows: Vec<_> = segments
        .iter()
        .map(|segment| {
            if segment.has_submenu {
                arrow_width
            } else {
                0.0
            }
        })
        .collect();
    let layout = fit_widths(
        &widths,
        &arrows,
        available - arrow_width,
        gap,
        overflow_width,
    );
    let mut navigation = None;
    let mut edit_response = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let drives = strip_cell(ui, arrow_width, "ドライブ");
        let popup_id = drives_popup_id();
        let popup = menu_popup(ui, &drives, popup_id, |ui, size| {
            let active =
                listings.get_or_insert_with(|| BreadcrumbListings::new(options, show_hidden_files));
            draw_directory(
                ui,
                &BreadcrumbListingKey::Drives,
                segments,
                active,
                0,
                &mut navigation,
                size,
            );
        });
        if popup.is_some() {
            crate::wheel_input::consume_popup_wheel_input(ui.ctx());
        }
        let open = egui::Popup::is_id_open(ui.ctx(), popup_id);
        paint_strip_cell(ui, &drives, open, false, false);
        paint_triangle(
            ui,
            drives.rect.center(),
            open,
            cell_text_color(ui, &drives, open),
        );
        drives.on_hover_text("ドライブ");
        if layout.first_visible > 0 {
            let state_id = ui.next_auto_id().with("breadcrumb_overflow_scroll_state");
            let previous = ui
                .ctx()
                .data(|data| data.get_temp::<OverflowMenuState>(state_id));
            let mut scroll = previous
                .filter(|state| egui::Popup::is_id_open(ui.ctx(), state.popup_id))
                .map(|state| state.scroll)
                // ScrollArea also retains its own state. A new popup session
                // explicitly starts at the top instead of inheriting that offset.
                .unwrap_or_else(|| MenuScrollState {
                    scroll_offset: Some(0.0),
                    ..Default::default()
                });
            let button = strip_cell(ui, overflow_width, "…");
            let popup_id = overflow_popup_id();
            let popup = menu_popup(ui, &button, popup_id, |ui, size| {
                // Constrain the popup before show_rows creates its viewport.
                // Widening only its content would put row centers outside the
                // viewport and make ordinary pointer clicks miss the rows.
                set_menu_width(ui);
                let (area, mut rows) = scroll.begin(
                    ui,
                    egui::IdSalt::new("breadcrumb_overflow_scroll"),
                    layout.first_visible,
                    size.max_height,
                );
                #[cfg(test)]
                let mut drawn_rows = 0..0;
                let output =
                    area.show_rows(ui, rows.row_height, layout.first_visible, |ui, range| {
                        #[cfg(test)]
                        {
                            drawn_rows = range.clone();
                        }
                        for index in range.clone() {
                            let segment = &segments[index];
                            let response = menu_row(
                                ui,
                                segment.name.as_str().into(),
                                None,
                                false,
                                rows.row_height,
                            )
                            .on_hover_text_in_popup(segment.path.to_string_lossy());
                            #[cfg(test)]
                            ui.ctx().data_mut(|data| {
                                data.insert_temp(
                                    egui::Id::unique((
                                        "breadcrumb_test_overflow_row",
                                        &segment.path,
                                    )),
                                    (response.id, response.rect),
                                )
                            });
                            rows.handle_response(
                                ui,
                                &response,
                                index,
                                &range,
                                layout.first_visible,
                            );
                            let enter = response.has_focus() && plain_pressed(ui.ctx(), Key::Enter);
                            if response.clicked() || enter {
                                if enter {
                                    ui.input_mut(|input| {
                                        input.consume_key(egui::Modifiers::NONE, Key::Enter);
                                    });
                                }
                                record_open(&segment.path, "overflow");
                                navigation = Some(segment.path.clone());
                                ui.close();
                            }
                        }
                    });
                #[cfg(test)]
                ui.ctx().data_mut(|data| {
                    data.insert_temp(
                        egui::Id::unique("breadcrumb_test_overflow_layout"),
                        crate::test_ui::scroll_layout::ScrollLayout::from_output(&output),
                    );
                    data.insert_temp(
                        egui::Id::unique("breadcrumb_test_overflow_scroll"),
                        (
                            output.state.clamped_offset().y,
                            output.inner_rect,
                            drawn_rows,
                        ),
                    )
                });
                record_menu_scroll(ui, rows.row_height, 0, &output);
                scroll.finish(rows, &output);
            });
            let open = egui::Popup::is_id_open(ui.ctx(), popup_id);
            paint_strip_cell(ui, &button, open, false, false);
            paint_cell_text(ui, &button, "…");
            ui.ctx().data_mut(|data| {
                if open {
                    data.insert_temp(state_id, OverflowMenuState { popup_id, scroll });
                } else {
                    data.remove::<OverflowMenuState>(state_id);
                }
            });
            if popup.is_some() {
                crate::wheel_input::consume_popup_wheel_input(ui.ctx());
            }
            ui.add_space(gap);
        }
        for (index, segment) in segments.iter().enumerate().skip(layout.first_visible) {
            ui.push_id((&segment.path, "breadcrumb_segment"), |ui| {
                let width = if index + 1 == segments.len() {
                    layout.current_width
                } else {
                    widths[index]
                };
                let response = strip_cell(ui, width, &segment.name)
                    .on_hover_text(segment.path.to_string_lossy());
                paint_strip_cell(ui, &response, false, false, false);
                paint_cell_text(ui, &response, &segment.name);
                if response.clicked() {
                    record_open(&segment.path, "segment");
                    navigation = Some(segment.path.clone());
                }
                if segment.has_submenu {
                    let arrow = strip_cell(ui, arrow_width, &format!("子の場所: {}", segment.name));
                    let popup =
                        menu_popup(ui, &arrow, children_popup_id(&segment.path), |ui, size| {
                            let active = listings.get_or_insert_with(|| {
                                BreadcrumbListings::new(options, show_hidden_files)
                            });
                            draw_directory(
                                ui,
                                &BreadcrumbListingKey::Dir(segment.path.clone()),
                                segments,
                                active,
                                0,
                                &mut navigation,
                                size,
                            );
                        });
                    if popup.is_some() {
                        // A submenu is drawn inside its parent's show_rows
                        // callback. Let every ScrollArea finish before clearing
                        // the wheel; a child must not steal its parent's delta.
                        crate::wheel_input::consume_popup_wheel_input(ui.ctx());
                    }
                    let open = egui::Popup::is_id_open(ui.ctx(), children_popup_id(&segment.path));
                    paint_strip_cell(ui, &arrow, open, false, false);
                    paint_triangle(
                        ui,
                        arrow.rect.center(),
                        open,
                        cell_text_color(ui, &arrow, open),
                    );
                    arrow.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::Button,
                            ui.is_enabled(),
                            format!("子の場所: {}", segment.name),
                        )
                    });
                    arrow.on_hover_text(segment.path.to_string_lossy());
                }
            });
            ui.add_space(gap);
        }
        let (rect, _) =
            ui.allocate_exact_size([layout.input_width, height].into(), egui::Sense::hover());
        let response = ui.interact(
            rect,
            egui::Id::unique("folder_address_breadcrumb_input"),
            egui::Sense::click_and_drag(),
        );
        paint_strip_cell(ui, &response, false, true, false);
        let response = response.on_hover_cursor(egui::CursorIcon::Text);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), "場所を入力")
        });
        edit_response = Some(response);
    });
    if navigation.is_some() {
        egui::Popup::close_all(ui.ctx());
        *listings = None;
    }
    BreadcrumbOutput {
        navigation,
        edit_response: edit_response.unwrap(),
    }
}

/// Pure product renderer used by the address-bar snapshot (no App or I/O).
pub fn draw_snapshot_fixture(ui: &mut Ui) {
    let mut listings = None;
    let parts = segments(Path::new(r"C:\Pictures\旅行\2026"), true);
    let _ = show(
        ui,
        &parts,
        &mut listings,
        &FolderTreeOptions::default(),
        false,
    );
}

/// The folder toolbar's address region, including its separate history suffix.
/// Keep the composition identical to render_address_bar's breadcrumb branch.
fn draw_snapshot_bar(
    ui: &mut Ui,
    parts: &[BreadcrumbSegment],
    listings: &mut Option<BreadcrumbListings>,
) {
    crate::ui_toolbar_layout::address_input(ui, None, true, |ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let reserved = crate::ui_history_field::BREADCRUMB_SUFFIX_WIDTH;
        let width = (ui.available_width() - reserved).max(0.0);
        ui.allocate_ui_with_layout(
            egui::vec2(width, ui.spacing().interact_size.y),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                show(ui, parts, listings, &FolderTreeOptions::default(), false);
            },
        );
        crate::ui_history_field::show_button(
            ui,
            egui::Id::unique("folder_address_input"),
            &[r"C:\Pictures\旅行".into(), r"C:\Pictures".into()],
            crate::ui_history_field::HistoryFieldOptions {
                min_popup_width: Some(
                    (ui.ctx().content_rect().width() * 0.72).clamp(560.0, 1100.0),
                ),
                monospace: true,
                tooltip: "最近開いたフォルダ",
                ..Default::default()
            },
        );
    });
}

/// Current breadcrumb + history appearance, with no App or filesystem access.
pub fn draw_history_snapshot_fixture(ui: &mut Ui) {
    let parts = segments(Path::new(r"C:\Pictures\旅行\2026"), true);
    draw_snapshot_bar(ui, &parts, &mut None);
}

/// Open the real candidate popup with a fixed Ready listing. The harness can
/// focus alpha and press Right to capture its submenu without pointer hover.
pub fn draw_menu_snapshot_fixture(ui: &mut Ui) {
    draw_menu_snapshot_with_count(ui, 12);
}

/// Tall-window comparison for menus with substantially more than one screen of rows.
pub fn draw_large_menu_snapshot_fixture(ui: &mut Ui) {
    draw_menu_snapshot_with_count(ui, 60);
}

fn ready_listing(entries: Vec<BreadcrumbEntry>) -> BreadcrumbListing {
    BreadcrumbListing {
        seen_frame: 0,
        state: BreadcrumbListingState::Ready(ReadyListing {
            entries,
            scroll: MenuScrollState::default(),
        }),
    }
}

/// Fixed roots and their children: neither opening nor hovering starts I/O.
#[cfg(test)]
pub(crate) fn drive_listings_for_test(roots: Vec<PathBuf>) -> BreadcrumbListings {
    fixed_drive_listings(roots)
}

fn fixed_drive_listings(roots: Vec<PathBuf>) -> BreadcrumbListings {
    let mut listings = BreadcrumbListings::new(&FolderTreeOptions::default(), false);
    for root in &roots {
        listings.by_dir.insert(
            BreadcrumbListingKey::Dir(root.clone()),
            ready_listing(Vec::new()),
        );
    }
    listings.by_dir.insert(
        BreadcrumbListingKey::Drives,
        ready_listing(drive_entries(roots)),
    );
    listings
}

/// Real drive menu renderer, with deterministic roots and no filesystem access.
pub fn draw_drives_snapshot_fixture(ui: &mut Ui) {
    let parts = segments(Path::new(r"E:\Pictures\旅行"), true);
    let listings = fixed_drive_listings([r"C:\", r"D:\", r"E:\"].map(PathBuf::from).to_vec());
    let popup_id = drives_popup_id();
    if !egui::Popup::is_id_open(ui.ctx(), popup_id) {
        egui::Popup::open_id(ui.ctx(), popup_id);
    }
    draw_snapshot_bar(ui, &parts, &mut Some(listings));
}

fn draw_menu_snapshot_with_count(ui: &mut Ui, extra_folders: usize) {
    let parent = PathBuf::from(r"C:\Pictures\shelf");
    let parts = segments(&parent.join("beta"), true);
    let entries: Vec<_> = [
        ("alpha".to_owned(), true),
        ("beta".to_owned(), true),
        ("book.zip".to_owned(), false),
        ("doc.pdf".to_owned(), false),
    ]
    .into_iter()
    .chain((1..=extra_folders).map(|row| (format!("extra{row:02}"), true)))
    .map(|(name, has_submenu)| BreadcrumbEntry {
        path: parent.join(&name),
        name,
        has_submenu,
    })
    .collect();
    let ready = |entries| BreadcrumbListing {
        seen_frame: 0,
        state: BreadcrumbListingState::Ready(ReadyListing {
            entries,
            scroll: MenuScrollState {
                scroll_offset: Some(0.0),
                ..Default::default()
            },
        }),
    };
    let mut listings = BreadcrumbListings::new(&FolderTreeOptions::default(), false);
    // Seed every folder, including empty ones: even an unexpected submenu open
    // cannot fall through to request's real filesystem worker in this fixture.
    for entry in entries.iter().filter(|entry| entry.has_submenu) {
        let children = if entry.name == "alpha" {
            vec![BreadcrumbEntry {
                path: entry.path.join("leaf.zip"),
                name: "leaf.zip".into(),
                has_submenu: false,
            }]
        } else {
            Vec::new()
        };
        listings.by_dir.insert(
            BreadcrumbListingKey::Dir(entry.path.clone()),
            ready(children),
        );
    }
    listings
        .by_dir
        .insert(BreadcrumbListingKey::Dir(parent.clone()), ready(entries));
    let popup_id = children_popup_id(&parent);
    if !egui::Popup::is_id_open(ui.ctx(), popup_id) {
        egui::Popup::open_id(ui.ctx(), popup_id);
    }
    draw_snapshot_bar(ui, &parts, &mut Some(listings));
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };

    #[test]
    fn breadcrumb_drives_request_calls_injected_provider_on_worker_and_builds_rows() {
        fn roots() -> Vec<PathBuf> {
            assert_eq!(std::thread::current().name(), Some("breadcrumb-scan"));
            vec![PathBuf::from(r"C:\"), PathBuf::from(r"E:\")]
        }
        let ctx = egui::Context::default();
        let mut listings = BreadcrumbListings::new(&FolderTreeOptions::default(), false);
        listings.available_drives = roots;
        listings.request(&ctx, &BreadcrumbListingKey::Drives, 0);
        let BreadcrumbListingState::Pending { rx, .. } =
            &listings.by_dir[&BreadcrumbListingKey::Drives].state
        else {
            panic!("worker did not start");
        };
        let entries = rx
            .recv_timeout(std::time::Duration::from_secs(15))
            .unwrap()
            .unwrap();
        assert_eq!(
            entries.iter().map(|entry| &entry.path).collect::<Vec<_>>(),
            [&PathBuf::from(r"C:\"), &PathBuf::from(r"E:\")]
        );
        assert!(entries.iter().all(|entry| entry.has_submenu));
        #[cfg(windows)]
        assert_eq!(
            entries
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>(),
            ["C:", "E:"]
        );
    }

    #[test]
    fn breadcrumb_drives_cleanup_and_drop_cancel_pending_requests() {
        for drop_owner in [false, true] {
            let (tx, rx) = mpsc::channel();
            let cancel = Arc::new(AtomicBool::new(false));
            let mut listings = BreadcrumbListings::new(&FolderTreeOptions::default(), false);
            listings.by_dir.insert(
                BreadcrumbListingKey::Drives,
                BreadcrumbListing {
                    seen_frame: 0,
                    state: BreadcrumbListingState::Pending {
                        cancel: cancel.clone(),
                        rx,
                    },
                },
            );
            let mut owner = Some(listings);
            if drop_owner {
                drop(owner);
            } else {
                cleanup(&mut owner, 1);
                assert!(owner.is_none());
            }
            assert!(cancel.load(Ordering::Relaxed));
            assert!(tx.send(Ok(Vec::new())).is_err());
        }
    }

    #[test]
    fn breadcrumb_drives_worker_discards_result_cancelled_during_provider_call() {
        type Signals = (mpsc::Sender<()>, mpsc::Receiver<()>);
        static SIGNALS: std::sync::Mutex<Option<Signals>> = std::sync::Mutex::new(None);
        fn roots() -> Vec<PathBuf> {
            assert_eq!(std::thread::current().name(), Some("breadcrumb-scan"));
            let (entered, release) = SIGNALS.lock().unwrap().take().unwrap();
            entered.send(()).unwrap();
            release
                .recv_timeout(std::time::Duration::from_secs(15))
                .unwrap();
            vec![PathBuf::from(r"C:\")]
        }
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        *SIGNALS.lock().unwrap() = Some((entered_tx, release_rx));
        let mut listings = BreadcrumbListings::new(&FolderTreeOptions::default(), false);
        listings.available_drives = roots;
        listings.request(&egui::Context::default(), &BreadcrumbListingKey::Drives, 0);
        entered_rx
            .recv_timeout(std::time::Duration::from_secs(15))
            .unwrap();
        let BreadcrumbListingState::Pending { rx, cancel } =
            &listings.by_dir[&BreadcrumbListingKey::Drives].state
        else {
            panic!("worker did not start");
        };
        cancel.store(true, Ordering::Relaxed);
        release_tx.send(()).unwrap();
        assert!(matches!(
            rx.recv_timeout(std::time::Duration::from_secs(15)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
    }

    fn drives_fixture(
        pending: bool,
    ) -> (
        Harness<'static, MenuFixture>,
        mpsc::Sender<Result<Vec<BreadcrumbEntry>, String>>,
    ) {
        let roots = [r"C:\", r"D:\", r"E:\"].map(PathBuf::from).to_vec();
        let mut listings = fixed_drive_listings(roots);
        let (tx, rx) = mpsc::channel();
        if pending {
            listings
                .by_dir
                .get_mut(&BreadcrumbListingKey::Drives)
                .unwrap()
                .state = BreadcrumbListingState::Pending {
                cancel: Arc::new(AtomicBool::new(false)),
                rx,
            };
        }
        let h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(640.0, 400.0))
            .build_ui_state(
                draw_menu_fixture,
                MenuFixture {
                    segments: segments(Path::new(r"E:\Pictures"), true),
                    listings: Some(listings),
                    picked: Vec::new(),
                    calls_on_ui: 0,
                    wheel_after: false,
                    bar_top: 0.0,
                },
            );
        (h, tx)
    }

    #[test]
    fn breadcrumb_drives_pending_adoption_click_and_enter_navigate_and_close() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for enter in [false, true] {
            let (mut h, tx) = drives_fixture(true);
            h.get_by_label("ドライブ").click();
            h.run_steps(3);
            assert!(owns_root_popup(&h.ctx, h.state().listings.as_ref()));
            assert_eq!(
                egui::Popup::current_open_id_for(&h.ctx, egui::ViewportId::ROOT),
                Some(drives_popup_id())
            );
            assert!(h.query_by_label("読み込み中…").is_some());
            tx.send(Ok(drive_entries(
                [r"C:\", r"D:\", r"E:\"].map(PathBuf::from).to_vec(),
            )))
            .unwrap();
            h.run_steps(3);
            let target = PathBuf::from(r"D:\");
            let response = path_row(&h, &target);
            assert!(response.enabled() && response.sense.senses_click());
            #[cfg(windows)]
            assert_eq!(
                h.get_all_by_label("E:")
                    .filter(|node| node.accesskit_node().toggled()
                        == Some(egui::accesskit::Toggled::True))
                    .count(),
                1
            );
            if enter {
                h.ctx.memory_mut(|memory| memory.request_focus(response.id));
                h.key_press(Key::Enter);
                h.step();
            } else {
                click_wheel_test_point(&mut h, response.rect.center());
            }
            assert_eq!(h.state().picked, [target]);
            assert!(!egui::Popup::is_any_open(&h.ctx));
            assert!(h.state().listings.is_none());
            assert!(!owns_root_popup(&h.ctx, None));
            assert_eq!(h.state().calls_on_ui, 0);
        }
    }

    #[test]
    fn breadcrumb_drives_loading_failure_and_empty_are_disabled_rows() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for failed in [false, true] {
            let (mut h, tx) = drives_fixture(true);
            h.get_by_label("ドライブ").click();
            h.run_steps(3);
            assert!(h.get_by_label("読み込み中…").accesskit_node().is_disabled());
            tx.send(if failed {
                Err("test denied".into())
            } else {
                Ok(Vec::new())
            })
            .unwrap();
            h.run_steps(3);
            let label = if failed {
                "開けません: test denied"
            } else {
                "ドライブがありません"
            };
            assert!(h.get_by_label(label).accesskit_node().is_disabled());
            assert!(h.state().picked.is_empty());
            assert_eq!(h.state().calls_on_ui, 0);
        }
    }

    #[test]
    fn breadcrumb_drives_closing_popup_cancels_unshown_pending_request() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let (mut h, tx) = drives_fixture(true);
        let BreadcrumbListingState::Pending { cancel, .. } =
            &h.state().listings.as_ref().unwrap().by_dir[&BreadcrumbListingKey::Drives].state
        else {
            panic!("pending fixture");
        };
        let cancel = cancel.clone();
        h.get_by_label("ドライブ").click();
        h.run_steps(3);
        assert!(owns_root_popup(&h.ctx, h.state().listings.as_ref()));
        assert!(!cancel.load(Ordering::Relaxed));
        h.key_press(Key::Escape);
        h.step();
        h.run_steps(2);
        let pass = h.ctx.cumulative_pass_nr();
        cleanup(&mut h.state_mut().listings, pass);
        assert!(!egui::Popup::is_any_open(&h.ctx));
        assert!(h.state().listings.is_none());
        assert!(cancel.load(Ordering::Relaxed));
        assert!(tx.send(Ok(Vec::new())).is_err());
        assert!(!owns_root_popup(&h.ctx, None));
    }

    #[test]
    fn breadcrumb_drives_hover_and_right_open_dir_root_submenu() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for keyboard in [false, true] {
            let (mut h, _tx) = drives_fixture(false);
            let root = PathBuf::from(r"D:\");
            h.state_mut().listings.as_mut().unwrap().by_dir.insert(
                BreadcrumbListingKey::Dir(root.clone()),
                ready_listing(vec![BreadcrumbEntry {
                    path: root.join("leaf.zip"),
                    name: "leaf.zip".into(),
                    has_submenu: false,
                }]),
            );
            h.get_by_label("ドライブ").click();
            h.run_steps(3);
            let row = path_row(&h, &root);
            if keyboard {
                h.ctx.memory_mut(|memory| memory.request_focus(row.id));
                h.key_press(Key::ArrowRight);
                h.step();
            } else {
                h.hover_at(row.rect.center());
            }
            h.run_steps(4);
            assert!(h.query_by_label("leaf.zip").is_some());
            assert_eq!(
                h.state().listings.as_ref().unwrap().by_dir
                    [&BreadcrumbListingKey::Dir(root.clone())]
                    .seen_frame,
                h.state().listings.as_ref().unwrap().by_dir[&BreadcrumbListingKey::Drives]
                    .seen_frame
            );
            assert_eq!(
                egui::Popup::current_open_id_for(&h.ctx, egui::ViewportId::ROOT),
                Some(drives_popup_id())
            );
            assert!(h.state().picked.is_empty());
            h.get_by_label("leaf.zip").click();
            h.run_steps(2);
            assert_eq!(h.state().picked, [root.join("leaf.zip")]);
            assert!(!egui::Popup::is_any_open(&h.ctx));
            assert_eq!(h.state().calls_on_ui, 0);
        }
    }

    #[test]
    fn breadcrumb_drives_adoption_reveals_current_once_and_preserves_user_scroll() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let (mut h, tx) = menu_fixture_at(80, true, None, 400.0);
        h.set_size(egui::vec2(1093.0, 614.0));
        let current = PathBuf::from("root").join("child079");
        let fixture = h.state_mut();
        fixture.segments = vec![BreadcrumbSegment {
            path: current.clone(),
            name: "current drive".into(),
            has_submenu: false,
        }];
        let listings = fixture.listings.as_mut().unwrap();
        let listing = listings
            .by_dir
            .remove(&BreadcrumbListingKey::Dir(PathBuf::from("root")))
            .unwrap();
        listings
            .by_dir
            .insert(BreadcrumbListingKey::Drives, listing);
        h.get_by_label("ドライブ").click();
        h.run_steps(3);
        tx.send(Ok(menu_children(80))).unwrap();
        h.run_steps(3);
        let scroll = |h: &Harness<'_, MenuFixture>| -> (f32, egui::Rect, std::ops::Range<usize>) {
            h.ctx
                .data(|data| {
                    data.get_temp(BreadcrumbListingKey::Drives.test_id("breadcrumb_test_scroll"))
                })
                .unwrap()
        };
        let initial = scroll(&h);
        assert!(initial.0 > 0.0);
        assert!(
            initial
                .1
                .expand(1.0 / h.ctx.pixels_per_point())
                .contains_rect(path_row(&h, &current).rect)
        );
        assert_eq!(
            h.get_by_label("child079").accesskit_node().toggled(),
            Some(egui::accesskit::Toggled::True)
        );
        h.hover_at(initial.1.center());
        h.ctx.plugin::<MenuWheelInput>().lock().lines_override = Some(3);
        inject_wheel(&mut h, egui::MouseWheelUnit::Line, 3.0);
        let moved = scroll(&h).0;
        assert!(moved < initial.0);
        h.run_steps(5);
        assert_eq!(scroll(&h).0, moved);
        assert_eq!(h.state().calls_on_ui, 0);
    }

    #[cfg(windows)]
    #[test]
    fn breadcrumb_drives_unc_and_verbatim_have_no_selected_row() {
        let _input = crate::key_input::lock_test_input();
        for path in [r"\\server\share\album", r"\\?\E:\Pictures"] {
            let (mut h, _tx) = drives_fixture(false);
            h.state_mut().segments = segments(Path::new(path), true);
            h.get_by_label("ドライブ").click();
            h.run_steps(3);
            for label in ["C:", "D:", "E:"] {
                assert_eq!(
                    h.get_by_label(label).accesskit_node().toggled(),
                    Some(egui::accesskit::Toggled::False)
                );
            }
            let (offset, _, _): (f32, egui::Rect, std::ops::Range<usize>) = h
                .ctx
                .data(|data| {
                    data.get_temp(BreadcrumbListingKey::Drives.test_id("breadcrumb_test_scroll"))
                })
                .unwrap();
            assert_eq!(offset, 0.0);
        }
    }

    #[cfg(windows)]
    #[test]
    fn breadcrumb_drives_cell_stays_left_of_overflow_at_small_200_percent_layout() {
        let _input = crate::key_input::lock_test_input();
        for (path, folder, overflow) in [
            (r"E:\Pictures", true, false),
            (
                r"E:\long ancestor one\long ancestor two\long ancestor three\long ancestor four\current",
                true,
                true,
            ),
            (r"\\server\share\album", true, false),
            (r"E:\Pictures\book.zip", false, false),
        ] {
            let parts = segments(Path::new(path), folder);
            let current_name = parts.last().unwrap().name.clone();
            let mut h = wheel_close_fixture_with_scale("candidate", egui::vec2(550.0, 307.0), 2.0);
            h.state_mut().segments = parts;
            h.run_steps(4);
            crate::test_ui::assert_logical_viewport(&h.ctx, egui::vec2(550.0, 307.0), 2.0);
            let drives = h.get_by_label("ドライブ").rect();
            assert_eq!(drives.width(), ARROW_CELL_WIDTH);
            for cell in h.get_all_by_role(egui::accesskit::Role::Button) {
                assert!(h.ctx.content_rect().contains_rect(cell.rect()));
                assert!(cell.rect().left() >= drives.left());
            }
            if overflow {
                assert!(drives.right() <= h.get_by_label("…").rect().left());
            }
            assert!(h.get_by_label("場所を入力").rect().width() >= INPUT_MIN_WIDTH);
            for label in ["ドライブ", "場所を入力", "入力履歴", &current_name] {
                let cell = h.get_by_label(label);
                assert!(!cell.accesskit_node().is_disabled());
                assert!(
                    cell.accesskit_node()
                        .data()
                        .supports_action(egui::accesskit::Action::Click)
                );
            }
            h.get_by_label(&current_name).click();
            h.run_steps(2);
            assert_eq!(h.state().picked, [PathBuf::from(path)]);
        }
    }

    #[test]
    fn breadcrumb_strip_cells_touch_and_share_toolbar_height_at_fractional_scales() {
        for overflow in [false, true] {
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(1093.0, 160.0))
                .build_ui_state(
                    move |ui, height: &mut f32| {
                        *height = strip_height(ui);
                        if overflow {
                            let parts: Vec<_> = (0..20)
                                .map(|row| BreadcrumbSegment {
                                    path: PathBuf::from(format!("ancestor{row}")),
                                    name: format!("long ancestor {row}"),
                                    has_submenu: true,
                                })
                                .collect();
                            draw_snapshot_bar(ui, &parts, &mut None);
                        } else {
                            draw_history_snapshot_fixture(ui);
                        }
                    },
                    0.0,
                );
            for zoom in [1.0, 1.25, 1.5, 1.75, 2.0] {
                h.ctx.set_zoom_factor(zoom);
                h.set_size(egui::vec2(1093.0, 160.0) / zoom);
                h.run_steps(4);
                crate::test_ui::assert_zoomed_logical_viewport(
                    &h.ctx,
                    egui::vec2(1093.0, 160.0) / zoom,
                    1.0,
                    zoom,
                );
                let mut cells: Vec<_> = h
                    .get_all_by_role(egui::accesskit::Role::Button)
                    .map(|node| node.rect())
                    .collect();
                cells.sort_by(|a, b| a.left().total_cmp(&b.left()));
                assert!(cells.len() >= 4);
                let first = cells[0];
                for rect in &cells {
                    assert!(
                        (rect.height() - *h.state()).abs() < 0.01,
                        "{rect:?}, height={}",
                        h.state()
                    );
                    assert!((rect.top() - first.top()).abs() < 0.01);
                    assert!(h.ctx.content_rect().contains_rect(*rect));
                }
                for pair in cells.windows(2) {
                    assert!(
                        (pair[0].right() - pair[1].left()).abs() < 0.01,
                        "cells must touch: {pair:?}"
                    );
                }
                let tolerance = 0.5 / h.ctx.pixels_per_point() + 0.001;
                let mut text_count = 0;
                let mut triangle_size: Option<f32> = None;
                for shape in &h.output().shapes {
                    let bounds = match &shape.shape {
                        egui::Shape::Text(text) if text.galley.mesh_bounds.is_positive() => {
                            text_count += 1;
                            text.galley.mesh_bounds.translate(text.pos.to_vec2())
                        }
                        egui::Shape::Path(path) if path.points.len() == 3 => {
                            let bounds = egui::Rect::from_points(&path.points);
                            let ppp = h.ctx.pixels_per_point();
                            let size_px = bounds.width().max(bounds.height()) * ppp;
                            if let Some(previous) = triangle_size {
                                assert!(
                                    (size_px - previous).abs() < 0.001,
                                    "indicators must share a size"
                                );
                            }
                            triangle_size = Some(size_px);
                            for edge in
                                [bounds.left(), bounds.right(), bounds.top(), bounds.bottom()]
                            {
                                assert!((edge * ppp - (edge * ppp).round()).abs() < 0.001);
                            }
                            bounds
                        }
                        _ => continue,
                    };
                    let cell = cells
                        .iter()
                        .find(|cell| cell.contains(bounds.center()))
                        .expect("paint must belong to a strip cell");
                    assert!(
                        (bounds.center().y - cell.center().y).abs() <= tolerance,
                        "paint must be visually centered: {bounds:?}, cell={cell:?}"
                    );
                }
                assert!(text_count > 0 && triangle_size.is_some());
                assert!(
                    (h.get_by_label("入力履歴").rect().width() - ARROW_CELL_WIDTH).abs() < 0.01
                );
                if overflow {
                    assert!(h.query_by_label("…").is_some());
                }
            }
        }
    }

    #[test]
    fn breadcrumb_current_menu_row_keeps_selected_state_marker_hover_and_focus() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let (mut h, _tx) = menu_fixture_at(3, false, Some(2), 400.0);
        h.set_size(egui::vec2(1093.0, 400.0));
        h.run_steps(3);
        open_menu(&mut h);
        let row = menu_row(&h, 2);
        let tolerance = 0.5 / h.ctx.pixels_per_point() + 0.001;
        let text_bounds = h
            .output()
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == "child002" => {
                    let bounds = text.galley.mesh_bounds.translate(text.pos.to_vec2());
                    row.rect.contains(bounds.center()).then_some(bounds)
                }
                _ => None,
            })
            .expect("current row text must be painted");
        assert!((text_bounds.center().y - row.rect.center().y).abs() <= tolerance);
        for shape in &h.output().shapes {
            if let egui::Shape::Path(path) = &shape.shape
                && path.points.len() == 3
            {
                let bounds = egui::Rect::from_points(&path.points);
                if row.rect.contains(bounds.center()) {
                    assert!((bounds.center().y - text_bounds.center().y).abs() <= 2.0 * tolerance);
                }
            }
        }
        assert!(h.get_all_by_label("child002").any(|node| node.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)));
        assert!(!h.output().shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Rect(rect) if rect.rect == row.rect && rect.fill != egui::Color32::TRANSPARENT
        )));
        assert!(h.output().shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Path(path) if path.points.len() == 3 && path.points.iter().all(|point| row.rect.contains(*point) && point.x < row.rect.left() + MENU_MARKER_WIDTH)
        )));
        h.hover_at(row.rect.center());
        h.run_steps(3);
        assert!(h.output().shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Rect(rect) if rect.rect == row.rect && rect.fill != egui::Color32::TRANSPARENT
        )));
        h.event(egui::Event::PointerGone);
        h.ctx.memory_mut(|memory| memory.request_focus(row.id));
        h.run_steps(3);
        assert!(menu_row(&h, 2).has_focus());
        assert!(h.output().shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Rect(rect) if rect.rect == row.rect && rect.stroke.width > 0.0
        )));
    }

    #[test]
    fn breadcrumb_open_cell_uses_hover_palette_in_light_and_dark() {
        use crate::{os_theme::ResolvedTheme, settings::TextContrast};
        for theme in [ResolvedTheme::Light, ResolvedTheme::Dark] {
            for contrast in [TextContrast::Standard, TextContrast::Strong] {
                let mut h = crate::test_ui::builder()
                    .with_context_setup(move |ctx| {
                        crate::ui_fonts::configure_fonts(ctx);
                        crate::os_theme::apply_resolved_with_contrast(ctx, theme, contrast);
                    })
                    .build_ui_state(
                        |ui, expected: &mut Option<(egui::Rect, egui::Color32)>| {
                            let response = strip_cell(ui, ARROW_CELL_WIDTH, "open segment");
                            let fill = ui.visuals().widgets.hovered.weak_bg_fill;
                            let text = ui.visuals().widgets.hovered.text_color();
                            assert_eq!(cell_text_color(ui, &response, true), text);
                            assert!(crate::os_theme::contrast_ratio(text, fill) >= 4.5);
                            paint_strip_cell(ui, &response, true, true, false);
                            *expected = Some((response.rect, fill));
                        },
                        None,
                    );
                h.run_steps(3);
                let (rect, fill) = h.state().unwrap();
                assert!(h.output().shapes.iter().any(|shape| matches!(&shape.shape,
                    egui::Shape::Rect(painted) if painted.rect == rect && painted.fill == fill
                )));
            }
        }
    }

    #[test]
    fn breadcrumb_new_request_enumerates_on_worker_instead_of_ui_thread() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("child")).unwrap();
        let ctx = egui::Context::default();
        let before = crate::folder_tree::breadcrumb_listing_call_count_for_test();
        let mut listings = BreadcrumbListings::new(&FolderTreeOptions::default(), false);
        let key = BreadcrumbListingKey::Dir(dir.path().to_path_buf());
        listings.request(&ctx, &key, 0);
        assert_eq!(
            crate::folder_tree::breadcrumb_listing_call_count_for_test(),
            before
        );
        let BreadcrumbListingState::Pending { rx, .. } = &listings.by_dir[&key].state else {
            panic!("worker did not start");
        };
        let entries = rx
            .recv_timeout(std::time::Duration::from_secs(15))
            .unwrap()
            .unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, dir.path().join("child"));
        assert!(entries[0].has_submenu);
        assert_eq!(
            crate::folder_tree::breadcrumb_listing_call_count_for_test(),
            before
        );
    }

    #[test]
    fn breadcrumb_segment_and_overflow_items_return_their_physical_paths() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for overflow in [false, true] {
            let segments: Vec<_> = ["long ancestor one", "long ancestor two", "current"]
                .iter()
                .scan(PathBuf::new(), |path, name| {
                    path.push(name);
                    Some(BreadcrumbSegment {
                        path: path.clone(),
                        name: (*name).into(),
                        has_submenu: false,
                    })
                })
                .collect();
            let expected = segments[if overflow { 0 } else { 2 }].path.clone();
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(200.0, 200.0))
                .build_ui_state(
                    |ui, state: &mut (Vec<BreadcrumbSegment>, Option<PathBuf>)| {
                        let output = show(
                            ui,
                            &state.0,
                            &mut None,
                            &FolderTreeOptions::default(),
                            false,
                        );
                        if output.navigation.is_some() {
                            state.1 = output.navigation;
                        }
                    },
                    (segments, None),
                );
            h.run();
            if overflow {
                h.get_by_label("…").click();
                h.run_steps(3);
                assert!(egui::Popup::is_any_open(&h.ctx));
                let (id, _) = h
                    .ctx
                    .data(|data| {
                        data.get_temp::<(egui::Id, egui::Rect)>(egui::Id::unique((
                            "breadcrumb_test_overflow_row",
                            &expected,
                        )))
                    })
                    .unwrap();
                let row = h.ctx.read_response(id).unwrap();
                let (_, viewport, _) = h
                    .ctx
                    .data(|data| {
                        data.get_temp::<(f32, egui::Rect, std::ops::Range<usize>)>(
                            egui::Id::unique("breadcrumb_test_overflow_scroll"),
                        )
                    })
                    .unwrap();
                assert!(row.enabled() && row.sense.senses_click());
                assert!(h.ctx.content_rect().contains_rect(row.rect));
                assert!(viewport.contains_rect(row.rect));
                assert!(row.interact_rect.contains(row.rect.center()));
                assert_eq!(
                    h.get_by_label("long ancestor one")
                        .accesskit_node()
                        .toggled(),
                    None
                );
                h.get_by_label("long ancestor one").click();
            } else {
                h.get_by_label("current").click();
            }
            h.run();
            assert_eq!(h.state().1.as_ref(), Some(&expected));
            assert!(!egui::Popup::is_any_open(&h.ctx));
        }
    }

    struct MenuFixture {
        segments: Vec<BreadcrumbSegment>,
        listings: Option<BreadcrumbListings>,
        picked: Vec<PathBuf>,
        calls_on_ui: usize,
        wheel_after: bool,
        bar_top: f32,
    }

    fn draw_menu_fixture(ui: &mut Ui, fixture: &mut MenuFixture) {
        if fixture.bar_top > 0.0 {
            ui.add_space(fixture.bar_top);
        }
        let before = crate::folder_tree::breadcrumb_listing_call_count_for_test();
        let output = show(
            ui,
            &fixture.segments,
            &mut fixture.listings,
            &FolderTreeOptions::default(),
            false,
        );
        fixture.calls_on_ui +=
            crate::folder_tree::breadcrumb_listing_call_count_for_test() - before;
        if let Some(path) = output.navigation {
            fixture.picked.push(path);
        }
        fixture.wheel_after = ui.input(|input| {
            input.smooth_scroll_delta != egui::Vec2::ZERO
                || input
                    .events
                    .iter()
                    .any(|event| matches!(event, egui::Event::MouseWheel { .. }))
        });
    }

    fn menu_fixture(
        entries: usize,
        pending: bool,
    ) -> (
        Harness<'static, MenuFixture>,
        mpsc::Sender<Result<Vec<BreadcrumbEntry>, String>>,
    ) {
        let fixture = menu_fixture_at(entries, pending, None, 400.0);
        if pending {
            fixture.1.send(Ok(menu_children(entries))).unwrap();
        }
        fixture
    }

    fn menu_children(entries: usize) -> Vec<BreadcrumbEntry> {
        let root = PathBuf::from("root");
        (0..entries)
            .map(|index| BreadcrumbEntry {
                path: root.join(format!("child{index:03}")),
                name: format!("child{index:03}"),
                has_submenu: true,
            })
            .collect()
    }

    fn menu_listings(
        entries: usize,
        pending: bool,
    ) -> (
        BreadcrumbListings,
        mpsc::Sender<Result<Vec<BreadcrumbEntry>, String>>,
    ) {
        let root = PathBuf::from("root");
        let (tx, rx) = mpsc::channel();
        let children = menu_children(entries);
        let mut listings = BreadcrumbListings::new(&FolderTreeOptions::default(), false);
        // Child requests are also injected: these headless UI tests never need
        // to enumerate disk or create an actual listing worker.
        for child in &children {
            listings.by_dir.insert(
                BreadcrumbListingKey::Dir(child.path.clone()),
                BreadcrumbListing {
                    seen_frame: 0,
                    state: BreadcrumbListingState::Ready(ReadyListing {
                        entries: vec![BreadcrumbEntry {
                            path: child.path.join("leaf.zip"),
                            name: "leaf.zip".into(),
                            has_submenu: false,
                        }],
                        scroll: MenuScrollState {
                            scroll_offset: Some(0.0),
                            pending_focus_row: None,
                        },
                    }),
                },
            );
        }
        let state = if pending {
            BreadcrumbListingState::Pending {
                cancel: Arc::new(AtomicBool::new(false)),
                rx,
            }
        } else {
            BreadcrumbListingState::Ready(ReadyListing {
                entries: children.clone(),
                scroll: MenuScrollState {
                    scroll_offset: Some(0.0),
                    pending_focus_row: None,
                },
            })
        };
        listings.by_dir.insert(
            BreadcrumbListingKey::Dir(root.clone()),
            BreadcrumbListing {
                seen_frame: 0,
                state,
            },
        );
        (listings, tx)
    }

    /// Unlike menu_fixture, the caller controls when Pending completes.
    fn menu_fixture_at(
        entries: usize,
        pending: bool,
        current_child: Option<usize>,
        height: f32,
    ) -> (
        Harness<'static, MenuFixture>,
        mpsc::Sender<Result<Vec<BreadcrumbEntry>, String>>,
    ) {
        let (listings, tx) = menu_listings(entries, pending);
        let root = PathBuf::from("root");
        let mut segments = vec![BreadcrumbSegment {
            path: root.clone(),
            name: "root".into(),
            has_submenu: true,
        }];
        if let Some(current) = current_child {
            let name = format!("child{current:03}");
            segments.push(BreadcrumbSegment {
                path: root.join(&name),
                name,
                has_submenu: false,
            });
        }
        let harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(640.0, height))
            .build_ui_state(
                draw_menu_fixture,
                MenuFixture {
                    segments,
                    listings: Some(listings),
                    picked: Vec::new(),
                    calls_on_ui: 0,
                    wheel_after: false,
                    bar_top: 0.0,
                },
            );
        (harness, tx)
    }

    fn open_menu(h: &mut Harness<'_, MenuFixture>) {
        h.get_by_label("子の場所: root").click();
        h.run_steps(3);
    }

    fn inject_wheel<T>(h: &mut Harness<'_, T>, unit: egui::MouseWheelUnit, delta: f32) {
        h.event(wheel_event(unit, delta));
        h.step();
        h.run_steps(45);
    }

    fn wheel_event(unit: egui::MouseWheelUnit, delta: f32) -> egui::Event {
        egui::Event::MouseWheel {
            unit,
            delta: egui::vec2(0.0, delta),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        }
    }

    #[test]
    fn breadcrumb_menu_line_wheel_uses_root_after_deferred_viewport_pass() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let (mut h, _tx) = menu_fixture(300, false);
        h.set_size(egui::vec2(1100.0, 614.0));
        open_menu(&mut h);
        h.ctx.plugin::<MenuWheelInput>().lock().lines_override = Some(5);
        let row = menu_row(&h, 0);
        let stride = menu_row(&h, 1).rect.top() - row.rect.top();
        h.hover_at(row.rect.left_center() + egui::vec2(4.0, 0.0));
        h.run_steps(3);
        let child = egui::ViewportId::from_hash_of("breadcrumb_wheel_deferred_test");
        for _ in 0..2 {
            let mut input = egui::RawInput {
                viewport_id: child,
                screen_rect: Some(h.ctx.content_rect()),
                ..Default::default()
            };
            input.viewports.insert(
                child,
                egui::ViewportInfo {
                    parent: Some(egui::ViewportId::ROOT),
                    ..Default::default()
                },
            );
            h.ctx
                .run_ui(input, |ui| {
                    egui::Area::new(egui::Id::unique("breadcrumb_wheel_child_area"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(egui::Pos2::ZERO)
                        .show(ui.ctx(), |ui| {
                            ui.allocate_space(egui::vec2(1100.0, 614.0));
                        });
                })
                .drop_without_applying_deltas();
        }
        // Standalone deferred passes leave Memory selected on the child,
        // while Context has popped its viewport stack back to ROOT.
        assert_eq!(h.ctx.viewport_id(), egui::ViewportId::ROOT);
        assert!(!egui::Popup::is_any_open(&h.ctx));
        assert!(egui::Popup::current_open_id_for(&h.ctx, egui::ViewportId::ROOT).is_some());
        let point = h
            .ctx
            .input_for(egui::ViewportId::ROOT, |input| input.pointer.hover_pos())
            .unwrap();
        assert_ne!(h.ctx.layer_id_at(point), Some(row.layer_id));
        inject_wheel(&mut h, egui::MouseWheelUnit::Line, -1.0);
        assert!((menu_scroll(&h).0 - 5.0 * stride).abs() < 0.02);
        assert!(!h.state().wheel_after);
    }

    #[test]
    fn breadcrumb_menu_line_wheel_uses_final_batch_pointer_before_or_after_wheel() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for wheel_first in [false, true] {
            for finish_inside in [false, true] {
                let (mut h, _tx) = menu_fixture(300, false);
                h.set_size(egui::vec2(1100.0, 614.0));
                open_menu(&mut h);
                h.ctx.plugin::<MenuWheelInput>().lock().lines_override = Some(5);
                let row = menu_row(&h, 0);
                let stride = menu_row(&h, 1).rect.top() - row.rect.top();
                let inside = row.rect.left_center() + egui::vec2(4.0, 0.0);
                let outside = egui::pos2(1050.0, 590.0);
                let (start, end) = if finish_inside {
                    (outside, inside)
                } else {
                    (inside, outside)
                };
                h.hover_at(start);
                h.run_steps(3);
                let wheel = wheel_event(egui::MouseWheelUnit::Line, -1.0);
                let movement = egui::Event::PointerMoved(end);
                h.input_mut().events.extend(if wheel_first {
                    [wheel, movement]
                } else {
                    [movement, wheel]
                });
                h.step();
                h.run_steps(45);
                let expected = if finish_inside { 5.0 * stride } else { 0.0 };
                assert!(
                    (menu_scroll(&h).0 - expected).abs() < 0.02,
                    "wheel_first={wheel_first}, finish_inside={finish_inside}"
                );
                assert!(!h.state().wheel_after);
            }
        }
    }

    #[test]
    fn breadcrumb_menu_page_wheel_uses_final_nested_target_for_whole_batch() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for finish_in_child in [false, true] {
            let (mut h, _tx) = menu_fixture(300, false);
            h.set_size(egui::vec2(1100.0, 614.0));
            let child = PathBuf::from("root").join("child000");
            let BreadcrumbListingState::Ready(ready) = &mut h
                .state_mut()
                .listings
                .as_mut()
                .unwrap()
                .by_dir
                .get_mut(&BreadcrumbListingKey::Dir(child.clone()))
                .unwrap()
                .state
            else {
                panic!("ready fixture")
            };
            ready.entries = (0..300)
                .map(|row| BreadcrumbEntry {
                    path: child.join(format!("leaf{row:03}.zip")),
                    name: format!("leaf{row:03}.zip"),
                    has_submenu: false,
                })
                .collect();
            open_menu(&mut h);
            h.ctx.plugin::<MenuWheelInput>().lock().lines_override = Some(u32::MAX);
            let parent_point = menu_row(&h, 0).rect.left_center() + egui::vec2(4.0, 0.0);
            h.hover_at(parent_point);
            h.run_steps(3);
            let child_scroll =
                |h: &Harness<'_, MenuFixture>| -> (f32, egui::Rect, std::ops::Range<usize>) {
                    h.ctx
                        .data(|data| {
                            data.get_temp(egui::Id::unique(("breadcrumb_test_scroll", &child)))
                        })
                        .unwrap()
                };
            let parent_page = menu_scroll(&h).1.height();
            let child_page = child_scroll(&h).1.height();
            assert!(
                (parent_page - child_page).abs() > 1.0,
                "distinct page heights expose wrong ownership"
            );
            let child_point = child_scroll(&h).1.center();
            let (start, end) = if finish_in_child {
                (parent_point, child_point)
            } else {
                (child_point, parent_point)
            };
            h.hover_at(start);
            h.run_steps(3);
            h.input_mut().events.extend([
                wheel_event(egui::MouseWheelUnit::Line, -1.0),
                egui::Event::PointerMoved(end),
                wheel_event(egui::MouseWheelUnit::Line, -1.0),
            ]);
            h.step();
            h.run_steps(45);
            let (expected_parent, expected_child) = if finish_in_child {
                (0.0, 2.0 * child_page)
            } else {
                (2.0 * parent_page, 0.0)
            };
            assert!((menu_scroll(&h).0 - expected_parent).abs() < 0.02);
            assert!((child_scroll(&h).0 - expected_child).abs() < 0.02);
            assert!(!h.state().wheel_after);
        }
    }

    fn wheel_close_fixture(kind: &str) -> Harness<'static, MenuFixture> {
        wheel_close_fixture_with_scale(kind, egui::vec2(1100.0, 614.0), 1.0)
    }

    fn wheel_close_fixture_with_scale(
        kind: &str,
        logical_size: egui::Vec2,
        scale: f32,
    ) -> Harness<'static, MenuFixture> {
        let mut first_draw = true;
        let (mut listings, _tx) = menu_listings(300, false);
        if kind == "drives" {
            listings.by_dir.insert(
                BreadcrumbListingKey::Drives,
                ready_listing(menu_children(300)),
            );
        }
        let parts = if kind == "overflow" {
            (0..80)
                .map(|row| BreadcrumbSegment {
                    path: PathBuf::from(format!("ancestor{row}")),
                    name: format!("long ancestor {row:03}"),
                    has_submenu: false,
                })
                .collect()
        } else {
            vec![BreadcrumbSegment {
                path: PathBuf::from("root"),
                name: "root".into(),
                has_submenu: true,
            }]
        };
        let entries: Vec<_> = (0..300).map(|row| format!("history {row:03}")).collect();
        crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(logical_size)
            .with_pixels_per_point(scale)
            .build_ui_state(
                move |ui, fixture: &mut MenuFixture| {
                    assert_eq!(ui.ctx().native_pixels_per_point(), Some(scale));
                    assert_eq!(ui.ctx().pixels_per_point(), scale);
                    assert_eq!(ui.ctx().zoom_factor(), 1.0);
                    if first_draw {
                        crate::test_ui::assert_logical_viewport(ui.ctx(), logical_size, scale);
                        first_draw = false;
                    }
                    if ui
                        .ctx()
                        .data(|data| data.get_temp::<bool>(egui::Id::unique("wheel_test_hide_bar")))
                        .unwrap_or(false)
                    {
                        egui::Popup::close_all(ui.ctx());
                    } else {
                        crate::ui_toolbar_layout::address_input(ui, None, true, |ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            let width = ui.available_width()
                                - crate::ui_history_field::BREADCRUMB_SUFFIX_WIDTH;
                            ui.allocate_ui_with_layout(
                                egui::vec2(width, strip_height(ui)),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| draw_menu_fixture(ui, fixture),
                            );
                            let history_action = crate::ui_history_field::show_button(
                                ui,
                                egui::Id::unique("folder_address_input"),
                                &entries,
                                crate::ui_history_field::HistoryFieldOptions {
                                    min_popup_width: Some(560.0),
                                    ..Default::default()
                                },
                            );
                            if let crate::ui_history_field::HistoryFieldAction::Pick(row) =
                                history_action
                            {
                                ui.ctx().data_mut(|data| {
                                    data.insert_temp(
                                        egui::Id::unique("wheel_test_history_pick"),
                                        row,
                                    )
                                });
                            }
                        });
                    }
                    // Actual background ScrollArea: immediate menu movement
                    // must leave no queued page to advance this offset.
                    let delivered = ui.input(|input| {
                        (
                            input.smooth_scroll_delta.y,
                            input
                                .events
                                .iter()
                                .any(|event| matches!(event, egui::Event::MouseWheel { .. })),
                        )
                    });
                    let output = egui::ScrollArea::vertical()
                        .id_salt("wheel_test_background")
                        // Output::inner_rect is measured before auto-shrink.
                        // Keep its full viewport as the actual wheel hit rect,
                        // rather than shrinking the hit area to label width.
                        .auto_shrink([false, false])
                        .max_height(ui.available_height())
                        .show_rows(ui, 20.0, 300, |ui, rows| {
                            for row in rows {
                                ui.label(format!("background {row:03}"));
                            }
                        });
                    let hovered = ui.rect_contains_pointer(output.inner_rect);
                    ui.ctx().data_mut(|data| {
                        data.insert_temp(
                            egui::Id::unique("wheel_test_background"),
                            (output.state.clamped_offset().y, output.inner_rect),
                        );
                        data.insert_temp(
                            egui::Id::unique("wheel_test_background_input"),
                            (delivered.0, delivered.1, hovered),
                        );
                    });
                },
                MenuFixture {
                    segments: parts,
                    listings: Some(listings),
                    picked: Vec::new(),
                    calls_on_ui: 0,
                    wheel_after: false,
                    bar_top: 0.0,
                },
            )
    }

    fn click_wheel_test_point(h: &mut Harness<'_, MenuFixture>, point: egui::Pos2) {
        for pressed in [true, false] {
            h.input_mut().events.push(egui::Event::PointerButton {
                pos: point,
                button: PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            h.step();
        }
    }

    #[test]
    fn breadcrumb_drives_line_and_point_wheel_scroll_only_the_open_menu() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for unit in [egui::MouseWheelUnit::Line, egui::MouseWheelUnit::Point] {
            let mut h = wheel_close_fixture("drives");
            h.get_by_label("ドライブ").click();
            h.run_steps(3);
            h.ctx.plugin::<MenuWheelInput>().lock().lines_override = Some(3);
            let target = *h
                .ctx
                .plugin::<MenuWheelInput>()
                .lock()
                .targets
                .iter()
                .find(|target| target.layer.id == drives_popup_id())
                .unwrap();
            h.hover_at(egui::pos2(
                target.rect.left() + 20.0,
                target.rect.center().y,
            ));
            h.run_steps(3);
            inject_wheel(&mut h, unit, -1.0);
            let (offset, _, _): (f32, egui::Rect, std::ops::Range<usize>) = h
                .ctx
                .data(|data| {
                    data.get_temp(BreadcrumbListingKey::Drives.test_id("breadcrumb_test_scroll"))
                })
                .unwrap();
            let expected = if unit == egui::MouseWheelUnit::Line {
                3.0 * target.row_stride
            } else {
                1.0
            };
            assert!((offset - expected).abs() < 0.02);
            let (background, _): (f32, egui::Rect) = h
                .ctx
                .data(|data| data.get_temp(egui::Id::unique("wheel_test_background")))
                .unwrap();
            assert_eq!(background, 0.0);
            assert!(!h.state().wheel_after);
        }
    }

    #[test]
    fn breadcrumb_menus_line_wheel_leaves_no_tail_on_all_close_routes() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for kind in ["candidate", "overflow", "history", "drives"] {
            for close in [
                "row", "escape", "outside", "toggle", "switch", "location", "hidden",
            ] {
                let mut h = wheel_close_fixture(kind);
                let opener = match kind {
                    "candidate" => "子の場所: root",
                    "drives" => "ドライブ",
                    "overflow" => "…",
                    _ => "入力履歴",
                };
                h.get_by_label(opener).click();
                h.run_steps(3);
                h.ctx.plugin::<MenuWheelInput>().lock().lines_override = Some(u32::MAX);
                let target = |h: &Harness<'_, MenuFixture>| {
                    let open =
                        egui::Popup::current_open_id_for(&h.ctx, egui::ViewportId::ROOT).unwrap();
                    *h.ctx
                        .plugin::<MenuWheelInput>()
                        .lock()
                        .targets
                        .iter()
                        .find(|target| target.layer.id == open)
                        .unwrap()
                };
                let menu = target(&h);
                let row_point = egui::pos2(menu.rect.left() + 20.0, menu.rect.center().y);
                h.hover_at(row_point);
                h.run_steps(3);
                h.event(wheel_event(egui::MouseWheelUnit::Line, -1.0));
                h.step();
                assert!(
                    (target(&h).offset - menu.rect.height()).abs() < 0.02,
                    "kind={kind}, close={close}: the whole page must move in the input pass"
                );
                // The input pass already applied the whole page. Advancing a
                // copy of egui input must produce no residual movement.
                let options = h.ctx.options(|options| options.input_options);
                let projected = h.ctx.input(Clone::clone).begin_pass(
                    egui::RawInput {
                        screen_rect: Some(h.ctx.content_rect()),
                        ..Default::default()
                    },
                    false,
                    h.ctx.pixels_per_point(),
                    options,
                );
                assert_eq!(
                    projected.smooth_scroll_delta,
                    egui::Vec2::ZERO,
                    "kind={kind}, close={close}: Line must not create a tail"
                );
                let background = |h: &Harness<'_, MenuFixture>| -> (f32, egui::Rect) {
                    h.ctx
                        .data(|data| data.get_temp(egui::Id::unique("wheel_test_background")))
                        .unwrap()
                };
                assert_eq!(
                    background(&h).0,
                    0.0,
                    "kind={kind}, close={close}: background before close"
                );
                match close {
                    "row" => {
                        // Exercise the existing keyboard row-selection route.
                        let expected_path = if kind == "history" {
                            h.key_press(Key::ArrowDown);
                            h.step();
                            None
                        } else {
                            let (_, viewport, mut drawn) =
                                if kind == "candidate" || kind == "drives" {
                                    if kind == "drives" {
                                        h.ctx
                                            .data(|data| {
                                                data.get_temp(
                                                    BreadcrumbListingKey::Drives
                                                        .test_id("breadcrumb_test_scroll"),
                                                )
                                            })
                                            .unwrap()
                                    } else {
                                        menu_scroll(&h)
                                    }
                                } else {
                                    h.ctx
                                    .data(|data| {
                                        data.get_temp::<(f32, egui::Rect, std::ops::Range<usize>)>(
                                            egui::Id::unique("breadcrumb_test_overflow_scroll"),
                                        )
                                    })
                                    .unwrap()
                                };
                            // Offscreen ancestors retain their previous temp
                            // rect. Restrict both menus to this pass's rows and
                            // read the current response, including its clip.
                            let (response, path) = drawn.find_map(|row| {
                                let (response, path) = if kind == "candidate" || kind == "drives" {
                                    (menu_row(&h, row), PathBuf::from("root").join(format!("child{row:03}")))
                                } else {
                                    let path = h.state().segments[row].path.clone();
                                    let (id, _) = h.ctx.data(|data| data.get_temp::<(egui::Id, egui::Rect)>(
                                        egui::Id::unique(("breadcrumb_test_overflow_row", &path)))).unwrap();
                                    (h.ctx.read_response(id).unwrap(), path)
                                };
                                let visible = response.rect.intersect(response.interact_rect).intersect(viewport);
                                (visible.contains(row_point) && response.sense.is_focusable())
                                    .then_some((response, path))
                            }).unwrap_or_else(|| panic!("kind={kind}, close={close}: no current visible focusable row at {row_point:?}"));
                            assert!(
                                viewport.contains_rect(response.rect),
                                "kind={kind}, close={close}: chosen row must be fully visible"
                            );
                            h.ctx.memory_mut(|memory| memory.request_focus(response.id));
                            assert_eq!(
                                h.ctx.memory(|memory| memory.focused()),
                                Some(response.id),
                                "kind={kind}, close={close}: chosen row must own focus before Enter"
                            );
                            Some(path)
                        };
                        h.key_press(Key::Enter);
                        h.step();
                        if let Some(path) = expected_path {
                            assert_eq!(
                                h.state().picked.as_slice(),
                                &[path],
                                "kind={kind}, close={close}: Enter must choose the current visible row"
                            );
                        } else {
                            assert!(
                                h.ctx
                                    .data(|data| data.get_temp::<usize>(egui::Id::unique(
                                        "wheel_test_history_pick"
                                    )))
                                    .is_some(),
                                "kind={kind}, close={close}: Enter must choose the history row"
                            );
                        }
                    }
                    "escape" => {
                        h.key_press(Key::Escape);
                        h.step();
                    }
                    "outside" => {
                        let rect = background(&h).1;
                        let point = if kind == "history" {
                            rect.left_center() + egui::vec2(4.0, 0.0)
                        } else {
                            rect.right_center() - egui::vec2(20.0, 0.0)
                        };
                        click_wheel_test_point(&mut h, point);
                    }
                    "toggle" => {
                        h.get_by_label(opener).click();
                        h.step();
                    }
                    "switch" => {
                        let next = if kind == "history" {
                            "子の場所: root"
                        } else {
                            "入力履歴"
                        };
                        h.get_by_label(next).click();
                        h.run_steps(3);
                        let next_menu = target(&h);
                        assert_ne!(
                            menu.layer, next_menu.layer,
                            "kind={kind}, close={close}: replacement layer"
                        );
                        h.hover_at(next_menu.rect.center());
                        h.step();
                        let offset = if kind == "history" {
                            menu_scroll(&h).0
                        } else {
                            h.ctx
                                .data(|data| {
                                    data.get_temp::<(f32, egui::Rect, f32)>(
                                        egui::Id::unique("folder_address_input")
                                            .with("breadcrumb_history_scroll_test"),
                                    )
                                })
                                .unwrap()
                                .0
                        };
                        assert_eq!(
                            offset, 0.0,
                            "kind={kind}, close={close}: old page must not enter the replacement menu"
                        );
                        assert!(
                            h.ctx
                                .plugin::<MenuWheelInput>()
                                .lock()
                                .targets
                                .iter()
                                .all(|target| target.root_popup == next_menu.layer.id),
                            "kind={kind}, close={close}: targets must belong to the replacement menu"
                        );
                        h.event(wheel_event(egui::MouseWheelUnit::Line, -1.0));
                        h.step();
                        assert!(
                            (target(&h).offset - next_menu.rect.height()).abs() < 0.02,
                            "kind={kind}, close={close}: the replacement menu must accept its own fresh page"
                        );
                        h.key_press(Key::Escape);
                        h.step();
                    }
                    "location" => {
                        egui::Popup::close_all(&h.ctx);
                        h.state_mut().segments[0].name = "moved".into();
                        h.step();
                    }
                    "hidden" => {
                        h.ctx.data_mut(|data| {
                            data.insert_temp(egui::Id::unique("wheel_test_hide_bar"), true)
                        });
                        h.step();
                    }
                    _ => unreachable!(),
                }
                assert!(
                    egui::Popup::current_open_id_for(&h.ctx, egui::ViewportId::ROOT).is_none(),
                    "kind={kind}, close={close}"
                );
                let point = background(&h).1.center();
                h.hover_at(point);
                h.step();
                h.run_steps(45);
                assert_eq!(
                    background(&h).0,
                    0.0,
                    "kind={kind}, close={close}: background received old page"
                );
                if close == "escape" {
                    h.event(wheel_event(egui::MouseWheelUnit::Point, -4.0));
                    h.step();
                    let (delta, raw, hovered): (f32, bool, bool) = h
                        .ctx
                        .data(|data| data.get_temp(egui::Id::unique("wheel_test_background_input")))
                        .unwrap();
                    assert!(
                        delta < 0.0 && raw && hovered,
                        "kind={kind}, close={close}: fresh Point must reach the visible background before ScrollArea consumes it"
                    );
                    assert!(
                        (background(&h).0 - 4.0).abs() < 0.02,
                        "kind={kind}, close={close}: immediate fresh Point offset"
                    );
                    h.run_steps(45);
                    assert!(
                        (background(&h).0 - 4.0).abs() < 0.02,
                        "kind={kind}, close={close}: fresh background input must still work"
                    );
                }
            }
        }
    }

    #[test]
    fn breadcrumb_menu_line_wheel_uses_injected_rows_or_visible_page() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for lines in [0, 1, 3, 7, u32::MAX] {
            let (mut h, _tx) = menu_fixture(300, false);
            h.set_size(egui::vec2(1100.0, 614.0));
            open_menu(&mut h);
            h.ctx.plugin::<MenuWheelInput>().lock().lines_override = Some(lines);
            let row = menu_row(&h, 0);
            let point = if lines == 7 {
                h.get_by_role(egui::accesskit::Role::ScrollBar)
                    .rect()
                    .center()
            } else {
                row.rect.left_center() + egui::vec2(4.0, 0.0)
            };
            h.hover_at(point);
            h.run_steps(3);
            let (before, viewport, _) = menu_scroll(&h);
            let stride = menu_row(&h, 1).rect.top() - row.rect.top();
            let expected = if lines == u32::MAX {
                viewport.height()
            } else {
                lines as f32 * stride
            };
            h.event(wheel_event(egui::MouseWheelUnit::Line, -1.0));
            h.step();
            assert!(
                (menu_scroll(&h).0 - before - expected).abs() < 0.02,
                "lines={lines}, offset={}, expected={expected}",
                menu_scroll(&h).0
            );
            let immediate = menu_scroll(&h).0;
            h.run_steps(45);
            assert_eq!(
                menu_scroll(&h).0,
                immediate,
                "Line must have no smoothing tail"
            );
            assert!(!h.state().wheel_after);
            assert_eq!(h.state().calls_on_ui, 0);
        }
    }

    #[test]
    fn breadcrumb_menu_point_wheel_is_independent_of_os_lines() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for lines in [0, 7, u32::MAX] {
            let (mut h, _tx) = menu_fixture(300, false);
            h.set_size(egui::vec2(1100.0, 614.0));
            open_menu(&mut h);
            h.ctx.plugin::<MenuWheelInput>().lock().lines_override = Some(lines);
            h.hover_at(menu_row(&h, 0).rect.left_center() + egui::vec2(4.0, 0.0));
            h.run_steps(3);
            inject_wheel(&mut h, egui::MouseWheelUnit::Point, -37.0);
            assert!((menu_scroll(&h).0 - 37.0).abs() < 0.02);
            assert!(!h.state().wheel_after);
        }
    }

    #[test]
    fn breadcrumb_menu_wheel_modifier_axes_match_egui_for_line_and_point() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for unit in [egui::MouseWheelUnit::Line, egui::MouseWheelUnit::Point] {
            for (delta, modifiers, vertical) in [
                (egui::vec2(-1.0, 0.0), egui::Modifiers::NONE, 0.0),
                (egui::vec2(0.0, -1.0), egui::Modifiers::SHIFT, 0.0),
                (egui::vec2(-2.0, -1.0), egui::Modifiers::SHIFT, 0.0),
                (egui::vec2(-1.0, 0.0), egui::Modifiers::ALT, -1.0),
                (egui::vec2(0.0, -1.0), egui::Modifiers::ALT, -1.0),
                (egui::vec2(-2.0, -1.0), egui::Modifiers::ALT, -3.0),
                (
                    egui::vec2(-2.0, -1.0),
                    egui::Modifiers::SHIFT | egui::Modifiers::ALT,
                    -1.0,
                ),
                (egui::vec2(-2.0, -1.0), egui::Modifiers::NONE, -1.0),
            ] {
                let (mut h, _tx) = menu_fixture(300, false);
                h.set_size(egui::vec2(1100.0, 614.0));
                assert!(!h.ctx.global_style().always_scroll_the_only_direction);
                open_menu(&mut h);
                h.ctx.plugin::<MenuWheelInput>().lock().lines_override = Some(3);
                let row = menu_row(&h, 0);
                let stride = menu_row(&h, 1).rect.top() - row.rect.top();
                h.hover_at(row.rect.left_center() + egui::vec2(4.0, 0.0));
                h.run_steps(3);
                h.ctx.on_begin_pass(
                    "observe breadcrumb wheel axes",
                    Arc::new(|ctx| {
                        let wheel_left = ctx.input(|input| {
                            input
                                .events
                                .iter()
                                .any(|event| matches!(event, egui::Event::MouseWheel { .. }))
                        });
                        ctx.data_mut(|data| {
                            data.insert_temp(egui::Id::unique("wheel_axis_raw_left"), wheel_left)
                        });
                    }),
                );
                h.event(egui::Event::MouseWheel {
                    unit,
                    delta,
                    modifiers,
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                });
                h.step();
                let wheel_left = h
                    .ctx
                    .data(|data| data.get_temp::<bool>(egui::Id::unique("wheel_axis_raw_left")))
                    .unwrap();
                assert_eq!(
                    wheel_left,
                    unit == egui::MouseWheelUnit::Point || vertical == 0.0,
                    "zero-y Line and Point input must remain with egui"
                );
                let scale = if unit == egui::MouseWheelUnit::Line {
                    3.0 * stride
                } else {
                    1.0
                };
                let expected = -vertical * scale;
                assert!(
                    (menu_scroll(&h).0 - expected).abs() < 0.02,
                    "unit={unit:?}, delta={delta:?}, modifiers={modifiers:?}"
                );
                h.run_steps(45);
                assert!((menu_scroll(&h).0 - expected).abs() < 0.02);
            }
        }
    }

    #[test]
    fn breadcrumb_menu_line_wheel_request_discard_does_not_apply_twice() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let (mut h, _tx) = menu_fixture(300, false);
        h.set_size(egui::vec2(1100.0, 614.0));
        open_menu(&mut h);
        h.ctx
            .options_mut(|options| options.max_passes = 2.try_into().unwrap());
        h.ctx.plugin::<MenuWheelInput>().lock().lines_override = Some(3);
        let row = menu_row(&h, 0);
        let stride = menu_row(&h, 1).rect.top() - row.rect.top();
        h.hover_at(row.rect.left_center() + egui::vec2(4.0, 0.0));
        h.run_steps(3);
        h.ctx.on_end_pass(
            "repass breadcrumb wheel",
            Arc::new(|ctx| {
                if !ctx
                    .data(|data| data.get_temp::<bool>(egui::Id::unique("wheel_repass_armed")))
                    .unwrap_or(false)
                {
                    return;
                }
                let offset = ctx
                    .data(|data| {
                        data.get_temp::<(f32, egui::Rect, std::ops::Range<usize>)>(
                            egui::Id::unique(("breadcrumb_test_scroll", Path::new("root"))),
                        )
                    })
                    .unwrap()
                    .0;
                ctx.data_mut(|data| {
                    let id = egui::Id::unique("wheel_repass_offsets");
                    let mut offsets = data.get_temp::<Vec<f32>>(id).unwrap_or_default();
                    offsets.push(offset);
                    data.insert_temp(id, offsets);
                });
                if ctx.current_pass_index() == 0 {
                    ctx.request_discard("test immediate breadcrumb wheel replay");
                }
            }),
        );
        h.ctx
            .data_mut(|data| data.insert_temp(egui::Id::unique("wheel_repass_armed"), true));
        h.event(wheel_event(egui::MouseWheelUnit::Line, -1.0));
        h.step();
        h.ctx
            .data_mut(|data| data.insert_temp(egui::Id::unique("wheel_repass_armed"), false));
        assert_eq!(h.output().platform_output.num_completed_passes, 2);
        let offsets = h
            .ctx
            .data(|data| data.get_temp::<Vec<f32>>(egui::Id::unique("wheel_repass_offsets")))
            .unwrap();
        assert_eq!(offsets.len(), 2);
        for offset in offsets {
            assert!((offset - 3.0 * stride).abs() < 0.02);
        }
        h.run_steps(45);
        assert!((menu_scroll(&h).0 - 3.0 * stride).abs() < 0.02);
    }

    #[test]
    fn breadcrumb_menu_line_wheel_preserves_reveal_and_clamps() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let (mut h, _tx) = menu_fixture(300, false);
        h.set_size(egui::vec2(1100.0, 614.0));
        open_menu(&mut h);
        h.ctx.plugin::<MenuWheelInput>().lock().lines_override = Some(3);
        let row = menu_row(&h, 0);
        let stride = menu_row(&h, 1).rect.top() - row.rect.top();
        h.hover_at(row.rect.left_center() + egui::vec2(4.0, 0.0));
        h.run_steps(3);
        let BreadcrumbListingState::Ready(ready) = &mut h
            .state_mut()
            .listings
            .as_mut()
            .unwrap()
            .by_dir
            .get_mut(&BreadcrumbListingKey::Dir(PathBuf::from("root")))
            .unwrap()
            .state
        else {
            panic!("ready fixture")
        };
        ready.scroll.scroll_offset = Some(40.0 * stride);
        h.event(wheel_event(egui::MouseWheelUnit::Line, -1.0));
        h.step();
        assert!((menu_scroll(&h).0 - 43.0 * stride).abs() < 0.02);
        h.event(wheel_event(egui::MouseWheelUnit::Line, -1000.0));
        h.step();
        let layout = scroll_layout(&h, Path::new("root"));
        assert!((menu_scroll(&h).0 - (layout.content.y - layout.inner.height())).abs() < 0.02);
        h.event(wheel_event(egui::MouseWheelUnit::Line, 1000.0));
        h.step();
        assert_eq!(menu_scroll(&h).0, 0.0);
    }

    #[test]
    fn breadcrumb_menu_line_wheel_overlapping_submenu_uses_deepest_target() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let (mut h, _tx) = menu_fixture(300, false);
        h.set_size(egui::vec2(640.0, 614.0));
        let child = PathBuf::from("root").join("child000");
        let BreadcrumbListingState::Ready(ready) = &mut h
            .state_mut()
            .listings
            .as_mut()
            .unwrap()
            .by_dir
            .get_mut(&BreadcrumbListingKey::Dir(child.clone()))
            .unwrap()
            .state
        else {
            panic!("ready fixture")
        };
        ready.entries = (0..300)
            .map(|row| BreadcrumbEntry {
                path: child.join(format!("leaf{row:03}.zip")),
                name: format!("leaf{row:03}.zip"),
                has_submenu: false,
            })
            .collect();
        open_menu(&mut h);
        h.ctx.plugin::<MenuWheelInput>().lock().lines_override = Some(7);
        h.hover_at(menu_row(&h, 0).rect.left_center() + egui::vec2(4.0, 0.0));
        h.run_steps(3);
        let child_scroll =
            |h: &Harness<'_, MenuFixture>| -> (f32, egui::Rect, std::ops::Range<usize>) {
                h.ctx
                    .data(|data| {
                        data.get_temp(egui::Id::unique(("breadcrumb_test_scroll", &child)))
                    })
                    .unwrap()
            };
        let overlap = menu_scroll(&h).1.intersect(child_scroll(&h).1);
        assert!(
            overlap.width() > 20.0 && overlap.height() > 20.0,
            "real parent/child overlap required"
        );
        let stride = path_row(&h, &child.join("leaf001.zip")).rect.top()
            - path_row(&h, &child.join("leaf000.zip")).rect.top();
        h.hover_at(overlap.center());
        h.run_steps(3);
        h.event(wheel_event(egui::MouseWheelUnit::Line, -1.0));
        h.step();
        assert!((child_scroll(&h).0 - 7.0 * stride).abs() < 0.02);
        assert_eq!(menu_scroll(&h).0, 0.0);
        assert!(!h.state().wheel_after);
    }

    #[test]
    fn breadcrumb_menus_hidden_with_pointer_move_preserve_fresh_background_wheel() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for kind in ["candidate", "overflow", "history", "drives"] {
            for fresh_wheel in [false, true] {
                let mut h = wheel_close_fixture(kind);
                let opener = match kind {
                    "candidate" => "子の場所: root",
                    "drives" => "ドライブ",
                    "overflow" => "…",
                    _ => "入力履歴",
                };
                h.get_by_label(opener).click();
                h.run_steps(3);
                h.ctx.plugin::<MenuWheelInput>().lock().lines_override = Some(u32::MAX);
                let open =
                    egui::Popup::current_open_id_for(&h.ctx, egui::ViewportId::ROOT).unwrap();
                let menu = *h
                    .ctx
                    .plugin::<MenuWheelInput>()
                    .lock()
                    .targets
                    .iter()
                    .find(|target| target.layer.id == open)
                    .unwrap();
                h.hover_at(egui::pos2(menu.rect.left() + 20.0, menu.rect.center().y));
                h.run_steps(3);
                h.event(wheel_event(egui::MouseWheelUnit::Line, -1.0));
                h.step();
                let background = |h: &Harness<'_, MenuFixture>| -> (f32, egui::Rect) {
                    h.ctx
                        .data(|data| data.get_temp(egui::Id::unique("wheel_test_background")))
                        .unwrap()
                };
                let rect = background(&h).1;
                let point = if kind == "history" {
                    rect.left_center() + egui::vec2(4.0, 0.0)
                } else {
                    rect.right_center() - egui::vec2(20.0, 0.0)
                };
                assert!(!menu.rect.contains(point));
                h.ctx.data_mut(|data| {
                    data.insert_temp(egui::Id::unique("wheel_test_hide_bar"), true)
                });
                h.input_mut().events.push(egui::Event::PointerMoved(point));
                if fresh_wheel {
                    h.input_mut()
                        .events
                        .push(wheel_event(egui::MouseWheelUnit::Line, -1.0));
                }
                h.step();
                if fresh_wheel {
                    let (delta, raw, hovered): (f32, bool, bool) = h
                        .ctx
                        .data(|data| data.get_temp(egui::Id::unique("wheel_test_background_input")))
                        .unwrap();
                    assert!(
                        delta < 0.0 && raw && hovered,
                        "fresh Line must reach the visible background in the hide pass"
                    );
                }
                h.run_steps(45);
                let expected = if fresh_wheel {
                    h.ctx
                        .options(|options| options.input_options.line_scroll_speed)
                } else {
                    0.0
                };
                assert!(
                    (background(&h).0 - expected).abs() < 0.02,
                    "kind={kind}, fresh_wheel={fresh_wheel}"
                );
            }
        }
    }

    #[test]
    fn breadcrumb_menu_unshown_line_movement_is_not_replayed_after_reopen() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let mut h = wheel_close_fixture("candidate");
        h.get_by_label("子の場所: root").click();
        h.run_steps(3);
        h.ctx.plugin::<MenuWheelInput>().lock().lines_override = Some(u32::MAX);
        let rect = menu_scroll(&h).1;
        h.hover_at(egui::pos2(rect.left() + 20.0, rect.center().y));
        h.run_steps(3);
        h.ctx
            .data_mut(|data| data.insert_temp(egui::Id::unique("wheel_test_hide_bar"), true));
        h.event(wheel_event(egui::MouseWheelUnit::Line, -1.0));
        h.step();
        h.ctx
            .data_mut(|data| data.insert_temp(egui::Id::unique("wheel_test_hide_bar"), false));
        h.step();
        h.get_by_label("子の場所: root").click();
        h.run_steps(3);
        assert_eq!(menu_scroll(&h).0, 0.0);
        assert!(h.ctx.plugin::<MenuWheelInput>().lock().pending.is_none());
        let (background, _): (f32, egui::Rect) = h
            .ctx
            .data(|data| data.get_temp(egui::Id::unique("wheel_test_background")))
            .unwrap();
        assert_eq!(background, 0.0);
    }

    #[test]
    fn breadcrumb_menu_zoom_wheel_stays_with_egui() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let (mut h, _tx) = menu_fixture(300, false);
        h.set_size(egui::vec2(1100.0, 614.0));
        open_menu(&mut h);
        h.ctx.plugin::<MenuWheelInput>().lock().lines_override = Some(7);
        h.hover_at(menu_row(&h, 0).rect.left_center() + egui::vec2(4.0, 0.0));
        h.run_steps(3);
        let mut event = wheel_event(egui::MouseWheelUnit::Line, -1.0);
        if let egui::Event::MouseWheel { modifiers, .. } = &mut event {
            *modifiers = egui::Modifiers::CTRL | egui::Modifiers::COMMAND;
        }
        h.event(event);
        h.step();
        assert_ne!(h.ctx.input(|input| input.zoom_delta()), 1.0);
        assert_eq!(menu_scroll(&h).0, 0.0);
        assert!(h.ctx.plugin::<MenuWheelInput>().lock().pending.is_none());
    }

    #[test]
    fn breadcrumb_menu_line_wheel_only_scrolls_hovered_nested_menu() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let (mut h, _tx) = menu_fixture(300, false);
        h.set_size(egui::vec2(1100.0, 614.0));
        let child = PathBuf::from("root").join("child000");
        let BreadcrumbListingState::Ready(ready) = &mut h
            .state_mut()
            .listings
            .as_mut()
            .unwrap()
            .by_dir
            .get_mut(&BreadcrumbListingKey::Dir(child.clone()))
            .unwrap()
            .state
        else {
            panic!("ready fixture")
        };
        ready.entries = (0..300)
            .map(|row| BreadcrumbEntry {
                path: child.join(format!("leaf{row:03}.zip")),
                name: format!("leaf{row:03}.zip"),
                has_submenu: false,
            })
            .collect();
        open_menu(&mut h);
        h.ctx.plugin::<MenuWheelInput>().lock().lines_override = Some(4);
        let parent_row = menu_row(&h, 0);
        let parent_stride = menu_row(&h, 1).rect.top() - parent_row.rect.top();
        h.hover_at(parent_row.rect.center());
        h.run_steps(3);
        let child_scroll =
            |h: &Harness<'_, MenuFixture>| -> (f32, egui::Rect, std::ops::Range<usize>) {
                h.ctx
                    .data(|data| {
                        data.get_temp(egui::Id::unique(("breadcrumb_test_scroll", &child)))
                    })
                    .unwrap()
            };
        let stride = path_row(&h, &child.join("leaf001.zip")).rect.top()
            - path_row(&h, &child.join("leaf000.zip")).rect.top();
        h.hover_at(child_scroll(&h).1.center());
        h.run_steps(3);
        let parent_before = menu_scroll(&h).0;
        inject_wheel(&mut h, egui::MouseWheelUnit::Line, -1.0);
        assert!((child_scroll(&h).0 - 4.0 * stride).abs() < 0.02);
        assert_eq!(menu_scroll(&h).0, parent_before);
        assert!(!h.state().wheel_after);
        h.hover_at(parent_row.rect.left_center() + egui::vec2(4.0, 0.0));
        h.run_steps(3);
        inject_wheel(&mut h, egui::MouseWheelUnit::Line, -1.0);
        assert!((menu_scroll(&h).0 - parent_before - 4.0 * parent_stride).abs() < 0.02);
        assert!(!h.state().wheel_after);
    }

    #[test]
    fn breadcrumb_overflow_line_wheel_uses_rows_and_keeps_point_input_in_mixed_batch() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let parts: Vec<_> = (0..80)
            .map(|row| BreadcrumbSegment {
                path: PathBuf::from(format!("ancestor{row}")),
                name: format!("long ancestor {row:03}"),
                has_submenu: false,
            })
            .collect();
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(300.0, 400.0))
            .build_ui_state(
                draw_menu_fixture,
                MenuFixture {
                    segments: parts,
                    listings: None,
                    picked: Vec::new(),
                    calls_on_ui: 0,
                    wheel_after: false,
                    bar_top: 0.0,
                },
            );
        h.get_by_label("…").click();
        h.run_steps(3);
        let target = h.ctx.plugin::<MenuWheelInput>().lock().targets[0];
        h.ctx.plugin::<MenuWheelInput>().lock().lines_override = Some(5);
        h.hover_at(target.rect.center());
        h.run_steps(3);
        h.input_mut().events.extend(
            [egui::MouseWheelUnit::Line, egui::MouseWheelUnit::Point].map(|unit| {
                egui::Event::MouseWheel {
                    unit,
                    delta: egui::vec2(0.0, -1.0),
                    modifiers: egui::Modifiers::NONE,
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                }
            }),
        );
        h.step();
        h.run_steps(45);
        let (offset, _, _): (f32, egui::Rect, std::ops::Range<usize>) = h
            .ctx
            .data(|data| data.get_temp(egui::Id::unique("breadcrumb_test_overflow_scroll")))
            .unwrap();
        assert!((offset - 5.0 * target.row_stride - 1.0).abs() < 0.02);
        assert!(!h.state().wheel_after);
    }

    #[test]
    fn breadcrumb_menu_wheel_does_not_change_ordinary_menu_wheel() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let mut h = crate::test_ui::builder()
            .with_size(egui::vec2(1000.0, 614.0))
            .build_ui(|ui| {
                ui.menu_button("ordinary menu", |ui| {
                    let output = egui::ScrollArea::vertical().max_height(200.0).show_rows(
                        ui,
                        20.0,
                        100,
                        |ui, rows| {
                            for row in rows {
                                ui.label(format!("ordinary row {row:03}"));
                            }
                        },
                    );
                    ui.ctx().data_mut(|data| {
                        data.insert_temp(
                            egui::Id::unique("ordinary_scroll_test"),
                            output.state.clamped_offset().y,
                        )
                    });
                });
            });
        h.ctx.add_plugin(MenuWheelInput {
            lines_override: Some(9),
            ..Default::default()
        });
        h.get_by_label("ordinary menu").click();
        h.run_steps(3);
        h.hover_at(h.get_by_label("ordinary row 000").rect().center());
        h.run_steps(3);
        inject_wheel(&mut h, egui::MouseWheelUnit::Line, -1.0);
        let offset = h
            .ctx
            .data(|data| data.get_temp::<f32>(egui::Id::unique("ordinary_scroll_test")))
            .unwrap();
        assert!(
            (offset
                - h.ctx
                    .options(|options| options.input_options.line_scroll_speed))
            .abs()
                < 0.02
        );
    }

    #[test]
    fn breadcrumb_popup_owner_excludes_other_retained_popups() {
        let (h, _tx) = menu_fixture(3, false);
        let listings = h.state().listings.as_ref();
        let ctx = egui::Context::default();
        ctx.run_ui(Default::default(), |ui| {
            for (id, owned) in [
                (children_popup_id(Path::new("root")), true),
                (overflow_popup_id(), true),
                (drives_popup_id(), true),
                (
                    crate::ui_history_field::breadcrumb_popup_id(egui::Id::unique(
                        "folder_address_input",
                    )),
                    true,
                ),
                (egui::Id::unique("unrelated_top_or_toolbar_menu"), false),
                (egui::Id::unique("search_field").with("popup"), false),
            ] {
                egui::Popup::open_id(ui.ctx(), id);
                assert_eq!(owns_root_popup(ui.ctx(), listings), owned);
            }
            egui::Popup::close_all(ui.ctx());
            assert!(!owns_root_popup(ui.ctx(), listings));
        })
        .drop_without_applying_deltas();
    }

    #[test]
    fn breadcrumb_overflow_keyboard_crosses_visible_edges_and_reopens_at_start() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let parts: Vec<_> = (0..80)
            .scan(PathBuf::new(), |path, row| {
                let name = format!("long ancestor {row:03}");
                path.push(&name);
                Some(BreadcrumbSegment {
                    path: path.clone(),
                    name,
                    has_submenu: false,
                })
            })
            .collect();
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(200.0, 400.0))
            .build_ui_state(
                draw_menu_fixture,
                MenuFixture {
                    segments: parts,
                    listings: None,
                    picked: Vec::new(),
                    calls_on_ui: 0,
                    wheel_after: false,
                    bar_top: 0.0,
                },
            );
        h.run();
        h.get_by_label("…").click();
        h.run_steps(3);

        fn scroll(h: &Harness<'_, MenuFixture>) -> (f32, egui::Rect, std::ops::Range<usize>) {
            h.ctx
                .data(|data| data.get_temp(egui::Id::unique("breadcrumb_test_overflow_scroll")))
                .unwrap()
        }
        fn row_response(h: &Harness<'_, MenuFixture>, row: usize) -> Response {
            let path = &h.state().segments[row].path;
            let (id, _) = h
                .ctx
                .data(|data| {
                    data.get_temp::<(egui::Id, egui::Rect)>(egui::Id::unique((
                        "breadcrumb_test_overflow_row",
                        path,
                    )))
                })
                .expect("target ancestor must be drawn");
            h.ctx.read_response(id).unwrap()
        }
        fn visible_rows(h: &Harness<'_, MenuFixture>) -> Vec<usize> {
            let (_, rect, rows) = scroll(h);
            rows.filter(|&row| {
                rect.expand(1.0 / h.ctx.pixels_per_point())
                    .contains_rect(row_response(h, row).rect)
            })
            .collect()
        }
        fn assert_focused_visible(h: &Harness<'_, MenuFixture>, row: usize) {
            let response = row_response(h, row);
            assert!(response.has_focus(), "ancestor {row} must retain focus");
            assert_eq!(h.ctx.memory(|memory| memory.focused()), Some(response.id));
            assert!(
                scroll(h)
                    .1
                    .expand(1.0 / h.ctx.pixels_per_point())
                    .contains_rect(response.rect),
                "ancestor {row} must be completely visible"
            );
        }

        let mut row = *visible_rows(&h).last().unwrap();
        let initial_end = scroll(&h).2.end;
        assert!(
            row + 1 < initial_end,
            "fixture must contain an overscan row"
        );
        let initial_focus = row_response(&h, row).id;
        h.ctx
            .memory_mut(|memory| memory.request_focus(initial_focus));
        for _ in 0..12 {
            h.key_press(Key::ArrowDown);
            h.step();
            h.run_steps(2);
            row += 1;
            assert_focused_visible(&h, row);
        }
        assert!(
            row >= initial_end,
            "keyboard must leave the initial virtualized range"
        );
        assert!(scroll(&h).0 > 0.0);
        row = visible_rows(&h)[0];
        assert!(row >= 8);
        let initial_focus = row_response(&h, row).id;
        h.ctx
            .memory_mut(|memory| memory.request_focus(initial_focus));
        let before_up = scroll(&h).0;
        for _ in 0..8 {
            h.key_press(Key::ArrowUp);
            h.step();
            h.run_steps(2);
            row -= 1;
            assert_focused_visible(&h, row);
        }
        assert!(scroll(&h).0 < before_up);
        let chosen = h.state().segments[row].path.clone();
        h.key_press(Key::Enter);
        h.step();
        h.run_steps(2);
        assert_eq!(h.state().picked, [chosen]);
        assert!(!egui::Popup::is_any_open(&h.ctx));
        h.get_by_label("…").click();
        h.run_steps(3);
        assert_eq!(
            scroll(&h).0,
            0.0,
            "closed popup must discard pending focus and offset"
        );
        assert!(scroll(&h).2.contains(&0));
        assert!(h.state().listings.is_none());
        assert_eq!(h.state().calls_on_ui, 0);
    }

    #[test]
    fn breadcrumb_menu_folder_click_navigates_and_closes_parent() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let (mut h, _tx) = menu_fixture(3, false);
        open_menu(&mut h);
        h.get_by_label("child000").click();
        h.run_steps(3);
        assert_eq!(h.state().picked, [PathBuf::from("root").join("child000")]);
        assert!(!egui::Popup::is_any_open(&h.ctx));
        assert!(h.state().listings.is_none());
        assert_eq!(h.state().calls_on_ui, 0);
    }

    #[test]
    fn breadcrumb_menu_folder_enter_navigates_instead_of_entering_submenu() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let (mut h, _tx) = menu_fixture(3, false);
        open_menu(&mut h);
        let child = PathBuf::from("root").join("child000");
        let (id, _) = h
            .ctx
            .data(|data| {
                data.get_temp::<(egui::Id, egui::Rect)>(egui::Id::unique((
                    "breadcrumb_test_row",
                    &child,
                )))
            })
            .unwrap();
        h.ctx.memory_mut(|memory| memory.request_focus(id));
        h.key_press(Key::Enter);
        h.step();
        h.run_steps(2);
        assert_eq!(h.state().picked, [child]);
        assert!(!egui::Popup::is_any_open(&h.ctx));
    }

    #[test]
    fn breadcrumb_menu_right_arrow_opens_submenu_and_leaf_click_closes_chain() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let (mut h, _tx) = menu_fixture(3, false);
        open_menu(&mut h);
        let retained = egui::Popup::current_open_id_for(&h.ctx, egui::ViewportId::ROOT);
        assert_eq!(retained, Some(children_popup_id(Path::new("root"))));
        assert!(owns_root_popup(&h.ctx, h.state().listings.as_ref()));
        let child = PathBuf::from("root").join("child000");
        let (id, _) = h
            .ctx
            .data(|data| {
                data.get_temp::<(egui::Id, egui::Rect)>(egui::Id::unique((
                    "breadcrumb_test_row",
                    &child,
                )))
            })
            .unwrap();
        h.ctx.memory_mut(|memory| memory.request_focus(id));
        h.key_press(Key::ArrowRight);
        h.step();
        h.run_steps(3);
        assert!(h.state().picked.is_empty());
        assert_eq!(
            egui::Popup::current_open_id_for(&h.ctx, egui::ViewportId::ROOT),
            retained,
            "a submenu keeps the top-level retained ID"
        );
        assert!(owns_root_popup(&h.ctx, h.state().listings.as_ref()));
        h.get_by_label("leaf.zip").click();
        h.run_steps(3);
        assert_eq!(h.state().picked, [child.join("leaf.zip")]);
        assert!(!egui::Popup::is_any_open(&h.ctx));
        assert!(!owns_root_popup(&h.ctx, h.state().listings.as_ref()));
        assert_eq!(h.state().calls_on_ui, 0);
    }

    #[test]
    fn breadcrumb_menu_adopts_pending_result_without_ui_enumeration() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let (mut h, _tx) = menu_fixture(3, true);
        open_menu(&mut h);
        assert!(h.query_by_label("child000").is_some());
        assert!(matches!(
            h.state().listings.as_ref().unwrap().by_dir
                [&BreadcrumbListingKey::Dir(PathBuf::from("root"))]
                .state,
            BreadcrumbListingState::Ready(_)
        ));
        assert_eq!(h.state().calls_on_ui, 0);
    }

    #[test]
    fn breadcrumb_menu_loading_failure_and_empty_are_disabled_rows() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let (mut h, _tx) = menu_fixture(0, false);
        let (tx, rx) = mpsc::channel();
        h.state_mut()
            .listings
            .as_mut()
            .unwrap()
            .by_dir
            .get_mut(&BreadcrumbListingKey::Dir(PathBuf::from("root")))
            .unwrap()
            .state = BreadcrumbListingState::Pending {
            cancel: Arc::new(AtomicBool::new(false)),
            rx,
        };
        open_menu(&mut h);
        assert!(h.query_by_label("読み込み中…").is_some());
        tx.send(Err("test denied".into())).unwrap();
        h.run_steps(2);
        assert!(h.query_by_label("開けません: test denied").is_some());
        assert!(h.state().picked.is_empty());
        assert_eq!(h.state().calls_on_ui, 0);

        let (mut empty, _tx) = menu_fixture(0, false);
        open_menu(&mut empty);
        assert!(empty.query_by_label("フォルダがありません").is_some());
    }

    fn menu_scroll(h: &Harness<'_, MenuFixture>) -> (f32, egui::Rect, std::ops::Range<usize>) {
        h.ctx
            .data(|data| {
                data.get_temp(egui::Id::unique((
                    "breadcrumb_test_scroll",
                    Path::new("root"),
                )))
            })
            .unwrap()
    }

    fn menu_row(h: &Harness<'_, MenuFixture>, row: usize) -> Response {
        let path = PathBuf::from("root").join(format!("child{row:03}"));
        path_row(h, &path)
    }

    fn path_row(h: &Harness<'_, MenuFixture>, path: &Path) -> Response {
        let (id, _) = h
            .ctx
            .data(|data| {
                data.get_temp::<(egui::Id, egui::Rect)>(egui::Id::unique((
                    "breadcrumb_test_row",
                    path,
                )))
            })
            .expect("show_rows must lay out the target row in this pass");
        h.ctx.read_response(id).expect("current row response")
    }

    fn tooltip_test_style(ctx: &egui::Context) {
        ctx.global_style_mut(|style| {
            style.interaction.tooltip_delay = 1.0;
            style.interaction.tooltip_grace_time = 0.0;
        });
    }

    fn tooltip_step_at<State>(h: &mut Harness<'_, State>, time: f64) {
        // Harness defaults to 0.25 seconds per step (and one step per queued
        // event). Use explicit RawInput.time for each single-event/empty step
        // so sizing/hover settling cannot accidentally consume the delay.
        h.input_mut().time = Some(time);
        h.step();
        assert!((h.ctx.input(|input| input.time) - time).abs() < 1e-6);
    }

    fn tooltip_hover_at<State>(h: &mut Harness<'_, State>, point: egui::Pos2) -> f64 {
        let time = h.ctx.input(|input| input.time) + 0.01;
        h.hover_at(point);
        tooltip_step_at(h, time);
        // A newly opened submenu must finish its invisible sizing pass too.
        tooltip_step_at(h, time + 0.01);
        tooltip_step_at(h, time + 0.02);
        time
    }

    fn assert_tooltip_path_after_delay<State>(
        h: &mut Harness<'_, State>,
        hovered_at: f64,
        path: &Path,
    ) {
        // Popup::show uses sizing_pass(!was_open_last_frame), and Area makes
        // that pass invisible. The next pass lays out the measured tooltip;
        // a third pass checks its final width/content, not is_tooltip_open().
        for extra in [1.1, 1.11, 1.12] {
            tooltip_step_at(h, hovered_at + extra);
        }
        assert!(h.query_by_label(path.to_string_lossy().as_ref()).is_some());
    }

    #[test]
    fn breadcrumb_menu_folder_tooltip_waits_for_delay_with_submenu_open() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for truncated in [false, true] {
            let (mut h, _tx) = menu_fixture(3, false);
            tooltip_test_style(&h.ctx);
            // Keep the hovered row outside the submenu's layer; narrow-window
            // overlap/placement is covered by the existing geometry tests.
            h.set_size(egui::vec2(1600.0, 400.0));
            let name = if truncated {
                "long folder name ".repeat(12).trim_end().to_owned()
            } else {
                "short".into()
            };
            let path = PathBuf::from("root").join(&name);
            let listings = h.state_mut().listings.as_mut().unwrap();
            let BreadcrumbListingState::Ready(root) = &mut listings
                .by_dir
                .get_mut(&BreadcrumbListingKey::Dir(PathBuf::from("root")))
                .unwrap()
                .state
            else {
                panic!("ready fixture");
            };
            let previous_path = root.entries[0].path.clone();
            root.entries[0].name = name.clone();
            root.entries[0].path = path.clone();
            let mut child = listings
                .by_dir
                .remove(&BreadcrumbListingKey::Dir(previous_path.clone()))
                .unwrap();
            let BreadcrumbListingState::Ready(ready) = &mut child.state else {
                panic!("ready child fixture");
            };
            ready.entries[0].path = path.join("leaf.zip");
            listings
                .by_dir
                .insert(BreadcrumbListingKey::Dir(path.clone()), child);
            open_menu(&mut h);
            let row = path_row(&h, &path);
            let font = egui::TextStyle::Body.resolve(&h.ctx.global_style());
            let text_width = h.ctx.fonts_mut(|fonts| {
                fonts
                    .layout_no_wrap(name.clone(), font, egui::Color32::WHITE)
                    .size()
                    .x
            });
            let available =
                row.rect.width() - MENU_MARKER_WIDTH - ARROW_CELL_WIDTH - CELL_PADDING_X * 2.0;
            assert_eq!(text_width > available, truncated);
            let hovered_at = tooltip_hover_at(&mut h, row.rect.center());
            tooltip_step_at(&mut h, hovered_at + 0.5);
            assert!(
                h.query_by_label("leaf.zip").is_some(),
                "submenu must be visible"
            );
            let row = path_row(&h, &path);
            assert!(row.hovered());
            assert!(!row.is_tooltip_open());
            assert!(!egui::Tooltip::should_show_tooltip(&row, true));
            assert!(h.query_by_label(path.to_string_lossy().as_ref()).is_none());
            assert_eq!(
                h.get_by_label(&name)
                    .accesskit_node()
                    .description()
                    .as_deref(),
                path.to_str()
            );
            assert_tooltip_path_after_delay(&mut h, hovered_at, &path);
            assert!(h.query_by_label("leaf.zip").is_some());
            assert!(!egui::Tooltip::should_show_tooltip(
                &path_row(&h, &path),
                true
            ));
            assert_eq!(h.state().calls_on_ui, 0);
        }
    }

    #[test]
    fn breadcrumb_menu_leaf_tooltip_after_leaving_open_sibling_submenu() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let (mut h, _tx) = menu_fixture(3, false);
        tooltip_test_style(&h.ctx);
        h.set_size(egui::vec2(1600.0, 400.0));
        let path = PathBuf::from("root").join("child001");
        let BreadcrumbListingState::Ready(ready) = &mut h
            .state_mut()
            .listings
            .as_mut()
            .unwrap()
            .by_dir
            .get_mut(&BreadcrumbListingKey::Dir(PathBuf::from("root")))
            .unwrap()
            .state
        else {
            panic!("ready fixture");
        };
        ready.entries[1].has_submenu = false;
        open_menu(&mut h);
        let folder = menu_row(&h, 0);
        tooltip_hover_at(&mut h, folder.rect.center());
        assert!(h.query_by_label("leaf.zip").is_some());
        assert!(!egui::Tooltip::should_show_tooltip(&menu_row(&h, 0), true));

        let hovered_at = h.ctx.input(|input| input.time) + 0.01;
        h.hover_at(menu_row(&h, 1).rect.center());
        tooltip_step_at(&mut h, hovered_at);
        assert!(
            !egui::Tooltip::should_show_tooltip(&menu_row(&h, 1), true),
            "the sibling popup is still registered for this transition"
        );
        tooltip_step_at(&mut h, hovered_at + 0.5);
        assert!(!menu_row(&h, 1).is_tooltip_open());
        assert!(h.query_by_label(path.to_string_lossy().as_ref()).is_none());
        assert_tooltip_path_after_delay(&mut h, hovered_at, &path);
        assert!(menu_row(&h, 1).hovered());
        assert_eq!(h.state().calls_on_ui, 0);
    }

    #[test]
    fn breadcrumb_recursive_folder_tooltip_waits_for_delay_with_submenu_open() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let (mut h, _tx) = menu_fixture(3, false);
        tooltip_test_style(&h.ctx);
        // Leave room for all three menu layers without covering their rows.
        h.set_size(egui::vec2(1600.0, 400.0));
        let parent = PathBuf::from("root").join("child000");
        let path = parent.join("nested folder");
        let listings = h.state_mut().listings.as_mut().unwrap();
        let BreadcrumbListingState::Ready(ready) = &mut listings
            .by_dir
            .get_mut(&BreadcrumbListingKey::Dir(parent.clone()))
            .unwrap()
            .state
        else {
            panic!("ready fixture");
        };
        ready.entries = vec![BreadcrumbEntry {
            path: path.clone(),
            name: "nested folder".into(),
            has_submenu: true,
        }];
        listings.by_dir.insert(
            BreadcrumbListingKey::Dir(path.clone()),
            BreadcrumbListing {
                seen_frame: 0,
                state: BreadcrumbListingState::Ready(ReadyListing {
                    entries: vec![BreadcrumbEntry {
                        path: path.join("deep leaf.zip"),
                        name: "deep leaf.zip".into(),
                        has_submenu: false,
                    }],
                    scroll: MenuScrollState::default(),
                }),
            },
        );
        open_menu(&mut h);
        let folder = menu_row(&h, 0);
        tooltip_hover_at(&mut h, folder.rect.center());
        assert!(h.query_by_label("nested folder").is_some());
        let nested = path_row(&h, &path);
        let hovered_at = tooltip_hover_at(&mut h, nested.rect.center());
        tooltip_step_at(&mut h, hovered_at + 0.5);
        assert!(h.query_by_label("deep leaf.zip").is_some());
        assert_ne!(path_row(&h, &parent).layer_id, path_row(&h, &path).layer_id);
        let row = path_row(&h, &path);
        assert!(row.hovered());
        assert!(!row.is_tooltip_open());
        assert!(!egui::Tooltip::should_show_tooltip(&row, true));
        assert!(h.query_by_label(path.to_string_lossy().as_ref()).is_none());
        assert_tooltip_path_after_delay(&mut h, hovered_at, &path);
        assert!(h.query_by_label("deep leaf.zip").is_some());
        assert!(!egui::Tooltip::should_show_tooltip(
            &path_row(&h, &path),
            true
        ));
        assert_eq!(h.state().calls_on_ui, 0);
    }

    #[test]
    fn breadcrumb_overflow_truncated_row_tooltip_has_no_default_popup_gate() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let (mut h, _tx) = menu_fixture(0, false);
        tooltip_test_style(&h.ctx);
        let name = "long ancestor name ".repeat(12).trim_end().to_owned();
        h.state_mut().segments = ["root", name.as_str(), "another ancestor", "current"]
            .into_iter()
            .scan(PathBuf::new(), |path, name| {
                path.push(name);
                Some(BreadcrumbSegment {
                    path: path.clone(),
                    name: name.into(),
                    has_submenu: false,
                })
            })
            .collect();
        h.state_mut().listings = None;
        let path = h.state().segments[1].path.clone();
        h.run_steps(3);
        h.get_by_label("…").click();
        h.run_steps(3);
        let (id, rect) = h
            .ctx
            .data(|data| {
                data.get_temp::<(egui::Id, egui::Rect)>(egui::Id::unique((
                    "breadcrumb_test_overflow_row",
                    &path,
                )))
            })
            .unwrap();
        let font = egui::TextStyle::Body.resolve(&h.ctx.global_style());
        let text_width = h.ctx.fonts_mut(|fonts| {
            fonts
                .layout_no_wrap(name.clone(), font, egui::Color32::WHITE)
                .size()
                .x
        });
        assert!(
            text_width > rect.width(),
            "the ancestor name must be truncated"
        );
        let hovered_at = tooltip_hover_at(&mut h, rect.center());
        tooltip_step_at(&mut h, hovered_at + 0.5);
        assert!(h.query_by_label(path.to_string_lossy().as_ref()).is_none());
        assert!(!egui::Tooltip::should_show_tooltip(
            &h.ctx.read_response(id).unwrap(),
            true
        ));
        assert_tooltip_path_after_delay(&mut h, hovered_at, &path);
        let row = h.ctx.read_response(id).unwrap();
        assert!(row.hovered());
        assert!(
            egui::Tooltip::should_show_tooltip(&row, true),
            "overflow registers its popup on the strip layer, not the rows' layer"
        );
        assert_eq!(h.state().calls_on_ui, 0);
    }

    fn scroll_layout(
        h: &Harness<'_, MenuFixture>,
        dir: &Path,
    ) -> crate::test_ui::scroll_layout::ScrollLayout {
        h.ctx
            .data(|data| data.get_temp(egui::Id::unique(("breadcrumb_test_scroll_layout", dir))))
            .unwrap()
    }

    fn first_down_then_right_and_enter(
        h: &mut Harness<'_, MenuFixture>,
        dir: &Path,
        paths: &[PathBuf],
    ) {
        h.event(egui::Event::PointerGone);
        h.run_steps(3);
        h.ctx.memory_mut(|memory| {
            if let Some(id) = memory.focused() {
                memory.surrender_focus(id);
            }
        });
        assert!(h.ctx.memory(|memory| memory.focused()).is_none());
        let (offset, clip, range): (f32, egui::Rect, std::ops::Range<usize>) = h
            .ctx
            .data(|data| data.get_temp(egui::Id::unique(("breadcrumb_test_scroll", dir))))
            .unwrap();
        assert!(offset > 0.0 && range.end == paths.len());
        assert!(
            range
                .clone()
                .any(|row| path_row(h, &paths[row]).rect.bottom() <= clip.top()),
            "the unfocused menu must lay out clipped overscan above the viewport"
        );
        for row in range.clone() {
            let response = path_row(h, &paths[row]);
            if !response.rect.intersect(clip).is_positive() {
                assert!(!response.sense.is_focusable());
            }
        }
        h.key_press(Key::ArrowDown);
        h.step();
        h.run_steps(3);
        let focused = range
            .clone()
            .find(|&row| path_row(h, &paths[row]).has_focus())
            .expect("first Down must focus a menu row");
        let response = path_row(h, &paths[focused]);
        assert!(
            response
                .rect
                .intersect(scroll_layout(h, dir).inner)
                .is_positive(),
            "initial keyboard entry must be visible"
        );
        h.key_press(Key::ArrowRight);
        h.step();
        h.run_steps(6);
        assert!(
            h.query_by_label("leaf.zip").is_some(),
            "Right must enter the visible folder's child menu"
        );
        let leaf = paths[focused].join("leaf.zip");
        assert!(path_row(h, &leaf).has_focus());
        h.key_press(Key::ArrowLeft);
        h.step();
        h.run_steps(4);
        assert!(path_row(h, &paths[focused]).has_focus());
        assert!(
            path_row(h, &paths[focused])
                .rect
                .intersect(scroll_layout(h, dir).inner)
                .is_positive()
        );
        h.key_press(Key::Enter);
        h.step();
        h.run_steps(3);
        assert_eq!(h.state().picked, [paths[focused].clone()]);
        assert!(!egui::Popup::is_any_open(&h.ctx));
        assert_eq!(h.state().calls_on_ui, 0);
    }

    #[test]
    fn breadcrumb_menu_first_down_at_end_enters_a_visible_row_then_right_and_enter() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let (mut h, tx) = menu_fixture_at(60, true, Some(59), 400.0);
        h.set_size(egui::vec2(1093.0, 400.0));
        h.run_steps(3);
        open_menu(&mut h);
        tx.send(Ok(menu_children(60))).unwrap();
        h.run_steps(6);
        let paths: Vec<_> = menu_children(60)
            .into_iter()
            .map(|entry| entry.path)
            .collect();
        first_down_then_right_and_enter(&mut h, Path::new("root"), &paths);
    }

    fn inject_scrolled_submenu(
        h: &mut Harness<'_, MenuFixture>,
    ) -> (
        PathBuf,
        Vec<BreadcrumbEntry>,
        mpsc::Sender<Result<Vec<BreadcrumbEntry>, String>>,
    ) {
        let parent = PathBuf::from("root").join("child002");
        h.state_mut().segments[1].has_submenu = true;
        h.state_mut().segments.push(BreadcrumbSegment {
            path: parent.join("grand059"),
            name: "grand059".into(),
            has_submenu: true,
        });
        let entries: Vec<_> = (0..60)
            .map(|row| BreadcrumbEntry {
                path: parent.join(format!("grand{row:03}")),
                name: format!("grand{row:03}"),
                has_submenu: true,
            })
            .collect();
        let (tx, rx) = mpsc::channel();
        let listings = h.state_mut().listings.as_mut().unwrap();
        for entry in &entries {
            listings.by_dir.insert(
                BreadcrumbListingKey::Dir(entry.path.clone()),
                BreadcrumbListing {
                    seen_frame: 0,
                    state: BreadcrumbListingState::Ready(ReadyListing {
                        entries: vec![BreadcrumbEntry {
                            path: entry.path.join("leaf.zip"),
                            name: "leaf.zip".into(),
                            has_submenu: false,
                        }],
                        scroll: MenuScrollState::default(),
                    }),
                },
            );
        }
        listings
            .by_dir
            .get_mut(&BreadcrumbListingKey::Dir(parent.clone()))
            .unwrap()
            .state = BreadcrumbListingState::Pending {
            cancel: Arc::new(AtomicBool::new(false)),
            rx,
        };
        (parent, entries, tx)
    }

    #[test]
    fn breadcrumb_submenu_first_down_at_end_enters_a_visible_row_then_right_and_enter() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let (mut h, _tx) = menu_fixture_at(3, false, Some(2), 400.0);
        h.set_size(egui::vec2(1093.0, 400.0));
        let (parent, entries, tx) = inject_scrolled_submenu(&mut h);
        h.run_steps(3);
        open_menu(&mut h);
        h.hover_at(menu_row(&h, 2).rect.center());
        h.run_steps(4);
        assert!(h.query_by_label("読み込み中…").is_some());
        let paths: Vec<_> = entries.iter().map(|entry| entry.path.clone()).collect();
        tx.send(Ok(entries)).unwrap();
        h.run_steps(6);
        first_down_then_right_and_enter(&mut h, &parent, &paths);
    }

    fn assert_menu_frame_geometry(
        h: &Harness<'_, MenuFixture>,
        dir: &Path,
        popup: egui::Id,
        fits: bool,
        bottom: f32,
    ) {
        use crate::test_ui::scroll_layout::HeightExpectation;
        let layout = scroll_layout(h, dir);
        let bounds = h.ctx.content_rect();
        let tolerance = 1.0 / h.ctx.pixels_per_point();
        assert!(h.ctx.memory(|memory| {
            memory
                .areas()
                .is_visible(&egui::LayerId::new(egui::Order::Foreground, popup))
        }));
        layout.assert_height(
            if fits {
                HeightExpectation::Fits
            } else {
                HeightExpectation::Scrolls
            },
            bounds,
            h.ctx.pixels_per_point(),
        );
        let area = egui::AreaState::load(&h.ctx, popup).unwrap().rect();
        let frame = egui::Frame::popup(&h.ctx.global_style());
        assert!(
            bounds.expand(tolerance).contains_rect(area),
            "popup must remain inside its viewport: {area:?}"
        );
        assert!((layout.inner.top() - area.top() - frame.total_margin().top).abs() <= tolerance);
        assert!(
            (layout.inner.bottom() + frame.total_margin().bottom - area.bottom()).abs()
                <= tolerance
        );
        if fits {
            assert!((layout.content.y - layout.inner.height()).abs() <= tolerance);
        } else {
            assert!(
                (area.bottom() - bottom).abs() <= tolerance,
                "many rows must reach their anchor/viewport limit including the frame"
            );
        }
    }

    fn assert_menu_geometry_is_stable(
        h: &mut Harness<'_, MenuFixture>,
        dir: &Path,
        popup: egui::Id,
    ) {
        let initial = scroll_layout(h, dir);
        let area = egui::AreaState::load(&h.ctx, popup).unwrap().rect();
        for _ in 0..8 {
            h.run_steps(1);
            assert!(h.ctx.memory(|memory| {
                memory
                    .areas()
                    .is_visible(&egui::LayerId::new(egui::Order::Foreground, popup))
            }));
            let after = scroll_layout(h, dir);
            assert_eq!(
                after.inner, initial.inner,
                "viewport must not oscillate between aligns"
            );
            assert_eq!(after.content, initial.content);
            assert_eq!(egui::AreaState::load(&h.ctx, popup).unwrap().rect(), area);
            assert!(
                !h.ctx.has_requested_repaint(),
                "settled menus must stop repainting"
            );
        }
    }

    #[test]
    fn breadcrumb_menu_height_fits_content_or_viewport_and_stabilizes_near_bottom() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        // Many/few rows and a deliberately cut last row. Even at a low bar,
        // top-level menus use only the space below it (four rows may scroll).
        for (height, count, bar_top) in [
            (140.5, 60, 0.0),
            (900.0, 60, 0.0),
            (900.0, 4, 0.0),
            (900.0, 60, 800.0),
            (900.0, 4, 800.0),
        ] {
            let (mut h, _tx) = menu_fixture_at(count, false, None, height);
            h.ctx.global_style_mut(|style| style.animation_time = 0.0);
            h.state_mut().bar_top = bar_top;
            h.run_steps(3);
            let popup = children_popup_id(Path::new("root"));
            egui::Popup::open_id(&h.ctx, popup);
            h.run_steps(8);
            assert_menu_frame_geometry(
                &h,
                Path::new("root"),
                popup,
                count == 4 && bar_top == 0.0,
                h.ctx.content_rect().bottom(),
            );
            assert!(
                egui::AreaState::load(&h.ctx, popup).unwrap().rect().top()
                    >= h.get_by_label("子の場所: root").rect().bottom()
            );
            if height == 140.5 {
                let (_, viewport, mut range) = menu_scroll(&h);
                assert!(
                    range.any(|row| {
                        let rect = menu_row(&h, row).rect;
                        rect.top() < viewport.bottom() && rect.bottom() > viewport.bottom()
                    }),
                    "a partial final row is allowed rather than rounding the viewport down"
                );
            }
            assert_menu_geometry_is_stable(&mut h, Path::new("root"), popup);
            assert_eq!(h.state().calls_on_ui, 0);
        }
    }

    #[test]
    fn breadcrumb_submenu_first_row_and_gap_match_native_in_scrolling_parent() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let (mut h, _tx) = menu_fixture_at(60, false, None, 360.0);
        h.set_size(egui::vec2(1100.0, 360.0));
        h.ctx.global_style_mut(|style| style.animation_time = 0.0);
        h.run_steps(3);
        open_menu(&mut h);
        let parent_layout = scroll_layout(&h, Path::new("root"));
        assert!(parent_layout.content.y > parent_layout.inner.height());
        let row = menu_row(&h, 0);
        h.hover_at(row.rect.center());
        h.run_steps(1);
        h.event(egui::Event::PointerGone);
        h.run_steps(8);
        let parent = PathBuf::from("root").join("child000");
        let leaf = path_row(&h, &parent.join("leaf.zip"));
        let popup = egui::containers::menu::SubMenu::id_from_widget_id(row.id);
        let area = egui::AreaState::load(&h.ctx, popup).unwrap().rect();
        let tolerance = 1.0 / h.ctx.pixels_per_point();
        let frame = egui::Frame::menu(&h.ctx.global_style()).total_margin();
        let native_gap =
            frame.sum().x * 0.5 + egui::containers::menu::MenuConfig::default().submenu_gap;
        assert!((leaf.rect.top() - row.rect.top()).abs() <= tolerance);
        assert!(
            (area.left() - row.interact_rect.right() - native_gap).abs() <= tolerance,
            "a parent's scrollbar must not add to the native submenu gap"
        );
        assert!(h.ctx.content_rect().contains_rect(area));
        assert_menu_geometry_is_stable(&mut h, &parent, popup);
    }

    #[test]
    fn breadcrumb_submenu_height_near_bottom_uses_native_placement_and_stabilizes() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        // Two rows need no shift; four and twenty fit only after shifting;
        // sixty exceed the window and use its full height with scrolling.
        for count in [2, 4, 20, 60] {
            let (mut h, parent, popup) = open_submenu_near_bottom(1100.0, 730.0, count, 0.0);
            assert!(menu_row(&h, 2).rect.top() > h.ctx.content_rect().height() * 0.8);
            assert_submenu_geometry(&h, &parent, popup, false);
            assert_menu_geometry_is_stable(&mut h, &parent, popup);
        }
    }

    fn pad_root_name(h: &mut Harness<'_, MenuFixture>, target_width: f32) {
        if target_width == 0.0 {
            return;
        }
        let style = h.ctx.global_style();
        let font = egui::TextStyle::Body.resolve(&style);
        let unit_width = h.ctx.fonts_mut(|fonts| {
            fonts
                .layout_no_wrap("root ".into(), font, style.visuals.text_color())
                .size()
                .x
        });
        h.state_mut().segments[0].name =
            "root ".repeat((target_width / unit_width).ceil() as usize);
    }

    fn open_submenu_near_bottom(
        width: f32,
        bar_top: f32,
        count: usize,
        root_name_width: f32,
    ) -> (Harness<'static, MenuFixture>, PathBuf, egui::Id) {
        let (mut h, _tx) = menu_fixture_at(3, false, Some(2), 900.0);
        h.set_size(egui::vec2(width, 900.0));
        h.ctx.global_style_mut(|style| style.animation_time = 0.0);
        h.state_mut().bar_top = bar_top;
        let (parent, mut entries, tx) = inject_scrolled_submenu(&mut h);
        entries.truncate(count);
        let current = entries.last().unwrap();
        let segment = h.state_mut().segments.last_mut().unwrap();
        segment.path = current.path.clone();
        segment.name = current.name.clone();
        tx.send(Ok(entries)).unwrap();
        h.run_steps(3);
        pad_root_name(&mut h, root_name_width);
        h.run_steps(3);
        let label = format!("子の場所: {}", h.state().segments[0].name);
        h.get_by_label(&label).click();
        h.run_steps(6);
        let row = menu_row(&h, 2);
        h.hover_at(row.rect.center());
        h.run_steps(1); // Open, then remove the pointer before it can hover a child row.
        h.event(egui::Event::PointerGone);
        h.run_steps(12);
        (
            h,
            parent,
            egui::containers::menu::SubMenu::id_from_widget_id(row.id),
        )
    }

    fn assert_submenu_geometry(
        h: &Harness<'_, MenuFixture>,
        parent: &Path,
        popup: egui::Id,
        narrow: bool,
    ) {
        let row = menu_row(h, 2);
        let bounds = h.ctx.content_rect();
        let tolerance = 1.0 / h.ctx.pixels_per_point();
        let frame = egui::Frame::popup(&h.ctx.global_style()).total_margin();
        let layout = scroll_layout(h, parent);
        let max_height = bounds.height() - frame.sum().y;
        let scrolling = layout.content.y > max_height + tolerance;
        layout.assert_height(
            if scrolling {
                crate::test_ui::scroll_layout::HeightExpectation::Scrolls
            } else {
                crate::test_ui::scroll_layout::HeightExpectation::Fits
            },
            bounds,
            h.ctx.pixels_per_point(),
        );
        let expected_height = layout.content.y.min(max_height);
        let outer_height = expected_height + frame.sum().y;
        let native_top = row.interact_rect.top() - frame.sum().y * 0.5;
        let expected_top = native_top
            .min(bounds.bottom() - outer_height)
            .max(bounds.top());
        let area = egui::AreaState::load(&h.ctx, popup).unwrap().rect();
        assert!((layout.inner.height() - expected_height).abs() <= tolerance);
        assert!((area.height() - outer_height).abs() <= tolerance);
        assert!(
            (area.top() - expected_top).abs() <= tolerance,
            "shift only by overflow: area={area:?}, row={:?}",
            row.rect
        );
        assert!((layout.inner.top() - area.top() - frame.top).abs() <= tolerance);
        assert!((layout.inner.bottom() + frame.bottom - area.bottom()).abs() <= tolerance);
        assert!(bounds.expand(tolerance).contains_rect(area));
        let parent_area = egui::AreaState::load(&h.ctx, children_popup_id(Path::new("root")))
            .unwrap()
            .rect();
        if narrow {
            let name_start = row.rect.left() + MENU_MARKER_WIDTH + CELL_PADDING_X;
            let keep_to =
                (name_start + row.rect.height() - MENU_PADDING_Y * 2.0).min(row.rect.right());
            assert!((area.right() - bounds.right()).abs() <= tolerance);
            assert!(
                area.left() >= keep_to - tolerance,
                "the parent name start must remain visible: {area:?}, row={:?}",
                row.rect
            );
            assert!(
                area.intersects(row.rect),
                "exercise the narrow overlap rule"
            );
        } else {
            assert!(
                area.left() >= parent_area.right() - tolerance
                    || area.right() <= parent_area.left() + tolerance,
                "submenu must be beside its parent: {area:?}, parent={parent_area:?}"
            );
            assert!(!area.intersects(row.rect));
            if native_top + outer_height <= bounds.bottom() {
                assert!(
                    (layout.inner.top() - row.rect.top()).abs() <= tolerance,
                    "without overflow the first child row must align with its parent"
                );
            }
            let native_gap =
                frame.sum().x * 0.5 + egui::containers::menu::MenuConfig::default().submenu_gap;
            let actual_gap = if area.left() >= row.interact_rect.right() {
                area.left() - row.interact_rect.right()
            } else {
                row.interact_rect.left() - area.right()
            };
            assert!(
                (actual_gap - native_gap).abs() <= tolerance,
                "the horizontal gap must equal default SubMenu's gap"
            );
        }
        assert_eq!(h.state().calls_on_ui, 0);
    }

    #[test]
    fn breadcrumb_submenu_narrow_window_pins_right_and_preserves_name_start() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for root_name_width in [0.0, 200.0] {
            let (mut h, parent, popup) =
                open_submenu_near_bottom(640.0, 730.0, 60, root_name_width);
            let parent_area = egui::AreaState::load(&h.ctx, children_popup_id(Path::new("root")))
                .unwrap()
                .rect();
            let normal_width = MENU_MAX_WIDTH
                + egui::Frame::popup(&h.ctx.global_style())
                    .total_margin()
                    .sum()
                    .x;
            assert!(parent_area.right() + normal_width > h.ctx.content_rect().right());
            assert!(parent_area.left() - normal_width < h.ctx.content_rect().left());
            assert_submenu_geometry(&h, &parent, popup, true);
            if root_name_width > 0.0 {
                assert!(
                    egui::AreaState::load(&h.ctx, popup).unwrap().rect().width() < normal_width,
                    "this anchor must require reducing the child width"
                );
            }
            assert_menu_geometry_is_stable(&mut h, &parent, popup);
        }
    }

    #[test]
    fn breadcrumb_submenu_uses_left_side_when_right_has_no_room() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let (mut h, parent, popup) = open_submenu_near_bottom(1100.0, 730.0, 60, 600.0);
        let parent_area = egui::AreaState::load(&h.ctx, children_popup_id(Path::new("root")))
            .unwrap()
            .rect();
        let child = egui::AreaState::load(&h.ctx, popup).unwrap().rect();
        assert!(parent_area.right() + child.width() > h.ctx.content_rect().right());
        assert!(parent_area.left() - child.width() > h.ctx.content_rect().left());
        assert!(child.right() <= parent_area.left());
        assert_submenu_geometry(&h, &parent, popup, false);
        assert_menu_geometry_is_stable(&mut h, &parent, popup);
        // A cached 900pt height must not prevent choosing left after shrinking.
        h.set_size(egui::vec2(1100.0, 860.0));
        h.run_steps(12);
        assert!(egui::AreaState::load(&h.ctx, popup).unwrap().rect().right() <= parent_area.left());
        assert_submenu_geometry(&h, &parent, popup, false);
        assert_menu_geometry_is_stable(&mut h, &parent, popup);
    }

    #[test]
    fn breadcrumb_submenu_resize_while_open_recomputes_side_placement_and_stops_repainting() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let (mut h, parent, popup) = open_submenu_near_bottom(1100.0, 500.0, 60, 0.0);
        assert_submenu_geometry(&h, &parent, popup, false);
        assert_menu_geometry_is_stable(&mut h, &parent, popup);
        let before = scroll_layout(&h, &parent).inner;
        let before_width = egui::AreaState::load(&h.ctx, popup).unwrap().rect().width();
        h.set_size(egui::vec2(500.0, 660.0));
        h.run_steps(12);
        assert!(scroll_layout(&h, &parent).inner.height() < before.height());
        assert!(egui::AreaState::load(&h.ctx, popup).unwrap().rect().width() < before_width);
        assert_submenu_geometry(&h, &parent, popup, true);
        assert_menu_geometry_is_stable(&mut h, &parent, popup);
    }

    fn assert_menu_height(h: &Harness<'_, MenuFixture>, expected: f32) {
        let (_, viewport, _) = menu_scroll(h);
        let tolerance = 1.0 / h.ctx.pixels_per_point();
        assert!(
            (viewport.height() - expected).abs() <= tolerance,
            "viewport must reach its content/max-height budget: actual={}, expected={expected}",
            viewport.height(),
        );
    }

    fn assert_top_level_menu_below_bar_for_eight_passes(
        h: &mut Harness<'_, MenuFixture>,
        popup: egui::Id,
        button: &str,
        viewport: impl Fn(&Harness<'_, MenuFixture>) -> egui::Rect,
    ) {
        let initial_area = egui::AreaState::load(&h.ctx, popup).unwrap().rect();
        let initial_viewport = viewport(h);
        for _ in 0..8 {
            h.run_steps(1);
            let bounds = h.ctx.content_rect();
            let tolerance = 1.0 / h.ctx.pixels_per_point();
            let frame = egui::Frame::popup(&h.ctx.global_style()).total_margin();
            let bar_bottom = h.get_by_label(button).rect().bottom();
            let area = egui::AreaState::load(&h.ctx, popup).unwrap().rect();
            let clip = viewport(h);
            assert!(egui::Popup::is_id_open(&h.ctx, popup));
            assert!(
                area.top() >= bar_bottom - tolerance,
                "menu must not cover the bar: {area:?}"
            );
            assert!((area.top() - bar_bottom).abs() <= tolerance);
            assert!((clip.top() - bar_bottom - frame.top).abs() <= tolerance);
            assert!(clip.bottom() <= bounds.bottom() - frame.bottom + tolerance);
            assert!((clip.bottom() + frame.bottom - bounds.bottom()).abs() <= tolerance);
            assert!(bounds.expand(tolerance).contains_rect(area));
            assert_eq!(area, initial_area, "downward placement must be stable");
            assert_eq!(clip, initial_viewport);
            assert!(
                !h.ctx.has_requested_repaint(),
                "settled top-level menus must stop repainting"
            );
        }
        assert_eq!(h.state().calls_on_ui, 0);
    }

    #[test]
    fn breadcrumb_menu_ready_in_short_window_stays_below_bar_for_eight_passes() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let (mut h, _tx) = menu_fixture_at(60, false, None, 360.0);
        h.ctx.global_style_mut(|style| style.animation_time = 0.0);
        h.run_steps(3);
        open_menu(&mut h); // Ready on the initial sizing pass, with real click input.
        h.event(egui::Event::PointerGone);
        h.run_steps(8);
        assert!(h.query_by_label("読み込み中…").is_none());
        assert!(h.query_by_label("child000").is_some());
        scroll_layout(&h, Path::new("root")).assert_height(
            crate::test_ui::scroll_layout::HeightExpectation::Scrolls,
            h.ctx.content_rect(),
            h.ctx.pixels_per_point(),
        );
        assert_top_level_menu_below_bar_for_eight_passes(
            &mut h,
            children_popup_id(Path::new("root")),
            "子の場所: root",
            |h| menu_scroll(h).1,
        );
        let before = menu_scroll(&h).1;
        h.set_size(egui::vec2(500.0, 240.0));
        h.run_steps(8);
        assert!(menu_scroll(&h).1.height() < before.height());
        assert_top_level_menu_below_bar_for_eight_passes(
            &mut h,
            children_popup_id(Path::new("root")),
            "子の場所: root",
            |h| menu_scroll(h).1,
        );
    }

    #[test]
    fn breadcrumb_menu_pending_adoption_requests_layout_then_stops_repainting() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let (mut h, tx) = menu_fixture_at(60, true, None, 360.0);
        h.ctx.global_style_mut(|style| style.animation_time = 0.0);
        h.run_steps(3);
        open_menu(&mut h);
        h.event(egui::Event::PointerGone);
        h.run_steps(8);
        assert!(h.query_by_label("読み込み中…").is_some());
        assert!(!h.ctx.has_requested_repaint());
        tx.send(Ok(menu_children(60))).unwrap();
        h.step();
        assert!(
            h.ctx.has_requested_repaint(),
            "adoption needs the next popup layout at its new size"
        );
        h.run_steps(8);
        assert!(h.query_by_label("読み込み中…").is_none());
        assert_top_level_menu_below_bar_for_eight_passes(
            &mut h,
            children_popup_id(Path::new("root")),
            "子の場所: root",
            |h| menu_scroll(h).1,
        );
    }

    #[test]
    fn breadcrumb_overflow_ready_in_short_window_stays_below_bar_for_eight_passes() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let (mut h, _tx) = menu_fixture_at(0, false, None, 360.0);
        h.ctx.global_style_mut(|style| style.animation_time = 0.0);
        h.state_mut().segments = (0..60)
            .map(|row| BreadcrumbSegment {
                path: PathBuf::from(format!("ancestor{row:03}")),
                name: format!("long ancestor {row:03}"),
                has_submenu: false,
            })
            .collect();
        h.run_steps(3);
        h.get_by_label("…").click();
        h.event(egui::Event::PointerGone);
        h.run_steps(8);
        assert!(h.query_by_label("long ancestor 000").is_some());
        let layout = h
            .ctx
            .data(|data| {
                data.get_temp::<crate::test_ui::scroll_layout::ScrollLayout>(egui::Id::unique(
                    "breadcrumb_test_overflow_layout",
                ))
            })
            .unwrap();
        layout.assert_height(
            crate::test_ui::scroll_layout::HeightExpectation::Scrolls,
            h.ctx.content_rect(),
            h.ctx.pixels_per_point(),
        );
        let viewport = |h: &Harness<'_, MenuFixture>| {
            let (_, viewport, _) = h
                .ctx
                .data(|data| {
                    data.get_temp::<(f32, egui::Rect, std::ops::Range<usize>)>(egui::Id::unique(
                        "breadcrumb_test_overflow_scroll",
                    ))
                })
                .unwrap();
            viewport
        };
        assert_top_level_menu_below_bar_for_eight_passes(
            &mut h,
            overflow_popup_id(),
            "…",
            viewport,
        );
        let before = viewport(&h);
        h.set_size(egui::vec2(500.0, 240.0));
        h.run_steps(8);
        assert!(viewport(&h).height() < before.height());
        assert_top_level_menu_below_bar_for_eight_passes(
            &mut h,
            overflow_popup_id(),
            "…",
            viewport,
        );
    }

    #[test]
    fn breadcrumb_menu_row_stride_matches_buttons_at_fractional_scales() {
        for monospace in [false, true] {
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(640.0, 400.0))
                .build_ui(move |ui| {
                    menu_config(ui).style.apply(ui.style_mut());
                    let text = |label: &str| -> egui::WidgetText {
                        if monospace {
                            egui::RichText::new(label).monospace().into()
                        } else {
                            label.into()
                        }
                    };
                    let row_height = menu_row_height(ui, text(""));
                    let stride = row_height + ui.spacing().item_spacing.y;
                    let mut rects = Vec::new();
                    let output = menu_scroll_area(ui, 4, row_height, ui.available_height())
                        .show_rows(ui, row_height, 4, |ui, visible| {
                            for row in visible {
                                let response = if monospace {
                                    ui.add_sized(
                                        [ui.available_width(), row_height],
                                        egui::Button::selectable(
                                            false,
                                            text(&format!("row {row}")),
                                        )
                                        .min_size(egui::vec2(0.0, row_height)),
                                    )
                                } else {
                                    super::menu_row(
                                        ui,
                                        text(&format!("row {row}")),
                                        Some(false),
                                        false,
                                        row_height,
                                    )
                                };
                                rects.push(response.rect);
                            }
                        });
                    assert_eq!(rects.len(), 4);
                    for rect in &rects {
                        assert!((rect.height() - row_height).abs() < 0.01);
                        assert!(output.inner_rect.expand(0.01).contains_rect(*rect));
                    }
                    for pair in rects.windows(2) {
                        assert!((pair[1].top() - pair[0].top() - stride).abs() < 0.01);
                    }
                });
            for zoom in [1.0, 1.25, 1.5, 1.75, 2.0] {
                h.ctx.set_zoom_factor(zoom);
                h.set_size(egui::vec2(640.0, 400.0) / zoom);
                h.run_steps(3);
                crate::test_ui::assert_zoomed_logical_viewport(
                    &h.ctx,
                    egui::vec2(640.0, 400.0) / zoom,
                    1.0,
                    zoom,
                );
            }
        }
    }

    #[test]
    fn breadcrumb_menu_pending_to_four_rows_shows_every_row_without_scrolling() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let (mut h, tx) = menu_fixture_at(4, true, None, 400.0);
        open_menu(&mut h);
        assert!(h.query_by_label("読み込み中…").is_some());
        assert!(h.query_by_label("child000").is_none());
        tx.send(Ok(menu_children(4))).unwrap();
        h.run_steps(5);
        let (offset, viewport, rows) = menu_scroll(&h);
        assert_eq!(offset, 0.0);
        assert_eq!(rows, 0..4);
        let first = menu_row(&h, 0).rect;
        let last = menu_row(&h, 3).rect;
        let required = last.bottom() - first.top();
        assert!(
            viewport.height() + 0.01 >= required,
            "all four rows must fit: {viewport:?}, required={required}"
        );
        for row in 0..4 {
            assert!(viewport.expand(0.01).contains_rect(menu_row(&h, row).rect));
        }
        assert!(h.query_by_role(egui::accesskit::Role::ScrollBar).is_none());
        assert_eq!(h.state().calls_on_ui, 0);
    }

    #[test]
    fn breadcrumb_menu_pending_to_many_rows_grows_to_max_height() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let (mut h, tx) = menu_fixture_at(60, true, None, 1000.0);
        open_menu(&mut h);
        assert!(h.query_by_label("読み込み中…").is_some());
        tx.send(Ok(menu_children(60))).unwrap();
        h.run_steps(5);
        let viewport = menu_scroll(&h).1;
        let frame_bottom = egui::Frame::popup(&h.ctx.global_style())
            .total_margin()
            .bottom;
        let expected = h.ctx.content_rect().bottom() - viewport.top() - frame_bottom;
        assert!(expected > h.ctx.global_style().spacing.default_area_size.y);
        assert_menu_height(&h, expected);
        assert_eq!(menu_scroll(&h).0, 0.0);
        assert!(h.query_by_role(egui::accesskit::Role::ScrollBar).is_some());
    }

    #[test]
    fn breadcrumb_overflow_many_rows_in_tall_window_reaches_max_height() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let (mut h, _tx) = menu_fixture_at(0, false, None, 1000.0);
        h.state_mut().segments = (0..60)
            .map(|row| BreadcrumbSegment {
                path: PathBuf::from(format!("ancestor{row:03}")),
                name: format!("long ancestor {row:03}"),
                has_submenu: false,
            })
            .collect();
        h.run_steps(3);
        h.get_by_label("…").click();
        h.run_steps(5);
        let (offset, viewport, rows) = h
            .ctx
            .data(|data| {
                data.get_temp::<(f32, egui::Rect, std::ops::Range<usize>)>(egui::Id::unique(
                    "breadcrumb_test_overflow_scroll",
                ))
            })
            .unwrap();
        let frame_bottom = egui::Frame::popup(&h.ctx.global_style())
            .total_margin()
            .bottom;
        let expected = h.ctx.content_rect().bottom() - viewport.top() - frame_bottom;
        assert!(expected > h.ctx.global_style().spacing.default_area_size.y);
        assert_eq!(offset, 0.0);
        assert!(
            rows.end < 55,
            "many ancestors must remain below the viewport"
        );
        assert!(
            (viewport.height() - expected).abs() <= 1.0 / h.ctx.pixels_per_point(),
            "overflow viewport={}, expected={expected}",
            viewport.height()
        );
    }

    fn click_menu_at(h: &mut Harness<'_, MenuFixture>, point: egui::Pos2) {
        assert!(h.get_by_label("子の場所: root").rect().contains(point));
        h.hover_at(point);
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton {
                pos: point,
                button: PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            h.step();
        }
        h.run_steps(3);
        assert!(egui::Popup::is_id_open(
            &h.ctx,
            children_popup_id(Path::new("root"))
        ));
        assert_eq!(h.ctx.pointer_hover_pos(), Some(point));
    }

    fn assert_no_child_menu(h: &Harness<'_, MenuFixture>) {
        assert!(
            h.query_by_label("leaf.zip").is_none(),
            "no child listing may be drawn while the pointer stays on the breadcrumb arrow"
        );
        for row in menu_scroll(h).2 {
            let id = egui::containers::menu::SubMenu::id_from_widget_id(menu_row(h, row).id);
            assert!(
                !h.ctx.memory(|memory| memory
                    .areas()
                    .is_visible(&egui::LayerId::new(egui::Order::Foreground, id))),
                "unexpected submenu Area for row {row}"
            );
        }
    }

    fn assert_clipped_row_contains_arrow_pointer(h: &Harness<'_, MenuFixture>, point: egui::Pos2) {
        let (offset, viewport, rows) = menu_scroll(h);
        assert!(
            offset > 0.0,
            "the current child must reveal the end of the list"
        );
        assert!(!viewport.contains(point));
        assert!(h.get_by_label("子の場所: root").rect().contains(point));
        assert!(
            rows.clone().any(|row| {
                let response = menu_row(h, row);
                response.rect.bottom() <= viewport.top()
                    && response.rect.contains(point)
                    && !response.interact_rect.contains(point)
            }),
            "show_rows must lay out a wholly clipped row over the arrow: pointer={point:?}, viewport={viewport:?}, rows={rows:?}"
        );
    }

    fn reopen_scrolled_menu_without_pointer_move(move_location: bool) {
        let (mut h, tx) = menu_fixture_at(60, true, Some(59), 400.0);
        h.set_size(egui::vec2(1093.0, 400.0));
        h.run_steps(3);
        let arrow = h.get_by_label("子の場所: root").rect();
        click_menu_at(&mut h, arrow.center());
        assert!(h.query_by_label("読み込み中…").is_some());
        tx.send(Ok(menu_children(60))).unwrap();
        h.run_steps(5);
        let (_, viewport, rows) = menu_scroll(&h);
        // Pick an actual overlap, rather than guessing which row sits over
        // the arrow at this font/DPI and after the stage-2 height correction.
        let point = rows
            .clone()
            .find_map(|row| {
                let rect = menu_row(&h, row).rect;
                let overlap = rect.intersect(arrow);
                (rect.bottom() <= viewport.top() && overlap.is_positive()).then(|| overlap.center())
            })
            .expect("a wholly clipped overscan row must overlap the breadcrumb arrow");
        let visible = rows
            .clone()
            .find(|&row| viewport.contains_rect(menu_row(&h, row).rect))
            .unwrap();
        h.hover_at(menu_row(&h, visible).rect.center());
        h.run_steps(5);
        assert!(
            h.query_by_label("leaf.zip").is_some(),
            "first open must really hover-open a submenu"
        );
        h.key_press(Key::Escape);
        h.step();
        h.run_steps(3);
        assert!(!egui::Popup::is_any_open(&h.ctx));
        assert!(h.query_by_label("leaf.zip").is_none());
        let pass = h.ctx.cumulative_pass_nr();
        cleanup(&mut h.state_mut().listings, pass);
        assert!(
            h.state().listings.is_none(),
            "the previous chain must be retired"
        );
        if move_location {
            h.state_mut().segments[1] = BreadcrumbSegment {
                path: PathBuf::from("root").join("child058"),
                name: "child058".into(),
                has_submenu: false,
            };
        }
        let (listings, tx) = menu_listings(60, true);
        h.state_mut().listings = Some(listings);
        h.run_steps(2);
        click_menu_at(&mut h, point);
        assert!(h.query_by_label("読み込み中…").is_some());
        tx.send(Ok(menu_children(60))).unwrap();
        h.run_steps(5);
        assert_eq!(h.ctx.pointer_hover_pos(), Some(point));
        assert_clipped_row_contains_arrow_pointer(&h, point);
        assert_no_child_menu(&h);
        assert_eq!(h.state().calls_on_ui, 0);
    }

    #[test]
    fn breadcrumb_menu_reopen_on_arrow_does_not_open_clipped_row_submenu() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        reopen_scrolled_menu_without_pointer_move(false);
    }

    #[test]
    fn breadcrumb_menu_location_move_then_reopen_on_arrow_has_no_submenu() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        reopen_scrolled_menu_without_pointer_move(true);
    }

    #[test]
    fn breadcrumb_menu_hover_visible_and_partly_visible_rows_opens_submenu() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        for partial in [false, true] {
            let (mut h, _tx) = menu_fixture_at(60, false, None, 400.0);
            h.set_size(egui::vec2(1093.0, 400.0));
            h.run_steps(3);
            open_menu(&mut h);
            if partial {
                let BreadcrumbListingState::Ready(ready) = &mut h
                    .state_mut()
                    .listings
                    .as_mut()
                    .unwrap()
                    .by_dir
                    .get_mut(&BreadcrumbListingKey::Dir(PathBuf::from("root")))
                    .unwrap()
                    .state
                else {
                    panic!("ready fixture");
                };
                ready.scroll.scroll_offset = Some(8.0);
                h.run_steps(3);
            }
            let (_, viewport, _) = menu_scroll(&h);
            let row = menu_row(&h, 0);
            let visible = row.rect.intersect(viewport).intersect(row.interact_rect);
            assert!(visible.is_positive());
            if partial {
                assert!(row.rect.top() < viewport.top());
                assert!(visible.height() < row.rect.height());
            } else {
                assert!(viewport.contains_rect(row.rect));
            }
            let point = visible.center();
            assert_eq!(h.ctx.layer_id_at(point), Some(row.layer_id));
            h.hover_at(point);
            h.run_steps(5);
            assert!(
                h.query_by_label("leaf.zip").is_some(),
                "visible part must still hover-open a submenu (partial={partial})"
            );
            let id = egui::containers::menu::SubMenu::id_from_widget_id(row.id);
            assert!(h.ctx.memory(|memory| {
                memory
                    .areas()
                    .is_visible(&egui::LayerId::new(egui::Order::Foreground, id))
            }));
            assert!(h.state().picked.is_empty());
        }
    }

    #[test]
    fn breadcrumb_menu_adoption_reveals_current_once_then_preserves_user_scroll() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let (mut h, _tx) = menu_fixture(80, true);
        // Keep the hovered submenu beside its parent, so the wheel below is
        // deliberately delivered to the parent rather than an overlapping child.
        h.set_size(egui::vec2(1093.0, 614.0));
        h.step();
        h.state_mut().segments.push(BreadcrumbSegment {
            path: PathBuf::from("root").join("child040"),
            name: "child040".into(),
            has_submenu: false,
        });
        open_menu(&mut h);
        let (initial_offset, _, rows) = menu_scroll(&h);
        assert!(initial_offset > 0.0);
        assert!(rows.contains(&40));
        let path = PathBuf::from("root").join("child041");
        let (id, _) = h
            .ctx
            .data(|data| {
                data.get_temp::<(egui::Id, egui::Rect)>(egui::Id::unique((
                    "breadcrumb_test_row",
                    &path,
                )))
            })
            .unwrap();
        let row = h.ctx.read_response(id).unwrap();
        let point = row.rect.center();
        h.hover_at(point);
        h.run_steps(3);
        assert!(
            h.query_by_label("leaf.zip").is_some(),
            "hover must draw a child menu"
        );
        assert!(menu_scroll(&h).1.contains(point));
        assert_eq!(h.ctx.layer_id_at(point), Some(row.layer_id));
        assert_eq!(menu_scroll(&h).0, initial_offset);
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, 60.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        });
        h.step();
        h.run_steps(3);
        let after_wheel = menu_scroll(&h).0;
        assert!(after_wheel < initial_offset);
        assert!(!h.state().wheel_after);
        h.run_steps(3);
        // Residual smooth-wheel input may advance further; adoption must not
        // restore the initial location on those later passes.
        assert!(menu_scroll(&h).0 <= after_wheel);
        assert_eq!(h.state().calls_on_ui, 0);
    }

    #[test]
    fn breadcrumb_menu_keyboard_repeatedly_moves_past_virtualized_edges() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let (mut h, _tx) = menu_fixture(80, false);
        open_menu(&mut h);

        fn row_response(h: &Harness<'_, MenuFixture>, row: usize) -> egui::Response {
            let path = PathBuf::from("root").join(format!("child{row:03}"));
            let (id, _) = h
                .ctx
                .data(|data| {
                    data.get_temp::<(egui::Id, egui::Rect)>(egui::Id::unique((
                        "breadcrumb_test_row",
                        &path,
                    )))
                })
                .expect("the target row must have been drawn");
            h.ctx
                .read_response(id)
                .expect("the target row must have a current response")
        }

        fn fully_visible_rows(h: &Harness<'_, MenuFixture>) -> Vec<usize> {
            let (_, inner_rect, rows) = menu_scroll(h);
            let tolerance = 1.0 / h.ctx.pixels_per_point();
            rows.filter(|&row| {
                inner_rect
                    .expand(tolerance)
                    .contains_rect(row_response(h, row).rect)
            })
            .collect()
        }

        fn assert_focused_row_is_visible(h: &Harness<'_, MenuFixture>, row: usize) {
            let response = row_response(h, row);
            let (_, inner_rect, _) = menu_scroll(h);
            let tolerance = 1.0 / h.ctx.pixels_per_point();
            assert!(response.has_focus(), "row {row} must retain keyboard focus");
            assert!(
                inner_rect.expand(tolerance).contains_rect(response.rect),
                "focused row {row} must be fully visible: response={:?}, inner_rect={inner_rect:?}",
                response.rect
            );
            // Called after the key pass and settling passes: validate the
            // final public focus owner, including deferred direction movement.
            assert_eq!(h.ctx.memory(|memory| memory.focused()), Some(response.id));
        }

        // show_rows includes an overscan row below the viewport. Start at the
        // last actually visible row, then let consecutive keys move focus;
        // never teleport focus into overscan between individual key presses.
        let mut row = *fully_visible_rows(&h).last().expect("a fully visible row");
        let initial_rendered_end = menu_scroll(&h).2.end;
        assert!(
            row + 1 < initial_rendered_end,
            "fixture must include a clipped or overscan row"
        );
        let initial_focus = row_response(&h, row).id;
        h.ctx
            .memory_mut(|memory| memory.request_focus(initial_focus));
        let initial_offset = menu_scroll(&h).0;
        for _ in 0..12 {
            h.key_press(Key::ArrowDown);
            h.step();
            h.run_steps(2);
            row += 1;
            assert_focused_row_is_visible(&h, row);
        }
        assert!(
            row >= initial_rendered_end,
            "consecutive keys must cross the initial virtualized range"
        );
        assert!(menu_scroll(&h).0 > initial_offset);

        // Repeat the same contract from the first fully visible row at the
        // scrolled position. One initial focus placement is followed solely
        // by Up input, checking the focused response against the real viewport.
        row = fully_visible_rows(&h)[0];
        assert!(
            row >= 8,
            "downward navigation must leave room for repeated upward steps"
        );
        let initial_focus = row_response(&h, row).id;
        h.ctx
            .memory_mut(|memory| memory.request_focus(initial_focus));
        let offset_before_up = menu_scroll(&h).0;
        for _ in 0..8 {
            h.key_press(Key::ArrowUp);
            h.step();
            h.run_steps(2);
            row -= 1;
            assert_focused_row_is_visible(&h, row);
        }
        assert!(menu_scroll(&h).0 < offset_before_up);
        assert!(h.state().picked.is_empty());
        assert_eq!(h.state().calls_on_ui, 0);
    }

    #[test]
    fn breadcrumb_width_keeps_input_and_reserves_overflow_before_suffix() {
        let layout = fit_widths(&[60.0, 60.0, 60.0], &[20.0; 3], 210.0, 4.0, 24.0);
        assert_eq!(layout.first_visible, 2);
        assert_eq!(layout.current_width, 60.0);
        assert!(layout.input_width >= INPUT_MIN_WIDTH);
        let narrow = fit_widths(&[60.0, 250.0], &[20.0; 2], 160.0, 4.0, 24.0);
        assert_eq!(narrow.first_visible, 1);
        assert_eq!(narrow.current_width, 60.0);
        assert_eq!(narrow.input_width, INPUT_MIN_WIDTH);
    }

    #[test]
    fn breadcrumb_width_all_segments_and_single_long_root() {
        let full = fit_widths(&[40.0, 50.0], &[20.0, 0.0], 300.0, 4.0, 24.0);
        assert_eq!(full.first_visible, 0);
        assert_eq!(full.current_width, 50.0);
        assert_eq!(full.input_width, 182.0);
        let root = fit_widths(&[500.0], &[20.0], 120.0, 4.0, 24.0);
        assert_eq!(root.first_visible, 0);
        assert_eq!(root.current_width, 48.0);
        assert_eq!(root.input_width, INPUT_MIN_WIDTH);
    }

    #[test]
    fn breadcrumb_minimum_width_keeps_actual_controls_and_edit_region_inside_bar() {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        for last_is_real_folder in [false, true] {
            for extra_width in [0.0, 1.0, 24.0, 180.0] {
                ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(800.0, 150.0),
                        )),
                        ..Default::default()
                    },
                    |root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            let width = minimum_width(ui, last_is_real_folder) + extra_width;
                            let previous_minimum = text_cell_width(ui, "…")
                                + CURRENT_MIN_WIDTH
                                + if last_is_real_folder {
                                    ARROW_CELL_WIDTH
                                } else {
                                    0.0
                                }
                                + INPUT_MIN_WIDTH;
                            assert_eq!(
                                minimum_width(ui, last_is_real_folder) - previous_minimum,
                                ARROW_CELL_WIDTH
                            );
                            ui.set_width(width);
                            let bar = ui.available_rect_before_wrap();
                            let parts: Vec<_> = (0..8)
                                .map(|index| BreadcrumbSegment {
                                    path: PathBuf::from(format!("root/segment{index}")),
                                    name: format!("a very long directory name {index}"),
                                    has_submenu: index < 7 || last_is_real_folder,
                                })
                                .collect();
                            let output =
                                show(ui, &parts, &mut None, &FolderTreeOptions::default(), false);
                            assert!(output.edit_response.rect.width() + 0.01 >= INPUT_MIN_WIDTH);
                            assert!(output.edit_response.rect.right() <= bar.right() + 0.5);
                            assert!(output.edit_response.rect.left() >= bar.left());
                            assert!(output.navigation.is_none());
                        });
                    },
                )
                .drop_without_applying_deltas();
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn breadcrumb_components_drive_unc_verbatim_trailing_and_book_leaf() {
        let root = segments(Path::new(r"C:\"), true);
        assert_eq!(root.len(), 1);
        assert_eq!(root[0].name, "C:");
        assert_eq!(root[0].path, PathBuf::from(r"C:\"));
        let deep = segments(Path::new(r"C:\pictures\trip\"), true);
        assert_eq!(
            deep.iter()
                .map(|part| part.name.as_str())
                .collect::<Vec<_>>(),
            ["C:", "pictures", "trip"]
        );
        assert_eq!(deep[2].path, PathBuf::from(r"C:\pictures\trip"));
        let unc = segments(Path::new(r"\\server\share\album"), true);
        assert_eq!(unc[0].name, r"\\server\share");
        assert_eq!(unc.len(), 2);
        let verbatim = segments(Path::new(r"\\?\C:\photos\book.7z"), false);
        assert_eq!(verbatim.len(), 3);
        assert!(verbatim[1].has_submenu);
        assert!(!verbatim[2].has_submenu);
        for leaf in ["book.zip", "book.pdf", "book.epub", "photos.zip"] {
            let path = PathBuf::from(r"C:\").join(leaf);
            assert!(!segments(&path, false).last().unwrap().has_submenu);
            assert!(segments(&path, true).last().unwrap().has_submenu);
        }
    }

    #[test]
    fn breadcrumb_cleanup_cancels_only_unseen_requests_and_drop_cancels_rest() {
        let (tx, rx) = mpsc::channel();
        let stale_cancel = Arc::new(AtomicBool::new(false));
        let (live_tx, live_rx) = mpsc::channel();
        let live_cancel = Arc::new(AtomicBool::new(false));
        let mut active = BreadcrumbListings::new(&FolderTreeOptions::default(), false);
        active.by_dir.insert(
            BreadcrumbListingKey::Dir(PathBuf::from("stale")),
            BreadcrumbListing {
                seen_frame: 8,
                state: BreadcrumbListingState::Pending {
                    cancel: stale_cancel.clone(),
                    rx,
                },
            },
        );
        active.by_dir.insert(
            BreadcrumbListingKey::Dir(PathBuf::from("live")),
            BreadcrumbListing {
                seen_frame: 9,
                state: BreadcrumbListingState::Pending {
                    cancel: live_cancel.clone(),
                    rx: live_rx,
                },
            },
        );
        let mut listings = Some(active);
        cleanup(&mut listings, 9);
        assert!(stale_cancel.load(Ordering::Relaxed));
        assert!(!live_cancel.load(Ordering::Relaxed));
        assert_eq!(listings.as_ref().unwrap().by_dir.len(), 1);
        cleanup(&mut listings, 10);
        assert!(listings.is_none());
        assert!(live_cancel.load(Ordering::Relaxed));
        drop((tx, live_tx));
    }

    #[test]
    fn breadcrumb_virtual_menu_repeated_keyboard_steps_cross_visible_edges() {
        assert_eq!(
            next_offscreen_row(9, &(0..10), 100, Key::ArrowDown),
            Some(10)
        );
        assert_eq!(
            next_offscreen_row(10, &(1..11), 100, Key::ArrowDown),
            Some(11)
        );
        assert_eq!(
            next_offscreen_row(20, &(20..30), 100, Key::ArrowUp),
            Some(19)
        );
        assert_eq!(
            next_offscreen_row(19, &(19..29), 100, Key::ArrowUp),
            Some(18)
        );
        assert_eq!(next_offscreen_row(4, &(0..10), 100, Key::ArrowDown), None);
        assert_eq!(
            next_offscreen_row(99, &(90..100), 100, Key::ArrowDown),
            None
        );
        assert_eq!(next_offscreen_row(0, &(0..10), 100, Key::ArrowUp), None);
    }
}
