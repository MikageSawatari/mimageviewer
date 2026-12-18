//! Shared animation output editor. All path/template operations are pure; callers own I/O.
use crate::anim_export::ExportFormat;
use crate::export_batch::OverwritePolicy;
use eframe::egui;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Destination {
    SameAsSource { subfolder: String },
    Folder { path: PathBuf },
}
impl Default for Destination {
    fn default() -> Self {
        Self::SameAsSource {
            subfolder: String::new(),
        }
    }
}
impl Destination {
    pub(crate) fn directory(&self, source: &SourceNaming) -> PathBuf {
        match self {
            Self::Folder { path } => path.clone(),
            Self::SameAsSource { subfolder } => {
                let parent = source.visible_source_path.parent().unwrap_or(Path::new(""));
                if subfolder.is_empty() {
                    parent.to_owned()
                } else {
                    parent.join(crate::capture::basename_from_text(subfolder))
                }
            }
        }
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
    ) -> PathBuf {
        let stem = crate::export_batch::template_stem(
            &self.template,
            &source.filename,
            &source.dirname,
            &source.source_ext,
            1,
            datetime,
        );
        self.destination
            .directory(source)
            .join(format!("{stem}.{}", format.extension()))
    }
    pub(crate) fn validation_error(
        &self,
        source: &SourceNaming,
        books_root: &Path,
    ) -> Option<&'static str> {
        let directory = self.destination.directory(source);
        if self.template.trim().is_empty() {
            Some("ファイル名を入力してください")
        } else if directory.as_os_str().is_empty() {
            Some("保存先フォルダを指定してください")
        } else if crate::books::is_bookshelf_destination(&directory, books_root) {
            Some("本棚の中には書き出せません。「フォルダ」で本棚の外の保存先を選んでください")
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
/// No extra scopes: widget order, automatic IDs and layout match the original editor.
pub(crate) fn draw_naming(
    ui: &mut egui::Ui,
    options: &mut Naming,
    source: &SourceNaming,
    format: ExportFormat,
    ids: FieldIds<'_>,
) -> bool {
    let mut choose_folder = false;
    ui.strong("出力先とファイル名");
    let folder = matches!(options.destination, Destination::Folder { .. });
    if ui.radio(folder, "フォルダ").clicked() && !folder {
        options.destination = Destination::Folder {
            path: Default::default(),
        };
    }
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
    let same = matches!(options.destination, Destination::SameAsSource { .. });
    if ui.radio(same, "元と同じフォルダ").clicked() && !same {
        options.destination = Destination::default();
    }
    if let Destination::SameAsSource { subfolder } = &mut options.destination {
        let label = ui.label("サブフォルダ (空なら元のフォルダの直下)");
        let mut output = crate::ime_focus::show_singleline(ui, subfolder, None, |edit| {
            edit.id(ids.subfolder).desired_width(f32::INFINITY)
        });
        output.response.response = output.response.response.labelled_by(label.id);
        crate::ui_helpers::singleline_text_edit_context_menu(ui, &mut output, subfolder);
        let directory = options.destination.directory(source).display().to_string();
        ui.add(egui::Label::new(format!("保存先: {directory}")).truncate())
            .on_hover_text(directory);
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
