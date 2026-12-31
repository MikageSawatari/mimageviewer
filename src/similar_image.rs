//! 「別バージョンの発見」用の正準画像デコードと Proxy 生成。
//!
//! 通常ファイル、ZIP 内の encoded bytes、PDF/サムネイル経路で既に得た raster は
//! すべて [`proxy_from_source`] を通る。永続化や UI はここでは扱わない。

use std::path::Path;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use image::{DynamicImage, GenericImageView};

use crate::dupe::Proxy;
use crate::thumb_loader::{
    DctDecodeError, apply_exif_orientation_from_bytes, decode_jpeg_turbo_scaled_from_bytes,
};

/// §17.1 の 400 JPEG と synth 再計測で確定した DCT 縮小デコード目標。
pub const JPEG_DCT_TARGET_EDGE: u32 = 2048;
/// §3.2 / §17.1 の PDF self-check で確定した PDFium render の長辺。
pub const PDF_RENDER_LONG_EDGE: u32 = 1024;

#[derive(Clone, Copy)]
pub enum ProxySource<'a> {
    /// 通常ファイル。`verified_bytes` がある場合は再読込せず、その bytes を正とする。
    File {
        path: &'a Path,
        verified_bytes: Option<&'a [u8]>,
    },
    /// ZIP 等から既に取り出した encoded image。
    Encoded {
        filename_hint: &'a str,
        bytes: &'a [u8],
    },
    /// PDF render 又は正準条件でデコード済みの source raster。
    Raster {
        image: &'a DynamicImage,
        source_dims: (u32, u32),
        format: SimilarImageFormat,
    },
}

#[repr(i64)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SimilarImageFormat {
    Other = 0,
    Jpeg = 1,
    Png = 2,
    Gif = 3,
    WebP = 4,
    Bmp = 5,
    Tiff = 6,
    Pdf = 7,
    Raw = 8,
}

impl SimilarImageFormat {
    pub fn from_filename(name: &str) -> Self {
        let extension = Path::new(name)
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if crate::raw_format::is_raw_ext(&extension) {
            return Self::Raw;
        }
        match extension.as_str() {
            "jpg" | "jpeg" | "jpe" | "jfif" => Self::Jpeg,
            "png" => Self::Png,
            "gif" => Self::Gif,
            "webp" => Self::WebP,
            "bmp" | "dib" => Self::Bmp,
            "tif" | "tiff" => Self::Tiff,
            "pdf" => Self::Pdf,
            _ => Self::Other,
        }
    }

    pub const fn from_i64(value: i64) -> Self {
        match value {
            1 => Self::Jpeg,
            2 => Self::Png,
            3 => Self::Gif,
            4 => Self::WebP,
            5 => Self::Bmp,
            6 => Self::Tiff,
            7 => Self::Pdf,
            8 => Self::Raw,
            _ => Self::Other,
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Other => "その他",
            Self::Jpeg => "JPEG",
            Self::Png => "PNG",
            Self::Gif => "GIF",
            Self::WebP => "WebP",
            Self::Bmp => "BMP",
            Self::Tiff => "TIFF",
            Self::Pdf => "PDF",
            Self::Raw => "RAW",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeMethod {
    TurboJpegDct,
    Image,
    Wic,
    Libavif,
    Susie,
    Raster,
    RawPreview,
    RawHalf,
}

impl DecodeMethod {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TurboJpegDct => "turbojpeg_dct",
            Self::Image => "image_full",
            Self::Wic => "wic_full",
            Self::Libavif => "libavif_full",
            Self::Susie => "susie_full",
            Self::Raster => "raster",
            Self::RawPreview => "libraw_preview",
            Self::RawHalf => "libraw_half",
        }
    }
}

pub struct CanonicalProxy {
    pub proxy: Proxy,
    pub source_dims: (u32, u32),
    pub decoded_dims: (u32, u32),
    pub format: SimilarImageFormat,
    pub method: DecodeMethod,
    pub scale_num: u32,
    pub scale_den: u32,
    pub note: Option<String>,
    pub decode_ms: f64,
    pub proxy_ms: f64,
}

#[derive(Debug)]
pub enum ProxyError {
    Io(std::io::Error),
    Decode(String),
    Cancelled,
    Raw(crate::raw::RawError),
    RawExecutorUnavailable,
}

impl std::fmt::Display for ProxyError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "source read failed: {error}"),
            Self::Decode(error) => write!(formatter, "image decode failed: {error}"),
            Self::Cancelled => write!(formatter, "image decode cancelled"),
            Self::Raw(error) => write!(formatter, "RAW decode failed: {error}"),
            Self::RawExecutorUnavailable => write!(formatter, "RAW executor unavailable"),
        }
    }
}

impl std::error::Error for ProxyError {}

/// ファイル又はその等価な source buffer から `Proxy` を作る唯一の製品経路。
pub fn proxy_from_source(
    source: ProxySource<'_>,
    cancel: Option<&Arc<AtomicBool>>,
) -> Result<CanonicalProxy, ProxyError> {
    proxy_from_source_with_raw(source, cancel, None)
}

pub fn proxy_from_source_with_raw(
    source: ProxySource<'_>,
    cancel: Option<&Arc<AtomicBool>>,
    raw_executor: Option<&Arc<crate::raw::RawDevelopExecutor>>,
) -> Result<CanonicalProxy, ProxyError> {
    let started = std::time::Instant::now();
    if is_cancelled(cancel) {
        return Err(ProxyError::Cancelled);
    }

    let mut result = match source {
        ProxySource::Raster {
            image,
            source_dims,
            format,
        } => Ok(finish(
            image,
            source_dims,
            format,
            DecodeMethod::Raster,
            1,
            1,
            None,
        )),
        ProxySource::File {
            path,
            verified_bytes,
        } if verified_bytes.is_none() && crate::editor_format::is_editor_path(path) => {
            let source = crate::image_decode::Source::Path(path);
            let decoded = crate::image_decode::decode(
                source,
                crate::avif_decoder::Workload::Background,
                false,
                cancel,
            )
            .map_err(|e| {
                if is_cancelled(cancel) {
                    ProxyError::Cancelled
                } else {
                    ProxyError::Decode(e.to_string())
                }
            })?;
            let method = match decoded.decoder {
                crate::stats::DecodeSource::Wic => DecodeMethod::Wic,
                crate::stats::DecodeSource::Susie => DecodeMethod::Susie,
                _ => DecodeMethod::Image,
            };
            let image = decoded.oriented(source);
            Ok(finish(
                &image,
                image.dimensions(),
                SimilarImageFormat::from_filename(path.to_string_lossy().as_ref()),
                method,
                1,
                1,
                None,
            ))
        }
        ProxySource::File {
            path,
            verified_bytes,
        } => {
            let owned;
            let bytes = match verified_bytes {
                Some(bytes) => bytes,
                None => {
                    owned = std::fs::read(path).map_err(ProxyError::Io)?;
                    &owned
                }
            };
            decode_encoded(
                path.to_string_lossy().as_ref(),
                Some(path),
                bytes,
                cancel,
                raw_executor,
            )
        }
        ProxySource::Encoded {
            filename_hint,
            bytes,
        } => decode_encoded(filename_hint, None, bytes, cancel, raw_executor),
    }?;
    result.decode_ms = started.elapsed().as_secs_f64() * 1000.0 - result.proxy_ms;
    Ok(result)
}

fn decode_encoded(
    filename_hint: &str,
    file_path: Option<&Path>,
    bytes: &[u8],
    cancel: Option<&Arc<AtomicBool>>,
    raw_executor: Option<&Arc<crate::raw::RawDevelopExecutor>>,
) -> Result<CanonicalProxy, ProxyError> {
    if is_cancelled(cancel) {
        return Err(ProxyError::Cancelled);
    }
    let format = SimilarImageFormat::from_filename(filename_hint);
    if format == SimilarImageFormat::Raw {
        let info = crate::raw::raw_decoder::info(crate::raw::RawSource::Bytes(bytes))
            .map_err(ProxyError::Raw)?;
        let required = JPEG_DCT_TARGET_EDGE.min(info.developed_dims[0].max(info.developed_dims[1]));
        match crate::raw::raw_decoder::preview(crate::raw::RawSource::Bytes(bytes)) {
            Ok(preview) if preview.image.width().max(preview.image.height()) >= required => {
                return Ok(finish(
                    &preview.image,
                    (info.developed_dims[0], info.developed_dims[1]),
                    format,
                    DecodeMethod::RawPreview,
                    1,
                    1,
                    None,
                ));
            }
            Err(crate::raw::RawError::NoUsablePreview(_)) => {}
            Err(error) => return Err(ProxyError::Raw(error)),
            Ok(_) => {}
        }
        let executor = raw_executor.ok_or(ProxyError::RawExecutorUnavailable)?;
        let (send, receive) = std::sync::mpsc::channel();
        let ticket = executor.submit_thumbnail_half_with_cancel_flag(
            crate::raw::RawOwnedSource::Bytes(bytes.to_vec().into()),
            crate::raw::RawPriority::Background,
            send,
            cancel.cloned(),
        );
        let output = receive
            .recv()
            .map_err(|_| ProxyError::Raw(crate::raw::RawError::Cancelled))?
            .map_err(ProxyError::Raw)?;
        if is_cancelled(cancel) {
            ticket.cancel();
            return Err(ProxyError::Cancelled);
        }
        return Ok(finish(
            &output.image,
            (info.developed_dims[0], info.developed_dims[1]),
            format,
            DecodeMethod::RawHalf,
            1,
            1,
            None,
        ));
    }
    if format == SimilarImageFormat::Jpeg {
        match decode_jpeg_turbo_scaled_from_bytes(bytes, JPEG_DCT_TARGET_EDGE) {
            Ok((image, stats)) => {
                let orientation = crate::thumb_loader::read_exif_orientation_from_bytes(bytes);
                let image = apply_exif_orientation_from_bytes(image, bytes);
                let source_dims = stats.source_dims_after_exif(orientation);
                return Ok(finish(
                    &image,
                    source_dims,
                    format,
                    DecodeMethod::TurboJpegDct,
                    stats.scale_num,
                    8,
                    None,
                ));
            }
            Err(DctDecodeError::TerminalRejection(error)) => {
                return Err(ProxyError::Decode(format!(
                    "terminal JPEG rejection for {filename_hint}: {error}"
                )));
            }
            Err(DctDecodeError::Fallback(error)) => {
                return decode_full(
                    filename_hint,
                    file_path,
                    bytes,
                    format,
                    Some(format!("TurboJPEG fallback: {error}")),
                    cancel,
                );
            }
        }
    }
    decode_full(filename_hint, file_path, bytes, format, None, cancel)
}

fn decode_full(
    filename_hint: &str,
    file_path: Option<&Path>,
    bytes: &[u8],
    format: SimilarImageFormat,
    prefix_note: Option<String>,
    cancel: Option<&Arc<AtomicBool>>,
) -> Result<CanonicalProxy, ProxyError> {
    let source = crate::image_decode::Source::Bytes {
        bytes,
        hint: filename_hint,
    };
    let file_path =
        file_path.filter(|_| !crate::editor_format::is_editor_path(Path::new(filename_hint)));
    struct VerifiedFileBackend<'a>(Option<&'a Path>);
    impl crate::image_decode::Backend for VerifiedFileBackend<'_> {
        fn editor(
            &self,
            source: crate::image_decode::Source<'_>,
            budget: Option<u64>,
            ticket: &mut crate::editor_file::Ticket<'_>,
        ) -> Result<crate::editor_file::Raster, crate::editor_file::Error> {
            crate::image_decode::Backend::editor(
                &crate::image_decode::System,
                source,
                budget,
                ticket,
            )
        }

        fn avif(
            &self,
            source: crate::image_decode::Source<'_>,
            workload: crate::avif_decoder::Workload,
            budget: Option<u64>,
        ) -> Result<DynamicImage, crate::avif_decoder::Error> {
            crate::image_decode::Backend::avif(
                &crate::image_decode::System,
                source,
                workload,
                budget,
            )
        }
        fn wic(
            &self,
            source: crate::image_decode::Source<'_>,
            budget: Option<u64>,
            cancel: Option<&AtomicBool>,
        ) -> std::io::Result<Option<DynamicImage>> {
            if let Some(path) = self.0 {
                if let Some(image) = crate::image_decode::Backend::wic(
                    &crate::image_decode::System,
                    crate::image_decode::Source::Path(path),
                    budget,
                    cancel,
                )? {
                    return Ok(Some(image));
                }
            }
            crate::image_decode::Backend::wic(&crate::image_decode::System, source, budget, cancel)
        }
        fn susie(
            &self,
            source: crate::image_decode::Source<'_>,
            step: &crate::image_decode::SusieStep,
        ) -> std::io::Result<DynamicImage> {
            crate::image_decode::Backend::susie(
                &crate::image_decode::System,
                self.0.map_or(source, crate::image_decode::Source::Path),
                step,
            )
        }
    }
    let outcome = crate::image_decode::chain(
        source,
        crate::avif_decoder::Workload::Background,
        None,
        cancel.map(Arc::as_ref),
        Some(crate::image_decode::SusieStep {
            priority: false,
            cancel: cancel.cloned(),
        }),
        || image::load_from_memory(bytes),
        &VerifiedFileBackend(file_path),
    )
    .map_err(|error| similar_chain_error(filename_hint, error))?;
    let fallback_note = outcome
        .primary_failure
        .map(|primary| format!("image crate failed: {primary}; WIC failed"));
    let decoded = outcome.decoded;
    let method = match decoded.decoder {
        crate::stats::DecodeSource::Libavif => DecodeMethod::Libavif,
        crate::stats::DecodeSource::Wic => DecodeMethod::Wic,
        crate::stats::DecodeSource::Susie => DecodeMethod::Susie,
        _ => DecodeMethod::Image,
    };
    let image = decoded.oriented(source);
    let source_dims = image.dimensions();
    let note = match (prefix_note, fallback_note) {
        (Some(prefix), Some(fallback)) => Some(format!("{prefix}; {fallback}")),
        (Some(prefix), None) => Some(prefix),
        (None, fallback) => fallback,
    };
    Ok(finish(&image, source_dims, format, method, 1, 1, note))
}

fn similar_chain_error(filename_hint: &str, error: crate::image_decode::ChainError) -> ProxyError {
    match error {
        crate::image_decode::ChainError::Cancelled => ProxyError::Cancelled,
        crate::image_decode::ChainError::Failed {
            primary,
            susie: Some(susie),
        } => ProxyError::Decode(format!(
            "{filename_hint}: image crate failed ({primary}); WIC failed; Susie failed ({susie})"
        )),
        crate::image_decode::ChainError::Failed {
            primary,
            susie: None,
        } => ProxyError::Decode(format!(
            "{filename_hint}: image crate failed ({primary}); WIC failed"
        )),
    }
}
fn finish(
    image: &DynamicImage,
    source_dims: (u32, u32),
    format: SimilarImageFormat,
    method: DecodeMethod,
    scale_num: u32,
    scale_den: u32,
    note: Option<String>,
) -> CanonicalProxy {
    let rgba = image.to_rgba8();
    let decoded_dims = rgba.dimensions();
    let proxy_started = std::time::Instant::now();
    let mut proxy = crate::dupe::proxy::build(rgba.as_raw(), rgba.width(), rgba.height());
    proxy.src_width = source_dims.0;
    proxy.src_height = source_dims.1;
    CanonicalProxy {
        proxy,
        source_dims,
        decoded_dims,
        format,
        method,
        scale_num,
        scale_den,
        note,
        decode_ms: 0.0,
        proxy_ms: proxy_started.elapsed().as_secs_f64() * 1000.0,
    }
}

fn is_cancelled(cancel: Option<&Arc<AtomicBool>>) -> bool {
    cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, RgbaImage};
    use std::io::Cursor;

    #[cfg(windows)]
    #[test]
    fn raw_dng_preview_and_cr2_half_proxies_use_libraw() {
        let executor = Arc::new(crate::raw::RawDevelopExecutor::new(1).unwrap());
        for (file, expected_method) in [
            ("885.dng", DecodeMethod::RawPreview),
            ("1018.cr2", DecodeMethod::RawHalf),
        ] {
            let path = Path::new("vendor/raw-samples").join(file);
            assert!(path.is_file(), "Run .\\scripts\\setup-raw-samples.ps1");
            let info = crate::raw::raw_decoder::info(crate::raw::RawSource::Path(&path)).unwrap();
            let proxy = proxy_from_source_with_raw(
                ProxySource::File {
                    path: &path,
                    verified_bytes: None,
                },
                None,
                Some(&executor),
            )
            .unwrap();
            assert_eq!(proxy.format, SimilarImageFormat::Raw);
            assert_eq!(proxy.method, expected_method);
            assert_eq!(
                proxy.source_dims,
                (info.developed_dims[0], info.developed_dims[1])
            );
        }
    }

    #[test]
    fn normal_zip_and_pdf_sources_share_the_proxy_builder() {
        let raster = RgbaImage::from_fn(96, 80, |x, y| {
            image::Rgba([(x * 3) as u8, (y * 5) as u8, (x ^ y) as u8, 255])
        });
        let dynamic = DynamicImage::ImageRgba8(raster);
        let mut bytes = Cursor::new(Vec::new());
        dynamic.write_to(&mut bytes, ImageFormat::Png).unwrap();
        let bytes = bytes.into_inner();

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("page.png");
        std::fs::write(&path, &bytes).unwrap();
        let normal = proxy_from_source(
            ProxySource::File {
                path: &path,
                verified_bytes: None,
            },
            None,
        )
        .unwrap();

        let encoded = proxy_from_source(
            ProxySource::Encoded {
                filename_hint: "page.png",
                bytes: &bytes,
            },
            None,
        )
        .unwrap();
        let rendered = proxy_from_source(
            ProxySource::Raster {
                image: &dynamic,
                source_dims: dynamic.dimensions(),
                format: SimilarImageFormat::Pdf,
            },
            None,
        )
        .unwrap();

        assert_eq!(normal.proxy, encoded.proxy);
        assert_eq!(normal.proxy, rendered.proxy);
    }
}

#[test]
fn editor_similar_chain_cancel_mapping() {
    let cancel = Arc::new(AtomicBool::new(true));
    assert!(matches!(
        decode_full(
            "page.psd",
            None,
            b"invalid",
            SimilarImageFormat::Other,
            None,
            Some(&cancel)
        ),
        Err(ProxyError::Cancelled)
    ));
    assert!(matches!(
        similar_chain_error("page.psd", crate::image_decode::ChainError::Cancelled),
        ProxyError::Cancelled
    ));
}
