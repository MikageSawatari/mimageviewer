"""Small fake 7z archives; no real models, network, GPU or product processes."""
import hashlib
import json
import shutil
import stat
import tempfile
import unittest
import uuid
from contextlib import ExitStack
from pathlib import Path
from unittest.mock import patch

import py7zr
from py7zr.member import FILE_ATTRIBUTE_UNIX_EXTENSION

import build_mangajanai_addon as builder


def identity(content):
    return len(content), hashlib.sha256(content).hexdigest()


class BuildMangaJaNaiTests(unittest.TestCase):
    def setUp(self):
        self.stack = ExitStack()
        self.addCleanup(self.stack.close)
        # Python 3.13's owner-only TemporaryDirectory ACL can exclude the
        # Windows sandbox token. Inherit the parent's DACL instead, retaining
        # a random 128-bit name and exclusive creation for fixture isolation.
        self.root = Path(tempfile.gettempdir()) / ("miv-model-assets-" + uuid.uuid4().hex)
        self.root.mkdir()
        self.addCleanup(shutil.rmtree, self.root)
        # Same fourteen names as production, with tiny bodies and replaced hashes.
        self.bodies = {name: f"fake-model-{i}".encode() for i, name in enumerate(builder.MODELS)}
        self.models = {name: identity(body) for name, body in self.bodies.items()}
        self.license = self.root / "current.txt"
        self.tag_license = self.root / "tag.txt"
        self.license.write_bytes(b"fake-current-license")
        self.tag_license.write_bytes(b"fake-tag-license")
        self.stack.enter_context(patch.object(builder, "MODELS", self.models))
        self.stack.enter_context(patch.object(builder, "LICENSES", {
            "LICENSE": identity(self.license.read_bytes()),
            "LICENSE-1.0.0": identity(self.tag_license.read_bytes()),
        }))

    def archive(self, names=None, *, link=False, directory=False):
        path = self.root / "source.7z"
        names = list(self.bodies) if names is None else names
        with py7zr.SevenZipFile(path, "w") as archive:
            for i, name in enumerate(names):
                archive.writestr(self.bodies.get(name, b"extra"), f"placeholder-{i}.onnx")
                # Write malicious metadata directly; the public writer sanitizes names.
                member = archive.header.files_info.files[-1]
                member["filename"] = name
                if i == 0 and link:
                    member["attributes"] = FILE_ATTRIBUTE_UNIX_EXTENSION | (stat.S_IFLNK << 16)
                if i == 0 and directory:
                    member["attributes"] = 0x10
        self.stack.enter_context(patch.object(builder, "ARCHIVE_BYTES", path.stat().st_size))
        self.stack.enter_context(patch.object(builder, "ARCHIVE_SHA256", builder.digest(path)))
        return path

    def build(self, path):
        return builder.build(path, self.license, self.tag_license, self.root / "output")

    def test_valid_archive_preserves_files_and_produces_matching_index(self):
        index = self.build(self.archive())
        output = self.root / "output"
        self.assertEqual(index, json.loads((output / builder.INDEX_NAME).read_text()))
        self.assertEqual(len(index["files"]), 17)
        self.assertEqual(len(list(output.iterdir())), 18)
        for entry in index["files"]:
            self.assertEqual(identity((output / entry["name"]).read_bytes()),
                             (entry["bytes"], entry["sha256"]))
            self.assertEqual(entry["license"], builder.LICENSE_HISTORY)
            self.assertEqual(entry["parts"], [])
        for name, body in self.bodies.items():
            self.assertEqual((output / name).read_bytes(), body)
        notice = (output / "NOTICE").read_text()
        for text in ["the-database", "5e9db8e5", "d373dcf7", "d2f8f92d", "without modification",
                     "CC BY-NC 4.0", "CC BY-NC-SA 4.0", "applicable terms"]:
            self.assertIn(text, notice)

    def test_archive_size_and_sha256_rejected_before_output(self):
        for change in ["size", "hash"]:
            with self.subTest(change=change):
                path = self.archive()
                data = path.read_bytes()
                path.write_bytes(data + b"x" if change == "size" else bytes([data[0] ^ 1]) + data[1:])
                with self.assertRaisesRegex(ValueError, "Size mismatch|SHA-256 mismatch"):
                    self.build(path)
                self.assertFalse((self.root / "output").exists())

    def test_missing_extra_duplicate_and_unsafe_members(self):
        names = list(self.bodies)
        cases = [names[:-1], names + ["extra.onnx"], names + [names[0]]]
        cases += [[bad, *names[1:]] for bad in ["../escape.onnx", "dir/model.onnx", "dir\\model.onnx",
                                              "/absolute.onnx", "C:drive.onnx", "..onnx"]]
        for members in cases:
            with self.subTest(members=members):
                with self.assertRaises(ValueError):
                    self.build(self.archive(members))
                self.assertFalse((self.root / "output").exists())

    def test_link_and_directory_rejected(self):
        for mode in ["link", "directory"]:
            with self.subTest(mode=mode):
                with self.assertRaisesRegex(ValueError, "Unsafe"):
                    self.build(self.archive(**{mode: True}))
                self.assertFalse((self.root / "output").exists())

    def test_both_license_hashes_are_checked(self):
        path = self.archive()
        for source in [self.license, self.tag_license]:
            original = source.read_bytes()
            source.write_bytes(b"x" * len(original))
            with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
                self.build(path)
            source.write_bytes(original)
            self.assertFalse((self.root / "output").exists())

    def test_model_hash_and_member_size_are_checked(self):
        path = self.archive()
        name = next(iter(self.models))
        size, sha256 = self.models[name]
        for expected in [(size + 1, sha256), (size, "0" * 64)]:
            with self.subTest(expected=expected), patch.dict(self.models, {name: expected}):
                with self.assertRaises(ValueError):
                    self.build(path)

    def test_existing_output_is_not_overwritten(self):
        output = self.root / "output"
        output.mkdir()
        (output / "keep").write_bytes(b"existing")
        with self.assertRaisesRegex(ValueError, "empty"):
            self.build(self.archive())
        self.assertEqual((output / "keep").read_bytes(), b"existing")

    def test_local_asset_validation_rejects_wrong_kinds_parts_and_tampering(self):
        self.build(self.archive())
        root = self.root / "output"
        path = root / builder.INDEX_NAME
        original = path.read_text()
        for field, value in [("kind", "notice"), ("parts", [dict(name="alternate")]),
                             ("name", "../escape.onnx"), ("license", "CC BY-NC 4.0")]:
            data = json.loads(original)
            data["files"][0][field] = value
            path.write_text(json.dumps(data))
            with self.assertRaises(ValueError):
                builder.validate_assets(root)
        path.write_text(original)
        first = root / next(iter(self.models))
        first.write_bytes(b"x" * first.stat().st_size)
        with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
            builder.validate_assets(root)


if __name__ == "__main__":
    unittest.main()
