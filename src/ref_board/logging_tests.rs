//! Source contract: board diagnostics use the asynchronous product logger.
use std::path::{Path, PathBuf};

fn sources(directory: &Path, files: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap();
        if path.is_dir() {
            if name != "tests" {
                sources(&path, files);
            }
        } else if path.extension().is_some_and(|extension| extension == "rs")
            && name != "tests.rs"
            && !name.ends_with("_tests.rs")
        {
            files.push(path);
        }
    }
}

// Follow this repository's rustfmt item layout, keeping blank lines for source
// locations. Unlike splitting at the first cfg(test), this also scans production
// WndProcs after inline test modules and skips test-only fields/expressions.
fn production_source(source: &str) -> String {
    let mut result = String::new();
    let mut test_item: Option<usize> = None;
    for line in source.lines() {
        let text = line.trim();
        let indent = line.len() - line.trim_start().len();
        if text == "#[cfg(test)]" && test_item.is_none() {
            test_item = Some(indent);
        } else if let Some(test_indent) = test_item {
            if !text.is_empty() && !text.starts_with("//") && !text.starts_with("#[") {
                let end = indent == test_indent
                    && (text.starts_with('}')
                        || text.ends_with(';')
                        || text.ends_with(',')
                        || text.ends_with('}'));
                test_item = if end { None } else { Some(test_indent) };
            }
            result.push('\n');
            continue;
        } else {
            result.push_str(line);
        }
        result.push('\n');
    }
    result
}

#[test]
fn production_board_diagnostics_use_product_logger_instead_of_log_macros() {
    let forbidden = regex::Regex::new(r"\blog\s*::\s*[A-Za-z_][A-Za-z0-9_]*\s*!\s*[({\[]").unwrap();
    // Exercise exclusions in the same test: production after a test module must
    // remain visible, and multiline signatures/fields must not truncate the scan.
    let sample = r#"
#[cfg(test)]
mod tests {
    fn fixture() { log::error!("test only"); }
}
struct State {
    #[cfg(test)]
    test_field: usize,
    real_field: usize,
}
#[cfg(test)]
fn helper(
    argument: usize,
) {
    log::warn!("test helper");
}
fn production() {
    log::info!("must be found after excluded items");
}
"#;
    let filtered = production_source(sample);
    assert_eq!(forbidden.find_iter(&filtered).count(), 1);
    assert!(filtered.contains("real_field"));
    assert!(!filtered.contains("test_field"));

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ref_board");
    let mut files = Vec::new();
    sources(&root, &mut files);
    files.sort();
    assert!(!files.is_empty());
    let mut violations = Vec::new();
    for path in files {
        let source = production_source(&std::fs::read_to_string(&path).unwrap());
        for found in forbidden.find_iter(&source) {
            let line = source[..found.start()]
                .bytes()
                .filter(|byte| *byte == b'\n')
                .count()
                + 1;
            violations.push(format!("{}:{line}: {}", path.display(), found.as_str()));
        }
    }
    assert!(
        violations.is_empty(),
        "use crate::logger::log: {}",
        violations.join("\n")
    );
}
