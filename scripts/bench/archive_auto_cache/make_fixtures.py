"""Make synthetic comic-like archives for the 1.1078 / 1.1068 conversion measurement.

Pages contain only shapes, colors and ASCII letters/digits plus color noise
(the noise keeps JPEG sizes close to real scanned pages, about 1.5 MB each).

Usage:
    python make_fixtures.py <out_dir> [--sets A,B]

Set A: 200 pages, about 300 MB (one typical book).
Set B: 800 pages, about 1.2 GB (four times A).

For each set it writes:
    <set>-solid.rar     WinRAR, solid (-s), default method (-m3)
    <set>-solid.7z      7-Zip, solid (7-Zip default), -mx=5
    <set>-nonsolid.7z   7-Zip, -ms=off, -mx=5
Archivers: C:\\Program Files\\WinRAR\\Rar.exe and C:\\Program Files\\7-Zip\\7z.exe.
"""

import argparse
import os
import random
import subprocess
import sys

from PIL import Image, ImageDraw, ImageFont

RAR = r"C:\Program Files\WinRAR\Rar.exe"
SEVENZ = r"C:\Program Files\7-Zip\7z.exe"
W, H = 1600, 2400
SETS = {"A": 200, "B": 800}


def make_page(path, index, rng):
    img = Image.new("RGB", (W, H), (rng.randrange(256), rng.randrange(256), rng.randrange(256)))
    d = ImageDraw.Draw(img)
    for _ in range(60):
        x0, y0 = rng.randrange(W), rng.randrange(H)
        x1, y1 = x0 + rng.randrange(40, 600), y0 + rng.randrange(40, 600)
        color = (rng.randrange(256), rng.randrange(256), rng.randrange(256))
        if rng.random() < 0.5:
            d.rectangle([x0, y0, x1, y1], fill=color, outline=(0, 0, 0), width=4)
        else:
            d.ellipse([x0, y0, x1, y1], fill=color, outline=(0, 0, 0), width=4)
    try:
        font = ImageFont.truetype("arial.ttf", 160)
    except OSError:
        font = ImageFont.load_default()
    d.text((100, 100), f"PAGE {index:04d}", fill=(0, 0, 0), font=font)
    # Color noise: real scans do not compress further inside RAR / 7z, and neither does this.
    noise = Image.effect_noise((W, H), 48).convert("L")
    noise_rgb = Image.merge("RGB", (noise, noise.rotate(90, expand=False), noise.transpose(Image.FLIP_LEFT_RIGHT)))
    img = Image.blend(img, noise_rgb, 0.35)
    img.save(path, "JPEG", quality=92)


def run(cmd, cwd):
    print(" ".join(cmd), flush=True)
    subprocess.run(cmd, cwd=cwd, check=True, stdout=subprocess.DEVNULL)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("out_dir")
    ap.add_argument("--sets", default="A,B")
    args = ap.parse_args()
    os.makedirs(args.out_dir, exist_ok=True)
    for name in args.sets.split(","):
        pages = SETS[name]
        src = os.path.join(args.out_dir, f"{name}-pages")
        os.makedirs(src, exist_ok=True)
        rng = random.Random(1078 + pages)
        for i in range(pages):
            p = os.path.join(src, f"{i + 1:04d}.jpg")
            if not os.path.exists(p):
                make_page(p, i + 1, rng)
        total = sum(os.path.getsize(os.path.join(src, f)) for f in os.listdir(src))
        print(f"set {name}: {pages} pages, {total / 1e6:.1f} MB", flush=True)
        out = os.path.abspath(args.out_dir)
        for suffix, cmd in (
            ("solid.rar", [RAR, "a", "-s", "-m3", "-ep1", "-idq", "-r"]),
            ("solid.7z", [SEVENZ, "a", "-mx=5", "-ms=on", "-bd"]),
            ("nonsolid.7z", [SEVENZ, "a", "-mx=5", "-ms=off", "-bd"]),
        ):
            target = os.path.join(out, f"{name}-{suffix}")
            if os.path.exists(target):
                continue
            run(cmd + [target, "*.jpg"], cwd=src)
            print(f"  {suffix}: {os.path.getsize(target) / 1e6:.1f} MB", flush=True)


if __name__ == "__main__":
    sys.exit(main())
