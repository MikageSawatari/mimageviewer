mod export_5150_tests {
    use super::*;
    use crate::export_batch::BOOKSHELF_DESTINATION_ERROR;
    use crate::export_dialog::{
        ExportComposite, ExportDialogState, ExportFormat, ExportPageComposite, ExportScale,
        ExportSource,
    };
    use egui_kittest::kittest::{NodeT, Queryable};
    use std::path::{Path, PathBuf};

    #[test]
    fn image_export_visible_archive_scope_preserves_physical_source_and_other_items() {
        for extension in ["rar", "7z", "lzh"] {
            let mut app = crate::app::setup_app_for_test();
            let original = PathBuf::from(format!("D:/Library/book.{extension}"));
            let cache = crate::archive_cache::cache_zip_path_for_data_dir(
                Path::new("C:/profile"),
                &original,
            );
            let unrelated = PathBuf::from("E:/Other/other.zip");
            let image = PathBuf::from("E:/Pictures/image.png");
            let pdf = PathBuf::from("E:/Documents/book.pdf");
            let epub = PathBuf::from("E:/Documents/book.epub");
            app.current_folder = Some(cache.clone());
            app.archive_source_override = Some(original.clone());
            app.items = vec![
                GridItem::ZipImage {
                    zip_path: cache.clone(),
                    entry_name: "nested/page.JPEG".into(),
                },
                GridItem::ZipImage {
                    zip_path: unrelated.clone(),
                    entry_name: "page.png".into(),
                },
                GridItem::Image(image.clone()),
                GridItem::PdfPage {
                    pdf_path: pdf.clone(),
                    page_num: 0,
                    content_type: None,
                },
                GridItem::PdfPage {
                    pdf_path: epub.clone(),
                    page_num: 1,
                    content_type: None,
                },
            ];
            app.thumbnails = vec![ThumbnailState::Pending; 5];
            for (idx, expected) in [&original, &unrelated, &image, &pdf, &epub]
                .into_iter()
                .enumerate()
            {
                let item = app.batch_export_item_for_idx(idx).unwrap().unwrap();
                assert_eq!(item.source_dir, expected.parent().unwrap());
                assert_eq!(item.dirname, App::batch_export_dirname_for_path(expected));
                let (source, label, _, source_dir, _) =
                    app.export_source_info_for_idx(idx).unwrap();
                assert_eq!(source_dir, expected.parent().unwrap());
                assert!(label.contains(expected.display().to_string().as_str()), "{label}");
                if idx == 0 {
                    assert_eq!(item.filename, "book_page");
                    assert_eq!(item.source_ext, "jpeg");
                    assert_eq!(crate::export_batch::source_path(&item.source), cache);
                    assert!(
                        matches!(source, ExportSource::ZipEntry { zip_path, .. } if zip_path == cache)
                    );
                    assert!(!label.contains("archive_cache"));
                }
            }
            app.current_folder = Some(unrelated);
            let item = app.batch_export_item_for_idx(0).unwrap().unwrap();
            assert_eq!(item.source_dir, cache.parent().unwrap());
            let (_, label, _, directory, _) = app.export_source_info_for_idx(0).unwrap();
            assert_eq!(directory, cache.parent().unwrap());
            assert!(label.contains(cache.display().to_string().as_str()));
        }
    }

    fn single_export_state(app: &mut App, directory: &Path) -> Box<ExportDialogState> {
        app.items = vec![GridItem::Image(PathBuf::from("C:/Pictures/source.png"))];
        app.thumbnails = vec![ThumbnailState::Pending];
        app.fullscreen_idx = Some(0);
        let item = app.batch_export_item_for_idx(0).unwrap().unwrap();
        Box::new(ExportDialogState {
            source: ExportSource::File {
                path: PathBuf::from("C:/Pictures/source.png"),
            },
            source_label: "元画像: C:/Pictures/source.png".into(),
            original_format: crate::save_with_metadata::SrcFormat::Png,
            output_format: ExportFormat::Png,
            scale: ExportScale::Full,
            basename: "source_edited".into(),
            output_dir_text: directory.display().to_string(),
            source_dir: directory.to_owned(),
            include_metadata: false,
            selection: [true, false, false, false, false],
            has_conceal_mask: false,
            sns_split_frames: Vec::new(),
            sns_split_source_size: None,
            composite: ExportComposite::Single(ExportPageComposite {
                source: item.source,
                edits: item.edits,
                pdf_render_long_edge: 4096,
                predicted_size: [8, 8],
                source_size_before_ai: [8, 8],
                has_conceal_mask: false,
            }),
            original_selection: [true, false, false, false, false],
            original_include_metadata: false,
            initial_focus_done: true,
            error: None,
        })
    }

    #[test]
    fn single_export_bookshelf_entry_guard_preserves_dialog_and_settings() {
        let mut app = crate::app::setup_app_for_test();
        app.settings.book_root = Some(PathBuf::from("C:/Books"));
        let before = app.settings.export_last_directory.clone();
        let mut state = Some(single_export_state(
            &mut app,
            Path::new("C:/Books/book/output"),
        ));
        assert_eq!(
            app.start_export_from_dialog(&egui::Context::default(), &mut state)
                .unwrap_err(),
            BOOKSHELF_DESTINATION_ERROR
        );
        assert!(state.is_some());
        assert_eq!(app.settings.export_last_directory, before);
        assert!(app.export_pending.is_none());
    }

    #[test]
    fn single_export_bookshelf_ui_disables_save_and_enter_and_clears_outside() {
        let mut app = crate::app::setup_app_for_test();
        app.settings.book_root = Some(PathBuf::from("C:/Books"));
        app.export_dialog = Some(single_export_state(&mut app, Path::new("C:/Books/book")));
        let mut h = crate::test_ui::builder()
            .with_size(egui::vec2(1093.0, 900.0))
            .with_context_setup(|ctx| {
                crate::ui_fonts::configure_fonts(ctx);
                crate::ime_focus::install_ime_input_policy(ctx);
            })
            .build_ui_state(
                |ui, app: &mut crate::app::AppTestEnvForTest| app.draw_export_dialog(ui.ctx()),
                app,
            );
        h.run_steps(12);
        h.get_by_label(BOOKSHELF_DESTINATION_ERROR);
        assert!(h.get_by_label("保存").accesskit_node().is_disabled());
        h.key_press(egui::Key::Enter);
        h.run_steps(2);
        assert!(h.state().export_pending.is_none());
        assert!(h.state().export_dialog.is_some());
        h.state_mut()
            .export_dialog
            .as_mut()
            .unwrap()
            .output_dir_text = "C:/Pictures".into();
        h.run_steps(3);
        assert!(h.query_by_label(BOOKSHELF_DESTINATION_ERROR).is_none());
        assert!(!h.get_by_label("保存").accesskit_node().is_disabled());
    }
}
