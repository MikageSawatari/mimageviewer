//! A modal, read-only selection of one grid item's name. No persistent state.
use crate::app::{App, ViewerContextId};
use crate::search_request::SearchRequest;
use crate::ui_pinned_search::PinnedSearchKind as Kind;
use eframe::egui;
use std::collections::HashSet;

const SEARCH_TARGETS: [(Kind, &str); 3] = [
    (Kind::Everything, "Everything で探す"),
    (Kind::Metadata, "アイテム検索で探す"),
    (Kind::Local, "この場所で絞り込む"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NamePart {
    text: String,
    range: (usize, usize),
}

fn is_separator(c: char) -> bool {
    c.is_whitespace() || "_ -.,;+&#=~～[](){}【】「」『』（）［］＜＞<>〈〉《》".contains(c)
}

fn name_parts(name: &str) -> Vec<NamePart> {
    let mut parts = Vec::new();
    let mut seen = HashSet::new();
    let mut start = None;
    for (index, (byte, c)) in name
        .char_indices()
        .chain(std::iter::once((name.len(), ' ')))
        .enumerate()
    {
        if is_separator(c) {
            if let Some((begin, begin_byte)) = start.take() {
                let text = name[begin_byte..byte].to_owned();
                if seen.insert(text.clone()) {
                    parts.push(NamePart {
                        text,
                        range: (begin, index),
                    });
                }
            }
        } else {
            start.get_or_insert((index, byte));
        }
    }
    parts
}

fn char_slice(text: &str, (start, end): (usize, usize)) -> &str {
    let byte_at = |index| {
        text.char_indices()
            .nth(index)
            .map_or(text.len(), |(byte, _)| byte)
    };
    &text[byte_at(start)..byte_at(end)]
}

fn has_parts_row(name: &str, parts: &[NamePart]) -> bool {
    !parts.is_empty() && !(parts.len() == 1 && parts[0].range == (0, name.chars().count()))
}

#[derive(Clone, Copy)]
pub(crate) struct NamePartOwner {
    index: usize,
    items_generation: u64,
    context_id: ViewerContextId,
}

#[derive(Clone)]
pub(crate) struct NamePartDialog {
    name: String,
    parts: Vec<NamePart>,
    owner: NamePartOwner,
    search: [Result<(), &'static str>; 3],
    tag: Result<(), &'static str>,
    selection: (usize, usize),
    focus_request: Option<(usize, usize)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Search(Kind),
    Copy,
    Tag,
}

impl NamePartDialog {
    fn new(
        name: String,
        owner: NamePartOwner,
        search: [Result<(), &'static str>; 3],
        tag: Result<(), &'static str>,
    ) -> Self {
        let selection = (0, name.chars().count());
        Self {
            parts: name_parts(&name),
            name,
            owner,
            search,
            tag,
            selection,
            focus_request: Some(selection),
        }
    }

    fn selected_text(&self) -> &str {
        char_slice(&self.name, self.selection).trim()
    }

    fn input_id() -> egui::Id {
        egui::Id::unique("name_part_text")
    }

    /// Selection is owned here, not by an unfocused TextEdit (which collapses it).
    fn show(&mut self, ctx: &egui::Context) -> (bool, Option<Action>) {
        draw_name_part_window(
            ctx,
            &self.name,
            &self.parts,
            &self.search,
            self.tag,
            &mut self.selection,
            &mut self.focus_request,
        )
    }
}

fn apply_focus_request(
    ctx: &egui::Context,
    output: &mut egui::widgets::text_edit::TextEditOutput,
    selection: &mut (usize, usize),
    focus_request: &mut Option<(usize, usize)>,
) -> bool {
    let Some((start, end)) = focus_request.take() else {
        return false;
    };
    ctx.memory_mut(|memory| {
        memory.request_focus_with_filter(
            output.response.id,
            egui::EventFilter {
                horizontal_arrows: true,
                vertical_arrows: true,
                ..Default::default()
            },
        )
    });
    output
        .state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::two(
            egui::text::CCursor::new(start),
            egui::text::CCursor::new(end),
        )));
    output.state.clone().store(ctx, output.response.id);
    *selection = (start, end);
    true
}

fn draw_name_part_window(
    ctx: &egui::Context,
    name_text: &str,
    parts: &[NamePart],
    search: &[Result<(), &'static str>; 3],
    tag: Result<(), &'static str>,
    selection: &mut (usize, usize),
    focus_request: &mut Option<(usize, usize)>,
) -> (bool, Option<Action>) {
    let mut open = true;
    let mut close = false;
    let mut action = None;
    let screen = ctx.content_rect();
    let position = screen.min + egui::vec2(24.0, 24.0);
    let width = (screen.width() - 64.0).clamp(160.0, 540.0);
    egui::Window::new("名前の一部を使う")
        .id(egui::Id::unique("name_part_dialog"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_pos(position)
        .default_width(width)
        .min_width(0.0)
        .max_width(width)
        .max_height(screen.height() - 48.0)
        .show(ctx, |ui| {
            let mut name = name_text;
            let mut output = egui::TextEdit::singleline(&mut name)
                .id(NamePartDialog::input_id())
                .desired_width(ui.available_width())
                .show(ui);
            let requested = apply_focus_request(ctx, &mut output, selection, focus_request);
            if !requested && output.response.has_focus() {
                // Unlike output.cursor_range, this includes this pass's pointer drag.
                if let Some(range) = output.state.cursor.char_range() {
                    let range = range.as_sorted_char_range();
                    *selection = (range.start.0, range.end.0);
                }
            }
            if output.response.has_focus() {
                // TextEdit's pointer path reacquires focus with a default filter.
                // Keep the next delivery's arrows in this read-only field too.
                ctx.memory_mut(|memory| {
                    memory.request_focus_with_filter(
                        output.response.id,
                        egui::EventFilter {
                            horizontal_arrows: true,
                            vertical_arrows: true,
                            ..Default::default()
                        },
                    )
                });
            }

            if has_parts_row(name_text, parts) {
                // Reserve the fixed rows using the actual button widths and wrap count.
                let row_height = ui
                    .spacing()
                    .interact_size
                    .y
                    .max(ui.text_style_height(&egui::TextStyle::Body));
                let spacing = ui.spacing().item_spacing;
                let mut rows = 1;
                let mut row_width = 0.0;
                for (_, label) in SEARCH_TARGETS {
                    let button_width =
                        ui.fonts_mut(|fonts| {
                            fonts.layout_no_wrap(
                                label.to_owned(),
                                egui::TextStyle::Button.resolve(ui.style()),
                                ui.visuals().text_color(),
                            )
                        })
                        .size()
                        .x + 2.0 * ui.spacing().button_padding.x;
                    if row_width > 0.0
                        && row_width + spacing.x + button_width > ui.available_width()
                    {
                        rows += 1;
                        row_width = button_width;
                    } else {
                        row_width += if row_width > 0.0 { spacing.x } else { 0.0 } + button_width;
                    }
                }
                let reserved = (rows + 2) as f32 * row_height + (rows + 3) as f32 * spacing.y;
                let parts_height = (ui.available_height() - reserved).clamp(row_height, 110.0);
                let words = egui::ScrollArea::vertical()
                    .id_salt("name_part_words")
                    .max_height(parts_height)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label("語:");
                            for part in parts {
                                let button_width =
                                    ui.fonts_mut(|fonts| {
                                        fonts.layout_no_wrap(
                                            part.text.clone(),
                                            egui::TextStyle::Button.resolve(ui.style()),
                                            ui.visuals().text_color(),
                                        )
                                    })
                                    .size()
                                    .x + 2.0 * ui.spacing().button_padding.x;
                                let response = ui
                                    .add_sized(
                                        egui::vec2(
                                            button_width.min(240.0).min(ui.max_rect().width()),
                                            row_height,
                                        ),
                                        egui::Button::new(&part.text).truncate(),
                                    )
                                    .on_hover_text(&part.text);
                                if response.clicked() {
                                    *focus_request = Some(part.range);
                                    *selection = part.range;
                                }
                            }
                        });
                    });
                #[cfg(test)]
                ctx.data_mut(|data| {
                    data.insert_temp(
                        egui::Id::unique("name_part_words_geometry"),
                        crate::test_ui::scroll_layout::ScrollLayout::from_output(&words),
                    )
                });
                #[cfg(not(test))]
                let _ = words;
            }
            // A word button is drawn after the field. Complete its request in this
            // same draw so the very next delivery (including arrows) belongs to it.
            apply_focus_request(ctx, &mut output, selection, focus_request);
            let selected = char_slice(name_text, *selection).trim().to_owned();
            let enabled = !selected.is_empty();
            let preview = if enabled {
                format!("選んだ文字: {selected}")
            } else {
                "文字を選んでください".into()
            };
            ui.add(egui::Label::new(&preview).truncate())
                .on_hover_text(&preview);
            ui.horizontal_wrapped(|ui| {
                for (index, (target, label)) in SEARCH_TARGETS.iter().enumerate() {
                    let response =
                        ui.add_enabled(enabled && search[index].is_ok(), egui::Button::new(*label));
                    let response = if let Err(reason) = search[index] {
                        response.on_disabled_hover_text(reason)
                    } else {
                        response
                    };
                    if response.clicked() {
                        action = Some(Action::Search(*target));
                    }
                }
            });
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(enabled, egui::Button::new("コピー"))
                    .clicked()
                {
                    action = Some(Action::Copy);
                }
                let response =
                    ui.add_enabled(enabled && tag.is_ok(), egui::Button::new("タグに使う"));
                let response = if let Err(reason) = tag {
                    response.on_disabled_hover_text(reason)
                } else {
                    response
                };
                if response.clicked() {
                    action = Some(Action::Tag);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    close = ui.button("閉じる").clicked();
                });
            });
        });
    (open && !close, action)
}

impl App {
    pub(crate) fn open_name_part_dialog(&mut self, ctx: &egui::Context, index: usize) {
        let Some(name) = self
            .items
            .get(index)
            .and_then(|item| self.grid_item_search_name(ctx, item))
        else {
            return;
        };
        if name.is_empty() || self.search_common_modal_open(false) {
            return;
        }
        // Snapshot before registering our own modal; it must not disable its targets.
        let search =
            SEARCH_TARGETS.map(|(target, _)| self.search_with_text_menu_availability(target));
        let tag = self
            .tag_target_for_index(index, false)
            .map_or(Err("この項目にはタグを付けられません"), |_| Ok(()));
        self.name_part_dialog = Some(NamePartDialog::new(
            name,
            NamePartOwner {
                index,
                items_generation: self.items_generation,
                context_id: self.collection_grid_context_id(),
            },
            search,
            tag,
        ));
    }

    pub(crate) fn show_name_part_dialog(&mut self, ctx: &egui::Context) {
        if self.name_part_dialog.is_none() {
            return;
        }
        let escape = self.dialog_escape_pressed(ctx);
        // No default action. Also consume Enter before a focused Button can activate it.
        if self.dialog_enter_pressed(ctx) {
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
                })
            });
        }
        let dialog = self
            .name_part_dialog
            .as_mut()
            .expect("visible name-part dialog");
        let (open, action) = dialog.show(ctx);
        if escape || !open {
            self.name_part_dialog = None;
            return;
        }
        if let Some(action) = action {
            let dialog = self
                .name_part_dialog
                .take()
                .expect("visible name-part dialog");
            self.apply_name_part_action(ctx, dialog, action);
        }
    }

    fn apply_name_part_action(
        &mut self,
        ctx: &egui::Context,
        dialog: NamePartDialog,
        action: Action,
    ) {
        let query = dialog.selected_text().to_owned();
        if query.is_empty() {
            return;
        }
        match action {
            Action::Search(target) => {
                self.open_search_with_text(ctx, SearchRequest { target, query })
            }
            Action::Copy => {
                ctx.copy_text(query);
                self.show_feedback_toast("コピーしました".into());
            }
            Action::Tag => {
                let owner = dialog.owner;
                if owner.items_generation != self.items_generation
                    || owner.context_id != self.collection_grid_context_id()
                    || self.selected != Some(owner.index)
                    || !self.checked.is_empty()
                {
                    self.show_feedback_warning("一覧が変わったため、もう一度選んでください".into());
                    return;
                }
                if dialog.tag.is_ok() && self.tag_target_for_index(owner.index, false).is_some() {
                    self.open_tag_apply_dialog();
                    if self.show_tag_apply {
                        self.tag_apply_input = query;
                    }
                }
            }
        }
    }
}

#[doc(hidden)]
pub fn draw_name_part_snapshot_fixture(ctx: &egui::Context) {
    let id = egui::Id::unique("name_part_snapshot_fixture");
    let name = "[作者あいうえお] シリーズの名前 第03話";
    let mut state = ctx
        .data_mut(|data| data.get_temp::<((usize, usize), Option<(usize, usize)>)>(id))
        .unwrap_or(((0, name.chars().count()), Some((0, name.chars().count()))));
    let _ = draw_name_part_window(
        ctx,
        name,
        &name_parts(name),
        &[Ok(()); 3],
        Ok(()),
        &mut state.0,
        &mut state.1,
    );
    ctx.data_mut(|data| data.insert_temp(id, state));
}

#[cfg(test)]
mod layout_tests;
#[cfg(test)]
mod tests;
