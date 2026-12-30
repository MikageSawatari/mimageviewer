"""Small reference numbers for the Rust side (crates/music-core), from the code of the listening tool (separate.py).

    python make_rust_fixture.py      only NumPy; writes crates/music-core/tests/fixtures/stem/

No model and no recorded sound: the song is a formula, and masks() stands in for the network. Little-endian f32.
  spectrum.bin        [2 channels, frames 0 / 1 / 400 / 800, 1025 bins, (re, im)] of the chunk that starts at sample 0
  chunk.bin           [starts 0 / 176400 / 350752, 2048 samples, 2 channels] of masks() on that chunk, without bin 0
  song-<samples>.bin  [starts of STARTS, 2048 samples, 2 channels] of the whole song through chunks and cross-fades
"""
import sys
from pathlib import Path

import numpy as np

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE / "compare-tool"))
import separate as s

OUT = HERE.parents[1] / "crates" / "music-core" / "tests" / "fixtures" / "stem"
SONGS = {926_100: (0, 316_496, 352_800, 633_996, 800_000, 924_052), 132_300: (0, 60_000, 130_252), 1_000: (0,)}


def song(samples):
    """[samples, 2]: two sines and the noise of a 32-bit linear congruential generator (left then right, per sample)."""
    t, x = np.arange(samples) / s.RATE, 1
    noise = np.empty(samples * 2)
    for i in range(samples * 2):
        x = (x * 1664525 + 1013904223) & 0xFFFFFFFF
        noise[i] = x / 2**31 - 1
    tone = [0.5 * np.sin(2 * np.pi * (110 + 7 * c) * t + 0.3 * c) + 0.3 * np.sin(2 * np.pi * 1234.5 * t) for c in (0, 1)]
    return (np.stack(tone, 1) + 0.1 * noise.reshape(-1, 2)).astype(np.float32)


def masks():
    """[2, 801, 1025] complex: a different, smooth mask for each channel, frame and bin."""
    c, f, b = np.meshgrid(np.arange(2), np.arange(801), np.arange(1025), indexing="ij")
    return (1 + 0.5 * np.sin(0.1 * f + c)) / (1 + b / 200) + 1j * 0.2 * np.cos(0.05 * b + 0.01 * f)


def fake(chunk):
    z = s.spectrum_of(chunk)
    z[..., 0] = 0
    return s.sound_of(masks() * z)


def slices(x, starts):
    return np.stack([np.pad(x[i : i + 2048], ((0, max(0, 2048 - len(x[i : i + 2048]))), (0, 0))) for i in starts])


if __name__ == "__main__":
    OUT.mkdir(parents=True, exist_ok=True)
    save = lambda name, x: (OUT / name).write_bytes(np.ascontiguousarray(x, "<f4").tobytes())
    chunk = song(s.LENGTH).T
    z = s.spectrum_of(chunk)[:, [0, 1, 400, 800]]
    save("spectrum.bin", np.stack((z.real, z.imag), -1))
    save("chunk.bin", slices(fake(chunk).T, (0, 176_400, 350_752)))
    for samples, starts in SONGS.items():
        x = song(samples)
        out = np.empty_like(x)
        s.separate(fake, x, out)
        save(f"song-{samples}.bin", slices(out, starts))
    print({f.name: f.stat().st_size for f in sorted(OUT.iterdir())})
