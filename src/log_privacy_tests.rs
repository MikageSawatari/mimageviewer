mod source_tokens;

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
        let relative = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let (normal, perf) =
            source_tokens::legacy_counts(&relative, &source_tokens::tokens(&source));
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

fn registered_types(source: &str) -> String {
    let implementations = regex::Regex::new(
        r"(?m)^impl[^{};]*?(?:sealed::Sealed\s+for|Known\s+for|RegisteredWord\s+for)[^{};]*\{",
    )
    .unwrap();
    let mut registrations: Vec<_> = implementations
        .find_iter(source)
        .map(|m| (m.start(), m.as_str()))
        .collect();
    let ts = source_tokens::tokens(source);
    for (i, &token) in ts.iter().enumerate() {
        if !matches!(
            token,
            "integer"
                | "float"
                | "debug_plain"
                | "display_debug_plain"
                | "sensitive"
                | "tuple"
                | "numeric_array"
        ) {
            continue;
        }
        let Some(args) = source_tokens::arguments(&ts, i) else {
            continue;
        };
        let closing = i + 3 + args.len();
        let end = if ts.get(closing + 1) == Some(&";") {
            closing + 1
        } else {
            closing
        };
        let start_byte = token.as_ptr() as usize - source.as_ptr() as usize;
        let end_byte = ts[end].as_ptr() as usize - source.as_ptr() as usize + ts[end].len();
        registrations.push((start_byte, &source[start_byte..end_byte]));
    }
    registrations.sort_by_key(|(start, _)| *start);
    registrations
        .into_iter()
        .map(|(_, text)| text.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn registration_inventory_detects_indentation_and_all_delimiters() {
    let source = r#"
        integer
            ! (u8);
        debug_plain!{Duration}
        sensitive /* comment */ ! [String, s => redact::text(s)];
        // tuple!(Ignored);
        let example = "float!(f32)";
    "#;
    let actual = registered_types(source);
    assert_eq!(
        actual,
        "integer ! (u8);\ndebug_plain!{Duration}\nsensitive /* comment */ ! [String, s => redact::text(s)];"
    );
}

#[test]
fn registered_types_and_hidden_macro_boundary_are_fixed() {
    let source = include_str!("../crates/safe-log/src/arguments.rs");
    let actual = format!(
        "{}\n{}",
        registered_types(source),
        include_str!("log_words.rs")
            .replace("\r\n", "\n")
            .trim_end()
    );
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
            path.ends_with("src/log_words.rs")
                || !source_tokens::tokens(&source)
                    .windows(2)
                    .any(|window| window == ["register_words", "!"]),
            "Review registration in {}",
            path.display()
        );
    }
}

#[test]
fn gpu_adapter_info_constructors_are_fixed() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut paths = Vec::new();
    for directory in ["src", "vendor", "crates"] {
        files_under(&root.join(directory), "rs", &mut paths);
    }
    let mut counts = BTreeMap::new();
    let mut dxgi_counts = BTreeMap::new();
    for path in paths {
        let relative = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if relative.starts_with("crates/safe-log/tests/") {
            continue;
        }
        let source = std::fs::read_to_string(&path).unwrap();
        let dxgi_count = source_tokens::tokens(&source)
            .windows(3)
            .filter(|w| *w == ["DxgiAdapterInfo", "::", "new"])
            .count();
        if dxgi_count != 0 {
            dxgi_counts.insert(relative.clone(), dxgi_count);
        }
        let count = source_tokens::tokens(&source)
            .windows(3)
            .filter(|w| *w == ["GpuAdapterInfo", "::", "new"])
            .count();
        if count != 0 {
            counts.insert(relative, count);
        }
    }
    assert_eq!(
        counts,
        BTreeMap::from([
            ("src/gpu_startup_diagnostics.rs".to_owned(), 1),
            ("src/lib.rs".to_owned(), 1),
            ("src/run_native_failure.rs".to_owned(), 2),
            ("src/video/native_presenter/overlay_gpu.rs".to_owned(), 1),
            ("src/video/native_presenter/render_core.rs".to_owned(), 1),
        ]),
        "GpuAdapterInfo::new inventory changed. 実際のアダプターから取った値だけを渡すこと"
    );
    assert_eq!(
        dxgi_counts,
        BTreeMap::from([("src/video/native_presenter/render_core.rs".to_owned(), 1),])
    );
}

#[test]
fn ffmpeg_name_constructors_are_fixed() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut counts = BTreeMap::new();
    for path in source_files() {
        let relative = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if relative.starts_with("crates/safe-log/") {
            continue;
        }
        let source = std::fs::read_to_string(path).unwrap();
        let tokens = source_tokens::tokens(&source);
        let codec = tokens
            .windows(3)
            .filter(|w| *w == ["FfmpegCodecName", "::", "from_codec"])
            .count();
        let id = tokens
            .windows(3)
            .filter(|w| *w == ["FfmpegCodecName", "::", "from_id"])
            .count();
        if codec + id > 0 {
            counts.insert(relative, (codec, id));
        }
    }
    assert_eq!(
        counts,
        BTreeMap::from([
            ("src/video/decoder.rs".to_owned(), (2, 31)),
            ("src/video/thumbnail.rs".to_owned(), (0, 1)),
            ("src/video/seek_strip_thumbs.rs".to_owned(), (0, 1)),
            ("src/video/tile_thumbnails.rs".to_owned(), (0, 1)),
        ])
    );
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
        crate::perf_event!("input", "optional", optional_key = Some(&marker), seq = 4);
        crate::perf_event!("input", "optional", optional_key = None, seq = 5);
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
    assert_eq!(rows[3]["key"], path_key(&marker).as_str());
    assert_eq!(rows[3]["seq"], 4);
    assert!(rows[4].get("key").is_none());
    assert_eq!(rows[4]["seq"], 5);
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
    let _: fn(&str, &str, Option<SafeText>, u64, SafeFields) = crate::perf::write;
}

#[test]
fn distribution_never_enables_script_markers() {
    assert!(include_str!("lib.rs").replace("\r\n", "\n").contains(
        "#[cfg(all(feature = \"test-script\", windows))]\n#[doc(hidden)]\npub mod log_names;"
    ));
    assert!(
        include_str!("../crates/safe-log/src/lib.rs")
            .replace("\r\n", "\n")
            .contains("#[cfg(feature = \"test-script\")]\n#[doc(hidden)]\npub mod test_names {")
    );

    use toml_edit::{DocumentMut, Item};
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut manifests = vec![root.join("Cargo.toml")];
    for directory in [
        "crates",
        "tools",
        "vendor/egui-wgpu",
        "vendor/eframe",
        "vendor/egui-winit",
        "vendor/egui",
        "vendor/epaint",
    ] {
        files_under(&root.join(directory), "toml", &mut manifests);
    }
    let documents: BTreeMap<_, _> = manifests
        .into_iter()
        .filter(|path| path.file_name().unwrap() == "Cargo.toml")
        .map(|path| {
            (
                path.canonicalize().unwrap(),
                std::fs::read_to_string(&path)
                    .unwrap()
                    .parse::<DocumentMut>()
                    .unwrap(),
            )
        })
        .collect();

    fn strings(item: Option<&Item>) -> Vec<&str> {
        item.and_then(Item::as_array)
            .into_iter()
            .flat_map(|array| array.iter())
            .filter_map(|v| v.as_str())
            .collect()
    }

    fn dependencies(doc: &DocumentMut) -> Vec<(&str, &Item)> {
        let mut tables = Vec::new();
        for section in ["dependencies", "build-dependencies", "dev-dependencies"] {
            if let Some(table) = doc.get(section).and_then(Item::as_table) {
                tables.push(table);
            }
            if let Some(targets) = doc.get("target").and_then(Item::as_table) {
                for (_, target) in targets.iter() {
                    if let Some(table) = target.get(section).and_then(Item::as_table) {
                        tables.push(table);
                    }
                }
            }
        }
        if let Some(table) = doc
            .get("workspace")
            .and_then(|workspace| workspace.get("dependencies"))
            .and_then(Item::as_table)
        {
            tables.push(table);
        }
        tables.into_iter().flat_map(|table| table.iter()).collect()
    }

    fn visit(
        documents: &BTreeMap<PathBuf, DocumentMut>,
        path: &Path,
        feature: &str,
        visited: &mut BTreeSet<(PathBuf, String)>,
    ) -> bool {
        if !visited.insert((path.to_owned(), feature.to_owned())) {
            return false;
        }
        let Some(doc) = documents.get(path) else {
            return false;
        };
        let package = doc
            .get("package")
            .and_then(|p| p.get("name"))
            .and_then(Item::as_str);
        if feature == "test-script"
            && matches!(package, Some("mimageviewer" | "mimageviewer-safe-log"))
        {
            return true;
        }
        let entries = strings(doc.get("features").and_then(|f| f.get(feature)));
        let deps = dependencies(doc);
        for entry in entries {
            let dep_name = entry.strip_prefix("dep:").unwrap_or(entry);
            if let Some((alias, dependency_feature)) = dep_name.split_once('/') {
                let alias = alias.trim_end_matches('?');
                for (name, dep) in deps.iter().filter(|(name, _)| *name == alias) {
                    let package = dep.get("package").and_then(Item::as_str).unwrap_or(name);
                    if package == "mimageviewer-safe-log" && dependency_feature == "test-script" {
                        return true;
                    }
                    if let Some(local) = dep.get("path").and_then(Item::as_str) {
                        let local = path
                            .parent()
                            .unwrap()
                            .join(local)
                            .join("Cargo.toml")
                            .canonicalize()
                            .unwrap();
                        if visit(documents, &local, dependency_feature, visited) {
                            return true;
                        }
                    }
                }
            } else if !entry.starts_with("dep:") && visit(documents, path, entry, visited) {
                return true;
            }
        }
        false
    }

    // Check every local dependency declaration, including target-specific tables
    // and renamed packages. Any explicit safe-log/test-script dependency feature
    // would leak through feature unification, even if not named test-script locally.
    for (path, doc) in &documents {
        for (alias, dep) in dependencies(doc) {
            let package = dep.get("package").and_then(Item::as_str).unwrap_or(alias);
            for feature in strings(dep.get("features")) {
                assert!(
                    !(package == "mimageviewer-safe-log" && feature == "test-script"),
                    "{}",
                    path.display()
                );
                if let Some(local) = dep.get("path").and_then(Item::as_str) {
                    let local = path
                        .parent()
                        .unwrap()
                        .join(local)
                        .join("Cargo.toml")
                        .canonicalize()
                        .unwrap();
                    assert!(
                        !visit(&documents, &local, feature, &mut BTreeSet::new()),
                        "{} dependency {alias}/{feature}",
                        path.display()
                    );
                }
            }
        }
        let is_main = path == &root.join("Cargo.toml").canonicalize().unwrap();
        let is_safe = doc
            .get("package")
            .and_then(|p| p.get("name"))
            .and_then(Item::as_str)
            == Some("mimageviewer-safe-log");
        if let Some(features) = doc.get("features").and_then(Item::as_table) {
            for (feature, _) in features.iter() {
                if feature == "test-script" && (is_main || is_safe) {
                    continue;
                }
                assert!(
                    !visit(&documents, path, feature, &mut BTreeSet::new()),
                    "{} feature {feature}",
                    path.display()
                );
            }
        }
    }
    let main = root.join("Cargo.toml").canonicalize().unwrap();
    for feature in ["default", "portable"] {
        assert!(!visit(&documents, &main, feature, &mut BTreeSet::new()));
    }
    assert!(
        strings(
            documents[&main]
                .get("features")
                .and_then(|f| f.get("test-script"))
        )
        .contains(&"mimageviewer-safe-log/test-script")
    );

    for script in [
        include_str!("../scripts/build-release.ps1"),
        include_str!("../scripts/build-dist.ps1"),
        include_str!("../scripts/build-portable.ps1"),
    ] {
        for line in script
            .lines()
            .filter(|line| !line.trim_start().starts_with('#'))
        {
            assert!(!line.contains("--all-features"));
        }
    }
    let release = include_str!("../scripts/build-release.ps1");
    let dist = include_str!("../scripts/build-dist.ps1");
    assert!(
        !release
            .lines()
            .filter(|line| !line.trim_start().starts_with('#'))
            .any(|line| line.contains("test-script"))
    );
    assert!(
        !dist
            .lines()
            .filter(|line| !line.trim_start().starts_with('#'))
            .any(|line| line.contains("test-script"))
    );
    assert!(
        !dist
            .lines()
            .filter(|line| !line.trim_start().starts_with('#'))
            .any(|line| line.to_ascii_lowercase().contains("smoketestscript"))
    );
    let portable = include_str!("../scripts/build-portable.ps1");
    let core_assignment = regex::Regex::new(r"(?i)\$coreFeatures\s*\+?=").unwrap();
    assert_eq!(
        portable
            .lines()
            .filter(|line| !line.trim_start().starts_with('#'))
            .filter(|line| core_assignment.is_match(line))
            .count(),
        1
    );
    assert!(portable.contains(
        "$coreFeatures = if ($SmokeTestScript) { 'portable,test-script' } else { 'portable' }"
    ));
    assert_eq!(
        portable
            .lines()
            .filter(
                |line| line.contains("& cargo build") && line.contains("--features $coreFeatures")
            )
            .count(),
        1
    );
    for line in portable
        .lines()
        .filter(|line| line.contains("& cargo") && line.contains("--features"))
    {
        assert!(
            line.contains("--features $coreFeatures")
                || line.contains("--features embedded-web-assets"),
            "{line}"
        );
    }
    let remote = documents
        .iter()
        .find(|(_, doc)| {
            doc.get("package")
                .and_then(|p| p.get("name"))
                .and_then(Item::as_str)
                == Some("mimageviewer-remote")
        })
        .unwrap()
        .0;
    assert!(!visit(
        &documents,
        remote,
        "embedded-web-assets",
        &mut BTreeSet::new()
    ));
}

#[cfg(feature = "test-script")]
#[test]
fn script_marker_reaches_both_capture_sinks() {
    let marker = String::from("test marker with spaces");
    let (_, normal) = crate::logger::capture_for_test(|| {
        crate::log!(
            "[test-script] {}",
            crate::test_script::script_log_text(&marker)
        );
    });
    assert_eq!(normal, [format!("[test-script] {marker}")]);
    let (_, perf) = crate::perf::capture_for_test(|| {
        crate::test_script::emit_perf_step(&marker);
    });
    let event: Value = serde_json::from_str(&perf[0]).unwrap();
    assert_eq!(event["message"], marker.as_str());
}
#[test]
fn content_words_are_not_passed_to_safe_logging() {
    let doc = include_str!("../docs/log-privacy-1372-content-words.md");
    let table =
        include_str!("../tests/fixtures/log-privacy-1372-content-words.tsv").replace("\r\n", "\n");
    let backticks = regex::Regex::new(r"`([A-Za-z_]\w*(?:::\w+)*)`").unwrap();
    let files = regex::Regex::new(r"`([^`]+)`").unwrap();
    let mut scope = String::new();
    let mut rows = Vec::new();
    for line in doc.lines().filter(|line| line.starts_with("| ")) {
        let columns: Vec<_> = line.trim_matches('|').split('|').map(str::trim).collect();
        if columns.len() != 3 {
            continue;
        }
        let names: Vec<_> = backticks
            .captures_iter(columns[1])
            .map(|cap| cap[1].to_owned())
            .collect();
        if names.is_empty() {
            continue;
        }
        let paths: Vec<_> = files
            .captures_iter(columns[0])
            .map(|cap| cap[1].to_owned())
            .collect();
        if !paths.is_empty() {
            scope = paths.join(",");
        }
        for name in names {
            rows.push(format!("{name}\t{scope}\t{}", columns[2]));
        }
    }
    assert_eq!(
        rows.join("\n"),
        table.trim_end(),
        "Content word inventory differs from the design companion"
    );

    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for path in source_files() {
        let relative = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let source = std::fs::read_to_string(&path).unwrap();
        let violations = content_word_uses(&relative, &source);
        assert!(violations.is_empty(), "{relative}: {violations:?}");
    }
}

fn content_word_uses(relative: &str, source: &str) -> Vec<String> {
    let rules: Vec<_> = include_str!("../tests/fixtures/log-privacy-1372-content-words.tsv")
        .lines()
        .map(|line| {
            let mut fields = line.splitn(3, '\t');
            (
                fields.next().unwrap(),
                fields.next().unwrap(),
                fields.next().unwrap(),
            )
        })
        .collect();
    let ts = source_tokens::tokens(source);
    let mut checked = Vec::new();
    for (i, &token) in ts.iter().enumerate() {
        if matches!(
            token,
            "log" | "safe_format" | "perf_event" | "perf_fields" | "perf_value"
        ) {
            if let Some(args) = source_tokens::arguments(&ts, i) {
                checked.push((token, args));
            }
        }
        if matches!(token, "event_header" | "insert") && ts.get(i + 1) == Some(&"(") {
            if let Some(args) = source_tokens::delimited(&ts, i + 1) {
                if token == "event_header" && i > 0 && matches!(ts[i - 1], "." | "::") {
                    checked.push((token, args));
                } else if token == "insert" && i > 0 && ts[i - 1] == "." {
                    checked.push((token, source_tokens::first_arguments(args, 1)));
                } else if token == "insert" && i >= 2 && ts[i - 2..i] == ["SafeFields", "::"] {
                    checked.push((token, source_tokens::first_arguments(args, 2)));
                }
            }
        }
    }
    for (opening, owner, function) in source_tokens::logging_calls(relative, &ts) {
        let args = source_tokens::delimited(&ts, opening).unwrap();
        match (owner, function) {
            ("perf", "event") => checked.push((function, source_tokens::first_arguments(args, 3))),
            ("perf", "emit_ms") => {
                checked.push((function, source_tokens::first_arguments(args, 2)))
            }
            ("perf", "write" | "safe_key") | ("logger", "write") => checked.push((function, args)),
            _ => {}
        }
    }
    let mut violations = Vec::new();
    for (entry, args) in checked {
        for &(name, scope, reason) in &rules {
            // Common methods require receiver/context clues; this lexical check cannot trace arbitrary variable origins.
            let found = if let Some((ty, method)) = name.split_once("::") {
                (ty == "TagDictionary"
                    && method == "category"
                    && args.windows(3).any(|w| w == [".", method, "("]))
                    || args.windows(3).any(|w| w == [ty, "::", method])
                    || (args.contains(&ty) && args.windows(2).any(|w| w == [".", method]))
                    || (ty == "PanoProjection"
                        && args.windows(3).any(|w| w == ["projection", ".", method]))
                    || (ty == "ImageCategory"
                        && args.windows(3).any(|w| w == ["category", ".", method]))
                    || ((relative.contains("cover_auto")
                        || relative.contains("cover_crop")
                        || relative.ends_with("thumb_loader.rs"))
                        && args.windows(3).any(|w| {
                            w[1] == "."
                                && w[2] == method
                                && match ty {
                                    "AutoCropDecline" | "TwoPanelDecline" | "PageAspectDecline" => {
                                        matches!(w[0], "decline" | "reason")
                                    }
                                    "AutoCropLayout" => w[0] == "layout",
                                    "AutoCropMethod" => w[0] == "method",
                                    "AutoCropSuccess" => w[0] == "success",
                                    "PhotoLikeReason" => w[0] == "reason",
                                    _ => false,
                                }
                        }))
                    || ((relative.contains("tagger")
                        || relative.contains("auto_tag")
                        || relative.contains("tag_dictionary"))
                        && matches!(ty, "TaggerCategory" | "AutoTagCategory")
                        && args.windows(3).any(|w| w == ["category", ".", method]))
                    || (ty == "VideoSphericalProjection"
                        && args.windows(3).any(|w| w == ["projection", ".", method]))
                    || (ty == "UnresolvedInputSafety"
                        && args.windows(3).any(|w| w == ["safety", ".", method]))
            } else if matches!(name, "description" | "short_description" | "display_name") {
                args.windows(3).any(|w| {
                    w[1] == "."
                        && w[2] == name
                        && matches!(w[0], "projection" | "exif" | "metadata")
                }) || (scope.split(',').any(|file| file == relative)
                    && args.windows(2).any(|w| w == [".", name]))
            } else {
                args.contains(&name)
            };
            if found {
                violations.push(format!("{entry} argument uses {name}: {reason}"));
            }
        }
    }
    violations
}

#[test]
fn content_word_check_covers_direct_entries_and_method_calls() {
    for (source, expected) in [
        (
            r#"crate::perf::write("fs", projection.label(), None, 0, crate::perf::empty_fields())"#,
            "PanoProjection::label",
        ),
        (
            r#"crate::log!("{}", dict.category(tag).as_str())"#,
            "TagDictionary::category",
        ),
        (
            r#"fields.insert(projection.label(), perf_value!(1))"#,
            "PanoProjection::label",
        ),
        (
            r#"fields.event_header(0.0, 0, "fs", projection.label(), None, 0)"#,
            "PanoProjection::label",
        ),
        (
            r#"(crate::perf::event)("fs", projection.label(), None, 0, &[])"#,
            "PanoProjection::label",
        ),
        (
            r#"crate::perf::event("fs", "ready", Some(projection.label()), 0, &[])"#,
            "PanoProjection::label",
        ),
    ] {
        let violations = content_word_uses("src/example.rs", source);
        assert!(
            violations
                .iter()
                .any(|violation| violation.contains(expected)),
            "{source}: {violations:?}"
        );
    }
    assert!(content_word_uses("src/example.rs",
        r#"crate::perf::event("fs", "ready", None, 0, &[("classification", projection.label().into())])"#
    ).is_empty());
    assert!(content_word_uses("src/example.rs", r#"crate::log!("{}", button.label())"#).is_empty());
    assert!(
        content_word_uses(
            "src/example.rs",
            r#"crate::perf::event(self.category, event, None, 0, &[])"#
        )
        .is_empty()
    );
}

#[test]
fn legacy_normal_entry_does_not_receive_already_safe_text() {
    for path in source_files() {
        let source = std::fs::read_to_string(&path).unwrap();
        let ts = source_tokens::tokens(&source);
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let relative = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        for (i, owner) in source_tokens::legacy_calls(&relative, &ts) {
            if owner != "logger" {
                continue;
            }
            let args = source_tokens::delimited(&ts, i).unwrap();
            assert!(
                !args.windows(2).any(|w| w == ["safe_format", "!"])
                    && !args.iter().any(|arg| matches!(
                        *arg,
                        "safe_log_detail"
                            | "script_log_text"
                            | "complete_line"
                            | "suspect_line"
                            | "saved_pdf_completion_not_received_message"
                            | "target_log"
                            | "video_upscale_task_window_observation"
                    )),
                "{}: already-safe text must use the typed sink",
                path.display()
            );
        }
    }
}

#[cfg(not(feature = "test-script"))]
#[test]
fn script_markers_are_redacted_without_feature() {
    let marker = "script marker with spaces";
    assert!(
        crate::test_script::script_log_text(marker)
            .as_str()
            .starts_with("<s ")
    );
    let (_, perf) = crate::perf::capture_for_test(|| crate::test_script::emit_perf_step(marker));
    let event: Value = serde_json::from_str(&perf[0]).unwrap();
    assert!(event["message"].as_str().unwrap().starts_with("<s "));
}

#[test]
fn remote_http_error_words_are_registered() {
    let http = include_str!("../crates/remote-web/src/http.rs");
    let production = http
        .split_once("mod tests {")
        .map_or(http, |(body, _)| body);
    let schema = include_str!("../crates/remote-web/src/log_schema.rs");
    let words: BTreeSet<_> = schema
        .split_once("const WORDS: &str = \"")
        .unwrap()
        .1
        .split_once("\";")
        .unwrap()
        .0
        .split_ascii_whitespace()
        .collect();
    let mut codes = BTreeSet::new();
    // JSON literals, response tuples (including non-literal statuses), error
    // enum mappings and conditional code branches all occur in http.rs.
    let literals = regex::Regex::new(
        r#"(?:\(\s*(?:[45][0-9]{2}|status|session_http_status\([^)]*\))\s*,\s*|"(?:error|error_code)"\s*:\s*|ErrorCode::\w+\s*=>\s*)"([a-z][a-z0-9_]*)""#,
    ).unwrap();
    codes.extend(
        literals
            .captures_iter(production)
            .map(|capture| capture.get(1).unwrap().as_str().to_owned()),
    );
    let conditional = regex::Regex::new(r#"\{\s*"([a-z][a-z0-9_]*)"\s*\}"#).unwrap();
    for function in production.split("\nfn ") {
        let name = function.split('(').next().unwrap_or("");
        if name.ends_with("error_response") {
            codes.extend(
                conditional
                    .captures_iter(function)
                    .map(|capture| capture.get(1).unwrap().as_str().to_owned()),
            );
        }
    }
    // Persistent collection responses lower-case the Debug name of this enum.
    let ipc = include_str!("../crates/remote-ipc/src/lib.rs");
    let variants = ipc
        .split_once("pub enum PersistentCollectionErrorCode {")
        .unwrap()
        .1
        .split_once('}')
        .unwrap()
        .0;
    codes.extend(
        variants
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_ascii_lowercase),
    );
    assert!(codes.contains("ipc_response_type_mismatch"));
    for code in codes {
        assert!(
            words.contains(code.as_str()),
            "HTTP error word missing: {code}"
        );
    }
}

fn test_module_ranges(source: &str) -> Vec<std::ops::Range<usize>> {
    let tokens = source_tokens::tokens(source);
    let base = source.as_ptr() as usize;
    tokens
        .windows(10)
        .enumerate()
        .filter_map(|(i, window)| {
            if window[..8] != ["#", "[", "cfg", "(", "test", ")", "]", "mod"] || window[9] != "{" {
                return None;
            }
            let opening = i + 9;
            let body = source_tokens::delimited(&tokens, opening)?;
            let closing = tokens[opening + body.len() + 1];
            Some(
                (tokens[opening].as_ptr() as usize - base)
                    ..(closing.as_ptr() as usize - base + closing.len()),
            )
        })
        .collect()
}

#[test]
fn direct_log_file_inventory_excludes_test_module_fixtures() {
    let source = r#"
        #[cfg(test)]
        mod fixture_tests { fn write() { logs.join("fixture.log"); } }
        fn production() { logs.join("production.log"); }
    "#;
    let ranges = test_module_ranges(source);
    assert!(
        ranges
            .iter()
            .any(|range| range.contains(&source.find("fixture.log").unwrap()))
    );
    assert!(
        !ranges
            .iter()
            .any(|range| range.contains(&source.find("production.log").unwrap()))
    );
}

#[test]
fn direct_log_file_names_are_fixed() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let join = regex::Regex::new(
        r#"(?:logs_dir\(\)|log_dir|logs)\s*\.join\(\s*"([^"]+\.(?:log(?:\.\d+|\.bak\d*)?|jsonl))""#,
    )
    .unwrap();
    let unversioned = regex::Regex::new(r#"get\(\)\s*\.join\(\s*"(logs/[^"]+)""#).unwrap();
    let script_output =
        regex::Regex::new(r"crate::data_dir::stack_script_output_path\(\)").unwrap();
    let workers = regex::Regex::new(r#"init_for_worker\(\s*"([^"]+)""#).unwrap();
    let mut paths = BTreeSet::new();
    let mut kinds = BTreeSet::new();
    let mut script_output_sites = Vec::new();
    for path in source_files() {
        let relative = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if !(relative.starts_with("src/")
            || relative.starts_with("crates/musicvideo-editor/src/")
            || relative.starts_with("crates/launcher/src/")
            || relative.starts_with("crates/startup-diagnostics/src/"))
        {
            continue;
        }
        if relative.ends_with("/tests.rs")
            || relative.ends_with("_tests.rs")
            || relative.contains("/tests/")
        {
            continue;
        }
        let source = std::fs::read_to_string(path).unwrap();
        if !join.is_match(&source)
            && !workers.is_match(&source)
            && !unversioned.is_match(&source)
            && !script_output.is_match(&source)
        {
            continue;
        }
        let tests = test_module_ranges(&source);
        for (pattern, names) in [(&join, &mut paths), (&workers, &mut kinds)] {
            for capture in pattern.captures_iter(&source) {
                let name = capture.get(1).unwrap();
                if !tests.iter().any(|range| range.contains(&name.start())) {
                    names.insert(name.as_str().to_owned());
                }
            }
        }
        for capture in unversioned.captures_iter(&source) {
            let name = capture.get(1).unwrap();
            if !tests.iter().any(|range| range.contains(&name.start())) {
                paths.insert(name.as_str().to_owned());
            }
        }
        for site in script_output.find_iter(&source) {
            if !tests.iter().any(|range| range.contains(&site.start())) {
                script_output_sites.push(relative.clone());
            }
        }
    }
    assert_eq!(
        paths,
        [
            // 利用者の print/debug 専用。名前を含めてよいが診断 ZIP には入れない。
            "logs/script-output/stack-script.txt",
            "musicvideo-panic.log",
            "musicvideo.log",
            "musicvideo.log.1",
            "native-exception.log",
            "native-exception.log.bak",
            "panic.log",
            "perf_events.jsonl",
            "settings.log"
        ]
        .map(str::to_owned)
        .into_iter()
        .collect::<BTreeSet<_>>()
    );
    assert_eq!(script_output_sites, ["src/filename_stack_script/output.rs"]);
    assert_eq!(
        kinds,
        ["browser-view", "miv-sound-migration-probe", "trt-worker"]
            .map(str::to_owned)
            .into_iter()
            .collect::<BTreeSet<_>>()
    );
    assert!(include_str!("logger.rs").contains(r#"init_inner("mimageviewer.log","#));
    assert!(include_str!("perf.rs").contains(r#"format!("perf_events.{generation}.jsonl")"#));
    assert!(
        include_str!("startup_windows_diag.rs").contains(r#"path.join("startup-windows.log")"#)
    );
    assert!(
        include_str!("remote_ipc/service.rs")
            .contains(r#"const LOG_FILE_NAME: &str = "remote-web-log-v2.jsonl""#)
    );
    assert!(
        include_str!("../crates/startup-diagnostics/src/output.rs")
            .contains("{:016x}-{role}-{}.jsonl")
    );
}

#[test]
fn versioned_log_routes_write_redacted_files() {
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "log_privacy_tests::versioned_log_routes_child",
            "--ignored",
            "--nocapture",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

pub(crate) fn without_text_numbers(text: &str) -> String {
    let tokens = regex::Regex::new(r"<(?:s [0-9a-f]{16} n[0-9]+|p [0-9a-f]{16}/[0-9a-f]{16}\.[a-z0-9]+ d[0-9]+ n[0-9]+ f[0-9]+)(?: [a-z0-9]+)*>").unwrap();
    let text = tokens.replace_all(text, "");
    let hashes = regex::Regex::new(r"\bh[0-9a-f]{16}\b").unwrap();
    let text = hashes.replace_all(&text, "");
    let guids =
        regex::Regex::new(r"(?i)\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b")
            .unwrap();
    guids.replace_all(&text, "").into_owned()
}

#[test]
fn worker_log_routes_write_redacted_files() {
    for kind in ["trt-worker", "browser-view", "miv-sound-migration-probe"] {
        let directory = tempfile::tempdir().unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "log_privacy_tests::worker_log_route_child",
                "--ignored",
            ])
            .env("MIV_PRIVACY_WORKER_KIND", kind)
            .env("MIV_PRIVACY_WORKER_ROOT", directory.path())
            .status()
            .unwrap();
        assert!(status.success());
        let text =
            std::fs::read_to_string(directory.path().join("logs/v2").join(format!("{kind}.log")))
                .unwrap();
        assert!(text.contains("worker fixture path=<p "));
        let plain = without_text_numbers(&text);
        for marker in ["日本語", "空白", "🙂", "\u{202e}", "2024.jpg", "cafe"] {
            assert!(!plain.contains(marker));
        }
        assert!(!directory.path().join("logs/v2/mimageviewer.log").exists());
    }
}

#[test]
#[ignore = "isolated worker log route, launched by the parent test"]
fn worker_log_route_child() {
    let kind = std::env::var("MIV_PRIVACY_WORKER_KIND").unwrap();
    assert!(matches!(
        kind.as_str(),
        "trt-worker" | "browser-view" | "miv-sound-migration-probe"
    ));
    let root = std::path::PathBuf::from(std::env::var_os("MIV_PRIVACY_WORKER_ROOT").unwrap());
    crate::data_dir::set_test_override(Some(root.clone()));
    crate::logger::init_for_worker(&kind);
    let path = root.join("日本語 空白🙂\u{202e}2024.jpg cafe");
    crate::log!("worker fixture path={path}");
    assert!(crate::log_writer::shutdown_until(
        std::time::Instant::now() + std::time::Duration::from_secs(10)
    ));
}

pub(crate) fn content_stage<T>(worker: &'static str, run: impl FnOnce() -> T) -> T {
    crate::log!("privacy content begin {worker}");
    crate::perf_event!("privacy", "content_begin", {"worker": worker});
    let result = run();
    crate::perf_event!("privacy", "content_end", {"worker": worker});
    crate::log!("privacy content end {worker}");
    result
}

#[test]
#[ignore = "isolated real writer and disposable image/tag fixtures"]
fn versioned_log_routes_child() {
    use std::io::Write;
    use std::sync::{Arc, atomic::AtomicBool};
    #[cfg(feature = "test-script")]
    let _key = mimageviewer_safe_log::test_key::scope();

    let temp = tempfile::tempdir().unwrap();
    let marker = "日本語 空白🙂\u{202e}2024.jpg cafe";
    let data = temp.path().join(marker);
    std::fs::create_dir_all(data.join("logs")).unwrap();
    crate::data_dir::set_test_override(Some(data.clone()));
    let logs = crate::data_dir::logs_dir();
    assert_eq!(logs, data.join("logs/v2"));
    let old = data.join("logs/mimageviewer.log");
    std::fs::write(&old, marker).unwrap();
    let writer = crate::log_writer::test_support::writer(&logs, 8192, 8 * 1024 * 1024);
    crate::log_writer::test_support::install_global(&writer);

    struct Reentrant<'a>(&'a std::cell::Cell<u32>);
    impl std::fmt::Display for Reentrant<'_> {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            self.0.set(self.0.get() + 1);
            crate::log!("privacy reentrant inner");
            f.write_str("日本語 空白🙂\u{202e}2024.jpg cafe")
        }
    }
    let displays = std::cell::Cell::new(0);
    crate::log!("privacy reentrant outer {}", Reentrant(&displays));
    assert_eq!(displays.get(), 1);
    let calls = std::cell::Cell::new(0);
    crate::perf_event!("privacy", "single_evaluation", {"count": { calls.set(calls.get() + 1); calls.get() }});
    assert_eq!(calls.get(), 1);

    let png_path = data.join(format!("{marker}.png"));
    let archive_path = data.join(format!("{marker}.zip"));
    let entry_name = format!("{marker}/{marker}.png");
    fn png_image(prompt: &str, novel: bool) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, 7, 5);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        if novel {
            encoder
                .add_text_chunk("Software".into(), "NovelAI".into())
                .unwrap();
            encoder
                .add_itxt_chunk("Description".into(), prompt.to_owned())
                .unwrap();
            encoder
                .add_itxt_chunk(
                    "Comment".into(),
                    json!({"prompt":prompt,"steps":25,"seed":42}).to_string(),
                )
                .unwrap();
        } else {
            encoder
                .add_text_chunk("Software".into(), "A1111/Forge".into())
                .unwrap();
            encoder.add_itxt_chunk("parameters".into(), format!("{prompt}\nNegative prompt: none\nSteps: 25, Sampler: Euler, CFG scale: 7, Seed: 42, Size: 7x5")).unwrap();
        }
        encoder
            .add_itxt_chunk("Title".into(), prompt.to_owned())
            .unwrap();
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&[0; 7 * 5 * 3])
            .unwrap();
        bytes
    }
    let pixels = png_image(marker, false);
    std::fs::write(&png_path, &pixels).unwrap();
    {
        let mut archive = zip::ZipWriter::new(std::fs::File::create(&archive_path).unwrap());
        archive
            .start_file(&entry_name, zip::write::SimpleFileOptions::default())
            .unwrap();
        archive.write_all(&pixels).unwrap();
        archive.finish().unwrap();
    }
    let scan = crate::app::folder_scan::scan_directory(&data);
    assert!(scan.all_media.iter().any(|entry| entry.path == png_path));
    let (entry, content) = crate::zip_loader::read_first_image_bytes(&archive_path).unwrap();
    assert_eq!(entry, entry_name);
    assert_eq!(content, pixels);
    let cancelled = Arc::new(AtomicBool::new(true));
    assert!(
        crate::zip_loader::read_first_image_bytes_cancellable(&archive_path, &cancelled).is_err()
    );
    assert!(crate::zip_loader::read_entry_bytes(&archive_path, "missing.png").is_err());

    let tag_path = data.join("tags.db");
    let mut tags = crate::tags_db::TagsDb::open_at(&tag_path).unwrap();
    // A recent backup keeps this fixture synchronous.
    std::fs::write(data.join("tags.db.bak1"), b"fixture").unwrap();
    let tag = "日本語🙂2024.jpgcafe";
    let key = png_path.to_string_lossy();
    tags.set_item_tags(&key, [tag], crate::tags_db::source::EDIT)
        .unwrap();
    assert!(
        tags.get_item_tags(&key)
            .iter()
            .any(|item| item.tag.contains("日本語"))
    );
    tags.apply_item_tag_delta(&key, &[tag.to_owned()], false)
        .unwrap();
    assert!(tags.get_item_tags(&key).is_empty());
    drop(tags);

    crate::app::tests::privacy_app_navigation_and_tag_undo(&data, &png_path, tag);
    // The App fixture owns its own disposable data-dir lease.
    crate::data_dir::set_test_override(Some(data.clone()));
    let external_source = data.join(format!("{marker}.mp4"));
    std::fs::write(&external_source, b"fixture media; no decoding").unwrap();
    crate::external_tool::privacy_fixture(&data, &external_source, marker);

    let other = "別文字 別名🙃\u{202e}2035.jpg babe";
    assert_eq!(marker.chars().count(), other.chars().count());
    assert_eq!(marker.len(), other.len());
    for (text, novel, tool) in [
        (marker, false, "A1111/Forge"),
        (other, false, "A1111/Forge"),
        (other, true, "NovelAI"),
    ] {
        std::fs::write(&png_path, png_image(text, novel)).unwrap();
        crate::log!("privacy metadata begin");
        crate::perf_event!("privacy", "metadata_begin");
        crate::child_stderr::ChildStderr::drain(text.as_bytes(), "vlm");
        let metadata = crate::png_metadata::extract_metadata(&png_path).unwrap();
        assert_eq!(crate::png_metadata::ai_tool_name(&metadata), Some(tool));
        assert!(crate::png_metadata::build_searchable_text(&metadata).contains(text));
        let decoded = crate::image_decode::decode(
            crate::image_decode::Source::Path(&png_path),
            crate::avif_decoder::Workload::Background,
            false,
            None,
        )
        .unwrap();
        assert_eq!((decoded.image.width(), decoded.image.height()), (7, 5));
        crate::log!("privacy metadata end");
        crate::perf_event!("privacy", "metadata_end");
    }
    for (i, text) in [marker, other].into_iter().enumerate() {
        let fixture = data.join(format!("content-fixture-{i}"));
        std::fs::create_dir_all(&fixture).unwrap();
        crate::ai::auto_tag_job_worker::privacy_fixture(&fixture, &png_path, text);
        crate::ai::caption_job_worker::privacy_fixture(&fixture, &png_path, text);
        // The transcript saver only needs the actual source signature; no ASR process is launched.
        let audio = data.join("synthetic.wav");
        crate::ai::transcript_job_worker::privacy_fixture(&fixture, &audio, text);
        crate::tag_view::privacy_search_fixture(&fixture, &png_path, text);
    }
    let stack_member = crate::filename_stack::StackMember {
        path: "stack-output-print-private.jpg".into(),
        mtime: 0,
        size: None,
        sort_meta: crate::settings::ListingSortMetadata::new(0, None),
        is_video: false,
    };
    let stack_source = r#"fn group(files) {
        print(files[0].name);
        debug("stack-output-debug-private.jpg");
        for i in 0..30 { print(i); }
        ["same"]
    }"#;
    let grouping = crate::filename_stack_script::group_keys(&[stack_member], stack_source).unwrap();
    assert_eq!(grouping.keys, ["same"]);
    let output = std::fs::read_to_string(data.join("logs/script-output/stack-script.txt")).unwrap();
    assert!(output.contains("print: stack-output-print-private.jpg\n"));
    assert!(output.contains("stack-output-debug-private.jpg"));
    assert!(output.ends_with("21 行目以降は省略しました\n"));
    assert_eq!(output.lines().count(), 22);
    // Verify the typed writer produces a real path token too.
    crate::log!("privacy fixture path={png_path}");
    crate::settings_db::log_diag(&crate::safe_format!("privacy fixture path={png_path}"));
    let previous_hook = std::panic::take_hook();
    crate::install_panic_log_hook();
    let result = std::panic::catch_unwind(|| panic!("{marker}"));
    std::panic::set_hook(previous_hook);
    assert!(result.is_err());
    assert!(writer.shutdown());
    assert_eq!(std::fs::read_to_string(&old).unwrap(), marker);
    let new_before_old_run = std::fs::read(logs.join("mimageviewer.log")).unwrap();
    std::fs::OpenOptions::new()
        .append(true)
        .open(&old)
        .unwrap()
        .write_all(b"old run")
        .unwrap();
    assert_eq!(
        std::fs::read(logs.join("mimageviewer.log")).unwrap(),
        new_before_old_run
    );

    let normal = std::fs::read_to_string(logs.join("mimageviewer.log")).unwrap();
    for fragment in [
        "stack-output-print-private.jpg",
        "stack-output-debug-private.jpg",
        "stack script print",
        "stack script debug",
        "21 行目以降は省略しました",
    ] {
        assert!(
            !normal.contains(fragment),
            "script output leaked: {fragment}"
        );
    }
    let perf = std::fs::read_to_string(logs.join("perf_events.jsonl")).unwrap();
    let settings = std::fs::read_to_string(logs.join("settings.log")).unwrap();
    let panic = std::fs::read_to_string(logs.join("panic.log")).unwrap();
    assert!(panic.contains("rust-panic"));
    let reentrant: Vec<_> = normal
        .lines()
        .filter(|line| line.contains("privacy reentrant "))
        .collect();
    assert_eq!(reentrant.len(), 2);
    assert!(reentrant[0].ends_with("privacy reentrant inner"));
    assert!(reentrant[1].contains("privacy reentrant outer <v n"));
    let evaluations = perf
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row["cat"] == "privacy" && row["kind"] == "single_evaluation")
        .collect::<Vec<_>>();
    assert_eq!(evaluations.len(), 1);
    assert_eq!(evaluations[0]["count"], 1);
    let tokens = regex::Regex::new(r"<(?:s [0-9a-f]{16} n[0-9]+|p [0-9a-f]{16}/[0-9a-f]{16}\.[a-z0-9]+ d[0-9]+ n[0-9]+ f[0-9]+)(?: [a-z0-9]+)*>").unwrap();
    assert!(tokens.is_match(&normal) && tokens.is_match(&settings));
    for content in [&normal, &perf, &settings, &panic] {
        let without_numbers = without_text_numbers(content);
        for fragment in [
            "日本語",
            "空白",
            "🙂",
            "\u{202e}",
            "2024.jpg",
            "cafe",
            "別文字",
            "別名",
            "🙃",
            "2035.jpg",
            "babe",
        ] {
            assert!(
                !without_numbers.contains(fragment),
                "marker leaked: {fragment}"
            );
        }
    }
    // The App fixture's database backup and the log writer's slow-I/O notes run
    // on their own threads. Their rows were checked above and depend on timing,
    // so they may land inside any section compared below.
    let without_timed_rows = |text: &str, sources: [&str; 2]| -> String {
        text.lines()
            .filter(|line| !sources.iter().any(|source| line.contains(source)))
            .map(|line| format!("{line}\n"))
            .collect()
    };
    let normal = without_timed_rows(&normal, ["] db_backup: ", "] [async-log] "]);
    let perf = without_timed_rows(&perf, [r#""cat":"db_backup""#, r#""cat":"log""#]);
    let mut normal_sections = Vec::new();
    let mut section = None;
    for line in normal.lines() {
        let message = line.split_once("] ").map_or(line, |(_, message)| message);
        if message == "privacy metadata begin" {
            section = Some(vec![message.to_owned()]);
        } else if let Some(lines) = section.as_mut() {
            lines.push(message.to_owned());
            if message == "privacy metadata end" {
                normal_sections.push(section.take().unwrap());
            }
        }
    }
    assert_eq!(normal_sections.len(), 3);
    assert_eq!(normal_sections[0], normal_sections[1]);
    assert_eq!(normal_sections[1], normal_sections[2]);

    let mut perf_sections = Vec::new();
    let mut section = None;
    for line in perf.lines() {
        let mut row: Value = serde_json::from_str(line).unwrap();
        let begin = row["cat"] == "privacy" && row["kind"] == "metadata_begin";
        let end = row["cat"] == "privacy" && row["kind"] == "metadata_end";
        if let Some(object) = row.as_object_mut() {
            object.remove("t");
            object.remove("ms");
        }
        if begin {
            section = Some(vec![row]);
        } else if let Some(rows) = section.as_mut() {
            rows.push(row);
            if end {
                perf_sections.push(section.take().unwrap());
            }
        }
    }
    assert_eq!(perf_sections.len(), 3);
    assert_eq!(perf_sections[0], perf_sections[1]);
    assert_eq!(perf_sections[1], perf_sections[2]);

    for worker in ["auto_tag", "caption", "transcript", "tag_view"] {
        let mut sections = Vec::new();
        let mut current = None;
        for line in perf.lines() {
            let mut row: Value = serde_json::from_str(line).unwrap();
            if row["cat"] == "privacy" && row["worker"] == worker {
                if row["kind"] == "content_begin" {
                    current = Some(Vec::new());
                }
                if row["kind"] == "content_end" {
                    sections.push(current.take().unwrap());
                }
            } else if let Some(rows) = current.as_mut() {
                row.as_object_mut().unwrap().retain(|name, _| {
                    name != "t" && name != "tid" && name != "ms" && !name.ends_with("_ms")
                });
                rows.push(row);
            }
        }
        assert_eq!(sections.len(), 2, "{worker}");
        assert!(
            sections[0].iter().any(|row| row["cat"] == worker),
            "{worker} did not emit performance records"
        );
        assert_eq!(sections[0], sections[1], "{worker}");
        let begin = format!("privacy content begin {worker}");
        let end = format!("privacy content end {worker}");
        let mut sections = Vec::new();
        let mut current = None;
        for line in normal.lines() {
            let message = line.split_once("] ").map_or(line, |(_, message)| message);
            if message == begin {
                current = Some(Vec::new());
            } else if message == end {
                sections.push(current.take().unwrap());
            } else if let Some(rows) = current.as_mut() {
                rows.push(message);
            }
        }
        assert_eq!(sections.len(), 2, "{worker}");
        assert_eq!(sections[0], sections[1], "{worker}");
    }
}
