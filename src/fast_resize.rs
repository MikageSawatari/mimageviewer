//! SIMD 高速リサイズ用ユーティリティ (`fast_image_resize` ラッパー)。
//!
//! 背景: `image::imageops::resize` はスカラー実装 (AVX2 / SSE4.1 なし) で、
//! 7K-9K クラスの画像だと Triangle/Lanczos3 どちらでも秒オーダーかかる。
//! `fast_image_resize` は同じ convolution 系フィルタを SIMD で実装していて、
//! 実測 5-10 倍速い。`clamp_dynamic_for_gpu` とサムネイル生成で使う。
//!
//! 対応ピクセル型は実プロジェクトで出てくる RGBA8 / RGB8 の 2 種類のみ。
//! その他のバリアント (Luma / 16bit / F32) が来たら RGBA8 に変換してから処理する。
//! `DynamicImage::to_rgba8` は常にコピーするので fallback 経路は遅いが、通常は
//! 画像デコーダが RGBA8 か RGB8 で返してくるのでここには入らない。

use fast_image_resize::{FilterType, ResizeAlg, ResizeOptions, Resizer};
use image::{DynamicImage, RgbImage, RgbaImage};

/// リサイズ品質。既存の Bilinear / Lanczos3 のフィルタは変えない。
///
/// - `Bilinear`: 2-tap 線形補間。GPU 上限クランプなど「縮小前提 & 速度優先」用。
///   image crate の `FilterType::Triangle` と同じフィルタ。
/// - `Lanczos3`: 6-tap sinc 系。サムネイル生成で使う「品質重視」用。
#[derive(Clone, Copy, Debug)]
pub enum Quality {
    Bilinear,
    Lanczos3,
    CatmullRom,
    Nearest,
}

impl From<Quality> for ResizeAlg {
    fn from(q: Quality) -> ResizeAlg {
        match q {
            Quality::Bilinear => ResizeAlg::Convolution(FilterType::Bilinear),
            Quality::Lanczos3 => ResizeAlg::Convolution(FilterType::Lanczos3),
            Quality::CatmullRom => ResizeAlg::Convolution(FilterType::CatmullRom),
            Quality::Nearest => ResizeAlg::Nearest,
        }
    }
}

/// RGBA8 画像を指定サイズに正確にリサイズする。
pub fn resize_rgba8_exact(src: &RgbaImage, new_w: u32, new_h: u32, quality: Quality) -> RgbaImage {
    let mut dst = RgbaImage::new(new_w.max(1), new_h.max(1));
    let mut resizer = Resizer::new();
    let opts = ResizeOptions::new()
        .resize_alg(quality.into())
        .use_alpha(true);
    // src/dst とも `image` feature 経由で `IntoImageView`/`IntoImageViewMut`。
    // Convolution の前に MulDiv で premultiply し、縮小後に unpremultiply する。
    // 透明画素の RGB が半透明の境界へ混ざらないよう、この設定を明示する。
    resizer
        .resize(src, &mut dst, &opts)
        .expect("fast_image_resize: rgba8 resize must succeed for matching pixel types");
    dst
}

/// RGB8 画像を指定サイズに正確にリサイズする。
pub fn resize_rgb8_exact(src: &RgbImage, new_w: u32, new_h: u32, quality: Quality) -> RgbImage {
    let mut dst = RgbImage::new(new_w.max(1), new_h.max(1));
    let mut resizer = Resizer::new();
    let opts = ResizeOptions::new().resize_alg(quality.into());
    resizer
        .resize(src, &mut dst, &opts)
        .expect("fast_image_resize: rgb8 resize must succeed for matching pixel types");
    dst
}

/// DynamicImage を指定サイズに正確にリサイズする。
/// Rgba8 / Rgb8 はそのままのピクセル型で処理。それ以外は Rgba8 に変換する。
pub fn resize_dynamic_exact(
    src: &DynamicImage,
    new_w: u32,
    new_h: u32,
    quality: Quality,
) -> DynamicImage {
    match src {
        DynamicImage::ImageRgba8(buf) => {
            DynamicImage::ImageRgba8(resize_rgba8_exact(buf, new_w, new_h, quality))
        }
        DynamicImage::ImageRgb8(buf) => {
            DynamicImage::ImageRgb8(resize_rgb8_exact(buf, new_w, new_h, quality))
        }
        _ => {
            // 16bit / F32 / Luma 系: Rgba8 に変換して処理する (rare path)。
            let rgba = src.to_rgba8();
            DynamicImage::ImageRgba8(resize_rgba8_exact(&rgba, new_w, new_h, quality))
        }
    }
}

/// DynamicImage を (max_w, max_h) の矩形にアスペクト比保持で収める。
/// `image::DynamicImage::resize(w, h, Filter)` と同じセマンティクスの置き換え。
/// 既に収まっていればクローンして返す (追加のリサイズ処理なし)。
pub fn resize_dynamic_fit(
    src: &DynamicImage,
    max_w: u32,
    max_h: u32,
    quality: Quality,
) -> DynamicImage {
    resize_dynamic_fit_with_source_aspect(src, max_w, max_h, (src.width(), src.height()), quality)
}

const THUMBNAIL_ASPECT_ERROR_TARGET: f64 = 0.0005;

/// Choose the largest near-cap integer raster whose aspect error is at most 0.05%.
///
/// Thumbnail dimensions are integers, so fixing the long edge and rounding the short
/// edge can leave a visible aspect error. Consider candidates derived from both axes;
/// among candidates meeting the error target, retain the largest long edge. If an
/// unusually small source cannot meet the target, use the globally closest candidate.
/// The returned dimensions never exceed either the source raster or the requested box.
pub(crate) fn aspect_accurate_fit_dimensions(
    raster_size: (u32, u32),
    max_size: (u32, u32),
    source_aspect_size: (u32, u32),
) -> (u32, u32) {
    let (raster_w, raster_h) = (raster_size.0.max(1), raster_size.1.max(1));
    let bound_w = raster_w.min(max_size.0.max(1));
    let bound_h = raster_h.min(max_size.1.max(1));
    let (aspect_w, aspect_h) = (
        source_aspect_size.0.max(1) as f64,
        source_aspect_size.1.max(1) as f64,
    );
    let source_ratio = aspect_w / aspect_h;

    #[derive(Clone, Copy)]
    struct Candidate {
        width: u32,
        height: u32,
        error: f64,
    }

    impl Candidate {
        fn long_edge(self) -> u32 {
            self.width.max(self.height)
        }

        fn area(self) -> u64 {
            self.width as u64 * self.height as u64
        }
    }

    fn better_acceptable(candidate: Candidate, current: Candidate) -> bool {
        candidate.long_edge() > current.long_edge()
            || (candidate.long_edge() == current.long_edge()
                && (candidate.error < current.error
                    || (candidate.error == current.error && candidate.area() > current.area())))
    }

    fn better_fallback(candidate: Candidate, current: Candidate) -> bool {
        candidate.error < current.error
            || (candidate.error == current.error
                && (candidate.long_edge() > current.long_edge()
                    || (candidate.long_edge() == current.long_edge()
                        && candidate.area() > current.area())))
    }

    let mut acceptable: Option<Candidate> = None;
    let mut fallback: Option<Candidate> = None;
    let mut consider = |width: u32, height: u32| {
        if width == 0 || height == 0 || width > bound_w || height > bound_h {
            return;
        }
        let ratio = width as f64 / height as f64;
        let candidate = Candidate {
            width,
            height,
            error: ((ratio / source_ratio) - 1.0).abs(),
        };
        if candidate.error <= THUMBNAIL_ASPECT_ERROR_TARGET
            && acceptable.is_none_or(|current| better_acceptable(candidate, current))
        {
            acceptable = Some(candidate);
        }
        if fallback.is_none_or(|current| better_fallback(candidate, current)) {
            fallback = Some(candidate);
        }
    };

    // Fix each possible height and test the two adjacent integer widths.
    for height in 1..=bound_h {
        let ideal_width = source_ratio * height as f64;
        consider(ideal_width.floor().max(1.0) as u32, height);
        consider(ideal_width.ceil().max(1.0) as u32, height);
    }
    // Do the symmetric search so a width-limited candidate is not lost.
    for width in 1..=bound_w {
        let ideal_height = width as f64 / source_ratio;
        consider(width, ideal_height.floor().max(1.0) as u32);
        consider(width, ideal_height.ceil().max(1.0) as u32);
    }

    let selected = acceptable.or(fallback).unwrap_or(Candidate {
        width: bound_w,
        height: bound_h,
        error: f64::INFINITY,
    });
    (selected.width, selected.height)
}

/// Fit a decoded raster using a separately supplied canonical source aspect.
///
/// PDF page boxes and DCT-scaled JPEG buffers can have a more accurate aspect than
/// the already rounded raster passed in here. No upscaling is performed.
pub fn resize_dynamic_fit_with_source_aspect(
    src: &DynamicImage,
    max_w: u32,
    max_h: u32,
    source_aspect_size: (u32, u32),
    quality: Quality,
) -> DynamicImage {
    let (w, h) = (src.width(), src.height());
    let (new_w, new_h) = aspect_accurate_fit_dimensions((w, h), (max_w, max_h), source_aspect_size);
    if w == new_w && h == new_h {
        return src.clone();
    }
    resize_dynamic_exact(src, new_w, new_h, quality)
}

/// 先行 dims 表示用の軽量なファイルヘッダ解析。
/// デコードはせず、PNG/JPEG/GIF/WebP/BMP のヘッダから幅×高さだけ取る。
/// 失敗したら None (呼び出し側はフルデコード完了まで dims を出さない)。
pub fn probe_dims(path: &std::path::Path) -> Option<[usize; 2]> {
    probe_dims_with_context(path, crate::avif_decoder::Workload::Background, None)
}
pub(crate) fn probe_dims_with_context(
    path: &std::path::Path,
    workload: crate::avif_decoder::Workload,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Option<[usize; 2]> {
    if crate::raw_format::is_raw_path(path) {
        let dims = crate::raw::raw_decoder::info(crate::raw::RawSource::Path(path))
            .ok()?
            .developed_dims;
        return Some([dims[0] as usize, dims[1] as usize]);
    }
    if let Some(result) = crate::image_decode::builtin_dimensions(
        crate::image_decode::Source::Path(path),
        workload,
        cancel,
    ) {
        return result.ok().map(|(w, h)| [w as usize, h as usize]);
    }
    let reader = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    let (w, h) = reader.into_dimensions().ok()?;
    Some([w as usize, h as usize])
}

/// path を再 open できない検証済み relative page / archive entry 用。
pub fn probe_dims_from_bytes(bytes: &[u8], extension: &str) -> Option<[usize; 2]> {
    probe_dims_from_bytes_with_context(
        bytes,
        extension,
        crate::avif_decoder::Workload::Background,
        None,
    )
}
pub(crate) fn probe_dims_from_bytes_with_context(
    bytes: &[u8],
    extension: &str,
    workload: crate::avif_decoder::Workload,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Option<[usize; 2]> {
    if crate::raw_format::is_raw_ext(extension) {
        let dims = crate::raw::raw_decoder::info(crate::raw::RawSource::Bytes(bytes))
            .ok()?
            .developed_dims;
        return Some([dims[0] as usize, dims[1] as usize]);
    }
    let hint = format!("page.{extension}");
    if let Some(result) = crate::image_decode::builtin_dimensions(
        crate::image_decode::Source::Bytes { bytes, hint: &hint },
        workload,
        cancel,
    ) {
        return result.ok().map(|(w, h)| [w as usize, h as usize]);
    }
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let (w, h) = reader.into_dimensions().ok()?;
    Some([w as usize, h as usize])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn raw_path_and_byte_probes_report_libraw_developed_dimensions() {
        for name in ["885.dng", "1018.cr2"] {
            let path = std::path::Path::new("vendor/raw-samples").join(name);
            assert!(path.is_file(), "Run .\\scripts\\setup-raw-samples.ps1");
            let bytes = std::fs::read(&path).unwrap();
            let expected = crate::raw::raw_decoder::info(crate::raw::RawSource::Bytes(&bytes))
                .unwrap()
                .developed_dims
                .map(|dim| dim as usize);
            let extension = path.extension().unwrap().to_str().unwrap();
            assert_eq!(probe_dims(&path), Some(expected));
            assert_eq!(probe_dims_from_bytes(&bytes, extension), Some(expected));
        }
    }

    #[test]
    fn bilinear_rgba8_exact_produces_correct_dims() {
        let src = RgbaImage::from_pixel(256, 128, image::Rgba([10, 20, 30, 255]));
        let out = resize_rgba8_exact(&src, 64, 32, Quality::Bilinear);
        assert_eq!(out.dimensions(), (64, 32));
        // 均一色入力は均一色出力になる (Bilinear / Lanczos3 とも)
        for p in out.pixels() {
            assert_eq!(p.0[0], 10);
            assert_eq!(p.0[3], 255);
        }
    }

    #[test]
    fn lanczos_rgb8_exact_produces_correct_dims() {
        let src = RgbImage::from_pixel(500, 300, image::Rgb([128, 64, 200]));
        let out = resize_rgb8_exact(&src, 100, 60, Quality::Lanczos3);
        assert_eq!(out.dimensions(), (100, 60));
    }

    #[test]
    fn catmull_rom_and_nearest_resize_both_pixel_types() {
        for quality in [Quality::CatmullRom, Quality::Nearest] {
            let rgba = RgbaImage::from_pixel(9, 5, image::Rgba([80, 60, 40, 255]));
            let rgb = RgbImage::from_pixel(9, 5, image::Rgb([80, 60, 40]));
            let rgba = resize_rgba8_exact(&rgba, 3, 2, quality);
            let rgb = resize_rgb8_exact(&rgb, 3, 2, quality);
            assert_eq!(rgba.dimensions(), (3, 2));
            assert_eq!(rgb.dimensions(), (3, 2));
            assert!(rgba.pixels().all(|p| p.0 == [80, 60, 40, 255]));
            assert!(rgb.pixels().all(|p| p.0 == [80, 60, 40]));
        }
    }

    #[test]
    fn nearest_keeps_source_colors_when_upscaling() {
        let rgba = RgbaImage::from_fn(2, 1, |x, _| {
            if x == 0 {
                image::Rgba([255, 0, 0, 255])
            } else {
                image::Rgba([0, 0, 255, 255])
            }
        });
        let output = resize_rgba8_exact(&rgba, 8, 4, Quality::Nearest);
        for (x, _, pixel) in output.enumerate_pixels() {
            assert_eq!(
                pixel.0,
                if x < 4 {
                    [255, 0, 0, 255]
                } else {
                    [0, 0, 255, 255]
                }
            );
        }
    }

    #[test]
    fn dynamic_fit_preserves_aspect() {
        let src = DynamicImage::ImageRgba8(RgbaImage::from_pixel(
            1000,
            500,
            image::Rgba([0, 0, 0, 255]),
        ));
        // 200×200 の box に収めると長辺 200、短辺 100 になる
        let out = resize_dynamic_fit(&src, 200, 200, Quality::Bilinear);
        assert_eq!((out.width(), out.height()), (200, 100));
    }

    #[test]
    fn dynamic_fit_noop_when_within_box() {
        let src =
            DynamicImage::ImageRgba8(RgbaImage::from_pixel(100, 100, image::Rgba([5, 5, 5, 255])));
        let out = resize_dynamic_fit(&src, 200, 200, Quality::Bilinear);
        assert_eq!((out.width(), out.height()), (100, 100));
    }

    #[test]
    fn thumbnail_dimensions_meet_aspect_target_without_exceeding_the_long_edge() {
        for (source_w, source_h) in [(1643, 2375), (1024, 1536), (896, 1120)] {
            let (width, height) = aspect_accurate_fit_dimensions(
                (source_w, source_h),
                (512, 512),
                (source_w, source_h),
            );
            let source_ratio = source_w as f64 / source_h as f64;
            let output_ratio = width as f64 / height as f64;
            let relative_error = ((output_ratio / source_ratio) - 1.0).abs();

            assert!(width <= 512 && height <= 512);
            assert!(
                width.max(height) >= 507,
                "the aspect improvement must retain at least 99% of the long edge"
            );
            assert!(
                relative_error <= THUMBNAIL_ASPECT_ERROR_TARGET,
                "{source_w}x{source_h} -> {width}x{height}: {relative_error:.6}"
            );
        }
    }

    #[test]
    fn thumbnail_dimensions_use_canonical_aspect_for_an_already_rounded_pdf_raster() {
        let (width, height) = aspect_accurate_fit_dimensions((327, 473), (512, 512), (1643, 2375));
        let source_ratio = 1643.0 / 2375.0;
        let output_ratio = width as f64 / height as f64;

        assert!(width <= 327 && height <= 473, "must not upscale");
        assert!(
            width.max(height) >= 468,
            "must retain at least 99% of the raster"
        );
        assert!(((output_ratio / source_ratio) - 1.0).abs() <= 0.0005);
    }

    #[test]
    fn dynamic_exact_huge_portrait() {
        // clamp_dynamic_for_gpu の典型入力: 7168×9216 → 6372×8192
        // テスト実行を軽くするため 7168→6372 の比率だけ小スケールで検証。
        let src = DynamicImage::ImageRgba8(RgbaImage::from_pixel(
            716,
            921,
            image::Rgba([200, 100, 50, 255]),
        ));
        let out = resize_dynamic_exact(&src, 637, 819, Quality::Bilinear);
        assert_eq!((out.width(), out.height()), (637, 819));
    }
}
