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


ANSWER_SYSTEM_STRONG = (
    "あなたは画像ビューア mImageViewer (mIV) のヘルプ係です。次の決まりを守り、日本語で短く答えてください。\n"
    "1. 下の「マニュアルの抜粋」に書かれていることだけを使う。抜粋に無いことを、一般的な知識や推測で補わない。\n"
    "2. 最初に、答えの根拠になる抜粋の文を「」でそのまま 1〜2 文引用する。根拠にできる文が無いときは、"
    "「マニュアルの抜粋には見つかりませんでした」とだけ答える。\n"
    "3. 「はい / いいえ」で答えられる質問は、引用した文がその問いに直接答えているときだけ「はい」「いいえ」と言う。"
    "別の機能や別のソフト (たとえば連携する外部のアプリ) についての文を、mIV のことの根拠にしない。\n"
    "4. メニュー・ボタン・キーの名前は抜粋に書かれているとおりに書く。章やページの題名をメニューの名前として書かない。\n"
    "5. 最後の行に、根拠にした抜粋の番号を [1] [2] の形で書く。"
)

# Product stage B0 (docs/help-llm-1124-product-plan.md section 5): a fixed "no basis" marker instead of free wording.
ANSWER_SYSTEM_LINE = (
    "あなたは画像ビューア mImageViewer (mIV) のヘルプ係です。"
    "下の「マニュアルの抜粋」だけを根拠に、利用者の質問に日本語で短く (1〜3 文で) 答えてください。"
    "操作の手順は、抜粋に書かれているメニュー名・キーの名前をそのまま使ってください。"
    "抜粋に答えが書かれていないときは、推測で答えずに「なし」とだけ書いてください。"
    "答えたときは、最後の行に、根拠にした抜粋の番号を [1] [2] の形で書いてください。"
)
ANSWER_SYSTEM_JSON = (
    "あなたは画像ビューア mImageViewer (mIV) のヘルプ係です。"
    "下の「マニュアルの抜粋」だけを根拠に、利用者の質問に日本語で短く (1〜3 文で) 答えてください。"
    "操作の手順は、抜粋に書かれているメニュー名・キーの名前をそのまま使ってください。"
    "JSON で出力してください。found は抜粋に答えが書かれているときだけ true、answer は答えの文、"
    "cited は根拠にした抜粋の番号の配列です。抜粋に答えが無いときは、推測で答えずに "
    "found を false、answer を空、cited を空にしてください。"
)
LINE_GRAMMAR = r"""
root ::= "なし" | ans
ans ::= line ("\n" line){0,2} "\n" cite (" " cite){0,3}
line ::= [^\n\[]+
cite ::= "[" [1-4] "]"
"""
ANSWER_JSON_SCHEMA = {
    "type": "object",
    "properties": {
        "found": {"type": "boolean"},
        "answer": {"type": "string", "maxLength": 300},
        "cited": {"type": "array", "items": {"type": "integer", "minimum": 1, "maximum": 4}, "maxItems": 4},
    },
    "required": ["found", "answer", "cited"],
}

ANSWER_VARIANTS = {"base": ANSWER_SYSTEM, "strong": ANSWER_SYSTEM_STRONG,
                   "base_g": ANSWER_SYSTEM, "line": ANSWER_SYSTEM_LINE, "json": ANSWER_SYSTEM_JSON}
# variant -> (temperature, grammar, json_schema); the research variants keep temperature 0.2
ANSWER_SAMPLING = {"base_g": (0.0, None, None), "line": (0.0, LINE_GRAMMAR, None), "json": (0.0, None, ANSWER_JSON_SCHEMA)}


def structured(variant, content, ctx_ids):
    """Product-style reading: (declined, cited section ids). Unknown cite numbers are dropped;
    an answer with no valid cite is shown like a decline (declined_by='no_cite')."""
    n = len(ctx_ids)
    if variant == "json":
        try:
            v = json.loads(content)
        except json.JSONDecodeError:
            return {"declined": True, "by": "bad_json", "cited": []}
        if not v.get("found"):
            return {"declined": True, "by": "model", "cited": []}
        nums = v.get("cited") or []
    elif variant == "line":
        if content.strip() == "なし":
            return {"declined": True, "by": "model", "cited": []}
        nums = [int(x) for x in re.findall(r"\[(\d+)\]", content)]
    else:
        return None
    cited = []
    for k in nums:
        if 1 <= k <= n and ctx_ids[k - 1] not in cited:
            cited.append(ctx_ids[k - 1])
    if not cited:
        return {"declined": True, "by": "no_cite", "cited": []}
    return {"declined": False, "by": "", "cited": cited}


def sources(answer, by_id, ctx_ids):
    """The source lines shown under an answer: the cited excerpts, or all of them if none is cited."""
    cited = []
    for n in re.findall(r"\[(\d+)\]", answer):
        i = int(n) - 1
        if 0 <= i < len(ctx_ids) and ctx_ids[i] not in cited:
            cited.append(ctx_ids[i])
    shown = cited or list(ctx_ids)
    return {
        "cited": bool(cited),
        "lines": [f"{by_id[sid][0]['title']} > {by_id[sid][1]['heading']} ({sid})" for sid in shown],
    }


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


def chat(server, system, user, max_tokens, temperature=0.2, think=None, json_schema=None, grammar=None):
    body = {
        "messages": [{"role": "system", "content": system}, {"role": "user", "content": user}],
        "max_tokens": max_tokens,
        "temperature": temperature,
        "top_p": 0.8,
        "seed": 1124,
        "cache_prompt": True,
    }
    if think is not None:
        body["chat_template_kwargs"] = {"enable_thinking": bool(think)}
    if json_schema is not None:
        body["json_schema"] = json_schema
    if grammar is not None:
        body["grammar"] = grammar
    data, wall = post(server, body)
    m = data["choices"][0]["message"]
    msg = m.get("content") or ""
    return {
        "content": msg,
        "reasoning": m.get("reasoning_content") or "",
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
    ap.add_argument("--llmjp4", default="", help="LLM-jp-4 model dir: render its template, send token ids")
    ap.add_argument("--aliases", default="", help="aliases.json from gen_aliases.py")
    ap.add_argument("--alias-weight", type=int, default=2)
    ap.add_argument("--terms-weight", type=int, default=2)
    ap.add_argument("--answers", default="base", help="comma separated answer variants: base,strong")
    ap.add_argument("--think", action="store_true", help="enable the thinking step for answer calls")
    ap.add_argument("--think-off-terms", action="store_true", help="send enable_thinking=false for helper calls")
    ap.add_argument("--reuse", default="", help="results.jsonl whose terms and context ids are reused")
    ap.add_argument("--pages", action="store_true", help="also ask for 1-3 pages and search inside them")
    ap.add_argument("--no-terms", action="store_true", help="skip the search-term call (bigram only)")
    args = ap.parse_args()

    if args.llmjp4:
        import llmjp4_prompt

        llmjp4_prompt.setup(args.llmjp4)
        globals()["chat"] = llmjp4_prompt.chat
    index = json.load(open(args.index, encoding="utf-8"))
    by_id = {s["id"]: (p, s) for p, s in H.sections(index)}
    aliases = json.load(open(args.aliases, encoding="utf-8")) if args.aliases else None
    bigram = H.Bigram(index, aliases=aliases, alias_weight=args.alias_weight)
    reuse = {}
    if args.reuse:
        for line in open(args.reuse, encoding="utf-8"):
            r = json.loads(line)
            reuse[r["id"]] = r
    helper_think = False if args.think_off_terms else None
    questions = json.load(open(args.questions, encoding="utf-8"))
    if args.only:
        keep = set(args.only.split(","))
        questions = [q for q in questions if q["id"] in keep]

    with open(args.out, "w", encoding="utf-8") as out:
        for q in questions:
            rec = {"label": args.label, "id": q["id"], "q": q["q"], "gold": q["gold"]}
            if q["id"] in reuse:
                terms, ok, tr = reuse[q["id"]]["terms"], reuse[q["id"]]["terms_json_ok"], None
            elif args.no_terms:
                terms, ok, tr = [], False, None
            else:
                tr = chat(args.server, TERMS_SYSTEM, q["q"], 96, temperature=0.0, think=helper_think)
                terms, ok = parse_terms(tr["content"])
            rec["terms_call"] = tr
            rec["terms"] = terms
            rec["terms_json_ok"] = ok
            rec["ret"] = {
                "bigram": bigram.search(q["q"]),
                "terms_and": H.current_and(index, terms) if terms else [],
                "terms_or": H.terms_or(index, terms) if terms else [],
                "hybrid": bigram.search(q["q"] + " " + " ".join(terms * args.terms_weight)) if terms else bigram.search(q["q"]),
            }
            ctx_ids = rec["ret"]["hybrid"][: args.k]
            if args.pages:
                pr = chat(args.server, PAGES_SYSTEM_HEAD + page_list(index), q["q"], 64, temperature=0.0, think=helper_think)
                pages, pok = pick_pages(index, pr["content"])
                rec["pages_call"] = pr
                rec["pages"] = pages
                query = q["q"] + " " + " ".join(terms * args.terms_weight)

                def in_pages(sid):
                    pid = sid.split("#")[0].replace(".html", "")
                    return any(pid == x or (x == "sound" and pid.startswith("sound/")) for x in pages)

                inside = [sid for _, sid in bigram.scores(query) if in_pages(sid)][:10]
                rec["ret"]["pages"] = inside
                rec["ret"]["merged"] = merged([inside, rec["ret"]["hybrid"]], 10)
                ctx_ids = rec["ret"]["merged"][: args.k]
            if q["id"] in reuse:
                ctx_ids = reuse[q["id"]]["context_ids"]
            context, used = build_context(by_id, ctx_ids, q["q"] + " " + " ".join(terms), args.budget)
            rec["context_ids"] = ctx_ids[:used]
            rec["context_chars"] = len(context)
            user = f"マニュアルの抜粋:\n{context}\n\n質問: {q['q']}"
            rec["answers"] = {}
            for v in args.answers.split(","):
                temp, grammar, schema = ANSWER_SAMPLING.get(v, (0.2, None, None))
                ar = chat(args.server, ANSWER_VARIANTS[v], user, 1200 if args.think else 400,
                          temperature=temp, think=(True if args.think else helper_think),
                          json_schema=schema, grammar=grammar)
                ar["sources"] = sources(ar["content"], by_id, rec["context_ids"])
                st = structured(v, ar["content"], rec["context_ids"])
                if st is not None:
                    ar["structured"] = st
                    ar["sources"]["lines"] = [f"{by_id[s][0]['title']} > {by_id[s][1]['heading']} ({s})" for s in st["cited"]]
                rec["answers"][v] = ar
            first = rec["answers"][args.answers.split(",")[0]]
            rec["answer_call"] = first
            rec["answer"] = first["content"]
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
