"""Find and refresh the help aliases whose manual section changed (1.1124).

docs/help-llm-1124-product-plan.md section 4.2. The product JSON is
crates/help-index/data/aliases-ja.json; the build warns with
"help aliases: N stale, M missing" when a section hash no longer matches.

  check: python -I alias_diff.py check INDEX_JSON ALIASES_JSON
         prints the stale/missing counts and ids; exit 1 when not 0
  prep:  python -I alias_diff.py prep INDEX_JSON ALIASES_JSON FLAT_JSON
         writes gen_aliases.py's flat file with only the sections that still match,
         so gen_aliases.py makes just the stale and missing ones
  merge: python -I alias_diff.py merge INDEX_JSON ALIASES_JSON FLAT_JSON NOTE
         writes the regenerated sections back into ALIASES_JSON (sorted keys, LF),
         drops sections the manual no longer has, and prints old/new aliases for review

INDEX_JSON is the export-help-index output of the current manual.
"""
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import helpsearch as H  # noqa: E402
from gen_aliases import section_hash  # noqa: E402


def load(path):
    with open(path, encoding="utf-8") as f:
        return json.load(f)


def current(index):
    return [(s["id"], section_hash(page, s)) for page, s in H.sections(index)]


def diff(index, product):
    secs = product["sections"]
    cur = current(index)
    stale = [sid for sid, h in cur if sid in secs and secs[sid]["hash"] != h]
    missing = [sid for sid, _ in cur if sid not in secs]
    ids = {sid for sid, _ in cur}
    gone = [sid for sid in secs if sid not in ids]
    return cur, stale, missing, gone


def main():
    # Section ids and aliases can hold characters outside the console code page.
    sys.stdout.reconfigure(encoding="utf-8")
    cmd = sys.argv[1]
    index = load(sys.argv[2])
    product = load(sys.argv[3])
    cur, stale, missing, gone = diff(index, product)
    if cmd == "check":
        print(f"sections {len(cur)}: {len(stale)} stale, {len(missing)} missing, {len(gone)} gone")
        for sid in stale:
            print("stale", sid)
        for sid in missing:
            print("missing", sid)
        sys.exit(1 if stale or missing else 0)
    if cmd == "prep":
        secs = product["sections"]
        flat = {
            sid: {"hash": h, "aliases": secs[sid]["aliases"], "json_ok": True}
            for sid, h in cur
            if sid in secs and secs[sid]["hash"] == h
        }
        with open(sys.argv[4], "w", encoding="utf-8") as f:
            json.dump(flat, f, ensure_ascii=False, indent=0)
        print(f"{len(stale)} stale, {len(missing)} missing to regenerate")
        return
    if cmd == "merge":
        flat = load(sys.argv[4])
        old = product["sections"]
        new = {}
        for sid, h in cur:
            if sid in old and old[sid]["hash"] == h:
                new[sid] = old[sid]
                continue
            f = flat[sid]
            if f["hash"] != h or not f.get("json_ok"):
                sys.exit(f"{sid}: not regenerated (hash or JSON not ok); run gen_aliases.py again")
            aliases = list(dict.fromkeys(a for a in f["aliases"] if len(a) >= 2))
            new[sid] = {"hash": h, "aliases": aliases}
            print(sid, "|", " / ".join(aliases), "| old:", " / ".join(old.get(sid, {}).get("aliases", [])))
        product["sections"] = dict(sorted(new.items()))
        product["generator"]["note"] = product["generator"]["note"] + "; " + sys.argv[5]
        with open(sys.argv[3], "w", encoding="utf-8", newline="\n") as f:
            f.write(json.dumps(product, ensure_ascii=False, indent=1) + "\n")
        print(f"merged: {len(stale)} stale, {len(missing)} missing, {len(gone)} gone dropped")
        return
    sys.exit("usage: alias_diff.py check|prep|merge ...")


if __name__ == "__main__":
    main()
