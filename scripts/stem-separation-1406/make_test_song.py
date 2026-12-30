"""Writes a self-made song with its true parts, so page and scripts can be tried without anyone's music.

    python make_test_song.py                                       24 s, for the processing checks
    python make_test_song.py --seconds 180 --name synthetic-3min   for timings on another PC
"""
import argparse
import math

import torch
from common import AUDIO, STEMS
from stem_fission.audio import save_wav

parser = argparse.ArgumentParser()
parser.add_argument("--seconds", type=int, default=24)
parser.add_argument("--name", default="synthetic")
args = parser.parse_args()
SR, BPM, SECONDS = 44100, 100, args.seconds
LONG = SECONDS > 24  # more instruments, and parts of the song without the voice
beat = 60 / BPM
n = SR * SECONDS
rng = torch.Generator().manual_seed(1406)


def add(track, start, sound):
    i = int(start * SR)
    if i < n:
        sound = sound[: n - i]
        track[i : i + len(sound)] += sound


def tone(freq, length, partials, decay):
    t = torch.arange(int(length * SR)) / SR
    wave = sum(a * torch.sin(2 * math.pi * freq * k * t) for k, a in partials)
    return wave * torch.exp(-t * decay) * (t / 0.005).clamp(max=1) * ((length - t) / 0.02).clamp(0, 1)


def noise(length, decay):
    t = torch.arange(int(length * SR)) / SR
    return torch.randn(len(t), generator=rng) * torch.exp(-t * decay)


drums, bass, vocals = torch.zeros(n), torch.zeros(n), torch.zeros(n)
left, right = torch.zeros(n), torch.zeros(n)
roots = [55.0, 43.65, 65.41, 49.0]  # A F C G
melody = [440, 494, 523, 494, 440, 392, 440, 330]
for b in range(int(SECONDS / beat)):
    at, root = b * beat, roots[(b // 4) % 4]
    t = torch.arange(int(0.25 * SR)) / SR
    if b % 2 == 0:
        add(drums, at, 0.7 * torch.sin(2 * math.pi * (45 * t + 8 * (1 - torch.exp(-t * 30)))) * torch.exp(-t * 14))
    else:
        add(drums, at, 0.25 * noise(0.2, 22) + 0.2 * tone(190, 0.2, [(1, 1)], 25))
    for h in range(2):
        hat = noise(0.05, 90)
        add(drums, at + h * beat / 2, 0.12 * (hat - torch.roll(hat, 1)))
        add(bass, at + h * beat / 2, 0.3 * tone(root, beat / 2, [(1, 1), (2, 0.4), (3, 0.2)], 3))
    if b % 4 == 0:
        for j, ratio in enumerate((4, 5, 6)):
            chord = 0.07 * tone(root * ratio, 4 * beat, [(1, 1), (2, 0.5), (3, 0.3), (4, 0.2)], 0.7)
            add(left, at, chord * (0.4 + 0.3 * j))
            add(right, at, chord * (1.0 - 0.3 * j))
    if LONG and b % 32 >= 8:  # a plucked arpeggio and a soft pad
        for h in range(4):
            pluck = tone(root * (8, 10, 12, 16)[(b + h) % 4], beat, [(k, 1 / k) for k in range(1, 9)], 9)
            add(left if h % 2 else right, at + h * beat / 4, 0.06 * pluck)
        if b % 4 == 0:
            for k, side in ((1.003, left), (0.997, right)):
                add(side, at, 0.04 * tone(root * 6 * k, 4 * beat, [(1, 1), (3, 0.3), (5, 0.1)], 0.1))
    if b >= 8 and not (LONG and b % 64 >= 48):  # a buzzy source through moving "ah / oh" resonances
        f0, length = melody[b % 8] / 2, 0.9 * beat
        t = torch.arange(int(length * SR)) / SR
        phase = 2 * math.pi * torch.cumsum(f0 * (1 + 0.012 * torch.sin(2 * math.pi * 5.5 * t)), 0) / SR
        voice = torch.zeros_like(t)
        f1, f2 = ((750, 1200), (450, 850))[b % 2]
        for k in range(1, int(5000 / f0)):
            f = k * f0
            gain = sum(a / (1 + ((f - c) / w) ** 2) for c, w, a in ((f1, 90, 1), (f2, 110, 0.6), (2700, 180, 0.25)))
            voice += gain * torch.sin(k * phase)
        add(vocals, at, 0.12 * voice * (t / 0.04).clamp(max=1) * ((length - t) / 0.06).clamp(0, 1))

parts = {"vocals": vocals.expand(2, -1), "drums": drums.expand(2, -1), "bass": bass.expand(2, -1),
         "other": torch.stack((left, right))}
scale = 0.8 / sum(parts.values()).abs().max()
folder = AUDIO / args.name
folder.mkdir(parents=True, exist_ok=True)
for name in STEMS:
    save_wav(folder / f"true-{name}.wav", parts[name] * scale, SR)
save_wav(folder / "mix.wav", sum(parts.values()) * scale, SR)
print("wrote", folder)
