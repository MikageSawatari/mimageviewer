"""Shows the DirectML error that made the separated parts wrong, on a graph of three operations and 32 numbers.

    python check_directml_glu.py     (needs only NumPy, onnx and ONNX Runtime with DirectML)

Prints the difference from the right answer in dB: about -140 is right, about 0 is a different result.
"""
import numpy as np
import onnx
import onnxruntime as ort
ort.disable_telemetry_events()
from onnx import TensorProto, helper

x = np.random.default_rng(0).standard_normal((4, 8)).astype(np.float32)
a, b = x[:, :4].astype(float), x[:, 4:].astype(float)
right, wrong = a / (1 + np.exp(-b)), b / (1 + np.exp(-b))


def slices():
    numbers = {"zero": [0], "half": [4], "all": [8], "axis": [1]}
    constants = [helper.make_node("Constant", [], [k], value_ints=v) for k, v in numbers.items()]
    return [*constants, helper.make_node("Slice", ["x", "zero", "half", "axis"], ["a"]),
            helper.make_node("Slice", ["x", "half", "all", "axis"], ["b"])]


def run(cut, provider, fusion=True):
    nodes = [*cut, helper.make_node("Sigmoid", ["b"], ["s"]), helper.make_node("Mul", ["a", "s"], ["y"])]
    graph = helper.make_graph(nodes, "glu", [helper.make_tensor_value_info("x", TensorProto.FLOAT, [4, 8])],
                              [helper.make_tensor_value_info("y", TensorProto.FLOAT, [4, 4])])
    model = helper.make_model(graph, opset_imports=[helper.make_opsetid("", 18)], ir_version=9)
    onnx.checker.check_model(model)
    options = ort.SessionOptions()
    options.log_severity_level = 3
    options.enable_mem_pattern = False
    if not fusion:
        options.add_session_config_entry("ep.dml.disable_graph_fusion", "1")
    return ort.InferenceSession(model.SerializeToString(), options, providers=[provider]).run(None, {"x": x})[0]


def db(got, expected):
    return 10 * np.log10(((got - expected) ** 2).sum() / (expected**2).sum() + 1e-30)


split = [helper.make_node("Split", ["x"], ["a", "b"], axis=1, num_outputs=2)]
dml, cpu = "DmlExecutionProvider", "CPUExecutionProvider"
print(f"ONNX Runtime {ort.__version__}")
for name, got in {"Split, CPU": run(split, cpu), "Split, DirectML": run(split, dml),
                  "Split, DirectML without graph fusion": run(split, dml, False),
                  "Slice, DirectML": run(slices(), dml)}.items():
    print(f"{name:38} from a * sigmoid(b): {db(got, right):7.1f} dB   from b * sigmoid(b): {db(got, wrong):7.1f} dB")
