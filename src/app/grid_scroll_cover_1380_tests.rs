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
        use crate::ui_dialogs::origin_missing::*;
        self.time += 1.0 / 60.0;
        self.app.origin_missing_prompt = if matches!(self.cover, Cover::Origin) {
            Some(Box::new(OriginMissingPrompt {
                kind: OriginMissingKind::BookPage,
                path: "C:/missing/page.jpg".into(),
                page: None,
                parent_exists: false,
            }))
        } else {
            None
        };
        self.app.context_menu_idx = if matches!(self.cover, Cover::Menu) {
            Some(self.app.capture_grid_context_menu_owner(0))
        } else {
            None
        };
        self.app.show_vst3_manager = matches!(self.cover, Cover::Vst);
        let cover = self.cover;
        let draw_origin_modal = self.draw_origin_modal;
        let discard_once = self.discard_once;
        let app = &mut self.app;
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
                    if matches!(cover, Cover::Popup) {
                        egui::Popup::open_id(ctx, egui::Id::unique("scroll_cover_1380_popup"));
                    } else {
                        egui::Popup::close_id(ctx, egui::Id::unique("scroll_cover_1380_popup"));
                    }
                    if draw_origin_modal {
                        app.show_origin_missing_dialog(ctx);
                    }
                    app.process_scroll(ctx);
                    ctx.root_ui(|ui| {
                        app.render_grid(ui);
                    });
                    if discard_once && ctx.current_pass_index() == 0 {
                        ctx.request_discard("scroll_cover_1380 replay test");
                    }
                },
            )
            .drop_without_applying_deltas();
        grid_scroll_render_witness(&self.ctx, self.app.grid_scroll_context_id())
            .expect("actual grid viewport")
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
        self.draw(vec![egui::Event::PointerMoved(p), button(p, true)]);
        self.draw(vec![egui::Event::PointerMoved(p + egui::vec2(0.0, 65.0))]);
        self.draw(vec![button(p + egui::vec2(0.0, 65.0), false)])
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
    fn start(&mut self, p: egui::Pos2) {
        self.draw(vec![
            touch(1, egui::TouchPhase::Start, p),
            egui::Event::PointerMoved(p),
            button(p, true),
        ]);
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
        modifiers: egui::Modifiers {
            ctrl,
            ..Default::default()
        },
    }
}
fn close(a: f32, b: f32) {
    assert!((a - b).abs() < 0.6, "{a} != {b}");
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
            f.move_to(p + egui::vec2(0.0, 73.0));
            let ended = f.end(p + egui::vec2(0.0, 73.0));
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
fn scroll_cover_1380_details_mouse_background_drag_remains_unchanged() {
    for covered in [false, true] {
        let mut f = Fixture::new(true);
        let p = f.point();
        if covered {
            f.cover = Cover::Origin;
        }
        let before = f
            .draw(vec![egui::Event::PointerMoved(p), button(p, true)])
            .viewport_y;
        let moved = f.draw(vec![egui::Event::PointerMoved(p + egui::vec2(0.0, 80.0))]);
        assert!(
            (moved.viewport_y - before).abs() > 1.0,
            "mouse drag unchanged with covered={covered}"
        );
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
fn scroll_cover_1380_bar_track_touch_stays_frozen_across_uncover_but_mouse_still_drags() {
    for details in [false, true] {
        for is_touch in [false, true] {
            let mut f = Fixture::new(details);
            let p = f.bar_track();
            let initial = f.draw(vec![]).viewport_y;
            f.cover = Cover::Origin;
            let down = if is_touch {
                f.start(p);
                f.draw(vec![])
            } else {
                f.draw(vec![egui::Event::PointerMoved(p), button(p, true)])
            };
            if is_touch {
                close(down.viewport_y, initial);
                close(down.state.velocity().y, 0.0);
            }
            f.cover = Cover::None;
            let moved = if is_touch {
                f.move_to(p + egui::vec2(0.0, 80.0))
            } else {
                f.draw(vec![egui::Event::PointerMoved(p + egui::vec2(0.0, 80.0))])
            };
            let end = if is_touch {
                f.end(p + egui::vec2(0.0, 80.0))
            } else {
                f.draw(vec![button(p + egui::vec2(0.0, 80.0), false)])
            };
            if is_touch {
                close(moved.viewport_y, initial);
                close(end.viewport_y, initial);
                close(end.state.velocity().y, 0.0);
                for _ in 0..3 {
                    close(f.draw(vec![]).viewport_y, initial);
                }
            } else {
                assert!(
                    (end.viewport_y - initial).abs() > 1.0,
                    "mouse track/drag must keep working details={details}"
                );
            }
        }
    }
}

#[test]
fn scroll_cover_1380_mouse_release_coast_matches_with_and_without_cover() {
    for details in [false, true] {
        let mut traces = Vec::new();
        for covered in [false, true] {
            let mut f = Fixture::new(details);
            if covered {
                f.cover = Cover::Origin;
            }
            let ended = f.mouse_coast();
            let mut trace = vec![(ended.viewport_y, ended.state.velocity().y)];
            for _ in 0..4 {
                let idle = f.draw(vec![]);
                trace.push((idle.viewport_y, idle.state.velocity().y));
            }
            assert!(
                trace.iter().any(|(_, velocity)| velocity.abs() > 1.0),
                "real mouse release inertia required details={details}"
            );
            traces.push(trace);
        }
        for (a, b) in traces[0].iter().zip(&traces[1]) {
            close(a.0, b.0);
            close(a.1, b.1);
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
fn scroll_cover_1380_details_header_right_click_stops_coast_before_body_in_same_frame() {
    for open_header in [false, true] {
        let mut f = Fixture::new(true);
        // Native details inertia must originate from touch, not mouse.
        let p = f.point();
        f.start(p);
        f.move_to(p + egui::vec2(0.0, 65.0));
        let released = f.end(p + egui::vec2(0.0, 65.0));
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
            close(frame.viewport_y, y);
            close(frame.state.velocity().y, 0.0);
            close(f.draw(vec![]).viewport_y, frame.viewport_y);
        } else {
            assert!(
                frame.state.velocity().y.abs() > 1.0,
                "uncovered coast control"
            );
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
            f.draw(vec![]);
            let mut p = f.point();
            p.x = 5.0;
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
fn scroll_cover_1380_mouse_coast_survives_cover_appearing_after_release() {
    for details in [false, true] {
        for cover in [Cover::Origin, Cover::Menu] {
            let mut traces = Vec::new();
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
                let mut trace = vec![
                    (released.viewport_y, released.state.velocity().y),
                    (before_cover.viewport_y, before_cover.state.velocity().y),
                ];
                if appear {
                    f.cover = cover;
                }
                for _ in 0..6 {
                    let frame = f.draw(vec![]);
                    trace.push((frame.viewport_y, frame.state.velocity().y));
                }
                traces.push(trace);
            }
            for (plain, covered) in traces[0].iter().zip(&traces[1]) {
                close(plain.0, covered.0);
                close(plain.1, covered.1);
            }
        }
    }
}
