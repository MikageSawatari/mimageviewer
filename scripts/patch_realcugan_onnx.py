"""Produce the shipped Real-CUGAN model from the pinned original (no weight changes).

Requires onnx 1.21.0 / protobuf 7.34.1 for byte-for-byte reproduction, numpy and
onnxruntime. --check-pads also checks other models, including multi-input MI-GAN.
"""

import argparse
import copy
import hashlib
from pathlib import Path

import google.protobuf
import numpy as np
import onnx
from onnx import TensorProto, helper, numpy_helper
import onnxruntime as ort
ort.disable_telemetry_events()

INPUT_SHA256 = "c2b0dce466dc845d8953ab3d8a0bb358b6febaa3885a528043f1ae61e5c36741"
OUTPUT_SHA256 = "479e71ae87f5cdb4510b132e915674f29f4c1170fd40f154c4e5dfe7d75b8196"


def cpu_session(model):
    options = ort.SessionOptions()
    options.intra_op_num_threads = 2
    return ort.InferenceSession(model.SerializeToString(), options,
                                providers=["CPUExecutionProvider"])


def sample_inputs(model, height=256, width=256):
    """Respect fixed dimensions/types, supply all runtime graph inputs."""
    initializers = {item.name for item in model.graph.initializer}
    rng = np.random.default_rng(1210)
    inputs = {}
    for item in model.graph.input:
        if item.name in initializers:
            continue
        if not item.type.HasField("tensor_type"):
            raise ValueError(f"Unsupported input type: {item.name}")
        tensor = item.type.tensor_type
        if not tensor.HasField("shape"):
            raise ValueError(f"Unknown input rank: {item.name}")
        dims = tensor.shape.dim
        shape = [d.dim_value if d.HasField("dim_value") and d.dim_value > 0 else
                 (height if i == len(dims) - 2 else
                  width if i == len(dims) - 1 else 1)
                 for i, d in enumerate(dims)]
        dtype = np.dtype(helper.tensor_dtype_to_np_dtype(tensor.elem_type))
        inputs[item.name] = rng.random(shape).astype(dtype)
    return inputs


def check_pads(model):
    """Check static widths directly and computed widths on CPU at 192/256 square.

    Only evaluated sizes are covered; fixed graph dimensions remain fixed.
    Subgraphs and local functions are unsupported and refused, never skipped.
    """
    if model.functions or any(
            attr.type in (onnx.AttributeProto.GRAPH, onnx.AttributeProto.GRAPHS)
            for node in model.graph.node for attr in node.attribute):
        raise ValueError("Pad check refuses graph attributes and model functions")
    probe = copy.deepcopy(model)
    # ORT otherwise treats an explicit zero as a fixed empty dimension.
    for item in probe.graph.input:
        for dim in item.type.tensor_type.shape.dim:
            if dim.HasField("dim_value") and dim.dim_value == 0:
                dim.ClearField("dim_value")
    initializers = {item.name: item for item in probe.graph.initializer}
    opset = next((item.version for item in model.opset_import
                  if item.domain in ("", "ai.onnx")), 1)
    pads = []
    pad_count = 0

    def validate(name, value):
        if not np.issubdtype(value.dtype, np.integer) or np.any(value < 0):
            raise ValueError(f"Invalid/negative Pad widths {name}: {value}")

    for node in probe.graph.node:
        if node.op_type == "Pad":
            pad_count += 1
            if opset <= 10:
                attribute = next((attr for attr in node.attribute if attr.name == "pads"), None)
                if attribute is None or attribute.type != onnx.AttributeProto.INTS:
                    raise ValueError(f"Cannot evaluate Pad attribute: {node.name}")
                validate(node.name, np.asarray(attribute.ints, dtype=np.int64))
                continue
            if len(node.input) < 2 or not node.input[1]:
                raise ValueError(f"Cannot evaluate Pad inputs: {node.name}")
            name = node.input[1]
            if name in initializers:
                validate(name, numpy_helper.to_array(initializers[name]))
            else:
                pads.append(name)
    if pads:
        del probe.graph.output[:]
        for name in dict.fromkeys(pads):
            probe.graph.output.append(
                helper.make_tensor_value_info(name, TensorProto.INT64, [None]))
        session = cpu_session(probe)
        for size in (192, 256):
            values = session.run(None, sample_inputs(model, size, size))
            for output, value in zip(session.get_outputs(), values):
                validate(output.name, value)
    print(f"Pad check OK: {pad_count} Pad nodes", flush=True)


def patch(model):
    result = copy.deepcopy(model)
    crops = {"/Pad_1_output_0": 4, "/Pad_2_output_0": 16,
             "/Pad_3_output_0": 4, "/Pad_4_output_0": 20,
             "/Pad_5_output_0": 1}
    for output, crop in crops.items():
        for suffix, values in (("b", [crop, crop]), ("e", [-crop, -crop]),
                               ("x", [2, 3])):
            result.graph.initializer.append(numpy_helper.from_array(
                np.array(values, np.int64), f"crop{output}{suffix}"))
        index, node = next((i, n) for i, n in enumerate(result.graph.node)
                           if output in n.output)
        if node.op_type != "Pad":
            raise ValueError(f"Expected Pad at {output}")
        replacement = helper.make_node("Slice", [node.input[0]] +
                                       [f"crop{output}{s}" for s in "bex"], [output])
        result.graph.node.remove(node)
        result.graph.node.insert(index, replacement)
    # Match the prototype's node order and removal of unused shape arithmetic.
    changed = True
    outputs = {value.name for value in result.graph.output}
    while changed:
        changed = False
        needed = outputs | {name for node in result.graph.node for name in node.input}
        for node in list(result.graph.node):
            if not any(name in needed for name in node.output):
                result.graph.node.remove(node)
                changed = True
    return result


def produce(source, destination):
    if source.resolve() == destination.resolve() or (
            destination.exists() and source.samefile(destination)):
        raise ValueError("Refusing to overwrite INPUT")
    original_bytes = source.read_bytes()
    if hashlib.sha256(original_bytes).hexdigest() != INPUT_SHA256:
        raise ValueError(f"INPUT must have SHA-256 {INPUT_SHA256}")
    original = onnx.load_model_from_string(original_bytes)
    result = patch(original)
    onnx.checker.check_model(result)
    check_pads(result)
    before, after = cpu_session(original), cpu_session(result)
    for height, width in ((64, 64), (192, 192), (256, 256), (66, 130)):
        inputs = sample_inputs(original, height, width)
        left, right = before.run(None, inputs), after.run(None, inputs)
        if len(left) != len(right) or any(
                a.shape != b.shape or a.dtype != b.dtype or a.tobytes() != b.tobytes()
                for a, b in zip(left, right)):
            raise ValueError(f"CPU outputs differ at {height}x{width}")
        print(f"CPU bit-identical: {height}x{width}", flush=True)
    data = result.SerializeToString()
    digest = hashlib.sha256(data).hexdigest()
    if digest != OUTPUT_SHA256:
        raise ValueError(f"Output SHA-256 {digest} != {OUTPUT_SHA256}; "
                         f"onnx={onnx.__version__}, protobuf={google.protobuf.__version__}; "
                         "expected onnx=1.21.0, protobuf=7.34.1")
    destination.write_bytes(data)
    print(f"Written {destination}: {len(data)} bytes, SHA-256 {digest}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check-pads", nargs="+", type=Path, metavar="FILE")
    parser.add_argument("paths", nargs="*", type=Path, metavar="INPUT OUTPUT")
    args = parser.parse_args()
    if args.check_pads and not args.paths:
        for path in args.check_pads:
            print(path, flush=True)
            check_pads(onnx.load(path))
    elif not args.check_pads and len(args.paths) == 2:
        produce(*args.paths)
    else:
        parser.error("Use INPUT OUTPUT or --check-pads FILE...")


if __name__ == "__main__":
    try:
        main()
    except Exception as error:
        raise SystemExit(str(error)) from error
