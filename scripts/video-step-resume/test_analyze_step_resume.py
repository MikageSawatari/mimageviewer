import csv
import json
from pathlib import Path
import unittest
import uuid

from analyze_step_resume import CASES, analyze, read_events, write_reports


META = dict(condition="effects-on", video="1080p_h264_30fps_gop30_aac.mp4",
            fps=30, result="completed")


def ev(t, cat, kind, **extra):
    return dict(t=t, cat=cat, kind=kind, **extra)


def marker(t, case, phase):
    return ev(t, "test_script", "step", message=f"step-resume {case} 1 {phase}")


def present(t, pts, playing=True, serial=2):
    return ev(t, "native_presenter", "fullscreen_present", pts=pts,
              seek_serial=serial, source_epoch=1, clock_now=pts,
              audio_audible_pts=pts - 0.05, playing=playing)


def log(case="pause", *, audio=True):
    events = [ev(0, "session", "start"),
              ev(0.1, "audio_dsp", "handoff_reset", stage="user_vst", latency_frames=4800,
                 acknowledged=True), marker(1, case, "pause_before"), present(1.5, 10.0),
              marker(2, case, "begin")]
    if case != "pause":
        events += [marker(2.01, case, "move_1_before"),
                   ev(2.02, "video", "seek_override_set", seek_kind="frame_step",
                      direction=1, serial=2), marker(2.03, case, "move_1_after")]
    events += [marker(2.1, case, "play_before"),
               ev(2.2, "video", "play_requested", seek_serial=2,
                  clock_now=10., engine_state="Seeking" if case != "pause" else "Paused",
                  last_displayed_pts=10., frame_step_active=case != "pause",
                  is_seeking=case != "pause", audio_audible_pts=9.9 if audio else None,
                  video_rx_len=5),
               marker(2.21, case, "play_after"),
               present(2.25, 10.0, False),  # repeat: does not count as a picture change
               ev(2.3, "video", "playing_entered", seek_serial=2, anchor_pts=10.,
                  source="audio" if audio else "wall", frame_step_active=case != "pause",
                  last_displayed_pts=10., audio_audible_pts=9.8 if audio else None,
                  audio_anchor_pts=9.7 if audio else None),
               present(2.5, 10.033),
               present(2.6, 10.033),  # duplicate inside a long picture gap
               ev(2.7, "native_presenter", "late_drop", pts=10.066),
               present(3.0, 10.1),
               present(3.6, 10.2),
               marker(3.9, case, "end")]
    return events


def first_row(events, case="pause", errors=()):
    return next(row for row in analyze(events, META, errors)
                if row["case"] == case and row["round"] == 1)


class AnalyzerTest(unittest.TestCase):
    def test_times_duplicate_pts_and_two_windows(self):
        row = first_row(log())
        self.assertEqual(row["status"], "成立")
        self.assertAlmostEqual(row["first_change_ms"], 300)
        self.assertAlmostEqual(row["playing_entered_ms"], 100)
        self.assertAlmostEqual(row["max_gap_ms"], 600)
        self.assertAlmostEqual(row["stopped_frames"], 18)
        self.assertAlmostEqual(row["max_gap_after_playing_ms"], 600)
        self.assertAlmostEqual(row["picture_minus_audio_ms"], 200)
        self.assertAlmostEqual(row["picture_minus_audio_anchor_ms"], 300)
        self.assertEqual(row["late_drop"], 1)

    def test_immediate_step_can_present_before_playing(self):
        case = "forward_1_immediate"
        events = log(case)
        events.insert(8, present(2.22, 10.02, False))
        events.sort(key=lambda e: e["t"])
        row = first_row(events, case)
        self.assertEqual(row["status"], "成立")
        self.assertEqual(row["accepted_seeks"], 1)
        self.assertAlmostEqual(row["first_change_ms"], 20)
        self.assertFalse(row["first_change_playing"])

    def test_audio_unavailable_is_not_zero(self):
        row = first_row(log(audio=False))
        self.assertEqual(row["status"], "成立")
        self.assertNotIn("picture_minus_audio_ms", row)
        self.assertIn("unavailable", row["audio_offset_reason"])

    def test_condition_and_reset_position_are_checked(self):
        events = [e for e in log() if e["kind"] != "handoff_reset"]
        row = first_row(events)
        self.assertEqual(row["status"], "不成立")
        self.assertIn("positive user VST latency", row["reason"])
        self.assertAlmostEqual(row["first_change_ms"], 300)
        events = log()
        next(e for e in events if e["kind"] == "fullscreen_present")["pts"] = 0.5
        row = first_row(events)
        self.assertIn("outside reset range", row["reason"])

    def test_missing_trials_and_missing_entry(self):
        rows = analyze(log(), META)
        self.assertEqual(len(rows), len(CASES) * 6)
        self.assertEqual(sum(row["status"] == "成立" for row in rows), 1)
        self.assertIn("missing or duplicate markers", rows[1]["reason"])
        events = [e for e in log() if e["kind"] != "playing_entered"]
        row = first_row(events)
        self.assertEqual(row["status"], "不成立")
        self.assertIn("missing playing_entered", row["reason"])

    def test_rejected_step_short_window_and_dropped_log(self):
        case = "forward_1_immediate"
        events = [e for e in log(case) if e["kind"] != "seek_override_set"]
        self.assertIn("no accepted frame-step seek", first_row(events, case)["reason"])
        events = log()
        events[-1]["t"] = 3.1
        events.sort(key=lambda e: e["t"])
        self.assertIn("observation shorter", first_row(events)["reason"])
        events = log()
        events.append(ev(4.0, "log", "records_dropped", sink="perf", first_t=2.3, last_t=2.4))
        self.assertIn("perf records dropped", first_row(events)["reason"])

    def test_no_changed_picture_is_censored(self):
        events = log()
        for event in events:
            if event["kind"] == "fullscreen_present":
                event["pts"] = 10.0
        row = first_row(events)
        self.assertIn("right-censored", row["reason"])
        self.assertAlmostEqual(row["max_gap_ms"], 1500)
        self.assertNotIn("first_change_ms", row)

    def test_runner_reads_versioned_normal_log_and_explicit_perf(self):
        source = Path(__file__).with_name("run-step-resume.ps1").read_text(encoding="utf-8-sig")
        self.assertIn('Join-Path $logDir "v2\\$name"', source)
        self.assertIn("'--perf-log-path', (Quote-Argument $perfPath)", source)
        self.assertIn("Log file not found:", source)

    def test_jsonl_and_reports(self):
        # Use ordinary directory permissions (Python 3.13's mkdtemp uses a
        # restricted ACL on Windows that is inaccessible in the dev sandbox).
        root = Path(__file__).resolve().parent / (".test-" + uuid.uuid4().hex)
        root.mkdir()
        try:
            path = root / "perf_events.jsonl"
            path.write_text("\n".join(json.dumps(e) for e in reversed(log())) + "\n",
                            encoding="utf-8")
            events, errors = read_events(path)
            self.assertFalse(errors)
            self.assertEqual(first_row(events)["status"], "成立")
            rows = analyze(events, META)
            write_reports(rows, Path(root))
            with (Path(root) / "step-resume.csv").open(encoding="utf-8-sig") as stream:
                self.assertEqual(len(list(csv.DictReader(stream))), len(CASES) * 6)
            with (Path(root) / "step-resume-summary.csv").open(encoding="utf-8-sig") as stream:
                summary = next(csv.DictReader(stream))
                self.assertEqual(summary["valid"], "1")
                self.assertEqual(summary["invalid"], "5")
            self.assertIn("不成立", (Path(root) / "step-resume.md").read_text(encoding="utf-8"))
            with path.open("a", encoding="utf-8") as stream:
                stream.write("{\n")
            events, errors = read_events(path)
            self.assertTrue(errors)
            self.assertEqual(first_row(events, errors=errors)["status"], "不成立")
        finally:
            for name in ("perf_events.jsonl", "step-resume.csv", "step-resume-summary.csv",
                         "step-resume.md"):
                (root / name).unlink(missing_ok=True)
            root.rmdir()


if __name__ == "__main__":
    unittest.main()
