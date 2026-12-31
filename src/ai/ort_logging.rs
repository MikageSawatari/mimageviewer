//! ORT diagnostics use the existing asynchronous normal-log sink.
//!
//! The callback can run on ORT threads, including while the environment is
//! being built. It must not call ORT, wait for the writer, or acquire a lock.

use std::sync::Arc;

use ort::logging::{LogLevel, LoggerFunction};

pub(super) fn logger() -> LoggerFunction {
    Arc::new(|level, category, _log_id, _location, message| {
        forward(level, category, message, crate::logger::write);
    })
}

fn forward(
    level: LogLevel,
    category: &str,
    message: &str,
    write: impl FnOnce(mimageviewer_safe_log::SafeText),
) {
    // rc.15 creates custom-logger environments at Verbose. Filter before any
    // formatting; the caller also sets the built environment to Warning.
    let severity = match level {
        LogLevel::Verbose | LogLevel::Info => return,
        LogLevel::Warning => "warning",
        LogLevel::Error | LogLevel::Fatal => "error",
    };
    // logger::log only submits to the bounded writer queue. In a TRT worker
    // that queue owns trt-worker.log, with no stderr echo for the parent to relay.
    let category = match category {
        "session" => "session",
        "onnxruntime" => "onnxruntime",
        "graph" => "graph",
        "execution" => "execution",
        "optimizer" => "optimizer",
        _ => "other",
    };
    write(crate::safe_format!(
        "[AI][ORT {severity}] category={category} n{}",
        message.chars().count()
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_verbose_and_info_before_forwarding() {
        for level in [LogLevel::Verbose, LogLevel::Info] {
            forward(level, "category", "message", |_| {
                panic!("filtered levels must not reach the sink")
            });
        }
    }

    #[test]
    fn warning_error_and_fatal_preserve_category_and_length() {
        for (level, expected) in [
            (LogLevel::Warning, "warning"),
            (LogLevel::Error, "error"),
            (LogLevel::Fatal, "error"),
        ] {
            let mut line = None;
            forward(level, "session", "GPU から CPU へ", |text| {
                line = Some(text)
            });
            assert_eq!(
                line,
                Some(crate::safe_format!(
                    "[AI][ORT {expected}] category=session n{}",
                    "GPU から CPU へ".chars().count()
                ))
            );
        }
    }

    #[test]
    fn unknown_category_is_reduced_to_fixed_word() {
        forward(
            LogLevel::Warning,
            "private category",
            "\u{79d8}\u{5bc6}",
            |line| {
                assert_eq!(line.as_str(), "[AI][ORT warning] category=other n2");
            },
        );
    }

    #[test]
    fn callback_uses_normal_sink_without_stderr_echo() {
        const CHILD_ENV: &str = "MIV_950_ORT_LOG_FORWARD_CHILD";
        if std::env::var_os(CHILD_ENV).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "ai::runtime::ort_logging::tests::callback_uses_normal_sink_without_stderr_echo",
                    "--nocapture",
                ])
                .env(CHILD_ENV, "1")
                .output()
                .expect("isolated logger child");
            assert!(
                output.status.success(),
                "isolated logger child failed:\n{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(!stderr.contains("[AI][ORT warning]"));
            assert!(!stderr.contains("[AI][ORT error]"));
            return;
        }

        let directory = tempfile::tempdir().unwrap();
        let writer = crate::log_writer::test_support::writer(directory.path(), 32, 65536);
        crate::log_writer::test_support::install_global(&writer);
        let callback = logger();
        for level in [
            LogLevel::Verbose,
            LogLevel::Info,
            LogLevel::Warning,
            LogLevel::Error,
            LogLevel::Fatal,
        ] {
            callback(
                level,
                "session",
                "ignored id",
                "ignored location",
                "diagnostic",
            );
        }
        assert!(writer.shutdown());
        let text = std::fs::read_to_string(directory.path().join("mimageviewer.log")).unwrap();
        let lines: Vec<_> = text
            .lines()
            .filter(|line| line.contains("[AI][ORT "))
            .collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[0].ends_with("[AI][ORT warning] category=session n10"));
        assert!(lines[1].ends_with("[AI][ORT error] category=session n10"));
        assert!(lines[2].ends_with("[AI][ORT error] category=session n10"));
        assert!(!text.contains("ignored id"));
        assert!(!text.contains("ignored location"));
    }
}

#[cfg(all(test, windows))]
mod gpu_tests {
    use super::*;
    use crate::ai::runtime::SessionExecutionProviders;
    use crate::ai::{AiError, ModelKind};
    use std::cell::Cell;
    use std::io::Read;
    use std::path::Path;

    fn count_lines(writer: &crate::log_writer::test_support::TestWriter) -> (usize, usize) {
        // A completed snapshot is the writer barrier. Counting callback
        // invocations would miss delivery loss and is not a log-volume measure.
        let snapshot = writer.snapshot().expect("completed normal-log snapshot");
        assert!(!snapshot.checkpoint.evidence_incomplete());
        let mut text = String::new();
        snapshot
            .normal
            .file
            .take(snapshot.normal.len)
            .read_to_string(&mut text)
            .unwrap();
        text.lines().fold((0, 0), |(warnings, errors), line| {
            (
                warnings + usize::from(line.contains("] [AI][ORT warning]")),
                errors + usize::from(line.contains("] [AI][ORT error]")),
            )
        })
    }

    fn report_count(
        writer: &crate::log_writer::test_support::TestWriter,
        phase: &str,
        previous: &mut (usize, usize),
    ) {
        let cumulative = count_lines(writer);
        eprintln!(
            "ORT normal-log phase={phase} warning={} error={} cumulative_warning={} cumulative_error={} cumulative_total={}",
            cumulative.0 - previous.0,
            cumulative.1 - previous.1,
            cumulative.0,
            cumulative.1,
            cumulative.0 + cumulative.1,
        );
        *previous = cumulative;
    }

    fn run_tile(runtime: &super::super::AiRuntime, kind: ModelKind) {
        runtime
            .with_typed_session_and_providers(kind, |session, _, providers| {
                assert_eq!(providers, SessionExecutionProviders::DirectMl);
                let input = ort::value::Tensor::from_array(ndarray::Array4::from_elem(
                    (1, 3, 32, 32),
                    0.5_f32,
                ))
                .map_err(|error| AiError::Ort(error.to_string()))?;
                let outputs = session
                    .run(ort::inputs![input])
                    .map_err(|error| AiError::Ort(error.to_string()))?;
                let (shape, values) = outputs[0]
                    .try_extract_tensor::<f32>()
                    .map_err(|error| AiError::Ort(error.to_string()))?;
                assert_eq!(shape.as_ref(), &[1, 3, 128, 128]);
                assert!(values.iter().all(|value| value.is_finite()));
                Ok(())
            })
            .expect("real vendor-model DirectML tile");
    }

    #[test]
    fn real_vendor_directml_warning_volume_across_tiles_and_lru_recreation() {
        crate::test_gpu_group::assert_gpu_test_group();
        const CHILD_ENV: &str = "MIV_950_ORT_LOG_VOLUME_CHILD";
        if std::env::var_os(CHILD_ENV).is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "ai::runtime::ort_logging::gpu_tests::real_vendor_directml_warning_volume_across_tiles_and_lru_recreation",
                    "--nocapture",
                ])
                .env(CHILD_ENV, "1")
                .status()
                .expect("isolated real-model logger child");
            assert!(status.success(), "real-model logger child failed: {status}");
            return;
        }

        // Do not construct the production runtime or extract into data_dir:
        // this child uses only the checked-in vendor DLL/model and a temp log.
        let directory = tempfile::tempdir().unwrap();
        let writer =
            crate::log_writer::test_support::writer(directory.path(), 4096, 4 * 1024 * 1024);
        crate::log_writer::test_support::install_global(&writer);
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let environment = super::super::build_ort_environment(
            ort::init_from(root.join("vendor/ort/onnxruntime.dll")).expect("vendor ORT DLL"),
        )
        .expect("vendor ORT environment");
        environment.set_log_level(LogLevel::Warning);
        let model = root.join("vendor/models/realesrgan_x4plus_anime_6b.onnx");
        let runtime = super::super::AiRuntime::empty_for_test();
        let creations = Cell::new(0);
        let create = || {
            creations.set(creations.get() + 1);
            // error_on_failure is required here: this measurement must fail
            // when DirectML is unavailable instead of measuring a CPU fallback.
            super::super::directml::session_builder(&environment)?
                .with_execution_providers([ort::ep::DirectML::default().build().error_on_failure()])
                .map_err(|error| AiError::Ort(error.to_string()))?
                .commit_from_file(&model)
                .map_err(|error| AiError::Ort(error.to_string()))
        };
        // The same real vendor model occupies three MangaJaNai cache keys to
        // exercise actual Session drops/recreation with no external-model setup.
        // This measures logger volume; the 14-model hardware/memory check in
        // plan §7.6 remains a separate acceptance scenario.
        let kinds = [
            ModelKind::UpscaleMangaJaNai4x1200p,
            ModelKind::UpscaleMangaJaNai4x1300p,
            ModelKind::UpscaleMangaJaNai4x1400p,
        ];
        let mut previous = (0, 0);
        report_count(&writer, "environment", &mut previous);
        let lease = runtime
            .acquire_model_with_for_test(kinds[0], SessionExecutionProviders::DirectMl, &create)
            .unwrap();
        report_count(&writer, "first-session-created", &mut previous);
        run_tile(&runtime, kinds[0]);
        report_count(&writer, "first-tile", &mut previous);
        for _ in 0..3 {
            run_tile(&runtime, kinds[0]);
        }
        report_count(&writer, "three-more-tiles-same-session", &mut previous);
        assert_eq!(creations.get(), 1);
        drop(lease);

        for round in 1..=2 {
            for kind in kinds {
                let lease = runtime
                    .acquire_model_with_for_test(kind, SessionExecutionProviders::DirectMl, &create)
                    .unwrap();
                report_count(
                    &writer,
                    &format!("round-{round}-{kind:?}-prepared"),
                    &mut previous,
                );
                run_tile(&runtime, kind);
                report_count(
                    &writer,
                    &format!("round-{round}-{kind:?}-tile"),
                    &mut previous,
                );
                drop(lease);
            }
            assert!(
                !runtime.is_loaded(kinds[0]),
                "oldest real session was evicted"
            );
            report_count(&writer, &format!("round-{round}-complete"), &mut previous);
        }
        assert_eq!(
            creations.get(),
            6,
            "two rounds exercise actual session recreation"
        );
        drop(runtime);
        drop(environment);
        report_count(&writer, "runtime-dropped", &mut previous);
        assert!(writer.shutdown());
        // No log-count cap: decide suppression only from the measured phase
        // counts, including repeated session creation, not an arbitrary bound.
    }
}
