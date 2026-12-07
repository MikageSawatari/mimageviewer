"""Build pinned Sana Colorize release assets offline (no ONNX/GPU dependency)."""
from __future__ import annotations
import argparse
import hashlib
import json
import re
import shutil
import stat
from pathlib import Path

from model_manifest import MODEL_ID, LICENSE, MODELS, PATCHES, PATCHED_MODELS, LICENSE_FILE

HERE = Path(__file__).absolute().parent
INDEX_NAME = "sana-colorize-model-index.json"
MAX_FILE_BYTES = 2 * 1024**3 - 1
MAX_TOTAL_BYTES = 3 * 1024**3
# Exact protobuf AttributeProto surrounding the integer value (not a text replacement).
ATTRIBUTE_BEFORE = b"\n\tallowzero\x18"
ATTRIBUTE_AFTER = b"\xa0\x01\x02"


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


def patch_graph(path: Path, patch: dict) -> None:
    """Only modify verified attribute-value offsets, preserving the rest byte for byte."""
    offsets = patch["offsets"]
    if not offsets or len(set(offsets)) != len(offsets):
        raise ValueError("Invalid patch offsets")
    with path.open("r+b") as stream:
        for offset in offsets:
            if type(offset) is not int or offset < len(ATTRIBUTE_BEFORE):
                raise ValueError("Invalid patch offset")
            stream.seek(offset - len(ATTRIBUTE_BEFORE))
            if stream.read(len(ATTRIBUTE_BEFORE) + 1 + len(ATTRIBUTE_AFTER)) != ATTRIBUTE_BEFORE + b"\x01" + ATTRIBUTE_AFTER:
                raise ValueError(f"Unexpected allowzero attribute: {path.name}:{offset}")
            stream.seek(offset)
            stream.write(b"\x00")


def canonical_text(name: str) -> bytes:
    reject_links(HERE / name)
    return (HERE / name).read_bytes().replace(b"\r\n", b"\n")


def file_entry(path: Path, kind: str) -> dict:
    return dict(name=path.name, kind=kind, bytes=path.stat().st_size, sha256=digest(path), license=LICENSE, parts=[])


def build(source: Path, output: Path) -> dict:
    reject_links(source)
    reject_links(output)
    for name, expected in MODELS.items():
        verify_file(source / name, expected)
    license_body = canonical_text("LICENSE")
    if (len(license_body), hashlib.sha256(license_body).hexdigest()) != LICENSE_FILE:
        raise ValueError("Bundled Apache-2.0 license mismatch")
    if output.exists() and (not output.is_dir() or any(output.iterdir())):
        raise ValueError("Output must be a new or empty directory")
    output.mkdir(parents=True, exist_ok=True)
    for name in MODELS:
        target = output / name
        shutil.copyfile(source / name, target)
        if name in PATCHES:
            patch_graph(target, PATCHES[name])
        verify_file(target, PATCHED_MODELS[name])
    (output / "LICENSE").write_bytes(license_body)
    (output / "NOTICE").write_bytes(canonical_text("NOTICE"))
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
        if name in PATCHED_MODELS:
            verify_file(root / name, PATCHED_MODELS[name])
        elif name == "LICENSE":
            verify_file(root / name, LICENSE_FILE)
        elif (root / name).read_bytes() != canonical_text("NOTICE"):
            raise ValueError("NOTICE mismatch")
    return index


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--verify-assets", type=Path)
    args = parser.parse_args()
    if args.verify_assets:
        result = validate_assets(args.verify_assets)
    else:
        if not args.source or not args.output:
            parser.error("--source and --output are required")
        result = build(args.source, args.output)
    print(json.dumps(result, indent=2), flush=True)


if __name__ == "__main__":
    main()
