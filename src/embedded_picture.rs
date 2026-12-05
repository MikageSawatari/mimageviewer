//! Bounded JPEG/PNG decoding shared by embedded audio art and EPUB covers.
use crate::audio_thumbnail::metadata;

pub(crate) fn decode_picture_checked(
    bytes: &[u8],
    target: u32,
    check: &mut impl FnMut() -> Result<(), crate::audio_album_art::Error>,
) -> Result<Option<(image::DynamicImage, (u32, u32))>, crate::audio_album_art::Error> {
    decode_picture_with_jpeg_decoder(
        bytes,
        target,
        check,
        crate::thumb_loader::decode_jpeg_turbo_scaled_from_bytes,
    )
}

pub(crate) fn decode_picture_with_jpeg_decoder(
    bytes: &[u8],
    target: u32,
    check: &mut impl FnMut() -> Result<(), crate::audio_album_art::Error>,
    native: impl FnOnce(
        &[u8],
        u32,
    ) -> Result<
        (image::DynamicImage, crate::thumb_loader::ScaleStats),
        crate::thumb_loader::DctDecodeError,
    >,
) -> Result<Option<(image::DynamicImage, (u32, u32))>, crate::audio_album_art::Error> {
    use crate::audio_album_art::Error;
    use image::ImageDecoder;
    check()?;
    let Some(format) = image::guess_format(bytes)
        .ok()
        .filter(|format| matches!(format, image::ImageFormat::Jpeg | image::ImageFormat::Png))
    else {
        return Ok(None);
    };
    let orientation = metadata::orientation(bytes, check)?;
    let sanitized;
    let input = if format == image::ImageFormat::Jpeg {
        let proof = metadata::jpeg_budget(bytes, metadata::DECODE_BUDGET, check)?;
        debug_assert!(proof.required <= metadata::DECODE_BUDGET);
        debug_assert!(proof.dims.0 > 0 && proof.dims.1 > 0);
        sanitized = metadata::jpeg_without_metadata(bytes, check)?;
        sanitized.as_slice()
    } else {
        bytes
    };
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(input), format);
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(metadata::DECODE_BUDGET);
    reader.limits(limits.clone());
    let Ok(mut decoder) = reader.into_decoder() else {
        return Ok(None);
    };
    let mut dims = decoder.dimensions();
    if dims.0 == 0
        || dims.1 == 0
        || u64::from(dims.0) * u64::from(dims.1) > 40_000_000
        || decoder.total_bytes() > metadata::DECODE_BUDGET
    {
        return Err(Error::Limit);
    }
    if limits.reserve(decoder.total_bytes()).is_err() || decoder.set_limits(limits).is_err() {
        return Err(Error::Limit);
    }
    check()?;
    let decoded = if format == image::ImageFormat::Jpeg {
        // Both decoders received the same complete-file preflight and stripped input.
        // A limit rejection never reaches the fallback, including TurboJPEG output guards.
        match native(input, target) {
            Ok((image, _)) => Ok(image),
            Err(crate::thumb_loader::DctDecodeError::TerminalRejection(_)) => {
                return Err(Error::Limit);
            }
            Err(_) => image::DynamicImage::from_decoder(decoder),
        }
    } else {
        image::DynamicImage::from_decoder(decoder)
    };
    check()?;
    let Ok(image) = decoded else {
        return Ok(None);
    };
    let image = crate::thumb_loader::apply_orientation(image, orientation);
    if [5, 6, 7, 8].contains(&orientation) {
        dims = (dims.1, dims.0);
    }
    check()?;
    Ok(Some((image, dims)))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn png_header(width: u32, height: u32, depth: u8) -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(1, 1)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        let mut bytes = bytes.into_inner();
        bytes[16..20].copy_from_slice(&width.to_be_bytes());
        bytes[20..24].copy_from_slice(&height.to_be_bytes());
        bytes[24] = depth;
        let mut crc = u32::MAX;
        for byte in &bytes[12..29] {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb88320u32.wrapping_mul(crc & 1));
            }
        }
        bytes[29..33].copy_from_slice(&(!crc).to_be_bytes());
        bytes
    }
    #[test]
    fn embedded_picture_rejects_over_forty_million_pixels_without_native_decode() {
        let result = decode_picture_with_jpeg_decoder(
            &png_header(40_000_001, 1, 8),
            64,
            &mut || Ok(()),
            |_, _| panic!("PNG must not call native decoder"),
        );
        assert!(matches!(
            result,
            Err(crate::audio_album_art::Error::Limit) | Ok(None)
        ));
    }
    #[test]
    fn embedded_picture_rejects_decode_budget_without_unbounded_fallback() {
        // 30 million RGBA16 pixels need 240 MB, beyond the 160 MiB budget.
        let result = decode_picture_with_jpeg_decoder(
            &png_header(6000, 5000, 16),
            64,
            &mut || Ok(()),
            |_, _| panic!("budget rejection must not decode"),
        );
        assert!(matches!(
            result,
            Err(crate::audio_album_art::Error::Limit) | Ok(None)
        ));
    }
    #[test]
    fn embedded_picture_rejects_unsupported_format_without_native_decode() {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(2, 3)
            .write_to(&mut bytes, image::ImageFormat::Bmp)
            .unwrap();
        assert!(
            decode_picture_with_jpeg_decoder(
                &bytes.into_inner(),
                64,
                &mut || Ok(()),
                |_, _| panic!("unsupported format must not decode")
            )
            .unwrap()
            .is_none()
        );
    }
}
