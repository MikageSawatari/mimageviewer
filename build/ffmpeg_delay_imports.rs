//! Debug-only short import libraries: MinGW long imports silently bypass /DELAYLOAD.
use std::path::{Path, PathBuf};
use std::process::Command;

const LIBRARIES: &[(&str, &str)] = &[
    ("avcodec", "avcodec-61.dll"),
    ("avformat", "avformat-61.dll"),
    ("avutil", "avutil-59.dll"),
    ("avfilter", "avfilter-10.dll"),
    ("swscale", "swscale-8.dll"),
    ("swresample", "swresample-5.dll"),
];

pub fn generate(out_dir: &Path) -> Result<(), String> {
    println!("cargo:rerun-if-changed=build/ffmpeg_delay_imports.rs");
    println!("cargo:rerun-if-env-changed=FFMPEG_DIR");
    let ffmpeg_dir = PathBuf::from(std::env::var_os("FFMPEG_DIR").ok_or("FFMPEG_DIR is not set")?);
    let rustc = std::env::var_os("RUSTC").ok_or("RUSTC is not set")?;
    let output = Command::new(rustc)
        .args(["--print", "sysroot"])
        .output()
        .map_err(|error| format!("rustc --print sysroot: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "rustc --print sysroot failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let sysroot = String::from_utf8(output.stdout).map_err(|error| error.to_string())?;
    if sysroot.trim().is_empty() {
        return Err("rustc returned an empty sysroot".into());
    }
    let host = std::env::var("HOST").map_err(|error| format!("HOST: {error}"))?;
    let lld = Path::new(sysroot.trim())
        .join("lib/rustlib")
        .join(host)
        .join("bin/rust-lld.exe");
    let import_dir = out_dir.join("ffmpeg-delay-imp");
    std::fs::create_dir_all(&import_dir)
        .map_err(|error| format!("create {}: {error}", import_dir.display()))?;
    for &(library, dll) in LIBRARIES {
        let dll_path = ffmpeg_dir.join("bin").join(dll);
        println!("cargo:rerun-if-changed={}", dll_path.display());
        let bytes = std::fs::read(&dll_path)
            .map_err(|error| format!("read {}: {error}", dll_path.display()))?;
        let definition = export_definition(&bytes, dll)
            .map_err(|error| format!("parse {}: {error}", dll_path.display()))?;
        let def_path = import_dir.join(format!("{library}.def"));
        std::fs::write(&def_path, definition)
            .map_err(|error| format!("write {}: {error}", def_path.display()))?;
        let lib_path = import_dir.join(format!("{library}.lib"));
        let mut def_arg = std::ffi::OsString::from("-def:");
        def_arg.push(&def_path);
        let mut out_arg = std::ffi::OsString::from("-out:");
        out_arg.push(&lib_path);
        let output = Command::new(&lld)
            .args(["-flavor", "link", "-lib", "-machine:x64"])
            .arg(def_arg)
            .arg(out_arg)
            .output()
            .map_err(|error| format!("run {} for {dll}: {error}", lld.display()))?;
        if !output.status.success() || !lib_path.is_file() {
            return Err(format!(
                "{} failed to create {} ({}): {}{}",
                lld.display(),
                lib_path.display(),
                output.status,
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
    }
    // This package's search path precedes ffmpeg-sys's vendor/ffmpeg/lib path.
    // Never rewrite vendor libraries or publish this path for product profiles.
    println!("cargo:rustc-link-search=native={}", import_dir.display());
    Ok(())
}

fn bytes_at(bytes: &[u8], offset: usize, len: usize) -> Result<&[u8], String> {
    let end = offset.checked_add(len).ok_or("PE offset overflow")?;
    bytes.get(offset..end).ok_or_else(|| "truncated PE".into())
}

fn u16_at(bytes: &[u8], offset: usize) -> Result<u16, String> {
    Ok(u16::from_le_bytes(
        bytes_at(bytes, offset, 2)?.try_into().unwrap(),
    ))
}

fn u32_at(bytes: &[u8], offset: usize) -> Result<u32, String> {
    Ok(u32::from_le_bytes(
        bytes_at(bytes, offset, 4)?.try_into().unwrap(),
    ))
}

struct Pe<'a> {
    bytes: &'a [u8],
    sections: &'a [u8],
    headers_size: u32,
}

impl Pe<'_> {
    fn section(&self, rva: u32) -> Result<&[u8], String> {
        for section in self.sections.chunks_exact(40) {
            let start = u32_at(section, 12)?;
            let size = u32_at(section, 8)?.max(u32_at(section, 16)?);
            if rva >= start && u64::from(rva) < u64::from(start) + u64::from(size) {
                return Ok(section);
            }
        }
        Err(format!("RVA {rva:#x} is outside PE sections"))
    }

    fn rva_tail(&self, rva: u32) -> Result<&[u8], String> {
        if rva < self.headers_size {
            return bytes_at(self.bytes, rva as usize, (self.headers_size - rva) as usize);
        }
        let section = self.section(rva)?;
        let delta = rva - u32_at(section, 12)?;
        let available = u32_at(section, 16)?
            .checked_sub(delta)
            .ok_or("RVA points to uninitialized section data")?;
        let offset = (u32_at(section, 20)? as usize)
            .checked_add(delta as usize)
            .ok_or("PE raw offset overflow")?;
        bytes_at(self.bytes, offset, available as usize)
    }

    fn table(&self, rva: u32, count: u32, stride: usize) -> Result<&[u8], String> {
        let len = (count as usize)
            .checked_mul(stride)
            .ok_or("PE table overflow")?;
        bytes_at(self.rva_tail(rva)?, 0, len)
    }
}

fn export_definition(bytes: &[u8], dll: &str) -> Result<String, String> {
    if bytes_at(bytes, 0, 2)? != b"MZ" {
        return Err("missing DOS signature".into());
    }
    let pe_offset = u32_at(bytes, 0x3c)? as usize;
    let header = bytes_at(bytes, pe_offset, 24)?;
    if &header[..4] != b"PE\0\0" || u16_at(header, 4)? != 0x8664 {
        return Err("expected an x64 PE DLL".into());
    }
    let optional_size = u16_at(header, 20)? as usize;
    let optional = bytes_at(bytes, pe_offset + 24, optional_size)?;
    if u16_at(optional, 0)? != 0x20b || u32_at(optional, 108)? == 0 {
        return Err("missing PE32+ export data directory".into());
    }
    let export_rva = u32_at(optional, 112)?;
    let export_size = u32_at(optional, 116)?;
    if export_rva == 0 || export_size < 40 {
        return Err("missing export directory".into());
    }
    let pe = Pe {
        bytes,
        sections: bytes_at(
            bytes,
            pe_offset + 24 + optional_size,
            u16_at(header, 6)? as usize * 40,
        )?,
        headers_size: u32_at(optional, 60)?,
    };
    let exports = bytes_at(pe.rva_tail(export_rva)?, 0, export_size as usize)?;
    let count = u32_at(exports, 24)?;
    if count == 0 {
        return Err("DLL has no named exports".into());
    }
    let functions = pe.table(u32_at(exports, 28)?, u32_at(exports, 20)?, 4)?;
    let names = pe.table(u32_at(exports, 32)?, count, 4)?;
    let ordinals = pe.table(u32_at(exports, 36)?, count, 2)?;
    let mut definition = format!("LIBRARY {dll}\nEXPORTS\n");
    for index in 0..count as usize {
        let name_bytes = pe.rva_tail(u32_at(names, index * 4)?)?;
        let end = name_bytes
            .iter()
            .position(|&b| b == 0)
            .ok_or("unterminated export name")?;
        let name = &name_bytes[..end];
        // Quote names in .def and reject characters that could alter its syntax.
        if name.is_empty()
            || !name
                .iter()
                .all(|&b| b.is_ascii_graphic() && !matches!(b, b'"' | b'\\'))
        {
            return Err("unsupported characters in export name".into());
        }
        let name = std::str::from_utf8(name).map_err(|error| error.to_string())?;
        let ordinal = u16_at(ordinals, index * 2)? as usize;
        let function_rva = u32_at(functions, ordinal * 4)?;
        let forwarder = u64::from(function_rva) >= u64::from(export_rva)
            && u64::from(function_rva) < u64::from(export_rva) + u64::from(export_size);
        // IMAGE_SCN_MEM_EXECUTE distinguishes function exports from DATA (including .bss).
        let is_data = !forwarder && u32_at(pe.section(function_rva)?, 36)? & 0x2000_0000 == 0;
        definition.push_str(&format!(
            "    \"{name}\"{}\n",
            if is_data { " DATA" } else { "" }
        ));
    }
    Ok(definition)
}
