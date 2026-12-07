"""Compare MangaJaNai V1 with mIV's Real-CUGAN 4x on the user's own manga pages.

Evaluation helper for docs/mangajanai-925-plan.md section 9 (not used by the app).
It mirrors mIV's AI upscale tiling (src/ai/upscale.rs): RGB input scaled to 0..1,
fixed square tiles (192 px for DirectML), 32 px overlap, zero padding at the
image edge, and a linear ramp blend over the overlap. Grayscale pages are fed
as RGB, the same as mIV's `to_rgb8`. Alpha is dropped.

The MangaJaNai height variant is picked with the design's rule (section 6.3):
the nearest of 1200/1300/1400/1500/1600/1920/2048 to the page height, ties go
to the lower one.

Outputs per page (PNG, in --output):
  <page>__realcugan_4x.png
  <page>__mangajanai_2x_<H>p.png
  <page>__mangajanai_4x_<H>p.png
and timings.csv with the seconds per model and page, plus manifest.json for
make_compare_html.py.

--source-height N first shrinks each page to height N (Lanczos) and saves it as
<page>__source_<N>p.png. Use it when the sample pages are larger than the
1200-2048 px sources that MangaJaNai targets (the original page then serves as
the reference).

The script only reads the input pages and the model files. It writes nothing
outside --output.
"""

from __future__ import annotations

import argparse
import csv
import json
import os
import sys
import time
from pathlib import Path

import numpy as np
from PIL import Image

HEIGHTS = (1200, 1300, 1400, 1500, 1600, 1920, 2048)
IMAGE_EXTS = {".png", ".jpg", ".jpeg", ".webp", ".bmp", ".tif", ".tiff", ".gif"}
DEFAULT_TILE = 192
OVERLAP = 32


def pick_height(page_height: int) -> int:
    """Nearest variant height; ties go to the lower height (design 6.3)."""
    best = HEIGHTS[0]
    for h in HEIGHTS:
        if abs(h - page_height) < abs(best - page_height):
            best = h
    return best


def mangajanai_file(model_dir: Path, scale: int, height: int) -> Path:
    prefix = f"{scale}x_MangaJaNai_{height}p_V1_ESRGAN_"
    hits = sorted(p for p in model_dir.glob(prefix + "*_fp16.onnx"))
    if len(hits) != 1:
        raise SystemExit(f"Expected one model matching {prefix}*_fp16.onnx in {model_dir}, found {len(hits)}")
    return hits[0]


def compute_tiles(size: int, tile: int, overlap: int) -> list[tuple[int, int]]:
    """Same placement as compute_tiles in src/ai/upscale.rs, for one axis."""
    spans = []
    step = max(tile - overlap, 1)
    pos = 0
    while True:
        length = min(tile, size - pos)
        if length <= 0:
            break
        spans.append((pos, length))
        if pos + length >= size:
            break
        pos += step
        if pos + tile > size:
            pos = max(size - tile, 0)
    return spans


class Model:
    def __init__(self, path: Path, providers: list[str], tile: int):
        import onnxruntime as ort
        ort.disable_telemetry_events()

        options = ort.SessionOptions()
        if "DmlExecutionProvider" in providers:
            # DirectML requires these (onnxruntime DirectML EP documentation).
            options.enable_mem_pattern = False
            options.execution_mode = ort.ExecutionMode.ORT_SEQUENTIAL
        self.session = ort.InferenceSession(str(path), sess_options=options, providers=providers)
        inp = self.session.get_inputs()[0]
        self.input_name = inp.name
        self.dtype = np.float16 if inp.type == "tensor(float16)" else np.float32
        self.tile = tile
        self.scale = self._detect_scale()
        self.name = path.name

    def _run(self, chw: np.ndarray) -> np.ndarray:
        x = chw[np.newaxis].astype(self.dtype)
        y = self.session.run(None, {self.input_name: x})[0]
        return y[0].astype(np.float32)

    def _detect_scale(self) -> int:
        probe = np.zeros((3, self.tile, self.tile), dtype=np.float32)
        out = self._run(probe)
        if out.shape[1] % self.tile != 0:
            raise SystemExit(f"Unexpected output size {out.shape} for tile {self.tile}")
        return out.shape[1] // self.tile

    def upscale(self, rgb: np.ndarray) -> np.ndarray:
        """rgb: HxWx3 uint8. Returns (H*s)x(W*s)x3 uint8."""
        h, w, _ = rgb.shape
        s = self.scale
        src = rgb.astype(np.float32).transpose(2, 0, 1) / 255.0
        acc = np.zeros((3, h * s, w * s), dtype=np.float32)
        wsum = np.zeros((h * s, w * s), dtype=np.float32)
        ramp = float(OVERLAP * s)
        for ty, th in compute_tiles(h, self.tile, OVERLAP):
            for tx, tw in compute_tiles(w, self.tile, OVERLAP):
                canvas = np.zeros((3, self.tile, self.tile), dtype=np.float32)
                canvas[:, :th, :tw] = src[:, ty : ty + th, tx : tx + tw]
                out = self._run(canvas)
                if out.shape[0] < 3:
                    raise SystemExit(f"Model output has {out.shape[0]} channels")
                out = np.clip(out[:3, : th * s, : tw * s] * 255.0, 0.0, 255.0)
                oh, ow = th * s, tw * s
                yy = np.arange(oh, dtype=np.float32)
                xx = np.arange(ow, dtype=np.float32)
                top = np.full(oh, ramp) if ty == 0 else yy
                bot = np.full(oh, ramp) if ty + th >= h else (oh - 1) - yy
                left = np.full(ow, ramp) if tx == 0 else xx
                right = np.full(ow, ramp) if tx + tw >= w else (ow - 1) - xx
                wy = np.clip(np.minimum(top, bot) / ramp, 1e-4, 1.0)
                wx = np.clip(np.minimum(left, right) / ramp, 1e-4, 1.0)
                weight = wy[:, None] * wx[None, :]
                y0, x0 = ty * s, tx * s
                acc[:, y0 : y0 + oh, x0 : x0 + ow] += out * weight
                wsum[y0 : y0 + oh, x0 : x0 + ow] += weight
        result = acc / np.maximum(wsum, 1e-6)
        return np.clip(result, 0.0, 255.0).astype(np.uint8).transpose(1, 2, 0)


def list_pages(path: Path) -> list[Path]:
    if path.is_file():
        return [path]
    return sorted(p for p in path.iterdir() if p.is_file() and p.suffix.lower() in IMAGE_EXTS)


def main() -> int:
    appdata = os.environ.get("APPDATA", "")
    default_cugan = Path(appdata) / "mimageviewer" / "models" / "realcugan_4x_conservative.onnx"
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--input", required=True, type=Path, help="A page image or a folder of page images")
    parser.add_argument("--output", required=True, type=Path, help="Folder for the results (created if missing)")
    parser.add_argument("--mangajanai-dir", required=True, type=Path, help="Folder with the 14 extracted MangaJaNai ONNX files")
    parser.add_argument("--realcugan", type=Path, default=default_cugan, help=f"Real-CUGAN model (default: {default_cugan})")
    parser.add_argument("--models", default="realcugan,mj2x,mj4x", help="Comma list of realcugan, mj2x, mj4x")
    parser.add_argument("--provider", choices=("dml", "cpu"), default="dml", help="dml = DirectML (needs onnxruntime-directml)")
    parser.add_argument("--tile", type=int, default=DEFAULT_TILE, help="Tile size (mIV uses 192 on DirectML)")
    parser.add_argument("--max-pages", type=int, default=0, help="Stop after this many pages (0 = all)")
    parser.add_argument("--source-height", type=int, default=0, help="Shrink each page to this height first (0 = use as is)")
    args = parser.parse_args()

    import onnxruntime as ort
    ort.disable_telemetry_events()

    available = ort.get_available_providers()
    if args.provider == "dml":
        if "DmlExecutionProvider" not in available:
            print(f"DirectML is not available in this onnxruntime ({available}). Install onnxruntime-directml.", file=sys.stderr)
            return 2
        providers = ["DmlExecutionProvider"]
    else:
        providers = ["CPUExecutionProvider"]

    wanted = [m.strip() for m in args.models.split(",") if m.strip()]
    for m in wanted:
        if m not in ("realcugan", "mj2x", "mj4x"):
            print(f"Unknown model name: {m}", file=sys.stderr)
            return 2

    pages = list_pages(args.input)
    if args.max_pages > 0:
        pages = pages[: args.max_pages]
    if not pages:
        print(f"No page images found in {args.input}", file=sys.stderr)
        return 2
    args.output.mkdir(parents=True, exist_ok=True)

    cache: dict[Path, Model] = {}

    def model_for(path: Path) -> Model:
        if path not in cache:
            print(f"  loading {path.name}")
            cache[path] = Model(path, providers, args.tile)
        return cache[path]

    rows = []
    manifest = []
    for page in pages:
        with Image.open(page) as im:
            im = im.convert("RGB")
            orig_w, orig_h = im.size
            source_file = None
            if args.source_height > 0 and orig_h > args.source_height:
                new_w = max(1, round(orig_w * args.source_height / orig_h))
                im = im.resize((new_w, args.source_height), Image.Resampling.LANCZOS)
                source_file = f"{page.stem}__source_{args.source_height}p.png"
                im.save(args.output / source_file)
            rgb = np.asarray(im)
        h, w, _ = rgb.shape
        height = pick_height(h)
        print(f"{page.name}: {orig_w}x{orig_h} -> input {w}x{h}, MangaJaNai variant {height}p")
        entry = {
            "page": page.name,
            "original_path": str(page.resolve()),
            "original_size": [orig_w, orig_h],
            "source_file": source_file,
            "input_size": [w, h],
            "variant_height": height,
            "outputs": [],
        }
        manifest.append(entry)
        for m in wanted:
            if m == "realcugan":
                path, label = args.realcugan, "realcugan_4x"
            else:
                scale = 2 if m == "mj2x" else 4
                path = mangajanai_file(args.mangajanai_dir, scale, height)
                label = f"mangajanai_{scale}x_{height}p"
            if not path.is_file():
                print(f"Model not found: {path}", file=sys.stderr)
                return 2
            model = model_for(path)
            t0 = time.perf_counter()
            out = model.upscale(rgb)
            seconds = time.perf_counter() - t0
            dest = args.output / f"{page.stem}__{label}.png"
            Image.fromarray(out).save(dest)
            print(f"  {label}: x{model.scale}, {seconds:.1f} s -> {dest.name}")
            rows.append([page.name, w, h, label, model.scale, f"{seconds:.2f}", args.provider, args.tile])
            entry["outputs"].append({"label": label, "file": dest.name, "scale": model.scale, "seconds": round(seconds, 2)})

    with open(args.output / "timings.csv", "w", newline="", encoding="utf-8") as f:
        writer = csv.writer(f)
        writer.writerow(["page", "width", "height", "model", "scale", "seconds", "provider", "tile"])
        writer.writerows(rows)
    with open(args.output / "manifest.json", "w", encoding="utf-8") as f:
        json.dump({"provider": args.provider, "tile": args.tile, "source_height": args.source_height, "pages": manifest}, f, ensure_ascii=False, indent=1)
    print(f"Done. Results in {args.output}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
