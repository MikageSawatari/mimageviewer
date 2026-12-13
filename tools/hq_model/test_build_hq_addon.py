import hashlib
import json
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import build_hq_addon as builder


class BuildHqTests(unittest.TestCase):
    def test_checkout_attributes_preserve_license_and_notice_with_autocrlf(self):
        result = subprocess.run(
            ["git", "-c", "core.autocrlf=true", "check-attr", "text", "eol", "--",
             "tools/hq_model/realesrgan-LICENSE.txt", "tools/hq_model/NOTICE"],
            cwd=builder.REPO, check=True, capture_output=True, text=True,
        ).stdout
        self.assertIn("tools/hq_model/realesrgan-LICENSE.txt: text: unset", result)
        self.assertIn("tools/hq_model/NOTICE: eol: lf", result)
        self.assertNotIn(b"\r", (Path(__file__).parent / "NOTICE").read_bytes())

    def test_catalog_reads_four_actual_identities_and_can_add_extra_row(self):
        rows = builder.catalog()
        self.assertEqual(len(rows), 4)
        self.assertEqual(sum(row[0] for row in rows.values()), 152803260)
        source = (builder.REPO / "src/ai/model_catalog.rs").read_text(encoding="utf-8")
        source += '''    BuiltinModelDescriptor {
            license: "CC0", location: ModelLocation::HqPackExtra("extra.onnx"),
            download: Some(DownloadIdentity { bytes: 1, sha256: "''' + "0" * 64 + '''" }),
        }'''
        self.assertEqual(len(builder.catalog(source)), 5)

    def test_build_checks_originals_and_rejects_changed_index_and_assets(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            models = root / "models"
            models.mkdir()
            body = b"exact-original"
            original = models / "fixture.onnx"
            original.write_bytes(body)
            license_path = root / "upstream-license"
            license_path.write_bytes(builder.REALESRGAN_LICENSE.read_bytes())
            rows = {original.name: (len(body), hashlib.sha256(body).hexdigest(), "BSD-3-Clause")}
            with patch.object(builder, "catalog", return_value=rows):
                output = root / "output"
                index = builder.build(models, license_path, output)
                self.assertEqual((output / original.name).read_bytes(), body)
                self.assertEqual(original.read_bytes(), body)
                self.assertEqual(len(index["files"]), 3)
                self.assertIn("Copyright (c) 2021, Xintao Wang", (output / "LICENSE").read_text())
                self.assertIn("unconfirmed", (output / "NOTICE").read_text())
                with self.assertRaises(ValueError):
                    builder.build(models, license_path, output)
                index["files"][0]["sha256"] = "0" * 64
                (output / builder.INDEX).write_text(json.dumps(index))
                with self.assertRaises(ValueError):
                    builder.validate_assets(output)
                original.write_bytes(b"wrong original")
                with self.assertRaises(ValueError):
                    builder.build(models, license_path, root / "second-output")
                self.assertFalse((root / "second-output").exists())

    def test_short_license_is_rejected_before_output_creation(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "LICENSE"
            path.write_text("BSD-3-Clause")
            with self.assertRaises(ValueError):
                builder.license_text(path)

    def test_pinned_license_rejects_same_size_mutation(self):
        self.assertIn("Copyright (c) 2021, Xintao Wang", builder.license_text())
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "LICENSE"
            body = bytearray(builder.REALESRGAN_LICENSE.read_bytes())
            body[0] ^= 1
            path.write_bytes(body)
            with self.assertRaises(ValueError):
                builder.license_text(path)


if __name__ == "__main__":
    unittest.main()
