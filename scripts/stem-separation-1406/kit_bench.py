"""Times one ONNX model with DirectML on another PC. Needs only NumPy and ONNX Runtime (no PyTorch, no network).

    python kit_bench.py --kit <folder> --model kim-fp16-safe-s4 --out <folder> [--budget 60] [--provider cpu]

One process per model, so a crash or a lost GPU cannot spoil the next one. Everything that goes wrong is written to
the result file, which is saved after every step.
"""
import argparse
import ctypes
import json
import os
import subprocess
import threading
import time
import traceback
from ctypes import wintypes
from pathlib import Path

parser = argparse.ArgumentParser()
parser.add_argument("--kit", type=Path, required=True)
parser.add_argument("--model", required=True)
parser.add_argument("--out", type=Path, required=True)
parser.add_argument("--budget", type=float, default=60, help="seconds for the timed pass over the song")
parser.add_argument("--provider", choices=["dml", "cpu"], default="dml")
parser.add_argument("--checks-only", action="store_true", help="only the chunks that have a reference")
args = parser.parse_args()
args.out.mkdir(parents=True, exist_ok=True)
result = {"model": args.model, "provider": args.provider, "started": time.strftime("%Y-%m-%d %H:%M:%S"), "step": "start"}


def save(step=None):
    if step:
        result["step"] = step
    path = args.out / f"{args.model}-{args.provider}.json"
    path.write_text(json.dumps(result, indent=1), encoding="utf-8")


# DXGI: which adapter is the NVIDIA one, and how much of its memory this process uses -------------------------
class Guid(ctypes.Structure):
    _fields_ = [("a", wintypes.DWORD), ("b", wintypes.WORD), ("c", wintypes.WORD), ("d", ctypes.c_ubyte * 8)]

    def __init__(self, text):
        super().__init__()
        ctypes.oledll.ole32.CLSIDFromString(text, ctypes.byref(self))


class AdapterDesc(ctypes.Structure):
    _fields_ = [("name", ctypes.c_wchar * 128), ("vendor", ctypes.c_uint), ("device", ctypes.c_uint),
                ("subsys", ctypes.c_uint), ("revision", ctypes.c_uint), ("dedicated", ctypes.c_size_t),
                ("system", ctypes.c_size_t), ("shared", ctypes.c_size_t), ("luid", ctypes.c_longlong)]


class MemoryInfo(ctypes.Structure):
    _fields_ = [("budget", ctypes.c_ulonglong), ("usage", ctypes.c_ulonglong),
                ("available", ctypes.c_ulonglong), ("reserved", ctypes.c_ulonglong)]


def call(obj, index, *arguments):
    """Calls a COM method by its position in the interface."""
    table = ctypes.cast(obj, ctypes.POINTER(ctypes.POINTER(ctypes.c_void_p))).contents
    types = [ctypes.c_void_p] + [type(a) if isinstance(a, ctypes._SimpleCData) else ctypes.c_void_p for a in arguments]
    return ctypes.WINFUNCTYPE(ctypes.c_long, *types)(table[index])(obj, *arguments)


def adapters():
    factory, found = ctypes.c_void_p(), []
    guid = Guid("{770aae78-f26f-4dba-a829-253c83d1b387}")  # IDXGIFactory1
    ctypes.oledll.dxgi.CreateDXGIFactory1(ctypes.byref(guid), ctypes.byref(factory))
    while True:
        adapter, desc = ctypes.c_void_p(), AdapterDesc()
        if call(factory, 7, ctypes.c_uint(len(found)), ctypes.byref(adapter)):  # EnumAdapters
            return found
        call(adapter, 8, ctypes.byref(desc))  # GetDesc
        found.append((adapter, desc))


class MemoryWatch(threading.Thread):
    """Highest dedicated and shared GPU memory of this process, polled every 20 ms."""

    def __init__(self, adapter):
        super().__init__(daemon=True)
        self.adapter3, self.peak, self.running = ctypes.c_void_p(), [0, 0], True
        guid = Guid("{645967a4-1392-4310-a798-8053ce3e93fd}")  # IDXGIAdapter3
        assert call(adapter, 0, ctypes.byref(guid), ctypes.byref(self.adapter3)) == 0, "no IDXGIAdapter3"

    def read(self):
        values = []
        for group in (0, 1):  # dedicated, shared
            info = MemoryInfo()
            call(self.adapter3, 14, ctypes.c_uint(0), ctypes.c_uint(group), ctypes.byref(info))
            values.append(info)
        return values

    def run(self):
        while self.running:
            self.peak = [max(p, v.usage) for p, v in zip(self.peak, self.read())]
            time.sleep(0.02)


def nvidia():
    fields = ("name,driver_version,memory.total,memory.used,utilization.gpu,clocks.gr,power.draw,temperature.gpu,"
              "pstate,enforced.power.limit")
    try:
        return subprocess.run(["nvidia-smi", f"--query-gpu={fields}", "--format=csv,noheader"], capture_output=True,
                              text=True, timeout=20).stdout.strip()
    except (OSError, subprocess.TimeoutExpired) as error:
        return repr(error)


def nodes_by_provider(path):
    """Counts the nodes that ran on the GPU and on the CPU, from the profile of one run."""
    counts = {}
    for event in json.loads(Path(path).read_text(encoding="utf-8")):
        provider = event.get("args", {}).get("provider")
        if event.get("cat") == "Node" and provider and event["name"].endswith("_kernel_time"):
            entry = counts.setdefault(provider, {"nodes": 0, "ms": 0.0, "types": {}})
            entry["nodes"] += 1
            entry["ms"] = round(entry["ms"] + event["dur"] / 1000, 1)
            kind = event["args"].get("op_name", "?")
            entry["types"][kind] = entry["types"].get(kind, 0) + 1
    os.remove(path)
    return counts


save()
try:
    import numpy as np
    import onnxruntime as ort
    ort.disable_telemetry_events()

    WINDOW = 0.5 - 0.5 * np.cos(2 * np.pi * np.arange(2048) / 2048)

    def forward(chunk):
        """STFT of [2, samples] as in the published code: [2, frames, 1025] complex."""
        x = np.pad(chunk.astype(np.float64), ((0, 0), (1024, 1024)), mode="reflect")
        frames = np.lib.stride_tricks.sliding_window_view(x, 2048, axis=-1)[:, ::441]
        return np.fft.rfft(frames * WINDOW)

    def backward(spectrum, samples):
        """Inverse of forward() for [n, frames, 1025]."""
        frames = np.fft.irfft(spectrum, 2048) * WINDOW
        total = np.zeros((len(frames), 2048 + 441 * (frames.shape[1] - 1)))
        weight = np.zeros(total.shape[1])
        for i in range(frames.shape[1]):
            total[:, i * 441 : i * 441 + 2048] += frames[:, i]
            weight[i * 441 : i * 441 + 2048] += WINDOW**2
        return (total[:, 1024 : 1024 + samples] / weight[1024 : 1024 + samples]).astype(np.float32)

    family = args.model.split("-")[0]
    kind = np.float16 if "-fp16-" in args.model else np.float32
    info = json.loads((args.kit / "data" / "info.json").read_text(encoding="utf-8"))
    audio, mel = np.load(args.kit / "data" / "audio.npy"), np.load(args.kit / "data" / "mel.npy")
    reference = np.load(args.kit / "data" / f"reference-{family}.npy")
    names, length = info["stems"][family], info["length"]

    def prepare(i):
        z = forward(audio[:, i * info["hop"] : i * info["hop"] + length])
        spectrum = np.stack((z.real, z.imag), 1).reshape(1, 4, *z.shape[1:]).astype(kind)
        return z, {"spectrum": spectrum} if family == "kim" else {"spectrum": spectrum, "mel": mel[i : i + 1].astype(kind)}

    def finish(masks, z):
        masks = masks[0].astype(np.float32).reshape(2, len(names), 2, *z.shape[1:])
        if family == "kim":
            z = z.copy()
            z[..., 0] = 0
        out = ((masks[0] + 1j * masks[1]) * z).reshape(-1, *z.shape[1:])
        return backward(out, length).reshape(len(names), 2, length)

    options, watch = ort.SessionOptions(), None
    options.log_severity_level = 3
    options.enable_profiling = True
    options.profile_file_prefix = str(args.out / f"profile-{args.model}")
    providers = ["CPUExecutionProvider"]
    result.update(ort=ort.__version__, numpy=np.__version__, gpu_before=nvidia())
    if args.provider == "dml":
        options.enable_mem_pattern = False  # both required by DirectML
        options.execution_mode = ort.ExecutionMode.ORT_SEQUENTIAL
        found = adapters()
        result["adapters"] = [[d.name, hex(d.vendor), round(d.dedicated / 2**20)] for _, d in found]
        index = next(i for i, (_, d) in enumerate(found) if d.vendor == 0x10DE)  # a laptop also has a built-in GPU
        result["device_id"] = index
        providers = [("DmlExecutionProvider", {"device_id": str(index)}), *providers]
        watch = MemoryWatch(found[index][0])
        result["budget_mib"] = round(watch.read()[0].budget / 2**20)
        watch.start()
    else:
        options.intra_op_num_threads = 4

    def memory():
        if watch:
            result["peak_dedicated_mib"], result["peak_shared_mib"] = (round(v / 2**20) for v in watch.peak)

    save("load")
    begin = time.perf_counter()
    session = ort.InferenceSession(str(args.kit / "onnx" / args.model / "model.onnx"), options, providers=providers)
    result["load_s"] = round(time.perf_counter() - begin, 2)
    result["providers"] = session.get_providers()
    memory()

    save("first run")
    outputs, runs = {}, []
    for order, i in enumerate(info["checked"]):
        z, feed = prepare(i)
        begin = time.perf_counter()
        masks = session.run(None, feed)[0]
        runs.append(round(time.perf_counter() - begin, 3))
        if order == 0:
            result["nodes"] = nodes_by_provider(session.end_profiling())
        outputs[i] = finish(masks, z)
        result["check_runs_s"] = runs
        memory()
        save("compare")
    got = np.stack([outputs[i] for i in info["checked"]]).astype(np.float64)
    result["finite"] = bool(np.isfinite(got).all())
    # Difference from the fp32 result of the CPU on the other PC. Lower is better; about 0 dB means a different sound.
    # The level of each part says whether its number means anything: a nearly silent part gives a large one.
    difference = ((got - reference) ** 2).sum((0, 2, 3))
    energy = (reference.astype(np.float64) ** 2).sum((0, 2, 3))
    whole = sum(float((audio[:, i * info["hop"] : i * info["hop"] + length].astype(np.float64) ** 2).sum()) for i in info["checked"])
    with np.errstate(divide="ignore", invalid="ignore"):
        result["difference_db"] = {n: round(float(10 * np.log10(d / e)), 1) for n, d, e in zip(names, difference, energy)}
        result["difference_vs_song_db"] = {n: round(float(10 * np.log10(d / whole)), 1) for n, d in zip(names, difference)}
        result["part_level_vs_song_db"] = {n: round(float(10 * np.log10(e / whole)), 1) for n, e in zip(names, energy)}

    if not args.checks_only:
        save("song")
        network, begin, done = [], time.perf_counter(), 0
        for i in range(info["chunks"]):
            z, feed = prepare(i)
            before = time.perf_counter()
            masks = session.run(None, feed)[0]
            network.append(time.perf_counter() - before)
            finish(masks, z)
            done += 1
            if time.perf_counter() - begin > args.budget:
                break
        total, share = time.perf_counter() - begin, info["chunks"] / done
        result["song"] = {"seconds_of_music": info["seconds"], "chunks": info["chunks"], "chunks_done": done,
                          "whole_song_measured": done == info["chunks"],
                          "network_s": round(sum(network) * share, 2), "with_numpy_pre_and_post_s": round(total * share, 2),
                          "median_chunk_s": round(float(np.median(network)), 3), "slowest_chunk_s": round(max(network), 3),
                          "chunk_s": [round(t, 3) for t in network]}
        memory()
    result["gpu_after"] = nvidia()
    save("done")
except BaseException as error:  # also DirectML errors such as "device removed" or "not enough memory"
    result["error"] = f"{type(error).__name__}: {error}"[:2000]
    result["trace"] = traceback.format_exc()[-3000:]
    try:
        result["gpu_after"] = nvidia()
        memory()
    except Exception:
        pass
    save()
brief = {k: result.get(k) for k in ("model", "step", "load_s", "check_runs_s", "difference_db", "peak_dedicated_mib", "error")}
brief["song_s"] = result.get("song", {}).get("network_s")
print(json.dumps(brief), flush=True)
os._exit(1 if "error" in result else 0)  # a broken GPU driver state can hang the normal exit
