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
//! 製品では exe ロード時、debug では最初の呼び出し時に Windows ローダが DLL を解決する。
//! FFmpeg のモジュールが必要な処理は `ensure_modules_loaded` を通り、debug でも6本の解決を保証する。
//! 本モジュールはその保証に加えて「DLL が exe と同じ場所にあるか」を確認してログに出す。
//! debug のテストでは DLL が exe の隣ではなく PATH 上の `target/debug/` にあってもよく、
//! 標準の DLL 検索順は変えない。

use std::path::PathBuf;

const REQUIRED_DLLS: &[&str] = &[
    "avcodec-61.dll",
    "avformat-61.dll",
    "avutil-59.dll",
    "avfilter-10.dll",
    "swscale-8.dll",
    "swresample-5.dll",
];

#[cfg(miv_debug_delay_load)]
unsafe extern "system" {
    // MSVC delayimp.h: HRESULT WINAPI __HrLoadAllImportsForDll(LPCSTR szDll).
    fn __HrLoadAllImportsForDll(sz_dll: *const std::ffi::c_char) -> i32;
}

/// Ok を返した後は、製品・debug のどちらでも FFmpeg 6 DLL がプロセスに読み込まれている。
///
/// debug は既存の delay helper で全 import を解決し、成功・失敗を一度だけ保持する。
/// 製品では Windows ローダが解決済みなので何もしない。
pub(crate) fn ensure_modules_loaded() -> Result<(), String> {
    #[cfg(miv_debug_delay_load)]
    {
        static RESOLVED: std::sync::OnceLock<Result<(), String>> = std::sync::OnceLock::new();
        RESOLVED
            .get_or_init(|| {
                for name in REQUIRED_DLLS {
                    let name_c = std::ffi::CString::new(*name).expect("static DLL name has no NUL");
                    // SAFETY: name_c is a live NUL-terminated DLL name. delayimp.lib owns
                    // resolution and binding, using the executable's delay import table.
                    let result = unsafe { __HrLoadAllImportsForDll(name_c.as_ptr()) };
                    if result < 0 {
                        return Err(format!(
                            "cannot resolve FFmpeg DLL {name}: HRESULT 0x{:08X}",
                            result as u32
                        ));
                    }
                }
                Ok(())
            })
            .clone()
    }
    #[cfg(not(miv_debug_delay_load))]
    {
        Ok(())
    }
}

/// 動画再生プレイヤー作成時に呼ぶ。冪等。
///
/// 製品では Windows ローダが exe ロード時点で DLL を解決済み
/// (DLL が見つからなければ exe ロード自体に失敗してこの関数は呼ばれない)。debug では
/// `ensure_modules_loaded` で6本を解決し、失敗は Err として返す。その後に配置をログへ出す。
pub fn init() -> Result<PathBuf, String> {
    ensure_modules_loaded()?;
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

#[cfg(all(test, miv_debug_delay_load))]
mod tests {
    use std::collections::BTreeSet;
    use std::fs::File;
    use std::io::{Read, Seek, SeekFrom};

    #[test]
    fn debug_delay_load_resolves_all_ffmpeg_modules() {
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows::core::PCWSTR;

        super::ensure_modules_loaded().expect("resolve all FFmpeg delay imports");
        super::ensure_modules_loaded().expect("repeated resolution must succeed");
        for name in super::REQUIRED_DLLS {
            let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
            assert!(
                unsafe { GetModuleHandleW(PCWSTR(wide.as_ptr())) }.is_ok(),
                "FFmpeg DLL {name} must be mapped after resolution"
            );
        }
    }

    fn u16_at(bytes: &[u8], offset: usize) -> u16 {
        u16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap())
    }

    fn u32_at(bytes: &[u8], offset: usize) -> u32 {
        u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
    }

    fn read_at(file: &mut File, offset: u64, bytes: &mut [u8]) {
        file.seek(SeekFrom::Start(offset))
            .expect("seek test executable PE");
        file.read_exact(bytes)
            .expect("read test executable PE range");
    }

    // Read only headers, descriptors and bounded DLL names; the executable can exceed 1 GB.
    fn imported_dlls(file: &mut File, directory_index: usize) -> BTreeSet<String> {
        let mut dos = [0; 64];
        read_at(file, 0, &mut dos);
        assert_eq!(&dos[..2], b"MZ");
        let pe = u64::from(u32_at(&dos, 0x3c));
        let mut header = [0; 24];
        read_at(file, pe, &mut header);
        assert_eq!(&header[..4], b"PE\0\0");
        let mut optional = vec![0; u16_at(&header, 20) as usize];
        read_at(file, pe + 24, &mut optional);
        assert_eq!(u16_at(&optional, 0), 0x20b, "expected PE32+");
        assert!(u32_at(&optional, 108) as usize > directory_index);
        let mut sections = vec![0; u16_at(&header, 6) as usize * 40];
        read_at(file, pe + 24 + optional.len() as u64, &mut sections);
        let rva_location = |rva: u32| -> (u64, usize) {
            let headers_size = u32_at(&optional, 60);
            if rva < headers_size {
                return (u64::from(rva), (headers_size - rva) as usize);
            }
            for section in sections.chunks_exact(40) {
                let start = u32_at(section, 12);
                let raw_size = u32_at(section, 16);
                if let Some(delta) = rva.checked_sub(start).filter(|delta| *delta < raw_size) {
                    let offset = u64::from(u32_at(section, 20)) + u64::from(delta);
                    return (offset, (raw_size - delta) as usize);
                }
            }
            panic!("import RVA {rva:#x} is outside file-backed sections");
        };
        let directory = 112 + directory_index * 8;
        let rva = u32_at(&optional, directory);
        let size = u32_at(&optional, directory + 4) as usize;
        if rva == 0 {
            assert_eq!(size, 0);
            return BTreeSet::new();
        }
        let delayed = directory_index == 13;
        let stride = if delayed { 32 } else { 20 };
        let (descriptor_offset, available) = rva_location(rva);
        assert!(size <= available, "import directory exceeds its section");
        let mut names = BTreeSet::new();
        let mut terminated = false;
        for index in 0..size / stride {
            let mut buffer = [0; 32];
            let descriptor = &mut buffer[..stride];
            read_at(
                file,
                descriptor_offset + (index * stride) as u64,
                descriptor,
            );
            if descriptor.iter().all(|&b| b == 0) {
                terminated = true;
                break;
            }
            if delayed {
                assert_eq!(
                    u32_at(descriptor, 0) & 1,
                    1,
                    "delay descriptor must use RVAs"
                );
            }
            let name_rva = u32_at(descriptor, if delayed { 4 } else { 12 });
            let (name_offset, available) = rva_location(name_rva);
            let mut name_buffer = [0; 256];
            let name = &mut name_buffer[..available.min(256)];
            read_at(file, name_offset, name);
            let end = name
                .iter()
                .position(|&b| b == 0)
                .expect("unterminated DLL name");
            names.insert(
                std::str::from_utf8(&name[..end])
                    .unwrap()
                    .to_ascii_lowercase(),
            );
        }
        assert!(terminated, "missing import descriptor terminator");
        names
    }

    #[test]
    fn debug_delay_load_contains_ffmpeg_and_opengl_without_normal_imports() {
        let exe = std::env::current_exe().expect("test executable path");
        let mut file = File::open(&exe).expect("open test executable PE");
        let normal = imported_dlls(&mut file, 1);
        let delayed = imported_dlls(&mut file, 13);
        for dll in super::REQUIRED_DLLS.iter().copied().chain(["opengl32.dll"]) {
            assert!(
                delayed.contains(dll),
                "{dll} is not delay-loaded in {}",
                exe.display()
            );
            assert!(
                !normal.contains(dll),
                "{dll} is still normally imported in {}",
                exe.display()
            );
        }
    }
}
