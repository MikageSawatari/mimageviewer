import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";
import * as commandCore from "./command-core.mjs";
import { CommandName } from "./command-core.mjs";

import {
  IOS_VOLUME_NOTICE,
  VideoGenerationSwitchOwner,
  VIDEO_PANEL_TABS,
  VideoPlaybackControlState,
  VideoSeekPreviewOwner,
  VideoStreamMenu,
  VideoStreamViewer,
  hlsBufferConfig,
  hlsErrorTelemetryDetails,
  hlsFragmentLoadMetrics,
  iosOrIpadosDeviceFromNavigator,
  isIosOrIpadosDevice,
  preventVideoNativeZoom,
  resolveVideoPlaylist,
  videoAudioProcessingPresentation,
  videoControlMenuPresentation,
  videoEndDecision,
  videoPlayRejectionDecision,
  videoPlaybackControlTransition,
  videoPlaybackStallDecision,
  videoHealthSample,
  videoHealthSamplingDecision,
  videoSeekRelativeDragValue,
  videoVolumeRelativeDragValue,
  videoUserErrorMessage,
} from "./video-stream.mjs";

test("audio-only server state hides the video surface without changing the media owner", () => {
  const classes = new Set();
  const viewer = {
    hasVideo: true,
    root: {
      classList: {
        toggle(name, enabled) {
          if (enabled) classes.add(name);
          else classes.delete(name);
        },
      },
    },
    video: { hidden: false },
    audioSurface: { hidden: true },
  };

  VideoStreamViewer.prototype.setHasVideo.call(viewer, false);
  assert.equal(viewer.hasVideo, false);
  assert.equal(viewer.video.hidden, true);
  assert.equal(viewer.audioSurface.hidden, false);
  assert.equal(classes.has("audio-only-stream-viewer"), true);

  VideoStreamViewer.prototype.setHasVideo.call(viewer, true);
  assert.equal(viewer.video.hidden, false);
  assert.equal(viewer.audioSurface.hidden, true);
  assert.equal(classes.has("audio-only-stream-viewer"), false);
});

test("blocked remote session stops playback once and prevents another poll", () => {
  const calls = [];
  const viewer = {
    remoteSessionState: { blocksInteraction: false },
    remoteSessionResume: null,
    destroyed: false,
    playRequested: true,
    currentPosition: () => 42.5,
    clearPoll: () => calls.push("clear_poll"),
    clearHealthTelemetry: () => calls.push("clear_health"),
    generationSwitch: { cancel: () => calls.push("cancel_switch") },
    seekThumbnailAbort: { abort: () => calls.push("abort_thumbnail") },
    clearWaiting: () => calls.push("clear_waiting"),
    stopPlaylistPlayback: () => calls.push("stop_playback"),
  };
  VideoStreamViewer.prototype.applyRemoteSessionState.call(viewer, {
    blocksInteraction: true,
  });
  assert.deepEqual(viewer.remoteSessionResume, {
    positionSecs: 42.5,
    restorePlaying: true,
  });
  assert.deepEqual(calls, [
    "clear_poll",
    "clear_health",
    "cancel_switch",
    "abort_thumbnail",
    "clear_waiting",
    "stop_playback",
  ]);
  VideoStreamViewer.prototype.applyRemoteSessionState.call(viewer, {
    blocksInteraction: true,
  });
  assert.equal(calls.length, 6);

  let cleared = false;
  VideoStreamViewer.prototype.schedulePoll.call({
    clearPoll: () => { cleared = true; },
    destroyed: false,
    remoteSessionState: { blocksInteraction: true },
    session: 7,
  });
  assert.equal(cleared, true);
});

test("video reconnect resumes the captured position and play intent", async () => {
  const restarted = [];
  const viewer = {
    remoteSessionResume: { positionSecs: 42.5, restorePlaying: false },
    remoteSessionState: { blocksInteraction: false },
    destroyed: false,
    restartAt: async (...args) => restarted.push(args),
  };
  assert.equal(
    await VideoStreamViewer.prototype.resumeAfterRemoteSessionReconnect.call(viewer),
    true
  );
  assert.deepEqual(restarted, [[42.5, false]]);
  assert.equal(viewer.remoteSessionResume, null);
});

test("video start ends a busy attempt visibly instead of retrying forever", async () => {
  const notices = [];
  const failures = [];
  let startRequests = 0;
  let startBody;
  const busy = Object.assign(new Error("busy"), {
    status: 503,
    code: "stream_busy",
  });
  const viewer = {
    playbackControlState: VideoPlaybackControlState.PLAY_REQUESTED,
    destroyed: false,
    address: { path: "C:/Movies/movie.mp4", subresource: { kind: "file" } },
    quality: "standard",
    abortController: { signal: new AbortController().signal },
    clearPoll: () => {},
    clearHealthTelemetry: () => {},
    rememberPlaybackError: () => {},
    showNotice: (...args) => notices.push(args),
    apiPostJson: async (_path, body) => {
      startRequests += 1;
      startBody = body;
      throw busy;
    },
    requestWithWaiting: () => {
      throw new Error("start must not enter the unbounded waiting loop");
    },
    showStartFailure: (error) => failures.push(error),
    transitionPlaybackControl(event) {
      return VideoStreamViewer.prototype.transitionPlaybackControl.call(this, event);
    },
  };

  await VideoStreamViewer.prototype.start.call(viewer, null, true, 2);

  assert.equal(startRequests, 1);
  assert.deepEqual(startBody, { quality: "standard", audio_track: 2 });
  assert.deepEqual(notices, [["動画を準備しています。", "waiting"]]);
  assert.deepEqual(failures, [busy]);
});

test("audio track menu command uses core labels and selected server state", () => {
  const tracks = [
    { stream_index: 1, label: "1: 日本語 — aac 2ch", is_default: false },
    { stream_index: 2, label: "2: English — ac3 6ch (既定)", is_default: true },
  ];
  const menu = { mediaState: () => ({ audioTracks: tracks, audioTrack: 2, hasVideo: true }) };
  const actions = VideoStreamMenu.prototype.definition.call(menu, "controls").actions;
  assert.deepEqual(actions.filter(([name]) => name === CommandName.MEDIA_AUDIO_TRACK), [
    [CommandName.MEDIA_AUDIO_TRACK, tracks[0].label, "音声トラック", { streamIndex: 1 }],
    [CommandName.MEDIA_AUDIO_TRACK, tracks[1].label, "音声トラック", { streamIndex: 2 }],
  ]);
  menu.mediaState = () => ({ audioTracks: tracks.slice(0, 1), audioTrack: 1 });
  assert.equal(VideoStreamMenu.prototype.definition.call(menu, "controls").actions
    .some(([name]) => name === CommandName.MEDIA_AUDIO_TRACK), false);
  const button = () => ({
    selected: false,
    classList: { toggle(name, value) { if (name === "is-current") this.owner.selected = value; } },
    setAttribute(name, value) { if (name === "aria-pressed") this.pressed = value; },
  });
  const first = button();
  const second = button();
  first.classList.owner = first;
  second.classList.owner = second;
  VideoStreamMenu.prototype.setMediaState.call({
    qualityButtons: new Map(), audioTrackButtons: new Map([[1, first], [2, second]]),
  }, { audioTrack: 2 });
  assert.equal(first.selected, false);
  assert.equal(second.selected, true);
  assert.equal(second.pressed, "true");
  const routed = [];
  assert.equal(VideoStreamViewer.prototype.execute.call({
    setAudioTrack: async (index) => { routed.push(index); },
    hasVideo: true,
  }, { name: CommandName.MEDIA_AUDIO_TRACK, payload: { streamIndex: 2 } }), true);
  assert.deepEqual(routed, [2]);
});

test("an open controls page rebuilds track rows when start or state supplies a new list", () => {
  class FakeElement {
    constructor(tag) {
      this.tagName = tag.toUpperCase();
      this.children = [];
      this.classList = { toggle() {} };
    }
    setAttribute() {}
    addEventListener() {}
    append(...nodes) { this.children.push(...nodes); }
    replaceChildren(...nodes) { this.children = [...nodes]; }
    get firstElementChild() { return this.children[0] ?? null; }
    get lastElementChild() { return this.children.at(-1) ?? null; }
  }
  const previousDocument = globalThis.document;
  globalThis.document = { createElement: (tag) => new FakeElement(tag) };
  try {
    let tracks = [];
    const menu = Object.create(VideoStreamMenu.prototype);
    menu.mediaState = () => ({ audioTracks: tracks, audioTrack: 2, hasVideo: true, volume: 1 });
    menu.setSelectedTab = () => {};
    menu.tabButtons = new Map();
    menu.functionsPanel = new FakeElement("section");
    menu.jumpPanel = new FakeElement("section");
    menu.title = new FakeElement("h2");
    menu.panel = new FakeElement("section");
    menu.actions = new FakeElement("div");
    menu.shortcuts = new FakeElement("dl");
    menu.shortcutTitle = new FakeElement("h3");
    menu.keyboardAvailable = true;
    menu.send = () => {};
    menu.close = () => {};
    menu.showPage("controls");
    assert.equal(menu.audioTrackButtons.size, 0);

    tracks = [
      { stream_index: 1, label: "日本語" },
      { stream_index: 2, label: "English" },
    ];
    menu.setMediaState(menu.mediaState());
    assert.equal(menu.audioTrackButtons.size, 2);
    assert.equal(menu.audioTrackButtons.get(2).firstElementChild.textContent, "English");
    tracks = [{ stream_index: 1, label: "日本語 (更新)" }, tracks[1]];
    menu.setMediaState(menu.mediaState());
    assert.equal(menu.audioTrackButtons.get(1).firstElementChild.textContent, "日本語 (更新)");
  } finally {
    globalThis.document = previousDocument;
  }
});

test("start response immediately updates the open controls page state", async () => {
  let shown;
  const tracks = [{ stream_index: 0, label: "日本語" }, { stream_index: 2, label: "English" }];
  const viewer = {
    setTimelineAnchor: VideoStreamViewer.prototype.setTimelineAnchor,
    adoptSeekResponse: VideoStreamViewer.prototype.adoptSeekResponse,
    destroyed: false, hasVideo: true, quality: "standard", volume: 1,
    address: { path: "C:/movie.m4a" }, abortController: { signal: null },
    clearPoll() {}, clearHealthTelemetry() {}, showNotice() {},
    transitionPlaybackControl() {}, updateAudioProcessing() {}, updateDiagnostics() {},
    seekInput: {}, menuState() { return VideoStreamViewer.prototype.menuState.call(this); },
    video: { paused: true },
    menu: { setSession() {}, setMediaState(state) { shown = state; } },
    apiPostJson: async () => ({ session: 12, generation: 1, playlist: "/stream/12/1",
      audio_tracks: tracks, audio_track: 2, duration_secs: 30, buffer_target_secs: 6 }),
    switchGeneration: async () => false,
  };
  await VideoStreamViewer.prototype.start.call(viewer);
  assert.deepEqual(shown.audioTracks, tracks);
  assert.equal(shown.audioTrack, 2);
});

test("retained viewer binds progress to the new owner only after stream attachment", async () => {
  let finishAttach;
  const viewer = {
    destroyed: false, hasVideo: true, quality: "standard", volume: 1,
    address: { path: "C:/movie.mp4", subresource: { kind: "file" } },
    abortController: { signal: null }, progressRemoteSessionId: "old-owner",
    session: 11, duration: 100, video: { paused: false, ended: false },
    currentPosition: () => 24,
    snapshotProgress: VideoStreamViewer.prototype.snapshotProgress,
    setTimelineAnchor: VideoStreamViewer.prototype.setTimelineAnchor,
    adoptSeekResponse: VideoStreamViewer.prototype.adoptSeekResponse,
    clearPoll() {}, clearHealthTelemetry() {}, showNotice() {},
    transitionPlaybackControl() {}, updateAudioProcessing() {}, updateDiagnostics() {},
    seekInput: {}, menuState() { return {}; },
    menu: { setSession() {}, setMediaState() {} },
    apiPostJson: async () => ({
      session: 12, generation: 1, playlist: "/stream/12/1",
      remote_session_id: "new-owner", duration_secs: 100,
    }),
    switchGeneration: () => new Promise((resolve) => { finishAttach = resolve; }),
    announceAudioProcessingWarning() {}, playIfRequested() {}, schedulePoll() {},
    syncHealthTelemetry() {}, captureVideoHealth() {},
  };
  const starting = VideoStreamViewer.prototype.start.call(viewer);
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.equal(viewer.session, 12);
  assert.equal(viewer.snapshotProgress().remoteSessionId, "old-owner");
  finishAttach(true);
  await starting;
  assert.equal(viewer.snapshotProgress().remoteSessionId, "new-owner");
  viewer.progressRemoteSessionId = "old-owner";
  viewer.switchGeneration = async () => false;
  await VideoStreamViewer.prototype.start.call(viewer);
  assert.equal(viewer.snapshotProgress().remoteSessionId, "old-owner");
});

test("audio track command sends generation and ignores older success and 409 replies", async () => {
  const requests = [];
  const pending = [];
  const viewer = {
    session: 11, generation: 4, destroyed: false, audioTrack: 0,
    audioTracks: [{ stream_index: 0 }, { stream_index: 1 }, { stream_index: 2 }],
    audioTrackOperation: 0, abortController: { signal: null }, playRequested: true,
    currentPosition: () => 25.5, showNotice: () => {},
    apiPostJson: (path, body) => {
      requests.push([path, body]);
      return new Promise((resolve, reject) => pending.push({ resolve, reject }));
    },
    refreshGeneration: async () => { viewer.refreshed = (viewer.refreshed ?? 0) + 1; },
    restartAt: async () => { viewer.restarted = true; },
  };
  const first = VideoStreamViewer.prototype.setAudioTrack.call(viewer, 1);
  const second = VideoStreamViewer.prototype.setAudioTrack.call(viewer, 2);
  assert.deepEqual(requests[1], ["/api/video/control", {
    session: 11, action: "audio_track", stream_index: 2,
    position_secs: 25.5, expected_generation: 4,
  }]);
  pending[0].reject(Object.assign(new Error("stale"), { status: 409 }));
  await first;
  assert.equal(viewer.restarted, undefined);
  pending[1].resolve({});
  await second;
  assert.equal(viewer.refreshed, 1);
  const third = VideoStreamViewer.prototype.setAudioTrack.call(viewer, 1);
  const fourth = VideoStreamViewer.prototype.setAudioTrack.call(viewer, 2);
  pending[2].resolve({});
  await third;
  assert.equal(viewer.refreshed, 1);
  pending[3].resolve({});
  await fourth;
  assert.equal(viewer.refreshed, 2);
});

test("server state owns displayed remote audio track after switching", () => {
  let menuState;
  const viewer = {
    setTimelineAnchor: VideoStreamViewer.prototype.setTimelineAnchor,
    adoptSeekResponse: VideoStreamViewer.prototype.adoptSeekResponse,
    hasVideo: true, generation: 1, duration: 20, bufferTargetSecs: 10,
    volume: 1, video: {}, encoder: "", codecs: "", playRequested: true,
    seekInput: {}, timelineAnchor: { generation: 1 },
    audioTrack: 0, audioTracks: [],
    setHasVideo: () => {}, updateAudioProcessing: () => {},
    transitionPlaybackControl: () => {}, syncHealthTelemetry: () => {},
    updateProgress: () => {}, updateDiagnostics: () => {},
    menuState() { return VideoStreamViewer.prototype.menuState.call(this); },
    menu: { setMediaState(state) { menuState = state; } },
  };
  const tracks = [{ stream_index: 0, label: "1" }, { stream_index: 2, label: "2" }];
  VideoStreamViewer.prototype.applyServerState.call(viewer, {
    session: 11, generation: 2, has_video: true, duration_secs: 20,
    buffer_target_secs: 10, volume: 1, play_intent: true,
    source_origin_secs: 0, audio_tracks: tracks, audio_track: 2,
  });
  assert.equal(viewer.audioTrack, 2);
  assert.deepEqual(menuState.audioTracks, tracks);
  assert.equal(menuState.audioTrack, 2);
});

test("current audio track 409 restarts with selected stream in start body", async () => {
  const requests = [];
  const viewer = {
    session: 11, generation: 4, destroyed: false, audioTrack: 0,
    audioTracks: [{ stream_index: 0 }, { stream_index: 1 }],
    audioTrackOperation: 0, abortController: { signal: null }, playRequested: false,
    currentPosition: () => 36, showNotice: () => {},
    apiPostJson: async (path, body) => {
      requests.push([path, body]);
      throw Object.assign(new Error("mismatch"), { status: 409 });
    },
    restartAt: async (...args) => { viewer.restartArgs = args; },
  };
  await VideoStreamViewer.prototype.setAudioTrack.call(viewer, 1);
  assert.deepEqual(viewer.restartArgs, [36, false, 1]);
  assert.equal(requests[0][1].expected_generation, 4);
});

test("a later track click survives a delayed 409 restart response", async () => {
  const controls = [];
  let releaseStart;
  const startResponse = new Promise((resolve) => { releaseStart = resolve; });
  const viewer = {
    session: 11, generation: 4, destroyed: false,
    audioTracks: [{ stream_index: 0 }, { stream_index: 1 }, { stream_index: 2 }],
    audioTrackOperation: 0, restartRequest: null,
    abortController: { signal: null }, playRequested: true,
    currentPosition: () => 23, showNotice() {}, clearPoll() {}, clearHealthTelemetry() {},
    generationSwitch: { cancel() {} }, stopPlaylistPlayback() {}, finishSeekPreview() {},
    menu: { setSession() {} },
    apiPostJson: async (path, body) => {
      if (path === "/api/video/stop") return {};
      controls.push(body);
      if (controls.length === 1) throw Object.assign(new Error("stale"), { status: 409 });
      return {};
    },
    async start(...args) {
      this.startArgs = args;
      await startResponse;
      this.session = 22;
      this.generation = 1;
    },
    refreshGeneration: async () => { viewer.refreshed = true; },
    restartAt: VideoStreamViewer.prototype.restartAt,
    setAudioTrack: VideoStreamViewer.prototype.setAudioTrack,
  };
  const first = viewer.setAudioTrack(1);
  await Promise.resolve();
  assert.deepEqual(viewer.startArgs, [23, true, 1]);
  assert.equal(viewer.session, null);
  await viewer.setAudioTrack(2);
  assert.equal(controls.length, 1, "the later choice waits for the new session");
  releaseStart();
  await first;
  assert.equal(controls.length, 2);
  assert.equal(controls[1].session, 22);
  assert.equal(controls[1].stream_index, 2);
  assert.equal(controls[1].expected_generation, 1);
  assert.equal(viewer.refreshed, true);
});

test("clicking the server-current track supersedes an earlier pending switch", async () => {
  const pending = [];
  const viewer = {
    session: 11, generation: 4, destroyed: false, audioTrack: 0,
    audioTracks: [{ stream_index: 0 }, { stream_index: 1 }],
    audioTrackOperation: 0, abortController: { signal: null }, playRequested: true,
    currentPosition: () => 12, showNotice: () => {},
    apiPostJson: () => new Promise((resolve, reject) => pending.push({ resolve, reject })),
    refreshGeneration: async () => { viewer.refreshed = true; },
    restartAt: async (...args) => { viewer.restarted = args; },
  };
  const old = VideoStreamViewer.prototype.setAudioTrack.call(viewer, 1);
  const latest = VideoStreamViewer.prototype.setAudioTrack.call(viewer, 0);
  pending[0].resolve({});
  await old;
  assert.equal(viewer.refreshed, undefined);
  pending[1].reject(Object.assign(new Error("generation mismatch"), { status: 409 }));
  await latest;
  assert.deepEqual(viewer.restarted, [12, true, 0]);
});

test("stage 4 video panel exposes functions and jump tabs in that order", () => {
  assert.deepEqual(VIDEO_PANEL_TABS, [
    { id: "functions", label: "機能" },
    { id: "jump", label: "ジャンプ" },
  ]);
});

test("VST3 processing failures remain visible while the video keeps a playable status", () => {
  assert.deepEqual(videoAudioProcessingPresentation({
    vst3_requested: true,
    vst3_active: false,
    vst3_active_slots: 0,
    vst3_warning: "VST3 を適用できないため、配信を継続しています。",
  }), {
    requested: true,
    active: false,
    activeSlots: 0,
    warning: "VST3 を適用できないため、配信を継続しています。",
    detail: "VST3 未適用",
  });
  assert.equal(videoAudioProcessingPresentation({
    vst3_requested: true,
    vst3_active: true,
    vst3_active_slots: 5,
  }).detail, "VST3 5");
});

test("video EOF follows the PC continuous OFF and loop OFF stop rule", () => {
  assert.deepEqual(videoEndDecision({
    behavior: { kind: "stop" },
    positionSecs: 284.5,
    ended: true,
  }), { kind: "stop" });
});

test("video EOF advances or wraps for the two PC continuous modes", () => {
  assert.deepEqual(videoEndDecision({
    behavior: { kind: "next", wrap: false },
    positionSecs: 284.5,
    ended: true,
  }), { kind: "next", wrap: false });
  assert.deepEqual(videoEndDecision({
    behavior: { kind: "next", wrap: true },
    positionSecs: 284.5,
    ended: true,
  }), { kind: "next", wrap: true });
});

test("whole and section loop policies return to the PC-owned interval start", () => {
  assert.deepEqual(videoEndDecision({
    behavior: { kind: "loop", boundary_starts_secs: [0] },
    positionSecs: 284.5,
    ended: true,
  }), { kind: "loop", positionSecs: 0 });
  assert.deepEqual(videoEndDecision({
    behavior: { kind: "loop", boundary_starts_secs: [12, 42.5, 90] },
    previousPositionSecs: 42.49,
    positionSecs: 42.51,
  }), { kind: "loop", positionSecs: 12 });
  assert.deepEqual(videoEndDecision({
    behavior: { kind: "loop", boundary_starts_secs: [12, 42.5, 90] },
    previousPositionSecs: 42.49,
    positionSecs: 42.51,
    playing: false,
  }), { kind: "continue" });
  assert.deepEqual(videoEndDecision({
    behavior: { kind: "loop", boundary_starts_secs: [12, 42.5, 90] },
    previousPositionSecs: 89.99,
    positionSecs: 90,
    ended: true,
  }), { kind: "loop", positionSecs: 42.5 });
});

test("missing previous positions skip boundary ticks and choose the current EOF interval", () => {
  const behavior = { kind: "loop", boundary_starts_secs: [0, 10, 20, 30] };
  for (const previous of [{}, { previousPositionSecs: null }, { previousPositionSecs: undefined }]) {
    assert.deepEqual(videoEndDecision({ behavior, positionSecs: 20.5, ...previous }),
      { kind: "continue" });
    assert.deepEqual(videoEndDecision({ behavior, positionSecs: 40, ended: true, ...previous }),
      { kind: "loop", positionSecs: 30 });
  }
  assert.deepEqual(videoEndDecision({ behavior, positionSecs: 20.5, previousPositionSecs: 0 }),
    { kind: "loop", positionSecs: 0 });
  assert.deepEqual(videoEndDecision({ behavior, positionSecs: 40, ended: true, previousPositionSecs: 0 }),
    { kind: "loop", positionSecs: 0 });
});

// Frame-derived boundaries deliberately lose precision in a microsecond media clock.
const roundedLoopStarts = [0, 301, 601, 901].map((frame) => frame * 1001 / 30000);

function roundedLoopViewer(behavior = { kind: "loop", boundary_starts_secs: roundedLoopStarts }) {
  let mediaTime = 0;
  const seeks = [];
  const actions = [];
  const viewer = {
    session: 12, generation: 7, destroyed: false, duration: 40,
    timelineAnchor: { session: 12, generation: 7, sourcePositionSecs: 0, mediaTimeSecs: 0, pendingPositionSecs: 0 },
    attachedMedia: { session: 12, generation: 7 },
    endBehavior: behavior, endPositionSample: null, endTransitionPending: false,
    playRequested: true, abortController: { signal: null },
    video: {
      paused: false,
      seekable: { length: 1, start: () => 0, end: () => 40 },
      get currentTime() { return mediaTime; },
      set currentTime(value) { mediaTime = Math.floor(value * 1e6) / 1e6; },
    },
    currentPosition: VideoStreamViewer.prototype.currentPosition,
    setTimelineAnchor: VideoStreamViewer.prototype.setTimelineAnchor,
    adoptSeekResponse: VideoStreamViewer.prototype.adoptSeekResponse,
    handlePlaybackBoundary: VideoStreamViewer.prototype.handlePlaybackBoundary,
    seekTo(target, preview) {
      seeks.push(target);
      return VideoStreamViewer.prototype.seekTo.call(this, target, preview);
    },
    finishSeekPreview() {}, finishSeekPreviewForAttachedGeneration() {}, updateProgress() {}, emitProgress() {},
    transitionPlaybackControl() {}, playIfRequested: async () => {},
    showOperationalError(error) { throw error; },
    setPlaying: async (playing) => actions.push({ playing }),
    dispatch: (requested) => actions.push(requested),
  };
  return { viewer, seeks, actions };
}

async function settleLoop(viewer) {
  // Drain the seek/play/finally chain before delivering the post-seek media sample.
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(viewer.endTransitionPending, false);
}

function enableRemoteLoopSeek(viewer) {
  viewer.video.seekable = { length: 0 };
  viewer.beginSeekPreview = () => ({});
  viewer.requestWithWaiting = (operation) => operation();
  viewer.apiPostJson = async () => ({ generation: viewer.generation + 1, playlist: "/stream/seek" });
  viewer.seekPreviewOwner = { bindGeneration() {} };
  viewer.switchGeneration = async () => { viewer.attachedMedia = { session: viewer.session, generation: viewer.generation }; return true; };
}

function rangeAwareSeekViewer({ hls = true, buffered = [[5, 130]] } = {}) {
  const result = roundedLoopViewer({ kind: "loop", boundary_starts_secs: [0, 50, 130, 200] });
  const { viewer } = result;
  const ranges = (values) => ({
    length: values.length,
    start: (index) => values[index][0],
    end: (index) => values[index][1],
  });
  enableRemoteLoopSeek(viewer);
  viewer.duration = 200;
  viewer.hls = hls ? {} : null;
  viewer.video.seekable = ranges([[0, 130]]);
  viewer.video.buffered = ranges(buffered);
  viewer.video.currentTime = 65;
  const requests = [];
  viewer.apiPostJson = async (path, body) => {
    requests.push({ path, body });
    return { generation: viewer.generation + 1, playlist: "/stream/seek" };
  };
  return { ...result, requests, ranges };
}

function deferredSeekViewer(hls = true) {
  const result = rangeAwareSeekViewer({ hls, buffered: [[5, 70]] });
  const { viewer } = result;
  const pending = [], switches = [], errors = [], restarts = [], cancellations = [];
  viewer.seekPreviewOwner = new VideoSeekPreviewOwner();
  viewer.beginSeekPreview = VideoStreamViewer.prototype.beginSeekPreview;
  viewer.beginRelativeSeekPreview = VideoStreamViewer.prototype.beginRelativeSeekPreview;
  viewer.activateSeekPreview = (request) => request;
  viewer.finishSeekPreview = (request) => viewer.seekPreviewOwner.playbackStarted(request);
  viewer.cancelSeekPreview = (request) => {
    cancellations.push(request);
    viewer.seekPreviewOwner.requestFailed(request);
  };
  viewer.apiPostJson = (path, body) => new Promise((resolve, reject) => {
    pending.push({ path, body, resolve, reject });
  });
  viewer.switchGeneration = async (target) => {
    switches.push(target);
    viewer.attachedMedia = { session: viewer.session, generation: viewer.generation };
    return true;
  };
  viewer.showOperationalError = (error) => errors.push(error);
  viewer.restartAt = async (...args) => restarts.push(args);
  const snapshot = () => ({
    generation: viewer.generation, anchor: viewer.timelineAnchor,
    preview: viewer.seekPreviewOwner.current(), switches: [...switches],
    cancellations: [...cancellations],
  });
  const reply = (index, generation) => pending[index].resolve({ generation, playlist: `/stream/${generation}` });
  return { ...result, pending, switches, errors, restarts, cancellations, snapshot, reply };
}

for (const hls of [true, false]) {
  for (const reverse of [false, true]) {
    test(`${hls ? "hls" : "native"} pending seek forces API and ignores ${reverse ? "late" : "early"} old reply`, async () => {
      const { viewer, pending, switches, snapshot, reply } = deferredSeekViewer(hls);
      if (!hls) viewer.video.seekable = { length: 1, start: () => 5, end: () => 70 };
      const first = viewer.seekTo(75);
      const second = viewer.seekTo(65);
      assert.deepEqual(pending.map(({ body }) => body.position_secs), [75, 65]);
      const before = snapshot();
      if (reverse) { reply(1, 9); await second; }
      const beforeOld = snapshot();
      reply(0, 8);
      await first;
      assert.deepEqual(snapshot(), beforeOld);
      if (!reverse) {
        assert.deepEqual(snapshot(), before);
        reply(1, 9);
        await second;
      }
      assert.equal(viewer.generation, 9);
      assert.equal(viewer.timelineAnchor.sourcePositionSecs, 65);
      assert.deepEqual(switches, [{ session: 12, generation: 9, url: "/stream/9" }]);
      viewer.video.currentTime = 10;
      viewer.video.buffered = { length: 1, start: () => 0, end: () => 70 };
      viewer.video.seekable = viewer.video.buffered;
      await viewer.seekTo(80);
      assert.equal(viewer.video.currentTime, 15);
      assert.equal(pending.length, 2);
    });
  }
}

for (const status of [409, 500]) {
  for (const reverse of [false, true]) {
    test(`obsolete seek failure ${status} is silent ${reverse ? "after" : "before"} latest reply`, async () => {
      const { viewer, pending, errors, restarts, snapshot, reply } = deferredSeekViewer();
      const first = viewer.seekTo(75).catch(viewer.showOperationalError);
      const second = viewer.seekTo(100);
      if (reverse) { reply(1, 9); await second; }
      const before = snapshot();
      pending[0].reject(Object.assign(new Error("old seek failed"), { status }));
      await first;
      assert.deepEqual(snapshot(), before);
      assert.deepEqual(errors, []);
      assert.deepEqual(restarts, []);
      if (!reverse) { reply(1, 9); await second; }
      assert.equal(viewer.timelineAnchor.sourcePositionSecs, 100);
    });
  }
}

for (const status of [409, 500]) {
  test(`latest seek failure ${status} retains existing handling`, async () => {
    const { viewer, pending, restarts, errors } = deferredSeekViewer();
    const seeking = viewer.seekTo(75).catch(viewer.showOperationalError);
    const failure = Object.assign(new Error("latest seek failed"), { status });
    pending[0].reject(failure);
    await seeking;
    assert.deepEqual(restarts, status === 409 ? [[75]] : []);
    assert.deepEqual(errors, status === 409 ? [] : [failure]);
    await viewer.seekTo(60);
    assert.equal(viewer.video.currentTime, 60);
    assert.equal(pending.length, 1);
  });
}

for (const lifecycle of ["start", "restartAt"]) {
  test(`${lifecycle} invalidates a pending seek before another video is installed`, async () => {
    const { viewer, reply, snapshot } = deferredSeekViewer();
    const seeking = viewer.seekTo(75);
    const stopped = new Error("stop before unrelated startup I/O");
    viewer.transitionPlaybackControl = () => { throw stopped; };
    viewer.clearPoll = () => { throw stopped; };
    await assert.rejects(VideoStreamViewer.prototype[lifecycle].call(viewer, 100),
      (error) => error === stopped);
    viewer.session = 13;
    viewer.generation = 20;
    viewer.setTimelineAnchor(20, 100);
    viewer.seekPreviewOwner.request(100);
    const before = snapshot();
    reply(0, 8);
    await seeking;
    assert.deepEqual(snapshot(), before);
  });
}

test("relative seek execute preserves the second key press while the API is pending", async () => {
  const { viewer, pending, reply, errors, snapshot } = deferredSeekViewer();
  const execute = (seconds) => VideoStreamViewer.prototype.execute.call(viewer, {
    name: CommandName.MEDIA_SEEK_RELATIVE, payload: { seconds },
  });
  assert.equal(execute(10), true);
  assert.equal(execute(-10), true);
  assert.deepEqual(pending.map(({ body }) => body.position_secs), [75, 65]);
  const before = snapshot();
  reply(0, 8);
  await new Promise((resolve) => setImmediate(resolve));
  assert.deepEqual(snapshot(), before);
  reply(1, 9);
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(viewer.timelineAnchor.sourcePositionSecs, 65);
  assert.deepEqual(errors, []);
});

test("destroyed viewer ignores its pending seek reply", async () => {
  const { viewer, reply, snapshot } = deferredSeekViewer();
  const seeking = viewer.seekTo(75);
  // Exercise destroy's invalidation, then stop before unrelated DOM cleanup.
  const stopped = new Error("stop DOM cleanup");
  viewer.unsubscribeRemoteSessionState = () => { throw stopped; };
  assert.throws(() => VideoStreamViewer.prototype.destroy.call(viewer), (error) => error === stopped);
  const before = snapshot();
  reply(0, 8);
  await seeking;
  assert.deepEqual(snapshot(), before);
});

test("hls seek to discarded history requests the API without changing media time", async () => {
  const { viewer, requests } = rangeAwareSeekViewer();
  await viewer.seekTo(0);
  assert.deepEqual(requests, [{
    path: "/api/video/seek", body: { session: viewer.session, position_secs: 0 },
  }]);
  assert.equal(viewer.video.currentTime, 65);
});

test("hls backward seek inside buffered history stays local", async () => {
  const { viewer, requests } = rangeAwareSeekViewer();
  await viewer.seekTo(50);
  assert.equal(viewer.video.currentTime, 50);
  assert.deepEqual(requests, []);
});

test("hls forward seek into unbuffered seekable media requests the API", async () => {
  const { viewer, requests } = rangeAwareSeekViewer({ buffered: [[5, 70]] });
  await viewer.seekTo(100);
  assert.equal(viewer.video.currentTime, 65);
  assert.deepEqual(requests, [{
    path: "/api/video/seek", body: { session: viewer.session, position_secs: 100 },
  }]);
});

for (const { name, buffered, current, target, local } of [
  { name: "forward within current range", buffered: [[5, 130]], current: 65, target: 100, local: true },
  { name: "empty buffer", buffered: [], current: 65, target: 100, local: false },
  { name: "current position before buffer", buffered: [[5, 130]], current: 4.95, target: 50, local: false },
  { name: "current position after buffer", buffered: [[5, 60]], current: 65, target: 50, local: false },
  { name: "later island", buffered: [[5, 70], [90, 130]], current: 65, target: 100, local: false },
  { name: "earlier island", buffered: [[5, 70], [90, 130]], current: 100, target: 50, local: false },
  { name: "forward hole", buffered: [[5, 70], [90, 130]], current: 65, target: 80, local: false },
  { name: "backward hole", buffered: [[5, 70], [90, 130]], current: 100, target: 80, local: false },
  { name: "current position in hole", buffered: [[5, 70], [90, 130]], current: 80, target: 100, local: false },
  { name: "within second island", buffered: [[5, 70], [90, 130]], current: 100, target: 120, local: true },
  { name: "small origin offset", buffered: [[0.033, 130]], current: 65, target: 0, local: true },
  { name: "origin tolerance limit", buffered: [[0.1, 130]], current: 65, target: 0, local: true },
  { name: "beyond origin tolerance", buffered: [[0.100001, 130]], current: 65, target: 0, local: false },
  { name: "large origin offset", buffered: [[0.2, 130]], current: 65, target: 0, local: false },
  { name: "current position at origin", buffered: [[0.033, 130]], current: 0, target: 50, local: true },
  { name: "current origin beyond tolerance", buffered: [[0.2, 130]], current: 0, target: 50, local: false },
  { name: "no tolerance on discarded start", buffered: [[5, 130]], current: 65, target: 4.95, local: false },
  { name: "no tolerance on later island", buffered: [[0, 0.01], [0.08, 130]], current: 65, target: 0.05, local: false },
  { name: "current range end is inclusive", buffered: [[5, 70]], current: 70, target: 5, local: true },
  { name: "current range start is inclusive", buffered: [[5, 70]], current: 5, target: 70, local: true },
]) {
  test(`hls range ownership: ${name}`, async () => {
    const { viewer, requests } = rangeAwareSeekViewer({ buffered });
    viewer.video.currentTime = current;
    await viewer.seekTo(target);
    assert.equal(viewer.video.currentTime, local ? target : current);
    assert.deepEqual(requests, local ? [] : [{
      path: "/api/video/seek", body: { session: viewer.session, position_secs: target },
    }]);
  });
}

test("hls short chapter loop with origin offset stays local over two laps", async () => {
  const { viewer, requests, seeks } = rangeAwareSeekViewer({ buffered: [[0.033, 20]] });
  viewer.setTimelineAnchor(viewer.generation, 50);
  viewer.attachedMedia = { session: viewer.session, generation: viewer.generation }; // Playlist already attached in this fixture.
  viewer.endBehavior = { kind: "loop", boundary_starts_secs: [0, 50, 70, 200] };
  for (let lap = 1; lap <= 2; lap += 1) {
    viewer.video.currentTime = 19;
    viewer.handlePlaybackBoundary(false);
    viewer.video.currentTime = 20;
    viewer.handlePlaybackBoundary(false);
    await settleLoop(viewer);
    assert.deepEqual(seeks, Array(lap).fill(50));
    assert.deepEqual(requests, []);
    assert.equal(viewer.video.currentTime, 0);
    viewer.handlePlaybackBoundary(false);
    assert.equal(viewer.endPositionSample.positionSecs, 50);
  }
});

for (const { name, duration, buffered, local } of [
  { name: "long", duration: 130, buffered: [[70, 130]], local: false },
  { name: "short", duration: 20, buffered: [[0.033, 20]], local: true },
]) {
  test(`hls ${name} whole-video EOF loop ${local ? "stays local" : "requests the API"}`, async () => {
    const { viewer, requests, seeks } = rangeAwareSeekViewer({ buffered });
    viewer.duration = duration;
    viewer.endBehavior = { kind: "loop", boundary_starts_secs: [0] };
    viewer.video.currentTime = duration - 1;
    viewer.handlePlaybackBoundary(false);
    viewer.video.currentTime = duration;
    viewer.handlePlaybackBoundary(true);
    await settleLoop(viewer);
    assert.deepEqual(seeks, [0]);
    assert.equal(viewer.video.currentTime, local ? 0 : duration);
    assert.deepEqual(requests, local ? [] : [{
      path: "/api/video/seek", body: { session: viewer.session, position_secs: 0 },
    }]);
  });
}

test("native HLS seeks use seekable regardless of buffered history", async () => {
  const { viewer, requests } = rangeAwareSeekViewer({ hls: false });
  await viewer.seekTo(0);
  assert.equal(viewer.video.currentTime, 0);
  assert.deepEqual(requests, []);
  await viewer.seekTo(150);
  assert.equal(viewer.video.currentTime, 0);
  assert.deepEqual(requests, [{
    path: "/api/video/seek", body: { session: viewer.session, position_secs: 150 },
  }]);
});

test("hls long chapter loop uses the API for discarded starts over two laps", async () => {
  const { viewer, requests, seeks, ranges } = rangeAwareSeekViewer({ buffered: [[70, 130]] });
  viewer.switchGeneration = async () => {
    viewer.video.currentTime = 0;
    viewer.video.seekable = ranges([[0, 130]]);
    viewer.video.buffered = ranges([[0, 10]]);
    viewer.attachedMedia = { session: viewer.session, generation: viewer.generation };
    return true;
  };
  for (let lap = 1; lap <= 2; lap += 1) {
    const origin = viewer.timelineAnchor.sourcePositionSecs;
    viewer.video.currentTime = 129 - origin;
    viewer.handlePlaybackBoundary(false);
    viewer.video.buffered = ranges([[70 - origin, 130 - origin]]);
    viewer.video.currentTime = 130 - origin;
    viewer.handlePlaybackBoundary(false);
    await settleLoop(viewer);
    assert.deepEqual(requests, Array.from({ length: lap }, () => ({
      path: "/api/video/seek", body: { session: viewer.session, position_secs: 50 },
    })));
    assert.deepEqual(seeks, Array(lap).fill(50));
    assert.equal(viewer.timelineAnchor.sourcePositionSecs, 50);
    viewer.video.currentTime = 0.01;
    viewer.handlePlaybackBoundary(false);
    assert.equal(viewer.endPositionSample.positionSecs, 50.01);
    assert.equal(requests.length, lap);
  }
});

for (const originKind of ["seek", "response"]) {
  for (const start of [0, 10, 20]) {
    test(`start ${originKind} origin before ${start + 10} loops on its first crossing`, async () => {
      const behavior = { kind: "loop", boundary_starts_secs: [0, 10, 20, 30] };
      const { viewer, seeks } = roundedLoopViewer(behavior);
      const target = start + 9.99;
      const requests = [];
      Object.assign(viewer, {
        address: { path: "C:/movie.mp4" }, seekInput: {},
        clearPoll() {}, clearHealthTelemetry() {}, showNotice() {},
        updateAudioProcessing() {}, updateDiagnostics() {}, menuState: () => ({}),
        menu: { setSession() {}, setMediaState() {} },
        requestWithWaiting: (operation) => operation(),
        beginSeekPreview: () => ({}), seekPreviewOwner: { bindGeneration() {} },
        apiPostJson: async (path) => {
          requests.push(path);
          return path === "/api/video/seek"
            ? { generation: 8, playlist: "/stream/13/8" }
            : { session: 13, generation: 7, duration_secs: 40, end_behavior: behavior,
              source_origin_secs: originKind === "seek" ? 0 : target, playlist: "/stream/13/7" };
        },
        switchGeneration: async () => { viewer.attachedMedia = { session: viewer.session, generation: viewer.generation }; return true; },
        announceAudioProcessingWarning() {}, schedulePoll() {},
        syncHealthTelemetry() {}, captureVideoHealth() {},
      });
      await VideoStreamViewer.prototype.start.call(viewer, target);
      assert.equal(requests.includes("/api/video/seek"), originKind === "seek");
      viewer.video.currentTime = 0.02;
      viewer.handlePlaybackBoundary(false);
      await settleLoop(viewer);
      assert.deepEqual(seeks, [start]);
    });
  }
}

function applyLoopServerState(viewer, generation, origin) {
  enableRemoteLoopSeek(viewer);
  Object.assign(viewer, {
    seekInput: {}, updateAudioProcessing() {}, syncHealthTelemetry() {},
    updateDiagnostics() {}, menuState: () => ({}), menu: { setMediaState() {} },
  });
  VideoStreamViewer.prototype.applyServerState.call(viewer, {
    generation, source_origin_secs: origin, duration_secs: 40, play_intent: true,
  });
  viewer.attachedMedia = { session: viewer.session, generation: viewer.generation }; // Model attachment after the state update.
}

for (const start of [0, 10, 20]) {
  for (const crosses of [false, true]) {
    test(`server generation origin in section ${start} ${crosses ? "loops at" : "stays before"} its first crossing`, async () => {
      const { viewer, seeks } = roundedLoopViewer({ kind: "loop", boundary_starts_secs: [0, 10, 20, 30] });
      applyLoopServerState(viewer, 8, start + (crosses ? 9.99 : 5));
      viewer.video.currentTime = 0.02;
      viewer.handlePlaybackBoundary(false);
      await settleLoop(viewer);
      assert.deepEqual(seeks, crosses ? [start] : []);
    });
  }
}

test("same-generation server state preserves the previous position and anchor", () => {
  const { viewer } = roundedLoopViewer();
  applyLoopServerState(viewer, 8, 5);
  viewer.video.currentTime = 1;
  viewer.handlePlaybackBoundary(false);
  const previous = viewer.endPositionSample;
  const anchor = viewer.timelineAnchor;
  applyLoopServerState(viewer, 8, 9.99);
  assert.equal(viewer.endPositionSample, previous);
  assert.equal(viewer.timelineAnchor, anchor);
});

test("old playback sample during a pending remote seek cannot use the old origin as baseline", async () => {
  const { viewer, seeks } = roundedLoopViewer({ kind: "loop", boundary_starts_secs: [0, 10, 20, 30] });
  viewer.video.currentTime = 9.98;
  viewer.handlePlaybackBoundary(false);
  enableRemoteLoopSeek(viewer);
  let reply;
  viewer.apiPostJson = () => new Promise((resolve) => { reply = resolve; });
  const seeking = viewer.seekTo(29.99);
  assert.equal(viewer.endPositionSample, null);
  viewer.video.currentTime = 10.01;
  viewer.handlePlaybackBoundary(false);
  assert.deepEqual(seeks, [29.99]);
  reply({ generation: 8, playlist: "/stream/12/8" });
  await seeking;
  assert.deepEqual(viewer.endPositionSample, { generation: 8, positionSecs: 29.99 });
});

test("remote loop returns retain the new origin baseline over two laps", async () => {
  const { viewer, seeks } = roundedLoopViewer({ kind: "loop", boundary_starts_secs: [0, 10, 20, 30] });
  viewer.endPositionSample = { generation: viewer.generation, positionSecs: 19 };
  enableRemoteLoopSeek(viewer);
  for (let lap = 1; lap <= 2; lap += 1) {
    viewer.video.currentTime = lap === 1 ? 20.01 : 10.01;
    viewer.handlePlaybackBoundary(false);
    await settleLoop(viewer);
    assert.deepEqual(viewer.endPositionSample, { generation: viewer.generation, positionSecs: 10 });
    assert.equal(viewer.seekTargetSample, null);
    viewer.video.currentTime = 0.01;
    viewer.handlePlaybackBoundary(false);
    assert.deepEqual(seeks, Array(lap).fill(10));
  }
});

for (const route of ["local", "remote"]) {
  for (const start of [0, 10, 20]) {
    test(`${route} seek just before ${start + 10} loops from its first boundary-crossing sample`, async () => {
      const { viewer, seeks } = roundedLoopViewer({ kind: "loop", boundary_starts_secs: [0, 10, 20, 30] });
      if (route === "remote") enableRemoteLoopSeek(viewer);
      const target = start + 9.99;
      await viewer.seekTo(target);
      viewer.video.currentTime = route === "remote" ? 0.02 : start + 10.01;
      viewer.handlePlaybackBoundary(false);
      await settleLoop(viewer);
      assert.deepEqual(seeks, [target, start]);
    });
  }
  for (const start of [0, 10, 20, 30]) {
    test(`${route} seek near section ${start} end uses the target interval at first EOF`, async () => {
      const { viewer, seeks } = roundedLoopViewer({ kind: "loop", boundary_starts_secs: [0, 10, 20, 30] });
      if (route === "remote") enableRemoteLoopSeek(viewer);
      const target = start + 9.99;
      await viewer.seekTo(target);
      const position = Math.min(40, start + 10.01);
      viewer.video.currentTime = route === "remote" ? position - target : position;
      viewer.handlePlaybackBoundary(true);
      await settleLoop(viewer);
      assert.deepEqual(seeks, [target, start]);
    });
  }
}

test("HLS waiting clears an unreached seek target before forcing the same generation", async () => {
  const { viewer, seeks } = roundedLoopViewer({ kind: "loop", boundary_starts_secs: [0, 10, 20, 30] });
  await viewer.seekTo(20.1234567);
  viewer.handlePlaybackBoundary(false);
  assert.ok(viewer.seekTargetSample);
  viewer.video.buffered = viewer.video.seekable;
  const target = { session: viewer.session, generation: viewer.generation, url: "/stream/current" };
  const switches = [];
  Object.assign(viewer, {
    hls: {}, hlsErrorTelemetryAt: new Map(),
    playbackLayerDiagnostics: () => ({}), recordPlaybackIssue() {}, showNotice() {},
    generationSwitch: { currentTarget: () => target },
    switchGeneration: async (next, options) => {
      switches.push({ next, options, seekTarget: viewer.seekTargetSample });
      viewer.video.currentTime = 0;
    },
  });
  VideoStreamViewer.prototype.onHlsError.call(viewer, viewer.hls, {
    type: "networkError", details: "fragLoadError", fatal: false, response: { code: 503 },
  });
  assert.equal(switches.length, 1);
  assert.equal(switches[0].next, target);
  assert.equal(switches[0].options.force, true);
  assert.equal(switches[0].seekTarget, null);
  assert.equal(viewer.seekTargetSample, null);
  viewer.handlePlaybackBoundary(false);
  assert.equal(viewer.endPositionSample.positionSecs, 0);
  viewer.video.currentTime = 10.01;
  viewer.handlePlaybackBoundary(false);
  await settleLoop(viewer);
  assert.deepEqual(seeks, [20.1234567, 0]);
});

test("local section seek survives a rounded initial sample and loops the selected section", async () => {
  const { viewer, seeks } = roundedLoopViewer();
  const [, , start, end] = roundedLoopStarts;
  await viewer.seekTo(start);
  assert.ok(viewer.currentPosition() < start);
  viewer.handlePlaybackBoundary(false);
  viewer.video.currentTime = start + 0.01;
  viewer.handlePlaybackBoundary(false);
  assert.deepEqual(seeks, [start], "must not loop the preceding section");
  viewer.video.currentTime = end;
  viewer.handlePlaybackBoundary(false);
  await settleLoop(viewer);
  assert.deepEqual(seeks, [start, start]);
});

test("loop return survives rounded samples after pending clears for two laps", async () => {
  const { viewer, seeks } = roundedLoopViewer();
  const [, , start, end] = roundedLoopStarts;
  viewer.video.currentTime = start + 1;
  viewer.endPositionSample = { generation: viewer.generation, positionSecs: viewer.currentPosition() };
  for (let lap = 1; lap <= 2; lap += 1) {
    viewer.video.currentTime = end;
    viewer.handlePlaybackBoundary(false);
    await settleLoop(viewer);
    assert.ok(viewer.currentPosition() < start);
    viewer.handlePlaybackBoundary(false);
    viewer.video.currentTime = start + 0.01;
    viewer.handlePlaybackBoundary(false);
    assert.deepEqual(seeks, Array(lap).fill(start));
  }
});

test("a backward seek replaces an unreached local target and loops its new section", async () => {
  const { viewer, seeks } = roundedLoopViewer();
  const [, earlier, later] = roundedLoopStarts;
  await viewer.seekTo(later);
  viewer.handlePlaybackBoundary(false);
  await viewer.seekTo(earlier);
  viewer.handlePlaybackBoundary(false);
  viewer.video.currentTime = earlier + 0.01;
  viewer.handlePlaybackBoundary(false);
  assert.deepEqual(seeks, [later, earlier]);
  viewer.video.currentTime = later;
  viewer.handlePlaybackBoundary(false);
  await settleLoop(viewer);
  assert.deepEqual(seeks, [later, earlier, earlier]);
});

test("remote seek discards the local target even if the generation number is reused", async () => {
  const { viewer, seeks } = roundedLoopViewer();
  await viewer.seekTo(roundedLoopStarts[2]);
  const oldGeneration = viewer.generation;
  viewer.video.seekable = { length: 0 };
  viewer.beginSeekPreview = () => ({});
  viewer.requestWithWaiting = (operation) => operation();
  viewer.apiPostJson = async () => ({ generation: 8, playlist: "/stream/12/8" });
  viewer.seekPreviewOwner = { bindGeneration() {} };
  viewer.switchGeneration = async () => { viewer.attachedMedia = { session: viewer.session, generation: viewer.generation }; return true; };
  await viewer.seekTo(0);
  viewer.generation = oldGeneration;
  viewer.video.seekable = { length: 1, start: () => 0, end: () => 40 };
  viewer.video.currentTime = 1;
  viewer.handlePlaybackBoundary(false);
  viewer.video.currentTime = roundedLoopStarts[1];
  viewer.handlePlaybackBoundary(false);
  await settleLoop(viewer);
  assert.deepEqual(seeks, [roundedLoopStarts[2], 0, 0]);
});

test("start discards the local target when a new session reuses its generation", async () => {
  const { viewer, seeks } = roundedLoopViewer();
  await viewer.seekTo(roundedLoopStarts[2]);
  Object.assign(viewer, {
    address: { path: "C:/movie.mp4" }, seekInput: {},
    clearPoll() {}, clearHealthTelemetry() {}, showNotice() {},
    updateAudioProcessing() {}, updateDiagnostics() {}, menuState: () => ({}),
    menu: { setSession() {}, setMediaState() {} },
    apiPostJson: async () => ({ session: 13, generation: 7, duration_secs: 40,
      end_behavior: viewer.endBehavior, playlist: "/stream/13/7" }),
    switchGeneration: async () => { viewer.attachedMedia = { session: viewer.session, generation: viewer.generation }; return true; },
    announceAudioProcessingWarning() {}, schedulePoll() {},
    syncHealthTelemetry() {}, captureVideoHealth() {},
  });
  await VideoStreamViewer.prototype.start.call(viewer);
  viewer.video.currentTime = 1;
  viewer.handlePlaybackBoundary(false);
  viewer.video.currentTime = roundedLoopStarts[1];
  viewer.handlePlaybackBoundary(false);
  await settleLoop(viewer);
  assert.deepEqual(seeks, [roundedLoopStarts[2], 0]);
});

test("a different generation ignores an unreached local target", async () => {
  const { viewer } = roundedLoopViewer();
  await viewer.seekTo(roundedLoopStarts[2]);
  viewer.generation += 1;
  viewer.video.currentTime = 1;
  viewer.handlePlaybackBoundary(false);
  assert.equal(viewer.endPositionSample.positionSecs, 1);
});

test("remote seek into the third section takes a baseline before looping its end", async () => {
  const { viewer, seeks } = roundedLoopViewer();
  const [, , start, end] = roundedLoopStarts;
  viewer.video.seekable = { length: 0 };
  viewer.beginSeekPreview = () => ({});
  viewer.requestWithWaiting = (operation) => operation();
  viewer.apiPostJson = async () => ({ generation: 8, playlist: "/stream/12/8" });
  viewer.seekPreviewOwner = { bindGeneration() {} };
  viewer.switchGeneration = async () => { viewer.attachedMedia = { session: viewer.session, generation: viewer.generation }; return true; };
  await viewer.seekTo(start);
  viewer.video.currentTime = 0;
  viewer.handlePlaybackBoundary(false);
  assert.deepEqual(seeks, [start]);
  viewer.video.currentTime = 0.01;
  viewer.handlePlaybackBoundary(false);
  assert.deepEqual(seeks, [start]);
  // The new generation's media zero represents the requested source position.
  viewer.video.seekable = { length: 1, start: () => 0, end: () => 40 };
  viewer.video.currentTime = end - start;
  viewer.handlePlaybackBoundary(false);
  await settleLoop(viewer);
  assert.deepEqual(seeks, [start, start]);
});

test("start in the third section takes the first sample without jumping back", async () => {
  const { viewer, seeks } = roundedLoopViewer();
  const start = roundedLoopStarts[2];
  Object.assign(viewer, {
    address: { path: "C:/movie.mp4" }, seekInput: {},
    clearPoll() {}, clearHealthTelemetry() {}, showNotice() {},
    updateAudioProcessing() {}, updateDiagnostics() {}, menuState: () => ({}),
    menu: { setSession() {}, setMediaState() {} },
    apiPostJson: async () => ({ session: 13, generation: 7, duration_secs: 40,
      source_origin_secs: start, end_behavior: viewer.endBehavior, playlist: "/stream/13/7" }),
    switchGeneration: async () => { viewer.attachedMedia = { session: viewer.session, generation: viewer.generation }; return true; },
    announceAudioProcessingWarning() {}, schedulePoll() {},
    syncHealthTelemetry() {}, captureVideoHealth() {},
  });
  await VideoStreamViewer.prototype.start.call(viewer, start);
  viewer.handlePlaybackBoundary(false);
  assert.deepEqual(seeks, []);
  viewer.video.currentTime = 0.01;
  viewer.handlePlaybackBoundary(false);
  assert.deepEqual(seeks, []);
});

test("generation-only change takes a new baseline and continues the current section", async () => {
  const { viewer, seeks } = roundedLoopViewer();
  const [, , start, end] = roundedLoopStarts;
  viewer.video.currentTime = 1;
  viewer.handlePlaybackBoundary(false);
  viewer.generation += 1;
  viewer.video.currentTime = start + 0.5;
  viewer.handlePlaybackBoundary(false);
  assert.deepEqual(seeks, []);
  viewer.video.currentTime = start + 1;
  viewer.handlePlaybackBoundary(false);
  assert.deepEqual(seeks, []);
  viewer.video.currentTime = end;
  viewer.handlePlaybackBoundary(false);
  await settleLoop(viewer);
  assert.deepEqual(seeks, [start]);
});

test("reaching the target releases it before an external backward media seek", async () => {
  const { viewer, seeks } = roundedLoopViewer();
  const [, earlier, later] = roundedLoopStarts;
  await viewer.seekTo(later);
  viewer.handlePlaybackBoundary(false);
  viewer.video.currentTime = later + 0.01;
  viewer.handlePlaybackBoundary(false);
  viewer.video.currentTime = earlier + 1;
  viewer.handlePlaybackBoundary(false);
  viewer.video.currentTime = later;
  viewer.handlePlaybackBoundary(false);
  await settleLoop(viewer);
  assert.deepEqual(seeks, [later, earlier]);
});

test("rounded local targets preserve whole loop, next, stop, EOF and paused rules", async () => {
  for (const behavior of [
    { kind: "loop", boundary_starts_secs: [0] },
    { kind: "next", wrap: false }, { kind: "next", wrap: true }, { kind: "stop" },
  ]) {
    const { viewer, seeks, actions } = roundedLoopViewer(behavior);
    await viewer.seekTo(roundedLoopStarts[2]);
    viewer.handlePlaybackBoundary(false);
    viewer.video.currentTime = roundedLoopStarts[2] + 1;
    viewer.handlePlaybackBoundary(false);
    assert.equal(seeks.length, 1);
    assert.deepEqual(actions, []);
    viewer.video.currentTime = viewer.duration;
    viewer.handlePlaybackBoundary(true);
    if (behavior.kind === "loop") {
      await settleLoop(viewer);
      assert.equal(seeks.at(-1), 0);
    } else if (behavior.kind === "next") {
      assert.deepEqual(actions, [{ name: CommandName.NEXT_PAGE, payload: { wrap: behavior.wrap } }]);
    } else {
      assert.deepEqual(actions, [{ playing: false }]);
    }
  }
  const { viewer, seeks } = roundedLoopViewer();
  await viewer.seekTo(roundedLoopStarts[2]);
  viewer.video.paused = true;
  viewer.playRequested = false;
  viewer.handlePlaybackBoundary(false);
  viewer.video.currentTime = roundedLoopStarts[3] + 0.01;
  assert.equal(seeks.length, 1);
  viewer.handlePlaybackBoundary(true);
  await settleLoop(viewer);
  assert.equal(seeks.at(-1), roundedLoopStarts[2], "EOF keeps the previous interval rule");
});

test("hls.js starts at the requested generation origin and uses every buffer limit", () => {
  assert.deepEqual(hlsBufferConfig(60), {
    backBufferLength: 60,
    maxBufferLength: 60,
    maxMaxBufferLength: 60,
    startPosition: 0,
    startOnSegmentBoundary: true,
  });
});

test("hls error telemetry keeps typed playback facts and drops URLs and exception text", () => {
  const ranges = {
    length: 1,
    start: () => 10,
    end: () => 42.5,
  };
  const details = hlsErrorTelemetryDetails({
    type: "mediaError",
    details: "bufferAppendError",
    fatal: true,
    error: {
      name: "QuotaExceededError",
      message: "secret https://example.test/stream/session-id/media.m3u8?t=token",
    },
    frag: {
      sn: 91,
      type: "main",
      url: "https://example.test/private/movie.m4s",
    },
  }, {
    currentTime: 40,
    readyState: 2,
    networkState: 2,
    error: { code: 3 },
    buffered: ranges,
    seekable: ranges,
  });

  assert.deepEqual(details, {
    hls_error_type: "mediaError",
    hls_error_details: "bufferAppendError",
    fatal: true,
    http_status: null,
    error_name: "QuotaExceededError",
    fragment_type: "main",
    fragment_sequence: 91,
    ready_state: 2,
    network_state: 2,
    media_error_code: 3,
    current_time_secs: 40,
    buffered_range_count: 1,
    buffered_ahead_secs: 2.5,
    seekable_range_count: 1,
  });
  assert.doesNotMatch(JSON.stringify(details), /example|private|secret|session-id|token/);
});

test("playback issue reports omit the remote session credential", () => {
  const reports = [];
  const viewer = {
    session: "remote-session-secret",
    generation: 6,
    reportPlaybackIssue: (report) => reports.push(report),
  };

  VideoStreamViewer.prototype.recordPlaybackIssue.call(
    viewer,
    "video_stream_hls_fatal",
    "hls_error_event",
    { hls_error_details: "bufferAppendError" }
  );

  assert.deepEqual(reports, [{
    category: "video_stream_hls_fatal",
    internalReason: "hls_error_event",
    generation: 6,
    hls_error_details: "bufferAppendError",
  }]);
  assert.doesNotMatch(JSON.stringify(reports), /remote-session-secret/);
});

test("video health samples distinguish buffer starvation from a stopped playback layer", () => {
  const ranges = {
    length: 2,
    start: (index) => index === 0 ? 10 : 80,
    end: (index) => index === 0 ? 54.25 : 90,
  };
  const sample = videoHealthSample({
    trigger: "periodic",
    video: {
      currentTime: 50,
      readyState: 2,
      networkState: 2,
      errorCode: 0,
      paused: false,
      ended: false,
      buffered: ranges,
      playbackQuality: { droppedVideoFrames: 7, totalVideoFrames: 1200 },
    },
    sourcePositionSecs: 350,
    playRequested: true,
    playbackMode: "hls_js",
    generation: 6,
    hls: {
      bandwidthEstimate: 5_432_100,
      loadingEnabled: false,
      bufferingEnabled: false,
    },
    fragment: { load_ms: 82.34, sequence: 117 },
    connection: { effectiveType: "4g", rtt: 51, downlink: 8.25 },
    waiting: true,
    playbackAttempts: {
      attempts: 2,
      successes: 1,
      rejections: 1,
      pending: 0,
      lastRejectionName: "NotAllowedError",
    },
  });

  assert.deepEqual(sample, {
    type: "video_health",
    trigger: "periodic",
    current_time_secs: 50,
    source_position_secs: 350,
    buffer_ahead_secs: 4.25,
    buffered_range_count: 2,
    ready_state: 2,
    network_state: 2,
    media_error_code: 0,
    paused: false,
    ended: false,
    play_requested: true,
    waiting: true,
    playback_mode: "hls_js",
    generation: 6,
    dropped_video_frames: 7,
    total_video_frames: 1200,
    hls_bandwidth_bps: 5_432_100,
    hls_loading_enabled: false,
    hls_buffering_enabled: false,
    last_fragment_load_ms: 82.3,
    last_fragment_sequence: 117,
    connection_effective_type: "4g",
    connection_rtt_ms: 51,
    connection_downlink_mbps: 8.25,
    play_attempt_count: 2,
    play_success_count: 1,
    play_rejection_count: 1,
    play_pending_count: 0,
    last_play_rejection_name: "NotAllowedError",
  });
});

test("video health normal tier has no path while debug context adds a bounded remote address", () => {
  const base = {
    video: { buffered: { length: 0 } },
    detailedContext: {
      enabled: true,
      address: {
        path: "C:/private/movie.mp4",
        subresource: { kind: "file" },
      },
      serverMessage: "server detail",
      diagnosticMessage: "decoder detail",
    },
  };
  const detailed = videoHealthSample(base);
  assert.equal(detailed.remote_address.path, undefined);
  assert.equal(detailed.remote_address.subresource.kind, "file");
  assert.equal(detailed.server_message, "server detail");
  assert.equal(detailed.diagnostic_message, "decoder detail");
  const normal = videoHealthSample({
    ...base,
    detailedContext: { ...base.detailedContext, enabled: false },
  });
  assert.equal(normal.remote_address, undefined);
  assert.equal(normal.server_message, undefined);
  assert.doesNotMatch(JSON.stringify(normal), /private|server detail|decoder detail/);
});

test("video health periodic eligibility follows play intent, not media time progress", () => {
  assert.equal(videoHealthSamplingDecision({
    session: 6,
    playRequested: true,
  }), true);
  assert.equal(videoHealthSamplingDecision({
    session: 6,
    playRequested: true,
    blocked: true,
  }), false);
  assert.equal(videoHealthSamplingDecision({
    session: 6,
    playRequested: false,
  }), false);
  assert.equal(videoHealthSamplingDecision({
    session: null,
    playRequested: true,
  }), false);
});

test("video health timer emits every ten seconds even when playback time is unchanged", () => {
  const scheduled = [];
  const originalSetTimeout = globalThis.setTimeout;
  const originalClearTimeout = globalThis.clearTimeout;
  globalThis.setTimeout = (callback, delay) => {
    scheduled.push({ callback, delay });
    return scheduled.length;
  };
  globalThis.clearTimeout = () => {};
  try {
    const captures = [];
    const viewer = {
      destroyed: false,
      session: 6,
      playRequested: true,
      remoteSessionState: { blocksInteraction: false },
      healthTelemetryTimer: 0,
      clearHealthTelemetry: () => { viewer.healthTelemetryTimer = 0; },
      captureVideoHealth: (...args) => captures.push(args),
    };
    viewer.syncHealthTelemetry = () =>
      VideoStreamViewer.prototype.syncHealthTelemetry.call(viewer);

    viewer.syncHealthTelemetry();
    assert.equal(scheduled[0].delay, 10_000);
    scheduled[0].callback();
    assert.deepEqual(captures, [["periodic", { telemetry: true }]]);
    assert.equal(scheduled[1].delay, 10_000, "unchanged playback must schedule the next sample");
  } finally {
    globalThis.setTimeout = originalSetTimeout;
    globalThis.clearTimeout = originalClearTimeout;
  }
});

test("fragment load metrics use hls loading timestamps without copying its URL", () => {
  const metrics = hlsFragmentLoadMetrics({
    frag: { sn: 117, url: "https://example.test/private/117.m4s" },
    stats: { loading: { start: 100.25, end: 184.75 } },
  });
  assert.deepEqual(metrics, { load_ms: 84.5, sequence: 117 });
  assert.doesNotMatch(JSON.stringify(metrics), /example|private/);
});

test("runtime waiting has one bounded terminal instead of an infinite buffering notice", () => {
  assert.deepEqual(videoPlaybackStallDecision({
    active: true,
    playRequested: true,
    progressedMediaSecs: 0.25,
  }), { kind: "resolved" });
  assert.equal(videoPlaybackStallDecision({
    active: true,
    playRequested: true,
    progressedMediaSecs: 0.249,
  }).kind, "waiting");
  assert.deepEqual(videoPlaybackStallDecision({
    active: true,
    playRequested: true,
    elapsedSinceProgressMs: 14999,
    timeoutMs: 15000,
  }), { kind: "waiting", retryDelayMs: 1 });
  assert.deepEqual(videoPlaybackStallDecision({
    active: true,
    playRequested: true,
    elapsedSinceProgressMs: 15000,
    timeoutMs: 15000,
  }), {
    kind: "stalled",
    internalReason: "playback_progress_timeout",
    timeoutMs: 15000,
  });
  assert.equal(videoPlaybackStallDecision({
    active: true,
    playRequested: false,
    elapsedSinceProgressMs: 20000,
  }).kind, "cancel");
  assert.equal(videoPlaybackStallDecision({
    active: true,
    playRequested: true,
    awaitingUserActivation: true,
    elapsedSinceProgressMs: 20000,
  }).kind, "cancel");
  assert.equal(videoPlaybackStallDecision({
    active: true,
    playRequested: true,
    hidden: true,
    elapsedSinceProgressMs: 20000,
  }).kind, "defer");
  assert.equal(videoPlaybackStallDecision({
    active: true,
    playRequested: true,
    switching: true,
    elapsedSinceProgressMs: 20000,
  }).kind, "defer");
});

test("media play rejection names have distinct recovery owners", () => {
  assert.deepEqual(videoPlayRejectionDecision("NotAllowedError"), {
    kind: "user_activation_required",
  });
  assert.deepEqual(videoPlayRejectionDecision("AbortError"), {
    kind: "interrupted",
  });
  assert.deepEqual(videoPlayRejectionDecision("NotSupportedError"), {
    kind: "failed",
  });
});

test("a paused stalled event cannot create a waiting owner without play intent", () => {
  const viewer = {
    destroyed: false,
    playbackStallWatch: null,
    playRequested: false,
    generationSwitch: { isSwitching: () => false },
    video: { currentTime: 0, ended: false, paused: true },
    remoteSessionState: { blocksInteraction: false },
  };

  VideoStreamViewer.prototype.beginWaiting.call(viewer, "stalled");
  assert.equal(viewer.playbackStallWatch, null);
});

test("stable playback progress resolves the waiting owner and its notice", () => {
  const now = performance.now();
  const watch = {
    generation: 8,
    startedAt: now - 1000,
    lastProgressAt: now - 1000,
    lastMediaTimeSecs: 10,
    progressedMediaSecs: 0,
    trigger: "waiting",
    warningTimer: 1,
    terminalTimer: 1,
  };
  const calls = [];
  const viewer = {
    destroyed: false,
    playbackStallWatch: watch,
    generation: 8,
    playRequested: true,
    video: { currentTime: 10.03, paused: false, ended: false },
    remoteSessionState: { blocksInteraction: false },
    generationSwitch: { isSwitching: () => false },
    clearWaiting() {
      calls.push("clear_waiting");
      this.playbackStallWatch = null;
    },
    schedulePlaybackStallCheck: () => calls.push("schedule"),
  };
  viewer.advancePlaybackStallWatch = (owner) =>
    VideoStreamViewer.prototype.advancePlaybackStallWatch.call(viewer, owner);

  VideoStreamViewer.prototype.notePlaybackProgress.call(viewer);
  assert.deepEqual(calls, []);
  viewer.video.currentTime = 10.12;
  VideoStreamViewer.prototype.notePlaybackProgress.call(viewer);
  assert.deepEqual(calls, ["schedule"]);
  viewer.video.currentTime = 10.27;
  VideoStreamViewer.prototype.notePlaybackProgress.call(viewer);

  assert.deepEqual(calls, ["schedule", "clear_waiting"]);
  assert.equal(viewer.playbackStallWatch, null);
});

test("autoplay wait survives playback observations until an explicit play succeeds", () => {
  let state = videoPlaybackControlTransition(
    VideoPlaybackControlState.PLAY_REQUESTED,
    { type: "play_rejected_user_activation" }
  );
  assert.equal(state, VideoPlaybackControlState.USER_ACTIVATION_REQUIRED);

  for (const event of [
    { type: "media_playing" },
    { type: "request_play" },
    { type: "synchronize_intent", playRequested: true },
    { type: "play_succeeded", userInitiated: false },
  ]) {
    state = videoPlaybackControlTransition(state, event);
    assert.equal(state, VideoPlaybackControlState.USER_ACTIVATION_REQUIRED);
  }

  assert.equal(
    videoPlaybackControlTransition(state, {
      type: "play_succeeded",
      userInitiated: true,
    }),
    VideoPlaybackControlState.PLAY_REQUESTED
  );
  assert.equal(
    videoPlaybackControlTransition(state, { type: "request_pause" }),
    VideoPlaybackControlState.STOPPED
  );
});

test("a native playing event cannot dismiss the autoplay activation notice", () => {
  const calls = [];
  const viewer = {
    playbackControlState: VideoPlaybackControlState.USER_ACTIVATION_REQUIRED,
    noticeKind: "autoplay",
    transitionPlaybackControl(event) {
      return VideoStreamViewer.prototype.transitionPlaybackControl.call(this, event);
    },
    checkPlaybackStartupProgress: () => calls.push("check_startup"),
    hideNotice: () => calls.push("hide_notice"),
    clearWaiting: () => calls.push("clear_waiting"),
    finishSeekPreviewForAttachedGeneration: () => calls.push("finish_preview"),
    captureVideoHealth: (trigger) => calls.push(["health", trigger]),
  };
  Object.defineProperty(viewer, "awaitingUserActivation", {
    get() {
      return this.playbackControlState === VideoPlaybackControlState.USER_ACTIVATION_REQUIRED;
    },
  });

  VideoStreamViewer.prototype.handleMediaPlaying.call(viewer);

  assert.equal(
    viewer.playbackControlState,
    VideoPlaybackControlState.USER_ACTIVATION_REQUIRED
  );
  assert.deepEqual(calls, ["check_startup", ["health", "hud"]]);
});

test("an autoplay rejection waits for one explicit tap and leaves stall monitoring", async () => {
  const rejection = new Error("gesture required");
  rejection.name = "NotAllowedError";
  const calls = [];
  let noticeAction;
  let allowPlayback = false;
  const viewer = {
    destroyed: false,
    remoteSessionState: { blocksInteraction: false },
    video: {
      src: "blob:stream",
      paused: true,
      play: () => {
        calls.push("play");
        return allowPlayback ? Promise.resolve() : Promise.reject(rejection);
      },
    },
    hls: null,
    playbackControlState: VideoPlaybackControlState.PLAY_REQUESTED,
    playbackAttempts: {
      attempts: 0,
      successes: 0,
      rejections: 0,
      pending: 0,
      lastRejectionName: "",
    },
    rememberPlaybackError: (error) => calls.push(["remember", error.name]),
    playbackLayerDiagnostics: () => ({ paused: true, ready_state: 4 }),
    recordPlaybackIssue: (...args) => calls.push(["issue", ...args]),
    captureVideoHealth: (...args) => calls.push(["health", ...args]),
    clearWaiting: () => calls.push("clear_waiting"),
    showNotice: (message, kind, actionLabel, action) => {
      calls.push(["notice", message, kind, actionLabel]);
      noticeAction = action;
    },
    hideNotice: () => calls.push("hide_notice"),
    noticeKind: "autoplay",
  };
  Object.defineProperties(viewer, {
    playRequested: {
      get() {
        return this.playbackControlState !== VideoPlaybackControlState.STOPPED;
      },
    },
    awaitingUserActivation: {
      get() {
        return this.playbackControlState === VideoPlaybackControlState.USER_ACTIVATION_REQUIRED;
      },
    },
  });
  viewer.transitionPlaybackControl = (event) =>
    VideoStreamViewer.prototype.transitionPlaybackControl.call(viewer, event);
  viewer.playIfRequested = (options) =>
    VideoStreamViewer.prototype.playIfRequested.call(viewer, options);

  await VideoStreamViewer.prototype.playIfRequested.call(viewer);

  assert.equal(calls.filter((entry) => entry === "play").length, 1);
  assert.deepEqual(viewer.playbackAttempts, {
    attempts: 1,
    successes: 0,
    rejections: 1,
    pending: 0,
    lastRejectionName: "NotAllowedError",
  });
  assert.equal(
    viewer.playbackControlState,
    VideoPlaybackControlState.USER_ACTIVATION_REQUIRED
  );
  assert.deepEqual(calls.slice(-3), [
    ["health", "play_rejected", { telemetry: true }],
    "clear_waiting",
    ["notice", "自動再生が制限されています。", "autoplay", "タップして再生"],
  ]);

  await VideoStreamViewer.prototype.playIfRequested.call(viewer);
  assert.equal(calls.filter((entry) => entry === "play").length, 1);

  allowPlayback = true;
  await noticeAction();
  assert.equal(calls.filter((entry) => entry === "play").length, 2);
  assert.equal(viewer.playbackControlState, VideoPlaybackControlState.PLAY_REQUESTED);
  assert.equal(viewer.playbackAttempts.successes, 1);
  assert.equal(calls.at(-2), "hide_notice");
  assert.deepEqual(calls.at(-1), ["health", "hud"]);
});

test("an interrupted play promise does not masquerade as an autoplay block", async () => {
  const rejection = new Error("source changed");
  rejection.name = "AbortError";
  const calls = [];
  const viewer = {
    destroyed: false,
    remoteSessionState: { blocksInteraction: false },
    video: {
      src: "blob:stream",
      play: () => Promise.reject(rejection),
    },
    hls: null,
    playbackControlState: VideoPlaybackControlState.PLAY_REQUESTED,
    playbackAttempts: {
      attempts: 0,
      successes: 0,
      rejections: 0,
      pending: 0,
      lastRejectionName: "",
    },
    rememberPlaybackError: () => {},
    playbackLayerDiagnostics: () => ({}),
    recordPlaybackIssue: () => {},
    captureVideoHealth: () => {},
    showNotice: () => calls.push("notice"),
    finishPlaybackLayerFailure: () => calls.push("terminal"),
  };
  Object.defineProperties(viewer, {
    playRequested: {
      get() {
        return this.playbackControlState !== VideoPlaybackControlState.STOPPED;
      },
    },
    awaitingUserActivation: {
      get() {
        return this.playbackControlState === VideoPlaybackControlState.USER_ACTIVATION_REQUIRED;
      },
    },
  });
  viewer.transitionPlaybackControl = (event) =>
    VideoStreamViewer.prototype.transitionPlaybackControl.call(viewer, event);

  await VideoStreamViewer.prototype.playIfRequested.call(viewer);

  assert.equal(viewer.playbackControlState, VideoPlaybackControlState.PLAY_REQUESTED);
  assert.deepEqual(calls, []);
});

test("terminal playback failure clears the waiting owner before showing reconnect", () => {
  const calls = [];
  let reconnect;
  const viewer = {
    playRequested: true,
    currentPosition: () => 42.5,
    clearPlaybackStartupWatch: () => calls.push("clear_startup"),
    clearWaiting: () => calls.push("clear_waiting"),
    hls: { stopLoad: () => calls.push("stop_load") },
    video: { pause: () => calls.push("pause") },
    showNotice: (message, kind, actionLabel, action) => {
      calls.push([message, kind, actionLabel]);
      reconnect = action;
    },
    restartAt: (...args) => calls.push(["restart", ...args]),
  };

  VideoStreamViewer.prototype.finishPlaybackLayerFailure.call(
    viewer,
    "動画の再生が停止しました。"
  );
  assert.deepEqual(calls, [
    "clear_startup",
    "clear_waiting",
    "stop_load",
    "pause",
    ["動画の再生が停止しました。", "error", "現在位置から再接続"],
  ]);
  reconnect();
  assert.deepEqual(calls.at(-1), ["restart", 42.5, true]);
});

test("fatal hls errors are recorded before entering the reconnect terminal", () => {
  const calls = [];
  const source = {};
  const viewer = {
    destroyed: false,
    hls: source,
    video: {
      currentTime: 42.5,
      readyState: 2,
      networkState: 2,
      buffered: { length: 0 },
      seekable: { length: 0 },
    },
    hlsErrorTelemetryAt: new Map(),
    playbackLayerDiagnostics: () => ({ hls_loading_enabled: false }),
    rememberPlaybackError: () => {},
    captureVideoHealth: (...args) => calls.push(["health", ...args]),
    recordPlaybackIssue: (...args) => calls.push(["telemetry", ...args]),
    clearPlaybackStartupWatch: () => calls.push(["clear_startup"]),
    finishPlaybackLayerFailure: (message) => calls.push(["terminal", message]),
  };

  VideoStreamViewer.prototype.onHlsError.call(viewer, source, {
    type: "mediaError",
    details: "bufferAppendError",
    fatal: true,
    error: { name: "QuotaExceededError" },
  });

  assert.equal(calls[0][0], "telemetry");
  assert.equal(calls[0][1], "video_stream_hls_fatal");
  assert.equal(calls[0][3].hls_error_details, "bufferAppendError");
  assert.deepEqual(calls.slice(1), [
    ["health", "hls_fatal", { telemetry: true }],
    ["clear_startup"],
    ["terminal", "動画を再生できませんでした。もう一度お試しください。"],
  ]);
});

test("an attached visible playback with no progress reaches the reconnect terminal", () => {
  const now = performance.now();
  const watch = {
    generation: 8,
    startedAt: now - 16000,
    lastProgressAt: now - 15001,
    trigger: "waiting",
    terminalTimer: 1,
  };
  const calls = [];
  const viewer = {
    destroyed: false,
    playbackStallWatch: watch,
    generation: 8,
    playRequested: true,
    video: { ended: false },
    remoteSessionState: { blocksInteraction: false },
    generationSwitch: { isSwitching: () => false },
    playbackLayerDiagnostics: () => ({ hls_loading_enabled: false }),
    recordPlaybackIssue: (...args) => calls.push(["telemetry", ...args]),
    captureVideoHealth: (...args) => calls.push(["health", ...args]),
    finishPlaybackLayerFailure: (message) => calls.push(["terminal", message]),
  };
  viewer.advancePlaybackStallWatch = (owner) =>
    VideoStreamViewer.prototype.advancePlaybackStallWatch.call(viewer, owner);

  VideoStreamViewer.prototype.checkPlaybackStall.call(viewer, watch);

  assert.equal(calls[0][0], "telemetry");
  assert.equal(calls[0][1], "video_stream_playback_stalled");
  assert.equal(calls[0][2], "playback_progress_timeout");
  assert.equal(calls[0][3].hls_loading_enabled, false);
  assert.deepEqual(calls[1], ["health", "stall_terminal", { telemetry: true }]);
  assert.deepEqual(calls[2], [
    "terminal",
    "動画の再生が停止しました。現在位置から再接続できます。",
  ]);
});

test("video seek drag maps pointer travel to the visible timeline scale", () => {
  const drag = (startClientX, currentClientX) => videoSeekRelativeDragValue({
    startPositionSecs: 120,
    startClientX,
    currentClientX,
    trackWidth: 300,
    durationSecs: 600,
    stepSecs: 0.1,
  });
  assert.equal(drag(20, 20), 120);
  assert.equal(drag(20, 80), 240);
  assert.equal(drag(220, 280), 240);
  assert.equal(drag(100, 400), 600);
  assert.equal(drag(100, -200), 0);
});

test("iOS and iPadOS detection includes desktop-mode iPad without matching PCs", () => {
  assert.equal(isIosOrIpadosDevice({
    userAgent: "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X)",
    platform: "iPhone",
    maxTouchPoints: 5,
  }), true);
  assert.equal(isIosOrIpadosDevice({
    userAgent: "Mozilla/5.0 (iPad; CPU OS 18_0 like Mac OS X)",
    platform: "iPad",
    maxTouchPoints: 5,
  }), true);
  assert.equal(isIosOrIpadosDevice({
    userAgent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)",
    platform: "MacIntel",
    maxTouchPoints: 5,
  }), true, "iPadOS desktop mode identifies itself as a touch-capable Mac");
  assert.equal(isIosOrIpadosDevice({
    userAgent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 14_6)",
    platform: "MacIntel",
    maxTouchPoints: 0,
  }), false);
  assert.equal(isIosOrIpadosDevice({
    userAgent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64)",
    platform: "Win32",
    maxTouchPoints: 10,
  }), false);
  assert.equal(isIosOrIpadosDevice({
    userAgent: "Mozilla/5.0 (Linux; Android 15)",
    platform: "Linux armv8l",
    maxTouchPoints: 5,
  }), false);
  assert.equal(iosOrIpadosDeviceFromNavigator({
    userAgent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)",
    platform: "MacIntel",
    maxTouchPoints: 5,
  }), true);
});

test("volume controls are always present for video and audio", () => {
  assert.deepEqual(videoControlMenuPresentation({ hasVideo: true }), {
    mediaNoun: "動画",
    qualityNoun: "画質",
    controlsTitle: "音量と画質",
  });
  assert.equal(videoControlMenuPresentation({
    hasVideo: false,
  }).controlsTitle, "音量と音質");
  assert.equal(VideoStreamMenu.prototype.definition.call({
    mediaState: () => ({ hasVideo: true }),
  }, "controls").volume, true);
});

test("iOS volume notice is conditional while tap and drag behavior stays unchanged", () => {
  class FakeElement {
    constructor(tag) {
      this.tagName = tag.toUpperCase();
      this.children = [];
      this.listeners = new Map();
      this.disabled = false;
      this.capturedPointer = null;
    }
    addEventListener(type, listener) {
      const listeners = this.listeners.get(type) ?? [];
      listeners.push(listener);
      this.listeners.set(type, listeners);
    }
    append(...nodes) { this.children.push(...nodes); }
    setAttribute() {}
    focus() {}
    getBoundingClientRect() { return { left: 0, width: 100 }; }
    setPointerCapture(pointerId) { this.capturedPointer = pointerId; }
    hasPointerCapture(pointerId) { return this.capturedPointer === pointerId; }
    releasePointerCapture() { this.capturedPointer = null; }
    dispatchEvent(event) {
      for (const listener of this.listeners.get(event.type) ?? []) listener(event);
    }
  }
  const previousDocument = globalThis.document;
  globalThis.document = { createElement: (tag) => new FakeElement(tag) };
  try {
    const plainMenu = {
      mediaState: () => ({ volume: 0.5, showIosVolumeNotice: false }),
      actions: new FakeElement("div"),
      send: () => {},
    };
    VideoStreamMenu.prototype.renderVolume.call(plainMenu);
    assert.equal(plainMenu.actions.children[0].children.length, 2);

    const commands = [];
    const menu = {
      mediaState: () => ({ volume: 0.5, showIosVolumeNotice: true }),
      actions: new FakeElement("div"),
      send: (_event, name, payload) => commands.push({ name, payload }),
    };
    VideoStreamMenu.prototype.renderVolume.call(menu);
    const volumeField = menu.actions.children[0];
    assert.equal(volumeField.children.length, 3, "notice does not replace the slider");
    assert.equal(
      volumeField.children[2].textContent,
      "iOS / iPadOS では、音量はデバイスのボタンで操作します。ここでの変更は反映されません。"
    );
    assert.equal(volumeField.children[2].textContent, IOS_VOLUME_NOTICE);
    const input = volumeField.children[1];
    const pointer = (type, clientX, clientY = 20) => ({
      type,
      pointerId: 7,
      pointerType: "touch",
      isPrimary: true,
      button: 0,
      clientX,
      clientY,
      cancelable: true,
      preventDefault() {},
      stopPropagation() {},
    });

    input.dispatchEvent(pointer("pointerdown", 80));
    input.dispatchEvent(pointer("pointerup", 83, 23));
    assert.deepEqual(commands.at(-1), {
      name: "media_volume",
      payload: { volume: 0.8 },
    });

    input.value = "0.5";
    input.dispatchEvent(pointer("pointerdown", 80));
    input.dispatchEvent(pointer("pointermove", 100));
    input.dispatchEvent(pointer("pointerup", 100));
    assert.deepEqual(commands.at(-1), {
      name: "media_volume",
      payload: { volume: 0.7 },
    });
  } finally {
    globalThis.document = previousDocument;
  }
});

test("volume drag shares the relative range calculation and ignores press position", () => {
  const drag = (startClientX, currentClientX) => videoVolumeRelativeDragValue({
    startVolume: 0.5,
    startClientX,
    currentClientX,
    trackWidth: 100,
    step: 0.01,
  });
  assert.equal(drag(10, 30), 0.7);
  assert.equal(drag(70, 90), 0.7);
  assert.equal(drag(20, 20), 0.5);
  assert.equal(drag(20, 200), 1);
  assert.equal(drag(80, -100), 0);
});

test("video seek pointer maps micro travel to an absolute tap and threshold travel to a relative drag", () => {
  const calls = [];
  let capturedPointer = null;
  const seekInput = {
    disabled: false,
    value: "120",
    step: "0.1",
    dataset: {},
    getBoundingClientRect: () => ({ left: 0, width: 300 }),
    focus: () => calls.push("focus"),
    setPointerCapture: (pointerId) => {
      capturedPointer = pointerId;
      calls.push(["capture", pointerId]);
    },
    hasPointerCapture: (pointerId) => capturedPointer === pointerId,
    releasePointerCapture: (pointerId) => {
      capturedPointer = null;
      calls.push(["release", pointerId]);
    },
  };
  const viewer = {
    seekInput,
    seekDragState: { kind: "idle" },
    duration: 600,
    inputSource: () => "touch",
    updateCounter: (target) => calls.push(["counter", target]),
    beginSeekPreview: (target, label) => {
      const request = { revision: target };
      calls.push(["preview", target, label]);
      return request;
    },
    cancelSeekPreview: (request) => calls.push(["cancel", request.revision]),
    updateProgress: () => calls.push("update_progress"),
    dispatch: (requested, detail) => calls.push(["dispatch", requested, detail]),
  };
  const pointer = (clientX, clientY = 100) => ({
    pointerId: 7,
    clientX,
    clientY,
    button: 0,
    isPrimary: true,
    cancelable: true,
    stopPropagation() {},
    preventDefault() {},
  });
  const draggingSeek = Object.getOwnPropertyDescriptor(
    VideoStreamViewer.prototype,
    "draggingSeek"
  ).get;

  VideoStreamViewer.prototype.beginSeekPointerDrag.call(viewer, pointer(250, 100));
  assert.equal(draggingSeek.call(viewer), true);
  assert.equal(seekInput.value, "120");
  assert.equal(viewer.seekDragState.targetPositionSecs, 120);
  assert.equal(calls.some((entry) => Array.isArray(entry) && entry[0] === "preview"), false);
  VideoStreamViewer.prototype.finishSeekPointerDrag.call(viewer, pointer(253, 104), false);
  assert.equal(draggingSeek.call(viewer), false);
  assert.equal(seekInput.value, "500");
  assert.deepEqual(calls.at(-1), [
    "dispatch",
    { name: "media_seek_absolute", payload: { positionSecs: 500 } },
    { source: "touch", detail: "seek_bar" },
  ]);

  calls.length = 0;
  seekInput.value = "120";
  VideoStreamViewer.prototype.beginSeekPointerDrag.call(viewer, pointer(20, 100));
  VideoStreamViewer.prototype.updateSeekPointerDrag.call(viewer, pointer(80, 100));
  assert.equal(seekInput.value, "240");
  VideoStreamViewer.prototype.finishSeekPointerDrag.call(viewer, pointer(80, 100), false);
  assert.deepEqual(calls.at(-1), [
    "dispatch",
    { name: "media_seek_absolute", payload: { positionSecs: 240 } },
    { source: "touch", detail: "seek_bar" },
  ]);
  assert.notEqual(seekInput.value, "40", "drag must not jump to its press position");
  assert.notEqual(seekInput.value, "160", "drag must not jump to its release position");
});

test("seek preview advances from seeking through decoded thumbnail to playback", () => {
  const owner = new VideoSeekPreviewOwner();
  const request = owner.request(42.5);
  assert.equal(owner.current().kind, "seeking");

  assert.equal(owner.acceptThumbnail(request, {
    actualPtsSecs: 42.466,
    objectUrl: "blob:thumbnail",
    width: 320,
    height: 180,
  }), true);
  assert.deepEqual(owner.current(), {
    kind: "thumbnail",
    revision: request.revision,
    targetSecs: 42.5,
    label: "シーク中",
    actualPtsSecs: 42.466,
    objectUrl: "blob:thumbnail",
    width: 320,
    height: 180,
  });

  assert.equal(owner.playbackStarted(), true);
  assert.deepEqual(owner.current(), { kind: "playback" });
});

test("seek target remains the displayed position until replacement playback lands", () => {
  const owner = new VideoSeekPreviewOwner();
  assert.equal(owner.displayedPosition(18), 18);
  owner.request(72.5, "seeking");
  assert.equal(owner.displayedPosition(18.2), 72.5);
  owner.acceptThumbnail(owner.current(), {
    actualPtsSecs: 72.466,
    objectUrl: "blob:thumbnail",
  });
  assert.equal(owner.displayedPosition(18.4), 72.5);
  owner.playbackStarted();
  assert.equal(owner.displayedPosition(72.6), 72.6);
});

test("repeated relative seek previews accumulate from the latest requested position", () => {
  const owner = new VideoSeekPreviewOwner();
  const first = owner.requestRelative(42.774, -10, 284.5);
  const second = owner.requestRelative(43.012, -10, 284.5);
  const third = owner.requestRelative(43.251, -10, 284.5);

  assert.ok(Math.abs(first.targetSecs - 32.774) < 1e-9);
  assert.ok(Math.abs(second.targetSecs - 22.774) < 1e-9);
  assert.ok(Math.abs(third.targetSecs - 12.774) < 1e-9);
  assert.ok(Math.abs(owner.displayedPosition(43.5) - 12.774) < 1e-9);
});

test("relative seek preview returns to the landed playback position", () => {
  const owner = new VideoSeekPreviewOwner();
  const request = owner.requestRelative(42.774, -10, 284.5);

  assert.ok(Math.abs(owner.displayedPosition(43) - 32.774) < 1e-9);
  assert.equal(owner.bindGeneration(request, 8), true);
  assert.equal(owner.playbackGenerationStarted(7), false);
  assert.ok(Math.abs(owner.displayedPosition(43.1) - 32.774) < 1e-9);
  assert.equal(owner.playbackGenerationStarted(8), true);
  assert.equal(owner.displayedPosition(32.8), 32.8);
});

test("seek preview waits for a bound generation and accepts newer playback", () => {
  const owner = new VideoSeekPreviewOwner();
  const request = owner.request(544);
  for (const generation of [0, 7, 8, 9, Number.MAX_SAFE_INTEGER]) {
    assert.equal(owner.playbackGenerationStarted(generation), false);
    assert.equal(owner.displayedPosition(43), 544);
  }
  assert.equal(owner.bindGeneration(request, 8), true);
  assert.equal(owner.playbackGenerationStarted(7), false);
  assert.equal(owner.displayedPosition(43), 544);
  assert.equal(owner.playbackGenerationStarted(9), true);
  assert.equal(owner.displayedPosition(544.5), 544.5);
});

test("failed relative seek does not strand or clear a newer requested position", () => {
  const owner = new VideoSeekPreviewOwner();
  const stale = owner.requestRelative(42.774, -10, 284.5);
  const latest = owner.requestRelative(43, -10, 284.5);

  assert.equal(owner.requestFailed(stale), false);
  assert.ok(Math.abs(owner.displayedPosition(43.2) - 22.774) < 1e-9);
  assert.equal(owner.requestFailed(latest), true);
  assert.equal(owner.displayedPosition(43.2), 43.2);
});

test("video surface consumes native zoom gestures but preserves interactive controls", () => {
  let prevented = 0;
  const surfaceEvent = {
    cancelable: true,
    target: { closest: () => null },
    preventDefault: () => { prevented += 1; },
  };
  assert.equal(preventVideoNativeZoom(surfaceEvent), true);
  assert.equal(prevented, 1);
  assert.equal(preventVideoNativeZoom({
    ...surfaceEvent,
    target: { closest: () => ({ tagName: "BUTTON" }) },
  }), false);
  assert.equal(preventVideoNativeZoom({ ...surfaceEvent, cancelable: false }), false);
  assert.equal(prevented, 1);
});

test("playback is never held for a missing seek thumbnail", () => {
  const owner = new VideoSeekPreviewOwner();
  owner.request(90);
  assert.equal(owner.playbackStarted(), true);
  assert.equal(owner.current().kind, "playback");
});

test("seek drag keeps only the latest server-approved thumbnail request", () => {
  const owner = new VideoSeekPreviewOwner();
  const stale = owner.request(10, "移動先を確認中");
  const latest = owner.request(35, "移動先を確認中");

  assert.equal(owner.acceptThumbnail(stale, {
    actualPtsSecs: 10,
    objectUrl: "blob:stale",
  }), false);
  assert.equal(owner.acceptThumbnail(latest, {
    actualPtsSecs: 32,
    objectUrl: "blob:latest",
  }), true);
  assert.equal(owner.current().actualPtsSecs, 32);
});

const jsonResponse = (status, body) => new Response(JSON.stringify(body), {
  status,
  headers: {
    "Content-Type": "application/json",
    "Retry-After": "1",
  },
});

test("playlist 409 refreshes generation from state and recovers", async () => {
  const requested = [];
  let stateCalls = 0;
  const result = await resolveVideoPlaylist({
    initialUrl: "/stream/2/1/index.m3u8",
    session: 2,
    fetchPlaylist: async (url) => {
      requested.push(url);
      return requested.length === 1
        ? jsonResponse(409, { error: "stream_generation_mismatch" })
        : new Response("#EXTM3U", { status: 200 });
    },
    fetchState: async () => {
      stateCalls += 1;
      return { session: 2, generation: 3 };
    },
    delay: async () => {},
  });

  assert.equal(result.ok, true);
  assert.equal(result.url, "/stream/2/3/index.m3u8");
  assert.deepEqual(requested, [
    "/stream/2/1/index.m3u8",
    "/stream/2/3/index.m3u8",
  ]);
  assert.equal(stateCalls, 1);
});

test("viewer clears seek preview when playlist 409 advances the switching generation", async (t) => {
  t.mock.method(globalThis, "fetch", async (url, options) => {
    assert.equal(url, "/api/video/thumbnail");
    assert.deepEqual(JSON.parse(options.body), { session: 2, position_secs: null });
    return jsonResponse(200, {});
  });
  const viewer = Object.assign(Object.create(VideoStreamViewer.prototype), {
    session: 2,
    duration: 600,
    seekDragState: { kind: "idle" },
    seekPreviewOwner: new VideoSeekPreviewOwner(),
    seekPreview: {},
    seekPreviewImage: { removeAttribute(name) { delete this[name]; } },
    seekPreviewLabel: {},
    seekInput: { setAttribute() {} },
    counter: {},
    currentPosition: () => 544.5,
    video: { readyState: 3, paused: false },
    playbackControlState: VideoPlaybackControlState.PLAY_REQUESTED,
  });
  const request = viewer.seekPreviewOwner.request(544);
  viewer.seekPreviewOwner.acceptThumbnail(request, {
    actualPtsSecs: 544,
    objectUrl: "blob:seek-preview",
  });
  viewer.seekPreviewOwner.bindGeneration(request, 23);
  viewer.renderSeekPreview();
  viewer.updateProgress();
  assert.equal(viewer.seekPreview.hidden, false);
  assert.equal(viewer.seekPreviewImage.hidden, false);
  assert.equal(viewer.seekPreviewLabel.textContent, "移動先 9:04");
  assert.equal(viewer.seekInput.value, "544");

  const requested = [];
  viewer.generationSwitch = new VideoGenerationSwitchOwner({
    stopCurrent: () => {},
    runSwitch: async (operation) => {
      const result = await resolveVideoPlaylist({
        initialUrl: operation.target.url,
        session: viewer.session,
        signal: operation.signal,
        budget: operation.budget,
        fetchPlaylist: async (url) => {
          requested.push(url);
          return requested.length === 1
            ? jsonResponse(409, { error: "stream_generation_mismatch" })
            : new Response("#EXTM3U", { status: 200 });
        },
        fetchState: async () => ({ session: 2, generation: 24 }),
        onTarget: (target) => operation.updateTarget(target),
        delay: async () => {},
      });
      assert.equal(operation.target.generation, 24);
      assert.equal(viewer.seekPreviewOwner.current().expectedGeneration, 23);
      return result.ok;
    },
  });
  assert.equal(await viewer.generationSwitch.request({
    session: 2, generation: 23, url: "/stream/2/23/index.m3u8",
  }), true);
  assert.deepEqual(requested, [
    "/stream/2/23/index.m3u8",
    "/stream/2/24/index.m3u8",
  ]);
  assert.equal(viewer.generationSwitch.attachedTarget().generation, 24);
  assert.equal(viewer.seekPreview.hidden, false, "attachment alone must not clear the preview");

  viewer.finishSeekPreviewForAttachedGeneration();
  assert.deepEqual(viewer.seekPreviewOwner.current(), { kind: "playback" });
  assert.equal(viewer.seekPreview.hidden, true);
  assert.equal(viewer.seekPreviewImage.hidden, true);
  assert.equal(viewer.seekPreviewImage.src, undefined);
  assert.equal(viewer.seekPreviewOwner.displayedPosition(544.5), 544.5);
  assert.equal(viewer.seekInput.value, "544.5");
  viewer.currentPosition = () => 546;
  viewer.updateProgress();
  assert.equal(viewer.seekInput.value, "546");
  assert.equal(viewer.counter.value, "9:06 / 10:00");
  await viewer.seekThumbnailClear;
});

test("four seconds of playlist 503 remains waiting inside the recovery budget", async () => {
  let nowMs = 0;
  let playlistCalls = 0;
  const result = await resolveVideoPlaylist({
    initialUrl: "/stream/1/1/index.m3u8",
    session: 1,
    timeoutMs: 15000,
    now: () => nowMs,
    fetchPlaylist: async () => {
      playlistCalls += 1;
      return nowMs < 4000
        ? jsonResponse(503, { error: "stream_not_ready" })
        : new Response("#EXTM3U", { status: 200 });
    },
    fetchState: async () => ({ session: 1, generation: 1 }),
    delay: async (delayMs) => { nowMs += delayMs; },
  });

  assert.equal(result.ok, true);
  assert.equal(playlistCalls, 17);
  assert.equal(nowMs, 4000);
});

test("playlist recovery fails only when its elapsed-time budget is exhausted", async () => {
  let nowMs = 0;
  let playlistCalls = 0;
  const decisions = [];
  const result = await resolveVideoPlaylist({
    initialUrl: "/stream/1/1/index.m3u8",
    session: 1,
    timeoutMs: 4500,
    now: () => nowMs,
    fetchPlaylist: async () => {
      playlistCalls += 1;
      return jsonResponse(503, { error: "stream_not_ready" });
    },
    fetchState: async () => ({ session: 1, generation: 1 }),
    delay: async (delayMs) => { nowMs += delayMs; },
    onDecision: (decision) => decisions.push(decision.kind),
  });

  assert.equal(result.ok, false);
  assert.equal(result.decision.kind, "playlist_recovery_exhausted");
  assert.equal(result.decision.internalReason, "playlist_recovery_budget_exhausted");
  assert.equal(result.decision.message, "動画の再生を続けられませんでした。");
  assert.equal(result.decision.elapsedMs, 4500);
  assert.equal(nowMs, 4500);
  assert.equal(playlistCalls, 18);
  assert.deepEqual(decisions, Array(18).fill("waiting"));
});

for (const retryAfter of ["1", "10"]) {
  test(`stream_not_ready polls every 250ms until the default 15s deadline (Retry-After ${retryAfter})`, async () => {
    let nowMs = 0;
    const waits = [];
    const result = await resolveVideoPlaylist({
      initialUrl: "/stream/1/1/index.m3u8", session: 1,
      now: () => nowMs,
      fetchPlaylist: async () => new Response(JSON.stringify({ error: "stream_not_ready" }), {
        status: 503, headers: { "Retry-After": retryAfter },
      }),
      fetchState: async () => assert.fail("503 must not refresh generation"),
      delay: async (ms) => { waits.push(ms); nowMs += ms; },
    });
    assert.equal(result.ok, false);
    assert.equal(result.decision.kind, "playlist_recovery_exhausted");
    assert.equal(nowMs, 15000);
    assert.equal(result.attempts, 60);
    assert.deepEqual(waits, Array(60).fill(250));
  });
}

test("ipc_busy and other 503 retain Retry-After and backoff", async () => {
  for (const error of ["ipc_busy", "stream_busy", undefined]) {
    let nowMs = 0;
    const waits = [];
    const result = await resolveVideoPlaylist({
      initialUrl: "/stream/1/1/index.m3u8", session: 1,
      now: () => nowMs,
      fetchPlaylist: async () => waits.length < 5
        ? jsonResponse(503, { error }) : new Response("#EXTM3U"),
      delay: async (ms) => { waits.push(ms); nowMs += ms; },
    });
    assert.equal(result.ok, true);
    assert.deepEqual(waits, [1000, 1000, 1000, 2000, 2000]);
  }
});

test("same-generation switch requests share one recovery loop", async () => {
  let runs = 0;
  let release;
  const owner = new VideoGenerationSwitchOwner({
    stopCurrent: () => {},
    runSwitch: async () => {
      runs += 1;
      return new Promise((resolve) => { release = resolve; });
    },
  });
  const target = { session: 4, generation: 5, url: "/stream/4/5/index.m3u8" };

  const first = owner.request(target);
  await Promise.resolve();
  const second = owner.request(target);

  assert.strictEqual(second, first);
  assert.equal(runs, 1);
  assert.equal(owner.attachedTarget(), null);
  release(true);
  assert.equal(await first, true);
  assert.equal(owner.attachedTarget().generation, 5);
  assert.equal(owner.currentTarget().generation, 5);
});

test("newer generation replaces and aborts the older recovery loop", async () => {
  const operations = [];
  const owner = new VideoGenerationSwitchOwner({
    stopCurrent: () => {},
    runSwitch: async (operation) => new Promise((resolve) => {
      operations.push({ operation, resolve });
      operation.signal.addEventListener("abort", () => resolve(false), { once: true });
    }),
  });

  const older = owner.request({
    session: 4,
    generation: 5,
    url: "/stream/4/5/index.m3u8",
  });
  await Promise.resolve();
  const newer = owner.request({
    session: 4,
    generation: 6,
    url: "/stream/4/6/index.m3u8",
  });
  await Promise.resolve();
  const stale = owner.request({
    session: 4,
    generation: 5,
    url: "/stream/4/5/index.m3u8",
  });

  assert.notStrictEqual(newer, older);
  assert.strictEqual(stale, newer);
  assert.equal(operations.length, 2);
  assert.equal(operations[0].operation.signal.aborted, true);
  assert.equal(await older, false);
  operations[1].resolve(true);
  assert.equal(await newer, true);
  assert.equal(owner.currentTarget().generation, 6);
});

test("generation switch silences the old HLS instance before recovery starts", async () => {
  let recoveryStarted = false;
  let release;
  const oldHls = {
    destroyed: false,
    destroy() { this.destroyed = true; },
  };
  const owner = new VideoGenerationSwitchOwner({
    stopCurrent: () => oldHls.destroy(),
    runSwitch: async () => {
      recoveryStarted = true;
      return new Promise((resolve) => { release = resolve; });
    },
  });

  const switched = owner.request({
    session: 4,
    generation: 5,
    url: "/stream/4/5/index.m3u8",
  });

  assert.equal(oldHls.destroyed, true);
  assert.equal(recoveryStarted, false);
  await Promise.resolve();
  assert.equal(recoveryStarted, true);
  release(true);
  assert.equal(await switched, true);
});

test("generation switch reports failure when its one owner budget expires", async () => {
  let deadline;
  let exhausted = 0;
  let activeOperation;
  const owner = new VideoGenerationSwitchOwner({
    stopCurrent: () => {},
    runSwitch: async (operation) => {
      activeOperation = operation;
      return new Promise((_resolve, reject) => {
        operation.signal.addEventListener("abort", () => {
          const error = new Error("aborted");
          error.name = "AbortError";
          reject(error);
        }, { once: true });
      });
    },
    onBudgetExhausted: () => { exhausted += 1; },
    setTimer: (callback) => {
      deadline = callback;
      return 1;
    },
    clearTimer: () => {},
  });

  const switched = owner.request({
    session: 4,
    generation: 5,
    url: "/stream/4/5/index.m3u8",
  });
  await Promise.resolve();
  assert.equal(exhausted, 0);

  deadline();

  assert.equal(await switched, false);
  assert.equal(activeOperation.abortReason, "budget");
  assert.equal(exhausted, 1);
  assert.equal(owner.currentTarget(), null);
});

test("user video errors hide internal stage details and keep code-based guidance", () => {
  const error = new Error("要求された動画の player が 2 秒以内に準備できませんでした");
  error.code = "stream_start_seek_timeout";
  const message = videoUserErrorMessage(error, "動画を操作できませんでした");

  assert.equal(message, "動画を開始できませんでした。もう一度お試しください。");
  for (const term of ["player", "seek", "2 秒", "予算", "内部状態", "状態が一致"]) {
    assert.equal(message.includes(term), false, term);
  }
  assert.equal(
    videoUserErrorMessage(
      { code: "stream_session_mismatch", message: "動画配信の状態が一致しません" },
      "動画を操作できませんでした"
    ),
    "動画の配信が終了しました。もう一度開いてください。"
  );
});

test("progress snapshots use the browser timeline and reject invalid clocks", () => {
  const reports = [];
  const viewer = {
    destroyed: false,
    session: 1,
    progressRemoteSessionId: "owner-a",
    duration: 100,
    address: { path: "C:/movie.mp4", subresource: { kind: "file" } },
    video: { ended: false },
    currentPosition: () => 31.25,
    snapshotProgress: VideoStreamViewer.prototype.snapshotProgress,
    reportProgress: (snapshot) => reports.push(snapshot),
  };
  VideoStreamViewer.prototype.emitProgress.call(viewer);
  assert.equal(reports[0].positionSecs, 31.25);
  assert.equal(reports[0].remoteSessionId, "owner-a");
  assert.equal(reports[0].ended, false);
  VideoStreamViewer.prototype.emitProgress.call(viewer, true);
  assert.equal(reports[1].ended, true);
  viewer.currentPosition = () => 101.01;
  assert.equal(VideoStreamViewer.prototype.snapshotProgress.call(viewer), null);
  viewer.destroyed = true;
  assert.equal(VideoStreamViewer.prototype.snapshotProgress.call(viewer), null);
});

test("progress snapshots retain actual source video capability for audio-only MP4", () => {
  const viewer = {
    destroyed: false,
    session: 1,
    progressRemoteSessionId: "source-owner",
    duration: 100,
    address: { path: "C:/audio-only.mp4", subresource: { kind: "file" } },
    hasVideo: false,
    video: { ended: false },
    currentPosition: () => 31.25,
  };
  const audioOnly = VideoStreamViewer.prototype.snapshotProgress.call(viewer);
  assert.equal(audioOnly.hasVideo, false);
  viewer.hasVideo = true;
  const videoSource = VideoStreamViewer.prototype.snapshotProgress.call(viewer);
  assert.equal(videoSource.hasVideo, true);
  assert.equal(audioOnly.hasVideo, false, "captured progress must survive a later viewer change");
});

test("quality and track switches snapshot before control requests", async () => {
  const events = [];
  const viewer = {
    session: 1,
    destroyed: false,
    quality: "standard",
    hasVideo: true,
    audioTracks: [{ stream_index: 3 }],
    audioTrackOperation: 0,
    restartRequest: null,
    abortController: { signal: null },
    currentPosition: () => 23,
    emitProgress: () => events.push("snapshot"),
    showNotice() {},
    apiPostJson: async () => { events.push("control"); },
    menu: { setMediaState() {} },
    menuState: () => ({}),
    refreshGeneration: async () => {},
    playRequested: true,
  };
  await VideoStreamViewer.prototype.setQuality.call(viewer, "low");
  assert.deepEqual(events, ["snapshot", "control"]);
  events.length = 0;
  await VideoStreamViewer.prototype.setAudioTrack.call(viewer, 3);
  assert.deepEqual(events, ["snapshot", "control"]);
});


// Real constructor handlers; fake only DOM, transport, and media loading.
class SeekTestElement extends EventTarget {
  constructor() {
    super();
    this.children = []; this.dataset = {};
    this.style = { setProperty() {} };
    this.classList = { toggle() {}, add() {}, remove() {} };
    this.currentTime = 0; this.paused = false; this.readyState = 0;
    this.seekable = this.buffered = { length: 1, start: () => 0, end: () => 10 };
  }
  append(...nodes) { this.children.push(...nodes); }
  replaceChildren(...nodes) { this.children = nodes; }
  get firstElementChild() { return this.children[0]; }
  get lastElementChild() { return this.children.at(-1); }
  removeChild(node) { this.children = this.children.filter((child) => child !== node); }
  dispatchEvent(event) {
    // Model the browser state carried by media readiness events.
    if (event.type === "playing") { this.readyState = 3; this.paused = false; }
    if (event.type === "loadeddata") this.readyState = Math.max(this.readyState, 2);
    const result = super.dispatchEvent(event);
    this[`on${event.type}`]?.(event);
    return result;
  }
  setAttribute() {}
  removeAttribute(name) { delete this[name]; }
  getBoundingClientRect() { return { left: 0, width: 100 }; }
  focus() {}
  setPointerCapture(id) { this.pointer = id; }
  hasPointerCapture(id) { return this.pointer === id; }
  releasePointerCapture() { this.pointer = null; }
  closest(selector) {
    return selector.startsWith("input,") && this.type ? this : null;
  }
}

async function seekLifecycleViewer(t, hls = false) {
  t.mock.method(globalThis, "fetch", async () => ({ ok: true }));
  const oldDocument = globalThis.document, oldWindow = globalThis.window;
  globalThis.document = { createElement: () => new SeekTestElement() };
  globalThis.window = { addEventListener() {}, removeEventListener() {} };
  t.after(() => { globalThis.document = oldDocument; globalThis.window = oldWindow; });
  const posts = [], errors = [], thumbnails = [];
  let nextSession = 10;
  const viewer = new VideoStreamViewer({
    entry: { name: "movie", kind: "video" }, address: { path: "movie.mp4" },
    dispatch: (request) => errors.push(request), inputSource: () => "touch",
    apiPostJson: async (path, body) => {
      if (path.startsWith("/api/video/start")) return {
        session: ++nextSession, generation: 1, duration_secs: 100,
        source_origin_secs: 0, playlist: "/start",
      };
      if (path === "/api/video/stop") return {};
      return new Promise((resolve, reject) => posts.push({ body, resolve, reject }));
    },
  });
  viewer.menu = { setSession() {}, setMediaState() {} };
  for (const method of ["clearPoll", "clearHealthTelemetry", "schedulePoll",
    "syncHealthTelemetry", "captureVideoHealth", "checkPlaybackStartupProgress",
    "announceAudioProcessingWarning", "stopPlaylistPlayback", "clearWaiting"]) viewer[method] = () => {};
  viewer.playIfRequested = async () => {};
  viewer.setPlaying = async () => {};
  viewer.showOperationalError = (error) => errors.push(error);
  viewer.rememberPlaybackError = () => {};
  const realGenerationSwitch = viewer.generationSwitch;
  viewer.generationSwitch = new VideoGenerationSwitchOwner({
    stopCurrent() {},
    runSwitch: async () => {
      viewer.video.readyState = 0;
      viewer.video.currentTime = 0;
      viewer.video.seekable = viewer.video.buffered = { length: 0 };
      viewer.attachedMedia = { session: viewer.session, generation: viewer.generation };
      viewer.updateProgress();
      return true;
    },
  });
  viewer.pollSeekThumbnail = async (request, controller) => { thumbnails.push({ request, controller }); };
  await viewer.start();
  viewer.hls = hls ? {} : null;
  viewer.video.seekable = viewer.video.buffered = { length: 1, start: () => 0, end: () => 10 };
  viewer.video.currentTime = 9;
  return { viewer, posts, errors, thumbnails, realGenerationSwitch };
}

// Real viewer/switch owner; model load() resetting the detached media clock.
async function switchingPositionViewer(t) {
  const { viewer, realGenerationSwitch } = await seekLifecycleViewer(t);
  viewer.generationSwitch = realGenerationSwitch;
  viewer.stopPlaylistPlayback = VideoStreamViewer.prototype.stopPlaylistPlayback;
  viewer.menu.destroy = () => {};
  viewer.video.pause = () => { viewer.video.paused = true; };
  viewer.video.load = () => {
    viewer.video.readyState = 0;
    viewer.video.currentTime = 0;
    viewer.video.seekable = viewer.video.buffered = { length: 0 };
  };
  viewer.video.canPlayType = () => "probably";
  viewer.beginPlaybackStartupWatch = () => {};
  viewer.duration = 1000;
  viewer.progressRemoteSessionId = "remote";
  viewer.audioTracks = [{ stream_index: 2 }];
  viewer.setTimelineAnchor(1, 100);
  viewer.probePlaylist = async (url) => ({ ok: true, url });
  await viewer.switchGeneration({ session: viewer.session, generation: 1, url: "/one" });
  viewer.video.currentTime = 24;
  viewer.video.paused = false;
  const posts = [], states = [], playlists = [];
  const flush = () => new Promise((resolve) => setImmediate(resolve));
  viewer.apiPostJson = async (path, body) => {
    posts.push({ path, body });
    if (path.startsWith("/api/video/start")) return {
      session: 99, generation: 1, source_origin_secs: 0,
      duration_secs: 1000, playlist: "/restart", remote_session_id: "remote",
    };
    return { generation: viewer.generation + 1, playlist: "/seek" };
  };
  viewer.fetchGenerationState = () => new Promise((resolve) => states.push(resolve));
  viewer.probePlaylist = (url) => new Promise((resolve) => playlists.push({ url, resolve }));
  t.after(() => { viewer.generationSwitch.cancel(); viewer.abortController.abort(); });
  const state = (generation = 2, origin = 124) => ({
    session: viewer.session, generation, source_origin_secs: origin,
    duration_secs: 1000, play_intent: true, volume: 1,
    audio_tracks: [{ stream_index: 2 }],
  });
  const attach = async () => {
    await flush();
    const pending = playlists.shift();
    assert.ok(pending, "playlist probe is pending");
    pending.resolve({ ok: true, url: pending.url });
    await flush();
  };
  return { viewer, posts, states, playlists, flush, state, attach };
}

test("switch position: consecutive quality requests retain 124 before state", async (t) => {
  const f = await switchingPositionViewer(t);
  const first = f.viewer.setQuality("low");
  await f.flush();
  const second = f.viewer.setQuality("standard");
  await f.flush();
  assert.deepEqual(f.posts.map(({ body }) => body.position_secs), [124, 124]);
  f.states.shift()(f.state());
  await f.attach();
  await Promise.all([first, second]);
});

test("switch position: audio track and repeated relative seeks use held position and preview", async (t) => {
  const f = await switchingPositionViewer(t);
  const quality = f.viewer.setQuality("low");
  await f.flush();
  const audio = f.viewer.setAudioTrack(2);
  await f.flush();
  assert.equal(f.posts.at(-1).body.position_secs, 124);
  f.viewer.execute({ name: CommandName.MEDIA_SEEK_RELATIVE, payload: { seconds: -10 } });
  f.viewer.execute({ name: CommandName.MEDIA_SEEK_RELATIVE, payload: { seconds: -10 } });
  await f.flush();
  assert.deepEqual(f.posts.filter(({ path }) => path === "/api/video/seek")
    .map(({ body }) => body.position_secs), [114, 104]);
  f.states.shift()(f.state(2, 104));
  await f.attach();
  await Promise.all([quality, audio]);
});

test("switch position: snapshotProgress retains 124 while detached", async (t) => {
  const f = await switchingPositionViewer(t);
  const switching = f.viewer.switchToCurrentGeneration();
  assert.equal(f.viewer.snapshotProgress().positionSecs, 124);
  await f.flush();
  f.states.shift()(f.state());
  await f.attach();
  await switching;
  f.viewer.video.currentTime = 3;
  assert.equal(f.viewer.currentPosition(), 127);
});

for (const route of ["seekTo", "start", "pollState"]) {
  test(`switch position: ${route} uses destination 400 without old media time`, async (t) => {
    const f = await switchingPositionViewer(t);
    f.viewer.apiJson = async () => f.state(2, 400);
    const switching = route === "seekTo" ? f.viewer.seekTo(400)
      : route === "start" ? f.viewer.start(400) : f.viewer.pollState();
    await f.flush();
    assert.equal(f.viewer.currentPosition(), 400);
    await f.attach();
    await switching;
    f.viewer.video.currentTime = 5;
    assert.equal(f.viewer.currentPosition(), 405);
  });
}

test("switch position: seek reply between media attachment and owner completion keeps advancing", async (t) => {
  const f = await switchingPositionViewer(t);
  let reply;
  f.viewer.apiPostJson = () => new Promise((resolve) => { reply = resolve; });
  const seeking = f.viewer.seekTo(400);
  await f.flush();
  const attachPlaylist = f.viewer.attachResolvedPlaylist.bind(f.viewer);
  f.viewer.attachResolvedPlaylist = async (url, operation) => {
    const attached = await attachPlaylist(url, operation);
    assert.equal(f.viewer.generationSwitch.isSwitching(), true);
    f.viewer.video.currentTime = 2;
    reply({ generation: 2, playlist: url });
    await f.flush();
    assert.equal(f.viewer.generationSwitch.isSwitching(), true);
    assert.equal(f.viewer.currentPosition(), 402);
    return attached;
  };
  f.viewer.apiJson = async () => f.state(2, 400);
  const polling = f.viewer.pollState();
  await f.attach();
  await Promise.all([seeking, polling]);
  assert.equal(f.viewer.currentPosition(), 402);
  f.viewer.video.currentTime = 3;
  assert.equal(f.viewer.snapshotProgress().positionSecs, 403);
});

for (const phase of ["attached", "switching"]) {
  test(`switch position: stale generation 2 seek reply preserves generation 3 while ${phase}`, async (t) => {
    const f = await switchingPositionViewer(t);
    let reply;
    f.viewer.apiPostJson = () => new Promise((resolve) => { reply = resolve; });
    const seeking = f.viewer.seekTo(400);
    await f.flush();
    f.viewer.apiJson = async () => f.state(3, 700);
    const polling = f.viewer.pollState();
    await f.flush();
    if (phase === "attached") {
      await f.attach();
      await polling;
      f.viewer.video.currentTime = 2;
    }
    const before = f.viewer.currentPosition();
    const anchor = f.viewer.timelineAnchor;
    const media = f.viewer.attachedMedia;
    const target = f.viewer.generationSwitch.currentTarget();
    let reports = 0;
    f.viewer.emitProgress = () => { reports += 1; };
    reply({ generation: 2, playlist: "/two" });
    await f.flush();
    assert.equal(f.viewer.generation, 3);
    assert.equal(f.viewer.timelineAnchor, anchor);
    assert.equal(f.viewer.attachedMedia, media);
    assert.equal(f.viewer.currentPosition(), before);
    assert.equal(f.viewer.snapshotProgress().positionSecs, before);
    assert.deepEqual(f.viewer.generationSwitch.currentTarget(), target);
    assert.equal(reports, 0);
    assert.equal(f.viewer.seekPreviewOwner.current().kind, "playback");
    if (phase === "switching") await f.attach();
    await Promise.all([seeking, polling]);
    assert.equal(f.viewer.generationSwitch.attachedTarget().generation, 3);
    for (const time of [3, 4]) {
      f.viewer.video.currentTime = time;
      assert.equal(f.viewer.currentPosition(), 700 + time);
      assert.equal(f.viewer.snapshotProgress().positionSecs, 700 + time);
    }
  });
}

test("switch position: restart keeps 124 while the internal start seek is pending", async (t) => {
  const f = await switchingPositionViewer(t);
  const post = f.viewer.apiPostJson;
  let reply;
  f.viewer.apiPostJson = (path, body) => path === "/api/video/seek"
    ? new Promise((resolve) => { reply = resolve; }) : post(path, body);
  const restarting = f.viewer.restartAt(124);
  await f.flush();
  assert.equal(f.viewer.currentPosition(), 124);
  assert.equal(f.viewer.snapshotProgress().positionSecs, 124);
  const quality = f.viewer.setQuality("low");
  await f.flush();
  assert.equal(f.posts.find(({ body }) => body.action === "quality").body.position_secs, 124);
  reply({ generation: 2, playlist: "/seek" });
  await f.flush();
  f.states.shift()(f.state(2, 124));
  await f.attach();
  await Promise.all([restarting, quality]);
});

for (const phase of ["attached", "switching"]) {
  for (const restorePlaying of [true, false]) {
    test(`switch position: stale start seek keeps generation 3 while ${phase}, restorePlaying=${restorePlaying}`, async (t) => {
      const f = await switchingPositionViewer(t);
      const post = f.viewer.apiPostJson;
      let reply;
      f.viewer.apiPostJson = async (path, body) => {
        if (path === "/api/video/seek") return new Promise((resolve) => { reply = resolve; });
        const result = await post(path, body);
        return path.startsWith("/api/video/start")
          ? { ...result, remote_session_id: "new-owner" } : result;
      };
      f.viewer.setPlaying = VideoStreamViewer.prototype.setPlaying;
      f.viewer.playIfRequested = async () => {
        if (f.viewer.playRequested) f.viewer.video.paused = false;
      };
      const polls = [], switches = [];
      f.viewer.schedulePoll = (delay) => polls.push({ delay, generation: f.viewer.attachedMedia?.generation });
      const switchGeneration = f.viewer.switchGeneration.bind(f.viewer);
      f.viewer.switchGeneration = (target, options) => {
        switches.push({ ...target });
        return switchGeneration(target, options);
      };
      const restarting = f.viewer.restartAt(124, restorePlaying);
      await f.flush();
      const quality = f.viewer.setQuality("low");
      await f.flush();
      f.states.shift()(f.state(3, 124));
      await f.flush();
      if (phase === "attached") {
        await f.attach();
        await quality;
        f.viewer.video.currentTime = 2;
      }
      const position = f.viewer.currentPosition();
      const anchor = f.viewer.timelineAnchor;
      reply({ generation: 2, playlist: "/obsolete-two" });
      await f.flush();
      assert.equal(f.viewer.generation, 3);
      assert.equal(f.viewer.timelineAnchor, anchor);
      assert.equal(f.viewer.currentPosition(), position);
      assert.equal(f.viewer.snapshotProgress().positionSecs, position);
      assert.ok(switches.every((target) => target.generation !== 2 && target.url !== "/obsolete-two"));
      if (phase === "switching") {
        assert.equal(f.viewer.progressRemoteSessionId, "remote", "start completion waits for attachment");
        assert.deepEqual(polls, []);
        await f.attach();
      }
      await Promise.all([restarting, quality]);
      assert.equal(f.viewer.attachedMedia.generation, 3);
      assert.equal(f.viewer.progressRemoteSessionId, "new-owner");
      assert.deepEqual(polls, [{ delay: 0, generation: 3 }]);
      assert.equal(f.viewer.playRequested, restorePlaying);
      assert.equal(f.viewer.video.paused, !restorePlaying);
      if (restorePlaying) {
        for (const time of [3, 4]) {
          f.viewer.video.currentTime = time;
          assert.equal(f.viewer.currentPosition(), 124 + time);
          assert.equal(f.viewer.snapshotProgress().positionSecs, 124 + time);
        }
      } else {
        assert.equal(f.viewer.lastState.play_intent, false);
        assert.equal(f.posts.at(-1).body.action, "pause");
      }
    });
  }
}

for (const playing of [true, false]) {
  test(`switch position: late seek reply after poll attachment keeps playback advancing${playing ? "" : " while paused"}`, async (t) => {
    const f = await switchingPositionViewer(t);
    let reply;
    f.viewer.apiPostJson = (path) => {
      assert.equal(path, "/api/video/seek");
      return new Promise((resolve) => { reply = resolve; });
    };
    const seeking = f.viewer.seekTo(400);
    await f.flush();
    f.viewer.apiJson = async () => ({ ...f.state(2, 400), play_intent: playing });
    const polling = f.viewer.pollState();
    await f.attach();
    await polling;
    const attached = f.viewer.generationSwitch.attachedTarget();
    assert.equal(attached.generation, 2);
    f.viewer.video.currentTime = 2;
    assert.equal(f.viewer.currentPosition(), 402);

    assert.equal(f.viewer.seekPreviewOwner.current().expectedGeneration, undefined);
    f.viewer.video.dispatchEvent(new Event(playing ? "playing" : "loadeddata"));
    assert.notEqual(f.viewer.seekPreviewOwner.current().kind, "playback");
    assert.equal(f.viewer.seekPreview.hidden, false);

    reply({ generation: 2, playlist: attached.url });
    await seeking;
    assert.deepEqual(f.viewer.generationSwitch.attachedTarget(), attached);
    assert.equal(f.playlists.length, 0, "late reply needs no reattachment");
    assert.equal(f.viewer.video.currentTime, 2);
    assert.equal(f.viewer.currentPosition(), 402);

    assert.equal(f.viewer.seekPreviewOwner.current().kind, "playback");
    assert.equal(f.viewer.seekPreview.hidden, true);
    assert.equal(Number(f.viewer.seekInput.value), 402);
    f.viewer.video.paused = false;
    f.viewer.endBehavior = { kind: "loop", boundary_starts_secs: [0, 410, 800] };
    for (const mediaTime of [3, 4]) {
      f.viewer.video.currentTime = mediaTime;
      const position = 400 + mediaTime;
      assert.equal(f.viewer.currentPosition(), position);
      f.viewer.updateProgress();
      assert.equal(Number(f.viewer.seekInput.value), position);
      assert.equal(f.viewer.snapshotProgress().positionSecs, position);
      f.viewer.handlePlaybackBoundary(false);
      assert.equal(f.viewer.endPositionSample.positionSecs, position);
      assert.equal(f.viewer.endTransitionPending, false);
    }
  });
}

test("switch position: normal seek retains its cover until playing after attachment", async (t) => {
  const f = await switchingPositionViewer(t);
  const seeking = f.viewer.seekTo(400);
  await f.attach();
  await seeking;
  assert.equal(f.viewer.video.readyState, 0);
  assert.notEqual(f.viewer.seekPreviewOwner.current().kind, "playback");
  assert.equal(f.viewer.seekPreview.hidden, false);
  f.viewer.video.dispatchEvent(new Event("loadeddata"));
  assert.equal(f.viewer.video.readyState, 2);
  assert.notEqual(f.viewer.seekPreviewOwner.current().kind, "playback");
  assert.equal(f.viewer.seekPreview.hidden, false);
  f.viewer.video.dispatchEvent(new Event("playing"));
  assert.equal(f.viewer.seekPreviewOwner.current().kind, "playback");
  assert.equal(f.viewer.seekPreview.hidden, true);
});

test("switch position: start with a new session and reused generation holds its destination", async (t) => {
  const f = await switchingPositionViewer(t);
  const attached = f.viewer.generationSwitch.attachedTarget();
  f.viewer.apiPostJson = async () => ({
    session: 99, generation: attached.generation, source_origin_secs: 400,
    duration_secs: 1000, playlist: "/new-session", remote_session_id: "remote",
  });
  let anchored;
  f.viewer.updateDiagnostics = () => {
    anchored = {
      session: f.viewer.session, attached: f.viewer.generationSwitch.attachedTarget(),
      media: f.viewer.attachedMedia, position: f.viewer.currentPosition(),
    };
  };
  const starting = f.viewer.start();
  await f.flush();
  assert.equal(anchored.session, 99);
  assert.notEqual(anchored.session, attached.session);
  assert.deepEqual(anchored.attached, attached);
  assert.notEqual(anchored.media.session, anchored.session);
  assert.equal(anchored.position, 400);
  assert.equal(f.viewer.currentPosition(), 400);
  await f.attach();
  await starting;
  f.viewer.video.currentTime = 2;
  assert.equal(f.viewer.currentPosition(), 402);
});

test("switch position: force reattach preserves the original timeline calculation", async (t) => {
  const f = await switchingPositionViewer(t);
  const switching = f.viewer.switchGeneration(f.viewer.generationSwitch.attachedTarget(), { force: true });
  assert.equal(f.viewer.currentPosition(), 124);
  assert.equal(f.viewer.timelineAnchor.sourcePositionSecs, 100);
  f.viewer.stopPlaylistPlayback();
  assert.equal(f.viewer.currentPosition(), 124, "repeated stop keeps the sample");
  await f.attach();
  await switching;
  f.viewer.video.currentTime = 25;
  assert.equal(f.viewer.currentPosition(), 125);
});

test("switch position: hls.js force reattachment releases the held clock", async (t) => {
  const f = await switchingPositionViewer(t);
  const oldHls = globalThis.Hls;
  const oldMediaSource = globalThis.MediaSource;
  t.after(() => { globalThis.Hls = oldHls; globalThis.MediaSource = oldMediaSource; });
  class FakeHls {
    static isSupported() { return true; }
    static Events = { ERROR: "error", FRAG_LOADED: "fragment" };
    on() {}
    loadSource() {}
    attachMedia() {}
    destroy() {}
  }
  globalThis.Hls = FakeHls;
  globalThis.MediaSource = class {};
  f.viewer.video.canPlayType = () => "";
  const switching = f.viewer.switchGeneration(f.viewer.generationSwitch.attachedTarget(), { force: true });
  assert.equal(f.viewer.currentPosition(), 124);
  await f.attach();
  await switching;
  assert.ok(f.viewer.hls instanceof FakeHls);
  f.viewer.video.currentTime = 25;
  assert.equal(f.viewer.currentPosition(), 125);
});

test("switch position: a new anchor replaces the held sample before attachment", async (t) => {
  const f = await switchingPositionViewer(t);
  const switching = f.viewer.switchToCurrentGeneration();
  await f.flush();
  assert.equal(f.viewer.currentPosition(), 124);
  f.states.shift()(f.state(2, 400));
  await f.flush();
  assert.equal(f.viewer.currentPosition(), 400);
  f.viewer.applyServerState(f.state(2, 999));
  assert.equal(f.viewer.currentPosition(), 400, "same generation cannot replace its anchor");
  await f.attach();
  await switching;
  f.viewer.video.currentTime = 2;
  assert.equal(f.viewer.currentPosition(), 402);
});

test("switch position: failed switch reconnects from 124 and destroy discards it", async (t) => {
  const f = await switchingPositionViewer(t);
  const switching = f.viewer.switchToCurrentGeneration();
  await f.flush();
  f.states.shift()(null);
  assert.equal(await switching, false);
  assert.equal(f.viewer.currentPosition(), 124);
  const restarting = f.viewer.restartAt(f.viewer.currentPosition());
  await f.flush();
  assert.equal(f.posts.find(({ path }) => path === "/api/video/seek").body.position_secs, 124);
  await f.attach();
  await restarting;
  f.viewer.video.currentTime = 2;
  f.viewer.stopPlaylistPlayback();
  f.viewer.destroy();
  assert.equal(f.viewer.snapshotProgress(), null);
  assert.equal(f.viewer.currentPosition(), 0);
});

for (const [name, behavior] of [
  ["whole loop", { kind: "loop", boundary_starts_secs: [0] }],
  ["chapter loop", { kind: "loop", boundary_starts_secs: [0, 110, 130] }],
]) {
  test(`switch position: ${name} boundary samples stay still during stop`, async (t) => {
    const f = await switchingPositionViewer(t);
    f.viewer.endBehavior = behavior;
    f.viewer.endPositionSample = { generation: 1, positionSecs: 124 };
    f.viewer.seekTargetSample = { generation: 1, positionSecs: 124 };
    const switching = f.viewer.switchGeneration(f.viewer.generationSwitch.attachedTarget(), { force: true });
    // Also exercise the decision with play intent active, independently of pause().
    f.viewer.video.paused = false;
    for (let i = 0; i < 3; i++) f.viewer.handlePlaybackBoundary(false);
    assert.equal(f.viewer.endPositionSample.positionSecs, 124);
    assert.equal(f.viewer.seekTargetSample, null);
    assert.equal(f.viewer.endTransitionPending, false);
    assert.deepEqual(f.posts, []);
    await f.attach();
    await switching;
  });
}

// Run the real global adapter and target predicates, then model the browser's
// default range action only when keydown was not cancelled. EventTarget here
// has no DOM bubbling, so deliver the event to the window adapter explicitly.
const keyboardAppSource = readFileSync(new URL("./app.js", import.meta.url), "utf8");
const keyboardAdapter = keyboardAppSource.slice(
  keyboardAppSource.indexOf("function onGlobalKeyDown(event) {"),
  keyboardAppSource.indexOf("function pointerInputSource("),
);
function videoGlobalKey(viewer, target, key, commands) {
  const event = new Event("keydown", { cancelable: true });
  Object.defineProperty(event, "key", { value: key });
  target.dispatchEvent(event);
  runInNewContext(`${keyboardAdapter}\nonGlobalKeyDown(event);`, {
    ...commandCore, Element: SeekTestElement, event,
    state: { authenticated: true, keyboardInputSeen: true, viewer },
    dispatchCommand: (request) => commands.push(request),
  });
  return event;
}

for (const key of ["ArrowLeft", "ArrowRight"]) {
  test(`seek pointer drag blocks global ${key} until release`, async (t) => {
    const { viewer } = await seekLifecycleViewer(t);
    const commands = [];
    viewer.dispatch = (request) => commands.push(request);
    const pointer = (clientX) => ({
      pointerId: 1, clientX, clientY: 0, button: 0, isPrimary: true,
      cancelable: true, preventDefault() {}, stopPropagation() {},
    });
    viewer.seekInput.value = "20";
    viewer.beginSeekPointerDrag(pointer(20));
    viewer.updateSeekPointerDrag(pointer(40));
    assert.equal(viewer.draggingSeek, true);
    const target = viewer.seekDragState.targetPositionSecs;
    const event = videoGlobalKey(viewer, viewer.seekInput, key, commands);
    // Keep the pre-existing native range path while dragging; input cannot
    // replace the pointer owner's target and change cannot dispatch a seek.
    if (!event.defaultPrevented) {
      viewer.seekInput.value = String(target + (key === "ArrowRight" ? 0.1 : -0.1));
      viewer.seekInput.dispatchEvent(new Event("input"));
      viewer.seekInput.dispatchEvent(new Event("change"));
    }
    viewer.finishSeekPointerDrag(pointer(40), false);
    assert.equal(event.defaultPrevented, false);
    assert.equal(viewer.draggingSeek, false);
    assert.equal(commands.length, 1, "only pointer release may seek");
    assert.equal(commands[0].name, CommandName.MEDIA_SEEK_ABSOLUTE);
    assert.equal(commands[0].payload.positionSecs, target);
    assert.equal(viewer.seekInput.value, String(target));
    commands.length = 0;
    assert.equal(videoGlobalKey(viewer, viewer.seekInput, key, commands).defaultPrevented, true);
    assert.equal(commands.length, 1);
    assert.equal(commands[0].name, CommandName.MEDIA_SEEK_RELATIVE);
  });
}

test("repeated notice preserves visible nodes and refreshes actions", async (t) => {
  const { viewer } = await seekLifecycleViewer(t);
  viewer.showNotice("準備しています", "waiting");
  const message = viewer.notice.firstElementChild;
  viewer.showNotice("準備しています", "waiting");
  assert.equal(viewer.notice.firstElementChild, message);
  assert.equal(viewer.notice.hidden, false);

  let oldActions = 0, newActions = 0;
  viewer.showNotice("準備しています", "waiting", "再試行", () => { oldActions++; });
  const button = viewer.notice.lastElementChild;
  viewer.showNotice("準備しています", "waiting", "再試行", () => { newActions++; });
  assert.equal(viewer.notice.firstElementChild, message);
  assert.equal(viewer.notice.lastElementChild, button);
  button.dispatchEvent(new Event("click"));
  assert.equal(oldActions, 0);
  assert.equal(newActions, 1);
  viewer.showNotice("準備しています", "waiting", "再接続", () => { newActions++; });
  assert.equal(viewer.notice.lastElementChild, button);
  assert.equal(button.textContent, "再接続");
  viewer.showNotice("準備しています", "waiting");
  assert.equal(viewer.notice.children.length, 1);
  assert.equal(viewer.notice.firstElementChild, message);
  viewer.showNotice("別の通知", "warning");
  assert.equal(viewer.notice.firstElementChild.textContent, "別の通知");
  assert.equal(viewer.notice.dataset.kind, "warning");
  viewer.hideNotice();
  assert.equal(viewer.notice.children.length, 0);
  viewer.showNotice("準備しています", "waiting");
  assert.equal(viewer.notice.hidden, false);
  assert.equal(viewer.notice.firstElementChild.textContent, "準備しています");
});

for (const focusSource of ["pointer", "tab"]) {
  for (const [key, name, seconds] of [
    [" ", CommandName.MEDIA_TOGGLE_PLAY, undefined],
    ["ArrowLeft", CommandName.MEDIA_SEEK_RELATIVE, -10],
    ["ArrowRight", CommandName.MEDIA_SEEK_RELATIVE, 10],
  ]) {
    test(`global video key ${JSON.stringify(key)} owns focused seek range (${focusSource})`, async (t) => {
      const { viewer } = await seekLifecycleViewer(t);
      const commands = [], nativeEvents = [];
      viewer.dispatch = (request) => commands.push(request);
      if (focusSource === "pointer") viewer.seekInput.dataset.pointerFocus = "true";
      viewer.seekInput.focus();
      for (const type of ["input", "change"]) {
        viewer.seekInput.addEventListener(type, () => nativeEvents.push(type));
      }
      const before = viewer.seekInput.value;
      const event = videoGlobalKey(viewer, viewer.seekInput, key, commands);
      // A range's native arrow movement would fire input, with change on
      // release/blur. Cancelled keydown must leave no native edit to commit.
      if (!event.defaultPrevented && key.startsWith("Arrow")) {
        viewer.seekInput.value = String(Number(before) + 0.1);
        viewer.seekInput.dispatchEvent(new Event("input"));
      }
      viewer.seekInput.dispatchEvent(new Event("keyup"));
      if (viewer.seekInput.value !== before) viewer.seekInput.dispatchEvent(new Event("change"));
      viewer.seekInput.dispatchEvent(new Event("blur"));
      assert.equal(event.defaultPrevented, true);
      assert.equal(commands.length, 1);
      assert.equal(commands[0].name, name);
      if (seconds !== undefined) assert.equal(commands[0].payload.seconds, seconds);
      assert.equal(viewer.seekInput.value, before);
      assert.deepEqual(nativeEvents, []);
      assert.equal(viewer.seekDragState.kind, "idle");
    });
  }
}

test("global video keys still leave text, volume and unrelated ranges to the browser", async (t) => {
  const { viewer } = await seekLifecycleViewer(t);
  for (const type of ["text", "range"]) {
    const target = new SeekTestElement();
    target.type = type;
    for (const key of [" ", "ArrowLeft", "ArrowRight"]) {
      const commands = [];
      assert.equal(videoGlobalKey(viewer, target, key, commands).defaultPrevented, false);
      assert.deepEqual(commands, []);
    }
  }
});

test("unassigned seek range keys keep their native input/change path", async (t) => {
  const { viewer } = await seekLifecycleViewer(t);
  const commands = [];
  viewer.dispatch = (request) => commands.push(request);
  for (const key of ["Home", "End", "Tab"]) {
    assert.equal(videoGlobalKey(viewer, viewer.seekInput, key, commands).defaultPrevented, false);
  }
  assert.deepEqual(commands, []);
  viewer.seekInput.value = "20";
  viewer.seekInput.dispatchEvent(new Event("input"));
  viewer.seekInput.dispatchEvent(new Event("change"));
  assert.equal(commands.length, 1);
  assert.equal(commands[0].name, CommandName.MEDIA_SEEK_ABSOLUTE);
  assert.equal(commands[0].payload.positionSecs, 20);
});

for (const hls of [false, true]) {
  test(`obsolete 503 seek retry is cancelled (${hls ? "hls.js" : "native"})`, async (t) => {
    const { viewer, posts, errors } = await seekLifecycleViewer(t, hls);
    t.mock.timers.enable({ apis: ["setTimeout"] });
    const first = viewer.seekTo(75);
    await new Promise((resolve) => setImmediate(resolve));
    posts[0].reject(Object.assign(new Error("busy"), { status: 503 }));
    await new Promise((resolve) => setImmediate(resolve));
    assert.equal(viewer.noticeKind, "");
    const second = viewer.seekTo(65);
    posts[1].resolve({ generation: 3, playlist: "/new" });
    await second;
    assert.equal(viewer.notice.hidden, true);
    t.mock.timers.tick(1000);
    await new Promise((resolve) => setImmediate(resolve));
    assert.equal(posts.length, 2, "obsolete request must not POST again");
    await first;
    assert.equal(viewer.timelineAnchor.sourcePositionSecs, 65);
    assert.deepEqual(errors, []);
    assert.equal(viewer.notice.hidden, true);
  });

  test(`late obsolete 503 cannot restore waiting notice (${hls ? "hls.js" : "native"})`, async (t) => {
    const { viewer, posts, errors } = await seekLifecycleViewer(t, hls);
    t.mock.timers.enable({ apis: ["setTimeout"] });
    const first = viewer.seekTo(75);
    const second = viewer.seekTo(65);
    posts[1].resolve({ generation: 3, playlist: "/new" });
    await second;
    viewer.video.dispatchEvent(new Event("playing"));
    assert.equal(viewer.seekPreviewOwner.current().kind, "playback");
    posts[0].reject(Object.assign(new Error("late busy"), { status: 503 }));
    await new Promise((resolve) => setImmediate(resolve));
    assert.equal(viewer.notice.hidden, true);
    await first;
    t.mock.timers.tick(1000);
    assert.equal(posts.length, 2);
    assert.deepEqual(errors, []);
  });

  for (const kind of ["loop", "next"]) {
    test(`pending seek ignores repeated old boundary events (${hls ? "hls.js" : "native"}, ${kind})`, async (t) => {
      const { viewer, posts, errors } = await seekLifecycleViewer(t, hls);
      viewer.endBehavior = { kind, boundary_starts_secs: [0, 10, 20, 30, 40] };
      const seeking = viewer.seekTo(30);
      for (const position of [9.5, 10.01, 10.02]) {
        viewer.video.currentTime = position;
        viewer.video.dispatchEvent(new Event("timeupdate"));
      }
      viewer.video.dispatchEvent(new Event("ended"));
      assert.equal(posts.length, 1);
      assert.deepEqual(errors, []);
      assert.equal(viewer.endPositionSample, null);
      posts[0].resolve({ generation: 2, playlist: "/new" });
      await seeking;
      viewer.video.currentTime = 0.5;
      viewer.video.dispatchEvent(new Event("timeupdate"));
      assert.equal(viewer.endPositionSample.positionSecs, 30.5);
      if (kind === "next") {
        viewer.video.dispatchEvent(new Event("ended"));
        assert.equal(errors.at(-1).name, CommandName.NEXT_PAGE);
      } else {
        viewer.video.currentTime = 10.01;
        viewer.video.dispatchEvent(new Event("timeupdate"));
        assert.equal(posts.length, 2, "loop decisions resume on the new stream");
        posts[1].resolve({ generation: 3, playlist: "/loop" });
        await new Promise((resolve) => setImmediate(resolve));
      }
    });
  }
  for (const playing of [false, true]) {
    test(`restart releases old seek preview before delayed reply (${hls ? "hls.js" : "native"}, ${playing ? "playing" : "loadeddata"})`, async (t) => {
      const { viewer, posts, thumbnails } = await seekLifecycleViewer(t, hls);
      const seeking = viewer.seekTo(75);
      viewer.seekInput.value = "76";
      viewer.handleSeekInput({ stopPropagation() {} });
      await new Promise((resolve) => setImmediate(resolve));
      const oldThumbnail = thumbnails.at(-1);
      assert.equal(viewer.draggingSeek, true);
      assert.equal(viewer.seekPreview.hidden, false);
      await viewer.restartAt(0, playing);
      posts[0].resolve({ generation: 8, playlist: "/obsolete" });
      await seeking;
      viewer.video.dispatchEvent(new Event(playing ? "playing" : "loadeddata"));
      assert.equal(viewer.session, 12);
      assert.equal(viewer.generation, 1);
      assert.equal(oldThumbnail.controller.signal.aborted, true);
      assert.equal(viewer.seekPreviewOwner.acceptThumbnail(oldThumbnail.request, {
        actualPtsSecs: 76, objectUrl: "blob:obsolete",
      }), false);
      assert.equal(viewer.seekPreviewOwner.current().kind, "playback");
      assert.equal(viewer.draggingSeek, false);
      assert.equal(viewer.seekPreview.hidden, true);
      assert.equal(viewer.seekPreviewImage.hidden, true);
      assert.equal(viewer.seekInput.value, "0");
    });
  }
}

test("returning seek drag to its starting position releases preview", async (t) => {
  const { viewer, posts, thumbnails } = await seekLifecycleViewer(t);
  viewer.updateProgress();
  const start = viewer.seekInput.value;
  const pointer = (clientX) => ({
    pointerId: 1, clientX, clientY: 0, button: 0, isPrimary: true,
    stopPropagation() {}, preventDefault() {},
  });
  viewer.beginSeekPointerDrag(pointer(20));
  viewer.updateSeekPointerDrag(pointer(40));
  assert.equal(viewer.seekPreview.hidden, false);
  viewer.updateSeekPointerDrag(pointer(20));
  await new Promise((resolve) => setImmediate(resolve));
  const thumbnail = thumbnails.at(-1);
  viewer.finishSeekPointerDrag(pointer(20), false);
  assert.equal(viewer.seekInput.value, start);
  assert.equal(viewer.seekPreviewOwner.current().kind, "playback");
  assert.equal(viewer.seekPreview.hidden, true);
  assert.equal(thumbnail.controller.signal.aborted, true);
  assert.equal(viewer.draggingSeek, false);
  assert.equal(posts.length, 0);
});


// Keep the constructor's switch owner, request handlers, notices and play-success
// cleanup. Only transport, media attachment and the elapsed clock are simulated.
async function stateReadinessViewer(t, { failures = 1, code = "stream_not_ready", status = 503 } = {}) {
  const { viewer, realGenerationSwitch } = await seekLifecycleViewer(t);
  viewer.generationSwitch = realGenerationSwitch;
  t.after(() => realGenerationSwitch.cancel());
  let nowMs = 0;
  t.mock.method(performance, "now", () => nowMs);
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const flush = () => new Promise((resolve) => setImmediate(resolve));
  const advance = async (ms) => {
    nowMs += ms;
    t.mock.timers.tick(ms);
    await flush();
  };
  const stateTimes = [], playlistUrls = [], attachments = [], errors = [], notices = [];
  const mediaState = {
    session: viewer.session, generation: 2, duration_secs: 100,
    source_origin_secs: 9, play_intent: true, volume: 1,
    audio_track: 2, audio_tracks: [{ stream_index: 2 }],
  };
  viewer.menu.destroy = () => {};
  viewer.quality = "standard";
  viewer.audioTracks = mediaState.audio_tracks;
  viewer.apiPostJson = async () => ({});
  t.mock.method(globalThis, "fetch", async (url, options) => {
    if (String(url).startsWith("/api/video/state")) {
      stateTimes.push(nowMs);
      assert.equal(options.signal.aborted, false);
      return stateTimes.length <= failures
        ? jsonResponse(status, { error: code }) : jsonResponse(200, mediaState);
    }
    if (url === "/api/video/stop") return jsonResponse(200, {});
    playlistUrls.push(url);
    return new Response("#EXTM3U", { status: 200 });
  });
  viewer.attachResolvedPlaylist = async (url) => {
    attachments.push(url);
    viewer.video.src = url;
    return true;
  };
  viewer.video.play = async () => {};
  viewer.playIfRequested = VideoStreamViewer.prototype.playIfRequested;
  viewer.clearWaiting = VideoStreamViewer.prototype.clearWaiting;
  t.mock.method(viewer, "showNotice", function (...args) {
    notices.push(args);
    return VideoStreamViewer.prototype.showNotice.apply(this, args);
  });
  viewer.showOperationalError = (error, prefix) => {
    errors.push(error);
    VideoStreamViewer.prototype.showOperationalError.call(viewer, error, prefix);
  };
  viewer.apiJson = async (path, params, signal) => {
    const response = await fetch(`${path}?session=${params.session}`, { signal });
    const body = await response.json();
    if (!response.ok) throw Object.assign(new Error("state failed"), {
      status: response.status, code: body.error,
      retryAfterSeconds: Number(response.headers.get("Retry-After")),
    });
    return body;
  };
  const start = (kind = "quality") => {
    const result = kind === "quality" ? viewer.setQuality("low") : viewer.setAudioTrack(2);
    // Use the same catch as MEDIA_QUALITY / MEDIA_AUDIO_TRACK.
    return result.catch((error) => viewer.showOperationalError(error, "operation failed"));
  };
  return { viewer, start, flush, advance, stateTimes, playlistUrls, attachments, errors, notices, mediaState,
    elapse: (ms) => { nowMs += ms; } };
}

for (const kind of ["quality", "audio track"]) {
  for (const failures of [1, 3]) {
    test(`${kind} state readiness retries ${failures} times at 250ms with an immediately ready playlist`, async (t) => {
      const f = await stateReadinessViewer(t, { failures });
      const switching = f.start(kind);
      await f.flush();
      for (let i = 0; i < failures; i++) {
        assert.equal(f.viewer.noticeKind, "waiting");
        assert.equal(f.viewer.notice.hidden, false);
        assert.equal(f.attachments.length, 0);
        await f.advance(249);
        assert.equal(f.stateTimes.length, i + 1);
        await f.advance(1);
      }
      await switching;
      await f.flush();
      assert.deepEqual(f.stateTimes, Array.from({ length: failures + 1 }, (_, i) => i * 250));
      assert.deepEqual(f.playlistUrls, [`/stream/${f.viewer.session}/2/index.m3u8`]);
      assert.equal(f.attachments.length, 1);
      assert.ok(f.notices.every((notice) => notice[1] === "waiting"));
      assert.equal(f.viewer.notice.hidden, true);
      assert.deepEqual(f.errors, []);
    });
  }
}

test("state readiness stream_busy keeps the decision's one-second Retry-After", async (t) => {
  const f = await stateReadinessViewer(t, { code: "stream_busy" });
  const switching = f.start();
  await f.flush();
  await f.advance(999);
  assert.deepEqual(f.stateTimes, [0]);
  assert.equal(f.viewer.noticeKind, "waiting");
  await f.advance(1);
  await switching;
  assert.deepEqual(f.stateTimes, [0, 1000]);
  assert.deepEqual(f.errors, []);
});

test("state readiness exhausts the existing switch budget with the existing failure notice", async (t) => {
  const f = await stateReadinessViewer(t, { failures: Infinity });
  f.viewer.generationSwitch.timeoutMs = 625;
  const switching = f.start();
  await f.flush();
  await f.advance(250);
  await f.advance(250);
  await f.advance(125);
  await switching;
  assert.deepEqual(f.stateTimes, [0, 250, 500]);
  assert.equal(f.viewer.noticeKind, "error");
  assert.equal(f.viewer.notice.firstElementChild.textContent, "動画の再生を続けられませんでした。");
  assert.deepEqual(f.errors, []);
  assert.deepEqual(f.playlistUrls, []);
});

test("state readiness checks remaining elapsed budget before another request", async (t) => {
  const f = await stateReadinessViewer(t, { failures: Infinity });
  const switching = f.start();
  await f.flush();
  f.elapse(15000);
  await f.advance(250);
  await switching;
  assert.deepEqual(f.stateTimes, [0]);
  assert.equal(f.viewer.notice.firstElementChild.textContent, "動画の再生を続けられませんでした。");
  assert.deepEqual(f.errors, []);
});

for (const action of ["supersede", "destroy"]) {
  test(`state readiness stops retries on ${action}`, async (t) => {
    const f = await stateReadinessViewer(t, { failures: Infinity });
    const first = f.viewer.switchToCurrentGeneration().catch((error) => {
      f.errors.push(error);
      return false;
    });
    await f.flush();
    if (action === "supersede") {
      // A different session cannot join the pending current-generation request.
      assert.equal(await f.viewer.switchGeneration({ session: 99, generation: 3, url: "/stream/99/3/index.m3u8" }), true);
    } else {
      await f.viewer.destroy();
    }
    assert.equal(await first, false);
    await f.advance(1000);
    assert.deepEqual(f.stateTimes, [0]);
    assert.deepEqual(f.errors, []);
    assert.equal(f.attachments.length, action === "supersede" ? 1 : 0);
  });
}

test("pollState joins the pending state readiness switch for the same generation", async (t) => {
  const f = await stateReadinessViewer(t);
  const switching = f.viewer.switchToCurrentGeneration().catch((error) => {
    f.errors.push(error);
    return false;
  });
  await f.flush();
  const operation = f.viewer.generationSwitch.state.operation;
  const polling = f.viewer.pollState().catch((error) => f.errors.push(error));
  await f.flush();
  assert.strictEqual(f.viewer.generationSwitch.state.operation, operation);
  assert.equal(operation.target.generation, 2);
  await f.advance(250);
  assert.equal(await switching, true);
  await polling;
  assert.equal(f.attachments.length, 1);
  assert.equal(f.playlistUrls.length, 1);
  assert.deepEqual(f.errors, []);
});

for (const failure of [
  { status: 500, code: "internal_error" },
  { status: 404, code: "not_found" },
  { status: 409, code: "stream_generation_mismatch" },
]) {
  test(`state readiness preserves non-waiting ${failure.status} operational errors`, async (t) => {
    const f = await stateReadinessViewer(t, failure);
    await f.start();
    assert.equal(f.viewer.noticeKind, "error");
    assert.equal(f.errors.length, 1);
    await f.advance(1000);
    assert.deepEqual(f.stateTimes, [0]);
    assert.deepEqual(f.attachments, []);
  });
}


async function probeStateReadinessViewer(t, { failures = 1, holdPlaylist = false } = {}) {
  const f = await stateReadinessViewer(t, { failures: 0 });
  let stateFailures = 0;
  let releasePlaylist;
  const playlistGate = holdPlaylist ? new Promise((resolve) => { releasePlaylist = resolve; }) : null;
  t.mock.method(globalThis, "fetch", async (url, options) => {
    assert.equal(options.signal.aborted, false);
    if (String(url).startsWith("/api/video/state")) {
      f.stateTimes.push(performance.now());
      if (f.playlistUrls.length === 0) return jsonResponse(200, f.mediaState);
      if (stateFailures++ < failures) return jsonResponse(503, { error: "stream_not_ready" });
      return jsonResponse(200, { ...f.mediaState, generation: 3 });
    }
    f.playlistUrls.push(url);
    if (url.includes("/2/")) {
      if (playlistGate) await playlistGate;
      return jsonResponse(409, { error: "stream_generation_mismatch" });
    }
    return new Response("#EXTM3U", { status: 200 });
  });
  return { ...f, releasePlaylist };
}

for (const failures of [1, 3]) {
  test(`playlist mismatch state readiness retries ${failures} times without leaking an operational error`, async (t) => {
    const f = await probeStateReadinessViewer(t, { failures });
    const switching = f.start();
    await f.flush();
    for (let i = 0; i < failures; i++) {
      assert.equal(f.viewer.noticeKind, "waiting");
      assert.equal(f.viewer.notice.hidden, false);
      assert.deepEqual(f.errors, []);
      await f.advance(249);
      assert.equal(f.stateTimes.length, i + 2);
      await f.advance(1);
    }
    // The resolver retains its existing 409 playlist retry interval.
    await f.advance(1000);
    await switching;
    await f.flush();
    assert.deepEqual(f.stateTimes, [0, ...Array.from({ length: failures + 1 }, (_, i) => i * 250)]);
    assert.deepEqual(f.playlistUrls, [
      `/stream/${f.viewer.session}/2/index.m3u8`,
      `/stream/${f.viewer.session}/3/index.m3u8`,
    ]);
    assert.deepEqual(f.attachments, [f.playlistUrls[1]]);
    assert.ok(f.notices.every((notice) => notice[1] === "waiting"));
    assert.equal(f.viewer.notice.hidden, true);
    assert.deepEqual(f.errors, []);
  });
}

test("two quality changes during playlist probing share state readiness recovery", async (t) => {
  const f = await probeStateReadinessViewer(t, { holdPlaylist: true });
  const first = f.start();
  await f.flush();
  const operation = f.viewer.generationSwitch.state.operation;
  assert.equal(operation.target.generation, 2);
  const second = f.viewer.setQuality("standard").catch((error) => f.viewer.showOperationalError(error));
  await f.flush();
  assert.equal(f.viewer.quality, "standard");
  assert.strictEqual(f.viewer.generationSwitch.state.operation, operation);
  f.releasePlaylist();
  await f.flush();
  assert.equal(f.viewer.noticeKind, "waiting");
  assert.deepEqual(f.errors, []);
  await f.advance(250);
  await f.advance(1000);
  await Promise.all([first, second]);
  await f.flush();
  assert.deepEqual(f.attachments, [`/stream/${f.viewer.session}/3/index.m3u8`]);
  assert.equal(f.viewer.notice.hidden, true);
  assert.deepEqual(f.errors, []);
});

test("playlist mismatch state readiness returns the existing failure when its wait exhausts the budget", async (t) => {
  const f = await probeStateReadinessViewer(t, { failures: Infinity });
  const switching = f.start();
  await f.flush();
  f.elapse(15000);
  await f.advance(250);
  await switching;
  assert.deepEqual(f.stateTimes, [0, 0]);
  assert.equal(f.viewer.noticeKind, "error");
  assert.equal(f.viewer.notice.firstElementChild.textContent, "動画の再生を続けられませんでした。");
  assert.deepEqual(f.attachments, []);
  assert.deepEqual(f.errors, []);
});

test("requestWithWaiting returns immediately without a notice for a 503 received after budget expiry", async (t) => {
  const f = await stateReadinessViewer(t, { failures: 0 });
  const budget = { startedAtMs: 0, deadlineMs: 625, timeoutMs: 625 };
  let settled = false;
  const request = f.viewer.requestWithWaiting(async () => {
    f.elapse(625);
    throw Object.assign(new Error("late state"), { status: 503, code: "stream_not_ready" });
  }, () => true, { signal: f.viewer.abortController.signal, budget }).then((result) => {
    settled = true;
    return result;
  });
  await f.flush();
  assert.equal(settled, true, "must not schedule even a zero-delay wait after expiry");
  assert.equal(await request, null);
  assert.deepEqual(f.notices, []);
});
