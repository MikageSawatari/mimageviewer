//! Direct, read-only entry points for development comparisons.
use super::*;
use std::{fs::File, io::BufReader, path::Path};

fn extension(path: &Path) -> Result<&str> {
    path.extension()
        .and_then(|ext| ext.to_str())
        .ok_or(Error::NotFormat)
}

pub fn builtin(path: &Path) -> Result<Raster> {
    decode(
        &mut BufReader::new(File::open(path)?),
        extension(path)?,
        Limits::new(None),
        &mut Ticket::new(Workload::Display, None),
    )
}

pub fn preview(path: &Path) -> Result<Raster> {
    embedded_preview(
        &mut BufReader::new(File::open(path)?),
        extension(path)?,
        Limits::new(None),
        &mut Ticket::new(Workload::Display, None),
    )
}

/// Raw `Canvas` fields of a .clip file and its database size.
pub fn clip_canvas(path: &Path) -> Result<((f64, f64, i32, f64), u64)> {
    clip::canvas_fields(&mut BufReader::new(File::open(path)?))
}

#[derive(Debug)]
pub struct Structure {
    pub version: u16,
    pub channels: u16,
    pub depth: u16,
    pub mode: u16,
    pub dimensions: [u32; 2],
    pub has_real_merged_data: bool,
    pub alpha: bool,
    pub icc: bool,
    pub compression: u16,
    pub file_len: u64,
}

pub fn structure(path: &Path) -> Result<Structure> {
    let mut reader = BufReader::new(File::open(path)?);
    let h = psd::header(&mut reader, true, None)?;
    reader.seek(SeekFrom::Start(h.composite))?;
    let compression = be16(&mut reader)?;
    Ok(Structure {
        version: h.version,
        channels: h.channels,
        depth: h.depth,
        mode: h.mode,
        dimensions: h.dims,
        has_real_merged_data: h.real,
        // Photoshop writes 0xFFFF when an indexed image has no transparent entry.
        alpha: h.alpha || (h.mode == 2 && h.transparent.is_some_and(|index| index < 256)),
        icc: h.icc.is_some(),
        compression,
        file_len: h.len,
    })
}
