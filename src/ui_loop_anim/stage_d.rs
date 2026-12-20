//! Color/light controls and built-in preset UI. Document recipes stay pure.
use super::*;
use crate::loop_anim::presets::{PresetFollowUp, PresetKind, apply_preset};

#[derive(Clone, Copy)]
pub(super) enum AngleControl {
    Direction,
    Amount,
}

impl AngleControl {
    fn max_degrees(self) -> f64 {
        match self {
            Self::Direction => 360.0,
            Self::Amount => 180.0,
        }
    }

    fn degrees(self, radians: f32) -> f64 {
        let degrees = radians.to_degrees();
        f64::from(match self {
            Self::Direction if degrees < 0.0 => degrees + 360.0,
            _ => degrees,
        })
    }

    fn set_degrees(self, radians: &mut f32, degrees: f64) {
        // A display/readback round trip must not quantize the stored radians.
        if !degrees.is_finite() || degrees == self.degrees(*radians) {
            return;
        }
        let degrees = degrees.clamp(0.0, self.max_degrees());
        let degrees = match self {
            // Keep the existing checked recipe range [-pi, pi].
            Self::Direction if degrees > 180.0 => degrees - 360.0,
            _ => degrees,
        };
        *radians = (degrees as f32).to_radians();
    }
}

fn format_degrees(degrees: f64) -> String {
    format!("{degrees:.1}")
}

pub(super) fn angle_knob(
    ui: &mut egui::Ui,
    label: &str,
    radians: &mut f32,
    control: AngleControl,
) -> bool {
    let before = radians.to_bits();
    let degrees = control.degrees(*radians);
    let displayed = format_degrees(degrees);
    let _ = numeric_slider(
        ui,
        PanelSlider::from_get_set(0.0..=control.max_degrees(), |value| {
            if let Some(value) = value {
                control.set_degrees(radians, value);
            }
            // Read actual f32 storage back so egui retains partially typed text.
            control.degrees(*radians)
        })
        .text(label)
        .clamping(egui::SliderClamping::Edits)
        .custom_formatter(|value, _| format_degrees(value))
        .custom_parser(move |text| {
            // DragValue parses its initial rounded text again on focus loss.
            // Merely entering/leaving the field must preserve the original bits.
            if text.trim() == displayed {
                Some(degrees)
            } else {
                text.trim().parse::<f64>().ok().filter(|v| v.is_finite())
            }
        }),
    );
    radians.to_bits() != before
}

pub(super) fn effect_controls(ui: &mut egui::Ui, effect: &mut LoopAnimEffect, period: f32) -> bool {
    use limits::*;
    let mut changed = false;
    match effect {
        LoopAnimEffect::Flicker(p) => {
            changed |= knob(ui, "強さ", &mut p.strength, FLICKER_STRENGTH);
            changed |= labeled_choice(
                ui,
                "波形",
                &mut p.waveform,
                &[
                    (FlickerWaveform::Sine, "正弦"),
                    (FlickerWaveform::Pulse, "脈打ち"),
                ],
            );
            changed |= cycles(ui, &mut p.cycles, period);
        }
        LoopAnimEffect::Sparkle(p) => {
            changed |= knob(ui, "量 (格子の大きさ)", &mut p.grain, SPARKLE_GRAIN);
            changed |= knob(ui, "明るさの閾値", &mut p.threshold, SPARKLE_THRESHOLD);
            changed |= knob(ui, "強さ", &mut p.strength, SPARKLE_STRENGTH);
            changed |= knob(ui, "光の長さ", &mut p.length, SPARKLE_LENGTH);
            changed |= labeled_choice(
                ui,
                "光の色",
                &mut p.color,
                &[
                    (SparkleColor::White, "白"),
                    (SparkleColor::Source, "素材の色"),
                ],
            );
            changed |= cycles(ui, &mut p.cycles, period);
        }
        LoopAnimEffect::LightSweep(p) => {
            changed |= angle_knob(ui, "向き (度)", &mut p.angle, AngleControl::Direction);
            changed |= knob(ui, "帯の幅", &mut p.width, SWEEP_WIDTH);
            changed |= knob(ui, "柔らかさ", &mut p.softness, SWEEP_SOFTNESS);
            changed |= knob(ui, "強さ", &mut p.strength, SWEEP_STRENGTH);
            changed |= color(ui, &mut p.color);
            changed |= labeled_choice(
                ui,
                "合成",
                &mut p.blend,
                &[
                    (LightSweepBlend::Add, "加算"),
                    (LightSweepBlend::Screen, "スクリーン"),
                ],
            );
            changed |= cycles(ui, &mut p.cycles, period);
        }
        LoopAnimEffect::HueCycle(p) => {
            changed |= labeled_choice(
                ui,
                "回し方",
                &mut p.mode,
                &[
                    (HueCycleMode::Oscillate, "往復"),
                    (HueCycleMode::Full, "一周"),
                ],
            );
            if p.mode == HueCycleMode::Oscillate {
                changed |= angle_knob(ui, "量 (度)", &mut p.amount, AngleControl::Amount);
            }
            changed |= ui
                .checkbox(&mut p.preserve_saturation, "色の濃さを保つ")
                .changed();
            changed |= cycles(ui, &mut p.cycles, period);
        }
        LoopAnimEffect::Particles(p) => {
            changed |= labeled_choice(
                ui,
                "粒子の種類",
                &mut p.kind,
                &[
                    (ParticleKind::Rain, "雨"),
                    (ParticleKind::Snow, "雪"),
                    (ParticleKind::Light, "光の粒"),
                ],
            );
            changed |= numeric_slider(
                ui,
                PanelSlider::new(&mut p.density, PARTICLE_DENSITY.min..=PARTICLE_DENSITY.max)
                    .text("密度"),
            )
            .on_hover_text("移動距離などでタイルが広がると実際の粒数は少なくなります")
            .changed();
            changed |= knob(ui, "大きさ", &mut p.size, PARTICLE_SIZE);
            changed |= knob(
                ui,
                "1 回の寿命で進む距離",
                &mut p.distance,
                PARTICLE_DISTANCE,
            );
            changed |= angle_knob(ui, "向き (度)", &mut p.angle, AngleControl::Direction);
            if p.kind == ParticleKind::Snow {
                changed |= knob(ui, "横揺れ", &mut p.sway, PARTICLE_SWAY);
            }
            changed |= color(ui, &mut p.color);
            changed |= knob(ui, "不透明度", &mut p.opacity, PARTICLE_OPACITY);
            changed |= cycles(ui, &mut p.cycles, period);
        }
        _ => unreachable!("stage D control routed by effect kind"),
    }
    changed
}

fn labeled_choice<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut T,
    options: &[(T, &str)],
) -> bool {
    ui.horizontal_wrapped(|ui| {
        ui.label(label);
        choice(ui, label, value, options)
    })
    .inner
}

pub(super) fn color(ui: &mut egui::Ui, value: &mut [u8; 3]) -> bool {
    let before = *value;
    ui.horizontal(|ui| {
        ui.label("色");
        let popup_id = ui.make_persistent_id("loop_anim_color_popup");
        let response = ui.button("色を選ぶ");
        let (swatch, _) = ui.allocate_exact_size(egui::vec2(24.0, 18.0), egui::Sense::hover());
        ui.painter().rect_filled(
            swatch,
            2.0,
            egui::Color32::from_rgb(value[0], value[1], value[2]),
        );
        let screen = ui.ctx().content_rect();
        let shown = egui::Popup::menu(&response)
            .id(popup_id)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.spacing_mut().slider_width = (screen.width() - 48.0).clamp(100.0, 275.0);
                let _scroll = egui::ScrollArea::vertical()
                    .id_salt("color_picker_scroll")
                    .max_height((screen.height() - 32.0).max(1.0))
                    .show(ui, |ui| {
                        let mut color = egui::Color32::from_rgb(value[0], value[1], value[2]);
                        egui::color_picker::color_picker_color32(
                            ui,
                            &mut color,
                            egui::color_picker::Alpha::Opaque,
                        );
                        *value = [color.r(), color.g(), color.b()];
                    });
                #[cfg(test)]
                ui.ctx().data_mut(|data| {
                    data.insert_temp(
                        popup_id.with("layout"),
                        crate::test_ui::scroll_layout::ScrollLayout::from_output(&_scroll),
                    )
                });
            });
        own_popup_id(ui.ctx(), &response, popup_id, shown.is_some());
    });
    before != *value
}

pub(super) fn preset_menu(ui: &mut egui::Ui) -> Option<PresetKind> {
    let mut selected = None;
    let menu = ui.menu_button("プリセット", |ui| {
        for kind in PresetKind::ALL {
            if ui.button(kind.label()).clicked() {
                selected = Some(kind);
                ui.close();
            }
        }
    });
    own_popup(ui.ctx(), &menu.response, menu.inner.is_some());
    selected
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum PresetAdoption {
    Rejected,
    Adopted(Option<MaskJobRequest>),
}

impl Editing {
    pub(super) fn apply_builtin_preset(
        &mut self,
        state: &mut LoopAnimUiState,
        preset: PresetKind,
        subject_available: bool,
    ) -> Result<PresetAdoption, String> {
        // Finish any earlier parameter gesture before creating this one undo.
        // Rejection keeps doc, selection, tools, previews and history intact.
        let applied = match apply_preset(&self.doc, preset, state.aspect) {
            Ok(applied) => applied,
            Err(error) => {
                self.notice = error.to_string();
                return Ok(PresetAdoption::Rejected);
            }
        };
        self.finish_parameters();
        self.adopt(applied.doc, false)?;
        if let Some(id) = applied.selected_layer {
            show_selected_settings(state);
            let mode = state.canvas_mode;
            set_canvas_target(self, state, Some(id), mode);
            // A preset creates a new editing context. Do not carry a target
            // from the previously selected layer into its new mask source.
            state.mask.target = match &mask::mask_ref(&self.doc, SlotId::Layer(id))
                .expect("preset selected its new layer")
                .source
            {
                local_adjust_core::LocalMask::Raster(_)
                | local_adjust_core::LocalMask::RasterVector(_) => {
                    crate::app::LocalAdjustMaskEditTarget::Base
                }
                _ => crate::app::LocalAdjustMaskEditTarget::None,
            };
        }
        self.notice = if preset.layer_count() == 0 {
            format!("プリセット「{}」: カメラを置き換えました", preset.label())
        } else {
            let effects = self.doc.layers[..preset.layer_count()]
                .iter()
                .map(|layer| layer.effect.kind().label())
                .collect::<Vec<_>>()
                .join("・");
            format!(
                "プリセット「{}」を入れました: {effects}。今の効果に足しました",
                preset.label()
            )
        };
        match applied.follow_up {
            PresetFollowUp::None => Ok(PresetAdoption::Adopted(None)),
            PresetFollowUp::Subject if subject_available => Ok(PresetAdoption::Adopted(Some(
                MaskJobRequest::preset_subject(),
            ))),
            PresetFollowUp::Subject => {
                self.notice = "被写体を選ぶには編集用の追加ファイルが必要です".into();
                Ok(PresetAdoption::Adopted(None))
            }
            PresetFollowUp::Brush => {
                state.mask.tool = crate::app::LocalAdjustMaskTool::Brush;
                state.mask.target = crate::app::LocalAdjustMaskEditTarget::Base;
                state.mask.paint = true;
                self.notice = format!(
                    "動かす所を塗ってください。揺らぎと光の走りは別々に塗ります。{}",
                    self.notice
                );
                Ok(PresetAdoption::Adopted(None))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::AngleControl;
    use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};

    #[test]
    fn stage_d_angle_degree_input_preserves_checked_radian_ranges() {
        for (degrees, expected) in [
            (0.0, 0.0),
            (45.0, FRAC_PI_4),
            (90.0, FRAC_PI_2),
            (180.0, PI),
            (225.0, -3.0 * FRAC_PI_4),
            (270.0, -FRAC_PI_2),
            (360.0, 0.0),
        ] {
            let mut radians = 0.123;
            AngleControl::Direction.set_degrees(&mut radians, degrees);
            assert!((radians - expected).abs() < 1e-6, "{degrees}");
            assert!((-PI..=PI).contains(&radians));
        }
        for degrees in [0.0, 45.0, 60.0, 90.0, 180.0] {
            let mut radians = 0.123;
            AngleControl::Amount.set_degrees(&mut radians, degrees);
            assert!((radians - (degrees as f32).to_radians()).abs() < 1e-6);
            assert!((0.0..=PI).contains(&radians));
        }
    }

    #[test]
    fn stage_d_angle_degree_roundtrip_preserves_original_radian_bits() {
        for control in [AngleControl::Direction, AngleControl::Amount] {
            for original in [
                -PI, -FRAC_PI_2, -1.234_567, -0.001, -0.0, 0.0, 0.001, 0.987_654, FRAC_PI_4,
                FRAC_PI_2, PI,
            ] {
                if matches!(control, AngleControl::Amount) && original < 0.0 {
                    continue;
                }
                let mut radians = original;
                for _ in 0..1000 {
                    let degrees = control.degrees(radians);
                    control.set_degrees(&mut radians, degrees);
                }
                assert_eq!(radians.to_bits(), original.to_bits());
            }
        }
    }
}
