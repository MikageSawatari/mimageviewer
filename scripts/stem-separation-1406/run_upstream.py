"""Runs the published code unchanged on songs and records time, memory and stems.

    python run_upstream.py --songs synthetic forget-it --settings medium high highest short-overlap
    python run_upstream.py --model kim --songs synthetic forget-it --settings medium short-overlap

A song is a folder ROOT/audio/<name>/ with mix.wav and, if known, true-<stem>.wav.
Uses the GPU: start it only through run-heavy.ps1 -Gpu.
"""
import argparse
import json
import time

import torch
from common import AUDIO, MODELS, RESULTS, STEMS, error_db, gpu_state
from stem_fission import StemSeparator, load_audio, save_wav
from stem_fission import pipeline

parser = argparse.ArgumentParser()
parser.add_argument("--songs", nargs="+", required=True)
parser.add_argument("--settings", nargs="+", default=["medium", "high"])
parser.add_argument("--model", choices=["small", "kim"], default="small")
parser.add_argument("--dtype", choices=["bf16", "fp16", "fp32"], default="bf16")
parser.add_argument("--repeat", type=int, default=2, help="timed runs per song; the fastest and all are recorded")
args = parser.parse_args()
dtype = {"bf16": torch.bfloat16, "fp16": torch.float16, "fp32": torch.float32}[args.dtype]


class Timed(StemSeparator):
    """The published pipeline, noting when each chunk was done."""

    def _separate_chunk(self, chunk):
        result = super()._separate_chunk(chunk)
        torch.cuda.synchronize()
        self.done.append(time.perf_counter() - self.started)
        return result


class ShortOverlap(Timed):
    """Chunks that only overlap by the 0.8 s cross-fade instead of by half (our idea, not a published setting)."""

    def _separate_song(self, mixture):
        fade = pipeline.CHUNK_LENGTH // 10
        hop, samples = pipeline.CHUNK_LENGTH - fade, mixture.shape[-1]
        padded = torch.nn.functional.pad(mixture, (fade, pipeline.CHUNK_LENGTH), mode="reflect")
        total, weight = torch.zeros(len(self.stems), *padded.shape), torch.zeros(padded.shape[-1])
        for start in range(0, fade + samples, hop):
            end = min(start + pipeline.CHUNK_LENGTH, padded.shape[-1])
            window = self._window(end - start, first=start == 0, last=end == padded.shape[-1])
            total[..., start:end] += (window * self._separate_chunk(padded[:, start:end].to(self.device))).cpu()
            weight[start:end] += window.cpu()
        names = [s for stems in self.separators for s in stems]
        return dict(zip(names, (total / weight)[..., fade : fade + samples]))


def build(cls, setting):
    quality = "medium" if setting == "short-overlap" else setting
    if args.model == "small":
        return cls.from_pretrained("v1-Small", quality=quality, device="cuda", dtype=dtype, weights_dir=MODELS)
    from kim_model import KimSeparator, NoEncoder, load_kim
    passes, overlap = pipeline.QUALITY[quality]
    return cls(NoEncoder("cuda"), {("vocals",): KimSeparator(load_kim(dtype, "cuda"))}, ("vocals",),
               passes=passes, overlap=overlap)


report = {"model": args.model, "before": gpu_state(), "dtype": args.dtype, "torch": torch.__version__, "runs": []}
for setting in args.settings:
    cls = ShortOverlap if setting == "short-overlap" else Timed
    torch.cuda.empty_cache()
    begin = time.perf_counter()
    model = build(cls, setting)
    torch.cuda.synchronize()
    load_seconds = time.perf_counter() - begin
    for song in args.songs:
        mix, rate = load_audio(AUDIO / song / "mix.wav")
        seconds, runs = mix.shape[1] / rate, []
        for _ in range(args.repeat):
            torch.cuda.reset_peak_memory_stats()
            state, model.done, model.started = gpu_state(), [], time.perf_counter()
            stems = model.separate(mix, rate)
            runs.append({"total_s": time.perf_counter() - model.started, "chunk_done_s": model.done,
                         "peak_allocated_mib": torch.cuda.max_memory_allocated() / 2**20,
                         "peak_reserved_mib": torch.cuda.max_memory_reserved() / 2**20, "gpu_before": state})
        prefix = "" if args.model == "small" else "kim-"
        folder = RESULTS / song / f"{prefix}{setting}-{args.dtype}"
        folder.mkdir(parents=True, exist_ok=True)
        quality, extra = {}, {}
        if "other" in stems:
            residual = mix.expand(2, -1) - sum(stems[s] for s in STEMS if s != "other")
            extra["other-residual"] = residual
            quality = {"sum_of_model_outputs_vs_mix_db": error_db(sum(stems.values()), mix.expand(2, -1)),
                       "other_model_vs_residual_db": error_db(stems["other"], residual)}
        for name, wave in {**stems, **extra}.items():
            save_wav(folder / f"{name}.wav", wave, rate)
        for name in stems:
            path = AUDIO / song / f"true-{name}.wav"
            if path.exists():
                truth = load_audio(path)[0].expand(2, -1)
                quality[f"sdr_{name}_db"] = -error_db(stems[name], truth)
                if name == "other":
                    quality["sdr_other-residual_db"] = -error_db(residual, truth)
        entry = {"song": song, "seconds": seconds, "setting": setting, "chunks": len(model.done),
                 "load_s": load_seconds, "best_total_s": min(r["total_s"] for r in runs), "runs": runs,
                 "quality": quality}
        report["runs"].append(entry)
        print(json.dumps({k: v for k, v in entry.items() if k != "runs"}, ensure_ascii=False), flush=True)
    del model
report["after"] = gpu_state()
RESULTS.mkdir(exist_ok=True)
path = RESULTS / f"upstream-{args.model}-{args.dtype}-{time.strftime('%Y%m%d-%H%M%S')}.json"
path.write_text(json.dumps(report, indent=1, ensure_ascii=False), encoding="utf-8")
print("wrote", path)
