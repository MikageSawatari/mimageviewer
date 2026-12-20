#!/usr/bin/env python3
"""Summarize where a nextest lib run spends its time (reads junit.xml only).

Usage: python scripts/analyze_nextest_junit.py <junit.xml> [--nextest-toml .config/nextest.toml]
       [--threads 12] [--depth 2] [--top 30] [--json out.json]

Uses each testcase's start timestamp and duration. GPU-group membership is
approximated from the test() predicates in the gpu override of nextest.toml
(the kind(test)&binary(...) clause never matches the lib binary).
"""
import argparse
import bisect
import collections
import datetime as dt
import json
import re
import sys
import xml.etree.ElementTree as ET


def parse_cases(path):
    cases = []
    for _, el in ET.iterparse(path, events=("end",)):
        if el.tag != "testcase":
            continue
        if el.find("skipped") is not None:
            el.clear()
            continue
        start = dt.datetime.fromisoformat(el.get("timestamp")).timestamp()
        dur = float(el.get("time"))
        cases.append((el.get("name"), start, dur))
        el.clear()
    return cases


def gpu_predicates(toml_path):
    text = open(toml_path, encoding="utf-8").read()
    blocks = re.findall(r"\[\[profile\.default\.overrides\]\]\s*filter\s*=\s*'''(.*?)'''\s*\n(.*?)(?=\n\[|\Z)", text, re.S)
    exact, regexes = set(), []
    for filt, body in blocks:
        if 'test-group = "gpu"' not in body and "test-group = 'gpu'" not in body:
            continue
        for line in filt.splitlines():
            line = line.strip().lstrip("|").strip()
            if line.startswith("(kind(test)"):
                continue  # integration / vendor binaries only
            for m in re.finditer(r"test\(=([^)]+)\)", line):
                exact.add(m.group(1))
            for m in re.finditer(r"test\(/(.*?)/\)", line):
                regexes.append(re.compile(m.group(1)))
    return exact, regexes


def is_gpu(name, exact, regexes):
    return name in exact or any(r.search(name) for r in regexes)


def module_of(name, depth):
    parts = name.split("::")[:-1]
    return "::".join(parts[:depth]) + "::" if parts else "(root)"


def concurrency_profile(intervals, t0, t1, step=1.0):
    """Return list of (time, running) sampled every `step` seconds."""
    events = []
    for s, e in intervals:
        events.append((s, 1))
        events.append((e, -1))
    events.sort()
    # exact busy integral
    busy = 0.0
    run = 0
    last = t0
    samples = []
    ei = 0
    t = t0
    while t <= t1:
        while ei < len(events) and events[ei][0] <= t:
            busy += run * (events[ei][0] - last)
            last = events[ei][0]
            run += events[ei][1]
            ei += 1
        samples.append((t - t0, run))
        t += step
    return samples


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("junit")
    ap.add_argument("--nextest-toml", default=".config/nextest.toml")
    ap.add_argument("--threads", type=int, default=12)
    ap.add_argument("--depth", type=int, default=2)
    ap.add_argument("--top", type=int, default=30)
    ap.add_argument("--json")
    a = ap.parse_args()

    cases = parse_cases(a.junit)
    exact, regexes = gpu_predicates(a.nextest_toml)
    t0 = min(s for _, s, _ in cases)
    t1 = max(s + d for _, s, d in cases)
    wall = t1 - t0
    total = sum(d for *_, d in cases)
    n = len(cases)
    print(f"tests={n} wall={wall:.1f}s sum={total:.1f}s sum/{a.threads}={total / a.threads:.1f}s "
          f"utilization={total / (wall * a.threads) * 100:.1f}%")
    durs = sorted(d for *_, d in cases)
    pct = lambda p: durs[min(n - 1, int(p * n))]
    print(f"duration p10={pct(.1):.3f} p50={pct(.5):.3f} p90={pct(.9):.3f} p99={pct(.99):.3f} max={durs[-1]:.1f}")
    for lim in (0.2, 0.5, 1, 5, 10, 30, 60):
        sel = [d for d in durs if d >= lim]
        print(f"  >= {lim:>4}s: {len(sel):6d} tests, {sum(sel):8.1f}s ({sum(sel) / total * 100:4.1f}%)")
    fixed = pct(.1) * n
    print(f"fixed-cost estimate p10*n = {fixed:.0f}s ({fixed / total * 100:.1f}% of sum)")

    # modules
    for depth in sorted({1, a.depth, a.depth + 1}):
        mods = collections.defaultdict(lambda: [0, 0.0])
        for name, _, d in cases:
            m = module_of(name, depth)
            mods[m][0] += 1
            mods[m][1] += d
        print(f"\n== modules depth {depth} (top 30 by seconds) ==")
        for m, (c, s) in sorted(mods.items(), key=lambda kv: -kv[1][1])[:30]:
            print(f"{s:9.1f}s {s / total * 100:5.1f}% {c:6d} tests avg {s / c:6.3f}s  {m}")

    print(f"\n== top {a.top} tests ==")
    for name, s, d in sorted(cases, key=lambda c: -c[2])[:a.top]:
        g = " [gpu]" if is_gpu(name, exact, regexes) else ""
        print(f"{d:8.1f}s start+{s - t0:7.1f}s end+{s + d - t0:7.1f}s{g} {name}")

    # GPU group
    gpu = [(nm, s, d) for nm, s, d in cases if is_gpu(nm, exact, regexes)]
    gsum = sum(d for *_, d in gpu)
    print(f"\n== gpu group == tests={len(gpu)} sum={gsum:.1f}s sum/2={gsum / 2:.1f}s "
          f"first_start=+{min(s for _, s, _ in gpu) - t0:.1f}s last_end=+{max(s + d for _, s, d in gpu) - t0:.1f}s")
    gprof = concurrency_profile([(s, s + d) for _, s, d in gpu], t0, t1)
    at2 = sum(1 for _, r in gprof if r >= 2)
    print(f"  seconds with 2 gpu tests running: {at2}s; with >=1: {sum(1 for _, r in gprof if r >= 1)}s")

    # concurrency over time (overall)
    prof = concurrency_profile([(s, s + d) for _, s, d in cases], t0, t1)
    idle = sum(max(0, a.threads - r) for _, r in prof)
    print(f"\n== slots == idle slot-seconds={idle:.0f} ({idle / (len(prof) * a.threads) * 100:.1f}% of {len(prof)}s x {a.threads})")
    # tail: first time running drops below threads and stays below
    below = None
    for t, r in reversed(prof):
        if r >= a.threads:
            break
        below = t
    if below is not None:
        tail = [x for x in prof if x[0] >= below]
        tidle = sum(max(0, a.threads - r) for _, r in tail)
        print(f"  tail: from +{below:.0f}s to end ({wall - below:.0f}s), fewer than {a.threads} running; idle slot-s in tail={tidle:.0f}")
        running_in_tail = [(nm, s, d) for nm, s, d in cases if s + d >= t0 + below]
        print("  tests still running when the tail starts (longest remaining first):")
        for nm, s, d in sorted(running_in_tail, key=lambda c: -(c[1] + c[2]))[:15]:
            if s <= t0 + below:
                g = " [gpu]" if is_gpu(nm, exact, regexes) else ""
                print(f"    {d:7.1f}s ends +{s + d - t0:7.1f}s{g} {nm}")
    # idle by minute
    print("  idle slots per minute:")
    for m in range(0, int(wall // 60) + 1):
        seg = [r for t, r in prof if m * 60 <= t < (m + 1) * 60]
        if seg:
            gseg = [r for t, r in gprof if m * 60 <= t < (m + 1) * 60]
            print(f"    min {m:2d}: avg running {sum(seg) / len(seg):5.2f}, gpu avg {sum(gseg) / max(1, len(gseg)):4.2f}")

    if a.json:
        json.dump({"wall": wall, "sum": total, "tests": n, "idle_slot_seconds": idle}, open(a.json, "w"))


if __name__ == "__main__":
    sys.exit(main())
