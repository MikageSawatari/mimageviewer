"""Tiny offline fixtures for TensorRT assets; no GPU, network or product process."""
import copy
import hashlib
import io
import json
import shutil
import stat
import tempfile
import unittest
import uuid
from contextlib import ExitStack, redirect_stderr, redirect_stdout
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import build_mangajanai_trt_addon as builder


def identity(body):
    return len(body), hashlib.sha256(body).hexdigest()


def file_summary(name, body):
    size, sha256 = identity(body)
    return dict(filename=name, bytes=size, sha256=sha256)


class BuildMangaJaNaiTrtTests(unittest.TestCase):
    def setUp(self):
        self.stack = ExitStack()
        self.addCleanup(self.stack.close)
        # Python 3.13's owner-only TemporaryDirectory ACL can exclude the
        # Windows sandbox token. Inherit the parent's DACL instead, retaining
        # a random 128-bit name and exclusive creation for fixture isolation.
        self.root = Path(tempfile.gettempdir()) / ("miv-trt-assets-" + uuid.uuid4().hex)
        self.root.mkdir()
        self.addCleanup(shutil.rmtree, self.root)
        self.engines = self.root / "engines"
        self.engines.mkdir()
        self.output = self.root / "output"
        self.license = self.root / "current.txt"
        self.tag_license = self.root / "tag.txt"
        self.license.write_bytes(b"fake-current-license")
        self.tag_license.write_bytes(b"fake-tag-license")
        self.models = {
            name: identity(f"fake-onnx-{i}".encode())
            for i, name in enumerate(builder.MODELS)
        }
        self.stack.enter_context(patch.object(builder, "MODELS", self.models))
        self.stack.enter_context(patch.object(builder, "LICENSES", {
            "LICENSE": identity(self.license.read_bytes()),
            "LICENSE-1.0.0": identity(self.tag_license.read_bytes()),
        }))
        self.bodies = {}
        models = []
        for i, kind in enumerate(builder.ENGINE_HASHES):
            engine, profile = builder.engine_names(kind)
            self.bodies[engine] = f"fake-engine-{i}".encode()
            self.bodies[profile] = f"fake-profile-{i}".encode()
            onnx = builder.onnx_name(kind)
            size, sha256 = self.models[onnx]
            models.append(dict(
                kind=kind, tile=512 if kind.startswith("mangajanai_2x_") else 256,
                onnx=dict(filename=onnx, bytes=size, sha256=sha256),
                engine=file_summary(engine, self.bodies[engine]),
                profile=file_summary(profile, self.bodies[profile]), elapsed_ms=123 + i,
            ))
        self.marker = dict(version=3, trt_version="10.16.1.11", ort_gpu_version="1.24.2",
                           cuda_cudart_version="12.9.79")
        self.summary = dict(
            fp16=True, hardware_compatible=True, builder_optimization_level=3,
            install_ok=json.dumps(self.marker), created_at="2026-12-01T00:00:00Z", models=models,
        )
        for name, body in self.bodies.items():
            (self.engines / name).write_bytes(body)
        self.write_summary()

    def write_summary(self, summary=None):
        (self.engines / "build-summary.json").write_text(
            json.dumps(self.summary if summary is None else summary), encoding="utf-8")

    def build(self):
        return builder.build(self.engines, self.license, self.tag_license, self.output)

    def assert_build_rejected(self, summary=None):
        if summary is not None:
            self.write_summary(summary)
        with self.assertRaises(ValueError):
            self.build()
        self.assertFalse(self.output.exists(), "invalid input must not create output")

    def test_valid_build_has_32_assets_and_fixed_profile_kinds(self):
        index = self.build()
        self.assertEqual(index, builder.validate_assets(self.output))
        self.assertEqual(index, json.loads((self.output / builder.INDEX_NAME).read_text()))
        self.assertEqual(index["schema"], 1)
        self.assertEqual(index["model_id"], "mangajanai-v1-fp16-trtpack3-ampere-plus")
        self.assertEqual(len(index["files"]), 31)
        self.assertEqual(len(list(self.output.iterdir())), 32)
        self.assertFalse((self.output / "build-summary.json").exists())
        self.assertFalse(list(self.output.glob("*.onnx")))
        by_name = {entry["name"]: entry for entry in index["files"]}
        for kind in builder.ENGINE_HASHES:
            engine, profile = builder.engine_names(kind)
            self.assertEqual(by_name[engine]["kind"], "model")
            self.assertEqual(by_name[profile]["kind"], "profile")
        for name in ["LICENSE", "LICENSE-1.0.0"]:
            self.assertEqual(by_name[name]["kind"], "license")
        self.assertEqual(by_name["NOTICE"]["kind"], "notice")
        for entry in index["files"]:
            self.assertEqual(identity((self.output / entry["name"]).read_bytes()),
                             (entry["bytes"], entry["sha256"]))
            self.assertEqual(entry["license"], builder.LICENSE_HISTORY)
            self.assertEqual(entry["parts"], [])
        for name, body in self.bodies.items():
            self.assertEqual((self.output / name).read_bytes(), body)

    def test_notice_records_conversion_source_pairs_and_license_history(self):
        self.build()
        notice = (self.output / "NOTICE").read_text(encoding="utf-8")
        for text in ["the-database", "5e9db8e5", "d373dcf7", "d2f8f92d", "CC BY-NC 4.0",
                     "CC BY-NC-SA 4.0", "LICENSE-1.0.0", "applicable terms", builder.ARCHIVE_SHA256]:
            self.assertIn(text, notice)
        self.assertIn(
            "input 1x3x512x512 for the 2x models and 1x3x256x256 for the 4x models",
            notice,
        )
        self.assertIn(
            "The engines were generated with NVIDIA TensorRT 10.16.1.11. Running them requires "
            "mImageViewer's TensorRT acceleration pack, which is distributed under NVIDIA's license terms.",
            notice,
        )
        pair_lines = []
        for kind in builder.ENGINE_HASHES:
            onnx = builder.onnx_name(kind)
            line = f"  {onnx}  {self.models[onnx][1]}  ->  {builder.engine_names(kind)[0]}"
            self.assertEqual(notice.splitlines().count(line), 1)
            pair_lines.append(line)
        self.assertEqual(len(pair_lines), 14)
        self.assertFalse((self.output / "NOTICE-NVIDIA.txt").exists())
        self.assertNotIn("no reverse engineering", notice.lower())
        self.assertNotIn("may not reverse engineer", notice.lower())

    def test_model_order_does_not_change_kind_to_engine_mapping(self):
        self.summary["models"].reverse()
        self.write_summary()
        index = self.build()
        self.assertEqual(index, builder.validate_assets(self.output))
        self.assertEqual({entry["name"] for entry in index["files"] if entry["kind"] == "model"},
                         {builder.engine_names(kind)[0] for kind in builder.ENGINE_HASHES})

    def test_summary_requires_exact_options_and_types(self):
        cases = {
            "fp16": [False, 1, "true", None],
            "hardware_compatible": [False, 1, "true", None],
            "builder_optimization_level": [2, True, "3", None],
        }
        for field, values in cases.items():
            for value in values:
                with self.subTest(field=field, value=value):
                    summary = copy.deepcopy(self.summary)
                    summary[field] = value
                    self.assert_build_rejected(summary)
            with self.subTest(missing=field):
                summary = copy.deepcopy(self.summary)
                del summary[field]
                self.assert_build_rejected(summary)

    def test_summary_requires_fixed_tile_and_integer_type_for_every_model(self):
        self.assertEqual(len(self.summary["models"]), 14)
        self.assertNotIn("tile", self.summary)
        for i, model in enumerate(self.summary["models"]):
            expected = 512 if model["kind"].split("_")[1] == "2x" else 256
            self.assertEqual(model["tile"], expected)
            for value in [256 if expected == 512 else 512, 0, -1, True,
                          str(expected), float(expected), None]:
                with self.subTest(kind=model["kind"], tile=value):
                    summary = copy.deepcopy(self.summary)
                    summary["models"][i]["tile"] = value
                    self.assert_build_rejected(summary)
            with self.subTest(kind=model["kind"], missing="tile"):
                summary = copy.deepcopy(self.summary)
                del summary["models"][i]["tile"]
                self.assert_build_rejected(summary)

    def test_legacy_summary_with_global_tile_and_no_model_tiles_is_rejected(self):
        summary = copy.deepcopy(self.summary)
        summary["tile"] = 256
        for model in summary["models"]:
            del model["tile"]
        self.assert_build_rejected(summary)

    def test_install_ok_requires_json_text_and_fixed_versions_with_types(self):
        for value in [None, self.marker, "", "not-json", "null", "[]", "3"]:
            with self.subTest(install_ok=value):
                summary = copy.deepcopy(self.summary)
                summary["install_ok"] = value
                self.assert_build_rejected(summary)
        for field in self.marker:
            for value in [None, True, 4 if field == "version" else "wrong-version",
                          3.0 if field == "version" else 123,
                          "3" if field == "version" else "wrong-version"]:
                with self.subTest(field=field, value=value):
                    marker = dict(self.marker, **{field: value})
                    summary = dict(self.summary, install_ok=json.dumps(marker))
                    self.assert_build_rejected(summary)
            with self.subTest(missing=field):
                marker = dict(self.marker)
                del marker[field]
                self.assert_build_rejected(dict(self.summary, install_ok=json.dumps(marker)))
        summary = copy.deepcopy(self.summary)
        del summary["install_ok"]
        self.assert_build_rejected(summary)

    def test_summary_requires_all_fourteen_models_once(self):
        rows = self.summary["models"]
        for models in [rows[:-1], rows + [rows[0]], [], None, {},
                       [dict(rows[0], kind="unknown"), *rows[1:]]]:
            with self.subTest(models=models):
                self.assert_build_rejected(dict(self.summary, models=models))
        summary = copy.deepcopy(self.summary)
        summary["models"][1]["kind"] = summary["models"][0]["kind"]
        self.assert_build_rejected(summary)

    def test_summary_rejects_wrong_onnx_identity(self):
        for field, value in [("filename", "other.onnx"), ("filename", "../escape.onnx"),
                             ("sha256", "0" * 64), ("bytes", 1), ("bytes", True)]:
            with self.subTest(field=field, value=value):
                summary = copy.deepcopy(self.summary)
                summary["models"][0]["onnx"][field] = value
                self.assert_build_rejected(summary)

    def test_summary_requires_engine_profile_names_sizes_and_hashes(self):
        for artifact in ["engine", "profile"]:
            for field, value in [("filename", "other." + artifact),
                                 ("filename", "../escape." + artifact),
                                 ("filename", "dir/escape." + artifact),
                                 ("filename", "dir\\escape." + artifact),
                                 ("filename", "/absolute." + artifact),
                                 ("filename", "C:drive." + artifact),
                                 ("sha256", "0" * 64), ("sha256", "ABC"),
                                 ("bytes", 0), ("bytes", 1), ("bytes", True),
                                 ("bytes", "13")]:
                with self.subTest(artifact=artifact, field=field, value=value):
                    summary = copy.deepcopy(self.summary)
                    summary["models"][0][artifact][field] = value
                    self.assert_build_rejected(summary)
            for missing in [False, True]:
                with self.subTest(artifact=artifact, missing=missing):
                    summary = copy.deepcopy(self.summary)
                    if missing:
                        del summary["models"][0][artifact]
                    else:
                        summary["models"][0][artifact] = None
                    self.assert_build_rejected(summary)

    def test_summary_rejects_colliding_and_case_changed_artifact_names(self):
        for artifact in ["engine", "profile"]:
            summary = copy.deepcopy(self.summary)
            summary["models"][1][artifact] = dict(summary["models"][0][artifact])
            with self.subTest(artifact=artifact, collision=True):
                self.assert_build_rejected(summary)
            summary = copy.deepcopy(self.summary)
            summary["models"][0][artifact]["filename"] = (
                summary["models"][0][artifact]["filename"].upper())
            with self.subTest(artifact=artifact, case_changed=True):
                self.assert_build_rejected(summary)

    def test_missing_summary_and_artifacts_are_rejected(self):
        for name in ["build-summary.json", *builder.engine_names(next(iter(builder.ENGINE_HASHES)))]:
            with self.subTest(name=name):
                path = self.engines / name
                body = path.read_bytes()
                path.unlink()
                self.assert_build_rejected()
                path.write_bytes(body)

    def test_malformed_or_duplicate_key_summary_json_is_rejected(self):
        path = self.engines / "build-summary.json"
        for text in ["{", "[]", "null", '{"tile":256,"tile":256}']:
            with self.subTest(text=text):
                path.write_text(text, encoding="utf-8")
                self.assert_build_rejected()

    def test_actual_engine_and_profile_size_and_hash_are_checked(self):
        for name in builder.engine_names(next(iter(builder.ENGINE_HASHES))):
            original = self.bodies[name]
            for body in [original + b"x", b"x" * len(original)]:
                with self.subTest(name=name, body=body):
                    (self.engines / name).write_bytes(body)
                    self.assert_build_rejected()
            (self.engines / name).write_bytes(original)

    def test_extra_file_and_directory_are_rejected(self):
        extra = self.engines / "unexpected.txt"
        extra.write_bytes(b"extra")
        self.assert_build_rejected()
        extra.unlink()
        extra.mkdir()
        self.assert_build_rejected()

    def test_reparse_points_in_sources_output_and_ancestors_are_rejected(self):
        original_lstat = Path.lstat
        paths = [self.engines, self.root, self.license, self.tag_license, self.output,
                 self.engines / "build-summary.json",
                 self.engines / next(iter(self.bodies))]
        for target in paths:
            for mode, attributes in [(stat.S_IFREG, 0x400), (stat.S_IFLNK, 0)]:
                def reparse_lstat(path, *args, **kwargs):
                    if path.absolute() == target.absolute():
                        return SimpleNamespace(st_mode=mode, st_file_attributes=attributes)
                    return original_lstat(path, *args, **kwargs)

                with self.subTest(target=target, mode=mode), patch.object(Path, "lstat", reparse_lstat):
                    self.assert_build_rejected()

    def test_both_licenses_require_original_size_and_hash(self):
        for path in [self.license, self.tag_license]:
            original = path.read_bytes()
            for body in [original + b"x", b"x" * len(original)]:
                with self.subTest(path=path, body=body):
                    path.write_bytes(body)
                    self.assert_build_rejected()
            path.write_bytes(original)

    def test_nonempty_output_and_existing_file_are_unchanged(self):
        self.output.mkdir()
        keep = self.output / ".keep"
        keep.write_bytes(b"keep-existing")
        with self.assertRaises(ValueError):
            self.build()
        self.assertEqual({p.name: p.read_bytes() for p in self.output.iterdir()},
                         {".keep": b"keep-existing"})
        keep.unlink()
        self.output.rmdir()
        self.output.write_bytes(b"existing-file")
        with self.assertRaises(ValueError):
            self.build()
        self.assertEqual(self.output.read_bytes(), b"existing-file")

    def test_per_file_and_total_limits_apply_before_output_creation(self):
        for constant, limit in [("MAX_FILE_BYTES", 1), ("MAX_TOTAL_BYTES", 1)]:
            with self.subTest(constant=constant), patch.object(builder, constant, limit):
                self.assert_build_rejected()

    def test_verify_rejects_index_identity_and_file_contract_changes(self):
        index = self.build()
        index_path = self.output / builder.INDEX_NAME
        cases = []
        for field, value in [("schema", 2), ("schema", True), ("model_id", "other"),
                             ("unknown", "extra-index-field")]:
            cases.append(dict(index, **{field: value}))
        for field, value in [("kind", "profile"), ("license", "CC BY-NC 4.0"),
                             ("parts", [dict(name="part")]), ("name", "../escape.engine"),
                             ("bytes", 0), ("bytes", True), ("bytes", "13"),
                             ("sha256", "ABC"), ("sha256", "0" * 64),
                             ("unknown", "extra-file-field")]:
            changed = copy.deepcopy(index)
            changed["files"][0][field] = value
            cases.append(changed)
        cases.extend([dict(index, files=index["files"][:-1]),
                      dict(index, files=[*index["files"], index["files"][0]])])
        changed = copy.deepcopy(index)
        changed["files"][1]["name"] = changed["files"][0]["name"]
        cases.append(changed)
        for changed in cases:
            with self.subTest(changed=changed):
                index_path.write_text(json.dumps(changed), encoding="utf-8")
                with self.assertRaises(ValueError):
                    builder.validate_assets(self.output)

    def test_verify_rejects_profile_as_model(self):
        index = self.build()
        entry = next(row for row in index["files"] if row["kind"] == "profile")
        entry["kind"] = "model"
        (self.output / builder.INDEX_NAME).write_text(json.dumps(index), encoding="utf-8")
        with self.assertRaises(ValueError):
            builder.validate_assets(self.output)

    def test_verify_checks_actual_content_missing_files_and_extra_files(self):
        index = self.build()
        for entry in index["files"]:
            path = self.output / entry["name"]
            original = path.read_bytes()
            with self.subTest(tampered=path.name):
                path.write_bytes(b"x" * len(original))
                with self.assertRaises(ValueError):
                    builder.validate_assets(self.output)
            path.unlink()
            with self.subTest(missing=path.name), self.assertRaises(ValueError):
                builder.validate_assets(self.output)
            path.write_bytes(original)
        extra = self.output / "unexpected.txt"
        extra.write_bytes(b"extra")
        with self.assertRaises(ValueError):
            builder.validate_assets(self.output)

    def test_verify_checks_fixed_license_identity_even_if_index_is_rehashed(self):
        index = self.build()
        entry = next(row for row in index["files"] if row["name"] == "LICENSE")
        body = b"x" * entry["bytes"]
        (self.output / "LICENSE").write_bytes(body)
        entry["sha256"] = identity(body)[1]
        (self.output / builder.INDEX_NAME).write_text(json.dumps(index), encoding="utf-8")
        with self.assertRaises(ValueError):
            builder.validate_assets(self.output)

    def test_verify_checks_fixed_notice_even_if_index_is_rehashed(self):
        index = self.build()
        entry = next(row for row in index["files"] if row["name"] == "NOTICE")
        body = b"x" * entry["bytes"]
        (self.output / "NOTICE").write_bytes(body)
        entry["sha256"] = identity(body)[1]
        (self.output / builder.INDEX_NAME).write_text(json.dumps(index), encoding="utf-8")
        with self.assertRaises(ValueError):
            builder.validate_assets(self.output)

    def test_verify_applies_pack_size_limits(self):
        self.build()
        for constant in ["MAX_FILE_BYTES", "MAX_TOTAL_BYTES"]:
            with self.subTest(constant=constant), patch.object(builder, constant, 1):
                with self.assertRaises(ValueError):
                    builder.validate_assets(self.output)

    def test_cli_build_and_verify_print_same_index(self):
        output = io.StringIO()
        with redirect_stdout(output):
            result = builder.main(["--engines", str(self.engines), "--license", str(self.license),
                                   "--tag-license", str(self.tag_license), "--output", str(self.output)])
        self.assertEqual(result, 0)
        index = json.loads(output.getvalue())
        output = io.StringIO()
        with redirect_stdout(output):
            result = builder.main(["--verify-assets", str(self.output)])
        self.assertEqual(result, 0)
        self.assertEqual(json.loads(output.getvalue()), index)

    def test_cli_invalid_summary_returns_failure_without_output(self):
        self.summary["models"][0]["tile"] = 256
        self.write_summary()
        output, errors = io.StringIO(), io.StringIO()
        with redirect_stdout(output), redirect_stderr(errors):
            result = builder.main(["--engines", str(self.engines), "--license", str(self.license),
                                   "--tag-license", str(self.tag_license), "--output", str(self.output)])
        self.assertEqual(result, 1)
        self.assertEqual(output.getvalue(), "")
        self.assertTrue(errors.getvalue())
        self.assertFalse(self.output.exists())


if __name__ == "__main__":
    unittest.main()
