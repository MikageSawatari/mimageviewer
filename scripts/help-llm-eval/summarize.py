"""Summarize help LLM runs: retrieval recall, speed and GPU memory.

Used by docs/local-llm-help-1124-research.md.
  python -I summarize.py <run dir> [<run dir> ...]
"""
import csv
import json
import os
import statistics
import sys


def recall(recs, key, k, page=False):
    hit = 0
    n = 0
    for r in recs:
        if not r["gold"]:
            continue
        n += 1
        got = r["ret"][key][:k]
        if page:
            gold = {g.split("#")[0] for g in r["gold"]}
            got = {g.split("#")[0] for g in got}
        if set(got) & set(r["gold"] if not page else gold):
            hit += 1
    return f"{hit}/{n}"


def gpu(run):
    path = os.path.join(run, "gpu.csv")
    base = None
    bpath = os.path.join(run, "baseline.txt")
    if os.path.exists(bpath):
        base = int(open(bpath).read().strip().split("=")[1])
    proc = []
    adapter = []
    with open(path) as f:
        for row in csv.DictReader(f):
            proc.append(int(row["proc_dedicated"]))
            adapter.append(int(row["adapter_dedicated"]))
    gib = 1024 ** 3
    return {
        "proc_peak_gib": round(max(proc) / gib, 2) if proc else None,
        "adapter_rise_gib": round((max(adapter) - base) / gib, 2) if adapter and base else None,
    }


def main(runs):
    for run in runs:
        recs = [json.loads(l) for l in open(os.path.join(run, "results.jsonl"), encoding="utf-8")]
        load = open(os.path.join(run, "load.txt")).read().strip()
        a = [r["answer_call"]["timings"] for r in recs]
        t = [r["terms_call"]["timings"] for r in recs if r.get("terms_call")]
        print(f"## {os.path.basename(run)}  n={len(recs)}  {load}  gpu={gpu(run)}")
        for key in ("bigram", "terms_and", "terms_or", "hybrid", "pages", "merged"):
            if key not in recs[0]["ret"]:
                continue
            print(
                f"  {key:9s} top1={recall(recs, key, 1)} top3={recall(recs, key, 3)} "
                f"top5={recall(recs, key, 5)} page@5={recall(recs, key, 5, page=True)}"
            )
        later = a[1:] if len(a) > 1 else a
        print(
            "  answer: first prompt_ms={:.0f} (n={})  later prompt_ms median={:.0f} max={:.0f}  "
            "prompt_n median={}  gen tok/s median={:.1f}  gen_n median={}  wall median={:.1f}s".format(
                a[0]["prompt_ms"], a[0]["prompt_n"],
                statistics.median(x["prompt_ms"] for x in later),
                max(x["prompt_ms"] for x in later),
                statistics.median(x["prompt_n"] for x in a),
                statistics.median(x["predicted_per_second"] for x in a),
                statistics.median(x["predicted_n"] for x in a),
                statistics.median(r["answer_call"]["wall_s"] for r in recs),
            )
        )
        if t:
            print(
                "  terms: wall median={:.2f}s  json_ok={}/{}".format(
                    statistics.median(r["terms_call"]["wall_s"] for r in recs if r.get("terms_call")),
                    sum(1 for r in recs if r["terms_json_ok"]), len(recs),
                )
            )


if __name__ == "__main__":
    main(sys.argv[1:])
