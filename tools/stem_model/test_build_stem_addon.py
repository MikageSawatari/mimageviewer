"""Small offline assets exercise the builder without the real models."""
import hashlib
import copy
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import build_stem_addon as builder


class StemAddonTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.model = self.root / "fake.onnx"
        self.model.write_bytes(b"fake model")
        self.models = {
            kind: (name, self.model.stat().st_size, hashlib.sha256(b"fake model").hexdigest())
            for kind, (name, _, _) in builder.MODELS.items()
        }
        mock = patch.object(builder, "MODELS", self.models)
        mock.start()
        self.addCleanup(mock.stop)

    def test_stem_1406_build_both_and_preserve_documents(self):
        for kind in self.models:
            output = self.root / kind
            result = builder.build(kind, self.model, output)
            self.assertEqual(result, builder.validate_assets(output))
            for name in builder.DOCUMENTS[kind]:
                self.assertEqual((output / name).read_bytes(), (builder.ROOT / kind / name).read_bytes())
            with self.assertRaises(ValueError):
                builder.build(kind, self.model, output)

    def test_stem_1406_reject_bad_identity_hash_size_and_extra_asset(self):
        output = self.root / "release"
        index = builder.build("four", self.model, output)
        path = output / builder.index_name("four")
        for field, value in [("model_id", "stem-vocal-v1"), ("schema", True)]:
            invalid = dict(index, **{field: value})
            path.write_text(json.dumps(invalid), encoding="utf-8")
            with self.assertRaises(ValueError):
                builder.validate_assets(output)
        path.write_text(json.dumps(index), encoding="utf-8")
        (output / "extra").write_bytes(b"x")
        with self.assertRaises(ValueError):
            builder.validate_assets(output)
        (output / "extra").unlink()
        (output / self.models["four"][0]).write_bytes(b"wrong data")
        with self.assertRaises(ValueError):
            builder.validate_assets(output)
        self.model.write_bytes(b"short")
        with self.assertRaises(ValueError):
            builder.build("vocal", self.model, self.root / "bad")

    def test_stem_1406_reject_wrong_index_file_contract(self):
        output = self.root / "release"
        index = builder.build("vocal", self.model, output)
        path = output / builder.index_name("vocal")
        for field, value in [
            ("name", "../fake.onnx"), ("kind", "license"), ("bytes", 1),
            ("sha256", "0" * 64), ("license", "other"), ("parts", ["part"]),
        ]:
            invalid = copy.deepcopy(index)
            invalid["files"][0][field] = value
            path.write_text(json.dumps(invalid), encoding="utf-8")
            with self.assertRaises(ValueError):
                builder.validate_assets(output)
        for files in [index["files"][:-1], index["files"] + [index["files"][0]]]:
            path.write_text(json.dumps(dict(index, files=files)), encoding="utf-8")
            with self.assertRaises(ValueError):
                builder.validate_assets(output)

    def test_stem_1406_reject_an_index_the_app_cannot_read(self):
        output = self.root / "release"
        builder.build("vocal", self.model, output)
        path = output / builder.index_name("vocal")
        text = path.read_text(encoding="utf-8")
        for invalid in [text.replace("{", '{"schema": 1,', 1), text + " " * builder.INDEX_LIMIT]:
            path.write_text(invalid, encoding="utf-8")
            with self.assertRaises(ValueError):
                builder.validate_assets(output)

    def test_stem_1406_reject_link_output_and_source(self):
        source = self.root / "linked.onnx"
        output = self.root / "linked-dir"
        target = self.root / "target"
        target.mkdir()
        try:
            source.symlink_to(self.model)
            output.symlink_to(target, target_is_directory=True)
        except OSError as error:
            self.skipTest(str(error))
        with self.assertRaises(ValueError):
            builder.build("vocal", source, self.root / "release")
        with self.assertRaises(ValueError):
            builder.build("vocal", self.model, output)


if __name__ == "__main__":
    unittest.main()
