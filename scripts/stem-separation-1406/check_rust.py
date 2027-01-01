"""Does the separation written in Rust give what the listening tool gives? Runs both with a real model on one song.

    python check_rust.py <A | B> <test exe> <folder of the listening tool, with models> <song.wav, 44.1 kHz stereo float> <output folder>

A is the voice model, B the four-part one. The test exe is the lib test binary of mimageviewer, with FFmpeg's DLLs next to
it. Needs NumPy and onnxruntime-directml; run it through run-heavy.ps1 -Gpu. Only the sound is compared, not the speed.
"""
import os
import subprocess
import sys
from pathlib import Path

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent / "compare-tool"))
import separate as s

name = sys.argv[1]
exe, tool, song, out = (Path(a).resolve() for a in sys.argv[2:])
out.mkdir(parents=True, exist_ok=True)
s.HERE = tool
model = tool / "models" / s.MODELS[name][0] / "model.onnx"
env = dict(os.environ, MIV_STEM_MODE={"A": "vocals", "B": "four"}[name], MIV_STEM_MODEL=str(model), MIV_STEM_INPUT=str(song), MIV_STEM_OUT=str(out))
test = "stem::tests::gpu_tests::stem_1406_real_model_pcm_dump"
subprocess.run([str(exe), test, "--exact", "--ignored", "--nocapture"], env=env, cwd=exe.parent, check=True)

raw = song.read_bytes()
at = raw.index(b"data")
x = np.frombuffer(raw, "<f4", int.from_bytes(raw[at + 4 : at + 8], "little") // 4, at + 8).reshape(-1, 2)
titles = ["vocals", "drums", "bass"][: len(s.MODELS[name][1])]
expected = np.empty((len(titles), *x.shape), np.float32)
s.separate(s.Model(name).parts, x, expected)

rms = lambda a: np.sqrt(np.mean(np.square(a, dtype=np.float64)))
db = lambda a, b: 20 * np.log10(rms(a) / rms(b))
total = np.zeros_like(x)
for title, want in zip([*titles, "rest"], [*expected, x - expected.sum(0)]):
    got = np.fromfile(out / f"{title}.f32", "<f4").reshape(-1, 2)
    total += got
    print(f"{title}: {db(got - want, want):.1f} dB of the part, {db(got - want, x):.1f} dB of the song, largest {np.abs(got - want).max():.2e}; "
          f"the part is {db(want, x):.1f} dB of the song", len(got) == len(x))
print(f"all parts against the song: {db(total - x, x):.1f} dB")
