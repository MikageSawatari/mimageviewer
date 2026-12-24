//! Every input blocker has source-audited cases or a concrete exclusion.
use std::collections::BTreeSet;

enum Coverage {
    Cases(Vec<&'static str>),
    NotWindow(&'static str),
    Unavailable(&'static str),
}
use Coverage::{Cases, NotWindow, Unavailable};

#[test]
fn dialog_stability_partition_position_owners() {
    let cases = super::cases();
    let mut owners = std::collections::BTreeMap::<_, Vec<_>>::new();
    let partition = regex::Regex::new(r"_part[0-9]+[a-z]?$").unwrap();
    for case in &cases {
        assert!(
            case.position_checks || case.position_owner.is_some(),
            "idle/hover checks have no owner: {}",
            case.name
        );
        if partition.is_match(case.name) {
            assert!(
                case.position_owner.is_some(),
                "partition has no idle/hover declaration: {}",
                case.name
            );
        }
        if let Some(owner) = case.position_owner {
            owners.entry(owner).or_default().push(case);
        }
    }
    assert!(!owners.is_empty());
    for (owner, members) in owners {
        let active: Vec<_> = members.iter().filter(|case| case.position_checks).collect();
        assert_eq!(active.len(), 1, "exactly one idle/hover owner: {owner}");
        assert_eq!(active[0].name, owner);
        assert!(cases.iter().any(|case| case.name == owner));
    }
}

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
    let emitted_test = regex::Regex::new(r"#\[\s*test\s*\]\s*fn\s*\$(\w+)").unwrap();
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
    assert_eq!(stage1.len(), 17);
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

#[test]
fn dialog_stability_preferences_pages_match_source() {
    let source = include_str!("../../../ui_dialogs/preferences.rs");
    let declaration = source
        .find("enum PreferencesPage {")
        .expect("preferences page enum");
    let body = source[declaration..]
        .split_once('{')
        .unwrap()
        .1
        .split_once('}')
        .unwrap()
        .0;
    let variants: BTreeSet<_> = body
        .lines()
        .filter_map(|line| {
            let name = line.trim().strip_suffix(',')?;
            name.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_')
                .then_some(name)
        })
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
        ("folder_targets", Cases(vec!["folder_targets"])),
        ("thumb_quality", Cases(vec!["thumb_quality"])),
        ("favorites_editor", Cases(vec!["favorites_editor"])),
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
/// comments) and strings cannot introduce fake braces or return sites. This
/// follows the small literal-return grammar used by the modal predicate.
fn function_tokens<'a>(source: &'a str, name: &str) -> Vec<&'a str> {
    let declaration = format!("fn {name}(");
    let start = source.find(&declaration).expect("modal function exists");
    let body = source[start..].find('{').expect("modal function body") + start;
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
        if bytes[cursor] == b'"' {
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
    token.strip_prefix('"')?.strip_suffix('"')
}

fn source_reasons(source: &str) -> Vec<&str> {
    let tokens = function_tokens(source, "modal_dialog_block_reason_filtered");
    let mut reasons = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        let Some(reason) = literal(token) else {
            continue;
        };
        let before = &tokens[..index];
        if before.ends_with(&["=", ">"]) || before.ends_with(&["return", "Some", "("]) {
            reasons.push(reason);
        }
    }
    let wrapper = function_tokens(source, "modal_dialog_block_reason_including_menus");
    for call in wrapper.windows(4) {
        if call[0] == "then_some" && call[1] == "(" && call[3] == ")" {
            reasons.push(literal(call[2]).expect("literal extra modal reason"));
        }
    }
    reasons
}

#[test]
fn dialog_stability_inventory_matches_source() {
    let source = include_str!("../../../app.rs");
    let reasons = source_reasons(source);
    let scanned: BTreeSet<_> = reasons.iter().copied().collect();
    assert_eq!(
        scanned.len(),
        reasons.len(),
        "duplicate modal reason in source"
    );
    assert_eq!(
        scanned.len(),
        114,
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
fn dialog_stability_inventory_parser_ignores_comments_and_conditions() {
    let source = r#"
        fn modal_dialog_block_reason_filtered() {
            // return Some("comment"); }
            /* nested /* => "comment" */ } */
            macro_rules! first { ($name:literal) => { return Some($name); }; }
            if ready { return Some("direct"); }
            first![reason() == Some("condition") => "macro"];
            let example = "return Some(\"example\"); }";
        }
        fn modal_dialog_block_reason_including_menus() {
            visible().then_some("omitted_entries")
        }
    "#;
    assert_eq!(
        source_reasons(source),
        ["direct", "macro", "omitted_entries"]
    );
}
