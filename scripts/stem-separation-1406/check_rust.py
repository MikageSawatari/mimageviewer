"""Does the separation written in Rust give what the listening tool gives? Runs both with the real model A on one song.

    python check_rust.py <test exe> <folder with onnx\\kim-fp16-safe-s4> <song.wav, 44.1 kHz stereo float> <output folder>

The test exe is the lib test binary of mimageviewer, with FFmpeg's DLLs next to it. Needs NumPy and
onnxruntime-directml; run it through run-heavy.ps1 -Gpu. Only the sound is compared, not the speed.
"""
import os
import subprocess
import sys
from pathlib import Path

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent / "compare-tool"))
import separate as s

exe, base, song, out = (Path(a).resolve() for a in sys.argv[1:])
out.mkdir(parents=True, exist_ok=True)
model = base / "onnx" / "kim-fp16-safe-s4" / "model.onnx"
env = dict(os.environ, MIV_STEM_MODEL=str(model), MIV_STEM_INPUT=str(song), MIV_STEM_OUT=str(out))
test = "stem::tests::gpu_tests::stem_1406_real_model_pcm_dump"
subprocess.run([str(exe), test, "--exact", "--ignored", "--nocapture"], env=env, cwd=exe.parent, check=True)

raw = song.read_bytes()
at = raw.index(b"data")
x = np.frombuffer(raw, "<f4", int.from_bytes(raw[at + 4 : at + 8], "little") // 4, at + 8).reshape(-1, 2)
s.HERE, s.MODELS = base, {"A": ("../onnx/kim-fp16-safe-s4", [0], 1)}
expected = np.empty((1, *x.shape), np.float32)
s.separate(s.Model("A").parts, x, expected)
expected = expected[0]

rms = lambda a: np.sqrt(np.mean(np.square(a, dtype=np.float64)))
db = lambda a, b: 20 * np.log10(rms(a) / rms(b))
vocals, rest = (np.fromfile(out / f"{n}.f32", "<f4").reshape(-1, 2) for n in ("vocals", "rest"))
print("samples", len(x), len(vocals), len(rest))
print(f"vocals against the tool: {db(vocals - expected, expected):.1f} dB of the vocals, largest {np.abs(vocals - expected).max():.2e}")
print(f"rest against the tool: {db(rest - (x - expected), x - expected):.1f} dB of the rest")
print(f"vocals + rest against the song: {db(vocals + rest - x, x):.1f} dB; vocals against the song: {db(vocals, x):.1f} dB")
