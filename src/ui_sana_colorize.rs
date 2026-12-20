//! AI colorize widgets consume published availability and return setup requests.
use crate::ai::sana_colorize::input::AiColorizeInputKind;
use crate::colorize::{ColorizeMethod, ColorizeParams};
use crate::final_composite::{AiColorizeAvailability, AiColorizeAvailabilityKind};
use crate::ui_helpers::PanelSlider;
use eframe::egui;

pub(crate) struct AiColorizePanelAvailability {
    pub sana: AiColorizeAvailability,
    pub light_v6: AiColorizeAvailability,
    /// Published add-on state, distinct from the runner's provider decision.
    pub light_v6_installed: bool,
}

impl AiColorizePanelAvailability {
    pub(crate) fn select_method(
        &self,
        params: &mut ColorizeParams,
        method: ColorizeMethod,
    ) -> (bool, bool) {
        let model = method.ai_model().expect("AI method has a model");
        let availability = self.get(model);
        if model == AiColorizeInputKind::LightV6
            && self.light_v6_installed
            && availability.kind == AiColorizeAvailabilityKind::Checking
        {
            // Only execution-target selection is pending. Keep Checking for the
            // status display, but do not send an installed model to setup.
            let changed = params.method != method;
            params.method = method;
            (changed, false)
        } else {
            select_ai_method(params, availability, method)
        }
    }
    pub(crate) fn get(&self, model: AiColorizeInputKind) -> &AiColorizeAvailability {
        match model {
            AiColorizeInputKind::Sana => &self.sana,
            AiColorizeInputKind::LightV6 => &self.light_v6,
        }
    }
}

pub(crate) fn select_ai_method(
    params: &mut ColorizeParams,
    availability: &AiColorizeAvailability,
    method: ColorizeMethod,
) -> (bool, bool) {
    debug_assert!(method.is_ai());
    use AiColorizeAvailabilityKind::*;
    match &availability.kind {
        Ready => {
            let changed = params.method != method;
            params.method = method;
            (changed, false)
        }
        Checking | NotInstalled | RemovalPending => (false, true),
        _ => (false, false),
    }
}

pub(crate) fn draw_method(
    ui: &mut egui::Ui,
    params: &mut ColorizeParams,
    availability: &AiColorizePanelAvailability,
    changed: &mut bool,
) -> Option<AiColorizeInputKind> {
    #[cfg(not(test))]
    crate::ai::runtime::directml::request_adapter_display(ui.ctx());
    let mut setup_requested = None;
    ui.label("方式");
    if ui
        .radio(!params.method.is_ai(), "階調カラー化 (LUT)")
        .clicked()
    {
        *changed |= params.method != ColorizeMethod::Lut;
        params.method = ColorizeMethod::Lut;
    }
    for (method, label, addon) in [
        (
            ColorizeMethod::Ai,
            "AI 着色 (Sana)",
            crate::ai::model_footprint::AddonKind::SanaColorize,
        ),
        (
            ColorizeMethod::LightV6Chroma,
            "AI 着色 (V6・色差)",
            crate::ai::model_footprint::AddonKind::LightV6Colorize,
        ),
        (
            ColorizeMethod::LightV6Rgb,
            "AI 着色 (V6・RGB)",
            crate::ai::model_footprint::AddonKind::LightV6Colorize,
        ),
    ] {
        let model = method.ai_model().expect("AI radio has a model");
        let model_availability = availability.get(model);
        let can_select = matches!(
            model_availability.kind,
            AiColorizeAvailabilityKind::Ready
                | AiColorizeAvailabilityKind::Checking
                | AiColorizeAvailabilityKind::NotInstalled
                | AiColorizeAvailabilityKind::RemovalPending
        );
        let ai = ui.add_enabled(
            can_select,
            egui::RadioButton::new(params.method == method, label),
        );
        let ai = ai.on_hover_ui(|ui| {
            crate::ai::model_footprint::draw_addon(ui, addon);
        });
        if ai.clicked() {
            let result = availability.select_method(params, method);
            *changed |= result.0;
            if result.1 {
                setup_requested = Some(model);
            }
        }
        // Disabled radios also expose their reason without requiring a selection.
        // The two V6 composition modes share one model and therefore one reason.
        if !can_select
            && params.method.ai_model() != Some(model)
            && method != ColorizeMethod::LightV6Chroma
        {
            draw_availability_for(ui, model_availability, model);
        }
    }
    setup_requested
}

pub(crate) fn draw_controls(
    ui: &mut egui::Ui,
    params: &mut ColorizeParams,
    availability: &AiColorizeAvailability,
    changed: &mut bool,
    dragging: &mut bool,
) {
    ui.horizontal(|ui| {
        ui.label("混ぜ具合");
        if params.ai_mix != 100 && ui.small_button("↩").on_hover_text("100% に戻す").clicked()
        {
            params.ai_mix = 100;
            *changed = true;
        }
    });
    let max = if params.method == ColorizeMethod::LightV6Rgb {
        100
    } else {
        200
    };
    // Edits keeps a persisted >100 RGB mix until input changes it. The rail
    // clamps its handle to 100; the common editor still owns focus and reset.
    let clamping = if params.method == ColorizeMethod::LightV6Rgb {
        egui::SliderClamping::Edits
    } else {
        egui::SliderClamping::Always
    };
    let response = ui.add(
        PanelSlider::new(&mut params.ai_mix, 0..=max)
            .clamping(clamping)
            .reset_to(100)
            .accessibility_label("AI 着色の混ぜ具合")
            .suffix("%"),
    );
    crate::ui_helpers::set_accessibility_label(&response, "AI 着色の混ぜ具合");
    *changed |= response.changed();
    *dragging |= response.dragged();
    if params.method == ColorizeMethod::Ai {
        use crate::ai::sana_colorize::tags::*;
        for (label, value, table) in [
            ("雰囲気", &mut params.ai_tags.mood, MOOD),
            ("時間帯", &mut params.ai_tags.time_of_day, TIME_OF_DAY),
            ("光", &mut params.ai_tags.lighting, LIGHTING),
            ("彩度", &mut params.ai_tags.saturation, SATURATION),
            ("配色", &mut params.ai_tags.palette, PALETTE),
        ] {
            ui.horizontal(|ui| {
                let label_response = ui.label(label);
                let response = egui::ComboBox::from_id_salt(("ai_colorize_tag", label))
                    .selected_text(table.get(usize::from(*value)).unwrap_or(&table[0]).1)
                    .show_ui(ui, |ui| {
                        for (id, (_, text)) in table.iter().enumerate() {
                            *changed |= ui.selectable_value(value, id as u8, *text).changed();
                        }
                    });
                let combo_id = response.response.id;
                response.response.labelled_by(label_response.id);
                if egui::ComboBox::is_open(ui.ctx(), combo_id) {
                    crate::wheel_input::consume_popup_wheel_input(ui.ctx());
                }
            });
        }
        ui.label(
            egui::RichText::new("原画の明るさと線を保ち、AI の色を混ぜます。タグは色の目安です。")
                .weak(),
        );
    } else if params.method == ColorizeMethod::LightV6Rgb {
        ui.label(
            egui::RichText::new(
                "AI が塗った色と陰影を使い、原画の細い線や文字をできるだけ残します。0% ではカラー化前の画像のままです。",
            )
            .weak(),
        );
    } else {
        ui.label(egui::RichText::new("原画の明るさと線を保ち、AI の色を混ぜます。").weak());
    }
    if let Some(model) = params.method.ai_model() {
        draw_availability_for(ui, availability, model);
    }
}

pub(crate) fn draw_gpu_memory_note_for(ui: &mut egui::Ui, model: AiColorizeInputKind) {
    if let Some(note) = crate::ai::model_footprint::ai_colorize_gpu_memory_note_for(
        model,
        &crate::ai::runtime::directml::directml_adapter_display(),
    ) {
        ui.label(egui::RichText::new(note).weak());
    }
}

fn draw_availability_for(
    ui: &mut egui::Ui,
    availability: &AiColorizeAvailability,
    model: AiColorizeInputKind,
) {
    draw_gpu_memory_note_for(ui, model);
    use AiColorizeAvailabilityKind::*;
    let note = match &availability.kind {
        Ready => return,
        Checking => "モデルを確認中です。確認が終わるまで白黒で表示します。".to_owned(),
        NotInstalled => {
            "AI 着色モデルは未導入です。もう一度 AI 着色を選ぶと追加できます。".to_owned()
        }
        RemovalPending => {
            "AI 着色モデルは次回起動時に削除します。もう一度選ぶと削除を取り消せます。".to_owned()
        }
        DirectMlUnavailable(reason) => format!("AI 着色で DirectML を利用できません: {reason}"),
        ModeRestricted if model == AiColorizeInputKind::LightV6 => {
            "AI 着色 (V6) は AI 機能が「軽量」「高画質」のときに動きます。環境設定 → 全体設定 →「表示時の AI 処理」で切り替えられます。保存済みの設定は保持します。".to_owned()
        }
        ModeRestricted => {
            "AI 着色 (Sana) は AI 機能が「高画質」のときに動きます。環境設定 → 全体設定 →「表示時の AI 処理」で切り替えられます。保存済みの設定は保持します。".to_owned()
        }
        Suspended => "AI 着色は一時停止中です。保存済みの設定は保持します。".to_owned(),
        WorkerStopped => "AI 着色が停止しました。mIV を再起動すると再び使えます".to_owned(),
        Remote => "リモート閲覧では白黒で表示します。保存済みの設定は保持します。".to_owned(),
    };
    ui.label(egui::RichText::new(note).weak());
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::{NodeT, Queryable};

    fn panel_availability(sana: &AiColorizeAvailability) -> AiColorizePanelAvailability {
        AiColorizePanelAvailability {
            light_v6_installed: false,
            sana: sana.clone(),
            light_v6: AiColorizeAvailability {
                kind: AiColorizeAvailabilityKind::Ready,
                revision: 1,
            },
        }
    }

    #[test]
    fn ai_colorize_gpu_memory_note_follows_panel_availability_routes() {
        use crate::ai::runtime::directml::{
            AdapterDisplay, AdapterDisplayState, AdapterKind, with_test_adapter_display,
        };
        let adapter = AdapterDisplayState::Ready(AdapterDisplay {
            name: "test GPU".into(),
            device_id: 0,
            dedicated_bytes: 8192 * 1024 * 1024,
            shared_bytes: 0,
            kind: AdapterKind::Discrete,
        });
        let note = "この GPU の専用メモリは 8.0 GB で、AI 着色の目安（約 10 GB）より少ないため、1 ページに時間がかかることがあります。";
        with_test_adapter_display(adapter, || {
            for method in [ColorizeMethod::Ai, ColorizeMethod::Lut] {
                for kind in [
                    AiColorizeAvailabilityKind::Ready,
                    AiColorizeAvailabilityKind::ModeRestricted,
                ] {
                    let should_show = method == ColorizeMethod::Ai
                        || matches!(kind, AiColorizeAvailabilityKind::ModeRestricted);
                    let availability = AiColorizeAvailability { kind, revision: 1 };
                    let mut params = ColorizeParams::default();
                    params.method = method;
                    let before = params.clone();
                    let mut harness = crate::test_ui::builder()
                        .with_context_setup(crate::ui_fonts::configure_fonts)
                        .with_size(egui::vec2(600.0, 700.0))
                        .build_ui(|ui| {
                            let mut changed = false;
                            let mut dragging = false;
                            assert!(
                                draw_method(
                                    ui,
                                    &mut params,
                                    &panel_availability(&availability),
                                    &mut changed
                                )
                                .is_none()
                            );
                            if params.method == ColorizeMethod::Ai {
                                draw_controls(
                                    ui,
                                    &mut params,
                                    &availability,
                                    &mut changed,
                                    &mut dragging,
                                );
                            }
                            assert!(!changed);
                            assert!(!dragging);
                            assert_eq!(params, before);
                        });
                    harness.run();
                    assert_eq!(harness.query_by_label(note).is_some(), should_show);
                }
            }
        });
    }

    #[test]
    fn ai_colorize_gpu_unavailable_disables_selection_and_preserves_values() {
        let availability = AiColorizeAvailability {
            kind: AiColorizeAvailabilityKind::DirectMlUnavailable("対象 GPU なし".into()),
            revision: 2,
        };
        let mut params = ColorizeParams::default();
        let before = params.clone();
        assert_eq!(
            select_ai_method(&mut params, &availability, ColorizeMethod::Ai),
            (false, false)
        );
        assert_eq!(params, before);
        let params = std::cell::RefCell::new(params);
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(600.0, 400.0))
            .build_ui(|ui| {
                let mut changed = false;
                assert!(
                    draw_method(
                        ui,
                        &mut params.borrow_mut(),
                        &panel_availability(&availability),
                        &mut changed
                    )
                    .is_none()
                );
                assert!(!changed);
            });
        harness.run();
        assert!(
            harness
                .get_by_role_and_label(egui::accesskit::Role::RadioButton, "AI 着色 (Sana)")
                .accesskit_node()
                .is_disabled()
        );
    }

    #[test]
    fn ai_colorize_method_widget_requests_setup_and_keeps_saved_values() {
        use std::cell::{Cell, RefCell};
        for kind in [
            AiColorizeAvailabilityKind::NotInstalled,
            AiColorizeAvailabilityKind::Checking,
            AiColorizeAvailabilityKind::RemovalPending,
        ] {
            let params = RefCell::new(ColorizeParams::default());
            let requested = Cell::new(false);
            let changed = Cell::new(false);
            let availability = AiColorizeAvailability { kind, revision: 1 };
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(600.0, 400.0))
                .build_ui(|ui| {
                    let mut edited = false;
                    requested.set(
                        requested.get()
                            | draw_method(
                                ui,
                                &mut params.borrow_mut(),
                                &panel_availability(&availability),
                                &mut edited,
                            )
                            .is_some(),
                    );
                    changed.set(changed.get() | edited);
                });
            harness.run();
            harness
                .get_by_role_and_label(egui::accesskit::Role::RadioButton, "AI 着色 (Sana)")
                .click();
            harness.run();
            assert!(requested.get());
            assert!(!changed.get());
            assert_eq!(*params.borrow(), ColorizeParams::default());
        }
    }

    #[test]
    fn ai_colorize_method_missing_requests_setup_without_writing_params() {
        let mut params = ColorizeParams::default();
        let before = params.clone();
        let availability = AiColorizeAvailability {
            kind: AiColorizeAvailabilityKind::NotInstalled,
            revision: 3,
        };
        assert_eq!(
            select_ai_method(&mut params, &availability, ColorizeMethod::Ai),
            (false, true)
        );
        assert_eq!(params, before);
    }

    #[test]
    fn ai_colorize_method_ready_changes_only_method() {
        let mut params = ColorizeParams::default();
        params.ai_mix = 63;
        params.ai_tags.palette = 5;
        let mut expected = params.clone();
        expected.method = ColorizeMethod::Ai;
        let availability = AiColorizeAvailability {
            kind: AiColorizeAvailabilityKind::Ready,
            revision: 4,
        };
        assert_eq!(
            select_ai_method(&mut params, &availability, ColorizeMethod::Ai),
            (true, false)
        );
        assert_eq!(params, expected);
    }
}

#[cfg(test)]
#[path = "ui_adjustment_panel/ai_colorize_v6_tests.rs"]
mod ai_colorize_v6_tests;
