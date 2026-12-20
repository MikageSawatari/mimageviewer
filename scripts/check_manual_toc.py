#!/usr/bin/env python3
"""Check that manual pages with an in-page table of contents list every heading.

A page with `<nav class="page-toc">` must list, in page order, every h2 inside
<main>, and also every h3 when the TOC nests lists (a TOC without a nested <ul>
lists h2 only).
Each listed heading needs an id. A TOC that falls behind the page is the way this
breaks: a new section is added and nobody adds it to the list (§1.1121, 2026-12-17).

Usage: python scripts/check_manual_toc.py   (exit 1 when a page is out of step)
"""

import pathlib
import re
import sys

MANUAL = pathlib.Path(__file__).resolve().parent.parent / "htdocs" / "mimageviewer" / "manual"
NAV = re.compile(r'<nav class="page-toc( page-toc-columns)?">(.*?)</nav>', re.S)
HEAD = re.compile(r'<(h[23])(?:\s+id="([^"]*)")?[^>]*>(.*?)</\1>', re.S)


def main() -> int:
    problems = []
    checked = 0
    for path in sorted(MANUAL.rglob("*.html")):
        text = path.read_text(encoding="utf-8")
        nav = NAV.search(text)
        if not nav:
            continue
        checked += 1
        name = path.relative_to(MANUAL).as_posix()
        h2_only = "<ul>" not in nav.group(2).split("<ul>", 1)[1]
        listed = re.findall(r'href="#([^"]+)"', nav.group(2))
        main_start = text.find("<main")
        body = text[main_start:nav.start()] + text[nav.end():]
        expected = []
        for tag, hid, inner in HEAD.findall(body):
            if tag == "h3" and h2_only:
                continue
            label = re.sub(r"<[^>]+>", "", inner).strip()
            if not hid:
                problems.append(f"{name}: <{tag}> without id: {label}")
                continue
            expected.append(hid)
        if listed != expected:
            missing = [i for i in expected if i not in listed]
            extra = [i for i in listed if i not in expected]
            detail = f"missing={missing} extra={extra}" if missing or extra else "order differs"
            problems.append(f"{name}: TOC does not match the headings ({detail})")
    for problem in problems:
        print(problem)
    print(f"{checked} pages with a TOC checked, {len(problems)} problems")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
