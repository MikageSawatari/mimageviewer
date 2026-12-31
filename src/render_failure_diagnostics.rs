//! Root renderer failure observation. Error ownership stays intact until the
//! existing detailed panic hook renders it; the small sink receives only enums.

use crate::previous_run_diagnostics::checkpoint::CheckpointPublisher;
use crate::previous_run_diagnostics::fatal::PanicKind;
use std::any::Any;
use std::sync::Arc;

/// A typed payload avoids guessing GPU failures from arbitrary panic text.
/// Keep the original error so the existing local detailed log loses no context.
pub(crate) struct RenderPanic {
    pub(crate) error: wgpu::Error,
}

/// This hook-entry path performs no allocation, formatting, or string scanning.
pub(crate) fn classify_panic(payload: &(dyn Any + Send)) -> PanicKind {
    match payload.downcast_ref::<RenderPanic>() {
        Some(RenderPanic {
            error: wgpu::Error::OutOfMemory { .. },
        }) => PanicKind::GraphicsOutOfMemory,
        Some(RenderPanic {
            error: wgpu::Error::Validation { .. },
        }) => PanicKind::GraphicsValidation,
        Some(RenderPanic {
            error: wgpu::Error::Internal { .. },
        }) => PanicKind::GraphicsInternal,
        None => PanicKind::Rust,
    }
}

/// The persistent fatal classification stays unchanged; the detailed log uses fixed categories.
pub(crate) fn classify_log_panic(payload: &(dyn Any + Send)) -> mimageviewer_safe_log::SafeText {
    use crate::safe_format;
    match classify_panic(payload) {
        PanicKind::GraphicsOutOfMemory => return safe_format!("graphics-out-of-memory"),
        PanicKind::GraphicsValidation => return safe_format!("graphics-validation"),
        PanicKind::GraphicsInternal => return safe_format!("graphics-internal"),
        PanicKind::Rust => {}
    }
    let Some(text) = payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
    else {
        return safe_format!("panic-any");
    };
    if let Some(rest) = text.strip_prefix("index out of bounds: the len is ") {
        if let Some((len, index)) = rest.split_once(" but the index is ") {
            if let (Ok(len), Ok(index)) = (len.parse::<usize>(), index.parse::<usize>()) {
                return safe_format!("index-out-of-bounds len={len} index={index}");
            }
        }
        return safe_format!("index-out-of-bounds");
    }
    if text.starts_with("called `Option::unwrap()`")
        || text.starts_with("called `Result::unwrap()`")
    {
        safe_format!("unwrap")
    } else if text.starts_with("called `Option::expect()`")
        || text.starts_with("called `Result::expect()`")
    {
        safe_format!("expect")
    } else if text.contains("already borrowed") || text.contains("already mutably borrowed") {
        safe_format!("refcell-borrow")
    } else if text.starts_with("attempt to divide by zero")
        || text.starts_with("attempt to calculate the remainder with a divisor of zero")
    {
        safe_format!("division-by-zero")
    } else if text.starts_with("attempt to ") && text.ends_with(" with overflow") {
        safe_format!("arithmetic-overflow")
    } else {
        safe_format!("rust-panic")
    }
}

/// Runs at the successful root device boundary, before renderer allocation.
/// Excluded modes retain fatal error handling, with their small sink unprepared.
pub(crate) fn install_root_device(device: &wgpu::Device, publisher: Option<&CheckpointPublisher>) {
    device.on_uncaptured_error(Arc::new(panic_uncaptured_error));
    if let Some(latch) = publisher.and_then(CheckpointPublisher::register_device_loss_source) {
        // Capture only this immutable device's latch. No publisher/device cycle,
        // callback I/O, message processing, clock sampling, or wgpu reentry.
        device.set_device_lost_callback(move |reason, _message| latch.observe(reason));
    }
}

fn panic_uncaptured_error(error: wgpu::Error) {
    // Preserve wgpu's fatal contract. Formatting belongs after the small record
    // in the panic hook, never before it in the uncaptured-error callback.
    std::panic::panic_any(RenderPanic { error });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    const CHILD_DIR: &str = "MIV_RENDER_PANIC_CHILD_DIR";
    const CHILD_KIND: &str = "MIV_RENDER_PANIC_CHILD_KIND";
    const PRIVATE_TEXT: &str = r"PRIVATE_RENDER_SENTINEL C:\private\book.zip\secret.png";

    struct NoFormatting;
    impl std::fmt::Debug for NoFormatting {
        fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            panic!("classification must not call arbitrary Debug")
        }
    }
    impl std::fmt::Display for NoFormatting {
        fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            panic!("classification must not call arbitrary Display")
        }
    }
    impl std::error::Error for NoFormatting {}

    #[test]
    fn detailed_panic_classification_does_not_format_payload() {
        for payload in [
            &"日本語 空白🙂 2024.jpg cafe" as &(dyn Any + Send),
            &NoFormatting,
        ] {
            let text = classify_log_panic(payload);
            assert!(matches!(text.as_str(), "rust-panic" | "panic-any"));
        }
        let dynamic = format!(
            "index out of bounds: the len is {} but the index is {}",
            3, 9
        );
        assert_eq!(
            classify_log_panic(&dynamic).as_str(),
            "index-out-of-bounds len=3 index=9"
        );
        assert_eq!(
            classify_log_panic(&"called `Option::unwrap()` on a `None` value").as_str(),
            "unwrap"
        );
    }

    #[test]
    fn diagnostic_panic_classifier_uses_only_typed_error_variants() {
        for (error, kind) in [
            (
                wgpu::Error::OutOfMemory {
                    source: Box::new(NoFormatting),
                },
                PanicKind::GraphicsOutOfMemory,
            ),
            (
                wgpu::Error::Validation {
                    source: Box::new(NoFormatting),
                    description: PRIVATE_TEXT.to_owned(),
                },
                PanicKind::GraphicsValidation,
            ),
            (
                wgpu::Error::Internal {
                    source: Box::new(NoFormatting),
                    description: PRIVATE_TEXT.to_owned(),
                },
                PanicKind::GraphicsInternal,
            ),
        ] {
            assert_eq!(classify_panic(&RenderPanic { error }), kind);
        }
        assert_eq!(classify_panic(&PRIVATE_TEXT), PanicKind::Rust);
        assert_eq!(
            classify_panic(&format!("Out of Memory {PRIVATE_TEXT}")),
            PanicKind::Rust
        );
        assert_eq!(classify_panic(&NoFormatting), PanicKind::Rust);
        // An arbitrary Error payload did not originate at our typed boundary.
        assert_eq!(
            classify_panic(&wgpu::Error::OutOfMemory {
                source: Box::new(NoFormatting),
            }),
            PanicKind::Rust
        );
    }

    /// Only this libtest case runs in the child. No product/UI/GPU/ORT startup.
    #[test]
    fn actual_diagnostic_panic_hook_child() {
        let Some(directory) = std::env::var_os(CHILD_DIR) else {
            return;
        };
        let kind = std::env::var(CHILD_KIND).unwrap();
        assert!(matches!(
            kind.as_str(),
            "rust" | "validation" | "fixed" | "any"
        ));
        let _lock = crate::data_dir::test_override_lock();
        crate::data_dir::set_test_override(Some(directory.clone().into()));
        crate::previous_run_diagnostics::test_support::prepare_panic_sink(Path::new(&directory));
        crate::install_panic_log_hook();
        if kind == "validation" {
            panic_uncaptured_error(wgpu::Error::Validation {
                source: Box::new(std::io::Error::other("injected validation source")),
                description: PRIVATE_TEXT.to_owned(),
            });
        } else if kind == "fixed" {
            panic!("日本語 空白🙂 2024.jpg cafe");
        } else if kind == "any" {
            std::panic::panic_any(NoFormatting);
        } else {
            panic!("{PRIVATE_TEXT}");
        }
    }

    #[test]
    fn diagnostic_real_panic_hook_keeps_private_details_only_in_existing_log() {
        for (kind, expected) in [
            ("rust", PanicKind::Rust),
            ("fixed", PanicKind::Rust),
            ("any", PanicKind::Rust),
            ("validation", PanicKind::GraphicsValidation),
        ] {
            let directory = tempfile::tempdir().unwrap();
            let mut child = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "render_failure_diagnostics::tests::actual_diagnostic_panic_hook_child",
                    "--nocapture",
                ])
                .env(CHILD_DIR, directory.path())
                .env(CHILD_KIND, kind)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            let pid = child.id();
            let deadline = Instant::now() + Duration::from_secs(30);
            let status = loop {
                if let Some(status) = child.try_wait().unwrap() {
                    break status;
                }
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("limited panic-hook libtest child timed out: {kind}");
                }
                std::thread::sleep(Duration::from_millis(10));
            };
            assert!(!status.success(), "the actual libtest case must panic");
            assert_eq!(
                crate::previous_run_diagnostics::test_support::panic_kinds(directory.path(), pid),
                vec![expected]
            );
            let small = std::fs::read(directory.path().join("panic-events.log")).unwrap();
            let small = String::from_utf8_lossy(&small);
            assert!(!small.contains("PRIVATE_RENDER_SENTINEL"));
            assert!(!small.contains("private"));
            assert!(!small.contains("secret.png"));
            let detailed =
                std::fs::read_to_string(directory.path().join("logs/panic.log")).unwrap();
            assert!(!detailed.contains("PRIVATE_RENDER_SENTINEL"));
            assert!(!detailed.contains("secret.png"));
            assert!(detailed.contains(match kind {
                "validation" => "graphics-validation",
                "any" => "panic-any",
                _ => "rust-panic",
            }));
            for marker in ["日本語", "空白", "🙂", "2024.jpg"] {
                assert!(!detailed.contains(marker));
            }
        }
    }
}
