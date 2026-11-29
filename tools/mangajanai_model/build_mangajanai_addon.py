"""Build immutable MangaJaNai release assets offline, without changing ONNX files."""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import shutil
import stat
from pathlib import Path

import py7zr

from model_manifest import ARCHIVE_BYTES, ARCHIVE_SHA256, LICENSE_HISTORY, LICENSES, MODELS, MODEL_ID

INDEX_NAME = "mangajanai-model-index.json"
NOTICE = """MangaJaNai V1 (black-and-white manga upscaling models)
Author: the-database - https://github.com/the-database/MangaJaNai
Source: release 1.0.0, MangaJaNai_V1_ONNX_fp16.7z
        (sha256 2c3809d712e3e96d107e2a59802186c284fac49d91a211435c8c896432ba27ab)
License history (the author's repository):
  - At the 1.0.0 tag (commit 5e9db8e5a26ef9336d6bc6baeebbe3b3ac740963):
    Creative Commons Attribution-NonCommercial-ShareAlike 4.0 International
    (CC BY-NC-SA 4.0) - https://creativecommons.org/licenses/by-nc-sa/4.0/legalcode
    -> included as LICENSE-1.0.0
  - Since commit d373dcf7728a355bd5822d190a33162567bb4b41 (2024-06-12):
    Creative Commons Attribution-NonCommercial 4.0 International
    (CC BY-NC 4.0) - https://creativecommons.org/licenses/by-nc/4.0/legalcode
    -> included as LICENSE
The ONNX files are extracted from the archive above without modification.
Their SHA-256 values are listed in mangajanai-model-index.json.
Author's README (credits and acknowledgements):
  https://github.com/the-database/MangaJaNai/blob/d2f8f92dc75303c557ca2d7a507913eff512ff32/README.md
Provided "as is", without warranties. See the included license texts for applicable terms.
mImageViewer itself is MIT-licensed; these licenses apply to the model files only.
"""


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
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            result.update(block)
    return result.hexdigest()


def verify_file(path: Path, expected: tuple[int, str]) -> None:
    reject_links(path)
    size, sha256 = expected
    if not path.is_file() or path.stat().st_size != size:
        raise ValueError(f"Size mismatch: {path.name}")
    if digest(path) != sha256:
        raise ValueError(f"SHA-256 mismatch: {path.name}")


def validate_members(members) -> None:
    names = set()
    for entry in members:
        name = entry.filename
        if (not re.fullmatch(r"[A-Za-z0-9_-]+\.onnx", name)
                or ".." in name or name in names or name not in MODELS
                or not entry.is_file or entry.is_symlink or entry.is_directory):
            raise ValueError(f"Unsafe, duplicate or unexpected archive member: {name}")
        if entry.uncompressed != MODELS[name][0]:
            raise ValueError(f"Archive member size mismatch: {name}")
        names.add(name)
    if names != set(MODELS):
        raise ValueError("Archive model set mismatch (missing or extra members)")


def file_entry(path: Path, kind: str) -> dict:
    return dict(name=path.name, kind=kind, bytes=path.stat().st_size,
                sha256=digest(path), license=LICENSE_HISTORY, parts=[])


def build(archive_path: Path, license_path: Path, tag_license_path: Path, output: Path) -> dict:
    verify_file(archive_path, (ARCHIVE_BYTES, ARCHIVE_SHA256))
    for name, source in [("LICENSE", license_path), ("LICENSE-1.0.0", tag_license_path)]:
        verify_file(source, LICENSES[name])
    reject_links(output)
    if output.exists() and (not output.is_dir() or any(output.iterdir())):
        raise ValueError("Output must be a new or empty directory")
    with py7zr.SevenZipFile(archive_path, "r") as archive:
        validate_members(archive.list())
        output.mkdir(parents=True, exist_ok=True)
        archive.extractall(path=output)
    for name, expected in MODELS.items():
        verify_file(output / name, expected)
    shutil.copyfile(license_path, output / "LICENSE")
    shutil.copyfile(tag_license_path, output / "LICENSE-1.0.0")
    (output / "NOTICE").write_text(NOTICE, encoding="utf-8", newline="\n")
    files = [file_entry(output / name, "model") for name in MODELS]
    files += [file_entry(output / name, "license") for name in LICENSES]
    files.append(file_entry(output / "NOTICE", "notice"))
    index = dict(schema=1, model_id=MODEL_ID, files=files)
    (output / INDEX_NAME).write_text(json.dumps(index, indent=2) + "\n", encoding="utf-8", newline="\n")
    validate_assets(output)
    return index


def validate_assets(root: Path) -> dict:
    """Local installation helper uses the same fixed contract before copying."""
    reject_links(root / INDEX_NAME)
    index = json.loads((root / INDEX_NAME).read_text(encoding="utf-8"))
    if index.get("schema") != 1 or index.get("model_id") != MODEL_ID:
        raise ValueError("Invalid index identity")
    expected = {name: "model" for name in MODELS}
    expected.update({name: "license" for name in LICENSES})
    expected["NOTICE"] = "notice"
    files = index["files"]
    if len(files) != len(expected) or {file["name"] for file in files} != set(expected):
        raise ValueError("Invalid index file set")
    for file in files:
        name = file["name"]
        if file["kind"] != expected[name] or file["license"] != LICENSE_HISTORY or file.get("parts") != []:
            raise ValueError(f"Invalid index file contract: {name}")
        if not 0 < file["bytes"] <= 64 * 1024 * 1024 or not re.fullmatch(r"[0-9a-f]{64}", file["sha256"]):
            raise ValueError(f"Invalid index size/hash: {name}")
        verify_file(root / name, (file["bytes"], file["sha256"]))
        if name in MODELS:
            verify_file(root / name, MODELS[name])
        elif name in LICENSES:
            verify_file(root / name, LICENSES[name])
    if sum(file["bytes"] for file in files) > 512 * 1024 * 1024:
        raise ValueError("Pack exceeds size limit")
    return index


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", type=Path)
    parser.add_argument("--license", type=Path)
    parser.add_argument("--tag-license", type=Path)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--verify-assets", type=Path)
    args = parser.parse_args()
    if args.verify_assets:
        result = validate_assets(args.verify_assets)
    else:
        if not all([args.archive, args.license, args.tag_license, args.output]):
            parser.error("--archive, --license, --tag-license and --output are required")
        result = build(args.archive, args.license, args.tag_license, args.output)
    print(json.dumps(result, indent=2), flush=True)
