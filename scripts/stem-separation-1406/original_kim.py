"""Runs the code that our Kim version was rewritten from, unchanged, without its extra packages.

ROOT/src/refs holds zf_mel_band_roformer.py and zf_attend.py. The few functions they use of einops, librosa,
rotary_embedding_torch and beartype are spelled out here.
"""
import importlib.util
import re
import sys
import types

import numpy as np
import torch
from common import ROOT
from kim_model import CHECKPOINT


def parse(side):
    return [t[1:-1].split() if t[0] == "(" else [t] for t in re.findall(r"\([^)]*\)|\S+", side)]


def expand(groups, tensor_dims):
    """Replaces '...' by as many names as the tensor has dimensions left."""
    if ["..."] in groups:
        i = groups.index(["..."])
        extra = [[f"_{n}"] for n in range(tensor_dims - len(groups) + 1)]
        groups = groups[:i] + extra + groups[i + 1 :]
    return groups


def rearrange(x, pattern, reduction=None, **sizes):
    left, right = (parse(s) for s in pattern.split("->"))
    count = len(left)
    left = expand(left, x.ndim)
    extra = [[f"_{n}"] for n in range(len(left) - count + 1)] if ["..."] in right else []
    right = [g for group in right for g in (extra if group == ["..."] else [group])]
    sizes = dict(sizes)
    shape = []
    for group, size in zip(left, x.shape, strict=True):
        names = [n for n in group if n != "1"]
        unknown = [n for n in names if n not in sizes]
        known = int(np.prod([sizes[n] for n in names if n in sizes]))
        assert len(unknown) <= 1
        for n in unknown:
            sizes[n] = size // known
        assert int(np.prod([sizes[n] for n in names])) == size
        shape += [sizes[n] for n in names]
    names = [n for g in left for n in g if n != "1"]
    x = x.reshape(shape)
    wanted = [n for g in right for n in g if n != "1"]
    if reduction:
        x = x.sum([i for i, n in enumerate(names) if n not in wanted])
        names = [n for n in names if n in wanted]
    for n in wanted:  # repeat
        if n not in names:
            x, names = x.unsqueeze(0).expand(sizes[n], *x.shape), [n, *names]
    x = x.permute([names.index(n) for n in wanted])
    return x.reshape([int(np.prod([sizes[n] for n in g if n != "1"])) for g in right])


def pack(tensors, pattern):
    (x,), tail = tensors, len(pattern.split()) - 1 - pattern.split().index("*")
    head = pattern.split().index("*")
    middle = x.shape[head : x.ndim - tail]
    return x.reshape(*x.shape[:head], -1, *x.shape[x.ndim - tail :]), [middle]


def unpack(x, shapes, pattern):
    head = pattern.split().index("*")
    return [x.reshape(*x.shape[:head], *shapes[0], *x.shape[head + 1 :])]


def mel(sr, n_fft, n_mels):
    """librosa.filters.mel with its defaults (Slaney scale and norm)."""
    to_mel = lambda f: np.where(f >= 1000, 15 + np.log(np.maximum(f, 1e-9) / 1000) / (np.log(6.4) / 27), f * 3 / 200)
    to_hz = lambda m: np.where(m >= 15, 1000 * np.exp(np.log(6.4) / 27 * (m - 15)), m * 200 / 3)
    points = to_hz(np.linspace(to_mel(np.array(0.0)), to_mel(np.array(sr / 2)), n_mels + 2))
    steps, ramps = np.diff(points), points[:, None] - np.fft.rfftfreq(n_fft, 1 / sr)
    table = np.maximum(0, np.minimum(-ramps[:-2] / steps[:-1, None], ramps[2:] / steps[1:, None]))
    return (table * (2 / (points[2:] - points[:-2]))[:, None]).astype(np.float32)


class RotaryEmbedding(torch.nn.Module):
    def __init__(self, dim):
        super().__init__()
        self.freqs = torch.nn.Parameter(1.0 / 10000 ** (torch.arange(0, dim, 2)[: dim // 2].float() / dim))

    def rotate_queries_or_keys(self, x):
        angle = (torch.arange(x.shape[-2])[:, None] * self.freqs).repeat_interleave(2, -1)
        a, b = x.unflatten(-1, (-1, 2)).unbind(-1)
        return x * angle.cos() + torch.stack((-b, a), -1).flatten(-2) * angle.sin()


def load_original():
    def module(name, **content):
        sys.modules[name] = types.ModuleType(name)
        vars(sys.modules[name]).update(content)

    module("einops", rearrange=rearrange, repeat=rearrange, pack=pack, unpack=unpack,
           reduce=lambda x, pattern, how: rearrange(x, pattern, how))
    module("einops.layers")
    module("einops.layers.torch", Rearrange=None)
    filters = types.SimpleNamespace(mel=mel)
    module("librosa", filters=filters)
    module("rotary_embedding_torch", RotaryEmbedding=RotaryEmbedding)
    import typing
    module("beartype", beartype=lambda f: f)
    module("beartype.typing", Tuple=typing.Tuple, Optional=typing.Optional, List=typing.List, Callable=typing.Callable)
    module("models")
    module("models.bs_roformer")
    for name, file in (("models.bs_roformer.attend", "zf_attend.py"), ("original_kim_source", "zf_mel_band_roformer.py")):
        spec = importlib.util.spec_from_file_location(name, ROOT / "src" / "refs" / file)
        sys.modules[name] = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(sys.modules[name])
    # the values of kim.yaml
    model = sys.modules["original_kim_source"].MelBandRoformer(
        dim=384, depth=6, stereo=True, num_stems=1, time_transformer_depth=1, freq_transformer_depth=1, num_bands=60,
        dim_head=64, heads=8, attn_dropout=0, ff_dropout=0, flash_attn=True, dim_freqs_in=1025, sample_rate=44100,
        stft_n_fft=2048, stft_hop_length=441, stft_win_length=2048, stft_normalized=False, mask_estimator_depth=2)
    state = torch.load(CHECKPOINT, map_location="cpu", weights_only=True)
    print("weights:", model.load_state_dict(state, strict=True))
    return model.eval().requires_grad_(False)
