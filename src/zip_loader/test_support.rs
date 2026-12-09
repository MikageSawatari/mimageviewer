//! Synthetic archives with exact local/central filename bytes (including NUL).

use std::io::Cursor;

pub(crate) fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    crate::cover_auto_sample::rar_tests::fixture_jacket()
        .thumbnail_exact(width, height)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

/// STORE entries, no extra fields, with matching local and central raw names.
/// Handwritten so the fixture does not depend on a writer sanitizing names.
pub(crate) fn raw_store_zip(entries: &[(&[u8], &[u8])], utf8: bool) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    let flags = if utf8 { 0x0800 } else { 0 };
    for &(name, data) in entries {
        let offset = out.len() as u32;
        let size = data.len() as u32;
        let crc = crc32(data);
        let name_len = u16::try_from(name.len()).unwrap();
        push_u32(&mut out, 0x0403_4b50);
        for value in [20, flags, 0, 0, 0] {
            push_u16(&mut out, value);
        }
        for value in [crc, size, size] {
            push_u32(&mut out, value);
        }
        push_u16(&mut out, name_len);
        push_u16(&mut out, 0); // extra length
        out.extend_from_slice(name);
        out.extend_from_slice(data);

        push_u32(&mut central, 0x0201_4b50);
        for value in [20, 20, flags, 0, 0, 0] {
            push_u16(&mut central, value);
        }
        for value in [crc, size, size] {
            push_u32(&mut central, value);
        }
        for value in [name_len, 0, 0, 0, 0] {
            push_u16(&mut central, value);
        }
        push_u32(&mut central, 0); // external attributes
        push_u32(&mut central, offset);
        central.extend_from_slice(name);
    }
    let central_offset = out.len() as u32;
    let central_size = central.len() as u32;
    out.extend_from_slice(&central);
    push_u32(&mut out, 0x0605_4b50);
    let count = u16::try_from(entries.len()).unwrap();
    for value in [0, 0, count, count] {
        push_u16(&mut out, value);
    }
    push_u32(&mut out, central_size);
    push_u32(&mut out, central_offset);
    push_u16(&mut out, 0); // comment length
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffff_u32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            if crc & 1 == 1 {
                crc = (crc >> 1) ^ 0xedb8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}
