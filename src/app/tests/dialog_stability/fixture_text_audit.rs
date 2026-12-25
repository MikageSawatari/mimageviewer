//! Variable-text audit: retain real fixture resources, never redirect their writes.
use super::*;

// Source-reading inventory, not a claim of byte-identical output on different PCs.
const RETAINED: &[(&str, &str)] = &[
    (
        "viewer-derived / export_dialog",
        "cases_stage2_late_viewer::viewer and cases_stage2_late_export::export write genuine PNG/JPEG sources; export source_dir/output_dir_text retain that disposable directory",
    ),
    (
        "book_video_append_confirm / _long",
        "cases_stage2_late::open_book_video_append uses a disposable book_root and verifies no append worker; the normal admission path may inspect the shelf",
    ),
    (
        "book_manager / book_reorder / book_manager_delete_confirm / flipbook_export*",
        "cases_stage2_early::book_reorder and cases_stage2_late_animation::export retain the disposable bookshelf; no shared fixed on-disk shelf",
    ),
    (
        "sidecar_restore",
        "cases_stage2_early::sidecar invokes activate_live_sidecar_restore_for_test against its disposable directory",
    ),
    (
        "clipboard_capture*",
        "Harness::new overrides capture destinations with a disposable directory; clipboard fixture may save, so the shared override must not target a fixed real path. Capture preference drafts separately use fixed visible paths",
    ),
    (
        "omitted_entries",
        "cases_stage2_late retains current-folder identity; changing this to a foreign folder could enter normal App directory-observation paths",
    ),
    (
        "caption_progress / transcript_progress",
        "product test builders own private job target paths; caption/auto-tag before_frame resets elapsed display clocks, transcript current target is a fixed basename; no new product seam added",
    ),
    (
        "settings_restore / preferences_transfer*",
        "settings_restore::for_dialog_stability supplies fixed candidates/state; real backup enumeration is not substituted with a shared directory",
    ),
    (
        "model/addon pages",
        "Harness::new calls dialog_stability_prepare_model_addons; PreferencesState::for_dialog_stability seeds GPU/font/audio state. Compile-time version/architecture strings remain machine/build dependent",
    ),
    (
        "preview / external tools",
        "image_combine has real elapsed preview work budgets; preferences has real font/external-tool debounce and completion paths. These can change completion timing; logical Clock does not advance workers",
    ),
];

#[test]
fn dialog_stability_selftest_fixture_text_audit() {
    assert_eq!(
        display_path("dialog-source").to_string_lossy(),
        r"C:\miv-dialog-fixture\dialog-source"
    );
    for (cases, reason) in RETAINED {
        assert!(!cases.is_empty() && !reason.is_empty());
        eprintln!("fixture-text retained cases={cases} reason={reason}");
    }
    // UUIDs created by SmartFolderDefinition/FavoriteEntry identify rows, not visible names.
    // Selection labels, filenames, progress counts and synthetic errors are literal fixture text.
}
