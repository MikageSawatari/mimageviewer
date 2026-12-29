"""Made-up singing with known notes, and the note finders to compare (backlog 1.1412).

    python vocal_notes_data.py            all finders on the made-up singing, against its notes
Notes are arrays of rows (start s, end s, MIDI note, level dB).
"""
import csv
import subprocess
import sys

import numpy as np

import common
from vocal_pitch import load

ROOT = common.ROOT / "notes"
RATE = 48000


def singing(seconds=60, seed=3):
    """Two voices with scoops, falls, vibrato, repeated syllables, breaths and some speech without a pitch.

    Returns (audio at 48 kHz, notes of the melody, notes of the harmony, [(start, end)] of the speech)."""
    rng = np.random.default_rng(seed)
    n = seconds * RATE
    time = np.arange(n) / RATE
    vowel = 480 + 260 * np.sin(2 * np.pi * 0.8 * time + 1)

    def voice(notes, gain, tune):
        pitch, on = np.zeros(n), np.zeros(n)
        for start, end, midi, scoop, fall, vibrato, attack in notes:
            i, j = int(start * RATE), int(end * RATE)
            t = np.arange(j - i) / RATE
            length = end - start
            glide = -scoop * np.clip(1 - t / 0.13, 0, 1) ** 1.3
            glide -= fall * np.clip((t - (length - 0.12)) / 0.12, 0, 1)
            pitch[i:j] = midi + tune + glide + vibrato * np.sin(2 * np.pi * 5.7 * t) * np.clip((t - 0.2) / 0.2, 0, 1)
            on[i:j] = np.minimum(1, np.minimum(t / attack, (length - t) / 0.04)) * (0.6 + 0.4 * np.clip(t / 0.15, 0, 1))
        f = 440 * 2 ** ((pitch - 69) / 12)
        phase = 2 * np.pi * np.cumsum(np.where(on > 0, f, 0)) / RATE
        out = np.zeros(n)
        for k in range(1, 45):
            h = k * f
            shape = sum(a / (1 + ((h - c) / w) ** 2) for c, w, a in ((vowel, 100, 1), (2.3 * vowel, 140, .5), (2900, 220, .2)))
            out += (shape + 0.03 / k) * np.sin(k * phase + k * k * 0.3) * (h < 12000) * (on > 0)
        return out * on * gain

    scale = [0, 2, 4, 5, 7, 9, 11]
    allowed = [o * 12 + s for o in range(3, 7) for s in scale if 52 <= o * 12 + s <= 77]
    melody, harmony, speech = [], [], []
    at, where = 0.5, 9
    while at < seconds - 3:
        if 38 < at < 46:  # speech
            speech.append((at, at + 6))
            at += 7
            continue
        for _ in range(rng.integers(4, 9)):
            where = int(np.clip(where + rng.choice([-3, -2, -1, -1, 0, 0, 1, 1, 2, 3]), 0, len(allowed) - 3))
            length = float(rng.choice([0.16, 0.25, 0.25, 0.4, 0.8, 1.6]))
            row = [at, at + length, allowed[where], rng.choice([0, 0, 1.5, 3]) * (length > 0.2), rng.choice([0, 0, 0, 3]) * (length > 0.2),
                   0.7 if length > 0.7 else 0, rng.choice([0.01, 0.03])]
            melody.append(row)
            if 18 < at < 34:
                harmony.append([at + 0.015, at + length, allowed[where + 2], row[3], 0, row[5], 0.03])
            at += length + float(rng.choice([0.0, 0.04, 0.08]))
        at += float(rng.choice([0.3, 0.7]))
    melody, harmony = ([v for v in part if v[1] < seconds - 0.2] for part in (melody, harmony))
    audio = voice(melody, 0.16, 0.18) + voice(harmony, 0.07, 0.18)  # 18 cents sharp, as a whole song can be
    noise = rng.standard_normal(n)
    for start, *_ in melody:  # consonants, and breaths before the longer pauses end
        i = int((start - 0.03) * RATE)
        audio[i : i + 1700] += 0.03 * noise[i : i + 1700] * np.hanning(1700)
    for start, end in speech:
        i, j = int(start * RATE), int(end * RATE)
        t = time[i:j] - start
        f = 130 + 45 * np.sin(2 * np.pi * 1.9 * t) + 25 * np.sin(2 * np.pi * 3.7 * t + 1)
        syllable = np.clip(np.sin(2 * np.pi * 4.6 * t) * 2, 0, 1)
        phase = 2 * np.pi * np.cumsum(f) / RATE
        part = sum(np.sin(k * phase) / (1 + ((k * f - vowel[i:j]) / 160) ** 2) for k in range(1, 40))
        audio[i:j] += 0.12 * syllable * part + 0.02 * (1 - syllable) * noise[i:j]
    audio += 0.0015 * noise
    rows = lambda v: np.array([(s, e, m, 0.0) for s, e, m, *_ in v]).reshape(-1, 4)
    return audio.astype(np.float32), rows(melody), rows(harmony), speech


def read_events(path):
    """Note on/off lines to rows. A new start on the same note ends the one before."""
    notes, playing = [], {}
    for kind, midi, level, at in csv.reader(open(path)):
        midi, level, at = int(midi), float(level), float(at)
        if midi in playing:
            start, loud = playing.pop(midi)
            if at > start:
                notes.append((start, at, midi, loud))
        if kind == "on":
            playing[midi] = (at, level)
    return np.array(sorted(notes)).reshape(-1, 4)


def from_presence(p, step=0.02, on=0.5, off=0.35, hold=0.05, shortest=0.04):
    """mIV's keyboard colours have no starts: a note is a run of the probability of one key."""
    notes = []
    for k in range(p.shape[1]):
        start, last = None, None
        for t in range(len(p) + 10):
            v = p[t, k] if t < len(p) else 0
            if start is None:
                if v >= on:
                    start = last = t
            elif v >= off:
                last = t
            elif (t - last) * step > hold:
                if (last + 1 - start) * step >= shortest:
                    notes.append((start * step, (last + 1) * step, k + 21, 0.0))
                start = None
    return np.array(sorted(notes)).reshape(-1, 4)


def find(audio, name):
    """Runs the finders on mono audio at 48 kHz. Returns {finder: notes} and {finder: (times, probabilities, levels)}."""
    base = ROOT / "out" / name
    audio.astype(np.float32).tofile(f"{base}.pcm")
    subprocess.run([ROOT / "cpp/note_probe.exe", f"{base}.pcm", base], check=True, stdout=subprocess.DEVNULL)
    subprocess.run([ROOT / "harmnet/target/release/harmnet-probe.exe", f"{base}.pcm", f"{base}-miv.f32"], check=True)
    notes, frames = {}, {}
    for kind in ("classic", "event"):
        notes[kind] = read_events(f"{base}-{kind}.csv")
        raw = np.fromfile(f"{base}-{kind}.f32", np.float32).reshape(-1, 265)
        frames[kind] = (raw[:, 0], raw[:, 1:89], raw[:, 89:177], raw[:, 177:])
    raw = np.fromfile(f"{base}-miv.f32", np.float32).reshape(-1, 2, 88)
    late = np.concatenate((raw[8:, 1], np.zeros((8, 88), np.float32)))  # the head that looks 8 frames back
    frames["miv"] = (np.arange(len(late)) * 0.02 + 0.01, late, None, None)
    notes["miv"] = from_presence(late)
    return notes, frames


def score(found, truth, speech, near=0.12):
    """Share of true notes found (start and pitch), share of found notes that are true, notes per second of speech."""
    inside = np.array([any(s <= a < e for s, e in speech) for a in found[:, 0]], bool) if len(found) else np.zeros(0, bool)
    used, hits = set(), 0
    for start, end, midi, _ in truth:
        ok = [i for i in np.flatnonzero((found[:, 2] == midi) & (np.abs(found[:, 0] - start) <= near)) if i not in used]
        if ok:
            used.add(min(ok, key=lambda i: abs(found[i, 0] - start)))
            hits += 1
    sung = found[~inside]
    lengths = sum(e - s for s, e in speech) or 1
    return hits / max(len(truth), 1), len(used) / max(len(sung), 1), len(sung), inside.sum() / lengths


if __name__ == "__main__":
    audio, melody, harmony, speech = singing()
    notes, _ = find(audio, "singing")
    truth = np.concatenate((melody, harmony))
    print(f"melody {len(melody)} notes, harmony {len(harmony)}, speech {speech}")
    for kind, found in notes.items():
        every, right, count, talk = score(found, truth, speech)
        lead, *_ = score(found, melody, speech)
        second, *_ = score(found, harmony, speech)
        short = np.mean(found[:, 1] - found[:, 0] < 0.1)
        print(f"{kind:8} found: melody {lead:.0%}, harmony {second:.0%}; of {count} notes {right:.0%} are true, "
              f"{short:.0%} shorter than 0.1 s; {talk:.1f} notes per second of speech")
