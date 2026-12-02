use super::*;
use crate::settings::AutoTagNameMode;
use egui_kittest::kittest::Queryable;

fn seed_display(app: &mut App) -> u64 {
    app.auto_tag_dictionary = Some(Box::new(crate::auto_tags::AutoTagDisplayStartup::Ready {
        display: crate::auto_tags::AutoTagDisplaySettings::new(
            crate::auto_tags::AutoTagReadPolicy::from_settings(&app.settings),
            Arc::new(crate::tag_dictionary::TagDictionary::bundled(0)),
            app.settings.auto_tag_name_mode,
        ),
        warning: None,
    }));
    app.auto_tag_display.seed_for_test("auto-tag-preferences");
    app.tag_apply_suggestion_key = Some("seeded".into());
    app.tag_apply_suggestions = vec![("tag".into(), "tag".into(), 1, false, 0)];
    app.auto_tag_read_context().unwrap().settings_version
}

#[test]
fn auto_tag_preferences_ui_ok_applies_all_seven_values_and_invalidates_display_once() {
    let mut app = crate::app::setup_app_for_test();
    let data_dir = app.tmp.path().to_path_buf();
    let before = seed_display(&mut app);
    app.open_preferences_page(PreferencesPage::AiTagging);
    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1093.0, 1000.0))
        .build_ui_state(
            |root_ui, app: &mut crate::app::AppTestEnvForTest| {
                app.show_preferences_dialog(&root_ui.ctx().clone());
            },
            app,
        );
    harness.run();
    for (label, value) in [
        ("一般のしきい値", "0.60"),
        ("キャラクターのしきい値", "0.70"),
        ("作品名のしきい値", "0.80"),
        ("一般の上限", "12"),
        ("キャラクターの上限", "4"),
        ("作品名の上限", "0"),
    ] {
        harness
            .get_by_role_and_label(egui::accesskit::Role::SpinButton, label)
            .scroll_to_me();
        harness.run();
        // Focus the numeric editor itself. Pointer coordinates can change as
        // the long page scrolls or Slider switches between button/text modes.
        harness
            .get_by_role_and_label(egui::accesskit::Role::SpinButton, label)
            .focus();
        harness.run();
        assert!(
            harness
                .get_by_role_and_label(egui::accesskit::Role::SpinButton, label)
                .is_focused(),
            "numeric editor did not receive focus: {label}"
        );
        // DragValue selects its current text on focus, as in the existing
        // numeric preferences tests. Enter would also submit the parent OK.
        harness.event(egui::Event::Text(value.into()));
        harness.run();
    }
    harness
        .get_by_role_and_label(egui::accesskit::Role::RadioButton, "英語")
        .click_accesskit();
    harness.run();
    let draft = &harness.state().pref_state.as_ref().unwrap().settings;
    assert_eq!(
        draft.auto_tag_threshold_general, 0.6,
        "UI must edit the draft before OK"
    );
    assert_eq!(draft.auto_tag_threshold_character, 0.7);
    assert_eq!(draft.auto_tag_threshold_copyright, 0.8);
    assert_eq!(draft.auto_tag_cap_general, 12);
    assert_eq!(draft.auto_tag_cap_character, 4);
    assert_eq!(draft.auto_tag_cap_copyright, 0);
    assert_eq!(draft.auto_tag_name_mode, AutoTagNameMode::English);
    // Editing the draft cannot change live policy or invalidate its caches.
    assert_eq!(
        harness
            .state()
            .auto_tag_read_context()
            .unwrap()
            .settings_version,
        before
    );
    assert_eq!(
        harness.state().settings.auto_tag_name_mode,
        AutoTagNameMode::Both
    );
    assert!(
        harness
            .state()
            .auto_tag_display
            .contains_for_test("auto-tag-preferences")
    );
    assert!(harness.state().tag_apply_suggestion_key.is_some());
    harness.state_mut().tag_view.active = true;
    harness.state_mut().tag_view.last_executed = "seeded".into();
    harness.get_by_label("  OK  ").click();
    harness.run();
    assert!(!harness.state().show_preferences);
    assert_eq!(harness.state().settings.auto_tag_threshold_general, 0.6);
    assert_eq!(harness.state().settings.auto_tag_threshold_character, 0.7);
    assert_eq!(harness.state().settings.auto_tag_threshold_copyright, 0.8);
    assert_eq!(harness.state().settings.auto_tag_cap_general, 12);
    assert_eq!(harness.state().settings.auto_tag_cap_character, 4);
    assert_eq!(harness.state().settings.auto_tag_cap_copyright, 0);
    assert_eq!(
        harness.state().settings.auto_tag_name_mode,
        AutoTagNameMode::English
    );
    assert_eq!(
        harness
            .state()
            .auto_tag_read_context()
            .unwrap()
            .settings_version,
        before.wrapping_add(1)
    );
    assert!(
        !harness
            .state()
            .auto_tag_display
            .contains_for_test("auto-tag-preferences")
    );
    assert!(harness.state().tag_apply_suggestion_key.is_none());
    assert!(harness.state().tag_apply_suggestions.is_empty());
    assert!(!harness.state().tag_view.active);
    let persisted = crate::settings_db::SettingsDb::open(&data_dir)
        .unwrap()
        .load_into_settings()
        .unwrap();
    assert_eq!(persisted.auto_tag_threshold_general, 0.6);
    assert_eq!(persisted.auto_tag_threshold_character, 0.7);
    assert_eq!(persisted.auto_tag_threshold_copyright, 0.8);
    assert_eq!(persisted.auto_tag_cap_general, 12);
    assert_eq!(persisted.auto_tag_cap_character, 4);
    assert_eq!(persisted.auto_tag_cap_copyright, 0);
    assert_eq!(persisted.auto_tag_name_mode, AutoTagNameMode::English);

    // Applying unchanged values is read-only for the display owner.
    let unchanged_version = seed_display(&mut harness.state_mut().app);
    harness
        .state_mut()
        .open_preferences_page(PreferencesPage::AiTagging);
    harness.run();
    harness.get_by_label("  OK  ").click();
    harness.run();
    assert_eq!(
        harness
            .state()
            .auto_tag_read_context()
            .unwrap()
            .settings_version,
        unchanged_version
    );
    assert!(
        harness
            .state()
            .auto_tag_display
            .contains_for_test("auto-tag-preferences")
    );
    assert!(harness.state().tag_apply_suggestion_key.is_some());
}

#[test]
fn auto_tag_preferences_ui_cancel_keeps_live_policy_and_caches() {
    let mut app = crate::app::setup_app_for_test();
    let before = seed_display(&mut app);
    app.open_preferences_page(PreferencesPage::AiTagging);
    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1093.0, 1000.0))
        .build_ui_state(
            |root_ui, app: &mut crate::app::AppTestEnvForTest| {
                app.show_preferences_dialog(&root_ui.ctx().clone());
            },
            app,
        );
    harness.run();
    harness
        .get_by_role_and_label(egui::accesskit::Role::RadioButton, "日本語名")
        .click_accesskit();
    harness.run();
    assert_eq!(
        harness
            .state()
            .pref_state
            .as_ref()
            .unwrap()
            .settings
            .auto_tag_name_mode,
        AutoTagNameMode::Japanese,
        "Cancel must discard an actually edited draft",
    );
    harness.get_by_label("キャンセル").click();
    harness.run();
    assert!(harness.state().show_preferences_discard_confirm);
    harness.get_by_label("破棄して閉じる").click();
    harness.run();
    assert!(!harness.state().show_preferences);
    assert_eq!(
        harness.state().settings.auto_tag_name_mode,
        AutoTagNameMode::Both
    );
    assert_eq!(
        harness
            .state()
            .auto_tag_read_context()
            .unwrap()
            .settings_version,
        before
    );
    assert!(
        harness
            .state()
            .auto_tag_display
            .contains_for_test("auto-tag-preferences")
    );
    assert!(harness.state().tag_apply_suggestion_key.is_some());
}

#[test]
fn auto_tag_preferences_dictionary_controls_only_record_worker_requests() {
    let _data_dir = crate::data_dir::TestDataDirGuard::new();
    let state = super::tests::preferences_state_for_test(&Settings::default());
    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(560.0, 1000.0))
        .build_ui_state(|ui, state| pages::page_ai_tagging(ui, state), state);
    harness.run_steps(3);
    assert!(!harness.state().auto_tag_dictionary_reload_requested);
    assert!(!harness.state().auto_tag_dictionary_folder_requested);
    harness.get_by_label("辞書を読み直す").click();
    harness.run_steps(2);
    assert!(harness.state().auto_tag_dictionary_reload_requested);
    assert!(!harness.state().auto_tag_dictionary_folder_requested);
    harness.get_by_label("上書きの辞書のフォルダを開く").click();
    harness.run_steps(2);
    assert!(harness.state().auto_tag_dictionary_folder_requested);
}

mod gpu_tests {
    use super::*;

    fn snapshot(name: &str, theme: crate::os_theme::ResolvedTheme) {
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let mut state = super::super::tests::preferences_state_for_test(&Settings::default());
        state.tagger_view.status = "導入済み".into();
        state.tagger_view.size = "約 822 MB".into();
        state.tagger_view.path = PathBuf::from(r"C:\mImageViewer\addons\tagger");
        state.tagger_view.can_remove = true;
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(436.0, 850.0))
            .build_ui_state(
                move |ui, state| {
                    crate::os_theme::apply_resolved(ui.ctx(), theme);
                    pages::page_ai_tagging(ui, state);
                },
                state,
            );
        harness.run();
        harness.snapshot(name);
        harness.take_snapshot_results().unwrap();
    }

    #[test]
    fn auto_tag_preferences_snapshot_light() {
        snapshot(
            "auto_tag_preferences_light",
            crate::os_theme::ResolvedTheme::Light,
        );
    }

    #[test]
    fn auto_tag_preferences_snapshot_dark() {
        snapshot(
            "auto_tag_preferences_dark",
            crate::os_theme::ResolvedTheme::Dark,
        );
    }
}
