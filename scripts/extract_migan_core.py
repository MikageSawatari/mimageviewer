"""Produce the shipped MI-GAN generator from the pinned author's ONNX conversion.

Requires onnx 1.21.0 / protobuf 7.34.1 for byte-for-byte reproduction.
No inference runtime is used; the resize/normalize/blend wrapper is removed.
"""

import argparse
import copy
import hashlib
from pathlib import Path

import google.protobuf
import onnx
from onnx import TensorProto, helper

INPUT_SHA256 = "593eba0b7e04730f1b61c0a3cbca68d97d8d6a7ff5c6a44a7b9d7fcd880fc5ae"
OUTPUT_SHA256 = "9cad7dd327ce07f0f5b16126f946a4555e3a663d8b7dd11e5112b3fe9a3d93c9"


def unique(nodes, label):
    if len(nodes) != 1:
        raise ValueError(f"Expected unique {label}, found {len(nodes)}")
    return nodes[0]


def extract(model):
    result = copy.deepcopy(model)
    graph = result.graph
    start_conv = unique([n for n in graph.node if n.op_type == "Conv" and
                         len(n.input) > 1 and
                         n.input[1] == "model.encoder.b512.fromrgb.weight"], "start Conv")
    start = start_conv.input[0]
    tail_conv = unique([n for n in graph.node if n.op_type == "Conv" and
                        len(n.input) > 1 and
                        n.input[1] == "model.synthesis.b512.torgb.weight"], "end Conv")
    tail = tail_conv.output[0]
    end = unique([n for n in graph.node if n.op_type == "Add" and tail in n.input],
                 "end Add").output[0]
    producers = {output: node for node in graph.node for output in node.output}
    needed, stack = set(), [end]
    while stack:
        name = stack.pop()
        if name == start or name not in producers or name in needed:
            continue
        needed.add(name)
        stack.extend(producers[name].input)
    nodes = [node for node in graph.node if any(name in needed for name in node.output)]
    for node in nodes:
        for names in (node.input, node.output):
            for index, name in enumerate(names):
                if name == start:
                    names[index] = "input"
                elif name == end:
                    names[index] = "output"
    used = {name for node in nodes for name in node.input}
    initializers = [item for item in graph.initializer if item.name in used]
    del graph.node[:], graph.initializer[:], graph.input[:], graph.output[:], graph.value_info[:]
    graph.node.extend(nodes)
    graph.initializer.extend(initializers)
    graph.input.append(helper.make_tensor_value_info("input", TensorProto.FLOAT, [1, 4, 512, 512]))
    graph.output.append(helper.make_tensor_value_info("output", TensorProto.FLOAT, [1, 3, 512, 512]))
    return result


def produce(source, destination):
    if source.resolve() == destination.resolve() or (
            destination.exists() and source.samefile(destination)):
        raise ValueError("Refusing to overwrite INPUT")
    original_bytes = source.read_bytes()
    if hashlib.sha256(original_bytes).hexdigest() != INPUT_SHA256:
        raise ValueError(f"INPUT must have SHA-256 {INPUT_SHA256}")
    result = extract(onnx.load_model_from_string(original_bytes))
    onnx.checker.check_model(result, full_check=True)
    data = result.SerializeToString(deterministic=True)
    digest = hashlib.sha256(data).hexdigest()
    if digest != OUTPUT_SHA256:
        raise ValueError(f"Output SHA-256 {digest} != {OUTPUT_SHA256}; "
                         f"onnx={onnx.__version__}, protobuf={google.protobuf.__version__}; "
                         "expected onnx=1.21.0, protobuf=7.34.1")
    destination.write_bytes(data)
    print(f"Written {destination}: {len(data)} bytes, SHA-256 {digest}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, metavar="INPUT")
    parser.add_argument("destination", type=Path, metavar="OUTPUT")
    args = parser.parse_args()
    produce(args.source, args.destination)


if __name__ == "__main__":
    try:
        main()
    except Exception as error:
        raise SystemExit(str(error)) from error
