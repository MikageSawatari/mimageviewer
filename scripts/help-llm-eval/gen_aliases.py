"""Generate per-section "everyday phrasings" (aliases) from the manual with llama-server.

Used by docs/local-llm-help-1124-research.md. The model sees only the manual
section (page title, heading, first part of the body), never the test questions.
Each entry stores a hash of the section text it was made from, so a build-time
check can find aliases whose section has changed since (they must be redone).
  python -I gen_aliases.py --server URL --index index.json --out aliases.json
"""
import argparse
import hashlib
import json
import os
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import helpsearch as H  # noqa: E402
from run_help_eval import chat, parse_terms  # noqa: E402

ALIAS_SYSTEM = (
    "あなたは画像ビューア mImageViewer (mIV) のマニュアルの索引を作る係です。"
    "下の節を読み、この節を読めば解決する利用者の質問や困りごとを、利用者が普段使う言葉で 5 個書いてください。"
    "マニュアルの用語をそのまま繰り返さず、言い換えや、困っている状態の言い方 (「〜できない」「〜したい」) を混ぜてください。"
    "1 個は 30 字以内。JSON の文字列の配列だけを出力してください。"
)


# Output constrained by llama-server's json_schema (product version of the aliases, 1.1124 A0).
ALIAS_SCHEMA = {"type": "array", "items": {"type": "string", "minLength": 2, "maxLength": 40}, "minItems": 5, "maxItems": 5}


def section_hash(page, s):
    h = hashlib.sha256()
    h.update((page["id"] + "\n" + s["heading"] + "\n" + s["text"]).encode("utf-8"))
    return h.hexdigest()[:16]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--server", required=True)
    ap.add_argument("--index", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--body-chars", type=int, default=700)
    ap.add_argument("--free", action="store_true", help="no json_schema (the research rounds 2-4 behaviour)")
    args = ap.parse_args()
    index = json.load(open(args.index, encoding="utf-8"))
    out = {}
    if os.path.exists(args.out):
        out = json.load(open(args.out, encoding="utf-8"))
    t0 = time.perf_counter()
    n = 0
    for page, s in H.sections(index):
        hsh = section_hash(page, s)
        if s["id"] in out and out[s["id"]]["hash"] == hsh:
            continue
        user = f"ページ: {page['title']}\n見出し: {s['heading']}\n本文:\n{s['text'][: args.body_chars]}"
        r = chat(args.server, ALIAS_SYSTEM, user, 400, temperature=0.0, json_schema=None if args.free else ALIAS_SCHEMA)
        if args.free:
            aliases, ok = parse_terms(r["content"])
        else:
            try:
                aliases = [str(a).strip() for a in json.loads(r["content"]) if str(a).strip()]
                ok = len(aliases) == 5
            except (json.JSONDecodeError, TypeError):
                aliases, ok = parse_terms(r["content"])
        out[s["id"]] = {"hash": hsh, "aliases": aliases, "json_ok": ok}
        n += 1
        if n % 50 == 0:
            json.dump(out, open(args.out, "w", encoding="utf-8"), ensure_ascii=False, indent=0)
            print(f"{n} sections, {time.perf_counter() - t0:.0f}s", flush=True)
    json.dump(out, open(args.out, "w", encoding="utf-8"), ensure_ascii=False, indent=0)
    bad = sum(1 for v in out.values() if not v["json_ok"])
    print(f"done: {n} new, {len(out)} total, json_ng={bad}, {time.perf_counter() - t0:.0f}s", flush=True)


if __name__ == "__main__":
    main()
