export const CommandName = Object.freeze({
  NEXT_PAGE: "next_page",
  PREV_PAGE: "prev_page",
  FIRST_PAGE: "first_page",
  LAST_PAGE: "last_page",
  ZOOM_IN: "zoom_in",
  ZOOM_OUT: "zoom_out",
  ZOOM_RESET: "zoom_reset",
  FIT_CYCLE: "fit_cycle",
  FIT_PAGE: "fit_page",
  FIT_WIDTH: "fit_width",
  FIT_ORIGINAL: "fit_original",
  SPREAD_CYCLE: "spread_cycle",
  SPREAD_SINGLE: "spread_single",
  SPREAD_LTR: "spread_ltr",
  SPREAD_LTR_COVER: "spread_ltr_cover",
  SPREAD_RTL: "spread_rtl",
  SPREAD_RTL_COVER: "spread_rtl_cover",
  SPREAD_SPLIT_LTR: "spread_split_ltr",
  SPREAD_SPLIT_RTL: "spread_split_rtl",
  FINAL_COVER_FOLLOW_GLOBAL: "final_cover_follow_global",
  FINAL_COVER_ON: "final_cover_on",
  FINAL_COVER_OFF: "final_cover_off",
  SINGLETON_PLACEMENT_FOLLOW_GLOBAL: "singleton_placement_follow_global",
  SINGLETON_LAST_FOLLOW_GLOBAL: "singleton_last_follow_global",
  SINGLETON_LAST_PLACE: "singleton_last_place",
  SINGLETON_LAST_CENTER: "singleton_last_center",
  SINGLETON_PLACEMENT_PLACE: "singleton_placement_place",
  SINGLETON_PLACEMENT_CENTER: "singleton_placement_center",
  PAGE_AFTER_COVER_FOLLOW_GLOBAL: "page_after_cover_follow_global",
  PAGE_AFTER_COVER_ON: "page_after_cover_on",
  PAGE_AFTER_COVER_OFF: "page_after_cover_off",
  LAST_PAGE_ALONE_FOLLOW_GLOBAL: "last_page_alone_follow_global",
  LAST_PAGE_ALONE_ON: "last_page_alone_on",
  LAST_PAGE_ALONE_OFF: "last_page_alone_off",
  SET_TRANSFORM: "set_transform",
  PAN_BY: "pan_by",
  TOGGLE_MENU: "toggle_menu",
  TOGGLE_VIEWER_BARS: "toggle_viewer_bars",
  OPEN_GESTURE_HELP: "open_gesture_help",
  OPEN_LOCAL_SETTINGS: "open_local_settings",
  SET_RATING: "set_rating",
  TOGGLE_BOOKMARK: "toggle_bookmark",
  BACK: "back",
  FORWARD: "forward",
  PARENT_FOLDER: "parent_folder",
  OPEN_HOME: "open_home",
  OPEN: "open",
  OPEN_SELECTED: "open_selected",
  TOGGLE_FULLSCREEN: "toggle_fullscreen",
  RELOAD_APP: "reload_app",
  LOGOUT: "logout",
  GRID_LEFT: "grid_left",
  GRID_RIGHT: "grid_right",
  GRID_UP: "grid_up",
  GRID_DOWN: "grid_down",
  GRID_FIRST: "grid_first",
  GRID_LAST: "grid_last",
  GRID_PAGE_PREV: "grid_page_prev",
  GRID_PAGE_NEXT: "grid_page_next",
  GRID_SELECT: "grid_select",
  MEDIA_TOGGLE_PLAY: "media_toggle_play",
  MEDIA_SEEK_ABSOLUTE: "media_seek_absolute",
  MEDIA_SEEK_RELATIVE: "media_seek_relative",
  MEDIA_VOLUME: "media_volume",
  MEDIA_QUALITY: "media_quality",
  MEDIA_AUDIO_TRACK: "media_audio_track",
});

export const FitMode = Object.freeze({
  PAGE: "page",
  WIDTH: "width",
  ORIGINAL: "original",
});

export const SpreadMode = Object.freeze({
  SINGLE: "single",
  LTR: "ltr",
  LTR_COVER: "ltr_cover",
  RTL: "rtl",
  RTL_COVER: "rtl_cover",
  SPLIT_LTR: "split_ltr",
  SPLIT_RTL: "split_rtl",
});

/// 分割したページの、どちら側を見せているか。
///
/// **元ページのアドレスは変えない。**取得も履歴もキャッシュも元ページのままで、左右は
/// 表示だけの区別 (本体・protocol と同じ約束)。したがって同じアドレスを持つ表示単位が
/// 2 つ並ぶ場面があり、アドレスだけでは位置が決まらない。
export const PageSlice = Object.freeze({
  FULL: "full",
  LEFT: "left",
  RIGHT: "right",
});

export const ReadingDirection = Object.freeze({
  LTR: "ltr",
  RTL: "rtl",
});

/// ブラウザが double-tap zoom と見なす窓。アプリのジェスチャ判定とは別物で、こちらは
/// ブラウザの挙動で決まる (実機で 320ms では足りなかった)。アプリ自身は double-tap に
/// 操作を割り当てず、この定数は browser zoom の document-level 抑止だけが使う。
/// 表示倍率の範囲。下限を 1 にしていたため、原寸のように内容が画面より大きい状態から
/// 全体を見ようとしても縮小できなかった。縮小は制限しない方針だが、0 まで許すと内容が
/// 消えて戻す手掛かりも無くなるので、見失わない下限だけ置く。
export const VIEWER_MIN_SCALE = 0.1;
export const VIEWER_MAX_SCALE = 6;

export const BROWSER_DOUBLE_TAP_ZOOM_MAX_DELAY_MS = 520;
export const BROWSER_DOUBLE_TAP_ZOOM_MAX_DISTANCE_PX = 180;

/// ブラウザが double-tap zoom を出すかだけを見る述語。アプリのジェスチャ判定とは規則が違う。
///
/// 実機の記録で分かったこと:
/// - 148px 離れた 2 打でも拡大した。ジェスチャ用の 36px では届かない。
/// - 抑止した対の直後のタップが、その前のタップと組になって拡大した。ブラウザはこちらの
///   「対を成立させたら消費する」規則を知らないので、抑止側は対を消費せず、常に直前の
///   タップと比べる。
export function browserDoubleTapZoomDecision(
  previousTap,
  { x, y, atMs },
  {
    maxDelayMs = BROWSER_DOUBLE_TAP_ZOOM_MAX_DELAY_MS,
    maxDistancePx = BROWSER_DOUBLE_TAP_ZOOM_MAX_DISTANCE_PX,
  } = {}
) {
  const current = {
    x: Number(x) || 0,
    y: Number(y) || 0,
    atMs: Number(atMs) || 0,
  };
  if (!previousTap) {
    return { zooms: false, elapsedMs: null, distancePx: null, next: current };
  }
  const elapsedMs = current.atMs - (Number(previousTap.atMs) || 0);
  const distancePx = Math.hypot(
    current.x - (Number(previousTap.x) || 0),
    current.y - (Number(previousTap.y) || 0)
  );
  return {
    zooms:
      elapsedMs >= 0 && elapsedMs <= maxDelayMs && distancePx <= maxDistancePx,
    elapsedMs,
    distancePx,
    next: current,
  };
}
export function remoteSessionAcquireDecision(status, trigger) {
  if (status === "active") return "use_current";
  if (trigger === "explicit_reconnect") return "acquire";
  if (
    (status === "inactive" || status === "not_acquired") &&
    (trigger === "initial" || trigger === "user_operation")
  ) {
    return "acquire";
  }
  if (status === "expired" && trigger === "user_operation") {
    return "acquire";
  }
  return "blocked";
}

// A 409/local_in_use response from the acquire endpoint means that the previous
// owner is still draining. Keep the same user acquisition intent alive until
// that drain completes; there is no safe wall-clock deadline for releasing a
// streaming worker. Back off after the fast path so a long drain does not poll
// the core four times per second indefinitely.
export function remoteSessionAcquireRetryDelay(httpStatus, sessionStatus, attempt = 0) {
  if (Number(httpStatus) !== 409 || sessionStatus !== "local_in_use") return null;
  const retry = Math.max(0, Math.trunc(Number(attempt) || 0));
  if (retry < 8) return 250;
  if (retry < 16) return 500;
  return 1000;
}

export function remoteSessionControlTransition(current, status, message = "") {
  const previous = current ?? {
    status: "inactive",
    message: "",
    phase: "inactive",
    blocksInteraction: false,
    disconnectReason: null,
  };
  const nextStatus = String(status || "unavailable");
  const nextMessage = String(message || "");

  if (nextStatus === "active" || nextStatus === "inactive") {
    return {
      status: nextStatus,
      message: nextMessage,
      phase: nextStatus,
      blocksInteraction: false,
      disconnectReason: null,
    };
  }

  if (nextStatus === "local_in_use" || nextStatus === "other_device") {
    return {
      status: nextStatus,
      message: nextMessage,
      phase: "disconnected",
      blocksInteraction: true,
      disconnectReason: nextStatus,
    };
  }

  // Once the server has explicitly revoked ownership, only a successful acquire
  // may expose the application again. In particular, a reconnect attempt and a
  // transient failure during that attempt must keep the existing modal boundary.
  if (previous.blocksInteraction) {
    return {
      status: nextStatus,
      message: nextMessage,
      phase: nextStatus === "acquiring" ? "reconnecting" : "disconnected",
      blocksInteraction: true,
      disconnectReason: previous.disconnectReason,
    };
  }

  return {
    status: nextStatus,
    message: nextMessage,
    phase: "recoverable",
    blocksInteraction: false,
    disconnectReason: null,
  };
}

const REMOTE_SESSION_TELEMETRY_OBSERVERS = new Set([
  "acquire",
  "ping",
  "video_poll",
  "video_request",
  "page_request",
  "api_request",
  "auth",
  "client",
]);

const REMOTE_SESSION_OBSERVED_STATUSES = new Set([
  "request_started",
  "active",
  "local_in_use",
  "superseded",
  "expired",
  "not_acquired",
  "unavailable",
  "session_id_mismatch",
  "network_error",
  "pin_required",
  "inactive",
  "unknown",
]);

/// Build the privacy-bounded record for an actual control-state change. Server messages,
/// resource URLs, client/session IDs and request bodies are deliberately excluded.
export function remoteSessionTransitionTelemetry(previous, next, observation = {}) {
  if (!previous || !next) return null;
  const changed =
    previous.status !== next.status ||
    previous.phase !== next.phase ||
    previous.blocksInteraction !== next.blocksInteraction ||
    previous.disconnectReason !== next.disconnectReason;
  if (!changed) return null;

  const requestedObserver = String(observation.observer ?? "client");
  const observer = REMOTE_SESSION_TELEMETRY_OBSERVERS.has(requestedObserver)
    ? requestedObserver
    : "client";
  const requestedObservedStatus = String(observation.observedStatus ?? "unknown");
  const observedStatus = REMOTE_SESSION_OBSERVED_STATUSES.has(requestedObservedStatus)
    ? requestedObservedStatus
    : "unknown";
  const numericHttpStatus = Number(observation.httpStatus);
  const httpStatus = Number.isInteger(numericHttpStatus) &&
      numericHttpStatus >= 100 && numericHttpStatus <= 599
    ? numericHttpStatus
    : null;

  return {
    type: "remote_session",
    action: "control_transition",
    observer,
    observed_status: observedStatus,
    http_status: httpStatus,
    from_status: previous.status,
    from_phase: previous.phase,
    from_blocks_interaction: previous.blocksInteraction,
    to_status: next.status,
    to_phase: next.phase,
    to_blocks_interaction: next.blocksInteraction,
    disconnect_reason: next.disconnectReason,
  };
}

/// Only events whose diagnostic value is lost when the current JS turn fails bypass the
/// five-second batch. Expected HTTP/image failures remain batched.
export function telemetryDeliveryMode(event) {
  if (
    event?.type === "app_version" &&
    event?.action === "session_acquire" &&
    event?.update_outcome === "automatic_reload"
  ) {
    return "immediate";
  }
  if (
    event?.type === "remote_session" &&
    event?.action === "control_transition"
  ) {
    return "immediate";
  }
  if (
    event?.type === "error" &&
    (
      event?.category === "window_error" ||
      event?.category === "unhandled_rejection" ||
      event?.category === "video_stream_hls_fatal" ||
      event?.category === "video_stream_media_element_error" ||
      event?.category === "video_stream_playback_stalled"
    )
  ) {
    return "immediate";
  }
  if (
    event?.type === "video_health" &&
    [
      "waiting_threshold",
      "stall_terminal",
      "hls_fatal",
      "media_error",
      "play_rejected",
    ].includes(
      event?.trigger
    )
  ) {
    return "immediate";
  }
  return "batch";
}

export function normalizeVisualViewportScale(value) {
  const scale = Number(value);
  if (!Number.isFinite(scale) || scale <= 0) return null;
  return Math.round(scale * 1000) / 1000;
}

export function viewerTransformTelemetry(viewerScale, visualViewportScale) {
  return {
    viewer_scale: normalizeVisualViewportScale(viewerScale),
    visual_viewport_scale: normalizeVisualViewportScale(visualViewportScale),
  };
}

function normalizeViewerLayoutDimension(value) {
  const dimension = Number(value);
  if (!Number.isFinite(dimension) || dimension < 0) return null;
  return Math.round(dimension * 10) / 10;
}

export function viewerLayoutTelemetry({
  stageWidth,
  stageHeight,
  viewportWidth,
  viewportHeight,
  visualViewportWidth,
  visualViewportHeight,
  panelOpen = false,
  barsVisible = true,
} = {}) {
  return {
    stage_css_width: normalizeViewerLayoutDimension(stageWidth),
    stage_css_height: normalizeViewerLayoutDimension(stageHeight),
    window_inner_width: normalizeViewerLayoutDimension(viewportWidth),
    window_inner_height: normalizeViewerLayoutDimension(viewportHeight),
    visual_viewport_width: normalizeViewerLayoutDimension(visualViewportWidth),
    visual_viewport_height: normalizeViewerLayoutDimension(visualViewportHeight),
    panel_open: Boolean(panelOpen),
    bars_visible: Boolean(barsVisible),
  };
}

/// visualViewport fires resize repeatedly while browser zoom animates. Keep the last
/// reported value as the comparison baseline so sub-threshold steps accumulate, and
/// only create telemetry once the scale has materially changed.
export function visualViewportScaleTransition(
  previousScale,
  currentScale,
  { minimumDelta = 0.01 } = {}
) {
  const previous = normalizeVisualViewportScale(previousScale);
  const current = normalizeVisualViewportScale(currentScale);
  if (current === null) return { nextScale: previous, event: null };
  if (previous === null) return { nextScale: current, event: null };
  const threshold = Math.max(0.001, Number(minimumDelta) || 0.01);
  if (Math.abs(current - previous) < threshold) {
    return { nextScale: previous, event: null };
  }
  return {
    nextScale: current,
    event: {
      type: "visual_viewport",
      action: "scale_changed",
      previous_scale: previous,
      visual_viewport_scale: current,
    },
  };
}

/// iOS / iPadOS は `overflow: hidden` の文書でも visual viewport 自体を動かすことがある。
/// レイアウトは動かないので `position: fixed` の UI がその分持ち上がり、下に body の背景が
/// 出る。回転すると直るのは viewport が組み直されるため。
///
/// **拡大中は戻さない。** 利用者がブラウザのピンチで拡大しているとき、ずれは本人の
/// パン操作そのもので、引き戻すと操作と喧嘩する。戻すのは等倍のときだけ。
export function visualViewportOffsetRecovery({
  offsetTop,
  offsetLeft,
  scrollX,
  scrollY,
  scale,
  minimumPx = 1,
} = {}) {
  const finite = (value) => (Number.isFinite(Number(value)) ? Number(value) : 0);
  const top = finite(offsetTop);
  const left = finite(offsetLeft);
  const x = finite(scrollX);
  const y = finite(scrollY);
  const zoom = normalizeVisualViewportScale(scale);
  if (zoom !== null && zoom > 1.01) return null;
  const threshold = Math.max(1, Number(minimumPx) || 1);
  const drift = Math.max(Math.abs(top), Math.abs(left), Math.abs(x), Math.abs(y));
  if (drift < threshold) return null;
  return {
    type: "visual_viewport",
    action: "offset_recovered",
    offset_top: Math.round(top),
    offset_left: Math.round(left),
    scroll_x: Math.round(x),
    scroll_y: Math.round(y),
    visual_viewport_scale: zoom,
  };
}

function normalizedRemoteSubresource(value) {
  if (!value || typeof value !== "object") return null;
  if (value.kind === "file") return { kind: "file" };
  if (
    value.kind === "pdf_page" &&
    Number.isInteger(value.page_number) &&
    value.page_number >= 0 &&
    value.page_number <= 0xffffffff
  ) {
    return { kind: "pdf_page", page_number: value.page_number };
  }
  if (
    value.kind === "zip_entry" &&
    typeof value.entry_name === "string" &&
    value.entry_name.length <= 4096
  ) {
    return { kind: "zip_entry", entry_name: value.entry_name };
  }
  if (
    value.kind === "zip_directory" &&
    typeof value.prefix === "string" &&
    value.prefix.length <= 4096
  ) {
    return { kind: "zip_directory", prefix: value.prefix };
  }
  return null;
}

export function normalizeRemotePageIdentity(value) {
  if (!value || typeof value !== "object") return null;
  if (
    typeof value.path !== "string" ||
    value.path.length === 0 ||
    value.path.length > 32768 ||
    value.path.includes("\0") ||
    !isAbsoluteRemotePath(value.path)
  ) {
    return null;
  }
  const subresource = normalizedRemoteSubresource(value.subresource);
  if (!subresource) return null;
  return {
    path: value.path,
    subresource,
  };
}

function isAbsoluteRemotePath(path) {
  return path.startsWith("/") || /^[A-Za-z]:[\\/]/.test(path) || path.startsWith("\\\\");
}

export function remoteAddressIdentity(address) {
  const normalized = normalizeRemotePageIdentity(address);
  if (!normalized) return "";
  const target = normalized.subresource;
  const inner = target.kind === "zip_entry"
    ? target.entry_name
    : target.kind === "zip_directory"
      ? target.prefix
      : target.kind === "pdf_page"
        ? String(target.page_number)
        : "";
  return [
    normalized.path,
    target.kind,
    inner,
  ].join("\n");
}

function indexAddressPathsForHttp(value, paths) {
  if (Array.isArray(value)) {
    return value.map((item) => indexAddressPathsForHttp(item, paths));
  }
  if (!value || typeof value !== "object") return value;
  const addressed = Object.prototype.hasOwnProperty.call(value, "path");
  if (addressed) {
    if (
      typeof value.path !== "string" ||
      !value.subresource ||
      typeof value.subresource !== "object" ||
      Object.prototype.hasOwnProperty.call(value, "path_query_index")
    ) {
      throw new TypeError("invalid HTTP remote address");
    }
  }
  const result = {};
  for (const [key, item] of Object.entries(value)) {
    if (key === "path") continue;
    result[key] = indexAddressPathsForHttp(item, paths);
  }
  if (addressed) {
    result.path_query_index = paths.length;
    paths.push(value.path);
  }
  return result;
}

/// Filesystem paths stay only in the query, which the request logger removes in full.
/// JSON bodies retain an index for rebuilding each nested RemoteAddress on the server.
export function addressedPostRequest(endpoint, payload) {
  if (typeof endpoint !== "string" || !endpoint.startsWith("/") || endpoint.includes("?")) {
    throw new TypeError("invalid addressed endpoint");
  }
  const paths = [];
  const body = indexAddressPathsForHttp(payload, paths);
  const query = paths
    .map((path) => `path=${encodeURIComponent(path)}`)
    .join("&");
  return {
    url: query ? `${endpoint}?${query}` : endpoint,
    body,
  };
}

/// The header is percent-encoded JSON so Unicode paths stay inside the ASCII header range.
/// Missing or malformed attestation is fail-closed in the same way as a valid mismatch.
export function pageResponseIdentityAttestation(requestedAddress, headerValue) {
  const requestedIdentity = normalizeRemotePageIdentity(requestedAddress);
  let responseIdentity = null;
  if (typeof headerValue === "string" && headerValue.length <= 24 * 1024) {
    try {
      responseIdentity = normalizeRemotePageIdentity(
        JSON.parse(decodeURIComponent(headerValue))
      );
    } catch {}
  }
  return {
    matches: Boolean(
      requestedIdentity &&
      responseIdentity &&
      remoteAddressIdentity(requestedIdentity) === remoteAddressIdentity(responseIdentity)
    ),
    requestedIdentity,
    responseIdentity,
  };
}

const NORMAL_TELEMETRY_OMIT_KEYS = new Set([
  "address",
  "client_id",
  "device_id",
  "diagnostic_message",
  "entry_name",
  "filename",
  "load_error_message",
  "message",
  "name",
  "path",
  "remote_address",
  "remote_client_id",
  "remote_session_correlation",
  "remote_session_id",
  "resource",
  "server_message",
  "session",
  "session_correlation",
  "session_id",
  "stack",
  "stream_session",
  "url",
]);

function redactFilesystemPaths(value) {
  return value
    .replace(/[A-Za-z]:[\\/][^\r\n"'<>]*/g, "[redacted-path]")
    .replace(/\\\\[^\\\s]+\\[^\r\n"'<>]*/g, "[redacted-path]")
    .replace(
      /(^|[\s(])\/(?!api(?:\/|$)|stream(?:\/|$))[^\r\n"'<>]*/g,
      (_, prefix) => `${prefix}[redacted-path]`
    );
}

function redactTelemetryValue(value, secrets) {
  if (typeof value === "string") {
    let redacted = value;
    for (const secret of secrets) {
      if (secret) redacted = redacted.replaceAll(secret, "[redacted-secret]");
    }
    return redactFilesystemPaths(redacted);
  }
  if (Array.isArray(value)) return value.map((item) => redactTelemetryValue(item, secrets));
  if (!value || typeof value !== "object") return value;
  return Object.fromEntries(
    Object.entries(value).map(([key, item]) => [key, redactTelemetryValue(item, secrets)])
  );
}

function telemetryWithoutPathFields(value) {
  if (Array.isArray(value)) return value.map(telemetryWithoutPathFields);
  if (!value || typeof value !== "object") return value;
  return Object.fromEntries(
    Object.entries(value)
      .filter(([key]) => key !== "path")
      .map(([key, item]) => [key, telemetryWithoutPathFields(item)])
  );
}

function normalTelemetryValue(value) {
  if (Array.isArray(value)) return value.map(normalTelemetryValue);
  if (!value || typeof value !== "object") return value;
  return Object.fromEntries(
    Object.entries(value)
      .filter(([key]) => !NORMAL_TELEMETRY_OMIT_KEYS.has(key))
      .map(([key, item]) => [key, normalTelemetryValue(item)])
  );
}

/// Apply the collection tier before an event enters either the immediate or batched queue.
/// The server logger still performs its permanent-secret redaction as the final disk boundary.
export function telemetryEventForTier(event, {
  detailed = false,
  clientId = "",
  sessionCorrelation = "",
  sensitiveValues = [],
} = {}) {
  const secrets = Array.from(sensitiveValues, (value) => String(value ?? ""))
    .filter(Boolean);
  const source = telemetryWithoutPathFields(redactTelemetryValue(event ?? {}, secrets));
  if (!detailed) {
    const normalized = normalTelemetryValue(source);
    return {
      ...normalized,
      telemetry_tier: "normal",
    };
  }
  const result = {
    ...source,
    telemetry_tier: "debug",
  };
  const normalizedClientId = String(clientId ?? "");
  if (/^[A-Za-z0-9_-]{8,128}$/.test(normalizedClientId)) {
    result.client_id = normalizedClientId;
  }
  const normalizedCorrelation = String(sessionCorrelation ?? "");
  if (/^[a-f0-9]{24}$/.test(normalizedCorrelation)) {
    result.remote_session_correlation = normalizedCorrelation;
  }
  return result;
}

export async function telemetrySessionCorrelation(sessionId, subtle = globalThis.crypto?.subtle) {
  const value = String(sessionId ?? "");
  if (!value || !subtle?.digest || typeof TextEncoder !== "function") return "";
  try {
    const digest = await subtle.digest("SHA-256", new TextEncoder().encode(value));
    return Array.from(new Uint8Array(digest).slice(0, 12), (byte) =>
      byte.toString(16).padStart(2, "0")
    ).join("");
  } catch {
    return "";
  }
}

export function remoteSessionFailureStatus({
  sessionStatus,
  httpStatus,
  errorCode,
} = {}) {
  if (sessionStatus === "superseded") return "other_device";
  if (sessionStatus === "local_in_use") return "local_in_use";
  if (sessionStatus === "expired") return "expired";
  if (sessionStatus === "not_acquired") return "not_acquired";
  if (errorCode !== "session_required") return null;
  if (Number(httpStatus) === 409) return "local_in_use";
  if (Number(httpStatus) === 428) return "expired";
  return null;
}

export function remoteStateGenerationTransition(current, observed) {
  const previous = String(current ?? "");
  const generation = String(observed ?? "");
  if (!generation) {
    return { generation: previous, changed: false, initialized: Boolean(previous) };
  }
  const previousSeparator = previous.lastIndexOf("-");
  const generationSeparator = generation.lastIndexOf("-");
  if (
    previousSeparator > 0 &&
    generationSeparator > 0 &&
    previous.slice(0, previousSeparator) === generation.slice(0, generationSeparator)
  ) {
    const previousCounter = Number(previous.slice(previousSeparator + 1));
    const generationCounter = Number(generation.slice(generationSeparator + 1));
    if (
      Number.isSafeInteger(previousCounter) &&
      Number.isSafeInteger(generationCounter) &&
      generationCounter < previousCounter
    ) {
      return { generation: previous, changed: false, initialized: true };
    }
  }
  return {
    generation,
    changed: Boolean(previous) && previous !== generation,
    initialized: true,
  };
}

export function pageResponseGenerationAttestation(requestedGeneration, responseGeneration) {
  const requested = String(requestedGeneration ?? "");
  const observed = String(responseGeneration ?? "");
  return {
    requested,
    observed,
    matches: Boolean(requested) && requested === observed,
  };
}

export function viewerPageGroupGenerationSnapshot(generation, pageCount) {
  const value = String(generation ?? "");
  const count = Math.max(0, Math.floor(Number(pageCount) || 0));
  return {
    generation: value,
    pages: Array.from({ length: count }, () => value),
  };
}

/// Foreground page rendering owns one server request group at a time. A newer
/// intent invalidates the displayed result of the active group and replaces the
/// single pending slot; it does not abort IPC which has already reached core.
export function latestPageLoadRequestPlan(
  { active = null, pending = null } = {},
  incoming
) {
  if (active === null) {
    return {
      start: incoming,
      pending: null,
      supersedeActive: false,
      supersededPending: null,
    };
  }
  return {
    start: null,
    pending: incoming,
    supersedeActive: true,
    supersededPending: pending,
  };
}

export function pageLoadQueueBusyTransition(previousBusy, currentBusy) {
  const previous = Boolean(previousBusy);
  const current = Boolean(currentBusy);
  return {
    busy: current,
    action: previous === current ? "unchanged" : current ? "start" : "stop",
  };
}

export const ViewerGesture = Object.freeze({
  TAP: "tap",
  SWIPE_LEFT: "swipe_left",
  SWIPE_RIGHT: "swipe_right",
  SWIPE_UP: "swipe_up",
  SWIPE_DOWN: "swipe_down",
  PAN: "pan",
});

export const ViewerDragOwner = Object.freeze({
  NONE: "none",
  TRANSFORM: "transform",
  STAGE: "stage",
});

export const ViewerPanelOrientation = Object.freeze({
  PORTRAIT: "portrait",
  LANDSCAPE: "landscape",
});

export const ViewerPanelAction = Object.freeze({
  OPEN: "open",
  CLOSE: "close",
});

export const VIEWER_PANEL_ANIMATION_MS = 180;

export const VIDEO_QUALITY_PRESETS = Object.freeze([
  Object.freeze({ id: "minimum", label: "最小", traffic: "約 210 MB / 時" }),
  Object.freeze({ id: "low", label: "低", traffic: "約 400 MB / 時" }),
  Object.freeze({ id: "standard", label: "標準", traffic: "約 730 MB / 時" }),
  Object.freeze({ id: "high", label: "高", traffic: "約 1.4 GB / 時" }),
]);

/// Each step is how far the reader can magnify before the page turns soft,
/// bought with the seconds the PC spends drawing it and the bytes the link has
/// to carry. A tablet shows a page about 1600 pixels tall, so 4096 stays sharp
/// at roughly 2.5x and 8192 at 5x.
///
/// Measured on 46-megapixel pages, a step costs about 1.5 to 1.9 times the one
/// below it -- 0.20, 0.64, 1.2, 1.9, 3.5, 5.4 MiB on the wire. The ladder is
/// nearly geometric on purpose: moving one step should change what the reader
/// feels by a similar amount wherever they are standing. Four steps used to sit
/// three times apart, which left no way to trade a little sharpness for a
/// thinner link.
///
/// 8192 is named for the extreme it is rather than topping a plain scale,
/// because it costs the PC two seconds a page against 4096's 0.6.
export const IMAGE_QUALITY_PRESETS = Object.freeze([
  Object.freeze({
    id: "maximum",
    label: "最高画質",
    maxLongSide: 8192,
    note: "拡大を多用する場合向け。ページ送りが遅くなります",
  }),
  Object.freeze({ id: "high", label: "高画質", maxLongSide: 6144 }),
  Object.freeze({ id: "standard", label: "標準", maxLongSide: 4096 }),
  Object.freeze({ id: "lighter", label: "やや軽量", maxLongSide: 3072 }),
  Object.freeze({ id: "light", label: "軽量", maxLongSide: 2048 }),
  Object.freeze({ id: "minimum", label: "最軽量", maxLongSide: 1024 }),
]);

export function imageQualityPreset(quality) {
  return IMAGE_QUALITY_PRESETS.find((preset) => preset.id === quality) ??
    IMAGE_QUALITY_PRESETS.find((preset) => preset.id === "standard");
}

export function command(name, payload = {}) {
  return { name, payload };
}

export function commandFromKey(input, context) {
  if (input.editable) return null;
  const key = String(input.key ?? "");
  const ctrlOrMeta = Boolean(input.ctrlKey || input.metaKey);
  const plain = !ctrlOrMeta && !input.altKey;

  if (plain && key === "?" && !input.repeat) {
    return command(CommandName.TOGGLE_MENU);
  }
  if (plain && key === "F11" && !input.repeat) {
    return command(CommandName.TOGGLE_FULLSCREEN);
  }
  if (plain && key === "Escape" && input.menuOpen && !input.repeat) {
    return command(CommandName.TOGGLE_MENU);
  }

  if (context === "viewer") {
    if (plain && key === "ArrowRight") {
      return command(input.rtl ? CommandName.PREV_PAGE : CommandName.NEXT_PAGE);
    }
    if (plain && key === "ArrowLeft") {
      return command(input.rtl ? CommandName.NEXT_PAGE : CommandName.PREV_PAGE);
    }
    if (plain && ["ArrowDown", "PageDown"].includes(key)) {
      return command(CommandName.NEXT_PAGE);
    }
    if (plain && ["ArrowUp", "PageUp"].includes(key)) {
      return command(CommandName.PREV_PAGE);
    }
    if (plain && key === "Home") return command(CommandName.FIRST_PAGE);
    if (plain && key === "End") return command(CommandName.LAST_PAGE);
    if (plain && ["Backspace", "Enter", "Escape"].includes(key) && !input.repeat) {
      return command(CommandName.BACK);
    }
    if (plain && ["+", "="].includes(key)) return command(CommandName.ZOOM_IN);
    if (plain && key === "-") return command(CommandName.ZOOM_OUT);
    if (plain && key === "0") return command(CommandName.FIT_CYCLE);
    if (plain && key === "1") return command(CommandName.SPREAD_SINGLE);
    if (plain && key === "2") return command(CommandName.SPREAD_LTR);
    if (plain && key === "3") return command(CommandName.SPREAD_LTR_COVER);
    if (plain && key === "4") return command(CommandName.SPREAD_RTL);
    if (plain && key === "5") return command(CommandName.SPREAD_RTL_COVER);
    // 6 / 7 は本体の保存値 (SpreadMode::to_int) と同じ並び。
    if (plain && key === "6") return command(CommandName.SPREAD_SPLIT_LTR);
    if (plain && key === "7") return command(CommandName.SPREAD_SPLIT_RTL);
    return null;
  }

  if (context === "media") {
    if (plain && key === " " && !input.repeat) {
      return command(CommandName.MEDIA_TOGGLE_PLAY);
    }
    if (plain && key === "ArrowLeft") {
      return command(CommandName.MEDIA_SEEK_RELATIVE, { seconds: -10 });
    }
    if (plain && key === "ArrowRight") {
      return command(CommandName.MEDIA_SEEK_RELATIVE, { seconds: 10 });
    }
    if (plain && key === "ArrowDown") return command(CommandName.NEXT_PAGE);
    if (plain && key === "ArrowUp") return command(CommandName.PREV_PAGE);
    if (plain && ["Backspace", "Enter", "Escape"].includes(key) && !input.repeat) {
      return command(CommandName.BACK);
    }
    return null;
  }

  if (context === "grid") {
    if (plain && key === "Backspace" && !input.repeat) {
      return command(CommandName.PARENT_FOLDER);
    }
    if (input.altKey && !ctrlOrMeta && key === "ArrowUp" && !input.repeat) {
      return command(CommandName.PARENT_FOLDER);
    }
    if (input.altKey && !ctrlOrMeta && key === "ArrowLeft" && !input.repeat) {
      return command(CommandName.BACK);
    }
    if (input.altKey && !ctrlOrMeta && key === "ArrowRight" && !input.repeat) {
      return command(CommandName.FORWARD);
    }
    if (plain && key === "Escape" && !input.repeat) return command(CommandName.BACK);
    if (plain && key === "ArrowLeft") return command(CommandName.GRID_LEFT);
    if (plain && key === "ArrowRight") return command(CommandName.GRID_RIGHT);
    if (plain && key === "ArrowUp") return command(CommandName.GRID_UP);
    if (plain && key === "ArrowDown") return command(CommandName.GRID_DOWN);
    if (plain && key === "Home") return command(CommandName.GRID_FIRST);
    if (plain && key === "End") return command(CommandName.GRID_LAST);
    if (plain && key === "PageUp") return command(CommandName.GRID_PAGE_PREV);
    if (plain && key === "PageDown") return command(CommandName.GRID_PAGE_NEXT);
    if (plain && key === "Enter" && !input.repeat) {
      return command(CommandName.OPEN_SELECTED);
    }
  }
  return null;
}

export function nextFitMode(mode) {
  if (mode === FitMode.PAGE) return FitMode.WIDTH;
  if (mode === FitMode.WIDTH) return FitMode.ORIGINAL;
  return FitMode.PAGE;
}

export function viewerTapZone(clientX, width) {
  const ratio = Math.max(0, Math.min(1, Number(clientX) / Math.max(1, Number(width) || 1)));
  if (ratio < 0.34) return "left";
  if (ratio > 0.66) return "right";
  return "center";
}

export function nextSpreadMode(mode) {
  const cycle = [
    SpreadMode.SINGLE,
    SpreadMode.LTR,
    SpreadMode.LTR_COVER,
    SpreadMode.RTL,
    SpreadMode.RTL_COVER,
  ];
  const index = cycle.indexOf(mode);
  return cycle[(index < 0 ? 0 : index + 1) % cycle.length];
}

export function isRtlSpread(mode) {
  return mode === SpreadMode.RTL || mode === SpreadMode.RTL_COVER;
}

/// 横長 1 ページを左右へ分けて読むモードか。**見開きとは排他**なので `isRtlSpread`
/// には含めない (見開きのペア並び順とは別の概念)。
export function isSplitSpread(mode) {
  return mode === SpreadMode.SPLIT_LTR || mode === SpreadMode.SPLIT_RTL;
}

export function isHalfSlice(slice) {
  return slice === PageSlice.LEFT || slice === PageSlice.RIGHT;
}

/// 切り抜きは DOM を組み替えず CSS で行う。box の縦横比が元画像のちょうど半分なので
/// `cover` は拡大せずぴったり収まり、`object-position` が左右どちらを見せるかを決める。
/// 分割していないときは null を返し、既定の描画に戻す。
export function pageSliceObjectPosition(slice) {
  if (slice === PageSlice.LEFT) return "left center";
  if (slice === PageSlice.RIGHT) return "right center";
  return null;
}

export function isRtlReadingDirection(direction) {
  return direction === ReadingDirection.RTL;
}

// Counterpart of App::input_advances_right_to_left. The configured mode owns
// its direction; Single uses the viewer's reading direction. A portrait-only
// effective Single must not override the configured mode's direction.
export function inputAdvancesRightToLeft(configuredSpreadMode, readingDirection) {
  return isRtlReadingDirection(readingDirectionForSpreadMode(configuredSpreadMode, readingDirection));
}

export function viewerPageButtonState(side, rtl = false) {
  const advances = side === "left" ? rtl : !rtl;
  return {
    commandName: advances ? CommandName.NEXT_PAGE : CommandName.PREV_PAGE,
    label: advances ? "次の画像" : "前の画像",
  };
}

// Counterpart of SpreadMode::with_reading_direction: keep the viewing class
// and cover choice while resolving its horizontal direction before publication.
export function spreadModeWithReadingDirection(mode, direction) {
  const pairs = [
    [SpreadMode.LTR, SpreadMode.RTL],
    [SpreadMode.LTR_COVER, SpreadMode.RTL_COVER],
    [SpreadMode.SPLIT_LTR, SpreadMode.SPLIT_RTL],
  ];
  for (const pair of pairs) {
    if (pair.includes(mode)) return pair[direction === ReadingDirection.RTL ? 1 : 0];
  }
  return mode;
}

export function readingDirectionForSpreadMode(mode, currentDirection) {
  if (
    mode === SpreadMode.RTL ||
    mode === SpreadMode.RTL_COVER ||
    mode === SpreadMode.SPLIT_RTL
  ) {
    return ReadingDirection.RTL;
  }
  if (
    mode === SpreadMode.LTR ||
    mode === SpreadMode.LTR_COVER ||
    mode === SpreadMode.SPLIT_LTR
  ) {
    return ReadingDirection.LTR;
  }
  return currentDirection === ReadingDirection.RTL
    ? ReadingDirection.RTL
    : ReadingDirection.LTR;
}

/// 正方形は横持ち側に倒し、縦が横を 1px でも上回ると表示限定 Single にする。
export function isPortraitViewport(width, height) {
  return Math.max(0, Number(height) || 0) > Math.max(0, Number(width) || 0);
}

/// 静止画パネルと、パネルを除いた画像 viewport の寸法を同じ判定から導く。
/// 縦持ちは下 50%、横持ち（正方形を含む）は左 40% をパネルが使う。
export function viewerPanelLayout({ viewportWidth, viewportHeight, open = true } = {}) {
  const width = Math.max(0, Number(viewportWidth) || 0);
  const height = Math.max(0, Number(viewportHeight) || 0);
  const orientation = isPortraitViewport(width, height)
    ? ViewerPanelOrientation.PORTRAIT
    : ViewerPanelOrientation.LANDSCAPE;
  if (!open) {
    return {
      orientation,
      panel: { x: 0, y: height, width: 0, height: 0 },
      image: { x: 0, y: 0, width, height },
    };
  }
  if (orientation === ViewerPanelOrientation.PORTRAIT) {
    const imageHeight = height * 0.5;
    return {
      orientation,
      panel: { x: 0, y: imageHeight, width, height: height - imageHeight },
      image: { x: 0, y: 0, width, height: imageHeight },
    };
  }
  const panelWidth = width * 0.4;
  return {
    orientation,
    panel: { x: 0, y: 0, width: panelWidth, height },
    image: { x: panelWidth, y: 0, width: width - panelWidth, height },
  };
}

/// 静止画と動画で共有する panel shell の open / close / resize transition。
export function viewerPanelShellTransition(
  current,
  { action = "resize", viewportWidth, viewportHeight } = {}
) {
  const wasOpen = Boolean(current?.open);
  const open = action === ViewerPanelAction.OPEN
    ? true
    : action === ViewerPanelAction.CLOSE
      ? false
      : wasOpen;
  const layout = viewerPanelLayout({ viewportWidth, viewportHeight, open });
  const orientationChanged = Boolean(current?.orientation) &&
    current.orientation !== layout.orientation;
  const openChanged = wasOpen !== open;
  return {
    open,
    orientation: layout.orientation,
    layout,
    layoutChanged: openChanged || (open && orientationChanged),
  };
}

/// 静止画固有の refit 指示を shell transition に重ねる。
export function viewerPanelTransition(
  current,
  { action = "resize", viewportWidth, viewportHeight } = {}
) {
  const { layoutChanged, ...next } = viewerPanelShellTransition(current, {
    action,
    viewportWidth,
    viewportHeight,
  });
  const wasOpen = Boolean(current?.open);
  return {
    ...next,
    shouldRefit: layoutChanged,
    resetTransform: action === ViewerPanelAction.OPEN && !wasOpen,
  };
}

/// Describe how a viewport resize updates the mounted viewer shell.
/// Spread rematerialization updates the mounted viewer instead of replacing its panel owner.
export function viewerResizePlan({
  hasContainer = false,
  forceSinglePageChanged = false,
  panelOpen = false,
} = {}) {
  const refreshContainer = Boolean(hasContainer && forceSinglePageChanged);
  return {
    refreshContainer,
    rebuildViewer: false,
    keepPanelOpen: Boolean(panelOpen),
  };
}

export function viewerPostDisplayRefreshPlan({ adjustmentStateCurrent = false } = {}) {
  return {
    adjustment: !Boolean(adjustmentStateCurrent),
    bookmarks: true,
  };
}

/// viewerGestureDecision の結果から panel 専用の open / close だけを選ぶ。
/// open はホームインジケータやブラウザ端ジェスチャを避けたコンテンツ内開始に限定する。
export function viewerPanelGestureAction({
  gesture,
  panelOpen = false,
  startY,
  contentTop = 0,
  contentBottom,
  edgeInset = 48,
  contentScrolled = false,
} = {}) {
  if (panelOpen) {
    return gesture === ViewerGesture.SWIPE_DOWN && !contentScrolled
      ? ViewerPanelAction.CLOSE
      : null;
  }
  if (gesture !== ViewerGesture.SWIPE_UP) return null;
  const top = Number(contentTop) || 0;
  const bottom = Number(contentBottom);
  const y = Number(startY);
  const inset = Math.max(0, Number(edgeInset) || 0);
  if (!Number.isFinite(bottom) || !Number.isFinite(y)) return null;
  return y >= top + inset && y <= bottom - inset
    ? ViewerPanelAction.OPEN
    : null;
}

/// 画面向きによる描画限定 Single と、利用者が明示した永続書き込みを分離する。
export function planSpreadIntent({
  address = null,
  selectedMode = null,
  currentDirection = ReadingDirection.LTR,
  portraitSinglePage = true,
  viewportWidth = 0,
  viewportHeight = 0,
  modeOnly = false,
} = {}) {
  const forceSinglePage = Boolean(portraitSinglePage) &&
    isPortraitViewport(viewportWidth, viewportHeight);
  const validModes = Object.values(SpreadMode);
  const writeRequest = selectedMode !== null && validModes.includes(selectedMode)
    ? modeOnly ? {
        kind: "set_view_mode",
        address,
        mode: selectedMode === SpreadMode.SINGLE ? "single"
          : [SpreadMode.SPLIT_LTR, SpreadMode.SPLIT_RTL].includes(selectedMode) ? "landscape_split" : "spread",
      } : {
        kind: "set_spread",
        address,
        spread_mode: selectedMode,
        reading_direction: readingDirectionForSpreadMode(selectedMode, currentDirection),
      }
    : null;
  return { forceSinglePage, writeRequest };
}

export function viewerImageLayout({
  mode,
  sourceWidth,
  sourceHeight,
  viewportWidth,
  viewportHeight,
  devicePixelRatio,
  maxRequestWidth = 32768,
}) {
  const width = Math.max(1, Number(sourceWidth) || 1);
  const height = Math.max(1, Number(sourceHeight) || 1);
  const availableWidth = Math.max(1, Number(viewportWidth) || 1);
  const availableHeight = Math.max(1, Number(viewportHeight) || 1);
  const dpr = Math.max(0.25, Number(devicePixelRatio) || 1);
  let cssWidth;
  if (mode === FitMode.ORIGINAL) {
    cssWidth = width;
  } else if (mode === FitMode.WIDTH) {
    cssWidth = availableWidth;
  } else {
    cssWidth = Math.min(availableWidth, availableHeight * (width / height));
  }
  const requestScale = mode === FitMode.ORIGINAL ? 1 : dpr;
  return {
    cssWidth,
    cssHeight: cssWidth * (height / width),
    requestWidth: Math.max(
      1,
      Math.min(maxRequestWidth, Math.ceil(cssWidth * requestScale))
    ),
  };
}

export function viewerSpreadLayout({
  mode,
  pages,
  viewportWidth,
  viewportHeight,
  devicePixelRatio,
  gap = 0,
  singletonPlacement = "center",
  maxRequestWidth = 8192,
}) {
  const sources = (pages ?? []).map((page) => ({
    width: Math.max(1, Number(page?.width) || 1),
    height: Math.max(1, Number(page?.height) || 1),
  }));
  if (!sources.length) return { pages: [], gap: 0 };
  if (sources.length === 1) {
    const whiteCompanion = ["left_white", "right_white"].includes(singletonPlacement);
    const placement = ["left", "right"].includes(singletonPlacement)
      ? singletonPlacement
      : whiteCompanion ? singletonPlacement.replace("_white", "")
      : "center";
    const resolvedGap = placement === "center" ? 0 : Math.max(0, Number(gap) || 0);
    const availableWidth = Math.max(1, Number(viewportWidth) || 1);
    const availableHeight = Math.max(1, Number(viewportHeight) || 1);
    const source = sources[0];
    const virtualSourceWidth = placement === "center" ? source.width : source.width * 2;
    const contentWidth = Math.max(1, availableWidth - resolvedGap);
    const scale = mode === FitMode.ORIGINAL
      ? 1
      : mode === FitMode.WIDTH
        ? contentWidth / virtualSourceWidth
        : Math.min(contentWidth / virtualSourceWidth, availableHeight / source.height);
    const dpr = Math.max(0.25, Number(devicePixelRatio) || 1);
    const page = {
      cssWidth: source.width * scale,
      cssHeight: source.height * scale,
      requestWidth: Math.max(
        1,
        Math.min(maxRequestWidth, Math.ceil(source.width * scale * (mode === FitMode.ORIGINAL ? 1 : dpr)))
      ),
    };
    return {
      pages: [page],
      gap: resolvedGap,
      singletonPlacement: whiteCompanion ? singletonPlacement : placement,
      cssWidth: placement === "center" ? page.cssWidth : page.cssWidth * 2 + resolvedGap,
      cssHeight: page.cssHeight,
    };
  }
  const availableWidth = Math.max(1, Number(viewportWidth) || 1);
  const availableHeight = Math.max(1, Number(viewportHeight) || 1);
  const resolvedGap = Math.max(0, Number(gap) || 0);
  const contentWidth = Math.max(1, availableWidth - resolvedGap);
  const sourceHeight = Math.max(...sources.map((page) => page.height));
  const normalizedWidths = sources.map(
    (page) => page.width * sourceHeight / page.height
  );
  const sourceWidth = normalizedWidths.reduce((sum, width) => sum + width, 0);
  const scale = mode === FitMode.ORIGINAL
    ? 1
    : mode === FitMode.WIDTH
      ? contentWidth / sourceWidth
      : Math.min(contentWidth / sourceWidth, availableHeight / sourceHeight);
  const dpr = Math.max(0.25, Number(devicePixelRatio) || 1);
  const pageLayouts = sources.map((page, index) => {
    const cssWidth = normalizedWidths[index] * scale;
    return {
      cssWidth,
      cssHeight: sourceHeight * scale,
      requestWidth: Math.max(
        1,
        Math.min(maxRequestWidth, Math.ceil(cssWidth * (mode === FitMode.ORIGINAL ? 1 : dpr)))
      ),
    };
  });
  const cssHeight = sourceHeight * scale;
  return {
    pages: pageLayouts,
    gap: resolvedGap,
    cssWidth: pageLayouts.reduce((sum, page) => sum + page.cssWidth, 0) + resolvedGap,
    cssHeight,
    singletonPlacement: "center",
  };
}

/// 表示単位ひとつ分の配置。**左右分割を知っているのはここだけ。**
///
/// box を決める寸法と、取り寄せる画像の寸法が違う。見せるのは半分でも、届くのは元
/// ページ 1 枚まるごとなので、要求幅まで半分にすると実質 1/4 の解像度になる。半分の
/// box 用に幅を割ってから、要求幅だけ元ページ分へ戻す。
///
/// **配置を自前で組み立てないこと。**同じページを 2 回、別の場所を見せるので、box の
/// 寸法だけ合わせて切り抜きを忘れると、拡大された同じ絵が 2 回出る。
export function viewerSlicedSpreadLayout({
  slice = PageSlice.FULL,
  pages,
  maxRequestWidth = 8192,
  ...rest
}) {
  const half = isHalfSlice(slice);
  const sources = (pages ?? []).map((page) => {
    const width = Math.max(1, Number(page?.width) || 1);
    return {
      width: half ? Math.max(1, Math.round(width / 2)) : width,
      height: Math.max(1, Number(page?.height) || 1),
    };
  });
  const layout = viewerSpreadLayout({
    ...rest,
    pages: sources,
    // 半分の box に対する要求幅を 2 倍しても元の上限を超えないよう、先に割っておく。
    maxRequestWidth: half
      ? Math.max(1, Math.floor(maxRequestWidth / 2))
      : maxRequestWidth,
  });
  if (!half) return layout;
  return {
    ...layout,
    pages: layout.pages.map((page) => ({
      ...page,
      requestWidth: page.requestWidth * 2,
    })),
  };
}

// PageGroup.pages is supplied in physical left-to-right order, including RTL books.
export function viewerPageDisplaySlot(pageCount, pageIndex) {
  const count = Math.max(0, Math.floor(Number(pageCount) || 0));
  const index = Math.floor(Number(pageIndex));
  if (count !== 2 || (index !== 0 && index !== 1)) return "single";
  return index === 0 ? "spread_left" : "spread_right";
}

export function viewerSpreadPartnerIndex(pageCount, pageIndex) {
  const count = Math.max(0, Math.floor(Number(pageCount) || 0));
  const index = Math.floor(Number(pageIndex));
  if (count !== 2 || (index !== 0 && index !== 1)) return null;
  return index === 0 ? 1 : 0;
}

export function viewerBoundaryMessage({
  currentIndex,
  count,
  delta,
  rtl = false,
}) {
  const index = Math.floor(Number(currentIndex));
  const length = Math.max(0, Math.floor(Number(count) || 0));
  const step = Math.sign(Number(delta) || 0);
  if (!Number.isInteger(index) || index < 0 || index >= length || !step) return null;
  const atStart = step < 0 && index === 0;
  const atEnd = step > 0 && index === length - 1;
  if (!atStart && !atEnd) return null;
  if (rtl) {
    return atStart
      ? "先頭ページです（右→左綴じ：次は左をタップ）"
      : "最終ページです（右→左綴じ：前は右をタップ）";
  }
  return atStart ? "先頭ページです" : "最終ページです";
}

export function viewerTapCommand(clientX, width, rtl = false) {
  const zone = viewerTapZone(clientX, width);
  if (zone === "left") return command(rtl ? CommandName.NEXT_PAGE : CommandName.PREV_PAGE);
  if (zone === "right") return command(rtl ? CommandName.PREV_PAGE : CommandName.NEXT_PAGE);
  return command(CommandName.TOGGLE_VIEWER_BARS);
}

export function viewerSwipeCommand(gesture, rtl = false) {
  const advances = gesture === ViewerGesture.SWIPE_LEFT ? !rtl : rtl;
  return command(advances ? CommandName.NEXT_PAGE : CommandName.PREV_PAGE);
}

export function videoTapCommand(clientX, width) {
  const ratio = Math.max(0, Math.min(1, Number(clientX) / Math.max(1, Number(width) || 1)));
  if (ratio < 0.34) {
    return command(CommandName.MEDIA_SEEK_RELATIVE, { seconds: -10 });
  }
  if (ratio > 0.66) {
    return command(CommandName.MEDIA_SEEK_RELATIVE, { seconds: 10 });
  }
  return command(CommandName.MEDIA_TOGGLE_PLAY);
}

export function videoPlaybackDecision({
  nativeHlsCanPlayType = "",
  mediaSourceSupported = false,
  managedMediaSourceSupported = false,
  hlsJsSupported,
} = {}) {
  const nativeHls = ["maybe", "probably"].includes(
    String(nativeHlsCanPlayType ?? "").toLowerCase()
  );
  // ManagedMediaSource is WebKit's constrained MSE path.  When that same
  // browser exposes native HLS, keep the fMP4/CMAF stream on AVPlayer's native
  // path instead of needlessly feeding it back through hls.js + MMS.  This is
  // capability-based (not a user-agent check), and leaves normal MSE browsers
  // such as Chrome/Firefox on hls.js.
  if (managedMediaSourceSupported && nativeHls) {
    return { mode: "native", loadHlsJs: false };
  }
  const mseSupported = mediaSourceSupported || managedMediaSourceSupported;
  if (mseSupported && hlsJsSupported !== false) {
    return { mode: "hls_js", loadHlsJs: true };
  }
  if (nativeHls) return { mode: "native", loadHlsJs: false };
  return {
    mode: "unsupported",
    loadHlsJs: false,
    reason: "browser_has_no_supported_hls_playback_path",
  };
}

export function videoStartupDecision({
  mediaSegmentsLoaded = 0,
  readyState = 0,
  elapsedMs = 0,
  timeoutMs = 15000,
} = {}) {
  if (Number(mediaSegmentsLoaded) > 0 || Number(readyState) >= 2) {
    return { kind: "started" };
  }
  const timeout = Math.max(1, Number(timeoutMs) || 1);
  const elapsed = Math.max(0, Number(elapsedMs) || 0);
  if (elapsed < timeout) {
    return { kind: "waiting", remainingMs: timeout - elapsed };
  }
  return {
    kind: "no_media_segment",
    internalReason: "no_media_segment_loaded_before_deadline",
  };
}

/// 走っている版と配信されている版が違うかを判定する。
///
/// 画面遷移がハッシュ変更なので、開きっぱなしのタブは自分の script を二度と取りに行かない。
/// 中からは見分けが付かず、実際に「修正が入っていないコードで確認していた」往復が 1 度起きた。
///
/// セッション取得直後だけは、以前の本体が持っていた session / stream を引き継げないため
/// 自動再読込できる。視聴中の巡回は従来どおり通知に留める。自動再読込を一度試したタブは、
/// 現行版を実際に読み込めるまで二度目を踏まず、経路上の古い応答による loop を防ぐ。
export function appUpdateNotice({
  runningToken,
  servedToken,
  dismissedToken = null,
  trigger = "watch",
  reloadAttempt = null,
}) {
  const running = String(runningToken ?? "");
  const served = String(servedToken ?? "");
  if (!running || !served || running === served) return { kind: "current" };
  if (trigger === "session_acquired") {
    const attemptedRunning = String(reloadAttempt?.runningToken ?? "");
    const attemptedServed = String(reloadAttempt?.servedToken ?? "");
    if (attemptedRunning && attemptedServed) {
      return {
        kind: "update_available",
        servedToken: served,
        reason: "reload_already_attempted",
      };
    }
    return { kind: "reload_required", servedToken: served };
  }
  if (dismissedToken != null && String(dismissedToken) === served) {
    return { kind: "dismissed" };
  }
  return { kind: "update_available", servedToken: served };
}

export function videoQualityPreset(quality) {
  return VIDEO_QUALITY_PRESETS.find((preset) => preset.id === quality) ??
    VIDEO_QUALITY_PRESETS.find((preset) => preset.id === "standard");
}

export function videoTimelineAnchor({
  sourceOriginSecs,
  durationSecs,
}) {
  const duration = Math.max(0, Number(durationSecs) || 0);
  const sourceOrigin = Math.max(0, Number(sourceOriginSecs) || 0);
  return {
    sourcePositionSecs: clampNumber(sourceOrigin, 0, duration || sourceOrigin),
    mediaTimeSecs: 0,
  };
}

/// 基準点は世代ごとに 1 度だけ source origin へ置く。生成端は端末より先行するため、世代の
/// 中では端末自身の media currentTime だけで実 playhead を進める。
export function shouldReanchorVideoTimeline({
  anchoredGeneration,
  stateGeneration,
}) {
  if (anchoredGeneration == null) return true;
  return Number(anchoredGeneration) !== Number(stateGeneration);
}

export function videoTimelinePosition({
  anchorSourcePositionSecs,
  anchorMediaTimeSecs,
  mediaCurrentTimeSecs,
  durationSecs,
}) {
  const duration = Math.max(0, Number(durationSecs) || 0);
  const position =
    (Number(anchorSourcePositionSecs) || 0) +
    (Number(mediaCurrentTimeSecs) || 0) -
    (Number(anchorMediaTimeSecs) || 0);
  return clampNumber(position, 0, duration || Math.max(0, position));
}

export function videoSeekPlan({
  targetPositionSecs,
  durationSecs,
  anchorSourcePositionSecs,
  anchorMediaTimeSecs,
  seekableRanges = [],
}) {
  const duration = Math.max(0, Number(durationSecs) || 0);
  const positionSecs = clampNumber(
    Number(targetPositionSecs) || 0,
    0,
    duration || Math.max(0, Number(targetPositionSecs) || 0)
  );
  const mediaTimeSecs =
    (Number(anchorMediaTimeSecs) || 0) +
    positionSecs -
    (Number(anchorSourcePositionSecs) || 0);
  const local = seekableRanges.some((range) => {
    const start = Number(Array.isArray(range) ? range[0] : range?.start);
    const end = Number(Array.isArray(range) ? range[1] : range?.end);
    return Number.isFinite(start) && Number.isFinite(end) &&
      mediaTimeSecs >= start && mediaTimeSecs <= end;
  });
  return local
    ? { kind: "local", positionSecs, mediaTimeSecs }
    : { kind: "remote", positionSecs, mediaTimeSecs: null };
}

export function videoAbsoluteSeekCommand(targetPositionSecs) {
  const positionSecs = Number(targetPositionSecs);
  return command(CommandName.MEDIA_SEEK_ABSOLUTE, {
    positionSecs: Number.isFinite(positionSecs) ? Math.max(0, positionSecs) : 0,
  });
}

/// An omitted position means a normal open and preserves the core's saved resume position.
/// Any explicit position, including zero, must win over a different origin returned by start.
export function videoStartSeekTarget({
  requestedPositionSecs,
  sourceOriginSecs,
  durationSecs,
  toleranceSecs = 0.25,
}) {
  if (requestedPositionSecs === null || requestedPositionSecs === undefined) return null;
  const requested = Number(requestedPositionSecs);
  if (!Number.isFinite(requested)) return null;
  const duration = Math.max(0, Number(durationSecs) || 0);
  const target = clampNumber(requested, 0, duration || Math.max(0, requested));
  const origin = clampNumber(
    Number(sourceOriginSecs) || 0,
    0,
    duration || Math.max(0, Number(sourceOriginSecs) || 0)
  );
  return Math.abs(target - origin) > Math.max(0, Number(toleranceSecs) || 0)
    ? target
    : null;
}

export function bufferingQualitySuggestion({
  waitingSinceMs,
  nowMs,
  quality,
  thresholdMs = 3000,
}) {
  if (!Number.isFinite(waitingSinceMs) ||
      Number(nowMs) - Number(waitingSinceMs) < Math.max(0, Number(thresholdMs) || 0)) {
    return null;
  }
  const index = VIDEO_QUALITY_PRESETS.findIndex((preset) => preset.id === quality);
  if (index <= 0) return null;
  return VIDEO_QUALITY_PRESETS[index - 1];
}

export function videoHttpStatusDecision(status, retryAfterSeconds = 1, errorCode = "") {
  const code = Number(status) || 0;
  if (code === 503) {
    return {
      kind: "waiting",
      retry: true,
      retryDelayMs: Math.max(1, Number(retryAfterSeconds) || 1) * 1000,
      message: "配信の準備を待っています。",
    };
  }
  if (code === 410) {
    return {
      kind: "gone",
      retry: false,
      retryDelayMs: 0,
      message: "再生を続けられませんでした。現在位置からもう一度お試しください。",
    };
  }
  if (code === 409) {
    if (errorCode === "stream_generation_mismatch") {
      return {
        kind: "generation_mismatch",
        retry: true,
        retryDelayMs: 0,
        message: "動画が更新されたため、再生を準備しています。",
      };
    }
    return {
      kind: "session_mismatch",
      retry: false,
      retryDelayMs: 0,
      message: "動画の配信が終了しました。もう一度開いてください。",
    };
  }
  if (code === 404) {
    return {
      kind: "not_found",
      retry: false,
      retryDelayMs: 0,
      message: "動画を読み込めませんでした。",
    };
  }
  return {
    kind: "error",
    retry: false,
    retryDelayMs: 0,
    message: "動画を読み込めませんでした。もう一度お試しください。",
  };
}

function clampNumber(value, minimum, maximum) {
  return Math.max(minimum, Math.min(maximum, value));
}

/// Matches egui 0.33's positive, finite logarithmic slider mapping.
/// Endpoints are handled before the logarithm, just as egui does.
export function rangeValueToNormalized({
  value,
  min,
  max,
  logarithmic = false,
}) {
  const minimum = Number(min);
  const maximum = Number(max);
  if (!Number.isFinite(minimum) || !Number.isFinite(maximum)) return 0;
  if (minimum === maximum) return 0.5;
  if (minimum > maximum) {
    return 1 - rangeValueToNormalized({
      value,
      min: maximum,
      max: minimum,
      logarithmic,
    });
  }
  const current = Number(value);
  if (!Number.isFinite(current) || current <= minimum) return 0;
  if (current >= maximum) return 1;
  if (logarithmic && minimum > 0) {
    const minLog = Math.log10(minimum);
    return clampNumber(
      (Math.log10(current) - minLog) / (Math.log10(maximum) - minLog),
      0,
      1
    );
  }
  return clampNumber((current - minimum) / (maximum - minimum), 0, 1);
}

export function rangeValueFromNormalized({
  normalized,
  min,
  max,
  step = null,
  logarithmic = false,
}) {
  const minimum = Number(min);
  const maximum = Number(max);
  if (!Number.isFinite(minimum) || !Number.isFinite(maximum)) return 0;
  if (minimum === maximum) return minimum;
  if (minimum > maximum) {
    return rangeValueFromNormalized({
      normalized: 1 - Number(normalized),
      min: maximum,
      max: minimum,
      step,
      logarithmic,
    });
  }
  const position = clampNumber(Number(normalized) || 0, 0, 1);
  let value;
  if (position <= 0) {
    value = minimum;
  } else if (position >= 1) {
    value = maximum;
  } else if (logarithmic && minimum > 0) {
    const minLog = Math.log10(minimum);
    value = 10 ** (minLog + (Math.log10(maximum) - minLog) * position);
  } else {
    value = minimum + (maximum - minimum) * position;
  }
  value = clampNumber(value, minimum, maximum);
  const increment = Number(step);
  if (Number.isFinite(increment) && increment > 0) {
    value = minimum + Math.round((value - minimum) / increment) * increment;
  }
  return clampNumber(Number(value.toFixed(12)), minimum, maximum);
}

/// Maps pointer travel to a range value without using the pointer-down position as a value.
/// Moving by one full track width traverses the normalized track; the result follows egui's
/// selected curve and min-anchored step grid.
export function relativeRangeDragValue({
  startValue,
  startClientX,
  currentClientX,
  trackWidth,
  min,
  max,
  step = 1,
  logarithmic = false,
}) {
  const parsedMin = Number(min);
  const parsedMax = Number(max);
  if (!Number.isFinite(parsedMin) || !Number.isFinite(parsedMax)) return 0;
  const minimum = Math.min(parsedMin, parsedMax);
  const maximum = Math.max(parsedMin, parsedMax);
  const parsedStart = Number(startValue);
  const start = clampNumber(
    Number.isFinite(parsedStart) ? parsedStart : minimum,
    minimum,
    maximum
  );
  const delta = Number(currentClientX) - Number(startClientX);
  if (!Number.isFinite(delta) || delta === 0) return start;
  const width = Number(trackWidth);
  if (!Number.isFinite(width) || width <= 0 || maximum === minimum) return start;
  const startPosition = rangeValueToNormalized({
    value: start,
    min: minimum,
    max: maximum,
    logarithmic,
  });
  return rangeValueFromNormalized({
    normalized: startPosition + delta / width,
    min: minimum,
    max: maximum,
    step,
    logarithmic,
  });
}

// Keep this below the viewer's general 12 px tap radius: misclassifying a drag
// as a tap can seek across the whole range, so the seek control favors drag.
export const SEEK_RANGE_DRAG_THRESHOLD_PX = 6;

export function seekRangePointerGestureDecision({
  startClientX = 0,
  startClientY = 0,
  currentClientX = 0,
  currentClientY = 0,
  maxDistancePx = 0,
  cancelled = false,
  dragThresholdPx = SEEK_RANGE_DRAG_THRESHOLD_PX,
} = {}) {
  const distance = Math.hypot(
    Number(currentClientX) - Number(startClientX),
    Number(currentClientY) - Number(startClientY)
  );
  const maximum = Math.max(
    Math.max(0, Number(maxDistancePx) || 0),
    Number.isFinite(distance) ? distance : 0
  );
  if (cancelled) return { kind: "cancel", maxDistancePx: maximum };
  const threshold = Math.max(
    0.01,
    Number(dragThresholdPx) || SEEK_RANGE_DRAG_THRESHOLD_PX
  );
  return {
    kind: maximum >= threshold ? "drag" : "tap",
    maxDistancePx: maximum,
  };
}

export function seekRangeAbsoluteValue({
  clientX = 0,
  trackLeft = 0,
  trackWidth = 0,
  min = 0,
  max = 1,
  step = 1,
  direction = ReadingDirection.LTR,
} = {}) {
  const width = Math.max(1, Number(trackWidth) || 1);
  let normalized = (Number(clientX) - Number(trackLeft)) / width;
  if (direction === ReadingDirection.RTL) normalized = 1 - normalized;
  return rangeValueFromNormalized({ normalized, min, max, step });
}

export function adjustmentResetVisible({
  value,
  defaultValue,
  disabled = false,
  epsilon = 0,
}) {
  if (disabled) return false;
  const current = Number(value);
  const baseline = Number(defaultValue);
  if (!Number.isFinite(current) || !Number.isFinite(baseline)) return false;
  return Math.abs(current - baseline) > Math.max(0, Number(epsilon) || 0);
}

export function viewerSeekGroupIndex(controlValue, groupCount) {
  const count = Math.max(0, Math.floor(Number(groupCount) || 0));
  if (!count) return -1;
  return Math.max(
    0,
    Math.min(count - 1, Math.round(Number(controlValue) || 0))
  );
}

/// Maps relative horizontal travel to the seek range's logical group index.
/// The native range and pointer drag share ReadingDirection, so RTL geometry is
/// decided in one place while logical indexes continue to increase in book order.
export function viewerSeekRelativeDragValue({
  startGroupIndex,
  startClientX,
  currentClientX,
  trackWidth,
  groupCount,
  direction = ReadingDirection.LTR,
}) {
  const count = Math.max(0, Math.floor(Number(groupCount) || 0));
  if (!count) return -1;
  const startX = Number(startClientX);
  const currentX = Number(currentClientX);
  const physicalDelta = currentX - startX;
  const logicalDelta = direction === ReadingDirection.RTL
    ? -physicalDelta
    : physicalDelta;
  return viewerSeekGroupIndex(relativeRangeDragValue({
    startValue: startGroupIndex,
    startClientX: startX,
    currentClientX: startX + logicalDelta,
    trackWidth,
    min: 0,
    max: count - 1,
    step: 1,
  }), count);
}

// Each video occupies one tick; a spread (or a split-image half) occupies one.
export function viewerSeekPositions(groups, bookPageNumbers = null) {
  if (!bookPageNumbers) return { positions: groups.map((_, index) => index), total: groups.length };
  const { entries, total } = bookPageNumbers;
  return {
    positions: groups.map((group, index) => {
      const imageIndex = Math.min(...group);
      return index + entries[imageIndex] - 1 - imageIndex;
    }),
    total: groups.length + total - entries.length,
  };
}

export function viewerSeekNearestGroup(position, { positions }) {
  let nearest = -1;
  let distance = Infinity;
  positions.forEach((value, index) => {
    const next = Math.abs(value - position);
    if (next < distance) {
      nearest = index;
      distance = next;
    }
  });
  return nearest;
}

export function viewerSeekState({
  groupPageIndexes,
  currentGroupIndex,
  pageCount,
  bookPageNumbers = null,
  rtl = false,
}) {
  const groups = Array.isArray(groupPageIndexes) ? groupPageIndexes : [];
  const imageTotal = Math.max(0, Math.floor(Number(pageCount) || 0));
  const total = bookPageNumbers?.total ?? imageTotal;
  if (!groups.length) {
    return {
      visible: false,
      min: 0,
      max: 0,
      value: 0,
      groupIndex: -1,
      direction: rtl ? ReadingDirection.RTL : ReadingDirection.LTR,
      label: total ? `1 / ${total}` : "0 / 0",
    };
  }
  const groupIndex = Math.max(
    0,
    Math.min(groups.length - 1, Math.floor(Number(currentGroupIndex) || 0))
  );
  const track = bookPageNumbers ? viewerSeekPositions(groups, bookPageNumbers) : null;
  const pages = [...new Set((groups[groupIndex] ?? [])
    .map((value) => Math.floor(Number(value)))
    .filter((value) => Number.isInteger(value) && value >= 0 && value < imageTotal))]
    .map((index) => bookPageNumbers?.entries?.[index] ?? index + 1)
    .sort((left, right) => left - right);
  const consecutive = pages.every(
    (page, index) => index === 0 || page === pages[index - 1] + 1
  );
  const pageLabel = pages.length === 1
    ? String(pages[0])
    : pages.length > 1 && consecutive
      ? `${pages[0]}-${pages[pages.length - 1]}`
      : pages.join(",");
  return {
    visible: imageTotal > 1,
    min: 0,
    max: track ? track.total - 1 : groups.length - 1,
    value: track ? track.positions[groupIndex] : groupIndex,
    groupIndex,
    direction: rtl ? ReadingDirection.RTL : ReadingDirection.LTR,
    label: `${pageLabel || groupIndex + 1} / ${total}`,
  };
}

export function viewerSeekMediaPresentation({
  imageCount = 0,
  videoCount = 0,
  otherCount = 0,
} = {}) {
  const count = (value) => Math.max(0, Math.floor(Number(value) || 0));
  const images = count(imageCount);
  const videos = count(videoCount);
  const others = count(otherCount);
  const allNavItemsAreImages =
    images + videos + others === images && images > 0;
  const parts = [];
  if (images > 0) parts.push(`画像 ${images} ファイル`);
  if (videos > 0) parts.push(`動画 ${videos} ファイル`);
  if (others > 0) parts.push(`その他 ${others} 件`);
  return {
    allNavItemsAreImages,
    summary: parts.join("、"),
  };
}

export const ViewerGroupLoadOutcome = Object.freeze({
  APPLIED: "applied",
  SUPERSEDED: "superseded",
  FAILED: "failed",
});

export const ViewerGroupLoadCompletionAction = Object.freeze({
  POST_DISPLAY: "post_display",
  IGNORE: "ignore",
  ROLLBACK: "rollback",
  REPORT_FAILURE: "report_failure",
});

/// A request snapshot deliberately contains object-identity tokens. Rebuilding
/// pageGroups creates a new context even when the numeric group index is reused.
export function viewerPageGroupRequestMatches(request, current) {
  if (!request || !current) return false;
  return (
    request.viewer === current.viewer &&
    request.pageGroups === current.pageGroups &&
    request.group === current.group &&
    request.groupIndex === current.groupIndex &&
    request.groupIdentity === current.groupIdentity &&
    request.contextIdentity === current.contextIdentity
  );
}

/// Resolve the only allowed completion action for a group load. Rollback duty
/// follows from the current requested/displayed pair, not from a per-load token.
export function viewerGroupLoadCompletionPlan(
  result,
  { loadRequest = null, currentRequest = null, displayedRequest = null } = {}
) {
  const outcome = result?.outcome;
  if (!Object.values(ViewerGroupLoadOutcome).includes(outcome)) {
    throw new TypeError("unknown viewer group load outcome");
  }
  const message = outcome === ViewerGroupLoadOutcome.FAILED &&
    typeof result.message === "string"
    ? result.message.trim()
    : "";
  if (outcome === ViewerGroupLoadOutcome.FAILED && !message) {
    throw new TypeError("failed viewer group load requires a message");
  }
  if (outcome === ViewerGroupLoadOutcome.SUPERSEDED) {
    return { action: ViewerGroupLoadCompletionAction.IGNORE };
  }

  if (!viewerPageGroupRequestMatches(loadRequest, currentRequest)) {
    return { action: ViewerGroupLoadCompletionAction.IGNORE };
  }
  if (outcome === ViewerGroupLoadOutcome.APPLIED) {
    return { action: ViewerGroupLoadCompletionAction.POST_DISPLAY };
  }

  const requestedIsAhead =
    displayedRequest !== null &&
    !viewerPageGroupRequestMatches(currentRequest, displayedRequest);
  // 位置を戻したことを述べてよいのは、実際に戻す側だけ。
  return requestedIsAhead
    ? {
      action: ViewerGroupLoadCompletionAction.ROLLBACK,
      message: `${message}前のページに戻りました。`,
    }
    : { action: ViewerGroupLoadCompletionAction.REPORT_FAILURE, message };
}

export function viewerGestureDecision({
  dx,
  dy,
  elapsedMs,
  moved = false,
  zoomed = false,
  dragOwnership = null,
  contentScrolled = false,
  edgeGuarded = false,
  cancelled = false,
  pinched = false,
  swipeThreshold = 52,
  axisDominance = 1.25,
  // swipe の半分。連打で指を弾くように離すと 12〜20px は普通に滑るので
  // (実測 dy -12〜-18px / 45〜65ms)、12px では tap が丸ごと落ちる。一方で
  // swipe に近い距離まで許すと、曖昧なドラッグまでページを送ってしまう。
  tapDistance = swipeThreshold / 2,
  tapDurationMs = 450,
}) {
  if (cancelled || pinched) return null;
  const horizontal = Number(dx) || 0;
  const vertical = Number(dy) || 0;
  const absX = Math.abs(horizontal);
  const absY = Math.abs(vertical);
  const distance = Math.hypot(horizontal, vertical);
  const swipe = Math.max(0, Number(swipeThreshold) || 0);
  const dominance = Math.max(1, Number(axisDominance) || 1);
  const tapRadius = Math.max(0, Number(tapDistance) || 0);

  if (zoomed && (moved || distance >= tapRadius)) return ViewerGesture.PAN;
  if (
    !edgeGuarded &&
    absX > swipe &&
    absX > absY * dominance
  ) {
    if (dragOwnership?.ownsHorizontal) return ViewerGesture.PAN;
    return horizontal < 0
      ? ViewerGesture.SWIPE_LEFT
      : ViewerGesture.SWIPE_RIGHT;
  }
  if (contentScrolled && moved) return ViewerGesture.PAN;
  if (
    !edgeGuarded &&
    absY > swipe &&
    absY > absX * dominance
  ) {
    if (dragOwnership?.ownsVertical) return ViewerGesture.PAN;
    return vertical < 0
      ? ViewerGesture.SWIPE_UP
      : ViewerGesture.SWIPE_DOWN;
  }
  if (
    !moved &&
    distance < tapRadius &&
    Number(elapsedMs) < Math.max(0, Number(tapDurationMs) || 0)
  ) {
    return ViewerGesture.TAP;
  }
  return moved ? ViewerGesture.PAN : null;
}

/// 1 本指ドラッグ開始時の所有者を、変換と stage の scroll extent から一度だけ決める。
/// 拡大変換は base layout の stage scroll より後段の幾何を持つため、両方が成立しても
/// transform を優先し、同じドラッグで 2 つの座標系を動かさない。
export function viewerDragOwnershipDecision({
  fitMode,
  scale = 1,
  scrollWidth,
  clientWidth,
  scrollHeight,
  clientHeight,
  epsilon = 0.5,
}) {
  const tolerance = Math.max(0, Number(epsilon) || 0);
  if ((Number(scale) || 1) > 1) {
    return {
      owner: ViewerDragOwner.TRANSFORM,
      ownsHorizontal: true,
      ownsVertical: true,
    };
  }

  const horizontalExtent = Math.max(
    0,
    (Number(scrollWidth) || 0) - (Number(clientWidth) || 0)
  );
  const verticalExtent = Math.max(
    0,
    (Number(scrollHeight) || 0) - (Number(clientHeight) || 0)
  );
  const horizontalScrollable = horizontalExtent > tolerance;
  const verticalScrollable = verticalExtent > tolerance;

  const ownsHorizontal = fitMode === FitMode.ORIGINAL && horizontalScrollable;
  const ownsVertical =
    (fitMode === FitMode.ORIGINAL || fitMode === FitMode.WIDTH) &&
    verticalScrollable;
  return {
    owner: ownsHorizontal || ownsVertical
      ? ViewerDragOwner.STAGE
      : ViewerDragOwner.NONE,
    ownsHorizontal,
    ownsVertical,
  };
}

export function createReadingProgressBatch() {
  return {
    latest: null,
    lastEmittedIdentity: "",
    nextDueAt: 0,
  };
}

/// 読書位置の latest-only batching。effect が非 null のときだけ 1 request 送る。
export function readingProgressBatchTransition(
  current,
  event,
  intervalMs = 5_000
) {
  const interval = Math.max(1, Number(intervalMs) || 1);
  const state = {
    latest: current?.latest ?? null,
    lastEmittedIdentity: String(current?.lastEmittedIdentity ?? ""),
    nextDueAt: Math.max(0, Number(current?.nextDueAt) || 0),
  };
  const now = Math.max(0, Number(event?.now) || 0);
  if (event?.type === "observe") {
    state.latest = event.value ?? null;
  }
  if (event?.type === "reset") {
    return { state: createReadingProgressBatch(), effect: null };
  }
  const identity = String(state.latest?.identity ?? "");
  const forced = event?.type === "flush";
  const due = event?.type === "observe" || event?.type === "tick"
    ? state.nextDueAt === 0 || now >= state.nextDueAt
    : false;
  if (identity && identity !== state.lastEmittedIdentity && (forced || due)) {
    const effect = state.latest;
    state.lastEmittedIdentity = identity;
    state.nextDueAt = now + interval;
    return { state, effect };
  }
  return { state, effect: null };
}

export function shouldShowKeyboardShortcuts({
  coarsePointer = false,
  keyboardUsed = false,
} = {}) {
  return !coarsePointer || Boolean(keyboardUsed);
}

export function shouldShowGridCursor({ keyboardAvailable = false } = {}) {
  return Boolean(keyboardAvailable);
}

export function viewerWheelCommand(deltaY, zoomModifier) {
  if (!Number.isFinite(deltaY) || deltaY === 0) return null;
  if (zoomModifier) {
    return command(deltaY < 0 ? CommandName.ZOOM_IN : CommandName.ZOOM_OUT);
  }
  return command(deltaY < 0 ? CommandName.PREV_PAGE : CommandName.NEXT_PAGE);
}

export function gridLayoutForWidth(
  containerWidth,
  aspectHeightRatio,
  labelHeight = 38,
  columnOverride = 0
) {
  const width = Math.max(1, Number(containerWidth) || 1);
  const inset = width >= 900 ? 20 : 10;
  const availableWidth = Math.max(1, width - inset * 2);
  const compact = availableWidth < 600;
  const gap = compact ? 8 : 12;
  const targetCellWidth = compact ? 132 : availableWidth < 1000 ? 180 : 210;
  const resolvedColumnOverride = clampGridColumnOverride(columnOverride);
  const columns = resolvedColumnOverride || Math.max(
    1,
    Math.ceil((availableWidth + gap) / (targetCellWidth + gap))
  );
  const cellWidth = Math.max(
    1,
    (availableWidth - gap * (columns - 1)) / columns
  );
  const requestedRatio = Number(aspectHeightRatio);
  const ratio =
    Number.isFinite(requestedRatio) && requestedRatio > 0
      ? requestedRatio
      : 1;
  const resolvedLabelHeight = Math.max(1, Math.round(Number(labelHeight) || 38));
  const previewHeight = Math.max(32, Math.round(cellWidth * ratio));
  const tileHeight = previewHeight + resolvedLabelHeight;
  return {
    columns,
    cellWidth,
    previewHeight,
    labelHeight: resolvedLabelHeight,
    tileHeight,
    rowPitch: tileHeight + gap,
    gap,
    inset,
    targetCellWidth,
  };
}

export function clampGridColumnOverride(value) {
  const requested = Math.round(Number(value));
  if (!Number.isFinite(requested) || requested === 0) return 0;
  return Math.min(8, Math.max(2, requested));
}

export function gridColumnsAfterPinch(currentColumns, scale) {
  const columns = Math.max(1, Math.round(Number(currentColumns) || 1));
  const ratio = Number(scale);
  if (!Number.isFinite(ratio) || ratio <= 0) return columns;

  // Use reciprocal limits so pinch-in and pinch-out need the same proportional
  // travel. After a change the gesture owner rebases its starting distance.
  const step = 1.12;
  if (ratio >= step) {
    if (columns <= 2) return columns;
    return Math.max(2, Math.min(8, columns - 1));
  }
  if (ratio <= 1 / step) {
    if (columns >= 8) return columns;
    return Math.max(2, Math.min(8, columns + 1));
  }
  return columns;
}

export function gridColumnOverrideFieldForViewport(
  viewportWidth,
  viewportHeight
) {
  const width = Math.max(0, Number(viewportWidth) || 0);
  const height = Math.max(0, Number(viewportHeight) || 0);
  return width >= height
    ? "gridColumnsLandscape"
    : "gridColumnsPortrait";
}

export function gridColumnOverrideForViewport(
  viewportWidth,
  viewportHeight,
  settings = {}
) {
  const field = gridColumnOverrideFieldForViewport(
    viewportWidth,
    viewportHeight
  );
  return clampGridColumnOverride(settings[field]);
}

export function gridLabelHeightForEntries(entries) {
  const hasDetail = Array.isArray(entries) && entries.some(
    (entry) => Boolean(entry?.detail) || Boolean(entry?.rating)
  );
  return hasDetail ? 56 : 38;
}

export function gridScrollExtent(rowCount, rowPitch, viewportHeight) {
  const rows = Math.max(0, Math.floor(Number(rowCount) || 0));
  const pitch = Math.max(1, Number(rowPitch) || 1);
  const viewport = Math.max(0, Number(viewportHeight) || 0);
  const naturalHeight = rows * pitch;
  if (naturalHeight <= viewport) {
    return {
      naturalHeight,
      maxOffset: 0,
      totalHeight: viewport,
    };
  }
  const maxOffset = Math.ceil((naturalHeight - viewport) / pitch) * pitch;
  return {
    naturalHeight,
    maxOffset,
    totalHeight: maxOffset + viewport,
  };
}

/// Whether the grid needs a scrollbar at all.
///
/// Deliberately blind to the track: the track only has a height once the bar is on
/// screen, so letting the measurement decide visibility would keep a hidden bar
/// hidden for good. Callers reveal first, then measure.
export function gridScrollbarShouldShow({
  totalItems,
  contentHeight,
  viewportHeight,
}) {
  const items = Math.max(0, Math.floor(Number(totalItems) || 0));
  const content = Math.max(0, Number(contentHeight) || 0);
  const viewport = Math.max(0, Number(viewportHeight) || 0);
  return items > 0 && content > viewport;
}

export function gridScrollbarThumb({
  contentHeight,
  viewportHeight,
  scrollTop,
  trackHeight,
  minThumbHeight = 44,
}) {
  const content = Math.max(0, Number(contentHeight) || 0);
  const viewport = Math.max(0, Number(viewportHeight) || 0);
  const track = Math.max(0, Number(trackHeight) || 0);
  const minimum = Math.max(0, Number(minThumbHeight) || 0);
  const maxScroll = Math.max(0, content - viewport);
  if (maxScroll <= 0 || track <= 0) {
    return { visible: false, thumbHeight: track, thumbTop: 0 };
  }

  const thumbHeight = Math.min(
    track,
    Math.max(minimum, track * (viewport / content))
  );
  const travel = Math.max(0, track - thumbHeight);
  const offset = clampNumber(Number(scrollTop) || 0, 0, maxScroll);
  return {
    visible: true,
    thumbHeight,
    thumbTop: travel * (offset / maxScroll),
  };
}

export function gridScrollbarScrollTop({
  pointerTop,
  grabOffset,
  contentHeight,
  viewportHeight,
  trackHeight,
  minThumbHeight = 44,
}) {
  const content = Math.max(0, Number(contentHeight) || 0);
  const viewport = Math.max(0, Number(viewportHeight) || 0);
  const track = Math.max(0, Number(trackHeight) || 0);
  const geometry = gridScrollbarThumb({
    contentHeight: content,
    viewportHeight: viewport,
    scrollTop: 0,
    trackHeight: track,
    minThumbHeight,
  });
  if (!geometry.visible) return 0;

  const travel = Math.max(0, track - geometry.thumbHeight);
  if (travel <= 0) return 0;
  const thumbTop = clampNumber(
    (Number(pointerTop) || 0) - (Number(grabOffset) || 0),
    0,
    travel
  );
  return (thumbTop / travel) * Math.max(0, content - viewport);
}

export function gridScrollbarFirstVisibleItem({
  scrollTop,
  rowHeight,
  columns,
  totalItems,
}) {
  const total = Math.max(0, Math.floor(Number(totalItems) || 0));
  if (total === 0) return 0;
  const pitch = Math.max(1, Number(rowHeight) || 1);
  const columnCount = Math.max(1, Math.floor(Number(columns) || 1));
  const offset = Math.max(0, Number(scrollTop) || 0);
  const first = Math.floor(offset / pitch) * columnCount + 1;
  return clampNumber(first, 1, total);
}

export function snappedGridOffset(scrollTop, rowPitch, maxOffset) {
  const offset = Math.max(0, Number(scrollTop) || 0);
  const pitch = Math.max(1, Number(rowPitch) || 1);
  const maximum = Math.max(0, Number(maxOffset) || 0);
  return Math.max(0, Math.min(maximum, Math.round(offset / pitch) * pitch));
}

// Snapping to a row writes `scroller.scrollTop`. Doing that while the user is still
// touching the list fights the browser's own scrolling: the write pulls the content out
// from under the finger, the browser puts it back where the gesture says it belongs, and
// the two take turns until the finger lifts. Touch contact is what decides this. An
// empty pointer map does not mean the finger left, because the browser fires
// `pointercancel` the moment it takes a one-finger drag over as a scroll.
export function gridScrollHeldByGesture({
  touchContacts = 0,
  activePointers = 0,
  scrollbarPointerId = null,
} = {}) {
  return touchContacts > 0 || activePointers > 0 || scrollbarPointerId !== null;
}

export const GRID_VIEWPORT_MEMORY_LIMIT = 64;

const GridViewportAnchorKind = Object.freeze({
  NONE: "none",
  ITEM: "item",
});

/// 操作カーソルとは別に、一覧へ戻ったとき可視化すべき明示 target だけを所有する。
export class GridViewportAnchor {
  constructor(itemIdentities) {
    this.itemIdentities = Array.isArray(itemIdentities)
      ? itemIdentities.slice()
      : [];
    this.state = { kind: GridViewportAnchorKind.NONE };
  }

  select(index) {
    if (!Number.isInteger(index) || index < 0 || index >= this.itemIdentities.length) {
      return false;
    }
    const identity = this.itemIdentities[index];
    if (identity == null) return false;
    this.state = {
      kind: GridViewportAnchorKind.ITEM,
      identity: String(identity),
    };
    return true;
  }

  snapshot(previousScrollTop) {
    return {
      previousScrollTop: Math.max(0, Number(previousScrollTop) || 0),
      targetItemIdentity:
        this.state.kind === GridViewportAnchorKind.ITEM
          ? this.state.identity
          : null,
    };
  }
}

/// 一覧 context ごとの scroll / 選択対象を、session 内だけで有界に保持する。
/// Map の挿入順を LRU 順として使い、参照・更新した context を末尾 (MRU) へ移す。
export class GridViewportMemory {
  constructor(limit = GRID_VIEWPORT_MEMORY_LIMIT) {
    this.limit = Math.max(
      1,
      Math.floor(Number(limit) || GRID_VIEWPORT_MEMORY_LIMIT)
    );
    this.entries = new Map();
  }

  remember(context, { previousScrollTop = 0, targetItemIdentity = null } = {}) {
    const key = String(context ?? "");
    if (!key) return;
    const snapshot = {
      previousScrollTop: Math.max(0, Number(previousScrollTop) || 0),
      targetItemIdentity:
        targetItemIdentity == null ? null : String(targetItemIdentity),
    };
    this.entries.delete(key);
    this.entries.set(key, snapshot);
    while (this.entries.size > this.limit) {
      this.entries.delete(this.entries.keys().next().value);
    }
  }

  updateTarget(context, targetItemIdentity) {
    const key = String(context ?? "");
    if (!key || targetItemIdentity == null) return;
    const current = this.entries.get(key);
    this.remember(key, {
      previousScrollTop: current?.previousScrollTop ?? 0,
      targetItemIdentity,
    });
  }

  recall(context) {
    const key = String(context ?? "");
    const snapshot = this.entries.get(key);
    if (!snapshot) return null;
    this.entries.delete(key);
    this.entries.set(key, snapshot);
    return { ...snapshot };
  }

  get size() {
    return this.entries.size;
  }
}

// Absence of memory lets the caller reveal the server's resume cursor.
export function resolveGridInitialViewport(snapshot, geometry) {
  return snapshot ? resolveGridReturnViewport({ ...snapshot, ...geometry }) : null;
}

/// 本体の App::apply_scroll_to_selected と同じく、対象行が画面外のときだけ
/// 上端または下端まで最小限動かす。対象が消えた場合は既存 offset の範囲 clamp だけ行う。
export function resolveGridReturnViewport({
  targetItemIdentity,
  itemIdentities,
  previousScrollTop,
  columns,
  rowPitch,
  viewportHeight,
}) {
  const identities = Array.isArray(itemIdentities) ? itemIdentities : [];
  const columnCount = Math.max(1, Math.floor(Number(columns) || 1));
  const pitch = Math.max(1, Number(rowPitch) || 1);
  const viewport = Math.max(0, Number(viewportHeight) || 0);
  const rowCount = Math.ceil(identities.length / columnCount);
  const { maxOffset } = gridScrollExtent(rowCount, pitch, viewport);
  let scrollTop = snappedGridOffset(previousScrollTop, pitch, maxOffset);
  const targetIndex = targetItemIdentity == null
    ? -1
    : identities.indexOf(targetItemIdentity);

  if (targetIndex >= 0) {
    const rowTop = Math.floor(targetIndex / columnCount) * pitch;
    const rowBottom = rowTop + pitch;
    if (rowTop < scrollTop) {
      scrollTop = rowTop;
    } else if (rowBottom > scrollTop + viewport) {
      scrollTop = Math.ceil((rowBottom - viewport) / pitch) * pitch;
    }
    scrollTop = Math.max(0, Math.min(maxOffset, scrollTop));
  }

  return { targetIndex, scrollTop };
}

export function thumbnailBindingMatches(
  currentGeneration,
  currentPath,
  responseGeneration,
  responsePath
) {
  return (
    Number(currentGeneration) === Number(responseGeneration) &&
    String(currentPath ?? "") === String(responsePath ?? "")
  );
}

export function thumbnailRequestConcurrency(serverHeavyLimit, reservedHeavySlots = 1) {
  const serverLimit = Math.max(1, Math.floor(Number(serverHeavyLimit) || 1));
  const reserved = Math.max(
    0,
    Math.min(serverLimit - 1, Math.floor(Number(reservedHeavySlots) || 0))
  );
  return Math.max(1, serverLimit - reserved);
}

export function thumbnailRequestStartCount(activeCount, queuedCount, concurrencyLimit) {
  const limit = Math.max(1, Math.floor(Number(concurrencyLimit) || 1));
  const active = Math.max(0, Math.floor(Number(activeCount) || 0));
  const queued = Math.max(0, Math.floor(Number(queuedCount) || 0));
  return Math.min(queued, Math.max(0, limit - active));
}

export function thumbnailRetryDecision(
  status,
  errorCode,
  retryCount,
  maxRetries = 3
) {
  const numericStatus = Number(status) || 0;
  if (numericStatus === 503 && errorCode === "ipc_busy") {
    return {
      retry: true,
      exhausted: false,
      delayMs: 0,
      consumeRetryBudget: false,
    };
  }
  const transient =
    numericStatus === 0 ||
    numericStatus === 502 ||
    (numericStatus === 503 && errorCode !== "protocol_version_mismatch");
  if (!transient) {
    return {
      retry: false,
      exhausted: false,
      delayMs: 0,
      consumeRetryBudget: false,
    };
  }
  const retries = Math.max(0, Math.floor(Number(retryCount) || 0));
  const maximum = Math.max(0, Math.floor(Number(maxRetries) || 0));
  if (retries >= maximum) {
    return {
      retry: false,
      exhausted: true,
      delayMs: 0,
      consumeRetryBudget: false,
    };
  }
  return {
    retry: true,
    exhausted: false,
    delayMs: Math.min(4000, 200 * 2 ** retries),
    consumeRetryBudget: true,
  };
}

export const MAX_VIEWER_VISIBLE_PAGES = 2;

/// Reloading returns to the same page, so the initial window must only narrow
/// the configured values. The first deliberate page move releases that guard.
export function pagePrefetchWindow({
  configuredAhead,
  configuredBehind,
  movedSinceOpen,
} = {}) {
  const ahead = Math.max(0, Math.floor(Number(configuredAhead) || 0));
  const behind = Math.max(0, Math.floor(Number(configuredBehind) || 0));
  return {
    ahead: movedSinceOpen ? ahead : Math.min(ahead, 4),
    behind: movedSinceOpen ? behind : Math.min(behind, 4),
  };
}

export function pageResourceCacheLimit({
  visiblePages = MAX_VIEWER_VISIBLE_PAGES,
  ahead = 0,
  behind = 0,
} = {}) {
  const visible = Math.max(0, Math.floor(Number(visiblePages) || 0));
  const forward = Math.max(0, Math.floor(Number(ahead) || 0));
  const backward = Math.max(0, Math.floor(Number(behind) || 0));
  return Math.max(1, visible + forward + backward);
}

/// Plan the LRU removals needed before starting another prefetch. Entries are
/// ordered oldest first. Protected entries are never selected; if they alone fill
/// the count limit, admission remains closed and the overage is retained. Bytes
/// remain in the result for telemetry only and never affect admission.
export function pageResourceAdmissionPlan({
  entries = [],
  protectedKeys = [],
  limit = Number.MAX_SAFE_INTEGER,
  retainedBytes: retainedBytesOverride = null,
  reserveForStart = true,
} = {}) {
  const maximum = Math.max(1, Math.floor(Number(limit) || 1));
  const protectedSet = new Set(protectedKeys ?? []);
  const retained = (Array.isArray(entries) ? entries : [])
    .filter((entry) => entry?.key != null)
    .map((entry) => ({
      key: entry.key,
      bytes: Math.max(0, Math.floor(Number(entry.bytes) || 0)),
    }));
  let retainedBytes = retainedBytesOverride === null
    ? retained.reduce((sum, entry) => sum + entry.bytes, 0)
    : Math.max(0, Math.floor(Number(retainedBytesOverride) || 0));
  const evictKeys = [];
  const targetCount = reserveForStart ? maximum - 1 : maximum;
  while (retained.length > targetCount) {
    const index = retained.findIndex((entry) => !protectedSet.has(entry.key));
    if (index < 0) break;
    const [evicted] = retained.splice(index, 1);
    retainedBytes -= evicted.bytes;
    evictKeys.push(evicted.key);
  }
  return {
    evictKeys,
    retainedBytes,
    retainedCount: retained.length,
    allowStart: retained.length < maximum,
  };
}

export const FOREGROUND_ADMISSION_RETRY_LIMIT = 3;

/// All 503 responses retain the legacy bounded retry behavior. Named admission
/// congestion gets additional retries only while a display member still needs it.
export function pageRequestIsTransientlyBusy(status) {
  return Number(status) === 503;
}

export function pageRequestIsDemandCongestion(status, errorCode) {
  return Number(status) === 503 &&
    ["ipc_busy", "admission_busy", "raw_busy"].includes(errorCode);
}

/// A displayed page must not fail because the server was momentarily full. Honour
/// Retry-After when the server sends one, otherwise back off from a short delay.
export function pageAdmissionRetryDelayMs(retryAfterMs, attempt = 0) {
  const advertised = Number(retryAfterMs);
  const step = Math.max(0, Math.floor(Number(attempt) || 0));
  const base = Number.isFinite(advertised) && advertised > 0
    ? advertised
    : 250 * 2 ** step;
  return Math.max(100, Math.min(2000, Math.floor(base)));
}

export function pagePrefetchStartCount(activeCount, pendingCount, concurrencyLimit) {
  const limit = Math.max(1, Math.floor(Number(concurrencyLimit) || 1));
  const active = Math.max(0, Math.floor(Number(activeCount) || 0));
  const pending = Math.max(0, Math.floor(Number(pendingCount) || 0));
  return Math.min(pending, Math.max(0, limit - active));
}

/// admission busy is a temporary capacity observation, not invalidation of the plan.
/// Keep the page at its planned position: pump() consumes the plan in order, so an
/// in-flight request is always nearer than anything still pending. Demoting it behind
/// the rest leaves a hole exactly where the reader is about to look, while every
/// farther page fills in. The retry delay, not the queue order, is what paces it.
export function pagePrefetchFailurePlan({
  pendingRequests = [],
  failedRequest = null,
  status = 0,
  errorCode = "",
} = {}) {
  const pending = Array.isArray(pendingRequests) ? pendingRequests.slice() : [];
  const retry = Boolean(
    pageRequestIsTransientlyBusy(status) && failedRequest
  );
  if (!retry) return { retry: false, pendingRequests: pending };
  const failedKey = failedRequest.cacheKey;
  const retained = pending.filter((request) => request?.cacheKey !== failedKey);
  retained.unshift(failedRequest);
  return { retry: true, pendingRequests: retained };
}

export function pagePrefetchPlan({
  visibleIndexes,
  itemCount,
  direction,
  ahead = 3,
  behind = 1,
}) {
  const count = Math.max(0, Math.floor(Number(itemCount) || 0));
  const visible = [...new Set((visibleIndexes ?? [])
    .map((value) => Math.floor(Number(value)))
    .filter((value) => Number.isInteger(value) && value >= 0 && value < count))]
    .sort((left, right) => left - right);
  if (!visible.length) return [];
  const step = Number(direction) < 0 ? -1 : 1;
  const forwardEdge = step > 0 ? visible[visible.length - 1] : visible[0];
  const backwardEdge = step > 0 ? visible[0] : visible[visible.length - 1];
  const result = [];
  const push = (index) => {
    if (index >= 0 && index < count && !visible.includes(index) && !result.includes(index)) {
      result.push(index);
    }
  };
  for (let offset = 1; offset <= Math.max(0, Math.floor(Number(ahead) || 0)); offset += 1) {
    push(forwardEdge + step * offset);
  }
  for (let offset = 1; offset <= Math.max(0, Math.floor(Number(behind) || 0)); offset += 1) {
    push(backwardEdge - step * offset);
  }
  return result;
}

export const PAGE_DECODE_AHEAD_UNIT_RADIUS = 2;

/// Decoded images are retained by display unit rather than page. A spread is
/// therefore one slot in this fixed window even though it contains two images.
export function pageDecodeAheadUnitIndexes({
  currentIndex,
  unitCount,
  radius = PAGE_DECODE_AHEAD_UNIT_RADIUS,
} = {}) {
  const count = Math.max(0, Math.floor(Number(unitCount) || 0));
  const current = Math.floor(Number(currentIndex));
  if (!Number.isInteger(current) || current < 0 || current >= count) return [];
  const distance = Math.max(0, Math.floor(Number(radius) || 0));
  const first = Math.max(0, current - distance);
  const last = Math.min(count - 1, current + distance);
  return Array.from({ length: last - first + 1 }, (_, offset) => first + offset);
}

/// HUD の左右は最後に動いた方向ではなく、現在ページとの位置関係で固定する。
/// 左側は現在より前の index を遠い順、右側は後の index を近い順に並べる。
/// page group の index 自体が読書順なので、RTL でもこれから読む側は右に残る。
export function pagePrefetchHudPlan({
  visibleIndexes,
  itemCount,
  ahead = 3,
  behind = 1,
}) {
  const aheadIndexes = pagePrefetchPlan({
    visibleIndexes,
    itemCount,
    direction: 1,
    ahead,
    behind: 0,
  });
  const behindNearToFar = pagePrefetchPlan({
    visibleIndexes,
    itemCount,
    direction: -1,
    ahead: behind,
    behind: 0,
  });
  return {
    behindIndexes: behindNearToFar.reverse(),
    aheadIndexes,
  };
}

export function pagePrefetchIndicatorSummary({ behind = [], ahead = [] } = {}) {
  const normalize = (values) => (Array.isArray(values) ? values : []).map((value) =>
    value === "ready" || value === "active" ? value : "missing"
  );
  const normalizedBehind = normalize(behind);
  const normalizedAhead = normalize(ahead);
  const statuses = [...normalizedBehind, ...normalizedAhead];
  const readyCount = statuses.filter((status) => status === "ready").length;
  const activeCount = statuses.filter((status) => status === "active").length;
  const missingCount = statuses.length - readyCount - activeCount;
  return {
    behind: normalizedBehind,
    ahead: normalizedAhead,
    readyCount,
    activeCount,
    missingCount,
    accessibleLabel:
      `先読み: 取得済み ${readyCount} / 取得中 ${activeCount} / 未取得 ${missingCount}`,
  };
}

const VIEWER_PAGE_DISPLAY_OUTCOMES = new Set(["applied", "not_applied"]);
const VIEWER_PAGE_DISPLAY_REASONS = new Set([
  "dom_committed",
  "pending_superseded",
  "queue_cleared",
  "load_sequence_mismatch",
  "abort",
  "page_identity_mismatch",
  "remote_state_generation_unattested",
  "remote_state_generation_mismatch",
  "remote_session_unattested",
  "fetch_failed",
  "decode_failed",
  "apply_failed",
]);

function boundedPageNumbers(values) {
  return [...new Set((Array.isArray(values) ? values : [])
    .map((value) => Math.floor(Number(value)))
    .filter((value) => Number.isInteger(value) && value > 0 && value <= 1_000_000))]
    .slice(0, MAX_VIEWER_VISIBLE_PAGES);
}

function boundedImageIds(values) {
  return [...new Set((Array.isArray(values) ? values : [])
    .map((value) => String(value ?? ""))
    .filter((value) => /^[A-Za-z0-9_-]{1,64}$/.test(value)))]
    .slice(0, MAX_VIEWER_VISIBLE_PAGES);
}

/// Build the content-free event at the request/seek/DOM-application boundary.
/// Paths, addresses and session capabilities are deliberately not accepted.
export function viewerPageDisplayHistoryEvent({
  outcome,
  reason,
  requestedGroupIndex,
  requestedPageNumbers,
  seekGroupIndex,
  seekPageLabel,
  candidateImageIds = [],
  appliedImageIds = [],
} = {}) {
  const normalizedOutcome = VIEWER_PAGE_DISPLAY_OUTCOMES.has(outcome)
    ? outcome
    : "not_applied";
  const normalizedReason = VIEWER_PAGE_DISPLAY_REASONS.has(reason)
    ? reason
    : "apply_failed";
  const requested = Math.max(0, Math.floor(Number(requestedGroupIndex) || 0));
  const seek = Math.max(0, Math.floor(Number(seekGroupIndex) || 0));
  const label = String(seekPageLabel ?? "");
  const safeLabel = /^[0-9][0-9, /-]{0,63}$/.test(label) ? label : "";
  const candidates = boundedImageIds(candidateImageIds);
  const applied = normalizedOutcome === "applied"
    ? boundedImageIds(appliedImageIds)
    : [];
  return {
    type: "page_display",
    outcome: normalizedOutcome,
    reason: normalizedReason,
    requested_group_index: requested,
    requested_page_numbers: boundedPageNumbers(requestedPageNumbers),
    seek_group_index: seek,
    seek_page_label: safeLabel,
    candidate_image_ids: candidates,
    applied_image_ids: applied,
  };
}

export function shouldShowLoadingIndicator(
  pending,
  elapsedMs,
  thresholdMs = 225
) {
  return Boolean(pending) &&
    Number(elapsedMs) >= Math.max(0, Number(thresholdMs) || 0);
}

export const SESSION_OWNER_BADGE_ACTIVE_MS = 3000;

/// 「自分が操作している」は既定の状態で、出し続けても何も伝えない。所有権が変わった
/// 直後だけ知らせ、他端末が握っている間は出したままにする。常時表示をやめるので、
/// バッジが無い = 自分が操作できる、になる。
export function sessionOwnerBadgeTransition(previousOwner, owner) {
  if (previousOwner === owner) return { action: "unchanged" };
  if (owner === null || owner === undefined) return { action: "hide" };
  if (owner !== "active") return { action: "show", autoHideMs: 0 };
  return { action: "show", autoHideMs: SESSION_OWNER_BADGE_ACTIVE_MS };
}

export function sessionOwnerBadge(status) {
  if (status === "other_device") {
    return {
      owner: "other_device",
      label: "別の端末が操作中",
    };
  }
  return { owner: "active", label: "操作中" };
}

/// ピンチ中の倍率とパン。指の間に挟んだ点が指の間に留まるようにする。
///
/// 変換は `translate(pan) scale(s)` で原点は中央なので、内容の点 u は
/// `v = origin + pan + s * u` の位置に出る。開始時に指の中心にあった点を今の指の中心へ
/// 持ってくると `pan = center - origin - (s / s0) * (startCenter - origin - startPan)`。
/// 倍率の比を掛けないと、倍率が変わった分だけ内容がずれる。縮小では画面外まで飛ぶ。
export function pinchTransformDecision({
  startScale,
  startPanX,
  startPanY,
  startCenterX,
  startCenterY,
  originX,
  originY,
  centerX,
  centerY,
  ratio,
  minScale = VIEWER_MIN_SCALE,
  maxScale = VIEWER_MAX_SCALE,
}) {
  const from = Math.max(minScale, Number(startScale) || 1);
  const scale = Math.min(
    maxScale,
    Math.max(minScale, from * (Number(ratio) || 1))
  );
  // clamp 後の倍率で補正する。clamp 前の比で補正すると、上限や下限に張り付いた後も
  // パンだけが動き続けて内容が逃げていく。
  const applied = scale / from;
  return {
    scale,
    panX:
      (Number(centerX) || 0) -
      (Number(originX) || 0) -
      applied *
        ((Number(startCenterX) || 0) - (Number(originX) || 0) - (Number(startPanX) || 0)),
    panY:
      (Number(centerY) || 0) -
      (Number(originY) || 0) -
      applied *
        ((Number(startCenterY) || 0) - (Number(originY) || 0) - (Number(startPanY) || 0)),
  };
}

export function reduceViewerTransform(current, requested) {
  let scale = current.scale;
  let panX = current.panX;
  let panY = current.panY;
  if (requested.name === CommandName.ZOOM_IN) {
    scale = Math.min(VIEWER_MAX_SCALE, scale * 1.2);
  } else if (requested.name === CommandName.ZOOM_OUT) {
    scale = Math.max(VIEWER_MIN_SCALE, scale / 1.2);
  } else if (requested.name === CommandName.ZOOM_RESET) {
    return { scale: 1, panX: 0, panY: 0 };
  } else if (requested.name === CommandName.SET_TRANSFORM) {
    scale = Math.max(VIEWER_MIN_SCALE, Math.min(VIEWER_MAX_SCALE, requested.payload.scale));
    panX = requested.payload.panX;
    panY = requested.payload.panY;
  } else if (requested.name === CommandName.PAN_BY) {
    panX += requested.payload.dx;
    panY += requested.payload.dy;
  } else {
    return null;
  }
  // 1 付近まで戻したときに、わずかな倍率とパンが残らないようにする。1 未満は利用者が
  // 意図して縮小した値なので戻さない。ここで一律に戻していたため、原寸のように内容が
  // 画面より大きい状態から全体を見ようとしても縮小できなかった。
  if (scale >= 1 && scale <= 1.01) return { scale: 1, panX: 0, panY: 0 };
  return { scale, panX, panY };
}

export function gridIndexForCommand({ current, count, columns, pageRows, name }) {
  if (count <= 0) return -1;
  const safeCurrent = Math.max(0, Math.min(count - 1, current));
  const columnCount = Math.max(1, columns);
  const rows = Math.max(1, pageRows);
  const deltas = {
    [CommandName.GRID_LEFT]: -1,
    [CommandName.GRID_RIGHT]: 1,
    [CommandName.GRID_UP]: -columnCount,
    [CommandName.GRID_DOWN]: columnCount,
    [CommandName.GRID_PAGE_PREV]: -columnCount * rows,
    [CommandName.GRID_PAGE_NEXT]: columnCount * rows,
  };
  if (name === CommandName.GRID_FIRST) return 0;
  if (name === CommandName.GRID_LAST) return count - 1;
  const delta = deltas[name];
  if (delta === undefined) return safeCurrent;
  return Math.max(0, Math.min(count - 1, safeCurrent + delta));
}
