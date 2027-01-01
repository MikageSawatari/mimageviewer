"""Writes the inputs and the CPU references that kit_bench.py needs, so that the other PC needs no PyTorch.

    python prepare_kit_data.py <folder> [--references small kim] [--mix <wav>]

The self-made song is the default and the only one that may go to another PC.
The references are the published code (small) and the PyTorch model (kim), fp32, CPU.
"""
import argparse
import json
from pathlib import Path

import numpy as np
import torch
from common import AUDIO
from kim_model import KimSeparator, load_kim
from portable_model import load_small, network_inputs
from stem_fission import load_audio

LENGTH, HOP = 8 * 44100, 8 * 44100 * 9 // 10  # chunks overlap by the 0.8 s cross-fade only
CHECKED = (3, 13)  # the chunks whose output is compared; both have the voice

parser = argparse.ArgumentParser()
parser.add_argument("folder", type=Path)
parser.add_argument("--references", nargs="*", default=["small", "kim"])
parser.add_argument("--mix", type=Path, default=AUDIO / "synthetic-3min" / "mix.wav")
args = parser.parse_args()
torch.set_num_threads(4)
args.folder.mkdir(parents=True, exist_ok=True)
mix, rate = load_audio(args.mix)
count = -(-(mix.shape[-1] + LENGTH - HOP) // HOP)
padded = torch.nn.functional.pad(mix, (LENGTH - HOP, LENGTH), mode="reflect")[:, : (count - 1) * HOP + LENGTH]
chunks = [padded[None, :, i * HOP : i * HOP + LENGTH] for i in range(count)]
with torch.inference_mode():
    np.save(args.folder / "audio.npy", padded.numpy())
    np.save(args.folder / "mel.npy", torch.cat([network_inputs(c)[0] for c in chunks]).numpy())
    for family in args.references:
        if family == "small":
            encoder, separator = load_small()
            run = lambda c: separator(c, encoder(c))[0]
        else:
            model = KimSeparator(load_kim(norm="plain"))
            run = lambda c: model(c, None)[0]
        np.save(args.folder / f"reference-{family}.npy", torch.stack([run(chunks[i]) for i in CHECKED]).numpy())
        print("reference", family, flush=True)
info = {"seconds": mix.shape[-1] / rate, "chunks": count, "hop": HOP, "length": LENGTH, "checked": CHECKED,
        "stems": {"small": ["drums", "bass", "other", "vocals"], "kim": ["vocals"]}}
(args.folder / "info.json").write_text(json.dumps(info, indent=1), encoding="utf-8")
print(info)
