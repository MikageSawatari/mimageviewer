//! Bounded, read-only cover extraction. No rendering or image decoding happens here.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::io;

const MAX_ENTRIES: usize = 200_000;
const EOCD_SEARCH_LIMIT: usize = 65_535 + 22;
const SMALL_XML_LIMIT: usize = 1024 * 1024;
const DOCUMENT_LIMIT: usize = 4 * 1024 * 1024;
const IMAGE_LIMIT: usize = 16 * 1024 * 1024;
const EXPLICIT_MIN_EDGE: u32 = 64;
const FIRST_PAGE_MIN_EDGE: u32 = 200;
const FIRST_PAGE_MAX_ASPECT_NUMERATOR: u64 = 5;
const FIRST_PAGE_MAX_ASPECT_DENOMINATOR: u64 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CoverRule {
    CoverImage,
    MetaCover,
    FirstPage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CoverNoneReason {
    NoCandidate,
    Drm,
    Invalid,
    TooLarge,
    TooManyEntries,
}

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum CoverSelection {
    Found {
        rule: CoverRule,
        member: String,
        media_type: &'static str,
        width: u32,
        height: u32,
        bytes_base64: String,
    },
    None {
        reason: CoverNoneReason,
    },
}

#[derive(Debug)]
enum CoverError {
    Content(CoverNoneReason),
    Io(io::Error),
}
impl From<EpubError> for CoverError {
    fn from(_: EpubError) -> Self {
        Self::Content(CoverNoneReason::Invalid)
    }
}
impl From<io::Error> for CoverError {
    fn from(error: io::Error) -> Self {
        if matches!(
            error.kind(),
            io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof
        ) {
            Self::Content(CoverNoneReason::Invalid)
        } else {
            Self::Io(error)
        }
    }
}
impl From<zip::result::ZipError> for CoverError {
    fn from(error: zip::result::ZipError) -> Self {
        match error {
            zip::result::ZipError::Io(error) => error.into(),
            _ => Self::Content(CoverNoneReason::Invalid),
        }
    }
}

/// Read actual expanded bytes, even when the ZIP's declared size is dishonest.
fn read_bounded<R: Read>(reader: R, limit: usize) -> Result<Vec<u8>, CoverError> {
    let mut bytes = Vec::new();
    reader.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(CoverError::Content(CoverNoneReason::TooLarge));
    }
    Ok(bytes)
}
fn member<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    name: &str,
    limit: usize,
) -> Result<Option<Vec<u8>>, CoverError> {
    match zip.by_name(name) {
        Ok(file) => read_bounded(file, limit).map(Some),
        Err(zip::result::ZipError::FileNotFound) => Ok(None),
        Err(error) => Err(error.into()),
    }
}
fn required_member<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    name: &str,
    limit: usize,
) -> Result<Vec<u8>, CoverError> {
    member(zip, name, limit)?.ok_or(CoverError::Content(CoverNoneReason::Invalid))
}

/// The byte signature, rather than OPF media-type or filename, owns acceptance.
fn raster_dimensions(bytes: &[u8]) -> Option<(&'static str, u32, u32)> {
    let (format, media_type) = match image::guess_format(bytes).ok()? {
        image::ImageFormat::Jpeg => (image::ImageFormat::Jpeg, "image/jpeg"),
        image::ImageFormat::Png => (image::ImageFormat::Png, "image/png"),
        _ => return None,
    };
    let (width, height) = image::ImageReader::with_format(Cursor::new(bytes), format)
        .into_dimensions()
        .ok()?;
    Some((media_type, width, height))
}
fn candidate<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    encrypted: &HashSet<String>,
    path: &str,
    rule: CoverRule,
    oversized: &mut bool,
) -> Result<Option<CoverSelection>, CoverError> {
    if encrypted.contains(path) {
        return Ok(None);
    }
    let bytes = match member(zip, path, IMAGE_LIMIT) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Ok(None),
        Err(CoverError::Content(CoverNoneReason::TooLarge)) => {
            *oversized = true;
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    let Some((media_type, width, height)) = raster_dimensions(&bytes) else {
        return Ok(None);
    };
    let min_edge = if rule == CoverRule::FirstPage {
        FIRST_PAGE_MIN_EDGE
    } else {
        EXPLICIT_MIN_EDGE
    };
    if width.min(height) < min_edge
        || (rule == CoverRule::FirstPage
            && u64::from(width.max(height)) * FIRST_PAGE_MAX_ASPECT_DENOMINATOR
                > u64::from(width.min(height)) * FIRST_PAGE_MAX_ASPECT_NUMERATOR)
    {
        return Ok(None);
    }
    Ok(Some(CoverSelection::Found {
        rule,
        member: path.into(),
        media_type,
        width,
        height,
        bytes_base64: STANDARD.encode(bytes),
    }))
}
fn select_from_archive<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
) -> Result<CoverSelection, CoverError> {
    if zip.len() > MAX_ENTRIES {
        return Err(CoverError::Content(CoverNoneReason::TooManyEntries));
    }
    // file_names reads only the central directory already parsed by ZipArchive.
    for name in zip.file_names() {
        if name.ends_with('/') {
            safe_directory_path(name)?;
        } else {
            safe_path(name)?;
        }
    }
    if zip
        .file_names()
        .any(|name| matches!(name, "META-INF/rights.xml" | "META-INF/license.lcpl"))
    {
        return Err(CoverError::Content(CoverNoneReason::Drm));
    }
    let encryption = match member(zip, "META-INF/encryption.xml", SMALL_XML_LIMIT)? {
        Some(bytes) => encryption_info(&bytes)?,
        None => EncryptionInfo::default(),
    };
    if encryption.drm {
        return Err(CoverError::Content(CoverNoneReason::Drm));
    }
    let container = required_member(zip, "META-INF/container.xml", SMALL_XML_LIMIT)?;
    let opf_path = container_path(&container)?;
    let opf_bytes = required_member(zip, &opf_path, DOCUMENT_LIMIT)?;
    let opf = parse_opf(&opf_bytes, &opf_path)?;
    let mut oversized = false;
    // At most one candidate in each of the three rules is expanded.
    if let Some(item) = opf
        .manifest
        .iter()
        .find(|item| item.properties.iter().any(|p| p == "cover-image"))
        && let Some(found) = candidate(
            zip,
            &encryption.members,
            &item.path,
            CoverRule::CoverImage,
            &mut oversized,
        )?
    {
        return Ok(found);
    }
    if let Some(meta) = &opf.meta_cover {
        let normalized = resolve(&opf_path, meta).ok().map(|r| r.path);
        let item = opf
            .manifest
            .iter()
            .find(|item| item.id == *meta)
            .or_else(|| {
                opf.manifest.iter().find(|item| {
                    item.href == *meta
                        || item.path == *meta
                        || normalized.as_ref() == Some(&item.path)
                })
            });
        if let Some(item) = item
            && let Some(found) = candidate(
                zip,
                &encryption.members,
                &item.path,
                CoverRule::MetaCover,
                &mut oversized,
            )?
        {
            return Ok(found);
        }
    }
    // Do not scan later spine entries, including when the first is linear="no".
    let first = opf
        .refs
        .first()
        .and_then(|(idref, _, _)| opf.manifest.iter().find(|item| item.id == *idref));
    if let Some(first) = first {
        let path = if first.media_type == "application/xhtml+xml" || first.media_type == "text/html"
        {
            // Obfuscated XHTML is not a usable source of a direct image either.
            if encryption.members.contains(&first.path) {
                None
            } else {
                member(zip, &first.path, DOCUMENT_LIMIT)?
                    .map(|bytes| xhtml_info(&bytes, &first.path))
                    .transpose()?
                    .and_then(|(_, direct)| direct.map(|r| r.path))
            }
        } else if first.media_type.starts_with("image/") && first.media_type != "image/svg+xml" {
            Some(first.path.clone())
        } else {
            None
        };
        if let Some(path) = path
            && let Some(found) = candidate(
                zip,
                &encryption.members,
                &path,
                CoverRule::FirstPage,
                &mut oversized,
            )?
        {
            return Ok(found);
        }
    }
    Ok(CoverSelection::None {
        reason: if oversized {
            CoverNoneReason::TooLarge
        } else {
            CoverNoneReason::NoCandidate
        },
    })
}
fn finish(result: Result<CoverSelection, CoverError>) -> io::Result<CoverSelection> {
    match result {
        Ok(selection) => Ok(selection),
        Err(CoverError::Content(reason)) => Ok(CoverSelection::None { reason }),
        Err(CoverError::Io(error)) => Err(error),
    }
}
fn read_at<const N: usize>(reader: &mut (impl Read + Seek), offset: u64) -> Option<[u8; N]> {
    reader.seek(io::SeekFrom::Start(offset)).ok()?;
    let mut bytes = [0; N];
    reader.read_exact(&mut bytes).ok()?;
    Some(bytes)
}

fn zip64_declared_entries(reader: &mut (impl Read + Seek), eocd_offset: u64) -> Option<u64> {
    let locator_offset = eocd_offset.checked_sub(20)?;
    let locator = read_at::<20>(reader, locator_offset)?;
    if &locator[..4] != b"PK\x06\x07" {
        return None;
    }
    let record_offset = u64::from_le_bytes(locator[8..16].try_into().ok()?);
    let record = read_at::<56>(reader, record_offset)?;
    if &record[..4] != b"PK\x06\x06" {
        return None;
    }
    let record_size = u64::from_le_bytes(record[4..12].try_into().ok()?);
    if record_size < 44
        || record_offset.checked_add(record_size)?.checked_add(12)? != locator_offset
    {
        return None;
    }
    let on_disk = u64::from_le_bytes(record[24..32].try_into().ok()?);
    let total = u64::from_le_bytes(record[32..40].try_into().ok()?);
    Some(on_disk.max(total))
}

/// Inspect only bounded footer data, before ZipArchive parses and deduplicates names.
/// Unreadable/malformed footers retain the existing ZipArchive error handling.
fn declared_entries(reader: &mut (impl Read + Seek)) -> Option<u64> {
    let end = reader.seek(io::SeekFrom::End(0)).ok()?;
    let length = usize::try_from(end.min(EOCD_SEARCH_LIMIT as u64)).ok()?;
    if length < 22 {
        return None;
    }
    let start = end - length as u64;
    reader.seek(io::SeekFrom::Start(start)).ok()?;
    let mut tail = vec![0; length];
    reader.read_exact(&mut tail).ok()?;
    for offset in (0..=length - 22).rev() {
        if &tail[offset..offset + 4] != b"PK\x05\x06" {
            continue;
        }
        let comment_length =
            u16::from_le_bytes(tail[offset + 20..offset + 22].try_into().ok()?) as usize;
        if offset + 22 + comment_length > length {
            continue;
        }
        let on_disk = u16::from_le_bytes(tail[offset + 8..offset + 10].try_into().ok()?);
        let total = u16::from_le_bytes(tail[offset + 10..offset + 12].try_into().ok()?);
        return Some(
            zip64_declared_entries(reader, start + offset as u64)
                .unwrap_or(u64::from(on_disk.max(total))),
        );
    }
    None
}

fn select_reader_with_entry_limit<R: Read + Seek>(
    mut reader: R,
    max_entries: usize,
) -> io::Result<CoverSelection> {
    if declared_entries(&mut reader).is_some_and(|count| count > max_entries as u64) {
        return Ok(CoverSelection::None {
            reason: CoverNoneReason::TooManyEntries,
        });
    }
    finish(
        ZipArchive::new(reader)
            .map_err(CoverError::from)
            .and_then(|mut zip| select_from_archive(&mut zip)),
    )
}
fn select_reader<R: Read + Seek>(reader: R) -> io::Result<CoverSelection> {
    select_reader_with_entry_limit(reader, MAX_ENTRIES)
}
/// Open the EPUB read-only and keep all member expansion bounded.
/// I/O failures remain transient errors; properties of the book are JSON `none`.
pub fn select_cover(path: &Path) -> io::Result<CoverSelection> {
    select_reader(File::open(path)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        cell::Cell,
        io::{SeekFrom, Write},
        rc::Rc,
    };
    use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

    const CONTAINER: &[u8] = br#"<container><rootfile full-path="OPS/content.opf"/></container>"#;
    const PAGE: &[u8] = br#"<html><body><img src="first.png"/></body></html>"#;
    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut output = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image::RgbImage::new(width, height))
            .write_to(&mut output, image::ImageFormat::Png)
            .unwrap();
        output.into_inner()
    }
    fn jpeg(width: u32, height: u32) -> Vec<u8> {
        let mut output = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image::RgbImage::new(width, height))
            .write_to(&mut output, image::ImageFormat::Jpeg)
            .unwrap();
        output.into_inner()
    }
    fn archive(files: &[(&str, &[u8])], compression: CompressionMethod) -> Vec<u8> {
        let mut output = Cursor::new(Vec::new());
        {
            let mut writer = ZipWriter::new(&mut output);
            for (name, bytes) in files {
                writer
                    .start_file(
                        *name,
                        SimpleFileOptions::default().compression_method(compression),
                    )
                    .unwrap();
                writer.write_all(bytes).unwrap();
            }
            writer.finish().unwrap();
        }
        output.into_inner()
    }
    fn opf(metadata: &str, manifest: &str, spine: &str) -> String {
        format!(
            "<package><metadata>{metadata}</metadata><manifest>{manifest}</manifest><spine>{spine}</spine></package>"
        )
    }
    fn book(opf: &str, files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut all = vec![
            ("META-INF/container.xml", CONTAINER),
            ("OPS/content.opf", opf.as_bytes()),
        ];
        all.extend_from_slice(files);
        archive(&all, CompressionMethod::Deflated)
    }
    const FIRST_MANIFEST: &str =
        r#"<item id="p" href="p.xhtml" media-type="application/xhtml+xml"/>"#;
    const FIRST_SPINE: &str = r#"<itemref idref="p" linear="no"/>"#;
    fn select(bytes: &[u8]) -> CoverSelection {
        select_reader(Cursor::new(bytes)).unwrap()
    }
    fn assert_found(
        result: CoverSelection,
        expected_rule: CoverRule,
        expected_member: &str,
        image: &[u8],
    ) {
        match result {
            CoverSelection::Found {
                rule,
                member,
                bytes_base64,
                ..
            } => {
                assert_eq!(rule, expected_rule);
                assert_eq!(member, expected_member);
                assert_eq!(STANDARD.decode(bytes_base64).unwrap(), image);
            }
            other => panic!("expected cover, got {other:?}"),
        }
    }
    fn assert_none(result: CoverSelection, expected: CoverNoneReason) {
        assert!(
            matches!(result, CoverSelection::None { reason } if reason == expected),
            "{result:?}"
        );
    }

    #[test]
    fn cover_image_takes_priority_and_reports_actual_jpeg_metadata() {
        let explicit = jpeg(64, 90);
        let first = png(200, 300);
        let opf = opf(
            r#"<meta name="cover" content="p"/>"#,
            &format!(
                r#"<item id="c" href="cover.bin" media-type="image/png" properties="nav cover-image"/>{FIRST_MANIFEST}"#
            ),
            FIRST_SPINE,
        );
        let result = select(&book(
            &opf,
            &[
                ("OPS/cover.bin", &explicit),
                ("OPS/p.xhtml", PAGE),
                ("OPS/first.png", &first),
            ],
        ));
        let json = serde_json::to_value(&result).unwrap();
        assert_eq!(json["media_type"], "image/jpeg");
        assert_eq!(json["width"], 64);
        assert_eq!(json["height"], 90);
        assert_found(result, CoverRule::CoverImage, "OPS/cover.bin", &explicit);
    }
    #[test]
    fn meta_cover_accepts_id_href_and_normalized_member_path() {
        let image = png(64, 65);
        for meta in [
            "cover-id",
            "images/cover.png",
            "OPS/images/cover.png",
            "./images/cover.png",
        ] {
            let opf = opf(
                &format!(r#"<meta name="cover" content="{meta}"/>"#),
                &format!(
                    r#"<item id="cover-id" href="images/cover.png" media-type="image/png"/>{FIRST_MANIFEST}"#
                ),
                FIRST_SPINE,
            );
            assert_found(
                select(&book(&opf, &[("OPS/images/cover.png", &image)])),
                CoverRule::MetaCover,
                "OPS/images/cover.png",
                &image,
            );
        }
    }
    #[test]
    fn meta_cover_id_precedes_a_different_matching_href() {
        let image = png(64, 65);
        let opf = opf(
            r#"<meta name="cover" content="cover-id"/>"#,
            &format!(
                r#"<item id="other" href="cover-id" media-type="image/png"/><item id="cover-id" href="correct.png" media-type="image/png"/>{FIRST_MANIFEST}"#
            ),
            FIRST_SPINE,
        );
        assert_found(
            select(&book(&opf, &[("OPS/correct.png", &image)])),
            CoverRule::MetaCover,
            "OPS/correct.png",
            &image,
        );
    }
    #[test]
    fn unsupported_signatures_fall_through_to_meta_cover() {
        let image = png(64, 90);
        for bad in [
            b"<svg/>".as_slice(),
            b"GIF89a",
            b"RIFFxxxxWEBP",
            b"\x00\x00\x00\x18ftypavif",
        ] {
            let opf = opf(
                r#"<meta name="cover" content="meta"/>"#,
                &format!(
                    r#"<item id="bad" href="bad" properties="cover-image" media-type="image/png"/><item id="meta" href="meta.png" media-type="image/png"/>{FIRST_MANIFEST}"#
                ),
                FIRST_SPINE,
            );
            assert_found(
                select(&book(&opf, &[("OPS/bad", bad), ("OPS/meta.png", &image)])),
                CoverRule::MetaCover,
                "OPS/meta.png",
                &image,
            );
        }
    }
    #[test]
    fn svg_gif_webp_avif_declarations_do_not_override_png_signature() {
        let image = png(64, 90);
        for media in ["image/svg+xml", "image/gif", "image/webp", "image/avif"] {
            let opf = opf(
                "",
                &format!(
                    r#"<item id="c" href="cover" properties="cover-image" media-type="{media}"/>{FIRST_MANIFEST}"#
                ),
                FIRST_SPINE,
            );
            assert_found(
                select(&book(&opf, &[("OPS/cover", &image)])),
                CoverRule::CoverImage,
                "OPS/cover",
                &image,
            );
        }
    }
    #[test]
    fn missing_external_and_small_explicit_candidates_fall_through() {
        let small = png(63, 100);
        let image = png(200, 250);
        for (href, files) in [
            ("missing", vec![]),
            ("https://example.invalid/cover", vec![]),
            ("small", vec![("OPS/small", small.as_slice())]),
        ] {
            let opf = opf(
                "",
                &format!(
                    r#"<item id="c" href="{href}" properties="cover-image" media-type="image/png"/>{FIRST_MANIFEST}"#
                ),
                FIRST_SPINE,
            );
            let mut files = files;
            files.extend([("OPS/p.xhtml", PAGE), ("OPS/first.png", image.as_slice())]);
            assert_found(
                select(&book(&opf, &files)),
                CoverRule::FirstPage,
                "OPS/first.png",
                &image,
            );
        }
    }
    #[test]
    fn explicit_cover_rejects_either_edge_below_64() {
        for (width, height) in [(63, 100), (100, 63)] {
            let image = png(width, height);
            let opf = opf(
                "",
                &format!(
                    r#"<item id="c" href="cover" properties="cover-image" media-type="image/png"/>{FIRST_MANIFEST}"#
                ),
                FIRST_SPINE,
            );
            assert_none(
                select(&book(&opf, &[("OPS/cover", &image)])),
                CoverNoneReason::NoCandidate,
            );
        }
    }
    #[test]
    fn invalid_meta_candidate_falls_through_to_first_page() {
        let image = png(200, 250);
        let opf = opf(
            r#"<meta name="cover" content="absent"/>"#,
            FIRST_MANIFEST,
            FIRST_SPINE,
        );
        assert_found(
            select(&book(
                &opf,
                &[("OPS/p.xhtml", PAGE), ("OPS/first.png", &image)],
            )),
            CoverRule::FirstPage,
            "OPS/first.png",
            &image,
        );
    }
    #[test]
    fn first_page_accepts_direct_image_and_linear_no_xhtml() {
        let image = png(200, 500); // Exact aspect-ratio boundary is accepted.
        let direct = opf(
            "",
            r#"<item id="p" href="first.png" media-type="image/png"/>"#,
            FIRST_SPINE,
        );
        assert_found(
            select(&book(&direct, &[("OPS/first.png", &image)])),
            CoverRule::FirstPage,
            "OPS/first.png",
            &image,
        );
        let xhtml = opf("", FIRST_MANIFEST, FIRST_SPINE);
        assert_found(
            select(&book(
                &xhtml,
                &[("OPS/p.xhtml", PAGE), ("OPS/first.png", &image)],
            )),
            CoverRule::FirstPage,
            "OPS/first.png",
            &image,
        );
    }
    #[test]
    fn first_page_accepts_svg_image_wrapper_but_not_svg_spine_document() {
        let image = png(200, 300);
        let page = br#"<html><body><svg><image href="first.png"/></svg></body></html>"#;
        for (media, expected) in [("application/xhtml+xml", true), ("image/svg+xml", false)] {
            let opf = opf(
                "",
                &format!(r#"<item id="p" href="p.xhtml" media-type="{media}"/>"#),
                FIRST_SPINE,
            );
            let result = select(&book(
                &opf,
                &[("OPS/p.xhtml", page), ("OPS/first.png", &image)],
            ));
            if expected {
                assert_found(result, CoverRule::FirstPage, "OPS/first.png", &image);
            } else {
                assert_none(result, CoverNoneReason::NoCandidate);
            }
        }
    }
    #[test]
    fn first_page_rejects_body_text_two_images_external_images_and_other_elements() {
        let image = png(200, 300);
        let opf = opf("", FIRST_MANIFEST, FIRST_SPINE);
        for page in [
            r#"<html><body>text<img src="first.png"/></body></html>"#,
            r#"<html><body><img src="first.png"/><img src="first.png"/></body></html>"#,
            r#"<html><body><img src="https://example.invalid/first.png"/></body></html>"#,
            r#"<html><body><hr/><img src="first.png"/></body></html>"#,
        ] {
            assert_none(
                select(&book(
                    &opf,
                    &[("OPS/p.xhtml", page.as_bytes()), ("OPS/first.png", &image)],
                )),
                CoverNoneReason::NoCandidate,
            );
        }
    }
    #[test]
    fn first_page_rejects_small_logos_and_wide_ornaments() {
        assert_eq!(EXPLICIT_MIN_EDGE, 64);
        assert_eq!(FIRST_PAGE_MIN_EDGE, 200);
        assert_eq!(
            (
                FIRST_PAGE_MAX_ASPECT_NUMERATOR,
                FIRST_PAGE_MAX_ASPECT_DENOMINATOR
            ),
            (5, 2)
        );
        let opf = opf("", FIRST_MANIFEST, FIRST_SPINE);
        for (width, height) in [(200, 500), (500, 200)] {
            let image = png(width, height);
            assert_found(
                select(&book(
                    &opf,
                    &[("OPS/p.xhtml", PAGE), ("OPS/first.png", &image)],
                )),
                CoverRule::FirstPage,
                "OPS/first.png",
                &image,
            );
        }
        for (width, height) in [(199, 300), (300, 199), (200, 501), (501, 200)] {
            let image = png(width, height);
            assert_none(
                select(&book(
                    &opf,
                    &[("OPS/p.xhtml", PAGE), ("OPS/first.png", &image)],
                )),
                CoverNoneReason::NoCandidate,
            );
        }
    }
    #[test]
    fn never_reads_second_spine_item_or_uses_guide() {
        let image = png(200, 300);
        let opf = opf(
            "",
            &format!(
                r#"{FIRST_MANIFEST}<item id="second" href="first.png" media-type="image/png"/>"#
            ),
            &format!(r#"{FIRST_SPINE}<itemref idref="second"/>"#),
        );
        let opf = opf.replace(
            "</package>",
            r#"<guide><reference type="cover" href="first.png"/></guide></package>"#,
        );
        assert_none(
            select(&book(
                &opf,
                &[
                    ("OPS/p.xhtml", b"<html><body>text</body></html>"),
                    ("OPS/first.png", &image),
                ],
            )),
            CoverNoneReason::NoCandidate,
        );
    }
    #[test]
    fn no_candidate_and_invalid_zip_are_deterministic_none() {
        assert_none(select(b"not a ZIP"), CoverNoneReason::Invalid);
        assert_none(
            select(&book(&opf("", FIRST_MANIFEST, FIRST_SPINE), &[])),
            CoverNoneReason::NoCandidate,
        );
        assert_none(select(&book("<package/>", &[])), CoverNoneReason::Invalid);
    }
    #[test]
    fn encrypted_explicit_member_falls_through_to_unencrypted_first_page() {
        let image = png(200, 300);
        let encryption = br#"<encryption><EncryptedData><EncryptionMethod Algorithm="http://www.idpf.org/2008/embedding"/><CipherData><CipherReference URI="OPS/c%6fver.png"/></CipherData></EncryptedData></encryption>"#;
        let opf = opf(
            "",
            &format!(
                r#"<item id="c" href="cover.png" properties="cover-image" media-type="image/png"/>{FIRST_MANIFEST}"#
            ),
            FIRST_SPINE,
        );
        assert_found(
            select(&book(
                &opf,
                &[
                    ("META-INF/encryption.xml", encryption),
                    ("OPS/cover.png", &image),
                    ("OPS/p.xhtml", PAGE),
                    ("OPS/first.png", &image),
                ],
            )),
            CoverRule::FirstPage,
            "OPS/first.png",
            &image,
        );
    }
    #[test]
    fn encrypted_first_page_image_and_xhtml_are_not_selected() {
        let image = png(200, 300);
        let opf = opf("", FIRST_MANIFEST, FIRST_SPINE);
        for name in ["OPS/first.png", "OPS/p.xhtml"] {
            let encryption = format!(
                r#"<encryption><EncryptedData><EncryptionMethod Algorithm="http://ns.adobe.com/pdf/enc#RC"/><CipherReference URI="{name}"/></EncryptedData></encryption>"#
            );
            assert_none(
                select(&book(
                    &opf,
                    &[
                        ("META-INF/encryption.xml", encryption.as_bytes()),
                        ("OPS/p.xhtml", PAGE),
                        ("OPS/first.png", &image),
                    ],
                )),
                CoverNoneReason::NoCandidate,
            );
        }
    }
    #[test]
    fn encryption_parser_preserves_drm_rules_and_collects_members() {
        for (methods, expected) in [
            ("", true),
            (
                r#"<EncryptionMethod Algorithm="http://www.idpf.org/2008/embedding"/>"#,
                false,
            ),
            (
                r#"<EncryptionMethod Algorithm="http://ns.adobe.com/pdf/enc#RC"/>"#,
                false,
            ),
            (r#"<EncryptionMethod Algorithm="aes256"/>"#, true),
            (r#"<EncryptionMethod/>"#, true),
        ] {
            let xml = format!(
                r#"<encryption><EncryptedData>{methods}<CipherReference URI="OPS/a%20b.png"/><CipherReference URI="OPS/../fonts/font.otf"/></EncryptedData></encryption>"#
            );
            let info = encryption_info(xml.as_bytes()).unwrap();
            assert_eq!(info.drm, expected);
            assert_eq!(encryption_is_drm(xml.as_bytes()).unwrap(), expected);
            assert_eq!(
                info.members,
                HashSet::from(["OPS/a b.png".to_owned(), "fonts/font.otf".to_owned()])
            );
        }
    }
    #[test]
    fn rights_and_lcp_are_detected_by_name_without_reading_member_contents() {
        // Deliberately invalid compressed data: reading either payload would fail.
        for name in ["META-INF/rights.xml", "META-INF/license.lcpl"] {
            let mut bytes = archive(&[(name, b"payload")], CompressionMethod::Deflated);
            let offset = ZipArchive::new(Cursor::new(&bytes))
                .unwrap()
                .by_name(name)
                .unwrap()
                .data_start() as usize;
            bytes[offset] = 0xff;
            assert_none(select(&bytes), CoverNoneReason::Drm);
        }
    }
    #[test]
    fn drm_algorithm_is_none_drm() {
        let encryption = br#"<encryption><EncryptedData><EncryptionMethod Algorithm="http://www.w3.org/2001/04/xmlenc#aes256-cbc"/></EncryptedData></encryption>"#;
        assert_none(
            select(&archive(
                &[("META-INF/encryption.xml", encryption)],
                CompressionMethod::Deflated,
            )),
            CoverNoneReason::Drm,
        );
    }
    #[test]
    fn unsafe_archive_names_and_manifest_references_are_invalid() {
        for name in ["../evil", "CON.txt", "OPS\\evil", "/absolute"] {
            assert_none(
                select(&archive(&[(name, b"")], CompressionMethod::Stored)),
                CoverNoneReason::Invalid,
            );
        }
        let opf = opf(
            "",
            r#"<item id="p" href="../../evil" media-type="image/png"/>"#,
            FIRST_SPINE,
        );
        assert_none(select(&book(&opf, &[])), CoverNoneReason::Invalid);
    }
    #[test]
    fn bounded_reader_stops_at_limit_plus_one() {
        let read_count = Rc::new(Cell::new(0));
        let counted = CountingReader {
            inner: Cursor::new(vec![0; 100]),
            count: read_count.clone(),
        };
        assert!(matches!(
            read_bounded(counted, 8),
            Err(CoverError::Content(CoverNoneReason::TooLarge))
        ));
        assert_eq!(read_count.get(), 9);
        assert_eq!(read_bounded(Cursor::new([1; 8]), 8).unwrap(), [1; 8]);
    }
    fn forge_uncompressed_size(bytes: &mut [u8], name: &str) {
        // Both headers agree on a small size, while DEFLATE still expands the full payload.
        let mut at = 0;
        while at + 46 <= bytes.len() {
            if &bytes[at..at + 4] == b"PK\x01\x02" {
                let length =
                    u16::from_le_bytes(bytes[at + 28..at + 30].try_into().unwrap()) as usize;
                if bytes.get(at + 46..at + 46 + length) == Some(name.as_bytes()) {
                    bytes[at + 24..at + 28].copy_from_slice(&1u32.to_le_bytes());
                    let local =
                        u32::from_le_bytes(bytes[at + 42..at + 46].try_into().unwrap()) as usize;
                    bytes[local + 22..local + 26].copy_from_slice(&1u32.to_le_bytes());
                    return;
                }
            }
            at += 1;
        }
        panic!("central directory member missing");
    }
    #[test]
    fn all_xml_limits_use_expanded_bytes_even_when_declared_size_is_forged() {
        let opf = opf("", FIRST_MANIFEST, FIRST_SPINE);
        for (name, limit) in [
            ("META-INF/container.xml", SMALL_XML_LIMIT),
            ("META-INF/encryption.xml", SMALL_XML_LIMIT),
            ("OPS/content.opf", DOCUMENT_LIMIT),
            ("OPS/p.xhtml", DOCUMENT_LIMIT),
        ] {
            let large = vec![b' '; limit + 1];
            let mut files = vec![
                ("META-INF/container.xml", CONTAINER),
                ("OPS/content.opf", opf.as_bytes()),
            ];
            files.retain(|(existing, _)| *existing != name);
            files.push((name, &large));
            let bytes = archive(&files, CompressionMethod::Deflated);
            assert_none(select(&bytes), CoverNoneReason::TooLarge);
            let mut forged = bytes;
            forge_uncompressed_size(&mut forged, name);
            assert_none(select(&forged), CoverNoneReason::TooLarge);
        }
    }
    #[test]
    fn oversized_image_falls_through_and_reports_too_large_when_no_candidate_remains() {
        let image = png(200, 300);
        let huge = vec![0; IMAGE_LIMIT + 1];
        let opf = opf(
            "",
            &format!(
                r#"<item id="c" href="huge" media-type="image/png" properties="cover-image"/>{FIRST_MANIFEST}"#
            ),
            FIRST_SPINE,
        );
        let bytes = book(
            &opf,
            &[
                ("OPS/huge", &huge),
                ("OPS/p.xhtml", PAGE),
                ("OPS/first.png", &image),
            ],
        );
        assert_found(
            select(&bytes),
            CoverRule::FirstPage,
            "OPS/first.png",
            &image,
        );
        let mut bytes = book(&opf, &[("OPS/huge", &huge)]);
        forge_uncompressed_size(&mut bytes, "OPS/huge");
        assert_none(select(&bytes), CoverNoneReason::TooLarge);
    }
    #[test]
    fn entry_count_limit_is_enforced_before_member_reads() {
        assert_eq!(MAX_ENTRIES, 200_000);
        // Only three records exist: rejecting the much larger declared count
        // must happen before ZipArchive attempts to parse those records.
        let declared = MAX_ENTRIES as u64 + 1;
        let bytes = with_zip64_footer(duplicate_name_archive(3), declared, declared);
        assert_none(select(&bytes), CoverNoneReason::TooManyEntries);
    }

    // Duplicate central-directory records pointing to the same local member are
    // valid input for zip::ZipArchive, but its public len() counts the name once.
    fn duplicate_name_archive(count: u16) -> Vec<u8> {
        let bytes = archive(&[("META-INF/rights.xml", b"")], CompressionMethod::Stored);
        let eocd_offset = bytes.len() - 22;
        let directory_offset = u32::from_le_bytes(
            bytes[eocd_offset + 16..eocd_offset + 20]
                .try_into()
                .unwrap(),
        ) as usize;
        let directory = &bytes[directory_offset..eocd_offset];
        let mut output = bytes[..directory_offset].to_vec();
        for _ in 0..count {
            output.extend_from_slice(directory);
        }
        let mut eocd = bytes[eocd_offset..].to_vec();
        eocd[8..10].copy_from_slice(&count.to_le_bytes());
        eocd[10..12].copy_from_slice(&count.to_le_bytes());
        eocd[12..16].copy_from_slice(&(directory.len() as u32 * u32::from(count)).to_le_bytes());
        output.extend(eocd);
        output
    }

    fn with_zip64_footer(mut bytes: Vec<u8>, on_disk: u64, total: u64) -> Vec<u8> {
        let record_offset = bytes.len() - 22;
        let mut eocd = bytes.split_off(record_offset);
        let directory_size = u32::from_le_bytes(eocd[12..16].try_into().unwrap());
        let directory_offset = u32::from_le_bytes(eocd[16..20].try_into().unwrap());
        bytes.extend_from_slice(b"PK\x06\x06");
        bytes.extend_from_slice(&44u64.to_le_bytes());
        bytes.extend_from_slice(&45u16.to_le_bytes());
        bytes.extend_from_slice(&45u16.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&on_disk.to_le_bytes());
        bytes.extend_from_slice(&total.to_le_bytes());
        bytes.extend_from_slice(&u64::from(directory_size).to_le_bytes());
        bytes.extend_from_slice(&u64::from(directory_offset).to_le_bytes());
        bytes.extend_from_slice(b"PK\x06\x07");
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&(record_offset as u64).to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        eocd[8..12].fill(0xff);
        bytes.extend(eocd);
        bytes
    }

    #[test]
    fn duplicate_names_cannot_bypass_declared_entry_limit() {
        let bytes = duplicate_name_archive(3);
        assert_eq!(ZipArchive::new(Cursor::new(&bytes)).unwrap().len(), 1);
        assert_none(
            select_reader_with_entry_limit(Cursor::new(bytes), 2).unwrap(),
            CoverNoneReason::TooManyEntries,
        );
    }

    #[test]
    fn declared_entry_count_exactly_at_limit_is_accepted() {
        // Reaching the DRM check proves construction and selection passed the gate.
        assert_none(
            select_reader_with_entry_limit(Cursor::new(duplicate_name_archive(3)), 3).unwrap(),
            CoverNoneReason::Drm,
        );
    }

    #[test]
    fn declared_entry_limit_uses_larger_classic_disk_or_total_count() {
        for (on_disk, total) in [(4u16, 3u16), (3, 4)] {
            let mut bytes = duplicate_name_archive(3);
            let eocd = bytes.len() - 22;
            bytes[eocd + 8..eocd + 10].copy_from_slice(&on_disk.to_le_bytes());
            bytes[eocd + 10..eocd + 12].copy_from_slice(&total.to_le_bytes());
            assert_none(
                select_reader_with_entry_limit(Cursor::new(bytes), 3).unwrap(),
                CoverNoneReason::TooManyEntries,
            );
        }
    }

    #[test]
    fn zip64_declared_entry_limit_uses_larger_disk_or_total_count() {
        for (on_disk, total) in [(4, 3), (3, 4), (u64::MAX, u64::MAX)] {
            let bytes = with_zip64_footer(duplicate_name_archive(3), on_disk, total);
            assert_none(
                select_reader_with_entry_limit(Cursor::new(bytes), 3).unwrap(),
                CoverNoneReason::TooManyEntries,
            );
        }
    }

    #[test]
    fn zip64_declared_entry_count_exactly_at_limit_is_accepted() {
        let bytes = with_zip64_footer(duplicate_name_archive(3), 3, 3);
        assert_eq!(declared_entries(&mut Cursor::new(&bytes)), Some(3));
        assert_none(
            select_reader_with_entry_limit(Cursor::new(bytes), 3).unwrap(),
            CoverNoneReason::Drm,
        );
    }

    #[test]
    fn declared_entry_check_reads_maximum_comment_with_bounded_footer_io() {
        let mut bytes = duplicate_name_archive(3);
        let eocd = bytes.len() - 22;
        bytes[eocd + 20..eocd + 22].copy_from_slice(&u16::MAX.to_le_bytes());
        bytes.resize(bytes.len() + usize::from(u16::MAX), b'x');
        let count = Rc::new(Cell::new(0));
        let mut reader = CountingReader {
            inner: Cursor::new(bytes),
            count: count.clone(),
        };
        assert_eq!(declared_entries(&mut reader), Some(3));
        assert!(count.get() <= EOCD_SEARCH_LIMIT + 20 + 56);
    }

    #[test]
    fn malformed_footer_keeps_existing_zip_error_path() {
        let bytes = b"not a ZIP";
        assert_eq!(declared_entries(&mut Cursor::new(bytes)), None);
        assert_none(
            select_reader_with_entry_limit(Cursor::new(bytes), 2).unwrap(),
            CoverNoneReason::Invalid,
        );
        let mut bytes = duplicate_name_archive(3);
        let eocd = bytes.len() - 22;
        bytes[eocd + 20..eocd + 22].copy_from_slice(&u16::MAX.to_le_bytes());
        assert_eq!(declared_entries(&mut Cursor::new(&bytes)), None);
        assert_none(
            select_reader_with_entry_limit(Cursor::new(bytes), 2).unwrap(),
            CoverNoneReason::Invalid,
        );
    }
    struct CountingReader<R> {
        inner: R,
        count: Rc<Cell<usize>>,
    }
    impl<R: Read> Read for CountingReader<R> {
        fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
            let n = self.inner.read(bytes)?;
            self.count.set(self.count.get() + n);
            Ok(n)
        }
    }
    impl<R: Seek> Seek for CountingReader<R> {
        fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
            self.inner.seek(position)
        }
    }
    #[test]
    fn large_unrelated_member_is_never_read_and_second_spine_is_never_expanded() {
        let image = png(200, 300);
        let dummy = vec![0; 24 * 1024 * 1024];
        let opf = opf(
            "",
            &format!(
                r#"{FIRST_MANIFEST}<item id="second" href="dummy" media-type="application/xhtml+xml"/>"#
            ),
            &format!(r#"{FIRST_SPINE}<itemref idref="second"/>"#),
        );
        let bytes = archive(
            &[
                ("META-INF/container.xml", CONTAINER),
                ("OPS/content.opf", opf.as_bytes()),
                ("OPS/p.xhtml", PAGE),
                ("OPS/first.png", &image),
                ("OPS/dummy", &dummy),
            ],
            CompressionMethod::Stored,
        );
        let count = Rc::new(Cell::new(0));
        let result = select_reader(CountingReader {
            inner: Cursor::new(bytes),
            count: count.clone(),
        })
        .unwrap();
        assert_found(result, CoverRule::FirstPage, "OPS/first.png", &image);
        assert!(
            count.get() < image.len() + 100_000,
            "read {} bytes",
            count.get()
        );
    }
    #[test]
    fn file_open_errors_are_transient_instead_of_none() {
        let temp = tempfile::tempdir().unwrap();
        assert!(select_cover(&temp.path().join("missing.epub")).is_err());
    }
    #[test]
    fn inspect_report_is_unchanged_by_meta_cover_parsing() {
        let image = png(200, 300);
        let plain = opf("", FIRST_MANIFEST, FIRST_SPINE);
        let tagged = opf(
            r#"<meta name="cover" content="p.xhtml"/>"#,
            FIRST_MANIFEST,
            FIRST_SPINE,
        );
        let files = [("OPS/p.xhtml", PAGE), ("OPS/first.png", image.as_slice())];
        let before = serde_json::to_value(inspect_bytes(&book(&plain, &files)).unwrap()).unwrap();
        let after = serde_json::to_value(inspect_bytes(&book(&tagged, &files)).unwrap()).unwrap();
        assert_eq!(before, after);
    }
}
