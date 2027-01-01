//! mImageViewer application library.
//!
//! The executable target is intentionally a thin wrapper around [`run`].
//! Keeping the module graph here lets application builds, unit tests, and
//! integration tests share one compiled crate instead of compiling the same
//! modules independently from both `main.rs` and `lib.rs`.

/// Windows' process heap serialises large allocations behind one lock, and this app
/// allocates from many threads at once: decode workers hand back megabyte buffers while
/// the UI thread wants a few hundred kilobytes to draw the next page.
///
/// Measured on 2026-09-05, that lock was the page-turn hitch. Spans that allocated ran at
/// 12% busy - time passing without cycles accruing - while the arithmetic between them,
/// microseconds away on the same thread, ran at 98%. Removing one allocation from the
/// hot path took its span from 12% to 96% busy, and the same signature then showed up in
/// other spans that allocate, because the contention is the heap rather than any one
/// caller.
///
/// mimalloc gives each thread its own arena, so the contention has nowhere to happen
/// rather than being moved from one caller to the next.
#[cfg(not(test))]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[cfg(test)]
mod log_cost_bench;

#[cfg(test)]
#[global_allocator]
static GLOBAL: log_cost_bench::CountingAllocator = log_cost_bench::CountingAllocator;

#[path = "../config/miv-sound.rs"]
pub(crate) mod miv_sound_config;
pub mod sound_effects;

#[cfg(test)]
mod debug_assert_audit;
#[cfg(test)]
mod diagnostic_entry_tests;
mod diagnostic_time;
mod help_ask;
#[doc(hidden)]
pub use ui_dialogs::draw_help_ask_snapshot_fixture;

#[cfg(test)]
mod allocator_tests {
    #[test]
    fn linked_mimalloc_is_v3_5_3() {
        // Call the public C API in the same static library as GLOBAL. This
        // checks the linked implementation, rather than just a source header.
        unsafe extern "C" {
            fn mi_version() -> std::ffi::c_int;
        }
        assert_eq!(unsafe { mi_version() }, 30503);
    }
}

#[cfg(test)]
mod egui037_stage4_gpu_tests;
mod egui_output;
mod gpu_startup_diagnostics;
mod previous_run_diagnostics;
mod render_failure_diagnostics;
mod run_native_failure;
#[cfg(windows)]
mod session_end;
#[cfg(all(test, windows))]
mod startup_scale_parity_tests;
mod ui_previous_run_notice;
pub use run_native_failure::PreparedRunExit;
#[cfg(test)]
#[path = "../tests/support/gpu_test_group.rs"]
pub(crate) mod test_gpu_group;
#[cfg(test)]
mod test_native_focus;
#[cfg(test)]
mod test_parts;
#[cfg(test)]
#[path = "../tests/support/ui_harness.rs"]
mod test_ui_harness;
#[cfg(test)]
pub(crate) mod test_ui {
    pub(crate) use super::test_ui_harness::*;

    // Shared only by the 1212 headless input fixtures. Preserve deliberately supplied times.
    pub(crate) fn run_1212_pass(
        ctx: &egui::Context,
        mut input: egui::RawInput,
        run: impl FnMut(&egui::Context),
    ) -> egui::FullOutput {
        input
            .time
            .get_or_insert_with(|| ctx.input(|input| input.time) + 1.0 / 60.0);
        ctx.run_pass(input, run)
    }
    pub(crate) fn run_1212_ui(
        ctx: &egui::Context,
        mut input: egui::RawInput,
        run: impl FnMut(&mut egui::Ui),
    ) -> egui::FullOutput {
        input
            .time
            .get_or_insert_with(|| ctx.input(|input| input.time) + 1.0 / 60.0);
        ctx.run_ui(input, run)
    }

    pub(crate) fn begin_1212_pass(ctx: &egui::Context, mut input: egui::RawInput) {
        input
            .time
            .get_or_insert_with(|| ctx.input(|input| input.time) + 1.0 / 60.0);
        ctx.begin_pass(input);
    }

    /// Retain paint/platform observations from a fixture with no renderer.
    /// Texture upload/submission tests must consume their deltas instead of using this helper.
    pub(crate) fn headless_paint_output(mut output: egui::FullOutput) -> egui::FullOutput {
        egui::FullOutput {
            textures_delta: std::mem::take(&mut output.textures_delta),
            ..Default::default()
        }
        .drop_without_applying_deltas();
        output
    }
}
mod seekbar_wheel;
mod wgpu_backend_policy;
mod wheel_input;

pub mod activity_gate;
pub mod addon;
pub mod adjustment;
pub mod adjustment_db;
pub mod ai;
pub mod ai_caption_db;
mod app;
pub mod asr_addon;
pub(crate) mod auto_tag_display_cache;
#[cfg(windows)]
pub(crate) mod auto_tag_job;
mod auto_tag_listing;
mod auto_tag_panel;
pub(crate) mod auto_tag_store;
mod auto_tag_suggestions;
pub(crate) mod auto_tag_upgrade;
pub mod auto_tags;
pub(crate) mod caption_display_cache;
mod content_category_filter;
#[cfg(test)]
mod file_list_bench_tests;
pub(crate) mod file_list_db;
pub(crate) mod file_list_eligibility;
pub(crate) mod file_list_migration;
pub(crate) mod file_list_observation;
pub(crate) mod file_list_places;
pub(crate) mod file_list_scan;
pub(crate) mod file_list_supervisor;
pub(crate) mod idle_prepare;
mod owned_files;
pub use auto_tag_panel::draw_auto_tag_snapshot_fixture;
#[doc(hidden)]
pub use ui_dialogs::agent_integration::draw_agent_auto_tag_manual_fixture;
#[doc(hidden)]
pub use ui_dialogs::preferences::draw_auto_tag_preferences_manual_fixture;
#[doc(hidden)]
pub use ui_main::draw_content_category_facet_fixture;
#[doc(hidden)]
pub use ui_metadata_panel::draw_auto_tag_metadata_manual_fixture;
pub(crate) mod cover_auto_crop;
pub(crate) mod cover_auto_material;
pub(crate) mod cover_auto_sample;
pub mod cover_identity;
pub(crate) mod cover_rotation_cache;
pub mod cover_source_scope;
pub mod cvd_sim;
pub mod depth_addon;
pub(crate) mod depth_estimation;
pub(crate) mod depth_preprocess;
pub mod derived_text;
pub mod detached_window_geometry;
pub(crate) mod feedback;
pub mod hq_model_addon;
pub mod light_v6_colorize_addon;
pub(crate) mod main_drop_target;
pub mod mangajanai_addon;
pub mod mangajanai_trt_addon;
pub mod sana_colorize_addon;
pub(crate) mod stem_addon;
pub mod tag_dictionary;
pub mod tagger_addon;
pub mod transcript_db;
pub(crate) mod transcript_display;
pub(crate) mod transcript_display_cache;
pub(crate) mod transcript_panel;
pub mod ui_sana_colorize;
#[doc(hidden)]
pub use feedback::draw_ai_failure_feedback_snapshot_fixture;
pub mod editor_file;
pub mod editor_format;
#[cfg(windows)]
pub(crate) mod job_process;
#[cfg(feature = "dev-tools")]
pub mod raw;
#[cfg(not(feature = "dev-tools"))]
pub(crate) mod raw;
pub mod raw_format;
/// 一括書き出しの要求が必ず伴う借用。`app` module 自体は非公開なのでここで出す。
pub use app::LocalAiActivityLease;
pub use app::draw_audio_thumbnail_indicator_snapshot_fixture;
pub use app::draw_collection_placeholder_snapshot_fixture;
#[doc(hidden)]
pub use app::draw_container_type_icon_snapshot_fixture;
#[doc(hidden)]
pub use app::draw_list_video_preview_snapshot_fixture;
pub use app::draw_thumbnail_filename_width_snapshot_fixture;
#[doc(hidden)]
pub use app::draw_thumbnail_image_names_snapshot_fixture;
#[doc(hidden)]
pub use app::draw_thumbnail_name_style_snapshot_fixture;
#[doc(hidden)]
pub use app::draw_video_thumbnail_indicator_snapshot_fixture;
pub use ui_dialogs::agent_integration::draw_agent_integration_snapshot_fixture;
pub use ui_dialogs::agent_integration::draw_agent_registration_snapshot_fixture;
#[doc(hidden)]
pub use ui_dialogs::preferences::draw_book_cover_only_snapshot_fixture;
#[doc(hidden)]
pub use ui_dialogs::preferences::draw_book_resume_meter_settings_snapshot_fixture;
pub use ui_dialogs::preferences::draw_file_organize_destinations_settings_snapshot_fixture;
#[doc(hidden)]
pub use ui_dialogs::preferences::draw_folder_thumb_layout_settings_snapshot_fixture;
#[doc(hidden)]
pub use ui_dialogs::preferences::draw_fullscreen_fit_cycle_settings_snapshot_fixture;
pub use ui_dialogs::preferences::draw_grid_background_double_click_settings_snapshot_fixture;
#[doc(hidden)]
pub use ui_dialogs::preferences::draw_notification_duration_snapshot_fixture;
pub use ui_dialogs::preferences::draw_preferences_restore_position_snapshot_fixture;
pub use ui_dialogs::preferences::draw_preferences_transfer_explanation_snapshot_fixture;
pub use ui_dialogs::preferences::draw_preferences_transfer_settings_snapshot_fixture;
#[doc(hidden)]
pub use ui_dialogs::preferences::draw_top_bar_name_display_snapshot_fixture;
pub use ui_dialogs::settings_restore::draw_preferences_transfer_disabled_entry_snapshot_fixture;
pub use ui_dialogs::settings_restore::draw_preferences_transfer_entry_snapshot_fixture;
#[cfg(windows)]
#[doc(hidden)]
pub use ui_main::draw_effetune_show_only_snapshot_fixture;
pub mod archive_cache;
pub mod archive_converter;
pub mod archive_origin;
#[cfg_attr(
    test,
    expect(
        dead_code,
        reason = "The shared audio artwork fuzz targets are called by scripts/audio-art-rust-gate through its own source inclusion, but are unused in core library tests"
    )
)]
pub(crate) mod audio_album_art;
pub mod audio_decode;
pub mod audio_normalize_db;
pub(crate) mod audio_thumbnail;
pub mod auto_aspect;
pub mod auto_aspect_cache;
pub mod bake_stage;
pub(crate) mod book_append_undo;
pub mod book_bookmarks;
pub mod book_composition;
pub(crate) mod book_export;
mod book_fs_journal;
pub mod book_order;
pub(crate) mod book_page_origin;
pub mod book_resume_db;
pub mod book_resume_key;
pub(crate) mod book_scope;
pub mod bookmark_browser;
pub mod books;
pub(crate) mod embedded_picture;
pub(crate) mod epub_cover_thumbnail;
pub(crate) mod stem;
pub use ui_main::draw_book_manager_snapshot_fixture;
pub mod cache_maintenance;
pub mod canonical_image_loader;
pub mod capture;
pub mod catalog;
pub mod changelog_markdown;
mod clipboard_capture;
pub mod collection_store;
pub mod color_search;
pub mod colorize;
pub mod comic_db;
pub mod comic_overlay;
pub mod comic_presets;
pub mod comic_stamp;
pub mod comic_user_stamps;
pub mod compare_wgpu;
pub mod conceal;
pub mod conceal_compose;
pub mod conceal_db;
mod content_identity;
pub mod context_menu_model;
pub mod creative_lut;
mod cut_clipboard;
pub mod data_dir;
#[cfg(windows)]
mod dcomp_presenter_test;
pub mod delete_worker;
pub mod details_name_colors;
pub mod diagnostics;
mod display_mirror;
mod displayed_image_transform;
mod double_click_time;
pub mod dupe;
#[cfg(windows)]
pub mod dwm_iconic_thumbnail;
#[cfg(windows)]
pub mod dwm_transitions;
mod empty_items_reason;
pub mod file_type_visibility;
mod fullscreen_specified_scale;
mod gpu_anime4k;
mod gpu_lanczos;
mod gpu_still_shaders;
mod material_display_basis;
pub mod metadata_transfer;
mod page_turn_animation;
#[cfg(windows)]
pub(crate) mod presentation_observer;
mod scaler_pipeline_store;
pub(crate) mod spread_shift;
mod startup_window_geometry;
#[cfg(windows)]
mod startup_windows_diag;
pub mod ui_composition_editor;
mod window_activation;
/// 非 Windows stub: DWM (Desktop Window Manager) は Windows 専用。HWND を取らず
/// クロスプラットフォーム経路から呼ばれる helper だけ no-op を提供する
/// (HWND 引数の関数群の呼び出し元はすべて cfg(windows) 済み)。
#[cfg(not(windows))]
pub mod dwm_transitions {
    pub fn disable_transitions_for_thread_windows() {}
}
pub(crate) mod anim_export;
pub(crate) mod anim_export_ui;
pub mod edit_bundle;
mod edit_bundle_app;
mod edit_bundle_bulk;
pub mod edit_preview_cache;
mod edit_source;
mod edited_clipboard_copy;
pub mod editing_addon;
pub mod editing_addon_download;
#[cfg(windows)]
pub mod effetune;
pub mod egui_focus_policy;
pub mod epub_cache;
pub mod epub_convert;
mod exif_orientation;
#[cfg(test)]
mod exif_orientation_tests;
pub mod exif_reader;
pub mod explorer_integration;
pub mod export_batch;
pub mod export_crop;
pub mod export_dialog;
pub(crate) mod export_material;
pub mod external_links;
pub mod external_metadata;
pub mod external_tool;
pub mod fast_resize;
mod favorite_view_state;
pub mod file_drag;
pub mod filename_sort;
pub mod filename_stack;
pub mod filename_stack_script;
mod final_composite;
pub(crate) mod flipbook;
pub mod folder_cell_background;
pub mod image_combine;
pub(crate) mod loop_anim;
mod ui_flipbook;
mod ui_loop_anim;
#[doc(hidden)]
pub use ui_flipbook::{
    draw_flipbook_ai_snapshot_fixture, draw_flipbook_export_book_snapshot_fixture,
    draw_flipbook_export_snapshot_fixture, draw_flipbook_snapshot_fixture,
};
mod image_folder_zip;
mod image_folder_zip_job;
mod image_folder_zip_metadata;
mod musicvideo_launch;
pub mod operation_script;
pub mod vlm_addon;
pub mod vlm_addon_download;
// filename_stack_ui は private な App へ impl を追加する library-internal module。
mod adjustment_parameter_edit;
mod everything_ipc;
mod everything_results;
mod filename_stack_ui;
pub(crate) mod folder_order;
pub mod folder_pane;
pub mod folder_rating_counter;
mod folder_thumb_layout;
pub mod folder_thumb_pins;
pub mod folder_tree;
pub mod font_assets;
pub mod fs_animation;
pub mod fs_entry;
mod fs_page_load_scheduler;
pub mod fts_index;
pub mod fts_integrity;
pub mod fts_meta;
pub mod fts_writer_dispatcher;
pub mod gamepad;
pub mod global_search;
mod global_search_ui;
pub(crate) mod ref_board;
pub use global_search_ui::{
    draw_everything_progress_snapshot_fixture,
    draw_everything_search_disabled_menu_snapshot_fixture, draw_everything_search_snapshot_fixture,
    draw_global_search_reject_snapshot_fixture,
};
pub mod app_icon;
#[expect(
    dead_code,
    reason = "The shared palette ico_path field is consumed by both build scripts; this library inclusion uses embedded png_bytes"
)]
mod app_icon_palette;
mod child_stderr;
pub mod gpu_info;
#[cfg(any(test, feature = "dev-tools"))]
pub mod gpu_lanczos_spike;
mod grid_input_diagnostics;
pub mod grid_item;
mod idle_release;
mod ime_focus;
pub mod indexer_manager;
pub mod indexer_progress;
pub mod indexer_supervisor;
pub mod ingest_text;
pub mod ingest_worker;
pub mod io_semaphore;
pub(crate) mod item_identity;
mod items_generation_cache;
#[cfg(windows)]
pub mod key_debug;
#[cfg(windows)]
pub mod key_input;
pub mod keyboard_input;
pub mod keymap;
pub mod known_folders;
#[cfg(windows)]
mod legacy_log_cleanup;
pub mod local_adjust_catalog;
pub mod local_adjust_db;
pub mod local_adjust_effect_ui;
pub(crate) mod local_adjust_parameter_edit;
pub(crate) mod local_adjust_write_worker;
#[cfg(test)]
mod log_privacy_tests;
mod log_words;
pub(crate) mod log_writer;
pub mod logger;
#[cfg(not(all(feature = "test-script", windows)))]
pub use mimageviewer_safe_log::{perf_fields, perf_value, safe_format};

// Builders also run before the final log call. Bind them to the same validated
// name-logging scope when the disposable test build requests it.
#[cfg(all(feature = "test-script", windows))]
#[doc(hidden)]
pub use mimageviewer_safe_log::{
    perf_fields as __perf_fields_impl, perf_value as __perf_value_impl,
    safe_format as __safe_format_impl,
};

#[cfg(all(feature = "test-script", windows))]
#[macro_export]
macro_rules! perf_fields {
    ($($arg:tt)*) => { $crate::__log_format!($crate::__perf_fields_impl!($($arg)*)) };
}

#[cfg(all(feature = "test-script", windows))]
#[macro_export]
macro_rules! perf_value {
    ($($arg:tt)*) => { $crate::__log_format!($crate::__perf_value_impl!($($arg)*)) };
}

#[cfg(all(feature = "test-script", windows))]
#[macro_export]
macro_rules! safe_format {
    ($($arg:tt)*) => { $crate::__log_format!($crate::__safe_format_impl!($($arg)*)) };
}

#[cfg(all(feature = "test-script", windows))]
#[doc(hidden)]
#[macro_export]
macro_rules! __log_format {
    ($value:expr) => {{
        let scope = $crate::log_names::scope();
        let value = $value;
        drop(scope);
        value
    }};
}

#[cfg(not(all(feature = "test-script", windows)))]
#[doc(hidden)]
#[macro_export]
macro_rules! __log_format {
    ($value:expr) => {
        $value
    };
}

#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => {{
        if $crate::logger::is_enabled() {
            $crate::logger::write($crate::__log_format!($crate::safe_format!($($arg)*)));
        }
    }};
}

#[macro_export]
macro_rules! perf_event {
    (@fields) => { $crate::perf::empty_fields() };
    (@fields { $($fields:tt)* } $(,)?) => { $crate::perf_fields!($($fields)*) };
    (@fields $fields:expr $(,)?) => { $fields };
    (@emit $cat:expr, $kind:expr, $key:expr, $seq:expr $(, $($fields:tt)*)?) => {{
        if $crate::perf::is_enabled() {
            $crate::perf::write(
                $cat, $kind, $key, $seq,
                $crate::__log_format!($crate::perf_event!(@fields $($($fields)*)?))
            );
        }
    }};
    ($cat:expr, $kind:expr, optional_key = $key:expr, seq = $seq:expr $(, $($fields:tt)*)?) => {
        $crate::perf_event!(@emit $cat, $kind, (|key: Option<&str>| key.map($crate::perf::safe_key))($key), $seq $(, $($fields)*)?)
    };
    ($cat:expr, $kind:expr, key = $key:expr, seq = $seq:expr $(, $($fields:tt)*)?) => {
        $crate::perf_event!(@emit $cat, $kind, Some($crate::perf::safe_key(&$key)), $seq $(, $($fields)*)?)
    };
    ($cat:expr, $kind:expr, key = $key:expr $(, $($fields:tt)*)?) => {
        $crate::perf_event!(@emit $cat, $kind, Some($crate::perf::safe_key(&$key)), 0 $(, $($fields)*)?)
    };
    ($cat:expr, $kind:expr, seq = $seq:expr $(, $($fields:tt)*)?) => {
        $crate::perf_event!(@emit $cat, $kind, None, $seq $(, $($fields)*)?)
    };
    ($cat:expr, $kind:expr $(, $($fields:tt)*)?) => {
        $crate::perf_event!(@emit $cat, $kind, None, 0 $(, $($fields)*)?)
    };
}

pub(crate) mod media_tag_text;
pub(crate) mod media_tags;
#[doc(hidden)]
pub use ui_dialogs::preferences::draw_app_icon_color_settings_snapshot_fixture;
#[doc(hidden)]
pub use ui_dialogs::preferences::draw_diagnostics_export_snapshot_fixture;
pub mod depth_export;
pub mod depth_parallax;
pub mod depth_parallax_wgpu;
pub(crate) mod focus_debug;
mod fs_exclusive_view;
mod gpu_color_copy;
mod manual_mask_tools;
pub mod margin_fit;
pub mod mask_db;
mod mask_edit;
pub mod materializer;
pub mod metadata_cleanup;
pub mod metadata_ownership;
mod metadata_reconfiguration;
pub mod modifier_ownership;
mod modifier_probe;
pub mod monitor;
#[cfg(windows)]
pub(crate) mod mouse_seek_debug;
pub mod name_bulk_indexer;
pub mod name_index_manager;
pub mod name_index_supervisor;
pub mod native_context_menu;
#[cfg(windows)]
mod native_exception_log;
mod native_name_dialog;
pub mod open_with;
pub mod os_theme;
mod page_dims;
pub mod page_overview;
pub mod page_split;
pub mod panorama;
pub mod panorama_wgpu;
pub mod path_key;
pub mod plane_view;
pub mod plane_view_wgpu;
mod pointer_input_time;
pub mod reading_history_db;
pub(crate) mod reading_history_thumbnail_sources;
#[cfg(any(test, feature = "test-script"))]
mod settings_override;
pub mod source_coverage;
#[cfg(all(windows, any(test, feature = "test-script")))]
mod test_script;
pub mod ui_depth_export;
pub mod ui_depth_parallax;
pub mod ui_mangajanai;
pub use ui_dialogs::mangajanai_addon::{
    draw_download_snapshot_fixture as draw_mangajanai_download_snapshot_fixture,
    draw_preferences_snapshot_fixture as draw_mangajanai_preferences_snapshot_fixture,
};
mod ui_depth_wait;
mod ui_slideshow_progress;
#[doc(hidden)]
pub use ui_depth_wait::draw_depth_wait_indicator_snapshot_fixture;
mod vram_budget;
// loose-deps ポータブルビルド専用の native ファイル所在解決 (exe 隣の bundled file)。
// 通常ビルドでは中身が無いので宣言ごと cfg で落とす。詳細: docs/portable-build-plan.md
pub mod db_backup;
#[cfg(feature = "portable")]
pub mod native_assets;
pub(crate) mod operation_customize_agent;
pub mod operation_customize_share;
pub mod pdf_loader;
pub mod pdf_passwords;
pub mod perf;
mod pipeline_debug;
pub mod png_metadata;
pub mod post_filter;
pub mod post_operation_selection;
// `GetProcessMemoryInfo` の宣言を 1 つに保つためのテスト専用ヘルパー
// (`clashing_extern_declarations` 対策)。
mod agent_ipc;
mod agent_registration;
pub mod assigned_route;
mod browser_integration;
mod browser_view_policy;
pub(crate) mod page_edit_write_epoch;
mod process_images;
#[cfg(all(test, windows))]
mod process_memory_test_support;
pub mod rar_loader;
pub mod rating_db;
pub(crate) mod rating_membership;
mod rating_sort;
pub mod rating_view;
pub mod rating_write_worker;
mod remote_ipc;
pub mod rename_key_migration;
pub mod ring_shortcut;
mod rotation_cache;
pub mod rotation_db;
#[cfg(any(not(feature = "portable"), test))]
mod runtime_cleanup;
#[cfg(any(not(feature = "portable"), test))]
#[cfg_attr(
    windows,
    expect(
        dead_code,
        reason = "Handoff is used by the launcher through its own path inclusion; the core does not construct launcher handoffs, and core unit tests do not configure a spawned launcher child"
    )
)]
mod runtime_locks;

/// Pin the launcher runtime containing this executable for a companion process.
/// This uses the core package version and never initializes settings or logging.
/// Keep the returned file alive until process exit. Loose/portable layouts return None.
pub fn pin_companion_runtime() -> std::io::Result<Option<std::fs::File>> {
    #[cfg(all(windows, not(feature = "portable")))]
    return runtime_cleanup::pin_running_version();
    #[cfg(not(all(windows, not(feature = "portable"))))]
    Ok(None)
}
pub(crate) mod mutation_fence;
pub mod save_with_metadata;
pub mod search_index_db;
pub mod search_input_quiet;
pub mod search_norm;
pub mod search_query;
pub(crate) mod search_request;
pub mod search_walker;
pub mod search_watcher;
mod seek_ruler;
mod seek_strip_menu;
pub mod settings;
pub mod settings_db;
pub mod settings_restore;
pub mod settings_transfer;
pub mod shape_fit;
pub mod shell_file_ops;
pub(crate) mod shell_paste;
pub mod sidecar;
pub mod sidecar_import;
mod similar_array_owner;
mod similar_book_engine;
mod similar_book_mih;
mod similar_book_query;
#[cfg(feature = "dev-tools")]
pub mod similar_book_query_bench;
#[cfg(test)]
mod similar_book_query_test_probe;
#[cfg(feature = "dev-tools")]
pub mod similar_book_query_verify;
pub mod similar_db;
pub mod similar_image;
pub mod similar_index;
mod similar_preview;
mod similar_search_array;
pub mod single_instance;
pub mod snapshot;
mod sns_split;
pub mod spread_db;
mod startup_registration;
pub mod stats;
pub mod susie_loader;
pub mod sys_memory;
mod tag_ops;
mod tag_prewarm;
mod tag_view;
pub mod tag_write_worker;
pub mod tags_db;
pub mod thumb_loader;
pub mod thumb_overlay_layout;
mod thumbnail_cache_key;
mod touch_correlation;
mod touch_debug;
pub(crate) mod touch_input;
pub mod tray;
mod tray_integration;
mod ui_adjustment_panel;
mod ui_analysis_panel;
mod ui_conceal;
mod ui_crop;
mod ui_raw;
mod ui_request_dispatch;
#[doc(hidden)]
pub use ui_raw::{
    draw_raw_blocked_preview_snapshot_fixture, draw_raw_progress_snapshot_fixture,
    draw_raw_settings_snapshot_fixture,
};
pub mod ui_dialogs;
mod ui_sns_split;
#[doc(hidden)]
pub use ui_dialogs::clipboard_capture::draw_capture_selection_snapshot_fixture;
#[doc(hidden)]
pub use ui_dialogs::preferences::draw_browser_integration_snapshot_fixture;
#[doc(hidden)]
pub use ui_dialogs::preferences::draw_clipboard_capture_html_settings_snapshot_fixture;
#[doc(hidden)]
pub use ui_dialogs::preferences::draw_clipboard_capture_settings_pending_snapshot_fixture;
#[doc(hidden)]
pub use ui_dialogs::preferences::draw_clipboard_capture_settings_snapshot_fixture;
pub use ui_dialogs::preferences::draw_effetune_input_limit_snapshot_fixture;
#[doc(hidden)]
pub use ui_dialogs::preferences::draw_favorite_view_state_settings_snapshot_fixture;
#[doc(hidden)]
pub use ui_dialogs::preferences::draw_video_bar_visibility_snapshot_fixture;
#[doc(hidden)]
pub use ui_dialogs::preferences::draw_video_click_play_pause_snapshot_fixture;
#[doc(hidden)]
pub use ui_dialogs::preferences::draw_video_thumbnail_indicator_settings_snapshot_fixture;
#[doc(hidden)]
pub use ui_dialogs::ref_board_settings::{
    draw_ref_board_hotkeys_registration_result_snapshot_fixture,
    draw_ref_board_hotkeys_snapshot_fixture,
};
mod edit_preview;
mod ui_erase;
mod ui_folder_pane;
#[doc(hidden)]
pub use ui_folder_pane::draw_drop_hover_snapshot_fixture;
#[doc(hidden)]
pub use ui_folder_pane::draw_folder_pane_location_snapshot_fixture;
pub use ui_folder_pane::draw_folder_pane_refresh_snapshot_fixture;
#[doc(hidden)]
pub use ui_folder_pane::draw_folder_tree_paste_menu_snapshot_fixture;
pub mod ui_font_catalog;
pub mod ui_fonts;
mod ui_fullscreen;
#[doc(hidden)]
pub use ui_fullscreen::draw_composition_editor_hud_snapshot_fixture;
#[doc(hidden)]
pub use ui_fullscreen::{
    draw_progress_details_snapshot_fixture, draw_progress_line_snapshot_fixture,
};
pub mod ui_startup;
#[doc(hidden)]
pub use ui_fullscreen::{
    draw_fs_composed_view_snapshot_fixture, draw_fs_extracted_result_view_snapshot_fixture,
    draw_fs_fit_popup_snapshot_fixture, draw_fs_page_wait_indicator_snapshot_fixture,
    draw_fs_prefetch_indicator_snapshot_fixture, draw_fullscreen_cvd_indicator_snapshot_fixture,
    draw_music_locked_panel_snapshot_fixture, draw_music_panel_reach_snapshot_fixture,
    draw_singleton_spread_endpoint_popup_snapshot_fixture, draw_spread_shift_hud_snapshot_fixture,
    draw_still_panel_reach_snapshot_fixture, draw_still_seek_strip_snapshot_fixture,
    draw_still_touch_first_run_help_snapshot_fixture,
};
mod ui_details_icon;
pub mod ui_helpers;
pub mod ui_history_field;
mod ui_main;
pub mod ui_page_overview;
pub mod ui_pinned_search;
pub mod ui_toolbar_layout;
mod ui_tools_menu;
#[doc(hidden)]
pub use app::draw_folder_cell_background_snapshot_fixture;
#[doc(hidden)]
pub use ui_dialogs::preferences::draw_details_name_color_settings_snapshot_fixture;
#[doc(hidden)]
pub use ui_dialogs::preferences::draw_folder_cell_background_settings_snapshot_fixture;
#[doc(hidden)]
pub use ui_main::draw_color_presets_snapshot_fixture;
#[doc(hidden)]
pub use ui_main::draw_cut_item_appearance_snapshot_fixture;
pub use ui_main::draw_details_icons_snapshot_fixture;
#[doc(hidden)]
pub use ui_main::draw_details_name_colors_snapshot_fixture;
#[doc(hidden)]
pub use ui_main::draw_tag_view_choice_menu_snapshot_fixture;
#[doc(hidden)]
pub use ui_main::{
    draw_duration_facet_bar_snapshot_fixture, draw_page_count_facet_bar_snapshot_fixture,
};
mod ui_metadata_panel;
#[doc(hidden)]
pub use ui_metadata_panel::{
    draw_auto_tag_metadata_panel_snapshot_fixture, draw_comfyui_provenance_snapshot_fixture,
    draw_exif_gps_snapshot_fixture, draw_paused_metadata_panel_snapshot_fixture,
    draw_similar_panel_snapshot_fixture, draw_similar_states_snapshot_fixture,
};
mod https_client;
pub mod music_note_color;
pub mod ui_music_panels;
pub mod ui_music_spectrum;
pub mod ui_music_timeline;
pub mod ui_susie_diagnostic;
pub mod ui_text;
pub mod ui_text_links;
#[cfg(windows)]
#[cfg(windows)]
pub mod ui_video_tile;
mod ui_view_trim;
mod undo_ops;
pub mod undo_stack;
pub mod update_check;
pub mod vector_edit;
pub mod version_highlights;
pub mod video;
pub mod video_bookmarks;
pub mod video_bookmarks_parser;
pub mod video_chapter_thumbs;
mod video_jump;
pub mod video_pins;
pub mod video_thumb;
pub mod view_trim;
pub mod view_trim_db;
pub mod wic_decoder;
pub mod xmp_reader;
pub mod xmp_writer;
pub mod zip_key_migration;
pub mod zip_loader;
pub mod zip_tree;

use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

static UI_HEARTBEAT: OnceLock<Arc<UiHeartbeatState>> = OnceLock::new();

struct UiHeartbeatState {
    start: Instant,
    last_ms: std::sync::atomic::AtomicU64,
    last_report_ms: std::sync::atomic::AtomicU64,
    suspended: AtomicBool,
    detail: Mutex<mimageviewer_safe_log::SafeText>,
    /// メインウィンドウの HWND (Windows only)。watchdog から `IsHungAppWindow` を
    /// 呼ぶために共有する。0 の間は未捕捉 (early startup) を意味する。
    /// `App::update` が main_hwnd を捕捉した時点で書き込む。
    main_hwnd: std::sync::atomic::AtomicU64,
}

/// `startup.<step>` perf イベントを emit する共通ヘルパー。
/// `phase_start` を渡すと当該フェーズの `ms` + 累計 `total_ms` を、
/// `None` を渡すとマーカー用として `total_ms` のみを記録する。
/// `total_ms` は `perf::program_start()` (= `perf::init` に渡した基準 Instant)
/// 経由で計算するので、事前に `perf::init(enabled, Some(prog_start))` を呼んでおくこと。
/// `perf::is_enabled()` が false なら no-op。
fn emit_startup(step: &str, phase_start: Option<Instant>) {
    if !perf::is_enabled() {
        return;
    }
    let Some(base) = perf::program_start() else {
        return;
    };
    let total_ms = base.elapsed().as_secs_f64() * 1000.0;
    let mut extras: Vec<(&str, mimageviewer_safe_log::SafeValue)> = Vec::with_capacity(2);
    if let Some(start) = phase_start {
        extras.push((
            "ms",
            crate::perf_value!(start.elapsed().as_secs_f64() * 1000.0),
        ));
    }
    extras.push(("total_ms", crate::perf_value!(total_ms)));
    crate::perf_event!(
        "startup",
        step,
        seq = 0,
        mimageviewer_safe_log::SafeFields::from_pairs(extras)
    );
}

fn parse_wgpu_present_mode(raw: &str) -> Option<wgpu::PresentMode> {
    match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
        "auto_no_vsync" | "autonovsync" | "no_vsync" | "novsync" => {
            Some(wgpu::PresentMode::AutoNoVsync)
        }
        "auto_vsync" | "autovsync" | "vsync" => Some(wgpu::PresentMode::AutoVsync),
        "fifo" => Some(wgpu::PresentMode::Fifo),
        "fifo_relaxed" | "fiforelaxed" => Some(wgpu::PresentMode::FifoRelaxed),
        "immediate" => Some(wgpu::PresentMode::Immediate),
        "mailbox" => Some(wgpu::PresentMode::Mailbox),
        _ => None,
    }
}

fn parse_wgpu_frame_latency(raw: &str) -> Option<Option<u32>> {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("default")
        || trimmed.eq_ignore_ascii_case("none")
        || trimmed == "0"
    {
        return Some(None);
    }
    trimmed.parse::<u32>().ok().filter(|v| *v > 0).map(Some)
}

fn configure_wgpu_presentation(wgpu_options: &mut egui_wgpu::WgpuConfiguration) {
    let present_mode = match std::env::var("MIV_WGPU_PRESENT_MODE") {
        Ok(raw) => match parse_wgpu_present_mode(&raw) {
            Some(mode) => mode,
            None => {
                crate::log!(
                    "wgpu presentation: ignoring invalid MIV_WGPU_PRESENT_MODE={raw:?}; \
                     using AutoVsync"
                );
                wgpu::PresentMode::AutoVsync
            }
        },
        Err(_) => wgpu::PresentMode::AutoVsync,
    };

    let desired_maximum_frame_latency = match std::env::var("MIV_WGPU_FRAME_LATENCY") {
        Ok(raw) => match parse_wgpu_frame_latency(&raw) {
            Some(value) => value,
            None => {
                crate::log!(
                    "wgpu presentation: ignoring invalid MIV_WGPU_FRAME_LATENCY={raw:?}; \
                     using 1"
                );
                Some(1)
            }
        },
        Err(_) => Some(1),
    };

    wgpu_options.surface.present_mode = present_mode;
    wgpu_options.surface.desired_maximum_frame_latency = desired_maximum_frame_latency;
    crate::log!(
        "wgpu presentation: present_mode={present_mode:?} \
         desired_maximum_frame_latency={desired_maximum_frame_latency:?}"
    );
}

/// egui のテクスチャ delta 台帳の出力先を mIV のファイルロガーに向ける。
///
/// font atlas への部分更新が「renderer が持っているテクスチャの外」に出る事象を追うための
/// 計装。台帳自体はリングバッファなので常時のコストは無く、範囲外を検出したときだけ履歴を
/// まとめて吐く。詳細は `egui_wgpu::atlas_diag` と
/// docs/briefs/pdf-page-turn-and-stale-composite-plan.md の ③。
fn install_texture_delta_ledger() {
    egui_wgpu::atlas_diag::set_sink(logger::write);
    egui_wgpu::install_texture_delivery_observer(perf::is_enabled, |delivery| {
        let site = match delivery.site {
            egui_wgpu::atlas_diag::Site::ProducedMain => "produced_main",
            egui_wgpu::atlas_diag::Site::ProducedImmediate => "produced_immediate",
            egui_wgpu::atlas_diag::Site::ProducedPresenter => "produced_presenter",
            egui_wgpu::atlas_diag::Site::AppliedPaint => "applied_paint",
            egui_wgpu::atlas_diag::Site::AppliedNoPaint => "applied_no_paint",
            egui_wgpu::atlas_diag::Site::AppliedPresenter => "applied_presenter",
        };
        crate::perf_event!(
            "gpu",
            "texture_delivery_submitted",
            seq = 0,
            {
                "renderer": delivery.renderer,
                "texture": crate::log_words::texture_id(delivery.texture_id),
                "batch": delivery.batch,
                "bytes": delivery.bytes,
                "mipmap": delivery.mipmap,
                "site": site,
            },
        );
    });
}

fn install_panic_log_hook() {
    // windows_subsystem = "windows" では stderr が見えないため、Rust panic は
    // data_dir 初期化直後から panic.log に残す。ネイティブ DLL / driver の
    // access violation は Rust panic ではないので、この hook では捕捉できない。
    std::panic::set_hook(Box::new(|info| {
        previous_run_diagnostics::fatal::record_panic(render_failure_diagnostics::classify_panic(
            info.payload(),
        ));
        let msg = panic_log_diagnostic(info);
        write_critical_diagnostic(&msg, append_panic_log_entry, |message| {
            logger::write(message.clone())
        });
    }));
}

#[doc(hidden)]
pub fn panic_log_diagnostic(
    info: &std::panic::PanicHookInfo<'_>,
) -> mimageviewer_safe_log::SafeText {
    mimageviewer_safe_log::panic_diagnostic(
        info,
        render_failure_diagnostics::classify_log_panic(info.payload()),
    )
}

/// panic.log のローテーション上限。`mimageviewer.log` と違い panic.log は
/// セッションを跨いで append し続けるため、同じ panic の連発で無制限に
/// 膨らみ得る。上限を超えたら 1 世代だけ `.bak` に退避して作り直す。
const MAX_PANIC_LOG_BYTES: u64 = 4 * 1024 * 1024;

fn append_panic_log_entry(msg: &mimageviewer_safe_log::SafeText) {
    let log_dir = data_dir::logs_dir();
    append_panic_log_entry_in(&log_dir, msg);
}

fn write_critical_diagnostic(
    message: &mimageviewer_safe_log::SafeText,
    direct: impl FnOnce(&mimageviewer_safe_log::SafeText),
    normal: impl FnOnce(&mimageviewer_safe_log::SafeText),
) {
    direct(message);
    normal(message);
}

fn append_panic_log_entry_in(log_dir: &std::path::Path, msg: &mimageviewer_safe_log::SafeText) {
    let _ = std::fs::create_dir_all(&log_dir);
    let panic_log = log_dir.join("panic.log");
    // 追記前にサイズを確認し、上限超過なら panic.log -> panic.log.bak へ
    // ローテーション (logger.rs の rotate_if_needed と同じ方針)。panic は
    // 例外的にしか起きないので per-call の metadata syscall は無視できる。
    let current_len = std::fs::metadata(&panic_log).map(|m| m.len()).unwrap_or(0);
    if current_len >= MAX_PANIC_LOG_BYTES {
        let backup = panic_log.with_extension("log.bak");
        let _ = std::fs::remove_file(&backup);
        let _ = std::fs::rename(&panic_log, &backup);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&panic_log)
    {
        use std::io::Write;
        let line = mimageviewer_safe_log::timestamped_panic_diagnostic(msg);
        let _ = f.write_all(line.as_str().as_bytes());
    }
}

fn install_ui_heartbeat_watchdog() {
    let state = UI_HEARTBEAT
        .get_or_init(|| {
            let now = Instant::now();
            Arc::new(UiHeartbeatState {
                start: now,
                last_ms: std::sync::atomic::AtomicU64::new(0),
                last_report_ms: std::sync::atomic::AtomicU64::new(0),
                suspended: AtomicBool::new(false),
                detail: Mutex::new(crate::safe_format!("no App::update heartbeat yet")),
                main_hwnd: std::sync::atomic::AtomicU64::new(0),
            })
        })
        .clone();

    let _ = std::thread::Builder::new()
        .name("ui-heartbeat-watchdog".to_owned())
        .spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(1));
                #[cfg(windows)]
                for message in crate::video::native_window_health::poll_native_window_watchdogs() {
                    write_critical_diagnostic(&message, append_panic_log_entry, |message| {
                        crate::logger::write(message.clone())
                    });
                }
                let now_ms = state.start.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
                if state.suspended.load(Ordering::Acquire) {
                    state.last_report_ms.store(now_ms, Ordering::Release);
                    continue;
                }
                let last_ms = state.last_ms.load(Ordering::Acquire);
                let age_ms = now_ms.saturating_sub(last_ms);
                if age_ms < 5_000 {
                    continue;
                }
                // App::update が 5s 以上呼ばれていない。ただし「アイドルで意図的に
                // sleep している」のと「message pump が hang している」を区別する。
                // Windows なら `IsHungAppWindow` が真の判定手段 (= ユーザーが
                // 「応答なし」表示を見るのと同じ条件)。message pump が応答するなら
                // App::update が呼ばれていないのは正常 (request_repaint が呼ばれて
                // いない idle 状態)。HWND がまだ未捕捉 (early startup) なら
                // 安全側で警告する (= 旧来の挙動)。
                #[cfg(windows)]
                {
                    let hwnd_raw = state.main_hwnd.load(Ordering::Acquire);
                    if hwnd_raw != 0 {
                        use windows::Win32::Foundation::HWND;
                        use windows::Win32::UI::WindowsAndMessaging::IsHungAppWindow;
                        let hwnd = HWND(hwnd_raw as *mut _);
                        let is_hung = unsafe { IsHungAppWindow(hwnd).as_bool() };
                        if !is_hung {
                            // message pump は応答中。正常な idle なので報告しない。
                            // last_report_ms を更新して次回 5s 後にまた静かに再評価。
                            state.last_report_ms.store(now_ms, Ordering::Release);
                            continue;
                        }
                    }
                }
                let last_report_ms = state.last_report_ms.load(Ordering::Acquire);
                if now_ms.saturating_sub(last_report_ms) < 10_000 {
                    continue;
                }
                if state
                    .last_report_ms
                    .compare_exchange(last_report_ms, now_ms, Ordering::AcqRel, Ordering::Acquire)
                    .is_err()
                {
                    continue;
                }
                let detail = state
                    .detail
                    .lock()
                    .map(|s| s.clone())
                    .unwrap_or_else(|_| crate::safe_format!("heartbeat detail mutex poisoned"));
                #[cfg(windows)]
                let native_window_health =
                    crate::video::native_window_health::ui_hang_native_window_context();
                #[cfg(not(windows))]
                let native_window_health = crate::safe_format!("native_window_health=unsupported");
                append_panic_log_entry(&crate::safe_format!(
                    "UI THREAD HANG suspected: no App::update heartbeat for {age_ms}ms \
                 (last_ms={last_ms}, now_ms={now_ms}); last_detail={detail}; \
                 {native_window_health}"
                ));
            }
        });
}

pub(crate) fn record_ui_heartbeat_tick() {
    if let Some(state) = UI_HEARTBEAT.get() {
        let now_ms = state.start.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
        state.suspended.store(false, Ordering::Release);
        state.last_ms.store(now_ms, Ordering::Release);
    }
}

pub(crate) fn record_ui_heartbeat_detail(detail: mimageviewer_safe_log::SafeText) {
    if let Some(state) = UI_HEARTBEAT.get() {
        let now_ms = state.start.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
        state.last_ms.store(now_ms, Ordering::Release);
        if let Ok(mut slot) = state.detail.lock() {
            *slot = detail;
        }
    }
}

/// watchdog に main HWND を共有する。App::update が main_hwnd を捕捉した直後に
/// 呼ぶ。watchdog はこの HWND に対して `IsHungAppWindow` を照会して、
/// 「intentionally idle」と「actually hung」を区別する。
pub(crate) fn set_ui_heartbeat_main_hwnd(hwnd_raw: u64) {
    if let Some(state) = UI_HEARTBEAT.get() {
        state.main_hwnd.store(hwnd_raw, Ordering::Release);
    }
}

// マウス進む/戻るボタン (Windows) の橋渡し。
//
// 5 ボタンマウスの進む/戻るは、ハードウェアやドライバの設定によって以下のいずれかで届く:
//
//   1. WM_XBUTTONDOWN/UP (native): winit → egui Extra1/Extra2 — App 側で既に bind 済み
//   2. WM_APPCOMMAND (mouse driver が APPCOMMAND_BROWSER_BACKWARD/FORWARD を送る経路):
//      winit はハンドリングしないので egui まで届かない
//   3. WM_KEYDOWN VK_BROWSER_BACK / VK_BROWSER_FORWARD (mouse driver / AutoHotkey が
//      keystroke 化して送る経路): winit → egui-winit で `BrowserBack` だけ翻訳され、
//      `BrowserForward` は egui-winit のマップに無いのでドロップされる
//
// (2)(3) は WH_GETMESSAGE スレッドフックで補足し、App::update が消費する atomic
// カウンタに積む。App 側はこれを既存の Ctrl+↑/↓ ナビゲーション (フォルダ DFS) と
// 同等に扱う。これにより、上記いずれの経路で届いても等しく動く。
#[cfg(windows)]
static MOUSE_NAV_HOOK_INSTALLED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[cfg(windows)]
static PENDING_MOUSE_NAV_BACK: PendingMouseNavPresses = PendingMouseNavPresses::new();

#[cfg(windows)]
static PENDING_MOUSE_NAV_FORWARD: PendingMouseNavPresses = PendingMouseNavPresses::new();

/// One direction's drained Browser input. Navigation keeps accepting repeats;
/// script assignments additionally require an actual initial press in this batch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MouseNavPresses {
    pub count: u32,
    pub has_non_repeat: bool,
}

#[cfg(any(windows, test))]
struct PendingMouseNavPresses(std::sync::atomic::AtomicU64);

#[cfg(any(windows, test))]
impl PendingMouseNavPresses {
    const NON_REPEAT: u64 = 1 << 32;

    const fn new() -> Self {
        Self(std::sync::atomic::AtomicU64::new(0))
    }

    fn record(&self, repeat: bool) {
        use std::sync::atomic::Ordering;
        // Count and initial-press evidence share one atomic owner, so a drain
        // cannot leave a press's evidence attached to the next batch.
        let _ = self
            .0
            .try_update(Ordering::AcqRel, Ordering::Acquire, |pending| {
                let count = (pending as u32).wrapping_add(1);
                let initial_press = if repeat { 0 } else { Self::NON_REPEAT };
                Some(u64::from(count) | (pending & Self::NON_REPEAT) | initial_press)
            });
    }

    fn record_keydown(&self, lparam: isize) {
        self.record(lparam & (1 << 30) != 0);
    }

    fn take(&self) -> MouseNavPresses {
        use std::sync::atomic::Ordering;
        let pending = self.0.swap(0, Ordering::AcqRel);
        MouseNavPresses {
            count: pending as u32,
            has_non_repeat: pending & Self::NON_REPEAT != 0,
        }
    }
}

#[cfg(test)]
#[path = "mouse_nav_pending_tests.rs"]
mod mouse_nav_pending_tests;

#[cfg(all(test, windows))]
pub(crate) fn record_pending_mouse_nav_for_test(forward: bool, repeat: bool) {
    if forward {
        PENDING_MOUSE_NAV_FORWARD.record(repeat);
    } else {
        PENDING_MOUSE_NAV_BACK.record(repeat);
    }
}

/// App::update がフレーム頭で呼ぶ。前フレーム以降に蓄積した進む/戻る押下回数を取り出す。
/// 戻り値は (back, forward)。各方向の回数と非repeat押下の事実を不可分に取り出す。
/// non-Windows では常に空。
pub(crate) fn take_pending_mouse_nav() -> (MouseNavPresses, MouseNavPresses) {
    #[cfg(windows)]
    {
        let back = PENDING_MOUSE_NAV_BACK.take();
        let forward = PENDING_MOUSE_NAV_FORWARD.take();
        (back, forward)
    }
    #[cfg(not(windows))]
    {
        Default::default()
    }
}

#[cfg(windows)]
unsafe extern "system" fn mouse_nav_hook_proc(
    code: i32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, HC_ACTION, MSG, WM_APPCOMMAND, WM_KEYDOWN, WM_SYSKEYDOWN,
    };
    if code == HC_ACTION as i32 {
        unsafe {
            let msg_ptr = lparam.0 as *const MSG;
            if !msg_ptr.is_null() {
                let msg = &*msg_ptr;
                // The existing UI-thread transport also observes messages consumed by
                // DefWindowProc's native move/resize loop. Never sample button levels.
                if wparam.0 == 1 {
                    // PM_REMOVE, not PM_NOREMOVE
                    crate::key_input::observe_native_detached_message(
                        msg.hwnd.0 as usize as u64,
                        msg.message,
                        msg.wParam.0,
                        msg.lParam.0,
                    );
                }
                if let Some(candidate) = crate::mouse_seek_debug::classify_hook_candidate(
                    msg.message,
                    msg.wParam.0,
                    msg.lParam.0,
                ) {
                    crate::mouse_seek_debug::log_hook_observation(
                        wparam.0,
                        msg.hwnd.0 as usize as u64,
                        candidate,
                    );
                }
                match msg.message {
                    WM_APPCOMMAND => {
                        // HIWORD(lparam) の下 12 bit が AppCommand。
                        // APPCOMMAND_BROWSER_BACKWARD = 1, APPCOMMAND_BROWSER_FORWARD = 2
                        let cmd_word = ((msg.lParam.0 >> 16) & 0xFFFF) as u32;
                        let app_command = cmd_word & 0xFFF;
                        match app_command {
                            1 => {
                                // WM_APPCOMMAND has no key-repeat flag.
                                PENDING_MOUSE_NAV_BACK.record(false);
                            }
                            2 => {
                                PENDING_MOUSE_NAV_FORWARD.record(false);
                            }
                            _ => {}
                        }
                    }
                    WM_KEYDOWN | WM_SYSKEYDOWN => {
                        // VK_BROWSER_BACK = 0xA6, VK_BROWSER_FORWARD = 0xA7
                        // KEYUP は数えない (1 押下で 1 ナビ)。auto-repeat (lParam bit 30)
                        // は従来どおり数え、非repeatの事実も割り当て解決まで運ぶ。
                        let vk = (msg.wParam.0 & 0xFF) as u8;
                        match vk {
                            0xA6 => {
                                PENDING_MOUSE_NAV_BACK.record_keydown(msg.lParam.0);
                            }
                            0xA7 => {
                                PENDING_MOUSE_NAV_FORWARD.record_keydown(msg.lParam.0);
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
            CallNextHookEx(None, code, wparam, lparam)
        }
    } else {
        unsafe { CallNextHookEx(None, code, wparam, lparam) }
    }
}

/// Feed the real hook a synthetic message without posting input or installing a hook.
#[cfg(all(test, windows))]
pub(crate) fn inject_browser_keydown_for_test(forward: bool, repeat: bool) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{HC_ACTION, MSG, WM_KEYDOWN};
    let message = MSG {
        message: WM_KEYDOWN,
        wParam: WPARAM(if forward { 0xA7 } else { 0xA6 }),
        lParam: LPARAM(if repeat { 1 << 30 } else { 0 }),
        ..Default::default()
    };
    // The message remains alive for the callback and its native observer.
    let _ = unsafe {
        mouse_nav_hook_proc(
            HC_ACTION as i32,
            WPARAM(1),
            LPARAM((&message as *const MSG) as isize),
        )
    };
}

/// メイン UI スレッドに WH_GETMESSAGE フックを 1 度だけ install する。
/// App::update が main_hwnd を捕捉した直後に呼ばれる。
#[cfg(windows)]
pub(crate) fn install_mouse_nav_hook() {
    use std::sync::atomic::Ordering;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::{SetWindowsHookExW, WH_GETMESSAGE};
    if MOUSE_NAV_HOOK_INSTALLED.swap(true, Ordering::AcqRel) {
        return;
    }
    let tid = unsafe { GetCurrentThreadId() };
    match unsafe { SetWindowsHookExW(WH_GETMESSAGE, Some(mouse_nav_hook_proc), None, tid) } {
        Ok(_) => {
            crate::log!(
                "mouse-nav: WH_GETMESSAGE hook installed on tid={tid} (capture WM_APPCOMMAND \
                 + VK_BROWSER_BACK/FORWARD for folder navigation)"
            );
        }
        Err(err) => {
            crate::log!("mouse-nav: WH_GETMESSAGE hook install failed: {err:?}");
        }
    }
}

#[cfg(not(windows))]
pub(crate) fn install_mouse_nav_hook() {}

pub(crate) fn set_ui_heartbeat_suspended(suspended: bool, detail: mimageviewer_safe_log::SafeText) {
    if let Some(state) = UI_HEARTBEAT.get() {
        let now_ms = state.start.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
        state.suspended.store(suspended, Ordering::Release);
        state.last_ms.store(now_ms, Ordering::Release);
        state.last_report_ms.store(now_ms, Ordering::Release);
        if let Ok(mut slot) = state.detail.lock() {
            *slot = detail;
        }
    }
}

/// `--version` / `-V` / `--help` / `-h` を処理する。該当すれば文面を親コンソールへ
/// 出力して `true` を返す (呼び出し側は GUI を開かず exit する)。GUI アプリ
/// (`windows_subsystem="windows"`) でも `mimageviewer-core.exe --version` でバージョンを
/// CLI から確認できるようにする (リリース時の版確認用)。
fn maybe_handle_version_or_help() -> bool {
    let (mut want_version, mut want_help) = (false, false);
    for a in std::env::args().skip(1) {
        match a.as_str() {
            // `--` 以降は位置引数 (パス) 扱い。`mimageviewer.exe -- --version` で
            // `--version` という名前のパスを開けるよう、ここで option 走査を止める
            // (startup-path パーサの `--` デリミタ対応と整合、Codex P3)。
            "--" => break,
            "--version" | "-V" => want_version = true,
            "--help" | "-h" => want_help = true,
            _ => {}
        }
    }
    if want_help {
        write_to_parent_console(&format!(
            "mImageViewer {ver}\n\
             \n\
             Usage: mimageviewer.exe [OPTIONS] [PATH]\n\
             \n\
             Options:\n  \
             -V, --version  Print version and exit\n  \
             -h, --help     Print this help and exit\n  \
             --gpu-backend auto|dx12|vulkan  Select the startup graphics API\n  \
             --start-in-tray  Start hidden in the notification area when available\n  \
             --diag-startup-windows  Record startup HWND diagnostics (Windows)\n  \
             \n\
             PATH  Open the given image file or folder on startup.\n",
            ver = env!("CARGO_PKG_VERSION"),
        ));
        true
    } else if want_version {
        write_to_parent_console(&format!("mImageViewer {}\n", env!("CARGO_PKG_VERSION")));
        true
    } else {
        false
    }
}

/// 親プロセス (cmd / PowerShell) のコンソールへ文字列を出力する。`windows_subsystem=
/// "windows"` の GUI exe は既定でコンソールを持たないため、`AttachConsole(ATTACH_PARENT_
/// PROCESS)` で親コンソールに接続してから、`GetStdHandle(STD_OUTPUT_HANDLE)` の handle へ
/// `WriteFile` する。`WriteConsoleW` (console 専用) と違い `WriteFile` は console / file /
/// pipe いずれにも書けるので `--version > ver.txt` のようなリダイレクトでも拾える
/// (出力は ASCII なので console の code page に依存しない)。Explorer / GUI 起動 (親
/// コンソールなし・リダイレクトなし) では handle が無効になるので何も出さない。
#[cfg(windows)]
fn write_to_parent_console(msg: &str) {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::WriteFile;
    use windows::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE,
    };
    unsafe {
        // リダイレクト時は cmd が STD_OUTPUT を file/pipe に設定済みで、AttachConsole は
        // それを上書きしない。対話起動時のみ親コンソールへ STD_OUTPUT が向く。
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        let handle: HANDLE = match GetStdHandle(STD_OUTPUT_HANDLE) {
            Ok(h) if !h.is_invalid() => h,
            _ => return,
        };
        let mut written = 0u32;
        let _ = WriteFile(
            handle,
            Some(msg.as_bytes()),
            Some(&mut written as *mut u32),
            None,
        );
    }
}

#[cfg(not(windows))]
fn write_to_parent_console(msg: &str) {
    print!("{msg}");
}

/// Always-on startup observation. The work and its result retain their existing owner.
pub(crate) fn startup_operation<T>(
    stage: miv_startup::Stage,
    detail: &str,
    operation: impl FnOnce() -> T,
) -> T {
    let span =
        miv_startup::span(miv_startup::Lane::Core, stage).detail(crate::safe_format!("{detail}"));
    let span = if let Some(watch) = miv_startup::watch_handle(miv_startup::WatchSlot::CoreStartup) {
        span.watched(watch)
    } else {
        span
    };
    let result = operation();
    span.finish(miv_startup::Outcome::Ok);
    result
}

pub(crate) fn startup_result<T, E>(
    stage: miv_startup::Stage,
    detail: &str,
    operation: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    let span =
        miv_startup::span(miv_startup::Lane::Core, stage).detail(crate::safe_format!("{detail}"));
    let result = operation();
    span.finish(if result.is_ok() {
        miv_startup::Outcome::Ok
    } else {
        miv_startup::Outcome::Error
    });
    result
}

// Non-GUI worker entrypoints retain their existing shutdown contract.
fn exit_startup(code: i32) -> ! {
    miv_startup::terminal(if code == 0 {
        miv_startup::Outcome::Ok
    } else {
        miv_startup::Outcome::Error
    });
    exit_with_logs(code)
}

fn exit_gui_startup(code: i32, session: &mut GuiRunSession) -> ! {
    exit_startup_with_notice(code, session, None)
}

fn exit_startup_with_notice(code: i32, session: &mut GuiRunSession, notice: Option<String>) -> ! {
    miv_startup::terminal(if code == 0 {
        miv_startup::Outcome::Ok
    } else {
        miv_startup::Outcome::Error
    });
    let deadline = shutdown_deadline();
    finish_logs_until(deadline);
    session.finish_until(code == 0, deadline);
    if let Some(body) = notice {
        data_dir::show_fatal_messagebox(&body);
    }
    std::process::exit(code)
}

/// Final boundary only: all runtime producers have already stopped. Both
/// writers share one total deadline; blocked file owners are never joined.
fn shutdown_deadline() -> std::time::Instant {
    static DEADLINE: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    *DEADLINE.get_or_init(|| std::time::Instant::now() + std::time::Duration::from_secs(2))
}

/// Stop both diagnostic writers and report whether they finished successfully
/// within the shared deadline. Call only after all log producers have stopped.
pub fn finish_logs_until(deadline: std::time::Instant) -> bool {
    crate::log!("logging shutdown requested");
    let logs_saved = log_writer::shutdown_until(deadline);
    let startup_saved = miv_startup::shutdown_until(deadline);
    logs_saved && startup_saved
}

pub fn finish_logs() {
    finish_logs_until(shutdown_deadline());
}

pub(crate) fn exit_with_logs(code: i32) -> ! {
    finish_logs();
    std::process::exit(code)
}

/// Main owns admission until the explicit final diagnostic save completes.
/// Drop (including unwinding) never declares a clean return.
#[derive(Default)]
pub struct GuiRunSession {
    diagnostics: previous_run_diagnostics::GuiRunDiagnostics,
    instance: Option<single_instance::SingleInstanceGuard>,
    #[cfg(all(windows, not(feature = "portable")))]
    _runtime_lease: Option<std::fs::File>,
}

impl GuiRunSession {
    fn finish_until(&mut self, ok: bool, deadline: std::time::Instant) {
        let outcome = if ok {
            previous_run_diagnostics::GuiRunOutcome::ReturnedOk
        } else {
            previous_run_diagnostics::GuiRunOutcome::ReturnedError
        };
        self.diagnostics.finish_until(outcome, deadline);
    }
}

fn gui_diagnostics_admitted(first: bool, play_test: bool, scripted: bool, bypass: bool) -> bool {
    first && !play_test && !scripted && !bypass
}

#[cfg(test)]
mod gui_run_admission_tests {
    #[test]
    fn only_admitted_normal_gui_records_previous_run() {
        assert!(super::gui_diagnostics_admitted(true, false, false, false));
        // Second instance, play-test, test-script and DComp's bypass each exclude
        // the run without reading or consuming another GUI's diagnostic files.
        for excluded in 0..4 {
            let mut values = [true, false, false, false];
            values[excluded] = !values[excluded];
            assert!(!super::gui_diagnostics_admitted(
                values[0], values[1], values[2], values[3]
            ));
        }
    }
}

/// Called only at main's final return boundary, after run/cleanup have returned.
pub fn finish_gui_run(prepared: PreparedRunExit, session: &mut GuiRunSession) -> eframe::Result {
    run_native_failure::finish_at_main(prepared, run_native_failure::NativeExit, |ok, deadline| {
        session.finish_until(ok, deadline);
    })
}

pub fn run(session: &mut GuiRunSession) -> PreparedRunExit {
    #[cfg(all(feature = "test-script", windows))]
    let names_dir = match log_names::validate_startup() {
        Ok(directory) => directory,
        Err(error) => {
            write_to_parent_console(&format!("--log-names: {error}\n"));
            exit_gui_startup(2, session);
        }
    };
    #[cfg(windows)]
    match effetune::startup::handle_test_arguments() {
        Ok(Some(code)) => exit_gui_startup(code, session),
        Ok(None) => {}
        Err(error) => {
            write_to_parent_console(&format!("error: {error}\n"));
            exit_gui_startup(1, session);
        }
    }
    miv_startup::init_process(
        miv_startup::Role::Core,
        env!("CARGO_PKG_VERSION"),
        cfg!(feature = "portable"),
    );
    let entry_trace = miv_startup::span(miv_startup::Lane::Core, miv_startup::Stage::Entry);

    // Executable ownership is independent of --data-dir and includes workers.
    #[cfg(all(windows, not(feature = "portable")))]
    {
        session._runtime_lease = match startup_result(
            miv_startup::Stage::RuntimePin,
            "RuntimePin",
            runtime_cleanup::pin_running_version,
        ) {
            Ok(lease) => lease,
            Err(error) => {
                entry_trace.finish(miv_startup::Outcome::Error);
                return PreparedRunExit::from_result(Err(eframe::Error::AppCreation(Box::new(
                    error,
                ))));
            }
        };
    }
    #[cfg(windows)]
    let _startup_windows_diagnostics = startup_windows_diag::start();
    let browser_args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let start_in_tray = mimageviewer_browser_view_ipc::start_in_tray_requested(&browser_args);
    let browser_request = match mimageviewer_browser_view_ipc::parse_cli(&browser_args) {
        Ok(request) => request,
        Err(error) => {
            let message = format!("Invalid external-view arguments: {error}");
            miv_startup::record_detail(
                "browser_view",
                crate::safe_format!("invalid-external-view-arguments {error}"),
            );
            entry_trace.finish(miv_startup::Outcome::Error);
            exit_startup_with_notice(2, session, Some(message));
        }
    };
    // --version / -V / --help / -h: GUI を開かず版 / usage を表示して即終了。
    // worker モード等の前に処理する (これらは内部フラグで --version と衝突しない)。
    if browser_request.is_none()
        && startup_operation(
            miv_startup::Stage::Help,
            "help-or-version",
            maybe_handle_version_or_help,
        )
    {
        miv_startup::record_detail(
            "process.disposition",
            crate::safe_format!("help-or-version"),
        );
        entry_trace.finish(miv_startup::Outcome::Ok);
        exit_gui_startup(0, session);
    }
    #[cfg(any(not(feature = "test-script"), not(windows)))]
    let test_script_requested = std::env::args_os()
        .skip(1)
        .take_while(|arg| arg != "--")
        .any(|arg| arg == "--test-script");
    #[cfg(not(feature = "test-script"))]
    if test_script_requested {
        write_to_parent_console(
            "error: --test-script requires a build with the test-script feature\n",
        );
        entry_trace.finish(miv_startup::Outcome::Error);
        exit_gui_startup(2, session);
    }
    #[cfg(all(feature = "test-script", not(windows)))]
    if test_script_requested {
        write_to_parent_console("error: --test-script is only supported on Windows\n");
        entry_trace.finish(miv_startup::Outcome::Error);
        exit_gui_startup(2, session);
    }
    #[cfg(all(feature = "test-script", windows))]
    let (test_script_path, test_evidence_dir) = {
        let args = std::env::args_os().collect::<Vec<_>>();
        match (
            test_script::cli_script_path_from(&args),
            test_script::cli_capture_dir_from(&args),
        ) {
            (Ok(path), Ok(dir)) => (path, dir),
            (Err(error), _) | (_, Err(error)) => {
                write_to_parent_console(&format!("error: {error}\n"));
                entry_trace.finish(miv_startup::Outcome::Error);
                exit_gui_startup(2, session);
            }
        }
    };
    #[cfg(all(feature = "test-script", windows))]
    let scripted_run = test_script_path.is_some();
    #[cfg(all(feature = "test-script", windows))]
    if let Some(directory) = test_evidence_dir.as_ref() {
        test_script::configure_exit_evidence_dir(directory.clone());
    }
    #[cfg(not(all(feature = "test-script", windows)))]
    let scripted_run = false;
    // run() 入口の Instant を起動時間計測の t=0 とする。
    // --pdf-worker モードでは計測しないので worker 判定の前に取らない。
    // --perf-log 無効時は `emit_startup` が no-op なのでコストはゼロ。
    let prog_start = Instant::now();
    let arguments_trace = miv_startup::span(miv_startup::Lane::Core, miv_startup::Stage::Args);
    let play_test_config = parse_play_test_config();
    #[cfg(windows)]
    let dcomp_presenter_config = dcomp_presenter_test::parse_config();
    let perf_log_path = parse_perf_log_path_arg();
    let startup_open_path = browser_request
        .as_ref()
        .map(single_instance::browser_view::startup_request)
        .or_else(|| {
            parse_startup_open_path_arg()
                .map(|path| app::ExplicitOpenPath::new(path, app::ViewerOpenRequest::preferences()))
        });
    arguments_trace.finish(miv_startup::Outcome::Ok);

    // --pdf-worker モード: GUI なしで PDFium ワーカープロセスとして起動
    if std::env::args().any(|a| a == pdf_loader::PDF_WORKER_ARG) {
        // 親が `--data-dir` を継承させる。worker 分岐は通常 GUI 初期化より前なので、
        // ここで明示的に初期化しないと既定 APPDATA の pdfium.dll を見てしまう。
        startup_operation(miv_startup::Stage::DataDir, "DataDir", || data_dir::init());
        miv_startup::record_detail("process.disposition", crate::safe_format!("pdf-worker"));
        pdf_loader::run_worker_process();
        entry_trace.finish(miv_startup::Outcome::Ok);
        exit_gui_startup(0, session);
    }

    // --tensorrt-build <model_kind> モード: TensorRT エンジンビルダーワーカー。
    // 親プロセス (GUI) から子プロセスとして起動され、指定モデルを TRT EP で
    // load_model することで engine cache を populate する。stdout に進捗 JSON。
    if std::env::args().any(|a| a == ai::tensorrt_builder::TRT_BUILD_ARG) {
        // data_dir 初期化が必要 (engine cache path や DLL extract で使う)
        startup_operation(miv_startup::Stage::DataDir, "DataDir", || data_dir::init());
        miv_startup::record_detail(
            "process.disposition",
            crate::safe_format!("tensorrt-build-worker"),
        );
        entry_trace.finish(miv_startup::Outcome::Ok);
        miv_startup::record_detail(
            "process.disposition",
            crate::safe_format!("tensorrt-builder-handoff"),
        );
        miv_startup::terminal(miv_startup::Outcome::Ok);
        ai::tensorrt_builder::run_worker_process();
    }

    // --tensorrt-infer-worker モード: TensorRT 推論ワーカー (Phase 3)。
    // 親プロセス (GUI、DirectML 動作) から子プロセスとして起動され、stdin で
    // コマンドを受けて TRT セッションで推論を実行、共有メモリで結果を返す。
    // ホットリロード時の再起動なしバックエンド切替を実現するための分離。
    if ai::trt_worker_runtime::is_worker_invocation() {
        startup_operation(miv_startup::Stage::DataDir, "DataDir", || data_dir::init());
        miv_startup::record_detail(
            "process.disposition",
            crate::safe_format!("tensorrt-infer-worker"),
        );
        entry_trace.finish(miv_startup::Outcome::Ok);
        miv_startup::record_detail(
            "process.disposition",
            crate::safe_format!("tensorrt-inference-handoff"),
        );
        miv_startup::terminal(miv_startup::Outcome::Ok);
        ai::trt_worker_runtime::run_infer_worker();
    }

    // --trt-smoke-test モード: TRT ワーカープール起動の動作確認用 (開発者向け)。
    // current_exe() が正しく mimageviewer.exe を返すため、本体に組み込んでいる。
    if std::env::args().any(|a| a == "--trt-smoke-test") {
        startup_operation(miv_startup::Stage::DataDir, "DataDir", || data_dir::init());
        startup_operation(miv_startup::Stage::Logger, "Logger", || logger::init());
        entry_trace.finish(miv_startup::Outcome::Ok);
        miv_startup::record_detail(
            "process.disposition",
            crate::safe_format!("trt-smoke-handoff"),
        );
        miv_startup::terminal(miv_startup::Outcome::Ok);
        run_trt_smoke_test();
    }

    // single-instance の実行時 namespace は、解決済み data_dir から導出する。
    // perf::init も logs_dir を使うため、従来どおり通常 logger より先に初期化する。
    let t0 = Instant::now();
    startup_operation(miv_startup::Stage::DataDir, "DataDir", || data_dir::init());
    let data_dir_elapsed = t0.elapsed();
    #[cfg(all(feature = "test-script", windows))]
    if let Some(directory) = names_dir {
        log_names::activate(directory);
    }
    let selection = if std::env::args().any(|a| a == "--data-dir") {
        "explicit"
    } else if cfg!(feature = "portable") {
        "portable"
    } else {
        "APPDATA"
    };
    miv_startup::record_data_dir(
        &data_dir::get(),
        selection,
        std::env::current_exe().ok().as_deref(),
    );
    #[cfg(windows)]
    if startup_windows_diag::enabled() {
        startup_windows_diag::set_log_dir(data_dir::logs_dir());
    }

    // Admission must finish before opening shared settings or databases.
    #[cfg(windows)]
    let skip_single_instance = dcomp_presenter_config.is_some() || {
        #[cfg(feature = "test-script")]
        {
            // Script runs already require an explicit isolated data directory.
            // They must also avoid the normal-instance activation/open-path
            // listeners: automation may run beside an installed instance, and
            // those listeners add unrelated shutdown joins to the test result.
            scripted_run
        }
        #[cfg(not(feature = "test-script"))]
        {
            false
        }
    };
    #[cfg(not(windows))]
    let skip_single_instance = false;
    session.instance = if skip_single_instance {
        None
    } else {
        let admission = startup_result(
            miv_startup::Stage::Instance,
            "core-instance",
            single_instance::acquire_for_startup,
        );
        let guard = match admission {
            Ok(guard) => guard,
            Err(notice) => {
                miv_startup::record_detail(
                    "process.disposition",
                    crate::safe_format!("instance-exit-timeout"),
                );
                entry_trace.finish(miv_startup::Outcome::Error);
                exit_startup_with_notice(1, session, Some(notice.to_owned()));
            }
        };
        if guard.is_none() {
            if mimageviewer_browser_view_ipc::secondary_tray_start_is_noop(
                start_in_tray,
                startup_open_path.is_some(),
            ) {
                eprintln!("[tray-start] already running; exiting without activation");
                miv_startup::record_detail(
                    "process.disposition",
                    crate::safe_format!("second-instance-tray-start"),
                );
                entry_trace.finish(miv_startup::Outcome::Ok);
                exit_gui_startup(0, session);
            }
            if let Some(request) = &browser_request {
                // The launcher may have observed no mutex before this core lost the race.
                // Do not enter the ordinary open-path/event lane on any browser outcome.
                logger::init_for_worker("browser-view");
                let result = mimageviewer_browser_view_ipc::route(true, || {
                    single_instance::browser_view::forward(request)
                });
                let (code, notice) = match result {
                    Ok(_) => (0, None),
                    Err(error) => {
                        crate::log!("browser_view: secondary core forwarding failed: {error}");
                        (
                            1,
                            Some(mimageviewer_browser_view_ipc::RESTART_MESSAGE.to_owned()),
                        )
                    }
                };
                miv_startup::record_detail(
                    "process.disposition",
                    crate::safe_format!("second-instance-browser-view"),
                );
                entry_trace.finish(if code == 0 {
                    miv_startup::Outcome::Ok
                } else {
                    miv_startup::Outcome::Error
                });
                exit_startup_with_notice(code, session, notice);
            }
            let forwarded = startup_open_path.as_ref().is_some_and(|path| {
                startup_operation(miv_startup::Stage::Ipc, "activation-open-path", || {
                    single_instance::send_open_path_to_existing(path)
                })
            });
            // 2 重起動: 既存インスタンスの activate event を叩いてウィンドウを前面に出す。
            // ユーザーが「もう一度 mIV を起動」した意図を既存インスタンスで復帰として解釈する。
            let signaled = startup_operation(
                miv_startup::Stage::Ipc,
                "activation-signal",
                single_instance::signal_activate_existing,
            );
            miv_startup::record_detail(
                "process.disposition",
                crate::safe_format!("second-instance-activation"),
            );
            eprintln!(
                "mImageViewer is already running (path forwarded: {forwarded}, activate signaled: {signaled}). Exiting second instance."
            );
            entry_trace.finish(miv_startup::Outcome::Ok);
            exit_gui_startup(0, session);
        }
        guard
    };

    if gui_diagnostics_admitted(
        session
            .instance
            .as_ref()
            .is_some_and(|guard| guard.is_first_instance()),
        play_test_config.is_some(),
        scripted_run,
        skip_single_instance,
    ) {
        session.diagnostics.admit(&data_dir::get());
        #[cfg(windows)]
        session_end::start(session.diagnostics.session_ending_handle());
    }

    let gpu_args: Vec<String> = std::env::args_os()
        .map(|s| s.to_string_lossy().into_owned())
        .collect();
    let gpu_request = match wgpu_backend_policy::GpuBackendRequest::parse_args(&gpu_args) {
        Ok(request) => request,
        Err(error) => {
            entry_trace.finish(miv_startup::Outcome::Error);
            exit_startup_with_notice(2, session, Some(error.to_string()));
        }
    };
    #[cfg(feature = "test-script")]
    let gpu_fail_dx12 = match wgpu_backend_policy::parse_fail_device_args(&gpu_args) {
        Ok(request) => request,
        Err(error) => {
            entry_trace.finish(miv_startup::Outcome::Error);
            exit_startup_with_notice(2, session, Some(error.to_string()));
        }
    };

    install_panic_log_hook();
    install_texture_delta_ledger();
    #[cfg(windows)]
    if session.diagnostics.publisher().is_none() {
        // Admitted GUI runs install only after their worker reads previous evidence.
        native_exception_log::install_background();
    }

    // 通常ログ (mimageviewer.log) は常時記録する。logger 側が 16MiB で
    // ローテーション (現行 + .bak の 2 世代) し、起動時に前回分を .prev へ
    // 退避するためディスク使用量は上限固定で、長時間連続起動でも問題ない。
    // 旧仕様ではリリースビルドで `--log` 引数が必要だったが、「不具合が起きる
    // 前に有効化していないと痕跡が残らない」問題があったため常時 ON に変更。
    // `--log` 引数は後方互換のため受け付けるが現在は no-op。
    startup_operation(miv_startup::Stage::Logger, "Logger", || logger::init());
    #[cfg(windows)]
    if let Some(paths) = legacy_log_cleanup::plan(
        session
            .instance
            .as_ref()
            .is_some_and(|guard| guard.valid_primary_mutex()),
        skip_single_instance || scripted_run || play_test_config.is_some(),
        data_dir::explicit_override().is_some() || gpu_args.iter().any(|arg| arg == "--data-dir"),
        perf_log_path.is_some() || gpu_args.iter().any(|arg| arg == "--perf-log-path"),
        &data_dir::get(),
        miv_startup::legacy_log_directory(),
    ) {
        legacy_log_cleanup::spawn(paths);
    }
    // The forwarding-only secondary exits before reaching this point.
    // The DComp-only probe bypasses admission and does not run stack scripts.
    if !skip_single_instance || scripted_run {
        filename_stack_script::spawn_output_initialization();
    }

    #[cfg(all(windows, not(feature = "portable")))]
    {
        // Resolve/pin before egui construction, never in update or App::new.
        startup_operation(
            miv_startup::Stage::EffeTunePin,
            "effetune-bundle",
            effetune::prepare_startup_bundle,
        );
        if let Err(error) = runtime_locks::signal_ready() {
            crate::log!("runtime lease handoff: {error}");
        }
    }

    // Keep the shared liveness lock alive until run() returns. A disabled gate is
    // retained as a typed outcome for the EPUB integration in the next stage.
    pdf_loader::install_epub_gate(startup_operation(
        miv_startup::Stage::EpubGate,
        "EpubGate",
        || epub_cache::startup_gate(&data_dir::get()),
    ));

    // --perf-log: 構造化イベントログ (JSON Lines) を有効化する。
    // 無指定時は `perf::is_enabled()` が false のまま、全 perf::event 呼出しが即 return。
    // prog_start を基準にすることで startup.* イベントの `total_ms` が真の経過時間を指す。
    let perf_enabled = std::env::args().any(|a| a == "--perf-log" || a == "--perf-log-path")
        || perf_log_path.is_some();
    perf::init_with_path(perf_enabled, Some(prog_start), perf_log_path);
    #[cfg(all(feature = "test-script", windows))]
    if test_script_path.is_some() {
        if let Some(directory) = test_evidence_dir.as_deref() {
            if let Err(error) = test_script::release_checks::arm_startup(directory) {
                write_to_parent_console(&format!("error: {error}\n"));
                entry_trace.finish(miv_startup::Outcome::Error);
                exit_gui_startup(2, session);
            }
        }
    }

    if let Some(config) = &play_test_config {
        if !config.path.is_file() {
            eprintln!("--play-test path is not a file: {}", config.path.display());
            crate::log!("play-test: path is not a file: {}", config.path.display());
            entry_trace.finish(miv_startup::Outcome::Error);
            exit_gui_startup(2, session);
        }
        crate::log!(
            "play-test: path={} duration_ms={} mute={}",
            config.path.display(),
            config.duration.as_millis(),
            config.mute
        );
    }

    #[cfg(windows)]
    if let Some(config) = dcomp_presenter_config {
        if !config.path.is_file() {
            eprintln!(
                "--dcomp-presenter-test path is not a file: {}",
                config.path.display()
            );
            crate::log!(
                "dcomp-presenter-test: path is not a file: {}",
                config.path.display()
            );
            entry_trace.finish(miv_startup::Outcome::Error);
            exit_gui_startup(2, session);
        }
        crate::log!(
            "dcomp-presenter-test: path={} duration_ms={} window={}x{} sync_interval={} force_sw={} pixel_probe_strict={}",
            config.path.display(),
            config.duration.as_millis(),
            config.width,
            config.height,
            config.sync_interval,
            config.force_sw,
            config.pixel_probe_strict
        );
        if let Err(e) = dcomp_presenter_test::run(config) {
            eprintln!("dcomp-presenter-test failed: {e}");
            crate::log!("dcomp-presenter-test failed: {e}");
            entry_trace.finish(miv_startup::Outcome::Error);
            exit_gui_startup(1, session);
        }
        perf::flush();
        entry_trace.finish(miv_startup::Outcome::Ok);
        exit_gui_startup(0, session);
    }

    // 起動時間計測: data_dir 初期化は先行ステップなので perf::init 後に後追いで打つ。
    // phase_start を渡すと ms を載せられるが、ここは経過分を再現できないので
    // data_dir_elapsed を直接 ms として埋める。
    if perf::is_enabled() {
        let total_ms = prog_start.elapsed().as_secs_f64() * 1000.0;
        crate::perf_event!(
            "startup",
            "data_dir_init",
            seq = 0,
            {
                "ms": data_dir_elapsed.as_secs_f64() * 1000.0,
                "total_ms": total_ms,
            },
        );
    }

    // AI モデルを %APPDATA%\mimageviewer\models\ に展開（サイズ一致ならスキップ）
    let t = Instant::now();
    startup_operation(miv_startup::Stage::AiModel, "AiModel", || {
        ai::model_manager::ensure_models_extracted()
    });
    emit_startup("models_extract", Some(t));
    let hq_models = startup_operation(miv_startup::Stage::AiModel, "HqModels", || {
        hq_model_addon::prepare_startup(
            &hq_model_addon::addon_root(),
            &ai::model_manager::models_dir(),
        )
    });

    // Susie 32bit ワーカー exe を %APPDATA%\mimageviewer\mimageviewer-susie32.exe に展開。
    // PDFium DLL と同じパターンで本体 exe に埋め込み、初回起動時に書き出す。
    let t = Instant::now();
    startup_operation(miv_startup::Stage::SusieWorker, "SusieWorker", || {
        susie_loader::ensure_worker_extracted()
    });
    emit_startup("susie_worker_extract", Some(t));

    // 保存済み設定 (= spec §8 で main thread の **唯一の** `Settings::load()` 呼び出し)。
    // Phase 4 で susie-init / folder_tree / app::default の Settings::load() を撲滅した
    // 結果、起動時に Settings::load() が走るのはここだけ。`saved` を後段の Susie 初期化、
    // ウィンドウ位置、`App::default` などすべてに引き回す。
    let t = Instant::now();
    let settings_load = startup_operation(miv_startup::Stage::Settings, "Settings", || {
        settings::Settings::load_with_meta()
    });
    #[allow(unused_mut)]
    let mut saved = settings_load.settings;
    let settings_load_meta = settings_load.meta;
    emit_startup("settings_load", Some(t));
    // G3: finish the saved-mode reconciliation before Remote/MCP/services start.
    let hq_mode_downgraded =
        hq_model_addon::reconcile_startup_mode(&mut saved.ai_feature_mode, &hq_models);
    let hq_startup_notice = hq_models.startup_notice(hq_mode_downgraded);
    if hq_mode_downgraded && !saved.save_checked() {
        crate::log!("[HQ models] Failed to save startup mode reconciliation");
    }

    // No tags.db reader, writer, IPC endpoint or App exists yet. An unsuccessful
    // conversion must end this startup before any new-format consumer can run.
    let upgrade = startup_result(miv_startup::Stage::AutoTagUpgrade, "AutoTagUpgrade", || {
        auto_tag_upgrade::run_startup(
            &data_dir::get(),
            settings_load_meta.previous_last_seen_version.as_deref(),
        )
    });
    if let Err(error) = upgrade {
        crate::log!("auto_tag_upgrade: {error}");
        entry_trace.finish(miv_startup::Outcome::Error);
        exit_startup_with_notice(
            2,
            session,
            Some(auto_tag_upgrade::FAILURE_NOTICE.to_owned()),
        );
    }

    // Scripted runs configure themselves here rather than by driving the preferences dialog. Not
    // present in a shipping binary, and refuses a profile that is not isolated.
    #[cfg(any(test, feature = "test-script"))]
    {
        let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
        if let Some(request) = settings_override::requested(&args) {
            let has_explicit_data_dir = args.windows(2).any(|w| w[0] == "--data-dir");
            match settings_override::apply(&mut saved, &request, has_explicit_data_dir) {
                Ok(changed) if changed.is_empty() => {
                    crate::log!("[settings-override] nothing to change");
                }
                Ok(changed) => {
                    for entry in &changed {
                        crate::log!("[settings-override] {entry}");
                    }
                }
                Err(error) => {
                    // Through the logger, not just stderr: this is a windows_subsystem binary, so
                    // a message printed to stderr goes nowhere and the run looks like an
                    // unexplained exit 2.
                    crate::log!("[settings-override] FAILED: {error}");
                    eprintln!("error: {error}");
                    entry_trace.finish(miv_startup::Outcome::Error);
                    exit_gui_startup(2, session);
                }
            }
        }
    }

    // Test-script overlays are also an admission boundary. Reject an unavailable
    // HQ request rather than publishing an invalid mode or saving the overlay.
    #[cfg(any(test, feature = "test-script"))]
    if saved.ai_feature_mode == settings::AiFeatureMode::HighQuality
        && !hq_models.allows_high_quality()
    {
        crate::log!("[settings-override] {}", hq_model_addon::MODE_UNAVAILABLE);
        entry_trace.finish(miv_startup::Outcome::Error);
        exit_gui_startup(2, session);
    }

    // Freeze after settings overrides, before creating any GUI window or icon.
    app_icon::init_process(saved.app_icon_color, app_icon::RelaunchTarget::resolve());

    // PDF pool は遅延初期化されるため、設定を pool 初期化時に読むと変更の反映時期が
    // 「最初の PDF を既に開いたか」に依存してしまう。起動時の設定 snapshot をここで
    // 1 回だけ固定し、環境設定での変更は常に次回起動から有効にする。
    pdf_loader::set_configured_pool_size(settings::clamp_pdf_worker_count(saved.pdf_worker_count));

    // 設定 (開発者タブ) で性能ログが ON なら、ここで perf を有効化する。
    // `perf::init_with_path` の START / FILE は OnceLock なので、CLI の `--perf-log`
    // で既に有効化済みなら 2 回目の呼び出しは no-op。逆に CLI 未指定でこの設定だけ
    // ON のときは、ここが実初期化になる (= 起動直後の数イベントだけは取り逃すが、
    // 利用者が「重い」系の調査で必要とする nav / scroll / 再生のイベントは網羅できる)。
    if saved.perf_log_enabled && !perf::is_enabled() {
        perf::init_with_path(true, Some(prog_start), None);
    }

    video::audio_device::initialize_running_rate((&saved).into());
    if saved.audio_output_mode == settings::AudioOutputMode::Shared {
        video::audio::warm_up_default_output_device();
    }

    // Susie プラグインワーカープール: バックグラウンドで初期化する
    // (プラグインが多いと handshake に数百ms かかる可能性があるため、
    //  起動 UI をブロックしないようスレッドに逃がす)。
    // Phase 4 (spec §8.2): worker 内では `Settings::load()` を呼ばず、main で
    // 既に読んだ `saved` から値を引き渡す。
    let susie_enabled = saved.susie_enabled;
    let susie_parallel = saved.susie_allow_parallel;
    std::thread::Builder::new()
        .name("susie-init".to_string())
        .spawn(move || {
            susie_loader::init_pool(susie_enabled, susie_parallel);
        })
        .ok();

    let default_size = [1280.0_f32, 800.0_f32];
    // --window-size WxH 引数があればそれを優先（スクリーンショット用）
    let size = parse_window_size_arg().unwrap_or_else(|| {
        saved
            .window_size
            .filter(|size| sane_window_size(*size))
            .unwrap_or(default_size)
    });
    // 最小サイズ未満では UI が破綻するため、保存値・--window-size 由来でも下限を強制する
    // (with_min_inner_size は対話的リサイズのみを制限し、初期 inner_size は clamp しない)。
    let size = [
        size[0].max(MIN_INNER_SIZE[0]),
        size[1].max(MIN_INNER_SIZE[1]),
    ];

    let t = Instant::now();
    let icon = Arc::new(startup_operation(
        miv_startup::Stage::Icon,
        "icon",
        load_icon,
    ));
    emit_startup("load_icon", Some(t));

    // 起動時の最大化。`--window-size` はスクリーンショット用に厳密なサイズを要求する
    // 経路なので、設定より優先して常に通常ウィンドウで起動する。
    let startup_window_geometry = startup_window_geometry::StartupWindowGeometry::new(
        size,
        saved.startup_window_state,
        saved.window_maximized,
        parse_window_size_arg().is_some(),
    );

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("mimageviewer")
        .with_window_level(crate::settings::viewer_window_level(saved.always_on_top))
        .with_inner_size(size)
        .with_min_inner_size(MIN_INNER_SIZE)
        .with_maximized(false)
        .with_icon(icon);

    // Hidden maximize in winit shows/hides the root before its first paint (1.327).
    // Create normal; the app maximizes once after eframe's visible commit.

    // --window-size 指定時は位置を画面左上寄りに固定（保存済み位置は無視）
    if parse_window_size_arg().is_some() {
        viewport = viewport.with_position(egui::pos2(60.0, 40.0));
    } else if let Some([x, y]) = saved.window_pos {
        let w = saved.window_size.map(|[w, _]| w).unwrap_or(1280.0);
        if monitor::title_bar_on_some_monitor(x, y, w) {
            viewport = viewport.with_position(egui::pos2(x, y));
        }
    }

    // Finite root API selection completes before AppCreator runs.
    // Native video and its separate DX12 HUD remain independent.
    let mut wgpu_options = egui_wgpu::WgpuConfiguration::default();
    let diagnostic_publisher = session.diagnostics.publisher();
    wgpu_options.on_device_created = Some(Arc::new(move |device| {
        render_failure_diagnostics::install_root_device(device, diagnostic_publisher.as_ref());
    }));
    configure_wgpu_presentation(&mut wgpu_options);
    wgpu_options.startup_diagnostics = Some(Arc::new(|event| {
        gpu_startup_diagnostics::observe(&event);
        use egui_wgpu::{StartupDiagnosticEvent as Event, StartupGpuStage as Gpu};
        let stage = |gpu| match gpu {
            Gpu::TextureDelivery => miv_startup::Stage::TextureDelivery,
            Gpu::Buffers => miv_startup::Stage::Buffers,
            Gpu::Encode => miv_startup::Stage::Encode,
            Gpu::WindowCreate => miv_startup::Stage::WindowCreate,
            Gpu::SurfaceCapabilities => miv_startup::Stage::SurfaceCapabilities,
            Gpu::PipelineCreate => miv_startup::Stage::PipelineCreate,
            Gpu::Instance => miv_startup::Stage::WgpuInstance,
            Gpu::AdapterEnumeration => miv_startup::Stage::AdapterEnumerate,
            Gpu::AdapterSelection => miv_startup::Stage::AdapterSelect,
            Gpu::Device => miv_startup::Stage::DeviceRequest,
            Gpu::SurfaceCreate => miv_startup::Stage::SurfaceCreate,
            Gpu::SurfaceConfigure => miv_startup::Stage::SurfaceConfigure,
            Gpu::SurfaceAcquire => miv_startup::Stage::SurfaceAcquire,
            Gpu::QueueSubmit => miv_startup::Stage::Submit,
            Gpu::Present => miv_startup::Stage::Present,
        };
        match event {
            Event::Begin(gpu) => miv_startup::observer_begin(miv_startup::Lane::Core, stage(gpu)),
            Event::End {
                stage: gpu,
                success,
            } => miv_startup::observer_end(
                miv_startup::Lane::Core,
                stage(gpu),
                if success {
                    miv_startup::Outcome::Ok
                } else {
                    miv_startup::Outcome::Error
                },
            ),
            Event::AdapterSelected(adapter) => miv_startup::record_detail(
                "gpu.adapter",
                crate::safe_format!("{}", mimageviewer_safe_log::GpuAdapterInfo::new(&adapter)),
            ),
            Event::RootPresented { normal, .. } => miv_startup::mark_present(normal),
            Event::DeviceAttempt { .. } => {}
        }
    }));
    if let egui_wgpu::WgpuSetup::CreateNew(create_new) = &mut wgpu_options.wgpu_setup {
        configure_root_gpu_descriptor(&mut create_new.instance_descriptor, gpu_request);
        let descriptor = Arc::clone(&create_new.device_descriptor);
        create_new.device_descriptor = Arc::new(move |adapter| {
            let mut desc = descriptor(adapter);
            desc.required_features |= gpu_still_shaders::request_passthrough(adapter.features());
            desc
        });
        create_new.native_adapter_candidates = Some(Arc::new(move |adapters, surface| {
            let candidates = gpu_request.native_adapter_candidates(adapters, surface);
            gpu_startup_diagnostics::candidates(
                &candidates
                    .iter()
                    .map(|a| a.get_info().backend)
                    .collect::<Vec<_>>(),
            );
            Ok(candidates)
        }));
        #[cfg(feature = "test-script")]
        {
            let descriptor = Arc::clone(&create_new.device_descriptor);
            create_new.device_descriptor = Arc::new(move |adapter| {
                let mut desc = descriptor(adapter);
                wgpu_backend_policy::inject_device_failure(
                    gpu_fail_dx12,
                    &adapter.get_info(),
                    &mut desc,
                );
                desc
            });
        }
    }

    let options = eframe::NativeOptions {
        // Preserve the pre-0.38 timer dispatch order for native windows.
        dispatch_timers_before_paint: false,
        system_font_fallback: false,
        viewport,
        wgpu_options,
        ..Default::default()
    };
    #[cfg(windows)]
    startup_windows_diag::mark("app.native_options.decided", 0, || {
        crate::perf_fields!(
            "inner_size": [size[0], size[1]], "position": options.viewport.position.map(|p| [p.x, p.y]),
            "maximized": options.viewport.maximized.unwrap_or(false), "min_inner_size": MIN_INNER_SIZE,
            "maximize_after_visible_commit": startup_window_geometry.maximized_to_save(false),
            "requested_visible": options.viewport.visible,
            "effective_eframe_create_visible": false, "ui_scale_factor": saved.ui_scale_factor,
        )
    });

    // Collection DBはproduction起動だけで開始する。actorのjoin権限はrun_native外のprocess
    // ownerに残し、Appへはclientとevent streamだけを渡す。
    let collection_runtime = startup_result(
        miv_startup::Stage::CollectionActor,
        "CollectionActor",
        || {
            collection_store::CollectionStoreRuntime::start_at(
                data_dir::get().join("collection.db"),
            )
        },
    );
    let collection_install = collection_runtime
        .as_ref()
        .map(|runtime| (runtime.client(), runtime.event_stream()))
        .map_err(Clone::clone);
    let collection_remote_producer = collection_runtime
        .as_ref()
        .ok()
        .map(|runtime| collection_store::CollectionRemoteProducerControl::new(runtime.client()));

    // ローカル named pipe は常設する。受信・生成の読み取りと検証は remote_ipc 配下の
    // 専用スレッドで行う。永続書き込みだけは
    // App 所有ハンドルを使うため、型付き queue と repaint wakeup 経由で UI thread に渡す。
    // guard は run_native が戻るまで保持し、Drop で listener と worker を閉じる。
    let remote_service_status = remote_ipc::RemoteServiceStatus::stopped();
    saved.raw_develop_parallelism = saved.raw_develop_parallelism.clamp(1, 10);
    let raw_develop_executor = Arc::new(
        startup_result(miv_startup::Stage::RawExecutor, "raw-workers", || {
            raw::RawDevelopExecutor::new(saved.raw_develop_parallelism as usize)
        })
        .expect("RAW develop worker startup"),
    );
    browser_view_policy::initialize_default_root();
    let shared_readers = remote_ipc::SharedReaders::open(&saved);
    let mut remote_ipc_server = match startup_result(
        miv_startup::Stage::RemoteReader,
        "remote-ipc-server-start",
        || {
            remote_ipc::RemoteIpcServer::start(
                saved.clone(),
                shared_readers.as_ref().map_err(Clone::clone)?.clone(),
                collection_remote_producer.clone(),
                Arc::clone(&raw_develop_executor),
                io_semaphore::GlobalIoSemaphore::process_shared(
                    saved.indexer_speed_profile.io_permits(),
                ),
            )
        },
    ) {
        Ok(server) => Some(server),
        Err(error) => {
            eprintln!("remote IPC を開始できません: {error}");
            crate::log!("remote_ipc: startup failed: {error}");
            remote_service_status.set_error("本体側のリモート接続を開始できませんでした");
            None
        }
    };
    let remote_session_handle = remote_ipc_server
        .as_ref()
        .map(remote_ipc::RemoteIpcServer::session_handle);
    let remote_ipc_control = remote_ipc_server
        .as_ref()
        .map(remote_ipc::RemoteIpcServer::control);
    let app_remote_session_handle = remote_session_handle.clone();
    let app_remote_ipc_control = remote_ipc_control.clone();
    let remote_settings_reader_control = shared_readers
        .as_ref()
        .ok()
        .map(|readers| readers.settings_reader_control());
    let mut agent_ipc_server = shared_readers.as_ref().ok().and_then(|readers| {
        agent_ipc::Server::start(
            readers.clone(),
            collection_remote_producer.clone(),
            remote_session_handle.clone(),
        )
        .map_err(|_| crate::log!("agent_ipc: startup failed"))
        .ok()
    });
    let agent_open_controller = agent_ipc_server
        .as_ref()
        .map(agent_ipc::Server::open_controller);
    let agent_recent_apps = agent_ipc_server
        .as_ref()
        .map(agent_ipc::Server::recent_apps);
    let agent_changes_controller = agent_ipc_server
        .as_ref()
        .map(agent_ipc::Server::changes_controller);
    // server より後に所有し、逆順 Drop で service を先に止めてから pipe を閉じる。
    let remote_data_dir = data_dir::get();
    let mut remote_service_manager = if remote_ipc_server.is_some() {
        match startup_result(
            miv_startup::Stage::RemoteService,
            "remote-service-start",
            || {
                data_dir::remote_service_log_dir(&remote_data_dir).and_then(|log_dir| {
                    remote_ipc::RemoteServiceManager::start(
                        remote_data_dir,
                        log_dir,
                        mimageviewer_ipc::DEFAULT_REMOTE_PORT,
                        saved.remote_service_enabled,
                        remote_service_status.clone(),
                    )
                })
            },
        ) {
            Ok(manager) => Some(manager),
            Err(error) => {
                crate::log!("remote_service: manager startup failed: {error}");
                remote_service_status.set_error(error);
                None
            }
        }
    } else {
        None
    };
    let remote_service_control = remote_service_manager
        .as_ref()
        .map(remote_ipc::RemoteServiceManager::control);

    // eframe::run_native に入る手前までを 1 つの marker として記録する。
    // これ以降は eframe (winit + wgpu) の初期化が走り、creator closure が呼ばれる。
    emit_startup("before_run_native", None);
    install_ui_heartbeat_watchdog();
    double_click_time::capture_startup_setting();

    entry_trace.finish(miv_startup::Outcome::Ok);
    let native_trace = miv_startup::span(miv_startup::Lane::Core, miv_startup::Stage::RunNative);
    // Join authority lives beyond App/eframe. UI callbacks only close admission.
    let spread_shift_owner = Arc::new(std::sync::Mutex::new(
        None::<spread_shift::SpreadShiftProcessOwner>,
    ));
    let creator_spread_shift_owner = Arc::clone(&spread_shift_owner);
    let book_composition_owner = Arc::new(std::sync::Mutex::new(
        None::<book_composition::BookCompositionProcessOwner>,
    ));
    let creator_book_composition_owner = Arc::clone(&book_composition_owner);
    gpu_startup_diagnostics::begin(gpu_request);
    let previous_run_report = session.diagnostics.report_handle();
    let diagnostic_checkpoint = session.diagnostics.publisher();
    let mut depth_export_owner = depth_export::DepthExportProcessOwner::default();
    let depth_export_workers = depth_export_owner.client();
    let mut loop_anim_draft_owner =
        match loop_anim::draft_writer::LoopAnimDraftProcessOwner::start(data_dir::get()) {
            Ok(owner) => Some(owner),
            Err(error) => {
                crate::log!("loop_anim: draft writer unavailable: {error}");
                None
            }
        };
    let loop_anim_draft_writer = loop_anim_draft_owner.as_ref().map(|owner| owner.client());
    let mut ref_board_owner = ref_board::service::RefBoardProcessOwner::start(
        saved.ref_board_hotkeys.resolved(),
        ref_board::preferences::RefBoardPreferences::from_settings(&saved).history(),
        saved.ref_board_border_enabled,
        Some(raw::RawDecodeContext::new(
            Arc::clone(&raw_develop_executor),
            saved.raw_brightness,
        )),
        saved.notification_duration,
    );
    let ref_board_service = ref_board_owner.client();
    #[cfg(test)]
    crate::test_gpu_group::assert_gpu_test_group();
    let run_result = eframe::run_native(
        "mimageviewer",
        options,
        Box::new(move |cc| {
            // creator closure: wgpu/winit 初期化後に 1 回だけ呼ばれる。
            // この closure の先頭までの所要時間 = eframe 自体のセットアップ時間。
            let creator_trace =
                miv_startup::span(miv_startup::Lane::Core, miv_startup::Stage::Creator);
            emit_startup("creator_enter", None);
            #[cfg(windows)]
            {
                use eframe::wgpu::rwh::{HasWindowHandle, RawWindowHandle};
                if let Ok(handle) = cc.window_handle()
                    && let RawWindowHandle::Win32(handle) = handle.as_raw()
                {
                    startup_window_geometry::fit_created_startup_window(handle.hwnd.get(), size);
                }
            }
            #[cfg(windows)]
            startup_windows_diag::mark("app.creator.start", 0, || crate::perf_fields!());
            #[cfg(windows)]
            cc.egui_ctx
                .options_mut(|options| options.quit_shortcuts.clear());
            #[cfg(windows)]
            let native_input_listener_result =
                eframe::native_window_input::set_native_window_input_listener(
                    &cc.egui_ctx,
                    Arc::new(app_icon::NativeWindowListener::for_process()),
                );
            #[cfg(windows)]
            if let Err(error) = native_input_listener_result {
                crate::log!("key-input: backend listener installation failed: {error}");
            }
            #[cfg(windows)]
            key_input::install_normalized_pointer_input_observer(&cc.egui_ctx);
            key_input::install_synthetic_input_plugin(&cc.egui_ctx);
            modifier_probe::install(&cc.egui_ctx);
            ime_focus::install_ime_input_policy(&cc.egui_ctx);
            egui_focus_policy::install_tab_shortcut_focus_policy(&cc.egui_ctx);
            crate::key_input::install_operation_input_plugin(&cc.egui_ctx);
            ui_fullscreen::install_fs_navigator_input_tracking(&cc.egui_ctx);
            double_click_time::configure_context(&cc.egui_ctx);
            let t = Instant::now();
            startup_operation(miv_startup::Stage::Fonts, "fonts", || {
                ui_fonts::configure_fonts_with_settings(&cc.egui_ctx, &saved.ui_font)
            });
            emit_startup("setup_fonts", Some(t));
            // 起動時点で UI テーマを先行適用して、初回フレームでの
            // ダーク/ライト切替ちらつきを避ける (set_visuals は次フレームから
            // 効くため、App::update 内で適用すると 1 フレームだけデフォルト
            // ダーク表示になる)。
            let t = Instant::now();
            let resolved = startup_operation(miv_startup::Stage::Theme, "theme-resolve", || {
                os_theme::resolve(saved.ui_theme)
            });
            os_theme::apply_resolved_with_contrast(&cc.egui_ctx, resolved, saved.text_contrast);
            emit_startup("apply_theme", Some(t));
            // UI 表示倍率も初回フレーム前に復元する。キーボードズームは settings と
            // presenter の倍率同期を迂回するため、初回リリースでは無効化する。
            cc.egui_ctx
                .options_mut(|options| options.zoom_with_keyboard = false);
            crate::settings::apply_ui_scale_factor(&cc.egui_ctx, saved.ui_scale_factor);
            let t = Instant::now();
            // Phase 4 (spec §8): `App::default()` は後方互換 shim として残置。production
            // では事前に読んだ `saved` を直接受け取って boot race を完全に排除する。
            let repaint_ctx = cc.egui_ctx.clone();
            let mut app = startup_operation(miv_startup::Stage::AppCreate, "App", || {
                app::App::new_from_settings_with_load_meta_and_raw_executor(
                    saved.clone(),
                    settings_load_meta.clone(),
                    move || repaint_ctx.request_repaint_of(egui::ViewportId::ROOT),
                    Arc::clone(&raw_develop_executor),
                )
            });
            #[cfg(windows)]
            {
                let repaint = cc.egui_ctx.clone();
                app.dsp_bridge
                    .set_gui_result_wake(Arc::new(move || repaint.request_repaint()));
            }
            app.install_hq_startup(&hq_models, hq_startup_notice);
            depth_export_workers.set_idle_activity(app.idle_prepare.owner.activity_source());
            app.depth_export_workers = Some(depth_export_workers);
            app.install_loop_anim_draft_writer(loop_anim_draft_writer, &cc.egui_ctx);
            ref_board_service.set_repaint_context(cc.egui_ctx.clone());
            app.ref_board_service = ref_board_service;
            #[cfg(windows)]
            if native_input_listener_result.is_err() {
                app.show_feedback_toast("ウィンドウの入力を開始できませんでした".to_owned());
            }
            app.install_previous_run_notice(previous_run_report, &cc.egui_ctx);
            ai::failure_notice::install(&cc.egui_ctx);
            app.install_diagnostic_checkpoint(diagnostic_checkpoint, cc.wgpu_render_state.as_ref());
            match collection_install.clone() {
                Ok((client, events)) => {
                    app.install_process_owned_collection_runtime(client, events)
                }
                Err(error) => app.install_collection_runtime_failure(error),
            }
            match spread_shift::SpreadShiftService::spawn_at(
                data_dir::get(),
                app.content_identity_recorder
                    .as_ref()
                    .map(|recorder| recorder.producer()),
            ) {
                Ok((service, owner)) => {
                    *creator_spread_shift_owner.lock().unwrap() = Some(owner);
                    app.install_spread_shift_runtime(
                        service,
                        Arc::clone(&creator_spread_shift_owner),
                    );
                }
                Err(error) => {
                    crate::log!("spread_shift: worker startup failed: {error}");
                    app.show_feedback_warning(format!(
                        "見開き調整の保存を開始できませんでした: {error}"
                    ));
                }
            }
            match book_composition::BookCompositionService::spawn_at(
                data_dir::get(),
                app.content_identity_recorder
                    .as_ref()
                    .map(|recorder| recorder.producer()),
            ) {
                Ok((service, owner)) => {
                    *creator_book_composition_owner.lock().unwrap() = Some(owner);
                    app.install_book_composition_runtime(service);
                }
                Err(error) => {
                    crate::log!("book_composition: worker startup failed: {error}");
                    app.show_feedback_warning(format!(
                        "本の構成の保存を開始できませんでした: {error}"
                    ));
                }
            }
            #[cfg(windows)]
            {
                let clipboard_repaint_ctx = cc.egui_ctx.clone();
                app.install_cut_clipboard_observer(move || {
                    clipboard_repaint_ctx.request_repaint_of(egui::ViewportId::ROOT)
                });
            }
            if let Some(handle) = app_remote_session_handle.clone() {
                app.set_remote_session_handle(handle);
            }
            if let Ok(readers) = shared_readers.as_ref() {
                app.install_agent_readers(readers.clone());
            }
            if let Some(controller) = agent_open_controller.as_ref() {
                app.install_agent_open(controller.clone(), &cc.egui_ctx);
            }
            if let Some(recent) = agent_recent_apps.as_ref() {
                app.install_agent_recent_apps(recent.clone());
            }
            if let Some(controller) = agent_changes_controller.as_ref() {
                app.install_agent_changes(controller.clone(), &cc.egui_ctx);
            }
            if let Some(control) = app_remote_ipc_control.clone() {
                app.set_remote_ipc_server_control(control);
            }
            app.start_ai_runtime_initialization(cc.egui_ctx.clone());
            if let Some(control) = remote_settings_reader_control.clone() {
                app.set_remote_settings_reader_control(control);
            }
            app.set_remote_service_control(
                remote_service_status.clone(),
                remote_service_control.clone(),
            );
            emit_startup("app_default", Some(t));
            app.start_in_tray_requested = start_in_tray;
            let (registration, registration_error) =
                crate::startup_registration::Registration::start(
                    &cc.egui_ctx,
                    app.settings.minimize_to_tray_on_close,
                    settings_load_meta.db_loaded && !crate::settings::session_save_suppressed(),
                );
            app.startup_registration = registration;
            if let Some(error) = registration_error {
                app.report_startup_registration_error(error);
            }
            if let Some(path) = startup_open_path.clone() {
                app.set_startup_open_request(path);
            }
            if let Some(config) = play_test_config.clone() {
                app.configure_play_test(config);
            }
            app.applied_ui_theme = Some(resolved);

            // wgpu::Device / Queue を保存。mipmap の sampling 設定、比較モードの GPU
            // テクスチャ、パノラマ overlay はプラットフォーム非依存でこれを使うため、
            // 保存自体は cfg なしで行う。Windows では同時に共有 D3D11 デバイスを
            // 初期化する (失敗してもアプリは起動継続、動画は旧経路 = CPU readback +
            // swscale にフォールバック)。
            if let Some(rs) = cc.wgpu_render_state.clone() {
                #[cfg(windows)]
                {
                    // root GUI の backend を診断用に記録する。native video の
                    // 独立した D3D11 device 作成を、この値で制限しない。
                    let backend = rs.adapter.get_info().backend;
                    crate::log!("wgpu backend selected: {backend:?}");
                    // GpuVideoDevice は wgpu backend に依存せず独立した D3D11 device を
                    // 持つため、native presenter の動作前提として常に作成を試みる。
                    // 失敗時は decoder が SW デコード + CPU upload にフォールバックする。
                    match startup_result(miv_startup::Stage::D3d11Device, "D3d11Device", || {
                        crate::video::gpu_renderer::GpuVideoDevice::new()
                    }) {
                        Ok(dev) => {
                            crate::log!("GPU video device: created (D3D11 + video processor)");
                            dev.start_idle_release();
                            app.gpu_video_device = Some(dev);
                        }
                        Err(e) => {
                            crate::log!(
                                "GPU video device: failed (will fallback to CPU readback): {e}"
                            );
                        }
                    }
                }
                app.scaler_pipeline_store = Some(Arc::new(
                    scaler_pipeline_store::ScalerPipelineStore::new(&rs.device),
                ));
                app.wgpu_render_state = Some(rs);
            }
            // お気に入り単位の補正標準を DB から復元 (+ 削除されたお気に入りの orphan 行を掃除)。
            let t = Instant::now();
            startup_operation(
                miv_startup::Stage::FavoriteAdjustment,
                "FavoriteAdjustment",
                || app.hydrate_adjustment_favorite_params(),
            );
            startup_operation(miv_startup::Stage::ViewState, "ViewState", || {
                app.hydrate_favorite_view_states()
            });
            emit_startup("hydrate_adj_favs", Some(t));
            // name index supervisor を起動時に spawn (auto_index_structure=true なお気に入り)。
            // IndexerManager::sync_with_favorites がメタ側の対応処理を既に走らせているが、
            // 名前索引は IndexerManager 外の管理なのでここで別途 spawn する。
            let t = Instant::now();
            startup_operation(
                miv_startup::Stage::NameIndexerSpawn,
                "NameIndexerSpawn",
                || app.spawn_initial_name_index_supervisors(),
            );
            emit_startup("spawn_name_idx_sup", Some(t));
            // DPI 確定後の初回フレームで意図したサイズを再適用する
            // (egui#4918 / winit#923 対策)。ViewportBuilder 段階では
            // マルチモニタ DPI 混在時にサイズが壊れるケースがある。
            app.startup_window_geometry = startup_window_geometry;
            // The actual initial window is normal. The startup owner separately preserves
            // the desired maximized state for exit-save until the command has run.
            app.last_window_maximized = false;
            #[cfg(all(feature = "test-script", windows))]
            if let Some(path) = test_script_path.clone() {
                app.prepare_test_script_run();
                test_script::start(
                    path,
                    test_evidence_dir
                        .clone()
                        .expect("validated test-script evidence directory"),
                    &cc.egui_ctx,
                )
                .map_err(std::io::Error::other)?;
            }
            creator_trace.finish(miv_startup::Outcome::Ok);
            emit_startup("creator_exit", None);
            Ok(Box::new(app))
        }),
    );
    let run_succeeded = run_result.is_ok();
    run_native_failure::finish_run_native(
        run_result,
        scripted_run,
        &data_dir::get(),
        || {
            native_trace.finish(if run_succeeded {
                miv_startup::Outcome::Ok
            } else {
                miv_startup::Outcome::Error
            });
            // Reap cancelled exports before any other potentially long shutdown drain.
            // The same outer cleanup covers normal close and run_native errors.
            depth_export_owner.shutdown_and_join();
            if let Some(owner) = &mut loop_anim_draft_owner {
                owner.shutdown_and_join();
            }
            ref_board_owner.shutdown_and_join();
            // Stop public admission before named-pipe workers, then close the only Remote collection
            // producer before joining the actor. The App normally completed its drain in on_exit; this
            // outer fallback also covers creator failure/panic and is deliberately idempotent.
            drop(agent_ipc_server.take());
            if let Some(control) = remote_ipc_control.as_ref() {
                control.begin_app_exit();
            }
            drop(remote_service_manager.take());
            if let Some(handle) = remote_session_handle.as_ref() {
                handle.retire_app_without_ui_owner();
            }
            drop(remote_ipc_server.take());
            if let Some(producer) = collection_remote_producer.as_ref() {
                producer.close_and_drain();
            }
            if let Ok(runtime) = collection_runtime {
                runtime.shutdown_and_join();
            }
            if let Some(owner) = book_composition_owner.lock().unwrap().take() {
                owner.shutdown_and_join();
            }
            if let Some(owner) = spread_shift_owner.lock().unwrap().take() {
                for result in owner.shutdown_and_join() {
                    if let Err(error) = result.status {
                        crate::log!("spread_shift: exit save failed: {error}");
                    }
                }
            }
            // Rendering and normal shutdown are complete. Preserve the buffered tail for
            // every perf category without adding another periodic log write on the UI.
            perf::flush();
            #[cfg(all(feature = "test-script", windows))]
            if scripted_run && run_succeeded {
                miv_startup::terminal(if test_script::process_exit_code() == Some(0) {
                    miv_startup::Outcome::Ok
                } else {
                    miv_startup::Outcome::Error
                });
                test_script::log_run_native_return();
                finish_logs();
                test_script::exit_after_run_native();
            }
        },
        run_native_failure::NativeExit,
    )
}

/// `--window-size WxH` 引数をパース（例: `--window-size 1400x860`）。
/// `--trt-smoke-test` 用の開発者向け動作確認関数。
/// TRT ワーカープールが spawn → ハンドシェイク → load_model → shutdown を
/// 一通り実行できるかを確認する。完了で exit 0、失敗で exit 1。
fn run_trt_smoke_test() -> ! {
    // Independent development CLI: verify once in an explicitly selected data_dir.
    // GUI TRT child processes keep metadata-only resolution and never write records.
    let manager = ai::model_manager::ModelManager::new();
    if data_dir::explicit_override().is_some()
        && let Err(message) = manager.prepare_cli_models()
    {
        eprintln!("{message}");
        exit_with_logs(1);
    }
    if manager
        .model_path(ai::ModelKind::DenoiseRealplksr)
        .is_none()
    {
        eprintln!("{}", hq_model_addon::MISSING_GUIDANCE);
        exit_with_logs(1);
    }
    println!("[smoke] TrtWorkerPool::start()");
    let pool = match ai::trt_worker_pool::TrtWorkerPool::start() {
        Ok(p) => {
            println!("[smoke] start OK");
            p
        }
        Err(e) => {
            eprintln!("[smoke] start failed: {e}");
            exit_with_logs(1);
        }
    };

    let test_kinds = [
        ai::ModelKind::DenoiseRealplksr,
        ai::ModelKind::UpscaleRealEsrganAnime6B,
    ];
    for kind in test_kinds {
        println!("[smoke] LoadModel {:?}", kind);
        match pool.load_model(&crate::ai::trt_model_source::TrtModelSource::Builtin(kind)) {
            Ok(ms) => println!("[smoke] LoadModel {:?} OK in {ms} ms", kind),
            Err(e) => {
                eprintln!("[smoke] LoadModel {:?} failed: {e}", kind);
                exit_with_logs(1);
            }
        }
    }

    // Step 2 検証: 実際に Infer を 1 回流して、入出力 shape と f32 値の
    // 妥当性を確認する。
    println!("[smoke] Infer (anime6b, 256x256 zero tile) ...");
    let dummy_input = ndarray::Array4::<f32>::zeros((1, 3, 256, 256));
    let mut out = Vec::new();
    let t_infer = std::time::Instant::now();
    match pool.infer(
        &ai::trt_model_source::TrtModelSource::Builtin(ai::ModelKind::UpscaleRealEsrganAnime6B),
        &dummy_input,
        &mut out,
        true,
    ) {
        Ok((shape, _timings)) => {
            let elapsed = t_infer.elapsed().as_millis();
            let expected_total = shape.iter().product::<i64>() as usize;
            println!(
                "[smoke] Infer OK in {elapsed} ms, output shape={shape:?}, len={} (expected {expected_total})",
                out.len()
            );
            if out.len() != expected_total {
                eprintln!("[smoke] FAIL: output len mismatch");
                exit_with_logs(1);
            }
            // ゼロ入力の anime6b 出力は数値的にゼロ近傍のはず。
            // 値域 [0,1] (× 255 で 0-255 にスケール) で大きく外れていないかチェック。
            let min = out.iter().cloned().fold(f32::INFINITY, f32::min);
            let max = out.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
            println!("[smoke]   output value range: [{min:.4}, {max:.4}]");
        }
        Err(e) => {
            eprintln!("[smoke] Infer failed: {}", e.0);
            exit_with_logs(1);
        }
    }

    println!("[smoke] shutdown (Drop)");
    drop(pool);
    println!("[smoke] all OK");
    exit_with_logs(0);
}

fn parse_window_size_arg() -> Option<[f32; 2]> {
    let args: Vec<String> = std::env::args().collect();
    for i in 0..args.len().saturating_sub(1) {
        if args[i] == "--window-size" {
            let parts: Vec<&str> = args[i + 1].split('x').collect();
            if parts.len() == 2 {
                if let (Ok(w), Ok(h)) = (parts[0].parse::<f32>(), parts[1].parse::<f32>()) {
                    return Some([w, h]);
                }
            }
        }
    }
    None
}

fn arg_value(flag: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    for i in 0..args.len().saturating_sub(1) {
        if args[i] == flag {
            return Some(args[i + 1].clone());
        }
    }
    None
}

fn has_arg(flag: &str) -> bool {
    std::env::args().any(|a| a == flag)
}

fn parse_perf_log_path_arg() -> Option<std::path::PathBuf> {
    if let Some(path) = arg_value("--perf-log-path") {
        return Some(std::path::PathBuf::from(path));
    }
    let args: Vec<String> = std::env::args().collect();
    for i in 0..args.len().saturating_sub(1) {
        if args[i] == "--perf-log" && !args[i + 1].starts_with("--") {
            return Some(std::path::PathBuf::from(args[i + 1].clone()));
        }
    }
    None
}

fn parse_play_test_config() -> Option<app::PlayTestConfig> {
    let path = std::path::PathBuf::from(arg_value("--play-test")?);
    let duration_secs = arg_value("--play-duration")
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(30.0);
    Some(app::PlayTestConfig {
        path,
        duration: std::time::Duration::from_secs_f64(duration_secs),
        mute: has_arg("--play-muted") || has_arg("--mute"),
        start_secs: arg_value("--play-test-start")
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v >= 0.0),
        skip_vst3: has_arg("--play-test-skip-vst3"),
    })
}

fn parse_startup_open_path_arg() -> Option<std::path::PathBuf> {
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    parse_startup_open_path_arg_from(&args).map(absolutize_startup_open_path)
}

fn parse_startup_open_path_arg_from(args: &[std::ffi::OsString]) -> Option<std::path::PathBuf> {
    let mut i = 1;
    while i < args.len() {
        let arg = &args[i];
        if arg.as_os_str() == std::ffi::OsStr::new("--") {
            return args
                .get(i + 1)
                .map(|arg| std::path::PathBuf::from(arg.as_os_str()));
        }

        if let Some(flag) = arg.to_str() {
            if flag.starts_with("--") {
                if flag == "--perf-log"
                    && args
                        .get(i + 1)
                        .and_then(|next| next.to_str())
                        .is_some_and(|next| !next.starts_with("--"))
                {
                    i += 2;
                    continue;
                }
                i += if cli_flag_takes_value(flag) { 2 } else { 1 };
                continue;
            }
        }

        return Some(std::path::PathBuf::from(arg.as_os_str()));
    }
    None
}

fn absolutize_startup_open_path(path: std::path::PathBuf) -> std::path::PathBuf {
    let path = crate::path_key::normalize_input_path(&path);
    if path.is_absolute() {
        return path;
    }
    let absolute = std::env::current_dir()
        .map(|cwd| cwd.join(&path))
        .unwrap_or(path);
    crate::path_key::normalize_input_path(&absolute)
}

fn cli_flag_takes_value(flag: &str) -> bool {
    mimageviewer_browser_view_ipc::option_takes_value(flag)
}

fn configure_root_gpu_descriptor(
    descriptor: &mut wgpu::InstanceDescriptor,
    request: wgpu_backend_policy::GpuBackendRequest,
) {
    descriptor.backends = request.backends();
    descriptor.backend_options.dx12.shader_compiler = wgpu::Dx12Compiler::Fxc;
}

/// メインウィンドウの最小 inner サイズ (論理ポイント)。これ以下ではアドレスバーの
/// ウィジェットが重なり、in-window 表示の消しゴムパネル (非スクロール、高さ約 572px)
/// が下端で切れる。
const MIN_INNER_SIZE: [f32; 2] = [640.0, 580.0];

fn sane_window_size(size: [f32; 2]) -> bool {
    size[0].is_finite()
        && size[1].is_finite()
        && size[0] >= 320.0
        && size[1] >= 240.0
        && size[0] <= 16_384.0
        && size[1] <= 16_384.0
}

fn load_icon() -> egui::IconData {
    app_icon::process_icon_data()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::path::PathBuf;

    #[test]
    fn startup_privacy_option_inventory_matches_parser() {
        let parser = include_str!("../crates/browser-view-ipc/src/lib.rs")
            .split("pub fn option_takes_value")
            .nth(1)
            .unwrap()
            .split("/// Arguments exclude argv[0]")
            .next()
            .unwrap();
        let pattern = regex::Regex::new(r#""(--[a-z-]+)""#).unwrap();
        let expected: std::collections::BTreeSet<_> = pattern
            .captures_iter(parser)
            .map(|capture| capture.get(1).unwrap().as_str())
            .collect();
        let actual: std::collections::BTreeSet<_> =
            miv_startup::VALUE_OPTIONS.iter().copied().collect();
        assert_eq!(expected, actual);
        assert!(actual.iter().all(|flag| cli_flag_takes_value(flag)));
        assert_eq!(
            miv_startup::known_option("--start-in-tray")
                .unwrap()
                .as_str(),
            "--start-in-tray"
        );
    }

    #[test]
    fn section1463_cli_core_keeps_received_view_intent_and_ordinary_value_boundaries() {
        for flag in [
            "--view",
            "--browser-view",
            "--whatsnew-from",
            "--test-script",
            "--test-evidence-dir",
            "--settings-override",
            "--perf-log-path",
            "--miv-sound-migration-source",
            "--not-a-value-option",
        ] {
            assert_eq!(
                cli_flag_takes_value(flag),
                mimageviewer_browser_view_ipc::option_takes_value(flag),
                "{flag}"
            );
        }
        for values in [
            vec!["core.exe", "--view", "日本語.zip"],
            vec!["core.exe", "--view", "--", "--browser-view"],
            vec!["core.exe", "--data-dir", "isolated", "--view", "日本語.zip"],
        ] {
            let args = os_args(&values);
            let wire = mimageviewer_browser_view_ipc::parse_cli(&args[1..])
                .unwrap()
                .unwrap();
            let initial = single_instance::browser_view::startup_request(&wire);
            assert_eq!(initial.path, wire.path);
            assert_eq!(
                initial.request.intent,
                app::ViewerOpenIntent::ExternalViewReceived { placement: None }
            );
        }
        for values in [
            vec!["core.exe", "--perf-log-path", "--view"],
            vec!["core.exe", "--data-dir", "--view"],
            vec!["core.exe", "--whatsnew-from", "--view"],
        ] {
            let args = os_args(&values);
            assert!(
                mimageviewer_browser_view_ipc::parse_cli(&args[1..])
                    .unwrap()
                    .is_none()
            );
            assert_eq!(parse_startup_open_path_arg_from(&args), None);
        }
        let args = os_args(&["core.exe", "--", "--view"]);
        assert!(
            mimageviewer_browser_view_ipc::parse_cli(&args[1..])
                .unwrap()
                .is_none()
        );
        assert_eq!(
            parse_startup_open_path_arg_from(&args),
            Some("--view".into())
        );
        assert!(cli_flag_takes_value("--view"));
    }

    #[test]
    fn browser818_cli_core_keeps_browser_intent_and_never_opens_rectangle_as_path() {
        let args = os_args(&[
            "core.exe",
            "--browser-view",
            "-800,0,0,600,0",
            "--",
            "日本語.png",
        ]);
        let wire = mimageviewer_browser_view_ipc::parse_cli(&args[1..])
            .unwrap()
            .unwrap();
        let initial = single_instance::browser_view::startup_request(&wire);
        assert!(initial.request.intent.is_browser_overlay());
        assert!(initial.path.ends_with("日本語.png"));
        assert_eq!(
            parse_startup_open_path_arg_from(&args),
            Some(PathBuf::from("日本語.png"))
        );
        let value_only = os_args(&["core.exe", "--browser-view", "-800,0,0,600,0"]);
        assert_eq!(parse_startup_open_path_arg_from(&value_only), None);
        assert!(mimageviewer_browser_view_ipc::parse_cli(&value_only[1..]).is_err());
        for values in [
            vec!["core.exe", "--", "--browser-view"],
            vec!["core.exe", "ordinary.png"],
            vec!["core.exe", "--data-dir", "isolated", "ordinary.png"],
        ] {
            let normal = os_args(&values);
            assert!(
                mimageviewer_browser_view_ipc::parse_cli(&normal[1..])
                    .unwrap()
                    .is_none()
            );
            assert_eq!(
                parse_startup_open_path_arg_from(&normal),
                Some(PathBuf::from(*values.last().unwrap()))
            );
        }
    }

    #[test]
    fn gpu_startup_root_descriptor_uses_requested_api_and_fxc() {
        use wgpu_backend_policy::GpuBackendRequest as Request;
        for request in [Request::Auto, Request::Dx12, Request::Vulkan] {
            let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
            configure_root_gpu_descriptor(&mut descriptor, request);
            assert_eq!(descriptor.backends, request.backends());
            assert!(matches!(
                descriptor.backend_options.dx12.shader_compiler,
                wgpu::Dx12Compiler::Fxc
            ));
        }
    }

    #[test]
    fn gpu_startup_values_never_become_core_open_paths() {
        for flag in ["--gpu-backend", "--gpu-test-fail-device"] {
            for value in ["auto", "dx12", "vulkan"] {
                let args = os_args(&["core.exe", flag, value]);
                assert_eq!(parse_startup_open_path_arg_from(&args), None);
                let args = os_args(&["core.exe", flag, value, "C:\\images"]);
                assert_eq!(
                    parse_startup_open_path_arg_from(&args),
                    Some(PathBuf::from("C:\\images"))
                );
                let args = os_args(&["core.exe", flag, value, "--", "--book"]);
                assert_eq!(
                    parse_startup_open_path_arg_from(&args),
                    Some(PathBuf::from("--book"))
                );
            }
        }
    }

    #[test]
    fn source_close_probe_values_never_become_startup_open_paths() {
        let args = os_args(&[
            "core.exe",
            "--miv-sound-migrate-only",
            "--miv-sound-migration-original-browser",
            "1234",
            "--miv-sound-migration-close-file",
            "source.stop",
        ]);
        assert_eq!(parse_startup_open_path_arg_from(&args), None);
    }

    #[test]
    fn panic_and_watchdog_direct_log_remains_independent_of_full_stalled_writer() {
        let directory = tempfile::tempdir().unwrap();
        let writer = crate::log_writer::test_support::writer(directory.path(), 1, 65536);
        let pause = writer.pause_write();
        assert!(writer.submit_normal(crate::safe_format!("occupy queue budget during disk stall")));
        pause.entered();
        let root = directory.path().to_owned();
        let producer = writer.clone();
        let (finished, received) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            let unwind = std::panic::catch_unwind(|| {
                write_critical_diagnostic(
                    &crate::safe_format!("PANIC witness"),
                    |message| append_panic_log_entry_in(&root, message),
                    |message| {
                        assert!(!producer.submit_normal(crate::safe_format!("{message}")));
                    },
                );
                panic!("isolated panic fixture");
            });
            assert!(unwind.is_err());
            // The UI-hang watchdog uses this direct sink without the general queue.
            append_panic_log_entry_in(&root, &crate::safe_format!("UI THREAD HANG witness"));
            finished.send(()).unwrap();
        });
        let complete = received
            .recv_timeout(std::time::Duration::from_secs(1))
            .is_ok();
        let direct = std::fs::read_to_string(directory.path().join("panic.log")).unwrap();
        drop(pause);
        thread.join().unwrap();
        assert!(
            complete,
            "critical diagnostics waited on the general writer"
        );
        assert!(direct.contains("PANIC witness"));
        assert!(direct.contains("UI THREAD HANG witness"));
        assert!(writer.shutdown());
    }

    #[test]
    fn tray_start_1417_secondary_dispatch_policy() {
        for (args, noop) in [
            (vec!["core.exe", "--start-in-tray"], true),
            (vec!["core.exe"], false),
            (vec!["core.exe", "--start-in-tray", "book.zip"], false),
            (
                vec!["core.exe", "--start-in-tray", "--view", "book.zip"],
                false,
            ),
            (vec!["core.exe", "--", "--start-in-tray"], false),
            (vec!["core.exe", "--data-dir", "--start-in-tray"], false),
        ] {
            let args = os_args(&args);
            let tray = mimageviewer_browser_view_ipc::start_in_tray_requested(&args[1..]);
            let has_target = mimageviewer_browser_view_ipc::parse_cli(&args[1..])
                .unwrap()
                .is_some()
                || parse_startup_open_path_arg_from(&args).is_some();
            assert_eq!(
                mimageviewer_browser_view_ipc::secondary_tray_start_is_noop(tray, has_target),
                noop,
                "{args:?}"
            );
        }
    }

    fn os_args(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    #[test]
    fn startup_open_path_uses_first_positional_path() {
        let args = os_args(&["mimageviewer.exe", r"C:\books\book.zip"]);
        assert_eq!(
            parse_startup_open_path_arg_from(&args),
            Some(PathBuf::from(r"C:\books\book.zip"))
        );
    }

    #[test]
    fn startup_open_path_skips_known_option_values() {
        let args = os_args(&[
            "mimageviewer.exe",
            "--data-dir",
            r"D:\miv-data",
            "--window-size",
            "1400x860",
            r"C:\books\book.rar",
        ]);
        assert_eq!(
            parse_startup_open_path_arg_from(&args),
            Some(PathBuf::from(r"C:\books\book.rar"))
        );
    }

    #[test]
    fn startup_open_path_does_not_open_test_script_value() {
        let args = os_args(&[
            "mimageviewer.exe",
            "--data-dir",
            r"D:\miv-data",
            "--test-script",
            r"D:\scripts\smoke.rhai",
        ]);
        assert_eq!(parse_startup_open_path_arg_from(&args), None);
    }

    #[test]
    fn startup_open_path_skips_perf_log_optional_path() {
        let args = os_args(&[
            "mimageviewer.exe",
            "--perf-log",
            r"C:\logs\startup.jsonl",
            r"C:\books\book.cbz",
        ]);
        assert_eq!(
            parse_startup_open_path_arg_from(&args),
            Some(PathBuf::from(r"C:\books\book.cbz"))
        );
    }

    #[test]
    fn startup_open_path_allows_delimiter() {
        let args = os_args(&["mimageviewer.exe", "--", r"C:\books\--book.zip"]);
        assert_eq!(
            parse_startup_open_path_arg_from(&args),
            Some(PathBuf::from(r"C:\books\--book.zip"))
        );
    }

    #[test]
    fn startup_open_path_absolutizes_relative_path() {
        let path = absolutize_startup_open_path(PathBuf::from("book.zip"));
        assert!(path.is_absolute());
        assert!(path.ends_with("book.zip"));
    }

    #[cfg(windows)]
    #[test]
    fn startup_open_path_standardizes_mixed_absolute_path() {
        let args = os_args(&["mimageviewer.exe", r"g:/home/comfyui\genshin_random"]);
        let path = absolutize_startup_open_path(parse_startup_open_path_arg_from(&args).unwrap());
        assert_eq!(
            path.as_os_str(),
            std::ffi::OsStr::new(r"G:\home\comfyui\genshin_random")
        );
    }
}

pub use ui_dialogs::draw_cache_manager_snapshot_fixture;
#[doc(hidden)]
pub use ui_dialogs::draw_omitted_entries_snapshot_fixture;
pub use ui_dialogs::preferences::draw_file_type_visibility_snapshot_fixture;
pub use ui_dialogs::preferences::{
    draw_fullscreen_fit_cycle_settings, draw_fullscreen_specified_scale_live_settings,
    draw_fullscreen_specified_scale_settings,
};
#[doc(hidden)]
pub use ui_main::address_breadcrumb::{
    draw_drives_snapshot_fixture as draw_address_breadcrumb_drives_snapshot_fixture,
    draw_history_snapshot_fixture as draw_address_breadcrumb_history_snapshot_fixture,
    draw_large_menu_snapshot_fixture as draw_address_breadcrumb_large_menu_snapshot_fixture,
    draw_menu_snapshot_fixture as draw_address_breadcrumb_menu_snapshot_fixture,
    draw_snapshot_fixture as draw_address_breadcrumb_snapshot_fixture,
};
pub use ui_main::draw_file_type_visibility_status_snapshot_fixture;

pub(crate) mod archive_visibility;

pub mod same_name_folder_book;

pub use ui_dialogs::preferences::draw_same_name_folder_book_settings_snapshot_fixture;

mod ui_image_folder_zip;
pub use ui_image_folder_zip::draw_snapshot as draw_image_folder_zip_snapshot;

pub mod avif_decoder;
pub mod image_decode;

#[doc(hidden)]
pub use ui_dialogs::cover_crop::{
    draw_cover_auto_crop_snapshot_fixture, draw_cover_crop_snapshot_fixture,
};

#[doc(hidden)]
pub use ui_dialogs::draw_name_part_snapshot_fixture;
pub use ui_dialogs::image_combine::draw_image_combine_reopen_snapshot_fixture;
#[doc(hidden)]
pub use ui_dialogs::image_combine::draw_image_combine_snapshot_fixture;
#[doc(hidden)]
pub use ui_dialogs::image_combine::draw_image_combine_transparent_snapshot_fixture;

#[cfg(any(
    feature = "dev-tools",
    feature = "manual-e2e",
    all(feature = "test-script", windows)
))]
pub mod dev_tool_paths;
#[cfg(all(feature = "test-script", windows))]
#[doc(hidden)]
pub mod log_names;

pub use ui_dialogs::draw_help_ask_chat_snapshot_fixture;

pub(crate) mod slideshow_shuffle;

pub(crate) mod index_book_candidates;
pub(crate) mod index_candidate;
pub(crate) mod index_list_compare;
pub(crate) mod index_reflection;

pub(crate) mod file_list_runtime;
pub(crate) mod index_list_feed;

#[cfg(test)]
pub(crate) mod file_list_test_probe;

#[doc(hidden)]
pub use ui_dialogs::preferences::operation_customize::screen::snapshots::OperationScreenSnapshot;
