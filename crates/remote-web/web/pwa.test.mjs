import test from "node:test";
import assert from "node:assert/strict";
import { readFile as readFileRaw } from "node:fs/promises";
import { runInNewContext } from "node:vm";

// 検査は原文の構造を見るので、行末の違いで結果が変わってはいけない。
// 作業コピーの行末は core.autocrlf と書き手の都合で LF にも CRLF にもなる。
const readFile = async (url, encoding) => {
  const contents = await readFileRaw(url, encoding);
  return typeof contents === "string"
    ? contents.split("\r\n").join("\n")
    : contents;
};

const here = new URL("./", import.meta.url);

async function loadServiceWorker({ fetchImpl, cachedResponse }) {
  const listeners = new Map();
  const worker = await readFile(new URL("service-worker.js", here), "utf8");
  runInNewContext(worker, {
    self: {
      addEventListener(type, listener) {
        listeners.set(type, listener);
      },
      skipWaiting: async () => {},
      clients: { claim: async () => {} },
    },
    caches: {
      open: async () => ({ add: async () => {} }),
      keys: async () => [],
      delete: async () => true,
      match: async () => cachedResponse,
    },
    fetch: fetchImpl,
    Request,
    Response,
  });
  return listeners;
}

test("manifest describes the standalone shell and every supplied icon", async () => {
  const manifest = JSON.parse(
    await readFile(new URL("manifest.webmanifest", here), "utf8")
  );
  assert.equal(manifest.name, "mIV Remote");
  assert.ok(manifest.short_name);
  assert.equal(manifest.display, "standalone");
  assert.equal(manifest.start_url, "./");
  assert.equal(manifest.scope, "./");
  assert.equal(manifest.background_color, "#111318");
  assert.equal(manifest.theme_color, "#111318");

  const expected = new Map([
    ["icons/icon-192.png", [192, "any"]],
    ["icons/icon-512.png", [512, "any"]],
    ["icons/maskable-192.png", [192, "maskable"]],
    ["icons/maskable-512.png", [512, "maskable"]],
  ]);
  assert.equal(manifest.icons.length, expected.size);
  for (const icon of manifest.icons) {
    const [size, purpose] = expected.get(icon.src) ?? [];
    assert.ok(size, `unexpected manifest icon: ${icon.src}`);
    assert.equal(icon.sizes, `${size}x${size}`);
    assert.equal(icon.type, "image/png");
    assert.equal(icon.purpose, purpose);
    assert.deepEqual(await pngDimensions(icon.src), [size, size]);
  }
  assert.deepEqual(await pngDimensions("icons/icon-180.png"), [180, 180]);
});

test("HTML advertises the PWA and iOS standalone metadata", async () => {
  const html = await readFile(new URL("index.html", here), "utf8");
  assert.match(html, /name="viewport"[^>]*viewport-fit=cover/);
  assert.match(html, /name="apple-mobile-web-app-capable" content="yes"/);
  assert.match(
    html,
    /name="apple-mobile-web-app-status-bar-style" content="black-translucent"/
  );
  assert.match(html, /rel="manifest" href="\/manifest\.webmanifest"/);
  assert.match(
    html,
    /rel="apple-touch-icon" sizes="180x180" href="\/icons\/icon-180\.png"/
  );
  assert.match(
    html,
    /name="miv-remote-asset-token" content="__MIV_REMOTE_ASSET_TOKEN__"/
  );
});

test("the shell registers a root-scoped service worker without script caching", async () => {
  const app = await readFile(new URL("app.js", here), "utf8");
  assert.match(
    app,
    /navigator\.serviceWorker\s*\.register\("\/service-worker\.js",\s*\{\s*scope:\s*"\/",\s*updateViaCache:\s*"none"\s*\}\)/
  );
});

test("legacy image URLs include the remote state generation", async () => {
  const app = await readFile(new URL("app.js", here), "utf8");
  const imageRequest = app.slice(
    app.indexOf("function imageRequest("),
    app.indexOf("\nfunction imageInfo(")
  );
  const imageInfo = app.slice(
    app.indexOf("function imageInfo("),
    app.indexOf("\nfunction mediaImageInfoKey(")
  );

  assert.match(
    imageRequest,
    /apiUrl\("\/api\/image",\s*\{[\s\S]*generation:\s*remoteStateGeneration/
  );
  assert.match(imageRequest, /\n\s*remoteStateGeneration,\s*\n\s*width:/);
  assert.match(
    imageInfo,
    /apiJson\("\/api\/image-info",\s*\{[\s\S]*generation:\s*state\.remoteStateGeneration/
  );
});

test("the service worker only falls back for failed page navigations", async () => {
  const worker = await readFile(new URL("service-worker.js", here), "utf8");
  assert.match(worker, /request\.method !== "GET" \|\| request\.mode !== "navigate"/);
  assert.match(
    worker,
    /fetch\(request\)[\s\S]*response\.status < 500[\s\S]*offlineNavigation/
  );
  assert.match(worker, /\.catch\(\(\) => offlineNavigation\(\)\)/);
});

test("API requests bypass the worker while a 502 navigation uses the cached guide", async () => {
  let networkCalls = 0;
  const listeners = await loadServiceWorker({
    fetchImpl: async () => {
      networkCalls += 1;
      return new Response("", { status: 502 });
    },
    cachedResponse: new Response("<h1>cached guide</h1>", {
      headers: { "Content-Type": "text/html; charset=utf-8" },
    }),
  });
  const onFetch = listeners.get("fetch");

  let apiIntercepted = false;
  onFetch({
    request: { method: "GET", mode: "cors", url: "https://example.test/api/page" },
    respondWith() {
      apiIntercepted = true;
    },
  });
  assert.equal(apiIntercepted, false);
  assert.equal(networkCalls, 0);

  let navigationResponse;
  onFetch({
    request: { method: "GET", mode: "navigate", url: "https://example.test/" },
    respondWith(response) {
      navigationResponse = response;
    },
  });
  assert.equal(await (await navigationResponse).text(), "<h1>cached guide</h1>");
  assert.equal(networkCalls, 1);
});

test("successful navigations always return the current network response", async () => {
  const listeners = await loadServiceWorker({
    fetchImpl: async () => new Response("<h1>fresh shell</h1>"),
    cachedResponse: new Response("<h1>cached guide</h1>"),
  });
  let navigationResponse;
  listeners.get("fetch")({
    request: { method: "GET", mode: "navigate", url: "https://example.test/" },
    respondWith(response) {
      navigationResponse = response;
    },
  });
  assert.equal(await (await navigationResponse).text(), "<h1>fresh shell</h1>");
});

test("the offline cache contains only the static connection guide", async () => {
  const worker = await readFile(new URL("service-worker.js", here), "utf8");
  assert.match(worker, /const OFFLINE_URL = "\/offline\.html"/);
  assert.match(
    worker,
    /cache\.add\(new Request\(OFFLINE_URL, \{ cache: "reload" \}\)\)/
  );
  assert.doesNotMatch(worker, /cache\.put|addAll/);
  assert.doesNotMatch(worker, /\/api\/|\/app\.js|\/styles\.css|\/icons\/|thumbnail/);
});

test("the offline guide is standalone, actionable, and uses the manifest background", async () => {
  const html = await readFile(new URL("offline.html", here), "utf8");
  assert.match(html, /mIV に接続できません/);
  assert.match(html, /PC で mIV が起動していること/);
  assert.match(html, /リモート接続が有効/);
  assert.match(html, /href="\/">もう一度試す/);
  assert.match(html, /background:\s*#111318/);
  assert.doesNotMatch(html, /service worker|502|プロキシ|ポート|IPC/i);
});

test("the hidden attribute always overrides component display rules", async () => {
  const css = await readFile(new URL("styles.css", here), "utf8");
  assert.match(
    css,
    /(?:^|\n)\[hidden\]\s*\{[^}]*display:\s*none\s*!important\s*;/
  );
});

test("update banner resolves viewport width before laying out text and buttons", async () => {
  const css = await readFile(new URL("styles.css", here), "utf8");
  const banner = css.match(/\.app-update-banner\s*\{([^}]*)\}/)?.[1] ?? "";
  assert.match(banner, /left:\s*max\(16px,\s*env\(safe-area-inset-left/);
  assert.match(banner, /right:\s*max\(16px,\s*env\(safe-area-inset-right/);
  assert.match(banner, /flex-wrap:\s*wrap/);
  assert.match(banner, /justify-content:\s*center/);
  assert.doesNotMatch(banner, /left:\s*50%|translateX\(-50%\)/);
  assert.match(
    css,
    /\.app-update-banner\s*>\s*span\s*\{[^}]*flex:\s*1\s+1\s+16ch;[^}]*min-width:\s*0;/
  );
  assert.match(css, /\.app-update-banner button\s*\{[^}]*flex:\s*none;/);
  assert.match(css, /\.viewer-boundary-message\s*\{[^}]*width:\s*max-content;/);
});

test("adjustment ranges keep normalized handles and expose their actual values", async () => {
  const app = await readFile(new URL("app.js", here), "utf8");
  assert.match(app, /input\.min\s*=\s*"0";\s*input\.max\s*=\s*"1";\s*input\.step\s*=\s*"any";/);
  assert.match(app, /input\.setAttribute\("aria-valuemin",\s*String\(min\)\)/);
  assert.match(app, /input\.setAttribute\("aria-valuemax",\s*String\(max\)\)/);
  assert.match(app, /control\.input\.setAttribute\("aria-valuenow",\s*String\(value\)\)/);
  assert.match(app, /control\.input\.setAttribute\("aria-valuetext",\s*valueText\)/);
});

test("session epoch removes page preflight and repeated active acquisition", async () => {
  const app = await readFile(new URL("app.js", here), "utf8");
  assert.doesNotMatch(app, /["']\/api\/remote-state["']/);
  assert.match(
    app,
    /decision === "use_current" && state\.remoteSessionId\) return true/
  );
  assert.match(
    app,
    /acquireRemoteSession[\s\S]*applyRemoteStateGeneration\(result\.remote_state_generation,\s*\{\s*reloadViewer:\s*true\s*\}\)/
  );
  assert.match(
    app,
    /pingRemoteSession[\s\S]*applyRemoteStateGeneration\(result\.remote_state_generation,\s*\{\s*reloadViewer:\s*true\s*\}\)/
  );
  assert.match(app, /commitSeekGroup[\s\S]*acquireRemoteSession\(reason\)/);
  assert.match(app, /for \(let attempt = 0; ; attempt \+= 1\)/);
  assert.doesNotMatch(app, /attempt < 80/);
  assert.match(
    app,
    /function applyRemoteSessionId[\s\S]*invalidateViewerPendingLoad\(state\.viewer\)/
  );
  assert.doesNotMatch(app, /state\.viewer\?\.invalidatePendingLoad\(\)/);
});

test("remote session acquisition refreshes the canonical home data coordinator", async () => {
  const app = await readFile(new URL("app.js", here), "utf8");
  assert.match(
    app,
    /enterAuthenticatedApp[\s\S]*await remoteHomeDataRefreshCoordinator\.loadInitial\(\)/
  );
  const sessionBody = app.match(
    /function applyRemoteSessionId[\s\S]*?\n}\n\nconst APP_UPDATE_POLL_INTERVAL_MS/
  )?.[0] ?? "";
  const generationBody = app.match(
    /function applyRemoteStateGeneration[\s\S]*?\n}\n\nfunction setRemoteSessionStatus/
  )?.[0] ?? "";
  assert.match(
    sessionBody,
    /if \(next\)[\s\S]*refreshHomeData\(\)/
  );
  assert.doesNotMatch(generationBody, /remoteHomeDataRefreshCoordinator|\/api\/home/);
});

test("the running app version comes from the shell and acquisition can reload only once", async () => {
  const app = await readFile(new URL("app.js", here), "utf8");
  assert.match(
    app,
    /querySelector\('meta\[name="miv-remote-asset-token"\]'\)\?\.content/
  );
  assert.match(
    app,
    /reconcileAppVersionAfterSessionAcquire\(result\.asset_token\)/
  );
  assert.match(
    app,
    /sessionStorage\?\.setItem\(APP_UPDATE_RELOAD_ATTEMPT_KEY,[\s\S]*sessionStorage\?\.getItem\(APP_UPDATE_RELOAD_ATTEMPT_KEY\) === attempt/
  );
});

test("critical telemetry is submitted before session-transition UI side effects", async () => {
  const app = await readFile(new URL("app.js", here), "utf8");
  // 関数本体だけを取り出す。閉じ括弧が桁 0 に来るのは top-level 関数の終端だけ。
  // 後ろに続く宣言を目印にすると、その宣言を足しただけでこの検査が空振りする。
  const statusOwner = app.match(
    /function setRemoteSessionStatus[\s\S]*?\n}\n/
  )?.[0] ?? "";
  assert.match(statusOwner, /remoteSessionTransitionTelemetry\(/);
  assert.match(statusOwner, /if \(transitionEvent\) enqueueTelemetry\(transitionEvent\)/);
  assert.ok(
    statusOwner.indexOf("enqueueTelemetry(transitionEvent)") <
      statusOwner.indexOf("applyRemoteSessionId"),
    "the transition beacon must be queued before cache/viewer invalidation can throw"
  );
  assert.ok(
    statusOwner.indexOf("enqueueTelemetry(transitionEvent)") <
      statusOwner.indexOf('document.querySelector("#remote-session-status")'),
    "the transition beacon must be queued before modal rendering can throw"
  );
  assert.match(
    app,
    /telemetryDeliveryMode\(stampedEvent\) === "immediate"[\s\S]*sendImmediateTelemetry\(stampedEvent\)/
  );
  assert.match(app, /navigator\.sendBeacon\([\s\S]*"\/api\/telemetry"/);
  assert.match(app, /client_event_sequence:\s*telemetryState\.nextSequence\+\+/);
  assert.match(app, /observer:\s*"ping"/);
  assert.match(app, /observer:\s*"acquire"/);
  assert.match(app, /path === "\/api\/video\/state"\) return "video_poll"/);
});

test("prefetch retention is count-only and every eviction is queued as telemetry", async () => {
  const app = await readFile(new URL("app.js", here), "utf8");
  const core = await readFile(new URL("command-core.mjs", here), "utf8");
  const cacheBody = app.match(
    /export class PageResourceCache[\s\S]*?export class PageDemandAdapter/
  )?.[0] ?? "";
  assert.doesNotMatch(core, /pagePrefetchBudgetAllowsStart|pageResourceCacheBudget/);
  assert.doesNotMatch(cacheBody, /byteLimit|pagePrefetchBudgetAllowsStart/);
  assert.match(cacheBody, /retainedBytes:\s*this\.readyBytes/);
  assert.match(
    app,
    /configuredAhead:\s*state\.localSettings\.prefetchAhead[\s\S]*ahead:\s*effectiveWindow\.ahead[\s\S]*pageResourceCache\.setLimit\([\s\S]*pagePrefetchResourceLimit\(group, requestPlans, effectiveWindow\)/
  );
  assert.match(
    app,
    /pagePrefetchContextIdentity !== nextPrefetchContextIdentity[\s\S]*pagePrefetchMovedSinceOpen = false/
  );
  assert.match(app, /if \(transition\.moved\) state\.pagePrefetchMovedSinceOpen = true/);
  assert.match(
    app,
    /type === "evict"[\s\S]*enqueueTelemetry\(\{[\s\S]*type: "page_resource_eviction"[\s\S]*retained_count:[\s\S]*retained_bytes:/
  );
  assert.match(app, /"先読み枚数"/);
  assert.match(app, /大きすぎるとブラウザが落ちることがあります/);
});

test("decode-ahead starts only after a committed display and records reuse", async () => {
  const app = await readFile(new URL("app.js", here), "utf8");
  assert.match(
    app,
    /function queuePageDecodeAhead\(\)[\s\S]*viewer\.pageLoadBusy[\s\S]*viewerHasCommittedDecodedUnit\(viewer\)/
  );
  assert.match(
    app,
    /schedulePagePrefetch\(viewer\)\.catch[\s\S]*queuePageDecodeAhead\(\)[\s\S]*return VIEWER_GROUP_LOAD_APPLIED/
  );
  assert.match(
    app,
    /pageResourceCache\.peek\(request\.cacheKey\)[\s\S]*markUnavailable\(plan\.key, "bytes_missing"\)/
  );
  assert.match(
    app,
    /tryAcquire\([\s\S]*decode_ahead_reused:[\s\S]*decode_ahead_reason:[\s\S]*decoded_unit_count:/
  );
  assert.match(
    app,
    /type: "page_decode_ahead_display"[\s\S]*tap_to_display_ms:[\s\S]*retained_unit_count:/
  );
});

test("cover supplements stay in presentation loading while navigation drives seek and prefetch", async () => {
  const app = await readFile(new URL("app.js", here), "utf8");
  assert.doesNotMatch(app, /pageRenderContextForEntry/);
  assert.match(
    app,
    /function setContainerPageGroups[\s\S]*state\.seekPageGroups = state\.pageGroups\.map\(\(group\) =>\s*pageGroupNavigationEntries\(group\)/
  );
  assert.match(
    app,
    /function normalizeContainerPageGroups[\s\S]*navigationEntries[\s\S]*normalizePagePresentationSlots/
  );
  assert.match(
    app,
    /async function schedulePagePrefetch[\s\S]*visibleIndexes = pageGroupNavigationEntries\(group\)[\s\S]*presentationSlots\.map\([\s\S]*renderContext: pageRenderContextForSlot\(targetGroup, pageIndex\)/
  );
  assert.match(
    app,
    /const targetGroups = pagePrefetchTargetGroups\([\s\S]*Promise\.all\([\s\S]*targetGroups\.map\(async/
  );
  assert.match(
    app,
    /behindKeys: pagePrefetchRequestKeys\(hudPlan\.behindIndexes, requestPlans\)[\s\S]*aheadKeys: pagePrefetchRequestKeys\(hudPlan\.aheadIndexes, requestPlans\)/
  );
  assert.match(
    app,
    /async function updateViewerImage[\s\S]*presentationSlots = pageGroupPresentationSlots\(group\)[\s\S]*pageDemandAdapter\.openDisplay\([\s\S]*requests: pages\.map/
  );
  const apply = app.slice(
    app.indexOf("function applyContainerData("),
    app.indexOf("export function containerInitialImageIndex(")
  );
  assert.ok(
    apply.indexOf("normalizeContainerPageGroups(") <
      apply.indexOf("state.container =")
  );
});

test("video health HUD and persistent debug-tier warning stay wired", async () => {
  const app = await readFile(new URL("app.js", here), "utf8");
  const css = await readFile(new URL("styles.css", here), "utf8");
  assert.match(app, /publishVideoHealth:[\s\S]*hudState\.video = snapshot/);
  assert.match(app, /buffer_ahead_secs/);
  assert.match(app, /dropped_video_frames/);
  assert.match(app, /詳細記録 ON/);
  // 押したら閉じる。設定はメニューから開く。
  assert.match(app, /hudElement\.addEventListener\("click"[\s\S]{0,120}hudState\.dismissed = true/);
  assert.match(css, /#telemetry-hud\[data-telemetry-tier="debug"\]/);
  assert.match(app, /dataset\.viewerKind = video \? "video" : "default"/);
  assert.match(css, /#telemetry-hud\[data-viewer-kind="video"\][\s\S]*bottom:/);
  assert.match(app, /pageDemandAdapter\.statusForKeys\(plan\.behindKeys\)/);
  assert.match(app, /setAttribute\("aria-label", summary\.accessibleLabel\)/);
  assert.match(app, /hudElement\.setAttribute\([\s\S]*prefetch\?\.title/);
  assert.match(css, /\.page-prefetch-dot-ready[\s\S]*#43d17b/);
  assert.match(css, /\.page-prefetch-dot-active[\s\S]*#ffd45a/);
  assert.match(css, /\.page-prefetch-dot-missing[\s\S]*#05070a/);
  assert.match(css, /\.telemetry-hud-header\s*\{[^}]*flex-wrap:\s*wrap/);
  assert.match(css, /\.page-prefetch-indicator\s*\{[^}]*max-width:\s*100%/);
});

test("colorize controls use the adjustment preview and commit path without losing custom points", async () => {
  const app = await readFile(new URL("app.js", here), "utf8");
  assert.match(app, /normalizeRemoteColorizeParams\(source\.colorize\)/);
  assert.match(app, /control_points:\s*pointSource\.map/);
  assert.match(app, /this\.addColorizeSlider\([\s\S]*"mono_tolerance"/);
  assert.match(app, /this\.addColorizeSlider\([\s\S]*"density_normalization_strength"/);
  assert.match(app, /this\.addColorizeSlider\([\s\S]*"luminance_weight"/);
  assert.match(app, /this\.addColorizeSlider\([\s\S]*"tone_radius"/);
  assert.match(app, /this\.addColorizeSlider\([\s\S]*"tone_strength"/);
  assert.match(
    app,
    /"tone_strength",\s*"トーン密度の強さ",\s*0,\s*100,\s*1,\s*\(\) => this\.values\.colorize\.tone_method !== "off"/
  );
  assert.match(app, /adjustmentPreview:\s*\{\s*scope:\s*job\.scope,\s*values:\s*job\.values\s*\}/);
  assert.match(app, /kind:\s*"set_adjustment"[\s\S]*values:\s*normalizeRemoteAdjustmentValues/);
  assert.doesNotMatch(app, /readOnly\.colorize_enabled/);
});

test("safe areas protect portrait bars and landscape side controls", async () => {
  const css = await readFile(new URL("styles.css", here), "utf8");
  const app = await readFile(new URL("app.js", here), "utf8");
  assert.match(css, /\.topbar[\s\S]*safe-area-inset-top[\s\S]*safe-area-inset-right[\s\S]*safe-area-inset-left/);
  assert.match(css, /\.page-content[\s\S]*safe-area-inset-top[\s\S]*safe-area-inset-right[\s\S]*safe-area-inset-bottom[\s\S]*safe-area-inset-left/);
  assert.match(css, /\.viewer-ui[\s\S]*safe-area-inset-right[\s\S]*safe-area-inset-left/);
  assert.match(css, /\.viewer-ui\.top[\s\S]*safe-area-inset-top/);
  assert.match(css, /\.viewer-ui\.bottom[\s\S]*safe-area-inset-bottom/);
  assert.match(css, /\.viewer-seek[\s\S]*safe-area-inset-left[\s\S]*safe-area-inset-right/);
  assert.match(css, /\.command-menu[\s\S]*safe-area-inset-right[\s\S]*safe-area-inset-bottom[\s\S]*safe-area-inset-left/);
  assert.match(css, /\.virtual-window[\s\S]*safe-area-inset-right[\s\S]*safe-area-inset-left/);
  assert.match(app, /--grid-inline-inset/);
  assert.doesNotMatch(app, /windowElement\.style\.(?:left|right)\s*=/);
  assert.doesNotMatch(css, /\.screen > \.topbar > :not\(\.menu-trigger\)/);
});

test("search and tags keep flexible home tabs and iOS-safe text input sizing", async () => {
  const css = await readFile(new URL("styles.css", here), "utf8");
  assert.match(
    css,
    /\.home-tabs\s*\{[^}]*grid-template-columns:\s*repeat\(auto-fit,\s*minmax\(56px,\s*1fr\)\)/
  );
  assert.match(
    css,
    /\.favorite-search-input,[\s\S]*\.tag-kind-select\s*\{[^}]*font-size:\s*16px/
  );
  assert.match(css, /\.tag-filter-input/);
});

test("still-image panel reserves the agreed viewport while its transparent shield owns input", async () => {
  const css = await readFile(new URL("styles.css", here), "utf8");
  const app = await readFile(new URL("app.js", here), "utf8");
  assert.match(
    css,
    /\.image-viewer\.viewer-panel-open\.viewer-panel-portrait > \.viewer-stage\s*\{[^}]*bottom:\s*50%/
  );
  assert.match(
    css,
    /\.image-viewer\.viewer-panel-open\.viewer-panel-landscape > \.viewer-stage\s*\{[^}]*left:\s*40%/
  );
  assert.match(
    css,
    /\.viewer-command-menu-layer > \.viewer-command-menu\s*\{[^}]*width:\s*100%;[^}]*height:\s*50%/
  );
  assert.match(
    css,
    /\.viewer-command-menu-layer\[data-orientation="landscape"\] > \.viewer-command-menu\s*\{[^}]*width:\s*40%;[^}]*height:\s*100%/
  );
  assert.match(
    css,
    /\.viewer-command-menu-layer > \.command-menu-scrim\s*\{[^}]*background:\s*transparent/
  );
  assert.match(
    css,
    /\.viewer-command-menu-layer\[data-motion="opening"\] > \.viewer-command-menu\s*\{[^}]*animation:\s*viewer-panel-rise-in/
  );
  assert.match(
    css,
    /@keyframes viewer-panel-rise-in\s*\{[^}]*translate3d\(0,\s*100%,\s*0\)/
  );
  assert.match(
    css,
    /\.viewer-command-menu-layer\[data-motion="closing"\] > \.viewer-command-menu\s*\{[^}]*animation:\s*viewer-panel-drop-out/
  );
  assert.match(app, /classList\.add\("viewer-command-menu-layer"\)/);
  assert.match(app, /viewerPanelTab:\s*"functions"/);
});

test("adjustment slider resets keep a stable reserved layout slot", async () => {
  const css = await readFile(new URL("styles.css", here), "utf8");
  const app = await readFile(new URL("app.js", here), "utf8");
  assert.match(
    css,
    /\.adjustment-slider-reset-slot\s*\{[^}]*width:\s*36px;[^}]*min-height:\s*36px;/
  );
  assert.match(app, /resetSlot\.append\(resetButton\)/);
  assert.match(app, /resetButton\.hidden\s*=\s*!adjustmentResetVisible/);
});

test("adjustment ranges yield vertical pan without weakening viewer gesture owners", async () => {
  const css = await readFile(new URL("styles.css", here), "utf8");
  const html = await readFile(new URL("index.html", here), "utf8");
  assert.match(
    css,
    /\.adjustment-slider-row input\[type="range"\]\s*\{[^}]*touch-action:\s*pan-y/
  );
  assert.match(css, /\.viewer-seek-input\s*\{[^}]*touch-action:\s*none/);
  assert.match(css, /\.image-viewer\s*\{[^}]*touch-action:\s*none/);
  assert.match(css, /\.viewer-stage\s*\{[^}]*touch-action:\s*none/);
  assert.match(
    css,
    /html,\s*body,\s*#app\s*\{[^}]*touch-action:\s*manipulation/
  );
  // 以前はここで maximum-scale / user-scalable を禁じ、ブラウザのピンチ拡大を残していた。
  // 2 打目の touchend を preventDefault しても iOS の拡大は止まらないことが実測で
  // 分かったため (suppressed の 46ms 後に scale 1 -> 1.03)、standalone で実際に効く
  // この指定へ切り替えた。画像のピンチ拡大はアプリが自前で持っている。利用者判断。
  assert.match(html, /content="[^"]*maximum-scale=1[^"]*"/);
  assert.match(html, /content="[^"]*user-scalable=no[^"]*"/);
  assert.match(html, /content="[^"]*viewport-fit=cover[^"]*"/);
});

test("image fit transforms only the page layer while controls stay its siblings", async () => {
  const css = await readFile(new URL("styles.css", here), "utf8");
  const app = await readFile(new URL("app.js", here), "utf8");
  assert.match(app, /viewerRoot\.append\(stage, top, bottom\)/);
  assert.match(app, /this\.pageLayer\.style\.transform\s*=/);
  assert.doesNotMatch(app, /(?:top|bottom)\.style\.transform\s*=/);
  assert.match(css, /\.viewer-ui\s*\{[^}]*position:\s*absolute/);
});

test("browser, viewer, and layout geometry are attached to image and refit events", async () => {
  const app = await readFile(new URL("app.js", here), "utf8");
  assert.match(app, /visualViewport\?\.addEventListener\?\.\("resize"/);
  assert.match(app, /visualViewportScaleTransition\(/);
  assert.match(app, /\}, 250\);/);
  assert.match(app, /precedingBrowserTapPairTelemetry\(/);
  assert.match(app, /onDecision:\s*recordBrowserDoubleTapDecision/);
  assert.match(
    app,
    /fit_mode:\s*request\.fitMode,[\s\S]*?\.\.\.viewerTransformTelemetry\(this\.scale,/
  );
  assert.match(app, /type:\s*"browser_double_tap"/);
  assert.match(app, /action:\s*"pinch_end"/);
  assert.match(app, /type:\s*"viewer_layout",[\s\S]*?action:\s*"refit"/);
  assert.match(app, /renderTrigger:\s*"viewport_resize"/);
});

test("viewer taps dispatch immediately and have no application double-tap fit path", async () => {
  const app = await readFile(new URL("app.js", here), "utf8");
  const tapBranch = app.slice(
    app.indexOf("} else if (gesture === ViewerGesture.TAP)"),
    app.indexOf("} else if (gesture === ViewerGesture.PAN)")
  );
  assert.match(tapBranch, /dispatchCommand\(viewerTapCommand\(/);
  assert.doesNotMatch(tapBranch, /setTimeout|double_tap|FIT_/);
  assert.doesNotMatch(
    app,
    /viewerTapSequence|pending_center_tap|centerTapTimer|fit_toggle_page_original|cancelPendingCenterTap/
  );
});

test("page request feedback precedes load while display position commits at replacement", async () => {
  const app = await readFile(new URL("app.js", here), "utf8");
  const navigation = app.slice(
    app.indexOf("function changeImageTo("),
    app.indexOf("async function updateViewerImage(")
  );
  assert.doesNotMatch(navigation, /setSeekState\(/);
  assert.match(navigation, /requestPageGroup/);
  assert.match(app, /viewer\.setRequestedPagePresentation/);
  assert.match(
    app,
    /this\.pageLayer\.replaceChildren\(decodedImage\);[\s\S]*?this\.commitPagePresentation\(presentation\);/
  );
  assert.match(
    app,
    /this\.pageLayer\.replaceChildren\(\.\.\.decodedImages[\s\S]*?this\.commitPagePresentation\(presentation\);/
  );
  assert.match(app, /positionSnapshot:\s*loadRequest/);

  const commitStart = app.indexOf("  commitPagePresentation(");
  const commit = app.slice(
    commitStart,
    app.indexOf("  restoreRequestedPagePresentation(", commitStart)
  );
  assert.match(
    commit,
    /const livePositionSnapshot = resolveReanchoredViewerPosition\(positionSnapshot\);/
  );
  assert.match(
    commit,
    /if \(livePositionSnapshot\) \{\s*viewerPositionOwner\.display\(livePositionSnapshot\);\s*\}/
  );
  assert.doesNotMatch(commit, /viewerPositionOwner\.display\(positionSnapshot\)/);
});

test("page position movement, history, open, and reanchor have one structural owner", async () => {
  const app = await readFile(new URL("app.js", here), "utf8");
  const owner = app.slice(
    app.indexOf("function requestPageGroup("),
    app.indexOf("let spreadWriteTail")
  );
  assert.equal((owner.match(/history\.pushState\(/g) ?? []).length, 1);

  const bookmark = app.slice(
    app.indexOf("async function openRemoteBookBookmarkTarget("),
    app.indexOf("async function flushReadingProgress(")
  );
  const seek = app.slice(
    app.indexOf("const commitSeekGroup = ("),
    app.indexOf("seekInput.addEventListener")
  );
  const navigation = app.slice(
    app.indexOf("function changeImageTo("),
    app.indexOf("export function viewerImageUpdateContextExitReason(")
  );
  for (const route of [bookmark, seek, navigation]) {
    assert.match(route, /requestPageGroup\(/);
    assert.doesNotMatch(route, /history\.pushState\(|state\.pageGroupIndex\s*=/);
  }

  assert.equal((app.match(/state\.pageGroupIndex\s*=/g) ?? []).length, 1);
  assert.match(
    app,
    /function assignOwnedPageGroupPosition\(groupIndex\) \{\s*state\.pageGroupIndex = groupIndex;\s*\}/
  );
  assert.match(app, /function renderImageViewer\([\s\S]*?openViewerPagePosition\(/);
  assert.match(app, /function setSinglePageGroups\([\s\S]*?reanchorViewerPageGroups\(/);
  assert.match(app, /function setContainerPageGroups\([\s\S]*?reanchorViewerPageGroups\(/);
  assert.doesNotMatch(app, /positionRequest/);
  assert.match(
    app,
    /async function updateViewerImage\([\s\S]*?viewerPositionOwner\.settle\(result, \{ loadRequest \}\)/
  );
  assert.match(
    app,
    /ViewerGroupLoadCompletionAction\.ROLLBACK\)[\s\S]*?commitViewerPositionRewind\(viewer, completion\)[\s\S]*?viewer\.showGroupLoadFailure\(displayedFailure\.message\)/
  );

  const convergence = app.slice(
    app.indexOf("function convergeViewerPositionAfterApplyFailure("),
    app.indexOf("function commitViewerPositionRewind(")
  );
  assert.match(convergence, /const reanchored = reanchorViewerPageGroups\(\);/);
  assert.match(
    convergence,
    /recordClientError\("viewer_position_apply_error", reason, \{\s*reason,/
  );
  const rewind = app.slice(
    app.indexOf("function commitViewerPositionRewind("),
    app.indexOf("function discardRequestedPageGroup(")
  );
  assert.match(
    rewind,
    /!applyRequestedPageGroupPosition\(rewind\.to\)[\s\S]*?convergeViewerPositionAfterApplyFailure\(\s*ViewerPositionApplyFailureReason\.REWIND,\s*rewind\.to/
  );
  assert.match(
    owner,
    /!applyRequestedPageGroupPosition\(requestedSnapshot,[\s\S]*?convergeViewerPositionAfterApplyFailure\(\s*ViewerPositionApplyFailureReason\.REQUEST,\s*requestedSnapshot/
  );
  assert.match(
    app,
    /if \(!positionSnapshot\) \{[\s\S]*?recordClientError\([\s\S]*?ViewerPositionApplyFailureReason\.OPEN,[\s\S]*?reason: ViewerPositionApplyFailureReason\.OPEN,/
  );
});

test("a thrown page load still reaches the outcome contract instead of the render error path", async () => {
  const app = await readFile(new URL("app.js", here), "utf8");
  const body = app.slice(app.indexOf("async function updateViewerImage("));
  const load = body.slice(0, body.indexOf("const completion = viewerPositionOwner.settle("));
  // loadGroup と imageInfo は例外を投げ得る。try の外に出ると呼び出し側の
  // .catch(renderError) まで飛び、位置を戻す判断が一度も行われない。
  assert.match(
    load,
    /\btry \{[\s\S]*await Promise\.all\(presentationEntries\.map\(imageInfo\)\)[\s\S]*await viewer\.loadGroup\([\s\S]*\} catch \(error\) \{[\s\S]*recordClientError\("viewer_update_error", error,/
  );
});

test("image tiles preserve portrait and landscape shape below a separate label row", async () => {
  const css = await readFile(new URL("styles.css", here), "utf8");
  const app = await readFile(new URL("app.js", here), "utf8");
  // A percentage height in the preview's implicit auto grid row resolves to auto,
  // so the image must be taken out of that row and pinned to the preview box.
  assert.match(
    css,
    /\.tile-preview img\s*\{[^}]*position:\s*absolute;[^}]*inset:\s*0;[^}]*width:\s*100%;[^}]*height:\s*100%;/
  );
  assert.match(
    css,
    /\.folder-glyph,\s*\.file-glyph\s*\{[^}]*position:\s*absolute;[^}]*inset:\s*0;/
  );
  assert.match(css, /\.tile-preview img\s*\{[^}]*object-fit:\s*contain/);
  assert.doesNotMatch(css, /\.tile-preview img\s*\{[^}]*object-fit:\s*cover/);
  assert.match(css, /\.grid-tile\.image-tile \.tile-preview img\s*\{[^}]*object-fit:\s*contain/);
  assert.match(css, /\.grid-tile\s*\{[^}]*grid-template-rows:\s*var\(--grid-preview-height\) var\(--grid-label-height\)/);
  assert.match(css, /\.grid-cursor-visible \.grid-tile\.grid-active::after\s*\{[^}]*inset 0 0 0 3px var\(--accent\)/);
  assert.match(css, /\.grid-tile:focus-visible::after\s*\{[^}]*inset 0 0 0 3px var\(--accent\)/);
  assert.match(app, /tile\.append\(preview, label\)/);
  assert.match(app, /label\.append\([\s\S]*entry-detail-badge/);
  assert.doesNotMatch(css, /\.entry-detail-badge\s*\{[^}]*position:\s*absolute/);
});

test("the grid owns pinch scaling while one-finger vertical scroll stays native", async () => {
  const css = await readFile(new URL("styles.css", here), "utf8");
  const app = await readFile(new URL("app.js", here), "utf8");
  assert.match(css, /\.grid-scroll\s*\{[^}]*touch-action:\s*pan-y/);
  assert.match(
    app,
    /this\.onTouchMove = \(event\) => \{\s*if \(event\.touches\.length < 2\) return;\s*event\.preventDefault\(\);\s*\}/
  );
  assert.match(
    app,
    /addEventListener\("touchmove", this\.onTouchMove, \{\s*passive: false,?\s*\}\)/
  );
  assert.match(
    app,
    /removeEventListener\("touchmove", this\.onTouchMove\)/
  );
  assert.doesNotMatch(app, /縦持ちの列数|横持ちの列数/);
});

test("the grid tracks finger contact with touch events because pointers are cancelled", async () => {
  const app = await readFile(new URL("app.js", here), "utf8");
  // `pan-y` の一本指スクロールはブラウザが引き取り、その瞬間 `pointercancel` が飛ぶ。
  // 指はまだ乗っているので、接地は touch イベントで数える。行スナップの guard は
  // pointer だけを見てはいけない (見ると、ドラッグ中に scrollTop を書いて一覧が震える)。
  assert.match(
    app,
    /addEventListener\("touchstart", this\.onTouchStart, \{\s*passive: true,?\s*\}\)/
  );
  assert.match(
    app,
    /addEventListener\("touchend", this\.onTouchEnd, \{\s*passive: true,?\s*\}\)/
  );
  assert.match(
    app,
    /addEventListener\("touchcancel", this\.onTouchEnd, \{\s*passive: true,?\s*\}\)/
  );
  assert.match(app, /removeEventListener\("touchstart", this\.onTouchStart\)/);
  assert.match(app, /removeEventListener\("touchend", this\.onTouchEnd\)/);
  assert.match(app, /removeEventListener\("touchcancel", this\.onTouchEnd\)/);
  assert.match(
    app,
    /gestureHoldsScroll\(\) \{\s*return gridScrollHeldByGesture\(\{\s*touchContacts: this\.touchContacts\.size,/
  );
  for (const method of ["scheduleRowSnap", "snapToRow"]) {
    assert.match(
      app,
      new RegExp(`${method}\\(\\) \\{\\s*if \\(this\\.gestureHoldsScroll\\(\\)\\) return;`)
    );
  }
});

test("video owns repeated taps and pinch without allowing native page zoom", async () => {
  const css = await readFile(new URL("styles.css", here), "utf8");
  const video = await readFile(new URL("video-stream.mjs", here), "utf8");
  assert.match(
    css,
    /\.video-stream-viewer,\s*\.video-stream-stage,\s*\.stream-video\s*\{[^}]*touch-action:\s*none/
  );
  assert.match(
    video,
    /addEventListener\("touchend", this\.nativeGesture, \{\s*passive: false,?\s*\}\)/
  );
  assert.match(video, /addEventListener\("gesturestart", this\.nativeGesture/);
  assert.match(video, /addEventListener\("dblclick", this\.nativeGesture/);
  assert.match(video, /removeEventListener\("touchend", this\.nativeGesture\)/);
  assert.match(video, /removeEventListener\("gesturestart", this\.nativeGesture\)/);
  assert.match(video, /removeEventListener\("dblclick", this\.nativeGesture\)/);
});

test("image and video seek share tap-or-relative-drag handling without replacing native range semantics", async () => {
  const css = await readFile(new URL("styles.css", here), "utf8");
  const app = await readFile(new URL("app.js", here), "utf8");
  const video = await readFile(new URL("video-stream.mjs", here), "utf8");
  assert.match(app, /seekInput\.type = "range"/);
  assert.match(app, /seekInput\.setAttribute\("aria-label", "ページ位置"\)/);
  assert.match(app, /seekRangePointerGestureDecision\(\{/);
  assert.match(app, /seekRangeAbsoluteValue\(\{/);
  assert.match(video, /this\.seekInput\.type = "range"/);
  assert.match(
    video,
    /this\.seekInput\.setAttribute\("aria-label", entry\.kind === "audio" \? "音声の再生位置" : "動画の再生位置"\)/
  );
  assert.match(video, /this\.seekInput\.setAttribute\("aria-valuetext", this\.counter\.value\)/);
  assert.match(video, /seekRangePointerGestureDecision\(\{/);
  assert.match(video, /seekRangeAbsoluteValue\(\{/);
  assert.match(video, /addEventListener\("pointerdown", this\.onSeekPointerDown\)/);
  assert.match(video, /removeEventListener\("pointerdown", this\.onSeekPointerDown\)/);
  assert.match(
    css,
    /\.video-stream-seek \.viewer-seek-input\s*\{[^}]*height:\s*44px/
  );
  // 指で触っただけでリングを出さないための刻印。pointerdown の既定動作を止めて
  // 自前で focus を当てるため、指由来かどうかはブラウザには分からない。
  assert.match(app, /seekInput\.dataset\.pointerFocus = "true"/);
  assert.match(video, /this\.seekInput\.dataset\.pointerFocus = "true"/);
  assert.match(app, /delete seekInput\.dataset\.pointerFocus/);
  assert.match(video, /delete this\.seekInput\.dataset\.pointerFocus/);
  assert.match(
    css,
    /\.viewer-seek-input\[data-pointer-focus\]:focus-visible\s*\{[^}]*outline:\s*none/
  );
  assert.match(
    css,
    /\.viewer-seek-input:focus:not\(:focus-visible\)[^{]*\{[^}]*outline:\s*none/
  );
  assert.match(
    css,
    /\.viewer-seek-input:focus-visible\s*\{[^}]*outline:\s*3px solid var\(--accent\)/
  );
});

test("video volume is always present and only its iOS notice is platform-gated", async () => {
  const video = await readFile(new URL("video-stream.mjs", here), "utf8");
  const css = await readFile(new URL("styles.css", here), "utf8");
  const volumeBody = video.match(
    /renderVolume\(\)[\s\S]*?\n  }\n\n  setMediaState/
  )?.[0] ?? "";
  assert.doesNotMatch(
    video,
    /mediaElementVolumeControlSupported|volumeControlSupported|media_capability|onLoadedMetadata/
  );
  assert.match(video, /volume: true/);
  assert.match(video, /isIosOrIpadosDevice\(\{[\s\S]*maxTouchPoints/);
  assert.match(video, /iosOrIpadosDeviceFromNavigator\(navigatorValue = globalThis\.navigator\)/);
  assert.match(
    video,
    /iOS \/ iPadOS では、音量はデバイスのボタンで操作します。ここでの変更は反映されません。/
  );
  assert.match(volumeBody, /if \(media\.showIosVolumeNotice\)/);
  assert.match(css, /\.video-menu-volume-notice\s*\{/);
  assert.match(volumeBody, /addEventListener\("pointerdown"/);
  assert.match(volumeBody, /event\.preventDefault\(\)/);
  assert.match(volumeBody, /videoVolumeRelativeDragValue\(\{/);
  assert.match(volumeBody, /seekRangePointerGestureDecision\(\{/);
  assert.match(volumeBody, /seekRangeAbsoluteValue\(\{/);
  assert.match(video, /relativeRangeDragValue\(\{/);
});

test("viewer status overlays belong to the HUD and leave with it", async () => {
  const css = await readFile(new URL("styles.css", here), "utf8");
  // バーを隠して読んでいる間は、本の上に状態表示を置かない。
  assert.match(
    css,
    /\.viewer-bars-hidden \.viewer-ai-status\s*\{[^}]*visibility:\s*hidden/
  );
});

test("a page that never boots says so instead of staying black", async () => {
  const html = await readFile(new URL("index.html", here), "utf8");
  const app = await readFile(new URL("app.js", here), "utf8");
  // 受け皿は module であってはいけない。本体が読めないときに動くためのもの。
  const fallback = html.match(/<script>[\s\S]*?<\/script>/)?.[0] ?? "";
  assert.match(fallback, /__mivRemoteAppStarted/);
  assert.match(fallback, /アプリを読み込めませんでした/);
  assert.match(fallback, /addEventListener\(\s*\n?\s*"error"/);
  assert.match(fallback, /読み込めなかったファイル/);
  assert.ok(
    html.indexOf("<script>") < html.indexOf('<script type="module"'),
    "the fallback must be installed before the module that may fail"
  );
  // モジュールの評価開始だけでは抑止しない。最初の描画成功後にだけ印を立てる。
  const boot = app.match(/export async function boot\(\)[\s\S]*?\n}\n/)?.[0] ?? "";
  assert.equal(app.match(/window\.__mivRemoteAppStarted = true/g)?.length, 1);
  assert.match(boot, /try\s*\{\s*renderLoading\("接続を確認しています"\);[\s\S]*window\.__mivRemoteAppStarted = true/);
  assert.match(boot, /catch \(error\)\s*\{\s*handleBootFailure\(stage, error\);/);
  const failureHandler = app.match(/function handleBootFailure\([\s\S]*?\n}\n/)?.[0] ?? "";
  assert.match(failureHandler, /sendBootFailureTelemetry\(stage, error\);\s*renderError\(error\);/);
  assert.match(boot, /stage = "pin_login";\s*renderPinLogin/);
  assert.match(boot, /stage = "authenticated_startup";\s*await enterAuthenticatedApp\(\)/);
});

async function loadBootFallback({ started = false, occupied = false, beaconResult = true } = {}) {
  const html = await readFile(new URL("index.html", here), "utf8");
  const script = html.match(/<script>([\s\S]*?)<\/script>/)?.[1];
  assert.ok(script);
  const element = () => ({
    children: [],
    get childElementCount() { return this.children.length; },
    setAttribute() {},
    appendChild(child) { this.children.push(child); },
    addEventListener() {},
  });
  const app = element();
  if (occupied) app.appendChild(element());
  const window = { __mivRemoteAppStarted: started };
  const calls = [];
  let onError;
  let onTimeout;
  runInNewContext(script, {
    window,
    document: { querySelector: () => app, createElement: element },
    Blob,
    navigator: { sendBeacon(url, body) {
      calls.push({ url, body });
      if (beaconResult instanceof Error) throw beaconResult;
      return beaconResult;
    } },
    addEventListener(type, listener, capture) {
      assert.equal(type, "error");
      assert.equal(capture, true);
      onError = listener;
    },
    setTimeout(callback, delay) {
      assert.equal(delay, 8000);
      onTimeout = callback;
    },
  });
  return { app, window, calls, onError, onTimeout };
}

test("boot fallback reports counts and a module evaluation error without URLs or messages", async () => {
  const fallback = await loadBootFallback();
  const privateUrl = "https://example.test/private/app.js?token=secret";
  fallback.onError({ target: { src: privateUrl } });
  fallback.onError({ target: { src: privateUrl } });
  fallback.onError({ target: { href: "https://example.test/private/style.css" } });
  fallback.onError({
    target: fallback.window,
    error: new ReferenceError("private module message"),
    message: "private message", filename: privateUrl,
  });
  fallback.onTimeout();
  assert.equal(fallback.app.children[0].children[0].textContent, "アプリを読み込めませんでした。");
  assert.ok(fallback.app.children[0].children[2].textContent.includes(privateUrl), "existing display is preserved");
  assert.equal(fallback.calls.length, 1);
  const { url, body } = fallback.calls[0];
  assert.equal(url, "/api/telemetry");
  assert.equal(body.type, "application/json");
  const raw = await body.text();
  const payload = JSON.parse(raw);
  assert.deepEqual(Object.keys(payload).sort(), ["client_timestamp_ms", "events"]);
  assert.equal(typeof payload.client_timestamp_ms, "number");
  assert.deepEqual(payload.events, [{
    type: "error", category: "boot_fallback", failed_file_count: 2,
    window_error_seen: true, error_name: "ReferenceError",
  }]);
  assert.doesNotMatch(raw, /private|https:|token|message|stack|filename/);
  fallback.onTimeout();
  assert.equal(fallback.calls.length, 1, "the occupied fallback cannot send twice");
});

test("boot fallback uses only the same fixed exception names as boot", async () => {
  for (const name of [
    "Error", "EvalError", "RangeError", "ReferenceError", "SyntaxError",
    "TypeError", "URIError", "AggregateError", "private-error-name", undefined,
  ]) {
    const fallback = await loadBootFallback();
    fallback.onError({ target: fallback.window, error: { name, message: "private" } });
    fallback.onTimeout();
    const event = JSON.parse(await fallback.calls[0].body.text()).events[0];
    assert.equal(event.error_name, name === "private-error-name" || name === undefined ? "other" : name);
    assert.equal(event.window_error_seen, true);
  }
});

test("boot fallback distinguishes no page error and skips screens that already rendered", async () => {
  const fallback = await loadBootFallback();
  fallback.onTimeout();
  assert.deepEqual(JSON.parse(await fallback.calls[0].body.text()).events, [{
    type: "error", category: "boot_fallback", failed_file_count: 0,
    window_error_seen: false, error_name: "other",
  }]);
  for (const options of [{ started: true }, { occupied: true }]) {
    const skipped = await loadBootFallback(options);
    skipped.onTimeout();
    assert.equal(skipped.calls.length, 0);
    assert.equal(skipped.app.childElementCount, options.occupied ? 1 : 0);
  }
});

test("boot fallback stays visible after one refused or throwing beacon", async () => {
  for (const beaconResult of [false, new Error("private send failure")]) {
    const fallback = await loadBootFallback({ beaconResult });
    assert.doesNotThrow(() => fallback.onTimeout());
    assert.equal(fallback.calls.length, 1);
    assert.equal(fallback.app.childElementCount, 1);
  }
});

test("sorting hands the bar back, and form controls keep the page typography", async () => {
  const app = await readFile(new URL("app.js", here), "utf8");
  const css = await readFile(new URL("styles.css", here), "utf8");
  const change = app.match(/async function changeGridSortOrder[\s\S]*?\n}\n/)?.[0] ?? "";
  assert.match(change, /gridSortWritePending = true/);
  // 印を付けたまま一覧を描き直すと、新しいバーが「保存中」の姿で作られて操作できなくなる。
  assert.ok(
    change.indexOf("state.gridSortWritePending = false") <
      change.indexOf("dispatchRoute()"),
    "the write flag must be cleared before the grid is rebuilt from it"
  );
  // iOS は 16px 未満のフォーム部品に focus すると画面全体を拡大する。
  assert.match(css, /(?:^|\n)select,\ninput,\ntextarea\s*\{[^}]*font:\s*inherit/);
  // tap 対象は祖先だけでなく自分自身にも宣言する、というこの repo の決まりに従う。
  assert.match(css, /(?:^|\n)select\s*\{[^}]*touch-action:\s*manipulation/);
  assert.match(css, /\.grid-sort-bar\s*\{[^}]*touch-action:\s*manipulation/);
});

async function pngDimensions(relativePath) {
  const bytes = await readFile(new URL(relativePath, here));
  assert.deepEqual(
    [...bytes.subarray(0, 8)],
    [137, 80, 78, 71, 13, 10, 26, 10],
    `${relativePath} must be a PNG`
  );
  return [bytes.readUInt32BE(16), bytes.readUInt32BE(20)];
}

test("app.js runs its entry block after every top-level binding is initialized", async () => {
  // boot() はモジュール本体から同期的に呼ばれ、最初の await より前に renderLoading ->
  // cleanupScreen まで到達し、そこから先の関数がモジュール直下の const / let を読む。起動ブロックが
  // その宣言より前にあると TDZ でモジュール評価ごと落ち、最初の通信も telemetry も出ないまま
  // 画面が真っ黒になる (2026-09-30 iPad、cleanupScreen -> enqueueVideoProgress ->
  // videoProgressWriters)。以前のテストは 4 関数の本文の直接参照だけを見ていて、呼び出しを
  // 1 段挟んだこの経路を見逃した。起動ブロックを最後の文に置けば呼び出しの深さに関係なく起きない。
  // RUNTIME_TEST_MODE の node テストは起動ブロックを丸ごと飛ばすので、原文の並びで検査する。
  const source = await readFile(new URL("app.js", here), "utf8");
  const lines = source.split("\n");
  const entry = lines.indexOf("if (!RUNTIME_TEST_MODE) {");
  assert.notEqual(entry, -1, "entry block not found");
  assert.equal(lines.indexOf("if (!RUNTIME_TEST_MODE) {", entry + 1), -1, "second entry block");
  // 本文は字下げされているので、閉じ括弧は起動ブロックより後で最初の 0 桁目の "}"。
  const close = lines.findIndex((line, index) => index > entry && line === "}");
  assert.ok(close > entry, "entry block is not closed at column 0");
  assert.match(lines.slice(entry, close).join("\n"), /\n  boot\(\);$/, "boot() is not the last call");
  // 後ろに続いてよいのは空行だけ。const / let / export const / class / トップレベルの呼び出しなど、
  // どの文も boot() より後に評価される。
  const trailing = lines
    .slice(close + 1)
    .map((line, offset) => ({ line, number: close + offset + 2 }))
    .filter(({ line }) => line.trim() !== "");
  assert.deepEqual(trailing, [], "top-level code after the entry block");
});
