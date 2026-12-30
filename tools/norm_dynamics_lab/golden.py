"""Regenerate the bounded Rust comparison vectors from the listening-test DSP."""
from pathlib import Path
import numpy as np
from dsp import RATE, slider_gain, slow_limiter

DEST = Path(__file__).resolve().parents[2] / "testdata" / "normalize-boost"
FRAMES = RATE * 8
PEAK_DB = -4.0
CASES = [(15.6, 70), (15.6, 100), (24.0, 50)]


def input_frames():
    state = 0x1377
    x = np.empty((FRAMES, 2), dtype=np.float32)
    for i in range(FRAMES):
        level = 2 if i < RATE * 2 else 32 if i < RATE * 5 else 1
        if i == RATE * 5:
            level = 56
        for channel in range(2):
            state = (1664525 * state + 1013904223) & 0xffffffff
            x[i, channel] = ((state >> 16) - 32768) * level / 2097152
    return x


def main():
    DEST.mkdir(parents=True, exist_ok=True)
    x = input_frames()
    indices = sorted(set(range(1000)) | set(range(1000, FRAMES, 1024))
                     | {RATE * 5 - 240, RATE * 5, RATE * 5 + 240, FRAMES - 1})
    total = 0
    for width, percent in CASES:
        extra = slider_gain(width, 120.0, percent)
        ceiling = min(-1.0, PEAK_DB) - 0.3 * extra
        y, _, _ = slow_limiter(x * np.float32(10 ** (extra / 20)), ceiling)
        path = DEST / f"range-{width:g}-{percent}.csv"
        with path.open("w", encoding="ascii", newline="\n") as out:
            for index in indices:
                out.write(f"{index},{y[index, 0]:.9g},{y[index, 1]:.9g}\n")
        total += path.stat().st_size
    if total > 200_000:
        raise ValueError(f"golden vectors too large: {total}")
    print(f"{total} bytes of comparison vectors")


if __name__ == "__main__":
    main()
