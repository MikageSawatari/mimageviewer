"""Analyse the sub-PC2 UI responsiveness A/B runs of section 1.926 stage 1.

Usage: python analyze_ui926.py <results folder> [...]
Each run folder holds run.json and logs/v2/perf_events.jsonl.
"""
import json
import os
import statistics as st
import sys
from collections import defaultdict


def pct(values, p):
    if not values:
        return float("nan")
    v = sorted(values)
    return v[min(len(v) - 1, int(len(v) * p))]


def load(path):
    rows = []
    with open(path, encoding="utf-8", errors="replace") as f:
        for line in f:
            line = line.strip()
            if not line:
                continue
            try:
                rows.append(json.loads(line))
            except json.JSONDecodeError:
                pass
    return rows


def steps(events):
    out = {}
    for e in events:
        if e.get("cat") == "test_script" and e.get("kind") == "step":
            msg = str(e.get("message", ""))
            out.setdefault(msg, e["t"])
    return out


def analyse(run_dir):
    meta = json.load(open(os.path.join(run_dir, "run.json"), encoding="utf-8-sig"))
    perf = os.path.join(run_dir, "logs", "v2", "perf_events.jsonl")
    if not os.path.exists(perf):
        return meta, None
    ev = load(perf)
    s = steps(ev)
    t0 = s.get("ui926: phase steady begin")
    t1 = s.get("ui926: phase settle begin")
    t2 = max((t for m, t in s.items() if m.startswith("ui926: phase settle end")), default=None)
    turns = sorted(t for m, t in s.items() if m.startswith("ui926: turn "))
    if t0 is None or t2 is None:
        return meta, {"error": "phase markers missing", "steps": sorted(s)}
    win = [e for e in ev if t0 <= e.get("t", -1) <= t2]
    frames = sorted(e["t"] for e in win if e.get("cat") == "frame" and e.get("kind") == "begin")
    gaps = [(b - a) * 1000 for a, b in zip(frames, frames[1:])]
    upd = [float(e["prev_update_ms"]) for e in win
           if e.get("cat") == "frame" and e.get("kind") == "begin" and e.get("prev_update_ms") is not None]
    ai = defaultdict(list)
    for e in win:
        if e.get("cat") == "ai":
            ai[e.get("kind")].append(e)
    cancels = sorted(e["t"] for e in ai.get("upscale_cancel", []))
    ends = sorted(e["t"] for e in ai.get("upscale_end", []))
    begins = sorted(e["t"] for e in ai.get("upscale_begin", []))
    # Cancel latency: for each turn, the first upscale_cancel after it and before the next turn.
    lat = []
    for k, t in enumerate(turns):
        nxt = turns[k + 1] if k + 1 < len(turns) else t2
        c = [x for x in cancels if t <= x < nxt]
        if c:
            lat.append((c[0] - t) * 1000)
    thumbs = sorted(e["t"] for e in win if e.get("cat") == "thumb" and e.get("kind") == "decode_end")
    thumbs_all = [e for e in ev if e.get("cat") == "thumb" and e.get("kind") == "decode_end"]
    nav = defaultdict(list)
    for e in win:
        if e.get("cat") == "nav" and str(e.get("kind", "")).endswith("_end") and e.get("ms") is not None:
            nav[e["kind"]].append(float(e["ms"]))
    # Busy span: from the first upscale_begin to the last end/cancel in the window.
    busy = None
    if begins:
        last = max(ends + cancels) if (ends or cancels) else None
        if last:
            busy = (last - begins[0]) * 1000
    res = {
        "window_s": t2 - t0,
        "frames": len(frames),
        "gap_p50": pct(gaps, 0.5), "gap_p95": pct(gaps, 0.95), "gap_p99": pct(gaps, 0.99),
        "gap_max": max(gaps) if gaps else float("nan"),
        "gaps_ge_50": sum(1 for g in gaps if g >= 50), "gaps_ge_100": sum(1 for g in gaps if g >= 100),
        "upd_p50": pct(upd, 0.5), "upd_p95": pct(upd, 0.95), "upd_p99": pct(upd, 0.99),
        "upd_max": max(upd) if upd else float("nan"), "upd_ge_33": sum(1 for u in upd if u >= 33),
        "upscale_begin": len(begins), "upscale_end": len(ends), "upscale_cancel": len(cancels),
        "cancel_latency_ms": lat, "busy_ms": busy,
        "thumb_decodes_in_window": len(thumbs), "thumb_decodes_total": len(thumbs_all),
        "thumb_rate_per_s": len(thumbs) / (t2 - t0) if t2 > t0 else float("nan"),
        "nav": {k: (len(v), st.median(v), max(v)) for k, v in nav.items()},
        "turns": len(turns),
    }
    return meta, res


def main():
    rows = []
    for root in sys.argv[1:]:
        for name in sorted(os.listdir(root)):
            d = os.path.join(root, name)
            if os.path.isfile(os.path.join(d, "run.json")):
                rows.append((name,) + analyse(d))
    groups = defaultdict(lambda: defaultdict(list))
    for name, meta, res in rows:
        print(f"== {name} exit={meta.get('exit_code')} timed_out={meta.get('timed_out')} "
              f"pack_changed={len(meta.get('linked_pack_changed') or [])}")
        if res is None:
            print("   no perf log")
            continue
        if "error" in res:
            print("  ", res)
            continue
        print("   frames={frames} gap p50/p95/p99/max={gap_p50:.1f}/{gap_p95:.1f}/{gap_p99:.1f}/{gap_max:.1f} "
              ">=50:{gaps_ge_50} >=100:{gaps_ge_100}".format(**res))
        print("   update p50/p95/p99/max={upd_p50:.1f}/{upd_p95:.1f}/{upd_p99:.1f}/{upd_max:.1f} >=33:{upd_ge_33}".format(**res))
        print("   upscale begin/end/cancel={upscale_begin}/{upscale_end}/{upscale_cancel} busy_ms={busy_ms} "
              "cancel_latency={lat}".format(lat=[round(x, 1) for x in res['cancel_latency_ms']], **res))
        print("   thumbs window={thumb_decodes_in_window} total={thumb_decodes_total} rate={thumb_rate_per_s:.1f}/s".format(**res))
        for k, (n, med, mx) in sorted(res["nav"].items()):
            print(f"   nav {k}: n={n} median={med:.1f} max={mx:.1f}")
        if name.split("-")[1].startswith("r"):
            key = (meta["backend"], meta["label"])
            for f in ("gap_p95", "gap_p99", "gap_max", "gaps_ge_100", "upd_p95", "upd_p99", "upd_max",
                      "upd_ge_33", "thumb_rate_per_s", "busy_ms"):
                if res.get(f) is not None:
                    groups[key][f].append(res[f])
            groups[key]["cancel_latency_ms"].extend(res["cancel_latency_ms"])
    print("\n== summary (measured rounds, medians across runs; cancel latency pooled)")
    for key in sorted(groups):
        g = groups[key]
        parts = []
        for f, v in g.items():
            if not v:
                continue
            if f == "cancel_latency_ms":
                parts.append(f"cancel_ms med={st.median(v):.1f} max={max(v):.1f} n={len(v)}")
            else:
                parts.append(f"{f}={st.median(v):.1f}")
        print(" ", key, " ".join(parts))


if __name__ == "__main__":
    main()
