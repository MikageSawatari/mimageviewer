//! AI colorize widgets consume published availability and return setup requests.
use crate::colorize::{ColorizeMethod, ColorizeParams};
use crate::final_composite::{AiColorizeAvailability, AiColorizeAvailabilityKind};
use eframe::egui;

pub(crate) fn select_ai_method(
    params: &mut ColorizeParams,
    availability: &AiColorizeAvailability,
) -> (bool, bool) {
    use AiColorizeAvailabilityKind::*;
    match &availability.kind {
        Ready => {
            let changed = params.method != ColorizeMethod::Ai;
            params.method = ColorizeMethod::Ai;
            (changed, false)
        }
        Checking | NotInstalled | RemovalPending => (false, true),
        _ => (false, false),
    }
}

pub(crate) fn draw_method(
    ui: &mut egui::Ui,
    params: &mut ColorizeParams,
    availability: &AiColorizeAvailability,
    changed: &mut bool,
) -> bool {
    #[cfg(not(test))]
    crate::ai::runtime::directml::request_adapter_display(ui.ctx());
    let mut setup_requested = false;
    ui.label("方式");
    if ui
        .radio(params.method != ColorizeMethod::Ai, "階調カラー化 (LUT)")
        .clicked()
    {
        *changed |= params.method != ColorizeMethod::Lut;
        params.method = ColorizeMethod::Lut;
    }
    let can_select = matches!(
        availability.kind,
        AiColorizeAvailabilityKind::Ready
            | AiColorizeAvailabilityKind::Checking
            | AiColorizeAvailabilityKind::NotInstalled
            | AiColorizeAvailabilityKind::RemovalPending
    );
    let ai = ui.add_enabled(
        can_select,
        egui::RadioButton::new(params.method == ColorizeMethod::Ai, "AI 着色 (Sana)"),
    );
    let ai = ai.on_hover_ui(|ui| {
        crate::ai::model_footprint::draw_addon(
            ui,
            crate::ai::model_footprint::AddonKind::SanaColorize,
        );
    });
    if ai.clicked() {
        let result = select_ai_method(params, availability);
        *changed |= result.0;
        setup_requested = result.1;
    }
    if !can_select && params.method != ColorizeMethod::Ai {
        draw_availability(ui, availability);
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
    let response = ui.add(egui::Slider::new(&mut params.ai_mix, 0..=100).suffix("%"));
    crate::ui_helpers::set_accessibility_label(&response, "AI 着色の混ぜ具合");
    *changed |= response.changed();
    *dragging |= response.dragged();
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
            response.response.labelled_by(label_response.id);
            if response.inner.is_some() {
                ui.ctx().input_mut(|input| {
                    input.raw_scroll_delta = egui::Vec2::ZERO;
                    input.smooth_scroll_delta = egui::Vec2::ZERO;
                    input
                        .events
                        .retain(|event| !matches!(event, egui::Event::MouseWheel { .. }));
                });
            }
        });
    }
    ui.label(
        egui::RichText::new("原画の明るさと線を保ち、AI の色を混ぜます。タグは色の目安です。")
            .weak(),
    );
    draw_availability(ui, availability);
}

pub(crate) fn draw_availability(ui: &mut egui::Ui, availability: &AiColorizeAvailability) {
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
        ModeRestricted => {
            "AI 着色は高画質モードで動きます。保存済みの設定は保持します。".to_owned()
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

    #[test]
    fn ai_colorize_gpu_unavailable_disables_selection_and_preserves_values() {
        let availability = AiColorizeAvailability {
            kind: AiColorizeAvailabilityKind::DirectMlUnavailable("対象 GPU なし".into()),
            revision: 2,
        };
        let mut params = ColorizeParams::default();
        let before = params.clone();
        assert_eq!(select_ai_method(&mut params, &availability), (false, false));
        assert_eq!(params, before);
        let params = std::cell::RefCell::new(params);
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(600.0, 400.0))
            .build_ui(|ui| {
                let mut changed = false;
                assert!(!draw_method(
                    ui,
                    &mut params.borrow_mut(),
                    &availability,
                    &mut changed
                ));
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
                            | draw_method(ui, &mut params.borrow_mut(), &availability, &mut edited),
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
        assert_eq!(select_ai_method(&mut params, &availability), (false, true));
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
        assert_eq!(select_ai_method(&mut params, &availability), (true, false));
        assert_eq!(params, expected);
    }
}
