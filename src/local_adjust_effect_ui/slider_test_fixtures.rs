//! Real effect parameter renderers used by the shared numeric-editor regression.

use super::*;
use egui_kittest::kittest::{NodeT, Queryable};

#[derive(Clone)]
pub(crate) struct SliderFixture {
    layer: LocalAdjustmentLayer,
    expanded_headers: &'static [&'static str],
}

impl SliderFixture {
    pub(crate) fn headers_to_open(&self) -> &'static [&'static str] {
        self.expanded_headers
    }
}

// One list constructs defaults and checks exhaustiveness when LocalEffect grows.
macro_rules! effect_fixtures {
    ($($variant:ident),+ $(,)?) => {
        fn defaults() -> Vec<(&'static str, LocalEffect)> {
            vec![
                ("None", LocalEffect::None),
                $((stringify!($variant), LocalEffect::$variant(Default::default())),)+
            ]
        }

        fn effect_name(effect: &LocalEffect) -> &'static str {
            match effect {
                LocalEffect::None => "None",
                $(LocalEffect::$variant(_) => stringify!($variant),)+
            }
        }
    };
}

effect_fixtures! {
    Tone,
    ToneCurve,
    RgbToneCurve,
    ColorBalance,
    PhotoFilter,
    ThreeWayColorGrading,
    SelectiveColor,
    PartColor,
    ChannelMixer,
    MonochromeMixer,
    Clarity,
    Texture,
    HighPass,
    FrequencySeparation,
    HighlightsShadows,
    Dehaze,
    Blur,
    MotionBlur,
    Wind,
    TiltShift,
    LensBlur,
    BokehSprite,
    LensDirt,
    RadialBlur,
    WaveDistortion,
    HeatHaze,
    PinchSpherize,
    Twirl,
    PolarCoordinates,
    GlassDisplacement,
    LensCorrection,
    LineExtract,
    ArtisticMedia,
    BrushStroke,
    Cutout,
    ToonShade,
    Emboss,
    PixelStylize,
    Solarize,
    GlowingEdges,
    OilPaint,
    SoftFocus,
    Orton,
    Mosaic,
    Sharpen,
    SmartSharpen,
    Hsl,
    ColorMixer,
    Look,
    CubeLut,
    Posterize,
    RetroPalette,
    CrtDisplay,
    Threshold,
    Invert,
    Duotone,
    Equalize,
    GradientMap,
    Repair,
    ColorFill,
    Frame,
    OutlineStroke,
    RimLight,
    ContactShadow,
    ColorTrace,
    ColorOverlay,
    NeonGlow,
    DiffuseGlow,
    Bloom,
    Halation,
    ColorDodgeGlow,
    GodRays,
    LensFlare,
    AnamorphicFlare,
    LightLeak,
    BacklightHaze,
    SpeedLines,
    RadialFlash,
    CloudFog,
    Spotlight,
    Vignette,
    FilmGrain,
    Noise,
    ChromaticAberration,
    Anaglyph3d,
    Defringe,
    ScanlineGlitch,
    Vhs,
    DataMosh,
    PixelSort,
    OldFilm,
    WaterCaustics,
    ParticleOverlay,
    Aurora,
    Halftone,
    ScreenTone,
    ColorHalftone,
    CmykPlateShift,
    Lithograph,
    Engraving,
    NewspaperPrint,
    Textureizer,
    StarGlow,
    DiffractionStarburst,
    EdgeSmooth,
    Despeckle,
    Median,
}

/// Every effect, plus states that expose conditional sliders or enable disabled ones.
/// Each returned layer is independent and requires no file, worker, or GPU resource.
pub(crate) fn cases() -> Vec<(String, SliderFixture)> {
    let mut result: Vec<_> = defaults()
        .into_iter()
        .map(|(name, effect)| layer_case(format!("{name}/default"), effect))
        .collect();
    let mut add = |state: &str, effect: LocalEffect| {
        result.push(layer_case(
            format!("{}/{state}", effect_name(&effect)),
            effect,
        ));
    };

    // These modes change labels, bodies, or enabled states without opening popups.
    for monochrome in [false, true] {
        add(
            &format!("monochrome-{monochrome}"),
            LocalEffect::ChannelMixer(ChannelMixerParams {
                monochrome,
                ..Default::default()
            }),
        );
    }
    add(
        "detail-only",
        LocalEffect::HighPass(HighPassParams {
            detail_only: true,
            ..Default::default()
        }),
    );
    for mode in [SpeedLinesMode::Radial, SpeedLinesMode::Parallel] {
        add(
            &format!("{mode:?}"),
            LocalEffect::SpeedLines(SpeedLinesParams {
                mode,
                ..Default::default()
            }),
        );
    }
    for mode in [TiltShiftMode::Linear, TiltShiftMode::Radial] {
        add(
            &format!("initialized-{mode:?}"),
            LocalEffect::TiltShift(TiltShiftParams {
                mode,
                range_initialized: true,
                mode_selected: true,
                ..Default::default()
            }),
        );
    }
    for aperture in [
        LensBlurAperture::Circular,
        LensBlurAperture::Hexagon,
        LensBlurAperture::Octagon,
    ] {
        add(
            &format!("{aperture:?}"),
            LocalEffect::LensBlur(LensBlurParams {
                aperture,
                ..Default::default()
            }),
        );
    }
    for mode in [
        LensDirtMode::Dust,
        LensDirtMode::WaterDrops,
        LensDirtMode::Smudges,
    ] {
        add(
            &format!("{mode:?}"),
            LocalEffect::LensDirt(LensDirtParams {
                mode,
                ..Default::default()
            }),
        );
    }
    for mode in [RadialBlurMode::Zoom, RadialBlurMode::Spin] {
        add(
            &format!("{mode:?}"),
            LocalEffect::RadialBlur(RadialBlurParams {
                mode,
                ..Default::default()
            }),
        );
    }
    for mode in [
        WaveDistortionMode::Horizontal,
        WaveDistortionMode::Vertical,
        WaveDistortionMode::Ripple,
        WaveDistortionMode::Zigzag,
    ] {
        add(
            &format!("{mode:?}"),
            LocalEffect::WaveDistortion(WaveDistortionParams {
                mode,
                ..Default::default()
            }),
        );
    }
    for tile_mode in [
        MosaicTileMode::LongEdgeRatio(1.0),
        MosaicTileMode::FixedPx(12),
    ] {
        add(
            &format!("{tile_mode:?}"),
            LocalEffect::Mosaic(MosaicParams {
                tile_mode,
                ..Default::default()
            }),
        );
    }
    // A loaded LUT changes status text but has the same numeric strength editor.
    add(
        "loaded",
        LocalEffect::CubeLut(CubeLutParams {
            name: "numeric-editor-fixture".to_owned(),
            size: 2,
            table: vec![[0.0; 3]; 8],
            ..Default::default()
        }),
    );
    for mode in [
        RepairMode::Solid,
        RepairMode::PreserveLuminance,
        RepairMode::Surrounding,
        RepairMode::Clone,
    ] {
        for color_source in [RepairColorSource::Surrounding, RepairColorSource::Sampled] {
            add(
                &format!("{mode:?}-{color_source:?}"),
                LocalEffect::Repair(RepairParams {
                    mode,
                    color_source,
                    ..Default::default()
                }),
            );
        }
    }
    for shape in [
        ColorOverlayShape::Unselected,
        ColorOverlayShape::Solid,
        ColorOverlayShape::Linear,
        ColorOverlayShape::Radial,
    ] {
        for middle_enabled in [false, true] {
            add(
                &format!("{shape:?}-middle-{middle_enabled}"),
                LocalEffect::ColorFill(ColorFillParams {
                    shape,
                    middle_enabled,
                    ..Default::default()
                }),
            );
        }
        add(
            &format!("{shape:?}"),
            LocalEffect::ColorOverlay(ColorOverlayParams {
                shape,
                ..Default::default()
            }),
        );
    }
    for mode in [
        FrameMode::Border,
        FrameMode::Letterbox,
        FrameMode::RoundedMatte,
    ] {
        for use_individual_widths in [false, true] {
            add(
                &format!("{mode:?}-individual-{use_individual_widths}"),
                LocalEffect::Frame(FrameParams {
                    mode,
                    use_individual_widths,
                    // Expose line RGB and opacity in addition to the always-visible width.
                    line_width_px: 2.0,
                    line_opacity: 1.0,
                    ..Default::default()
                }),
            );
        }
    }
    add(
        "source-color",
        LocalEffect::NeonGlow(NeonGlowParams {
            source_color_enabled: true,
            ..Default::default()
        }),
    );
    result.extend(expanded_cases());
    result
}

fn layer_case(name: String, effect: LocalEffect) -> (String, SliderFixture) {
    let layer = LocalAdjustmentLayer::new(name.clone(), LocalMask::Full, effect);
    (
        name,
        SliderFixture {
            layer,
            expanded_headers: &[],
        },
    )
}

/// Separate open subeditor cases preserve the default collapsed states above.
fn expanded_cases() -> Vec<(String, SliderFixture)> {
    let cases: [(&str, LocalEffect, &'static [&'static str]); 6] = [
        (
            "rgb-curves",
            LocalEffect::RgbToneCurve(Default::default()),
            &["全体", "赤", "緑", "青"],
        ),
        (
            "balance-ranges",
            LocalEffect::ColorBalance(Default::default()),
            &["シャドウ", "中間", "ハイライト"],
        ),
        (
            "grading-wheels",
            LocalEffect::ThreeWayColorGrading(Default::default()),
            &["シャドウ", "中間", "ハイライト"],
        ),
        (
            "rgb-channels",
            LocalEffect::ChannelMixer(ChannelMixerParams {
                monochrome: false,
                ..Default::default()
            }),
            &["赤出力", "緑出力", "青出力"],
        ),
        (
            "mono-channel",
            LocalEffect::ChannelMixer(ChannelMixerParams {
                monochrome: true,
                ..Default::default()
            }),
            &["白黒の寄与率"],
        ),
        (
            "hsl-bands",
            LocalEffect::ColorMixer(Default::default()),
            &["赤", "橙/肌", "黄", "緑", "シアン", "青", "紫", "マゼンタ"],
        ),
    ];
    cases
        .into_iter()
        .map(|(state, effect, headers)| {
            let (name, mut fixture) =
                layer_case(format!("{}/expanded-{state}", effect_name(&effect)), effect);
            fixture.expanded_headers = headers;
            (name, fixture)
        })
        .collect()
}

/// Open the headers that were actually rendered, using their recorded rectangles.
/// Re-query after each click because expanding a body moves subsequent headers.
pub(crate) fn open_subeditors<State: 'static>(
    harness: &mut egui_kittest::Harness<'_, State>,
    headers: &[&str],
) {
    for &header in headers {
        {
            let node =
                harness.get_by_role_and_label(egui::accesskit::Role::DisclosureTriangle, header);
            assert_eq!(
                node.accesskit_node().data().is_expanded(),
                Some(false),
                "{header}: the fixture must start with this subeditor closed"
            );
            let rect = node.rect();
            assert!(
                rect.is_positive() && harness.ctx.content_rect().contains_rect(rect),
                "{header}: the actual header must be clickable: {rect:?}"
            );
            // kittest queues pointer move/press/release at this actual node rect.
            // The next run delivers those events to the real CollapsingHeader.
            node.click();
        }
        harness.run();
        assert_eq!(
            harness
                .get_by_role_and_label(egui::accesskit::Role::DisclosureTriangle, header)
                .accesskit_node()
                .data()
                .is_expanded(),
            Some(true),
            "{header}: the real click must open the subeditor"
        );
    }
}

/// Draw the real panel without writing egui's collapsing state from outside.
/// The caller owns a stable Ui scope and the numeric-editor registry for each frame.
pub(crate) fn draw(ui: &mut egui::Ui, fixture: &mut SliderFixture) -> EffectParamResponse {
    draw_effect_params(
        ui,
        &mut fixture.layer,
        (1920, 1080),
        false,
        None,
        None,
        false,
        false,
    )
}

#[test]
fn panel_slider_local_subeditor_cases_render_every_expanded_control() {
    use crate::ui_helpers::panel_slider::{
        PanelSliderRecord, begin_panel_slider_recording, take_panel_slider_records,
    };
    for (name, fixture) in expanded_cases() {
        let expected = match &fixture.layer.effect {
            LocalEffect::RgbToneCurve(_) => 20,         // 4 curves x 5 points
            LocalEffect::ColorBalance(_) => 9,          // 3 ranges x 3 axes
            LocalEffect::ThreeWayColorGrading(_) => 10, // 3 wheels x 3 axes + balance
            LocalEffect::ChannelMixer(params) if params.monochrome => 3,
            LocalEffect::ChannelMixer(_) => 9, // 3 outputs x 3 inputs
            LocalEffect::ColorMixer(_) => 25,  // 8 bands x 3 axes + width
            _ => panic!("add a subeditor count assertion for {name}"),
        };
        let headers = fixture.headers_to_open();
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1000.0, 6000.0))
            .build_ui_state(
                |ui, state: &mut (SliderFixture, Vec<PanelSliderRecord>)| {
                    ui.set_max_width(580.0);
                    begin_panel_slider_recording();
                    draw(ui, &mut state.0);
                    state.1 = take_panel_slider_records();
                },
                (fixture, Vec::new()),
            );
        harness.run_steps(3);
        open_subeditors(&mut harness, headers);
        let records = &harness.state().1;
        assert_eq!(
            records.len(),
            expected,
            "{name}: every selected subeditor must be drawn"
        );
        assert!(
            records.iter().all(|record| record.enabled),
            "{name}: all inputs must be enabled"
        );
    }
}
