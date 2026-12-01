"""Build or verify immutable MangaJaNai TensorRT release assets offline."""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import shutil
import stat
import sys
from pathlib import Path

from model_manifest import ARCHIVE_SHA256, LICENSE_HISTORY, LICENSES, MODELS

# Change with EXPECTED_TRT_PACK_VERSION and the Rust engine table/model identity.
MODEL_ID = "mangajanai-v1-fp16-trtpack3-ampere-plus"
INDEX_NAME = "mangajanai-trt-index.json"
MAX_FILE_BYTES = 128 * 1024 * 1024
MAX_TOTAL_BYTES = 5 * 1024 * 1024 * 1024 // 4
ENGINE_HASHES = {
    "mangajanai_2x_1200p": "12081459710159645459",
    "mangajanai_2x_1300p": "17722784779143334295",
    "mangajanai_2x_1400p": "2039076134442209826",
    "mangajanai_2x_1500p": "5251614139836807780",
    "mangajanai_2x_1600p": "204357297410230717",
    "mangajanai_2x_1920p": "10698713236227907575",
    "mangajanai_2x_2048p": "6992028109551541319",
    "mangajanai_4x_1200p": "9507544713500499099",
    "mangajanai_4x_1300p": "5207814786765582714",
    "mangajanai_4x_1400p": "662530097902468469",
    "mangajanai_4x_1500p": "18006079883012750014",
    "mangajanai_4x_1600p": "16477526482808467948",
    "mangajanai_4x_1920p": "4360685101578500981",
    "mangajanai_4x_2048p": "3033444796282096945",
}


def engine_names(kind: str) -> tuple[str, str]:
    stem = f"TensorrtExecutionProvider_TRTKernel_graph_main_graph_{ENGINE_HASHES[kind]}_0_0_fp16_sm80+"
    return stem + ".engine", stem + ".profile"


def onnx_name(kind: str) -> str:
    _, scale, height = kind.split("_")
    matches = [name for name in MODELS if name.startswith(f"{scale}_MangaJaNai_{height}_")]
    if len(matches) != 1:
        raise ValueError(f"Ambiguous source model contract: {kind}")
    return matches[0]


def reject_links(path: Path) -> None:
    # Check ancestors too: a safe final name must not traverse a junction/symlink.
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


def unique_object(pairs: list[tuple[str, object]]) -> dict:
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"Duplicate JSON key: {key}")
        result[key] = value
    return result


def read_json(path: Path) -> dict:
    reject_links(path)
    if not path.is_file():
        raise ValueError(f"Expected JSON file: {path}")
    value = json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique_object)
    if not isinstance(value, dict):
        raise ValueError(f"Expected JSON object: {path.name}")
    return value


def require_fields(value: object, expected: dict, context: str) -> None:
    if not isinstance(value, dict):
        raise ValueError(f"Invalid {context} object")
    for key, wanted in expected.items():
        actual = value.get(key)
        if type(actual) is not type(wanted) or actual != wanted:
            raise ValueError(f"Invalid {context} {key}")


def require_file_set(root: Path, expected: set[str]) -> None:
    reject_links(root)
    if not root.is_dir():
        raise ValueError(f"Expected directory: {root}")
    entries = list(root.iterdir())
    for path in entries:
        reject_links(path)
        if not path.is_file():
            raise ValueError(f"Expected regular file: {path.name}")
    if {path.name for path in entries} != expected:
        raise ValueError("Directory file set mismatch (missing or extra files)")


def file_identity(value: object, name: str) -> tuple[int, str]:
    # Compare the fixed name before joining it to any filesystem path. This also
    # rejects separators, traversal, reserved names and case-only alternatives.
    if not isinstance(value, dict) or value.get("filename") != name:
        raise ValueError(f"Unexpected filename: expected {name}")
    size, sha256 = value.get("bytes"), value.get("sha256")
    if (type(size) is not int or not 0 < size <= MAX_FILE_BYTES
            or not isinstance(sha256, str) or not re.fullmatch(r"[0-9a-f]{64}", sha256)):
        raise ValueError(f"Invalid size/hash: {name}")
    return size, sha256


def validate_summary(root: Path) -> dict:
    expected_names = {name for kind in ENGINE_HASHES for name in engine_names(kind)}
    require_file_set(root, expected_names | {"build-summary.json"})
    summary = read_json(root / "build-summary.json")
    require_fields(summary, dict(fp16=True, hardware_compatible=True,
                                 builder_optimization_level=3), "summary")
    install_ok = summary.get("install_ok")
    if not isinstance(install_ok, str):
        raise ValueError("Invalid install_ok JSON text")
    require_fields(json.loads(install_ok, object_pairs_hook=unique_object), dict(
        version=3, trt_version="10.16.1.11", ort_gpu_version="1.24.2",
        cuda_cudart_version="12.9.79"), "install_ok")
    models = summary.get("models")
    if not isinstance(models, list) or len(models) != len(ENGINE_HASHES):
        raise ValueError("Summary requires exactly fourteen models")
    kinds = set()
    total = 0
    for model in models:
        if not isinstance(model, dict):
            raise ValueError("Invalid summary model")
        kind = model.get("kind")
        if not isinstance(kind, str) or kind not in ENGINE_HASHES or kind in kinds:
            raise ValueError("Missing, duplicate or unexpected model kind")
        kinds.add(kind)
        require_fields(model, dict(tile=512 if kind.startswith("mangajanai_2x_") else 256),
                       f"summary model {kind}")
        name = onnx_name(kind)
        if file_identity(model.get("onnx"), name) != MODELS[name]:
            raise ValueError(f"Source ONNX identity mismatch: {name}")
        for field, name in zip(("engine", "profile"), engine_names(kind)):
            identity = file_identity(model.get(field), name)
            verify_file(root / name, identity)
            total += identity[0]
    if kinds != set(ENGINE_HASHES):
        raise ValueError("Summary model kind set mismatch")
    if total > MAX_TOTAL_BYTES:
        raise ValueError("Pack exceeds size limit")
    return summary


def notice_text() -> str:
    sources = "\n".join(
        f"  {onnx_name(kind)}  {MODELS[onnx_name(kind)][1]}  ->  {engine_names(kind)[0]}"
        for kind in ENGINE_HASHES
    )
    return f'''MangaJaNai V1 TensorRT engines (for mImageViewer's TensorRT acceleration pack v3)
Source models: MangaJaNai V1 ONNX fp16 by the-database
  https://github.com/the-database/MangaJaNai (release 1.0.0,
  MangaJaNai_V1_ONNX_fp16.7z, sha256 {ARCHIVE_SHA256})
Modification: mImageViewer converted each ONNX file into a TensorRT engine
  (TensorRT 10.16.1.11, ONNX Runtime 1.24.2, FP16, hardware-compatible mode
  for compute capability 8.0 and later,
  input 1x3x512x512 for the 2x models and 1x3x256x256 for the 4x models). The network
  weights were not retrained or otherwise changed; numerical precision of the
  computation may differ from the original files. SHA-256 values of the 14 source
  ONNX files are listed below; those of the engines are in {INDEX_NAME}.
{sources}
License history of the source models (the author's repository):
  - At the 1.0.0 tag (commit 5e9db8e5a26ef9336d6bc6baeebbe3b3ac740963):
    Creative Commons Attribution-NonCommercial-ShareAlike 4.0 International
    (CC BY-NC-SA 4.0) - https://creativecommons.org/licenses/by-nc-sa/4.0/legalcode
    -> included as LICENSE-1.0.0
  - Since commit d373dcf7728a355bd5822d190a33162567bb4b41 (2024-06-12):
    Creative Commons Attribution-NonCommercial 4.0 International
    (CC BY-NC 4.0) - https://creativecommons.org/licenses/by-nc/4.0/legalcode
    -> included as LICENSE
Author's README (credits and acknowledgements):
  https://github.com/the-database/MangaJaNai/blob/d2f8f92dc75303c557ca2d7a507913eff512ff32/README.md
The engines were generated with NVIDIA TensorRT 10.16.1.11. Running them requires mImageViewer's TensorRT acceleration pack, which is distributed under NVIDIA's license terms.
Provided "as is", without warranties. See the included license texts for applicable terms.
mImageViewer itself is MIT-licensed; these licenses apply to the model files and engines only.
'''


def asset_kinds() -> dict[str, str]:
    result = {}
    for kind in ENGINE_HASHES:
        engine, profile = engine_names(kind)
        result[engine] = "model"
        result[profile] = "profile"
    result.update({"LICENSE": "license", "LICENSE-1.0.0": "license", "NOTICE": "notice"})
    return result


def validate_index(index: dict) -> None:
    if set(index) != {"schema", "model_id", "files"}:
        raise ValueError("Invalid index fields")
    require_fields(index, dict(schema=1, model_id=MODEL_ID), "index")
    expected = asset_kinds()
    files = index.get("files")
    if not isinstance(files, list) or len(files) != len(expected):
        raise ValueError("Invalid index file set")
    names = set()
    total = 0
    for entry in files:
        if not isinstance(entry, dict) or set(entry) != {"name", "kind", "bytes", "sha256", "license", "parts"}:
            raise ValueError("Invalid index entry")
        name = entry.get("name")
        if not isinstance(name, str) or name not in expected or name in names:
            raise ValueError("Invalid index filename or duplicate")
        names.add(name)
        require_fields(entry, dict(kind=expected[name], license=LICENSE_HISTORY, parts=[]), "index file")
        total += file_identity(dict(filename=name, bytes=entry.get("bytes"),
                                    sha256=entry.get("sha256")), name)[0]
    if total > MAX_TOTAL_BYTES:
        raise ValueError("Pack exceeds size limit")


def validate_assets(root: Path) -> dict:
    require_file_set(root, set(asset_kinds()) | {INDEX_NAME})
    index = read_json(root / INDEX_NAME)
    validate_index(index)
    for entry in index["files"]:
        name = entry["name"]
        verify_file(root / name, (entry["bytes"], entry["sha256"]))
        if name in LICENSES:
            verify_file(root / name, LICENSES[name])
    if (root / "NOTICE").read_bytes() != notice_text().encode("utf-8"):
        raise ValueError("NOTICE content mismatch")
    return index


def build(engines: Path, license_path: Path, tag_license_path: Path, output: Path) -> dict:
    summary = validate_summary(engines)
    sources = {name: engines / name for kind in ENGINE_HASHES for name in engine_names(kind)}
    sources.update({"LICENSE": license_path, "LICENSE-1.0.0": tag_license_path})
    for name in LICENSES:
        verify_file(sources[name], LICENSES[name])
    reject_links(output)
    if output.exists() and (not output.is_dir() or any(output.iterdir())):
        raise ValueError("Output must be a new or empty directory")
    identities = {
        file["filename"]: (file["bytes"], file["sha256"])
        for model in summary["models"] for file in (model["engine"], model["profile"])
    }
    identities.update(LICENSES)
    notice = notice_text().encode("utf-8")
    identities["NOTICE"] = (len(notice), hashlib.sha256(notice).hexdigest())
    index = dict(schema=1, model_id=MODEL_ID, files=[
        dict(name=name, kind=kind, bytes=identities[name][0], sha256=identities[name][1],
             license=LICENSE_HISTORY, parts=[])
        for name, kind in asset_kinds().items()
    ])
    # All input/contract checks finish before the first output is created.
    validate_index(index)
    output.mkdir(parents=True, exist_ok=True)
    for name, source in sources.items():
        shutil.copyfile(source, output / name)
    (output / "NOTICE").write_bytes(notice)
    (output / INDEX_NAME).write_text(json.dumps(index, indent=2) + "\n", encoding="utf-8", newline="\n")
    return index


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--engines", type=Path)
    parser.add_argument("--license", type=Path)
    parser.add_argument("--tag-license", type=Path)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--verify-assets", type=Path)
    args = parser.parse_args(argv)
    inputs = (args.engines, args.license, args.tag_license, args.output)
    if args.verify_assets:
        if any(inputs):
            parser.error("--verify-assets cannot be combined with build arguments")
    elif not all(inputs):
        parser.error("--engines, --license, --tag-license and --output are required")
    try:
        result = (validate_assets(args.verify_assets) if args.verify_assets else build(*inputs))
    except (OSError, ValueError) as error:
        print(f"Error: {error}", file=sys.stderr)
        return 1
    print(json.dumps(result, indent=2), flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
