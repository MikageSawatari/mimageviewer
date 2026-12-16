#!/usr/bin/env python3
"""Synthetic warning-gate regressions; no Cargo or product process is started."""
from collections import Counter
import contextlib
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
from urllib.parse import quote
import uuid

import check_rust_warnings as gate

ROOT = "G:/repo with spaces"


@contextlib.contextmanager
def baseline_fixture():
    # Python 3.13's TemporaryDirectory uses a private Windows ACL that excludes
    # the restricted sandbox token. Inherit the parent ACL for this empty test
    # directory; cleanup removes only the one file created by these tests.
    directory = Path(tempfile.gettempdir()) / ("miv-warning-test-" + uuid.uuid4().hex)
    directory.mkdir()
    path = directory / "baseline.txt"
    try:
        yield path
    finally:
        path.unlink(missing_ok=True)
        directory.rmdir()


def warning(file="src/lib.rs", position=10, lint="dead_code", text="method `label` is never used",
            package="path+file:///G:/repo%20with%20spaces#mimageviewer@5.13.0", target="lib",
            positions=None):
    positions = [position] if positions is None else positions
    return {"reason": "compiler-message", "package_id": package,
            "target": {"src_path": ROOT + "/src/lib.rs", "kind": [target]},
            "message": {"level": "warning", "message": text,
                        "code": {"code": lint} if lint else None,
                        "spans": [{"file_name": file, "is_primary": True,
                                   "byte_start": position, "byte_end": position + 1,
                                   "line_start": position, "column_start": 1}
                                  for position in positions]}}


def collect(*records, root=ROOT):
    return gate.collect_warnings([json.dumps(row) for row in records] +
                                 ['{"reason":"build-finished","success":true}'], root)


class WarningGateTests(unittest.TestCase):
    def test_key_ignores_line_and_column(self):
        self.assertEqual(collect(warning(position=10)), collect(warning(position=100)))
        self.assertEqual(list(collect(warning())), [("src/lib.rs", "dead_code", "method `label` is never used")])

    def test_replays_and_lib_test_deduplicate_but_distinct_calls_count(self):
        self.assertEqual(sum(collect(warning(), warning(target="test"), warning(),
                                    warning(position=20)).values()), 2)

    def test_multiple_primary_spans_count_separately(self):
        counts = collect(warning(text="methods `a` and `b` are never used", positions=[10, 20]))
        self.assertEqual(counts, Counter({("src/lib.rs", "dead_code",
                                         "methods `a` and `b` are never used"): 2}))

    def test_grouped_spans_deduplicate_across_lib_test_and_replays(self):
        text = "multiple methods are never used"
        counts = collect(warning(text=text, positions=[10, 20]),
                         warning(text=text, positions=[20, 10], target="test"),
                         warning(text=text, positions=[10, 20]),
                         warning(text=text, positions=[20]))
        self.assertEqual(counts, Counter({("src/lib.rs", "dead_code", text): 2}))

    def test_grouped_warning_extra_primary_span_stops_with_increase(self):
        text = "multiple methods are never used"
        accepted = collect(warning(text=text, positions=[10, 20]))
        current = collect(warning(text=text, positions=[10, 20, 30]))
        code, output, _ = self.run_main(accepted, current)
        self.assertEqual(code, 1)
        self.assertIn("New/increased rustc warnings", output)
        self.assertIn("+1 src/lib.rs [dead_code] " + text, output)

    def test_scope_and_vendor_path_normalization(self):
        vendor = "path+file:///G:/repo%20with%20spaces/vendor/tantivy#0.26.2"
        one = warning(file=r"vendor\tantivy\src\lib.rs", package=vendor)
        two = warning(file="src/lib.rs", package=vendor)
        three = warning(file=ROOT + "/vendor/tantivy/src/lib.rs", package=vendor)
        four = warning(file="./vendor/tantivy/src/lib.rs", package=vendor)
        outside = warning(package="path+file:///G:/other#outside@1")
        registry = warning(package="registry+https://github.com/rust-lang/crates.io-index#foo@1")
        clippy = warning(lint="clippy::too_many_arguments")
        self.assertEqual(collect(one, two, three, four, outside, registry, clippy),
                         Counter({("vendor/tantivy/src/lib.rs", "dead_code", "method `label` is never used"): 1}))
        egui = warning(file="src/lib.rs", package="egui-winit 0.37.0 (path+file:///G:/repo%20with%20spaces/vendor/egui-winit)")
        self.assertEqual(next(iter(collect(egui)))[0], "vendor/egui-winit/src/lib.rs")

    def test_missing_code_spanless_and_primary_span_selection(self):
        row = warning(lint="")
        row["message"]["spans"].insert(0, dict(row["message"]["spans"][0], file_name="src/other.rs", is_primary=False))
        self.assertEqual(next(iter(collect(row)))[0:2], ("src/lib.rs", ""))
        row["message"]["spans"] = []
        self.assertEqual(sum(collect(row, row).values()), 1)

    def test_parentheses_spaces_and_symbols_in_current_and_legacy_package_ids(self):
        roots = ("G:/repo (2)", "G:/repo (outer (2)) +!&@;$=,[]'",
                 "G:/repo (open", "G:/repo close)", "/tmp/repo (2)?probe")
        for root in roots:
            for encoded in (root, quote(root, safe="/:")):
                source = "path+file://" + ("/" if root.startswith("G:") else "") + encoded
                for package in (source + "#mimageviewer@5.13.0",
                                "mimageviewer 5.13.0 (" + source + ")"):
                    with self.subTest(root=root, package=package):
                        self.assertEqual(gate.package_directory(package), root)
                        counts = collect(warning(package=package), root=root)
                        self.assertEqual(counts, Counter({("src/lib.rs", "dead_code", "method `label` is never used"): 1}))

    def test_registry_and_git_package_ids_remain_excluded(self):
        for kind in ("registry", "git"):
            source = kind + "+https://example.invalid/repo"
            for package in (source + "#dependency@1.0.0",
                            "dependency 1.0.0 (" + source + ")"):
                with self.subTest(package=package):
                    self.assertIsNone(gate.package_directory(package))
                    self.assertEqual(collect(warning(package=package)), Counter())

    def test_unparseable_package_ids_fail_closed_without_updating_baseline(self):
        for package in ("", "mimageviewer", "unknown+file:///G:/repo#name@1",
                        "path+file:///G:/repo", "path+file:///G:/repo#",
                        "mimageviewer 5.13.0 (path+file:///G:/repo", "path+file://#name@1"):
            with self.subTest(package=package):
                result = type("Result", (), {"returncode": 0, "stdout":
                    json.dumps(warning(package=package)) + '\n{"reason":"build-finished","success":true}\n'})()
                with patch.object(gate, "load_baseline", return_value=Counter()), \
                        patch.object(gate.subprocess, "run", return_value=result), \
                        patch.object(gate, "write_baseline") as write, \
                        contextlib.redirect_stderr(io.StringIO()) as output:
                    self.assertEqual(gate.main(["--update"]), 1)
                    write.assert_not_called()
                self.assertIn("Unsupported Cargo package ID", output.getvalue())
                self.assertIn("Warning gate stopped", output.getvalue())
                self.assertNotIn("Push stopped", output.getvalue())
                self.assertNotIn("PUSH_SKIP_CHECKS", output.getvalue())
                self.assertNotIn("Emergency bypass", output.getvalue())

    def test_path_boundaries(self):
        self.assertIsNone(gate.relative_path("G:/repo with spaces-other/src/lib.rs", ROOT))
        self.assertIsNone(gate.relative_path("H:/repo with spaces/src/lib.rs", ROOT))
        self.assertIsNone(gate.relative_path("../escape.rs", ROOT))
        self.assertEqual(gate.relative_path("G:/repo with spaces/src/../lib.rs", ROOT), "lib.rs")
        self.assertEqual(gate.relative_path("/tmp/repo/src/lib.rs", "/tmp/repo"), "src/lib.rs")

    def test_failed_or_malformed_output_fails_closed(self):
        for lines in ([], ["not json"], ['[]'], ['{"reason":"build-finished","success":false}']):
            with self.subTest(lines=lines), self.assertRaises(ValueError):
                gate.collect_warnings(lines, ROOT)

    def test_baseline_round_trip_sorted_and_position_free(self):
        with baseline_fixture() as path:
            counts = collect(warning(position=1), warning(position=2), warning(file="src/a.rs", lint=""))
            gate.write_baseline(path, counts)
            self.assertEqual(gate.load_baseline(path), counts)
            text = path.read_text(encoding="utf-8")
            self.assertTrue(text.startswith("# rustc warning baseline v2"))
            self.assertNotIn("line_start", text)
            self.assertNotIn(b"\r", path.read_bytes())
            self.assertIn('"count": 2', text)

    def test_invalid_baseline_fails_closed(self):
        with baseline_fixture() as path:
            for row in ({"file": "src/lib.rs", "lint": "", "message": "x", "count": True},
                        {"file": "../outside", "lint": "", "message": "x", "count": 1},
                        {"file": "src/lib.rs", "count": 1}):
                path.write_text(gate.HEADER + json.dumps(row), encoding="utf-8")
                for update in (False, True):
                    with self.subTest(row=row, update=update), self.assertRaises(ValueError):
                        gate.load_baseline(path, update=update)
            valid = json.dumps(dict(file="src/lib.rs", lint="", message="x", count=1))
            path.write_text(gate.HEADER + valid + "\n" + valid, encoding="utf-8")
            with self.assertRaises(ValueError):
                gate.load_baseline(path)

    def test_old_baseline_header_stops_before_check_with_regeneration_message(self):
        with baseline_fixture() as path:
            gate.write_baseline(path, collect(warning()))
            old = path.read_text(encoding="utf-8").replace("baseline v2:", "baseline v1:")
            path.write_text(old, encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "regenerate.*--update"):
                gate.load_baseline(path)
            load_baseline = gate.load_baseline
            with patch.object(gate, "load_baseline",
                              side_effect=lambda *args, **kwargs: load_baseline(path, **kwargs)), \
                    patch.object(gate, "run_check") as check, \
                    patch.object(gate, "write_baseline") as write, \
                    contextlib.redirect_stderr(io.StringIO()) as output:
                self.assertEqual(gate.main([]), 1)
                check.assert_not_called()
                write.assert_not_called()
            self.assertIn("baseline v2", output.getvalue())
            self.assertIn("regenerate", output.getvalue())
            self.assertIn("Warning gate stopped", output.getvalue())
            self.assertEqual(path.read_text(encoding="utf-8"), old)

    def test_explicit_update_regenerates_old_baseline_as_v2(self):
        with baseline_fixture() as path:
            gate.write_baseline(path, collect(warning()))
            path.write_text(path.read_text(encoding="utf-8").replace("baseline v2:", "baseline v1:"),
                            encoding="utf-8")
            current = collect(warning(positions=[10, 20]))
            load_baseline, write_baseline = gate.load_baseline, gate.write_baseline
            with patch.object(gate, "load_baseline",
                              side_effect=lambda *args, **kwargs: load_baseline(path, **kwargs)), \
                    patch.object(gate, "run_check", return_value=current), \
                    patch.object(gate, "write_baseline",
                                 side_effect=lambda _, counts: write_baseline(path, counts)), \
                    contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(gate.main(["--update"]), 0)
            self.assertEqual(gate.load_baseline(path), current)
            self.assertTrue(path.read_text(encoding="utf-8").startswith("# rustc warning baseline v2:"))

    def test_missing_or_unknown_baseline_header_is_rejected(self):
        with baseline_fixture() as path:
            for header in ("", "# comment only\n", gate.HEADER.replace("baseline v2:", "baseline v3:")):
                path.write_text(header, encoding="utf-8")
                for update in (False, True):
                    with self.subTest(header=header, update=update), self.assertRaisesRegex(ValueError, "baseline v2"):
                        gate.load_baseline(path, update=update)

    def run_main(self, accepted, current, update=False):
        output = io.StringIO()
        with patch.object(gate, "load_baseline", return_value=accepted), \
                patch.object(gate, "run_check", return_value=current), \
                patch.object(gate, "write_baseline") as write, contextlib.redirect_stderr(output):
            code = gate.main(["--update"] if update else [])
        self.assertNotIn("Push stopped", output.getvalue())
        self.assertNotIn("PUSH_SKIP_CHECKS", output.getvalue())
        self.assertNotIn("Emergency bypass", output.getvalue())
        return code, output.getvalue(), write

    def test_growth_new_keys_decrease_and_update(self):
        counts = collect(warning())
        key = next(iter(counts))
        code, output, _ = self.run_main(counts, Counter({key: 2}))
        self.assertEqual(code, 1)
        for expected in ("+1 src/lib.rs", "#[cfg(test)]", "#[expect", "--update", "commit message", "Warning gate stopped."):
            self.assertIn(expected, output)
        self.assertEqual(self.run_main(Counter(), counts)[0], 1)
        code, output, _ = self.run_main(counts, Counter())
        self.assertEqual(code, 0)
        self.assertIn("disappeared", output)
        code, _, write = self.run_main(Counter(), counts, update=True)
        self.assertEqual(code, 0)
        self.assertEqual(write.call_args.args[1], counts)

    def test_failed_update_preserves_baseline(self):
        with patch.object(gate, "load_baseline", return_value=Counter()), \
                patch.object(gate, "run_check", side_effect=ValueError("failed build")), \
                patch.object(gate, "write_baseline") as write, contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(gate.main(["--update"]), 1)
            write.assert_not_called()

    def test_failure_reports_warning_gate_without_push_bypass(self):
        for failure in (OSError("missing tool"), ValueError("failed check")):
            with self.subTest(failure=failure), \
                    patch.object(gate, "load_baseline", return_value=Counter()), \
                    patch.object(gate, "run_check", side_effect=failure), \
                    contextlib.redirect_stderr(io.StringIO()) as output:
                self.assertEqual(gate.main([]), 1)
            self.assertIn("Warning gate stopped.", output.getvalue())
            for obsolete in ("Push stopped", "PUSH_SKIP_CHECKS", "Emergency bypass"):
                self.assertNotIn(obsolete, output.getvalue())

    def test_cargo_command_pins_package_feature_and_null_stdin(self):
        result = type("Result", (), {"returncode": 0, "stdout": '{"reason":"build-finished","success":true}\n'})()
        with patch.object(gate.subprocess, "run", return_value=result) as run, \
                contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(gate.run_check(Path(ROOT)), Counter())
        self.assertEqual(run.call_args.args[0], ["cargo", "check", "--locked", "-p", "mimageviewer", "--all-targets", "--features", "test-script", "--message-format=json"])
        self.assertEqual(run.call_args.kwargs["stdin"], gate.subprocess.DEVNULL)


if __name__ == "__main__":
    unittest.main()
