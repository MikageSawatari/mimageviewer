"""Score help answers by whether they lead the user to the right manual section.

Design in docs/local-llm-help-1124-research.md section 12: every answer shows the
cited sections first, then the other excerpts given to the model (up to 4 links
in all). When the excerpts have no answer, the model declines and the same
links are shown as "nearby sections".

Per answer variant (base / strong):
  first   the first link shown (first cited section, else the top excerpt) is a gold section
  cited   a cited section is gold
  shown   any shown link is gold
  decline the answer declined
For questions with no answer in the manual (empty gold), success is declining.

Usage: python -I -X utf8 score_guidance.py <results.jsonl> [--ids q20b,q24b,q26b]
"""
import argparse
import json
import re

# The 4B words its refusals in several ways; a product would ask for a fixed marker instead.
DECLINE = re.compile(r"見つかりませんでした|見つかりません|記載されていません|記述はありません|情報はありません")
ID_IN_LINE = re.compile(r"\(([^()]+\.html#[^()]+)\)\s*$")


def links(rec, variant):
    a = rec["answers"][variant]
    cited = []
    for line in a.get("sources", {}).get("lines", []):
        m = ID_IN_LINE.search(line)
        if m and m.group(1) not in cited:
            cited.append(m.group(1))
    shown = cited + [i for i in rec["context_ids"] if i not in cited]
    return cited, shown[:4]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("results")
    ap.add_argument("--ids", default="")
    args = ap.parse_args()
    recs = [json.loads(l) for l in open(args.results, encoding="utf-8") if l.strip()]
    detail = set(filter(None, args.ids.split(",")))
    variants = [v for v in ("base", "strong", "base_g", "line", "json") if v in recs[0]["answers"]]
    by = {v: {} for v in variants}
    for v in variants:
        n = first = cited_ok = shown_ok = 0
        na = na_ok = 0
        dec = dec_led = 0
        for r in recs:
            gold = set(r["gold"])
            content = r["answers"][v]["content"]
            st = r["answers"][v].get("structured")
            declined = st["declined"] if st else DECLINE.search(content) is not None
            if st and st["declined"]:
                by[v][st["by"]] = by[v].get(st["by"], 0) + 1
            cited, shown = links(r, v)
            if not gold:
                na += 1
                na_ok += declined
                continue
            n += 1
            first += bool(shown) and shown[0] in gold
            cited_ok += bool(gold & set(cited))
            shown_ok += bool(gold & set(shown))
            if declined:
                dec += 1
                dec_led += bool(gold & set(shown))
        print(f"{v}: answerable {n}: first {first}, cited {cited_ok}, shown {shown_ok}; "
              f"declined {dec} (gold in links {dec_led}); no-answer {na}: declined {na_ok}"
              + (f"; declined by {by[v]}" if by[v] else ""))
    for r in recs:
        if r["id"] not in detail:
            continue
        print(f"\n== {r['id']} {r['q']}\n   gold: {r['gold']}\n   excerpts: {r['context_ids']}")
        for v in variants:
            cited, shown = links(r, v)
            hit = [("*" if s in r["gold"] else " ") + s for s in shown]
            print(f"   [{v}] {r['answers'][v]['content'].strip()}\n   [{v}] links: {hit}")


if __name__ == "__main__":
    main()
