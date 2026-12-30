"""Analyze one or more run-step-resume.ps1 output directories, using perf t in seconds."""
import argparse
from collections import defaultdict
import csv
import json
import math
from pathlib import Path
from statistics import median

CASES = {
    "pause": 0,
    "forward_1": 1,
    "back_1": 1,
    "forward_5": 5,
    "back_5": 5,
    "forward_1_immediate": 1,
    "back_1_immediate": 1,
    "forward_10_rapid": 10,
    "jump_forward_medium": 1,
    "jump_back_medium": 1,
    "seek_back_5s": 1,
}
ROUNDS = 6
WINDOW = 1.5
METRICS = (
    "first_change_ms",
    "playing_entered_ms",
    "max_gap_ms",
    "stopped_frames",
    "max_gap_after_playing_ms",
    "stopped_frames_after_playing",
    "picture_minus_audio_ms",
    "picture_minus_audio_anchor_ms",
    "late_drop",
    "late_drop_after_playing",
)
FIELDS = (
    "condition", "video", "fps", "case", "round", "status", "reason", "run_result", "run_detail",
    "user_vst_latency_frames_max", "effetune_latency_frames_max",
    "request_t", "entered_t", "first_change_t", "request_seek_serial",
    "entered_seek_serial", "request_engine_state", "request_frame_step_active",
    "request_is_seeking", "entered_frame_step_active", "anchor_source",
    "request_clock_now", "request_last_displayed_pts", "request_audio_audible_pts",
    "request_video_rx_len", "entered_last_displayed_pts", "entered_audio_audible_pts",
    "entered_audio_anchor_pts", "entered_anchor_pts", "first_change_playing",
    "requested_moves", "accepted_seeks", "move_span_ms", "present_count",
    "paused_picture_pts", "audio_offset_reason",
) + METRICS


def is_event(event, cat, kind):
    return (event.get("cat"), event.get("kind")) == (cat, kind)


def number(value):
    return (isinstance(value, (int, float)) and not isinstance(value, bool)
            and math.isfinite(value))


def read_events(path):
    events = []
    errors = []
    try:
        with path.open(encoding="utf-8-sig") as stream:
            for line_no, line in enumerate(stream, 1):
                try:
                    event = json.loads(line)
                    if not isinstance(event, dict) or not number(event.get("t")):
                        raise ValueError("missing numeric t")
                    events.append(event)
                except (ValueError, TypeError) as exc:
                    errors.append(f"line {line_no}: {exc}")
    except (OSError, UnicodeError) as exc:
        errors.append(str(exc))
    # The async producer timestamps are rounded to milliseconds and delivery
    # order can differ. Preserve file order for equal timestamps.
    events.sort(key=lambda event: event["t"])
    return events, errors


def markers(events):
    grouped = defaultdict(lambda: defaultdict(list))
    for index, event in enumerate(events):
        if not is_event(event, "test_script", "step"):
            continue
        parts = str(event.get("message", "")).split()
        if len(parts) != 4 or parts[0] != "step-resume":
            continue
        _, case, round_text, phase = parts
        if case in CASES and round_text.isdecimal():
            grouped[case, int(round_text)][phase].append(index)
    return grouped


def pts_changed(first, second):
    return abs(first - second) > 0.000001


def max_picture_gap(presents, start, initial_pts):
    """Longest unchanged-picture span clipped to [start, start+WINDOW]."""
    end = start + WINDOW
    last_change = start
    last_pts = initial_pts
    longest = 0.0
    for event in presents:
        t, pts = event["t"], event["pts"]
        if t < start or t > end:
            continue
        if pts_changed(pts, last_pts):
            longest = max(longest, t - last_change)
            last_change, last_pts = t, pts
    return max(longest, end - last_change) * 1000


def dropped_in_interval(events, start, end):
    for event in events:
        if not is_event(event, "log", "records_dropped") or event.get("sink") != "perf":
            continue
        first, last = event.get("first_t"), event.get("last_t")
        if not number(first) or not number(last) or first <= end and last >= start:
            return True
    return False


def analyze_round(events, phases, meta, case, round_no, errors):
    row = dict(condition=meta["condition"], video=meta["video"], fps=meta["fps"],
               case=case, round=round_no, run_result=meta.get("result", "unknown"),
               run_detail=meta.get("detail", ""), requested_moves=CASES[case],
               user_vst_latency_frames_max=meta.get("user_vst_latency_frames_max"),
               effetune_latency_frames_max=meta.get("effetune_latency_frames_max"))
    reasons = []
    if errors:
        reasons.append("perf log unreadable or malformed: " + errors[0])
    required = ["pause_before", "begin"]
    for index in range(1, CASES[case] + 1):
        required.extend([f"move_{index}_before", f"move_{index}_after"])
    required += ["play_before", "play_after", "end"]
    missing = [stage for stage in required if len(phases.get(stage, [])) != 1]
    if missing:
        reasons.append("missing or duplicate markers: " + ", ".join(missing))
    if not missing:
        order = [phases[stage][0] for stage in required]
        if order != sorted(order):
            reasons.append("markers out of order")
    if reasons:
        return finish(row, reasons)
    if meta.get("condition_reason"):
        reasons.append(meta["condition_reason"])

    begin, play_before, end = (phases[stage][0] for stage in ("begin", "play_before", "end"))
    # Reset uses an engine-state observation, not a new position API. Check the
    # actual presented frame before measuring so a coalesced reset or EOF cannot
    # silently turn a middle-of-file trial into a boundary trial.
    pause_picture = next((e.get("pts") for e in reversed(events[:begin])
                          if is_event(e, "native_presenter", "fullscreen_present")), None)
    row["paused_picture_pts"] = pause_picture
    if not number(pause_picture) or not 8.0 <= pause_picture <= 20.0:
        reasons.append("paused picture missing or outside reset range 8..20s")
    span = events[begin:end + 1]
    end_t = events[end]["t"]
    if dropped_in_interval(events, events[begin]["t"], end_t):
        reasons.append("perf records dropped in trial")
    requests = [index for index in range(play_before, end + 1)
                if is_event(events[index], "video", "play_requested")]
    if len(requests) != 1:
        reasons.append(f"expected 1 play_requested, found {len(requests)}")
        return finish(row, reasons)
    request_index = requests[0]
    request = events[request_index]
    after_request = events[request_index + 1:end + 1]
    start = request["t"]
    row["request_t"] = start
    for field in ("seek_serial", "engine_state", "frame_step_active", "is_seeking",
                  "clock_now", "last_displayed_pts", "audio_audible_pts", "video_rx_len"):
        row["request_" + field] = request.get(field)
        if field not in request:
            reasons.append("missing play_requested." + field)
    if request.get("engine_state") not in ("Paused", "Seeking", "Buffering"):
        reasons.append("play was not requested from a stopped or preparing engine")

    seeks = [e for e in events[begin:request_index] if is_event(e, "video", "seek_override_set")]
    if case == "pause":
        matching_seeks = seeks
        if matching_seeks:
            reasons.append("baseline had a seek before play")
    elif case.startswith("jump_") or case == "seek_back_5s":
        matching_seeks = [e for e in seeks if e.get("seek_kind") == "precise"]
        if not matching_seeks:
            reasons.append("no accepted paused precise seek")
    else:
        direction = -1 if case.startswith("back") else 1
        matching_seeks = [e for e in seeks if e.get("seek_kind") == "frame_step"
                          and e.get("direction") == direction]
        if not matching_seeks:
            reasons.append("no accepted frame-step seek")
    row["accepted_seeks"] = len(matching_seeks)
    if len(seeks) != len(matching_seeks):
        reasons.append("unexpected seek kind or direction before play")
    if len(matching_seeks) > CASES[case]:
        reasons.append("more accepted seeks than requested moves")
    if CASES[case]:
        first_move = events[phases["move_1_before"][0]]["t"]
        last_move = events[phases[f"move_{CASES[case]}_after"][0]]["t"]
        row["move_span_ms"] = (last_move - first_move) * 1000

    entered_events = [e for e in after_request if is_event(e, "video", "playing_entered")]
    entered = entered_events[0] if entered_events else None
    if entered is None:
        reasons.append("missing playing_entered")
    else:
        row["entered_t"] = entered["t"]
        row["playing_entered_ms"] = (entered["t"] - start) * 1000
        for field in ("seek_serial", "frame_step_active", "last_displayed_pts",
                      "audio_audible_pts", "audio_anchor_pts", "anchor_pts"):
            row["entered_" + field] = entered.get(field)
            if field not in entered:
                reasons.append("missing playing_entered." + field)
        row["anchor_source"] = entered.get("source")
        if row["anchor_source"] not in ("audio", "wall"):
            reasons.append("missing or invalid playing_entered.source")
        if end_t + 0.001 < entered["t"] + WINDOW:
            reasons.append("observation shorter than 1.5s after Playing")
        picture = entered.get("last_displayed_pts")
        audible = entered.get("audio_audible_pts")
        audio_anchor = entered.get("audio_anchor_pts")
        if number(picture) and number(audible):
            row["picture_minus_audio_ms"] = (picture - audible) * 1000
        else:
            row["audio_offset_reason"] = "audible or displayed PTS unavailable at Playing"
        if number(picture) and number(audio_anchor):
            row["picture_minus_audio_anchor_ms"] = (picture - audio_anchor) * 1000

    if end_t + 0.001 < start + WINDOW:
        reasons.append("observation shorter than 1.5s after play request")
    presents = [e for e in after_request if is_event(e, "native_presenter", "fullscreen_present")]
    if any(not number(e.get("pts")) or not isinstance(e.get("playing"), bool)
           or not number(e.get("clock_now")) or "audio_audible_pts" not in e
           or "seek_serial" not in e or "source_epoch" not in e for e in presents):
        reasons.append("invalid or incomplete fullscreen_present fields")
        return finish(row, reasons)
    if len({e["source_epoch"] for e in presents}) > 1:
        reasons.append("multiple native sources in trial")
    row["present_count"] = sum(e["t"] <= start + WINDOW for e in presents)
    baseline = request.get("last_displayed_pts")
    if not number(baseline):
        reasons.append("missing displayed PTS at play request")
    else:
        first = next((e for e in presents if pts_changed(e["pts"], baseline)), None)
        if first is None:
            reasons.append("no changed picture before end marker (right-censored)")
        else:
            row["first_change_t"] = first["t"]
            row["first_change_ms"] = (first["t"] - start) * 1000
            row["first_change_playing"] = first["playing"]
        if end_t + 0.001 >= start + WINDOW:
            row["max_gap_ms"] = max_picture_gap(presents, start, baseline)
            row["stopped_frames"] = row["max_gap_ms"] * meta["fps"] / 1000
    if entered is not None and end_t + 0.001 >= entered["t"] + WINDOW:
        picture = entered.get("last_displayed_pts")
        if number(picture):
            row["max_gap_after_playing_ms"] = max_picture_gap(presents, entered["t"], picture)
            row["stopped_frames_after_playing"] = row["max_gap_after_playing_ms"] * meta["fps"] / 1000
        else:
            reasons.append("missing displayed PTS at Playing")
    drops = [e["t"] for e in span if is_event(e, "native_presenter", "late_drop")]
    if end_t + 0.001 >= start + WINDOW:
        row["late_drop"] = sum(start <= t <= start + WINDOW for t in drops)
    if entered is not None and end_t + 0.001 >= entered["t"] + WINDOW:
        row["late_drop_after_playing"] = sum(entered["t"] <= t <= entered["t"] + WINDOW for t in drops)
    if not row["present_count"]:
        reasons.append("no fullscreen_present in request window")
    return finish(row, reasons)


def finish(row, reasons):
    row["status"] = "不成立" if reasons else "成立"
    row["reason"] = "; ".join(reasons)
    return row


def analyze(events, meta, errors=()):
    meta = dict(meta)
    phases = markers(events)
    sessions = [e for e in events if is_event(e, "session", "start")]
    if len(sessions) != 1:
        errors = [*errors, f"expected 1 perf session, found {len(sessions)}"]
    for stage in ("user_vst", "effetune"):
        frames = [event["latency_frames"] for event in events
                  if (is_event(event, "audio_epoch", "plugin_reset")
                      or is_event(event, "audio_dsp", "handoff_reset"))
                  and event.get("stage") == stage and event.get("acknowledged") is True
                  and number(event.get("latency_frames"))]
        meta[stage + "_latency_frames_max"] = max(frames, default=None)
    # The test profile is supposed to have one latency-producing VST3 plugin.
    # A missing latency witness means the named condition has not been established.
    if meta["condition"] == "effects-on" and "_aac." in meta["video"]:
        if (meta["user_vst_latency_frames_max"] or 0) <= 0:
            meta["condition_reason"] = "effects-on: no acknowledged positive user VST latency"
    if meta["condition"] == "effects-off":
        if not any(is_event(event, "test_script", "step")
                   and event.get("message") == "step-resume effects_off_applied" for event in events):
            meta["condition_reason"] = "effects-off: missing FX bypass marker"
    return [
        analyze_round(events, phases.get((case, round_no), {}), meta, case, round_no, errors)
        for case in CASES for round_no in range(1, ROUNDS + 1)
    ]


def fmt(value):
    return f"{value:.2f}"


def write_reports(rows, output):
    output.mkdir(parents=True, exist_ok=True)
    with (output / "step-resume.csv").open("w", encoding="utf-8-sig", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=FIELDS)
        writer.writeheader()
        writer.writerows(rows)
    groups = defaultdict(list)
    for row in rows:
        groups[row["condition"], row["video"], row["case"]].append(row)
    lines = [
        "# §1.1390 コマ送り後の再生",
        "",
        "各指標は成立した回の件数・中央値・最大。空欄は観測値なし。",
        "不成立の部分値も CSV に残す。詳しい理由は末尾と CSV を参照。",
        "",
        "| 条件 | 動画 | case | 成立 | 不成立 | 指標 | 件数 | 中央値 | 最大 |",
        "|---|---|---|---:|---:|---|---:|---:|---:|",
    ]
    summaries = []
    for (condition, video, case), group in groups.items():
        valid = [row for row in group if row["status"] == "成立"]
        for metric in METRICS:
            values = [row[metric] for row in valid if number(row.get(metric))]
            summaries.append(dict(condition=condition, video=video, case=case,
                                  valid=len(valid), invalid=len(group)-len(valid),
                                  metric=metric, count=len(values),
                                  median=median(values) if values else None,
                                  maximum=max(values) if values else None))
            lines.append(f"| {condition} | {video} | {case} | {len(valid)} | "
                         f"{len(group) - len(valid)} | {metric} | {len(values)} | "
                         f"{fmt(median(values)) if values else ''} | "
                         f"{fmt(max(values)) if values else ''} |")
    lines += ["", "## 不成立", "", "| 条件 | 動画 | case | 回 | 理由 |",
              "|---|---|---|---:|---|"]
    for row in rows:
        if row["status"] == "不成立":
            reason = row["reason"].replace("|", "\\|").replace("\n", " ")
            lines.append(f"| {row['condition']} | {row['video']} | {row['case']} | "
                         f"{row['round']} | {reason} |")
    (output / "step-resume.md").write_text("\n".join(lines) + "\n", encoding="utf-8")
    with (output / "step-resume-summary.csv").open("w", encoding="utf-8-sig", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=("condition", "video", "case", "valid",
                                                    "invalid", "metric", "count", "median", "maximum"))
        writer.writeheader()
        writer.writerows(summaries)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("runs", nargs="+", type=Path, help="Runner output root(s)")
    parser.add_argument("--output", type=Path, help="Report output directory")
    args = parser.parse_args()
    if len(args.runs) > 1 and args.output is None:
        parser.error("--output is required when combining runs")
    rows = []
    for root in args.runs:
        manifests = sorted(root.glob("*/run.json"))
        if not manifests:
            parser.error(f"no per-video run.json under {root}")
        for path in manifests:
            meta = json.loads(path.read_text(encoding="utf-8-sig"))
            if not number(meta["fps"]) or meta["fps"] <= 0:
                parser.error(f"invalid fps in {path}")
            events, errors = read_events(path.parent / "perf_events.jsonl")
            rows.extend(analyze(events, meta, errors))
    output = args.output or args.runs[0]
    write_reports(rows, output)
    valid = sum(row["status"] == "成立" for row in rows)
    print(f"Trials: {len(rows)}, valid: {valid}, invalid: {len(rows)-valid}")
    print(f"Reports: {output / 'step-resume.md'}, {output / 'step-resume.csv'}")


if __name__ == "__main__":
    main()
