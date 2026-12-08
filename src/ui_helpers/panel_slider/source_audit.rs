//! Main-crate source policy. Test ownership follows cfg attributes and module
//! declarations, never filenames. This lexer avoids matching comments/literals.
use std::collections::{BTreeMap, HashSet};
use std::path::{Component, Path, PathBuf};

#[derive(Debug)]
struct Token {
    text: String,
    line: usize,
    literal: bool,
}

fn tokens(source: &str) -> Vec<Token> {
    let bytes = source.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let mut line = 1;
    while i < bytes.len() {
        let start = i;
        let token_line = line;
        if bytes[i].is_ascii_whitespace() {
            line += usize::from(bytes[i] == b'\n');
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
                    line += usize::from(bytes[i] == b'\n');
                    i += 1;
                }
            }
            continue;
        }
        // Raw strings, including byte/C prefixes and arbitrary hash counts.
        let raw = if bytes[i] == b'r' {
            Some(i + 1)
        } else if matches!(bytes[i], b'b' | b'c') && bytes.get(i + 1) == Some(&b'r') {
            Some(i + 2)
        } else {
            None
        };
        if let Some(mut quote) = raw {
            while bytes.get(quote) == Some(&b'#') {
                quote += 1;
            }
            if bytes.get(quote) == Some(&b'"') {
                let hashes = quote - raw.unwrap();
                i = quote + 1;
                let content = i;
                while i < bytes.len()
                    && !(bytes[i] == b'"'
                        && bytes
                            .get(i + 1..i + 1 + hashes)
                            .is_some_and(|tail| tail.iter().all(|b| *b == b'#')))
                {
                    line += usize::from(bytes[i] == b'\n');
                    i += 1;
                }
                let text = source[content..i].to_owned();
                i = (i + 1 + hashes).min(bytes.len());
                out.push(Token {
                    text,
                    line: token_line,
                    literal: true,
                });
                continue;
            }
        }
        let quote = if bytes[i] == b'"' {
            Some(i)
        } else if matches!(bytes[i], b'b' | b'c') && bytes.get(i + 1) == Some(&b'"') {
            Some(i + 1)
        } else {
            None
        };
        if let Some(quote) = quote {
            i = quote + 1;
            let content = i;
            while i < bytes.len() && bytes[i] != b'"' {
                if bytes[i] == b'\\' {
                    i += 1;
                }
                if i < bytes.len() {
                    line += usize::from(bytes[i] == b'\n');
                    i += 1;
                }
            }
            let text = source[content..i].to_owned();
            i = (i + 1).min(bytes.len());
            out.push(Token {
                text,
                line: token_line,
                literal: true,
            });
            continue;
        }
        // A character literal has exactly one character or escape before its
        // closing quote. Lifetimes such as &'a and 'static remain code tokens.
        if bytes[i] == b'\'' || (bytes[i] == b'b' && bytes.get(i + 1) == Some(&b'\'')) {
            let quote = i + usize::from(bytes[i] == b'b');
            let mut end = quote + 1;
            if bytes.get(end) == Some(&b'\\') {
                end += 2;
                if bytes.get(end - 1) == Some(&b'x') {
                    end += 2;
                } else if bytes.get(end - 1) == Some(&b'u') && bytes.get(end) == Some(&b'{') {
                    while end < bytes.len() && bytes[end] != b'}' {
                        end += 1;
                    }
                    end += 1;
                }
            } else if let Some(ch) = source.get(end..).and_then(|tail| tail.chars().next()) {
                end += ch.len_utf8();
            }
            if bytes.get(end) == Some(&b'\'') {
                i = end + 1;
                out.push(Token {
                    text: String::new(),
                    line: token_line,
                    literal: true,
                });
                continue;
            }
        }
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' || bytes[i] >= 128 {
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] >= 128)
            {
                i += 1;
            }
        } else if bytes[i..].starts_with(b"::") {
            i += 2;
        } else {
            i += 1;
        }
        out.push(Token {
            text: source[start..i].to_owned(),
            line: token_line,
            literal: false,
        });
    }
    out
}

fn at(tokens: &[Token], i: usize, text: &str) -> bool {
    tokens
        .get(i)
        .is_some_and(|token| !token.literal && token.text == text)
}

fn close(tokens: &[Token], open: usize) -> usize {
    let right = match tokens[open].text.as_str() {
        "(" => ")",
        "[" => "]",
        "{" => "}",
        _ => return open,
    };
    let mut i = open + 1;
    while i < tokens.len() {
        if at(tokens, i, right) {
            return i;
        }
        if !tokens[i].literal && matches!(tokens[i].text.as_str(), "(" | "[" | "{") {
            i = close(tokens, i);
        }
        i += 1;
    }
    tokens.len().saturating_sub(1)
}

/// Whether a cfg expression can be true/false in a non-test build. Unknown
/// features/targets remain possible in both directions; any(test, feature) stays.
fn cfg_values(tokens: &[Token], start: usize, end: usize) -> (bool, bool) {
    if start >= end {
        return (true, true);
    }
    if at(tokens, start, "test") && start + 1 == end {
        return (false, true);
    }
    if start + 1 < end && at(tokens, start + 1, "(") {
        let name = tokens[start].text.as_str();
        if matches!(name, "all" | "any" | "not") {
            let mut parts = Vec::new();
            let mut p = start + 2;
            let mut i = p;
            while i < end - 1 {
                if at(tokens, i, ",") {
                    parts.push(cfg_values(tokens, p, i));
                    p = i + 1;
                } else if at(tokens, i, "(") {
                    i = close(tokens, i);
                }
                i += 1;
            }
            if p < end - 1 {
                parts.push(cfg_values(tokens, p, end - 1));
            }
            return match name {
                "all" => (parts.iter().all(|p| p.0), parts.iter().any(|p| p.1)),
                "any" => (parts.iter().any(|p| p.0), parts.iter().all(|p| p.1)),
                "not" if parts.len() == 1 => (parts[0].1, parts[0].0),
                _ => (true, true),
            };
        }
    }
    (true, true)
}

fn normalized(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            _ => out.push(component.as_os_str()),
        }
    }
    out
}

struct ModuleEdge {
    target: PathBuf,
    test_only: bool,
}
struct Parsed {
    tokens: Vec<Token>,
    production: Vec<bool>,
    edges: Vec<ModuleEdge>,
}

struct Walker<'a> {
    tokens: &'a [Token],
    production: Vec<bool>,
    edges: Vec<ModuleEdge>,
    files: &'a BTreeMap<PathBuf, String>,
}

impl Walker<'_> {
    fn module(
        &mut self,
        index: usize,
        end: usize,
        module_dir: &Path,
        path_dir: &Path,
        test_only: bool,
        explicit_path: Option<&str>,
    ) -> Option<usize> {
        let tokens = self.tokens;
        let mut m = index;
        if at(tokens, m, "pub") {
            m += 1;
            if at(tokens, m, "(") {
                m = close(tokens, m) + 1;
            }
        }
        if !at(tokens, m, "mod") || m + 2 >= end {
            return None;
        }
        let name = &tokens[m + 1].text;
        if at(tokens, m + 2, "{") {
            let stop = close(tokens, m + 2);
            let dir = explicit_path.map_or_else(|| module_dir.join(name), |p| path_dir.join(p));
            self.walk(m + 3, stop, &dir, &dir, test_only);
            Some(stop + 1)
        } else if at(tokens, m + 2, ";") {
            let candidates = explicit_path.map_or_else(
                || {
                    vec![
                        module_dir.join(format!("{name}.rs")),
                        module_dir.join(name).join("mod.rs"),
                    ]
                },
                |path| vec![path_dir.join(path)],
            );
            for candidate in candidates {
                let target = normalized(&candidate);
                if self.files.contains_key(&target) {
                    self.edges.push(ModuleEdge { target, test_only });
                    break;
                }
            }
            Some(m + 3)
        } else {
            None
        }
    }

    fn walk(
        &mut self,
        start: usize,
        end: usize,
        module_dir: &Path,
        path_dir: &Path,
        test_only: bool,
    ) {
        let tokens = self.tokens;
        let mut i = start;
        while i < end {
            if at(tokens, i, "#") && (at(tokens, i + 1, "[") || at(tokens, i + 1, "!")) {
                let mut p = i;
                let mut excluded = test_only;
                let mut explicit_path = None;
                let mut inner = false;
                while at(tokens, p, "#") {
                    let mut bracket = p + 1;
                    if at(tokens, bracket, "!") {
                        inner = true;
                        bracket += 1;
                    }
                    if !at(tokens, bracket, "[") {
                        break;
                    }
                    let stop = close(tokens, bracket);
                    if at(tokens, bracket + 1, "cfg") && at(tokens, bracket + 2, "(") {
                        excluded |= !cfg_values(tokens, bracket + 3, stop - 1).0;
                    }
                    if at(tokens, bracket + 1, "path") && at(tokens, bracket + 2, "=") {
                        explicit_path = tokens
                            .get(bracket + 3)
                            .filter(|t| t.literal)
                            .map(|t| t.text.as_str());
                    }
                    p = stop + 1;
                }
                if inner {
                    self.walk(p, end, module_dir, path_dir, excluded);
                    return;
                }
                if let Some(next) =
                    self.module(p, end, module_dir, path_dir, excluded, explicit_path)
                {
                    // The module header contains no raw type; its body was visited.
                    i = next;
                    continue;
                }
                // Find exactly this attributed item (including a field or local
                // statement), rather than dropping the rest of the source file.
                let mut head = p;
                if at(tokens, head, "pub") {
                    head += 1;
                    if at(tokens, head, "(") {
                        head = close(tokens, head) + 1;
                    }
                }
                while at(tokens, head, "async") || at(tokens, head, "unsafe") {
                    head += 1;
                }
                let item = tokens.get(head).is_some_and(|t| {
                    matches!(
                        t.text.as_str(),
                        "fn" | "struct"
                            | "enum"
                            | "impl"
                            | "trait"
                            | "const"
                            | "static"
                            | "type"
                            | "use"
                            | "extern"
                            | "union"
                            | "macro_rules"
                    )
                });
                let mut stop = p;
                let mut angles = 0_usize;
                while stop < end {
                    if at(tokens, stop, "<") {
                        angles += 1;
                    } else if at(tokens, stop, ">") {
                        angles = angles.saturating_sub(1);
                    }
                    if at(tokens, stop, ";") || (!item && angles == 0 && at(tokens, stop, ",")) {
                        stop += 1;
                        break;
                    }
                    if at(tokens, stop, "{") {
                        stop = close(tokens, stop) + 1;
                        break;
                    }
                    if at(tokens, stop, "(") || at(tokens, stop, "[") {
                        stop = close(tokens, stop);
                    }
                    stop += 1;
                }
                self.walk(p, stop, module_dir, path_dir, excluded);
                i = stop;
                continue;
            }
            if let Some(next) = self.module(i, end, module_dir, path_dir, test_only, None) {
                i = next;
                continue;
            }
            if at(tokens, i, "{") {
                let stop = close(tokens, i);
                self.walk(i + 1, stop, module_dir, path_dir, test_only);
                i = stop + 1;
                continue;
            }
            self.production[i] = !test_only && !tokens[i].literal;
            i += 1;
        }
    }
}

fn parse(path: &Path, source: &str, files: &BTreeMap<PathBuf, String>) -> Parsed {
    let tokens = tokens(source);
    let parent = path.parent().unwrap();
    let stem = path.file_stem().unwrap().to_str().unwrap();
    let dir = if matches!(stem, "lib" | "main" | "mod") {
        parent.to_path_buf()
    } else {
        parent.join(stem)
    };
    let mut walker = Walker {
        production: vec![false; tokens.len()],
        tokens: &tokens,
        edges: Vec::new(),
        files,
    };
    walker.walk(0, tokens.len(), &dir, parent, false);
    let production = walker.production;
    let edges = walker.edges;
    Parsed {
        tokens,
        production,
        edges,
    }
}

#[derive(Default, Debug)]
struct Audit {
    exceptions: [usize; 2],
    violations: Vec<String>,
}

fn is_role_variant(tokens: &[Token], index: usize) -> bool {
    if index >= 2 && at(tokens, index - 1, "::") && at(tokens, index - 2, "Role") {
        return true;
    }
    // Also permit accesskit's grouped enum-variant import, whichever position
    // Slider occupies in Role::{SpinButton, Slider, ...}.
    let mut groups = Vec::new();
    for (i, token) in tokens[..index].iter().enumerate() {
        if token.literal {
            continue;
        }
        match token.text.as_str() {
            "(" | "[" | "{" => groups.push(i),
            ")" | "]" | "}" => {
                groups.pop();
            }
            _ => {}
        }
    }
    groups.last().is_some_and(|&open| {
        open >= 2
            && at(tokens, open, "{")
            && at(tokens, open - 1, "::")
            && at(tokens, open - 2, "Role")
    })
}

fn audit(files: &BTreeMap<PathBuf, String>) -> Audit {
    let parsed: BTreeMap<_, _> = files
        .iter()
        .map(|(path, source)| (path.clone(), parse(path, source, files)))
        .collect();
    let incoming: HashSet<_> = parsed
        .values()
        .flat_map(|p| p.edges.iter().map(|e| e.target.clone()))
        .collect();
    let mut production = HashSet::new();
    let mut tests = HashSet::new();
    let mut pending: Vec<_> = parsed
        .keys()
        .filter(|p| !incoming.contains(*p))
        .map(|p| (p.clone(), false))
        .collect();
    while let Some((path, test_only)) = pending.pop() {
        let reached = if test_only {
            &mut tests
        } else {
            &mut production
        };
        if !reached.insert(path.clone()) {
            continue;
        }
        for edge in &parsed[&path].edges {
            pending.push((edge.target.clone(), test_only || edge.test_only));
        }
    }
    let mut result = Audit::default();
    for (path, parsed) in &parsed {
        // Orphan/cyclic sources stay covered. Being reachable from tests never
        // exempts a file that also has a production module edge.
        if tests.contains(path) && !production.contains(path) {
            continue;
        }
        for (i, token) in parsed.tokens.iter().enumerate() {
            if !parsed.production[i] || token.text != "Slider" {
                continue;
            }
            let ts = &parsed.tokens;
            if is_role_variant(ts, i) {
                continue;
            }
            let constructor = ["new", "from_get_set"].iter().position(|name| {
                i >= 2
                    && at(ts, i - 2, "egui")
                    && at(ts, i - 1, "::")
                    && at(ts, i + 1, "::")
                    && at(ts, i + 2, name)
                    && at(ts, i + 3, "(")
            });
            if path == Path::new("src/ui_helpers/panel_slider.rs")
                && let Some(index) = constructor
            {
                result.exceptions[index] += 1;
            } else {
                result.violations.push(format!(
                    "{}:{}: raw Slider type/import/construction; use PanelSlider",
                    path.display(),
                    token.line
                ));
            }
        }
    }
    result
}

pub(crate) fn assert_main_crate_panel_sliders_use_component() {
    fn collect(root: &Path, dir: &Path, files: &mut BTreeMap<PathBuf, String>) {
        for entry in std::fs::read_dir(dir).expect("read source directory") {
            let entry = entry.expect("read source entry");
            let kind = entry.file_type().expect("source entry type");
            if kind.is_dir() {
                collect(root, &entry.path(), files);
            } else if kind.is_file() && entry.path().extension().is_some_and(|e| e == "rs") {
                let path = entry.path();
                files.insert(
                    path.strip_prefix(root).unwrap().to_path_buf(),
                    std::fs::read_to_string(&path).expect("UTF-8 Rust source"),
                );
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = BTreeMap::new();
    collect(root, &root.join("src"), &mut files);
    let result = audit(&files);
    for (index, reason) in [
        "PanelSlider delegates its stored numeric reference to egui::Slider::new",
        "PanelSlider delegates its custom getter/setter to egui::Slider::from_get_set",
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(
            result.exceptions[index], 1,
            "counted raw Slider exemption changed: {reason}"
        );
    }
    assert!(
        result.violations.is_empty(),
        "Main-crate numeric sliders must use PanelSlider:\n{}",
        result.violations.join("\n")
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inspect(source: &str) -> Audit {
        audit(&BTreeMap::from([(
            PathBuf::from("src/lib.rs"),
            source.to_owned(),
        )]))
    }

    #[test]
    fn panel_slider_source_audit_rejects_aliases_multiline_constructors_and_types() {
        for source in [
            "pub(crate) use eframe::egui::Slider as Raw;",
            "pub use eframe::egui::{\nSlider as Raw, Ui\n};",
            "use egui::*; fn f() { Slider::new(v, r); }",
            "fn f() { egui :: Slider ::\nnew(v, r); }",
            "fn f() { egui::Slider::\nfrom_get_set(r, get_set); }",
            "type Raw<'a> = eframe::egui::Slider<'a>;",
            "fn f(value: &mut egui::Slider<'_>) {}",
            "#[cfg(any(test, feature = \"production\"))] fn f() { egui::Slider::new(v,r); }",
            "#[cfg(not(test))] fn f() { egui::Slider::new(v,r); }",
            "#[cfg(all(any(test, unix), feature = \"production\"))] fn f() { egui::Slider::new(v,r); }",
        ] {
            assert!(
                !inspect(source).violations.is_empty(),
                "accepted bypass: {source}"
            );
        }
    }

    #[test]
    fn panel_slider_source_audit_ignores_comments_literals_and_only_test_cfg_items() {
        let source = r####"
            // egui::Slider::new(v, r)
            /* nested /* Slider */ egui::Slider::from_get_set(r, f) */
            const TEXT: &str = "egui::Slider::new(v, r); \\\" more";
            const RAW: &str = r###" #[cfg(test)] } egui::Slider::new(v,r) "###;
            const BYTE: &[u8] = br##"Slider::from_get_set(r,f)"##;
            const CHARACTER: char = '}';
            fn lifetimes<'a, 'b>(a: &'a str, b: &'b str) {}
            #[cfg(test)] fn test() { egui::Slider::new(v,r); }
            #[cfg(test)] fn generic_test<A, B>(a: A, b: B) { egui::Slider::new(v,r); }
            #[cfg(test)] struct GenericTest<A, B> { raw: egui::Slider<'static>, a: A, b: B }
            #[cfg(all(test, windows))] pub(crate) mod cases { use egui::Slider as Raw; }
            #[cfg(all(any(unix, test), test))] const TEST: usize = { Slider::new(v,r); 0 };
            fn production() { PanelSlider::new(v,r); let role = egui::accesskit::Role::Slider; }
            use egui::accesskit::Role::{SpinButton, Slider};
        "####;
        assert!(inspect(source).violations.is_empty());
        assert_eq!(
            inspect("#[cfg(test)] fn test() {} fn production() { egui::Slider::new(v,r); }")
                .violations
                .len(),
            1
        );
        assert_eq!(
            inspect("#[cfg(test)] use egui::Slider; fn production() { egui::Slider::new(v,r); }")
                .violations
                .len(),
            1
        );
        assert_eq!(
            inspect("mod tests { fn production() { egui::Slider::new(v,r); } }")
                .violations
                .len(),
            1
        );
        assert_eq!(inspect("struct Example { #[cfg(test)] field: egui::Slider<'static>, production: egui::Slider<'static> }").violations.len(), 1);
        assert_eq!(inspect("struct Example { #[cfg(test)] field: Pair<usize, egui::Slider<'static>>, production: egui::Slider<'static> }").violations.len(), 1);
        assert!(
            inspect("#![cfg(test)] use egui::Slider; fn fixture() { Slider::new(v,r); }")
                .violations
                .is_empty()
        );
    }

    #[test]
    fn panel_slider_source_audit_follows_external_test_modules_and_path_attributes() {
        let files = BTreeMap::from([
            (PathBuf::from("src/lib.rs"), "#[cfg(all(test, windows))] #[path=\"odd.rs\"] mod unit; mod production; #[cfg(test)] mod inline { #[path=\"../shared.rs\"] mod child; }".into()),
            (PathBuf::from("src/odd.rs"), "mod nested; egui::Slider::new(v,r);".into()),
            (PathBuf::from("src/odd/nested.rs"), "egui::Slider::from_get_set(r,f);".into()),
            (PathBuf::from("src/shared.rs"), "egui::Slider::new(v,r);".into()),
            // A production source named tests must still be audited.
            (PathBuf::from("src/production.rs"), "#[path=\"tests.rs\"] mod live;".into()),
            (PathBuf::from("src/tests.rs"), "egui::Slider::new(v,r);".into()),
        ]);
        let result = audit(&files);
        assert_eq!(result.violations.len(), 1, "{result:?}");
        assert!(result.violations[0].contains("tests.rs"));
    }

    #[test]
    fn panel_slider_source_audit_shared_production_reference_prevents_test_exemption() {
        let files = BTreeMap::from([
            (PathBuf::from("src/lib.rs"), "#[cfg(test)] #[path=\"shared.rs\"] mod tests; #[path=\"shared.rs\"] mod production;".into()),
            (PathBuf::from("src/shared.rs"), "egui::Slider::new(v,r);".into()),
        ]);
        assert_eq!(audit(&files).violations.len(), 1);
        let mut files = files;
        files.insert(
            PathBuf::from("src/lib.rs"),
            "#[cfg(any(test, feature=\"production\"))] #[path=\"shared.rs\"] mod tests;".into(),
        );
        assert_eq!(audit(&files).violations.len(), 1);
    }

    #[test]
    fn panel_slider_source_audit_counts_only_component_constructor_exceptions() {
        let files = BTreeMap::from([(
            PathBuf::from("src/ui_helpers/panel_slider.rs"),
            "fn f() { egui::Slider::new(v,r); egui::Slider::from_get_set(r,f); }".into(),
        )]);
        let result = audit(&files);
        assert_eq!(result.exceptions, [1, 1]);
        assert!(result.violations.is_empty());
        let files = BTreeMap::from([(
            PathBuf::from("src/ui_helpers/panel_slider.rs"),
            "use egui::Slider;".into(),
        )]);
        assert_eq!(audit(&files).violations.len(), 1);
    }
}
