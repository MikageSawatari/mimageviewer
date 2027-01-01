use super::*;
fn decode(
    r: &mut (impl Read + Seek),
    ext: &str,
    limits: Limits,
    workload: Workload,
    cancel: Option<&AtomicBool>,
) -> Result<Raster> {
    super::decode(r, ext, limits, &mut Ticket::new(workload, cancel))
}
fn embedded_preview(
    r: &mut (impl Read + Seek),
    ext: &str,
    limits: Limits,
    workload: Workload,
    cancel: Option<&AtomicBool>,
) -> Result<Raster> {
    super::embedded_preview(r, ext, limits, &mut Ticket::new(workload, cancel))
}

use std::io::Write;

pub(crate) const PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0,
    0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 120, 156, 99, 224, 81, 178, 248, 15, 0, 2,
    10, 1, 102, 120, 104, 41, 51, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

fn u16be(out: &mut Vec<u8>, v: u16) {
    out.extend(v.to_be_bytes());
}
fn u32be(out: &mut Vec<u8>, v: u32) {
    out.extend(v.to_be_bytes());
}
fn u64be(out: &mut Vec<u8>, v: u64) {
    out.extend(v.to_be_bytes());
}
fn section(out: &mut Vec<u8>, version: u16, data: &[u8]) {
    if version == 2 {
        u64be(out, data.len() as u64)
    } else {
        u32be(out, data.len() as u32)
    }
    out.extend(data);
}
fn resource(id: u16, data: &[u8]) -> Vec<u8> {
    let mut r = b"8BIM".to_vec();
    u16be(&mut r, id);
    r.extend([0, 0]);
    u32be(&mut r, data.len() as u32);
    r.extend(data);
    if data.len() % 2 != 0 {
        r.push(0);
    }
    r
}
fn psd(
    version: u16,
    dims: [u32; 2],
    channels: u16,
    depth: u16,
    mode: u16,
    color: &[u8],
    resources: &[u8],
    layer: &[u8],
    compressed: &[u8],
) -> Vec<u8> {
    let mut p = b"8BPS".to_vec();
    u16be(&mut p, version);
    p.extend([0; 6]);
    u16be(&mut p, channels);
    u32be(&mut p, dims[1]);
    u32be(&mut p, dims[0]);
    u16be(&mut p, depth);
    u16be(&mut p, mode);
    section(&mut p, 1, color);
    section(&mut p, 1, resources);
    section(&mut p, version, layer);
    p.extend(compressed);
    p
}
pub(crate) fn psd_fixture() -> Vec<u8> {
    psd(1, [1, 1], 3, 8, 3, &[], &[], &[], &[0, 0, 12, 34, 56])
}
fn read(data: &[u8], ext: &str) -> Result<Raster> {
    decode(
        &mut Cursor::new(data),
        ext,
        Limits::new(Some(4096)),
        Workload::Display,
        None,
    )
}
fn pixels(data: &[u8], ext: &str) -> Vec<u8> {
    read(data, ext).unwrap().image.into_rgba8().into_raw()
}
#[test]
fn editor_psd_all_compressions_depths_and_versions() {
    for version in [1, 2] {
        for (depth, raw, pred, first) in [
            (8, vec![64, 255], vec![64, 191], 64),
            (16, vec![0x40, 0, 0xff, 0xff], vec![0x40, 0, 0xbf, 0xff], 64),
            (
                32,
                vec![0x3e, 0x80, 0, 0, 0x3f, 0x80, 0, 0],
                vec![0x3e, 1, 0x41, 0, 0x80, 0, 0, 0],
                137,
            ),
        ] {
            for compression in 0..4 {
                let mut compressed = Vec::new();
                u16be(&mut compressed, compression);
                match compression {
                    0 => compressed.extend(&raw),
                    1 => {
                        if version == 1 {
                            u16be(&mut compressed, (raw.len() + 1) as u16);
                        } else {
                            u32be(&mut compressed, (raw.len() + 1) as u32);
                        }
                        compressed.push((raw.len() - 1) as u8);
                        compressed.extend(&raw);
                    }
                    2 | 3 => {
                        let mut z = flate2::write::ZlibEncoder::new(
                            Vec::new(),
                            flate2::Compression::fast(),
                        );
                        z.write_all(if compression == 2 { &raw } else { &pred })
                            .unwrap();
                        compressed.extend(z.finish().unwrap());
                    }
                    _ => unreachable!(),
                }
                let input = psd(version, [2, 1], 1, depth, 1, &[], &[], &[], &compressed);
                assert_eq!(
                    pixels(&input, "psd"),
                    [first, first, first, 255, 255, 255, 255, 255],
                    "{version}/{depth}/{compression}"
                );
            }
        }
    }
}
#[test]
fn editor_psd_modes_alpha_and_no_composite() {
    assert_eq!(
        pixels(
            &psd(1, [2, 1], 1, 1, 0, &[], &[], &[], &[0, 0, 0x40]),
            "psd"
        ),
        [255, 255, 255, 255, 0, 0, 0, 255]
    );
    assert_eq!(
        pixels(&psd(1, [1, 1], 1, 8, 8, &[], &[], &[], &[0, 0, 67]), "psd"),
        [67, 67, 67, 255]
    );
    let bad_icc = resource(1039, &[0; 128]);
    assert_eq!(
        pixels(
            &psd(
                1,
                [1, 1],
                4,
                8,
                4,
                &[],
                &bad_icc,
                &[],
                &[0, 0, 255, 128, 0, 128]
            ),
            "psd"
        ),
        [128, 64, 0, 255]
    );
    let mut palette = [0; 768];
    palette[7] = 12;
    palette[263] = 34;
    palette[519] = 56;
    assert_eq!(
        pixels(
            &psd(1, [1, 1], 1, 8, 2, &palette, &[], &[], &[0, 0, 7]),
            "psd"
        ),
        [12, 34, 56, 255]
    );
    assert_eq!(
        pixels(
            &psd(1, [1, 1], 4, 8, 4, &[], &[], &[], &[0, 0, 255, 128, 0, 128]),
            "psd"
        ),
        [128, 64, 0, 255]
    );
    assert_eq!(
        pixels(
            &psd(1, [1, 1], 3, 8, 9, &[], &[], &[], &[0, 0, 255, 128, 128]),
            "psd"
        ),
        [255, 255, 255, 255]
    );
    for (count, expected) in [(1i16, [255, 128, 128, 255]), (-1, [255, 2, 2, 128])] {
        let mut layer = vec![0, 0, 0, 2];
        layer.extend(count.to_be_bytes());
        layer.extend([0; 4]);
        assert_eq!(
            pixels(
                &psd(
                    1,
                    [1, 1],
                    4,
                    8,
                    3,
                    &[],
                    &[],
                    &layer,
                    &[0, 0, 255, 128, 128, 128]
                ),
                "psd"
            ),
            expected
        );
    }
    let no = psd(
        1,
        [1, 1],
        3,
        8,
        3,
        &[],
        &resource(1057, &[0, 0, 0, 1, 0]),
        &[],
        &[0, 0, 255, 255, 255],
    );
    assert!(matches!(read(&no, "psd"), Err(Error::NoComposite)));
    assert!(matches!(
        plan(
            &mut Cursor::new(no),
            "psd",
            Limits::new(None),
            Workload::Display,
            None
        ),
        Err(Error::NoComposite)
    ));
}
#[test]
fn editor_psd_truncation_and_bounds() {
    let data = psd_fixture();
    for n in 0..data.len() {
        assert!(read(&data[..n], "psd").is_err());
    }
    assert!(matches!(
        read(
            &psd(2, [300_000, 300_000], 3, 8, 3, &[], &[], &[], &[0, 0, 0]),
            "psb"
        ),
        Err(Error::TooLarge)
    ));
    let rle = psd(
        1,
        [1, 1],
        1,
        8,
        1,
        &[],
        &[],
        &[],
        &[0, 1, 0, 4, 128, 128, 0, 17],
    );
    assert_eq!(pixels(&rle, "psd"), [17, 17, 17, 255]);
    let mut bad = data;
    bad[26..30].copy_from_slice(&u32::MAX.to_be_bytes());
    assert!(read(&bad, "psd").is_err());
}
fn sql_file(db: &rusqlite::Connection, wal: bool) -> Vec<u8> {
    let bytes = db.serialize(rusqlite::DatabaseName::Main).unwrap();
    let mut data = bytes.to_vec();
    if wal {
        data[18] = 2;
        data[19] = 2;
    }
    let mut out = b"CSFCHUNK".to_vec();
    u64be(&mut out, 24 + 16 + data.len() as u64);
    u64be(&mut out, 24);
    out.extend(b"CHNKSQLi");
    u64be(&mut out, data.len() as u64);
    out.extend(data);
    out
}
fn clip_fixture() -> Vec<u8> {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE CanvasPreview(ImageData BLOB); CREATE TABLE Canvas(CanvasWidth, CanvasHeight, CanvasUnit, CanvasResolution); INSERT INTO Canvas VALUES(25.4,50.8,2,100);").unwrap();
    db.execute("INSERT INTO CanvasPreview VALUES(?1)", [PNG])
        .unwrap();
    sql_file(&db, true)
}
#[test]
fn editor_clip_preview_mm_wal_and_schema_rejection() {
    let data = clip_fixture();
    let picture = read(&data, "clip").unwrap();
    assert_eq!(picture.image.into_rgba8().into_raw(), [12, 34, 56, 255]);
    assert_eq!(
        picture.preview,
        Some(EmbeddedPreview {
            original: Some([100, 200])
        })
    );
    let hex = PNG.iter().map(|b| format!("{b:02x}")).collect::<String>();
    for sql in [
        format!("CREATE VIEW CanvasPreview AS SELECT x'{hex}' AS ImageData"),
        format!(
            "CREATE VIRTUAL TABLE CanvasPreview USING fts5(ImageData UNINDEXED); INSERT INTO CanvasPreview VALUES(x'{hex}')"
        ),
        format!(
            "CREATE TABLE CanvasPreview(ImageData BLOB GENERATED ALWAYS AS (x'{hex}') VIRTUAL, ordinary INTEGER); INSERT INTO CanvasPreview(ordinary) VALUES(1)"
        ),
    ] {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(&sql).unwrap();
        let stored: Vec<u8> = db
            .query_row("SELECT ImageData FROM CanvasPreview", [], |r| r.get(0))
            .unwrap();
        assert_eq!(stored, PNG);
        assert!(read(&sql_file(&db, false), "clip").is_err());
    }
    let mut bad = data;
    bad[40] = 0;
    assert!(read(&bad, "clip").is_err());
}
fn u16le(out: &mut Vec<u8>, v: u16) {
    out.extend(v.to_le_bytes());
}
fn u32le(out: &mut Vec<u8>, v: u32) {
    out.extend(v.to_le_bytes());
}
// ZIP headers are constructed independently of the reader. The descriptor
// variant leaves local sizes unset and uses a ZIP64 extra with ordinary sizes.
fn zip_fixture(entries: &[(&[u8], &[u8])], descriptor: bool) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for &(name, data) in entries {
        let offset = out.len() as u32;
        let mut crc = flate2::Crc::new();
        crc.update(data);
        let crc = crc.sum();
        let packed = if descriptor {
            let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
            z.write_all(data).unwrap();
            z.finish().unwrap()
        } else {
            data.to_vec()
        };
        let flags = if descriptor { 8 } else { 0 };
        let method = if descriptor { 8 } else { 0 };
        out.extend(b"PK\x03\x04");
        u16le(&mut out, 20);
        u16le(&mut out, flags);
        u16le(&mut out, method);
        out.extend([0; 4]);
        for v in [crc, packed.len() as u32, data.len() as u32] {
            u32le(&mut out, if descriptor { 0 } else { v });
        }
        u16le(&mut out, name.len() as u16);
        u16le(&mut out, 0);
        out.extend(name);
        out.extend(&packed);
        if descriptor {
            out.extend(b"PK\x07\x08");
            u32le(&mut out, crc);
            u32le(&mut out, packed.len() as u32);
            u32le(&mut out, data.len() as u32);
        }
        central.extend(b"PK\x01\x02");
        u16le(&mut central, 20);
        u16le(&mut central, 20);
        u16le(&mut central, flags);
        u16le(&mut central, method);
        central.extend([0; 4]);
        u32le(&mut central, crc);
        u32le(&mut central, packed.len() as u32);
        u32le(&mut central, data.len() as u32);
        u16le(&mut central, name.len() as u16);
        u16le(&mut central, if descriptor { 4 } else { 0 });
        central.extend([0; 10]);
        u32le(&mut central, offset);
        central.extend(name);
        if descriptor {
            central.extend([1, 0, 0, 0]);
        }
    }
    let start = out.len() as u32;
    out.extend(&central);
    out.extend(b"PK\x05\x06");
    out.extend([0; 4]);
    u16le(&mut out, entries.len() as u16);
    u16le(&mut out, entries.len() as u16);
    u32le(&mut out, central.len() as u32);
    u32le(&mut out, start);
    u16le(&mut out, 0);
    out
}
#[test]
fn editor_zip_composite_and_preview() {
    for descriptor in [false, true] {
        let bytes = zip_fixture(&[(b"mergedimage.png", PNG)], descriptor);
        assert_eq!(pixels(&bytes, "kra"), [12, 34, 56, 255]);
        assert_eq!(
            plan(
                &mut Cursor::new(&bytes),
                "ora",
                Limits::new(None),
                Workload::Display,
                None
            )
            .unwrap()
            .dimensions,
            [1, 1]
        );
    }
    for (ext, name, xml, contents) in [
        (
            "kra",
            b"preview.png".as_slice(),
            b"maindoc.xml".as_slice(),
            br#"<DOC><IMAGE width="20" height="40"/></DOC>"#.as_slice(),
        ),
        (
            "ora",
            b"Thumbnails/thumbnail.png".as_slice(),
            b"stack.xml".as_slice(),
            br#"<image w="20" h="40"/>"#.as_slice(),
        ),
    ] {
        let bytes = zip_fixture(&[(name, PNG), (xml, contents)], false);
        assert!(matches!(read(&bytes, ext), Err(Error::NoComposite)));
        let result = embedded_preview(
            &mut Cursor::new(bytes),
            ext,
            Limits::new(None),
            Workload::Display,
            None,
        )
        .unwrap();
        assert_eq!(
            result.preview,
            Some(EmbeddedPreview {
                original: Some([20, 40])
            })
        );
    }
}
#[test]
fn editor_zip_rejects_false_count_offsets_sizes_crc_and_zip64() {
    let base = zip_fixture(&[(b"mergedimage.png", PNG)], false);
    let eocd = base.len() - 22;
    let central = u32::from_le_bytes(base[eocd + 16..eocd + 20].try_into().unwrap()) as usize;
    for (pos, value) in [
        (eocd + 8, vec![2, 0, 2, 0]),
        (eocd + 16, u32::MAX.to_le_bytes().to_vec()),
        (eocd + 16, (base.len() as u32).to_le_bytes().to_vec()),
        (eocd + 8, vec![255, 255, 255, 255]),
        (central + 24, 1u32.to_le_bytes().to_vec()),
        (central + 24, u32::MAX.to_le_bytes().to_vec()),
        (central + 16, 0u32.to_le_bytes().to_vec()),
        (central + 20, 1u32.to_le_bytes().to_vec()),
    ] {
        let mut bytes = base.clone();
        bytes[pos..pos + value.len()].copy_from_slice(&value);
        assert!(read(&bytes, "ora").is_err(), "{pos}");
    }
}
#[test]
fn editor_mutations_never_panic() {
    let mut seed = 0xa5c3_2e71u32;
    for (ext, base, count) in [
        ("psd", psd_fixture(), 1000),
        (
            "psb",
            psd(2, [1, 1], 3, 8, 3, &[], &[], &[], &[0, 0, 12, 34, 56]),
            500,
        ),
        ("kra", zip_fixture(&[(b"mergedimage.png", PNG)], true), 800),
        ("ora", zip_fixture(&[(b"mergedimage.png", PNG)], false), 800),
        ("clip", clip_fixture(), 200),
    ] {
        for _ in 0..count {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let mut bytes = base.clone();
            let index = seed as usize % bytes.len();
            bytes[index] ^= (seed >> 24) as u8 | 1;
            let preview = embedded_preview(
                &mut Cursor::new(&bytes),
                ext,
                Limits::new(Some(4096)),
                Workload::Display,
                None,
            );
            if let Ok(raster) = preview {
                assert!(
                    u64::from(raster.image.width()) * u64::from(raster.image.height()) * 4 <= 4096
                );
            }
            if let Ok(raster) = read(&bytes, ext) {
                assert!(
                    u64::from(raster.image.width()) * u64::from(raster.image.height()) * 4 <= 4096
                );
            }
        }
    }
}
#[test]
fn editor_gate_display_cancel_and_error_release() {
    let gate = Gate {
        count: Mutex::new(0),
        ready: Condvar::new(),
    };
    let dims = [8000, 8000];
    let p1 = gate
        .acquire(dims, 0, Workload::Background, None)
        .unwrap()
        .unwrap();
    let p2 = gate
        .acquire(dims, 0, Workload::Background, None)
        .unwrap()
        .unwrap();
    assert!(
        gate.acquire(dims, 0, Workload::Display, None)
            .unwrap()
            .is_none()
    );
    assert!(
        gate.acquire(dims, 0, Workload::FullscreenPrefetch, None)
            .unwrap()
            .is_none()
    );
    let cancel = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let (tx, rx) = std::sync::mpsc::channel();
        let gate_ref = &gate;
        let cancel_ref = &cancel;
        let handle = scope.spawn(move || {
            let result = gate_ref
                .acquire(dims, 0, Workload::Background, Some(cancel_ref))
                .map(|_| ());
            tx.send(()).unwrap();
            result
        });
        assert!(rx.recv_timeout(Duration::from_millis(30)).is_err());
        cancel.store(true, Ordering::Relaxed);
        assert!(matches!(handle.join().unwrap(), Err(Error::Cancelled)));
    });
    drop(p1);
    drop(p2);
    let fail = || -> Result<()> {
        let _permit = gate.acquire(dims, 0, Workload::Background, None)?;
        Err(Error::Corrupt)
    };
    assert!(fail().is_err());
    assert_eq!(*gate.count.lock().unwrap(), 0);
}

const JPEG: &[u8] = &[
    255, 216, 255, 224, 0, 16, 74, 70, 73, 70, 0, 1, 1, 0, 0, 1, 0, 1, 0, 0, 255, 219, 0, 67, 0, 6,
    4, 5, 6, 5, 4, 6, 6, 5, 6, 7, 7, 6, 8, 10, 16, 10, 10, 9, 9, 10, 20, 14, 15, 12, 16, 23, 20,
    24, 24, 23, 20, 22, 22, 26, 29, 37, 31, 26, 27, 35, 28, 22, 22, 32, 44, 32, 35, 38, 39, 41, 42,
    41, 25, 31, 45, 48, 45, 40, 48, 37, 40, 41, 40, 255, 192, 0, 11, 8, 0, 1, 0, 1, 1, 1, 17, 0,
    255, 196, 0, 31, 0, 0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8,
    9, 10, 11, 255, 196, 0, 181, 16, 0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 125, 1, 2, 3, 0,
    4, 17, 5, 18, 33, 49, 65, 6, 19, 81, 97, 7, 34, 113, 20, 50, 129, 145, 161, 8, 35, 66, 177,
    193, 21, 82, 209, 240, 36, 51, 98, 114, 130, 9, 10, 22, 23, 24, 25, 26, 37, 38, 39, 40, 41, 42,
    52, 53, 54, 55, 56, 57, 58, 67, 68, 69, 70, 71, 72, 73, 74, 83, 84, 85, 86, 87, 88, 89, 90, 99,
    100, 101, 102, 103, 104, 105, 106, 115, 116, 117, 118, 119, 120, 121, 122, 131, 132, 133, 134,
    135, 136, 137, 138, 146, 147, 148, 149, 150, 151, 152, 153, 154, 162, 163, 164, 165, 166, 167,
    168, 169, 170, 178, 179, 180, 181, 182, 183, 184, 185, 186, 194, 195, 196, 197, 198, 199, 200,
    201, 202, 210, 211, 212, 213, 214, 215, 216, 217, 218, 225, 226, 227, 228, 229, 230, 231, 232,
    233, 234, 241, 242, 243, 244, 245, 246, 247, 248, 249, 250, 255, 218, 0, 8, 1, 1, 0, 0, 63, 0,
    43, 255, 217,
];
const PNG16: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 16, 6, 0,
    0, 0, 79, 133, 24, 202, 0, 0, 0, 17, 73, 68, 65, 84, 120, 156, 99, 16, 50, 49, 9, 11, 171, 248,
    255, 31, 0, 10, 168, 3, 157, 135, 145, 18, 33, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

#[test]
fn editor_psd_embedded_preview_and_tagged_alpha() {
    let mut thumb = Vec::new();
    for n in [1, 1, 1, 4, 4, JPEG.len() as u32] {
        u32be(&mut thumb, n);
    }
    u16be(&mut thumb, 24);
    u16be(&mut thumb, 1);
    thumb.extend(JPEG);
    let mut resources = resource(1057, &[0, 0, 0, 1, 0]);
    resources.extend(resource(1036, &thumb));
    let data = psd(1, [100, 200], 3, 8, 3, &[], &resources, &[], &[]);
    assert!(matches!(read(&data, "psd"), Err(Error::NoComposite)));
    let decoded = embedded_preview(
        &mut Cursor::new(data),
        "psd",
        Limits::new(None),
        Workload::Display,
        None,
    )
    .unwrap();
    assert_eq!((decoded.image.width(), decoded.image.height()), (1, 1));
    assert_eq!(
        decoded.preview,
        Some(EmbeddedPreview {
            original: Some([100, 200])
        })
    );
    let mut layer = vec![0; 8];
    layer.extend(b"8BIMMt16");
    u32be(&mut layer, 0);
    let data = psd(
        1,
        [1, 1],
        2,
        16,
        1,
        &[],
        &[],
        &layer,
        &[0, 0, 0x80, 0x80, 0x80, 0x80],
    );
    assert_eq!(pixels(&data, "psd"), [2, 2, 2, 128]);
}
#[test]
fn editor_png_sixteen_bit_and_large_preview_bounds() {
    let zip = zip_fixture(&[(b"mergedimage.png", PNG16)], false);
    assert_eq!(pixels(&zip, "kra"), [0x12, 0x34, 0x56, 255]);
    let mut huge = PNG.to_vec();
    huge[16..20].copy_from_slice(&32768u32.to_be_bytes());
    huge[20..24].copy_from_slice(&32768u32.to_be_bytes());
    let db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE CanvasPreview(ImageData BLOB)")
        .unwrap();
    db.execute("INSERT INTO CanvasPreview VALUES(?1)", [huge.as_slice()])
        .unwrap();
    assert!(matches!(
        read(&sql_file(&db, false), "clip"),
        Err(Error::TooLarge)
    ));
}

pub(crate) fn fixture_cases() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("psd", psd_fixture()),
        (
            "psb",
            psd(2, [1, 1], 3, 8, 3, &[], &[], &[], &[0, 0, 12, 34, 56]),
        ),
        ("clip", clip_fixture()),
        ("kra", zip_fixture(&[(b"mergedimage.png", PNG)], true)),
        ("ora", zip_fixture(&[(b"mergedimage.png", PNG)], false)),
    ]
}
#[test]
fn editor_clip_chunk_pointer_and_fallback() {
    let sql = clip_fixture();
    let mut bytes = b"CSFCHUNK".to_vec();
    u64be(&mut bytes, sql.len() as u64 + 56);
    u64be(&mut bytes, 24);
    bytes.extend(b"CHNKHead");
    u64be(&mut bytes, 40);
    bytes.extend([0; 8]);
    u64be(&mut bytes, 80);
    bytes.extend([0; 24]);
    bytes.extend(&sql[24..]);
    assert_eq!(pixels(&bytes, "clip"), [12, 34, 56, 255]);
    bytes[48..56].copy_from_slice(&u64::MAX.to_be_bytes());
    assert_eq!(pixels(&bytes, "clip"), [12, 34, 56, 255]);
}

#[test]
fn editor_psd_needed_channels_ignore_trailing_bytes_and_truncated_extras() {
    let expected = [12, 34, 56, 255];
    for version in [1, 2] {
        let raw = psd(version, [1, 1], 4, 8, 3, &[], &[], &[], &[0, 0, 12, 34, 56]);
        assert_eq!(pixels(&raw, "psd"), expected);
        let mut trailing = raw.clone();
        trailing.extend([99, 88, 77]);
        assert_eq!(pixels(&trailing, "psd"), expected);
        let mut missing = raw;
        missing.pop();
        assert!(read(&missing, "psd").is_err());
        let mut rle = vec![0, 1];
        for n in [2, 2, 2, 500] {
            if version == 1 {
                u16be(&mut rle, n);
            } else {
                u32be(&mut rle, u32::from(n));
            }
        }
        let incomplete_table = rle[..rle.len() - 1].to_vec();
        assert!(
            read(
                &psd(version, [1, 1], 4, 8, 3, &[], &[], &[], &incomplete_table),
                "psd"
            )
            .is_err()
        );
        rle.extend([0, 12, 0, 34, 0, 56]);
        let image = psd(version, [1, 1], 4, 8, 3, &[], &[], &[], &rle);
        assert_eq!(pixels(&image, "psd"), expected);
        let mut trailing = image;
        trailing.extend([7, 8]);
        assert_eq!(pixels(&trailing, "psd"), expected);
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        z.write_all(&[12, 34, 56]).unwrap();
        let payload = z.finish().unwrap();
        for compression in [2, 3] {
            let mut zip = vec![0, compression];
            zip.extend(&payload);
            zip.extend([99, 88]);
            assert_eq!(
                pixels(&psd(version, [1, 1], 4, 8, 3, &[], &[], &[], &zip), "psd"),
                expected
            );
        }
    }
}

#[test]
fn editor_psd_resource_walk_keeps_known_records_and_accepts_foreign_signatures() {
    let image =
        |resources: &[u8]| psd(1, [1, 1], 3, 8, 3, &[], resources, &[], &[0, 0, 12, 34, 56]);
    for sig in [b"MeSa", b"AgHg", b"PHUT", b"DCSR"] {
        let mut foreign = resource(1057, &[0, 0, 0, 1, 0]);
        foreign[..4].copy_from_slice(sig);
        assert_eq!(pixels(&image(&foreign), "psd"), [12, 34, 56, 255]);
        foreign.extend(resource(1057, &[0, 0, 0, 1, 0]));
        assert!(matches!(
            read(&image(&foreign), "psd"),
            Err(Error::NoComposite)
        ));
    }
    let mut known = resource(1057, &[0, 0, 0, 1, 0]);
    known.pop();
    assert!(matches!(
        read(&image(&known), "psd"),
        Err(Error::NoComposite)
    ));
    for malformed in [
        b"????".as_slice(),
        b"8BIM\x04\x21\0\0\xff\xff\xff\xff".as_slice(),
    ] {
        let mut known = resource(1057, &[0, 0, 0, 1, 0]);
        known.extend(malformed);
        assert!(matches!(
            read(&image(&known), "psd"),
            Err(Error::NoComposite)
        ));
        assert_eq!(pixels(&image(malformed), "psd"), [12, 34, 56, 255]);
    }
}
#[test]
fn editor_psd_jpeg_preview_uses_decoder_dimensions_and_bounded_resource_size() {
    for claimed in [JPEG.len() as u32, JPEG.len() as u32 + 50] {
        let mut thumb = Vec::new();
        for n in [1, 99_999, 0, 0, 0, claimed] {
            u32be(&mut thumb, n);
        }
        u16be(&mut thumb, 0);
        u16be(&mut thumb, 0);
        thumb.extend(JPEG);
        if claimed == JPEG.len() as u32 {
            thumb.extend([1, 2, 3]);
        }
        let data = psd(
            1,
            [100, 200],
            3,
            8,
            3,
            &[],
            &resource(1036, &thumb),
            &[],
            &[],
        );
        let out = embedded_preview(
            &mut Cursor::new(data),
            "psd",
            Limits::new(None),
            Workload::Display,
            None,
        )
        .unwrap();
        assert_eq!((out.image.width(), out.image.height()), (1, 1));
    }
}
#[test]
fn editor_psd_tagged_layer_info_starts_with_signed_count() {
    for (tag, depth, raw) in [
        (b"Layr", 8, vec![128, 128]),
        (b"Lr16", 16, vec![128, 128, 128, 128]),
        (b"Lr32", 32, vec![0x3f, 0, 0, 0, 0x3f, 0, 0, 0]),
    ] {
        for version in [1, 2] {
            for count in [1i16, -1] {
                let mut layer = vec![0; if version == 1 { 8 } else { 12 }];
                layer.extend(b"8BIM");
                layer.extend(tag);
                section(&mut layer, version, &count.to_be_bytes());
                let mut body = vec![0, 0];
                body.extend(&raw);
                let out = pixels(
                    &psd(version, [1, 1], 2, depth, 1, &[], &[], &layer, &body),
                    "psd",
                );
                assert_eq!(out[3], if count < 0 { 128 } else { 255 });
            }
        }
    }
}

#[test]
fn editor_clip_input_permit_before_copy_in_decode_and_plan() {
    struct Threshold;
    impl Drop for Threshold {
        fn drop(&mut self) {
            TEST_INPUT_THRESHOLD.with(|s| s.set(None));
        }
    }
    TEST_INPUT_THRESHOLD.with(|s| s.set(Some(1)));
    let _threshold = Threshold;
    struct CheckedReader {
        inner: Cursor<Vec<u8>>,
        acquisitions: usize,
    }
    impl Read for CheckedReader {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.inner.position() >= 40 {
                TEST_ACQUISITIONS.with(|n| assert_eq!(n.get(), self.acquisitions + 1));
            }
            self.inner.read(buf)
        }
    }
    impl Seek for CheckedReader {
        fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
            self.inner.seek(pos)
        }
    }
    let data = clip_fixture();
    for probe in [true, false] {
        let acquisitions = TEST_ACQUISITIONS.with(|n| n.get());
        let mut reader = CheckedReader {
            inner: Cursor::new(data.clone()),
            acquisitions,
        };
        if probe {
            assert_eq!(
                plan(
                    &mut reader,
                    "clip",
                    Limits::new(None),
                    Workload::Background,
                    None
                )
                .unwrap()
                .dimensions,
                [1, 1]
            );
        } else {
            assert_eq!(
                decode(
                    &mut reader,
                    "clip",
                    Limits::new(None),
                    Workload::Background,
                    None
                )
                .unwrap()
                .image
                .into_rgba8()
                .into_raw(),
                [12, 34, 56, 255]
            );
        }
        TEST_ACQUISITIONS.with(|n| assert_eq!(n.get(), acquisitions + 1));
    }
}
#[test]
fn editor_psd_tagged_block_two_or_four_byte_padding() {
    for n in [1usize, 2] {
        for alignment in [2, 4] {
            let mut layer = vec![0; 8];
            layer.extend(b"8BIMabcd");
            u32be(&mut layer, n as u32);
            layer.resize(layer.len() + n.div_ceil(alignment) * alignment, 0);
            layer.extend(b"8BIMMt16");
            u32be(&mut layer, 0);
            let input = psd(
                1,
                [1, 1],
                2,
                16,
                1,
                &[],
                &[],
                &layer,
                &[0, 0, 0x80, 0x80, 0x80, 0x80],
            );
            assert_eq!(pixels(&input, "psd"), [2, 2, 2, 128], "{n}/{alignment}");
        }
    }
}
#[test]
fn editor_psd_linear_alpha_unmatting() {
    let layer = [0, 0, 0, 2, 255, 255, 0, 0, 0, 0];
    for (mode, channels) in [(1, 2), (3, 4)] {
        let mut raw = vec![0, 0];
        for _ in 0..channels {
            raw.extend(0.5f32.to_be_bytes());
        }
        let p = pixels(
            &psd(1, [1, 1], channels, 32, mode, &[], &[], &layer, &raw),
            "psd",
        );
        assert!(p[..3].iter().all(|&c| c <= 2), "{p:?}");
        assert_eq!(p[3], 128);
    }
}
#[test]
fn editor_psd_linear_alpha_precision_and_budget() {
    let layer = [0, 0, 0, 2, 255, 255, 0, 0, 0, 0];
    let make = |colors: &[f32], alpha: Option<f32>| {
        let mut raw = vec![0, 0];
        for &color in colors {
            raw.extend(color.to_be_bytes());
        }
        if let Some(a) = alpha {
            raw.extend(a.to_be_bytes());
        }
        psd(
            1,
            [1, 1],
            (colors.len() + usize::from(alpha.is_some())) as u16,
            32,
            if colors.len() == 1 { 1 } else { 3 },
            &[],
            &[],
            if alpha.is_some() { &layer } else { &[] },
            &raw,
        )
    };
    for colors in [&[1. / 512.][..], &[1. / 512., 0.25, 1.][..]] {
        assert_eq!(
            pixels(&make(colors, Some(1.)), "psd"),
            pixels(&make(colors, None), "psd")
        );
    }
    let colored = make(&[0.625, 0.75, 1.], Some(0.5));
    let pixel = pixels(&colored, "psd");
    assert_eq!(pixel, [137, 188, 255, 128]);
    assert_eq!(pixels(&make(&[1., 1., 1.], Some(0.)), "psd"), [0, 0, 0, 0]);
    assert!(matches!(
        decode(
            &mut Cursor::new(&colored),
            "psd",
            Limits::new(Some(9)),
            Workload::Display,
            None
        ),
        Err(Error::TooLarge)
    ));
    assert!(
        decode(
            &mut Cursor::new(&colored),
            "psd",
            Limits::new(Some(10)),
            Workload::Display,
            None
        )
        .is_ok()
    );
}
#[test]
fn editor_psd_prediction_16_bit_carry_rows_and_channels() {
    let layer = [0, 0, 0, 2, 255, 255, 0, 0, 0, 0];
    // Each row is a separate predictor. 0x00ff + 0x0002 = 0x0101;
    // 0x7fff + 0x0002 = 0x8001; the two alpha rows start independently.
    let pred = [
        0x00, 0xff, 0x00, 0x02, 0x7e, 0xff, 0x7f, 0xff, 0x00, 0x02, 0x7f, 0xfe, 0xff, 0xff, 0, 0,
        0, 0, 0xff, 0xfe, 0, 1, 0, 0,
    ];
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    z.write_all(&pred).unwrap();
    let mut compressed = vec![0, 3];
    compressed.extend(z.finish().unwrap());
    let input = psd(1, [3, 2], 2, 16, 1, &[], &[], &layer, &compressed);
    assert_eq!(
        pixels(&input, "psd"),
        [
            1, 1, 1, 255, 1, 1, 1, 255, 128, 128, 128, 255, 127, 127, 127, 255, 128, 128, 128, 255,
            255, 255, 255, 255
        ]
    );
}
#[test]
fn editor_psd_lab16_matches_photoshop() {
    // Stored Lab values and the sRGB value from a file Photoshop 2025 wrote.
    let raw = [0, 0, 0xa8, 0x35, 0xa7, 0xf1, 0xc1, 0xef];
    let got = pixels(&psd(1, [1, 1], 3, 16, 9, &[], &[], &[], &raw), "psd");
    for (got, want) in got.iter().zip([240u8, 128, 32, 255]) {
        assert!(got.abs_diff(want) <= 1, "{got} vs {want}");
    }
}
#[test]
fn editor_psd_cmyk_ink_polarity() {
    let mut ink = [0; 8];
    psd::prepare_ink_row(&[255, 128, 0, 64, 0, 1, 254, 255], &mut ink);
    assert_eq!(ink, [0, 127, 255, 191, 255, 254, 1, 0]);
}
#[test]
fn editor_psd_admission_before_output_permit() {
    let before = TEST_ACQUISITIONS.with(|n| n.get());
    let mut complete_table = vec![0, 1];
    for _ in 0..8000 {
        complete_table.extend([0, 1]);
    }
    for payload in [
        &[0, 4, 0][..],
        &[0, 0, 1][..],
        &[0, 1, 0, 1][..],
        &complete_table,
    ] {
        let bytes = psd(1, [8000, 8000], 1, 8, 1, &[], &[], &[], payload);
        assert!(
            decode(
                &mut Cursor::new(bytes),
                "psd",
                Limits::new(None),
                Workload::Background,
                None
            )
            .is_err()
        );
        TEST_ACQUISITIONS.with(|n| assert_eq!(n.get(), before));
    }
}
#[test]
fn editor_zip_local_header_must_match() {
    let base = zip_fixture(&[(b"mergedimage.png", PNG)], false);
    for (offset, value) in [(6, 1), (8, 8), (30, b'X')] {
        let mut bad = base.clone();
        bad[offset] = value;
        assert!(matches!(read(&bad, "kra"), Err(Error::Corrupt)));
    }
}
#[test]
fn editor_zip_skips_invalid_eocd_candidates() {
    let base = zip_fixture(&[(b"mergedimage.png", PNG)], false);
    let eocd = base.len() - 22;
    for (offset, value) in [(4, 1), (8, 2), (16, 0)] {
        let mut bytes = base.clone();
        let mut fake = base[eocd..].to_vec();
        fake[offset] = value;
        if offset == 16 {
            fake[16..20].fill(0);
        }
        bytes[eocd + 20..eocd + 22].copy_from_slice(&22u16.to_le_bytes());
        bytes.extend(fake);
        assert_eq!(pixels(&bytes, "kra"), [12, 34, 56, 255]);
    }
}

#[test]
fn editor_zip_cancel_during_xml_payload() {
    struct CancelReader<'a> {
        inner: Cursor<Vec<u8>>,
        xml_offset: u64,
        reading_xml: bool,
        cancel: &'a AtomicBool,
    }
    impl Read for CancelReader<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = self.inner.read(buf)?;
            if self.reading_xml && self.inner.position() > self.xml_offset + 32 {
                self.cancel.store(true, Ordering::Relaxed);
            }
            Ok(n)
        }
    }
    impl Seek for CancelReader<'_> {
        fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
            let offset = self.inner.seek(pos)?;
            // Only arm after seeking the wanted XML local header, not while scanning EOCD.
            if offset == self.xml_offset {
                self.reading_xml = true;
            }
            Ok(offset)
        }
    }
    let xml = vec![b' '; 100_000];
    let name = b"preview.png";
    let xml_offset = (30 + name.len() + PNG.len()) as u64;
    let data = zip_fixture(&[(name, PNG), (b"maindoc.xml", &xml)], false);
    let cancel = AtomicBool::new(false);
    let mut reader = CancelReader {
        inner: Cursor::new(data),
        xml_offset,
        reading_xml: false,
        cancel: &cancel,
    };
    assert!(matches!(
        embedded_preview(
            &mut reader,
            "kra",
            Limits::new(None),
            Workload::Display,
            Some(&cancel)
        ),
        Err(Error::Cancelled)
    ));
    assert!(cancel.load(Ordering::Relaxed));
}
