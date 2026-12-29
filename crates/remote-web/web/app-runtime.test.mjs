import test from "node:test";
import assert from "node:assert/strict";
import {
  FOREGROUND_ADMISSION_RETRY_LIMIT,
  ViewerGroupLoadOutcome,
  CommandName,
  commandFromKey,
  inputAdvancesRightToLeft,
  viewerPageButtonState,
  viewerTapCommand,
  remoteAddressIdentity,
} from "./command-core.mjs";

class FakeElement {
  constructor(tag = "div") {
    this.tagName = tag.toUpperCase();
    this.style = { setProperty(name, value) { this[name] = value; } };
    this.dataset = {};
    const classes = new Set();
    this.classList = {
      add(...names) { names.forEach((name) => classes.add(name)); },
      remove(...names) { names.forEach((name) => classes.delete(name)); },
      toggle(name, force) {
        const enabled = force === undefined ? !classes.has(name) : Boolean(force);
        if (enabled) classes.add(name);
        else classes.delete(name);
        return enabled;
      },
      contains(name) { return classes.has(name); },
    };
    this.hidden = false;
    this.scrollTop = 0;
    this.clientWidth = 430;
    this.clientHeight = 800;
    this.naturalWidth = 1200;
    this.naturalHeight = 1800;
    this.children = [];
    this.replacedWith = null;
    this.listeners = new Map();
  }

  addEventListener(type, listener) {
    const listeners = this.listeners.get(type) ?? [];
    listeners.push(listener);
    this.listeners.set(type, listeners);
  }
  removeEventListener(type, listener) {
    this.listeners.set(
      type,
      (this.listeners.get(type) ?? []).filter((candidate) => candidate !== listener)
    );
  }
  dispatchEvent(event) {
    for (const listener of this.listeners.get(event.type) ?? []) listener(event);
  }
  setAttribute() {}
  removeAttribute() {}
  append(...nodes) { nodes.forEach((node) => { node.parent = this; this.children.push(node); }); }
  prepend(...nodes) { nodes.forEach((node) => { node.parent = this; }); this.children.unshift(...nodes); }
  replaceChildren(...nodes) { this.children = []; this.append(...nodes); }
  replaceWith(node) { this.replacedWith = node; }
  remove() { this.removed = true; if (this.parent) this.parent.children = this.parent.children.filter((child) => child !== this); }
  querySelector(selector) {
    if (!selector.startsWith(".")) return null;
    return this.children.find((child) => child.classList.contains(selector.slice(1)) ||
      String(child.className ?? "").split(/\s+/).includes(selector.slice(1))) ?? null;
  }
  async decode() { return FakeElement.decodeHook?.(this); }
  querySelectorAll(selector) {
    return this.children.flatMap((child) => [
      ...(selector.startsWith(".") && child.classList.contains(selector.slice(1)) ? [child] : []),
      ...child.querySelectorAll(selector),
    ]);
  }
}

const app = new FakeElement("main");
const hud = new FakeElement("pre");
globalThis.__MIV_RUNTIME_TEST_MODE__ = true;
globalThis.document = {
  querySelector(selector) {
    return selector === "#app" ? app : hud;
  },
  createElement(tag) {
    return new FakeElement(tag);
  },
  createElementNS(_namespace, tag) {
    return new FakeElement(tag);
  },
  createDocumentFragment() {
    return new FakeElement("fragment");
  },
};
let reloadCalls = 0;
const testLocation = {
  origin: "http://127.0.0.1:8787",
  hash: "",
  href: "http://127.0.0.1:8787/",
  reload() { reloadCalls += 1; },
};
globalThis.window = {
  innerWidth: 430,
  innerHeight: 800,
  devicePixelRatio: 2,
  location: testLocation,
  addEventListener() {},
  removeEventListener() {},
};
globalThis.location = testLocation;
globalThis.requestAnimationFrame = (callback) => {
  callback(performance.now());
  return 1;
};
globalThis.cancelAnimationFrame = () => {};
const TEST_SESSION_ID = "0123456789abcdef0123456789abcdef";
const testPath = (relative = "") => relative ? `C:/miv-test/${relative}` : "C:/miv-test";
const TEST_PAGE_ADDRESS = {
  path: testPath("books/test.pdf"),
  subresource: { kind: "pdf_page", page_number: 0 },
};
const pageIdentityHeader = (address) => encodeURIComponent(JSON.stringify(address));
const imageFetch = async () => new Response(new Blob([new Uint8Array([1, 2, 3])]), {
  status: 200,
  headers: {
    "Content-Type": "image/jpeg",
    "X-mIV-Request-Id": "runtime-test",
    "X-mIV-Image-Width": "1200",
    "X-mIV-Image-Height": "1800",
    "X-mIV-Page-Render-Ms": "600",
    "X-mIV-Remote-State-Generation": "test-1",
    "X-mIV-Remote-Session": TEST_SESSION_ID,
    "X-mIV-Page-Identity": pageIdentityHeader(TEST_PAGE_ADDRESS),
  },
});

globalThis.fetch = imageFetch;

const {
  ADJUSTMENT_PANEL_TABS,
  ContainerSpreadRefreshExitReason,
  ImageViewer,
  DecodedPageUnitCache,
  LatestOnlyTaskQueue,
  LatestPageLoadQueue,
  PageDemandAdapter,
  PageResourceCache,
  fetchPageResource,
  PersistentEofTerminalOwner,
  PersistentCollectionNavigationQueue,
  RemoteArchiveOpenController,
  SavedCollectionCatalogRequestOwner,
  RemoteAiController,
  ViewerAdjustmentPanel,
  ViewerImageUpdateExitReason,
  ViewerViewTrimPanel,
  ViewerBookmarkPanel,
  VIEWER_MENU_MAX_ACTIONS,
  VIEWER_PANEL_TABS,
  activateFolderContainerForImage,
  applyContainerData,
  applyCollectionData,
  applyRemoteSessionId,
  boot,
  browserDoubleTapTelemetryEvent,
  commandTelemetryEvent,
  collectionImageHash,
  containerRuntimeStateForTest,
  cleanupVideoViewerForTest,
  retainVideoViewerForTest,
  reportRetainedVideoProgressForTest,
  enqueueVideoProgress,
  reportVideoProgressBeforePageHide,
  containerInitialImageIndex,
  containerResumeRefusalNotice,
  createRemoteHomeDataRefreshCoordinator,
  createFavoriteSearchForm,
  createGridTile,
  bindThumbnail,
  audioArtRuntimeForTest,
  createPinLoginInput,
  filterRemoteTags,
  favoriteSearchEmptyMessage,
  favoriteSearchHash,
  favoriteSearchResultTitle,
  finalCoverSpreadWriteRequest,
  pageAloneWriteRequest,
  singletonSpreadPlacementWriteRequest,
  gridReturnItemIdentity,
  historyStateWithoutPersistentCollectionSession,
  imageRequest,
  immutableRemoteArchiveRouteState,
  invalidateViewerPendingLoad,
  isStreamMediaKind,
  loadFolder,
  renderFolder,
  showContainer,
  setViewerRating,
  requestSpreadMode,
  normalizeRemoteAdjustmentValues,
  normalizeRemoteBookBookmarkList,
  normalizeRemoteColorizeParams,
  normalizeContainerPageGroups,
  normalizeRemoteGridSortState,
  normalizeRemotePostFilterState,
  normalizeRemoteViewTrimState,
  normalizePagePresentationSlots,
  openViewerPagePositionForTest,
  viewerPagePresentationForTest,
  pageGroupNavigationEntries,
  pageGroupPresentationIdentity,
  pageGroupPresentationSlots,
  pageGroupIndexIn,
  pagePrefetchRequestKeys,
  pagePrefetchResourceLimit,
  pagePrefetchTargetGroups,
  pageRenderContextForSlot,
  parentContainerAddress,
  parseRoute,
  persistentCollectionIdentityKey,
  persistentCollectionSortState,
  persistentCollectionHistoryStateForSession,
  persistentCollectionImagePosition,
  persistentCollectionLandedPosition,
  persistentCollectionOrdinalLocator,
  persistentCollectionCatalogTruncationText,
  persistentCollectionEntryIndexByIdentity,
  persistentCollectionResponseIsCurrent,
  persistentCollectionReturnSelection,
  persistentCollectionRouteRequestIsCurrent,
  persistentCollectionRouteOwnerTransition,
  persistentCollectionTargetPosition,
  persistentSparseViewerPresentation,
  persistentSparseTargetMatchesRootBinding,
  normalizePersistentCollectionEntry,
  normalizePersistentCollectionPageGroups,
  reloadApplication,
  reportContainerSpreadRefreshError,
  renderResolvedMediaOpen,
  remoteArchiveProgressText,
  remoteArchiveTerminalMessage,
  remoteAiCompletionMessage,
  remoteAiProgressText,
  remoteAiPollingDelay,
  remoteBookBookmarkDisplayPage,
  remoteBookBookmarkTargetEntryIndex,
  rootOpenReturnHash,
  renderPlacesTab,
  resolveLegacyImageOpenRoute,
  resolveMediaOpenRoute,
  selectRecoverableRemoteAiJob,
  selectRecoverableRemoteArchiveJob,
  savedCollectionHash,
  telemetryHudVisible,
  setViewTrimSpreadSeparate,
  setRuntimeTestErrorObserver,
  showUnsupportedRemoteEntryNotice,
  tagBrowsePresentation,
  remoteTagChoiceLabel,
  remoteTagChoiceQuery,
  tagItemsEmptyMessage,
  tagItemsHash,
  tagItemsResultTitle,
  thumbnailAddressForEntry,
  thumbnailRequestQueryForEntry,
  unsupportedRemoteEntryMessage,
  videoFileTargetIndex,
  viewTrimSpreadControlKeys,
  viewerMenuDefinitions,
  viewerImageUpdateContextExitReason,
} = await import("./app.js");

function captureBootBeacons(t, sendResult = true) {
  const calls = [];
  const descriptor = Object.getOwnPropertyDescriptor(navigator, "sendBeacon");
  Object.defineProperty(navigator, "sendBeacon", {
    configurable: true,
    value(url, body) {
      calls.push({ url, body });
      if (sendResult instanceof Error) throw sendResult;
      return sendResult;
    },
  });
  t.after(() => {
    if (descriptor) Object.defineProperty(navigator, "sendBeacon", descriptor);
    else delete navigator.sendBeacon;
    delete window.__mivRemoteAppStarted;
  });
  return calls;
}

function installPinBootDom(t) {
  const previousDocument = globalThis.document;
  const previousWindow = globalThis.window;
  const previousFetch = globalThis.fetch;
  const sessionStatus = new FakeElement();
  const sessionCard = new FakeElement();
  sessionCard.className = "remote-session-status-card";
  sessionStatus.append(sessionCard);
  globalThis.document = {
    ...previousDocument,
    querySelector(selector) {
      return selector === "#remote-session-status" ? sessionStatus : previousDocument.querySelector(selector);
    },
    createTextNode(text) {
      const node = new FakeElement("#text");
      node.textContent = text;
      return node;
    },
    addEventListener() {},
  };
  globalThis.window = {
    ...previousWindow,
    setInterval() { return 0; },
    setTimeout() { return 0; },
  };
  t.after(async () => {
    try {
      // Reset authentication/session ownership through the normal PIN-screen path.
      globalThis.fetch = async () => Response.json({ authenticated: false });
      await boot();
    } finally {
      globalThis.document = previousDocument;
      globalThis.window = previousWindow;
      globalThis.fetch = previousFetch;
    }
  });
}

test("boot catches the first render before authentication and sends only fixed error facts", async (t) => {
  const calls = captureBootBeacons(t);
  const originalAppend = app.append;
  const privateMessage = "private https://example.test/book?pin=123456 C:/private/book.pdf";
  t.mock.method(globalThis, "fetch", () => assert.fail("first render must precede authentication"));
  for (const name of [
    "Error", "EvalError", "RangeError", "ReferenceError", "SyntaxError",
    "TypeError", "URIError", "AggregateError", "private-custom-error", undefined,
  ]) {
    delete window.__mivRemoteAppStarted;
    const error = new TypeError(privateMessage);
    error.name = name;
    t.mock.method(app, "append", function (...nodes) {
      assert.equal(window.__mivRemoteAppStarted, undefined);
      app.append = originalAppend;
      throw error;
    });
    await boot();
    assert.equal(window.__mivRemoteAppStarted, undefined);
    assert.equal(app.children[0].children[0].textContent, "表示できません");
    assert.equal(calls.length, 1, "one immediate event without an authenticated telemetry queue");
    const { url, body } = calls.pop();
    assert.equal(url, "/api/telemetry");
    assert.equal(body.type, "application/json");
    const raw = await body.text();
    const payload = JSON.parse(raw);
    assert.deepEqual(Object.keys(payload).sort(), ["client_timestamp_ms", "events"]);
    assert.equal(typeof payload.client_timestamp_ms, "number");
    assert.deepEqual(payload.events, [{
      type: "error", category: "boot_error", stage: "initial_render",
      error_name: name === "private-custom-error" || name === undefined ? "other" : name,
    }]);
    assert.equal(raw.includes(privateMessage), false);
  }
});

test("boot marks the rendered screen before checking authentication and records a failed check", async (t) => {
  const calls = captureBootBeacons(t);
  t.mock.method(globalThis, "fetch", async (url) => {
    assert.equal(url, "/api/auth/status");
    assert.equal(window.__mivRemoteAppStarted, true);
    assert.equal(app.children[0].children[1].textContent, "接続を確認しています");
    throw new SyntaxError("private response body");
  });
  await boot();
  assert.equal(calls.length, 1);
  assert.deepEqual(JSON.parse(await calls[0].body.text()).events, [{
    type: "error", category: "boot_error", stage: "auth_status", error_name: "SyntaxError",
  }]);
  assert.equal(app.children[0].children[0].textContent, "表示できません");
});

test("boot still displays its error when the single beacon is refused or throws", async (t) => {
  for (const result of [false, new Error("beacon unavailable")]) {
    await t.test(String(result), async (t) => {
      const calls = captureBootBeacons(t, result);
      t.mock.method(globalThis, "fetch", async () => { throw new TypeError("private network error"); });
      await boot();
      assert.equal(calls.length, 1);
      assert.equal(app.children[0].children[0].textContent, "表示できません");
    });
  }
});

test("authenticated startup reports favorites failures from cookie and PIN entry points", async (t) => {
  for (const entry of ["cookie", "PIN"]) {
    for (const failure of ["HTTP", "JSON"]) {
      await t.test(`${entry} success then favorites ${failure} failure`, async (t) => {
        installPinBootDom(t);
        const calls = captureBootBeacons(t);
        const requests = [];
        t.mock.method(globalThis, "fetch", async (url) => {
          requests.push(url);
          if (url === "/api/auth/status") return Response.json({ authenticated: entry === "cookie" });
          if (url === "/api/auth/pin") return Response.json({ authenticated: true });
          if (url === "/api/session/acquire") return Response.json({ status: "active", session_id: TEST_SESSION_ID });
          if (url === "/api/favorites") {
            return failure === "HTTP"
              ? Response.json({ message: "private favorites failure" }, { status: 500 })
              : new Response("private invalid JSON");
          }
          if (url === "/api/home") return Response.json({ places: [], smart_folders: [] });
          if (url === "/api/saved-collections") return Response.json({ entries: [] });
          throw new Error(`unexpected request: ${url}`);
        });
        await boot();
        if (entry === "PIN") {
          const form = app.children[0].children[0].children[2];
          assert.equal(form.tagName, "FORM");
          form.children[0].value = "123456";
          await form.listeners.get("submit")[0]({ preventDefault() {} });
        }
        assert.ok(requests.includes("/api/favorites"), "must reach the reported failing request");
        assert.equal(app.children[0].children[0].textContent, "表示できません");
        const events = (await Promise.all(calls.map(async ({ body }) => JSON.parse(await body.text()))))
          .flatMap((payload) => payload.events).filter((event) => event.category === "boot_error");
        assert.deepEqual(events, [{
          type: "error", category: "boot_error", stage: "authenticated_startup",
          error_name: failure === "HTTP" ? "Error" : "SyntaxError",
        }]);
        assert.doesNotMatch(JSON.stringify(events), /private|123456|message|stack|url/i);
      });
    }
  }
});

test("PIN rejection and PIN network failure keep their form message without boot telemetry", async (t) => {
  for (const failure of ["rejection", "network"]) {
    await t.test(failure, async (t) => {
      installPinBootDom(t);
      const calls = captureBootBeacons(t);
      t.mock.method(globalThis, "fetch", async (url) => {
        if (url === "/api/auth/status") return Response.json({ authenticated: false });
        assert.equal(url, "/api/auth/pin");
        if (failure === "network") throw new TypeError("private PIN connection failure");
        return Response.json({ authenticated: false }, { status: 401 });
      });
      await boot();
      const screen = app.children[0];
      const form = screen.children[0].children[2];
      form.children[0].focus = () => {};
      form.children[0].value = "123456";
      await form.listeners.get("submit")[0]({ preventDefault() {} });
      assert.equal(app.children[0], screen);
      assert.equal(form.children[3].textContent, failure === "network"
        ? "サーバーに接続できませんでした。"
        : "PIN が違います。確認してもう一度お試しください。");
      assert.equal(form.children[2].disabled, false);
      assert.equal(calls.length, 0);
    });
  }
});

test("organize destinations render in server order and use the usual folder route", () => {
  const content = new FakeElement();
  const navigations = [];
  const entries = [
    { kind: "folder", name: "未接続", path: "Z:/missing" },
    { kind: "folder", name: "保管", path: "C:/archive" },
  ];
  renderPlacesTab(content, { places: [
    { kind: "bookshelf", name: "本棚フォルダ" },
    { kind: "file_organize_destinations", name: "整理先", entries },
    { kind: "separator" },
    { kind: "folder", entry: { name: "ピクチャ", path: "C:/Pictures" } },
  ] }, (hash, options) => navigations.push({ hash, options }));
  const list = content.children[0];
  assert.equal(list.children[1].children[0].textContent, "整理先");
  const buttons = list.children[1].children.slice(1);
  assert.deepEqual(buttons.map((button) => button.title), entries.map((entry) => entry.path));
  assert.deepEqual(buttons.map((button) => button.children[1].textContent), ["未接続", "保管"]);
  buttons[0].dispatchEvent({ type: "click" });
  buttons[1].dispatchEvent({ type: "click" });
  list.children[3].dispatchEvent({ type: "click" });
  assert.deepEqual(navigations, ["Z:/missing", "C:/archive", "C:/Pictures"].map((path) => ({
    hash: `#folder/${encodeURIComponent(path)}`, options: { returnHash: "#home/places" },
  })));
  const hidden = new FakeElement();
  renderPlacesTab(hidden, { places: [] });
  assert.equal(hidden.children[0].children.some((child) => child.className === "organize-destinations"), false);
});

test("saved collection sort display distinguishes manual, standard, and shuffle", () => {
  assert.equal(persistentCollectionSortState({ kind: "manual" }).selected, "manual");
  assert.equal(persistentCollectionSortState({ kind: "shuffle" }).options[0].label, "シャッフル");
  assert.deepEqual(persistentCollectionSortState({
    kind: "standard", value: "file_name", label: "ファイル名", short_label: "名前",
  }).options, [{ value: "file_name", label: "ファイル名", short_label: "名前" }]);
});

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((resolvePromise, rejectPromise) => {
    resolve = resolvePromise;
    reject = rejectPromise;
  });
  return { promise, resolve, reject };
}

test("saved collection routes keep collection and stable entry identities out of URLs", () => {
  const collectionId = "11111111-1111-4111-8111-111111111111";
  const entryId = "22222222-2222-4222-8222-222222222222";
  assert.deepEqual(parseRoute(savedCollectionHash(collectionId)), {
    kind: "saved_collection",
    collectionId,
    entryId: "",
  });
  assert.deepEqual(parseRoute(savedCollectionHash(collectionId, entryId)), {
    kind: "saved_collection",
    collectionId,
    entryId,
  });
  assert.equal(savedCollectionHash(collectionId, entryId).includes("C:"), false);
  assert.equal(parseRoute("#saved-collection/not-a-uuid").kind, "home");
});

test("persistent collection mapping keeps unavailable entries address-free and spread identity stable", () => {
  const identity = {
    entry_id: "22222222-2222-4222-8222-222222222222",
    source_identity: "a".repeat(64),
  };
  const available = normalizePersistentCollectionEntry({
    ...identity,
    name: "page.jpg",
    state: { state: "available", kind: "image", address: TEST_PAGE_ADDRESS },
  });
  const blocked = normalizePersistentCollectionEntry({
    entry_id: "33333333-3333-4333-8333-333333333333",
    source_identity: "b".repeat(64),
    name: "secret.jpg",
    state: { state: "blocked_by_remote_policy", last_known_kind: "image" },
  });
  assert.equal(persistentCollectionIdentityKey(available.persistent_identity),
    `saved:${identity.entry_id}:${identity.source_identity}`);
  assert.equal(blocked.unavailable, true);
  assert.equal("address" in blocked, false);
  const groups = normalizePersistentCollectionPageGroups([{
    anchor: identity,
    pages: [{ ...identity, address: TEST_PAGE_ADDRESS, role: "navigation" }],
    slice: "full",
    singleton_placement: "center",
  }], [available, blocked]);
  assert.equal(groups.length, 1);
  assert.equal(groups[0].anchor, available);
  assert.equal(groups[0].presentationSlots[0].entry, available);
});

test("persistent collection route owner keeps marked children and deactivates sibling routes", () => {
  const root = {
    ownerKind: "root",
    collectionId: "11111111-1111-4111-8111-111111111111",
    routeSequence: 4,
    rootBinding: { entries: ["root"] },
  };
  const child = persistentCollectionRouteOwnerTransition(
    root,
    { collectionId: root.collectionId, sourceRouteSequence: 4 },
    "container",
    5
  );
  assert.equal(child.ownerKind, "child");
  assert.strictEqual(child.rootBinding, root.rootBinding);
  assert.deepEqual(persistentCollectionRouteOwnerTransition(
    { ...root, routeSequence: 5 },
    { collectionId: root.collectionId, sourceRouteSequence: 4 },
    "container",
    6
  ), { ownerKind: "inactive", routeSequence: 6 });
  const sibling = persistentCollectionRouteOwnerTransition(
    child,
    null,
    "search",
    6
  );
  assert.deepEqual(sibling, { ownerKind: "inactive", routeSequence: 6 });
});

test("persistent collection return selection resolves entry ID before source identity", () => {
  const old = {
    entry_id: "22222222-2222-4222-8222-222222222222",
    source_identity: "a".repeat(64),
  };
  const relinkedSameId = {
    persistent_identity: { ...old, source_identity: "b".repeat(64) },
  };
  const sameOldSource = {
    persistent_identity: {
      entry_id: "33333333-3333-4333-8333-333333333333",
      source_identity: old.source_identity,
    },
  };
  assert.equal(
    persistentCollectionEntryIndexByIdentity([sameOldSource, relinkedSameId], old),
    1
  );
  assert.equal(
    persistentCollectionEntryIndexByIdentity([sameOldSource], old),
    0
  );
  assert.deepEqual(
    persistentCollectionReturnSelection([relinkedSameId], sameOldSource.persistent_identity, true),
    { index: -1, outsidePrefix: true }
  );
});

test("archive jobs retain an immutable saved collection child return owner", () => {
  const original = {
    returnHash: "#saved-collection/11111111-1111-4111-8111-111111111111",
    savedCollectionSessionEpoch: "epoch-a",
    savedCollectionChild: {
      collectionId: "11111111-1111-4111-8111-111111111111",
      sourceRouteSequence: 7,
      originIdentity: {
        entry_id: "22222222-2222-4222-8222-222222222222",
        source_identity: "a".repeat(64),
      },
    },
  };
  const captured = immutableRemoteArchiveRouteState(original);
  original.returnHash = "#home";
  original.savedCollectionChild.sourceRouteSequence = 8;
  original.savedCollectionChild.originIdentity.source_identity = "b".repeat(64);
  assert.deepEqual(captured, {
    returnHash: "#saved-collection/11111111-1111-4111-8111-111111111111",
    savedCollectionSessionEpoch: "epoch-a",
    savedCollectionChild: {
      collectionId: "11111111-1111-4111-8111-111111111111",
      sourceRouteSequence: 7,
      originIdentity: {
        entry_id: "22222222-2222-4222-8222-222222222222",
        source_identity: "a".repeat(64),
      },
    },
  });
  assert.deepEqual(immutableRemoteArchiveRouteState({}), {});
});

test("archive ready landing forwards the child owner captured when the job began", async () => {
  const address = {
    path: testPath("books/book.rar"),
    subresource: { kind: "file" },
  };
  const routeState = {
    returnHash: "#saved-collection/11111111-1111-4111-8111-111111111111",
    savedCollectionSessionEpoch: "epoch-a",
    savedCollectionChild: {
      collectionId: "11111111-1111-4111-8111-111111111111",
      sourceRouteSequence: 11,
      originIdentity: {
        entry_id: "22222222-2222-4222-8222-222222222222",
        source_identity: "a".repeat(64),
      },
    },
  };
  const created = deferred();
  const navigations = [];
  const host = new FakeElement("main");
  const controller = new RemoteArchiveOpenController(host, () => () => {}, {
    createJob: () => created.promise,
    loadResult: async () => ({ source: address }),
    navigate: (hash, state) => navigations.push({ hash, state }),
  });
  const opened = controller.open(address, "book.rar", routeState);
  routeState.returnHash = "#home";
  routeState.savedCollectionChild.sourceRouteSequence = 99;
  created.resolve({ job_id: "job-1", state: "ready" });
  await opened;
  assert.equal(navigations.length, 1);
  assert.equal(navigations[0].hash.startsWith("#container/"), true);
  assert.equal(navigations[0].state.returnHash.startsWith("#saved-collection/"), true);
  assert.equal(navigations[0].state.savedCollectionChild.sourceRouteSequence, 11);
});

test("persistent EOF terminal stops only its current viewer and settles once", async () => {
  let stopped = 0;
  const viewer = {
    setPlaying(value) {
      assert.equal(value, false);
      stopped += 1;
      return Promise.resolve();
    },
  };
  const failed = new PersistentEofTerminalOwner(viewer, 4);
  assert.equal(failed.fail({
    aborted: false,
    currentViewer: viewer,
    currentViewerSequence: 4,
  }), true);
  assert.equal(failed.fail({
    aborted: false,
    currentViewer: viewer,
    currentViewerSequence: 4,
  }), false);
  assert.equal(failed.state, "failed");
  assert.equal(stopped, 1);

  for (const input of [
    { aborted: true, currentViewer: viewer, currentViewerSequence: 4 },
    { aborted: false, currentViewer: {}, currentViewerSequence: 4 },
    { aborted: false, currentViewer: viewer, currentViewerSequence: 5 },
  ]) {
    const stale = new PersistentEofTerminalOwner(viewer, 4);
    assert.equal(stale.fail(input), false);
    assert.equal(stale.state, "stale");
  }
  const landed = new PersistentEofTerminalOwner(viewer, 4);
  landed.complete();
  assert.equal(landed.state, "landed");
  assert.equal(landed.fail({
    aborted: false,
    currentViewer: viewer,
    currentViewerSequence: 4,
  }), false);
  await Promise.resolve();
  assert.equal(stopped, 1);
});

test("persistent target position keeps the full ordinal while sparse arrays stay local", () => {
  assert.deepEqual(persistentCollectionTargetPosition(41, 100_000), {
    kind: "still_image",
    ordinal: 41,
    count: 100_000,
    label: "42 / 100000",
  });
  assert.deepEqual(persistentCollectionTargetPosition(99, 3), {
    kind: "still_image",
    ordinal: 2,
    count: 3,
    label: "3 / 3",
  });
  assert.deepEqual(persistentCollectionOrdinalLocator(41), {
    direction: "current",
    locate_entry_id: null,
    locate_ordinal: 41,
  });
  assert.equal(persistentCollectionOrdinalLocator(-1), null);
  assert.equal(persistentCollectionOrdinalLocator(1.5), null);
});

test("persistent landed positions use the actual media projection and reject invalid wire", () => {
  const targets = [
    ["direct_image_display_unit", "still_image"],
    ["direct_video", "video"],
    ["direct_audio", "audio"],
  ];
  for (const [targetKind, positionKind] of targets) {
    assert.deepEqual(
      persistentCollectionLandedPosition(
        { kind: positionKind, ordinal: 2, count: 4 },
        { kind: targetKind }
      ),
      { kind: positionKind, ordinal: 2, count: 4, label: "3 / 4" }
    );
    assert.equal(
      persistentCollectionLandedPosition(
        { kind: "navigable_media", ordinal: 2, count: 4 },
        { kind: targetKind }
      ),
      null
    );
  }
  const image = { kind: "direct_image_display_unit" };
  for (const position of [
    { kind: "video", ordinal: 1, count: 3 },
    { kind: "still_image", ordinal: 3, count: 3 },
    { kind: "still_image", ordinal: -1, count: 3 },
    { kind: "still_image", ordinal: 0, count: 0 },
    { kind: "still_image", ordinal: 0.5, count: 3 },
    { kind: "still_image", ordinal: 0, count: Number.MAX_SAFE_INTEGER + 1 },
  ]) {
    assert.equal(persistentCollectionLandedPosition(position, image), null);
  }
});

test("prefix-external image route keeps its core image ordinal for the next seek", () => {
  const prefix = { entry_id: "prefix", source_identity: "a".repeat(64) };
  const outside = { entry_id: "outside", source_identity: "b".repeat(64) };
  const sparsePosition = persistentCollectionLandedPosition(
    { kind: "still_image", ordinal: 41, count: 90 },
    { kind: "direct_image_display_unit" }
  );
  const context = {
    rootBinding: { images: [{ persistent_identity: prefix }] },
    imageCount: 90,
    sparsePosition,
  };
  assert.deepEqual(persistentCollectionImagePosition(context, outside), sparsePosition);
  assert.deepEqual(persistentCollectionOrdinalLocator(sparsePosition.ordinal), {
    direction: "current", locate_entry_id: null, locate_ordinal: 41,
  });
  context.sparsePosition = persistentCollectionLandedPosition(
    { kind: "video", ordinal: 3, count: 8 },
    { kind: "direct_video" }
  );
  assert.equal(persistentCollectionImagePosition(context, outside), null);
});

test("session replacement retires persistent collection history without changing the route", () => {
  const previousHistory = globalThis.history;
  const historyCalls = [];
  const sessionAState = {
    mivRoute: true,
    navigatedInApp: true,
    unrelated: "keep",
    savedCollectionReturnIdentity: { entry_id: "old-return", source_identity: "a".repeat(64) },
    savedCollectionIdentity: { entry_id: "old-viewer", source_identity: "b".repeat(64) },
    savedCollectionChild: { collectionId: "old", sourceRouteSequence: 2 },
  };
  globalThis.history = {
    state: sessionAState,
    replaceState(next, title, url) {
      historyCalls.push({ next, title, url });
      this.state = next;
    },
  };
  try {
    const sessionA = "11111111111111111111111111111111";
    const sessionB = "22222222222222222222222222222222";
    applyRemoteSessionId(sessionA, () => {});
    globalThis.history.state = sessionAState;
    const routeBefore = globalThis.location.href;
    applyRemoteSessionId(sessionB, () => {});
    assert.deepEqual(globalThis.history.state, {
      mivRoute: true,
      navigatedInApp: true,
      unrelated: "keep",
    });
    assert.equal(historyCalls.at(-1).url, routeBefore);
  } finally {
    globalThis.history = previousHistory;
    applyRemoteSessionId("", () => {});
  }
  assert.deepEqual(historyStateWithoutPersistentCollectionSession(null), null);
  const oldEntry = {
    mivRoute: true,
    savedCollectionSessionEpoch: "epoch-a",
    savedCollectionReturnIdentity: { entry_id: "old", source_identity: "a".repeat(64) },
    savedCollectionIdentity: { entry_id: "old", source_identity: "a".repeat(64) },
    savedCollectionChild: { collectionId: "old", sourceRouteSequence: 1 },
  };
  assert.deepEqual(
    persistentCollectionHistoryStateForSession(oldEntry, "epoch-b"),
    { mivRoute: true }
  );
  assert.strictEqual(
    persistentCollectionHistoryStateForSession(oldEntry, "epoch-a"),
    oldEntry
  );
});

test("saved collection request current gate rejects session route and controller ABA", () => {
  const current = {
    aborted: false,
    controllerMatches: true,
    cacheEpoch: "epoch-2",
    expectedCacheEpoch: "epoch-2",
    requestSequence: 8,
    expectedRequestSequence: 8,
    routeHash: "#saved-collection/11111111-1111-4111-8111-111111111111",
    expectedRouteHash: "#saved-collection/11111111-1111-4111-8111-111111111111",
  };
  assert.equal(persistentCollectionRouteRequestIsCurrent(current), true);
  assert.equal(persistentCollectionRouteRequestIsCurrent({ ...current, cacheEpoch: "epoch-3" }), false);
  assert.equal(persistentCollectionRouteRequestIsCurrent({ ...current, requestSequence: 9 }), false);
  assert.equal(persistentCollectionRouteRequestIsCurrent({ ...current, controllerMatches: false }), false);
  assert.equal(persistentCollectionRouteRequestIsCurrent({ ...current, routeHash: "#home" }), false);
});

test("saved collection catalog owner drops an old session result and exposes truncation", async () => {
  const appState = { remoteSessionCacheEpoch: "epoch-1" };
  const requests = [];
  const installed = [];
  const owner = new SavedCollectionCatalogRequestOwner({
    requestJson(_path, _params, signal) {
      const request = deferred();
      requests.push({ ...request, signal });
      return request.promise;
    },
    appState,
    install: (value) => installed.push(value),
    fail: (error) => assert.fail(error),
  });
  const old = owner.refresh();
  appState.remoteSessionCacheEpoch = "epoch-2";
  const current = owner.refresh();
  assert.equal(requests[0].signal.aborted, true);
  requests[0].resolve({ catalog_revision: 1, collections: [{ name: "old" }] });
  requests[1].resolve({ catalog_revision: 2, collections: [{ name: "new" }] });
  await Promise.all([old, current]);
  assert.deepEqual(installed, [{ catalog_revision: 2, collections: [{ name: "new" }] }]);
  assert.equal(persistentCollectionCatalogTruncationText({
    truncated: true,
    limit: 37,
    collections: Array(37),
  }), "件数が多いため先頭 37 件を表示しています。");
});

test("persistent sparse viewer owns exactly one display unit and route sequence gates replies", () => {
  const first = {
    entry_id: "22222222-2222-4222-8222-222222222222",
    source_identity: "a".repeat(64),
    address: TEST_PAGE_ADDRESS,
    role: "navigation",
  };
  const second = {
    entry_id: "33333333-3333-4333-8333-333333333333",
    source_identity: "b".repeat(64),
    address: { path: testPath("second.jpg"), subresource: { kind: "file" } },
    role: "navigation",
  };
  const presentation = persistentSparseViewerPresentation({
    anchor: second,
    pages: [first, second],
    slice: "full",
    singleton_placement: "center",
  });
  assert.equal(presentation.entries.length, 2);
  assert.equal(presentation.group.navigationEntries.length, 2);
  const gate = {
    aborted: false,
    viewerMatches: true,
    viewerSequence: 7,
    expectedViewerSequence: 7,
    cacheEpoch: "epoch",
    expectedCacheEpoch: "epoch",
    collectionId: "collection",
    expectedCollectionId: "collection",
    routeSequence: 9,
    expectedRouteSequence: 9,
  };
  assert.equal(persistentCollectionResponseIsCurrent(gate), true);
  assert.equal(persistentCollectionResponseIsCurrent({ ...gate, routeSequence: 10 }), false);
});

test("persistent sparse targets must exactly match identities already present in the root prefix", () => {
  const identity = {
    entry_id: "22222222-2222-4222-8222-222222222222",
    source_identity: "a".repeat(64),
  };
  const partner = {
    entry_id: "33333333-3333-4333-8333-333333333333",
    source_identity: "b".repeat(64),
  };
  const first = { path: testPath("first.jpg"), subresource: { kind: "file" } };
  const second = { path: testPath("second.jpg"), subresource: { kind: "file" } };
  const roots = [
    { kind: "image", address: first, persistent_identity: identity },
    { kind: "image", address: second, persistent_identity: partner },
  ];
  const group = {
    kind: "direct_image_display_unit",
    group: {
      anchor: identity,
      pages: [
        { ...identity, address: first, role: "navigation" },
        { ...partner, address: second, role: "navigation" },
      ],
    },
  };
  assert.equal(persistentSparseTargetMatchesRootBinding(group, roots), true);
  assert.equal(persistentSparseTargetMatchesRootBinding({
    ...group,
    group: {
      ...group.group,
      pages: [group.group.pages[0], {
        ...group.group.pages[1],
        address: { path: testPath("wrong.jpg"), subresource: { kind: "file" } },
      }],
    },
  }, roots), false);
  assert.equal(persistentSparseTargetMatchesRootBinding({
    kind: "direct_video",
    identity,
    address: first,
  }, roots), false);
  assert.equal(persistentSparseTargetMatchesRootBinding({
    kind: "direct_audio",
    identity: { entry_id: "outside", source_identity: "c".repeat(64) },
    address: { path: testPath("outside.flac"), subresource: { kind: "file" } },
  }, roots), true, "prefix-external sparse targets remain self-contained");
});

test("persistent navigation queues same-direction inputs one by one and replaces reverse intent", async () => {
  const first = deferred();
  const calls = [];
  const queue = new PersistentCollectionNavigationQueue((step, intent, signal) => {
    calls.push({ step, intent, signal });
    return calls.length === 1 ? first.promise : Promise.resolve();
  });
  queue.enqueue(1, "same");
  queue.enqueue(1, "same");
  queue.enqueue(1, "same");
  assert.equal(calls.length, 1);
  first.resolve();
  await new Promise((resolve) => setTimeout(resolve, 0));
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.deepEqual(calls.map(({ step }) => step), [1, 1, 1]);

  const pending = deferred();
  const reverseCalls = [];
  const reverse = new PersistentCollectionNavigationQueue((step, intent, signal) => {
    reverseCalls.push({ step, intent, signal });
    return reverseCalls.length === 1 ? pending.promise : Promise.resolve();
  });
  reverse.enqueue(1, "viewer");
  reverse.enqueue(-1, "viewer");
  assert.equal(reverseCalls[0].signal.aborted, true);
  assert.equal(reverseCalls[1].step, -1);
  pending.resolve();
});

test("PIN login uses a text-capable mobile keyboard without text correction", () => {
  const pin = createPinLoginInput();
  assert.equal(pin.type, "password");
  assert.equal(pin.autocomplete, "current-password");
  assert.notEqual(pin.inputMode, "numeric");
  assert.equal(pin.autocapitalize, "none");
  assert.equal(pin.spellcheck, false);
  assert.equal(pin.placeholder, "6文字以上の PIN");
});

const viewTrimState = () => ({
  preference: "manual",
  effective_apply_mode: "book",
  book_settings: {
    enabled: true,
    spread_separate: false,
    single: { left: 0.01, top: 0.02, right: 0.03, bottom: 0.04 },
    spread_linked: { top: 0.05, bottom: 0.06, inner: 0.07, outer: 0.08 },
    spread_left: { left: 0, top: 0, right: 0, bottom: 0 },
    spread_right: { left: 0, top: 0, right: 0, bottom: 0 },
  },
});

test("view trim keeps the core book shape and switches spread controls without page state", () => {
  const normalized = normalizeRemoteViewTrimState(viewTrimState());
  assert.deepEqual(viewTrimSpreadControlKeys(normalized.book_settings, false), ["single"]);
  assert.deepEqual(viewTrimSpreadControlKeys(normalized.book_settings, true), ["spread_linked"]);

  const separate = setViewTrimSpreadSeparate(normalized, true);
  assert.deepEqual(viewTrimSpreadControlKeys(separate.book_settings, true), [
    "spread_left",
    "spread_right",
  ]);
  assert.deepEqual(separate.book_settings.spread_linked, normalized.book_settings.spread_linked);
  assert.equal("page_override" in separate, false);
});

test("view trim accepts four preferences and displays only the server effective mode", () => {
  for (const preference of ["follow_global", "none", "auto", "manual"]) {
    const value = { ...viewTrimState(), preference, effective_apply_mode: "none" };
    const normalized = normalizeRemoteViewTrimState(value);
    assert.equal(normalized.preference, preference);
    assert.equal(normalized.effective_apply_mode, "none");
  }
  assert.equal(normalizeRemoteViewTrimState({ ...viewTrimState(), preference: "book" }), null);
  assert.equal(normalizeRemoteViewTrimState({ ...viewTrimState(), effective_apply_mode: "page" }), null);
  const { effective_apply_mode, ...withoutEffectiveMode } = viewTrimState();
  assert.equal(normalizeRemoteViewTrimState(withoutEffectiveMode), null);
});

test("view trim mode changes retain manual values and wait for the server global readout", async () => {
  const panel = new ViewerViewTrimPanel();
  panel.root.querySelectorAll = () => [];
  panel.serverState = normalizeRemoteViewTrimState({
    ...viewTrimState(), effective_apply_mode: "auto",
  });
  panel.serverState.book_settings.enabled = false;
  const before = structuredClone(panel.serverState.book_settings);
  let commits = 0;
  panel.commit = async () => { commits += 1; };
  assert.deepEqual(panel.modeSelect.children.map((option) => option.value), [
    "follow_global", "none", "auto", "manual",
  ]);
  for (const preference of ["follow_global", "none", "auto", "manual"]) {
    panel.modeSelect.value = preference;
    panel.modeSelect.dispatchEvent({ type: "change" });
    assert.equal(panel.serverState.preference, preference);
    const expected = preference === "manual" ? { ...before, enabled: true } : before;
    assert.deepEqual(panel.serverState.book_settings, expected);
    assert.equal(panel.enabledInput.checked, expected.enabled);
    assert.equal(panel.modeSelect.children[0].textContent, "全体設定に従う");
    assert.equal(panel.controls.hidden, preference !== "manual");
  }
  assert.equal(commits, 4);
  for (const preference of ["follow_global", "none", "auto"]) {
    panel.modeSelect.value = preference;
    panel.modeSelect.dispatchEvent({ type: "change" });
    assert.deepEqual(panel.serverState.book_settings, { ...before, enabled: true });
  }
  assert.equal(commits, 7);
  for (const [effective_apply_mode, label] of [
    ["auto", "全体設定に従う（現在: 自動余白カット）"],
    ["none", "全体設定に従う（現在: トリムなし）"],
  ]) {
    panel.serverState = normalizeRemoteViewTrimState({
      ...viewTrimState(), preference: "follow_global", effective_apply_mode,
    });
    panel.renderState();
    assert.equal(panel.modeSelect.children[0].textContent, label);
  }
});

test("sort state accepts only server-provided options and keeps a visible lock reason", () => {
  const sort = normalizeRemoteGridSortState({
    selected: "DateDesc",
    options: [
      { value: "FileName", label: "ファイル名順", short_label: "名前" },
      { value: "DateDesc", label: "日付順（新しい順）", short_label: "日付↓" },
    ],
    locked_reason: "本として表示中は名前順固定です",
  });
  assert.equal(sort.selected, "DateDesc");
  assert.equal(sort.options.length, 2);
  assert.equal(sort.locked_reason, "本として表示中は名前順固定です");
  assert.equal(normalizeRemoteGridSortState({ selected: "Numeric", options: [] }), null);
  const rating = normalizeRemoteGridSortState({
    selected: "RatingDesc",
    options: [
      { value: "FileName", label: "名前（昇順）", short_label: "名前↑" },
      { value: "RatingDesc", label: "評価（高い順）", short_label: "評価↓" },
    ],
  });
  assert.equal(rating.selected, "RatingDesc");
  assert.equal(rating.options[1].label, "評価（高い順）");
});

test("session identity revocation tolerates a video viewer without page-load invalidation", () => {
  assert.doesNotThrow(() => invalidateViewerPendingLoad({ isVideoStreamViewer: true }));

  let invalidations = 0;
  invalidateViewerPendingLoad({
    invalidatePendingLoad() { invalidations += 1; },
  });
  assert.equal(invalidations, 1);
});

test("continuous video navigation stops at the end or wraps to the first video", () => {
  assert.equal(videoFileTargetIndex(0, 3, 1, false), 1);
  assert.equal(videoFileTargetIndex(2, 3, 1, false), -1);
  assert.equal(videoFileTargetIndex(2, 3, 1, true), 0);
});
test("open telemetry records the requested kind, media kind, and reached route", () => {
  const event = commandTelemetryEvent(
    {
      name: "open",
      payload: { kind: "media", mediaKind: "video" },
    },
    { detail: "grid_tile", openRoute: "media_video" },
    "mouse",
    "grid",
    true
  );

  assert.equal(event.payload.kind, "media");
  assert.equal(event.mediaKind, "video");
  assert.equal(event.open_route, "media_video");
  assert.equal(event.handled, true);

  const rejected = commandTelemetryEvent(
    { name: "open", payload: { kind: "image" } },
    { openRoute: "legacy_image_rejected" },
    "keyboard",
    "grid",
    false
  );
  assert.equal(rejected.payload.kind, "image");
  assert.equal(rejected.mediaKind, null);
  assert.equal(rejected.open_route, "legacy_image_rejected");
  assert.equal(rejected.handled, false);
});

test("browser double-tap telemetry keeps the recognized observation", () => {
  const event = browserDoubleTapTelemetryEvent({
    decision: "pair_recognized",
    elapsedMs: 222.34,
    distancePx: 5.678,
    isDoubleTap: true,
    suppressed: false,
    excluded: false,
    exclusionReason: null,
    cancelable: true,
  }, 7);

  assert.deepEqual(event, {
    type: "browser_double_tap",
    action: "suppression_decision",
    decision: "pair_recognized",
    tap_pair_sequence: 7,
    previous_tap_elapsed_ms: 222.3,
    previous_tap_distance_px: 5.7,
    recognized_double_tap: true,
    suppressed: false,
    excluded: false,
    exclusion_reason: null,
    event_cancelable: true,
  });
});

test("favorite search route preserves encoded query and kind", () => {
  for (const kind of ["all", "folder", "zip", "pdf"]) {
    const query = "表紙 / final% -draft";
    assert.deepEqual(parseRoute(favoriteSearchHash(query, kind)), {
      kind: "search",
      searchKind: kind,
      query,
    });
  }
});

test("drive list uses the core-owned collection route", () => {
  assert.deepEqual(parseRoute("#collection/drive_list"), {
    kind: "collection",
    collectionKind: "drive_list",
    value: "",
  });
});

test("collection image routes keep optional ids distinct from the image marker", () => {
  const smartId = "01234567-89ab-cdef-0123-456789abcdef";
  const imagePath = testPath("smart/sub folder/page #1.jpg");
  assert.deepEqual(parseRoute(`#collection/smart/${smartId}`), {
    kind: "collection",
    collectionKind: "smart",
    value: smartId,
  });
  assert.deepEqual(
    parseRoute(collectionImageHash("smart", smartId, imagePath)),
    {
      kind: "collection",
      collectionKind: "smart",
      value: smartId,
      imagePath,
    }
  );
  assert.deepEqual(parseRoute("#collection/rating/5"), {
    kind: "collection",
    collectionKind: "rating",
    value: "5",
  });
  assert.deepEqual(
    parseRoute(collectionImageHash("rating", "5", imagePath)),
    {
      kind: "collection",
      collectionKind: "rating",
      value: "5",
      imagePath,
    }
  );
  assert.deepEqual(
    parseRoute(collectionImageHash("reading_history", "", imagePath)),
    {
      kind: "collection",
      collectionKind: "reading_history",
      value: "",
      imagePath,
    }
  );
  const encoded = collectionImageHash("smart", smartId, imagePath);
  assert.match(encoded, /%2F/);
  assert.match(encoded, /%23/);
});

test("favorite search distinguishes empty, disabled, and unavailable states", () => {
  assert.equal(
    favoriteSearchEmptyMessage("ready", 0),
    "一致するフォルダ・ZIP・PDF はありませんでした。"
  );
  assert.match(favoriteSearchEmptyMessage("disabled", 0), /コンテナ索引が設定されていません/);
  assert.match(favoriteSearchEmptyMessage("unavailable", 0), /まだ利用できません/);
  assert.equal(favoriteSearchEmptyMessage("disabled", 1), "");
});

test("favorite search result title keeps the searched words on screen", () => {
  assert.equal(favoriteSearchResultTitle("表紙"), "「表紙」の検索結果");
  assert.equal(favoriteSearchResultTitle("  表紙  "), "「表紙」の検索結果");
  assert.equal(favoriteSearchResultTitle(""), "検索結果");
  // 丸めるのは表示だけ。文字単位で数えるので、サロゲートペアを割らない。
  const long = "あ".repeat(40);
  assert.equal(favoriteSearchResultTitle(long), `「${"あ".repeat(30)}…」の検索結果`);
  assert.equal(
    favoriteSearchResultTitle("🐈".repeat(31)),
    `「${"🐈".repeat(30)}…」の検索結果`
  );
});

test("favorite search runs only when the form is submitted", () => {
  const submissions = [];
  const controls = createFavoriteSearchForm(
    { query: "前回の語句", kind: "zip" },
    (value) => submissions.push(value)
  );
  assert.equal(controls.query.value, "前回の語句");
  assert.equal(controls.kind.value, "zip");

  controls.query.value = "次の語句";
  controls.query.dispatchEvent({ type: "input" });
  controls.kind.value = "pdf";
  controls.kind.dispatchEvent({ type: "change" });
  assert.deepEqual(submissions, []);

  let prevented = 0;
  controls.form.dispatchEvent({
    type: "submit",
    preventDefault() { prevented += 1; },
  });
  assert.equal(prevented, 1);
  assert.deepEqual(submissions, [{ query: "次の語句", kind: "pdf" }]);
});

test("tag route preserves encoded tag and every item kind", () => {
  for (const kind of [
    "all",
    "folder",
    "image",
    "video",
    "audio",
    "zip",
    "pdf",
    "archive",
  ]) {
    const tag = "表紙 / 仕上げ% #候補";
    assert.deepEqual(parseRoute(tagItemsHash(tag, kind)), {
      kind: "tag",
      tagKind: kind,
      tag,
    });
  }
});

test("tag filtering is local partial matching and switches to one flat section", () => {
  const all = [
    { name: "Landscape", count: 2 },
    { name: "夜景", count: 4 },
    { name: "風景", count: 6 },
  ];
  assert.deepEqual(filterRemoteTags(all, "景"), [all[1], all[2]]);
  assert.deepEqual(filterRemoteTags(all, "ｌａｎｄ"), [all[0]]);

  const filtered = tagBrowsePresentation({ all }, "景");
  assert.equal(filtered.mode, "flat");
  assert.equal(filtered.sections.length, 1);
  assert.deepEqual(filtered.sections[0].choices, [all[1], all[2]]);

  const sections = tagBrowsePresentation({
    pinned: [all[0]],
    recent: [all[1]],
    popular: [all[2]],
    all,
  }, "");
  assert.equal(sections.mode, "sections");
  assert.deepEqual(sections.sections.map((section) => section.title), [
    "ピン留め",
    "最近",
    "よく使う",
  ]);
});

test("tag item states and title keep the requested tag visible", () => {
  assert.equal(
    tagItemsEmptyMessage("ready", 0),
    "このタグの項目は見つかりませんでした。"
  );
  assert.equal(tagItemsEmptyMessage("empty", 0), "タグはまだ 1 つもありません。");
  assert.equal(tagItemsEmptyMessage("unavailable", 0), "タグをまだ利用できません。");
  assert.equal(tagItemsEmptyMessage("unavailable", 1), "");
  assert.equal(tagItemsResultTitle("風景"), "「#風景」の項目");
  assert.equal(tagItemsResultTitle("#風景"), "「#風景」の項目");
  const long = "あ".repeat(40);
  assert.equal(
    tagItemsResultTitle(long),
    `「#${"あ".repeat(29)}…」の項目`
  );
});

test("automatic tag choices show AI and search English while legacy choices search their label", () => {
  const manual = { name: "青空", count: 3 };
  const automatic = { name: "青空", count: 4, source: "ai", query: "blue_sky" };
  assert.equal(remoteTagChoiceLabel(manual), "#青空");
  assert.equal(remoteTagChoiceQuery(manual), "青空");
  assert.equal(remoteTagChoiceLabel(automatic), "#青空 [AI]");
  assert.equal(remoteTagChoiceQuery(automatic), "blue_sky");
  assert.deepEqual(filterRemoteTags([manual, automatic], "blue"), [automatic]);
  assert.deepEqual(filterRemoteTags([manual, automatic], "青空"), [manual, automatic]);
  assert.deepEqual(parseRoute(tagItemsHash(remoteTagChoiceQuery(automatic), "image")), {
    kind: "tag", tagKind: "image", tag: "blue_sky",
  });
  assert.equal(remoteTagChoiceQuery({ ...manual, source: "manual", query: null }), "青空");
});

test("legacy image telemetry resolves rejection and folder route without entryIndex", () => {
  assert.equal(
    resolveLegacyImageOpenRoute({ kind: "image", imageIndex: -1 }, 3, false),
    "legacy_image_rejected"
  );
  assert.equal(
    resolveLegacyImageOpenRoute({ kind: "image", imageIndex: 1 }, 3, false),
    "folder_image"
  );
  assert.equal(
    resolveLegacyImageOpenRoute({ kind: "image", imageIndex: 1 }, 3, true),
    "collection_image"
  );
});

test("a folder-list video uses its absorbed sidecar as the thumbnail source", () => {
  const video = {
    path: testPath("movies/clip.mp4"),
    subresource: { kind: "file" },
  };
  const sidecar = {
    path: testPath("movies/clip.jpg"),
    subresource: { kind: "file" },
  };
  assert.equal(
    thumbnailAddressForEntry({ address: video, thumbnail_address: sidecar }),
    sidecar
  );
  assert.equal(thumbnailAddressForEntry({ address: video }), video);
  assert.deepEqual(
    thumbnailRequestQueryForEntry(
      { address: video, thumbnail_address: sidecar },
      { w: 256, epoch: 7 }
    ),
    {
      path: video.path,
      w: 256,
      epoch: 7,
      thumbnail_source_path: sidecar.path,
    }
  );
});

test("grid return identity matches collection and addressed forms of the same item", () => {
  const address = {
    path: testPath("album/child"),
    subresource: { kind: "file" },
  };
  assert.equal(
    gridReturnItemIdentity({
      kind: "folder",
      path: address.path,
    }),
    gridReturnItemIdentity({ kind: "folder", address })
  );
});

test("book bookmark rows preserve DB order and keep hint separate from resolved target", () => {
  const address = (pageNumber) => ({
    path: testPath("book.pdf"),
    subresource: { kind: "pdf_page", page_number: pageNumber },
  });
  const context = {
    path: testPath("book.pdf"),
    subresource: { kind: "file" },
  };
  const list = normalizeRemoteBookBookmarkList({
    supported: true,
    visibility_notice: "再変換後に表示できます",
    rows: [
      {
        id: 20,
        title: "後半",
        page_index_hint: 99,
        page_label: "100 ページ",
        target: {
          address: address(4),
          context_address: context,
          item_index: 4,
        },
      },
      {
        id: 10,
        title: null,
        page_index_hint: 7,
        page_label: "missing.jpg",
        target: null,
      },
    ],
  });

  assert.equal(list.supported, true);
  assert.equal(list.visibilityNotice, "再変換後に表示できます");
  assert.equal(normalizeRemoteBookBookmarkList({ supported: true, rows: [] }).visibilityNotice, null);
  assert.deepEqual(list.rows.map((row) => row.id), [20, 10]);
  assert.equal(remoteBookBookmarkDisplayPage(list.rows[0]), 5);
  assert.equal(remoteBookBookmarkDisplayPage(list.rows[1]), 8);
  assert.equal(list.rows[1].target, null);
  assert.equal(
    remoteBookBookmarkTargetEntryIndex(
      [{ kind: "image", address: address(3) }, { kind: "image", address: address(4) }],
      list.rows[0].target.address
    ),
    1
  );
  assert.equal(remoteBookBookmarkTargetEntryIndex([], list.rows[0].target.address), -1);
});


test("container opening resumes the matching page and otherwise falls back safely", () => {
  const page = (pageNumber) => ({
    kind: "image",
    address: {
      path: testPath("book.pdf"),
      subresource: { kind: "pdf_page", page_number: pageNumber },
    },
  });
  const images = [page(0), page(1), page(2)];

  assert.equal(containerInitialImageIndex({
    openMode: "resume_page",
    resumePage: images[1].address,
    images,
  }), 1);
  assert.equal(containerInitialImageIndex({
    openMode: "resume_page",
    resumePage: page(20).address,
    images,
  }), 0);
  assert.equal(containerInitialImageIndex({
    openMode: "first_page",
    resumePage: images[2].address,
    images,
  }), 0);
  assert.equal(containerInitialImageIndex({
    openMode: "grid",
    resumePage: images[1].address,
    images,
  }), -1);
  for (const resumeRefusal of ["saved_page_unavailable", "legacy_position_unverified"]) {
    assert.equal(containerInitialImageIndex({
      openMode: "grid",
      resumePage: null,
      resumeRefusal,
      images,
    }), -1);
    assert.match(containerResumeRefusalNotice(resumeRefusal), /一覧からページを選んでください/);
    for (const openMode of ["first_page", "resume_page"]) {
      assert.equal(containerInitialImageIndex({
        openMode,
        resumePage: null,
        resumeRefusal,
        images,
      }), 0, "the server's inner-book Page decision owns refusal fallback");
      assert.match(containerResumeRefusalNotice(resumeRefusal, openMode), /先頭ページから表示します/);
    }
  }
  assert.equal(containerResumeRefusalNotice(null), "");
});

test("a collection root returns to its list without exposing a root kind", () => {
  assert.equal(rootOpenReturnHash({
    hasCollection: true,
    atFavoriteRoot: true,
    collectionHash: "#collection/rating/5",
    fallbackHash: "#folder/root",
  }), "#collection/rating/5");
  assert.equal(rootOpenReturnHash({
    hasCollection: true,
    atFavoriteRoot: false,
    collectionHash: "#collection/rating/5",
    fallbackHash: "#folder/favorite/books",
  }), "#folder/favorite/books");
});

test("every iPhone viewer menu page stays within the fixed action limit", () => {
  for (const hasContainer of [false, true]) {
    const definitions = viewerMenuDefinitions({ hasContainer, barsVisible: true });
    for (const [page, definition] of Object.entries(definitions)) {
      assert.ok(
        definition.actions.length <= VIEWER_MENU_MAX_ACTIONS,
        `${page} has ${definition.actions.length} actions`
      );
    }
    const main = definitions.main.actions;
    const mainNames = main.map(([name]) => name);
    assert.equal(mainNames.includes("prev_page"), false);
    assert.equal(mainNames.includes("next_page"), false);
    assert.equal(mainNames.includes("zoom_in"), false);
    assert.equal(mainNames.includes("zoom_out"), false);
    assert.equal(mainNames.includes("logout"), true);
    assert.equal(
      main.filter(([, , , payload]) => payload?.menuPage === "rating").length,
      1
    );
  }
});

test("viewer display menu contains only controls for the current view", () => {
  const definitions = viewerMenuDefinitions({
    hasContainer: true,
    barsVisible: true,
  });
  const displayEntry = definitions.main.actions.find(
    ([, , , payload]) => payload?.menuPage === "display"
  );
  assert.deepEqual(displayEntry.slice(1, 3), ["表示", "フィット / 原寸"]);
  assert.equal(definitions.display.title, "表示");
  assert.deepEqual(
    definitions.display.actions.map(([name, label]) => [name, label]),
    [
      ["menu_page_back", "操作メニューへ戻る"],
      ["zoom_reset", "ズームを戻す"],
      ["fit_page", "全体フィット"],
      ["fit_width", "幅フィット"],
      ["fit_original", "原寸 (100%)"],
    ]
  );
});

test("still-image panel exposes the agreed tabs in desktop order", () => {
  assert.deepEqual(
    VIEWER_PANEL_TABS.map(({ id, label }) => [id, label]),
    [
      ["functions", "機能"],
      ["adjustment", "画像補正"],
      ["view_trim", "表示トリム"],
      ["bookmarks", "ブックマーク"],
    ]
  );
});

test("adjustment panel exposes only implemented sections in desktop order", () => {
  assert.deepEqual(
    ADJUSTMENT_PANEL_TABS.map(({ id, label }) => [id, label]),
    [
      ["color_tone", "色調"],
      ["ai", "AI"],
      ["colorize", "カラー化"],
      ["post_filter", "フィルタ"],
    ]
  );
});

test("adjustment tabs keep shared actions outside and preserve range pointer handlers", () => {
  const panel = new ViewerAdjustmentPanel();
  assert.deepEqual(panel.root.children, [
    panel.targetRow,
    panel.scopeFieldset,
    panel.tabList,
    panel.colorTonePanel,
    panel.aiSection,
    panel.colorizeSection,
    panel.postFilterSection,
    panel.resetButton,
    panel.status,
  ]);
  assert.equal(panel.selectedTab, "color_tone");
  assert.equal(panel.colorTonePanel.hidden, false);
  assert.equal(panel.aiSection.hidden, true);
  assert.equal(panel.colorizeSection.hidden, true);
  assert.equal(panel.postFilterSection.hidden, true);

  panel.selectTab("ai");
  assert.equal(panel.colorTonePanel.hidden, true);
  assert.equal(panel.aiSection.hidden, false);
  assert.equal(panel.colorizeSection.hidden, true);
  assert.equal(panel.postFilterSection.hidden, true);
  for (const controls of [panel.controls, panel.colorizeControls]) {
    for (const { input } of controls.values()) {
      assert.ok(input.listeners.has("pointerdown"));
      assert.ok(input.listeners.has("pointermove"));
      assert.ok(input.listeners.has("pointerup"));
    }
  }
});

test("MangaJaNai planned label refreshes from server state on adjustment reload", async () => {
  const panel = new ViewerAdjustmentPanel();
  panel.currentTarget = () => ({ address: TEST_PAGE_ADDRESS, identity: "mangajanai-reload" });
  const originalFetch = globalThis.fetch;
  let label = "白黒漫画モデル: モノクロのページだけ / 自動 (適用予定)";
  let enabled = true;
  let reloads = 0;
  globalThis.fetch = async (_url, options) => {
    assert.equal(JSON.parse(options.body).kind, "get_adjustment_state");
    reloads += 1;
    return new Response(JSON.stringify({ adjustment_state: {
      selected_scope: "standard",
      standard_available: true,
      effective_values: {},
      effective_ai_enabled: enabled,
      read_only: { manga_overlay_label: label },
    } }), { status: 200, headers: { "Content-Type": "application/json" } });
  };
  try {
    await panel.refresh();
    assert.equal(panel.aiAvailability.textContent, `この設定では、表示時に AI 処理を行います。 ${label}`);
    label = "白黒漫画モデル: すべてのページ / 2 倍 (適用予定)";
    await panel.refresh();
    assert.equal(panel.aiAvailability.textContent, `この設定では、表示時に AI 処理を行います。 ${label}`);
    await panel.refresh();
    assert.equal(panel.aiAvailability.textContent, `この設定では、表示時に AI 処理を行います。 ${label}`);
    label = null;
    enabled = false;
    await panel.refresh();
    assert.equal(panel.aiAvailability.textContent, "この設定では、表示時に AI 処理を行いません。");
    assert.equal(reloads, 4);
  } finally {
    globalThis.fetch = originalFetch;
  }
});

test("post filter groups keep server order and show the paint-time note once in basic", async () => {
  const panel = new ViewerAdjustmentPanel();
  const catalog = normalizeRemotePostFilterState({
    selected: "nearest",
    groups: [
      {
        label: "基本",
        options: [
          { value: "none", label: "標準（補間あり）", rewrites_pixels: false },
          { value: "nearest", label: "ニアレスト（補間なし）", rewrites_pixels: false },
        ],
      },
      {
        label: "CRT",
        options: [
          { value: "crt_simple", label: "CRT シンプル（控えめ）", rewrites_pixels: true },
        ],
      },
    ],
  });
  panel.syncPostFilterControls(catalog);

  assert.deepEqual(
    panel.postFilterGroups.children.map((group) => group.children[0].textContent),
    ["基本", "CRT"]
  );
  assert.deepEqual(panel.postFilterInputs.map((input) => input.value), [
    "none",
    "nearest",
    "crt_simple",
  ]);
  assert.deepEqual(
    panel.postFilterGroups.children.flatMap((group) =>
      group.children[1].children.map((option) => option.children[1].textContent)
    ),
    ["標準（補間あり）", "ニアレスト（補間なし）", "CRT シンプル（控えめ）"]
  );
  const note = "本体の画面での拡大方法を決める項目です。リモートの表示は変わりません。";
  const descendantText = (node) => [
    node.textContent,
    ...node.children.flatMap(descendantText),
  ];
  assert.equal(descendantText(panel.postFilterGroups).filter((text) => text === note).length, 1);
  assert.equal(panel.postFilterGroups.children[0].children.some((child) => child.textContent === note), true);

  let commits = 0;
  panel.commitCurrent = async () => { commits += 1; };
  const crtInput = panel.postFilterInputs[2];
  panel.setDisabled(true);
  crtInput.checked = true;
  crtInput.dispatchEvent({ type: "change" });
  await Promise.resolve();
  assert.equal(commits, 0);
  assert.equal(panel.values.post_filter, "nearest");

  panel.setDisabled(false);
  crtInput.dispatchEvent({ type: "change" });
  await Promise.resolve();
  assert.equal(commits, 1);
  assert.equal(panel.values.post_filter, "crt_simple");
});

test("adjustment touch cancellation restores the starting value without committing", () => {
  const panel = new ViewerAdjustmentPanel();
  let previewCalls = 0;
  let commitCalls = 0;
  panel.queuePreview = () => { previewCalls += 1; };
  panel.commitCurrent = async () => { commitCalls += 1; };

  const cases = [
    {
      input: panel.controls.get("brightness").input,
      read: () => panel.values.brightness,
    },
    {
      input: panel.colorizeControls.get("mono_tolerance").input,
      read: () => panel.values.colorize.mono_tolerance,
    },
  ];
  let pointerId = 10;
  for (const target of cases) {
    const input = target.input;
    input.disabled = false;
    input.getBoundingClientRect = () => ({ left: 0, width: 200 });
    input.focus = () => {};
    input.setPointerCapture = () => {};
    input.hasPointerCapture = () => false;
    input.releasePointerCapture = () => {};
    const startingValue = target.read();
    const previewsBefore = previewCalls;
    let prevented = 0;
    const pointerEvent = (type, clientX, cancelable = true) => ({
      type,
      pointerId,
      pointerType: "touch",
      isPrimary: true,
      button: 0,
      clientX,
      clientY: 20,
      cancelable,
      preventDefault() { prevented += 1; },
      stopPropagation() {},
    });

    input.dispatchEvent(pointerEvent("pointerdown", 80));
    input.dispatchEvent(pointerEvent("pointermove", 120));
    assert.notEqual(target.read(), startingValue);
    input.dispatchEvent(pointerEvent("pointercancel", 120, false));

    assert.equal(target.read(), startingValue);
    assert.equal(panel.dirty, false);
    assert.equal(previewCalls - previewsBefore, 2);
    assert.equal(commitCalls, 0);
    assert.equal(prevented, 0);
    pointerId += 1;
  }
});

test("adjustment horizontal touch drag still previews and commits", () => {
  const panel = new ViewerAdjustmentPanel();
  const input = panel.controls.get("brightness").input;
  input.getBoundingClientRect = () => ({ left: 0, width: 200 });
  input.focus = () => {};
  input.setPointerCapture = () => {};
  input.hasPointerCapture = () => true;
  input.releasePointerCapture = () => {};
  let previewCalls = 0;
  let commitCalls = 0;
  let prevented = 0;
  panel.queuePreview = () => { previewCalls += 1; };
  panel.commitCurrent = async () => { commitCalls += 1; };
  const pointerEvent = (type, clientX) => ({
    type,
    pointerId: 20,
    pointerType: "touch",
    isPrimary: true,
    button: 0,
    clientX,
    clientY: 20,
    cancelable: true,
    preventDefault() { prevented += 1; },
    stopPropagation() {},
  });

  input.dispatchEvent(pointerEvent("pointerdown", 80));
  input.dispatchEvent(pointerEvent("pointermove", 120));
  input.dispatchEvent(pointerEvent("pointerup", 120));

  assert.notEqual(panel.values.brightness, 0);
  assert.equal(panel.dirty, false);
  assert.equal(previewCalls, 1);
  assert.equal(commitCalls, 1);
  assert.equal(prevented, 0);
});

test("adjustment pointer tap is absolute while drag remains relative", () => {
  const panel = new ViewerAdjustmentPanel();
  let previewCalls = 0;
  let commitCalls = 0;
  panel.queuePreview = () => { previewCalls += 1; };
  panel.commitCurrent = async () => { commitCalls += 1; };
  const cases = [
    {
      input: panel.controls.get("brightness").input,
      read: () => panel.values.brightness,
      tapValue: 50,
    },
    {
      input: panel.colorizeControls.get("mono_tolerance").input,
      read: () => panel.values.colorize.mono_tolerance,
      tapValue: 48,
    },
  ];
  let pointerId = 30;
  for (const target of cases) {
    const input = target.input;
    input.disabled = false;
    input.getBoundingClientRect = () => ({ left: 0, width: 200 });
    input.focus = () => {};
    input.setPointerCapture = () => {};
    input.hasPointerCapture = () => false;
    input.releasePointerCapture = () => {};
    const pointerEvent = (type, clientX) => ({
      type,
      pointerId,
      pointerType: "mouse",
      isPrimary: true,
      button: 0,
      clientX,
      clientY: 20,
      cancelable: true,
      preventDefault() {},
      stopPropagation() {},
    });
    input.dispatchEvent(pointerEvent("pointerdown", 150));
    input.dispatchEvent(pointerEvent("pointerup", 153));
    assert.equal(target.read(), target.tapValue);
    pointerId += 1;
  }
  assert.equal(previewCalls, 2);
  assert.equal(commitCalls, 2);

  const input = panel.controls.get("brightness").input;
  input.dispatchEvent({
    type: "pointerdown",
    pointerId,
    pointerType: "mouse",
    isPrimary: true,
    button: 0,
    clientX: 180,
    clientY: 20,
    cancelable: true,
    preventDefault() {},
    stopPropagation() {},
  });
  input.dispatchEvent({
    type: "pointerup",
    pointerId,
    pointerType: "mouse",
    clientX: 200,
    clientY: 20,
    cancelable: true,
    preventDefault() {},
    stopPropagation() {},
  });
  assert.equal(panel.values.brightness, 70, "drag adds travel to the starting value");
});

test("view trim pointer tap is absolute, drag is relative, and cancellation restores", () => {
  const panel = new ViewerViewTrimPanel();
  panel.serverState = normalizeRemoteViewTrimState(viewTrimState());
  let commitCalls = 0;
  let prevented = 0;
  panel.commit = async () => { commitCalls += 1; };
  const row = panel.marginControl("single", "left");
  const input = row.children[1];
  input.getBoundingClientRect = () => ({ left: 0, width: 200 });
  input.focus = () => {};
  input.setPointerCapture = () => {};
  input.hasPointerCapture = () => false;
  input.releasePointerCapture = () => {};
  let pointerId = 40;
  const pointerEvent = (type, clientX) => ({
    type,
    pointerId,
    pointerType: "touch",
    isPrimary: true,
    button: 0,
    clientX,
    clientY: 20,
    cancelable: type !== "pointercancel",
    preventDefault() { prevented += 1; },
    stopPropagation() {},
  });

  input.dispatchEvent(pointerEvent("pointerdown", 100));
  input.dispatchEvent(pointerEvent("pointerup", 103));
  assert.equal(panel.serverState.book_settings.single.left, 0.1);
  assert.equal(commitCalls, 1);

  pointerId += 1;
  input.dispatchEvent(pointerEvent("pointerdown", 150));
  input.dispatchEvent(pointerEvent("pointermove", 170));
  input.dispatchEvent(pointerEvent("pointerup", 170));
  assert.equal(panel.serverState.book_settings.single.left, 0.12);
  assert.equal(commitCalls, 2);

  pointerId += 1;
  input.dispatchEvent(pointerEvent("pointerdown", 120));
  input.dispatchEvent(pointerEvent("pointermove", 180));
  assert.notEqual(panel.serverState.book_settings.single.left, 0.12);
  input.dispatchEvent(pointerEvent("pointercancel", 180));
  assert.equal(panel.serverState.book_settings.single.left, 0.12);
  assert.equal(commitCalls, 2);
  assert.equal(prevented, 0, "touch must remain available to the vertical pan owner");
});

test("adjustment preview keeps one request in flight and coalesces to the latest value", async () => {
  let releaseFirst;
  const firstGate = new Promise((resolve) => { releaseFirst = resolve; });
  const started = [];
  const completed = [];
  let active = 0;
  let maxActive = 0;
  const queue = new LatestOnlyTaskQueue(async (value) => {
    active += 1;
    maxActive = Math.max(maxActive, active);
    started.push(value);
    if (value === 1) await firstGate;
    completed.push(value);
    active -= 1;
  });

  const first = queue.enqueue(1);
  await Promise.resolve();
  const second = queue.enqueue(2);
  const third = queue.enqueue(3);
  releaseFirst();
  for (let attempt = 0; attempt < 20 && completed.length < 2; attempt += 1) {
    await new Promise((resolve) => setTimeout(resolve, 0));
  }

  assert.deepEqual(started, [1, 3]);
  assert.deepEqual(completed, [1, 3]);
  assert.equal(maxActive, 1);
  assert.deepEqual(await Promise.all([first, second, third]), [
    { outcome: ViewerGroupLoadOutcome.APPLIED },
    { outcome: ViewerGroupLoadOutcome.SUPERSEDED },
    { outcome: ViewerGroupLoadOutcome.APPLIED },
  ]);
});

test("container-style latest-only refresh always displays the last grouping", async () => {
  const firstGate = deferred();
  const displayedGroups = [];
  const queue = new LatestOnlyTaskQueue(async ({ mode, groups }) => {
    if (mode === "single") await firstGate.promise;
    displayedGroups.push(groups);
  });

  const single = queue.enqueue({ mode: "single", groups: [[0], [1], [2], [3]] });
  await Promise.resolve();
  const staleSpread = queue.enqueue({ mode: "ltr", groups: [[0, 1], [2, 3]] });
  const latestSpread = queue.enqueue({ mode: "rtl", groups: [[1, 0], [3, 2]] });
  firstGate.resolve();

  assert.deepEqual(await Promise.all([single, staleSpread, latestSpread]), [
    { outcome: ViewerGroupLoadOutcome.APPLIED },
    { outcome: ViewerGroupLoadOutcome.SUPERSEDED },
    { outcome: ViewerGroupLoadOutcome.APPLIED },
  ]);
  assert.deepEqual(displayedGroups, [
    [[0], [1], [2], [3]],
    [[1, 0], [3, 2]],
  ]);
});

test("latest-only refresh distinguishes failure from supersede", async () => {
  const firstGate = deferred();
  const queue = new LatestOnlyTaskQueue(async (value) => {
    if (value === "active") await firstGate.promise;
    if (value === "failure") throw new Error("container refresh failed");
  });

  const active = queue.enqueue("active");
  await Promise.resolve();
  const superseded = queue.enqueue("superseded");
  const failure = queue.enqueue("failure");
  firstGate.resolve();

  assert.deepEqual(await active, { outcome: ViewerGroupLoadOutcome.APPLIED });
  assert.deepEqual(await superseded, { outcome: ViewerGroupLoadOutcome.SUPERSEDED });
  assert.deepEqual(await failure, {
    outcome: ViewerGroupLoadOutcome.FAILED,
    message: "container refresh failed",
  });
});

test("container refresh records the internal exception but returns only Japanese feedback", async () => {
  const errors = [];
  setRuntimeTestErrorObserver((event) => errors.push(event));
  const internal = new TypeError("cancelPendingCenterTap is not a function");
  const request = { renderTrigger: "spread_refresh" };
  const queue = new LatestOnlyTaskQueue(
    async () => { throw internal; },
    (error, failedRequest) => reportContainerSpreadRefreshError(
      error,
      failedRequest,
      {
        reason: ContainerSpreadRefreshExitReason.UNEXPECTED_ERROR,
        stage: "viewer_update",
      }
    )
  );
  try {
    const result = await queue.enqueue(request);
    assert.deepEqual(result, {
      outcome: ViewerGroupLoadOutcome.FAILED,
      reason: ContainerSpreadRefreshExitReason.UNEXPECTED_ERROR,
      message: "見開き表示を更新できませんでした。",
    });
    assert.doesNotMatch(result.message, /cancelPendingCenterTap|TypeError|not a function/);
    assert.equal(errors.length, 1);
    assert.equal(errors[0].category, "spread_refresh_error");
    assert.equal(errors[0].error, internal);
    assert.match(errors[0].error.stack, /cancelPendingCenterTap is not a function/);
    assert.deepEqual(errors[0].extra, {
      reason: ContainerSpreadRefreshExitReason.UNEXPECTED_ERROR,
      stage: "viewer_update",
      render_trigger: "spread_refresh",
    });
  } finally {
    setRuntimeTestErrorObserver(null);
  }
});

test("viewer update context exits keep each pre-load reason distinct", () => {
  assert.equal(
    viewerImageUpdateContextExitReason({ viewerMatches: false }),
    ViewerImageUpdateExitReason.VIEWER_CHANGED_BEFORE_GROUP_LOAD
  );
  assert.equal(
    viewerImageUpdateContextExitReason({ sessionMatches: false }),
    ViewerImageUpdateExitReason.SESSION_CHANGED_BEFORE_GROUP_LOAD
  );
  assert.equal(
    viewerImageUpdateContextExitReason({ cacheEpochMatches: false }),
    ViewerImageUpdateExitReason.CACHE_EPOCH_CHANGED_BEFORE_GROUP_LOAD
  );
  assert.equal(
    viewerImageUpdateContextExitReason({ groupMatches: false }),
    ViewerImageUpdateExitReason.GROUP_CHANGED_BEFORE_GROUP_LOAD
  );
  assert.equal(viewerImageUpdateContextExitReason(), null);
});

test("identical container-style refreshes join the active owner", async () => {
  const gate = deferred();
  let runs = 0;
  const sameTask = (left, right) =>
    left.viewer === right.viewer &&
    left.address === right.address &&
    left.forceSinglePage === right.forceSinglePage;
  const queue = new LatestOnlyTaskQueue(async () => {
    runs += 1;
    await gate.promise;
  }, () => {}, sameTask);
  const viewer = {};
  const first = queue.enqueue({ viewer, address: "book", forceSinglePage: false });
  const duplicate = queue.enqueue({ viewer, address: "book", forceSinglePage: false });

  assert.strictEqual(duplicate, first);
  gate.resolve();
  assert.deepEqual(await Promise.all([first, duplicate]), [
    { outcome: ViewerGroupLoadOutcome.APPLIED },
    { outcome: ViewerGroupLoadOutcome.APPLIED },
  ]);
  assert.equal(runs, 1);
});

test("page load queue emits one busy interval across pending replacements", async () => {
  const started = [];
  const busy = [];
  const events = [];
  let releaseFirst;
  const firstGate = new Promise((resolve) => { releaseFirst = resolve; });
  const queue = new LatestPageLoadQueue(
    async (value) => {
      started.push(value);
      events.push(`run:${value}`);
      if (value === 1) await firstGate;
      return { outcome: ViewerGroupLoadOutcome.APPLIED };
    },
    () => {},
    (value) => {
      busy.push(value);
      events.push(`busy:${value}`);
    }
  );

  const first = queue.request(1);
  const second = queue.request(2);
  const third = queue.request(3);
  assert.deepEqual(started, [1]);
  assert.deepEqual(busy, [true]);
  assert.deepEqual(events, ["busy:true", "run:1"]);
  releaseFirst();
  assert.deepEqual(await Promise.all([first, second, third]), [
    { outcome: ViewerGroupLoadOutcome.SUPERSEDED },
    { outcome: ViewerGroupLoadOutcome.SUPERSEDED },
    { outcome: ViewerGroupLoadOutcome.APPLIED },
  ]);
  assert.deepEqual(started, [1, 3]);
  assert.deepEqual(busy, [true, false]);
  assert.deepEqual(events, ["busy:true", "run:1", "run:3", "busy:false"]);
});

test("page load queue clear resolves active and pending requests as superseded", async () => {
  let releaseActive;
  const activeGate = new Promise((resolve) => { releaseActive = resolve; });
  const discarded = [];
  const queue = new LatestPageLoadQueue(
    async (value) => {
      if (value === "active") await activeGate;
      return { outcome: ViewerGroupLoadOutcome.APPLIED };
    },
    () => {},
    () => {},
    (value, reason) => discarded.push({ value, reason })
  );
  const active = queue.request("active");
  const pending = queue.request("pending");

  queue.clear();
  releaseActive();
  assert.deepEqual(await Promise.all([active, pending]), [
    { outcome: ViewerGroupLoadOutcome.SUPERSEDED },
    { outcome: ViewerGroupLoadOutcome.SUPERSEDED },
  ]);
  assert.deepEqual(discarded, [
    { value: "pending", reason: "queue_cleared" },
  ]);
});

test("page load queue rejects a current run error but hides an old failed result", async () => {
  const expected = new Error("queue worker failed");
  const rejecting = new LatestPageLoadQueue(async () => { throw expected; });
  await assert.rejects(rejecting.request("current"), expected);

  let releaseOld;
  const oldGate = new Promise((resolve) => { releaseOld = resolve; });
  const queue = new LatestPageLoadQueue(async (value) => {
    if (value === "old") {
      await oldGate;
      return {
        outcome: ViewerGroupLoadOutcome.FAILED,
        message: "old request failed",
      };
    }
    return { outcome: ViewerGroupLoadOutcome.APPLIED };
  });
  const old = queue.request("old");
  const current = queue.request("current");
  releaseOld();
  assert.deepEqual(await Promise.all([old, current]), [
    { outcome: ViewerGroupLoadOutcome.SUPERSEDED },
    { outcome: ViewerGroupLoadOutcome.APPLIED },
  ]);
});

function adapterPageRequest(cacheKey) {
  return {
    cacheKey,
    cacheable: true,
    url: "/api/page?generation=test-1&w=1024",
    address: TEST_PAGE_ADDRESS,
    remoteStateGeneration: "test-1",
    remoteSessionId: TEST_SESSION_ID,
    width: 1024,
  };
}

test("RAW skip requires session and generation attestation before returning typed skip", async () => {
  const savedFetch = globalThis.fetch;
  const headers = {
    "X-mIV-Page-Skip": "raw-prefetch",
    "X-mIV-Remote-Session": TEST_SESSION_ID,
    "X-mIV-Remote-State-Generation": "test-1",
  };
  const request = adapterPageRequest("raw-skip");
  try {
    globalThis.fetch = async () => new Response(null, { status: 204, headers });
    assert.deepEqual(await fetchPageResource(request, new AbortController().signal, true), {
      kind: "skipped",
    });
    globalThis.fetch = async () => new Response(null, { status: 204, headers: {
      ...headers, "X-mIV-Remote-Session": "other",
    } });
    await assert.rejects(fetchPageResource(request, new AbortController().signal, true),
      (error) => error.code === "remote_session_unattested");
    globalThis.fetch = async () => new Response(null, { status: 204, headers: {
      "X-mIV-Page-Skip": "raw-prefetch",
      "X-mIV-Remote-Session": TEST_SESSION_ID,
    } });
    await assert.rejects(fetchPageResource(request, new AbortController().signal, true),
      (error) => error.code === "remote_state_generation_unattested");
  } finally {
    globalThis.fetch = savedFetch;
  }
});

test("display congestion retries do not emit per-attempt fetch errors", async () => {
  const savedFetch = globalThis.fetch;
  const errors = [];
  setRuntimeTestErrorObserver((event) => errors.push(event));
  const request = adapterPageRequest("raw-busy");
  try {
    globalThis.fetch = async () => new Response(JSON.stringify({
      error: "raw_busy", message: "busy",
    }), { status: 503, headers: { "Content-Type": "application/json" } });
    await assert.rejects(fetchPageResource(request, new AbortController().signal, false, () => true));
    assert.deepEqual(errors, []);
    await assert.rejects(fetchPageResource(request, new AbortController().signal, false, () => false));
    assert.equal(errors.filter((event) => event.category === "fetch_non_2xx").length, 1);
  } finally {
    globalThis.fetch = savedFetch;
    setRuntimeTestErrorObserver(null);
  }
});

function pendingPageFetch(started) {
  return (request, signal, prefetch) => {
    started.push({ request, signal, prefetch });
    return new Promise((_resolve, reject) => {
      signal.addEventListener("abort", () => {
        const error = new Error("Aborted");
        error.name = "AbortError";
        reject(error);
      }, { once: true });
    });
  };
}

async function waitForAdapterIdle(adapter) {
  for (let attempt = 0; attempt < 40; attempt += 1) {
    if (adapter.jobs.size === 0) return;
    await new Promise((resolve) => setTimeout(resolve, 0));
  }
  assert.equal(adapter.jobs.size, 0, "page jobs did not settle");
}

test("display leases are all registered before the first page fetch begins", () => {
  const cache = new PageResourceCache(8);
  let adapter;
  const protectedAtStart = [];
  adapter = new PageDemandAdapter({
    cache,
    wirePrefix: "test",
    fetchResource: (_request, _signal, _prefetch) => {
      protectedAtStart.push(adapter.coordinator.protectedKeyIds());
      return new Promise(() => {});
    },
    postDemand: async () => ({}),
  });
  const requests = [adapterPageRequest("left"), adapterPageRequest("right")];
  adapter.openDisplay({
    requestId: "spread",
    groupKey: "spread-group",
    requests,
  });

  assert.deepEqual(protectedAtStart, [
    ["left", "right"],
    ["left", "right"],
  ]);
  adapter.releaseDisplay("spread");
});

test("releasing one overlapping display does not cancel their shared page job", async () => {
  const started = [];
  const demandBodies = [];
  const cache = new PageResourceCache(8);
  const adapter = new PageDemandAdapter({
    cache,
    wirePrefix: "test",
    fetchResource: pendingPageFetch(started),
    postDemand: async (body) => { demandBodies.push(body); },
  });
  const request = adapterPageRequest("shared");
  adapter.openDisplay({ requestId: "first", groupKey: "g1", requests: [request] });
  adapter.openDisplay({ requestId: "second", groupKey: "g2", requests: [request] });

  adapter.releaseDisplay("first");
  await Promise.resolve();
  assert.equal(started[0].signal.aborted, false);
  assert.deepEqual(demandBodies, []);

  adapter.releaseDisplay("second");
  await Promise.resolve();
  assert.equal(started[0].signal.aborted, true);
  assert.deepEqual(demandBodies, [{
    promote: [],
    release: [{ job: "test-j1", cause: "no_demand" }],
  }]);
});

test("a planned prefetch promotes once and batches the display identity", async () => {
  const started = [];
  const demandBodies = [];
  const cache = new PageResourceCache(8);
  const adapter = new PageDemandAdapter({
    cache,
    wirePrefix: "test",
    fetchResource: pendingPageFetch(started),
    postDemand: async (body) => { demandBodies.push(body); },
  });
  const request = adapterPageRequest("planned");
  adapter.setPlan([request]);
  adapter.openDisplay({ requestId: "reader-1", groupKey: "g1", requests: [request] });
  adapter.openDisplay({ requestId: "reader-2", groupKey: "g2", requests: [request] });
  await Promise.resolve();

  assert.equal(started.length, 1);
  assert.equal(started[0].prefetch, true);
  assert.match(started[0].request.url, /[?&]job=test-j1(?:&|$)/);
  assert.deepEqual(demandBodies, [{
    promote: [{ job: "test-j1", display: "test-dreader-1" }],
    release: [],
  }]);

  adapter.releaseDisplay("reader-1");
  adapter.releaseDisplay("reader-2");
  adapter.setPlan([]);
});

test("a skipped prefetch is not retried until display demand starts foreground", async () => {
  const calls = [];
  const events = [];
  const adapter = new PageDemandAdapter({
    cache: new PageResourceCache(8),
    wirePrefix: "skip",
    fetchResource: async (request, _signal, prefetch) => {
      calls.push({ request, prefetch });
      return prefetch ? { kind: "skipped" } : {
        blob: new Blob(["image"]), requestId: "foreground", fetchMs: 1, info: null,
      };
    },
    recordTelemetry: (event) => events.push(event),
    postDemand: async () => ({}),
  });
  const request = adapterPageRequest("raw");
  adapter.setPlan([request]);
  await waitForAdapterIdle(adapter);
  adapter.setPlan([request]);
  assert.equal(calls.length, 1);
  assert.deepEqual(events.filter((event) => event.type === "page_prefetch"), [
    { type: "page_prefetch", status: "skip" },
  ]);
  adapter.openDisplay({ requestId: "reader", groupKey: "raw", requests: [request] });
  await adapter.waitForDisplay("reader");
  assert.equal(calls.length, 2);
  assert.equal(calls[1].prefetch, false);
  adapter.releaseDisplay("reader");
  adapter.setPlan([]);
});

test("a promoted job skipped by core starts a new foreground job", async () => {
  const first = deferred();
  const calls = [];
  const adapter = new PageDemandAdapter({
    cache: new PageResourceCache(8),
    wirePrefix: "promoted-skip",
    fetchResource: (request, _signal, prefetch) => {
      calls.push({ request, prefetch });
      return prefetch ? first.promise : Promise.resolve({
        blob: new Blob(["image"]), requestId: "foreground", fetchMs: 1, info: null,
      });
    },
    postDemand: async () => ({}),
  });
  const request = adapterPageRequest("raw-promoted");
  adapter.setPlan([request]);
  adapter.openDisplay({ requestId: "reader", groupKey: "raw", requests: [request] });
  first.resolve({ kind: "skipped" });
  await adapter.waitForDisplay("reader");
  assert.deepEqual(calls.map((call) => call.prefetch), [true, false]);
  adapter.releaseDisplay("reader");
  adapter.setPlan([]);
});

test("only jobs whose final demand disappears are released in one tick", async () => {
  const started = [];
  const demandBodies = [];
  const cache = new PageResourceCache(8);
  const adapter = new PageDemandAdapter({
    cache,
    wirePrefix: "test",
    fetchResource: pendingPageFetch(started),
    postDemand: async (body) => { demandBodies.push(body); },
  });
  const first = adapterPageRequest("first");
  const kept = adapterPageRequest("kept");
  adapter.setPlan([first, kept]);
  adapter.setPlan([kept]);
  await Promise.resolve();

  assert.equal(started[0].signal.aborted, true);
  assert.equal(started[1].signal.aborted, false);
  assert.deepEqual(demandBodies, [{
    promote: [],
    release: [{ job: "test-j1", cause: "no_demand" }],
  }]);
  adapter.setPlan([]);
});

test("Cancelled 409 is terminal and never enters the busy retry loop", async () => {
  let attempts = 0;
  const cache = new PageResourceCache(8);
  const adapter = new PageDemandAdapter({
    cache,
    wirePrefix: "test",
    fetchResource: async () => {
      attempts += 1;
      const error = new Error("cancelled");
      error.status = 409;
      error.code = "miv_media_error";
      throw error;
    },
    postDemand: async () => ({}),
  });
  const request = adapterPageRequest("cancelled");
  adapter.openDisplay({
    requestId: "cancelled-display",
    groupKey: "cancelled-group",
    requests: [request],
  });

  await assert.rejects(adapter.waitForDisplay("cancelled-display"));
  assert.equal(attempts, 1);
  adapter.releaseDisplay("cancelled-display");
});

test("page count retention stays bounded and protects coordinator-owned keys", () => {
  const protectedKeys = new Set(["displayed"]);
  const cache = new PageResourceCache(
    2,
    () => [...protectedKeys]
  );
  const resource = (name) => ({
    blob: new Blob([new Uint8Array(3)]),
    requestId: name,
    fetchMs: 1,
  });
  cache.remember("displayed", resource("displayed"));
  cache.remember("old", resource("old"));
  cache.remember("new", resource("new"));

  assert.equal(cache.hasBytes("displayed"), true);
  assert.equal(cache.hasBytes("old"), false);
  assert.equal(cache.hasBytes("new"), true);
  assert.ok(cache.ready.size <= 2);
  assert.equal(cache.readyBytes, 6);
  cache.clear();
});

test("every cache deletion reports its reason and retained byte accounting", () => {
  const events = [];
  const cache = new PageResourceCache(3, () => [], (event) => events.push(event));
  const resource = (bytes) => ({
    blob: new Blob([new Uint8Array(bytes)]),
    requestId: `bytes-${bytes}`,
    fetchMs: 1,
  });
  cache.remember("first", resource(7));
  cache.remember("second", resource(11));
  assert.equal(cache.prefetchAdmits("third"), true);
  assert.equal(cache.readyBytes, 18, "bytes do not close count admission");

  cache.clear();
  assert.deepEqual(
    events.filter(({ type }) => type === "evict"),
    [
      {
        type: "evict",
        key: "first",
        reason: "clear",
        retainedCount: 1,
        retainedBytes: 11,
      },
      {
        type: "evict",
        key: "second",
        reason: "clear",
        retainedCount: 0,
        retainedBytes: 0,
      },
    ]
  );
});

test("deep page prefetch is limited by page count and not retained bytes", async () => {
  const started = [];
  const requests = Array.from({ length: 18 }, (_, index) =>
    adapterPageRequest(`page-${index}`)
  );
  const cache = new PageResourceCache(18);
  const adapter = new PageDemandAdapter({
    cache,
    prefetchConcurrency: 1,
    wirePrefix: "budget",
    fetchResource: async (request, _signal, prefetch) => {
      started.push({ cacheKey: request.cacheKey, prefetch });
      return {
        blob: new Blob([new Uint8Array(3)]),
        requestId: `request-${request.cacheKey}`,
        fetchMs: 1,
        pageRenderMs: 0.5,
        info: null,
      };
    },
    postDemand: async () => ({}),
  });

  adapter.setPlan(requests.slice(0, 16));
  await waitForAdapterIdle(adapter);
  assert.deepEqual(
    started.map(({ cacheKey }) => cacheKey),
    requests.slice(0, 16).map(({ cacheKey }) => cacheKey)
  );
  assert.equal(cache.readyBytes, 48);

  adapter.openDisplay({
    requestId: "display-page-1",
    groupKey: "display-page-1",
    requests: [requests[1]],
  });
  await adapter.waitForDisplay("display-page-1");
  adapter.commitDisplay("display-page-1");
  adapter.setPlan(requests.slice(2, 18));
  await waitForAdapterIdle(adapter);

  assert.deepEqual(
    started.map(({ cacheKey }) => cacheKey),
    requests.map(({ cacheKey }) => cacheKey)
  );
  assert.equal(cache.hasBytes("page-0"), true);
  assert.equal(cache.hasBytes("page-1"), true, "the displayed page stays protected");
  assert.equal(adapter.resourceForKey("page-1").requestId, "request-page-1");
  assert.equal(
    started.filter(({ cacheKey }) => cacheKey === "page-1").length,
    1,
    "a protected fetched page must not be discarded and fetched again"
  );

  adapter.releaseDisplay("display-page-1");
  adapter.setPlan([]);
  cache.clear();
});

test("full count limit evicts a farther planned page before fetching a nearer one", async () => {
  const started = [];
  const resource = (key) => ({
    blob: new Blob([new Uint8Array(3)]),
    requestId: `request-${key}`,
    fetchMs: 1,
    info: null,
  });
  const cache = new PageResourceCache(2);
  cache.ready.set("nearer", resource("nearer"));
  cache.ready.set("farther", resource("farther"));
  cache.readyBytes = 6;
  const adapter = new PageDemandAdapter({
    cache,
    prefetchConcurrency: 1,
    wirePrefix: "near",
    fetchResource: async (request) => {
      started.push(request.cacheKey);
      return resource(request.cacheKey);
    },
    postDemand: async () => ({}),
  });

  adapter.setPlan([
    adapterPageRequest("nearer"),
    adapterPageRequest("target"),
    adapterPageRequest("farther"),
  ]);
  await waitForAdapterIdle(adapter);

  assert.deepEqual(started, ["target"]);
  assert.equal(cache.hasBytes("nearer"), true);
  assert.equal(cache.hasBytes("target"), true);
  assert.equal(cache.hasBytes("farther"), false);
  adapter.setPlan([]);
  cache.clear();
});

test("full count limit never evicts a nearer page to start a farther request", () => {
  const resource = (key) => ({
    blob: new Blob([new Uint8Array(3)]),
    requestId: `request-${key}`,
    fetchMs: 1,
    info: null,
  });
  const started = [];
  const cache = new PageResourceCache(2);
  cache.ready.set("near-1", resource("near-1"));
  cache.ready.set("near-2", resource("near-2"));
  cache.readyBytes = 6;
  const adapter = new PageDemandAdapter({
    cache,
    prefetchConcurrency: 1,
    wirePrefix: "far",
    fetchResource: async (request) => {
      started.push(request.cacheKey);
      return resource(request.cacheKey);
    },
    postDemand: async () => ({}),
  });

  adapter.setPlan([
    adapterPageRequest("near-1"),
    adapterPageRequest("near-2"),
    adapterPageRequest("far-target"),
  ]);

  assert.deepEqual(started, []);
  assert.equal(adapter.jobs.size, 0);
  assert.equal(cache.hasBytes("near-1"), true);
  assert.equal(cache.hasBytes("near-2"), true);
  adapter.setPlan([]);
  cache.clear();
});

test("retained pages stay bounded even when the prefetch plan is empty", async () => {
  const cache = new PageResourceCache(4);
  const adapter = new PageDemandAdapter({
    cache,
    wirePrefix: "single",
    fetchResource: async (request) => ({
      blob: new Blob([new Uint8Array(4)]),
      requestId: `request-${request.cacheKey}`,
      fetchMs: 1,
      info: null,
    }),
    postDemand: async () => ({}),
  });
  let finalRequestId = null;
  for (let index = 0; index < 6; index += 1) {
    const requestId = `single-display-${index}`;
    finalRequestId = requestId;
    adapter.openDisplay({
      requestId,
      groupKey: requestId,
      requests: [adapterPageRequest(`single-${index}`)],
    });
    await adapter.waitForDisplay(requestId);
    adapter.commitDisplay(requestId);
    adapter.setPlan([]);
  }

  assert.ok(cache.ready.size <= 4, `retained ${cache.ready.size} entries`);
  assert.equal(cache.readyBytes, 16);
  assert.equal(cache.hasBytes("single-5"), true);
  adapter.releaseDisplay(finalRequestId);
  cache.clear();
});

test("a foreground admission retry stops when its own load is aborted", async () => {
  const firstAttempt = deferred();
  let attempts = 0;
  const cache = new PageResourceCache(4);
  const adapter = new PageDemandAdapter({
    cache,
    wirePrefix: "abort-retry",
    fetchResource: async () => {
      attempts += 1;
      firstAttempt.resolve();
      const error = new Error("busy");
      error.status = 503;
      error.code = "ipc_busy";
      error.retryAfterMs = 10_000;
      throw error;
    },
    postDemand: async () => ({}),
  });
  adapter.openDisplay({
    requestId: "aborted-display",
    groupKey: "aborted-group",
    requests: [adapterPageRequest("aborted")],
  });
  const waiting = adapter.waitForDisplay("aborted-display");
  await firstAttempt.promise;
  adapter.releaseDisplay("aborted-display");

  await assert.rejects(waiting, (error) => error.name === "AbortError");
  await waitForAdapterIdle(adapter);
  assert.equal(attempts, 1);
  cache.clear();
});

test("display demand retries named congestion beyond three attempts and records one event", async () => {
  let attempts = 0;
  const events = [];
  const adapter = new PageDemandAdapter({
    cache: new PageResourceCache(4),
    wirePrefix: "congestion",
    fetchResource: async () => {
      attempts += 1;
      if (attempts <= 5) {
        const error = new Error("busy");
        error.status = 503;
        error.code = attempts % 2 ? "ipc_busy" : "raw_busy";
        error.retryAfterMs = 1;
        throw error;
      }
      return { blob: new Blob(["image"]), requestId: "ok", fetchMs: 1, info: null };
    },
    recordTelemetry: (event) => events.push(event),
    postDemand: async () => ({}),
  });
  adapter.openDisplay({ requestId: "reader", groupKey: "raw", requests: [adapterPageRequest("busy")] });
  await adapter.waitForDisplay("reader");
  assert.equal(attempts, 6);
  assert.equal(events.filter((event) => event.type === "page_congestion").length, 1);
  assert.equal(events.find((event) => event.type === "page_congestion").retry_count, 5);
  adapter.releaseDisplay("reader");
});

test("other HTTP 503 remains bounded at three retries", async () => {
  for (const code of ["miv_media_error", "ipc_timeout"]) {
    let attempts = 0;
    const adapter = new PageDemandAdapter({
      cache: new PageResourceCache(4),
      wirePrefix: "bounded",
      fetchResource: async () => {
        attempts += 1;
        const error = new Error("busy");
        error.status = 503;
        error.code = code;
        error.retryAfterMs = 1;
        throw error;
      },
      postDemand: async () => ({}),
    });
    adapter.openDisplay({ requestId: code, groupKey: code, requests: [adapterPageRequest(code)] });
    await assert.rejects(adapter.waitForDisplay(code));
    assert.equal(attempts, FOREGROUND_ADMISSION_RETRY_LIMIT + 1);
    adapter.releaseDisplay(code);
  }
});

test("last display demand cancels promoted backoff and restarts bounded prefetch", async () => {
  const firstAttempt = deferred();
  const started = [];
  const demandBodies = [];
  const adapter = new PageDemandAdapter({
    cache: new PageResourceCache(4),
    wirePrefix: "restart",
    fetchResource: (request, signal, prefetch) => {
      started.push({ request, signal, prefetch });
      if (started.length === 1) {
        firstAttempt.resolve();
        const error = new Error("busy");
        error.status = 503;
        error.code = "raw_busy";
        error.retryAfterMs = 10_000;
        return Promise.reject(error);
      }
      return pendingPageFetch([])(request, signal, prefetch);
    },
    postDemand: async (body) => { demandBodies.push(body); },
  });
  const request = adapterPageRequest("planned-raw");
  adapter.setPlan([request]);
  adapter.openDisplay({ requestId: "reader", groupKey: "raw", requests: [request] });
  await firstAttempt.promise;
  adapter.releaseDisplay("reader");
  await Promise.resolve();
  assert.equal(started[0].signal.aborted, true);
  assert.equal(started[1].prefetch, true);
  assert.deepEqual(demandBodies.at(-1)?.release, [{ job: "restart-j1", cause: "no_demand" }]);
  adapter.setPlan([]);
});

test("page demand adapter reports HUD states and refreshes on start settle cancel and evict", async () => {
  const readyGate = deferred();
  let hudRefreshes = 0;
  const cacheEvents = [];
  const cache = new PageResourceCache(
    4,
    () => [],
    (event) => {
      cacheEvents.push(event);
      hudRefreshes += 1;
    }
  );
  const adapter = new PageDemandAdapter({
    cache,
    wirePrefix: "hud",
    fetchResource: (request, signal) => {
      if (request.cacheKey === "ready-page") return readyGate.promise;
      return new Promise((_resolve, reject) => {
        signal.addEventListener("abort", () => {
          const error = new Error("Aborted");
          error.name = "AbortError";
          reject(error);
        }, { once: true });
      });
    },
    postDemand: async () => ({}),
    onStatusChange: () => { hudRefreshes += 1; },
  });

  adapter.setPlan([adapterPageRequest("ready-page")]);
  assert.deepEqual(adapter.statusForKeys(["ready-page", "absent-page"]), [
    "active",
    "missing",
  ]);
  const afterStart = hudRefreshes;
  assert.ok(afterStart > 0);

  readyGate.resolve({
    blob: new Blob(["ready"]),
    requestId: "ready",
    fetchMs: 1,
    info: null,
  });
  await waitForAdapterIdle(adapter);
  assert.deepEqual(adapter.statusForKeys(["ready-page"]), ["ready"]);
  assert.ok(hudRefreshes > afterStart, "settle refreshes the HUD");
  assert.ok(cacheEvents.some((event) => event.type === "ready"));

  adapter.setPlan([adapterPageRequest("discarded-page")]);
  assert.deepEqual(adapter.statusForKeys(["discarded-page"]), ["active"]);
  const beforeCancel = hudRefreshes;
  adapter.setPlan([]);
  assert.deepEqual(adapter.statusForKeys(["discarded-page"]), ["missing"]);
  assert.ok(hudRefreshes > beforeCancel, "cancel refreshes the HUD");
  await waitForAdapterIdle(adapter);

  const beforeEvict = hudRefreshes;
  assert.equal(cache.deleteReady("ready-page", "window_out"), true);
  assert.deepEqual(adapter.statusForKeys(["ready-page"]), ["missing"]);
  assert.ok(hudRefreshes > beforeEvict, "eviction refreshes the HUD");
  assert.ok(cacheEvents.some((event) =>
    event.type === "evict" &&
    event.key === "ready-page" &&
    event.reason === "window_out" &&
    event.retainedCount === 0 &&
    event.retainedBytes === 0
  ));
  cache.clear();
});
test("remote adjustment normalization keeps valid local slider defaults and bounds", () => {
  assert.deepEqual(normalizeRemoteAdjustmentValues(), {
    brightness: 0,
    contrast: 0,
    gamma: 1,
    saturation: 0,
    temperature: 0,
    black_point: 0,
    white_point: 255,
    midtone: 1,
    auto_mode: null,
    colorize: {
      mode: "disabled",
      mono_tolerance: 12,
      palette: "legacy4_color",
      control_points: [
        { color: [0, 0, 0], strength: 3 },
        { color: [75, 0, 130], strength: 1 },
        { color: [205, 92, 92], strength: 1 },
        { color: [245, 222, 179], strength: 1 },
        { color: [240, 248, 255], strength: 1 },
      ],
      luminance_weight: 100,
      density_normalization_strength: 0,
      tone_method: "off",
      tone_radius: 1,
      tone_strength: 100,
    },
    post_filter: null,
    ai: null,
  });
  assert.equal(normalizeRemoteAdjustmentValues({ black_point: 255 }).black_point, 254);
  assert.equal(normalizeRemoteAdjustmentValues({ white_point: 0 }).white_point, 1);
  assert.deepEqual(
    normalizeRemoteAdjustmentValues({
      ai: { upscale_model: "auto", denoise_model: "denoise_realplksr" },
    }).ai,
    { upscale_model: "auto", denoise_model: "denoise_realplksr" }
  );
});

test("whole adjustment roundtrip leaves PC manga controls to the server overlay", () => {
  const publicValues = normalizeRemoteAdjustmentValues({
    brightness: 17,
    ai: { upscale_model: "auto", denoise_model: "denoise_realplksr" },
  });
  const sent = JSON.parse(JSON.stringify(normalizeRemoteAdjustmentValues(publicValues)));
  assert.deepEqual(sent, publicValues);
  for (const key of ["manga_upscale", "manga_mono_tolerance", "manga_levels_strength"]) {
    assert.equal(Object.hasOwn(sent, key), false);
    assert.equal(Object.hasOwn(sent.ai, key), false);
  }
});

test("AI progress shows only server counters and never invents a percentage", () => {
  const text = remoteAiProgressText({
    page_count: 2,
    progress: {
      phase: "upscaling",
      page_index: 1,
      page_count: 2,
      stage_index: 1,
      stage_count: 2,
      completed_tiles: 3,
      total_tiles: 8,
    },
  });
  assert.equal(text, "拡大しています · ページ 2 / 2 · 処理 2 / 2 · 進み具合 3 / 8");
  assert.equal(text.includes("%"), false);
  assert.equal(
    remoteAiProgressText({ progress: { phase: "loading_model", page_count: 1 } }),
    "準備しています"
  );
});

test("archive progress uses only monotonic core counters and no invented percentage", () => {
  const text = remoteArchiveProgressText({
    state: "converting",
    progress: {
      files_done: 7,
      files_total: 20,
      bytes_written: 3 * 1024 * 1024,
    },
  });
  assert.equal(text, "アーカイブを変換しています · 7 / 20 ファイル · 3.0 MiB 書き込み済み");
  assert.equal(text.includes("%"), false);
  assert.equal(
    remoteArchiveProgressText({ state: "waiting_for_local_drain" }),
    "PC 側の処理を待っています"
  );
});

test("archive recovery requires the exact idempotency request id", () => {
  const jobs = [
    { request_id: "miv-archive:a:old", created_unix_ms: 10 },
    { request_id: "miv-archive:a:current", created_unix_ms: 20 },
    { request_id: "miv-archive:a:current", created_unix_ms: 30 },
  ];
  assert.equal(
    selectRecoverableRemoteArchiveJob(jobs, "miv-archive:a:current")?.created_unix_ms,
    30
  );
  assert.equal(selectRecoverableRemoteArchiveJob(jobs, "missing"), null);
});

test("AI recovery prefers the exact request and otherwise only resumes a running group", () => {
  const jobs = [
    { request_id: "miv-ai:group:old", state: "ready", created_unix_ms: 30 },
    { request_id: "miv-ai:group:cancelling", state: "cancelling", created_unix_ms: 50 },
    { request_id: "miv-ai:group:running", state: "upscaling", created_unix_ms: 20 },
    { request_id: "miv-ai:other:running", state: "denoising", created_unix_ms: 40 },
  ];
  assert.equal(
    selectRecoverableRemoteAiJob(jobs, "group")?.request_id,
    "miv-ai:group:running"
  );
  assert.equal(
    selectRecoverableRemoteAiJob(jobs, "group", "miv-ai:group:old")?.state,
    "ready"
  );
});

test("AI polling stops in background and uses the agreed foreground backoff", () => {
  assert.equal(remoteAiPollingDelay({ visibilityState: "visible", terminal: false }), 500);
  assert.equal(
    remoteAiPollingDelay({ visibilityState: "hidden", terminal: false, failureCount: 0 }),
    null
  );
  assert.equal(remoteAiPollingDelay({ visibilityState: "visible", terminal: true }), null);
  assert.deepEqual(
    [0, 1, 2, 3].map((failureCount) => remoteAiPollingDelay({
      visibilityState: "visible",
      terminal: false,
      failureCount,
    })),
    [1000, 2000, 5000, 5000]
  );
});

test("automatic AI completion stays silent only when every page is not applicable", () => {
  assert.equal(remoteAiCompletionMessage({
    readyCount: 0,
    notApplicableCount: 1,
  }), null);
  assert.equal(remoteAiCompletionMessage({
    readyCount: 1,
    notApplicableCount: 0,
  }), "AI 処理が完了しました。");
  assert.equal(remoteAiCompletionMessage({
    readyCount: 1,
    notApplicableCount: 1,
  }), "AI 処理が完了しました。一部のページは元の表示です。");
});

test("remote colorize normalization preserves custom points and clamps desktop ranges", () => {
  const colorize = normalizeRemoteColorizeParams({
    mode: "monochrome_only",
    mono_tolerance: 99,
    palette: "custom",
    control_points: [
      { color: [-1, 20, 999], strength: 12 },
      { color: [200, 180, 160], strength: 0.5 },
    ],
    luminance_weight: -5,
    density_normalization_strength: 120,
    tone_method: "gaussian",
    tone_radius: 8,
    tone_strength: 42,
  });
  assert.deepEqual(colorize, {
    mode: "monochrome_only",
    mono_tolerance: 64,
    palette: "custom",
    control_points: [
      { color: [0, 20, 255], strength: 10 },
      { color: [200, 180, 160], strength: 0.5 },
    ],
    luminance_weight: 0,
    density_normalization_strength: 100,
    tone_method: "gaussian",
    tone_radius: 4,
    tone_strength: 42,
  });
});

test("plain image media routes resolve their containing folder", () => {
  assert.deepEqual(
    parentContainerAddress({
      path: testPath("books/volume/page-002.jpg"),
      subresource: { kind: "file" },
    }),
    {
      path: testPath("books/volume"),
      subresource: { kind: "file" },
    }
  );
});

test("an absolute image path opens by its file address", () => {
  const dispatched = [];
  const tile = createGridTile(
    { kind: "image", name: "outside.jpg", path: testPath("outside.jpg") },
    0,
    { get: () => 0 },
    null,
    180,
    (requested, meta) => dispatched.push({ requested, meta })
  );

  tile.dispatchEvent({ type: "click", detail: 1, pointerType: "touch" });

  assert.equal(dispatched.length, 1);
  assert.deepEqual(dispatched[0].requested.payload, {
    kind: "image",
    path: testPath("outside.jpg"),
    imageIndex: 0,
    entryIndex: 0,
  });
});

test("tapping a video grid tile preserves the video route", () => {
  const address = {
    path: testPath("clips/movie.mp4"),
    subresource: { kind: "file" },
  };
  const dispatched = [];
  const tile = createGridTile(
    { kind: "video", name: "movie.mp4", address },
    4,
    new Map(),
    null,
    180,
    (requested, meta) => dispatched.push({ requested, meta })
  );

  tile.dispatchEvent({ type: "click", detail: 1, pointerType: "touch" });

  assert.equal(dispatched.length, 1);
  assert.equal(dispatched[0].requested.name, "open");
  assert.deepEqual(dispatched[0].requested.payload, {
    kind: "media",
    mediaKind: "video",
    address,
    entryIndex: 4,
  });
  assert.equal(dispatched[0].meta.source, "touch");
  assert.equal(dispatched[0].meta.detail, "grid_tile");
  assert.equal(
    resolveMediaOpenRoute(
      dispatched[0].requested.payload.mediaKind,
      { kind: "video", address },
      -1
    ),
    "video"
  );
  assert.equal(resolveMediaOpenRoute("video", { kind: "image", address }, 0), null);
});

test("tapping an audio grid tile opens the shared media viewer route", () => {
  const address = {
    path: testPath("music/track.flac"),
    subresource: { kind: "file" },
  };
  const dispatched = [];
  const tile = createGridTile(
    { kind: "audio", name: "track.flac", address },
    2,
    new Map(),
    null,
    180,
    (requested, meta) => dispatched.push({ requested, meta })
  );

  const preview = tile.children[0];
  assert.equal(preview.children.some((child) => child.tagName === "SVG"), true);
  assert.equal(preview.children.some((child) => child.tagName === "IMG"), true);
  assert.ok(tile._thumbnailBinding);

  tile.dispatchEvent({ type: "click", detail: 1, pointerType: "touch" });

  assert.equal(dispatched.length, 1);
  assert.deepEqual(dispatched[0].requested.payload, {
    kind: "media",
    mediaKind: "audio",
    address,
    entryIndex: 2,
  });
  assert.equal(unsupportedRemoteEntryMessage("audio"), "");
  const notice = new FakeElement("p");
  notice.hidden = true;
  assert.equal(showUnsupportedRemoteEntryNotice(notice, "audio"), false);
  assert.equal(notice.hidden, true);
  assert.equal(resolveMediaOpenRoute("audio", { kind: "audio", address }, -1), "audio");
});

test("EPUB source on the PDF wire route has an EPUB placeholder and opens as a book", () => {
  const address = {
    path: testPath("books/Book.EPUB"),
    subresource: { kind: "file" },
  };
  const dispatched = [];
  const tile = createGridTile(
    { kind: "pdf", name: "Book", address },
    5,
    new Map(),
    null,
    180,
    (requested, meta) => dispatched.push({ requested, meta })
  );
  const preview = tile.children[0];

  assert.equal(
    preview.children.find((child) => child.className === "file-glyph")?.textContent,
    "▤"
  );
  assert.equal(
    preview.children.find((child) => child.className === "type-badge")?.textContent,
    "epub"
  );
  assert.equal(preview.children.some((child) => child.tagName === "IMG"), true);
  assert.ok(tile._thumbnailBinding);

  tile.dispatchEvent({ type: "click", detail: 1, pointerType: "touch" });
  assert.equal(dispatched.length, 1);
  assert.deepEqual(dispatched[0].requested.payload, {
    kind: "container",
    address,
    entryIndex: 5,
  });

  const pdfTile = createGridTile(
    { kind: "pdf", name: "Book", path: testPath("books/Book.pdf") },
    6,
    new Map(),
    null,
    180,
    () => {}
  );
  assert.equal(
    pdfTile.children[0].children.find((child) => child.className === "type-badge")?.textContent,
    "pdf"
  );
  assert.ok(pdfTile._thumbnailBinding);
});

test("session acquisition refreshes favorites and home once without taking the viewer", async () => {
  const previousHome = {
    places: [{ kind: "folder", label: "以前の場所" }],
    smart_folders: [{ id: "old", name: "以前のスマートフォルダ" }],
  };
  const appState = {
    favorites: [{ name: "以前のお気に入り" }],
    home: previousHome,
    homeLoadError: "",
    screenContext: "viewer",
    homeTab: "places",
  };
  const requests = [];
  const pending = new Map();
  const renderedTabs = [];
  const observedGenerations = [];
  const coordinator = createRemoteHomeDataRefreshCoordinator({
    requestJson(endpoint) {
      requests.push(endpoint);
      const request = deferred();
      pending.set(endpoint, request);
      return request.promise;
    },
    appState,
    applyGeneration(generation, options) {
      observedGenerations.push({ generation, options });
    },
    renderHomeScreen(tab) {
      renderedTabs.push(tab);
    },
  });

  const firstRefresh = coordinator.refreshAfterSessionAcquire();
  const consecutiveRefresh = coordinator.refreshAfterSessionAcquire();
  assert.deepEqual(requests, ["/api/favorites", "/api/home", "/api/saved-collections"]);

  const nextFavorites = [{ name: "更新後のお気に入り" }];
  const nextHome = {
    places: [{ kind: "folder", label: "更新後の場所" }],
    smart_folders: [{ id: "new", name: "更新後のスマートフォルダ" }],
  };
  pending.get("/api/favorites").resolve({
    remote_state_generation: "generation-2",
    favorites: nextFavorites,
  });
  pending.get("/api/home").resolve(nextHome);
  pending.get("/api/saved-collections").resolve({ collections: [] });
  await Promise.all([firstRefresh, consecutiveRefresh]);

  assert.strictEqual(appState.favorites, nextFavorites);
  assert.strictEqual(appState.home, nextHome);
  assert.equal(appState.screenContext, "viewer");
  assert.deepEqual(renderedTabs, []);
  assert.deepEqual(observedGenerations, [
    { generation: "generation-2", options: { reloadViewer: false } },
  ]);
});

test("initial loading consumes an already completed acquisition refresh without duplicate requests", async () => {
  const appState = {
    favorites: [],
    home: { places: [], smart_folders: [] },
    homeLoadError: "",
    screenContext: "loading",
    homeTab: "places",
  };
  const requests = [];
  const pending = new Map();
  const coordinator = createRemoteHomeDataRefreshCoordinator({
    requestJson(endpoint) {
      requests.push(endpoint);
      const request = deferred();
      pending.set(endpoint, request);
      return request.promise;
    },
    appState,
    applyGeneration() {},
    renderHomeScreen() {},
  });

  const acquisitionRefresh = coordinator.refreshAfterSessionAcquire();
  assert.deepEqual(requests, ["/api/favorites", "/api/home", "/api/saved-collections"]);

  pending.get("/api/favorites").resolve({
    remote_state_generation: "generation-1",
    favorites: [],
  });
  pending.get("/api/home").resolve({ places: [], smart_folders: [] });
  pending.get("/api/saved-collections").resolve({ collections: [] });
  await acquisitionRefresh;
  await coordinator.loadInitial();

  assert.deepEqual(requests, ["/api/favorites", "/api/home", "/api/saved-collections"]);
});

test("successful session home refresh redraws only the visible home data tab", async () => {
  const appState = {
    favorites: [],
    home: { places: [], smart_folders: [] },
    homeLoadError: "previous startup failure",
    screenContext: "home",
    homeTab: "smart",
  };
  const renderedTabs = [];
  const nextHome = {
    places: [{ kind: "folder", label: "更新後の場所" }],
    smart_folders: [{ id: "new", name: "更新後のスマートフォルダ" }],
  };
  const coordinator = createRemoteHomeDataRefreshCoordinator({
    requestJson(endpoint) {
      if (endpoint === "/api/home") return Promise.resolve(nextHome);
      return Promise.resolve({ remote_state_generation: "generation-4", favorites: [] });
    },
    appState,
    applyGeneration() {},
    renderHomeScreen(tab) {
      renderedTabs.push(tab);
    },
  });

  await coordinator.refreshAfterSessionAcquire();

  assert.strictEqual(appState.home, nextHome);
  assert.equal(appState.homeLoadError, "");
  assert.deepEqual(renderedTabs, ["smart"]);
});

test("failed session home refresh preserves the last good places and smart folders", async () => {
  const previousHome = {
    places: [{ kind: "folder", label: "残る場所" }],
    smart_folders: [{ id: "kept", name: "残るスマートフォルダ" }],
  };
  const appState = {
    favorites: [{ name: "以前のお気に入り" }],
    home: previousHome,
    homeLoadError: "",
    screenContext: "home",
    homeTab: "places",
  };
  const renderedTabs = [];
  const coordinator = createRemoteHomeDataRefreshCoordinator({
    requestJson(endpoint) {
      if (endpoint === "/api/home") return Promise.reject(new Error("temporary failure"));
      return Promise.resolve({
        remote_state_generation: "generation-3",
        favorites: [{ name: "更新後のお気に入り" }],
      });
    },
    appState,
    applyGeneration() {},
    renderHomeScreen(tab) {
      renderedTabs.push(tab);
    },
  });

  const results = await coordinator.refreshAfterSessionAcquire();

  assert.deepEqual(results.map((result) => result.status), [
    "fulfilled",
    "rejected",
    "fulfilled",
  ]);
  assert.strictEqual(appState.home, previousHome);
  assert.deepEqual(appState.home.places, previousHome.places);
  assert.deepEqual(appState.home.smart_folders, previousHome.smart_folders);
  assert.equal(appState.homeLoadError, "");
  assert.deepEqual(renderedTabs, []);
  assert.deepEqual(appState.favorites, [{ name: "更新後のお気に入り" }]);
});

test("initial home failure keeps its empty-state behavior separate from session refresh", async () => {
  const appState = {
    favorites: [],
    home: {
      places: [{ kind: "folder", label: "起動前の仮データ" }],
      smart_folders: [{ id: "temporary", name: "起動前の仮データ" }],
    },
    homeLoadError: "",
    screenContext: "loading",
    homeTab: "places",
  };
  const coordinator = createRemoteHomeDataRefreshCoordinator({
    requestJson(endpoint) {
      if (endpoint === "/api/home") return Promise.reject(new Error("initial failure"));
      return Promise.resolve({ remote_state_generation: "generation-1", favorites: [] });
    },
    appState,
    applyGeneration() {},
    renderHomeScreen() {},
  });

  await coordinator.loadInitial();

  assert.deepEqual(appState.home, { places: [], smart_folders: [] });
  assert.equal(appState.homeLoadError, "initial failure");
});

test("losing a session does not refresh home data until a new session is acquired", () => {
  const refreshes = [];
  applyRemoteSessionId(TEST_SESSION_ID, () => refreshes.push("acquired"));
  applyRemoteSessionId("", () => refreshes.push("lost"));

  assert.deepEqual(refreshes, ["acquired"]);
});

test("resolved audio and video opens enter the media viewer instead of the image viewer", () => {
  for (const kind of ["audio", "video"]) {
    const entry = {
      kind,
      name: kind === "audio" ? "track.flac" : "movie.mp4",
      address: {
        path: testPath(kind === "audio" ? "music/track.flac" : "clips/movie.mp4"),
        subresource: { kind: "file" },
      },
    };
    const calls = [];
    const mediaRoute = resolveMediaOpenRoute(kind, entry, -1);
    const renderedViewer = renderResolvedMediaOpen(
      mediaRoute,
      entry,
      -1,
      123,
      (addressedEntry) => {
        calls.push({ viewer: "media", entry: addressedEntry });
        return true;
      },
      (imageIndex, startedAt) => calls.push({ viewer: "image", imageIndex, startedAt })
    );

    assert.equal(isStreamMediaKind(kind), true);
    assert.equal(renderedViewer, "media");
    assert.deepEqual(calls, [{ viewer: "media", entry }]);
  }
  assert.equal(isStreamMediaKind("image"), false);
  assert.equal(isStreamMediaKind("archive"), false);
});

test("tapping an archive grid tile starts the archive job route without a thumbnail request", () => {
  const address = {
    path: testPath("books/book.rar"),
    subresource: { kind: "file" },
  };
  const dispatched = [];
  const tile = createGridTile(
    { kind: "archive", name: "book.rar", address },
    3,
    new Map(),
    null,
    180,
    (requested, meta) => dispatched.push({ requested, meta })
  );

  tile.dispatchEvent({ type: "click", detail: 1, pointerType: "touch" });

  assert.equal(dispatched.length, 1);
  assert.deepEqual(dispatched[0].requested.payload, {
    kind: "archive",
    address,
    name: "book.rar",
    entryIndex: 3,
  });
  assert.equal(tile._thumbnailBinding, undefined);
  assert.equal(unsupportedRemoteEntryMessage("archive"), "");
  const notice = new FakeElement("p");
  notice.hidden = true;
  assert.equal(showUnsupportedRemoteEntryNotice(notice, "archive"), false);
  assert.equal(notice.hidden, true);
});

test("image viewer applies seek direction to the native range control", () => {
  const seekInput = new FakeElement("input");
  const viewer = new ImageViewer({
    root: new FakeElement("section"),
    stage: new FakeElement("div"),
    image: new FakeElement("img"),
    title: new FakeElement("div"),
    counter: new FakeElement("output"),
    seek: new FakeElement("div"),
    seekInput,
    previous: new FakeElement("button"),
    next: new FakeElement("button"),
    loadingIndicator: new FakeElement("div"),
  });

  viewer.setSeekState({
    visible: true,
    min: 0,
    max: 2,
    value: 0,
    direction: "rtl",
    label: "1 / 3",
  });
  assert.equal(seekInput.dir, "rtl");
  assert.equal(seekInput.value, "0");

  viewer.setSeekState({
    visible: true,
    min: 0,
    max: 2,
    value: 2,
    direction: "ltr",
    label: "3 / 3",
  });
  assert.equal(seekInput.dir, "ltr");
  assert.equal(seekInput.value, "2");
});

test("viewer generation invalidation cancels fetch and rejects a late decode replacement", () => {
  const loadingIndicator = new FakeElement("div");
  loadingIndicator.hidden = false;
  const viewer = new ImageViewer({
    root: new FakeElement("section"),
    stage: new FakeElement("div"),
    image: new FakeElement("img"),
    title: new FakeElement("div"),
    counter: new FakeElement("output"),
    loadingIndicator,
  });
  let aborted = false;
  viewer.legacyFetchController = { abort() { aborted = true; } };
  viewer.loadSequence = 7;
  viewer.loadingTimer = setTimeout(() => {}, 1000);

  viewer.invalidatePendingLoad();

  assert.equal(viewer.loadSequence, 8);
  assert.equal(aborted, true);
  assert.equal(viewer.legacyFetchController, null);
  assert.equal(viewer.loadingTimer, 0);
  assert.equal(loadingIndicator.hidden, true);
});

test("decoded unit cancellation releases an out-of-window decode and never starts without bytes", async () => {
  const releaseDecodes = [];
  let createCalls = 0;
  const revoked = [];
  const cache = new DecodedPageUnitCache({
    createImage: () => {
      createCalls += 1;
      const image = new FakeElement("img");
      image.decode = () => new Promise((resolve) => { releaseDecodes.push(resolve); });
      return image;
    },
    createObjectUrl: (_blob) => `blob:test-${createCalls}`,
    revokeObjectUrl: (url) => revoked.push(url),
  });
  cache.setWindow(["pending"]);
  const pending = cache.prepare({
    unitKey: "pending",
    pages: [
      {
        requestKey: "pending-left",
        resource: { blob: new Blob(["left"]) },
        alt: "left",
      },
      {
        requestKey: "pending-right",
        resource: { blob: new Blob(["right"]) },
        alt: "right",
      },
    ],
  });
  await Promise.resolve();
  assert.equal(createCalls, 2);

  cache.setWindow(["other"]);
  assert.deepEqual(revoked, ["blob:test-0", "blob:test-1"]);
  releaseDecodes.forEach((release) => release());
  assert.deepEqual(await pending, { started: true, reason: "window_out" });
  assert.equal(cache.retainedUnitCount(), 0);

  const skipped = await cache.prepare({
    unitKey: "other",
    pages: [{ requestKey: "missing-page", resource: null }],
  });
  assert.deepEqual(skipped, { started: false, reason: "bytes_missing" });
  assert.equal(createCalls, 2, "missing bytes must not create or decode an image");
  assert.equal(cache.tryAcquire("other", ["missing-page"]).reason, "bytes_missing");
  cache.clear();
});

test("viewer reuses retained image elements and reports reuse and miss timings", async () => {
  let predecodeCalls = 0;
  let displayDecodeCalls = 0;
  const reports = [];
  const cache = new DecodedPageUnitCache({
    createImage: () => {
      const image = new FakeElement("img");
      image.decode = async () => { predecodeCalls += 1; };
      return image;
    },
    createObjectUrl: (blob) => URL.createObjectURL(blob),
    revokeObjectUrl: (url) => URL.revokeObjectURL(url),
  });
  const retainedResource = {
    blob: new Blob([new Uint8Array([1, 2, 3])]),
    requestId: "decode-ahead-ready",
    fetchMs: 5,
    pageRenderMs: 3,
    prefetchStatus: "prefetched",
  };
  cache.setWindow(["ready-unit"]);
  await cache.prepare({
    unitKey: "ready-unit",
    pages: [{
      requestKey: "ready-page",
      resource: retainedResource,
      alt: "ready",
      info: { width: 1200, height: 1800 },
    }],
  });
  const retainedImage = cache.units.get("ready-unit").pages[0].image;
  const stage = new FakeElement("div");
  const viewer = new ImageViewer({
    root: new FakeElement("section"),
    stage,
    image: new FakeElement("img"),
    title: new FakeElement("div"),
    counter: new FakeElement("span"),
    loadingIndicator: new FakeElement("div"),
    decodedUnitCache: cache,
    onDecodeAheadDisplay: (event) => reports.push(event),
  });
  const request = (cacheKey, url) => ({
    url,
    cacheKey,
    remoteStateGeneration: "test-1",
    remoteSessionId: TEST_SESSION_ID,
    address: TEST_PAGE_ADDRESS,
    width: 1800,
    cssWidth: 430,
    dpr: 2,
    layout: { cssWidth: 430, cssHeight: 645 },
    fitMode: "page",
  });
  FakeElement.decodeHook = () => { displayDecodeCalls += 1; };
  try {
    const reused = await viewer.load({
      name: "Ready page",
      request: request("ready-page", "/api/page?decode-ahead=ready"),
      info: { width: 1200, height: 1800 },
      fitMode: "page",
      index: 0,
      count: 2,
      interactionStartedAt: performance.now(),
      decodedUnitKey: "ready-unit",
    });
    assert.deepEqual(reused, { outcome: ViewerGroupLoadOutcome.APPLIED });
    assert.equal(viewer.image, retainedImage);
    assert.equal(predecodeCalls, 1);
    assert.equal(displayDecodeCalls, 0, "a retained image must not be decoded again");
    assert.equal(reports[0].reused, true);
    assert.equal(reports[0].reason, "retained");
    assert.equal(reports[0].retained_unit_count, 1);
    assert.equal(typeof reports[0].tap_to_display_ms, "number");

    cache.setWindow(["missing-unit"]);
    await cache.prepare({
      unitKey: "missing-unit",
      pages: [{ requestKey: "missing-page", resource: null }],
    });
    const missed = await viewer.load({
      name: "Missing page",
      request: request("missing-page", "/api/page?decode-ahead=missing"),
      info: { width: 1200, height: 1800 },
      fitMode: "page",
      index: 1,
      count: 2,
      interactionStartedAt: performance.now(),
      decodedUnitKey: "missing-unit",
    });
    assert.deepEqual(missed, { outcome: ViewerGroupLoadOutcome.APPLIED });
    assert.equal(displayDecodeCalls, 1);
    assert.equal(reports[1].reused, false);
    assert.equal(reports[1].reason, "bytes_missing");
    assert.equal(typeof reports[1].tap_to_display_ms, "number");
    assert.equal(reports[1].retained_unit_count, 1);
  } finally {
    FakeElement.decodeHook = null;
    viewer.destroy();
    cache.clear();
  }
});

test("viewer load executes fetch, decode, layout and atomic replacement", async () => {
  const stage = new FakeElement("div");
  const initialImage = new FakeElement("img");
  const loadingIndicator = new FakeElement("div");
  loadingIndicator.hidden = true;
  const viewer = new ImageViewer({
    root: new FakeElement("section"),
    stage,
    image: initialImage,
    title: new FakeElement("div"),
    counter: new FakeElement("span"),
    previous: new FakeElement("button"),
    next: new FakeElement("button"),
    loadingIndicator,
  });
  const displayed = await viewer.load({
    name: "Page 1",
    request: {
      url: "/api/page?test=1",
      cacheKey: "page-1@1800",
      remoteStateGeneration: "test-1",
      remoteSessionId: TEST_SESSION_ID,
      address: TEST_PAGE_ADDRESS,
      width: 1800,
      cssWidth: 430,
      dpr: 2,
      layout: { cssWidth: 430 },
      fitMode: "page",
      dynamicInfo: true,
      infoCacheKey: "page-1",
      containerInfoKey: "book-1",
    },
    info: { width: 1200, height: 1800 },
    fitMode: "page",
    index: 0,
    count: 2,
    interactionStartedAt: performance.now(),
  });

  assert.deepEqual(displayed, { outcome: ViewerGroupLoadOutcome.APPLIED });
  assert.equal(viewer.pageLayer.children.length, 1);
  assert.equal(viewer.pageLayer.children[0], viewer.image);
  assert.equal(viewer.image.style.width, "430px");
  assert.equal(viewer.image.style.height, "645px");
  assert.equal(viewer.pageLayer.style.width, "430px");
  assert.equal(viewer.pageLayer.style.height, "645px");
  assert.equal(viewer.image.dataset.sourceWidth, "1200");
  assert.equal(loadingIndicator.hidden, true);

  viewer.scale = 2;
  viewer.panX = 24;
  viewer.panY = -18;
  stage.clientWidth = 390;
  stage.clientHeight = 422;
  assert.equal(viewer.refitVisibleContent(), true);
  assert.equal(Math.round(parseFloat(viewer.image.style.width)), 281);
  assert.equal(parseFloat(viewer.image.style.height), 422);
  assert.equal(viewer.scale, 1);
  assert.equal(viewer.panX, 0);
  assert.equal(viewer.panY, 0);

  stage.clientHeight = 844;
  assert.equal(viewer.refitVisibleContent(), true);
  assert.equal(parseFloat(viewer.image.style.width), 390);
  assert.equal(parseFloat(viewer.image.style.height), 585);
  viewer.destroy();
});

test("rapid page loads finish the active request and start only the latest pending request", async () => {
  const title = new FakeElement("div");
  title.textContent = "Displayed page";
  const counter = new FakeElement("span");
  counter.textContent = "0 / 3";
  const viewer = new ImageViewer({
    root: new FakeElement("section"),
    stage: new FakeElement("div"),
    image: new FakeElement("img"),
    title,
    counter,
    previous: new FakeElement("button"),
    next: new FakeElement("button"),
    loadingIndicator: new FakeElement("div"),
  });
  let releaseFirst;
  const firstGate = new Promise((resolve) => { releaseFirst = resolve; });
  const requested = [];
  let activeFetches = 0;
  let maximumActiveFetches = 0;
  globalThis.fetch = async (input) => {
    const url = new URL(input, testLocation.origin);
    const page = Number(url.searchParams.get("rapid"));
    requested.push(page);
    activeFetches += 1;
    maximumActiveFetches = Math.max(maximumActiveFetches, activeFetches);
    if (page === 1) await firstGate;
    activeFetches -= 1;
    return new Response(new Blob([new Uint8Array([page])]), {
      status: 200,
      headers: {
        "Content-Type": "image/jpeg",
        "X-mIV-Request-Id": `rapid-${page}`,
        "X-mIV-Image-Width": "1200",
        "X-mIV-Image-Height": "1800",
        "X-mIV-Remote-State-Generation": "test-1",
        "X-mIV-Remote-Session": TEST_SESSION_ID,
        "X-mIV-Page-Identity": pageIdentityHeader(TEST_PAGE_ADDRESS),
      },
    });
  };
  const load = (page) => viewer.load({
    name: `Page ${page}`,
    request: {
      url: `/api/page?rapid=${page}`,
      remoteStateGeneration: "test-1",
      remoteSessionId: TEST_SESSION_ID,
      address: TEST_PAGE_ADDRESS,
      width: 1800,
      cssWidth: 430,
      dpr: 2,
      layout: { cssWidth: 430 },
      fitMode: "page",
    },
    info: { width: 1200, height: 1800 },
    fitMode: "page",
    index: page - 1,
    count: 3,
    interactionStartedAt: performance.now(),
  });

  try {
    const first = load(1);
    const second = load(2);
    const third = load(3);
    assert.deepEqual(requested, [1]);
    assert.equal(title.textContent, "Page 3");
    assert.equal(counter.textContent, "3 / 3");
    assert.equal(counter.classList.contains("is-pending"), true);
    releaseFirst();
    assert.deepEqual(await Promise.all([first, second, third]), [
      { outcome: ViewerGroupLoadOutcome.SUPERSEDED },
      { outcome: ViewerGroupLoadOutcome.SUPERSEDED },
      { outcome: ViewerGroupLoadOutcome.APPLIED },
    ]);
    assert.deepEqual(requested, [1, 3]);
    assert.equal(maximumActiveFetches, 1);
    assert.equal(title.textContent, "Page 3");
    assert.equal(counter.textContent, "3 / 3");
    assert.equal(counter.classList.contains("is-pending"), false);
  } finally {
    globalThis.fetch = imageFetch;
    viewer.destroy();
  }
});

test("single and spread loads classify success, fetch, decode, and current abort outcomes", async () => {
  const responseFor = (requestId) => new Response(
    new Blob([new Uint8Array([1, 2, 3])]),
    {
      status: 200,
      headers: {
        "Content-Type": "image/jpeg",
        "X-mIV-Request-Id": requestId,
        "X-mIV-Image-Width": "1200",
        "X-mIV-Image-Height": "1800",
        "X-mIV-Remote-State-Generation": "test-1",
        "X-mIV-Remote-Session": TEST_SESSION_ID,
        "X-mIV-Page-Identity": pageIdentityHeader(TEST_PAGE_ADDRESS),
      },
    }
  );
  const requestFor = (name, page) => ({
    url: `/api/page?outcome=${name}-${page}`,
    remoteStateGeneration: "test-1",
    remoteSessionId: TEST_SESSION_ID,
    address: TEST_PAGE_ADDRESS,
    width: 1800,
    cssWidth: 430,
    dpr: 2,
    layout: { cssWidth: 430, cssHeight: 645 },
    fitMode: "page",
  });
  const scenarios = [
    { name: "success", outcome: "applied", reason: "dom_committed" },
    { name: "fetch", outcome: "not_applied", reason: "fetch_failed" },
    { name: "decode", outcome: "not_applied", reason: "decode_failed" },
    { name: "abort", outcome: "not_applied", reason: "abort" },
  ];

  try {
    for (const kind of ["single", "spread"]) {
      for (const scenario of scenarios) {
        let fetchIndex = 0;
        globalThis.fetch = async () => {
          fetchIndex += 1;
          if (scenario.name === "fetch") {
            return new Response("failed", { status: 500 });
          }
          if (scenario.name === "abort") {
            throw new DOMException("aborted", "AbortError");
          }
          return responseFor(`${kind}-${scenario.name}-${fetchIndex}`);
        };
        FakeElement.decodeHook = scenario.name === "decode"
          ? async () => { throw new Error(`${kind} decode failed`); }
          : null;
        const viewer = new ImageViewer({
          root: new FakeElement("section"),
          stage: new FakeElement("div"),
          image: new FakeElement("img"),
          title: new FakeElement("div"),
          counter: new FakeElement("span"),
          previous: new FakeElement("button"),
          next: new FakeElement("button"),
          loadingIndicator: new FakeElement("div"),
        });
        const history = [];
        viewer.recordPageDisplay = (...args) => history.push(args);
        const pages = (kind === "single" ? [1] : [1, 2]).map((page) => ({
          entry: { name: `${kind} page ${page}` },
          info: { width: 1200, height: 1800 },
          request: requestFor(`${kind}-${scenario.name}`, page),
        }));

        const result = await viewer.loadGroup({
          pages,
          name: `${kind} ${scenario.name}`,
          fitMode: "page",
          gap: kind === "spread" ? 12 : 0,
          index: 0,
          count: 2,
          pageNumbers: pages.map((_, index) => index + 1),
          interactionStartedAt: performance.now(),
        });
        assert.equal(
          result.outcome,
          scenario.name === "success"
            ? ViewerGroupLoadOutcome.APPLIED
            : ViewerGroupLoadOutcome.FAILED,
          `${kind} ${scenario.name}`
        );
        if (scenario.name === "abort") {
          // 中断した事実だけを述べる。位置を戻したかは完了処理が決めるので、
          // ここで「前のページに戻りました」と書くと戻さない経路で嘘になる。
          assert.match(result.message, /表示が中断されました/);
          assert.doesNotMatch(result.message, /前のページに戻りました/);
        }
        assert.equal(history.length, 1, `${kind} ${scenario.name} telemetry count`);
        assert.equal(history[0][1], scenario.outcome);
        assert.equal(history[0][2], scenario.reason);
        if (scenario.name === "success") {
          assert.deepEqual(history[0][3], history[0][4]);
          assert.equal(history[0][3].length, pages.length);
        } else {
          assert.deepEqual(history[0][4] ?? [], []);
        }
        viewer.destroy();
      }
    }
  } finally {
    FakeElement.decodeHook = null;
    globalThis.fetch = imageFetch;
  }
});

test("a superseded spread cannot replace the newer spread outcome", async () => {
  let releaseOld;
  const oldGate = new Promise((resolve) => { releaseOld = resolve; });
  let oldFetches = 0;
  globalThis.fetch = async (input) => {
    const url = new URL(input, testLocation.origin);
    const generation = url.searchParams.get("spread-outcome");
    if (generation === "old") {
      oldFetches += 1;
      await oldGate;
    }
    return new Response(new Blob([generation]), {
      status: 200,
      headers: {
        "Content-Type": "image/jpeg",
        "X-mIV-Request-Id": `${generation}-${oldFetches}`,
        "X-mIV-Image-Width": "1200",
        "X-mIV-Image-Height": "1800",
        "X-mIV-Remote-State-Generation": "test-1",
        "X-mIV-Remote-Session": TEST_SESSION_ID,
        "X-mIV-Page-Identity": pageIdentityHeader(TEST_PAGE_ADDRESS),
      },
    });
  };
  const viewer = new ImageViewer({
    root: new FakeElement("section"),
    stage: new FakeElement("div"),
    image: new FakeElement("img"),
    title: new FakeElement("div"),
    counter: new FakeElement("span"),
    previous: new FakeElement("button"),
    next: new FakeElement("button"),
    loadingIndicator: new FakeElement("div"),
  });
  const load = (generation, index) => viewer.loadGroup({
    pages: [1, 2].map((page) => ({
      entry: { name: `${generation} ${page}` },
      info: { width: 1200, height: 1800 },
      request: {
        url: `/api/page?spread-outcome=${generation}&page=${page}`,
        remoteStateGeneration: "test-1",
        remoteSessionId: TEST_SESSION_ID,
        address: TEST_PAGE_ADDRESS,
        width: 1800,
        cssWidth: 430,
        dpr: 2,
        fitMode: "page",
      },
    })),
    name: generation,
    fitMode: "page",
    gap: 12,
    index,
    count: 2,
    interactionStartedAt: performance.now(),
  });
  try {
    const old = load("old", 0);
    const current = load("current", 1);
    releaseOld();
    assert.deepEqual(await Promise.all([old, current]), [
      { outcome: ViewerGroupLoadOutcome.SUPERSEDED },
      { outcome: ViewerGroupLoadOutcome.APPLIED },
    ]);
    assert.equal(viewer.displayedGroupIndex(), 1);
  } finally {
    globalThis.fetch = imageFetch;
    viewer.destroy();
  }
});

test("AI status stays compact until tapped and keeps errors readable", () => {
  const viewerRoot = new FakeElement("section");
  const controller = new RemoteAiController(
    { root: viewerRoot },
    new FakeElement("div"),
    () => () => {}
  );
  controller.show("拡大しています · 進み具合 3 / 8");
  assert.equal(controller.shortLabel.textContent, "AI 処理中");
  assert.equal(controller.details.hidden, true);
  assert.equal(controller.spinner.hidden, false);

  controller.toggleButton.dispatchEvent({
    type: "click",
    stopPropagation() {},
  });
  assert.equal(controller.details.hidden, false);
  assert.equal(controller.message.textContent, "拡大しています · 進み具合 3 / 8");

  controller.showRequestError(new Error("network"));
  assert.equal(controller.root.classList.contains("is-error"), true);
  assert.equal(controller.toggleButton.hidden, true);
  assert.equal(controller.spinner.hidden, true);
  assert.equal(controller.details.hidden, false);
  assert.equal(controller.message.textContent, "AI 処理を開始できませんでした。");
});

test("the AI status offers no cancel control, matching the desktop viewer", () => {
  const controller = new RemoteAiController(
    { root: new FakeElement("section") },
    new FakeElement("div"),
    () => () => {}
  );
  assert.equal(controller.cancel, undefined);
  assert.equal(controller.cancelButton, undefined);
  controller.show("拡大しています");
  controller.setExpanded(true);
  assert.deepEqual(
    controller.details.children.map((child) => child.tagName.toLowerCase()),
    ["span"]
  );
});

test("AI result identity mismatch is not applied or automatically fetched again", async () => {
  const requestedIdentity = {
    path: testPath("books/ai-source.pdf"),
    subresource: { kind: "pdf_page", page_number: 1 },
  };
  const responseIdentity = {
    path: testPath("books/other.pdf"),
    subresource: { kind: "pdf_page", page_number: 1 },
  };
  let replaceCalls = 0;
  const controller = new RemoteAiController(
    {
      root: new FakeElement("section"),
      async replacePageBlobs() {
        replaceCalls += 1;
        return true;
      },
    },
    new FakeElement("div"),
    () => () => {}
  );
  const snapshot = {
    job_id: "identity-job",
    state: "ready",
    page_outcomes: [{ page_index: 0, state: "ready" }],
  };
  controller.pages = [{ address: requestedIdentity, target_px: 1800, name: "AI page" }];
  controller.displayVersion = 1;
  controller.job = snapshot;
  let fetchCount = 0;
  const errors = [];
  setRuntimeTestErrorObserver((event) => errors.push(event));
  globalThis.fetch = async () => {
    fetchCount += 1;
    return new Response(new Blob([new Uint8Array([1, 2, 3])]), {
      status: 200,
      headers: {
        "Content-Type": "image/jpeg",
        "X-mIV-Page-Identity": pageIdentityHeader(responseIdentity),
      },
    });
  };
  try {
    await assert.rejects(
      controller.applyReady(snapshot, controller.generation),
      (error) => error?.code === "page_identity_mismatch"
    );
    await controller.applyReady(snapshot, controller.generation);
    assert.equal(fetchCount, 1);
    assert.equal(replaceCalls, 0);
    assert.equal(errors.length, 1);
    assert.deepEqual(errors[0].extra.requested_page_identity, requestedIdentity);
    assert.deepEqual(errors[0].extra.response_page_identity, responseIdentity);
  } finally {
    setRuntimeTestErrorObserver(null);
    globalThis.fetch = imageFetch;
    controller.destroy();
  }
});

test("viewer refuses a page response without a generation attestation", async () => {
  const initialImage = new FakeElement("img");
  const title = new FakeElement("div");
  const viewer = new ImageViewer({
    root: new FakeElement("section"),
    stage: new FakeElement("div"),
    image: initialImage,
    title,
    counter: new FakeElement("span"),
    previous: new FakeElement("button"),
    next: new FakeElement("button"),
    loadingIndicator: new FakeElement("div"),
  });
  globalThis.fetch = async () => new Response(new Blob([new Uint8Array([1, 2, 3])]), {
    status: 200,
    headers: {
      "Content-Type": "image/jpeg",
      "X-mIV-Image-Width": "1200",
      "X-mIV-Image-Height": "1800",
      "X-mIV-Remote-Session": TEST_SESSION_ID,
      "X-mIV-Page-Identity": pageIdentityHeader(TEST_PAGE_ADDRESS),
    },
  });
  try {
    const displayed = await viewer.load({
      name: "Unattested page",
      request: {
        url: "/api/page?test=unattested",
        cacheKey: "page-unattested@1800",
        remoteStateGeneration: "test-1",
        remoteSessionId: TEST_SESSION_ID,
        address: TEST_PAGE_ADDRESS,
        width: 1800,
        cssWidth: 430,
        dpr: 2,
        layout: { cssWidth: 430 },
        fitMode: "page",
        dynamicInfo: true,
        infoCacheKey: "page-unattested",
        containerInfoKey: "book-1",
      },
      info: { width: 1200, height: 1800 },
      fitMode: "page",
      index: 0,
      count: 1,
      interactionStartedAt: performance.now(),
    });
    assert.equal(displayed.outcome, ViewerGroupLoadOutcome.FAILED);
    assert.match(displayed.message, /状態版/);
    assert.equal(viewer.pageLayer.children[0], initialImage);
  } finally {
    globalThis.fetch = imageFetch;
    viewer.destroy();
  }
});

test("legacy image requests snapshot and attest their remote state generation", async () => {
  const initialImage = new FakeElement("img");
  const stage = new FakeElement("div");
  const viewer = new ImageViewer({
    root: new FakeElement("section"),
    stage,
    image: initialImage,
    title: new FakeElement("div"),
    counter: new FakeElement("span"),
    previous: new FakeElement("button"),
    next: new FakeElement("button"),
    loadingIndicator: new FakeElement("div"),
  });
  const request = imageRequest(
    { name: "Legacy image", path: testPath("legacy.png") },
    { width: 1200, height: 1800 },
    stage,
    { remoteStateGeneration: "legacy-test-1" }
  );
  const requestUrl = new URL(request.url, location.origin);
  assert.equal(request.remoteStateGeneration, "legacy-test-1");
  assert.equal(
    requestUrl.searchParams.get("generation"),
    request.remoteStateGeneration
  );

  globalThis.fetch = async () => new Response(new Blob([new Uint8Array([1, 2, 3])]), {
    status: 200,
    headers: { "Content-Type": "image/png" },
  });
  try {
    const displayed = await viewer.load({
      name: "Legacy image",
      request,
      info: { width: 1200, height: 1800 },
      fitMode: "page",
      index: 0,
      count: 1,
      interactionStartedAt: performance.now(),
    });
    assert.equal(displayed.outcome, ViewerGroupLoadOutcome.FAILED);
    assert.match(displayed.message, /状態版/);
    assert.equal(viewer.pageLayer.children[0], initialImage);
  } finally {
    globalThis.fetch = imageFetch;
    viewer.destroy();
  }
});

test("viewer rejects a mismatched page identity without display or retry and reports both identities", async () => {
  const requestedIdentity = {
    path: testPath("books/first.pdf"),
    subresource: { kind: "pdf_page", page_number: 1 },
  };
  const responseIdentity = {
    path: testPath("books/other.pdf"),
    subresource: { kind: "pdf_page", page_number: 1 },
  };
  const initialImage = new FakeElement("img");
  const title = new FakeElement("div");
  const viewer = new ImageViewer({
    root: new FakeElement("section"),
    stage: new FakeElement("div"),
    image: initialImage,
    title,
    counter: new FakeElement("span"),
    previous: new FakeElement("button"),
    next: new FakeElement("button"),
    loadingIndicator: new FakeElement("div"),
  });
  let fetchCount = 0;
  const errors = [];
  setRuntimeTestErrorObserver((event) => errors.push(event));
  globalThis.fetch = async () => {
    fetchCount += 1;
    return new Response(new Blob([new Uint8Array([1, 2, 3])]), {
      status: 200,
      headers: {
        "Content-Type": "image/jpeg",
        "X-mIV-Image-Width": "1200",
        "X-mIV-Image-Height": "1800",
        "X-mIV-Remote-State-Generation": "test-1",
        "X-mIV-Remote-Session": TEST_SESSION_ID,
        "X-mIV-Page-Identity": pageIdentityHeader(responseIdentity),
      },
    });
  };
  try {
    const displayed = await viewer.load({
      name: "First PDF page 2",
      request: {
        url: "/api/page?test=identity-mismatch",
        cacheKey: "page-identity-mismatch@1800",
        remoteStateGeneration: "test-1",
        remoteSessionId: TEST_SESSION_ID,
        address: requestedIdentity,
        width: 1800,
        cssWidth: 430,
        dpr: 2,
        layout: { cssWidth: 430 },
        fitMode: "page",
      },
      info: { width: 1200, height: 1800 },
      fitMode: "page",
      index: 0,
      count: 1,
      interactionStartedAt: performance.now(),
    });
    assert.equal(displayed.outcome, ViewerGroupLoadOutcome.FAILED);
    assert.match(displayed.message, /identity/);
    assert.equal(fetchCount, 1);
    assert.equal(viewer.pageLayer.children[0], initialImage);
    assert.equal(errors.length, 1);
    assert.equal(errors[0].category, "page_identity_mismatch");
    assert.deepEqual(errors[0].extra.requested_page_identity, requestedIdentity);
    assert.deepEqual(errors[0].extra.response_page_identity, responseIdentity);
  } finally {
    setRuntimeTestErrorObserver(null);
    globalThis.fetch = imageFetch;
    viewer.destroy();
  }
});

test("spread waits for both pages and atomically replaces the page layer", async () => {
  const stage = new FakeElement("div");
  stage.clientWidth = 1600;
  stage.clientHeight = 1000;
  const pageLayer = new FakeElement("div");
  const initialImage = new FakeElement("img");
  pageLayer.append(initialImage);
  const viewer = new ImageViewer({
    root: new FakeElement("section"),
    stage,
    pageLayer,
    image: initialImage,
    title: new FakeElement("div"),
    counter: new FakeElement("span"),
    previous: new FakeElement("button"),
    next: new FakeElement("button"),
    loadingIndicator: new FakeElement("div"),
  });
  const page = (number) => ({
    entry: { name: `Page ${number}` },
    info: { width: 1200, height: 1800 },
    request: {
      url: `/api/page?test=${number}`,
      cacheKey: `page-${number}@1334`,
      remoteStateGeneration: "test-1",
      remoteSessionId: TEST_SESSION_ID,
      address: TEST_PAGE_ADDRESS,
      width: 1334,
      cssWidth: 667,
      dpr: 2,
      layout: { cssWidth: 667 },
      fitMode: "page",
      dynamicInfo: true,
      infoCacheKey: `page-${number}`,
      containerInfoKey: "book-1",
    },
  });
  const displayed = await viewer.loadGroup({
    pages: [page(1), page(2)],
    name: "Page 1 / Page 2",
    fitMode: "page",
    gap: 12,
    index: 0,
    count: 3,
    interactionStartedAt: performance.now(),
  });

  assert.deepEqual(displayed, { outcome: ViewerGroupLoadOutcome.APPLIED });
  assert.equal(pageLayer.children.length, 2);
  assert.equal(viewer.images.length, 2);
  assert.equal(pageLayer.style.gap, "12px");
  assert.equal(Math.round(parseFloat(pageLayer.style.width)), 1345);
  assert.equal(Math.round(parseFloat(pageLayer.style.height)), 1000);
  assert.equal(Math.round(parseFloat(viewer.images[0].style.width)), 667);
  assert.equal(Math.round(parseFloat(viewer.images[0].style.height)), 1000);

  const originalPages = viewer.images.slice();
  let releaseDecode;
  const decodeGate = new Promise((resolve) => { releaseDecode = resolve; });
  FakeElement.decodeHook = () => decodeGate;
  const replacement = viewer.replacePageBlobs([
    { pageIndex: 0, blob: new Blob(["left"]), alt: "AI left" },
  ]);
  await Promise.resolve();
  assert.equal(pageLayer.children[0], originalPages[0]);
  assert.equal(pageLayer.children[1], originalPages[1]);
  releaseDecode();
  assert.equal(await replacement, true);
  FakeElement.decodeHook = null;
  assert.notEqual(pageLayer.children[0], originalPages[0]);
  assert.equal(pageLayer.children[1], originalPages[1]);

  const singleDisplayed = await viewer.loadGroup({
    pages: [page(3)],
    name: "Page 3",
    fitMode: "page",
    gap: 0,
    index: 1,
    count: 3,
    interactionStartedAt: performance.now(),
  });
  assert.deepEqual(singleDisplayed, { outcome: ViewerGroupLoadOutcome.APPLIED });
  assert.equal(pageLayer.children.length, 1);
  assert.equal(viewer.images.length, 1);
  assert.equal(Math.round(parseFloat(pageLayer.style.width)), 667);
  assert.equal(Math.round(parseFloat(pageLayer.style.height)), 1000);

  viewer.showBoundaryMessage("先頭ページです");
  assert.equal(viewer.boundaryMessage.hidden, false);
  assert.equal(viewer.boundaryMessage.textContent, "先頭ページです");
  viewer.hideBoundaryMessage();
  assert.equal(viewer.boundaryMessage.hidden, true);
  viewer.destroy();
});

test("archive settings recovery terminal keeps the retry instruction visible", () => {
  const message = "設定の復元またはリセット中です。完了後にもう一度開いてください";
  assert.equal(remoteArchiveTerminalMessage({
    state: "failed",
    terminal: {
      code: "settings_recovery_in_progress",
      message,
    },
  }), message);
});

test("AI settings recovery terminal tells the user to retry without hiding the typed message", async () => {
  const controller = new RemoteAiController(
    { root: new FakeElement("section") },
    new FakeElement("div"),
    () => () => {}
  );
  const message = "設定の復元またはリセット中です。完了後にもう一度 AI 処理を実行してください";

  await controller.handleSnapshot({
    job_id: "settings-recovery-job",
    request_id: "settings-recovery-request",
    state: "failed",
    terminal: {
      code: "settings_recovery_in_progress",
      message,
    },
  }, controller.generation);

  assert.equal(controller.root.classList.contains("is-error"), true);
  assert.equal(controller.message.textContent, message);
  assert.equal(controller.shortLabel.textContent, "AI 完了");
  controller.destroy();
});

test("singleton spread keeps the real DOM page and a white decoration only when requested", async () => {
  const stage = new FakeElement("div");
  stage.clientWidth = 1600;
  stage.clientHeight = 1000;
  const pageLayer = new FakeElement("div");
  const initialImage = new FakeElement("img");
  pageLayer.append(initialImage);
  const viewer = new ImageViewer({
    root: new FakeElement("section"),
    stage,
    pageLayer,
    image: initialImage,
    title: new FakeElement("div"),
    counter: new FakeElement("span"),
    previous: new FakeElement("button"),
    next: new FakeElement("button"),
    loadingIndicator: new FakeElement("div"),
  });
  const page = (side) => ({
    entry: { name: `${side} endpoint` },
    info: { width: 1200, height: 1800 },
    request: {
      url: `/api/page?test=singleton-${side}`,
      cacheKey: `singleton-${side}@1334`,
      remoteStateGeneration: "test-1",
      remoteSessionId: TEST_SESSION_ID,
      address: TEST_PAGE_ADDRESS,
      width: 1334,
      cssWidth: 667,
      dpr: 2,
      layout: { cssWidth: 667 },
      fitMode: "page",
      dynamicInfo: true,
      infoCacheKey: `singleton-${side}`,
      containerInfoKey: "book-singleton",
    },
  });

  for (const side of ["left", "right", "left_white", "right_white"]) {
    const hasWhite = side.endsWith("_white");
    const displayed = await viewer.loadGroup({
      pages: [page(side)],
      name: `${side} endpoint`,
      fitMode: "page",
      gap: 12,
      singletonPlacement: side,
      index: 0,
      count: 1,
      interactionStartedAt: performance.now(),
    });
    assert.deepEqual(displayed, { outcome: ViewerGroupLoadOutcome.APPLIED });
    assert.equal(pageLayer.children.length, hasWhite ? 2 : 1);
    assert.equal(viewer.images.length, 1);
    assert.equal(Boolean(pageLayer.querySelector(".viewer-white-companion")), hasWhite);
    assert.equal(pageLayer.dataset.singletonPlacement, side);
    assert.equal(pageLayer.dataset.singletonGap, "12");
    const assertVirtualExtent = () => {
      const pageWidth = parseFloat(viewer.images[0].style.width);
      const layerWidth = parseFloat(pageLayer.style.width);
      assert.ok(Math.abs(layerWidth - (pageWidth * 2 + 12)) < 0.01);
      assert.equal(pageLayer.children.length, hasWhite ? 2 : 1);
      assert.equal(viewer.images.length, 1);
      const white = pageLayer.querySelector(".viewer-white-companion");
      assert.equal(Boolean(white), hasWhite);
      if (white) {
        assert.equal(white.style.width, viewer.images[0].style.width);
        assert.equal(white.style.height, viewer.images[0].style.height);
        assert.equal(pageLayer.children.indexOf(white), side === "left_white" ? 1 : 0);
      }
      assert.equal(pageLayer.dataset.singletonPlacement, side);
      assert.equal(pageLayer.dataset.singletonGap, "12");
    };
    assertVirtualExtent();

    for (const fitMode of ["width", "original", "page"]) {
      assert.equal(viewer.refitVisibleContent(fitMode), true);
      assertVirtualExtent();
    }

    const previous = viewer.images[0];
    assert.equal(
      await viewer.replacePageBlobs([
        { pageIndex: 0, blob: new Blob([side]), alt: `${side} adjusted` },
      ]),
      true,
    );
    assert.notEqual(viewer.images[0], previous);
    assert.equal(pageLayer.children.length, hasWhite ? 2 : 1);
    assert.equal(pageLayer.dataset.singletonPlacement, side);
    assert.equal(pageLayer.dataset.singletonGap, "12");
    // The production DOM copies CSSStyleDeclaration.cssText during adjustment
    // replacement; this lightweight fake models the typed dataset instead. A
    // refit proves that the retained owner still reconstructs the same extent.
    assert.equal(viewer.refitVisibleContent("page"), true);
    assertVirtualExtent();
  }

  // A final-cover supplement replaces the decoration with a real second
  // presentation slot while the navigation group still has one real target.
  const assisted = await viewer.loadGroup({
    pages: [page("cover-supplement"), page("forced-final")],
    name: "assisted forced final",
    fitMode: "page",
    gap: 12,
    singletonPlacement: "center",
    index: 0,
    count: 1,
    interactionStartedAt: performance.now(),
  });
  assert.deepEqual(assisted, { outcome: ViewerGroupLoadOutcome.APPLIED });
  assert.equal(pageLayer.children.length, 2);
  assert.equal(viewer.images.length, 2);
  assert.equal(pageLayer.querySelector(".viewer-white-companion"), null);
  viewer.destroy();
});

test("spread rejects one mismatched page before replacing either side", async () => {
  const requested = (pageNumber) => ({
    path: testPath("books/spread.pdf"),
    subresource: { kind: "pdf_page", page_number: pageNumber },
  });
  const initialImage = new FakeElement("img");
  const pageLayer = new FakeElement("div");
  pageLayer.append(initialImage);
  const viewer = new ImageViewer({
    root: new FakeElement("section"),
    stage: new FakeElement("div"),
    pageLayer,
    image: initialImage,
    title: new FakeElement("div"),
    counter: new FakeElement("span"),
    previous: new FakeElement("button"),
    next: new FakeElement("button"),
    loadingIndicator: new FakeElement("div"),
  });
  let fetchCount = 0;
  const errors = [];
  setRuntimeTestErrorObserver((event) => errors.push(event));
  globalThis.fetch = async (input) => {
    fetchCount += 1;
    const pageNumber = Number(new URL(input, testLocation.origin).searchParams.get("spread-mismatch"));
    const identity = pageNumber === 1
      ? requested(0)
      : {
        path: testPath("books/other.pdf"),
        subresource: { kind: "pdf_page", page_number: 1 },
      };
    return new Response(new Blob([new Uint8Array([pageNumber])]), {
      status: 200,
      headers: {
        "Content-Type": "image/jpeg",
        "X-mIV-Image-Width": "1200",
        "X-mIV-Image-Height": "1800",
        "X-mIV-Remote-State-Generation": "test-1",
        "X-mIV-Remote-Session": TEST_SESSION_ID,
        "X-mIV-Page-Identity": pageIdentityHeader(identity),
      },
    });
  };
  const page = (number) => ({
    entry: { name: `Page ${number}` },
    info: { width: 1200, height: 1800 },
    request: {
      url: `/api/page?spread-mismatch=${number}`,
      cacheKey: `spread-identity-mismatch-${number}`,
      remoteStateGeneration: "test-1",
      remoteSessionId: TEST_SESSION_ID,
      address: requested(number - 1),
      width: 1334,
      cssWidth: 667,
      dpr: 2,
      layout: { cssWidth: 667 },
      fitMode: "page",
    },
  });
  try {
    const displayed = await viewer.loadGroup({
      pages: [page(1), page(2)],
      name: "Mismatched spread",
      fitMode: "page",
      gap: 12,
      index: 0,
      count: 1,
      interactionStartedAt: performance.now(),
    });
    assert.equal(displayed.outcome, ViewerGroupLoadOutcome.FAILED);
    assert.match(displayed.message, /identity/);
    assert.equal(fetchCount, 2);
    assert.deepEqual(pageLayer.children, [initialImage]);
    assert.equal(errors.length, 1);
    assert.equal(errors[0].category, "page_identity_mismatch");
  } finally {
    setRuntimeTestErrorObserver(null);
    globalThis.fetch = imageFetch;
    viewer.destroy();
  }
});

test("folder list becomes renderable before spread metadata and open waits for it", async () => {
  let resolveContainer;
  let containerRequested = false;
  globalThis.fetch = async (input) => {
    const url = new URL(input, testLocation.origin);
    if (url.pathname === "/api/list") {
      return Response.json({
        path: testPath("book"),
        thumb_aspect_height_ratio: 1,
        entries: [
          { kind: "dir", name: "child", path: testPath("book/child") },
          { kind: "image", name: "001.jpg", path: testPath("book/001.jpg") },
          { kind: "image", name: "002.jpg", path: testPath("book/002.jpg") },
          { kind: "video", name: "clip.mp4", path: testPath("book/clip.mp4") },
        ],
      });
    }
    if (url.pathname === "/api/container") {
      containerRequested = true;
      return new Promise((resolve) => { resolveContainer = resolve; });
    }
    throw new Error(`unexpected request: ${url.pathname}`);
  };

  try {
    const loaded = await loadFolder(testPath("book"), performance.now());
    assert.equal(containerRequested, true);
    assert.equal(loaded.metrics.entryCount, 4);
    assert.equal(loaded.metrics.containerCount, 0);

    const pageAddress = {
      path: testPath("book/002.jpg"),
      subresource: { kind: "file" },
    };
    let viewerPreparationSettled = false;
    const viewerPreparation = activateFolderContainerForImage(pageAddress, 2)
      .then((value) => {
        viewerPreparationSettled = true;
        return value;
      });
    await Promise.resolve();
    assert.equal(viewerPreparationSettled, false);

    const folderAddress = parentContainerAddress(pageAddress);
    const page = (name) => ({
      kind: "image",
      name,
      address: {
        path: testPath(`book/${name}`),
        subresource: { kind: "file" },
      },
    });
    resolveContainer(Response.json({
      kind: "folder",
      title: "book",
      effective_address: folderAddress,
      entries: [page("002.jpg"), page("001.jpg")],
      configured_spread_mode: "rtl",
      effective_spread_mode: "rtl",
      reading_direction: "rtl",
      spread_page_gap_px: 8,
      page_groups: [
        {
          anchor: page("002.jpg").address,
          pages: [page("001.jpg").address, page("002.jpg").address],
        },
      ],
      entry_limit: 1000,
      truncated: false,
    }));
    assert.equal(await viewerPreparation, 0);
  } finally {
    globalThis.fetch = imageFetch;
  }
});

test("a previous folder container result cannot satisfy the current folder", async () => {
  const containerResolvers = new Map();
  globalThis.fetch = async (input) => {
    const url = new URL(input, testLocation.origin);
    const path = url.searchParams.get("path");
    if (url.pathname === "/api/list") {
      return Response.json({
        path,
        thumb_aspect_height_ratio: 1,
        entries: [
          { kind: "image", name: "001.jpg", path: `${path}/001.jpg` },
        ],
      });
    }
    if (url.pathname === "/api/container") {
      return new Promise((resolve) => { containerResolvers.set(path, resolve); });
    }
    throw new Error(`unexpected request: ${url.pathname}`);
  };

  const containerResponse = (path) => {
    const address = {
      path: testPath(path),
      subresource: { kind: "file" },
    };
    const pageAddress = {
      path: testPath(`${path}/001.jpg`),
      subresource: { kind: "file" },
    };
    return {
      pageAddress,
      response: Response.json({
        kind: "folder",
        title: path,
        effective_address: address,
        entries: [{ kind: "image", name: "001.jpg", address: pageAddress }],
        configured_spread_mode: "single",
        effective_spread_mode: "single",
        reading_direction: "ltr",
        spread_page_gap_px: 0,
        page_groups: [{ anchor: pageAddress, pages: [pageAddress] }],
        entry_limit: 1000,
        truncated: false,
      }),
    };
  };

  try {
    const oldFolder = await loadFolder(testPath("old"));
    const currentFolder = await loadFolder(testPath("current"));
    assert.equal(oldFolder.requestController.signal.aborted, true);

    const current = containerResponse("current");
    let currentPreparationSettled = false;
    const currentPreparation = activateFolderContainerForImage(
      current.pageAddress,
      0
    ).then((value) => {
      currentPreparationSettled = true;
      return value;
    });
    containerResolvers.get(testPath("old"))(containerResponse("old").response);
    await oldFolder.containerLoad.promise;
    await Promise.resolve();
    assert.equal(currentPreparationSettled, false);

    containerResolvers.get(testPath("current"))(current.response);
    assert.equal(await currentPreparation, 0);
    assert.equal(currentFolder.requestController.signal.aborted, false);
  } finally {
    globalThis.fetch = imageFetch;
  }
});

test("standalone reload is local and preserves the current hash", () => {
  const before = reloadCalls;
  testLocation.hash = "#image/C%3A%2Fmiv-test%2Fbook%2F002.jpg";
  reloadApplication();
  assert.equal(reloadCalls, before + 1);
  assert.equal(testLocation.hash, "#image/C%3A%2Fmiv-test%2Fbook%2F002.jpg");
});

test("a coordinated display retries momentary admission refusal with the same lease", async () => {
  let attempts = 0;
  const cache = new PageResourceCache(4);
  const adapter = new PageDemandAdapter({
    cache,
    wirePrefix: "retry",
    fetchResource: async (request) => {
      attempts += 1;
      assert.match(request.url, /[?&]job=retry-j1(?:&|$)/);
      if (attempts < 3) {
        const error = new Error("busy");
        error.status = 503;
        error.code = "ipc_busy";
        error.retryAfterMs = 1;
        throw error;
      }
      return {
        blob: new Blob(["ready"]),
        requestId: "ok",
        fetchMs: 1,
        info: null,
      };
    },
    postDemand: async () => ({}),
  });
  const request = adapterPageRequest("retry");
  adapter.openDisplay({
    requestId: "retry-display",
    groupKey: "retry-group",
    requests: [request],
  });

  await adapter.waitForDisplay("retry-display");
  assert.equal(adapter.resourceForKey("retry").requestId, "ok");
  assert.equal(attempts, 3);
  assert.ok(attempts <= FOREGROUND_ADMISSION_RETRY_LIMIT + 1);
  adapter.releaseDisplay("retry-display");
});

test("latest-only preview supersession exposes a cancellation hook", async () => {
  const firstStarted = deferred();
  const cancelled = [];
  const queue = new LatestOnlyTaskQueue(
    async (job) => {
      if (job.id === "preview-2") return;
      firstStarted.resolve();
      await new Promise((resolve) => {
        job.controller.signal.addEventListener("abort", resolve, { once: true });
      });
    },
    () => {},
    () => false,
    (job) => {
      job.controller.abort();
      cancelled.push(job.id);
    }
  );
  const first = { id: "preview-1", controller: new AbortController() };
  const second = { id: "preview-2", controller: new AbortController() };
  queue.enqueue(first);
  await firstStarted.promise;
  queue.enqueue(second);

  assert.deepEqual(cancelled, ["preview-1"]);
  assert.equal(first.controller.signal.aborted, true);
});

const HUD_ON = {
  enabled: true,
  requested: true,
  authenticated: true,
  viewerBarsHidden: false,
  dismissed: false,
};

test("the measurement HUD stays off until someone asks for it", () => {
  assert.equal(telemetryHudVisible({ ...HUD_ON, requested: false }), false);
  assert.equal(telemetryHudVisible(HUD_ON), true);
});

test("the measurement HUD leaves the page alone while the bars are hidden", () => {
  assert.equal(telemetryHudVisible({ ...HUD_ON, viewerBarsHidden: true }), false);
  assert.equal(telemetryHudVisible({ ...HUD_ON, viewerBarsHidden: false }), true);
});

test("the measurement HUD stays closed once dismissed, and never shows signed out", () => {
  assert.equal(telemetryHudVisible({ ...HUD_ON, dismissed: true }), false);
  assert.equal(telemetryHudVisible({ ...HUD_ON, authenticated: false }), false);
  assert.equal(telemetryHudVisible({ ...HUD_ON, enabled: false }), false);
});

test("the half you are reading survives a rebuild of the page groups", () => {
  const page = { path: "C:/book/p2.jpg" };
  const groups = [
    { anchor: { path: "C:/book/p1.jpg" }, entries: [{ path: "C:/book/p1.jpg" }], slice: "full" },
    { anchor: page, entries: [page], slice: "left" },
    { anchor: page, entries: [page], slice: "right" },
  ];
  // **同じページを持つ表示単位が 2 つある。**半分を渡さないと必ず先頭へ吸われる。
  assert.equal(pageGroupIndexIn(groups, page), 1);
  assert.equal(pageGroupIndexIn(groups, page, "right"), 2);
  assert.equal(pageGroupIndexIn(groups, page, "left"), 1);
});

test("asking for a half that no longer exists lands on the page itself", () => {
  const page = { path: "C:/book/p2.jpg" };
  const groups = [
    { anchor: { path: "C:/book/p1.jpg" }, entries: [{ path: "C:/book/p1.jpg" }], slice: "full" },
    { anchor: page, entries: [page], slice: "full" },
  ];
  // 分割をやめた直後。右半分はもう無いので、そのページの表示単位へ戻す。
  assert.equal(pageGroupIndexIn(groups, page, "right"), 1);
  assert.equal(pageGroupIndexIn(groups, { path: "C:/book/p9.jpg" }, "left"), -1);
});

test("a real container exposes the tri-state final-cover setting without adding it to collections", () => {
  const container = viewerMenuDefinitions({
    hasContainer: true,
    barsVisible: true,
    supportsFinalCoverSetting: true,
    finalCoverPreference: "off",
    finalCoverEnabled: false,
  });
  const finalCoverActions = container.final_cover.actions.filter(([name]) =>
    name.startsWith("final_cover_")
  );
  assert.deepEqual(
    finalCoverActions.map(([name]) => name),
    ["final_cover_follow_global", "final_cover_on", "final_cover_off"]
  );
  assert.equal(finalCoverActions[0][2], "全体設定");
  assert.match(finalCoverActions[2][1], /^✓ /);
  assert.ok(container.spread.actions.length <= VIEWER_MENU_MAX_ACTIONS);

  const collection = viewerMenuDefinitions({
    hasContainer: true,
    barsVisible: true,
    supportsFinalCoverSetting: false,
  });
  assert.equal(
    collection.spread.actions.some(([, , , payload]) => payload?.menuPage === "final_cover"),
    false
  );
});

test("final-cover writes keep the effective container address and typed preference", () => {
  const address = {
    path: "C:/book/book.zip",
    subresource: { kind: "zip_directory", prefix: "chapter/" },
  };
  assert.deepEqual(finalCoverSpreadWriteRequest(address, "follow_global"), {
    kind: "set_final_cover_spread_preference",
    address,
    preference: "follow_global",
  });
  assert.equal(finalCoverSpreadWriteRequest(address, "unknown"), null);
});

test("folder rating fallback notice is visible on the rendered grid", async () => {
  const noticeText = "評価順を読み込めなかったため名前順で表示しました";
  globalThis.fetch = async (input) => {
    const url = new URL(input, testLocation.origin);
    if (url.pathname === "/api/list") {
      return Response.json({
        path: testPath("rating-fallback"),
        sort_notice: noticeText,
        entries: [],
      });
    }
    if (url.pathname === "/api/container") return new Promise(() => {});
    throw new Error(`unexpected request: ${url.pathname}`);
  };
  try {
    const loaded = await loadFolder(testPath("rating-fallback"));
    renderFolder(null, loaded.requestController);
    const findNotice = (node) => {
      if (node.classList?.contains("grid-action-notice") ||
          String(node.className ?? "").split(/\s+/).includes("grid-action-notice")) return node;
      for (const child of node.children ?? []) {
        const found = findNotice(child);
        if (found) return found;
      }
      return null;
    };
    const notice = findNotice(app);
    assert.ok(notice);
    assert.equal(notice.hidden, false);
    assert.equal(notice.textContent, noticeText);
  } finally {
    globalThis.fetch = imageFetch;
  }
});

test("visibility resume refusals remain on the grid with a visible selection notice", () => {
  const previousResizeObserver = globalThis.ResizeObserver;
  const previousHistory = globalThis.history;
  globalThis.ResizeObserver = class { observe() {} disconnect() {} };
  globalThis.history = { state: {} };
  const address = { path: testPath("refused-book"), subresource: { kind: "file" } };
  const entry = {
    kind: "image",
    name: "002.jpg",
    address: { path: testPath("refused-book/002.jpg"), subresource: { kind: "file" } },
  };
  const findNotice = (node) => {
    if (node.classList?.contains("grid-action-notice") ||
        String(node.className ?? "").split(/\s+/).includes("grid-action-notice")) return node;
    for (const child of node.children ?? []) {
      const found = findNotice(child);
      if (found) return found;
    }
    return null;
  };
  try {
    for (const reason of ["saved_page_unavailable", "legacy_position_unverified"]) {
      applyContainerData(address, {
        kind: "folder",
        effective_address: address,
        entries: [entry],
        page_groups: [{ anchor: entry.address, pages: [entry.address], slice: "full" }],
        image_count: 1,
        resume_page: null,
        resume_refusal: reason,
        open_mode: "grid",
      }, false);
      const installed = containerRuntimeStateForTest().container;
      assert.equal(installed.resumeRefusal, reason);
      assert.equal(containerInitialImageIndex({ ...installed, images: [entry] }), -1);
      renderFolder();
      const notice = findNotice(app);
      assert.ok(notice);
      assert.equal(notice.hidden, false);
      assert.equal(notice.textContent, containerResumeRefusalNotice(reason));
    }
  } finally {
    globalThis.ResizeObserver = previousResizeObserver;
    globalThis.history = previousHistory;
  }
});

test("inner resume refusal opens the server's first visible composed page with a viewer notice", async () => {
  const previousFetch = globalThis.fetch;
  const previousHistory = globalThis.history;
  const previousDocumentElement = document.documentElement;
  const originalNotice = ImageViewer.prototype.showBoundaryMessage;
  let viewer = null;
  let reason = "saved_page_unavailable";
  const address = { path: testPath("inner-refused.zip"), subresource: { kind: "zip_directory", prefix: "A/" } };
  const entries = ["03.jpg", "01.jpg"].map((name) => ({
    kind: "image", name,
    address: { path: address.path, subresource: { kind: "zip_entry", entry_name: `A/${name}` } },
  }));
  document.documentElement = {};
  globalThis.history = {
    state: {},
    replaceState(value) { this.state = value; },
    pushState(value) { this.state = value; },
  };
  globalThis.fetch = async (input) => {
    if (new URL(input, testLocation.origin).pathname === "/api/container") {
      return Response.json({
        kind: "zip", effective_address: address,
        entries, image_count: 2, composition_managed: true,
        resume_page: null, resume_refusal: reason, open_mode: "first_page",
        page_groups: entries.map((entry) => ({ anchor: entry.address, pages: [entry.address], slice: "full" })),
      });
    }
    // Keep page loading pending: the initial route and visible notice are already synchronous.
    return new Promise(() => {});
  };
  ImageViewer.prototype.showBoundaryMessage = function(message) {
    viewer = this;
    originalNotice.call(this, message);
  };
  try {
    for (reason of ["saved_page_unavailable", "legacy_position_unverified"]) {
      history.state = {};
      await showContainer(address);
      const snapshot = containerRuntimeStateForTest();
      assert.equal(snapshot.imageIndex, 0);
      assert.equal(snapshot.pageGroupIndex, 0);
      assert.equal(snapshot.container.openMode, "first_page");
      assert.equal(viewer.boundaryMessage.hidden, false);
      assert.equal(viewer.boundaryMessage.textContent, containerResumeRefusalNotice(reason, "first_page"));
      assert.match(viewer.boundaryMessage.textContent, /先頭ページから表示します/);
      assert.equal(history.state.autoOpenedContainer, true);
      cleanupVideoViewerForTest(viewer);
      viewer = null;
    }
  } finally {
    if (viewer) cleanupVideoViewerForTest(viewer);
    ImageViewer.prototype.showBoundaryMessage = originalNotice;
    globalThis.fetch = previousFetch;
    globalThis.history = previousHistory;
    document.documentElement = previousDocumentElement;
  }
});

test("reading progress retains requested raw scope when the visible ZIP level collapses", async () => {
  // Give this lifecycle fixture its own progress/session/container owners. Other
  // runtime tests must not inherit an emitted batch or cancelled page demand.
  const runtime = await import("./app.js?reading-progress-raw-scope");
  const previousFetch = globalThis.fetch;
  const previousHistory = globalThis.history;
  const previousDocumentElement = document.documentElement;
  const previousVisibility = document.visibilityState;
  const previousFocus = FakeElement.prototype.focus;
  const originalLoadGroup = runtime.ImageViewer.prototype.loadGroup;
  let viewer = null;
  const path = testPath("progress-raw-scope.zip");
  const effectiveAddress = { path, subresource: { kind: "zip_directory", prefix: "Chapter/Pages/" } };
  const requestedAddresses = [
    { path, subresource: { kind: "zip_directory", prefix: "Chapter/" } },
    { path, subresource: { kind: "file" } },
  ];
  const pageAddress = { path, subresource: { kind: "zip_entry", entry_name: "Chapter/Pages/03.jpg" } };
  const entries = ["03.jpg", "01.jpg"].map((name) => ({
    kind: "image", name,
    address: { path, subresource: { kind: "zip_entry", entry_name: `Chapter/Pages/${name}` } },
  }));
  const writes = [];
  const renderedContexts = [];
  document.documentElement = {};
  document.visibilityState = "hidden";
  FakeElement.prototype.focus = () => {};
  globalThis.history = {
    state: {},
    replaceState(value) { this.state = value; },
    pushState(value) { this.state = value; },
  };
  globalThis.fetch = async (input, init = {}) => {
    const url = new URL(input, testLocation.origin);
    if (url.pathname === "/api/container") return Response.json({
      kind: "zip", effective_address: effectiveAddress,
      entries, image_count: entries.length, composition_managed: true,
      open_mode: "first_page",
      page_groups: entries.map((entry) => ({ anchor: entry.address, pages: [entry.address], slice: "full" })),
    });
    if (url.pathname === "/api/page") return new Promise((_resolve, reject) => {
      const cancel = () => reject(new DOMException("test page cancelled", "AbortError"));
      if (init.signal?.aborted) cancel();
      else init.signal?.addEventListener("abort", cancel, { once: true });
    });
    if (url.pathname === "/api/write") {
      const body = JSON.parse(init.body);
      if (body.kind === "record_reading_progress") {
        assert.equal(new Headers(init.headers).get("X-mIV-Remote-Protocol"), "77",
          "a collapsed-root progress POST attests the raw-context contract");
        const paths = url.searchParams.getAll("path");
        const expandAddress = ({ path_query_index, ...address }) => {
          assert.ok(Number.isInteger(path_query_index) && path_query_index < paths.length);
          return { ...address, path: paths[path_query_index] };
        };
        writes.push({ ...body,
          address: expandAddress(body.address),
          context_address: expandAddress(body.context_address),
        });
      }
      return Response.json({ applied: true });
    }
    return Response.json({});
  };
  runtime.ImageViewer.prototype.loadGroup = async function(group) {
    viewer = this;
    renderedContexts.push(...group.pages.map((page) => page.request.renderContext));
    // Control only the image-loader completion. The route, position settlement,
    // progress batching and wire producer all execute through their real handlers.
    return { outcome: ViewerGroupLoadOutcome.APPLIED };
  };
  try {
    runtime.applyRemoteSessionId(TEST_SESSION_ID, () => {});
    for (const [index, requestedAddress] of requestedAddresses.entries()) {
      history.state = {};
      await runtime.showContainer(requestedAddress);
      for (let turn = 0; turn < 100 && writes.length <= index; turn += 1) {
        await new Promise((resolve) => setImmediate(resolve));
      }
      assert.equal(writes.length, index + 1, "each requested book scope owns a separate progress batch");
      assert.deepEqual(writes[index].context_address, requestedAddress);
      assert.deepEqual(writes[index].address, pageAddress);
      assert.equal(writes[index].page_index, 0);
      assert.equal(writes[index].page_number, 1);
      assert.equal(writes[index].page_count, 2);
      const snapshot = runtime.containerRuntimeStateForTest();
      assert.deepEqual(snapshot.container.requestedAddress, requestedAddress);
      assert.deepEqual(snapshot.container.address, effectiveAddress);
      assert.equal(snapshot.position.displayed.groupIndex, 0);
      runtime.cleanupVideoViewerForTest(viewer);
      viewer = null;
    }
    assert.ok(renderedContexts.length > 0);
    assert.ok(renderedContexts.every((context) =>
      remoteAddressIdentity(context.context_address) === remoteAddressIdentity(effectiveAddress)),
    "page rendering retains its effective visible context");
  } finally {
    if (viewer) runtime.cleanupVideoViewerForTest(viewer);
    runtime.applyRemoteSessionId("", () => {});
    runtime.applyContainerData({ path, subresource: { kind: "file" } }, { entries: [], page_groups: [] }, false);
    // Finish the progress POST and cancellation callbacks with this fixture's
    // fetch still installed; the isolated owner cannot later publish into tests.
    for (let turn = 0; turn < 10; turn += 1) await new Promise((resolve) => setImmediate(resolve));
    runtime.ImageViewer.prototype.loadGroup = originalLoadGroup;
    if (previousFocus) FakeElement.prototype.focus = previousFocus;
    else delete FakeElement.prototype.focus;
    globalThis.fetch = previousFetch;
    globalThis.history = previousHistory;
    document.documentElement = previousDocumentElement;
    document.visibilityState = previousVisibility;
  }
});

let progressFixtureSequence = 0;
async function withProgressFixture(run) {
  const runtime = await import(`./app.js?resume1084=${++progressFixtureSequence}`);
  const previous = { fetch: globalThis.fetch, history: globalThis.history,
    visibility: document.visibilityState, addDocument: document.addEventListener,
    addWindow: window.addEventListener };
  const listeners = new Map();
  const listen = (type, handler) => listeners.set(type, handler);
  document.addEventListener = listen;
  window.addEventListener = listen;
  globalThis.history = { state: {} };
  const context = { path: testPath("resume1084.zip"), subresource: { kind: "file" } };
  const entries = ["01.jpg", "02.jpg", "03.jpg"].map((name) => ({ kind: "image", name,
    address: { path: context.path, subresource: { kind: "zip_entry", entry_name: name } } }));
  const errors = [];
  runtime.setRuntimeTestErrorObserver(({ category }) => errors.push(category));
  runtime.applyRemoteSessionId(TEST_SESSION_ID, () => {});
  runtime.applyContainerData(context, { kind: "zip", effective_address: context, entries,
    image_count: 3, page_groups: entries.map((entry) => ({ anchor: entry.address, pages: [entry.address], slice: "full" })) }, false);
  const observe = (index) => {
    assert.equal(runtime.openViewerPagePositionForTest({}, index), true);
    runtime.observeReadingProgress();
  };
  const turn = () => new Promise((resolve) => setImmediate(resolve));
  runtime.installReadingProgressLifecycleHandlers();
  try { await run({ runtime, observe, listeners, errors, turn }); }
  finally {
    runtime.applyRemoteSessionId("", () => {});
    await runtime.flushReadingProgress();
    runtime.setRuntimeTestErrorObserver(null);
    globalThis.fetch = previous.fetch;
    globalThis.history = previous.history;
    document.visibilityState = previous.visibility;
    document.addEventListener = previous.addDocument;
    window.addEventListener = previous.addWindow;
  }
}

for (const event of ["visibilitychange", "pagehide"]) {
  test(`reading progress ${event} keeps the latest value behind the in-flight keepalive`, async () => {
    await withProgressFixture(async ({ runtime, observe, listeners, turn }) => {
      assert.equal(runtime.READING_PROGRESS_INTERVAL_MS, 5000);
      const writes = [];
      let finishFirst;
      globalThis.fetch = async (url, options) => {
        assert.equal(new URL(url, location.origin).pathname, "/api/write");
        assert.equal(options.keepalive, true);
        writes.push(JSON.parse(options.body).page_index);
        if (writes.length === 1) await new Promise((resolve) => { finishFirst = resolve; });
        return Response.json({ applied: true });
      };
      observe(0);
      await turn();
      observe(1);
      observe(2);
      document.visibilityState = "hidden";
      listeners.get(event)();
      await turn();
      assert.deepEqual(writes, [0], "teardown must not overtake the serialized tail");
      finishFirst();
      await runtime.flushReadingProgress(false);
      assert.deepEqual(writes, [0, 2], "only the latest pending page is flushed");
      listeners.get(event)();
      await runtime.flushReadingProgress(false);
      assert.deepEqual(writes, [0, 2], "repeated lifecycle events do not duplicate the page");
    });
  });
}

test("reading progress drops queued and unsent old-session values and sends the same page in a new session", async () => {
  await withProgressFixture(async ({ runtime, observe, errors, turn }) => {
    const writes = [];
    let finishFirst;
    globalThis.fetch = async (_url, options) => {
      writes.push({ page: JSON.parse(options.body).page_index,
        session: new Headers(options.headers).get("X-mIV-Remote-Session") });
      if (writes.length === 1) await new Promise((resolve) => { finishFirst = resolve; });
      return Response.json({ applied: true });
    };
    observe(0);
    await turn();
    observe(1);
    const queued = runtime.flushReadingProgress(false);
    observe(2);
    const nextSession = "fedcba9876543210fedcba9876543210";
    runtime.applyRemoteSessionId(nextSession, () => {});
    observe(2);
    observe(2);
    finishFirst();
    await queued;
    await runtime.flushReadingProgress(false);
    assert.deepEqual(writes, [{ page: 0, session: TEST_SESSION_ID }, { page: 2, session: nextSession }]);
    assert.equal(errors.filter((category) => category === "reading_progress_session_mismatch").length, 2);
    // The last emitted page is still page 2; the next session must emit it once again.
    runtime.applyRemoteSessionId(TEST_SESSION_ID, () => {});
    observe(2);
    await runtime.flushReadingProgress(false);
    assert.deepEqual(writes.at(-1), { page: 2, session: TEST_SESSION_ID });
    assert.equal(writes.length, 3);
    runtime.applyRemoteSessionId("", () => {});
    await runtime.enqueueReadingProgress({ sessionId: TEST_SESSION_ID, request: { kind: "record_reading_progress" } });
    assert.equal(writes.length, 3, "no current session also drops without sending");
  });
});

test("completion of an old reading progress flush cannot clear a new session's pending batch", async () => {
  await withProgressFixture(async ({ runtime, observe, turn }) => {
    const writes = [];
    let finishFirst;
    globalThis.fetch = async (_url, options) => {
      writes.push(JSON.parse(options.body).page_index);
      if (writes.length === 1) await new Promise((resolve) => { finishFirst = resolve; });
      return Response.json({ applied: true });
    };
    observe(0);
    await turn();
    observe(1);
    const oldFlush = runtime.flushReadingProgress();
    runtime.applyRemoteSessionId("fedcba9876543210fedcba9876543210", () => {});
    observe(1);
    observe(2);
    finishFirst();
    await oldFlush;
    await runtime.flushReadingProgress(false);
    assert.deepEqual(writes, [0, 1, 2], "the old queued page is dropped; both new-session pages survive");
  });
});

for (const event of ["visibilitychange", "pagehide"]) {
  test(`a no-op ${event} flush preserves a waiting route flush's reset`, async (t) => {
    t.mock.method(performance, "now", () => 1000);
    await withProgressFixture(async ({ runtime, observe, listeners, turn }) => {
      const writes = [];
      let finishFirst;
      globalThis.fetch = async (_url, options) => {
        writes.push(JSON.parse(options.body).page_index);
        if (writes.length === 1) await new Promise((resolve) => { finishFirst = resolve; });
        return Response.json({ applied: true });
      };
      observe(0);
      await turn();
      observe(1);
      const leaving = runtime.flushReadingProgress(true);
      document.visibilityState = "hidden";
      listeners.get(event)();
      finishFirst();
      await leaving;
      assert.deepEqual(writes, [0, 1]);
      // Reopen the same book before the old five-second window expires.
      observe(2);
      await turn();
      assert.deepEqual(writes, [0, 1, 2], "the route reset must allow an immediate first send");
    });
  });
}

test("completion of an old reading progress flush cannot clear a newer observation in the same session", async () => {
  await withProgressFixture(async ({ runtime, observe, turn }) => {
    const writes = [];
    let finishFirst;
    globalThis.fetch = async (_url, options) => {
      writes.push(JSON.parse(options.body).page_index);
      if (writes.length === 1) await new Promise((resolve) => { finishFirst = resolve; });
      return Response.json({ applied: true });
    };
    observe(0);
    await turn();
    observe(1);
    const leaving = runtime.flushReadingProgress(true);
    observe(2);
    finishFirst();
    await leaving;
    await runtime.flushReadingProgress(false);
    assert.deepEqual(writes, [0, 1, 2], "the newer pending observation must survive");
  });
});

for (const [status, detail] of [[409, { status: "local_in_use", error: "session_localinuse" }],
  [428, { status: "expired", error: "session_expired" }]]) {
  test(`reading progress HTTP ${status} never acquires or resends`, async () => {
    await withProgressFixture(async ({ runtime, observe, errors }) => {
      runtime.setRuntimeTestUserActive(true);
      const urls = [];
      globalThis.fetch = async (url) => {
        urls.push(new URL(url, location.origin).pathname);
        return Response.json(detail, { status });
      };
      observe(0);
      await runtime.flushReadingProgress(false);
      assert.deepEqual(urls, ["/api/write"]);
      assert.ok(errors.includes("reading_progress_write_error"));
    });
  });
}

test("grid with a resume page and no memory reveals its row; remembered viewport wins on return", async () => {
  const runtime = await import("./app.js?resume1084-grid");
  const previousResizeObserver = globalThis.ResizeObserver;
  const previousHistory = globalThis.history;
  globalThis.ResizeObserver = class { observe() {} disconnect() {} };
  globalThis.history = { state: {} };
  const context = { path: testPath("resume1084-grid.zip"), subresource: { kind: "file" } };
  const entries = Array.from({ length: 221 }, (_, index) => ({ kind: "image", name: `${index}.jpg`,
    address: { path: context.path, subresource: { kind: "zip_entry", entry_name: `${index}.jpg` } } }));
  const data = { kind: "zip", effective_address: context, entries, image_count: entries.length,
    open_mode: "grid", resume_page: entries[95].address };
  try {
    runtime.applyContainerData(context, data, false);
    runtime.renderFolder();
    const first = runtime.containerRuntimeStateForTest();
    assert.equal(first.gridIndex, 95);
    assert.ok(first.gridScrollTop > 0, "the resume row must be revealed below the first screen");
    const rowTop = Math.floor(95 / first.gridColumns) * first.gridRowHeight;
    assert.ok(rowTop >= first.gridScrollTop);
    assert.ok(rowTop + first.gridRowHeight <= first.gridScrollTop + first.gridViewportHeight);
    runtime.applyContainerData(context, { ...data, resume_page: entries[0].address }, false);
    runtime.renderFolder();
    const returned = runtime.containerRuntimeStateForTest();
    assert.equal(returned.gridScrollTop, first.gridScrollTop, "existing viewport memory keeps its offset");
  } finally {
    runtime.applyContainerData(context, { entries: [] }, false);
    runtime.renderFolder();
    globalThis.ResizeObserver = previousResizeObserver;
    globalThis.history = previousHistory;
  }
});

test("archive visibility notices are visible in aggregate grid and in-book bookmarks", () => {
  const noticeText = "古い変換キャッシュのため表示できない項目があります。本を開くか、キャッシュを作り直すと表示されます。";
  const previousHistory = globalThis.history;
  globalThis.history = { state: {} };
  const find = (node, className) => {
    if (node.classList?.contains(className) || String(node.className ?? "").split(/\s+/).includes(className)) return node;
    for (const child of node.children ?? []) {
      const found = find(child, className);
      if (found) return found;
    }
    return null;
  };
  try {
    for (const collectionKind of ["rating", "bookmarks"]) {
      applyCollectionData({ collectionKind, value: "4" }, {
        entries: [], visibility_notice: noticeText,
      }, false);
      renderFolder();
      const notice = find(app, "grid-action-notice");
      assert.ok(notice);
      assert.equal(notice.hidden, false);
      assert.equal(notice.textContent, noticeText);
    }
    const panel = new ViewerBookmarkPanel();
    panel.list = normalizeRemoteBookBookmarkList({ supported: true, rows: [], visibility_notice: noticeText });
    panel.render();
    assert.ok(panel.content.children.some((node) => node.textContent === noticeText));
  } finally {
    globalThis.history = previousHistory;
  }
});

test("Remote rating write keeps rendered folder rows fixed until explicit reload", async () => {
  const folder = testPath("rating-order");
  const before = ["b.jpg", "a.jpg"];
  const after = ["a.jpg", "b.jpg"];
  let serverOrder = before;
  const writes = [];
  const previousResizeObserver = globalThis.ResizeObserver;
  const previousHistory = globalThis.history;
  globalThis.history = { state: {} };
  globalThis.ResizeObserver = class {
    observe() {}
    disconnect() {}
  };
  globalThis.fetch = async (input, init = {}) => {
    const url = new URL(input, testLocation.origin);
    if (url.pathname === "/api/list") {
      return Response.json({
        path: folder,
        entries: serverOrder.map((name) => ({
          kind: "image",
          name,
          path: `${folder}/${name}`,
        })),
      });
    }
    if (url.pathname === "/api/container") return new Promise(() => {});
    if (url.pathname === "/api/write") {
      const body = JSON.parse(init.body);
      writes.push(body);
      if (body.kind === "set_rating") serverOrder = after;
      return Response.json({ applied: true });
    }
    if (url.pathname === "/api/telemetry") return Response.json({});
    return imageFetch(input, init);
  };
  const renderedOrder = () => {
    const names = [];
    const visit = (node) => {
      if (node.classList?.contains("grid-tile") ||
          String(node.className ?? "").split(/\s+/).includes("grid-tile")) names.push(node.title);
      for (const child of node.children ?? []) visit(child);
    };
    visit(app);
    return names;
  };
  try {
    const first = await loadFolder(folder);
    renderFolder(null, first.requestController);
    assert.deepEqual(renderedOrder(), before);
    const initialModelOrder = containerRuntimeStateForTest().entries;
    assert.equal(openViewerPagePositionForTest({ destroy() {} }, 0), true);
    await setViewerRating(5);
    assert.equal(writes.filter((write) => write.kind === "set_rating").length, 1);
    assert.deepEqual(containerRuntimeStateForTest().entries, initialModelOrder);
    assert.deepEqual(renderedOrder(), before);

    const reloaded = await loadFolder(folder);
    renderFolder(null, reloaded.requestController);
    assert.notDeepEqual(containerRuntimeStateForTest().entries, initialModelOrder);
    assert.deepEqual(renderedOrder(), after);
  } finally {
    globalThis.ResizeObserver = previousResizeObserver;
    globalThis.history = previousHistory;
    globalThis.fetch = imageFetch;
  }
});

test("endpoint placement menus and writes keep first and last independent", () => {
  const address = { path: "C:/book/book.zip", subresource: { kind: "file" } };
  const definitions = viewerMenuDefinitions({
    hasContainer: true,
    barsVisible: true,
    supportsFinalCoverSetting: true,
    supportsSingletonPlacementSetting: true,
    singletonPlacementPreference: "place",
    singletonPlacementEnabled: true,
    singletonLastPreference: "center",
    singletonLastEnabled: false,
  });
  assert.ok(definitions.spread.actions.some(([, label]) => label === "先頭の単ページ配置"));
  assert.ok(definitions.spread.actions.some(([, label]) => label === "末尾の単ページ配置"));
  assert.ok(definitions.spread.actions.length <= VIEWER_MENU_MAX_ACTIONS);
  assert.match(definitions.singleton_placement.actions[2][1], /^✓ /);
  assert.match(definitions.singleton_placement_last.actions[3][1], /^✓ /);
  assert.deepEqual(singletonSpreadPlacementWriteRequest(address, "last", "center"), {
    kind: "set_singleton_spread_endpoint_preference",
    address,
    endpoint: "last",
    preference: "center",
  });
  assert.equal(singletonSpreadPlacementWriteRequest(address, "middle", "center"), null);
});

test("page-alone menu exposes two independent tri-state controls only for real books", () => {
  const address = { path: "C:/book/book.zip", subresource: { kind: "zip_directory", prefix: "inner/" } };
  const menu = viewerMenuDefinitions({
    hasContainer: true,
    barsVisible: true,
    supportsPageAloneSetting: true,
    pageAfterCoverPreference: "on",
    lastPagePreference: "follow_global",
    pageAfterCoverEnabled: true,
    lastPageEnabled: false,
  });
  assert.ok(menu.spread.actions.some(([, label]) => label === "単独ページと白い相方"));
  assert.ok(menu.spread.actions.length <= VIEWER_MENU_MAX_ACTIONS);
  assert.match(menu.page_after_cover.actions[2][1], /^✓ /);
  assert.match(menu.last_page_alone.actions[1][1], /^✓ /);
  assert.deepEqual(pageAloneWriteRequest(address, "after_cover", "off"), {
    kind: "set_page_alone_preference", address, endpoint: "after_cover", preference: "off",
  });
  assert.equal(pageAloneWriteRequest(address, "middle", "off"), null);
  assert.equal(viewerMenuDefinitions({ hasContainer: true, barsVisible: true }).spread.actions
    .some(([, label]) => label === "単独ページと白い相方"), false);
});

test("supplemental cover presentation stays outside navigation and has explicit slot context", () => {
  const fileAddress = (name) => ({
    path: `C:/book/${name}`,
    subresource: { kind: "file" },
  });
  const cover = { name: "cover.jpg", address: fileAddress("cover.jpg") };
  const last = { name: "last.jpg", address: fileAddress("last.jpg") };
  const byAddress = new Map([
    [remoteAddressIdentity(cover.address), cover],
    [remoteAddressIdentity(last.address), last],
  ]);
  const lastGroup = {
    anchor: last,
    navigationEntries: [last],
    presentationSlots: normalizePagePresentationSlots(
      [
        { address: last.address, role: "navigation" },
        { address: cover.address, role: "front_cover_supplement" },
      ],
      [last],
      byAddress
    ),
    slice: "full",
  };
  const firstGroup = {
    anchor: cover,
    navigationEntries: [cover],
    presentationSlots: [{ entry: cover, role: "navigation" }],
    slice: "full",
  };

  assert.deepEqual(pageGroupNavigationEntries(lastGroup), [last]);
  assert.deepEqual(
    pageGroupPresentationSlots(lastGroup).map(({ entry, role }) => [entry.name, role]),
    [
      ["last.jpg", "navigation"],
      ["cover.jpg", "front_cover_supplement"],
    ]
  );
  assert.equal(pageGroupIndexIn([firstGroup, lastGroup], cover), 0);
  assert.notEqual(
    pageGroupPresentationIdentity(firstGroup),
    pageGroupPresentationIdentity(lastGroup)
  );
  const contextAddress = fileAddress("book");
  assert.deepEqual(pageRenderContextForSlot(lastGroup, 0, contextAddress), {
    context_address: contextAddress,
    display_slot: "spread_left",
    spread_partner: cover.address,
  });
  assert.deepEqual(pageRenderContextForSlot(lastGroup, 1, contextAddress), {
    context_address: contextAddress,
    display_slot: "spread_right",
    spread_partner: last.address,
  });

  const forcedRight = {
    ...lastGroup,
    presentationSlots: normalizePagePresentationSlots(
      [
        { address: cover.address, role: "front_cover_supplement" },
        { address: last.address, role: "navigation" },
      ],
      [last],
      byAddress
    ),
  };
  assert.deepEqual(pageGroupNavigationEntries(forcedRight), [last]);
  assert.deepEqual(
    pageGroupPresentationSlots(forcedRight).map(({ entry, role }) => [entry.name, role]),
    [["cover.jpg", "front_cover_supplement"], ["last.jpg", "navigation"]]
  );
  assert.deepEqual(pageRenderContextForSlot(forcedRight, 0, contextAddress), {
    context_address: contextAddress,
    display_slot: "spread_left",
    spread_partner: last.address,
  });
  assert.deepEqual(pageRenderContextForSlot(forcedRight, 1, contextAddress), {
    context_address: contextAddress,
    display_slot: "spread_right",
    spread_partner: cover.address,
  });
});

test("prefetch plans each Double group once and reserves its supplemental resources", () => {
  const image = (name) => ({
    kind: "image",
    name,
    address: {
      path: `C:/book/${name}`,
      subresource: { kind: "file" },
    },
  });
  const images = [image("0.jpg"), image("1.jpg"), image("2.jpg"), image("3.jpg")];
  const firstDouble = {
    anchor: images[0],
    navigationEntries: [images[0], images[1]],
    presentationSlots: [
      { entry: images[0], role: "navigation" },
      { entry: images[1], role: "navigation" },
    ],
    slice: "full",
  };
  const secondDouble = {
    anchor: images[2],
    navigationEntries: [images[2], images[3]],
    presentationSlots: [
      { entry: images[2], role: "navigation" },
      { entry: images[3], role: "navigation" },
    ],
    slice: "full",
  };
  const doubleTargets = pagePrefetchTargetGroups(
    [2, 3],
    images,
    [firstDouble, secondDouble]
  );
  assert.equal(doubleTargets.length, 1);
  assert.deepEqual(doubleTargets[0].navigationIndexes, [2, 3]);
  assert.equal(pageGroupPresentationSlots(doubleTargets[0].targetGroup).length, 2);

  const doublePlan = [{
    ...doubleTargets[0],
    requests: [{ cacheKey: "page-2" }, { cacheKey: "page-3" }],
  }];
  assert.deepEqual(pagePrefetchRequestKeys([2, 3], doublePlan), ["page-2", "page-3"]);
  assert.deepEqual(pagePrefetchRequestKeys([2], doublePlan), ["page-2", "page-3"]);
  assert.equal(
    pagePrefetchResourceLimit(firstDouble, doublePlan, { ahead: 1, behind: 0 }),
    4
  );

  const finalGroup = {
    anchor: images[3],
    navigationEntries: [images[3]],
    presentationSlots: [
      { entry: images[3], role: "navigation" },
      { entry: images[0], role: "front_cover_supplement" },
    ],
    slice: "full",
  };
  const finalTargets = pagePrefetchTargetGroups([3], images, [firstDouble, finalGroup]);
  assert.equal(finalTargets.length, 1);
  assert.equal(pageGroupPresentationSlots(finalTargets[0].targetGroup).length, 2);
  const finalPlan = [{
    ...finalTargets[0],
    requests: [{ cacheKey: "last-spread" }, { cacheKey: "cover-spread" }],
  }];
  assert.equal(
    pagePrefetchResourceLimit(firstDouble, finalPlan, { ahead: 1, behind: 0 }),
    4
  );
});

test("missing presentation wire falls back while explicit invalid presentation is rejected", () => {
  const entry = {
    name: "page.jpg",
    address: {
      path: "C:/book/page.jpg",
      subresource: { kind: "file" },
    },
  };
  const byAddress = new Map([[remoteAddressIdentity(entry.address), entry]]);
  assert.deepEqual(normalizePagePresentationSlots(undefined, [entry], byAddress), [
    { entry, role: "navigation" },
  ]);
  assert.equal(
    normalizePagePresentationSlots(
      [{ address: entry.address, role: "future_role" }],
      [entry],
      byAddress
    ),
    null
  );
  assert.equal(
    normalizePagePresentationSlots(
      [{ address: entry.address, role: "front_cover_supplement" }],
      [],
      byAddress,
      entry
    ),
    null
  );
  assert.equal(
    normalizePagePresentationSlots(
      [
        { address: entry.address, role: "navigation" },
        { address: entry.address, role: "front_cover_supplement" },
      ],
      [entry],
      byAddress,
      entry
    ),
    null
  );

  const cover = {
    kind: "image",
    name: "cover.jpg",
    address: {
      path: "C:/book/cover.jpg",
      subresource: { kind: "file" },
    },
  };
  const last = {
    kind: "image",
    name: "last.jpg",
    address: {
      path: "C:/book/last.jpg",
      subresource: { kind: "file" },
    },
  };
  const containerAddress = {
    path: "C:/book",
    subresource: { kind: "file" },
  };
  const validData = {
    kind: "folder",
    title: "previous",
    effective_address: containerAddress,
    entries: [cover, last],
    page_groups: [
      { anchor: cover.address, pages: [cover.address], slice: "full" },
      { anchor: last.address, pages: [last.address], slice: "full" },
    ],
    image_count: 2,
  };
  assert.throws(
    () => normalizeContainerPageGroups(
      [{
        anchor: cover.address,
        pages: [last.address],
        presentation: [
          { address: last.address, role: "navigation" },
          { address: cover.address, role: "front_cover_supplement" },
        ],
        slice: "full",
      }],
      [cover, last]
    ),
    /表示構成/
  );
  const previousHistory = globalThis.history;
  const historyCalls = [];
  globalThis.history = {
    state: { mivRoute: true, viewerDepth: 4 },
    pushState(...args) { historyCalls.push(["push", ...args]); },
    replaceState(...args) { historyCalls.push(["replace", ...args]); },
  };
  try {
    applyContainerData(containerAddress, validData, false);
    assert.equal(openViewerPagePositionForTest({}, 1), true);
    const snapshot = containerRuntimeStateForTest();
    assert.throws(
      () =>
        applyContainerData(containerAddress, {
          ...validData,
          title: "invalid replacement",
          entries: [cover, last],
          page_groups: [{
            anchor: last.address,
            pages: [last.address],
            presentation: [
              { address: last.address, role: "navigation" },
              { address: last.address, role: "front_cover_supplement" },
            ],
            slice: "full",
          }],
        }, false),
      /表示構成/
    );
    assert.deepEqual(containerRuntimeStateForTest(), snapshot);
    assert.deepEqual(historyCalls, []);
  } finally {
    globalThis.history = previousHistory;
  }
});

test("video progress writer serializes ordinary snapshots with session-bound sequence", async () => {
  const originalFetch = globalThis.fetch;
  const calls = [];
  let releaseFirst;
  globalThis.fetch = (url, options) => {
    if (url === "/api/raw-prefetch-window") return Promise.resolve(new Response("{}", { status: 200 }));
    calls.push({ url, options });
    if (calls.length === 1) {
      return new Promise((resolve) => {
        releaseFirst = () => resolve(new Response("{}", { status: 200 }));
      });
    }
    return Promise.resolve(new Response("{}", { status: 200 }));
  };
  try {
    applyRemoteSessionId("progress-owner-a", () => {});
    const address = { path: testPath("movie.mp4"), subresource: { kind: "file" } };
    const first = enqueueVideoProgress({ address, remoteSessionId: "progress-owner-a", positionSecs: 12, durationSecs: 90, ended: false, hasVideo: false });
    const secondSnapshot = { address, remoteSessionId: "progress-owner-a", positionSecs: 18, durationSecs: 90, ended: false, hasVideo: true };
    const second = enqueueVideoProgress(secondSnapshot);
    secondSnapshot.hasVideo = false;
    await new Promise((resolve) => setTimeout(resolve, 0));
    assert.equal(calls.length, 1);
    applyRemoteSessionId("progress-owner-b", () => {});
    releaseFirst();
    await Promise.all([first, second]);
    assert.equal(calls.length, 2);
    assert.deepEqual(calls.map(({ options }) => JSON.parse(options.body).position_secs), [12, 18]);
    assert.deepEqual(calls.map(({ options }) => options.headers.get("X-mIV-Remote-Session")),
      ["progress-owner-a", "progress-owner-a"]);
    assert.deepEqual(calls.map(({ options }) => JSON.parse(options.body).sequence), [1, 2]);
    assert.deepEqual(calls.map(({ options }) => JSON.parse(options.body).has_video), [false, true]);
  } finally {
    applyRemoteSessionId(TEST_SESSION_ID, () => {});
    globalThis.fetch = originalFetch;
  }
});

test("hidden final progress starts keepalive while an earlier report is stalled", async () => {
  const originalFetch = globalThis.fetch;
  const calls = [];
  let releaseFirst;
  globalThis.fetch = (url, options) => {
    if (url === "/api/raw-prefetch-window") return Promise.resolve(new Response("{}", { status: 200 }));
    calls.push({ url, options });
    if (calls.length === 1) {
      return new Promise((resolve) => {
        releaseFirst = () => resolve(new Response("{}", { status: 200 }));
      });
    }
    return Promise.resolve(new Response("{}", { status: 200 }));
  };
  try {
    applyRemoteSessionId("progress-hidden-owner", () => {});
    const address = { path: testPath("movie.mp4"), subresource: { kind: "file" } };
    const earlier = enqueueVideoProgress({ address, remoteSessionId: "progress-hidden-owner", positionSecs: 12, durationSecs: 90, ended: false });
    await new Promise((resolve) => setTimeout(resolve, 0));
    const final = reportVideoProgressBeforePageHide({
      snapshotProgress: () => ({ address, remoteSessionId: "progress-hidden-owner", positionSecs: 19, durationSecs: 90, ended: false }),
    });
    assert.equal(calls.length, 2, "hidden report must start before the stalled fetch settles");
    assert.equal(calls[1].options.keepalive, true);
    assert.deepEqual(calls.map(({ options }) => JSON.parse(options.body).sequence), [1, 2]);
    await final;
    releaseFirst();
    await earlier;
  } finally {
    applyRemoteSessionId(TEST_SESSION_ID, () => {});
    globalThis.fetch = originalFetch;
  }
});

test("reconnected session sends immediately while retained viewer still reports under old owner", async () => {
  const originalFetch = globalThis.fetch;
  const calls = [];
  let releaseOld;
  globalThis.fetch = (url, options) => {
    if (url === "/api/raw-prefetch-window") return Promise.resolve(new Response("{}", { status: 200 }));
    calls.push({ url, options });
    if (calls.length === 1) {
      return new Promise((resolve) => {
        releaseOld = () => resolve(new Response("{}", { status: 200 }));
      });
    }
    return Promise.resolve(new Response("{}", { status: 200 }));
  };
  const address = { path: testPath("movie.mp4"), subresource: { kind: "file" } };
  const oldViewer = {
    progressRemoteSessionId: "progress-old-owner",
    snapshotProgress: () => ({
      address, remoteSessionId: "progress-old-owner",
      positionSecs: 22, durationSecs: 90, ended: false,
    }),
    destroy() { assert.equal(calls.length, 4); },
  };
  try {
    applyRemoteSessionId("progress-old-owner", () => {});
    retainVideoViewerForTest(oldViewer);
    const stalled = enqueueVideoProgress({
      address, remoteSessionId: "progress-old-owner",
      positionSecs: 12, durationSecs: 90, ended: false,
    });
    await new Promise((resolve) => setTimeout(resolve, 0));
    applyRemoteSessionId("progress-new-owner", () => {});
    const oldFinal = reportRetainedVideoProgressForTest();
    const newReport = enqueueVideoProgress({
      address, remoteSessionId: "progress-new-owner",
      positionSecs: 35, durationSecs: 90, ended: false,
    });
    await new Promise((resolve) => setTimeout(resolve, 0));
    assert.equal(calls.length, 3, "new owner must not wait for the old owner's stalled fetch");
    assert.deepEqual(calls.map(({ options }) => options.headers.get("X-mIV-Remote-Session")),
      ["progress-old-owner", "progress-old-owner", "progress-new-owner"]);
    assert.deepEqual(calls.map(({ options }) => JSON.parse(options.body).sequence), [1, 2, 1]);
    assert.equal(calls[1].options.keepalive, true);
    cleanupVideoViewerForTest(oldViewer);
    assert.equal(calls[3].options.headers.get("X-mIV-Remote-Session"), "progress-old-owner");
    assert.equal(JSON.parse(calls[3].options.body).sequence, 3);
    await Promise.all([oldFinal, newReport]);
    releaseOld();
    await stalled;
  } finally {
    releaseOld?.();
    retainVideoViewerForTest(null);
    applyRemoteSessionId(TEST_SESSION_ID, () => {});
    globalThis.fetch = originalFetch;
  }
});

test("viewer cleanup starts final keepalive before destroy even when prior report is stalled", async () => {
  const originalFetch = globalThis.fetch;
  const calls = [];
  let releaseFirst;
  globalThis.fetch = (url, options) => {
    calls.push({ url, options });
    if (calls.length === 1) {
      return new Promise((resolve) => {
        releaseFirst = () => resolve(new Response("{}", { status: 200 }));
      });
    }
    return Promise.resolve(new Response("{}", { status: 200 }));
  };
  const events = [];
  const address = { path: testPath("movie.mp4"), subresource: { kind: "file" } };
  try {
    applyRemoteSessionId("progress-cleanup-owner", () => {});
    const earlier = enqueueVideoProgress({ address, remoteSessionId: "progress-cleanup-owner", positionSecs: 12, durationSecs: 90, ended: false });
    await new Promise((resolve) => setTimeout(resolve, 0));
    cleanupVideoViewerForTest({
      isVideoStreamViewer: true,
      snapshotProgress() {
        events.push("snapshot");
        return { address, remoteSessionId: "progress-cleanup-owner", positionSecs: 20, durationSecs: 90, ended: false, hasVideo: false };
      },
      destroy() {
        assert.equal(calls.length, 2);
        assert.equal(calls[1].options.keepalive, true);
        assert.equal(JSON.parse(calls[1].options.body).has_video, false);
        events.push("destroy");
      },
    });
    assert.deepEqual(events, ["snapshot", "destroy"]);
    releaseFirst();
    await earlier;
  } finally {
    applyRemoteSessionId(TEST_SESSION_ID, () => {});
    globalThis.fetch = originalFetch;
  }
});

const rawWindowTick = () => new Promise((resolve) => setImmediate(resolve));

async function withRawWindowRuntime(run, send) {
  const originalFetch = globalThis.fetch;
  const originalHistory = globalThis.history;
  cleanupVideoViewerForTest(null);
  await rawWindowTick();
  globalThis.history = { state: {}, replaceState() {}, pushState() {} };
  const calls = [];
  globalThis.fetch = async (url, options) => {
    if (url !== "/api/raw-prefetch-window") return new Response("{}", { status: 200 });
    const call = { body: JSON.parse(options.body), session: options.headers.get("X-mIV-Remote-Session"), signal: options.signal };
    calls.push(call);
    if (send) return send(call, calls.length);
    return new Response("{}", { status: 200, headers: { "X-mIV-Remote-Session": call.session } });
  };
  const viewer = { destroy() {}, syncPagePositionFeedback() {}, requestedPagePresentation: {} };
  try {
    applyRemoteSessionId("raw-window-owner", () => {});
    const entries = Array.from({ length: 8 }, (_, index) => ({
      name: `page${index}.dng`, kind: "image", address: { path: `C:/raw/page${index}.dng`, subresource: { kind: "file" } },
    }));
    const address = { path: "C:/raw", subresource: { kind: "file" } };
    applyContainerData(address, {
      kind: "folder", title: "RAW", effective_address: address, entries, image_count: entries.length,
      page_groups: entries.filter((_, index) => index !== 4).map((entry) => ({ anchor: entry.address, pages: entry === entries[3] ? [entries[3].address, entries[4].address] : [entry.address], slice: "full" })),
    }, false);
    openViewerPagePositionForTest(viewer, 3);
    await run({ viewer, entries, calls });
  } finally {
    cleanupVideoViewerForTest(viewer);
    await rawWindowTick();
    applyRemoteSessionId(TEST_SESSION_ID, () => {});
    globalThis.fetch = originalFetch;
    globalThis.history = originalHistory;
  }
}

function commitRawWindowPresentation(viewer) {
  ImageViewer.prototype.commitPagePresentation.call(viewer, viewerPagePresentationForTest());
}

test("RAW window emits at actual presentation commit once for cached spread and sends empty on exit", async () => {
  await withRawWindowRuntime(async ({ viewer, entries, calls }) => {
    assert.equal(calls.length, 0); // Opening the position is not a display commit.
    commitRawWindowPresentation(viewer);
    commitRawWindowPresentation(viewer);
    await rawWindowTick();
    assert.equal(calls.length, 1);
    assert.deepEqual(calls[0].body.entries, [entries[5].address, entries[6].address, entries[2].address]);
    cleanupVideoViewerForTest(viewer);
    await rawWindowTick();
    assert.deepEqual(calls[1].body.entries, []);
    assert.equal(calls[1].body.window_generation, 2);
    openViewerPagePositionForTest(viewer, 3);
    commitRawWindowPresentation(viewer);
    await rawWindowTick();
    assert.equal(calls[2].body.window_generation, 3);
  });
});

test("RAW reacquisition after position open waits for the first real presentation commit", async () => {
  await withRawWindowRuntime(async ({ viewer, entries, calls }) => {
    assert(containerRuntimeStateForTest().position.displayed); // open() initializes it.
    applyRemoteSessionId("raw-window-owner-b", () => {});
    await rawWindowTick();
    assert.equal(calls.length, 0);
    commitRawWindowPresentation(viewer);
    commitRawWindowPresentation(viewer);
    await rawWindowTick();
    assert.equal(calls.length, 1);
    assert.equal(calls[0].session, "raw-window-owner-b");
    assert.equal(calls[0].body.window_generation, 1);
    assert.deepEqual(calls[0].body.entries, [entries[5].address, entries[6].address, entries[2].address]);
  });
});

for (const status of [409, 428]) {
  for (const reacquire of [true, false]) {
    test(`RAW stale ${status} body cannot revoke ${reacquire ? "reacquired session B" : "session A after its request was aborted"}`, async () => {
      let releaseBody;
      let bodyStarted;
      const bodyEntered = new Promise((resolve) => { bodyStarted = resolve; });
      const body = new Promise((resolve) => { releaseBody = resolve; });
      try {
        await withRawWindowRuntime(async ({ viewer, calls }) => {
          commitRawWindowPresentation(viewer);
          await bodyEntered;
          if (reacquire) applyRemoteSessionId("raw-window-owner-b", () => {});
          else {
            openViewerPagePositionForTest(viewer, 4);
            commitRawWindowPresentation(viewer);
          }
          assert(calls[0].signal.aborted);
          releaseBody({ status: "expired", error: "session_required", message: "stale owner A" });
          await rawWindowTick();
          assert.equal(calls.length, 2);
          assert.equal(calls[1].session, reacquire ? "raw-window-owner-b" : "raw-window-owner");
          assert.equal(calls[1].body.window_generation, reacquire ? 1 : 2);
        }, (call, count) => {
          if (count !== 1) return new Response("{}", { status: 200, headers: { "X-mIV-Remote-Session": call.session } });
          const response = new Response("{}", { status });
          response.clone = () => ({ json: () => { bodyStarted(); return body; } });
          return response;
        });
      } finally {
        releaseBody({ status: "expired", error: "session_required" });
      }
    });
  }
}

for (const indicator of ["music_note_icon", "bottom_left_badge", "hidden"]) {
  test(`audio art indicator tile snapshot ${indicator}`, () => {
    const entry = { kind: "audio", name: "song.mp3", path: testPath("Music/song.mp3") };
    applyContainerData({path:testPath("Music"),subresource:{kind:"file"}}, { entries:[entry], page_groups:[], thumbnail_presentation:{audio_indicator:indicator} }, false);
    const tile = createGridTile(entry, 0, new Map(), null, 180, () => {});
    const preview = tile.children[0];
    assert.equal(preview.children.filter((node) => node.tagName === "IMG").length, 1);
    assert.equal(preview.children.filter((node) => node.classList.contains("audio-art-fallback")).length, 1);
    const markers = preview.children.filter((node) => node.classList.contains("audio-art-indicator") || String(node.className ?? "").includes("audio-art-indicator"));
    assert.equal(markers.length, indicator === "hidden" ? 0 : 1);
    if (indicator === "bottom_left_badge") assert.equal(markers[0].textContent, "音声");
    assert.equal(audioArtRuntimeForTest().indicator, indicator);
  });
}

test("audio NoArt binding settles and remount avoids HTTP until explicit payload refresh", async () => {
  const entry = {kind:"audio",name:"song.mp3",path:testPath("Music/song.mp3")};
  const address = {path:testPath("Music"),subresource:{kind:"file"}};
  const payload = {entries:[entry],page_groups:[]};
  const oldFetch = globalThis.fetch;
  let requests = 0;
  const urls = [];
  globalThis.fetch = async (url) => { requests += 1; urls.push(String(url)); return new Response(JSON.stringify({error:"no_thumbnail"}), {status:422,headers:{"Content-Type":"application/json"}}); };
  try {
    applyContainerData(address,payload,false);
    const owner = audioArtRuntimeForTest().owner;
    const image = new FakeElement("img");
    bindThumbnail(image,entry,null,180);
    await new Promise((resolve) => setTimeout(resolve, 15));
    assert.equal(owner.terminal(entry), "NoArt");
    assert.equal(image._thumbnailSettled,true);
    const remounted = new FakeElement("img");
    bindThumbnail(remounted,{...entry},null,180);
    assert.equal(remounted._thumbnailSettled,true);
    assert.equal(requests,1);
    applyContainerData(address,payload,false);
    const refreshed = audioArtRuntimeForTest().owner;
    assert.notEqual(refreshed.artEpoch,owner.artEpoch);
    const newImage = new FakeElement("img");
    bindThumbnail(newImage,entry,null,180);
    await new Promise((resolve) => setTimeout(resolve,15));
    assert.equal(requests,2);
    assert.notEqual(new URL(urls[0],testLocation.origin).searchParams.get("artEpoch"),new URL(urls[1],testLocation.origin).searchParams.get("artEpoch"));
  } finally { globalThis.fetch = oldFetch; }
});


test("old audio response cannot settle a refreshed listing", async () => {
  const entry = {kind:"audio",name:"old.mp3",path:testPath("Music/old.mp3")};
  const address = {path:testPath("Music"),subresource:{kind:"file"}};
  const payload = {entries:[entry],page_groups:[]};
  const oldFetch = globalThis.fetch;
  const pending = deferred();
  globalThis.fetch = () => pending.promise;
  try {
    applyContainerData(address,payload,false);
    const oldOwner = audioArtRuntimeForTest().owner;
    bindThumbnail(new FakeElement("img"),entry,null,180);
    await new Promise((resolve) => setTimeout(resolve,5));
    applyContainerData(address,payload,false);
    const nextOwner = audioArtRuntimeForTest().owner;
    pending.resolve(new Response(JSON.stringify({error:"no_thumbnail"}),{status:422}));
    await new Promise((resolve) => setTimeout(resolve,15));
    assert.equal(nextOwner.terminal(entry),undefined);
    assert.equal(oldOwner.terminal(entry),undefined);
  } finally { globalThis.fetch = oldFetch; }
});

test("received audio NoArt persists when its old DOM binding is evicted", async () => {
  const entry = {kind:"audio",name:"evicted.mp3",path:testPath("Music/evicted.mp3")};
  const address = {path:testPath("Music"),subresource:{kind:"file"}};
  const oldFetch = globalThis.fetch;
  const pending = deferred();
  let requests = 0;
  globalThis.fetch = () => { requests += 1; return pending.promise; };
  try {
    applyContainerData(address,{entries:[entry],page_groups:[]},false);
    const owner = audioArtRuntimeForTest().owner;
    const evicted = new FakeElement("img");
    bindThumbnail(evicted,entry,null,180);
    await new Promise((resolve) => setTimeout(resolve,5));
    evicted._thumbnailGeneration += 1;
    pending.resolve(new Response(JSON.stringify({error:"no_thumbnail"}),{status:422}));
    await new Promise((resolve) => setTimeout(resolve,15));
    assert.equal(owner.terminal(entry),"NoArt");
    const remount = new FakeElement("img");
    bindThumbnail(remount,entry,null,180);
    assert.equal(remount._thumbnailSettled,true);
    assert.equal(requests,1);
  } finally { globalThis.fetch = oldFetch; }
});

for (const supersession of ["listing", "session"]) {
  test(`old audio success cannot paint after ${supersession} replacement`, async () => {
    const entry = {kind:"audio",name:"stale.mp3",path:testPath("Music/stale.mp3")};
    const address = {path:testPath("Music"),subresource:{kind:"file"}};
    const payload = {entries:[entry],page_groups:[]};
    const oldFetch = globalThis.fetch;
    const oldCreate = URL.createObjectURL;
    const pending = deferred();
    let objectUrls = 0;
    globalThis.fetch = () => pending.promise;
    URL.createObjectURL = () => { objectUrls += 1; return "blob:old-owner"; };
    try {
      applyContainerData(address,payload,false);
      const image = new FakeElement("img");
      bindThumbnail(image,entry,null,180);
      await new Promise((resolve) => setTimeout(resolve,5));
      if (supersession === "session") applyRemoteSessionId("audio-new-session", () => {});
      else applyContainerData(address,payload,false);
      pending.resolve(new Response(new Uint8Array([1,2,3]),{status:200}));
      await new Promise((resolve) => setTimeout(resolve,15));
      assert.equal(objectUrls,0,"obsolete audio owner cannot allocate or adopt an object URL");
      assert.equal(image.src,undefined);
      assert.equal(image.classList.contains("thumb-ready"),false);
    } finally {
      applyRemoteSessionId(TEST_SESSION_ID, () => {});
      globalThis.fetch = oldFetch;
      URL.createObjectURL = oldCreate;
    }
  });
}

test("normal audio NoArt does not emit error telemetry but generation failure does", async () => {
  const entry = {kind:"audio",name:"empty.mp3",path:testPath("Music/empty.mp3")};
  const address = {path:testPath("Music"),subresource:{kind:"file"}};
  const oldFetch = globalThis.fetch;
  const errors = [];
  setRuntimeTestErrorObserver((error) => errors.push(error));
  try {
    for (const error of ["no_thumbnail", "miv_thumbnail_error"]) {
      applyContainerData(address,{entries:[entry],page_groups:[]},false);
      globalThis.fetch = async () => new Response(JSON.stringify({error}),{status:422});
      bindThumbnail(new FakeElement("img"),entry,null,180);
      await new Promise((resolve) => setTimeout(resolve,15));
      assert.equal(audioArtRuntimeForTest().owner.terminal(entry),error === "no_thumbnail" ? "NoArt" : "Failed");
      assert.equal(errors.length,error === "no_thumbnail" ? 0 : 1);
    }
    assert.equal(errors[0].category,"fetch_non_2xx");
  } finally {
    setRuntimeTestErrorObserver(null);
    globalThis.fetch = oldFetch;
  }
});

test("session admission renews retained audio listing so remounted tiles can paint", async () => {
  const entry = {kind:"audio",name:"session.mp3",path:testPath("Music/session.mp3")};
  const address = {path:testPath("Music"),subresource:{kind:"file"}};
  const oldFetch = globalThis.fetch;
  const oldCreate = URL.createObjectURL;
  const pending = deferred();
  let requests = 0;
  globalThis.fetch = () => ++requests === 1 ? pending.promise : Promise.resolve(new Response(new Uint8Array([1]),{status:200}));
  URL.createObjectURL = () => "blob:current-session";
  try {
    applyContainerData(address,{entries:[entry],page_groups:[]},false);
    const oldOwner = audioArtRuntimeForTest().owner;
    const oldImage = new FakeElement("img");
    bindThumbnail(oldImage,entry,null,180);
    await new Promise((resolve) => setTimeout(resolve,5));
    applyRemoteSessionId("audio-renewed-session", () => {});
    const owner = audioArtRuntimeForTest().owner;
    assert(owner,"retained ordinary listing gets a current owner");
    assert.notEqual(owner,oldOwner);
    assert.notEqual(owner.artEpoch,oldOwner.artEpoch);
    assert.equal(owner.sessionId,"audio-renewed-session");
    const currentImage = new FakeElement("img");
    bindThumbnail(currentImage,entry,null,180);
    await new Promise((resolve) => setTimeout(resolve,15));
    assert.equal(currentImage.classList.contains("thumb-ready"),true);
    pending.resolve(new Response(JSON.stringify({error:"no_thumbnail"}),{status:422}));
    await new Promise((resolve) => setTimeout(resolve,15));
    assert.equal(owner.terminal(entry),undefined);
    assert.equal(oldImage.classList.contains("thumb-ready"),false);
  } finally {
    pending.resolve(new Response("{}",{status:422}));
    applyRemoteSessionId(TEST_SESSION_ID, () => {});
    URL.createObjectURL = oldCreate;
    globalThis.fetch = oldFetch;
  }
});

for (const extension of ["mp3", "flac"]) {
  test(`persistent ${extension} keeps logical audio address while forwarding sidecar`, () => {
    const audio = {path:testPath(`Music/song.${extension}`),subresource:{kind:"file"}};
    const source = {path:testPath("Music/song.jpg"),subresource:{kind:"file"}};
    const entry = normalizePersistentCollectionEntry({entry_id:"entry-a",source_identity:"physical-a",name:`song.${extension}`,state:{state:"available",kind:"audio",address:audio,thumbnail_address:source}});
    assert.equal(entry.kind,"audio");
    assert.deepEqual(entry.address,audio);
    assert.deepEqual(entry.thumbnail_address,source);
    assert.deepEqual(thumbnailRequestQueryForEntry(entry,{w:180,artEpoch:"new-list"}),{path:audio.path,w:180,artEpoch:"new-list",thumbnail_source_path:source.path});
    assert.equal(persistentCollectionIdentityKey(entry.persistent_identity),"saved:entry-a:physical-a");
  });
}

for (const body of [JSON.stringify({error:"miv_thumbnail_error"}), "malformed JSON"]) {
  test(`audio 422 ${body} settles Failed outside DOM and avoids remount HTTP`, async () => {
    const entry = {kind:"audio",name:"failed.mp3",path:testPath("Music/failed.mp3")};
    const oldFetch = globalThis.fetch;
    let requests = 0;
    globalThis.fetch = async () => {requests += 1; return new Response(body,{status:422});};
    try {
      applyContainerData({path:testPath("Music"),subresource:{kind:"file"}},{entries:[entry],page_groups:[]},false);
      const image = new FakeElement("img");
      bindThumbnail(image,entry,null,180);
      await new Promise((resolve) => setTimeout(resolve,15));
      assert.equal(audioArtRuntimeForTest().owner.terminal(entry),"Failed");
      assert.equal(image._thumbnailSettled,true);
      const remount = new FakeElement("img");
      bindThumbnail(remount,entry,null,180);
      assert.equal(remount._thumbnailSettled,true);
      assert.equal(requests,1);
    } finally {globalThis.fetch = oldFetch;}
  });
}

test("intentional audio binding abort does not publish NoArt or Failed", async () => {
  const entry = {kind:"audio",name:"aborted.mp3",path:testPath("Music/aborted.mp3")};
  const oldFetch = globalThis.fetch;
  globalThis.fetch = (_url,options) => new Promise((_resolve,reject) => options.signal.addEventListener("abort", () => reject(new DOMException("canceled","AbortError"))));
  try {
    applyContainerData({path:testPath("Music"),subresource:{kind:"file"}},{entries:[entry],page_groups:[]},false);
    const image = new FakeElement("img");
    bindThumbnail(image,entry,null,180);
    await new Promise((resolve) => setTimeout(resolve,5));
    image._thumbnailController.abort();
    await new Promise((resolve) => setTimeout(resolve,5));
    assert.equal(audioArtRuntimeForTest().owner.terminal(entry),undefined);
  } finally {globalThis.fetch = oldFetch;}
});

for (const cancellation of ["eviction", "recycled binding", "aborted controller"]) {
  test(`audio decode ${cancellation} does not persist a terminal failure`, async () => {
    const entry = {kind:"audio",name:"decoding.mp3",path:testPath("Music/decoding.mp3")};
    const replacement = {kind:"audio",name:"next.mp3",path:testPath("Music/next.mp3")};
    const oldFetch = globalThis.fetch;
    const pending = deferred();
    const decodeStarted = deferred();
    let requests = 0;
    let decodes = 0;
    globalThis.fetch = async () => {
      requests += 1;
      return new Response(new Uint8Array([1,2,3]),{status:200});
    };
    FakeElement.decodeHook = () => {
      if (++decodes !== 1) return Promise.resolve();
      decodeStarted.resolve();
      return pending.promise;
    };
    const errors = [];
    setRuntimeTestErrorObserver((error) => errors.push(error));
    try {
      applyContainerData({path:testPath("Music"),subresource:{kind:"file"}},
        {entries:[entry,replacement],page_groups:[]},false);
      const owner = audioArtRuntimeForTest().owner;
      const image = new FakeElement("img");
      bindThumbnail(image,entry,null,180);
      await decodeStarted.promise;
      if (cancellation === "recycled binding") {
        bindThumbnail(image,replacement,null,180);
      } else {
        image._thumbnailController.abort();
        if (cancellation === "eviction") {
          image._thumbnailGeneration += 1;
          image.removeAttribute("src");
        }
      }
      pending.reject(new DOMException("source removed while decoding","EncodingError"));
      await new Promise((resolve) => setTimeout(resolve,15));
      assert.equal(owner.terminal(entry),undefined);
      assert.equal(owner.terminal(replacement),undefined);
      assert.equal(errors.length,0,"intentional cancellation is not a decode failure");
      if (cancellation === "recycled binding") {
        assert.equal(image.classList.contains("thumb-ready"),true);
        assert.equal(image.classList.contains("thumb-missing"),false);
      } else {
        assert.equal(image._thumbnailSettled,false,"canceled binding remains eligible for revisit");
      }
      const revisit = new FakeElement("img");
      bindThumbnail(revisit,entry,null,240);
      await new Promise((resolve) => setTimeout(resolve,15));
      assert.equal(revisit.classList.contains("thumb-ready"),true);
      assert.equal(requests,cancellation === "recycled binding" ? 3 : 2);
    } finally {
      FakeElement.decodeHook = null;
      setRuntimeTestErrorObserver(null);
      globalThis.fetch = oldFetch;
    }
  });
}

test("current audio decode failure remains terminal for its listing", async () => {
  const entry = {kind:"audio",name:"corrupt.mp3",path:testPath("Music/corrupt.mp3")};
  const oldFetch = globalThis.fetch;
  let requests = 0;
  globalThis.fetch = async () => {requests += 1; return new Response(new Uint8Array([1]),{status:200});};
  FakeElement.decodeHook = async () => {throw new DOMException("corrupt image","EncodingError");};
  try {
    applyContainerData({path:testPath("Music"),subresource:{kind:"file"}},{entries:[entry],page_groups:[]},false);
    const image = new FakeElement("img");
    bindThumbnail(image,entry,null,180);
    await new Promise((resolve) => setTimeout(resolve,15));
    assert.equal(audioArtRuntimeForTest().owner.terminal(entry),"Failed");
    assert.equal(image._thumbnailSettled,true);
    bindThumbnail(new FakeElement("img"),entry,null,180);
    assert.equal(requests,1);
  } finally {
    FakeElement.decodeHook = null;
    globalThis.fetch = oldFetch;
  }
});


test("G1 extracted view keys select only a session view kind", async () => {
  const { extractedResultViewMode } = await import("./app.js");
  for (const direction of ["ltr", "rtl"]) {
    for (const requested of ["ltr", "ltr_cover", "rtl", "rtl_cover"]) {
      assert.equal(extractedResultViewMode(requested, direction), direction);
    }
    assert.equal(extractedResultViewMode("single", direction), "single");
    assert.equal(extractedResultViewMode("split_ltr", direction), `split_${direction}`);
    assert.equal(extractedResultViewMode("split_rtl", direction), `split_${direction}`);
  }
});

test("G1 extracted menu exposes the three temporary display choices", () => {
  const menu = viewerMenuDefinitions({ hasContainer: true, barsVisible: true, extractedResult: true,
    supportsFinalCoverSetting: true, supportsSingletonPlacementSetting: true, supportsPageAloneSetting: true });
  assert.equal(menu.spread.actions.length, 4);
  assert.deepEqual(menu.spread.actions.slice(1).map(([,label])=>label), ["1ページ表示","見開き","横長分割"]);
  assert.match(menu.spread.title, /記憶しません/);
});

test("composed books offer mode-only choices and retain automatic preference controls", () => {
  const menu = viewerMenuDefinitions({ hasContainer: true, barsVisible: true, compositionManaged: true,
    supportsFinalCoverSetting: true, supportsSingletonPlacementSetting: true, supportsPageAloneSetting: true });
  const choices = menu.spread.actions.filter(([name]) => name.startsWith("spread_"));
  assert.deepEqual(choices.map(([, label]) => label), ["1ページ表示", "見開き", "横長分割"]);
  assert.equal(choices[1][3].modeOnly, true);
  assert.equal(choices[2][3].modeOnly, true);
  assert.match(menu.spread.title, /方向・表紙はPCで編集/);
  for (const page of ["final_cover", "singleton_placement", "singleton_placement_last", "page_alone"]) {
    assert.ok(menu.spread.actions.some((action) => action[3]?.menuPage === page));
  }
  assert.equal(menu.final_cover.actions.length, 4);
});

test("explicit blank presentation carries its core trim side without a partner", () => {
  const fileAddress = (path) => ({ path, subresource: { kind: "file" } });
  const entry = { name: "page.jpg", address: fileAddress("book/page.jpg") };
  const contextAddress = fileAddress("book");
  const byAddress = new Map([[remoteAddressIdentity(entry.address), entry]]);
  for (const [direction, pageSide, displaySlot] of [
    ["ltr", "leading", "spread_left"], ["ltr", "trailing", "spread_right"],
    ["rtl", "leading", "spread_right"], ["rtl", "trailing", "spread_left"],
  ]) {
    const presentationSlots = normalizePagePresentationSlots([
      { address: entry.address, role: "navigation", display_slot: displaySlot },
    ], [entry], byAddress, entry);
    const group = { navigationEntries: [entry], presentationSlots, slice: "full" };
    assert.deepEqual(pageRenderContextForSlot(group, 0, contextAddress), {
      context_address: contextAddress, display_slot: displaySlot, spread_partner: null,
    }, `${direction}/${pageSide}`);
    assert.notEqual(pageGroupPresentationIdentity(group), pageGroupPresentationIdentity({ ...group,
      presentationSlots: [{ entry, role: "navigation" }],
    }));
  }
  for (const mode of ["single", "force_single", "split_ltr", "split_rtl", "ordinary_singleton"]) {
    const group = { navigationEntries: [entry], presentationSlots: [{ entry, role: "navigation" }], slice: "full" };
    assert.deepEqual(pageRenderContextForSlot(group, 0, contextAddress), {
      context_address: contextAddress, display_slot: "single", spread_partner: null,
    }, mode);
  }
  assert.equal(normalizePagePresentationSlots([
    { address: entry.address, role: "navigation", display_slot: "bad" },
  ], [entry], byAddress, entry), null);
});


test("G1 Remote return adoption restores the book response after temporary A2 spread", () => {
  const address = {path:testPath("Book"),subresource:{kind:"file"}};
  const entries = [1,2,3].map((i)=>({kind:"image",name:`${i}.jpg`,path:testPath(`Book/${i}.jpg`)}));
  const book = {entries,configured_spread_mode:"rtl_cover",effective_spread_mode:"rtl_cover",
    reading_direction:"rtl",page_groups:[[0],[1,2]]};
  applyContainerData(address,book,false);
  const before = containerRuntimeStateForTest();
  const route = {collectionKind:"rating",value:4};
  for (const mode of ["single","ltr"]) {
    applyCollectionData(route,{entries,configured_spread_mode:mode,effective_spread_mode:mode,
      reading_direction:"ltr",page_groups:mode === "single" ? [[0],[1],[2]] : [[0,1],[2]]},false);
    assert.equal(containerRuntimeStateForTest().container,null);
  }
  applyContainerData(address,book,false);
  const after = containerRuntimeStateForTest();
  assert.deepEqual(after.container,before.container);
  assert.deepEqual(after.pageGroups,before.pageGroups);
});

test("horizontal button labels follow configured mode and reading direction across container and collection updates", () => {
  const originalHistory = globalThis.history;
  globalThis.history = { state: {}, replaceState() {} };
  const address = { path: testPath("horizontal-input"), subresource: { kind: "file" } };
  const entries = [1, 2].map((index) => ({ kind: "image", name: `${index}.jpg`,
    address: { path: testPath(`horizontal-input/${index}.jpg`), subresource: { kind: "file" } } }));
  const labels = {};
  const viewer = {
    destroy() {},
    syncPagePositionFeedback() { ImageViewer.prototype.syncPagePositionFeedback.call(this); },
    previous: { setAttribute: (name, value) => { labels.left = [name, value]; } },
    next: { setAttribute: (name, value) => { labels.right = [name, value]; } },
  };
  try {
    for (const kind of ["container", "collection"]) {
      for (const [configuredMode, direction, expectedRtl] of [
        ["rtl", "rtl", true], ["single", "rtl", true], ["single", "ltr", false],
        ["rtl_cover", "rtl", true], ["ltr", "rtl", false],
      ]) {
        const data = {
          entries, image_count: entries.length,
          configured_spread_mode: configuredMode, effective_spread_mode: "single", reading_direction: direction,
          page_groups: entries.map((entry) => ({ anchor: entry.address, pages: [entry.address], slice: "full" })),
        };
        if (kind === "container") applyContainerData(address, data, true);
        else applyCollectionData({ collectionKind: "rating", value: "4" }, data, true);
        assert.equal(openViewerPagePositionForTest(viewer, 0), true);
        viewer.syncPagePositionFeedback();
        assert.deepEqual(labels.left, ["aria-label", expectedRtl ? "次の画像" : "前の画像"], kind);
        assert.deepEqual(labels.right, ["aria-label", expectedRtl ? "前の画像" : "次の画像"], kind);
        assert.equal(viewerPagePresentationForTest().seekState.direction, direction, kind);
      }
    }
  } finally {
    cleanupVideoViewerForTest(viewer);
    globalThis.history = originalHistory;
  }
});

for (const [selectedMode, expectedMode] of [["ltr", "rtl"], ["split_ltr", "split_rtl"]]) {
  test(`mode-only ${selectedMode} keeps RTL input and labels before the response`, async () => {
    const originalHistory = globalThis.history;
    const originalFetch = globalThis.fetch;
    const responseGate = deferred();
    globalThis.history = { state: {}, replaceState() {} };
    globalThis.fetch = async () => {
      await responseGate.promise;
      return new Response("{}", { status: 200 });
    };
    const address = { path: testPath("mode-only-input"), subresource: { kind: "file" } };
    const entry = { kind: "image", name: "1.jpg",
      address: { path: testPath("mode-only-input/1.jpg"), subresource: { kind: "file" } } };
    const labels = {};
    const viewer = {
      destroy() {},
      syncPagePositionFeedback() { ImageViewer.prototype.syncPagePositionFeedback.call(this); },
      previous: { setAttribute: (_name, value) => { labels.left = value; } },
      next: { setAttribute: (_name, value) => { labels.right = value; } },
    };
    try {
      applyContainerData(address, {
        entries: [entry], image_count: 1, composition_managed: true,
        configured_spread_mode: "single", effective_spread_mode: "single", reading_direction: "rtl",
        page_groups: [{ anchor: entry.address, pages: [entry.address], slice: "full" }],
      }, false);
      assert.equal(openViewerPagePositionForTest(viewer, 0), true);
      assert.equal(requestSpreadMode(selectedMode, true), true);
      // No response can have arrived: the write is still behind responseGate.
      const snapshot = containerRuntimeStateForTest();
      const rtl = inputAdvancesRightToLeft(snapshot.spreadMode, snapshot.readingDirection);
      assert.equal(commandFromKey({ key: "ArrowRight", rtl }, "viewer").name, CommandName.PREV_PAGE);
      assert.equal(viewerTapCommand(290, 300, rtl).name, CommandName.PREV_PAGE);
      assert.equal(viewerPageButtonState("right", rtl).commandName, CommandName.PREV_PAGE);
      assert.deepEqual(labels, { left: "次の画像", right: "前の画像" });
      assert.equal(snapshot.spreadMode, expectedMode);
      assert.equal(snapshot.readingDirection, "rtl");
    } finally {
      cleanupVideoViewerForTest(viewer);
      responseGate.resolve();
      await new Promise((resolve) => setImmediate(resolve));
      globalThis.fetch = originalFetch;
      globalThis.history = originalHistory;
    }
  });
}


test("compiled_book_display_and_seek_share_number_eligibility", async () => {
  const runtime = await import("./app.js?compiled-book-number-eligibility");
  const previousFetch = globalThis.fetch;
  const previousHistory = globalThis.history;
  const previousDocumentElement = document.documentElement;
  const previousFocus = FakeElement.prototype.focus;
  const originalLoadGroup = runtime.ImageViewer.prototype.loadGroup;
  const address = { path: testPath("compiled-number-eligibility"), subresource: { kind: "file" } };
  const entries = [2, 3].map((n) => ({ kind: "image", name: `${n}.png`,
    address: { path: `${address.path}/${n}.png`, subresource: { kind: "file" } } }));
  let otherCount = 0;
  let viewer = null;
  let loaded = null;
  document.documentElement = {};
  FakeElement.prototype.focus = () => {};
  globalThis.history = { state: {}, replaceState(value) { this.state = value; }, pushState(value) { this.state = value; } };
  globalThis.fetch = async (input, init = {}) => {
    const url = new URL(input, testLocation.origin);
    if (url.pathname === "/api/container") return Response.json({
      kind: "folder", entries, image_count: 2, video_count: 1, other_count: otherCount,
      open_mode: "first_page", book_page_numbers: { total: 3, entries: [2, 3] },
      page_groups: entries.map((entry) => ({ anchor: entry.address, pages: [entry.address], slice: "full" })),
    });
    if (url.pathname === "/api/page") return new Promise((_resolve, reject) => {
      const cancel = () => reject(new DOMException("test page cancelled", "AbortError"));
      if (init.signal?.aborted) cancel();
      else init.signal?.addEventListener("abort", cancel, { once: true });
    });
    return Response.json({ applied: true });
  };
  runtime.ImageViewer.prototype.loadGroup = async function(group) {
    viewer = this;
    loaded = group;
    return { outcome: ViewerGroupLoadOutcome.APPLIED };
  };
  try {
    runtime.applyRemoteSessionId(TEST_SESSION_ID, () => {});
    for (const count of [0, 1]) {
      otherCount = count;
      loaded = null;
      await runtime.showContainer(address);
      for (let turn = 0; turn < 100 && !loaded; turn += 1) await new Promise((resolve) => setImmediate(resolve));
      assert.ok(loaded);
      // Use a mapped first number as well, so rejecting the map changes the display payload.
      assert.deepEqual(loaded.pageNumbers, [count === 0 ? 2 : 1]);
      assert.equal(loaded.seekState.visible, count === 0);
      assert.equal(loaded.seekState.label.endsWith(" / 3"), count === 0);
      runtime.cleanupVideoViewerForTest(viewer);
      viewer = null;
    }
  } finally {
    if (viewer) runtime.cleanupVideoViewerForTest(viewer);
    runtime.applyRemoteSessionId("", () => {});
    for (let turn = 0; turn < 10; turn += 1) await new Promise((resolve) => setImmediate(resolve));
    runtime.ImageViewer.prototype.loadGroup = originalLoadGroup;
    if (previousFocus) FakeElement.prototype.focus = previousFocus;
    else delete FakeElement.prototype.focus;
    globalThis.fetch = previousFetch;
    globalThis.history = previousHistory;
    document.documentElement = previousDocumentElement;
  }
});

test("compiled_book_page_numbers_are_adopted_per_container_and_mixed_ordinary_folders_keep_their_summary", () => {
  const originalHistory = globalThis.history;
  globalThis.history = { state: {}, replaceState() {} };
  const address = { path: testPath("book1200"), subresource: { kind: "file" } };
  const entries = [1, 3, 5].map((number) => ({ kind: "image", name: `${number}.png`,
    address: { path: testPath(`book1200/${number}.png`), subresource: { kind: "file" } } }));
  const data = { kind: "folder", entries, image_count: 3, video_count: 2, other_count: 0,
    page_groups: entries.map((entry) => ({ anchor: entry.address, pages: [entry.address], slice: "full" })),
    book_page_numbers: { total: 5, entries: [1, 3, 5] } };
  const viewer = { destroy() {} };
  try {
    applyContainerData(address, data, false);
    assert.equal(openViewerPagePositionForTest(viewer, 1), true);
    assert.equal(viewerPagePresentationForTest().seekState.label, "3 / 5");
    assert.equal(viewerPagePresentationForTest().seekState.visible, true);
    assert.equal(viewerPagePresentationForTest().seekState.max, 4);
    applyContainerData(address, { ...data, other_count: 1 }, false);
    assert.equal(viewerPagePresentationForTest().seekState.visible, false);
    assert.equal(viewerPagePresentationForTest().seekState.label, "\u753b\u50cf 3 \u30d5\u30a1\u30a4\u30eb\u3001\u52d5\u753b 2 \u30d5\u30a1\u30a4\u30eb\u3001\u305d\u306e\u4ed6 1 \u4ef6");
    applyContainerData(address, { ...data, entries: entries.slice(1, 2), image_count: 1,
      page_groups: data.page_groups.slice(1, 2), book_page_numbers: { total: 5, entries: [3] } }, false);
    assert.equal(openViewerPagePositionForTest(viewer, 0), true);
    assert.equal(viewerPagePresentationForTest().seekState.visible, false);
    assert.equal(viewerPagePresentationForTest().seekState.label, "3 / 5");
    const { book_page_numbers, ...ordinary } = data;
    applyContainerData(address, { ...ordinary, book_page_numbers }, false);
    assert.equal(openViewerPagePositionForTest(viewer, 1), true);
    assert.equal(viewerPagePresentationForTest().seekState.label, "3 / 5");
    assert.equal(viewerPagePresentationForTest().seekState.visible, true);
    applyContainerData(address, ordinary, false);
    assert.equal(viewerPagePresentationForTest().seekState.label, "\u753b\u50cf 3 \u30d5\u30a1\u30a4\u30eb\u3001\u52d5\u753b 2 \u30d5\u30a1\u30a4\u30eb");
    assert.equal(viewerPagePresentationForTest().seekState.visible, false);
    applyContainerData(address, { ...ordinary, video_count: 0 }, false);
    assert.equal(openViewerPagePositionForTest(viewer, 1), true);
    assert.equal(viewerPagePresentationForTest().seekState.label, "2 / 3");
    assert.equal(viewerPagePresentationForTest().seekState.visible, true);
  } finally {
    cleanupVideoViewerForTest(viewer);
    globalThis.history = originalHistory;
  }
});


test("compiled book seek handlers map taps, relative drags and repeated native arrow steps", async (t) => {
  installPinBootDom(t);
  const runtime = await import("./app.js?compiled-book-seek-handlers");
  const previousFetch = globalThis.fetch;
  const previousHistory = globalThis.history;
  const previousDocumentElement = document.documentElement;
  const previousFocus = FakeElement.prototype.focus;
  const originalLoadGroup = runtime.ImageViewer.prototype.loadGroup;
  const address = { path: testPath("compiled-seek"), subresource: { kind: "file" } };
  const entries = [1, 3, 5].map((n) => ({ kind: "image", name: `${n}.png`,
    address: { path: `${address.path}/${n}.png`, subresource: { kind: "file" } } }));
  let direction = "ltr";
  let viewer = null;
  const settle = async () => {
    for (let turn = 0; turn < 12; turn += 1) await new Promise((resolve) => setImmediate(resolve));
  };
  document.documentElement = {};
  FakeElement.prototype.focus = () => {};
  globalThis.history = { state: {}, replaceState(value) { this.state = value; }, pushState(value) { this.state = value; } };
  globalThis.fetch = async (input, init = {}) => {
    const url = new URL(input, testLocation.origin);
    if (url.pathname === "/api/session/acquire") return Response.json({ status: "active", session_id: TEST_SESSION_ID });
    if (url.pathname === "/api/container") return Response.json({
      kind: "folder", entries, image_count: 3, video_count: 4, other_count: 0,
      open_mode: "first_page", reading_direction: direction,
      book_page_numbers: { total: 7, entries: [1, 3, 5] },
      page_groups: entries.map((entry) => ({ anchor: entry.address, pages: [entry.address], slice: "full" })),
    });
    if (url.pathname === "/api/page") return new Promise((_resolve, reject) => {
      const cancel = () => reject(new DOMException("test page cancelled", "AbortError"));
      if (init.signal?.aborted) cancel();
      else init.signal?.addEventListener("abort", cancel, { once: true });
    });
    return Response.json({ applied: true });
  };
  runtime.ImageViewer.prototype.loadGroup = async function(group) {
    viewer = this;
    this.commitPagePresentation(group);
    this.setSeekState(group.seekState);
    return { outcome: ViewerGroupLoadOutcome.APPLIED };
  };
  try {
    runtime.applyRemoteSessionId(TEST_SESSION_ID, () => {});
    for (const rtl of [false, true]) {
      direction = rtl ? "rtl" : "ltr";
      await runtime.showContainer(address);
      await settle();
      assert.ok(viewer);
      const input = viewer.seekInput;
      input.getBoundingClientRect = () => ({ left: 0, width: 600 });
      input.setPointerCapture = () => {};
      input.hasPointerCapture = () => false;
      const native = (type, value) => {
        if (type === "input") {
          const forward = Number(value) > Number(input.value);
          input.dispatchEvent({ type: "keydown", key: forward !== rtl ? "ArrowRight" : "ArrowLeft" });
        }
        input.value = String(value);
        input.dispatchEvent({ type, stopPropagation() {} });
      };
      // Emulate the browser range default for each ArrowRight/ArrowLeft: one
      // logical tick (RTL uses the opposite physical arrow). No key handler
      // synthesizes input in the fake DOM, so dispatch its resulting events.
      native("input", 1);
      assert.equal(input.value, "2");
      native("input", 3); // another arrow before change must advance again
      assert.equal(input.value, "4");
      native("change", input.value);
      await settle();
      assert.equal(runtime.viewerPagePresentationForTest().seekState.groupIndex, 2);
      assert.equal(input.value, "4"); // change did not advance twice
      native("input", 5); // trailing video ticks cannot move beyond the last image
      assert.equal(input.value, "4");
      native("change", input.value);
      await settle();
      native("input", 3);
      assert.equal(input.value, "2");
      native("change", input.value);
      await settle();
      native("input", 1);
      assert.equal(input.value, "0");
      native("change", input.value);
      await settle();
      native("input", 0);
      assert.equal(input.value, "0");
      native("change", input.value);
      await settle();
      let pointerId = 1;
      const pointer = (type, x) => input.dispatchEvent({ type, pointerId, clientX: x,
        clientY: 20, isPrimary: true, button: 0, cancelable: true,
        preventDefault() {}, stopPropagation() {} });
      pointer("pointerdown", 300);
      pointer("pointerup", 300); // position 3 ties: select earlier group at 2
      await settle();
      assert.equal(runtime.viewerPagePresentationForTest().seekState.groupIndex, 1);
      assert.equal(input.value, "2");
      pointerId += 1;
      pointer("pointerdown", 300);
      pointer("pointermove", rtl ? 100 : 500); // relative +2 from group position 2
      assert.equal(input.value, "4");
      pointer("pointerup", rtl ? 100 : 500);
      await settle();
      assert.equal(runtime.viewerPagePresentationForTest().seekState.groupIndex, 2);
      assert.equal(input.value, "4");
    }
  } finally {
    if (viewer) runtime.cleanupVideoViewerForTest(viewer);
    runtime.applyRemoteSessionId("", () => {});
    await settle();
    runtime.ImageViewer.prototype.loadGroup = originalLoadGroup;
    if (previousFocus) FakeElement.prototype.focus = previousFocus;
    else delete FakeElement.prototype.focus;
    globalThis.fetch = previousFetch;
    globalThis.history = previousHistory;
    document.documentElement = previousDocumentElement;
  }
});
