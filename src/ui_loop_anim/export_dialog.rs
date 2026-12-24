//! Child modal for animation settings; filesystem and folder-picker work belongs to App/workers.
use crate::anim_export_ui::{
    self, BookDestinationChoices, Destination, FieldIds, Naming, SourceNaming,
};
use crate::export_batch::OverwritePolicy;
use crate::loop_anim::{model::*, timing};
use eframe::egui;
use std::path::{Path, PathBuf};

#[cfg(test)]
mod tests;

#[derive(Clone, Debug)]
pub(super) struct Submission {
    pub options: LoopAnimExportOptions,
    pub output: crate::loop_anim::export::LoopAnimOutput,
    pub source: SourceNaming,
}

#[cfg(test)]
mod book_destination_tests {
    use super::*;
    use egui_kittest::kittest::{NodeT, Queryable};

    #[test]
    fn loop_export_book_selection_and_removed_target_control_submission() {
        let doc = LoopAnimDoc::new(
            LoopAnimSource {
                source: crate::image_combine::CombineSourceRef::File {
                    path: PathBuf::from("C:/images/source.png"),
                },
                composition_identity: None,
                annotation_space: None,
            },
            SourceBasis {
                composed_size: [1280, 720],
                composed_hash: 7,
            },
            [1280, 720],
            [20, 30, 40],
        );
        let mut dialog = Dialog::new(
            &doc,
            LoopAnimExportOptions::for_document(&doc, ExportFormat::Mp4, AspectRatio::Source),
            PathBuf::from("C:/images/source.png"),
            None,
            PathBuf::from("C:/books"),
        );
        dialog.set_book_choices(BookDestinationChoices {
            names: Ok(vec!["追加先の本".into()]),
            selected: Some("追加先の本".into()),
        });
        let mut h = crate::test_ui::builder()
            .with_size(egui::vec2(1093.0, 614.0))
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui_state(
                |ui, state: &mut (Dialog, Vec<Action>)| {
                    if let Some(action) =
                        state
                            .0
                            .draw(ui.ctx(), &crate::keymap::Keymap::default(), None)
                    {
                        state.1.push(action);
                    }
                },
                (dialog, Vec::new()),
            );
        h.run_steps(5);
        assert_eq!(h.state().0.naming.destination, Destination::default());
        h.get_by_label("本").click();
        h.run_steps(3);
        assert!(h.state().0.validation_error(None).is_none());
        for label in ["書き出す", "キャンセル"] {
            let node = h.get_by_label(label);
            assert!(
                h.ctx.content_rect().contains_rect(node.rect()),
                "book control outside viewport: {label}"
            );
        }
        assert!(h.query_by_label("同じ名前があるとき").is_none());
        h.state_mut().0.set_book_choices(BookDestinationChoices {
            names: Ok(Vec::new()),
            selected: None,
        });
        h.run_steps(3);
        h.get_by_label("選んだ本が見つかりません。別の本を選んでください");
        assert!(h.get_by_label("書き出す").accesskit_node().is_disabled());
        assert!(h.state().1.is_empty());
        h.state_mut().0.set_book_choices(BookDestinationChoices {
            names: Ok(vec!["追加先の本".into()]),
            selected: None,
        });
        h.run_steps(3);
        assert!(!h.get_by_label("書き出す").accesskit_node().is_disabled());
        h.get_by_label("書き出す").click();
        h.run_steps(3);
        assert!(h.state().1.iter().any(|action| matches!(
            action,
            Action::Submit(Submission { output: crate::loop_anim::export::LoopAnimOutput::New { naming: Naming { destination: Destination::Book { name }, .. } }, .. })
                if name == "追加先の本"
        )));
    }
}

pub(super) enum Action {
    Cancel,
    ChooseFolder,
    Submit(Submission),
}

/// The reopen choice owns its fixed path and format together. Normal naming is
/// retained while replacement is on, and resumes with Rename when switched off.
enum Origin {
    New,
    Reopened {
        path: PathBuf,
        format: ExportFormat,
        replace: bool,
    },
}

pub(super) struct Dialog {
    doc: LoopAnimDoc,
    options: LoopAnimExportOptions,
    naming: Naming,
    /// Destination just before Book was chosen, for this dialog's lifetime.
    book_return: Destination,
    source: SourceNaming,
    books_root: PathBuf,
    book_choices: BookDestinationChoices,
    origin: Origin,
    error: Option<String>,
    template_open: crate::ime_focus::TextInputDialogState,
}

pub(crate) fn encoding_format(format: ExportFormat) -> crate::anim_export::ExportFormat {
    match format {
        ExportFormat::Mp4 => crate::anim_export::ExportFormat::Mp4,
        ExportFormat::Gif => crate::anim_export::ExportFormat::Gif,
    }
}

pub(crate) fn warnings(
    doc: &LoopAnimDoc,
    options: &LoopAnimExportOptions,
    bytes: Option<u64>,
) -> Vec<String> {
    let frames = timing::frame_count(doc.period_s, options.effective_fps());
    let duration = f64::from(frames) / f64::from(options.effective_fps());
    anim_export_ui::warnings(
        encoding_format(options.format),
        options.canvas_size(doc),
        frames * options.repeats,
        duration * f64::from(options.repeats),
        bytes,
    )
    .into_iter()
    .map(str::to_owned)
    .collect()
}

impl Dialog {
    pub(super) fn new(
        doc: &LoopAnimDoc,
        options: LoopAnimExportOptions,
        source_path: PathBuf,
        reopened: Option<(PathBuf, ExportFormat)>,
        books_root: PathBuf,
    ) -> Self {
        let mut dialog = Self {
            doc: doc.clone(),
            options,
            naming: Naming {
                destination: Destination::default(),
                template: "<filename>_loop".into(),
                overwrite: OverwritePolicy::Rename,
            },
            book_return: Destination::default(),
            source: SourceNaming::from_path(source_path),
            books_root,
            book_choices: BookDestinationChoices::default(),
            origin: reopened.map_or(Origin::New, |(path, format)| Origin::Reopened {
                path,
                format,
                replace: true,
            }),
            error: None,
            template_open: crate::ime_focus::TextInputDialogState::AwaitingFocus,
        };
        dialog.enforce_origin();
        dialog.fit_dimensions();
        dialog
    }

    pub(super) fn options(&self) -> &LoopAnimExportOptions {
        &self.options
    }

    pub(super) fn set_error(&mut self, error: String) {
        self.error = Some(error);
    }

    pub(super) fn set_source_naming(&mut self, source: SourceNaming) {
        self.source = source;
    }

    pub(super) fn set_book_choices(&mut self, choices: BookDestinationChoices) {
        if let Destination::Book { name } = &mut self.naming.destination {
            if name.is_empty() {
                *name = choices.initial_name();
            }
        }
        self.book_choices = choices;
    }

    pub(super) fn directory(&self) -> PathBuf {
        self.replacement_path()
            .and_then(Path::parent)
            .map(Path::to_owned)
            .or_else(|| self.naming.destination.directory(&self.source))
            // This is only the folder picker's starting location. Books have
            // no ordinary output directory and are published by the append owner.
            .unwrap_or_else(|| {
                self.source
                    .visible_source_path
                    .parent()
                    .unwrap_or(Path::new(""))
                    .to_owned()
            })
    }

    pub(super) fn set_folder(&mut self, selected: Option<PathBuf>) {
        if let Some(path) = selected {
            if self.replacement_path().is_none() {
                self.naming.destination = Destination::Folder { path };
            }
        }
    }

    fn replacement_path(&self) -> Option<&Path> {
        match &self.origin {
            Origin::Reopened {
                path,
                replace: true,
                ..
            } => Some(path),
            _ => None,
        }
    }

    fn enforce_origin(&mut self) {
        if let Origin::Reopened {
            format,
            replace: true,
            ..
        } = &self.origin
        {
            if self.options.format != *format {
                self.options =
                    LoopAnimExportOptions::for_document(&self.doc, *format, self.options.aspect);
            }
        }
    }

    fn fit_dimensions(&mut self) {
        let candidates = self.options.long_edge_candidates(&self.doc);
        if !candidates.contains(&self.options.long_edge) {
            let preferred = LoopAnimExportOptions::for_document(
                &self.doc,
                self.options.format,
                self.options.aspect,
            );
            self.options.long_edge = preferred.long_edge;
        }
        if self.options.format == ExportFormat::Gif {
            self.options.repeats = 1;
        } else {
            self.options.repeats = self.options.repeats.clamp(1, self.max_repeats());
        }
    }

    fn max_repeats(&self) -> u32 {
        let period = timing::actual_period(self.doc.period_s, self.options.effective_fps());
        (limits::MAX_MP4_SECONDS / period).floor().max(1.0) as u32
    }

    fn validation_error(&self, book_refusal: Option<&'static str>) -> Option<String> {
        if let Err(error) = self.options.validate(&self.doc) {
            return Some(error.to_string());
        }
        if let Some(path) = self.replacement_path() {
            let parent = path.parent().unwrap_or(Path::new(""));
            if crate::books::is_bookshelf_destination(parent, &self.books_root) {
                return Some("本の中のファイルは置き換えられません。チェックを外すと、新しいページとして本に追加できます".into());
            }
            None
        } else {
            self.naming
                .validation_error(&self.source, &self.books_root, Some(&self.book_choices))
                .or_else(|| {
                    matches!(self.naming.destination, Destination::Book { .. })
                        .then_some(book_refusal)
                        .flatten()
                })
                .map(str::to_owned)
        }
    }

    fn submission(&self) -> Submission {
        Submission {
            options: self.options.clone(),
            output: self.replacement_path().map_or_else(
                || crate::loop_anim::export::LoopAnimOutput::New {
                    naming: self.naming.clone(),
                },
                |path| crate::loop_anim::export::LoopAnimOutput::ReplaceOrigin {
                    path: path.to_owned(),
                },
            ),
            source: self.source.clone(),
        }
    }

    pub(super) fn draw(
        &mut self,
        ctx: &egui::Context,
        _keymap: &crate::keymap::Keymap,
        book_refusal: Option<&'static str>,
    ) -> Option<Action> {
        // Freeze editor/popup ownership before drawing. Escape can clear a
        // widget's focus during this pass; that must not cancel its parent.
        let widget_owned =
            crate::keyboard_input::popup_owns_keyboard(ctx) || super::text_input_owns(ctx);
        let escape = !widget_owned
            && crate::keyboard_input::app_escape_allowed(ctx)
            && !crate::ime_focus::ime_input_active(ctx)
            && super::local_pressed(ctx, egui::Key::Escape, false);
        let enter = super::local_pressed(ctx, egui::Key::Enter, true);
        let screen = ctx.content_rect();
        let bounds = screen.shrink(12.0);
        let max_size = bounds.size().max(egui::vec2(1.0, 1.0));
        let id = egui::Id::unique("loop_anim_export_dialog");
        let layer = egui::LayerId::new(egui::Order::Foreground, id);
        ctx.memory_mut(|memory| memory.set_modal_layer(layer));
        crate::ui_helpers::maintain_window_above_background_panels(
            ctx,
            layer,
            &[super::modal_layer().id],
        );
        let mut action = None;
        let mut open = true;
        egui::Window::new("ループアニメーションの書き出し")
            .id(id)
            .order(egui::Order::Foreground)
            .collapsible(false)
            .resizable(true)
            .default_pos(anim_export_ui::window_default_pos(screen, bounds))
            .default_size(anim_export_ui::WINDOW_SIZE.min(max_size))
            .min_size(egui::vec2(360.0, 200.0).min(max_size))
            .max_size(max_size)
            .constrain_to(bounds)
            .fade_in(false)
            .open(&mut open)
            .show(ctx, |ui| {
                #[cfg(test)]
                ctx.data_mut(|data| {
                    data.insert_temp(
                        egui::Id::unique("loop_export_colors"),
                        (ui.visuals().window_fill(), ui.visuals().text_color()),
                    )
                });
                let settings_top = ui.cursor().top();
                let destination_changed = self.draw_selector(ui);
                let footer_height = self.measure_footer(ui, "before", enter, book_refusal);
                let frame_bottom = egui::Frame::window(ui.style()).total_margin().bottom;
                let minimum = ui.cursor().top() - settings_top
                    + footer_height
                    + ui.spacing().interact_size.y
                    + ui.spacing().item_spacing.y;
                ui.set_min_height(minimum.min(bounds.bottom() - frame_bottom - settings_top));
                let body_height = (ui.available_height() - footer_height)
                    .min(bounds.bottom() - frame_bottom - ui.cursor().top() - footer_height)
                    .max(1.0);
                ui.spacing_mut().scroll.floating_allocated_width =
                    ui.spacing().scroll.bar_inner_margin + ui.spacing().scroll.bar_width;
                let mut body_area = egui::ScrollArea::vertical()
                    .id_salt("loop_anim_export_body")
                    .max_height(body_height)
                    .min_scrolled_height(0.0)
                    .auto_shrink([false, true]);
                if destination_changed {
                    // The file being replaced and its warning are the first rows.
                    body_area = body_area.vertical_scroll_offset(0.0);
                }
                let body = body_area.show(ui, |ui| {
                    if self.draw_settings(ui) {
                        action = Some(Action::ChooseFolder);
                    }
                });
                #[cfg(test)]
                ctx.data_mut(|data| {
                    data.insert_temp(
                        egui::Id::unique("loop_anim_export_scroll_layout"),
                        crate::test_ui::scroll_layout::ScrollLayout::from_output(&body),
                    )
                });
                #[cfg(not(test))]
                let _ = body;
                let updated_footer = self.measure_footer(ui, "after", enter, book_refusal);
                if (updated_footer - footer_height).abs() > 0.5 / ctx.pixels_per_point() {
                    ctx.request_discard("loop animation export footer changed");
                    // Keep the discarded pass from growing Window/Resize with
                    // the old body budget and the newly enlarged footer.
                    if ctx.will_discard() {
                        return;
                    }
                }
                if let Some(chosen) = self.draw_footer(ui, enter, book_refusal) {
                    action = Some(chosen);
                }
            });
        crate::ui_helpers::own_window_popup(ctx, layer);
        if !open || escape {
            action = Some(Action::Cancel);
        }
        // Child Escape is fixed (like the other child dialogs), independent of
        // canvas La* bindings. Both deliveries stay with this child this frame.
        if !crate::ime_focus::ime_input_active(ctx) {
            for key in [egui::Key::Escape, egui::Key::Space, egui::Key::Enter] {
                crate::keyboard_input::claim_local_key(ctx, key, true);
            }
        }
        crate::wheel_input::consume_raw_wheel_input(ctx);
        action
    }

    /// Returns whether the destination kind or the replacement mode changed.
    fn draw_selector(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        if let Origin::Reopened { replace, .. } = &mut self.origin {
            if ui.checkbox(replace, "元のファイルを置き換える").changed() {
                self.naming.overwrite = OverwritePolicy::Rename;
                self.enforce_origin();
                self.fit_dimensions();
                changed = true;
            }
        }
        if self.replacement_path().is_some() {
            ui.strong("出力先とファイル名");
            return changed;
        }
        let previous = self.naming.destination.clone();
        changed |= anim_export_ui::draw_naming_selector(
            ui,
            &mut self.naming.destination,
            Some(&self.book_choices),
        );
        if matches!(previous, Destination::Book { .. }) {
            self.naming
                .destination
                .restore_book_return(&self.book_return);
        } else if matches!(self.naming.destination, Destination::Book { .. }) {
            self.book_return = previous;
        }
        changed
    }

    fn draw_settings(&mut self, ui: &mut egui::Ui) -> bool {
        let replacing = self.replacement_path().is_some();
        let choose_folder = if let Some(path) = self.replacement_path() {
            ui.add(egui::Label::new(path.display().to_string()).wrap());
            ui.colored_label(ui.visuals().warn_fg_color, "元に戻せません");
            false
        } else {
            anim_export_ui::draw_naming_details(
                ui,
                &mut self.naming,
                &self.source,
                encoding_format(self.options.format),
                FieldIds {
                    directory: egui::Id::unique("loop_anim_export_directory"),
                    subfolder: egui::Id::unique("loop_anim_export_subfolder"),
                    template: egui::Id::unique("loop_anim_export_template")
                        .with(encoding_format(self.options.format).extension()),
                    template_open: Some(&mut self.template_open),
                },
                Some(&self.book_choices),
            )
        };
        ui.separator();
        let previous_format = self.options.format;
        ui.horizontal_wrapped(|ui| {
            ui.label("形式");
            ui.add_enabled_ui(!replacing, |ui| {
                for (format, label) in [(ExportFormat::Mp4, "MP4"), (ExportFormat::Gif, "GIF")] {
                    ui.selectable_value(&mut self.options.format, format, label);
                }
            });
        });
        if previous_format != self.options.format {
            self.options = LoopAnimExportOptions::for_document(
                &self.doc,
                self.options.format,
                self.options.aspect,
            );
            ui.ctx()
                .request_discard("loop animation export format changed");
        }
        ui.label(format!("縦横比: {}", self.options.aspect.label()));
        ui.small("縦横比は編集画面の操作行で選べます");
        ui.horizontal_wrapped(|ui| {
            ui.label("長辺");
            let choices = self.options.long_edge_candidates(&self.doc);
            let presets = match self.options.format {
                ExportFormat::Mp4 => &limits::MP4_LONG_EDGES[..],
                ExportFormat::Gif => &limits::GIF_LONG_EDGES[..],
            };
            for value in choices {
                let label = if presets.contains(&value) {
                    format!("{value} px")
                } else {
                    format!("実寸 ({value} px)")
                };
                ui.selectable_value(&mut self.options.long_edge, value, label);
            }
        });
        ui.horizontal_wrapped(|ui| match self.options.format {
            ExportFormat::Mp4 => {
                ui.label("コマ数/秒");
                for fps in limits::MP4_FPS {
                    ui.selectable_value(&mut self.options.fps, fps, format!("{fps} fps"));
                }
            }
            ExportFormat::Gif => {
                ui.label("コマの間隔");
                for delay in limits::GIF_DELAYS {
                    ui.selectable_value(
                        &mut self.options.gif_delay_cs,
                        delay,
                        format!("{delay}/100 秒"),
                    );
                }
            }
        });
        self.fit_dimensions();
        if self.options.format == ExportFormat::Mp4 {
            let max_repeats = self.max_repeats();
            ui.horizontal(|ui| {
                let label = ui.label("繰り返し");
                let response = ui
                    .add(egui::DragValue::new(&mut self.options.repeats).range(1..=max_repeats))
                    .labelled_by(label.id);
                crate::ime_focus::track_drag_value_focus(&response);
                ui.label("回");
            });
        } else {
            ui.label("無限ループ・1 ループ分を書き出します");
        }
        ui.separator();
        let size = self.options.canvas_size(&self.doc);
        let frames = timing::frame_count(self.doc.period_s, self.options.effective_fps());
        let seconds = frames as f32 / self.options.effective_fps() * self.options.repeats as f32;
        ui.label(format!(
            "{}×{}・{:.1} fps・{seconds:.1} 秒・{} コマ",
            size[0],
            size[1],
            self.options.effective_fps(),
            frames * self.options.repeats
        ));
        for warning in warnings(&self.doc, &self.options, None) {
            ui.colored_label(ui.visuals().warn_fg_color, warning);
        }
        choose_folder
    }

    fn measure_footer(
        &self,
        ui: &mut egui::Ui,
        phase: &str,
        enter: bool,
        book_refusal: Option<&'static str>,
    ) -> f32 {
        let mut measure = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("loop_anim_export_footer_measure", phase))
                .max_rect(egui::Rect::from_min_size(
                    ui.cursor().min,
                    egui::vec2(ui.available_width(), f32::INFINITY),
                ))
                .layout(egui::Layout::top_down(egui::Align::Min))
                .invisible(),
        );
        let _ = self.draw_footer(&mut measure, enter, book_refusal);
        measure.min_size().y + ui.spacing().item_spacing.y
    }

    fn draw_footer(
        &self,
        ui: &mut egui::Ui,
        enter: bool,
        book_refusal: Option<&'static str>,
    ) -> Option<Action> {
        let error = self.validation_error(book_refusal);
        if let Some(message) = error.as_deref().or(self.error.as_deref()) {
            anim_export_ui::draw_footer_error(ui, message);
        }
        ui.separator();
        let mut action = None;
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(error.is_none(), egui::Button::new("書き出す"))
                .clicked()
                && !enter
            {
                action = Some(Action::Submit(self.submission()));
            }
            if ui.button("キャンセル").clicked() {
                action = Some(Action::Cancel);
            }
        });
        action
    }
}
