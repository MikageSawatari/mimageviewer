use eframe::egui::{self, Pos2, Rect};

#[derive(Clone, Copy)]
struct Placement {
    screen: Rect,
    position: Position,
}

#[derive(Clone, Copy)]
enum Position {
    Unmeasured,
    Provisional(Pos2),
    Fixed(Pos2),
}

/// Measure on opening, then keep the preferred top-left until the screen changes.
pub(crate) fn steady_modal(ctx: &egui::Context, id: egui::Id) -> egui::Modal {
    steady_modal_on(ctx, id, egui::Order::Foreground)
}

/// The same placement, on the layer that will actually display the modal.
pub(crate) fn steady_modal_on(
    ctx: &egui::Context,
    id: egui::Id,
    order: egui::Order,
) -> egui::Modal {
    let screen = ctx.content_rect();
    let key = id.with(("steady_modal", ctx.viewport_id()));
    let layer = egui::LayerId::new(order, id);
    let (visible, rect) = ctx.memory(|memory| {
        (
            memory.areas().visible_last_frame(&layer),
            memory.area_rect(id),
        )
    });
    let mut placement = ctx.data_mut(|data| data.get_temp::<Placement>(key));
    let mut area = egui::Area::new(id)
        .kind(egui::UiKind::Modal)
        .sense(egui::Sense::hover())
        .order(order)
        .interactable(true);
    if !visible {
        placement = Some(Placement {
            screen,
            position: Position::Unmeasured,
        });
        area = area
            .sizing_pass(true)
            .default_size(egui::vec2(600.0_f32.min(screen.width()), screen.height()));
    } else {
        let state = placement.get_or_insert(Placement {
            screen,
            position: Position::Unmeasured,
        });
        if state.screen != screen {
            if let Some(rect) = rect {
                // Measure with the full new screen height, not only the space below the old center.
                state.position = Position::Provisional(egui::pos2(
                    screen.center().x - rect.width() * 0.5,
                    screen.top(),
                ));
                state.screen = screen;
                ctx.request_discard("steady modal screen changed; measure before recentering");
            }
        } else if matches!(
            state.position,
            Position::Unmeasured | Position::Provisional(_)
        ) {
            if let Some(rect) = rect {
                state.position = Position::Fixed(screen.center() - rect.size() * 0.5);
            }
        }
        if let Position::Provisional(left_top) | Position::Fixed(left_top) = state.position {
            area = area.fixed_pos(left_top);
        }
    }
    ctx.data_mut(|data| data.insert_temp(key, placement.unwrap()));
    egui::Modal::new(id).area(area)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(
        ctx: &egui::Context,
        viewport: egui::ViewportId,
        screen: egui::Vec2,
        contents: Option<egui::Vec2>,
        order: egui::Order,
    ) -> Option<(Rect, bool)> {
        let child = egui::ViewportId::from_hash_of("steady_child");
        let mut result = None;
        let output =
            ctx.run_ui(
                egui::RawInput {
                    viewport_id: viewport,
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, screen)),
                    viewports: [
                        (egui::ViewportId::ROOT, egui::ViewportInfo::default()),
                        (
                            child,
                            egui::ViewportInfo {
                                parent: Some(egui::ViewportId::ROOT),
                                ..Default::default()
                            },
                        ),
                    ]
                    .into_iter()
                    .collect(),
                    ..Default::default()
                },
                |root| {
                    if viewport == egui::ViewportId::ROOT {
                        root.ctx().show_viewport_deferred(
                            child,
                            egui::ViewportBuilder::default(),
                            |_, _| {},
                        );
                    }
                    if let Some(size) = contents {
                        let mut visible = false;
                        let response =
                            steady_modal_on(root.ctx(), egui::Id::unique("steady_test"), order)
                                .show(root.ctx(), |ui| {
                                    visible = ui.is_visible();
                                    ui.allocate_exact_size(size, egui::Sense::hover());
                                });
                        result = Some((response.response.rect, visible));
                    }
                },
            );
        crate::egui_output::discard_headless_output(output);
        result
    }

    fn settled(
        ctx: &egui::Context,
        viewport: egui::ViewportId,
        screen: egui::Vec2,
        size: egui::Vec2,
        order: egui::Order,
        first_may_measure: bool,
    ) -> Rect {
        let mut rect = Rect::NOTHING;
        for pass in 0..4 {
            let (current, visible) = frame(ctx, viewport, screen, Some(size), order).unwrap();
            assert!(visible || (first_may_measure && pass == 0));
            rect = current;
        }
        rect
    }

    fn near(a: egui::Vec2, b: egui::Vec2) {
        assert!((a - b).length() <= 1.5, "{a:?} != {b:?}");
    }

    #[test]
    fn steady_modal_open_growth_shrink_constraint_and_screen_change() {
        for order in [egui::Order::Foreground, egui::Order::Debug] {
            for screen in [egui::vec2(1093.0, 614.0), egui::vec2(1600.0, 900.0)] {
                let ctx = egui::Context::default();
                let vp = egui::ViewportId::ROOT;
                let small = egui::vec2(180.0, 60.0);
                let large = egui::vec2(420.0, 300.0);
                settled(&ctx, vp, screen, small, order, true);
                frame(&ctx, vp, screen, None, order);
                assert!(!frame(&ctx, vp, screen, Some(large), order).unwrap().1);
                let first = frame(&ctx, vp, screen, Some(large), order).unwrap();
                assert!(first.1);
                let final_rect = settled(&ctx, vp, screen, large, order, false);
                near(first.0.size(), final_rect.size());
                near(first.0.min.to_vec2(), final_rect.min.to_vec2());
                let grown = settled(
                    &ctx,
                    vp,
                    screen,
                    large + egui::vec2(30.0, 30.0),
                    order,
                    false,
                );
                near(grown.min.to_vec2(), final_rect.min.to_vec2());
                let shrunk = settled(&ctx, vp, screen, small, order, false);
                near(shrunk.min.to_vec2(), final_rect.min.to_vec2());
                let overflow = settled(
                    &ctx,
                    vp,
                    screen,
                    egui::vec2(180.0, screen.y - 60.0),
                    order,
                    false,
                );
                assert!(overflow.top() < shrunk.top());
                assert!(overflow.bottom() <= screen.y + 1.0);
                let returned = settled(&ctx, vp, screen, small, order, false);
                near(returned.min.to_vec2(), shrunk.min.to_vec2());
                let changed = screen + egui::vec2(200.0, 100.0);
                let recentered = settled(&ctx, vp, changed, small, order, false);
                near(recentered.center().to_vec2(), changed * 0.5);
            }
        }
    }

    #[test]
    fn steady_modal_viewports_are_independent() {
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        let root = egui::ViewportId::ROOT;
        let child = egui::ViewportId::from_hash_of("steady_child");
        let screen = egui::vec2(1600.0, 900.0);
        let size = egui::vec2(180.0, 60.0);
        let order = egui::Order::Foreground;
        let before = settled(&ctx, root, screen, size, order, true);
        settled(
            &ctx,
            child,
            egui::vec2(1093.0, 614.0),
            size * 2.0,
            order,
            true,
        );
        let after = settled(&ctx, root, screen, size, order, true);
        near(before.min.to_vec2(), after.min.to_vec2());
        near(before.size(), after.size());
    }

    #[test]
    fn steady_modal_screen_expansion_matches_opening_on_large_screen() {
        let draw = |ctx: &egui::Context, screen: egui::Vec2| {
            let mut rect = Rect::NOTHING;
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, screen)),
                    ..Default::default()
                },
                |root| {
                    rect = steady_modal(root.ctx(), egui::Id::unique("expanding_scroll_modal"))
                        .show(root.ctx(), |ui| {
                            ui.set_width(300.0);
                            let bottom_margin =
                                egui::Frame::popup(ui.style()).total_margin().bottom;
                            // Like screen-bounded dialog bodies, the scroller also respects
                            // the space left below its current position.
                            ui.set_max_height(
                                (screen.y - ui.cursor().top() - bottom_margin).max(1.0),
                            );
                            egui::ScrollArea::vertical()
                                .max_height(ui.ctx().content_rect().height() - 120.0)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.set_min_height(2000.0);
                                });
                        })
                        .response
                        .rect;
                },
            );
            crate::egui_output::discard_headless_output(output);
            rect
        };
        let grown = egui::Context::default();
        let fresh = egui::Context::default();
        for _ in 0..4 {
            draw(&grown, egui::vec2(1093.0, 614.0));
        }
        let screen = egui::vec2(1600.0, 900.0);
        let mut after_expansion = Rect::NOTHING;
        let mut opened_large = Rect::NOTHING;
        for _ in 0..4 {
            after_expansion = draw(&grown, screen);
            opened_large = draw(&fresh, screen);
        }
        near(after_expansion.size(), opened_large.size());
        near(after_expansion.min.to_vec2(), opened_large.min.to_vec2());
        near(after_expansion.center().to_vec2(), screen * 0.5);
    }

    #[test]
    fn steady_modal_recenters_after_screen_dependent_content_is_laid_out() {
        let ctx = egui::Context::default();
        let draw = |screen: egui::Vec2, extra: f32, must_be_visible: bool| {
            let mut result = Rect::NOTHING;
            // The pass that notices the new screen is discarded; only the last pass is shown.
            let mut visible = false;
            let output =
                ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, screen)),
                        ..Default::default()
                    },
                    |root| {
                        let response =
                            steady_modal(root.ctx(), egui::Id::unique("screen_dependent_modal"))
                                .show(root.ctx(), |ui| {
                                    visible = ui.is_visible();
                                    ui.allocate_exact_size(
                                        egui::vec2(300.0, screen.y * 0.6 + extra),
                                        egui::Sense::hover(),
                                    );
                                });
                        result = response.response.rect;
                    },
                );
            crate::egui_output::discard_headless_output(output);
            assert!(visible || !must_be_visible);
            result
        };
        for _ in 0..4 {
            draw(egui::vec2(1600.0, 900.0), 0.0, false);
        }
        let screen = egui::vec2(1093.0, 614.0);
        let centered = draw(screen, 0.0, true);
        near(centered.center().to_vec2(), screen * 0.5);
        assert!(centered.top() >= 0.0);
        for extra in [40.0, -40.0, 0.0] {
            let mut rect = Rect::NOTHING;
            for _ in 0..3 {
                rect = draw(screen, extra, true);
            }
            near(rect.min.to_vec2(), centered.min.to_vec2());
        }
    }
}
