//! ランチャークレートのビルドスクリプト。
//!
//! - 内包する core、remote、EPUB worker、MCP、music-video editor の exe と FFmpeg DLL のパスを
//!   `MIMV_*` 環境変数経由でソースに渡す (`include_bytes!(env!("..."))` で参照)。
//! - 上記 5 本が先にビルドされていることを確認し、未ビルドなら明確なエラーで止める。
//! - exe アイコンを埋め込む (本体と同じアイコン)。

use std::path::PathBuf;

use sha2::{Digest, Sha256};

#[allow(dead_code)]
#[path = "../../src/app_icon_palette.rs"]
mod app_icon_palette;
#[path = "src/build_const_parser.rs"]
mod build_const_parser;
#[path = "src/build_output_paths.rs"]
mod build_output_paths;

use build_const_parser::extract_const;

mod build_effetune;

fn main() {
    println!("cargo:rerun-if-changed=src/build_output_paths.rs");
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    // crates/launcher/ → crates/ → workspace root
    let workspace_root = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root inferable from CARGO_MANIFEST_DIR")
        .to_path_buf();

    for path in ["src/app_icon_palette.rs", "tools/make_icon.py"] {
        println!(
            "cargo:rerun-if-changed={}",
            workspace_root.join(path).display()
        );
    }
    for icon in app_icon_palette::APP_ICON_PALETTE {
        let path = workspace_root.join(icon.ico_path);
        println!("cargo:rerun-if-changed={}", path.display());
        println!(
            "cargo:rerun-if-changed={}",
            path.with_extension("png").display()
        );
    }

    let out_dir = std::env::var_os("OUT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            eprintln!(
                "Launcher build requires Cargo OUT_DIR; no target directory fallback is allowed."
            );
            std::process::exit(1);
        });
    let release_dir =
        build_output_paths::release_inputs_dir_from_out_dir(&out_dir, "mimageviewer-launcher")
            .unwrap_or_else(|error| {
                eprintln!("Launcher build cannot resolve inputs from OUT_DIR: {error}");
                std::process::exit(1);
            });

    build_effetune::generate(&workspace_root);

    let core_exe = release_dir.join("mimageviewer-core.exe");
    let remote_exe = release_dir.join("mimageviewer-remote.exe");
    let epub_worker_exe = release_dir.join("mimageviewer-epub-pdf.exe");
    let musicvideo_exe = release_dir.join("mimageviewer-musicvideo.exe");
    let mcp_exe = release_dir.join("mimageviewer-mcp.exe");
    let browser_host_exe = release_dir.join("mimageviewer-browser-host.exe");

    let missing = [
        (
            &core_exe,
            "mimageviewer-core.exe",
            "cargo build --release --bin mimageviewer-core",
        ),
        (
            &remote_exe,
            "mimageviewer-remote.exe",
            "cargo build --release -p mimageviewer-remote --bin mimageviewer-remote --features embedded-web-assets",
        ),
        (
            &epub_worker_exe,
            "mimageviewer-epub-pdf.exe",
            "cargo build --release -p epub-pdf-worker --bin mimageviewer-epub-pdf",
        ),
        (
            &mcp_exe,
            "mimageviewer-mcp.exe",
            "cargo build --release -p mimageviewer-mcp --bin mimageviewer-mcp",
        ),
        (
            &musicvideo_exe,
            "mimageviewer-musicvideo.exe",
            "cargo build --release -p musicvideo-editor --bin mimageviewer-musicvideo",
        ),
        (
            &browser_host_exe,
            "mimageviewer-browser-host.exe",
            "cargo build --release -p mimageviewer-browser-host",
        ),
    ]
    .into_iter()
    .filter(|(path, _, _)| !path.exists())
    .collect::<Vec<_>>();
    if !missing.is_empty() {
        eprintln!();
        eprintln!("================================================================");
        eprintln!(" Launcher input executable(s) not found:");
        for (path, name, command) in missing {
            eprintln!("   {name}: {}", path.display());
            eprintln!("     build with: {command}");
        }
        eprintln!();
        eprintln!(
            " Build core, remote, EPUB worker, MCP, editor, and browser host before the launcher, or use the wrapper:"
        );
        eprintln!("   bash scripts/build-release.sh        (Git Bash)");
        eprintln!("   .\\scripts\\build-release.ps1         (PowerShell)");
        eprintln!("================================================================");
        eprintln!();
        std::process::exit(1);
    }

    let dll_dir = workspace_root.join("vendor").join("ffmpeg").join("bin");
    let dlls = [
        ("MIMV_AVCODEC_DLL", "avcodec-61.dll"),
        ("MIMV_AVFORMAT_DLL", "avformat-61.dll"),
        ("MIMV_AVUTIL_DLL", "avutil-59.dll"),
        ("MIMV_AVFILTER_DLL", "avfilter-10.dll"),
        ("MIMV_SWSCALE_DLL", "swscale-8.dll"),
        ("MIMV_SWRESAMPLE_DLL", "swresample-5.dll"),
    ];

    for (var, name) in &dlls {
        let p = dll_dir.join(name);
        if !p.exists() {
            eprintln!("FFmpeg DLL not found: {}", p.display());
            eprintln!("Run: bash scripts/setup-ffmpeg.sh");
            std::process::exit(1);
        }
        println!("cargo:rustc-env={var}={}", p.display());
        println!("cargo:rustc-env={var}_SHA256={}", sha256_file_hex(&p));
        println!("cargo:rerun-if-changed={}", p.display());
    }

    let vcrt_dir = workspace_root.join("vendor").join("vcrt");
    let vcrt = [
        ("MIMV_MSVCP140_DLL", "msvcp140.dll"),
        ("MIMV_MSVCP140_1_DLL", "msvcp140_1.dll"),
        ("MIMV_VCRUNTIME140_DLL", "vcruntime140.dll"),
        ("MIMV_VCRUNTIME140_1_DLL", "vcruntime140_1.dll"),
    ];
    for (var, name) in &vcrt {
        let path = vcrt_dir.join(name);
        if !path.exists() {
            eprintln!("VC runtime DLL not found: {}", path.display());
            std::process::exit(1);
        }
        println!("cargo:rustc-env={var}={}", path.display());
        println!("cargo:rustc-env={var}_SHA256={}", sha256_file_hex(&path));
        println!("cargo:rerun-if-changed={}", path.display());
    }

    println!("cargo:rustc-env=MIMV_CORE_EXE={}", core_exe.display());
    println!(
        "cargo:rustc-env=MIMV_CORE_EXE_SHA256={}",
        sha256_file_hex(&core_exe)
    );
    println!("cargo:rerun-if-changed={}", core_exe.display());
    println!("cargo:rustc-env=MIMV_REMOTE_EXE={}", remote_exe.display());
    println!(
        "cargo:rustc-env=MIMV_REMOTE_EXE_SHA256={}",
        sha256_file_hex(&remote_exe)
    );
    println!("cargo:rerun-if-changed={}", remote_exe.display());
    println!(
        "cargo:rustc-env=MIMV_EPUB_PDF_EXE={}",
        epub_worker_exe.display()
    );
    println!(
        "cargo:rustc-env=MIMV_EPUB_PDF_EXE_SHA256={}",
        sha256_file_hex(&epub_worker_exe)
    );
    println!("cargo:rerun-if-changed={}", epub_worker_exe.display());
    println!("cargo:rustc-env=MIMV_MCP_EXE={}", mcp_exe.display());
    println!(
        "cargo:rustc-env=MIMV_MCP_EXE_SHA256={}",
        sha256_file_hex(&mcp_exe)
    );
    println!("cargo:rerun-if-changed={}", mcp_exe.display());
    println!(
        "cargo:rustc-env=MIMV_BROWSER_HOST_EXE={}",
        browser_host_exe.display()
    );
    println!(
        "cargo:rustc-env=MIMV_BROWSER_HOST_EXE_SHA256={}",
        sha256_file_hex(&browser_host_exe)
    );
    println!("cargo:rerun-if-changed={}", browser_host_exe.display());
    println!(
        "cargo:rustc-env=MIMV_MUSICVIDEO_EXE={}",
        musicvideo_exe.display()
    );
    println!(
        "cargo:rustc-env=MIMV_MUSICVIDEO_EXE_SHA256={}",
        sha256_file_hex(&musicvideo_exe)
    );
    println!("cargo:rerun-if-changed={}", musicvideo_exe.display());

    // Single-instance 用の Mutex / Event 名を core 側のソースから取り出して
    // 環境変数経由で渡す。core 側を変えると次のビルドで自動反映される。
    let single_instance_rs = workspace_root.join("src").join("single_instance.rs");
    let src = std::fs::read_to_string(&single_instance_rs).unwrap_or_else(|e| {
        eprintln!("read {} failed: {e}", single_instance_rs.display());
        std::process::exit(1);
    });
    let mutex_name = extract_const(&src, "MUTEX_NAME").unwrap_or_else(|| {
        eprintln!("could not extract MUTEX_NAME from src/single_instance.rs");
        std::process::exit(1);
    });
    let activate_name = extract_const(&src, "ACTIVATE_EVENT_NAME").unwrap_or_else(|| {
        eprintln!("could not extract ACTIVATE_EVENT_NAME from src/single_instance.rs");
        std::process::exit(1);
    });
    let open_path_pipe_name = extract_const(&src, "OPEN_PATH_PIPE_NAME").unwrap_or_else(|| {
        eprintln!("could not extract OPEN_PATH_PIPE_NAME from src/single_instance.rs");
        std::process::exit(1);
    });
    println!("cargo:rustc-env=MIMV_MUTEX_NAME={mutex_name}");
    println!("cargo:rustc-env=MIMV_ACTIVATE_EVENT_NAME={activate_name}");
    println!("cargo:rustc-env=MIMV_OPEN_PATH_PIPE_NAME={open_path_pipe_name}");
    println!("cargo:rerun-if-changed={}", single_instance_rs.display());
    println!(
        "cargo:rerun-if-changed={}",
        manifest_dir.join("src/build_output_paths.rs").display()
    );
    println!(
        "cargo:rerun-if-changed={}",
        manifest_dir
            .join("src")
            .join("build_const_parser.rs")
            .display()
    );

    #[cfg(target_os = "windows")]
    {
        let mut res = winresource::WindowsResource::new();
        res.set("FileDescription", "mImageViewer");
        res.set("ProductName", "mImageViewer");
        res.set("FileVersion", &format!("{}.0", env!("CARGO_PKG_VERSION")));
        res.set(
            "ProductVersion",
            &format!("{}.0", env!("CARGO_PKG_VERSION")),
        );
        res.set("LegalCopyright", "Copyright (C) 2026 Mikage Sawatari");
        res.set("OriginalFilename", "mimageviewer.exe");

        // The primary pink icon must remain first and at the lowest ID.
        let [primary, additional @ ..] = &app_icon_palette::APP_ICON_PALETTE;
        assert_eq!(primary.resource_id, 1);
        let primary_path = workspace_root.join(primary.ico_path);
        res.set_icon(primary_path.to_str().unwrap());
        for icon in additional {
            assert!(icon.resource_id > primary.resource_id);
            let path = workspace_root.join(icon.ico_path);
            res.set_icon_with_id(path.to_str().unwrap(), &icon.resource_id.to_string());
        }

        if let Err(e) = res.compile() {
            eprintln!("winresource compile error: {e}");
        }
    }
}

fn sha256_file_hex(path: &std::path::Path) -> String {
    let bytes = std::fs::read(path).unwrap_or_else(|e| {
        eprintln!("read {} failed for sha256: {e}", path.display());
        std::process::exit(1);
    });
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex_lower(&hasher.finalize())
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}
