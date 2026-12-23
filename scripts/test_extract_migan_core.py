"""Offline MI-GAN extraction/refusal tests; no real model is required."""

import hashlib
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import onnx
from onnx import TensorProto, helper

import extract_migan_core as extractor


def model_fixture():
    weights = [helper.make_tensor(name, TensorProto.FLOAT, shape, [0.0] * count)
               for name, shape, count in [
                   ("model.encoder.b512.fromrgb.weight", [3, 4, 1, 1], 12),
                   ("model.synthesis.b512.torgb.weight", [3, 3, 1, 1], 9),
                   ("bias", [1], 1), ("unused", [1], 1)]]
    nodes = [
        helper.make_node("Identity", ["image"], ["start"]),
        helper.make_node("Conv", ["start", weights[0].name], ["middle"]),
        helper.make_node("Conv", ["middle", weights[1].name], ["tail"]),
        helper.make_node("Add", ["tail", "bias"], ["end"]),
        helper.make_node("Identity", ["end"], ["blended"]),
    ]
    return helper.make_model(helper.make_graph(nodes, "fixture", [
        helper.make_tensor_value_info("image", TensorProto.FLOAT, [1, 4, 512, 512])
    ], [helper.make_tensor_value_info("blended", TensorProto.FLOAT, [1, 3, 512, 512])],
        initializer=weights), opset_imports=[helper.make_opsetid("", 17)], ir_version=8)


class ExtractionTests(unittest.TestCase):
    def test_generator_contract_and_weights_are_preserved(self):
        original = model_fixture()
        before = original.SerializeToString()
        result = extractor.extract(original)
        onnx.checker.check_model(result, full_check=True)
        self.assertEqual(original.SerializeToString(), before)
        self.assertEqual([n.op_type for n in result.graph.node], ["Conv", "Conv", "Add"])
        for values, name, channels in [(result.graph.input, "input", 4),
                                       (result.graph.output, "output", 3)]:
            self.assertEqual(len(values), 1)
            self.assertEqual(values[0].name, name)
            self.assertEqual(values[0].type.tensor_type.elem_type, TensorProto.FLOAT)
            self.assertEqual([d.dim_value for d in values[0].type.tensor_type.shape.dim],
                             [1, channels, 512, 512])
        self.assertEqual([w.SerializeToString() for w in result.graph.initializer],
                         [w.SerializeToString() for w in original.graph.initializer[:-1]])

    def test_missing_and_ambiguous_boundaries_are_refused(self):
        for index, label in [(1, "start Conv"), (2, "end Conv"), (3, "end Add")]:
            for duplicate in (False, True):
                model = model_fixture()
                if duplicate:
                    model.graph.node.append(model.graph.node[index])
                else:
                    del model.graph.node[index]
                with self.subTest(label=label, duplicate=duplicate):
                    with self.assertRaisesRegex(ValueError, f"unique {label}"):
                        extractor.extract(model)

    def test_refusals_preserve_source_and_existing_output(self):
        scratch = Path(__file__).resolve().parents[1] / "target"
        scratch.mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(dir=scratch, prefix="extract-1214-") as directory:
            source, output = Path(directory) / "input.onnx", Path(directory) / "output.onnx"
            data = model_fixture().SerializeToString()
            source.write_bytes(data)
            output.write_bytes(b"preserve output")
            with self.assertRaisesRegex(ValueError, "overwrite INPUT"):
                extractor.produce(source, source)
            with self.assertRaisesRegex(ValueError, "INPUT must have SHA-256"):
                extractor.produce(source, output)
            with patch.object(extractor, "INPUT_SHA256", hashlib.sha256(data).hexdigest()):
                with self.assertRaisesRegex(ValueError, "Output SHA-256"):
                    extractor.produce(source, output)
            self.assertEqual(source.read_bytes(), data)
            self.assertEqual(output.read_bytes(), b"preserve output")


if __name__ == "__main__":
    unittest.main()
