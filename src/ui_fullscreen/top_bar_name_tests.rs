use super::*;
use crate::settings::TopBarNameDisplay;
use crate::ui_helpers::ViewerChromeSurface;
use std::path::{Path, PathBuf};

/// Headless transport for the production viewer entry, including its immediate child viewport.
/// Use on a dedicated test thread: egui's immediate renderer is thread-local.
#[cfg(windows)]
pub(crate) struct TopBarNameViewer {
    ctx: egui::Context,
    child_events: std::rc::Rc<std::cell::RefCell<Vec<egui::Event>>>,
    child_paint: std::rc::Rc<std::cell::RefCell<Option<(egui::ViewportId, Vec<String>)>>>,
    time: std::rc::Rc<std::cell::Cell<f64>>,
}

#[cfg(windows)]
impl TopBarNameViewer {
    pub(crate) const FULL: &str = "C:/photos/image.png";
    pub(crate) const SHORT: &str = "image.png";

    pub(crate) fn new() -> Self {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        crate::key_input::install_operation_input_plugin(&ctx);
        page_turn::install(&ctx);
        install_fs_navigator_input_tracking(&ctx);
        // One production pass per frame makes the acceptance pass observable separately
        // from the next destination's pass, rather than retaining only a discarded pass.
        ctx.options_mut(|options| options.max_passes = 1.try_into().unwrap());
        ctx.set_embed_viewports(false);
        let child_events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let child_paint = std::rc::Rc::new(std::cell::RefCell::new(None));
        let time = std::rc::Rc::new(std::cell::Cell::new(0.0));
        let events = child_events.clone();
        let paint = child_paint.clone();
        let child_time = time.clone();
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut child| {
            crate::key_input::set_test_frame_for_viewport(child.ids.this, vec![]);
            let mut input = Self::input(child.ids.this, child_time.get(), events.take());
            input.viewports.entry(child.ids.this).or_default().parent = Some(child.ids.parent);
            let output = crate::test_ui::headless_paint_output(ctx.run_ui(input, |ui| {
                (child.viewport_ui_cb)(ui);
            }));
            *paint.borrow_mut() = Some((child.ids.this, Self::bar_text(&output)));
            output.drop_without_applying_deltas();
        });
        Self {
            ctx,
            child_events,
            child_paint,
            time,
        }
    }

    pub(crate) fn seed(&self, app: &mut App, in_window: bool) {
        app.items = vec![GridItem::Image(PathBuf::from(Self::FULL))];
        app.visible_indices = vec![0];
        app.thumbnails = vec![ThumbnailState::Pending];
        app.image_metas = vec![None];
        app.current_folder = None;
        app.fullscreen_idx = Some(0);
        app.selected = Some(0);
        app.spread_mode = SpreadMode::Single;
        app.reading_flow = ReadingFlow::Paged;
        app.fs_prev_focused = true;
        app.viewer_presentation = if in_window {
            ViewerPresentation::MainWindow
        } else {
            ViewerPresentation::Fullscreen
        };
        app.native_video_in_window_active = in_window;
        app.settings.video_in_window_mode = in_window;
        app.settings.fullscreen_top_bar_locked = true;
        app.settings.page_turn_animation_enabled = false;
        app.settings.fullscreen_navigator_visible = false;
        app.settings.still_seek_strip_visible = false;
        app.settings.prefetch_back = 0;
        app.settings.prefetch_forward = 0;
        app.settings.ai_upscale_prefetch_back = 0;
        app.settings.ai_upscale_prefetch_forward = 0;
        app.rotation_cache
            .insert(0, crate::rotation_db::Rotation::None);
        crate::app::source_texture_test_support::seed(app, &self.ctx, 0);
        app.record_page_dims_for_spread(0, (400, 600));
    }

    fn input(viewport: egui::ViewportId, time: f64, events: Vec<egui::Event>) -> egui::RawInput {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
        let mut input = egui::RawInput {
            viewport_id: viewport,
            screen_rect: Some(rect),
            time: Some(time),
            focused: true,
            events: std::iter::once(egui::Event::ModifiersChanged(egui::Modifiers::NONE))
                .chain(events)
                .collect(),
            ..Default::default()
        };
        input.viewports.entry(viewport).or_default().focused = Some(true);
        input
    }

    fn bar_text(output: &egui::FullOutput) -> Vec<String> {
        fn collect(shape: &egui::Shape, lines: &mut Vec<String>) {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, lines)),
                egui::Shape::Text(text) if (0.0..TOP_BAR_HEIGHT).contains(&text.pos.y) => {
                    lines.push(text.galley.text().to_owned());
                }
                _ => {}
            }
        }
        let mut lines = Vec::new();
        for shape in &output.shapes {
            collect(&shape.shape, &mut lines);
        }
        lines
    }

    pub(crate) fn frame(&self, app: &mut App, events: Vec<egui::Event>) -> Vec<String> {
        app.frame_counter += 1;
        self.time.set(app.frame_counter as f64 / 60.0);
        *self.child_paint.borrow_mut() = None;
        // Route events only. The display choice is exclusively the production pass's local.
        let embedded = app.fullscreen_embedded_still_active();
        let expected_child = app.fullscreen_viewport_id();
        let retires_child = embedded
            && app.fs_viewport_output.is_some()
            && !app.active_detached_session_owns_visible_fullscreen_viewport();
        let root_events = if embedded {
            events
        } else {
            *self.child_events.borrow_mut() = events;
            vec![]
        };
        crate::key_input::set_test_frame_for_viewport(egui::ViewportId::ROOT, vec![]);
        let output = crate::test_ui::headless_paint_output(self.ctx.run_ui(
            Self::input(egui::ViewportId::ROOT, self.time.get(), root_events),
            |ui| app.render_fullscreen_viewport(ui),
        ));
        let lines = if embedded {
            // The production embedded branch paints ROOT first, then invokes the old
            // child's empty callback to submit Visible(false). That callback is not
            // the viewer's paint output; keep reading this pass's ROOT shapes.
            let hidden_child = self.child_paint.borrow_mut().take();
            assert_eq!(
                hidden_child.is_some(),
                retires_child,
                "only an existing fullscreen child should receive the hide callback"
            );
            if let Some((viewport, hidden_lines)) = hidden_child {
                assert_eq!(viewport, expected_child);
                assert!(
                    hidden_lines.is_empty(),
                    "retired child must not paint a bar: {hidden_lines:?}"
                );
                assert!(
                    !app.fs_viewport_output.is_some(),
                    "the old child must be hidden after ROOT paint"
                );
            }
            Self::bar_text(&output)
        } else {
            let (viewport, lines) = self
                .child_paint
                .borrow_mut()
                .take()
                .expect("production viewer must paint its immediate child");
            assert_eq!(viewport, expected_child);
            lines
        };
        output.drop_without_applying_deltas();
        assert_eq!(app.fullscreen_idx, Some(0));
        lines
    }

    pub(crate) fn assert_name(lines: &[String], expected: &str, unexpected: &str) {
        assert!(
            lines.iter().any(|line| line == expected),
            "missing {expected:?}: {lines:?}"
        );
        assert!(
            !lines.iter().any(|line| line == unexpected),
            "unexpected {unexpected:?}: {lines:?}"
        );
    }
}

fn page(full: &str, short: &str) -> FsTopBarPageInfo {
    FsTopBarPageInfo {
        location_display: full.into(),
        location_name: short.into(),
        image_dims: Some((640, 480)),
        image_file_size: Some(100),
        image_downscaled: false,
        pdf_content_type: None,
        ai_upscale_info: None,
    }
}

fn paint_rows(
    ctx: &egui::Context,
    pages: &[FsTopBarPageInfo],
    show_full_path: bool,
    pointer: Option<egui::Pos2>,
    time: f64,
    next_x: f32,
) -> (Vec<String>, egui::Rect) {
    let mut hit = egui::Rect::NOTHING;
    let output = crate::test_ui::headless_paint_output(
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 300.0),
                )),
                time: Some(time),
                events: pointer
                    .map(|p| vec![egui::Event::PointerMoved(p)])
                    .unwrap_or_default(),
                ..Default::default()
            },
            |ui| {
                let bar =
                    egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, TOP_BAR_HEIGHT));
                App::draw_fs_top_bar_page_infos(
                    ui,
                    bar,
                    next_x,
                    pages,
                    show_full_path,
                    false,
                    None,
                    &mut FsPageNavRequest::default(),
                );
                if let Some(response) = ui
                    .ctx()
                    .read_response(ui.scope_id().with(("fs_top_bar_page_info", 0usize)))
                {
                    hit = response.rect;
                }
            },
        ),
    );
    let mut lines = Vec::new();
    for shape in &output.shapes {
        text_lines(&shape.shape, &mut lines);
    }
    (lines, hit)
}

fn text_lines(shape: &egui::Shape, lines: &mut Vec<String>) {
    match shape {
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| text_lines(shape, lines)),
        egui::Shape::Text(text) => lines.push(text.galley.text().to_owned()),
        _ => {}
    }
}

#[test]
fn top_bar_name_policy_covers_all_modes_and_surfaces() {
    let surfaces = [
        ViewerChromeSurface::MainEmbedded,
        ViewerChromeSurface::Fullscreen,
        ViewerChromeSurface::Detached {
            window_id: 7,
            borderless_applied: false,
        },
        ViewerChromeSurface::Detached {
            window_id: 7,
            borderless_applied: true,
        },
    ];
    for (mode, expected) in [
        (TopBarNameDisplay::FullPath, [true; 4]),
        (TopBarNameDisplay::FileNameOnly, [false; 4]),
        (
            TopBarNameDisplay::FileNameInWindow,
            [false, true, false, true],
        ),
        (TopBarNameDisplay::Unknown, [true; 4]),
    ] {
        for (surface, expected) in surfaces.into_iter().zip(expected) {
            assert_eq!(
                mode.shows_full_path(surface.is_f11_fullscreen()),
                expected,
                "{mode:?} {surface:?}"
            );
        }
    }
}

#[test]
fn top_bar_name_logical_paths_cover_nested_zip_epub_japanese_and_media() {
    for entry in [
        "outer.zip/章/深い階層/画像.png",
        r"outer.zip\章\深い階層\画像.png",
    ] {
        let item = GridItem::ZipImage {
            zip_path: "C:/books/別の本.zip".into(),
            entry_name: entry.into(),
        };
        let text = compute_top_bar_location_text(
            Some(&item),
            Some(Path::new("C:/cache/book.zip")),
            Some(Path::new("D:/元の本.rar")),
        );
        assert_eq!(text.full, format!("C:/books/別の本.zip > {entry}"));
        assert_eq!(text.short, "画像.png");
    }
    let item = GridItem::PdfPage {
        pdf_path: "D:/本/日本語.epub".into(),
        page_num: 11,
        content_type: None,
    };
    let text = compute_top_bar_location_text(Some(&item), None, None);
    assert_eq!(text.full, "D:/本/日本語.epub > Page 12");
    assert_eq!(text.short, "Page 12");
    for item in [
        GridItem::Image("D:/絵/画像.png".into()),
        GridItem::Video("D:/絵/画像.png".into()),
        GridItem::Audio("D:/絵/画像.png".into()),
    ] {
        for folder in [None, Some(Path::new("C:/unrelated/search-root"))] {
            let text = compute_top_bar_location_text(
                Some(&item),
                folder,
                Some(Path::new("C:/unrelated.rar")),
            );
            assert_eq!(text.full, "D:/絵/画像.png");
            assert_eq!(text.short, "画像.png");
        }
    }
    assert_eq!(
        compute_top_bar_location_text(None, None, None),
        TopBarLocationText::default()
    );
}

#[test]
fn top_bar_name_single_and_spread_draw_short_and_hover_full_with_info() {
    for count in [1, 2] {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        ctx.global_style_mut(|style| {
            style.interaction.tooltip_delay = 0.0;
            style.interaction.tooltip_grace_time = 0.0;
        });
        let pages = [
            page("C:/photos/left.png", "left.png"),
            page("D:/books/book.zip > chapter/right.png", "right.png"),
        ];
        let pages = &pages[..count];
        let (lines, _) = paint_rows(&ctx, pages, false, None, 0.0, 700.0);
        for p in pages {
            assert!(lines.contains(&p.location_name), "{lines:?}");
            assert!(!lines.contains(&p.location_display), "{lines:?}");
        }
        let (_, hit) = paint_rows(&ctx, pages, false, None, 0.1, 700.0);
        assert!(hit.is_positive());
        for (row, page) in pages.iter().enumerate() {
            let pointer = if row == 0 {
                hit.center()
            } else {
                egui::pos2(hit.center().x, TOP_BAR_HEIGHT - 11.5)
            };
            let mut hovered_lines = Vec::new();
            for n in 0..5 {
                hovered_lines = paint_rows(
                    &ctx,
                    pages,
                    false,
                    Some(pointer),
                    (row * 10 + n + 1) as f64,
                    700.0,
                )
                .0;
            }
            assert!(
                hovered_lines
                    .iter()
                    .any(|s| s.contains(&page.location_display)
                        && s.contains("640")
                        && s.contains("480")),
                "{hovered_lines:?}"
            );
        }
        let (full_lines, _) = paint_rows(&ctx, pages, true, None, 30.0, 700.0);
        assert!(full_lines.contains(&pages[0].location_display));
    }
}

#[test]
fn top_bar_name_hover_stays_left_of_buttons_at_narrow_widths() {
    let ctx = egui::Context::default();
    let pages = [page("C:/long/path/image.png", "image.png")];
    for next_x in [700.0, 130.0, 40.0] {
        let _ = paint_rows(&ctx, &pages, false, None, 0.0, next_x);
        let (_, hit) = paint_rows(&ctx, &pages, false, None, 0.1, next_x);
        assert!(hit.right() <= next_x - 12.0);
        assert!(hit.left() >= 12.0);
    }
}

#[cfg(windows)]
#[test]
fn top_bar_name_f11_keeps_pass_selection_until_next_pass_in_both_directions() {
    std::thread::spawn(|| {
        let _input = crate::key_input::lock_test_input();
        for in_window in [true, false] {
            let mut app = crate::app::setup_app_for_test();
            let viewer = TopBarNameViewer::new();
            viewer.seed(&mut app, in_window);
            app.settings.top_bar_name_display = TopBarNameDisplay::FileNameInWindow;
            let (before, after) = if in_window {
                (TopBarNameViewer::SHORT, TopBarNameViewer::FULL)
            } else {
                (TopBarNameViewer::FULL, TopBarNameViewer::SHORT)
            };
            let lines = viewer.frame(&mut app, vec![]);
            TopBarNameViewer::assert_name(&lines, before, after);
            let f11 = [true, false]
                .into_iter()
                .map(|pressed| egui::Event::Key {
                    key: egui::Key::F11,
                    physical_key: Some(egui::Key::F11),
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                })
                .collect();
            let acceptance = viewer.frame(&mut app, f11);
            assert_eq!(
                app.fullscreen_embedded_still_active(),
                !in_window,
                "actual F11 must switch the destination"
            );
            assert_eq!(
                app.viewer_presentation,
                if in_window {
                    ViewerPresentation::Fullscreen
                } else {
                    ViewerPresentation::MainWindow
                }
            );
            TopBarNameViewer::assert_name(&acceptance, before, after);
            let next = viewer.frame(&mut app, vec![]);
            TopBarNameViewer::assert_name(&next, after, before);
        }
    })
    .join()
    .unwrap();
}

#[cfg(windows)]
#[test]
fn top_bar_name_active_detached_and_main_resolve_own_surface() {
    let mut app = crate::app::setup_app_for_test();
    app.settings.top_bar_name_display = TopBarNameDisplay::FileNameInWindow;
    let window = app.build_window_context_for_test(1006, |_| {});
    app.begin_active_detached_session(1006, crate::app::DetachedSource::Image);
    for borderless in [false, true] {
        app.detached_viewer_borderless_fullscreen = borderless;
        assert_eq!(
            app.viewer_chrome_surface(),
            ViewerChromeSurface::MainEmbedded
        );
        assert!(!app.top_bar_name_shows_full_path(true));
        app.with_window_context_for_test(window, |owner| {
            assert_eq!(owner.top_bar_name_shows_full_path(false), borderless);
        });
    }
}

#[test]
fn top_bar_name_frame_partner_and_loading_keep_full_and_short() {
    let mut app = crate::app::setup_app_for_test();
    app.items = vec![
        GridItem::Image("C:/collection/first.png".into()),
        GridItem::ZipImage {
            zip_path: "D:/book.zip".into(),
            entry_name: "chapter/second.png".into(),
        },
    ];
    app.current_folder = None;
    app.settings.top_bar_name_display = TopBarNameDisplay::FileNameOnly;
    app.thumbnails = vec![ThumbnailState::Pending, ThumbnailState::Pending];
    app.image_metas = vec![None, None];
    app.fullscreen_idx = Some(0);
    let ctx = egui::Context::default();
    let frame = app.prepare_fullscreen_state(&ctx, 0, FsPageTurnDecision::normal());
    let first = frame.top_bar_page_info();
    assert_eq!(first.location_display, "C:/collection/first.png");
    assert_eq!(first.location_name, "first.png");
    let second = app.cached_top_bar_page_info(1, FsDisplayStage::Final);
    assert_eq!(second.location_display, "D:/book.zip > chapter/second.png");
    assert_eq!(second.location_name, "second.png");
    assert_eq!(app.location_display_for_loading(0), first.location_display);
}

#[cfg(windows)]
#[test]
fn top_bar_name_passive_bar_keeps_short_and_hover_full_with_dimensions() {
    let mut app = crate::app::setup_app_for_test();
    let ctx = egui::Context::default();
    crate::ui_fonts::configure_fonts(&ctx);
    ctx.global_style_mut(|style| style.interaction.tooltip_delay = 0.0);
    let texture = ctx.load_texture(
        "passive_name",
        egui::ColorImage::filled([8, 6], egui::Color32::WHITE),
        egui::TextureOptions::LINEAR,
    );
    let window = crate::app::DeferredDetachedImageWindowView {
        mirror_x: false,
        id: 1006,
        display: crate::gpu_lanczos::FullscreenPaintResource::direct(texture).into(),
        location_display: "image.png".into(),
        location_full_path: "C:/photos/image.png".into(),
        image_dims: Some((8, 6)),
        rotation: crate::rotation_db::Rotation::None,
        free_rotation: 0.0,
        image_rect_norm: egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
        image_content_bbox: None,
        image_underlay: crate::app::DetachedImageWindowUnderlay::Solid(egui::Color32::BLACK),
        frozen_continuous_pages: Vec::new(),
        margin_color: egui::Color32::BLACK,
        placement: crate::detached_window_geometry::PhysicalWindowPlacement {
            outer: crate::detached_window_geometry::PhysicalRect {
                left: 0,
                top: 0,
                right: 600,
                bottom: 300,
            },
            maximized: false,
        },
        apply_initial_placement: false,
        right_drag_guide: None,
        #[cfg(feature = "test-script")]
        test_script_window_identity: None,
    };
    for (mode_index, &mode) in TopBarNameDisplay::all().iter().enumerate() {
        app.settings.top_bar_name_display = mode;
        let mut lines = Vec::new();
        let mut hit = egui::Rect::NOTHING;
        for n in 0..7 {
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 300.0));
            let output = crate::test_ui::headless_paint_output(ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(rect),
                    time: Some((mode_index * 10 + n) as f64),
                    events: vec![egui::Event::PointerMoved(egui::pos2(40.0, 20.0))],
                    ..Default::default()
                },
                |ui| {
                    App::draw_detached_image_window_bar(ui, &ctx, rect, &window, false, &mut false);
                    hit = ctx
                        .read_response(ui.scope_id().with("detached_image_location"))
                        .map(|r| r.rect)
                        .unwrap_or(egui::Rect::NOTHING);
                },
            ));
            lines.clear();
            for shape in output.shapes {
                text_lines(&shape.shape, &mut lines);
            }
        }
        assert!(
            lines.iter().any(|s| s == "image.png  8×6"),
            "{mode:?}: {lines:?}"
        );
        assert!(
            lines.iter().any(|s| s == "C:/photos/image.png  8×6"),
            "{mode:?}: {lines:?}"
        );
        assert!(hit.right() < 600.0 - BAR_BUTTON_SIZE);
    }
}
