"""Compares ONNX Runtime output with the published code (fp32) on 8 s chunks: error, time and GPU memory.

    python compare_onnx.py --models small-fp16-safe-s4 --provider dml --song synthetic --chunks 2
    python compare_onnx.py --models smalltiny-fp32-safe-s1 --provider cpu     (random tiny weights)

All models of one call must be of one family: small-*, smalltiny-*, kim-* or kimtiny-*.
"""
import argparse
import json
import os
import subprocess
import time

import numpy as np
import onnxruntime as ort
ort.disable_telemetry_events()
import torch
from common import AUDIO, RESULTS, ROOT, STEMS, error_db, gpu_state
from export_onnx import kim, tiny
from kim_model import KimSeparator, NoEncoder, without_dc
from portable_model import apply_masks, load_small, network_inputs
from stem_fission import load_audio

parser = argparse.ArgumentParser()
parser.add_argument("--models", nargs="+", required=True)
parser.add_argument("--provider", choices=["cpu", "dml"], default="dml")
parser.add_argument("--song", default="synthetic")
parser.add_argument("--chunks", type=int, default=2)
parser.add_argument("--start", type=float, default=8.0, help="first chunk, in seconds")
parser.add_argument("--runs", type=int, default=5)
parser.add_argument("--reference-device", default="cpu")
args = parser.parse_args()
torch.set_num_threads(4)
LENGTH = 8 * 44100
family = args.models[0].split("-")[0]
assert all(m.split("-")[0] == family for m in args.models)
is_kim, is_tiny = family.startswith("kim"), family.endswith("tiny")
ORDER = ("vocals",) if is_kim else ("drums", "bass", "other", "vocals")  # order of the network's outputs


def dedicated_mib() -> float:
    """Dedicated GPU memory of this process as Windows counts it (covers DirectML)."""
    query = (f"((Get-Counter '\\GPU Process Memory(pid_{os.getpid()}_*)\\Dedicated Usage' "
             "-ErrorAction SilentlyContinue).CounterSamples | Measure-Object CookedValue -Sum).Sum")
    out = subprocess.run(["powershell", "-NoProfile", "-Command", query], capture_output=True, text=True).stdout.strip()
    return float(out or 0) / 2**20


mix, rate = load_audio(AUDIO / args.song / "mix.wav")
assert rate == 44100
first = int(args.start * rate)
chunks = [mix.expand(2, -1)[None, :, first + i * LENGTH : first + (i + 1) * LENGTH] for i in range(args.chunks)]
assert all(c.shape[-1] == LENGTH for c in chunks), "chunks must be full; lower --start or --chunks"
if is_kim:
    encoder = NoEncoder(args.reference_device)
    separator = KimSeparator(kim(torch.float32, args.reference_device, "plain", 0, is_tiny))
else:
    encoder, separator = tiny(torch.float32) if is_tiny else load_small(torch.float32, args.reference_device)
with torch.inference_mode():
    expected = [separator(c.to(args.reference_device), encoder(c.to(args.reference_device)))[0].cpu() for c in chunks]
    if args.reference_device == "cuda" and not is_kim:  # what the published half precision costs by itself
        half = [m.to(torch.bfloat16) for m in (encoder, separator)]
        got = [half[1](c.cuda(), half[0](c.cuda()))[0].cpu() for c in chunks]
        print("published code, bf16 vs fp32:", {s: round(error_db(torch.cat([g[i] for g in got]),
              torch.cat([e[i] for e in expected])), 1) for i, s in enumerate(ORDER)})
        del half
del encoder, separator
torch.cuda.empty_cache()

report = {"song": args.song, "provider": args.provider, "ort": ort.__version__, "gpu_before": gpu_state(), "models": []}
for name in args.models:
    options = ort.SessionOptions()
    if args.provider == "dml":  # required by DirectML
        options.enable_mem_pattern = False
        options.execution_mode = ort.ExecutionMode.ORT_SEQUENTIAL
    else:
        options.intra_op_num_threads = 4
    providers = ["DmlExecutionProvider"] if args.provider == "dml" else []
    before, begin = dedicated_mib(), time.perf_counter()
    session = ort.InferenceSession(str(ROOT / "onnx" / name / "model.onnx"), options,
                                   providers=[*providers, "CPUExecutionProvider"])
    load_s, kind = time.perf_counter() - begin, np.float16 if "fp16" in name else np.float32
    outputs, times = [], []
    for chunk in chunks:
        mel, spectrum, z = network_inputs(chunk)
        feed = {"spectrum": spectrum.numpy().astype(kind)}
        if not is_kim:
            feed["mel"] = mel.numpy().astype(kind)
        for _ in range(args.runs):
            begin = time.perf_counter()
            masks = session.run(None, feed)[0]
            times.append(time.perf_counter() - begin)
        masks = torch.from_numpy(masks.astype(np.float32))
        outputs.append((without_dc if is_kim else apply_masks)(masks, z, LENGTH))
    entry = {"model": name, "load_s": round(load_s, 2), "first_run_s": round(times[0], 3),
             "median_run_s": round(float(np.median(times[1:] or times)), 3), "all_runs_s": [round(t, 3) for t in times],
             "gpu_dedicated_mib": round(dedicated_mib() - before), "finite": bool(all(o.isfinite().all() for o in outputs)),
             "error_db": {s: round(error_db(torch.cat([o[i] for o in outputs]), torch.cat([e[i] for e in expected])), 1)
                          for i, s in enumerate(ORDER)}}
    report["models"].append(entry)
    print(json.dumps(entry), flush=True)
    del session
report["gpu_after"] = gpu_state()
RESULTS.mkdir(exist_ok=True)
path = RESULTS / f"onnx-{args.provider}-{time.strftime('%Y%m%d-%H%M%S')}.json"
path.write_text(json.dumps(report, indent=1), encoding="utf-8")
print("wrote", path)
