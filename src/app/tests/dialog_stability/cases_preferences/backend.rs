//! Independent Size/ImageType rules keep every model picker reachable.
use super::*;
use crate::ai::upscale_slots::{SelectionSizeMetric, UpscaleSelectRule, UpscaleSelectSlot};
pub(super) fn rule_choices(branch: Option<bool>) -> Vec<Choice> {
    let mut result = Vec::new();
    let occurrences = if branch.is_some() { 1 } else { 5 };
    for occurrence in 0..occurrences {
        // upscale_select.rs:137: replacements are draft-only, with both shapes measured separately.
        for text in ["大きさで切り替え", "画像タイプで切り替え"] {
            let mut choice = Choice::skip(
                Role::RadioButton,
                text,
                "Rule branches have independent Size/ImageType cases",
            );
            choice.occurrence = occurrence;
            result.push(choice);
        }
        let mut metric = Choice::combo("元画像の", &["短辺", "長辺", "画素数"]);
        metric.occurrence = occurrence;
        if branch != Some(false) {
            metric.action = ChoiceAction::Skip("Size rule has a dedicated case");
        }
        result.push(metric);
        for (image, labels) in [
            (false, &["以上なら:", "未満なら:"][..]),
            (true, &["写真:", "イラスト:", "漫画:", "3D CG:"][..]),
        ] {
            for &label in labels {
                // upscale_select.rs:64: these choices do not request additional HQ models.
                let model = crate::ai::ModelKind::upscale_models()[0].display_label();
                let mut choice = Choice::combo(label, Box::leak(Box::new([model, "拡大しない"])));
                choice.occurrence = occurrence;
                if branch != Some(image) {
                    choice.action = ChoiceAction::Skip("Picker has a dedicated rule-branch case");
                }
                result.push(choice);
            }
        }
    }
    result
}
fn slot(app: &mut App, index: usize, image: bool) {
    preferences(app, PreferencesPage::AiBackend);
    let slots = &mut app
        .pref_state
        .as_mut()
        .unwrap()
        .settings
        .upscale_select_slots;
    *slots = std::array::from_fn(|_| None);
    slots[index] = Some(UpscaleSelectSlot {
        name: "検査用の選択".into(),
        rule: if image {
            UpscaleSelectRule::ImageType {
                photo: None,
                illustration: None,
                comic: None,
                three_d: None,
            }
        } else {
            UpscaleSelectRule::Size {
                metric: SelectionSizeMetric::LongEdge,
                threshold: 2048,
                at_least: None,
                below: None,
            }
        },
    });
}
fn switch(app: &mut App, _: &egui::Context) {
    slot(app, 0, false);
}
fn switch_case() -> Case {
    let mut case = make(
        "preferences_upscale_rule_kind",
        "preferences",
        || super::super::window("環境設定"),
        "AI バックエンド",
        switch,
    );
    case.choices = navigation();
    let mut rules = rule_choices(None);
    // upscale_select.rs:137: replacing rule state is purely a draft mutation.
    for choice in &mut rules {
        if choice.occurrence == 0 && choice.role == Role::RadioButton {
            choice.action = ChoiceAction::Click;
        }
    }
    case.choices.extend(rules);
    for index in 1..=5 {
        case.choices.push(Choice::skip(
            Role::CheckBox,
            leak(format!("選択 {index} を使う")),
            "Gate has base-page coverage",
        ));
    }
    for text in ["DirectML (デフォルト)", "TensorRT"] {
        case.choices.push(Choice::skip(
            Role::RadioButton,
            text,
            "Backend has base-page coverage",
        ));
    }
    for label in ["アップスケール:", "ノイズ除去:", "白黒漫画モデル:"] {
        case.choices.push(Choice::skip(
            Role::ComboBox,
            label,
            "Caps have base-page coverage",
        ));
    }
    case
}
#[test]
fn dialog_stability_preferences_upscale_rule_kind() {
    super::super::run("preferences_upscale_rule_kind");
}
macro_rules! slots {
    ($($open:ident, $test:ident, $name:literal, $index:literal, $image:literal);* $(;)?) => {
        $(fn $open(app: &mut App, _: &egui::Context) { slot(app, $index, $image); }
        #[test] fn $test() { super::super::run($name); })*
        pub(super) fn cases() -> Vec<Case> { let mut cases = vec![$({
            let mut case = make($name, "preferences", || super::super::window("環境設定"), "AI バックエンド", $open);
            case.choices = navigation();
            case.choices.extend(rule_choices(Some($image)));
            // Gates/backend/caps are clicked in the base-page case. Keep this rule present.
            for index in 1..=5 { case.choices.push(Choice::skip(Role::CheckBox, leak(format!("選択 {index} を使う")), "Gate has base-page coverage")); }
            for text in ["DirectML (デフォルト)", "TensorRT"] { case.choices.push(Choice::skip(Role::RadioButton, text, "Backend has base-page coverage")); }
            for label in ["アップスケール:", "ノイズ除去:", "白黒漫画モデル:"] { case.choices.push(Choice::skip(Role::ComboBox, label, "Caps have base-page coverage")); }
            case
        }),*]; cases.push(switch_case()); cases }
    }
}
slots! {
    size1, dialog_stability_preferences_upscale_size1, "preferences_upscale_size1", 0, false;
    image1, dialog_stability_preferences_upscale_image1, "preferences_upscale_image1", 0, true;
    size2, dialog_stability_preferences_upscale_size2, "preferences_upscale_size2", 1, false;
    image2, dialog_stability_preferences_upscale_image2, "preferences_upscale_image2", 1, true;
    size3, dialog_stability_preferences_upscale_size3, "preferences_upscale_size3", 2, false;
    image3, dialog_stability_preferences_upscale_image3, "preferences_upscale_image3", 2, true;
    size4, dialog_stability_preferences_upscale_size4, "preferences_upscale_size4", 3, false;
    image4, dialog_stability_preferences_upscale_image4, "preferences_upscale_image4", 3, true;
    size5, dialog_stability_preferences_upscale_size5, "preferences_upscale_size5", 4, false;
    image5, dialog_stability_preferences_upscale_image5, "preferences_upscale_image5", 4, true;
}
