"""Synthetic stand-ins, used until real material is supplied. They check the mechanics
(levels, gaps, sudden attacks); they do not tell whether music sounds good."""
import numpy as np

SR = 48000
rng = np.random.default_rng(1377)
lin = lambda d: 10 ** (np.asarray(d) / 20)


def env_db(points, n):
    t, v = zip(*points)
    return np.interp(np.arange(n) / SR, t, v)


def pink(n):
    f = np.fft.rfftfreq(n, 1 / SR)
    s = (rng.normal(size=len(f)) + 1j * rng.normal(size=len(f))) / np.sqrt(np.maximum(f, 20))
    x = np.fft.irfft(s, n)
    return x / np.abs(x).max()


def notes(n, freqs, dur, decay, bright, gap=1.0):
    out = np.zeros((n, 2))
    step = int(dur * SR)
    for i, s in enumerate(range(0, n - step, step)):
        m = min(n - s, int(dur * 3 * SR))
        t = np.arange(m) / SR
        for v in range(3):
            f0 = freqs[(i * (v + 2) + v * 3) % len(freqs)] * (1 if v else 0.5)
            e = np.minimum(t / 0.02, 1) * np.exp(-t / decay)
            w = sum(np.sin(2 * np.pi * f0 * k * (1 + 0.0004 * v) * t + v * k) / k ** bright
                    for k in range(1, 12) if f0 * k < 16000)
            pan = 0.3 + 0.2 * v
            out[s:s + m, 0] += w * e * (1 - pan)
            out[s:s + m, 1] += w * e * pan
    return out / np.abs(out).max()


SCALE = 220 * 2 ** (np.array([0, 2, 3, 5, 7, 8, 10, 12, 14, 15]) / 12)


def orchestra():
    """pp -> long crescendo -> ff, silence between movements, pp, sudden ff, fade."""
    n = 210 * SR
    e = env_db([(0, -80), (3, -80), (4, -34), (45, -32), (75, -8), (95, -5), (100, -7),
                (101, -90), (108, -90), (109, -36), (140, -33), (140.05, -4), (160, -6),
                (175, -26), (195, -34), (208, -70), (210, -90)], n)
    x = notes(n, SCALE, 0.45, 0.9, 1.3) + notes(n, SCALE * 2, 0.3, 0.6, 1.6) * 0.5
    x += pink(n)[:, None] * 0.08
    x = x / np.abs(x).max() * lin(e)[:, None] * 0.75
    hit = np.zeros(n)
    for s in np.arange(76, 100, 1.8).tolist() + np.arange(140.05, 160, 2.2).tolist():
        i = int(s * SR)
        t = np.arange(SR) / SR
        hit[i:i + SR] += np.sin(2 * np.pi * 62 * t) * np.exp(-t / 0.25) * 0.8
    x += hit[:, None]
    x[int(125 * SR):int(126 * SR)] += hit[int(140.05 * SR):int(140.05 * SR) + SR, None] * 0.5  # lone stroke in pp
    x += rng.normal(size=(n, 2)) * lin(-78)  # hall / tape noise
    return np.tanh(x) * lin(-1.0)


def piano():
    n = 150 * SR
    e = env_db([(0, -22), (30, -26), (50, -30), (70, -12), (85, -3), (95, -14), (120, -28),
                (148, -32), (150, -60)], n)
    x = notes(n, SCALE, 0.5, 0.5, 1.8) * lin(e)[:, None]
    return x / np.abs(x).max() * lin(-2) + rng.normal(size=(n, 2)) * lin(-75)


def movie():
    """Speech-like bursts at a steady level, room tone, two loud action scenes."""
    n = 180 * SR
    t = np.arange(n) / SR
    syl = np.clip(np.sin(2 * np.pi * 3.7 * t) + 0.4 * np.sin(2 * np.pi * 0.9 * t), 0, 1)
    talk = ((t % 9) < 6.5).astype(float)
    f0 = 130 + 25 * np.sin(2 * np.pi * 0.31 * t)
    ph = 2 * np.pi * np.cumsum(f0) / SR
    v = sum(np.sin(ph * k) * np.exp(-((k * 130 - 600) / 900) ** 2) for k in range(1, 24))
    v = v / np.abs(v).max() * syl * talk * lin(-20)
    act = env_db([(0, -90), (60, -90), (60.1, -4), (85, -6), (86, -90), (140, -90),
                  (140.1, -3), (160, -5), (161, -90), (180, -90)], n)
    v = v * (act < -60)
    x = v + pink(n) * lin(act) * 1.2 + pink(n) * lin(-48)
    return np.tanh(np.stack([x, np.roll(x, 90)], 1))


def loud_pop():
    n = 120 * SR
    t = np.arange(n) / SR
    beat = np.exp(-((t * 2) % 1) * 6)
    x = notes(n, SCALE, 0.25, 0.4, 1.0) * 1.8 + (np.sin(2 * np.pi * 55 * t) * beat * 1.4)[:, None]
    x += (rng.normal(size=n) * np.exp(-((t * 4) % 1) * 14) * 0.5)[:, None]
    sect = env_db([(0, -3), (28, -3), (30, 0), (60, 0), (62, -3), (88, -3), (90, 0), (120, 0)], n)
    return np.tanh(x * lin(sect)[:, None] * 1.6) * lin(-0.3)


ALL = {"合成_オーケストラ風": orchestra, "合成_ピアノ風": piano,
       "合成_会話と爆発": movie, "合成_音圧の高い曲": loud_pop}
