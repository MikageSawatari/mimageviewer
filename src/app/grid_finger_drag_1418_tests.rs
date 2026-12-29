//! §1.1418: a finger on a list item must scroll the list, never start a file drag.
//! The original four cases include the thumbnail view as a control.
use super::*;
use crate::settings::{DetailsColumnId, DetailsColumnWidth, GridViewMode};
use crate::ui_dialogs::origin_missing::{OriginMissingKind, OriginMissingPrompt};
use crate::ui_main::{
    GridScrollRenderWitness, grid_scroll_render_witness, grid_touch_scroll_remainder,
};

const MODES: [GridViewMode; 2] = [GridViewMode::Thumbnail, GridViewMode::Details];

struct Frame {
    drag: bool,
    touch_derived: bool,
    offset: f32,
    opened: bool,
}

struct Fixture {
    app: AppTestEnvForTest,
    ctx: egui::Context,
    time: f64,
    screen_height: f32,
}

impl Fixture {
    fn new(mode: GridViewMode) -> Self {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let mut app = setup_app_for_test();
        app.items = (0..80)
            .map(|i| GridItem::Folder(PathBuf::from(format!("C:/finger-drag/{i:02}"))))
            .collect();
        app.thumbnails = vec![ThumbnailState::Failed; 80];
        app.image_metas = vec![None; 80];
        app.visible_indices = (0..80).collect();
        app.items_are_drive_list = false;
        app.settings.grid_view_mode = mode;
        app.settings.grid_cols = 4;
        app.grid_scroll.set_reveal_requested(false);
        let mut fixture = Self {
            app,
            ctx,
            time: 0.0,
            screen_height: 481.0,
        };
        fixture.draw(vec![]);
        fixture.draw(vec![]);
        fixture
    }

    fn draw(&mut self, events: Vec<egui::Event>) -> Frame {
        self.time += 1.0 / 60.0;
        let app = &mut self.app;
        let mut touch_derived = false;
        let mut opened = false;
        let screen_height = self.screen_height;
        self.ctx
            .run_pass(
                egui::RawInput {
                    time: Some(self.time),
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(640.0, screen_height),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    app.process_scroll(ctx);
                    ctx.root_ui(|ui| {
                        opened |= app.render_grid(ui).is_some();
                    });
                    // A second drive in the same frame only replays the observation that
                    // render_grid already received, so it cannot disturb the gesture.
                    touch_derived = crate::touch_correlation::drive_egui_grid_touch_input(
                        ctx,
                        crate::touch_input::TapZoneGeometry {
                            surface: ctx.content_rect(),
                            excluded: Vec::new(),
                            behavior: crate::touch_input::TouchSurfaceBehavior::Grid,
                        },
                        app.grid_scroll_scope(),
                        true,
                    )
                    .has_touch_derived_pointer_activity();
                },
            )
            .drop_without_applying_deltas();
        Frame {
            drag: self.app.pending_native_drag.take().is_some(),
            touch_derived,
            offset: self.app.grid_scroll.offset(),
            opened,
        }
    }

    fn item_point(&mut self) -> egui::Pos2 {
        self.row_point(8)
    }

    fn row_point(&mut self, idx: usize) -> egui::Pos2 {
        self.app.selected = Some(idx);
        self.app.selected_cell_rect = None;
        self.draw(vec![]);
        let rect = self
            .app
            .selected_cell_rect
            .expect("item must be drawn")
            .intersect(self.witness().inner_rect)
            .intersect(self.witness().surface_rect);
        assert!(rect.is_positive());
        self.app.selected = None;
        self.draw(vec![]);
        rect.center()
    }

    fn witness(&self) -> GridScrollRenderWitness {
        grid_scroll_render_witness(&self.ctx, self.app.grid_scroll_context_id()).unwrap()
    }

    fn fraction(&self) -> f32 {
        grid_touch_scroll_remainder(
            &self.ctx,
            self.app.grid_scroll_context_id(),
            self.app.grid_scroll_scope(),
            self.app.grid_scroll.offset(),
            self.app.grid_scroll.geometry().row_h,
            self.app.items_generation,
        )
    }

    fn start(&mut self, pos: egui::Pos2) -> Frame {
        self.draw(vec![
            touch(egui::TouchPhase::Start, pos),
            egui::Event::PointerMoved(pos),
            button(pos, true),
        ])
    }

    fn move_to(&mut self, pos: egui::Pos2) -> Frame {
        let frame = self.draw(vec![
            touch(egui::TouchPhase::Move, pos),
            egui::Event::PointerMoved(pos),
        ]);
        assert!(!frame.drag);
        frame
    }

    fn end(&mut self, pos: egui::Pos2) -> Frame {
        self.draw(vec![
            touch(egui::TouchPhase::End, pos),
            button(pos, false),
            egui::Event::PointerGone,
        ])
    }

    fn finish_glide(&mut self) {
        // The shared snap clock is wall time, independent of egui RawInput.time.
        std::thread::sleep(std::time::Duration::from_millis(150));
        self.draw(vec![]);
        assert_eq!(self.fraction(), 0.0);
        assert_eq!(self.app.grid_scroll.offset() % 28.0, 0.0);
        assert_eq!(self.witness().state.velocity().y, 0.0);
    }

    fn horizontal_id(&self) -> egui::Id {
        self.witness().horizontal_id.unwrap()
    }

    fn horizontal_offset(&self) -> f32 {
        egui::scroll_area::State::load(&self.ctx, self.horizontal_id())
            .unwrap()
            .clamped_offset()
            .x
    }

    fn wide_details(&mut self) {
        self.app.settings.details_name_width_auto = false;
        self.app.settings.details_name_width = 800.0;
        self.app.settings.details_show_preview = true;
        self.app.settings.details_column_order =
            vec![DetailsColumnId::Preview, DetailsColumnId::Name];
        self.app.settings.details_column_widths = vec![DetailsColumnWidth {
            column: DetailsColumnId::Preview,
            width: 96.0,
        }];
        self.draw(vec![]);
        self.draw(vec![]);
    }

    /// The Windows order: contact, a few frames without movement, then small moves.
    fn swipe_up(&mut self, finger: bool) -> Vec<Frame> {
        let start = self.item_point();
        let mut frames = Vec::new();
        let mut down = vec![egui::Event::PointerMoved(start), button(start, true)];
        if finger {
            down.insert(0, touch(egui::TouchPhase::Start, start));
        }
        frames.push(self.draw(down));
        for _ in 0..4 {
            frames.push(self.draw(vec![]));
        }
        let mut at = start;
        for _ in 0..20 {
            // 240 points in total: more than one thumbnail row, so the row anchor must move.
            at.y -= 12.0;
            let mut moved = vec![egui::Event::PointerMoved(at)];
            if finger {
                moved.insert(0, touch(egui::TouchPhase::Move, at));
            }
            frames.push(self.draw(moved));
        }
        let mut up = vec![button(at, false)];
        if finger {
            up.insert(0, touch(egui::TouchPhase::End, at));
            up.push(egui::Event::PointerGone);
        }
        frames.push(self.draw(up));
        frames
    }
}

fn touch(phase: egui::TouchPhase, pos: egui::Pos2) -> egui::Event {
    contact(1, phase, pos)
}

fn contact(id: u64, phase: egui::TouchPhase, pos: egui::Pos2) -> egui::Event {
    egui::Event::Touch {
        device_id: egui::TouchDeviceId(1),
        id: egui::TouchId(id),
        phase,
        pos,
        force: None,
    }
}

fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

fn drag_frames(frames: &[Frame]) -> Vec<(usize, bool)> {
    frames
        .iter()
        .enumerate()
        .filter(|(_, frame)| frame.drag)
        .map(|(index, frame)| (index, frame.touch_derived))
        .collect()
}

#[test]
fn finger_1418_never_starts_a_file_drag_from_an_item() {
    for mode in MODES {
        let frames = Fixture::new(mode).swipe_up(true);
        // On failure this prints (frame, "the correlator knew it was a finger").
        assert_eq!(drag_frames(&frames), [], "{mode:?}");
    }
}

#[test]
fn finger_1418_correlator_reports_a_finger_in_every_moving_frame() {
    for mode in MODES {
        let frames = Fixture::new(mode).swipe_up(true);
        for (index, frame) in frames.iter().enumerate() {
            assert!(frame.touch_derived, "{mode:?} frame {index}");
        }
    }
}

#[test]
fn finger_1418_swipe_on_an_item_scrolls_the_list() {
    for mode in MODES {
        let frames = Fixture::new(mode).swipe_up(true);
        let last = frames.last().unwrap().offset;
        assert!(last > 60.0, "{mode:?} stayed at {last}");
    }
}

#[test]
fn finger_1418_mouse_drag_still_starts_one_file_drag() {
    for mode in MODES {
        let frames = Fixture::new(mode).swipe_up(false);
        assert_eq!(drag_frames(&frames).len(), 1, "{mode:?}");
        assert_eq!(frames.last().unwrap().offset, 0.0, "{mode:?}");
    }
}

#[test]
fn finger_1418_details_swipe_snaps_in_direction_and_stops_at_edges() {
    for (distance, expected) in [(16.0, 28.0), (82.0, 84.0), (420.0, 420.0)] {
        let mut f = Fixture::new(GridViewMode::Details);
        let p = f.row_point(14);
        f.start(p);
        let moved = p - egui::vec2(0.0, distance);
        f.move_to(moved);
        assert!((f.witness().viewport_y - distance).abs() < 0.2);
        assert_eq!(f.app.grid_scroll.offset() % 28.0, 0.0);
        f.end(moved);
        f.finish_glide();
        assert_eq!(f.app.grid_scroll.offset(), expected);
        assert!((f.witness().viewport_y - expected).abs() < 0.2);
    }
    let mut f = Fixture::new(GridViewMode::Details);
    let p = f.row_point(8);
    f.start(p);
    f.move_to(p + egui::vec2(0.0, 80.0));
    f.end(p + egui::vec2(0.0, 80.0));
    f.finish_glide();
    assert_eq!(f.app.grid_scroll.offset(), 0.0);
    f.app.grid_scroll.request_edge(GridScrollIntent::Bottom);
    f.draw(vec![]);
    let last = f.app.grid_scroll.geometry().max_offset;
    let p = f.row_point(76);
    f.start(p);
    f.move_to(p - egui::vec2(0.0, 100.0));
    f.end(p - egui::vec2(0.0, 100.0));
    f.finish_glide();
    assert_eq!(f.app.grid_scroll.offset(), last);
    let p = f.row_point(76);
    f.start(p);
    f.move_to(p + egui::vec2(0.0, 45.0));
    f.end(p + egui::vec2(0.0, 45.0));
    f.finish_glide();
    assert_eq!(f.app.grid_scroll.offset(), last - 56.0);

    // The snapped bottom tail is real blank space below the last row.
    let mut f = Fixture::new(GridViewMode::Details);
    let geometry = f.app.grid_scroll.geometry();
    let natural = f.app.items.len() as f32 * geometry.row_h;
    f.screen_height += geometry.row_h * 0.75 - (geometry.content_h - natural);
    f.app.grid_scroll.request_edge(GridScrollIntent::Bottom);
    f.draw(vec![]);
    f.draw(vec![]);
    let w = f.witness();
    let blank_top = w.content_top + natural;
    let p = egui::pos2(
        w.inner_rect.center().x,
        (blank_top + w.inner_rect.bottom()) * 0.5,
    );
    assert!(p.y > blank_top && w.inner_rect.contains(p));
    let before = f.app.grid_scroll.offset();
    // Jitter below the tap threshold must not become native release inertia.
    f.start(p);
    let jitter = p + egui::vec2(0.0, 8.0);
    f.move_to(jitter);
    f.end(jitter);
    assert_eq!(f.app.grid_scroll.offset(), before);
    assert_eq!(f.witness().state.velocity().y, 0.0);
    assert!(f.witness().touch_owns_native_y);
    f.start(p);
    f.move_to(p + egui::vec2(0.0, 45.0));
    f.end(p + egui::vec2(0.0, 45.0));
    f.finish_glide();
    assert_eq!(f.app.grid_scroll.offset(), before - 56.0);
}

#[test]
fn finger_1418_details_header_and_bars_keep_native_capture() {
    let mut f = Fixture::new(GridViewMode::Details);
    let vertical = f
        .ctx
        .read_response(App::grid_scroll_transport_id(&f.ctx).with(1_usize))
        .unwrap()
        .interact_rect;
    let p = egui::pos2(
        vertical.center().x,
        vertical.top() + vertical.height() * 0.2,
    );
    f.start(p);
    assert!(!f.witness().touch_owns_native_y);
    let p2 = p + egui::vec2(0.0, 100.0);
    f.move_to(p2);
    assert!(!f.witness().touch_owns_native_y);
    f.end(p2);
    assert!(!f.witness().touch_owns_native_y);
    assert!(f.app.grid_scroll.offset() > 28.0);
    assert_eq!(f.fraction(), 0.0);
    assert!((f.app.grid_scroll.offset() - f.witness().state.clamped_offset().y).abs() <= 14.0);

    let mut f = Fixture::new(GridViewMode::Details);
    f.wide_details();
    let surface = f.witness().surface_rect;
    let p = egui::pos2(surface.left() + 92.0, surface.top() + 10.0);
    f.start(p);
    assert!(!f.witness().touch_owns_native_y);
    f.move_to(p + egui::vec2(24.0, 0.0));
    f.end(p + egui::vec2(24.0, 0.0));
    assert!(
        f.app
            .settings
            .details_column_widths
            .iter()
            .find(|entry| entry.column == DetailsColumnId::Preview)
            .unwrap()
            .width
            > 96.0
    );
    assert_eq!(f.app.grid_scroll.offset(), 0.0);
    assert_eq!(f.horizontal_offset(), 0.0);

    let horizontal = f
        .ctx
        .read_response(f.horizontal_id().with(0_usize))
        .unwrap()
        .interact_rect;
    let p = egui::pos2(
        horizontal.left() + horizontal.width() * 0.25,
        horizontal.center().y,
    );
    f.start(p);
    assert!(!f.witness().touch_owns_native_y);
    f.move_to(p + egui::vec2(100.0, 0.0));
    f.end(p + egui::vec2(100.0, 0.0));
    assert!(f.horizontal_offset() > 1.0);
    assert_eq!(f.app.grid_scroll.offset(), 0.0);

    // Scroll the outer pane to the right until the inner vertical bar is visible.
    let p = egui::pos2(horizontal.center().x, horizontal.center().y);
    f.start(p);
    f.move_to(p + egui::vec2(640.0, 0.0));
    f.end(p + egui::vec2(640.0, 0.0));
    f.draw(vec![]);
    let x = f.horizontal_offset();
    let vertical = f
        .ctx
        .read_response(App::grid_scroll_transport_id(&f.ctx).with(1_usize))
        .unwrap()
        .interact_rect
        .intersect(f.witness().surface_rect);
    assert!(
        vertical.is_positive(),
        "vertical lane is visible at the right edge"
    );
    let p = egui::pos2(
        vertical.center().x,
        vertical.top() + vertical.height() * 0.2,
    );
    f.start(p);
    assert!(!f.witness().touch_owns_native_y);
    f.move_to(p + egui::vec2(0.0, 80.0));
    f.end(p + egui::vec2(0.0, 80.0));
    assert!(f.app.grid_scroll.offset() > 28.0);
    assert_eq!(f.fraction(), 0.0);
    assert_eq!(f.horizontal_offset(), x);
}

#[test]
fn finger_1418_details_horizontal_swipe_row_and_blank() {
    let mut f = Fixture::new(GridViewMode::Details);
    f.wide_details();
    let p = f.row_point(8);
    f.start(p);
    f.move_to(p - egui::vec2(100.0, 0.0));
    f.end(p - egui::vec2(100.0, 0.0));
    assert_eq!(f.horizontal_offset(), 0.0);
    assert_eq!(f.app.grid_scroll.offset(), 0.0);
    // The existing outer ScrollArea background between header and body.
    f.ctx
        .global_style_mut(|style| style.spacing.item_spacing.y = 24.0);
    f.draw(vec![]);
    f.draw(vec![]);
    let body = f.witness().inner_rect;
    let p = egui::pos2(body.center().x, body.top() - 12.0);
    f.start(p);
    f.move_to(p - egui::vec2(80.0, 0.0));
    f.end(p - egui::vec2(80.0, 0.0));
    assert!(f.horizontal_offset() > 1.0);
    assert_eq!(f.app.grid_scroll.offset(), 0.0);
}

#[test]
fn finger_1418_details_pinch_ignores_zoom_and_finishes_vertical_drag() {
    for scroll_first in [false, true] {
        let mut f = Fixture::new(GridViewMode::Details);
        f.wide_details();
        let p = f.row_point(8);
        let cols = f.app.settings.grid_cols;
        f.start(p);
        let p = if scroll_first {
            let moved = p - egui::vec2(0.0, 16.0);
            f.move_to(moved);
            assert!(f.fraction() > 0.0);
            moved
        } else {
            p
        };
        let second = p + egui::vec2(50.0, 0.0);
        f.draw(vec![contact(2, egui::TouchPhase::Start, second)]);
        let spread = second + egui::vec2(80.0, 20.0);
        f.draw(vec![contact(2, egui::TouchPhase::Move, spread)]);
        let p = p + egui::vec2(20.0, 20.0);
        f.move_to(p);
        f.finish_glide();
        let expected = if scroll_first { 28.0 } else { 0.0 };
        assert_eq!(f.app.grid_scroll.offset(), expected);
        f.draw(vec![contact(2, egui::TouchPhase::End, spread)]);
        f.end(p);
        assert_eq!(f.app.settings.grid_cols, cols);
        assert_eq!(f.app.grid_scroll.geometry().row_h, 28.0);
        assert_eq!(f.app.grid_scroll.offset(), expected);
        assert_eq!(f.horizontal_offset(), 0.0);
    }
}

#[test]
fn finger_1418_details_covered_swipe_requires_fresh_contact() {
    let mut f = Fixture::new(GridViewMode::Details);
    let p = f.row_point(8);
    let cover = || {
        Box::new(OriginMissingPrompt {
            kind: OriginMissingKind::BookPage,
            path: "C:/missing/page.jpg".into(),
            page: None,
            parent_exists: false,
        })
    };
    f.app.origin_missing_prompt = Some(cover());
    f.start(p);
    f.move_to(p - egui::vec2(0.0, 80.0));
    assert_eq!(f.app.grid_scroll.offset(), 0.0);
    assert_eq!(f.fraction(), 0.0);
    f.app.origin_missing_prompt = None;
    f.move_to(p - egui::vec2(0.0, 120.0));
    f.end(p - egui::vec2(0.0, 120.0));
    assert_eq!(f.app.grid_scroll.offset(), 0.0);
    f.start(p);
    f.move_to(p - egui::vec2(0.0, 80.0));
    f.end(p - egui::vec2(0.0, 80.0));
    f.finish_glide();
    assert_eq!(f.app.grid_scroll.offset(), 84.0);

    // Opening a cover during row snap retires the fractional motion too.
    let p = f.row_point(8);
    f.start(p);
    let moved = p - egui::vec2(0.0, 16.0);
    f.move_to(moved);
    f.end(moved);
    assert!(f.fraction() > 0.0);
    let anchor = f.app.grid_scroll.offset();
    f.app.origin_missing_prompt = Some(cover());
    f.draw(vec![]);
    assert_eq!(f.fraction(), 0.0);
    assert_eq!(f.app.grid_scroll.offset(), anchor);
    f.app.origin_missing_prompt = None;
    f.draw(vec![]);
    assert_eq!(f.app.grid_scroll.offset(), anchor);
    assert_eq!(f.fraction(), 0.0);
}

#[test]
fn finger_1418_details_tap_double_tap_and_long_press() {
    let mut f = Fixture::new(GridViewMode::Details);
    let p = f.row_point(8);
    f.start(p);
    assert!(!f.end(p).opened);
    assert!(f.witness().touch_owns_native_y);
    assert_eq!(f.app.selected, Some(8));
    f.start(p);
    assert!(f.end(p).opened);

    let mut f = Fixture::new(GridViewMode::Details);
    let p = f.row_point(8);
    f.start(p);
    for _ in 0..100 {
        f.draw(vec![]);
    }
    assert_eq!(
        f.app.context_menu_idx.as_ref().map(|owner| owner.index),
        Some(8)
    );
    assert!(!f.end(p).opened);
}

#[test]
fn finger_1418_details_preview_stays_closed_during_swipe_and_glide() {
    let mut f = Fixture::new(GridViewMode::Details);
    f.wide_details();
    // Previewable images give a positive hover control without decoding files.
    for (index, item) in f.app.items.iter_mut().enumerate() {
        *item = GridItem::Image(PathBuf::from(format!("C:/finger-drag/{index:02}.jpg")));
    }
    f.draw(vec![]);
    let p = f.row_point(8);
    let p = egui::pos2(f.witness().surface_rect.left() + 48.0, p.y);
    f.draw(vec![egui::Event::PointerMoved(p)]);
    assert_eq!(f.app.details_hover_thumb_idx, Some(8));
    f.draw(vec![egui::Event::PointerGone]);
    f.draw(vec![]);
    f.start(p);
    let moved = p - egui::vec2(0.0, 16.0);
    f.move_to(moved);
    assert!(f.app.details_hover_thumb_idx.is_none());
    assert!(!f.app.details_hover_thumb_viewport_open);
    f.end(moved);
    assert!(f.fraction() > 0.0);
    f.draw(vec![egui::Event::PointerMoved(moved)]);
    assert!(f.app.details_hover_thumb_idx.is_none());
    assert!(!f.app.details_hover_thumb_viewport_open);
}

#[test]
fn finger_1418_view_switch_and_generation_retire_fraction() {
    for mode in MODES {
        let mut f = Fixture::new(mode);
        let p = f.item_point();
        let row = f.app.grid_scroll.geometry().row_h;
        f.start(p);
        let moved = p - egui::vec2(0.0, row * 1.45);
        f.move_to(moved);
        f.end(moved);
        assert!(f.fraction() > 0.0);
        let other = if mode == GridViewMode::Details {
            GridViewMode::Thumbnail
        } else {
            GridViewMode::Details
        };
        f.app.set_grid_view_mode(other);
        f.draw(vec![]);
        assert_eq!(f.fraction(), 0.0);
        assert_eq!(
            f.app.grid_scroll.offset() % f.app.grid_scroll.geometry().row_h,
            0.0
        );
        f.app.set_grid_view_mode(mode);
        f.draw(vec![]);
        assert_eq!(f.fraction(), 0.0);
    }
    let mut f = Fixture::new(GridViewMode::Details);
    let p = f.row_point(8);
    f.start(p);
    let moved = p - egui::vec2(0.0, 16.0);
    f.move_to(moved);
    f.end(moved);
    assert!(f.fraction() > 0.0);
    let generation = f.app.items_generation + 1;
    f.app.set_items_generation(generation);
    f.draw(vec![]);
    assert_eq!(f.fraction(), 0.0);
}
