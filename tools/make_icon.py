"""
mImageViewer アイコン生成スクリプト
  - "mIV" テキスト、7 色のグラデーション背景、丸角
  - 256/128/64/48/32/16 px の全サイズを ICO に収録
出力: assets/app-icons/miv-<色>.ico / .png (ピンクは既存の assets/icon.ico / .png)
  --check: 全色を再生成し、保存済みのファイルとのバイト一致を検査
既存のピンクは検査だけを行い、書き換えない。
"""

import argparse
import io
import os
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parents[1]
SIZES = [256, 128, 64, 48, 32, 16]

# 左上 → 右下。既存のピンクと同じ描き方で背景の 2 色だけを変える。
COLORS = {
    "pink": ((0xff, 0x60, 0xc0), (0xd6, 0x33, 0x84)),
    "sky": ((0x4a, 0xa3, 0xff), (0x1e, 0x66, 0xd8)),
    "green": ((0x36, 0xbe, 0x76), (0x13, 0x81, 0x49)),
    "orange": ((0xff, 0x8f, 0x3a), (0xd8, 0x53, 0x0f)),
    "navy": ((0x4a, 0x63, 0xd8), (0x22, 0x31, 0x8f)),
    "teal": ((0x1e, 0x9d, 0x94), (0x0b, 0x5f, 0x5c)),
    "graphite": ((0x63, 0x6b, 0x78), (0x2e, 0x33, 0x3c)),
}


def make_frame(size: int, color: str = "pink") -> Image.Image:
    # ── グラデーション背景 ──────────────────────────────────────────
    c1, c2 = (np.array(rgb, dtype=np.float32) for rgb in COLORS[color])
    xs = np.linspace(0, 1, size, dtype=np.float32)
    ys = np.linspace(0, 1, size, dtype=np.float32)
    xg, yg = np.meshgrid(xs, ys)
    t = (xg + yg) / 2.0                             # 0 (左上) → 1 (右下)
    rgb = (c1 * (1 - t[..., None]) + c2 * t[..., None]).astype(np.uint8)
    alpha = np.full((size, size, 1), 255, dtype=np.uint8)
    rgba = np.concatenate([rgb, alpha], axis=2)
    img = Image.fromarray(rgba, "RGBA")

    # ── 丸角マスク ───────────────────────────────────────────────
    radius = max(size // 5, 2)
    mask = Image.new("L", (size, size), 0)
    ImageDraw.Draw(mask).rounded_rectangle(
        [0, 0, size - 1, size - 1], radius=radius, fill=255
    )
    img.putalpha(mask)

    # ── フォント選択 ─────────────────────────────────────────────
    font_size = max(int(size * 0.40), 6)
    font = None
    candidates = [
        r"C:\Windows\Fonts\arialbd.ttf",
        r"C:\Windows\Fonts\calibrib.ttf",
        r"C:\Windows\Fonts\verdanab.ttf",
        r"C:\Windows\Fonts\segoeui.ttf",
    ]
    for path in candidates:
        if os.path.exists(path):
            try:
                font = ImageFont.truetype(path, font_size)
                break
            except Exception:
                pass
    if font is None:
        font = ImageFont.load_default()

    # ── テキスト描画 ─────────────────────────────────────────────
    draw = ImageDraw.Draw(img)
    text = "mIV"
    bbox = draw.textbbox((0, 0), text, font=font)
    tw = bbox[2] - bbox[0]
    th = bbox[3] - bbox[1]
    x = (size - tw) // 2 - bbox[0]
    y = (size - th) // 2 - bbox[1]

    # 影（大きいサイズのみ）
    if size >= 48:
        shadow_off = max(size // 48, 1)
        draw.text((x + shadow_off, y + shadow_off), text,
                  fill=(0, 0, 0, 70), font=font)

    # 白テキスト
    draw.text((x, y), text, fill=(255, 255, 255, 255), font=font)

    return img


def render_assets(color: str) -> list[tuple[Path, bytes]]:
    frames = [make_frame(s, color) for s in SIZES]
    ico = io.BytesIO()

    # PIL の ICO 保存: sizes リストに各フレームのサイズを指定
    frames[0].save(
        ico,
        format="ICO",
        sizes=[(s, s) for s in SIZES],
        append_images=frames[1:],
    )
    png = io.BytesIO()
    frames[0].save(png, format="PNG")
    stem = ROOT / "assets" / "icon" if color == "pink" else (
        ROOT / "assets" / "app-icons" / f"miv-{color}"
    )
    return [(stem.with_suffix(".ico"), ico.getvalue()),
            (stem.with_suffix(".png"), png.getvalue())]


def check_assets(assets: list[tuple[Path, bytes]]) -> bool:
    current = True
    for path, data in assets:
        if not path.is_file() or path.read_bytes() != data:
            print(f"Generated icon differs: {path}")
            current = False
        else:
            print(f"Icon is current: {path}")
    return current


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()

    pink = render_assets("pink")
    if args.check:
        assets = pink + [asset for color in COLORS if color != "pink"
                         for asset in render_assets(color)]
        return 0 if check_assets(assets) else 1

    # フォントや Pillow の版が変わって既存のピンクと一致しない場合は、
    # 色違いも書き出さない。既存のピンクを上書きして検査を通さない。
    if not check_assets(pink):
        print("Existing pink icons must match; no assets were written.")
        return 1
    for color in COLORS:
        if color == "pink":
            continue
        for path, data in render_assets(color):
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
            print(f"Generated {path}: {len(data)} bytes")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
