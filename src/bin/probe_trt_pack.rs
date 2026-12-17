// Isolated TensorRT pack acquisition, no GPU queries, DLL loading or product UI.
// Example: probe_trt_pack --data-dir target/trt-probe/data --base-url http://127.0.0.1:8000/ --mode install
// Serve dist/trt-pack-v3-r2 using: python -m http.server 8000 --bind 127.0.0.1
// To exercise cancellation, add --cancel-after-ms 500 (also works in update mode).
use mimageviewer::ai::tensorrt_installer::{
    InstallOperation, InstallOutcome, start_isolated_install,
};
use mimageviewer::ai::tensorrt_pack;
use mimageviewer::dev_tool_paths::{forbidden_data_dirs, isolated_data_dir, local_pack_base_url};
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Debug)]
struct Args {
    data_dir: PathBuf,
    base_url: String,
    mode: InstallOperation,
    cancel_after: Option<Duration>,
}

fn parse_args(raw: impl IntoIterator<Item = String>) -> Result<Args, String> {
    let mut raw = raw.into_iter();
    let mut data_dir = None;
    let mut base_url = None;
    let mut mode = None;
    let mut cancel_after = None;
    while let Some(key) = raw.next() {
        let value = raw.next().ok_or_else(|| format!("Missing value: {key}"))?;
        match key.as_str() {
            "--data-dir" if data_dir.is_none() => data_dir = Some(PathBuf::from(value)),
            "--base-url" if base_url.is_none() => {
                local_pack_base_url(&value)?;
                base_url = Some(value);
            }
            "--mode" if mode.is_none() => {
                mode = Some(match value.as_str() {
                    "install" => InstallOperation::Install,
                    "update" => InstallOperation::Update,
                    _ => return Err("--mode must be install or update".into()),
                })
            }
            "--cancel-after-ms" if cancel_after.is_none() => {
                cancel_after = Some(Duration::from_millis(
                    value.parse().map_err(|_| "Invalid cancellation time")?,
                ));
            }
            _ => return Err(format!("Unknown or duplicate argument: {key}")),
        }
    }
    Ok(Args {
        data_dir: data_dir.ok_or("--data-dir is required")?,
        base_url: base_url.ok_or("--base-url is required")?,
        mode: mode.ok_or("--mode is required")?,
        cancel_after,
    })
}

fn run(args: Args) -> Result<(), String> {
    // Validate before any data_dir access. Use the resolved safe path itself rather
    // than reparsing the original spelling, which may contain an ancestor alias.
    let data_dir = isolated_data_dir(&args.data_dir, &forbidden_data_dirs()?)?;
    println!("data-dir: {}", data_dir.display());
    mimageviewer::data_dir::DATA_DIR
        .set(data_dir)
        .map_err(|_| "data_dir was already initialized")?;
    let mut handle = start_isolated_install(args.mode, &args.base_url)?;
    let started = Instant::now();
    let mut cancellation_sent = false;
    let result = loop {
        while let Some(progress) = handle.poll() {
            println!("progress: {progress:?}");
        }
        if let Some(result) = handle.take_result() {
            // A final progress event may have arrived between the preceding drain and join.
            while let Some(progress) = handle.poll() {
                println!("progress: {progress:?}");
            }
            break result;
        }
        if !cancellation_sent
            && args
                .cancel_after
                .is_some_and(|limit| started.elapsed() >= limit)
        {
            handle.cancel();
            cancellation_sent = true;
            println!("cancellation requested");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    println!("outcome: {result:?}");
    match std::fs::read_to_string(tensorrt_pack::install_sentinel_path()) {
        Ok(body) => println!("INSTALL_OK:\n{body}"),
        Err(error) => println!("INSTALL_OK: {error}"),
    }
    println!("pack-status: {:?}", tensorrt_pack::pack_status());
    match result {
        InstallOutcome::Success(_) => Ok(()),
        InstallOutcome::Cancelled => Err("cancelled".into()),
        InstallOutcome::Failed(message) => Err(message),
    }
}

fn main() {
    if let Err(error) = parse_args(std::env::args().skip(1)).and_then(run) {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_trt_pack_requires_isolated_explicit_arguments() {
        for raw in [
            vec![],
            vec!["--data-dir", "data", "--base-url", "http://127.0.0.1:8000/"],
            vec![
                "--data-dir",
                "data",
                "--base-url",
                "https://example.com/",
                "--mode",
                "install",
            ],
            vec![
                "--data-dir",
                "data",
                "--base-url",
                "http://127.0.0.1:8000/",
                "--mode",
                "delete",
            ],
        ] {
            assert!(parse_args(raw.into_iter().map(String::from)).is_err());
        }
        for mode in ["install", "update"] {
            let args = parse_args(
                [
                    "--data-dir",
                    "data",
                    "--base-url",
                    "http://127.0.0.1:8000/",
                    "--mode",
                    mode,
                ]
                .into_iter()
                .map(String::from),
            )
            .unwrap();
            assert_eq!(args.mode == InstallOperation::Install, mode == "install");
        }
    }
}
