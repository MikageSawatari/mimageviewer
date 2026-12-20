#!/usr/bin/env python3
"""Replay a nextest lib run's measured durations under different scheduling rules.

Usage: python scripts/simulate_nextest_schedule.py <run-dir-with-junit.xml-and-nextest.toml> [--threads 12]

Model (an approximation of nextest): tests are taken in order (priority, then
name); when a slot frees, the first test in the queue that may start does so,
skipping GPU tests while the gpu group is full. Durations are the measured ones,
so changes in per-test time caused by different contention are not modelled.
"""
import argparse
import heapq
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import analyze_nextest_junit as A  # noqa: E402


def simulate(tests, threads, gpu_cap):
    """tests: list of (name, dur, is_gpu) in queue order. Returns makespan."""
    queue = list(tests)
    running = []  # heap of (end, is_gpu)
    t = 0.0
    gpu_running = 0
    free = threads
    while queue or running:
        i = 0
        while free > 0 and i < len(queue):
            name, d, g = queue[i]
            if g and gpu_running >= gpu_cap:
                i += 1
                continue
            queue.pop(i)
            heapq.heappush(running, (t + d, g))
            free -= 1
            gpu_running += g
        end, g = heapq.heappop(running)
        t = end
        free += 1
        gpu_running -= g
        while running and running[0][0] <= t:
            _, g2 = heapq.heappop(running)
            free += 1
            gpu_running -= g2
    return t


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("run_dir")
    ap.add_argument("--threads", type=int, default=12)
    a = ap.parse_args()
    run = Path(a.run_dir)
    cases = A.parse_cases(str(run / "junit.xml"))
    ex, rx = A.gpu_predicates(str(run / "nextest.toml"))
    t0 = min(s for _, s, _ in cases)
    # priority-100 tests are the ones that started out of name order at t0
    prio = {n for n, s, d in cases if s - t0 < 1.0}
    rows = [(n, d, A.is_gpu(n, ex, rx)) for n, s, d in cases]
    by_name = sorted(rows, key=lambda r: r[0])
    p100 = [r for r in by_name if r[0] in prio]
    rest = [r for r in by_name if r[0] not in prio]
    actual = max(s + d for _, s, d in cases) - t0
    total = sum(d for _, d, _ in rows)
    print(f"actual wall {actual:.0f}s, sum/{a.threads} {total / a.threads:.0f}s, priority-start tests {len(p100)}")

    def show(label, order, cap=2, threads=a.threads):
        print(f"{simulate(order, threads, cap):7.0f}s  {label}")

    show("current order (priority, then name)", p100 + rest)
    gpu_first = [r for r in rest if r[2]]
    cpu_rest = [r for r in rest if not r[2]]
    show("GPU group first (after the priority tests)", p100 + gpu_first + cpu_rest)
    show("GPU group first, before the priority tests", gpu_first + p100 + cpu_rest)
    show("longest-first for every test (LPT)", p100 + sorted(rest, key=lambda r: (not r[2], -r[1])))
    show("current order, gpu cap 3", p100 + rest, cap=3)
    show("current order, gpu cap 4", p100 + rest, cap=4)
    show("GPU first, gpu cap 3", p100 + gpu_first + cpu_rest, cap=3)
    # heavy tests >= 30s also moved to the front (like the priority list)
    heavy = {r[0] for r in rest if r[1] >= 30}
    show("GPU first + all >=30s tests at the front", p100 + [r for r in rest if r[0] in heavy] + gpu_first + [r for r in cpu_rest if r[0] not in heavy])
    for lim in (20, 30):
        hv = {r[0] for r in rest if r[1] >= lim}
        show(f"GPU first, then all >={lim}s tests, then the rest", p100 + gpu_first + [r for r in cpu_rest if r[0] in hv] + [r for r in cpu_rest if r[0] not in hv])
    vus = [r for r in cpu_rest if r[0].startswith("video::upscale::job::")]
    show("GPU first, then video::upscale::job::, then the rest", p100 + gpu_first + vus + [r for r in cpu_rest if r not in vus])


if __name__ == "__main__":
    sys.exit(main())
