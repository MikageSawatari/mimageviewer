//! Source-level guard: debug assertions may observe results, never own updates.

use std::path::Path;

#[derive(Debug)]
struct Token<'a> {
    text: &'a str,
    offset: usize,
}

// Ignore comments and literals so diagnostics, raw-string fixtures and character
// delimiters cannot hide an assertion or extend it into the following statement.
fn tokens(source: &str) -> Vec<Token<'_>> {
    let bytes = source.as_bytes();
    let mut result = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if bytes[i..].starts_with(b"//") {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if bytes[i..].starts_with(b"/*") {
            i += 2;
            let mut depth = 1;
            while i < bytes.len() && depth > 0 {
                if bytes[i..].starts_with(b"/*") {
                    depth += 1;
                    i += 2;
                } else if bytes[i..].starts_with(b"*/") {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            continue;
        }
        // r"...", r###"..."###, and their byte/C-string variants.
        let raw_start = if bytes[i] == b'r' {
            Some(i + 1)
        } else if bytes[i..].starts_with(b"br") || bytes[i..].starts_with(b"cr") {
            Some(i + 2)
        } else {
            None
        };
        if let Some(start) = raw_start {
            let mut quote = start;
            while quote < bytes.len() && bytes[quote] == b'#' {
                quote += 1;
            }
            if bytes.get(quote) == Some(&b'"') {
                let hashes = quote - start;
                i = quote + 1;
                while i < bytes.len() {
                    if bytes[i] == b'"'
                        && bytes.get(i + 1..i + 1 + hashes) == Some(&bytes[start..quote])
                    {
                        i += 1 + hashes;
                        break;
                    }
                    i += 1;
                }
                continue;
            }
        }
        if bytes[i] == b'"' {
            i += 1;
            while i < bytes.len() {
                match bytes[i] {
                    b'\\' => i = (i + 2).min(bytes.len()),
                    b'"' => {
                        i += 1;
                        break;
                    }
                    _ => i += 1,
                }
            }
            continue;
        }
        // A lifetime ('a / 'static) has no closing quote after one character.
        if bytes[i] == b'\'' {
            let start = i + 1;
            let mut end = start;
            if bytes.get(start) == Some(&b'\\') {
                end = (start + 2).min(bytes.len());
                if bytes.get(start + 1) == Some(&b'u') && bytes.get(end) == Some(&b'{') {
                    while end < bytes.len() && bytes[end] != b'}' {
                        end += 1;
                    }
                    end = (end + 1).min(bytes.len());
                } else if bytes.get(start + 1) == Some(&b'x') {
                    end = (end + 2).min(bytes.len());
                }
            } else if let Some(ch) = source[start..].chars().next() {
                end += ch.len_utf8();
            }
            if bytes.get(end) == Some(&b'\'') {
                i = end + 1;
                continue;
            }
        }
        let start = i;
        if bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' {
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
        } else {
            i += source[i..].chars().next().unwrap().len_utf8();
        }
        result.push(Token {
            text: &source[start..i],
            offset: start,
        });
    }
    result
}

fn state_changing_call(name: &str) -> bool {
    // Known mutations from the §1.933 audit plus common collection/channel/
    // iterator updates. Extend this list when reviewing new assertion calls;
    // this lexical guard does not infer Rust receiver types or purity.
    const CALLS: &[&str] = &[
        "mark_current_visible",
        "did_present_current_frame",
        "install_sidecar_restore_result",
        "rebind_occurrences",
        "take",
        "replace",
        "insert",
        "remove",
        "push",
        "push_back",
        "push_front",
        "pop",
        "pop_back",
        "pop_front",
        "send",
        "try_send",
        "recv",
        "try_recv",
        "next",
        "next_back",
        "drain",
        "clear",
        "append",
        "extend",
        "retain",
        "swap",
        "compare_exchange",
        "compare_exchange_weak",
        "store",
        "set",
        "resize",
        "hide",
        "hold_hidden",
        "commit_presented",
        "clear_current",
        "publish_hidden",
        "reset_unpresented_shared_output",
        "invalidate_preparation_and_keep_desired",
    ];
    CALLS.contains(&name)
        || ["mark_", "retire", "set_", "fetch_"]
            .iter()
            .any(|prefix| name.starts_with(prefix))
}

fn violations(source: &str) -> Vec<(usize, &str)> {
    let tokens = tokens(source);
    let mut result = Vec::new();
    for (i, token) in tokens.iter().enumerate() {
        if !["debug_assert", "debug_assert_eq", "debug_assert_ne"].contains(&token.text)
            || tokens.get(i + 1).map(|t| t.text) != Some("!")
            || !tokens
                .get(i + 2)
                .is_some_and(|t| ["(", "[", "{"].contains(&t.text))
        {
            continue;
        }
        let mut depth = 1;
        let mut j = i + 3;
        while j < tokens.len() && depth > 0 {
            let text = tokens[j].text;
            // A single ':' separates struct fields; only '::<' starts a
            // turbofish after the function name.
            if ["(", "[", "{"].contains(&text) {
                depth += 1;
            } else if [")", "]", "}"].contains(&text) {
                depth -= 1;
            } else if state_changing_call(text)
                && (tokens.get(j + 1).is_some_and(|t| t.text == "(")
                    || tokens.get(j + 1..j + 4).is_some_and(|suffix| {
                        suffix.iter().map(|token| token.text).eq([":", ":", "<"])
                    }))
            {
                let line = source[..tokens[j].offset]
                    .bytes()
                    .filter(|b| *b == b'\n')
                    .count()
                    + 1;
                result.push((line, text));
            }
            j += 1;
        }
    }
    result
}

fn audit_directory(dir: &Path, root: &Path, failures: &mut Vec<String>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .expect("read src directory")
        .map(|entry| entry.expect("read src entry"))
        .collect();
    entries.sort_by_key(|entry| entry.path());
    for entry in entries {
        let path = entry.path();
        let kind = entry.file_type().expect("read src entry type");
        if kind.is_dir() {
            audit_directory(&path, root, failures);
        } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "rs") {
            let source = std::fs::read_to_string(&path).expect("read Rust source as UTF-8");
            if !source.contains("debug_assert") {
                continue;
            }
            for (line, call) in violations(&source) {
                failures.push(format!(
                    "{}:{line}: {call}",
                    path.strip_prefix(root).unwrap().display()
                ));
            }
        }
    }
}

#[test]
fn debug_assert_arguments_do_not_own_state_changes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();
    audit_directory(&root.join("src"), root, &mut failures);
    assert!(
        failures.is_empty(),
        "Move updates before the debug assertion and assert only their results:\n{}",
        failures.join("\n")
    );
}

#[test]
fn debug_assert_scanner_covers_nested_multiline_and_all_macro_delimiters() {
    let source = r#"
        debug_assert!(output.mark_current_visible(fence));
        debug_assert_eq! { queue.take(), None }
        debug_assert_ne![wrap({ state.set_value(1); 2 }), 0];
        std::debug_assert!(std::mem::take(&mut value).is_empty());
        debug_assert!(items.insert::<u64>(1));
        debug_assert!(ok, "{}", output.retire_completed(None));
    "#;
    let names: Vec<_> = violations(source)
        .into_iter()
        .map(|(_, name)| name)
        .collect();
    assert_eq!(
        names,
        [
            "mark_current_visible",
            "take",
            "set_value",
            "take",
            "insert",
            "retire_completed"
        ]
    );
}

#[test]
fn debug_assert_scanner_ignores_literals_comments_and_following_statements() {
    let source = r###"
        // debug_assert!(state.take());
        /* outer /* debug_assert!(state.remove()); */ comment */
        let fixture = r##"debug_assert!(state.set_value(1));"##;
        let byte = b')'; let ch = '\''; let escaped = "\" )";
        fn observe<'a>(x: &'a str) { debug_assert!(x.len() > 0); }
        debug_assert!(ok, "quoted ) mark_current_visible(fence)");
        state.mark_current_visible(fence);
        debug_assert_eq!(value, b'(');
        debug_assert_ne!(value, '\u{0029}');
        debug_assert!(matches!(x, State { retired: true, .. }));
    "###;
    assert!(violations(source).is_empty());
}
