import contextlib
import io
from pathlib import Path
import unittest
from unittest.mock import patch
from uuid import uuid4

from rewrite_log_calls import Rewrite, main


class RewriteTests(unittest.TestCase):
    def rewrite(self, source, path='src/example.rs'):
        return Rewrite(source, path).rewrite()

    def test_rust_lexical_boundaries(self):
        source = '''// logger::log("ignored");
/* /* logger::log("ignored") */ nested */
let fake = r###"logger::log(format!("{)}"))"###;
let bytes = br#"logger::log(\")"#;
let c = ')'; let b = b'('; let lifetime: &'a str = "x";
crate::logger::log(format!(r#"{{ {name} )"#, name = name,));
'''
        expected = source.replace('crate::logger::log(format!(r#"{{ {name} )"#, name = name,));',
                                  'crate::log!(r#"{{ {name} )"#, name = name,);')
        self.assertEqual(self.rewrite(source)[0], expected)

    def test_fixed_and_multiline(self):
        source = '''super::logger::log("{literal}".to_owned());
logger::log(&format!(
    "{{}} {0} {name:?}",
    value,
    name = path.display(),
));'''
        expected = '''crate::log!("{{literal}}");
crate::log!(
    "{{}} {0} {name:?}",
    value,
    name = path.display(),
);'''
        self.assertEqual(self.rewrite(source)[0], expected)

    def test_perf_nested(self):
        source = '''crate::perf::event("ui", "frame", key, seq, &[
          ("ms", Value::from(ms)), ("ok", true.into()),
          ("info", serde_json::json!({"size": x, "parts": [2, {"n": n}, null]})),
        ]);'''
        expected = '''crate::perf_event!(
    "ui",
    "frame",
    optional_key = key,
    seq = seq,
    {
        "ms": ms,
        "ok": true,
        "info": {"size": x, "parts": @array [2, {"n": n}, None::<u64>]},
    },
);'''
        self.assertEqual(self.rewrite(source)[0], expected)

    def test_residuals(self):
        source = '''logger::log(format!("{} {}", before, queue.pop()));
logger::log(message);
perf::event("ui", "frame", None, 2, &fields);
perf::event("ui", "frame", None, 2, &[(name, json!(1))]);
perf::event("ui", "frame", None, 2, &[("name", json!({(name): 1}))]);'''
        result, records = self.rewrite(source)
        self.assertEqual(source, result)
        self.assertEqual([r[2] for r in records], ['evaluation', 'built-text', 'built-fields', 'dynamic-field', 'field-value'])

    def test_optional_perf_value(self):
        source = 'perf::event("ui", "start", None, 0, &[("n", n.map_or(Value::Null, Value::from))]);'
        expected = 'crate::perf_event!("ui", "start", seq = 0, {"n": n});'
        self.assertEqual(self.rewrite(source)[0], expected)

    def test_option_map_and_static_field_name(self):
        source = ('perf::event("ui", "start", None, 0, '
                  '&[(stringify!(status), status.map(Value::from).unwrap_or(Value::Null))]);')
        expected = 'crate::perf_event!("ui", "start", seq = 0, {"status": status});'
        self.assertEqual(self.rewrite(source)[0], expected)

    def test_iterator_consumption_and_opaque_callbacks_are_not_lazy(self):
        for expression in ("iter.count()", "iter.sum()", "iter.collect::<Vec<_>>()", "iter.last()", "iter.next()", "iter.min()", "iter.max()", "iter.fold(0, record)", "iter.any(record)", "iter.all(record)", "iter.find(record)", "iter.position(record)", "iter.map(record)", "option.map_or(0, record)"):
            source = f'logger::log(format!("value={{}}", {expression}));'
            rewritten, *_ = self.rewrite(source)
            if rewritten != source:
                self.assertIn("let __log_arg_", rewritten, expression)

    def test_command_output_is_not_moved_into_lazy_logging(self):
        source = ('let mut command = std::process::Command::new("example.exe");\n'
                  'crate::logger::log(format!("success={}", command.output().is_ok()));')
        rewritten, records = self.rewrite(source)
        self.assertEqual(rewritten, source)
        self.assertEqual([record[2] for record in records], ['evaluation'])

    def test_metadata_presence_and_orientation_are_not_logged(self):
        root = Path(__file__).resolve().parents[1]
        ingest = (root / 'src/ingest_worker.rs').read_text(encoding='utf-8')
        for field in ('"has_text"', '"has_png_prompt"', '"stored_text_bytes"', '"text_bytes"'):
            self.assertNotIn(field, ingest)
        for name in ('thumbnail.rs', 'seek_strip_thumbs.rs', 'tile_thumbnails.rs'):
            source = (root / 'src/video' / name).read_text(encoding='utf-8')
            for field in ('orientation=', 'orientation_rotation=', 'orientation_reflected='):
                self.assertNotIn(field, source, name)

    def test_redacted_display_integrity_document_identity(self):
        from analyze_perf import cmd_display_integrity
        from contextlib import redirect_stdout
        from io import StringIO
        doc = "<p 1111111111111111/2222222222222222.pdf d0 n15 f5>"
        other = "<p 1111111111111111/3333333333333333.pdf d0 n15 f5>"
        paint = {"cat": "fs", "kind": "paint", "key": "<p 1111111111111111/4444444444444444.bin d0 n18 f5>", "doc_kind": "pdf", "doc": doc, "source": "direct", "t": 1.0}
        draw = {"cat": "fs", "kind": "continuous_draw", "key": "<p 1111111111111111/5555555555555555.bin d0 n18 f5>", "doc_kind": "pdf", "doc": doc, "from_holdover": False, "t": 2.0}
        with redirect_stdout(StringIO()):
            self.assertEqual(cmd_display_integrity([paint, draw], True), 0)
            self.assertNotEqual(cmd_display_integrity([paint, dict(draw, doc=other)], True), 0)
            legacy_paint = {k: v for k, v in paint.items() if k not in ("doc", "doc_kind")}
            legacy_draw = {k: v for k, v in draw.items() if k not in ("doc", "doc_kind")}
            self.assertEqual(cmd_display_integrity([dict(legacy_paint, key="pdf::A.pdf#1"), dict(legacy_draw, key="pdf::A.pdf#2")], True), 0)
            self.assertNotEqual(cmd_display_integrity([dict(legacy_paint, key="pdf::A.pdf#1"), dict(legacy_draw, key="pdf::B.pdf#2")], True), 0)

    def test_analysis_producer_contracts(self):
        root = Path(__file__).resolve().parents[1]

        def source(path):
            return (root / path).read_text(encoding="utf-8")

        def function(path, name):
            text = source(path)
            rewrite = Rewrite(text, path)
            words = rewrite.words
            start = next(i for i in range(len(words) - 1)
                         if words[i:i + 2] == ["fn", name])
            body = next(i for i in range(start + 2, len(words)) if words[i] == "{")
            return rewrite.raw(body + 1, rewrite.pairs[body])

        tile = function("src/ai/upscale.rs", "emit_tile_timing")
        self.assertIn('"route": timing.route', tile)
        upscale = source("src/ai/upscale.rs")
        for route in ("trt", "trt_fallback_dml"):
            self.assertIn(f'breakdown.route = "{route}"', upscale)
        self.assertIn("'trt'", source("scripts/run-trt-1122-bench.ps1"))
        self.assertIn('"model": model_kind.log_label().as_ref()', upscale)
        self.assertIn('kind.as_str()', source("src/ai/trt_worker_runtime.rs"))
        self.assertIn('ScriptMarker::new(message)', source("src/test_script.rs"))

        request = function("src/video/mod.rs", "play_requested_perf_fields")
        self.assertIn('"engine_state": self.engine_state_name()', request)
        states = function("src/video/mod.rs", "engine_state_code_name")
        for state in ("Paused", "Seeking", "Buffering"):
            self.assertIn(f'"{state}"', states)
        clock = source("src/video/clock.rs")
        for kind in ("precise", "frame_step"):
            self.assertIn(f'"seek_kind": "{kind}"', clock)
        self.assertIn('"direction": direction', clock)
        entered = function("src/video/engine/actor.rs", "playing_entered_perf_fields")
        for word in ("audio", "wall"):
            self.assertIn(f'=> "{word}"', entered)
        self.assertIn('"source": match anchor.source', entered)
        audio = source("src/video/audio.rs")
        for stage in ("user_vst", "effetune"):
            self.assertIn(f'crate::perf_value!("{stage}")', audio)

        turn = function("src/ui_fullscreen/page_turn.rs", "emit")
        for field in ("context", "window", "operation_id", "style", "reason", "phase"):
            self.assertIn(f'"{field}":', turn)
        self.assertRegex(turn, r'crate::perf_event!\(\s*"page_turn_animation"')
        self.assertIn('"allocation":', source("src/ui_fullscreen/page_turn.rs"))
        self.assertIn('"source_texture_id":', source("src/ui_fullscreen/page_turn.rs"))

        qa = function("src/test_script/release_checks.rs", "qa_perf_fields")
        for field in ("request_id", "key", "idx", "items_gen", "origin", "from_cache",
                      "close_sequence", "targets", "model", "backend"):
            self.assertIn(f'"{field}"', qa)
        self.assertIn("'--log-names'", source("scripts/ui-smoke/release-checks/Run.ps1"))

        pdf = source("src/pdf_loader.rs")
        for field in ('"busy": busy_count', '"priority": priority',
                      '"rtt_ms": ms', '"worker_render_ms": worker_render_ms'):
            self.assertIn(field, pdf)
        queue_analyzer = source("scripts/_analyze_pdf_queue.py")
        self.assertIn("ev.get('rtt_ms')", queue_analyzer)
        self.assertIn("ev.get('worker_render_ms')", queue_analyzer)
        gesture = function("src/folder_pane.rs", "log_folder_pane_gesture")
        for kind in ("reset", "input_discard", "continuation_gate", "not_continued",
                     "toggle", "continued", "single"):
            self.assertIn(f'"{kind}" => "gesture_{kind}"', gesture)

    def test_eager_single_effect(self):
        source = 'logger::log(format!("{value:?}", value = queue.pop(),));'
        expected = '{ let __miv_log_arg = queue.pop(); crate::log!("{value:?}", value = __miv_log_arg,) };'
        self.assertEqual(self.rewrite(source)[0], expected)

    def test_external_crate(self):
        self.assertEqual(self.rewrite('mimageviewer::logger::log("fixed");', 'src/bin/example.rs')[0],
                         'mimageviewer::log!("fixed");')

    def test_literal_escapes(self):
        source = r'logger::log("\u{7b}\u{3042}\x7d\\{".into(),);'
        expected = r'crate::log!("\u{7b}\u{7b}\u{3042}\x7d\x7d\\{{",);'
        self.assertEqual(self.rewrite(source)[0], expected)

    def test_undecided_call_is_listed_and_fails_in_both_modes(self):
        root = Path(__file__).resolve().parent / f'rewrite-test-{uuid4().hex}'
        root.mkdir()
        try:
            path = root / 'src' / 'file.rs'
            path.parent.mkdir()
            original = b'fn f(line: String) { logger::log(line); }\n'
            path.write_bytes(original)
            for extra in ([], ['--check']):
                output = io.StringIO()
                with contextlib.redirect_stdout(output):
                    with patch('sys.argv', ['rewrite_log_calls', '--root', str(root), *extra]):
                        self.assertEqual(main(), 1)
                self.assertIn('src/file.rs:1: logger: ', output.getvalue())
                self.assertIn('1 calls above need a manual rewrite.', output.getvalue())
                self.assertEqual(path.read_bytes(), original)
        finally:
            path.unlink(missing_ok=True)
            path.parent.rmdir()
            root.rmdir()

    def test_bom_crlf_no_second_change_and_check(self):
        root = Path(__file__).resolve().parent / f'rewrite-test-{uuid4().hex}'
        root.mkdir()
        try:
            path = root / 'src' / 'file.rs'
            path.parent.mkdir()
            original = b'\xef\xbb\xbflogger::log("{fixed}");\r\n'
            expected = b'\xef\xbb\xbfcrate::log!("{{fixed}}");\r\n'
            path.write_bytes(original)
            with contextlib.redirect_stdout(io.StringIO()):
                with patch('sys.argv', ['rewrite_log_calls', '--root', str(root), '--check']):
                    self.assertEqual(main(), 1)
                self.assertEqual(path.read_bytes(), original)
                with patch('sys.argv', ['rewrite_log_calls', '--root', str(root)]):
                    self.assertEqual(main(), 0)
                    self.assertEqual(path.read_bytes(), expected)
                    self.assertEqual(main(), 0)
                self.assertEqual(path.read_bytes(), expected)
                with patch('sys.argv', ['rewrite_log_calls', '--root', str(root), '--check']):
                    self.assertEqual(main(), 0)
        finally:
            path.unlink(missing_ok=True)
            path.parent.rmdir()
            root.rmdir()


if __name__ == '__main__':
    unittest.main()
