"""Generate tiny synthetic CPU Resize graphs; no model weights or inference.

Requires onnx==1.21.0. Regenerate from the repository root with:
python tools/mangajanai_model/generate_inference_fixtures.py
"""
from pathlib import Path

import onnx
from onnx import TensorProto, helper


def make_model(scale: int, fp16: bool) -> onnx.ModelProto:
    element_type = TensorProto.FLOAT16 if fp16 else TensorProto.FLOAT
    inputs = [helper.make_tensor_value_info("input", element_type, [1, 3, "height", "width"])]
    outputs = [helper.make_tensor_value_info("output", element_type, [1, 3, "out_height", "out_width"])]
    scales = helper.make_tensor("scales", TensorProto.FLOAT, [4], [1, 1, scale, scale])
    nodes = []
    if fp16:
        # Keep CPU Resize in fp32, while model input/output require real fp16 tensors.
        nodes.append(helper.make_node("Cast", ["input"], ["float_input"], to=TensorProto.FLOAT))
    nodes.append(helper.make_node(
        "Resize", ["float_input" if fp16 else "input", "", "scales"],
        ["float_output" if fp16 else "output"], mode="nearest",
        coordinate_transformation_mode="asymmetric", nearest_mode="floor",
    ))
    if fp16:
        nodes.append(helper.make_node("Cast", ["float_output"], ["output"], to=TensorProto.FLOAT16))
    graph = helper.make_graph(nodes, f"synthetic_resize_{'fp16' if fp16 else 'f32'}_{scale}x",
                              inputs, outputs, initializer=[scales])
    model = helper.make_model(graph, producer_name="miv-synthetic-fixture", ir_version=8,
                              opset_imports=[helper.make_opsetid("", 17)])
    onnx.checker.check_model(model)
    return model


if __name__ == "__main__":
    output = Path(__file__).resolve().parents[2] / "src/ai/upscale/fixtures"
    output.mkdir(parents=True, exist_ok=True)
    for fp16 in [True, False]:
        for scale in [2, 4]:
            path = output / f"resize_{'fp16' if fp16 else 'f32'}_{scale}x.onnx"
            path.write_bytes(make_model(scale, fp16).SerializeToString(deterministic=True))
            print(f"{path.name}: {path.stat().st_size} bytes")
