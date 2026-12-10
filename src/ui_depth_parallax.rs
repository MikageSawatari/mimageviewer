//! Pure drawing for the fullscreen 3D-photo controls; the viewer owns mode lifetime.

#[cfg(test)]
#[path = "ui_depth_parallax_tests.rs"]
mod tests;

use crate::depth_parallax::{DepthParallaxSettings, MotionKind};
use eframe::egui;

pub struct DepthPanelResponse {
    pub changed: bool,
    pub focus_adjusting: bool,
    pub close_requested: bool,
    pub export_requested: bool,
    pub rect: egui::Rect,
    pub header_rect: egui::Rect,
    pub footer_rect: egui::Rect,
    pub close_rect: egui::Rect,
    pub export_rect: egui::Rect,
    pub scroll: Option<egui::scroll_area::ScrollAreaOutput<()>>,
    pub slideshow_progress_rect: egui::Rect,
    slideshow_progress_painter: egui::Painter,
    slideshow_progress_shape: egui::layers::ShapeIdx,
}

impl DepthPanelResponse {
    /// Finalize this pass's paint slot after the viewer synchronizes its anchor.
    pub fn set_slideshow_progress(&self, progress: Option<f32>) {
        self.slideshow_progress_painter.set(
            self.slideshow_progress_shape,
            crate::ui_slideshow_progress::ring_shape(self.slideshow_progress_rect, progress),
        );
    }
}

/// Draw a fixed right panel. `status` is supplied by the request owner, with no I/O here.
/// The returned rectangle is also the viewer's canvas-input exclusion boundary.
pub fn draw_depth_parallax_panel(
    ctx: &egui::Context,
    settings: &mut DepthParallaxSettings,
    status: &str,
    panel_toggle_hint: Option<String>,
) -> DepthPanelResponse {
    draw_depth_parallax_panel_with_export(ctx, settings, status, false, panel_toggle_hint, None)
}

pub fn draw_depth_parallax_panel_with_export(
    ctx: &egui::Context,
    settings: &mut DepthParallaxSettings,
    status: &str,
    export_enabled: bool,
    panel_toggle_hint: Option<String>,
    slideshow_progress: Option<f32>,
) -> DepthPanelResponse {
    let screen = ctx.content_rect();
    let frame = crate::os_theme::dark_popup_frame(ctx);
    let width = 300.0_f32.min((screen.width() - 24.0).max(120.0));
    let content_width = width - frame.inner_margin.sum().x;
    let position = egui::pos2(screen.right() - width - 12.0, screen.top() + 60.0);
    let output = egui::Area::new(egui::Id::unique("depth_parallax_panel"))
        .order(egui::Order::Foreground)
        .fixed_pos(position)
        // Position and body bounds already come from the viewport. Area's
        // estimated natural size must not move this fixed header while sizing.
        .constrain(false)
        .show(ctx, |ui| {
            crate::os_theme::apply_dark_ui(ui);
            frame.show(ui, |ui| {
                ui.set_width(content_width);
                let mut close_requested = false;
                let mut close_rect = egui::Rect::NOTHING;
                let mut changed = false;
                let header = ui.horizontal(|ui| {
                    let title = egui::RichText::new("3D 写真").heading();
                    let title = egui::WidgetText::from(title).into_galley(
                        ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Heading,
                    );
                    let icon_width = ui.spacing().icon_width;
                    let (rect, response) = ui.allocate_exact_size(
                        egui::vec2(icon_width + ui.spacing().icon_spacing + title.size().x,
                            title.size().y.max(ui.spacing().interact_size.y)),
                        egui::Sense::click(),
                    );
                    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                    if response.clicked() {
                        settings.panel_collapsed = !settings.panel_collapsed;
                        changed = true;
                        // Rebuild Area's move-widget bounds in this frame before
                        // the next input can hit the previous body rectangle.
                        ctx.request_discard("depth panel collapsed/expanded");
                    }
                    let visuals = *ui.style().interact(&response);
                    if response.hovered() || response.is_pointer_button_down_on() {
                        ui.painter().rect_filled(rect, visuals.corner_radius, visuals.weak_bg_fill);
                    }
                    let mut icon_response = response.clone();
                    icon_response.rect = egui::Rect::from_center_size(
                        egui::pos2(rect.left() + icon_width * 0.5, rect.center().y),
                        egui::Vec2::splat(icon_width),
                    );
                    egui::collapsing_header::paint_default_icon(
                        ui, if settings.panel_collapsed { 0.0 } else { 1.0 }, &icon_response,
                    );
                    ui.painter().galley(
                        egui::pos2(rect.right() - title.size().x, rect.center().y - title.size().y * 0.5),
                        title, visuals.text_color(),
                    );
                    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "3D 写真"));
                    response.on_hover_text(if settings.panel_collapsed {
                        "設定を表示する"
                    } else {
                        "設定を折りたたむ"
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let close = ui.button("×").on_hover_text("3D 写真を終了");
                        close_requested = close.clicked();
                        close_rect = close.rect;
                        let side = close.rect.height().min(crate::ui_slideshow_progress::RING_DIAMETER);
                        let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(side), egui::Sense::hover());
                        let painter = ui.painter().clone();
                        let shape = painter.add(crate::ui_slideshow_progress::ring_shape(rect, slideshow_progress));
                        (painter, shape, rect)
                    }).inner
                });
                if settings.panel_collapsed {
                    return (
                        changed, false, close_requested, header.response.rect,
                        egui::Rect::NOTHING, close_rect, egui::Rect::NOTHING, false, None, header.inner,
                    );
                }
                ui.separator();
                // Measure the very same wrapped galleys that the fixed footer paints.
                // Include both its row spacing and the gap after the scroll body.
                let footer_rows: Vec<_> = std::iter::once(
                    "左 Ctrl+クリック: その場所の深さで止める",
                )
                .chain(panel_toggle_hint.as_deref())
                .map(|text| {
                    egui::WidgetText::from(
                        egui::RichText::new(text)
                            .small()
                            .color(ui.visuals().weak_text_color()),
                    )
                    .into_galley(
                        ui,
                        Some(egui::TextWrapMode::Wrap),
                        content_width,
                        egui::TextStyle::Small,
                    )
                })
                .collect();
                let footer_height = footer_rows.iter().map(|row| row.size().y).sum::<f32>()
                    + ui.spacing().item_spacing.y * footer_rows.len() as f32;
                // Area's natural height is not a usable ScrollArea parent constraint.
                // Reserve the real body viewport, subtracting the measured header/footer and frame.
                let body_height = (screen.bottom()
                    - 12.0
                    - f32::from(frame.inner_margin.bottom)
                    - ui.cursor().top()
                    - footer_height)
                .clamp(0.0, 380.0);
                let mut focus_adjusting = false;
                let mut export_rect = egui::Rect::NOTHING;
                let mut export_requested = false;
                let scroll = ui
                    .allocate_ui_with_layout(
                        egui::vec2(content_width, body_height),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            // Keep floating bars out of labels and numeric controls.
                            let scroll_style = &mut ui.style_mut().spacing.scroll;
                            scroll_style.floating_allocated_width =
                                scroll_style.bar_inner_margin + scroll_style.bar_width;
                            egui::ScrollArea::vertical()
                                .id_salt("depth_parallax_controls")
                                .max_height(body_height)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    let motion_label = ui.label("動き");
                                    let motion_combo = egui::ComboBox::from_id_salt("depth_motion")
                                        .selected_text(settings.motion.label())
                                        .popup_style(crate::os_theme::dark_popup_style(ctx))
                                        .show_ui(ui, |ui| {
                                            for &motion in MotionKind::all() {
                                                changed |= ui
                                                    .selectable_value(
                                                        &mut settings.motion,
                                                        motion,
                                                        motion.label(),
                                                    )
                                                    .changed();
                                            }
                                        });
                                    if motion_combo.inner.is_some() {
                                        // The fixed panel and menus both use Foreground.
                                        // Own this popup as a child so pressing a panel
                                        // control cannot raise the panel over its menu.
                                        ctx.set_sublayer(
                                            motion_combo.response.layer_id,
                                            egui::LayerId::new(
                                                egui::Order::Foreground,
                                                motion_combo.response.id.with("popup"),
                                            ),
                                        );
                                    }
                                    motion_combo.response.labelled_by(motion_label.id);
                                    ui.add_space(6.0);
                                    let strength_label = ui.label("強さ");
                                    let mut percent = settings.strength * 100.0;
                                    if ui
                                        .add(crate::ui_helpers::PanelSlider::new(&mut percent, 0.5..=5.0).id_salt("depth_strength").accessibility_label("強さ").suffix(" %"))
                                        .labelled_by(strength_label.id)
                                        .changed()
                                    {
                                        settings.strength = percent / 100.0;
                                        changed = true;
                                    }
                                    let period_label = ui.label("周期");
                                    changed |= ui
                                        .add_enabled(
                                            settings.motion != MotionKind::Mouse,
                                            crate::ui_helpers::PanelSlider::new(&mut settings.period_secs, 1.0..=10.0).id_salt("depth_period").accessibility_label("周期")
                                                .suffix(" 秒"),
                                        )
                                        .labelled_by(period_label.id)
                                        .changed();
                                    let focus_label = ui.label("止まる深さ");
                                    let focus = ui
                                        .add(crate::ui_helpers::PanelSlider::new(&mut settings.focus, 0.0..=1.0).id_salt("depth_focus").reset_to(0.5).accessibility_label("止まる深さ"))
                                        .labelled_by(focus_label.id);
                                    changed |= focus.changed();
                                    focus_adjusting |= focus.dragged() || focus.changed();
                                    ui.horizontal(|ui| {
                                        ui.weak("奥");
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.weak("手前");
                                            },
                                        );
                                    });
                                    if ui.small_button("既定値").clicked() {
                                        settings.focus = 0.5;
                                        changed = true;
                                        focus_adjusting = true;
                                    }
                                    ui.add_space(6.0);
                                    changed |= ui
                                        .checkbox(&mut settings.shape_depth, "奥行きを整える")
                                        .changed();
                                    ui.label(
                                        egui::RichText::new(
                                            "手前の床などが奥行きを占めて平らに見えるのを防ぎます。",
                                        )
                                        .small()
                                        .color(ui.visuals().weak_text_color()),
                                    );
                                    ui.separator();
                                    let export = ui
                                        .add_enabled(export_enabled, egui::Button::new("書き出し…"))
                                        .on_disabled_hover_text("奥行きの計算が終わると書き出せます");
                                    export_rect = export.rect;
                                    export_requested = export.clicked();
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(if status.is_empty() {
                                                " "
                                            } else {
                                                status
                                            })
                                            .small()
                                            .color(ui.visuals().weak_text_color()),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(status);
                                })
                        },
                    )
                    .inner;
                let footer = ui.vertical(|ui| {
                    for row in footer_rows {
                        ui.label(row);
                    }
                });
                (
                    changed,
                    focus_adjusting,
                    close_requested,
                    header.response.rect,
                    footer.response.rect,
                    close_rect,
                    export_rect,
                    export_requested,
                    Some(scroll),
                    header.inner,
                )
            })
        });
    let (
        changed,
        focus_adjusting,
        close_requested,
        header_rect,
        footer_rect,
        close_rect,
        export_rect,
        export_requested,
        scroll,
        (slideshow_progress_painter, slideshow_progress_shape, slideshow_progress_rect),
    ) = output.inner.inner;
    crate::cvd_sim::exclude_indicator_right_panel(ctx, output.response.rect);
    DepthPanelResponse {
        changed,
        focus_adjusting,
        close_requested,
        export_requested,
        rect: output.response.rect,
        header_rect,
        footer_rect,
        close_rect,
        export_rect,
        scroll,
        slideshow_progress_painter,
        slideshow_progress_shape,
        slideshow_progress_rect,
    }
}

#[cfg(test)]
mod panel_slider_g_tests {
    use super::*;
    use crate::ui_helpers::panel_slider::assert_numeric_entry_survives_conditional_rows;

    #[test]
    fn panel_slider_g_depth_real_panel_keeps_each_character_with_status_changes() {
        for (label, input, expected) in [
            ("強さ", "1.25", 1.25),
            ("周期", "2.25", 2.25),
            ("止まる深さ", ".250", 0.25),
        ] {
            let state = assert_numeric_entry_survives_conditional_rows(
                DepthParallaxSettings::default(),
                label,
                input,
                expected,
                |ui, state, row| {
                    draw_depth_parallax_panel(
                        ui.ctx(),
                        state,
                        if row { "Preparing model" } else { "" },
                        None,
                    );
                },
            );
            let actual = match label {
                "強さ" => state.strength * 100.0,
                "周期" => state.period_secs,
                _ => state.focus,
            };
            assert!((actual as f64 - expected).abs() < 1e-5);
        }
    }
}
