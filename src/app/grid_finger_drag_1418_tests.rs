//! §1.1418: a finger on a list item must scroll the list, never start a file drag.
//! Every case runs the same events in the thumbnail view as a control.
use super::*;
use crate::settings::GridViewMode;

const MODES: [GridViewMode; 2] = [GridViewMode::Thumbnail, GridViewMode::Details];

struct Frame {
    drag: bool,
    touch_derived: bool,
    offset: f32,
}

struct Fixture {
    app: AppTestEnvForTest,
    ctx: egui::Context,
    time: f64,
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
        };
        fixture.draw(vec![]);
        fixture.draw(vec![]);
        fixture
    }

    fn draw(&mut self, events: Vec<egui::Event>) -> Frame {
        self.time += 1.0 / 60.0;
        let app = &mut self.app;
        let mut touch_derived = false;
        self.ctx
            .run_pass(
                egui::RawInput {
                    time: Some(self.time),
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(640.0, 481.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    app.process_scroll(ctx);
                    ctx.root_ui(|ui| {
                        let _ = app.render_grid(ui);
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
        }
    }

    fn item_point(&mut self) -> egui::Pos2 {
        self.app.selected = Some(8);
        self.app.selected_cell_rect = None;
        self.draw(vec![]);
        let rect = self.app.selected_cell_rect.expect("item 8 must be drawn");
        self.app.selected = None;
        self.draw(vec![]);
        rect.center()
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
    egui::Event::Touch {
        device_id: egui::TouchDeviceId(1),
        id: egui::TouchId(1),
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
