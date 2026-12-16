use crate::exif_orientation::*;
use crate::thumb_loader::orientation_from_rexif_entry;

// Use the production entry conversion as the rexif oracle.
// Registered by lib.rs so the dependency-only audio gate needs no rexif.
pub(crate) fn legacy_from_bytes(bytes: &[u8]) -> Option<u16> {
    rexif::parse_buffer_quiet(bytes).0.ok().and_then(|exif| {
        exif.entries
            .iter()
            .find(|e| e.ifd.tag == 274)
            .and_then(orientation_from_rexif_entry)
    })
}

fn word(little: bool, n: u16) -> [u8; 2] {
    if little {
        n.to_le_bytes()
    } else {
        n.to_be_bytes()
    }
}
fn dword(little: bool, n: u32) -> [u8; 4] {
    if little {
        n.to_le_bytes()
    } else {
        n.to_be_bytes()
    }
}
fn entry(little: bool, tag: u16, format: u16, count: u32, slot: [u8; 4]) -> [u8; 12] {
    let mut e = [0; 12];
    e[..2].copy_from_slice(&word(little, tag));
    e[2..4].copy_from_slice(&word(little, format));
    e[4..8].copy_from_slice(&dword(little, count));
    e[8..].copy_from_slice(&slot);
    e
}
fn short(little: bool, value: u16) -> [u8; 12] {
    let mut slot = [0; 4];
    slot[..2].copy_from_slice(&word(little, value));
    entry(little, 0x112, 3, 1, slot)
}
fn tiff(little: bool, entries: &[[u8; 12]]) -> Vec<u8> {
    let mut b = if little {
        b"II*\0".to_vec()
    } else {
        b"MM\0*".to_vec()
    };
    b.extend(dword(little, 8));
    append_ifd(&mut b, little, entries, 0);
    b
}
fn append_ifd(b: &mut Vec<u8>, little: bool, entries: &[[u8; 12]], next: u32) {
    b.extend(word(little, entries.len() as u16));
    for entry in entries {
        b.extend(entry);
    }
    b.extend(dword(little, next));
}
fn segment(marker: u8, data: &[u8]) -> Vec<u8> {
    let mut b = vec![0xff, marker];
    b.extend(((data.len() + 2) as u16).to_be_bytes());
    b.extend(data);
    b
}
fn jpeg(tiff: &[u8]) -> Vec<u8> {
    let mut b = vec![0xff, 0xd8];
    let mut payload = b"Exif\0\0".to_vec();
    payload.extend(tiff);
    b.extend(segment(0xe1, &payload));
    b.extend([0xff, 0xd9]);
    b
}
fn parity(b: &[u8], expected: Option<u16>) {
    assert_eq!(legacy_from_bytes(b), expected, "legacy");
    assert_eq!(from_bytes(b), expected, "bounded");
}

fn file_parity(b: &[u8], expected: Option<u16>) {
    let old = crate::exif_reader::read_rexif_from_path_bytes(b).and_then(|exif| {
        exif.entries
            .iter()
            .find(|e| e.ifd.tag == 274)
            .and_then(orientation_from_rexif_entry)
    });
    assert_eq!(old, expected, "legacy file input");
    assert_eq!(
        from_reader(std::io::Cursor::new(b)).ok().flatten(),
        old,
        "bounded file input"
    );
}

#[test]
fn endian_all_values_and_existing_audio_inline_policy() {
    for little in [false, true] {
        for value in 1..=8 {
            let bytes = tiff(little, &[short(little, value)]);
            parity(&bytes, Some(value));
            parity(&jpeg(&bytes), Some(value));
            assert_eq!(
                inline_tiff_orientation(&bytes, &mut || Ok::<_, ()>(())).unwrap(),
                Some(value)
            );
        }
        parity(&tiff(little, &[]), None);
    }
}

#[test]
fn rexif_non_short_counts_external_values_and_readable_fallback_agree() {
    for little in [false, true] {
        for format in 0..=13 {
            let size = match format {
                3 | 8 => 2,
                4 | 9 | 11 => 4,
                5 | 10 | 12 => 8,
                _ => 1,
            };
            for count in [0, 1, 2, 5] {
                let mut value = vec![0; (size * count).max(4)];
                match size {
                    1 => value[0] = 6,
                    2 => value[..2].copy_from_slice(&word(little, 6)),
                    _ => value[..4].copy_from_slice(&dword(little, 6)),
                }
                let external = size * count > 4;
                let slot = if external {
                    dword(little, 26)
                } else {
                    value[..4].try_into().unwrap()
                };
                let mut bytes = tiff(little, &[entry(little, 0x112, format, count as u32, slot)]);
                if external {
                    bytes.extend(&value);
                }
                let expected = (([1, 3, 4, 6, 8, 9].contains(&format) && count != 0)
                    || format == 1)
                    .then_some(6);
                parity(&bytes, expected);
                if format != 3 || count != 1 {
                    assert_eq!(
                        inline_tiff_orientation(&bytes, &mut || Ok::<_, ()>(())).unwrap(),
                        None
                    );
                }
            }
        }
        for value in [0, 9, 180, 1180, 1800, 18001, 65535] {
            parity(
                &tiff(little, &[short(little, value)]),
                value.to_string().contains("180").then_some(3),
            );
        }
        // Signed negative values must not wrap into a valid orientation.
        for format in [6, 8, 9] {
            parity(
                &tiff(little, &[entry(little, 0x112, format, 1, [255; 4])]),
                None,
            );
        }
    }
}

#[test]
fn ifd1_is_ignored_direct_exif_gps_are_ordered_and_bad_later_reference_fails() {
    for little in [false, true] {
        let mut bytes = tiff(little, &[]);
        bytes[10..14].copy_from_slice(&dword(little, 14));
        append_ifd(&mut bytes, little, &[short(little, 8)], 8);
        parity(&bytes, None); // IFD1 only, including a next-IFD cycle.
        for tag in [0x8769, 0x8825] {
            let mut bytes = tiff(little, &[entry(little, tag, 4, 1, dword(little, 26))]);
            append_ifd(&mut bytes, little, &[short(little, 6)], 0);
            parity(&bytes, Some(6));
            assert_eq!(
                inline_tiff_orientation(&bytes, &mut || Ok::<_, ()>(())).unwrap(),
                None
            );
            // Sub-IFDs do not need a next-IFD word and nested pointers are ignored.
            bytes.truncate(bytes.len() - 4);
            parity(&bytes, Some(6));
        }
        let mut bytes = tiff(
            little,
            &[
                entry(little, 0x8769, 4, 1, dword(little, 38)),
                entry(little, 0x8825, 4, 1, dword(little, 56)),
            ],
        );
        append_ifd(&mut bytes, little, &[short(little, 8)], 0);
        append_ifd(&mut bytes, little, &[short(little, 6)], 0);
        parity(&bytes, Some(8));
        bytes[18..22].copy_from_slice(&dword(little, 56));
        bytes[30..34].copy_from_slice(&dword(little, 38));
        parity(&bytes, Some(6)); // Reference order wins over physical offset.
        // A valid but unrecognized first Orientation suppresses later tags.
        parity(&tiff(little, &[short(little, 0), short(little, 6)]), None);
        // An entry with missing external data is skipped instead.
        parity(
            &tiff(
                little,
                &[entry(little, 0x112, 3, 4, [255; 4]), short(little, 6)],
            ),
            Some(6),
        );
        parity(
            &tiff(
                little,
                &[short(little, 6), entry(little, 0x8769, 4, 1, [255; 4])],
            ),
            None,
        );
        // Referencing IFD0 itself is one direct expansion, not recursion.
        parity(
            &tiff(
                little,
                &[
                    entry(little, 0x8769, 4, 1, dword(little, 8)),
                    short(little, 6),
                ],
            ),
            Some(6),
        );
    }
}

#[test]
fn containers_first_app1_and_malformed_truncations_match_rexif() {
    let bytes = tiff(true, &[short(true, 6)]);
    let jpg = jpeg(&bytes);
    for end in 0..=jpg.len() {
        assert_eq!(
            from_bytes(&jpg[..end]),
            legacy_from_bytes(&jpg[..end]),
            "JPEG prefix {end}"
        );
    }
    for end in 0..=bytes.len() {
        assert_eq!(
            from_bytes(&bytes[..end]),
            legacy_from_bytes(&bytes[..end]),
            "TIFF prefix {end}"
        );
    }
    let mut jfif = vec![0xff, 0xd8];
    jfif.extend(segment(0xe0, b"JFIF\0"));
    jfif.extend(&jpg[2..]);
    parity(&jfif, Some(6));
    let mut bad_first = vec![0xff, 0xd8];
    bad_first.extend(segment(0xe1, b"Exif\0not-exif"));
    bad_first.extend(&jpg[2..]);
    parity(&bad_first, None);
    let mut unknown_start = vec![0xff, 0xd8];
    unknown_start.extend(segment(0xe2, b"OTHER"));
    unknown_start.extend(&jpg[2..]);
    parity(&unknown_start, None);
    // Non-APP1 Exif and PNG are not accepted by the old general image path.
    let mut other_marker = jpg.clone();
    other_marker[3] = 0xe2;
    parity(&other_marker, None);
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend((bytes.len() as u32).to_be_bytes());
    png.extend(b"eXIf");
    png.extend(&bytes);
    png.extend([0; 4]);
    parity(&png, None);
    for offset in [0, 1, 7, 8, 9, u32::MAX] {
        let mut bad = bytes.clone();
        bad[4..8].copy_from_slice(&offset.to_le_bytes());
        assert_eq!(from_bytes(&bad), legacy_from_bytes(&bad));
    }
}

#[test]
fn repeated_and_overlapping_offsets_have_input_proportional_index_storage() {
    for little in [false, true] {
        // About 60KiB, 5000 pointers back to the same 5001-entry listing.
        // Deliberately do NOT run rexif on this amplifying input.
        for orientation in [None, Some(6)] {
            let pointer = entry(little, 0x8769, 4, 1, dword(little, 8));
            let mut entries = vec![pointer; 5000];
            entries.push(
                orientation
                    .map(|v| short(little, v))
                    .unwrap_or(entry(little, 0, 3, 1, [0; 4])),
            );
            let bytes = tiff(little, &entries);
            assert_eq!(from_bytes(&bytes), orientation);
            let index = orientation_index(
                &Tiff::new(&bytes).unwrap(),
                &mut [10..10 + entries.len() * 12],
            );
            // Each entry position can be inserted at most once. Reference
            // ranges are separately bounded by IFD0's entry count.
            let capacity: usize = index.iter().map(Vec::capacity).sum();
            assert!(capacity * std::mem::size_of::<usize>() <= bytes.len() * 16);
        }
        // Thousands of distinct, overlapping listings with no Orientation.
        // A per-offset cache alone would still scan these quadratically.
        let base = 8 + 2 + 3000 * 12 + 4;
        let mut entries = Vec::new();
        for i in 0..3000 {
            entries.push(entry(
                little,
                0x8769,
                4,
                1,
                dword(little, (base + i * 12) as u32),
            ));
        }
        let mut bytes = tiff(little, &entries);
        bytes.resize(base + 3000 * 12 + 2, 0);
        for i in 0..3000 {
            let offset = base + i * 12;
            bytes[offset..offset + 2].copy_from_slice(&word(little, (3000 - i) as u16));
        }
        assert_eq!(from_bytes(&bytes), None);
    }
}

#[test]
fn file_reader_keeps_jpeg_prefix_limit_tiff_whole_file_and_other_magic_policy() {
    use std::io::Cursor;
    let bytes = tiff(false, &[short(false, 8)]);
    file_parity(&bytes, Some(8));
    let jpg = jpeg(&bytes);
    for tail in [
        &[0xff, 0xda][..],
        &[0xff, 0xd9],
        &[0, 0],
        &[0xff, 0xe0, 0, 1],
    ] {
        let mut damaged = jpg[..jpg.len() - 2].to_vec();
        damaged.extend(tail);
        file_parity(&damaged, Some(8));
    }
    // A declared segment extending past EOF makes the old prefix read fail,
    // even though an earlier APP1 is complete. Preserve that result too.
    let mut truncated_body = jpg[..jpg.len() - 2].to_vec();
    truncated_body.extend([0xff, 0xe0, 0xff, 0xff]);
    file_parity(&truncated_body, None);
    let mut large = jpg[..jpg.len() - 2].to_vec();
    let filler = segment(0xe2, &vec![0; 65533]);
    while large.len() <= 16 * 1024 * 1024 {
        large.extend(&filler);
    }
    large.extend([0xff, 0xda]);
    let mut cursor = Cursor::new(&large);
    let prefix = jpeg_prefix(&mut cursor).unwrap().unwrap();
    assert!(prefix.len() <= 16 * 1024 * 1024);
    assert_eq!(from_bytes(&prefix), Some(8));
    file_parity(&large, Some(8));
    file_parity(b"not an image", None);
    // TIFF external data beyond the JPEG cap is still available.
    let mut large_tiff = tiff(
        true,
        &[entry(true, 0x112, 3, 3, dword(true, 16 * 1024 * 1024))],
    );
    large_tiff.resize(16 * 1024 * 1024, 0);
    large_tiff.extend([6, 0, 1, 0, 1, 0]);
    file_parity(&large_tiff, Some(6));
}
