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
    naming(options).validation_error(&source.source_naming(), books_root, None)
}
/// Pure projection: the shared editor does not own flipbook/session types.
pub(super) fn draw(
    ui: &mut egui::Ui,
    options: &mut ExportOptions,
    source: &FrameExportMetadata,
) -> Result<bool, &'static str> {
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
        None,
    );
    options.destination = project_destination(fields.destination)?;
    *options.template_mut() = fields.template;
    options.overwrite = fields.overwrite;
    Ok(choose_folder)
}

fn project_destination(destination: Destination) -> Result<ExportDestination, &'static str> {
    match destination {
        Destination::Folder { path } => Ok(ExportDestination::Folder { path }),
        Destination::SameAsSource { subfolder } => {
            Ok(ExportDestination::SameAsSource { subfolder })
        }
        Destination::Book { .. } => Err("パラパラ再生では本への書き出しに対応していません"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::Queryable;

    #[test]
    fn flipbook_projection_reports_unsupported_book_destination() {
        assert_eq!(
            project_destination(Destination::Book { name: "本".into() }),
            Err("パラパラ再生では本への書き出しに対応していません")
        );
        assert_eq!(
            project_destination(Destination::default()),
            Ok(ExportDestination::default())
        );
    }

    #[test]
    fn flipbook_shared_naming_preserves_existing_saved_options_and_hides_book_choice() {
        let options = ExportOptions::default();
        let saved = serde_json::to_value(&options).unwrap();
        let source = FrameExportMetadata {
            visible_source_path: "C:/images/source.png".into(),
            filename: "source".into(),
            dirname: "images".into(),
            source_ext: "png".into(),
        };
        let mut h = crate::test_ui::builder()
            .with_size(egui::vec2(700.0, 700.0))
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui_state(
                move |ui, options: &mut ExportOptions| {
                    assert_eq!(draw(ui, options, &source), Ok(false));
                },
                options,
            );
        h.run_steps(3);
        assert!(h.query_by_label("本").is_none());
        h.get_by_label("同じ名前があるとき");
        assert_eq!(serde_json::to_value(h.state()).unwrap(), saved);
    }
}
