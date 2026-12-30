"""Listening page that shows where the melody gets lost: voice, pitch line, limited notes (backlog 1.1412). CPU only.

Every version is played with one and the same tone, whose overtones are measured on the organ recordings and whose
pitch can move freely, so that only the finding differs. Pictures of some passages are written beside it.
    python make_melody_page.py user-1:20,52,108,128 user-2:40,104,160,190
"""
import base64
import json
import subprocess
import sys
from pathlib import Path

import numpy as np
import torch
from torchaudio.functional import resample

import melody_line
import melody_notes
import sampled_instruments
import vocal_notes_data as data
import vocal_pitch
import vocal_to_notes as before
from common import AUDIO, RESULTS
from melody_line import STEP
from stem_fission import load_audio

OUT = Path(r"C:\home\mimageviewer\target\review-audio\1406\melody")
RATE = 44100
for folder in ("audio", "figures"):
    (OUT / folder).mkdir(parents=True, exist_ok=True)


def organ_overtones():
    """(keys, dB of overtones 1..12 for each key)."""
    keys, rows = [], []
    for key, r in sampled_instruments.recordings("organ").items():
        x = r["x"][r["rate"] : 5 * r["rate"]]
        s = np.abs(np.fft.rfft(x * np.hanning(len(x))))
        at = r["f"] * np.arange(1, 13) * len(x) / r["rate"]
        rows.append([s[int(a * .985) : int(a * 1.015) + 2].max() if a < 0.45 * len(x) else 1e-9 for a in at])
        keys.append(key)
    rows = np.array(rows)
    rows = np.sqrt(np.apply_along_axis(lambda c: np.convolve(np.pad(c**2, 2, "edge"), np.ones(5) / 5, "valid"), 0, rows))
    return np.array(keys, float), rows / np.sqrt((rows**2).sum(1, keepdims=True))


KEYS, TONE = organ_overtones()


def sing(key, gain, count):
    """One voice from its key (may be fractional; kept through silences) and gain per STEP."""
    t = np.arange(count) / RATE / STEP
    at = np.arange(len(key))
    f = 440 * 2 ** ((np.interp(t, at, key) - 69) / 12)
    phase = 2 * np.pi * np.cumsum(f) / RATE
    g, k = np.interp(t, at, gain), np.interp(t, at, key)
    out = np.zeros(count)
    for h in range(1, 13):
        out += np.interp(k, KEYS, TONE[:, h - 1]) * np.sin(h * phase) * (h * f < 15000)
    return out * g


def held(key):
    """Fills the gaps with the pitch to come, so that no voice slides in from elsewhere."""
    good = np.flatnonzero(~np.isnan(key))
    return key[good[np.minimum(np.searchsorted(good, np.arange(len(key))), len(good) - 1)]]


def play_line(note, level, count):
    voiced = ~np.isnan(note)
    even = np.convolve(np.pad(level, 6, "edge"), np.ones(13) / 13, "valid")
    usual = np.median(even[voiced])
    gain = 10 ** (np.clip(0.5 * (even - usual), -9, 4) / 20) * voiced
    return sing(held(note), np.convolve(np.pad(gain, 1), [.25, .5, .25], "valid"), count)


def play_notes(rows, tune, count):
    """rows (start, end, key, dB, struck). Notes that are not struck go on in the same voice."""
    frames, total = int(count / RATE / STEP) + 2, np.zeros(count)
    chains = []
    for row in rows:
        if len(row) > 4 and not row[4] and chains:
            chains[-1].append(row)
        else:
            chains.append([row])
    lanes = []  # voices that are free again can be used for the next chain
    for chain in chains:
        for lane in lanes:
            if lane[-1][-1][1] <= chain[0][0] + 1e-6:
                lane.append(chain)
                break
        else:
            lanes.append([chain])
    for lane in lanes:
        key, gain = np.full(frames, np.nan), np.zeros(frames)
        for chain in lane:
            first, last = int(round(chain[0][0] / STEP)), int(round(chain[-1][1] / STEP))
            for start, end, k, db, *_ in chain:
                a, b = int(round(start / STEP)), max(int(round(end / STEP)), int(round(start / STEP)) + 1)
                key[a:b], gain[a:b] = k + tune, 10 ** (db / 20)
            gain[first : first + 2] *= (0, 0.6)      # a new stroke is heard as one
            gain[max(first, last - 3) : last] *= np.linspace(0.8, 0.2, last - max(first, last - 3))
        total += sing(held(key), gain, count)
    return total


def room(x):
    rng = np.random.default_rng(1)
    tail = rng.standard_normal(int(0.9 * RATE)) * np.exp(-np.arange(int(0.9 * RATE)) / (0.16 * RATE))
    tail[: int(0.012 * RATE)] = 0
    size = 1 << int(np.ceil(np.log2(len(x) + len(tail))))
    wet = np.fft.irfft(np.fft.rfft(x, size) * np.fft.rfft(tail, size), size)[: len(x)]
    return x + 0.2 * wet * np.sqrt(np.mean(x**2) / (np.mean(wet**2) + 1e-12))


def loudness(x):
    parts = np.mean(x[: len(x) // 4410 * 4410].reshape(-1, 4410) ** 2, 1)
    return np.sqrt(parts[parts > 1e-3 * parts.max()].mean())


def embed(x, name):
    x = np.atleast_2d(x)
    flac = subprocess.run(["ffmpeg", "-v", "error", "-f", "f32le", "-ar", str(RATE), "-ac", str(len(x)), "-i", "-", "-c:a", "flac",
                           "-sample_fmt", "s16", "-compression_level", "8", "-f", "flac", "-"],
                          input=x.T.astype("<f4").tobytes(), capture_output=True, check=True).stdout
    file = f"audio/{name}.js"
    (OUT / file).write_text(f'window.PCM[{json.dumps(file)}]="{base64.b64encode(flac).decode()}";', encoding="ascii")
    return file


def figure(file, x22, begin, seconds, lines, notes, low=50, high=88, wide=2, tall=9):
    """The voice's spectrum (keys upwards, a mark per second) with lines (key per STEP, colour) and notes over it."""
    part = np.pad(x22, 1024)[int(begin * 22050) : int((begin + seconds) * 22050) + 2048]
    frames = np.lib.stride_tricks.sliding_window_view(part, 2048)[::220] * np.hanning(2048)
    keys = np.arange(low, high, 1 / tall)
    s = np.abs(np.fft.rfft(frames, 8192))[:, (440 * 2 ** ((keys - 69) / 12) * 8192 / 22050).round().astype(int)]
    s = 20 * np.log10(s + 1e-6)
    image = (np.clip((s - np.percentile(s, 99.7) + 50) / 50, 0, 1) ** 1.3 * 190).T[::-1]
    image = np.repeat(image[:, :, None].repeat(3, 2), wide, 1).astype(np.uint8)
    y = lambda k: int(np.clip((high - k) * tall, 4, len(image) - 5))
    for k in range(low, high):
        if k % 12 == 0:
            image[y(k)] = np.maximum(image[y(k)], 75)
    for k in range(int(seconds) + 1):
        image[-14:, min(int(k / STEP * wide), image.shape[1] - 1)] = 255
    for rows, colour in notes:
        for start, end, key, *_ in rows:
            if end > begin and start < begin + seconds:
                a, b = (int(np.clip((q - begin) / STEP * wide, 0, image.shape[1] - 2)) for q in (start, end))
                image[y(key) - 4 : y(key) + 5, a : a + 2] = colour
                image[[y(key) - 4, y(key) + 4], a:b] = colour
    for line, colour in lines:
        for i in range(int(begin / STEP), min(len(line), int((begin + seconds) / STEP))):
            c = int((i - begin / STEP) * wide)
            if not np.isnan(line[i]) and 0 <= c < image.shape[1] - 1:
                image[y(line[i]) - 1 : y(line[i]) + 1, c : c + wide] = colour
    subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", f"{image.shape[1]}x{len(image)}",
                    "-i", "-", str(OUT / file)], input=image.tobytes(), check=True)
    return file


YELLOW, RED, BLUE, GREEN = (255, 235, 0), (255, 70, 70), (90, 160, 255), (0, 255, 120)
songs = []
for argument in sys.argv[1:]:
    song, spots = argument.split(":")
    info = AUDIO / song / "info.json"
    label = json.loads(info.read_text(encoding="utf-8")).get("label", song) if info.exists() else song
    mix, rate = load_audio(AUDIO / song / "mix.wav")
    vocal, _ = load_audio(RESULTS / song / "medium-bf16" / "vocals.wav")
    assert rate == RATE
    mix, vocal = mix.expand(2, -1), vocal.expand(2, -1)
    count, seconds = mix.shape[1], mix.shape[1] / RATE
    down = lambda x, to: resample(torch.as_tensor(x), RATE, to).numpy()
    middle, sides = melody_line.middle_and_sides(vocal.numpy())
    whole = down(vocal.mean(0), melody_line.RATE).astype(float)
    tune = before.tuning((mix - vocal).mean(0).numpy(), RATE)

    line = melody_line.follow(down(middle, melody_line.RATE).astype(float))
    note = melody_notes.cleaned(line)
    calm = melody_notes.calmed(note)
    lead = melody_notes.melody(note, calm, line[2], tune)
    found, frames = data.find(down(vocal.mean(0), data.RATE), song)
    side_frames = data.find(down(sides, data.RATE), song + "-side")[1]["miv"]
    level = melody_line.strengths(whole)[1]
    second = melody_notes.harmony(side_frames, frames["miv"], level, lead)
    limit = {k: np.concatenate((lead, melody_notes.limited(second, k))) for k in (2, 3)}
    old_lead, old_second = before.convert(whole, frames, tune)
    old = np.column_stack((np.concatenate((old_lead, old_second)), np.ones(len(old_lead) + len(old_second))))
    old_f = vocal_pitch.follow(whole, heard=before.heard_keys(frames["miv"], len(whole) // vocal_pitch.HOP + 1))[0]
    old_line = np.where(old_f > 0, 69 + 12 * np.log2(np.maximum(old_f, 1) / 440), np.nan)
    raw = found["event"]
    peak = np.array([level[int(a / STEP) : int(b / STEP) + 1].max() for a, b in raw[:, :2]])
    raw = raw[peak > np.percentile(level[level > -90], 90) - 35]

    voice = loudness(vocal.mean(0).numpy())
    tracks = {"line": play_line(note, line[2], count), "calm": play_line(calm, line[2], count),
              "one": play_notes(lead, tune, count), "two": play_notes(limit[2], tune, count),
              "three": play_notes(limit[3], tune, count), "old": play_notes(old, tune, count)}
    # The melody is equally loud in all of them; harmonies come on top.
    alone = {"two": tracks["one"], "three": tracks["one"], "old": play_notes(np.column_stack((old_lead, np.ones(len(old_lead)))), tune, count)}
    tracks = {k: room(x) * 0.8 * voice / loudness(alone.get(k, x)) for k, x in tracks.items()}
    back = (mix - vocal).numpy()
    top = max(float(np.abs(x).max()) for x in (back, vocal.numpy(), mix.numpy(), *tracks.values()))
    scale = min(1.0, 0.98 / top)
    counts = {"raw": raw, "old": old, "one": lead, "two": limit[2], "three": limit[3]}
    counts = {k: melody_notes.count(n, seconds) for k, n in counts.items()}
    pictures = [{"at": s, "old": figure(f"figures/{song}-{s}-before.png", whole, s, 10, [(old_line, RED)], [(old_lead, YELLOW), (old_second, GREEN)]),
                 "new": figure(f"figures/{song}-{s}-now.png", whole, s, 10, [(note, BLUE), (calm, RED)], [(lead, YELLOW), (limit[3][len(lead):], GREEN)])}
                for s in map(int, spots.split(","))]
    songs.append({"label": label, "seconds": seconds, "counts": counts, "pictures": pictures,
                  "files": {"back": embed(back * scale, f"{song}-back"), "voice": embed(vocal.numpy() * scale, f"{song}-voice"),
                            **{k: embed(x * scale, f"{song}-{k}") for k, x in tracks.items()}}})
    print(song, f"scale {scale:.2f}, line {np.sum(~np.isnan(note)) * STEP:.0f} s, before {np.sum(~np.isnan(old_line)) * STEP:.0f} s")
    for k, c in counts.items():
        print(f"  {k:6} notes {c['notes']}, sounding {c['seconds']} s, at once 1/2/3/4+ {c['share']}, strokes per s {c['strokes']}, "
              f"with pitch changes {c['all']}")
page = (Path(__file__).parent / "melody_page_template.html").read_text(encoding="utf-8")
(OUT / "index.html").write_text(page.replace("/*SONGS*/[]", json.dumps(songs, ensure_ascii=False).replace("</", "<\\/")), encoding="utf-8")
print("wrote", OUT / "index.html")
