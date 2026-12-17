"""Help retrieval methods compared in the help LLM evaluation.

Used by docs/local-llm-help-1124-research.md. Index comes from export_index.py.
  current_and(index, terms)  -- same rule as crates/mcp-server/src/help.rs search
  terms_or(index, terms)     -- the same scoring, but a section needs only one term
  Bigram(index).search(text) -- BM25 over character bigrams (CJK) and ASCII words
"""
import math
import re
from collections import Counter


def sections(index):
    for page in index:
        for s in page["sections"]:
            yield page, s


def _score_terms(page, s, terms):
    title = page["title"].lower()
    heading = s["heading"].lower()
    body = s["text"].lower()
    matched = [t for t in terms if t in heading or t in title or t in body]
    return matched, (
        sum(1 for t in terms if t in heading),
        sum(1 for t in terms if t in title),
        sum(body.count(t) for t in terms),
    )


def current_and(index, terms, limit=10):
    terms = [t.lower() for t in terms if t.strip()][:8]
    if not terms:
        return []
    hits = []
    for page, s in sections(index):
        matched, score = _score_terms(page, s, terms)
        if len(matched) == len(terms):
            hits.append((score, s["id"]))
    hits.sort(key=lambda h: (tuple(-x for x in h[0]), h[1]))
    return [h[1] for h in hits[:limit]]


def terms_or(index, terms, limit=10):
    terms = [t.lower() for t in terms if t.strip()][:8]
    hits = []
    for page, s in sections(index):
        matched, score = _score_terms(page, s, terms)
        if matched:
            hits.append(((len(matched),) + score, s["id"]))
    hits.sort(key=lambda h: (tuple(-x for x in h[0]), h[1]))
    return [h[1] for h in hits[:limit]]


_ASCII = re.compile(r"[a-z0-9][a-z0-9.+#_-]*")
_PUNCT = set("、。・「」『』（）()［］[]【】｛｝{}〈〉《》！？!?：:；;，,．.／/＼\\|｜〜~ー－-=＝+＋*＊…　 \t\n\r\"'`")


def tokens(text):
    text = text.lower()
    out = []
    out.extend(m.group(0) for m in _ASCII.finditer(text))
    run = []
    for ch in text:
        if ch.isascii() or ch in _PUNCT:
            if len(run) >= 2:
                out.extend(run[i] + run[i + 1] for i in range(len(run) - 1))
            elif len(run) == 1:
                out.append(run[0])
            run = []
        else:
            run.append(ch)
    if len(run) >= 2:
        out.extend(run[i] + run[i + 1] for i in range(len(run) - 1))
    elif len(run) == 1:
        out.append(run[0])
    return out


class Bigram:
    """BM25 (k1=1.2, b=0.75). Heading counts 3 times and the page title twice.

    aliases (optional): {section id: {"aliases": [...]}} from gen_aliases.py; their
    tokens are added alias_weight times.
    """

    def __init__(self, index, k1=1.2, b=0.75, aliases=None, alias_weight=2):
        self.ids = []
        self.tf = []
        self.len = []
        df = Counter()
        for page, s in sections(index):
            toks = tokens(s["heading"]) * 3 + tokens(page["title"]) * 2 + tokens(s["text"])
            if aliases and s["id"] in aliases:
                toks += tokens(" ".join(aliases[s["id"]]["aliases"])) * alias_weight
            c = Counter(toks)
            self.ids.append(s["id"])
            self.tf.append(c)
            self.len.append(len(toks))
            df.update(c.keys())
        n = len(self.ids)
        self.idf = {t: math.log(1 + (n - d + 0.5) / (d + 0.5)) for t, d in df.items()}
        self.avg = sum(self.len) / n
        self.k1 = k1
        self.b = b

    def scores(self, text):
        q = Counter(tokens(text))
        out = []
        for i, tf in enumerate(self.tf):
            s = 0.0
            norm = self.k1 * (1 - self.b + self.b * self.len[i] / self.avg)
            for t, qn in q.items():
                f = tf.get(t)
                if f:
                    s += qn * self.idf[t] * f * (self.k1 + 1) / (f + norm)
            if s > 0:
                out.append((s, self.ids[i]))
        out.sort(key=lambda x: (-x[0], x[1]))
        return out

    def search(self, text, limit=10):
        return [i for _, i in self.scores(text)[:limit]]


def best_window(text, query, width=1400, step=200):
    """The part of a long section with the most query bigrams."""
    if len(text) <= width:
        return text
    q = set(tokens(query))
    best = (-1, 0)
    for start in range(0, len(text) - width + step, step):
        w = text[start:start + width]
        n = sum(1 for t in tokens(w) if t in q)
        if n > best[0]:
            best = (n, start)
    start = best[1]
    w = text[start:start + width]
    return ("…" if start > 0 else "") + w + ("…" if start + width < len(text) else "")
