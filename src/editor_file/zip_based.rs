use super::*;
use flate2::{Crc, read::DeflateDecoder};
use std::io::BufReader;

const MAX_FILE: u64 = 2 * 1024 * 1024 * 1024;
const MAX_CENTRAL: u64 = 64 * 1024 * 1024;
const MAX_ENTRIES: u16 = 65_534;
const EOCD_WINDOW: u64 = 65_557;
const MAX_PNG: u64 = MAX_OUTPUT_BYTES;
const MAX_XML: u64 = 4 * 1024 * 1024;

fn le16(b: &[u8], n: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(
        b.get(n..n + 2)
            .ok_or(Error::Corrupt)?
            .try_into()
            .map_err(|_| Error::Corrupt)?,
    ))
}
fn le32(b: &[u8], n: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        b.get(n..n + 4)
            .ok_or(Error::Corrupt)?
            .try_into()
            .map_err(|_| Error::Corrupt)?,
    ))
}
#[derive(Clone, Copy)]
struct Entry {
    offset: u64,
    compressed: u64,
    size: u64,
    method: u16,
    crc: u32,
}
struct Archive<R> {
    reader: BufReader<R>,
    central: u64,
    end: u64,
    count: u16,
}
impl<R: Read + Seek> Archive<R> {
    fn open(mut reader: R, cancel: Option<&AtomicBool>) -> Result<Self> {
        let len = file_len(&mut reader)?;
        if len > MAX_FILE {
            return Err(Error::TooLarge);
        }
        let signature = read_array::<4>(&mut reader)?;
        if signature != *b"PK\x03\x04" && signature != *b"PK\x05\x06" {
            return Err(Error::NotFormat);
        }
        let start = len.saturating_sub(EOCD_WINDOW);
        reader.seek(SeekFrom::Start(start))?;
        let mut tail = buffer((len - start) as usize)?;
        read_chunks(&mut reader, &mut tail, cancel)?;
        for (i, record) in tail.windows(22).enumerate().rev() {
            if !record.starts_with(b"PK\x05\x06")
                || i + 22 + usize::from(le16(record, 20)?) != tail.len()
            {
                continue;
            }
            checkpoint(cancel)?;
            let count = le16(record, 10)?;
            let central = u64::from(le32(record, 16)?);
            let size = u64::from(le32(record, 12)?);
            if le16(record, 4)? != 0 || le16(record, 6)? != 0 || le16(record, 8)? != count {
                continue;
            }
            let Ok(end) = end_at(central, size, start + i as u64) else {
                continue;
            };
            if count == 0 && size != 0 || count > 0 && size < 46 {
                continue;
            }
            if count > 0 {
                reader.seek(SeekFrom::Start(central))?;
                if read_array::<4>(&mut reader)? != *b"PK\x01\x02" {
                    continue;
                }
            }
            if count > MAX_ENTRIES || central == u64::from(u32::MAX) || size == u64::from(u32::MAX)
            {
                return Err(Error::UnsupportedMode);
            }
            if size < u64::from(count) * 46 {
                continue;
            }
            if size > MAX_CENTRAL {
                return Err(Error::TooLarge);
            }
            return Ok(Self {
                reader: BufReader::new(reader),
                central,
                end,
                count,
            });
        }
        Err(Error::Corrupt)
    }
    fn find(&mut self, wanted: &[u8], cancel: Option<&AtomicBool>) -> Result<Entry> {
        self.reader.seek(SeekFrom::Start(self.central))?;
        let mut found = None;
        for _ in 0..self.count {
            checkpoint(cancel)?;
            end_at(self.reader.stream_position()?, 46, self.end)?;
            let h = read_array::<46>(&mut self.reader)?;
            if !h.starts_with(b"PK\x01\x02") {
                return Err(Error::Corrupt);
            }
            let n = usize::from(le16(&h, 28)?);
            let extra = u64::from(le16(&h, 30)?);
            let comment = u64::from(le16(&h, 32)?);
            let flags = le16(&h, 8)?;
            let compressed = u64::from(le32(&h, 20)?);
            let size = u64::from(le32(&h, 24)?);
            let offset = u64::from(le32(&h, 42)?);
            if flags & (1 | 64 | 8192) != 0
                || le16(&h, 34)? != 0
                || [compressed, size, offset].contains(&u64::from(u32::MAX))
            {
                return Err(Error::UnsupportedMode);
            }
            end_at(
                self.reader.stream_position()?,
                n as u64 + extra + comment,
                self.end,
            )?;
            if n == wanted.len() && found.is_none() {
                let mut name = buffer(n)?;
                self.reader.read_exact(&mut name)?;
                if name == wanted {
                    found = Some(Entry {
                        offset,
                        compressed,
                        size,
                        method: le16(&h, 10)?,
                        crc: le32(&h, 16)?,
                    });
                }
            } else {
                skip(&mut self.reader, n as u64, self.end)?;
            }
            skip(&mut self.reader, extra + comment, self.end)?;
        }
        if self.reader.stream_position()? != self.end {
            return Err(Error::Corrupt);
        }
        found.ok_or(Error::NoComposite)
    }
    fn input(
        &mut self,
        e: Entry,
        wanted: &[u8],
        cap: u64,
    ) -> Result<std::io::Take<&mut BufReader<R>>> {
        if e.size > cap {
            return Err(Error::TooLarge);
        }
        end_at(e.offset, 30, self.central)?;
        self.reader.seek(SeekFrom::Start(e.offset))?;
        let h = read_array::<30>(&mut self.reader)?;
        if !h.starts_with(b"PK\x03\x04") || le16(&h, 8)? != e.method || le16(&h, 6)? & 1 != 0 {
            return Err(Error::Corrupt);
        }
        let n = usize::from(le16(&h, 26)?);
        if n != wanted.len() {
            return Err(Error::Corrupt);
        }
        end_at(self.reader.stream_position()?, n as u64, self.central)?;
        let mut name = buffer(n)?;
        self.reader.read_exact(&mut name)?;
        if name != wanted {
            return Err(Error::Corrupt);
        }
        let start = skip(&mut self.reader, u64::from(le16(&h, 28)?), self.central)?;
        end_at(start, e.compressed, self.central)?;
        Ok((&mut self.reader).take(e.compressed))
    }
    fn header(&mut self, e: Entry, wanted: &[u8]) -> Result<[u8; 24]> {
        if e.size < 24 {
            return Err(Error::Corrupt);
        }
        let mut input = self.input(e, wanted, MAX_PNG)?;
        match e.method {
            0 if e.compressed == e.size => read_array(&mut input),
            8 => read_array(&mut DeflateDecoder::new(input)),
            _ => Err(Error::UnsupportedMode),
        }
    }
    fn read(
        &mut self,
        e: Entry,
        wanted: &[u8],
        cap: u64,
        cancel: Option<&AtomicBool>,
    ) -> Result<Vec<u8>> {
        let mut input = self.input(e, wanted, cap)?;
        let bytes = match e.method {
            0 if e.compressed == e.size => read_payload(&mut input, e.size, cancel)?,
            8 => {
                let mut decoder = DeflateDecoder::new(input);
                let bytes = read_payload(&mut decoder, e.size, cancel)?;
                if decoder.total_in() != e.compressed {
                    return Err(Error::Corrupt);
                }
                bytes
            }
            _ => return Err(Error::UnsupportedMode),
        };
        checkpoint(cancel)?;
        let mut crc = Crc::new();
        crc.update(&bytes);
        if crc.sum() != e.crc {
            return Err(Error::Corrupt);
        }
        Ok(bytes)
    }
}
fn read_payload(
    reader: &mut impl Read,
    declared: u64,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<u8>> {
    let cap = usize::try_from(declared).map_err(|_| Error::TooLarge)?;
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 64 * 1024];
    loop {
        checkpoint(cancel)?;
        // One extra byte detects an understated uncompressed size.
        let remaining = (cap - bytes.len()).saturating_add(1).min(chunk.len());
        let n = reader.read(&mut chunk[..remaining])?;
        if n == 0 {
            break;
        }
        if n > cap - bytes.len() {
            return Err(Error::Corrupt);
        }
        let needed = bytes.len() + n;
        if needed > bytes.capacity() {
            let target = needed.max(bytes.capacity().saturating_mul(2)).min(cap);
            bytes
                .try_reserve_exact(target - bytes.len())
                .map_err(|_| Error::TooLarge)?;
        }
        bytes.extend_from_slice(&chunk[..n]);
    }
    if bytes.len() != cap {
        return Err(Error::Corrupt);
    }
    Ok(bytes)
}
pub(super) fn plan(
    reader: &mut (impl Read + Seek),
    limits: Limits,
    cancel: Option<&AtomicBool>,
) -> Result<[u32; 2]> {
    let mut zip = Archive::open(reader, cancel)?;
    let e = zip.find(b"mergedimage.png", cancel)?;
    png_dims(&zip.header(e, b"mergedimage.png")?, limits)
}
pub(super) fn decode(
    reader: &mut (impl Read + Seek),
    limits: Limits,
    workload: Workload,
    cancel: Option<&AtomicBool>,
) -> Result<Raster> {
    let mut zip = Archive::open(reader, cancel)?;
    let e = zip.find(b"mergedimage.png", cancel)?;
    let dims = png_dims(&zip.header(e, b"mergedimage.png")?, limits)?;
    let _permit = GATE.acquire(dims, e.size, workload, cancel)?;
    let bytes = zip.read(e, b"mergedimage.png", MAX_PNG, cancel)?;
    if png_dims(&bytes, limits)? != dims {
        return Err(Error::Corrupt);
    }
    Ok(Raster {
        image: png_admitted(&bytes, limits, cancel)?,
        preview: None,
    })
}
pub(super) fn preview(
    reader: &mut (impl Read + Seek),
    kra: bool,
    limits: Limits,
    workload: Workload,
    cancel: Option<&AtomicBool>,
) -> Result<Raster> {
    let mut zip = Archive::open(reader, cancel)?;
    let (name, xml): (&[u8], &[u8]) = if kra {
        (b"preview.png", b"maindoc.xml")
    } else {
        (b"Thumbnails/thumbnail.png", b"stack.xml")
    };
    let e = zip.find(name, cancel)?;
    let dims = png_dims(&zip.header(e, name)?, limits)?;
    let _permit = GATE.acquire(dims, e.size, workload, cancel)?;
    let bytes = zip.read(e, name, MAX_PNG, cancel)?;
    if png_dims(&bytes, limits)? != dims {
        return Err(Error::Corrupt);
    }
    let original = match zip
        .find(xml, cancel)
        .and_then(|e| zip.read(e, xml, MAX_XML, cancel))
    {
        Ok(xml) => original_dims(&xml, kra),
        Err(Error::Cancelled) => return Err(Error::Cancelled),
        Err(_) => None,
    };
    checkpoint(cancel)?;
    Ok(Raster {
        image: png_admitted(&bytes, limits, cancel)?,
        preview: Some(EmbeddedPreview { original }),
    })
}
fn original_dims(xml: &[u8], kra: bool) -> Option<[u32; 2]> {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_reader(xml);
    loop {
        match reader.read_event().ok()? {
            Event::Start(e) | Event::Empty(e)
                if e.local_name().as_ref()
                    == if kra {
                        b"IMAGE".as_slice()
                    } else {
                        b"image".as_slice()
                    } =>
            {
                let mut dims = [0; 2];
                for a in e.attributes() {
                    let a = a.ok()?;
                    let slot = match (kra, a.key.as_ref()) {
                        (true, b"width") | (false, b"w") => 0,
                        (true, b"height") | (false, b"h") => 1,
                        _ => continue,
                    };
                    dims[slot] = std::str::from_utf8(&a.value).ok()?.parse().ok()?;
                }
                return dims.iter().all(|n| *n > 0 && *n <= 300_000).then_some(dims);
            }
            Event::Eof => return None,
            _ => {}
        }
    }
}
