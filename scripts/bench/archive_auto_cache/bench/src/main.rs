//! Measurement tool for docs/archive-auto-cache-1078-plan.md (1.1078 / 1.1068).
//!
//! Mirrors the I/O pattern of `src/archive_converter.rs` (`expand_rar` / `expand_7z`
//! writing a STORE ZIP) with the same crate versions, without starting mIV.
//!
//! usage: archive-auto-cache-bench <archive> <mode> [out_dir]
//!   convert-disk  : convert to a STORE zip file in out_dir (what mIV does today)
//!   convert-ram   : convert to a STORE zip held in a Vec<u8> (RAM cache idea, 1.1068)
//!   pages-ram     : decode pages one by one into Vec<Vec<u8>> (candidate 2, sequential)
//!   random        : read page 1, the middle page and the last page by name (candidate 1)
//! Prints one line: key=value pairs (seconds, MB).

use std::io::{Cursor, Read, Seek, Write};
use std::path::Path;
use std::time::Instant;

fn is_image(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l.ends_with(".jpg") || l.ends_with(".jpeg") || l.ends_with(".png") || l.ends_with(".webp")
}

fn store() -> zip::write::FileOptions<'static, ()> {
    zip::write::FileOptions::default()
        .compression_method(zip::CompressionMethod::Stored)
        .large_file(true)
}

struct Mem {
    peak_ws_mb: f64,
    peak_private_mb: f64,
}

fn mem() -> Mem {
    use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut c: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
    c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    Mem {
        peak_ws_mb: c.PeakWorkingSetSize as f64 / 1e6,
        peak_private_mb: c.PeakPagefileUsage as f64 / 1e6,
    }
}

/// Sink that receives each page. Returns bytes stored.
trait PageSink {
    fn page(&mut self, name: &str, r: &mut dyn Read) -> std::io::Result<u64>;
    fn page_bytes(&mut self, name: &str, data: &[u8]) -> std::io::Result<u64>;
    fn finish(self: Box<Self>) -> std::io::Result<u64>;
}

struct ZipSink<W: Write + Seek> {
    zw: zip::ZipWriter<W>,
    total: u64,
}

impl<W: Write + Seek> PageSink for ZipSink<W> {
    fn page(&mut self, name: &str, r: &mut dyn Read) -> std::io::Result<u64> {
        self.zw.start_file(name, store()).map_err(std::io::Error::other)?;
        let n = std::io::copy(r, &mut self.zw)?;
        self.total += n;
        Ok(n)
    }
    fn page_bytes(&mut self, name: &str, data: &[u8]) -> std::io::Result<u64> {
        self.zw.start_file(name, store()).map_err(std::io::Error::other)?;
        self.zw.write_all(data)?;
        self.total += data.len() as u64;
        Ok(data.len() as u64)
    }
    fn finish(self: Box<Self>) -> std::io::Result<u64> {
        let mut w = self.zw.finish().map_err(std::io::Error::other)?;
        w.flush()?;
        Ok(self.total)
    }
}

struct VecSink {
    pages: Vec<(String, Vec<u8>)>,
    total: u64,
}

impl PageSink for VecSink {
    fn page(&mut self, name: &str, r: &mut dyn Read) -> std::io::Result<u64> {
        let mut v = Vec::new();
        r.read_to_end(&mut v)?;
        let n = v.len() as u64;
        self.total += n;
        self.pages.push((name.to_string(), v));
        Ok(n)
    }
    fn page_bytes(&mut self, name: &str, data: &[u8]) -> std::io::Result<u64> {
        self.total += data.len() as u64;
        self.pages.push((name.to_string(), data.to_vec()));
        Ok(data.len() as u64)
    }
    fn finish(self: Box<Self>) -> std::io::Result<u64> {
        // Keep the pages alive until here so the peak includes them.
        std::hint::black_box(&self.pages);
        Ok(self.total)
    }
}

struct Times {
    first_page_s: Option<f64>,
    pages: u32,
}

fn run_sequential(src: &Path, mut sink: Box<dyn PageSink>, start: Instant) -> (Times, u64) {
    let mut t = Times { first_page_s: None, pages: 0 };
    let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if ext == "rar" {
        // Listing pass first (mIV does this for the progress denominator).
        let listing = unrar::Archive::new(src).open_for_listing().expect("rar listing");
        let mut expected = 0;
        for e in listing {
            let e = e.expect("rar entry");
            if e.is_file() && is_image(&e.filename.to_string_lossy()) {
                expected += 1;
            }
        }
        std::hint::black_box(expected);
        let mut archive = unrar::Archive::new(src).open_for_processing().expect("rar open");
        while let Some(header) = archive.read_header().expect("rar header") {
            let name = header.entry().filename.to_string_lossy().replace('\\', "/");
            let is_file = header.entry().is_file();
            archive = if is_file && is_image(&name) {
                let (data, next) = header.read().expect("rar read");
                sink.page_bytes(&name, &data).expect("sink");
                t.pages += 1;
                if t.first_page_s.is_none() {
                    t.first_page_s = Some(start.elapsed().as_secs_f64());
                }
                next
            } else {
                header.skip().expect("rar skip")
            };
        }
    } else {
        let mut reader =
            sevenz_rust2::ArchiveReader::open(src, Default::default()).expect("7z open");
        // BENCH_7Z_THREADS=1 measures single-threaded LZMA2 (mIV uses the library default).
        if let Some(n) = std::env::var("BENCH_7Z_THREADS").ok().and_then(|v| v.parse().ok()) {
            reader.set_thread_count(n);
        }
        reader
            .for_each_entries(|entry, r| {
                let name = entry.name.replace('\\', "/");
                if !entry.is_directory && is_image(&name) {
                    sink.page(&name, r)?;
                    t.pages += 1;
                    if t.first_page_s.is_none() {
                        t.first_page_s = Some(start.elapsed().as_secs_f64());
                    }
                } else {
                    std::io::copy(r, &mut std::io::sink())?;
                }
                Ok(true)
            })
            .expect("7z iterate");
    }
    let total = sink.finish().expect("finish");
    (t, total)
}

fn random(src: &Path) -> String {
    let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let mut out = String::new();
    if ext == "rar" {
        // Solid RAR: reaching page k needs every earlier entry decoded (skip still unpacks).
        let names: Vec<String> = unrar::Archive::new(src)
            .open_for_listing()
            .expect("list")
            .filter_map(|e| e.ok())
            .filter(|e| e.is_file())
            .map(|e| e.filename.to_string_lossy().replace('\\', "/"))
            .collect();
        let solid = unrar::Archive::new(src).open_for_listing().expect("list").is_solid();
        out.push_str(&format!("solid={solid} entries={} ", names.len()));
        for (label, idx) in [("first", 0), ("middle", names.len() / 2), ("last", names.len() - 1)] {
            let t = Instant::now();
            let mut archive = unrar::Archive::new(src).open_for_processing().expect("open");
            let mut i = 0;
            while let Some(h) = archive.read_header().expect("hdr") {
                if i == idx {
                    let (data, _) = h.read().expect("read");
                    std::hint::black_box(data.len());
                    break;
                }
                archive = h.skip().expect("skip");
                i += 1;
            }
            out.push_str(&format!("{label}_s={:.3} ", t.elapsed().as_secs_f64()));
        }
    } else {
        let mut reader =
            sevenz_rust2::ArchiveReader::open(src, Default::default()).expect("7z open");
        let solid = reader.archive().is_solid;
        let blocks = reader.archive().blocks.len();
        let names: Vec<String> = reader
            .archive()
            .files
            .iter()
            .filter(|f| !f.is_directory && f.has_stream)
            .map(|f| f.name.clone())
            .collect();
        out.push_str(&format!("solid={solid} blocks={blocks} entries={} ", names.len()));
        for (label, idx) in [("first", 0), ("middle", names.len() / 2), ("last", names.len() - 1)] {
            let t = Instant::now();
            let data = reader.read_file(&names[idx]).expect("read_file");
            std::hint::black_box(data.len());
            out.push_str(&format!("{label}_s={:.3} ", t.elapsed().as_secs_f64()));
        }
    }
    out
}

/// Header-only pass, like the scan before conversion / the direct-read probe.
fn scan(src: &Path) -> String {
    let t = Instant::now();
    let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let images = if ext == "rar" {
        unrar::Archive::new(src)
            .open_for_listing()
            .expect("list")
            .filter_map(|e| e.ok())
            .filter(|e| e.is_file() && is_image(&e.filename.to_string_lossy()))
            .count()
    } else {
        let reader = sevenz_rust2::ArchiveReader::open(src, Default::default()).expect("7z open");
        reader.archive().files.iter().filter(|f| !f.is_directory && is_image(&f.name)).count()
    };
    format!("images={images} scan_s={:.3}", t.elapsed().as_secs_f64())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let src = Path::new(&args[1]);
    let mode = args[2].as_str();
    let start = Instant::now();
    let line = match mode {
        "convert-disk" => {
            let out = Path::new(&args[3]).join("out.zip");
            let f = std::fs::File::create(&out).expect("create");
            let sink = Box::new(ZipSink { zw: zip::ZipWriter::new(std::io::BufWriter::new(f)), total: 0 });
            let (t, total) = run_sequential(src, sink, start);
            let secs = start.elapsed().as_secs_f64();
            let _ = std::fs::remove_file(&out);
            format!(
                "pages={} first_page_s={:.3} total_s={secs:.3} out_mb={:.1}",
                t.pages,
                t.first_page_s.unwrap_or(-1.0),
                total as f64 / 1e6
            )
        }
        "convert-ram" => {
            let sink = Box::new(ZipSink { zw: zip::ZipWriter::new(Cursor::new(Vec::new())), total: 0 });
            let (t, total) = run_sequential(src, sink, start);
            format!(
                "pages={} first_page_s={:.3} total_s={:.3} out_mb={:.1}",
                t.pages,
                t.first_page_s.unwrap_or(-1.0),
                start.elapsed().as_secs_f64(),
                total as f64 / 1e6
            )
        }
        "pages-ram" => {
            let sink = Box::new(VecSink { pages: Vec::new(), total: 0 });
            let (t, total) = run_sequential(src, sink, start);
            format!(
                "pages={} first_page_s={:.3} total_s={:.3} out_mb={:.1}",
                t.pages,
                t.first_page_s.unwrap_or(-1.0),
                start.elapsed().as_secs_f64(),
                total as f64 / 1e6
            )
        }
        "random" => random(src),
        "scan" => scan(src),
        other => panic!("unknown mode {other}"),
    };
    let m = mem();
    println!(
        "archive={} mode={mode} {line} peak_ws_mb={:.1} peak_private_mb={:.1}",
        src.file_name().unwrap().to_string_lossy(),
        m.peak_ws_mb,
        m.peak_private_mb
    );
}
