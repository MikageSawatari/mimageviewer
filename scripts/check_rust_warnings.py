#!/usr/bin/env python3
"""Gate rustc warning growth; --update records an explicitly accepted baseline.

Only local path packages under the repository are counted. Each distinct primary
source span counts separately, including spans grouped into one warning.
Identical spans replayed for lib, lib-test, or cached Cargo diagnostics count
once. Spanless warnings count once per key. Positions never enter the baseline,
so moving a warning does not change its key.
"""
from __future__ import annotations

import argparse
from collections import Counter, defaultdict
import json
import ntpath
from pathlib import Path
import posixpath
import re
import subprocess
import sys
from urllib.parse import unquote, urlsplit

# Invoke-MivTool reads both streams as UTF-8, including on CP932 Windows.
if hasattr(sys.stdout, "reconfigure"):
    try:
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
        sys.stderr.reconfigure(encoding="utf-8", errors="replace")
    except (AttributeError, OSError):
        pass

COMMAND = ["cargo", "check", "--locked", "-p", "mimageviewer", "--all-targets",
           "--features", "test-script", "--message-format=json"]
HEADER = """# rustc warning baseline v2: JSON object per line; positions are not keys.
# Command: python scripts/check_rust_warnings.py --update
# Scope: mimageviewer and repository-local path dependencies, not registry/clippy.
# Count: distinct primary source spans, deduplicated across targets and replays.
# Update only warnings explicitly accepted by the design lead (e.g. detached freeze).
# Explain retained warnings and baseline changes in the commit message.
"""


def path_module(root):
    return ntpath if re.match(r"^[A-Za-z]:[/\\]", root) or root.startswith("\\\\") else posixpath


def relative_path(raw, root, base=None):
    """Return a normalized repository-relative path, or None outside the tree."""
    module = path_module(root)
    root = module.normpath(root)
    raw = raw.replace("\\", "/")
    path = module.normpath(module.join(base or root, raw))
    try:
        if module.normcase(module.commonpath([root, path])) != module.normcase(root):
            return None
    except ValueError:  # Different Windows drives.
        return None
    return module.relpath(path, root).replace("\\", "/")


def package_directory(package_id):
    # Cargo >=1.77: path+file:///...#name@version; older Cargo: name version (path+file:///...).
    if not isinstance(package_id, str):
        raise ValueError(f"Unsupported Cargo package ID: {package_id!r}")
    if package_id.startswith(("registry+", "git+")):
        return None
    if package_id.startswith("path+"):
        source, separator, fragment = package_id.partition("#")
        if not separator or not fragment or "#" in fragment:
            raise ValueError(f"Unsupported Cargo package ID: {package_id!r}")
    else:
        # Only the final ')' closes the old source wrapper. Inner parentheses
        # (including unmatched ones) and spaces are legal directory characters.
        match = re.fullmatch(r"\S+ \S+ \((.+)\)", package_id)
        if not match:
            raise ValueError(f"Unsupported Cargo package ID: {package_id!r}")
        source = match.group(1)
        if source.startswith(("registry+", "git+")):
            return None
    if not source.startswith("path+file://") or any(char in source for char in "\r\n\t"):
        raise ValueError(f"Unsupported Cargo package ID: {package_id!r}")
    url = urlsplit(source[5:])
    if not url.path.startswith("/") or url.fragment:
        raise ValueError(f"Unsupported Cargo package ID: {package_id!r}")
    # Cargo file sources have no query; an unescaped '?' belongs to the path.
    # Decode only after isolating the source, so encoded delimiters stay intact.
    raw_path = url.path + ("?" + url.query if "?" in source else "")
    path = unquote(raw_path, errors="strict")
    if re.match(r"^/[A-Za-z]:/", path):
        path = path[1:]
    if url.netloc and url.netloc != "localhost":
        path = "//" + url.netloc + path
    return path


def source_file(raw, root, package):
    # rustc paths may be absolute, workspace-relative, or package-relative.
    # A path prefixed with the package's workspace location is already relative
    # to the workspace; bare src/... in a dependency is relative to that package.
    package_rel = relative_path(package, root)
    normalized = path_module(root).normpath(raw).replace("\\", "/")
    if package_rel != "." and not normalized.startswith(package_rel + "/"):
        return relative_path(normalized, root, package)
    return relative_path(normalized, root)


def collect_warnings(lines, root):
    occurrences = defaultdict(set)
    finished = False
    for number, line in enumerate(lines, 1):
        if not line.strip():
            continue
        try:
            record = json.loads(line)
        except ValueError as error:
            raise ValueError(f"Invalid Cargo JSON on line {number}: {error}") from error
        if not isinstance(record, dict):
            raise ValueError(f"Invalid Cargo record on line {number}")
        if record.get("reason") == "build-finished":
            finished = record.get("success") is True
        if record.get("reason") != "compiler-message":
            continue
        message = record["message"]
        if message.get("level") == "error":
            print(message.get("rendered") or message.get("message"), file=sys.stderr)
        if message.get("level") != "warning":
            continue
        lint = (message.get("code") or {}).get("code") or ""
        if lint.startswith("clippy::"):
            continue
        package = package_directory(record.get("package_id", ""))
        if package is None or relative_path(package, root) is None:
            continue
        spans = message.get("spans", [])
        primary = [span for span in spans if span.get("is_primary")]
        primary = primary or spans[:1]
        positions = []
        for span in primary:
            file = source_file(span["file_name"], root, package)
            if file is not None:
                positions.append((file, span.get("byte_start"), span.get("byte_end"),
                                  span.get("line_start"), span.get("column_start"),
                                  span.get("line_end"), span.get("column_end")))
        if not positions:
            # Spanless warnings and macro diagnostics outside the tree belong to
            # the local target; indistinguishable spanless replays count once.
            file = source_file(record["target"]["src_path"], root, package)
            if file is None:
                raise ValueError("Local warning has no repository-local source location")
            positions = [(file, "spanless")]
        for identity in positions:
            key = (identity[0], lint, message["message"])
            occurrences[key].add(identity)
    if not finished:
        raise ValueError("Cargo did not report a successful build-finished record")
    return Counter({key: len(value) for key, value in occurrences.items()})


def load_baseline(path, *, update=False):
    lines = path.read_text(encoding="utf-8").splitlines()
    header = HEADER.splitlines()[0]
    supported_headers = {header}
    if update:
        # Explicit regeneration may read v1 rows, but never compare their counts.
        supported_headers.add(header.replace(" v2:", " v1:"))
    if not lines or lines[0] not in supported_headers:
        raise ValueError("Unsupported warning baseline header (expected baseline v2); "
                         "regenerate with python scripts/check_rust_warnings.py --update")
    counts = Counter()
    for number, line in enumerate(lines, 1):
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        row = json.loads(line)
        if not isinstance(row, dict) or set(row) != {"file", "lint", "message", "count"}:
            raise ValueError(f"Invalid baseline row {number}")
        key = (row["file"], row["lint"], row["message"])
        if (not all(isinstance(value, str) for value in key)
                or not key[0] or "\\" in key[0]
                or key[0].startswith("/") or ":" in key[0]
                or any(part in ("", ".", "..") for part in key[0].split("/"))
                or type(row["count"]) is not int or row["count"] < 1 or key in counts):
            raise ValueError(f"Invalid or duplicate baseline row {number}")
        counts[key] = row["count"]
    return counts


def write_baseline(path, counts):
    rows = [json.dumps(dict(file=key[0], lint=key[1], message=key[2], count=counts[key]),
                       ensure_ascii=False) for key in sorted(counts)]
    path.write_text(HEADER + "\n".join(rows) + ("\n" if rows else ""), encoding="utf-8", newline="\n")


def run_check(root):
    print("[warning-gate] " + " ".join(COMMAND), file=sys.stderr)
    result = subprocess.run(COMMAND, cwd=root, stdin=subprocess.DEVNULL,
                            stdout=subprocess.PIPE, encoding="utf-8", errors="strict")
    counts = collect_warnings(result.stdout.splitlines(), str(root))
    if result.returncode:
        raise ValueError(f"Cargo check failed (exit {result.returncode}); baseline unchanged")
    return counts


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--update", action="store_true", help="record only explicitly accepted warnings")
    args = parser.parse_args(argv)
    root = Path(__file__).resolve().parent.parent
    baseline = root / "scripts/warning-baseline.txt"
    try:
        # Validate the baseline before compiling, even on --update.
        accepted = load_baseline(baseline, update=args.update)
        current = run_check(root)
        if args.update:
            write_baseline(baseline, current)
            print(f"[warning-gate] Baseline updated: {sum(current.values())} warnings. "
                  "Commit the reason for accepted warnings.", file=sys.stderr)
            return 0
        added = current - accepted
        if added:
            print("[warning-gate] New/increased rustc warnings (count above baseline):", file=sys.stderr)
            for (file, lint, message), count in sorted(added.items()):
                print(f"  +{count} {file} [{lint or 'no lint'}] {message}", file=sys.stderr)
            print('Remove unused code, use #[cfg(test)] for test-only code, or retain with '
                  '#[expect(lint, reason = "...")].\n'
                  'Only for warnings explicitly accepted by the design lead (e.g. detached freeze):\n'
                  '  python scripts/check_rust_warnings.py --update\n'
                  'Review the baseline diff and explain retained warnings in the commit message.\n'
                  'Warning gate stopped.', file=sys.stderr)
            return 1
        removed = accepted - current
        if removed:
            print(f"[warning-gate] {sum(removed.values())} baseline warnings disappeared; "
                  "you may refresh with python scripts/check_rust_warnings.py --update.", file=sys.stderr)
        print(f"[warning-gate] OK ({sum(current.values())} rustc warnings).", file=sys.stderr)
        return 0
    except (OSError, ValueError, KeyError, TypeError) as error:
        print(f"[warning-gate] Check failed: {error}. Warning gate stopped.", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
