"""CPU check: the real weights fit the rewritten structure, and masks are routed to the right bins (tiny weights)."""
import torch
from kim_model import FREQS, Kim, KimSeparator, band_table, load_kim
from portable_model import network_inputs

torch.set_num_threads(4)
model = load_kim()
print("real weights fit:", round(sum(p.numel() for p in model.parameters()) / 1e6, 1), "M parameters; bins per band",
      band_table(60).sum(1).tolist()[:5], "...", band_table(60).sum(1).tolist()[-2:])
del model
torch.manual_seed(0)
audio = 0.2 * torch.randn(1, 2, 352800)
with torch.inference_mode():
    tiny = Kim(dim=16, depth=2, heads=2)
    for p in tiny.parameters():
        torch.nn.init.normal_(p, std=0.1)
    tiny.prepare(torch.float32, "cpu")
    spectrum = network_inputs(audio)[1]
    expected = tiny(spectrum)
    tiny.slices = 4
    print("spelled-out attention, largest difference:", float((tiny(spectrum) - expected).abs().max()))
    # Reference routing as in the source: scatter-add of every band's mask, divided by the band count.
    table = band_table(60)
    fake = torch.rand(int(table.sum()))
    summed = torch.zeros(FREQS).scatter_add_(0, tiny.read, fake) / table.sum(0)
    print("mask averaging, largest difference:", float(((fake[tiny.first] + fake[tiny.last]) / 2 - summed).abs().max()))
    # A network whose masks are all exactly 1 must return the input (without its lowest bin).
    class One(torch.nn.Module):
        def __init__(self):
            super().__init__()
            self.weight = torch.nn.Parameter(torch.zeros(1))

        def forward(self, s):
            m = torch.zeros_like(s)
            m[:, :2] = 1
            return m

    out = KimSeparator(One())(audio, None)[0, 0]
    z = lambda a: torch.stft(a, 2048, 441, window=torch.hann_window(2048), return_complex=True)[:, 2:]
    print("all-pass, error dB:", float(10 * torch.log10((z(out) - z(audio[0])).abs().square().sum() / z(audio[0]).abs().square().sum())))
