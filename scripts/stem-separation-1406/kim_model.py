"""Kim's Mel-Band RoFormer (vocals only), for comparison with v1-Small.

Weights: Hugging Face KimberleyJSN/melbandroformer (model page: MIT; no statement about the training data).
The structure was re-written from two MIT projects, without their extra packages (einops, librosa, ...):
  ZFTurbo/Music-Source-Separation-Training, models/bs_roformer/mel_band_roformer.py and
  configs/KimberleyJensen/config_vocals_mel_band_roformer_kj.yaml, Copyright (c) 2024 Roman Solovyev
  lucidrains/BS-RoFormer, Copyright (c) 2023 Phil Wang
Like PortableSmall it maps a spectrogram to masks, so it can be exported to ONNX as it is.
"""
import torch
import torch.nn.functional as F
from torch import nn
from torchaudio.functional import melscale_fbanks

from common import ROOT
from portable_model import Rms, apply_masks, attend, network_inputs, rotate, tables

CHECKPOINT = ROOT / "models-kim" / "MelBandRoformer.ckpt"
FREQS, HEAD = 1025, 64


def rms(dim, mode):
    return Rms(nn.RMSNorm(dim, eps=1e-24), mode)


def band_table(bands):
    """Which frequency bins each mel band reads, [bands, 1025]."""
    table = melscale_fbanks(FREQS, 0.0, 22050.0, bands, 44100, "slaney", "slaney").T > 0
    table[0, 0] = table[-1, -1] = True  # as in the source: they are outside every triangle
    assert table.any(0).all()
    return table


class Attention(nn.Module):
    def __init__(self, dim, heads, mode):
        super().__init__()
        self.heads, self.norm = heads, rms(dim, mode)
        self.to_qkv = nn.Linear(dim, 3 * heads * HEAD, bias=False)
        self.to_gates = nn.Linear(dim, heads)
        self.to_out = nn.Sequential(nn.Linear(heads * HEAD, dim, bias=False))

    def forward(self, x, table, slices):
        x = self.norm(x)
        q, k, v = self.to_qkv(x).unflatten(-1, (3, self.heads, HEAD)).permute(2, 0, 3, 1, 4)
        q, k = rotate(q, table), rotate(k, table)
        y = F.scaled_dot_product_attention(q, k, v) if slices == 0 else attend(q, k, v, slices=slices)
        return self.to_out((y.transpose(1, 2) * self.to_gates(x).sigmoid().unsqueeze(-1)).flatten(-2))


class Block(nn.Module):
    def __init__(self, dim, heads, mode):
        super().__init__()
        self.attention, self.norm = Attention(dim, heads, mode), rms(dim, mode)
        self.feed = nn.Sequential(rms(dim, mode), nn.Linear(dim, 4 * dim), nn.GELU(), nn.Linear(4 * dim, dim))

    def forward(self, x, table, slices):
        x = x + self.attention(x, table, slices)
        return self.norm(x + self.feed(x))


class Kim(nn.Module):
    """slices=0 uses PyTorch's own attention; 1 or more spells it out for ONNX."""

    def __init__(self, dim=384, depth=6, heads=8, bands=60, *, norm="safe", slices=0, frames=801):
        super().__init__()
        table = band_table(bands)
        self.sizes = [4 * int(n) for n in table.sum(1)]  # stereo x (real, imaginary)
        self.split = nn.ModuleList(nn.Sequential(rms(n, norm), nn.Linear(n, dim)) for n in self.sizes)
        self.time = nn.ModuleList(Block(dim, heads, norm) for _ in range(depth))
        self.band = nn.ModuleList(Block(dim, heads, norm) for _ in range(depth))
        self.mask = nn.ModuleList(nn.Sequential(nn.Linear(dim, 4 * dim), nn.Tanh(), nn.Linear(4 * dim, 4 * dim),
                                                nn.Tanh(), nn.Linear(4 * dim, 2 * n), nn.GLU(-1)) for n in self.sizes)
        self.slices, self.frames, self.bands = slices, frames, bands
        self.register_buffer("read", table.nonzero()[:, 1], persistent=False)
        # Every bin is in one or two bands: average their masks by looking both up.
        where = [(self.read == f).nonzero()[:, 0] for f in range(FREQS)]
        assert max(map(len, where)) <= 2
        self.register_buffer("first", torch.stack([w[0] for w in where]), persistent=False)
        self.register_buffer("last", torch.stack([w[-1] for w in where]), persistent=False)
        self.frequencies = 10000 ** (-torch.arange(0, HEAD, 2) / HEAD)
        self.tables = {}

    def prepare(self, dtype, device):
        self.to(device, dtype).eval().requires_grad_(False)
        for n in (self.frames, self.bands):
            table = tables(torch.outer(torch.arange(n), self.frequencies.cpu()), dtype)
            self.tables[n] = tuple(t.to(device) for t in table)
        return self

    def forward(self, spectrum):
        """Maps [1, 4 = (channel, real/imag), frames, freqs] to masks [1, 4 = (real/imag, channel), frames, freqs]."""
        x = spectrum.unflatten(1, (2, 2)).permute(0, 3, 4, 1, 2)[:, :, self.read].flatten(2)
        x = torch.stack([f(part) for f, part in zip(self.split, x.split(self.sizes, -1))], 2)
        for time, band in zip(self.time, self.band):
            x = time(x.transpose(1, 2).flatten(0, 1), self.tables[self.frames], self.slices)
            x = x.unflatten(0, (1, self.bands)).transpose(1, 2)
            x = band(x.flatten(0, 1), self.tables[self.bands], self.slices).unflatten(0, (1, self.frames))
        masks = torch.cat([f(x[:, :, i]) for i, f in enumerate(self.mask)], -1).unflatten(-1, (-1, 2, 2))
        masks = (masks[:, :, self.first] + masks[:, :, self.last]) * 0.5
        return masks.permute(0, 4, 3, 1, 2).flatten(1, 2)


def renamed(name):
    """Maps a checkpoint name to ours; None for the fixed rotary frequencies."""
    p = name.split(".")
    if "rotary_embed" in p:
        return None
    if p[0] == "layers":
        block, rest = f"{('time', 'band')[int(p[2])]}.{p[1]}", p[3:]
        if rest[0] == "norm":
            return f"{block}.norm.weight"
        if rest[2] == "0":
            tail = ".".join(rest[3:]).replace("gamma", "weight")
            return f"{block}.attention.{tail}"
        return f"{block}.feed.{ {'0': 0, '1': 1, '4': 3}[rest[4]] }.{rest[5].replace('gamma', 'weight')}"
    if p[0] == "band_split":
        return f"split.{p[2]}.{p[3]}.{p[4].replace('gamma', 'weight')}"
    return f"mask.{p[3]}.{p[5]}.{p[6]}"


def load_kim(dtype=torch.float32, device="cpu", **options):
    state = torch.load(CHECKPOINT, map_location="cpu", weights_only=True)
    model = Kim(**options)
    for name, value in state.items():
        if name.endswith("rotary_embed.freqs"):
            assert torch.allclose(value, model.frequencies, rtol=1e-5), "unexpected rotary frequencies"
    # strict: every band must have exactly the width that the weights were trained with
    model.load_state_dict({new: v for old, v in state.items() if (new := renamed(old))}, strict=True)
    return model.prepare(dtype, device)


class KimSeparator(nn.Module):
    """Lets the published Stem Fission pipeline (chunks, cross-fades) run this model."""

    def __init__(self, model):
        super().__init__()
        self.model = model

    def forward(self, mixture, features, passes=1):
        _, spectrum, z = network_inputs(mixture)
        dtype = next(self.model.parameters()).dtype
        return without_dc(self.model(spectrum.to(dtype)), z, mixture.shape[-1]).unsqueeze(0)


def without_dc(masks, z, samples):
    z = z.clone()
    z[..., 0] = 0  # the source code drops the lowest bin of its output
    return apply_masks(masks, z, samples, stems=1)


class NoEncoder(nn.Module):
    def __init__(self, device):
        super().__init__()
        self.device_holder = nn.Parameter(torch.zeros(1, device=device), requires_grad=False)

    def forward(self, audio):
        return None
