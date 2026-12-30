"""Mock-ups of the stem separation screens (docs/stem-separation-1406-plan.md), drawn over the product's own
UI snapshots. Pictures for deciding the look, not renderings of product code. Same form as the Norm popup of 1.1377.

  python mockups.py [output folder] [ending for the names of the sheets that show the popup]"""
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

SNAP = Path(__file__).resolve().parents[2] / "tests/snapshots"
OUT = Path(sys.argv[1] if len(sys.argv) > 1 else "C:/home/mimageviewer/target/review-images/1406")
ENDING = sys.argv[2] if len(sys.argv) > 2 else ""
K, W = 2, 328
INK, WEAK, OFF, ACCENT, MUTE = (238, 238, 238), (165, 165, 165), (110, 110, 110), (255, 198, 62), (255, 128, 96)
VOICE, FOUR = ("歌", "歌以外"), ("歌", "ドラム", "ベース", "その他")
READY = "この{0}: 準備済み"
TIPS = {"M": "ミュート: このパートの音を消します。もう一度押すと戻ります", "S": "ソロ: このパートだけを鳴らします。もう一度押すと戻ります"}
#       one letter per row: M mute, S solo, - neither; then the button under the mouse (row, letter)
MARKS = {"mute": ("--M-", None), "solo": ("--S-", None), "two": ("-SS-", None), "tip-m": ("----", (2, "M")), "tip-s": ("--M-", (2, "S")),
         "mix": ("M-S-", None), "off": ("--M-", None), "voice-m": ("M-", None)}
#          on, mode, values, footer, button
STATES = {
    "voice": (True, "A", (100, 100), READY, "100% に戻す"),
    "karaoke": (True, "A", (0, 100), READY, "100% に戻す"),
    "four": (True, "B", (100, 60, 100, 35), READY, "100% に戻す"),
    **{k: (True, "B", (100, 60, 100, 35), READY, "100% に戻す") for k in ("mute", "solo", "two", "mix", "tip-m", "tip-s")},
    "voice-m": (True, "A", (100, 100), READY, "100% に戻す"),
    "off": (False, "B", (100, 60, 100, 35), "オフ: もとの音のまま", None),
    "stopped": (True, "A", (0, 100), "準備を中止: もとの音で再生中", "準備する"),
    "long": (True, "A", (0, 100), "10 分より長い{0}: もとの音で再生中", "準備する"),
    "failed": (True, "A", (0, 100), "準備できませんでした: もとの音で再生中", "準備する"),
}


def font(px, bold=False):
    return ImageFont.truetype(f"C:/Windows/Fonts/YuGoth{'B' if bold else 'M'}.ttc", round(px * K))


def width(text, px):
    return font(px).getlength(text) / K


class Pen:
    """Draws in points."""
    def __init__(self, im):
        self.im, self.d = im, ImageDraw.Draw(im)

    def text(self, x, y, text, size, col, anchor="lm", bold=False):
        self.d.text((x * K, y * K), text, font=font(size, bold), fill=col, anchor=anchor)

    def box(self, x0, y0, x1, y1, r=0, **k):
        if "outline" in k:
            k["width"] = K
        self.d.rounded_rectangle([round(v * K) for v in (x0, y0, x1, y1)], r * K, **k)

    def line(self, *p, fill, w=1):
        self.d.line([round(v * K) for v in p], fill=fill, width=round(w * K), joint="curve")

    def button(self, x1, y, text, size=11.5, on=False, enabled=True):
        """Right edge at x1. Returns the left edge."""
        x0 = x1 - width(text, size) - 14
        self.box(x0, y - 10, x1, y + 10, 3, fill=(63, 108, 169) if on else (60, 60, 60) if enabled else (34, 34, 34),
                 outline=(110, 110, 110) if enabled else (60, 60, 60))
        self.text((x0 + x1) / 2, y, text, size, INK if enabled else OFF, "mm")
        return x0

    def mark(self, x, y, letter, on, enabled, hover=False):
        """M or S. Pressed, M is a thick frame with its letter in the same colour and S is filled: told apart without colour."""
        mute = on and letter == "M"
        fill = (63, 108, 169) if on and letter == "S" else (24, 24, 24) if mute else (82, 82, 82) if hover else (60, 60, 60)
        edge = MUTE if mute else (170, 200, 240) if on else (170, 170, 170) if hover else (110, 110, 110)
        if not enabled:
            fill, edge = (34, 34, 34), (110, 110, 110) if on else (60, 60, 60)
        self.d.rounded_rectangle([round(v * K) for v in (x, y - 10, x + 25, y + 10)], 3 * K, fill=fill, outline=edge, width=2 * K if mute else K)
        self.text(x + 12.5, y, letter, 12, (OFF if not enabled else MUTE if mute else INK), "mm", bold=on)

    def tip(self, x1, y, text):
        """The dark hover text of the product, right edge at x1."""
        x0 = x1 - width(text, 11.5) - 16
        self.box(x0, y, x1, y + 24, 4, fill=(38, 38, 38), outline=(120, 120, 120))
        self.text(x0 + 8, y + 12, text, 11.5, INK)

    def check(self, x, y, on):
        self.box(x, y - 7, x + 14, y + 7, 3, fill=(0, 92, 128) if on else (60, 60, 60), outline=(140, 140, 140))
        if on:
            self.line(x + 3, y, x + 6, y + 3.5, x + 11, y - 3.5, fill="white", w=2)


def height(state):
    return 164 if state in ("choose", "weak") else 78 + 27 * len(FOUR if STATES[state][1] == "B" else VOICE)


def frame(im, x, y, h):
    lay = Image.new("RGBA", im.size)
    Pen(lay).box(x, y, x + W, y + h, 4, fill=(0, 0, 0, 225), outline=(110, 110, 110, 255))
    im.alpha_composite(lay)
    return Pen(im)


def popup(im, x, y, state, kind="曲"):
    p = frame(im, x, y, height(state))
    if state in ("choose", "weak"):  # no model yet
        weak = state == "weak"
        p.check(x + 12, y + 18, False)
        p.text(x + 33, y + 18, "パート別の音量", 12.5, OFF)
        p.line(x + 12, y + 34, x + W - 12, y + 34, fill=(62, 62, 62))
        p.text(x + 12, y + 48, "使うには、どちらかの追加モデルが必要です", 11.5, WEAK)
        for i, (name, what, need) in enumerate((("歌だけ", "歌 / 歌以外", "約 460 MB・GPU メモリ 4 GB 以上の製品"),
                                                ("4 パート", "歌 / ドラム / ベース / その他", "約 910 MB・GPU メモリ 12 GB 以上の製品"))):
            cy, no = y + 72 + 48 * i, weak and i
            p.text(x + 12, cy, name, 12.5, OFF if no else INK)
            p.text(x + 72, cy, what, 11.5, OFF if no else (205, 205, 205))
            p.text(x + 12, cy + 18, "この PC の GPU メモリ (8 GB) では使えません" if no else need, 11, ACCENT if no else WEAK)
            p.button(x + W - 12, cy + 8, "取得…", enabled=not no)
        return
    on, mode, values, foot, button = STATES[state]
    ink = INK if on else OFF
    p.check(x + 12, y + 18, on)
    p.text(x + 33, y + 18, "パート別の音量", 12.5, INK)
    left = p.button(x + W - 12, y + 18, "4 パート", 11, mode == "B")
    p.button(left + 1, y + 18, "歌だけ", 11, mode == "A")
    p.line(x + 12, y + 34, x + W - 12, y + 34, fill=(62, 62, 62))
    a, b = x + 64, x + W - 126
    marks, hover = MARKS.get(state, ("----", None))
    for i, (name, v) in enumerate(zip(FOUR if mode == "B" else VOICE, values)):
        cy = y + 51 + 27 * i
        muted = on and foot == READY and (marks[i] != "S" if "S" in marks else marks[i] == "M")  # sliders stay where they were
        ink = INK if on and not muted else OFF
        p.text(x + 12, cy, name, 12.5, ink)
        p.box(a, cy - 2.5, b, cy + 2.5, 2, fill=(74, 74, 74))
        kx = a + (b - a) * v / 100
        if v and on:
            p.box(a, cy - 2.5, kx, cy + 2.5, 2, fill=ACCENT if foot == READY and not muted else (140, 140, 140))  # yellow only while it does something
        p.d.ellipse([round(q * K) for q in (kx - 6.5, cy - 6.5, kx + 6.5, cy + 6.5)], fill=ink)
        p.text(b + 48, cy, "消音中" if muted else f"{v}%", 12, ink, "rm")
        for j, letter in enumerate("MS"):
            p.mark(x + W - 66 + 29 * j, cy, letter, marks[i] == letter, on, hover == (i, letter))
    cy = y + height(state) - 18
    p.text(x + 12, cy, foot.format(kind), 11.5, (205, 205, 205) if on else OFF)
    edge = p.button(x + W - 12, cy, button) if button else x + W - 12
    assert x + 12 + width(foot.format(kind), 11.5) < edge - 4, state
    if hover:
        i, letter = hover
        mx, cy = x + W - 66 + 29 * "MS".index(letter) + 14, y + 51 + 27 * i
        p.tip(max(min(mx + 60, x + W + 10), x - 4 + width(TIPS[letter], 11.5) + 16), cy + 14, TIPS[letter])
        p.d.polygon([(round((mx + u) * K), round((cy + 1 + v) * K)) for u, v in ((0, 0), (0, 15), (3.6, 11.6), (6.2, 17), (8.6, 16), (6, 10.6), (10.8, 10.4))],
                    fill="white", outline="black")


def label(im, text, cx, cy, on, ground):
    p = Pen(im)
    p.d.rectangle([round(v * K) for v in (cx - 14, cy - 14, cx + 14, cy + 14)], fill=ground)
    if on:
        p.box(cx - 14, cy - 14, cx + 14, cy + 14, 4, fill=(63, 108, 169))
    p.text(cx, cy, text, 11, ACCENT if on else (180, 180, 180), "mm")


def base(name, wipe=None, colour=None):
    im = Image.open(SNAP / f"{name}.png").convert("RGBA")
    if wipe:
        ImageDraw.Draw(im).rectangle(wipe, fill=colour)
    im = im.resize((im.width * K, im.height * K), Image.LANCZOS)
    white = Image.new("RGBA", im.size, "white")
    white.alpha_composite(im)
    return white


def shift(im, x0, x1, y0, y1, by):
    """Makes room for one more button: everything from x0 to x1 moves left."""
    part = im.crop([v * K for v in (x0, y0, x1, y1)])
    im.paste(part, ((x0 - by) * K, y0 * K))


def crop(im, x0, y0):
    return im.crop((x0 * K, y0 * K, im.width - 8 * K, im.height - 8 * K))


def lighten(im, bottom=288):
    ImageDraw.Draw(im).rectangle([8 * K, 8 * K, im.width - 8 * K - 1, bottom * K - 1], fill=(236, 240, 244))


def lit(state):
    return state in STATES and STATES[state][0]


def video(state, bright=False):
    im, bar = base("playback_native_bar_speed_dark", (690, 210, 1062, 286), (32, 32, 36, 255)), (10, 10, 11)
    if bright:
        lighten(im)
    Pen(im).d.rectangle([v * K for v in (708, 321, 790, 342)], fill=bar)
    shift(im, 850, 1010, 316, 348, 36)
    Pen(im).text(720, 331, "0:05 / 3:48", 13, INK, "mm")
    label(im, "Norm", 990, 332, True, bar)
    label(im, "Part", 1026, 332, lit(state), bar)
    popup(im, 1026 - W / 2, 282 - height(state), state, "動画")
    return crop(im, 560, 70)


def music(state):
    im, bar = base("playback_music_bar_speed_dark", (762, 212, 1134, 288), (18, 18, 18, 255)), (7, 7, 7)
    shift(im, 940, 1082, 316, 348, 36)
    label(im, "Norm", 1062, 332, True, bar)
    label(im, "Part", 1098, 332, lit(state), bar)
    popup(im, 1098 - W / 2, 284 - height(state), state)
    return crop(im, 560, 70)


def narrow(state):
    im = base("playback_native_overflow_dark")
    shift(im, 340, 390, 212, 240, 0)
    fx = im.crop([v * K for v in (426, 212, 456, 240)])
    Pen(im).d.rectangle([v * K for v in (388, 212, 456, 240)], fill=(0, 0, 0))
    im.paste(im.crop([v * K for v in (344, 212, 376, 240)]), (330 * K, 212 * K))
    Pen(im).d.rectangle([v * K for v in (362, 212, 388, 240)], fill=(0, 0, 0))
    label(im, "Norm", 376, 226, True, (0, 0, 0))
    label(im, "Part", 408, 226, lit(state), (0, 0, 0))
    im.paste(fx, (426 * K, 212 * K))
    popup(im, im.width / K - 14 - W, 200 - height(state), state, "動画")
    return crop(im, 8, 8)


def waiting(title, share, left, bright=False):
    im = base("normalize_hud_navigation_music_1000pt_time_dark")
    p = Pen(im)
    if bright:
        im2 = Image.new("RGBA", im.size, (150, 152, 155, 255))
        im2.paste(im.crop((0, 290 * K, im.width, im.height)), (0, 290 * K))
        im, p = im2, Pen(im2)
    p.box(290, 125, 710, 235, 10, fill=(20, 20, 24))
    p.text(500, 147, title, 16, INK, "mm")
    p.text(690, 139, "×", 20, (180, 180, 180), "mm")
    p.box(314, 182, 686, 190, 2, fill=(60, 60, 60))
    p.box(314, 182, 314 + 372 * share / 100, 190, 2, fill=ACCENT)
    p.text(500, 204, f"{share}%{left}", 12, (200, 200, 200), "mm")
    return crop(im, 8, 90)


THEMES = {"dark": dict(back=(27, 27, 27), ink=(222, 222, 222), weak=(140, 140, 140), line=(70, 70, 70), button=(60, 60, 60), field=(10, 10, 10)),
          "light": dict(back=(248, 248, 248), ink=(50, 50, 50), weak=(125, 125, 125), line=(195, 195, 195), button=(228, 228, 228), field=(255, 255, 255))}


def dialog(theme, title, rows, buttons, w, h):
    c = THEMES[theme]
    im = Image.new("RGBA", (w * K, h * K), c["back"] + (255,))
    p = Pen(im)
    p.box(0.5, 0.5, w - 0.5, h - 0.5, 5, outline=c["line"])
    p.text(w / 2, 20, title, 16, c["ink"], "mm")
    p.text(w - 20, 20, "×", 20, c["ink"], "mm")
    p.line(8, 40, w - 8, 40, fill=c["line"])
    y = 58
    for r in rows:
        if r == "-":
            p.line(8, y - 6, w - 8, y - 6, fill=c["line"])
            y += 10
            continue
        if isinstance(r, str):
            p.text(12, y, r.lstrip("~"), 11 if r[0] == "~" else 12.5, c["weak"] if r[0] == "~" else c["ink"])
        else:
            r(p, y, c)
        y += 24
    if buttons:
        p.line(8, h - 40, w - 8, h - 40, fill=c["line"])
        x = 12
        for b in buttons:
            bw = width(b, 12.5) + 16
            p.box(x, h - 31, x + bw, h - 9, 3, fill=c["button"])
            p.text(x + bw / 2, h - 20, b, 12.5, c["ink"], "mm")
            x += bw + 8
    return im


def download(theme):
    return dialog(theme, "4 パートの追加モデル", [
        "曲を歌・ドラム・ベース・その他に分ける計算を、PC 内で行うモデルを取得します。",
        "取得するもの: Stem Fission v1-Small (約 0.91 GB)",
        "GPU メモリの目安: 約 9.2 GB (12 GB 以上の製品で使えます)",
        "処理時間の目安: 3 分の曲で約 31 秒 (RTX 4060 Ti 16 GB)",
        "~目安は GPU と曲の長さで変わります。初めの準備の時間は含みません。",
        "ライセンス: MIT License (著作権表示 2 件を同時に取得)",
        "取得元: mImageViewer の GitHub Releases (stem-four-model-v1)",
        "曲や分けた音は PC の外へ出ません。",
        "保存先: …\\mimageviewer\\addons\\stem-four"], ["ダウンロード", "今はしない"], 520, 316)


def cap(theme):
    def tick(p, y, c):
        p.check(12, y, True)
        p.text(32, y, "容量上限を有効にする", 12.5, c["ink"])

    def limit(p, y, c):
        p.text(12, y, "上限:", 12.5, c["ink"])
        p.box(50, y - 10, 130, y + 10, 3, fill=c["button"])
        p.text(90, y, "5,000 MB", 12.5, c["ink"], "mm")
        p.text(142, y, "(4 パートで約 260 曲、歌だけで約 520 曲。4 分の曲の目安)", 11, c["weak"])

    def manage(p, y, c):
        p.box(12, y - 11, 72, y + 11, 3, fill=c["button"])
        p.text(42, y, "管理…", 12.5, c["ink"], "mm")
    return dialog(theme, "環境設定 > キャッシュ > 分けた音", [
        "分けた音を残しておき、次に同じ曲を開いた時は、待たずに再生します。", tick, limit, "現在の使用量: 1,284 MB (71 曲)",
        "~上限を超えたら、最後に使った日が古い曲から消します。元のファイルは変わりません。", manage], [], 520, 214)


def manager(theme):
    rows = (("live-2024.mp4", "4 パート", "21.4 MB", "2026-12-30"), ("track 07.flac", "4 パート", "19.8 MB", "2026-12-29"),
            ("track 07.flac", "歌だけ", "10.1 MB", "2026-12-24"), ("(見つかりません) demo.m4a", "歌だけ", "8.7 MB", "2026-11-02"))

    def table(cells, bold=False):
        def draw(p, y, c):
            for x, t in zip((36, 250, 330, 410), cells):
                p.text(x, y, t, 12, c["ink"], bold=bold)
            if not bold:
                p.box(12, y - 7, 26, y + 7, 3, fill=c["field"], outline=c["weak"])
        return draw
    return dialog(theme, "分けた音のキャッシュ管理", ["使用量: 1,284 MB (71 曲) / 上限 5,000 MB", table(("元のファイル", "種類", "大きさ", "最後に使った日"), True),
                  *map(table, rows)], ["選んだものを削除", "元のファイルが無いものを削除", "すべて削除", "閉じる"], 520, 236)


def sheet(path, title, rows, note="製品の画面の画像に、ボタンと小窓を描き足した見本です。文言と大きさは実装の前に直せます。"):
    pad, w = 24 * K, max(r[1].width for r in rows)
    im = Image.new("RGB", (w + 2 * pad, 64 * K + sum(r[1].height + 44 * K for r in rows)), "white")
    d = ImageDraw.Draw(im)
    d.text((pad, 14 * K), title, font=font(17, True), fill="#191919")
    d.text((pad, 40 * K), note, font=font(11.5), fill="#666666")
    y = 70 * K
    for cap_, r in rows:
        d.text((pad, y), cap_, font=font(13), fill="#191919")
        im.paste(r.convert("RGB"), (pad, y + 22 * K))
        y += r.height + 44 * K
    OUT.mkdir(parents=True, exist_ok=True)
    im.save(OUT / path, optimize=True)


def grid(cells, cols=2):
    cw = W + 28
    rows = [cells[i:i + cols] for i in range(0, len(cells), cols)]
    hs = [max(height(s) for _, s in r) + 46 for r in rows]
    im = Image.new("RGBA", (cw * cols * K, sum(hs) * K), "white")
    p, y = Pen(im), 0
    for r, h in zip(rows, hs):
        for i, (text, state) in enumerate(r):
            p.text(i * cw, y + 12, text, 12.5, "#191919")
            p.d.rectangle([v * K for v in (i * cw, y + 24, i * cw + W + 12, y + 36 + height(state))], fill=(32, 32, 36))
            popup(im, i * cw + 6, y + 30, state)
        y += h
    return im


def beside(a, b):
    im = Image.new("RGBA", (a.width + b.width + 16 * K, max(a.height, b.height)), "white")
    im.paste(a, (0, 0)), im.paste(b, (a.width + 16 * K, 0))
    return im


def main():
    sheet(f"1-video{ENDING}.png", "動画の下部バー: Part を押した時", [("4 パート", video("four")), ("ベースを消して弾く (M)", video("mute")), ("歌だけ (カラオケ)", video("karaoke")), ("明るい映像の上", video("mix", True))])
    sheet(f"2-music{ENDING}.png", "音楽ビューの下部バー: Part を押した時", [("4 パート", music("four")), ("ドラムとベースだけ (S)", music("two")), ("オフにした時。ツマミの位置と M・S は残る", music("off")), ("まだモデルが無い時", music("choose"))])
    sheet(f"3-narrow{ENDING}.png", "狭い窓: 「…」の板の中の Part を押した時", [("バーに入りきらない時も同じ小窓", narrow("mute"))])
    sheet(f"4-states{ENDING}.png", "小窓の状態", [("", grid([
        ("まだモデルが無い時: 使う方を選んで取得", "choose"), ("GPU メモリが足りない PC", "weak"), ("歌だけ", "voice"), ("カラオケ (歌を 0%)", "karaoke"),
        ("4 パート: 普通", "four"), ("ベースを M (ミュート): ベースだけ消える", "mute"),
        ("ベースを S (ソロ): ベースだけ鳴る", "solo"), ("ドラムとベースを S: 2 つだけ鳴る", "two"),
        ("M にマウスを重ねた時", "tip-m"), ("S にマウスを重ねた時 (ベースは M のまま)", "tip-s"),
        ("歌を M、ベースを S: S がある間はベースだけ", "mix"), ("歌だけの方でも同じ M・S", "voice-m"),
        ("オフ: ツマミの位置と M・S は残る", "off"), ("× で待つのをやめた時", "stopped"),
        ("10 分より長い時は、自動では準備しない", "long"), ("失敗した時", "failed")]))])
    sheet("5-waiting.png", "再生の前の準備 (ノーマライズと同じ板)", [
        ("Norm もオンで未測定なら、先に音量を測る", waiting("音量ノーマライズ中…", 62, "")), ("続けてパートに分ける", waiting("パートに分けています…", 38, "・残り 約 20 秒")),
        ("明るい映像の上", waiting("パートに分けています…", 38, "・残り 約 20 秒", True))], "板の文字だけを変えた見本です。下のバーは今の製品のままで、Part ボタンは描いていません。")
    for name, make, title in (("6-download.png", download, "モデルを取得する前の確認"), ("7-cache.png", cap, "残した音の上限 (環境設定)"), ("8-cache-manager.png", manager, "残した音の管理")):
        sheet(name, title, [("左: 暗い配色 / 右: 明るい配色", beside(make("dark"), make("light")))], "今の追加モデルの確認画面・キャッシュの設定と同じ形にした見本です。数は例です。")


if __name__ == "__main__":
    main()
