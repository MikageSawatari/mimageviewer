use std::mem::size_of;
use std::sync::OnceLock;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_IMAGE, MEMORY_BASIC_INFORMATION, PAGE_READONLY, VirtualQuery,
};

pub(crate) type Section = (usize, usize);

pub(crate) fn sections() -> &'static [Section] {
    static SECTIONS: OnceLock<Vec<Section>> = OnceLock::new();
    SECTIONS.get_or_init(|| read_sections().unwrap_or_default())
}

pub(crate) fn contains(text: &str, sections: &[Section]) -> bool {
    let start = text.as_ptr() as usize;
    start.checked_add(text.len()).is_some_and(|end| {
        !text.is_empty() && sections.iter().any(|&(lo, hi)| start >= lo && end <= hi)
    })
}

pub(crate) fn is_word(text: &str, sections: &[Section]) -> bool {
    text.len() >= 3
        && text.as_bytes()[0].is_ascii_alphabetic()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.:".contains(&b))
        && contains(text, sections)
}

fn u16_at(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        bytes.get(offset..offset.checked_add(2)?)?.try_into().ok()?,
    ))
}

fn u32_at(bytes: &[u8], offset: usize) -> Option<usize> {
    Some(u32::from_le_bytes(bytes.get(offset..offset.checked_add(4)?)?.try_into().ok()?) as usize)
}

fn read_sections() -> Option<Vec<Section>> {
    // SAFETY: the process image remains mapped for the process lifetime. VirtualQuery
    // bounds the read to committed, read-only image headers before parsing with slices.
    let (base, headers) = unsafe {
        let base = GetModuleHandleW(std::ptr::null());
        if base.is_null() {
            return None;
        }
        let mut region: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
        if VirtualQuery(
            base.cast(),
            &mut region,
            size_of::<MEMORY_BASIC_INFORMATION>(),
        ) == 0
            || region.BaseAddress != base.cast()
            || region.AllocationBase != base.cast()
            || region.State != MEM_COMMIT
            || region.Type != MEM_IMAGE
            || region.Protect != PAGE_READONLY
            || region.RegionSize > isize::MAX as usize
        {
            return None;
        }
        (
            base as usize,
            std::slice::from_raw_parts(base.cast::<u8>(), region.RegionSize),
        )
    };
    let declared = parse_sections(base, headers)?;
    let mut verified = Vec::new();
    for (start, end) in declared {
        let mut region = MEMORY_BASIC_INFORMATION::default();
        // SAFETY: VirtualQuery only describes the mapped address. The output
        // structure is initialized, correctly sized, and exclusive to this call.
        if unsafe {
            VirtualQuery(
                start as *const _,
                &mut region,
                size_of::<MEMORY_BASIC_INFORMATION>(),
            )
        } == 0
        {
            return None;
        }
        let region_start = region.BaseAddress as usize;
        let region_end = region_start.checked_add(region.RegionSize)?;
        if region.AllocationBase as usize == base
            && region.State == MEM_COMMIT
            && region.Type == MEM_IMAGE
            && region.Protect == PAGE_READONLY
            && region_start <= start
            && end <= region_end
        {
            verified.push((start, end));
        }
    }
    Some(verified)
}

fn parse_sections(base: usize, headers: &[u8]) -> Option<Vec<Section>> {
    if headers.get(..2)? != b"MZ" {
        return None;
    }
    let pe = u32_at(headers, 0x3c)?;
    if headers.get(pe..pe.checked_add(4)?)? != b"PE\0\0" {
        return None;
    }
    let coff = pe.checked_add(4)?;
    let count = usize::from(u16_at(headers, coff.checked_add(2)?)?);
    let optional_size = usize::from(u16_at(headers, coff.checked_add(16)?)?);
    let optional = coff.checked_add(20)?;
    if !matches!(u16_at(headers, optional)?, 0x10b | 0x20b) || optional_size < 64 {
        return None;
    }
    let image_size = u32_at(headers, optional.checked_add(56)?)?;
    let header_size = u32_at(headers, optional.checked_add(60)?)?;
    let table = optional.checked_add(optional_size)?;
    let end = table.checked_add(count.checked_mul(40)?)?;
    if count == 0 || end > header_size || end > headers.len() || header_size > image_size {
        return None;
    }
    let mut result = Vec::new();
    for section in headers[table..end].chunks_exact(40) {
        let size = u32_at(section, 8)?;
        let address = u32_at(section, 12)?;
        let flags = u32_at(section, 36)?;
        // Readable, non-writable, non-executable, non-discardable image data.
        if flags & 0xe200_0000 != 0x4000_0000 || size == 0 {
            continue;
        }
        let limit = address.checked_add(size)?;
        if address < header_size || limit > image_size {
            return None;
        }
        result.push((base.checked_add(address)?, base.checked_add(limit)?));
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_headers_and_writable_sections_are_rejected() {
        let mut image = vec![0_u8; 512];
        let base = 0x10000;
        assert!(parse_sections(base, &image).is_none());
        image[..2].copy_from_slice(b"MZ");
        image[0x3c..0x40].copy_from_slice(&64_u32.to_le_bytes());
        image[64..68].copy_from_slice(b"PE\0\0");
        image[70..72].copy_from_slice(&1_u16.to_le_bytes());
        image[84..86].copy_from_slice(&64_u16.to_le_bytes());
        image[88..90].copy_from_slice(&0x20b_u16.to_le_bytes());
        image[144..148].copy_from_slice(&0x3000_u32.to_le_bytes());
        image[148..152].copy_from_slice(&512_u32.to_le_bytes());
        image[160..164].copy_from_slice(&0x100_u32.to_le_bytes());
        image[164..168].copy_from_slice(&0x1000_u32.to_le_bytes());
        image[188..192].copy_from_slice(&0x4000_0000_u32.to_le_bytes());
        assert_eq!(parse_sections(base, &image), Some(vec![(0x11000, 0x11100)]));
        image[188..192].copy_from_slice(&0xc000_0000_u32.to_le_bytes());
        assert_eq!(parse_sections(base, &image), Some(vec![]));
        image[188..192].copy_from_slice(&0x4000_0000_u32.to_le_bytes());
        image[160..164].copy_from_slice(&0x3000_u32.to_le_bytes());
        assert!(parse_sections(base, &image).is_none());
        assert!(parse_sections(base, &image[..160]).is_none());
    }
}
