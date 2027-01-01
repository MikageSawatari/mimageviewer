"""Plays notes with the fetched VSCO 2 CE recordings (CC0). Only reads the WAV files and the key maps.

    python sampled_instruments.py      lists each recording: named key, measured pitch, start, length
"""
import re
import wave
from functools import lru_cache

import numpy as np

import common

ROOT = common.ROOT / "samples" / "vsco2-ce"
RATE = 44100
# Key map, and the recording's loudness layer to use: notes stay within 3 dB, so one layer is enough.
MAPS = {"flute": ("FluteSusNV.sfz", r"_v1_"), "violin": ("SViolinVib.sfz", r"_f\.wav"),
        "organ": ("OrganQuiet.sfz", ""), "harp": ("Harp.sfz", "")}
# Slow beginnings are skipped up to this share of the usual level, so that notes are heard on time.
START = {"flute": 0.45, "violin": 0.55, "organ": 0.6, "harp": 0.03}
RELEASE = {"flute": 0.12, "violin": 0.18, "organ": 0.10, "harp": 0.9}


def read_wav(path):
    with wave.open(str(path), "rb") as w:
        channels, width, rate, count = w.getnchannels(), w.getsampwidth(), w.getframerate(), w.getnframes()
        assert channels in (1, 2) and width in (2, 3) and 8000 <= rate <= 192000 and count < 60 * rate, path
        raw = np.frombuffer(w.readframes(count), np.uint8).reshape(-1, width)
    top = np.zeros((len(raw), 4), np.uint8)
    top[:, 4 - width:] = raw
    return top.reshape(-1).view("<i4").reshape(-1, channels).mean(1) / 2**31, rate


def pitch(x, rate, about):
    """Measured frequency near `about` Hz, from the strongest agreement of the first overtones."""
    size = 1 << 17
    s = np.abs(np.fft.rfft(x[: size] * np.hanning(min(len(x), size)), size))
    cents = np.arange(-180, 181, 2)
    total = np.zeros(len(cents))
    for h in range(1, 6):
        at = about * h * 2 ** (cents / 1200) * size / rate
        if at.max() < len(s) - 2:
            v = np.interp(at, np.arange(len(s)), s)
            total += v / (s[int(at.min()) : int(at.max()) + 2].max() + 1e-12) * (v.max() / s.max()) ** 0.5
    return about * 2 ** (cents[total.argmax()] / 1200), int(cents[total.argmax()])


@lru_cache(None)
def recordings(name):
    file, layer = MAPS[name]
    text = re.sub(r"//.*", "", (ROOT / file).read_text(encoding="utf-8", errors="replace"))
    folder = ROOT / re.search(r"default_path=(.+)", text)[1].strip().replace("\\", "/")
    out = {}
    for part in text.split("<region>")[1:]:
        sample = re.search(r"sample=(.+)", part)[1].strip()
        path = (folder / sample).resolve()
        assert path.is_relative_to(ROOT.resolve()), sample
        low, high, key = (int(re.search(rf"\b{k}=(\d+)", part)[1]) for k in ("lokey", "hikey", "pitch_keycenter"))
        if not re.search(layer, sample) or not path.exists() or key in out:
            continue
        x, rate = read_wav(path)
        loud = np.sqrt(np.convolve(x**2, np.ones(256) / 256, "same"))
        usual = loud.max() if name == "harp" else np.median(loud[rate // 10 : rate][loud[rate // 10 : rate] > 0.2 * loud.max()])
        start = max(0, int(np.flatnonzero(loud > START[name] * usual)[0]) - 128)
        full = int(np.flatnonzero(loud > 0.7 * usual)[0])
        x = x[start:]
        about = 440 * 2 ** ((key - 69) / 12)
        f, off = pitch(x[: int(1.2 * rate)], rate, about)
        # Notes last well under a second, so that part counts. Harp strings die away: halfway between blow and tone.
        strength = np.sqrt(np.mean(x[: int(0.5 * rate)] ** 2))
        if name == "harp":
            strength = np.sqrt(strength * loud.max())
        out[key] = {"file": sample, "low": low, "high": high, "x": x / strength, "rate": rate, "f": f, "off": off,
                    "cut": start / rate, "rise": (full - start) / rate}
    return dict(sorted(out.items()))


def sound(name):
    def note(f, seconds, rng):
        table = recordings(name)
        midi = 69 + 12 * np.log2(f / 440)
        r = table[min(table, key=lambda k: abs(k - midi))]
        step = f / r["f"] * r["rate"] / RATE
        length = seconds + RELEASE[name]
        at = np.arange(int(length * RATE)) * step
        x = r["x"]
        y = np.interp(at, np.arange(len(x)), x, right=0)  # the recordings last longer than the notes
        t = np.arange(len(y)) / RATE
        y *= np.minimum(1, t / 0.008) * np.cos(np.clip((t - seconds) / RELEASE[name], 0, 1) * np.pi / 2) ** 2
        return y

    return note


if __name__ == "__main__":
    for name in MAPS:
        print("==", name)
        for key, r in recordings(name).items():
            s = np.abs(np.fft.rfft(r["x"][: 2 * r["rate"]] * np.hanning(len(r["x"][: 2 * r["rate"]])), 2 * r["rate"]))
            near = lambda f: 20 * np.log10(s[int(2 * f * 0.97) : int(2 * f * 1.03) + 2].max() / s.max())
            print(f"  key {key} ({r['low']}-{r['high']}) {r['file']:32} pitch {r['off']:+4d} cents, cut {r['cut']:.2f} s, "
                  f"full after {r['rise']:.2f} s, {len(r['x']) / r['rate']:.1f} s; dB at f/2, f, 2f, 3f: "
                  + " ".join(f"{near(r['f'] * h):.0f}" for h in (0.5, 1, 2, 3)))
