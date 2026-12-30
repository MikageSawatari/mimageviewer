"""Builds the listening page for the vocal played by an instrument (backlog 1.1412). CPU only.

Flute, violin, organ and harp are the CC0 recordings of sampled_instruments.py; the music box is computed here.
    python make_notes_page.py --songs user-1 user-2
"""
import argparse
import base64
import json
import subprocess
from pathlib import Path

import numpy as np
from torchaudio.functional import resample

import common
import sampled_instruments
import vocal_notes_data as data
import vocal_pitch
import vocal_to_notes as tidy
from common import AUDIO, RESULTS
from stem_fission import load_audio

parser = argparse.ArgumentParser()
parser.add_argument("--out", type=Path, default=Path(r"C:\home\mimageviewer\target\review-audio\1406\notes"))
parser.add_argument("--songs", nargs="+", required=True)
parser.add_argument("--setting", default="medium-bf16")
args = parser.parse_args()
RATE = 44100
(args.out / "audio").mkdir(parents=True, exist_ok=True)


def music_box(f, seconds, rng):
    """A plucked steel tooth: a clamped bar's own tones (1 : 6.27 : 17.5), each dying away on its own."""
    f = 2 * f  # an octave up, where music boxes play
    length = min(max(seconds + 0.5, 1.0), 3.5)
    t = np.arange(int(length * RATE)) / RATE
    hold = 1.6 * (880 / f) ** 0.5
    x = np.exp(-t / hold) * np.sin(2 * np.pi * f * t) + 0.35 * np.exp(-t / (hold * .6)) * np.sin(2 * np.pi * 2 * f * t + 1)
    for h, a, d in ((6.267, .22, .12), (17.55, .06, .03)):
        if f * h < 18000:
            x += a * np.exp(-t / d) * np.sin(2 * np.pi * f * h * t)
    x[:400] += 0.1 * rng.standard_normal(400) * np.exp(-np.arange(400) / 60)
    return x * np.minimum(1, t / 0.001) * np.clip((length - t) / 0.25, 0, 1) * (440 / f) ** 0.25


# name on the page, sound, lowest key it can play
INSTRUMENTS = {**{k: (label, sampled_instruments.sound(k), min(r["low"] for r in sampled_instruments.recordings(k).values()))
                  for k, label in (("flute", "フルート"), ("violin", "ヴァイオリン"), ("organ", "オルガン"), ("harp", "ハープ"))},
               "musicbox": ("オルゴール", music_box, 0)}


def reach(notes, low, up):
    """Raises the line by whole octaves, and any note still below the instrument's lowest key by itself."""
    key = notes[:, 2] + up
    return np.column_stack((notes[:, :2], key + 12 * np.ceil(np.maximum(0, low - key) / 12), notes[:, 3]))


def play(notes, sound, tune, count):
    rng = np.random.default_rng(1)
    out = np.zeros(count + 5 * RATE)
    for start, end, midi, db in notes:
        x = sound(440 * 2 ** ((midi + tune - 69) / 12), end - start, rng) * 10 ** (db / 20)
        i = max(0, int(start * RATE))
        out[i : i + len(x)] += x[: len(out) - i]
    room = rng.standard_normal(int(0.9 * RATE)) * np.exp(-np.arange(int(0.9 * RATE)) / (0.16 * RATE))
    room[: int(0.012 * RATE)] = 0
    size = 1 << int(np.ceil(np.log2(len(out) + len(room))))
    wet = np.fft.irfft(np.fft.rfft(out, size) * np.fft.rfft(room, size), size)[: len(out)]
    return (out + 0.25 * wet * np.sqrt(np.mean(out**2) / (np.mean(wet**2) + 1e-12)))[:count]


def loudness(x):
    """Level of the parts that sound, so that pauses do not count."""
    parts = np.mean(x[: len(x) // 4410 * 4410].reshape(-1, 4410) ** 2, 1)
    loud = parts[parts > 1e-3 * parts.max()]
    return np.sqrt(loud.mean())


def embed(x, name):
    x = np.atleast_2d(x)
    flac = subprocess.run(["ffmpeg", "-v", "error", "-f", "f32le", "-ar", str(RATE), "-ac", str(len(x)), "-i", "-", "-c:a", "flac",
                           "-sample_fmt", "s16", "-compression_level", "8", "-f", "flac", "-"],
                          input=x.T.astype("<f4").tobytes(), capture_output=True, check=True).stdout
    file = f"audio/{name}.js"
    (args.out / file).write_text(f'window.PCM[{json.dumps(file)}]="{base64.b64encode(flac).decode()}";', encoding="ascii")
    return file


def as_player(notes):
    """The loudness the SoundFont Note Player gives: -60..-10 dB become velocity 1..127, squared as instruments do."""
    v = np.clip(1 + 126 * (notes[:, 3] + 60) / 50, 1, 127)
    return np.column_stack((notes[:, :3], 40 * np.log10(v / 127)))


def audible(notes, x):
    """Leaves out notes found in the faint remains between the sung parts: 35 dB or more below the usual voice."""
    x = np.asarray(x)
    level = np.sqrt([np.mean(x[int(a * RATE) : max(int(b * RATE), int(a * RATE) + 441)] ** 2) + 1e-12 for a, b in notes[:, :2]])
    return notes[level > loudness(x) * 10 ** (-35 / 20)]


def places(raw, lead, second, line, seconds):
    """Where to listen: 10 s windows with the most slides, harmony, and voice without a melody."""
    f, _, level = line
    note = np.where(f > 0, 69 + 12 * np.log2(np.maximum(f, 1) / 440), np.nan)
    at = np.arange(len(f)) * tidy.STEP
    loud = level > np.percentile(level[level > -70], 80) - 15
    slides = []
    for start, end, midi, _ in lead:
        i = int(start / tidy.STEP)
        p = note[i : i + 22] - midi
        if np.nansum(np.abs(p[:15]) > 0.9) >= 4 and end - start > 0.2:
            slides.append(start)
    sung = np.array([loud[(at >= w) & (at < w + 8)].mean() for w in np.arange(0, seconds - 5, 2.0)])
    window = np.arange(0, seconds - 5, 2.0)[sung > 0.15]
    inside = lambda a, w: ((a >= w) & (a < w + 8))
    extra = lambda w: inside(raw[:, 0], w).sum() - inside(lead[:, 0], w).sum() - inside(second[:, 0], w).sum()
    values = {
        "しゃくり": [inside(np.array(slides or [-1.0]), w).sum() + 0.1 * extra(w) for w in window],
        "ハモリ": [np.sum((second[:, 1] - second[:, 0])[inside(second[:, 0], w)]) if len(second) else 0 for w in window],
        "早口・語りなど、整えると音符が減る所": [
            loud[inside(at, w)].mean() * 8 - np.sum((lead[:, 1] - lead[:, 0])[inside(lead[:, 0], w)]) + 0.1 * extra(w) for w in window]}
    found = {}
    for name, v in values.items():
        v, picks = np.array(v, float), []
        while len(picks) < 4 and v.max() > 0.5:
            picks.append(float(window[v.argmax()]))
            v[np.abs(window - picks[-1]) < 10] = 0
        found[name] = sorted(picks)
    return found, len(slides)


songs = []
for song in args.songs:
    info = AUDIO / song / "info.json"
    label = json.loads(info.read_text(encoding="utf-8")).get("label", song) if info.exists() else song
    mix, rate = load_audio(AUDIO / song / "mix.wav")
    vocal, _ = load_audio(RESULTS / song / args.setting / "vocals.wav")
    mix, vocal = mix.expand(2, -1), vocal.expand(2, -1)
    back = mix - vocal
    mono = vocal.mean(0)
    raw, frames = data.find(resample(mono, rate, data.RATE).numpy(), song)
    raw = {**raw, "event": audible(raw["event"], mono.numpy())}
    assert rate == RATE
    tune = tidy.tuning(back.mean(0).numpy(), rate)
    x22 = resample(mono, rate, vocal_pitch.RATE).numpy().astype(np.float64)
    lead, second = tidy.convert(x22, frames, tune)
    quick, quick_second = tidy.convert(x22, frames, tune, light=True)
    line = vocal_pitch.follow(x22, heard=tidy.heard_keys(frames["miv"], len(x22) // vocal_pitch.HOP + 1))
    spots, slides = places(raw["event"], lead, second, line, len(mono) / rate)
    sets = {"raw": ("整えない", as_player(raw["event"]), None), "light": ("軽く整えた", quick, quick_second),
            "tidy": ("しっかり整えた", lead, second)}
    tracks, peak = {}, float(max(mix.abs().max(), back.abs().max()))
    voice = loudness(mono.numpy())
    raised = {}
    for key, (_, sound, low) in INSTRUMENTS.items():
        up = raised[key] = 12 if np.mean(lead[:, 2] < low) > 0.05 else 0  # the same for every version
        for name, (_, notes, more) in sets.items():
            x = play(reach(notes, low, up), sound, tune, len(mono))
            scale = 0.8 * voice / loudness(x)
            tracks[f"{name}-{key}"] = x * scale
            if more is not None:
                tracks[f"{name}-{key}-harmony"] = play(reach(more, low, up), sound, tune, len(mono)) * scale
    peak = max(peak, *(float(np.abs(x).max()) for x in tracks.values()))
    down = min(1.0, 0.98 / peak)
    entry = {"label": label, "seconds": len(mono) / rate, "spots": spots, "tune": round(tune * 100), "raised": raised,
             "counts": {k: [len(n), 0 if m is None else len(m), float(np.mean(n[:, 1] - n[:, 0] < 0.1))] for k, (_, n, m) in sets.items()},
             "files": {"mix": embed(mix.numpy() * down, f"{song}-mix"), "back": embed(back.numpy() * down, f"{song}-back"),
                       **{k: embed(x * down, f"{song}-{k}") for k, x in tracks.items()}}}
    songs.append(entry)
    print(song, f"tuning {tune * 100:.0f} cents, {slides} slides, x{down:.2f}", {k: v for k, v in entry["counts"].items()}, raised, spots)
page = (Path(__file__).parent / "notes_page_template.html").read_text(encoding="utf-8")
buttons = "".join(f'<button data-inst="{k}">{v[0]}</button>' for k, v in INSTRUMENTS.items())
assert page.count("<!--INSTRUMENTS-->") == 1
page = page.replace("<!--INSTRUMENTS-->", buttons).replace("/*SONGS*/[]", json.dumps(songs, ensure_ascii=False).replace("</", "<\\/"))
(args.out / "index.html").write_text(page, encoding="utf-8")
print("wrote", args.out / "index.html")
