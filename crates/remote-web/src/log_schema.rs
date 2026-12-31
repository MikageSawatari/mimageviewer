//! Diagnostic schemas for the HTTP server and browser telemetry.
//! Only values admitted by a schema reach the rotating JSONL writer.
use serde_json::{Map, Value, json};

const IPC_FIELDS: &str = "ipc_status ipc_ms ipc_retry_count ipc_retry_statuses ipc_connection_id ipc_stage ipc_error_kind ipc_os_error ipc_all_in_flight ipc_all_limit ipc_heavy_in_flight ipc_heavy_limit ipc_prefetch_in_flight ipc_prefetch_limit ipc_stream_in_flight ipc_stream_limit";

const SERVER_GROUPS: &[(&str, &str)] = &[
    ("video_stream", "error_code internal_message"),
    ("session", "status"),
    (
        "pin_auth",
        "success reason error remember cookie_secure failure_count lockout_remaining_seconds attempt_skipped_during_lockout",
    ),
    (
        "collection",
        "kind entry_count group_count configured_spread effective_spread reading_direction force_single_page collection_count catalog_revision",
    ),
    (
        "favorite_search",
        "query_length kind entry_count index_state",
    ),
    ("tag_browse", "all_count index_state"),
    ("tag_items", "tag_length kind entry_count index_state"),
    (
        "list",
        "entry_count core_entry_count zip_count pdf_count scan_ms materialize_ms",
    ),
    (
        "container",
        "entry_count group_count configured_spread effective_spread reading_direction force_single_page truncated",
    ),
    ("write", "kind"),
    (
        "thumb",
        "cache_tier target_px address_kind source_kind blob_bytes",
    ),
    (
        "page",
        "address_kind priority target_px output_width output_height content_type blob_bytes",
    ),
    ("page_demand", ""),
    (
        "image",
        "source_width source_height output_width output_height requested_width decode_ms resize_ms webp_encode_ms source_read_ms source_bytes passthrough",
    ),
    (
        "proxy",
        "remote_addr x_forwarded_for x_forwarded_proto tailscale_user_header_names https_detected https_source",
    ),
];

const EVENT_FIELDS: &[(&str, &str)] = &[
    (
        "remote_session",
        "action reason observer observed_status http_status from_status from_phase from_blocks_interaction to_status to_phase to_blocks_interaction disconnect_reason",
    ),
    (
        "error",
        "route category error_name line column error_event_kind stage failed_file_count window_error_seen expected_kind resolved_kind entry_found image_found screen_context reason requested_group_index snapshot_group_index requested_reanchor displayed_reanchor render_trigger viewer_update_reason resource status requested_page_identity response_page_identity internal_reason generation timeout_ms elapsed_ms attempts target_generation native_hls_can_play_type media_source_supported managed_media_source_supported hls_js_supported hls_error_type hls_error_details fatal fragment_type fragment_sequence ready_state network_state media_error_code current_time_secs buffered_range_count buffered_ahead_secs seekable_range_count playback_mode paused ended hls_loading_enabled hls_buffering_enabled hls_current_level hls_load_level generation_switching waiting_trigger elapsed_since_progress_ms media_segments_loaded play_attempt_sequence play_attempt_count play_success_count play_rejection_count play_pending_count play_rejection_name remote_address server_message diagnostic_message",
    ),
    (
        "command",
        "command input_source input_detail context payload mediaKind open_route handled",
    ),
    (
        "page_prefetch",
        "status fetch_ms bytes requested_width message",
    ),
    ("page_congestion", "retry_count wait_ms outcome"),
    ("page_coordinator", "status reason"),
    (
        "page_resource_eviction",
        "key reason retained_count retained_bytes",
    ),
    (
        "load_focus",
        "followed_in_app_reload focused tag input_type class_name focus_visible",
    ),
    (
        "app_version",
        "action running_asset_token served_asset_token versions_match update_outcome",
    ),
    (
        "browser_double_tap",
        "action decision tap_pair_sequence previous_tap_elapsed_ms previous_tap_distance_px recognized_double_tap suppressed excluded exclusion_reason event_cancelable",
    ),
    ("viewer_exit", "used_history viewer_depth fell_back"),
    (
        "spread_refresh",
        "outcome reason render_trigger stage viewer_update_reason",
    ),
    (
        "folder_list",
        "fetch_ms first_paint_ms entry_count container_count",
    ),
    ("viewer_update", "outcome reason stage render_trigger"),
    (
        "thumbnail_retry",
        "status error retry_count admission_wait_count",
    ),
    (
        "thumbnail_grid",
        "duration_ms rendered_count folder_entry_count not_found_count",
    ),
    (
        "viewer_layout",
        "action reason fit_mode previous_css_width previous_css_height css_width css_height spread_pages viewer_scale visual_viewport_scale stage_css_width stage_css_height window_inner_width window_inner_height visual_viewport_width visual_viewport_height panel_open bars_visible",
    ),
    (
        "image",
        "route request_id name fetch_ms bytes decode_ms tap_to_display_ms requested_width css_width css_height device_pixel_ratio fit_mode render_trigger viewer_scale visual_viewport_scale stage_css_width stage_css_height window_inner_width window_inner_height visual_viewport_width visual_viewport_height panel_open bars_visible prefetch_status decode_ahead_reused decode_ahead_reason decoded_unit_count spread_pages",
    ),
    (
        "page_decode_ahead_display",
        "reused reason tap_to_display_ms retained_unit_count spread_pages",
    ),
    (
        "viewer_gesture",
        "action reason pointers pinched gesture moved cancelled elapsed_ms dx dy fit_mode viewer_scale visual_viewport_scale",
    ),
    (
        "visual_viewport",
        "action previous_scale visual_viewport_scale offset_top offset_left scroll_x scroll_y preceding_tap_pair_sequence preceding_tap_pair_age_ms preceding_tap_pair_elapsed_ms preceding_tap_pair_distance_px preceding_tap_pair_recognized preceding_tap_pair_suppressed preceding_tap_pair_excluded preceding_tap_pair_exclusion_reason preceding_tap_pair_cancelable",
    ),
    (
        "page_display",
        "outcome reason requested_group_index requested_page_numbers seek_group_index seek_page_label candidate_image_ids applied_image_ids",
    ),
    (
        "video_health",
        "trigger current_time_secs source_position_secs buffer_ahead_secs buffered_range_count ready_state network_state media_error_code paused ended play_requested waiting playback_mode generation dropped_video_frames total_video_frames hls_bandwidth_bps hls_loading_enabled hls_buffering_enabled last_fragment_load_ms last_fragment_sequence connection_effective_type connection_rtt_ms connection_downlink_mbps play_attempt_count play_success_count play_rejection_count play_pending_count last_play_rejection_name remote_address server_message diagnostic_message",
    ),
];

const COMMON_EVENT_FIELDS: &str = "type telemetry_tier client_event_sequence client_event_timestamp_ms client_timestamp_ms client_id remote_session_correlation";

const NUMBERS: &str = "ipc_ms ipc_retry_count ipc_connection_id ipc_os_error ipc_all_in_flight ipc_all_limit ipc_heavy_in_flight ipc_heavy_limit ipc_prefetch_in_flight ipc_prefetch_limit ipc_stream_in_flight ipc_stream_limit failure_count lockout_remaining_seconds entry_count group_count collection_count container_count catalog_revision query_length tag_length all_count core_entry_count zip_count pdf_count scan_ms materialize_ms target_px output_width output_height source_width source_height requested_width decode_ms resize_ms webp_encode_ms source_read_ms client_timestamp_ms event_count client_event_sequence client_event_timestamp_ms http_status line column failed_file_count requested_group_index snapshot_group_index timeout_ms elapsed_ms attempts target_generation fragment_sequence ready_state network_state media_error_code current_time_secs buffered_range_count buffered_ahead_secs seekable_range_count hls_current_level hls_load_level elapsed_since_progress_ms media_segments_loaded play_attempt_sequence play_attempt_count play_success_count play_rejection_count play_pending_count generation fetch_ms retry_count wait_ms retained_count tap_pair_sequence previous_tap_elapsed_ms previous_tap_distance_px viewer_depth first_paint_ms admission_wait_count duration_ms rendered_count folder_entry_count not_found_count previous_css_width previous_css_height css_width css_height spread_pages viewer_scale visual_viewport_scale stage_css_width stage_css_height window_inner_width window_inner_height visual_viewport_width visual_viewport_height decoded_unit_count tap_to_display_ms device_pixel_ratio retained_unit_count pointers dx dy previous_scale offset_top offset_left scroll_x scroll_y preceding_tap_pair_sequence preceding_tap_pair_age_ms preceding_tap_pair_elapsed_ms preceding_tap_pair_distance_px seek_group_index source_position_secs buffer_ahead_secs dropped_video_frames total_video_frames hls_bandwidth_bps last_fragment_load_ms last_fragment_sequence connection_rtt_ms connection_downlink_mbps downlink_mbps page_number";
const FLAGS: &str = "success remember cookie_secure attempt_skipped_during_lockout force_single_page truncated passthrough https_detected from_blocks_interaction to_blocks_interaction window_error_seen entry_found image_found media_source_supported managed_media_source_supported hls_js_supported fatal paused ended hls_loading_enabled hls_buffering_enabled generation_switching followed_in_app_reload focused focus_visible versions_match recognized_double_tap suppressed excluded event_cancelable handled used_history fell_back panel_open bars_visible decode_ahead_reused reused pinched moved cancelled preceding_tap_pair_recognized preceding_tap_pair_suppressed preceding_tap_pair_excluded preceding_tap_pair_cancelable play_requested waiting";
const SIZES: &str = "blob_bytes source_bytes bytes retained_bytes";
const TEXT_LENGTHS: &str = "internal_message message stack diagnostic_message server_message remote_addr x_forwarded_for name class_name client_id remote_session_correlation running_asset_token served_asset_token key seek_page_label entry_name prefix";
const WORD_FIELDS: &str = "type kind category error_name status reason stage render_trigger viewer_update_reason expected_kind resolved_kind screen_context error_event_kind ipc_status ipc_stage ipc_error_kind index_state address_kind priority source_kind cache_tier configured_spread effective_spread reading_direction content_type error_code error x_forwarded_proto https_source action observer observed_status from_status from_phase to_status to_phase disconnect_reason outcome tag input_type update_outcome decision exclusion_reason command input_source context mediaKind open_route fit_mode prefetch_status decode_ahead_reason gesture preceding_tap_pair_exclusion_reason trigger playback_mode connection_effective_type last_play_rejection_name play_rejection_name internal_reason native_hls_can_play_type hls_error_type hls_error_details fragment_type waiting_trigger telemetry_tier effective_type input_detail requested_reanchor displayed_reanchor";

// Values emitted by command-core.mjs, app.js, video-stream.mjs and the HTTP/IPC producers.
// This is a closed word table, never a spelling or prefix heuristic.
const WORDS: &str = "
    remote_session error command page_prefetch page_congestion page_coordinator page_resource_eviction
    load_focus app_version browser_double_tap viewer_exit spread_refresh folder_list viewer_update
    thumbnail_retry thumbnail_grid viewer_layout image page_decode_ahead_display viewer_gesture
    visual_viewport page_display video_health
    Error EvalError RangeError ReferenceError SyntaxError TypeError URIError AggregateError
    AbortError NotAllowedError NotSupportedError NetworkError InvalidStateError SecurityError other unknown
    string object undefined number boolean
    boot_error boot_fallback window_error unhandled_rejection fetch_non_2xx fetch_error image_load_error spread_load_error
    page_demand_error media_open_route_rejected viewer_position_apply_error reading_progress_session_mismatch
    video_progress_write_error reading_progress_write_error spread_refresh_error video_viewer_entry_rejected
    viewer_position_open_error viewer_update_error page_decode_ahead_error page_identity_mismatch
    video_stream_media_stalled video_stream_media_element_error video_stream_generation_switch_failed
    video_stream_hls_js_load_failed video_stream_playback_unsupported video_stream_hls_fatal video_stream_hls_error
    video_stream_play_rejected video_seek_thumbnail_failed video_stream_playback_waiting video_stream_playback_stalled video_stream_start_no_segment
    initial_render auth_status pin_login authenticated_startup opaque_script_error exception
    acquire ping video_poll video_request page_request api_request auth client control_transition
    request_started active inactive acquiring reconnecting recoverable disconnected other_device local_in_use
    superseded expired not_acquired unavailable session_id_mismatch network_error pin_required
    normal debug ready skip skipped failed error ok applied not_applied ignored cancelled aborted
    page width original single ltr ltr_cover rtl rtl_cover split_ltr split_rtl full left right
    native hls_js unsupported periodic hud waiting_threshold stall_terminal hls_fatal media_error play_rejected
    waiting stalled media_element_stalled media_element_error hls_error_event media_play_promise_rejected
    playback_waiting_warning seek_thumbnail_request_failed hls_js_script_load_failed
    2g 3g 4g slow-2g http https direct_tls x_forwarded_proto plain_http
    home folder container media image audio video zip pdf epub file favorite saved_collection
    saved_collection_catalog missing foreground prefetch miv_ipc raw_prefetch_skipped admission_busy
    ipc_response_type_mismatch ipc_error miv_collection_error miv_media_error miv_thumbnail_error miv_write_error
    jump_thumbnail_not_found network_path_not_supported no_thumbnail thumbnail_not_ready raw_busy
    bad_request forbidden internal invalid_state job_gone not_ready page_not_applicable page_out_of_range session_closing start_expired
    badrequest conflict incompatible notfound preparefailed starting
    session_nonce_generation_failed protocol_version_mismatch
    version_check session_acquire suppression_decision refit pinch_end dropped gesture_none
    scale_changed offset_recovered dom_committed pending_superseded queue_cleared load_sequence_mismatch
    abort remote_state_generation_unattested remote_state_generation_mismatch remote_session_unattested
    fetch_failed decode_failed apply_failed
    image/jpeg image/png image/webp image/bmp image/gif image/avif
    none probably maybe networkError mediaError muxError keySystemError otherError
    main audio subtitle FRAG_LOAD_ERROR FRAG_LOAD_TIMEOUT fragLoadError fragLoadTimeOut
    manifestLoadError manifestLoadTimeOut levelLoadError levelLoadTimeOut
    bufferStalledError bufferAppendError bufferFullError fragParsingError
    bufferAddCodecError bufferAppendingError bufferIncompatibleCodecsError bufferNudgeOnStall bufferSeekOverHole
    attachMediaError fragDecryptError fragGap keyLoadError keyLoadTimeOut internalException levelEmptyError
    levelParsingError levelSwitchError manifestParsingError manifestIncompatibleCodecsError remuxAllocError
    audioTrackLoadError audioTrackLoadTimeOut subtitleTrackLoadError subtitleTrackLoadTimeOut
    body input textarea button select a div BODY INPUT TEXTAREA BUTTON SELECT A DIV
    all allowed archive audio_viewer back broken_pipe browser_default cache_epoch_changed_before_group_load click
    collection completed connect connection_closed connection_info connection_info_rejected connection_info_response_type_mismatch consume_retry_budget container_changed_before_load
    container_changed_during_load container_load_aborted container_load_failed container_load_not_applied container_missing_before_load container_missing_during_load container_viewer current current_page_missing
    direct_audio direct_image direct_video disabled display_failed display_superseded double_tap drive_list empty
    excluded false favorites final_cover_follow_global final_cover_off final_cover_on first_load first_page fit_change
    fit_cycle fit_original fit_page fit_width folder_browser forward gesture grid grid_down
    grid_first grid_last grid_left grid_page_next grid_page_prev grid_right grid_select grid_up group_changed_before_group_load
    group_load_aborted group_load_superseded group_load_thrown group_missing group_missing_before_load handled hit invalid_data invalid_response
    io_error keyboard keyboard_shortcut last_page last_page_alone_follow_global last_page_alone_off last_page_alone_on list load_request_changed_after_group_load
    loading logout long_press manual media_audio_track media_quality media_seek_absolute media_seek_relative media_toggle_play
    media_volume menu miss miv_ai_badrequest miv_ai_forbidden miv_ai_internal miv_ai_jobgone miv_ai_notfound miv_ai_notready
    miv_ai_pagenotapplicable miv_ai_pageoutofrange miv_ai_sessionclosing miv_ai_startexpired miv_archive_badrequest miv_archive_forbidden miv_archive_internal miv_archive_invalidstate miv_archive_jobgone
    miv_archive_notfound miv_archive_notready miv_archive_sessionclosing miv_archive_startexpired miv_bad_request miv_busy miv_collection_bad_request miv_collection_busy miv_collection_internal
    miv_collection_not_found miv_favorite_not_found miv_generation_failed miv_internal miv_media_bad_request miv_media_busy miv_media_cancelled miv_media_favorite_not_found miv_media_internal
    miv_media_not_found miv_media_page_out_of_range miv_media_password_required miv_media_path_rejected miv_media_render_failed miv_media_unsupported miv_no_thumbnail miv_not_found miv_not_ready
    miv_page_out_of_range miv_password_required miv_path_rejected miv_persistent_collection_badrequest miv_persistent_collection_busy miv_persistent_collection_cancelled miv_persistent_collection_conflict miv_persistent_collection_incompatible miv_persistent_collection_internal
    miv_persistent_collection_notfound miv_persistent_collection_preparefailed miv_persistent_collection_starting miv_persistent_collection_unavailable miv_raw_capacity miv_raw_prefetch_skipped miv_unsupported miv_video_badrequest miv_video_busy
    miv_video_failed miv_video_favoritenotfound miv_video_generationmismatch miv_video_internal miv_video_notfound miv_video_notready miv_video_pathrejected miv_video_resourcetimeout miv_video_sessionmismatch
    miv_video_startencodertimeout miv_video_startplayertimeout miv_video_startplaylisttimeout miv_video_startqueuetimeout miv_video_startseektimeout miv_video_startuitimeout miv_video_uitimeout miv_video_unsupported miv_write_badrequest
    miv_write_busy miv_write_favoritenotfound miv_write_internal miv_write_notfound miv_write_pathrejected miv_write_persistencefailed miv_write_uitimeout miv_write_unsupported mouse
    navigation new next_page no_previous_tap no_resource not_available not_found not_handled not_reached
    not_reused open open_gesture_help open_home open_local_settings open_pipe open_position_failed open_route open_selected
    other_error page_after_cover_follow_global page_after_cover_off page_after_cover_on page_decode_ahead pan_by parent_folder pen permission_denied
    pointer prefetched preload_aborted preload_failed prev_page protocol_read protocol_write reader_spawn reader_spawn_thread
    reading_history reconnect recovered rejected reload_app request_apply_failed request_write request_write_connection_closed resize
    response_read response_read_broken_pipe response_read_timeout response_route response_route_disconnected response_route_response_type_mismatch response_route_unknown_request_id response_type_mismatch reused
    rewind_apply_failed session_active session_changed_before_group_load session_expired session_localinuse session_notacquired session_superseded set_rating set_transform
    singleton_last_center singleton_last_follow_global singleton_last_place singleton_placement_center singleton_placement_follow_global singleton_placement_place source_switch spread_cycle spread_ltr
    spread_ltr_cover spread_rtl spread_rtl_cover spread_single spread_split_ltr spread_split_rtl stale stream_bad_request stream_busy
    stream_failed stream_favorite_not_found stream_generation_mismatch stream_index stream_internal stream_not_found stream_not_ready stream_path_rejected stream_payload_too_large
    stream_resource_timeout stream_session_mismatch stream_start_encoder_timeout stream_start_player_timeout stream_start_playlist_timeout stream_start_queue_timeout stream_start_seek_timeout stream_start_ui_timeout stream_ui_timeout
    stream_unsupported suppressed swipe tap thread timed_out timeout toggle_bookmark toggle_fullscreen
    toggle_menu toggle_viewer_bars too_far too_late toolbar touch true unexpected_eof unexpected_error
    unknown_request_id user video_viewer viewer viewer_changed_after_group_load viewer_changed_before_group_load viewer_changed_before_load viewer_changed_during_load viewer_changed_on_error
    viewer_missing_before_load wheel zoom_in zoom_out zoom_reset
    QuotaExceededError authenticated automatic_reload bookmarks bookshelf busy connect_broken_pipe
    connect_busy connect_connection_reset connect_io connect_not_found connect_permission_denied connect_timeout connect_unexpected_eof
    connection_reset decode encode favorite_search frame_too_large
    get_adjustment_state get_item_state get_view_trim_state handshake_read handshake_read_broken_pipe handshake_read_busy handshake_read_connection_reset
    handshake_read_decode handshake_read_encode handshake_read_frame_too_large handshake_read_io handshake_read_not_found handshake_read_permission_denied handshake_read_timeout
    handshake_read_unexpected_eof handshake_write handshake_write_broken_pipe handshake_write_busy handshake_write_connection_reset handshake_write_decode handshake_write_encode
    handshake_write_frame_too_large handshake_write_io handshake_write_not_found handshake_write_permission_denied handshake_write_timeout handshake_write_unexpected_eof io
    ipc_busy ipc_protocol_error ipc_timeout list_book_bookmarks miv_not_running
    miv_remote_ai_badrequest miv_remote_ai_forbidden miv_remote_ai_internal miv_remote_ai_jobgone miv_remote_ai_notfound miv_remote_ai_notready miv_remote_ai_pagenotapplicable
    miv_remote_ai_pageoutofrange miv_remote_ai_sessionclosing miv_remote_ai_startexpired miv_remote_archive_badrequest miv_remote_archive_forbidden miv_remote_archive_internal miv_remote_archive_invalidstate
    miv_remote_archive_jobgone miv_remote_archive_notfound miv_remote_archive_notready miv_remote_archive_sessionclosing miv_remote_archive_startexpired pdf_page playback_progress_timeout rating record_reading_progress record_video_progress
    remove_book_bookmark request_write_broken_pipe request_write_busy request_write_connection_reset request_write_decode request_write_encode request_write_frame_too_large
    request_write_io request_write_not_found request_write_permission_denied request_write_timeout request_write_unexpected_eof resolved response_read_busy
    response_read_connection_reset response_read_decode response_read_encode response_read_frame_too_large response_read_io response_read_not_found response_read_permission_denied
    response_read_unexpected_eof saved_collection_navigate saved_collection_snapshot session_required set_adjustment set_book_bookmark_title
    set_bookmark set_final_cover_spread_preference set_page_alone_preference set_sort_order set_spread set_view_mode set_view_trim
    smart_folder tag_browse tag_items zip_directory zip_entry
    operation explicit_reconnect expired_operation version_unavailable banner_storage_unavailable
    banner_reload_already_attempted banner update_available dismissed reload_required
    preflight spread_refresh final_cover_spread_refresh singleton_spread_placement_refresh viewport_resize
    in_flight not_applicable unresolved range radio text password number
    seekbar seek_commit
    unknown_pointer overlapping_pointer pointers_remaining no_single swipe_left swipe_right swipe_up swipe_down tap_zone pan pinch pin_auth collection_load container_load resolve_current_page image_info layout group_load

";

fn contains(list: &str, key: &str) -> bool {
    list.split_ascii_whitespace().any(|word| word == key)
}

fn fixed_word(value: &str) -> Value {
    if let Some(word) = WORDS.split_ascii_whitespace().find(|word| *word == value) {
        return json!(word);
    }
    text_length(value)
}

fn text_length(value: &str) -> Value {
    json!(format!("<text n{}>", value.chars().count()))
}

fn fixed_route(raw: &str) -> String {
    let path = raw.split_once('?').map_or(raw, |(path, _)| path);
    if let Some(asset) = crate::http::web_asset_route_name(path) {
        return format!("/{asset}");
    }
    match path {
        "/" => "/",
        "/index.html" => "/index.html",
        "/apple-touch-icon.png" => "/apple-touch-icon.png",
        "/apple-touch-icon-precomposed.png" => "/apple-touch-icon-precomposed.png",
        "/favicon.ico" => "/favicon.ico",
        "/api/auth/status" => "/api/auth/status",
        "/api/auth/pin" => "/api/auth/pin",
        "/api/auth/logout" => "/api/auth/logout",
        "/api/app-version" => "/api/app-version",
        "/api/video/start" => "/api/video/start",
        "/api/video/control" => "/api/video/control",
        "/api/video/seek" => "/api/video/seek",
        "/api/video/thumbnail" => "/api/video/thumbnail",
        "/api/video/state" => "/api/video/state",
        "/api/video/jumps" => "/api/video/jumps",
        "/api/video/jump-thumbnail" => "/api/video/jump-thumbnail",
        "/api/video/stop" => "/api/video/stop",
        "/api/session/acquire" => "/api/session/acquire",
        "/api/session/ping" => "/api/session/ping",
        "/api/remote-state" => "/api/remote-state",
        "/api/favorites" => "/api/favorites",
        "/api/home" => "/api/home",
        "/api/collection" => "/api/collection",
        "/api/saved-collections" => "/api/saved-collections",
        "/api/saved-collection" => "/api/saved-collection",
        "/api/saved-collection/navigate" => "/api/saved-collection/navigate",
        "/api/search/favorites" => "/api/search/favorites",
        "/api/tags" => "/api/tags",
        "/api/tags/items" => "/api/tags/items",
        "/api/list" => "/api/list",
        "/api/container" => "/api/container",
        "/api/ai/jobs" => "/api/ai/jobs",
        "/api/archive/jobs" => "/api/archive/jobs",
        "/api/write" => "/api/write",
        "/api/thumb" => "/api/thumb",
        "/api/image-info" => "/api/image-info",
        "/api/image" => "/api/image",
        "/api/page" => "/api/page",
        "/api/raw-prefetch-window" => "/api/raw-prefetch-window",
        "/api/page/demand" => "/api/page/demand",
        "/api/telemetry" => "/api/telemetry",
        _ => dynamic_route(path),
    }
    .to_owned()
}

fn dynamic_route(path: &str) -> &'static str {
    let parts: Vec<_> = path.split('/').collect();
    match parts.as_slice() {
        ["", "api", "ai", "jobs", id] if !id.is_empty() => "/api/ai/jobs/:id",
        ["", "api", "ai", "jobs", id, "result"] if !id.is_empty() => "/api/ai/jobs/:id/result",
        ["", "api", "archive", "jobs", id] if !id.is_empty() => "/api/archive/jobs/:id",
        ["", "api", "archive", "jobs", id, "result"] if !id.is_empty() => {
            "/api/archive/jobs/:id/result"
        }
        ["", "api", "archive", "jobs", id, "confirm"] if !id.is_empty() => {
            "/api/archive/jobs/:id/confirm"
        }
        ["", "api", "archive", "jobs", id, "password"] if !id.is_empty() => {
            "/api/archive/jobs/:id/password"
        }
        ["", "stream", session, generation, name]
            if session.parse::<u64>().is_ok() && generation.parse::<u64>().is_ok() =>
        {
            match *name {
                "index.m3u8" => "/stream/:id/:id/index.m3u8",
                "media.m3u8" => "/stream/:id/:id/media.m3u8",
                "init.mp4" => "/stream/:id/:id/init.mp4",
                other
                    if other
                        .strip_suffix(".m4s")
                        .is_some_and(|id| id.parse::<u64>().is_ok()) =>
                {
                    "/stream/:id/:id/:id.m4s"
                }
                _ => "unknown-route",
            }
        }
        _ => "unknown-route",
    }
}

pub(super) fn request_path(raw: &str) -> String {
    fixed_route(raw)
}

pub(super) fn method(value: &str) -> &'static str {
    [
        "GET", "POST", "DELETE", "HEAD", "PUT", "PATCH", "OPTIONS", "CONNECT", "TRACE",
    ]
    .into_iter()
    .find(|method| *method == value)
    .unwrap_or("unknown")
}

pub(super) fn rounded_bytes(value: u64) -> u64 {
    value / 1024 * 1024
}

fn copy_object(value: &Value, allowed: &str, common: &str, dropped: &mut u64) -> Value {
    if value.is_null() {
        return Value::Null;
    }
    let Some(object) = value.as_object() else {
        *dropped += 1;
        return Value::Null;
    };
    let mut result = Map::new();
    for (key, value) in object {
        let Some(field) = allowed
            .split_ascii_whitespace()
            .chain(common.split_ascii_whitespace())
            .find(|field| *field == key)
        else {
            *dropped += 1;
            continue;
        };
        if let Some(value) = field_value(field, value, dropped) {
            result.insert(field.to_owned(), value);
        } else {
            *dropped += 1;
        }
    }
    Value::Object(result)
}

fn field_value(field: &str, value: &Value, dropped: &mut u64) -> Option<Value> {
    if value.is_null() {
        return Some(Value::Null);
    }
    if contains(NUMBERS, field) {
        return value.as_number().map(|n| Value::Number(n.clone()));
    }
    if contains(FLAGS, field) {
        return value.as_bool().map(Value::Bool);
    }
    if contains(SIZES, field) {
        return value.as_u64().map(|n| json!(rounded_bytes(n)));
    }
    if contains(TEXT_LENGTHS, field) {
        return value.as_str().map(text_length);
    }
    match field {
        "resource" | "route" => value.as_str().map(|s| json!(fixed_route(s))),
        "status" if value.is_number() => Some(value.clone()),
        "type" => value.as_str().map(|text| {
            EVENT_FIELDS
                .iter()
                .find(|(name, _)| *name == text)
                .map_or_else(|| text_length(text), |(name, _)| json!(name))
        }),
        "request_id" => value
            .as_number()
            .map(|number| Value::Number(number.clone()))
            .or_else(|| value.as_str().map(text_length)),
        "ipc_retry_statuses" => value
            .as_array()
            .map(|items| array_values(items, |v| v.as_str().map(fixed_word), dropped)),
        "requested_page_numbers" => value.as_array().map(|items| {
            array_values(
                items,
                |v| v.as_number().map(|n| Value::Number(n.clone())),
                dropped,
            )
        }),
        "candidate_image_ids" | "applied_image_ids" => value.as_array().map(|items| {
            array_values(
                items,
                |v| {
                    v.as_number()
                        .map(|number| Value::Number(number.clone()))
                        .or_else(|| v.as_str().map(text_length))
                },
                dropped,
            )
        }),
        "tailscale_user_header_names" => value.as_array().map(|items| {
            array_values(
                items,
                |v| {
                    let name = v.as_str()?;
                    [
                        "Tailscale-User-Login",
                        "Tailscale-User-Name",
                        "Tailscale-User-Profile-Pic",
                    ]
                    .into_iter()
                    .find(|allowed| allowed.eq_ignore_ascii_case(name))
                    .map(|name| json!(name))
                },
                dropped,
            )
        }),
        "payload" => Some(copy_object(value, "kind", "", dropped)),
        "remote_address" | "requested_page_identity" | "response_page_identity" => {
            Some(copy_object(value, "subresource", "", dropped))
        }
        "subresource" => Some(copy_object(
            value,
            "kind entry_name prefix page_number",
            "",
            dropped,
        )),
        _ if contains(WORD_FIELDS, field) => value.as_str().map(fixed_word),
        _ => None,
    }
}

fn array_values(
    items: &[Value],
    mut project: impl FnMut(&Value) -> Option<Value>,
    dropped: &mut u64,
) -> Value {
    Value::Array(
        items
            .iter()
            .filter_map(|item| {
                let value = project(item);
                if value.is_none() {
                    *dropped += 1;
                }
                value
            })
            .collect(),
    )
}

#[derive(Default)]
struct CorrelationIds {
    clients: Vec<String>,
    sessions: Vec<String>,
}

impl CorrelationIds {
    fn number(&mut self, field: &str, value: &str) -> Value {
        let (entries, label, valid) = if field == "client_id" {
            (
                &mut self.clients,
                "client",
                (8..=128).contains(&value.len())
                    && value
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
            )
        } else {
            (
                &mut self.sessions,
                "session",
                value.len() == 24
                    && value
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            )
        };
        if !valid {
            return text_length(value);
        }
        let index = match entries.iter().position(|entry| entry == value) {
            Some(index) => index,
            None if entries.len() < 256 => {
                let index = entries.len();
                entries.push(value.to_owned());
                index
            }
            None => return text_length(value),
        };
        json!(format!("<{label} n{}>", index + 1))
    }
}

fn correlation_ids() -> &'static std::sync::Mutex<CorrelationIds> {
    static IDS: std::sync::OnceLock<std::sync::Mutex<CorrelationIds>> = std::sync::OnceLock::new();
    IDS.get_or_init(Default::default)
}

fn event(value: &Value, dropped: &mut u64) -> Value {
    let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
    let category = value.get("category").and_then(Value::as_str).unwrap_or("");
    let allowed = match (kind, category) {
        ("error", "window_error" | "unhandled_rejection") => {
            "category error_name line column error_event_kind"
        }
        ("error", "boot_error") => "category stage error_name",
        ("error", "boot_fallback") => "category failed_file_count window_error_seen error_name",
        _ => EVENT_FIELDS
            .iter()
            .find(|(name, _)| *name == kind)
            .map_or("", |(_, fields)| *fields),
    };
    let mut output = copy_object(value, allowed, COMMON_EVENT_FIELDS, dropped);
    if let Ok(mut ids) = correlation_ids().lock() {
        for field in ["client_id", "remote_session_correlation"] {
            if let Some(text) = value.get(field).and_then(Value::as_str) {
                output[field] = ids.number(field, text);
            }
        }
    }
    if kind == "error"
        && matches!(
            category,
            "window_error" | "unhandled_rejection" | "boot_error" | "boot_fallback"
        )
    {
        if let Some(name) = output
            .as_object_mut()
            .and_then(|object| object.get_mut("error_name"))
            .filter(|name| name.is_string())
        {
            const BOOT_EXCEPTIONS: &[&str] = &[
                "Error",
                "EvalError",
                "RangeError",
                "ReferenceError",
                "SyntaxError",
                "TypeError",
                "URIError",
                "AggregateError",
            ];
            const DOM_EXCEPTIONS: &[&str] = &[
                "AbortError",
                "NotAllowedError",
                "NotSupportedError",
                "NetworkError",
                "InvalidStateError",
                "SecurityError",
                "QuotaExceededError",
            ];
            let dom = if matches!(category, "boot_error" | "boot_fallback") {
                &[][..]
            } else {
                DOM_EXCEPTIONS
            };
            *name = json!(
                BOOT_EXCEPTIONS
                    .iter()
                    .chain(dom)
                    .copied()
                    .find(|word| Some(*word) == name.as_str())
                    .unwrap_or("other")
            );
        }
    }
    output
}

fn telemetry(value: &Value, dropped: &mut u64) -> Value {
    let Some(object) = value.as_object() else {
        *dropped += 1;
        return Value::Null;
    };
    let mut result = Map::new();
    for (key, value) in object {
        match key.as_str() {
            "events" => {
                if let Some(events) = value.as_array() {
                    result.insert(
                        "events".into(),
                        Value::Array(events.iter().map(|item| event(item, dropped)).collect()),
                    );
                } else {
                    *dropped += 1;
                }
            }
            "connection" => {
                result.insert(
                    "connection".into(),
                    copy_object(value, "effective_type downlink_mbps", "", dropped),
                );
            }
            "client_timestamp_ms" | "event_count" => {
                if let Some(value) = field_value(key, value, dropped) {
                    result.insert(key.to_owned(), value);
                } else {
                    *dropped += 1;
                }
            }
            // Generated by the server when deserializing the top-level batch.
            "discarded_batch_fields" => {
                *dropped += value.as_u64().unwrap_or(0);
            }
            _ => *dropped += 1,
        }
    }
    Value::Object(result)
}

pub(super) fn sanitize_details(value: &Value) -> (Value, u64) {
    let mut dropped = 0;
    let mut result = Map::new();
    if let Some(object) = value.as_object() {
        for (key, value) in object {
            if key == "telemetry" {
                result.insert("telemetry".into(), telemetry(value, &mut dropped));
            } else if let Some((group, fields)) =
                SERVER_GROUPS.iter().find(|(group, _)| *group == key)
            {
                let common = if matches!(*group, "session" | "pin_auth" | "proxy" | "image") {
                    ""
                } else {
                    IPC_FIELDS
                };
                result.insert(
                    (*group).to_owned(),
                    copy_object(value, fields, common, &mut dropped),
                );
            } else {
                dropped += 1;
            }
        }
    } else {
        dropped += 1;
    }
    (Value::Object(result), dropped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn correlation_ids_are_separate_bounded_and_stable() {
        let mut ids = CorrelationIds::default();
        for i in 0..256 {
            let client = format!("client-{i:04}");
            let session = format!("{i:024x}");
            assert_eq!(
                ids.number("client_id", &client),
                format!("<client n{}>", i + 1)
            );
            assert_eq!(
                ids.number("remote_session_correlation", &session),
                format!("<session n{}>", i + 1)
            );
        }
        assert_eq!(ids.number("client_id", "client-0000"), "<client n1>");
        assert_eq!(
            ids.number("remote_session_correlation", "000000000000000000000000"),
            "<session n1>"
        );
        assert_eq!(ids.number("client_id", "client-9999"), "<text n11>");
        assert_eq!(
            ids.number("remote_session_correlation", "ffffffffffffffffffffffff"),
            "<text n24>"
        );
        assert_eq!(ids.number("client_id", "invalid!"), "<text n8>");
        assert_eq!(
            ids.number("remote_session_correlation", "FFFFFFFFFFFFFFFFFFFFFFFF"),
            "<text n24>"
        );
    }

    #[test]
    fn boot_errors_and_wrong_types_are_projected() {
        let (value, dropped) = sanitize_details(&json!({
            "telemetry": {"events": [
                {"type":"error","category":"boot_error","stage":"initial_render",
                 "error_name":"ReferenceError","message":"cafe","line":12},
                {"type":"error","category":"boot_fallback","failed_file_count":2,
                 "window_error_seen":true,"error_name":"AbortError","url":"2024.jpg"},
                {"type":"page_prefetch","status":"skip","fetch_ms":"cafe"},
                {"type":"command","command":"open","input_source":"touch",
                 "payload":{"kind":"image","name":"cafe"},"handled":true},
                {"type":"thumbnail_grid","rendered_count":10,"duration_ms":3.5},
                {"type":"folder_list","entry_count":4,"container_count":2,"first_paint_ms":5.0}
            ]}
        }));
        assert_eq!(dropped, 5);
        assert_eq!(
            value,
            json!({
                "telemetry": {"events": [
                    {"type":"error","category":"boot_error","stage":"initial_render","error_name":"ReferenceError"},
                    {"type":"error","category":"boot_fallback","failed_file_count":2,
                     "window_error_seen":true,"error_name":"other"},
                    {"type":"page_prefetch","status":"skip"},
                    {"type":"command","command":"open","input_source":"touch",
                     "payload":{"kind":"image"},"handled":true},
                    {"type":"thumbnail_grid","rendered_count":10,"duration_ms":3.5},
                    {"type":"folder_list","entry_count":4,"container_count":2,"first_paint_ms":5.0}
                ]}
            })
        );
    }
}
