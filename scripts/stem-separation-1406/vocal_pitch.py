"""Follows the pitch of a separated vocal over a whole song (backlog 1.1412). No learned model, NumPy only.

The normalized square difference and its key maxima follow McLeod and Wyvill (2005), as EffeTune's Pitch Meter does.
Because the whole song is known, the choice between the maxima (the octave, voiced or not) is not made frame by frame
but by the cheapest path through the song.

    python vocal_pitch.py check                       a made-up voice whose pitch is known
    python vocal_pitch.py compare <a.wav> <b.wav>     two separations of the same song: do they agree?
"""
import sys

import numpy as np

RATE, HOP, WINDOW = 22050, 220, 1024  # 9.977 ms steps, 46 ms windows
LOW, HIGH = 70.0, 1200.0
CANDIDATES = 18      # as many multiples as fit between LOW and HIGH: a high note has them all
UNVOICED = 0.45      # what a frame without pitch costs, against 1 - clarity of the best maximum
SWITCH = 0.35        # starting or ending a note
UNHEARD = 0.35       # for a pitch the note network does not hear, if one is given
JUMP = 0.12          # per semitone between neighbouring frames, beyond the first
MULTIPLE = 0.25      # a period when a shorter one fits nearly as well: any multiple of the true period does
NEARLY = 0.94        # what "nearly as well" means, as a share of the clarity


def load(path):
    from stem_fission import load_audio
    from torchaudio.functional import resample
    x, rate = load_audio(path)
    return resample(x.mean(0), rate, RATE).numpy().astype(np.float64)


def candidates(x):
    """Per frame: periods' frequencies and clarities [frames, CANDIDATES], level in dB [frames]."""
    x = np.pad(x, WINDOW // 2)
    count = (len(x) - WINDOW) // HOP + 1
    frequency, clarity, level = np.zeros((count, CANDIDATES)), np.zeros((count, CANDIDATES)), np.full(count, -120.0)
    shortest, longest = int(RATE / HIGH), min(int(np.ceil(RATE / LOW)) + 1, WINDOW * 2 // 3)
    view = np.lib.stride_tricks.sliding_window_view(x, WINDOW)[::HOP]
    for begin in range(0, count, 1000):
        frames = view[begin : begin + 1000]
        square = np.cumsum(np.pad(frames**2, ((0, 0), (1, 0))), 1)
        energy = square[:, -1:]
        level[begin : begin + len(frames)] = 10 * np.log10(energy[:, 0] / WINDOW + 1e-12)
        spectrum = np.fft.rfft(frames, 2 * WINDOW)
        lags = np.arange(longest + 2)
        r = np.fft.irfft(np.abs(spectrum) ** 2, 2 * WINDOW)[:, : longest + 2]
        nsdf = 2 * r / np.maximum(square[:, WINDOW - lags] + energy - square[:, lags], 1e-12)
        middle = nsdf[:, 1:-1]
        peak = (middle > nsdf[:, :-2]) & (middle >= nsdf[:, 2:]) & (middle > 0.3)
        peak[:, : shortest - 1] = False
        # Maxima before the first zero crossing belong to lag 0.
        peak &= np.cumsum(nsdf[:, 1:-1] <= 0, 1) > 0
        score = np.where(peak, middle, 0)
        order = np.argsort(-score, 1)[:, :CANDIDATES]
        a, b, c = (np.take_along_axis(nsdf, order + k, 1) for k in (0, 1, 2))
        curve = a - 2 * b + c
        shift = np.where(curve < -1e-12, np.clip(0.5 * (a - c) / np.where(curve < -1e-12, curve, 1), -0.5, 0.5), 0)
        chosen = np.take_along_axis(score, order, 1)
        # The height of the maximum between the samples matters for short periods.
        clarity[begin : begin + len(frames)] = np.where(chosen > 0, np.clip(b - 0.25 * (a - c) * shift, 0, 1), 0)
        frequency[begin : begin + len(frames)] = np.where(chosen > 0, RATE / (order + 1 + shift), 0)
    return frequency, clarity, level


def follow(x, floor_db=-35.0, heard=None):
    """Maps mono audio at RATE to (frequency, 0 = no pitch; clarity; level in dB), one value per HOP.

    heard: how sure a note network is of each key, [frames, 128]. Two voices together have a common period far below
    both; it is no key the network hears."""
    frequency, clarity, level = candidates(x)
    loud = np.percentile(level[level > -70], 90) if (level > -70).any() else 0.0
    note = 12 * np.log2(np.maximum(frequency, 1) / 440)
    shorter = (frequency[:, None, :] > 1.3 * frequency[:, :, None]) & (clarity[:, None, :] > NEARLY * clarity[:, :, None])
    local = np.where(frequency > 0, 1 - clarity + MULTIPLE * shorter.any(2), 9.0)
    local[level < loud + floor_db] = 9.0  # what is left of the band between the lines
    if heard is not None:
        key = np.clip(np.round(note + 69), 0, 127).astype(int)
        row = np.minimum(np.arange(len(local)), len(heard) - 1)[:, None]
        local += UNHEARD * (1 - np.where(frequency > 0, heard[row, key], 0))
    local = np.concatenate((local, np.full((len(local), 1), UNVOICED)), 1)
    cost, back = local[0].copy(), np.zeros(local.shape, int)
    for t in range(1, len(local)):
        step = np.full((CANDIDATES + 1, CANDIDATES + 1), SWITCH)
        step[:-1, :-1] = JUMP * np.maximum(np.abs(note[t - 1][:, None] - note[t][None]) - 1, 0)
        step[-1, -1] = 0
        total = cost[:, None] + np.minimum(step, 2 * SWITCH)  # a jump costs at most an end and a new start
        back[t] = total.argmin(0)
        cost = total.min(0) + local[t]
    path = np.zeros(len(local), int)
    path[-1] = cost.argmin()
    for t in range(len(local) - 1, 0, -1):
        path[t - 1] = back[t][path[t]]
    voiced = path < CANDIDATES
    pick = np.minimum(path, CANDIDATES - 1)[:, None]
    f = np.where(voiced, np.take_along_axis(frequency, pick, 1)[:, 0], 0)
    return f, np.where(voiced, np.take_along_axis(clarity, pick, 1)[:, 0], 0), level


def cents(a, b):
    return 1200 * np.log2(a / b)


def report(a, b, names):
    n = min(len(a), len(b))
    a, b = a[:n], b[:n]
    both = (a > 0) & (b > 0)
    d = np.abs(cents(a[both], b[both]))
    print(f"with pitch: {names[0]} {np.mean(a > 0):.1%}, {names[1]} {np.mean(b > 0):.1%}, both {both.mean():.1%}; "
          f"same decision in {np.mean((a > 0) == (b > 0)):.1%} of the frames")
    print(f"where both have a pitch: within 50 cents {np.mean(d < 50):.1%}, octave apart "
          f"{np.mean(np.abs(d - 1200) < 100):.1%}, median difference {np.median(d):.1f} cents")


def made_up_voice(seconds=40, seed=1412):
    """Glides, vibrato, repeated notes, pauses with breath noise, over a faint rest of a band. Returns audio, pitch."""
    rng = np.random.default_rng(seed)
    n = seconds * RATE
    note, on = np.zeros(n), np.zeros(n)
    at, last = 0.3, 57.0
    while at < seconds - 1.5:
        length = rng.choice([0.18, 0.3, 0.5, 1.2])
        pitch = float(np.clip(last + rng.choice([-7, -4, -2, -1, 0, 0, 1, 2, 3, 5, 12]), 48, 79))
        i, j = int(at * RATE), int((at + length) * RATE)
        t = np.arange(j - i) / RATE
        glide = (last - pitch) * np.exp(-t / 0.03)
        note[i:j] = pitch + glide + 0.35 * np.sin(2 * np.pi * 5.8 * t) * np.clip((t - 0.25) / 0.2, 0, 1)
        on[i:j] = np.minimum(1, np.minimum(t / 0.02, (length - t) / 0.03))
        at += length + rng.choice([0.0, 0.03, 0.25])
        last = pitch
    f = 440 * 2 ** ((note - 69) / 12)
    phase = 2 * np.pi * np.cumsum(f) / RATE
    voice = np.zeros(n)
    f1 = 500 + 250 * np.sin(2 * np.pi * 0.7 * np.arange(n) / RATE)
    for k in range(1, 40):
        h = k * f
        gain = sum(a / (1 + ((h - c) / w) ** 2) for c, w, a in ((f1, 90, 1), (2.2 * f1, 120, 0.6), (2800, 200, 0.2)))
        voice += gain * np.sin(k * phase) * (h < 9000)
    voice *= on * 0.2
    breath = 0.01 * rng.standard_normal(n)
    band = 0.004 * sum(np.sin(2 * np.pi * g * np.arange(n) / RATE) for g in (110, 220, 329.6, 440))
    middle = np.arange(0, n + 1, HOP).clip(max=n - 1)
    return voice + breath + band, np.where(on[middle] > 0.3, f[middle], 0)


if __name__ == "__main__":
    if sys.argv[1] == "check":
        audio, truth = made_up_voice()
        report(follow(audio)[0], truth, ("found", "true"))
    else:
        import common  # noqa: F401  (adds the published code to sys.path)
        a, b = (follow(load(p))[0] for p in sys.argv[2:4])
        report(a, b, ("first", "second"))
