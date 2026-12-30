"""Melody line -> connected notes, and as many harmony notes beside it as allowed (backlog 1.1412).

Little is thrown away. What sounds like too many notes is kept down by the number of voices and by not striking
again when only the pitch moves.
"""
import numpy as np

from melody_line import STEP

CHANGE = 4.0         # what another note costs, in steps x semitones
SLUR_GAP = 0.07      # seconds of silence that do not end a phrase
DIP_DB = 9.0         # a dip this deep within the voice is a new syllable
FOREIGN = 0.3        # semitones a key outside the scale counts as further away
HARMONY_DB = -6.0
CLASHES = (-24, -12, 0, 12, 19, 24, 28)   # from the melody: itself, octaves, overtones


def runs(on):
    edge = np.flatnonzero(np.diff(np.r_[False, on, False].astype(int)))
    return list(zip(edge[::2], edge[1::2]))


def cleaned(line):
    """The line without what is no singing: specks, and echo after the voice has stopped."""
    note, strength, level = line
    note = note.copy()
    past = np.array([level[max(0, t - 45) : t + 1].max() for t in range(len(level))])
    note[level < past - 20] = np.nan
    for a, b in runs(~np.isnan(note)):
        alone = np.isnan(note[max(0, a - 6) : a]).all() and np.isnan(note[b : b + 6]).all()
        if b - a < (8 if alone else 3) or np.median(strength[a:b]) < 0.35:
            note[a:b] = np.nan
    # a short bit far from everything around it: an overtone or a squeak
    for a, b in runs(~np.isnan(note)):
        around = note[max(0, a - 100) : b + 100]
        if b - a < 16 and abs(np.median(note[a:b]) - np.nanmedian(around)) > 9:
            note[a:b] = np.nan
    # a leap away and back within 60 ms is a slip of the finder
    for a, b in runs(~np.isnan(note)):
        for t in range(a + 1, b - 1):
            if abs(note[t] - note[t - 1]) > 5:
                back = [k for k in range(t + 1, min(b, t + 7)) if abs(note[k] - note[t - 1]) < 1.5]
                if back:
                    note[t : back[0]] = np.linspace(note[t - 1], note[back[0]], back[0] - t + 2)[1:-1]
    for a, b in runs(np.isnan(note)):
        if 0 < a and b < len(note) and b - a <= 4 and abs(note[a - 1] - note[b]) < 3:
            note[a:b] = np.linspace(note[a - 1], note[b], b - a + 2)[1:-1]
    return note


def calmed(note):
    """The same line with only scoops, falls and vibrato evened out; it still moves freely."""
    out = note.copy()
    for a, b in runs(~np.isnan(note)):
        x = note[a:b].copy()
        if b - a >= 8:
            for flip in (False, True):  # the way in, then the way out
                y = x[::-1] if flip else x
                for t in range(0, min(18, len(y) - 6)):
                    if np.ptp(y[t : t + 6]) < 0.45:
                        if np.abs(y[: t + 1] - y[t]).max() > 0.6:
                            y[:t] = np.median(y[t : t + 6])
                        break
        x = np.array([np.median(x[max(0, t - 5) : t + 6]) for t in range(len(x))])
        for _ in range(3):  # averages over a vibrato, but not over a step
            k = np.arange(-14, 15)
            i = np.clip(np.arange(len(x))[:, None] + k, 0, len(x) - 1)
            w = np.exp(-0.5 * (k / 8) ** 2) * np.exp(-0.5 * ((x[i] - x[:, None]) / 0.8) ** 2)
            x = (x[i] * w).sum(1) / w.sum(1)
        out[a:b] = x
    return out


def scales(calm, tune):
    """For each step, which of the 12 tones fit the scale around it (some 40 s), from where the voice stands still."""
    pattern = np.array([1, 0, 1, 0, 1, 1, 0, 1, 0, 1, 0, 1])
    still = np.abs(np.gradient(calm)) < 0.03
    out = np.zeros((len(calm), 12), bool)
    for begin in range(0, len(calm), 500):
        part = slice(max(0, begin - 1750), begin + 2250)
        x = calm[part][still[part]] - tune
        near = np.abs(x - np.round(x)) < 0.3
        share = np.bincount(np.round(x[near]).astype(int) % 12, minlength=12) ** 0.5
        fits = [share @ np.roll(pattern, k) for k in range(12)]
        out[begin : begin + 500] = np.roll(pattern, int(np.argmax(fits))) > 0
    return out


def quantize(x, scale):
    """Semitone per step for one voiced stretch, by the least total distance and number of changes."""
    keys = np.arange(int(np.floor(x.min())) - 1, int(np.ceil(x.max())) + 2)
    away = np.minimum(np.abs(x[:, None] - keys), 2.5) + FOREIGN * ~scale[:, keys % 12]
    total, back = away[0].copy(), np.zeros(away.shape, int)
    for t in range(1, len(x)):
        best = total.argmin()
        jump = total[best] + CHANGE < total
        back[t] = np.where(jump, best, np.arange(len(keys)))
        total = np.where(jump, total[best] + CHANGE, total) + away[t]
    path = np.empty(len(x), int)
    path[-1] = total.argmin()
    for t in range(len(x) - 1, 0, -1):
        path[t - 1] = back[t][path[t]]
    return keys[path]


def melody(note, calm, level, tune):
    """Rows (start, end, key, level dB, struck: 1 = a new stroke, 0 = goes on from the one before)."""
    out, scale = [], scales(calm, tune)
    for a, b in runs(~np.isnan(calm)):
        key = quantize(calm[a:b] - tune, scale[a:b])
        edges = {0: False, b - a: False}
        for t in np.flatnonzero(np.diff(key)) + 1:
            edges[int(t)] = False
        last = 0
        for t in range(8, b - a - 8):
            i = a + t
            if t - last >= 12 and level[i] == level[i - 5 : i + 6].min() \
                    and min(level[max(a, i - 14) : i].max(), level[i : i + 15].max()) - level[i] > DIP_DB:
                near = [e for e in edges if 0 < e < b - a and abs(e - t) < 8]
                edges[near[0] if near else t] = True
                last = t
        order = sorted(edges)
        for i, j in zip(order, order[1:]):
            new = i == 0 and not (out and a * STEP - out[-1][1] < SLUR_GAP)
            if i == 0 and not new:
                out[-1][1] = a * STEP  # over the gap
                if out[-1][2] == key[0]:
                    out[-1][1] = (a + j) * STEP
                    continue
            out.append([(a + i) * STEP, (a + j) * STEP, int(np.bincount(key[i:j] + 200).argmax() - 200),
                        float(np.percentile(level[a + i : a + j], 70)), float(new or edges[i])])
    rows = np.array(out).reshape(-1, 5)
    usual = np.average(rows[:, 3], weights=rows[:, 1] - rows[:, 0])
    rows[:, 3] = 3 * np.tanh((rows[:, 3] - usual) / 8)
    return rows


def harmony(sides, whole, level, lead):
    """Candidates (start, end, key, sureness), from the note network's answers for the sides and for everything.
    level: of the whole voice, dB per STEP."""
    times = sides[0]
    p = np.maximum(sides[1], 0.85 * whole[1][: len(times)])
    p = p[: len(times)].copy()
    keys = np.arange(21, 109)
    faint = level < np.percentile(level[level > -90], 90) - 26
    p[faint[np.clip(np.round(times / STEP).astype(int), 0, len(level) - 1)]] = 0
    for start, end, key, *_ in lead:
        now = (times >= start - 0.04) & (times < end + 0.04)
        for c in CLASHES:
            p[np.ix_(now, np.abs(keys - key - c) < (1.5 if c == 0 else 0.5))] = 0
        echo = (times >= end) & (times < end + 0.9)
        p[np.ix_(echo, np.abs(keys - key) < 1.5)] = 0
    p[:, (keys < 48) | (keys > 86)] = 0
    out = []
    for k in range(1, 87):
        near = np.maximum(p[:, k], 0.6 * np.maximum(p[:, k - 1], p[:, k + 1])) > 0.4
        for a, b in runs(near):
            if b - a >= 7 and p[a:b, k].mean() > 0.5:
                out.append((times[a] - 0.01, times[min(b, len(times) - 1)], k + 21, float(p[a:b, k].mean())))
    return np.array(sorted(out)).reshape(-1, 4)


def limited(candidates, voices):
    """Whole notes only, the longest and surest first, so that nothing is taken away once it has begun."""
    taken = []
    for start, end, key, sure in sorted(candidates, key=lambda c: -(c[1] - c[0]) * c[3]):
        overlap = [t for t in taken if t[0] < end and t[1] > start]
        moments = [start, *(t[0] for t in overlap if t[0] > start)]
        if any(sum(t[0] <= m < t[1] for t in overlap) >= voices - 1 for m in moments) \
                or any(abs(t[2] - key) in (1, 12) for t in overlap):
            continue
        taken.append((start, end, key, HARMONY_DB, 1.0))
    return np.array(sorted(taken)).reshape(-1, 5)


def count(notes, seconds):
    """Share of the sounding time with 1, 2, 3, 4+ notes; strokes and pitch changes per second of sounding time."""
    n = np.zeros(int(seconds / STEP) + 1, int)
    for a, b, *_ in notes:
        n[int(a / STEP) : int(b / STEP)] += 1
    sounding = (n > 0).sum()
    strokes = notes[:, 4].sum() if notes.shape[1] > 4 else len(notes)
    return {"share": [round(float((n == k).sum() / sounding), 3) for k in (1, 2, 3)] + [round(float((n > 3).sum() / sounding), 3)],
            "strokes": round(float(strokes / (sounding * STEP)), 2), "all": round(float(len(notes) / (sounding * STEP)), 2),
            "seconds": round(float(sounding * STEP), 1), "notes": len(notes)}
