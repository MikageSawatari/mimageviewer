"""Small fake ONNX protobufs only; never loads a model or GPU runtime."""
import copy
import hashlib
import json
from pathlib import Path
import shutil
import uuid
import unittest
from unittest.mock import patch

import build_sana_colorize_addon as builder
import model_manifest


def sha(body):
    return hashlib.sha256(body).hexdigest()


def varint(value):
    output = bytearray()
    while value >= 128:
        output.append((value & 127) | 128)
        value >>= 7
    output.append(value)
    return bytes(output)


def field(number, body):
    return varint(number << 3 | 2) + varint(len(body)) + body


def fake_onnx():
    # ModelProto.graph -> GraphProto.node -> NodeProto.attribute.
    attribute = field(1, b"allowzero") + b"\x18\x01\xa0\x01\x02"
    node = field(1, b"x") + field(1, b"shape") + field(2, b"y") + field(4, b"Reshape") + field(5, attribute)
    model = b"\x08\x08" + field(7, field(1, node))
    offset = model.index(builder.ATTRIBUTE_BEFORE) + len(builder.ATTRIBUTE_BEFORE)
    return model, offset


class BuilderTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(__file__).absolute().parent / ("test-fixture-" + uuid.uuid4().hex)
        self.root.mkdir()
        self.addCleanup(shutil.rmtree, self.root)
        self.source = self.root / "source"
        self.source.mkdir()
        self.output = self.root / "assets"
        model, offset = fake_onnx()
        models, patched, patches = {}, {}, {}
        for name in model_manifest.MODELS:
            body = model if name.endswith(".onnx") else b"unchanged external weights"
            (self.source / name).write_bytes(body)
            models[name] = len(body), sha(body)
            if name.endswith(".onnx"):
                result = bytearray(body)
                result[offset] = 0
                patches[name] = {"offsets": [offset], "sha256": sha(result)}
                patched[name] = len(result), sha(result)
            else:
                patched[name] = models[name]
        for name, value in [("MODELS", models), ("PATCHES", patches), ("PATCHED_MODELS", patched)]:
            p = patch.object(builder, name, value)
            p.start()
            self.addCleanup(p.stop)

    def build(self):
        return builder.build(self.source, self.output)

    def test_build_patches_only_allowzero_and_keeps_external_names_and_bytes(self):
        index = self.build()
        self.assertEqual(index["model_id"], model_manifest.MODEL_ID)
        self.assertEqual(len(index["files"]), 9)
        self.assertEqual(len(list(self.output.iterdir())), 10)
        for name in builder.MODELS:
            before = (self.source / name).read_bytes()
            after = (self.output / name).read_bytes()
            if name in builder.PATCHES:
                offsets = builder.PATCHES[name]["offsets"]
                self.assertEqual([i for i, (a, b) in enumerate(zip(before, after)) if a != b], offsets)
            else:
                self.assertEqual(before, after)
        self.assertEqual(builder.validate_assets(self.output), index)

    def test_wrong_source_size_and_hash_never_create_output(self):
        p = self.source / "encode.onnx"
        original = p.read_bytes()
        for body in [b"bad", b"x" * len(original)]:
            p.write_bytes(body)
            with self.assertRaises(ValueError):
                self.build()
            self.assertFalse(self.output.exists())

    def test_patch_requires_original_attribute_and_fixed_post_hash(self):
        name = "encode.onnx"
        builder.PATCHES[name]["offsets"] = [0]
        with self.assertRaises(ValueError):
            self.build()

    def test_patch_rejects_wrong_attribute_context_even_with_source_hash_updated(self):
        name = "encode.onnx"
        body = bytearray((self.source / name).read_bytes())
        offset = builder.PATCHES[name]["offsets"][0]
        body[offset - 1] = 0
        (self.source / name).write_bytes(body)
        builder.MODELS[name] = (len(body), sha(body))
        with self.assertRaises(ValueError):
            self.build()

    def test_patch_rejects_duplicate_offsets(self):
        name = "encode.onnx"
        builder.PATCHES[name]["offsets"] *= 2
        with self.assertRaises(ValueError):
            self.build()

    def test_wrong_post_patch_hash_is_rejected(self):
        builder.PATCHED_MODELS["encode.onnx"] = (builder.MODELS["encode.onnx"][0], "0" * 64)
        with self.assertRaises(ValueError):
            self.build()

    def test_nonempty_output_never_overwritten(self):
        self.output.mkdir()
        p = self.output / "keep"
        p.write_bytes(b"keep")
        with self.assertRaises(ValueError):
            self.build()
        self.assertEqual(p.read_bytes(), b"keep")

    def test_index_contract_variants(self):
        original = self.build()
        variants = []
        for key, value in [("schema", 2), ("schema", True), ("model_id", "wrong"), ("extra", 1)]:
            c = copy.deepcopy(original)
            c[key] = value
            variants.append(c)
        for key, value in [("name", "../escape"), ("name", "ENCODE.ONNX"), ("kind", "notice"), ("license", "MIT"), ("parts", [{}]), ("bytes", 0), ("bytes", True), ("bytes", builder.MAX_FILE_BYTES + 1), ("sha256", "zz" * 32), ("extra", 0)]:
            c = copy.deepcopy(original)
            c["files"][0][key] = value
            variants.append(c)
        c = copy.deepcopy(original)
        c["files"][1] = copy.deepcopy(c["files"][0])
        variants.append(c)
        c = copy.deepcopy(original)
        c["files"].pop()
        variants.append(c)
        c = copy.deepcopy(original)
        c["files"][0]["bytes"] = builder.MAX_FILE_BYTES
        c["files"][1]["bytes"] = builder.MAX_FILE_BYTES
        variants.append(c)
        for value in variants:
            with self.subTest(value=value):
                (self.output / builder.INDEX_NAME).write_text(json.dumps(value), encoding="utf-8")
                with self.assertRaises(ValueError):
                    builder.validate_assets(self.output)

    def test_tampering_cannot_be_blessed_by_rewriting_index_hash(self):
        index = self.build()
        p = self.output / "encode.onnx"
        body = b"x" * p.stat().st_size
        p.write_bytes(body)
        index["files"][0]["sha256"] = sha(body)
        (self.output / builder.INDEX_NAME).write_text(json.dumps(index), encoding="utf-8")
        with self.assertRaises(ValueError):
            builder.validate_assets(self.output)

    def test_license_and_notice_are_fixed(self):
        index = self.build()
        for name in ["LICENSE", "NOTICE"]:
            p = self.output / name
            body = b"modified"
            p.write_bytes(body)
            entry = next(f for f in index["files"] if f["name"] == name)
            old = copy.deepcopy(entry)
            entry.update(bytes=len(body), sha256=sha(body))
            (self.output / builder.INDEX_NAME).write_text(json.dumps(index), encoding="utf-8")
            with self.assertRaises(ValueError):
                builder.validate_assets(self.output)
            p.write_bytes(builder.canonical_text(name))
            entry.update(old)

    def test_missing_model_is_rejected(self):
        self.build()
        (self.output / "decode.onnx.data").unlink()
        with self.assertRaises(ValueError):
            builder.validate_assets(self.output)

    def test_symlink_is_rejected_when_supported(self):
        link = self.root / "link"
        try:
            link.symlink_to(self.source, target_is_directory=True)
        except (OSError, NotImplementedError):
            self.skipTest("Symlink creation is unavailable")
        with self.assertRaises(ValueError):
            builder.build(link, self.output)

    def test_pinned_manifest_and_license(self):
        self.assertEqual(len(model_manifest.MODELS), 7)
        self.assertEqual(len(model_manifest.PATCHES), 5)
        self.assertEqual(sum(v[0] for v in model_manifest.MODELS.values()), 2700453130)
        license_body = builder.canonical_text("LICENSE")
        self.assertEqual((len(license_body), sha(license_body)), model_manifest.LICENSE_FILE)
        self.assertIn(b"END OF TERMS AND CONDITIONS", license_body)
        for name, patch_value in model_manifest.PATCHES.items():
            self.assertEqual(len(patch_value["offsets"]), len(set(patch_value["offsets"])))
            self.assertTrue(all(0 < o < model_manifest.MODELS[name][0] for o in patch_value["offsets"]))


if __name__ == "__main__":
    unittest.main()
