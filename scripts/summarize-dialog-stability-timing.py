#!/usr/bin/env python3
"""Summarize dialog timing records without third-party packages."""
import argparse
from collections import defaultdict
from pathlib import Path
import re


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("logs", nargs="+", type=Path)
    parser.add_argument("--repo-root", type=Path, default=Path(__file__).resolve().parent.parent)
    args = parser.parse_args()
    source = (args.repo_root / "src/app/tests/dialog_stability/mod.rs").read_text(encoding="utf-8")
    stage1 = set(re.findall(r'dialog_stability_\w+\s*=>\s*"(\w+)"', source))
    if len(stage1) != 17:
        parser.error("expected exactly 17 routine App cases")
    categories = ("setup", "open", "idle", "hover", "press", "scroll", "phase")
    rows = []
    for path in args.logs:
        for line in path.read_text(encoding="utf-8-sig", errors="replace").splitlines():
            at = line.find("timing case=")
            if at < 0:
                continue
            values = dict(re.findall(r"(\w+)=([^\s]+)", line[at:]))
            try:
                times = {key: float(values[key + "_s"]) for key in categories}
                rows.append((values["case"], values["screen"], times))
            except (KeyError, ValueError) as error:
                parser.error(f"invalid timing record in {path}: {error}")
    if not rows:
        parser.error("no timing records")
    totals = defaultdict(float)
    cases = defaultdict(float)
    for case, screen, times in rows:
        cases[case] += sum(times.values())
        for key, value in times.items():
            totals[key] += value
    print(f"records={len(rows)} cases={len(cases)} total_s={sum(totals.values()):.3f}")
    print(" ".join(f"{key}_s={totals[key]:.3f}" for key in categories))
    for label, selected in (("routine", stage1), ("release-only", set(cases) - stage1), ("release-full", set(cases))):
        durations = [value for name, value in cases.items() if name in selected]
        total = sum(durations)
        longest = max(durations, default=0)
        print(f"group={label} cases={len(durations)} total_s={total:.3f} longest_s={longest:.3f} parallel12_s={max(total / 12, longest):.3f}")
    slow = sorted(cases.items(), key=lambda pair: (-pair[1], pair[0]))
    for name, seconds in slow[:10]:
        print(f"top case={name} total_s={seconds:.3f}")
    for name, seconds in slow:
        if seconds > 60:
            print(f"over60 case={name} total_s={seconds:.3f}")
    print("Estimates exclude tests without timing records and runner contention.")


if __name__ == "__main__":
    main()
