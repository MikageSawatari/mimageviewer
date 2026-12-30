//! §1.1418: a finger on a list item must scroll the list, never start a file drag.
//! The original four cases include the thumbnail view as a control.
use super::*;
use crate::settings::{DetailsColumnId, DetailsColumnWidth, GridViewMode};
use crate::ui_dialogs::origin_missing::{OriginMissingKind, OriginMissingPrompt};
use crate::ui_main::{
    GridScrollRenderWitness, freeze_grid_touch_glide_for_test, grid_scroll_render_witness,
    grid_touch_scroll_remainder,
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
    left_panel_width: f32,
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
            left_panel_width: 0.0,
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
        let left_panel_width = self.left_panel_width;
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
                        if left_panel_width > 0.0 {
                            egui::Panel::left("finger_1418_left_panel")
                                .exact_size(left_panel_width)
                                .show(ui, |_| {});
                        }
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

    fn horizontal_state(&self) -> egui::scroll_area::State {
        egui::scroll_area::State::load(&self.ctx, self.horizontal_id()).unwrap()
    }

    fn horizontal_wheel(&mut self, delta: f32) {
        let surface = self.witness().surface_rect;
        let p = egui::pos2(surface.center().x, surface.top() + 10.0);
        let wheel = |phase, x| egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(x, 0.0),
            phase,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::NONE,
        };
        // Start/Move supply one exact point delta without wheel smoothing.
        self.draw(vec![
            egui::Event::PointerMoved(p),
            wheel(egui::TouchPhase::Start, 0.0),
            wheel(egui::TouchPhase::Move, delta),
        ]);
        self.draw(vec![wheel(egui::TouchPhase::End, 0.0)]);
        self.draw(vec![]);
    }

    fn freeze_glide(&self) {
        freeze_grid_touch_glide_for_test(&self.ctx, self.app.grid_scroll_context_id());
    }

    fn glide_from_small_drag(&mut self) -> egui::Pos2 {
        let p = self.row_point(8);
        self.start(p);
        // Claim the gesture beyond the tap slop, then move only 35% of a row
        // vertically toward the next row (the nearest row is the previous one).
        let sideways = p + egui::vec2(16.0, 0.0);
        self.move_to(sideways);
        let moved = sideways - egui::vec2(0.0, 28.0 * 0.35);
        self.move_to(moved);
        assert!((self.fraction() - 28.0 * 0.35).abs() < 0.1);
        assert!(!self.end(moved).drag);
        self.freeze_glide();
        assert_eq!(self.app.grid_scroll.offset(), 0.0);
        moved
    }

    fn settle_scrollbar_visibility(&mut self) {
        // Drive the normal visibility animation to completion using the
        // fixture clock before measuring a solid bar's full geometry.
        let frames = (self.ctx.global_style().animation_time * 60.0).ceil() as usize + 3;
        for _ in 0..frames {
            self.draw(vec![]);
        }
    }

    fn fitting_details(&mut self) {
        let settings = &mut self.app.settings;
        settings.details_name_width_auto = false;
        settings.details_name_width = 320.0;
        settings.details_show_preview = false;
        settings.details_show_rating = false;
        settings.details_show_rated_at = false;
        settings.details_show_applied_at = false;
        settings.details_show_tags = false;
        settings.details_show_kind = false;
        settings.details_show_page_count = false;
        settings.details_show_place = false;
        settings.details_show_size = false;
        settings.details_show_modified = false;
        settings.details_show_created = false;
        settings.details_show_state = false;
        settings.details_show_image_dimensions = false;
        settings.details_show_video_duration = false;
        settings.details_show_video_dimensions = false;
        settings.details_show_video_codec = false;
        self.settle_scrollbar_visibility();
        let w = self.witness();
        let style = egui::style::ScrollStyle::solid();
        let bar_left = w.inner_rect.right() + style.bar_inner_margin;
        assert_eq!(self.horizontal_offset(), 0.0);
        assert!(
            self.ctx
                .read_response(self.horizontal_id().with(0_usize))
                .is_none(),
            "the narrow list must not overflow horizontally"
        );
        assert!(bar_left >= w.surface_rect.left());
        assert!(
            bar_left + style.bar_width <= w.surface_rect.right() + 0.01,
            "the entire vertical bar must be visible: {w:?}"
        );
        let track = self
            .ctx
            .read_response(App::grid_scroll_transport_id(&self.ctx).with(1_usize))
            .expect("visible vertical bar")
            .interact_rect;
        assert!(track.is_positive() && w.surface_rect.contains_rect(track));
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
    drop(f);

    // The snapped bottom tail is real blank space below the last row.
    let mut f = Fixture::new(GridViewMode::Details);
    f.settle_scrollbar_visibility();
    let geometry = f.app.grid_scroll.geometry();
    let natural = f.app.items.len() as f32 * geometry.row_h;
    f.screen_height += geometry.row_h * 0.75 - (geometry.content_h - natural);
    f.app.grid_scroll.request_edge(GridScrollIntent::Bottom);
    f.draw(vec![]);
    f.draw(vec![]);
    let w = f.witness();
    let blank_top = w.content_top + natural;
    let p = egui::pos2(
        w.inner_rect.intersect(w.surface_rect).center().x,
        (blank_top + w.inner_rect.bottom()) * 0.5,
    );
    assert!(p.y > blank_top && w.inner_rect.contains(p) && w.surface_rect.contains(p));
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
    f.fitting_details();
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
    drop(f);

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
    let w = f.witness();
    assert!(
        w.inner_rect.right() + egui::style::ScrollStyle::solid().bar_inner_margin
            < w.surface_rect.right(),
        "the vertical bar is painted at the right edge"
    );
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
    let w = f.witness();
    let p = egui::pos2(w.surface_rect.center().x, w.inner_rect.top() - 12.0);
    assert!(w.surface_rect.contains(p));
    assert!(!w.inner_rect.contains(p));
    assert!(
        f.ctx
            .read_response(f.horizontal_id().with("area"))
            .unwrap()
            .interact_rect
            .contains(p)
    );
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
    drop(f);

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

#[test]
fn finger_1418_details_vertical_bar_exclusion_follows_painted_lane() {
    let style = egui::style::ScrollStyle::solid();
    for (zoom, panel_width) in [(1.0, 0.0), (1.25, 96.0)] {
        for position in 0..4 {
            let mut f = Fixture::new(GridViewMode::Details);
            f.left_panel_width = panel_width;
            f.ctx.set_zoom_factor(zoom);
            f.wide_details();
            f.settle_scrollbar_visibility();
            assert!((f.ctx.pixels_per_point() - zoom).abs() < 0.01);
            assert!(f.witness().surface_rect.left() > panel_width);
            f.horizontal_wheel(-10000.0);
            let max = f.horizontal_offset();
            assert!(max > 100.0);
            // Left, middle, a painted sliver, and a completely hidden bar in
            // the gutter (6..10 pt short of the right edge).
            let step = 1.0 / f.ctx.pixels_per_point();
            match position {
                0 | 1 => {
                    let back = if position == 0 { max } else { max * 0.5 };
                    f.horizontal_wheel(back);
                    assert!(
                        (f.horizontal_offset() - (max - back)).abs() < 0.2,
                        "horizontal setup {position} zoom {zoom}"
                    );
                }
                2 => {
                    // Content geometry rounds by physical pixels. Walk back one
                    // pixel at a time and choose the sliver from the drawn witness,
                    // leaving room in the shifted hit lane outside the old gutter.
                    let steps = ((style.allocated_width() + 2.0) / step).ceil() as usize;
                    for _ in 0..steps {
                        f.horizontal_wheel(step);
                        let w = f.witness();
                        let bar_left = w.inner_rect.right() + style.bar_inner_margin;
                        let painted_width = w.surface_rect.right() - bar_left;
                        if painted_width > 0.0 && painted_width <= 2.0 - step * 0.5 {
                            break;
                        }
                    }
                }
                3 => {
                    // Find a hidden bar while the old gutter still overlaps the
                    // list. Start 6 pt from the end and stay within the 10 pt bound.
                    f.horizontal_wheel(6.0);
                    let steps = (4.0 / step).floor() as usize;
                    for n in 0..=steps {
                        let w = f.witness();
                        let bar_left = w.inner_rect.right() + style.bar_inner_margin;
                        if bar_left >= w.surface_rect.right() {
                            break;
                        }
                        if n < steps {
                            f.horizontal_wheel(step);
                        }
                    }
                    assert!((5.99..=10.01).contains(&(max - f.horizontal_offset())));
                }
                _ => unreachable!(),
            }
            let x = f.horizontal_offset();
            let row = f.row_point(8);
            assert!((f.horizontal_offset() - x).abs() < 0.2);
            let w = f.witness();
            let bar_left = w.inner_rect.right() + style.bar_inner_margin;
            let visible = position == 2;
            assert_eq!(
                bar_left < w.surface_rect.right(),
                visible,
                "painted bar {position} zoom {zoom}"
            );
            let track = f
                .ctx
                .read_response(App::grid_scroll_transport_id(&f.ctx).with(1_usize))
                .expect("egui always registers the shifted vertical hit lane")
                .interact_rect;
            // The shifted hit rectangle is wider than the painted sliver. In
            // the hidden case it must not steal the finger from the list.
            let p = if visible {
                let painted_width = w.surface_rect.right() - bar_left;
                assert!((0.0..=2.0).contains(&painted_width) && painted_width > 0.0);
                assert!(x < max);
                let gutter_left = bar_left - style.bar_inner_margin;
                assert!(track.left() < gutter_left);
                let p = egui::pos2((track.left() + gutter_left) * 0.5, row.y);
                assert!(p.x < gutter_left);
                assert!(p.x < bar_left);
                p
            } else if position == 3 {
                let gutter_left = bar_left - style.bar_inner_margin;
                // Probe inside the old gutter as well as the shifted hit lane.
                let hit_left = gutter_left.max(track.left());
                let hit_right = track.right().min(w.surface_rect.right());
                assert!(hit_left < hit_right);
                egui::pos2((hit_left + hit_right) * 0.5, row.y)
            } else {
                egui::pos2(
                    track.right().min(w.surface_rect.right()) - step * 0.5,
                    row.y,
                )
            };
            assert!(track.contains(p) && w.surface_rect.contains(p));
            assert!(!f.start(p).drag);
            assert_eq!(f.witness().touch_owns_native_y, !visible);
            if visible {
                let moved = p + egui::vec2(0.0, 80.0);
                f.move_to(moved);
                f.end(moved);
                assert!(f.app.grid_scroll.offset() > 28.0);
                assert_eq!(f.fraction(), 0.0);
            } else {
                let moved = p - egui::vec2(0.0, 16.0);
                f.move_to(moved);
                assert!((f.witness().viewport_y - 16.0).abs() < 0.2);
                f.end(moved);
                f.finish_glide();
                assert_eq!(f.app.grid_scroll.offset(), 28.0);
            }
            assert!((f.horizontal_offset() - x).abs() < 0.2);
        }
    }
}

#[test]
fn finger_1418_details_blank_pinch_never_scrolls_horizontally() {
    for first_released in [None, Some(1), Some(2)] {
        let mut f = Fixture::new(GridViewMode::Details);
        f.app.items.truncate(3);
        f.app.thumbnails.truncate(3);
        f.app.image_metas.truncate(3);
        f.app.visible_indices.truncate(3);
        f.wide_details();
        let region = f
            .ctx
            .read_response(f.horizontal_id().with("area"))
            .unwrap()
            .interact_rect;
        let p = egui::pos2(region.center().x, region.bottom() - 40.0);
        let w = f.witness();
        assert!(p.y > w.content_top + 3.0 * 28.0);
        assert!(region.contains(p));
        let second = p + egui::vec2(50.0, 0.0);
        let x = f.horizontal_offset();
        f.start(p);
        assert_eq!(f.ctx.dragged_id(), Some(f.horizontal_id().with("area")));
        let moved = p - egui::vec2(80.0, 0.0);
        if let Some(first_released) = first_released {
            f.draw(vec![contact(2, egui::TouchPhase::Start, second)]);
            assert_eq!(f.horizontal_offset(), x);
            f.move_to(moved);
            assert_eq!(f.horizontal_offset(), x);
            if first_released == 1 {
                f.end(moved);
                assert_eq!(f.horizontal_offset(), x);
                let moved_second = second - egui::vec2(100.0, 0.0);
                assert!(
                    !f.draw(vec![
                        contact(2, egui::TouchPhase::Move, moved_second),
                        egui::Event::PointerMoved(moved_second)
                    ])
                    .drag
                );
                assert_eq!(f.horizontal_offset(), x);
                f.draw(vec![
                    contact(2, egui::TouchPhase::End, moved_second),
                    button(moved_second, false),
                    egui::Event::PointerGone,
                ]);
            } else {
                f.draw(vec![contact(2, egui::TouchPhase::End, second)]);
                assert_eq!(f.horizontal_offset(), x);
                let final_pos = moved - egui::vec2(30.0, 0.0);
                f.move_to(final_pos);
                assert_eq!(f.horizontal_offset(), x);
                f.end(final_pos);
            }
            assert_eq!(f.horizontal_offset(), x);
            assert_eq!(f.horizontal_state().velocity().x, 0.0);
            for _ in 0..4 {
                f.draw(vec![]);
                assert_eq!(f.horizontal_offset(), x);
                assert_eq!(f.horizontal_state().velocity().x, 0.0);
            }
        } else {
            f.move_to(moved);
            f.end(moved);
            assert!(f.horizontal_offset() > x + 1.0);
        }
    }
}

#[test]
fn finger_1418_details_widget_handoff_commits_glide_target() {
    for widget in 0..3 {
        let mut f = Fixture::new(GridViewMode::Details);
        // Use an overflowing list for the horizontal bar, and a fully visible
        // vertical bar for its own case.
        if widget == 1 {
            f.fitting_details();
        } else if widget == 2 {
            f.wide_details();
        }
        f.glide_from_small_drag();
        let w = f.witness();
        let p = match widget {
            0 => egui::pos2(w.surface_rect.left() + 120.0, w.surface_rect.top() + 10.0),
            1 => {
                let track = f
                    .ctx
                    .read_response(App::grid_scroll_transport_id(&f.ctx).with(1_usize))
                    .unwrap()
                    .interact_rect;
                // Within the handle before and after the one-row commit.
                egui::pos2(track.center().x, track.top() + 12.0)
            }
            2 => {
                let track = f
                    .ctx
                    .read_response(f.horizontal_id().with(0_usize))
                    .unwrap()
                    .interact_rect;
                egui::pos2(track.left() + 30.0, track.center().y)
            }
            _ => unreachable!(),
        };
        assert!(!f.start(p).drag);
        assert!(!f.witness().touch_owns_native_y);
        assert_eq!(f.fraction(), 0.0);
        assert_eq!(f.app.grid_scroll.offset(), 28.0, "widget {widget}");
        f.end(p);
    }
}

#[test]
fn finger_1418_details_pinch_settles_inherited_glide_fraction() {
    let mut f = Fixture::new(GridViewMode::Details);
    f.glide_from_small_drag();
    let p = f.row_point(8);
    f.start(p);
    assert!(f.fraction() > 0.0);
    let second = p + egui::vec2(50.0, 0.0);
    f.draw(vec![contact(2, egui::TouchPhase::Start, second)]);
    assert_eq!(f.fraction(), 0.0, "pinch settles without ScrollGridEnd");
    assert_eq!(f.app.grid_scroll.offset() % 28.0, 0.0);
    let settled = f.app.grid_scroll.offset();
    f.draw(vec![contact(2, egui::TouchPhase::End, second)]);
    f.end(p);
    assert_eq!(f.fraction(), 0.0);
    assert_eq!(f.app.grid_scroll.offset(), settled);
}

#[test]
fn finger_1418_details_touch_cancel_settles_drag_and_glide() {
    for glide in [false, true] {
        let mut f = Fixture::new(GridViewMode::Details);
        let p = f.row_point(8);
        f.start(p);
        let moved = p - egui::vec2(0.0, 16.0);
        f.move_to(moved);
        if glide {
            // Promotion ends the drag and starts a glide while contacts are
            // still held, so a real backend Cancel can interrupt the glide.
            f.draw(vec![contact(
                2,
                egui::TouchPhase::Start,
                moved + egui::vec2(50.0, 0.0),
            )]);
            f.freeze_glide();
        }
        assert!(f.fraction() > 0.0);
        let cancelled = f.draw(vec![
            touch(egui::TouchPhase::Cancel, moved),
            egui::Event::PointerGone,
        ]);
        assert!(!cancelled.drag);
        assert_eq!(f.fraction(), 0.0);
        assert_eq!(f.app.grid_scroll.offset() % 28.0, 0.0);
        assert!(!f.draw(vec![]).drag);
        assert_eq!(f.fraction(), 0.0);
        assert_eq!(f.witness().state.velocity().y, 0.0);
    }
}

struct TouchOwner1430Display;
impl winit::raw_window_handle::HasDisplayHandle for TouchOwner1430Display {
    fn display_handle(
        &self,
    ) -> Result<winit::raw_window_handle::DisplayHandle<'_>, winit::raw_window_handle::HandleError>
    {
        Err(winit::raw_window_handle::HandleError::Unavailable)
    }
}

fn touch_owner_1430_state(ctx: &egui::Context) -> egui_winit::State {
    egui_winit::State::new(
        ctx.clone(),
        egui::ViewportId::ROOT,
        &TouchOwner1430Display,
        Some(1.0),
        None,
        None,
    )
}

fn touch_owner_1430_position(p: egui::Pos2) -> winit::dpi::PhysicalPosition<f64> {
    winit::dpi::PhysicalPosition::new(f64::from(p.x), f64::from(p.y))
}

fn touch_owner_1430_finger(
    id: u64,
    phase: winit::event::TouchPhase,
    p: egui::Pos2,
) -> winit::event::WindowEvent {
    winit::event::WindowEvent::Touch(winit::event::Touch {
        device_id: winit::event::DeviceId::dummy(),
        phase,
        location: touch_owner_1430_position(p),
        force: None,
        id,
    })
}

fn touch_owner_1430_moved(p: egui::Pos2) -> winit::event::WindowEvent {
    winit::event::WindowEvent::CursorMoved {
        device_id: winit::event::DeviceId::dummy(),
        position: touch_owner_1430_position(p),
    }
}

fn touch_owner_1430_draw(
    f: &mut Fixture,
    state: &mut egui_winit::State,
    batch: impl IntoIterator<Item = winit::event::WindowEvent>,
) -> Frame {
    for event in batch {
        let _ = state.on_pointer_event(&event, 1.0).expect("pointer event");
    }
    f.draw(state.egui_input_mut().take().events)
}

const TOUCH_OWNER_1430_STRAYS: [&str; 8] = [
    "none",
    "before",
    "entered_same",
    "entered_next",
    "moved_same",
    "moved_next",
    "left_same",
    "left_next",
];

fn touch_owner_1430_start(
    f: &mut Fixture,
    state: &mut egui_winit::State,
    id: u64,
    tap: egui::Pos2,
    mouse: egui::Pos2,
    when: &str,
) -> Vec<Frame> {
    use winit::event::{DeviceId, TouchPhase as P, WindowEvent as W};
    let entered = || W::CursorEntered {
        device_id: DeviceId::dummy(),
    };
    let left = || W::CursorLeft {
        device_id: DeviceId::dummy(),
    };
    let down = touch_owner_1430_finger(id, P::Started, tap);
    let mut frames = Vec::new();
    if when == "before" {
        frames.push(touch_owner_1430_draw(f, state, [entered()]));
    }
    let (first, second) = match when {
        "entered_same" => (vec![down, entered()], vec![]),
        "entered_next" => (vec![down], vec![entered()]),
        "moved_same" => (vec![down, touch_owner_1430_moved(mouse)], vec![]),
        "moved_next" => (vec![down], vec![touch_owner_1430_moved(mouse)]),
        "left_same" => (vec![down, left()], vec![]),
        "left_next" => (vec![down], vec![left()]),
        "none" | "before" => (vec![down], vec![]),
        _ => unreachable!("{when}"),
    };
    frames.push(touch_owner_1430_draw(f, state, first));
    assert!(
        !f.app.folder_order_drag_active(&f.ctx),
        "{:?} {when}: reorder after first frame",
        f.app.settings.grid_view_mode
    );
    frames.push(touch_owner_1430_draw(f, state, second));
    assert!(
        !f.app.folder_order_drag_active(&f.ctx),
        "{:?} {when}: reorder after second frame",
        f.app.settings.grid_view_mode
    );
    frames
}

#[test]
fn touch_owner_1430_list_tap_survives_mouse_notifications_with_or_without_previous_menu() {
    use winit::event::{DeviceId, TouchPhase as P, WindowEvent as W};
    for mode in MODES {
        for long in [true, false] {
            for stray in TOUCH_OWNER_1430_STRAYS {
                let case = format!("{mode:?} previous_long_press={long} stray={stray}");
                let mut f = Fixture::new(mode);
                let mut state = touch_owner_1430_state(&f.ctx);
                let held = f.row_point(1);
                let tap = f.row_point(8);
                let mouse = f.row_point(3);
                touch_owner_1430_draw(&mut f, &mut state, [touch_owner_1430_moved(mouse)]);
                if long {
                    let first = touch_owner_1430_draw(
                        &mut f,
                        &mut state,
                        [touch_owner_1430_finger(1, P::Started, held)],
                    );
                    assert!(!first.drag, "{case}: long press start");
                    for _ in 0..100 {
                        assert!(!f.draw(vec![]).drag, "{case}: long press hold");
                        if f.app.context_menu_idx.is_some() {
                            break;
                        }
                    }
                    assert_eq!(
                        f.app.context_menu_idx.as_ref().map(|owner| owner.index),
                        Some(1),
                        "{case}"
                    );
                    // Model the native modal menu returning after a delayed finger End.
                    f.app.context_menu_idx = None;
                    f.time += 2.945;
                    let end = touch_owner_1430_draw(
                        &mut f,
                        &mut state,
                        [
                            W::CursorLeft {
                                device_id: DeviceId::dummy(),
                            },
                            touch_owner_1430_finger(1, P::Ended, held),
                        ],
                    );
                    assert!(!end.drag, "{case}: long press terminal");
                    f.draw(vec![]);
                }
                f.time += 0.449;
                let mut frames = touch_owner_1430_start(&mut f, &mut state, 2, tap, mouse, stray);
                for batch in [
                    vec![],
                    vec![touch_owner_1430_finger(2, P::Ended, tap)],
                    vec![],
                ] {
                    frames.push(touch_owner_1430_draw(&mut f, &mut state, batch));
                }
                assert_eq!(drag_frames(&frames), [], "{case}");
                assert_eq!(f.app.selected, Some(8), "{case}");
            }
        }
    }
}

#[test]
fn touch_owner_1430_list_long_press_survives_mouse_notifications() {
    use winit::event::TouchPhase as P;
    for mode in MODES {
        for stray in TOUCH_OWNER_1430_STRAYS {
            let case = format!("{mode:?} stray={stray}");
            let mut f = Fixture::new(mode);
            let mut state = touch_owner_1430_state(&f.ctx);
            let tap = f.row_point(8);
            let mouse = f.row_point(3);
            touch_owner_1430_draw(&mut f, &mut state, [touch_owner_1430_moved(mouse)]);
            let frames = touch_owner_1430_start(&mut f, &mut state, 1, tap, mouse, stray);
            assert_eq!(drag_frames(&frames), [], "{case}");
            for _ in 0..100 {
                assert!(!f.draw(vec![]).drag, "{case}: held");
                if f.app.context_menu_idx.is_some() {
                    break;
                }
            }
            assert_eq!(
                f.app.context_menu_idx.as_ref().map(|owner| owner.index),
                Some(8),
                "{case}"
            );
            f.app.context_menu_idx = None;
            assert!(
                !touch_owner_1430_draw(
                    &mut f,
                    &mut state,
                    [touch_owner_1430_finger(1, P::Ended, tap)]
                )
                .drag,
                "{case}: terminal"
            );
        }
    }
}

fn touch_owner_1430_manual_order_fixture() -> Fixture {
    let mut f = Fixture::new(GridViewMode::Thumbnail);
    let folder = PathBuf::from("C:/finger-drag");
    // Fixture already draws direct children of this folder. Give it the owner that a
    // completed listing without a stored order gives, then switch to the manual order.
    f.app.settings.sort_order = crate::settings::SortOrder::FileName;
    *f.app.folder_order = crate::folder_order::FolderOrderState::from_listing(
        &folder,
        crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
        Default::default(),
    );
    f.app.current_folder = Some(folder);
    let _ = f.app.folder_order.enter_manual();
    assert!(f.app.folder_manual_order_drag_enabled());
    f
}

#[test]
fn touch_owner_1430_manual_order_list_does_not_start_reorder() {
    use winit::event::{DeviceId, ElementState, MouseButton, TouchPhase as P, WindowEvent as W};
    {
        // Control: the same movement by a pressed mouse does start the reorder here.
        let mut f = touch_owner_1430_manual_order_fixture();
        let from = f.row_point(8);
        let to = f.row_point(3);
        let mut state = touch_owner_1430_state(&f.ctx);
        touch_owner_1430_draw(&mut f, &mut state, [touch_owner_1430_moved(from)]);
        touch_owner_1430_draw(
            &mut f,
            &mut state,
            [W::MouseInput {
                device_id: DeviceId::dummy(),
                state: ElementState::Pressed,
                button: MouseButton::Left,
            }],
        );
        touch_owner_1430_draw(&mut f, &mut state, [touch_owner_1430_moved(to)]);
        assert!(f.app.folder_order_drag_active(&f.ctx), "mouse control");
    }
    for stray in TOUCH_OWNER_1430_STRAYS {
        let mut f = touch_owner_1430_manual_order_fixture();
        let original = f.app.items.clone();
        let revision = f.app.folder_order.order_revision;
        let tap = f.row_point(8);
        let mouse = f.row_point(3);
        let mut state = touch_owner_1430_state(&f.ctx);
        touch_owner_1430_draw(&mut f, &mut state, [touch_owner_1430_moved(mouse)]);
        // The shared start helper rejects a reorder after each of its frames.
        let frames = touch_owner_1430_start(&mut f, &mut state, 1, tap, mouse, stray);
        assert_eq!(drag_frames(&frames), [], "{stray}");
        let end = touch_owner_1430_draw(
            &mut f,
            &mut state,
            [touch_owner_1430_finger(1, P::Ended, tap)],
        );
        assert!(!end.drag, "{stray}");
        assert_eq!(f.app.selected, Some(8), "{stray}");
        assert_eq!(f.app.items, original, "{stray}");
        assert_eq!(f.app.folder_order.order_revision, revision, "{stray}");
    }
}

#[test]
fn touch_owner_1430_list_tap_after_native_drag_cleanup_ignores_stale_mouse_hold() {
    use winit::event::{DeviceId, ElementState, MouseButton, TouchPhase as P, WindowEvent as W};
    for mode in MODES {
        for same_batch in [false, true] {
            let case = format!("{mode:?} same_batch={same_batch}");
            let mut f = Fixture::new(mode);
            let mut state = touch_owner_1430_state(&f.ctx);
            let from = f.row_point(1);
            let tap = f.row_point(8);
            let mouse = f.row_point(3);
            touch_owner_1430_draw(&mut f, &mut state, [touch_owner_1430_moved(from)]);
            touch_owner_1430_draw(
                &mut f,
                &mut state,
                [W::MouseInput {
                    device_id: DeviceId::dummy(),
                    state: ElementState::Pressed,
                    button: MouseButton::Left,
                }],
            );
            let drag = touch_owner_1430_draw(&mut f, &mut state, [touch_owner_1430_moved(mouse)]);
            assert!(drag.drag, "{case}: physical file drag must start");
            assert!(f.ctx.input(|i| i.pointer.primary_down()), "{case}");
            // SHDoDragDrop consumed Up. Run the existing next-frame cleanup and flag consumption.
            f.app.native_drag_just_finished = true;
            f.time += 1.0 / 60.0;
            f.ctx
                .run_pass(
                    egui::RawInput {
                        time: Some(f.time),
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(640.0, f.screen_height),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        f.app.input_pointer_and_ime(ctx);
                        assert!(!ctx.input(|i| i.pointer.primary_down()), "{case}: cleanup");
                        f.app.post_render_native_drag(ctx);
                    },
                )
                .drop_without_applying_deltas();
            assert!(!f.app.native_drag_just_finished, "{case}");
            f.app.selected = None;
            f.draw(vec![]);
            let start = touch_owner_1430_finger(1, P::Started, tap);
            let moved = touch_owner_1430_moved(mouse);
            let end = touch_owner_1430_finger(1, P::Ended, tap);
            let frames = if same_batch {
                vec![touch_owner_1430_draw(
                    &mut f,
                    &mut state,
                    [start, moved, end],
                )]
            } else {
                vec![
                    touch_owner_1430_draw(&mut f, &mut state, [start, moved]),
                    touch_owner_1430_draw(&mut f, &mut state, [end]),
                ]
            };
            assert_eq!(drag_frames(&frames), [], "{case}");
            assert_eq!(f.app.selected, Some(8), "{case}");
        }
    }
}
