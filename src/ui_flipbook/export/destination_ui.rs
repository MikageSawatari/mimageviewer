use super::*;
use crate::anim_export_ui::{self, Destination, FieldIds, Naming};
use crate::flipbook::export_model::{ExportDestination, FrameExportMetadata};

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
    naming(options).validation_error(&source.source_naming(), books_root)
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
        &source.source_naming(),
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
