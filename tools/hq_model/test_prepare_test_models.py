import hashlib
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import prepare_test_models as prep


class PrepareTestModelsTests(unittest.TestCase):
    def test_legacy_set_comes_from_catalog(self):
        self.assertEqual(len(prep.legacy_models()), 4)
        self.assertEqual(sum(row[0] for row in prep.legacy_models().values()), 152803260)

    def test_real_profile_and_unmarked_destination_are_rejected_without_writes(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            with patch.dict(prep.os.environ, {"APPDATA": str(root)}):
                # Synthetic profile path only: reject before touching its filesystem.
                with self.assertRaises(ValueError):
                    prep.check(root / "mimageviewer/models")
            with self.assertRaises(OSError):
                prep.prepare(root / "originals", root / "data/models", root)
            self.assertFalse((root / "data").exists())

    def test_complete_copy_is_fenced_and_missing_or_corrupt_original_stops_before_writes(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "originals"
            source.mkdir()
            disposable = root / "disposable"
            disposable.mkdir()
            (disposable / prep.MARKER).write_text(prep.MARKER_VALUE, encoding="ascii")
            rows = {}
            for n in range(4):
                body = bytes([n]) * 8
                name = f"model{n}.onnx"
                (source / name).write_bytes(body)
                rows[name] = (len(body), hashlib.sha256(body).hexdigest(), "test")
            with patch.object(prep, "legacy_models", return_value=rows):
                target = disposable / "data/models"
                prep.prepare(source, target, disposable)
                self.assertEqual({p.name for p in target.iterdir()}, set(rows))
                for name in rows:
                    self.assertEqual((target / name).read_bytes(), (source / name).read_bytes())
                with self.assertRaises(ValueError):
                    prep.prepare(source, root / "outside", disposable)
                (source / "model3.onnx").unlink()
                with self.assertRaises(ValueError):
                    prep.prepare(source, disposable / "missing", disposable)
                self.assertFalse((disposable / "missing").exists())
                (source / "model3.onnx").write_bytes(b"wrong!!!")
                with self.assertRaises(ValueError):
                    prep.prepare(source, disposable / "corrupt", disposable)
                self.assertFalse((disposable / "corrupt").exists())
