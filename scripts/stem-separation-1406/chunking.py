"""A cheaper way to cut songs into chunks than the published one."""
import torch

import common  # noqa: F401
from stem_fission import StemSeparator, pipeline


class ShortOverlap(StemSeparator):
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
