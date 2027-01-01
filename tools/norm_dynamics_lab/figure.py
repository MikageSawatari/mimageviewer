"""One PNG per piece: short-term loudness, volume line, limiter work, numbers."""
import numpy as np
from PIL import Image, ImageDraw, ImageFont

INK, SUB, GRID, BG = "#191919", "#666666", "#e4e4e4", "#ffffff"
COL = {"いまのノーマライズ": "#257de0", "D弱": "#f47230", "D中": "#00b894", "D強": "#f2a600", "D最大": "#8a4fd0"}
K = 2  # drawn at 2x


def font(px, bold=False):
    return ImageFont.truetype(f"C:/Windows/Fonts/{'meiryob' if bold else 'meiryo'}.ttc", px * K)


def nice(span):
    return next(s for s in (1, 2, 3, 5, 6, 10, 20) if span / s <= 6)


def panel(d, box, title, series, lo, hi, total, ex, unit, t0=0.0):
    x0, y0, x1, y1 = [v * K for v in box]
    d.text((x0, y0 - 30 * K), title, font=font(14, True), fill=INK)
    X = lambda t: x0 + (x1 - x0) * t / total
    Y = lambda v: y1 - (y1 - y0) * (np.clip(v, lo, hi) - lo) / (hi - lo)
    if ex[1] - ex[0] < total - 1:
        d.rectangle([X(ex[0]), y0, X(ex[1]), y1], fill="#f4f4f4")
    st = nice(hi - lo)
    for v in np.arange(np.ceil(lo / st) * st, hi + 1e-6, st):
        d.line([x0, Y(v), x1, Y(v)], fill=GRID, width=K)
        d.text((x0 - 8 * K, Y(v)), f"{v:g}".replace("-", "−"), font=font(11), fill=SUB, anchor="rm")
    d.text((x0 - 8 * K, y0 - 13 * K), unit, font=font(11), fill=SUB, anchor="rm")
    step = next(s for s in (15, 30, 60, 120, 300, 600, 1200) if total / s <= 9)
    for t in np.arange(0, total + 0.1, step):
        d.text((X(t), y1 + 5 * K), f"{int((t + t0) // 60)}:{int((t + t0) % 60):02d}", font=font(11), fill=SUB, anchor="ma")
    for k, v in series.items():
        t = (np.arange(len(v)) + 0.5) * total / len(v)
        pts, m = [], max(1, len(v) // 1500)
        for i in range(0, len(v), m):
            if np.isfinite(v[i]):
                pts.append((X(t[i]), Y(v[i])))
            else:
                if len(pts) > 1:
                    d.line(pts, fill=COL[k], width=2 * K, joint="curve")
                pts = []
        if len(pts) > 1:
            d.line(pts, fill=COL[k], width=2 * K, joint="curve")


def draw(path, name, short, lines, reds, st, infos, ex, total, t0=0.0):
    W, H = 1180, 1155
    im = Image.new("RGB", (W * K, H * K), BG)
    d = ImageDraw.Draw(im)
    d.text((40 * K, 18 * K), name if len(name) < 60 else name[:59] + "…", font=font(20, True), fill=INK)
    note = "灰色の帯 = 書き出した範囲" if ex[1] - ex[0] < total - 1 else "全部を書き出し"
    d.text((40 * K, 50 * K), f"静かな所がどれだけ持ち上がったか。{note}", font=font(12), fill=SUB)
    x = 40
    for k, c in COL.items():
        d.line([x * K, 90 * K, (x + 22) * K, 90 * K], fill=c, width=3 * K)
        d.text(((x + 28) * K, 90 * K), k, font=font(12), fill=INK, anchor="lm")
        x += 50 + int(d.textlength(k, font=font(12)) / K)
    main = tuple(COL)
    a = {k: np.where(short[k] > -65, short[k], np.nan) for k in main}
    lo = max(-60, np.floor(min(np.nanmin(v) for v in a.values()) / 5) * 5)
    panel(d, (90, 150, W - 40, 420), "短い区間ごとの音量 (3 秒平均)", a, lo, 0, total, ex, "LUFS", t0)
    g = {k: lines[k] for k in main}
    lo = np.floor(min(v.min() for v in g.values()) / 2) * 2
    hi = max(np.ceil(max(v.max() for v in g.values()) / 2) * 2, lo + 6)
    panel(d, (90, 490, W - 40, 690), "掛かった量 (足したゲイン − リミッターが下げた量)", g, lo, hi, total, ex, "dB", t0)
    n = 4800
    r = {k: np.array([-reds[k][i:i + n].min() for i in range(0, len(reds[k]), n)]) for k in ("D中", "D最大")}
    panel(d, (90, 760, W - 40, 850), "そのうち、速いリミッターが下げた量 (0.1 秒ごとの最大)", r, 0,
          max(6, np.ceil(max(v.max() for v in r.values()))), total, ex, "dB", t0)
    cols = [("", 0), ("静かな所", 260), ("大きい所", 380), ("平均の音量", 490), ("強弱の幅", 610),
            ("true peak", 710), ("速いリミッターの時間 / 最大", 810), ("足したゲイン", 1010)]
    y = 900
    for t, x in cols:
        d.text(((40 + x) * K, y * K), t, font=font(11, True), fill=SUB)
    for k, s in st.items():
        y += 25
        d.line([40 * K, (y - 4) * K, (W - 40) * K, (y - 4) * K], fill=GRID, width=K)
        e = infos.get(k, {}).get("extra")
        row = [k.replace("_", ": "), f"{s['quiet']:.1f} LUFS", f"{s['loud']:.1f} LUFS", f"{s['integrated']:.1f} LUFS",
               f"{s['lra']:.1f} LU", f"{s['true_peak']:.1f} dB",
               f"{s['lim_pct']:.1f} % / {s['lim_max']:.1f} dB" if k in reds else "なし", f"+{e:.1f} dB" if e is not None else ""]
        for (_, x), t in zip(cols, row):
            d.text(((40 + x) * K, y * K), t.replace("-", "−"), font=font(12), fill=INK)
    d.text((40 * K, (y + 32) * K), "静かな所 = 元の曲で小さい方から 10 % の区間の平均、大きい所 = 大きい方から 5 % (無音は除く)。強弱の幅 = LRA。割合は 0.5 dB 以上下げた時間。",
           font=font(11), fill=SUB)
    im.save(path)
