#!/usr/bin/env python3
"""Generate PDFIUM-LICENSE.txt from the bundled PDFium distribution.

Usage (from the repository root, including PowerShell):
    python scripts/generate-pdfium-license.py
    python scripts/generate-pdfium-license.py --check

This is the single format definition, also used by the About regression test.
Output is UTF-8 without BOM, with LF line endings. Source whitespace, including
trailing blank lines, is preserved; a missing final newline is supplied before
the next section. Only freetype.txt is decoded as Latin-1; all other inputs
must be UTF-8. Check mode ignores line-ending differences, but no other edits.

HTML notices (rust-library.html) are written as plain text. That file repeats the
same license text for every crate, so each distinct text is written in full once
and later copies name the first one. Texts count as the same only when they are
identical apart from white space; everything else is kept in the original order.
"""

import argparse
from html.parser import HTMLParser
from pathlib import Path
import re
import sys

REPO = Path(__file__).resolve().parent.parent
REGENERATE = "python scripts/generate-pdfium-license.py"


def normalize_newlines(text):
    return text.replace("\r\n", "\n").replace("\r", "\n")


class NoticeText(HTMLParser):
    """Plain text of a notice page, with repeated <pre> license texts named once."""

    BREAKS = {"h1", "h2", "h3", "p", "div", "li", "summary", "details", "ul", "br"}

    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.parts = []
        self.first_seen = {}
        self.pre = None
        self.hidden = 0
        self.heading = None
        self.owner = ""
        self.name = None
        self.notice = ""

    def handle_starttag(self, tag, attrs):
        if tag in ("title", "style", "script"):
            self.hidden += 1
        elif tag == "pre":
            self.pre = []
        elif tag in self.BREAKS:
            self.parts.append("\n")
        if tag in ("h2", "h3"):
            self.heading = []
        if tag == "summary":
            self.name = []

    def handle_endtag(self, tag):
        if tag in ("title", "style", "script"):
            self.hidden -= 1
        elif tag == "pre":
            body = "".join(self.pre).strip("\n")
            self.pre = None
            key = " ".join(body.split())
            label = f"{self.owner} / {self.notice}"
            first = self.first_seen.setdefault(key, label)
            text = body if first == label else f"(same text as: {first})"
            self.parts.append(f"\n{text}\n\n")
        elif tag in self.BREAKS:
            self.parts.append("\n")
        if tag in ("h2", "h3") and self.heading is not None:
            self.owner = " ".join("".join(self.heading).split())
            self.heading = None
        if tag == "summary" and self.name is not None:
            self.notice = " ".join("".join(self.name).split())
            self.name = None

    def handle_data(self, data):
        if self.hidden:
            return
        if self.pre is not None:
            self.pre.append(data)
            return
        # The page marks each crate with a package emoji, which the About font lacks.
        data = data.replace("\U0001f4e6 ", "")
        for sink in (self.heading, self.name):
            if sink is not None:
                sink.append(data)
        self.parts.append(re.sub(r"\s+", " ", data))


def html_notice_to_text(page):
    parser = NoticeText()
    parser.feed(page)
    parser.close()
    lines = [line.rstrip() for line in "".join(parser.parts).split("\n")]
    return re.sub(r"\n{3,}", "\n\n", "\n".join(lines)).strip("\n") + "\n"


def generate(vendor):
    version_fields = dict(
        line.split("=", 1)
        for line in (vendor / "VERSION").read_text(encoding="utf-8").splitlines()
        if line
    )
    version = ".".join(version_fields[key] for key in ("MAJOR", "MINOR", "BUILD", "PATCH"))
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+", version):
        raise ValueError("Invalid vendor/pdfium/VERSION")

    primary = vendor / "licenses/pdfium.txt"
    if not primary.is_file():
        raise FileNotFoundError(primary)
    sources = [vendor / "LICENSE", primary]
    sources += sorted(
        (path for path in (vendor / "licenses").rglob("*") if path.is_file() and path != primary),
        key=lambda path: path.relative_to(vendor).as_posix(),
    )
    text = (
        f"Licenses and copyright notices for PDFium {version} bundled with mImageViewer\n"
        "Distribution: bblanchon/pdfium-binaries, pdfium-win-x64.tgz\n"
        "Includes PDFium and its internal components.\n"
        "This software is based in part on the work of the FreeType Team.\n\n"
    )
    separator = "=" * 78
    for path in sources:
        relative = path.relative_to(vendor).as_posix()
        encoding = "iso-8859-1" if relative == "licenses/freetype.txt" else "utf-8"
        body = normalize_newlines(path.read_bytes().decode(encoding))
        if path.suffix == ".html":
            body = html_notice_to_text(body)
        text += f"{separator}\n{relative}\n{separator}\n\n{body}"
        if not body.endswith("\n"):
            text += "\n"
        text += "\n"
    return text


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="check without rewriting")
    args = parser.parse_args()
    output = REPO / "PDFIUM-LICENSE.txt"
    try:
        expected = generate(REPO / "vendor/pdfium")
        if args.check:
            actual = normalize_newlines(output.read_bytes().decode("utf-8"))
            if actual != expected:
                raise ValueError(
                    "PDFIUM-LICENSE.txt differs from vendor/pdfium "
                    "(version, section names/order, or full license text)"
                )
            print("PDFIUM-LICENSE.txt matches vendor/pdfium (all notices and VERSION).")
        else:
            output.write_bytes(expected.encode("utf-8"))
            print("Generated PDFIUM-LICENSE.txt.")
    except (OSError, UnicodeError, ValueError, KeyError) as error:
        print(f"{error}\nAfter setting up vendor/pdfium, run: {REGENERATE}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
