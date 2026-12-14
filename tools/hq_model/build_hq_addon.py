"""Prepare exact-byte HQ model assets offline. Never download or convert models."""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import shutil
import stat
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
INDEX = "hq-model-index.json"
REALESRGAN_LICENSE = Path(__file__).with_name("realesrgan-LICENSE.txt")
REALESRGAN_LICENSE_BYTES = 1519
REALESRGAN_LICENSE_SHA256 = "4a699ec4863d96a91fc265948a0c90033f7e8735d515524dcf3444736406e0c2"
MODEL_ID = re.search(r'pub const MODEL_ID: &str = "([^"]+)"',
                     (REPO / "src/hq_model_addon.rs").read_text(encoding="utf-8")).group(1)


def catalog(source: str | None = None) -> dict:
    """Read extensible catalog rows, including future HqPackExtra rows. No second model table."""
    if source is None:
        source = (REPO / "src/ai/model_catalog.rs").read_text(encoding="utf-8")
    rows = {}
    for row in source.split("    BuiltinModelDescriptor {")[1:]:
        location = re.search(r'location:\s*ModelLocation::HqPack(?:Extra)?\("([^"]+)"\)', row)
        if not location:
            continue
        name = location.group(1)
        identity = re.search(r'download:\s*Some\(DownloadIdentity\s*\{\s*bytes:\s*([\d_]+),\s*sha256:\s*"([0-9a-f]{64})"', row)
        license_id = re.search(r'license:\s*"([^"]+)"', row)
        if not identity or not license_id or name in rows:
            raise ValueError("Missing/duplicate HQ catalog identity")
        if not re.fullmatch(r"[A-Za-z0-9_-]+\.onnx", name):
            raise ValueError("Unsafe catalog filename")
        rows[name] = (int(identity.group(1).replace("_", "")), identity.group(2), license_id.group(1))
    if not rows:
        raise ValueError("Empty HQ catalog")
    return rows


def reject_links(path: Path) -> None:
    for candidate in (path.absolute(), *path.absolute().parents):
        try:
            metadata = candidate.lstat()
        except FileNotFoundError:
            continue
        if stat.S_ISLNK(metadata.st_mode) or getattr(metadata, "st_file_attributes", 0) & 0x400:
            raise ValueError(f"Reparse point: {candidate}")


def digest(path: Path) -> str:
    result = hashlib.sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            result.update(block)
    return result.hexdigest()


def verify(path: Path, size: int, sha256: str) -> None:
    reject_links(path)
    if not path.is_file() or path.stat().st_size != size or digest(path) != sha256:
        raise ValueError(f"Size/SHA-256 mismatch: {path.name}")


def license_text(original: Path = REALESRGAN_LICENSE) -> str:
    verify(original, REALESRGAN_LICENSE_BYTES, REALESRGAN_LICENSE_SHA256)
    text = original.read_text(encoding="utf-8-sig")
    for required in ["Copyright", "Redistribution and use", "binary form", "Neither", "AS IS"]:
        if required not in text:
            raise ValueError("Supply the complete original Real-ESRGAN BSD-3-Clause LICENSE")
    return ("Real-ESRGAN (x4plus and Anime 6B) - BSD-3-Clause\n"
            "Source: https://github.com/xinntao/Real-ESRGAN\n\n" + text.rstrip() + "\n\n"
            "4x-NMKD-Siax-200k - WTFPL (Nmkd)\n"
            "License: http://www.wtfpl.net/txt/copying/\n\n"
            "1xDeJPG_realplksr_otf - CC BY 4.0 (Phhofm)\n"
            "2xNomosUni_esrgan_multijpg - CC BY 4.0 (Philip Hofmann / Phhofm)\n"
            "License: https://creativecommons.org/licenses/by/4.0/\n"
            "Legal code: https://creativecommons.org/licenses/by/4.0/legalcode\n")


def build(models: Path, original_license: Path, output: Path) -> dict:
    rows = catalog()
    for name, (size, sha256, _) in rows.items():
        verify(models / name, size, sha256)
    licenses = license_text(original_license)
    reject_links(output)
    if output.exists() and (not output.is_dir() or any(output.iterdir())):
        raise ValueError("Output must be new or empty")
    # Prevent copying onto the read-only source originals, including nested destinations.
    if output.resolve() == models.resolve() or models.resolve() in output.resolve().parents:
        raise ValueError("Output must be outside the source models directory")
    output.mkdir(parents=True, exist_ok=True)
    for name in rows:
        shutil.copyfile(models / name, output / name)
    (output / "LICENSE").write_text(licenses, encoding="utf-8", newline="\n")
    (output / "NOTICE").write_bytes((Path(__file__).parent / "NOTICE").read_bytes())
    files = []
    for name in [*rows, "LICENSE", "NOTICE"]:
        path = output / name
        files.append(dict(name=name, kind="model" if name in rows else name.lower(),
                          bytes=path.stat().st_size, sha256=digest(path),
                          license=rows[name][2] if name in rows else "BSD-3-Clause AND WTFPL AND CC-BY-4.0",
                          parts=[]))
    index = dict(schema=1, model_id=MODEL_ID, files=files)
    (output / INDEX).write_text(json.dumps(index, indent=2) + "\n", encoding="utf-8", newline="\n")
    return validate_assets(output)


def validate_assets(root: Path) -> dict:
    rows = catalog()
    reject_links(root / INDEX)
    index = json.loads((root / INDEX).read_text(encoding="utf-8"))
    if index.get("schema") != 1 or index.get("model_id") != MODEL_ID:
        raise ValueError("Index identity mismatch")
    expected = {name: "model" for name in rows} | {"LICENSE": "license", "NOTICE": "notice"}
    files = index["files"]
    if len(files) != len(expected) or {file["name"] for file in files} != set(expected):
        raise ValueError("Index file set mismatch")
    for file in files:
        name = file["name"]
        if file["kind"] != expected[name] or file.get("parts") != []:
            raise ValueError(f"Index file kind/parts mismatch: {name}")
        verify(root / name, file["bytes"], file["sha256"])
        if name in rows:
            size, sha256, license_id = rows[name]
            if (file["bytes"], file["sha256"], file["license"]) != (size, sha256, license_id):
                raise ValueError(f"Catalog mismatch: {name}")
        elif not 0 < file["bytes"] <= 256 * 1024:
            raise ValueError("Invalid notice/license size")
    return index


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--models", type=Path, default=REPO / "vendor/models")
    parser.add_argument("--realesrgan-license", type=Path, default=REALESRGAN_LICENSE)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--verify-assets", type=Path)
    args = parser.parse_args()
    if args.verify_assets:
        result = validate_assets(args.verify_assets)
    else:
        if not args.output:
            parser.error("--output is required")
        result = build(args.models, args.realesrgan_license, args.output)
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
