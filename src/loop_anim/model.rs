//! The checked persistence boundary for loop-animation documents.
//!
//! Documents deliberately do not implement `Deserialize`: all disk JSON must go
//! through the size preflight, mask decoding budget, and semantic checks here.

use std::collections::HashSet;
use std::fmt;
use std::path::Path;

use local_adjust_core::{LocalMask, ManualMaskOverride, MaskShape, RasterVectorMask};
use serde::{Deserialize, Serialize};

use crate::book_resume_db::PageIdentity;
use crate::image_combine::CombineSourceRef;

#[derive(Clone, Copy, Debug)]
pub struct ParamRange {
    pub min: f32,
    pub max: f32,
    pub default: f32,
}

impl ParamRange {
    pub fn contains(self, value: f32) -> bool {
        value.is_finite() && (self.min..=self.max).contains(&value)
    }
}

/// Sole table of knob ranges and provisional defaults (§7.3).
/// Distances are fractions of the work image's short side; angles are radians.
pub mod limits {
    use super::ParamRange;
    pub const MAX_LAYERS: usize = 8;
    pub const MAX_WORK_EDGE: u32 = 2560;
    pub const MAX_JSON_BYTES: usize = 64 * 1024 * 1024;
    pub const MAX_FLOW_PATHS: usize = 16;
    pub const MAX_ROOT_PATHS: usize = 4;
    pub const MAX_CENTERS: usize = 4;
    pub const MIN_PATH_POINTS: usize = 2;
    pub const MAX_PATH_POINTS: usize = 64;
    pub const MAX_NAME_CHARS: usize = 40;
    pub const PERIOD: ParamRange = ParamRange {
        min: 1.0,
        max: 10.0,
        default: 3.0,
    };
    pub const CYCLES: ParamRange = ParamRange {
        min: 1.0,
        max: 16.0,
        default: 2.0,
    };
    pub const BOIL_STRENGTH: ParamRange = ParamRange {
        min: 0.0015,
        max: 0.015,
        default: 0.004,
    };
    pub const BOIL_GRAIN: ParamRange = ParamRange {
        min: 0.005,
        max: 0.08,
        default: 0.02,
    };
    pub const BOIL_DRAWINGS: ParamRange = ParamRange {
        min: 2.0,
        max: 4.0,
        default: 3.0,
    };
    pub const BOIL_RATE: ParamRange = ParamRange {
        min: 4.0,
        max: 24.0,
        default: 8.0,
    };
    pub const JIGGLE_STRENGTH: ParamRange = ParamRange {
        min: 0.005,
        max: 0.15,
        default: 0.04,
    };
    pub const JIGGLE_BREATH_STRENGTH_DEFAULT: f32 = 0.015;
    pub const JIGGLE_BREATH_CYCLES_DEFAULT: u32 = 1;
    pub const SWAY_STRENGTH: ParamRange = ParamRange {
        min: 0.005,
        max: 0.10,
        default: 0.02,
    };
    pub const SWAY_WAVELENGTH: ParamRange = ParamRange {
        min: 0.10,
        max: 2.0,
        default: 0.60,
    };
    pub const SWAY_BEND: ParamRange = ParamRange {
        min: 1.0,
        max: 3.0,
        default: 1.6,
    };
    pub const TURBULENCE_STRENGTH: ParamRange = ParamRange {
        min: 0.001,
        max: 0.02,
        default: 0.003,
    };
    pub const TURBULENCE_GRAIN: ParamRange = ParamRange {
        min: 0.005,
        max: 0.10,
        default: 0.03,
    };
    pub const TIME_RADIUS: ParamRange = ParamRange {
        min: 0.5,
        max: 3.0,
        default: 1.0,
    };
    pub const RIPPLE_STRENGTH: ParamRange = ParamRange {
        min: 0.002,
        max: 0.03,
        default: 0.008,
    };
    pub const RIPPLE_WAVELENGTH: ParamRange = ParamRange {
        min: 0.02,
        max: 0.30,
        default: 0.08,
    };
    pub const RIPPLE_RADIUS: ParamRange = ParamRange {
        min: 0.10,
        max: 1.0,
        default: 0.50,
    };
    pub const FLOW_DISTANCE: ParamRange = ParamRange {
        min: 0.01,
        max: 0.30,
        default: 0.08,
    };
    pub const FLOW_FIELD_WIDTH: f32 = 0.06;
    // Stage D ranges are provisional, pending the visual verification build (§19).
    pub const FLICKER_STRENGTH: ParamRange = ParamRange {
        min: 0.0,
        max: 0.5,
        default: 0.15,
    };
    pub const SPARKLE_GRAIN: ParamRange = ParamRange {
        min: 0.02,
        max: 0.12,
        default: 0.06,
    };
    pub const SPARKLE_THRESHOLD: ParamRange = ParamRange {
        min: 0.6,
        max: 1.0,
        default: 0.85,
    };
    pub const SPARKLE_STRENGTH: ParamRange = ParamRange {
        min: 0.0,
        max: 2.0,
        default: 0.65,
    };
    pub const SPARKLE_LENGTH: ParamRange = ParamRange {
        min: 0.0,
        max: 0.12,
        default: 0.036,
    };
    pub const SWEEP_WIDTH: ParamRange = ParamRange {
        min: 0.02,
        max: 0.4,
        default: 0.12,
    };
    pub const SWEEP_SOFTNESS: ParamRange = ParamRange {
        min: 0.0,
        max: 0.2,
        default: 0.06,
    };
    pub const SWEEP_STRENGTH: ParamRange = ParamRange {
        min: 0.0,
        max: 2.0,
        default: 0.35,
    };
    pub const HUE_AMOUNT: ParamRange = ParamRange {
        min: 0.0,
        max: std::f32::consts::PI,
        default: std::f32::consts::FRAC_PI_3,
    };
    /// Desired particles per short-side square; the renderer's tile support may lower this.
    pub const PARTICLE_DENSITY: ParamRange = ParamRange {
        min: 1.0,
        max: 256.0,
        default: 64.0,
    };
    pub const PARTICLE_SIZE: ParamRange = ParamRange {
        min: 0.001,
        max: 0.05,
        default: 0.006,
    };
    pub const PARTICLE_DISTANCE: ParamRange = ParamRange {
        min: 0.0,
        max: 1.0,
        default: 0.25,
    };
    pub const PARTICLE_SWAY: ParamRange = ParamRange {
        min: 0.0,
        max: 0.25,
        default: 0.03,
    };
    pub const PARTICLE_OPACITY: ParamRange = ParamRange {
        min: 0.0,
        max: 1.0,
        default: 0.7,
    };
    pub const CAMERA_ZOOM: ParamRange = ParamRange {
        min: 1.0,
        max: 1.3,
        default: 1.0,
    };
    // Same controls as the shared local-adjustment masks; only feather's default differs.
    pub const MASK_EXPAND: ParamRange = ParamRange {
        min: -32.0,
        max: 32.0,
        default: 0.0,
    };
    pub const MASK_FEATHER: ParamRange = ParamRange {
        min: 0.0,
        max: 64.0,
        default: 12.0,
    };
    pub const UNIT: ParamRange = ParamRange {
        min: 0.0,
        max: 1.0,
        default: 0.0,
    };
    pub const ANGLE: ParamRange = ParamRange {
        min: -std::f32::consts::PI,
        max: std::f32::consts::PI,
        default: 0.0,
    };
    pub const MP4_FPS: [u32; 3] = [24, 30, 60];
    pub const GIF_DELAYS: [u32; 5] = [2, 4, 5, 6, 8];
    pub const MP4_LONG_EDGES: [u32; 4] = [720, 1080, 1280, 1920];
    pub const GIF_LONG_EDGES: [u32; 4] = [320, 480, 640, 800];
    pub const DEFAULT_MP4_FPS: u32 = 30;
    pub const DEFAULT_GIF_DELAY_CS: u32 = 5;
    pub const DEFAULT_MP4_LONG_EDGE: u32 = 1280;
    pub const DEFAULT_GIF_LONG_EDGE: u32 = 480;
    pub const MAX_MP4_SECONDS: f32 = 140.0;
    pub const MIN_DEFAULT_MP4_SECONDS: f32 = 3.0;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LoopAnimSource {
    pub source: CombineSourceRef,
    pub composition_identity: Option<PageIdentity>,
    pub annotation_space: Option<[u32; 2]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceBasis {
    pub composed_size: [u32; 2],
    pub composed_hash: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LoopAnimDoc {
    pub source: LoopAnimSource,
    pub basis: SourceBasis,
    pub work_size: [u32; 2],
    pub period_s: f32,
    pub underlay: [u8; 3],
    pub layers: Vec<LoopAnimLayer>,
    pub freeze: Option<AnimMask>,
    pub freeze_enabled: bool,
    pub camera_enabled: bool,
    pub camera: Option<CameraMotion>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LoopAnimLayer {
    pub id: u32,
    pub name: String,
    pub enabled: bool,
    pub effect: LoopAnimEffect,
    pub mask: AnimMask,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnimMask {
    pub source: LocalMask,
    pub manual_override: ManualMaskOverride,
    pub inverted: bool,
    pub expand_px: f32,
    pub feather_px: f32,
}

impl Default for AnimMask {
    fn default() -> Self {
        Self {
            source: LocalMask::Full,
            manual_override: ManualMaskOverride::default(),
            inverted: false,
            expand_px: limits::MASK_EXPAND.default,
            feather_px: limits::MASK_FEATHER.default,
        }
    }
}

impl AnimMask {
    pub fn as_spec(&self) -> local_adjust_core::MaskSpec<'_> {
        local_adjust_core::MaskSpec {
            source: &self.source,
            manual_override: &self.manual_override,
            inverted: self.inverted,
            expand_px: self.expand_px,
            feather_px: self.feather_px,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct NormalizedRect {
    pub min: [f32; 2],
    pub max: [f32; 2],
}

impl NormalizedRect {
    pub fn size(self) -> [f32; 2] {
        [self.max[0] - self.min[0], self.max[1] - self.min[1]]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CameraPose {
    pub zoom: f32,
    pub center: [f32; 2],
}
impl Default for CameraPose {
    fn default() -> Self {
        Self {
            zoom: 1.,
            center: [0.5, 0.5],
        }
    }
}
impl CameraPose {
    pub fn new(zoom: f32, center: [f32; 2]) -> Self {
        Self { zoom, center }
    }
    fn half_size(self, size: [u32; 2], aspect: AspectRatio) -> [f32; 2] {
        aspect
            .crop(size)
            .size()
            .map(|edge| (edge / self.zoom).clamp(0., 1.) * 0.5)
    }
    pub fn center_ranges(
        self,
        size: [u32; 2],
        aspect: AspectRatio,
    ) -> [std::ops::RangeInclusive<f32>; 2] {
        self.half_size(size, aspect).map(|half| half..=1. - half)
    }
    pub fn constrained(mut self, size: [u32; 2], aspect: AspectRatio) -> Self {
        self.zoom = self
            .zoom
            .clamp(limits::CAMERA_ZOOM.min, limits::CAMERA_ZOOM.max);
        let ranges = self.center_ranges(size, aspect);
        self.center =
            std::array::from_fn(|i| self.center[i].clamp(*ranges[i].start(), *ranges[i].end()));
        self
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CameraMotion {
    pub aspect: AspectRatio,
    pub start: CameraPose,
    pub middle: CameraPose,
}
impl CameraMotion {
    pub fn new(aspect: AspectRatio) -> Self {
        Self {
            aspect,
            start: CameraPose::default(),
            middle: CameraPose::default(),
        }
    }
    pub fn frames(self, size: [u32; 2]) -> [NormalizedRect; 2] {
        [self.start, self.middle].map(|pose| camera_frame(size, self.aspect, pose))
    }
}
/// The only pose-to-rectangle conversion. The stored parameters are never
/// reconstructed from these rounded bounds, including after aspect changes.
pub fn camera_frame(size: [u32; 2], aspect: AspectRatio, pose: CameraPose) -> NormalizedRect {
    debug_assert_eq!(pose, pose.constrained(size, aspect));
    let half = pose.half_size(size, aspect);
    NormalizedRect {
        min: std::array::from_fn(|i| pose.center[i] - half[i]),
        max: std::array::from_fn(|i| pose.center[i] + half[i]),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum JiggleKind {
    Bounce,
    Soft,
    Breath,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AnchorSide {
    Bottom,
    Top,
    Left,
    Right,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum SwayDirection {
    Auto,
    Angle(f32),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlowBlend {
    Smooth,
    Patchy,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LineBoilParams {
    pub strength: f32,
    pub grain: f32,
    pub drawings: u32,
    pub rate: f32,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JiggleParams {
    pub kind: JiggleKind,
    pub strength: f32,
    pub anchor: AnchorSide,
    pub cycles: u32,
}

impl JiggleKind {
    pub fn is_horizontal(self) -> bool {
        self == Self::Soft
    }
}

impl JiggleParams {
    pub fn new(kind: JiggleKind) -> Self {
        let mut params = Self {
            kind,
            strength: limits::JIGGLE_STRENGTH.default,
            anchor: AnchorSide::Bottom,
            cycles: limits::CYCLES.default as u32,
        };
        params.select_kind(kind);
        params
    }

    /// Kind owns the formula. Switching it also selects provisional defaults;
    /// the user's anchor remains in place.
    pub fn select_kind(&mut self, kind: JiggleKind) {
        self.kind = kind;
        if kind == JiggleKind::Breath {
            self.strength = limits::JIGGLE_BREATH_STRENGTH_DEFAULT;
            self.cycles = limits::JIGGLE_BREATH_CYCLES_DEFAULT;
        } else {
            self.strength = limits::JIGGLE_STRENGTH.default;
            self.cycles = limits::CYCLES.default as u32;
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SwayParams {
    pub roots: Vec<Vec<[f32; 2]>>,
    pub strength: f32,
    pub wavelength: f32,
    pub bend: f32,
    pub direction: SwayDirection,
    pub cycles: u32,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TurbulenceParams {
    pub strength: f32,
    pub grain: f32,
    pub time_radius: f32,
    pub cycles: u32,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RippleParams {
    pub centers: Vec<[f32; 2]>,
    pub strength: f32,
    pub wavelength: f32,
    pub radius: f32,
    pub cycles: u32,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FlowParams {
    pub paths: Vec<Vec<[f32; 2]>>,
    pub distance: f32,
    pub blend: FlowBlend,
    pub cycles: u32,
    pub seed: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlickerWaveform {
    Sine,
    Pulse,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SparkleColor {
    White,
    Source,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LightSweepBlend {
    Add,
    Screen,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HueCycleMode {
    Oscillate,
    Full,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ParticleKind {
    Rain,
    Snow,
    Light,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlickerParams {
    pub strength: f32,
    pub waveform: FlickerWaveform,
    pub cycles: u32,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SparkleParams {
    pub grain: f32,
    pub threshold: f32,
    pub strength: f32,
    /// Requested length; the shader uses min(length, grain) without editing it.
    pub length: f32,
    pub color: SparkleColor,
    pub cycles: u32,
    pub seed: u32,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LightSweepParams {
    pub angle: f32,
    pub width: f32,
    pub softness: f32,
    pub strength: f32,
    pub color: [u8; 3],
    pub blend: LightSweepBlend,
    pub cycles: u32,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HueCycleParams {
    pub mode: HueCycleMode,
    /// Hue rotation in radians (oscillation mode).
    pub amount: f32,
    pub preserve_saturation: bool,
    pub cycles: u32,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParticlesParams {
    pub kind: ParticleKind,
    pub density: f32,
    /// Snow/light radius; rain's entire line length, in short-side units.
    pub size: f32,
    pub distance: f32,
    pub angle: f32,
    pub sway: f32,
    pub color: [u8; 3],
    pub opacity: f32,
    pub cycles: u32,
    pub seed: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum LoopAnimEffect {
    LineBoil(LineBoilParams),
    Jiggle(JiggleParams),
    Sway(SwayParams),
    Turbulence(TurbulenceParams),
    Ripple(RippleParams),
    Flow(FlowParams),
    Flicker(FlickerParams),
    Sparkle(SparkleParams),
    LightSweep(LightSweepParams),
    HueCycle(HueCycleParams),
    Particles(ParticlesParams),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectKind {
    LineBoil,
    Jiggle,
    Sway,
    Turbulence,
    Ripple,
    Flow,
    Flicker,
    Sparkle,
    LightSweep,
    HueCycle,
    Particles,
}

impl EffectKind {
    pub const ALL: [Self; 11] = [
        Self::LineBoil,
        Self::Jiggle,
        Self::Sway,
        Self::Turbulence,
        Self::Ripple,
        Self::Flow,
        Self::Flicker,
        Self::Sparkle,
        Self::LightSweep,
        Self::HueCycle,
        Self::Particles,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::LineBoil => "ラインボイル",
            Self::Jiggle => "ぷるぷる",
            Self::Sway => "揺れ",
            Self::Turbulence => "揺らぎ",
            Self::Ripple => "波紋",
            Self::Flow => "流れ",
            Self::Flicker => "明滅",
            Self::Sparkle => "きらめき",
            Self::LightSweep => "光の走り",
            Self::HueCycle => "色の循環",
            Self::Particles => "粒子",
        }
    }
    pub fn effect(self) -> LoopAnimEffect {
        use limits::*;
        let cycles = CYCLES.default as u32;
        match self {
            Self::LineBoil => LoopAnimEffect::LineBoil(LineBoilParams {
                strength: BOIL_STRENGTH.default,
                grain: BOIL_GRAIN.default,
                drawings: BOIL_DRAWINGS.default as u32,
                rate: BOIL_RATE.default,
            }),
            Self::Jiggle => LoopAnimEffect::Jiggle(JiggleParams::new(JiggleKind::Bounce)),
            Self::Sway => LoopAnimEffect::Sway(SwayParams {
                roots: Vec::new(),
                strength: SWAY_STRENGTH.default,
                wavelength: SWAY_WAVELENGTH.default,
                bend: SWAY_BEND.default,
                direction: SwayDirection::Auto,
                cycles,
            }),
            Self::Turbulence => LoopAnimEffect::Turbulence(TurbulenceParams {
                strength: TURBULENCE_STRENGTH.default,
                grain: TURBULENCE_GRAIN.default,
                time_radius: TIME_RADIUS.default,
                cycles,
            }),
            Self::Ripple => LoopAnimEffect::Ripple(RippleParams {
                centers: vec![[0.5, 0.5]],
                strength: RIPPLE_STRENGTH.default,
                wavelength: RIPPLE_WAVELENGTH.default,
                radius: RIPPLE_RADIUS.default,
                cycles,
            }),
            Self::Flow => LoopAnimEffect::Flow(FlowParams {
                paths: Vec::new(),
                distance: FLOW_DISTANCE.default,
                blend: FlowBlend::Smooth,
                cycles,
                seed: 0,
            }),
            Self::Flicker => LoopAnimEffect::Flicker(FlickerParams {
                strength: FLICKER_STRENGTH.default,
                waveform: FlickerWaveform::Sine,
                cycles,
            }),
            Self::Sparkle => LoopAnimEffect::Sparkle(SparkleParams {
                grain: SPARKLE_GRAIN.default,
                threshold: SPARKLE_THRESHOLD.default,
                strength: SPARKLE_STRENGTH.default,
                length: SPARKLE_LENGTH.default,
                color: SparkleColor::White,
                cycles,
                seed: 0,
            }),
            Self::LightSweep => LoopAnimEffect::LightSweep(LightSweepParams {
                angle: std::f32::consts::FRAC_PI_4,
                width: SWEEP_WIDTH.default,
                softness: SWEEP_SOFTNESS.default,
                strength: SWEEP_STRENGTH.default,
                color: [255; 3],
                blend: LightSweepBlend::Screen,
                cycles,
            }),
            Self::HueCycle => LoopAnimEffect::HueCycle(HueCycleParams {
                mode: HueCycleMode::Oscillate,
                amount: HUE_AMOUNT.default,
                preserve_saturation: true,
                cycles,
            }),
            Self::Particles => LoopAnimEffect::Particles(ParticlesParams {
                kind: ParticleKind::Snow,
                density: PARTICLE_DENSITY.default,
                size: PARTICLE_SIZE.default,
                distance: PARTICLE_DISTANCE.default,
                angle: std::f32::consts::FRAC_PI_2,
                sway: PARTICLE_SWAY.default,
                color: [255; 3],
                opacity: PARTICLE_OPACITY.default,
                cycles,
                seed: 0,
            }),
        }
    }
}

impl LoopAnimEffect {
    pub fn kind(&self) -> EffectKind {
        match self {
            Self::LineBoil(_) => EffectKind::LineBoil,
            Self::Jiggle(_) => EffectKind::Jiggle,
            Self::Sway(_) => EffectKind::Sway,
            Self::Turbulence(_) => EffectKind::Turbulence,
            Self::Ripple(_) => EffectKind::Ripple,
            Self::Flow(_) => EffectKind::Flow,
            Self::Flicker(_) => EffectKind::Flicker,
            Self::Sparkle(_) => EffectKind::Sparkle,
            Self::LightSweep(_) => EffectKind::LightSweep,
            Self::HueCycle(_) => EffectKind::HueCycle,
            Self::Particles(_) => EffectKind::Particles,
        }
    }
    pub fn cycles(&self) -> u32 {
        match self {
            Self::LineBoil(_) => 1,
            Self::Jiggle(p) => p.cycles,
            Self::Sway(p) => p.cycles,
            Self::Turbulence(p) => p.cycles,
            Self::Ripple(p) => p.cycles,
            Self::Flow(p) => p.cycles,
            Self::Flicker(p) => p.cycles,
            Self::Sparkle(p) => p.cycles,
            Self::LightSweep(p) => p.cycles,
            Self::HueCycle(p) => p.cycles,
            Self::Particles(p) => p.cycles,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[allow(dead_code)] // Stage C consumes both encoding formats.
pub enum ExportFormat {
    Mp4,
    Gif,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AspectRatio {
    #[default]
    Source,
    Wide,
    Portrait,
    Square,
    FourFive,
}

impl AspectRatio {
    pub const ALL: [Self; 5] = [
        Self::Source,
        Self::Wide,
        Self::Portrait,
        Self::Square,
        Self::FourFive,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Source => "素材に合わせる",
            Self::Wide => "16:9",
            Self::Portrait => "9:16",
            Self::Square => "1:1",
            Self::FourFive => "4:5",
        }
    }
    pub fn ratio(self, size: [u32; 2]) -> f32 {
        match self {
            Self::Source => size[0] as f32 / size[1].max(1) as f32,
            Self::Wide => 16.0 / 9.0,
            Self::Portrait => 9.0 / 16.0,
            Self::Square => 1.0,
            Self::FourFive => 4.0 / 5.0,
        }
    }
    pub fn crop(self, size: [u32; 2]) -> NormalizedRect {
        let source_ratio = size[0] as f32 / size[1].max(1) as f32;
        let ratio = self.ratio(size);
        let extent = if source_ratio > ratio {
            [ratio / source_ratio, 1.0]
        } else {
            [1.0, source_ratio / ratio]
        };
        NormalizedRect {
            min: [(1.0 - extent[0]) * 0.5, (1.0 - extent[1]) * 0.5],
            max: [(1.0 + extent[0]) * 0.5, (1.0 + extent[1]) * 0.5],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoopAnimExportOptions {
    pub format: ExportFormat,
    pub long_edge: u32,
    pub fps: u32,
    pub gif_delay_cs: u32,
    pub repeats: u32,
    pub aspect: AspectRatio,
}

impl Default for LoopAnimExportOptions {
    fn default() -> Self {
        Self {
            format: ExportFormat::Mp4,
            long_edge: limits::DEFAULT_MP4_LONG_EDGE,
            fps: limits::DEFAULT_MP4_FPS,
            gif_delay_cs: limits::DEFAULT_GIF_DELAY_CS,
            repeats: 1,
            aspect: AspectRatio::Source,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[allow(dead_code)] // Checked output recipes are persisted by Stage C.
pub struct LoopAnimRecipe {
    pub v: u32,
    pub doc: LoopAnimDoc,
    pub export: LoopAnimExportOptions,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelError {
    TooLarge,
    Json(String),
    Invalid(String),
}
impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => f.write_str("構成が大きすぎるため保存・読み込みできません"),
            Self::Json(e) => write!(f, "構成のJSONが無効です: {e}"),
            Self::Invalid(e) => write!(f, "構成が無効です: {e}"),
        }
    }
}
impl std::error::Error for ModelError {}
type Result<T> = std::result::Result<T, ModelError>;
fn invalid(text: impl Into<String>) -> ModelError {
    ModelError::Invalid(text.into())
}
fn range(value: f32, bounds: ParamRange, name: &str) -> Result<()> {
    if bounds.contains(value) {
        Ok(())
    } else {
        Err(invalid(format!("{name}が範囲外です")))
    }
}
fn point(p: [f32; 2]) -> Result<()> {
    for v in p {
        range(v, limits::UNIT, "正規化座標")?;
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DocWire {
    source: Option<LoopAnimSource>,
    basis: SourceBasis,
    work_size: [u32; 2],
    period_s: f32,
    underlay: [u8; 3],
    layers: Vec<LoopAnimLayer>,
    #[serde(default = "enabled_default")]
    freeze_enabled: bool,
    #[serde(default = "enabled_default")]
    camera_enabled: bool,
    freeze: Option<AnimMask>,
    camera: Option<CameraMotion>,
}
fn enabled_default() -> bool {
    true
}
impl DocWire {
    fn document(self, source: LoopAnimSource) -> LoopAnimDoc {
        LoopAnimDoc {
            source,
            basis: self.basis,
            work_size: self.work_size,
            period_s: self.period_s,
            underlay: self.underlay,
            layers: self.layers,
            freeze_enabled: self.freeze_enabled,
            camera_enabled: self.camera_enabled,
            freeze: self.freeze,
            camera: self.camera,
        }
    }
}
#[derive(Deserialize)]
struct RecipeWire {
    v: u32,
    doc: DocWire,
    export: LoopAnimExportOptions,
}

#[derive(Deserialize)]
struct DocHeader {
    work_size: [u32; 2],
    #[serde(deserialize_with = "count_layers")]
    layers: usize,
}
fn count_layers<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<usize, D::Error> {
    struct Counter;
    impl<'de> serde::de::Visitor<'de> for Counter {
        type Value = usize;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("an array of at most eight layers")
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(
            self,
            mut seq: A,
        ) -> std::result::Result<usize, A::Error> {
            let mut count = 0;
            while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {
                count += 1;
                if count > limits::MAX_LAYERS {
                    return Err(serde::de::Error::custom("効果が8層を超えています"));
                }
            }
            Ok(count)
        }
    }
    d.deserialize_seq(Counter)
}
#[derive(Deserialize)]
struct RecipeHeader {
    doc: DocHeader,
}

#[derive(Deserialize)]
struct DraftHeader {
    work_size: [u32; 2],
    #[serde(deserialize_with = "count_layers")]
    layers: usize,
    #[serde(default, rename = "source", deserialize_with = "reject_draft_source")]
    _source: (),
}
fn reject_draft_source<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<(), D::Error> {
    let _ = serde::de::IgnoredAny::deserialize(deserializer)?;
    Err(serde::de::Error::custom(
        "作業中の構成には素材の欄を持てません",
    ))
}

fn preflight(json: &str, recipe: bool) -> Result<local_adjust_core::mask_codec::DocumentBudget> {
    if json.len() > limits::MAX_JSON_BYTES {
        return Err(ModelError::TooLarge);
    }
    let header = if recipe {
        serde_json::from_str::<RecipeHeader>(json).map(|h| h.doc)
    } else {
        serde_json::from_str::<DraftHeader>(json).map(|h| DocHeader {
            work_size: h.work_size,
            layers: h.layers,
        })
    }
    .map_err(|e| ModelError::Json(e.to_string()))?;
    validate_size(header.work_size)?;
    debug_assert!(header.layers <= limits::MAX_LAYERS);
    let pixels = u64::from(header.work_size[0]) * u64::from(header.work_size[1]);
    // Nine masks, four retained f32 planes each, plus one worst-case u32 decoder scratch plane.
    Ok(local_adjust_core::mask_codec::DocumentBudget::with_bytes(
        pixels * 4 * ((limits::MAX_LAYERS as u64 + 1) * 4 + 1),
    ))
}

fn validate_size(size: [u32; 2]) -> Result<()> {
    if size.iter().all(|v| (1..=limits::MAX_WORK_EDGE).contains(v)) {
        Ok(())
    } else {
        Err(invalid("作業の寸法が範囲外です"))
    }
}

impl LoopAnimDoc {
    pub fn active_camera(&self) -> Option<CameraMotion> {
        self.camera.filter(|_| self.camera_enabled)
    }
    pub fn active_freeze(&self) -> Option<&AnimMask> {
        self.freeze.as_ref().filter(|_| self.freeze_enabled)
    }

    pub fn new(
        source: LoopAnimSource,
        basis: SourceBasis,
        work_size: [u32; 2],
        underlay: [u8; 3],
    ) -> Self {
        Self {
            source,
            basis,
            work_size,
            period_s: limits::PERIOD.default,
            underlay,
            layers: Vec::new(),
            freeze_enabled: true,
            camera_enabled: true,
            freeze: None,
            camera: None,
        }
    }
    pub fn from_draft_json(json: &str, source: LoopAnimSource) -> Result<Self> {
        let result = (|| {
            let _budget = preflight(json, false)?;
            let wire: DocWire =
                serde_json::from_str(json).map_err(|e| ModelError::Json(e.to_string()))?;
            if wire.source.is_some() {
                return Err(invalid("作業中の構成には素材の欄を持てません"));
            }
            let doc = wire.document(source);
            doc.validate()?;
            Ok(doc)
        })();
        if let Err(e) = &result {
            log::warn!("loop animation draft rejected: {e}");
        }
        result
    }
    pub fn to_draft_json(&self) -> Result<String> {
        self.validate()?;
        #[derive(Serialize)]
        struct Draft<'a> {
            basis: SourceBasis,
            work_size: [u32; 2],
            period_s: f32,
            underlay: [u8; 3],
            layers: &'a [LoopAnimLayer],
            freeze_enabled: bool,
            camera_enabled: bool,
            freeze: &'a Option<AnimMask>,
            camera: Option<CameraMotion>,
        }
        checked_json(&Draft {
            basis: self.basis,
            work_size: self.work_size,
            period_s: self.period_s,
            underlay: self.underlay,
            layers: &self.layers,
            freeze_enabled: self.freeze_enabled,
            camera_enabled: self.camera_enabled,
            freeze: &self.freeze,
            camera: self.camera,
        })
    }
    pub fn validate(&self) -> Result<()> {
        validate_size(self.work_size)?;
        validate_source(&self.source)?;
        if self.basis.composed_size.contains(&0) {
            return Err(invalid("素材の寸法が0です"));
        }
        range(self.period_s, limits::PERIOD, "1ループの秒数")?;
        if self.layers.len() > limits::MAX_LAYERS {
            return Err(invalid("効果が8層を超えています"));
        }
        let mut ids = HashSet::new();
        for layer in &self.layers {
            if !ids.insert(layer.id) {
                return Err(invalid("効果のIDが重複しています"));
            }
            if layer.name.chars().count() > limits::MAX_NAME_CHARS {
                return Err(invalid("効果の名前が長すぎます"));
            }
            validate_effect(&layer.effect)?;
            validate_mask(&layer.mask, self.work_size)?;
        }
        if let Some(mask) = &self.freeze {
            validate_mask(mask, self.work_size)?;
        }
        if let Some(camera) = self.camera {
            validate_camera(camera, self.work_size, None)?;
        }
        Ok(())
    }
}

#[allow(dead_code)] // Stage C owns reading and writing output recipes.
impl LoopAnimRecipe {
    pub fn from_json(json: &str) -> Result<Self> {
        let result = (|| {
            let _budget = preflight(json, true)?;
            let wire: RecipeWire =
                serde_json::from_str(json).map_err(|e| ModelError::Json(e.to_string()))?;
            let source = wire
                .doc
                .source
                .clone()
                .ok_or_else(|| invalid("素材の欄がありません"))?;
            let recipe = Self {
                v: wire.v,
                doc: wire.doc.document(source),
                export: wire.export,
            };
            recipe.validate()?;
            Ok(recipe)
        })();
        if let Err(e) = &result {
            log::warn!("loop animation recipe rejected: {e}");
        }
        result
    }
    pub fn to_json(&self) -> Result<String> {
        self.validate()?;
        checked_json(self)
    }
    pub fn validate(&self) -> Result<()> {
        if self.v != 1 {
            return Err(invalid("構成の版に対応していません"));
        }
        self.doc.validate()?;
        self.export.validate(&self.doc)
    }
}

fn checked_json(value: &impl Serialize) -> Result<String> {
    // Stop serialization at the limit as well: don't first allocate an unbounded JSON string.
    struct Limited(Vec<u8>);
    impl std::io::Write for Limited {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if self.0.len().saturating_add(bytes.len()) > limits::MAX_JSON_BYTES {
                return Err(std::io::Error::other("loop animation JSON limit"));
            }
            self.0.extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut writer = Limited(Vec::new());
    serde_json::to_writer(&mut writer, value).map_err(|e| {
        if e.is_io() {
            ModelError::TooLarge
        } else {
            ModelError::Json(e.to_string())
        }
    })?;
    String::from_utf8(writer.0).map_err(|e| ModelError::Json(e.to_string()))
}

fn validate_source(source: &LoopAnimSource) -> Result<()> {
    fn absolute(path: &Path) -> Result<()> {
        if path.is_absolute() {
            Ok(())
        } else {
            Err(invalid("素材は絶対パスで指定してください"))
        }
    }
    match &source.source {
        CombineSourceRef::File { path } => absolute(path)?,
        CombineSourceRef::ZipEntry {
            zip_path,
            entry_name,
        } => {
            absolute(zip_path)?;
            if entry_name.is_empty() {
                return Err(invalid("書庫内の画像名が空です"));
            }
        }
        CombineSourceRef::PdfPage { pdf_path, .. } => absolute(pdf_path)?,
    }
    if let Some(size) = source.annotation_space {
        if size.contains(&0) {
            return Err(invalid("注釈の基準寸法が0です"));
        }
    }
    if let Some(identity) = &source.composition_identity {
        match identity {
            PageIdentity::Image { path } => absolute(Path::new(path))?,
            PageIdentity::Archive {
                container,
                entry_name,
            } => {
                absolute(Path::new(container))?;
                if entry_name.is_empty() {
                    return Err(invalid("論理的な画像名が空です"));
                }
            }
            PageIdentity::Document { container, .. } => absolute(Path::new(container))?,
        }
    }
    Ok(())
}

fn validate_paths(paths: &[Vec<[f32; 2]>], max: usize) -> Result<()> {
    if paths.len() > max {
        return Err(invalid("線の数が上限を超えています"));
    }
    // Empty means the user has just added the effect and has not drawn its first path yet.
    for path in paths {
        if !(limits::MIN_PATH_POINTS..=limits::MAX_PATH_POINTS).contains(&path.len()) {
            return Err(invalid("折れ線の点の数が範囲外です"));
        }
        for &p in path {
            point(p)?;
        }
    }
    Ok(())
}

fn validate_effect(effect: &LoopAnimEffect) -> Result<()> {
    use limits::*;
    range(effect.cycles() as f32, CYCLES, "速さの回数")?;
    match effect {
        LoopAnimEffect::LineBoil(p) => {
            range(p.strength, BOIL_STRENGTH, "強さ")?;
            range(p.grain, BOIL_GRAIN, "粒の大きさ")?;
            range(p.drawings as f32, BOIL_DRAWINGS, "描き直しの枚数")?;
            range(p.rate, BOIL_RATE, "切り替えの速さ")?;
        }
        LoopAnimEffect::Jiggle(p) => range(p.strength, JIGGLE_STRENGTH, "強さ")?,
        LoopAnimEffect::Sway(p) => {
            validate_paths(&p.roots, MAX_ROOT_PATHS)?;
            range(p.strength, SWAY_STRENGTH, "強さ")?;
            range(p.wavelength, SWAY_WAVELENGTH, "波の長さ")?;
            range(p.bend, SWAY_BEND, "しなり")?;
            if let SwayDirection::Angle(a) = p.direction {
                range(a, ANGLE, "向き")?;
            }
        }
        LoopAnimEffect::Turbulence(p) => {
            range(p.strength, TURBULENCE_STRENGTH, "強さ")?;
            range(p.grain, TURBULENCE_GRAIN, "粒の大きさ")?;
            range(p.time_radius, TIME_RADIUS, "時間の粗さ")?;
        }
        LoopAnimEffect::Ripple(p) => {
            if p.centers.is_empty() || p.centers.len() > MAX_CENTERS {
                return Err(invalid("波紋の中心の数が範囲外です"));
            }
            for &c in &p.centers {
                point(c)?;
            }
            range(p.strength, RIPPLE_STRENGTH, "強さ")?;
            range(p.wavelength, RIPPLE_WAVELENGTH, "波の長さ")?;
            range(p.radius, RIPPLE_RADIUS, "半径")?;
        }
        LoopAnimEffect::Flow(p) => {
            validate_paths(&p.paths, MAX_FLOW_PATHS)?;
            range(p.distance, FLOW_DISTANCE, "流れる距離")?;
        }
        LoopAnimEffect::Flicker(p) => range(p.strength, FLICKER_STRENGTH, "強さ")?,
        LoopAnimEffect::Sparkle(p) => {
            range(p.grain, SPARKLE_GRAIN, "格子の大きさ")?;
            range(p.threshold, SPARKLE_THRESHOLD, "明るさの閾値")?;
            range(p.strength, SPARKLE_STRENGTH, "強さ")?;
            range(p.length, SPARKLE_LENGTH, "光の長さ")?;
        }
        LoopAnimEffect::LightSweep(p) => {
            range(p.angle, ANGLE, "向き")?;
            range(p.width, SWEEP_WIDTH, "帯の幅")?;
            range(p.softness, SWEEP_SOFTNESS, "柔らかさ")?;
            range(p.strength, SWEEP_STRENGTH, "強さ")?;
        }
        LoopAnimEffect::HueCycle(p) => range(p.amount, HUE_AMOUNT, "回す量")?,
        LoopAnimEffect::Particles(p) => {
            range(p.density, PARTICLE_DENSITY, "密度")?;
            range(p.size, PARTICLE_SIZE, "大きさ")?;
            range(p.distance, PARTICLE_DISTANCE, "進む距離")?;
            range(p.angle, ANGLE, "向き")?;
            range(p.sway, PARTICLE_SWAY, "揺れ")?;
            range(p.opacity, PARTICLE_OPACITY, "不透明度")?;
        }
    }
    Ok(())
}

fn validate_mask(mask: &AnimMask, size: [u32; 2]) -> Result<()> {
    range(mask.expand_px, limits::MASK_EXPAND, "マスクの拡張")?;
    range(mask.feather_px, limits::MASK_FEATHER, "マスクのぼかし")?;
    let (w, h) = (size[0] as usize, size[1] as usize);
    let alpha = |width: usize, height: usize, values: &[f32]| -> Result<()> {
        if width != w || height != h || values.len() != w * h {
            return Err(invalid("マスクの配列と作業の寸法が一致しません"));
        }
        for &value in values {
            range(value, limits::UNIT, "マスクの画素")?;
        }
        Ok(())
    };
    let raster = |r: &RasterVectorMask| -> Result<()> {
        alpha(r.width, r.height, &r.alpha)?;
        for s in &r.shapes {
            validate_shape(*s)?;
        }
        Ok(())
    };
    match &mask.source {
        LocalMask::Full => {}
        LocalMask::Raster(r) => alpha(r.width, r.height, &r.alpha)?,
        LocalMask::RasterVector(r) => raster(r)?,
        LocalMask::Subject(s) => {
            alpha(s.width, s.height, &s.alpha)?;
            if let Some(a) = &s.source_alpha {
                alpha(s.width, s.height, a)?;
            }
            range(s.refinement.threshold, limits::UNIT, "被写体の閾値")?;
            if s.refinement.expand_px.unsigned_abs() > limits::MAX_WORK_EDGE
                || !(0..=limits::MAX_WORK_EDGE as i32).contains(&s.refinement.feather_px)
            {
                return Err(invalid("被写体の調整が範囲外です"));
            }
        }
        LocalMask::Segmentation(s) => {
            if s.width != w
                || s.height != h
                || s.labels.len() != w * h
                || s.selected.is_empty()
                || s.selected.len() > w * h + 1
                || s.labels.iter().any(|&v| v as usize >= s.selected.len())
            {
                return Err(invalid("領域の配列が無効です"));
            }
        }
        LocalMask::LinearGradient(g) => {
            point(g.start)?;
            point(g.end)?;
        }
        LocalMask::RadialGradient(g) => {
            point(g.center)?;
            for r in [
                g.inner_radius,
                g.inner_radius_y,
                g.outer_radius,
                g.outer_radius_y,
            ] {
                range(r, limits::UNIT, "円形の半径")?;
            }
            if g.inner_radius > g.outer_radius || g.inner_radius_y > g.outer_radius_y {
                return Err(invalid("円形の内側と外側が逆です"));
            }
        }
        LocalMask::LumaRange(r) => {
            for v in [r.min, r.max, r.feather] {
                range(v, limits::UNIT, "輝度の範囲")?;
            }
            if r.min > r.max {
                return Err(invalid("輝度の下限と上限が逆です"));
            }
        }
        LocalMask::ColorRange(r) => {
            range(r.tolerance, limits::UNIT, "色の許容範囲")?;
            range(r.feather, limits::UNIT, "色のぼかし")?;
        }
    }
    for r in [&mask.manual_override.add, &mask.manual_override.subtract]
        .into_iter()
        .flatten()
    {
        raster(r)?;
    }
    Ok(())
}

fn validate_shape(shape: MaskShape) -> Result<()> {
    // Existing vector tools may move/resize a pixel-space object beyond the
    // canvas. Only the new normalized coordinates have the 0..1 constraint.
    let coordinate = |p: [f32; 2]| -> Result<()> {
        if p.iter().all(|v| v.is_finite()) {
            Ok(())
        } else {
            Err(invalid("図形の画素座標が非有限です"))
        }
    };
    let length = |v: f32| -> Result<()> {
        if v.is_finite() && v >= 0.0 {
            Ok(())
        } else {
            Err(invalid("図形の長さが無効です"))
        }
    };
    match shape {
        MaskShape::Line {
            p0, p1, thickness, ..
        } => {
            coordinate(p0)?;
            coordinate(p1)?;
            length(thickness)?;
        }
        MaskShape::Rect {
            center,
            half_w,
            half_h,
            rotation_rad,
            ..
        } => {
            coordinate(center)?;
            length(half_w)?;
            length(half_h)?;
            if !rotation_rad.is_finite() {
                return Err(invalid("図形の角度が非有限です"));
            }
        }
        MaskShape::Ellipse {
            center,
            rx,
            ry,
            rotation_rad,
            ..
        } => {
            coordinate(center)?;
            length(rx)?;
            length(ry)?;
            if !rotation_rad.is_finite() {
                return Err(invalid("図形の角度が非有限です"));
            }
        }
    }
    Ok(())
}

fn validate_camera(
    camera: CameraMotion,
    size: [u32; 2],
    aspect: Option<AspectRatio>,
) -> Result<()> {
    if aspect.is_some_and(|aspect| aspect != camera.aspect) {
        return Err(invalid("カメラの枠の縦横比が一致しません"));
    }
    for pose in [camera.start, camera.middle] {
        range(pose.zoom, limits::CAMERA_ZOOM, "カメラの拡大率")?;
        point(pose.center)?;
        if pose != pose.constrained(size, camera.aspect) {
            return Err(invalid("カメラの中心が枠を画像の外へ出しています"));
        }
        let frame = camera_frame(size, camera.aspect, pose);
        point(frame.min)?;
        point(frame.max)?;
        if frame.size().iter().any(|&v| v <= 0.) {
            return Err(invalid("カメラの枠の面積が0です"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use local_adjust_core::{MaskAlpha, RasterMask, SubjectMask};

    fn source() -> LoopAnimSource {
        LoopAnimSource {
            source: CombineSourceRef::File {
                path: std::env::temp_dir().join("loop-anim-model-fixture.png"),
            },
            composition_identity: None,
            annotation_space: None,
        }
    }
    fn doc() -> LoopAnimDoc {
        LoopAnimDoc::new(
            source(),
            SourceBasis {
                composed_size: [8, 8],
                composed_hash: 7,
            },
            [8, 8],
            [20, 30, 40],
        )
    }
    fn layer(id: u32, effect: LoopAnimEffect) -> LoopAnimLayer {
        LoopAnimLayer {
            id,
            name: effect.kind().label().into(),
            enabled: true,
            effect,
            mask: AnimMask::default(),
        }
    }
    fn recipe(doc: LoopAnimDoc) -> LoopAnimRecipe {
        let mut export = LoopAnimExportOptions::default();
        export.long_edge = export.long_edge_candidates(&doc)[0];
        LoopAnimRecipe { v: 1, doc, export }
    }
    fn raw_recipe(value: &LoopAnimRecipe) -> String {
        serde_json::to_string(value).unwrap()
    }

    #[test]
    fn jiggle_kind_selects_formula_defaults_and_axis_free_json() {
        let bounce = JiggleParams::new(JiggleKind::Bounce);
        let breath = JiggleParams::new(JiggleKind::Breath);
        assert_eq!(breath.cycles, 1);
        assert!(breath.strength < bounce.strength);
        for kind in [JiggleKind::Bounce, JiggleKind::Soft, JiggleKind::Breath] {
            let mut params = JiggleParams::new(JiggleKind::Bounce);
            params.anchor = AnchorSide::Left;
            params.select_kind(kind);
            assert_eq!(params.anchor, AnchorSide::Left);
            assert_eq!(params.kind.is_horizontal(), kind == JiggleKind::Soft);
            assert!(limits::JIGGLE_STRENGTH.contains(params.strength));
            assert!(limits::CYCLES.contains(params.cycles as f32));
            let mut document = doc();
            document
                .layers
                .push(layer(1, LoopAnimEffect::Jiggle(params)));
            let recipe = recipe(document);
            let json = recipe.to_json().unwrap();
            assert!(!json.contains("\"axis\""));
            let restored = LoopAnimRecipe::from_json(&json).unwrap();
            assert_eq!(restored.doc, recipe.doc);
            // This format is unreleased: the removed independent direction is
            // rejected rather than silently overriding the selected kind.
            let mut old: serde_json::Value = serde_json::from_str(&json).unwrap();
            old["doc"]["layers"][0]["effect"]["Jiggle"]["axis"] = "Vertical".into();
            assert!(LoopAnimRecipe::from_json(&old.to_string()).is_err());
        }
    }

    #[test]
    fn quantized_recipe_and_source_free_draft_are_stable() {
        let mut doc = doc();
        for (id, kind) in EffectKind::ALL
            .into_iter()
            .take(limits::MAX_LAYERS)
            .enumerate()
        {
            doc.layers.push(layer(id as u32, kind.effect()));
        }
        let values: Vec<f32> = (0..64).map(|i| i as f32 / 63.0).collect();
        doc.layers[0].mask.source = LocalMask::Raster(RasterMask {
            width: 8,
            height: 8,
            alpha: MaskAlpha::new(values.clone()),
        });
        let recipe = recipe(doc);
        let json = recipe.to_json().unwrap();
        let restored = LoopAnimRecipe::from_json(&json).unwrap();
        assert_eq!(json, restored.to_json().unwrap());
        let LocalMask::Raster(mask) = &restored.doc.layers[0].mask.source else {
            panic!("raster lost");
        };
        for (before, after) in values.iter().zip(mask.alpha.iter()) {
            assert!((before - after).abs() <= 0.5 / 255.0 + f32::EPSILON);
        }
        let draft = restored.doc.to_draft_json().unwrap();
        assert!(!draft.contains("loop-anim-model-fixture.png"));
        let draft_doc = LoopAnimDoc::from_draft_json(&draft, source()).unwrap();
        assert_eq!(draft_doc.to_draft_json().unwrap(), draft);
        assert!(
            LoopAnimDoc::from_draft_json(&serde_json::to_string(&restored.doc).unwrap(), source())
                .is_err()
        );
    }

    #[test]
    fn every_effect_default_and_stage_d_choices_roundtrip_through_checked_readers() {
        for kind in EffectKind::ALL {
            let effect = kind.effect();
            assert_eq!(effect.kind(), kind);
            validate_effect(&effect).unwrap();
            let mut doc = doc();
            doc.layers.push(layer(1, effect));
            let recipe = recipe(doc);
            let json = recipe.to_json().unwrap();
            let restored = LoopAnimRecipe::from_json(&json).unwrap();
            assert_eq!(restored.doc, recipe.doc);
            assert_eq!(restored.to_json().unwrap(), json);
            let draft = restored.doc.to_draft_json().unwrap();
            assert_eq!(
                LoopAnimDoc::from_draft_json(&draft, source())
                    .unwrap()
                    .to_draft_json()
                    .unwrap(),
                draft
            );
        }
        let mut variants = Vec::new();
        for waveform in [FlickerWaveform::Sine, FlickerWaveform::Pulse] {
            let LoopAnimEffect::Flicker(mut p) = EffectKind::Flicker.effect() else {
                unreachable!()
            };
            p.waveform = waveform;
            variants.push(LoopAnimEffect::Flicker(p));
        }
        for color in [SparkleColor::White, SparkleColor::Source] {
            let LoopAnimEffect::Sparkle(mut p) = EffectKind::Sparkle.effect() else {
                unreachable!()
            };
            p.color = color;
            p.seed = u32::MAX;
            variants.push(LoopAnimEffect::Sparkle(p));
        }
        for blend in [LightSweepBlend::Add, LightSweepBlend::Screen] {
            let LoopAnimEffect::LightSweep(mut p) = EffectKind::LightSweep.effect() else {
                unreachable!()
            };
            p.blend = blend;
            p.color = [0, 128, 255];
            variants.push(LoopAnimEffect::LightSweep(p));
        }
        for mode in [HueCycleMode::Oscillate, HueCycleMode::Full] {
            for preserve_saturation in [false, true] {
                let LoopAnimEffect::HueCycle(mut p) = EffectKind::HueCycle.effect() else {
                    unreachable!()
                };
                p.mode = mode;
                p.preserve_saturation = preserve_saturation;
                variants.push(LoopAnimEffect::HueCycle(p));
            }
        }
        for kind in [ParticleKind::Rain, ParticleKind::Snow, ParticleKind::Light] {
            let LoopAnimEffect::Particles(mut p) = EffectKind::Particles.effect() else {
                unreachable!()
            };
            p.kind = kind;
            p.seed = u32::MAX;
            variants.push(LoopAnimEffect::Particles(p));
        }
        for effect in variants {
            let mut document = doc();
            document.layers.push(layer(1, effect));
            let json = document.to_draft_json().unwrap();
            assert_eq!(
                LoopAnimDoc::from_draft_json(&json, source()).unwrap(),
                document
            );
        }
    }

    #[test]
    fn stage_d_ranges_cycles_and_sparkle_support_are_checked() {
        // Check every new floating-point field through the actual JSON boundary,
        // both inclusive ends and invalid/out-of-range/nonfinite inputs.
        let fields: &[(EffectKind, &str, ParamRange)] = &[
            (EffectKind::Flicker, "strength", limits::FLICKER_STRENGTH),
            (EffectKind::Sparkle, "grain", limits::SPARKLE_GRAIN),
            (EffectKind::Sparkle, "threshold", limits::SPARKLE_THRESHOLD),
            (EffectKind::Sparkle, "strength", limits::SPARKLE_STRENGTH),
            (EffectKind::Sparkle, "length", limits::SPARKLE_LENGTH),
            (EffectKind::LightSweep, "angle", limits::ANGLE),
            (EffectKind::LightSweep, "width", limits::SWEEP_WIDTH),
            (EffectKind::LightSweep, "softness", limits::SWEEP_SOFTNESS),
            (EffectKind::LightSweep, "strength", limits::SWEEP_STRENGTH),
            (EffectKind::HueCycle, "amount", limits::HUE_AMOUNT),
            (EffectKind::Particles, "density", limits::PARTICLE_DENSITY),
            (EffectKind::Particles, "size", limits::PARTICLE_SIZE),
            (EffectKind::Particles, "distance", limits::PARTICLE_DISTANCE),
            (EffectKind::Particles, "angle", limits::ANGLE),
            (EffectKind::Particles, "sway", limits::PARTICLE_SWAY),
            (EffectKind::Particles, "opacity", limits::PARTICLE_OPACITY),
        ];
        for &(kind, field, bounds) in fields {
            let mut document = doc();
            document.layers.push(layer(1, kind.effect()));
            let baseline: serde_json::Value =
                serde_json::from_str(&document.to_draft_json().unwrap()).unwrap();
            let tag = format!("{kind:?}");
            for (value, valid) in [
                (bounds.min, true),
                (bounds.max, true),
                (bounds.min - 0.01, false),
                (bounds.max + 0.01, false),
                (f32::NAN, false),
                (f32::INFINITY, false),
            ] {
                let mut json = baseline.clone();
                json["layers"][0]["effect"][&tag][field] = serde_json::json!(value);
                assert_eq!(
                    LoopAnimDoc::from_draft_json(&json.to_string(), source()).is_ok(),
                    valid,
                    "{kind:?}.{field}={value}"
                );
            }
        }
        for kind in [
            EffectKind::Flicker,
            EffectKind::Sparkle,
            EffectKind::LightSweep,
            EffectKind::HueCycle,
            EffectKind::Particles,
        ] {
            let mut document = doc();
            document.layers.push(layer(1, kind.effect()));
            let json = document.to_draft_json().unwrap();
            let baseline: serde_json::Value = serde_json::from_str(&json).unwrap();
            for cycles in [0, 1, 16, 17] {
                let mut json = baseline.clone();
                json["layers"][0]["effect"][format!("{kind:?}")]["cycles"] = cycles.into();
                assert_eq!(
                    LoopAnimDoc::from_draft_json(&json.to_string(), source()).is_ok(),
                    (1..=16).contains(&cycles)
                );
            }
        }
    }

    #[test]
    fn stage_d_sparkle_checked_json_preserves_requested_length_above_grain() {
        let mut document = doc();
        let LoopAnimEffect::Sparkle(mut p) = EffectKind::Sparkle.effect() else {
            unreachable!()
        };
        p.grain = limits::SPARKLE_GRAIN.min;
        p.length = limits::SPARKLE_LENGTH.max;
        document.layers.push(layer(1, LoopAnimEffect::Sparkle(p)));
        let json = document.to_draft_json().unwrap();
        let decoded = LoopAnimDoc::from_draft_json(&json, source()).unwrap();
        assert_eq!(decoded.layers, document.layers);
    }

    #[test]
    fn all_nine_masks_with_four_planes_fit_document_budget() {
        let mut doc = doc();
        let mask = AnimMask {
            source: LocalMask::Subject(SubjectMask::empty(8, 8)),
            manual_override: ManualMaskOverride {
                add: Some(RasterVectorMask::empty(8, 8)),
                subtract: Some(RasterVectorMask::empty(8, 8)),
            },
            ..AnimMask::default()
        };
        for id in 0..limits::MAX_LAYERS {
            let mut item = layer(id as u32, EffectKind::Turbulence.effect());
            item.mask = mask.clone();
            doc.layers.push(item);
        }
        doc.freeze = Some(mask);
        let json = recipe(doc).to_json().unwrap();
        assert!(LoopAnimRecipe::from_json(&json).is_ok());
        assert_eq!(
            local_adjust_core::mask_codec::DocumentBudget::remaining(),
            None
        );
    }

    #[test]
    fn preflight_bounds_bytes_size_layers_and_decoded_planes() {
        let too_big = " ".repeat(limits::MAX_JSON_BYTES + 1);
        assert_eq!(
            LoopAnimRecipe::from_json(&too_big),
            Err(ModelError::TooLarge)
        );
        let mut bad = recipe(doc());
        bad.doc.work_size = [0, 2561];
        assert!(LoopAnimRecipe::from_json(&raw_recipe(&bad)).is_err());
        bad.doc.work_size = [1, 1];
        for id in 0..9 {
            bad.doc.layers.push(layer(id, EffectKind::Flow.effect()));
        }
        assert!(LoopAnimRecipe::from_json(&raw_recipe(&bad)).is_err());
        let mut bad = recipe(doc());
        bad.doc.work_size = [1, 1];
        bad.doc
            .layers
            .push(layer(1, EffectKind::Turbulence.effect()));
        bad.doc.layers[0].mask.source = LocalMask::Raster(RasterMask::empty(8, 8));
        let error = LoopAnimRecipe::from_json(&raw_recipe(&bad))
            .unwrap_err()
            .to_string();
        assert!(error.contains("document's masks"), "{error}");
        assert_eq!(
            local_adjust_core::mask_codec::DocumentBudget::remaining(),
            None
        );
    }

    #[test]
    fn checked_readers_reject_version_paths_and_semantic_ranges() {
        let mut bad = recipe(doc());
        bad.v = 2;
        assert!(LoopAnimRecipe::from_json(&raw_recipe(&bad)).is_err());
        bad.v = 1;
        bad.doc.source.source = CombineSourceRef::File {
            path: "relative.png".into(),
        };
        assert!(LoopAnimRecipe::from_json(&raw_recipe(&bad)).is_err());
        bad.doc.source = source();
        bad.doc.period_s = 10.1;
        assert!(LoopAnimRecipe::from_json(&raw_recipe(&bad)).is_err());
        bad.doc.period_s = f32::NAN;
        assert!(bad.to_json().is_err());
        assert!(LoopAnimRecipe::from_json(&raw_recipe(&bad)).is_err());
        bad.doc.period_s = 3.0;
        bad.doc.layers.push(layer(
            1,
            LoopAnimEffect::Flow(FlowParams {
                paths: vec![vec![[0.0, 0.0], [1.0, 1.0]]; 17],
                distance: limits::FLOW_DISTANCE.default,
                blend: FlowBlend::Patchy,
                cycles: 1,
                seed: 1,
            }),
        ));
        assert!(LoopAnimRecipe::from_json(&raw_recipe(&bad)).is_err());
        bad.doc.layers[0].effect = LoopAnimEffect::Ripple(RippleParams {
            centers: vec![[1.1, 0.5]],
            strength: limits::RIPPLE_STRENGTH.default,
            wavelength: limits::RIPPLE_WAVELENGTH.default,
            radius: limits::RIPPLE_RADIUS.default,
            cycles: 16,
        });
        assert!(LoopAnimRecipe::from_json(&raw_recipe(&bad)).is_err());
        bad.doc.layers[0].effect = EffectKind::Jiggle.effect();
        bad.doc.layers[0].mask.manual_override.add = Some(RasterVectorMask::empty(7, 8));
        assert!(LoopAnimRecipe::from_json(&raw_recipe(&bad)).is_err());
    }

    #[test]
    fn masks_validate_all_sources_and_override_values() {
        let size = [8, 8];
        let mut mask = AnimMask::default();
        let mut raster = RasterVectorMask::empty(8, 8);
        raster.alpha_mut()[3] = f32::INFINITY;
        mask.manual_override.subtract = Some(raster);
        assert!(validate_mask(&mask, size).is_err());
        mask.manual_override = ManualMaskOverride::default();
        mask.source = LocalMask::Segmentation(local_adjust_core::RegionMask {
            width: 8,
            height: 8,
            labels: local_adjust_core::MaskLabels::new(vec![2; 64]),
            selected: vec![false, true],
        });
        assert!(validate_mask(&mask, size).is_err());
        mask.source = LocalMask::LinearGradient(local_adjust_core::LinearGradientMask {
            initialized: true,
            start: [0.0, f32::NAN],
            end: [1.0, 1.0],
        });
        assert!(validate_mask(&mask, size).is_err());
        mask.source = LocalMask::Subject(SubjectMask::empty(8, 8));
        if let LocalMask::Subject(s) = &mut mask.source {
            s.source_alpha = Some(MaskAlpha::new(vec![0.0; 63]));
        }
        assert!(validate_mask(&mask, size).is_err());
    }

    #[test]
    fn pixel_space_shapes_keep_existing_off_canvas_semantics() {
        let shape = MaskShape::Rect {
            op: local_adjust_core::ShapeOp::Add,
            center: [-20.0, 100.0],
            half_w: 3000.0,
            half_h: 2.0,
            rotation_rad: 10.0,
        };
        assert!(validate_shape(shape).is_ok());
        let negative = MaskShape::Line {
            op: local_adjust_core::ShapeOp::Add,
            kind: local_adjust_core::LineKind::Diagonal,
            p0: [0.0, 0.0],
            p1: [1.0, 1.0],
            thickness: -1.0,
        };
        assert!(validate_shape(negative).is_err());
    }

    #[test]
    fn effect_paths_cycles_and_layer_identity_are_bounded() {
        let valid = vec![vec![[0.0, 1.0]; limits::MAX_PATH_POINTS]; limits::MAX_FLOW_PATHS];
        assert!(validate_paths(&valid, limits::MAX_FLOW_PATHS).is_ok());
        for path in [
            vec![[0.0, 0.0]],
            vec![[0.0, 0.0]; limits::MAX_PATH_POINTS + 1],
            vec![[f32::NAN, 0.0]; 2],
        ] {
            assert!(validate_paths(&[path], limits::MAX_FLOW_PATHS).is_err());
        }
        for cycles in [0, 17, u32::MAX] {
            let mut effect = EffectKind::Turbulence.effect();
            if let LoopAnimEffect::Turbulence(p) = &mut effect {
                p.cycles = cycles;
            }
            assert!(validate_effect(&effect).is_err());
        }
        let mut doc = doc();
        doc.layers = vec![
            layer(1, EffectKind::Jiggle.effect()),
            layer(1, EffectKind::Turbulence.effect()),
        ];
        assert!(doc.validate().is_err());
        doc.layers.pop();
        doc.layers[0].name = "あ".repeat(limits::MAX_NAME_CHARS);
        assert!(doc.validate().is_ok());
        doc.layers[0].name.push('あ');
        assert!(doc.validate().is_err());
    }

    #[test]
    fn limited_writer_returns_typed_size_error() {
        assert_eq!(
            checked_json(&"a".repeat(limits::MAX_JSON_BYTES)),
            Err(ModelError::TooLarge)
        );
    }

    #[test]
    fn export_defaults_and_duration_limits_use_actual_frame_period() {
        let mut doc = doc();
        doc.period_s = 1.1;
        let mut options =
            LoopAnimExportOptions::for_document(&doc, ExportFormat::Mp4, AspectRatio::Source);
        assert_eq!(options.repeats, 3);
        assert_eq!(options.long_edge, 8);
        assert!(options.validate(&doc).is_ok());
        options.repeats = 128;
        assert!(options.validate(&doc).is_err());
        options.format = ExportFormat::Gif;
        assert!(options.validate(&doc).is_err());
        options.repeats = 1;
        assert!(options.validate(&doc).is_ok());
        options.gif_delay_cs = 3;
        assert!(options.validate(&doc).is_err());
    }

    #[test]
    fn camera_parameters_own_the_export_aspect_and_reject_old_rectangles() {
        let mut document = doc();
        document.camera = Some(CameraMotion::new(AspectRatio::Wide));
        let mut saved = recipe(document.clone());
        saved.export.aspect = AspectRatio::Square;
        assert!(saved.to_json().is_err());
        assert!(LoopAnimRecipe::from_json(&raw_recipe(&saved)).is_err());
        let baseline: serde_json::Value =
            serde_json::from_str(&document.to_draft_json().unwrap()).unwrap();
        for pose in [
            serde_json::json!({"zoom": 1.31, "center": [0.5,0.5]}),
            serde_json::json!({"zoom":1.,"center":[-0.1,0.5]}),
            serde_json::json!({"zoom":1.,"center":[0.,0.]}),
            serde_json::json!({"zoom":null,"center":[0.5,0.5]}),
            serde_json::json!({"min":[0.,0.],"max":[1.,1.]}),
        ] {
            let mut bad = baseline.clone();
            bad["camera"]["start"] = pose;
            assert!(
                LoopAnimDoc::from_draft_json(&bad.to_string(), document.source.clone()).is_err()
            );
            let mut output: serde_json::Value = serde_json::from_str(&raw_recipe(&saved)).unwrap();
            output["export"]["aspect"] = serde_json::json!("Wide");
            output["doc"]["camera"]["start"] = bad["camera"]["start"].clone();
            assert!(LoopAnimRecipe::from_json(&output.to_string()).is_err());
        }
        let mut old = baseline.clone();
        old["camera"] = serde_json::json!({"start":{"min":[0.,0.],"max":[1.,1.]},"middle":{"min":[0.,0.],"max":[1.,1.]}});
        assert!(LoopAnimDoc::from_draft_json(&old.to_string(), document.source.clone()).is_err());
        let mut output: serde_json::Value = serde_json::from_str(&raw_recipe(&saved)).unwrap();
        output["export"]["aspect"] = serde_json::json!("Wide");
        output["doc"]["camera"] = old["camera"].clone();
        assert!(LoopAnimRecipe::from_json(&output.to_string()).is_err());
        let mut unknown = baseline;
        unknown["camera"]["aspect"] = serde_json::json!("Unknown");
        assert!(LoopAnimDoc::from_draft_json(&unknown.to_string(), document.source).is_err());
    }
    #[test]
    fn camera_export_integer_boundary_candidates_do_not_depend_on_center() {
        for (size, aspect, zoom, expected) in [
            ([1600, 900], AspectRatio::Source, 1.25, 1280),
            ([2559, 1080], AspectRatio::Wide, 1., 1920),
            ([2400, 720], AspectRatio::Wide, 1., 1280),
        ] {
            for x in [0.4, 0.5, 1.] {
                let mut doc = doc();
                doc.work_size = size;
                doc.camera = Some(CameraMotion {
                    aspect,
                    start: CameraPose::default(),
                    middle: CameraPose::new(zoom, [x, 0.5]).constrained(size, aspect),
                });
                let options = LoopAnimExportOptions {
                    aspect,
                    long_edge: expected,
                    ..Default::default()
                };
                assert!(
                    options.long_edge_candidates(&doc).contains(&expected),
                    "{size:?} x={x}"
                );
                assert_eq!(options.available_size(&doc)[0], expected as f32);
                options.validate(&doc).unwrap();
                LoopAnimRecipe {
                    v: 1,
                    doc,
                    export: options,
                }
                .to_json()
                .unwrap();
            }
        }
    }
    #[test]
    fn camera_zoom_f32_integer_boundary_rounding_is_shared_by_size_consumers() {
        for (size, zoom, boundary) in [
            ([1408, 792], 1.1_f32, 1280),
            ([1536, 864], 1.2_f32, 1280),
            ([1188, 660], 1.1_f32, 1080),
            ([1584, 891], 1.2375_f32, 1280),
        ] {
            // Each decimal value is the f32-rounded zoom at this integer
            // boundary. Its next representable value must exclude the boundary,
            // even if its pixel deficit is below a relative error budget (1584 /
            // next_up(1.2375) is ~1279.999926). Compare zoom slots, not deficits.
            for (zoom, accepted) in [(zoom, true), (f32::from_bits(zoom.to_bits() + 1), false)] {
                for x in [0., 0.5, 1.] {
                    let mut doc = doc();
                    doc.work_size = size;
                    doc.camera = Some(CameraMotion {
                        aspect: AspectRatio::Source,
                        start: CameraPose::default(),
                        middle: CameraPose::new(zoom, [x, 0.5])
                            .constrained(size, AspectRatio::Source),
                    });
                    doc.validate().unwrap();
                    let options = LoopAnimExportOptions {
                        aspect: AspectRatio::Source,
                        long_edge: boundary,
                        ..Default::default()
                    };
                    assert_eq!(
                        options.long_edge_candidates(&doc).contains(&boundary),
                        accepted
                    );
                    assert_eq!(options.validate(&doc).is_ok(), accepted);
                    assert_eq!(
                        options.available_size(&doc)[0],
                        (if accepted { boundary } else { boundary - 1 }) as f32
                    );
                    assert_eq!(
                        options.preview_size(&doc)[0],
                        if accepted { boundary } else { boundary - 2 }
                    );
                }
            }
        }
    }
    #[test]
    fn camera_zoom_one_and_no_camera_preserve_integer_size_consumers() {
        for (size, sizes) in [
            (
                [1584, 891],
                [[1584, 891], [1584, 891], [501, 891], [891, 891], [712, 891]],
            ),
            ([2560, 1], [[2560, 1], [1, 1], [0, 1], [1, 1], [0, 1]]),
        ] {
            for (aspect, expected) in [
                AspectRatio::Source,
                AspectRatio::Wide,
                AspectRatio::Portrait,
                AspectRatio::Square,
                AspectRatio::FourFive,
            ]
            .into_iter()
            .zip(sizes)
            {
                for format in [ExportFormat::Mp4, ExportFormat::Gif] {
                    let mut doc = doc();
                    doc.work_size = size;
                    doc.camera = None;
                    let options = LoopAnimExportOptions::for_document(&doc, format, aspect);
                    assert_eq!(options.available_size(&doc), expected.map(|v| v as f32));
                    options.validate(&doc).unwrap();
                    let candidates = options.long_edge_candidates(&doc);
                    let preview = options.preview_size(&doc);
                    doc.camera = Some(CameraMotion::new(aspect));
                    assert_eq!(options.available_size(&doc), expected.map(|v| v as f32));
                    assert_eq!(options.long_edge_candidates(&doc), candidates);
                    assert_eq!(options.preview_size(&doc), preview);
                    options.validate(&doc).unwrap();
                }
            }
        }
    }
    #[test]
    fn camera_preview_size_matches_export_rounding_without_reading_bounds() {
        for format in [ExportFormat::Mp4, ExportFormat::Gif] {
            for x in [0.4, 0.5, 0.6] {
                let mut doc = doc();
                doc.work_size = [10, 5];
                doc.camera = Some(CameraMotion {
                    aspect: AspectRatio::Source,
                    start: CameraPose::new(1.25, [x, 0.5]),
                    middle: CameraPose::new(1.25, [x, 0.5]),
                });
                doc.validate().unwrap();
                let options =
                    LoopAnimExportOptions::for_document(&doc, format, AspectRatio::Source);
                assert_eq!(options.preview_size(&doc), [8, 4]);
                assert_eq!(options.preview_size(&doc), options.canvas_size(&doc));
            }
        }
    }
    #[test]
    fn camera_parameter_validation_accepts_uniform_extreme_crops() {
        for size in [[1, 2560], [2560, 1], [2560, 1440]] {
            for aspect in AspectRatio::ALL {
                for zoom in [1., 1.1, 1.25, 1.3] {
                    for center in [[0., 0.5], [1., 0.5], [0.5, 0.], [0.5, 1.], [0.2, 0.8]] {
                        let camera = CameraMotion {
                            aspect,
                            start: CameraPose::default(),
                            middle: CameraPose::new(zoom, center).constrained(size, aspect),
                        };
                        assert!(validate_camera(camera, size, Some(aspect)).is_ok());
                        assert!(validate_camera(camera, size, None).is_ok());
                    }
                }
            }
        }
    }

    #[test]
    fn camera_export_crop_and_tiny_dimensions_are_checked() {
        let mut doc = doc();
        doc.work_size = [2560, 1440];
        let mut export = LoopAnimExportOptions {
            aspect: AspectRatio::Portrait,
            ..LoopAnimExportOptions::default()
        };
        doc.camera = Some(CameraMotion {
            aspect: export.aspect,
            start: CameraPose::default(),
            middle: CameraPose::new(1.3, [0.5, 0.5]),
        });
        assert_eq!(export.long_edge_candidates(&doc), vec![720, 1080]);
        export.long_edge = 1080;
        assert!(export.validate(&doc).is_ok());
        assert_eq!(export.canvas_size(&doc), [608, 1080]);
        doc.camera.as_mut().unwrap().start.center[0] = -0.1;
        assert!(doc.validate().is_err());
        doc.camera = None;
        doc.work_size = [1, 2560];
        export.aspect = AspectRatio::Source;
        export.long_edge = 720;
        assert_eq!(export.canvas_size(&doc), [2, 720]);
        doc.work_size = [1, 1];
        assert_eq!(export.long_edge_candidates(&doc), vec![1]);
        export.long_edge = 1;
        assert_eq!(export.canvas_size(&doc), [2, 2]);
        export.format = ExportFormat::Gif;
        assert_eq!(export.canvas_size(&doc), [1, 1]);
    }
}

/// Integer N fits exactly when the stored f32 zoom is no greater than the
/// f32-rounded boundary zoom base_edge/N. This uses the knob's own precision,
/// not a pixel tolerance that could also admit the next representable zoom.
/// For validated work sizes <= MAX_WORK_EDGE and zoom >= 1, f32 rounding can
/// move the quotient by much less than one pixel, so only floor+1 needs testing.
fn floor_available_edge(base_edge: f64, zoom: f32) -> u32 {
    let floor = (base_edge / f64::from(zoom)).floor().max(0.) as u32;
    let next = floor + 1;
    if zoom <= (base_edge / f64::from(next)) as f32 {
        next
    } else {
        floor
    }
}

#[allow(dead_code)] // Stage A previews the aspect; encoding settings are used in Stage C.
impl LoopAnimExportOptions {
    pub fn for_document(doc: &LoopAnimDoc, format: ExportFormat, aspect: AspectRatio) -> Self {
        let mut options = Self {
            format,
            aspect,
            ..Self::default()
        };
        let preferred = match format {
            ExportFormat::Mp4 => limits::DEFAULT_MP4_LONG_EDGE,
            ExportFormat::Gif => limits::DEFAULT_GIF_LONG_EDGE,
        };
        let candidates = options.long_edge_candidates(doc);
        options.long_edge = candidates
            .iter()
            .copied()
            .filter(|&v| v <= preferred)
            .next_back()
            .unwrap_or(candidates[0]);
        if format == ExportFormat::Mp4 {
            let period = super::timing::actual_period(doc.period_s, options.effective_fps());
            options.repeats = (limits::MIN_DEFAULT_MP4_SECONDS / period).ceil().max(1.0) as u32;
        }
        options
    }
    pub fn effective_fps(&self) -> f32 {
        match self.format {
            ExportFormat::Mp4 => self.fps as f32,
            ExportFormat::Gif => 100.0 / self.gif_delay_cs.max(1) as f32,
        }
    }
    pub fn validate(&self, doc: &LoopAnimDoc) -> Result<()> {
        if !limits::MP4_FPS.contains(&self.fps)
            || !limits::GIF_DELAYS.contains(&self.gif_delay_cs)
            || self.repeats == 0
        {
            return Err(invalid("書き出しの速さ・繰り返しが無効です"));
        }
        let count = super::timing::frame_count(doc.period_s, self.effective_fps());
        if self.format == ExportFormat::Mp4
            && count as f32 / self.effective_fps() * self.repeats as f32 > limits::MAX_MP4_SECONDS
        {
            return Err(invalid("書き出しが140秒を超えています"));
        }
        if self.format == ExportFormat::Gif && self.repeats != 1 {
            return Err(invalid("GIFは1ループを書き出します"));
        }
        if let Some(camera) = doc.active_camera() {
            validate_camera(camera, doc.work_size, Some(self.aspect))?;
        }
        if !self.long_edge_candidates(doc).contains(&self.long_edge) {
            return Err(invalid("書き出しの長辺が使える寸法ではありません"));
        }
        Ok(())
    }
    fn base_size_pixels(&self, doc: &LoopAnimDoc) -> [f64; 2] {
        let aspect = doc.active_camera().map_or(self.aspect, |c| c.aspect);
        let [w, h] = doc.work_size.map(f64::from);
        match aspect {
            AspectRatio::Source => [w, h],
            _ => {
                let (n, d) = match aspect {
                    AspectRatio::Wide => (16., 9.),
                    AspectRatio::Portrait => (9., 16.),
                    AspectRatio::Square => (1., 1.),
                    AspectRatio::FourFive => (4., 5.),
                    AspectRatio::Source => unreachable!(),
                };
                if w * d > h * n {
                    [h * n / d, h]
                } else {
                    [w, w * d / n]
                }
            }
        }
    }
    pub fn available_size(&self, doc: &LoopAnimDoc) -> [f32; 2] {
        let zoom = doc
            .active_camera()
            .map_or(1., |c| c.start.zoom.max(c.middle.zoom));
        self.base_size_pixels(doc)
            .map(|edge| floor_available_edge(edge, zoom) as f32)
    }
    /// Natural-size framing, using the export aspect, rounding and format rules.
    /// Position/phase cannot change the presentation aspect through bound rounding.
    pub fn preview_size(&self, doc: &LoopAnimDoc) -> [u32; 2] {
        let available = self.available_size(doc);
        let options = Self {
            aspect: doc.active_camera().map_or(self.aspect, |c| c.aspect),
            long_edge: available[0].max(available[1]).max(1.) as u32,
            ..self.clone()
        };
        options.canvas_size(doc)
    }
    pub fn long_edge_candidates(&self, doc: &LoopAnimDoc) -> Vec<u32> {
        let size = self.available_size(doc);
        let max = size[0].max(size[1]).max(1.0) as u32;
        let presets: &[u32] = match self.format {
            ExportFormat::Mp4 => &limits::MP4_LONG_EDGES,
            ExportFormat::Gif => &limits::GIF_LONG_EDGES,
        };
        let mut candidates: Vec<_> = presets.iter().copied().filter(|&v| v <= max).collect();
        if candidates.is_empty() {
            candidates.push(max);
        }
        candidates
    }
    pub fn canvas_size(&self, doc: &LoopAnimDoc) -> [u32; 2] {
        let ratio = self.aspect.ratio(doc.work_size);
        let long = self.long_edge.max(1) as f32;
        let mut size = if ratio >= 1.0 {
            [long.round() as u32, (long / ratio).round() as u32]
        } else {
            [(long * ratio).round() as u32, long.round() as u32]
        };
        for edge in &mut size {
            *edge = match self.format {
                ExportFormat::Mp4 => (*edge / 2 * 2).max(2),
                ExportFormat::Gif => (*edge).max(1),
            };
        }
        size
    }
}
