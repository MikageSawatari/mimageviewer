//! Surface-free DX12 upload experiment; no application/data-directory initialization.

use std::{error::Error, hint::black_box, path::PathBuf, time::Instant};

use serde::Serialize;
use wgpu::util::StagingBelt;

type SpikeResult<T> = Result<T, Box<dyn Error>>;
const ITERATIONS: usize = 12;
const WARMUP: usize = 2;
const MIB: u64 = 1024 * 1024;
const RANDOM_SEED: u32 = 0x9260_1355;
const SIZES: [(u32, u32); 2] = [(6000, 4500), (7680, 5760)];
// Both wgpu alignments are powers of two, so their maximum satisfies both.
const DIRECT_BELT_ALIGNMENT: u64 =
    if wgpu::COPY_BUFFER_ALIGNMENT > wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as u64 {
        wgpu::COPY_BUFFER_ALIGNMENT
    } else {
        wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as u64
    };

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum BeltPath {
    ViaBuffer,
    Direct,
}

#[derive(Clone, Copy)]
struct BeltConfig {
    path: BeltPath,
    chunk_bytes: u64,
}

fn main() {
    if let Err(error) = run() {
        eprintln!("texture_upload_spike: {error}");
        std::process::exit(1);
    }
}

fn output_path() -> SpikeResult<Option<PathBuf>> {
    let mut out = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--help" || arg == "-h" {
            println!(
                "texture_upload_spike [--out <path>]\nDX12, no window; console only unless --out is supplied."
            );
            std::process::exit(0);
        } else if arg == "--out" && out.is_none() {
            let path = args.next().ok_or("--out requires a file path")?;
            if path.is_empty() || path == "--out" || path == "--help" {
                return Err("--out requires a file path".into());
            }
            out = Some(PathBuf::from(path));
        } else {
            return Err(format!("unknown or repeated argument: {}", arg.to_string_lossy()).into());
        }
    }
    Ok(out)
}

#[derive(Clone, Copy, Serialize)]
struct Layout {
    width: u32,
    height: u32,
    row_bytes: u32,
    padded_row_bytes: u32,
    rgba_bytes: u64,
    padded_bytes: u64,
    mip_level_count: u32,
}

impl Layout {
    fn new(width: u32, height: u32) -> Self {
        let row_bytes = width * 4;
        let padded_row_bytes = row_bytes.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        Self {
            width,
            height,
            row_bytes,
            padded_row_bytes,
            rgba_bytes: u64::from(row_bytes) * u64::from(height),
            padded_bytes: u64::from(padded_row_bytes) * u64::from(height),
            mip_level_count: egui_wgpu::mip_level_count(width, height),
        }
    }

    fn extent(self, rows: u32) -> wgpu::Extent3d {
        wgpu::Extent3d {
            width: self.width,
            height: rows,
            depth_or_array_layers: 1,
        }
    }
}

#[derive(Clone, Copy, Serialize)]
struct Band {
    y: u32,
    rows: u32,
}

fn counted_bands(height: u32, count: u32) -> Vec<Band> {
    (0..count)
        .map(|i| {
            let y = height * i / count;
            Band {
                y,
                rows: height * (i + 1) / count - y,
            }
        })
        .collect()
}

fn belt_bands(layout: Layout, chunk_bytes: u64) -> Vec<Band> {
    let rows = (chunk_bytes / u64::from(layout.padded_row_bytes)) as u32;
    (0..layout.height)
        .step_by(rows as usize)
        .map(|y| Band {
            y,
            rows: rows.min(layout.height - y),
        })
        .collect()
}

fn random_rgba(layout: Layout) -> Vec<u8> {
    let mut state = RANDOM_SEED;
    let mut bytes = vec![0; layout.rgba_bytes as usize];
    for pixel in bytes.chunks_exact_mut(4) {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        pixel.copy_from_slice(&state.to_le_bytes());
    }
    bytes
}

fn create_texture(device: &wgpu::Device, layout: Layout) -> wgpu::Texture {
    // Match egui-wgpu's mipmapped managed RGBA8 texture, including view_formats.
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("texture_upload_spike"),
        size: layout.extent(layout.height),
        mip_level_count: layout.mip_level_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[wgpu::TextureFormat::Rgba8Unorm],
    })
}

fn target(texture: &wgpu::Texture, y: u32) -> wgpu::TexelCopyTextureInfo<'_> {
    wgpu::TexelCopyTextureInfo {
        texture,
        mip_level: 0,
        origin: wgpu::Origin3d { x: 0, y, z: 0 },
        aspect: wgpu::TextureAspect::All,
    }
}

fn source_band(source: &[u8], layout: Layout, band: Band) -> &[u8] {
    let begin = band.y as usize * layout.row_bytes as usize;
    &source[begin..begin + band.rows as usize * layout.row_bytes as usize]
}

fn copy_padded(destination: &mut wgpu::BufferViewMut, source: &[u8], layout: Layout) {
    if layout.row_bytes == layout.padded_row_bytes {
        destination.copy_from_slice(source);
    } else {
        // wgpu 30 mapped writes are write-only; BufferViewMut has no DerefMut.
        for (row, src) in source.chunks_exact(layout.row_bytes as usize).enumerate() {
            let begin = row * layout.padded_row_bytes as usize;
            destination
                .slice(begin..begin + src.len())
                .copy_from_slice(src);
            destination
                .slice(begin + src.len()..begin + layout.padded_row_bytes as usize)
                .fill(0);
        }
    }
}

#[derive(Clone, Copy, Serialize)]
struct ChunkCounts {
    active: usize,
    closed: usize,
    free: usize,
}

impl ChunkCounts {
    fn total(self) -> usize {
        self.active + self.closed + self.free
    }
}

#[derive(Serialize)]
struct BeltState {
    chunks: Option<ChunkCounts>,
    debug: String,
}

fn belt_state(belt: &StagingBelt) -> BeltState {
    // No public counter API. Preserve Debug snapshots as evidence; parsing is
    // diagnostic only and a future Debug format change can leave counts absent.
    let debug = format!("{belt:?}");
    let count = |field: &str| -> Option<usize> {
        let (_, tail) = debug.split_once(field)?;
        tail.split(|c: char| !c.is_ascii_digit())
            .next()?
            .parse()
            .ok()
    };
    let chunks = (|| {
        Some(ChunkCounts {
            active: count("active_chunks: ")?,
            closed: count("closed_chunks: ")?,
            free: count("free_chunks: ")?,
        })
    })();
    BeltState { chunks, debug }
}

#[derive(Serialize)]
struct Sample {
    iteration: usize,
    warmup: bool,
    cpu_ms: f64,
    create_ms: Option<f64>,
    transfer_ms: Option<f64>,
    submit_ms: Option<f64>,
    poll_wait_ms: Option<f64>,
    recall_ms: Option<f64>,
    belt_before: Option<BeltState>,
    belt_after_submit: Option<BeltState>,
    belt_ready_next: Option<BeltState>,
}

impl Sample {
    fn new(iteration: usize) -> Self {
        Self {
            iteration: iteration + 1,
            warmup: iteration < WARMUP,
            cpu_ms: 0.0,
            create_ms: None,
            transfer_ms: None,
            submit_ms: None,
            poll_wait_ms: None,
            recall_ms: None,
            belt_before: None,
            belt_after_submit: None,
            belt_ready_next: None,
        }
    }
}

#[derive(Serialize)]
struct Stats {
    median: f64,
    min: f64,
    max: f64,
}

fn stats(values: impl Iterator<Item = f64>) -> Option<Stats> {
    let mut values: Vec<_> = values.collect();
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    let n = values.len();
    Some(Stats {
        median: if n % 2 == 0 {
            (values[n / 2 - 1] + values[n / 2]) / 2.0
        } else {
            values[n / 2]
        },
        min: values[0],
        max: values[n - 1],
    })
}

#[derive(Serialize)]
struct Summary {
    cpu_ms: Stats,
    create_ms: Option<Stats>,
    transfer_ms: Option<Stats>,
    submit_ms: Option<Stats>,
    poll_wait_ms: Option<Stats>,
    recall_ms: Option<Stats>,
    peak_belt_chunks: Option<usize>,
    new_belt_chunks_after_first: Option<usize>,
    belt_reuse_verified: Option<bool>,
}

#[derive(Serialize)]
struct Case {
    method: &'static str,
    layout: Layout,
    bands: Vec<Band>,
    chunk_bytes: Option<u64>,
    belt_path: Option<BeltPath>,
    reusable_gpu_buffer_bytes: Option<u64>,
    summary: Summary,
    samples: Vec<Sample>,
}

fn finish_case(
    method: &'static str,
    layout: Layout,
    bands: Vec<Band>,
    belt_config: Option<BeltConfig>,
    samples: Vec<Sample>,
) -> Case {
    let measured = || samples.iter().filter(|sample| !sample.warmup);
    let mut summary = Summary {
        cpu_ms: stats(measured().map(|s| s.cpu_ms)).unwrap(),
        create_ms: stats(measured().filter_map(|s| s.create_ms)),
        transfer_ms: stats(measured().filter_map(|s| s.transfer_ms)),
        submit_ms: stats(measured().filter_map(|s| s.submit_ms)),
        poll_wait_ms: stats(measured().filter_map(|s| s.poll_wait_ms)),
        recall_ms: stats(measured().filter_map(|s| s.recall_ms)),
        peak_belt_chunks: None,
        new_belt_chunks_after_first: None,
        belt_reuse_verified: None,
    };
    if belt_config.is_some() {
        let counts: Option<Vec<_>> = samples
            .iter()
            .map(|s| {
                Some((
                    s.belt_before.as_ref()?.chunks?,
                    s.belt_after_submit.as_ref()?.chunks?,
                    s.belt_ready_next.as_ref()?.chunks?,
                ))
            })
            .collect();
        if let Some(counts) = counts {
            summary.peak_belt_chunks = counts.iter().map(|(_, after, _)| after.total()).max();
            summary.new_belt_chunks_after_first = Some(
                counts
                    .iter()
                    .skip(1)
                    .map(|(before, after, _)| after.total().saturating_sub(before.total()))
                    .sum(),
            );
            summary.belt_reuse_verified = Some(
                counts[0].1.total() > 0
                    && summary.new_belt_chunks_after_first == Some(0)
                    && counts
                        .iter()
                        .all(|(_, after, ready)| ready.free == after.total()),
            );
        } else {
            eprintln!("{method}: StagingBelt chunk counters unavailable; see debug snapshots");
        }
    }
    Case {
        method,
        layout,
        bands,
        chunk_bytes: belt_config.map(|config| config.chunk_bytes),
        belt_path: belt_config.map(|config| config.path),
        reusable_gpu_buffer_bytes: belt_config
            .filter(|config| config.path == BeltPath::ViaBuffer)
            .map(|config| config.chunk_bytes),
        summary,
        samples,
    }
}

fn elapsed(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

fn poll_wait(device: &wgpu::Device) -> SpikeResult<f64> {
    let start = Instant::now();
    device.poll(wgpu::PollType::wait_indefinitely())?;
    Ok(elapsed(start))
}

fn gpu_case(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: Layout,
    source: &[u8],
    method: &'static str,
    band_count: u32,
    belt_config: Option<BeltConfig>,
) -> SpikeResult<Case> {
    let bands = if let Some(config) = belt_config {
        belt_bands(layout, config.chunk_bytes)
    } else {
        counted_bands(layout.height, band_count)
    };
    // The belt and, for the relay path only, its destination buffer survive all iterations.
    let mut belt = belt_config.map(|config| match config.path {
        BeltPath::ViaBuffer => StagingBelt::new(device.clone(), config.chunk_bytes),
        BeltPath::Direct => StagingBelt::new_with_buffer_usages(
            device.clone(),
            config.chunk_bytes,
            wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC,
        ),
    });
    let buffer = belt_config
        .filter(|config| config.path == BeltPath::ViaBuffer)
        .map(|config| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("texture_upload_spike reusable copy destination"),
                size: config.chunk_bytes,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            })
        });
    poll_wait(device)?;
    let mut samples = Vec::with_capacity(ITERATIONS);
    for iteration in 0..ITERATIONS {
        let mut sample = Sample::new(iteration);
        sample.belt_before = belt.as_ref().map(belt_state);
        let cpu_start = Instant::now();
        let texture = create_texture(device, layout);
        let after_create = Instant::now();
        sample.create_ms = Some(after_create.duration_since(cpu_start).as_secs_f64() * 1000.0);
        if method == "create_texture_only" {
            sample.cpu_ms = elapsed(cpu_start);
            // No submit is needed: there are no writes or encoded commands.
        } else {
            let commands = if let Some(belt) = &mut belt {
                let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("texture_upload_spike belt encoder"),
                });
                for &band in &bands {
                    let bytes = u64::from(layout.padded_row_bytes) * u64::from(band.rows);
                    if let Some(buffer) = &buffer {
                        {
                            let mut view = belt.write_buffer(
                                &mut encoder,
                                buffer,
                                0,
                                wgpu::BufferSize::new(bytes).unwrap(),
                            );
                            copy_padded(&mut view, source_band(source, layout, band), layout);
                        }
                        // Consume each relay band before the next overwrites this buffer.
                        encoder.copy_buffer_to_texture(
                            wgpu::TexelCopyBufferInfo {
                                buffer,
                                layout: wgpu::TexelCopyBufferLayout {
                                    offset: 0,
                                    bytes_per_row: Some(layout.padded_row_bytes),
                                    rows_per_image: Some(band.rows),
                                },
                            },
                            target(&texture, band.y),
                            layout.extent(band.rows),
                        );
                    } else {
                        let slice = belt.allocate(
                            wgpu::BufferSize::new(bytes).unwrap(),
                            wgpu::BufferSize::new(DIRECT_BELT_ALIGNMENT).unwrap(),
                        );
                        {
                            let mut view = slice.get_mapped_range_mut()?;
                            copy_padded(&mut view, source_band(source, layout, band), layout);
                        } // Release the mapped view before belt.finish().
                        encoder.copy_buffer_to_texture(
                            wgpu::TexelCopyBufferInfo {
                                buffer: slice.buffer(),
                                layout: wgpu::TexelCopyBufferLayout {
                                    offset: slice.offset(),
                                    bytes_per_row: Some(layout.padded_row_bytes),
                                    rows_per_image: Some(band.rows),
                                },
                            },
                            target(&texture, band.y),
                            layout.extent(band.rows),
                        );
                    }
                }
                belt.finish();
                Some(encoder.finish())
            } else {
                for &band in &bands {
                    queue.write_texture(
                        target(&texture, band.y),
                        source_band(source, layout, band),
                        wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(layout.row_bytes),
                            rows_per_image: Some(band.rows),
                        },
                        layout.extent(band.rows),
                    );
                }
                None
            };
            let before_submit = Instant::now();
            sample.transfer_ms =
                Some(before_submit.duration_since(after_create).as_secs_f64() * 1000.0);
            queue.submit(commands);
            let cpu_end = Instant::now();
            sample.submit_ms = Some(cpu_end.duration_since(before_submit).as_secs_f64() * 1000.0);
            sample.cpu_ms = cpu_end.duration_since(cpu_start).as_secs_f64() * 1000.0;
        }
        // Diagnostics, remapping, completion waits and destruction are outside
        // CPU timing. Recall BEFORE poll so mapping callbacks can progress.
        sample.belt_after_submit = belt.as_ref().map(belt_state);
        if let Some(belt) = &mut belt {
            let start = Instant::now();
            belt.recall();
            sample.recall_ms = Some(elapsed(start));
        }
        sample.poll_wait_ms = Some(poll_wait(device)?);
        if let Some(belt) = &mut belt {
            let start = Instant::now();
            belt.recall(); // Drain returned mapped chunks for the next sample.
            sample.recall_ms = Some(sample.recall_ms.unwrap() + elapsed(start));
            sample.belt_ready_next = Some(belt_state(belt));
        }
        drop(texture);
        samples.push(sample);
    }
    Ok(finish_case(method, layout, bands, belt_config, samples))
}

fn cpu_case(layout: Layout, source: &[u8], reuse: bool) -> Case {
    // Touch every destination page outside timing; do not rely on lazy zero pages.
    let mut reusable = if reuse { source.to_vec() } else { Vec::new() };
    black_box(&mut reusable);
    let mut samples = Vec::with_capacity(ITERATIONS);
    for iteration in 0..ITERATIONS {
        let mut sample = Sample::new(iteration);
        let start = Instant::now();
        let fresh;
        if reuse {
            reusable.copy_from_slice(black_box(source));
            black_box(&reusable);
        } else {
            // Allocation + initialization copy, without an extra zero-fill.
            fresh = black_box(source).to_vec();
            black_box(&fresh);
        }
        sample.cpu_ms = elapsed(start);
        // The fresh Vec stays alive until this iteration ends (drop excluded).
        samples.push(sample);
    }
    finish_case(
        if reuse {
            "cpu_copy_reused_pages"
        } else {
            "cpu_copy_fresh_vec"
        },
        layout,
        Vec::new(),
        None,
        samples,
    )
}

fn print_case(case: &Case) {
    let s = &case.summary;
    let median = |stats: &Option<Stats>| {
        stats
            .as_ref()
            .map_or("-".to_owned(), |s| format!("{:.3}", s.median))
    };
    println!(
        "{:4}x{:<4} {:27} {:9.3} {:9.3} {:9.3} {:>9} {:>9} {:>9} {:>9} {:>9} {:>9}",
        case.layout.width,
        case.layout.height,
        case.method,
        s.cpu_ms.median,
        s.cpu_ms.min,
        s.cpu_ms.max,
        median(&s.create_ms),
        median(&s.transfer_ms),
        median(&s.submit_ms),
        median(&s.poll_wait_ms),
        s.poll_wait_ms
            .as_ref()
            .map_or("-".to_owned(), |s| format!("{:.3}", s.min)),
        s.poll_wait_ms
            .as_ref()
            .map_or("-".to_owned(), |s| format!("{:.3}", s.max))
    );
    if case.chunk_bytes.is_some() {
        println!(
            "  belt: peak_chunks={:?} new_chunks_after_first={:?} reuse_verified={:?} recall_median_ms={}",
            s.peak_belt_chunks,
            s.new_belt_chunks_after_first,
            s.belt_reuse_verified,
            median(&s.recall_ms)
        );
    }
}

fn run() -> SpikeResult<()> {
    let out = output_path()?;
    let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
    descriptor.backends = wgpu::Backends::DX12;
    let instance = wgpu::Instance::new(descriptor);
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        force_fallback_adapter: false,
        compatible_surface: None,
        // Standalone measurement does not expose adapter limits to untrusted content.
        apply_limit_buckets: false,
    }))?;
    let info = adapter.get_info();
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("texture_upload_spike"),
        required_limits: wgpu::Limits::default(),
        ..Default::default()
    }))?;
    println!(
        "adapter={} backend={:?} device_type={:?} driver={} driver_info={}",
        info.name, info.backend, info.device_type, info.driver, info.driver_info
    );
    println!(
        "iterations={ITERATIONS} discarded={WARMUP} measured={} seed={RANDOM_SEED:08X}",
        ITERATIONS - WARMUP
    );
    println!(
        "CPU includes texture creation + transfer/encoding + submit; no mip generation, no GPU wait."
    );
    println!(
        "Belt write_buffer includes staging -> reusable GPU buffer -> texture; recall is outside CPU timing."
    );
    println!(
        "Belt direct uses allocate (MAP_WRITE|COPY_SRC) -> texture; allocation alignment={DIRECT_BELT_ALIGNMENT}."
    );
    println!(
        "size      method                       cpu_med   cpu_min   cpu_max create_med xfer_med submit_med wait_med  wait_min  wait_max (ms)"
    );
    let mut cases = Vec::new();
    for (width, height) in SIZES {
        let layout = Layout::new(width, height);
        let rgba = random_rgba(layout);
        println!(
            "image={}x{} rgba_bytes={} row_bytes={} padded_row_bytes={} mips={}",
            width,
            height,
            layout.rgba_bytes,
            layout.row_bytes,
            layout.padded_row_bytes,
            layout.mip_level_count
        );
        for (method, bands, chunk) in [
            ("create_texture_only", 1, None),
            ("write_texture_full", 1, None),
            ("write_texture_4_bands", 4, None),
            ("write_texture_16_bands", 16, None),
            (
                "belt_16_MiB",
                1,
                Some(BeltConfig {
                    path: BeltPath::ViaBuffer,
                    chunk_bytes: 16 * MIB,
                }),
            ),
            (
                "belt_64_MiB",
                1,
                Some(BeltConfig {
                    path: BeltPath::ViaBuffer,
                    chunk_bytes: 64 * MIB,
                }),
            ),
            (
                "belt_direct_16_MiB",
                1,
                Some(BeltConfig {
                    path: BeltPath::Direct,
                    chunk_bytes: 16 * MIB,
                }),
            ),
            (
                "belt_direct_64_MiB",
                1,
                Some(BeltConfig {
                    path: BeltPath::Direct,
                    chunk_bytes: 64 * MIB,
                }),
            ),
        ] {
            let case = gpu_case(&device, &queue, layout, &rgba, method, bands, chunk)?;
            print_case(&case);
            cases.push(case);
        }
        for reuse in [true, false] {
            let case = cpu_case(layout, &rgba, reuse);
            print_case(&case);
            cases.push(case);
        }
    }
    let report = serde_json::json!({
        "schema_version": 1,
        "adapter": { "name": info.name, "backend": format!("{:?}", info.backend),
            "device_type": format!("{:?}", info.device_type), "driver": info.driver,
            "driver_info": info.driver_info, "vendor": info.vendor, "device": info.device },
        "conditions": {
            "backend_requested": "DX12", "power_preference": "HighPerformance", "surface": false,
            "iterations": ITERATIONS, "warmup_discarded": WARMUP, "measured": ITERATIONS - WARMUP,
            "seed_u32": RANDOM_SEED, "random_generator": "xorshift32; little-endian bytes",
            "device_limits": format!("{:?}", device.limits()),
            "format": "Rgba8Unorm", "usage": "TEXTURE_BINDING | COPY_DST | RENDER_ATTACHMENT",
            "view_formats": ["Rgba8Unorm"], "mip_generation": false,
            "cpu_interval": "create_texture + transfer/encode/finish + queue.submit; excludes poll, recall, diagnostics, destruction",
            "belt_path": "StagingBelt::write_buffer -> reusable COPY_DST|COPY_SRC buffer -> copy_buffer_to_texture",
            "belt_direct_path": "StagingBelt::new_with_buffer_usages(MAP_WRITE|COPY_SRC) + allocate -> copy_buffer_to_texture",
            "belt_direct_allocation_alignment": DIRECT_BELT_ALIGNMENT,
            "belt_repack": "256-byte rows; row copies and zero padding included in transfer_ms",
            "belt_chunk_counts_source": "StagingBelt Debug; original snapshots retained",
            "poll_wait_interval": "Device::poll(wait_indefinitely); includes remapping callbacks for belt",
            "cpu_copy_fresh_vec": "allocation + initialization copy; deallocation excluded",
            "allocator_note": "fresh Vec is a fresh allocation request; allocator/OS may reuse pages",
            "logical_cores": std::thread::available_parallelism().ok().map(|n| n.get()),
        },
        "cases": cases,
    });
    if let Some(path) = out {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, serde_json::to_vec_pretty(&report)?)?;
        println!("json={}", path.display());
    }
    Ok(())
}
