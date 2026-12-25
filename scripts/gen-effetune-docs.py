#!/usr/bin/env python3
"""Offline, deterministic Japanese EffeTune snapshot -> mIV Sound manual.

Usage: python scripts/gen-effetune-docs.py [snapshot] [--version VERSION] [--check]
VERSION pins the published fork; DOCS_VERSION pins its upstream documentation.
Selection and post-conversion corrections live in docs/effetune-docs-overrides.
Unpublished Markdown links become plain text; root-relative links go upstream.
Plugin lists define category/plugin splits; corrections precede link remapping.
All pages and images are published directly under manual/sound/ at fixed URLs.
Bundle versions validate SOURCE.md only; no page displays the bundle version.
The version-independent .htaccess block redirects legacy and missing URLs.
--check rejects leftover version directories; remove them explicitly.
Only the Markdown/HTML subset used by the published snapshot is accepted.
"""
from __future__ import annotations

import argparse
import html
from html.parser import HTMLParser
import json
import posixpath
from pathlib import Path
import re
import sys
from urllib.parse import unquote, urlsplit

ROOT = Path(__file__).resolve().parents[1]
MANUAL = ROOT / "htdocs/mimageviewer/manual"
RULES = ROOT / "docs/effetune-docs-overrides"
DEFAULT_SOURCE = ROOT / "third_party/effetune-docs/87c8771a"
UPSTREAM = "https://effetune.frieve.com"
VERSION_PATTERN = r'v[0-9]+\.[0-9]+\.[0-9]+(?:-[A-Za-z0-9.-]+)?'
REDIRECT_BEGIN = '  # BEGIN GENERATED EFFETUNE REDIRECTS'
REDIRECT_END = '  # END GENERATED EFFETUNE REDIRECTS'


class ConversionError(ValueError):
    pass


def front_matter(source):
    lines = source.splitlines()
    metadata = {}
    if lines and lines[0] == "---":
        try:
            end = lines.index("---", 1)
        except ValueError as exc:
            raise ConversionError("Unclosed front matter") from exc
        for line in lines[1:end]:
            match = re.fullmatch(r'(title|description|lang):\s*(.*)', line)
            if not match or match[1] in metadata:
                raise ConversionError(f"Unknown/duplicate front matter: {line}")
            value = match[2]
            if value.startswith('"'):
                value = json.loads(value)
            metadata[match[1]] = value
        if metadata.get("lang", "ja") != "ja":
            raise ConversionError("Only Japanese documentation may be published")
        lines = lines[end + 1:]
    return metadata, "\n".join(lines)


def expand_liquid(source, directory, source_root, stack=()):
    def include(match):
        tag = match[1].strip()
        parsed = re.fullmatch(r'include_relative ([\w./-]+\.md)', tag)
        if not parsed:
            # No Jekyll _includes files are supplied in this snapshot.
            raise ConversionError(f"Unknown/unavailable Liquid tag: {tag}")
        path = (directory / parsed[1]).resolve()
        if not path.is_relative_to(source_root.resolve()) or path in stack:
            raise ConversionError(f"Unsafe/recursive include: {tag}")
        if not path.is_file():
            raise ConversionError(f"Missing include: {path}")
        _, body = front_matter(path.read_text(encoding="utf-8"))
        return expand_liquid(body, path.parent, source_root, stack + (path,))
    source = re.sub(r'\{%\s*(.*?)\s*%\}', include, source, flags=re.S)
    if "{%" in source or "{{" in source or "%}" in source or "}}" in source:
        raise ConversionError("Unknown Liquid expression")
    return source


def heading_id(text):
    text = re.sub(r'<[^>]*>', '', text)
    text = re.sub(r'[`*_]', '', text).lower()
    return re.sub(r'\s', '-', re.sub(r'[^\w\s-]', '', text))


def select_sections(source, rule):
    """Select exact Markdown headings before parsing platform-only README HTML.

    Each selected heading includes its descendants, ending at the next heading
    of the same or higher level. Missing, duplicate and overlapping selections
    fail rather than silently losing instructions when the snapshot changes.
    """
    if 'sections' not in rule:
        return source
    headings = list(re.finditer(r'^(#{1,6}) (.+)$', source, re.M))
    selected, spans = [], []
    for name in rule['sections']:
        matches = [h for h in headings if h[2] == name]
        if len(matches) != 1:
            raise ConversionError(f'Selected heading must match once: {name}')
        match = matches[0]
        end = next((h.start() for h in headings if h.start() > match.start()
                    and len(h[1]) <= len(match[1])), len(source))
        if any(match.start() < b and a < end for a, b in spans):
            raise ConversionError(f'Overlapping selected heading: {name}')
        spans.append((match.start(), end))
        # Selected subsections now belong directly beneath the guide's h1.
        section = source[match.start():end].strip()
        selected.append(re.sub(r'^(#{1,6}) ',
                               lambda h: '#' * (len(h[1]) - len(match[1]) + 2) + ' ',
                               section, flags=re.M))
    if not selected or not rule.get('title'):
        raise ConversionError('Section selection requires sections and a title')
    return '# ' + rule['title'] + '\n\n' + '\n\n'.join(selected)


class ImageTag(HTMLParser):
    def __init__(self, rewrite):
        super().__init__(convert_charrefs=True)
        self.rewrite = rewrite
        self.output = None

    def handle_starttag(self, tag, attrs):
        allowed = {"src", "alt", "width", "height", "align", "title"}
        if tag != "img" or self.output is not None or any(k not in allowed or v is None for k, v in attrs):
            raise ConversionError("Unsupported inline HTML")
        if len(dict(attrs)) != len(attrs) or "src" not in dict(attrs):
            raise ConversionError("Invalid img attributes")
        rendered = []
        for key, value in attrs:
            if key == "src":
                value = self.rewrite(value, True)
            rendered.append(f'{key}="{html.escape(value, quote=True)}"')
        self.output = '<img ' + ' '.join(rendered) + '>'

    def handle_startendtag(self, tag, attrs):
        self.handle_starttag(tag, attrs)

    def handle_data(self, data):
        if data.strip():
            raise ConversionError("Unexpected text in img tag")

    def handle_endtag(self, tag):
        raise ConversionError(f"Unknown HTML end tag: {tag}")


class Converter:
    def __init__(self, page, published, known, images=()):
        self.page = page
        self.published = set(published)
        self.known = set(known)
        self.images = set(images)
        self.used_ids = {}

    def rewrite(self, url, image=False):
        parts = urlsplit(url)
        if parts.scheme:
            if parts.scheme not in {"https", "http", "mailto"} or image and parts.scheme == "mailto":
                raise ConversionError(f"Unsupported URL: {url}")
            return url
        if url.startswith("//"):
            raise ConversionError(f"Protocol-relative URL: {url}")
        if url.startswith("/"):
            return UPSTREAM + url
        if image:
            match = re.fullmatch(r'(?:\.\./)*images/([\w.-]+)', parts.path)
            if not match or match[1] not in self.images or parts.query or parts.fragment:
                raise ConversionError(f"Unknown snapshot image: {url}")
            return "images/" + match[1]
        if not parts.path:
            return url
        resolved = posixpath.normpath(posixpath.join(posixpath.dirname(self.page), unquote(parts.path)))
        if resolved not in self.known:
            raise ConversionError(f"Unknown local link in {self.page}: {url}")
        if resolved not in self.published:
            return None
        return Path(resolved).stem + ".html" + ("?" + parts.query if parts.query else "") + ("#" + parts.fragment if parts.fragment else "")

    def inline(self, text):
        output = []
        i = 0
        while i < len(text):
            tail = text[i:]
            if tail.startswith("<!--"):
                end = text.find("-->", i + 4)
                if end < 0:
                    raise ConversionError("Unclosed HTML comment")
                output.append(text[i:end + 3])
                i = end + 3
                continue
            if tail.startswith("\\"):
                if i + 1 == len(text):
                    output.append("<br>")
                    i += 1
                elif text[i + 1] in r'\`*_{}[]()#+-.!<>|':
                    output.append(html.escape(text[i + 1]))
                    i += 2
                else:
                    output.append("\\")
                    i += 1
                continue
            if tail.startswith("`"):
                match = re.match(r'(`+)(.*?)\1', tail, re.S)
                if not match:
                    raise ConversionError("Unclosed code span")
                output.append("<code>" + html.escape(match[2]) + "</code>")
                i += match.end()
                continue
            is_image = tail.startswith("![")
            if is_image or tail.startswith("["):
                start = i + (2 if is_image else 1)
                depth, end = 1, start
                while end < len(text) and depth:
                    if text[end] == "[":
                        depth += 1
                    elif text[end] == "]":
                        depth -= 1
                    end += 1
                if depth or text[end:end + 1] != "(":
                    raise ConversionError(f"Unsupported link syntax: {tail[:80]}")
                finish = end + 1
                depth = 1
                while finish < len(text) and depth:
                    if text[finish] == "(":
                        depth += 1
                    elif text[finish] == ")":
                        depth -= 1
                    finish += 1
                if depth:
                    raise ConversionError("Unclosed link target")
                target = text[end + 1:finish - 1]
                match = re.fullmatch(r'(\S+?)(?:\s+"([^"]*)")?', target)
                if not match:
                    raise ConversionError(f"Unsupported link target: {target}")
                url = self.rewrite(match[1], is_image)
                title = f' title="{html.escape(match[2], quote=True)}"' if match[2] else ''
                label = text[start:end - 1]
                if is_image:
                    output.append(f'<img src="{html.escape(url, quote=True)}" alt="{html.escape(label, quote=True)}"{title}>')
                else:
                    label = self.inline(label)
                    output.append(label if url is None else f'<a href="{html.escape(url, quote=True)}"{title}>{label}</a>')
                i = finish
                continue
            match = re.match(r'<(https?://[^<>\s]+)>', tail)
            if match:
                url = html.escape(match[1], quote=True)
                output.append(f'<a href="{url}">{url}</a>')
                i += match.end()
                continue
            match = re.match(r'<img\b[^>]*>', tail)
            if match:
                parser = ImageTag(self.rewrite)
                parser.feed(match[0])
                parser.close()
                if parser.output is None:
                    raise ConversionError("Invalid img tag")
                output.append(parser.output)
                i += match.end()
                continue
            match = re.match(r'<br\s*/?>', tail)
            if match:
                output.append("<br>")
                i += match.end()
                continue
            match = re.match(r'<a id="([\w-]+)"></a>', tail)
            if match:
                output.append(match[0])
                i += match.end()
                continue
            if re.match(r'</?[A-Za-z][^>]*>', tail) or tail.startswith("{%") or tail.startswith("{{"):
                raise ConversionError(f"Unsupported HTML/Liquid: {tail[:80]}")
            marker = next((m for m in ("**", "__", "*", "_") if tail.startswith(m)), None)
            if marker:
                # Underscores inside words/file names are ordinary text.
                if marker == "_" and i and text[i - 1].isalnum():
                    marker = None
                if marker:
                    end = text.find(marker, i + len(marker))
                    if end < 0:
                        raise ConversionError(f"Unclosed emphasis: {tail[:80]}")
                    tag = "strong" if len(marker) == 2 else "em"
                    output.append(f'<{tag}>' + self.inline(text[i + len(marker):end]) + f'</{tag}>')
                    i = end + len(marker)
                    continue
            if tail.startswith("~~") or re.match(r'!\[|\[\^', tail):
                raise ConversionError(f"Unsupported inline syntax: {tail[:80]}")
            output.append(html.escape(text[i]))
            i += 1
        return ''.join(output)

    @staticmethod
    def list_match(line):
        return re.match(r'^( *)([-+*]|\d+\.) +(.*)$', line)

    def render(self, source):
        lines = source.splitlines()
        output = []
        i = 0
        while i < len(lines):
            line = lines[i]
            if not line.strip():
                i += 1
                continue
            if re.match(r'^\s*\d+\)\s+', line):
                raise ConversionError(f"Unsupported ordered-list delimiter: {line[:80]}")
            if i + 1 < len(lines) and re.fullmatch(r'(?:=+|-+)\s*', lines[i + 1]) and line.strip() and not line.startswith(('#', '```')):
                raise ConversionError(f"Unsupported Setext heading: {line[:80]}")
            if line.startswith("<!--"):
                comment = [line]
                while "-->" not in comment[-1]:
                    i += 1
                    if i == len(lines):
                        raise ConversionError("Unclosed block comment")
                    comment.append(lines[i])
                output.append(self.inline('\n'.join(comment)))
                i += 1
                continue
            fence = re.fullmatch(r'```([\w-]*)\s*', line)
            if fence:
                code = []
                i += 1
                while i < len(lines) and lines[i] != "```":
                    code.append(lines[i])
                    i += 1
                if i == len(lines):
                    raise ConversionError("Unclosed code fence")
                attr = f' class="language-{fence[1]}"' if fence[1] else ''
                output.append(f'<pre><code{attr}>' + html.escape('\n'.join(code)) + '</code></pre>')
                i += 1
                continue
            heading = re.fullmatch(r'(#{1,6}) +(.*)', line)
            if heading:
                title = heading[2]
                explicit = re.fullmatch(r'(.*?) \{#([\w-]+)\}', title)
                if explicit:
                    title, ident = explicit.groups()
                else:
                    ident = heading_id(title)
                count = self.used_ids.get(ident, 0)
                self.used_ids[ident] = count + 1
                actual = ident + (f'-{count}' if count else '')
                level = len(heading[1])
                cls = ' class="page-title"' if level == 1 else ''
                output.append(f'<h{level} id="{actual}"{cls}>' + self.inline(title) + f'</h{level}>')
                i += 1
                continue
            if re.fullmatch(r'(?:---+|\*\*\*+|___+)\s*', line):
                output.append('<hr>')
                i += 1
                continue
            if line.startswith('>'):
                quoted = []
                while i < len(lines) and lines[i].startswith('>'):
                    quoted.append(re.sub(r'^> ?', '', lines[i]))
                    i += 1
                output.append('<blockquote>' + self.render('\n'.join(quoted)) + '</blockquote>')
                continue
            if line.startswith('|'):
                def cells(row):
                    return [c.strip() for c in row.strip().strip('|').split('|')]
                heads = cells(line)
                if i + 1 == len(lines) or not all(re.fullmatch(r':?-{3,}:?', c) for c in cells(lines[i + 1])):
                    raise ConversionError("Unsupported table header")
                separators = cells(lines[i + 1])
                if len(heads) != len(separators):
                    raise ConversionError("Table column mismatch")
                aligns = ['center' if c.startswith(':') and c.endswith(':') else 'right' if c.endswith(':') else 'left' for c in separators]
                def row(values, tag):
                    if len(values) != len(heads):
                        raise ConversionError("Table column mismatch")
                    return '<tr>' + ''.join(f'<{tag} style="text-align:{align}">{self.inline(c)}</{tag}>' for c, align in zip(values, aligns)) + '</tr>'
                table = ['<div class="table-wrap"><table><thead>', row(heads, 'th'), '</thead><tbody>']
                i += 2
                while i < len(lines) and lines[i].startswith('|'):
                    table.append(row(cells(lines[i]), 'td'))
                    i += 1
                output.append('\n'.join(table) + '</tbody></table></div>')
                continue
            item = self.list_match(line)
            if item:
                indent = len(item[1])
                ordered = item[2][0].isdigit()
                tag = 'ol' if ordered else 'ul'
                start = f' start="{int(item[2][:-1])}"' if ordered and item[2] != '1.' else ''
                items = [f'<{tag}{start}>']
                while i < len(lines):
                    item = self.list_match(lines[i])
                    if not item or len(item[1]) != indent or item[2][0].isdigit() != ordered:
                        break
                    content_indent = item.start(3)
                    body = [item[3]]
                    i += 1
                    while i < len(lines):
                        nxt = self.list_match(lines[i])
                        if nxt and len(nxt[1]) <= indent:
                            break
                        if lines[i].strip() and len(lines[i]) - len(lines[i].lstrip(' ')) <= indent:
                            break
                        body.append(lines[i][min(content_indent, len(lines[i]) - len(lines[i].lstrip(' '))):])
                        i += 1
                    rendered = self.render('\n'.join(body))
                    items.append('<li>' + rendered + '</li>')
                output.append('\n'.join(items) + f'</{tag}>')
                continue
            if line.startswith(('    ', '\t', '~~~', '```', '#', '[^')) or re.match(r'^\[[^]]+\]:', line):
                raise ConversionError(f"Unsupported block: {line[:80]}")
            paragraph = []
            while i < len(lines) and lines[i].strip():
                if paragraph and (self.list_match(lines[i]) or lines[i].startswith(('#', '```', '>', '|', '<!--')) or re.fullmatch(r'---+', lines[i])):
                    break
                raw = lines[i]
                if re.match(r'^\s*\d+\)\s+', raw) or i + 1 < len(lines) and re.fullmatch(r'(?:=+|-+)\s*', lines[i + 1]):
                    raise ConversionError(f"Unsupported Markdown block in paragraph: {raw[:80]}")
                paragraph.append(self.inline(raw.rstrip()) + ('<br>' if raw.endswith('  ') else ''))
                i += 1
            output.append('<p>' + '\n'.join(paragraph) + '</p>')
        return '\n'.join(output)


def note_box(content):
    return '<div class="box info"><div class="box-body">' + content + '</div></div>'


def section_span(body, heading):
    matches = list(re.finditer(rf'<h([1-6]) id="{re.escape(heading)}"[^>]*>.*?</h\1>', body))
    if len(matches) != 1:
        raise ConversionError(f"Override heading must match once: {heading}")
    match = matches[0]
    following = re.search(rf'<h[1-{int(match[1])}]\b', body[match.end():])
    end = match.end() + following.start() if following else len(body)
    return match, end


def apply_metadata_overrides(metadata, rules):
    """Correct search metadata with the same exact-match policy as the body."""
    metadata = metadata.copy()
    for rule in rules:
        if rule['operation'] == 'replace_metadata':
            field = rule['field']
            if field not in {'title', 'description'} or metadata.get(field) != rule['anchor']:
                raise ConversionError(f'Override metadata must match once: {rule}')
            metadata[field] = rule['replacement']
    return metadata


def apply_overrides(body, rules, converter):
    """Apply exact, unique HTML anchors. Never silently skip a stale rule."""
    for rule in rules:
        prefix = suffix = ''
        if rule.get('scope_heading_id'):
            scope, end = section_span(body, rule['scope_heading_id'])
            prefix, body, suffix = body[:scope.start()], body[scope.start():end], body[end:]
        op = rule['operation']
        if op == 'move_section_before_heading':
            match, end = section_span(body, rule['heading_id'])
            section = body[match.start():end]
            body = body[:match.start()] + body[end:]
            destination, _ = section_span(body, rule['before_heading_id'])
            body = body[:destination.start()] + section + body[destination.start():]
            body = prefix + body + suffix
            continue
        elif op == 'replace_paragraph':
            anchor = '<p>' + converter.inline(rule['anchor']) + '</p>'
            replacement = ('<p>' + converter.inline(rule['replacement']) + '</p>') if rule['replacement'] else ''
        elif op in {'remove_section', 'insert_note'}:
            match, end = section_span(body, rule['heading_id'])
            if op == 'insert_note':
                anchor = match[0]
                replacement = anchor + '\n' + note_box(converter.inline(rule['note']))
            else:
                anchor = body[match.start():end]
                replacement = match[0] + '\n' if rule.get('keep_heading') else ''
                replacement += note_box(converter.inline(rule['note'])) + '\n' if rule.get('note') else ''
        elif op == 'insert_before_heading':
            match, _ = section_span(body, rule['heading_id'])
            anchor = match[0]
            replacement = converter.render(rule['content']) + '\n' + anchor
        elif op == 'replace_html':
            anchor, replacement = rule['anchor'], rule['replacement']
        elif op == 'replace_inline':
            anchor = converter.inline(rule['anchor'])
            replacement = converter.inline(rule['replacement'])
        else:
            raise ConversionError(f"Unknown override operation: {op}")
        if body.count(anchor) != 1:
            raise ConversionError(f"Override anchor must match once ({body.count(anchor)}): {rule}")
        body = prefix + body.replace(anchor, replacement, 1) + suffix
    return body


def split_category(body, filename):
    """Use the category's explicit list, retaining globally assigned heading ids.

    Only sections before/including the list are introductory. Every subsequent
    h2 must be listed, even if the source order differs from the list order.
    Corrections run first, so removed subsections cannot acquire dangling links.
    """
    listing, end = section_span(body, 'プラグイン一覧')
    if listing[1] != '2':
        raise ConversionError(f'Plugin list must be h2: {filename}')
    content = body[listing.end():end].strip()
    if not content.startswith('<ul>') or not content.endswith('</ul>'):
        raise ConversionError(f'Unsupported plugin list: {filename}')
    entries = []
    items = re.findall(r'<li>(.*?)</li>', content, re.S)
    for item in items:
        match = re.fullmatch(r'<p><a href="#([^"<>]+)">([^<>]+)</a>(?:[^<>]*)</p>', item, re.S)
        if not match or not re.fullmatch(r'[\w-]+', match[1]):
            raise ConversionError(f'Unsupported plugin list entry: {filename}: {item}')
        entries.append((match[1], html.unescape(match[2])))
    expected = '<ul>\n' + '\n'.join('<li>' + item + '</li>' for item in items) + '</ul>'
    if not entries or re.sub(r'\s+', '', content) != re.sub(r'\s+', '', expected):
        raise ConversionError(f'Unknown content in plugin list: {filename}')
    anchors = [anchor for anchor, _ in entries]
    if len(anchors) != len(set(anchors)):
        raise ConversionError(f'Duplicate plugin list anchor: {filename}')
    sections = list(re.finditer(r'<h([12]) id="([^"]+)"[^>]*>(.*?)</h\1>', body[end:], re.S))
    if any(section[1] != '2' for section in sections) or {s[2] for s in sections} != set(anchors) or len(sections) != len(entries):
        raise ConversionError(f'Plugin list/sections mismatch: {filename}: listed={anchors}, sections={[s[2] for s in sections]}')
    by_anchor = {}
    for i, section in enumerate(sections):
        start = end + section.start()
        finish = end + sections[i + 1].start() if i + 1 < len(sections) else len(body)
        label = html.unescape(section[3])
        by_anchor[section[2]] = (label, body[start:finish].strip())
    plugins = []
    for anchor, label in entries:
        section_label, section_body = by_anchor[anchor]
        if label != section_label:
            raise ConversionError(f'Plugin list/heading label mismatch: {filename}#{anchor}')
        plugins.append({'anchor': anchor, 'label': label, 'filename': filename[:-5] + '-' + anchor + '.html', 'body': section_body})
    return body[:end].strip(), plugins


def split_link_map(bodies, categories):
    """Map original category fragments to their post-correction owner page."""
    destinations = {}
    for filename, (_, _, body) in bodies.items():
        for ident in re.findall(r'\bid="([^"]+)"', body):
            key = (filename, ident)
            if key in destinations:
                raise ConversionError(f'Duplicate generated id: {filename}#{ident}')
            destinations[key] = (filename, ident)
    for category, plugins in categories.items():
        for plugin in plugins:
            for ident in re.findall(r'\bid="([^"]+)"', plugin['body']):
                destinations[(category, ident)] = (plugin['filename'], '' if ident == plugin['anchor'] else ident)
    return destinations


def rewrite_split_links(body, origin, destinations):
    # Overrides see the original converted links. Remap only after validating
    # their anchors, and resolve in-page links against the source category.
    def replace(match):
        parts = urlsplit(html.unescape(match[1]))
        if parts.scheme or parts.path.startswith('../') or not parts.fragment:
            return match[0]
        key = (parts.path or origin, unquote(parts.fragment))
        if key not in destinations:
            raise ConversionError(f'Unknown split fragment: {origin} -> {match[1]}')
        filename, fragment = destinations[key]
        target = filename + ('?' + parts.query if parts.query else '') + ('#' + fragment if fragment else '')
        return 'href="' + html.escape(target, quote=True) + '"'
    return re.sub(r'href="([^"]+)"', replace, body)


def plugin_body(body):
    """Promote plugin h2 and its subsections while preserving fragment ids."""
    def promote(match):
        slash, level, attrs = match.groups()
        level = int(level) - 1
        cls = ' class="page-title"' if level == 1 and not slash else ''
        return f'<{slash}h{level}{attrs}{cls}>'
    return re.sub(r'<(/?)h([2-6])([^>]*)>', promote, body)


def chrome(title, description, body, filename, pages, commit, categories, category=None):
    esc = html.escape
    nav = ['<a href="../effetune.html">音響調整</a>', '<a href="../index.html">マニュアル目次</a>']
    for name, label in [('index.html', 'mIV Sound 説明書の目次'), *pages, ('license.html', 'MIT License')]:
        active = ' class="active"' if name == filename else ''
        nav.append(f'<a href="{name}"{active}>{esc(label)}</a>')
        if name == category:
            for plugin in categories[name]:
                active = 'sub active' if plugin['filename'] == filename else 'sub'
                current = ' aria-current="page"' if plugin['filename'] == filename else ''
                nav.append(f'<a href="{plugin["filename"]}" class="{active}"{current}>{esc(plugin["label"])}</a>')
    breadcrumb = '<a href="index.html">mIV Sound 説明書</a>'
    if category:
        breadcrumb += f'<span class="sep">›</span><a href="{category}">{esc(dict(pages)[category])}</a>'
    if filename not in {'index.html', category}:
        breadcrumb += f'<span class="sep">›</span><span aria-current="page">{esc(re.sub(r" - mIV Sound$", "", title))}</span>'
    url = f'https://mikage.to/mimageviewer/manual/sound/{filename}'
    attribution = f'mIV Sound は EffeTune / EffeTune Mixwright (作者: Frieve、MIT License) を元にした mImageViewer 専用の派生版です。<a href="https://github.com/MikageSawatari/miv-sound">mIV Sound のソース</a>を公開しています。この説明は EffeTune の<a href="https://github.com/Frieve-A/effetune/tree/{commit}/docs/i18n/ja">公式ドキュメント</a> (<a href="license.html">MIT License</a>) を音響調整に合わせて転載・一部修正したものです'
    return f'''<!DOCTYPE html>
<!-- Generated by scripts/gen-effetune-docs.py; edit the script/overrides, not this file. -->
<html lang="ja">
<head>
  <meta charset="UTF-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>{esc(title)}｜mImageViewer</title>
  <meta name="description" content="{esc(description, quote=True)}">
  <link rel="canonical" href="{url}">
  <link rel="stylesheet" href="../style.css">
  <style>.content img {{ max-width:100%; height:auto; }} .content pre {{ overflow-x:auto; }} .content pre.license {{ white-space:pre-wrap; overflow-wrap:anywhere; }} .content li p {{ margin-bottom:0; }} .content ul ul, .content ol ul {{ margin:0; }}</style>
</head>
<body>
<header class="site-header"><span class="logo">mImageViewer</span><nav class="breadcrumb"><a href="../../index.html">ホーム</a><span class="sep">›</span><a href="../index.html">マニュアル</a><span class="sep">›</span>{breadcrumb}</nav></header>
<div class="layout">
  <aside class="sidebar"><div class="sidebar-label">mIV Sound</div><nav>
    {chr(10).join(nav)}
  </nav></aside>
  <main class="content">
    {note_box(attribution + '。')}
{body}
  </main>
</div>
<footer><p>原文: Frieve-A (MIT License) / mImageViewer 向け編集: Mikage Sawatari</p></footer>
</body>
</html>
'''


def generate(snapshot, version, docs_version=None):
    provenance = (snapshot / 'SOURCE.md').read_text(encoding='utf-8')
    association = re.search(r'^- mIV Sound: ([0-9A-Za-z.-]+)$', provenance, re.M)
    if not association or 'v' + association[1] != version:
        documented = association[1] if association else 'unspecified'
        raise ConversionError(f"Snapshot is associated with mIV Sound {documented}, not {version}; supply/review matching SOURCE.md and snapshot")
    if docs_version is None:
        definition = (ROOT / 'config/miv-sound.rs').read_text(encoding='utf-8')
        pin = re.search(r'^pub const DOCS_VERSION: &str = "([^"\\]+)";$', definition, re.M)
        if not pin:
            raise ConversionError('DOCS_VERSION is required to verify the upstream snapshot')
        docs_version = pin[1]
    upstream_version = re.search(r'^- Docs version: (v[0-9A-Za-z.-]+)$', provenance, re.M)
    if not upstream_version or upstream_version[1] != docs_version:
        raise ConversionError(f'Snapshot docs version does not match DOCS_VERSION {docs_version}')
    selection = json.loads((RULES / 'selection.json').read_text(encoding='utf-8'))
    source_dir = snapshot / 'ja'
    known = {p.relative_to(source_dir).as_posix() for p in source_dir.rglob('*.md')}
    if known != set(selection):
        raise ConversionError(f"Selection inventory changed: {sorted(known ^ set(selection))}")
    published = {p for p, rule in selection.items() if rule['include']}
    stems = [Path(p).stem for p in published]
    if len(stems) != len(set(stems)) or {'index', 'license'} & set(stems):
        raise ConversionError("Output filename collision")
    match = re.search(r'^- Commit: ([0-9a-f]{40})\b', provenance, re.M)
    if not match:
        raise ConversionError("SOURCE.md must identify the 40-character upstream commit")
    commit = match[1]
    images = {p.name for p in (snapshot / 'images').iterdir() if p.is_file()}
    pages, bodies, categories, contexts = [], {}, {}, {}
    overrides = {p.stem: json.loads(p.read_text(encoding='utf-8')) for p in sorted(RULES.glob('*.json')) if p.name != 'selection.json'}
    if set(overrides) - set(stems):
        raise ConversionError("Override for an unpublished page")
    for page in sorted(published):
        path = source_dir / page
        meta, source = front_matter(path.read_text(encoding='utf-8'))
        source = expand_liquid(source, path.parent, source_dir, (path.resolve(),))
        source = select_sections(source, selection[page])
        page_rules = overrides.get(path.stem, [])
        meta = apply_metadata_overrides(meta, page_rules)
        converter = Converter(page, published, known, images)
        body = converter.render(source)
        body = apply_overrides(body, [r for r in page_rules if r['operation'] != 'replace_metadata'], converter)
        body = body.replace('EffeTune', 'mIV Sound')
        title = (meta.get('title') or re.search(r'^# (.+)$', source, re.M)[1]).replace('EffeTune', 'mIV Sound')
        label = re.sub(r' - mIV Sound$', '', title)
        filename = path.stem + '.html'
        pages.append((filename, label))
        bodies[filename] = (title, meta.get('description', label).replace('EffeTune', 'mIV Sound'), body)
        if page.startswith('plugins/'):
            _, categories[filename] = split_category(body, filename)
            contexts[filename] = []
            for rule in overrides.get(path.stem, []):
                if rule.get('repeat_on_plugins'):
                    heading, _ = section_span(body, rule['heading_id'])
                    if rule['operation'] != 'insert_note' or heading[1] != '1' or rule.get('scope_heading_id'):
                        raise ConversionError('Only category h1 notes may repeat on plugin pages')
                    contexts[filename].append(note_box(converter.inline(rule['note']).replace('EffeTune', 'mIV Sound')))
    destinations = split_link_map(bodies, categories)
    owners = {}
    for category, plugins in categories.items():
        title, description, full_body = bodies[category]
        intro, _ = split_category(full_body, category)
        bodies[category] = (title, description, rewrite_split_links(intro, category, destinations))
        owners[category] = category
        for i, plugin in enumerate(plugins):
            name = plugin['filename']
            if name in bodies or name in {'index.html', 'license.html'}:
                raise ConversionError(f'Split filename collision: {name}')
            links = []
            if i:
                previous = plugins[i - 1]
                links.append(f'<a rel="prev" href="{previous["filename"]}">前へ: {html.escape(previous["label"])}</a>')
            if i + 1 < len(plugins):
                following = plugins[i + 1]
                links.append(f'<a rel="next" href="{following["filename"]}">次へ: {html.escape(following["label"])}</a>')
            navigation = '<nav aria-label="カテゴリ内の前後のエフェクト">' + ' / '.join(links) + '</nav>' if links else ''
            # Include a category introduction link so shared instructions (e.g.
            # spectrum overlay) remain discoverable from direct plugin visits.
            context = '\n'.join(contexts[category]) + f'\n<p><a href="{category}">カテゴリの説明とプラグイン一覧</a></p>'
            body = plugin_body(plugin['body'])
            heading_end = body.index('</h1>') + len('</h1>')
            body = rewrite_split_links(body[:heading_end] + '\n' + context + body[heading_end:], category, destinations)
            bodies[name] = (plugin['label'] + ' - mIV Sound', plugin['label'] + ' の設定と使い方。', body + '\n' + navigation)
            owners[name] = category
    for name in set(bodies) - set(owners):
        title, description, body = bodies[name]
        bodies[name] = (title, description, rewrite_split_links(body, name, destinations))
    listing = []
    for name, label in pages:
        plugins = categories.get(name, [])
        sublist = '<ul>' + ''.join(f'<li><a href="{p["filename"]}">{html.escape(p["label"])}</a></li>' for p in plugins) + '</ul>' if plugins else ''
        listing.append(f'<li><a href="{name}">{html.escape(label)}</a>{sublist}</li>')
    listing = '\n'.join(listing)
    bodies['index.html'] = ('mIV Sound 説明書', '音響調整 mIV Sound のエフェクトと操作の説明。', '<h1 class="page-title">mIV Sound 説明書</h1>\n<p>mImageViewer での開き方、設定の保存先、リモート配信の注意点は<a href="../effetune.html">音響調整</a>をご覧ください。エフェクトごとの設定と画面内の操作を以下にまとめています。</p>\n<p>再生位置を表示する Counter と Counter Gallery は、<a href="visualizer.html#miv-counter">Visualizer の Counter</a>をご覧ください。</p>\n<p>AI アプリが音響調整を編集している間は、画面上辺に「AI アプリが編集しています。この間は操作できません」の帯が出て、画面の操作をロックします。「ロックを解除」を押せば自分で解除できます。窓を閉じているときは、ツールバーの「音響調整」で開いてください。ロック直前の入力やプリセット保存の注意点と、A / B での聴き比べは<a href="../ai-integration.html#sound">AI アプリに音響調整を頼む手順</a>をご覧ください。</p>\n<ul>' + listing + '</ul>')
    license_text = (snapshot / 'LICENSE').read_text(encoding='utf-8')
    bodies['license.html'] = ('mIV Sound — MIT License', '原文 EffeTune の MIT License 全文と派生版のクレジット。', '<h1 class="page-title">MIT License</h1>\n<p>mIV Sound は EffeTune / EffeTune Mixwright (作者: Frieve) を元にした派生版です。以下は説明書の原文 EffeTune のライセンスです。</p>\n<pre class="license">' + html.escape(license_text) + '</pre>')
    result = {name: chrome(title, description, body, name, pages, commit, categories, owners.get(name)).encode('utf-8') for name, (title, description, body) in bodies.items()}
    # Check all generated Markdown links after corrections (including fragments).
    ids = {name: set(re.findall(r'\bid="([^"]+)"', content.decode())) for name, content in result.items()}
    for name, content in result.items():
        for target in re.findall(r'href="([^"]+)"', content.decode()):
            parts = urlsplit(html.unescape(target))
            if parts.scheme:
                continue
            if parts.path.startswith('../'):
                destination = (MANUAL / 'sound' / unquote(parts.path)).resolve()
                if not destination.is_relative_to((MANUAL.parent.parent).resolve()) or not destination.is_file():
                    raise ConversionError(f"Broken generated link: {name} -> {target}")
                continue
            destination = parts.path or name
            if destination not in result or parts.fragment and unquote(parts.fragment) not in ids[destination]:
                raise ConversionError(f"Broken generated link: {name} -> {target}")
    for name in sorted(images):
        result['images/' + name] = (snapshot / 'images' / name).read_bytes()
    return result


def redirect_block(output):
    # OR short-circuits: %1 is a current filename or the fallback index.html.
    # Legacy EffeTune URLs include the formerly current version and entry root.
    files = '|'.join(re.escape(name) for name in sorted(output))
    conditions = [f'  RewriteCond $1 ^({files})$ [OR]',
                  r'  RewriteCond index.html ^(index\.html)$']
    target = 'https://mikage.to/mimageviewer/manual/sound/%1'
    return '\n'.join([
        REDIRECT_BEGIN,
        '  # Generated by scripts/gen-effetune-docs.py; do not edit this block.',
        '  # Keep current filenames; missing pages and version roots go to index.html.',
        *conditions,
        f'  RewriteRule ^manual/(?:effetune|sound)/{VERSION_PATTERN}(?:/(.*))?$ {target} [R=301,L]',
        r'  RewriteRule ^manual/effetune/?(?:index\.html)?$ https://mikage.to/mimageviewer/manual/sound/index.html [R=301,L]',
        f'  RewriteCond $1 !^({files})$',
        r'  RewriteRule ^manual/sound/(.+)$ https://mikage.to/mimageviewer/manual/sound/index.html [R=301,L]',
        REDIRECT_END,
        '',
    ])


def updated_htaccess(data, output):
    text = data.decode('utf-8').replace('\r\n', '\n')
    modules = list(re.finditer(r'<IfModule mod_rewrite\.c>\n(.*?)</IfModule>', text, re.S))
    if len(modules) != 1:
        raise ConversionError('.htaccess must have exactly one mod_rewrite block')
    module = modules[0]
    body = module[1]
    block = redirect_block(output)
    if REDIRECT_BEGIN in text or REDIRECT_END in text:
        if text.count(REDIRECT_BEGIN) != 1 or text.count(REDIRECT_END) != 1:
            raise ConversionError('Malformed EffeTune redirect markers in .htaccess')
        start, end = body.find(REDIRECT_BEGIN), body.find(REDIRECT_END)
        if start < 0 or end < start:
            raise ConversionError('EffeTune redirect markers must be inside mod_rewrite in order')
        end += len(REDIRECT_END)
        if body[end:end + 1] != '\n':
            raise ConversionError('EffeTune redirect end marker must be on its own line')
        body = body[:start] + block + body[end + 1:]
    else:
        body += '\n' + block
    return (text[:module.start(1)] + body + text[module.end(1):]).encode('utf-8')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('snapshot', nargs='?', type=Path, default=DEFAULT_SOURCE)
    parser.add_argument('--version', help='Published version (v prefix), only if VERSION is absent')
    parser.add_argument('--check', action='store_true')
    args = parser.parse_args()
    identity_file = ROOT / 'config/miv-sound.rs'
    definition = identity_file.read_text(encoding='utf-8') if identity_file.is_file() else ''
    pin = re.search(r'^pub const VERSION: &str = "([^"\\]+)";$', definition, re.M)
    version = 'v' + pin[1] if pin else args.version
    docs_pin = re.search(r'^pub const DOCS_VERSION: &str = "([^"\\]+)";$', definition, re.M)
    docs_version = docs_pin[1] if docs_pin else None
    if not version or not re.fullmatch(VERSION_PATTERN, version):
        parser.error('A valid manual version is required (VERSION or --version)')
    try:
        output = generate(args.snapshot.resolve(), version, docs_version) if docs_version else generate(args.snapshot.resolve(), version)
        htaccess = MANUAL.parent / '.htaccess'
        htaccess_data = updated_htaccess(htaccess.read_bytes(), output)
    except (ConversionError, OSError, KeyError, json.JSONDecodeError) as exc:
        print(f'ERROR: {exc}', file=sys.stderr)
        return 1
    destination = MANUAL / 'sound'
    old_versions = sorted(p.name for p in destination.glob('v*') if p.is_dir())
    existing = {p.relative_to(destination).as_posix() for p in destination.rglob('*')
                if p.is_file() and p.relative_to(destination).parts[0] not in old_versions}
    stale = sorted(name for name, data in output.items() if not (destination / name).is_file() or (destination / name).read_bytes() != data)
    extra = sorted(existing - set(output))
    htaccess_stale = htaccess.read_bytes() != htaccess_data
    legacy_exists = (MANUAL / 'effetune').exists()
    if args.check:
        if stale or extra or htaccess_stale or old_versions or legacy_exists:
            print(f'Stale mIV Sound output: changed/missing={stale}, unexpected={extra}, htaccess_stale={htaccess_stale}, old_versions={old_versions}, legacy_effetune={legacy_exists}', file=sys.stderr)
            return 1
        print(f'mIV Sound output is current: {len(output)} fixed-URL files + redirects ({version})')
        return 0
    # Never delete files; refuse arbitrary extras outside leftover version trees.
    if extra:
        print(f'ERROR: unexpected output files; review/remove explicitly: {extra}', file=sys.stderr)
        return 1
    for name, data in sorted(output.items()):
        path = destination / name
        path.parent.mkdir(parents=True, exist_ok=True)
        if name in stale:
            path.write_bytes(data)
    if htaccess_stale:
        htaccess.write_bytes(htaccess_data)
    if old_versions:
        print(f'WARNING: remove old mIV Sound directories before publishing: {old_versions}; --check will fail', file=sys.stderr)
    if legacy_exists:
        print('WARNING: remove legacy manual/effetune generated files before publishing; --check will fail', file=sys.stderr)
    print(f'Generated {len(output)} fixed-URL files + redirects ({version}); updated {len(stale) + int(htaccess_stale)}')
    return 0


if __name__ == '__main__':
    sys.exit(main())
