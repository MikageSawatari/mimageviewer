#!/usr/bin/env python3
"""Synthetic release-check and Phase 3b regressions. No App or desktop interaction."""
from __future__ import annotations

import contextlib
import io
import json
import math
import shutil
import subprocess
import sys
import unittest
import uuid
from pathlib import Path

from analyze_perf import analyze_idle_health
from release_check_analysis import (
    REQUIRED_CASES, analyze_case_evidence, analyze_idle_case, analyze_perf_smoke,
    chord_errors, convert_clock_window, finish, load_events_strict, main, release_record, report,
    summarize_suite,
)

PID = 42
OS_START = 1_700_000_000_000


def session() -> dict:
    return {"cat": "session", "kind": "start", "t": 5.251, "pid": PID,
            "wall_unix_ms": OS_START + 12_250, "wall_t": 5.25,
            "session_id": "synthetic-session", "log_delivery_schema": 1,
            "process_start_unix_ms": OS_START}


def seal(events: list[dict]) -> list[dict]:
    """Finish a synthetic saved log with the real shutdown delivery schema."""
    events = [e for e in events if e.get("kind") != "drain_checkpoint"]
    coverage = max(e["t"] for e in events)
    events.append({"cat": "log", "kind": "drain_checkpoint", "t": coverage + .1,
                   "schema": 1, "session_id": "synthetic-session", "pid": PID,
                   "process_start_unix_ms": OS_START, "request_id": "synthetic-shutdown", "purpose": "shutdown",
                   "coverage_t": coverage, "ticket_cutoff": 100, "settled_watermark": 100, "written_watermark": 100,
                   "normal_status": "ready", "perf_status": "ready", "normal_dropped_total": 0,
                   "perf_dropped_total": 0, "diagnostic_dropped_total": 0,
                   "normal_written_bytes": 1000, "perf_written_bytes": 1000})
    return events


def cached_request(key: str, generation: int, request_id: int, *, t: float = 5.6, idx: int = 0) -> list[dict]:
    identity = {"key": key, "items_gen": generation, "request_id": request_id, "idx": idx}
    return [{"cat": "qa", "kind": "request_begin", "t": t - .01, "evaluated_display_px": 374, **identity},
            {"cat": "qa", "kind": "cache_read", "t": t, "from_cache": True,
             "origin": "upgradeable_cache", **identity}]


def folder_loads() -> list[dict]:
    return [{"before_path": "fixture" if i == 0 else f"fixture/folder-{i:04d}",
             "after_path": f"fixture/folder-{i + 1:04d}", "before_generation": 3 + i, "after_generation": 4 + i,
             "start_t": 5.8 + i * .009, "end_t": 5.807 + i * .009} for i in range(256)]


def operations() -> dict:
    return {"pid": PID, "folder_open": {"completed": True},
            "navigation": [{"receipt": True, "before_generation": n + 260, "after_generation": n + 261,
                            "before_path": f"folder{n}", "after_path": f"folder{n + 1}",
                            "start_t": 8.3 + n * .02, "end_t": 8.31 + n * .02} for n in range(5)],
            "search": {"ctrl_g_receipt": True, "text_receipt": True, "completed": True,
                       "expected_hits": ["a", "b"], "actual_hits": ["b", "a"],
                       "start_t": 8.4, "end_t": 8.5, "expected_query": "fixture-query", "actual_query": "fixture-query"},
            "folder_loads": folder_loads(),
            "observation": {"root_hwnd": 123},
            "exit": {"on_exit": True, "flush_complete": True, "process_exited": True, "forced": False},
            "cache": {"mode": "cached", "opens": [{"folder_path": "fixture", "items_gen": 3,
                                                     "target_keys": ["dir::fixture/child"]},
                                                    *[{"folder_path": p["after_path"], "items_gen": p["after_generation"],
                                                       "target_keys": [p["after_path"] + "/image.png"]} for p in folder_loads()],
                                                    *[{"folder_path": f"folder{n}", "items_gen": n + 260,
                                                       "target_keys": [f"folder{n}/image.png"]} for n in range(6)]]},
            "fixture_manifest": {"perf": {mode: {"many_folders": "fixture", "start_folder": "folder0",
                                                     "load_order": [f"fixture/folder-{i:04d}" for i in range(1, 257)],
                                                     "navigation_order": [f"folder{n}" for n in range(6)]}
                                           for mode in ("cached", "uncached")}}}


def metadata() -> dict:
    return {"source": "synthetic", "exe_sha256": "synthetic", "fixture_version": "synthetic",
            "environment": "synthetic", "run_path": "synthetic", "approval_scope": "synthetic",
            "thresholds_version": "synthetic"}


def perf_events(gaps: dict[int, float] | None = None, actions: dict[int, str] | None = None,
                pre_grid_ms: float = .2, frame_count: int = 202) -> list[dict]:
    gaps, actions = gaps or {}, actions or {}
    events, t = [session(), *cached_request("dir::fixture/child", 3, 1)], 6.0
    for n in range(5):
        events.append({"cat": "qa", "kind": "key_materialized", "t": 8.305 + n * .02,
                       "key": "Down", "ctrl": True, "shift": False, "alt": False,
                       "pressed": True, "repeat": False, "target_viewport": "ROOT", "target_hwnd": 123})
    for n in range(6):
        events.extend(cached_request(f"folder{n}/image.png", n + 260, n + 2))
    events.extend([{"cat": "qa", "kind": "key_materialized", "t": 8.42,
                    "key": "G", "ctrl": True, "shift": False, "alt": False,
                    "pressed": True, "repeat": False, "target_viewport": "ROOT", "target_hwnd": 123},
                   {"cat": "qa", "kind": "text", "t": 8.43, "text": "fixture-query", "root_hwnd": 123}])
    for load in folder_loads():
        events.extend(cached_request(load["after_path"] + "/image.png", load["after_generation"],
                                     load["after_generation"] + 1000))
    for n in range(frame_count):
        frame = {"cat": "frame", "kind": "begin", "t": t, "n": n + 1}
        if n:
            frame.update({"prev_update_ms": 1, "prev_update_start_t": previous_t,
                          "prev_update_end_t": previous_t + .001})
        events.extend([frame, {"cat": "ui", "kind": "tail_repaint", "n": n + 1, "t": t + .001,
                               "action": actions.get(n, "request_repaint")},
                       {"cat": "ui", "kind": "pre_grid_breakdown", "n": n + 1,
                        "t": t + .001, "total_ms": pre_grid_ms, "poll_ms": pre_grid_ms}])
        previous_t, t = t, t + gaps.get(n, .005)
    events.append({"cat": "qa", "kind": "on_exit", "case_id": "perf-cached", "t": max(t + 1, 8.6),
                   "flush_complete": True})
    return seal(events)


def frame_time(events: list[dict], n: int) -> float:
    return next(e["t"] for e in events if e.get("cat") == "frame" and e.get("n") == n + 1)


def wait_event(start: float, end: float, **overrides) -> dict:
    return {"cat": "eventloop", "kind": "wait", "t": end,
            "cause": "cancelled", "wait_start_t": start, "wait_end_t": end,
            "requested_resume_t": None, "callback_during_wait": False, **overrides}


def slow_update(events: list[dict], n: int, ms: float, **stages: float) -> None:
    start = frame_time(events, n)
    for e in events:
        if e.get("cat") == "frame" and e.get("n") == n + 2:
            e.update({"prev_update_ms": ms, "prev_update_start_t": start,
                      "prev_update_end_t": start + ms / 1000})
    events.append({"cat": "ui", "kind": "update_breakdown", "n": n + 1, "t": start + ms / 1000,
                   "start_t": start, "end_t": start + ms / 1000, "total_ms": ms, **stages})


def perf(events: list[dict], evidence: dict | None = None) -> dict:
    return analyze_perf_smoke(seal(events), expected_pid=PID, case_id="perf-cached",
                              evidence=operations() if evidence is None else evidence)


@contextlib.contextmanager
def test_directory():
    base = Path(__file__).resolve().parent.parent / "target" / "test-release-check-analysis"
    base.mkdir(parents=True, exist_ok=True)
    path = base / uuid.uuid4().hex
    path.mkdir()
    try:
        yield path
    finally:
        shutil.rmtree(path, ignore_errors=True)


class PerfTests(unittest.TestCase):
    def early_wait_gap(self, gap=.239, delay=345.7085, frame=1):
        events = perf_events({frame - 1: gap}, {frame - 1: "request_repaint_after_idle_upgrade"},
                             frame_count=max(202, frame + 2))
        next(e for e in events if e.get("kind") == "tail_repaint" and e["n"] == frame)["idle_upgrade_delay_ms"] = delay
        # Keep the original cause-only evidence: it must never earn credit.
        next(e for e in events if e.get("kind") == "tail_repaint" and e["n"] == frame + 1)["prev_frame_causes"] = [
            "src\\app.rs:97500 ", "src\\test_script.rs:4701 "]
        start = frame_time(events, frame - 1) + .001
        end = frame_time(events, frame)
        return events, start, end

    def assert_wait_failure(self, events):
        result = perf(events)
        self.assertEqual(result["verdict"], "FAIL", result)
        self.assertEqual(result["metrics"]["gap_categories"], {"unexplained": 1})

    def test_v481_shapes_with_and_without_proven_wait(self):
        for frame, gap, delay in ((1621, .239, 345.7085), (3016, .191, 345.9892)):
            with self.subTest(frame=frame):
                events, start, end = self.early_wait_gap(gap, delay, frame)
                self.assert_wait_failure(events)
                events.append(wait_event(start + .005, end - .001))
                result = perf(events)
                self.assertEqual(result["verdict"], "PASS", result)
                self.assertEqual(result["metrics"]["gap_categories"], {"normal-proven-wait": 1})
                row = result["evidence"]["gaps"][0]
                self.assertAlmostEqual(row["wake_ms"], gap * 1000 - 1)
                self.assertAlmostEqual(row["idle_upgrade_delay_ms"], delay)
                self.assertAlmostEqual(row["credited_wait_ms"], gap * 1000 - 7)
                self.assertAlmostEqual(row["non_wait_ms"], 6)
                self.assertEqual(row["wait_records"], 1)
                self.assertEqual(row["ending_cause"], "cancelled")
                self.assertEqual(result["metrics"]["classifications"]["normal-proven-wait"]["frames"], 1)

    def test_long_paint_then_one_ms_wait_is_not_sleep(self):
        events, start, end = self.early_wait_gap(gap=.240)
        events.append(wait_event(start + .238, end))
        self.assert_wait_failure(events)

    def test_proven_wait_does_not_require_a_runner_or_input_cause(self):
        events, start, end = self.early_wait_gap()
        for event in events:
            if event.get("kind") == "tail_repaint":
                event.pop("prev_frame_causes", None)
        events.append(wait_event(start, end))
        self.assertEqual(perf(events)["verdict"], "PASS")

    def test_busy_time_split_by_short_waits_is_totalled(self):
        events, start, end = self.early_wait_gap()
        events.extend(wait_event(start + i * .04, start + i * .04 + .02) for i in range(5))
        self.assert_wait_failure(events)

    def test_expired_wait_until_and_deadline_clipping(self):
        for deadline_offset in (-.001, 0, .01):
            with self.subTest(deadline_offset=deadline_offset):
                events, start, end = self.early_wait_gap()
                events.append(wait_event(start, end, cause="resume_time_reached",
                                         requested_resume_t=start + deadline_offset))
                self.assert_wait_failure(events)
        # Clipping is required, but a short post-deadline remainder is allowed.
        events, start, end = self.early_wait_gap()
        events.append(wait_event(start, end, cause="resume_time_reached", requested_resume_t=end - .01))
        result = perf(events)
        self.assertEqual(result["verdict"], "PASS", result)
        self.assertAlmostEqual(result["evidence"]["gaps"][0]["non_wait_ms"], 10)

    def test_wait_overlapping_any_update_is_contradictory(self):
        for location in ("previous", "next", "other"):
            with self.subTest(location=location):
                events, start, end = self.early_wait_gap()
                events.append(wait_event(start - (.001 if location == "previous" else 0),
                                         end + (.001 if location == "next" else 0)))
                if location == "other":
                    events.append(wait_event(end + .005, end + .006))
                self.assert_wait_failure(events)

    def test_malformed_null_overlapping_out_of_order_wait_records(self):
        mutations = ({"wait_start_t": None}, {"wait_end_t": None}, {"wait_start_t": "6"},
                     {"wait_start_t": True}, {"wait_end_t": float("nan")},
                     {"requested_resume_t": "bad"}, {"cause": "poll"},
                     {"callback_during_wait": None}, {"callback_during_wait": 0},
                     {"wait_start_t": -1}, {"wait_start_t": 100, "wait_end_t": 99},
                     {"cause": "resume_time_reached", "requested_resume_t": None})
        for mutation in mutations:
            with self.subTest(mutation=mutation):
                events, start, end = self.early_wait_gap()
                events.append(wait_event(start, end, **mutation))
                self.assert_wait_failure(events)
        # Codex review P2: a deadline after the wait end contradicts ResumeTimeReached
        # and must not credit the whole wait; a row cannot be written before the wait
        # ended, and a negative perf time is invalid.
        for name, mutate in (("deadline-after-end", lambda s, e: {"cause": "resume_time_reached",
                                                                     "requested_resume_t": e + .1}),
                             ("row-before-end", lambda s, e: {"t": s}),
                             ("negative-t", lambda s, e: {"t": -1})):
            with self.subTest(contradiction=name):
                events, start, end = self.early_wait_gap()
                events.append(wait_event(start, end, **mutate(start, end)))
                self.assert_wait_failure(events)
        # Codex review r2 P2: the synchronous hook emits a record before the next
        # wait or update can start, and a deadline-bearing Cancelled starts before it.
        events, start, end = self.early_wait_gap()
        events.extend([wait_event(start, start + .1, t=end - .001), wait_event(start + .105, end)])
        self.assert_wait_failure(events)  # next wait began before the previous row was written
        events, start, end = self.early_wait_gap()
        events.append(wait_event(start, end, t=end + .1))
        self.assert_wait_failure(events)  # row written after the next update had started
        events, start, end = self.early_wait_gap()
        events.extend([wait_event(start, end),
                       wait_event(end + .2, end + .201, t=end + .201, requested_resume_t=end + .199)])
        self.assert_wait_failure(events)  # Cancelled that began after its own deadline

    def test_valid_rows_written_within_rounding_still_pass(self):
        events, start, end = self.early_wait_gap()
        # Row t is ms-rounded and may be up to 0.5ms below the true emission time.
        events.extend([wait_event(start, start + .1, t=start + .1 - .0004),
                       wait_event(start + .1001, end, t=end - .0004)])
        self.assertEqual(perf(events)["verdict"], "PASS")

    def test_witness_overlap_check_scales_to_a_full_run(self):
        import time
        events, start, end = self.early_wait_gap()
        events.append(wait_event(start, end))
        base = max(e["t"] for e in events) + 1
        events.extend(wait_event(base + i * .006, base + i * .006 + .004) for i in range(8000))
        began = time.perf_counter()
        perf(events)
        self.assertLess(time.perf_counter() - began, 20)
        for field in ("callback_during_wait", "requested_resume_t", "wait_start_t", "wait_end_t", "cause"):
            with self.subTest(missing=field):
                events, start, end = self.early_wait_gap()
                record = wait_event(start, end)
                del record[field]
                events.append(record)
                self.assert_wait_failure(events)
        for bad in ("overlap", "duplicate", "out-of-order", "malformed-elsewhere", "null-event-time"):
            with self.subTest(bad=bad):
                events, start, end = self.early_wait_gap()
                if bad == "overlap":
                    events.extend([wait_event(start, end - .001), wait_event(end - .002, end)])
                elif bad == "duplicate":
                    events.extend([wait_event(start, end), wait_event(start, end)])
                elif bad == "out-of-order":
                    events.extend([wait_event(start + .1, end), wait_event(start, start + .1)])
                elif bad == "null-event-time":
                    # seal() expects valid timestamps. Add corruption after
                    # sealing so the analyzer, rather than fixture setup,
                    # rejects this stream even though a valid wait precedes it.
                    events = seal([*events, wait_event(start, end)])
                    events.append(wait_event(end + .1, end + .2, t=None))
                    result = analyze_perf_smoke(events, expected_pid=PID, case_id="perf-cached", evidence=operations())
                    self.assertEqual(result["verdict"], "FAIL", result)
                    self.assertEqual(result["metrics"]["gap_categories"], {"unexplained": 1})
                    continue
                else:
                    events.extend([wait_event(start, end), wait_event(end + .1, end + .2, wait_end_t=None)])
                self.assert_wait_failure(events)

    def test_callbacks_and_resize_inline_paint_never_earn_wait_credit(self):
        for inline_paint in (False, True):
            with self.subTest(inline_paint=inline_paint):
                events, start, end = self.early_wait_gap()
                events.append(wait_event(start, end, callback_during_wait=True))
                if inline_paint:
                    # A resize callback can paint without any App update row.
                    events.append({"cat": "eframe", "kind": "inline_paint", "t": start + .1, "ms": 100})
                self.assert_wait_failure(events)

    def test_multiple_waits_clip_to_window_and_keep_ending_cause(self):
        events, start, end = self.early_wait_gap()
        events.extend([wait_event(start, start + .1),
                       wait_event(start + .105, end, cause="resume_time_reached", requested_resume_t=end)])
        result = perf(events)
        self.assertEqual(result["verdict"], "PASS", result)
        gap = result["evidence"]["gaps"][0]
        self.assertEqual(gap["wait_records"], 2)
        self.assertEqual(gap["ending_cause"], "resume_time_reached")
        self.assertAlmostEqual(gap["non_wait_ms"], 5)

    def test_window_uses_next_update_start_not_mid_update_frame_begin(self):
        events, start, end = self.early_wait_gap()
        # Next frame.begin happens 50ms into its update. That busy time cannot
        # be counted as W, nor may a witness cross the actual update start.
        frame3 = next(e for e in events if e.get("cat") == "frame" and e.get("n") == 3)
        frame3.update(prev_update_start_t=end - .05, prev_update_end_t=end + .001, prev_update_ms=51)
        events.append(wait_event(start, end - .05))
        result = perf(events)
        self.assertEqual(result["verdict"], "PASS", result)
        self.assertAlmostEqual(result["evidence"]["gaps"][0]["non_wait_ms"], 0)
        events[-1]["wait_end_t"] = end - .001
        self.assert_wait_failure(events)

    def test_last_frame_window_uses_inner_update_start(self):
        events = perf_events({200: .239}, {200: "request_repaint_after_idle_upgrade"})
        next(e for e in events if e.get("kind") == "tail_repaint" and e["n"] == 201)["idle_upgrade_delay_ms"] = 345.7085
        start, end = frame_time(events, 200) + .001, frame_time(events, 201)
        events.extend([wait_event(start, end), {"cat": "ui", "kind": "update_breakdown", "n": 202,
                      "t": end + .001, "start_t": end, "end_t": end + .001, "total_ms": 1}])
        self.assertEqual(perf(events)["verdict"], "PASS")
        events.pop()
        self.assert_wait_failure(events)

    def test_zero_wait_in_window_and_large_non_sleep_gap_stay_fail(self):
        for wait_inside in (False, True):
            with self.subTest(wait_inside=wait_inside):
                events, _, end = self.early_wait_gap(gap=.160)
                slow_update(events, 0, 80, grid_ms=70)
                frame3 = next(e for e in events if e.get("cat") == "frame" and e.get("n") == 3)
                # frame 1 starts at 6, ends 6.080, W=5ms, frame 2 update=76ms.
                frame3.update(prev_update_start_t=6.085, prev_update_end_t=6.161, prev_update_ms=76)
                events.append(wait_event(6.080, 6.085) if wait_inside else wait_event(5.9, 5.99))
                self.assert_wait_failure(events)

    def test_total_non_wait_20ms_boundary(self):
        for non_wait, expected in ((.020, "PASS"), (.020001, "FAIL")):
            with self.subTest(non_wait=non_wait):
                events, start, end = self.early_wait_gap()
                events.append(wait_event(start + non_wait, end))
                self.assertEqual(perf(events)["verdict"], expected)

    def test_late_wake_is_not_waived_and_on_time_sleep_are_unchanged(self):
        events, start, end = self.early_wait_gap(gap=.4)
        events.append(wait_event(start, end))
        self.assert_wait_failure(events)
        for action, delay, expected in (("request_repaint_after_idle_upgrade", 238, "normal-idle-upgrade-wake"),
                                        ("none", 0, "normal-sleep"), ("request_repaint", 0, "unexplained")):
            events, start, end = self.early_wait_gap()
            tail = next(e for e in events if e.get("kind") == "tail_repaint" and e["n"] == 1)
            tail.update(action=action, idle_upgrade_delay_ms=delay)
            events.append(wait_event(start, end, callback_during_wait=True))
            self.assertEqual(perf(events)["metrics"]["gap_categories"], {expected: 1})

    def test_slow_update_is_not_waived_by_proven_wait(self):
        events, _, end = self.early_wait_gap()
        slow_update(events, 0, 101, grid_ms=100)
        events.append(wait_event(6.101, end))
        self.assert_wait_failure(events)

    def test_proven_wait_release_record_count_and_detail(self):
        events, start, end = self.early_wait_gap()
        events.append(wait_event(start + .005, end - .001))
        result = perf(events)
        text = release_record({"verdict": result["verdict"], "cases": [result]})
        self.assertIn("normal-proven-wait 1件", text)
        self.assertIn("normal-proven-wait: frame 1→2、gap 239.000ms、wake 238.000ms、scheduled delay 345.709ms", text)
        self.assertIn("credited wait 232.000ms、non-wait 6.000ms、wait records 1、ending cause cancelled", text)

    def startup_overlay_gap(self, seconds=.2, frame=1):
        events = perf_events({frame - 1: seconds})
        # Actual startup precedes the first folder_loads interval, unlike the
        # generic fixture whose frame stream starts during the workload.
        for event in events:
            if event.get("cat") in ("frame", "ui"):
                for field in ("t", "prev_update_start_t", "prev_update_end_t"):
                    value = event.get(field)
                    if value is not None:
                        event[field] = value - 1
            if event.get("kind") == "tail_repaint" and event.get("n") == frame:
                event.update(early_return=True, delay_ms=0)
        events = [e for e in events if not (e.get("kind") == "pre_grid_breakdown" and e.get("n") == frame)]
        events.extend([{"cat": "startup", "kind": "first_frame", "t": 5},
                       {"cat": "startup", "kind": "indexer_manager_new", "t": 5.006, "ms": 6}])
        return events

    def test_known_startup_first_frame_is_bounded_and_reported_separately(self):
        for seconds in (.2, .5):
            with self.subTest(seconds=seconds):
                events = self.startup_overlay_gap(seconds)
                result = perf(events)
                self.assertEqual(result["verdict"], "PASS_WITH_WARNINGS", result)
                self.assertEqual(result["metrics"]["gap_categories"], {"known-startup-first-frame": 1})
                self.assertEqual(result["metrics"]["drawn"]["n"], 201)
                self.assertAlmostEqual(result["metrics"]["drawn"]["max_ms"], seconds * 1000)
                self.assertAlmostEqual(result["evidence"]["gaps"][0]["gap_ms"], seconds * 1000)
                text = release_record({"verdict": result["verdict"], "cases": [result]})
                self.assertIn(f"frame 1→2、{seconds * 1000:.3f}ms", text)
                self.assertIn("上限 500.0ms", text)
                self.assertEqual(result, perf(list(reversed(events))))

    def test_startup_first_frame_over_500ms_stays_fail(self):
        result = perf(self.startup_overlay_gap(.500001))
        self.assertEqual(result["verdict"], "FAIL")
        self.assertEqual(result["metrics"]["gap_categories"], {"unexplained": 1})

    def test_startup_first_frame_accepts_one_rounded_ms_after_frame_begin(self):
        # Sub-PC perf-cached 2026-12-24: frame.begin .806 / startup.first_frame .807.
        for first_frame, expected in ((.806, "known-startup-first-frame"), (.807, "known-startup-first-frame"),
                                      (.808, "unexplained")):
            with self.subTest(first_frame=first_frame):
                events = self.startup_overlay_gap(.17)
                for event in events:
                    if event.get("cat") in ("frame", "ui", "startup"):
                        for field in ("t", "prev_update_start_t", "prev_update_end_t"):
                            if event.get(field) is not None:
                                event[field] = round(event[field] - 4.194, 7)
                next(e for e in events if e.get("kind") == "first_frame")["t"] = first_frame
                result = perf(events)
                self.assertEqual(result["verdict"], "FAIL" if expected == "unexplained" else "PASS_WITH_WARNINGS")
                self.assertEqual(result["metrics"]["gap_categories"], {expected: 1})

    def startup_precision_gap(self):
        events = self.startup_overlay_gap(.112)
        for event in events:
            if event.get("cat") in ("frame", "ui", "startup"):
                for field in ("t", "prev_update_start_t", "prev_update_end_t"):
                    if field in event:
                        event[field] -= 4.18
        frame2 = next(e for e in events if e.get("cat") == "frame" and e.get("n") == 2)
        frame2.update(prev_update_end_t=.8235728, prev_update_ms=3.5728)
        init = next(e for e in events if e.get("kind") == "indexer_manager_new")
        init.update(t=.824, ms=3.46, end_t=.8239728)
        return events, init

    def test_startup_first_frame_uses_precise_completion_after_update(self):
        events, _ = self.startup_precision_gap()
        result = perf(events)
        self.assertEqual(result["verdict"], "PASS_WITH_WARNINGS", result)
        self.assertEqual(result["metrics"]["gap_categories"], {"known-startup-first-frame": 1})
        self.assertAlmostEqual(result["evidence"]["gaps"][0]["gap_ms"], 112)
        self.assertEqual(result, perf(list(reversed(events))))

    def test_startup_first_frame_allows_delayed_event_timestamp(self):
        events, init = self.startup_precision_gap()
        init["t"] = .826
        self.assertEqual(init["end_t"], .8239728)
        result = perf(events)
        self.assertEqual(result["verdict"], "PASS_WITH_WARNINGS", result)
        self.assertEqual(result["metrics"]["gap_categories"], {"known-startup-first-frame": 1})

    def test_startup_first_frame_completion_cannot_exceed_event_rounding_range(self):
        for offset, expected in ((.0004999, "known-startup-first-frame"),
                                 (.0005, "known-startup-first-frame"),
                                 (.0005001, "unexplained"), (.001, "unexplained")):
            with self.subTest(offset=offset):
                events, init = self.startup_precision_gap()
                # Rounded t alone would pass the legacy check, so a fallback
                # cannot hide a contradictory precise completion.
                init["t"] = .826
                init["end_t"] = init["t"] + offset
                result = perf(events)
                self.assertEqual(result["verdict"], "FAIL" if expected == "unexplained" else "PASS_WITH_WARNINGS")
                self.assertEqual(result["metrics"]["gap_categories"], {expected: 1})

    def test_startup_first_frame_completion_inside_update_stays_fail(self):
        for end_t in (.8235, .8235728):
            with self.subTest(end_t=end_t):
                events, init = self.startup_precision_gap()
                init["end_t"] = end_t
                result = perf(events)
                self.assertEqual(result["verdict"], "FAIL")
                self.assertEqual(result["metrics"]["gap_categories"], {"unexplained": 1})

    def test_startup_first_frame_legacy_completion_keeps_one_ms_margin(self):
        for completion, expected in ((5.0014, "unexplained"), (5.006, "known-startup-first-frame")):
            with self.subTest(completion=completion):
                events = self.startup_overlay_gap()
                init = next(e for e in events if e.get("kind") == "indexer_manager_new")
                self.assertNotIn("end_t", init)
                init.update(t=completion, ms=(completion - 5) * 1000)
                result = perf(events)
                self.assertEqual(result["verdict"], "FAIL" if expected == "unexplained" else "PASS_WITH_WARNINGS")
                self.assertEqual(result["metrics"]["gap_categories"], {expected: 1})

    def test_startup_first_frame_invalid_precise_completion_cannot_fall_back(self):
        for end_t in (None, "5.006", True, math.nan, math.inf):
            with self.subTest(end_t=end_t):
                events = self.startup_overlay_gap()
                init = next(e for e in events if e.get("kind") == "indexer_manager_new")
                init["end_t"] = end_t
                result = perf(events)
                self.assertEqual(result["verdict"], "FAIL")
                self.assertEqual(result["metrics"]["gap_categories"], {"unexplained": 1})

    def test_startup_first_frame_precise_completion_preserves_init_start_bounds(self):
        # With end_t=.8239728, these starts are respectively before the update
        # tolerance and after update end. Rounded t would put the first inside.
        for ms in (4.99, .1):
            with self.subTest(ms=ms):
                events, init = self.startup_precision_gap()
                init["ms"] = ms
                result = perf(events)
                self.assertEqual(result["verdict"], "FAIL")
                self.assertEqual(result["metrics"]["gap_categories"], {"unexplained": 1})

    def test_startup_early_return_on_later_frame_stays_fail(self):
        result = perf(self.startup_overlay_gap(frame=2))
        self.assertEqual(result["verdict"], "FAIL")
        self.assertEqual(result["metrics"]["gap_categories"], {"unexplained": 1})

    def test_startup_first_frame_cannot_overlap_or_follow_measured_operation(self):
        for start in (4.9, 5.1, 5.2):
            with self.subTest(start=start):
                evidence = operations()
                evidence["folder_loads"][0].update(start_t=start, end_t=5.807)
                self.assertEqual(perf(self.startup_overlay_gap(), evidence)["verdict"], "FAIL")

    def test_startup_first_frame_requires_overlay_and_startup_witnesses(self):
        for mutation in ("ordinary-tail", "delayed-tail", "grid", "missing-startup", "init-already-done",
                         "init-started-later", "init-started-before-first-update"):
            with self.subTest(mutation=mutation):
                events = self.startup_overlay_gap()
                tail = next(e for e in events if e.get("kind") == "tail_repaint" and e.get("n") == 1)
                init = next(e for e in events if e.get("kind") == "indexer_manager_new")
                if mutation == "ordinary-tail":
                    tail["early_return"] = False
                elif mutation == "delayed-tail":
                    tail.update(action="request_repaint_after_observed", delay_ms=16)
                elif mutation == "grid":
                    events.append({"cat": "ui", "kind": "pre_grid_breakdown", "n": 1, "t": 5.001, "total_ms": .2})
                elif mutation == "missing-startup":
                    events.remove(next(e for e in events if e.get("kind") == "first_frame"))
                elif mutation == "init-already-done":
                    init["t"] = 4.999
                elif mutation == "init-started-later":
                    init["ms"] = 1
                else:
                    init["ms"] = 1000
                self.assertEqual(perf(events)["verdict"], "FAIL")

    def test_startup_gap_without_operation_boundary_is_not_waived(self):
        evidence = operations()
        evidence.pop("folder_loads")
        evidence.pop("navigation")
        evidence["search"].pop("start_t")
        result = perf(self.startup_overlay_gap(), evidence)
        self.assertEqual(result["verdict"], "FAIL")
        self.assertEqual(result["metrics"]["gap_categories"], {"unexplained": 1})

    def test_startup_category_does_not_waive_slow_update_or_other_gap(self):
        events = self.startup_overlay_gap()
        slow_update(events, 0, 150, grid_ms=140)
        self.assertEqual(perf(events)["metrics"]["gap_categories"], {"unexplained": 1})
        events = self.startup_overlay_gap()
        # A second stop is ordinary request_repaint even with the known gap.
        for event in events:
            if event.get("cat") in ("frame", "ui") and event.get("n", 0) >= 3:
                for field in ("t", "prev_update_start_t", "prev_update_end_t"):
                    if event.get(field) is not None:
                        event[field] += .2
        result = perf(events)
        self.assertEqual(result["verdict"], "FAIL")
        self.assertEqual(result["metrics"]["gap_categories"], {"known-startup-first-frame": 1, "unexplained": 1})

    def test_slow_update_without_stage_breakdown_remains_environment_note(self):
        events = self.startup_overlay_gap()
        slow_update(events, 3, 150, grid_ms=140)
        events = [e for e in events if not (e.get("kind") == "update_breakdown" and e.get("n") == 4)]
        result = perf(events)
        self.assertEqual(result["verdict"], "SKIPPED", result)
        self.assertIn("slow update 4 lacks stage breakdown", result["environment_errors"])
        text = release_record({"verdict": result["verdict"], "cases": [result]})
        self.assertIn("環境注記: slow update 4 lacks stage breakdown、150.000ms", text)
        self.assertIn("environment_errors: slow update 4 lacks stage breakdown", text)

    def test_complete_natural_drawn_samples_pass(self):
        result = perf(perf_events())
        self.assertEqual(result["verdict"], "PASS", result)
        self.assertEqual(result["metrics"]["drawn"]["n"], 201)
        self.assertEqual(result["evidence"]["ai"]["status"], "AI未実施")

    def test_sleep_is_not_a_drawn_sample_or_hitch_failure(self):
        result = perf(perf_events({0: 16}, {0: "none"}))
        self.assertEqual(result["verdict"], "PASS")
        self.assertEqual(result["metrics"]["drawn"]["n"], 200)
        self.assertEqual(result["metrics"]["gap_categories"], {"normal-sleep": 1})

    def test_scheduled_idle_upgrade_requires_actual_delay(self):
        events = perf_events({0: .501}, {0: "request_repaint_after_idle_upgrade"})
        next(e for e in events if e.get("kind") == "tail_repaint" and e["n"] == 1)["idle_upgrade_delay_ms"] = 500
        self.assertEqual(perf(events)["verdict"], "PASS")
        next(e for e in events if e.get("kind") == "tail_repaint" and e["n"] == 1)["idle_upgrade_delay_ms"] = 20
        self.assertEqual(perf(events)["verdict"], "FAIL")

    def test_v450_tail_none_does_not_discard_578ms_scan_update(self):
        events = perf_events({0: .591}, {0: "none"})
        slow_update(events, 0, 578, startup_and_setup_ms=575)
        events.extend([{"cat": "nav", "kind": "load_folder_begin", "t": 6, "seq": 7},
                       {"cat": "nav", "kind": "lf_scan", "t": 6.572, "seq": 7, "ms": 572,
                        "folders": 522, "pre_scanned": False},
                       {"cat": "nav", "kind": "load_folder_end", "t": 6.578, "seq": 7}])
        result = perf(events)
        self.assertEqual(result["verdict"], "PASS_WITH_WARNINGS", result)
        self.assertEqual(result["metrics"]["gap_categories"], {"known-startup-scan": 1})
        self.assertEqual(result["metrics"]["slow_update_count"], 1)
        self.assertEqual(result["evidence"]["slow_updates"][0]["lf_scan_ms"], 572)
        self.assertEqual(result, perf(list(reversed(events))))

    def test_time_small_or_scan_during_later_operation_is_not_startup_waiver(self):
        events = perf_events({3: .591}, {3: "none"})
        slow_update(events, 3, 578, startup_and_setup_ms=575)
        events.extend([{"cat": "nav", "kind": "load_folder_begin", "t": 5.3, "seq": 1},
                       {"cat": "nav", "kind": "load_folder_end", "t": 5.5, "seq": 1},
                       {"cat": "nav", "kind": "lf_scan", "t": 6.572, "seq": 2, "ms": 572}])
        self.assertEqual(perf(events)["verdict"], "FAIL")

    def test_startup_known_shape_keeps_other_100ms_stage(self):
        events = perf_events({0: .8}, {0: "none"})
        slow_update(events, 0, 750, startup_and_setup_ms=573, grid_ms=150)
        events.extend([{"cat": "nav", "kind": "load_folder_begin", "t": 6, "seq": 7},
                       {"cat": "nav", "kind": "lf_scan", "t": 6.572, "seq": 7, "ms": 572},
                       {"cat": "nav", "kind": "load_folder_end", "t": 6.75, "seq": 7}])
        result = perf(events)
        self.assertEqual(result["verdict"], "FAIL")
        self.assertEqual(result["evidence"]["slow_updates"][0]["categories"], ["known-startup-scan", "unexplained"])

    def test_known_ai_keeps_extra_outer_update_work(self):
        events, evidence = self.ai_shape()
        evidence["first_ai"]["end_t"] = 6.9
        next(e for e in events if e.get("kind") == "first_ai")["end_t"] = 6.9
        next(e for e in events if e.get("cat") == "frame" and e.get("n") == 2).update(
            prev_update_ms=600, prev_update_end_t=6.6)
        result = perf(events, evidence)
        self.assertEqual(result["verdict"], "FAIL")
        self.assertIn({"stage": "outside_inner_update_frame", "ms": 180},
                      result["evidence"]["slow_updates"][0]["other_slow_stages"])

    def ai_shape(self, repeated=False):
        events = perf_events({0: .5, **({1: .5} if repeated else {})},
                             {0: "request_repaint_after_ai_upscale", **({1: "request_repaint_after_ai_upscale"} if repeated else {})})
        slow_update(events, 0, 420, fullscreen_viewport_ms=410)
        if repeated:
            slow_update(events, 1, 420, fullscreen_viewport_ms=410)
        evidence = operations()
        evidence["first_ai"] = {"included": True, "first": True, "started": True,
                                "start_t": 6, "end_t": 6.45, "model": "fixture-model",
                                "backend": "fixture-gpu", "pack": "fixture-pack"}
        events.append({"cat": "qa", "kind": "first_ai", "case_id": "perf-cached", "t": 6.45,
                       **evidence["first_ai"]})
        return events, evidence

    def test_early_return_ai_observed_delay_requires_proof_majority_and_overlap(self):
        events, evidence = self.ai_shape()
        evidence["first_ai"]["start_t"] = 6.01
        next(e for e in events if e.get("kind") == "first_ai")["start_t"] = 6.01
        next(e for e in events if e.get("kind") == "tail_repaint" and e.get("n") == 1).update(
            action="request_repaint_after_observed", early_return=True, delay_ms=16)
        result = perf(events, evidence)
        self.assertEqual(result["verdict"], "PASS_WITH_WARNINGS", result)
        self.assertEqual(result["metrics"]["update_categories"], {"known-first-ai": 1})
        for delay in (None, 0, -1):
            next(e for e in events if e.get("kind") == "tail_repaint" and e.get("n") == 1)["delay_ms"] = delay
            self.assertEqual(perf(events, evidence)["verdict"], "FAIL")
        next(e for e in events if e.get("kind") == "tail_repaint" and e.get("n") == 1)["delay_ms"] = 16
        slow_update(events, 0, 420, fullscreen_viewport_ms=200)
        self.assertEqual(perf(events, evidence)["verdict"], "FAIL")
        slow_update(events, 0, 420, fullscreen_viewport_ms=410)
        evidence["first_ai"]["start_t"] = 6.43
        next(e for e in events if e.get("kind") == "first_ai")["start_t"] = 6.43
        self.assertEqual(perf(events, evidence)["verdict"], "FAIL")
        evidence["first_ai"]["start_t"] = 6.01
        events = [e for e in events if e.get("kind") != "first_ai"]
        self.assertEqual(perf(events, evidence)["verdict"], "FAIL")

    def test_generic_observed_delay_is_not_normal_sleep(self):
        events = perf_events({0: .501}, {0: "request_repaint_after_observed"})
        next(e for e in events if e.get("kind") == "tail_repaint" and e.get("n") == 1).update(
            early_return=True, delay_ms=500)
        self.assertEqual(perf(events)["verdict"], "FAIL")

    def test_initial_ai_warning_requires_explicit_first_operation(self):
        events, evidence = self.ai_shape()
        result = perf(events, evidence)
        self.assertEqual(result["verdict"], "PASS_WITH_WARNINGS")
        self.assertEqual(result["metrics"]["update_categories"], {"known-first-ai": 1})
        evidence["first_ai"]["first"] = False
        self.assertEqual(perf(events, evidence)["verdict"], "FAIL")

    def test_repeated_ai_stop_is_not_initial_ai(self):
        events, evidence = self.ai_shape(True)
        result = perf(events, evidence)
        self.assertEqual(result["verdict"], "FAIL")
        self.assertEqual(result["metrics"]["update_categories"], {"known-first-ai": 1, "unexplained": 1})

    def test_request_repaint_unknown_gap_fails_once_per_frame(self):
        events = perf_events({0: .25})
        slow_update(events, 0, 200, grid_ms=180)
        result = perf(events)
        self.assertEqual(result["verdict"], "FAIL")
        self.assertEqual(result["metrics"]["unexplained_count"], 1)
        self.assertEqual(result["metrics"]["gap_count"], 1)
        self.assertEqual(result["metrics"]["slow_update_count"], 1)

    def test_unknown_delayed_wake_fails(self):
        self.assertEqual(perf(perf_events({0: 1}, {0: "request_repaint_after_unknown"}))["verdict"], "FAIL")

    def test_last_update_uses_inner_measurement_and_reports_outer_absence(self):
        events = perf_events()
        slow_update(events, 201, 200, grid_ms=180)
        result = perf(events)
        self.assertEqual(result["verdict"], "FAIL")
        self.assertFalse(result["evidence"]["slow_updates"][0]["outer_measured"])

    def test_100ms_boundary_is_not_above_threshold(self):
        result = perf(perf_events({0: .1}))
        self.assertEqual(result["verdict"], "PASS")
        self.assertEqual(result["metrics"]["gap_count"], 0)

    def test_exact_16ms_is_excluded_and_ratio_is_warning_only(self):
        result = perf(perf_events({n: .016 for n in range(7)}))
        self.assertEqual(result["verdict"], "PASS_WITH_WARNINGS")
        self.assertEqual(result["metrics"]["drawn"]["below_16ms"], 194)

    def test_p95_raw_boundary_keeps_startup_samples(self):
        self.assertEqual(perf(perf_events(pre_grid_ms=.5))["verdict"], "PASS")
        self.assertEqual(perf(perf_events(pre_grid_ms=.37))["verdict"], "PASS")
        self.assertEqual(perf(perf_events(pre_grid_ms=.5000000000001))["verdict"], "FAIL")
        self.assertEqual(perf(perf_events(pre_grid_ms=.500001))["verdict"], "FAIL")
        events = perf_events()
        samples = [e for e in events if e.get("kind") == "pre_grid_breakdown"]
        for e in samples[:12]:
            e["total_ms"] = 50
        self.assertEqual(perf(events)["verdict"], "FAIL")

    def test_duplicate_pre_grid_samples_cannot_dilute_p95_into_pass(self):
        events = perf_events(pre_grid_ms=.6)
        duplicate = next(e for e in events if e.get("kind") == "pre_grid_breakdown")
        events.extend([{**duplicate, "total_ms": .2} for _ in range(5000)])
        result = perf(events)
        self.assertEqual(result["verdict"], "SKIPPED")
        self.assertEqual(result["metrics"]["pre_grid"]["p95_ms"], .2)
        self.assertTrue(any("duplicate pre_grid" in error for error in result["environment_errors"]))

    def test_missing_tail_breakdown_or_samples_never_pass(self):
        events = perf_events()
        events = [e for e in events if not (e.get("kind") == "tail_repaint" and e["n"] == 1)]
        self.assertEqual(perf(events)["verdict"], "SKIPPED")
        self.assertEqual(perf([e for e in perf_events() if e.get("kind") != "pre_grid_breakdown"])["verdict"], "SKIPPED")
        self.assertEqual(perf([session()])["verdict"], "SKIPPED")

    def test_lost_complete_frame_cannot_hide_in_normal_sleep(self):
        events = perf_events({99: 1}, {99: "none", 100: "none"}, frame_count=203)
        events = [e for e in events if e.get("n") != 101]
        result = perf(events)
        self.assertEqual(result["verdict"], "SKIPPED")
        self.assertEqual(result["metrics"]["drawn"]["n"], 200)
        self.assertTrue(any("nonconsecutive" in error for error in result["environment_errors"]))
        self.assertEqual(result["evidence"]["gaps"][0]["categories"], ["incomplete-evidence"])

    def test_missing_leading_frame_cannot_pass_with_enough_remaining_drawn_samples(self):
        events = [e for e in perf_events() if e.get("n") != 1]
        result = perf(events)
        self.assertEqual(result["verdict"], "SKIPPED")
        self.assertEqual(result["metrics"]["drawn"]["n"], 200)
        self.assertTrue(any("first frame n=1" in error for error in result["environment_errors"]))

    def test_mismatch_dropped_or_missing_operations_never_pass(self):
        events = perf_events()
        events[0]["pid"] = 99
        self.assertEqual(perf(events)["verdict"], "SKIPPED")
        events[0]["pid"] = PID
        events.append({"t": 7, "cat": "log", "kind": "diagnostic_dropped", "count": 1})
        self.assertEqual(perf(events)["verdict"], "SKIPPED")
        self.assertEqual(perf(perf_events(), {})["verdict"], "SKIPPED")

    def test_search_physical_paths_normalize_without_changing_owner_keys(self):
        evidence = operations()
        evidence["search"]["expected_hits"] = ["C:/fixture/Search/a.PNG", "//server/share/b.PNG"]
        evidence["search"]["actual_hits"] = [r"\\?\c:\fixture\search\A.png", r"\\?\UNC\SERVER\SHARE\B.png"]
        self.assertEqual(perf(perf_events(), evidence)["verdict"], "PASS")
        evidence["navigation"][0]["before_path"] = "C:/fixture/a"
        evidence["navigation"][0]["after_path"] = r"\\?\C:\fixture\A"
        self.assertEqual(perf(perf_events(), evidence)["verdict"], "SKIPPED")
        evidence = operations()
        evidence["cache"]["opens"][0]["target_keys"] = ["dir::FIXTURE/child"]
        self.assertEqual(perf(perf_events(), evidence)["verdict"], "SKIPPED")

    def test_recipe_receipt_or_repeat_does_not_prove_exact_chord_delivery(self):
        events = [e for e in perf_events() if e.get("kind") != "key_materialized"]
        self.assertEqual(perf(events)["verdict"], "SKIPPED")
        for field, value in (("ctrl", False), ("repeat", True), ("target_hwnd", 999), ("target_viewport", "OTHER")):
            with self.subTest(field=field):
                events = perf_events()
                next(e for e in events if e.get("kind") == "key_materialized")[field] = value
                self.assertEqual(perf(events)["verdict"], "SKIPPED")

    def test_workload_requires_distinct_folders_changed_generations_and_cache_proof(self):
        self.assertEqual(perf(perf_events())["verdict"], "PASS")
        for field, value in (("after_path", "wrong-folder"), ("after_generation", 3),
                             ("before_path", "wrong-folder"), ("start_t", 9)):
            with self.subTest(field=field):
                evidence = operations()
                evidence["folder_loads"][0][field] = value
                self.assertTrue(any("folder-load" in e for e in perf(perf_events(), evidence)["environment_errors"]))
        evidence = operations()
        evidence["folder_loads"].pop()
        self.assertEqual(perf(perf_events(), evidence)["verdict"], "SKIPPED")
        evidence = operations()
        evidence["fixture_manifest"]["perf"]["cached"]["load_order"][1] = "fixture/folder-0001"
        self.assertEqual(perf(perf_events(), evidence)["verdict"], "SKIPPED")
        events = [e for e in perf_events() if e.get("key") != "fixture/folder-0017/image.png"]
        self.assertEqual(perf(events)["verdict"], "SKIPPED")

    def test_first_frame_outside_update_stall_is_not_waived_by_folder_workload(self):
        result = perf(perf_events(gaps={0: .127}))
        self.assertEqual(result["verdict"], "FAIL")
        self.assertEqual(result["metrics"]["drawn"]["n"], 201)
        self.assertIn("frames [1]", result["failures"][0])

    def test_cached_parent_requires_all_245_runtime_targets_not_105_seed_targets(self):
        events, evidence = perf_events(), operations()
        keys = [f"dir::fixture/folder-{i:04d}" for i in range(1, 246)]
        evidence["cache"]["opens"][0]["target_keys"] = keys
        for i, key in enumerate(keys):
            rows = cached_request(key, 3, 12000 + i)
            if i >= 105:
                rows[1].update(kind="source", from_cache=False, origin="source_generated")
            events.extend(rows)
        result = perf(events, evidence)
        self.assertEqual(result["verdict"], "SKIPPED")
        self.assertTrue(any("cache/source provenance not proven" in e for e in result["environment_errors"]))
        # A later warm read cannot relabel initially generated data as cached.
        for i, key in enumerate(keys[105:]):
            events.extend(cached_request(key, 3, 13000 + i, t=5.8))
        self.assertEqual(perf(events, evidence)["verdict"], "SKIPPED")

    def test_uncached_requires_initial_source_and_pre_open_absence_not_later_no_cache_rule(self):
        events, evidence = perf_events(), operations()
        evidence["cache"]["mode"] = "uncached"
        for opened in evidence["cache"]["opens"]:
            opened["pre_open_absent"] = True
        for index, e in enumerate([e for e in events if e.get("kind") == "cache_read"]):
            e.update(kind="source", from_cache=False, origin="source_generated")
            next(b for b in events if b.get("kind") == "request_begin"
                 and b.get("request_id") == e["request_id"])["t"] = 5.55 + index * .00001
        for e in events:
            if e.get("kind") == "on_exit":
                e["case_id"] = "perf-uncached"
        events.extend(cached_request("dir::fixture/child", 3, 20, t=5.59))
        events = seal(events)
        result = analyze_perf_smoke(events, expected_pid=PID, case_id="perf-uncached", evidence=evidence)
        self.assertEqual(result["verdict"], "PASS")
        evidence["cache"]["opens"][0]["pre_open_absent"] = False
        self.assertEqual(analyze_perf_smoke(events, expected_pid=PID, case_id="perf-uncached", evidence=evidence)["verdict"], "SKIPPED")

    def test_uncached_provenance_requires_registered_begin_origin_and_earliest_request(self):
        def fixture():
            events, evidence = perf_events(), operations()
            evidence["cache"]["mode"] = "uncached"
            for opened in evidence["cache"]["opens"]:
                opened["pre_open_absent"] = True
            for event in events:
                if event.get("kind") == "cache_read":
                    event.update(kind="source", origin="source_generated", from_cache=False)
                elif event.get("kind") == "on_exit":
                    event["case_id"] = "perf-uncached"
            return events, evidence

        for kind, field, value in (("source", "request_id", 999), ("source", "origin", None),
                                   ("request_begin", "request_id", 0), ("request_begin", "idx", 7),
                                   ("request_begin", "t", 5.7)):
            with self.subTest(kind=kind, field=field):
                events, evidence = fixture()
                next(e for e in events if e.get("kind") == kind)[field] = value
                result = analyze_perf_smoke(events, expected_pid=PID, case_id="perf-uncached", evidence=evidence)
                self.assertEqual(result["verdict"], "SKIPPED")
        events, evidence = fixture()
        self.assertEqual(analyze_perf_smoke(events, expected_pid=PID, case_id="perf-uncached",
                                           evidence=evidence)["verdict"], "PASS")
        earlier_cached = cached_request("dir::fixture/child", 3, 100, t=5.57)
        result = analyze_perf_smoke(seal([*events, *earlier_cached]), expected_pid=PID,
                                    case_id="perf-uncached", evidence=evidence)
        self.assertEqual(result["verdict"], "SKIPPED")

    def test_optional_ai_session_has_independent_proof_and_reports_drawn_samples(self):
        events, ai_evidence = self.ai_shape()
        events = [e for e in events if e.get("kind") != "first_ai"]
        evidence = {"pid": PID, "first_ai": ai_evidence["first_ai"], "cache": operations()["cache"],
                    "exit": operations()["exit"]}
        for e in events:
            if e.get("kind") == "on_exit":
                e["case_id"] = "first-ai"
        events.append({"cat": "qa", "kind": "first_ai", "case_id": "first-ai", "t": 6.45,
                       **evidence["first_ai"]})
        events = seal(events)
        result = analyze_perf_smoke(events, expected_pid=PID, case_id="first-ai", evidence=evidence)
        self.assertEqual(result["verdict"], "PASS_WITH_WARNINGS", result)
        self.assertIsNone(result["metrics"]["drawn"]["minimum_samples"])
        sparse = [e for e in events if e.get("n", 0) <= 2]
        self.assertEqual(analyze_perf_smoke(sparse, expected_pid=PID, case_id="first-ai", evidence=evidence)["verdict"], "PASS_WITH_WARNINGS")
        events = [e for e in events if e.get("kind") != "first_ai"]
        self.assertEqual(analyze_perf_smoke(events, expected_pid=PID, case_id="first-ai", evidence=evidence)["verdict"], "FAIL")

    def test_partial_or_wrong_folder_cache_proof_cannot_pass_perf_case(self):
        evidence = operations()
        evidence["cache"]["opens"] = evidence["cache"]["opens"][1:]
        self.assertEqual(perf(perf_events(), evidence)["verdict"], "SKIPPED")
        evidence = operations()
        evidence["cache"]["opens"][0]["folder_path"] = "unrelated-folder"
        self.assertEqual(perf(perf_events(), evidence)["verdict"], "SKIPPED")
        evidence = operations()
        next(o for o in evidence["cache"]["opens"] if o["folder_path"] == "folder3")["items_gen"] += 1
        self.assertEqual(perf(perf_events(), evidence)["verdict"], "SKIPPED")


class TimingBoundaryTests(unittest.TestCase):
    """Exercise timestamp boundaries through release verdicts and input correlation."""

    @staticmethod
    def shift_frames(events, offset):
        for event in events:
            if event.get("cat") in ("frame", "ui", "startup"):
                for field in ("t", "prev_update_start_t", "prev_update_end_t"):
                    if field in event:
                        event[field] = round(event[field] + offset, 7)

    def startup(self, start=.999, end=1.001):
        events = PerfTests().startup_overlay_gap(.170)
        self.shift_frames(events, start - 5)
        frame2 = next(e for e in events if e.get("cat") == "frame" and e.get("n") == 2)
        frame2.update(prev_update_start_t=start, prev_update_end_t=end,
                      prev_update_ms=round((end - start) * 1000, 7))
        init = next(e for e in events if e.get("kind") == "indexer_manager_new")
        init.update(t=round(start + .007, 7), ms=7)
        return events, init

    def assert_startup(self, events, accepted):
        result = perf(events)
        self.assertEqual(result["verdict"], "PASS_WITH_WARNINGS" if accepted else "FAIL", (result["failures"], result["environment_errors"], result["metrics"]["gap_categories"]))
        self.assertEqual(result["metrics"]["gap_categories"],
                         {"known-startup-first-frame" if accepted else "unexplained": 1})

    def test_legacy_completion_strict_one_ms_excess(self):
        # Review reproducer: exactly 1ms must FAIL; 2ms proves pending.
        for completion, accepted in ((1.002, False), (1.003, True)):
            with self.subTest(completion=completion):
                events, init = self.startup()
                self.assertNotIn("end_t", init)
                init.update(t=completion, ms=round((completion - .999) * 1000, 7))
                self.assert_startup(events, accepted)

    def test_first_frame_both_one_ms_bounds(self):
        for side, start, boundary, outside in (("lower", 1.002, 1.001, 1.000),
                                               ("upper", 1.001, 1.002, 1.003)):
            for timestamp, accepted in ((boundary, True), (outside, False)):
                with self.subTest(side=side, timestamp=timestamp):
                    events, _ = self.startup(start, round(start + .002, 7))
                    next(e for e in events if e.get("kind") == "first_frame")["t"] = timestamp
                    self.assert_startup(events, accepted)

    def test_precise_completion_half_ms_rounding_upper_bound(self):
        for end, accepted in ((.8135, True), (.8145, False)):
            with self.subTest(end=end):
                events, init = self.startup(.806, .807)
                init.update(t=.813, end_t=end, ms=round((end - .806) * 1000, 7))
                self.assert_startup(events, accepted)

    def test_startup_tail_both_one_ms_bounds(self):
        for side, start, end, boundary, outside in (
                ("lower", 1.002, 1.004, 1.001, 1.000),
                ("upper", .999, 1.001, 1.002, 1.003)):
            for timestamp, accepted in ((boundary, True), (outside, False)):
                with self.subTest(side=side, timestamp=timestamp):
                    events, _ = self.startup(start, end)
                    next(e for e in events if e.get("kind") == "tail_repaint" and e.get("n") == 1)["t"] = timestamp
                    self.assert_startup(events, accepted)

    def test_reconstructed_init_start_both_bounds(self):
        for side, start, end, completion, duration in (
                ("lower", 1.002, 1.004, 1.009, 8),
                ("upper", .999, 1.001, 1.008, 7)):
            for extra_ms, accepted in ((0, True), (1, False)):
                with self.subTest(side=side, extra_ms=extra_ms):
                    events, init = self.startup(start, end)
                    init.update(t=completion, ms=duration + (extra_ms if side == "lower" else -extra_ms))
                    self.assert_startup(events, accepted)

    def test_key_and_text_both_one_ms_bounds(self):
        for kind in ("Down", "G", "text"):
            for side, start, end, boundary, outside in (
                    ("lower", 1.002, 1.010, 1.001, 1.000),
                    ("upper", .990, 1.001, 1.002, 1.003)):
                for timestamp, accepted in ((boundary, True), (outside, False)):
                    with self.subTest(kind=kind, side=side, timestamp=timestamp):
                        events, evidence = perf_events(), operations()
                        window = evidence["navigation"][0] if kind == "Down" else evidence["search"]
                        window.update(start_t=start, end_t=end)
                        key = "Down" if kind == "Down" else "G"
                        next(e for e in events if e.get("key") == key and e.get("kind") == "key_materialized")["t"] = (start + end) / 2
                        if kind != "Down":
                            next(e for e in events if e.get("kind") == "text")["t"] = (start + end) / 2
                        target = next(e for e in events if e.get("kind") == "text") if kind == "text" else next(
                            e for e in events if e.get("key") == key and e.get("kind") == "key_materialized")
                        target["t"] = timestamp
                        errors = chord_errors(events, evidence)
                        self.assertEqual(not errors, accepted, errors)

    def test_scan_update_and_startup_both_one_ms_bounds(self):
        for owner in ("update", "startup"):
            for side in ("lower", "upper"):
                for extra_ms, accepted in ((0, True), (1, False)):
                    with self.subTest(owner=owner, side=side, extra_ms=extra_ms):
                        start, end = (1.002, 1.202) if side == "lower" else (.801, 1.001)
                        scan_start = 1.001 - extra_ms / 1000 if side == "lower" else .801
                        scan_end = 1.201 if side == "lower" else 1.002 + extra_ms / 1000
                        if owner == "startup":
                            startup_start, startup_end = start, end
                            start, end = (.999, 1.203) if side == "lower" else (.799, 1.003)
                        else:
                            startup_start, startup_end = .5, 2
                        events = perf_events({0: .6}, {0: "none"})
                        self.shift_frames(events, start - 6)
                        slow_update(events, 0, round((end - start) * 1000, 7), startup_and_setup_ms=200)
                        # Exact endpoints isolate the interval comparison from duration reconstruction.
                        next(e for e in events if e.get("cat") == "frame" and e.get("n") == 2)["prev_update_end_t"] = end
                        events.extend([
                            {"cat": "nav", "kind": "load_folder_begin", "t": startup_start, "seq": 7},
                            {"cat": "nav", "kind": "load_folder_end", "t": startup_end, "seq": 7},
                            {"cat": "nav", "kind": "lf_scan", "t": scan_end, "start_t": scan_start,
                             "end_t": scan_end, "ms": round((scan_end - scan_start) * 1000, 7), "seq": 7}])
                        # The scan remains the majority of the enclosing update.
                        result = perf(events)
                        self.assertEqual(result["verdict"], "PASS_WITH_WARNINGS" if accepted else "FAIL", (result["failures"], result["environment_errors"], result["metrics"]["gap_categories"]))
                        self.assertEqual(result["metrics"]["update_categories"],
                                         {"known-startup-scan" if accepted else "unexplained": 1})

    def test_known_scan_outside_update_100ms_bound(self):
        for gap, accepted in ((.301, True), (.302, False)):
            with self.subTest(gap=gap):
                events = perf_events({0: gap})
                slow_update(events, 0, 201, startup_and_setup_ms=201)
                events.extend([
                    {"cat": "nav", "kind": "load_folder_begin", "t": 6, "seq": 7},
                    {"cat": "nav", "kind": "lf_scan", "t": 6.201, "start_t": 6, "end_t": 6.201, "ms": 201, "seq": 7},
                    {"cat": "nav", "kind": "load_folder_end", "t": 6.201, "seq": 7}])
                result = perf(events)
                self.assertEqual(result["verdict"], "PASS_WITH_WARNINGS" if accepted else "FAIL", (result["failures"], result["environment_errors"], result["metrics"]["gap_categories"]))
                self.assertEqual(result["evidence"]["gaps"][0]["categories"],
                                 ["known-startup-scan"] if accepted else ["known-startup-scan", "unexplained"])

    def test_early_wake_strict_20ms_boundary_with_proven_wait(self):
        for delay, expected in ((131, "normal-idle-upgrade-wake"), (132, "normal-proven-wait")):
            with self.subTest(delay=delay):
                events, start, end = PerfTests().early_wait_gap(.112, delay)
                events.append(wait_event(start, end))
                result = perf(events)
                self.assertEqual(result["verdict"], "PASS")
                self.assertEqual(result["metrics"]["gap_categories"], {expected: 1})

    def test_scheduled_wake_both_20ms_bounds(self):
        for gap, delay, direction in ((.113, 92, -1), (.112, 131, 1)):
            for extra_ms, accepted in ((0, True), (1, False)):
                with self.subTest(gap=gap, extra_ms=extra_ms):
                    events, _, _ = PerfTests().early_wait_gap(gap, delay + direction * extra_ms)
                    result = perf(events)
                    self.assertEqual(result["verdict"], "PASS" if accepted else "FAIL", (result["failures"], result["environment_errors"], result["metrics"]["gap_categories"]))
                    self.assertEqual(result["metrics"]["gap_categories"],
                                     {"normal-idle-upgrade-wake" if accepted else "unexplained": 1})


class ClockTests(unittest.TestCase):
    def sampler(self):
        return {"expected_pid": PID, "measure_start_unix_ms": OS_START + 17_000,
                "measure_end_unix_ms": OS_START + 32_000, "wall_seconds": 15,
                "sleep_start_unix_ms": OS_START + 16_000, "sleep_end_unix_ms": OS_START + 33_000}

    def test_nonzero_creation_offset_and_wall_t_window(self):
        result = convert_clock_window([session()], self.sampler(), PID)
        self.assertEqual(result["verdict"], "PASS")
        clock = result["evidence"]["clock"]
        self.assertEqual((clock["start_t"], clock["end_t"]), (10, 25))
        events = [session(), {"t": 8, "cat": "ui", "kind": "tail_repaint", "n": 0, "action": "none"},
                  {"t": 11, "cat": "thumb", "kind": "enqueue", "key": "work-a"},
                  {"t": 24, "cat": "thumb", "kind": "enqueue", "key": "work-b"},
                  {"t": 26, "cat": "input", "kind": "exit"}]
        idle = analyze_idle_health(events, clock["start_t"], clock["end_t"], expected_pid=PID, allow_sleeping_window=True)
        self.assertEqual(idle["metrics"]["input_events"], 0)
        self.assertEqual(idle["metrics"]["events"], 2)
        wrong = analyze_idle_health(events, 17, 32, expected_pid=PID, allow_sleeping_window=True)
        self.assertEqual(wrong["metrics"]["input_events"], 1)

    def test_missing_anchor_no_fallback_to_os_creation_or_session_t(self):
        event = session()
        del event["wall_t"]
        self.assertEqual(convert_clock_window([event], self.sampler(), PID)["verdict"], "SKIPPED")

    def test_noncontainment_clock_change_reversal_or_mismatch_rejected(self):
        for field, value in (("sleep_start_unix_ms", OS_START + 18_000),
                             ("wall_seconds", 14), ("measure_end_unix_ms", OS_START + 16_000)):
            with self.subTest(field=field):
                sampler = self.sampler()
                sampler[field] = value
                self.assertEqual(convert_clock_window([session()], sampler, PID)["verdict"], "SKIPPED")
        self.assertEqual(convert_clock_window([session()], self.sampler(), 99)["verdict"], "SKIPPED")


class EvidenceTests(unittest.TestCase):
    def tray(self, completed=False):
        case = "tray-close-after-loading" if completed else "tray-close-while-loading"
        target = {"key": "dir::fixture/child", "idx": 7, "items_gen": 3,
                  "catalog_absent": True, "cache_map_absent": True}
        common = {"cat": "qa", "case_id": case, "close_sequence": 1, "items_gen": 3,
                  "folder_path": "fixture", "loading_complete": completed, "targets": [target],
                  "cache_check_unix_ms": OS_START + 14_900}
        req = {"key": target["key"], "idx": 7, "items_gen": 3, "request_id": 10, "input_seq": 1}
        events = [session(), {**common, "kind": "close_accept", "t": 8},
                  {**common, "kind": "tray_hide", "t": 8.1, "window_visible": False},
                  {"cat": "qa", "kind": "request_begin", "case_id": case, "t": 8.2,
                   "evaluated_display_px": 374, **req},
                  {"cat": "qa", "kind": "source", "case_id": case, "t": 8.3, **req,
                   "should_save": False, "force_cache": False, "from_cache": False, "origin": "source_generated"},
                  {"cat": "qa", "kind": "finalized", "case_id": case, "t": 8.4, **req,
                   "close_sequence": 1, "image_backlog_contains_request": True, "window_visible": False},
                  {"cat": "qa", "kind": "on_exit", "case_id": case, "t": 34, "flush_complete": True}]
        evidence = {"case_id": case, "pid": PID, "exit": {"process_exited": True, "forced": False}}
        return seal(events), evidence

    def test_both_tray_cases_independently_require_complete_proof(self):
        for completed in (False, True):
            events, evidence = self.tray(completed)
            self.assertEqual(analyze_case_evidence(events, evidence, PID, setup_deadline_t=10)["verdict"], "PASS")
            events[1]["loading_complete"] = not completed
            self.assertEqual(analyze_case_evidence(events, evidence, PID, setup_deadline_t=10)["verdict"], "SKIPPED")

    def test_cache_hit_pre_hide_source_save_or_no_backlog_is_not_reproduction(self):
        for kind, field, value in (("source", "from_cache", True), ("request_begin", "t", 7),
                                   ("source", "should_save", True),
                                   ("finalized", "image_backlog_contains_request", False),
                                   ("finalized", "request_id", 11)):
            with self.subTest(field=field):
                events, evidence = self.tray()
                next(e for e in events if e["kind"] == kind)[field] = value
                self.assertEqual(analyze_case_evidence(events, evidence, PID, setup_deadline_t=10)["verdict"], "SKIPPED")

    def test_same_seq_does_not_prove_same_request(self):
        events, evidence = self.tray()
        for e in events:
            if e.get("cat") == "qa":
                e.pop("request_id", None)
        self.assertEqual(analyze_case_evidence(events, evidence, PID, setup_deadline_t=10)["verdict"], "SKIPPED")

    def test_tray_canonical_identity_origin_and_explicit_save_fields_are_required(self):
        for completed in (False, True):
            for kind, field, value in (
                ("request_begin", "request_id", True), ("request_begin", "request_id", 1 << 64),
                ("request_begin", "request_id", 0), ("request_begin", "request_id", "10"),
                ("request_begin", "evaluated_display_px", None), ("request_begin", "idx", 8),
                ("request_begin", "items_gen", 4), ("request_begin", "key", "other"),
                ("source", "request_id", 11), ("source", "origin", "upgradeable_cache"),
                ("source", "origin", "source_intrinsic"),
                ("source", "origin", None), ("source", "should_save", None),
                ("source", "force_cache", None), ("source", "force_cache", True),
                ("finalized", "request_id", 11), ("finalized", "idx", True),
                ("tray_hide", "window_visible", True),
            ):
                with self.subTest(completed=completed, kind=kind, field=field, value=value):
                    events, evidence = self.tray(completed)
                    next(e for e in events if e.get("kind") == kind)[field] = value
                    result = analyze_case_evidence(events, evidence, PID, setup_deadline_t=10)
                    self.assertEqual(result["verdict"], "SKIPPED")
                    self.assertEqual(result["evidence"].get("tray", {}).get("valid_targets", []), [])

    def test_tray_uint64_boundary_and_other_id_save_do_not_change_this_request(self):
        for completed in (False, True):
            events, evidence = self.tray(completed)
            for event in events:
                if event.get("cat") == "qa" and "request_id" in event:
                    event["request_id"] = (1 << 64) - 1
            other_source = {**next(e for e in events if e.get("kind") == "source"),
                            "request_id": 11, "should_save": True}
            other_begin = {**next(e for e in events if e.get("kind") == "request_begin"), "request_id": 11}
            events = seal([*events, other_begin, other_source])
            result = analyze_case_evidence(events, evidence, PID, setup_deadline_t=10)
            self.assertEqual(result["verdict"], "PASS", result)
            self.assertEqual(result["evidence"]["tray"]["valid_targets"][0]["request_id"], (1 << 64) - 1)

    def test_tray_boolean_sequence_and_target_generation_do_not_alias_uint_one(self):
        for completed in (False, True):
            for kind, field in (("close_accept", "close_sequence"), ("tray_hide", "close_sequence"),
                                ("finalized", "close_sequence"), ("tray_hide", "target_items_gen")):
                with self.subTest(completed=completed, kind=kind, field=field):
                    events, evidence = self.tray(completed)
                    for event in events:
                        if "items_gen" in event:
                            event["items_gen"] = 1
                        for target in event.get("targets", []):
                            target["items_gen"] = 1
                    events = json.loads(json.dumps(events))
                    self.assertEqual(analyze_case_evidence(events, evidence, PID,
                                                         setup_deadline_t=10)["verdict"], "PASS")
                    event = next(e for e in events if e.get("kind") == kind)
                    if field == "target_items_gen":
                        event["targets"][0]["items_gen"] = True
                    else:
                        event[field] = True
                    self.assertEqual(analyze_case_evidence(events, evidence, PID,
                                                         setup_deadline_t=10)["verdict"], "SKIPPED")

    def test_tray_lifecycle_order_not_jsonl_row_order_and_duplicate_begin_is_ambiguous(self):
        events, evidence = self.tray()
        # The writer need not order producers by timestamp, but shutdown proof is last.
        reordered = list(reversed(events[:-1])) + events[-1:]
        self.assertEqual(analyze_case_evidence(reordered, evidence, PID, setup_deadline_t=10)["verdict"], "PASS")
        for kind, timestamp in (("request_begin", 8.35), ("source", 8.45), ("finalized", 8.25)):
            with self.subTest(kind=kind):
                events, evidence = self.tray()
                next(e for e in events if e.get("kind") == kind)["t"] = timestamp
                self.assertEqual(analyze_case_evidence(events, evidence, PID, setup_deadline_t=10)["verdict"], "SKIPPED")
        events, evidence = self.tray()
        duplicate = dict(next(e for e in events if e.get("kind") == "request_begin"))
        self.assertEqual(analyze_case_evidence(seal([*events, duplicate]), evidence, PID,
                                             setup_deadline_t=10)["verdict"], "SKIPPED")

    def test_tray_cache_absence_clock_requires_same_anchor_and_pre_close_proof(self):
        events, evidence = self.tray()
        result = analyze_case_evidence(events, evidence, PID, setup_deadline_t=10)
        self.assertAlmostEqual(result["evidence"]["tray"]["cache_check_t"], 7.9)
        for field, value in (("cache_check_unix_ms", None), ("cache_check_unix_ms", OS_START + 15_100),
                             ("cache_check_unix_ms", OS_START + 17_001), ("cache_check_unix_ms", OS_START + 6_999)):
            with self.subTest(value=value):
                events, evidence = self.tray()
                for event in events:
                    if event.get("kind") in ("close_accept", "tray_hide"):
                        event[field] = value
                result = analyze_case_evidence(events, evidence, PID, setup_deadline_t=10)
                self.assertEqual(result["verdict"], "SKIPPED")
        events, evidence = self.tray()
        next(e for e in events if e.get("kind") == "tray_hide")["cache_check_unix_ms"] += 1
        self.assertEqual(analyze_case_evidence(events, evidence, PID, setup_deadline_t=10)["verdict"], "SKIPPED")
        events, evidence = self.tray()
        events[0].pop("wall_t")
        self.assertEqual(analyze_case_evidence(events, evidence, PID, setup_deadline_t=10)["verdict"], "SKIPPED")

    def test_seed_recipe_or_script_exit_zero_does_not_prove_normal_exit(self):
        events, evidence = self.tray()
        evidence.update(seed_kind="video-pin", target_key="dir::fixture/child", copied_after_process_exit=True)
        self.assertEqual(analyze_case_evidence(events, evidence, PID, setup_deadline_t=10)["verdict"], "SKIPPED")
        evidence["exit"]["forced"] = True
        self.assertEqual(analyze_case_evidence(events, evidence, PID, setup_deadline_t=10)["verdict"], "SKIPPED")

    def test_standalone_tray_requires_measurement_start_deadline(self):
        for completed in (False, True):
            events, evidence = self.tray(completed)
            for deadline in (None, -1, float("nan"), True):
                with self.subTest(completed=completed, deadline=deadline):
                    result = analyze_case_evidence(events, evidence, PID, setup_deadline_t=deadline)
                    self.assertEqual(result["verdict"], "SKIPPED")
                    self.assertIn("tray converted measurement-start setup deadline missing/invalid",
                                  result["environment_errors"])

    def test_every_tray_setup_witness_must_exist_by_start_including_save_decision(self):
        for completed in (False, True):
            for kind in ("close_accept", "tray_hide", "request_begin", "source", "finalized"):
                with self.subTest(completed=completed, kind=kind):
                    events, evidence = self.tray(completed)
                    next(e for e in events if e.get("kind") == kind)["t"] = math.nextafter(10, math.inf)
                    result = analyze_case_evidence(events, evidence, PID, setup_deadline_t=10)
                    self.assertEqual(result["verdict"], "SKIPPED")
            events, evidence = self.tray(completed)
            source = next(e for e in events if e.get("kind") == "source")
            source.pop("should_save")
            next(e for e in events if e.get("kind") == "finalized")["t"] = 10
            load = {**source, "cat": "thumb", "kind": "load_phases", "t": 10,
                    "total_ms": 50, "should_save": False, "force_cache": False}
            events.append(load)
            self.assertEqual(analyze_case_evidence(seal(events), evidence, PID, setup_deadline_t=10)["verdict"], "SKIPPED")
            load["t"] = math.nextafter(10, math.inf)
            self.assertEqual(analyze_case_evidence(events, evidence, PID, setup_deadline_t=10)["verdict"], "SKIPPED")

    def test_combined_seed_preparation_does_not_invent_cache_reread(self):
        case = "seed-profile"
        events = [session(), {"cat": "qa", "kind": "seed", "case_id": case, "t": 6,
                              "seed_kind": "cache", "normal_producer": True, "saved_cache": True,
                              "targets": [f"dir::{Path('fixture/child/pin.mp4').parent}"]},
                  {"cat": "qa", "kind": "seed", "case_id": case, "t": 7,
                   "seed_kind": "video-pin", "normal_producer": True, "pin_saved": True,
                   "key": "fixture/child/pin.mp4"},
                  {"cat": "qa", "kind": "seed", "case_id": case, "t": 8,
                   "seed_kind": "search", "normal_producer": True},
                  {"cat": "index", "kind": "initial_scan_settled", "t": 9},
                  {"cat": "qa", "kind": "on_exit", "case_id": case, "t": 10, "flush_complete": True}]
        evidence = {"case_id": case, "pid": PID, "seed_phase": "preparation",
                    "seed_kinds": ["cache", "video-pin", "search"], "copied_after_process_exit": True,
                    "search": {"completed": True, "expected_hits": ["a"], "actual_hits": ["a"]},
                    "exit": {"process_exited": True, "forced": False}}
        self.assertEqual(analyze_case_evidence(seal(events), evidence, PID)["verdict"], "PASS")
        evidence["seed_phase"] = "reload"
        self.assertEqual(analyze_case_evidence(events, evidence, PID)["verdict"], "SKIPPED")


    def test_perf_seed_requires_durable_save_for_every_intended_folder(self):
        case = "seed-perf-cached"
        events = [session(), {"cat": "qa", "kind": "seed", "case_id": case, "t": 6,
                             "seed_kind": "cache", "normal_producer": True, "saved_cache": True,
                             "folder_path": "fixture/cached", "targets": ["dir::fixture/cached/child"]},
                  {"cat": "qa", "kind": "on_exit", "case_id": case, "t": 7, "flush_complete": True}]
        evidence = {"case_id": case, "pid": PID, "seed_phase": "preparation", "seed_kinds": ["cache"],
                    "seed_cache_paths": ["fixture/cached"], "copied_after_process_exit": True,
                    "exit": {"process_exited": True, "forced": False}}
        self.assertEqual(analyze_case_evidence(seal(events), evidence, PID)["verdict"], "PASS")
        evidence["seed_cache_paths"].append("fixture/cached/child")
        self.assertEqual(analyze_case_evidence(seal(events), evidence, PID)["verdict"], "SKIPPED")


class IdleTests(unittest.TestCase):
    def test_idle_failure_kinds_preserve_verdict_and_reject_invalid_measurements(self):
        for scenario in ("input", "input-and-performance", "missing-frame", "missing-tail", "performance", "cpu"):
            with self.subTest(scenario=scenario):
                events, sampler, evidence, thresholds = self.setup_case()
                if scenario in ("input", "input-and-performance"):
                    events.append({"cat": "input", "kind": "key", "t": 12})
                if scenario in ("performance", "input-and-performance"):
                    for i in range(480):
                        t = 10.01 + i / 32
                        events.extend([{"cat": "frame", "kind": "begin", "t": t, "n": i + 2},
                                       {"cat": "ui", "kind": "tail_repaint", "t": t, "n": i + 2,
                                        "reasons": ["fs_viewport_cleanup"], "action": "request_repaint"}])
                if scenario.startswith("missing-"):
                    kind = "begin" if scenario == "missing-frame" else "tail_repaint"
                    events = [e for e in events if e.get("kind") != kind]
                if scenario == "cpu":
                    sampler["cpu_core_ratio"] = .2
                result = analyze_idle_case(seal(events), sampler, evidence, thresholds, PID)
                self.assertEqual((result["verdict"], result["exit_code"]), ("FAIL", 1))
                self.assertEqual(len(result["failure_kinds"]), len(result["failures"]))
                if scenario in ("performance", "cpu"):
                    self.assertEqual(set(result["failure_kinds"]), {"performance"})
                else:
                    self.assertIn("measurement", result["failure_kinds"])
                if scenario == "input-and-performance":
                    self.assertIn("performance", result["failure_kinds"])

    def test_multiwindow_regression_and_exact_foreground(self):
        for case in ("multiwindow-image-foreground", "multiwindow-list-foreground"):
            for spinning in (False, True):
                with self.subTest(case=case, spinning=spinning):
                    events, sampler, evidence, thresholds = self.setup_case()
                    evidence["case_id"] = sampler["case_id"] = case
                    next(e for e in events if e.get("kind") == "on_exit")["case_id"] = case
                    evidence["multiwindow"] = {}
                    sampler["multiwindow"] = {}
                    for role, hwnd in (("root", 123), ("image", 456)):
                        viewport = "ROOT" if role == "root" else "detached-1"
                        evidence["multiwindow"][role] = {"role": "root" if role == "root" else "detached",
                            "hwnd": f"0x{hwnd:x}", "viewport": viewport, "host_ready": True}
                        sampler["multiwindow"][role] = {"pid": PID, "hwnd": hwnd, "viewport": viewport}
                    foreground = 456 if case == "multiwindow-image-foreground" else 123
                    for sample in sampler["window_samples"]:
                        sample.update(foreground_hwnd=foreground, total=2, visible=2,
                            multiwindow={role: {"root_pid": PID, "root_hwnd": hwnd, "root_alive": True,
                                "root_visible": True, "root_minimized": False, "root_hung": False}
                                for role, hwnd in (("root", 123), ("image", 456))})
                    if spinning:
                        for i in range(480):
                            t = 10.01 + i / 32
                            events.extend([{"cat": "frame", "kind": "begin", "t": t, "n": i + 2},
                                           {"cat": "ui", "kind": "tail_repaint", "t": t, "n": i + 2,
                                            "action": "request_repaint", "reasons": ["fs_viewport_cleanup"]}])
                    result = analyze_idle_case(seal(events), sampler, evidence, thresholds, PID)
                    self.assertEqual(result["verdict"], "FAIL" if spinning else "PASS_WITH_WARNINGS", result)
                    self.assertEqual(result["metrics"]["idle"]["frames"], 480 if spinning else 0)
                    self.assertEqual(result["metrics"]["tail_repaint_reason_counts"],
                                     {"fs_viewport_cleanup": 480} if spinning else {})
                    self.assertEqual(result["evidence"]["multiwindow"], sampler["multiwindow"])
                    sampler["window_samples"][0]["foreground_hwnd"] = 123 if foreground == 456 else 456
                    wrong = analyze_idle_case(seal(events), sampler, evidence, thresholds, PID)
                    self.assertEqual(wrong["verdict"], "FAIL" if spinning else "SKIPPED", wrong)
                    sampler["window_samples"][0]["foreground_hwnd"] = foreground
                    sampler["window_samples"][-1]["multiwindow"]["image"]["root_alive"] = False
                    missing = analyze_idle_case(seal(events), sampler, evidence, thresholds, PID)
                    self.assertEqual(missing["verdict"], "FAIL" if spinning else "SKIPPED", missing)
                    for sample in sampler["window_samples"]:
                        sample["multiwindow"]["image"]["root_alive"] = False
                    missing = analyze_idle_case(seal(events), sampler, evidence, thresholds, PID)
                    self.assertEqual(missing["environment_errors"].count("multiwindow image lifetime not proven"), 1)
                    for invalid in (None, [], 1, "bad", {"image": None, "root": []}):
                        sampler["multiwindow"] = invalid
                        evidence["multiwindow"] = invalid
                        for sample in sampler["window_samples"]:
                            sample["multiwindow"] = invalid
                        invalid_result = analyze_idle_case(seal(events), sampler, evidence, thresholds, PID)
                        self.assertEqual(invalid_result["exit_code"], 1 if spinning else 2)
                        for role in ("root", "image"):
                            self.assertEqual(invalid_result["environment_errors"].count(f"multiwindow {role} lifetime not proven"), 1)

    def test_multiwindow_recipe_uses_published_detached_schema_before_pause(self):
        import re
        root = Path(__file__).resolve().parents[1]
        recipe = (root / "scripts/ui-smoke/release-checks.rhai").read_text(encoding="utf-8")
        helpers = recipe[recipe.index("fn multiwindow_ready"):recipe.index("// Win32 canonical")]
        schema = (root / "src/test_script.rs").read_text(encoding="utf-8")
        schema += (root / "src/test_script/observation.rs").read_text(encoding="utf-8")
        for name in re.findall(r"\b(?:w|paint|host|s)\.([a-z_]+)", helpers):
            self.assertIn(f'"{name}"', schema, name)
        self.assertNotRegex(helpers, r"\bw\.(draw|pages)\b")
        compact = " ".join(helpers.split())
        for expression in (
            'if w.role == "detached" { images += 1;',
            'if !w.host_ready || w.media_kind != "image" || !w.page_ready || w.page_index != 0 || w.blockers.len() != 0 { return false; }',
            'if paint.context_serial == w.context_serial && paint.items_generation == w.items_generation && paint.page_index == w.page_index && paint.item_identity == w.item_identity && (paint.final_composite_complete || paint.source == "full_or_processed") { painted = true; }',
            'if !painted { return false; }', 'images == 1',
            'if w.role == role && w.host_ready',
            'if host.role == role && host.hwnd == w.hwnd && host.foreground_hwnd == w.hwnd { return true; }',
        ):
            self.assertIn(expression, compact)
        for name in ("paints", "page_ready", "page_index", "context_serial", "items_generation",
                     "item_identity", "final_composite_complete", "foreground_hwnd"):
            self.assertIn(f".{name}", helpers)
        prepare = recipe[recipe.index('if CASE_ID.starts_with("multiwindow-")'):recipe.index("release_check_pause(CASE_DIRECTORY")]
        self.assertIn('run_action("GridMoveFirst")', prepare)
        self.assertIn('s.focused && multiwindow_foreground(s, "root")', prepare)
        self.assertIn('multiwindow_foreground(s, "detached")', prepare)

    def test_runner_fixture_and_analyzer_case_inventory_match(self):
        import re
        root = Path(__file__).parent
        runner = (root / "ui-smoke/release-checks/Run.ps1").read_text(encoding="utf-8")
        ids = re.search(r"\$caseIds=@\(([^\n]+)\)", runner).group(1)
        self.assertEqual(tuple(re.findall(r"'([^']+)'", ids)), REQUIRED_CASES)
        sys.path.insert(0, str(root / "ui-smoke"))
        from generate_release_checks_fixture import CASE_PATHS
        self.assertEqual(tuple(CASE_PATHS), REQUIRED_CASES)
        cases = [finish(report(case)) for case in REQUIRED_CASES]
        md = release_record(summarize_suite(cases, metadata()))
        for case in REQUIRED_CASES:
            self.assertIn(f"**{case}**", md)

    def setup_case(self):
        case = "static-foreground"
        events = [session(), {"cat": "frame", "kind": "begin", "t": 8, "n": 1},
                  {"cat": "ui", "kind": "tail_repaint", "t": 8, "n": 1, "action": "none"},
                  *cached_request("dir::fixture/child", 3, 1, t=8),
                  {"cat": "qa", "kind": "on_exit", "case_id": case, "t": 34, "flush_complete": True}]
        sampler = ClockTests().sampler()
        sampler.update(case_id=case, cpu_core_ratio=.01, app_log_growth_bytes=0, perf_log_growth_bytes=0,
                       index_scan_wait="settled", identity_evidence="command_line", portable_identity_verified=True,
                       process_alive_start=True, process_alive_end=True, root_hwnd=123,
                       window_samples=[{"unix_ms": OS_START + n * 1000, "foreground_pid": PID,
                                        "foreground_hwnd": 123, "total": 1, "visible": 1} for n in range(17, 33)])
        evidence = {"case_id": case, "pid": PID, "exit": {"process_exited": True, "forced": False},
                    "cache": operations()["cache"], "requested_px": 374}
        thresholds = json.loads(Path(__file__).with_name("idle_health_thresholds.json").read_text(encoding="utf-8"))
        return seal(events), sampler, evidence, thresholds

    def test_sleeping_window_requires_external_identity_and_full_foreground_lifetime(self):
        events, sampler, evidence, thresholds = self.setup_case()
        self.assertEqual(analyze_idle_case(events, sampler, evidence, thresholds, PID)["verdict"], "PASS_WITH_WARNINGS")
        sampler["window_samples"][7]["foreground_pid"] = 99
        self.assertEqual(analyze_idle_case(events, sampler, evidence, thresholds, PID)["verdict"], "SKIPPED")

    def test_lifetime_gap_diagnostic_does_not_relax_coverage(self):
        for gap, expected in ((1100, "PASS_WITH_WARNINGS"), (1101, "SKIPPED"),
                              (1367, "SKIPPED")):
            with self.subTest(gap=gap):
                events, sampler, evidence, thresholds = self.setup_case()
                sampler["window_samples"][1]["unix_ms"] = sampler["window_samples"][0]["unix_ms"] + gap
                result = analyze_idle_case(events, sampler, evidence, thresholds, PID)
                self.assertEqual(result["verdict"], expected)
                self.assertEqual(result["metrics"]["window_sample_max_gap_ms"], gap)
                self.assertEqual(any("sample gap" in error for error in result["environment_errors"]), gap > 1100)
                self.assertFalse(any("complete measurement window" in error for error in result["environment_errors"]))

    def test_lifetime_endpoints_still_require_complete_measurement_window(self):
        for endpoint, delta in ((0, 100), (0, 101), (-1, -100), (-1, -101)):
            with self.subTest(endpoint=endpoint, delta=delta):
                events, sampler, evidence, thresholds = self.setup_case()
                sampler["window_samples"][endpoint]["unix_ms"] += delta
                result = analyze_idle_case(events, sampler, evidence, thresholds, PID)
                self.assertEqual(result["verdict"], "SKIPPED" if abs(delta) > 100 else "PASS_WITH_WARNINGS")
                self.assertEqual(any("complete measurement window" in error for error in result["environment_errors"]),
                                 abs(delta) > 100)

    def test_tray_reproduction_complete_by_converted_start_not_measurement_or_sleep_end(self):
        for completed in (False, True):
            for finalized_t, expected in ((8.4, "PASS_WITH_WARNINGS"), (10, "PASS"),
                                          (math.nextafter(10, math.inf), "SKIPPED"),
                                          (12, "SKIPPED"), (31.4, "SKIPPED")):
                with self.subTest(completed=completed, finalized_t=finalized_t):
                    _, sampler, _, thresholds = self.setup_case()
                    events, evidence = EvidenceTests().tray(completed)
                    sampler["case_id"] = evidence["case_id"]
                    # Keep all late setup events within sleep: this is not sufficient.
                    sampler["sleep_end_unix_ms"] = OS_START + 40_000
                    for sample in sampler["window_samples"]:
                        sample["visible"] = 0
                    events.extend([{"cat": "frame", "kind": "begin", "t": 7.9, "n": 1},
                                   {"cat": "ui", "kind": "tail_repaint", "t": 7.9, "n": 1, "action": "none"}])
                    next(e for e in events if e.get("kind") == "request_begin")["t"] = finalized_t - .2
                    next(e for e in events if e.get("kind") == "source")["t"] = finalized_t - .1
                    next(e for e in events if e.get("kind") == "finalized")["t"] = finalized_t
                    events = seal(events)
                    result = analyze_idle_case(events, sampler, evidence, thresholds, PID)
                    self.assertEqual(result["verdict"], expected, result)
                    clock = result["evidence"]["clock"]
                    self.assertEqual((clock["start_t"], clock["end_t"]), (10, 25))
                    self.assertEqual(result["evidence"]["tray"]["setup_deadline_t"], 10)
                    targets = result["evidence"]["tray"]["valid_targets"]
                    if expected in ("PASS", "PASS_WITH_WARNINGS"):
                        self.assertEqual(targets[0]["finalized_t"], finalized_t)
                        self.assertLessEqual(targets[0]["source_t"], 10)
                    else:
                        self.assertEqual(targets, [])

    def test_cpu_and_log_limits_fail_without_threshold_relaxation(self):
        for field, value in (("cpu_core_ratio", .10001), ("app_log_growth_bytes", 16385),
                             ("perf_log_growth_bytes", 262145)):
            with self.subTest(field=field):
                events, sampler, evidence, thresholds = self.setup_case()
                sampler[field] = value
                self.assertEqual(analyze_idle_case(events, sampler, evidence, thresholds, PID)["verdict"], "FAIL")

    def test_unsettled_index_or_missing_lifetime_is_environment_incomplete(self):
        for field, value in (("index_scan_wait", "timeout"), ("portable_identity_verified", False),
                             ("process_alive_end", False), ("window_samples", [])):
            with self.subTest(field=field):
                events, sampler, evidence, thresholds = self.setup_case()
                sampler[field] = value
                self.assertEqual(analyze_idle_case(events, sampler, evidence, thresholds, PID)["verdict"], "SKIPPED")

    def test_cpu_target_warning_and_sampler_warnings_survive_merge(self):
        events, sampler, evidence, thresholds = self.setup_case()
        sampler.update(cpu_core_ratio=.06, verdict="PASS_WITH_WARNINGS", warnings=["external sampler witness warning"])
        result = analyze_idle_case(events, sampler, evidence, thresholds, PID)
        self.assertEqual(result["verdict"], "PASS_WITH_WARNINGS")
        self.assertIn("external sampler witness warning", result["warnings"])
        self.assertTrue(any("CPU one-core" in w for w in result["warnings"]))

    def test_foreground_hwnd_and_owned_background_pid_are_exact(self):
        events, sampler, evidence, thresholds = self.setup_case()
        sampler["window_samples"][6]["foreground_hwnd"] = 999
        self.assertEqual(analyze_idle_case(events, sampler, evidence, thresholds, PID)["verdict"], "SKIPPED")
        events, sampler, evidence, thresholds = self.setup_case()
        evidence["case_id"] = sampler["case_id"] = "static-background"
        next(e for e in events if e.get("kind") == "on_exit")["case_id"] = "static-background"
        sampler.update(background_hwnd=456, background_process_id=99)
        for sample in sampler["window_samples"]:
            sample.update(foreground_pid=99, foreground_hwnd=456)
        self.assertEqual(analyze_idle_case(events, sampler, evidence, thresholds, PID)["verdict"], "PASS_WITH_WARNINGS")
        sampler["window_samples"][6]["foreground_pid"] = 100
        self.assertEqual(analyze_idle_case(events, sampler, evidence, thresholds, PID)["verdict"], "SKIPPED")

    def test_background_failure_preserves_clock_and_external_measurement_verdict(self):
        for cpu, expected in ((.01, "SKIPPED"), (.2, "FAIL")):
            with self.subTest(cpu=cpu):
                events, sampler, evidence, thresholds = self.setup_case()
                evidence["case_id"] = sampler["case_id"] = "static-background"
                next(e for e in events if e.get("kind") == "on_exit")["case_id"] = "static-background"
                # Reproduce the real run: all native samples still name the app,
                # but the independent sleep/clock evidence has been preserved.
                sampler.update(background_hwnd=456, background_process_id=99,
                               cpu_core_ratio=cpu, verdict="SKIPPED",
                               environment_errors=["Runner-owned background window condition was not maintained."])
                result = analyze_idle_case(events, sampler, evidence, thresholds, PID)
                self.assertEqual(result["verdict"], expected)
                self.assertTrue(result["evidence"]["clock"]["included"])
                self.assertTrue(any("background" in error for error in result["environment_errors"]))
                self.assertFalse(any("boundaries" in error for error in result["environment_errors"]))

    def test_static_requested_pixel_boundaries_and_real_worker_match(self):
        for pixels, expected in ((366, "PASS_WITH_WARNINGS"), (382, "PASS_WITH_WARNINGS"),
                                 (281, "SKIPPED"), (365, "SKIPPED"), (383, "SKIPPED")):
            with self.subTest(pixels=pixels):
                events, sampler, evidence, thresholds = self.setup_case()
                evidence["requested_px"] = pixels
                next(e for e in events if e.get("kind") == "request_begin")["evaluated_display_px"] = pixels
                result = analyze_idle_case(events, sampler, evidence, thresholds, PID)
                self.assertEqual(result["verdict"], expected)
                self.assertEqual(result["metrics"]["requested_px"], pixels)
        events, sampler, evidence, thresholds = self.setup_case()
        next(e for e in events if e.get("kind") == "request_begin")["items_gen"] = 4
        self.assertEqual(analyze_idle_case(events, sampler, evidence, thresholds, PID)["verdict"], "SKIPPED")

    def test_static_requires_canonical_begin_and_same_id_cache_origin(self):
        for kind, field, value in (("request_begin", "request_id", None), ("request_begin", "idx", True),
                                   ("cache_read", "request_id", 2), ("cache_read", "origin", "source_generated"),
                                   ("request_begin", "t", 8.1)):
            with self.subTest(kind=kind, field=field):
                events, sampler, evidence, thresholds = self.setup_case()
                next(e for e in events if e.get("kind") == kind)[field] = value
                self.assertEqual(analyze_idle_case(events, sampler, evidence, thresholds, PID)["verdict"], "SKIPPED")

    def test_passive_modifier_probe_uses_master_classifier_and_active_shape_still_fails(self):
        events, sampler, evidence, thresholds = self.setup_case()
        probe = {"cat": "input", "kind": "modifier_probe", "t": 11, "trigger": "heartbeat",
                 "keys": [], "wheel": False, "focused": False}
        events = seal([*events, probe])
        result = analyze_idle_case(events, sampler, evidence, thresholds, PID)
        self.assertEqual(result["verdict"], "PASS")
        self.assertEqual(result["metrics"]["idle"]["input_events"], 0)
        probe["wheel"] = 0
        result = analyze_idle_case(events, sampler, evidence, thresholds, PID)
        self.assertEqual(result["verdict"], "FAIL")
        self.assertEqual(result["metrics"]["idle"]["input_events"], 1)


class DeliveryTests(unittest.TestCase):
    def test_invalid_clock_retains_external_metrics_and_sampler_failure(self):
        for clock_gap in ("missing_anchor", "invalid_utc", "reversed_utc", "changed_wall_clock"):
            for failing_field, value in (("cpu_core_ratio", .5), ("app_log_growth_bytes", 16385),
                                         ("perf_log_growth_bytes", 262145), ("verdict", "FAIL"),
                                         (None, None)):
                with self.subTest(clock_gap=clock_gap, failing_field=failing_field):
                    events, sampler, evidence, thresholds = IdleTests().setup_case()
                    if clock_gap == "missing_anchor":
                        events[0].pop("wall_t")
                    elif clock_gap == "invalid_utc":
                        sampler["measure_start_unix_ms"] = None
                    elif clock_gap == "reversed_utc":
                        sampler["measure_end_unix_ms"] = sampler["measure_start_unix_ms"] - 1
                    else:
                        sampler["wall_seconds"] = 14
                    if failing_field:
                        sampler[failing_field] = value
                    if failing_field == "verdict":
                        sampler["failures"] = ["external sampler observed CPU failure"]
                    result = analyze_idle_case(events, sampler, evidence, thresholds, PID)
                    self.assertEqual((result["verdict"], result["exit_code"]),
                                     ("FAIL", 1) if failing_field else ("SKIPPED", 2))
                    self.assertTrue(result["environment_errors"])
                    self.assertNotIn("idle", result["metrics"])
                    for field in ("cpu_core_ratio", "app_log_growth_bytes", "perf_log_growth_bytes"):
                        self.assertEqual(result["metrics"][field], sampler[field])
                    if failing_field == "verdict":
                        self.assertIn("external sampler observed CPU failure", result["failures"])

    def test_missing_drop_counter_checkpoint_or_coverage_never_becomes_idle_pass(self):
        for field, value in (("coverage_t", 24), ("perf_dropped_total", 1),
                             ("normal_status", "unavailable"), ("written_watermark", 99),
                             ("session_id", "another-session"), ("diagnostic_dropped_total", None)):
            with self.subTest(field=field):
                events, sampler, evidence, thresholds = IdleTests().setup_case()
                events[-1][field] = value
                result = analyze_idle_case(events, sampler, evidence, thresholds, PID)
                self.assertEqual(result["verdict"], "SKIPPED")
                self.assertEqual(result["evidence"]["delivery"]["status"], "CannotJudge")
        events, sampler, evidence, thresholds = IdleTests().setup_case()
        self.assertEqual(analyze_idle_case(events[:-1], sampler, evidence, thresholds, PID)["verdict"], "SKIPPED")

    def test_incomplete_delivery_retains_independently_observed_cpu_and_input_failures(self):
        events, sampler, evidence, thresholds = IdleTests().setup_case()
        sampler["cpu_core_ratio"] = .10001
        result = analyze_idle_case(events[:-1], sampler, evidence, thresholds, PID)
        self.assertEqual((result["verdict"], result["exit_code"]), ("FAIL", 1))
        self.assertTrue(result["environment_errors"])
        events, sampler, evidence, thresholds = IdleTests().setup_case()
        events = [*events[:-1], {"cat": "input", "kind": "key", "t": 11}]
        result = analyze_idle_case(events, sampler, evidence, thresholds, PID)
        self.assertEqual((result["verdict"], result["exit_code"]), ("FAIL", 1))
        self.assertEqual(result["evidence"]["idle_delivery"]["status"], "CannotJudge")

    def test_perf_uses_shutdown_delivery_without_waiving_detected_performance_failure(self):
        events = perf_events()
        result = analyze_perf_smoke(events[:-1], expected_pid=PID, case_id="perf-cached", evidence=operations())
        self.assertEqual(result["verdict"], "SKIPPED")
        events = perf_events({0: .25})
        events[-1]["perf_dropped_total"] = 1
        result = analyze_perf_smoke(events, expected_pid=PID, case_id="perf-cached", evidence=operations())
        self.assertEqual(result["verdict"], "FAIL")
        self.assertTrue(result["environment_errors"])

    def test_strict_loader_retains_invalid_encoding_and_complete_json_without_newline(self):
        with test_directory() as path:
            log = path / "perf.jsonl"
            log.write_text(json.dumps(session()), encoding="utf-8")
            events, errors = load_events_strict(log)
            self.assertTrue(any("incomplete JSONL tail" in reason for reason in errors))
            self.assertTrue(events.evidence_errors)
            log.write_bytes(b'{"t":1,"cat":"qa","kind":"bad","key":"\xff"}\n')
            self.assertTrue(load_events_strict(log)[1])


class SuiteGeometryTests(unittest.TestCase):
    @staticmethod
    def geometry_metadata(dpi: int) -> dict:
        meta = metadata()
        size, columns = ([1420, 900], 5) if dpi == 96 else ([1328, 900], 7)
        meta.update(fixture_version="release-checks-v5",
                    static_geometry={"dpi": dpi, "window_size": size, "grid_cols": columns},
                    window_size={}, dpi_by_case={}, window_geometry_by_case={})
        for i, case_id in enumerate((*REQUIRED_CASES, "seed-profile")):
            logical = size[:] if case_id in ("seed-profile", "static-foreground", "static-background") else [1328, 900]
            physical = [round(value * dpi / 96) for value in logical]
            meta["window_size"][case_id] = logical
            meta["dpi_by_case"][case_id] = dpi
            meta["window_geometry_by_case"][case_id] = {
                "dpi": dpi, "client_size": physical,
                "window_rect": [0, 0, physical[0] + 16, physical[1] + 39],
                "root_hwnd": 123 + i, "pid": PID + i}
        return meta

    @staticmethod
    def summarize(meta: dict) -> dict:
        return summarize_suite([finish(report(c)) for c in REQUIRED_CASES], meta)

    def test_registered_96_and_144_dpi_rows_with_native_evidence_pass(self):
        for dpi in (96, 144):
            with self.subTest(dpi=dpi):
                result = self.summarize(self.geometry_metadata(dpi))
                self.assertEqual(result["environment_errors"], [])
                self.assertEqual(result["verdict"], "PASS")

    def test_v5_requires_geometry_but_historical_metadata_remains_compatible(self):
        self.assertEqual(self.summarize(metadata())["verdict"], "PASS")
        meta = metadata()
        meta["fixture_version"] = "release-checks-v5"
        result = self.summarize(meta)
        self.assertEqual(result["verdict"], "SKIPPED")
        self.assertTrue(any("static geometry" in e for e in result["environment_errors"]))
        for field in ("window_size", "dpi_by_case", "window_geometry_by_case"):
            with self.subTest(missing=field):
                meta = self.geometry_metadata(96)
                del meta[field]
                result = self.summarize(meta)
                self.assertIn(f"missing/invalid geometry metadata: {field}", result["environment_errors"])

    def test_unknown_dpi_and_wrong_registered_row_are_environment_errors(self):
        for dpi in (120, 0, True, "96"):
            with self.subTest(dpi=dpi):
                meta = self.geometry_metadata(96)
                meta["static_geometry"]["dpi"] = dpi
                result = self.summarize(meta)
                self.assertEqual(result["verdict"], "SKIPPED")
                self.assertTrue(any("static geometry" in e for e in result["environment_errors"]))
        for field, value in (("window_size", [1328, 900]), ("grid_cols", 7)):
            with self.subTest(field=field):
                meta = self.geometry_metadata(96)
                meta["static_geometry"][field] = value
                result = self.summarize(meta)
                self.assertIn("static_geometry does not match the registered DPI/window/column row",
                              result["environment_errors"])

    def test_foreground_background_must_use_same_registered_logical_size(self):
        for dpi in (96, 144):
            for case_id in ("static-foreground", "static-background"):
                with self.subTest(dpi=dpi, case_id=case_id):
                    meta = self.geometry_metadata(dpi)
                    meta["window_size"][case_id] = [1328, 900] if dpi == 96 else [1420, 900]
                    result = self.summarize(meta)
                    self.assertEqual(result["verdict"], "SKIPPED")
                    self.assertIn(f"window_size does not match expected geometry: {case_id}",
                                  result["environment_errors"])

    def test_dpi_and_native_client_mismatches_are_environment_errors(self):
        case_id = "static-background"
        for dpi in (96, 144):
            for source in ("dpi_by_case", "native_dpi", "native_client"):
                with self.subTest(dpi=dpi, source=source):
                    meta = self.geometry_metadata(dpi)
                    if source == "dpi_by_case":
                        meta[source][case_id] = 144 if dpi == 96 else 96
                    elif source == "native_dpi":
                        meta["window_geometry_by_case"][case_id]["dpi"] = 144 if dpi == 96 else 96
                    else:
                        meta["window_geometry_by_case"][case_id]["client_size"][0] -= 1
                    result = self.summarize(meta)
                    self.assertEqual(result["verdict"], "SKIPPED")
                    self.assertTrue(any(case_id in e for e in result["environment_errors"]))

    def test_native_evidence_requires_complete_identity_and_rectangle(self):
        case_id = "static-foreground"
        for field, value in (("pid", 0), ("root_hwnd", None), ("window_rect", [0, 0, 0, 10]),
                             ("window_rect", [0, 0, 20]), ("client_size", [True, 900])):
            with self.subTest(field=field, value=value):
                meta = self.geometry_metadata(96)
                meta["window_geometry_by_case"][case_id][field] = value
                self.assertEqual(self.summarize(meta)["verdict"], "SKIPPED")
        meta = self.geometry_metadata(96)
        del meta["window_geometry_by_case"][case_id]
        self.assertIn(f"missing/invalid native window geometry: {case_id}",
                      self.summarize(meta)["environment_errors"])

    def test_seed_and_nonstatic_geometry_are_checked_when_recorded(self):
        for case_id in ("seed-profile", "perf-cached", "video-pin-background"):
            with self.subTest(case_id=case_id):
                meta = self.geometry_metadata(96)
                meta["window_size"][case_id] = [1000, 900]
                result = self.summarize(meta)
                self.assertIn(f"window_size does not match expected geometry: {case_id}",
                              result["environment_errors"])
        meta = self.geometry_metadata(96)
        for field in ("window_size", "dpi_by_case", "window_geometry_by_case"):
            del meta[field]["seed-profile"]
        self.assertEqual(self.summarize(meta)["verdict"], "PASS")

    def test_release_record_execution_line_includes_selected_static_row(self):
        for dpi, size, columns in ((96, "1420×900", 5), (144, "1328×900", 7)):
            for mode in ("repo", "kit"):
                with self.subTest(dpi=dpi, mode=mode):
                    meta = self.geometry_metadata(dpi)
                    meta["execution_mode"] = mode
                    meta["kit"] = {field: "synthetic" for field in
                                   ("kit_id", "kit_manifest_sha256", "scripts_source_head", "artifact_source_head")}
                    line = release_record(self.summarize(meta)).splitlines()[3]
                    self.assertIn(f"静止画条件 DPI {dpi}、窓 {size} 論理 px、{columns} 列。", line)
                    self.assertIn("実行:", line)
        self.assertEqual(release_record(self.summarize(metadata())).splitlines()[3], "  実行: repository。")


class CliTests(unittest.TestCase):
    def test_ready_root_replacement_failure_remains_fail_in_summary_and_record(self):
        cases = [finish(report(case_id)) for case_id in REQUIRED_CASES]
        case = next(value for value in cases if value["case_id"] == "static-background")
        reason = "Ready root HWND differs from published root: expected 888, reported 777."
        case["failures"].append(reason)
        case["evidence"]["root_identity"] = {
            "pid": PID, "published_root_hwnd": 888, "ready_root_hwnd": 777}
        finish(case)
        result = summarize_suite(cases, metadata())
        self.assertEqual(result["verdict"], "FAIL")
        self.assertEqual(result["exit_code"], 1)
        self.assertIn(reason, release_record(result))

    def test_environment_foreground_failure_preserves_raw_process_exit_and_record_reason(self):
        cases = [finish(report(case_id)) for case_id in REQUIRED_CASES]
        case = cases[0]
        reason = ("external foreground persisted throughout the healthy application wait; "
                  "rows=4, selected=4, wait=2000..4000; "
                  "foreground=Code.exe (pid=99, class=Chrome_WidgetWin_1)")
        case["environment_errors"].append(reason)
        case["evidence"]["process"] = {"process_exit_code": 1}
        finish(case)
        self.assertEqual(case["exit_code"], 2)
        result = summarize_suite(cases, metadata())
        self.assertEqual(result["exit_code"], 2)
        self.assertFalse(any("invalid case verdict/exit_code" in message
                             for message in result["environment_errors"]))
        self.assertEqual(result["cases"][0]["evidence"]["process"]["process_exit_code"], 1)
        self.assertIn(reason, release_record(result))

    def test_missing_and_malformed_log_retained(self):
        with test_directory() as path:
            self.assertTrue(load_events_strict(path / "absent")[1])
            log = path / "perf.jsonl"
            log.write_text(json.dumps(session()) + '\n{"t":NaN}\nnot-json\n[]\n', encoding="utf-8")
            events, errors = load_events_strict(log)
            self.assertEqual(len(events), 1)
            self.assertEqual(len(errors), 3)

    def test_existing_cli_dispatch_uses_strict_loader_and_missing_exit_two(self):
        with test_directory() as path:
            result = subprocess.run([sys.executable, str(Path(__file__).with_name("analyze_perf.py")),
                                     str(path / "missing.jsonl"), "perf-smoke", "--expected-pid", str(PID),
                                     "--json-out", str(path / "case.json")], capture_output=True, text=True)
            self.assertEqual(result.returncode, 2, result.stderr)
            self.assertEqual(json.loads((path / "case.json").read_text(encoding="utf-8"))["verdict"], "SKIPPED")

    def test_suite_fail_has_precedence_over_missing_or_skipped(self):
        cases = [finish(report(case_id)) for case_id in REQUIRED_CASES]
        self.assertEqual(summarize_suite(cases, metadata())["verdict"], "PASS")
        cases[0]["environment_errors"].append("missing witness")
        finish(cases[0])
        self.assertEqual(summarize_suite(cases, metadata())["exit_code"], 2)
        cases[1]["failures"].append("product regression")
        finish(cases[1])
        result = summarize_suite(cases[:-1], metadata())
        self.assertEqual(result["exit_code"], 1)
        self.assertTrue(result["environment_errors"])
        self.assertIn("実データ", release_record(result))

    def test_summary_json_and_markdown_are_artifacts_without_history_write(self):
        with test_directory() as path:
            inputs = path / "suite-input.json"
            inputs.write_text(json.dumps({"metadata": metadata(),
                                         "cases": [finish(report(c)) for c in REQUIRED_CASES]}), encoding="utf-8")
            with contextlib.redirect_stdout(io.StringIO()):
                code = main(["summary", str(inputs), "--json-out", str(path / "summary.json"),
                             "--markdown-out", str(path / "release-record.md")])
            self.assertEqual(code, 0)
            self.assertEqual(json.loads((path / "summary.json").read_text(encoding="utf-8"))["schema_version"], 1)
            self.assertIn("synthetic", (path / "release-record.md").read_text(encoding="utf-8"))

    def test_execution_mode_records_and_validation(self):
        cases = [finish(report(c)) for c in REQUIRED_CASES]
        meta = metadata()
        legacy = summarize_suite(cases, meta)
        self.assertEqual(legacy["exit_code"], 0)
        self.assertIn("  実行: repository。", release_record(legacy))
        meta["execution_mode"] = "repo"
        meta["environment"] = {"primary_screen": "1920x1080", "remote_session": False}
        self.assertIn("  実行: repository (画面 1920x1080、RDP セッション いいえ)。",
                      release_record(summarize_suite(cases, meta)))
        meta["execution_mode"] = "kit"
        meta["environment"]["remote_session"] = True
        meta["kit"] = {"kit_id": "relcheck-test", "kit_manifest_sha256": "a" * 64,
                       "scripts_source_head": "b" * 40, "artifact_source_head": "c" * 40}
        result = summarize_suite(cases, meta)
        self.assertEqual(result["exit_code"], 0)
        line = release_record(result).splitlines()[3]
        self.assertEqual(line, "  実行: サブ PC のキット relcheck-test (kit manifest aaaaaaaaaaaa、"
                         "scripts bbbbbbbbb、artifact ccccccccc)。画面 1920x1080、RDP セッション はい。"
                         "数値はサブ PC の記録どうしでだけ比べ、メイン PC の記録とは比べない (GPU・画面・RDP が違う)。")
        for field in meta["kit"]:
            with self.subTest(missing=field):
                invalid = {**meta, "kit": {k: v for k, v in meta["kit"].items() if k != field}}
                result = summarize_suite(cases, invalid)
                self.assertEqual(result["exit_code"], 2)
                self.assertIn(f"required kit metadata missing: {field}", result["environment_errors"])
        for kit in (None, "invalid", {}):
            with self.subTest(kit=kit):
                self.assertEqual(summarize_suite(cases, {**meta, "kit": kit})["exit_code"], 2)
        meta["execution_mode"] = "unknown"
        result = summarize_suite(cases, meta)
        self.assertEqual(result["exit_code"], 2)
        self.assertIn("invalid execution_mode: expected repo or kit", result["environment_errors"])

    def test_metadata_missing_or_requested_ai_absent_prohibits_suite_pass(self):
        cases = [finish(report(c)) for c in REQUIRED_CASES]
        self.assertEqual(summarize_suite(cases)["verdict"], "SKIPPED")
        meta = metadata()
        meta["include_first_ai"] = True
        self.assertEqual(summarize_suite(cases, meta)["verdict"], "SKIPPED")

    def test_missing_or_malformed_case_artifact_preserves_other_case_failure(self):
        with test_directory() as path:
            product = report("perf-cached")
            product["failures"].append("real perf failure")
            finish(product)
            failed = path / "failed.json"
            failed.write_text(json.dumps(product), encoding="utf-8")
            for invalid in ("missing.json", 7):
                with self.subTest(invalid=invalid):
                    inputs = path / "suite.json"
                    inputs.write_text(json.dumps({"metadata": metadata(), "cases": [str(failed), invalid]}), encoding="utf-8")
                    with contextlib.redirect_stdout(io.StringIO()):
                        code = main(["summary", str(inputs), "--json-out", str(path / "summary.json"),
                                     "--markdown-out", str(path / "record.md")])
                    result = json.loads((path / "summary.json").read_text(encoding="utf-8"))
                    self.assertEqual(code, 1)
                    self.assertEqual(result["verdict"], "FAIL")
                    self.assertTrue(result["environment_errors"])
                    self.assertIn("real perf failure", (path / "record.md").read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
