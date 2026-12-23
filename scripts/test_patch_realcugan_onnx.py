"""Focused offline tests for the shipped-model patch/check gate."""

import contextlib
import io
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import numpy as np
import onnx
from onnx import TensorProto, helper, numpy_helper

import patch_realcugan_onnx as patcher


def pad_model(width):
    # Computed widths, two differently shaped non-RGB runtime inputs.
    return helper.make_model(helper.make_graph([
        helper.make_node("Constant", [], ["pads"], value=numpy_helper.from_array(
            np.array([0, 0, width, width, 0, 0, width, width], dtype=np.int64))),
        helper.make_node("Pad", ["image", "pads"], ["output"]),
    ], "pad-test", [
        helper.make_tensor_value_info("image", TensorProto.FLOAT, [1, 4, "H", "W"]),
        helper.make_tensor_value_info("mask", TensorProto.FLOAT, [1, 1, "H", "W"]),
    ], [helper.make_tensor_value_info("output", TensorProto.FLOAT, [1, 4, None, None])]),
        opset_imports=[helper.make_opsetid("", 17)], ir_version=8)


class PatchGateTests(unittest.TestCase):
    def test_pad_subgraph_and_function_are_refused(self):
        model = pad_model(1)
        branch = helper.make_graph([], "branch", [], [])
        model.graph.node.append(helper.make_node("If", ["condition"], ["branch_output"],
                                                 then_branch=branch, else_branch=branch))
        with self.assertRaisesRegex(ValueError, "graph attributes"):
            patcher.check_pads(model)
        model = pad_model(1)
        model.functions.append(helper.make_function("test", "local", [], [], [], []))
        with self.assertRaisesRegex(ValueError, "model functions"):
            patcher.check_pads(model)

    def test_initializer_pads_are_checked_without_runtime(self):
        for width in (1, -1):
            model = pad_model(width)
            value = model.graph.node[0].attribute[0].t
            value.name = "pads"
            model.graph.initializer.append(value)
            del model.graph.node[0]
            with patch.object(patcher, "cpu_session", side_effect=AssertionError("runtime used")):
                if width < 0:
                    with self.assertRaisesRegex(ValueError, "negative Pad"):
                        patcher.check_pads(model)
                else:
                    patcher.check_pads(model)

    def test_attribute_pads_are_checked(self):
        for opset in (2, 10):
            for width in (1, -1):
                model = pad_model(width)
                del model.graph.node[:]
                model.opset_import[0].version = opset
                model.graph.node.append(helper.make_node(
                    "Pad", ["image"], ["output"], pads=[0, 0, width, width, 0, 0, width, width]))
                if width < 0:
                    with self.assertRaisesRegex(ValueError, "negative Pad"):
                        patcher.check_pads(model)
                else:
                    patcher.check_pads(model)

    def test_dynamic_pad_samples_both_product_sizes_and_zero_dimensions(self):
        model = pad_model(1)
        model.graph.input[0].type.tensor_type.shape.dim[2].dim_value = 0
        self.assertEqual(patcher.sample_inputs(model, 192, 192)["image"].shape,
                         (1, 4, 192, 192))
        with patch.object(patcher, "sample_inputs", wraps=patcher.sample_inputs) as samples:
            patcher.check_pads(model)
            self.assertEqual([(call.args[1], call.args[2]) for call in samples.call_args_list],
                             [(192, 192), (256, 256)])

    def test_computed_pad_and_multiple_non_rgb_inputs(self):
        model = pad_model(1)
        inputs = patcher.sample_inputs(model)
        self.assertEqual(inputs["image"].shape, (1, 4, 256, 256))
        self.assertEqual(inputs["mask"].shape, (1, 1, 256, 256))
        with contextlib.redirect_stdout(io.StringIO()):
            patcher.check_pads(model)

    def test_negative_computed_pad_is_rejected(self):
        with self.assertRaisesRegex(ValueError, "negative Pad"):
            patcher.check_pads(pad_model(-1))

    def test_unevaluable_pad_is_rejected(self):
        model = pad_model(1)
        model.graph.node[1].input[1] = "missing"
        with self.assertRaises(Exception):
            patcher.check_pads(model)

    def test_bad_input_and_same_file_leave_existing_files_intact(self):
        scratch = Path(__file__).resolve().parents[1] / "target"
        scratch.mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(dir=scratch, prefix="patch-1210-") as directory:
            source = Path(directory) / "source.onnx"
            output = Path(directory) / "output.onnx"
            source.write_bytes(b"untrusted input")
            output.write_bytes(b"preserve output")
            with self.assertRaisesRegex(ValueError, "overwrite INPUT"):
                patcher.produce(source, source)
            with self.assertRaisesRegex(ValueError, "INPUT must have SHA-256"):
                patcher.produce(source, output)
            self.assertEqual(source.read_bytes(), b"untrusted input")
            self.assertEqual(output.read_bytes(), b"preserve output")


if __name__ == "__main__":
    unittest.main()
