//! Fullscreen と派生処理で共有する canonical 静止画 decoder。
//!
//! 通常ファイル / 検証済み bytes / archive entry を本体 fullscreen と同じ順序で
//! デコードし、EXIF orientation 適用済み・GPU clamp 前の native image を返す。
//! panorama は同じ native image から high-res と 8K base を tee する必要があるため、
//! clamp は [`CanonicalStaticImage::into_gpu_raster`] で明示的に後段適用する。

use std::borrow::Cow;
use std::io::{Cursor, Read};
use std::path::Path;
use std::sync::mpsc;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use crate::page_dims::{CanonicalPageDimensions, DisplayOriginalDimensions};

use crate::raw::{
    RawBrightness, RawDevelopExecutor, RawDevelopScale, RawDevelopSupport, RawError,
    RawOwnedSource, RawPreview, RawPreviewUnavailableReason, RawPriority, RawSource, raw_decoder,
};

use crate::fs_animation::{
    AnimationDecodeResult, AnimationDecodeStats, AnimationFrameTarget, AnimationStreamCallbacks,
    decode_apng_frames_cancellable_to, decode_apng_frames_from_bytes_cancellable_to,
    decode_gif_frames_cancellable_to, decode_gif_frames_from_bytes_cancellable_to,
    decode_webp_frames_cancellable_to, decode_webp_frames_from_bytes_cancellable_to,
};
#[cfg(test)]
use crate::fs_animation::{
    decode_apng_frames, decode_apng_frames_from_bytes, decode_gif_frames,
    decode_gif_frames_from_bytes, decode_webp_frames, decode_webp_frames_from_bytes,
};

pub const CANONICAL_RASTER_MAX_LONG_EDGE: u32 = 8192;

pub enum CanonicalImageSource<'a> {
    VerifiedEditor {
        path: &'a Path,
        file: &'a crate::image_decode::OpenedFile,
    },
    File {
        path: &'a Path,
        verified_bytes: Option<&'a [u8]>,
    },
    ArchiveEntry {
        archive_path: &'a Path,
        entry_name: &'a str,
    },
}

#[derive(Clone, Copy)]
pub struct CanonicalDecodeOptions<'a> {
    pub susie_priority: bool,
    pub avif_workload: crate::avif_decoder::Workload,
    pub susie_cancel: Option<&'a Arc<AtomicBool>>,
    pub cancel: Option<&'a Arc<AtomicBool>>,
    pub animation_policy: AnimationPolicy,
    /// 複数フレーム形式だと decoder が確認した直後に高々 1 回呼ぶ。
    pub on_animation_confirmed: Option<&'a dyn Fn()>,
    /// Required at every call site so RAW cannot silently take a non-RAW decoder.
    pub raw_stage: RawStage,
    pub raw_runtime: Option<RawDecodeRuntime<'a>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RawStage {
    Preview,
    Full,
}

#[derive(Clone, Copy)]
pub struct RawDecodeRuntime<'a> {
    pub executor: &'a RawDevelopExecutor,
    pub brightness: RawBrightness,
    pub priority: RawPriority,
    /// Fullscreen keeps this ticket with its context-owned fs request for promotion.
    pub on_submitted: Option<&'a dyn Fn(Arc<crate::raw::RawTicket>)>,
}

impl<'a> CanonicalDecodeOptions<'a> {
    pub const fn fullscreen(animation_policy: AnimationPolicy, raw_stage: RawStage) -> Self {
        Self {
            susie_priority: true,
            avif_workload: crate::avif_decoder::Workload::Display,
            susie_cancel: None,
            cancel: None,
            animation_policy,
            on_animation_confirmed: None,
            raw_stage,
            raw_runtime: None,
        }
    }

    pub fn fullscreen_cancellable(
        animation_policy: AnimationPolicy,
        cancel: &'a Arc<AtomicBool>,
        raw_stage: RawStage,
    ) -> CanonicalDecodeOptions<'a> {
        CanonicalDecodeOptions {
            susie_priority: true,
            avif_workload: crate::avif_decoder::Workload::Display,
            // Susie IPC cannot be interrupted safely. Once entered, it must keep
            // the scheduler permit until the reply arrives.
            susie_cancel: None,
            cancel: Some(cancel),
            animation_policy,
            on_animation_confirmed: None,
            raw_stage,
            raw_runtime: None,
        }
    }

    pub fn with_avif_workload(mut self, workload: crate::avif_decoder::Workload) -> Self {
        self.avif_workload = workload;
        self
    }

    pub fn with_raw_runtime(mut self, runtime: RawDecodeRuntime<'a>) -> Self {
        self.raw_runtime = Some(runtime);
        self
    }

    pub fn with_animation_confirmation(mut self, callback: &'a dyn Fn()) -> Self {
        self.on_animation_confirmed = Some(callback);
        self
    }
}

/// canonical decoder がアニメーション対応形式をどう扱うか。
///
/// prefetch は [`FirstFrameOnly`](Self::FirstFrameOnly) で静止画 fallback だけを通し、
/// 現在ページと remote AI の適用可否判定は [`FullFrames`](Self::FullFrames) を使う。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimationPolicy {
    FullFrames,
    FirstFrameOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanonicalAnimatedFormat {
    Gif,
    Apng,
    WebP,
}

/// static decode が返した画素と、後段のアニメーション昇格との関係。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanonicalStaticAnimation {
    Still,
    /// コンテナヘッダで複数フレームを確認したうえで、policy により第1フレームだけを返した。
    FirstFrameOnly(CanonicalAnimatedFormat),
}

impl CanonicalAnimatedFormat {
    pub const fn perf_name(self) -> &'static str {
        match self {
            Self::Gif => "gif_anim",
            Self::Apng => "png_anim",
            Self::WebP => "webp_anim",
        }
    }

    pub const fn exit_reason(self) -> &'static str {
        self.perf_name()
    }

    pub const fn log_label(self) -> &'static str {
        match self {
            Self::Gif => "anim-gif",
            Self::Apng => "anim-png",
            Self::WebP => "anim-webp",
        }
    }
}

pub struct CanonicalStaticImage {
    pub preview: Option<crate::image_decode::EmbeddedPreview>,
    /// EXIF orientation 適用済み、GPU clamp 前の native image。
    pub image: image::DynamicImage,
    /// EXIF orientation 適用後、GPU clamp 前の寸法。
    pub source_dims: [usize; 2],
    pub animation: CanonicalStaticAnimation,
}

pub struct CanonicalRaster {
    pub preview: Option<crate::image_decode::EmbeddedPreview>,
    pub pixels: egui::ColorImage,
    pub source_dims: [usize; 2],
    pub animation: CanonicalStaticAnimation,
}

impl CanonicalStaticImage {
    /// 本体の通常 fullscreen static と同じ 8192 Bilinear clamp と RGBA 変換を行う。
    /// panorama はこの method を呼ぶ前の native image から tee する。
    pub fn into_gpu_raster(self) -> CanonicalRaster {
        let image = clamp_dynamic_for_gpu(self.image);
        CanonicalRaster {
            preview: self.preview,
            pixels: dynamic_image_to_color_image(&image),
            source_dims: self.source_dims,
            animation: self.animation,
        }
    }
}

pub enum CanonicalImageDecode {
    Static(CanonicalStaticImage),
    RawPreview {
        preview: Option<RawPreview>,
        unavailable: Option<RawPreviewUnavailableReason>,
        developed_dims: [usize; 2],
        develop_support: RawDevelopSupport,
    },
    Animated {
        format: CanonicalAnimatedFormat,
        frames: Vec<(egui::ColorImage, f64)>,
        stats: AnimationDecodeStats,
    },
}

/// Fullscreen may have already delivered the animation head while this synchronous
/// decode call continues to own the worker's permit. Other canonical readers collect.
pub(crate) enum CanonicalDecodeCompletion {
    Image(CanonicalImageDecode),
    AnimationStreamed {
        format: CanonicalAnimatedFormat,
        stats: AnimationDecodeStats,
    },
}

#[derive(Debug)]
pub enum CanonicalDecodeError {
    SourceRead(std::io::Error),
    Decode(DecodeChainFailure),
    Cancelled(CanonicalCancelStage),
    Raw(RawError),
    RawRuntimeUnavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanonicalCancelStage {
    SourceRead,
    SourceReadComplete,
    AnimationFrameBoundary,
}

/// 画像 → WIC → Susie の連鎖が全部失敗したときの内訳。
///
/// 以前は image クレートのエラーだけを返していた。その文面は未対応拡張子に対して
/// `The file extension `."xxx"` was not recognized as an image format` になるため、
/// **WIC も Susie も試したうえで失敗したのに「Susie に到達していない」と読めてしまう**。
/// 実際にバックログ 2.21 はその誤読から立てられた。連鎖の各段が何をしたかを持たせる。
/// この型は連鎖が失敗した場合に作られる。確認済みハンドルの入力上限等で Susie を試せない場合もある。
/// Susie の失敗理由がある場合はその値を保持する。
#[derive(Debug)]
pub struct DecodeChainFailure {
    /// Primary decoder error: image crate, or a typed libavif error wrapped in IoError.
    pub primary: image::ImageError,
    /// Susie が返した失敗理由。プラグイン無効・未対応・ワーカー喪失を区別できる。
    pub susie_error: Option<std::io::Error>,
}

impl std::fmt::Display for DecodeChainFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.susie_error {
            Some(error) => write!(
                formatter,
                "{} (WIC could not read it either; Susie failed: {})",
                self.primary, error
            ),
            None => write!(formatter, "{}", self.primary),
        }
    }
}

fn canonical_chain_error(error: crate::image_decode::ChainError) -> CanonicalDecodeError {
    match error {
        crate::image_decode::ChainError::Cancelled => {
            CanonicalDecodeError::Cancelled(CanonicalCancelStage::SourceReadComplete)
        }
        crate::image_decode::ChainError::Failed { primary, susie } => {
            CanonicalDecodeError::Decode(DecodeChainFailure {
                primary,
                susie_error: susie,
            })
        }
    }
}
impl std::fmt::Display for CanonicalDecodeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SourceRead(error) => write!(formatter, "source read failed: {error}"),
            Self::Decode(error) => write!(formatter, "image decode failed: {error}"),
            Self::Cancelled(stage) => write!(formatter, "image decode cancelled at {stage:?}"),
            Self::Raw(error) => write!(formatter, "RAW decode failed: {error}"),
            Self::RawRuntimeUnavailable => {
                write!(formatter, "RAW development executor unavailable")
            }
        }
    }
}

impl std::error::Error for CanonicalDecodeError {}

/// WIC / Susie の実装を production から分離し、fallback 順と条件を test で固定する seam。
trait FallbackDecoder {
    fn avif_path(
        &self,
        path: &Path,
        workload: crate::avif_decoder::Workload,
    ) -> Result<image::DynamicImage, crate::avif_decoder::Error> {
        crate::avif_decoder::decode_path(path, workload)
    }
    fn avif_bytes(
        &self,
        bytes: &[u8],
        workload: crate::avif_decoder::Workload,
    ) -> Result<image::DynamicImage, crate::avif_decoder::Error> {
        crate::avif_decoder::decode_bytes(bytes, workload)
    }
    fn wic_path(&self, path: &Path) -> Option<image::DynamicImage>;
    fn wic_bytes(&self, bytes: &[u8], extension: &str) -> Option<image::DynamicImage>;
    fn susie_path(
        &self,
        path: &Path,
        step: &crate::image_decode::SusieStep,
    ) -> std::io::Result<image::DynamicImage>;
    fn susie_bytes(
        &self,
        filename_hint: &str,
        bytes: &[u8],
        step: &crate::image_decode::SusieStep,
    ) -> std::io::Result<image::DynamicImage>;
}

impl<T: FallbackDecoder> crate::image_decode::Backend for T {
    fn editor(
        &self,
        source: crate::image_decode::Source<'_>,
        budget: Option<u64>,
        ticket: &mut crate::editor_file::Ticket<'_>,
    ) -> Result<crate::editor_file::Raster, crate::editor_file::Error> {
        crate::image_decode::Backend::editor(&crate::image_decode::System, source, budget, ticket)
    }

    fn avif(
        &self,
        source: crate::image_decode::Source<'_>,
        workload: crate::avif_decoder::Workload,
        _budget: Option<u64>,
    ) -> Result<image::DynamicImage, crate::avif_decoder::Error> {
        match source {
            crate::image_decode::Source::Path(path) => self.avif_path(path, workload),
            crate::image_decode::Source::Bytes { bytes, .. } => self.avif_bytes(bytes, workload),
            crate::image_decode::Source::Handle { file, .. } => self.avif_bytes(
                &file.bytes(None).map_err(|e| {
                    crate::avif_decoder::Error::local(
                        crate::avif_decoder::Stage::Read,
                        e.to_string(),
                    )
                })?,
                workload,
            ),
        }
    }
    fn wic(
        &self,
        source: crate::image_decode::Source<'_>,
        _budget: Option<u64>,
        _cancel: Option<&AtomicBool>,
    ) -> std::io::Result<Option<image::DynamicImage>> {
        Ok(match source {
            crate::image_decode::Source::Path(path) => self.wic_path(path),
            crate::image_decode::Source::Bytes { bytes, .. } => {
                self.wic_bytes(bytes, source.extension())
            }
            crate::image_decode::Source::Handle { .. } => unreachable!("chain snapshot"),
        })
    }
    fn susie(
        &self,
        source: crate::image_decode::Source<'_>,
        step: &crate::image_decode::SusieStep,
    ) -> std::io::Result<image::DynamicImage> {
        match source {
            crate::image_decode::Source::Path(path) => self.susie_path(path, step),
            crate::image_decode::Source::Bytes { bytes, hint } => {
                self.susie_bytes(hint, bytes, step)
            }
            crate::image_decode::Source::Handle { .. } => unreachable!("chain snapshot"),
        }
    }
}

struct SystemFallbackDecoder;

impl FallbackDecoder for SystemFallbackDecoder {
    fn wic_path(&self, path: &Path) -> Option<image::DynamicImage> {
        crate::wic_decoder::decode_to_dynamic_image(path)
    }

    fn wic_bytes(&self, bytes: &[u8], extension: &str) -> Option<image::DynamicImage> {
        crate::wic_decoder::decode_to_dynamic_image_from_bytes(bytes, extension)
    }

    fn susie_path(
        &self,
        path: &Path,
        step: &crate::image_decode::SusieStep,
    ) -> std::io::Result<image::DynamicImage> {
        crate::susie_loader::decode_file(path, step.priority, step.cancel.clone())
    }
    fn susie_bytes(
        &self,
        filename_hint: &str,
        bytes: &[u8],
        step: &crate::image_decode::SusieStep,
    ) -> std::io::Result<image::DynamicImage> {
        crate::susie_loader::decode_bytes(filename_hint, bytes, step.priority, step.cancel.clone())
    }
}

pub struct CanonicalResolvedSource<'a> {
    path: &'a Path,
    bytes: Option<Cow<'a, [u8]>>,
    opened: Option<&'a crate::image_decode::OpenedFile>,
    filename_hint: Cow<'a, str>,
    extension: String,
    raw_fingerprint: Option<crate::raw::RawSourceFingerprint>,
}

impl<'a> CanonicalResolvedSource<'a> {
    fn resolve(
        source: CanonicalImageSource<'a>,
        cancel: Option<&Arc<AtomicBool>>,
    ) -> Result<Self, CanonicalDecodeError> {
        match source {
            CanonicalImageSource::VerifiedEditor { path, file } => Ok(Self {
                raw_fingerprint: None,
                path,
                bytes: None,
                opened: Some(file),
                filename_hint: path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .map(Cow::Borrowed)
                    .unwrap_or_else(|| Cow::Borrowed("")),
                extension: path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase(),
            }),
            CanonicalImageSource::File {
                path,
                verified_bytes,
            } => Ok(Self {
                raw_fingerprint: None,
                path,
                bytes: verified_bytes.map(Cow::Borrowed),
                opened: None,
                filename_hint: path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .map(Cow::Borrowed)
                    .unwrap_or_else(|| Cow::Borrowed("")),
                extension: path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase(),
            }),
            CanonicalImageSource::ArchiveEntry {
                archive_path,
                entry_name,
            } => {
                let result = match cancel {
                    Some(cancel) => crate::zip_loader::read_entry_bytes_cancellable(
                        archive_path,
                        entry_name,
                        cancel,
                    ),
                    None => crate::zip_loader::read_entry_bytes(archive_path, entry_name),
                };
                let bytes = match result {
                    Ok(bytes) => bytes,
                    Err(_) if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) => {
                        return Err(CanonicalDecodeError::Cancelled(
                            CanonicalCancelStage::SourceRead,
                        ));
                    }
                    Err(error) => return Err(CanonicalDecodeError::SourceRead(error)),
                };
                let basename = crate::zip_loader::entry_basename(entry_name);
                let extension = basename
                    .rsplit('.')
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                Ok(Self {
                    raw_fingerprint: None,
                    path: archive_path,
                    bytes: Some(Cow::Owned(bytes)),
                    opened: None,
                    filename_hint: Cow::Borrowed(entry_name),
                    extension,
                })
            }
        }
    }

    pub fn needs_raw_development(&self, stage: RawStage) -> bool {
        crate::raw_format::is_raw_ext(&self.extension) && stage == RawStage::Full
    }

    pub fn is_raw(&self) -> bool {
        crate::raw_format::is_raw_ext(&self.extension)
    }

    pub fn raw_info(&self) -> Result<crate::raw::RawInfo, RawError> {
        self.validate_raw_source()?;
        let info = raw_decoder::info(self.raw_source());
        self.validate_raw_source()?;
        info
    }

    pub fn with_raw_fingerprint(mut self, fingerprint: crate::raw::RawSourceFingerprint) -> Self {
        self.raw_fingerprint = Some(fingerprint);
        self
    }

    fn validate_raw_source(&self) -> Result<(), RawError> {
        self.raw_fingerprint
            .as_ref()
            .map_or(Ok(()), |f| f.validate())
    }

    fn raw_source(&self) -> RawSource<'_> {
        match self.bytes.as_deref() {
            Some(bytes) => RawSource::Bytes(bytes),
            None => RawSource::Path(self.path),
        }
    }

    fn raw_owned_source(&self) -> RawOwnedSource {
        let source = match self.bytes.as_deref() {
            Some(bytes) => RawOwnedSource::Bytes(Arc::from(bytes)),
            None => RawOwnedSource::Path(self.path.to_owned()),
        };
        match &self.raw_fingerprint {
            Some(fingerprint) => RawOwnedSource::Validated {
                source: Box::new(source),
                fingerprint: fingerprint.clone(),
            },
            None => source,
        }
    }
}

/// Resolve archive bytes while the caller still owns its I/O admission permit.
pub fn resolve_canonical_source<'a>(
    source: CanonicalImageSource<'a>,
    cancel: Option<&Arc<AtomicBool>>,
) -> Result<CanonicalResolvedSource<'a>, CanonicalDecodeError> {
    CanonicalResolvedSource::resolve(source, cancel)
}

/// 本体 fullscreen と同じ source/animation/fallback/EXIF 規則で native image を読む。
/// GIF / APNG / WebP は file / archive entry の別なく同じ animation policy に従う。
pub fn decode_canonical_image(
    source: CanonicalImageSource<'_>,
    options: CanonicalDecodeOptions<'_>,
) -> Result<CanonicalImageDecode, CanonicalDecodeError> {
    let source = resolve_canonical_source(source, options.cancel)?;
    decode_canonical_resolved(source, options)
}

pub fn decode_canonical_resolved(
    source: CanonicalResolvedSource<'_>,
    options: CanonicalDecodeOptions<'_>,
) -> Result<CanonicalImageDecode, CanonicalDecodeError> {
    decode_canonical_resolved_with_fallbacks(source, options, &SystemFallbackDecoder)
}

pub(crate) fn decode_canonical_resolved_streaming(
    source: CanonicalResolvedSource<'_>,
    options: CanonicalDecodeOptions<'_>,
    callbacks: AnimationStreamCallbacks<'_>,
) -> Result<CanonicalDecodeCompletion, CanonicalDecodeError> {
    decode_canonical_resolved_to(
        source,
        options,
        &SystemFallbackDecoder,
        AnimationFrameTarget::Stream(callbacks),
    )
}

#[cfg(test)]
fn decode_canonical_image_with_fallbacks(
    source: CanonicalImageSource<'_>,
    options: CanonicalDecodeOptions<'_>,
    fallbacks: &impl FallbackDecoder,
) -> Result<CanonicalImageDecode, CanonicalDecodeError> {
    let source = resolve_canonical_source(source, options.cancel)?;
    decode_canonical_resolved_with_fallbacks(source, options, fallbacks)
}

fn decode_canonical_resolved_with_fallbacks(
    source: CanonicalResolvedSource<'_>,
    options: CanonicalDecodeOptions<'_>,
    fallbacks: &impl FallbackDecoder,
) -> Result<CanonicalImageDecode, CanonicalDecodeError> {
    match decode_canonical_resolved_to(source, options, fallbacks, AnimationFrameTarget::Collect)? {
        CanonicalDecodeCompletion::Image(image) => Ok(image),
        CanonicalDecodeCompletion::AnimationStreamed { .. } => {
            unreachable!("collecting canonical readers cannot deliver a stream")
        }
    }
}

fn decode_canonical_resolved_to(
    source: CanonicalResolvedSource<'_>,
    options: CanonicalDecodeOptions<'_>,
    fallbacks: &impl FallbackDecoder,
    animation_target: AnimationFrameTarget<'_>,
) -> Result<CanonicalDecodeCompletion, CanonicalDecodeError> {
    let cancel = options.cancel.map(Arc::as_ref);
    if cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
        return Err(CanonicalDecodeError::Cancelled(
            CanonicalCancelStage::SourceReadComplete,
        ));
    }
    if crate::raw_format::is_raw_ext(&source.extension) {
        return (match options.raw_stage {
            RawStage::Preview => {
                let info = source.raw_info().map_err(CanonicalDecodeError::Raw)?;
                source
                    .validate_raw_source()
                    .map_err(CanonicalDecodeError::Raw)?;
                let decoded = raw_decoder::preview(source.raw_source());
                source
                    .validate_raw_source()
                    .map_err(CanonicalDecodeError::Raw)?;
                let (preview, unavailable) = match decoded {
                    Ok(preview) => (Some(preview), None),
                    Err(RawError::NoUsablePreview(reason)) => (None, Some(reason)),
                    Err(error) => return Err(CanonicalDecodeError::Raw(error)),
                };
                Ok(CanonicalImageDecode::RawPreview {
                    preview,
                    unavailable,
                    developed_dims: info.developed_dims.map(|value| value as usize),
                    develop_support: info.develop_support,
                })
            }
            RawStage::Full => {
                let runtime = options
                    .raw_runtime
                    .ok_or(CanonicalDecodeError::RawRuntimeUnavailable)?;
                let (tx, rx) = mpsc::channel();
                let ticket = Arc::new(runtime.executor.submit_with_cancel_flag(
                    source.raw_owned_source(),
                    RawDevelopScale::Full,
                    runtime.brightness,
                    runtime.priority,
                    tx,
                    options.cancel.cloned(),
                ));
                if let Some(on_submitted) = runtime.on_submitted {
                    on_submitted(Arc::clone(&ticket));
                }
                let output = rx
                    .recv()
                    .map_err(|_| CanonicalDecodeError::RawRuntimeUnavailable)?
                    .map_err(CanonicalDecodeError::Raw)?;
                let image = output.image;
                Ok(CanonicalImageDecode::Static(CanonicalStaticImage {
                    preview: None,
                    source_dims: [image.width() as usize, image.height() as usize],
                    image,
                    animation: CanonicalStaticAnimation::Still,
                }))
            }
        })
        .map(CanonicalDecodeCompletion::Image);
    }
    let bytes = source.bytes.as_deref();
    let static_animation = if options.animation_policy == AnimationPolicy::FirstFrameOnly {
        probe_static_animation(&source)
    } else {
        CanonicalStaticAnimation::Still
    };

    if options.animation_policy == AnimationPolicy::FullFrames && source.extension == "gif" {
        let frames = match bytes {
            Some(bytes) => decode_gif_frames_from_bytes_cancellable_to(
                bytes,
                cancel,
                options.on_animation_confirmed,
                animation_target,
            ),
            None => decode_gif_frames_cancellable_to(
                source.path,
                cancel,
                options.on_animation_confirmed,
                animation_target,
            ),
        };
        match frames {
            AnimationDecodeResult::Frames { frames, stats } => {
                return Ok(CanonicalDecodeCompletion::Image(
                    CanonicalImageDecode::Animated {
                        format: CanonicalAnimatedFormat::Gif,
                        frames,
                        stats,
                    },
                ));
            }
            AnimationDecodeResult::Streamed { stats } => {
                return Ok(CanonicalDecodeCompletion::AnimationStreamed {
                    format: CanonicalAnimatedFormat::Gif,
                    stats,
                });
            }
            AnimationDecodeResult::Cancelled => {
                return Err(CanonicalDecodeError::Cancelled(
                    CanonicalCancelStage::AnimationFrameBoundary,
                ));
            }
            AnimationDecodeResult::NotAnimatedOrFailed => {}
        }
    }

    if options.animation_policy == AnimationPolicy::FullFrames && source.extension == "png" {
        let frames = match bytes {
            Some(bytes) => decode_apng_frames_from_bytes_cancellable_to(
                bytes,
                cancel,
                options.on_animation_confirmed,
                animation_target,
            ),
            None => decode_apng_frames_cancellable_to(
                source.path,
                cancel,
                options.on_animation_confirmed,
                animation_target,
            ),
        };
        match frames {
            AnimationDecodeResult::Frames { frames, stats } => {
                return Ok(CanonicalDecodeCompletion::Image(
                    CanonicalImageDecode::Animated {
                        format: CanonicalAnimatedFormat::Apng,
                        frames,
                        stats,
                    },
                ));
            }
            AnimationDecodeResult::Streamed { stats } => {
                return Ok(CanonicalDecodeCompletion::AnimationStreamed {
                    format: CanonicalAnimatedFormat::Apng,
                    stats,
                });
            }
            AnimationDecodeResult::Cancelled => {
                return Err(CanonicalDecodeError::Cancelled(
                    CanonicalCancelStage::AnimationFrameBoundary,
                ));
            }
            AnimationDecodeResult::NotAnimatedOrFailed => {}
        }
    }

    if options.animation_policy == AnimationPolicy::FullFrames && source.extension == "webp" {
        let frames = match bytes {
            Some(bytes) => decode_webp_frames_from_bytes_cancellable_to(
                bytes,
                cancel,
                options.on_animation_confirmed,
                animation_target,
            ),
            None => decode_webp_frames_cancellable_to(
                source.path,
                cancel,
                options.on_animation_confirmed,
                animation_target,
            ),
        };
        match frames {
            AnimationDecodeResult::Frames { frames, stats } => {
                return Ok(CanonicalDecodeCompletion::Image(
                    CanonicalImageDecode::Animated {
                        format: CanonicalAnimatedFormat::WebP,
                        frames,
                        stats,
                    },
                ));
            }
            AnimationDecodeResult::Streamed { stats } => {
                return Ok(CanonicalDecodeCompletion::AnimationStreamed {
                    format: CanonicalAnimatedFormat::WebP,
                    stats,
                });
            }
            AnimationDecodeResult::Cancelled => {
                return Err(CanonicalDecodeError::Cancelled(
                    CanonicalCancelStage::AnimationFrameBoundary,
                ));
            }
            AnimationDecodeResult::NotAnimatedOrFailed => {}
        }
    }

    // 失敗したときは連鎖のどこで何が起きたかを持って返す。Susie のエラーを捨てると、
    // 「拡張子が認識されない」という image クレートの文面だけが残り、Susie を試した
    // ことすら伝わらない (バックログ 2.21 の誤読の原因)。
    let raster_source = match (bytes, source.opened) {
        (Some(bytes), _) => crate::image_decode::Source::Bytes {
            bytes,
            hint: &source.filename_hint,
        },
        (_, Some(file)) => crate::image_decode::Source::Handle {
            file,
            hint: &source.filename_hint,
        },
        (None, None) => crate::image_decode::Source::Path(source.path),
    };
    let decoded = crate::image_decode::chain(
        raster_source,
        options.avif_workload,
        None,
        cancel,
        Some(crate::image_decode::SusieStep {
            priority: options.susie_priority,
            cancel: options.susie_cancel.cloned(),
        }),
        || match raster_source {
            crate::image_decode::Source::Bytes { bytes, .. } => image::load_from_memory(bytes),
            crate::image_decode::Source::Path(path) => image::open(path),
            crate::image_decode::Source::Handle { file, .. } => {
                image::load_from_memory(&file.bytes(cancel)?)
            }
        },
        fallbacks,
    )
    .map_err(canonical_chain_error)?
    .decoded;
    // Animation's first frame retains its existing orientation rule. Built-in
    // AVIF carries Applied in the decoded type, independent of the extension.
    let preview = decoded.preview;
    let image = match static_animation {
        CanonicalStaticAnimation::FirstFrameOnly(_) => decoded.image,
        CanonicalStaticAnimation::Still => decoded.oriented(raster_source),
    };
    let source_dims = [image.width() as usize, image.height() as usize];
    Ok(CanonicalDecodeCompletion::Image(
        CanonicalImageDecode::Static(CanonicalStaticImage {
            preview,
            image,
            source_dims,
            animation: static_animation,
        }),
    ))
}

/// FirstFrameOnly の static fallback が「本当にアニメの第1フレーム」かを、画素展開せず
/// コンテナ構造だけで判定する。通常の静止 PNG/WebP を現ページ化のたびに再 decode しないため、
/// 拡張子だけを sentinel にしない。
/// Worker-side materialization reuses the canonical container probe without
/// decoding the image twice. ZIP callers supply the bytes already read.
pub(crate) fn materialization_is_animated(path: &Path, bytes: Option<&[u8]>) -> bool {
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(extension.as_str(), "gif" | "png" | "webp") {
        return false;
    }
    let resolved = CanonicalResolvedSource {
        path,
        bytes: bytes.map(Cow::Borrowed),
        opened: None,
        filename_hint: Cow::Borrowed(""),
        extension,
        raw_fingerprint: None,
    };
    probe_static_animation(&resolved) != CanonicalStaticAnimation::Still
}

fn probe_static_animation(source: &CanonicalResolvedSource<'_>) -> CanonicalStaticAnimation {
    if source.opened.is_some() {
        return CanonicalStaticAnimation::Still;
    }
    let probe = |reader: &mut dyn Read| match source.extension.as_str() {
        "gif" => gif_has_multiple_frames(reader).then_some(CanonicalAnimatedFormat::Gif),
        "png" => apng_has_multiple_frames(reader).then_some(CanonicalAnimatedFormat::Apng),
        "webp" => webp_has_animation(reader).then_some(CanonicalAnimatedFormat::WebP),
        _ => None,
    };
    let format = match source.bytes.as_deref() {
        Some(bytes) => probe(&mut Cursor::new(bytes)),
        None => std::fs::File::open(source.path)
            .ok()
            .and_then(|mut file| probe(&mut file)),
    };
    format.map_or(
        CanonicalStaticAnimation::Still,
        CanonicalStaticAnimation::FirstFrameOnly,
    )
}

fn read_byte(reader: &mut dyn Read) -> Option<u8> {
    let mut byte = [0_u8; 1];
    reader.read_exact(&mut byte).ok()?;
    Some(byte[0])
}

fn skip_bytes(reader: &mut dyn Read, mut len: usize) -> bool {
    let mut scratch = [0_u8; 4096];
    while len > 0 {
        let chunk = len.min(scratch.len());
        if reader.read_exact(&mut scratch[..chunk]).is_err() {
            return false;
        }
        len -= chunk;
    }
    true
}

fn skip_gif_sub_blocks(reader: &mut dyn Read) -> bool {
    loop {
        let Some(len) = read_byte(reader) else {
            return false;
        };
        if len == 0 {
            return true;
        }
        if !skip_bytes(reader, usize::from(len)) {
            return false;
        }
    }
}

fn gif_has_multiple_frames(reader: &mut dyn Read) -> bool {
    let mut header = [0_u8; 13];
    if reader.read_exact(&mut header).is_err() || !matches!(&header[..6], b"GIF87a" | b"GIF89a") {
        return false;
    }
    if header[10] & 0x80 != 0 {
        let color_table_len = 3_usize << (usize::from(header[10] & 0x07) + 1);
        if !skip_bytes(reader, color_table_len) {
            return false;
        }
    }

    let mut frames = 0_u8;
    loop {
        match read_byte(reader) {
            Some(0x2c) => {
                frames += 1;
                if frames > 1 {
                    return true;
                }
                let mut descriptor = [0_u8; 9];
                if reader.read_exact(&mut descriptor).is_err() {
                    return false;
                }
                if descriptor[8] & 0x80 != 0 {
                    let color_table_len = 3_usize << (usize::from(descriptor[8] & 0x07) + 1);
                    if !skip_bytes(reader, color_table_len) {
                        return false;
                    }
                }
                if read_byte(reader).is_none() || !skip_gif_sub_blocks(reader) {
                    return false;
                }
            }
            Some(0x21) => {
                if read_byte(reader).is_none() || !skip_gif_sub_blocks(reader) {
                    return false;
                }
            }
            Some(0x3b) | None => return false,
            Some(0x00) => {}
            Some(_) => return false,
        }
    }
}

fn apng_has_multiple_frames(reader: &mut dyn Read) -> bool {
    let mut signature = [0_u8; 8];
    if reader.read_exact(&mut signature).is_err() || signature != *b"\x89PNG\r\n\x1a\n" {
        return false;
    }
    loop {
        let mut header = [0_u8; 8];
        if reader.read_exact(&mut header).is_err() {
            return false;
        }
        let len = u32::from_be_bytes(header[..4].try_into().unwrap()) as usize;
        let kind = &header[4..8];
        if kind == b"acTL" {
            let mut control = [0_u8; 8];
            return len == control.len()
                && reader.read_exact(&mut control).is_ok()
                && u32::from_be_bytes(control[..4].try_into().unwrap()) > 1;
        }
        if kind == b"IDAT" || kind == b"IEND" || !skip_bytes(reader, len.saturating_add(4)) {
            return false;
        }
    }
}

fn webp_has_animation(reader: &mut dyn Read) -> bool {
    let mut header = [0_u8; 12];
    if reader.read_exact(&mut header).is_err() || &header[..4] != b"RIFF" || &header[8..] != b"WEBP"
    {
        return false;
    }
    let mut remaining =
        (u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize).saturating_sub(4);
    while remaining >= 8 {
        let mut chunk = [0_u8; 8];
        if reader.read_exact(&mut chunk).is_err() {
            return false;
        }
        let len = u32::from_le_bytes(chunk[4..8].try_into().unwrap()) as usize;
        let padded = len.saturating_add(len & 1);
        if &chunk[..4] == b"ANIM" || &chunk[..4] == b"ANMF" {
            return true;
        }
        if padded > remaining.saturating_sub(8) || !skip_bytes(reader, padded) {
            return false;
        }
        remaining -= 8 + padded;
    }
    false
}

pub fn dynamic_image_to_color_image(image: &image::DynamicImage) -> egui::ColorImage {
    let rgba = image.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw())
}

/// Pure dimensions of the ordinary fullscreen raster after GPU clamping. This supplies the
/// physical 100% basis before pixels arrive without confusing it with canonical coordinates.
pub(crate) fn gpu_raster_dimensions(source: CanonicalPageDimensions) -> DisplayOriginalDimensions {
    let (width, height) = source.as_tuple();
    if width <= CANONICAL_RASTER_MAX_LONG_EDGE && height <= CANONICAL_RASTER_MAX_LONG_EDGE {
        return DisplayOriginalDimensions::new(width, height);
    }
    let scale = CANONICAL_RASTER_MAX_LONG_EDGE as f64 / width.max(height) as f64;
    let new_width = ((width as f64 * scale).round() as u32).max(1);
    let new_height = ((height as f64 * scale).round() as u32).max(1);
    DisplayOriginalDimensions::new(new_width, new_height)
}

/// worker thread 向け canonical 8192 clamp。上限内なら入力を clone せず返す。
pub fn clamp_dynamic_for_gpu(image: image::DynamicImage) -> image::DynamicImage {
    let (width, height) = (image.width(), image.height());
    let (new_width, new_height) =
        gpu_raster_dimensions(CanonicalPageDimensions::new(width, height)).as_tuple();
    if (width, height) == (new_width, new_height) {
        return image;
    }
    let started = std::time::Instant::now();
    let resized = crate::fast_resize::resize_dynamic_exact(
        &image,
        new_width,
        new_height,
        crate::fast_resize::Quality::Bilinear,
    );
    crate::logger::log(format!(
        "  clamp_dynamic_for_gpu: {width}x{height} → {new_width}x{new_height} (limit {CANONICAL_RASTER_MAX_LONG_EDGE}) in {:.0}ms",
        started.elapsed().as_secs_f64() * 1000.0
    ));
    resized
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::GenericImageView;
    use std::io::{Cursor, Write};
    use std::sync::{Mutex, atomic::AtomicUsize};

    #[cfg(windows)]
    #[test]
    fn tiff_structured_raw_files_route_to_libraw_preview_and_full() {
        let executor = RawDevelopExecutor::new(1).unwrap();
        for name in ["885.dng", "1018.cr2"] {
            let path = Path::new("vendor/raw-samples").join(name);
            assert!(path.is_file(), "Run .\\scripts\\setup-raw-samples.ps1");
            let dims = raw_decoder::info(RawSource::Path(&path))
                .unwrap()
                .developed_dims;
            let preview = decode_canonical_image(
                CanonicalImageSource::File {
                    path: &path,
                    verified_bytes: None,
                },
                CanonicalDecodeOptions::fullscreen(
                    AnimationPolicy::FirstFrameOnly,
                    RawStage::Preview,
                ),
            )
            .unwrap();
            assert!(matches!(preview, CanonicalImageDecode::RawPreview {
                preview: Some(_), developed_dims, ..
            } if developed_dims == dims.map(|dim| dim as usize)));
            let full = static_image(
                decode_canonical_image(
                    CanonicalImageSource::File {
                        path: &path,
                        verified_bytes: None,
                    },
                    CanonicalDecodeOptions::fullscreen(AnimationPolicy::FullFrames, RawStage::Full)
                        .with_raw_runtime(RawDecodeRuntime {
                            executor: &executor,
                            brightness: RawBrightness::None,
                            priority: RawPriority::High,
                            on_submitted: None,
                        }),
                )
                .unwrap(),
            );
            assert_eq!(full.image.dimensions(), (dims[0], dims[1]));
        }
        let error = decode_canonical_image(
            CanonicalImageSource::File {
                path: Path::new("bad.dng"),
                verified_bytes: Some(b"not a raw file"),
            },
            CanonicalDecodeOptions::fullscreen(AnimationPolicy::FullFrames, RawStage::Preview),
        );
        assert!(matches!(error, Err(CanonicalDecodeError::Raw(_))));
    }

    fn rgba_fixture(width: u32, height: u32) -> image::RgbaImage {
        image::RgbaImage::from_fn(width, height, |x, y| {
            image::Rgba([
                (x * 53 + y * 7) as u8,
                (x * 11 + y * 61) as u8,
                (x * 29 + y * 17) as u8,
                255,
            ])
        })
    }

    fn png_bytes(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgba8(rgba_fixture(width, height))
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        bytes
    }

    fn static_image(result: CanonicalImageDecode) -> CanonicalStaticImage {
        match result {
            CanonicalImageDecode::Static(image) => image,
            CanonicalImageDecode::Animated { .. } => panic!("expected static image"),
            CanonicalImageDecode::RawPreview { .. } => panic!("expected static image"),
        }
    }

    fn assert_same_image(left: &image::DynamicImage, right: &image::DynamicImage) {
        assert_eq!(left.dimensions(), right.dimensions());
        assert_eq!(left.to_rgba8().as_raw(), right.to_rgba8().as_raw());
    }

    fn assert_same_frames(left: &[(egui::ColorImage, f64)], right: &[(egui::ColorImage, f64)]) {
        assert_eq!(left.len(), right.len());
        for ((left_pixels, left_delay), (right_pixels, right_delay)) in
            left.iter().zip(right.iter())
        {
            assert_eq!(left_pixels.resolution(), right_pixels.resolution());
            assert_eq!(left_pixels.pixels(), right_pixels.pixels());
            assert_eq!(left_delay.to_bits(), right_delay.to_bits());
        }
    }

    fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let file = std::fs::File::create(path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, bytes) in entries {
            writer.start_file(*name, options).unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap();
    }

    fn zip_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut output = Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut output);
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            for (name, bytes) in entries {
                writer.start_file(*name, options).unwrap();
                writer.write_all(bytes).unwrap();
            }
            writer.finish().unwrap();
        }
        output.into_inner()
    }

    fn orientation_exif_payload(value: u16) -> Vec<u8> {
        let mut payload = Vec::new();
        payload.extend_from_slice(b"Exif\0\0");
        payload.extend_from_slice(b"II");
        payload.extend_from_slice(&0x002A_u16.to_le_bytes());
        payload.extend_from_slice(&8_u32.to_le_bytes());
        payload.extend_from_slice(&1_u16.to_le_bytes());
        payload.extend_from_slice(&0x0112_u16.to_le_bytes());
        payload.extend_from_slice(&3_u16.to_le_bytes());
        payload.extend_from_slice(&1_u32.to_le_bytes());
        payload.extend_from_slice(&value.to_le_bytes());
        payload.extend_from_slice(&0_u16.to_le_bytes());
        payload.extend_from_slice(&0_u32.to_le_bytes());
        payload
    }

    fn jpeg_with_orientation(value: u16) -> Vec<u8> {
        let rgb = image::RgbImage::from_fn(2, 3, |x, y| {
            image::Rgb([(x * 90) as u8, (y * 70) as u8, (x * 20 + y * 30) as u8])
        });
        let jpeg = turbojpeg::compress_image(&rgb, 95, turbojpeg::Subsamp::Sub2x2)
            .unwrap()
            .to_vec();
        let payload = orientation_exif_payload(value);
        let len = payload.len() + 2;
        let mut output = Vec::with_capacity(jpeg.len() + payload.len() + 4);
        output.extend_from_slice(&jpeg[..2]);
        output.extend_from_slice(&[0xFF, 0xE1, (len >> 8) as u8, (len & 0xff) as u8]);
        output.extend_from_slice(&payload);
        output.extend_from_slice(&jpeg[2..]);
        output
    }

    fn animated_gif_bytes() -> Vec<u8> {
        let mut bytes = Vec::new();
        {
            let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
            encoder
                .set_repeat(image::codecs::gif::Repeat::Infinite)
                .unwrap();
            let frames = [[255, 0, 0, 255], [0, 255, 0, 255]].map(|rgba| {
                image::Frame::from_parts(
                    image::RgbaImage::from_pixel(1, 1, image::Rgba(rgba)),
                    0,
                    0,
                    image::Delay::from_numer_denom_ms(40, 1),
                )
            });
            encoder.encode_frames(frames).unwrap();
        }
        bytes
    }

    fn png_crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xffff_ffff_u32;
        for byte in bytes {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb8_8320_u32 & (0_u32.wrapping_sub(crc & 1)));
            }
        }
        !crc
    }

    fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut chunk = Vec::new();
        chunk.extend_from_slice(&(data.len() as u32).to_be_bytes());
        chunk.extend_from_slice(kind);
        chunk.extend_from_slice(data);
        let mut crc_input = Vec::with_capacity(4 + data.len());
        crc_input.extend_from_slice(kind);
        crc_input.extend_from_slice(data);
        chunk.extend_from_slice(&png_crc32(&crc_input).to_be_bytes());
        chunk
    }

    fn compressed_png_pixel(rgba: [u8; 4]) -> Vec<u8> {
        let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder
            .write_all(&[0, rgba[0], rgba[1], rgba[2], rgba[3]])
            .unwrap();
        encoder.finish().unwrap()
    }

    fn animated_apng_bytes() -> Vec<u8> {
        apng_fixture_bytes(2)
    }

    fn apng_fixture_bytes(frame_count: u32) -> Vec<u8> {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&1_u32.to_be_bytes());
        ihdr.extend_from_slice(&1_u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        png.extend_from_slice(&png_chunk(b"IHDR", &ihdr));
        let mut actl = Vec::new();
        actl.extend_from_slice(&frame_count.to_be_bytes());
        actl.extend_from_slice(&0_u32.to_be_bytes());
        png.extend_from_slice(&png_chunk(b"acTL", &actl));

        for (frame, rgba) in [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]]
            .into_iter()
            .take(frame_count as usize)
            .enumerate()
        {
            let sequence = if frame == 0 {
                0_u32
            } else {
                2 * frame as u32 - 1
            };
            let mut fctl = Vec::new();
            fctl.extend_from_slice(&sequence.to_be_bytes());
            for value in [1_u32, 1, 0, 0] {
                fctl.extend_from_slice(&value.to_be_bytes());
            }
            fctl.extend_from_slice(&40_u16.to_be_bytes());
            fctl.extend_from_slice(&1000_u16.to_be_bytes());
            fctl.extend_from_slice(&[0, 0]);
            png.extend_from_slice(&png_chunk(b"fcTL", &fctl));
            let compressed = compressed_png_pixel(rgba);
            if frame == 0 {
                png.extend_from_slice(&png_chunk(b"IDAT", &compressed));
            } else {
                let mut fdat = (2 * frame as u32).to_be_bytes().to_vec();
                fdat.extend_from_slice(&compressed);
                png.extend_from_slice(&png_chunk(b"fdAT", &fdat));
            }
        }
        png.extend_from_slice(&png_chunk(b"IEND", &[]));
        png
    }

    fn riff_chunk(fourcc: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut output = Vec::new();
        output.extend_from_slice(fourcc);
        output.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        output.extend_from_slice(payload);
        if payload.len() & 1 != 0 {
            output.push(0);
        }
        output
    }

    fn u24(value: u32) -> [u8; 3] {
        [value as u8, (value >> 8) as u8, (value >> 16) as u8]
    }

    fn webp_image_subchunk(rgba: [u8; 4]) -> Vec<u8> {
        let mut webp = Vec::new();
        image::codecs::webp::WebPEncoder::new_lossless(&mut webp)
            .encode(&rgba, 1, 1, image::ExtendedColorType::Rgba8)
            .unwrap();
        let mut position = 12;
        while position + 8 <= webp.len() {
            let size =
                u32::from_le_bytes(webp[position + 4..position + 8].try_into().unwrap()) as usize;
            let end = position + 8 + size;
            if &webp[position..position + 4] == b"VP8L" || &webp[position..position + 4] == b"VP8 "
            {
                return webp[position..end + (size & 1)].to_vec();
            }
            position = end + (size & 1);
        }
        panic!("lossless WebP fixture should contain an image chunk");
    }

    fn static_webp_bytes(rgba: [u8; 4]) -> Vec<u8> {
        let mut bytes = Vec::new();
        image::codecs::webp::WebPEncoder::new_lossless(&mut bytes)
            .encode(&rgba, 1, 1, image::ExtendedColorType::Rgba8)
            .unwrap();
        bytes
    }

    fn animated_webp_bytes() -> Vec<u8> {
        webp_fixture_bytes(2)
    }

    fn webp_fixture_bytes(frame_count: usize) -> Vec<u8> {
        let mut chunks = Vec::new();
        let mut vp8x = vec![0b0000_0010, 0, 0, 0];
        vp8x.extend_from_slice(&u24(0));
        vp8x.extend_from_slice(&u24(0));
        chunks.extend_from_slice(&riff_chunk(b"VP8X", &vp8x));

        let mut anim = vec![0, 0, 0, 0];
        anim.extend_from_slice(&0_u16.to_le_bytes());
        chunks.extend_from_slice(&riff_chunk(b"ANIM", &anim));
        for (rgba, delay_ms) in [
            ([255, 0, 0, 255], 40_u32),
            ([0, 255, 0, 255], 80),
            ([0, 0, 255, 255], 120),
        ]
        .into_iter()
        .take(frame_count)
        {
            let mut frame = Vec::new();
            for value in [0_u32, 0, 0, 0, delay_ms] {
                frame.extend_from_slice(&u24(value));
            }
            frame.push(0);
            frame.extend_from_slice(&webp_image_subchunk(rgba));
            chunks.extend_from_slice(&riff_chunk(b"ANMF", &frame));
        }

        let mut webp = b"RIFF".to_vec();
        webp.extend_from_slice(&((4 + chunks.len()) as u32).to_le_bytes());
        webp.extend_from_slice(b"WEBP");
        webp.extend_from_slice(&chunks);
        webp
    }

    #[test]
    fn static_formats_do_not_emit_animation_confirmation() {
        for (filename, bytes) in [
            ("still.png", png_bytes(2, 2)),
            ("still.webp", static_webp_bytes([10, 20, 30, 255])),
            ("still.jpg", jpeg_with_orientation(1)),
        ] {
            let confirmations = AtomicUsize::new(0);
            let on_animation_confirmed = || {
                confirmations.fetch_add(1, Ordering::Relaxed);
            };
            let decoded = decode_canonical_image(
                CanonicalImageSource::File {
                    path: Path::new(filename),
                    verified_bytes: Some(&bytes),
                },
                CanonicalDecodeOptions::fullscreen(AnimationPolicy::FullFrames, RawStage::Full)
                    .with_animation_confirmation(&on_animation_confirmed),
            )
            .unwrap();

            assert!(matches!(decoded, CanonicalImageDecode::Static(_)));
            assert_eq!(
                confirmations.load(Ordering::Relaxed),
                0,
                "static {filename} must not claim animation expansion"
            );
        }
    }

    #[test]
    fn animated_formats_emit_confirmation_exactly_once() {
        for (filename, bytes) in [
            ("animated.gif", animated_gif_bytes()),
            ("animated.png", animated_apng_bytes()),
            ("animated.webp", animated_webp_bytes()),
        ] {
            let confirmations = AtomicUsize::new(0);
            let on_animation_confirmed = || {
                confirmations.fetch_add(1, Ordering::Relaxed);
            };
            let decoded = decode_canonical_image(
                CanonicalImageSource::File {
                    path: Path::new(filename),
                    verified_bytes: Some(&bytes),
                },
                CanonicalDecodeOptions::fullscreen(AnimationPolicy::FullFrames, RawStage::Full)
                    .with_animation_confirmation(&on_animation_confirmed),
            )
            .unwrap();

            assert!(matches!(decoded, CanonicalImageDecode::Animated { .. }));
            assert_eq!(
                confirmations.load(Ordering::Relaxed),
                1,
                "animated {filename} must confirm exactly once"
            );
        }
    }

    #[test]
    fn path_and_verified_bytes_have_identical_native_pixels() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("page.png");
        let bytes = png_bytes(3, 2);
        std::fs::write(&path, &bytes).unwrap();

        let path_image = static_image(
            decode_canonical_image(
                CanonicalImageSource::File {
                    path: &path,
                    verified_bytes: None,
                },
                CanonicalDecodeOptions::fullscreen(AnimationPolicy::FullFrames, RawStage::Full),
            )
            .unwrap(),
        );
        let bytes_image = static_image(
            decode_canonical_image(
                CanonicalImageSource::File {
                    path: &path,
                    verified_bytes: Some(&bytes),
                },
                CanonicalDecodeOptions::fullscreen(AnimationPolicy::FullFrames, RawStage::Full),
            )
            .unwrap(),
        );

        assert_eq!(path_image.source_dims, [3, 2]);
        assert_eq!(bytes_image.source_dims, [3, 2]);
        assert_same_image(&path_image.image, &bytes_image.image);
    }

    #[test]
    fn exif_orientation_matches_the_existing_fullscreen_operation() {
        let path = Path::new("oriented.jpg");
        let bytes = jpeg_with_orientation(6);
        let expected = crate::thumb_loader::apply_exif_orientation_from_bytes(
            image::load_from_memory(&bytes).unwrap(),
            &bytes,
        );
        let decoded = static_image(
            decode_canonical_image(
                CanonicalImageSource::File {
                    path,
                    verified_bytes: Some(&bytes),
                },
                CanonicalDecodeOptions::fullscreen(AnimationPolicy::FullFrames, RawStage::Full),
            )
            .unwrap(),
        );

        assert_eq!(decoded.source_dims, [3, 2]);
        assert_same_image(&decoded.image, &expected);
    }

    #[test]
    fn nested_zip_matches_the_same_verified_source_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let outer = temp.path().join("book.cbz");
        let page = png_bytes(4, 3);
        let inner = zip_bytes(&[("page.png", &page)]);
        write_zip(&outer, &[("chapter.zip", &inner)]);

        let archive_image = static_image(
            decode_canonical_image(
                CanonicalImageSource::ArchiveEntry {
                    archive_path: &outer,
                    entry_name: "chapter.zip/page.png",
                },
                CanonicalDecodeOptions::fullscreen(AnimationPolicy::FullFrames, RawStage::Full),
            )
            .unwrap(),
        );
        let bytes_image = static_image(
            decode_canonical_image(
                CanonicalImageSource::File {
                    path: Path::new("page.png"),
                    verified_bytes: Some(&page),
                },
                CanonicalDecodeOptions::fullscreen(AnimationPolicy::FullFrames, RawStage::Full),
            )
            .unwrap(),
        );

        assert_eq!(archive_image.source_dims, [4, 3]);
        assert_same_image(&archive_image.image, &bytes_image.image);
    }

    fn assert_first_frame(
        source: CanonicalImageSource<'_>,
        format: CanonicalAnimatedFormat,
        expected: &egui::ColorImage,
    ) {
        let image = static_image(
            decode_canonical_image(
                source,
                CanonicalDecodeOptions::fullscreen(AnimationPolicy::FirstFrameOnly, RawStage::Full),
            )
            .unwrap(),
        );
        assert_eq!(
            image.animation,
            CanonicalStaticAnimation::FirstFrameOnly(format)
        );
        let actual = dynamic_image_to_color_image(&image.image);
        assert_eq!(actual.resolution(), expected.resolution());
        assert_eq!(actual.pixels(), expected.pixels());
    }

    fn assert_full_frames(
        source: CanonicalImageSource<'_>,
        format: CanonicalAnimatedFormat,
        expected: &[(egui::ColorImage, f64)],
    ) {
        let decoded = decode_canonical_image(
            source,
            CanonicalDecodeOptions::fullscreen(AnimationPolicy::FullFrames, RawStage::Full),
        )
        .unwrap();
        let CanonicalImageDecode::Animated {
            format: actual_format,
            frames,
            ..
        } = decoded
        else {
            panic!("FullFrames should return Animated");
        };
        assert_eq!(actual_format, format);
        assert_same_frames(&frames, expected);
    }

    #[test]
    fn first_frame_only_matches_the_first_decoded_frame_for_all_animated_formats() {
        let temp = tempfile::tempdir().unwrap();
        let gif_path = temp.path().join("animated.gif");
        let apng_path = temp.path().join("animated.png");
        let webp_path = temp.path().join("animated.webp");
        let gif = animated_gif_bytes();
        let apng = animated_apng_bytes();
        let webp = animated_webp_bytes();
        for (path, bytes) in [
            (&gif_path, gif.as_slice()),
            (&apng_path, apng.as_slice()),
            (&webp_path, webp.as_slice()),
        ] {
            std::fs::write(path, bytes).unwrap();
        }

        let gif_frames = decode_gif_frames(&gif_path).unwrap();
        let apng_frames = decode_apng_frames(&apng_path).unwrap();
        let webp_frames = decode_webp_frames(&webp_path).unwrap();
        for (path, format, first) in [
            (&gif_path, CanonicalAnimatedFormat::Gif, &gif_frames[0].0),
            (&apng_path, CanonicalAnimatedFormat::Apng, &apng_frames[0].0),
            (&webp_path, CanonicalAnimatedFormat::WebP, &webp_frames[0].0),
        ] {
            assert_first_frame(
                CanonicalImageSource::File {
                    path,
                    verified_bytes: None,
                },
                format,
                first,
            );
        }
    }

    #[test]
    fn full_frames_returns_animated_for_all_file_formats() {
        let temp = tempfile::tempdir().unwrap();
        let gif_path = temp.path().join("animated.gif");
        let apng_path = temp.path().join("animated.png");
        let webp_path = temp.path().join("animated.webp");
        let gif = animated_gif_bytes();
        let apng = animated_apng_bytes();
        let webp = animated_webp_bytes();
        for (path, bytes) in [
            (&gif_path, gif.as_slice()),
            (&apng_path, apng.as_slice()),
            (&webp_path, webp.as_slice()),
        ] {
            std::fs::write(path, bytes).unwrap();
        }

        let gif_frames = decode_gif_frames(&gif_path).unwrap();
        let apng_frames = decode_apng_frames(&apng_path).unwrap();
        let webp_frames = decode_webp_frames(&webp_path).unwrap();
        for (path, format, expected) in [
            (
                &gif_path,
                CanonicalAnimatedFormat::Gif,
                gif_frames.as_slice(),
            ),
            (
                &apng_path,
                CanonicalAnimatedFormat::Apng,
                apng_frames.as_slice(),
            ),
            (
                &webp_path,
                CanonicalAnimatedFormat::WebP,
                webp_frames.as_slice(),
            ),
        ] {
            assert_full_frames(
                CanonicalImageSource::File {
                    path,
                    verified_bytes: None,
                },
                format,
                expected,
            );
        }
    }

    #[test]
    fn full_frames_returns_animated_for_all_archive_entry_formats() {
        let temp = tempfile::tempdir().unwrap();
        let zip_path = temp.path().join("book.zip");
        let gif = animated_gif_bytes();
        let apng = animated_apng_bytes();
        let webp = animated_webp_bytes();
        write_zip(
            &zip_path,
            &[
                ("animated.gif", &gif),
                ("animated.png", &apng),
                ("animated.webp", &webp),
            ],
        );

        let gif_frames = decode_gif_frames_from_bytes(&gif).unwrap();
        let apng_frames = decode_apng_frames_from_bytes(&apng).unwrap();
        let webp_frames = decode_webp_frames_from_bytes(&webp).unwrap();
        for (entry_name, format, expected) in [
            (
                "animated.gif",
                CanonicalAnimatedFormat::Gif,
                gif_frames.as_slice(),
            ),
            (
                "animated.png",
                CanonicalAnimatedFormat::Apng,
                apng_frames.as_slice(),
            ),
            (
                "animated.webp",
                CanonicalAnimatedFormat::WebP,
                webp_frames.as_slice(),
            ),
        ] {
            assert_full_frames(
                CanonicalImageSource::ArchiveEntry {
                    archive_path: &zip_path,
                    entry_name,
                },
                format,
                expected,
            );
        }
    }

    #[test]
    fn anim_stream_1082_canonical_metadata_matches_all_six_sources() {
        let temp = tempfile::tempdir().unwrap();
        let zip_path = temp.path().join("book.zip");
        let fixtures = [
            (
                "animated.gif",
                animated_gif_bytes(),
                CanonicalAnimatedFormat::Gif,
                None,
            ),
            (
                "animated.png",
                animated_apng_bytes(),
                CanonicalAnimatedFormat::Apng,
                Some(2),
            ),
            (
                "animated.webp",
                animated_webp_bytes(),
                CanonicalAnimatedFormat::WebP,
                Some(2),
            ),
        ];
        let entries: Vec<_> = fixtures
            .iter()
            .map(|(name, bytes, _, _)| (*name, bytes.as_slice()))
            .collect();
        write_zip(&zip_path, &entries);
        for (name, bytes, expected_format, expected_total) in fixtures {
            let path = temp.path().join(name);
            std::fs::write(&path, &bytes).unwrap();
            let sources = [
                CanonicalImageSource::File {
                    path: &path,
                    verified_bytes: None,
                },
                CanonicalImageSource::ArchiveEntry {
                    archive_path: &zip_path,
                    entry_name: name,
                },
                // Verified inputs use the same metadata reader without reopening the file.
                CanonicalImageSource::File {
                    path: Path::new(name),
                    verified_bytes: Some(&bytes),
                },
            ];
            for source in sources {
                let decoded = decode_canonical_image(
                    source,
                    CanonicalDecodeOptions::fullscreen(AnimationPolicy::FullFrames, RawStage::Full),
                )
                .unwrap();
                let CanonicalImageDecode::Animated {
                    format,
                    frames,
                    stats,
                } = decoded
                else {
                    panic!("{name} must keep all animated frames");
                };
                assert_eq!(format, expected_format);
                assert_eq!(frames.len(), 2);
                assert_eq!(stats.total_frames, expected_total, "{name}");
                assert_eq!(stats.source_dims, Some([1, 1]));
                assert_eq!(stats.frame_dims, Some([1, 1]));
                let result = crate::fs_animation::FsLoadResult::from_animation_frames(
                    frames,
                    format,
                    stats.source_dims.unwrap().map(|value| value as usize),
                    stats.total_frames,
                );
                assert!(
                    matches!(result, crate::fs_animation::FsLoadResult::AnimatedStream {
                    format, source_dims: [1, 1], total_frames, ..
                } if format == expected_format && total_frames == expected_total)
                );
            }
        }
    }

    #[test]
    fn anim_stream_1082_stage2_canonical_six_sources_preserve_frames_and_start_order() {
        use crate::fs_animation::{AnimationStreamMessage, FsLoadResult};
        use std::cell::{Cell, RefCell};

        let temp = tempfile::tempdir().unwrap();
        let zip_path = temp.path().join("streaming.zip");
        let fixtures = [
            (
                "animated.gif",
                animated_gif_bytes(),
                CanonicalAnimatedFormat::Gif,
            ),
            (
                "animated.png",
                apng_fixture_bytes(3),
                CanonicalAnimatedFormat::Apng,
            ),
            (
                "animated.webp",
                webp_fixture_bytes(3),
                CanonicalAnimatedFormat::WebP,
            ),
        ];
        let entries: Vec<_> = fixtures
            .iter()
            .map(|(name, bytes, _)| (*name, bytes.as_slice()))
            .collect();
        write_zip(&zip_path, &entries);
        for (name, bytes, format) in fixtures {
            let path = temp.path().join(name);
            std::fs::write(&path, &bytes).unwrap();
            let expected = match format {
                CanonicalAnimatedFormat::Gif => decode_gif_frames_from_bytes(&bytes).unwrap(),
                CanonicalAnimatedFormat::Apng => decode_apng_frames_from_bytes(&bytes).unwrap(),
                CanonicalAnimatedFormat::WebP => decode_webp_frames_from_bytes(&bytes).unwrap(),
            };
            for source in [
                CanonicalImageSource::File {
                    path: &path,
                    verified_bytes: None,
                },
                CanonicalImageSource::ArchiveEntry {
                    archive_path: &zip_path,
                    entry_name: name,
                },
                CanonicalImageSource::File {
                    path: &path,
                    verified_bytes: Some(&bytes),
                },
            ] {
                let heads = RefCell::new(Vec::new());
                let starts = Cell::new(0);
                let send_head = |head| {
                    heads.borrow_mut().push(head);
                    true
                };
                let on_start = |n| {
                    assert_eq!(n, 2);
                    assert_eq!(heads.borrow().len(), 1, "the head precedes Start");
                    starts.set(starts.get() + 1);
                };
                let source = resolve_canonical_source(source, None).unwrap();
                let completion = decode_canonical_resolved_streaming(
                    source,
                    CanonicalDecodeOptions::fullscreen(AnimationPolicy::FullFrames, RawStage::Full),
                    AnimationStreamCallbacks {
                        send_head: &send_head,
                        on_start: Some(&on_start),
                    },
                )
                .unwrap();
                let head = match completion {
                    CanonicalDecodeCompletion::AnimationStreamed {
                        format: decoded_format,
                        stats,
                    } => {
                        assert_ne!(format, CanonicalAnimatedFormat::Gif);
                        assert_eq!(decoded_format, format);
                        assert_eq!((stats.frames, stats.total_frames), (3, Some(3)));
                        assert_eq!(starts.get(), 1);
                        assert_eq!(heads.borrow().len(), 1);
                        heads.borrow_mut().pop().unwrap()
                    }
                    CanonicalDecodeCompletion::Image(CanonicalImageDecode::Animated {
                        frames,
                        stats,
                        ..
                    }) => {
                        assert_eq!(format, CanonicalAnimatedFormat::Gif);
                        assert!(heads.borrow().is_empty());
                        assert_eq!(starts.get(), 0);
                        assert_eq!(stats.total_frames, None);
                        FsLoadResult::from_animation_frames(frames, format, [1, 1], None)
                    }
                    _ => panic!("all six sources must remain animated"),
                };
                let FsLoadResult::AnimatedStream {
                    first_frame,
                    rx,
                    format: head_format,
                    ..
                } = head
                else {
                    panic!("expected animation head");
                };
                assert_eq!(head_format, format);
                assert_eq!(first_frame, expected[0]);
                assert!(matches!(rx.try_recv(), Ok(AnimationStreamMessage::Start)));
                for expected_frame in &expected[1..] {
                    let Ok(AnimationStreamMessage::Frame(ci, delay)) = rx.try_recv() else {
                        panic!("all remaining frames must follow Start in source order");
                    };
                    assert_eq!(&(ci, delay), expected_frame);
                }
                assert!(matches!(rx.try_recv(), Ok(AnimationStreamMessage::End)));
                assert!(matches!(
                    rx.try_recv(),
                    Err(std::sync::mpsc::TryRecvError::Disconnected)
                ));
            }
        }
    }

    #[test]
    fn anim_stream_1082_stage2_single_frame_inputs_keep_static_fallback() {
        let mut gif = Vec::new();
        image::codecs::gif::GifEncoder::new(&mut gif)
            .encode_frame(image::Frame::new(image::RgbaImage::from_pixel(
                1,
                1,
                image::Rgba([255, 0, 0, 255]),
            )))
            .unwrap();
        for (name, bytes) in [
            ("single.gif", gif),
            ("single.png", apng_fixture_bytes(1)),
            ("single.webp", static_webp_bytes([255, 0, 0, 255])),
        ] {
            let source = resolve_canonical_source(
                CanonicalImageSource::File {
                    path: Path::new(name),
                    verified_bytes: Some(&bytes),
                },
                None,
            )
            .unwrap();
            let completion = decode_canonical_resolved_streaming(
                source,
                CanonicalDecodeOptions::fullscreen(AnimationPolicy::FullFrames, RawStage::Full),
                AnimationStreamCallbacks {
                    send_head: &|_| panic!("one frame must not publish an animation head"),
                    on_start: Some(&|_| panic!("one frame must not publish Start")),
                },
            )
            .unwrap();
            assert!(
                matches!(
                    completion,
                    CanonicalDecodeCompletion::Image(CanonicalImageDecode::Static(_))
                ),
                "{name}"
            );
        }
    }

    #[test]
    fn archive_reader_interrupt_is_a_canonical_cancel() {
        let temp = tempfile::tempdir().unwrap();
        let zip_path = temp.path().join("book.zip");
        let png = png_bytes(2, 2);
        write_zip(&zip_path, &[("page.png", &png)]);
        let cancel = Arc::new(AtomicBool::new(true));

        let result = decode_canonical_image(
            CanonicalImageSource::ArchiveEntry {
                archive_path: &zip_path,
                entry_name: "page.png",
            },
            CanonicalDecodeOptions {
                susie_priority: true,
                avif_workload: crate::avif_decoder::Workload::Display,
                susie_cancel: None,
                cancel: Some(&cancel),
                animation_policy: AnimationPolicy::FullFrames,
                on_animation_confirmed: None,
                raw_stage: RawStage::Full,
                raw_runtime: None,
            },
        );

        assert!(matches!(
            result,
            Err(CanonicalDecodeError::Cancelled(
                CanonicalCancelStage::SourceRead
            ))
        ));
    }

    #[test]
    fn corrupt_archive_without_cancel_remains_a_source_read_error() {
        let temp = tempfile::tempdir().unwrap();
        let zip_path = temp.path().join("corrupt.zip");
        std::fs::write(&zip_path, b"not a zip archive").unwrap();
        let cancel = Arc::new(AtomicBool::new(false));

        let result = decode_canonical_image(
            CanonicalImageSource::ArchiveEntry {
                archive_path: &zip_path,
                entry_name: "page.png",
            },
            CanonicalDecodeOptions {
                susie_priority: true,
                avif_workload: crate::avif_decoder::Workload::Display,
                susie_cancel: None,
                cancel: Some(&cancel),
                animation_policy: AnimationPolicy::FullFrames,
                on_animation_confirmed: None,
                raw_stage: RawStage::Full,
                raw_runtime: None,
            },
        );

        assert!(matches!(
            result,
            Err(CanonicalDecodeError::SourceRead(error))
                if error.kind() == std::io::ErrorKind::InvalidData
        ));
    }

    #[test]
    fn gpu_raster_clamps_after_preserving_native_source_dims() {
        let source_width = CANONICAL_RASTER_MAX_LONG_EDGE + 1;
        let bytes = png_bytes(source_width, 2);
        let decoded = static_image(
            decode_canonical_image(
                CanonicalImageSource::File {
                    path: Path::new("wide.png"),
                    verified_bytes: Some(&bytes),
                },
                CanonicalDecodeOptions::fullscreen(AnimationPolicy::FullFrames, RawStage::Full),
            )
            .unwrap(),
        );

        // panorama tee receives this native, unclamped image.
        assert_eq!(decoded.image.dimensions(), (source_width, 2));
        let expected_image = crate::fast_resize::resize_dynamic_exact(
            &decoded.image,
            CANONICAL_RASTER_MAX_LONG_EDGE,
            2,
            crate::fast_resize::Quality::Bilinear,
        );
        let expected_pixels = dynamic_image_to_color_image(&expected_image);
        let raster = decoded.into_gpu_raster();

        assert_eq!(raster.source_dims, [source_width as usize, 2]);
        assert_eq!(raster.pixels.resolution(), expected_pixels.resolution());
        assert_eq!(raster.pixels.pixels(), expected_pixels.pixels());
    }

    #[test]
    fn gpu_raster_dimensions_preserves_the_rounded_8192_original_basis_without_pixels() {
        for (source, expected) in [
            ((20_000, 15_000), (8192, 6144)),
            ((20_001, 14_999), (8192, 6143)),
            ((14_999, 20_001), (6143, 8192)),
            ((8193, 1), (8192, 1)),
        ] {
            let dimensions =
                gpu_raster_dimensions(CanonicalPageDimensions::new(source.0, source.1));
            assert_eq!(dimensions.as_tuple(), expected, "source={source:?}");
        }
    }

    #[test]
    fn gpu_raster_dimensions_keeps_sizes_within_the_gpu_limit_unchanged() {
        for (width, height) in [(8192, 6143), (1, 8192), (701, 503), (1, 1)] {
            assert_eq!(
                gpu_raster_dimensions(CanonicalPageDimensions::new(width, height)).as_tuple(),
                (width, height),
            );
        }
    }

    #[derive(Clone, Copy)]
    enum BackendResult {
        Miss,
        Hit,
        Interrupted,
    }

    struct RecordingFallbacks {
        calls: Mutex<Vec<&'static str>>,
        avif: BackendResult,
        wic: BackendResult,
        susie: BackendResult,
    }

    impl RecordingFallbacks {
        fn avif_result(&self) -> Result<image::DynamicImage, crate::avif_decoder::Error> {
            match self.avif {
                BackendResult::Hit => Ok(Self::image()),
                BackendResult::Miss | BackendResult::Interrupted => {
                    Err(crate::avif_decoder::Error {
                        stage: crate::avif_decoder::Stage::Parse,
                        code: Some(2),
                        message: "fake parse failure".into(),
                    })
                }
            }
        }
        fn image() -> image::DynamicImage {
            image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
                2,
                1,
                image::Rgba([12, 34, 56, 255]),
            ))
        }

        fn calls(&self) -> Vec<&'static str> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl FallbackDecoder for RecordingFallbacks {
        fn avif_path(
            &self,
            _path: &Path,
            _workload: crate::avif_decoder::Workload,
        ) -> Result<image::DynamicImage, crate::avif_decoder::Error> {
            self.calls.lock().unwrap().push("avif_path");
            self.avif_result()
        }
        fn avif_bytes(
            &self,
            _bytes: &[u8],
            _workload: crate::avif_decoder::Workload,
        ) -> Result<image::DynamicImage, crate::avif_decoder::Error> {
            self.calls.lock().unwrap().push("avif_bytes");
            self.avif_result()
        }
        fn wic_path(&self, _path: &Path) -> Option<image::DynamicImage> {
            self.calls.lock().unwrap().push("wic_path");
            matches!(self.wic, BackendResult::Hit).then(Self::image)
        }

        fn wic_bytes(&self, _bytes: &[u8], _extension: &str) -> Option<image::DynamicImage> {
            self.calls.lock().unwrap().push("wic_bytes");
            matches!(self.wic, BackendResult::Hit).then(Self::image)
        }

        fn susie_path(
            &self,
            _path: &Path,
            _step: &crate::image_decode::SusieStep,
        ) -> std::io::Result<image::DynamicImage> {
            self.calls.lock().unwrap().push("susie_path");
            match self.susie {
                BackendResult::Hit => Ok(Self::image()),
                BackendResult::Miss => Err(std::io::Error::other("miss")),
                BackendResult::Interrupted => Err(std::io::ErrorKind::Interrupted.into()),
            }
        }

        fn susie_bytes(
            &self,
            _filename_hint: &str,
            _bytes: &[u8],
            _step: &crate::image_decode::SusieStep,
        ) -> std::io::Result<image::DynamicImage> {
            self.calls.lock().unwrap().push("susie_bytes");
            match self.susie {
                BackendResult::Hit => Ok(Self::image()),
                BackendResult::Miss => Err(std::io::Error::other("miss")),
                BackendResult::Interrupted => Err(std::io::ErrorKind::Interrupted.into()),
            }
        }
    }

    #[test]
    fn editor_canonical_chain_interrupted_susie() {
        let backend = RecordingFallbacks {
            calls: Mutex::new(Vec::new()),
            avif: BackendResult::Miss,
            wic: BackendResult::Miss,
            susie: BackendResult::Interrupted,
        };
        let result = decode_canonical_image_with_fallbacks(
            CanonicalImageSource::File {
                path: Path::new("page.psd"),
                verified_bytes: Some(b"invalid"),
            },
            CanonicalDecodeOptions::fullscreen(AnimationPolicy::FirstFrameOnly, RawStage::Full),
            &backend,
        );
        assert!(matches!(
            result,
            Err(CanonicalDecodeError::Cancelled(
                CanonicalCancelStage::SourceReadComplete
            ))
        ));
        assert_eq!(backend.calls(), ["wic_bytes", "susie_bytes"]);
    }
    #[test]
    fn avif_fake_order_and_applied_orientation_are_explicit() {
        let bytes = jpeg_with_orientation(6); // AVIF backend succeeds; EXIF must not rotate its 2x1 raster.
        for native_hit in [false, true] {
            for wic_hit in [false, true] {
                for use_bytes in [false, true] {
                    let fallbacks = RecordingFallbacks {
                        calls: Mutex::new(Vec::new()),
                        avif: if native_hit {
                            BackendResult::Hit
                        } else {
                            BackendResult::Miss
                        },
                        wic: if wic_hit {
                            BackendResult::Hit
                        } else {
                            BackendResult::Miss
                        },
                        susie: BackendResult::Hit,
                    };
                    let decoded = static_image(
                        decode_canonical_image_with_fallbacks(
                            CanonicalImageSource::File {
                                path: Path::new("page.AVIF"),
                                verified_bytes: use_bytes.then_some(&bytes),
                            },
                            CanonicalDecodeOptions::fullscreen(
                                AnimationPolicy::FirstFrameOnly,
                                RawStage::Full,
                            ),
                            &fallbacks,
                        )
                        .unwrap(),
                    );
                    let expected = match (native_hit, wic_hit, use_bytes) {
                        (true, _, true) => vec!["avif_bytes"],
                        (true, _, false) => vec!["avif_path"],
                        (false, true, true) => vec!["avif_bytes", "wic_bytes"],
                        (false, true, false) => vec!["avif_path", "wic_path"],
                        (false, false, true) => vec!["avif_bytes", "wic_bytes", "susie_bytes"],
                        (false, false, false) => vec!["avif_path", "wic_path", "susie_path"],
                    };
                    assert_eq!(fallbacks.calls(), expected);
                    assert_eq!(
                        decoded.source_dims,
                        if !native_hit && use_bytes {
                            [1, 2]
                        } else {
                            [2, 1]
                        }
                    );
                }
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn avif_invalid_fixtures_follow_wic_then_susie() {
        for name in ["truncated", "not_avif"] {
            let path = crate::avif_decoder::tests::fixture(name);
            let bytes = std::fs::read(&path).unwrap();
            assert!(
                crate::avif_decoder::decode_bytes(
                    &bytes,
                    crate::avif_decoder::Workload::Background
                )
                .is_err()
            );
            let fallbacks = RecordingFallbacks {
                calls: Mutex::new(Vec::new()),
                avif: BackendResult::Miss,
                wic: BackendResult::Miss,
                susie: BackendResult::Hit,
            };
            decode_canonical_image_with_fallbacks(
                CanonicalImageSource::File {
                    path: &path,
                    verified_bytes: Some(&bytes),
                },
                CanonicalDecodeOptions::fullscreen(AnimationPolicy::FirstFrameOnly, RawStage::Full),
                &fallbacks,
            )
            .unwrap();
            assert_eq!(
                fallbacks.calls(),
                vec!["avif_bytes", "wic_bytes", "susie_bytes"]
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn avif_file_bytes_and_zip_keep_irot_once() {
        let path = crate::avif_decoder::tests::fixture("quadrant_irot90cw");
        let bytes = std::fs::read(&path).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let zip = temp.path().join("avif.zip");
        write_zip(&zip, &[("page.AVIF", &bytes)]);
        for source in [
            CanonicalImageSource::File {
                path: &path,
                verified_bytes: None,
            },
            CanonicalImageSource::File {
                path: &path,
                verified_bytes: Some(&bytes),
            },
            CanonicalImageSource::ArchiveEntry {
                archive_path: &zip,
                entry_name: "page.AVIF",
            },
        ] {
            let decoded = static_image(
                decode_canonical_image(
                    source,
                    CanonicalDecodeOptions::fullscreen(AnimationPolicy::FullFrames, RawStage::Full),
                )
                .unwrap(),
            );
            assert_eq!(decoded.source_dims, [64, 64]);
            crate::avif_decoder::tests::assert_quadrants(&decoded.image, [2, 0, 3, 1]);
        }
    }

    #[test]
    fn byte_fallback_order_is_image_then_wic_then_susie() {
        let path = Path::new("invalid.pi");
        let invalid = b"not an image";
        let wic_hit = RecordingFallbacks {
            calls: Mutex::new(Vec::new()),
            avif: BackendResult::Miss,
            wic: BackendResult::Hit,
            susie: BackendResult::Hit,
        };
        let decoded = decode_canonical_image_with_fallbacks(
            CanonicalImageSource::File {
                path,
                verified_bytes: Some(invalid),
            },
            CanonicalDecodeOptions::fullscreen(AnimationPolicy::FullFrames, RawStage::Full),
            &wic_hit,
        )
        .unwrap();
        assert_eq!(static_image(decoded).source_dims, [2, 1]);
        assert_eq!(wic_hit.calls(), vec!["wic_bytes"]);

        let susie_hit = RecordingFallbacks {
            calls: Mutex::new(Vec::new()),
            avif: BackendResult::Miss,
            wic: BackendResult::Miss,
            susie: BackendResult::Hit,
        };
        let decoded = decode_canonical_image_with_fallbacks(
            CanonicalImageSource::File {
                path,
                verified_bytes: Some(invalid),
            },
            CanonicalDecodeOptions::fullscreen(AnimationPolicy::FullFrames, RawStage::Full),
            &susie_hit,
        )
        .unwrap();
        assert_eq!(static_image(decoded).source_dims, [2, 1]);
        assert_eq!(susie_hit.calls(), vec!["wic_bytes", "susie_bytes"]);
    }

    #[test]
    fn path_fallback_order_is_image_then_wic_then_susie() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("invalid.pi");
        std::fs::write(&path, b"not an image").unwrap();
        let fallbacks = RecordingFallbacks {
            calls: Mutex::new(Vec::new()),
            avif: BackendResult::Miss,
            wic: BackendResult::Miss,
            susie: BackendResult::Hit,
        };
        let decoded = decode_canonical_image_with_fallbacks(
            CanonicalImageSource::File {
                path: &path,
                verified_bytes: None,
            },
            CanonicalDecodeOptions::fullscreen(AnimationPolicy::FullFrames, RawStage::Full),
            &fallbacks,
        )
        .unwrap();

        assert_eq!(static_image(decoded).source_dims, [2, 1]);
        assert_eq!(fallbacks.calls(), vec!["wic_path", "susie_path"]);
    }

    #[test]
    fn primary_decode_success_never_calls_fallbacks() {
        let bytes = png_bytes(2, 2);
        let fallbacks = RecordingFallbacks {
            calls: Mutex::new(Vec::new()),
            avif: BackendResult::Miss,
            wic: BackendResult::Hit,
            susie: BackendResult::Hit,
        };
        let decoded = decode_canonical_image_with_fallbacks(
            CanonicalImageSource::File {
                path: Path::new("page.png"),
                verified_bytes: Some(&bytes),
            },
            CanonicalDecodeOptions::fullscreen(AnimationPolicy::FullFrames, RawStage::Full),
            &fallbacks,
        )
        .unwrap();

        assert_eq!(static_image(decoded).source_dims, [2, 2]);
        assert!(fallbacks.calls().is_empty());
    }

    #[test]
    fn failed_wic_and_susie_preserve_the_primary_decode_error() {
        let invalid = b"not an image";
        let fallbacks = RecordingFallbacks {
            calls: Mutex::new(Vec::new()),
            avif: BackendResult::Miss,
            wic: BackendResult::Miss,
            susie: BackendResult::Miss,
        };
        let result = decode_canonical_image_with_fallbacks(
            CanonicalImageSource::File {
                path: Path::new("invalid.pi"),
                verified_bytes: Some(invalid),
            },
            CanonicalDecodeOptions::fullscreen(AnimationPolicy::FullFrames, RawStage::Full),
            &fallbacks,
        );

        assert!(matches!(result, Err(CanonicalDecodeError::Decode(_))));
        assert_eq!(fallbacks.calls(), vec!["wic_bytes", "susie_bytes"]);
    }

    /// 連鎖が全部失敗したとき、失敗の内訳が読める文面で出る。
    ///
    /// image クレートの文面だけを見せると、未対応拡張子では
    /// 「拡張子が画像として認識されなかった」としか読めず、**WIC も Susie も試した
    /// あとの失敗なのに Susie に到達していないように見える**。実際にバックログ 2.21 は
    /// この文面から立てられた誤った見立てだった。
    #[test]
    fn a_failed_decode_says_that_wic_and_susie_were_tried_too() {
        let fallbacks = RecordingFallbacks {
            calls: Mutex::new(Vec::new()),
            avif: BackendResult::Miss,
            wic: BackendResult::Miss,
            susie: BackendResult::Miss,
        };
        let result = decode_canonical_image_with_fallbacks(
            CanonicalImageSource::File {
                path: Path::new("page.miv-unknown"),
                verified_bytes: Some(b"not an image"),
            },
            CanonicalDecodeOptions::fullscreen(AnimationPolicy::FullFrames, RawStage::Full),
            &fallbacks,
        );
        let Err(error) = result else {
            panic!("nothing can decode this");
        };

        let text = error.to_string();
        assert!(
            text.contains("WIC") && text.contains("Susie"),
            "the message must name the decoders that ran: {text}"
        );
        assert!(
            text.contains("miss"),
            "the Susie failure reason must survive: {text}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn wic_byte_pixels_match_lossless_png_when_available() {
        let bytes = png_bytes(3, 2);
        let expected = image::load_from_memory(&bytes).unwrap();
        let Some(actual) = SystemFallbackDecoder.wic_bytes(&bytes, "tiff") else {
            eprintln!("skipping WIC pixel comparison: decoder unavailable");
            return;
        };
        assert_same_image(&actual, &expected);
    }
}
