"""Small fake-file tests; no research models, GPU or network access."""
import copy
import hashlib
import json
from pathlib import Path
import shutil
import uuid
import unittest
from unittest.mock import patch
import build_light_v6_addon as tool


class LightV6BuildTests(unittest.TestCase):
    def setUp(self):
        scratch = Path(__file__).resolve().parents[2] / "target" / "light-v6-tool-tests"
        scratch.mkdir(parents=True, exist_ok=True)
        # Python 3.13 mkdir(mode=0700) used by tempfile excludes the sandbox token.
        self.root = scratch / uuid.uuid4().hex
        self.root.mkdir()
        self.assertEqual(self.root.resolve().parent, scratch.resolve())
        self.addCleanup(shutil.rmtree, self.root)
        self.source = self.root / "source"
        self.source.mkdir()
        model = b"fake graph, never executed"
        (self.source / "v6_generator.onnx").write_bytes(model)
        statement = tool.UPSTREAM_STATEMENT.encode("utf-8")
        (self.source / "LICENSE").write_bytes(statement)
        self.legalcode = self.root / "legalcode.txt"
        # Only fixture text; tests do not purport to contain the legalcode.
        self.legalcode.write_bytes(("Attribution-NonCommercial-ShareAlike 4.0 International\n"
                                  "Section 1\nSection 8\nNonCommercial\nShareAlike\n" + " " * 15000).encode())
        self.license_hash = tool.digest(self.legalcode)
        self.addCleanup(patch.stopall)
        patch.object(tool, "MODELS", {"v6_generator.onnx": (len(model), hashlib.sha256(model).hexdigest())}).start()
        patch.object(tool, "UPSTREAM_LICENSE", (len(statement), hashlib.sha256(statement).hexdigest())).start()
        self.output = self.root / "output"

    def build(self):
        return tool.build(self.source, self.output, self.legalcode, self.license_hash)

    def test_light_v6_build_preserves_model_and_writes_contract(self):
        index = self.build()
        self.assertEqual(tool.validate_assets(self.output), index)
        self.assertEqual(len(index["files"]), 3)
        self.assertEqual((self.output / "v6_generator.onnx").read_bytes(), (self.source / "v6_generator.onnx").read_bytes())
        self.assertEqual((self.output / "LICENSE").read_bytes(), self.legalcode.read_bytes())
        notice = (self.output / "NOTICE").read_text(encoding="utf-8")
        for text in [tool.UPSTREAM_STATEMENT, tool.SOURCE_URL, tool.REVISION, "sharky172", "no modification", "not included", "AS IS", "AI estimates", "true colors"]:
            self.assertIn(text, notice)
        self.assertEqual(sorted(p.name for p in self.output.iterdir()), ["LICENSE", "NOTICE", tool.INDEX_NAME, "v6_generator.onnx"])

    def test_light_v6_rejects_size_hash_statement_and_legalcode_before_output(self):
        for path, data in [(self.source / "v6_generator.onnx", b"bad"),
                           (self.source / "v6_generator.onnx", b"x" * (self.source / "v6_generator.onnx").stat().st_size),
                           (self.source / "LICENSE", b"bad"), (self.legalcode, b"short license")]:
            with self.subTest(path=path, data=data):
                old = path.read_bytes()
                path.write_bytes(data)
                with self.assertRaises(ValueError):
                    self.build()
                self.assertFalse(self.output.exists())
                path.write_bytes(old)
        with self.assertRaises(ValueError):
            tool.build(self.source, self.output, self.legalcode, "0" * 64)
        self.assertFalse(self.output.exists())

    def test_light_v6_rejects_existing_output(self):
        self.output.mkdir()
        (self.output / "keep").write_bytes(b"keep")
        with self.assertRaises(ValueError):
            self.build()
        self.assertEqual((self.output / "keep").read_bytes(), b"keep")

    def test_light_v6_rejects_each_index_contract_violation(self):
        good = self.build()
        variants = []
        for field, value in [("schema", 2), ("model_id", "other"), ("files", [])]:
            changed = copy.deepcopy(good); changed[field] = value; variants.append(changed)
        for field, value in [("name", "../escape"), ("name", "unknown"), ("kind", "license"),
                             ("license", "MIT"), ("parts", [{}]), ("bytes", 0),
                             ("bytes", tool.MAX_FILE_BYTES + 1), ("sha256", "bad")]:
            changed = copy.deepcopy(good); changed["files"][0][field] = value; variants.append(changed)
        changed = copy.deepcopy(good); changed["files"][1] = changed["files"][0]; variants.append(changed)
        changed = copy.deepcopy(good)
        changed["files"][0]["bytes"] = tool.MAX_FILE_BYTES
        changed["files"][1]["bytes"] = tool.MAX_FILE_BYTES
        variants.append(changed)
        for index in variants:
            with self.subTest(index=index):
                (self.output / tool.INDEX_NAME).write_text(json.dumps(index), encoding="utf-8")
                with self.assertRaises(ValueError):
                    tool.validate_assets(self.output)

    def test_light_v6_rejects_tampered_file_even_when_index_is_rehashed(self):
        good = self.build()
        for name in ["v6_generator.onnx", "LICENSE", "NOTICE"]:
            with self.subTest(name=name):
                path = self.output / name
                old = path.read_bytes()
                path.write_bytes(b"tampered")
                changed = copy.deepcopy(good)
                entry = next(f for f in changed["files"] if f["name"] == name)
                entry["bytes"] = len(b"tampered"); entry["sha256"] = tool.digest(path)
                (self.output / tool.INDEX_NAME).write_text(json.dumps(changed), encoding="utf-8")
                with self.assertRaises(ValueError):
                    tool.validate_assets(self.output)
                path.write_bytes(old)


if __name__ == "__main__":
    unittest.main()
