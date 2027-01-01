"""Shared paths and helpers for the stem separation trial (backlog 1.1406). Research only."""
import math
import os
import subprocess
import sys
from pathlib import Path

ROOT = Path(os.environ.get("MIV_STEM_ROOT", r"G:\home\miv-stem-fission"))
UPSTREAM = ROOT / "src" / "upstream"
MODELS = ROOT / "models"
AUDIO = ROOT / "audio"
RESULTS = ROOT / "results"
STEMS = ("vocals", "drums", "bass", "other")
sys.path.insert(0, str(UPSTREAM))
if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8")


def db(ratio: float) -> float:
    return 10 * math.log10(ratio) if ratio > 0 else -math.inf


def error_db(estimate, reference) -> float:
    """Energy of the difference relative to the reference, in dB (lower is better)."""
    e, r = estimate.double(), reference.double()
    return db(float((e - r).square().sum() / r.square().sum().clamp(min=1e-20)))


def gpu_state() -> dict:
    """What the GPU was doing, so that every timing says what ran next to it."""
    fields = "memory.used,utilization.gpu,clocks.gr,power.draw"
    out = subprocess.run(["nvidia-smi", f"--query-gpu={fields}", "--format=csv,noheader,nounits"],
                         capture_output=True, text=True).stdout.strip()
    apps = subprocess.run(["nvidia-smi", "--query-compute-apps=pid,process_name,used_memory",
                           "--format=csv,noheader"], capture_output=True, text=True).stdout.split("\n")
    # Builds and tests of other sessions, and the CPU load, decide whether a timing can be trusted.
    query = ("(Get-CimInstance Win32_Processor | Measure-Object LoadPercentage -Average).Average; "
             "(Get-Process cargo,rustc,link,cl,cargo-nextest,ffmpeg,ninja -ErrorAction SilentlyContinue).Name")
    cpu, *heavy = subprocess.run(["powershell", "-NoProfile", "-Command", query], capture_output=True,
                                 text=True).stdout.split() or ["?"]
    names = sorted({Path(a.split(",")[1].strip()).name for a in apps if a.count(",") >= 2})
    return {"memory_mib,util_pct,clock_mhz,power_w": out, "cpu_pct": cpu,
            "heavy_jobs": sorted(set(heavy)), "gpu_apps": len(names)}
