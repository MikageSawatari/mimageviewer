use super::*;
use flate2::read::ZlibDecoder;
use std::panic::{AssertUnwindSafe, catch_unwind};

const PSD_EDGE: u32 = 30_000;
const PSB_EDGE: u32 = 300_000;
const MAX_RESOURCES: u64 = 64 * 1024 * 1024;
const MAX_ICC: u64 = 16 * 1024 * 1024;
const MAX_JPEG: u64 = 16 * 1024 * 1024;
const JPEG_EDGE: u32 = 2048;
const MAX_CHANNELS: u16 = 56;

#[derive(Clone, Copy)]
pub(super) struct Resource {
    pos: u64,
    len: u64,
}
pub(super) struct Header {
    pub(super) dims: [u32; 2],
    pub(super) version: u16,
    pub(super) channels: u16,
    pub(super) depth: u16,
    pub(super) mode: u16,
    pub(super) len: u64,
    pub(super) composite: u64,
    pub(super) real: bool,
    pub(super) alpha: bool,
    palette: Option<[u8; 768]>,
    pub(super) transparent: Option<u16>,
    pub(super) icc: Option<Resource>,
    thumb: Option<(Resource, bool)>,
}
fn length(r: &mut impl Read, version: u16) -> Result<u64> {
    if version == 2 {
        be64(r)
    } else {
        be32(r).map(u64::from)
    }
}
pub(super) fn header(
    r: &mut (impl Read + Seek),
    composite: bool,
    cancel: Option<&AtomicBool>,
) -> Result<Header> {
    let len = file_len(r)?;
    if read_array::<4>(r)? != *b"8BPS" {
        return Err(Error::NotFormat);
    }
    let version = be16(r)?;
    if !matches!(version, 1 | 2) {
        return Err(Error::UnsupportedMode);
    }
    if read_array::<6>(r)? != [0; 6] {
        return Err(Error::Corrupt);
    }
    let channels = be16(r)?;
    let h = be32(r)?;
    let w = be32(r)?;
    let depth = be16(r)?;
    let mode = be16(r)?;
    if channels == 0 || channels > MAX_CHANNELS || w == 0 || h == 0 {
        return Err(Error::Corrupt);
    }
    if w > if version == 1 { PSD_EDGE } else { PSB_EDGE }
        || h > if version == 1 { PSD_EDGE } else { PSB_EDGE }
    {
        return Err(Error::TooLarge);
    }
    let color_len = u64::from(be32(r)?);
    let color_end = end_at(r.stream_position()?, color_len, len)?;
    let palette = if mode == 2 && color_len == 768 {
        Some(read_array(r)?)
    } else {
        None
    };
    r.seek(SeekFrom::Start(color_end))?;
    let res_len = u64::from(be32(r)?);
    if res_len > MAX_RESOURCES {
        return Err(Error::TooLarge);
    }
    let res_end = end_at(r.stream_position()?, res_len, len)?;
    let mut result = Header {
        dims: [w, h],
        version,
        channels,
        depth,
        mode,
        len,
        composite: 0,
        real: true,
        alpha: false,
        palette,
        transparent: None,
        icc: None,
        thumb: None,
    };
    while r.stream_position()? < res_end {
        checkpoint(cancel)?;
        if end_at(r.stream_position()?, 7, res_end).is_err() {
            break;
        }
        let signature = read_array::<4>(r)?;
        if !matches!(&signature, b"8BIM" | b"MeSa" | b"AgHg" | b"PHUT" | b"DCSR") {
            break;
        }
        let id = be16(r)?;
        let n = u64::from(read_array::<1>(r)?[0]);
        if end_at(r.stream_position()?, n + (n + 1) % 2, res_end).is_err() {
            break;
        }
        skip(r, n + (n + 1) % 2, res_end)?;
        if end_at(r.stream_position()?, 4, res_end).is_err() {
            break;
        }
        let n = u64::from(be32(r)?);
        let pos = r.stream_position()?;
        let Ok(data_end) = end_at(pos, n, res_end) else {
            break;
        };
        let end = data_end.saturating_add(n % 2).min(res_end);
        let resource = Resource { pos, len: n };
        // Other writers use the same resource framing with their own IDs.
        if signature == *b"8BIM" {
            match id {
                1057 if n >= 5 => {
                    skip(r, 4, end)?;
                    result.real = read_array::<1>(r)?[0] != 0;
                }
                1047 if n >= 2 => {
                    result.transparent = Some(be16(r)?);
                }
                1039 if n <= MAX_ICC => {
                    result.icc = Some(resource);
                }
                1036 | 1033 if n >= 28 => {
                    if result.thumb.is_none() || id == 1036 {
                        result.thumb = Some((resource, id == 1033));
                    }
                }
                _ => {}
            }
        }
        r.seek(SeekFrom::Start(end))?;
    }
    r.seek(SeekFrom::Start(res_end))?;
    if !composite {
        return Ok(result);
    }
    let layer_len = length(r, version)?;
    let layer_end = end_at(r.stream_position()?, layer_len, len)?;
    if layer_len != 0 {
        // Parse the main layer-info count, then the global mask and tagged blocks.
        let info_len = length(r, version)?;
        let info_end = end_at(r.stream_position()?, info_len, layer_end)?;
        if info_len >= 2 {
            result.alpha = (be16(r)? as i16) < 0;
        }
        r.seek(SeekFrom::Start(info_end))?;
        if end_at(info_end, 4, layer_end).is_ok() {
            let global = u64::from(be32(r)?);
            if skip(r, global, layer_end).is_ok() {
                while let Ok(pos) = r.stream_position() {
                    checkpoint(cancel)?;
                    if end_at(pos, 12, layer_end).is_err() {
                        break;
                    }
                    let Ok(sig) = read_array::<4>(r) else {
                        break;
                    };
                    if sig != *b"8BIM" && sig != *b"8B64" {
                        break;
                    }
                    let Ok(key) = read_array::<4>(r) else {
                        break;
                    };
                    let wide = version == 2
                        && matches!(
                            &key,
                            b"LMsk"
                                | b"Lr16"
                                | b"Lr32"
                                | b"Layr"
                                | b"Mt16"
                                | b"Mt32"
                                | b"Mtrn"
                                | b"Alph"
                                | b"FMsk"
                                | b"lnk2"
                                | b"FEid"
                                | b"FXid"
                                | b"PxSD"
                        );
                    let Ok(n) = length(r, if wide { 2 } else { 1 }) else {
                        break;
                    };
                    let Ok(body) = r.stream_position() else {
                        break;
                    };
                    let Some(padded) = n.checked_add(n % 2) else {
                        break;
                    };
                    let Ok(end) = end_at(body, padded, layer_end) else {
                        break;
                    };
                    if matches!(&key, b"Mtrn" | b"Mt16" | b"Mt32") {
                        result.alpha = true;
                    }
                    if matches!(&key, b"Lr16" | b"Lr32" | b"Layr") && n >= 2 {
                        // Interpret the tagged body as the Layer info payload:
                        // its outer tagged-block length already delimits it. The
                        // first signed count is retained; an inner length is not assumed.
                        if let Ok(count) = be16(r) {
                            result.alpha |= (count as i16) < 0;
                        }
                    }
                    // Document-level blocks may use either two- or four-byte padding.
                    // Prefer the next signature at the two-byte boundary.
                    let next = if tagged_signature_at(r, end, layer_end)? {
                        end
                    } else {
                        let Some(padded) = n.checked_add((4 - n % 4) % 4) else {
                            break;
                        };
                        let Ok(four) = end_at(body, padded, layer_end) else {
                            break;
                        };
                        if four == end || !tagged_signature_at(r, four, layer_end)? {
                            break;
                        }
                        four
                    };
                    r.seek(SeekFrom::Start(next))?;
                }
            }
        }
    }
    result.composite = layer_end;
    Ok(result)
}
fn tagged_signature_at(r: &mut (impl Read + Seek), pos: u64, end: u64) -> Result<bool> {
    if end_at(pos, 4, end).is_err() {
        return Ok(false);
    }
    r.seek(SeekFrom::Start(pos))?;
    Ok(matches!(&read_array::<4>(r)?, b"8BIM" | b"8B64"))
}
impl Header {
    fn layout(&self, limits: Limits) -> Result<(usize, usize, usize)> {
        if !self.real || self.len.saturating_sub(self.composite) <= 2 {
            return Err(Error::NoComposite);
        }
        let base = match (self.mode, self.depth) {
            (0, 1) | (1 | 8, 8 | 16 | 32) | (2, 8) => 1,
            (3, 8 | 16 | 32) | (9, 8 | 16) => 3,
            (4, 8 | 16) => 4,
            _ => return Err(Error::UnsupportedMode),
        };
        if usize::from(self.channels) < base || self.mode == 2 && self.palette.is_none() {
            return Err(Error::Corrupt);
        }
        let needed = base + usize::from(self.alpha && usize::from(self.channels) > base);
        let size = limits.size(
            self.dims,
            if self.version == 1 {
                PSD_EDGE
            } else {
                PSB_EDGE
            },
        )?;
        Ok((base, needed, size))
    }
    fn row_len(&self) -> Result<usize> {
        let bits = u64::from(self.dims[0]) * u64::from(self.depth);
        usize::try_from(bits.div_ceil(8)).map_err(|_| Error::TooLarge)
    }
}
pub(super) fn plan(
    r: &mut (impl Read + Seek),
    limits: Limits,
    cancel: Option<&AtomicBool>,
) -> Result<[u32; 2]> {
    let h = header(r, true, cancel)?;
    h.layout(limits)?;
    r.seek(SeekFrom::Start(h.composite))?;
    if be16(r)? > 3 {
        return Err(Error::UnsupportedMode);
    }
    Ok(h.dims)
}
fn packbits(
    r: &mut impl Read,
    length: u64,
    out: &mut [u8],
    cancel: Option<&AtomicBool>,
) -> Result<()> {
    let mut input = r.take(length);
    let mut pos = 0usize;
    while input.limit() > 0 {
        checkpoint(cancel)?;
        let n = read_array::<1>(&mut input)?[0] as i8;
        match n {
            -128 => {}
            0..=127 => {
                let count = n as usize + 1;
                let end = pos.checked_add(count).ok_or(Error::Corrupt)?;
                input.read_exact(out.get_mut(pos..end).ok_or(Error::Corrupt)?)?;
                pos = end;
            }
            _ => {
                let count = (1i16 - i16::from(n)) as usize;
                let end = pos.checked_add(count).ok_or(Error::Corrupt)?;
                let value = read_array::<1>(&mut input)?[0];
                out.get_mut(pos..end).ok_or(Error::Corrupt)?.fill(value);
                pos = end;
            }
        }
    }
    if pos != out.len() {
        return Err(Error::Corrupt);
    }
    Ok(())
}
fn prediction(row: &mut [u8], depth: u16) -> Result<()> {
    match depth {
        8 | 32 => {
            let mut prev = 0u8;
            for b in row {
                *b = b.wrapping_add(prev);
                prev = *b;
            }
        }
        16 => {
            let mut prev = 0u16;
            for pair in row.chunks_exact_mut(2) {
                prev = prev.wrapping_add(u16::from_be_bytes([pair[0], pair[1]]));
                pair.copy_from_slice(&prev.to_be_bytes());
            }
        }
        _ => return Err(Error::UnsupportedMode),
    }
    Ok(())
}
fn srgb(x: f64) -> f64 {
    if x <= 0.0031308 {
        12.92 * x
    } else {
        1.055 * x.powf(1. / 2.4) - 0.055
    }
}
fn quant(x: f64) -> u8 {
    (x.clamp(0., 1.) * 255.).round() as u8
}
fn linear_sample(row: &[u8], x: usize, predicted: bool) -> Result<f64> {
    let b = if predicted {
        let w = row.len() / 4;
        [
            *row.get(x).ok_or(Error::Corrupt)?,
            *row.get(x + w).ok_or(Error::Corrupt)?,
            *row.get(x + w * 2).ok_or(Error::Corrupt)?,
            *row.get(x + w * 3).ok_or(Error::Corrupt)?,
        ]
    } else {
        row.get(x * 4..x * 4 + 4)
            .ok_or(Error::Corrupt)?
            .try_into()
            .map_err(|_| Error::Corrupt)?
    };
    Ok(f64::from(f32::from_bits(u32::from_be_bytes(b))).clamp(0., 1.))
}
fn linear16(v: f64) -> u16 {
    (v * 65535.).round() as u16
}
fn display_linear(v: u16) -> u8 {
    quant(srgb(f64::from(v) / 65535.))
}
fn sample(row: &[u8], x: usize, depth: u16, color: bool, predicted: bool) -> Result<u8> {
    Ok(match depth {
        1 => {
            let set = *row.get(x / 8).ok_or(Error::Corrupt)? & (128 >> (x % 8)) != 0;
            if set != color { 255 } else { 0 }
        }
        8 => *row.get(x).ok_or(Error::Corrupt)?,
        16 => {
            let b = row.get(x * 2..x * 2 + 2).ok_or(Error::Corrupt)?;
            ((u32::from(u16::from_be_bytes([b[0], b[1]])) * 255 + 32767) / 65535) as u8
        }
        32 => {
            let v = linear_sample(row, x, predicted)?;
            if color {
                display_linear(linear16(v))
            } else {
                quant(v)
            }
        }
        _ => return Err(Error::UnsupportedMode),
    })
}
/// 16-bit Lab stores a and b as `(value + 128) * 256`, unlike the other samples,
/// whose full scale is 65,535. Checked against Photoshop's own conversion.
fn lab16_axis(row: &[u8], x: usize) -> Result<u8> {
    let b = row.get(x * 2..x * 2 + 2).ok_or(Error::Corrupt)?;
    Ok(((u32::from(u16::from_be_bytes([b[0], b[1]])) + 128) / 256).min(255) as u8)
}
fn lab(p: &mut [u8]) {
    let l = f64::from(p[0]) * 100. / 255.;
    let a = f64::from(p[1]) - 128.;
    let b = f64::from(p[2]) - 128.;
    let fy = (l + 16.) / 116.;
    let f = |v: f64| {
        if v > 6. / 29. {
            v * v * v
        } else {
            3. * (6. / 29_f64).powi(2) * (v - 4. / 29.)
        }
    };
    let x = 0.96422 * f(fy + a / 500.);
    let y = f(fy);
    let z = 0.82521 * f(fy - b / 200.);
    // Bradford D50 -> D65, then XYZ -> linear sRGB.
    let [x, y, z] = [
        0.9555766 * x - 0.0230393 * y + 0.0631636 * z,
        -0.0282895 * x + 1.0099416 * y + 0.0210077 * z,
        0.0122982 * x - 0.0204830 * y + 1.3299098 * z,
    ];
    p[0] = quant(srgb(3.2404542 * x - 1.5371385 * y - 0.4985314 * z));
    p[1] = quant(srgb(-0.9692660 * x + 1.8760108 * y + 0.0415560 * z));
    p[2] = quant(srgb(0.0556434 * x - 0.2040259 * y + 1.0572252 * z));
}
pub(super) fn prepare_ink_row(stored: &[u8], ink: &mut [u8]) {
    for (dst, src) in ink.iter_mut().zip(stored) {
        *dst = 255 - *src;
    }
}
fn convert_cmyk(
    output: &mut [u8],
    width: usize,
    icc: Option<&[u8]>,
    cancel: Option<&AtomicBool>,
) -> Result<()> {
    let transform = icc.and_then(|icc| {
        catch_unwind(AssertUnwindSafe(|| {
            let profile = moxcms::ColorProfile::new_from_slice_with_options(
                icc,
                moxcms::ParsingOptions {
                    max_profile_size: MAX_ICC as usize + 1,
                    ..Default::default()
                },
            )
            .ok()?;
            if profile.color_space != moxcms::DataColorSpace::Cmyk {
                return None;
            }
            profile
                .create_transform_8bit(
                    moxcms::Layout::Rgba,
                    &moxcms::ColorProfile::new_srgb(),
                    moxcms::Layout::Rgb,
                    moxcms::TransformOptions::default(),
                )
                .ok()
        }))
        .ok()
        .flatten()
    });
    let mut ink = buffer(width * 4)?;
    let mut rgb = buffer(width * 3)?;
    for row in output.chunks_exact_mut(width * 4) {
        checkpoint(cancel)?;
        let ok = if let Some(transform) = transform.as_ref() {
            prepare_ink_row(row, &mut ink);
            if !catch_unwind(AssertUnwindSafe(|| transform.transform(&ink, &mut rgb)))
                .is_ok_and(|r| r.is_ok())
            {
                return Err(Error::IccTransform);
            }
            true
        } else {
            false
        };
        for (i, p) in row.chunks_exact_mut(4).enumerate() {
            if ok {
                p[..3].copy_from_slice(&rgb[i * 3..i * 3 + 3]);
            } else {
                let k = u16::from(p[3]);
                for c in &mut p[..3] {
                    *c = ((u16::from(*c) * k + 127) / 255) as u8;
                }
            }
            p[3] = 255;
        }
    }
    Ok(())
}
struct Rows<'a> {
    h: &'a Header,
    base: usize,
    needed: usize,
    output: &'a mut [u8],
    linear: &'a mut [u16],
    icc: Option<&'a [u8]>,
    cancel: Option<&'a AtomicBool>,
}
impl Rows<'_> {
    fn read(
        &mut self,
        reader: &mut impl Read,
        compression: u16,
        lengths: Option<&[u32]>,
    ) -> Result<()> {
        let w = self.h.dims[0] as usize;
        let height = self.h.dims[1] as usize;
        let mut row = buffer(self.h.row_len()?)?;
        for c in 0..self.needed {
            for y in 0..height {
                checkpoint(self.cancel)?;
                if compression == 1 {
                    packbits(
                        reader,
                        u64::from(
                            *lengths
                                .and_then(|v| v.get(c * height + y))
                                .ok_or(Error::Corrupt)?,
                        ),
                        &mut row,
                        self.cancel,
                    )?;
                } else {
                    read_chunks(reader, &mut row, self.cancel)?;
                }
                if compression == 3 {
                    prediction(&mut row, self.h.depth)?;
                }
                let line = self
                    .output
                    .get_mut(y * w * 4..(y + 1) * w * 4)
                    .ok_or(Error::Corrupt)?;
                for (x, p) in line.chunks_exact_mut(4).enumerate() {
                    if !self.linear.is_empty() {
                        let i = (y * w + x) * self.base;
                        let v = linear_sample(&row, x, compression == 3)?;
                        if c < self.base {
                            self.linear[i + c] = linear16(v);
                        } else {
                            p[3] = quant(v);
                            for (j, out) in p[..3].iter_mut().enumerate() {
                                let stored = self.linear[i + if self.base == 1 { 0 } else { j }];
                                *out = if v == 0. {
                                    0
                                } else if v == 1. {
                                    display_linear(stored)
                                } else {
                                    quant(srgb(
                                        ((f64::from(stored) / 65535. - (1. - v)) / v).clamp(0., 1.),
                                    ))
                                };
                            }
                        }
                        continue;
                    }
                    let value = if self.h.mode == 9 && self.h.depth == 16 && matches!(c, 1 | 2) {
                        lab16_axis(&row, x)?
                    } else {
                        sample(&row, x, self.h.depth, c < self.base, compression == 3)?
                    };
                    if c == self.base {
                        p[3] = value;
                    } else if self.base == 1 {
                        if let Some(palette) = self.h.palette.as_ref() {
                            let i = usize::from(value);
                            p[..3].copy_from_slice(&[
                                palette[i],
                                palette[i + 256],
                                palette[i + 512],
                            ]);
                            if self.h.transparent == Some(u16::from(value)) {
                                p[3] = 0;
                            }
                        } else {
                            p[..3].fill(value);
                        }
                    } else {
                        p[c] = value;
                    }
                }
            }
            if c + 1 == self.base {
                if self.h.mode == 4 {
                    convert_cmyk(self.output, w, self.icc, self.cancel)?;
                }
                if self.h.mode == 9 {
                    for line in self.output.chunks_exact_mut(w * 4) {
                        checkpoint(self.cancel)?;
                        for p in line.chunks_exact_mut(4) {
                            lab(p);
                        }
                    }
                }
            }
        }
        Ok(())
    }
}
pub(super) fn decode(
    r: &mut (impl Read + Seek),
    limits: Limits,
    ticket: &mut Ticket<'_>,
) -> Result<Raster> {
    match decode_with_icc(r, limits, ticket, true) {
        Err(Error::IccTransform) => decode_with_icc(r, limits, ticket, false),
        result => result,
    }
}
fn decode_with_icc(
    r: &mut (impl Read + Seek),
    limits: Limits,
    ticket: &mut Ticket<'_>,
    use_icc: bool,
) -> Result<Raster> {
    let cancel = ticket.cancel;
    checkpoint(cancel)?;
    let h = header(r, true, cancel)?;
    let (base, needed, size) = h.layout(limits)?;
    let linear_len = if h.depth == 32 && needed > base && matches!(h.mode, 1 | 3 | 8) {
        (size / 4).checked_mul(base).ok_or(Error::TooLarge)?
    } else {
        0
    };
    let linear_bytes = linear_len.checked_mul(2).ok_or(Error::TooLarge)?;
    let total = size.checked_add(linear_bytes).ok_or(Error::TooLarge)?;
    if total as u64 > limits.output_bytes {
        return Err(Error::TooLarge);
    }
    r.seek(SeekFrom::Start(h.composite))?;
    let compression = be16(r)?;
    let height = h.dims[1] as usize;
    let channels = usize::from(h.channels);
    let lengths = match compression {
        0 => {
            let planes = h.row_len()? as u64 * height as u64 * needed as u64;
            end_at(r.stream_position()?, planes, h.len)?;
            None
        }
        1 => {
            let table_count = channels * height;
            end_at(
                r.stream_position()?,
                table_count as u64 * if h.version == 1 { 2 } else { 4 },
                h.len,
            )?;
            let mut lengths = Vec::new();
            lengths
                .try_reserve_exact(needed * height)
                .map_err(|_| Error::TooLarge)?;
            let mut total = 0u64;
            for i in 0..table_count {
                if i % 1024 == 0 {
                    checkpoint(cancel)?;
                }
                let n = if h.version == 1 {
                    u32::from(be16(r)?)
                } else {
                    be32(r)?
                };
                if i < needed * height {
                    total = total.checked_add(u64::from(n)).ok_or(Error::Corrupt)?;
                    lengths.push(n);
                }
            }
            end_at(r.stream_position()?, total, h.len)?;
            Some(lengths)
        }
        2 | 3 => None,
        _ => return Err(Error::UnsupportedMode),
    };
    let data_start = r.stream_position()?;
    ticket.ensure(
        [
            u32::try_from(total.div_ceil(4)).map_err(|_| Error::TooLarge)?,
            1,
        ],
        linear_bytes as u64,
    )?;
    let icc = if h.mode == 4 && use_icc {
        if let Some(res) = h.icc {
            r.seek(SeekFrom::Start(res.pos))?;
            let mut b = buffer(res.len as usize)?;
            read_chunks(r, &mut b, cancel)?;
            Some(b)
        } else {
            None
        }
    } else {
        None
    };
    r.seek(SeekFrom::Start(data_start))?;
    let mut linear = Vec::new();
    linear
        .try_reserve_exact(linear_len)
        .map_err(|_| Error::TooLarge)?;
    linear.resize(linear_len, 0u16);
    let mut output = buffer(size)?;
    for p in output.chunks_exact_mut(4) {
        p[3] = 255;
    }
    let mut rows = Rows {
        h: &h,
        base,
        needed,
        output: &mut output,
        linear: &mut linear,
        icc: icc.as_deref(),
        cancel,
    };
    if compression >= 2 {
        let mut reader = ZlibDecoder::new(r.take(h.len - data_start));
        rows.read(&mut reader, compression, None)?;
    } else {
        rows.read(r, compression, lengths.as_deref())?;
    }
    if needed > base && h.depth != 32 && matches!(h.mode, 1 | 3 | 8) {
        for row in output.chunks_exact_mut(h.dims[0] as usize * 4) {
            checkpoint(cancel)?;
            for p in row.chunks_exact_mut(4) {
                let a = i32::from(p[3]);
                for c in &mut p[..3] {
                    *c = if a == 0 {
                        0
                    } else {
                        ((i32::from(*c) * 255 - (255 - a) * 255 + a / 2) / a).clamp(0, 255) as u8
                    };
                }
            }
        }
    }
    Ok(Raster {
        image: DynamicImage::ImageRgba8(
            image::RgbaImage::from_raw(h.dims[0], h.dims[1], output).ok_or(Error::Corrupt)?,
        ),
        preview: None,
    })
}
pub(super) fn preview(
    r: &mut (impl Read + Seek),
    limits: Limits,
    ticket: &mut Ticket<'_>,
) -> Result<Raster> {
    let cancel = ticket.cancel;
    let h = header(r, false, cancel)?;
    let (res, bgr) = h.thumb.ok_or(Error::NoComposite)?;
    r.seek(SeekFrom::Start(res.pos))?;
    let format = be32(r)?;
    let _w = be32(r)?;
    let _height = be32(r)?;
    let _row = be32(r)?;
    let _total = be32(r)?;
    let compressed = u64::from(be32(r)?);
    let _bits = be16(r)?;
    let _planes = be16(r)?;
    if format != 1 {
        return Err(Error::Corrupt);
    }
    let compressed = compressed.min(res.len - 28);
    if compressed > MAX_JPEG {
        return Err(Error::TooLarge);
    }
    let mut bytes = buffer(compressed as usize)?;
    read_chunks(r, &mut bytes, cancel)?;
    let mut image = catch_unwind(AssertUnwindSafe(|| -> Result<image::RgbaImage> {
        let decoder =
            image::codecs::jpeg::JpegDecoder::new(Cursor::new(&bytes)).map_err(image_error)?;
        let (w, height) = decoder.dimensions();
        limits.size([w, height], JPEG_EDGE)?;
        ticket.ensure([w, height], compressed)?;
        Ok(DynamicImage::from_decoder(decoder)
            .map_err(image_error)?
            .into_rgba8())
    }))
    .map_err(|_| Error::Corrupt)??;
    if bgr {
        for p in image.pixels_mut() {
            p.0.swap(0, 2);
        }
    }
    checkpoint(cancel)?;
    Ok(Raster {
        image: DynamicImage::ImageRgba8(image),
        preview: Some(EmbeddedPreview {
            original: Some(h.dims),
        }),
    })
}
