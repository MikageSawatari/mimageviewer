use super::*;
use crate::flipbook::export_model::{ExportDestination, FlipbookOverwrite, FrameExportMetadata};

pub(super) fn validation_error(
    options: &ExportOptions,
    source: &FrameExportMetadata,
    books_root: &std::path::Path,
) -> Option<&'static str> {
    let directory = options.destination.directory(source);
    if options.template().trim().is_empty() {
        Some("ファイル名を入力してください")
    } else if directory.as_os_str().is_empty() {
        Some("保存先フォルダを指定してください")
    } else if crate::books::is_bookshelf_destination(&directory, books_root) {
        Some("本棚の中には書き出せません。「フォルダ」で本棚の外の保存先を選んでください")
    } else {
        None
    }
}

/// Only strings and paths are edited here; App owns the OS folder dialog.
pub(super) fn draw(
    ui: &mut egui::Ui,
    options: &mut ExportOptions,
    source: &FrameExportMetadata,
) -> bool {
    let mut choose_folder = false;
    ui.strong("出力先とファイル名");
    let folder = matches!(options.destination, ExportDestination::Folder { .. });
    if ui.radio(folder, "フォルダ").clicked() && !folder {
        options.destination = ExportDestination::Folder {
            path: Default::default(),
        };
    }
    if let ExportDestination::Folder { path } = &mut options.destination {
        let label = ui.label("保存先");
        ui.horizontal(|ui| {
            let mut path_text = path.display().to_string();
            let edit_width = (ui.available_width() - 90.0).max(1.0);
            let mut output = crate::ime_focus::show_singleline(ui, &mut path_text, None, |edit| {
                edit.id(egui::Id::unique("flipbook_export_directory"))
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
    let same = matches!(options.destination, ExportDestination::SameAsSource { .. });
    if ui.radio(same, "元と同じフォルダ").clicked() && !same {
        options.destination = ExportDestination::default();
    }
    if let ExportDestination::SameAsSource { subfolder } = &mut options.destination {
        let label = ui.label("サブフォルダ (空なら元のフォルダの直下)");
        let mut output = crate::ime_focus::show_singleline(ui, subfolder, None, |edit| {
            edit.id(egui::Id::unique("flipbook_export_subfolder"))
                .desired_width(f32::INFINITY)
        });
        output.response.response = output.response.response.labelled_by(label.id);
        crate::ui_helpers::singleline_text_edit_context_menu(ui, &mut output, subfolder);
        let directory = options.destination.directory(source).display().to_string();
        ui.add(egui::Label::new(format!("保存先: {directory}")).truncate())
            .on_hover_text(directory);
    }
    let label = ui.label("ファイル名");
    let template_id = template_field_id(options.format);
    let mut output = crate::ime_focus::show_singleline(ui, options.template_mut(), None, |edit| {
        edit.id(template_id)
            .desired_width(f32::INFINITY)
            .hint_text("ファイル名テンプレート")
    });
    output.response.response = output.response.response.labelled_by(label.id);
    crate::ui_helpers::singleline_text_edit_context_menu(ui, &mut output, options.template_mut());
    ui.small(crate::export_batch::TEMPLATE_PLACEHOLDER_HINT);
    ui.add(
        egui::Label::new(format!(
            "例: {}.{}",
            source.preview_stem(options.template()),
            options.format.extension()
        ))
        .wrap(),
    );
    if options.template().contains("<date>") || options.template().contains("<time>") {
        ui.small("<date> / <time> は書き出し時に決まります");
    }
    ui.label("同じ名前があるとき");
    ui.horizontal_wrapped(|ui| {
        for (policy, text) in [
            (FlipbookOverwrite::Rename, "連番"),
            (FlipbookOverwrite::Skip, "スキップ"),
            (FlipbookOverwrite::Replace, "上書き"),
        ] {
            ui.radio_value(&mut options.overwrite, policy, text);
        }
    });
    ui.add(
        egui::Label::new(match options.overwrite {
            FlipbookOverwrite::Rename => "同名のファイルは上書きせず、末尾に連番を付けます。",
            FlipbookOverwrite::Skip => "既にあるファイルは読み込まずにスキップします。",
            FlipbookOverwrite::Replace => {
                "上書きしたファイルは元に戻せません。今回の元ファイルは上書きしません。"
            }
        })
        .wrap(),
    );
    choose_folder
}
