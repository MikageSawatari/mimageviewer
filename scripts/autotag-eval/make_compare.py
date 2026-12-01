"""Build a local comparison page from run_tagger.py results (AT0).

Writes compare.html and small thumbnails into the run folder (outside the
repository). The page contains tags of the user's images: do not commit it or
publish it.
"""

from __future__ import annotations

import argparse
import csv
import html
import json
import statistics
from pathlib import Path

from PIL import Image

GENERAL_SHOW = 0.35
CHARACTER_SHOW = 0.50
GENERAL_MAX = 30


def gpu_peak_mib(csv_path: Path) -> float | None:
    if not csv_path.exists():
        return None
    with csv_path.open(encoding="ascii") as f:
        vals = [int(r["proc_dedicated"]) for r in csv.DictReader(f)]
    return round(max(vals) / 1024 / 1024, 0) if vals else None


def chip(name: str, score: float, cls: str) -> str:
    return f'<span class="{cls}" title="{score:.3f}">{html.escape(name)} <small>{score:.2f}</small></span>'


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--run-dir", required=True, type=Path)
    ap.add_argument("--inputs-dir", required=True, type=Path)
    args = ap.parse_args()

    runs = []
    for p in sorted(args.run_dir.glob("*.json")):
        d = json.loads(p.read_text(encoding="utf-8"))
        d["_peak"] = gpu_peak_mib(p.with_suffix(".gpu.csv"))
        runs.append(d)

    summary = ["<tr><th>model</th><th>provider</th><th>n</th><th>load s</th><th>infer ms (median / max)</th>"
               "<th>decode ms median</th><th>preprocess ms median</th><th>GPU dedicated peak MiB</th></tr>"]
    for d in runs:
        inf = [r["infer_ms"] for r in d["images"]]
        summary.append(
            f"<tr><td>{d['model']}</td><td>{d['provider']}</td><td>{len(inf)}</td><td>{d['load_s']}</td>"
            f"<td>{statistics.median(inf):.1f} / {max(inf):.1f}</td>"
            f"<td>{statistics.median(r['decode_ms'] for r in d['images']):.0f}</td>"
            f"<td>{statistics.median(r['preprocess_ms'] for r in d['images']):.0f}</td>"
            f"<td>{d['_peak'] if d['_peak'] is not None else '-'}</td></tr>"
        )

    gpu_runs = [d for d in runs if d["provider"] == "dml"]
    thumbs = args.run_dir / "thumbs"
    thumbs.mkdir(exist_ok=True)
    rows = []
    for i, base in enumerate(gpu_runs[0]["images"]):
        f = base["file"]
        t = thumbs / (Path(f).stem + ".jpg")
        if not t.exists():
            im = Image.open(args.inputs_dir / f)
            im.thumbnail((320, 320))
            im.convert("RGB").save(t, quality=85)
        cells = [f'<td class="img"><img src="thumbs/{html.escape(t.name)}"><div>{html.escape(f)}</div></td>']
        for d in gpu_runs:
            r = d["images"][i]
            assert r["file"] == f
            rt = max(r["ratings"].items(), key=lambda kv: kv[1])
            chars = [chip(n, s, "c") for n, s in r["character"] if s >= CHARACTER_SHOW]
            weak = [chip(n, s, "cw") for n, s in r["character"] if 0.2 <= s < CHARACTER_SHOW][:3]
            gen = [chip(n, s, "g") for n, s in r["general"] if s >= GENERAL_SHOW][:GENERAL_MAX]
            cells.append(
                f"<td><div class='r'>rating: {rt[0]} {rt[1]:.2f}</div>"
                f"<div>{''.join(chars) or '<i>character なし</i>'} {''.join(weak)}</div>"
                f"<div>{''.join(gen)}</div></td>"
            )
        rows.append("<tr>" + "".join(cells) + "</tr>")

    head = "<tr><th>image</th>" + "".join(f"<th>{d['model']}</th>" for d in gpu_runs) + "</tr>"
    page = f"""<!doctype html><meta charset="utf-8"><title>AT0 tagger compare</title>
<style>
body{{font:13px sans-serif;margin:16px}} table{{border-collapse:collapse}} td,th{{border:1px solid #ccc;padding:4px;vertical-align:top}}
td.img img{{max-width:240px}} td.img div{{font-size:11px;word-break:break-all;max-width:240px}}
span{{display:inline-block;margin:1px;padding:0 4px;border-radius:3px}} .g{{background:#eef}} .c{{background:#fd9;font-weight:bold}}
.cw{{background:#eee;color:#777}} .r{{color:#a00}} small{{color:#666}}
</style>
<h1>AT0 tagger compare</h1>
<p>表示: character は {CHARACTER_SHOW} 以上 (灰色は 0.2〜{CHARACTER_SHOW} の上位 3 つ)、general は {GENERAL_SHOW} 以上の上位 {GENERAL_MAX}。数字は確からしさ。</p>
<table>{''.join(summary)}</table><br>
<table>{head}{''.join(rows)}</table>
"""
    (args.run_dir / "compare.html").write_text(page, encoding="utf-8")
    print(args.run_dir / "compare.html")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
