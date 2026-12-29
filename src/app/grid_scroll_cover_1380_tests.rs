//! Real MainGrid frames, with identical uncovered controls for every input route.
use super::*;
use crate::settings::{DetailsSelectionBarMode, GridViewMode};
use crate::ui_main::{
    GridScrollRenderWitness, grid_scroll_render_witness, grid_touch_scroll_remainder,
};

#[derive(Clone, Copy, Debug)]
enum Cover {
    None,
    Origin,
    Menu,
    Vst,
    Popup,
}
struct Fixture {
    app: AppTestEnvForTest,
    ctx: egui::Context,
    time: f64,
    cover: Cover,
    draw_origin_modal: bool,
    discard_once: bool,
}
impl Fixture {
    fn new(details: bool) -> Self {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let mut app = setup_app_for_test();
        app.items = (0..80)
            .map(|i| GridItem::Folder(PathBuf::from(format!("C:/scroll-cover/{i:02}"))))
            .collect();
        app.thumbnails = vec![ThumbnailState::Failed; 80];
        app.image_metas = vec![None; 80];
        app.visible_indices = (0..80).collect();
        app.items_are_drive_list = false;
        app.settings.grid_view_mode = if details {
            GridViewMode::Details
        } else {
            GridViewMode::Thumbnail
        };
        app.settings.details_selection_bar_mode = DetailsSelectionBarMode::Hidden;
        app.settings.grid_cols = 4;
        app.grid_scroll.set_reveal_requested(false);
        app.grid_scroll.request_edge(GridScrollIntent::Bottom);
        let mut fixture = Self {
            app,
            ctx,
            time: 0.0,
            cover: Cover::None,
            draw_origin_modal: false,
            discard_once: false,
        };
        fixture.draw(vec![]);
        fixture.draw(vec![]);
        fixture
    }
    fn draw(&mut self, events: Vec<egui::Event>) -> GridScrollRenderWitness {
        *self.draw_passes(events, None).last().unwrap()
    }
    fn draw_passes(
        &mut self,
        events: Vec<egui::Event>,
        second_pass_cover: Option<Cover>,
    ) -> Vec<GridScrollRenderWitness> {
        use crate::ui_dialogs::origin_missing::*;
        self.time += 1.0 / 60.0;
        let cover = self.cover;
        let draw_origin_modal = self.draw_origin_modal;
        let discard_once = self.discard_once || second_pass_cover.is_some();
        let app = &mut self.app;
        let mut passes = Vec::new();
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
                    let cover = if ctx.current_pass_index() == 0 {
                        cover
                    } else {
                        second_pass_cover.unwrap_or(cover)
                    };
                    if ctx.current_pass_index() == 0 || second_pass_cover.is_some() {
                        app.origin_missing_prompt = matches!(cover, Cover::Origin).then(|| {
                            Box::new(OriginMissingPrompt {
                                kind: OriginMissingKind::BookPage,
                                path: "C:/missing/page.jpg".into(),
                                page: None,
                                parent_exists: false,
                            })
                        });
                        app.context_menu_idx = matches!(cover, Cover::Menu)
                            .then(|| app.capture_grid_context_menu_owner(0));
                        app.show_vst3_manager = matches!(cover, Cover::Vst);
                    }
                    if matches!(cover, Cover::Popup) {
                        egui::Popup::open_id(ctx, egui::Id::unique("scroll_cover_1380_popup"));
                    } else {
                        egui::Popup::close_id(ctx, egui::Id::unique("scroll_cover_1380_popup"));
                    }
                    if draw_origin_modal {
                        app.show_origin_missing_dialog(ctx);
                    }
                    if second_pass_cover.is_some() {
                        assert_eq!(app.grid_scroll_covered(ctx), !matches!(cover, Cover::None));
                    }
                    app.process_scroll(ctx);
                    ctx.root_ui(|ui| {
                        app.render_grid(ui);
                    });
                    passes.push(
                        grid_scroll_render_witness(ctx, app.grid_scroll_context_id())
                            .expect("actual grid viewport"),
                    );
                    if discard_once && ctx.current_pass_index() == 0 {
                        ctx.request_discard("scroll_cover_1380 replay test");
                    }
                },
            )
            .drop_without_applying_deltas();
        if let Some(cover) = second_pass_cover {
            assert_eq!(passes.len(), 2, "both cover states must be rendered");
            self.cover = cover;
        }
        passes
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
    fn point(&self) -> egui::Pos2 {
        let witness =
            grid_scroll_render_witness(&self.ctx, self.app.grid_scroll_context_id()).unwrap();
        let area = self
            .ctx
            .read_response(App::grid_scroll_transport_id(&self.ctx).with("area"))
            .expect("native background response")
            .interact_rect
            .intersect(witness.surface_rect);
        let geometry = self.app.grid_scroll.geometry();
        let natural = self.app.items.len().div_ceil(geometry.cols) as f32 * geometry.row_h;
        let blank = geometry.content_h - natural;
        assert!(
            blank > 0.0,
            "fixture must expose real background: {geometry:?}"
        );
        egui::pos2(area.center().x, area.bottom() - blank * 0.5)
    }
    fn bar_track(&self) -> egui::Pos2 {
        let response = self
            .ctx
            .read_response(App::grid_scroll_transport_id(&self.ctx).with(1_usize))
            .expect("real native vertical bar");
        let witness =
            grid_scroll_render_witness(&self.ctx, self.app.grid_scroll_context_id()).unwrap();
        let rect = response.interact_rect.intersect(witness.surface_rect);
        assert!(rect.is_positive());
        egui::pos2(rect.center().x, rect.top() + rect.height() * 0.2)
    }
    fn mouse_coast(&mut self) -> GridScrollRenderWitness {
        let p = self.point();
        self.mouse_press(p);
        let moved = p + egui::vec2(0.0, 65.0);
        self.mouse_move(moved);
        self.mouse_release(moved)
    }
    fn mouse_press(&mut self, p: egui::Pos2) -> GridScrollRenderWitness {
        self.draw(vec![egui::Event::PointerMoved(p), button(p, true)])
    }
    fn mouse_move(&mut self, p: egui::Pos2) -> GridScrollRenderWitness {
        self.draw(vec![egui::Event::PointerMoved(p)])
    }
    fn mouse_release(&mut self, p: egui::Pos2) -> GridScrollRenderWitness {
        self.draw(vec![button(p, false)])
    }
    fn cell_point(&mut self) -> (usize, egui::Pos2) {
        let index = self.app.items.len() - 1;
        self.app.selected = Some(index);
        self.app.selected_cell_rect = None;
        let witness = self.draw(vec![]);
        let rect = self
            .app
            .selected_cell_rect
            .expect("last visible cell must be drawn")
            .intersect(witness.inner_rect);
        assert!(rect.is_positive(), "cell must be in the actual viewport");
        self.app.selected = None;
        (index, rect.center())
    }
    fn start(&mut self, p: egui::Pos2) -> GridScrollRenderWitness {
        self.draw(vec![
            touch(1, egui::TouchPhase::Start, p),
            egui::Event::PointerMoved(p),
            button(p, true),
        ])
    }
    fn move_to(&mut self, p: egui::Pos2) -> GridScrollRenderWitness {
        self.draw(vec![
            touch(1, egui::TouchPhase::Move, p),
            egui::Event::PointerMoved(p),
        ])
    }
    fn end(&mut self, p: egui::Pos2) -> GridScrollRenderWitness {
        self.draw(vec![
            touch(1, egui::TouchPhase::End, p),
            button(p, false),
            egui::Event::PointerGone,
        ])
    }
    fn effective_y(&self) -> f32 {
        self.app.grid_scroll.offset() + self.fraction()
    }
}
fn touch(id: u64, phase: egui::TouchPhase, pos: egui::Pos2) -> egui::Event {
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
fn wheel(ctrl: bool) -> egui::Event {
    egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, 120.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: egui::Modifiers {
            ctrl,
            ..Default::default()
        },
    }
}
fn close(a: f32, b: f32) {
    assert!((a - b).abs() < 0.6, "{a} != {b}");
}

fn assert_frozen(frame: GridScrollRenderWitness, y: f32) {
    close(frame.viewport_y, y);
    close(frame.state.unclamped_offset().y, y);
    assert_eq!(frame.state.velocity().y, 0.0);
}

#[test]
fn scroll_cover_1380_each_cover_blocks_swipe_pinch_wheel_and_ctrl_wheel() {
    for cover in [Cover::Origin, Cover::Menu, Cover::Vst, Cover::Popup] {
        for operation in 0..4 {
            let mut deltas = Vec::new();
            for covered in [false, true] {
                let mut f = Fixture::new(false);
                if covered {
                    f.cover = cover;
                }
                let p = f.point();
                let before_y = f.effective_y();
                let before_cols = f.app.settings.grid_cols;
                match operation {
                    0 => {
                        f.start(p);
                        f.move_to(p + egui::vec2(0.0, 73.0));
                    }
                    1 => {
                        f.start(p);
                        let q = p - egui::vec2(80.0, 0.0);
                        f.draw(vec![touch(2, egui::TouchPhase::Start, q)]);
                        f.draw(vec![
                            touch(1, egui::TouchPhase::Move, p + egui::vec2(60.0, 0.0)),
                            touch(2, egui::TouchPhase::Move, q - egui::vec2(60.0, 0.0)),
                        ]);
                    }
                    _ => {
                        f.draw(vec![egui::Event::PointerMoved(p), wheel(operation == 3)]);
                    }
                }
                let changed = if operation == 1 || operation == 3 {
                    f.app.settings.grid_cols != before_cols
                } else {
                    (f.effective_y() - before_y).abs() > 1.0
                };
                if covered {
                    assert!(!changed, "cover={cover:?} operation={operation}");
                    assert_eq!(f.fraction(), 0.0);
                }
                deltas.push(changed);
            }
            assert_eq!(
                deltas,
                [true, false],
                "uncovered control must move: {cover:?} operation={operation}"
            );
        }
    }
}

#[test]
fn scroll_cover_1380_swipe_interrupt_retires_same_finger_until_new_contact() {
    for details in [false, true] {
        for interrupted in [false, true] {
            let mut f = Fixture::new(details);
            let p = f.point();
            f.start(p);
            let moved = f.move_to(p + egui::vec2(0.0, 73.0));
            let before = moved.viewport_y;
            assert_eq!(
                f.ctx.dragged_id(),
                Some(App::grid_scroll_transport_id(&f.ctx).with("area")),
                "real native background must be captured before the cover"
            );
            if interrupted {
                f.cover = Cover::Origin;
            }
            let settled = f.move_to(p + egui::vec2(0.0, 83.0));
            if interrupted {
                assert_eq!(f.fraction(), 0.0);
                close(settled.state.velocity().y, 0.0);
            }
            f.cover = Cover::None;
            let after = f.move_to(p + egui::vec2(0.0, 123.0));
            if interrupted {
                close(after.viewport_y, settled.viewport_y);
            } else {
                assert!((after.viewport_y - before).abs() > 1.0);
            }
            f.end(p + egui::vec2(0.0, 123.0));
            f.draw(vec![]);
            f.app.grid_scroll.request_edge(GridScrollIntent::Bottom);
            f.draw(vec![]);
            let fresh = f.point();
            let base = f.draw(vec![]).viewport_y;
            f.start(fresh);
            let renewed = f.move_to(fresh + egui::vec2(0.0, 63.0));
            assert!(
                (renewed.viewport_y - base).abs() > 1.0,
                "new contact must move details={details}"
            );
        }
    }
}

#[test]
fn scroll_cover_1380_pinch_interrupt_saves_once_and_requires_new_pinch() {
    for interrupted in [false, true] {
        let mut f = Fixture::new(false);
        let p = f.point();
        let q = p - egui::vec2(80.0, 0.0);
        f.start(p);
        f.draw(vec![touch(2, egui::TouchPhase::Start, q)]);
        f.draw(vec![
            touch(1, egui::TouchPhase::Move, p + egui::vec2(30.0, 0.0)),
            touch(2, egui::TouchPhase::Move, q - egui::vec2(30.0, 0.0)),
        ]);
        let cols = f.app.settings.grid_cols;
        assert!(cols < 4);
        let saved = crate::settings::save_generation();
        if interrupted {
            f.cover = Cover::Origin;
        }
        f.draw(vec![]);
        if interrupted {
            assert_eq!(crate::settings::save_generation(), saved + 1);
        }
        let finished = crate::settings::save_generation();
        f.cover = Cover::None;
        f.draw(vec![
            touch(1, egui::TouchPhase::Move, p + egui::vec2(160.0, 0.0)),
            touch(2, egui::TouchPhase::Move, q - egui::vec2(160.0, 0.0)),
        ]);
        if interrupted {
            assert_eq!(f.app.settings.grid_cols, cols);
            assert_eq!(crate::settings::save_generation(), finished);
        } else {
            assert!(f.app.settings.grid_cols < cols);
        }
        f.draw(vec![
            touch(1, egui::TouchPhase::End, p),
            touch(2, egui::TouchPhase::End, q),
            button(p, false),
            egui::Event::PointerGone,
        ]);
        f.draw(vec![]);
        let cols = f.app.settings.grid_cols;
        f.start(p);
        f.draw(vec![touch(2, egui::TouchPhase::Start, q)]);
        f.draw(vec![
            touch(1, egui::TouchPhase::Move, p - egui::vec2(25.0, 0.0)),
            touch(2, egui::TouchPhase::Move, q + egui::vec2(25.0, 0.0)),
        ]);
        assert!(f.app.settings.grid_cols > cols, "fresh pinch must work");
    }
}

#[test]
fn scroll_cover_1380_glide_and_details_inertia_stop_after_cover() {
    for details in [false, true] {
        let mut changed = Vec::new();
        for interrupted in [false, true] {
            let mut f = Fixture::new(details);
            let p = f.point();
            f.start(p);
            f.move_to(p + egui::vec2(0.0, 35.0));
            f.move_to(p + egui::vec2(0.0, 73.0));
            let ended = f.end(p + egui::vec2(0.0, 73.0));
            if details {
                assert!(ended.state.velocity().y.abs() > 1.0);
            }
            if interrupted {
                f.cover = Cover::Origin;
            }
            let first = f.draw(vec![]);
            let second = f.draw(vec![]);
            if interrupted {
                close(first.viewport_y, second.viewport_y);
                assert_eq!(f.fraction(), 0.0);
            }
            f.cover = Cover::None;
            let terminal = f.draw(vec![]);
            if interrupted {
                close(terminal.viewport_y, second.viewport_y);
            }
            changed.push((terminal.viewport_y - ended.viewport_y).abs() > 0.6);
        }
        assert!(
            changed[0],
            "uncovered release must keep moving details={details}"
        );
    }
}

#[test]
fn scroll_cover_1380_mouse_background_drag_stops_under_cover() {
    for details in [false, true] {
        for covered in [false, true] {
            let mut f = Fixture::new(details);
            let p = f.point();
            let before = f.app.grid_scroll.offset();
            if covered {
                f.cover = Cover::Origin;
            }
            let down = f.mouse_press(p);
            let moved = f.mouse_move(p + egui::vec2(0.0, 80.0));
            if covered {
                assert_frozen(down, before);
                assert_frozen(moved, before);
            } else {
                assert!((moved.viewport_y - before).abs() > 1.0);
            }
        }
    }
}

#[test]
fn scroll_cover_1380_item_input_wait_keeps_same_swipe_recognizer() {
    for blocked in [false, true] {
        let mut f = Fixture::new(false);
        let p = f.point();
        f.start(p);
        f.move_to(p + egui::vec2(0.0, 33.0));
        if blocked {
            let path = f.app.tmp.path().to_path_buf();
            f.app.begin_context_jump_to_folder(
                crate::ui_dialogs::context_menu::JumpToFolderRequest {
                    destination:
                        crate::ui_dialogs::context_menu::JumpToFolderDestination::PhysicalDirectory(
                            path,
                        ),
                    selection: crate::ui_dialogs::context_menu::JumpToFolderSelection::None,
                    origin: None,
                },
            );
            assert!(f.app.grid_item_input_block().is_some());
        }
        assert!(
            !f.app.grid_scroll_covered(&f.ctx),
            "wait alone must not cover"
        );
        f.move_to(p + egui::vec2(0.0, 43.0));
        if blocked {
            f.app
                .cancel_folder_pane_open(PaneOpenRestoreExit::Abandoned);
        }
        let before = f.effective_y();
        f.move_to(p + egui::vec2(0.0, 93.0));
        assert!(
            (f.effective_y() - before).abs() > 1.0,
            "same touch resumes blocked={blocked}"
        );
    }
}

#[test]
fn scroll_cover_1380_details_swipe_with_each_cover_has_uncovered_control() {
    for cover in [Cover::Origin, Cover::Menu, Cover::Vst, Cover::Popup] {
        for covered in [false, true] {
            let mut f = Fixture::new(true);
            let p = f.point();
            if covered {
                f.cover = cover;
            }
            let initial = f.draw(vec![]).viewport_y;
            f.start(p);
            let moved = f.move_to(p + egui::vec2(0.0, 73.0));
            if covered {
                close(initial, moved.viewport_y);
                assert_eq!(f.fraction(), 0.0);
            } else {
                assert!(
                    (initial - moved.viewport_y).abs() > 1.0,
                    "uncovered details swipe must move"
                );
            }
        }
    }
}

#[test]
fn scroll_cover_1380_cell_taps_match_mouse_selection_under_each_cover() {
    for details in [false, true] {
        for cover in [
            Cover::None,
            Cover::Origin,
            Cover::Menu,
            Cover::Vst,
            Cover::Popup,
        ] {
            let mut results = Vec::new();
            for is_touch in [false, true] {
                let mut f = Fixture::new(details);
                let (index, point) = f.cell_point();
                f.cover = cover;
                f.draw(vec![]);
                if is_touch {
                    f.start(point);
                    f.end(point);
                } else {
                    f.draw(vec![egui::Event::PointerMoved(point), button(point, true)]);
                    f.draw(vec![button(point, false), egui::Event::PointerGone]);
                }
                // In the production primary dispatcher, only an egui popup blocks
                // cell input. These app-owned covers preserve cell press/release;
                // any_dialog_open/context_menu_idx cancel background pairing only.
                let expected = if matches!(cover, Cover::Popup) {
                    None
                } else {
                    Some(index)
                };
                assert_eq!(
                    f.app.selected, expected,
                    "details={details} cover={cover:?} touch={is_touch}"
                );
                results.push(f.app.selected);
            }
            assert_eq!(
                results[0], results[1],
                "tap must match mouse: details={details} cover={cover:?}"
            );
        }
    }
}

#[test]
fn scroll_cover_1380_contact_started_covered_cannot_resume_scroll_or_click_after_close() {
    for details in [false, true] {
        for cover in [Cover::Origin, Cover::Menu, Cover::Vst, Cover::Popup] {
            for covered_start in [false, true] {
                let mut f = Fixture::new(details);
                let (_, point) = f.cell_point();
                if covered_start {
                    f.cover = cover;
                }
                f.start(point);
                let before = f.draw(vec![]).viewport_y;
                f.cover = Cover::None;
                let moved = f.move_to(point + egui::vec2(0.0, 73.0));
                let ended = f.end(point + egui::vec2(0.0, 73.0));
                if covered_start {
                    close(before, moved.viewport_y);
                    close(before, ended.viewport_y);
                    assert_eq!(f.fraction(), 0.0);
                } else {
                    assert!(
                        (before - moved.viewport_y).abs() > 1.0,
                        "uncovered contact must scroll"
                    );
                }
                assert_eq!(
                    f.app.selected, None,
                    "a moved contact cannot become a cell click"
                );
            }
        }
    }
}

#[test]
fn scroll_cover_1380_contact_started_covered_cannot_acquire_pinch_after_close() {
    for cover in [Cover::Origin, Cover::Menu, Cover::Vst, Cover::Popup] {
        for covered_start in [false, true] {
            let mut f = Fixture::new(false);
            let (_, point) = f.cell_point();
            let second = point - egui::vec2(80.0, 0.0);
            if covered_start {
                f.cover = cover;
            }
            f.start(point);
            f.cover = Cover::None;
            let cols = f.app.settings.grid_cols;
            f.draw(vec![touch(2, egui::TouchPhase::Start, second)]);
            let moved = f.draw(vec![
                touch(1, egui::TouchPhase::Move, point + egui::vec2(60.0, 0.0)),
                egui::Event::PointerMoved(point + egui::vec2(60.0, 0.0)),
                touch(2, egui::TouchPhase::Move, second - egui::vec2(60.0, 0.0)),
            ]);
            if covered_start {
                assert_eq!(f.app.settings.grid_cols, cols);
                assert!(!moved.pinch_owns_scroll);
            } else {
                assert!(
                    f.app.settings.grid_cols < cols,
                    "uncovered contact must become pinch"
                );
                assert!(moved.pinch_owns_scroll);
            }
        }
    }
}

#[test]
fn scroll_cover_1380_release_and_cover_same_frame_clear_native_velocity_in_both_views() {
    for details in [false, true] {
        for second_contact in [false, true] {
            for covered in [false, true] {
                let mut f = Fixture::new(details);
                let p = f.point();
                let initial = f.app.grid_scroll.offset();
                f.start(p);
                f.move_to(p + egui::vec2(0.0, 30.0));
                let moved = f.move_to(p + egui::vec2(0.0, 65.0));
                assert!(
                    (moved.viewport_y - initial).abs() > 1.0,
                    "same initial swipe must move"
                );
                if second_contact {
                    f.draw(vec![touch(
                        2,
                        egui::TouchPhase::Start,
                        p - egui::vec2(50.0, 0.0),
                    )]);
                }
                if covered {
                    f.cover = Cover::Origin;
                }
                let released = f.end(p + egui::vec2(0.0, 65.0));
                if covered {
                    close(released.state.velocity().y, 0.0);
                }
                let mut last = released;
                for _ in 0..4 {
                    let idle = f.draw(vec![]);
                    if covered {
                        close(idle.viewport_y, released.viewport_y);
                        close(idle.state.velocity().y, 0.0);
                    }
                    last = idle;
                }
                if !covered && !second_contact {
                    assert!(
                        (last.viewport_y - released.viewport_y).abs() > 0.6
                            || released.state.velocity().y.abs() > 1.0,
                        "uncovered release must coast or glide details={details}"
                    );
                }
                f.cover = Cover::None;
                let closed = f.draw(vec![]);
                if covered {
                    close(closed.viewport_y, released.viewport_y);
                    close(closed.state.velocity().y, 0.0);
                }
            }
        }
    }
}

#[test]
fn scroll_cover_1380_bar_track_stays_frozen_across_uncover_for_touch_and_mouse() {
    for details in [false, true] {
        for is_touch in [false, true] {
            for covered in [false, true] {
                let mut f = Fixture::new(details);
                let p = f.bar_track();
                let initial = f.draw(vec![]).viewport_y;
                if covered {
                    f.cover = Cover::Origin;
                }
                let down = if is_touch {
                    f.start(p)
                } else {
                    f.mouse_press(p)
                };
                let first_move = p + egui::vec2(0.0, 40.0);
                let dragged = if is_touch {
                    f.move_to(first_move)
                } else {
                    f.mouse_move(first_move)
                };
                if covered {
                    assert_frozen(down, initial);
                    assert_frozen(dragged, initial);
                } else if !is_touch {
                    assert!(
                        (down.state.unclamped_offset().y - initial).abs() > 1.0,
                        "track press"
                    );
                    assert!(
                        (dragged.state.unclamped_offset().y - down.state.unclamped_offset().y)
                            .abs()
                            > 1.0,
                        "bar drag"
                    );
                }
                f.cover = Cover::None;
                let last_move = p + egui::vec2(0.0, 80.0);
                let moved = if is_touch {
                    f.move_to(last_move)
                } else {
                    f.mouse_move(last_move)
                };
                let end = if is_touch {
                    f.end(last_move)
                } else {
                    f.mouse_release(last_move)
                };
                if covered {
                    assert_frozen(moved, initial);
                    assert_frozen(end, initial);
                    for _ in 0..3 {
                        assert_frozen(f.draw(vec![]), initial);
                    }
                } else {
                    assert!(
                        (end.viewport_y - initial).abs() > 1.0,
                        "uncovered track/drag must work details={details} touch={is_touch}"
                    );
                }
            }
        }
    }
}

#[test]
fn scroll_cover_1380_mouse_release_coast_stops_under_cover() {
    for details in [false, true] {
        for (covered_press, covered_release) in [(false, false), (true, true), (false, true)] {
            let mut f = Fixture::new(details);
            let p = f.point();
            if covered_press {
                f.cover = Cover::Origin;
            }
            f.mouse_press(p);
            let moved = p + egui::vec2(0.0, 65.0);
            f.mouse_move(moved);
            let canonical = f.app.grid_scroll.offset();
            if covered_release {
                f.cover = Cover::Origin;
            }
            let ended = f.mouse_release(moved);
            if covered_release {
                assert_frozen(ended, canonical);
            } else {
                assert!(ended.state.velocity().y.abs() > 1.0);
            }
            let mut coast_moved = false;
            for _ in 0..4 {
                let idle = f.draw(vec![]);
                if covered_release {
                    assert_frozen(idle, canonical);
                }
                coast_moved |= (idle.viewport_y - ended.viewport_y).abs() > 0.6;
            }
            if !covered_release {
                assert!(coast_moved, "real mouse release inertia details={details}");
            }
        }
    }
}

#[test]
fn scroll_cover_1380_mouse_held_capture_retires_until_fresh_press() {
    for details in [false, true] {
        for bar in [false, true] {
            for covered_start in [false, true] {
                for interrupted in [false, true] {
                    let mut f = Fixture::new(details);
                    let p = if bar { f.bar_track() } else { f.point() };
                    let step = if bar {
                        40.0
                    } else {
                        f.app.grid_scroll.geometry().row_h
                    };
                    if interrupted && covered_start {
                        f.cover = Cover::Origin;
                    }
                    f.mouse_press(p);
                    let first = f.mouse_move(p + egui::vec2(0.0, step));
                    let canonical = f.app.grid_scroll.offset();
                    if interrupted {
                        f.cover = Cover::Origin;
                    }
                    let covered_move = f.mouse_move(p + egui::vec2(0.0, 2.0 * step));
                    if interrupted {
                        assert_frozen(covered_move, canonical);
                    } else {
                        assert!(
                            (covered_move.state.unclamped_offset().y
                                - first.state.unclamped_offset().y)
                                .abs()
                                > 1.0
                        );
                    }
                    f.cover = Cover::None;
                    let last_pos = p + egui::vec2(0.0, 3.0 * step);
                    let moved = f.mouse_move(last_pos);
                    let released = f.mouse_release(last_pos);
                    if interrupted {
                        assert_frozen(moved, canonical);
                        assert_frozen(released, canonical);
                        assert_frozen(f.draw(vec![]), canonical);
                    } else {
                        assert!(
                            (moved.state.unclamped_offset().y
                                - covered_move.state.unclamped_offset().y)
                                .abs()
                                > 1.0
                        );
                        if !bar {
                            assert!(released.state.velocity().y.abs() > 1.0);
                        }
                    }

                    // Restore identical geometry/position for an ordinary fresh press.
                    f.app.grid_scroll.request_edge(GridScrollIntent::Bottom);
                    let initial = f.draw(vec![]).viewport_y;
                    let fresh = if bar { f.bar_track() } else { f.point() };
                    let down = f.mouse_press(fresh);
                    let fresh_move = fresh + egui::vec2(0.0, 65.0);
                    let dragged = f.mouse_move(fresh_move);
                    let released = f.mouse_release(fresh_move);
                    if bar {
                        assert!((down.state.unclamped_offset().y - initial).abs() > 1.0);
                        assert!(
                            (dragged.state.unclamped_offset().y - down.state.unclamped_offset().y)
                                .abs()
                                > 1.0
                        );
                    } else {
                        assert!((dragged.viewport_y - initial).abs() > 1.0);
                        assert!(released.state.velocity().y.abs() > 1.0);
                        let idle = f.draw(vec![]);
                        assert!((idle.viewport_y - released.viewport_y).abs() > 0.6);
                    }
                }
            }
        }
    }
}

#[test]
fn scroll_cover_1380_mouse_motion_trace_matches_after_cover_cycle() {
    for details in [false, true] {
        for bar in [false, true] {
            let mut traces = Vec::new();
            for had_cover in [false, true] {
                let mut f = Fixture::new(details);
                let initial = f.app.grid_scroll.offset();
                if had_cover {
                    f.cover = Cover::Origin;
                }
                assert_frozen(f.draw(vec![]), initial);
                f.cover = Cover::None;
                assert_frozen(f.draw(vec![]), initial);
                let p = if bar { f.bar_track() } else { f.point() };
                let pos = p + egui::vec2(0.0, 65.0);
                let mut trace = vec![f.mouse_press(p), f.mouse_move(pos), f.mouse_release(pos)];
                for _ in 0..4 {
                    trace.push(f.draw(vec![]));
                }
                if bar {
                    assert!((trace[0].state.unclamped_offset().y - initial).abs() > 1.0);
                    assert!(
                        (trace[1].state.unclamped_offset().y - trace[0].state.unclamped_offset().y)
                            .abs()
                            > 1.0
                    );
                } else {
                    assert!((trace[1].viewport_y - initial).abs() > 1.0);
                    assert!(trace[2].state.velocity().y.abs() > 1.0);
                }
                traces.push(trace);
            }
            for (plain, after_cover) in traces[0].iter().zip(&traces[1]) {
                assert_eq!(plain.viewport_y, after_cover.viewport_y);
                assert_eq!(
                    plain.state.unclamped_offset().y,
                    after_cover.state.unclamped_offset().y
                );
                assert_eq!(plain.state.velocity().y, after_cover.state.velocity().y);
            }
        }
    }
}

#[test]
fn scroll_cover_1380_menu_closing_mouse_press_can_capture_bar_in_same_frame() {
    for details in [false, true] {
        for had_menu in [false, true] {
            let mut f = Fixture::new(details);
            if had_menu {
                f.cover = Cover::Popup;
                f.draw(vec![]);
            }
            let p = f.bar_track();
            let initial = f.app.grid_scroll.offset();
            f.cover = Cover::None;
            f.draw(vec![egui::Event::PointerMoved(p), button(p, true)]);
            let moved = f.draw(vec![egui::Event::PointerMoved(p + egui::vec2(0.0, 60.0))]);
            assert!(
                (moved.viewport_y - initial).abs() > 1.0,
                "closing menu mouse press retains capture details={details} menu={had_menu}"
            );
        }
    }
}

#[test]
fn scroll_cover_1380_popup_closing_next_frame_requires_fresh_mouse_press() {
    for details in [false, true] {
        for covered_press in [false, true] {
            let mut f = Fixture::new(details);
            f.cover = Cover::Popup;
            f.draw(vec![]);
            let p = f.bar_track();
            let initial = f.app.grid_scroll.offset();
            if !covered_press {
                f.cover = Cover::None;
            }
            let pressed = f.mouse_press(p);
            f.cover = Cover::None;
            let moved_pos = p + egui::vec2(0.0, 60.0);
            let moved = f.mouse_move(moved_pos);
            let released = f.mouse_release(moved_pos);
            if covered_press {
                assert_frozen(pressed, initial);
                assert_frozen(moved, initial);
                assert_frozen(released, initial);
            } else {
                assert!((pressed.state.unclamped_offset().y - initial).abs() > 1.0);
                assert!(
                    (moved.state.unclamped_offset().y - pressed.state.unclamped_offset().y).abs()
                        > 1.0
                );
            }
            f.app.grid_scroll.request_edge(GridScrollIntent::Bottom);
            let initial = f.draw(vec![]).viewport_y;
            let fresh = f.bar_track();
            let pressed = f.mouse_press(fresh);
            let dragged = f.mouse_move(fresh + egui::vec2(0.0, 60.0));
            assert!((pressed.state.unclamped_offset().y - initial).abs() > 1.0);
            assert!(
                (dragged.state.unclamped_offset().y - pressed.state.unclamped_offset().y).abs()
                    > 1.0
            );
        }
    }
}

#[test]
fn scroll_cover_1380_details_header_right_click_stops_coast_before_body_in_same_frame() {
    for is_touch in [false, true] {
        for open_header in [false, true] {
            let mut f = Fixture::new(true);
            let released = if is_touch {
                let p = f.point();
                f.start(p);
                // PointerGone on release does not add a velocity-history sample.
                f.move_to(p + egui::vec2(0.0, 30.0));
                f.move_to(p + egui::vec2(0.0, 65.0));
                f.end(p + egui::vec2(0.0, 65.0))
            } else {
                f.mouse_coast()
            };
            assert!(released.state.velocity().y.abs() > 1.0);
            let y = f.app.grid_scroll.offset();
            let header = egui::pos2(
                released.inner_rect.left() + 100.0,
                released.inner_rect.top() - 10.0,
            );
            let mut events = vec![egui::Event::PointerMoved(header)];
            if open_header {
                for pressed in [true, false] {
                    events.push(egui::Event::PointerButton {
                        pos: header,
                        button: egui::PointerButton::Secondary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
            }
            let frame = f.draw(events);
            if open_header {
                assert!(
                    App::details_column_context_menu_is_open(&f.ctx),
                    "actual header context menu must open"
                );
                assert_frozen(frame, y);
                assert_frozen(f.draw(vec![]), y);
            } else {
                assert!(
                    frame.state.velocity().y.abs() > 1.0,
                    "uncovered coast control touch={is_touch}"
                );
            }
        }
    }
}

#[test]
fn scroll_cover_1380_real_origin_modal_stops_outside_swipe_and_replays_consistently() {
    for details in [false, true] {
        for covered in [false, true] {
            let mut f = Fixture::new(details);
            if covered {
                f.cover = Cover::Origin;
                f.draw_origin_modal = true;
            }
            f.draw(vec![]);
            let initial_frame = f.draw(vec![]);
            let mut p = f.point();
            p.x = initial_frame.inner_rect.left() + 2.0;
            assert!(initial_frame.inner_rect.contains(p));
            if covered {
                let modal = f
                    .ctx
                    .memory(|memory| memory.area_rect(egui::Id::unique("origin_missing")))
                    .expect("real origin modal rendered");
                assert!(
                    !modal.contains(p),
                    "swipe point must be outside dialog: {p:?} vs {modal:?}"
                );
            }
            let initial = f.app.grid_scroll.offset();
            f.discard_once = true;
            f.start(p);
            let moved = f.move_to(p + egui::vec2(0.0, 60.0));
            if covered {
                close(moved.viewport_y, initial);
                close(moved.state.velocity().y, 0.0);
            } else {
                assert!(
                    (moved.viewport_y - initial).abs() > 1.0,
                    "uncovered same swipe moves"
                );
            }
        }
    }
}

#[test]
fn scroll_cover_1380_mouse_coast_stops_when_cover_appears_after_release() {
    for details in [false, true] {
        for cover in [Cover::Origin, Cover::Menu] {
            for appear in [false, true] {
                let mut f = Fixture::new(details);
                let released = f.mouse_coast();
                assert!(
                    released.state.velocity().y.abs() > 1.0,
                    "real native mouse inertia required"
                );
                let before_cover = f.draw(vec![]);
                assert!(
                    before_cover.state.velocity().y.abs() > 1.0,
                    "cover must appear during coast"
                );
                let canonical = f.app.grid_scroll.offset();
                if appear {
                    f.cover = cover;
                }
                let mut coast_moved = false;
                for _ in 0..6 {
                    let frame = f.draw(vec![]);
                    if appear {
                        assert_frozen(frame, canonical);
                    }
                    coast_moved |= (frame.viewport_y - before_cover.viewport_y).abs() > 0.6;
                }
                if appear {
                    f.cover = Cover::None;
                    assert_frozen(f.draw(vec![]), canonical);
                } else {
                    assert!(
                        coast_moved,
                        "uncovered coast must continue details={details}"
                    );
                }
            }
        }
    }
}

#[test]
fn scroll_cover_1380_dialog_touch_outside_grid_keeps_position_velocity_and_selection() {
    for details in [false, true] {
        let mut f = Fixture::new(details);
        f.app.selected = Some(f.app.items.len() - 1);
        f.cover = Cover::Origin;
        f.draw_origin_modal = true;
        f.draw(vec![]);
        let initial = f.draw(vec![]);
        let selected = f.app.selected;
        assert!(selected.is_some());
        assert!(f.app.grid_scroll_covered(&f.ctx));
        // The central panel's top margin is outside the grid surface in both views.
        let p = egui::pos2(
            initial.surface_rect.center().x,
            initial.surface_rect.top() * 0.5,
        );
        assert!(!initial.surface_rect.contains(p));
        assert!(!initial.inner_rect.contains(p));
        assert!(f.ctx.content_rect().contains(p));
        let y = initial.viewport_y;
        assert_frozen(f.start(p), y);
        assert_eq!(f.app.selected, selected);
        assert_frozen(f.draw(vec![]), y);
        assert_eq!(f.app.selected, selected);
        assert_frozen(f.end(p), y);
        assert_eq!(f.app.selected, selected);
        assert_frozen(f.draw(vec![]), y);
        assert_eq!(f.app.selected, selected);
    }
}

#[test]
fn scroll_cover_1380_cover_changes_between_passes_retire_held_mouse_capture() {
    for details in [false, true] {
        for bar in [false, true] {
            for appears in [false, true] {
                let mut f = Fixture::new(details);
                let p = if bar { f.bar_track() } else { f.point() };
                let row_h = f.app.grid_scroll.geometry().row_h;
                let step = if bar { 40.0 } else { row_h };
                let transport = App::grid_scroll_transport_id(&f.ctx);
                let widget = if bar {
                    transport.with(1_usize)
                } else {
                    transport.with("area")
                };
                let start = f.app.grid_scroll.offset();
                let down = f.mouse_press(p);
                let held = f.mouse_move(p + egui::vec2(0.0, step));
                if bar {
                    assert!(
                        (held.state.unclamped_offset().y - down.state.unclamped_offset().y).abs()
                            > 1.0
                    );
                } else {
                    close(held.viewport_y, start - row_h);
                }
                assert_eq!(f.ctx.dragged_id(), Some(widget));
                let before = f.app.grid_scroll.offset();
                let (first, second) = if appears {
                    (Cover::None, Cover::Origin)
                } else {
                    (Cover::Origin, Cover::None)
                };
                f.cover = first;
                let moved = p + egui::vec2(0.0, 2.0 * step);
                let passes = f.draw_passes(vec![egui::Event::PointerMoved(moved)], Some(second));
                let expected = if appears && bar {
                    // The bar updates State at the end of the first pass. Readback
                    // snaps that one accepted movement to the canonical row position.
                    let raw = passes[0].state.clamped_offset().y;
                    assert!((raw - before).abs() > 1.0);
                    assert_eq!(passes[0].state.velocity().y, 0.0);
                    (raw / row_h).round() * row_h
                } else if appears {
                    let expected = before - row_h;
                    assert_frozen(passes[0], expected);
                    expected
                } else {
                    assert_frozen(passes[0], before);
                    before
                };
                assert_frozen(passes[1], expected);
                close(f.app.grid_scroll.offset(), expected);
                assert_frozen(f.draw(vec![]), expected);
                // Even after the cover disappears, the held press cannot move the grid.
                f.cover = Cover::None;
                let last = moved + egui::vec2(0.0, step);
                assert_frozen(f.mouse_move(last), expected);
                assert_frozen(f.mouse_release(last), expected);
                assert_frozen(f.draw(vec![]), expected);
            }
        }
    }
}

#[test]
fn scroll_cover_1380_explicit_edge_survives_cover_change_between_passes() {
    for details in [false, true] {
        for appears in [false, true] {
            let mut f = Fixture::new(details);
            assert!(f.mouse_coast().state.velocity().y.abs() > 1.0);
            assert!(f.app.grid_scroll.offset() > 1.0);
            let (first, second) = if appears {
                (Cover::None, Cover::Origin)
            } else {
                (Cover::Origin, Cover::None)
            };
            f.cover = first;
            f.app.grid_scroll.request_edge(GridScrollIntent::Top);
            let passes = f.draw_passes(vec![], Some(second));
            assert_frozen(passes[0], 0.0);
            assert_frozen(passes[1], 0.0);
            close(f.app.grid_scroll.offset(), 0.0);
            assert_frozen(f.draw(vec![]), 0.0);
        }
    }
}

#[test]
fn scroll_cover_1380_explicit_edge_still_moves_while_covered() {
    for details in [false, true] {
        let mut f = Fixture::new(details);
        f.cover = Cover::Origin;
        let initial = f.draw(vec![]).viewport_y;
        assert!(initial > 1.0);
        f.app.grid_scroll.request_edge(GridScrollIntent::Top);
        assert_frozen(f.draw(vec![]), 0.0);
        close(f.app.grid_scroll.offset(), 0.0);
        assert_frozen(f.draw(vec![]), 0.0);
    }
}
