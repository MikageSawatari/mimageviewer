//! Product creation sites are keyed by file/function, never source lines.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

fn cached_regex(slot: &'static OnceLock<regex::Regex>, pattern: &str) -> &'static regex::Regex {
    slot.get_or_init(|| regex::Regex::new(pattern).unwrap())
}

struct ContentFile {
    file: &'static str,
    cases: &'static [&'static str],
    reason: &'static str,
}

struct Site {
    file: &'static str,
    function: &'static str,
    count: usize,
    cases: &'static [&'static str],
    reason: &'static str,
}

pub(super) fn case_names() -> BTreeSet<&'static str> {
    SITES
        .iter()
        .flat_map(|site| site.cases.iter().copied())
        .collect()
}

fn close(code: &[u8], start: usize, left: u8, right: u8) -> usize {
    let mut depth = 1;
    let mut end = start + 1;
    while end < code.len() && depth != 0 {
        depth += usize::from(code[end] == left);
        depth -= usize::from(code[end] == right);
        end += 1;
    }
    assert_eq!(depth, 0, "unbalanced source delimiter");
    end
}

fn item_end(code: &str, start: usize) -> usize {
    let bytes = code.as_bytes();
    static FUNCTION: OnceLock<regex::Regex> = OnceLock::new();
    let function = cached_regex(
        &FUNCTION,
        r"^(?:pub\s*(?:\([^)]*\))?\s*)?(?:(?:async|unsafe|const|extern)\s+)*fn\b",
    )
    .is_match(code[start..].trim_start());
    let mut at = start;
    while at < bytes.len() {
        match bytes[at] {
            b'[' => at = close(bytes, at, b'[', b']'),
            b'(' => at = close(bytes, at, b'(', b')'),
            b'{' => return close(bytes, at, b'{', b'}'),
            b';' => return at + 1,
            b',' if !function => return at + 1,
            b'<' if !function => {
                if let Some(end) = code[at..].find('>') {
                    at += end + 1;
                } else {
                    at += 1;
                }
            }
            _ => at += 1,
        }
    }
    bytes.len()
}

fn test_attribute(attribute: &str) -> bool {
    static TEST: OnceLock<regex::Regex> = OnceLock::new();
    let compact: String = attribute.chars().filter(|c| !c.is_whitespace()).collect();
    compact == "#[test]"
        || compact == "#[cfg(test)]"
        || (compact.starts_with("#[cfg(all(")
            && !compact.contains("any(")
            && cached_regex(&TEST, r"(?:\(|,)test(?:,|\))").is_match(&compact)
            && !compact.contains("not(test)"))
}

fn production_code(source: &str) -> String {
    let mut code = super::super::typing::source_code_only_for_inventory(source).into_bytes();
    let original = String::from_utf8(code.clone()).unwrap();
    let mut at = 0;
    while at + 1 < code.len() {
        if code[at] == b'#' && code[at + 1] == b'[' {
            let end = close(&code, at + 1, b'[', b']');
            if test_attribute(&original[at..end]) {
                let mut body = end;
                loop {
                    while body < code.len() && code[body].is_ascii_whitespace() {
                        body += 1;
                    }
                    if code.get(body..body + 2) == Some(b"#[") {
                        body = close(&code, body + 1, b'[', b']');
                    } else {
                        break;
                    }
                }
                let item = item_end(&original, body);
                for byte in &mut code[at..item] {
                    if *byte != b'\n' {
                        *byte = b' ';
                    }
                }
                at = item;
            } else {
                at = end;
            }
        } else {
            at += 1;
        }
    }
    String::from_utf8(code).unwrap()
}

fn calls(source: &str) -> BTreeMap<String, usize> {
    // Conservative prefilter; comments may pass, but every constructor still passes.
    if ![
        "Window",
        "Modal",
        "steady_modal",
        "steady_modal_on",
        "show_startup_modal",
        "draw_discard_changes_confirm",
        "draw_folder_background_confirm",
        "restore_confirm_modal",
        "show_confirmation",
        "confirmation_dialog",
        "draw_confirmation",
    ]
    .iter()
    .any(|word| source.contains(word))
    {
        return BTreeMap::new();
    }
    static CONSTRUCTOR: OnceLock<regex::Regex> = OnceLock::new();
    static FUNCTION: OnceLock<regex::Regex> = OnceLock::new();
    let code = production_code(source);
    let constructor = cached_regex(
        &CONSTRUCTOR,
        r"\b(?:Window|Modal|ModalWindow)\s*::\s*new\s*\(|\b(?:steady_modal|steady_modal_on|show_startup_modal|draw_discard_changes_confirm|draw_folder_background_confirm|restore_confirm_modal|show_confirmation|confirmation_dialog)\s*\(|\boperation_script\s*::\s*draw_confirmation\s*\(",
    );
    if !constructor.is_match(&code) {
        return BTreeMap::new();
    }
    let function = cached_regex(
        &FUNCTION,
        r"\bfn\s+([A-Za-z_][A-Za-z0-9_]*)\s*(?:<[^{};]*>)?\s*\(",
    );
    let mut functions = Vec::new();
    for found in function.captures_iter(&code) {
        let start = found.get(0).unwrap().start();
        functions.push((start, item_end(&code, start), found[1].to_owned()));
    }
    let mut calls = BTreeMap::new();
    for found in constructor.find_iter(&code) {
        if code[..found.start()].trim_end().ends_with("fn") {
            continue;
        }
        let owner = functions
            .iter()
            .filter(|(start, end, _)| *start <= found.start() && found.start() < *end)
            .max_by_key(|(start, _, _)| *start)
            .map(|(_, _, name)| name.clone())
            .unwrap_or_else(|| "<outside-function>".into());
        *calls.entry(owner).or_insert(0) += 1;
    }
    calls
}

fn assert_no_modal_aliases(file: &str, source: &str) {
    let code = production_code(source);
    let alias = regex::Regex::new(
        r"\bModal\s+as\b|\btype\s+\w+(?:\s*<[^;=]+>)?\s*=\s*(?:\w+\s*::\s*)*Modal\s*;",
    )
    .unwrap();
    assert!(
        !alias.is_match(&code),
        "{file}: Modal aliases bypass the construction audit"
    );
}

fn assert_raw_modals_are_exempt(file: &str, source: &str) {
    let code = production_code(source);
    let raw = regex::Regex::new(r"\bModal\s*::\s*new\s*\(").unwrap();
    let functions =
        regex::Regex::new(r"\bfn\s+([A-Za-z_][A-Za-z0-9_]*)\s*(?:<[^{};]*>)?\s*\(").unwrap();
    for found in raw.find_iter(&code) {
        let owner = functions
            .captures_iter(&code)
            .filter(|f| {
                let start = f.get(0).unwrap().start();
                start <= found.start() && found.start() < item_end(&code, start)
            })
            .last()
            .map(|f| f[1].to_owned())
            .unwrap_or_default();
        let tail = &source[found.start()..];
        let statement = tail.split(';').next().unwrap();
        let exempt = file == "src/ui_dialogs/modal_backdrop.rs"
            || (file == "src/ui_dialogs/steady_modal.rs" && owner == "steady_modal_on")
            || (file == "src/ui_dialogs/mod.rs" && owner == "show_startup_modal")
            || (file == "src/ui_depth_export.rs" && statement.contains("depth_export_barrier"))
            || (file == "src/ui_image_folder_zip.rs"
                && statement.contains("image_folder_zip_input_barrier"))
            // Each kind of small window has one size, set before it draws, so it cannot
            // move while open. Closing the screen replaces the open kind with the discard
            // question under the same id; a kept top-left would put that off centre.
            // The operation_screen_* cases compare the whole rect, size included.
            || (file == "src/ui_dialogs/preferences/operation_customize/screen/windows.rs"
                && owner == "show"
                && statement.contains("operation_screen_small"))
            || statement.trim_end().ends_with(".backdrop_color");
        assert!(
            exempt,
            "{file}::{owner}: central dialogs must use steady_modal"
        );
    }
}

fn test_module(
    path: &Path,
    cache: &mut BTreeMap<PathBuf, (String, String)>,
    sources: &mut BTreeMap<PathBuf, String>,
) -> bool {
    let Some(directory) = path.parent() else {
        return false;
    };
    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
        return false;
    };
    let declaration = regex::Regex::new(&format!(r"\bmod\s+{}\s*;", regex::escape(stem))).unwrap();
    let parents = [
        directory.with_extension("rs"),
        directory.join("mod.rs"),
        directory.join("lib.rs"),
        directory.join("main.rs"),
    ];
    parents
        .iter()
        .filter(|parent| parent.as_path() != path)
        .any(|parent| {
            let (original, product) = cache.entry(parent.clone()).or_insert_with(|| {
                let source = sources
                    .entry(parent.clone())
                    .or_insert_with(|| std::fs::read_to_string(parent).unwrap_or_default());
                (
                    super::super::typing::source_code_only_for_inventory(&source),
                    production_code(&source),
                )
            });
            declaration.is_match(original) && !declaration.is_match(product)
        })
}

fn collect(dir: &Path, paths: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("source tree") {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.file_type().unwrap().is_dir() {
            if name != "tests" && name != "test_support" && !name.ends_with("_tests") {
                collect(&entry.path(), paths);
            }
        } else if name.ends_with(".rs")
            && name != "tests.rs"
            && !name.ends_with("_tests.rs")
            && !name.ends_with("_test.rs")
        {
            paths.push(entry.path());
        }
    }
}

#[test]
fn dialog_stability_construction_parser_ignores_tests_and_literals() {
    let source = r##"
        fn dialog(values: &[u8; 3]) { Window::new("live"); }
        #[cfg(test)] mod ignored { fn test() { Modal::new("ignored"); } }
        fn steady(ctx: &Context) { steady_modal(ctx, id); }
        fn steady_on(ctx: &Context) { steady_modal_on(ctx, id, Order::Debug); }
        fn nested() { let text = r#"Window::new(fake)"#; ModalWindow::new("live"); }
    "##;
    assert_eq!(
        calls(source),
        BTreeMap::from([
            ("dialog".into(), 1),
            ("nested".into(), 1),
            ("steady".into(), 1),
            ("steady_on".into(), 1)
        ])
    );
}

#[test]
fn dialog_stability_raw_modal_exemptions_are_bounded() {
    assert_raw_modals_are_exempt(
        "src/ui_dialogs/steady_modal.rs",
        "fn steady_modal_on() { egui::Modal::new(id).area(area); }",
    );
    assert!(
        std::panic::catch_unwind(|| assert_raw_modals_are_exempt(
            "src/ui_dialogs/steady_modal.rs",
            "fn steady_modal() { egui::Modal::new(id).area(area); }",
        ))
        .is_err()
    );
    assert_raw_modals_are_exempt(
        "src/ui_dialogs/mod.rs",
        "fn show_startup_modal<R>(body: impl FnOnce(&mut Ui) -> R) { egui::Modal::new(id).show(ctx, body); }",
    );
    assert_raw_modals_are_exempt(
        "src/ui_dialogs/example.rs",
        "fn color() { let color = egui::Modal::new(id).backdrop_color; }",
    );
    assert_raw_modals_are_exempt(
        "src/ui_dialogs/example.rs",
        "#[cfg(test)] mod tests { fn dialog() { egui::Modal::new(id); } }",
    );
    assert!(
        std::panic::catch_unwind(|| assert_raw_modals_are_exempt(
            "src/ui_dialogs/example.rs",
            "fn dialog() { egui::Modal::new(id).show(ctx, body); }",
        ))
        .is_err()
    );
}

#[test]
fn dialog_stability_modal_aliases_are_rejected_even_without_constructors() {
    for source in [
        "use egui::Modal as Dialog;",
        "use egui::{Modal as Dialog};",
        "use egui::{Context, Modal as Dialog};",
        "type Dialog = egui::Modal;",
        "type Dialog = eframe::egui::Modal;",
    ] {
        assert!(
            std::panic::catch_unwind(|| assert_no_modal_aliases("fixture.rs", source)).is_err()
        );
    }
    assert_no_modal_aliases(
        "fixture.rs",
        r#"
        // use egui::Modal as Dialog;
        const EXAMPLE: &str = "type Dialog = egui::Modal;";
        #[cfg(test)] mod tests { use egui::Modal as Dialog; }
        fn dialog() { steady_modal(ctx, id); }
    "#,
    );
}

#[test]
fn dialog_stability_construction_sites_match_source() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut paths = Vec::new();
    collect(&root.join("src"), &mut paths);
    let mut actual = BTreeMap::new();
    let mut module_cache = BTreeMap::new();
    let mut sources = BTreeMap::new();
    for path in paths {
        let source = sources
            .entry(path.clone())
            .or_insert_with(|| std::fs::read_to_string(&path).unwrap());
        if source.lines().any(|line| line.trim() == "#![cfg(test)]") {
            continue;
        }
        let found = calls(&source);
        if found.is_empty() && !source.contains("Modal") {
            continue;
        }
        if test_module(&path, &mut module_cache, &mut sources) {
            continue;
        }
        let file = path
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        assert_no_modal_aliases(&file, sources.get(&path).unwrap());
        assert_raw_modals_are_exempt(&file, sources.get(&path).unwrap());
        for (function, count) in found {
            actual.insert((file.clone(), function), count);
        }
    }
    let mut expected = BTreeMap::new();
    let available: BTreeSet<_> = super::cases().into_iter().map(|case| case.name).collect();
    for site in SITES {
        assert!(
            expected
                .insert((site.file.to_owned(), site.function.to_owned()), site.count)
                .is_none(),
            "duplicate site"
        );
        assert!(
            !site.cases.is_empty() || !site.reason.trim().is_empty(),
            "site needs coverage/reason"
        );
        for name in site.cases {
            assert!(
                available.contains(name),
                "missing construction case: {name}"
            );
        }
    }
    assert_eq!(
        actual, expected,
        "product window creation sites changed; audit the new file/function"
    );
}

include!("construction_sites.rs");

#[test]
fn dialog_stability_content_files_and_case_tests_match() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let available: BTreeSet<_> = super::cases().into_iter().map(|case| case.name).collect();
    for content in CONTENT_FILES {
        assert!(
            root.join(content.file).is_file(),
            "missing content file: {}",
            content.file
        );
        assert!(!content.reason.is_empty());
        for name in content.cases {
            assert!(available.contains(name), "unknown content case: {name}");
        }
    }
    // test-focused.ps1 selects cases from these two tables only. A case missing
    // from both would never run when its own window changes.
    let selected: BTreeSet<_> = SITES
        .iter()
        .flat_map(|site| site.cases.iter().copied())
        .chain(
            CONTENT_FILES
                .iter()
                .flat_map(|content| content.cases.iter().copied()),
        )
        .collect();
    let unselected: Vec<_> = available.difference(&selected).collect();
    assert!(
        unselected.is_empty(),
        "cases that no source file selects: {unselected:?}"
    );
    let declarations = super::inventory::case_test_declarations();
    for name in available {
        assert_eq!(
            declarations
                .get(&format!("dialog_stability_{name}"))
                .map(Vec::len),
            Some(1),
            "case must have exactly one test: {name}"
        );
    }
}
