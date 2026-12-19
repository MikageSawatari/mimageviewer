use super::*;
use egui_kittest::kittest::Queryable;

fn panel() -> egui_kittest::Harness<'static, (LoopAnimDoc, LoopAnimUiState)> {
    let mut doc = tests::document();
    doc.layers.truncate(1);
    doc.layers[0].mask = initial_freeze(doc.work_size);
    crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(500., 2000.))
        .build_ui_state(
            |ui, (doc, state)| {
                panel_body(ui, doc, state, None);
            },
            (doc, tests::state()),
        )
}

#[test]
fn fixed_rows_add_toggle_preserve_delete_and_named_group() {
    let mut h = panel();
    h.run();
    h.get_by_label("動かさない範囲を追加").click();
    h.run();
    assert_eq!(h.state().1.selected_layer, None);
    h.get_by_label("「動かさない範囲」の設定");
    let group = h
        .ctx
        .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("loop_settings_rect")))
        .unwrap();
    for name in ["「動かさない範囲」の設定", "筆"] {
        assert!(group.contains_rect(h.get_by_label(name).rect()));
    }
    let original = h.state().0.freeze.clone();
    h.get_by_label("動かさない範囲を使用").click();
    h.run();
    assert!(!h.state().0.freeze_enabled);
    assert_eq!(h.state().0.freeze, original);
    let saved = h.state().0.to_draft_json().unwrap();
    let restored = LoopAnimDoc::from_draft_json(&saved, h.state().0.source.clone()).unwrap();
    assert!(!restored.freeze_enabled);
    assert_eq!(restored.freeze, original);
    h.get_by_label("動かさない範囲を使用").click();
    h.run();
    assert!(h.state().0.freeze_enabled);
    h.get_by_label("動かさない範囲を削除").click();
    h.run();
    assert!(h.state().0.freeze.is_none());
    h.get_by_label("カメラを追加").click();
    h.run();
    assert!(h.state().1.camera_settings_open);
    h.get_by_label("「カメラ」の設定");
    let camera = h.state().0.camera;
    h.get_by_label("カメラを使用").click();
    h.run();
    assert!(!h.state().0.camera_enabled);
    assert_eq!(h.state().0.camera, camera);
    let restored = LoopAnimDoc::from_draft_json(
        &h.state().0.to_draft_json().unwrap(),
        h.state().0.source.clone(),
    )
    .unwrap();
    assert!(!restored.camera_enabled);
    assert_eq!(restored.camera, camera);
    let recipe = LoopAnimRecipe {
        v: 1,
        export: LoopAnimExportOptions::for_document(
            &h.state().0,
            ExportFormat::Mp4,
            h.state().1.aspect,
        ),
        doc: h.state().0.clone(),
    };
    let reopened = LoopAnimRecipe::from_json(&recipe.to_json().unwrap()).unwrap();
    assert!(!reopened.doc.camera_enabled);
    assert_eq!(reopened.doc.camera, camera);
    h.get_by_label("カメラを使用").click();
    h.run();
    assert!(h.state().0.camera_enabled);
    h.get_by_label("カメラを削除").click();
    h.run();
    assert!(h.state().0.camera.is_none());
    h.get_by_label("流れ").click();
    h.run();
    let group = h
        .ctx
        .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("loop_settings_rect")))
        .unwrap();
    for name in ["「流れ」の設定", "動かす範囲", "筆"] {
        assert!(group.contains_rect(h.get_by_label(name).rect()));
    }
}

pub(super) mod gpu_tests {
    use super::*;
    fn snapshot(which: u8, name: &str) {
        let mut h = panel();
        h.run();
        if which == 1 {
            h.get_by_label("動かさない範囲を追加").click();
            h.run();
        }
        if which == 2 {
            h.get_by_label("カメラを追加").click();
            h.run();
        }
        crate::os_theme::apply_resolved(&h.ctx, crate::os_theme::ResolvedTheme::Dark);
        h.run();
        h.snapshot(name);
    }
    #[test]
    fn loop_anim_settings_effect_dark() {
        snapshot(0, "loop_anim_settings_effect_dark");
    }
    #[test]
    fn loop_anim_settings_freeze_dark() {
        snapshot(1, "loop_anim_settings_freeze_dark");
    }
    #[test]
    fn loop_anim_settings_camera_dark() {
        snapshot(2, "loop_anim_settings_camera_dark");
    }
    #[test]
    fn loop_anim_settings_add_fixed_dark() {
        snapshot(0, "loop_anim_settings_add_fixed_dark");
    }
}
