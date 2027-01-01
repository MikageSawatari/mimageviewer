"""Exports the rewritten network to ONNX. `--tiny` uses small random weights on the CPU to test the export itself.

    python export_onnx.py --precision fp16 --norm safe --slices 4 [--device cuda]
"""
import argparse
import time

import torch
from common import ROOT
from portable_model import PortableSmall, load_small
from stem_fission.encoder import AudioEncoder, EncoderConfig
from stem_fission.separator import Separator, SeparatorConfig


def tiny(dtype):
    torch.manual_seed(0)
    parts = (AudioEncoder(EncoderConfig(dim=128, depth=2, heads=2)),
             Separator(SeparatorConfig(stems=4, dim=16, heads=2, bands=6, spectral_dim=8, spectral_heads=2,
                                       feature_layers=3, strides=(1, 2, 4, 8, 8, 4, 2, 1), conv_kernel=9,
                                       value_gain=True)))
    for part in parts:
        for p in part.requires_grad_(False).parameters():
            p.normal_(std=0.1)
    return [part.to(dtype).eval() for part in parts]


def kim(dtype, device, norm, slices, is_tiny):
    from kim_model import Kim, load_kim
    if not is_tiny:
        return load_kim(dtype, device, norm=norm, slices=slices)
    torch.manual_seed(0)
    model = Kim(dim=16, depth=2, heads=2, norm=norm, slices=slices)
    for p in model.requires_grad_(False).parameters():
        p.normal_(std=0.1)
    return model.prepare(dtype, device)


def file_for(family, args_tiny, precision, norm, slices, folder="onnx"):
    folder = ROOT / folder / f"{family}{'tiny' if args_tiny else ''}-{precision}-{norm}-s{slices}"
    return folder / "model.onnx"


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--tiny", action="store_true")
    parser.add_argument("--family", choices=["small", "kim"], default="small")
    parser.add_argument("--precision", choices=["fp32", "fp16"], default="fp32")
    parser.add_argument("--norm", choices=["plain", "safe", "fp32"], default="safe")
    parser.add_argument("--slices", type=int, default=1)
    parser.add_argument("--device", default="cpu")
    parser.add_argument("--opset", type=int, default=18)
    parser.add_argument("--folder", default="onnx", help="the folder below the work folder to write to")
    args = parser.parse_args()
    if args.device == "cpu":
        torch.set_num_threads(4)
    dtype = torch.float16 if args.precision == "fp16" else torch.float32
    if args.family == "kim":
        model = kim(dtype, args.device, args.norm, args.slices, args.tiny)
    else:
        parts = tiny(dtype) if args.tiny else load_small(dtype, args.device)
        model = PortableSmall(*parts, norm=args.norm, slices=args.slices).eval()
    if args.family == "small" and args.device != "cpu":  # the tables are plain attributes
        move = lambda t: tuple(x.to(args.device) for x in t)
        model.encoder_table = move(model.encoder_table)
        model.tables = {k: move(v) for k, v in model.tables.items()}
        model.left, model.right, model.weight = (x.to(args.device) for x in (model.left, model.right, model.weight))
    path = file_for(args.family, args.tiny, args.precision, args.norm, args.slices, args.folder)
    path.parent.mkdir(parents=True, exist_ok=True)
    inputs = (torch.randn(1, 800, 128, dtype=dtype, device=args.device),
              torch.randn(1, 4, 801, 1025, dtype=dtype, device=args.device))
    names = ["mel", "spectrum"]
    if args.family == "kim":
        inputs, names = inputs[1:], names[1:]
    begin = time.perf_counter()
    with torch.inference_mode():
        torch.onnx.export(model, inputs, str(path), dynamo=False, opset_version=args.opset,
                          input_names=names, output_names=["masks"])
    size = sum(f.stat().st_size for f in path.parent.iterdir()) / 2**20
    print(f"{path} {size:.0f} MiB in {time.perf_counter() - begin:.1f} s")
