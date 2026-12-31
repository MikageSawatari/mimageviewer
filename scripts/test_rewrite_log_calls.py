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
