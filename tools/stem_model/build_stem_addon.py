"""Build the pinned stem model release assets offline, without loading the ONNX."""
from __future__ import annotations

import argparse
import hashlib
import json
import shutil
import stat
from pathlib import Path

ROOT = Path(__file__).parent
MODELS = {
    "vocal": ("mel_band_roformer_vocals_fp16.onnx", 459887393,
              "c765251826d2e0d9ffd5d68c1940b4c126c4142d678593b03ba74b752da6bf56"),
    "four": ("stem_fission_v1_small_fp16.onnx", 909972511,
             "4f1baa6320dd1b0504ed82e0490ec24818b3b52c3d7d16756a71fc792d82265a"),
}
DOCUMENTS = {
    "vocal": {"LICENSE": "license", "NOTICE": "notice"},
    "four": {"LICENSE": "license", "LICENSE_PupuM2D": "license", "NOTICE": "notice"},
}

INDEX_LIMIT = 256 * 1024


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


def verify_file(path: Path, size: int, sha256: str) -> None:
    reject_links(path)
    if not path.is_file() or path.stat().st_size != size:
        raise ValueError(f"Size mismatch: {path.name}")
    if digest(path) != sha256:
        raise ValueError(f"SHA-256 mismatch: {path.name}")


def index_name(kind: str) -> str:
    return f"stem-{kind}-model-index.json"


def model_id(kind: str) -> str:
    return f"stem-{kind}-v1"


def document_bytes(kind: str, name: str) -> bytes:
    path = ROOT / kind / name
    reject_links(path)
    return path.read_bytes()


def file_entry(name: str, kind: str, size: int, sha256: str) -> dict:
    return dict(name=name, kind=kind, bytes=size, sha256=sha256, license="MIT", parts=[])


def expected_index(kind: str) -> dict:
    name, size, sha256 = MODELS[kind]
    files = [file_entry(name, "model", size, sha256)]
    for name, file_kind in DOCUMENTS[kind].items():
        body = document_bytes(kind, name)
        files.append(file_entry(name, file_kind, len(body), hashlib.sha256(body).hexdigest()))
    return dict(schema=1, model_id=model_id(kind), files=files)


def build(kind: str, model: Path, output: Path) -> dict:
    reject_links(output)
    name, size, sha256 = MODELS[kind]
    verify_file(model, size, sha256)
    index = expected_index(kind)
    if output.exists() and (not output.is_dir() or any(output.iterdir())):
        raise ValueError("Output must be a new or empty directory")
    output.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(model, output / name)
    for name in DOCUMENTS[kind]:
        (output / name).write_bytes(document_bytes(kind, name))
    (output / index_name(kind)).write_text(
        json.dumps(index, indent=2) + "\n", encoding="utf-8", newline="\n"
    )
    return validate_assets(output)


def unique_keys(pairs: list) -> dict:
    result = dict(pairs)
    if len(result) != len(pairs):
        raise ValueError("Repeated key in the stem model index")
    return result


def validate_assets(root: Path) -> dict:
    reject_links(root)
    indexes = [root / index_name(kind) for kind in MODELS if (root / index_name(kind)).exists()]
    if len(indexes) != 1:
        raise ValueError("Expected one stem model index")
    path = indexes[0]
    reject_links(path)
    # The app refuses both of these before it looks at the contents.
    if path.stat().st_size > INDEX_LIMIT:
        raise ValueError("Stem model index is too large")
    index = json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique_keys)
    if not isinstance(index, dict):
        raise ValueError("Invalid stem model index")
    kind = next((kind for kind in MODELS if index.get("model_id") == model_id(kind)), None)
    if kind is None or path.name != index_name(kind):
        raise ValueError("Invalid stem model identity")
    expected = expected_index(kind)
    if (set(index) != set(expected) or type(index.get("schema")) is not int
            or index["schema"] != 1 or not isinstance(index.get("files"), list)):
        raise ValueError("Invalid stem model index")
    files = index["files"]
    if len(files) != len(expected["files"]):
        raise ValueError("Invalid index file count")
    by_name = {file["name"]: file for file in expected["files"]}
    for file in files:
        if (not isinstance(file, dict) or type(file.get("bytes")) is not int
                or not isinstance(file.get("name"), str)):
            raise ValueError("Invalid index file")
        if file != by_name.pop(file.get("name"), None):
            raise ValueError("Invalid index file contract")
        verify_file(root / file["name"], file["bytes"], file["sha256"])
    wanted = {path.name, *(file["name"] for file in files)}
    if {entry.name for entry in root.iterdir()} != wanted:
        raise ValueError("Unexpected release asset")
    return index


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--kind", choices=MODELS)
    parser.add_argument("--model", type=Path)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--verify-assets", type=Path)
    args = parser.parse_args()
    if args.verify_assets:
        if any((args.kind, args.model, args.output)):
            parser.error("--verify-assets is exclusive")
        result = validate_assets(args.verify_assets)
    else:
        if not all((args.kind, args.model, args.output)):
            parser.error("--kind, --model and --output are required")
        result = build(args.kind, args.model, args.output)
    print(json.dumps(result, indent=2), flush=True)


if __name__ == "__main__":
    main()
