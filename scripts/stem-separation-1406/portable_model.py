"""The v1-Small network rewritten for ONNX / DirectML, on top of the published modules and weights.

Differences from the published code, all outside or neutral to the maths:
  * STFT, iSTFT, resampling and the mel filter are not in the network. Inputs are the normalized log-mel
    [1, 800, 128] and the mixture spectrogram as real numbers [1, 4 = (channel, real/imag), 801, 1025] (note the
    order: it differs from that of the output); the output is the masks
    [1, 16, 801, 1025] = (real/imag, stem, channel).
  * Rotary embeddings use real cos/sin tables instead of complex numbers.
  * RMSNorm is spelled out. In half precision the published eps (1e-24) is 0 and squares overflow above 256,
    so "safe" first divides by the largest magnitude, which cancels out again.
  * Attention is spelled out and can be cut into slices to limit the largest tensor.
  * GLU cuts its input with two Slice operations (see glu).
"""
import math

import torch
import torch.nn.functional as F
from torch import nn

import common  # noqa: F401  (adds the published code to sys.path)
from stem_fission import encoder as enc
from stem_fission import separator as sep


class Rms(nn.Module):
    def __init__(self, source: nn.RMSNorm, mode: str) -> None:
        super().__init__()
        self.weight, self.eps, self.mode = source.weight, source.eps, mode

    def forward(self, x):
        if self.mode == "plain":
            return x / (x.square().mean(-1, keepdim=True) + self.eps).sqrt() * self.weight
        if self.mode == "fp32":  # the norm alone runs in full precision
            y = x.float()
            return (y / (y.square().mean(-1, keepdim=True) + self.eps).sqrt()).to(x.dtype) * self.weight
        peak = x.abs().amax(-1, keepdim=True).clamp(min=6.2e-5)  # smallest normal half
        y = x / peak
        eps = self.eps if self.eps > 1e-12 else 0.0
        if eps:  # keep the 1e-6 of the spectral layers, on the original scale
            extra = (math.sqrt(eps) / peak).clamp(max=200.0).square()
            return y / (y.square().mean(-1, keepdim=True) + extra).sqrt() * self.weight
        return y / y.square().mean(-1, keepdim=True).clamp(min=1e-7).sqrt() * self.weight


def glu(x, dim=-1):
    """F.glu without the ONNX Split operation.

    DirectML 1.15.4 in ONNX Runtime 1.24.4 computes "a, b = Split(x); a * Sigmoid(b)" as b * Sigmoid(b) when it
    fuses the graph: it seems to take the two outputs of one Split for the same tensor. check_directml_glu.py
    shows it with 32 numbers. Slices are not affected.
    """
    half = int(x.shape[dim]) // 2
    return x.narrow(dim, 0, half) * x.narrow(dim, half, half).sigmoid()


class Glu(nn.Module):
    def forward(self, x):
        return glu(x)


def replace_norms(module: nn.Module, mode: str) -> None:
    for name, child in module.named_children():
        if isinstance(child, nn.RMSNorm):
            setattr(module, name, Rms(child, mode))
        else:
            replace_norms(child, mode)


def tables(angles, dtype):
    """cos and sin [length, head_dim / 2] in the layout used by rotate()."""
    return angles.cos().to(dtype), angles.sin().to(dtype)


def rotate(x, table):
    cos, sin = table
    pairs = x.unflatten(-1, (-1, 2))
    a, b = pairs[..., 0], pairs[..., 1]
    return torch.stack((a * cos - b * sin, a * sin + b * cos), -1).flatten(-2)


def attend(q, k, v, bias=None, slices=1):
    """Scaled dot-product attention over [batch, heads, length, dim], in `slices` parts of the batch."""
    def one(q, k, v):
        scores = (q * q.shape[-1] ** -0.5) @ k.transpose(-1, -2)
        return (scores if bias is None else scores + bias).softmax(-1) @ v
    if slices == 1:
        return one(q, k, v)
    batch = int(k.shape[0])
    size = math.ceil(batch / slices)
    parts = [one(q if q.shape[0] == 1 else q[i : i + size], k[i : i + size], v[i : i + size])
             for i in range(0, batch, size)]
    return torch.cat(parts)


class PortableSmall(nn.Module):
    def __init__(self, encoder: enc.AudioEncoder, separator: sep.Separator, *, norm="safe", slices=1,
                 frames=801, steps=200, feature_frames=800) -> None:
        super().__init__()
        assert separator.pass_embedding is None and not separator.config.band_bias
        self.encoder, self.separator = encoder, separator
        replace_norms(self.separator, norm)
        self.slices, self.frames = slices, frames
        dtype = encoder.norm.weight.dtype
        self.dtype = dtype

        # Angles copied from AudioEncoder._rotary and separator._rotary.
        head = encoder.config.dim // encoder.config.heads
        freq = torch.pi * 2 ** torch.linspace(0, math.log2(112), head // 4)
        step = torch.linspace(-1, 1, steps)[:, None, None] * freq
        patch = torch.linspace(-1, 1, enc.PATCHES_PER_STEP)[None, :, None] * freq
        self.encoder_table = tables(torch.cat(torch.broadcast_tensors(step, patch), -1).flatten(0, 1), dtype)
        base = 10000 ** (-torch.arange(0, sep.HEAD_DIM, 2) / sep.HEAD_DIM)
        lengths, length = {separator.config.bands}, frames
        for _ in range(int(math.log2(max(separator.config.strides))) + 1):
            lengths.add(length)
            length = (length + 1) // 2
        self.tables = {n: tables(torch.outer(torch.arange(n), base), dtype) for n in lengths}

        # Interpolation weights copied from AudioEncoder._interpolate.
        seconds = torch.arange(feature_frames) * (sep.HOP_LENGTH / sep.SAMPLE_RATE)
        position = ((seconds * enc.SAMPLE_RATE - (enc.STEP_LENGTH - 1) / 2) / enc.STEP_LENGTH).clamp(0, steps - 1)
        self.left = position.long()
        self.right = (self.left + 1).clamp(max=steps - 1)
        self.weight = (position - self.left).to(dtype)[:, None, None]

    def forward(self, mel, spectrum):
        return self.masks(spectrum, self.features(mel))

    # Encoder -------------------------------------------------------------------------------------------
    def features(self, mel):
        e = self.encoder
        x = e.patch_norm(e.patch_embedding(mel.unsqueeze(1)).permute(0, 2, 3, 1).flatten(1, 2))
        pooled = [e._pool(x)]
        for i, block in enumerate(e.blocks):
            q, k, v = block.qkv(block.attention_norm(x)).unflatten(-1, (3, block.heads, -1)).permute(2, 0, 3, 1, 4)
            y = attend(rotate(q, self.encoder_table), rotate(k, self.encoder_table), v)
            x = x + block.attention_out(y.transpose(1, 2).flatten(-2))
            x = x + self._gated(block, x)
            if i + 1 == len(e.blocks):
                x = e.norm(x)
            pooled.append(e._pool(x))
        f = torch.stack(pooled, 2)
        left = f[:, self.left]
        return F.layer_norm(left + (f[:, self.right] - left) * self.weight, (enc.FEATURE_DIM,))

    @staticmethod
    def _gated(block, x):
        gate, value = block.feed_forward_in(block.feed_forward_norm(x)).chunk(2, -1)
        return block.feed_forward_out(F.silu(gate) * value)

    # Separator -----------------------------------------------------------------------------------------
    def masks(self, spectrum, features):
        s = self.separator
        residuals = [a(features[:, ::k]) for a, k in zip(s.adapters, (1, *s.config.strides))]
        x = s.encoder.norm_in(s.encoder.conv_in(spectrum).permute(0, 2, 3, 1))
        x = self._spectral(s.encoder.attention, x).permute(0, 3, 1, 2)
        x = s.encoder.norm_out(s.encoder.conv_out(x).permute(0, 2, 3, 1))
        x = sep._add_residual(x, residuals[0])
        skips, stride = [], 1
        for layer, following, residual in zip(s.layers, s.config.strides, residuals[1:]):
            if following > stride:
                skips.append(x)
                x = s.downsample[len(skips) - 1](x)
            elif following < stride:
                skip = skips.pop()
                x = s.upsample[len(skips)](x, skip)
            stride = following
            b, t, n, _ = (int(d) for d in x.shape)
            x = self._block(layer.time, x.transpose(1, 2).flatten(0, 1), t).unflatten(0, (b, n)).transpose(1, 2)
            x = self._block(layer.band, x.flatten(0, 1), n).unflatten(0, (b, t))
            x = sep._add_residual(x, residual)
        x = s.decoder.conv_in(x.permute(0, 3, 1, 2)).permute(0, 2, 3, 1)
        return s.decoder.conv_out(self._spectral(s.decoder.attention, x).permute(0, 3, 1, 2))

    def _block(self, block, x, length):
        a, table = block.attention, self.tables[length]
        y = a.norm(x)
        q, k, v = a.qkv(y).unflatten(-1, (3, a.heads, sep.HEAD_DIM)).permute(2, 0, 3, 1, 4)
        z = attend(rotate(q, table), rotate(k, table), v, slices=self.slices)
        if a.value_gain is not None:
            z = z + a.value_gain * v
        x = x + a.out((z.transpose(1, 2) * a.gate(y).sigmoid().unsqueeze(-1)).flatten(-2))
        if block.conv is not None:
            x = x + self._conv(block.conv, x)
        return block.norm(x + block.feed_forward(x))

    @staticmethod
    def _conv(c, x):  # GatedConv.forward with the other glu
        y = c.conv(glu(c.proj_in(c.norm_in(x))).transpose(1, 2)).transpose(1, 2)
        return c.proj_out(F.silu(c.norm_out(y)))

    def _spectral(self, a, x):
        frames = int(x.shape[1])
        kv = a.key_value(a.norm(x)).flatten(0, 1).unflatten(-1, (a.heads, 2, -1))
        k, v = kv.permute(3, 0, 2, 1, 4)
        y = attend(a.queries.unsqueeze(0), k, v, a.bias, self.slices)
        y = a.out(y.transpose(1, 2).flatten(-2)).unflatten(0, (1, frames))
        value, gate = a.feed_forward_in(a.feed_forward_norm(y)).chunk(2, -1)
        return y + a.feed_forward_out(value * F.silu(gate))


# The parts around the network, which the Rust side would own -----------------------------------------------
def network_inputs(chunk):
    """Maps a full 8 s chunk [1, 2, 352800] to (mel, spectrum as real channels, complex spectrum)."""
    mono = enc.resample(chunk.mean(1), sep.SAMPLE_RATE, enc.SAMPLE_RATE)
    window = torch.hann_window(sep.N_FFT, device=chunk.device)
    z = torch.stft(chunk.flatten(0, 1), sep.N_FFT, sep.HOP_LENGTH, window=window, return_complex=True).transpose(1, 2)
    return enc.log_mel_spectrogram(mono), torch.view_as_real(z).movedim(-1, 1).flatten(0, 1).unsqueeze(0), z


def apply_masks(masks, z, samples, stems=4):
    """Maps masks [1, 16, frames, freqs] and the complex spectrum [2, frames, freqs] to [stems, 2, samples]."""
    real, imaginary = masks[0].float().unflatten(0, (2, stems, 2)).unbind(0)
    spectrum = (torch.complex(real, imaginary) * z).flatten(0, 1).transpose(1, 2)
    window = torch.hann_window(sep.N_FFT, device=masks.device)
    return torch.istft(spectrum, sep.N_FFT, sep.HOP_LENGTH, window=window, length=samples).unflatten(0, (stems, 2))


def load_small(dtype=torch.float32, device="cpu"):
    from stem_fission.models import MODELS, load_pretrained
    spec = MODELS["v1-Small"]
    (weights,) = spec.separator_weights.values()
    kw = dict(device=torch.device(device), dtype=dtype, weights_dir=common.MODELS)
    return (load_pretrained(enc.AudioEncoder, spec.encoder, spec.encoder_weights, **kw),
            load_pretrained(sep.Separator, spec.separator, weights, **kw))
