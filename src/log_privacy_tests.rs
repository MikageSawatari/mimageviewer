use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use mimageviewer_safe_log::{SafeFields, SafeText, legacy_word, path_key};
use serde_json::{Value, json};

fn files_under(root: &Path, extension: &str, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(root).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            let name = entry.file_name();
            if name != "target" && name != ".git" {
                files_under(&path, extension, out);
            }
        } else if kind.is_file() && path.extension().is_some_and(|ext| ext == extension) {
            out.push(path);
        }
    }
}

fn source_files() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for directory in [
        "src",
        "tests",
        "crates",
        "tools",
        "vendor/egui-wgpu/src",
        "vendor/eframe/src",
    ] {
        files_under(&root.join(directory), "rs", &mut files);
    }
    files
}

#[test]
fn legacy_call_inventory_is_exact() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut counts = BTreeMap::new();
    for path in source_files() {
        let source = std::fs::read_to_string(&path).unwrap();
        let normal = source.matches(concat!("logger::", "log(")).count();
        let perf = source.matches(concat!("perf::", "event(")).count();
        if normal + perf != 0 {
            let path = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            counts.insert(path, (normal, perf));
        }
    }
    let inventory = counts
        .iter()
        .map(|(path, (normal, perf))| format!("{path}\t{normal}\t{perf}"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(
        inventory,
        include_str!("../tests/fixtures/log-privacy-1372-legacy.tsv")
            .replace("\r\n", "\n")
            .trim_end(),
        "Legacy call counts changed. Run the migration script for added calls and update the inventory for removed calls."
    );
}

#[test]
fn registered_types_and_hidden_macro_boundary_are_fixed() {
    let source = include_str!("../crates/safe-log/src/arguments.rs");
    let registration = regex::Regex::new(
        r"(?m)^(?:integer!\([\s\S]*?\);|(?:float|debug_plain|display_debug_plain|sensitive|tuple)!\([^\n]*\);|impl[^\n]*(?:sealed::Sealed for|Known for)[^\n]*\{)"
    ).unwrap();
    let actual = registration
        .find_iter(source)
        .map(|m| m.as_str().split_whitespace().collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(
        actual,
        include_str!("../tests/fixtures/log-privacy-1372-registered.txt")
            .replace("\r\n", "\n")
            .trim_end()
    );
    for path in source_files() {
        if path.starts_with(Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/safe-log"))
            || path
                .starts_with(Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/safe-log-macros"))
        {
            continue;
        }
        let source = std::fs::read_to_string(&path).unwrap();
        assert!(
            !source.contains(concat!("__", "private")),
            "{}",
            path.display()
        );
        assert!(
            !source.contains(concat!("register_", "words!(")),
            "Review registration in {}",
            path.display()
        );
    }
}

#[test]
fn extensions_match_product_lists() {
    let mut expected: BTreeSet<&str> = crate::folder_tree::SUPPORTED_EXTENSIONS
        .iter()
        .chain(crate::folder_tree::SUPPORTED_VIDEO_EXTENSIONS)
        .chain(crate::folder_tree::SUPPORTED_AUDIO_EXTENSIONS)
        .copied()
        .collect();
    let strings = regex::Regex::new(r#""([a-z0-9]+)""#).unwrap();
    let archive = include_str!("archive_converter.rs");
    let archive = archive
        .split_once("pub fn from_extension(")
        .unwrap()
        .1
        .split_once("fn temp_suffix(")
        .unwrap()
        .0;
    expected.extend(
        strings
            .captures_iter(archive)
            .map(|c| c.get(1).unwrap().as_str()),
    );
    let folders = include_str!("folder_tree.rs");
    let folders = folders
        .split_once("pub fn is_zip_extension(")
        .unwrap()
        .1
        .split_once("pub fn is_virtual_folder(")
        .unwrap()
        .0;
    expected.extend(
        strings
            .captures_iter(folders)
            .map(|c| c.get(1).unwrap().as_str()),
    );
    assert_eq!(
        mimageviewer_safe_log::KNOWN_EXTENSIONS
            .iter()
            .copied()
            .collect::<BTreeSet<_>>(),
        expected
    );
}

#[test]
fn old_normal_entry_only_reports_caller_and_length() {
    let secret = "PRIVATE_NAME_1372".to_owned();
    let (site, lines) = crate::logger::capture_for_test(|| {
        let site = line!() + 1;
        crate::logger::log(&secret);
        site
    });
    assert_eq!(
        lines,
        [format!(
            "<legacy log_privacy_tests.rs:{site} n{}>",
            secret.len()
        )]
    );
}

#[test]
fn old_perf_entry_redacts_all_json_levels_and_runtime_words() {
    let marker = "PRIVATE_NAME_1372";
    let path = format!("C:\\{marker}\\{marker}.jpg");
    let category: &str = Box::leak(marker.to_owned().into_boxed_str());
    let kind = format!("gesture_{marker}");
    let name: &str = Box::leak(format!("{marker}_field").into_boxed_str());
    let (_, lines) = crate::perf::capture_for_test(|| {
        crate::perf::event(
            category,
            &kind,
            Some(&path),
            19,
            &[
                (
                    name,
                    json!({(marker): [marker, 7, true, null, {(marker): marker}]}),
                ),
                ("fixed", json!("literal_word")),
                ("number", json!(42)),
                ("boolean", json!(false)),
                ("empty", Value::Null),
            ],
        );
        crate::perf::emit_ms(category, &kind, 20, std::time::Instant::now());
    });
    assert_eq!(lines.len(), 2);
    for line in &lines {
        assert!(!line.contains(marker));
        assert!(!line.contains("gesture_"));
        assert!(!line.contains("literal_word"));
    }
    let row: Value = serde_json::from_str(&lines[0]).unwrap();
    assert_eq!(row["cat"], legacy_word(category).as_str());
    assert_eq!(row["kind"], legacy_word(&kind).as_str());
    assert_eq!(row["key"], path_key(&path).as_str());
    assert_eq!(row["seq"], 19);
    assert_eq!(row["number"], 42);
    assert_eq!(row["boolean"], false);
    assert!(row["empty"].is_null());
    let object = &row[legacy_word(name).as_str()];
    assert_eq!(object["count"], 1);
    let values = object["values"][0].as_array().unwrap();
    assert!(values[0].as_str().unwrap().starts_with("<s "));
    assert_eq!(values[1], 7);
    assert_eq!(values[2], true);
    assert!(values[3].is_null());
    assert_eq!(values[4]["count"], 1);
    assert!(values[4]["values"][0].as_str().unwrap().starts_with("<s "));
}

#[test]
fn new_macros_capture_only_safe_lines_and_support_optional_arguments() {
    let marker = String::from("PRIVATE_NAME_1372");
    let (_, normal) = crate::logger::capture_for_test(|| {
        crate::log!("count={} name={marker}", 4);
    });
    assert_eq!(
        normal,
        [crate::safe_format!("count=4 name={marker}").into_string()]
    );

    let (_, perf) = crate::perf::capture_for_test(|| {
        crate::perf_event!("input", "start");
        crate::perf_event!("input", "ready", seq = 3, {"count": 7, "nested": {"name": marker}});
        let mut fields = SafeFields::empty();
        fields.insert("count", crate::perf_value!(8));
        crate::perf_event!("input", "finish", key = &marker, fields);
    });
    let rows: Vec<Value> = perf
        .iter()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert!(rows[0].get("seq").is_none());
    assert!(rows[0].get("key").is_none());
    assert_eq!(rows[1]["seq"], 3);
    assert_eq!(rows[1]["count"], 7);
    assert_eq!(rows[2]["key"], path_key(&marker).as_str());
    assert_eq!(rows[2]["count"], 8);
    assert!(perf.iter().all(|line| !line.contains(&marker)));
}

#[test]
fn perf_entry_names_preserve_short_words_and_slashes() {
    let (_, lines) = crate::perf::capture_for_test(|| {
        crate::perf::event(
            "ai",
            "fs",
            None,
            0,
            &[("ms", json!(12)), ("w", json!("ai"))],
        );
        crate::perf_event!("export_batch/item", "ui", {"ms": 13, "w": "ai", "nested": {"fs": true}});
    });
    let rows: Vec<Value> = lines
        .iter()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(rows[0]["cat"], "ai");
    assert_eq!(rows[0]["kind"], "fs");
    assert_eq!(rows[0]["ms"], 12);
    assert!(rows[0]["w"].as_str().unwrap().starts_with("<s "));
    assert_eq!(rows[1]["cat"], "export_batch/item");
    assert_eq!(rows[1]["kind"], "ui");
    assert_eq!(rows[1]["ms"], 13);
    assert!(rows[1]["w"].as_str().unwrap().starts_with("<s "));
    assert_eq!(rows[1]["nested"]["fs"], true);
}

#[test]
fn disabled_perf_macro_does_not_evaluate_arguments() {
    crate::perf::with_enabled_for_test(false, || {
        let called = std::cell::Cell::new(false);
        crate::perf_event!({ called.set(true); "input" }, "start", {"count": { called.set(true); 1 }});
        assert!(!called.get());
    });
}

#[test]
fn writer_submit_requires_safe_text() {
    let _: fn(
        crate::log_writer::Publication,
        SafeText,
        f64,
        u64,
        &'static std::panic::Location<'static>,
    ) -> bool = crate::log_writer::Publication::submit;
    let _: fn(SafeText) = egui_wgpu::atlas_diag::log_line;
}

#[test]
fn distribution_never_enables_script_markers() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let manifest = include_str!("../Cargo.toml")
        .parse::<toml_edit::DocumentMut>()
        .unwrap();
    let features = manifest["features"].as_table().unwrap();
    assert!(
        !features
            .get("default")
            .and_then(|v| v.as_array())
            .is_some_and(|a| a.iter().any(|v| v.as_str() == Some("test-script")))
    );
    let enables_marker: Vec<_> = features
        .iter()
        .filter_map(|(name, value)| {
            value
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v.as_str() == Some("mimageviewer-safe-log/test-script"))
                .then_some(name)
        })
        .collect();
    assert_eq!(enables_marker, ["test-script"]);
    let dependency = &manifest["dependencies"]["mimageviewer-safe-log"];
    assert!(
        !dependency["features"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v.as_str() == Some("test-script"))
    );
    let safe_manifest = include_str!("../crates/safe-log/Cargo.toml")
        .parse::<toml_edit::DocumentMut>()
        .unwrap();
    assert!(
        safe_manifest["features"]["default"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let mut manifests = Vec::new();
    for directory in ["crates", "tools", "vendor/egui-wgpu", "vendor/eframe"] {
        files_under(&root.join(directory), "toml", &mut manifests);
    }
    for path in manifests
        .into_iter()
        .filter(|p| p.file_name().unwrap() == "Cargo.toml")
    {
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            !text.contains("mimageviewer-safe-log/test-script"),
            "{}",
            path.display()
        );
        if text.contains("safe-log") {
            let document = text.parse::<toml_edit::DocumentMut>().unwrap();
            for section in ["dependencies", "dev-dependencies", "build-dependencies"] {
                if let Some(dependencies) = document.get(section).and_then(|item| item.as_table()) {
                    for (name, dependency) in dependencies.iter() {
                        let package = dependency
                            .get("package")
                            .and_then(|item| item.as_str())
                            .unwrap_or(name);
                        if package == "mimageviewer-safe-log" {
                            assert!(
                                !dependency
                                    .get("features")
                                    .and_then(|item| item.as_array())
                                    .is_some_and(|array| array
                                        .iter()
                                        .any(|feature| feature.as_str() == Some("test-script"))),
                                "{}",
                                path.display()
                            );
                        }
                    }
                }
            }
        }
    }
    for script in [
        include_str!("../scripts/build-release.ps1"),
        include_str!("../scripts/build-dist.ps1"),
    ] {
        for line in script
            .lines()
            .filter(|line| !line.trim_start().starts_with('#'))
        {
            assert!(!line.contains("test-script"));
            assert!(!line.contains("--all-features"));
        }
    }
}

#[cfg(feature = "test-script")]
#[test]
fn script_marker_reaches_both_capture_sinks() {
    let marker = String::from("test marker with spaces");
    let (_, normal) = crate::logger::capture_for_test(|| {
        crate::log!(
            "[test-script] {}",
            mimageviewer_safe_log::ScriptMarker::new(&marker)
        );
    });
    assert_eq!(normal, [format!("[test-script] {marker}")]);
    let (_, perf) = crate::perf::capture_for_test(|| {
        crate::perf_event!("test_script", "step", {
            "message": mimageviewer_safe_log::ScriptMarker::new(&marker),
        });
    });
    let event: Value = serde_json::from_str(&perf[0]).unwrap();
    assert_eq!(event["message"], marker.as_str());
}
