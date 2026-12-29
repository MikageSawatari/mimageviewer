"""CPU check with tiny random weights: the rewritten network must give the published network's output.

The tiny network hardly reacts to its spectrum (another sound changes its masks by -129 dB), so this check alone missed
a wrong channel order once. It therefore also compares the inputs themselves; check_real.py uses the real weights.
"""
import copy

import torch
from common import error_db
from portable_model import PortableSmall, apply_masks, network_inputs
from stem_fission.encoder import AudioEncoder, EncoderConfig
from stem_fission.separator import Separator, SeparatorConfig

torch.set_num_threads(4)
torch.manual_seed(0)
encoder = AudioEncoder(EncoderConfig(dim=128, depth=2, heads=2))
separator = Separator(SeparatorConfig(stems=4, dim=16, heads=2, bands=6, spectral_dim=8, spectral_heads=2,
                                      feature_layers=3, strides=(1, 2, 4, 8, 8, 4, 2, 1), conv_kernel=9, value_gain=True))
for module in (encoder, separator):
    for p in module.requires_grad_(False).parameters():
        p.normal_(std=0.1)
seen = []
separator.encoder.register_forward_pre_hook(lambda module, inputs: seen.append(inputs[0]))
chunk = 0.2 * torch.randn(1, 2, 8 * 44100)
silence = torch.zeros_like(chunk)
silence[..., :44100] = chunk[..., :44100]
with torch.inference_mode():
    for name, audio in (("noise", chunk), ("mostly silence", silence)):
        expected = separator(audio, encoder(audio))[0]
        mel, spectrum, z = network_inputs(audio)
        assert torch.equal(spectrum, seen[-1]), "the network does not get the published input"
        for norm in ("plain", "fp32", "safe"):
            for slices in (1, 4):
                model = PortableSmall(copy.deepcopy(encoder), copy.deepcopy(separator), norm=norm, slices=slices)
                got = apply_masks(model(mel, spectrum), z, audio.shape[-1])
                print(f"{name:15} norm={norm:5} slices={slices}: difference {error_db(got, expected):.1f} dB")
