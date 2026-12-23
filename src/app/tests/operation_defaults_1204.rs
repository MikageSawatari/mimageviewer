use super::App;
use crate::operation_customize_share::{OperationCustomizeBundle, diff};
use crate::ring_shortcut::{RingActionId, RingShortcutContext};
use crate::settings::Settings;
use crate::settings_db::{BootSource, DataDirOverrideGuard};

#[test]
fn pristine_install_has_no_operation_difference_or_mouse_navigation_prompt() {
    let _env = DataDirOverrideGuard::new();
    let loaded = Settings::load_with_meta();
    assert_eq!(loaded.meta.boot_source, BootSource::CleanInstall);
    assert!(
        diff(
            &OperationCustomizeBundle::defaults(),
            &OperationCustomizeBundle::from_settings(&loaded.settings)
        )
        .is_empty()
    );
    assert!(!App::should_show_mouse_nav_migration_prompt(
        &loaded.settings,
        &loaded.meta
    ));
}

#[test]
fn resetting_operation_defaults_survives_existing_db_boot_without_mouse_prompt() {
    let env = DataDirOverrideGuard::new();
    let mut settings = Settings::load();
    settings.ring_shortcuts.mouse_nav_prompt_done = false;
    settings.ring_shortcuts.mouse_buttons_grid.back = RingActionId::GridParentFolder;
    settings.ring_shortcuts.mouse_buttons_image.forward = RingActionId::ImageHome;
    settings.ring_shortcuts.mouse_buttons_video.middle = RingActionId::VideoMute;
    // Persist the customized baseline first: a failed reset write must not
    // pass by reloading the clean defaults already written by first boot.
    assert!(settings.save_checked());
    let standard = OperationCustomizeBundle::defaults();
    standard.apply_to(&mut settings);
    assert!(settings.save_checked());
    assert!(env.path().join("settings.db").exists());

    crate::settings_db::reset_global_for_test();
    let reloaded = Settings::load_with_meta();
    assert_eq!(reloaded.meta.boot_source, BootSource::LoadedExistingDb);
    assert!(
        diff(
            &standard,
            &OperationCustomizeBundle::from_settings(&reloaded.settings)
        )
        .is_empty()
    );
    assert!(!App::should_show_mouse_nav_migration_prompt(
        &reloaded.settings,
        &reloaded.meta
    ));
    for &context in RingShortcutContext::all() {
        let buttons = reloaded
            .settings
            .ring_shortcuts
            .mouse_button_profile(context);
        assert_eq!(buttons.back, RingActionId::GridHistoryBack);
        assert_eq!(buttons.forward, RingActionId::GridHistoryForward);
        assert_eq!(buttons.middle, RingActionId::None);
    }
}

#[test]
fn legacy_unacknowledged_existing_db_still_requires_mouse_navigation_choice() {
    let _env = DataDirOverrideGuard::new();
    // Missing old settings must keep serde's unacknowledged default, rather
    // than silently adopting the clean-install acknowledgement.
    let legacy: Settings = serde_json::from_str("{}").unwrap();
    assert!(!legacy.ring_shortcuts.mouse_nav_prompt_done);
    assert!(legacy.save_checked());
    crate::settings_db::reset_global_for_test();
    let loaded = Settings::load_with_meta();
    assert_eq!(loaded.meta.boot_source, BootSource::LoadedExistingDb);
    assert!(App::should_show_mouse_nav_migration_prompt(
        &loaded.settings,
        &loaded.meta
    ));
    for &context in RingShortcutContext::all() {
        let buttons = loaded.settings.ring_shortcuts.mouse_button_profile(context);
        assert_eq!(buttons.back, RingActionId::TreeFolderPrev);
        assert_eq!(buttons.forward, RingActionId::TreeFolderNext);
    }
}

#[test]
fn acknowledged_existing_db_keeps_custom_mouse_assignments() {
    let _env = DataDirOverrideGuard::new();
    let mut settings = Settings::load();
    settings.ring_shortcuts.mouse_buttons_grid.back = RingActionId::GridParentFolder;
    settings.ring_shortcuts.mouse_buttons_image.forward = RingActionId::ImageHome;
    settings.ring_shortcuts.mouse_buttons_video.middle = RingActionId::VideoMute;
    let expected = settings.ring_shortcuts.clone();
    assert!(settings.save_checked());
    crate::settings_db::reset_global_for_test();
    let loaded = Settings::load_with_meta();
    assert_eq!(loaded.meta.boot_source, BootSource::LoadedExistingDb);
    assert_eq!(loaded.settings.ring_shortcuts, expected);
    assert!(!App::should_show_mouse_nav_migration_prompt(
        &loaded.settings,
        &loaded.meta
    ));
}
