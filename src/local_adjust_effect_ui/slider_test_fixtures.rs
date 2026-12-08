//! Real effect parameter renderers used by the shared numeric-editor regression.

use super::*;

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
pub(crate) fn cases() -> Vec<(String, LocalAdjustmentLayer)> {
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
    result
}

fn layer_case(name: String, effect: LocalEffect) -> (String, LocalAdjustmentLayer) {
    let layer = LocalAdjustmentLayer::new(name.clone(), LocalMask::Full, effect);
    (name, layer)
}

/// Draw the real panel with every collapsible group expanded before layout.
/// The caller owns a stable Ui scope and the numeric-editor registry for each frame.
pub(crate) fn draw(ui: &mut egui::Ui, layer: &mut LocalAdjustmentLayer) -> EffectParamResponse {
    let mut headers = vec![
        "全体",
        "赤",
        "緑",
        "青",
        "シャドウ",
        "中間",
        "ハイライト",
        "シャドウ",
        "中間",
        "ハイライト",
        "白黒の寄与率",
        "赤出力",
        "緑出力",
        "青出力",
    ];
    for index in 0..8 {
        headers.push(color_mixer_band_label(index));
    }
    for header in headers {
        let id = ui.make_persistent_id(header);
        let mut state =
            egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true);
        state.set_open(true);
        state.store(ui.ctx());
    }
    draw_effect_params(ui, layer, (1920, 1080), false, None, None, false, false)
}
