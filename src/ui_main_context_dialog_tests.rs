use super::*;
use egui_kittest::kittest::Queryable;

#[test]
fn section11018_toolbar_context_management_buttons_obey_dialog_admission() {
    use crate::settings::ToolbarSectionId as Section;
    for (section, label) in [
        (Section::Bookshelf, "本の管理…"),
        (Section::Collections, "コレクションを管理…"),
        (Section::Favorites, "お気に入りを編集…"),
        (Section::SmartFolders, "スマートフォルダを管理…"),
        (Section::Tags, "タグを管理…"),
    ] {
        for blocked in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            app.show_operation_customize = blocked;
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(1100.0, 900.0))
                .build_ui_state(
                    move |ui, app| app.draw_section_settings_menu(ui, section),
                    app,
                );
            harness.run();
            harness.get_by_label(label).click();
            harness.run();
            let app = harness.state();
            let opened = match section {
                Section::Bookshelf => app.show_book_manager,
                Section::Collections => app.collection_manager_open(),
                Section::Favorites => app.show_favorites_editor,
                Section::SmartFolders => app.show_smart_folder_editor,
                Section::Tags => app.show_tag_editor,
                _ => unreachable!(),
            };
            assert_eq!(opened, !blocked, "{label}, blocked={blocked}");
        }
    }
}
