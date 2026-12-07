"""AT0 evaluation for the auto tagging plan (docs/auto-tagging-946-plan.md section 6).

Runs one WD tagger v3 ONNX model over a folder of images with ONNX Runtime and
writes timings and scores to a JSON file. One model per process, so the GPU
memory sampled for this process belongs to that model only.

Preprocessing follows the public WD tagger inference code: composite on white,
pad to a white square, resize to the model size with bicubic, RGB -> BGR,
float32 0..255, NHWC.

The input images are read only. Results go to --out (outside the repository).
"""

from __future__ import annotations

import argparse
import csv
import json
import os
import subprocess
import sys
import time
from pathlib import Path

import numpy as np
import onnxruntime as ort
from PIL import Image

IMAGE_EXTS = {".jpg", ".jpeg", ".png", ".webp", ".bmp"}
KEEP_MIN = 0.10  # keep scores at or above this so thresholds can be tried later


HARUKA_CATS = {"general": 0, "artist": 1, "copyright": 3, "character": 4, "year": 5, "rating": 9}
HARUKA_RATINGS = {"rating_g": "general", "rating_s": "sensitive", "rating_q": "questionable", "rating_e": "explicit"}


def load_tags(model_dir: Path) -> tuple[list[tuple[str, int]], str]:
    """Return (name, category) per output index and the model format ("wd" or "haruka")."""
    meta = model_dir / "haruka-tagger_metadata.json"
    if meta.exists():
        d = json.loads(meta.read_text(encoding="utf-8"))
        names = [d["idx_to_tag"][str(i)] for i in range(int(d["total_tags"]))]
        tags = [(HARUKA_RATINGS.get(n, n), HARUKA_CATS[d["tag_to_category"].get(n, "general")]) for n in names]
        return tags, "haruka"
    with (model_dir / "selected_tags.csv").open(encoding="utf-8") as f:
        return [(r["name"], int(r["category"])) for r in csv.DictReader(f)], "wd"


def decode(path: Path) -> Image.Image:
    img = Image.open(path)
    img.load()
    return img


IMAGENET_MEAN = np.array([0.485, 0.456, 0.406], dtype=np.float32)
IMAGENET_STD = np.array([0.229, 0.224, 0.225], dtype=np.float32)


def preprocess_haruka(img: Image.Image, size: int) -> np.ndarray:
    """Like haruka_infer.py, but really composite on white, letterbox resize (bicubic), /255, ImageNet normalize, NCHW."""
    if img.mode != "RGB":
        img = img.convert("RGBA")
        bg = Image.new("RGBA", img.size, (255, 255, 255, 255))
        bg.alpha_composite(img)
        # Upstream haruka_infer.py converts the un-composited image here (bug); we use the white composite as specified.
        img = bg.convert("RGB")
    w, h = img.size
    if (w, h) != (size, size):
        scale = min(size / w, size / h)
        nw, nh = max(1, int(w * scale)), max(1, int(h * scale))
        img = img.resize((nw, nh), Image.BICUBIC)
        canvas = Image.new("RGB", (size, size), (255, 255, 255))
        canvas.paste(img, ((size - nw) // 2, (size - nh) // 2))
        img = canvas
    arr = (np.asarray(img, dtype=np.float32) / 255.0 - IMAGENET_MEAN) / IMAGENET_STD
    return np.ascontiguousarray(arr.transpose(2, 0, 1)[None, ...])


def preprocess(img: Image.Image, size: int) -> np.ndarray:
    img = img.convert("RGBA")
    canvas = Image.new("RGBA", img.size, (255, 255, 255, 255))
    canvas.alpha_composite(img)
    rgb = canvas.convert("RGB")
    w, h = rgb.size
    m = max(w, h)
    square = Image.new("RGB", (m, m), (255, 255, 255))
    square.paste(rgb, ((m - w) // 2, (m - h) // 2))
    if m != size:
        square = square.resize((size, size), Image.BICUBIC)
    arr = np.asarray(square, dtype=np.float32)[:, :, ::-1]
    return np.ascontiguousarray(arr[None, ...])


def main() -> int:
    ort.disable_telemetry_events()
    ap = argparse.ArgumentParser()
    ap.add_argument("--model-dir", required=True, type=Path)
    ap.add_argument("--inputs-dir", type=Path)
    ap.add_argument("--file-list", type=Path, help="UTF-8 text, one image path per line (instead of --inputs-dir)")
    ap.add_argument("--out", required=True, type=Path)
    ap.add_argument("--provider", choices=["dml", "cpu"], default="dml")
    ap.add_argument("--limit", type=int, default=0)
    ap.add_argument("--gpu-sampler", type=Path, default=None, help="scripts/vlm-eval/gpu-sample.ps1")
    args = ap.parse_args()

    if args.out.exists():
        print(f"refusing to overwrite {args.out}", file=sys.stderr)
        return 2
    args.out.parent.mkdir(parents=True, exist_ok=True)

    sampler = None
    stop_file = args.out.with_suffix(".stop")
    if args.gpu_sampler:
        sampler = subprocess.Popen(
            [
                "powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", str(args.gpu_sampler),
                "-ProcessId", str(os.getpid()), "-OutCsv", str(args.out.with_suffix(".gpu.csv")),
                "-IntervalMs", "250", "-StopFile", str(stop_file),
            ]
        )
        time.sleep(1.5)

    tags, fmt = load_tags(args.model_dir)
    providers = ["DmlExecutionProvider", "CPUExecutionProvider"] if args.provider == "dml" else ["CPUExecutionProvider"]
    t0 = time.perf_counter()
    onnx_path = args.model_dir / ("haruka-tagger.onnx" if fmt == "haruka" else "model.onnx")
    sess = ort.InferenceSession(str(onnx_path), providers=providers)
    load_s = time.perf_counter() - t0
    inp = sess.get_inputs()[0]
    out = sess.get_outputs()[0]
    size = int(inp.shape[2] if fmt == "haruka" else inp.shape[1])
    prep = preprocess_haruka if fmt == "haruka" else preprocess
    dummy_shape = (1, 3, size, size) if fmt == "haruka" else (1, size, size, 3)

    if args.file_list:
        images = [Path(l.strip()) for l in args.file_list.read_text(encoding="utf-8").splitlines() if l.strip()]
    else:
        images = sorted(p for p in args.inputs_dir.iterdir() if p.suffix.lower() in IMAGE_EXTS)
    if args.limit:
        images = images[: args.limit]

    # warm-up (first run includes graph setup)
    t0 = time.perf_counter()
    sess.run([out.name], {inp.name: np.zeros(dummy_shape, dtype=np.float32)})
    warmup_s = time.perf_counter() - t0

    rows = []
    for p in images:
        t0 = time.perf_counter()
        img = decode(p)
        t1 = time.perf_counter()
        x = prep(img, size)
        t2 = time.perf_counter()
        probs = sess.run([out.name], {inp.name: x})[0][0]
        if fmt == "haruka":
            probs = 1.0 / (1.0 + np.exp(-probs))
        t3 = time.perf_counter()
        ratings = {}
        general = []
        character = []
        copyright_ = []
        for (name, cat), s in zip(tags, probs.tolist()):
            if cat == 9:
                ratings[name] = round(s, 4)
            elif s >= KEEP_MIN and cat in (0, 3, 4):
                {0: general, 3: copyright_, 4: character}[cat].append([name, round(s, 4)])
        general.sort(key=lambda t: -t[1])
        character.sort(key=lambda t: -t[1])
        rows.append(
            {
                "file": p.name,
                "size": list(img.size),
                "decode_ms": round((t1 - t0) * 1000, 1),
                "preprocess_ms": round((t2 - t1) * 1000, 1),
                "infer_ms": round((t3 - t2) * 1000, 1),
                "ratings": ratings,
                "general": general,
                "character": character,
                "copyright": sorted(copyright_, key=lambda t: -t[1]),
            }
        )
        print(f"{p.name}: infer {rows[-1]['infer_ms']} ms", flush=True)

    result = {
        "model": args.model_dir.name,
        "revision": (args.model_dir / "REVISION.txt").read_text().strip(),
        "format": fmt,
        "provider": args.provider,
        "session_providers": sess.get_providers(),
        "ort_version": ort.__version__,
        "input": {"name": inp.name, "shape": inp.shape, "type": inp.type},
        "output": {"name": out.name, "shape": out.shape},
        "load_s": round(load_s, 2),
        "warmup_s": round(warmup_s, 2),
        "keep_min": KEEP_MIN,
        "images": rows,
    }
    args.out.write_text(json.dumps(result, ensure_ascii=False, indent=1), encoding="utf-8")

    if sampler:
        stop_file.write_text("stop")
        sampler.wait(timeout=30)
        stop_file.unlink(missing_ok=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
