//! UI 描画と整形に関する小さなヘルパー関数群。
//!
//! どの関数も `&mut App` には依存せず、純粋な引数だけで動作する。
//! - 整形系: `format_bytes`, `format_count`, `truncate_name`
//! - ソート系: `natural_sort_key`, `NaturalChunk`
//! - 描画系: `draw_play_icon`, `draw_zip_badge`, `draw_pdf_badge`, `draw_histogram`, `draw_format_rows`
//! - ナビ系: `adjacent_navigable_idx`
//! - 外部連携: `open_external_player`, `open_recycle_bin_async`

use std::path::Path;

use crate::grid_item::GridItem;
use eframe::egui;

/// Raise a child window only when a known visible background panel overtakes it.
/// Unknown foreground areas (including menus) retain their ownership and order.
pub(crate) fn maintain_window_above_background_panels(
    ctx: &egui::Context,
    layer: egui::LayerId,
    background_panels: &[egui::Id],
) -> bool {
    if egui::Popup::is_any_open(ctx) {
        return false;
    }
    let needs_raise = ctx.memory(|memory| {
        let mut found = false;
        let mut panel_above = false;
        for candidate in memory.layer_ids() {
            if candidate == layer {
                found = true;
                continue;
            }
            if found
                && candidate.order == egui::Order::Foreground
                && memory.areas().is_visible(&candidate)
            {
                if !background_panels.contains(&candidate.id) {
                    return false;
                }
                panel_above = true;
            }
        }
        panel_above
    });
    if needs_raise {
        ctx.move_to_top(layer);
    }
    needs_raise
}

/// Keep this modal window's open popup above it even while its title bar moves.
/// Call after drawing the background popup owners and then the window. A popup
/// already owned by another surface must remain that surface's direct child.
pub(crate) fn own_window_popup(ctx: &egui::Context, window_layer: egui::LayerId) {
    if let Some(popup) = egui::Popup::current_open_id_for(ctx, ctx.viewport_id()) {
        let popup_layer = egui::LayerId::new(egui::Order::Foreground, popup);
        let parent = ctx.memory(|memory| memory.areas().parent_layer(popup_layer));
        if parent.is_none_or(|parent| parent == window_layer) {
            ctx.set_sublayer(window_layer, popup_layer);
        }
    }
}

pub(crate) mod panel_slider;
pub(crate) use panel_slider::PanelSlider;

#[cfg(test)]
pub(crate) mod wrapped_layout_tests;

/// Wrap every row (including a Label's text rows) inside the same left inset.
/// Call from a top-down, left-aligned parent. The returned response rect's left
/// edge is at the inset, rather than at the parent's left edge.
/// Unlike an initial `add_space`, the inset belongs to the child's max_rect.
/// Keep one child scope, as in `horizontal_wrapped`, so widget IDs stay stable.
pub(crate) fn indented_wrapped<R>(
    ui: &mut egui::Ui,
    indent: f32,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    let mut rect = ui.available_rect_before_wrap();
    rect.min.x += indent.max(0.0);
    // Preserve the inset at tiny widths, allowing rightward overflow from a zero-width region.
    rect.max.x = rect.max.x.max(rect.min.x);
    rect.max.y = rect.min.y + ui.spacing().interact_size.y;
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true)),
        add_contents,
    )
}

/// Last press of this button in this pass, even if already released. A
/// previous pass's origin is valid only while this button remains down.
pub(crate) fn button_press_origin(
    input: &egui::InputState,
    button: egui::PointerButton,
) -> Option<egui::Pos2> {
    input
        .pointer
        .button_events()
        .rev()
        .find_map(|event| match event {
            egui::PointerButtonEvent::Pressed {
                button: pressed,
                pos,
            } if pressed == button => Some(pos),
            _ => None,
        })
        .or_else(|| {
            input
                .pointer
                .button_down(button)
                .then(|| input.pointer.press_origin())
                .flatten()
        })
}

/// Modifiers of the last accepted click release near this response in this pass.
/// Without a pointer click by this button, or with consumed/mismatched events, retain the current modifiers.
/// Releases outside the expanded rect (including distant releases without a move event) fall back to current modifiers.
pub(crate) fn click_modifiers(
    response: &egui::Response,
    button: egui::PointerButton,
) -> egui::Modifiers {
    if !response.clicked_by(button) {
        return response.ctx.input(|input| input.modifiers);
    }
    let radius = response.ctx.global_style().interaction.interact_radius
        + response.ctx.options(|o| o.input_options.max_click_dist);
    // The press selects the target within interact_radius; the release may move up to max_click_dist.
    let release_rect = response.interact_rect.expand(radius);
    response.ctx.input(|input| {
        let mut releases = input.pointer.released_buttons_with_click_counts();
        let mut clicked = None;
        for event in &input.events {
            let (released, modifiers, position) = match event {
                egui::Event::PointerButton {
                    button,
                    pressed: false,
                    modifiers,
                    pos,
                    ..
                } => (*button, *modifiers, Some(*pos)),
                egui::Event::PointerButtonReleased { button, modifiers } => {
                    (*button, *modifiers, None)
                }
                _ => continue,
            };
            let Some((adjudicated, click)) = releases.next() else {
                return input.modifiers;
            };
            if released != adjudicated {
                return input.modifiers;
            }
            if released == button
                && click.is_some()
                && position.is_some_and(|pos| release_rect.contains(pos))
            {
                clicked = Some(modifiers);
            }
        }
        if releases.next().is_some() {
            return input.modifiers;
        }
        clicked.unwrap_or(input.modifiers)
    })
}

/// Popup dismissal accepts the last press of any button in this pass.
pub(crate) fn any_button_press_origin(input: &egui::InputState) -> Option<egui::Pos2> {
    input
        .pointer
        .button_events()
        .rev()
        .find_map(|event| match event {
            egui::PointerButtonEvent::Pressed { pos, .. } => Some(pos),
            _ => None,
        })
        .or_else(|| input.pointer.press_origin())
}

#[cfg(test)]
mod pointer_press_tests;

/// Shared transparency checker, owned by the egui Context and reused by viewers
/// and the combine preview. The fullscreen App cache holds the same texture.
pub(crate) fn checker_texture(ctx: &egui::Context) -> egui::TextureHandle {
    let key = egui::Id::unique("transparent-background-checker");
    if let Some(texture) = ctx.data(|data| data.get_temp::<egui::TextureHandle>(key)) {
        return texture;
    }
    // 16×16 の 2 値グレー。タイルは 8×8 の 2 色。
    // Photoshop / GIMP 標準に近い中間グレーで、目に邪魔にならない配色。
    let mut rgba = Vec::with_capacity(16 * 16 * 4);
    for y in 0..16 {
        for x in 0..16 {
            let cell = ((x / 8) + (y / 8)) % 2;
            let v: u8 = if cell == 0 { 224 } else { 176 };
            rgba.extend_from_slice(&[v, v, v, 255]);
        }
    }
    let ci = egui::ColorImage::from_rgba_unmultiplied([16, 16], &rgba);
    let options = egui::TextureOptions {
        magnification: egui::TextureFilter::Nearest,
        minification: egui::TextureFilter::Nearest,
        wrap_mode: egui::TextureWrapMode::Repeat,
        mipmap_mode: None,
    };
    let tex = ctx.load_texture("fs_transparent_checker", ci, options);
    ctx.data_mut(|data| data.insert_temp(key, tex.clone()));
    tex
}

pub(crate) const CHECKER_TILE_PX: f32 = 16.0;

pub(crate) fn checker_quad_uvs(local_size: egui::Vec2) -> [egui::Pos2; 4] {
    let uv_max = egui::pos2(
        local_size.x / CHECKER_TILE_PX,
        local_size.y / CHECKER_TILE_PX,
    );
    [
        egui::pos2(0.0, 0.0),
        egui::pos2(uv_max.x, 0.0),
        uv_max,
        egui::pos2(0.0, uv_max.y),
    ]
}

/// Own immutable snapshot assets until their Context is dropped. kittest 0.37
/// handles texture frees before capture, so draw-local handles cannot own them.
/// Content and sampling are part of the key: fixture names alone can repeat.
/// This is only for the snapshot fixture entry points, not product image loading.
pub(crate) fn load_snapshot_texture(
    ctx: &egui::Context,
    name: impl Into<String>,
    image: egui::ColorImage,
    options: egui::TextureOptions,
) -> egui::TextureHandle {
    let name = name.into();
    let key = egui::Id::unique((
        "snapshot-texture-asset",
        &name,
        image.resolution(),
        image.pixels(),
        options,
    ));
    if let Some(texture) = ctx.data(|data| data.get_temp::<egui::TextureHandle>(key)) {
        return texture;
    }
    let texture = ctx.load_texture(name, image, options);
    ctx.data_mut(|data| data.insert_temp(key, texture.clone()));
    texture
}

/// Virtualized grids own the complete row slot (tile plus their explicit gap).
/// egui's show_rows otherwise adds Ui item_spacing a second time.
pub(crate) fn show_fixed_slot_rows<R>(
    ui: &mut egui::Ui,
    scroll: egui::ScrollArea,
    slot_height: f32,
    rows: usize,
    draw: impl FnOnce(&mut egui::Ui, std::ops::Range<usize>) -> R,
) -> egui::scroll_area::ScrollAreaOutput<R> {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        scroll.show_rows(ui, slot_height, rows, draw)
    })
    .inner
}

#[cfg(test)]
mod calculated_grid_height_tests {
    use super::*;
    use crate::test_ui::scroll_layout::{HeightExpectation, ScrollLayout};

    #[test]
    fn calculated_reorder_grid_slots_fit_and_scroll_to_last_row() {
        for height in [440.0, 140.0] {
            let ctx = egui::Context::default();
            crate::os_theme::apply_resolved(&ctx, crate::os_theme::ResolvedTheme::Light);
            let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, height));
            let draw = |events| {
                let mut measured = None;
                let _ = ctx
                    .run_pass(
                        egui::RawInput {
                            screen_rect: Some(viewport),
                            events,
                            ..Default::default()
                        },
                        |ctx| {
                            ctx.root_ui(|root_ui| {
                                egui::CentralPanel::default().frame(egui::Frame::NONE).show(
                                    root_ui,
                                    |ui| {
                                        // Both reorder dialogs use 78pt tiles, 8pt explicit Grid gaps,
                                        // and calculate a complete 86pt slot for scrolling and End.
                                        ui.spacing_mut().item_spacing.y = 13.0; // unrelated ambient style
                                        let output = show_fixed_slot_rows(
                                            ui,
                                            egui::ScrollArea::vertical()
                                                .scroll_source(egui::scroll_area::ScrollSource {
                                                    drag: egui::scroll_area::DragScroll::Always,
                                                    ..Default::default()
                                                })
                                                .max_height(430.0)
                                                .auto_shrink([false, false]),
                                            86.0,
                                            5,
                                            |ui, rows| {
                                                egui::Grid::new("reorder")
                                                    .num_columns(2)
                                                    .spacing(egui::vec2(8.0, 8.0))
                                                    .show(ui, |ui| {
                                                        for _ in rows {
                                                            for _ in 0..2 {
                                                                ui.allocate_exact_size(
                                                                    egui::vec2(58.0, 78.0),
                                                                    egui::Sense::click(),
                                                                );
                                                            }
                                                            ui.end_row();
                                                        }
                                                    });
                                            },
                                        );
                                        measured = Some(ScrollLayout::from_output(&output));
                                    },
                                )
                            });
                        },
                    )
                    .drop_without_applying_deltas();
                measured.unwrap()
            };
            let mut before = draw(vec![]);
            for _ in 0..3 {
                before = draw(vec![]);
            }
            assert_eq!(
                before.content.y, 430.0,
                "virtual slots and keyboard content height agree"
            );
            before.assert_height(
                if height > 400.0 {
                    HeightExpectation::Fits
                } else {
                    HeightExpectation::Scrolls
                },
                viewport,
                ctx.pixels_per_point(),
            );
            if height < 400.0 {
                let mut after = before;
                for frame in 0..40 {
                    after = draw(if frame == 0 {
                        vec![
                            egui::Event::PointerMoved(before.inner.center()),
                            egui::Event::MouseWheel {
                                unit: egui::MouseWheelUnit::Point,
                                delta: egui::vec2(0.0, -4000.0),
                                modifiers: egui::Modifiers::NONE,
                                phase: egui::TouchPhase::Move,
                                source: egui::MouseWheelSource::Unknown,
                            },
                        ]
                    } else {
                        vec![]
                    });
                }
                after.assert_scrolled_to_end(before, ctx.pixels_per_point());
            }
            assert_eq!(
                ctx.global_style().spacing.item_spacing.y,
                crate::os_theme::LEGACY_ITEM_SPACING.y,
                "local row-slot style must not leak"
            );
        }
    }
}

/// Partition a modal input shield around the exact controls drawn in this frame.
/// No persistent hit-area state; both renderers pass their HUD drawing rectangles.
pub(crate) fn modal_shield_rects(full: egui::Rect, allowed: &[egui::Rect]) -> Vec<egui::Rect> {
    let mut parts = vec![full];
    for hole in allowed {
        parts = parts
            .into_iter()
            .flat_map(|part| {
                let cut = part.intersect(*hole);
                if !cut.is_positive() {
                    return vec![part];
                }
                [
                    egui::Rect::from_min_max(part.min, egui::pos2(part.right(), cut.top())),
                    egui::Rect::from_min_max(egui::pos2(part.left(), cut.bottom()), part.max),
                    egui::Rect::from_min_max(egui::pos2(part.left(), cut.top()), cut.left_bottom()),
                    egui::Rect::from_min_max(
                        cut.right_top(),
                        egui::pos2(part.right(), cut.bottom()),
                    ),
                ]
                .into_iter()
                .filter(egui::Rect::is_positive)
                .collect()
            })
            .collect();
    }
    parts
}

/// The actual drawing destination, never a saved preference or requested placement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewerChromeSurface {
    MainEmbedded,
    Fullscreen,
    Detached {
        window_id: u64,
        borderless_applied: bool,
    },
}

impl ViewerChromeSurface {
    pub fn is_f11_fullscreen(self) -> bool {
        matches!(
            self,
            Self::Fullscreen
                | Self::Detached {
                    borderless_applied: true,
                    ..
                }
        )
    }
}

/// A read-only projection: the source locks remain owned by settings/the viewer context.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResolvedViewerChrome {
    pub top_locked: bool,
    pub bottom_lock: crate::settings::BottomBarLock,
    pub info_locked: bool,
    pub navigator_fixed: bool,
}

impl ResolvedViewerChrome {
    pub fn resolve(
        surface: ViewerChromeSurface,
        targets: crate::settings::FullscreenChromeSuppression,
        top_locked: bool,
        bottom_lock: crate::settings::BottomBarLock,
        info_locked: bool,
        navigator_fixed: bool,
    ) -> Self {
        let fullscreen = surface.is_f11_fullscreen();
        Self {
            top_locked: top_locked && !(fullscreen && targets.top),
            bottom_lock: if fullscreen && targets.bottom {
                crate::settings::BottomBarLock::None
            } else {
                bottom_lock
            },
            info_locked: info_locked && !(fullscreen && targets.info),
            navigator_fixed: navigator_fixed && !(fullscreen && targets.navigator),
        }
    }
}

/// The glyph and action still describe the saved lock; only the explanation is contextual.
pub fn chrome_lock_hint(hint: &str, suppressed: bool) -> String {
    if suppressed {
        format!("{hint}\n全画面中は固定設定を保持して自動表示にします")
    } else {
        hint.to_owned()
    }
}

pub const FULLSCREEN_CHROME_SUPPRESSION_SETTING_LABEL: &str =
    "全画面中は固定表示を一時的に自動表示にする";

pub fn draw_fullscreen_chrome_suppression_setting(
    ui: &mut egui::Ui,
    targets: &mut crate::settings::FullscreenChromeSuppression,
) {
    ui.label(FULLSCREEN_CHROME_SUPPRESSION_SETTING_LABEL);
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut targets.top, "上部バー");
        ui.checkbox(&mut targets.bottom, "下部バーとストリップ");
        ui.checkbox(&mut targets.info, "左右のパネル");
        ui.checkbox(&mut targets.navigator, "ナビゲータ");
    });
    ui.label(egui::RichText::new("固定設定は保持します。バーやパネルは通常の端操作で呼び出せます。ナビゲータは保持キーで表示します。").weak());
}

#[cfg(test)]
mod chrome_suppression_tests {
    use super::*;
    use crate::settings::{BottomBarLock, FullscreenChromeSuppression, Settings};

    #[test]
    fn chrome_suppression_resolves_every_target_without_mutating_raw_locks() {
        let surfaces = [
            ViewerChromeSurface::MainEmbedded,
            ViewerChromeSurface::Fullscreen,
            ViewerChromeSurface::Detached {
                window_id: 7,
                borderless_applied: false,
            },
            ViewerChromeSurface::Detached {
                window_id: 7,
                borderless_applied: true,
            },
        ];
        for mask in 0..16 {
            let targets = FullscreenChromeSuppression {
                top: mask & 1 != 0,
                bottom: mask & 2 != 0,
                info: mask & 4 != 0,
                navigator: mask & 8 != 0,
            };
            for surface in surfaces {
                for raw in [false, true] {
                    for bottom in [
                        BottomBarLock::None,
                        BottomBarLock::BarOnly,
                        BottomBarLock::BarAndStrip,
                    ] {
                        let resolved =
                            ResolvedViewerChrome::resolve(surface, targets, raw, bottom, raw, raw);
                        let fullscreen = surface.is_f11_fullscreen();
                        assert_eq!(resolved.top_locked, raw && !(fullscreen && targets.top));
                        assert_eq!(
                            resolved.bottom_lock,
                            if fullscreen && targets.bottom {
                                BottomBarLock::None
                            } else {
                                bottom
                            }
                        );
                        assert_eq!(resolved.info_locked, raw && !(fullscreen && targets.info));
                        assert_eq!(
                            resolved.navigator_fixed,
                            raw && !(fullscreen && targets.navigator)
                        );
                        assert_eq!(
                            ResolvedViewerChrome::resolve(
                                ViewerChromeSurface::MainEmbedded,
                                targets,
                                raw,
                                bottom,
                                raw,
                                raw
                            ),
                            ResolvedViewerChrome {
                                top_locked: raw,
                                bottom_lock: bottom,
                                info_locked: raw,
                                navigator_fixed: raw
                            }
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn chrome_suppression_legacy_settings_and_roundtrip_preserve_saved_values() {
        let mut settings: Settings = serde_json::from_str(r#"{"fullscreen_top_bar_locked":true,"fullscreen_seek_bar_locked":true,"still_seek_strip_locked":true,"video_top_bar_locked":true,"video_seek_bar_locked":true,"video_seek_strip_locked":true}"#).unwrap();
        assert_eq!(
            settings.fullscreen_chrome_suppression,
            FullscreenChromeSuppression::default()
        );
        settings.fullscreen_chrome_suppression = FullscreenChromeSuppression {
            top: true,
            bottom: true,
            info: true,
            navigator: true,
        };
        let restored: Settings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        assert_eq!(
            restored.fullscreen_chrome_suppression,
            settings.fullscreen_chrome_suppression
        );
        assert!(restored.fullscreen_top_bar_locked && restored.video_top_bar_locked);
        assert_eq!(restored.still_bottom_lock(), BottomBarLock::BarAndStrip);
        assert_eq!(restored.video_bottom_lock(), BottomBarLock::BarAndStrip);
    }

    #[test]
    fn chrome_suppression_retains_explicit_open_on_target_change_and_closes_without_unlocking() {
        let mut panel = FullscreenInfoPanelState {
            locked: true,
            open: MetadataPanelOpenState::ByPointer,
            hover_active: false,
            left_locked: false,
        };
        panel.on_display_target_changed();
        assert_eq!(panel.open, MetadataPanelOpenState::ByPointer);
        let transient = FullscreenInfoPanelState {
            locked: false,
            ..panel
        };
        assert!(transient.visible(crate::settings::FsSidePanelMode::ClickToShow, false));
        panel.open = MetadataPanelOpenState::Closed;
        assert!(panel.locked);
        assert!(
            !FullscreenInfoPanelState {
                locked: false,
                ..panel
            }
            .visible(crate::settings::FsSidePanelMode::ClickToShow, false)
        );
    }
}

/// お気に入り編集と環境設定で共有する起動時の索引確認設定。
pub const OFFLINE_CHANGE_SCAN_SETTING_LABEL: &str =
    "起動時に、mIV を終了していた間の変更を確認しない";

pub fn draw_offline_change_scan_setting(ui: &mut egui::Ui, skip: &mut bool) -> egui::Response {
    let response = ui.checkbox(skip, OFFLINE_CHANGE_SCAN_SETTING_LABEL);
    ui.label(egui::RichText::new(
        "常駐して使っている場合に起動を速くします。終了中に追加・削除・移動したファイルは、検索結果に反映されないことがあります。その場合は [今すぐ確認] を押してください。"
    ).weak().size(11.0));
    response.on_hover_text("変更は次回起動から有効です。初めて索引を作る場合は確認を行います。")
}

/// 全索引の手動確認。呼出元が非同期の要求を提出する。
pub fn draw_index_full_check_button(ui: &mut egui::Ui) -> egui::Response {
    ui.button("今すぐ確認")
        .on_hover_text("索引を有効にしたお気に入りを確認し、終了中の変更も検索結果に反映します。")
}

/// エラー表示の標準テキスト色。
#[allow(dead_code)]
pub(crate) const ERROR_TEXT_COLOR: eframe::egui::Color32 =
    eframe::egui::Color32::from_rgb(220, 60, 60);
/// エラー表示の標準フォントサイズ。
#[allow(dead_code)]
pub(crate) const ERROR_TEXT_SIZE: f32 = 13.0;
const BRUSH_WHEEL_POINT_PER_NOTCH: f32 = 40.0;

/// フルスクリーン左右パネルで共有するタブの外観。
///
/// 各パネルは配置だけを決め、選択色・hover 色・文字組みはここへ集約する。
pub(crate) fn draw_panel_tab_button(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    id: impl std::hash::Hash + std::fmt::Debug,
    label: &str,
    selected: bool,
) -> egui::Response {
    let response = ui.interact(rect, egui::Id::unique(id), egui::Sense::click());
    let background = if selected {
        egui::Color32::from_rgba_unmultiplied(80, 140, 220, 220)
    } else if response.hovered() {
        egui::Color32::from_rgba_unmultiplied(95, 95, 95, 210)
    } else {
        egui::Color32::from_rgba_unmultiplied(55, 55, 55, 180)
    };
    ui.painter().rect_filled(rect, 5.0, background);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(13.0),
        egui::Color32::WHITE,
    );
    response
}

/// Raw event conversion shared by aggregate and sequential brush input owners.
pub(crate) fn shift_wheel_event_notches(event: &egui::Event) -> Option<f32> {
    let egui::Event::MouseWheel {
        unit,
        delta,
        modifiers,
        phase,
        ..
    } = event
    else {
        return None;
    };
    if *modifiers != egui::Modifiers::SHIFT || *phase != egui::TouchPhase::Move {
        return None;
    }
    // Shift による egui の水平スクロール化は raw_scroll_delta へ反映される。
    // 元イベントは通常 y のままだが、OS が既に水平化する場合もあるため大きい軸を使う。
    let delta = if delta.y.abs() >= delta.x.abs() {
        delta.y
    } else {
        delta.x
    };
    Some(match unit {
        egui::MouseWheelUnit::Line => delta,
        egui::MouseWheelUnit::Point => delta / BRUSH_WHEEL_POINT_PER_NOTCH,
        egui::MouseWheelUnit::Page => delta.signum(),
    })
}

fn shift_wheel_notches(events: &[egui::Event]) -> f32 {
    events.iter().filter_map(shift_wheel_event_notches).sum()
}

/// 編集キャンバス上の Shift+ホイールを筆半径へ適用し、適用したときだけ wheel を消費する。
///
/// `radius=None` は筆半径を持たないツール、`cursor_on_canvas=false` はパネル上などを表す。
/// どちらの場合も input state には一切触らず、従来の wheel 経路へ残す。
pub(crate) fn apply_brush_radius_wheel(
    ctx: &egui::Context,
    radius: Option<&mut f32>,
    min: f32,
    max: f32,
    cursor_on_canvas: bool,
) -> Option<f32> {
    if !cursor_on_canvas {
        return None;
    }
    let radius = radius?;
    let notches = ctx.input(|input| shift_wheel_notches(&input.events));
    if notches.abs() <= f32::EPSILON {
        return None;
    }

    *radius = crate::manual_mask_tools::brush_radius_after_wheel(*radius, notches, min, max);
    let applied = *radius;
    crate::wheel_input::consume_remaining_wheel_inputs(ctx, |wheel| {
        wheel.modifiers == egui::Modifiers::SHIFT && wheel.phase == egui::TouchPhase::Move
    });
    Some(applied)
}

/// 3 系統のバケツで共有する基準選択。色差の値は無効化しても保持する。
/// 戻り値は基準選択ボタンの行を確保した矩形。
pub(crate) fn draw_bucket_source_controls(
    ui: &mut egui::Ui,
    source: &mut crate::mask_db::BucketSource,
    tolerance: &mut f32,
) -> egui::Rect {
    draw_bucket_source_controls_impl(ui, source, tolerance)
}

/// 補正パネルからの互換入口。バケツの全画面で同じ固定 id の数値入力を使う。
pub(crate) fn draw_panel_bucket_source_controls(
    ui: &mut egui::Ui,
    source: &mut crate::mask_db::BucketSource,
    tolerance: &mut f32,
) -> egui::Rect {
    draw_bucket_source_controls_impl(ui, source, tolerance)
}

fn draw_bucket_source_controls_impl(
    ui: &mut egui::Ui,
    source: &mut crate::mask_db::BucketSource,
    tolerance: &mut f32,
) -> egui::Rect {
    use crate::mask_db::BucketSource;

    ui.label("範囲の基準");
    let source_controls_rect = draw_panel_choice_row(
        ui,
        &[
            (
                BucketSource::ImageColor,
                "画像の色",
                Some("クリックした点に近い色を塗ります。"),
            ),
            (
                BucketSource::DrawnMask,
                "描いたマスク",
                Some(
                    "描いたマスクを境に塗ります。消去では塗った部分を基準にします。図形自体は変わりません。",
                ),
            ),
        ],
        source,
    );
    ui.add_enabled(
        *source == BucketSource::ImageColor,
        PanelSlider::new(tolerance, 0.0..=255.0)
            .text("色差の許容値")
            .step_by(1.0),
    );
    source_controls_rect
}

pub(crate) fn bucket_seed_already_value_message() -> &'static str {
    "この場所は既に同じ状態です。塗るときはマスクのない場所、消すときはマスクの上をクリックしてください。"
}

/// 範囲選択と補助スライダー。px は 0.1 刻み・小数 1 桁、割合は整数表示。
/// 戻り値は 5 択ボタン 2 行を確保した矩形。
pub(crate) fn draw_bucket_region_controls(
    ui: &mut egui::Ui,
    region: &mut crate::mask_db::BucketRegion,
    leak_stop: &mut f32,
    outset: &mut f32,
    gap_tolerance: &mut f32,
) -> egui::Rect {
    draw_bucket_region_controls_impl(ui, region, leak_stop, outset, gap_tolerance)
}

pub(crate) fn draw_panel_bucket_region_controls(
    ui: &mut egui::Ui,
    region: &mut crate::mask_db::BucketRegion,
    leak_stop: &mut f32,
    outset: &mut f32,
    gap_tolerance: &mut f32,
) -> egui::Rect {
    draw_bucket_region_controls_impl(ui, region, leak_stop, outset, gap_tolerance)
}

fn draw_bucket_region_controls_impl(
    ui: &mut egui::Ui,
    region: &mut crate::mask_db::BucketRegion,
    leak_stop: &mut f32,
    outset: &mut f32,
    gap_tolerance: &mut f32,
) -> egui::Rect {
    use crate::mask_db::BucketRegion;

    ui.label("塗る範囲");
    let first_row = draw_panel_choice_row(
        ui,
        &[
            (BucketRegion::Whole, "全体", None),
            (BucketRegion::Connected, "隣接のみ", None),
        ],
        region,
    );
    let second_row = draw_panel_choice_row(
        ui,
        &[
            (BucketRegion::Rect, "長方形", None),
            (BucketRegion::Ellipse, "楕円", None),
            (BucketRegion::Circle, "円", None),
        ],
        region,
    );
    let region_controls_rect = first_row.union(second_row);
    if region.uses_leak_stop() {
        let response = ui.add(
            PanelSlider::new(leak_stop, 0.0..=16.0)
                .text("漏れ止め")
                .step_by(0.1)
                .fixed_decimals(1),
        );
        response.on_hover_text("細い線や小さな隙間から塗りが漏れるのを防ぎます。0 で無効。");
    }
    let response = ui.add(
        PanelSlider::new(outset, 0.0..=8.0)
            .text("はみ出し")
            .step_by(0.1)
            .fixed_decimals(1),
    );
    response.on_hover_text(
        "塗った範囲を外側へ広げます。縁のにじみを含めたいときに上げてください。図形では図形を広げます。",
    );
    if region.is_shape() {
        let response = ui.add(
            PanelSlider::new(gap_tolerance, 0.0..=50.0)
                .text("隙間の許容")
                .step_by(1.0)
                .fixed_decimals(0)
                .suffix("%"),
        );
        response.on_hover_text(
            "図形の中に混ざってよい隙間の割合です。小さな穴は埋め、大きな隙間は埋めません。0 で穴埋めなし。",
        );
    }
    region_controls_rect
}

/// ツール固有設定の前に、パレット見出しと同じスタイルで区切りと見出しを描く。
///
/// `tool_name=None` は設定を持たないツールを表し、空の区切りや見出しを作らない。
/// 戻り値は幅制約の回帰テストで使う見出し行の矩形。
pub(crate) fn draw_tool_settings_heading(
    ui: &mut egui::Ui,
    tool_name: Option<&str>,
    color: egui::Color32,
) -> Option<egui::Rect> {
    let tool_name = tool_name?;
    ui.separator();
    Some(
        ui.add(
            egui::Label::new(egui::RichText::new(format!("{tool_name}の設定:")).color(color))
                .wrap(),
        )
        .rect,
    )
}

/// 表示幅いっぱいの均等幅トグル行。未選択にも背景を描き、最小高24pt・横間隔4ptで揃える。
pub(crate) fn draw_panel_choice_row<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    choices: &[(T, &str, Option<&str>)],
    selected: &mut T,
) -> egui::Rect {
    const BUTTON_HEIGHT: f32 = 24.0;
    const BUTTON_GAP: f32 = 4.0;
    // ScrollArea の content Ui は、先行 widget により max_rect が表示幅を超えうる。
    // clip の表示幅を上限とした均等幅の行で描く。
    let visible_width = (ui.clip_rect().right() - ui.cursor().left()).max(0.0);
    let row_width = ui.available_width().min(visible_width).max(1.0);
    let gap_total = BUTTON_GAP * choices.len().saturating_sub(1) as f32;
    let button_width = ((row_width - gap_total) / choices.len().max(1) as f32).max(1.0);
    ui.allocate_ui_with_layout(
        egui::vec2(row_width, BUTTON_HEIGHT),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = BUTTON_GAP;
            for &(value, label, tooltip) in choices {
                let response = crate::ui_fullscreen::draw_icons::panel_toggle_button(
                    ui,
                    label,
                    *selected == value,
                    Some(egui::vec2(button_width, BUTTON_HEIGHT)),
                    None,
                );
                response.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::accesskit::Role::Button,
                        ui.is_enabled(),
                        *selected == value,
                        label,
                    )
                });
                if response.clicked() {
                    *selected = value;
                }
                if let Some(tooltip) = tooltip {
                    response.on_hover_text(tooltip);
                }
            }
        },
    )
    .response
    .rect
}

pub(crate) fn bucket_shape_fit_failed_message(
    region: crate::mask_db::BucketRegion,
    source: crate::mask_db::BucketSource,
) -> Option<&'static str> {
    use crate::mask_db::BucketRegion;

    if source == crate::mask_db::BucketSource::DrawnMask {
        return match region {
            BucketRegion::Rect => Some(
                "長方形として当てはまりませんでした。選択範囲を点滅表示しました。漏れ止めを見直してください。",
            ),
            BucketRegion::Ellipse => Some(
                "楕円として当てはまりませんでした。選択範囲を点滅表示しました。漏れ止めを見直してください。",
            ),
            BucketRegion::Circle => Some(
                "円として当てはまりませんでした。選択範囲を点滅表示しました。漏れ止めを見直してください。",
            ),
            BucketRegion::Whole | BucketRegion::Connected => None,
        };
    }
    match region {
        BucketRegion::Rect => Some(
            "長方形として当てはまりませんでした。選択範囲を点滅表示しました。漏れ止めを上げるか、色差の許容値を下げてください。",
        ),
        BucketRegion::Ellipse => Some(
            "楕円として当てはまりませんでした。選択範囲を点滅表示しました。漏れ止めを上げるか、色差の許容値を下げてください。",
        ),
        BucketRegion::Circle => Some(
            "円として当てはまりませんでした。選択範囲を点滅表示しました。漏れ止めを上げるか、色差の許容値を下げてください。",
        ),
        BucketRegion::Whole | BucketRegion::Connected => None,
    }
}

pub(crate) fn processing_size_outside_note(bound: &str) -> String {
    processing_size_outside_note_for("画像", bound)
}

pub(crate) fn processing_size_outside_note_for(subject: &str, bound: &str) -> String {
    format!("（この{subject}は処理対象サイズ {bound}の範囲外なので実行されません）")
}

pub(crate) fn processing_size_disabled_toast_line(
    process: &str,
    width: u32,
    height: u32,
    bound: &str,
) -> String {
    format!("(解像度が高いため{process}処理無効: {width}×{height} は上限 {bound}の範囲外)")
}

/// 進捗バーのラベル色（グリッド/フルスクリーン共通）。
///
/// `#[allow(dead_code)]` は lib クレート側で使用者が見えないため。実体は
/// バイナリクレート側の `ui_main` / `ui_fullscreen` から参照される。
#[allow(dead_code)]
pub(crate) const PROGRESS_LABEL_COLOR: eframe::egui::Color32 =
    eframe::egui::Color32::from_rgb(235, 240, 250);

/// 端ホバーで左右パネル (補正 / メタデータ / 音楽ブックマーク・情報 / 動画ジャンプ・情報) を
/// 「開く」トリガ帯の幅 (px)。**ビュー幅の 5%** に統一する。補正パネル (左) が元々「左端 5%」で
/// 発火していたので、機能ごとにバラバラだった当たり判定を全てこれに揃える (実機 FB 2026-07)。
/// パネル幅ぶん (292〜430px) の広い当たり判定にすると、画像の右クリックページ送りや音楽の
/// 全幅波形 seek を恒常的に食う。固定 40px はウィンドウモードで細すぎるという実機 FB もあり、
/// 幅比例 (5%) にすると小窓でも当てやすさが保たれる。lib (動画 native presenter) と bin
/// (静止画/音楽 fullscreen) の両方から参照するため、共有の `ui_helpers` に置く。
pub(crate) fn panel_edge_trigger_px(view_width: f32) -> f32 {
    view_width.max(0.0) * 0.05
}

/// クリック表示モードで呼び出しバーを出す画面最端の当たり幅。
///
/// 通常ホバーの 5% 帯より十分狭くし、画像上のクリック操作を奪わない。
#[allow(dead_code)]
pub(crate) const PANEL_CALLOUT_HIT_PX: f32 = 24.0;

/// ClickToShow の呼び出しバーはパネル (`Foreground`) より常に手前に固定する。
///
/// 同じ Order の Area はクリックで前面へ移動するため、パネルと同じ Foreground にすると
/// パネル操作後に呼び出しバーが背面へ回る。Tooltip order を専用の上位レイヤとして使う。
#[allow(dead_code)]
pub(crate) const PANEL_CALLOUT_ORDER: egui::Order = egui::Order::Tooltip;

/// フルスクリーン左右パネル表示モードキーを処理する唯一の入力面。
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FsSidePanelKeyOwner {
    Egui,
    NativeVideo,
}

/// 静止画 / 音楽 / 動画→音声モードは egui、通常動画だけ native presenter が所有する。
/// hidden presenter からイベントが届く過渡状態でも両経路が同じ押下を処理しないための正本。
#[allow(dead_code)]
pub(crate) fn fs_side_panel_key_owner(
    current_item_is_video: bool,
    music_view_active: bool,
) -> FsSidePanelKeyOwner {
    if current_item_is_video && !music_view_active {
        FsSidePanelKeyOwner::NativeVideo
    } else {
        FsSidePanelKeyOwner::Egui
    }
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PanelEdge {
    Left,
    Right,
    Top,
}

/// 呼び出しバーの最端帯にポインタが入っているか。
#[allow(dead_code)]
pub(crate) fn callout_hit(edge_rect: egui::Rect, pointer: Option<egui::Pos2>) -> bool {
    pointer.is_some_and(|pos| edge_rect.contains(pos))
}

/// 端ホバーが静止画の左補正パネルを召喚するか。
///
/// Hover でも辺ごとに責務を分離し、左端だけが補正パネルを開く。
#[allow(dead_code)]
pub(crate) fn edge_summons_adjustment(
    mode: crate::settings::FsSidePanelMode,
    edge: PanelEdge,
) -> bool {
    mode.normalized() == crate::settings::FsSidePanelMode::Hover && edge == PanelEdge::Left
}

/// 静止画の左右パネルの明示 open を生成した入力 owner。
///
/// 既存 pointer 経路は、左補正パネルでは Hover の一時表示または ClickToShow、
/// 右情報パネルでは ClickToShow の明示 open として扱う。touch 経路だけは Hover
/// でも永続表示できる。補正パネルと情報パネルの双方で、複数の bool へ owner を
/// 分散させないため、この値を全 surface の resolver と lifecycle reset の正本にする。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum MetadataPanelOpenState {
    #[default]
    Closed,
    ByPointer,
    ByTouchHandle,
}

impl MetadataPanelOpenState {
    pub(crate) fn is_open(self) -> bool {
        self != Self::Closed
    }
}

/// 右情報パネルの表示状態。**viewer context ごとの一時状態**で、正本は
/// `ViewerContextBundle`、`App` 側はマウント中 context の投影である。
///
/// 明示 open (`open`)・ロック (`locked`)・ホバー latch (`hover_active`) を 1 つの型に
/// まとめるのは、「いまこのウィンドウでパネルが出ているか」という**1 つの問いの答えを
/// 出す場所を 1 か所にする**ため。裸の bool を並べると、ロックしているのに閉じている、
/// のような矛盾した組を作れてしまう (backlog §1.158)。
///
/// App-global にしてはならない。`with_viewer_context` は bundle のフィールドだけを
/// 差し替えて別ウィンドウの入力・描画を走らせるので、global に置くと**別ウィンドウの
/// 操作で他方のパネルが開閉する** (Codex の 2026-09-02 レビューで確認済み)。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FullscreenInfoPanelState {
    /// 明示 open を生成した入力 owner。**現在ファイルだけの transient 状態。**
    pub(crate) open: MetadataPanelOpenState,
    /// 鍵ボタンによる固定。ON では画像へ重ねず、右に領域を確保する。
    pub(crate) locked: bool,
    /// 左の欄の固定。窓ごとに所有し、表示対象の変更では解除しない。
    pub(crate) left_locked: bool,
    /// 右端ホバーで開いた状態の latch。カーソルがパネル内にいる間だけ維持する。
    pub(crate) hover_active: bool,
}

/// Resolved for the current surface; raw open/lock values are never rewritten.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum LeftPanelPresentation {
    #[default]
    Hidden,
    Transient,
    Locked,
}

pub(crate) fn resolve_left_panel_presentation(
    eligible: bool,
    locked: bool,
    suppressed: bool,
    width_allowed: bool,
    transient_visible: bool,
) -> LeftPanelPresentation {
    if !eligible {
        LeftPanelPresentation::Hidden
    } else if locked && !suppressed && width_allowed {
        LeftPanelPresentation::Locked
    } else if transient_visible {
        LeftPanelPresentation::Transient
    } else {
        LeftPanelPresentation::Hidden
    }
}

/// The right reservation is resolved first from the original viewport width.
/// A narrow viewport suspends only the left reservation, retaining the raw lock.
pub(crate) fn left_panel_reserved_width(
    full_width: f32,
    left_width: f32,
    right_reserved: f32,
) -> f32 {
    if full_width - right_reserved - left_width >= 300.0 {
        left_width
    } else {
        0.0
    }
}

/// Shared point widths for the native video panels.
pub(crate) const VIDEO_LEFT_PANEL_WIDTH: f32 = 320.0;
pub(crate) const VIDEO_RIGHT_PANEL_WIDTH: f32 = 430.0;

pub(crate) fn side_panel_reserve(
    full_width: f32,
    left_width: f32,
    right_width: f32,
    locked: [bool; 2],
) -> SidePanelReserve {
    let right = if locked[1] {
        right_width.min(full_width.max(0.0) * 0.5)
    } else {
        0.0
    };
    SidePanelReserve {
        left: if locked[0] {
            left_panel_reserved_width(full_width, left_width, right)
        } else {
            0.0
        },
        right,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct SidePanelReserve {
    pub(crate) left: f32,
    pub(crate) right: f32,
}

impl SidePanelReserve {
    pub(crate) fn media_rect(self, full: egui::Rect) -> egui::Rect {
        egui::Rect::from_min_max(
            egui::pos2(full.left() + self.left, full.top()),
            egui::pos2(
                (full.right() - self.right).max(full.left() + self.left),
                full.bottom(),
            ),
        )
    }
}

#[cfg(test)]
mod left_panel_lock_tests {
    use super::*;

    #[test]
    fn left_panel_lock_presentation_prioritizes_eligibility_and_effective_lock() {
        for eligible in [false, true] {
            for locked in [false, true] {
                for suppressed in [false, true] {
                    for width_allowed in [false, true] {
                        for open in [false, true] {
                            let actual = resolve_left_panel_presentation(
                                eligible,
                                locked,
                                suppressed,
                                width_allowed,
                                open,
                            );
                            let expected =
                                match (eligible, locked && !suppressed && width_allowed, open) {
                                    (false, _, _) => LeftPanelPresentation::Hidden,
                                    (true, true, _) => LeftPanelPresentation::Locked,
                                    (true, false, true) => LeftPanelPresentation::Transient,
                                    _ => LeftPanelPresentation::Hidden,
                                };
                            assert_eq!(actual, expected);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn left_panel_lock_width_boundary_preserves_right_for_every_surface_width() {
        for (left, right) in [(292.0, 380.0), (292.0, 430.0), (320.0, 430.0)] {
            for remaining in [299.0, 299.5, 300.0, 300.5, 301.0] {
                let width = left + right + remaining;
                let expected = if remaining >= 300.0 { left } else { 0.0 };
                assert_eq!(left_panel_reserved_width(width, left, right), expected);
                assert_eq!(
                    left_panel_reserved_width(left + remaining, left, 0.0),
                    expected
                );
            }
        }
        assert_eq!(left_panel_reserved_width(640.0, 292.0, 320.0), 0.0);
        assert_eq!(left_panel_reserved_width(640.0, 292.0, 0.0), 292.0);
    }

    #[test]
    fn left_panel_lock_reservation_keeps_translated_origin_and_right_only_geometry() {
        let full = egui::Rect::from_min_size(egui::pos2(17.25, 31.5), egui::vec2(1100.5, 800.0));
        let both = SidePanelReserve {
            left: 292.0,
            right: 380.0,
        }
        .media_rect(full);
        assert_eq!(both.left(), full.left() + 292.0);
        assert_eq!(both.right(), full.right() - 380.0);
        assert_eq!(both.top(), full.top());
        assert_eq!(both.bottom(), full.bottom());
        let right = SidePanelReserve {
            left: 0.0,
            right: 380.0,
        }
        .media_rect(full);
        assert_eq!(right.min, full.min);
        assert_eq!(right.right(), full.right() - 380.0);
    }

    #[test]
    fn left_panel_lock_survives_target_change_and_is_cleared_only_on_fullscreen_exit() {
        let mut first = FullscreenInfoPanelState {
            left_locked: true,
            ..Default::default()
        };
        let second = FullscreenInfoPanelState::default();
        first.on_display_target_changed();
        assert!(first.left_locked);
        assert!(!second.left_locked);
        first.on_fullscreen_exit();
        assert_eq!(first, FullscreenInfoPanelState::default());
        assert_eq!(second, FullscreenInfoPanelState::default());
    }

    #[test]
    fn left_panel_lock_f11_suppression_keeps_raw_lock_and_transient_reachability() {
        let raw = FullscreenInfoPanelState {
            left_locked: true,
            ..Default::default()
        };
        for surface in [
            ViewerChromeSurface::MainEmbedded,
            ViewerChromeSurface::Fullscreen,
            ViewerChromeSurface::Detached {
                window_id: 9,
                borderless_applied: false,
            },
            ViewerChromeSurface::Detached {
                window_id: 9,
                borderless_applied: true,
            },
        ] {
            for info in [false, true] {
                let suppressed = surface.is_f11_fullscreen() && info;
                let actual =
                    resolve_left_panel_presentation(true, raw.left_locked, suppressed, true, true);
                assert_eq!(
                    actual,
                    if suppressed {
                        LeftPanelPresentation::Transient
                    } else {
                        LeftPanelPresentation::Locked
                    }
                );
                assert!(raw.left_locked);
            }
        }
    }
}

impl FullscreenInfoPanelState {
    /// 明示 open として扱うか (ホバーとロックを除く)。
    pub(crate) fn explicit_shown(self, mode: crate::settings::FsSidePanelMode) -> bool {
        metadata_panel_explicit_shown(mode, self.open)
    }

    /// パネルを描くか。**この問いの答えはここだけが出す。**
    ///
    /// `tag_picker_open` は編集中のタグ候補が開いている間の維持。呼び出し側が
    /// 「ロックなら描く」を別に書くと、予約領域と描画の可否が割れて空白帯になる。
    pub(crate) fn visible(
        self,
        mode: crate::settings::FsSidePanelMode,
        tag_picker_open: bool,
    ) -> bool {
        self.locked || self.explicit_shown(mode) || tag_picker_open || self.hover_active
    }

    /// 前後のファイル / ページへ移ったとき。**ロック中は維持し、内容だけ更新する。**
    pub(crate) fn on_display_target_changed(&mut self) {
        if !self.locked {
            self.open = MetadataPanelOpenState::Closed;
            self.hover_active = false;
        }
    }

    /// フルスクリーンを本当に出たとき。ロックは次回へ持ち越さない。
    pub(crate) fn on_fullscreen_exit(&mut self) {
        *self = Self::default();
    }
}

/// 現在の mode と owner から、明示 open の右情報パネルを表示するか解決する。
pub(crate) fn metadata_panel_explicit_shown(
    mode: crate::settings::FsSidePanelMode,
    state: MetadataPanelOpenState,
) -> bool {
    match state {
        MetadataPanelOpenState::Closed => false,
        MetadataPanelOpenState::ByPointer => {
            mode.normalized() == crate::settings::FsSidePanelMode::ClickToShow
        }
        MetadataPanelOpenState::ByTouchHandle => true,
    }
}

/// 既存 mouse / native / music pointer 経路の toggle。Hover では必ず no-op。
pub(crate) fn toggle_side_panel_by_pointer(
    mode: crate::settings::FsSidePanelMode,
    state: MetadataPanelOpenState,
) -> MetadataPanelOpenState {
    if mode.normalized() != crate::settings::FsSidePanelMode::ClickToShow {
        return state;
    }
    if state.is_open() {
        MetadataPanelOpenState::Closed
    } else {
        MetadataPanelOpenState::ByPointer
    }
}

pub(crate) fn open_side_panel_by_touch(state: MetadataPanelOpenState) -> MetadataPanelOpenState {
    if state.is_open() {
        state
    } else {
        MetadataPanelOpenState::ByTouchHandle
    }
}

/// 一度開いた左右パネルを「維持」するヒステリシス余白 (px)。トリガと同じく **ビュー幅の 5%**。
/// 描画パネル矩形をこの分だけ広げた範囲から出るまで閉じない。パネル内端をわずかに越えた瞬間に
/// パネルが消えるちらつきを防ぐ。
pub(crate) fn panel_hover_sustain_px(view_width: f32) -> f32 {
    view_width.max(0.0) * 0.05
}
/// 進捗バーの背景色（ポップアップ Frame の fill）。
#[allow(dead_code)]
pub(crate) const PROGRESS_BG_COLOR: eframe::egui::Color32 =
    eframe::egui::Color32::from_rgba_premultiplied(20, 25, 35, 230);
/// 通常の先読み進捗バーの塗色（濃い青）。
#[allow(dead_code)]
pub(crate) const PROGRESS_NORMAL_COLOR: eframe::egui::Color32 =
    eframe::egui::Color32::from_rgb(60, 130, 220);
/// 高画質化 / AI 先読み進捗バーの塗色（薄い青）。
#[allow(dead_code)]
pub(crate) const PROGRESS_UPGRADE_COLOR: eframe::egui::Color32 =
    eframe::egui::Color32::from_rgb(100, 170, 240);

/// tooltip と実際のカーソル形状の境界の間に空ける隙間（論理 px）。
///
/// tooltip はカーソル画像の真下（または上に出る場合はホットスポットの真上）に
/// 置き、その境界からこのぶんだけ離す。下に出るときも上に出るときも同じ値で
/// よいよう、アンカーをカーソルの実寸に合わせる（[`cursor_anchor_rect`]）。
#[allow(dead_code)]
const TOOLTIP_GAP: f32 = 6.0;

/// カーソル形状を取得できなかったときのフォールバック。ホットスポットから
/// 下方向への張り出し量（論理 px）。標準サイズの矢印カーソル相当。
#[allow(dead_code)]
const CURSOR_FALLBACK_EXTENT: f32 = 34.0;

/// 現在のマウスカーソル画像がホットスポットから上下それぞれへ何ピクセル
/// 張り出しているかを物理ピクセルで `(上, 下)` の順に返す。
///
/// 矢印カーソルはホットスポットが先端付近にあるので「上」はほぼ 0 だが、
/// `ResizeHorizontal` のようにホットスポットが中央寄りの形状ではカーソル画像が
/// 上にも伸びる。tooltip を上下どちらへ反転配置してもカーソルと重ねないために
/// 両方向を測る。固定値ではなく実際のカーソルビットマップから測るので、
/// アクセシビリティ設定での拡大や高 DPI でも正しい。
#[allow(dead_code)]
fn cursor_extent_physical() -> Option<(f32, f32)> {
    // 非 Windows では計測不可 → None (呼び出し側が固定 fallback 値を使う)。
    #[cfg(not(windows))]
    {
        return None;
    }

    #[cfg(windows)]
    {
        cursor_extent_physical_win()
    }
}

#[cfg(windows)]
fn cursor_extent_physical_win() -> Option<(f32, f32)> {
    use std::ffi::c_void;
    use windows::Win32::Graphics::Gdi::{BITMAP, DeleteObject, GetObjectW, HGDIOBJ};
    use windows::Win32::UI::WindowsAndMessaging::{
        CURSOR_SHOWING, CURSORINFO, GetCursorInfo, GetIconInfo, HICON, ICONINFO,
    };

    unsafe {
        let mut ci = CURSORINFO {
            cbSize: std::mem::size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        GetCursorInfo(&mut ci).ok()?;
        if (ci.flags.0 & CURSOR_SHOWING.0) == 0 || ci.hCursor.0.is_null() {
            return None;
        }
        let mut ii = ICONINFO::default();
        GetIconInfo(HICON(ci.hCursor.0), &mut ii).ok()?;

        let extent = if !ii.hbmColor.0.is_null() {
            let mut bmp = BITMAP::default();
            let written = GetObjectW(
                HGDIOBJ(ii.hbmColor.0),
                std::mem::size_of::<BITMAP>() as i32,
                Some(&mut bmp as *mut BITMAP as *mut c_void),
            );
            (written != 0).then(|| {
                let above = (ii.yHotspot as i32).max(0);
                let below = (bmp.bmHeight - above).max(0);
                (above as f32, below as f32)
            })
        } else {
            None
        };

        // GetIconInfo が複製したビットマップは呼び出し側で解放する。
        if !ii.hbmColor.0.is_null() {
            let _ = DeleteObject(HGDIOBJ(ii.hbmColor.0));
        }
        if !ii.hbmMask.0.is_null() {
            let _ = DeleteObject(HGDIOBJ(ii.hbmMask.0));
        }
        extent
    }
}

/// 現在のカーソル位置を基準に「カーソル画像の縦の占有範囲」を表すアンカー矩形を作る。
///
/// この矩形の真下に tooltip を出せばカーソル画像の下端の外、真上に出せば上端の
/// 外になり、egui がどちらへ反転配置してもカーソルと重ならない。
#[allow(dead_code)]
fn cursor_anchor_rect(ctx: &egui::Context) -> Option<egui::Rect> {
    let pos = ctx.pointer_hover_pos()?;
    Some(cursor_anchor_rect_from_extent(
        pos,
        ctx.pixels_per_point(),
        cursor_extent_physical(),
    ))
}

/// Resolve measured or explicitly supplied physical cursor extents without OS access.
fn cursor_anchor_rect_from_extent(
    pos: egui::Pos2,
    ppp: f32,
    extent_physical: Option<(f32, f32)>,
) -> egui::Rect {
    let (above, below) = match extent_physical {
        Some((a, b)) => (a / ppp, b / ppp),
        None => (0.0, CURSOR_FALLBACK_EXTENT),
    };
    egui::Rect::from_min_max(
        egui::pos2(pos.x, pos.y - above),
        egui::pos2(pos.x, pos.y + below),
    )
}

/// hover 中のウィジェットだけカーソル実寸を計測する（毎フレーム全ウィジェットで
/// OS 呼び出しをしないためのゲート）。
#[allow(dead_code)]
fn anchor_for(resp: &egui::Response) -> Option<egui::Rect> {
    resp.contains_pointer()
        .then(|| cursor_anchor_rect(&resp.ctx))
        .flatten()
}

/// Fixture input: physical pixels above/below the hotspot, independent of the desktop cursor.
pub(crate) fn hover_tip_disabled_with_cursor_extent(
    response: egui::Response,
    text: impl Into<egui::WidgetText>,
    extent_physical: (f32, f32),
) -> egui::Response {
    let anchor = response
        .contains_pointer()
        .then(|| response.ctx.pointer_hover_pos())
        .flatten()
        .map(|pos| {
            cursor_anchor_rect_from_extent(
                pos,
                response.ctx.pixels_per_point(),
                Some(extent_physical),
            )
        });
    hover_tip_disabled_at_anchor(response, text, anchor)
}

/// Enabled dark tooltip fixture: never inspect the real desktop cursor.
pub(crate) fn hover_tip_dark_with_cursor_extent(
    response: egui::Response,
    text: impl Into<egui::WidgetText>,
    extent_physical: (f32, f32),
) -> egui::Response {
    let anchor = response
        .contains_pointer()
        .then(|| response.ctx.pointer_hover_pos())
        .flatten()
        .map(|pos| {
            cursor_anchor_rect_from_extent(
                pos,
                response.ctx.pixels_per_point(),
                Some(extent_physical),
            )
        });
    let text = tooltip_text_with_accessibility(&response, text);
    show_offset_tooltip(
        &response.ctx,
        egui::Tooltip::for_enabled(&response),
        true,
        anchor,
        text,
    );
    response
}

fn hover_tip_disabled_at_anchor(
    response: egui::Response,
    text: impl Into<egui::WidgetText>,
    anchor: Option<egui::Rect>,
) -> egui::Response {
    let text = tooltip_text_with_accessibility(&response, text);
    show_offset_tooltip(
        &response.ctx,
        egui::Tooltip::for_disabled(&response),
        false,
        anchor,
        text,
    );
    response
}

/// tooltip をカーソル画像の外側へずらして表示する共通処理。
#[allow(dead_code)]
fn show_offset_tooltip(
    ctx: &egui::Context,
    tip: egui::Tooltip<'_>,
    dark: bool,
    anchor: Option<egui::Rect>,
    text: impl FnOnce() -> egui::WidgetText,
) {
    show_offset_tooltip_with_observer(ctx, tip, dark, anchor, text, |_, _| {});
}

#[allow(dead_code)]
fn show_offset_tooltip_with_observer(
    ctx: &egui::Context,
    tip: egui::Tooltip<'_>,
    dark: bool,
    anchor: Option<egui::Rect>,
    text: impl FnOnce() -> egui::WidgetText,
    on_render: impl FnOnce(&egui::Ui, &egui::Response),
) {
    let mut tip = tip.gap(TOOLTIP_GAP);
    match anchor {
        Some(rect) => tip.popup = tip.popup.anchor(rect),
        None => tip = tip.at_pointer(),
    }
    let frame = if dark {
        crate::os_theme::dark_popup_frame(ctx)
    } else {
        egui::Frame::popup(&ctx.global_style())
    };
    let content_width = (ctx.content_rect().width() - frame.total_margin().sum().x).max(1.0);
    tip.popup = tip.popup.frame(frame);
    if dark {
        tip.popup = tip.popup.style(crate::os_theme::dark_popup_style(ctx));
    }
    tip.show(|ui| {
        // Keep dynamic Area sizing stable, bounded by the actual viewport in
        // UI points (including zoom), with room for the popup frame.
        ui.set_max_width(ui.spacing().tooltip_width.min(content_width));
        if dark {
            crate::os_theme::apply_dark_ui(ui);
        }
        let label = ui.add(egui::Label::new(text()).wrap());
        on_render(ui, &label);
    });
}

/// Test-script readback runs from the actual tooltip content closure. A hovered
/// disabled row alone is not evidence that its tooltip was shown.
#[cfg(all(windows, feature = "test-script"))]
pub(crate) fn hover_tip_disabled_observed(
    response: egui::Response,
    text: &'static str,
    on_render: impl FnOnce(&egui::Ui, &egui::Response, &'static str),
) -> egui::Response {
    let tooltip_text = tooltip_text_with_accessibility(&response, text);
    let anchor = anchor_for(&response);
    show_offset_tooltip_with_observer(
        &response.ctx,
        egui::Tooltip::for_disabled(&response),
        false,
        anchor,
        tooltip_text,
        |ui, label| on_render(ui, label, text),
    );
    response
}

/// `egui::Response` にカーソルと重ならないツールチップを足す拡張トレイト。
///
/// egui 標準の `on_hover_text` はウィジェット直下 4px に固定表示するため、
/// 画面上部のバーではカーソルの下に隠れてしまう。これらは tooltip を実際の
/// カーソル形状の外側（下に出るときは真下、上に出るときは真上）へ逃がす。
#[allow(dead_code)]
pub(crate) trait HoverTipExt {
    /// `on_hover_text` の差し替え。配色は現在の UI テーマに従う（メイン画面向け）。
    fn hover_tip(self, text: impl Into<egui::WidgetText>) -> Self;
    /// `hover_tip` の暗色固定版。フルスクリーン（黒背景）向け。
    fn hover_tip_dark(self, text: impl Into<egui::WidgetText>) -> Self;
    /// `on_disabled_hover_text` の差し替え（disabled なウィジェット用）。
    fn hover_tip_disabled(self, text: impl Into<egui::WidgetText>) -> Self;
}

/// Supply a spoken name without replacing the widget's role, value or state.
/// Like egui 0.37's `Response::accessible_name`, this changes only the label.
/// A DragValue's meaning is named separately from its numeric value.
/// Both versions expose this API; no visible text is added.
pub(crate) fn set_accessibility_label(response: &egui::Response, label: &str) {
    set_accessibility_label_with(response, || label);
}

/// Build a dynamic spoken name only when AccessKit visits the widget's node.
pub(crate) fn set_accessibility_label_with<S: AsRef<str>>(
    response: &egui::Response,
    label: impl FnOnce() -> S,
) {
    response.ctx.accesskit_node_builder(response.id, |node| {
        let label = label();
        let label = label.as_ref();
        if !label.trim().is_empty() {
            node.set_label(label);
        }
    });
}

/// Match 0.37's hover-text fallback while preserving explicit names/relations.
/// Convert at most once: when an unnamed AccessKit node needs it, or when the
/// tooltip content is rendered. With neither consumer, conversion is skipped.
fn tooltip_text_with_accessibility<T: Into<egui::WidgetText>>(
    response: &egui::Response,
    text: T,
) -> impl FnOnce() -> egui::WidgetText + use<T> {
    let mut pending = Some(text);
    let mut converted = None;
    response.ctx.accesskit_node_builder(response.id, |node| {
        if !matches!(
            node.role(),
            egui::accesskit::Role::Unknown | egui::accesskit::Role::Label
        ) && node.labelled_by().is_empty()
            && node.label().is_none_or(str::is_empty)
        {
            let text: egui::WidgetText = pending.take().unwrap().into();
            if !text.text().trim().is_empty() {
                node.set_label(text.text());
            }
            converted = Some(text);
        }
    });
    move || converted.unwrap_or_else(|| pending.unwrap().into())
}

impl HoverTipExt for egui::Response {
    fn hover_tip(self, text: impl Into<egui::WidgetText>) -> Self {
        let text = tooltip_text_with_accessibility(&self, text);
        let anchor = anchor_for(&self);
        show_offset_tooltip(
            &self.ctx,
            egui::Tooltip::for_enabled(&self),
            false,
            anchor,
            text,
        );
        self
    }

    fn hover_tip_dark(self, text: impl Into<egui::WidgetText>) -> Self {
        let text = tooltip_text_with_accessibility(&self, text);
        let anchor = anchor_for(&self);
        // The fullscreen bar contains many buttons. Avoid cloning a complete dark Style for
        // every button on every frame when no tooltip can be shown.
        if anchor.is_some() {
            show_offset_tooltip(
                &self.ctx,
                egui::Tooltip::for_enabled(&self),
                true,
                anchor,
                text,
            );
        }
        self
    }

    fn hover_tip_disabled(self, text: impl Into<egui::WidgetText>) -> Self {
        let anchor = anchor_for(&self);
        hover_tip_disabled_at_anchor(self, text, anchor)
    }
}

#[cfg(test)]
mod accessibility_names_tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn cursor_anchor_uses_explicit_physical_extents_and_logical_fallback() {
        let pos = egui::pos2(80.0, 60.0);
        assert_eq!(
            cursor_anchor_rect_from_extent(pos, 1.0, Some((4.0, 30.0))),
            egui::Rect::from_min_max(egui::pos2(80.0, 56.0), egui::pos2(80.0, 90.0))
        );
        assert_eq!(
            cursor_anchor_rect_from_extent(pos, 2.0, Some((4.0, 30.0))),
            egui::Rect::from_min_max(egui::pos2(80.0, 58.0), egui::pos2(80.0, 75.0))
        );
        for ppp in [1.0, 2.0] {
            assert_eq!(
                cursor_anchor_rect_from_extent(pos, ppp, None),
                egui::Rect::from_min_max(pos, egui::pos2(80.0, 94.0))
            );
        }
    }

    struct CountedTooltip<'a>(&'a Cell<usize>);

    impl From<CountedTooltip<'_>> for egui::WidgetText {
        fn from(text: CountedTooltip<'_>) -> Self {
            text.0.set(text.0.get() + 1);
            "操作の説明".into()
        }
    }

    #[test]
    fn non_hovered_tooltips_skip_conversion_without_accesskit() {
        let ctx = egui::Context::default();
        let conversions = Cell::new(0);
        let _ = ctx
            .run_pass(Default::default(), |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        ui.button("").hover_tip(CountedTooltip(&conversions));
                        ui.button("").hover_tip_dark(CountedTooltip(&conversions));
                        ui.add_enabled(false, egui::Button::new(""))
                            .hover_tip_disabled(CountedTooltip(&conversions));
                    })
                });
            })
            .drop_without_applying_deltas();
        assert_eq!(conversions.get(), 0);
    }

    #[test]
    fn accesskit_only_converts_tooltips_for_unnamed_input_nodes() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let _ = ctx
            .run_pass(Default::default(), |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        let conversions = Cell::new(0);
                        ui.button("").hover_tip(CountedTooltip(&conversions));
                        ui.button("").hover_tip_dark(CountedTooltip(&conversions));
                        ui.add_enabled(false, egui::Button::new(""))
                            .hover_tip_disabled(CountedTooltip(&conversions));
                        assert_eq!(conversions.get(), 3);

                        let named_conversions = Cell::new(0);
                        ui.button("既存名")
                            .hover_tip(CountedTooltip(&named_conversions));
                        let label = ui.label("既存ラベル");
                        ui.button("")
                            .labelled_by(label.id)
                            .hover_tip(CountedTooltip(&named_conversions));
                        ui.label("説明")
                            .hover_tip(CountedTooltip(&named_conversions));
                        assert_eq!(named_conversions.get(), 0);
                    })
                });
            })
            .drop_without_applying_deltas();
    }

    #[test]
    fn tooltip_rendering_converts_once_and_reuses_accesskit_text() {
        for accesskit in [false, true] {
            let ctx = egui::Context::default();
            if accesskit {
                ctx.enable_accesskit();
            }
            let _ = ctx
                .run_pass(Default::default(), |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            let response = ui.button("");
                            let conversions = Cell::new(0);
                            let text = tooltip_text_with_accessibility(
                                &response,
                                CountedTooltip(&conversions),
                            );
                            assert_eq!(conversions.get(), usize::from(accesskit));
                            let renders = Cell::new(0);
                            show_offset_tooltip_with_observer(
                                ctx,
                                egui::Tooltip::for_widget(&response),
                                false,
                                Some(response.rect),
                                text,
                                |_, _| {
                                    renders.set(renders.get() + 1);
                                    assert_eq!(conversions.get(), 1);
                                },
                            );
                            assert_eq!(renders.get(), 1);
                            assert_eq!(conversions.get(), 1);
                        })
                    });
                })
                .drop_without_applying_deltas();
        }
    }

    #[test]
    fn tooltip_text_wraps_inside_zoomed_viewport_after_resize_in_both_themes() {
        for dark in [false, true] {
            let ctx = egui::Context::default();
            // Reuse one tooltip Area while the physical work area gets smaller.
            for width in [960.0, 640.0, 480.0] {
                for _ in 0..3 {
                    crate::test_ui::headless_paint_output(ctx.run_pass(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(width / 2.0, 290.0),
                            )),
                            viewports: [(
                                egui::ViewportId::ROOT,
                                egui::ViewportInfo {
                                    native_pixels_per_point: Some(2.0),
                                    ..Default::default()
                                },
                            )]
                            .into_iter().collect(),
                            ..Default::default()
                        },
                        |ctx| {
                            crate::test_ui::assert_logical_viewport(
                                ctx,
                                egui::vec2(width / 2.0, 290.0),
                                2.0,
                            );
                            ctx.root_ui(|ui| {
                                let response = ui.button("Anchor");
                                show_offset_tooltip_with_observer(
                                    ctx,
                                    egui::Tooltip::for_widget(&response),
                                    dark,
                                    Some(response.rect),
                                    || "A long explanation must remain fully readable even when the UI is enlarged and the work area becomes smaller. ".repeat(3).into(),
                                    |ui, label| {
                                        assert!(label.rect.width() <= ctx.content_rect().width());
                                        assert!(ui.clip_rect().contains_rect(label.rect), "viewport={:?}, label={:?}", ctx.content_rect(), label.rect);
                                    },
                                );
                            });
                        },
                    ));
                }
            }
        }
    }

    #[test]
    fn dynamic_accessibility_names_are_built_only_in_node_callback() {
        for accesskit in [false, true] {
            let ctx = egui::Context::default();
            if accesskit {
                ctx.enable_accesskit();
            }
            let mut id = egui::Id::NULL;
            let output =
                crate::test_ui::headless_paint_output(ctx.run_pass(Default::default(), |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            let response = ui.button("");
                            id = response.id;
                            let builds = Cell::new(0);
                            set_accessibility_label_with(&response, || {
                                builds.set(builds.get() + 1);
                                format!("対象 / {}", 1)
                            });
                            assert_eq!(builds.get(), usize::from(accesskit));
                        })
                    });
                }));
            if accesskit {
                let nodes = output.platform_output.accesskit_update.unwrap().nodes;
                let node = &nodes
                    .iter()
                    .find(|(node_id, _)| node_id.0 == id.value())
                    .unwrap()
                    .1;
                assert_eq!(node.label(), Some("対象 / 1"));
            }
        }
    }

    #[test]
    fn tooltip_names_are_available_without_hover_and_preserve_widget_metadata() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut slider_value = 0.25;
        let mut ids = Vec::new();
        let output =
            crate::test_ui::headless_paint_output(ctx.run_pass(Default::default(), |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        ids.clear();
                        ids.push(ui.button("").hover_tip("通常の操作").id);
                        ids.push(ui.button("").hover_tip_dark("暗色の操作").id);
                        ids.push(
                            ui.add_enabled(false, egui::Button::new(""))
                                .hover_tip_disabled("無効な操作")
                                .id,
                        );
                        ids.push(
                            ui.add(egui::Slider::new(&mut slider_value, 0.0..=1.0))
                                .hover_tip("適用量")
                                .id,
                        );
                        ids.push(ui.button("既存の名前").hover_tip("補足説明").id);
                        let label = ui.label("既存ラベル");
                        let response = ui.button("").labelled_by(label.id).hover_tip("別の説明");
                        ids.push(response.id);
                        ids.push(label.id);
                        let mut days = 7;
                        let drag = ui.add(egui::DragValue::new(&mut days).range(1..=30));
                        set_accessibility_label(&drag, "日数");
                        ids.push(drag.id);
                        let mut checked = true;
                        let checkbox = ui.checkbox(&mut checked, "");
                        set_accessibility_label(&checkbox, "対象");
                        ids.push(checkbox.id);
                    })
                });
            }));
        let nodes = output.platform_output.accesskit_update.unwrap().nodes;
        let node = |index: usize| {
            &nodes
                .iter()
                .find(|(id, _)| id.0 == ids[index].value())
                .unwrap()
                .1
        };
        for (index, name) in [
            "通常の操作",
            "暗色の操作",
            "無効な操作",
            "適用量",
            "既存の名前",
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(node(index).label(), Some(name));
        }
        assert!(node(2).is_disabled());
        assert_eq!(node(3).role(), egui::accesskit::Role::Slider);
        assert_eq!(node(3).numeric_value(), Some(0.25));
        assert_eq!(node(3).min_numeric_value(), Some(0.0));
        assert_eq!(node(3).max_numeric_value(), Some(1.0));
        assert_eq!(
            node(5).labelled_by(),
            &[egui::accesskit::NodeId(ids[6].value())]
        );
        assert!(node(5).label().is_none_or(str::is_empty));
        assert_eq!(node(7).label(), Some("日数"));
        assert_eq!(node(7).role(), egui::accesskit::Role::SpinButton);
        assert_eq!(node(7).numeric_value(), Some(7.0));
        assert_eq!(node(8).label(), Some("対象"));
        assert_eq!(node(8).toggled(), Some(egui::accesskit::Toggled::True));
    }
}

/// 単一行 `TextEdit` に Windows 標準に近い右クリックメニューを追加する。
///
/// 切り取り／コピー／貼り付けは、メニューを開いたときの文字列と選択範囲を対象とする。
/// 項目のクリックで TextEdit が focus を失い、live selection が畳まれても対象を変えない。
/// すべて選択は、操作時点の全文を対象とする。
/// 戻り値はテキスト内容を変更したかどうか。
#[allow(dead_code)]
pub(crate) fn singleline_text_edit_context_menu(
    _ui: &mut egui::Ui,
    output: &mut egui::widgets::text_edit::TextEditOutput,
    text: &mut String,
) -> bool {
    use egui::TextBuffer as _;
    use egui::text::{CCursor, CCursorRange};

    let id = output.response.id;
    let state = output.state.clone();
    let char_count = text.chars().count();
    let target_id = id.with("miv_singleline_context_menu_target");
    // Use the same pre-input owner as the parent, even if another widget changed
    // Memory before this field drew. A fresh menu cannot inherit another menu's Esc.
    let retained_menu = crate::keyboard_input::popup_owned_escape_at_pass_start(
        &output.response.ctx,
        egui::Popup::default_response_id(&output.response),
    );
    let escape = crate::keyboard_input::popup_escape_pressed(&output.response.ctx);
    // Popup::context_menu uses secondary_clicked() to open/reopen this popup,
    // including when it is already open at another pointer position.
    if !output.response.context_menu_opened() || output.response.secondary_clicked() {
        output
            .response
            .ctx
            .data_mut(|data| data.remove::<SinglelineContextMenuTarget>(target_id));
    }

    let mut changed = false;
    let shown = output.response.context_menu(|ui| {
        if escape {
            ui.close();
        }
        // Popup::show applies its open command before calling this closure.
        // Capture only here: context_menu_opened() before show still reports
        // the previous memory state on the opening pass.
        let target = ui.ctx().data_mut(|data| {
            data.get_temp::<SinglelineContextMenuTarget>(target_id)
                .unwrap_or_else(|| {
                    let target = SinglelineContextMenuTarget {
                        text: text.clone(),
                        selection: clamp_cursor_range(
                            // TextEdit updates state after pointer handling;
                            // output.cursor_range still reflects keyboard/IME
                            // handling before a same-pass pointer press/release.
                            state.cursor.char_range().or(output.cursor_range),
                            char_count,
                        ),
                    };
                    data.insert_temp(target_id, target.clone());
                    target
                })
        });
        let selection = target.selection_for(text);
        let has_selection = !selection.is_empty();
        let selected_text = has_selection.then(|| selection.slice_str(&target.text).to_owned());
        let paste_text = read_clipboard_text().map(|s| singleline_clipboard_text(&s));
        let can_paste = paste_text.as_ref().is_some_and(|s| !s.is_empty());

        if ui
            .add_enabled(has_selection, egui::Button::new("切り取り"))
            .clicked()
        {
            if let Some(selected) = selected_text.as_ref() {
                ui.ctx().copy_text(selected.clone());
                let range = selection.as_sorted_char_range();
                let cursor = CCursor::new(range.start);
                text.delete_char_range(range);
                store_text_edit_cursor(ui.ctx(), id, &state, CCursorRange::one(cursor));
                output.response.request_focus();
                changed = true;
            }
            ui.close();
        }
        if ui
            .add_enabled(has_selection, egui::Button::new("コピー"))
            .clicked()
        {
            if let Some(selected) = selected_text.as_ref() {
                ui.ctx().copy_text(selected.clone());
            }
            output.response.request_focus();
            ui.close();
        }
        if ui
            .add_enabled(can_paste, egui::Button::new("貼り付け"))
            .clicked()
        {
            if let Some(paste) = paste_text.as_ref() {
                let range = selection.as_sorted_char_range();
                let insert_at = range.start;
                if range.start != range.end {
                    text.delete_char_range(range);
                }
                let inserted = text.insert_text(paste, insert_at);
                store_text_edit_cursor(
                    ui.ctx(),
                    id,
                    &state,
                    CCursorRange::one(CCursor::new(insert_at + inserted)),
                );
                output.response.request_focus();
                changed = true;
            }
            ui.close();
        }
        if ui
            .add_enabled(char_count > 0, egui::Button::new("すべて選択"))
            .clicked()
        {
            store_text_edit_cursor(
                ui.ctx(),
                id,
                &state,
                CCursorRange::two(CCursor::new(0), CCursor::new(char_count)),
            );
            output.response.request_focus();
            ui.close();
        }
    });

    if retained_menu && escape && shown.is_some() && !output.response.context_menu_opened() {
        crate::keyboard_input::claim_popup_escape(&output.response.ctx);
    }

    // Includes item actions, Escape and outside clicks handled by Popup::show.
    // If the field disappeared, egui retires the abandoned popup; the next
    // invocation also clears this target before a new menu can capture it.
    if !output.response.context_menu_opened() {
        output
            .response
            .ctx
            .data_mut(|data| data.remove::<SinglelineContextMenuTarget>(target_id));
    }

    if changed {
        output.response.mark_changed();
    }
    changed
}

#[derive(Clone)]
struct SinglelineContextMenuTarget {
    text: String,
    selection: egui::text::CCursorRange,
}

impl SinglelineContextMenuTarget {
    fn selection_for(&self, text: &str) -> egui::text::CCursorRange {
        let selection = if text == self.text {
            self.selection
        } else {
            // A stale target never deletes/copies another string. Paste keeps
            // the original sorted caret start, clamped to the current text.
            egui::text::CCursorRange::one(egui::text::CCursor::new(
                self.selection.as_sorted_char_range().start,
            ))
        };
        clamp_cursor_range(Some(selection), text.chars().count())
    }
}

#[cfg(test)]
mod singleline_context_menu_tests {
    use super::*;
    use egui::text::{CCursor, CCursorRange};
    use egui::{Context, Event, Id, Key, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};

    const TEXT: &str = "旅行 abc 日本語";

    struct Field {
        ctx: Context,
        id: Id,
        text: String,
        output: Option<egui::text_edit::TextEditOutput>,
        labels: Vec<(String, Pos2)>,
        buttons: Vec<(String, bool)>,
        copied: Vec<String>,
        changes: Vec<(bool, bool)>,
        time: f64,
        visible: bool,
    }

    impl Field {
        fn new() -> Self {
            let ctx = Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            crate::ime_focus::install_ime_input_policy(&ctx);
            ctx.enable_accesskit();
            ctx.options_mut(|options| {
                options.input_options.max_click_duration = f64::INFINITY;
                options.input_options.max_double_click_delay = 0.0;
            });
            let mut field = Self {
                ctx,
                id: Id::unique("singleline-context-menu-test"),
                text: TEXT.to_owned(),
                output: None,
                labels: vec![],
                buttons: vec![],
                copied: vec![],
                changes: vec![],
                time: 0.0,
                visible: true,
            };
            field.frame(vec![]);
            field
                .ctx
                .memory_mut(|memory| memory.request_focus(field.id));
            field.frame(vec![]);
            field
        }

        fn frame(&mut self, events: Vec<Event>) {
            self.time += 0.05; // Advance animations; click classification ignores timing.
            let output = self.ctx.run_ui(
                egui::RawInput {
                    time: Some(self.time),
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(640.0, 320.0))),
                    events,
                    ..Default::default()
                },
                |root| {
                    egui::CentralPanel::default().show(root, |ui| {
                        if self.visible {
                            let mut output = crate::ime_focus::show_singleline(
                                ui,
                                &mut self.text,
                                None,
                                |edit| edit.id(self.id).desired_width(300.0),
                            );
                            let changed =
                                singleline_text_edit_context_menu(ui, &mut output, &mut self.text);
                            if changed || output.response.changed() {
                                self.changes.push((changed, output.response.changed()));
                            }
                            self.output = Some(output);
                        }
                        let _ = ui.put(
                            Rect::from_min_size(pos2(400.0, 240.0), vec2(100.0, 30.0)),
                            egui::Button::new("Outside"),
                        );
                    });
                },
            );
            self.labels.clear();
            fn visit(shape: &egui::Shape, labels: &mut Vec<(String, Pos2)>) {
                match shape {
                    egui::Shape::Text(text) => labels.push((
                        text.galley.text().to_owned(),
                        text.galley.rect.translate(text.pos.to_vec2()).center(),
                    )),
                    egui::Shape::Vec(shapes) => {
                        for shape in shapes {
                            visit(shape, labels);
                        }
                    }
                    _ => {}
                }
            }
            for shape in &output.shapes {
                visit(&shape.shape, &mut self.labels);
            }
            self.buttons = output
                .platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .filter(|(_, node)| node.role() == egui::accesskit::Role::Button)
                .filter_map(|(_, node)| {
                    node.label()
                        .map(|label| (label.to_owned(), node.is_disabled()))
                })
                .collect();
            for command in &output.platform_output.commands {
                if let egui::OutputCommand::CopyText(text) = command {
                    self.copied.push(text.clone());
                }
            }
            output.drop_without_applying_deltas();
        }

        fn target(&self) -> Option<SinglelineContextMenuTarget> {
            self.ctx
                .data(|data| data.get_temp(self.id.with("miv_singleline_context_menu_target")))
        }

        fn menu_open(&self) -> bool {
            self.output.as_ref().unwrap().response.context_menu_opened()
        }

        fn range(&self) -> CCursorRange {
            egui::TextEdit::load_state(&self.ctx, self.id)
                .unwrap()
                .cursor
                .char_range()
                .unwrap()
        }

        fn position(&self, index: usize) -> Pos2 {
            let output = self.output.as_ref().unwrap();
            output.galley_pos
                + output
                    .galley
                    .pos_from_cursor(CCursor::new(index))
                    .center()
                    .to_vec2()
        }

        fn click(&mut self, pos: Pos2, button: PointerButton) {
            self.frame(vec![Event::PointerMoved(pos)]);
            self.frame(vec![pointer(pos, button, true)]);
            self.frame(vec![pointer(pos, button, false)]);
            self.frame(vec![]);
        }

        fn drag_selection(&mut self) {
            let from = self.position(3);
            let to = self.position(6);
            self.frame(vec![Event::PointerMoved(from)]);
            self.frame(vec![pointer(from, PointerButton::Primary, true)]);
            self.frame(vec![Event::PointerMoved(to)]);
            self.frame(vec![pointer(to, PointerButton::Primary, false)]);
            assert_eq!(
                self.range().as_sorted_char_range(),
                egui::text::CharIndex(3)..egui::text::CharIndex(6)
            );
        }

        fn open_selection_menu(&mut self) {
            self.drag_selection();
            self.click(self.position(4), PointerButton::Secondary);
            assert!(self.menu_open());
            let target = self.target().unwrap();
            assert_eq!(target.text, TEXT);
            assert_eq!(target.selection, self.range());
        }

        fn item(&self, label: &str) -> Pos2 {
            self.labels
                .iter()
                .find(|(text, _)| text == label)
                .unwrap()
                .1
        }

        fn item_disabled(&self, label: &str) -> bool {
            self.buttons
                .iter()
                .find(|(text, _)| text == label)
                .unwrap()
                .1
        }

        fn assert_closed(&self) {
            assert!(!self.menu_open());
            assert!(self.target().is_none());
        }
    }

    fn pointer(pos: Pos2, button: PointerButton, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn singleline_context_menu_cut_uses_opening_selection_after_focus_loss() {
        let mut field = Field::new();
        field.open_selection_menu();
        assert!(!field.item_disabled("切り取り"));
        field.click(field.item("切り取り"), PointerButton::Primary);
        assert_eq!(field.text, "旅行  日本語");
        assert_eq!(field.copied, ["abc"]);
        assert_eq!(field.range(), CCursorRange::one(CCursor::new(3)));
        assert_eq!(field.changes, [(true, true)]);
        assert!(field.ctx.memory(|memory| memory.has_focus(field.id)));
        field.assert_closed();
    }

    #[test]
    fn singleline_context_menu_copy_uses_opening_selection_without_changed_flags() {
        let mut field = Field::new();
        field.open_selection_menu();
        field.click(field.item("コピー"), PointerButton::Primary);
        assert_eq!(field.text, TEXT);
        assert_eq!(field.copied, ["abc"]);
        assert!(field.changes.is_empty());
        assert!(field.ctx.memory(|memory| memory.has_focus(field.id)));
        field.assert_closed();
    }

    #[test]
    fn singleline_context_menu_empty_target_keeps_right_click_caret() {
        let mut field = Field::new();
        field.click(field.position(3), PointerButton::Primary);
        field.click(field.position(7), PointerButton::Secondary);
        assert!(field.menu_open());
        assert_eq!(field.range(), CCursorRange::one(CCursor::new(7)));
        assert_eq!(
            field.target().unwrap().selection_for(&field.text),
            field.range()
        );
        assert!(field.item_disabled("切り取り"));
        assert!(field.item_disabled("コピー"));
        // No test seam for read_clipboard_text exists. Do not read/write a
        // fixture into the user's OS clipboard to exercise menu Paste here.
    }

    #[test]
    fn singleline_context_menu_same_pass_secondary_uses_post_pointer_state() {
        for (index, inside) in [(4, true), (7, false)] {
            let mut field = Field::new();
            field.drag_selection();
            let before = field.range();
            let pos = field.position(index);
            field.frame(vec![Event::PointerMoved(pos)]);
            // Both edges in one RawInput: the output range is from keyboard
            // handling, but state already includes the pointer interaction.
            field.frame(vec![
                pointer(pos, PointerButton::Secondary, true),
                pointer(pos, PointerButton::Secondary, false),
            ]);
            assert!(field.menu_open());
            assert_eq!(field.output.as_ref().unwrap().cursor_range, Some(before));
            let expected = if inside {
                before
            } else {
                CCursorRange::one(CCursor::new(index))
            };
            assert_eq!(field.range(), expected);
            let target = field.target().unwrap();
            assert_eq!(target.selection, expected);
            // This is also the range/start consumed by menu Paste; no OS
            // clipboard fixture or global clipboard override is introduced.
            assert_eq!(target.selection_for(&field.text), expected);
            field.frame(vec![]);
            assert_eq!(field.item_disabled("切り取り"), !inside);
            assert_eq!(field.item_disabled("コピー"), !inside);
            if inside {
                field.click(field.item("切り取り"), PointerButton::Primary);
                assert_eq!(field.text, "旅行  日本語");
                assert_eq!(field.copied, ["abc"]);
                field.assert_closed();
            }
        }
    }

    #[test]
    fn singleline_context_menu_secondary_reopen_captures_new_target() {
        let mut field = Field::new();
        field.open_selection_menu();
        // Popup::show's existing CloseOnClick also closes on a secondary
        // click outside an already shown popup. Keep egui's close rule, then
        // verify the next open targets the new caret rather than the old range.
        field.click(field.position(1), PointerButton::Secondary);
        field.assert_closed();
        field.click(field.position(1), PointerButton::Secondary);
        assert!(field.menu_open());
        assert_eq!(
            field.target().unwrap().selection,
            CCursorRange::one(CCursor::new(1))
        );
        assert!(field.item_disabled("切り取り"));
        assert!(field.item_disabled("コピー"));
    }

    #[test]
    fn singleline_context_menu_select_all_restores_focus_without_changed_flags() {
        let mut field = Field::new();
        field.open_selection_menu();
        field.click(field.item("すべて選択"), PointerButton::Primary);
        assert_eq!(
            field.range(),
            CCursorRange::two(CCursor::new(0), CCursor::new(TEXT.chars().count()))
        );
        assert_eq!(field.text, TEXT);
        assert!(field.copied.is_empty());
        assert!(field.changes.is_empty());
        assert!(field.ctx.memory(|memory| memory.has_focus(field.id)));
        field.assert_closed();
    }

    #[test]
    fn singleline_context_menu_select_all_includes_text_added_while_open() {
        let mut field = Field::new();
        field.open_selection_menu();
        field.text.push_str(" 追加");
        field.frame(vec![]);
        assert_eq!(field.target().unwrap().text, TEXT);
        assert!(field.item_disabled("切り取り"));
        assert!(!field.item_disabled("すべて選択"));
        field.click(field.item("すべて選択"), PointerButton::Primary);
        assert_eq!(
            field.range(),
            CCursorRange::two(CCursor::new(0), CCursor::new(field.text.chars().count()))
        );
        assert!(field.changes.is_empty());
        field.assert_closed();
    }

    #[test]
    fn singleline_context_menu_select_all_enables_after_empty_target_is_typed_into() {
        let mut field = Field::new();
        field.text.clear();
        field.frame(vec![]);
        field.click(field.position(0), PointerButton::Secondary);
        assert!(field.target().unwrap().text.is_empty());
        assert!(field.item_disabled("すべて選択"));
        field.frame(vec![Event::Text("入力".to_owned())]);
        assert_eq!(field.text, "入力");
        assert!(field.target().unwrap().text.is_empty());
        assert!(!field.item_disabled("すべて選択"));
        // The typed-text change is independent of the subsequent menu action.
        field.changes.clear();
        field.click(field.item("すべて選択"), PointerButton::Primary);
        assert_eq!(
            field.range(),
            CCursorRange::two(CCursor::new(0), CCursor::new(2))
        );
        assert!(field.changes.is_empty());
        field.assert_closed();
    }

    #[test]
    fn singleline_context_menu_escape_and_outside_click_remove_target() {
        for escape in [true, false] {
            let mut field = Field::new();
            field.open_selection_menu();
            if escape {
                field.frame(vec![Event::Key {
                    key: Key::Escape,
                    physical_key: Some(Key::Escape),
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }]);
            } else {
                field.click(pos2(450.0, 255.0), PointerButton::Primary);
            }
            field.assert_closed();
            // The next open captures a new caret instead of the old range.
            field.click(field.position(8), PointerButton::Secondary);
            assert_eq!(
                field.target().unwrap().selection,
                CCursorRange::one(CCursor::new(8))
            );
        }
    }

    #[test]
    fn singleline_context_menu_abandoned_field_clears_target_when_drawn_again() {
        let mut field = Field::new();
        field.open_selection_menu();
        field.visible = false;
        field.frame(vec![]);
        field.frame(vec![]);
        assert!(!field.menu_open());
        field.visible = true;
        field.frame(vec![]);
        field.assert_closed();
    }

    #[test]
    fn singleline_context_menu_text_change_disables_cut_copy_and_clamps_caret() {
        for text in ["別", "別の文字列です"] {
            let mut field = Field::new();
            field.open_selection_menu();
            let target = field.target().unwrap();
            field.text = text.to_owned();
            field.frame(vec![]);
            assert!(field.item_disabled("切り取り"));
            assert!(field.item_disabled("コピー"));
            assert_eq!(field.target().unwrap().text, TEXT);
            assert_eq!(
                target.selection_for(&field.text),
                CCursorRange::one(CCursor::new(3.min(text.chars().count())))
            );
            field.click(field.item("切り取り"), PointerButton::Primary);
            assert_eq!(field.text, text);
            assert!(field.copied.is_empty());
            assert!(field.changes.is_empty());
        }
    }
}

fn clamp_cursor_range(
    range: Option<egui::text::CCursorRange>,
    char_count: usize,
) -> egui::text::CCursorRange {
    use egui::text::{CCursor, CCursorRange};

    let Some(mut range) = range else {
        return CCursorRange::one(CCursor::new(char_count));
    };
    range.primary.index = range.primary.index.min(egui::text::CharIndex(char_count));
    range.secondary.index = range.secondary.index.min(egui::text::CharIndex(char_count));
    range
}

fn store_text_edit_cursor(
    ctx: &egui::Context,
    id: egui::Id,
    state: &egui::widgets::text_edit::TextEditState,
    range: egui::text::CCursorRange,
) {
    let mut state = state.clone();
    state.cursor.set_char_range(Some(range));
    state.store(ctx, id);
}

fn singleline_clipboard_text(text: &str) -> String {
    normalize_clipboard_newlines(text).replace('\n', " ")
}

fn normalize_clipboard_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

#[cfg(windows)]
fn read_clipboard_text() -> Option<String> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    use windows::Win32::System::Ole::CF_UNICODETEXT;

    unsafe {
        if OpenClipboard(Some(HWND::default())).is_err() {
            return None;
        }
        let hmem = match GetClipboardData(CF_UNICODETEXT.0 as u32) {
            Ok(h) => h,
            Err(_) => {
                let _ = CloseClipboard();
                return None;
            }
        };
        if hmem.is_invalid() {
            let _ = CloseClipboard();
            return None;
        }
        let global = windows::Win32::Foundation::HGLOBAL(hmem.0);
        let ptr = GlobalLock(global) as *const u16;
        if ptr.is_null() {
            let _ = CloseClipboard();
            return None;
        }
        let max_u16 = GlobalSize(global) / 2;
        let mut len = 0usize;
        while len < max_u16 && *ptr.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(ptr, len);
        let text = String::from_utf16_lossy(slice);
        let _ = GlobalUnlock(global);
        let _ = CloseClipboard();
        if text.is_empty() { None } else { Some(text) }
    }
}

#[cfg(not(windows))]
fn read_clipboard_text() -> Option<String> {
    None
}

// -----------------------------------------------------------------------
// 検索バーの OR チェック (3 検索バー共通、docs §20)
// -----------------------------------------------------------------------

/// 検索バー右端の `□OR` チェックを描画し、**値が変化したかどうか**を返す。
/// 3 種類の検索バー (Ctrl+F / Ctrl+S / Ctrl+G) で同じ見た目・同じツールチップを使うため共通化。
pub fn or_mode_checkbox(ui: &mut eframe::egui::Ui, or_mode: &mut bool) -> bool {
    let before = *or_mode;
    ui.checkbox(or_mode, "OR")
        .on_hover_text("オン: 語をいずれか含む / オフ: すべて含む (除外 -word は常に AND)");
    before != *or_mode
}

// -----------------------------------------------------------------------
// ファイルメタデータ
// -----------------------------------------------------------------------

/// `std::fs::Metadata` から mtime を UNIX epoch 秒として返す。取得失敗時は 0。
pub fn mtime_secs(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64)
}

// -----------------------------------------------------------------------
// バイト数 / 件数の整形
// -----------------------------------------------------------------------

/// バイト数を MB / GB 単位の文字列にフォーマットする (キャッシュ管理ダイアログ用)。
pub fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

/// 詳細表示のサイズ列用フォーマット。固定単位では整数部を 3 桁区切りにする。
pub fn format_details_size(bytes: u64, mode: crate::settings::DetailsSizeDisplayMode) -> String {
    use crate::settings::DetailsSizeDisplayMode;

    match mode {
        DetailsSizeDisplayMode::Optimal => format_details_size_optimal(bytes),
        DetailsSizeDisplayMode::FixedBytes => format_count(bytes),
        DetailsSizeDisplayMode::FixedKb => format_grouped_decimal(bytes as f64 / 1024.0, 1, " KB"),
        DetailsSizeDisplayMode::FixedMb => {
            format_grouped_decimal(bytes as f64 / (1024.0 * 1024.0), 2, " MB")
        }
    }
}

fn format_details_size_optimal(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{} B", format_count(bytes))
    } else if bytes < 1024 * 1024 {
        format_grouped_decimal(bytes as f64 / 1024.0, 1, " KB")
    } else if bytes < 1024 * 1024 * 1024 {
        format_grouped_decimal(bytes as f64 / (1024.0 * 1024.0), 1, " MB")
    } else {
        format_grouped_decimal(bytes as f64 / (1024.0 * 1024.0 * 1024.0), 2, " GB")
    }
}

fn format_grouped_decimal(value: f64, decimals: usize, suffix: &str) -> String {
    let raw = format!("{value:.decimals$}");
    let (int_part, frac_part) = raw.split_once('.').unwrap_or((raw.as_str(), ""));
    let grouped = format_count(int_part.parse::<u64>().unwrap_or(0));
    if decimals == 0 {
        format!("{grouped}{suffix}")
    } else {
        format!("{grouped}.{frac_part}{suffix}")
    }
}

/// 小さいバイト数 (サムネイル単体) を KB / MB の文字列にフォーマット。
pub fn format_bytes_small(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    }
}

/// 秒を mm:ss / hh:mm:ss にフォーマット (動画 HUD / シークラベル / ジャンプ行など共通)。
/// 分・秒は 2 桁ゼロ詰め。時はゼロ詰めなし (= "1:23:45")。
pub fn format_hms(secs: f64) -> String {
    let total = secs.max(0.0).round() as i64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// 平均ビットレートを Mbps / kbps の人間可読表記にフォーマット (上ホバー右側情報用)。
pub fn format_bitrate_bps(bps: i64) -> String {
    if bps >= 1_000_000 {
        format!("{:.1} Mbps", bps as f64 / 1_000_000.0)
    } else if bps >= 1_000 {
        format!("{} kbps", bps / 1_000)
    } else {
        format!("{bps} bps")
    }
}

/// 整数を 3 桁区切りにフォーマット (例: 1234 → "1,234")
pub fn format_count(n: u64) -> String {
    let s = n.to_string();
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 && (bytes.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(b as char);
    }
    out
}

/// 名前を `max_chars` 文字以内にトリミングし、超過時は末尾に "…" を付ける。
pub fn truncate_name(name: &str, max_chars: usize) -> String {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= max_chars {
        name.to_owned()
    } else {
        chars[..max_chars - 1].iter().collect::<String>() + "…"
    }
}

pub fn thumbnail_badge_font(style: crate::thumb_overlay_layout::BadgeTextStyle) -> egui::FontId {
    match style.family {
        crate::thumb_overlay_layout::BadgeFontFamily::Proportional => {
            egui::FontId::proportional(style.font_size)
        }
        crate::thumb_overlay_layout::BadgeFontFamily::UserText => {
            crate::ui_fonts::user_text_font(style.font_size)
        }
    }
}

pub fn measure_thumbnail_badge_text(
    painter: &egui::Painter,
    text: &str,
    style: crate::thumb_overlay_layout::BadgeTextStyle,
) -> egui::Vec2 {
    painter
        .layout_no_wrap(
            text.to_owned(),
            thumbnail_badge_font(style),
            egui::Color32::WHITE,
        )
        .size()
}

fn draw_badge_text(
    painter: &egui::Painter,
    placement: &crate::thumb_overlay_layout::BadgePlacement,
    color: egui::Color32,
) {
    let galley = painter.layout_no_wrap(
        placement.text.clone(),
        thumbnail_badge_font(placement.style),
        color,
    );
    painter.galley(placement.text_pos(), galley, color);
}

/// Draw a pre-laid-out filename plate. Width reservation and truncation are owned by
/// `ThumbnailOverlayLayout`; this function preserves only the filename plate's visual style.
pub fn draw_cell_filename(
    painter: &egui::Painter,
    placement: &crate::thumb_overlay_layout::BadgePlacement,
    text_color: egui::Color32,
    dark: bool,
) {
    let bg_color = if dark {
        egui::Color32::from_rgba_unmultiplied(0, 0, 0, 160)
    } else {
        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 220)
    };
    painter.rect_filled(placement.rect, 3.0, bg_color);
    draw_badge_text(painter, placement, text_color);
}

// -----------------------------------------------------------------------
// 自然順ソート
// -----------------------------------------------------------------------

/// 自然順ソート用のキーを返す。
/// ファイル名を「テキスト部分」と「数字部分」に分割し、
/// 数字部分は数値として比較するので 1 < 2 < 9 < 10 < 11 となる。
///
/// テキスト部分は記号・空白・句読点を除去して英数字 (ASCII letter / CJK 等を含む
/// `char::is_alphanumeric`) のみを残してから比較する。これにより
/// `foo#1.jpg` と `foo# 2.jpg` のように区切り記号や空白の有無が混在しても
/// 番号本体で比較される (空白の有無で `# 2` が `#10` の後ろに回るのを防ぐ)。
///
/// 全文字が記号で構成された区間は空文字列になるため、そのチャンクは破棄する
/// (`#1.jpg` と `1.jpg` の natural key を一致させ、最終順序は呼び出し側の
/// tiebreak (`SortOrder::compare`) に委ねる)。
pub fn natural_sort_key(name: &str) -> Vec<NaturalChunk> {
    let name_lower = name.to_lowercase();
    let mut chunks = Vec::new();
    let mut chars = name_lower.chars().peekable();
    while let Some(&c) = chars.peek() {
        if natural_digit_value(c).is_some() {
            let mut n = 0_u64;
            while let Some(digit) = chars.peek().and_then(|ch| natural_digit_value(*ch)) {
                chars.next();
                n = n.saturating_mul(10).saturating_add(digit as u64);
            }
            chunks.push(NaturalChunk::Num(n));
        } else {
            let mut text = String::new();
            while let Some(&ch) = chars.peek() {
                if natural_digit_value(ch).is_some() {
                    break;
                }
                chars.next();
                if ch.is_alphanumeric() {
                    text.push(ch);
                }
            }
            if !text.is_empty() {
                chunks.push(NaturalChunk::Text(text));
            }
        }
    }
    chunks
}

fn natural_digit_value(ch: char) -> Option<u32> {
    if ch.is_ascii_digit() {
        return Some(ch as u32 - '0' as u32);
    }
    if ('\u{ff10}'..='\u{ff19}').contains(&ch) {
        return Some(ch as u32 - '\u{ff10}' as u32);
    }
    None
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum NaturalChunk {
    Text(String),
    Num(u64),
}

// -----------------------------------------------------------------------
// 描画ヘルパー
// -----------------------------------------------------------------------

/// 動画サムネイル中央に表示する「再生ボタン」(半透明黒円 + 白三角) を描画する。
pub fn draw_play_icon(painter: &egui::Painter, center: egui::Pos2, radius: f32) {
    painter.extend(play_icon_shapes(center, radius));
}
pub(crate) fn play_icon_shapes(center: egui::Pos2, radius: f32) -> Vec<egui::Shape> {
    let mut shapes = Vec::new();

    // 背景円
    shapes.push(egui::Shape::circle_filled(
        center,
        radius,
        egui::Color32::from_rgba_unmultiplied(0, 0, 0, 160),
    ));
    // 右向き三角形（ポリゴン）
    // 視覚的中心を合わせるため若干右にオフセット
    let tr = radius * 0.45;
    let cx = center.x + tr * 0.12;
    let cy = center.y;
    let points = vec![
        egui::pos2(cx - tr * 0.55, cy - tr * 0.9), // 左上
        egui::pos2(cx - tr * 0.55, cy + tr * 0.9), // 左下
        egui::pos2(cx + tr * 0.95, cy),            // 右頂点
    ];
    shapes.push(egui::Shape::convex_polygon(
        points,
        egui::Color32::WHITE,
        egui::Stroke::NONE,
    ));

    shapes
}

/// グリッドの音声セル用に、固定の音楽アイコン (2 連八分音符) をベクター描画する。
///
/// 絵文字グリフ (🎵 / 🎶 等) は環境依存フォントで tofu 化しうる (CLAUDE.md「UI 文字列の
/// Unicode グリフ選定ルール」)。動画セルの再生アイコン (`draw_play_icon`) と同様に
/// painter プリミティブで描いてフォント依存を避ける。
pub fn draw_music_icon(painter: &egui::Painter, inner: egui::Rect, dark: bool) -> egui::Rect {
    let shapes = music_icon_shapes(inner, dark);
    let bounds = shapes.iter().fold(egui::Rect::NOTHING, |bounds, shape| {
        bounds.union(shape.visual_bounding_rect())
    });
    painter.extend(shapes);
    bounds
}

#[cfg(test)]
pub(crate) fn music_icon_bounds(inner: egui::Rect) -> egui::Rect {
    music_icon_shapes(inner, true)
        .iter()
        .fold(egui::Rect::NOTHING, |bounds, shape| {
            bounds.union(shape.visual_bounding_rect())
        })
}

pub(crate) fn music_icon_shapes(inner: egui::Rect, dark: bool) -> [egui::Shape; 5] {
    let side = inner.width().min(inner.height());
    let s = (side * 0.34).clamp(22.0, 64.0);
    let center = inner.center() - egui::vec2(0.0, side * 0.05);
    let color = if dark {
        egui::Color32::from_rgb(150, 182, 222)
    } else {
        egui::Color32::from_rgb(70, 112, 162)
    };
    let head_r = s * 0.22;
    let stem_h = s * 0.92;
    let gap = s * 0.72;
    let stem_w = (s * 0.07).max(1.6);
    let left_head = egui::pos2(center.x - gap * 0.5, center.y + stem_h * 0.32);
    let right_head = egui::pos2(center.x + gap * 0.5, center.y + stem_h * 0.32);
    let left_stem_x = left_head.x + head_r * 0.9;
    let right_stem_x = right_head.x + head_r * 0.9;
    let stem_top_y = left_head.y - stem_h;
    // 符幹 (符頭の右端から上へ)
    [
        egui::Shape::line_segment(
            [
                egui::pos2(left_stem_x, left_head.y),
                egui::pos2(left_stem_x, stem_top_y),
            ],
            egui::Stroke::new(stem_w, color),
        ),
        egui::Shape::line_segment(
            [
                egui::pos2(right_stem_x, right_head.y),
                egui::pos2(right_stem_x, stem_top_y),
            ],
            egui::Stroke::new(stem_w, color),
        ),
        // 連桁 (2 本の符幹の上端をつなぐ太線)
        egui::Shape::line_segment(
            [
                egui::pos2(left_stem_x - stem_w * 0.5, stem_top_y),
                egui::pos2(right_stem_x + stem_w * 0.5, stem_top_y),
            ],
            egui::Stroke::new(stem_w * 1.9, color),
        ),
        // 符頭
        egui::Shape::circle_filled(left_head, head_r, color),
        egui::Shape::circle_filled(right_head, head_r, color),
    ]
}

/// フルスクリーン右パネル共通の ★ レーティング行を描く (画像 / 動画 / 音声で共有)。
///
/// クリックされたら**解決済みの新しい値**を `Some` で返す: 現在値と同じ★を再クリックした
/// 場合は 0 (解除)、それ以外はクリックした★の数。呼び出し側はその値を保存経路
/// (`set_rating` / `NativeOverlayCommand::SetRating` 等) に流すだけでよい。★ は Yu Gothic に
/// 含まれフォント安全 (グリッドセルでも使用、CLAUDE.md グリフポリシー)。
pub fn draw_rating_stars(ui: &mut egui::Ui, current: u8) -> Option<u8> {
    let mut result: Option<u8> = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for star in 1..=5u8 {
            let filled = star <= current;
            let color = if filled {
                egui::Color32::from_rgb(255, 205, 70)
            } else {
                egui::Color32::from_gray(96)
            };
            // Label はクリック可能にしてもホバー時に I 字 (テキスト) カーソルになるため、
            // クリックできる★であることが分かるよう PointingHand を明示する。
            let resp = ui
                .add(
                    egui::Label::new(egui::RichText::new("★").color(color).size(20.0))
                        .sense(egui::Sense::click()),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if resp.clicked() {
                result = Some(if star == current { 0 } else { star });
            }
        }
    });
    result
}

/// Background color for a typed format badge.
///
/// Keep this mapping independent from the displayed label: archive labels are extensible and the
/// fixed video label is a media-type marker rather than an extension.
pub fn format_badge_background(
    kind: crate::thumb_overlay_layout::FormatBadgeKind,
) -> egui::Color32 {
    use crate::thumb_overlay_layout::FormatBadgeKind;
    match kind {
        FormatBadgeKind::Zip => egui::Color32::from_rgba_unmultiplied(30, 80, 160, 200),
        FormatBadgeKind::Pdf => egui::Color32::from_rgba_unmultiplied(180, 30, 30, 200),
        FormatBadgeKind::Archive => egui::Color32::from_rgba_unmultiplied(200, 110, 20, 200),
        FormatBadgeKind::Audio => egui::Color32::from_rgba_unmultiplied(95, 75, 160, 200),
        FormatBadgeKind::Video => egui::Color32::from_rgba_unmultiplied(20, 135, 145, 200),
    }
}

/// Draw a pre-laid-out ZIP/PDF/converted-archive/video format badge.
pub fn draw_overlay_format_badge(
    painter: &egui::Painter,
    placement: &crate::thumb_overlay_layout::BadgePlacement,
    kind: crate::thumb_overlay_layout::FormatBadgeKind,
) {
    painter.rect_filled(placement.rect, 3.0, format_badge_background(kind));
    draw_badge_text(painter, placement, egui::Color32::WHITE);
}

/// Draw a pre-laid-out folder-name badge with its dedicated compact style.
pub fn draw_overlay_folder_badge(
    painter: &egui::Painter,
    placement: &crate::thumb_overlay_layout::BadgePlacement,
) {
    painter.rect_filled(
        placement.rect,
        3.0,
        egui::Color32::from_rgba_unmultiplied(40, 130, 60, 200),
    );
    draw_badge_text(painter, placement, egui::Color32::WHITE);
}

pub fn draw_overlay_rating_badge(
    painter: &egui::Painter,
    placement: &crate::thumb_overlay_layout::BadgePlacement,
    is_container: bool,
) {
    let color = if is_container {
        egui::Color32::from_rgb(180, 220, 255)
    } else {
        egui::Color32::from_rgb(255, 215, 50)
    };
    painter.rect_filled(
        placement.rect,
        3.0,
        egui::Color32::from_rgba_unmultiplied(0, 0, 0, 150),
    );
    draw_badge_text(painter, placement, color);
}

pub fn draw_overlay_edit_badge(
    painter: &egui::Painter,
    placement: &crate::thumb_overlay_layout::BadgePlacement,
    kind: crate::thumb_overlay_layout::EditBadgeKind,
) {
    use crate::thumb_overlay_layout::EditBadgeKind;
    let (bg, fg) = match kind {
        EditBadgeKind::PageOverride => {
            (egui::Color32::from_rgb(50, 120, 220), egui::Color32::WHITE)
        }
        EditBadgeKind::LocalAdjust => (egui::Color32::from_rgb(60, 150, 130), egui::Color32::WHITE),
        EditBadgeKind::Mask => (egui::Color32::from_rgb(200, 80, 40), egui::Color32::WHITE),
        EditBadgeKind::Conceal => (egui::Color32::from_rgb(153, 102, 204), egui::Color32::WHITE),
        EditBadgeKind::Comic => (egui::Color32::from_rgb(210, 90, 160), egui::Color32::WHITE),
        EditBadgeKind::Crop => (egui::Color32::from_rgb(35, 145, 180), egui::Color32::WHITE),
        EditBadgeKind::Pin => (
            egui::Color32::from_rgb(230, 180, 90),
            egui::Color32::from_rgb(60, 40, 10),
        ),
    };
    painter.rect_filled(placement.rect, 3.0, bg);
    draw_badge_text(painter, placement, fg);
}

/// Count of additional edit markers that cannot fit in the cell's top lane.
pub fn draw_overlay_edit_overflow_badge(
    painter: &egui::Painter,
    placement: &crate::thumb_overlay_layout::BadgePlacement,
) {
    painter.rect_filled(placement.rect, 3.0, egui::Color32::from_rgb(80, 90, 100));
    draw_badge_text(painter, placement, egui::Color32::WHITE);
}

pub fn draw_overlay_tag_badge(
    painter: &egui::Painter,
    placement: &crate::thumb_overlay_layout::BadgePlacement,
) {
    let color = egui::Color32::from_rgb(180, 255, 180);
    painter.rect_filled(
        placement.rect,
        3.0,
        egui::Color32::from_rgba_unmultiplied(0, 40, 20, 170),
    );
    draw_badge_text(painter, placement, color);
}

pub fn draw_overlay_upscaled_video_badge(
    painter: &egui::Painter,
    placement: &crate::thumb_overlay_layout::BadgePlacement,
) {
    painter.rect_filled(
        placement.rect,
        3.0,
        egui::Color32::from_rgba_unmultiplied(20, 120, 130, 215),
    );
    draw_badge_text(painter, placement, egui::Color32::WHITE);
}

/// Media length stays legible over bright and dark thumbnail content in either theme.
pub fn draw_overlay_media_duration_badge(
    painter: &egui::Painter,
    placement: &crate::thumb_overlay_layout::BadgePlacement,
) {
    painter.rect_filled(placement.rect, 3.0, egui::Color32::from_black_alpha(190));
    draw_badge_text(painter, placement, egui::Color32::WHITE);
}

pub fn draw_overlay_bookmark_time_badge(
    painter: &egui::Painter,
    placement: &crate::thumb_overlay_layout::BadgePlacement,
    missing: bool,
) {
    let fill = if missing {
        egui::Color32::from_rgb(180, 70, 50)
    } else {
        egui::Color32::from_black_alpha(190)
    };
    painter.rect_filled(placement.rect, 4.0, fill);
    draw_badge_text(painter, placement, egui::Color32::WHITE);
}

pub fn draw_overlay_bookmark_title_badge(
    painter: &egui::Painter,
    title: &crate::thumb_overlay_layout::BadgePlacement,
) {
    let galley = painter.layout_no_wrap(
        title.text.clone(),
        thumbnail_badge_font(title.style),
        egui::Color32::WHITE,
    );
    painter.rect_filled(title.rect, 4.0, egui::Color32::from_black_alpha(190));
    painter.galley(
        title.rect.center() - galley.size() * 0.5,
        galley,
        egui::Color32::WHITE,
    );
}

/// 統計ダイアログのヒストグラムを ASCII バー + 件数で描画する。
/// `label_fn` がバケットインデックスから左端ラベルを返す。
/// 統計ダイアログ用: ヒストグラムを egui::Grid で描画する。
///
/// 各バケットを「ラベル | バー | 件数」の 3 列グリッドで表示。
/// `avg_times` が Some のとき、4 列目に平均ロード時間を表示する。
pub fn draw_histogram(
    ui: &mut egui::Ui,
    hist: &[u64],
    label_fn: impl Fn(usize) -> String,
    avg_times: Option<&[f64]>,
) {
    const MAX_BAR_WIDTH: usize = 24;
    let max_count = hist.iter().copied().max().unwrap_or(0);
    if max_count == 0 {
        ui.label("  (データなし)");
        return;
    }

    let mono = egui::FontId::monospace(12.0);
    egui::Grid::new(ui.next_auto_id())
        .spacing([4.0, 1.0])
        .show(ui, |ui| {
            for (bucket, &count) in hist.iter().enumerate() {
                // ラベル (右寄せ)
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(egui::RichText::new(label_fn(bucket)).font(mono.clone()));
                });
                // バー
                let bar_len = ((count as f64 / max_count as f64) * MAX_BAR_WIDTH as f64) as usize;
                let bar: String = "\u{2588}".repeat(bar_len);
                ui.label(
                    egui::RichText::new(format!(
                        "{bar:<MAX_BAR_WIDTH$}",
                        MAX_BAR_WIDTH = MAX_BAR_WIDTH
                    ))
                    .font(mono.clone())
                    .color(egui::Color32::from_rgb(80, 140, 220)),
                );
                // 件数 (右寄せ)
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(egui::RichText::new(format_count(count)).font(mono.clone()));
                });
                // 平均時間 (オプション)
                if let Some(times) = avg_times {
                    let avg = if count > 0 {
                        times.get(bucket).copied().unwrap_or(0.0) / count as f64
                    } else {
                        0.0
                    };
                    let text = if count > 0 {
                        format!("({:.0} ms)", avg)
                    } else {
                        String::new()
                    };
                    ui.label(egui::RichText::new(text).font(mono.clone()).weak());
                }
                ui.end_row();
            }
        });
}

/// 統計ダイアログ用: フォーマット別件数を egui::Grid で描画する。
///
/// 各行を「ラベル | バー | 件数 | 平均時間」の 4 列グリッドで表示。
pub fn draw_format_rows(ui: &mut egui::Ui, rows: &[(&str, u64, f64)]) {
    const MAX_BAR_WIDTH: usize = 24;
    let max_count = rows.iter().map(|(_, c, _)| *c).max().unwrap_or(0);
    if max_count == 0 {
        ui.label("  (データなし)");
        return;
    }
    let mono = egui::FontId::monospace(12.0);
    egui::Grid::new(ui.next_auto_id())
        .spacing([4.0, 1.0])
        .show(ui, |ui| {
            for (label, count, total_time) in rows {
                // ラベル
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(egui::RichText::new(*label).font(mono.clone()));
                });
                // バー
                let bar_len = ((*count as f64 / max_count as f64) * MAX_BAR_WIDTH as f64) as usize;
                let bar: String = "\u{2588}".repeat(bar_len);
                ui.label(
                    egui::RichText::new(format!(
                        "{bar:<MAX_BAR_WIDTH$}",
                        MAX_BAR_WIDTH = MAX_BAR_WIDTH
                    ))
                    .font(mono.clone())
                    .color(egui::Color32::from_rgb(80, 140, 220)),
                );
                // 件数
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(egui::RichText::new(format_count(*count)).font(mono.clone()));
                });
                // 平均時間
                let avg_text = if *count > 0 {
                    format!("({:.0} ms)", total_time / *count as f64)
                } else {
                    String::new()
                };
                ui.label(egui::RichText::new(avg_text).font(mono.clone()).weak());
                ui.end_row();
            }
        });
}

// -----------------------------------------------------------------------
// アイテムナビゲーション
// -----------------------------------------------------------------------

/// One-based position in the supplied page order, shared by labels and bookmark hints.
pub(crate) fn image_reading_position(image_indices: &[usize], idx: usize) -> Option<usize> {
    image_indices
        .iter()
        .position(|&image_idx| image_idx == idx)
        .map(|pos| pos + 1)
}

/// `display_order` の中から、連結読み・ページジャンプ・スライドショーで使う
/// 静止画ページ (通常画像 + ZIP 画像 + PDF ページ) の item index を返す。
///
/// 呼び出し側で raw item index 順を組み直さず、フィルタ・詳細ソート適用後の
/// `display_order` をそのまま共有すること。
pub fn still_image_display_indices(items: &[GridItem], display_order: &[usize]) -> Vec<usize> {
    crate::app::measure_nav_helper(
        crate::app::NavHelperPerfKind::StillImageDisplayIndices,
        || {
            #[cfg(test)]
            STILL_IMAGE_DISPLAY_INDICES_BUILD_COUNT
                .set(STILL_IMAGE_DISPLAY_INDICES_BUILD_COUNT.get() + 1);
            display_order
                .iter()
                .copied()
                .filter(|&i| {
                    items
                        .get(i)
                        .is_some_and(|item| is_counted_page(item, false))
                })
                .collect()
        },
    )
}

/// Shared eligibility for page numbers and page-history contexts.
pub(crate) fn is_counted_page(item: &GridItem, is_compiled_book: bool) -> bool {
    item.has_page_data() || (is_compiled_book && matches!(item, GridItem::Video(_)))
}

/// Page-number order: compiled books count images and videos; other contexts retain
/// their still-image numbering. Navigation continues to use the still-image order.
pub(crate) fn counted_page_display_indices(
    items: &[GridItem],
    display_order: &[usize],
    is_compiled_book: bool,
) -> Vec<usize> {
    if !is_compiled_book {
        return still_image_display_indices(items, display_order);
    }
    display_order
        .iter()
        .copied()
        .filter(|&idx| {
            items
                .get(idx)
                .is_some_and(|item| is_counted_page(item, is_compiled_book))
        })
        .collect()
}

#[cfg(test)]
std::thread_local! {
    static STILL_IMAGE_DISPLAY_INDICES_BUILD_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn reset_still_image_display_indices_build_count_for_test() {
    STILL_IMAGE_DISPLAY_INDICES_BUILD_COUNT.set(0);
}

#[cfg(test)]
pub(crate) fn still_image_display_indices_build_count_for_test() -> usize {
    STILL_IMAGE_DISPLAY_INDICES_BUILD_COUNT.get()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AdjacentStep {
    pub(crate) idx: usize,
    pub(crate) wrapped: bool,
}

/// Manual navigation alone may cross the ends of the owning context's order.
/// Keep the non-wrapping helper unchanged for automatic navigation and prefetch.
pub(crate) fn adjacent_idx_in_order_wrapping(
    nav_indices: &[usize],
    current: usize,
    delta: i32,
    wrap: bool,
) -> Option<AdjacentStep> {
    if let Some(idx) = adjacent_idx_in_order(nav_indices, current, delta) {
        return Some(AdjacentStep {
            idx,
            wrapped: false,
        });
    }
    if !wrap || delta == 0 || nav_indices.len() <= 1 {
        return None;
    }
    // An absent current has no defined position in this order; preserve the
    // existing fallback rather than inventing a wrap from a different context.
    let position = nav_indices.iter().position(|&idx| idx == current)?;
    let idx = if delta > 0 && position == nav_indices.len() - 1 {
        *nav_indices.first()?
    } else if delta < 0 && position == 0 {
        *nav_indices.last()?
    } else {
        return None;
    };
    (idx != current).then_some(AdjacentStep { idx, wrapped: true })
}

pub(crate) fn adjacent_idx_in_order(
    nav_indices: &[usize],
    current: usize,
    delta: i32,
) -> Option<usize> {
    if nav_indices.is_empty() {
        return None;
    }
    if let Some(pos) = nav_indices.iter().position(|&i| i == current) {
        let new_pos = (pos as i32 + delta).clamp(0, nav_indices.len() as i32 - 1) as usize;
        if new_pos == pos {
            None
        } else {
            Some(nav_indices[new_pos])
        }
    } else if delta > 0 {
        nav_indices.iter().copied().filter(|&i| i > current).min()
    } else if delta < 0 {
        nav_indices.iter().copied().filter(|&i| i < current).max()
    } else {
        None
    }
}

/// items の中で current から delta 分（±1）移動した「表示可能」アイテム
/// (画像 + 動画 + 音声 + ZIP 画像 + PDF ページ) の item index を返す。
/// 境界では None を返す（ラップアラウンドなし）。
/// `display_order` (フィルタ適用済み・詳細ソート適用済み) の中からナビゲーション可能な
/// 前後のアイテムインデックスを返す。
pub fn adjacent_navigable_idx(
    items: &[GridItem],
    display_order: &[usize],
    current: usize,
    delta: i32,
) -> Option<usize> {
    // display_order の中でナビゲーション可能なもの (画像・動画・音声・セパレータ)。
    // 音声 (Audio) は「映像なし動画」として動画と同じ前/次項目ナビの対象にする
    // (plain ↓↑ = VideoNextFile/PrevFile で移動、2026-07-03 実機FB)。スライドショー送り
    // (adjacent_slideshow_idx) と Home/End ページジャンプ (page_jump_nav_indices) は
    // 別フィルタで Audio を除外済み (音声はスライドショー/ページ送り対象外)。
    let nav_indices: Vec<usize> = display_order
        .iter()
        .copied()
        .filter(|&i| {
            matches!(
                items.get(i),
                Some(GridItem::Image(_))
                    | Some(GridItem::Video(_))
                    | Some(GridItem::Audio(_))
                    | Some(GridItem::ZipImage { .. })
                    | Some(GridItem::PdfPage { .. })
            )
        })
        .collect();
    adjacent_idx_in_order(&nav_indices, current, delta)
}

/// フルスクリーンのページ移動で使う隣接探索。
///
/// ページ単位表示では動画・音声を含む従来の item 移動を保つ。連結読みは静止画だけを
/// 仮想配置するため、横断方向の item 移動も同じ静止画表示順を使う。
pub fn adjacent_page_navigation_idx(
    items: &[GridItem],
    display_order: &[usize],
    current: usize,
    delta: i32,
    continuous_reading: bool,
) -> Option<usize> {
    if continuous_reading {
        let image_indices = still_image_display_indices(items, display_order);
        adjacent_idx_in_order(&image_indices, current, delta)
    } else {
        adjacent_navigable_idx(items, display_order, current, delta)
    }
}

pub(crate) fn adjacent_page_navigation_idx_wrapping(
    items: &[GridItem],
    display_order: &[usize],
    current: usize,
    delta: i32,
    continuous_reading: bool,
    wrap: bool,
) -> Option<AdjacentStep> {
    let nav = if continuous_reading {
        still_image_display_indices(items, display_order)
    } else {
        display_order
            .iter()
            .copied()
            .filter(|&idx| {
                matches!(
                    items.get(idx),
                    Some(
                        GridItem::Image(_)
                            | GridItem::Video(_)
                            | GridItem::Audio(_)
                            | GridItem::ZipImage { .. }
                            | GridItem::PdfPage { .. }
                    )
                )
            })
            .collect()
    };
    adjacent_idx_in_order_wrapping(&nav, current, delta, wrap)
}

fn page_jump_nav_indices(items: &[GridItem], display_order: &[usize]) -> Vec<usize> {
    still_image_display_indices(items, display_order)
}

fn jump_page_idx_from_nav_indices(
    nav_indices: &[usize],
    current: usize,
    step: usize,
    forward: bool,
) -> Option<usize> {
    if nav_indices.is_empty() {
        return None;
    }
    let step = step.max(1);
    if let Some(pos) = nav_indices.iter().position(|&i| i == current) {
        let target_pos = if forward {
            pos.saturating_add(step).min(nav_indices.len() - 1)
        } else {
            pos.saturating_sub(step)
        };
        if target_pos == pos {
            None
        } else {
            Some(nav_indices[target_pos])
        }
    } else if forward {
        nav_indices.iter().copied().filter(|&i| i > current).min()
    } else {
        nav_indices.iter().copied().filter(|&i| i < current).max()
    }
}

/// ページ総数と比率から、割合ジャンプで使うページ数を返す。
/// 端数は切り上げ、薄い本でも最低 1 ページは進む。
pub fn percent_jump_page_step(total_pages: usize, percent: u32) -> usize {
    if total_pages == 0 {
        return 1;
    }
    let percent = percent.max(1) as usize;
    (total_pages * percent).div_ceil(100).max(1)
}

/// items の中で current から `step` 件ぶん前後へ移動した画像ページ
/// (通常画像 + ZIP 画像 + PDF ページ) の item index を返す。
pub fn fixed_jump_page_idx(
    items: &[GridItem],
    display_order: &[usize],
    current: usize,
    step: usize,
    forward: bool,
) -> Option<usize> {
    let nav_indices = page_jump_nav_indices(items, display_order);
    jump_page_idx_from_nav_indices(&nav_indices, current, step, forward)
}

/// 設定に応じた大きめジャンプの target を返す。
pub fn large_jump_page_idx(
    items: &[GridItem],
    display_order: &[usize],
    current: usize,
    mode: crate::settings::FullscreenJumpMode,
    percent: u32,
    fixed_count: usize,
    min_step: usize,
    forward: bool,
) -> Option<usize> {
    let nav_indices = page_jump_nav_indices(items, display_order);
    large_jump_page_idx_from_nav_indices(
        &nav_indices,
        current,
        mode,
        percent,
        fixed_count,
        min_step,
        forward,
    )
}

pub(crate) fn large_jump_page_idx_from_nav_indices(
    nav_indices: &[usize],
    current: usize,
    mode: crate::settings::FullscreenJumpMode,
    percent: u32,
    fixed_count: usize,
    min_step: usize,
    forward: bool,
) -> Option<usize> {
    let step = match mode {
        crate::settings::FullscreenJumpMode::Percent => {
            percent_jump_page_step(nav_indices.len(), percent)
        }
        crate::settings::FullscreenJumpMode::FixedPages => fixed_count.max(1),
    }
    .max(min_step.max(1));
    jump_page_idx_from_nav_indices(&nav_indices, current, step, forward)
}

/// スライドショー送り用の隣接探索。`adjacent_navigable_idx` と同じだが
/// **`GridItem::Video` を除外**する (スライドショー中は動画をスキップして継続するため)。
/// 境界では None を返す (ラップアラウンドなし)。
pub fn adjacent_slideshow_idx(
    items: &[GridItem],
    display_order: &[usize],
    current: usize,
    delta: i32,
) -> Option<usize> {
    let nav_indices = still_image_display_indices(items, display_order);
    adjacent_idx_in_order(&nav_indices, current, delta)
}

/// スライドショーの折り返し / 先頭着地用に、`display_order` の中で先頭の
/// 静止画系アイテム (Image / ZipImage / PdfPage、Video は除外) を返す。
pub fn first_slideshow_still_idx(items: &[GridItem], display_order: &[usize]) -> Option<usize> {
    display_order.iter().copied().find(|&i| {
        matches!(
            items.get(i),
            Some(GridItem::Image(_))
                | Some(GridItem::ZipImage { .. })
                | Some(GridItem::PdfPage { .. })
        )
    })
}

/// `display_order` の中の「ナビゲーション可能」なアイテム列から、
/// 末尾 (`last=true`) または先頭 (`last=false`) の item index を返す。
/// `adjacent_navigable_idx` と同じフィルタを適用する。
pub fn boundary_navigable_idx(
    items: &[GridItem],
    display_order: &[usize],
    last: bool,
) -> Option<usize> {
    let mut iter = display_order.iter().copied().filter(|&i| {
        matches!(
            items.get(i),
            Some(GridItem::Image(_))
                | Some(GridItem::Video(_))
                | Some(GridItem::ZipImage { .. })
                | Some(GridItem::PdfPage { .. })
        )
    });
    if last { iter.last() } else { iter.next() }
}

/// Home / End によるフルスクリーン内の端ジャンプ先を返す。
/// 連結読みでは実際の連結ページ列の端、ページ単位表示では従来の混合メディア列の端を使う。
pub fn boundary_page_navigation_idx(
    items: &[GridItem],
    display_order: &[usize],
    last: bool,
    continuous_reading: bool,
) -> Option<usize> {
    if continuous_reading {
        let image_indices = still_image_display_indices(items, display_order);
        if last {
            image_indices.last().copied()
        } else {
            image_indices.first().copied()
        }
    } else {
        boundary_navigable_idx(items, display_order, last)
    }
}

// -----------------------------------------------------------------------
// 外部連携
// -----------------------------------------------------------------------

/// パスに関連付けられたデフォルトアプリケーションで開く (動画は外部プレイヤー、
/// ディレクトリは Explorer)。
///
/// worker 内で `opener::open` 経由で Windows の `ShellExecuteW` を呼ぶ。パスは
/// `lpFile` に wide-string データとして渡るので、`cmd /c start ...` のように
/// シェルメタ文字 (`&` `^` `|` `"` 等) を含むファイル名がコマンドとして解釈される
/// ことはない。`cmd.exe` のコンソールウィンドウも出ない。
///
/// セキュリティ: ファイル名は信頼境界の外なので、シェル経由で起動してはならない。
pub fn open_external_player(path: &Path) {
    crate::logger::log(format!("open_external_player: {}", path.display()));
    let _ = crate::external_links::spawn_open(
        crate::external_links::OpenTarget::Player(path.to_path_buf()),
        None,
    );
}

/// Windows のゴミ箱を Explorer で開く。
///
/// 固定の Shell namespace URI だけを渡し、ユーザー由来のパスは扱わない。
pub fn open_recycle_bin_async() {
    let spawn_result = std::thread::Builder::new()
        .name("open-recycle-bin".into())
        .spawn(|| {
            #[cfg(windows)]
            {
                const RECYCLE_BIN_SHELL_URI: &str = "shell:RecycleBinFolder";
                crate::logger::log("open_recycle_bin: shell:RecycleBinFolder");
                if let Err(err) = std::process::Command::new("explorer.exe")
                    .arg(RECYCLE_BIN_SHELL_URI)
                    .spawn()
                {
                    crate::logger::log(format!("open_recycle_bin failed: {err}"));
                }
            }
            #[cfg(not(windows))]
            {
                crate::logger::log("open_recycle_bin is only supported on Windows");
            }
        });
    if let Err(err) = spawn_result {
        crate::logger::log(format!("open_recycle_bin worker start failed: {err}"));
    }
}

/// URL をデフォルトブラウザで開く。
pub fn open_url(url: &str) {
    crate::logger::log(format!("open_url: {url}"));
    let _ = crate::external_links::open_url(url);
}

/// オンラインマニュアルの URL を作る。
pub fn manual_url(page: &str, anchor: Option<&str>) -> String {
    let mut url = format!(
        "https://www.mikage.to/mimageviewer/manual/{page}?version={}",
        env!("CARGO_PKG_VERSION"),
    );
    if let Some(anchor) = anchor {
        url.push('#');
        url.push_str(anchor);
    }
    url
}

// -----------------------------------------------------------------------
// Ctrl+G 結果コンテナ: 階層パス表示
// -----------------------------------------------------------------------

/// パス文字列を `/` と `\` の両方で分割し、空要素を落としたコンポーネント列を返す。
/// ドライブ文字 (`c:`) は 1 コンポーネントとして保持する。
pub fn split_path_components(path_str: &str) -> Vec<&str> {
    path_str
        .split(['/', '\\'])
        .filter(|s| !s.is_empty())
        .collect()
}

/// `rect` の中央に階層パスを描画する。
///
/// フィット戦略:
/// 1. max_font→min_font を 1pt 刻みで shrink (width/height 両方を満たす font を探す)
/// 2. min_font でも溢れたら先頭コンポーネントを 1 個ずつ削り、先頭行に `…` を置く
/// 3. 末端 1 行すら入らない場合はそのまま描画してはみ出しを許容する
pub fn draw_path_hierarchy(
    painter: &egui::Painter,
    rect: egui::Rect,
    components: &[&str],
    color: egui::Color32,
    max_font: f32,
    min_font: f32,
) {
    let galley = layout_path_hierarchy(painter, components, color, rect.size(), max_font, min_font);
    let gs = galley.size();
    let pos = egui::pos2(
        rect.center().x - gs.x * 0.5,
        rect.min.y + ((rect.height() - gs.y).max(0.0)) * 0.5,
    );
    painter.galley(pos, galley, color);
}

/// `draw_path_hierarchy` のレイアウト部分だけを返す (位置決め / 描画は呼び出し側)。
/// 単体テストしやすいように分離してある。
pub(crate) fn layout_path_hierarchy(
    painter: &egui::Painter,
    components: &[&str],
    color: egui::Color32,
    max_size: egui::Vec2,
    max_font: f32,
    min_font: f32,
) -> std::sync::Arc<egui::Galley> {
    if components.is_empty() {
        return painter.layout_no_wrap(String::new(), egui::FontId::proportional(min_font), color);
    }
    // Phase 1: 全コンポーネントで font を max→min へ shrink。
    // 深いパスで max_font が確実に縦にはみ出す場合、高さベースで推定した上限まで
    // 一気に落として Phase 1 ループの空振りを避ける (層 6+ で効いてくる)。
    const LINE_H_RATIO: f32 = 1.3;
    let height_fit_font = (max_size.y / (components.len() as f32 * LINE_H_RATIO)).floor();
    let start_font = max_font.min(height_fit_font).max(min_font);

    let full = components.join("\n");
    let mut font = start_font;
    while font >= min_font {
        let galley = painter.layout_no_wrap(full.clone(), egui::FontId::proportional(font), color);
        if galley.size().x <= max_size.x && galley.size().y <= max_size.y {
            return galley;
        }
        font -= 1.0;
    }
    // Phase 2: min_font で先頭から削る (末端優先、先頭行は ellipsis)
    for start in 1..components.len() {
        let mut lines: Vec<&str> = Vec::with_capacity(components.len() - start + 1);
        lines.push("…");
        lines.extend_from_slice(&components[start..]);
        let galley = painter.layout_no_wrap(
            lines.join("\n"),
            egui::FontId::proportional(min_font),
            color,
        );
        if galley.size().x <= max_size.x && galley.size().y <= max_size.y {
            return galley;
        }
    }
    // Phase 3: 末端 1 行のみ (components は上で非空を確認済み)
    // 末端名自体が長い PDF/ZIP 名のとき、min_font no-wrap だとセル幅を超えて
    // 隣セル / バッジに重なるので、頭側を `…` で省略して max_size.x に収める。
    let tail = *components.last().expect("components is non-empty above");
    layout_path_tail_elided(
        painter,
        tail,
        egui::FontId::proportional(min_font),
        color,
        max_size.x,
    )
}

// -----------------------------------------------------------------------
// 1 行パス表示 (末端優先でヘッド側に … を付けて縮める)
// -----------------------------------------------------------------------

/// `text` を 1 行でレイアウトし、`max_width` を超える場合は先頭側を 1 文字ずつ削って
/// `…` プレフィクスを付ける。ファイル名 (末端) を優先して残す用途 (フルスクリーン
/// 読込中インジケータでどのファイルを読み込んでいるか見せるとき等)。
pub fn layout_path_tail_elided(
    painter: &egui::Painter,
    text: &str,
    font: egui::FontId,
    color: egui::Color32,
    max_width: f32,
) -> std::sync::Arc<egui::Galley> {
    let full = painter.layout_no_wrap(text.to_string(), font.clone(), color);
    if full.size().x <= max_width {
        return full;
    }
    let chars: Vec<char> = text.chars().collect();
    // `…<tail>` が収まる drop 数を二分探索 (線形だと長いパスで layout_no_wrap が O(n) 呼ばれる)。
    let (mut lo, mut hi) = (1usize, chars.len());
    while lo < hi {
        let mid = (lo + hi) / 2;
        let candidate: String = std::iter::once('…')
            .chain(chars[mid..].iter().copied())
            .collect();
        let galley = painter.layout_no_wrap(candidate, font.clone(), color);
        if galley.size().x <= max_width {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    if lo >= chars.len() {
        return painter.layout_no_wrap("…".to_string(), font, color);
    }
    let candidate: String = std::iter::once('…')
        .chain(chars[lo..].iter().copied())
        .collect();
    painter.layout_no_wrap(candidate, font, color)
}

/// 中央に水平整列した 1 行ラベルを `rect` 内に描画する。はみ出す場合は頭側を `…` で削る。
/// 用途はフルスクリーン読込中プレースホルダ直下のファイルパス表示。
/// `text` が空なら何もしない。
///
/// - `anchor_y`: テキストベースの基準 y 座標 (このラインを top にしてラベルを置く)
/// - `h_padding`: rect 左右端から確保する水平マージン
pub fn draw_centered_elided_label(
    painter: &egui::Painter,
    rect: egui::Rect,
    text: &str,
    font_size: f32,
    color: egui::Color32,
    anchor_y: f32,
    h_padding: f32,
) {
    if text.is_empty() {
        return;
    }
    let max_w = (rect.width() - h_padding * 2.0).max(40.0);
    let galley = layout_path_tail_elided(
        painter,
        text,
        egui::FontId::proportional(font_size),
        color,
        max_w,
    );
    let gs = galley.size();
    let pos = egui::pos2(rect.center().x - gs.x * 0.5, anchor_y);
    painter.galley(pos, galley, color);
}

// -----------------------------------------------------------------------
// テスト
// -----------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_popup_keeps_existing_background_parent_when_export_opens() {
        let ctx = egui::Context::default();
        let background = egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("background_controls"),
        );
        let window = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("export_window"));
        let popup = egui::Id::unique("background_speed_popup");
        let popup_layer = egui::LayerId::new(egui::Order::Foreground, popup);
        for pass in 0..5 {
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 600.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    // Production order: draw the background and register its
                    // popup before drawing the newly requested export window.
                    egui::Area::new(background.id)
                        .order(background.order)
                        .fixed_pos(egui::pos2(20.0, 20.0))
                        .show(ui.ctx(), |ui| {
                            let response = ui.button("Speed");
                            if pass == 1 {
                                egui::Popup::open_id(ui.ctx(), popup);
                            }
                            let shown = egui::Popup::menu(&response).id(popup).show(|ui| {
                                let _ = ui.button("12 fps");
                            });
                            if shown.is_some() {
                                ui.ctx().set_sublayer(background, popup_layer);
                            }
                        });
                    if pass >= 2 {
                        egui::Area::new(window.id)
                            .order(window.order)
                            .fixed_pos(egui::pos2(200.0, 100.0))
                            .show(ui.ctx(), |ui| {
                                ui.label("Export settings");
                            });
                        assert_eq!(
                            egui::Popup::current_open_id_for(&ctx, ctx.viewport_id()),
                            Some(popup)
                        );
                        own_window_popup(&ctx, window);
                        // Checking both child sets before end_pass is independent
                        // of HashMap iteration order: the old helper adds a second
                        // parent even if parent_layer happens to return background.
                        ctx.memory(|memory| {
                            let areas = memory.areas();
                            assert_eq!(areas.parent_layer(popup_layer), Some(background));
                            assert_eq!(areas.child_layers(background).count(), 1);
                            assert_eq!(areas.child_layers(window).count(), 0);
                        });
                    }
                },
            );
            output.drop_without_applying_deltas();
            if pass >= 2 {
                ctx.memory(|memory| {
                    let layers = memory.layer_ids().collect::<Vec<_>>();
                    let position = |layer| layers.iter().position(|id| *id == layer).unwrap();
                    assert!(position(background) < position(popup_layer));
                    assert!(position(popup_layer) < position(window));
                });
            }
        }
    }

    #[test]
    fn snapshot_texture_assets_survive_local_drop_without_name_or_context_aliasing() {
        fn harness(colors: [egui::Color32; 2]) -> egui_kittest::Harness<'static, ()> {
            crate::test_ui::builder()
                .with_size(egui::vec2(64.0, 32.0))
                .build_ui(move |ui| {
                    for (index, color) in colors.into_iter().enumerate() {
                        // Same name, distinct immutable assets. The local handle
                        // is dropped before kittest processes this pass's delta.
                        let texture = load_snapshot_texture(
                            ui.ctx(),
                            "same-fixture-name",
                            egui::ColorImage::new([4, 4], vec![color; 16]),
                            egui::TextureOptions::NEAREST,
                        );
                        let x = 8.0 + 24.0 * index as f32;
                        ui.ctx()
                            .layer_painter(egui::LayerId::new(
                                egui::Order::Foreground,
                                egui::Id::unique("fixture-assets"),
                            ))
                            .image(
                                texture.id(),
                                egui::Rect::from_min_size(
                                    egui::pos2(x, 8.0),
                                    egui::vec2(16.0, 16.0),
                                ),
                                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                                egui::Color32::WHITE,
                            );
                    }
                })
        }
        fn assert_pixels(h: &mut egui_kittest::Harness<'_, ()>, colors: [egui::Color32; 2]) {
            let image = h.render().expect("offscreen fixture readback");
            for (index, color) in colors.into_iter().enumerate() {
                assert_eq!(
                    image.get_pixel(12 + 24 * index as u32, 12).0,
                    color.to_array()
                );
            }
        }
        let first_colors = [egui::Color32::RED, egui::Color32::GREEN];
        let second_colors = [egui::Color32::BLUE, egui::Color32::YELLOW];
        let mut first = harness(first_colors);
        let mut second = harness(second_colors);
        first.run();
        second.run();
        let allocated = first.ctx.tex_manager().read().num_allocated();
        first.run_steps(6);
        assert_eq!(
            first.ctx.tex_manager().read().num_allocated(),
            allocated,
            "repeated passes reuse the same fixture assets"
        );
        assert_pixels(&mut first, first_colors);
        assert_pixels(&mut second, second_colors);
        drop(first);
        second.run_steps(2);
        assert_pixels(&mut second, second_colors);
    }

    #[test]
    fn typed_format_badge_colors_preserve_archives_and_distinguish_video() {
        use crate::thumb_overlay_layout::FormatBadgeKind;

        assert_eq!(
            format_badge_background(FormatBadgeKind::Zip),
            egui::Color32::from_rgba_unmultiplied(30, 80, 160, 200)
        );
        assert_eq!(
            format_badge_background(FormatBadgeKind::Pdf),
            egui::Color32::from_rgba_unmultiplied(180, 30, 30, 200)
        );
        assert_eq!(
            format_badge_background(FormatBadgeKind::Archive),
            egui::Color32::from_rgba_unmultiplied(200, 110, 20, 200)
        );
        assert_ne!(
            format_badge_background(FormatBadgeKind::Video),
            format_badge_background(FormatBadgeKind::Archive)
        );
        assert_eq!(
            format_badge_background(FormatBadgeKind::Video),
            egui::Color32::from_rgba_unmultiplied(20, 135, 145, 200)
        );
    }

    #[test]
    fn egui037_wheel_brush_radius_consumes_only_its_modifier_route() {
        let ctx = egui::Context::default();
        let wheel = |modifiers, phase| egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, 1.0),
            modifiers,
            phase,
            source: egui::MouseWheelSource::Unknown,
        };
        let mut radius = 20.0;
        let mut applied = None;
        let mut remaining = Vec::new();
        ctx.run_pass(
            egui::RawInput {
                events: vec![
                    wheel(egui::Modifiers::NONE, egui::TouchPhase::Move),
                    wheel(egui::Modifiers::SHIFT, egui::TouchPhase::Move),
                    wheel(egui::Modifiers::CTRL, egui::TouchPhase::Move),
                    wheel(egui::Modifiers::SHIFT, egui::TouchPhase::End),
                ],
                ..Default::default()
            },
            |ctx| {
                applied = apply_brush_radius_wheel(ctx, Some(&mut radius), 1.0, 100.0, true);
                remaining = ctx.input(|input| {
                    input
                        .events
                        .iter()
                        .filter_map(|event| {
                            if let egui::Event::MouseWheel {
                                modifiers, phase, ..
                            } = event
                            {
                                Some((*modifiers, *phase))
                            } else {
                                None
                            }
                        })
                        .collect()
                });
            },
        )
        .drop_without_applying_deltas();
        assert_eq!(
            applied,
            Some(crate::manual_mask_tools::brush_radius_after_wheel(
                20.0, 1.0, 1.0, 100.0
            ))
        );
        assert_eq!(
            remaining,
            vec![
                (egui::Modifiers::NONE, egui::TouchPhase::Move),
                (egui::Modifiers::CTRL, egui::TouchPhase::Move),
                (egui::Modifiers::SHIFT, egui::TouchPhase::End),
            ]
        );
    }

    fn begin_wheel_pass(ctx: &egui::Context, modifiers: egui::Modifiers) {
        ctx.begin_pass(egui::RawInput {
            events: std::iter::once(egui::Event::ModifiersChanged(modifiers))
                .chain(vec![egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line,
                    delta: egui::vec2(0.0, 1.0),
                    modifiers,
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                }])
                .collect(),
            ..Default::default()
        });
    }

    fn wheel_input_remaining(ctx: &egui::Context) -> bool {
        let wheel_options = ctx.options(|o| o.input_options);
        ctx.input(|input| {
            crate::wheel_input::remaining_wheel_delta(input, wheel_options) != egui::Vec2::ZERO
                || input.smooth_scroll_delta != egui::Vec2::ZERO
                || input
                    .events
                    .iter()
                    .any(|event| matches!(event, egui::Event::MouseWheel { .. }))
        })
    }

    #[test]
    fn brush_radius_wheel_applies_then_consumes_shift_wheel() {
        let ctx = egui::Context::default();
        begin_wheel_pass(&ctx, egui::Modifiers::SHIFT);
        let mut radius = 3.0;
        let applied = apply_brush_radius_wheel(&ctx, Some(&mut radius), 1.0, 100.0, true);
        assert_eq!(applied, Some(4.0));
        assert_eq!(radius, 4.0);
        assert!(!wheel_input_remaining(&ctx));
        let _ = ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn brush_radius_wheel_leaves_input_for_non_brush_tools() {
        let ctx = egui::Context::default();
        begin_wheel_pass(&ctx, egui::Modifiers::SHIFT);
        assert_eq!(apply_brush_radius_wheel(&ctx, None, 1.0, 100.0, true), None);
        assert!(wheel_input_remaining(&ctx));
        let _ = ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn brush_radius_wheel_leaves_input_on_panels() {
        let ctx = egui::Context::default();
        begin_wheel_pass(&ctx, egui::Modifiers::SHIFT);
        let mut radius = 3.0;
        assert_eq!(
            apply_brush_radius_wheel(&ctx, Some(&mut radius), 1.0, 100.0, false),
            None
        );
        assert_eq!(radius, 3.0);
        assert!(wheel_input_remaining(&ctx));
        let _ = ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn brush_radius_wheel_requires_exact_shift_modifier() {
        for modifiers in [
            egui::Modifiers::NONE,
            egui::Modifiers::SHIFT | egui::Modifiers::CTRL,
        ] {
            let ctx = egui::Context::default();
            begin_wheel_pass(&ctx, modifiers);
            let mut radius = 3.0;
            assert_eq!(
                apply_brush_radius_wheel(&ctx, Some(&mut radius), 1.0, 100.0, true),
                None
            );
            assert_eq!(radius, 3.0);
            assert!(wheel_input_remaining(&ctx));
            let _ = ctx.end_pass().drop_without_applying_deltas();
        }
    }

    #[test]
    fn bucket_controls_stay_inside_each_tools_visible_ui() {
        // 消しゴム・伏せ字は 200pt、補正のツールパネルは 300pt。
        for width in [200.0, 300.0] {
            for source in [
                crate::mask_db::BucketSource::ImageColor,
                crate::mask_db::BucketSource::DrawnMask,
            ] {
                assert_bucket_controls_fit(width, source);
            }
        }
    }

    fn assert_bucket_controls_fit(width: f32, mut source: crate::mask_db::BucketSource) {
        let ctx = egui::Context::default();
        let mut controls_rect = egui::Rect::NOTHING;
        let mut source_rect = egui::Rect::NOTHING;
        let mut region_height = 0.0;
        let _ = ctx
            .run_pass(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900.0, 500.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default()
                            .frame(egui::Frame::NONE)
                            .show(root_ui, |ui| {
                                let visible_rect = egui::Rect::from_min_size(
                                    ui.cursor().left_top(),
                                    egui::vec2(width, 400.0),
                                );
                                // ScrollArea の content Ui は、先行 widget が幅を広げると表示範囲より
                                // 大きい max_rect を持ちうる。clip はパネル幅のままという実機条件を再現する。
                                let wide_rect = egui::Rect::from_min_size(
                                    visible_rect.min,
                                    egui::vec2(800.0, visible_rect.height()),
                                );
                                let mut child =
                                    ui.new_child(egui::UiBuilder::new().max_rect(wide_rect));
                                child.set_clip_rect(visible_rect);
                                region_height = 48.0 + child.spacing().item_spacing.y;
                                source_rect =
                                    draw_bucket_source_controls(&mut child, &mut source, &mut 32.0);
                                let mut region = crate::mask_db::BucketRegion::Connected;
                                controls_rect = draw_bucket_region_controls(
                                    &mut child,
                                    &mut region,
                                    &mut 0.0,
                                    &mut 1.0,
                                    &mut 10.0,
                                );
                            })
                    });
                },
            )
            .drop_without_applying_deltas();

        for rect in [source_rect, controls_rect] {
            assert!(
                (rect.width() - width).abs() <= 0.5,
                "controls {rect:?} must fill the visible panel width {width}"
            );
            assert!(rect.left() >= -0.5 && rect.right() <= width + 0.5);
        }
        assert!((source_rect.height() - 24.0).abs() <= 0.5);
        assert!((controls_rect.height() - region_height).abs() <= 0.5);
    }

    #[test]
    fn tool_settings_heading_stays_inside_a_200px_visible_ui_and_skips_none() {
        let ctx = egui::Context::default();
        let mut heading_rect = egui::Rect::NOTHING;
        let _ = ctx
            .run_pass(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900.0, 500.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default()
                            .frame(egui::Frame::NONE)
                            .show(root_ui, |ui| {
                                let visible_rect = egui::Rect::from_min_size(
                                    ui.cursor().left_top(),
                                    egui::vec2(200.0, 200.0),
                                );
                                let wide_rect = egui::Rect::from_min_size(
                                    visible_rect.min,
                                    egui::vec2(800.0, visible_rect.height()),
                                );
                                let mut child =
                                    ui.new_child(egui::UiBuilder::new().max_rect(wide_rect));
                                child.set_clip_rect(visible_rect);
                                let before_none = child.cursor().top();
                                assert!(
                                    draw_tool_settings_heading(
                                        &mut child,
                                        None,
                                        egui::Color32::from_gray(200),
                                    )
                                    .is_none()
                                );
                                assert_eq!(child.cursor().top(), before_none);
                                heading_rect = draw_tool_settings_heading(
                                    &mut child,
                                    Some("隙間補完"),
                                    egui::Color32::from_gray(200),
                                )
                                .expect("a configured tool must draw its heading");
                            })
                    });
                },
            )
            .drop_without_applying_deltas();

        assert!(
            heading_rect.width() <= 200.0 + 0.5,
            "heading width={} exceeds the visible panel width",
            heading_rect.width()
        );
    }

    #[test]
    fn processing_size_messages_share_the_ai_wording() {
        assert_eq!(
            processing_size_outside_note("4096×4096 未満"),
            "（この画像は処理対象サイズ 4096×4096 未満の範囲外なので実行されません）"
        );
        assert_eq!(
            processing_size_disabled_toast_line("アニメ塗り拡大", 4097, 2048, "長辺 4096px 以下",),
            "(解像度が高いためアニメ塗り拡大処理無効: 4097×2048 は上限 長辺 4096px 以下の範囲外)"
        );
    }

    #[test]
    fn manual_url_places_fragment_after_version_query() {
        assert_eq!(
            manual_url("settings.html", Some("ai-processing-time")),
            format!(
                "https://www.mikage.to/mimageviewer/manual/settings.html?version={}#ai-processing-time",
                env!("CARGO_PKG_VERSION")
            )
        );
        assert_eq!(
            manual_url("index.html", None),
            format!(
                "https://www.mikage.to/mimageviewer/manual/index.html?version={}",
                env!("CARGO_PKG_VERSION")
            )
        );
    }

    #[test]
    fn format_count_basic() {
        assert_eq!(format_count(0), "0");
        assert_eq!(format_count(1), "1");
        assert_eq!(format_count(999), "999");
        assert_eq!(format_count(1000), "1,000");
        assert_eq!(format_count(1234), "1,234");
        assert_eq!(format_count(999_999), "999,999");
        assert_eq!(format_count(1_000_000), "1,000,000");
        assert_eq!(format_count(1_234_567_890), "1,234,567,890");
    }

    #[test]
    fn format_bytes_units() {
        // < 1 GB → MB
        assert_eq!(format_bytes(0), "0.0 MB");
        assert_eq!(format_bytes(1024 * 1024), "1.0 MB");
        assert_eq!(format_bytes(500 * 1024 * 1024), "500.0 MB");
        // ≥ 1 GB → GB
        assert_eq!(format_bytes(1024 * 1024 * 1024), "1.00 GB");
        assert_eq!(
            format_bytes(2 * 1024 * 1024 * 1024 + 512 * 1024 * 1024),
            "2.50 GB"
        );
    }

    #[test]
    fn format_bytes_small_units() {
        // < 1 MB → KB
        assert_eq!(format_bytes_small(0), "0.0 KB");
        assert_eq!(format_bytes_small(1024), "1.0 KB");
        assert_eq!(format_bytes_small(512 * 1024), "512.0 KB");
        // ≥ 1 MB → MB
        assert_eq!(format_bytes_small(1024 * 1024), "1.00 MB");
        assert_eq!(format_bytes_small(2 * 1024 * 1024 + 512 * 1024), "2.50 MB");
    }

    #[test]
    fn format_details_size_modes() {
        use crate::settings::DetailsSizeDisplayMode as Mode;

        assert_eq!(format_details_size(999, Mode::Optimal), "999 B");
        assert_eq!(format_details_size(1536, Mode::Optimal), "1.5 KB");
        assert_eq!(
            format_details_size(5 * 1024 * 1024, Mode::Optimal),
            "5.0 MB"
        );
        assert_eq!(
            format_details_size(1_234_567, Mode::FixedBytes),
            "1,234,567"
        );
        assert_eq!(format_details_size(1_234_567, Mode::FixedKb), "1,205.6 KB");
        assert_eq!(format_details_size(1_234_567, Mode::FixedMb), "1.18 MB");
    }

    #[test]
    fn truncate_name_short_string_unchanged() {
        assert_eq!(truncate_name("abc", 10), "abc");
        assert_eq!(truncate_name("12345", 5), "12345"); // 等しい場合は切らない
    }

    #[test]
    fn truncate_name_long_string_gets_ellipsis() {
        // max_chars = 5 のとき、4 文字 + "…" になる
        assert_eq!(truncate_name("123456", 5), "1234…");
        assert_eq!(truncate_name("hello world", 8), "hello w…");
    }

    #[test]
    fn truncate_name_handles_multibyte() {
        // 日本語は char 単位で扱う
        assert_eq!(truncate_name("あいうえお", 5), "あいうえお");
        assert_eq!(truncate_name("あいうえおか", 5), "あいうえ…");
    }

    #[test]
    fn natural_sort_key_basic_numeric_order() {
        // 数字部分が数値として比較される
        let a = natural_sort_key("file2.jpg");
        let b = natural_sort_key("file10.jpg");
        // 辞書順だと "file10" < "file2" になるが、自然順では逆
        assert!(a < b);
    }

    #[test]
    fn natural_sort_key_treats_fullwidth_digits_as_numbers() {
        let a = natural_sort_key("file２.jpg");
        let b = natural_sort_key("file１０.jpg");
        assert!(a < b);
    }

    #[test]
    fn natural_sort_key_saturates_huge_numbers() {
        let small = natural_sort_key("file9.jpg");
        let huge = natural_sort_key("file18446744073709551616.jpg");
        assert!(small < huge);
    }

    #[test]
    fn natural_sort_key_mixed_chunks() {
        let mut names = vec![
            "img1.jpg",
            "img10.jpg",
            "img2.jpg",
            "img20.jpg",
            "img100.jpg",
        ];
        names.sort_by(|a, b| natural_sort_key(a).cmp(&natural_sort_key(b)));
        assert_eq!(
            names,
            vec![
                "img1.jpg",
                "img2.jpg",
                "img10.jpg",
                "img20.jpg",
                "img100.jpg"
            ]
        );
    }

    #[test]
    fn natural_sort_key_case_insensitive() {
        let a = natural_sort_key("FILE.jpg");
        let b = natural_sort_key("file.jpg");
        assert_eq!(a, b);
    }

    #[test]
    fn natural_sort_key_pure_text() {
        let a = natural_sort_key("apple");
        let b = natural_sort_key("banana");
        assert!(a < b);
    }

    #[test]
    fn natural_sort_key_ignores_whitespace_between_marker_and_number() {
        // `#` の後ろの空白の有無で番号比較に到達できないと
        // `# 1` が `#68` の後ろに回ってしまう問題への回帰テスト。
        let a = natural_sort_key("カードキャプターさくら# 1.mp4");
        let b = natural_sort_key("カードキャプターさくら#68.mp4");
        assert!(a < b);
    }

    #[test]
    fn natural_sort_key_ignores_symbols_in_text_chunks() {
        // 記号・空白は除去して比較されるので、区切り文字違いは数字本体で並ぶ。
        let mut names = vec!["foo#10.jpg", "foo# 2.jpg", "foo_1.jpg", "foo-3.jpg"];
        names.sort_by(|a, b| natural_sort_key(a).cmp(&natural_sort_key(b)));
        assert_eq!(
            names,
            vec!["foo_1.jpg", "foo# 2.jpg", "foo-3.jpg", "foo#10.jpg"]
        );
    }

    #[test]
    fn natural_sort_key_drops_empty_text_chunks() {
        // 記号だけで構成される区間は Text("") として残らず破棄される。
        // 結果として、ファイル先頭が記号で始まる `#1.jpg` も先頭記号がない
        // `1.jpg` と natural key が完全に一致する (最終順序は
        // SortOrder::compare の tiebreak に委ねる)。
        assert_eq!(natural_sort_key("#1.jpg"), natural_sort_key("1.jpg"));
        // 記号差だけのファイル名同士も natural key として同値になる。
        assert_eq!(
            natural_sort_key("foo-bar1.jpg"),
            natural_sort_key("foobar1.jpg"),
        );
        assert_eq!(
            natural_sort_key("foo bar1.jpg"),
            natural_sort_key("foo#bar1.jpg"),
        );
        // 数字の間に挟まる記号は数字を分離するため、`1#2.jpg` (=Num(1),Num(2))
        // と `12.jpg` (=Num(12)) は別キーになる。記号除去はあくまで
        // テキスト区間内の正規化であって、数字チャンクの結合は行わない。
        assert_ne!(natural_sort_key("1#2.jpg"), natural_sort_key("12.jpg"));
    }

    #[test]
    fn split_path_components_windows_forward_slash() {
        assert_eq!(
            split_path_components("c:/home/photo/2025-01-01"),
            vec!["c:", "home", "photo", "2025-01-01"]
        );
    }

    #[test]
    fn split_path_components_mixed_separators() {
        assert_eq!(
            split_path_components(r"c:\home/photo\2025-01-01"),
            vec!["c:", "home", "photo", "2025-01-01"]
        );
    }

    #[test]
    fn split_path_components_strips_empty_segments() {
        // 末尾スラッシュ / 連続スラッシュ由来の空要素は落とす
        assert_eq!(split_path_components("c:/home/"), vec!["c:", "home"]);
        assert_eq!(
            split_path_components("c://home///photo"),
            vec!["c:", "home", "photo"]
        );
    }

    #[test]
    fn split_path_components_empty() {
        assert_eq!(split_path_components(""), Vec::<&str>::new());
        assert_eq!(split_path_components("/"), Vec::<&str>::new());
    }

    #[test]
    fn split_path_components_drive_only() {
        assert_eq!(split_path_components("c:"), vec!["c:"]);
        assert_eq!(split_path_components("c:/"), vec!["c:"]);
    }

    // ── adjacent_navigable_idx ──
    fn img_items(n: usize) -> Vec<GridItem> {
        (0..n)
            .map(|i| GridItem::Image(std::path::PathBuf::from(format!("/a/{}.jpg", i))))
            .collect()
    }

    #[test]
    fn adjacent_navigable_idx_current_in_list_moves_normally() {
        let items = img_items(5);
        let vi = vec![0, 1, 2, 3, 4];
        assert_eq!(adjacent_navigable_idx(&items, &vi, 2, 1), Some(3));
        assert_eq!(adjacent_navigable_idx(&items, &vi, 2, -1), Some(1));
        // 境界: 末尾から +1 / 先頭から -1 は None
        assert_eq!(adjacent_navigable_idx(&items, &vi, 4, 1), None);
        assert_eq!(adjacent_navigable_idx(&items, &vi, 0, -1), None);
    }

    #[test]
    fn adjacent_navigable_idx_respects_display_order_when_reordered() {
        let items = img_items(5);
        let order = vec![4, 2, 0, 3, 1];
        assert_eq!(adjacent_navigable_idx(&items, &order, 0, 1), Some(3));
        assert_eq!(adjacent_navigable_idx(&items, &order, 0, -1), Some(2));
        assert_eq!(adjacent_navigable_idx(&items, &order, 4, -1), None);
        assert_eq!(adjacent_navigable_idx(&items, &order, 1, 1), None);
    }

    /// current が visible_indices から外れている (フィルタで除外された) ときは
    /// items 順で方向側の最寄り visible idx を返す。
    #[test]
    fn adjacent_navigable_idx_current_not_in_list_finds_direction_neighbor() {
        let items = img_items(5);
        // idx=2 だけフィルタで除外された状態
        let vi = vec![0, 1, 3, 4];
        // current=2 で +1 → 2 より大きい最小 = 3
        assert_eq!(adjacent_navigable_idx(&items, &vi, 2, 1), Some(3));
        // current=2 で -1 → 2 より小さい最大 = 1
        assert_eq!(adjacent_navigable_idx(&items, &vi, 2, -1), Some(1));
    }

    #[test]
    fn adjacent_navigable_idx_current_not_in_list_boundary_none() {
        let items = img_items(5);
        let vi = vec![1, 2, 3];
        // current=4 (末尾より後) で +1 → 無し
        assert_eq!(adjacent_navigable_idx(&items, &vi, 4, 1), None);
        // current=0 (先頭より前) で -1 → 無し
        assert_eq!(adjacent_navigable_idx(&items, &vi, 0, -1), None);
    }

    #[test]
    fn adjacent_navigable_idx_empty_list_returns_none() {
        let items = img_items(3);
        let vi: Vec<usize> = Vec::new();
        assert_eq!(adjacent_navigable_idx(&items, &vi, 1, 1), None);
        assert_eq!(adjacent_navigable_idx(&items, &vi, 1, -1), None);
    }

    #[test]
    fn continuous_page_navigation_skips_video_between_images() {
        let items = vec![
            GridItem::Image(std::path::PathBuf::new()),
            GridItem::Video(std::path::PathBuf::new()),
            GridItem::Image(std::path::PathBuf::new()),
        ];
        let order = vec![0, 1, 2];
        assert_eq!(
            adjacent_page_navigation_idx(&items, &order, 0, 1, true),
            Some(2)
        );
        assert_eq!(
            adjacent_page_navigation_idx(&items, &order, 2, -1, true),
            Some(0)
        );
    }

    #[test]
    fn paged_navigation_still_enters_video_between_images() {
        let items = vec![
            GridItem::Image(std::path::PathBuf::new()),
            GridItem::Video(std::path::PathBuf::new()),
            GridItem::Image(std::path::PathBuf::new()),
        ];
        let order = vec![0, 1, 2];
        assert_eq!(
            adjacent_page_navigation_idx(&items, &order, 0, 1, false),
            Some(1)
        );
    }

    #[test]
    fn continuous_page_navigation_skips_consecutive_video_and_audio_items() {
        let items = vec![
            GridItem::Image(std::path::PathBuf::new()),
            GridItem::Video(std::path::PathBuf::new()),
            GridItem::Audio(std::path::PathBuf::new()),
            GridItem::Video(std::path::PathBuf::new()),
            GridItem::Image(std::path::PathBuf::new()),
        ];
        let order = vec![0, 1, 2, 3, 4];
        assert_eq!(
            adjacent_page_navigation_idx(&items, &order, 0, 1, true),
            Some(4)
        );
    }

    #[test]
    fn continuous_page_navigation_returns_none_without_a_still_target() {
        let items = vec![
            GridItem::Image(std::path::PathBuf::new()),
            GridItem::Video(std::path::PathBuf::new()),
            GridItem::Audio(std::path::PathBuf::new()),
        ];
        let order = vec![0, 1, 2];
        assert_eq!(
            adjacent_page_navigation_idx(&items, &order, 0, 1, true),
            None
        );
    }

    #[test]
    fn fixed_jump_page_idx_clamps_to_edges() {
        let items = img_items(8);
        let vi = vec![0, 1, 2, 3, 4, 5, 6, 7];
        assert_eq!(fixed_jump_page_idx(&items, &vi, 2, 3, true), Some(5));
        assert_eq!(fixed_jump_page_idx(&items, &vi, 2, 10, true), Some(7));
        assert_eq!(fixed_jump_page_idx(&items, &vi, 2, 10, false), Some(0));
        assert_eq!(fixed_jump_page_idx(&items, &vi, 7, 3, true), None);
        assert_eq!(fixed_jump_page_idx(&items, &vi, 0, 3, false), None);
    }

    #[test]
    fn fixed_jump_page_idx_respects_display_order_and_skips_non_pages() {
        let items = vec![
            GridItem::Folder(std::path::PathBuf::from("/a/folder")),
            GridItem::Image(std::path::PathBuf::from("/a/one.jpg")),
            GridItem::Video(std::path::PathBuf::from("/a/two.mp4")),
            GridItem::Image(std::path::PathBuf::from("/a/three.jpg")),
            GridItem::PdfPage {
                pdf_path: std::path::PathBuf::from("/a/book.pdf"),
                page_num: 0,
                content_type: None,
            },
        ];
        let order = vec![4, 0, 2, 1, 3];
        assert_eq!(fixed_jump_page_idx(&items, &order, 4, 2, true), Some(3));
        assert_eq!(fixed_jump_page_idx(&items, &order, 3, 3, false), Some(4));
    }

    #[test]
    fn percent_jump_page_step_rounds_up_and_has_minimum() {
        assert_eq!(percent_jump_page_step(0, 10), 1);
        assert_eq!(percent_jump_page_step(1, 10), 1);
        assert_eq!(percent_jump_page_step(9, 10), 1);
        assert_eq!(percent_jump_page_step(10, 10), 1);
        assert_eq!(percent_jump_page_step(11, 10), 2);
        assert_eq!(percent_jump_page_step(200, 10), 20);
        assert_eq!(percent_jump_page_step(200, 100), 200);
    }

    #[test]
    fn large_jump_page_idx_uses_percent_or_fixed_mode() {
        let items = img_items(200);
        let vi: Vec<usize> = (0..200).collect();
        assert_eq!(
            large_jump_page_idx(
                &items,
                &vi,
                50,
                crate::settings::FullscreenJumpMode::Percent,
                10,
                3,
                1,
                true,
            ),
            Some(70)
        );
        assert_eq!(
            large_jump_page_idx(
                &items,
                &vi,
                50,
                crate::settings::FullscreenJumpMode::FixedPages,
                10,
                3,
                1,
                true,
            ),
            Some(53)
        );
    }

    #[test]
    fn large_jump_page_idx_honors_min_step_for_spread_views() {
        let items = img_items(9);
        let vi: Vec<usize> = (0..9).collect();
        assert_eq!(
            large_jump_page_idx(
                &items,
                &vi,
                4,
                crate::settings::FullscreenJumpMode::Percent,
                10,
                1,
                2,
                true,
            ),
            Some(6)
        );
        assert_eq!(
            large_jump_page_idx(
                &items,
                &vi,
                4,
                crate::settings::FullscreenJumpMode::FixedPages,
                10,
                1,
                2,
                false,
            ),
            Some(2)
        );
    }

    /// 音声 (Audio) は「映像なし動画」として前/次項目ナビの対象に含める:
    /// image(0) - audio(1) - image(2) で 0 から +1 すると audio(1) に止まれる。
    /// スライドショー送りは音声を飛ばす (画像のみ対象)。
    #[test]
    fn adjacent_navigable_idx_includes_audio_slideshow_skips_it() {
        let items = vec![
            GridItem::Image(std::path::PathBuf::from("/a/0.jpg")),
            GridItem::Audio(std::path::PathBuf::from("/a/1.mp3")),
            GridItem::Image(std::path::PathBuf::from("/a/2.jpg")),
        ];
        let vi = vec![0, 1, 2];
        // 通常ナビは audio(1) に止まれる (前後どちらからも)。
        assert_eq!(adjacent_navigable_idx(&items, &vi, 0, 1), Some(1));
        assert_eq!(adjacent_navigable_idx(&items, &vi, 2, -1), Some(1));
        // audio 自身からの前後移動も可能。
        assert_eq!(adjacent_navigable_idx(&items, &vi, 1, 1), Some(2));
        assert_eq!(adjacent_navigable_idx(&items, &vi, 1, -1), Some(0));
        // スライドショー送りは audio(1) を飛ばして image(2)。
        assert_eq!(adjacent_slideshow_idx(&items, &vi, 0, 1), Some(2));
    }

    /// スライドショー送りは Video を飛ばす: image(0) - video(1) - image(2) で
    /// 0 から +1 すると video(1) を飛ばして image(2)。
    #[test]
    fn adjacent_slideshow_idx_skips_video() {
        let items = vec![
            GridItem::Image(std::path::PathBuf::from("/a/0.jpg")),
            GridItem::Video(std::path::PathBuf::from("/a/1.mp4")),
            GridItem::Image(std::path::PathBuf::from("/a/2.jpg")),
        ];
        let vi = vec![0, 1, 2];
        assert_eq!(adjacent_slideshow_idx(&items, &vi, 0, 1), Some(2));
        assert_eq!(adjacent_slideshow_idx(&items, &vi, 2, -1), Some(0));
        // 通常の隣接探索は video(1) に止まれる (対比)。
        assert_eq!(adjacent_navigable_idx(&items, &vi, 0, 1), Some(1));
    }

    #[test]
    fn adjacent_slideshow_idx_respects_display_order_when_reordered() {
        let items = vec![
            GridItem::Image(std::path::PathBuf::from("/a/0.jpg")),
            GridItem::Video(std::path::PathBuf::from("/a/1.mp4")),
            GridItem::Image(std::path::PathBuf::from("/a/2.jpg")),
            GridItem::Image(std::path::PathBuf::from("/a/3.jpg")),
        ];
        let order = vec![3, 1, 0, 2];
        assert_eq!(adjacent_slideshow_idx(&items, &order, 3, 1), Some(0));
        assert_eq!(adjacent_slideshow_idx(&items, &order, 0, -1), Some(3));
    }

    /// 末尾が動画でも境界は None (折り返しは呼び出し側で行う)。
    #[test]
    fn adjacent_slideshow_idx_boundary_none_when_only_video_after() {
        let items = vec![
            GridItem::Image(std::path::PathBuf::from("/a/0.jpg")),
            GridItem::Video(std::path::PathBuf::from("/a/1.mp4")),
        ];
        let vi = vec![0, 1];
        assert_eq!(adjacent_slideshow_idx(&items, &vi, 0, 1), None);
    }

    /// 折り返し target は動画を飛ばして先頭の実画像。
    #[test]
    fn first_slideshow_still_idx_skips_video() {
        let items = vec![
            GridItem::Video(std::path::PathBuf::from("/a/0.mp4")),
            GridItem::Image(std::path::PathBuf::from("/a/1.jpg")),
        ];
        let vi = vec![0, 1];
        assert_eq!(first_slideshow_still_idx(&items, &vi), Some(1));
    }

    #[test]
    fn manual_nav_wrap_adjacent_order_off_matches_existing_resolution() {
        for order in [&[][..], &[2][..], &[4, 0, 3, 1][..], &[3, 1][..]] {
            for current in 0..7 {
                for delta in [-9, -1, 0, 1, 9] {
                    assert_eq!(
                        adjacent_idx_in_order_wrapping(order, current, delta, false),
                        adjacent_idx_in_order(order, current, delta).map(|idx| AdjacentStep {
                            idx,
                            wrapped: false
                        }),
                        "order={order:?}, current={current}, delta={delta}"
                    );
                }
            }
        }
    }

    #[test]
    fn manual_nav_wrap_adjacent_order_wraps_only_at_endpoints() {
        let order = [7, 3, 9];
        for (current, delta, idx, wrapped) in [
            (9, 1, 7, true),
            (7, -1, 9, true),
            (7, 1, 3, false),
            (9, -1, 3, false),
            (3, 1, 9, false),
            (3, -1, 7, false),
            // Preserve the old clamped multi-step move; crossing the end
            // from inside the order is not a second, implicit wrap.
            (3, 9, 9, false),
            (3, -9, 7, false),
        ] {
            assert_eq!(
                adjacent_idx_in_order_wrapping(&order, current, delta, true),
                Some(AdjacentStep { idx, wrapped })
            );
        }
        assert_eq!(adjacent_idx_in_order_wrapping(&order, 7, 0, true), None);
    }

    #[test]
    fn manual_nav_wrap_adjacent_order_empty_and_singleton_have_no_self_target() {
        for order in [&[][..], &[4][..]] {
            for wrap in [false, true] {
                for delta in [-1, 0, 1] {
                    assert_eq!(adjacent_idx_in_order_wrapping(order, 4, delta, wrap), None);
                }
            }
        }
    }

    #[test]
    fn manual_nav_wrap_absent_current_keeps_numeric_fallback_without_wrapping() {
        let order = [8, 2, 5];
        for wrap in [false, true] {
            for (delta, idx) in [(1, 5), (-1, 2)] {
                assert_eq!(
                    adjacent_idx_in_order_wrapping(&order, 4, delta, wrap),
                    Some(AdjacentStep {
                        idx,
                        wrapped: false
                    })
                );
            }
            assert_eq!(adjacent_idx_in_order_wrapping(&order, 9, 1, wrap), None);
            assert_eq!(adjacent_idx_in_order_wrapping(&order, 0, -1, wrap), None);
            assert_eq!(adjacent_idx_in_order_wrapping(&order, 4, 0, wrap), None);
        }
    }

    fn manual_nav_wrap_mixed_items() -> Vec<GridItem> {
        use std::path::PathBuf;

        vec![
            GridItem::Folder(PathBuf::from("/a/folder")),
            GridItem::Image(PathBuf::from("/a/one.jpg")),
            GridItem::Video(PathBuf::from("/a/two.mp4")),
            GridItem::Audio(PathBuf::from("/a/three.mp3")),
            GridItem::PdfPage {
                pdf_path: PathBuf::from("/a/book.pdf"),
                page_num: 0,
                content_type: None,
            },
            GridItem::Image(PathBuf::from("/a/five.jpg")),
        ]
    }

    #[test]
    fn manual_nav_wrap_page_navigation_off_matches_existing_target_sets() {
        let items = manual_nav_wrap_mixed_items();
        for order in [
            &[][..],
            &[3][..],
            &[3, 0, 5, 4, 2, 1, 999][..],
            &[0, 4, 2][..],
        ] {
            for continuous in [false, true] {
                for current in 0..8 {
                    for delta in [-9, -1, 0, 1, 9] {
                        assert_eq!(
                            adjacent_page_navigation_idx_wrapping(
                                &items, order, current, delta, continuous, false
                            ),
                            adjacent_page_navigation_idx(&items, order, current, delta, continuous)
                                .map(|idx| AdjacentStep {
                                    idx,
                                    wrapped: false
                                }),
                            "order={order:?}, continuous={continuous}, current={current}, delta={delta}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn manual_nav_wrap_page_navigation_uses_sorted_filtered_order_including_audio() {
        let items = manual_nav_wrap_mixed_items();
        // Detail-sort result: Audio is first, Image is last; folder is not
        // navigable and source-index order must not replace the given order.
        let sorted = [3, 0, 5, 4, 2, 1, 999];
        for (current, delta, idx, wrapped) in [
            (1, 1, 3, true),
            (3, -1, 1, true),
            (5, -1, 3, false),
            (4, 1, 2, false),
        ] {
            assert_eq!(
                adjacent_page_navigation_idx_wrapping(&items, &sorted, current, delta, false, true),
                Some(AdjacentStep { idx, wrapped })
            );
        }
        // Filtering removes Audio and both Images. Wrap only within the
        // remaining PDF / Video targets, without restoring hidden entries.
        let filtered = [0, 4, 2];
        for (current, delta, idx) in [(2, 1, 4), (4, -1, 2)] {
            assert_eq!(
                adjacent_page_navigation_idx_wrapping(
                    &items, &filtered, current, delta, false, true
                ),
                Some(AdjacentStep { idx, wrapped: true })
            );
        }
    }

    #[test]
    fn compiled_book_counted_pages_follow_filtered_order_without_changing_navigation() {
        let items = manual_nav_wrap_mixed_items();
        let order = [3, 0, 5, 4, 2, 1, 999];
        assert_eq!(
            counted_page_display_indices(&items, &order, true),
            vec![5, 4, 2, 1]
        );
        assert_eq!(
            counted_page_display_indices(&items, &order, false),
            vec![5, 4, 1]
        );
        assert_eq!(still_image_display_indices(&items, &order), vec![5, 4, 1]);
        assert_eq!(
            image_reading_position(&counted_page_display_indices(&items, &order, true), 1),
            Some(4)
        );
        assert_eq!(
            counted_page_display_indices(&items, &[2, 1], true),
            vec![2, 1]
        );
        assert!(counted_page_display_indices(&items, &[0, 3, 999], true).is_empty());
        let virtual_items = vec![
            GridItem::ZipImage {
                zip_path: "/a/book.zip".into(),
                entry_name: "1.png".into(),
            },
            GridItem::PdfPage {
                pdf_path: "/a/book.pdf".into(),
                page_num: 0,
                content_type: None,
            },
            GridItem::Video("/a/3.mp4".into()),
        ];
        assert_eq!(
            counted_page_display_indices(&virtual_items, &[2, 0, 1], true),
            vec![2, 0, 1]
        );
        assert_eq!(
            counted_page_display_indices(&virtual_items, &[2, 0, 1], false),
            vec![0, 1]
        );
    }

    #[test]
    fn manual_nav_wrap_continuous_navigation_wraps_in_still_image_order_only() {
        let items = manual_nav_wrap_mixed_items();
        let order = [3, 0, 5, 4, 2, 1];
        assert_eq!(still_image_display_indices(&items, &order), vec![5, 4, 1]);
        for (current, delta, idx, wrapped) in [
            (1, 1, 5, true),
            (5, -1, 1, true),
            (5, 1, 4, false),
            (1, -1, 4, false),
        ] {
            assert_eq!(
                adjacent_page_navigation_idx_wrapping(&items, &order, current, delta, true, true),
                Some(AdjacentStep { idx, wrapped })
            );
        }
        assert_eq!(
            adjacent_page_navigation_idx_wrapping(&items, &[0, 3, 2, 4], 4, 1, true, true),
            None
        );
    }

    #[test]
    fn manual_nav_wrap_page_navigation_absent_current_and_empty_scopes_do_not_wrap() {
        let items = manual_nav_wrap_mixed_items();
        for continuous in [false, true] {
            for delta in [-1, 1] {
                assert_eq!(
                    adjacent_page_navigation_idx_wrapping(&items, &[], 1, delta, continuous, true),
                    None
                );
                assert_eq!(
                    adjacent_page_navigation_idx_wrapping(&items, &[1], 1, delta, continuous, true),
                    None
                );
            }
            // Current source is excluded from this filtered scope. Its
            // existing numeric neighbor is retained, but it cannot wrap.
            assert_eq!(
                adjacent_page_navigation_idx_wrapping(&items, &[4, 1], 2, 1, continuous, true),
                Some(AdjacentStep {
                    idx: 4,
                    wrapped: false
                })
            );
            assert_eq!(
                adjacent_page_navigation_idx_wrapping(&items, &[4, 1], 5, 1, continuous, true),
                None
            );
            assert_eq!(
                adjacent_page_navigation_idx_wrapping(&items, &[4, 1], 0, -1, continuous, true),
                None
            );
        }
    }

    #[test]
    fn callout_hit_only_accepts_pointer_inside_edge_rect() {
        let edge = egui::Rect::from_min_max(egui::pos2(10.0, 20.0), egui::pos2(34.0, 220.0));
        assert!(callout_hit(edge, Some(egui::pos2(10.0, 20.0))));
        assert!(callout_hit(edge, Some(egui::pos2(33.9, 219.9))));
        assert!(!callout_hit(edge, Some(egui::pos2(34.1, 100.0))));
        assert!(!callout_hit(edge, None));
    }

    #[test]
    fn side_panel_mode_key_has_exactly_one_owner_per_surface() {
        use FsSidePanelKeyOwner::{Egui, NativeVideo};

        assert_eq!(fs_side_panel_key_owner(false, false), Egui);
        assert_eq!(fs_side_panel_key_owner(false, true), Egui);
        assert_eq!(fs_side_panel_key_owner(true, true), Egui);
        assert_eq!(fs_side_panel_key_owner(true, false), NativeVideo);
        assert_eq!(PANEL_CALLOUT_ORDER, egui::Order::Tooltip);
    }

    #[test]
    fn adjustment_summoning_is_left_hover_only() {
        use crate::settings::FsSidePanelMode::{ClickToShow, Hover};
        assert!(edge_summons_adjustment(Hover, PanelEdge::Left));
        assert!(!edge_summons_adjustment(Hover, PanelEdge::Right));
        assert!(!edge_summons_adjustment(Hover, PanelEdge::Top));
        assert!(!edge_summons_adjustment(ClickToShow, PanelEdge::Left));
        assert!(!edge_summons_adjustment(ClickToShow, PanelEdge::Right));
        assert!(!edge_summons_adjustment(ClickToShow, PanelEdge::Top));
    }

    #[test]
    fn metadata_panel_open_owner_preserves_pointer_gate_and_touch_visibility() {
        use crate::settings::FsSidePanelMode::{ClickToShow, Hover};
        use MetadataPanelOpenState::{ByPointer, ByTouchHandle, Closed};

        assert!(!metadata_panel_explicit_shown(Hover, Closed));
        assert!(!metadata_panel_explicit_shown(Hover, ByPointer));
        assert!(metadata_panel_explicit_shown(Hover, ByTouchHandle));
        assert!(!metadata_panel_explicit_shown(ClickToShow, Closed));
        assert!(metadata_panel_explicit_shown(ClickToShow, ByPointer));
        assert!(metadata_panel_explicit_shown(ClickToShow, ByTouchHandle));

        assert_eq!(toggle_side_panel_by_pointer(Hover, Closed), Closed);
        assert_eq!(
            toggle_side_panel_by_pointer(Hover, ByTouchHandle),
            ByTouchHandle
        );
        assert_eq!(toggle_side_panel_by_pointer(ClickToShow, Closed), ByPointer);
        assert_eq!(toggle_side_panel_by_pointer(ClickToShow, ByPointer), Closed);
        assert_eq!(open_side_panel_by_touch(Closed), ByTouchHandle);
        assert_eq!(open_side_panel_by_touch(ByTouchHandle), ByTouchHandle);
    }
}

#[cfg(test)]
#[path = "ui_helpers/mask_bucket_1673_tests.rs"]
mod mask_bucket_1673_tests;

/// Shared monochrome admission control for colorize and manga upscaling.
/// Returns (changed, dragging), matching adjustment-panel slider bookkeeping.
#[track_caller]
pub fn mono_tolerance_slider(ui: &mut egui::Ui, value: &mut u8) -> (bool, bool) {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label("色味の許容量");
        if *value != 12
            && ui
                .small_button("↩")
                .on_hover_text("デフォルトに戻す")
                .clicked()
        {
            *value = 12;
            changed = true;
        }
    });
    let mut tolerance = *value as f32;
    let response = ui.add(
        PanelSlider::new(&mut tolerance, 1.0..=64.0)
            .id_salt(("mono_tolerance", std::panic::Location::caller()))
            .step_by(1.0)
            .reset_to(12.0)
            .accessibility_label("色味の許容量"),
    );
    set_accessibility_label(&response, "色味の許容量");
    if response.changed() {
        *value = tolerance as u8;
        changed = true;
    }
    (changed, response.dragged())
}

pub(crate) fn media_left_panel_lock_hint(
    locked: bool,
    suppressed: bool,
    effective: bool,
    video: bool,
) -> String {
    let base = match (locked, video) {
        (true, true) => "固定を解除 (映像へ重ねる一時表示に戻す)",
        (false, true) => "パネルを固定 (映像に重ねず、前後へ移動しても表示したまま)",
        (true, false) => "固定を解除 (重ねる一時表示に戻す)",
        (false, false) => "パネルを固定 (重ねず、前後へ移動しても表示したまま)",
    };
    if locked && !suppressed && !effective {
        format!("{base}\n幅が足りないため自動表示にしています")
    } else {
        chrome_lock_hint(base, locked && suppressed)
    }
}

/// Keep the complete gesture at the left and elide only the action name.
pub(crate) fn gesture_guide_row_text(
    painter: &egui::Painter,
    rect: egui::Rect,
    label: &str,
    value: &str,
    selected: bool,
) -> (egui::Rect, egui::Rect) {
    let font = egui::FontId::proportional(14.5);
    let label_color = egui::Color32::from_white_alpha(if selected { 245 } else { 205 });
    let label_galley = painter.layout_no_wrap(label.to_owned(), font.clone(), label_color);
    let left = egui::pos2(
        rect.left() + 10.0,
        rect.center().y - label_galley.size().y * 0.5,
    );
    let label_rect = egui::Rect::from_min_size(left, label_galley.size());
    let right = rect.right() - 10.0;
    let remaining = (right - label_rect.right() - 8.0).max(0.0);
    let full = painter.layout_no_wrap(value.to_owned(), font.clone(), egui::Color32::WHITE);
    let galley = if full.size().x <= remaining {
        full
    } else {
        let mut job =
            egui::text::LayoutJob::simple(value.to_owned(), font, egui::Color32::WHITE, remaining);
        job.wrap.max_rows = 1;
        painter.layout_job(job)
    };
    painter
        .with_clip_rect(rect)
        .galley(left, label_galley, label_color);
    if remaining <= 0.0 {
        return (
            label_rect,
            egui::Rect::from_min_size(egui::pos2(right, rect.center().y), egui::Vec2::ZERO),
        );
    }
    let pos = egui::pos2(
        (right - galley.size().x).max(label_rect.right() + 8.0),
        rect.center().y - galley.size().y * 0.5,
    );
    let value_rect = egui::Rect::from_min_size(pos, galley.size());
    let name_clip = egui::Rect::from_min_max(
        egui::pos2(label_rect.right() + 8.0, rect.top()),
        egui::pos2(right, rect.bottom()),
    );
    painter
        .with_clip_rect(rect.intersect(name_clip))
        .galley(pos, galley, egui::Color32::WHITE);
    (label_rect, value_rect.intersect(name_clip))
}
#[cfg(test)]
mod gesture_row_geometry_tests {
    #[test]
    fn gesture_and_long_action_do_not_overlap_at_native_and_egui_widths() {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        ctx.run_ui(Default::default(), |ui| {
            for width in [160.0, 340.0, 560.0] {
                for text in ["↑", "↑←↓→", "↑←↓→↑←↓→"] {
                    let (a, b) = super::gesture_guide_row_text(
                        ui.painter(),
                        egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(width, 32.0)),
                        text,
                        "とても長い操作の名前を表示するための検査",
                        false,
                    );
                    assert!(a.right() + 7.5 <= b.left());
                    assert!(b.right() <= width - 9.0);
                }
            }
        })
        .drop_without_applying_deltas();
    }
}

#[cfg(test)]
mod click_modifier_tests {
    use super::click_modifiers;
    use egui::{Event, Modifiers, PointerButton, Pos2};

    fn edge(button: PointerButton, pressed: bool, modifiers: Modifiers) -> Event {
        Event::PointerButton {
            pos: Pos2::new(20.0, 20.0),
            button,
            pressed,
            modifiers,
        }
    }

    fn test_response(ui: &mut egui::Ui) -> egui::Response {
        ui.interact(
            egui::Rect::from_min_max(Pos2::new(10.0, 10.0), Pos2::new(40.0, 40.0)),
            ui.scope_id().with("click-modifiers"),
            egui::Sense::click(),
        )
    }

    fn warmed_context() -> egui::Context {
        let ctx = egui::Context::default();
        ctx.run_ui(egui::RawInput::default(), |ui| {
            test_response(ui);
        })
        .drop_without_applying_deltas();
        ctx
    }

    fn check(events: Vec<Event>, current: Modifiers, button: PointerButton, expected: Modifiers) {
        warmed_context()
            .run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.ctx().input_mut(|i| i.modifiers = current);
                    let response = test_response(ui);
                    assert_eq!(
                        response.clicked_by(button),
                        ui.input(|i| i.pointer.button_clicked(button))
                    );
                    assert_eq!(click_modifiers(&response, button), expected);
                },
            )
            .drop_without_applying_deltas();
    }

    fn button_pass(ctx: &egui::Context, events: Vec<Event>) -> [egui::Response; 2] {
        button_pass_with_other_left(ctx, events, 220.0)
    }

    fn button_pass_with_other_left(
        ctx: &egui::Context,
        events: Vec<Event>,
        other_left: f32,
    ) -> [egui::Response; 2] {
        let mut responses = None;
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                let target = ui.put(
                    egui::Rect::from_min_max(Pos2::new(20.0, 20.0), Pos2::new(120.0, 50.0)),
                    egui::Button::new("star 5"),
                );
                let other = ui.put(
                    egui::Rect::from_min_max(
                        Pos2::new(other_left, 20.0),
                        Pos2::new(other_left + 100.0, 50.0),
                    ),
                    egui::Button::new("other"),
                );
                responses = Some([target, other]);
            },
        )
        .drop_without_applying_deltas();
        responses.unwrap()
    }

    fn click_at(pos: Pos2, modifiers: Modifiers) -> Vec<Event> {
        vec![
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: true,
                modifiers,
            },
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: false,
                modifiers,
            },
        ]
    }

    #[test]
    fn click_modifiers_ignores_later_ctrl_click_on_blank() {
        let ctx = egui::Context::default();
        let [target, _] = button_pass(&ctx, vec![]);
        let mut events = click_at(target.rect.center(), Modifiers::NONE);
        events.push(Event::ModifiersChanged(Modifiers::CTRL));
        events.extend(click_at(Pos2::new(500.0, 400.0), Modifiers::CTRL));
        events.push(Event::ModifiersChanged(Modifiers::NONE));
        let [target, other] = button_pass(&ctx, events);
        assert!(target.clicked());
        assert!(!other.clicked());
        // The old button-only lookup returned the blank click's CTRL here.
        assert_eq!(
            click_modifiers(&target, PointerButton::Primary),
            Modifiers::NONE
        );
    }

    #[test]
    fn click_modifiers_ignores_other_ctrl_click_during_accesskit_activation() {
        let ctx = egui::Context::default();
        let [target, other] = button_pass(&ctx, vec![]);
        let mut events = click_at(other.rect.center(), Modifiers::CTRL);
        events.push(Event::AccessKitActionRequest(
            egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::Click,
                target_node: target.id.accesskit_id(),
                target_tree: egui::accesskit::TreeId::ROOT,
                data: None,
            },
        ));
        events.push(Event::ModifiersChanged(Modifiers::NONE));
        let [target, other] = button_pass(&ctx, events);
        assert!(other.clicked_by(PointerButton::Primary));
        assert!(target.clicked_with_keyboard_or_accessibility());
        assert!(!target.clicked_by(PointerButton::Primary));
        assert_eq!(
            click_modifiers(&target, PointerButton::Primary),
            Modifiers::NONE
        );
    }

    #[test]
    fn click_modifiers_ignores_other_ctrl_click_during_keyboard_activation() {
        let ctx = egui::Context::default();
        ctx.options_mut(|o| o.input_options.surrender_focus_on = egui::SurrenderFocusOn::Never);
        let [target, other] = button_pass(&ctx, vec![]);
        target.request_focus();
        let mut events = click_at(other.rect.center(), Modifiers::CTRL);
        events.push(Event::ModifiersChanged(Modifiers::NONE));
        events.push(Event::Key {
            key: egui::Key::Space,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        });
        let [target, other] = button_pass(&ctx, events);
        assert!(other.clicked_by(PointerButton::Primary));
        assert!(target.clicked_with_keyboard_or_accessibility());
        assert!(!target.clicked_by(PointerButton::Primary));
        assert_eq!(
            click_modifiers(&target, PointerButton::Primary),
            Modifiers::NONE
        );
    }

    #[test]
    fn click_modifiers_ignores_adjacent_ctrl_click_during_accesskit_activation() {
        let ctx = egui::Context::default();
        let [target, other] = button_pass_with_other_left(&ctx, vec![], 124.0);
        assert_eq!(
            other.interact_rect.left() - target.interact_rect.right(),
            4.0
        );
        let pos = Pos2::new(other.interact_rect.left() + 1.0, other.rect.center().y);
        let radius = ctx.global_style().interaction.interact_radius
            + ctx.options(|o| o.input_options.max_click_dist);
        assert!(target.interact_rect.expand(radius).contains(pos));
        let mut events = click_at(pos, Modifiers::CTRL);
        events.push(Event::AccessKitActionRequest(
            egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::Click,
                target_node: target.id.accesskit_id(),
                target_tree: egui::accesskit::TreeId::ROOT,
                data: None,
            },
        ));
        events.push(Event::ModifiersChanged(Modifiers::NONE));
        let [target, other] = button_pass_with_other_left(&ctx, events, 124.0);
        assert!(other.clicked_by(PointerButton::Primary));
        assert!(target.clicked_with_keyboard_or_accessibility());
        assert!(!target.clicked_by(PointerButton::Primary));
        assert_eq!(ctx.input(|input| input.modifiers), Modifiers::NONE);
        assert_eq!(
            click_modifiers(&target, PointerButton::Primary),
            Modifiers::NONE
        );
    }

    #[test]
    fn click_modifiers_accepts_release_outside_widget_edge() {
        let ctx = egui::Context::default();
        // Non-default values ensure both configured margins participate.
        ctx.global_style_mut(|style| style.interaction.interact_radius = 3.0);
        ctx.options_mut(|o| o.input_options.max_click_dist = 8.0);
        let [target, _] = button_pass(&ctx, vec![]);
        // Also cover a press in egui's hit margin, followed by a legal movement.
        for press_offset in [0.0, 2.0] {
            let press = Pos2::new(
                target.interact_rect.right() + press_offset,
                target.rect.center().y,
            );
            let release = press + egui::vec2(7.0, 0.0);
            let events = vec![
                Event::PointerMoved(press),
                Event::PointerButton {
                    pos: press,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
                Event::PointerMoved(release),
                Event::PointerButton {
                    pos: release,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: Modifiers::CTRL,
                },
                Event::ModifiersChanged(Modifiers::NONE),
            ];
            let [response, _] = button_pass(&ctx, events);
            assert!(response.clicked());
            assert!(!response.interact_rect.contains(release));
            assert_eq!(
                click_modifiers(&response, PointerButton::Primary),
                Modifiers::CTRL
            );
        }
    }

    #[test]
    fn click_modifiers_uses_last_click_on_same_widget() {
        let ctx = egui::Context::default();
        let [target, _] = button_pass(&ctx, vec![]);
        let mut events = click_at(target.rect.center(), Modifiers::SHIFT);
        events.extend(click_at(target.rect.center(), Modifiers::CTRL));
        events.push(Event::ModifiersChanged(Modifiers::NONE));
        let [target, _] = button_pass(&ctx, events);
        assert!(target.clicked());
        assert_eq!(
            click_modifiers(&target, PointerButton::Primary),
            Modifiers::CTRL
        );
    }

    #[test]
    fn click_modifiers_distant_release_without_move_falls_back() {
        let ctx = egui::Context::default();
        let [target, _] = button_pass(&ctx, vec![]);
        let mut events = click_at(target.rect.center(), Modifiers::CTRL);
        if let Some(Event::PointerButton { pos, .. }) = events.last_mut() {
            *pos = Pos2::new(500.0, 400.0);
        }
        events.push(Event::ModifiersChanged(Modifiers::SHIFT));
        let [target, _] = button_pass(&ctx, events);
        assert!(target.clicked());
        assert_eq!(
            click_modifiers(&target, PointerButton::Primary),
            Modifiers::SHIFT
        );
    }

    #[test]
    fn click_modifiers_retains_ctrl_after_release() {
        check(
            vec![
                edge(PointerButton::Primary, true, Modifiers::CTRL),
                edge(PointerButton::Primary, false, Modifiers::CTRL),
                Event::ModifiersChanged(Modifiers::NONE),
            ],
            Modifiers::NONE,
            PointerButton::Primary,
            Modifiers::CTRL,
        );
    }

    #[test]
    fn click_modifiers_ignores_ctrl_pressed_after_click() {
        check(
            vec![
                edge(PointerButton::Primary, true, Modifiers::NONE),
                edge(PointerButton::Primary, false, Modifiers::NONE),
                Event::ModifiersChanged(Modifiers::CTRL),
            ],
            Modifiers::CTRL,
            PointerButton::Primary,
            Modifiers::NONE,
        );
    }

    #[test]
    fn click_modifiers_matches_mixed_buttons_and_last_accepted_release() {
        let events = vec![
            edge(PointerButton::Primary, true, Modifiers::NONE),
            edge(PointerButton::Primary, false, Modifiers::NONE),
            edge(PointerButton::Secondary, true, Modifiers::SHIFT),
            edge(PointerButton::Secondary, false, Modifiers::SHIFT),
            edge(PointerButton::Primary, true, Modifiers::CTRL),
            edge(PointerButton::Primary, false, Modifiers::CTRL),
        ];
        check(
            events.clone(),
            Modifiers::NONE,
            PointerButton::Primary,
            Modifiers::CTRL,
        );
        check(
            events,
            Modifiers::NONE,
            PointerButton::Secondary,
            Modifiers::SHIFT,
        );
    }

    #[test]
    fn click_modifiers_falls_back_for_drag_and_keyboard_activation() {
        check(
            vec![
                edge(PointerButton::Primary, true, Modifiers::CTRL),
                Event::PointerMoved(Pos2::new(200.0, 200.0)),
                edge(PointerButton::Primary, false, Modifiers::CTRL),
            ],
            Modifiers::SHIFT,
            PointerButton::Primary,
            Modifiers::SHIFT,
        );
        check(
            vec![Event::Key {
                key: egui::Key::Space,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::CTRL,
            }],
            Modifiers::SHIFT,
            PointerButton::Primary,
            Modifiers::SHIFT,
        );
    }

    #[test]
    fn click_modifiers_falls_back_for_consumed_or_mismatched_releases() {
        for mismatch in [0, 1, 2] {
            warmed_context()
                .run_ui(
                    egui::RawInput {
                        events: vec![
                            edge(PointerButton::Primary, true, Modifiers::CTRL),
                            edge(PointerButton::Primary, false, Modifiers::CTRL),
                        ],
                        ..Default::default()
                    },
                    |ui| {
                        ui.ctx().input_mut(|i| {
                            i.modifiers = Modifiers::SHIFT;
                            match mismatch {
                                0 => i.events.clear(),
                                1 => {
                                    if let Some(Event::PointerButton { button, .. }) =
                                        i.events.last_mut()
                                    {
                                        *button = PointerButton::Secondary;
                                    }
                                }
                                _ => i.events.push(edge(
                                    PointerButton::Secondary,
                                    false,
                                    Modifiers::CTRL,
                                )),
                            }
                        });
                        let response = test_response(ui);
                        assert!(response.clicked_by(PointerButton::Primary));
                        assert_eq!(
                            click_modifiers(&response, PointerButton::Primary),
                            Modifiers::SHIFT
                        );
                    },
                )
                .drop_without_applying_deltas();
        }
    }

    #[test]
    fn click_modifiers_positionless_release_is_not_a_click() {
        check(
            vec![
                edge(PointerButton::Primary, true, Modifiers::CTRL),
                Event::PointerButtonReleased {
                    button: PointerButton::Primary,
                    modifiers: Modifiers::CTRL,
                },
            ],
            Modifiers::SHIFT,
            PointerButton::Primary,
            Modifiers::SHIFT,
        );
    }
}
