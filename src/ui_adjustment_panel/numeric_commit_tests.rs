//! Commit transitions through the real mask/effect parameter renderers.
use super::*;
use local_adjust_core::{LocalAdjustmentLayer, LocalEffect, LocalMask};

#[derive(Clone, Copy, Debug)]
enum Field {
    RadialX,
    RadialY,
    LumaMin,
    LumaMax,
    SpeedOuter,
    FlashOuter,
}

impl Field {
    fn initial(self) -> LocalAdjustmentLayer {
        let (mask, effect) = match self {
            Self::RadialX | Self::RadialY => (
                LocalMask::RadialGradient(local_adjust_core::RadialGradientMask {
                    initialized: true,
                    center: [0.5, 0.5],
                    inner_radius: 0.1,
                    inner_radius_y: 0.1,
                    outer_radius: 0.9,
                    outer_radius_y: 0.9,
                }),
                LocalEffect::None,
            ),
            Self::LumaMin | Self::LumaMax => (
                LocalMask::LumaRange(local_adjust_core::RangeMask {
                    min: 0.1,
                    max: 0.9,
                    ..Default::default()
                }),
                LocalEffect::None,
            ),
            Self::SpeedOuter => (
                LocalMask::Full,
                LocalEffect::SpeedLines(local_adjust_core::SpeedLinesParams {
                    inner_radius: 0.16,
                    outer_radius: 0.9,
                    ..Default::default()
                }),
            ),
            Self::FlashOuter => (
                LocalMask::Full,
                LocalEffect::RadialFlash(local_adjust_core::RadialFlashParams {
                    inner_radius: 0.16,
                    outer_radius: 0.9,
                    ..Default::default()
                }),
            ),
        };
        LocalAdjustmentLayer::new("numeric commit fixture", mask, effect)
    }
    fn label(self) -> &'static str {
        match self {
            Self::RadialX => "外側 横",
            Self::RadialY => "外側 縦",
            Self::LumaMin => "下限",
            Self::LumaMax => "上限",
            Self::SpeedOuter | Self::FlashOuter => "外側範囲",
        }
    }
    fn draw(self, ui: &mut egui::Ui, layer: &mut LocalAdjustmentLayer) -> bool {
        match self {
            Self::SpeedOuter | Self::FlashOuter => {
                crate::local_adjust_effect_ui::draw_effect_params(
                    ui,
                    layer,
                    (1000, 1000),
                    false,
                    None,
                    None,
                    false,
                    false,
                )
                .changed
            }
            _ => draw_local_mask_editor(
                ui,
                layer,
                (1000, 1000),
                false,
                false,
                false,
                &mut false,
                &mut 0.1,
                &mut 16,
                0,
                &mut LocalEffectPanelRequests::default(),
            ),
        }
    }
    fn read(self, layer: &LocalAdjustmentLayer) -> f64 {
        match (self, &layer.mask, &layer.effect) {
            (Self::RadialX, LocalMask::RadialGradient(mask), _) => mask.outer_radius as f64,
            (Self::RadialY, LocalMask::RadialGradient(mask), _) => mask.outer_radius_y as f64,
            (Self::LumaMin, LocalMask::LumaRange(mask), _) => mask.min as f64,
            (Self::LumaMax, LocalMask::LumaRange(mask), _) => mask.max as f64,
            (Self::SpeedOuter, _, LocalEffect::SpeedLines(params)) => params.outer_radius as f64,
            (Self::FlashOuter, _, LocalEffect::RadialFlash(params)) => params.outer_radius as f64,
            _ => panic!("fixture kind changed"),
        }
    }
}

#[test]
fn numeric_commit_local_masks_and_effects_defer_each_digit_and_commit_once() {
    use crate::ui_helpers::panel_slider::assert_numeric_commit_transitions;
    for field in [
        Field::RadialX,
        Field::RadialY,
        Field::LumaMin,
        Field::LumaMax,
        Field::SpeedOuter,
        Field::FlashOuter,
    ] {
        assert_numeric_commit_transitions(
            field.initial(),
            field.label(),
            "0.25",
            0.25,
            move |ui, layer| field.draw(ui, layer),
            move |layer| field.read(layer),
        );
        let (text, expected) = match field {
            Field::RadialX | Field::RadialY => ("0.01", 0.101),
            Field::SpeedOuter | Field::FlashOuter => ("0.01", 0.18),
            Field::LumaMin => ("0.95", 0.9),
            Field::LumaMax => ("0.05", 0.1),
        };
        assert_numeric_commit_transitions(
            field.initial(),
            field.label(),
            text,
            expected,
            move |ui, layer| field.draw(ui, layer),
            move |layer| field.read(layer),
        );
    }
}
