"""Opus 160 kbps for every separated part: size, difference and position. Numbers only, no sound is played.

  python measure.py <folder of G:/home/miv-stem-fission/results or audio>...   (see SONGS)

Times are printed by opuscheck too, but they count only when they come from the sub-PC (kit.py)."""
import json, os, struct, subprocess, sys
from pathlib import Path
import numpy as np

ROOT = Path(os.environ.get("MIV_STEM_ROOT", "G:/home/miv-stem-fission"))
EXE, TMP = ROOT / "opus-check/opuscheck.exe", ROOT / "tmp/opus"
SONGS = {"song1": ("audio/user-1", "results/user-1"), "song2": ("audio/user-2", "results/user-2"),
         "synthetic": ("audio/synthetic-3min", None)}


def read_wav(path):
    raw = Path(path).read_bytes()
    at, kind, bits, ch = 12, 0, 0, 0
    while True:
        name, size = raw[at:at + 4], struct.unpack("<I", raw[at + 4:at + 8])[0]
        if name == b"fmt ":
            kind, ch, rate, _, _, bits = struct.unpack("<HHIIHH", raw[at + 8:at + 24])
            assert (ch, rate) == (2, 44100), (ch, rate)
        if name == b"data":
            body = raw[at + 8:at + 8 + size]
            break
        at += 8 + size + size % 2
    if bits == 32:
        return np.frombuffer(body, "<f4").reshape(-1, 2).astype(np.float32)
    assert bits == 16
    return (np.frombuffer(body, "<i2").reshape(-1, 2) / 32768).astype(np.float32)


db = lambda x, ref: 20 * np.log10(max(np.sqrt(np.mean(np.square(x, dtype=np.float64))), 1e-12) / np.sqrt(np.mean(np.square(ref, dtype=np.float64))))


def lag(a, b, reach=64):
    """Whole samples by which b comes later than a, from the busiest 20 seconds, with a parabola for the fraction."""
    n = 960000
    k = max(range(0, max(len(a) - n, 1), 48000), key=lambda i: np.sum(np.square(a[i:i + n, 0], dtype=np.float64)))
    x, y = a[k:k + n].sum(1).astype(np.float64), b[k:k + n].sum(1).astype(np.float64)
    size = 1 << 21
    c = np.fft.irfft(np.conj(np.fft.rfft(x, size)) * np.fft.rfft(y, size), size)
    c = np.concatenate([c[-reach:], c[:reach + 1]])
    i = int(np.argmax(c))
    if not 0 < i < len(c) - 1:
        return float(i - reach)
    return i - reach + 0.5 * (c[i - 1] - c[i + 1]) / (c[i - 1] - 2 * c[i] + c[i + 1])


def one(name, wave):
    """Encodes, decodes. Returns encoder input (48 kHz), decoded, and what opuscheck said."""
    TMP.mkdir(parents=True, exist_ok=True)
    raw, opk, ref, out = (str(TMP / f"{name}.{e}") for e in ("f32", "opk", "48k", "out"))
    wave.astype("<f4").tofile(raw)
    info = json.loads(subprocess.run([EXE, "encode", raw, opk, ref], check=True, capture_output=True, text=True).stdout)
    subprocess.run([EXE, "decode", opk, out, "0", "99999999"], check=True)
    a = np.fromfile(ref, "<f4").reshape(-1, 2)
    b = np.fromfile(out, "<f4").reshape(-1, 2)[312:312 + len(a)]
    os.remove(raw), os.remove(ref), os.remove(out)
    assert len(a) == len(b), (len(a), len(b))
    return a, b, info


def convergence(name, whole, mix, packets):
    """Difference of a decoder that starts in the middle, for the first packet that would be heard."""
    out, opk = str(TMP / "seek.out"), str(TMP / f"{name}.opk")
    worst = {}
    for lead in (1, 2, 4, 8):
        values = []
        for at in np.linspace(200, packets - 200, 24).astype(int):
            subprocess.run([EXE, "decode", opk, out, str(at - lead), str(lead + 1)], check=True)
            got = np.fromfile(out, "<f4").reshape(-1, 2)[-960:]
            k = at * 960 - 312
            values.append(db(got - whole[k:k + 960], mix))
        worst[lead * 20] = round(max(values), 1)
    return worst


def report(song):
    audio, results = SONGS[song]
    mix = read_wav(ROOT / audio / "mix.wav")
    if results:
        load = lambda p: read_wav(ROOT / results / p)[:len(mix)]
        va = load("kim-short-overlap-bf16/vocals.wav")
        b3 = {k: load(f"short-overlap-bf16/{k}.wav") for k in ("vocals", "drums", "bass")}
    else:
        va = read_wav(ROOT / audio / "true-vocals.wav")
        b3 = {k: read_wav(ROOT / audio / f"true-{k}.wav") for k in ("vocals", "drums", "bass")}
    kinds = {"A": {"vocals": va, "rest": mix - va}, "B": {**b3, "other": mix - sum(b3.values())}}
    minutes = len(mix) / 44100 / 60
    print(f"== {song}, {minutes * 60:.0f} s")
    for kind, parts in kinds.items():
        done = {k: one(f"{song}-{kind}-{k}", w) for k, w in parts.items()}
        whole = sum(v[0] for v in done.values())
        size = sum(v[2]["bytes"] for v in done.values())
        print(f"{kind}: {size / minutes / 1e6:.2f} MB per minute, {size * 8 / minutes / 60 / 1000:.0f} kbps for {len(done)} parts")
        for k, (a, b, info) in done.items():
            print(f"  {k:7} {info['bytes'] * 8 / minutes / 60 / 1000:4.0f} kbps, difference {db(b - a, a):6.1f} dB of the part, {db(b - a, whole):6.1f} dB of the song, "
                  f"level {db(a, whole):6.1f} dB, peak {np.abs(a).max():.2f} -> {np.abs(b).max():.2f}, late by {lag(a, b):+.3f} samples")
        added = sum(v[1] for v in done.values())
        print(f"  all at 100% against the song: {db(added - whole, whole):.1f} dB, late by {lag(whole, added):+.3f} samples, level {db(added, whole):+.3f} dB, peak {np.abs(whole).max():.2f} -> {np.abs(added).max():.2f}")
        no = [k for k in done if k != "vocals"]
        want, got = sum(done[k][0] for k in no), sum(done[k][1] for k in no)
        print(f"  without vocals: {db(got - want, want):.1f} dB of what is heard, {db(got - want, whole):.1f} dB of the song")
        first = next(iter(done))
        print("  started in the middle, ms of lead -> worst difference to a run from the start (dB of the song):",
              convergence(f"{song}-{kind}-{first}", np.concatenate([np.zeros((0, 2), np.float32), done[first][1]]), whole, len(whole) // 960))


for s in sys.argv[1:] or SONGS:
    report(s)
