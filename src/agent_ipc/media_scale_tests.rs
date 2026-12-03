//! Opt-in §44.9 measurements. These call agent readers directly and use only
//! disposable settings/cache stores; no application or external FFmpeg is run.
use super::*;
use crate::agent_ipc::folder::FolderOptions;
use ffmpeg_the_third as ffmpeg;
use std::collections::HashSet;

#[derive(Default)]
struct Timings {
    elapsed: Duration,
    max_page: Duration,
    pages: usize,
    rows: usize,
}

fn print_measurement(label: &str, timings: &Timings, counts: &MeasurementCounts) {
    eprintln!(
        "media_scale {label}: rows={} pages={} total_ms={:.3} max_page_ms={:.3} ffmpeg_opens={} max_catalogs={} open_catalogs={}",
        timings.rows,
        timings.pages,
        timings.elapsed.as_secs_f64() * 1_000.0,
        timings.max_page.as_secs_f64() * 1_000.0,
        counts.ffmpeg_opens,
        counts.max_catalogs,
        counts.open_catalogs,
    );
    eprintln!(
        "OS file cache is warm or uncontrolled; these measurements do not represent cold HDD reads."
    );
}

fn assert_catalog_bound(counts: &MeasurementCounts) {
    assert!(
        counts.max_catalogs <= 1,
        "more than one catalog was open: {counts:?}"
    );
    assert_eq!(
        counts.open_catalogs, 0,
        "request retained a catalog connection"
    );
}

fn folder_pages(
    f: &Fixture,
    folder: &Path,
    recursive: bool,
    media: bool,
    require_present: bool,
) -> (Vec<FolderItem>, Timings) {
    let mut cursor = None;
    let mut cursors = HashSet::new();
    let mut keys = HashSet::new();
    let mut result = Vec::new();
    let mut timings = Timings::default();
    let start = Instant::now();
    loop {
        let ctx = context(f);
        let page_start = Instant::now();
        let payload = f
            .handlers
            .list_folder_with_options(
                folder.to_string_lossy().into_owned(),
                None,
                None,
                None,
                None,
                FolderOptions {
                    recursive,
                    media,
                    ..Default::default()
                },
                Some(200),
                cursor,
                &ctx,
            )
            .expect("scale list_folder request must succeed without a timeout tool error");
        let duration = page_start.elapsed();
        timings.max_page = timings.max_page.max(duration);
        timings.pages += 1;
        assert!(
            duration < Duration::from_secs(20),
            "list_folder request took {duration:?}"
        );
        let Payload::Folder(page) = payload else {
            panic!("expected folder response")
        };
        assert!(
            !page.items.is_empty(),
            "each request must return at least one row"
        );
        for value in &page.items {
            let item = row(value).clone();
            assert!(
                keys.insert((item.path.clone(), item.subresource.clone())),
                "duplicate folder item"
            );
            if media && matches!(item.kind, FolderKind::Video | FolderKind::Audio) {
                assert!(item.media.is_some(), "media row omitted enrichment status");
                if require_present {
                    assert!(
                        matches!(item.media.as_ref(), Some(FolderMediaField::Present(_))),
                        "generated valid media was unavailable"
                    );
                }
            } else {
                assert!(item.media.is_none(), "baseline unexpectedly enriched media");
            }
            result.push(item);
        }
        cursor = page.cursor;
        let Some(next) = cursor.as_ref() else { break };
        assert!(cursors.insert(next.clone()), "cursor failed to progress");
        assert!(timings.pages <= 3_000, "pagination did not terminate");
    }
    timings.elapsed = start.elapsed();
    timings.rows = result.len();
    (result, timings)
}

fn identities(items: &[FolderItem]) -> Vec<(String, Option<String>, FolderKind)> {
    items
        .iter()
        .map(|item| (item.path.clone(), item.subresource.clone(), item.kind))
        .collect()
}

fn measure_folder(folder: &Path, recursive: bool, synthetic: bool, label: &str) -> Vec<ItemRef> {
    // Fixture owns DataDirOverrideGuard, hence both settings and default_cache_dir
    // are isolated. Reuse this cache only for this dataset's cold/warm pair.
    let f = Fixture::new();
    let (baseline, _) = folder_pages(&f, folder, recursive, false, synthetic);
    if synthetic {
        assert_eq!(
            baseline
                .iter()
                .filter(|item| item.kind == FolderKind::Video)
                .count(),
            3_000
        );
    }
    let expected = identities(&baseline);
    let measurement = Measurement::start();
    let (cold, cold_time) = folder_pages(&f, folder, recursive, true, synthetic);
    let cold_counts = measurement.counts.borrow().clone();
    print_measurement(&format!("{label}/cold-list"), &cold_time, &cold_counts);
    assert_eq!(
        identities(&cold),
        expected,
        "cold list omitted or reordered baseline items"
    );
    assert_catalog_bound(&cold_counts);
    assert!(
        cold_counts.ffmpeg_opens > 0,
        "cold cache did not exercise the actual FFmpeg reader"
    );
    assert!(cold_time.elapsed <= Duration::from_secs(if synthetic { 300 } else { 120 }));
    assert!(cold_time.pages <= if synthetic { 100 } else { 20 });
    drop(measurement);

    let measurement = Measurement::start();
    let (warm, warm_time) = folder_pages(&f, folder, recursive, true, synthetic);
    let warm_counts = measurement.counts.borrow().clone();
    print_measurement(&format!("{label}/warm-list"), &warm_time, &warm_counts);
    assert_eq!(
        identities(&warm),
        expected,
        "warm list omitted or reordered baseline items"
    );
    assert_eq!(warm, cold, "cached media values differ from the cold read");
    assert_catalog_bound(&warm_counts);
    assert_eq!(
        warm_counts.ffmpeg_opens, 0,
        "warm list reopened media through FFmpeg"
    );
    if synthetic {
        assert!(warm_time.max_page <= Duration::from_secs(2));
        assert!(warm_time.elapsed <= Duration::from_secs(60));
    }
    baseline
        .into_iter()
        .filter(|item| matches!(item.kind, FolderKind::Video | FolderKind::Audio))
        .map(|item| ItemRef {
            path: item.path,
            subresource: item.subresource,
        })
        .collect()
}

fn measure_first_fifty(items: Vec<ItemRef>) {
    assert_eq!(
        items.len(),
        50,
        "external fixture needs at least 50 media files"
    );
    // A second fresh Fixture prevents the preceding list from warming this cache.
    let f = Fixture::new();
    for warm in [false, true] {
        let measurement = Measurement::start();
        let mut cursor = None;
        let mut cursors = HashSet::new();
        let mut result = Vec::new();
        let mut timings = Timings::default();
        let start = Instant::now();
        loop {
            let ctx = context(&f);
            let page_start = Instant::now();
            let page = f
                .handlers
                .item_info(items.clone(), Some(50), cursor, &ctx)
                .expect("scale get_item_info must succeed without a timeout tool error");
            let duration = page_start.elapsed();
            timings.max_page = timings.max_page.max(duration);
            timings.pages += 1;
            assert!(
                duration < Duration::from_secs(20),
                "get_item_info request took {duration:?}"
            );
            assert!(!page.items.is_empty(), "get_item_info did not advance");
            for value in &page.items {
                result.push(row(value).item.clone());
            }
            cursor = page.cursor;
            let Some(next) = cursor.as_ref() else { break };
            assert!(
                cursors.insert(next.clone()),
                "get_item_info repeated a cursor"
            );
            assert!(timings.pages <= 50, "get_item_info failed to terminate");
        }
        timings.elapsed = start.elapsed();
        timings.rows = result.len();
        let counts = measurement.counts.borrow().clone();
        print_measurement(
            if warm {
                "external/warm-info50"
            } else {
                "external/cold-info50"
            },
            &timings,
            &counts,
        );
        assert_eq!(
            result, items,
            "get_item_info lost, duplicated, or reordered input rows"
        );
        assert_catalog_bound(&counts);
        if warm {
            assert_eq!(counts.ffmpeg_opens, 0);
        } else {
            assert!(counts.ffmpeg_opens >= 50);
        }
    }
}

#[test]
#[ignore = "§44.9 opt-in measurement; set MIV_MEDIA_META_FOLDER, uses temporary cache and read-only source access"]
fn measure_media_metadata_external_folder() {
    let folder = std::env::var_os("MIV_MEDIA_META_FOLDER")
        .expect("set MIV_MEDIA_META_FOLDER before explicitly running this ignored measurement");
    let folder = PathBuf::from(folder);
    assert!(
        folder.is_absolute() && folder.is_dir(),
        "MIV_MEDIA_META_FOLDER must name an existing absolute directory"
    );
    let items = measure_folder(&folder, false, false, "external");
    measure_first_fifty(items.into_iter().take(50).collect());
}

fn drain_encoder(
    encoder: &mut ffmpeg::codec::encoder::video::Encoder,
    output: &mut ffmpeg::format::context::Output,
    stream_index: usize,
    mux_time_base: ffmpeg::Rational,
) {
    loop {
        let mut packet = ffmpeg::Packet::empty();
        match encoder.receive_packet(&mut packet) {
            Ok(()) => {
                packet.set_stream(stream_index);
                packet.rescale_ts((1, 25), mux_time_base);
                packet.write_interleaved(output).unwrap();
            }
            Err(ffmpeg::Error::Other { errno: 11 }) | Err(ffmpeg::Error::Eof) => break,
            Err(error) => panic!("generated MPEG4 packet failed: {error}"),
        }
    }
}

fn write_seed_mp4(path: &Path) {
    ffmpeg::init().unwrap();
    let codec = ffmpeg::codec::encoder::find(ffmpeg::codec::Id::MPEG4)
        .expect("bundled FFmpeg must support MPEG4 encoding for this measurement");
    let mut output = ffmpeg::format::output_as(path, "mp4").unwrap();
    let global_header = output
        .format()
        .flags()
        .contains(ffmpeg::format::flag::Flags::GLOBAL_HEADER);
    let mut encoder = ffmpeg::codec::context::Context::new_with_codec(codec)
        .encoder()
        .video()
        .unwrap();
    encoder.set_width(16);
    encoder.set_height(16);
    encoder.set_format(ffmpeg::format::Pixel::YUV420P);
    encoder.set_time_base((1, 25));
    encoder.set_frame_rate(Some((25, 1)));
    encoder.set_gop(1);
    encoder.set_max_b_frames(0);
    encoder.set_bit_rate(64_000);
    if global_header {
        encoder.set_flags(ffmpeg::codec::flag::Flags::GLOBAL_HEADER);
    }
    let mut encoder = encoder.open_as(codec).unwrap();
    let stream_index = {
        let mut stream = output.add_stream(codec).unwrap();
        stream.set_time_base((1, 25));
        stream.set_rate((25, 1));
        stream.copy_parameters_from_context(&encoder);
        stream.index()
    };
    output.write_header().unwrap();
    let mux_time_base = output.stream(stream_index).unwrap().time_base();
    for index in 0..3 {
        let mut frame = ffmpeg::util::frame::Video::new(ffmpeg::format::Pixel::YUV420P, 16, 16);
        frame.data_mut(0).fill(64 + index as u8 * 16);
        frame.data_mut(1).fill(128);
        frame.data_mut(2).fill(128);
        frame.set_pts(Some(index));
        encoder.send_frame(&frame).unwrap();
        drain_encoder(&mut encoder, &mut output, stream_index, mux_time_base);
    }
    encoder.send_eof().unwrap();
    drain_encoder(&mut encoder, &mut output, stream_index, mux_time_base);
    output.write_trailer().unwrap();
}

fn remux_tagged_copy(seed: &Path, destination: &Path, index: usize) {
    let mut input = ffmpeg::format::input(seed).unwrap();
    let mut output = ffmpeg::format::output_as(destination, "mp4").unwrap();
    let codec = ffmpeg::codec::encoder::find(ffmpeg::codec::Id::MPEG4).unwrap();
    let input_time_base = input.stream(0).unwrap().time_base();
    {
        let mut stream = output.add_stream(codec).unwrap();
        stream.set_parameters(input.stream(0).unwrap().parameters());
        stream.set_time_base(input_time_base);
    }
    let mut metadata = ffmpeg::Dictionary::new();
    metadata.set("title", &format!("Title {index:04}"));
    metadata.set("artist", &format!("Artist {}", index % 31));
    metadata.set("album", &format!("Album {}", index % 17));
    metadata.set("genre", &format!("Genre {}", index % 7));
    metadata.set(
        "date",
        &format!("2025{:02}{:02}", index % 12 + 1, index % 28 + 1),
    );
    metadata.set("comment", &format!("https://example.invalid/watch/{index}"));
    metadata.set(
        "description",
        &format!("Description {index}: {}", "字".repeat(index % 2_500)),
    );
    output.set_metadata(metadata);
    output.write_header().unwrap();
    let output_time_base = output.stream(0).unwrap().time_base();
    for packet in input.packets() {
        let (_, mut packet) = packet.unwrap();
        packet.set_stream(0);
        packet.rescale_ts(input_time_base, output_time_base);
        packet.set_position(-1);
        packet.write_interleaved(&mut output).unwrap();
    }
    output.write_trailer().unwrap();
}

#[test]
#[ignore = "§44.9 creates 6000 temporary MP4 files and measures real agent cold/warm media reads"]
fn measure_media_metadata_generated_3000() {
    let source = tempfile::tempdir().unwrap();
    let seed = source.path().join("seed.mp4");
    let flat = source.path().join("flat");
    let recursive = source.path().join("recursive");
    std::fs::create_dir_all(&flat).unwrap();
    std::fs::create_dir_all(&recursive).unwrap();
    write_seed_mp4(&seed);
    let mut sizes = HashSet::new();
    for index in 0..3_000 {
        let name = format!("clip_{index:04}.mp4");
        let path = flat.join(&name);
        remux_tagged_copy(&seed, &path, index);
        sizes.insert(std::fs::metadata(&path).unwrap().len());
        let child = recursive.join(format!("group_{:03}", index / 10));
        std::fs::create_dir_all(&child).unwrap();
        std::fs::copy(&path, child.join(name)).unwrap();
    }
    assert!(
        sizes.len() > 100,
        "generated files must vary in metadata size"
    );
    measure_folder(&flat, false, true, "generated-flat3000");
    measure_folder(&recursive, true, true, "generated-recursive3000");
}
