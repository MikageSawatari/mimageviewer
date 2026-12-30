"""Mock-up of the Norm popup (docs/normalize-dynamics-plan.md section 7), drawn over the product's own
UI snapshots. It is a picture for deciding the look, not a rendering of product code.

  python tools/norm_dynamics_lab/mock_popup.py"""
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parents[2]
SNAP, OUT = ROOT / "tests/snapshots", ROOT / "docs/normalize-boost-1377"
K = 2
INK, WEAK, OFF, ACCENT = (238, 238, 238), (165, 165, 165), (110, 110, 110), (255, 198, 62)
W, H = 328, 112
#            on   slider %  range (LU) or None, text after "この曲: ", button
STATES = {
    "wide": (True, 70, 15.6, None, None),
    "narrow": (True, 70, 4.7, None, None),
    "none": (True, 0, 15.6, None, None),
    "middle": (True, 70, 9.0, None, None),
    "max": (True, 100, 15.6, None, None),
    "short": (True, 70, None, "短い{0}のため対象外", None),
    "measuring": (True, 70, None, "強弱の幅を測定中 (再生は続きます)", None),
    "missing": (True, 0, None, "強弱の幅 未測定", None),
    "unmeasured": (True, 70, None, "未測定", "測定する"),
    "off": (False, 70, None, "オフのため変わりません", None),
}


def result(percent, lra):
    """The words and the amount for one range. 5 LU and below is never changed at any slider position."""
    word = "狭い" if lra <= 5 else "ふつう" if lra < 10 else "広い"
    gain = percent / 100 * min(max(lra - 5, 0), 16)
    head = f"強弱の幅 {lra:.1f} LU（{word}）→ "
    return head, "対象外" if lra <= 5 else f"+{gain:.1f} dB" if gain else "+0 dB", gain > 0


def font(px):
    return ImageFont.truetype("C:/Windows/Fonts/YuGothM.ttc", round(px * K))


def popup(im, x, y, state, kind="曲"):
    """x, y: top left in points. Same frame as the speed popup."""
    on, percent, lra, text, button = STATES[state]
    head, amount, acts = result(percent, lra) if lra else (text.format(kind), "", False)
    head = f"この{kind}: {head}"
    lay = Image.new("RGBA", im.size)
    d = ImageDraw.Draw(lay)
    s = lambda *v: [round(a * K) for a in v]
    d.rounded_rectangle(s(x, y, x + W, y + H), 4 * K, fill=(0, 0, 0, 225), outline=(110, 110, 110, 255), width=K)
    im.alpha_composite(lay)
    d = ImageDraw.Draw(im)
    t = lambda px, py, text, size, col, anchor="lm": d.text((px * K, py * K), text, font=font(size), fill=col, anchor=anchor)
    # on / off: the checkbox egui draws everywhere else
    d.rounded_rectangle(s(x + 12, y + 11, x + 26, y + 25), 3 * K, fill=(0, 92, 128) if on else (60, 60, 60),
                        outline=(140, 140, 140), width=K)
    if on:
        d.line(s(x + 15, y + 18, x + 18, y + 21.5, x + 23, y + 14.5), fill="white", width=2 * K, joint="curve")
    t(x + 33, y + 18, "音量ノーマライズ", 12.5, INK)
    d.line(s(x + 12, y + 34, x + W - 12, y + 34), fill=(62, 62, 62), width=K)
    ink = INK if on else OFF
    t(x + 12, y + 48, "静かな所を持ち上げる", 12.5, ink)
    t(x + W - 12, y + 48, f"{percent}%", 12.5, ink, "rm")
    # slider: the volume slider's colours, with a round handle
    a, b, cy = x + 46, x + W - 50, y + 71
    t(x + 12, cy, "なし", 11, WEAK if on else OFF)
    t(x + W - 12, cy, "最大", 11, WEAK if on else OFF, "rm")
    d.rounded_rectangle(s(a, cy - 2.5, b, cy + 2.5), 2 * K, fill=(74, 74, 74))
    kx = a + (b - a) * percent / 100
    if percent and on:
        d.rounded_rectangle(s(a, cy - 2.5, kx, cy + 2.5), 2 * K, fill=ACCENT if acts else (140, 140, 140))  # yellow only while it does something
    for i in range(5):
        tx = a + (b - a) * i / 4
        d.line(s(tx, cy + 5, tx, cy + 8), fill=(110, 110, 110), width=K)
    d.ellipse(s(kx - 6.5, cy - 6.5, kx + 6.5, cy + 6.5), fill=(238, 238, 238) if on else (120, 120, 120))
    t(x + 12, y + 96, head, 11.5, (205, 205, 205) if on else OFF)
    t(x + 12 + font(11.5).getlength(head) / K, y + 96, amount, 11.5, ACCENT if acts else (205, 205, 205))
    assert font(11.5).getlength(head + amount) / K <= W - 24, head
    if button:
        d.rounded_rectangle(s(x + W - 78, y + 86, x + W - 12, y + 106), 3 * K, fill=(60, 60, 60), outline=(110, 110, 110), width=K)
        t(x + W - 45, y + 96, button, 11.5, INK, "mm")


def norm_button(im, cx, cy, on, ground):
    r = 14
    d = ImageDraw.Draw(im)
    box = [round(v * K) for v in (cx - r, cy - r, cx + r, cy + r)]
    d.rectangle(box, fill=ground)
    if on:
        d.rounded_rectangle(box, 4 * K, fill=(63, 108, 169))
    d.text((cx * K, cy * K), "Norm", font=font(11), fill=ACCENT if on else (180, 180, 180), anchor="mm")


def clock(im, cx, cy, ground):
    """The snapshots play a 30 second clip, which the feature leaves alone; show a longer one."""
    d = ImageDraw.Draw(im)
    d.rectangle([round(v * K) for v in (cx - 38, cy - 9, cx + 38, cy + 9)], fill=ground)
    d.text((cx * K, cy * K), "0:05 / 3:48", font=font(13), fill=INK, anchor="mm")


def base(name, wipe, colour):
    im = Image.open(SNAP / f"{name}.png").convert("RGBA")
    ImageDraw.Draw(im).rectangle(wipe, fill=colour)
    im = im.resize((im.width * K, im.height * K), Image.LANCZOS)
    white = Image.new("RGBA", im.size, "white")
    white.alpha_composite(im)
    return white


def sheet(path, title, rows, width):
    """rows: (caption, image)"""
    pad = 24 * K
    h = 64 * K + sum(r[1].height + 44 * K for r in rows)
    im = Image.new("RGB", (width * K + 2 * pad, h), "white")
    d = ImageDraw.Draw(im)
    d.text((pad, 14 * K), title, font=ImageFont.truetype("C:/Windows/Fonts/YuGothB.ttc", 17 * K), fill="#191919")
    d.text((pad, 40 * K), "見た目を決めるための見本です。製品の画面の画像に、小窓と再生時間を描き足しています。", font=font(11.5), fill="#666666")
    y = 70 * K
    for cap, r in rows:
        d.text((pad, y), cap, font=font(13), fill="#191919")
        im.paste(r.convert("RGB"), (pad, y + 22 * K))
        y += r.height + 44 * K
    im.save(OUT / path, optimize=True)


def main():
    OUT.mkdir(exist_ok=True)
    dark, music = (32, 32, 36, 255), (18, 18, 18, 255)
    crop = lambda im, x0, y0: im.crop((x0 * K, y0 * K, im.width - 8 * K, im.height - 8 * K))

    def video(state, x0=560, y0=120, bright=False):
        im = base("playback_native_bar_speed_dark", (690, 210, 1062, 286), dark)
        if bright:
            ImageDraw.Draw(im).rectangle([8 * K, 8 * K, im.width - 8 * K - 1, 288 * K - 1], fill=(236, 240, 244))
        on = STATES[state][0]
        clock(im, 748, 331, (10, 10, 11))
        norm_button(im, 1026, 332, on, (10, 10, 11))
        popup(im, 1026 - W / 2, 282 - H, state, "動画")
        return crop(im, x0, y0)

    def audio(state):
        im = base("playback_music_bar_speed_dark", (762, 212, 1134, 288), music)
        norm_button(im, 1098, 332, STATES[state][0], (7, 7, 7))
        popup(im, 1098 - W / 2, 284 - H, state)
        return crop(im, 560, 120)

    def narrow(state):
        im = base("playback_native_overflow_dark", (0, 0, 0, 0), (0, 0, 0, 0))
        norm_button(im, 404, 226, STATES[state][0], (0, 0, 0))
        clock(im, 213, 331, (10, 10, 11))
        popup(im, im.width / K - 14 - W, 192 - H, state, "動画")  # kept inside the window
        return crop(im, 8, 60)

    sheet("1-video.png", "動画の下部バー: Norm を押した時", [
        ("強弱の幅が広い動画 (コンサートの録画と同じ 15.6 LU)", video("wide")),
        ("狭い動画 (歌ものと同じ 4.7 LU): 同じツマミの位置でも変わらない", video("narrow")),
        ("明るい映像の上", video("wide", bright=True))], 832)
    sheet("2-music.png", "音楽ビューの下部バー: Norm を押した時", [
        ("強弱の幅が広い曲 (コンサートと同じ 15.6 LU)", audio("wide")),
        ("狭い曲 (歌ものと同じ 4.7 LU)", audio("narrow"))], 832)
    sheet("3-narrow.png", "狭い窓: 「…」の板の中の Norm を押した時", [("バーに入りきらない時も同じ小窓", narrow("wide"))], 527)
    caps = [("none", "なし: 今のノーマライズと同じ音"), ("max", "最大"), ("middle", "幅がふつうの曲"), ("narrow", "幅が狭い曲"),
            ("short", "1 分より短い曲"), ("measuring", "前の版で音量だけ測ってあった曲"),
            ("missing", "同じ曲で、ツマミが「なし」の時"), ("unmeasured", "測定を途中でやめた曲"), ("off", "オフ")]
    cw, ch = W + 28, H + 46
    im = Image.new("RGBA", (cw * 2 * K, ch * 5 * K), "white")
    d = ImageDraw.Draw(im)
    for i, (st, cap) in enumerate(caps):
        x, y = (i % 2) * cw, (i // 2) * ch
        d.text((x * K, (y + 6) * K), cap, font=font(12.5), fill="#191919")
        d.rectangle([x * K, (y + 24) * K, (x + W + 12) * K, (y + 36 + H) * K], fill=dark)
        popup(im, x + 6, y + 30, st)
    sheet("4-states.png", "小窓の状態", [("大きさと部品の位置は、どの状態でも同じです", im)], cw * 2)


if __name__ == "__main__":
    main()
