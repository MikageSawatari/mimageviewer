use super::*;

#[test]
fn upscale_slot_u_selection_handler_keeps_scope_and_rejects_empty_slots() {
    use crate::ai::upscale_slots::{SelectionSizeMetric, UpscaleSelectRule, UpscaleSelectSlot};
    let mut app = crate::app::setup_app_for_test();
    app.items = vec![crate::grid_item::GridItem::Image(
        app.tmp.path().join("selection.png"),
    )];
    app.thumbnails = vec![ThumbnailState::Pending];
    app.visible_indices = vec![0];
    app.fullscreen_idx = Some(0);
    app.settings.ai_feature_mode = crate::settings::AiFeatureMode::Light;
    app.settings.upscale_select_slots[0] = Some(UpscaleSelectSlot {
        name: "写真".into(),
        rule: UpscaleSelectRule::Size {
            metric: SelectionSizeMetric::LongEdge,
            threshold: 2048,
            at_least: Some("nmkd_siax_4x".into()),
            below: None,
        },
    });
    let menu = crate::adjustment::upscale_menu_items_for_selection(
        app.settings.ai_feature_mode,
        &app.settings.upscale_select_slots,
    );
    let (label, key) = &menu[2];
    assert_eq!(*key, Some("select:1"));
    app.apply_fullscreen_ai_model_selection(0, *key, label, "U");
    assert_eq!(
        app.effective_params(0).upscale_model.as_deref(),
        Some("select:1")
    );
    app.apply_fullscreen_ai_model_selection(0, Some("select:2"), "空の枠", "U");
    assert_eq!(
        app.effective_params(0).upscale_model.as_deref(),
        Some("select:1")
    );
    // Reverse cycling uses the same ordered table, including the filled slot.
    let current = menu
        .iter()
        .position(|(_, value)| *value == Some("select:1"))
        .unwrap();
    let previous = (current + menu.len() - 1) % menu.len();
    assert_eq!(menu[previous].1, Some("auto"));
}
