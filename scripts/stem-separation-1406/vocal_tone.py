"""Takes the words out of a separated vocal and keeps its own timing and pitch (backlog 1.1412). CPU only, no model.

Nothing is detected: no notes and no pitch line. In every short piece of time the resonances of the mouth (the slow
shape of the spectrum over frequency) are divided out and one fixed shape is put on instead. The overtones, with
their own phases, stay where they are, so harmonies stay too. Pieces without overtones (consonants, breath) fade out,
and the loudness follows the voice slowly.
"""
import numpy as np
import torch
import torch.nn.functional as F

RATE, SIZE, HOP = 44100, 4096, 512   # 93 ms: the overtones of a voice down to about 90 Hz are apart
WINDOW = np.hanning(SIZE + 1)[:-1]
FREQ = np.fft.rfftfreq(SIZE, 1 / RATE)
TOP = int(6000 / RATE * SIZE)        # nothing above this is kept
LIFTER = int(0.0010 * RATE)          # the shape of the mouth is slower than this over frequency (1 ms)
FRAMES_PER_S = RATE / HOP


def along(x, axis, action):
    """Runs action on [rows, 1, length] along one axis of a one- or two-dimensional array."""
    y = np.moveaxis(np.atleast_2d(x) if x.ndim == 2 else x[None], axis if x.ndim == 2 else 1, 1)
    y = np.moveaxis(action(torch.as_tensor(np.ascontiguousarray(y))[:, None])[:, 0].numpy(), 1, axis if x.ndim == 2 else 1)
    return y if x.ndim == 2 else y[0]


def gaussian(x, sigma, axis=0):
    n = max(1, int(np.ceil(3 * sigma)))
    k = np.exp(-0.5 * (np.arange(-n, n + 1) / sigma) ** 2)
    k = torch.as_tensor((k / k.sum()).astype(x.dtype))[None, None]
    return along(x, axis, lambda y: F.conv1d(F.pad(y, (n, n), mode="replicate"), k))


def mean(x, wide, axis):
    n = wide // 2
    return along(x, axis, lambda y: F.avg_pool1d(F.pad(y, (n, n), mode="replicate"), 2 * n + 1, 1))


def highest(x, wide, axis):
    n = wide // 2
    return along(x, axis, lambda y: F.max_pool1d(y, 2 * n + 1, 1, padding=n))


def forward(x):
    x = np.pad(x, ((0, 0), (SIZE, SIZE)))
    return np.fft.rfft(np.lib.stride_tricks.sliding_window_view(x, SIZE, axis=-1)[:, ::HOP] * WINDOW).astype(np.complex64)


def backward(spectrum, samples):
    frames = np.fft.irfft(spectrum, SIZE) * WINDOW
    total, weight = np.zeros((len(frames), SIZE + HOP * frames.shape[1])), np.zeros(SIZE + HOP * frames.shape[1])
    for i in range(frames.shape[1]):
        total[:, i * HOP : i * HOP + SIZE] += frames[:, i]
        weight[i * HOP : i * HOP + SIZE] += WINDOW**2
    return (total / np.maximum(weight, 0.1))[:, SIZE : SIZE + samples]


def mouth(level):
    """The smooth shape over the tops of the overtones, in dB (the "true envelope": a cepstrum raised step by step)."""
    shape = np.empty_like(level)
    for a in range(0, len(level), 1500):
        part = level[a : a + 1500]
        now, top = np.full_like(part, -300), part
        for _ in range(25):
            c = np.fft.irfft(np.maximum(part, now))
            c[:, LIFTER : -LIFTER + 1] = 0
            now = np.fft.rfft(c).real
        shape[a : a + 1500] = now
    return shape


def tonal(power):
    """0..1 per frame and frequency: does the sound stand in separate overtones, or is it noise?"""
    wide = int(600 / RATE * SIZE)
    middle = mean(10 * np.log10(power + 1e-12), wide, 1)
    peaky = gaussian(10 * np.log10(mean(power, wide, 1) + 1e-12) - middle, 0.02 * FRAMES_PER_S)  # noise gives 2.5 dB
    return np.clip((peaky - 4.5) / 4, 0, 1)


def organ(f):
    return (1 + (f / 500) ** 2) ** -0.75 * (1 + (f / 3500) ** 6) ** -0.5


def ooh(f):
    """A choir on "u": two low resonances and very little above them."""
    peak = lambda at, width, db: 10 ** (db / 20) / np.sqrt(1 + ((f - at) / width) ** 2)
    return (peak(380, 170, 0) + peak(760, 160, -5) + peak(2400, 250, -34)) * (1 + (f / 2600) ** 8) ** -0.5


def dull(f):
    return ooh(f) * (1 + (f / 1300) ** 6) ** -0.5


def plain(vocal, colour, slow=0.06, press=1.0, strong=False):
    """vocal [2, samples] -> the same without words. slow: sigma in s of the loudness; press: 1 keeps its swings.
    strong: flattens the overtones a second time and fades all frequencies together."""
    x = forward(vocal)[:, :, : SIZE // 2 + 1]
    power = (np.abs(x) ** 2).sum(0).astype(np.float64)
    level = 10 * np.log10(power + 1e-12)
    loud = np.percentile(level.max(1), 95)
    shape = mouth(np.maximum(level, loud - 90))
    keep = tonal(power)
    if strong:  # what is left of the resonances: the tops of single overtones, a second time
        wide = int(500 / RATE * SIZE)
        shape = shape + gaussian(highest(level - shape, wide, 1), wide / 3, 1)
        keep = np.repeat(keep[:, (FREQ > 200) & (FREQ < 1500)].mean(1, keepdims=True), len(FREQ), 1)
    top = shape.max(1, keepdims=True)
    floor = top - np.where(FREQ < 600, 24, 40) - 6 * strong  # what is weak anyway (rumble below the voice) is not blown up
    between = np.clip(level - shape + 3, -30, 0)  # and the noise between the overtones sinks a little
    gain = 10 ** ((0.5 * between - np.maximum(shape, floor)) / 20) * keep * colour(FREQ)
    gain[:, TOP:] = 0
    gain = gaussian(gain, 0.012 * FRAMES_PER_S)
    made = np.sqrt((power * gain**2).sum(1))
    voiced = np.sqrt((power * keep)[:, :TOP].sum(1))
    sigma = slow * FRAMES_PER_S
    want = np.minimum(gaussian(voiced, sigma), 1.6 * gaussian(voiced, 0.015 * FRAMES_PER_S))  # no sound before the voice
    usual = np.sqrt(np.mean(want[want > 0.1 * want.max()] ** 2))
    want = want * np.maximum(want / usual, 0.03) ** (press - 1)
    steady = gaussian(made, 0.03 * FRAMES_PER_S)
    follow = want / np.maximum(steady, 0.1 * np.percentile(steady, 90))
    return backward(x * (gain * follow[:, None]).astype(np.float32), vocal.shape[1])


def choir(x, voices=3, seed=2):
    """Adds copies whose delays wander, different left and right, as if more people sang."""
    rng = np.random.default_rng(seed)
    t, out = np.arange(x.shape[1]), x.copy()
    for channel in range(2):
        for v in range(voices):
            rate, turn = rng.uniform(0.25, 0.7), rng.uniform(0, 2 * np.pi)
            delay = (0.012 + 0.007 * v + 0.0022 * np.sin(2 * np.pi * rate * t / RATE + turn)) * RATE
            out[channel] += 0.55 * np.interp(t - delay, t, x[channel], left=0)
    return out


VERSIONS = {"organ": lambda v: plain(v, organ), "ooh": lambda v: choir(plain(v, ooh)),
            "dull": lambda v: choir(plain(v, dull, slow=0.12, press=0.7, strong=True), 4)}
