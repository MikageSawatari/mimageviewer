//! Shared animation output editor. All path/template operations are pure; callers own I/O.
use crate::anim_export::ExportFormat;
use crate::export_batch::OverwritePolicy;
use eframe::egui;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Destination {
    SameAsSource { subfolder: String },
    Folder { path: PathBuf },
    Book { name: String },
}
impl Default for Destination {
    fn default() -> Self {
        Self::SameAsSource {
            subfolder: String::new(),
        }
    }
}
impl Destination {
    /// Returning from Book restores only the immediately preceding ordinary kind.
    pub(crate) fn restore_book_return(&mut self, previous: &Self) {
        if matches!(
            (&*self, previous),
            (Self::Folder { .. }, Self::Folder { .. })
                | (Self::SameAsSource { .. }, Self::SameAsSource { .. })
        ) {
            *self = previous.clone();
        }
    }
    /// Books are published through the append owner, never a normal output path.
    pub(crate) fn directory(&self, source: &SourceNaming) -> Option<PathBuf> {
        Some(match self {
            Self::Book { .. } => return None,
            Self::Folder { path } => path.clone(),
            Self::SameAsSource { subfolder } => source.directory(subfolder),
        })
    }
}

/// In-memory shelf snapshot supplied by callers that support book export.
#[derive(Clone, Debug)]
pub(crate) struct BookDestinationChoices {
    pub names: Result<Vec<String>, &'static str>,
    pub selected: Option<String>,
}

impl Default for BookDestinationChoices {
    fn default() -> Self {
        Self {
            names: Err("本の一覧を読み込んでいます"),
            selected: None,
        }
    }
}

impl BookDestinationChoices {
    pub(crate) fn initial_name(&self) -> String {
        self.selected
            .as_ref()
            .filter(|name| self.names.as_ref().is_ok_and(|names| names.contains(name)))
            .or_else(|| self.names.as_ref().ok().and_then(|names| names.first()))
            .cloned()
            .unwrap_or_default()
    }
}
#[derive(Clone, Debug)]
pub(crate) struct SourceNaming {
    pub visible_source_path: PathBuf,
    pub filename: String,
    pub dirname: String,
    pub source_ext: String,
}
impl SourceNaming {
    fn directory(&self, subfolder: &str) -> PathBuf {
        let parent = self.visible_source_path.parent().unwrap_or(Path::new(""));
        if subfolder.is_empty() {
            parent.to_owned()
        } else {
            parent.join(crate::capture::basename_from_text(subfolder))
        }
    }

    pub(crate) fn from_path(path: PathBuf) -> Self {
        Self {
            filename: path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            dirname: path
                .parent()
                .and_then(Path::file_name)
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            source_ext: path
                .extension()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            visible_source_path: path,
        }
    }
    pub(crate) fn preview_stem(&self, template: &str) -> String {
        crate::export_batch::preview_template_stem(
            template,
            &self.filename,
            &self.dirname,
            &self.source_ext,
            1,
        )
    }
}
#[derive(Clone, Debug)]
pub(crate) struct Naming {
    pub destination: Destination,
    pub template: String,
    pub overwrite: OverwritePolicy,
}
impl Naming {
    /// The worker supplies source metadata time, just as for flipbook exports.
    pub(crate) fn output_path(
        &self,
        source: &SourceNaming,
        format: ExportFormat,
        datetime: Option<&(String, String)>,
    ) -> Option<PathBuf> {
        Some(
            self.destination
                .directory(source)?
                .join(self.output_filename(source, format, datetime)),
        )
    }

    /// A book worker uses this name in its staging directory before appending.
    pub(crate) fn output_filename(
        &self,
        source: &SourceNaming,
        format: ExportFormat,
        datetime: Option<&(String, String)>,
    ) -> String {
        let stem = crate::export_batch::template_stem(
            &self.template,
            &source.filename,
            &source.dirname,
            &source.source_ext,
            1,
            datetime,
        );
        format!("{stem}.{}", format.extension())
    }
    pub(crate) fn validation_error(
        &self,
        source: &SourceNaming,
        books_root: &Path,
        book_choices: Option<&BookDestinationChoices>,
    ) -> Option<&'static str> {
        if self.template.trim().is_empty() {
            return Some("ファイル名を入力してください");
        }
        if let Destination::Book { name } = &self.destination {
            return match book_choices {
                None => Some("本への書き出しには対応していません"),
                Some(BookDestinationChoices {
                    names: Err(reason), ..
                }) => Some(*reason),
                Some(_) if name.is_empty() => Some("保存先の本を選んでください"),
                Some(choices)
                    if !choices
                        .names
                        .as_ref()
                        .is_ok_and(|names| names.contains(name)) =>
                {
                    Some("選んだ本が見つかりません。別の本を選んでください")
                }
                Some(_) => None,
            };
        }
        let directory = self.destination.directory(source)?;
        if directory.as_os_str().is_empty() {
            Some("保存先フォルダを指定してください")
        } else if crate::books::is_bookshelf_destination(&directory, books_root) {
            Some(if book_choices.is_some() {
                "本に入れるときは『本』を選んでください"
            } else {
                "本棚の中には書き出せません。「フォルダ」で本棚の外の保存先を選んでください"
            })
        } else {
            None
        }
    }
}
pub(crate) struct FieldIds<'a> {
    pub directory: egui::Id,
    pub subfolder: egui::Id,
    pub template: egui::Id,
    pub template_open: Option<&'a mut crate::ime_focus::TextInputDialogState>,
}

/// Ceiling of both export windows before their settings scroll. It leaves room
/// for every destination plus the conditional warning, date and refusal rows.
pub(crate) const WINDOW_SIZE: egui::Vec2 = egui::vec2(540.0, 760.0);

/// Open where the tallest settings still fit. The window follows its content,
/// so a lower start would be pushed up when a destination adds rows, moving the
/// radio buttons away from the pointer.
pub(crate) fn window_default_pos(screen: egui::Rect, bounds: egui::Rect) -> egui::Pos2 {
    egui::pos2(
        screen.left() + 60.0,
        (screen.top() + 40.0)
            .min(bounds.bottom() - WINDOW_SIZE.y)
            .max(bounds.top()),
    )
}

/// Failure text above the fixed buttons. A long operating-system reason scrolls
/// in place so that it cannot push the buttons out of a small window.
pub(crate) fn draw_footer_error(ui: &mut egui::Ui, message: &str) {
    let text = egui::RichText::new(message).color(ui.visuals().error_fg_color);
    let cap = ui.ctx().content_rect().height() * 0.3;
    let width = ui.available_width();
    let natural = egui::WidgetText::from(text.clone()).into_galley(
        ui,
        Some(egui::TextWrapMode::Wrap),
        width,
        egui::TextStyle::Body,
    );
    if natural.size().y <= cap {
        ui.label(text);
    } else if ui.is_visible() {
        egui::ScrollArea::vertical()
            .id_salt("anim_export_footer_error")
            .max_height(cap)
            .min_scrolled_height(0.0)
            .auto_shrink([false, true])
            .show(ui, |ui| ui.label(text));
    } else {
        // Footer measurement overlaps the body, so it must not own a scroll
        // area there: that would take the body's wheel input.
        ui.allocate_space(egui::vec2(width, cap));
    }
}

/// Keep the destination choices together, above their conditional details.
#[cfg(test)]
pub(crate) fn draw_naming(
    ui: &mut egui::Ui,
    options: &mut Naming,
    source: &SourceNaming,
    format: ExportFormat,
    ids: FieldIds<'_>,
    book_choices: Option<&BookDestinationChoices>,
) -> bool {
    draw_naming_selector(ui, &mut options.destination, book_choices);
    draw_naming_details(ui, options, source, format, ids, book_choices)
}

/// Fixed heading and one row of destination choices, outside scrolling details.
/// One row leaves the details and a long failure reason room at small sizes.
/// Returns whether the kind changed: the caller then shows the details from
/// their top, because the new kind's destination is the first row there.
pub(crate) fn draw_naming_selector(
    ui: &mut egui::Ui,
    destination: &mut Destination,
    book_choices: Option<&BookDestinationChoices>,
) -> bool {
    let before = std::mem::discriminant(&*destination);
    ui.strong("出力先とファイル名");
    ui.horizontal_wrapped(|ui| {
        let folder = matches!(destination, Destination::Folder { .. });
        if ui.radio(folder, "フォルダ").clicked() && !folder {
            *destination = Destination::Folder {
                path: Default::default(),
            };
        }
        let same = matches!(destination, Destination::SameAsSource { .. });
        if ui.radio(same, "元と同じフォルダ").clicked() && !same {
            *destination = Destination::default();
        }
        if let Some(choices) = book_choices {
            let book = matches!(destination, Destination::Book { .. });
            if ui.radio(book, "本").clicked() && !book {
                *destination = Destination::Book {
                    name: choices.initial_name(),
                };
            }
        }
    });
    std::mem::discriminant(&*destination) != before
}

pub(crate) fn draw_naming_details(
    ui: &mut egui::Ui,
    options: &mut Naming,
    source: &SourceNaming,
    format: ExportFormat,
    ids: FieldIds<'_>,
    book_choices: Option<&BookDestinationChoices>,
) -> bool {
    let mut choose_folder = false;
    if let Destination::Folder { path } = &mut options.destination {
        let label = ui.label("保存先");
        ui.horizontal(|ui| {
            let mut path_text = path.display().to_string();
            let edit_width = (ui.available_width() - 90.0).max(1.0);
            let mut output = crate::ime_focus::show_singleline(ui, &mut path_text, None, |edit| {
                edit.id(ids.directory)
                    .desired_width(edit_width)
                    .hint_text("保存先フォルダ")
            });
            output.response.response = output.response.response.labelled_by(label.id);
            crate::ui_helpers::singleline_text_edit_context_menu(ui, &mut output, &mut path_text);
            if output.response.changed() {
                *path = path_text.into();
            }
            choose_folder = ui.button("変更...").clicked();
        });
    }
    if let Destination::SameAsSource { subfolder } = &mut options.destination {
        let label = ui.label("サブフォルダ (空なら元のフォルダの直下)");
        let mut output = crate::ime_focus::show_singleline(ui, subfolder, None, |edit| {
            edit.id(ids.subfolder).desired_width(f32::INFINITY)
        });
        output.response.response = output.response.response.labelled_by(label.id);
        crate::ui_helpers::singleline_text_edit_context_menu(ui, &mut output, subfolder);
        let directory = source.directory(subfolder).display().to_string();
        ui.add(egui::Label::new(format!("保存先: {directory}")).truncate())
            .on_hover_text(directory);
    }
    if let Some(choices) = book_choices {
        if let Destination::Book { name } = &mut options.destination {
            if name.is_empty() {
                *name = choices.initial_name();
            }
            let label = ui.label("書き出し先の本");
            egui::ComboBox::from_id_salt(ids.directory.with("book"))
                .selected_text(if name.is_empty() {
                    "本を選んでください"
                } else {
                    name.as_str()
                })
                .show_ui(ui, |ui| {
                    for candidate in choices.names.iter().flatten() {
                        ui.selectable_value(name, candidate.clone(), candidate);
                    }
                })
                .response
                .labelled_by(label.id);
            if let Err(reason) = choices.names.as_ref() {
                ui.small(*reason);
            } else if choices.names.as_ref().is_ok_and(Vec::is_empty) {
                ui.small("本棚に本がありません。先に本を作成してください");
            }
        }
    }
    let label = ui.label("ファイル名");
    let template_id = ids.template;
    let mut output = crate::ime_focus::show_singleline(ui, &mut options.template, None, |edit| {
        edit.id(template_id)
            .desired_width(f32::INFINITY)
            .hint_text("ファイル名テンプレート")
    });
    output.response.response = output.response.response.labelled_by(label.id);
    if let Some(state) = ids.template_open {
        crate::ime_focus::select_all_on_dialog_open(&mut output, state, ui.is_visible());
    }
    crate::ui_helpers::singleline_text_edit_context_menu(ui, &mut output, &mut options.template);
    ui.small(crate::export_batch::TEMPLATE_PLACEHOLDER_HINT);
    ui.add(
        egui::Label::new(format!(
            "例: {}.{}",
            source.preview_stem(&options.template),
            format.extension()
        ))
        .wrap(),
    );
    if options.template.contains("<date>") || options.template.contains("<time>") {
        ui.small("<date> / <time> は書き出し時に決まります");
    }
    if matches!(options.destination, Destination::Book { .. }) {
        return choose_folder;
    }
    ui.label("同じ名前があるとき");
    ui.horizontal_wrapped(|ui| {
        for (policy, text) in [
            (OverwritePolicy::Rename, "連番"),
            (OverwritePolicy::Skip, "スキップ"),
            (OverwritePolicy::Replace, "上書き"),
        ] {
            ui.radio_value(&mut options.overwrite, policy, text);
        }
    });
    ui.add(
        egui::Label::new(match options.overwrite {
            OverwritePolicy::Rename => "同名のファイルは上書きせず、末尾に連番を付けます。",
            OverwritePolicy::Skip => "既にあるファイルは読み込まずにスキップします。",
            OverwritePolicy::Replace => {
                "上書きしたファイルは元に戻せません。今回の元ファイルは上書きしません。"
            }
        })
        .wrap(),
    );
    choose_folder
}

/// Shared posting cautions; thresholds and wording are identical for both animation tools.
pub(crate) fn warnings(
    format: ExportFormat,
    size: [u32; 2],
    steps: u32,
    duration_secs: f64,
    bytes: Option<u64>,
) -> Vec<&'static str> {
    let mut warnings = Vec::new();
    match format {
        ExportFormat::Mp4 => {
            if duration_secs < 3.0 || duration_secs > 140.0 {
                warnings.push("投稿先によっては受け付けられない長さです");
            }
            if bytes.is_some_and(|bytes| bytes > 300_000_000) {
                warnings.push("投稿先によっては受け付けられないファイルの大きさです (300 MB 超)");
            }
        }
        ExportFormat::Gif => {
            if steps > 350 {
                warnings.push("投稿先によっては受け付けられないコマ数です (350 コマ超)");
            }
            if (u64::from(size[0]) * u64::from(size[1])).saturating_mul(u64::from(steps))
                > 300_000_000
            {
                warnings.push("投稿先によっては受け付けられない寸法とコマ数です");
            }
            if bytes.is_some_and(|bytes| bytes > 15_000_000) {
                warnings.push("投稿先によっては受け付けられないファイルの大きさです (15 MB 超)");
            }
        }
    }
    warnings
}

#[cfg(test)]
mod book_destination_tests {
    use super::*;
    use egui_kittest::kittest::Queryable;

    fn source() -> SourceNaming {
        SourceNaming::from_path(PathBuf::from("C:/images/source.png"))
    }

    fn naming() -> Naming {
        Naming {
            destination: Destination::default(),
            template: "<filename>_loop".into(),
            overwrite: OverwritePolicy::Replace,
        }
    }

    fn choices() -> BookDestinationChoices {
        BookDestinationChoices {
            names: Ok(vec!["最初の本".into(), "追加先の本".into()]),
            selected: Some("追加先の本".into()),
        }
    }

    #[test]
    fn book_destination_capability_keeps_default_and_uses_selected_append_target() {
        let mut h = crate::test_ui::builder()
            .with_size(egui::vec2(700.0, 700.0))
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui_state(
                |ui, state: &mut (Naming, Option<BookDestinationChoices>)| {
                    draw_naming(
                        ui,
                        &mut state.0,
                        &source(),
                        ExportFormat::Mp4,
                        FieldIds {
                            directory: egui::Id::unique("directory"),
                            subfolder: egui::Id::unique("subfolder"),
                            template: egui::Id::unique("template"),
                            template_open: None,
                        },
                        state.1.as_ref(),
                    );
                },
                (naming(), Some(choices())),
            );
        h.run_steps(3);
        assert_eq!(h.state().0.destination, Destination::default());
        h.get_by_label("同じ名前があるとき");
        h.get_by_label("本").click();
        h.run_steps(3);
        assert_eq!(
            h.state().0.destination,
            Destination::Book {
                name: "追加先の本".into()
            }
        );
        // A closed ComboBox exposes its selection as the value, not the label.
        assert_eq!(
            h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "書き出し先の本")
                .value()
                .as_deref(),
            Some("追加先の本")
        );
        assert!(h.query_by_label("同じ名前があるとき").is_none());
        assert!(h.query_by_label("上書き").is_none());
        h.get_by_label("元と同じフォルダ").click();
        h.run_steps(3);
        assert_eq!(h.state().0.overwrite, OverwritePolicy::Replace);
        h.get_by_label("同じ名前があるとき");
        h.state_mut().1 = None;
        h.run_steps(3);
        assert!(h.query_by_label("本").is_none());
    }

    #[test]
    fn book_destination_validation_uses_current_snapshot_and_never_returns_output_path() {
        let source = source();
        let root = Path::new("C:/books");
        let mut naming = naming();
        naming.destination = Destination::Book {
            name: "追加先の本".into(),
        };
        assert!(
            naming
                .validation_error(&source, root, Some(&choices()))
                .is_none()
        );
        assert!(
            naming
                .output_path(&source, ExportFormat::Mp4, None)
                .is_none()
        );
        assert_eq!(
            naming.output_filename(&source, ExportFormat::Mp4, None),
            "source_loop.mp4"
        );
        let removed = BookDestinationChoices {
            names: Ok(Vec::new()),
            selected: None,
        };
        assert_eq!(
            naming.validation_error(&source, root, Some(&removed)),
            Some("選んだ本が見つかりません。別の本を選んでください")
        );
        assert!(naming.validation_error(&source, root, None).is_some());
        naming.destination = Destination::Book {
            name: String::new(),
        };
        assert_eq!(
            naming.validation_error(&source, root, Some(&removed)),
            Some("保存先の本を選んでください")
        );
        naming.destination = Destination::Folder {
            path: root.join("最初の本"),
        };
        assert_eq!(
            naming.validation_error(&source, root, Some(&choices())),
            Some("本に入れるときは『本』を選んでください")
        );
        assert_eq!(
            naming.validation_error(&source, root, None),
            Some("本棚の中には書き出せません。「フォルダ」で本棚の外の保存先を選んでください")
        );
    }
}
