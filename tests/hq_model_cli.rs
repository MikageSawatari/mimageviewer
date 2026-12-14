//! Headless development CLIs: missing HQ data is rejected before ORT/GPU creation.
//! Never starts a GUI or uses the real profile. Requires the dev-tools feature.
#![cfg(feature = "dev-tools")]

use std::process::Command;

#[test]
fn hq_missing_cli_exits_one_with_guidance_and_without_creating_local_record() {
    for executable in [env!("CARGO_BIN_EXE_bench_ai"), env!("CARGO_BIN_EXE_compare_alpha_upscale")] {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        let mut command = Command::new(executable);
        command.arg("--data-dir").arg(&data);
        if executable.contains("bench_ai") {
            command.args(["--models", "realesrgan_x4plus", "--synthetic", "32x32", "--backend", "cpu"]);
        } else {
            command.arg("--out").arg(temp.path().join("output"));
        }
        let output = command.output().unwrap();
        assert_eq!(output.status.code(), Some(1), "{executable}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(mimageviewer::hq_model_addon::MISSING_GUIDANCE), "{executable}: {stderr}");
        assert!(!data.join("addons/hq-models/local-verified.json").exists());
    }
}
