//! ORT の生成口と telemetry 設定の接続を検査する。DLL や GPU は使用しない。
//! diagnostic_entry_tests と同じ、空白を除いたソース契約とその改変検査を使う。
use std::collections::BTreeMap;
use std::path::Path;

type Sources = BTreeMap<String, String>;

fn compact(source: &str) -> String {
    source
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .flat_map(str::split_whitespace)
        .collect()
}

fn record_source(root: &Path, path: &Path, sources: &mut Sources) {
    if path.extension().is_none_or(|extension| extension != "rs")
        || path.file_name().unwrap() == "ort_environment_policy_tests.rs"
    {
        return;
    }
    let source = compact(&std::fs::read_to_string(path).expect("read application Rust source"));
    if [
        "ort::init",
        "EnvironmentBuilder",
        "Environment::builder(",
        "build_ort_environment(",
    ]
    .iter()
    .any(|needle| source.contains(needle))
    {
        let relative = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        sources.insert(relative, source);
    }
}

fn collect_sources(root: &Path, directory: &Path, sources: &mut Sources) {
    for entry in std::fs::read_dir(directory).expect("read application source directory") {
        let entry = entry.unwrap();
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            if !["target", "build", "vendor", ".git", "node_modules"]
                .iter()
                .any(|name| entry.file_name() == *name)
            {
                collect_sources(root, &entry.path(), sources);
            }
        } else if kind.is_file() {
            // file_type で link を除外し、別ツリーへは入らない。
            record_source(root, &entry.path(), sources);
        }
    }
}

fn application_sources() -> Sources {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut sources = Sources::new();
    for directory in ["src", "crates", "tests", "examples"] {
        collect_sources(root, &root.join(directory), &mut sources);
    }
    record_source(root, &root.join("build.rs"), &mut sources);
    sources
}

fn environment_contract(sources: &Sources) -> Result<(), &'static str> {
    // init_from / 共通生成口の参照数。runtime の後者には定義 1 件を含む。
    // runtime の init_from 5 件中 2 件は読み込み失敗テストで、environment は作らない。
    let inventory = [
        ("src/ai/runtime.rs", 5, 4),
        ("src/ai/directml.rs", 2, 2),
        ("src/ai/ort_logging.rs", 1, 1),
        ("src/ai/upscale/model_lease_tests.rs", 1, 1),
        ("src/ai/upscale/mangajanai_cpu_tests.rs", 1, 1),
    ];
    if sources.len() != inventory.len() {
        return Err("ORT environment entry inventory changed; review telemetry policy");
    }
    for (path, loads, shared_builds) in inventory {
        let source = sources.get(path).ok_or("ORT environment entry missing")?;
        if source.matches("ort::init_from(").count() != loads
            || source.matches("build_ort_environment(").count() != shared_builds
            || source.contains("ort::init(")
            || source.contains("Environment::builder(")
        {
            return Err("ORT environment creation bypasses the shared entry or changed inventory");
        }
        let is_runtime = path == "src/ai/runtime.rs";
        if source.matches("EnvironmentBuilder").count() != usize::from(is_runtime)
            || source.matches("with_telemetry(").count() != usize::from(is_runtime)
        {
            return Err("ORT builder type and telemetry policy must remain in the shared entry");
        }
    }
    let runtime = &sources["src/ai/runtime.rs"];
    let builder = runtime
        .split_once("pub(super)fnbuild_ort_environment(")
        .and_then(|(_, tail)| tail.split_once("pubconstTRT_BUILDER_OPT_LEVEL:"))
        .map(|(builder, _)| builder)
        .ok_or("shared ORT environment builder missing")?;
    if !builder.contains("letenvironment=builder.with_telemetry(false).build()?;")
        || builder.matches(".build(").count() != 1
    {
        return Err("shared ORT environment build must explicitly disable telemetry");
    }
    Ok(())
}

#[test]
fn all_ort_environments_disable_telemetry_through_shared_builder() {
    let sources = application_sources();
    assert_eq!(
        environment_contract(&sources),
        Ok(()),
        "ORT entries: {:?}",
        sources.keys()
    );
}

#[test]
fn ort_telemetry_guard_rejects_opt_in_and_bypassed_builders() {
    let sources = application_sources();
    assert_eq!(environment_contract(&sources), Ok(()));
    for (old, new) in [
        (".with_telemetry(false)", ".with_telemetry(true)"),
        (".with_telemetry(false)", ""),
        ("build_ort_environment(env_builder)", "env_builder.build()"),
    ] {
        let mut changed = sources.clone();
        let runtime = changed.get_mut("src/ai/runtime.rs").unwrap();
        assert!(runtime.contains(old), "mutation target disappeared: {old}");
        *runtime = runtime.replacen(old, new, 1);
        assert!(
            environment_contract(&changed).is_err(),
            "accepted mutation: {old}"
        );
    }
    for path in sources
        .keys()
        .filter(|path| path.as_str() != "src/ai/runtime.rs")
    {
        let mut changed = sources.clone();
        let consumer = changed.get_mut(path).unwrap();
        *consumer = consumer.replacen("build_ort_environment(", "unchecked_environment_build(", 1);
        assert!(
            environment_contract(&changed).is_err(),
            "accepted bypass: {path}"
        );
    }
    let mut added = sources;
    added.insert(
        "src/bin/unchecked_ort.rs".into(),
        "ort::init().build()".into(),
    );
    assert!(environment_contract(&added).is_err());
}

#[test]
fn python_ort_evaluation_disables_telemetry_before_sessions() {
    let source = compact(include_str!("../../scripts/autotag-eval/run_tagger.py"));
    assert_eq!(source.matches("ort.InferenceSession(").count(), 1);
    assert_eq!(source.matches("ort.disable_telemetry_events()").count(), 1);
    let before_session = source.split_once("ort.InferenceSession(").unwrap().0;
    assert!(before_session.contains("defmain()->int:ort.disable_telemetry_events()"));
    assert!(!source.contains("ort.enable_telemetry_events("));
}
