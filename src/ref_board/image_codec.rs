//! Pure worker-side coding helpers; hashes describe the saved, straight RGBA raster.
use image::{RgbaImage, codecs::webp::WebPEncoder};
use sha2::{Digest, Sha256};

use super::model::{ImageHash, ImageMeta, StoredImage};

pub(crate) const MAX_LONG_EDGE: u32 = 8192;

pub(crate) fn image_hash(width: u32, height: u32, rgba: &[u8]) -> ImageHash {
    let mut hash = Sha256::new();
    hash.update(width.to_le_bytes());
    hash.update(height.to_le_bytes());
    hash.update(rgba);
    ImageHash(hash.finalize().into())
}

/// Takes ownership so an already-small image is returned without a raster copy.
pub(crate) fn limit_long_edge(image: RgbaImage, max_edge: u32) -> RgbaImage {
    let (width, height) = image.dimensions();
    let (limited_width, limited_height) = limited_dimensions(width, height, max_edge);
    if (width, height) == (limited_width, limited_height) {
        return image;
    }
    crate::fast_resize::resize_rgba8_exact(
        &image,
        limited_width,
        limited_height,
        crate::fast_resize::Quality::Lanczos3,
    )
}

/// Geometry can use saved dimensions without doing a resize on the board thread.
pub(crate) fn limited_dimensions(width: u32, height: u32, max_edge: u32) -> (u32, u32) {
    assert!(max_edge > 0);
    let long = width.max(height);
    if long <= max_edge {
        return (width, height);
    }
    let scaled = |side: u32| {
        ((u64::from(side) * u64::from(max_edge) + u64::from(long) / 2) / u64::from(long)).max(1)
            as u32
    };
    (scaled(width), scaled(height))
}

pub(crate) fn encode_lossless_webp(image: &RgbaImage) -> image::ImageResult<Vec<u8>> {
    let mut webp = Vec::new();
    WebPEncoder::new_lossless(&mut webp).encode(
        image.as_raw(),
        image.width(),
        image.height(),
        image::ExtendedColorType::Rgba8,
    )?;
    Ok(webp)
}

pub(crate) fn decode_webp(webp: &[u8]) -> image::ImageResult<RgbaImage> {
    image::load_from_memory_with_format(webp, image::ImageFormat::WebP)
        .map(|image| image.into_rgba8())
}

pub(crate) fn prepare_image(
    image: RgbaImage,
    source_label: String,
) -> image::ImageResult<StoredImage> {
    let image = limit_long_edge(image, MAX_LONG_EDGE);
    let meta = ImageMeta {
        hash: image_hash(image.width(), image.height(), image.as_raw()),
        width: image.width(),
        height: image.height(),
        has_alpha: image.pixels().any(|p| p.0[3] != 255),
        source_label,
    };
    Ok(StoredImage {
        meta,
        webp: encode_lossless_webp(&image)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn hash_includes_dimensions_and_pixels() {
        let rgba = [12; 8];
        assert_ne!(image_hash(1, 2, &rgba), image_hash(2, 1, &rgba));
        let mut changed = rgba;
        changed[7] += 1;
        assert_ne!(image_hash(1, 2, &rgba), image_hash(1, 2, &changed));
        let mut expected = Sha256::new();
        expected.update([1, 0, 0, 0, 2, 0, 0, 0]);
        expected.update(rgba);
        assert_eq!(
            image_hash(1, 2, &rgba),
            ImageHash(expected.finalize().into())
        );
    }

    #[test]
    fn long_edge_limit_only_shrinks_above_8192_and_preserves_aspect() {
        for size in [(8, 4), (8192, 2), (2, 8192)] {
            let image = RgbaImage::from_pixel(size.0, size.1, Rgba([1, 2, 3, 128]));
            let ptr = image.as_raw().as_ptr();
            let limited = limit_long_edge(image, MAX_LONG_EDGE);
            assert_eq!(limited.dimensions(), size);
            assert_eq!(limited.as_raw().as_ptr(), ptr);
        }
        for (size, expected) in [((16384, 4), (8192, 2)), ((4, 16384), (2, 8192))] {
            assert_eq!(
                limit_long_edge(RgbaImage::new(size.0, size.1), MAX_LONG_EDGE).dimensions(),
                expected
            );
        }
    }

    #[test]
    fn lossless_webp_roundtrip_preserves_alpha() {
        let image = RgbaImage::from_raw(
            3,
            1,
            vec![20, 30, 40, 0, 100, 110, 120, 127, 210, 220, 230, 255],
        )
        .unwrap();
        let decoded = decode_webp(&encode_lossless_webp(&image).unwrap()).unwrap();
        assert_eq!(decoded, image);
        let prepared = prepare_image(image.clone(), "source".into()).unwrap();
        assert!(prepared.meta.has_alpha);
        assert_eq!(prepared.meta.hash, image_hash(3, 1, image.as_raw()));
    }
}
