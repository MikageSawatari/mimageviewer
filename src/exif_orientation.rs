//! Orientation-only readers. No tag objects, recursive IFD expansion or codecs.
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

pub(super) struct Tiff<'a> {
    data: &'a [u8],
    little: bool,
}

impl<'a> Tiff<'a> {
    pub(super) fn new(data: &'a [u8]) -> Option<Self> {
        let little = match data.get(..4)? {
            b"II*\0" => true,
            b"MM\0*" => false,
            _ => return None,
        };
        Some(Self { data, little })
    }

    fn word(&self, pos: usize) -> Option<u16> {
        let b = self.data.get(pos..pos.checked_add(2)?)?.try_into().ok()?;
        Some(if self.little {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    }

    fn dword(&self, pos: usize) -> Option<u32> {
        let b = self.data.get(pos..pos.checked_add(4)?)?.try_into().ok()?;
        Some(if self.little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    }

    // rexif requires the next-IFD word only for IFD0, but never follows it.
    fn directory(&self, pos: usize, root: bool) -> Option<std::ops::Range<usize>> {
        let count = usize::from(self.word(pos)?);
        let start = pos.checked_add(2)?;
        let end = start.checked_add(count * 12)?;
        self.data
            .get(start..end.checked_add(if root { 4 } else { 0 })?)?;
        Some(start..end)
    }

    // copy_data's validity determines whether rexif emits an entry at all.
    // Inline data remains four bytes, even for count=0 (including U8's quirk).
    fn entry_data(&self, pos: usize) -> Option<&'a [u8]> {
        let size = match self.word(pos + 2)? {
            3 | 8 => 2,
            4 | 9 | 11 => 4,
            5 | 10 | 12 => 8,
            _ => 1,
        };
        let len = (self.dword(pos + 4)? as usize).checked_mul(size)?;
        let (start, len) = if len <= 4 {
            (pos + 8, 4)
        } else {
            (self.dword(pos + 8)? as usize, len)
        };
        self.data.get(start..start.checked_add(len)?)
    }

    fn value(&self, pos: usize) -> Option<u16> {
        let data = self.entry_data(pos)?;
        let format = self.word(pos + 2)?;
        if self.dword(pos + 4)? == 0 && format != 1 {
            return None;
        }
        // Orientation's readable formatter accepts only U16; all other types
        // have empty readable text. Match to_i64(0), including signed integers.
        let first_word = || {
            let b = data.get(..2)?.try_into().ok()?;
            Some(if self.little {
                u16::from_le_bytes(b)
            } else {
                u16::from_be_bytes(b)
            })
        };
        let first_dword = || {
            let b = data.get(..4)?.try_into().ok()?;
            Some(if self.little {
                u32::from_le_bytes(b)
            } else {
                u32::from_be_bytes(b)
            })
        };
        let n = match format {
            1 => i64::from(*data.first()?),
            3 => i64::from(first_word()?),
            4 => i64::from(first_dword()?),
            6 => i64::from(*data.first()? as i8),
            8 => i64::from(first_word()? as i16),
            9 => i64::from(first_dword()? as i32),
            _ => return None,
        };
        if (1..=8).contains(&n) {
            return Some(n as u16);
        }
        // Preserve the old text fallback: Unknown (0112=180) contains "180".
        // Fixed stack buffer, at most five decimal digits for U16.
        if format == 3 {
            let mut digits = [0; 5];
            let mut v = n as u16;
            for digit in digits.iter_mut().rev() {
                *digit = (v % 10) as u8;
                v /= 10;
            }
            if digits.windows(3).any(|w| w == [1, 8, 0]) {
                return Some(3);
            }
        }
        None
    }
}

/// Audio's existing policy: <=64KiB, inline SHORT/count=1 in IFD0 only.
/// The caller's cancellation/deadline hook remains checked every 64 entries.
pub(crate) fn inline_tiff_orientation<E>(
    data: &[u8],
    check: &mut (impl FnMut() -> Result<(), E> + ?Sized),
) -> Result<Option<u16>, E> {
    let read = || -> Option<(Tiff<'_>, std::ops::Range<usize>)> {
        if !(8..=64 * 1024).contains(&data.len()) {
            return None;
        }
        let tiff = Tiff::new(data)?;
        let offset = tiff.dword(4)? as usize;
        if offset < 8 {
            return None;
        }
        let entries = tiff.directory(offset, false)?;
        Some((tiff, entries))
    };
    let Some((tiff, entries)) = read() else {
        return Ok(None);
    };
    for (i, pos) in entries.step_by(12).enumerate() {
        if i % 64 == 0 {
            check()?;
        }
        if tiff.word(pos) == Some(0x112)
            && tiff.word(pos + 2) == Some(3)
            && tiff.dword(pos + 4) == Some(1)
        {
            return Ok(tiff.word(pos + 8).filter(|v| (1..=8).contains(v)));
        }
    }
    Ok(None)
}

fn tiff_orientation(data: &[u8]) -> Option<u16> {
    let tiff = Tiff::new(data)?;
    let root = tiff.directory(tiff.dword(4)? as usize, true)?;
    let mut first = root
        .clone()
        .step_by(12)
        .find(|&pos| tiff.word(pos) == Some(0x112) && tiff.entry_data(pos).is_some());
    // Validate every direct listing, even after finding Orientation: rexif
    // returns Err for a malformed later Exif/GPS directory. Only collect ranges
    // when IFD0 has no Orientation; the common path allocates nothing.
    let mut ranges = Vec::new();
    for pos in root.clone().step_by(12) {
        if !matches!(tiff.word(pos), Some(0x8769 | 0x8825)) {
            continue;
        }
        let sub = tiff.directory(tiff.dword(pos + 8)? as usize, false)?;
        if first.is_none() && !sub.is_empty() {
            ranges.push(sub);
        }
    }
    if first.is_none() && !ranges.is_empty() {
        let index = orientation_index(&tiff, &mut ranges);
        // Query in the original Exif/GPS reference order, not sorted order.
        for pos in root.step_by(12) {
            if !matches!(tiff.word(pos), Some(0x8769 | 0x8825)) {
                continue;
            }
            let sub = tiff.directory(tiff.dword(pos + 8)? as usize, false)?;
            let positions = &index[sub.start % 12];
            first = positions
                .get(positions.partition_point(|&pos| pos < sub.start))
                .copied()
                .filter(|&pos| pos < sub.end);
            if first.is_some() {
                break;
            }
        }
    }
    first.and_then(|pos| tiff.value(pos))
}

// Index only the union of referenced entry ranges (per alignment), never the
// TIFF's pixel data or gaps. Each entry position is inspected at most once,
// including repeated/overlapping references. Storage is O(input bytes), time
// O(input bytes + references * log(references + input bytes)), without expansion.
pub(super) fn orientation_index(
    tiff: &Tiff<'_>,
    ranges: &mut [std::ops::Range<usize>],
) -> [Vec<usize>; 12] {
    ranges.sort_unstable_by_key(|range| range.start);
    let mut scanned_end = [0; 12];
    let mut index: [Vec<usize>; 12] = Default::default();
    for range in ranges {
        let alignment = range.start % 12;
        let start = range.start.max(scanned_end[alignment]);
        for pos in (start..range.end).step_by(12) {
            if tiff.word(pos) == Some(0x112) && tiff.entry_data(pos).is_some() {
                index[alignment].push(pos);
            }
        }
        scanned_end[alignment] = scanned_end[alignment].max(range.end);
    }
    index
}

/// Match rexif 0.7.6's accepted containers and first-APP1 semantics, including
/// its JFIF/Exif initial signature restriction. PNG remains audio-only.
pub(crate) fn from_bytes(bytes: &[u8]) -> Option<u16> {
    if bytes.len() < 11 {
        return None;
    }
    if Tiff::new(bytes).is_some() {
        return tiff_orientation(bytes);
    }
    if bytes[..3] != [0xff, 0xd8, 0xff] || !matches!(&bytes[6..11], b"JFIF\0" | b"Exif\0") {
        return None;
    }
    let mut pos: usize = 2;
    while pos < bytes.len() {
        let header = bytes.get(pos..pos.checked_add(4)?)?;
        let marker = u16::from_be_bytes([header[0], header[1]]);
        let len = usize::from(u16::from_be_bytes([header[2], header[3]]));
        if marker < 0xff00 || len < 2 {
            return None;
        }
        let end = pos.checked_add(2)?.checked_add(len)?;
        let segment = bytes.get(pos + 4..end)?;
        if marker == 0xffe1 {
            return tiff_orientation(segment.strip_prefix(b"Exif\0\0")?);
        }
        if marker == 0xffda {
            return None;
        }
        pos = end;
    }
    None
}

/// Preserve the old file input: JPEG prefix (16MiB, before SOS/EOI, retain last
/// good segment on damage), full TIFF/RAW, no other container. WIC stays outside.
pub(crate) fn from_path(path: &Path) -> Option<u16> {
    from_reader(std::fs::File::open(path).ok()?).ok().flatten()
}

pub(super) fn from_reader(mut reader: impl Read + Seek) -> std::io::Result<Option<u16>> {
    let mut magic = [0; 4];
    reader.read_exact(&mut magic)?;
    let bytes = if magic[..2] == [0xff, 0xd8] {
        jpeg_prefix(&mut reader)?
    } else if magic == *b"II*\0" || magic == *b"MM\0*" {
        reader.seek(SeekFrom::Start(0))?;
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes)?;
        Some(bytes)
    } else {
        None
    };
    Ok(bytes.as_deref().and_then(from_bytes))
}

// Deliberately scoped to Orientation: the full EXIF reader is unchanged.
// Keep this prefix policy in parity with exif_reader::read_jpeg_prefix.
pub(super) fn jpeg_prefix(reader: &mut (impl Read + Seek)) -> std::io::Result<Option<Vec<u8>>> {
    const LIMIT: u64 = 16 * 1024 * 1024;
    reader.seek(SeekFrom::Start(2))?;
    let mut last_good_end = 2;
    let clean_end = (|| -> std::io::Result<Option<u64>> {
        loop {
            let marker_start = reader.stream_position()?;
            if marker_start > LIMIT {
                return Ok(None);
            }
            let mut byte = [0];
            reader.read_exact(&mut byte)?;
            if reader.stream_position()? > LIMIT || byte[0] != 0xff {
                return Ok(None);
            }
            loop {
                reader.read_exact(&mut byte)?;
                if reader.stream_position()? > LIMIT {
                    return Ok(None);
                }
                if byte[0] != 0xff {
                    break;
                }
            }
            match byte[0] {
                0 => return Ok(None),
                0xda | 0xd9 => return Ok(Some(marker_start)),
                0xd8 | 0xd0..=0xd7 | 1 => {
                    last_good_end = reader.stream_position()?;
                    continue;
                }
                _ => {}
            }
            let mut length = [0; 2];
            reader.read_exact(&mut length)?;
            if reader.stream_position()? > LIMIT {
                return Ok(None);
            }
            let length = u16::from_be_bytes(length);
            if length < 2 {
                return Ok(None);
            }
            let Some(next) = reader.stream_position()?.checked_add(u64::from(length - 2)) else {
                return Ok(None);
            };
            if next > LIMIT {
                return Ok(None);
            }
            last_good_end = reader.seek(SeekFrom::Current(i64::from(length - 2)))?;
        }
    })();
    let end = match clean_end {
        Ok(Some(end)) => end,
        _ => last_good_end,
    };
    if end <= 2 || end > LIMIT {
        return Ok(None);
    }
    reader.seek(SeekFrom::Start(0))?;
    let mut bytes = vec![0; end as usize];
    reader.read_exact(&mut bytes)?;
    Ok(Some(bytes))
}
