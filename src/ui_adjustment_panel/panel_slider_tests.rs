//! Discover numeric inputs from the real renderers, then type into every one.
//! No image workers, GPU renderer, native windows, or persistent profile are used.
use super::*;
use crate::ui_helpers::panel_slider::{
    PanelSliderRecord, begin_panel_slider_recording, take_panel_slider_records,
};
use egui_kittest::kittest::Queryable;
use std::collections::HashSet;

struct NumericPanelState<S> {
    data: S,
    show_preceding_row: bool,
    records: Vec<PanelSliderRecord>,
}

#[derive(Default)]
struct NumericCoverage {
    observed: HashSet<(&'static str, u32)>,
    tested: HashSet<(&'static str, u32)>,
}

impl NumericCoverage {
    fn extend(&mut self, other: Self) {
        self.observed.extend(other.observed);
        self.tested.extend(other.tested);
    }

    fn assert_complete(self) {
        assert!(
            !self.tested.is_empty(),
            "the real renderers must register numeric inputs"
        );
        let untested: Vec<_> = self.observed.difference(&self.tested).collect();
        assert!(
            untested.is_empty(),
            "numeric inputs only appeared disabled; add an enabled production state: {untested:?}"
        );
    }

    fn assert_source_callsites(&self, path: &str, source: &str) {
        let missing = self.missing_source_callsites(path, source);
        assert!(
            missing.is_empty(),
            "production numeric callsites need an enabled rendered input case:\n{}",
            missing.join("\n")
        );
    }

    fn missing_source_callsites(&self, path: &str, source: &str) -> Vec<String> {
        let observed: HashSet<_> = self
            .tested
            .iter()
            .filter(|(file, _)| file.replace('\\', "/").ends_with(path))
            .map(|(_, line)| *line)
            .collect();
        let mut macro_depth = 0i32;
        let mut missing = Vec::new();
        let mut mono_constructor_count = 0usize;
        let mut current_function = "";
        for (index, line) in source.lines().enumerate() {
            if line.contains("fn ") {
                current_function = line;
            }
            // A constructor in a macro definition is recorded at its invocation.
            // Skip only the definition; each invocation below must be exercised.
            if macro_depth > 0 || line.trim_start().starts_with("macro_rules!") {
                macro_depth += line.matches('{').count() as i32;
                macro_depth -= line.matches('}').count() as i32;
                continue;
            }
            let constructor = line.contains("PanelSlider::new(");
            if constructor
                && path == "src/ui_helpers.rs"
                && current_function.contains("fn mono_tolerance_slider(")
            {
                // This helper is #[track_caller], so its component is recorded
                // at each actual Mono/Manga caller instead of this constructor.
                mono_constructor_count += 1;
                continue;
            }
            let tracked_mono_caller = line.contains("crate::ui_helpers::mono_tolerance_slider(");
            let tracked_macro_caller = ["slider_with_reset!", "slider_log_with_reset!"]
                .iter()
                .any(|name| line.contains(name));
            if (constructor || tracked_mono_caller || tracked_macro_caller)
                && !observed.contains(&((index + 1) as u32))
            {
                missing.push(format!("{path}:{}: {}", index + 1, line.trim()));
            }
        }
        if path == "src/ui_helpers.rs" {
            assert_eq!(
                mono_constructor_count, 1,
                "the tracked Mono helper owns one constructor"
            );
        }
        missing
    }
}

#[test]
fn panel_slider_source_coverage_rejects_unrendered_reset_macro_invocations() {
    const PATH: &str = "src/ui_adjustment_panel.rs";
    let source = "macro_rules! slider_with_reset {\n    () => { PanelSlider::new(value, range) };\n}\nslider_with_reset!(ui, value);\nslider_log_with_reset!(ui, value);\n";
    let mut coverage = NumericCoverage::default();
    assert_eq!(coverage.missing_source_callsites(PATH, source).len(), 2);
    coverage.tested.insert((PATH, 4));
    let missing = coverage.missing_source_callsites(PATH, source);
    assert_eq!(missing.len(), 1);
    assert!(missing[0].contains("slider_log_with_reset!"));
    coverage.tested.insert((PATH, 5));
    assert!(coverage.missing_source_callsites(PATH, source).is_empty());
}

fn same_numeric_editor(record: &PanelSliderRecord, rect: egui::Rect) -> bool {
    record.rect.expand(1.0).contains(rect.center())
        && rect.left() >= record.rail_rect.right() - 1.0
        && rect.bottom() > record.rail_rect.top()
        && rect.top() < record.rail_rect.bottom()
}

fn exercise_numeric_inputs<S: Clone + 'static>(
    case: &str,
    data: S,
    draw: impl Fn(&mut egui::Ui, &mut S) + 'static,
) -> NumericCoverage {
    exercise_numeric_inputs_with_subeditors(case, data, draw, &[])
}

fn exercise_numeric_inputs_with_subeditors<S: Clone + 'static>(
    case: &str,
    data: S,
    draw: impl Fn(&mut egui::Ui, &mut S) + 'static,
    headers: &[&str],
) -> NumericCoverage {
    let initial_data = data.clone();
    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1000.0, 6000.0))
        .build_ui_state(
            move |ui, state: &mut NumericPanelState<S>| {
                begin_panel_slider_recording();
                ui.set_max_width(580.0);
                // A real widget is inserted/removed, changing both layout and
                // automatic widget numbering ahead of the production renderer.
                if state.show_preceding_row {
                    ui.label("Numeric input preceding status row");
                }
                draw(ui, &mut state.data);
                state.records = take_panel_slider_records();
            },
            NumericPanelState {
                data,
                show_preceding_row: false,
                records: Vec::new(),
            },
        );
    harness.run_steps(3);
    crate::local_adjust_effect_ui::slider_test_fixtures::open_subeditors(&mut harness, headers);
    let mut tested = HashSet::new();
    let mut coverage = NumericCoverage::default();
    loop {
        let mut frame_ids = HashSet::new();
        for record in &harness.state().records {
            assert!(
                frame_ids.insert(record.id),
                "{case}: duplicate numeric component ID {:?} at {}:{} ({})",
                record.id,
                record.source_file,
                record.source_line,
                record.label
            );
        }
        coverage.observed.extend(
            harness
                .state()
                .records
                .iter()
                .map(|record| (record.source_file, record.source_line)),
        );
        let record = harness
            .state()
            .records
            .iter()
            .find(|record| record.enabled && !tested.contains(&record.id))
            .cloned();
        let Some(record) = record else {
            break;
        };
        assert!(tested.insert(record.id));
        coverage
            .tested
            .insert((record.source_file, record.source_line));
        let detail = format!(
            "{case}: {} ({}:{}, {:?}, {:?})",
            record.label, record.source_file, record.source_line, record.id, record.range
        );
        assert!(
            record
                .sample_input
                .chars()
                .filter(char::is_ascii_digit)
                .count()
                >= 3,
            "{detail}: regression input needs at least three digits: {:?}",
            record.sample_input
        );
        {
            let numeric_nodes: Vec<_> = harness
                .get_all_by_role(egui::accesskit::Role::SpinButton)
                .into_iter()
                .filter(|node| same_numeric_editor(&record, node.rect()))
                .collect();
            assert_eq!(
                numeric_nodes.len(),
                1,
                "{detail}: each registered slider must identify exactly one real numeric editor"
            );
            let numeric_node = &numeric_nodes[0];
            numeric_node.click();
        }
        harness.run_steps(2);
        assert!(
            harness
                .get_all_by_role(egui::accesskit::Role::SpinButton)
                .any(|node| same_numeric_editor(&record, node.rect()) && node.is_focused()),
            "{detail}: clicking the number must enter the real numeric editor"
        );
        let numeric_id = harness
            .ctx
            .memory(|memory| memory.focused())
            .expect("focused numeric editor");
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness.run_steps(1);
        for (index, character) in record.sample_input.chars().enumerate() {
            let preceding_row = harness.state().show_preceding_row;
            harness.state_mut().show_preceding_row = !preceding_row;
            harness.event(egui::Event::Text(character.to_string()));
            harness.run_steps(1);
            assert_eq!(
                harness.ctx.memory(|memory| memory.focused()),
                Some(numeric_id),
                "{detail}: numeric focus lost after character {index} ({character:?})"
            );
            let current = harness
                .state()
                .records
                .iter()
                .find(|current| current.id == record.id)
                .unwrap_or_else(|| {
                    panic!("{detail}: slider identity changed during numeric input")
                });
            assert!(
                current.enabled,
                "{detail}: input unexpectedly disabled its own editor"
            );
            // A second unchanged pass checks end-pass ownership and catches a
            // value-rounding mismatch that invalidates DragValue's edit text.
            harness.run_steps(1);
            assert_eq!(
                harness.ctx.memory(|memory| memory.focused()),
                Some(numeric_id),
                "{detail}: focus did not survive the following pass"
            );
        }
        let current = harness
            .state()
            .records
            .iter()
            .find(|current| current.id == record.id)
            .expect("the edited slider remains rendered");
        let tolerance = 1e-5 * record.sample_value.abs().max(1.0);
        assert!(
            (current.value - record.sample_value).abs() <= tolerance,
            "{detail}: typing {:?} must immediately store {}, actual {}",
            record.sample_input,
            record.sample_value,
            current.value
        );
        // Sibling bounds and other owning-model invariants may legitimately
        // couple numeric controls. Give the next editor the original case while
        // preserving this editor's full sequence of individual character frames.
        harness.state_mut().data = initial_data.clone();
        harness.run_steps(2);
    }
    coverage
}

struct AdjustmentFixture {
    params: AdjustParams,
    tab: crate::settings::AdjustmentSettingsTab,
    colorize_slots: crate::colorize::ColorizePresetSlots,
    creative_luts: Vec<crate::creative_lut::CreativeLutEntry>,
    creative_lut_library: crate::creative_lut::CreativeLutLibrary,
    downscale_smoothing_percent: u32,
    cvd_sim_enabled: bool,
    cvd_sim_kind: crate::cvd_sim::CvdSimKind,
    cvd_sim_severity_percent: u8,
}

impl Clone for AdjustmentFixture {
    fn clone(&self) -> Self {
        Self {
            params: self.params.clone(),
            tab: self.tab,
            colorize_slots: self.colorize_slots.clone(),
            creative_luts: self.creative_luts.clone(),
            creative_lut_library: crate::creative_lut::CreativeLutLibrary::from_builtin_for_test(
                crate::creative_lut::BuiltinCreativeLut::ALL[0],
            ),
            downscale_smoothing_percent: self.downscale_smoothing_percent,
            cvd_sim_enabled: self.cvd_sim_enabled,
            cvd_sim_kind: self.cvd_sim_kind,
            cvd_sim_severity_percent: self.cvd_sim_severity_percent,
        }
    }
}

impl AdjustmentFixture {
    fn new(tab: crate::settings::AdjustmentSettingsTab) -> Self {
        Self {
            params: AdjustParams::default(),
            tab,
            colorize_slots: Default::default(),
            creative_luts: Vec::new(),
            creative_lut_library: Default::default(),
            downscale_smoothing_percent: 0,
            cvd_sim_enabled: true,
            cvd_sim_kind: crate::cvd_sim::CvdSimKind::Protan,
            cvd_sim_severity_percent: 100,
        }
    }

    fn draw(ui: &mut egui::Ui, fixture: &mut Self) {
        draw_sliders(
            &crate::keymap::Keymap::default(),
            ui,
            &mut fixture.params,
            false,
            &mut fixture.tab,
            &mut fixture.colorize_slots,
            &fixture.creative_luts,
            &fixture.creative_lut_library,
            &mut fixture.downscale_smoothing_percent,
            &mut fixture.cvd_sim_enabled,
            &mut fixture.cvd_sim_kind,
            &mut fixture.cvd_sim_severity_percent,
            crate::settings::AiFeatureMode::HighQuality,
            &Default::default(),
            &[],
            &mut false,
            None,
            None,
            None,
            &mut None,
            None,
            false,
            &mut false,
            &crate::ui_sana_colorize::AiColorizePanelAvailability {
                light_v6_installed: false,
                sana: crate::final_composite::AiColorizeAvailability {
                    kind: crate::final_composite::AiColorizeAvailabilityKind::Ready,
                    revision: 1,
                },
                light_v6: crate::final_composite::AiColorizeAvailability {
                    kind: crate::final_composite::AiColorizeAvailabilityKind::Ready,
                    revision: 1,
                },
            },
            &mut None,
            ColorizeMonoStatus::Current(crate::final_composite::ColorizeApplicability::monochrome(
                9.9, 12,
            )),
            None,
        );
    }
}

#[test]
fn panel_slider_all_adjustment_tabs_accept_each_character_with_preceding_ui_changes() {
    use crate::colorize::{ColorizeMethod, ColorizeMode, ColorizePalette, ToneDensityMethod};
    use crate::settings::AdjustmentSettingsTab;
    let mut coverage = NumericCoverage::default();
    for &tab in AdjustmentSettingsTab::ALL {
        let mut fixture = AdjustmentFixture::new(tab);
        fixture.params.colorize.mode = ColorizeMode::MonochromeOnly;
        fixture.params.colorize.tone_method = ToneDensityMethod::Gaussian;
        fixture.params.colorize.palette = ColorizePalette::Custom;
        fixture.params.manga_upscale = Some("mono:auto".into());
        // Select a registered entry without loading files or starting workers.
        let lut = crate::creative_lut::BuiltinCreativeLut::ALL[0];
        fixture.params.creative_lut.id = Some(lut.id());
        fixture.creative_lut_library =
            crate::creative_lut::CreativeLutLibrary::from_builtin_for_test(lut);
        coverage.extend(exercise_numeric_inputs(
            &format!("adjustment/{tab:?}"),
            fixture,
            AdjustmentFixture::draw,
        ));
        if tab == AdjustmentSettingsTab::Colorize {
            for method in [
                ColorizeMethod::Ai,
                ColorizeMethod::LightV6Chroma,
                ColorizeMethod::LightV6Rgb,
            ] {
                let mut fixture = AdjustmentFixture::new(tab);
                fixture.params.colorize.mode = ColorizeMode::MonochromeOnly;
                fixture.params.colorize.method = method;
                coverage.extend(exercise_numeric_inputs(
                    &format!("adjustment/AI colorize/{method:?}"),
                    fixture,
                    AdjustmentFixture::draw,
                ));
            }
        }
    }
    for (name, fixture) in local_mask_fixtures() {
        coverage.extend(exercise_numeric_inputs(
            &format!("mask/{name}"),
            fixture,
            LocalMaskFixture::draw,
        ));
    }
    for (path, source) in [
        (
            "src/ui_adjustment_panel.rs",
            include_str!("../ui_adjustment_panel.rs"),
        ),
        (
            "src/ui_sana_colorize.rs",
            include_str!("../ui_sana_colorize.rs"),
        ),
        ("src/ui_mangajanai.rs", include_str!("../ui_mangajanai.rs")),
        ("src/ui_helpers.rs", include_str!("../ui_helpers.rs")),
    ] {
        coverage.assert_source_callsites(path, source);
    }
    coverage.assert_complete();
}

#[test]
fn panel_slider_all_local_effects_accept_each_character_with_preceding_ui_changes() {
    let mut coverage = NumericCoverage::default();
    for (name, fixture) in crate::local_adjust_effect_ui::slider_test_fixtures::cases() {
        let headers = fixture.headers_to_open();
        coverage.extend(exercise_numeric_inputs_with_subeditors(
            &format!("local/{name}"),
            fixture,
            |ui, fixture| {
                crate::local_adjust_effect_ui::slider_test_fixtures::draw(ui, fixture);
            },
            headers,
        ));
    }
    coverage.assert_source_callsites(
        "src/local_adjust_effect_ui.rs",
        include_str!("../local_adjust_effect_ui.rs"),
    );
    coverage.assert_complete();
}

#[derive(Clone)]
struct LocalMaskFixture {
    layer: local_adjust_core::LocalAdjustmentLayer,
    tool: LocalAdjustMaskTool,
    values: [f32; 12],
    paint_add: bool,
    region_min_area: usize,
    bucket_source: crate::mask_db::BucketSource,
    bucket_region: crate::mask_db::BucketRegion,
    edge_include_boundary: bool,
    edit_target: LocalAdjustMaskEditTarget,
}

impl LocalMaskFixture {
    fn new(mask: local_adjust_core::LocalMask, tool: LocalAdjustMaskTool) -> Self {
        Self {
            layer: local_adjust_core::LocalAdjustmentLayer::new(
                "numeric mask fixture",
                mask,
                local_adjust_core::LocalEffect::None,
            ),
            tool,
            values: [
                16.0, 4.0, 4.0, 20.0, 20.0, 1.0, 16.0, 32.0, 1.0, 1.0, 1.0, 24.0,
            ],
            paint_add: true,
            region_min_area: 16,
            bucket_source: Default::default(),
            bucket_region: crate::mask_db::BucketRegion::Connected,
            edge_include_boundary: false,
            edit_target: LocalAdjustMaskEditTarget::OverrideAdd,
        }
    }

    fn draw(ui: &mut egui::Ui, fixture: &mut Self) {
        let [
            brush,
            line,
            gap_fill,
            edge_threshold,
            ink_threshold,
            boundary_gap,
            snap_radius,
            edge_tolerance,
            bucket_leak,
            bucket_outset,
            bucket_gap,
            region_tolerance,
        ] = &mut fixture.values;
        let mut update = None;
        draw_selected_local_adjust_layer_editor(
            ui,
            0,
            &fixture.layer,
            (2, 2),
            None,
            &mut update,
            false,
            false,
            None,
            None,
            false,
            false,
            true,
            true,
            &mut fixture.edit_target,
            brush,
            &mut fixture.paint_add,
            &mut fixture.tool,
            line,
            gap_fill,
            edge_threshold,
            ink_threshold,
            boundary_gap,
            snap_radius,
            edge_tolerance,
            &mut fixture.bucket_source,
            &mut fixture.bucket_region,
            bucket_leak,
            bucket_outset,
            bucket_gap,
            &mut fixture.edge_include_boundary,
            region_tolerance,
            &mut fixture.region_min_area,
            &mut false,
            &mut LocalEffectPanelRequests::default(),
        );
        if let Some((_, edit)) = update {
            edit.apply(&mut fixture.layer);
        }
    }
}

fn local_mask_fixtures() -> Vec<(String, LocalMaskFixture)> {
    use local_adjust_core::{
        ColorRangeMask, LinearGradientMask, LocalMask, RadialGradientMask, RangeMask, RasterMask,
        RegionMask, SubjectMask, SubjectMaskRefinement,
    };
    let mut cases = Vec::new();
    for tool in [
        LocalAdjustMaskTool::Brush,
        LocalAdjustMaskTool::Line,
        LocalAdjustMaskTool::EdgeBrush,
        LocalAdjustMaskTool::GapFillBrush,
        LocalAdjustMaskTool::Polygon,
    ] {
        cases.push((
            format!("manual/{tool:?}"),
            LocalMaskFixture::new(LocalMask::Raster(RasterMask::empty(2, 2)), tool),
        ));
    }
    for region in [
        crate::mask_db::BucketRegion::Connected,
        crate::mask_db::BucketRegion::Rect,
    ] {
        let mut fixture = LocalMaskFixture::new(
            LocalMask::Raster(RasterMask::empty(2, 2)),
            LocalAdjustMaskTool::Bucket,
        );
        fixture.bucket_source = crate::mask_db::BucketSource::ImageColor;
        fixture.bucket_region = region;
        cases.push((format!("bucket/image-color/{region:?}"), fixture));
    }
    for (name, mask) in [
        (
            "linear",
            LocalMask::LinearGradient(LinearGradientMask {
                initialized: true,
                start: [0.1, 0.1],
                end: [0.9, 0.9],
            }),
        ),
        (
            "radial",
            LocalMask::RadialGradient(RadialGradientMask {
                initialized: true,
                center: [0.5, 0.5],
                inner_radius: 0.1,
                inner_radius_y: 0.1,
                outer_radius: 1.25,
                outer_radius_y: 1.25,
            }),
        ),
        (
            "luminance",
            LocalMask::LumaRange(RangeMask {
                min: 0.0,
                max: 1.0,
                ..Default::default()
            }),
        ),
        (
            "color",
            LocalMask::ColorRange(ColorRangeMask {
                initialized: true,
                ..Default::default()
            }),
        ),
        (
            "subject-refinement",
            LocalMask::Subject(SubjectMask {
                width: 2,
                height: 2,
                alpha: Arc::new(vec![0.5; 4]),
                source_alpha: Some(Arc::new(vec![0.5; 4])),
                refinement: SubjectMaskRefinement {
                    enabled: true,
                    ..Default::default()
                },
            }),
        ),
        (
            "segmentation",
            LocalMask::Segmentation(RegionMask::empty(2, 2)),
        ),
    ] {
        cases.push((
            name.into(),
            LocalMaskFixture::new(mask, LocalAdjustMaskTool::Brush),
        ));
    }
    cases
}
