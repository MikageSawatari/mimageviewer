//! Shared lazy GPU setup for lib and integration UI tests.
//!
//! Keep kittest's CPU-adapter preference and independent per-Harness renderer,
//! but on Windows request only the backends that the product requests.

#[path = "scroll_layout.rs"]
#[allow(dead_code)] // Each integration test uses only the helpers it needs.
pub(crate) mod scroll_layout;

#[cfg(windows)]
#[path = "../../src/wgpu_backend_policy.rs"]
#[allow(dead_code)] // Product argument parsing and candidate ordering are not used by the harness.
mod backend_policy;

pub(crate) fn wgpu_setup() -> egui_wgpu::WgpuSetup {
    #[cfg(windows)]
    {
        let request = std::env::var("MIV_TEST_GPU_BACKEND")
            .ok()
            .map(|value| {
                backend_policy::GpuBackendRequest::parse_value(&value)
                    .expect("MIV_TEST_GPU_BACKEND must be auto, dx12 or vulkan")
            })
            .unwrap_or_default();
        wgpu_setup_for_request(request)
    }
    #[cfg(not(windows))]
    egui_kittest::wgpu::default_wgpu_setup()
}

#[cfg(windows)]
fn wgpu_setup_for_request(request: backend_policy::GpuBackendRequest) -> egui_wgpu::WgpuSetup {
    #[allow(unused_mut)]
    let mut setup = egui_kittest::wgpu::default_wgpu_setup();
    if let egui_wgpu::WgpuSetup::CreateNew(create_new) = &mut setup {
        // Match the product's explicit override, including when WGPU_BACKEND
        // asks for GL. Enumeration initializes even unselected backends.
        create_new.instance_descriptor.backends = request.backends();
        create_new
            .instance_descriptor
            .backend_options
            .dx12
            .shader_compiler = wgpu::Dx12Compiler::Fxc;
    }
    setup
}

pub(crate) fn builder<State>() -> egui_kittest::HarnessBuilder<State> {
    // 0.33 captured UI paint only. 0.37 adds a synthetic cursor by default;
    // keep it out of baseline comparisons without changing pointer delivery.
    egui_kittest::HarnessBuilder::default()
        .with_render_cursor(false)
        .renderer(egui_kittest::LazyRenderer::new(|| {
            crate::test_gpu_group::assert_gpu_test_group();
            egui_kittest::wgpu::WgpuTestRenderer::from_setup(wgpu_setup())
        }))
}

/// The argument is the logical area actually checked by the 0736fb97f fixture,
/// which need not equal its original kittest::with_size argument. In legacy
/// callback-zoom fixtures that checked area was original_size / scale; setup-
/// zoom fixtures and fixtures supplying each RawInput could instead retain it.
/// Each caller preserves its old checked area and passes that area here and to
/// with_size. The physical extent is checked_logical_area * effective DPI.
/// #8892 rescales an initial queued user-zoom input, so static DPI fixtures
/// supply native DPI from the first input and leave user zoom at 1.
/// This checks the current pass, not an immutable lifetime size. Shared
/// builders check their initial callback and return value; callers that later
/// resize or zoom check the newly requested geometry at that input stage.
#[allow(dead_code)]
pub(crate) fn assert_logical_viewport(
    ctx: &egui::Context,
    logical_size: egui::Vec2,
    native_pixels_per_point: f32,
) {
    assert_zoomed_logical_viewport(ctx, logical_size, native_pixels_per_point, 1.0);
}

/// Call after the backend's canonical logical input has been consumed. A user
/// zoom transition separately rescales the preceding InputState rect;
/// zoom tests check that transition before checking the next canonical input.
#[allow(dead_code)]
pub(crate) fn assert_zoomed_logical_viewport(
    ctx: &egui::Context,
    logical_size: egui::Vec2,
    native_pixels_per_point: f32,
    zoom: f32,
) {
    assert_eq!(ctx.zoom_factor(), zoom);
    assert_eq!(ctx.native_pixels_per_point(), Some(native_pixels_per_point));
    let pixels_per_point = native_pixels_per_point * zoom;
    assert_eq!(ctx.pixels_per_point(), pixels_per_point);
    let rect = ctx.content_rect();
    assert_eq!(rect.min, egui::Pos2::ZERO);
    let physical_size = logical_size * pixels_per_point;
    // Pristine egui 0.37 context.rs:3406-3407 and 0.38:3442-3443 both
    // return InputState::content_rect().round_ui(). emath 0.37/0.38
    // gui_rounding.rs:18,58-59,158-162 round each endpoint to q=1/32pt.
    // The zero min is exact, so each size component differs by at most q/2.
    // Four f32 arithmetic operations add only the numerical bound below.
    // This is GUI quantization, not physical-pixel snapping. Vec2 Debug prints
    // one decimal (vec2.rs:497-502); 728.7 in a log is not a 0.1pt quantum.
    for (actual, requested) in [
        (rect.width(), logical_size.x),
        (rect.height(), logical_size.y),
    ] {
        let arithmetic = 4.0 * f32::EPSILON * requested.abs().max(1.0);
        let budget = egui::emath::GUI_ROUNDING * 0.5 + arithmetic;
        assert!(
            (actual - requested).abs() <= budget,
            "logical viewport changed: actual={rect:?}, requested={logical_size:?}, physical={physical_size:?}, point budget={budget}"
        );
    }
}

/// Fixed-size Context-root fixtures own their panel margins. Draw in the full
/// viewport without allocating into kittest's additional 8pt wrapper: doing so
/// would also expand its painted background. Not for fit-to-contents fixtures.
pub(crate) fn full_viewport_ui<R>(
    ui: &mut egui::Ui,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let viewport = ui.ctx().content_rect();
    let mut root = ui.new_child(egui::UiBuilder::new().max_rect(viewport));
    root.set_clip_rect(viewport);
    add_contents(&mut root)
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn logical_viewport_keeps_native_scale_from_first_pass() {
        // Include fractional points to exercise content_rect's 1/32pt quantum,
        // independently of whether a monitor scale is fractional.
        for logical in [
            egui::vec2(1093.0, 614.0),
            egui::vec2(1093.0, 614.0) / 1.4,
            egui::vec2(1093.0, 614.0) / 1.25,
        ] {
            for scale in [1.0_f32, 1.4, 2.0] {
                let passes = std::cell::Cell::new(0);
                let mut harness = super::builder()
                    .with_size(logical)
                    .with_pixels_per_point(scale)
                    .build_ui(|ui| {
                        super::assert_logical_viewport(ui.ctx(), logical, scale);
                        passes.set(passes.get() + 1);
                    });
                harness.run_steps(3);
                super::assert_logical_viewport(&harness.ctx, logical, scale);
                assert!(
                    passes.get() >= 4,
                    "initial and subsequent inputs must agree"
                );
            }
        }
    }

    #[test]
    fn user_zoom_updates_the_next_logical_input_at_fixed_physical_size() {
        use egui::emath::GuiRounding as _;
        let logical = egui::vec2(1093.0, 614.0);
        let native = 1.25;
        let physical = logical * native;
        let mut harness = super::builder()
            .with_size(logical)
            .with_pixels_per_point(native)
            .build_ui(|ui| {
                assert_eq!(ui.ctx().native_pixels_per_point(), Some(native));
                assert_eq!(ui.ctx().pixels_per_point(), native * ui.ctx().zoom_factor());
            });
        super::assert_logical_viewport(&harness.ctx, logical, native);
        for zoom in [1.3, 2.0, 1.0] {
            let previous = harness.ctx.input(|input| input.content_rect());
            let ratio = harness.ctx.zoom_factor() / zoom;
            let next_logical = physical / (native * zoom);
            harness.ctx.set_zoom_factor(zoom);
            harness.run_steps(1);
            // Both versions rescale the preceding InputState rect on a change
            // after the first pass, then content_rect() GUI-rounds the result.
            // Check that distinct transition, rather than widening the canonical
            // input's q/2 budget to absorb a previous-pass rounding residue.
            let expected_transition = egui::Rect::from_min_max(
                (previous.min.to_vec2() * ratio).to_pos2(),
                (previous.max.to_vec2() * ratio).to_pos2(),
            )
            .round_ui();
            assert_eq!(harness.ctx.content_rect(), expected_transition);
            // The transition overrides its incoming screen_rect. Supply the
            // backend's canonical rectangle only after that one-shot change.
            harness.set_size(next_logical);
            harness.run_steps(1);
            super::assert_zoomed_logical_viewport(&harness.ctx, next_logical, native, zoom);
        }
    }

    #[test]
    fn user_zoom_transition_does_not_consume_the_later_explicit_resize() {
        let size = egui::vec2(900.0, 900.0);
        let native = 1.25;
        let zoom = 1.3;
        let mut harness = super::builder()
            .with_size(size)
            .with_pixels_per_point(native)
            .build_ui(|_| {});
        super::assert_logical_viewport(&harness.ctx, size, native);

        harness.ctx.set_zoom_factor(zoom);
        harness.run_steps(1);
        super::assert_zoomed_logical_viewport(&harness.ctx, size / zoom, native, zoom);
        // This is a separate backend input, not a size queued into the zoom
        // pass that egui replaces with the scaled preceding InputState rect.
        harness.set_size(size);
        harness.run_steps(1);
        super::assert_zoomed_logical_viewport(&harness.ctx, size, native, zoom);
        harness.run_steps(1);
        super::assert_zoomed_logical_viewport(&harness.ctx, size, native, zoom);
    }

    #[test]
    fn context_root_fixture_panel_matches_raw_root_without_wrapper_margin() {
        use egui_kittest::TestRenderer as _;
        use std::cell::Cell;
        use std::rc::Rc;

        // Both legacy helper forms: a panel spanning the viewport, and a
        // transparent root containing its own explicit 8pt frame margin.
        for inset_frame in [false, true] {
            let size = egui::vec2(160.0, 96.0);
            let pointer = egui::pos2(if inset_frame { 9.0 } else { 1.0 }, 10.0);
            let draw = |ui: &mut egui::Ui| {
                let response = ui.allocate_response(egui::vec2(60.0, 24.0), egui::Sense::click());
                ui.painter()
                    .rect_filled(response.rect, 0.0, egui::Color32::RED);
                (
                    response.rect,
                    response.interact_rect,
                    response.contains_pointer(),
                )
            };
            let fixture = |ui: &mut egui::Ui| {
                if inset_frame {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(ui, |ui| {
                            egui::Frame::central_panel(ui.style())
                                .outer_margin(8.0)
                                .inner_margin(0.0)
                                .show(ui, draw)
                                .inner
                        })
                        .inner
                } else {
                    egui::Panel::top("viewport_fixture")
                        .frame(egui::Frame::NONE)
                        .show(ui, draw)
                        .inner
                }
            };
            let actual = Rc::new(Cell::new((egui::Rect::NOTHING, egui::Rect::NOTHING, false)));
            let captured = actual.clone();
            let mut harness = super::builder().with_size(size).build_ui(|ui| {
                captured.set(super::full_viewport_ui(ui, fixture));
            });
            harness.run();
            harness.hover_at(pointer);
            harness.run_steps(3);
            let image = harness.render().expect("fixture GPU render");

            let ctx = egui::Context::default();
            crate::test_gpu_group::assert_gpu_test_group();
            let mut renderer =
                egui_kittest::wgpu::WgpuTestRenderer::from_setup(super::wgpu_setup());
            let mut expected = (egui::Rect::NOTHING, egui::Rect::NOTHING, false);
            let mut expected_image = None;
            for frame in 0..5 {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                        time: Some(frame as f64 / 60.0),
                        events: vec![egui::Event::PointerMoved(pointer)],
                        ..Default::default()
                    },
                    |ui| expected = fixture(ui),
                );
                renderer.handle_delta(&mut output.textures_delta);
                expected_image = Some(renderer.render(&ctx, &output).expect("raw root GPU render"));
            }
            assert_eq!(actual.get(), expected, "rect, clip and pointer ownership");
            assert!(expected.2, "pointer reaches the actual fixture");
            assert!(
                image == expected_image.unwrap(),
                "all RGBA pixels, including transparent edges and cursor-free capture"
            );
            assert_eq!(image.get_pixel(0, 95).0, [0, 0, 0, 0]);
        }
    }

    #[test]
    fn requests_product_backends_without_initializing_gpu() {
        use super::backend_policy::GpuBackendRequest;
        for request in [
            GpuBackendRequest::Auto,
            GpuBackendRequest::Dx12,
            GpuBackendRequest::Vulkan,
        ] {
            let egui_wgpu::WgpuSetup::CreateNew(setup) = super::wgpu_setup_for_request(request)
            else {
                panic!("UI tests must create independent renderers");
            };
            assert_eq!(setup.instance_descriptor.backends, request.backends());
            assert!(
                !setup
                    .instance_descriptor
                    .backends
                    .contains(wgpu::Backends::GL)
            );
            assert!(matches!(
                setup
                    .instance_descriptor
                    .backend_options
                    .dx12
                    .shader_compiler,
                wgpu::Dx12Compiler::Fxc
            ));
            assert!(
                setup.native_adapter_selector.is_some(),
                "retain kittest CPU preference"
            );
            assert!(
                setup.native_adapter_candidates.is_none(),
                "do not override kittest selector"
            );
        }
    }

    #[test]
    fn render_state_enumerates_only_product_backends() {
        crate::test_gpu_group::assert_gpu_test_group();
        let state = egui_kittest::wgpu::create_render_state(
            super::wgpu_setup(),
            egui_wgpu::RendererOptions::PREDICTABLE,
        );
        eprintln!("UI test adapter: {:?}", state.adapter.get_info());
        assert!(!state.available_adapters.is_empty());
        for adapter in &state.available_adapters {
            assert!(matches!(
                adapter.get_info().backend,
                wgpu::Backend::Dx12 | wgpu::Backend::Vulkan
            ));
        }
    }
}
