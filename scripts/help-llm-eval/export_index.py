"""Export the bundled help index (generated bundled_help.rs) to JSON.

Used by the help LLM evaluation (docs/local-llm-help-1124-research.md).
Input is the build output of crates/mcp-server/build.rs, which is generated
from the public manual (htdocs/mimageviewer/manual).
"""
import json
import re
import sys


def unescape(s):
    out = []
    i = 0
    while i < len(s):
        c = s[i]
        if c != "\\":
            out.append(c)
            i += 1
            continue
        n = s[i + 1]
        if n == "n":
            out.append("\n"); i += 2
        elif n == "t":
            out.append("\t"); i += 2
        elif n == "r":
            out.append("\r"); i += 2
        elif n == "0":
            out.append("\0"); i += 2
        elif n in "\"'\\":
            out.append(n); i += 2
        elif n == "u":
            j = s.index("}", i)
            out.append(chr(int(s[i + 3:j], 16))); i = j + 1
        else:
            raise ValueError("unknown escape " + n)
    return "".join(out)


STR = r'"((?:[^"\\]|\\.)*)"'


def main(src, dst):
    text = open(src, encoding="utf-8").read()
    pages = []
    for pm in re.finditer(r'HelpPage \{ id: ' + STR + r', title: ' + STR + r', sections: &\[(.*?)\n\]\s*\}', text, re.S):
        page = {"id": unescape(pm.group(1)), "title": unescape(pm.group(2)), "sections": []}
        for sm in re.finditer(r'HelpSection \{ id: ' + STR + r', heading: ' + STR + r', parts: &\[(.*?)\] \}', pm.group(3), re.S):
            parts = [unescape(p) for p in re.findall(STR, sm.group(3))]
            page["sections"].append({"id": unescape(sm.group(1)), "heading": unescape(sm.group(2)), "text": "\n\n".join(parts)})
        pages.append(page)
    n = sum(len(p["sections"]) for p in pages)
    json.dump(pages, open(dst, "w", encoding="utf-8"), ensure_ascii=False, indent=0)
    print(f"pages={len(pages)} sections={n}")


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
