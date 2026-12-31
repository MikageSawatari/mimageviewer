//! Every input blocker has source-audited cases or a concrete exclusion.
use std::collections::BTreeSet;

enum Coverage {
    Cases(Vec<&'static str>),
    NotWindow(&'static str),
    Unavailable(&'static str),
}
use Coverage::{Cases, NotWindow, Unavailable};

#[test]
fn dialog_stability_combine_partition_action_coverage() {
    super::cases_stage2_extra::assert_combine_partitions_preserve_every_action();
}

fn case_test_names(source: &str) -> Vec<String> {
    // Keep byte offsets while removing comments and literals, so examples and
    // stringify! arguments cannot masquerade as emitted tests.
    let code = super::super::typing::source_code_only_for_inventory(source);
    let functions = regex::Regex::new(
        r"#\[\s*test\s*\]\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?fn\s+(dialog_stability_\w+)\s*\(",
    ).unwrap();
    let mut names: Vec<_> = functions
        .captures_iter(&code)
        .map(|c| c[1].to_owned())
        .collect();
    fn end(code: &str, open: usize) -> usize {
        let mut stack = Vec::new();
        for (at, byte) in code.bytes().enumerate().skip(open) {
            match byte {
                b'{' => stack.push(b'}'),
                b'(' => stack.push(b')'),
                b'[' => stack.push(b']'),
                b'}' | b')' | b']' => {
                    assert_eq!(stack.pop(), Some(byte), "unbalanced test wrapper");
                    if stack.is_empty() {
                        return at;
                    }
                }
                _ => {}
            }
        }
        panic!("unterminated test wrapper");
    }
    let definitions = regex::Regex::new(r"\bmacro_rules!\s+(\w+)\s*([\{\(\[])").unwrap();
    fn fields(code: &str, separator: char) -> Vec<&str> {
        let mut depth = 0;
        let mut start = 0;
        let mut result = Vec::new();
        for (at, ch) in code.char_indices() {
            match ch {
                '{' | '(' | '[' => depth += 1,
                '}' | ')' | ']' => depth -= 1,
                _ => {}
            }
            if depth == 0 && ch == separator {
                result.push(code[start..at].trim());
                start = at + 1;
            }
        }
        if !code[start..].trim().is_empty() {
            result.push(code[start..].trim());
        }
        result
    }
    let emitted_test =
        regex::Regex::new(r"#\[\s*test\s*\]\s*(?:#\[[^\]]*\]\s*)*fn\s*\$(\w+)").unwrap();
    let binding = regex::Regex::new(r"\$(\w+)\s*:\s*(?:ident|literal|expr)\b").unwrap();
    let argument = regex::Regex::new(r"^(dialog_stability_\w+)(?:\s*=>\s*)?$").unwrap();
    for definition in definitions.captures_iter(&code) {
        let open = definition.get(2).unwrap().start();
        let body = &code[open..=end(&code, open)];
        let Some(emitted) = emitted_test.captures(body) else {
            continue;
        };
        let bindings: Vec<_> = binding
            .captures_iter(body)
            .map(|c| c[1].to_owned())
            .collect();
        let index = bindings
            .iter()
            .position(|name| name == &emitted[1])
            .expect("test wrapper binding");
        // Read the metavariable actually emitted as #[test], including the
        // positional slots!/contexts!/group_cases! tuples (test is field 2).
        let invocation =
            regex::Regex::new(&format!(r"\b{}!\s*([\{{\(\[])", &definition[1])).unwrap();
        for call in invocation.captures_iter(&code) {
            let open = call.get(1).unwrap().start();
            let tuple = bindings.len() > 2;
            for row in fields(
                &code[open + 1..end(&code, open)],
                if tuple { ';' } else { ',' },
            ) {
                let columns = fields(row, ',');
                let item = if tuple {
                    *columns.get(index).expect("test wrapper tuple field")
                } else {
                    row
                };
                let capture = argument.captures(item).unwrap_or_else(|| {
                    panic!(
                        "unsupported test wrapper {} argument: {item}",
                        &definition[1]
                    )
                });
                names.push(capture[1].to_owned());
            }
        }
    }
    names
}

fn split_source_fields(source: &str, separator: u8) -> Vec<&str> {
    let code = super::super::typing::source_code_only_for_inventory(source);
    let mut depth = 0_i32;
    let mut first = 0;
    let mut fields = Vec::new();
    for (at, byte) in code.bytes().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            _ => {}
        }
        if depth == 0 && byte == separator {
            fields.push(source[first..at].trim());
            first = at + 1;
        }
    }
    if !source[first..].trim().is_empty() {
        fields.push(source[first..].trim());
    }
    fields
}
fn delimiter_end(code: &str, open: usize) -> usize {
    let mut stack = Vec::new();
    for (at, byte) in code.bytes().enumerate().skip(open) {
        match byte {
            b'(' => stack.push(b')'),
            b'[' => stack.push(b']'),
            b'{' => stack.push(b'}'),
            b')' | b']' | b'}' => {
                assert_eq!(stack.pop(), Some(byte));
                if stack.is_empty() {
                    return at;
                }
            }
            _ => {}
        }
    }
    panic!("unterminated declaration delimiter");
}
fn run_argument(source: &str) -> Option<&str> {
    let code = super::super::typing::source_code_only_for_inventory(source);
    // Both module-local run(...) and ancestor-qualified wrappers use this API.
    let calls = regex::Regex::new(r"(?:^|[^\w:.])(?:super\s*::\s*)*run\s*(\()").unwrap();
    let calls: Vec<_> = calls
        .captures_iter(&code)
        .filter(|call| {
            let prefix = code[..call.get(0).unwrap().start()].trim_end();
            !prefix.ends_with('.') && !prefix.ends_with(':')
        })
        .collect();
    if calls.len() != 1 {
        return None;
    }
    let open = calls[0].get(1).unwrap().start();
    Some(source[open + 1..delimiter_end(&code, open)].trim())
}

// Only the suite entry needs a platform gate; test executables imply cfg(test).
const ALLOWED_ATTRIBUTES: &[(&str, &str, &str)] = &[(
    "mod.rs",
    "#![cfg(windows)]",
    "Windows-only suite, matching app/tests.rs",
)];

const REVIEW_IMAGES_ATTRIBUTE: (&str, &str, &str) = (
    "gpu_tests.rs",
    r#"#[ignore = "review PNGs; requires MIV_REVIEW_IMAGES_DIR and an offscreen GPU renderer"]"#,
    "Explicit opt-in before/after review images; not an ordinary dialog case",
);

fn attribute_errors(file: &str, source: &str) -> Vec<String> {
    let code = super::super::typing::source_code_only_for_inventory(source);
    let attributes = regex::Regex::new(r"#!?\s*(\[)").unwrap();
    let mut errors = Vec::new();
    let mut review_images_attribute_seen = false;
    for attribute in attributes.captures_iter(&code) {
        let start = attribute.get(0).unwrap().start();
        let open = attribute.get(1).unwrap().start();
        let close = delimiter_end(&code, open);
        let body: String = code[open + 1..close]
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        let forbidden = body.starts_with("ignore")
            || ((body.starts_with("cfg(") || body.starts_with("cfg_attr(")) && body != "cfg(test)");
        let full: String = code[start..=close]
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        let allowed = code[..start].trim().is_empty()
            && ALLOWED_ATTRIBUTES
                .iter()
                .any(|&(path, expected, _)| path == file && expected == full);
        let review_images_allowed = file == REVIEW_IMAGES_ATTRIBUTE.0
            && &source[start..=close] == REVIEW_IMAGES_ATTRIBUTE.1
            && !review_images_attribute_seen;
        if review_images_allowed {
            review_images_attribute_seen = true;
        }
        if forbidden && !allowed && !review_images_allowed {
            errors.push(format!(
                "{file}: forbidden attribute at byte {start}: {full}"
            ));
        }
    }
    errors
}

fn wrapper_run_errors(source: &str, cases: &[&str]) -> Vec<String> {
    let code = super::super::typing::source_code_only_for_inventory(source);
    let mut errors = Vec::new();
    let mut inspected = BTreeSet::new();
    let mut check = |test: &str, argument: Option<&str>| {
        let Some(case) = test
            .strip_prefix("dialog_stability_")
            .filter(|case| cases.contains(case))
        else {
            return;
        };
        inspected.insert(test.to_owned());
        if argument.and_then(literal) != Some(case) {
            errors.push(format!(
                "{test}: run target {:?}, expected {case}",
                argument
            ));
        }
    };
    let direct = regex::Regex::new(r"#\[\s*test\s*\]\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?fn\s+(dialog_stability_\w+)\s*\([^)]*\)\s*(\{)").unwrap();
    for function in direct.captures_iter(&code) {
        let open = function.get(2).unwrap().start();
        check(
            &function[1],
            run_argument(&source[open..=delimiter_end(&code, open)]),
        );
    }
    let definitions = regex::Regex::new(r"macro_rules!\s+(\w+)\s*([\{\(\[])").unwrap();
    let emitted = regex::Regex::new(r"#\[\s*test\s*\]\s*(?:#\[[^\]]*\]\s*)*fn\s*\$(\w+)").unwrap();
    let binding = regex::Regex::new(r"\$(\w+)\s*:\s*(?:ident|literal|expr)\b").unwrap();
    for definition in definitions.captures_iter(&code) {
        let open = definition.get(2).unwrap().start();
        let end = delimiter_end(&code, open);
        let body = &source[open..=end];
        let body_code = &code[open..=end];
        let Some(test_binding) = emitted.captures(body_code) else {
            continue;
        };
        let bindings: Vec<_> = binding
            .captures_iter(body_code)
            .map(|c| c[1].to_owned())
            .collect();
        let test_index = bindings.iter().position(|b| b == &test_binding[1]).unwrap();
        let run = run_argument(body);
        let invocation =
            regex::Regex::new(&format!(r"\b{}!\s*([\{{\(\[])", &definition[1])).unwrap();
        for call in invocation.captures_iter(&code) {
            let open = call.get(1).unwrap().start();
            let end = delimiter_end(&code, open);
            let rows = split_source_fields(
                &source[open + 1..end],
                if bindings.len() > 2 { b';' } else { b',' },
            );
            for row in rows {
                let columns = split_source_fields(row, b',');
                let mapped = split_source_fields(row, b'=');
                let values = if bindings.len() == 2 {
                    mapped
                        .iter()
                        .map(|v| v.trim_start_matches('>').trim())
                        .collect::<Vec<_>>()
                } else {
                    columns
                };
                let Some(test) = values.get(test_index) else {
                    continue;
                };
                let target = run.and_then(|argument| {
                    let compact: String = argument.chars().filter(|c| !c.is_whitespace()).collect();
                    if compact
                        == format!(
                            "stringify!(${}).strip_prefix(\"dialog_stability_\").unwrap()",
                            &test_binding[1]
                        )
                    {
                        return test.strip_prefix("dialog_stability_").map(str::to_owned);
                    }
                    if let Some(variable) = argument.strip_prefix('$') {
                        return bindings
                            .iter()
                            .position(|b| b == variable)
                            .and_then(|i| values.get(i))
                            .and_then(|v| literal(v))
                            .map(str::to_owned);
                    }
                    literal(argument).map(str::to_owned)
                });
                let encoded = target.map(|target| format!("\"{target}\""));
                check(test, encoded.as_deref());
            }
        }
    }
    drop(check);
    for test in case_test_names(source) {
        if test
            .strip_prefix("dialog_stability_")
            .is_some_and(|case| cases.contains(&case))
            && !inspected.contains(&test)
        {
            errors.push(format!(
                "{test}: unsupported wrapper body; run target was not inspected"
            ));
        }
    }
    errors
}
pub(super) fn case_run_target_errors(cases: &[&str]) -> Vec<String> {
    fn scan(path: &std::path::Path, cases: &[&str], errors: &mut Vec<String>) {
        for entry in std::fs::read_dir(path).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                scan(&path, cases, errors);
            } else if path.extension().and_then(|v| v.to_str()) == Some("rs") {
                let source = std::fs::read_to_string(&path).unwrap();
                errors.extend(wrapper_run_errors(&source, cases));
            }
        }
    }
    let mut errors = Vec::new();
    scan(
        &std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("src/app/tests/dialog_stability"),
        cases,
        &mut errors,
    );
    errors
}

#[test]
fn dialog_stability_test_exclusion_attributes_are_rejected() {
    for source in [
        "#[ignore] #[test] fn before() {}",
        "#[test] #[ignore = \"manual\"] fn after() {}",
        "macro_rules! tests { () => { #[ignore] #[test] fn generated() {} }; }",
        "#[cfg(feature = \"optional\")] fn helper() {}",
        "#[cfg_attr(test, ignore)] fn helper() {}",
    ] {
        assert_eq!(attribute_errors("fixture.rs", source).len(), 1);
    }
    let safe = r###"
        // #[ignore] fn commented() {}
        const EXAMPLE: &str = "#[cfg(feature = \"optional\")] fn literal() {}";
        #[cfg(test)] fn helper() {}
    "###;
    assert!(attribute_errors("fixture.rs", safe).is_empty());
    assert!(attribute_errors("mod.rs", include_str!("mod.rs")).is_empty());
    assert_eq!(attribute_errors("other.rs", "#![cfg(windows)]").len(), 1);
    assert_eq!(
        attribute_errors("mod.rs", "fn first() {} #![cfg(windows)]").len(),
        1
    );
}

#[test]
fn dialog_stability_review_images_ignore_is_exact_and_unique() {
    let source = include_str!("gpu_tests.rs");
    assert!(attribute_errors("gpu_tests.rs", source).is_empty());
    for extra in [
        "#[ignore]",
        "#[ignore = \"another\"]",
        REVIEW_IMAGES_ATTRIBUTE.1,
    ] {
        assert_eq!(
            attribute_errors(
                "gpu_tests.rs",
                &format!("{source}\n{extra}\n#[test] fn another() {{}}")
            )
            .len(),
            1
        );
    }
    assert_eq!(
        attribute_errors("other.rs", REVIEW_IMAGES_ATTRIBUTE.1).len(),
        1
    );
    assert_eq!(
        attribute_errors("gpu_tests.rs", &source.replace("review PNGs;", "changed;")).len(),
        1
    );
    let name = "dialog_stability_1277_review_images";
    assert_eq!(
        case_test_names(source)
            .iter()
            .filter(|found| found.as_str() == name)
            .count(),
        1
    );
    // Wrapper and release membership checks only inspect registered cases.
    assert!(wrapper_run_errors(source, &["about"]).is_empty());
    assert!(
        !super::cases()
            .iter()
            .any(|case| format!("dialog_stability_{}", case.name) == name)
    );
}

#[test]
fn dialog_stability_test_declarations_read_all_wrapper_forms() {
    let source = r###"
        // #[test] fn dialog_stability_comment() {}
        const EXAMPLE: &str = "#[test] fn dialog_stability_literal() {}";
        fn dialog_stability_helper() {}
        #[test] fn dialog_stability_direct() {}
        macro_rules! tests { ($($name:ident),* $(,)?) => {
            $(#[test] fn $name() { super::run(stringify!($name)); })*
        }; }
        tests! { dialog_stability_about, dialog_stability_worker, }
        macro_rules! mapped { ($($test:ident => $name:literal),* $(,)?) => {
            $(#[test] fn $test() { super::run($name); })*
        }; }
        mapped! { dialog_stability_page => "page", dialog_stability_part => "part", }
        macro_rules! tuples { ($($open:ident, $test:ident, $name:literal, $choices:expr);* $(;)?) => {
            $(fn $open() {} #[test] fn $test() { super::run($name); })*
        }; }
        tuples! { open, dialog_stability_tuple, "tuple", choices(1, 2); }
        macro_rules! data { ($name:ident) => { fn $name() {} }; }
        data! { dialog_stability_not_a_test }
    "###;
    assert_eq!(
        case_test_names(source),
        [
            "dialog_stability_direct",
            "dialog_stability_about",
            "dialog_stability_worker",
            "dialog_stability_page",
            "dialog_stability_part",
            "dialog_stability_tuple",
        ]
    );
    let local = r###"
        macro_rules! local_cases { ($($test:ident => $case:literal),* $(,)?) => {
            $(#[test] fn $test() { run($case); })*
        }; }
        local_cases! { dialog_stability_local => "local", }
        macro_rules! nested_cases { ($($test:ident => $case:literal),*) => {
            $(#[test] fn $test() { super::super::run($case); })*
        }; }
        nested_cases! { dialog_stability_nested => "nested" }
    "###;
    assert!(wrapper_run_errors(local, &["local", "nested"]).is_empty());
    assert_eq!(
        wrapper_run_errors(
            &local.replace(r#"=> "local""#, r#"=> "wrong""#),
            &["local", "nested"]
        )
        .len(),
        1
    );
    assert!(run_argument(r#"{ other::run("local"); }"#).is_none());
    assert!(run_argument(r#"{ runner.run("local"); }"#).is_none());
    let wrappers = r###"
        #[test] fn dialog_stability_right() { super::run("right"); }
        #[test] fn dialog_stability_wrong() { super::run("right"); }
        #[test] fn dialog_stability_missing() {}
        macro_rules! tests { ($($test:ident => $case:literal),*) => { $(#[test] fn $test() { super::run($case); })* }; }
        tests! { dialog_stability_mapped => "wrong_target" }
    "###;
    assert_eq!(
        wrapper_run_errors(wrappers, &["right", "wrong", "missing", "mapped"]).len(),
        3
    );
    let duplicate =
        "#[test] fn dialog_stability_duplicate() {} #[test] fn dialog_stability_duplicate() {}";
    assert_eq!(
        case_test_names(duplicate).len(),
        2,
        "duplicates must survive until exact-one validation"
    );
}

pub(super) fn case_test_declarations() -> std::collections::BTreeMap<String, Vec<String>> {
    fn scan(
        path: &std::path::Path,
        base: &std::path::Path,
        found: &mut std::collections::BTreeMap<String, Vec<String>>,
    ) {
        for entry in std::fs::read_dir(path).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                scan(&path, base, found);
                continue;
            }
            if path.extension().and_then(|s| s.to_str()) != Some("rs") {
                continue;
            }
            let source = std::fs::read_to_string(&path).unwrap();
            let relative = path
                .strip_prefix(base)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let exclusions = attribute_errors(&relative, &source);
            assert!(exclusions.is_empty(), "{exclusions:?}");
            let suffix = relative.strip_suffix(".rs").unwrap();
            let module = if suffix == "mod" {
                String::new()
            } else {
                format!("::{}", suffix.replace('/', "::"))
            };
            for name in case_test_names(&source) {
                found
                    .entry(name.clone())
                    .or_default()
                    .push(format!("app::tests::dialog_stability{module}::{name}"));
            }
        }
    }
    let base =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/app/tests/dialog_stability");
    let mut found = std::collections::BTreeMap::new();
    scan(&base, &base, &mut found);
    found
}

#[test]
fn dialog_stability_routine_and_release_cases_match() {
    let source = include_str!("mod.rs");
    let stage1: BTreeSet<_> = regex::Regex::new(r#"dialog_stability_\w+\s*=>\s*"(\w+)""#)
        .unwrap()
        .captures_iter(source)
        .map(|c| c[1].to_owned())
        .collect();
    assert_eq!(stage1.len(), 18);
    let entries: Vec<_> = include_str!("../../../../.config/nextest-release-only.txt")
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    let declarations = case_test_declarations();
    let registered_cases = super::cases();
    let case_declarations: usize = registered_cases
        .iter()
        .map(|case| {
            declarations
                .get(&format!("dialog_stability_{}", case.name))
                .map_or(0, Vec::len)
        })
        .sum();
    eprintln!(
        "dialog case declarations: cases={} case_declarations={} all_test_declarations={} unique_names={}",
        registered_cases.len(),
        case_declarations,
        declarations.values().map(Vec::len).sum::<usize>(),
        declarations.len()
    );
    let run_errors = case_run_target_errors(
        &registered_cases
            .iter()
            .map(|case| case.name)
            .collect::<Vec<_>>(),
    );
    assert!(run_errors.is_empty(), "wrapper run targets: {run_errors:?}");
    for case in registered_cases {
        let name = format!("dialog_stability_{}", case.name);
        let tests = declarations
            .get(&name)
            .unwrap_or_else(|| panic!("case has no test: {} ({name})", case.name));
        assert_eq!(tests.len(), 1, "duplicate case test: {name}");
        let matches = entries
            .iter()
            .filter(|entry| {
                entry.strip_suffix("::*").map_or_else(
                    || **entry == tests[0],
                    |module| tests[0].starts_with(&format!("{module}::")),
                )
            })
            .count();
        assert_eq!(
            matches,
            usize::from(!stage1.contains(case.name)),
            "incorrect release membership: {}",
            case.name
        );
    }
}

fn enum_variants<'a>(source: &'a str, name: &str) -> Vec<&'a str> {
    let code = super::super::typing::source_code_only_for_inventory(source);
    let declaration = regex::Regex::new(&format!(r"\benum\s+{}\b", regex::escape(name))).unwrap();
    let start = declaration.find(&code).expect("enum declaration").end();
    let open = code[start..].find('{').unwrap() + start;
    let mut depth = 0_i32;
    let mut at = open + 1;
    let mut result = Vec::new();
    let bytes = code.as_bytes();
    while at < bytes.len() {
        while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        if bytes.get(at) == Some(&b'}') {
            return result;
        }
        while bytes.get(at) == Some(&b'#') {
            at += 1;
            assert_eq!(bytes.get(at), Some(&b'['));
            let mut brackets = 1;
            at += 1;
            while brackets > 0 {
                match bytes.get(at).expect("attribute end") {
                    b'[' => brackets += 1,
                    b']' => brackets -= 1,
                    _ => {}
                }
                at += 1;
            }
            while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
                at += 1;
            }
        }
        let first = at;
        while bytes
            .get(at)
            .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
        {
            at += 1;
        }
        assert!(at > first, "unsupported enum item near {}", &code[first..]);
        result.push(&source[first..at]);
        while at < bytes.len() {
            match bytes[at] {
                b'(' | b'[' | b'{' => depth += 1,
                b'}' if depth == 0 => return result,
                b')' | b']' | b'}' => depth -= 1,
                b',' if depth == 0 => {
                    at += 1;
                    break;
                }
                _ => {}
            }
            at += 1;
        }
    }
    panic!("unterminated enum");
}

#[test]
fn dialog_stability_preferences_pages_match_source() {
    assert_eq!(
        enum_variants(
            "// enum E { Fake }\nenum E { First, /* nested */ #[cfg(windows)] Second, Third = 3, Last }",
            "E"
        ),
        ["First", "Second", "Third", "Last"]
    );
    let source = include_str!("../../../ui_dialogs/preferences.rs");
    let variants: BTreeSet<_> = enum_variants(source, "PreferencesPage")
        .into_iter()
        .filter(|name| *name != "ExplorerIntegration")
        .collect();
    let all_pages: BTreeSet<_> = super::cases_preferences::PAGE_COVERAGE
        .iter()
        .map(|(page, _)| *page)
        .collect();
    assert_eq!(
        all_pages.len(),
        super::cases_preferences::PAGE_COVERAGE.len(),
        "duplicate page declaration"
    );
    let pages: BTreeSet<_> = all_pages
        .into_iter()
        .filter(|page| *page != "ExplorerIntegration")
        .collect();
    assert_eq!(
        pages, variants,
        "add a case for every safe preferences page"
    );
    let available: BTreeSet<_> = super::cases().into_iter().map(|case| case.name).collect();
    for (page, case) in super::cases_preferences::PAGE_COVERAGE {
        if *page == "ExplorerIntegration" {
            assert!(
                case.starts_with("Excluded:"),
                "Explorer exclusion needs its source-audited reason"
            );
            continue;
        }
        assert!(
            available.contains(case),
            "missing case for preferences page {page}: {case}"
        );
    }
}

fn inventory() -> Vec<(&'static str, Coverage)> {
    let mut entries = vec![
        ("help_ask", Cases(vec!["help_ask"])),
        (
            "content_restore",
            Cases(vec!["content_restore_overflow", "content_restore_choices"]),
        ),
        ("preferences", Cases(vec!["preferences"])),
        ("stem_model_setup", Cases(vec!["stem_1406_model_confirm"])),
        (
            "stem_cache_manager",
            Cases(vec!["stem_1406_cache_manager", "stem_1406_cache_confirm"]),
        ),
        ("folder_targets", Cases(vec!["folder_targets"])),
        ("thumb_quality", Cases(vec!["thumb_quality"])),
        (
            "favorites_editor",
            Cases(vec!["favorites_editor", "favorites_editor_three"]),
        ),
        ("smart_folder_editor", Cases(vec!["smart_folder_editor"])),
        (
            "subfolder_expansion_dialog",
            Cases(vec!["subfolder_expansion_dialog"]),
        ),
        ("file_organize", Cases(vec!["file_organize"])),
        ("tag_editor", Cases(vec!["tag_editor"])),
        ("metadata_transfer", Cases(vec!["metadata_transfer"])),
        ("fav_add", Cases(vec!["fav_add"])),
        ("first_setup", Cases(vec!["first_setup"])),
        ("caption_delete", Cases(vec!["caption_delete"])),
        (
            "video_upscale",
            Cases(vec!["video_upscale", "video_upscale_choices"]),
        ),
        (
            "book_order",
            NotWindow("Save-in-progress input blocker, no window."),
        ),
        (
            "book_structural_op",
            NotWindow("Structural-operation input blocker, no window."),
        ),
        (
            "book_append_undo",
            NotWindow("Append-undo input blocker, no window."),
        ),
        (
            "metadata_cleanup_pending",
            NotWindow("Pending cleanup state only, no window."),
        ),
        (
            "new_folder",
            NotWindow("Native Windows dialog; constructing this state opens a real OS window."),
        ),
        (
            "rename",
            NotWindow("Native Windows dialog; constructing this state opens a real OS window."),
        ),
        (
            "fullscreen_tag_picker",
            NotWindow("Contents of the fullscreen tag panel, not a window."),
        ),
        (
            "flipbook",
            NotWindow("Fullscreen flipbook workspace, not a dialog."),
        ),
        (
            "loop_anim",
            NotWindow("Fullscreen animation workspace, not a dialog."),
        ),
        (
            "grid_context_menu",
            NotWindow("Grid popup menu, not a dialog."),
        ),
        (
            "depth_export",
            Unavailable(
                "src/app/depth_export.rs:677: every Operation phase owns Arc<DepthRenderResources>; src/depth_parallax_wgpu.rs: DepthRenderResources owns GPU textures. A real App dialog cannot be assembled without GPU resources.",
            ),
        ),
    ];
    for (reason, names) in super::cases_stage2_early::COVERAGE
        .iter()
        .chain(super::cases_stage2_late::COVERAGE)
        .chain(super::cases_stage2_late_more::COVERAGE)
        .chain(super::cases_stage2_late_viewer::COVERAGE)
        .chain(super::cases_stage2_late_remaining::COVERAGE)
        .chain(super::cases_stage2_late_export::COVERAGE)
        .chain(super::cases_stage2_extra::COVERAGE)
        .chain(super::cases_preferences::COVERAGE)
    {
        if let Some((_, Cases(existing))) = entries.iter_mut().find(|(old, _)| old == reason) {
            existing.extend_from_slice(names);
        } else {
            entries.push((*reason, Cases(names.to_vec())));
        }
    }
    for (reason, why) in super::cases_stage2_early::UNAVAILABLE
        .iter()
        .chain(super::cases_stage2_late::UNAVAILABLE)
        .chain(super::cases_stage2_late_more::UNAVAILABLE)
        .chain(super::cases_stage2_late_viewer::UNAVAILABLE)
        .chain(super::cases_stage2_late_remaining::UNAVAILABLE)
        .chain(super::cases_stage2_late_export::UNAVAILABLE)
        .chain(super::cases_stage2_extra::UNAVAILABLE)
        .chain(super::cases_preferences::UNAVAILABLE)
    {
        entries.push((*reason, Unavailable(why)));
    }
    entries
}

/// Tokenize one reason-producing function. Comments (including nested block
/// comments) and strings cannot introduce fake braces or declarations. String
/// tokens are retained so every literal in the selected body is inventoried.
fn function_tokens<'a>(source: &'a str, name: &str) -> Vec<&'a str> {
    let code = super::super::typing::source_code_only_for_inventory(source);
    let declaration = regex::Regex::new(&format!(r"\bfn\s+{}\s*\(", regex::escape(name))).unwrap();
    let start = declaration
        .find(&code)
        .expect("modal function exists")
        .end();
    let body = code[start..].find('{').expect("modal function body") + start;
    let bytes = source.as_bytes();
    let mut cursor = body;
    let mut depth = 0;
    let mut tokens = Vec::new();
    while cursor < bytes.len() {
        if bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
            continue;
        }
        if bytes[cursor..].starts_with(b"//") {
            while cursor < bytes.len() && bytes[cursor] != b'\n' {
                cursor += 1;
            }
            continue;
        }
        if bytes[cursor..].starts_with(b"/*") {
            cursor += 2;
            let mut nesting = 1;
            while cursor < bytes.len() && nesting > 0 {
                if bytes[cursor..].starts_with(b"/*") {
                    nesting += 1;
                    cursor += 2;
                } else if bytes[cursor..].starts_with(b"*/") {
                    nesting -= 1;
                    cursor += 2;
                } else {
                    cursor += 1;
                }
            }
            assert_eq!(nesting, 0, "unclosed source comment");
            continue;
        }
        let start = cursor;
        let raw_start = if bytes[cursor..].starts_with(b"br") || bytes[cursor..].starts_with(b"cr")
        {
            cursor + 2
        } else if bytes[cursor] == b'r' {
            cursor + 1
        } else {
            cursor
        };
        let mut quote = raw_start;
        while bytes.get(quote) == Some(&b'#') {
            quote += 1;
        }
        if raw_start > cursor && bytes.get(quote) == Some(&b'"') {
            let hashes = quote - raw_start;
            cursor = quote + 1;
            loop {
                assert!(cursor < bytes.len(), "unclosed raw literal");
                if bytes[cursor] == b'"'
                    && bytes
                        .get(cursor + 1..cursor + 1 + hashes)
                        .is_some_and(|v| v.iter().all(|b| *b == b'#'))
                {
                    cursor += 1 + hashes;
                    break;
                }
                cursor += 1;
            }
        } else if bytes[cursor] == b'\'' && code.as_bytes()[cursor] == b' ' {
            // code_only distinguishes a character literal from a lifetime.
            cursor += 1;
            if bytes.get(cursor) == Some(&b'\\') {
                cursor += 1;
                if bytes.get(cursor) == Some(&b'u') && bytes.get(cursor + 1) == Some(&b'{') {
                    cursor += 2;
                    while bytes.get(cursor) != Some(&b'}') {
                        cursor += 1;
                    }
                }
                cursor += 1;
            } else {
                cursor += source[cursor..].chars().next().unwrap().len_utf8();
            }
            assert_eq!(bytes.get(cursor), Some(&b'\''));
            cursor += 1;
        } else if bytes[cursor] == b'"' {
            cursor += 1;
            loop {
                match bytes.get(cursor) {
                    Some(b'\\') => cursor += 2,
                    Some(b'"') => {
                        cursor += 1;
                        break;
                    }
                    Some(_) => cursor += 1,
                    None => panic!("unclosed source literal"),
                }
            }
        } else if bytes[cursor].is_ascii_alphabetic() || bytes[cursor] == b'_' {
            while cursor < bytes.len()
                && (bytes[cursor].is_ascii_alphanumeric() || bytes[cursor] == b'_')
            {
                cursor += 1;
            }
        } else {
            cursor += source[cursor..].chars().next().unwrap().len_utf8();
        }
        let token = &source[start..cursor];
        tokens.push(token);
        match token {
            "{" => depth += 1,
            "}" => {
                depth -= 1;
                if depth == 0 {
                    return tokens;
                }
            }
            _ => {}
        }
    }
    panic!("unclosed modal function {name}");
}

fn literal(token: &str) -> Option<&str> {
    let token = if token.starts_with("br") || token.starts_with("cr") {
        &token[1..]
    } else {
        token
    };
    let token = token
        .strip_prefix('b')
        .or_else(|| token.strip_prefix('c'))
        .filter(|rest| rest.starts_with('"'))
        .unwrap_or(token);
    if let Some(raw) = token.strip_prefix('r') {
        let quote = raw.find('"')?;
        let hashes = &raw[..quote];
        if !hashes.bytes().all(|b| b == b'#') {
            return None;
        }
        let ending = format!("\"{hashes}");
        return raw[quote + 1..].strip_suffix(ending.as_str());
    }
    token.strip_prefix('"')?.strip_suffix('"')
}

fn source_reasons(source: &str) -> Vec<&str> {
    // Collect every body literal, including conditions, local variables and
    // delegated helper arguments. Unknown text must require inventory review.
    [
        "modal_dialog_block_reason_filtered",
        "modal_dialog_block_reason_including_menus",
    ]
    .into_iter()
    .flat_map(|name| function_tokens(source, name))
    .filter_map(literal)
    .collect()
}

#[test]
fn dialog_stability_inventory_matches_source() {
    let source = include_str!("../../../app.rs");
    let reasons = source_reasons(source);
    let scanned: BTreeSet<_> = reasons.iter().copied().collect();
    // A reason may be both a condition literal and a returned literal.
    // Only inventory declarations must be unique; source coverage is a set.
    assert_eq!(
        scanned.len(),
        117,
        "modal reason universe changed; review scope"
    );

    let mut classified = BTreeSet::new();
    for (reason, coverage) in &inventory() {
        assert!(
            classified.insert(*reason),
            "duplicate inventory reason: {reason}"
        );
        match coverage {
            Cases(names) => assert!(!names.is_empty(), "empty cases for {reason}"),
            NotWindow(why) | Unavailable(why) => {
                assert!(!why.trim().is_empty(), "missing explanation for {reason}");
            }
        }
    }
    assert_eq!(
        classified, scanned,
        "missing, removed, or unclassified modal reason"
    );

    let unavailable: BTreeSet<_> = inventory()
        .into_iter()
        .filter_map(|(reason, coverage)| matches!(coverage, Unavailable(_)).then_some(reason))
        .collect();
    assert_eq!(
        unavailable,
        BTreeSet::from(["depth_export"]),
        "Unavailable reasons require source-audited approval by name"
    );
}

#[test]
fn dialog_stability_inventory_case_references_exist() {
    let cases = super::cases();
    let mut available = BTreeSet::new();
    for case in &cases {
        assert!(available.insert(case.name), "duplicate case: {}", case.name);
    }
    let mut referenced = BTreeSet::new();
    for (reason, coverage) in &inventory() {
        if let Cases(names) = coverage {
            let mut local = BTreeSet::new();
            for &name in names {
                assert!(
                    local.insert(name),
                    "duplicate case reference for {reason}: {name}"
                );
                assert!(
                    available.contains(name),
                    "nonexistent case for {reason}: {name}"
                );
                referenced.insert(name);
            }
        }
    }
    // Includes steady_modal callers as well as Window and startup constructors.
    referenced.extend(super::construction::case_names());
    assert_eq!(
        available, referenced,
        "case missing from the modal inventory"
    );
    for exception in super::known::KNOWN.iter().chain(super::known::ALLOWED) {
        assert!(
            available.contains(exception.case),
            "exception references missing case: {}",
            exception.case
        );
        assert!(
            !exception.reason.trim().is_empty(),
            "exception requires a reason/backlog reference"
        );
    }
}

#[test]
fn dialog_stability_inventory_parser_collects_all_body_literals() {
    assert_eq!(literal(r#"b"byte_reason""#), Some("byte_reason"));
    let source = r#####"
        const FAKE: &str = r###"fn modal_dialog_block_reason_filtered() { fake }"###;
        fn modal_dialog_block_reason_filtered() {
            // return Some("comment"); }
            /* nested /* => "comment" */ } */
            macro_rules! first { ($name:literal) => { return Some($name); }; }
            if ready { return Some("direct"); }
            first![reason() == Some("condition") => "macro"];
            let raw = br###" } return Some("not_reason") { "###;
            let character = '}'; let byte = b'{'; let escaped = '\'';
            let example = "return Some(\"example\"); }";
            let reason = "variable_reason"; Some(reason);
            helper("helper_reason");
            x.then_some("then_reason"); Some("tail_reason")
        }
        fn modal_dialog_block_reason_including_menus() {
            visible().then_some("omitted_entries")
        }
        fn unrelated() { helper("outside_body"); }
    "#####;
    assert_eq!(
        source_reasons(source),
        [
            "direct",
            "condition",
            "macro",
            r###" } return Some("not_reason") { "###,
            r#"return Some(\"example\"); }"#,
            "variable_reason",
            "helper_reason",
            "then_reason",
            "tail_reason",
            "omitted_entries",
        ]
    );
}
