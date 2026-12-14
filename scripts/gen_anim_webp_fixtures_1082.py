"""Generate synthetic animated WebP files for the 1.1082 measurement.

Content is only shapes, color bands and ASCII text (frame number), so the files
can be shared freely and regenerated at any time. Every frame changes over the
whole canvas (the color bands scroll), which is the worst case for the WebP
animation decoder (no sub-rectangle frames).

Usage:
    python scripts/gen_anim_webp_fixtures_1082.py [OUT_DIR] [--only NAME ...]

OUT_DIR defaults to target/anim-webp-1082 (not committed).
Requires Pillow with WebP animation support.
"""

from __future__ import annotations

import argparse
import math
import sys
import time
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont, features

# name, width, height, frames, lossless
FIXTURES = [
    ("a_720p_30f_lossy", 1280, 720, 30, False),
    ("b_1080p_60f_lossy", 1920, 1080, 60, False),
    ("c_1080p_60f_lossless", 1920, 1080, 60, True),
    ("d_1080p_240f_lossy", 1920, 1080, 240, False),
    ("e_4k_120f_lossy", 3840, 2160, 120, False),
]

FRAME_MS = 33  # about 30 fps
BAND_COLORS = [
    (230, 60, 60),
    (240, 160, 40),
    (230, 220, 60),
    (70, 190, 90),
    (60, 140, 230),
    (120, 80, 200),
    (220, 90, 180),
    (40, 40, 40),
]


def font_for(height: int) -> ImageFont.ImageFont:
    size = max(16, height // 10)
    try:
        return ImageFont.load_default(size=size)
    except TypeError:  # Pillow < 10.1
        return ImageFont.load_default()


def make_frame(width: int, height: int, index: int, count: int, font) -> Image.Image:
    img = Image.new("RGB", (width, height))
    draw = ImageDraw.Draw(img)
    band_w = max(8, width // 16)
    shift = (index * band_w // 4) % (band_w * len(BAND_COLORS))
    x = -shift
    k = 0
    while x < width:
        draw.rectangle([x, 0, x + band_w - 1, height], fill=BAND_COLORS[k % len(BAND_COLORS)])
        x += band_w
        k += 1
    # Diagonal gradient strip, so lossy encoding has some texture to keep.
    strip_h = height // 6
    for i in range(0, width, 4):
        v = (i * 255 // max(1, width) + index * 7) % 256
        draw.rectangle([i, height - strip_h, i + 3, height], fill=(v, 255 - v, (v * 3) % 256))
    t = index / max(1, count)
    cx = int(width * (0.15 + 0.7 * t))
    cy = int(height * (0.5 + 0.25 * math.sin(t * 2 * math.pi)))
    r = height // 8
    draw.ellipse([cx - r, cy - r, cx + r, cy + r], fill=(255, 255, 255), outline=(0, 0, 0), width=4)
    rx = int(width * (0.85 - 0.7 * t))
    draw.rectangle([rx - r, height // 5, rx + r, height // 5 + r], fill=(20, 20, 20))
    draw.text((width // 20, height // 20), f"F{index:04d}/{count}", font=font, fill=(255, 255, 255),
              stroke_width=3, stroke_fill=(0, 0, 0))
    draw.text((width // 20, height // 20 + height // 8), f"{width}x{height}", font=font,
              fill=(255, 255, 0), stroke_width=3, stroke_fill=(0, 0, 0))
    return img


def generate(out_dir: Path, name: str, width: int, height: int, count: int, lossless: bool) -> Path:
    font = font_for(height)
    frames = [make_frame(width, height, i, count, font) for i in range(count)]
    path = out_dir / f"{name}.webp"
    started = time.perf_counter()
    frames[0].save(
        path,
        format="WEBP",
        save_all=True,
        append_images=frames[1:],
        duration=FRAME_MS,
        loop=0,
        lossless=lossless,
        quality=80,
        method=2,
    )
    elapsed = time.perf_counter() - started
    print(f"{path.name}: {width}x{height} x{count} lossless={lossless} "
          f"{path.stat().st_size / 1e6:.1f} MB encode {elapsed:.1f}s")
    return path


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("out_dir", nargs="?", default="target/anim-webp-1082")
    parser.add_argument("--only", nargs="*", default=None)
    args = parser.parse_args()
    if not features.check("webp_anim"):
        print("Pillow has no WebP animation support", file=sys.stderr)
        return 1
    out_dir = Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    for name, w, h, n, lossless in FIXTURES:
        if args.only and name not in args.only:
            continue
        generate(out_dir, name, w, h, n, lossless)
    return 0


if __name__ == "__main__":
    sys.exit(main())
