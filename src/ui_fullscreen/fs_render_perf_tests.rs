//! §1.968: render boundaries follow execution order, including omitted stages and re-preparation.
//! App cases enable process-global perf logging: run with nextest (one test per process).
use super::*;
use std::time::{Duration, Instant};

const STILL_PREPARATION: [FsRenderPerfStage; 9] = [
    FsRenderPerfStage::FrameStart,
    FsRenderPerfStage::NativeVideoBackdrop,
    FsRenderPerfStage::StatePrecompute,
    FsRenderPerfStage::ViewportPreparation,
    FsRenderPerfStage::HarvestPageDims,
    FsRenderPerfStage::ReconcileFullscreenPageSlice,
    FsRenderPerfStage::FsPageTurnDecisionForFrame,
    FsRenderPerfStage::PageTurnTargetLoadAndPrefetchWindow,
    FsRenderPerfStage::PollPrefetch,
];

fn assert_partition(breakdown: &FsRenderPerfBreakdown) {
    assert!(breakdown.unaccounted_ms.abs() < 1e-9);
    assert!((breakdown.stage_ms.iter().sum::<f64>() - breakdown.total_ms).abs() < 1e-9);
    assert_eq!(breakdown.unaccounted_cycles, 0);
    assert_eq!(
        breakdown.stage_cycles.iter().sum::<u64>(),
        breakdown.total_cycles
    );
}

#[test]
fn fs_render_perf_1968_still_order_partitions_frame() {
    let start = Instant::now();
    let mut recorder = FsRenderPerfRecorder::new(start, 100);
    // Keep the preparation order explicit so changing ALL alone cannot make this test pass.
    let stages = STILL_PREPARATION.into_iter().chain(
        FsRenderPerfStage::ALL[FsRenderPerfStage::ViewportRender as usize..]
            .iter()
            .copied(),
    );
    for (index, stage) in stages.enumerate() {
        recorder.mark_at(
            stage,
            start + Duration::from_millis(index as u64 + 1),
            110 + index as u64 * 10,
        );
    }
    let breakdown = recorder.finish_at(start + Duration::from_millis(56), 660);
    assert!(breakdown.stage_ms.iter().all(|ms| (*ms - 1.0).abs() < 1e-9));
    assert!(breakdown.stage_cycles.iter().all(|cycles| *cycles == 10));
    assert_partition(&breakdown);
}

#[test]
fn fs_render_perf_1968_video_skips_viewport_preparation_and_finishes_early() {
    let start = Instant::now();
    let mut recorder = FsRenderPerfRecorder::new(start, 100);
    let stages = [FsRenderPerfStage::FrameStart]
        .into_iter()
        .chain(STILL_PREPARATION[4..].iter().copied());
    for (index, stage) in stages.enumerate() {
        recorder.mark_at(
            stage,
            start + Duration::from_millis(index as u64 + 1),
            110 + index as u64 * 10,
        );
    }
    // The native backdrop's work after PollPrefetch ends at the return. It belongs to
    // the next active interval (ViewportRender), never to one of the omitted stages.
    let breakdown = recorder.finish_at(start + Duration::from_millis(8), 180);
    for stage in &STILL_PREPARATION[1..4] {
        assert_eq!(breakdown.stage_ms[*stage as usize], 0.0);
        assert_eq!(breakdown.stage_cycles[*stage as usize], 0);
    }
    assert_eq!(
        breakdown.stage_ms[FsRenderPerfStage::ViewportRender as usize],
        2.0
    );
    assert_eq!(
        breakdown.stage_cycles[FsRenderPerfStage::ViewportRender as usize],
        20
    );
    for stage in &FsRenderPerfStage::ALL[FsRenderPerfStage::FsViewportBreakdownEmit as usize..] {
        assert_eq!(breakdown.stage_ms[*stage as usize], 0.0);
        assert_eq!(breakdown.stage_cycles[*stage as usize], 0);
    }
    assert_partition(&breakdown);
}

#[test]
fn fs_render_perf_1968_navigation_can_skip_stages_and_partitions_interval() {
    let start = Instant::now();
    let mut recorder = FsRenderPerfRecorder::new(start, 100);
    recorder.mark_at(
        FsRenderPerfStage::FrameStart,
        start + Duration::from_millis(1),
        110,
    );
    recorder.mark_navigation_at(
        FsNavigationPerfRecorder::default(),
        start + Duration::from_millis(4),
        140,
    );
    let breakdown = recorder.finish_at(start + Duration::from_millis(6), 160);
    for stage in &FsRenderPerfStage::ALL[1..FsRenderPerfStage::FsNavigationClose as usize] {
        assert_eq!(breakdown.stage_ms[*stage as usize], 0.0);
        assert_eq!(breakdown.stage_cycles[*stage as usize], 0);
    }
    assert_eq!(
        breakdown.stage_ms[FsRenderPerfStage::FsNavigationRemainder as usize],
        3.0
    );
    assert_eq!(
        breakdown.stage_ms[FsRenderPerfStage::FsBoundaryHint as usize],
        2.0
    );
    assert_partition(&breakdown);
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "repeated or out of order")]
fn fs_render_perf_1968_duplicate_stage_panics() {
    let start = Instant::now();
    let mut recorder = FsRenderPerfRecorder::new(start, 0);
    recorder.mark_at(FsRenderPerfStage::FrameStart, start, 0);
    recorder.mark_at(FsRenderPerfStage::FrameStart, start, 0);
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "repeated or out of order")]
fn fs_render_perf_1968_reverse_stage_panics() {
    let start = Instant::now();
    let mut recorder = FsRenderPerfRecorder::new(start, 0);
    recorder.mark_at(FsRenderPerfStage::HarvestPageDims, start, 0);
    recorder.mark_at(FsRenderPerfStage::ViewportPreparation, start, 0);
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "repeated or out of order")]
fn fs_render_perf_1968_duplicate_navigation_panics() {
    let start = Instant::now();
    let mut recorder = FsRenderPerfRecorder::new(start, 0);
    recorder.mark_navigation_at(FsNavigationPerfRecorder::default(), start, 0);
    recorder.mark_navigation_at(FsNavigationPerfRecorder::default(), start, 0);
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "repeated or out of order")]
fn fs_render_perf_1968_reverse_navigation_panics() {
    let start = Instant::now();
    let mut recorder = FsRenderPerfRecorder::new(start, 0);
    recorder.mark_at(FsRenderPerfStage::FsBoundaryHint, start, 0);
    recorder.mark_navigation_at(FsNavigationPerfRecorder::default(), start, 0);
}

#[cfg(windows)]
fn still_app(ctx: &egui::Context) -> crate::app::AppTestEnvForTest {
    crate::key_input::install_operation_input_plugin(ctx);
    page_turn::install(ctx);
    install_fs_navigator_input_tracking(ctx);
    let mut app = page_turn_submission_tests::ready_app(ctx, SpreadMode::Single);
    app.settings.page_turn_animation_enabled = false;
    app.settings.prefetch_back = 0;
    app.settings.prefetch_forward = 0;
    app.settings.ai_upscale_prefetch_back = 0;
    app.settings.ai_upscale_prefetch_forward = 0;
    app.settings.video_in_window_mode = true;
    app.viewer_presentation = ViewerPresentation::MainWindow;
    app.native_video_in_window_active = true;
    let root = app.tmp.path().to_path_buf();
    app.items = (0..4)
        .map(|idx| {
            let path = root.join(format!("page-{idx}.png"));
            image::RgbaImage::from_pixel(80, 120, image::Rgba([40 + idx * 40, 100, 160, 255]))
                .save(&path)
                .unwrap();
            GridItem::Image(path)
        })
        .collect();
    app.current_folder = Some(root);
    app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending; 4];
    app.page_identity_index = Arc::new(
        crate::app::file_type_resume::PreparedPageIdentityIndex::prepare(
            &app.items,
            None,
            app.settings.file_type_visibility.clone(),
        ),
    );
    for idx in 0..4 {
        app.rotation_cache
            .insert(idx, crate::rotation_db::Rotation::None);
    }
    // The App fixture owns an isolated data_dir before the process-global logger starts.
    crate::perf::init(true, None);
    assert!(crate::perf::is_enabled());
    app
}

#[cfg(windows)]
fn render_still(app: &mut App, ctx: &egui::Context, key: Option<egui::Key>) -> egui::FullOutput {
    // Match the production frame boundary, including paced edit uploads after a rebase.
    // The immediate viewport's layout passes below still share this one frame counter.
    app.frame_counter += 1;
    let events = key
        .into_iter()
        .flat_map(|key| {
            [true, false].map(move |pressed| egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            })
        })
        .collect();
    crate::test_ui::headless_paint_output(ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(960.0, 720.0),
            )),
            events,
            ..Default::default()
        },
        |ui| app.render_fullscreen_viewport(ui),
    ))
}

#[cfg(windows)]
fn assert_still_painted(app: &App, output: &egui::FullOutput, idx: usize) {
    let page = app
        .fullscreen_page_layout
        .single_page()
        .expect("the still renderer must publish the drawn single-page layout");
    assert_eq!(page.page_idx(), idx);
    assert!(page.transform.paint_rect.is_positive());

    // ready_app seeds fs_cache with LINEAR textures, while the ordinary edit/final
    // pipeline requires DISPLAY_IMAGE_TEXTURE_OPTIONS (including mipmaps) to share
    // that allocation. It can therefore upload another texture on the very first
    // frame. Inspect the final material actually selected by this unedited fixture,
    // rather than assuming the raw fs_cache texture ID is the painted one.
    let texture = app
        .current_final_composite_texture(idx)
        .expect("the unedited still must have its selected final composite")
        .id();
    fn uses_texture(shape: &egui::Shape, texture: egui::TextureId) -> bool {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().any(|shape| uses_texture(shape, texture)),
            _ => shape.texture_id() == texture,
        }
    }
    assert!(
        output.shapes.iter().any(|shape| {
            uses_texture(&shape.shape, texture)
                && shape.clip_rect.intersects(page.transform.paint_rect)
                && shape.shape.visual_bounding_rect().is_positive()
        }),
        "the output must paint page {idx}'s selected final texture {texture:?}"
    );
}

#[cfg(windows)]
#[test]
fn fs_render_perf_1968_app_still_frame_and_overview_rebase() {
    let ctx = egui::Context::default();
    ctx.options_mut(|options| options.max_passes = 1.try_into().unwrap());
    let mut app = still_app(&ctx);
    assert!(app.fullscreen_embedded_still_active());
    let output = render_still(&mut app, &ctx, None);
    assert_still_painted(&app, &output, 0);
    render_still(&mut app, &ctx, Some(egui::Key::O));
    assert!(app.page_overview.session().is_some());
    render_still(&mut app, &ctx, Some(egui::Key::End));
    assert_eq!(app.page_overview_view().unwrap().cursor, 3);
    // This starts in overview_shell, then Enter lands a different page and returns
    // Rebased from handle_fs_key_input: prepare_paged_viewer_frame runs twice here.
    render_still(&mut app, &ctx, Some(egui::Key::Enter));
    assert!(app.page_overview.session().is_none());
    assert_eq!(app.fullscreen_idx, Some(3));
    let output = render_still(&mut app, &ctx, None);
    assert_still_painted(&app, &output, 3);
}

#[cfg(windows)]
#[test]
fn fs_render_perf_1968_app_immediate_viewport_multiple_passes() {
    // The immediate renderer is thread-local. Do not leave it installed on a test thread
    // later reused by libtest; nextest also isolates the process-global perf switch.
    std::thread::spawn(|| {
        let ctx = egui::Context::default();
        ctx.options_mut(|options| options.max_passes = 2.try_into().unwrap());
        let mut app = still_app(&ctx);
        app.viewer_presentation = ViewerPresentation::Fullscreen;
        app.native_video_in_window_active = false;
        ctx.set_embed_viewports(false);
        let passes = std::rc::Rc::new(std::cell::Cell::new(0));
        let counted = passes.clone();
        let child_output = std::rc::Rc::new(std::cell::RefCell::new(None));
        let captured = child_output.clone();
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
            let mut input = egui::RawInput {
                viewport_id: viewport.ids.this,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(960.0, 720.0),
                )),
                ..Default::default()
            };
            input
                .viewports
                .insert(viewport.ids.this, egui::ViewportInfo::default());
            let mut child_passes = 0;
            let output = ctx.run_ui(input, |ui| {
                child_passes += 1;
                counted.set(counted.get() + 1);
                (viewport.viewport_ui_cb)(ui);
                if child_passes == 1 {
                    ui.ctx()
                        .request_discard("§1.968: exercise a second fullscreen layout pass");
                }
            });
            // The child's accepted second-pass output owns the image shapes. The
            // outer ROOT output returned by render_still does not contain them.
            *captured.borrow_mut() = Some(crate::test_ui::headless_paint_output(output));
            assert_eq!(child_passes, 2);
        });
        render_still(&mut app, &ctx, None);
        assert!(
            passes.get() >= 2,
            "the real child viewport must be drawn twice"
        );
        assert_eq!(app.fullscreen_idx, Some(0));
        assert_still_painted(
            &app,
            child_output
                .borrow()
                .as_ref()
                .expect("child viewport output"),
            0,
        );
    })
    .join()
    .unwrap();
}
