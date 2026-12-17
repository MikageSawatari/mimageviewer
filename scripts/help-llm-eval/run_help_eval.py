"""Help LLM evaluation: search terms, retrieval and answers through llama-server.

Used by docs/local-llm-help-1124-research.md. The server runs on 127.0.0.1 only
(run-help-condition.ps1). Nothing is sent anywhere else.
"""
import argparse
import json
import os
import re
import sys
import time
import urllib.request

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import helpsearch as H  # noqa: E402

TERMS_SYSTEM = (
    "あなたは画像ビューア mImageViewer (mIV) のマニュアルを検索する係です。"
    "利用者の質問に答える節を探すための検索語を 3〜6 個、JSON の文字列の配列だけで出力してください。"
    "マニュアルに書かれていそうな機能名・メニュー名・画面の名前・操作の名前を優先し、"
    "「方法」「したい」「できる」のような一般的な語は入れないでください。説明や前置きは書かないでください。"
)

ANSWER_SYSTEM = (
    "あなたは画像ビューア mImageViewer (mIV) のヘルプ係です。"
    "下の「マニュアルの抜粋」だけを根拠に、利用者の質問に日本語で短く答えてください。"
    "操作の手順は、抜粋に書かれているメニュー名・キーの名前をそのまま使ってください。"
    "抜粋に答えが書かれていないときは、推測で答えずに「マニュアルの抜粋には見つかりませんでした」と答えてください。"
    "最後の行に、根拠にした抜粋の番号を [1] [2] の形で書いてください。"
)


PAGES_SYSTEM_HEAD = (
    "あなたは画像ビューア mImageViewer (mIV) のマニュアルの案内係です。"
    "下のページ一覧から、利用者の質問の答えが書かれていそうなページを 1〜3 個選び、"
    "ページの id (コロンの左側) を JSON の文字列の配列だけで出力してください。説明は書かないでください。\n\nページ一覧:\n"
)


def page_list(index):
    lines = [p["id"].replace(".html", "") + ": " + p["title"] for p in index if not p["id"].startswith("sound/")]
    lines.append("sound: mIV Sound（音響調整のエフェクト・プラグインの説明書）")
    return "\n".join(lines)


def pick_pages(index, text):
    ids, ok = parse_terms(text)
    known = {p["id"].replace(".html", "") for p in index} | {"sound"}
    return [i for i in (x.replace(".html", "") for x in ids) if i in known][:3], ok


def merged(lists, k):
    out = []
    for i in range(max(len(x) for x in lists) if lists else 0):
        for x in lists:
            if i < len(x) and x[i] not in out:
                out.append(x[i])
    return out[:k]


def post(server, body, timeout=600):
    req = urllib.request.Request(
        server + "/v1/chat/completions",
        data=json.dumps(body).encode("utf-8"),
        headers={"Content-Type": "application/json"},
    )
    t0 = time.perf_counter()
    with urllib.request.urlopen(req, timeout=timeout) as r:
        data = json.loads(r.read().decode("utf-8"))
    return data, time.perf_counter() - t0


def chat(server, system, user, max_tokens, temperature=0.2):
    body = {
        "messages": [{"role": "system", "content": system}, {"role": "user", "content": user}],
        "max_tokens": max_tokens,
        "temperature": temperature,
        "top_p": 0.8,
        "seed": 1124,
        "cache_prompt": True,
    }
    data, wall = post(server, body)
    msg = data["choices"][0]["message"]["content"] or ""
    return {
        "content": msg,
        "finish_reason": data["choices"][0].get("finish_reason"),
        "usage": data.get("usage"),
        "timings": data.get("timings"),
        "wall_s": round(wall, 3),
    }


def parse_terms(text):
    m = re.search(r"\[.*?\]", text, re.S)
    if m:
        try:
            v = json.loads(m.group(0))
            terms = [str(t).strip() for t in v if str(t).strip()]
            if terms:
                return terms[:8], True
        except json.JSONDecodeError:
            pass
    return [t for t in re.split(r"[\s,、]+", text) if t][:8], False


def build_context(index_by_id, ids, query, budget_chars):
    parts = []
    used = 0
    for n, sid in enumerate(ids, 1):
        page, s = index_by_id[sid]
        body = H.best_window(s["text"], query)
        block = f"[{n}] {page['title']} > {s['heading']}\n{body}"
        if used + len(block) > budget_chars and parts:
            break
        parts.append(block)
        used += len(block)
    return "\n\n".join(parts), len(parts)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--server", required=True)
    ap.add_argument("--index", required=True)
    ap.add_argument("--questions", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--label", required=True)
    ap.add_argument("--k", type=int, default=4)
    ap.add_argument("--budget", type=int, default=4800)
    ap.add_argument("--only", default="", help="comma separated question ids")
    ap.add_argument("--pages", action="store_true", help="also ask for 1-3 pages and search inside them")
    ap.add_argument("--no-terms", action="store_true", help="skip the search-term call (bigram only)")
    args = ap.parse_args()

    index = json.load(open(args.index, encoding="utf-8"))
    by_id = {s["id"]: (p, s) for p, s in H.sections(index)}
    bigram = H.Bigram(index)
    questions = json.load(open(args.questions, encoding="utf-8"))
    if args.only:
        keep = set(args.only.split(","))
        questions = [q for q in questions if q["id"] in keep]

    with open(args.out, "w", encoding="utf-8") as out:
        for q in questions:
            rec = {"label": args.label, "id": q["id"], "q": q["q"], "gold": q["gold"]}
            if args.no_terms:
                terms, ok, tr = [], False, None
            else:
                tr = chat(args.server, TERMS_SYSTEM, q["q"], 96, temperature=0.0)
                terms, ok = parse_terms(tr["content"])
            rec["terms_call"] = tr
            rec["terms"] = terms
            rec["terms_json_ok"] = ok
            rec["ret"] = {
                "bigram": bigram.search(q["q"]),
                "terms_and": H.current_and(index, terms) if terms else [],
                "terms_or": H.terms_or(index, terms) if terms else [],
                "hybrid": bigram.search(q["q"] + " " + " ".join(terms * 2)) if terms else bigram.search(q["q"]),
            }
            ctx_ids = rec["ret"]["hybrid"][: args.k]
            if args.pages:
                pr = chat(args.server, PAGES_SYSTEM_HEAD + page_list(index), q["q"], 64, temperature=0.0)
                pages, pok = pick_pages(index, pr["content"])
                rec["pages_call"] = pr
                rec["pages"] = pages
                query = q["q"] + " " + " ".join(terms * 2)

                def in_pages(sid):
                    pid = sid.split("#")[0].replace(".html", "")
                    return any(pid == x or (x == "sound" and pid.startswith("sound/")) for x in pages)

                inside = [sid for _, sid in bigram.scores(query) if in_pages(sid)][:10]
                rec["ret"]["pages"] = inside
                rec["ret"]["merged"] = merged([inside, rec["ret"]["hybrid"]], 10)
                ctx_ids = rec["ret"]["merged"][: args.k]
            context, used = build_context(by_id, ctx_ids, q["q"] + " " + " ".join(terms), args.budget)
            rec["context_ids"] = ctx_ids[:used]
            rec["context_chars"] = len(context)
            user = f"マニュアルの抜粋:\n{context}\n\n質問: {q['q']}"
            ar = chat(args.server, ANSWER_SYSTEM, user, 400)
            rec["answer_call"] = ar
            rec["answer"] = ar["content"]
            out.write(json.dumps(rec, ensure_ascii=False) + "\n")
            out.flush()
            t = ar["timings"] or {}
            print(
                f"{q['id']} terms={terms} ctx={rec['context_ids']} prompt_n={t.get('prompt_n')} "
                f"prompt_ms={t.get('prompt_ms', 0):.0f} gen={t.get('predicted_n')} "
                f"tok/s={t.get('predicted_per_second', 0):.1f}",
                flush=True,
            )


if __name__ == "__main__":
    main()
