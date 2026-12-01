"""Assemble the tagger-model-v1 release assets for mImageViewer.

Usage:
  python scripts/tagger-model/prepare_model_release.py <model_dir> <apache_license> <out_dir>

<model_dir> holds the unmodified upstream files (haruka-tagger.onnx and
haruka-tagger_metadata.json at the pinned revision). <apache_license> is the
Apache License 2.0 full text. <out_dir> must be empty or absent. The script
copies the two model files, LICENSE and NOTICE (scripts/tagger-model/model-NOTICE.txt),
checks the model and vocabulary against the values pinned in src/tagger_addon.rs,
and writes tagger-model-index.json.
"""
import hashlib
import json
import os
import shutil
import sys

PINNED = {
    "haruka-tagger.onnx": (822_251_226, "b28b2297e3b17609ee4f1bb211f4f84906cfa9b35fad7f51a99bd492c774d2f5"),
    "haruka-tagger_metadata.json": (12_733_242, "2cf9d93efb84c6c2fe253e444ae6b6b47caf5c4e426eb38aa1b7ac24d5f1b3fe"),
}
MODEL_ID = "haruka-tagger-b28b2297e3b1"


def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(1 << 24), b""):
            digest.update(block)
    return digest.hexdigest()


def main():
    model_dir, license_path, out_dir = sys.argv[1:4]
    if os.path.exists(out_dir) and os.listdir(out_dir):
        sys.exit(f"{out_dir} is not empty")
    os.makedirs(out_dir, exist_ok=True)
    notice = os.path.join(os.path.dirname(os.path.abspath(__file__)), "model-NOTICE.txt")
    sources = [
        ("haruka-tagger.onnx", "model", os.path.join(model_dir, "haruka-tagger.onnx")),
        ("haruka-tagger_metadata.json", "vocabulary", os.path.join(model_dir, "haruka-tagger_metadata.json")),
        ("LICENSE", "license", license_path),
        ("NOTICE", "notice", notice),
    ]
    files = []
    for name, kind, source in sources:
        target = os.path.join(out_dir, name)
        shutil.copyfile(source, target)
        size, digest = os.path.getsize(target), sha256(target)
        if name in PINNED and PINNED[name] != (size, digest):
            sys.exit(f"{name} does not match the pinned release: {size} {digest}")
        files.append({"name": name, "kind": kind, "bytes": size, "sha256": digest,
                      "license": "Apache-2.0", "parts": []})
    index = {"schema": 1, "model_id": MODEL_ID, "files": files}
    with open(os.path.join(out_dir, "tagger-model-index.json"), "w", encoding="utf-8", newline="\n") as handle:
        handle.write(json.dumps(index, indent=2) + "\n")
    for entry in files:
        print(entry["name"], entry["bytes"], entry["sha256"])


if __name__ == "__main__":
    main()
