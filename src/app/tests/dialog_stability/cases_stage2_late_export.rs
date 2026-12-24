//! Export draft and saved navigation: external actions are never pressed.
use super::cases_stage2_late::case;
use super::*;
use egui::accesskit::Role;

fn export(app: &mut App, ctx: &egui::Context) {
    use crate::export_dialog::*;
    super::cases_stage2_late_viewer::viewer(app, ctx);
    let directory = crate::data_dir::get();
    let path = directory.join("dialog-export.jpg");
    // ui_fullscreen.rs:66761: metadata requires matching input/output formats.
    // Use a genuine disposable JPEG source as well as the JPEG source identity.
    image::RgbImage::from_pixel(32, 32, image::Rgb([255, 255, 255]))
        .save(&path)
        .unwrap();
    app.items[0] = GridItem::Image(path.clone());
    app.settings.conceal_presets = crate::conceal::default_conceal_presets();
    let item = app.batch_export_item_for_idx(0).unwrap().unwrap();
    app.export_dialog = Some(Box::new(ExportDialogState {
        source: ExportSource::File { path },
        source_label: "検証対象".into(),
        original_format: crate::save_with_metadata::SrcFormat::Jpeg,
        output_format: ExportFormat::Jpeg95,
        scale: ExportScale::Full,
        basename: "検証結果".into(),
        output_dir_text: directory.display().to_string(),
        source_dir: directory,
        include_metadata: false,
        selection: [true, false, false, false, false],
        has_conceal_mask: false,
        sns_split_frames: vec![],
        sns_split_source_size: None,
        composite: ExportComposite::Single(ExportPageComposite {
            source: item.source,
            edits: item.edits,
            pdf_render_long_edge: 4096,
            predicted_size: [32, 32],
            source_size_before_ai: [32, 32],
            has_conceal_mask: false,
        }),
        original_selection: [true, false, false, false, false],
        original_include_metadata: false,
        initial_focus_done: true,
        error: None,
    }));
}
pub(super) fn cases() -> Vec<Case> {
    vec![
        case(
            "saved_group_open",
            "本を開く準備中...",
            || egui::Id::unique("saved_group_open_modal"),
            |app, ctx| app.dialog_stability_saved_group(ctx),
            vec![],
        ),
        case(
            "export_dialog",
            "検証対象",
            || window("エクスポート"),
            export,
            vec![
                // ui_fullscreen.rs:66761/66777: start matched, expose the conversion
                // note with PNG/WebP, then finish on JPEG for the metadata checkbox.
                Choice::combo("形式", &["PNG", "WebP", "JPEG 95"]),
                // ui_fullscreen.rs:66761-66770: same-format JPEG enables this draft flag;
                // no metadata file is read or written until Save.
                Choice::click(Role::CheckBox, "AI プロンプト / EXIF を保持"),
                // ui_fullscreen.rs:116773: fixed raster dimensions make each pure scale choice deterministic.
                Choice::click(Role::RadioButton, "そのまま (32×32)"),
                // ui_fullscreen.rs:116773: changes only the draft scale, without resizing pixels.
                Choice::click(Role::RadioButton, "1/2 サイズ (16×16)"),
                // ui_fullscreen.rs:116773: changes only the draft scale, without resizing pixels.
                Choice::click(Role::RadioButton, "1/4 サイズ (8×8)"),
                // ui_fullscreen.rs:116783: changes only the draft scale; this input is below the long-edge threshold.
                Choice::click(Role::RadioButton, "長辺指定 (32×32)"),
                // ui_fullscreen.rs:66822: changes only the output-variant draft; export never starts.
                Choice::click(Role::CheckBox, "現在の設定 (_0)"),
                // ui_fullscreen.rs:66820/66833-66836: empty slots, no conceal mask;
                // add_enabled_ui(false) disables all four preset checkboxes.
                Choice::skip(
                    Role::CheckBox,
                    "プリセット1: 空",
                    "ui_fullscreen.rs:66820-66836: empty preset and no conceal mask, disabled by add_enabled_ui",
                ),
                Choice::skip(
                    Role::CheckBox,
                    "プリセット2: 空",
                    "ui_fullscreen.rs:66820-66836: empty preset and no conceal mask, disabled by add_enabled_ui",
                ),
                Choice::skip(
                    Role::CheckBox,
                    "プリセット3: 空",
                    "ui_fullscreen.rs:66820-66836: empty preset and no conceal mask, disabled by add_enabled_ui",
                ),
                Choice::skip(
                    Role::CheckBox,
                    "プリセット4: 空",
                    "ui_fullscreen.rs:66820-66836: empty preset and no conceal mask, disabled by add_enabled_ui",
                ),
            ],
        ),
    ]
}
pub(super) const COVERAGE: &[(&str, &[&str])] = &[
    ("saved_group_open", &["saved_group_open"]),
    ("export_dialog", &["export_dialog"]),
];
pub(super) const UNAVAILABLE: &[(&str, &str)] = &[];
#[test]
fn dialog_stability_saved_group_open() {
    super::run("saved_group_open");
}
#[test]
fn dialog_stability_export_dialog() {
    super::run("export_dialog");
}
