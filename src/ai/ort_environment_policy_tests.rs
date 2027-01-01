//! ORT の生成口と telemetry 設定の接続を検査する。DLL や GPU は使用しない。
//! diagnostic_entry_tests と同じ、空白を除いたソース契約とその改変検査を使う。
use std::collections::BTreeMap;
use std::path::Path;

type Sources = BTreeMap<String, String>;
const LAB_ENTRY: &str = "tools/local_adjust_lab/src/main.rs";

fn compact(source: &str) -> String {
    source
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .flat_map(str::split_whitespace)
        .collect()
}

fn compact_python(source: &str) -> String {
    source
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .flat_map(str::split_whitespace)
        .collect()
}

fn record_source(root: &Path, path: &Path, rust: &mut Sources, python: &mut Sources) {
    let Some(extension) = path.extension() else {
        return;
    };
    if path.file_name().unwrap() == "ort_environment_policy_tests.rs" {
        return;
    }
    let (sources, needles, source): (&mut Sources, &[&str], String) = if extension == "rs" {
        (
            rust,
            &[
                "ort::init",
                "EnvironmentBuilder",
                "Environment::builder(",
                "build_ort_environment(",
            ],
            compact(&std::fs::read_to_string(path).expect("read application Rust source")),
        )
    } else if extension == "py" {
        (
            python,
            &["onnxruntime", "InferenceSession("],
            compact_python(&std::fs::read_to_string(path).expect("read application Python source")),
        )
    } else {
        return;
    };
    if needles.iter().any(|needle| source.contains(*needle)) {
        let relative = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        sources.insert(relative, source);
    }
}

fn collect_sources(root: &Path, directory: &Path, rust: &mut Sources, python: &mut Sources) {
    // worktree の .git file / checkout の .git directory のどちらも境界にする。
    // 走査対象自身の .git は許可し、別 checkout 内のソースや生成物へは入らない。
    if directory != root && directory.join(".git").exists() {
        return;
    }
    for entry in std::fs::read_dir(directory).expect("read application source directory") {
        let entry = entry.unwrap();
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            let name = entry.file_name();
            // .gitignore の /target-*/ と同じ、root 直下の別 Cargo 出力先。
            let root_target = directory == root && name.to_string_lossy().starts_with("target-");
            if !root_target
                && ![
                    "target",
                    "build",
                    "vendor",
                    ".git",
                    "node_modules",
                    ".venv",
                    "venv",
                    "__pycache__",
                    ".pytest_cache",
                    "dist",
                    "generated",
                    "_build",
                    "out",
                    "outputs",
                ]
                .iter()
                .any(|excluded| name == *excluded)
            {
                collect_sources(root, &entry.path(), rust, python);
            }
        } else if kind.is_file() {
            // file_type で link を除外し、別ツリーへは入らない。
            record_source(root, &entry.path(), rust, python);
        }
    }
}

fn application_sources() -> (Sources, Sources) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut rust = Sources::new();
    let mut python = Sources::new();
    // workspace の tools member、新しい source root、root 直下のスクリプトも対象。
    collect_sources(root, root, &mut rust, &mut python);
    (rust, python)
}

#[test]
fn source_scan_ignores_nested_checkouts_but_keeps_own_root() {
    for git_is_directory in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        // root 自身にも marker を置き、root まで除外する退行を検出する。
        let nested = root.join("arbitrary-location/another-checkout");
        std::fs::create_dir_all(nested.join("src")).unwrap();
        for checkout in [root, nested.as_path()] {
            let marker = checkout.join(".git");
            if git_is_directory {
                std::fs::create_dir(marker).unwrap();
            } else {
                std::fs::write(marker, "gitdir: external-git-metadata\n").unwrap();
            }
        }
        for directory in [root.to_path_buf(), nested.join("src")] {
            std::fs::write(directory.join("candidate.rs"), "ort::init();").unwrap();
            std::fs::write(
                directory.join("candidate.py"),
                "import onnxruntime as ort\n",
            )
            .unwrap();
        }
        let scan = || {
            let (mut rust, mut python) = (Sources::new(), Sources::new());
            collect_sources(root, root, &mut rust, &mut python);
            (rust, python)
        };
        let (rust, python) = scan();
        assert_eq!(rust.len(), 1);
        assert_eq!(python.len(), 1);
        assert!(rust.contains_key("candidate.rs"));
        assert!(python.contains_key("candidate.py"));

        // marker 以外は同じ普通のディレクトリなら、名前によらず走査を継続する。
        if git_is_directory {
            std::fs::remove_dir(nested.join(".git")).unwrap();
        } else {
            std::fs::remove_file(nested.join(".git")).unwrap();
        }
        let (rust, python) = scan();
        assert_eq!(rust.len(), 2);
        assert_eq!(python.len(), 2);
        assert!(rust.contains_key("arbitrary-location/another-checkout/src/candidate.rs"));
        assert!(python.contains_key("arbitrary-location/another-checkout/src/candidate.py"));
    }
}

#[test]
fn source_scan_skips_generated_root_target_variants() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    for relative in ["target-bench", "tools/target-helper"] {
        let directory = root.join(relative);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("candidate.rs"), "ort::init();").unwrap();
        std::fs::write(
            directory.join("candidate.py"),
            "import onnxruntime as ort\n",
        )
        .unwrap();
    }
    let (mut rust, mut python) = (Sources::new(), Sources::new());
    collect_sources(root, root, &mut rust, &mut python);
    assert_eq!(rust.len(), 1);
    assert_eq!(python.len(), 1);
    assert!(rust.contains_key("tools/target-helper/candidate.rs"));
    assert!(python.contains_key("tools/target-helper/candidate.py"));
}

fn environment_contract(sources: &Sources) -> Result<(), &'static str> {
    // init_from / 共通生成口の参照数。runtime の後者には定義 1 件を含む。
    // runtime の init_from 5 件中 2 件は読み込み失敗テストで、environment は作らない。
    let inventory = [
        ("src/ai/runtime.rs", 5, 4),
        ("src/ai/directml.rs", 2, 2),
        ("src/ai/ort_logging.rs", 1, 1),
        ("src/ai/upscale/model_lease_tests.rs", 1, 1),
        // §1.1126 の CPU 隔離テスト。共通生成口を通す。
        ("src/ai/device_loss_tests.rs", 1, 1),
        ("src/ai/session_identity_tests.rs", 1, 1),
        ("src/ai/upscale/mangajanai_cpu_tests.rs", 1, 1),
        // 本体へ依存しない独立 crate は、自分の生成口で無効化する。
        (LAB_ENTRY, 1, 0),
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
            || source.matches("with_telemetry(").count()
                != usize::from(is_runtime || path == LAB_ENTRY)
        {
            return Err("ORT builder type and telemetry policy must remain at reviewed entries");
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
    let lab_builder = sources[LAB_ENTRY]
        .split_once("fnensure_lab_ort_loaded(")
        .and_then(|(_, tail)| tail.split_once("fnbuild_u2netp_input("))
        .map(|(builder, _)| builder)
        .ok_or("independent lab ORT environment builder missing")?;
    if !lab_builder.contains(".with_telemetry(false).build()")
        || lab_builder.matches("ort::init_from(").count() != 1
        || lab_builder.matches(".build(").count() != 1
    {
        return Err("independent lab ORT environment build must explicitly disable telemetry");
    }
    Ok(())
}

#[test]
fn all_ort_environments_disable_telemetry_at_reviewed_builders() {
    let (sources, _) = application_sources();
    assert_eq!(
        environment_contract(&sources),
        Ok(()),
        "ORT entries: {:?}",
        sources.keys()
    );
}

#[test]
fn ort_telemetry_guard_rejects_opt_in_and_bypassed_builders() {
    let (sources, _) = application_sources();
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
    for replacement in ["", ".with_telemetry(true)"] {
        let mut changed = sources.clone();
        let lab = changed.get_mut(LAB_ENTRY).unwrap();
        assert!(lab.contains(".with_telemetry(false)"));
        *lab = lab.replacen(".with_telemetry(false)", replacement, 1);
        assert!(
            environment_contract(&changed).is_err(),
            "accepted lab telemetry change"
        );
    }
    for path in sources
        .keys()
        .filter(|path| !["src/ai/runtime.rs", LAB_ENTRY].contains(&path.as_str()))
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
        "tools/unchecked_ort/src/main.rs".into(),
        "ort::init().build()".into(),
    );
    assert!(environment_contract(&added).is_err());
}

#[test]
fn python_ort_evaluation_disables_telemetry_before_sessions() {
    let (_, sources) = application_sources();
    assert_eq!(
        python_contract(&sources),
        Ok(()),
        "Python ORT entries: {:?}",
        sources.keys()
    );
}

fn python_contract(sources: &Sources) -> Result<(), &'static str> {
    // import 数 / 直接の session 生成数。0 件の 2 本も run_compare の Model を使う。
    let inventory = [
        ("scripts/autotag-eval/run_tagger.py", 1, 1),
        ("scripts/patch_realcugan_onnx.py", 1, 1),
        ("tools/detector_probe/detector_probe.py", 1, 1),
        ("tools/mangajanai_model/compare_upscale.py", 2, 1),
        ("tools/depth_spike/run_compare.py", 1, 2),
        ("tools/depth_spike/measure_vram.py", 1, 0),
        ("tools/depth_spike/check_static.py", 1, 1),
        ("tools/depth_spike/check_fp16.py", 1, 0),
        ("tools/depth_model/generate_fixtures.py", 1, 1),
        ("scripts/stem-separation-1406/check_directml_glu.py", 1, 1),
        ("scripts/stem-separation-1406/compare_onnx.py", 1, 1),
        ("scripts/stem-separation-1406/kit_bench.py", 1, 1),
        (
            "scripts/stem-separation-1406/compare-tool/separate.py",
            1,
            1,
        ),
        // 自分では import せず、separate.py の Model を使う (説明文に名前があるだけ)。
        ("scripts/stem-separation-1406/check_rust.py", 0, 0),
    ];
    if sources.len() != inventory.len() {
        return Err("Python ORT entry inventory changed; review telemetry policy");
    }
    for (path, imports, sessions) in inventory {
        let source = sources.get(path).ok_or("Python ORT entry missing")?;
        if source.matches("importonnxruntimeasort").count() != imports
            || source.matches("ort.disable_telemetry_events()").count() != imports
            || source
                .matches("importonnxruntimeasortort.disable_telemetry_events()")
                .count()
                != imports
            || source.matches("InferenceSession(").count() != sessions
            || source.contains(".enable_telemetry_events(")
        {
            return Err("each Python ORT import must immediately disable telemetry before use");
        }
    }
    Ok(())
}

#[test]
fn python_ort_telemetry_guard_rejects_removed_stops_and_new_sessions() {
    let (_, sources) = application_sources();
    assert_eq!(python_contract(&sources), Ok(()));
    for (path, source) in &sources {
        // compare_upscale の constructor / main の両方を別々に改変する。
        for (offset, _) in source.match_indices("ort.disable_telemetry_events()") {
            let mut changed = sources.clone();
            changed
                .get_mut(path)
                .unwrap()
                .replace_range(offset..offset + "ort.disable_telemetry_events()".len(), "");
            assert!(
                python_contract(&changed).is_err(),
                "accepted missing stop: {path}:{offset}"
            );
        }
        let mut enabled = sources.clone();
        enabled
            .get_mut(path)
            .unwrap()
            .push_str("ort.enable_telemetry_events()");
        assert!(
            python_contract(&enabled).is_err(),
            "accepted opt-in: {path}"
        );
    }
    let mut added = sources;
    added.insert(
        "tools/unchecked_ort.py".into(),
        "ort.InferenceSession('model.onnx')".into(),
    );
    assert!(python_contract(&added).is_err());
}
