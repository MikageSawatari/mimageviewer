use std::collections::{BTreeMap, BTreeSet};

// A lexical check, not a Rust name resolver. Skip comments and strings so
// examples, fixed format text and commented-out calls do not count.
pub(super) fn tokens(source: &str) -> Vec<&str> {
    let bytes = source.as_bytes();
    let mut result = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let tail = &bytes[i..];
        if tail.starts_with(b"//") {
            i += tail.iter().position(|&b| b == b'\n').unwrap_or(tail.len());
        } else if tail.starts_with(b"/*") {
            let mut depth = 1;
            i += 2;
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
        } else if (tail[0] == b'r'
            && tail.iter().skip(1).skip_while(|&&b| b == b'#').next() == Some(&b'"'))
            || ((tail.starts_with(b"br") || tail.starts_with(b"cr"))
                && tail.iter().skip(2).skip_while(|&&b| b == b'#').next() == Some(&b'"'))
        {
            let prefix = if tail[0] == b'r' { 1 } else { 2 };
            let hashes = tail.iter().skip(prefix).take_while(|&&b| b == b'#').count();
            let end = format!("\"{}", "#".repeat(hashes));
            i += prefix + hashes + 1;
            i = source[i..]
                .find(&end)
                .map_or(bytes.len(), |n| i + n + end.len());
        } else if tail[0] == b'"' {
            i += 1;
            while i < bytes.len() {
                let value = bytes[i];
                i += 1;
                if value == b'\\' {
                    i = (i + 1).min(bytes.len());
                } else if value == b'"' {
                    break;
                }
            }
        } else if tail[0] == b'\'' && tail.get(1) == Some(&b'\\') {
            i = if tail.get(2) == Some(&b'\'') {
                (i + 4).min(bytes.len())
            } else {
                i += 2;
                source[i..].find('\'').map_or(bytes.len(), |n| i + n + 1)
            };
        } else if tail[0] == b'\'' {
            let chars = &source[i + 1..];
            if let Some(c) = chars.chars().next() {
                if chars[c.len_utf8()..].starts_with('\'') {
                    i += 2 + c.len_utf8();
                    continue;
                }
            }
            i += 1;
        } else if tail[0].is_ascii_alphanumeric() || tail[0] == b'_' {
            let n = tail
                .iter()
                .take_while(|b| b.is_ascii_alphanumeric() || **b == b'_')
                .count();
            result.push(&source[i..i + n]);
            i += n;
        } else if tail.starts_with(b"::") {
            result.push("::");
            i += 2;
        } else {
            let c = source[i..].chars().next().unwrap();
            if c.is_ascii_punctuation() {
                result.push(&source[i..i + 1]);
            }
            i += c.len_utf8();
        }
    }
    result
}

fn module_path(path: &str) -> Vec<&str> {
    let Some(path) = path.strip_prefix("src/") else {
        return Vec::new();
    };
    let mut parts: Vec<_> = path.trim_end_matches(".rs").split('/').collect();
    if matches!(parts.last(), Some(&"mod" | &"lib" | &"main")) {
        parts.pop();
    }
    parts
}

fn resolve<'a>(path: &[&'a str], module: &[&'a str]) -> Vec<&'a str> {
    let mut result = Vec::new();
    let mut i = 0;
    if path.first() == Some(&"crate") || path.first() == Some(&"mimageviewer") {
        i += 1;
    } else if matches!(path.first(), Some(&"super" | &"self")) {
        result.extend_from_slice(module);
        if path.first() == Some(&"self") {
            i += 1;
        }
        while path.get(i) == Some(&"super") {
            if result.pop().is_none() {
                return Vec::new();
            }
            i += 1;
        }
    }
    result.extend_from_slice(&path[i..]);
    result
}

fn use_tree<'a>(
    ts: &[&'a str],
    i: &mut usize,
    prefix: Vec<&'a str>,
    imports: &mut Vec<(Vec<&'a str>, &'a str)>,
) {
    let mut path = prefix;
    while let Some(&token) = ts.get(*i) {
        match token {
            "{" => {
                *i += 1;
                while *i < ts.len() && ts[*i] != "}" {
                    use_tree(ts, i, path.clone(), imports);
                    if ts.get(*i) == Some(&",") {
                        *i += 1;
                    } else {
                        break;
                    }
                }
                if ts.get(*i) == Some(&"}") {
                    *i += 1;
                }
                return;
            }
            "as" => {
                *i += 1;
                if let Some(&alias) = ts.get(*i) {
                    if path.last() == Some(&"self") {
                        path.pop();
                    }
                    imports.push((path, alias));
                    *i += 1;
                }
                return;
            }
            "," | "}" | ";" => break,
            "::" => {}
            _ => path.push(token),
        }
        *i += 1;
    }
    if path.last() == Some(&"self") && path.len() > 1 {
        path.pop();
    }
    if let Some(&name) = path.last() {
        imports.push((path, name));
    }
}

pub(super) fn legacy_calls(path: &str, ts: &[&str]) -> Vec<(usize, &'static str)> {
    let module = module_path(path);
    let mut imports = Vec::new();
    for (i, &token) in ts.iter().enumerate() {
        if token == "use" && ts.get(i + 1) != Some(&"<") {
            use_tree(ts, &mut (i + 1), Vec::new(), &mut imports);
        }
    }
    let mut aliases = BTreeMap::new();
    let mut globals = BTreeSet::new();
    for (import, alias) in imports {
        let resolved = resolve(&import, &module);
        if matches!(resolved.as_slice(), ["logger" | "perf", "*"]) {
            globals.insert(resolved[0]);
        } else if matches!(
            resolved.as_slice(),
            ["logger" | "perf"] | ["logger", "log"] | ["perf", "event"]
        ) {
            aliases.insert(alias, resolved);
        }
    }
    let mut calls = Vec::new();
    for i in 0..ts.len().saturating_sub(1) {
        if ts[i + 1] != "(" || i > 0 && matches!(ts[i - 1], "fn" | ".") {
            continue;
        }
        let mut start = i;
        while start >= 2 && ts[start - 1] == "::" {
            start -= 2;
        }
        let parts: Vec<_> = ts[start..=i].iter().step_by(2).copied().collect();
        let mut resolved = resolve(&parts, &module);
        if let Some(alias) = aliases.get(parts[0]) {
            resolved = alias
                .iter()
                .copied()
                .chain(parts[1..].iter().copied())
                .collect();
        } else if parts.len() == 1 {
            let owner = match parts[0] {
                "log" => "logger",
                "event" => "perf",
                _ => continue,
            };
            if module.as_slice() == [owner] || globals.contains(owner) {
                resolved = vec![owner, parts[0]];
            }
        }
        match resolved.as_slice() {
            ["logger", "log"] => calls.push((i, "logger")),
            ["perf", "event"] => calls.push((i, "perf")),
            _ => {}
        }
    }
    calls
}

pub(super) fn legacy_counts(path: &str, ts: &[&str]) -> (usize, usize) {
    let calls = legacy_calls(path, ts);
    (
        calls.iter().filter(|(_, owner)| *owner == "logger").count(),
        calls.iter().filter(|(_, owner)| *owner == "perf").count(),
    )
}

pub(super) fn arguments<'a>(ts: &'a [&'a str], name: usize) -> Option<&'a [&'a str]> {
    let opening = *ts.get(name + 2)?;
    if ts.get(name + 1) != Some(&"!") || !matches!(opening, "(" | "{" | "[") {
        return None;
    }
    let start = name + 3;
    let mut depth = 1;
    for i in start..ts.len() {
        match ts[i] {
            "(" | "{" | "[" => depth += 1,
            ")" | "}" | "]" => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return Some(&ts[start..i]);
        }
    }
    None
}

#[test]
fn legacy_aliases_are_counted_in_their_module() {
    let ts = tokens(
        "use crate::{logger::log as write, perf::{event as mark}}; write(1); mark(2); super::event(3); super::super::event(4);",
    );
    assert_eq!(legacy_counts("src/perf/stall.rs", &ts), (1, 2));
    assert_eq!(
        legacy_counts("src/video/audio_device/exclusive/native.rs", &ts),
        (1, 1)
    );
}
