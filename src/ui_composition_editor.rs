//! Pure editor presentation. Only the left list owns order/hidden mutations.
//! Result groups are derived by the owning session worker; this module has no I/O.
use crate::book_composition::{
    PageOverride, PageSide, ReadingDirection, ScreenSlot, SinglePlacement,
};
use crate::ui_dialogs::steady_modal;
use egui::{Color32, RichText, Sense};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorPhase {
    Preparing,
    Editing,
    Saving,
    Reloading,
    Blocked,
}
#[derive(Clone, Debug)]
pub struct EditorPageView {
    pub id: usize,
    pub name: String,
    pub physical_number: usize,
    pub hidden: bool,
    pub missing: bool,
    pub excluded_by_policy: bool,
    pub thumbnail: Option<(egui::TextureId, egui::Vec2)>,
    pub directive: Option<PageOverride>,
}
#[derive(Clone, Copy, Debug)]
pub enum EditorUnitView {
    Pair {
        first: usize,
        second: usize,
    },
    Single {
        page: usize,
        placement: SinglePlacement,
        companion: EditorCompanionView,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorCompanionView {
    Vacant,
    Blank,
    Cover(usize),
}
#[derive(Clone, Debug)]
pub struct EditorView {
    pub book_name: String,
    pub saved: bool,
    pub phase: EditorPhase,
    pub direction: ReadingDirection,
    pub cover_enabled: bool,
    pub cover: Option<usize>,
    pub pages: Vec<EditorPageView>,
    pub page_order: Vec<usize>,
    pub units: Vec<EditorUnitView>,
    pub results_updating: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    pub can_save: bool,
    pub can_remove: bool,
    pub landing: String,
    pub error: Option<String>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditorPanel {
    Sources,
    #[default]
    Units,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditorConfirmation {
    #[default]
    None,
    Remove,
    Reload,
}
#[derive(Clone, Debug, Default)]
pub struct EditorUiState {
    pub selected_pages: Vec<usize>,
    pub panel: EditorPanel,
    pub confirmation: EditorConfirmation,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct DialogKeys {
    pub enter: bool,
    pub escape: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub enum EditorUiAction {
    SetDirection(ReadingDirection),
    SetCover(bool),
    SetHidden {
        page: usize,
        hidden: bool,
    },
    MovePage {
        page: usize,
        before: usize,
    },
    MovePageStep {
        page: usize,
        forward: bool,
    },
    SetOverride {
        page: usize,
        directive: Option<PageOverride>,
    },
    Undo,
    Redo,
    Reload,
    IgnoreComposition,
    Save,
    Cancel,
    Remove,
    RequestThumbnails(Vec<usize>),
}
#[derive(Clone, Copy)]
struct DragItem(usize);
/// Reusable resizable, draggable window. The owner must call it only in its
/// viewport and keep background keyboard/wheel/open admission blocked.
pub fn show_window(
    ctx: &egui::Context,
    id: egui::Id,
    view: &EditorView,
    state: &mut EditorUiState,
    keys: DialogKeys,
) -> Vec<EditorUiAction> {
    let screen = ctx.content_rect();
    let margin = 12.0;
    let max_size =
        (screen.size() - egui::vec2(margin * 2.0, margin * 2.0)).max(egui::vec2(240.0, 140.0));
    let mut open = true;
    let mut actions = Vec::new();
    if view.phase != EditorPhase::Editing {
        state.confirmation = EditorConfirmation::None;
    }
    let confirmation_at_start = state.confirmation;
    if confirmation_at_start == EditorConfirmation::None {
        ctx.memory_mut(|memory| {
            memory.set_modal_layer(egui::LayerId::new(egui::Order::Foreground, id))
        });
    }
    // Keep Window's input lock (including its title bar), but let the modal
    // backdrop do the dimming. Disabled Ui opacity would also fade the window
    // fill and expose the viewer page underneath. Limit this style to the
    // editor draw; the confirmation and other UI retain their normal style.
    let editor_style = ctx.global_style();
    if confirmation_at_start != EditorConfirmation::None {
        ctx.global_style_mut(|style| style.visuals.disabled_alpha = 1.0);
    }
    egui::Window::new("本の構成を編集")
        .drag_area(egui::WindowDrag::Anywhere)
        .id(id)
        .order(egui::Order::Foreground)
        .enabled(confirmation_at_start == EditorConfirmation::None)
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_pos(screen.min + egui::vec2(margin, margin))
        .default_size(max_size.min(egui::vec2(980.0, 580.0)))
        .min_size(egui::vec2(240.0, 140.0))
        .max_size(max_size)
        .constrain_to(screen.shrink(4.0))
        .show(ctx, |ui| {
            ui.set_max_height((screen.bottom() - ui.min_rect().top() - margin).max(80.0));
            actions = render(ui, view, state);
        });
    if confirmation_at_start != EditorConfirmation::None {
        ctx.set_global_style(editor_style);
    }
    if state.confirmation != EditorConfirmation::None {
        // Keep the backdrop and confirmation above the editor even when a
        // press outside the confirmation touches the disabled parent Area.
        ctx.set_sublayer(
            egui::LayerId::new(egui::Order::Foreground, id),
            egui::LayerId::new(egui::Order::Foreground, id.with("confirmation")),
        );
        // A click opening a confirmation must not also accept it with a key
        // from the same input pass. Keys are already qualified by App's IME helpers.
        let confirmation_keys = if confirmation_at_start == state.confirmation {
            keys
        } else {
            DialogKeys::default()
        };
        if let Some(choice) = show_confirmation(
            ctx,
            id.with("confirmation"),
            view,
            state.confirmation,
            confirmation_keys,
        ) {
            let confirmation = state.confirmation;
            state.confirmation = EditorConfirmation::None;
            if choice {
                actions.push(match confirmation {
                    EditorConfirmation::Remove => EditorUiAction::Remove,
                    EditorConfirmation::Reload => EditorUiAction::Reload,
                    EditorConfirmation::None => unreachable!(),
                });
            }
        }
        return actions;
    }
    // A cancellation only dismisses the front confirmation, never the editor.
    if confirmation_at_start != EditorConfirmation::None {
        return actions;
    }
    let can_close = !matches!(view.phase, EditorPhase::Saving | EditorPhase::Reloading);
    if (!open || keys.escape) && can_close && !actions.contains(&EditorUiAction::Cancel) {
        actions.push(EditorUiAction::Cancel);
    }
    if keys.enter
        && !keys.escape
        && view.phase == EditorPhase::Editing
        && view.can_save
        && !ctx.memory(|m| m.focused().is_some())
        && actions
            .iter()
            .all(|a| matches!(a, EditorUiAction::RequestThumbnails(_)))
    {
        actions.push(EditorUiAction::Save);
    }
    actions
}

/// One bounded overlay for destructive editor choices. Header and actions stay
/// outside the scrollable explanation, including long external-change errors.
fn show_confirmation(
    ctx: &egui::Context,
    id: egui::Id,
    view: &EditorView,
    confirmation: EditorConfirmation,
    keys: DialogKeys,
) -> Option<bool> {
    let (title, explanation, accept) = match confirmation {
        EditorConfirmation::Remove => (
            "構成を解除しますか",
            "保存済みのページ順・非表示・ページごとの指定と、読む方向・表紙の指定を解除し、通常の本ごとの設定に戻します。原本のページは削除しません。".to_owned(),
            "解除する",
        ),
        EditorConfirmation::Reload => (
            "ページを読み直しますか",
            format!("読み直すと、編集中の変更を破棄して、現在のページと保存済みの構成を読み込みます。\n\n{}", view.error.as_deref().unwrap_or("ページを読み直します。")),
            "読み直す",
        ),
        EditorConfirmation::None => return None,
    };
    // egui also turns raw Enter into a click on a focused button. Suppress that
    // route when the IME helper (or the opening input pass) denied Enter.
    if !keys.enter {
        ctx.input_mut(|input| {
            input.events.retain(|event| {
                !matches!(
                    event,
                    egui::Event::Key {
                        key: egui::Key::Enter,
                        pressed: true,
                        ..
                    }
                )
            });
        });
    }
    let screen = ctx.content_rect();
    let frame = egui::Frame::popup(&ctx.global_style());
    let margin = frame.total_margin();
    let size = (screen.size() - margin.sum() - egui::vec2(24.0, 24.0)).max(egui::vec2(1.0, 1.0));
    let mut choice = None;
    let response = steady_modal(ctx, id).frame(frame).show(ctx, |ui| {
        ui.set_width(size.x.min(420.0));
        let heading = ui.add(egui::Label::new(RichText::new(title).heading()).wrap());
        let font = egui::TextStyle::Button.resolve(ui.style());
        let row_height = [accept, "キャンセル"]
            .into_iter()
            .map(|text| {
                ui.painter()
                    .layout_no_wrap(text.to_owned(), font.clone(), ui.visuals().text_color())
                    .size()
                    .y
                    + 2.0 * ui.spacing().button_padding.y
            })
            .fold(ui.spacing().interact_size.y, f32::max);
        let width = ui.available_width();
        let scroll = &mut ui.spacing_mut().scroll;
        scroll.floating_allocated_width = scroll.bar_inner_margin + scroll.bar_width;
        let natural = ui
            .painter()
            .layout(
                explanation.clone(),
                egui::TextStyle::Body.resolve(ui.style()),
                ui.visuals().text_color(),
                (width - ui.spacing().scroll.floating_allocated_width).max(1.0),
            )
            .size()
            .y;
        let budget =
            (size.y - heading.rect.height() - row_height - 2.0 * ui.spacing().item_spacing.y)
                .max(0.0);
        let body_height = natural.min(budget);
        ui.allocate_ui_with_layout(
            egui::vec2(width, body_height),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                egui::ScrollArea::vertical()
                    .scroll_source(egui::scroll_area::ScrollSource {
                        drag: egui::scroll_area::DragScroll::Always,
                        ..Default::default()
                    })
                    .max_height(body_height)
                    .min_scrolled_height(0.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.add(egui::Label::new(&explanation).wrap());
                    });
            },
        );
        let _buttons = ui.horizontal(|ui| {
            let accept = ui.button(accept);
            let cancel = ui.button("キャンセル");
            if accept.clicked() {
                choice = Some(true);
            }
            if cancel.clicked() {
                choice = Some(false);
            }
            (accept, cancel)
        });
        #[cfg(test)]
        ctx.data_mut(|data| {
            data.insert_temp(
                id.with("geometry"),
                (
                    heading.rect,
                    _buttons.inner.0.rect,
                    _buttons.inner.0.interact_rect,
                    _buttons.inner.1.rect,
                    _buttons.inner.1.interact_rect,
                    ui.min_rect(),
                ),
            )
        });
    });
    // ModalResponse::should_close consumes raw Esc; use only the IME-qualified keys.
    if response.is_top_modal && keys.escape {
        Some(false)
    } else if choice.is_some() {
        choice
    } else if response.is_top_modal && keys.enter && !ctx.memory(|m| m.focused().is_some()) {
        Some(true)
    } else {
        None
    }
}

pub fn render(
    ui: &mut egui::Ui,
    view: &EditorView,
    state: &mut EditorUiState,
) -> Vec<EditorUiAction> {
    let mut actions = Vec::new();
    let mut thumbnails = Vec::new();
    if state.confirmation != EditorConfirmation::None {
        ui.disable();
    }
    let editing = view.phase == EditorPhase::Editing;
    let narrow = ui.available_width() < 680.0;
    let landing = format!("保存後の元の窓: {}", view.landing);
    // Font style height does not include a taller Japanese fallback glyph.
    // Reserve the actual laid-out text and button padding used by these widgets,
    // rounding each independent row up to a physical pixel before summing.
    let pixels_per_point = ui.pixels_per_point();
    let ceil_pixel = |height: f32| (height * pixels_per_point).ceil() / pixels_per_point;
    let button_font = egui::TextStyle::Button.resolve(ui.style());
    let button_text_sizes: Vec<_> = ["元に戻す", "やり直す", "保存", "キャンセル", "構成を解除"]
        .iter()
        .map(|label| {
            ui.painter()
                .layout_no_wrap(
                    (*label).to_owned(),
                    button_font.clone(),
                    ui.visuals().text_color(),
                )
                .size()
        })
        .collect();
    let button_text_height = button_text_sizes
        .iter()
        .map(|size| size.y)
        .fold(0.0_f32, f32::max);
    let button_row_width = button_text_sizes
        .iter()
        .map(|size| size.x + 2.0 * ui.spacing().button_padding.x)
        .sum::<f32>()
        + 4.0 * ui.spacing().item_spacing.x;
    let footer_narrow = ui.available_width() < button_row_width;
    let row = ceil_pixel(
        ui.spacing()
            .interact_size
            .y
            .max(button_text_height + 2.0 * ui.spacing().button_padding.y),
    );
    let landing_height = ceil_pixel(
        ui.painter()
            .layout_no_wrap(
                landing.clone(),
                egui::TextStyle::Body.resolve(ui.style()),
                ui.visuals().text_color(),
            )
            .size()
            .y,
    );
    let footer_height = row * if footer_narrow { 2.0 } else { 1.0 }
        + landing_height
        + if footer_narrow { 3.0 } else { 2.0 } * ui.spacing().item_spacing.y
        + 6.0;
    // Allocate the entire bounded surface once. Natural child content must not
    // move the footer, and Window's resizable inner size must not extend the
    // interactive content beyond the current screen.
    let available = ui
        .available_rect_before_wrap()
        .intersect(ui.ctx().content_rect().shrink(12.0));
    let (surface, _) = ui.allocate_exact_size(available.size(), Sense::hover());
    let footer_top = (((surface.bottom() - footer_height) * pixels_per_point).floor()
        / pixels_per_point)
        .max(surface.top());
    let body_rect = egui::Rect::from_min_max(surface.min, egui::pos2(surface.right(), footer_top));
    let footer_rect = egui::Rect::from_min_max(egui::pos2(surface.left(), footer_top), surface.max);
    let mut body = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("editor_body")
            .max_rect(body_rect),
    );
    body.set_clip_rect(ui.clip_rect().intersect(body_rect));
    {
        let ui = &mut body;
        ui.horizontal(|ui| {
            if editing && let Some(error) = &view.error {
                if ui
                    .button(RichText::new("ページを読み直す").color(ui.visuals().error_fg_color))
                    .on_hover_text(error)
                    .clicked()
                {
                    state.confirmation = EditorConfirmation::Reload;
                }
            }
            ui.add(egui::Label::new(RichText::new(&view.book_name).strong()).truncate())
                .on_hover_text(&view.book_name);
        });
        if editing {
            ui.horizontal_wrapped(|ui| {
                ui.weak(if view.saved {
                    "保存済みの構成"
                } else {
                    "新しい構成"
                })
                .on_hover_text(
                    "ページ順と指定から自動生成します。見開きずらしは構成に保存しません",
                );
                for (direction, name) in [
                    (ReadingDirection::Rtl, "右開き"),
                    (ReadingDirection::Ltr, "左開き"),
                ] {
                    if ui
                        .selectable_label(view.direction == direction, name)
                        .clicked()
                    {
                        actions.push(EditorUiAction::SetDirection(direction));
                    }
                }
                let mut cover = view.cover_enabled;
                if ui.checkbox(&mut cover, "表紙あり").changed() {
                    actions.push(EditorUiAction::SetCover(cover));
                }
            });
            ui.add_enabled_ui(state.confirmation == EditorConfirmation::None, |ui| {
                if !narrow {
                    let height = ui.available_height().max(0.0);
                    ui.columns(2, |columns| {
                        source_list(
                            &mut columns[0],
                            view,
                            state,
                            height,
                            true,
                            &mut actions,
                            &mut thumbnails,
                        );
                        unit_list(
                            &mut columns[1],
                            view,
                            state,
                            height,
                            true,
                            &mut actions,
                            &mut thumbnails,
                        );
                    });
                } else {
                    ui.horizontal(|ui| {
                        ui.selectable_value(
                            &mut state.panel,
                            EditorPanel::Sources,
                            format!("元ページ一覧 ({}ページ)", view.pages.len()),
                        );
                        ui.selectable_value(
                            &mut state.panel,
                            EditorPanel::Units,
                            format!(
                                "自動で組んだ結果 ({}組){}",
                                view.units.len(),
                                if view.results_updating {
                                    " / 更新中"
                                } else {
                                    ""
                                }
                            ),
                        )
                        .on_hover_text(
                            "白紙は見開きだけに使い、単ページ・横長分割では表示しません",
                        );
                    });
                    let height = ui.available_height().max(0.0);
                    match state.panel {
                        EditorPanel::Sources => source_list(
                            ui,
                            view,
                            state,
                            height,
                            false,
                            &mut actions,
                            &mut thumbnails,
                        ),
                        EditorPanel::Units => {
                            unit_list(
                                ui,
                                view,
                                state,
                                height,
                                false,
                                &mut actions,
                                &mut thumbnails,
                            );
                        }
                    }
                }
            });
        } else {
            let scroll = &mut ui.spacing_mut().scroll;
            scroll.floating_allocated_width = scroll.bar_inner_margin + scroll.bar_width;
            egui::ScrollArea::vertical()
                .scroll_source(egui::scroll_area::ScrollSource {
                    drag: egui::scroll_area::DragScroll::Always,
                    ..Default::default()
                })
                .auto_shrink([false, true])
                .max_height(ui.available_height().max(0.0))
                .show(ui, |ui| {
                    if let Some(error) = &view.error {
                        ui.label(RichText::new(error).color(ui.visuals().error_fg_color));
                    }
                    ui.label(match view.phase {
                        EditorPhase::Preparing => "本のページを準備しています",
                        EditorPhase::Saving => "構成を保存しています",
                        EditorPhase::Reloading => "保存した構成で本を読み直しています",
                        _ => "構成を読み取れません。保存データを保持しています。",
                    });
                    if view.phase == EditorPhase::Blocked {
                        if ui.button("読み直す").clicked() {
                            actions.push(EditorUiAction::Reload);
                        }
                        if ui.button("今回は構成を使わず開く").clicked() {
                            actions.push(EditorUiAction::IgnoreComposition);
                        }
                    }
                });
        }
    }
    let mut footer = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("editor_footer")
            .max_rect(footer_rect),
    );
    footer.set_clip_rect(ui.clip_rect().intersect(footer_rect));
    let ui = &mut footer;
    ui.separator();
    ui.add(egui::Label::new(landing).truncate());
    let undo_redo = |ui: &mut egui::Ui, actions: &mut Vec<EditorUiAction>| {
        if ui
            .add_enabled(editing && view.can_undo, egui::Button::new("元に戻す"))
            .clicked()
        {
            actions.push(EditorUiAction::Undo);
        }
        if ui
            .add_enabled(editing && view.can_redo, egui::Button::new("やり直す"))
            .clicked()
        {
            actions.push(EditorUiAction::Redo);
        }
    };
    if footer_narrow {
        ui.horizontal(|ui| undo_redo(ui, &mut actions));
    }
    ui.horizontal(|ui| {
        if !footer_narrow {
            undo_redo(ui, &mut actions);
        }
        if ui
            .add_enabled(
                editing && view.can_save && state.confirmation == EditorConfirmation::None,
                egui::Button::new("保存"),
            )
            .clicked()
        {
            actions.push(EditorUiAction::Save);
        }
        if ui
            .add_enabled(
                !matches!(view.phase, EditorPhase::Saving | EditorPhase::Reloading),
                egui::Button::new("キャンセル"),
            )
            .clicked()
        {
            actions.push(EditorUiAction::Cancel);
        }
        if ui
            .add_enabled(editing && view.can_remove, egui::Button::new("構成を解除"))
            .clicked()
        {
            state.confirmation = EditorConfirmation::Remove;
        }
    });
    if !thumbnails.is_empty() {
        actions.push(EditorUiAction::RequestThumbnails(thumbnails));
    }
    #[cfg(test)]
    ui.ctx().data_mut(|data| {
        data.insert_temp(
            egui::Id::unique("composition_editor_geometry"),
            EditorGeometry {
                surface,
                body: body_rect,
                footer: footer_rect,
                actual_footer: ui.min_rect(),
                footer_clip: ui.clip_rect(),
            },
        )
    });
    actions
}

#[cfg(test)]
#[derive(Clone, Copy)]
struct EditorGeometry {
    surface: egui::Rect,
    body: egui::Rect,
    footer: egui::Rect,
    actual_footer: egui::Rect,
    footer_clip: egui::Rect,
}
fn select_page(state: &mut EditorUiState, page: usize) {
    state.selected_pages = vec![page];
}
fn source_list(
    ui: &mut egui::Ui,
    view: &EditorView,
    state: &mut EditorUiState,
    height: f32,
    show_heading: bool,
    actions: &mut Vec<EditorUiAction>,
    thumbnails: &mut Vec<usize>,
) {
    if show_heading {
        ui.label(format!("元ページ一覧 ({}ページ)", view.pages.len()));
    }
    ui.horizontal(|ui| {
        let selected = state
            .selected_pages
            .first()
            .and_then(|&id| view.pages.get(id));
        let position = selected.and_then(|p| view.page_order.iter().position(|&id| id == p.id));
        for (forward, name, enabled) in [
            (false, "ページを前へ", position.is_some_and(|p| p > 0)),
            (
                true,
                "ページを後へ",
                position.is_some_and(|p| p + 1 < view.page_order.len()),
            ),
        ] {
            if ui.add_enabled(enabled, egui::Button::new(name)).clicked() {
                actions.push(EditorUiAction::MovePageStep {
                    page: selected.unwrap().id,
                    forward,
                });
            }
        }
        if ui
            .add_enabled(
                selected.is_some(),
                egui::Button::new(if selected.is_some_and(|p| p.hidden) {
                    "表示に戻す"
                } else {
                    "非表示"
                }),
            )
            .clicked()
        {
            let page = selected.unwrap();
            actions.push(EditorUiAction::SetHidden {
                page: page.id,
                hidden: !page.hidden,
            });
        }
    });
    let row =
        ui.spacing().interact_size.y.max(
            ui.text_style_height(&egui::TextStyle::Button) + 2.0 * ui.spacing().button_padding.y,
        );
    let height = ui.available_height().min(height).max(0.0);
    egui::ScrollArea::vertical()
        .scroll_source(egui::scroll_area::ScrollSource {
            drag: egui::scroll_area::DragScroll::Always,
            ..Default::default()
        })
        .id_salt("composition_sources")
        .max_height(height)
        .auto_shrink([false, false])
        .show_rows(ui, row, view.page_order.len(), |ui, range| {
            for index in range {
                let page = &view.pages[view.page_order[index]];
                let suffix = if page.excluded_by_policy {
                    " / ファイル種類の設定で非表示"
                } else if page.missing {
                    " / 見つからないページ"
                } else if page.hidden {
                    " / 非表示"
                } else {
                    ""
                };
                let label = format!("{}{}: {}", page.physical_number, suffix, page.name);
                let button = if let Some((texture, size)) = page
                    .thumbnail
                    .filter(|_| !page.excluded_by_policy && !page.missing)
                {
                    let thumb = (row - 2.0 * ui.spacing().button_padding.y).max(1.0);
                    egui::Button::image_and_text(
                        egui::Image::new((texture, size))
                            .fit_to_exact_size(egui::vec2(thumb, thumb)),
                        label,
                    )
                } else {
                    request_thumbnail(page, thumbnails);
                    egui::Button::new(label)
                };
                let r = ui.add_sized(
                    egui::vec2(ui.available_width(), row),
                    button
                        .truncate()
                        .selected(state.selected_pages.contains(&page.id))
                        .sense(Sense::click_and_drag()),
                );
                if r.clicked() {
                    select_page(state, page.id);
                }
                r.dnd_set_drag_payload(DragItem(page.id));
                if let Some(payload) = r.dnd_release_payload::<DragItem>()
                    && payload.0 != page.id
                {
                    actions.push(EditorUiAction::MovePage {
                        page: payload.0,
                        before: page.id,
                    });
                }
                r.on_hover_text(format!("{}{}", page.name, suffix));
            }
        });
}
fn request_thumbnail(page: &EditorPageView, thumbnails: &mut Vec<usize>) {
    if page.thumbnail.is_none()
        && !page.excluded_by_policy
        && !page.missing
        && thumbnails.len() < 24
        && !thumbnails.contains(&page.id)
    {
        thumbnails.push(page.id);
    }
}
fn directive_controls(
    ui: &mut egui::Ui,
    view: &EditorView,
    state: &EditorUiState,
    actions: &mut Vec<EditorUiAction>,
) {
    let selected = state
        .selected_pages
        .first()
        .and_then(|&id| view.pages.get(id))
        .filter(|p| !p.hidden && !p.missing && !p.excluded_by_policy);
    ui.add_enabled_ui(selected.is_some(), |ui| {
        ui.horizontal_wrapped(|ui| {
            for (directive, name) in [
                (None, "自動"),
                (Some(PageOverride::Alone), "単独で表示"),
                (
                    Some(PageOverride::BlankOpposite {
                        page_side: PageSide::Leading,
                    }),
                    "隣を白紙にする",
                ),
            ] {
                let chosen = selected.is_some_and(|p| {
                    if matches!(directive, Some(PageOverride::BlankOpposite { .. })) {
                        matches!(p.directive, Some(PageOverride::BlankOpposite { .. }))
                    } else {
                        p.directive == directive
                    }
                });
                if ui
                    .selectable_label(chosen, name)
                    .on_hover_text("白紙は見開きだけに使い、単ページ・横長分割では表示しません")
                    .clicked()
                {
                    actions.push(EditorUiAction::SetOverride {
                        page: selected.unwrap().id,
                        directive,
                    });
                }
            }
            if let Some(p) = selected
                && let Some(PageOverride::BlankOpposite { page_side }) = p.directive
            {
                ui.weak("実ページ側:");
                for (left, name) in [(true, "左"), (false, "右")] {
                    let side = if left == (view.direction == ReadingDirection::Ltr) {
                        PageSide::Leading
                    } else {
                        PageSide::Trailing
                    };
                    if ui
                        .selectable_label(page_side == side, name)
                        .on_hover_text(if left {
                            "実ページを左に置く"
                        } else {
                            "実ページを右に置く"
                        })
                        .clicked()
                    {
                        actions.push(EditorUiAction::SetOverride {
                            page: p.id,
                            directive: Some(PageOverride::BlankOpposite { page_side: side }),
                        });
                    }
                }
            }
        });
    });
}
fn badge(view: &EditorView, id: usize) -> String {
    let page = &view.pages[id];
    let specified = match page.directive {
        None => "",
        Some(PageOverride::Alone) => "単独",
        Some(PageOverride::BlankOpposite { page_side }) => match (page_side, view.direction) {
            (PageSide::Leading, ReadingDirection::Ltr)
            | (PageSide::Trailing, ReadingDirection::Rtl) => "白紙・左側",
            _ => "白紙・右側",
        },
    };
    if view.cover == Some(id) {
        format!("表紙 {specified}")
    } else {
        specified.into()
    }
}
#[derive(Clone, Copy)]
struct ResultRowLayout {
    thumbnail_height: f32,
    blank_height: f32,
    row_height: f32,
}

fn result_row_layout(ui: &egui::Ui, viewport_height: f32) -> ResultRowLayout {
    let label_height = ui
        .painter()
        .layout_no_wrap("0ページ".into(), page_card_label_font(), Color32::WHITE)
        .size()
        .y;
    let description_height = ui
        .painter()
        .layout_no_wrap(
            "0組目 / 白紙・右側".into(),
            egui::TextStyle::Body.resolve(ui.style()),
            ui.visuals().text_color(),
        )
        .size()
        .y;
    let blank_label_height = ui
        .painter()
        .layout_no_wrap(
            "この見開きの\n空き側".into(),
            egui::FontId::proportional(11.0),
            ui.visuals().weak_text_color(),
        )
        .size()
        .y;
    // Keep the complete card in a short, bounded result viewport. The label
    // owns its measured band; only the thumbnail scales down from its normal
    // maximum. Paint, hit testing and virtual row pitch share this geometry.
    let thumbnail_height =
        (viewport_height - label_height - PAGE_CARD_LABEL_GAP).clamp(0.0, PAGE_CARD_THUMB_HEIGHT);
    let blank_height = thumbnail_height.max(blank_label_height);
    // The tallest actual content owns the row. Vertical separation belongs to
    // show_rows' item_spacing; an inset here would consume the minimum viewport
    // needed to show one entire thumbnail and its Japanese label band.
    let row_height = page_card_height(label_height, thumbnail_height)
        .max(2.0 * description_height + ui.spacing().item_spacing.y)
        .max(blank_height);
    ResultRowLayout {
        thumbnail_height,
        blank_height,
        row_height,
    }
}
fn unit_list(
    ui: &mut egui::Ui,
    view: &EditorView,
    state: &mut EditorUiState,
    height: f32,
    show_heading: bool,
    actions: &mut Vec<EditorUiAction>,
    thumbnails: &mut Vec<usize>,
) -> egui::scroll_area::ScrollAreaOutput<Vec<(usize, egui::Rect)>> {
    if show_heading {
        ui.label(format!(
            "自動で組んだ結果 ({}組){}",
            view.units.len(),
            if view.results_updating {
                " / 更新中"
            } else {
                ""
            }
        ))
        .on_hover_text("白紙は見開きだけに使い、単ページ・横長分割では表示しません");
    }
    directive_controls(ui, view, state, actions);
    let height = ui.available_height().min(height).max(0.0);
    let layout = result_row_layout(ui, height);
    let row_height = layout.row_height;
    egui::ScrollArea::vertical()
        .scroll_source(egui::scroll_area::ScrollSource {
            drag: egui::scroll_area::DragScroll::Always,
            ..Default::default()
        })
        .id_salt("composition_units")
        .max_height(height)
        .auto_shrink([false, false])
        .show_rows(ui, row_height, view.units.len(), |ui, range| {
            let mut rectangles = Vec::new();
            for unit in range {
                let (rect, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), row_height),
                    Sense::hover(),
                );
                let content_rect = rect.shrink2(egui::vec2(2.0, 0.0));
                ui.painter()
                    .rect_filled(content_rect, 4.0, ui.visuals().faint_bg_color);
                // new_child does not advance the parent's cursor a second time. The
                // only parent allocation is the exact row used by show_rows above.
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .id_salt(("result", unit))
                        .max_rect(content_rect),
                );
                child.set_clip_rect(rect.intersect(ui.clip_rect()));
                if view.results_updating || !ui.is_enabled() {
                    child.disable();
                }
                let (ids, description) = match view.units[unit] {
                    EditorUnitView::Pair { first, second } => (vec![first, second], "見開き"),
                    EditorUnitView::Single {
                        page,
                        companion: EditorCompanionView::Cover(_),
                        ..
                    } => (vec![page], "末尾に添えた表紙"),
                    EditorUnitView::Single {
                        page,
                        companion: EditorCompanionView::Blank,
                        ..
                    } => (
                        vec![page],
                        if matches!(
                            view.pages[page].directive,
                            Some(PageOverride::BlankOpposite { .. })
                        ) {
                            "指定した白紙（末尾表紙より優先）"
                        } else {
                            "自動の単独・白紙"
                        },
                    ),
                    EditorUnitView::Single { page, .. } => (
                        vec![page],
                        if view.pages[page].directive == Some(PageOverride::Alone) {
                            "単独指定"
                        } else {
                            "自動の単独（横長・端など）"
                        },
                    ),
                };
                child.horizontal(|ui| {
                    match view.units[unit] {
                        EditorUnitView::Pair { first, second } => {
                            let (left, right) = if view.direction == ReadingDirection::Ltr {
                                (first, second)
                            } else {
                                (second, first)
                            };
                            page_card(ui, view, state, left, false, layout, actions, thumbnails);
                            page_card(ui, view, state, right, false, layout, actions, thumbnails);
                        }
                        EditorUnitView::Single {
                            page,
                            placement,
                            companion,
                        } => {
                            let slot = placement.screen_slot(view.direction);
                            if slot == ScreenSlot::Right {
                                companion_card(
                                    ui, view, state, companion, layout, actions, thumbnails,
                                );
                            }
                            page_card(ui, view, state, page, false, layout, actions, thumbnails);
                            if slot != ScreenSlot::Right {
                                companion_card(
                                    ui, view, state, companion, layout, actions, thumbnails,
                                );
                            }
                        }
                    };

                    ui.vertical(|ui| {
                        ui.add(
                            egui::Label::new(format!("{}組目 / {description}", unit + 1))
                                .truncate(),
                        );
                        ui.add(
                            egui::Label::new(
                                ids.into_iter()
                                    .map(|id| badge(view, id))
                                    .filter(|s| !s.is_empty())
                                    .collect::<Vec<_>>()
                                    .join(" / "),
                            )
                            .truncate(),
                        );
                    });
                });
                rectangles.push((unit, rect.union(child.min_rect())));
            }
            rectangles
        })
}
const PAGE_CARD_WIDTH: f32 = 76.0;
const PAGE_CARD_THUMB_HEIGHT: f32 = 52.0;
const PAGE_CARD_LABEL_GAP: f32 = 3.0;

fn page_card_label_font() -> egui::FontId {
    egui::FontId::proportional(12.0)
}

fn page_card_height(label_height: f32, thumbnail_height: f32) -> f32 {
    thumbnail_height + PAGE_CARD_LABEL_GAP + label_height
}

fn page_card(
    ui: &mut egui::Ui,
    view: &EditorView,
    state: &mut EditorUiState,
    id: usize,
    supplement: bool,
    layout: ResultRowLayout,
    _actions: &mut Vec<EditorUiAction>,
    thumbnails: &mut Vec<usize>,
) {
    let Some(page) = view.pages.get(id) else {
        return;
    };
    // The label gets its own band under the thumbnail, sized from the laid-out
    // text. A fixed card height let the label overlap the image with larger fonts.
    let label = ui.painter().layout_no_wrap(
        if page.missing {
            "見つからないページ".to_owned()
        } else {
            format!("{}ページ", page.physical_number)
        },
        page_card_label_font(),
        ui.visuals().text_color(),
    );
    let width = PAGE_CARD_WIDTH.max(label.size().x);
    let (rect, r) = ui.allocate_exact_size(
        egui::vec2(
            width,
            page_card_height(label.size().y, layout.thumbnail_height),
        ),
        Sense::click(),
    );
    r.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            ui.is_enabled(),
            if supplement {
                format!("末尾に添えた表紙: {}ページ", page.physical_number)
            } else {
                format!("{}ページ", page.physical_number)
            },
        )
    });
    let thumb_rect =
        egui::Rect::from_min_size(rect.min, egui::vec2(width, layout.thumbnail_height));
    if let Some((texture, size)) = page
        .thumbnail
        .filter(|_| !page.excluded_by_policy && !page.missing)
    {
        let fit = size
            * (thumb_rect.width() / size.x.max(1.0)).min(thumb_rect.height() / size.y.max(1.0));
        ui.painter().image(
            texture,
            egui::Rect::from_center_size(thumb_rect.center(), fit),
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        ui.painter().rect_filled(
            thumb_rect.shrink(1.0),
            3.0,
            ui.visuals().widgets.inactive.bg_fill,
        );
        if !page.excluded_by_policy
            && !page.missing
            && thumbnails.len() < 24
            && !thumbnails.contains(&id)
        {
            thumbnails.push(id);
        }
    }
    let label_pos = egui::pos2(
        rect.center().x - label.size().x / 2.0,
        thumb_rect.bottom() + PAGE_CARD_LABEL_GAP,
    );
    ui.painter()
        .galley(label_pos, label, ui.visuals().text_color());
    if state.selected_pages.contains(&id) {
        ui.painter().rect_stroke(
            rect,
            3.0,
            ui.visuals().selection.stroke,
            egui::StrokeKind::Inside,
        );
    }
    if r.clicked() {
        select_page(state, id);
    }
    r.on_hover_text(format!(
        "{}{}",
        page.name,
        if page.missing {
            " / 見つからないページ"
        } else if page.excluded_by_policy {
            " / ファイル種類の設定で非表示"
        } else {
            ""
        }
    ));
}

fn companion_card(
    ui: &mut egui::Ui,
    view: &EditorView,
    state: &mut EditorUiState,
    companion: EditorCompanionView,
    layout: ResultRowLayout,
    actions: &mut Vec<EditorUiAction>,
    thumbnails: &mut Vec<usize>,
) {
    match companion {
        EditorCompanionView::Vacant => {}
        EditorCompanionView::Cover(id) => {
            // Auxiliary copies do not become selection or drag sources.
            let saved_selection = state.selected_pages.clone();
            ui.add_enabled_ui(false, |ui| {
                page_card(ui, view, state, id, true, layout, actions, thumbnails)
            });
            state.selected_pages = saved_selection;
            ui.weak("補助");
        }
        EditorCompanionView::Blank => {
            let (rect, _) =
                ui.allocate_exact_size(egui::vec2(94.0, layout.blank_height), Sense::hover());
            let color = ui.visuals().weak_text_color().gamma_multiply(0.6);
            ui.painter()
                .rect_filled(rect, 3.0, ui.visuals().faint_bg_color);
            let stroke = egui::Stroke::new(1.0, color);
            for (a, b) in [
                (rect.left_top(), rect.right_top()),
                (rect.right_top(), rect.right_bottom()),
                (rect.right_bottom(), rect.left_bottom()),
                (rect.left_bottom(), rect.left_top()),
            ] {
                ui.painter()
                    .add(egui::Shape::dashed_line(&[a, b], stroke, 4.0, 3.0));
            }
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "この見開きの\n空き側",
                egui::FontId::proportional(11.0),
                ui.visuals().weak_text_color(),
            );
        }
    }
}

#[cfg(test)]
mod row_tests {
    use super::*;
    use crate::test_ui::scroll_layout::{HeightExpectation, ScrollLayout};

    fn fixture(count: usize) -> EditorView {
        EditorView {
            book_name: "row geometry".into(),
            saved: true,
            phase: EditorPhase::Editing,
            direction: ReadingDirection::Rtl,
            cover_enabled: true,
            cover: Some(0),
            pages: (0..count)
                .map(|id| EditorPageView {
                    id,
                    name: format!("page-{id}"),
                    physical_number: id + 1,
                    hidden: false,
                    missing: false,
                    excluded_by_policy: false,
                    thumbnail: None,
                    directive: Some(PageOverride::BlankOpposite {
                        page_side: PageSide::Leading,
                    }),
                })
                .collect(),
            page_order: (0..count).collect(),
            units: (0..count)
                .map(|page| EditorUnitView::Single {
                    page,
                    placement: SinglePlacement::Leading,
                    companion: EditorCompanionView::Blank,
                })
                .collect(),
            results_updating: false,
            can_undo: true,
            can_redo: true,
            can_save: true,
            can_remove: true,
            landing: String::new(),
            error: None,
        }
    }

    #[cfg(target_os = "windows")]
    mod native_dnd_tests {
        use super::*;
        use winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};

        /// Exercise the real native conversion and the editor's actual source
        /// rows, without creating a desktop window or fabricating egui Up events.
        struct SourceDragHarness {
            ctx: egui::Context,
            native: egui_winit::State,
            view: EditorView,
            state: EditorUiState,
            rows: [(egui::Id, egui::Rect); 2],
            native_events: Vec<egui::Event>,
            frame: u32,
        }

        impl SourceDragHarness {
            fn new() -> Self {
                struct NoDisplay;
                impl winit::raw_window_handle::HasDisplayHandle for NoDisplay {
                    fn display_handle(
                        &self,
                    ) -> Result<
                        winit::raw_window_handle::DisplayHandle<'_>,
                        winit::raw_window_handle::HandleError,
                    > {
                        Err(winit::raw_window_handle::HandleError::Unavailable)
                    }
                }
                let ctx = egui::Context::default();
                ctx.enable_accesskit();
                ctx.global_style_mut(|style| {
                    style.animation_time = 0.0;
                    style.scroll_animation = egui::style::ScrollAnimation::none();
                });
                let native = egui_winit::State::new(
                    ctx.clone(),
                    egui::ViewportId::ROOT,
                    &NoDisplay,
                    Some(1.0),
                    None,
                    None,
                );
                let mut harness = Self {
                    ctx,
                    native,
                    view: fixture(2),
                    state: EditorUiState::default(),
                    rows: [(egui::Id::NULL, egui::Rect::NOTHING); 2],
                    native_events: Vec::new(),
                    frame: 0,
                };
                for _ in 0..4 {
                    assert!(harness.run(&[]).is_empty());
                }
                harness
            }

            fn run(&mut self, events: &[WindowEvent]) -> Vec<EditorUiAction> {
                for event in events {
                    let _ = self
                        .native
                        .on_pointer_event(event, 1.0)
                        .expect("real native pointer event");
                }
                let mut input = self.native.egui_input_mut().take();
                self.native_events = input.events.clone();
                self.frame += 1;
                input.time = Some(f64::from(self.frame) / 60.0);
                input.screen_rect = Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(480.0, 320.0),
                ));
                let mut actions = Vec::new();
                let output =
                    crate::test_ui::headless_paint_output(self.ctx.run_pass(input, |ctx| {
                        ctx.root_ui(|root_ui| {
                            egui::CentralPanel::default().show(root_ui, |ui| {
                                source_list(
                                    ui,
                                    &self.view,
                                    &mut self.state,
                                    260.0,
                                    true,
                                    &mut actions,
                                    &mut Vec::new(),
                                );
                            });
                        });
                    }));
                let nodes = &output
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .expect("source row accessibility tree")
                    .nodes;
                for (index, label) in ["1: page-0", "2: page-1"].into_iter().enumerate() {
                    let (node_id, _) = nodes
                        .iter()
                        .find(|(_, node)| node.label() == Some(label))
                        .expect("actual composition source row");
                    // This is the high-entropy widget id emitted by egui itself.
                    let id = unsafe { egui::Id::from_high_entropy_bits(node_id.0) };
                    let response = self.ctx.read_response(id).expect("actual row response");
                    self.rows[index] = (id, response.rect);
                }
                output.drop_without_applying_deltas();
                actions
            }

            fn start_drag(&mut self, page: usize) {
                let (id, rect) = self.rows[page];
                let center = rect.center();
                assert!(
                    self.run(&[
                        cursor(center),
                        mouse(ElementState::Pressed, MouseButton::Left)
                    ])
                    .is_empty()
                );
                assert!(
                    self.run(&[cursor(center + egui::vec2(20.0, 0.0))])
                        .is_empty()
                );
                assert_eq!(self.ctx.dragged_id(), Some(id), "drag the real source row");
                assert_eq!(
                    egui::DragAndDrop::payload::<DragItem>(&self.ctx)
                        .expect("source row published its drag payload")
                        .0,
                    page
                );
            }

            fn assert_unknown_release_ended_drag(&self, source: egui::Id) {
                assert!(self.native_events.iter().any(|event| matches!(
                    event,
                    egui::Event::PointerButtonReleased {
                        button: egui::PointerButton::Primary,
                        ..
                    }
                )));
                assert!(!self.ctx.input(|input| input.pointer.primary_down()));
                assert!(self.ctx.input(|input| input.pointer.primary_released()));
                assert_eq!(self.ctx.dragged_id(), None, "ordinary drag must end");
                assert_eq!(self.ctx.drag_stopped_id(), Some(source));
                assert!(!egui::DragAndDrop::has_any_payload(&self.ctx));
            }

            fn assert_fresh_drag_still_reorders(&mut self) {
                self.start_drag(0);
                let target = self.rows[1].1.center();
                assert!(self.run(&[cursor(target)]).is_empty());
                assert_eq!(
                    self.run(&[mouse(ElementState::Released, MouseButton::Left)]),
                    vec![EditorUiAction::MovePage { page: 0, before: 1 }],
                    "a fresh positioned release must retain ordinary page reordering"
                );
                assert!(!egui::DragAndDrop::has_any_payload(&self.ctx));
            }
        }

        fn cursor(pos: egui::Pos2) -> WindowEvent {
            WindowEvent::CursorMoved {
                device_id: DeviceId::dummy(),
                position: winit::dpi::PhysicalPosition::new(f64::from(pos.x), f64::from(pos.y)),
            }
        }

        fn mouse(state: ElementState, button: MouseButton) -> WindowEvent {
            WindowEvent::MouseInput {
                device_id: DeviceId::dummy(),
                state,
                button,
            }
        }

        fn leave() -> WindowEvent {
            WindowEvent::CursorLeft {
                device_id: DeviceId::dummy(),
            }
        }

        #[test]
        fn native_unknown_release_before_same_batch_move_cannot_reorder_source_pages() {
            let mut harness = SourceDragHarness::new();
            harness.start_drag(0);
            let source = harness.rows[0].0;
            let target = harness.rows[1].1.center();
            assert!(
                harness
                    .run(&[cursor(egui::pos2(-20.0, target.y)), leave()])
                    .is_empty()
            );
            assert!(
                harness
                    .run(&[
                        mouse(ElementState::Released, MouseButton::Left),
                        cursor(target)
                    ])
                    .is_empty(),
                "later Move must not provide a position for the earlier native Up"
            );
            harness.assert_unknown_release_ended_drag(source);
            assert!(
                harness.run(&[]).is_empty(),
                "cancelled payload must not replay"
            );
            harness.assert_fresh_drag_still_reorders();
        }

        #[test]
        fn native_unknown_release_after_gone_cannot_drop_at_lingering_interact_position() {
            let mut harness = SourceDragHarness::new();
            harness.start_drag(0);
            let source = harness.rows[0].0;
            let target = harness.rows[1].1.center();
            assert!(harness.run(&[cursor(target)]).is_empty());
            assert!(
                harness
                    .run(&[leave(), mouse(ElementState::Released, MouseButton::Left)])
                    .is_empty(),
                "PointerGone retains interact_pos, which is not a release coordinate"
            );
            assert_eq!(harness.ctx.pointer_latest_pos(), None);
            assert_eq!(harness.ctx.pointer_interact_pos(), Some(target));
            harness.assert_unknown_release_ended_drag(source);
            assert!(harness.run(&[cursor(target)]).is_empty());
            harness.assert_fresh_drag_still_reorders();
        }

        #[test]
        fn native_unknown_release_does_not_reuse_earlier_positioned_release_authorization() {
            let mut harness = SourceDragHarness::new();
            harness.start_drag(0);
            let source = harness.rows[0].0;
            let origin = harness.rows[0].1.center();
            let target = harness.rows[1].1.center();
            assert!(
                harness
                    .run(&[
                        cursor(egui::pos2(-20.0, target.y)),
                        mouse(ElementState::Released, MouseButton::Left),
                        cursor(origin),
                        mouse(ElementState::Pressed, MouseButton::Left),
                        leave(),
                        mouse(ElementState::Released, MouseButton::Left),
                        cursor(target),
                    ])
                    .is_empty(),
                "earlier positioned terminal outside the editor cannot authorize the last unknown Up"
            );
            assert!(
                harness.native_events.iter().any(|event| matches!(
                    event,
                    egui::Event::PointerButton { pressed: false, .. }
                ))
            );
            harness.assert_unknown_release_ended_drag(source);
            harness.assert_fresh_drag_still_reorders();
        }

        #[test]
        fn native_unknown_release_does_not_drop_or_clear_a_later_pending_drag_in_the_same_batch() {
            let mut harness = SourceDragHarness::new();
            harness.start_drag(0);
            let first_source = harness.rows[0].0;
            let (second_source, second_rect) = harness.rows[1];
            assert!(
                harness
                    .run(&[cursor(egui::pos2(-20.0, second_rect.center().y)), leave()])
                    .is_empty()
            );
            let second_origin = second_rect.center();
            assert!(
                harness
                    .run(&[
                        mouse(ElementState::Released, MouseButton::Left),
                        cursor(second_origin),
                        mouse(ElementState::Pressed, MouseButton::Left),
                        cursor(second_origin + egui::vec2(20.0, 0.0)),
                    ])
                    .is_empty(),
                "the old terminal cannot drop either operation's payload"
            );
            assert!(harness.ctx.input(|input| input.pointer.primary_down()));
            assert_eq!(harness.ctx.drag_stopped_id(), Some(first_source));
            assert_eq!(harness.ctx.dragged_id(), None);
            let new_response = harness.ctx.read_response(second_source).unwrap();
            // click_and_drag deliberately remains undecided in any frame
            // containing its new press, even when that frame also moves it.
            assert!(!new_response.dragged() && !new_response.drag_started());
            assert!(new_response.is_pointer_button_down_on());
            assert_eq!(
                harness.ctx.input(|input| input.pointer.press_origin()),
                Some(second_origin)
            );
            assert!(
                !egui::DragAndDrop::has_any_payload(&harness.ctx),
                "the old cancelled payload is retired before the new drag starts"
            );
            assert!(harness.run(&[]).is_empty());
            assert_eq!(harness.ctx.dragged_id(), Some(second_source));
            let new_response = harness.ctx.read_response(second_source).unwrap();
            assert!(new_response.drag_started() && new_response.dragged());
            assert!(new_response.is_pointer_button_down_on());
            assert_eq!(
                egui::DragAndDrop::payload::<DragItem>(&harness.ctx)
                    .expect("new drag must survive the old release's end-pass cleanup")
                    .0,
                1
            );
            let target = harness.rows[0].1.center();
            assert!(harness.run(&[cursor(target)]).is_empty());
            assert_eq!(
                harness.run(&[mouse(ElementState::Released, MouseButton::Left)]),
                vec![EditorUiAction::MovePage { page: 1, before: 0 }]
            );
            assert!(!egui::DragAndDrop::has_any_payload(&harness.ctx));
        }

        #[test]
        fn native_positioned_release_drops_at_its_position_before_a_later_move() {
            let mut harness = SourceDragHarness::new();
            harness.start_drag(0);
            let source = harness.rows[0].0;
            let target = harness.rows[1].1.center();
            let later = egui::pos2(-20.0, target.y);
            assert!(harness.run(&[cursor(target)]).is_empty());
            assert_eq!(
                harness.run(&[
                    mouse(ElementState::Released, MouseButton::Left),
                    cursor(later),
                ]),
                vec![EditorUiAction::MovePage { page: 0, before: 1 }],
                "the actual Up coordinate determines the drop, rather than final hover"
            );
            assert_eq!(harness.ctx.pointer_latest_pos(), Some(later));
            assert_eq!(
                harness
                    .ctx
                    .read_response(source)
                    .unwrap()
                    .interact_pointer_pos(),
                Some(target),
                "a stopped response retains its own release position"
            );
            assert!(!egui::DragAndDrop::has_any_payload(&harness.ctx));
        }

        #[test]
        fn native_unknown_release_preserves_a_fresh_pending_drag_on_the_same_source() {
            let mut harness = SourceDragHarness::new();
            harness.start_drag(0);
            let (source, rect) = harness.rows[0];
            assert!(
                harness
                    .run(&[cursor(egui::pos2(-20.0, rect.center().y)), leave()])
                    .is_empty()
            );
            let origin = rect.center();
            let moved = origin + egui::vec2(20.0, 0.0);
            assert!(
                harness
                    .run(&[
                        mouse(ElementState::Released, MouseButton::Left),
                        cursor(origin),
                        mouse(ElementState::Pressed, MouseButton::Left),
                        cursor(moved),
                    ])
                    .is_empty()
            );
            let response = harness.ctx.read_response(source).unwrap();
            assert!(!response.dragged() && !response.drag_started());
            assert!(response.is_pointer_button_down_on());
            assert!(
                response.drag_stopped(),
                "the previous drag ended while the new press is still pending"
            );
            assert_eq!(response.drag_stopped_pos(), None);
            assert_eq!(response.interact_pointer_pos(), Some(moved));
            assert_eq!(
                harness.ctx.input(|input| input.pointer.press_origin()),
                Some(origin)
            );
            assert!(!egui::DragAndDrop::has_any_payload(&harness.ctx));
            // is_decidedly_dragging excludes the press frame; the retained
            // new hold and its recorded movement start the drag next pass.
            assert!(harness.run(&[]).is_empty());
            let response = harness.ctx.read_response(source).unwrap();
            assert!(response.dragged() && response.drag_started());
            assert!(response.is_pointer_button_down_on());
            assert!(!response.drag_stopped());
            assert_eq!(
                egui::DragAndDrop::payload::<DragItem>(&harness.ctx)
                    .expect("fresh same-source drag publishes a new payload")
                    .0,
                0
            );
            let target = harness.rows[1].1.center();
            assert!(harness.run(&[cursor(target)]).is_empty());
            assert_eq!(
                harness.run(&[mouse(ElementState::Released, MouseButton::Left)]),
                vec![EditorUiAction::MovePage { page: 0, before: 1 }]
            );
            assert!(!egui::DragAndDrop::has_any_payload(&harness.ctx));
        }

        #[test]
        fn native_positioned_drop_and_pending_same_source_drag_keep_separate_payloads() {
            let mut harness = SourceDragHarness::new();
            harness.start_drag(0);
            let (source, rect) = harness.rows[0];
            let target = harness.rows[1].1.center();
            let origin = rect.center();
            let moved = origin + egui::vec2(20.0, 0.0);
            assert_eq!(
                harness.run(&[
                    cursor(target),
                    mouse(ElementState::Released, MouseButton::Left),
                    cursor(origin),
                    mouse(ElementState::Pressed, MouseButton::Left),
                    cursor(moved),
                ]),
                vec![EditorUiAction::MovePage { page: 0, before: 1 }],
                "the new pending press must preserve the old qualified drop"
            );
            let response = harness.ctx.read_response(source).unwrap();
            assert!(!response.drag_started() && !response.dragged());
            assert!(response.is_pointer_button_down_on());
            assert!(response.drag_stopped());
            assert_eq!(response.drag_stopped_pos(), Some(target));
            assert_eq!(response.interact_pointer_pos(), Some(moved));
            assert_eq!(
                harness.ctx.input(|input| input.pointer.press_origin()),
                Some(origin)
            );
            assert!(
                !egui::DragAndDrop::has_any_payload(&harness.ctx),
                "taking the old qualified drop retires its payload while the next press is pending"
            );
            assert!(harness.run(&[]).is_empty());
            let response = harness.ctx.read_response(source).unwrap();
            assert!(response.drag_started() && response.dragged());
            assert!(!response.drag_stopped());
            assert_eq!(response.interact_pointer_pos(), Some(moved));
            assert_eq!(
                egui::DragAndDrop::payload::<DragItem>(&harness.ctx)
                    .expect("taking the old drop must preserve the new held payload")
                    .0,
                0
            );
            assert!(harness.run(&[cursor(target)]).is_empty());
            assert_eq!(
                harness.run(&[mouse(ElementState::Released, MouseButton::Left)]),
                vec![EditorUiAction::MovePage { page: 0, before: 1 }],
                "the second operation retains its own positioned release"
            );
            assert!(!egui::DragAndDrop::has_any_payload(&harness.ctx));
        }
    }

    #[test]
    fn section1202_confirmation_reopens_and_stays_above_pressed_editor() {
        use egui_kittest::kittest::{NodeT, Queryable};
        for confirmation in [EditorConfirmation::Remove, EditorConfirmation::Reload] {
            let id = egui::Id::unique("section1202_editor");
            let parent = egui::LayerId::new(egui::Order::Foreground, id);
            let child = egui::LayerId::new(egui::Order::Foreground, id.with("confirmation"));
            let mut view = fixture(2);
            view.error = Some("external change".into());
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(1093.0, 614.0))
                .build_ui_state(
                    move |ui, state: &mut (EditorUiState, Vec<EditorUiAction>)| {
                        state.1 =
                            show_window(ui.ctx(), id, &view, &mut state.0, DialogKeys::default());
                    },
                    (EditorUiState::default(), Vec::new()),
                );
            h.run_steps(6);
            let opening_label = if confirmation == EditorConfirmation::Remove {
                "構成を解除"
            } else {
                "ページを読み直す"
            };
            let accept = if confirmation == EditorConfirmation::Remove {
                "解除する"
            } else {
                "読み直す"
            };
            // First opening establishes the retained order, then cancel normally.
            h.get_by_label(opening_label).click();
            h.run_steps(6);
            h.get_all_by_label("キャンセル")
                .find(|node| !node.accesskit_node().is_disabled())
                .unwrap()
                .click();
            h.run_steps(6);
            assert_eq!(h.state().0.confirmation, EditorConfirmation::None);
            // Raise the parent through a real press after closing the child.
            let outside = egui::pos2(30.0, 40.0);
            assert_eq!(h.ctx.layer_id_at(outside), Some(parent));
            h.input_mut().events.extend([
                egui::Event::PointerMoved(outside),
                egui::Event::PointerButton {
                    pos: outside,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: outside,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
            h.run_steps(1);
            let pos = h.get_by_label(opening_label).rect().center();
            h.event(egui::Event::PointerMoved(pos));
            h.run_steps(1);
            h.input_mut()
                .events
                .extend([true, false].map(|pressed| egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }));
            h.run_steps(1);
            assert_eq!(h.state().0.confirmation, confirmation);
            let assert_above = |ctx: &egui::Context| {
                let layers: Vec<_> = ctx.memory(|m| m.layer_ids().collect());
                assert!(
                    layers.iter().position(|l| *l == child).unwrap()
                        > layers.iter().position(|l| *l == parent).unwrap()
                );
            };
            assert_above(&h.ctx);
            // The very next pass combines movement and an outside press,
            // without an explicit raise replacing the real interaction route.
            let parent_rect = egui::AreaState::load(&h.ctx, parent.id).unwrap().rect();
            let child_rect = egui::AreaState::load(&h.ctx, child.id).unwrap().rect();
            assert!(parent_rect.contains(outside));
            assert!(!child_rect.contains(outside));
            h.input_mut().events.extend([
                egui::Event::PointerMoved(outside),
                egui::Event::PointerButton {
                    pos: outside,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
            h.run_steps(1);
            assert_above(&h.ctx);
            h.input_mut().events.push(egui::Event::PointerButton {
                pos: outside,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            });
            h.run_steps(1);
            assert_above(&h.ctx);
            // Also retain the stronger explicit-raise regression separately.
            h.ctx.move_to_top(parent);
            h.run_steps(1);
            assert_above(&h.ctx);
            let pos = h.get_by_label(accept).rect().center();
            h.event(egui::Event::PointerMoved(pos));
            h.run_steps(1);
            h.input_mut()
                .events
                .extend([true, false].map(|pressed| egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }));
            h.run_steps(1);
            assert_eq!(h.state().0.confirmation, EditorConfirmation::None);
            assert!(
                h.state()
                    .1
                    .contains(&if confirmation == EditorConfirmation::Remove {
                        EditorUiAction::Remove
                    } else {
                        EditorUiAction::Reload
                    })
            );
        }
    }

    #[test]
    fn confirmation_keeps_editor_fill_opaque_under_modal_backdrop() {
        fn covering_fill(
            shape: &egui::Shape,
            interior: egui::Rect,
            screen: egui::Rect,
        ) -> Option<&egui::epaint::RectShape> {
            match shape {
                egui::Shape::Vec(shapes) => shapes
                    .iter()
                    .find_map(|shape| covering_fill(shape, interior, screen)),
                egui::Shape::Rect(rect)
                    if rect.rect.contains_rect(interior)
                        && rect.rect.width() < screen.width()
                        // A translucent blurred shadow is not the window fill.
                        && rect.blur_width == 0.0
                        && rect.fill.a() > 0 =>
                {
                    Some(rect)
                }
                _ => None,
            }
        }
        for theme in [
            crate::os_theme::ResolvedTheme::Light,
            crate::os_theme::ResolvedTheme::Dark,
        ] {
            for scale in [1.0, 2.0] {
                for confirmation in [EditorConfirmation::Remove, EditorConfirmation::Reload] {
                    let ctx = egui::Context::default();
                    crate::os_theme::apply_resolved(&ctx, theme);
                    ctx.global_style_mut(|style| {
                        style.animation_time = 0.0;
                        // A non-default alpha catches accidental resets to the default.
                        style.visuals.disabled_alpha = 0.23;
                    });
                    let styles = [
                        ctx.style_of(egui::Theme::Light),
                        ctx.style_of(egui::Theme::Dark),
                    ];
                    let preference = ctx.options(|options| options.theme_preference);
                    let screen = egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1093.0, 614.0) / scale,
                    );
                    let id = egui::Id::unique("opaque_editor");
                    let view = fixture(8);
                    let mut state = EditorUiState {
                        confirmation,
                        ..Default::default()
                    };
                    let mut output = egui::FullOutput::default();
                    for _ in 0..6 {
                        std::mem::take(&mut output).drop_without_applying_deltas();
                        output = crate::test_ui::headless_paint_output(ctx.run_pass(
                            egui::RawInput {
                                screen_rect: Some(screen),
                                ..Default::default()
                            },
                            |ctx| {
                                // Stand in for the bright page behind the editor.
                                ctx.layer_painter(egui::LayerId::background()).rect_filled(
                                    screen,
                                    0.0,
                                    Color32::MAGENTA,
                                );
                                show_window(ctx, id, &view, &mut state, DialogKeys::default());
                            },
                        ));
                    }
                    let interior = ctx
                        .memory(|memory| memory.area_rect(id))
                        .unwrap()
                        .shrink(20.0);
                    // Inspect emitted paint, not a golden PNG or the input style:
                    // one opaque fill must cover the editor interior and hide
                    // any page texture/color underneath it.
                    let (window_index, window) = output
                        .shapes
                        .iter()
                        .enumerate()
                        .find_map(|(index, clipped)| {
                            if clipped.clip_rect.contains_rect(interior)
                                && let Some(rect) = covering_fill(&clipped.shape, interior, screen)
                            {
                                Some((index, rect))
                            } else {
                                None
                            }
                        })
                        .expect("painted editor background");
                    assert_eq!(
                        window.fill.a(),
                        255,
                        "{theme:?}/{scale}/{confirmation:?}: page must not show through {window:?}"
                    );
                    let backdrop_index = output.shapes.iter().position(|clipped| matches!(&clipped.shape,
                        egui::Shape::Rect(rect) if rect.rect == screen && rect.fill == Color32::from_black_alpha(100)
                    )).expect("default modal dark backdrop");
                    assert!(
                        window_index < backdrop_index,
                        "darken the opaque editor from above"
                    );
                    output.drop_without_applying_deltas();
                    for (theme, style) in [egui::Theme::Light, egui::Theme::Dark]
                        .into_iter()
                        .zip(&styles)
                    {
                        assert!(
                            std::sync::Arc::ptr_eq(&ctx.style_of(theme), style),
                            "editor style must not leak"
                        );
                    }
                    assert_eq!(ctx.options(|options| options.theme_preference), preference);
                }
            }
        }
    }

    #[test]
    fn confirmation_denied_enter_does_not_activate_focused_button() {
        use egui_kittest::kittest::{NodeT, Queryable};
        for accept in [true, false] {
            let view = fixture(2);
            let mut state = EditorUiState {
                confirmation: EditorConfirmation::Remove,
                ..Default::default()
            };
            let mut fonts_ready = false;
            let mut h = crate::test_ui::builder()
                .with_size(egui::vec2(1093.0, 614.0))
                .build_ui_state(
                    move |root_ui, actions: &mut Vec<EditorUiAction>| {
                        let ctx = &root_ui.ctx().clone();
                        if !fonts_ready {
                            crate::ui_fonts::configure_fonts(ctx);
                            fonts_ready = true;
                            ctx.request_repaint();
                            return;
                        }
                        *actions = show_window(
                            ctx,
                            egui::Id::unique("denied_enter"),
                            &view,
                            &mut state,
                            DialogKeys::default(),
                        );
                    },
                    Vec::new(),
                );
            h.run_steps(6);
            let node = h
                .get_all_by_label(if accept {
                    "解除する"
                } else {
                    "キャンセル"
                })
                .find(|node| {
                    let id = unsafe {
                        egui::Id::from_high_entropy_bits(
                            (u128::from(node.accesskit_node().id()) >> 64) as u64,
                        )
                    };
                    h.ctx
                        .read_response(id)
                        .is_some_and(|response| response.enabled())
                })
                .unwrap();
            node.focus();
            h.step();
            assert!(h.ctx.memory(|memory| memory.focused().is_some()));
            h.key_press(egui::Key::Enter);
            h.step();
            assert!(
                h.state()
                    .iter()
                    .all(|action| matches!(action, EditorUiAction::RequestThumbnails(_))),
                "helper-denied Enter: {:?}",
                h.state()
            );
            assert!(h.query_by_label("解除する").is_some());
        }
    }

    #[test]
    fn confirmation_modal_bounds_keep_actions_outside_long_scroll_body() {
        for physical in [egui::vec2(1093.0, 614.0), egui::vec2(1366.0, 728.0)] {
            for scale in [1.0, 2.0] {
                for confirmation in [EditorConfirmation::Remove, EditorConfirmation::Reload] {
                    let ctx = egui::Context::default();
                    crate::ui_fonts::configure_fonts(&ctx);
                    let mut view = fixture(8);
                    view.error = Some("長いエラーの説明と変更された書庫のパス。".repeat(200));
                    let mut state = EditorUiState {
                        confirmation,
                        ..Default::default()
                    };
                    let id = egui::Id::unique("confirmation_bounds");
                    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, physical / scale);
                    for _ in 0..6 {
                        let _ = ctx
                            .run_pass(
                                egui::RawInput {
                                    screen_rect: Some(screen),
                                    viewports: [(
                                        egui::ViewportId::ROOT,
                                        egui::ViewportInfo {
                                            native_pixels_per_point: Some(scale),
                                            ..Default::default()
                                        },
                                    )]
                                    .into_iter()
                                    .collect(),
                                    ..Default::default()
                                },
                                |ctx| {
                                    crate::test_ui::assert_logical_viewport(
                                        ctx,
                                        physical / scale,
                                        scale,
                                    );
                                    show_window(ctx, id, &view, &mut state, DialogKeys::default());
                                },
                            )
                            .drop_without_applying_deltas();
                    }
                    let (heading, accept, accept_hit, cancel, cancel_hit, actual) = ctx
                        .data(|data| {
                            data.get_temp::<(
                                egui::Rect,
                                egui::Rect,
                                egui::Rect,
                                egui::Rect,
                                egui::Rect,
                                egui::Rect,
                            )>(
                                id.with("confirmation").with("geometry")
                            )
                        })
                        .unwrap();
                    assert!(
                        screen.shrink(4.0).contains_rect(actual),
                        "{physical:?}/{scale}/{confirmation:?}: {actual:?}"
                    );
                    assert!(screen.contains_rect(heading));
                    assert!(screen.contains_rect(accept) && accept_hit.contains_rect(accept));
                    assert!(screen.contains_rect(cancel) && cancel_hit.contains_rect(cancel));
                    assert!(heading.bottom() < accept.top());
                }
            }
        }
    }

    #[test]
    fn fixed_footer_is_contained_when_body_natural_height_overflows() {
        for (width, height) in [(1093.0, 614.0), (1366.0, 728.0)] {
            for scale in [1.0, 2.0] {
                for phase in [
                    EditorPhase::Preparing,
                    EditorPhase::Editing,
                    EditorPhase::Saving,
                    EditorPhase::Reloading,
                    EditorPhase::Blocked,
                ] {
                    for confirmation in [EditorConfirmation::None, EditorConfirmation::Remove] {
                        let ctx = egui::Context::default();
                        crate::ui_fonts::configure_fonts(&ctx);
                        let mut view = fixture(600);
                        view.phase = phase;
                        view.error = Some(
                            "長いエラー文とパスを含む本文が操作行を押し出さないことを確認します。"
                                .repeat(80),
                        );
                        let mut state = EditorUiState {
                            confirmation,
                            selected_pages: vec![1],
                            ..Default::default()
                        };
                        let screen = egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width / scale, height / scale),
                        );
                        for _ in 0..5 {
                            let _ = ctx
                                .run_pass(
                                    egui::RawInput {
                                        screen_rect: Some(screen),
                                        viewports: [(
                                            egui::ViewportId::ROOT,
                                            egui::ViewportInfo {
                                                native_pixels_per_point: Some(scale),
                                                ..Default::default()
                                            },
                                        )]
                                        .into_iter()
                                        .collect(),
                                        ..Default::default()
                                    },
                                    |ctx| {
                                        crate::test_ui::assert_logical_viewport(
                                            ctx,
                                            egui::vec2(width / scale, height / scale),
                                            scale,
                                        );
                                        show_window(
                                            ctx,
                                            egui::Id::unique("footer_geometry_window"),
                                            &view,
                                            &mut state,
                                            DialogKeys::default(),
                                        );
                                    },
                                )
                                .drop_without_applying_deltas();
                        }
                        let geometry = ctx
                            .data(|data| {
                                data.get_temp::<EditorGeometry>(egui::Id::unique(
                                    "composition_editor_geometry",
                                ))
                            })
                            .unwrap();
                        assert!(
                            screen.contains_rect(geometry.surface),
                            "surface escapes screen: {phase:?}/{confirmation:?} scale={scale}"
                        );
                        assert!(
                            geometry.footer.contains_rect(geometry.actual_footer),
                            "natural footer escapes its budget: {phase:?}/{confirmation:?} scale={scale}: {:?} vs {:?}",
                            geometry.actual_footer,
                            geometry.footer
                        );
                        assert!(
                            geometry.footer_clip.contains_rect(geometry.actual_footer),
                            "footer interactions clipped: {phase:?}/{confirmation:?} scale={scale}"
                        );
                        assert!(
                            geometry.body.bottom() <= geometry.footer.top(),
                            "body and footer overlap"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn bounded_result_cards_share_viewport_geometry_with_companions() {
        for scale in [1.0, 2.0] {
            for height in [64.0, 160.0] {
                for direction in [ReadingDirection::Ltr, ReadingDirection::Rtl] {
                    for companion in [
                        EditorCompanionView::Vacant,
                        EditorCompanionView::Blank,
                        EditorCompanionView::Cover(0),
                    ] {
                        let ctx = egui::Context::default();
                        crate::ui_fonts::configure_fonts(&ctx);
                        let mut view = fixture(2);
                        view.direction = direction;
                        view.units = vec![EditorUnitView::Single {
                            page: 1,
                            placement: SinglePlacement::Leading,
                            companion,
                        }];
                        let mut state = EditorUiState::default();
                        for _ in 0..3 {
                            ctx.run_ui(
                                egui::RawInput {
                                    screen_rect: Some(egui::Rect::from_min_size(
                                        egui::Pos2::ZERO,
                                        egui::vec2(620.0, 480.0),
                                    )),
                                    viewports: [(
                                        egui::ViewportId::ROOT,
                                        egui::ViewportInfo {
                                            native_pixels_per_point: Some(scale),
                                            ..Default::default()
                                        },
                                    )]
                                    .into_iter().collect(),
                                    ..Default::default()
                                },
                                |ui| {
                                    crate::test_ui::assert_logical_viewport(
                                        ui.ctx(),
                                        egui::vec2(620.0, 480.0),
                                        scale,
                                    );
                                    egui::CentralPanel::default().show(ui, |ui| {
                                        let layout = result_row_layout(ui, height);
                                        if height == 160.0 {
                                            assert_eq!(layout.thumbnail_height, PAGE_CARD_THUMB_HEIGHT);
                                        } else {
                                            assert!(layout.thumbnail_height < PAGE_CARD_THUMB_HEIGHT);
                                        }
                                        let output = unit_list(
                                            ui,
                                            &view,
                                            &mut state,
                                            height,
                                            false,
                                            &mut vec![],
                                            &mut vec![],
                                        );
                                        assert_eq!(output.inner.len(), 1);
                                        assert!(
                                            output.inner_rect.contains_rect(output.inner[0].1),
                                            "whole card and companion must fit actual viewport: scale={scale} height={height} row={:?} viewport={:?}",
                                            output.inner[0].1, output.inner_rect,
                                        );
                                        ScrollLayout::from_output(&output).assert_height(
                                            HeightExpectation::Fits,
                                            ctx.content_rect(),
                                            ctx.pixels_per_point(),
                                        );
                                    });
                                },
                            ).drop_without_applying_deltas();
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn short_result_list_fits_without_unnecessary_scroll() {
        let ctx = egui::Context::default();
        let view = fixture(2);
        let mut state = EditorUiState::default();
        for _ in 0..3 {
            let _ = ctx
                .run_pass(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(620.0, 640.0),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        ctx.root_ui(|root_ui| {
                            egui::CentralPanel::default().show(root_ui, |ui| {
                                let output = unit_list(
                                    ui,
                                    &view,
                                    &mut state,
                                    540.0,
                                    true,
                                    &mut vec![],
                                    &mut vec![],
                                );
                                ScrollLayout::from_output(&output).assert_height(
                                    HeightExpectation::Fits,
                                    ctx.content_rect(),
                                    ctx.pixels_per_point(),
                                );
                                assert_eq!(output.inner.len(), 2);
                                assert!(output.inner[0].1.bottom() <= output.inner[1].1.top());
                            })
                        });
                    },
                )
                .drop_without_applying_deltas();
        }
    }

    #[test]
    fn result_rows_have_one_allocation_and_do_not_overlap_across_virtual_transitions() {
        for scale in [1.0, 2.0] {
            let ctx = egui::Context::default();
            ctx.global_style_mut(|style| {
                style.scroll_animation = egui::style::ScrollAnimation::none()
            });
            let view = fixture(100);
            let mut state = EditorUiState::default();
            let mut previous_layout = None;
            let mut origin: Option<f32> = None;
            let mut first_indices = Vec::new();
            for frame in 0..12 {
                let _ = ctx.run_pass(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(620.0, 420.0),
                        )),
                        viewports: [(
                            egui::ViewportId::ROOT,
                            egui::ViewportInfo {
                                native_pixels_per_point: Some(scale),
                                ..Default::default()
                            },
                        )]
                        .into_iter().collect(),
                        events: if frame >= 4 {
                            vec![
                                egui::Event::PointerMoved(egui::pos2(300.0, 250.0)),
                                egui::Event::MouseWheel {
                                    unit: egui::MouseWheelUnit::Point,
                                    delta: egui::vec2(0.0, -800.0),
                                    modifiers: egui::Modifiers::NONE,
                                 phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown,},
                            ]
                        } else {
                            vec![]
                        },
                        ..Default::default()
                    },
                    |ctx| {
                        crate::test_ui::assert_logical_viewport(
                            ctx,
                            egui::vec2(620.0, 420.0),
                            scale,
                        );
                        ctx.root_ui(|root_ui| egui::CentralPanel::default().show(root_ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 13.0;
                            let pitch = result_row_layout(ui, 360.0).row_height + ui.spacing().item_spacing.y;
                            // egui draws from begin()'s loaded offset, and only
                            // applies this frame's wheel in end(). Output.state
                            // therefore describes the next render's offset.
                            let scroll_id = ui.make_persistent_id(egui::IdSalt::new("composition_units"));
                            let rendered_offset = egui::scroll_area::State::load(ctx, scroll_id)
                                .unwrap_or_default().clamped_offset().y;
                            let output =
                                unit_list(ui, &view, &mut state, 360.0, true, &mut vec![], &mut vec![]);
                            assert_eq!(output.id, scroll_id, "rendered offset belongs to the real ScrollArea");
                            let layout = ScrollLayout::from_output(&output);
                            layout.assert_height(
                                HeightExpectation::Scrolls,
                                ctx.content_rect(),
                                ctx.pixels_per_point(),
                            );
                            for pair in output.inner.windows(2) {
                                assert!(
                                    pair[0].1.bottom() <= pair[1].1.top(),
                                    "adjacent actual content overlaps: {pair:?}"
                                );
                                assert!(
                                    (pair[1].1.top() - pair[0].1.top() - pitch).abs() < 1.0 / scale,
                                    "actual pitch differs from virtual row pitch"
                                );
                            }
                            if let Some(&(index, rect)) = output.inner.first() {
                                first_indices.push(index);
                                let current_origin =
                                    rect.top() + rendered_offset - index as f32 * pitch;
                                assert!((current_origin - layout.inner.top()).abs() <= 1.0 / scale,
                                    "drawn rows do not match the actual viewport origin: {current_origin} vs {:?}", layout.inner);
                                if frame >= 3 {
                                    if let Some(origin) = origin {
                                        assert!(
                                            (current_origin - origin).abs() <= 1.0 / scale,
                                            "virtual row transition shifted content"
                                        );
                                    } else {
                                        origin = Some(current_origin);
                                    }
                                }
                            }
                            if frame == 3 {
                                previous_layout = Some(layout);
                            }
                            if frame == 11 {
                                assert!(layout.offset.y > previous_layout.unwrap().offset.y);
                            }
                        }));
                    },
                ).drop_without_applying_deltas();
            }
            assert!(
                first_indices.iter().any(|&index| index > 0),
                "wheel never crossed a virtual row boundary"
            );
        }
    }
}
