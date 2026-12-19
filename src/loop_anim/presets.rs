//! Pure built-in compositions. The session owns history and follow-up tools/jobs.

use std::fmt;

use local_adjust_core::{LocalMask, RadialGradientMask, RangeMask, RasterVectorMask};

use super::model::{
    AnimMask, AspectRatio, CameraMotion, CameraPose, EffectKind, JiggleKind, JiggleParams,
    LoopAnimDoc, LoopAnimEffect, LoopAnimLayer, ParticleKind, limits,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresetKind {
    HandDrawn,
    CentralTurbulence,
    BrightGlow,
    Breath,
    SlowZoom,
    WaterSurface,
    Snow,
    Rain,
}

impl PresetKind {
    pub const ALL: [Self; 8] = [
        Self::HandDrawn,
        Self::CentralTurbulence,
        Self::BrightGlow,
        Self::Breath,
        Self::SlowZoom,
        Self::WaterSurface,
        Self::Snow,
        Self::Rain,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::HandDrawn => "手描き風の線",
            Self::CentralTurbulence => "真ん中がゆらめく",
            Self::BrightGlow => "明るい所が光る",
            Self::Breath => "呼吸する",
            Self::SlowZoom => "ゆっくり寄る",
            Self::WaterSurface => "水面のきらめき",
            Self::Snow => "雪が降る",
            Self::Rain => "雨が降る",
        }
    }

    pub fn layer_count(self) -> usize {
        match self {
            Self::SlowZoom => 0,
            Self::BrightGlow | Self::WaterSurface => 2,
            _ => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresetFollowUp {
    None,
    /// App requests subject inference if available, otherwise keeps Full and explains why.
    Subject,
    Brush,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PresetApplication {
    pub doc: LoopAnimDoc,
    /// Camera-only presets leave the current selection intact.
    pub selected_layer: Option<u32>,
    pub follow_up: PresetFollowUp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresetError {
    LayerLimit,
}

impl fmt::Display for PresetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LayerLimit => write!(
                f,
                "効果は{}層までです。プリセットを追加する空きがありません",
                limits::MAX_LAYERS
            ),
        }
    }
}
impl std::error::Error for PresetError {}

/// Accepts an adopted, validated document. Capacity is checked before creating any masks;
/// errors leave its caller's document untouched. The caller records the result as one edit.
pub fn apply_preset(
    doc: &LoopAnimDoc,
    kind: PresetKind,
    aspect: AspectRatio,
) -> Result<PresetApplication, PresetError> {
    if doc.layers.len().saturating_add(kind.layer_count()) > limits::MAX_LAYERS {
        return Err(PresetError::LayerLimit);
    }
    let mut result = PresetApplication {
        doc: doc.clone(),
        selected_layer: None,
        follow_up: PresetFollowUp::None,
    };
    if kind == PresetKind::SlowZoom {
        result.doc.camera_enabled = true;
        result.doc.camera = Some(CameraMotion {
            aspect,
            start: CameraPose::default(),
            middle: CameraPose::new(1.15, [0.5, 0.5]),
        });
        return Ok(result);
    }

    let luma = |min, max, feather_px| AnimMask {
        source: LocalMask::LumaRange(RangeMask {
            min,
            max,
            feather: 0.08,
        }),
        feather_px,
        ..AnimMask::default()
    };
    let mut layers: Vec<(LoopAnimEffect, AnimMask)> = match kind {
        PresetKind::HandDrawn => vec![(EffectKind::LineBoil.effect(), luma(0.0, 0.35, 1.0))],
        PresetKind::CentralTurbulence => {
            let short = doc.work_size[0].min(doc.work_size[1]) as f32;
            let radius = [
                short * 0.4 / doc.work_size[0] as f32,
                short * 0.4 / doc.work_size[1] as f32,
            ];
            vec![(
                EffectKind::Turbulence.effect(),
                AnimMask {
                    source: LocalMask::RadialGradient(RadialGradientMask {
                        initialized: true,
                        center: [0.5, 0.5],
                        inner_radius: radius[0] * 0.25,
                        inner_radius_y: radius[1] * 0.25,
                        outer_radius: radius[0],
                        outer_radius_y: radius[1],
                    }),
                    ..AnimMask::default()
                },
            )]
        }
        PresetKind::BrightGlow => {
            let mut flicker = EffectKind::Flicker.effect();
            if let LoopAnimEffect::Flicker(p) = &mut flicker {
                p.strength = 0.06;
            }
            let mask = luma(0.75, 1.0, limits::MASK_FEATHER.default);
            vec![
                (EffectKind::Sparkle.effect(), mask.clone()),
                (flicker, mask),
            ]
        }
        PresetKind::Breath => {
            result.follow_up = PresetFollowUp::Subject;
            vec![(
                LoopAnimEffect::Jiggle(JiggleParams::new(JiggleKind::Breath)),
                AnimMask::default(),
            )]
        }
        PresetKind::WaterSurface => {
            result.follow_up = PresetFollowUp::Brush;
            // The two initial empty planes share storage until the first edit.
            let mask = AnimMask {
                source: LocalMask::RasterVector(RasterVectorMask::empty(
                    doc.work_size[0] as usize,
                    doc.work_size[1] as usize,
                )),
                ..AnimMask::default()
            };
            vec![
                (EffectKind::Turbulence.effect(), mask.clone()),
                (EffectKind::LightSweep.effect(), mask),
            ]
        }
        PresetKind::Snow | PresetKind::Rain => {
            let mut effect = EffectKind::Particles.effect();
            if let LoopAnimEffect::Particles(p) = &mut effect {
                p.kind = if kind == PresetKind::Snow {
                    ParticleKind::Snow
                } else {
                    ParticleKind::Rain
                };
                if kind == PresetKind::Rain {
                    p.sway = 0.0;
                    p.size = 0.025;
                }
            }
            vec![(effect, AnimMask::default())]
        }
        PresetKind::SlowZoom => unreachable!("camera handled above"),
    };
    let mut additions = Vec::with_capacity(layers.len());
    for (mut effect, mask) in layers.drain(..) {
        // Same stable-ID rule as the ordinary add-effect menu. With at most eight
        // occupied IDs there is always a free ID among these nine candidates.
        let id = (1..=limits::MAX_LAYERS as u32 + 1)
            .find(|id| {
                doc.layers.iter().all(|l| l.id != *id)
                    && additions.iter().all(|l: &LoopAnimLayer| l.id != *id)
            })
            .expect("bounded layers leave a free stable ID");
        match &mut effect {
            LoopAnimEffect::Sparkle(p) => p.seed = id,
            LoopAnimEffect::Particles(p) => p.seed = id,
            _ => {}
        }
        additions.push(LoopAnimLayer {
            id,
            name: if kind.layer_count() == 1 {
                kind.label().into()
            } else {
                format!("{} ({})", kind.label(), effect.kind().label())
            },
            enabled: true,
            effect,
            mask,
        });
    }
    result.selected_layer = additions.first().map(|l| l.id);
    additions.append(&mut result.doc.layers);
    result.doc.layers = additions;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        image_combine::CombineSourceRef,
        loop_anim::model::{LoopAnimExportOptions, LoopAnimSource, SourceBasis},
    };

    fn document() -> LoopAnimDoc {
        LoopAnimDoc::new(
            LoopAnimSource {
                source: CombineSourceRef::File {
                    path: std::env::temp_dir().join("loop-anim-preset.png"),
                },
                composition_identity: None,
                annotation_space: None,
            },
            SourceBasis {
                composed_size: [16, 8],
                composed_hash: 123,
            },
            [16, 8],
            [10, 20, 30],
        )
    }

    #[test]
    fn preset_layer_names_identify_recipe_and_multi_layer_effects() {
        let doc = document();
        let expected: &[&[&str]] = &[
            &["手描き風の線"],
            &["真ん中がゆらめく"],
            &["明るい所が光る (きらめき)", "明るい所が光る (明滅)"],
            &["呼吸する"],
            &[],
            &["水面のきらめき (揺らぎ)", "水面のきらめき (光の走り)"],
            &["雪が降る"],
            &["雨が降る"],
        ];
        for (preset, names) in PresetKind::ALL.into_iter().zip(expected) {
            let applied = apply_preset(&doc, preset, AspectRatio::Source).unwrap();
            let actual: Vec<_> = applied
                .doc
                .layers
                .iter()
                .map(|layer| layer.name.as_str())
                .collect();
            assert_eq!(actual, *names, "{preset:?}");
        }
    }

    #[test]
    fn all_presets_create_valid_documents_and_expected_followups() {
        let doc = document();
        for kind in PresetKind::ALL {
            let applied = apply_preset(&doc, kind, AspectRatio::Source).unwrap();
            applied.doc.validate().unwrap();
            assert_eq!(applied.doc.layers.len(), kind.layer_count());
            assert_eq!(
                applied.follow_up,
                match kind {
                    PresetKind::Breath => PresetFollowUp::Subject,
                    PresetKind::WaterSurface => PresetFollowUp::Brush,
                    _ => PresetFollowUp::None,
                }
            );
            assert_eq!(
                applied.selected_layer,
                applied.doc.layers.first().map(|l| l.id)
            );
            let json = applied.doc.to_draft_json().unwrap();
            let restored = LoopAnimDoc::from_draft_json(&json, doc.source.clone()).unwrap();
            assert_eq!(restored.to_draft_json().unwrap(), json);
        }
        assert!(doc.layers.is_empty());
        assert!(doc.camera.is_none());
    }

    #[test]
    fn preset_prepends_preserves_document_and_allocates_existing_id_gaps() {
        let mut doc = document();
        doc.period_s = 5.0;
        doc.freeze = Some(AnimMask::default());
        for id in [1, 3, u32::MAX] {
            doc.layers.push(LoopAnimLayer {
                id,
                name: "existing".into(),
                enabled: false,
                effect: EffectKind::Flow.effect(),
                mask: AnimMask::default(),
            });
        }
        let old = doc.clone();
        let applied = apply_preset(&doc, PresetKind::BrightGlow, AspectRatio::Source).unwrap();
        assert_eq!(applied.doc.layers[0].id, 2);
        assert_eq!(applied.doc.layers[1].id, 4);
        assert_eq!(&applied.doc.layers[2..], &old.layers);
        let mut without_additions = applied.doc;
        without_additions.layers.drain(..2);
        assert_eq!(without_additions, old);
        assert_eq!(doc, old);
    }

    #[test]
    fn preset_capacity_rejects_whole_composition_and_camera_still_replaces() {
        let mut doc = document();
        for _ in 0..7 {
            doc = apply_preset(&doc, PresetKind::Snow, AspectRatio::Source)
                .unwrap()
                .doc;
        }
        let before = doc.clone();
        assert_eq!(
            apply_preset(&doc, PresetKind::WaterSurface, AspectRatio::Source),
            Err(PresetError::LayerLimit)
        );
        assert_eq!(doc, before);
        doc = apply_preset(&doc, PresetKind::Snow, AspectRatio::Source)
            .unwrap()
            .doc;
        assert_eq!(
            apply_preset(&doc, PresetKind::Snow, AspectRatio::Source),
            Err(PresetError::LayerLimit)
        );
        for aspect in AspectRatio::ALL {
            let first = apply_preset(&doc, PresetKind::SlowZoom, aspect).unwrap();
            let second = apply_preset(&first.doc, PresetKind::SlowZoom, aspect).unwrap();
            assert_eq!(first.doc, second.doc);
            assert_eq!(second.doc.layers, doc.layers);
            assert_eq!(second.selected_layer, None);
            let mut export = LoopAnimExportOptions::default();
            export.aspect = aspect;
            export.long_edge = export.long_edge_candidates(&second.doc)[0];
            export.validate(&second.doc).unwrap();
            let camera = second.doc.camera.unwrap();
            assert_eq!(camera.start, CameraPose::default());
            assert_eq!(camera.aspect, aspect);
            let [start, middle] = camera.frames(doc.work_size);
            for axis in 0..2 {
                assert!((start.size()[axis] / middle.size()[axis] - 1.15).abs() < 1.0e-5);
            }
        }
    }

    #[test]
    fn preset_masks_and_breath_are_the_specified_sources() {
        let doc = document();
        let hand = apply_preset(&doc, PresetKind::HandDrawn, AspectRatio::Source).unwrap();
        assert!(matches!(
            hand.doc.layers[0].mask.source,
            LocalMask::LumaRange(RangeMask {
                min: 0.0,
                max: 0.35,
                ..
            })
        ));
        assert_eq!(hand.doc.layers[0].mask.feather_px, 1.0);
        let center =
            apply_preset(&doc, PresetKind::CentralTurbulence, AspectRatio::Source).unwrap();
        let LocalMask::RadialGradient(g) = center.doc.layers[0].mask.source else {
            panic!()
        };
        assert!((g.outer_radius * 16.0 - 3.2).abs() < 1.0e-6);
        assert!((g.outer_radius_y * 8.0 - 3.2).abs() < 1.0e-6);
        let breath = apply_preset(&doc, PresetKind::Breath, AspectRatio::Source).unwrap();
        assert!(
            matches!(&breath.doc.layers[0].effect, LoopAnimEffect::Jiggle(p) if p.kind == JiggleKind::Breath && p.cycles == 1)
        );
        assert_eq!(breath.doc.layers[0].mask.source, LocalMask::Full);
        let bright = apply_preset(&doc, PresetKind::BrightGlow, AspectRatio::Source).unwrap();
        assert_eq!(bright.doc.layers[0].effect.kind(), EffectKind::Sparkle);
        assert!(
            matches!(&bright.doc.layers[1].effect, LoopAnimEffect::Flicker(p) if p.strength < limits::FLICKER_STRENGTH.default)
        );
        for layer in &bright.doc.layers {
            assert!(matches!(
                layer.mask.source,
                LocalMask::LumaRange(RangeMask {
                    min: 0.75,
                    max: 1.0,
                    ..
                })
            ));
        }
        for (preset, expected) in [
            (PresetKind::Snow, ParticleKind::Snow),
            (PresetKind::Rain, ParticleKind::Rain),
        ] {
            let applied = apply_preset(&doc, preset, AspectRatio::Source).unwrap();
            assert!(
                matches!(&applied.doc.layers[0].effect, LoopAnimEffect::Particles(p) if p.kind == expected)
            );
            assert_eq!(applied.doc.layers[0].mask.source, LocalMask::Full);
        }
        let water = apply_preset(&doc, PresetKind::WaterSurface, AspectRatio::Source).unwrap();
        for layer in &water.doc.layers {
            let LocalMask::RasterVector(mask) = &layer.mask.source else {
                panic!()
            };
            assert_eq!([mask.width, mask.height], [16, 8]);
            assert!(mask.alpha.iter().all(|v| *v == 0.0));
        }
    }
}
