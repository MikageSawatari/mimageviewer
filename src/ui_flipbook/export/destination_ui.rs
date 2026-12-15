use super::*;
use crate::anim_export_ui::{self, Destination, FieldIds, Naming, SourceNaming};
use crate::flipbook::export_model::{ExportDestination, FrameExportMetadata};

fn source_naming(source: &FrameExportMetadata) -> SourceNaming {
    SourceNaming {
        visible_source_path: source.visible_source_path.clone(),
        filename: source.filename.clone(),
        dirname: source.dirname.clone(),
        source_ext: source.source_ext.clone(),
    }
}
fn naming(options: &ExportOptions) -> Naming {
    Naming {
        destination: match &options.destination {
            ExportDestination::Folder { path } => Destination::Folder { path: path.clone() },
            ExportDestination::SameAsSource { subfolder } => Destination::SameAsSource {
                subfolder: subfolder.clone(),
            },
        },
        template: options.template().to_owned(),
        overwrite: options.overwrite,
    }
}
pub(super) fn validation_error(
    options: &ExportOptions,
    source: &FrameExportMetadata,
    books_root: &std::path::Path,
) -> Option<&'static str> {
    naming(options).validation_error(&source_naming(source), books_root)
}
/// Pure projection: the shared editor does not own flipbook/session types.
pub(super) fn draw(
    ui: &mut egui::Ui,
    options: &mut ExportOptions,
    source: &FrameExportMetadata,
) -> bool {
    let mut fields = naming(options);
    let choose_folder = anim_export_ui::draw_naming(
        ui,
        &mut fields,
        &source_naming(source),
        options.format,
        FieldIds {
            directory: egui::Id::unique("flipbook_export_directory"),
            subfolder: egui::Id::unique("flipbook_export_subfolder"),
            template: template_field_id(options.format),
            template_open: None,
        },
    );
    options.destination = match fields.destination {
        Destination::Folder { path } => ExportDestination::Folder { path },
        Destination::SameAsSource { subfolder } => ExportDestination::SameAsSource { subfolder },
    };
    *options.template_mut() = fields.template;
    options.overwrite = fields.overwrite;
    choose_folder
}
