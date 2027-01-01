//! Display-only storage. DecodedImage and clipboard/copy pixels remain RGBA.
use super::{model::ImageMeta, store_worker::DecodedImage};
#[derive(Debug)]
pub(crate) struct DisplayPixels {
    pub meta: ImageMeta,
    pub width: u32,
    pub height: u32,
    pub bgra_premultiplied: Vec<u8>,
}
impl DisplayPixels {
    pub(super) fn from_decoded(image: DecodedImage) -> Self {
        let span = super::board_perf::Span::new(super::board_perf::Kind::DisplayPremultiply);
        let (width, height) = image.rgba.dimensions();
        let mut pixels = image.rgba.into_raw();
        premultiply_bgra(&mut pixels);
        span.finish(|| {
            vec![(
                "pixels",
                crate::perf_value!((u64::from(width) * u64::from(height))),
            )]
        });
        Self {
            meta: image.meta,
            width,
            height,
            bgra_premultiplied: pixels,
        }
    }
    pub(crate) fn validated_pitch(&self) -> Option<u32> {
        if self.width == 0 || self.height == 0 {
            return None;
        }
        let pitch = self.width.checked_mul(4)?;
        let length = usize::try_from(u64::from(pitch).checked_mul(u64::from(self.height))?).ok()?;
        (self.bgra_premultiplied.len() == length).then_some(pitch)
    }
}
fn premultiply_bgra(pixels: &mut [u8]) {
    for pixel in pixels.chunks_exact_mut(4) {
        let [r, g, b, a] = [pixel[0], pixel[1], pixel[2], pixel[3]];
        let premultiply = |c: u8| ((u16::from(c) * u16::from(a) + 127) / 255) as u8;
        pixel.copy_from_slice(&[premultiply(b), premultiply(g), premultiply(r), a]);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upload_conversion_premultiplies_alpha_and_swaps_only_color_axes() {
        let mut pixels = [255, 100, 40, 128, 9, 8, 7, 0, 3, 2, 1, 255];
        premultiply_bgra(&mut pixels);
        assert_eq!(pixels, [20, 50, 128, 128, 0, 0, 0, 0, 1, 2, 3, 255]);
    }
    #[test]
    fn native_upload_only_consumes_validated_display_bytes_without_converting_them() {
        let source = include_str!("item_render.rs");
        let upload = source
            .split("pub fn upload(")
            .nth(1)
            .unwrap()
            .split("pub fn release(")
            .next()
            .unwrap();
        assert!(upload.contains("DisplayPixels") && upload.contains("validated_pitch()"));
        assert!(!upload.contains("premultiply_bgra") && !upload.contains("into_raw"));
        assert!(upload.contains("image.bgra_premultiplied.as_ptr()"));
    }
}
