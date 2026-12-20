"""Build unmodified, pinned Light V6 release assets offline; never loads model code."""
from __future__ import annotations
import argparse
import hashlib
import json
import re
import shutil
import stat
from pathlib import Path

MODEL_ID = "light-v6-colorize-v1"
LICENSE = "CC-BY-NC-SA-4.0"
INDEX_NAME = "light-v6-colorize-model-index.json"
MODELS = {"v6_generator.onnx": (191335312, "48284fcf0b7a606270702630f559af88eecf95bc6cdec1ff8bce8663d12b4bb6")}
UPSTREAM_LICENSE = (495, "45f331201d36cfa73d868e1bc38a4839955d5c330047b7433dc7ab3c7bc35d8f")
MAX_FILE_BYTES = 512 * 1024**2
MAX_TOTAL_BYTES = 600 * 1024**2
REVISION = "2fb022c4ce55632b7671a1df306f63984928e36a"
SOURCE_URL = "https://huggingface.co/sharky172/manga-light-colorizer"
UPSTREAM_STATEMENT = """Manga Light Colorizer  \u2014 ONNX Inference

This project uses dual licensing:

1. Model Weights (v6_generator.onnx)
   Licensed under Creative Commons Attribution-NonCommercial-ShareAlike 4.0 International (CC BY-NC-SA 4.0).
   https://creativecommons.org/licenses/by-nc-sa/4.0/

2. Inference Code (inference_v6_no_wd14.py, requirements.txt, and all other files except .onnx models)
   Licensed under GNU General Public License v3 (GPL-3.0).
   https://www.gnu.org/licenses/gpl-3.0.html"""

def reject_links(path: Path) -> None:
    for candidate in (path.absolute(), *path.absolute().parents):
        try:
            metadata = candidate.lstat()
        except FileNotFoundError:
            continue
        if stat.S_ISLNK(metadata.st_mode) or getattr(metadata, "st_file_attributes", 0) & 0x400:
            raise ValueError(f"Reparse point in path: {candidate}")


def digest(path: Path) -> str:
    result = hashlib.sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(8 * 1024 * 1024), b""):
            result.update(block)
    return result.hexdigest()


def verify_file(path: Path, expected: tuple[int, str]) -> None:
    reject_links(path)
    size, sha = expected
    if not path.is_file() or path.stat().st_size != size:
        raise ValueError(f"Size mismatch: {path.name}")
    if digest(path) != sha:
        raise ValueError(f"SHA-256 mismatch: {path.name}")


def notice_bytes() -> bytes:
    text = f"""Manga Light Colorizer V6 model pack for mImageViewer
Author/account: sharky172
Source: {SOURCE_URL}
Revision: {REVISION}
File: v6_generator.onnx
SHA-256: {MODELS['v6_generator.onnx'][1]}
Modifications: none (no modification).

Upstream license statement (copied verbatim):
{UPSTREAM_STATEMENT}
The GPL-3.0 inference code is not included in mImageViewer or this pack.
Preprocessing and postprocessing in mImageViewer are independently implemented.

Provided AS IS, without warranties or conditions of any kind.
Colors are AI estimates and are not the work's true colors.
"""
    return text.encode("utf-8")


def verify_legalcode(path: Path, expected_sha256: str | None = None) -> bytes:
    reject_links(path)
    data = path.read_bytes()
    if expected_sha256 is not None and hashlib.sha256(data).hexdigest() != expected_sha256:
        raise ValueError("Legalcode SHA-256 mismatch")
    # Reject an HTML response, the short upstream statement and other CC licenses.
    text = data.decode("utf-8")
    required = ["Attribution-NonCommercial-ShareAlike 4.0 International",
                "Section 1", "Section 8", "NonCommercial", "ShareAlike"]
    if len(data) < 15000 or len(data) > 100000 or "<html" in text.lower() or not all(x in text for x in required):
        raise ValueError("Expected complete CC BY-NC-SA 4.0 English legalcode text")
    return data


def file_entry(path: Path, kind: str) -> dict:
    return dict(name=path.name, kind=kind, bytes=path.stat().st_size, sha256=digest(path), license=LICENSE, parts=[])


def build(source: Path, output: Path, legalcode: Path, legalcode_sha256: str) -> dict:
    reject_links(source)
    reject_links(output)
    for name, expected in MODELS.items():
        verify_file(source / name, expected)
    verify_file(source / "LICENSE", UPSTREAM_LICENSE)
    if (source / "LICENSE").read_text(encoding="utf-8").replace("\r\n", "\n") != UPSTREAM_STATEMENT:
        raise ValueError("Upstream statement mismatch")
    license_body = verify_legalcode(legalcode, legalcode_sha256)
    if output.exists() and (not output.is_dir() or any(output.iterdir())):
        raise ValueError("Output must be a new or empty directory")
    output.mkdir(parents=True, exist_ok=True)
    for name, expected in MODELS.items():
        shutil.copyfile(source / name, output / name)
        verify_file(output / name, expected)
    (output / "LICENSE").write_bytes(license_body)
    (output / "NOTICE").write_bytes(notice_bytes())
    files = [file_entry(output / name, "model") for name in MODELS]
    files += [file_entry(output / "LICENSE", "license"), file_entry(output / "NOTICE", "notice")]
    index = dict(schema=1, model_id=MODEL_ID, files=files)
    (output / INDEX_NAME).write_text(json.dumps(index, indent=2) + "\n", encoding="utf-8", newline="\n")
    return validate_assets(output)


def validate_assets(root: Path) -> dict:
    """Validate the public index contract and pinned resulting bytes before local install."""
    reject_links(root / INDEX_NAME)
    index = json.loads((root / INDEX_NAME).read_text(encoding="utf-8"))
    if (set(index) != {"schema", "model_id", "files"} or type(index["schema"]) is not int
            or index["schema"] != 1 or index["model_id"] != MODEL_ID):
        raise ValueError("Invalid index identity")
    expected = {name: "model" for name in MODELS}
    expected.update(LICENSE="license", NOTICE="notice")
    files = index["files"]
    if not isinstance(files, list) or len(files) != len(expected):
        raise ValueError("Invalid index file count")
    names = set()
    total = 0
    for file in files:
        if set(file) != {"name", "kind", "bytes", "sha256", "license", "parts"}:
            raise ValueError("Invalid index fields")
        name = file["name"]
        if not isinstance(name, str) or name not in expected or name.lower() in names:
            raise ValueError("Invalid index filename or duplicate")
        names.add(name.lower())
        if file["kind"] != expected[name] or file["license"] != LICENSE or file["parts"] != []:
            raise ValueError(f"Invalid index contract: {name}")
        if (type(file["bytes"]) is not int or not 0 < file["bytes"] <= MAX_FILE_BYTES
                or not isinstance(file["sha256"], str) or not re.fullmatch(r"[0-9a-f]{64}", file["sha256"])):
            raise ValueError(f"Invalid index size/hash: {name}")
        total += file["bytes"]
    if total > MAX_TOTAL_BYTES:
        raise ValueError("Pack exceeds size limit")
    for file in files:
        name = file["name"]
        verify_file(root / name, (file["bytes"], file["sha256"]))
        if name in MODELS:
            verify_file(root / name, MODELS[name])
        elif name == "LICENSE":
            verify_legalcode(root / name)
        elif (root / name).read_bytes() != notice_bytes():
            raise ValueError("NOTICE mismatch")
    return index


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--legalcode", type=Path)
    parser.add_argument("--legalcode-sha256")
    parser.add_argument("--verify-assets", type=Path)
    args = parser.parse_args()
    if args.verify_assets:
        result = validate_assets(args.verify_assets)
    else:
        if not all((args.source, args.output, args.legalcode, args.legalcode_sha256)):
            parser.error("--source, --output, --legalcode and --legalcode-sha256 are required")
        if not re.fullmatch(r"[0-9a-f]{64}", args.legalcode_sha256):
            parser.error("--legalcode-sha256 must be a lowercase SHA-256 digest")
        result = build(args.source, args.output, args.legalcode, args.legalcode_sha256)
    print(json.dumps(result, indent=2), flush=True)


if __name__ == "__main__":
    main()
