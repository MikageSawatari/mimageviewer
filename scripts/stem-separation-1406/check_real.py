"""Compares the rewritten networks with the published code on the CPU, with the real weights (fp32, one chunk).

    python check_real.py small|kim      (the second reference for kim is PyTorch's own attention)
"""
import sys
import time

import torch
from common import AUDIO, STEMS, error_db
from kim_model import KimSeparator, load_kim
from portable_model import PortableSmall, apply_masks, load_small, network_inputs
from stem_fission import load_audio

torch.set_num_threads(4)
mix, rate = load_audio(AUDIO / "synthetic" / "mix.wav")
chunk = mix.expand(2, -1)[None, :, 10 * rate : 18 * rate]
family = sys.argv[1]
with torch.inference_mode():
    begin = time.perf_counter()
    if family == "kim":
        expected = KimSeparator(load_kim(norm="plain", slices=0))(chunk, None)[0]
        got = KimSeparator(load_kim(norm="plain", slices=1))(chunk, None)[0]
        names = ("vocals",)
    else:
        encoder, separator = load_small()
        expected, names = separator(chunk, encoder(chunk))[0], ("drums", "bass", "other", "vocals")
        print("published", round(time.perf_counter() - begin, 1), "s", flush=True)
        mel, spectrum, z = network_inputs(chunk)
        got = apply_masks(PortableSmall(encoder, separator, norm="plain").eval()(mel, spectrum), z, chunk.shape[-1])
print(family, {n: round(error_db(got[i], expected[i]), 1) for i, n in enumerate(names)},
      "peaks", [round(float(e.abs().max()), 3) for e in expected], round(time.perf_counter() - begin, 1), "s")
