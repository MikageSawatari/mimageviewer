//! Viewer-owned dialogs use an in-memory raster; no decoder or GPU is constructed.
use super::cases_stage2_late::case;
use super::*;
use egui::accesskit::Role;
use std::sync::Arc;

pub(super) fn viewer(app: &mut App, ctx: &egui::Context) {
    let path = crate::data_dir::get().join("dialog-page.png");
    // AppTestEnv owns data_dir; construction writes one disposable raster, never a user file.
    image::RgbaImage::from_pixel(32, 32, image::Rgba([255, 255, 255, 255]))
        .save(&path)
        .unwrap();
    app.items = vec![GridItem::Image(path)];
    app.thumbnails = vec![ThumbnailState::Pending];
    app.fullscreen_idx = Some(0);
    app.viewer_presentation = ViewerPresentation::MainWindow;
    app.fs_cache.insert(
        0,
        FsCacheEntry::Static {
            tex: ctx.load_texture(
                "dialog-page",
                egui::ColorImage::filled([32, 32], egui::Color32::WHITE),
                egui::TextureOptions::LINEAR,
            ),
            pixels: Arc::new(egui::ColorImage::filled([32, 32], egui::Color32::WHITE)),
            source_dims: None,
            load_seq: 0,
            animation: crate::fs_animation::StaticAnimationState::Still,
            preview: None,
            pdf_rerender_failures: vec![],
            pdf_metadata: None,
        },
    );
    app.comic_font_registry_loaded = true;
    app.comic_available_fonts.clear();
    app.comic_font_paths.clear();
    app.comic_presets_loaded = true;
    app.user_stamps_loaded = true;
    app.recent_stamps_loaded = true;
    app.recent_stamps.clear();
    app.user_stamps.clear();
}
fn text(app: &mut App, ctx: &egui::Context) {
    viewer(app, ctx);
    app.text_mode = true;
    let key = app.page_path_key(0).unwrap();
    app.comic_docs.insert(key, vec![]);
}
fn text_case(
    name: &'static str,
    marker: &'static str,
    area: fn() -> egui::Id,
    open: fn(&mut App, &egui::Context),
    choices: Vec<Choice>,
) -> Case {
    let mut c = case(name, marker, area, open, choices);
    c.reason = Some("text_subdialog");
    c
}

// ui_text.rs:114/190, BubblePreset::label, WIN_PRESETS and ONOMATOPOEIA_PRESETS.
const PAINTED_ANNOTATION_CHOICES: &[&str] = &[
    "枠 (長方形)",
    "枠 (角丸)",
    "枠 (楕円)",
    "矢印",
    "蛍光マーカー",
    "蛍光下線",
    "番号バッジ",
    "白矢印カーソル",
    "黒矢印カーソル",
    "指差しカーソル",
    "I ビーム",
    "クリックリング",
    "赤",
    "橙",
    "黄",
    "緑",
    "青",
    "ピンク",
];
const BUBBLE_INSERTIONS: &[&str] = &[
    "通常",
    "角丸",
    "ナレーション",
    "思考",
    "叫び",
    "ささやき",
    "やわらか",
    "多角形",
    "ダイヤ",
    "ハート",
    "矢印",
    "集中線",
    "流線",
    "意識",
    "思考(楕円)",
    "線",
    "二重線",
    "なし",
];
const WINDOW_INSERTIONS: &[&str] = &[
    "DQ風 紺枠",
    "FF風 青グラデ",
    "ツクール窓",
    "ツクール暗幕",
    "枠なし下部",
    "枠あり下部",
    "ノベルADV",
    "ノベルNVL",
    "ノベル白枠",
    "コミックキャプション",
];
const ONOMATOPOEIA_INSERTIONS: &[&str] = &[
    "Otomanopee One",
    "Dela Gothic One",
    "Reggae One",
    "RocknRoll One",
    "Rampart One",
    "Stick",
    "Train One",
    "DotGothic16",
    "Hachi Maru Pop",
    "Darumadrop One",
    "Yusei Magic",
    "Klee One SemiBold",
    "Kaisei Decol Bold",
    "Zen Kurenaido",
    "Kaisei Tokumin ExtraBold",
    "Zen Maru Gothic Black",
    "M PLUS 1",
    "Shippori Mincho Bold",
];

fn annotation_choices() -> Vec<Choice> {
    let mut out: Vec<_> = ["細", "標準", "太", "極太"]
        .into_iter()
        .map(|stroke| {
            // ui_text.rs:1957: stroke selection changes only the annotation-dialog draft.
            Choice::click(Role::Button, stroke)
        })
        .collect();
    for &label in PAINTED_ANNOTATION_CHOICES {
        // ui_text.rs:1870..1940: draft choice is painted with fill/stroke; AccessKit exposes no selected/toggled state to prove activation.
        out.push(Choice::skip(
            Role::Button,
            label,
            "Paint-only selection has no accessible state observation; no unverifiable click",
        ));
    }
    // ui_text.rs:1971: Add saves the composed annotation document; no mutation is submitted.
    out.push(Choice::skip(
        Role::Button,
        "追加",
        "Would insert and save an annotation",
    ));
    out
}

fn insertion_choices(kind: u8) -> Vec<Choice> {
    let labels = match kind {
        0 => BUBBLE_INSERTIONS,
        1 => WINDOW_INSERTIONS,
        2 => ONOMATOPOEIA_INSERTIONS,
        _ => panic!("unknown insertion case"),
    };
    labels
        .iter()
        .copied()
        .map(|label| {
            // ui_text.rs:3700/3905/4120: each thumbnail immediately inserts and saves a page object.
            Choice::skip(Role::Button, label, "Would insert and save a page object")
        })
        .collect()
}

fn stamp_choices() -> Vec<Choice> {
    let mut out: Vec<_> = crate::comic_stamp::EmojiCategory::all()
        .iter()
        .map(|category| {
            // ui_text.rs:5048: category changes only the picker filter; insertion and file-picker buttons are never pressed.
            Choice::click(Role::Button, category.label())
        })
        .collect();
    for entry in crate::comic_stamp::EMOJI_CATALOG
        .iter()
        .filter(|e| !e.name.is_empty())
    {
        // ui_text.rs:5079..5115: each code chip immediately inserts/saves a stamp; no insertion is allowed.
        out.push(Choice::skip(
            Role::Button,
            entry.key,
            "Would insert and save a stamp",
        ));
    }
    // ui_text.rs:4985: opens a native file picker, then starts embedding a real file.
    out.push(Choice::skip(
        Role::Button,
        "画像ファイルから追加…",
        "Would open a native file picker",
    ));
    out
}

pub(super) fn cases() -> Vec<Case> {
    let mut out = vec![
        case_mask_detect_progress(),
        case(
            "local_adjust_add_layer",
            "使いたいマスク種類を選んでください。クリックするとレイヤーを追加します。",
            || window("補正レイヤーを追加"),
            |app, ctx| {
                local(app, ctx);
                app.local_adjust_add_layer_dialog_open = true;
            },
            vec![],
        ),
        case(
            "local_adjust_change_mask",
            "加工内容は残したまま、選択中レイヤーのベースマスクだけを変更します。",
            || window("マスク種類変更"),
            |app, ctx| {
                local(app, ctx);
                app.local_adjust_change_mask_dialog_open = true;
            },
            vec![
                // ui_adjustment_panel.rs:15468: changes only the picker preference, not the layer or disk.
                Choice::click(Role::CheckBox, "追加/削除マスクを維持"),
            ],
        ),
        case(
            "local_adjust_effect_picker",
            "加工内容を選択",
            || window("加工内容を選択"),
            |app, ctx| {
                local(app, ctx);
                app.local_adjust_effect_picker_dialog_open = true;
            },
            vec![],
        ),
        case(
            "slot_save",
            "保存",
            || window("画像補正保存スロット名"),
            |app, ctx| {
                viewer(app, ctx);
                app.slot_save_dialog = Some((0, "検証用".into(), Default::default()));
            },
            vec![],
        ),
        case(
            "mask_detect",
            "検出した領域をマスクに追加します",
            || egui::Id::unique("mask_detect_settings"),
            |app, ctx| {
                viewer(app, ctx);
                // mask_detect.rs:1275/1277/1303: the first checkbox click enables
                // face detection and reveals the shape controls and details disclosure.
                app.settings.mask_detect.face_selected = false;
                app.mask_detect.catalog =
                    crate::app::mask_detect::DetectorCatalogState::Ready(Ok(vec![]));
                app.mask_detect.context.dialog =
                    Some(crate::app::mask_detect::MaskDetectTool::Erase);
            },
            vec![
                // mask_detect.rs:1275: enables the lower controls without starting inference.
                Choice::click(Role::CheckBox, "顔 (内蔵)"),
                // mask_detect.rs:1252: shape selection changes only settings, not inference.
                Choice::click(Role::Button, "楕円"),
                // mask_detect.rs:1257: shape selection changes only settings, not inference.
                Choice::click(Role::Button, "矩形"),
                // mask_detect.rs:1277: disclosure exposes a numeric setting without loading a model.
                Choice::click(Role::DisclosureTriangle, "詳細"),
            ],
        ),
        text_case(
            "text_add_bubble",
            "形を選んでください。クリックで追加します。",
            || egui::Id::unique("text_add_bubble_dialog"),
            |app, ctx| {
                text(app, ctx);
                app.text_add_bubble_dialog = true;
            },
            insertion_choices(0),
        ),
        text_case(
            "text_add_annotation",
            "種類と色、線太さを選んで追加します。",
            || egui::Id::unique("text_add_annotation_dialog"),
            |app, ctx| {
                text(app, ctx);
                app.text_add_annotation_dialog = true;
            },
            annotation_choices(),
        ),
        text_case(
            "text_add_window",
            "メッセージウィンドウを追加",
            || egui::Id::unique("text_add_window_dialog"),
            |app, ctx| {
                text(app, ctx);
                app.text_add_window_dialog = true;
            },
            insertion_choices(1),
        ),
        text_case(
            "text_add_onomatopoeia",
            "オノマトペを追加",
            || egui::Id::unique("text_add_onomatopoeia_dialog"),
            |app, ctx| {
                text(app, ctx);
                app.text_add_onomatopoeia_dialog = true;
            },
            insertion_choices(2),
        ),
        text_case(
            "text_font",
            "種別",
            || egui::Id::unique("text_font_dialog"),
            |app, ctx| {
                text(app, ctx);
                let key = app.page_path_key(0).unwrap();
                app.comic_docs.insert(
                    key,
                    vec![comic_core::AnnotationObject::new_text(
                        1,
                        (16., 16.),
                        Default::default(),
                    )],
                );
                app.text_font_dialog = true;
                app.text_font_dialog_target = Some(1);
            },
            vec![
                // ui_text.rs:4417: category filters a preloaded empty registry; no font file is selected.
                Choice::click(Role::Button, "すべて"),
                // ui_text.rs:4418: category filters a preloaded empty registry; no font file is selected.
                Choice::click(Role::Button, "追加パック (0)"),
                // ui_text.rs:4423: category filters a preloaded empty registry; no file picker is invoked.
                Choice::click(Role::Button, "ユーザー追加"),
                // ui_text.rs:4428: category filters a preloaded empty registry; no OS font enumeration occurs.
                Choice::click(Role::Button, "システム"),
                // ui_text.rs:4409: selecting a font file opens a native picker and may copy a font file.
                Choice::skip(
                    Role::Button,
                    "ファイルから追加…",
                    "Would open a native file picker",
                ),
            ],
        ),
        text_case(
            "text_add_stamp",
            "検索",
            || egui::Id::unique("text_add_stamp_dialog"),
            |app, ctx| {
                text(app, ctx);
                app.text_add_stamp_dialog = true;
            },
            stamp_choices(),
        ),
    ];
    out.extend(super::cases_stage2_late_remaining::cases());
    out
}

fn case_mask_detect_progress() -> Case {
    let mut c = case(
        "mask_detect_progress",
        "キャンセル",
        || egui::Id::unique("mask_detect_progress"),
        |app, ctx| {
            viewer(app, ctx);
            app.dialog_stability_mask_detect_progress(ctx);
        },
        vec![],
    );
    c.reason = Some("mask_detect");
    c
}

fn local(app: &mut App, ctx: &egui::Context) {
    viewer(app, ctx);
    app.local_adjust_mode = true;
    let mut layer = local_adjust_core::LocalAdjustmentLayer::new(
        "検証用",
        local_adjust_core::LocalMask::Full,
        local_adjust_core::LocalEffect::None,
    );
    layer.enabled = false;
    app.local_adjust_page_layers
        .insert(0, Arc::new(vec![layer]));
}

pub(super) const COVERAGE: &[(&str, &[&str])] = &[
    ("slot_save", &["slot_save"]),
    ("mask_detect", &["mask_detect", "mask_detect_progress"]),
    ("local_adjust_add_layer", &["local_adjust_add_layer"]),
    ("local_adjust_change_mask", &["local_adjust_change_mask"]),
    (
        "local_adjust_effect_picker",
        &["local_adjust_effect_picker"],
    ),
    (
        "text_subdialog",
        &[
            "text_add_bubble",
            "text_add_annotation",
            "text_add_window",
            "text_add_onomatopoeia",
            "text_font",
            "text_add_stamp",
        ],
    ),
];
pub(super) const UNAVAILABLE: &[(&str, &str)] = &[];
macro_rules! tests { ($($name:ident),* $(,)?) => { $(#[test] fn $name() { super::run(stringify!($name).strip_prefix("dialog_stability_").unwrap()); })* }; }
tests! { dialog_stability_local_adjust_add_layer, dialog_stability_local_adjust_change_mask, dialog_stability_local_adjust_effect_picker,
dialog_stability_mask_detect_progress,
dialog_stability_slot_save, dialog_stability_mask_detect, dialog_stability_text_add_bubble,
dialog_stability_text_add_annotation, dialog_stability_text_add_window, dialog_stability_text_add_onomatopoeia,
dialog_stability_text_font, dialog_stability_text_add_stamp }
