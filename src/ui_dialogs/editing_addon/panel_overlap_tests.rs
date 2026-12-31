//! §1.1331. These fixtures use only pre-existing production entry points and
//! literal IDs, so they can also be compiled against the unfixed implementation.
//! Only the idle raise-counter assertion requires the fixed implementation.
use super::{App, EditingAddonInstallState, EditingAddonPhase};
use crate::app::{AppTestEnvForTest, ViewerPresentation, setup_app_for_test};
use crate::displayed_image_transform::{
    DisplayedImageTransform, DisplayedImageTransformInput, FullscreenFitScaleLimits, RectPixelFit,
    ResolvedDisplayPlacement,
};
use crate::fs_animation::FsCacheEntry;
use eframe::egui;
use std::sync::Arc;

#[derive(Clone, Copy, Debug)]
enum Tool {
    Text,
    Erase,
    Conceal,
    LocalAdjust,
}

impl Tool {
    fn panels(self) -> &'static [&'static str] {
        match self {
            Self::Text => &["text_panel", "text_detail_panel"],
            Self::Erase => &["erase_tool_panel"],
            Self::Conceal => &["conceal_panel"],
            Self::LocalAdjust => &["local_adjust_panel", "local_adjust_tool_panel"],
        }
    }

    fn sink(self) -> &'static str {
        match self {
            Self::Text => "text_panel_click_sink",
            Self::Erase => "erase_panel_click_sink",
            Self::Conceal => "conceal_panel_click_sink",
            Self::LocalAdjust => "local_adjust_tool_panel_click_sink",
        }
    }
}

fn layer(name: &str) -> egui::LayerId {
    egui::LayerId::new(egui::Order::Foreground, egui::Id::unique(name))
}

fn window() -> egui::LayerId {
    layer("editing_addon_dialog")
}

fn transform(size: egui::Vec2) -> DisplayedImageTransform {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    DisplayedImageTransform::from_resolved_rect(
        DisplayedImageTransformInput {
            mirror_x: false,
            page_idx: 0,
            viewport_rect: screen,
            source_size: egui::vec2(32.0, 32.0),
            texture_size: egui::vec2(32.0, 32.0),
            rotation: crate::rotation_db::Rotation::None,
            free_rotation_rad: 0.0,
            content_bbox: None,
            fit_mode: crate::fullscreen_specified_scale::FullscreenFitInput::legacy(
                crate::settings::FullscreenFitMode::Page,
            ),
            fit_scale_limits: FullscreenFitScaleLimits::default(),
            pixels_per_point: 1.0,
            placement: ResolvedDisplayPlacement::Normal { zoom_pan: None },
            pixel_fit: RectPixelFit::Texels,
        },
        screen.shrink(24.0),
    )
    .unwrap()
}

fn fixture(ctx: &egui::Context, tool: Tool, spread: bool) -> AppTestEnvForTest {
    let mut env = setup_app_for_test();
    assert!(crate::data_dir::get().starts_with(env.tmp.path()));
    assert!(!crate::editing_addon::is_installed());
    let path = env.tmp.path().join("overlap-page.png");
    image::RgbaImage::from_pixel(32, 32, image::Rgba([210, 220, 230, 255]))
        .save(&path)
        .unwrap();
    env.items = vec![crate::grid_item::GridItem::Image(path.clone())];
    if spread {
        let second = env.tmp.path().join("overlap-page-2.png");
        std::fs::copy(&path, &second).unwrap();
        env.items.push(crate::grid_item::GridItem::Image(second));
        env.text_spread_ctx = Some(crate::app::PageEditSpreadPivot {
            saved_mode: crate::settings::SpreadMode::Ltr,
            pair: (0, 1),
            navigation_anchor_idx: 0,
        });
    }
    env.thumbnails = (0..env.items.len())
        .map(|_| crate::grid_item::ThumbnailState::Pending)
        .collect();
    env.fullscreen_idx = Some(0);
    env.viewer_presentation = ViewerPresentation::MainWindow;
    let pixels = Arc::new(egui::ColorImage::filled(
        [32, 32],
        egui::Color32::LIGHT_GRAY,
    ));
    env.fs_cache.insert(
        0,
        FsCacheEntry::Static {
            tex: ctx.load_texture(
                "overlap-source",
                pixels.as_ref().clone(),
                Default::default(),
            ),
            pixels,
            source_dims: None,
            load_seq: 0,
            animation: crate::fs_animation::StaticAnimationState::Still,
            preview: None,
            pdf_rerender_failures: vec![],
            pdf_metadata: None,
        },
    );
    env.comic_font_registry_loaded = true;
    env.comic_available_fonts.clear();
    env.comic_font_paths.clear();
    env.comic_presets_loaded = true;
    env.user_stamps_loaded = true;
    env.recent_stamps_loaded = true;
    env.recent_stamps.clear();
    env.user_stamps.clear();
    let key = env.page_path_key(0).unwrap();
    env.comic_docs.insert(key, vec![]);
    env.text_mode = matches!(tool, Tool::Text);
    env.erase_mode = matches!(tool, Tool::Erase);
    env.conceal_mode = matches!(tool, Tool::Conceal);
    env.local_adjust_mode = matches!(tool, Tool::LocalAdjust);
    env.editing_addon_install_state = Some(EditingAddonInstallState::new());
    env
}

fn draw_panel(app: &mut App, ui: &mut egui::Ui, tool: Tool, size: egui::Vec2) {
    let ctx = ui.ctx().clone();
    let transform = transform(size);
    match tool {
        Tool::Text => app.draw_text_overlay(ui, &ctx, &transform),
        Tool::Erase => app.draw_erase_overlay(ui, &ctx, &transform),
        Tool::Conceal => app.draw_conceal_panel(&ctx, transform.viewport_rect),
        Tool::LocalAdjust => app.draw_local_adjust_panel(&ctx, transform.viewport_rect),
    }
}

struct Frames {
    env: AppTestEnvForTest,
    ctx: egui::Context,
    tool: Tool,
    size: egui::Vec2,
    nodes: Vec<(egui::accesskit::NodeId, egui::accesskit::Node)>,
    title: Option<egui::Rect>,
    popup: bool,
    modal: bool,
}

impl Frames {
    fn new(tool: Tool, size: egui::Vec2, spread: bool) -> Self {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        ctx.all_styles_mut(|style| style.animation_time = 0.0);
        ctx.enable_accesskit();
        let env = fixture(&ctx, tool, spread);
        Self {
            env,
            ctx,
            tool,
            size,
            nodes: vec![],
            title: None,
            popup: false,
            modal: false,
        }
    }

    fn tick(&mut self, panels: bool, events: Vec<egui::Event>) {
        let ctx = &self.ctx;
        // egui lays a new Area out invisibly for one frame. There is nothing to
        // read or press until the second one, which is also the first panel frame.
        let laid_out = ctx.memory(|m| m.areas().visible_last_frame(&window()));
        let before = ctx.memory(|m| m.area_rect(window().id));
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
                focused: true,
                events,
                ..Default::default()
            },
            |ui| {
                if panels {
                    draw_panel(&mut self.env, ui, self.tool, self.size);
                }
                if self.popup {
                    egui::Popup::new(
                        egui::Id::unique("overlap_panel_popup"),
                        ctx.clone(),
                        egui::pos2(40.0, 100.0),
                        layer(self.tool.panels()[0]),
                    )
                    .open_memory(egui::SetOpenCommand::Bool(true))
                    .show(|ui| {
                        ui.label("Panel popup");
                    });
                }
                if self.modal {
                    egui::Modal::new(egui::Id::unique("overlap_other_modal")).show(ctx, |ui| {
                        ui.label("Modal");
                    });
                }
                // Production order, including the first frame where Ctrl+T has
                // already opened the window but the panels have not been drawn.
                self.env.show_editing_addon_dialog(ctx);
            },
        );
        if let Some(tree) = output.platform_output.accesskit_update.take() {
            self.nodes = tree.nodes;
        }
        fn title_rect(shape: &egui::Shape) -> Option<egui::Rect> {
            match shape {
                egui::Shape::Text(text)
                    if text.galley.text() == "編集用追加ファイルのダウンロード" =>
                {
                    Some(text.visual_bounding_rect())
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(title_rect),
                _ => None,
            }
        }
        self.title = output
            .shapes
            .iter()
            .find_map(|shape| title_rect(&shape.shape));
        output.drop_without_applying_deltas();
        let upper_window = self.ctx.memory(|m| {
            let mut above = false;
            m.layer_ids().any(|candidate| {
                if candidate == window() {
                    above = true;
                    return false;
                }
                above
                    && candidate.order == egui::Order::Foreground
                    && m.areas().is_visible(&candidate)
                    && !self
                        .tool
                        .panels()
                        .iter()
                        .any(|name| candidate == layer(name))
                    && candidate != layer("text_add_onomatopoeia_dialog")
            })
        });
        // The window can be dragged from anywhere, its buttons included. While it
        // moves, the button rectangles are one frame behind the Area; the resting
        // frame after every move is checked.
        let resting = self.ctx.memory(|m| m.area_rect(window().id)) == before;
        if laid_out
            && resting
            && self
                .env
                .editing_addon_install_state
                .as_ref()
                .is_some_and(|state| state.phase == EditingAddonPhase::Confirm)
            && !egui::Popup::is_any_open(&self.ctx)
            && self.ctx.memory(|m| m.top_modal_layer().is_none())
            && !upper_window
        {
            self.assert_actions();
        }
        if panels
            && self.env.editing_addon_install_state.is_some()
            && !egui::Popup::is_any_open(&self.ctx)
            && !self.modal
            && self.ctx.memory(|m| m.top_modal_layer().is_none())
        {
            self.assert_above();
        }
    }

    fn button(&self, label: &str) -> egui::Response {
        let (id, _) = self
            .nodes
            .iter()
            .find(|(_, node)| node.role() == egui::Role::Button && node.label() == Some(label))
            .unwrap_or_else(|| panic!("missing button {label}"));
        let id = unsafe { egui::Id::from_high_entropy_bits(id.0) };
        self.ctx.read_response(id).expect("live button")
    }

    fn rect(&self) -> egui::Rect {
        self.ctx.memory(|m| m.area_rect(window().id)).unwrap()
    }

    fn assert_above(&self) {
        let layers: Vec<_> = self.ctx.memory(|m| m.layer_ids().collect());
        let top = layers.iter().position(|id| *id == window()).unwrap();
        for panel in self.tool.panels() {
            let below = layers.iter().position(|id| *id == layer(panel)).unwrap();
            assert!(below < top, "{:?} {panel}: {layers:?}", self.size);
        }
    }

    fn assert_below(&self, upper: egui::LayerId) {
        self.assert_above();
        let layers: Vec<_> = self.ctx.memory(|m| m.layer_ids().collect());
        let at = |id| {
            layers
                .iter()
                .position(|candidate| *candidate == id)
                .unwrap()
        };
        assert!(at(window()) < at(upper), "{layers:?}");
    }

    fn assert_actions(&self) {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, self.size);
        // Window titles are painted directly, without a Label widget.
        assert!(screen.contains_rect(self.title.expect("painted title row")));
        for name in ["ダウンロード", "今はしない"] {
            let rect = self.button(name).rect;
            assert!(screen.contains_rect(rect), "{name}: {rect:?} {screen:?}");
            for point in [
                rect.center(),
                rect.min + egui::vec2(2.0, 2.0),
                rect.max - egui::vec2(2.0, 2.0),
            ] {
                assert_eq!(
                    self.ctx.layer_id_at(point),
                    Some(window()),
                    "{name}: {point:?}"
                );
            }
        }
    }

    fn start(&mut self) {
        self.tick(false, vec![]);
        for _ in 0..4 {
            self.tick(true, vec![]);
            self.assert_above();
            self.assert_actions();
        }
    }

    fn press_panel(&mut self) {
        self.press_panel_with_upper(None);
    }

    fn press_panel_with_upper(&mut self, upper: Option<egui::LayerId>) {
        // The production click sink IS a panel widget. Select a gap in it,
        // excluding all other click/drag widgets, so no destructive edit fires.
        let sink_id = egui::Id::unique(self.tool.sink());
        let sink = self
            .ctx
            .read_response(sink_id)
            .expect("production panel sink");
        let rect = sink
            .interact_rect
            .intersect(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size));
        let widgets = self.ctx.viewport(|v| {
            v.prev_pass
                .widgets
                .layers()
                .filter(|(id, _)| **id == sink.layer_id)
                .flat_map(|(_, widgets)| widgets.iter())
                .skip_while(|w| w.id != sink_id)
                .skip(1)
                .filter(|w| w.sense.interactive())
                .map(|w| w.interact_rect)
                .collect::<Vec<_>>()
        });
        let mut exposed = None;
        'points: for y in (rect.top().ceil() as i32 + 1)..(rect.bottom() as i32 - 1) {
            for x in (rect.left().ceil() as i32 + 1)..(rect.right() as i32 - 1) {
                let point = egui::pos2(x as f32, y as f32);
                if self.ctx.layer_id_at(point) == Some(sink.layer_id)
                    && !widgets.iter().any(|r| r.expand(2.0).contains(point))
                {
                    exposed = Some(point);
                    break 'points;
                }
            }
        }
        // Every fixture intentionally retains an exposed panel gap, including
        // the narrow viewport. Absence is a failure, never a silently skipped click.
        let point = exposed.expect("this scene must retain an exposed panel widget");
        self.tick(true, vec![egui::Event::PointerMoved(point)]);
        if let Some(upper) = upper {
            self.assert_below(upper);
        }
        for pressed in [true, false] {
            assert_eq!(self.ctx.layer_id_at(point), Some(sink.layer_id));
            self.tick(true, pointer(point, pressed));
            self.assert_above();
            if let Some(upper) = upper {
                self.assert_below(upper);
            }
            assert_eq!(self.ctx.layer_id_at(point), Some(sink.layer_id));
            let response = self.ctx.read_response(sink_id).unwrap();
            if pressed {
                assert!(response.is_pointer_button_down_on());
            } else {
                assert!(
                    response.clicked(),
                    "the real panel widget must receive release"
                );
            }
        }
        for _ in 0..3 {
            self.tick(true, vec![]);
            self.assert_above();
            if let Some(upper) = upper {
                self.assert_below(upper);
            }
        }
    }

    fn raise_count(&self) -> usize {
        self.ctx
            .data(|d| d.get_temp::<usize>(egui::Id::unique("editing_addon_panel_raise_count")))
            .unwrap_or_default()
    }
}

fn pointer(pos: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

#[test]
fn editing_addon_panel_overlap_scene_table() {
    for (tool, size, spread) in [
        (Tool::Text, egui::vec2(1600.0, 900.0), false),
        (Tool::Text, egui::vec2(1093.0, 614.0), false),
        (Tool::Text, egui::vec2(546.5, 307.0), false), // 1093×614 at 200%
        (Tool::Text, egui::vec2(1600.0, 900.0), true),
        (Tool::Erase, egui::vec2(1600.0, 900.0), false),
        (Tool::Conceal, egui::vec2(1600.0, 900.0), false),
        (Tool::LocalAdjust, egui::vec2(1600.0, 900.0), false),
    ] {
        let mut f = Frames::new(tool, size, spread);
        f.start();
        if spread {
            f.button("左ページ");
            f.button("右ページ");
        }
        f.press_panel();
        f.assert_actions();

        let download = f.button("ダウンロード");
        let point = download.rect.center();
        f.tick(true, vec![egui::Event::PointerMoved(point)]);
        f.tick(true, pointer(point, true));
        assert!(
            f.ctx
                .read_response(download.id)
                .unwrap()
                .is_pointer_button_down_on()
        );
        f.assert_above();
        // NEVER release over Download: this fixture invokes the real handler.
        let outside = egui::pos2(size.x - 2.0, size.y - 2.0);
        assert!(!download.rect.contains(outside));
        f.tick(true, vec![egui::Event::PointerMoved(outside)]);
        assert!(
            !f.ctx
                .read_response(download.id)
                .unwrap()
                .interact_rect
                .contains(outside)
        );
        f.tick(true, pointer(outside, false));
        let state = f.env.editing_addon_install_state.as_ref().unwrap();
        assert_eq!(state.phase, EditingAddonPhase::Confirm);
        assert!(state.handle.is_none());

        let point = f.button("今はしない").rect.center();
        f.tick(true, vec![egui::Event::PointerMoved(point)]);
        f.tick(true, pointer(point, true));
        f.tick(true, pointer(point, false));
        assert!(f.env.editing_addon_declined_session);
        assert!(f.env.editing_addon_install_state.is_none());
    }
}

#[test]
fn editing_addon_initial_position_leaves_large_panels_exposed() {
    for tool in [Tool::Text, Tool::Erase, Tool::Conceal, Tool::LocalAdjust] {
        let mut f = Frames::new(tool, egui::vec2(1600.0, 900.0), false);
        f.start();
        for panel in tool.panels() {
            let rect = f.ctx.memory(|m| m.area_rect(layer(panel).id)).unwrap();
            assert!(
                !rect.intersects(f.rect()),
                "{tool:?} {panel}: {rect:?} {:?}",
                f.rect()
            );
        }
    }
}

#[test]
fn editing_addon_dragged_over_text_remains_above_interacted_panel() {
    let mut f = Frames::new(Tool::Text, egui::vec2(1600.0, 900.0), false);
    f.start();
    let before = f.rect();
    let start = egui::pos2(before.center().x, before.top() + 12.0);
    let end = start + egui::vec2(24.0 - before.left(), 100.0);
    f.tick(true, vec![egui::Event::PointerMoved(start)]);
    f.tick(true, pointer(start, true));
    f.tick(true, vec![egui::Event::PointerMoved(end)]);
    f.tick(true, pointer(end, false));
    f.tick(true, vec![]);
    assert!(f.rect().left() < 60.0);
    let panel = f
        .ctx
        .memory(|m| m.area_rect(layer("text_panel").id))
        .unwrap();
    assert!(f.rect().intersects(panel));
    f.press_panel();
}

#[test]
fn editing_addon_idle_does_not_raise_each_frame() {
    // Only this counter check has meaning on the fixed production code.
    let mut f = Frames::new(Tool::Text, egui::vec2(1600.0, 900.0), false);
    f.start();
    let before = f.raise_count();
    assert!(before > 0, "newly visible panels must be anticipated");
    for _ in 0..30 {
        f.tick(true, vec![]);
        f.assert_above();
    }
    assert_eq!(f.raise_count(), before);
}

#[test]
fn editing_addon_keeps_later_bubble_window_above_panel_interaction() {
    let mut f = Frames::new(Tool::Text, egui::vec2(1600.0, 900.0), false);
    f.start();
    let bubble = layer("text_add_bubble_dialog");
    f.env.text_add_bubble_dialog = true;
    for _ in 0..4 {
        f.tick(true, vec![]);
        f.assert_below(bubble);
    }
    f.press_panel_with_upper(Some(bubble));
    assert!(f.env.text_add_bubble_dialog);
}

#[test]
fn editing_addon_repairs_panel_order_under_open_popup_and_modal() {
    for modal in [false, true] {
        let mut f = Frames::new(Tool::Text, egui::vec2(1600.0, 900.0), false);
        f.start();
        f.popup = !modal;
        f.modal = modal;
        f.tick(true, vec![]);
        // Deliberately disturb the order while the popup/modal owns the front.
        f.ctx.move_to_top(layer("text_panel"));
        // move_to_top is deferred until end_pass. This frame applies the
        // disturbance; subsequent frames must repair it without closing anything.
        f.tick(true, vec![]);
        let layers: Vec<_> = f.ctx.memory(|m| m.layer_ids().collect());
        assert!(
            layers.iter().position(|l| *l == window()).unwrap()
                < layers
                    .iter()
                    .position(|l| *l == layer("text_panel"))
                    .unwrap()
        );
        let before = f.raise_count();
        let upper = layer(if modal {
            "overlap_other_modal"
        } else {
            "overlap_panel_popup"
        });
        for _ in 0..3 {
            f.tick(true, vec![]);
            f.assert_below(upper);
            if modal {
                assert_eq!(f.ctx.memory(|m| m.top_modal_layer()), Some(upper));
            } else {
                assert!(egui::Popup::is_any_open(&f.ctx));
            }
        }
        assert!(f.raise_count() > before);
        f.popup = false;
        f.modal = false;
        egui::Popup::close_all(&f.ctx);
        // Even the first frame after closing must retain the recovered order.
        for _ in 0..3 {
            f.tick(true, vec![]);
            f.assert_above();
        }
    }
}

#[test]
fn editing_addon_running_preserves_panel_interaction_and_order() {
    let mut f = Frames::new(Tool::Text, egui::vec2(1600.0, 900.0), false);
    f.env.editing_addon_install_state.as_mut().unwrap().phase = EditingAddonPhase::Running;
    f.tick(false, vec![]);
    for _ in 0..4 {
        f.tick(true, vec![]);
        f.assert_above();
    }
    f.press_panel();
    let state = f.env.editing_addon_install_state.as_ref().unwrap();
    assert_eq!(state.phase, EditingAddonPhase::Running);
    assert!(state.handle.is_none());
}

#[test]
fn editing_addon_real_enter_text_mode_opens_before_panels() {
    let mut f = Frames::new(Tool::Text, egui::vec2(1600.0, 900.0), false);
    f.env.text_mode = false;
    f.env.editing_addon_install_state = None;
    assert!(!crate::editing_addon::is_installed());
    f.env.enter_text_mode(0);
    assert!(f.env.text_mode);
    assert!(f.env.editing_addon_install_state.is_some());
    f.start();
    f.press_panel();
}

/// The picker is one of the window's own entry points. Its button does nothing
/// while the window already exists, so the window must not end up behind it.
#[test]
fn editing_addon_opened_from_onomatopoeia_picker_stays_above_it() {
    let picker = layer("text_add_onomatopoeia_dialog");
    let mut f = Frames::new(Tool::Text, egui::vec2(1600.0, 900.0), false);
    f.env.editing_addon_install_state = None;
    f.env.editing_addon_declined_session = true;
    f.env.text_add_onomatopoeia_dialog = true;
    for _ in 0..4 {
        f.tick(true, vec![]);
    }
    let open = f.button("編集用追加パックを入手…").rect.center();
    f.tick(true, vec![egui::Event::PointerMoved(open)]);
    f.tick(true, pointer(open, true));
    f.tick(true, pointer(open, false));
    assert!(f.env.editing_addon_install_state.is_some());
    let above = |f: &Frames| {
        let layers: Vec<_> = f.ctx.memory(|m| m.layer_ids().collect());
        let at = |id| layers.iter().position(|layer| *layer == id).unwrap();
        assert!(at(picker) < at(window()), "{layers:?}");
    };
    for _ in 0..3 {
        f.tick(true, vec![]);
        above(&f);
    }
    // Press the exposed left end of the picker's title row.
    let rect = f.ctx.memory(|m| m.area_rect(picker.id)).unwrap();
    assert!(rect.intersects(f.rect()));
    let point = rect.min + egui::vec2(12.0, 12.0);
    assert_eq!(f.ctx.layer_id_at(point), Some(picker));
    f.tick(true, vec![egui::Event::PointerMoved(point)]);
    f.tick(true, pointer(point, true));
    above(&f);
    let mut previous = rect;
    // Stay on the exposed end of the title and retain overlap with the addon
    // window throughout eight consecutive dragging frames, without a release.
    for step in 1..=8 {
        let point = point + egui::vec2(step as f32 * 8.0, step as f32 * 2.0);
        f.tick(true, vec![egui::Event::PointerMoved(point)]);
        assert!(
            f.ctx
                .read_response(picker.id.with("move"))
                .unwrap()
                .dragged()
        );
        let current = f.ctx.memory(|m| m.area_rect(picker.id)).unwrap();
        assert_ne!(
            current.min, previous.min,
            "the real picker must move each frame"
        );
        assert!(
            current.intersects(f.rect()),
            "retain overlap on drag frame {step}"
        );
        above(&f);
        previous = current;
    }
    f.tick(true, pointer(point + egui::vec2(64.0, 16.0), false));
    above(&f);
    f.tick(true, vec![]);
    above(&f);
    assert!(f.env.text_add_onomatopoeia_dialog);
}

fn review_background(ui: &mut egui::Ui, size: egui::Vec2) {
    let painter = ui.painter();
    for row in 0..5 {
        for col in 0..8 {
            let rect = egui::Rect::from_min_size(
                egui::pos2(col as f32 * size.x / 8.0, row as f32 * size.y / 5.0),
                egui::vec2(size.x / 8.0, size.y / 5.0),
            );
            painter.rect_filled(
                rect.shrink(2.0),
                0.0,
                if (row + col) % 2 == 0 {
                    egui::Color32::from_rgb(130, 170, 190)
                } else {
                    egui::Color32::from_rgb(210, 220, 200)
                },
            );
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                format!("{col}, {row}"),
                egui::FontId::proportional(24.0),
                egui::Color32::BLACK,
            );
        }
    }
}

/// Named so that the nextest GPU group picks it up.
mod gpu_tests {
    use super::*;

    #[test]
    #[ignore = "review PNGs; requires MIV_REVIEW_IMAGES_DIR and egui_kittest renderer"]
    fn editing_addon_overlap_review_images() {
        let dir = std::path::PathBuf::from(
            std::env::var_os("MIV_REVIEW_IMAGES_DIR").expect("set MIV_REVIEW_IMAGES_DIR"),
        );
        std::fs::create_dir_all(&dir).unwrap();
        for (name, tool) in [
            ("text", Tool::Text),
            ("erase", Tool::Erase),
            ("conceal", Tool::Conceal),
        ] {
            for size in [egui::vec2(1600.0, 900.0), egui::vec2(1093.0, 614.0)] {
                // The fixture retains the isolation guard through renderer teardown.
                let mut harness = crate::test_ui::builder()
                    .with_context_setup(|ctx| {
                        crate::ui_fonts::configure_fonts(ctx);
                        ctx.all_styles_mut(|style| style.animation_time = 0.0);
                    })
                    .with_size(size)
                    .build_ui_state(
                        |ui, state: &mut (Option<AppTestEnvForTest>, bool)| {
                            if state.0.is_none() {
                                state.0 = Some(fixture(ui.ctx(), tool, false));
                            }
                            review_background(ui, size);
                            let app = state.0.as_mut().unwrap();
                            if state.1 {
                                draw_panel(app, ui, tool, size);
                            }
                            app.show_editing_addon_dialog(ui.ctx());
                        },
                        (None, false),
                    );
                harness.step(); // window only; panels first appear in a later frame
                harness.state_mut().1 = true;
                // The real dialog requests repaints while open; do not wait for idle.
                harness.run_steps(6);
                harness
                    .render()
                    .unwrap()
                    .save(dir.join(format!(
                        "after_{name}_{}x{}.png",
                        size.x as u32, size.y as u32,
                    )))
                    .unwrap();
            }
        }
    }
}
