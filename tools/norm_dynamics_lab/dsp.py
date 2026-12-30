"""Measurement, extra gain + slow limiter (plan D), compander (plan C) for the 1.1377 listening test.
Written from scratch for mIV: no third-party or GPL code."""
import numpy as np
from numba import njit
from scipy.signal import lfilter, resample_poly

RATE = 48000
HOP = RATE // 10  # 100 ms, same grid as FFmpeg ebur128 metadata
CEIL_DB = -1.0
MIN_SECS = 60.0
db = lambda x: 20 * np.log10(np.maximum(x, 1e-10))
lin = lambda d: 10 ** (np.asarray(d) / 20)


# ---------- BS.1770 measurement (cross-checked against FFmpeg in run.py) ----------
def block_power(x):
    y = lfilter([1.53512485958697, -2.69169618940638, 1.19839281085285],
                [1, -1.69065929318241, 0.73248077421585], x, axis=0)
    y = lfilter([1, -2, 1], [1, -1.99004745483398, 0.99007225036621], y, axis=0)
    n = len(y) // HOP
    return (y[: n * HOP].reshape(n, HOP, 2) ** 2).mean(1).sum(1)


def roll(p, k):
    c = np.concatenate([[0], np.cumsum(p)])
    return (c[k:] - c[:-k]) / k if len(p) >= k else np.array([p.mean()])


lufs = lambda p: -0.691 + 10 * np.log10(np.maximum(p, 1e-14))


def gated(p, rel):
    p = p[lufs(p) > -70]
    if not len(p):
        return p, -np.inf
    p = p[lufs(p) > lufs(p.mean()) + rel]
    return p, float(lufs(p.mean()))


def integrated(pw):
    return gated(roll(pw, 4), -10)[1]


def lra(pw):
    p, _ = gated(roll(pw, 30), -20)
    if len(p) < 2:
        return 0.0
    lo, hi = np.percentile(lufs(p), [10, 95])
    return float(hi - lo)


def true_peak_db(x):
    m = 0.0
    for i in range(0, len(x), RATE * 20):
        m = max(m, float(np.abs(resample_poly(x[i:i + RATE * 20 + 64], 4, 1, axis=0)).max()))
    return float(db(m))


def short_term(pw):
    """Centred 3 s loudness on the 100 ms grid (the future is known, so no lag)."""
    p = np.pad(pw, (15, 14), mode="edge")
    return lufs(roll(p, 30))


# ---------- today's Norm ----------
def current_gain(I, tp, target=-14.0):
    return float(np.clip(min(target - I, -1.0 - tp), -24, 24))


# ---------- limiter ----------
@njit(cache=True)
def slide_max(a, w):
    """max(a[n .. n+w-1])"""
    n = len(a)
    out = np.empty(n, np.float32)
    q = np.empty(n, np.int64)
    h = t = 0
    for i in range(n - 1, -1, -1):
        while t > h and a[q[t - 1]] <= a[i]:
            t -= 1
        q[t] = i
        t += 1
        if q[h] >= i + w:
            h += 1
        out[i] = a[q[h]]
    return out


@njit(cache=True)
def smooth_gain(want, w, release):
    """Hold the lowest wanted gain, release exponentially, then average over the look-ahead:
    the gain arrives at its value exactly when the peak does, without a step."""
    n = len(want)
    out = np.empty(n, np.float32)
    buf = np.ones(w)
    s, g = float(w), 1.0
    for i in range(n):
        g = want[i] if want[i] < g else want[i] + (g - want[i]) * release
        s += g - buf[i % w]
        buf[i % w] = g
        out[i] = s / w
    return out


def limiter(x, ceil_db=CEIL_DB, look=0.005, release=0.15):
    c, w = lin(ceil_db), int(look * RATE)
    pk = slide_max(np.abs(x).max(1).astype(np.float32), w)
    g = smooth_gain(np.minimum(1.0, c / np.maximum(pk, 1e-9)), w, np.exp(-1 / (release * RATE)))
    return np.clip(x * g[:, None], -c, c), db(g)


# ---------- reference: how a play-as-you-measure leveler behaves ----------
def live_leveler(x, target=-14.0, max_gain=10.0, min_gain=-12.0, gate=-60.0):
    """The times are the bundled Auto Leveler's defaults (3 s window, 50 ms / 5 s)."""
    q = HOP // 10
    y = lfilter([1.53512485958697, -2.69169618940638, 1.19839281085285],
                [1, -1.69065929318241, 0.73248077421585], x, axis=0)
    y = lfilter([1, -2, 1], [1, -1.99004745483398, 0.99007225036621], y, axis=0)
    n = len(y) // q
    p = (y[: n * q].reshape(n, q, 2) ** 2).mean(1).sum(1)
    c = np.concatenate([[0], np.cumsum(p)])
    k = 300
    idx = np.arange(1, n + 1)
    level = lufs((c[idx] - c[np.maximum(idx - k, 0)]) / np.minimum(idx, k))
    want = np.where(level > gate, lin(np.clip(target - level, min_gain, max_gain)), np.nan)
    a, r = 0.5 ** (0.01 / 0.05), 0.5 ** (0.01 / 5.0)
    g, cur = np.empty(n), 1.0
    for i, v in enumerate(want):
        if v == v:
            k2 = a if v < cur else r
            cur = v + (cur - v) * k2
        g[i] = cur
    s = np.interp(np.arange(len(x)), (np.arange(n) + 1) * q, g).astype(np.float32)
    return limiter(x * s[:, None])


# ---------- plan C: a classic compander ----------
# Written from the public description of SoX's `compand` (its manual, 2008): a fixed curve from
# input level to output level, a level averaged with separate attack and decay times, and a short
# delay so that the gain is ready when the sound arrives. It knows nothing about the whole piece.
CURVE_TOP, CURVE_RATIO, FADE_FROM, FADE_TO = -20.0, 2.0, -60.0, -70.0
MAX_BOOST = {"弱": 6.0, "中": 10.0, "強": 14.0}


@njit(cache=True)
def follow(a, up, down):
    out = np.empty(len(a), np.float32)
    v = 0.0
    for i in range(len(a)):
        v += (a[i] - v) * (up if a[i] > v else down)
        out[i] = v
    return out


def compander(x, strength, attack=0.3, decay=1.0, delay=0.2):
    """x is the output of today's Norm."""
    cap = MAX_BOOST[strength]
    env = follow(np.abs(x).max(1).astype(np.float32), 1 - np.exp(-1 / (attack * RATE)), 1 - np.exp(-1 / (decay * RATE)))
    level = db(env)
    k = 6.0  # soft knee
    over = CURVE_TOP - level
    bend = np.where(over <= -k / 2, 0.0, np.where(over >= k / 2, over, (over + k / 2) ** 2 / (2 * k)))
    g = np.minimum(bend * (1 - 1 / CURVE_RATIO), cap)
    g *= np.clip((level - FADE_TO) / (FADE_FROM - FADE_TO), 0, 1)  # silence and noise stay as they are
    d = int(delay * RATE)
    g = np.concatenate([g[d:], np.full(d, g[-1])])  # same as delaying the sound, without shifting it
    y, red = limiter(x * lin(g).astype(np.float32)[:, None])
    n = len(g) // HOP
    return y, red, g[: n * HOP].reshape(n, HOP).mean(1)


# ---------- plan D (the user's idea): one extra gain for a wide-range piece + slow limiter ----------
NARROW, MOST = 5.0, 16.0  # range left alone (LU), most that is ever added (dB)
# The three strengths the user listened to on 2026-12-29 (range left alone, most added), and the slider's maximum.
TRIED = {"弱": (10.0, 6.0), "中": (8.0, 10.0), "強": (6.0, 14.0)}
EXTRA = [*TRIED, "最大"]


def slider_gain(R, secs, percent):
    """The product rule: a share of the range above 5 LU, so one setting suits wide and less wide pieces.
    The range is used as it is shown, with one decimal."""
    return percent / 100 * float(np.clip(round(R, 1) - NARROW, 0.0, MOST)) if secs >= MIN_SECS else 0.0


def extra_gain(R, secs, strength):
    if strength == "最大":
        return slider_gain(R, secs, 100)
    keep, most = TRIED[strength]
    return float(np.clip(R - keep, 0.0, most)) if secs >= MIN_SECS else 0.0


@njit(cache=True)
def slow_part(need, attack, release):
    out = np.empty(len(need), np.float32)
    v = 0.0
    for i in range(len(need)):
        v += (need[i] - v) * (attack if need[i] > v else release)
        out[i] = v
    return out


def slow_limiter(x, ceil_db, release=3.0, attack=0.05, look=0.005, fast=0.15):
    """A loud passage is held down by a slowly moving gain; what that leaves over (a single hit)
    goes to the usual quick limiter, so one hit does not pull the quiet music down for seconds."""
    pk = slide_max(np.abs(x).max(1).astype(np.float32), int(look * RATE))
    need = np.maximum(0.0, db(pk) - ceil_db).astype(np.float32)
    slow = slow_part(need, 1 - np.exp(-1 / (attack * RATE)), 1 - np.exp(-1 / (release * RATE)))
    y, red = limiter(x * lin(-slow).astype(np.float32)[:, None], ceil_db, look, fast)
    return y, red - slow, red


def plan_d(x_now, R, secs, tp_now, strength, **kw):
    """x_now: today's Norm. The ceiling is the peak today's Norm leaves, lowered a little: a limited
    passage sounds louder at the same peak, and the loud parts should stay as loud as they are now."""
    e = extra_gain(R, secs, strength)
    return slow_limiter(x_now * np.float32(lin(e)), min(CEIL_DB, tp_now) - 0.3 * e, **kw), e
