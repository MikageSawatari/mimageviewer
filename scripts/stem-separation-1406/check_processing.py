"""CPU check of everything around the network: chunks, cross-fades, resampling, STFT. Not about sound quality.

The network is replaced by one whose masks are known (each part gets a fixed share), so each part must come back
as that share of the song: no delay, no level change, no trace of the joins, and all parts must add up to the song.
"""
import torch
from chunking import ShortOverlap
from common import AUDIO, error_db
from kim_model import NoEncoder
from portable_model import apply_masks, network_inputs
from stem_fission import StemSeparator, load_audio, pipeline

SHARES = (0.4, 0.3, 0.2, 0.1)
NAMES = ("drums", "bass", "other", "vocals")


class Shares(torch.nn.Module):
    def forward(self, mixture, features, passes=1):
        _, spectrum, z = network_inputs(mixture)
        masks = torch.zeros(1, 16, *spectrum.shape[-2:])
        masks[0, :8] = torch.tensor(SHARES).repeat_interleave(2)[:, None, None]
        return apply_masks(masks, z, mixture.shape[-1]).unsqueeze(0)


def below(x, rate, limit=20000):
    """Removes everything above `limit` Hz."""
    spectrum = torch.fft.rfft(x.double())
    spectrum[..., int(limit / rate * x.shape[-1]):] = 0
    return torch.fft.irfft(spectrum, x.shape[-1])


def lag(a, b):
    """Delay of a behind b, in samples, from the peak of their correlation."""
    size = 2 * a.shape[-1]
    c = torch.fft.irfft(torch.fft.rfft(a.sum(0).double(), size) * torch.fft.rfft(b.sum(0).double(), size).conj(), size)
    peak = int(c.argmax())
    return peak if peak < size // 2 else peak - size


torch.set_num_threads(4)
song, rate = load_audio(AUDIO / "synthetic" / "mix.wav")
for label, cls, quality in (("medium", StemSeparator, "medium"), ("highest", StemSeparator, "highest"),
                            ("short-overlap", ShortOverlap, "medium")):
    for source_rate in (44100, 48000):  # the same samples, declared as 48 kHz, also exercise the resampler
        passes, overlap = pipeline.QUALITY[quality]
        model = cls(NoEncoder("cpu"), {NAMES: Shares()}, NAMES, passes=passes, overlap=overlap)
        parts = model.separate(song, source_rate)
        total = sum(parts.values())
        vocals, expected = parts["vocals"], song * SHARES[3]
        gain = float((vocals * expected).sum() / expected.square().sum())
        print(f"{label:13} {source_rate} Hz: sum vs song {error_db(total, song):7.1f} dB "
              f"(below 20 kHz {error_db(below(total, source_rate), below(song, source_rate)):.1f} dB), delay {lag(vocals, expected)} "
              f"samples, level x{gain:.6f}, largest error anywhere {float((total - song).abs().max()):.1e}")
