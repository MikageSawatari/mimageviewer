"""The melody of a separated vocal as a pitch line, using the stereo picture (backlog 1.1412). No learned model.

A mix usually has the lead voice in the middle and its harmonies and echo at the sides. The middle is taken out first,
then a comb over the overtones, much like SWIPE' (Camacho and Harris, 2008), is followed through the whole song.

    python melody_line.py check       a made-up voice whose pitch is known
"""
import sys

import numpy as np

RATE, HOP = 22050, 220   # 9.977 ms, as in vocal_pitch.py
STEP = HOP / RATE
GRID = 440 * 2 ** ((np.arange(45, 88, 0.1) - 69) / 12)   # A2 to D#6 in 10-cent steps
UNVOICED = 0.30      # strength below which a frame rather has no pitch
SWITCH = 0.35        # starting or ending
JUMP = 0.6           # leaving the line for another one far away, without a pause
AWAY, AWAY_MOST = 0.05, 0.6   # and per semitone of that leap, also across a pause: two voices are not one melody
SLOPE = 0.012        # per 10 cents within one step


def middle_and_sides(x):
    """x: [2, samples] at any rate. The part that is the same on both sides, and the difference."""
    import torch
    size = 4096
    window = torch.hann_window(size)
    left, right = torch.stft(torch.as_tensor(x, dtype=torch.float32), size, size // 4, window=window, return_complex=True)
    middle, side = (left + right) / 2, (left - right) / 2
    def smooth(z):
        return torch.nn.functional.avg_pool2d(z.abs()[None] ** 2, 3, 1, 1)[0].sqrt()
    a, b = smooth(middle), smooth(side)
    keep = ((a - b) / (a + 1e-9)).clamp(0, 1)
    return (torch.istft(middle * keep, size, size // 4, window=window, length=x.shape[1]).numpy(),
            torch.istft(side, size, size // 4, window=window, length=x.shape[1]).numpy())


def strengths(x):
    """How well the overtones of each GRID pitch fit, [frames, len(GRID)], and the level in dB."""
    count = len(x) // HOP + 1
    out, level = np.zeros((count, len(GRID)), np.float32), np.zeros(count)
    harmonics = np.array([1, 2, 3, 5, 7, 11])
    for size, use in ((2048, GRID < 230), (1024, GRID >= 230)):
        window, bins = np.hanning(size), 4096
        frames = np.lib.stride_tricks.sliding_window_view(np.pad(x, size // 2 + 8), size)[8::HOP][:count]
        f = GRID[use][:, None]
        on = np.where(f * harmonics < 5000, f * harmonics, 0) * bins / RATE
        # Where nothing should be. If the true pitch is a half or a third of f, its overtones are here.
        half, third, thirds = (f * (harmonics - k) * bins / RATE for k in (1 / 2, 1 / 3, 2 / 3))
        weight = np.where(on > 0, harmonics**-0.5, 0)
        weight = weight / np.sqrt((weight**2).sum(1, keepdims=True))
        for begin in range(0, count, 500):
            part = frames[begin : begin + 500]
            s = np.sqrt(np.abs(np.fft.rfft(part * window, bins)))
            def at(p):
                i = np.minimum(p.astype(int), bins // 2 - 1)
                return s[:, i] * (1 - p + i) + s[:, i + 1] * (p - i)
            peak, valley = at(on), np.maximum(at(half), (at(third) + at(thirds)) / 2)
            scale = np.sqrt((s[:, : int(5000 * bins / RATE)] ** 2).sum(1)) / np.sqrt(bins / size * 12) + 1e-9
            out[begin : begin + len(part), use] = ((peak - valley) * weight).sum(2) / scale[:, None] / 1.6  # a clear voice comes to about 1
            if size == 1024:
                level[begin : begin + len(part)] = 10 * np.log10(np.mean(part**2, 1) + 1e-12)
    return out, level


def follow(x, floor_db=-32.0):
    """(MIDI note as a real number, nan = no pitch; strength; level in dB) per HOP."""
    s, level = strengths(x)
    loud = np.percentile(level[level > -70], 90) if (level > -70).any() else 0.0
    s = np.where((level > loud + floor_db)[:, None], s, -9)
    n, reach = len(GRID), 15
    # States: singing at each pitch, or silent after having sung there.
    cost, quiet = -s[0].astype(float), np.full(n, -UNVOICED)
    back = np.zeros((len(s), 2 * n), np.int32)
    offsets = np.arange(-reach, reach + 1)
    source = np.clip(np.arange(n)[:, None] + offsets, 0, n - 1)
    slope = SLOPE * np.abs(offsets)
    every = np.arange(n)
    leap = np.minimum(AWAY * 0.1 * np.abs(every[:, None] - every), AWAY_MOST)
    for t in range(1, len(s)):
        near = cost[source] + slope
        i = near.argmin(1)
        new, frm = near[every, i], source[every, i]
        other = np.minimum(cost + JUMP, quiet + SWITCH)
        far = leap + other
        j = far.argmin(1)
        better = far[every, j] < new
        new = np.where(better, far[every, j], new)
        back[t, :n] = np.where(better, np.where(cost[j] + JUMP < quiet[j] + SWITCH, j, j + n), frm)
        ended = cost + SWITCH < quiet
        back[t, n:] = np.where(ended, every, every + n)
        quiet = np.minimum(quiet, cost + SWITCH) - UNVOICED
        cost = new - s[t]
        low = min(quiet.min(), cost.min())
        cost, quiet = cost - low, quiet - low
    path = np.empty(len(s), int)
    path[-1] = np.concatenate((cost, quiet)).argmin()
    for t in range(len(s) - 1, 0, -1):
        path[t - 1] = back[t][path[t]]
    voiced = path < n
    i = np.clip(path, 1, n - 2)
    a, b, c = (np.maximum(s[np.arange(len(s)), i + k], 0) for k in (-1, 0, 1))
    curve = a - 2 * b + c
    fine = np.where(curve < -1e-6, np.clip(0.5 * (a - c) / np.where(curve < -1e-6, curve, 1), -0.5, 0.5), 0)
    return np.where(voiced, 45 + 0.1 * (i + fine), np.nan), np.where(voiced, b, 0), level


if __name__ == "__main__":
    import vocal_pitch
    x, truth = vocal_pitch.made_up_voice()
    note = follow(x)[0]
    vocal_pitch.report(np.where(np.isnan(note), 0, 440 * 2 ** ((np.nan_to_num(note) - 69) / 12)), truth, ("found", "true"))
