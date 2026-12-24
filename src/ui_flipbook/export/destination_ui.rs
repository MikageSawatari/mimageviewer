use super::*;
use crate::anim_export_ui::{self, BookDestinationChoices, Destination, FieldIds, Naming};
use crate::flipbook::export_model::{ExportDestination, FrameExportMetadata};

pub(super) fn naming(options: &ExportOptions, book_name: Option<&str>) -> Naming {
    Naming {
        destination: book_name
            .map(|name| Destination::Book {
                name: name.to_owned(),
            })
            .unwrap_or_else(|| match &options.destination {
                ExportDestination::Folder { path } => Destination::Folder { path: path.clone() },
                ExportDestination::SameAsSource { subfolder } => Destination::SameAsSource {
                    subfolder: subfolder.clone(),
                },
            }),
        template: options.template().to_owned(),
        overwrite: options.overwrite,
    }
}
pub(super) fn validation_error(
    options: &ExportOptions,
    book_name: Option<&str>,
    source: &FrameExportMetadata,
    books_root: &std::path::Path,
    books: &BookDestinationChoices,
) -> Option<&'static str> {
    naming(options, book_name).validation_error(&source.source_naming(), books_root, Some(books))
}
/// Pure projection: the shared editor does not own flipbook/session types.
pub(super) fn draw(
    ui: &mut egui::Ui,
    options: &mut ExportOptions,
    book_name: &mut Option<String>,
    source: &FrameExportMetadata,
    books: &BookDestinationChoices,
) -> bool {
    let mut fields = naming(options, book_name.as_deref());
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
        Some(books),
    );
    match fields.destination {
        Destination::Book { name } => *book_name = Some(name),
        Destination::Folder { path } => {
            *book_name = None;
            options.destination = ExportDestination::Folder { path };
        }
        Destination::SameAsSource { subfolder } => {
            *book_name = None;
            options.destination = ExportDestination::SameAsSource { subfolder };
        }
    }
    *options.template_mut() = fields.template;
    options.overwrite = fields.overwrite;
    choose_folder
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::{NodeT, Queryable};

    #[test]
    fn flipbook_saved_options_keep_the_legacy_json_shape() {
        let legacy = serde_json::json!({
            "format": "Mp4",
            "mp4_long_edge": 1280,
            "gif_long_edge": 480,
            "aspect": "First",
            "repeats": null,
            "destination": {"SameAsSource": {"subfolder": ""}},
            "mp4_template": "<filename>_flipbook",
            "gif_template": "<filename>_flipbook_gif",
            "overwrite": "Rename"
        });
        let mut options = ExportOptions::default();
        assert_eq!(serde_json::to_value(&options).unwrap(), legacy);
        assert_eq!(
            serde_json::from_value::<ExportOptions>(legacy).unwrap(),
            options
        );
        options.destination = ExportDestination::Folder {
            path: "output".into(),
        };
        assert_eq!(
            serde_json::to_value(&options).unwrap()["destination"],
            serde_json::json!({"Folder": {"path": "output"}})
        );
    }

    #[test]
    fn flipbook_projection_uses_transient_book_before_saved_destination() {
        let options = ExportOptions::default();
        assert_eq!(
            naming(&options, Some("作品")).destination,
            Destination::Book {
                name: "作品".into()
            }
        );
        assert_eq!(naming(&options, None).destination, Destination::default());
    }

    #[test]
    fn flipbook_shared_naming_preserves_existing_saved_options_and_offers_book_choice() {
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
                    assert!(!draw(
                        ui,
                        options,
                        &mut None,
                        &source,
                        &BookDestinationChoices {
                            names: Ok(vec!["作品".into()]),
                            selected: None,
                        }
                    ));
                },
                options,
            );
        h.run_steps(3);
        h.get_by_label("本");
        h.get_by_label("同じ名前があるとき");
        assert_eq!(serde_json::to_value(h.state()).unwrap(), saved);
    }

    #[test]
    fn flipbook_book_selection_preserves_saved_destination_and_allows_normal_option_edits() {
        let options = ExportOptions {
            destination: ExportDestination::Folder {
                path: "previous-output".into(),
            },
            ..Default::default()
        };
        let saved = serde_json::to_value(&options).unwrap();
        let mut h = crate::test_ui::builder()
            .with_size(egui::vec2(700.0, 700.0))
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui_state(
                |ui, state: &mut (ExportOptions, Option<String>)| {
                    draw(
                        ui,
                        &mut state.0,
                        &mut state.1,
                        &FrameExportMetadata {
                            visible_source_path: "images/source.png".into(),
                            filename: "source".into(),
                            dirname: "images".into(),
                            source_ext: "png".into(),
                        },
                        &BookDestinationChoices {
                            names: Ok(vec!["作品集".into(), "下書き".into()]),
                            selected: Some("下書き".into()),
                        },
                    );
                },
                (options, None),
            );
        h.run_steps(3);
        h.get_by_label("本").click();
        h.run_steps(3);
        assert_eq!(h.state().1.as_deref(), Some("下書き"));
        assert_eq!(serde_json::to_value(&h.state().0).unwrap(), saved);
        assert!(h.get_all_by_label("書き出し先の本").next().is_some());
        assert!(h.query_by_label("同じ名前があるとき").is_none());
        // Templates and other preferences keep their normal settings owner even
        // while the destination is an operation-local book.
        h.state_mut().0.mp4_template = "edited_<filename>".into();
        h.state_mut().0.gif_template = "edited_gif".into();
        h.state_mut().0.format = ExportFormat::Gif;
        h.run_steps(3);
        let edited = serde_json::to_value(&h.state().0).unwrap();
        assert_eq!(edited["destination"], saved["destination"]);
        assert_ne!(edited["gif_template"], saved["gif_template"]);
        assert_eq!(h.state().1.as_deref(), Some("下書き"));
        h.get_by_label("元と同じフォルダ").click();
        h.run_steps(3);
        assert_eq!(h.state().1, None);
        assert_eq!(h.state().0.destination, ExportDestination::default());
        h.get_by_label("同じ名前があるとき");
    }
}
