"""Turns a separated vocal into calm notes for an instrument, looking at the whole song (backlog 1.1412).

What it does about singing:
  scoops, falls, turns   too short to pay for a note of their own; the note they lead to starts where they start
  vibrato                stays one note, because the cost of being off the note is averaged over it
  loudness               from the settled part of the note, with the differences narrowed
  breath, speech, specks dropped: no clear pitch, never settled, too short or too quiet
  harmony                from the note network, only where it holds on, and quieter than the melody
  tuning                 the song's own, measured on the accompaniment, so the instrument fits it
"""
import numpy as np

import vocal_pitch

STEP = vocal_pitch.HOP / vocal_pitch.RATE  # 9.977 ms, not 10: a whole song drifts by half a second otherwise
LOW, HIGH = 40, 88
CHANGE = 9.0        # what a new note costs, in frames x semitones: shorter detours are not worth it
FAR = 1.5           # being further off than this many semitones costs no more
REST = 0.75         # leaving out a frame that has a pitch
SILENT = 0.4        # playing on through a frame without one
SHORTEST = 0.09     # seconds
LIGHT_CHANGE, LIGHT_SHORTEST = 4.0, 0.06
SETTLED = 0.45      # semitones from the note that still count as being on it
DIP_DB = 8.0        # a dip this deep between two loud parts is a new syllable
BREAK = 0.2         # and so is this much less clarity where the network sees a start
RANGE_DB = 3.0      # notes end up within this much of the usual loudness
HARMONY_DB = -7.0


def tuning(x, rate):
    """Offset of the song from A = 440 Hz in semitones (-0.5..0.5), from the peaks of the spectrum."""
    size = 16384
    window = np.hanning(size)
    total = 0j
    for start in range(0, len(x) - size, size):
        s = np.abs(np.fft.rfft(x[start : start + size] * window))
        k = np.arange(int(150 * size / rate), int(2000 * size / rate))
        top = k[(s[k] > s[k - 1]) & (s[k] >= s[k + 1]) & (s[k] > 0.05 * s[k].max())]
        if not len(top) or s[k].max() < 1:
            continue
        a, b, c = np.log(s[top - 1] + 1e-9), np.log(s[top] + 1e-9), np.log(s[top + 1] + 1e-9)
        bins = top + 0.5 * (a - c) / (a - 2 * b + c)
        note = 69 + 12 * np.log2(bins * rate / size / 440)
        total += np.sum(np.sqrt(s[top]) * np.exp(2j * np.pi * note))
    return float(np.angle(total) / (2 * np.pi)) if total else 0.0


def voice_tuning(line):
    """The same offset from the held tones of the voice itself, to compare or when there is no accompaniment."""
    f = line[0]
    note = np.where(f > 0, 69 + 12 * np.log2(np.maximum(f, 1) / 440), np.nan)
    held = np.abs(note[6:] - note[:-6]) < 0.12
    return float(np.angle(np.nansum(np.where(held, np.exp(2j * np.pi * note[3:-3]), 0))) / (2 * np.pi))


def steady_path(pitch, change=CHANGE):
    """pitch: semitones per frame, nan = none. The note per frame (0 = rest) with the least total cost."""
    keys = np.arange(LOW, HIGH + 1)
    has = ~np.isnan(pitch)
    cost = np.where(has[:, None], np.minimum(np.abs(np.nan_to_num(pitch)[:, None] - keys), FAR), SILENT)
    cost = np.concatenate((cost, np.where(has, REST, 0)[:, None]), 1)
    rest = len(keys)
    total, back = cost[0].copy(), np.zeros(cost.shape, np.int32)
    for t in range(1, len(cost)):
        best = int(total[:rest].argmin())
        move = np.minimum(total[best] + change, total[rest] + change / 2)
        source = best if total[best] + change < total[rest] + change / 2 else rest
        new, frm = total.copy(), np.arange(rest + 1)
        jump = new[:rest] > move
        new[:rest][jump], frm[:rest][jump] = move, source
        if total[best] + change / 2 < new[rest]:
            new[rest], frm[rest] = total[best] + change / 2, best
        back[t] = frm
        total = new + cost[t]
    path = np.empty(len(cost), int)
    path[-1] = total.argmin()
    for t in range(len(cost) - 1, 0, -1):
        path[t - 1] = back[t][path[t]]
    return np.where(path == rest, 0, path + LOW)


def runs(values):
    edge = np.flatnonzero(np.diff(values)) + 1
    return [(int(a), int(b), values[a]) for a, b in zip(np.r_[0, edge], np.r_[edge, len(values)])]


def scoop_start(f, pitch, level, begin, note, free):
    """Back to where the slide into the note begins, as long as the voice does not break off or turn around."""
    t = begin
    while t - 1 >= free and begin - t < 25 and f[t - 1] > 0 and level[t - 1] > level[begin] - 20 \
            and abs(pitch[t - 1] - note) < 5 and abs(pitch[t - 1] - note) > abs(pitch[t] - note) - 0.3:
        t -= 1
    return t


def heard_keys(frames, length):
    """The note network's certainty per 10 ms and MIDI key, widened by a semitone for slides and vibrato."""
    times, p = frames[:2]
    wide = np.maximum(p, 0)
    wide = np.maximum(wide, np.maximum(np.pad(p, ((0, 0), (1, 0)))[:, :-1], np.pad(p, ((0, 0), (0, 1)))[:, 1:]))
    at = np.clip(np.searchsorted(times, np.arange(length) * STEP), 0, len(times) - 1)
    out = np.zeros((length, 128))
    out[:, 21:109] = np.maximum(wide[at], wide[np.maximum(at - 1, 0)])
    return out


def aim(pitch, note):
    """The note a short slide is meant to reach: where it turns or stands still, not its average."""
    move = np.abs(np.gradient(np.where(np.isnan(pitch), note + 9.0, pitch))) if len(pitch) > 2 else np.ones(len(pitch))
    slow = 1 / (move + 0.05) * (np.abs(np.nan_to_num(pitch, nan=-99) - note) < 2.6)
    if not slow.any():
        return note
    order = np.argsort(np.nan_to_num(pitch))
    middle = np.searchsorted(np.cumsum(slow[order]), slow.sum() / 2)
    return int(round(float(pitch[order][min(middle, len(order) - 1)])))


def repeats(line, starts, begin, end):
    """Where one held note is sung again: the loudness dips, or the note network is sure of a start and the tone
    really breaks off there. The network alone also starts a note each time a vibrato swings back."""
    f, clarity, level = line
    cuts, last = [], begin
    for t in range(begin + 8, end - 8):
        if t - last < 11:
            continue
        around = level[t - 3 : t + 4]
        dip = min(level[max(last, t - 12) : t].max(), level[t : min(end, t + 12)].max()) - level[t]
        broken = clarity[t - 4 : t + 5].min() < np.median(clarity[begin:end]) - BREAK or (f[t - 4 : t + 5] == 0).any()
        leap = f[t - 1] > 0 and f[t] > 0 and 1.2 < abs(12 * np.log2(f[t] / f[t - 1])) < 6
        if leap or level[t] <= around.min() and dip > DIP_DB or starts[t] and (broken or dip > DIP_DB / 2):
            cuts.append(t)
            last = t
    return cuts


def melody(line, tune, starts=None, change=CHANGE, shortest=SHORTEST):
    """line: what vocal_pitch.follow returns. Rows (start, end, note, level dB)."""
    f, clarity, level = line
    pitch = np.where(f > 0, 69 + 12 * np.log2(np.maximum(f, 1) / 440) - tune, np.nan)
    if starts is None:
        starts = {}
    out = []
    for begin, end, note in runs(steady_path(pitch, change)):
        if not note:
            continue
        begin = scoop_start(f, pitch, level, begin, note, out[-1][1] / STEP if out else 0)
        cuts = [begin, *repeats(line, starts.get(int(note), np.zeros(len(f), bool)), begin, end), end]
        for a, b in zip(cuts, cuts[1:]):
            if b - a < 40:
                note = aim(pitch[a:b], note)
            on = np.abs(pitch[a:b] - note) < SETTLED
            swing = np.abs(pitch[a:b] - note) < 1.2
            if (b - a) * STEP < shortest or on.sum() * STEP < 0.05 or swing.mean() < 0.5 or on.mean() < 0.25:
                continue
            if np.median(clarity[a:b][on]) < 0.6:
                continue
            out.append((a * STEP, b * STEP, int(note), float(np.median(level[a:b][on]))))
    return np.array(out).reshape(-1, 4)


def harmonies(frames, lead, line, tune):
    """Notes beside the melody that the network holds on to. frames: (times, probabilities, levels) per 20 ms."""
    times, p, _ = frames[:3]
    f = line[0]
    at = np.clip(np.round(times / STEP).astype(int), 0, len(f) - 1)
    sung = np.where(f[at] > 0, 69 + 12 * np.log2(np.maximum(f[at], 1) / 440) - tune, np.nan)
    playing = np.zeros(len(times), int)
    for start, end, note, _ in lead:
        playing[(times >= start) & (times < end)] = note
    keys = np.arange(21, 109)
    p = p.copy()
    for t in range(len(times)):
        for centre in (sung[t], playing[t] or np.nan):
            if not np.isnan(centre):
                away = keys - centre
                p[t, np.abs(away) < 1.7] = 0            # the melody itself, sliding or swinging
                for other in (-24, -12, 12, 19, 24, 28):  # its overtones and the octave below
                    p[t, np.abs(away - other) < 0.9] = 0
    p[:, (keys < LOW) | (keys > HIGH)] = 0
    # A vibrato in the harmony flips between neighbours: judge each key with half of what they have.
    out = []
    for k in range(1, 87):
        near = np.maximum(p[:, k], 0.5 * np.maximum(p[:, k - 1], p[:, k + 1]))
        for a, b, on in runs(near > 0.45):
            if on and (b - a) * 0.02 >= 0.2 and p[a:b, k].mean() > 0.6:
                out.append((times[a] - 0.01, times[b - 1] + 0.01, k + 21, 0.0))
    return np.array(sorted(out)).reshape(-1, 4)


def join(lead, second):
    """Evens out the loudness, closes tiny gaps, starts a harmony with the melody when it nearly does."""
    if len(lead):
        lead = lead.copy()
        usual = np.average(lead[:, 3], weights=lead[:, 1] - lead[:, 0])
        lead = lead[lead[:, 3] > usual - 18]
        lead[:, 3] = RANGE_DB * np.tanh((lead[:, 3] - usual) / 8)
        gap = lead[1:, 0] - lead[:-1, 1]
        lead[:-1, 1] = np.where((gap > 0) & (gap < 0.07), lead[1:, 0], lead[:-1, 1])
    second = second.copy()
    second[:, 3] = HARMONY_DB
    for row in second:
        if len(lead):
            i = np.abs(lead[:, 0] - row[0]).argmin()
            if abs(lead[i, 0] - row[0]) < 0.12:
                row[0] = lead[i, 0]
    return lead, second


def starts_by_note(frames, length, sure=0.6):
    """Starts of a syllable on a held note, from the onset values of the network."""
    times, p, _, onsets = frames
    out = {}
    for note in range(LOW, HIGH + 1):
        o = onsets[:, note - 21]
        peak = np.flatnonzero((o[1:-1] >= sure) & (o[1:-1] >= o[:-2]) & (o[1:-1] > o[2:]) & (p[1:-1, note - 21] > 0.5)) + 1
        mark = np.zeros(length, bool)
        mark[np.clip(np.round(times[peak] / STEP).astype(int), 0, length - 1)] = True
        out[note] = mark
    return out


def convert(x22, frames, tune, light=False):
    """x22: the vocal at vocal_pitch.RATE. Returns (melody, harmony), rows (start, end, note, dB around the usual).

    light: keeps quick notes as well, and with them more of the slides and of the speech."""
    line = vocal_pitch.follow(x22, heard=heard_keys(frames["miv"], len(x22) // vocal_pitch.HOP + 1))
    lead = melody(line, tune, starts_by_note(frames["classic"], len(line[0])),
                  *((LIGHT_CHANGE, LIGHT_SHORTEST) if light else ()))
    return join(lead, harmonies(frames["miv"], lead, line, tune))
