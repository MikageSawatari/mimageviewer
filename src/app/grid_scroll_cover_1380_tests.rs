//! Real MainGrid frames, with identical uncovered controls for every input route.
use super::*;
use crate::settings::{
    DetailsColumnId, DetailsColumnWidth, DetailsSelectionBarMode, GridViewMode,
    SelectionInfoDisplayMode,
};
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
    screen_height: f32,
    cover: Cover,
    draw_origin_modal: bool,
    draw_grid_context_menu: bool,
    draw_selection_bar: bool,
    popup_after_selection_bar: bool,
    discard_once: bool,
    horizontal_handle: Option<egui::Rect>,
    selection_bar_handle: Option<egui::Rect>,
}
impl Fixture {
    fn new(details: bool) -> Self {
        let mut fixture = Self::with_settings(details, |_| {});
        if details {
            // Keep the same scrollable rows. Choose the viewport height from the
            // actual laid-out extent so the snapped bottom tail has room for
            // a press clear of both the last row and the scrollbar hit radius.
            let geometry = fixture.app.grid_scroll.geometry();
            let natural = fixture.app.items.len() as f32 * geometry.row_h;
            let blank = geometry.content_h - natural;
            fixture.screen_height += geometry.row_h * 0.75 - blank;
            fixture
                .app
                .grid_scroll
                .request_edge(GridScrollIntent::Bottom);
            fixture.draw(vec![]);
            fixture.draw(vec![]);
        }
        fixture
    }
    fn with_settings(
        details: bool,
        configure: impl FnOnce(&mut crate::settings::Settings),
    ) -> Self {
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
        app.settings.grid_click_selection_mode = crate::settings::GridClickSelectionMode::Explorer;
        app.settings.grid_cols = 4;
        configure(&mut app.settings);
        app.grid_scroll.set_reveal_requested(false);
        app.grid_scroll.request_edge(GridScrollIntent::Bottom);
        let mut fixture = Self {
            app,
            ctx,
            time: 0.0,
            screen_height: 481.0,
            cover: Cover::None,
            draw_origin_modal: false,
            draw_grid_context_menu: false,
            draw_selection_bar: false,
            popup_after_selection_bar: false,
            discard_once: false,
            horizontal_handle: None,
            selection_bar_handle: None,
        };
        fixture.draw(vec![]);
        fixture.draw(vec![]);
        fixture
    }
    fn new_horizontal() -> Self {
        let fixture = Self::with_settings(true, |settings| {
            settings.details_name_width_auto = false;
            settings.details_name_width = 800.0;
            settings.details_show_preview = true;
            settings.details_column_order = vec![DetailsColumnId::Preview, DetailsColumnId::Name];
            settings.details_column_widths = vec![DetailsColumnWidth {
                column: DetailsColumnId::Preview,
                width: 96.0,
            }];
        });
        assert!(
            fixture.horizontal_handle.is_some(),
            "actual horizontal bar must be painted"
        );
        fixture
    }
    fn new_selection_bar(details: bool) -> Self {
        let mut fixture = Self::with_settings(details, |settings| {
            settings.selection_info_display_mode = SelectionInfoDisplayMode::BottomBar;
            settings.details_selection_bar_mode = DetailsSelectionBarMode::SameAsDetails;
            settings.details_name_width_auto = false;
            settings.details_name_width = 800.0;
            settings.details_column_order = vec![DetailsColumnId::Name, DetailsColumnId::Tags];
            settings.details_show_tags = true;
            settings.details_column_widths = vec![DetailsColumnWidth {
                column: DetailsColumnId::Tags,
                width: 800.0,
            }];
        });
        fixture.app.selected = None;
        fixture.draw_selection_bar = true;
        fixture.draw(vec![]);
        fixture.draw(vec![]);
        assert!(
            fixture.selection_bar_handle.is_some(),
            "actual selection bar handle"
        );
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
        let draw_grid_context_menu = self.draw_grid_context_menu;
        let draw_selection_bar = self.draw_selection_bar;
        let popup_after_selection_bar = self.popup_after_selection_bar;
        let discard_once = self.discard_once || second_pass_cover.is_some();
        let app = &mut self.app;
        let mut passes = Vec::new();
        let mut menu_shown_in_frame = false;
        let output = self.ctx.run_pass(
            egui::RawInput {
                time: Some(self.time),
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(640.0, self.screen_height),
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
                    if !draw_grid_context_menu {
                        app.context_menu_idx = matches!(cover, Cover::Menu)
                            .then(|| app.capture_grid_context_menu_owner(0));
                    }
                    app.show_vst3_manager = matches!(cover, Cover::Vst);
                }
                if draw_selection_bar && popup_after_selection_bar {
                    assert!(!ctx.any_popup_open());
                    ctx.root_ui(|ui| app.render_selection_info_bar(ui));
                }
                let popup_id = egui::Id::unique("scroll_cover_1380_popup");
                if matches!(cover, Cover::Popup) {
                    // Both the pass's visible-popup gate and the primary dispatcher's
                    // memory-based gate must see a real popup. The fixture decides
                    // exactly which pass closes it, independent of outside clicks.
                    let popup = egui::Popup::new(
                        popup_id,
                        ctx.clone(),
                        egui::pos2(12.0, 35.0),
                        egui::LayerId::background(),
                    )
                    .open_memory(Some(egui::SetOpenCommand::Bool(true)))
                    .close_behavior(egui::PopupCloseBehavior::IgnoreClicks)
                    .show(|ui| {
                        ui.label("Menu");
                    })
                    .expect("actual popup drawn");
                    assert!(popup.response.rect.bottom() < 120.0);
                    ctx.input(|input| {
                        for event in &input.events {
                            if let egui::Event::PointerMoved(pos)
                            | egui::Event::PointerButton { pos, .. }
                            | egui::Event::Touch { pos, .. } = event
                            {
                                assert!(
                                    !popup.response.rect.contains(*pos),
                                    "input must miss the popup itself"
                                );
                            }
                        }
                    });
                    assert!(ctx.any_popup_open());
                    assert!(egui::Popup::is_any_open(ctx));
                } else {
                    egui::Popup::close_id(ctx, popup_id);
                }
                if draw_origin_modal {
                    app.show_origin_missing_dialog(ctx);
                }
                if draw_grid_context_menu {
                    // Actual show/close path, including the production
                    // synchronous native result and egui outside-click close.
                    if app.context_menu_idx.is_some()
                        && ctx.input(|input| input.pointer.primary_clicked())
                    {
                        let bar = App::grid_scroll_transport_id(ctx).with(1_usize);
                        let targets = ctx.pointer_button_targets();
                        for pressed in [true, false] {
                            assert!(
                                targets.iter().any(|(_, button, edge, owner, allowed)| {
                                    *button == egui::PointerButton::Primary
                                        && *edge == pressed
                                        && *owner == Some(bar)
                                        && *allowed
                                }),
                                "the closing click must really target the vertical bar"
                            );
                        }
                    }
                    menu_shown_in_frame |= app.context_menu_idx.is_some_and(|owner| {
                        app.grid_context_menu_owner_is_current(owner)
                            && app.items.get(owner.index).is_some()
                    });
                    let _ = app.show_context_menu(ctx);
                    assert_eq!(
                        App::grid_context_menu_shown_this_frame(ctx),
                        menu_shown_in_frame
                    );
                }
                // The header-context-menu test opens a separate real popup from
                // inside render_grid, which may remain open on its following frame.
                assert_eq!(
                    app.grid_scroll_covered(ctx),
                    !matches!(cover, Cover::None)
                        || App::details_column_context_menu_is_open(ctx)
                        || menu_shown_in_frame
                );
                if draw_selection_bar && !popup_after_selection_bar {
                    ctx.root_ui(|ui| app.render_selection_info_bar(ui));
                }
                app.process_scroll(ctx);
                ctx.root_ui(|ui| {
                    let _ = app.render_grid(ui);
                });
                if App::details_column_context_menu_is_open(ctx) {
                    assert!(ctx.any_popup_open(), "the actual header popup is drawn");
                }
                passes.push(
                    grid_scroll_render_witness(ctx, app.grid_scroll_context_id())
                        .expect("actual grid viewport"),
                );
                if discard_once && ctx.current_pass_index() == 0 {
                    ctx.request_discard("scroll_cover_1380 replay test");
                }
            },
        );
        let ctx = &self.ctx;
        let find_handle = |id: egui::Id| {
            ctx.read_response(id.with(0_usize)).and_then(|bar| {
                // The solid horizontal handle is the narrower painted rectangle
                // in the bar lane, distinct from its full-width background.
                output.shapes.iter().find_map(|shape| {
                    let egui::Shape::Rect(rect) = &shape.shape else {
                        return None;
                    };
                    let rect = rect.rect;
                    (shape.clip_rect.expand(0.6).contains_rect(rect)
                        && (rect.top() - bar.rect.top()).abs() < 0.6
                        && (rect.bottom() - bar.rect.bottom()).abs() < 0.6
                        && rect.left() >= bar.rect.left() - 0.6
                        && rect.right() <= bar.rect.right() + 0.6
                        && rect.width() < bar.rect.width() - 1.0)
                        .then_some(rect)
                })
            })
        };
        self.horizontal_handle = passes
            .last()
            .and_then(|frame| frame.horizontal_id)
            .and_then(&find_handle);
        if draw_selection_bar {
            self.selection_bar_handle = find_handle(self.selection_bar_id());
        }
        output.drop_without_applying_deltas();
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
        let radius = self.ctx.global_style().interaction.interact_radius;
        let point = egui::pos2(area.center().x, area.bottom() - blank * 0.5);
        assert!(
            blank > 2.0 * radius
                && area.contains(point)
                && point.y - (witness.content_top + natural) > radius
                && area.bottom() - point.y > radius,
            "background must be outside the last row's hit radius: {geometry:?}, {point:?}, {witness:?}"
        );
        point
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
    fn horizontal_id(&self) -> egui::Id {
        grid_scroll_render_witness(&self.ctx, self.app.grid_scroll_context_id())
            .unwrap()
            .horizontal_id
            .expect("actual details horizontal ScrollArea")
    }
    fn horizontal_state(&self) -> egui::scroll_area::State {
        egui::scroll_area::State::load(&self.ctx, self.horizontal_id())
            .expect("actual horizontal state")
    }
    fn horizontal_bar(&self) -> egui::Rect {
        self.ctx
            .read_response(self.horizontal_id().with(0_usize))
            .expect("actual horizontal bar")
            .interact_rect
    }
    fn horizontal_background_point(&mut self) -> egui::Pos2 {
        // The real outer ScrollArea has a background between header and body.
        // Widen the fixture's usual item spacing so the nested vertical drag
        // and neighboring header handles are beyond egui's hit radius.
        self.ctx
            .global_style_mut(|style| style.spacing.item_spacing.y = 24.0);
        self.draw(vec![]);
        let frame = self.draw(vec![]);
        let outer = self
            .ctx
            .read_response(self.horizontal_id().with("area"))
            .unwrap();
        let point = egui::pos2(
            outer.interact_rect.center().x,
            frame.inner_rect.top() - 12.0,
        );
        assert!(outer.interact_rect.contains(point));
        assert!(!frame.inner_rect.contains(point));
        point
    }
    fn selection_bar_id(&self) -> egui::Id {
        self.ctx
            .data(|data| data.get_temp(egui::Id::unique("selection_info_bottom_bar_scroll_id")))
            .expect("actual selection bar ScrollArea")
    }
    fn selection_bar_state(&self) -> egui::scroll_area::State {
        egui::scroll_area::State::load(&self.ctx, self.selection_bar_id())
            .expect("actual selection bar state")
    }
    fn selection_bar_track(&self) -> egui::Pos2 {
        let bar = self
            .ctx
            .read_response(self.selection_bar_id().with(0_usize))
            .expect("actual selection bar scrollbar")
            .interact_rect;
        let point = egui::pos2(bar.right() - 12.0, bar.center().y);
        assert!(bar.contains(point) && point.x > self.selection_bar_handle.unwrap().right() + 8.0);
        point
    }
    fn selection_bar_content(&self) -> egui::Rect {
        self.ctx
            .read_response(self.selection_bar_id().with("area"))
            .expect("actual selection bar background")
            .interact_rect
    }
    fn swipe_for_glide(&mut self) -> (egui::Pos2, f32) {
        let p = self.point();
        let target = self.app.grid_scroll.offset();
        let row_h = self.app.grid_scroll.geometry().row_h;
        self.press_vertical_background(p, true);
        let moved = self.move_to(p + egui::vec2(0.0, row_h * 0.75));
        close(moved.viewport_y, target - row_h * 0.75);
        // Reverse toward the bottom boundary. Half a row remains at release,
        // and the snap target differs from the canonical anchor a cover keeps.
        let release = p + egui::vec2(0.0, row_h * 0.5);
        let moved = self.move_to(release);
        close(moved.viewport_y, target - row_h * 0.5);
        close(self.app.grid_scroll.offset(), target - row_h);
        (release, target)
    }
    fn mouse_coast(&mut self) -> GridScrollRenderWitness {
        let p = self.point();
        let down = self.press_vertical_background(p, false);
        let moved = p + egui::vec2(0.0, 65.0);
        let dragged = self.mouse_move(moved);
        assert!(
            dragged.viewport_y < down.viewport_y - 1.0,
            "downward background drag scrolls up from bottom"
        );
        self.mouse_release(moved)
    }
    fn mouse_press(&mut self, p: egui::Pos2) -> GridScrollRenderWitness {
        self.draw(vec![egui::Event::PointerMoved(p), button(p, true)])
    }
    fn press_vertical_background(
        &mut self,
        p: egui::Pos2,
        is_touch: bool,
    ) -> GridScrollRenderWitness {
        let frame = if is_touch {
            self.start(p)
        } else {
            self.mouse_press(p)
        };
        if !self.draw_origin_modal {
            assert_eq!(
                self.ctx.dragged_id(),
                Some(App::grid_scroll_transport_id(&self.ctx).with("area")),
                "the press must capture the actual vertical background at {p:?}"
            );
        }
        frame
    }
    fn mouse_move(&mut self, p: egui::Pos2) -> GridScrollRenderWitness {
        self.draw(vec![egui::Event::PointerMoved(p)])
    }
    fn mouse_release(&mut self, p: egui::Pos2) -> GridScrollRenderWitness {
        self.draw(vec![button(p, false)])
    }
    fn cell_point(&mut self) -> (usize, egui::Pos2) {
        let index = *self.app.current_grid_order().last().expect("visible cell");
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

fn assert_touch_settled(f: &mut Fixture, y: f32) {
    // The production glide is 130 ms of wall time. Wait past its full duration
    // so the terminal result is independent of how fast the test renders passes.
    std::thread::sleep(std::time::Duration::from_millis(150));
    assert_frozen(f.draw(vec![]), y);
    close(f.app.grid_scroll.offset(), y);
    assert_eq!(f.fraction(), 0.0);
}

fn assert_horizontal_frozen(f: &Fixture, x: f32) {
    let state = f.horizontal_state();
    close(state.unclamped_offset().x, x);
    assert_eq!(state.velocity().x, 0.0);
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
                        f.press_vertical_background(p, true);
                        f.move_to(p + egui::vec2(0.0, 73.0));
                    }
                    1 => {
                        f.press_vertical_background(p, true);
                        let q = p - egui::vec2(80.0, 0.0);
                        f.draw(vec![touch(2, egui::TouchPhase::Start, q)]);
                        f.draw(vec![
                            touch(1, egui::TouchPhase::Move, p + egui::vec2(60.0, 0.0)),
                            egui::Event::PointerMoved(p + egui::vec2(60.0, 0.0)),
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
            f.press_vertical_background(p, true);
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
                assert!(after.viewport_y < before - 1.0);
            }
            f.end(p + egui::vec2(0.0, 123.0));
            f.draw(vec![]);
            f.app.grid_scroll.request_edge(GridScrollIntent::Bottom);
            f.draw(vec![]);
            let fresh = f.point();
            let base = f.draw(vec![]).viewport_y;
            f.press_vertical_background(fresh, true);
            let renewed = f.move_to(fresh + egui::vec2(0.0, 63.0));
            assert!(
                renewed.viewport_y < base - 1.0,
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
        f.press_vertical_background(p, true);
        f.draw(vec![touch(2, egui::TouchPhase::Start, q)]);
        // The initial 80 pt gap expands to 110 and then 140 pt. Both
        // incremental factors exceed the 1.25 grid-column threshold.
        f.draw(vec![
            touch(1, egui::TouchPhase::Move, p + egui::vec2(30.0, 0.0)),
            egui::Event::PointerMoved(p + egui::vec2(30.0, 0.0)),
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
            egui::Event::PointerMoved(p + egui::vec2(160.0, 0.0)),
            touch(2, egui::TouchPhase::Move, q - egui::vec2(160.0, 0.0)),
        ]);
        if interrupted {
            assert_eq!(f.app.settings.grid_cols, cols);
            assert_eq!(crate::settings::save_generation(), finished);
        } else {
            assert!(f.app.settings.grid_cols < cols);
        }
        let last_first = p + egui::vec2(160.0, 0.0);
        let last_second = q - egui::vec2(160.0, 0.0);
        f.end(last_first);
        f.draw(vec![
            touch(2, egui::TouchPhase::Move, last_second),
            egui::Event::PointerMoved(last_second),
            touch(2, egui::TouchPhase::End, last_second),
            button(last_second, false),
            egui::Event::PointerGone,
        ]);
        f.draw(vec![]);
        let cols = f.app.settings.grid_cols;
        f.start(p);
        f.draw(vec![touch(2, egui::TouchPhase::Start, q)]);
        f.draw(vec![
            touch(1, egui::TouchPhase::Move, p - egui::vec2(25.0, 0.0)),
            egui::Event::PointerMoved(p - egui::vec2(25.0, 0.0)),
            touch(2, egui::TouchPhase::Move, q + egui::vec2(25.0, 0.0)),
        ]);
        assert!(f.app.settings.grid_cols > cols, "fresh pinch must work");
    }
}

#[test]
fn scroll_cover_1380_glide_and_details_inertia_stop_after_cover() {
    for details in [false, true] {
        for interrupted in [false, true] {
            let mut f = Fixture::new(details);
            let (p, target) = f.swipe_for_glide();
            let ended = f.end(p);
            let anchor = f.app.grid_scroll.offset();
            assert!(f.fraction() > 0.0, "release must start a glide");
            assert_eq!(ended.state.velocity().y, 0.0);
            assert!(target - ended.viewport_y > 0.6);
            if interrupted {
                f.cover = Cover::Origin;
                assert_frozen(f.draw(vec![]), anchor);
                assert_eq!(f.fraction(), 0.0);
                assert_frozen(f.draw(vec![]), anchor);
                f.cover = Cover::None;
                assert_frozen(f.draw(vec![]), anchor);
                assert_touch_settled(&mut f, anchor);
            } else {
                assert_touch_settled(&mut f, target);
            }
        }
    }
    // Details still has native inertia for a mouse drag on its real background.
    for interrupted in [false, true] {
        let mut f = Fixture::new(true);
        let released = f.mouse_coast();
        assert!(released.state.velocity().y < -1.0);
        let anchor = f.app.grid_scroll.offset();
        if interrupted {
            f.cover = Cover::Origin;
        }
        let first = f.draw(vec![]);
        let second = f.draw(vec![]);
        if interrupted {
            assert_frozen(first, anchor);
            assert_frozen(second, anchor);
            f.cover = Cover::None;
            assert_frozen(f.draw(vec![]), anchor);
            assert_frozen(f.draw(vec![]), anchor);
        } else {
            assert!((second.viewport_y - released.viewport_y).abs() > 0.6);
            assert!(second.state.velocity().y.abs() > 1.0);
        }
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
            let down = f.press_vertical_background(p, false);
            let moved = f.mouse_move(p + egui::vec2(0.0, 80.0));
            if covered {
                assert_frozen(down, before);
                assert_frozen(moved, before);
            } else {
                assert!(moved.viewport_y < before - 1.0);
            }
        }
    }
}

#[test]
fn scroll_cover_1380_item_input_wait_keeps_same_swipe_recognizer() {
    for blocked in [false, true] {
        let mut f = Fixture::new(false);
        let p = f.point();
        f.press_vertical_background(p, true);
        f.move_to(p + egui::vec2(0.0, 33.0));
        let scope = f.app.grid_scroll_scope();
        if blocked {
            let path = f.app.tmp.path().join("pending-direct-navigation");
            std::fs::create_dir_all(&path).unwrap();
            f.app.open_direct_navigation_target_at_stage(
                path,
                None,
                OpenRequestOwner::Navigation,
                None,
                None,
                StartupListIntent::ExplicitList,
                MainListRequestStage::Admission,
                DirectoryScanRoute::MainWorker,
            );
            assert_eq!(
                f.app.grid_item_input_block(),
                Some(crate::filename_stack_ui::GridItemInputBlock::DirectNavigationScan)
            );
        }
        assert!(
            !f.app.grid_scroll_covered(&f.ctx),
            "wait alone must not cover"
        );
        f.move_to(p + egui::vec2(0.0, 43.0));
        if blocked {
            let _ = f
                .app
                .cancel_folder_pane_open(PaneOpenRestoreExit::Abandoned);
            assert!(f.app.grid_item_input_block().is_none());
        }
        assert_eq!(
            f.app.grid_scroll_scope(),
            scope,
            "waiting must retain the source list session"
        );
        let before = f.effective_y();
        f.move_to(p + egui::vec2(0.0, 93.0));
        assert!(
            f.effective_y() < before - 1.0,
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
            f.press_vertical_background(p, true);
            let moved = f.move_to(p + egui::vec2(0.0, 73.0));
            if covered {
                close(initial, moved.viewport_y);
                assert_eq!(f.fraction(), 0.0);
            } else {
                assert!(
                    moved.viewport_y < initial - 1.0,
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
                // Details rows are click-and-drag targets, so native scrolling
                // must start on the real list background. Thumbnail touch uses
                // the app recognizer and can start on a cell.
                let point = if details { f.point() } else { f.cell_point().1 };
                if covered_start {
                    f.cover = cover;
                }
                if details {
                    f.press_vertical_background(point, true);
                } else {
                    f.start(point);
                }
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
                        moved.viewport_y < before - 1.0,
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
                let (p, target) = f.swipe_for_glide();
                if second_contact {
                    // The first contact moved below the body; start the second
                    // contact inside the original background as before.
                    let row_h = f.app.grid_scroll.geometry().row_h;
                    f.draw(vec![touch(
                        2,
                        egui::TouchPhase::Start,
                        p - egui::vec2(50.0, row_h * 0.5),
                    )]);
                }
                let anchor = f.app.grid_scroll.offset();
                if covered {
                    f.cover = Cover::Origin;
                }
                let released = f.end(p);
                assert_eq!(released.state.velocity().y, 0.0);
                if covered {
                    assert_frozen(released, anchor);
                    assert_eq!(f.fraction(), 0.0);
                } else if !second_contact {
                    // Both list modes start the same directional snap. Observe
                    // the remainder in the release pass, then its exact target.
                    assert!(f.fraction() > 0.0, "uncovered release must start a glide");
                    assert!(target - released.viewport_y > 0.6);
                }
                for _ in 0..4 {
                    let idle = f.draw(vec![]);
                    if covered {
                        assert_frozen(idle, anchor);
                    }
                }
                f.cover = Cover::None;
                let closed = f.draw(vec![]);
                if covered {
                    assert_frozen(closed, anchor);
                    assert_touch_settled(&mut f, anchor);
                } else if !second_contact {
                    assert_touch_settled(&mut f, target);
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
            f.press_vertical_background(p, false);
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
                assert!(ended.state.velocity().y < -1.0);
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
                    if bar {
                        f.mouse_press(p);
                    } else {
                        f.press_vertical_background(p, false);
                    }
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
                    let down = if bar {
                        f.mouse_press(fresh)
                    } else {
                        f.press_vertical_background(fresh, false)
                    };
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
                        assert!(dragged.viewport_y < initial - 1.0);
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
                let down = if bar {
                    f.mouse_press(p)
                } else {
                    f.press_vertical_background(p, false)
                };
                let mut trace = vec![down, f.mouse_move(pos), f.mouse_release(pos)];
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
                    assert!(trace[1].viewport_y < initial - 1.0);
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
fn scroll_cover_1380_fresh_mouse_press_after_menu_is_closed_can_capture_bar() {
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
                "fresh mouse press after menu close captures bar details={details} menu={had_menu}"
            );
        }
    }
}

#[test]
fn scroll_cover_1380_native_grid_menu_cancel_stops_coast_for_entire_frame() {
    use crate::app::native_video_context_menu_tests::CanceledMenuSelection;
    use crate::native_context_menu::NativeContextMenuTicks;

    for details in [false, true] {
        let mut f = Fixture::new(details);
        let released = f.mouse_coast();
        assert!(released.state.velocity().y.abs() > 1.0);
        let y = f.app.grid_scroll.offset();
        let menu = CanceledMenuSelection::new(NativeContextMenuTicks {
            opened: 100,
            closed: 200,
        });
        f.app.main_hwnd = Some(1); // The existing test pump replaces the OS menu.
        f.app.context_menu_idx = Some(f.app.capture_grid_context_menu_owner(0));
        f.app.context_menu_anchor = ContextMenuAnchor::Mouse(egui::pos2(12.0, 12.0));
        f.draw_grid_context_menu = true;
        f.discard_once = true;
        let passes = f.draw_passes(vec![], None);
        f.app.main_hwnd = None;
        assert_eq!(menu.request_count(), 1);
        assert!(f.app.context_menu_idx.is_none());
        assert_eq!(passes.len(), 2);
        for pass in passes {
            assert_frozen(pass, y);
        }
        f.discard_once = false;
        assert_frozen(f.draw(vec![]), y);
        assert_frozen(f.draw(vec![]), y);

        // A stale menu owner must return before making any new coverage mark.
        let mut stale = f.app.capture_grid_context_menu_owner(0);
        stale.items_generation = stale.items_generation.wrapping_add(1);
        f.app.context_menu_idx = Some(stale);
        assert_frozen(f.draw(vec![]), y);
        assert!(f.app.context_menu_idx.is_none());
        assert_eq!(menu.request_count(), 1);
    }
}

#[test]
fn scroll_cover_1380_egui_grid_menu_closing_click_does_not_jump_vertical_bar() {
    for details in [false, true] {
        let mut f = Fixture::new(details);
        // Reading history deliberately uses the actual egui grid menu.
        f.app.items_are_reading_history_view = true;
        f.draw_grid_context_menu = true;
        f.app.context_menu_idx = Some(f.app.capture_grid_context_menu_owner(0));
        f.app.context_menu_anchor = ContextMenuAnchor::Mouse(egui::pos2(12.0, 12.0));
        f.draw(vec![]);
        f.draw(vec![]);
        assert!(f.app.context_menu_idx.is_some());
        let p = f.bar_track();
        let menu = f
            .ctx
            .memory(|memory| memory.area_rect(egui::Id::unique("grid_ctx_menu")))
            .expect("real reading-history menu");
        assert!(!menu.contains(p), "the bar click must be outside the menu");
        let y = f.app.grid_scroll.offset();
        let closed = f.draw(vec![
            egui::Event::PointerMoved(p),
            button(p, true),
            button(p, false),
        ]);
        assert!(f.app.context_menu_idx.is_none());
        assert_frozen(closed, y);
        assert_frozen(f.draw(vec![]), y);
        let pressed = f.mouse_press(p);
        assert!(
            (pressed.state.unclamped_offset().y - y).abs() > 1.0,
            "new track press after menu closes must move"
        );
        let dragged = f.mouse_move(p + egui::vec2(0.0, 60.0));
        assert!(
            (dragged.state.unclamped_offset().y - pressed.state.unclamped_offset().y).abs() > 1.0
        );
    }
}

#[test]
fn scroll_cover_1380_pinch_terminal_under_cover_does_not_select_cell_but_tap_does() {
    for pinch in [false, true] {
        for covered in [false, true] {
            let mut f = Fixture::new(false);
            let (index, point) = f.cell_point();
            let cols = f.app.settings.grid_cols;
            f.start(point);
            if pinch {
                let second = point - egui::vec2(80.0, 0.0);
                let moved_second = second - egui::vec2(16.0, 0.0);
                f.draw(vec![touch(2, egui::TouchPhase::Start, second)]);
                let pinching = f.draw(vec![touch(2, egui::TouchPhase::Move, moved_second)]);
                assert!(pinching.pinch_owns_scroll);
                // Stay below the 1.25 column threshold so the first finger
                // remains on exactly the original cell throughout the pinch.
                assert_eq!(f.app.settings.grid_cols, cols);
                f.draw(vec![touch(2, egui::TouchPhase::End, moved_second)]);
                assert!(f.app.selected.is_none());
            }
            if covered {
                f.cover = Cover::Origin;
            }
            assert_eq!(
                f.app.grid_click_pairing.primary_press_target(),
                Some(GridPressTarget::Cell(index)),
                "first finger still owns the cell press"
            );
            f.end(point);
            assert!(
                f.ctx.input(|input| input.pointer.primary_clicked()),
                "egui must classify the stationary primary release as a click"
            );
            assert_eq!(
                f.app.selected,
                if pinch { None } else { Some(index) },
                "pinch={pinch} covered={covered}"
            );
            if pinch {
                f.cover = Cover::None;
                f.draw(vec![]);
                f.start(point);
                f.end(point);
                assert_eq!(
                    f.app.selected,
                    Some(index),
                    "a fresh contact must not inherit the retired pinch"
                );
                f.app.selected = None;
                f.draw(vec![]);
                f.mouse_press(point);
                f.mouse_release(point);
                assert_eq!(
                    f.app.selected,
                    Some(index),
                    "a later mouse click must remain eligible"
                );
            }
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
            let (released, target) = if is_touch {
                let (p, target) = f.swipe_for_glide();
                let released = f.end(p);
                assert!(f.fraction() > 0.0, "release must start a glide");
                assert_eq!(released.state.velocity().y, 0.0);
                assert!(target - released.viewport_y > 0.6);
                (released, Some(target))
            } else {
                let released = f.mouse_coast();
                assert!(released.state.velocity().y.abs() > 1.0);
                (released, None)
            };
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
                assert_eq!(f.fraction(), 0.0);
                let next = f.draw(vec![]);
                assert_frozen(next, y);
                assert!(App::details_column_context_menu_is_open(&f.ctx));
                assert_ne!(frame.horizontal_id, next.horizontal_id);
                let popup_id = egui::Popup::current_open_id_for(&f.ctx, f.ctx.viewport_id())
                    .expect("actual header context menu");
                egui::Popup::close_id(&f.ctx, popup_id);
                assert!(!App::details_column_context_menu_is_open(&f.ctx));
                assert_frozen(f.draw(vec![]), y);
                if is_touch {
                    assert_touch_settled(&mut f, y);
                } else {
                    assert_frozen(f.draw(vec![]), y);
                }
            } else if let Some(target) = target {
                assert_touch_settled(&mut f, target);
            } else {
                assert!(
                    frame.state.velocity().y.abs() > 1.0,
                    "uncovered mouse coast control"
                );
                assert!((frame.viewport_y - released.viewport_y).abs() > 0.6);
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
            p.x = initial_frame.inner_rect.left()
                + f.ctx.global_style().interaction.interact_radius
                + 1.0;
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
            f.press_vertical_background(p, true);
            let moved = f.move_to(p + egui::vec2(0.0, 60.0));
            if covered {
                close(moved.viewport_y, initial);
                close(moved.state.velocity().y, 0.0);
            } else {
                assert!(
                    moved.viewport_y < initial - 1.0,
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
                let down = if bar {
                    f.mouse_press(p)
                } else {
                    f.press_vertical_background(p, false)
                };
                let held = f.mouse_move(p + egui::vec2(0.0, step));
                if bar {
                    assert!(
                        (held.state.unclamped_offset().y - down.state.unclamped_offset().y).abs()
                            > 1.0
                    );
                } else {
                    assert!(
                        (held.viewport_y - (start - row_h)).abs() < 0.6,
                        "initial one-row drag, before any discarded pass: details={details}, start={start}, held={}",
                        held.viewport_y
                    );
                }
                assert_eq!(f.ctx.dragged_id(), Some(widget));
                let before = f.app.grid_scroll.offset();
                if !bar {
                    close(before, start - row_h);
                }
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

#[test]
fn scroll_cover_1380_horizontal_bar_drag_and_wheel_stop_under_cover() {
    for operation in 0..3 {
        for covered in [false, true] {
            let mut f = Fixture::new_horizontal();
            if covered {
                f.cover = Cover::Origin;
            }
            let frame = f.draw(vec![]);
            let x = f.horizontal_state().unclamped_offset().x;
            if operation == 2 {
                // The header is inside the horizontal area and outside the
                // nested vertical body, so only the horizontal wheel sees this.
                let p = egui::pos2(
                    frame.surface_rect.center().x,
                    frame.surface_rect.top() + 10.0,
                );
                f.draw(vec![
                    egui::Event::PointerMoved(p),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(-120.0, 0.0),
                        phase: egui::TouchPhase::Move,
                        source: egui::MouseWheelSource::Wheel,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]);
            } else {
                let p = f.horizontal_handle.unwrap().center();
                assert!(f.horizontal_bar().contains(p));
                let moved = p + egui::vec2(90.0, 0.0);
                if operation == 0 {
                    f.mouse_press(p);
                    f.mouse_move(moved);
                } else {
                    f.start(p);
                    f.move_to(moved);
                }
                if covered {
                    assert_horizontal_frozen(&f, x);
                }
                if operation == 0 {
                    f.mouse_release(moved);
                } else {
                    f.end(moved);
                }
            }
            if covered {
                assert_horizontal_frozen(&f, x);
            } else {
                assert!(
                    f.horizontal_state().unclamped_offset().x > x + 1.0,
                    "uncovered horizontal operation={operation}"
                );
            }
        }
    }
}

#[test]
fn scroll_cover_1380_horizontal_coast_stops_when_cover_appears() {
    for appear in [false, true] {
        let mut f = Fixture::new_horizontal();
        let p = f.horizontal_background_point();
        f.mouse_press(p);
        let moved = p - egui::vec2(80.0, 0.0);
        f.mouse_move(moved);
        assert_eq!(f.ctx.dragged_id(), Some(f.horizontal_id().with("area")));
        assert!(f.horizontal_state().unclamped_offset().x > 1.0);
        f.mouse_release(moved);
        let released = f.horizontal_state();
        assert!(
            released.velocity().x > 1.0,
            "actual horizontal release velocity"
        );
        f.draw(vec![]);
        let coasting = f.horizontal_state();
        assert!(
            coasting.velocity().x > 1.0
                && coasting.unclamped_offset().x > released.unclamped_offset().x
        );
        let x = coasting.unclamped_offset().x;
        if appear {
            f.cover = Cover::Origin;
        }
        for _ in 0..4 {
            f.draw(vec![]);
            if appear {
                assert_horizontal_frozen(&f, x);
            }
        }
        if appear {
            f.cover = Cover::None;
            f.draw(vec![]);
            assert_horizontal_frozen(&f, x);
        } else {
            assert!(f.horizontal_state().unclamped_offset().x > x + 1.0);
        }
    }
}

#[test]
fn scroll_cover_1380_horizontal_held_drag_retires_at_cover() {
    for bar in [false, true] {
        for interrupted in [false, true] {
            let mut f = Fixture::new_horizontal();
            let p = if bar {
                f.horizontal_handle.unwrap().center()
            } else {
                f.horizontal_background_point()
            };
            let delta = egui::vec2(if bar { 40.0 } else { -40.0 }, 0.0);
            let own = if bar {
                f.horizontal_id().with(0_usize)
            } else {
                f.horizontal_id().with("area")
            };
            f.mouse_press(p);
            f.mouse_move(p + delta);
            assert_eq!(f.ctx.dragged_id(), Some(own));
            let stable = f.draw(vec![]);
            let x = f.horizontal_state().unclamped_offset().x;
            assert!(x > 1.0);
            if interrupted {
                f.cover = Cover::Origin;
            }
            let frame = f.mouse_move(p + delta * 2.0);
            if interrupted {
                assert_horizontal_frozen(&f, x);
                close(frame.inner_rect.left(), stable.inner_rect.left());
                let current = if bar {
                    f.horizontal_id().with(0_usize)
                } else {
                    f.horizontal_id().with("area")
                };
                // egui may retain the old, disappeared drag owner. It must
                // never deliver that drag to the replacement ScrollArea.
                assert_ne!(current, own);
                assert_ne!(f.ctx.dragged_id(), Some(current));
            }
            f.cover = Cover::None;
            let mut pos = p + delta * 3.0;
            let frame = f.mouse_move(pos);
            if interrupted {
                assert_horizontal_frozen(&f, x);
                close(frame.inner_rect.left(), stable.inner_rect.left());
            } else {
                assert!(f.horizontal_state().unclamped_offset().x > x + 1.0);
            }
            for _ in 0..2 {
                pos += delta * 0.125;
                let frame = f.mouse_move(pos);
                if interrupted {
                    assert_horizontal_frozen(&f, x);
                    close(frame.inner_rect.left(), stable.inner_rect.left());
                }
            }
            f.mouse_release(pos);
            if interrupted {
                assert_horizontal_frozen(&f, x);
            }
            let fresh = if bar {
                f.horizontal_handle.unwrap().center()
            } else {
                f.horizontal_background_point()
            };
            f.mouse_press(fresh);
            let x = f.horizontal_state().unclamped_offset().x;
            f.mouse_move(fresh + delta);
            assert!(
                f.horizontal_state().unclamped_offset().x > x + 1.0,
                "fresh horizontal drag"
            );
        }
    }
}

#[test]
fn scroll_cover_1380_horizontal_bar_pressed_during_cover_requires_fresh_press() {
    for move_before_close in [false, true] {
        for covered in [false, true] {
            let mut f = Fixture::new_horizontal();
            let p = f.horizontal_handle.unwrap().center();
            let x = f.horizontal_state().unclamped_offset().x;
            if covered {
                f.cover = Cover::Origin;
            }
            // The preceding pass still had an interactive bar. The move is
            // deliberately longer than the click tolerance, as agreed.
            f.mouse_press(p);
            if !move_before_close {
                f.cover = Cover::None;
            }
            f.mouse_move(p + egui::vec2(60.0, 0.0));
            if covered {
                assert_horizontal_frozen(&f, x);
            }
            f.cover = Cover::None;
            let end = p + egui::vec2(100.0, 0.0);
            f.mouse_move(end);
            f.mouse_release(end);
            if covered {
                assert_horizontal_frozen(&f, x);
            } else {
                assert!(f.horizontal_state().unclamped_offset().x > x + 1.0);
            }
            let fresh = f.horizontal_handle.unwrap().center();
            let x = f.horizontal_state().unclamped_offset().x;
            f.mouse_press(fresh);
            f.mouse_move(fresh + egui::vec2(60.0, 0.0));
            assert!(f.horizontal_state().unclamped_offset().x > x + 1.0);
        }
    }
}

#[test]
fn scroll_cover_1380_horizontal_cover_preserves_offset_and_painted_bar_geometry() {
    for covered in [false, true] {
        let mut f = Fixture::new_horizontal();
        let p = f.horizontal_handle.unwrap().center();
        f.mouse_press(p);
        let moved = p + egui::vec2(60.0, 0.0);
        f.mouse_move(moved);
        f.mouse_release(moved);
        f.draw(vec![egui::Event::PointerGone]);
        let x = f.horizontal_state().unclamped_offset().x;
        assert!(x > 1.0);
        let handle = f.horizontal_handle.unwrap();
        let bar = f.horizontal_bar();
        if covered {
            f.cover = Cover::Origin;
        }
        f.draw(vec![]);
        assert_horizontal_frozen(&f, x);
        assert_eq!(f.horizontal_handle, Some(handle));
        assert_eq!(f.horizontal_bar(), bar);
        let p = handle.center();
        f.mouse_press(p);
        f.mouse_move(p + egui::vec2(60.0, 0.0));
        if covered {
            assert_horizontal_frozen(&f, x);
            assert_eq!(f.horizontal_handle, Some(handle));
            assert_eq!(f.horizontal_bar(), bar);
        } else {
            assert!(f.horizontal_state().unclamped_offset().x > x + 1.0);
            assert_ne!(f.horizontal_handle, Some(handle));
        }
    }
}

#[test]
fn scroll_cover_1380_horizontal_cover_keeps_header_resize_capture() {
    for covered in [false, true] {
        let mut f = Fixture::new_horizontal();
        let frame = f.draw(vec![]);
        let p = egui::pos2(
            frame.surface_rect.left() + 96.0 - 4.0,
            frame.surface_rect.top() + 10.0,
        );
        f.mouse_press(p);
        f.mouse_move(p + egui::vec2(12.0, 0.0));
        let owner = f.ctx.dragged_id().expect("header resize capture");
        assert_ne!(owner, f.horizontal_id().with("area"));
        assert_ne!(owner, f.horizontal_id().with(0_usize));
        let width = f
            .app
            .settings
            .details_column_widths
            .iter()
            .find(|entry| entry.column == DetailsColumnId::Preview)
            .unwrap()
            .width;
        assert!(width > 96.0, "real preview-column resize");
        if covered {
            f.cover = Cover::Origin;
        }
        let end = p + egui::vec2(28.0, 0.0);
        f.mouse_move(end);
        assert_eq!(f.ctx.dragged_id(), Some(owner));
        assert!(
            f.app
                .settings
                .details_column_widths
                .iter()
                .find(|entry| entry.column == DetailsColumnId::Preview)
                .unwrap()
                .width
                > width
        );
        f.mouse_release(end);
    }
}

#[test]
fn scroll_cover_1380_horizontal_track_press_on_cover_boundary_stays_frozen() {
    for cover_frames in [1, 3] {
        for short_click in [false, true] {
            for covered in [false, true] {
                let mut f = Fixture::new_horizontal();
                let initial = f.draw(vec![]);
                let x = f.horizontal_state().unclamped_offset().x;
                let bar = f.horizontal_bar();
                let handle = f.horizontal_handle.unwrap();
                let p = egui::pos2((handle.right() + bar.right()) * 0.5, bar.center().y);
                assert!(bar.contains(p) && p.x > handle.right() + 8.0);
                let owner = f.horizontal_id().with(0_usize);

                if covered {
                    f.cover = Cover::Origin;
                }
                let mut events = vec![egui::Event::PointerMoved(p), button(p, true)];
                if short_click {
                    events.push(button(p, false));
                }
                let pressed = f.draw(events);
                assert!(f.ctx.pointer_button_targets().iter().any(
                    |(_, button, pressed, target, allowed)| *button == egui::PointerButton::Primary
                        && *pressed
                        && *target == Some(owner)
                        && *allowed
                ));
                if covered {
                    assert_horizontal_frozen(&f, x);
                    close(pressed.inner_rect.left(), initial.inner_rect.left());
                } else {
                    assert!(f.horizontal_state().unclamped_offset().x > x + 1.0);
                }

                let mut pos = p;
                for _ in 1..cover_frames {
                    let frame = if short_click {
                        f.draw(vec![])
                    } else {
                        pos.x -= 12.0;
                        f.mouse_move(pos)
                    };
                    if covered {
                        assert_horizontal_frozen(&f, x);
                        close(frame.inner_rect.left(), initial.inner_rect.left());
                    }
                }
                f.cover = Cover::None;
                for _ in 0..3 {
                    let frame = if short_click {
                        f.draw(vec![])
                    } else {
                        // Let the original press cross the uncover boundary,
                        // including movement beyond egui's click tolerance.
                        pos.x -= 12.0;
                        f.mouse_move(pos)
                    };
                    if covered {
                        assert_horizontal_frozen(&f, x);
                        close(frame.inner_rect.left(), initial.inner_rect.left());
                    } else {
                        assert!(frame.inner_rect.left() < initial.inner_rect.left() - 1.0);
                    }
                }
                if !short_click {
                    f.mouse_release(pos);
                }
                for _ in 0..3 {
                    let frame = f.draw(vec![]);
                    if covered {
                        assert_horizontal_frozen(&f, x);
                        close(frame.inner_rect.left(), initial.inner_rect.left());
                    }
                }

                // A new press after uncovering must still act on the bar.
                let fresh = f.horizontal_handle.unwrap().center();
                let before = f.horizontal_state().unclamped_offset().x;
                let delta = egui::vec2(if covered { 40.0 } else { -40.0 }, 0.0);
                f.mouse_press(fresh);
                f.mouse_move(fresh + delta);
                assert!((f.horizontal_state().unclamped_offset().x - before).abs() > 1.0);
                f.mouse_release(fresh + delta);
            }
        }
    }
}

#[test]
fn scroll_cover_1380_horizontal_track_release_after_one_frame_cover_stays_frozen() {
    for covered in [false, true] {
        let mut f = Fixture::new_horizontal();
        let initial = f.draw(vec![]);
        let x = f.horizontal_state().unclamped_offset().x;
        let bar = f.horizontal_bar();
        let handle = f.horizontal_handle.unwrap();
        let p = egui::pos2((handle.right() + bar.right()) * 0.5, bar.center().y);
        assert!(p.x > handle.right() + 8.0);
        if covered {
            f.cover = Cover::Origin;
        }
        f.mouse_press(p);
        if covered {
            assert_horizontal_frozen(&f, x);
        } else {
            assert!(f.horizontal_state().unclamped_offset().x > x + 1.0);
        }
        // No intervening move: the old press is still a click candidate.
        f.cover = Cover::None;
        let released = f.mouse_release(p);
        if covered {
            assert_horizontal_frozen(&f, x);
            close(released.inner_rect.left(), initial.inner_rect.left());
        }
        for _ in 0..3 {
            let frame = f.draw(vec![]);
            if covered {
                assert_horizontal_frozen(&f, x);
                close(frame.inner_rect.left(), initial.inner_rect.left());
            } else {
                assert!(frame.inner_rect.left() < initial.inner_rect.left() - 1.0);
            }
        }
        if covered {
            f.mouse_press(p);
            assert!(f.horizontal_state().unclamped_offset().x > x + 1.0);
            f.mouse_release(p);
        }
    }
}

#[test]
fn scroll_cover_1380_horizontal_width_shrink_clamps_like_uncovered() {
    for fit in [false, true] {
        let mut control = Vec::new();
        for covered in [false, true] {
            let mut f = Fixture::with_settings(true, |settings| {
                settings.details_name_width_auto = false;
                settings.details_name_width = 800.0;
                settings.details_show_preview = true;
                settings.details_column_widths = vec![DetailsColumnWidth {
                    column: DetailsColumnId::Preview,
                    width: 96.0,
                }];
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
            });
            let unscrolled_left = f.draw(vec![]).inner_rect.left();
            let bar = f.horizontal_bar();
            let p = egui::pos2(bar.right() - 8.0, bar.center().y);
            assert!(p.x > f.horizontal_handle.unwrap().right());
            f.draw(vec![
                egui::Event::PointerMoved(p),
                button(p, true),
                button(p, false),
            ]);
            f.draw(vec![]);
            let x = f.horizontal_state().unclamped_offset().x;
            assert!(x > 100.0, "actual bar must reach the right edge");
            if covered {
                f.cover = Cover::Origin;
            }
            f.draw(vec![]);
            assert_horizontal_frozen(&f, x);
            f.app.settings.details_name_width = if fit { 200.0 } else { 720.0 };
            let mut trace = Vec::new();
            for _ in 0..4 {
                let frame = f.draw(vec![]);
                let state = f.horizontal_state();
                close(state.unclamped_offset().x, state.clamped_offset().x);
                assert_eq!(state.velocity().x, 0.0);
                trace.push((state.clamped_offset().x, frame.inner_rect.left()));
            }
            let (clamped, drawn_left) = *trace.last().unwrap();
            assert!(clamped < x - 1.0);
            if fit {
                close(clamped, 0.0);
                close(drawn_left, unscrolled_left);
            } else {
                assert!(clamped > 1.0 && f.horizontal_handle.is_some());
            }
            if covered {
                assert_eq!(trace.len(), control.len());
                for ((x, left), (control_x, control_left)) in
                    trace.into_iter().zip(control.iter().copied())
                {
                    close(x, control_x);
                    close(left, control_left);
                }
            } else {
                control = trace;
            }
            f.cover = Cover::None;
            for _ in 0..3 {
                let frame = f.draw(vec![]);
                assert_horizontal_frozen(&f, clamped);
                close(frame.inner_rect.left(), drawn_left);
            }
        }
    }
}

#[test]
fn scroll_cover_1380_horizontal_cover_epochs_remove_old_scroll_states() {
    let mut f = Fixture::new_horizontal();
    let p = f.horizontal_handle.unwrap().center();
    f.mouse_press(p);
    f.mouse_move(p + egui::vec2(40.0, 0.0));
    f.mouse_release(p + egui::vec2(40.0, 0.0));
    let x = f.horizontal_state().unclamped_offset().x;
    assert!(x > 1.0);
    let mut current = f.horizontal_id();
    let mut retired = Vec::new();
    for cover in [
        Cover::Origin,
        Cover::None,
        Cover::Origin,
        Cover::None,
        Cover::Origin,
        Cover::None,
    ] {
        f.cover = cover;
        f.draw(vec![]);
        let next = f.horizontal_id();
        retired.push(current);
        assert!(!retired.contains(&next));
        for id in &retired {
            assert!(egui::scroll_area::State::load(&f.ctx, *id).is_none());
        }
        assert_horizontal_frozen(&f, x);
        f.discard_once = true;
        let passes = f.draw_passes(vec![], None);
        f.discard_once = false;
        assert_eq!(passes.len(), 2);
        for pass in passes {
            assert_eq!(
                pass.horizontal_id,
                Some(next),
                "unchanged cover keeps its identity"
            );
        }
        assert_horizontal_frozen(&f, x);
        current = next;
    }
}

fn horizontal_wheel() -> egui::Event {
    egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(-120.0, 0.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: egui::Modifiers::NONE,
    }
}

fn assert_selection_bar_frozen(f: &Fixture, x: f32) {
    let state = f.selection_bar_state();
    close(state.unclamped_offset().x, x);
    assert_eq!(state.velocity().x, 0.0);
}

#[test]
fn scroll_cover_1380_selection_bar_drag_track_and_wheel() {
    for details in [false, true] {
        for cover in [Cover::None, Cover::Popup, Cover::Menu] {
            for operation in 0..3 {
                let mut f = Fixture::new_selection_bar(details);
                let x = f.selection_bar_state().unclamped_offset().x;
                let content = f.selection_bar_content();
                let handle = f.selection_bar_handle.unwrap().center();
                let track = f.selection_bar_track();
                f.cover = cover;
                f.draw(vec![]);
                f.draw(vec![]);
                match operation {
                    0 => {
                        f.mouse_press(handle);
                        let moved = handle + egui::vec2(60.0, 0.0);
                        f.mouse_move(moved);
                        if !matches!(cover, Cover::None) {
                            assert_selection_bar_frozen(&f, x);
                        }
                        f.mouse_release(moved);
                    }
                    1 => {
                        f.mouse_press(track);
                        if !matches!(cover, Cover::None) {
                            assert_selection_bar_frozen(&f, x);
                        }
                        f.mouse_release(track);
                    }
                    _ => {
                        f.draw(vec![
                            egui::Event::PointerMoved(content.center()),
                            horizontal_wheel(),
                        ]);
                    }
                }
                if matches!(cover, Cover::None) {
                    assert!(
                        f.selection_bar_state().unclamped_offset().x > x + 1.0,
                        "uncovered selection bar operation={operation}, details={details}"
                    );
                } else {
                    assert_selection_bar_frozen(&f, x);
                    f.draw(vec![]);
                    assert_selection_bar_frozen(&f, x);
                }
            }
        }
    }
}

#[test]
fn scroll_cover_1380_selection_bar_column_menu_closing_click() {
    for details in [false, true] {
        let mut f = Fixture::new_selection_bar(details);
        let content = f.selection_bar_content();
        let header = egui::pos2(content.left() + 30.0, content.top() + 10.0);
        let track = f.selection_bar_track();
        let x = f.selection_bar_state().unclamped_offset().x;
        let mut events = vec![egui::Event::PointerMoved(header)];
        for pressed in [true, false] {
            events.push(egui::Event::PointerButton {
                pos: header,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
        f.draw(events);
        assert!(App::details_column_context_menu_is_open(&f.ctx));
        f.draw(vec![]);
        assert!(App::details_column_context_menu_is_open(&f.ctx));
        let popup_id = egui::Popup::current_open_id_for(&f.ctx, f.ctx.viewport_id()).unwrap();
        let popup = f.ctx.read_response(popup_id).expect("actual column menu");
        assert!(
            !popup.rect.contains(track),
            "track must be outside the column menu"
        );

        f.draw(vec![
            egui::Event::PointerMoved(track),
            button(track, true),
            button(track, false),
        ]);
        assert!(!App::details_column_context_menu_is_open(&f.ctx));
        assert_selection_bar_frozen(&f, x);
        f.draw(vec![]);
        assert_selection_bar_frozen(&f, x);

        f.mouse_press(track);
        assert!(f.selection_bar_state().unclamped_offset().x > x + 1.0);
        f.mouse_release(track);
    }
}

#[test]
fn scroll_cover_1380_selection_bar_popup_drawn_later_blocks_wheel() {
    for details in [false, true] {
        for cover in [Cover::None, Cover::Popup] {
            let mut f = Fixture::new_selection_bar(details);
            let point = f.selection_bar_content().center();
            let x = f.selection_bar_state().unclamped_offset().x;
            f.popup_after_selection_bar = true;
            f.cover = cover;
            f.draw(vec![]);
            assert_eq!(
                egui::Popup::is_any_open(&f.ctx),
                matches!(cover, Cover::Popup)
            );
            f.draw(vec![egui::Event::PointerMoved(point), horizontal_wheel()]);
            if matches!(cover, Cover::Popup) {
                assert_selection_bar_frozen(&f, x);
                f.draw(vec![]);
                assert_selection_bar_frozen(&f, x);
            } else {
                assert!(f.selection_bar_state().unclamped_offset().x > x + 1.0);
            }
        }
    }
}

#[test]
fn scroll_cover_1380_selection_bar_coast_stops_when_cover_appears() {
    for details in [false, true] {
        for cover in [Cover::None, Cover::Popup, Cover::Menu] {
            let mut f = Fixture::new_selection_bar(details);
            let content = f.selection_bar_content();
            // Leave the selection row empty to exercise the native background drag.
            let point = egui::pos2(content.center().x, content.bottom() - 12.0);
            f.mouse_press(point);
            let moved = point - egui::vec2(60.0, 0.0);
            f.mouse_move(moved);
            assert_eq!(f.ctx.dragged_id(), Some(f.selection_bar_id().with("area")));
            f.mouse_release(moved);
            let released = f.selection_bar_state();
            assert!(released.velocity().x > 1.0);
            f.draw(vec![]);
            let coasting = f.selection_bar_state();
            let x = coasting.unclamped_offset().x;
            assert!(coasting.velocity().x > 1.0 && x > released.unclamped_offset().x);

            f.cover = cover;
            for _ in 0..4 {
                f.draw(vec![]);
                if !matches!(cover, Cover::None) {
                    assert_selection_bar_frozen(&f, x);
                }
            }
            if matches!(cover, Cover::None) {
                assert!(f.selection_bar_state().unclamped_offset().x > x + 1.0);
            } else {
                f.cover = Cover::None;
                f.draw(vec![]);
                assert_selection_bar_frozen(&f, x);
            }
        }
    }
}

#[test]
fn scroll_cover_1380_selection_bar_cover_preserves_offset_and_id() {
    for details in [false, true] {
        let mut f = Fixture::new_selection_bar(details);
        let point = f.selection_bar_handle.unwrap().center();
        f.mouse_press(point);
        let moved = point + egui::vec2(60.0, 0.0);
        f.mouse_move(moved);
        f.mouse_release(moved);
        let x = f.selection_bar_state().unclamped_offset().x;
        assert!(x > 1.0);
        let id = f.selection_bar_id();
        for cover in [Cover::Popup, Cover::None, Cover::Menu, Cover::None] {
            f.cover = cover;
            f.draw(vec![]);
            assert_eq!(f.selection_bar_id(), id);
            assert_selection_bar_frozen(&f, x);
        }
    }
}
