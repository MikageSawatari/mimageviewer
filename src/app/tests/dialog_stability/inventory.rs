//! Source-backed modal reasons, including explicitly deferred stage-2 coverage.
use std::collections::BTreeSet;

enum Coverage {
    Cases(&'static [&'static str]),
    NotWindow(&'static str),
    Unavailable(&'static str),
    Pending(&'static str),
}

use Coverage::{Cases, NotWindow, Pending, Unavailable};

// A fixed ceiling, never calculated from the table. Coverage may improve;
// adding another deferred reason requires an explicit scope decision.
const MAX_PENDING: usize = 88;

const INVENTORY: &[(&str, Coverage)] = &[
    ("help_ask", Cases(&["help_ask"])),
    (
        "content_restore",
        Cases(&["content_restore_overflow", "content_restore_choices"]),
    ),
    ("preferences", Cases(&["preferences"])),
    ("folder_targets", Cases(&["folder_targets"])),
    ("thumb_quality", Cases(&["thumb_quality"])),
    ("favorites_editor", Cases(&["favorites_editor"])),
    ("smart_folder_editor", Cases(&["smart_folder_editor"])),
    (
        "subfolder_expansion_dialog",
        Cases(&["subfolder_expansion_dialog"]),
    ),
    ("file_organize", Cases(&["file_organize"])),
    ("tag_editor", Cases(&["tag_editor"])),
    ("metadata_transfer", Cases(&["metadata_transfer"])),
    ("fav_add", Cases(&["fav_add"])),
    ("first_setup", Cases(&["first_setup"])),
    ("caption_delete", Cases(&["caption_delete"])),
    (
        "video_upscale",
        Cases(&["video_upscale", "video_upscale_choices"]),
    ),
    (
        "book_order",
        NotWindow("Save-in-progress input blocker, no window."),
    ),
    (
        "book_structural_op",
        NotWindow("Structural-operation input blocker, no window."),
    ),
    (
        "book_append_undo",
        NotWindow("Append-undo input blocker, no window."),
    ),
    (
        "metadata_cleanup_pending",
        NotWindow("Pending cleanup state only, no window."),
    ),
    (
        "new_folder",
        NotWindow("Native Windows dialog; constructing this state opens a real OS window."),
    ),
    (
        "rename",
        NotWindow("Native Windows dialog; constructing this state opens a real OS window."),
    ),
    (
        "fullscreen_tag_picker",
        NotWindow("Contents of the fullscreen tag panel, not a window."),
    ),
    (
        "flipbook",
        NotWindow("Fullscreen flipbook workspace, not a dialog."),
    ),
    (
        "loop_anim",
        NotWindow("Fullscreen animation workspace, not a dialog."),
    ),
    (
        "grid_context_menu",
        NotWindow("Grid popup menu, not a dialog."),
    ),
    (
        "depth_export",
        Unavailable("Requires GPU depth resources; the headless fixture has no GPU."),
    ),
    (
        "transcript_modal",
        Pending(
            "Stage 2: both transcript deletion and model acquisition need inert ASR setup; stage 1 covers caption deletion only.",
        ),
    ),
    (
        "auto_tag_remove",
        Pending(
            "Stage 2: inject removal scope/counts; stage 1 covers the simpler caption-deletion flow.",
        ),
    ),
    (
        "auto_tag_model",
        Pending(
            "Stage 2: inert model-acquisition states must avoid downloads; stage 1 excludes acquisition dialogs.",
        ),
    ),
    (
        "image_folder_zip",
        Pending(
            "Stage 2: inject archive-operation progress without workers; stage 1 excludes conversion progress.",
        ),
    ),
    (
        "book_composition_editor",
        Pending(
            "Stage 2: seed book compositions and audit editing controls; stage 1 excludes composition workflows.",
        ),
    ),
    (
        "everything_search",
        Pending(
            "Stage 2: fixed search progress without Everything requests; stage 1 excludes search-progress transitions.",
        ),
    ),
    (
        "clipboard_capture_selection",
        Pending(
            "Stage 2: seed captured pixels without clipboard access; stage 1 excludes capture workflows.",
        ),
    ),
    (
        "cover_crop",
        Pending("Stage 2: seed image/crop resources; stage 1 excludes image-preview editors."),
    ),
    (
        "sidecar_restore",
        Pending(
            "Stage 2: fixed restore decisions without applying files; stage 1 exercises content restore instead.",
        ),
    ),
    (
        "remote_session",
        Pending(
            "Stage 2: inert remote-session state without network activity; stage 1 excludes remote workflows.",
        ),
    ),
    (
        "remote_connection",
        Pending(
            "Stage 2: inert connection states without network activity; stage 1 excludes remote workflows.",
        ),
    ),
    (
        "stats",
        Pending(
            "Stage 2: seed statistics without real scans; stage 1 prioritizes prior regressions and selection controls.",
        ),
    ),
    (
        "smart_folder_create_name",
        Pending(
            "Stage 2: child-window fixture and name-control audit; stage 1 covers the smart-folder editor parent.",
        ),
    ),
    (
        "smart_folder_rule_draft",
        Pending(
            "Stage 2: child rule-draft fixture and choice audit; stage 1 covers the smart-folder editor parent.",
        ),
    ),
    (
        "tag_apply",
        Pending(
            "Stage 2: seed suggestions and audit selection choices; stage 1 covers tag management only.",
        ),
    ),
    (
        "name_part",
        Pending(
            "Stage 2: seed filename-part rows and choice policy; stage 1 excludes filename-edit workflows.",
        ),
    ),
    (
        "open_folder",
        Pending(
            "Stage 2: audit location suggestions without navigation; stage 1 covers favorites naming.",
        ),
    ),
    (
        "book_manager",
        Pending(
            "Stage 2: seed book rows without scans and audit controls; stage 1 excludes book management.",
        ),
    ),
    (
        "book_reorder",
        Pending("Stage 2: seed book ordering without saving; stage 1 excludes book management."),
    ),
    (
        "agent_registration",
        Pending(
            "Stage 2: inject registration status without network/OS changes; stage 1 excludes integration dialogs.",
        ),
    ),
    (
        "preferences_discard_confirm",
        Pending(
            "Stage 2: child confirmation with parent reason precedence; stage 1 covers preferences alone.",
        ),
    ),
    (
        "external_tool_preparing",
        Pending(
            "Stage 2: fixed preparation state without spawning tools; stage 1 excludes external-tool flows.",
        ),
    ),
    (
        "external_tool_launch_confirmation",
        Pending(
            "Stage 2: inert launch confirmation without execution; stage 1 excludes external-tool flows.",
        ),
    ),
    (
        "external_tool_picker",
        Pending(
            "Stage 2: seed tool choices and audit side effects; stage 1 excludes external-tool flows.",
        ),
    ),
    (
        "external_tool_materialize_progress",
        Pending(
            "Stage 2: inject materialization progress without extraction; stage 1 excludes external-tool flows.",
        ),
    ),
    (
        "settings_restore",
        Pending(
            "Stage 2: isolated backup fixtures without restoring settings; stage 1 excludes recovery workflows.",
        ),
    ),
    (
        "rename_migration_recovery",
        Pending(
            "Stage 2: inject recovery state without renaming files; stage 1 excludes recovery workflows.",
        ),
    ),
    (
        "collection_operation_modal",
        Pending(
            "Stage 2: all operation variants need inert completion sinks; stage 1 excludes collections.",
        ),
    ),
    (
        "collection_manager",
        Pending("Stage 2: seed collection rows without mutations; stage 1 excludes collections."),
    ),
    (
        "collection_reorder",
        Pending("Stage 2: seed collection order without saving; stage 1 excludes collections."),
    ),
    (
        "settings_boot_problem_notice",
        Pending(
            "Stage 2: inject boot diagnostics without altering settings; stage 1 covers first setup only.",
        ),
    ),
    (
        "operation_customize",
        Pending(
            "Stage 2: audit customization pages and child windows; stage 1 covers preferences only.",
        ),
    ),
    (
        "operation_customize_discard_confirm",
        Pending(
            "Stage 2: child confirmation under customization parent; stage 1 excludes customization pages.",
        ),
    ),
    (
        "mouse_nav_migration_prompt",
        Pending(
            "Stage 2: inject migration choices without persisting; stage 1 covers first setup only.",
        ),
    ),
    (
        "whats_new",
        Pending(
            "Stage 2: seed release-note content without startup work; stage 1 covers first setup only.",
        ),
    ),
    (
        "network_data_dir_notice",
        Pending(
            "Stage 2: inject notice without probing network paths; stage 1 covers first setup only.",
        ),
    ),
    (
        "context_shortcuts_help",
        Pending(
            "Stage 2: seed context-specific help content; stage 1 covers manual questions only.",
        ),
    ),
    (
        "toolbar_reset_confirm",
        Pending(
            "Stage 2: seed reset confirmation without saving; stage 1 excludes reset confirmations.",
        ),
    ),
    (
        "quick_folder_missing",
        Pending(
            "Stage 2: seed missing-folder prompt without probes; stage 1 excludes path-recovery prompts.",
        ),
    ),
    (
        "cache_manager",
        Pending(
            "Stage 2: fixed cache statistics without scans; stage 1 excludes cache management.",
        ),
    ),
    (
        "ref_board_manager",
        Pending("Stage 2: seed board records without writes; stage 1 excludes reference boards."),
    ),
    (
        "ref_board_settings",
        Pending(
            "Stage 2: seed board settings and audit choices; stage 1 excludes reference boards.",
        ),
    ),
    (
        "archive_cache_manager",
        Pending(
            "Stage 2: fixed archive cache rows without cleanup; stage 1 excludes cache management.",
        ),
    ),
    (
        "epub_cache_manager",
        Pending(
            "Stage 2: fixed EPUB cache rows without cleanup; stage 1 excludes cache management.",
        ),
    ),
    (
        "metadata_cleanup",
        Pending(
            "Stage 2: inject cleanup scope/counts without deletion; stage 1 covers metadata transfer only.",
        ),
    ),
    (
        "cache_creator",
        Pending(
            "Stage 2: inject cache-generation phases without workers; stage 1 excludes cache management.",
        ),
    ),
    (
        "archive_convert",
        Pending(
            "Stage 2: fixed conversion phases with inert channels; stage 1 excludes archive conversion.",
        ),
    ),
    (
        "epub_convert",
        Pending(
            "Stage 2: fixed EPUB conversion phases with inert channels; stage 1 excludes conversion workflows.",
        ),
    ),
    (
        "delete_confirm",
        Pending(
            "Stage 2: seed targets without deleting real files; stage 1 covers caption deletion only.",
        ),
    ),
    (
        "edit_bundle_paste_pending",
        Pending(
            "Stage 2: seed decisions without clipboard access/applying edits; stage 1 excludes edit bundles.",
        ),
    ),
    (
        "edit_bundle_apply_pending",
        Pending(
            "Stage 2: inject apply confirmation without writes; stage 1 excludes edit bundles.",
        ),
    ),
    (
        "edit_bundle_bulk_pending",
        Pending(
            "Stage 2: inject bulk-edit phases with inert completion; stage 1 excludes edit bundles.",
        ),
    ),
    (
        "rotation_reset_confirm",
        Pending(
            "Stage 2: fixed reset targets without writes; stage 1 excludes reset confirmations.",
        ),
    ),
    (
        "folder_order_reset",
        Pending(
            "Stage 2: fixed order-reset targets without writes; stage 1 excludes reset confirmations.",
        ),
    ),
    (
        "reading_history_clear_confirm",
        Pending(
            "Stage 2: fixed history-clear scope without deletion; stage 1 excludes reset confirmations.",
        ),
    ),
    (
        "pdf_password",
        Pending(
            "Stage 2: seed password request without opening a PDF; stage 1 excludes password workflows.",
        ),
    ),
    (
        "about",
        Pending(
            "Stage 2: audit links in informational windows; stage 1 prioritizes regression/selection dialogs.",
        ),
    ),
    (
        "update",
        Pending(
            "Stage 2: set visibility only, never start update checks; stage 1 excludes update/network workflows.",
        ),
    ),
    (
        "tray_enabled_notice",
        Pending(
            "Stage 2: seed tray notice without OS integration; stage 1 covers first setup only.",
        ),
    ),
    (
        "slot_save",
        Pending(
            "Stage 2: seed slot choices without saving; stage 1 excludes adjustment preset workflows.",
        ),
    ),
    (
        "favorite_default_clear_confirm",
        Pending(
            "Stage 2: seed default-clear confirmation without writes; stage 1 covers favorite management only.",
        ),
    ),
    (
        "export_dialog",
        Pending(
            "Stage 2: seed preview and audit destination controls; stage 1 excludes export workflows.",
        ),
    ),
    (
        "export_batch_dialog",
        Pending(
            "Stage 2: seed batch settings and audit nested choices; stage 1 excludes export workflows.",
        ),
    ),
    (
        "image_combine",
        Pending(
            "Stage 2: seed composition images and audit preview controls; stage 1 excludes image-preview editors.",
        ),
    ),
    (
        "export_pending",
        Pending(
            "Stage 2: inject export progress with inert completion; stage 1 excludes export workflows.",
        ),
    ),
    (
        "mask_detect",
        Pending(
            "Stage 2: inject detection phases without AI work; stage 1 excludes local adjustments.",
        ),
    ),
    (
        "local_adjust_add_layer",
        Pending(
            "Stage 2: seed layer choices without image processing; stage 1 excludes local adjustments.",
        ),
    ),
    (
        "local_adjust_change_mask",
        Pending(
            "Stage 2: seed mask choices without image processing; stage 1 excludes local adjustments.",
        ),
    ),
    (
        "local_adjust_effect_picker",
        Pending("Stage 2: audit effects and nested options; stage 1 excludes local adjustments."),
    ),
    (
        "delete_pending",
        Pending(
            "Stage 2: fixed deletion progress with no-op sink; stage 1 excludes filesystem deletion progress.",
        ),
    ),
    (
        "batch_convert",
        Pending(
            "Stage 2: fixed archive batch phases without workers; stage 1 excludes conversion workflows.",
        ),
    ),
    (
        "epub_batch_convert",
        Pending(
            "Stage 2: fixed EPUB batch phases without workers; stage 1 excludes conversion workflows.",
        ),
    ),
    (
        "subfolder_expansion_pending",
        Pending(
            "Stage 2: fixed scan progress without scanning; stage 1 covers expansion settings only.",
        ),
    ),
    (
        "subfolder_expansion_confirm_pending",
        Pending("Stage 2: seed result confirmation; stage 1 covers expansion settings only."),
    ),
    (
        "smart_folder_transition",
        Pending(
            "Stage 2: seed root transitions without workers; stage 1 covers smart-folder editing only.",
        ),
    ),
    (
        "saved_group_open",
        Pending("Stage 2: seed opening phases without navigation; stage 1 excludes group opening."),
    ),
    (
        "smart_folder_pending",
        Pending("Stage 2: fixed progress without scans; stage 1 covers smart-folder editing only."),
    ),
    (
        "smart_folder_prepare_pending",
        Pending("Stage 2: fixed preparation phases; stage 1 covers smart-folder editing only."),
    ),
    (
        "smart_folder_confirm_pending",
        Pending("Stage 2: fixed confirmation choices; stage 1 covers smart-folder editing only."),
    ),
    (
        "subfolder_expansion_install_pending",
        Pending(
            "Stage 2: inject install progress without changing files; stage 1 covers expansion settings only.",
        ),
    ),
    (
        "editing_addon_install",
        Pending(
            "Stage 2: inject addon acquisition without downloads; stage 1 excludes acquisition dialogs.",
        ),
    ),
    (
        "vlm_model_setup",
        Pending(
            "Stage 2: inert VLM acquisition without downloads; stage 1 excludes acquisition dialogs.",
        ),
    ),
    (
        "depth_model_setup",
        Pending(
            "Stage 2: inert depth acquisition without GPU/downloads; stage 1 excludes acquisition dialogs.",
        ),
    ),
    (
        "ai_colorize_model_setup",
        Pending(
            "Stage 2: inert colorization acquisition without downloads; stage 1 excludes acquisition dialogs.",
        ),
    ),
    (
        "mangajanai_model_setup",
        Pending(
            "Stage 2: inert upscale-model acquisition without downloads; stage 1 excludes acquisition dialogs.",
        ),
    ),
    (
        "user_upscale_models",
        Pending(
            "Stage 2: model management and all children need inert fixtures; stage 1 excludes acquisition dialogs.",
        ),
    ),
    (
        "text_subdialog",
        Pending(
            "Stage 2: all six subdialogs need separate fixtures/choice audits; stage 1 excludes text editing.",
        ),
    ),
    (
        "omitted_entries",
        Pending(
            "Stage 2: seed omitted-entry rows without scanning; stage 1 excludes folder-scan diagnostics.",
        ),
    ),
];

/// Tokenize one reason-producing function. Comments (including nested block
/// comments) and strings cannot introduce fake braces or return sites. This
/// follows the small literal-return grammar used by the modal predicate.
fn function_tokens<'a>(source: &'a str, name: &str) -> Vec<&'a str> {
    let declaration = format!("fn {name}(");
    let start = source.find(&declaration).expect("modal function exists");
    let body = source[start..].find('{').expect("modal function body") + start;
    let bytes = source.as_bytes();
    let mut cursor = body;
    let mut depth = 0;
    let mut tokens = Vec::new();
    while cursor < bytes.len() {
        if bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
            continue;
        }
        if bytes[cursor..].starts_with(b"//") {
            while cursor < bytes.len() && bytes[cursor] != b'\n' {
                cursor += 1;
            }
            continue;
        }
        if bytes[cursor..].starts_with(b"/*") {
            cursor += 2;
            let mut nesting = 1;
            while cursor < bytes.len() && nesting > 0 {
                if bytes[cursor..].starts_with(b"/*") {
                    nesting += 1;
                    cursor += 2;
                } else if bytes[cursor..].starts_with(b"*/") {
                    nesting -= 1;
                    cursor += 2;
                } else {
                    cursor += 1;
                }
            }
            assert_eq!(nesting, 0, "unclosed source comment");
            continue;
        }
        let start = cursor;
        if bytes[cursor] == b'"' {
            cursor += 1;
            loop {
                match bytes.get(cursor) {
                    Some(b'\\') => cursor += 2,
                    Some(b'"') => {
                        cursor += 1;
                        break;
                    }
                    Some(_) => cursor += 1,
                    None => panic!("unclosed source literal"),
                }
            }
        } else if bytes[cursor].is_ascii_alphabetic() || bytes[cursor] == b'_' {
            while cursor < bytes.len()
                && (bytes[cursor].is_ascii_alphanumeric() || bytes[cursor] == b'_')
            {
                cursor += 1;
            }
        } else {
            cursor += source[cursor..].chars().next().unwrap().len_utf8();
        }
        let token = &source[start..cursor];
        tokens.push(token);
        match token {
            "{" => depth += 1,
            "}" => {
                depth -= 1;
                if depth == 0 {
                    return tokens;
                }
            }
            _ => {}
        }
    }
    panic!("unclosed modal function {name}");
}

fn literal(token: &str) -> Option<&str> {
    token.strip_prefix('"')?.strip_suffix('"')
}

fn source_reasons(source: &str) -> Vec<&str> {
    let tokens = function_tokens(source, "modal_dialog_block_reason_filtered");
    let mut reasons = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        let Some(reason) = literal(token) else {
            continue;
        };
        let before = &tokens[..index];
        if before.ends_with(&["=", ">"]) || before.ends_with(&["return", "Some", "("]) {
            reasons.push(reason);
        }
    }
    let wrapper = function_tokens(source, "modal_dialog_block_reason_including_menus");
    for call in wrapper.windows(4) {
        if call[0] == "then_some" && call[1] == "(" && call[3] == ")" {
            reasons.push(literal(call[2]).expect("literal extra modal reason"));
        }
    }
    reasons
}

#[test]
fn dialog_stability_inventory_matches_source() {
    let source = include_str!("../../../app.rs");
    let reasons = source_reasons(source);
    let scanned: BTreeSet<_> = reasons.iter().copied().collect();
    assert_eq!(
        scanned.len(),
        reasons.len(),
        "duplicate modal reason in source"
    );
    assert_eq!(
        scanned.len(),
        114,
        "modal reason universe changed; review scope"
    );

    let mut classified = BTreeSet::new();
    let mut pending = 0;
    for (reason, coverage) in INVENTORY {
        assert!(
            classified.insert(*reason),
            "duplicate inventory reason: {reason}"
        );
        match coverage {
            Cases(names) => assert!(!names.is_empty(), "empty cases for {reason}"),
            NotWindow(why) | Unavailable(why) => {
                assert!(!why.trim().is_empty(), "missing explanation for {reason}");
            }
            Pending(why) => {
                pending += 1;
                assert!(
                    why.contains("Stage 2:") && why.contains("stage 1"),
                    "explain deferred scope: {reason}: {why}"
                );
                eprintln!("dialog_stability pending: {reason}: {why}");
            }
        }
    }
    assert_eq!(
        classified, scanned,
        "missing, removed, or unclassified modal reason"
    );
    assert!(
        pending <= MAX_PENDING,
        "Pending increased: {pending} > {MAX_PENDING}"
    );
}

#[test]
fn dialog_stability_inventory_case_references_exist() {
    let cases = super::cases();
    let mut available = BTreeSet::new();
    for case in &cases {
        assert!(available.insert(case.name), "duplicate case: {}", case.name);
    }
    let mut referenced = BTreeSet::new();
    for (reason, coverage) in INVENTORY {
        if let Cases(names) = coverage {
            let mut local = BTreeSet::new();
            for name in *names {
                assert!(
                    local.insert(*name),
                    "duplicate case reference for {reason}: {name}"
                );
                assert!(
                    available.contains(name),
                    "nonexistent case for {reason}: {name}"
                );
                referenced.insert(*name);
            }
        }
    }
    assert_eq!(
        available, referenced,
        "case missing from the modal inventory"
    );
    for exception in super::known::KNOWN.iter().chain(super::known::ALLOWED) {
        assert!(
            available.contains(exception.case),
            "exception references missing case: {}",
            exception.case
        );
        assert!(
            !exception.reason.trim().is_empty(),
            "exception requires a reason/backlog reference"
        );
    }
}

#[test]
fn dialog_stability_inventory_parser_ignores_comments_and_conditions() {
    let source = r#"
        fn modal_dialog_block_reason_filtered() {
            // return Some("comment"); }
            /* nested /* => "comment" */ } */
            macro_rules! first { ($name:literal) => { return Some($name); }; }
            if ready { return Some("direct"); }
            first![reason() == Some("condition") => "macro"];
            let example = "return Some(\"example\"); }";
        }
        fn modal_dialog_block_reason_including_menus() {
            visible().then_some("omitted_entries")
        }
    "#;
    assert_eq!(
        source_reasons(source),
        ["direct", "macro", "omitted_entries"]
    );
}
