"""Validate/copy legacy HQ originals into a marked disposable test tree; never launch mIV."""
from __future__ import annotations
import argparse
import os
import re
import shutil
from pathlib import Path

import build_hq_addon as builder

MARKER = ".hq-test-model-root"
MARKER_VALUE = "miv-hq-test-models-v1"


def legacy_models() -> dict:
    source = (builder.REPO / "src/ai/model_catalog.rs").read_text(encoding="utf-8")
    names = set(re.findall(r'ModelLocation::HqPack\("([^"]+)"\)', source))
    return {name: row for name, row in builder.catalog(source).items() if name in names}


def reject_profile_path(path: Path) -> None:
    if os.environ.get("APPDATA"):
        profile = Path(os.path.abspath(Path(os.environ["APPDATA"]) / "mimageviewer"))
        if Path(os.path.abspath(path)).is_relative_to(profile):
            raise ValueError("Real mImageViewer profiles are not test asset sources or destinations")


def check(source: Path) -> None:
    reject_profile_path(source)
    for name, (size, sha256, _) in legacy_models().items():
        builder.verify(source / name, size, sha256)


def prepare(source: Path, destination: Path, disposable_root: Path) -> None:
    for path in [source, destination, disposable_root, disposable_root / MARKER]:
        reject_profile_path(path)
        builder.reject_links(path)
    root = disposable_root.resolve()
    dest = destination.resolve()
    if not dest.is_relative_to(root) or dest == root:
        raise ValueError("HQ models destination must be below the disposable root")
    if (root / MARKER).read_text(encoding="ascii").strip() != MARKER_VALUE:
        raise ValueError("Unmarked disposable HQ model root")
    if dest == source.resolve() or source.resolve() in dest.parents:
        raise ValueError("Refusing to overwrite the development originals")
    check(source)  # Check the complete set before creating/copying any output.
    destination.mkdir(parents=True, exist_ok=True)
    for name in legacy_models():
        builder.reject_links(destination / name)
        shutil.copyfile(source / name, destination / name)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path, default=builder.REPO / "vendor/models")
    parser.add_argument("--check-only", action="store_true")
    parser.add_argument("--destination", type=Path)
    parser.add_argument("--disposable-root", type=Path)
    args = parser.parse_args()
    try:
        if args.check_only:
            check(args.source)
        else:
            if not args.destination or not args.disposable_root:
                parser.error("--destination and --disposable-root are required")
            prepare(args.source, args.destination, args.disposable_root)
    except (OSError, ValueError) as error:
        parser.exit(1, f"HQ test models unavailable: {error}\nProvide the four pinned originals in vendor/models or a kit copy; no application was started.\n")
    print("HQ test models verified")


if __name__ == "__main__":
    main()
