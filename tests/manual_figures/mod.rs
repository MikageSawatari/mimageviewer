//! マニュアル用 AI タグ画像 (通常のテストでは生成しない)。
//!
//! cargo test -p mimageviewer --test integration ui_snapshot::manual_figures::generate_ai_tag_manual_figures -- --ignored
//!
//! UI を変えたら再生成して目で確かめる。製品は起動しない。
//! 出力: htdocs/mimageviewer/manual/images/fig-ai-tag-*.webp
//! 文字列の確認表: docs/ai-tag-manual-figures-964.md

use std::{cell::Cell, fs, path::Path, rc::Rc};

use egui::{Rect, Vec2};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use image::RgbaImage;
use mimageviewer::os_theme::ResolvedTheme;

const PIXELS_PER_POINT: f32 = 1.5;
const WEBP_QUALITY: f32 = 90.0;
const MENU_LABELS: [&str; 3] = [
    "手のタグとしてコピー",
    "この AI のタグを外す",
    "このタグで探す",
];

/// Crop using measured logical bounds, never a guessed text/line height.
fn crop(image: &RgbaImage, bounds: Rect) -> RgbaImage {
    assert!(bounds.is_finite() && bounds.is_positive(), "{bounds:?}");
    let left = (bounds.left() * PIXELS_PER_POINT).floor().max(0.0) as u32;
    let top = (bounds.top() * PIXELS_PER_POINT).floor().max(0.0) as u32;
    let right = ((bounds.right() * PIXELS_PER_POINT).ceil() as u32).min(image.width());
    let bottom = ((bounds.bottom() * PIXELS_PER_POINT).ceil() as u32).min(image.height());
    assert!(right > left && bottom > top, "empty crop: {bounds:?}");
    image::imageops::crop_imm(image, left, top, right - left, bottom - top).to_image()
}

fn capture(
    theme: ResolvedTheme,
    size: Vec2,
    mut draw: impl FnMut(&mut egui::Ui) -> Rect,
    select_bounds: impl FnOnce(&mut Harness<'_>, Rect) -> Rect,
) -> RgbaImage {
    let bounds = Rc::new(Cell::new(Rect::NOTHING));
    let measured = Rc::clone(&bounds);
    let mut harness = crate::test_ui::builder()
        .with_size(size)
        .with_pixels_per_point(PIXELS_PER_POINT)
        // Harness applies this after context_setup, so set both explicitly.
        .with_theme(match theme {
            ResolvedTheme::Light => egui::Theme::Light,
            ResolvedTheme::Dark => egui::Theme::Dark,
        })
        .with_context_setup(move |ctx| {
            mimageviewer::ui_fonts::configure_fonts(ctx);
            mimageviewer::os_theme::apply_resolved(ctx, theme);
        })
        .build_ui(move |ui| {
            // An opaque themed backing also covers the crop's small outer margin.
            ui.painter()
                .with_clip_rect(ui.ctx().content_rect())
                .rect_filled(ui.ctx().content_rect(), 0.0, ui.visuals().panel_fill);
            measured.set(draw(ui));
        });
    harness.run();
    harness.event(egui::Event::PointerGone);
    harness.run();
    let selected = select_bounds(&mut harness, bounds.get());
    harness.event(egui::Event::PointerGone);
    harness.run();
    assert!(
        harness.ctx.content_rect().contains_rect(selected),
        "manual figure would clip content: {selected:?}"
    );
    let image = harness.render().expect("render manual figure");
    assert_eq!(image.width(), (size.x * PIXELS_PER_POINT).round() as u32);
    assert_eq!(image.height(), (size.y * PIXELS_PER_POINT).round() as u32);
    crop(&image, selected)
}

fn unchanged_bounds(_: &mut Harness<'_>, bounds: Rect) -> Rect {
    // Match the existing snapshots' 8pt margin, without unused viewport height.
    bounds.expand(8.0)
}

fn assert_nonempty(image: &RgbaImage) {
    assert!(image.width() > 0 && image.height() > 0);
    let first = image.pixels().next().expect("nonzero image");
    assert!(image.pixels().any(|pixel| pixel != first), "blank figure");
    assert!(
        image.pixels().all(|pixel| pixel.0[3] == 255),
        "transparent figure"
    );
}

/// Theme captures are joined as pixels, with no second screenshot/editor step.
fn join(light: RgbaImage, dark: RgbaImage, vertically: bool) -> RgbaImage {
    assert_nonempty(&light);
    assert_nonempty(&dark);
    // The same controls must retain the same layout under both themes.
    assert_eq!(light.dimensions(), dark.dimensions());
    let (width, height) = light.dimensions();
    let mut result = RgbaImage::new(
        if vertically { width } else { width * 2 },
        if vertically { height * 2 } else { height },
    );
    image::imageops::replace(&mut result, &light, 0, 0);
    image::imageops::replace(
        &mut result,
        &dark,
        if vertically { 0 } else { i64::from(width) },
        if vertically { i64::from(height) } else { 0 },
    );
    result
}

fn write_webp(directory: &Path, name: &str, image: &RgbaImage) {
    assert_nonempty(image);
    let encoded =
        webp::Encoder::from_rgba(image.as_raw(), image.width(), image.height()).encode(WEBP_QUALITY);
    assert!(!encoded.is_empty(), "empty WebP: {name}");
    let path = directory.join(format!("fig-ai-tag-{name}.webp"));
    fs::write(&path, &*encoded).expect("write manual WebP");
    println!(
        "{} ({} x {})",
        path.display(),
        image.width(),
        image.height()
    );
}

#[test]
#[ignore = "manual WebP regeneration; design owner must inspect the resulting images"]
fn generate_ai_tag_manual_figures() {
    let directory =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("htdocs/mimageviewer/manual/images");
    fs::create_dir_all(&directory).expect("create manual images directory");
    let panel_size = egui::vec2(480.0, 360.0);
    let panel = capture(
        ResolvedTheme::Dark,
        panel_size,
        mimageviewer::draw_auto_tag_metadata_manual_fixture,
        |harness, bounds| {
            for label in [
                "AI 長い髪",
                "AI 笑顔",
                "AI 青空",
                "AI 屋外",
                "AI 花",
                "AI ドレス",
                "内容の区分: 全年齢",
                "外した AI のタグ (1)",
            ] {
                let _ = harness.get_by_label(label);
            }
            for label in ["キャラクター", "作品名", "青い目", "戻す"] {
                assert!(
                    harness.query_by_label(label).is_none(),
                    "unexpected row: {label}"
                );
            }
            bounds.expand(8.0)
        },
    );
    write_webp(&directory, "panel", &panel);

    let menu = capture(
        ResolvedTheme::Dark,
        panel_size,
        mimageviewer::draw_auto_tag_metadata_manual_fixture,
        |harness, _| {
            harness.get_by_label("AI 長い髪").click_secondary();
            harness.run();
            MENU_LABELS
                .into_iter()
                .fold(Rect::NOTHING, |bounds, label| {
                    bounds.union(harness.get_by_label(label).rect())
                })
                .expand(8.0)
        },
    );
    write_webp(&directory, "menu", &menu);

    let category_menu = |theme| {
        capture(
            theme,
            egui::vec2(340.0, 280.0),
            mimageviewer::draw_content_category_facet_fixture,
            |harness, bounds| {
                for label in ["内容の区分 (1)", "すべて表示"] {
                    let _ = harness.get_by_label(label);
                }
                for (label, selected) in [
                    ("未判定 (3)", true),
                    ("全年齢 (12)", true),
                    ("やや注意 (5)", true),
                    ("成人向け寄り (2)", false),
                    ("成人向け (1)", false),
                ] {
                    assert_eq!(
                        harness.get_by_label(label).accesskit_node().toggled(),
                        Some(if selected {
                            egui::accesskit::Toggled::True
                        } else {
                            egui::accesskit::Toggled::False
                        }),
                    );
                }
                unchanged_bounds(harness, bounds)
            },
        )
    };
    let image = join(
        category_menu(ResolvedTheme::Light),
        category_menu(ResolvedTheme::Dark),
        false,
    );
    write_webp(&directory, "content-category", &image);

    let agent = capture(
        ResolvedTheme::Dark,
        egui::vec2(600.0, 650.0),
        mimageviewer::draw_agent_auto_tag_manual_fixture,
        |harness, bounds| {
            for label in [
                "縮小画像を AI に見せる",
                "撮影位置 (GPS) を AI に見せる",
                "AI 説明文を AI に見せる",
            ] {
                assert_eq!(
                    harness.get_by_label(label).accesskit_node().toggled(),
                    Some(egui::accesskit::Toggled::False)
                );
            }
            let checkbox = harness.get_by_label("AI が付けたタグを AI に見せる");
            assert_eq!(
                checkbox.accesskit_node().toggled(),
                Some(egui::accesskit::Toggled::False)
            );
            // Do not include the following checkbox in the crop's lower padding.
            Rect::from_min_max(
                bounds.min - egui::vec2(8.0, 8.0),
                egui::pos2(bounds.right() + 8.0, checkbox.rect().bottom() + 1.0),
            )
        },
    );
    write_webp(&directory, "agent", &agent);

    let preferences = capture(
        ResolvedTheme::Dark,
        egui::vec2(600.0, 1000.0),
        mimageviewer::draw_auto_tag_preferences_manual_fixture,
        unchanged_bounds,
    );
    write_webp(&directory, "preferences", &preferences);
}
