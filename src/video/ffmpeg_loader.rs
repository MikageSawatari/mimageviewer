//! FFmpeg DLL の検索パス検証 (実体は exe と同じディレクトリに同梱)。
//!
//! ## 配布方針
//! 製品 (release / dev-runtime 等) の `ffmpeg-the-third` は MSVC import library 経由の
//! 通常 import でリンクされるため、
//! Windows ローダが exe をプロセスにロードする時点 (= Rust コードが走るより前) に
//! `avcodec-61.dll` などを解決する必要がある。PDFium / ONNX Runtime のように
//! 「include_bytes! → 起動後に APPDATA 展開 → 動的ロード」する方式は本体 (core)
//! では使えない (Rust コードが起動する前にローダが走るため間に合わない)。
//! 当時の rustc 経由の link.exe では `/DELAYLOAD` の Delay Import Directory が空だったが、
//! 現在の rust-lld では動作する。debug ビルドだけはテストごとのプロセス固定費を減らすため
//! FFmpeg などを遅延読み込みにする。製品は通常 import と下記のランチャー配置を維持する
//! (詳細は `build.rs`、`docs/test-speed-report.md`、`docs/native-dependencies.md`)。
//!
//! そこでランチャー + 本体の 2 段構成を採る:
//!
//! - 配布する `mimageviewer.exe` (= launcher、`crates/launcher/`) が FFmpeg 6 DLL
//!   と本体 `mimageviewer-core.exe` を `include_bytes!` で内包する。
//! - 起動時に launcher が `%APPDATA%/mimageviewer/runtime/<version>/` へ全ファイルを
//!   展開し、その場所から core を spawn する。
//! - core は exe と同じディレクトリに DLL が並んでいるので Windows ローダの
//!   標準検索順 (exe 同居が最優先) で確実に解決される。
//!
//! 開発時に直接 `target/release/mimageviewer-core.exe` を起動したい場合は
//! `Copy-Item vendor/ffmpeg/bin/*.dll target/release/` で同じ配置を再現する。
//!
//! 本モジュールは「DLL が exe と同じ場所にあるか」を確認してログに出すだけ
//! (実体ロードは Windows ローダが行う。製品では exe ロード時、debug では最初の呼び出し時)。
//! debug のテストでは DLL が exe の隣ではなく PATH 上の `target/debug/` にあってもよく、
//! 本モジュールの挙動は変えない。

use std::path::PathBuf;

const REQUIRED_DLLS: &[&str] = &[
    "avcodec-61.dll",
    "avformat-61.dll",
    "avutil-59.dll",
    "avfilter-10.dll",
    "swscale-8.dll",
    "swresample-5.dll",
];

/// 動画再生プレイヤー作成時に呼ぶ。冪等。
///
/// ここでの作業はログ出力のみ。製品では Windows ローダが exe ロード時点で DLL を解決済み
/// (DLL が見つからなければ exe ロード自体に失敗してこの関数は呼ばれない)。debug では
/// 遅延読み込みにより最初の FFmpeg 呼び出し時に標準検索順で解決する。
pub fn init() -> Result<PathBuf, String> {
    let exe_dir = std::env::current_exe()
        .map_err(|e| format!("current_exe failed: {e}"))?
        .parent()
        .ok_or_else(|| "exe path has no parent".to_string())?
        .to_path_buf();
    for name in REQUIRED_DLLS {
        let p = exe_dir.join(name);
        if !p.exists() {
            crate::logger::log(format!(
                "warning: FFmpeg DLL {} not found alongside exe (DLL search may have used PATH)",
                p.display()
            ));
        }
    }
    crate::logger::log(format!("ffmpeg DLLs expected at {}", exe_dir.display()));
    Ok(exe_dir)
}
