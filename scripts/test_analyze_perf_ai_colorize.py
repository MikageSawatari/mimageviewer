#!/usr/bin/env python3
"""AI colorize reference analysis; standard library and synthetic events only."""

from __future__ import annotations

import contextlib
import io
import json
import sys
import unittest
from unittest import mock

from analyze_perf import analyze_ai_colorize, cmd_ai_colorize, cmd_colorize, load_events, main
from test_analyze_perf import writable_test_directory


def event(t, kind, **fields):
    return dict(t=t, cat="ai_colorize", kind=kind, **fields)


def page(t, kind, trace=1, context="main", idx=7, **fields):
    return event(t, kind, trace_id=trace, context=context, idx=idx, **fields)


def session():
    return dict(t=0, cat="session", kind="start")


def completed_page(route="infer", outcome="applied", *, trace=1, context="main", display_ms=120):
    return [page(.1, "page_request", trace, context, display=True),
            page(.11, "display_begin", trace, context, display=True),
            page(.12, "submit", trace, context, request_id=4, key="exact", coalesced=False),
            page(.5, "page_complete", trace, context, request_id=4, key="exact", route=route,
                 outcome=outcome, display=True, ms=120, request_ms=400, display_ms=display_ms)]


def adopted_page(*, trace=1, context="main", generation=2, texture="Managed(42)", prefetch=True):
    rows = completed_page(trace=trace, context=context, display_ms=None if prefetch else 120)
    if prefetch:
        rows = [row for row in rows if row["kind"] != "display_begin"]
        for row in rows:
            row["display"] = False
    rows[-1].update(items_generation=generation, texture_id=texture)
    return rows


def draw(t, kind="paint", context="main", idx=7, generation=2, texture="Managed(42)", **fields):
    return dict(t=t, cat="fs", kind=kind, context=context, idx=idx,
                items_generation=generation, texture_id=texture, **fields)


def color_output(t=.5, **fields):
    row = dict(t=t, cat="fs", kind="final_effect_worker", context="main", idx=7,
               items_generation=2, texture_id="Managed(42)", colorize_samples=100,
               colorize_mean_saturation=12.5, colorize_colored_fraction=.7,
               colorize_midtone_fraction=.001, colorize_method="ai", colorize_ai_state="applied",
               colorize_lut_applied=False)
    return dict(row, **fields)


class AiColorizeAnalysisTests(unittest.TestCase):
    def test_numeric_context_and_texture_join_the_draw_receipt(self):
        rows = adopted_page(context=0, texture=42)
        rows[-1]["texture_kind"] = "managed"
        report = analyze_ai_colorize([session()] + rows + [draw(2, context=0)])
        self.assertEqual(report["pages"][0]["first_display_t"], 2)
        rows[-1]["texture_kind"] = "user"
        report = analyze_ai_colorize([session()] + rows + [draw(2, context=0)])
        self.assertIsNone(report["pages"][0]["first_display_t"])

    def test_remaining_color_jsonl_preserves_unknown_zero_and_stage_observations(self):
        rows = [session()] + adopted_page() + [
            dict(t=.3, cat="fs", kind="final_effect_worker", idx=7),
            color_output(.4, texture_id="Managed(41)", colorize_ai_state="pending",
                         colorize_samples=0, colorize_mean_saturation=None,
                         colorize_colored_fraction=None, colorize_midtone_fraction=None),
            color_output(),
            color_output(.6, texture_id="Managed(43)", colorize_method="lut",
                         colorize_ai_state="not_applicable", colorize_lut_applied=True),
        ]
        with writable_test_directory() as directory:
            path = directory / "remaining-color.jsonl"
            path.write_text("".join(json.dumps(row) + "\n" for row in rows), encoding="utf-8")
            report = analyze_ai_colorize(load_events(path))
        output = report["remaining_color"]["observations"]
        self.assertEqual([row["measurement_status"] for row in output],
                         ["unknown", "zero_valid_samples", "measured", "measured"])
        self.assertIsNone(output[0]["colorize_colored_fraction"])
        self.assertIsNone(output[1]["colorize_colored_fraction"])
        self.assertEqual([row["colorize_ai_state"] for row in output],
                         [None, "pending", "applied", "not_applicable"])
        self.assertEqual([row["page_join_status"] for row in output],
                         ["unknown_identity", "no_matching_completion", "matched", "no_matching_completion"])
        self.assertEqual(output[2]["trace_id"], 1)
        self.assertEqual(output[2]["colorize_mean_saturation"], 12.5)
        self.assertEqual(output[2]["measurement_stage"], "after_colorize_before_creative_lut_and_post_filter")
        self.assertTrue(output[3]["colorize_lut_applied"])
        self.assertIsNone(report["pages"][0]["first_display_t"])

    def test_remaining_color_never_joins_by_index_or_time_alone(self):
        for changes in (dict(context="detached"), dict(context=1), dict(idx=8),
                        dict(items_generation=3), dict(texture_id="Managed(99)"),
                        dict(items_generation=None)):
            with self.subTest(changes=changes):
                report = analyze_ai_colorize([session()] + adopted_page() + [color_output(**changes)])
                self.assertIsNone(report["remaining_color"]["observations"][0]["trace_id"])
        report = analyze_ai_colorize([session()] + adopted_page() + [session(), color_output()])
        self.assertEqual(report["remaining_color"]["observations"][0]["page_join_status"], "no_matching_completion")
        report = analyze_ai_colorize([session()] + adopted_page(trace=1) + adopted_page(trace=2) + [color_output()])
        self.assertEqual(report["remaining_color"]["observations"][0]["page_join_status"], "ambiguous_material")

    def test_remaining_color_rejects_invalid_metrics_and_pipeline_mismatch(self):
        for changes in (dict(colorize_samples=True), dict(colorize_samples=65537),
                        dict(colorize_mean_saturation=float("nan")),
                        dict(colorize_colored_fraction=1.1), dict(colorize_midtone_fraction=-1)):
            with self.subTest(changes=changes):
                report = analyze_ai_colorize([session(), color_output(**changes)])
                row = report["remaining_color"]["observations"][0]
                self.assertEqual(row["measurement_status"], "unknown")
                self.assertIsNone(row["colorize_colored_fraction"])
        rows = [session()] + adopted_page()
        rows[-1].update(pipeline="edit", composite_key="adopted")
        for changes in (dict(pipeline="legacy"), dict(composite_key="other")):
            with self.subTest(changes=changes):
                report = analyze_ai_colorize(rows + [color_output(**changes)])
                self.assertEqual(report["remaining_color"]["observations"][0]["page_join_status"], "no_matching_completion")

    def test_remaining_color_uses_explicit_ai_context_without_reinterpreting_worker_context(self):
        rows = [session()] + adopted_page() + [color_output(context=17, colorize_context="main")]
        row = analyze_ai_colorize(rows)["remaining_color"]["observations"][0]
        self.assertEqual(row["context"], 17)
        self.assertEqual(row["page_context"], "main")
        self.assertEqual(row["page_join_status"], "matched")

    def test_source_paint_and_lanczos_texture_ids_preserve_actual_path(self):
        rows = [session()] + adopted_page() + [
            dict(t=.8, cat="gpu", kind="lanczos_regenerate", input_texture_id="Managed(42)",
                 output_texture_id="User(3)"),
            draw(1, texture="User(3)", source_texture_id="Managed(42)",
                 paint_texture_id="User(3)", paint_path="lanczos"),
            draw(2, source_texture_id="Managed(42)", paint_texture_id="Managed(42)", paint_path="direct"),
            draw(3, source_texture_id="Managed(42)", paint_texture_id="User(4)", paint_path="presentation"),
        ]
        report = analyze_ai_colorize(rows)
        self.assertEqual(report["pages"][0]["first_display_t"], 1)
        receipts = report["display_observations"]
        self.assertEqual([row["paint_path"] for row in receipts], ["lanczos", "direct", "presentation"])
        self.assertTrue(all(row["status"] == "observed" for row in receipts))
        self.assertEqual(receipts[0]["paint_texture_id"], "User(3)")
        self.assertEqual(report["texture_transforms"][0]["input_texture_id"], "Managed(42)")
        self.assertNotIn("context", report["texture_transforms"][0])
        stdout = io.StringIO()
        with contextlib.redirect_stdout(stdout):
            cmd_ai_colorize(rows + [color_output()])
        self.assertIn("before Creative LUT/post filter", stdout.getvalue())
        self.assertIn("measurement=measured", stdout.getvalue())
        self.assertIn("paint path=lanczos", stdout.getvalue())
        self.assertIn("output_texture=User(3)", stdout.getvalue())

    def test_prefetch_adoption_then_exact_source_draw_records_first_display(self):
        report = analyze_ai_colorize([session()] + adopted_page() + [draw(2, source="final_composite")])
        result = report["pages"][0]
        self.assertEqual(result["completed_t"], .5)
        self.assertIsNone(result["display_requested_t"])
        self.assertEqual(result["first_display_t"], 2)
        self.assertEqual(result["display_observation_status"], "observed")
        self.assertEqual(result["timeline"][-1]["source_kind"], "paint")
        self.assertEqual(report["summary"]["display_observed"], 1)
        # A draw receipt is not a new measured Display request or zero wait.
        self.assertEqual(report["wait_distribution"]["n"], 0)

    def test_pending_display_request_and_actual_draw_have_distinct_timestamps(self):
        report = analyze_ai_colorize([session()] + adopted_page(prefetch=False) + [draw(1)])
        result = report["pages"][0]
        self.assertEqual(result["display_requested_t"], .11)
        self.assertEqual(result["first_display_t"], 1)
        self.assertEqual(result["display_ms"], 120)

    def test_context_index_texture_and_session_must_all_match(self):
        for wrong in (draw(1, context="detached"), draw(1, idx=8), draw(1, texture="Managed(43)")):
            with self.subTest(wrong=wrong):
                report = analyze_ai_colorize([session()] + adopted_page() + [wrong])
                self.assertIsNone(report["pages"][0]["first_display_t"])
                self.assertEqual(report["display_observations"][0]["status"], "no_matching_completion")
        report = analyze_ai_colorize([session()] + adopted_page() + [session(), draw(1)])
        self.assertIsNone(report["pages"][0]["first_display_t"])

    def test_repeated_continuous_draws_are_aggregated_without_repeated_timeline_entries(self):
        rows = [session()] + adopted_page()
        rows += [draw(t, "continuous_draw", from_holdover=False) for t in (3, 2, 4)]
        report = analyze_ai_colorize(rows)
        result = report["pages"][0]
        self.assertEqual(result["first_display_t"], 2)
        self.assertEqual(len(result["display_observations"]), 1)
        observed = result["display_observations"][0]
        self.assertEqual((observed["t"], observed["last_t"], observed["observations"]), (2, 4, 3))
        self.assertEqual(sum(row["kind"] == "display_observed" for row in result["timeline"]), 1)

    def test_reused_material_across_traces_is_ambiguous_even_with_different_generations(self):
        rows = [session()] + adopted_page(trace=1, generation=1) + adopted_page(trace=2, generation=2)
        report = analyze_ai_colorize(rows + [draw(2, generation=2)])
        self.assertTrue(all(row["first_display_t"] is None for row in report["pages"]))
        self.assertEqual(report["display_observations"][0]["status"], "ambiguous_material")

    def test_holdover_and_old_generation_do_not_claim_current_demand_display(self):
        for held in (draw(1, source="holdover"), draw(1, "continuous_draw", from_holdover=True)):
            with self.subTest(held=held):
                report = analyze_ai_colorize([session()] + adopted_page() + [held])
                result = report["pages"][0]
                self.assertIsNone(result["first_display_t"])
                self.assertEqual(result["display_observation_status"], "held_only")
                self.assertTrue(result["display_observations"][0]["held"])
        report = analyze_ai_colorize([session()] + adopted_page(generation=1) + [draw(2, generation=2)])
        self.assertIsNone(report["pages"][0]["first_display_t"])
        self.assertEqual(report["display_observations"][0]["status"], "generation_mismatch")

    def test_legacy_missing_context_or_generation_and_early_draw_stay_unknown(self):
        for absent, expected in (("context", "unknown_identity"), ("items_generation", "missing_generation")):
            with self.subTest(absent=absent):
                receipt = draw(1)
                receipt.pop(absent)
                report = analyze_ai_colorize([session()] + adopted_page() + [receipt])
                self.assertIsNone(report["pages"][0]["first_display_t"])
                self.assertEqual(report["display_observations"][0]["status"], expected)
        report = analyze_ai_colorize([session()] + adopted_page() + [draw(.2), draw(.6)])
        self.assertEqual(report["pages"][0]["first_display_t"], .6)
        self.assertEqual(report["display_observations"][0]["status"], "before_completion")

    def test_final_adoption_routes_and_display_wait_distribution(self):
        rows = [session()]
        for trace, route, wait in ((1, "infer", 100), (2, "disk", 20), (3, "memory", 0)):
            rows += completed_page(route, trace=trace, display_ms=wait)
        report = analyze_ai_colorize(rows)
        self.assertEqual(report["summary"]["routes"], dict(infer=1, disk=1, memory=1))
        self.assertEqual(report["summary"]["applied"], 3)
        self.assertEqual(report["wait_distribution"]["n"], 3)
        self.assertEqual(report["wait_distribution"]["p50_ms"], 20)
        self.assertAlmostEqual(report["wait_distribution"]["p95_ms"], 92)
        self.assertEqual(report["wait_distribution"]["by_route"]["memory"]["n"], 1)
        self.assertEqual(report["status"], "reference")

    def test_inference_joins_all_coalesced_subscribers_without_double_counting_work(self):
        rows = [session()] + completed_page() + completed_page(trace=2, context="detached")
        rows[-2]["coalesced"] = True
        rows += [event(.3, "infer", request_id=4, key="exact", w=512, h=768,
                       full_steps=5, skipped_steps=15, ms=125, priority="display",
                       queued_display=2, queued_background=3)]
        report = analyze_ai_colorize(rows)
        self.assertEqual(len(report["infer_rows"]), 1)
        row = report["infer_rows"][0]
        self.assertEqual(len(row["subscribers"]), 2)
        self.assertEqual(row["start_t"], .175)
        self.assertEqual((row["queued_display"], row["queued_background"]), (2, 3))
        self.assertEqual((row["w"], row["h"], row["full_steps"], row["skipped_steps"]), (512, 768, 5, 15))
        self.assertEqual(report["summary"]["applied"], 2)

    def test_fast_cache_path_request_zero_does_not_join_unrelated_inference(self):
        rows = [session()] + completed_page("memory")
        for row in rows:
            if row.get("request_id") == 4:
                row["request_id"] = 0
        rows.append(event(.2, "infer", request_id=0, ms=100))
        report = analyze_ai_colorize(rows)
        self.assertEqual(report["pages"][0]["request_ids"], [])
        self.assertEqual(report["infer_rows"][0]["subscribers"], [])
        self.assertEqual(report["pages"][0]["route"], "memory")

    def test_direct_cache_receipts_and_standalone_api_cache_remain_separate(self):
        rows = [session(), event(.01, "cache", request_id=0, key="standalone", source="disk")]
        for trace, route in ((1, "disk"), (2, "memory")):
            rows += [page(.1, "page_request", trace, display=False, request_id=0),
                     page(.2, "cache", trace, display=False, request_id=0, key=route, source=route),
                     page(.3, "page_complete", trace, request_id=0, route=route, outcome="applied",
                          display=False, request_ms=200, display_ms=None)]
        report = analyze_ai_colorize(rows)
        self.assertEqual(report["summary"]["applied"], 2)
        self.assertEqual(report["infer_rows"], [])
        self.assertEqual(report["wait_distribution"]["n"], 0)
        self.assertEqual([row["kind"] for row in report["pages"][0]["timeline"]],
                         ["page_request", "cache", "page_complete"])
        self.assertEqual(len(report["stage_rows"]), 3)
        self.assertEqual(report["stage_rows"][0]["key"], "standalone")

    def test_failure_cancellation_and_unavailable_are_terminal_but_not_applied(self):
        for route in ("failed", "cancelled", "unavailable", "not_applicable"):
            with self.subTest(route=route):
                report = analyze_ai_colorize([session()] + completed_page(route, route))
                self.assertEqual(report["summary"]["completed"], 1)
                self.assertEqual(report["summary"]["applied"], 0)
                self.assertEqual(report["wait_distribution"]["by_outcome"][route]["n"], 1)

    def test_same_page_and_trace_are_separate_across_contexts_and_sessions(self):
        rows = [session()] + completed_page() + completed_page(context="detached")
        rows += [event(.3, "infer", request_id=4, ms=5), session()]
        rows += completed_page("disk") + [event(.3, "infer", request_id=4, ms=8)]
        report = analyze_ai_colorize(rows)
        self.assertEqual(len(report["pages"]), 3)
        self.assertEqual([len(row["subscribers"]) for row in report["infer_rows"]], [2, 1])
        self.assertEqual([page["session"] for page in report["pages"]], [0, 0, 1])

    def test_display_return_keeps_intervals_and_uses_only_current_completion_wait(self):
        rows = [session(), page(.1, "page_request", display=True),
                page(.1, "display_begin", display=True), page(.2, "display_end", ms=100, display=False),
                page(.9, "display_begin", display=True),
                page(1, "page_complete", route="disk", outcome="applied", request_ms=900, display_ms=100)]
        report = analyze_ai_colorize(rows)
        intervals = report["pages"][0]["display_intervals"]
        self.assertEqual(len(intervals), 2)
        self.assertEqual(intervals[0], dict(start_t=.1, end_t=.2, ms=100, complete=True))
        self.assertEqual(intervals[1]["start_t"], .9)
        self.assertFalse(intervals[1]["complete"])
        self.assertEqual(report["pages"][0]["display_requested_t"], .9)
        self.assertEqual(report["pages"][0]["first_display_requested_t"], .1)
        self.assertEqual(report["wait_distribution"]["max_ms"], 100)

    def test_ready_before_display_has_no_synthetic_zero_wait(self):
        report = analyze_ai_colorize([session()] + completed_page("disk", display_ms=None))
        self.assertEqual(report["summary"]["applied"], 1)
        self.assertEqual(report["wait_distribution"]["n"], 0)
        self.assertIsNone(report["wait_distribution"]["p50_ms"])

    def test_completion_display_timestamp_ignores_first_and_later_intervals(self):
        rows = [session(), page(.1, "page_request", display=True),
                page(.1, "display_begin", display=True), page(.2, "display_end", ms=100),
                page(.9, "display_begin", display=True),
                page(1, "page_complete", route="infer", outcome="applied", display_ms=100),
                page(1.1, "display_end", ms=200), page(2, "display_begin", display=True)]
        result = analyze_ai_colorize(rows)["pages"][0]
        self.assertEqual(result["display_requested_t"], .9)
        self.assertEqual(result["first_display_requested_t"], .1)
        self.assertEqual(result["display_ms"], 100)

    def test_prefetch_completion_has_no_active_display_request_timestamp(self):
        rows = [session(), page(.1, "page_request", display=True),
                page(.1, "display_begin", display=True), page(.2, "display_end", ms=100),
                page(1, "page_complete", route="disk", outcome="applied", display_ms=None)]
        result = analyze_ai_colorize(rows)["pages"][0]
        self.assertIsNone(result["display_requested_t"])
        self.assertEqual(result["first_display_requested_t"], .1)

    def test_only_explicit_idle_intervals_are_counted_and_load_is_not_idle(self):
        rows = [session(), event(1, "infer", request_id=1, ms=200),
                event(1.5, "worker_idle_begin", idle_id=1, state="loaded"),
                event(3, "worker_idle_end", idle_id=1, ms=1500, reason="request", request_id=2),
                event(8, "session_load", request_id=2, key="loaded-for-two", ms=5000, success=True),
                event(9, "infer", request_id=2, ms=800),
                event(69, "session_release", reason="idle_timeout")]
        report = analyze_ai_colorize(rows)
        self.assertEqual(len(report["idle_intervals"]), 1)
        self.assertEqual(report["idle_intervals"][0]["ms"], 1500)
        self.assertEqual(report["idle_intervals"][0]["reason"], "request")
        self.assertEqual(report["stage_rows"][0]["kind"], "session_load")
        self.assertEqual(report["stage_rows"][0]["request_id"], 2)
        self.assertEqual(report["stage_rows"][0]["key"], "loaded-for-two")
        self.assertEqual(report["stage_rows"][1]["reason"], "idle_timeout")

    def test_open_or_orphan_idle_and_session_reuse_remain_unknown(self):
        rows = [session(), event(1, "worker_idle_begin", idle_id=1, state="loaded"), session(),
                event(4, "worker_idle_end", idle_id=1, ms=3000, reason="release")]
        report = analyze_ai_colorize(rows)
        self.assertEqual(len(report["idle_intervals"]), 2)
        self.assertTrue(all(not row["complete"] and row["ms"] is None for row in report["idle_intervals"]))
        self.assertTrue(any("idle interval" in warning for warning in report["warnings"]))

    def test_legacy_events_are_visible_without_guessed_page_adoption_or_idle(self):
        report = analyze_ai_colorize([event(1, "infer", key="same", ms=100),
                                      event(3, "infer", key="same", ms=100),
                                      event(4, "display_wait", idx=7, ms=200)])
        self.assertEqual(report["pages"], [])
        self.assertEqual(report["idle_intervals"], [])
        self.assertEqual(len(report["infer_rows"]), 2)
        self.assertEqual(report["wait_distribution"]["n"], 0)
        self.assertEqual(report["wait_distribution"]["legacy_unattributed"]["p50_ms"], 200)
        self.assertTrue(any("partial capture" in warning for warning in report["warnings"]))

    def test_duplicate_completion_and_missing_request_do_not_claim_applied(self):
        rows = [session()] + completed_page()
        rows.append(dict(rows[-1]))
        report = analyze_ai_colorize(rows)
        self.assertEqual(report["summary"]["completed"], 0)
        self.assertEqual(report["summary"]["applied"], 0)
        report = analyze_ai_colorize([session(), completed_page()[-1]])
        self.assertEqual(report["summary"]["applied"], 0)

    def test_malformed_identity_and_metrics_are_unknown_without_crash(self):
        rows = [session(), page(1, "page_request", trace=True),
                page(2, "page_complete", trace=True, route="memory", outcome="applied"),
                event(3, "infer", request_id=True, ms=float("nan")),
                event(4, "worker_idle_end", idle_id=0, ms=-1)]
        report = analyze_ai_colorize(rows)
        self.assertEqual(report["summary"]["applied"], 0)
        self.assertEqual(report["summary"]["unattributed_events"]["page_request"], 1)
        self.assertIsNone(report["infer_rows"][0]["ms"])
        with contextlib.redirect_stdout(io.StringIO()):
            cmd_ai_colorize(rows)

    def test_cli_json_and_existing_colorize_output_stay_independent(self):
        rows = [session()] + completed_page("disk")
        rows[-1].update(items_generation=2, texture_id="Managed(42)")
        rows.append(draw(1))
        rows.append(dict(cat="fs", kind="final_effect_worker", w=32, h=32, worker_ms=5, upload_ms=2))
        original = io.StringIO()
        with contextlib.redirect_stdout(original):
            cmd_colorize(rows)
        with writable_test_directory() as directory:
            path, output = directory / "tiny.jsonl", directory / "report.json"
            path.write_text("".join(json.dumps(row) + "\n" for row in rows), encoding="utf-8")
            stdout = io.StringIO()
            with mock.patch.object(sys, "argv", ["analyze_perf.py", str(path), "ai-colorize", "--json-out", str(output)]), contextlib.redirect_stdout(stdout):
                main()
            report = json.loads(output.read_text(encoding="utf-8"))
            self.assertEqual(report["summary"]["routes"], dict(disk=1))
            self.assertEqual(report["pages"][0]["first_display_t"], 1)
            self.assertIn("route=disk", stdout.getvalue())
            self.assertIn("first_display_t=1.000", stdout.getvalue())
            unchanged = io.StringIO()
            with mock.patch.object(sys, "argv", ["analyze_perf.py", str(path), "colorize"]), contextlib.redirect_stdout(unchanged):
                main()
            self.assertEqual(original.getvalue(), unchanged.getvalue())


if __name__ == "__main__":
    unittest.main()
