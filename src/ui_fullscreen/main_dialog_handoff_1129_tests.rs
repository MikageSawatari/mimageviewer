use super::*;

fn competing_action(close: bool, book: FsBookNavigationRequest) -> FsKeyAction {
    let app = crate::app::setup_app_for_test();
    FsKeyAction {
        close,
        close_to_page_list: true,
        page_nav: FsPageNav::Delta(1).into(),
        ctrl_nav: Some(1),
        book_nav: Some(book),
        mouse_nav: Some(crate::ui_main::AddressBarNav::Direct(
            std::path::PathBuf::from("other-context"),
            crate::app::StartupListIntent::ExplicitList,
        )),
        jump_to: Some(4),
        script_slot: Some(app.fullscreen_script_input(3)),
        music_ctrl_wheel_gate_reached: true,
        ..Default::default()
    }
}

fn book_requests() -> [FsBookNavigationRequest; 2] {
    [
        FsBookNavigationRequest::Sibling {
            delta: 1,
            position: true.into(),
        },
        FsBookNavigationRequest::ListOrder {
            forward: true,
            position: true.into(),
        },
    ]
}

#[test]
fn section1129_handoff_restores_reset_close_and_drops_frame_navigation() {
    for book in book_requests() {
        let mut action = competing_action(false, book);
        arbitrate_main_dialog_handoff(&mut action, true);
        assert!(
            action.close,
            "canvas/overview reset cannot consume the handoff"
        );
        assert!(!action.close_to_page_list);
        assert!(action.page_nav.is_none());
        assert!(action.ctrl_nav.is_none());
        assert!(action.book_nav.is_none());
        assert!(action.mouse_nav.is_none());
        assert!(action.jump_to.is_none());
        assert_eq!(
            action.script_slot.as_ref().map(|request| request.slot),
            Some(FsScriptInput::Script(3))
        );
        assert!(action.music_ctrl_wheel_gate_reached);
    }
}

#[test]
fn section1129_no_handoff_preserves_all_frame_candidates() {
    for close in [false, true] {
        for book in book_requests() {
            let mut action = competing_action(close, book.clone());
            arbitrate_main_dialog_handoff(&mut action, false);
            assert_eq!(action.close, close);
            assert!(action.close_to_page_list);
            assert_eq!(action.page_nav, FsPageNav::Delta(1));
            assert_eq!(action.ctrl_nav, Some(1));
            assert_eq!(action.book_nav, Some(book));
            assert!(
                matches!(action.mouse_nav, Some(crate::ui_main::AddressBarNav::Direct(ref path, _)) if path == std::path::Path::new("other-context"))
            );
            assert_eq!(action.jump_to, Some(4));
            assert_eq!(
                action.script_slot.as_ref().map(|request| request.slot),
                Some(FsScriptInput::Script(3))
            );
            assert!(action.music_ctrl_wheel_gate_reached);
        }
    }
}
