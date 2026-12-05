use super::*;
use crate::video::dsp::visible_editor_tests::EditorWindow;

#[test]
fn vst_visible_901_still_click_uses_actual_editor_visibility() {
    let _input = crate::key_input::lock_test_input();
    let _focus = crate::test_native_focus::scoped(11, 11, true);
    for saved_toggle in [true, false] {
        for visible in [false, true] {
            let mut canvas = suppression_906_tests::page_canvas();
            canvas.app.settings.vst3_enabled = true;
            canvas.app.settings.vst3_gui_visible = saved_toggle;
            let editor = EditorWindow::new();
            editor.register(&canvas.app.dsp_bridge);
            editor.set_visible(visible);
            canvas.app.fs_focus_regained_at = None;
            assert_eq!(
                canvas.merge(click(canvas_pos(), egui::Modifiers::NONE)),
                (false, !visible),
                "saved_toggle={saved_toggle}, actual_visible={visible}",
            );
            assert_eq!(canvas.app.settings.vst3_gui_visible, saved_toggle);
        }
    }
}

#[test]
fn vst_visible_901_still_saved_show_without_editors_allows_page_turn() {
    let _input = crate::key_input::lock_test_input();
    let _focus = crate::test_native_focus::scoped(11, 11, true);
    let mut canvas = suppression_906_tests::page_canvas();
    canvas.app.settings.vst3_enabled = true;
    canvas.app.settings.vst3_gui_visible = true;
    canvas.app.fs_focus_regained_at = None;
    assert_eq!(
        canvas.merge(click(canvas_pos(), egui::Modifiers::NONE)),
        (false, true)
    );
    assert!(canvas.app.settings.vst3_gui_visible);
}
