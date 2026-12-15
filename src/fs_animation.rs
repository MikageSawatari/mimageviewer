//! フルスクリーン表示用のアニメーション (GIF / APNG / WebP) デコードと
//! メインスレッドへ送るキャッシュエントリ型の定義。
//!
//! 通常の (静止画) フルスクリーン読み込みは `app.rs` の `start_fs_load` が直接行うが、
//! アニメーション画像については本モジュールの `decode_*_frames` で展開し、
//! 表示用の既知コマ数の入力は途中からストリームで送る。

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use crate::canonical_image_loader::CanonicalAnimatedFormat;

/// フルスクリーン読み込みスレッドからUIスレッドへ送るメッセージ。
///
/// デコードは時間がかかるので、本体より前に非終端メッセージが送られることがある:
/// 1. `DimsOnly`  (任意)  — ファイルヘッダから寸法だけ取り出して先行送信。
///    ホバーバーにサイズと⚠ダウンスケール警告を即座に出すためのヒント。
///    受信しても fs_pending からは抜かない (本デコードが続く)。
/// 2. `AnimationExpansionStarted` (任意) — worker が複数フレーム形式だと確認した時刻。
///    受信しても fs_pending からは抜かない (全フレーム展開が続く)。
/// 3. 本体 (`Static` / `AnimatedStream` / `Failed`) — 終端メッセージ。受信したら
///    fs_pending から該当エントリを削除する。
///
/// `DimsOnly` が送られずに `Static` がいきなり来るケースもある (PDF や
/// probe が失敗した場合など)。UI 側はそれも普通に扱えるよう、drain ループで
/// すべての受信メッセージを消化する。
pub enum FsLoadResult {
    RawSourceFailed {
        context: u64,
        generation: u64,
        request_id: u64,
        error: crate::raw::RawError,
    },
    /// Context and request validated RAW result; info is non-terminal.
    Raw {
        tag: crate::app::raw_page_store::RawResultTag,
        result: crate::app::raw_page_store::RawPageResult,
    },
    /// ヘッダ解析だけで取れた EXIF 後相当の表示向き寸法。終端ではない。
    DimsOnly { source_dims: [usize; 2] },
    /// GIF / APNG / Animated WebP と確認でき、全フレーム展開を始めた。終端ではない。
    AnimationExpansionStarted { started_at: std::time::Instant },
    /// 静止画（GIF・APNG・WebP の1フレーム目のみを含む）。
    /// `source_dims` はワーカーがデコードした直後・GPU 上限 clamp 前の寸法で、
    /// ホバーバーに原寸を表示したり「ダウンスケール表示中」警告を出すために使う。
    /// `ci.size` は clamp 後なので両者が一致しないとき = clamp が発動したケース。
    Static {
        ci: egui::ColorImage,
        source_dims: [usize; 2],
        animation: StaticAnimationState,
    },
    /// PDF metadata and pixels cross the same context/generation validation boundary.
    /// Pixel source coordinates remain raster-sized; fit uses the independent page box.
    StaticPdf {
        ci: egui::ColorImage,
        source_dims: [usize; 2],
        page_size_points: crate::pdf_loader::PdfPageSizePoints,
        content_type: crate::pdf_loader::PdfPageContentType,
    },
    /// 保持済み CPU ピクセルから再投入する静止画。
    ///
    /// PDF ラスタ保持キャッシュの hit では、大きい `ColorImage` を clone せずに
    /// `Arc` のまま UI スレッドの upload backlog へ渡す。
    StaticCached {
        pixels: std::sync::Arc<egui::ColorImage>,
        source_dims: [usize; 2],
    },
    /// 360 度パノラマ用 (Phase 2a、SettleReady or SettleApproved 経路、
    /// docs/panorama-360-view-plan.md §4.6.0)。
    ///
    /// 通常の `Static` と同じ ColorImage を持ちつつ、フル解像度 RGBA を追加で運ぶ。
    /// ワーカーは同じ DynamicImage から tee で両方を生成する (二重デコード回避)。
    /// `high_res` は `App::pano_high_res_source` に格納される。
    StaticPanorama {
        ci: egui::ColorImage,
        source_dims: [usize; 2],
        high_res: crate::panorama::HighResSource,
    },
    /// 第1フレームと、残りのフレームを順に受け取るストリームの頭。
    AnimatedStream {
        first_frame: (egui::ColorImage, f64),
        rx: Receiver<AnimationStreamMessage>,
        format: CanonicalAnimatedFormat,
        source_dims: [usize; 2],
        total_frames: Option<u32>,
    },
    /// デコードに失敗した (fs_cache に Failed エントリを記録して
    /// 「読込中...」状態のまま固まらないようにする)
    Failed,
}

impl FsLoadResult {
    /// Unknown frame counts decode fully before handoff, then upload incrementally.
    pub(crate) fn from_animation_frames(
        frames: Vec<(egui::ColorImage, f64)>,
        format: CanonicalAnimatedFormat,
        source_dims: [usize; 2],
        total_frames: Option<u32>,
    ) -> Self {
        let mut frames = frames.into_iter();
        let first_frame = frames.next().expect("animated decoder supplies frames");
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(AnimationStreamMessage::Start).unwrap();
        for (ci, delay) in frames {
            tx.send(AnimationStreamMessage::Frame(ci, delay)).unwrap();
        }
        tx.send(AnimationStreamMessage::End).unwrap();
        Self::AnimatedStream {
            first_frame,
            rx,
            format,
            source_dims,
            total_frames,
        }
    }
}

#[derive(Debug)]
pub enum AnimationStreamMessage {
    Frame(egui::ColorImage, f64),
    Start,
    End,
    Failed,
}

/// The cache entry owns every unfinished resource, including cancellation.
pub(crate) struct AnimationStream {
    pub rx: Receiver<AnimationStreamMessage>,
    pub ticket: crate::fs_page_load_scheduler::FsPageLoadTicket,
    pub format: CanonicalAnimatedFormat,
    pub playable: bool,
    pub total_frames: Option<u32>,
    pub expansion_started_at: Option<Instant>,
    pub head_created_at: Instant,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AnimationStreamPoll {
    None,
    Started,
    Frame,
    Completed { frames: usize, elapsed: Duration },
    Failed,
}

/// フルスクリーンキャッシュエントリ。
pub enum AnimationPlayback {
    Playing { next_frame_at: f64 },
    Paused,
}

/// Static cache entry が通常静止画か、先読みされたアニメ第1フレームかを表す。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StaticAnimationState {
    Still,
    FirstFrameOnly(crate::canonical_image_loader::CanonicalAnimatedFormat),
    /// 全フレーム昇格に失敗した。第1フレームを保持し、自動再試行はしない。
    PromotionFailed(crate::canonical_image_loader::CanonicalAnimatedFormat),
}

pub(crate) enum FsCacheEntry {
    RawPreview {
        preview: Option<RawPreviewTexture>,
        developed_dims: [usize; 2],
        load_seq: u64,
    },
    /// 静止画。GPU テクスチャと CPU 側ピクセルデータ（分析パネル用）を保持する。
    Static {
        pdf_metadata: Option<crate::app::PdfPageMetadataSnapshot>,
        /// Failed enhancement belongs to these retained pixels, not a retry timer or global table.
        pdf_rerender_failures: Vec<crate::app::PdfRerenderIdentity>,
        tex: egui::TextureHandle,
        pixels: std::sync::Arc<egui::ColorImage>,
        /// GPU 上限 clamp 前の原寸 (幅, 高さ)。`pixels.size` と一致しないとき
        /// ダウンスケール表示中を意味する。派生キャッシュ (AI 結果・補正結果・
        /// 消しゴム結果) では `None` でよい。
        source_dims: Option<[usize; 2]>,
        /// このエントリを生成したロードの `input_seq`。perf 相関用。
        /// `fs.paint` で `fs.ready` と同じ seq を使うために保持する。
        /// 計装無効時や内部起因のエントリは 0。
        load_seq: u64,
        animation: StaticAnimationState,
    },
    Animated {
        frames: Vec<(egui::TextureHandle, f64)>, // (texture, delay_secs)
        frame_pixels: Vec<std::sync::Arc<egui::ColorImage>>,
        current_frame: usize,
        playback: AnimationPlayback,
        stream: Option<AnimationStream>,
        source_dims: Option<[usize; 2]>,
        /// Static と同じく perf 相関用の load_seq。
        load_seq: u64,
    },
    /// デコード失敗。UI は「読込失敗」表示を出す。
    Failed,
    /// 動画ファイル (MP4/MKV/MOV/AVI/WMV/MPG/MPEG)。
    /// `VideoPlayer` がデコーダワーカー・音声出力・AV クロックを所有する。
    /// drop 時にすべてのスレッドが停止する。テクスチャは VideoPlayer 内部で
    /// in-place 更新されるので、Static のように外側で持たない。
    Video {
        player: Box<crate::video::VideoPlayer>,
        load_seq: u64,
    },
}

pub struct RawPreviewTexture {
    pub tex: egui::TextureHandle,
    pub pixels: std::sync::Arc<egui::ColorImage>,
}

impl FsCacheEntry {
    /// Cancel unfinished work while retaining exactly the existing first-frame pixels.
    pub fn demote_animation_stream(&mut self, failed: bool) -> bool {
        let Self::Animated {
            frames,
            frame_pixels,
            stream: Some(stream),
            source_dims,
            load_seq,
            ..
        } = self
        else {
            return false;
        };
        let tex = frames
            .first()
            .expect("stream has its first texture")
            .0
            .clone();
        let pixels = Arc::clone(frame_pixels.first().expect("stream has first pixels"));
        let animation = if failed {
            StaticAnimationState::PromotionFailed(stream.format)
        } else {
            StaticAnimationState::FirstFrameOnly(stream.format)
        };
        *self = Self::Static {
            pdf_metadata: None,
            pdf_rerender_failures: Vec::new(),
            tex,
            pixels,
            source_dims: *source_dims,
            load_seq: *load_seq,
            animation,
        };
        true
    }

    /// Consume one message per background service pass, never one per draw call.
    pub fn poll_animation_stream(
        &mut self,
        ctx: &egui::Context,
        key: usize,
        now: f64,
    ) -> AnimationStreamPoll {
        let Self::Animated {
            frames,
            frame_pixels,
            playback,
            stream,
            ..
        } = self
        else {
            return AnimationStreamPoll::None;
        };
        let Some(active) = stream.as_mut() else {
            return AnimationStreamPoll::None;
        };
        match active.rx.try_recv() {
            Ok(AnimationStreamMessage::Frame(ci, delay)) => {
                let pixels = Arc::new(ci);
                let tex = ctx.load_texture(
                    format!("fs_{key}_f{}", frames.len()),
                    Arc::clone(&pixels),
                    egui::TextureOptions::LINEAR,
                );
                frames.push((tex, delay));
                frame_pixels.push(pixels);
                AnimationStreamPoll::Frame
            }
            Ok(AnimationStreamMessage::Start) => {
                if !active.playable {
                    active.playable = true;
                    if let AnimationPlayback::Playing { next_frame_at } = playback {
                        *next_frame_at = now + frames[0].1.max(0.02);
                    }
                }
                AnimationStreamPoll::Started
            }
            Ok(AnimationStreamMessage::End) => {
                if !active.playable
                    && let AnimationPlayback::Playing { next_frame_at } = playback
                {
                    *next_frame_at = now + frames[0].1.max(0.02);
                }
                let elapsed = active.head_created_at.elapsed();
                active.ticket.disarm();
                *stream = None;
                AnimationStreamPoll::Completed {
                    frames: frames.len(),
                    elapsed,
                }
            }
            Ok(AnimationStreamMessage::Failed) | Err(TryRecvError::Disconnected) => {
                self.demote_animation_stream(true);
                AnimationStreamPoll::Failed
            }
            Err(TryRecvError::Empty) => AnimationStreamPoll::None,
        }
    }

    pub fn is_animation_source(&self) -> bool {
        matches!(self, Self::Animated { .. })
            || matches!(
                self,
                Self::Static {
                    animation: StaticAnimationState::FirstFrameOnly(_),
                    ..
                }
            )
    }

    pub fn animation_needs_promotion(
        &self,
    ) -> Option<crate::canonical_image_loader::CanonicalAnimatedFormat> {
        match self {
            Self::Static {
                animation: StaticAnimationState::FirstFrameOnly(format),
                ..
            } => Some(*format),
            _ => None,
        }
    }

    pub fn mark_animation_promotion_failed(&mut self) {
        if let Self::Static { animation, .. } = self
            && let StaticAnimationState::FirstFrameOnly(format) = *animation
        {
            *animation = StaticAnimationState::PromotionFailed(format);
        }
    }

    pub fn pause_animation(&mut self) -> bool {
        match self {
            FsCacheEntry::Animated { playback, .. }
                if matches!(playback, AnimationPlayback::Playing { .. }) =>
            {
                *playback = AnimationPlayback::Paused;
                true
            }
            _ => false,
        }
    }

    pub fn toggle_animation(&mut self, now: f64) -> bool {
        let FsCacheEntry::Animated {
            frames,
            current_frame,
            playback,
            ..
        } = self
        else {
            return false;
        };
        *playback = match playback {
            AnimationPlayback::Playing { .. } => AnimationPlayback::Paused,
            AnimationPlayback::Paused => AnimationPlayback::Playing {
                next_frame_at: now
                    + frames
                        .get(*current_frame)
                        .map(|(_, delay)| delay.max(0.02))
                        .unwrap_or(0.1),
            },
        };
        true
    }

    /// perf 相関用。Static / Animated / Video なら load_seq、Failed は 0。
    pub fn load_seq(&self) -> u64 {
        match self {
            FsCacheEntry::Static { load_seq, .. }
            | FsCacheEntry::RawPreview { load_seq, .. }
            | FsCacheEntry::Animated { load_seq, .. }
            | FsCacheEntry::Video { load_seq, .. } => *load_seq,
            FsCacheEntry::Failed => 0,
        }
    }
}

impl Drop for FsCacheEntry {
    fn drop(&mut self) {
        // Video エントリは drop 前に明示 shutdown して cpal stream / pump を即停止。
        // フィールド drop 順任せだと数百 ms 前動画の音声が hardware buffer から流れ続ける。
        if let FsCacheEntry::Video { player, .. } = self {
            player.shutdown();
        }
    }
}

/// 単一フレームを GPU テクスチャ上限 (`MAX_TEXTURE_DIM`) 以下に縮める。
/// 上限内ならそのまま返す。巨大 animated GIF/APNG が `ctx.load_texture` で
/// panic しないようにするための安全網。
fn clamp_rgba_frame_for_gpu(buf: image::RgbaImage) -> image::RgbaImage {
    let limit = crate::app::MAX_TEXTURE_DIM as u32;
    let (w, h) = buf.dimensions();
    let (new_w, new_h) = clamped_rgba_frame_dims(w, h, limit);
    if (new_w, new_h) == (w, h) {
        return buf;
    }
    crate::fast_resize::resize_rgba8_exact(
        &buf,
        new_w,
        new_h,
        crate::fast_resize::Quality::Bilinear,
    )
}

fn clamped_rgba_frame_dims(w: u32, h: u32, limit: u32) -> (u32, u32) {
    if w <= limit && h <= limit {
        return (w, h);
    }
    let scale = limit as f64 / w.max(h) as f64;
    let new_w = ((w as f64 * scale).round() as u32).max(1);
    let new_h = ((h as f64 * scale).round() as u32).max(1);
    (new_w, new_h)
}

fn frame_delay_secs(format: &str, delay: image::Delay) -> f64 {
    let (numer, denom) = delay.numer_denom_ms();
    let delay = if denom > 0 {
        numer as f64 / denom as f64 / 1000.0
    } else {
        crate::logger::log(format!(
            "{format} animation frame denom=0, using 0.1s default"
        ));
        0.1
    };
    delay.max(0.02)
}

fn rgba_frame_to_color_image(buf: image::RgbaImage) -> egui::ColorImage {
    let buf = clamp_rgba_frame_for_gpu(buf);
    let (w, h) = buf.dimensions();
    egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], buf.as_raw())
}

/// §1.1082 の計測用。デコードの区間の時間 (perf の `fs.decode_end` に出す)。
#[derive(Debug, Default)]
pub struct AnimationDecodeStats {
    pub frames: usize,
    pub first_frame_at: Option<Instant>,
    pub second_frame_at: Option<Instant>,
    pub decode_iter: Duration,
    pub convert: Duration,
    pub source_dims: Option<[u32; 2]>,
    pub frame_dims: Option<[usize; 2]>,
    pub total_frames: Option<u32>,
}

pub(crate) struct AnimationUploadStats {
    pub clone: Duration,
    pub load_texture: Duration,
    pub frames: usize,
    pub w: usize,
    pub h: usize,
    pub bytes: u64,
}

pub(crate) struct LoadedAnimationTextures {
    pub textures: Vec<(egui::TextureHandle, f64)>,
    pub frame_pixels: Vec<Arc<egui::ColorImage>>,
    pub stats: AnimationUploadStats,
}

/// Register all frames with egui in the same order as the fullscreen upload path.
pub(crate) fn load_animation_textures(
    ctx: &egui::Context,
    key: usize,
    frames: Vec<(egui::ColorImage, f64)>,
) -> LoadedAnimationTextures {
    let [w, h] = frames.first().map(|(ci, _)| ci.size).unwrap_or([0, 0]);
    let mut stats = AnimationUploadStats {
        clone: Duration::ZERO,
        load_texture: Duration::ZERO,
        frames: frames.len(),
        w,
        h,
        bytes: 0,
    };
    let mut frame_pixels = Vec::with_capacity(frames.len());
    let textures = frames
        .into_iter()
        .enumerate()
        .map(|(fi, (ci, delay))| {
            stats.bytes += (ci.size[0] as u64) * (ci.size[1] as u64) * 4;
            let pixels = Arc::new(ci);
            let load_t0 = Instant::now();
            let handle = ctx.load_texture(
                format!("fs_{key}_f{fi}"),
                Arc::clone(&pixels),
                egui::TextureOptions::LINEAR,
            );
            stats.load_texture += load_t0.elapsed();
            frame_pixels.push(pixels);
            (handle, delay)
        })
        .collect();
    LoadedAnimationTextures {
        textures,
        frame_pixels,
        stats,
    }
}

pub(crate) enum AnimationDecodeResult {
    Frames {
        frames: Vec<(egui::ColorImage, f64)>,
        stats: AnimationDecodeStats,
    },
    Streamed {
        stats: AnimationDecodeStats,
    },
    NotAnimatedOrFailed,
    Cancelled,
}

impl AnimationDecodeResult {
    fn into_option(self) -> Option<Vec<(egui::ColorImage, f64)>> {
        match self {
            Self::Frames { frames, .. } => Some(frames),
            Self::Streamed { .. } | Self::NotAnimatedOrFailed | Self::Cancelled => None,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum AnimationFrameTarget<'a> {
    Collect,
    Stream(AnimationStreamCallbacks<'a>),
}

#[derive(Clone, Copy)]
pub(crate) struct AnimationStreamCallbacks<'a> {
    pub send_head: &'a dyn Fn(FsLoadResult) -> bool,
    pub on_start: Option<&'a dyn Fn(usize)>,
}

/// Test both ends of the unread frame range using only its minimum delay.
fn animation_stream_can_start(n: usize, total: u32, delay_sum: f64, mean_decode_secs: f64) -> bool {
    if n >= total as usize {
        return true;
    }
    if n < 2 {
        return false;
    }
    let remaining = total as usize - n;
    let decode_with_margin = mean_decode_secs * 1.25;
    decode_with_margin <= delay_sum
        && remaining as f64 * decode_with_margin <= delay_sum + (remaining - 1) as f64 * 0.02
}

enum AnimationStreamStart {
    Waiting,
    Started,
}

enum AnimationFrameOutput {
    Buffered(Vec<(egui::ColorImage, f64)>),
    Streaming {
        tx: std::sync::mpsc::Sender<AnimationStreamMessage>,
        start: AnimationStreamStart,
    },
}

fn decode_animation_frames<I>(
    mut it: I,
    format: CanonicalAnimatedFormat,
    total_frames: Option<u32>,
    cancel: Option<&AtomicBool>,
    on_second_frame: Option<&dyn Fn()>,
    target: AnimationFrameTarget<'_>,
) -> AnimationDecodeResult
where
    I: Iterator<Item = image::ImageResult<image::Frame>>,
{
    let format_name = match format {
        CanonicalAnimatedFormat::Gif => "GIF",
        CanonicalAnimatedFormat::Apng => "APNG",
        CanonicalAnimatedFormat::WebP => "WebP",
    };
    let mut output = AnimationFrameOutput::Buffered(Vec::new());
    let mut stats = AnimationDecodeStats {
        total_frames,
        ..Default::default()
    };
    let mut confirmation = Some(AnimationConfirmedCallback(on_second_frame));
    let mut delay_sum = 0.0;
    let mut subsequent_decode = Duration::ZERO;
    loop {
        let decode_t0 = Instant::now();
        let Some(frame) = it.next() else { break };
        let decode_duration = decode_t0.elapsed();
        stats.decode_iter += decode_duration;
        if animation_cancelled(cancel) {
            return AnimationDecodeResult::Cancelled;
        }
        let Ok(frame) = frame else {
            return match output {
                AnimationFrameOutput::Buffered(_) => AnimationDecodeResult::NotAnimatedOrFailed,
                AnimationFrameOutput::Streaming { tx, .. } => {
                    if tx.send(AnimationStreamMessage::Failed).is_err() {
                        AnimationDecodeResult::Cancelled
                    } else {
                        AnimationDecodeResult::Streamed { stats }
                    }
                }
            };
        };
        if animation_cancelled(cancel) {
            return AnimationDecodeResult::Cancelled;
        }
        let delay = frame_delay_secs(format_name, frame.delay());
        let buf = frame.into_buffer();
        if stats.frames == 0 {
            stats.source_dims = Some([buf.width(), buf.height()]);
        }
        let convert_t0 = Instant::now();
        let ci = rgba_frame_to_color_image(buf);
        let convert_duration = convert_t0.elapsed();
        stats.convert += convert_duration;
        if stats.frames == 0 {
            stats.frame_dims = Some(ci.size);
        } else {
            // Exclude first-frame setup, header probes, notifications and channel sends.
            subsequent_decode += decode_duration + convert_duration;
        }
        stats.frames += 1;
        delay_sum += delay.max(0.02);
        match stats.frames {
            1 => stats.first_frame_at = Some(Instant::now()),
            2 => {
                stats.second_frame_at = Some(Instant::now());
                confirmation.take().unwrap().notify();
            }
            _ => {}
        }
        match &mut output {
            AnimationFrameOutput::Buffered(frames) => frames.push((ci, delay)),
            AnimationFrameOutput::Streaming { tx, .. } => {
                if tx.send(AnimationStreamMessage::Frame(ci, delay)).is_err() {
                    return AnimationDecodeResult::Cancelled;
                }
            }
        }
        if stats.frames == 2
            && total_frames.is_some_and(|total| total > 1)
            && let AnimationFrameTarget::Stream(callbacks) = target
        {
            let AnimationFrameOutput::Buffered(frames) = output else {
                unreachable!("stream head is sent only at the second frame");
            };
            let mut frames = frames.into_iter();
            let first_frame = frames.next().unwrap();
            let second_frame = frames.next().unwrap();
            let (tx, rx) = std::sync::mpsc::channel();
            let source_dims = stats.source_dims.unwrap().map(|dim| dim as usize);
            if !(callbacks.send_head)(FsLoadResult::AnimatedStream {
                first_frame,
                rx,
                format,
                source_dims,
                total_frames,
            }) || tx
                .send(AnimationStreamMessage::Frame(
                    second_frame.0,
                    second_frame.1,
                ))
                .is_err()
            {
                return AnimationDecodeResult::Cancelled;
            }
            output = AnimationFrameOutput::Streaming {
                tx,
                start: AnimationStreamStart::Waiting,
            };
        }
        if let AnimationFrameOutput::Streaming { tx, start } = &mut output
            && matches!(start, AnimationStreamStart::Waiting)
            && animation_stream_can_start(
                stats.frames,
                total_frames.unwrap(),
                delay_sum,
                subsequent_decode.as_secs_f64() / (stats.frames - 1) as f64,
            )
        {
            if tx.send(AnimationStreamMessage::Start).is_err() {
                return AnimationDecodeResult::Cancelled;
            }
            *start = AnimationStreamStart::Started;
            if let AnimationFrameTarget::Stream(callbacks) = target
                && let Some(on_start) = callbacks.on_start
            {
                on_start(stats.frames);
            }
        }
    }
    match output {
        AnimationFrameOutput::Buffered(frames) if frames.len() > 1 => {
            AnimationDecodeResult::Frames { frames, stats }
        }
        AnimationFrameOutput::Buffered(_) => AnimationDecodeResult::NotAnimatedOrFailed,
        AnimationFrameOutput::Streaming { tx, .. } => {
            if tx.send(AnimationStreamMessage::End).is_err() {
                AnimationDecodeResult::Cancelled
            } else {
                AnimationDecodeResult::Streamed { stats }
            }
        }
    }
}

fn animation_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed))
}

/// `notify` が callback を消費することで、1 decode からの確認通知を高々 1 回にする。
struct AnimationConfirmedCallback<'a>(Option<&'a dyn Fn()>);

impl AnimationConfirmedCallback<'_> {
    fn notify(self) {
        if let Some(callback) = self.0 {
            callback();
        }
    }
}

/// GIF をデコードしてアニメーションフレーム列を返す。
/// 静止画（1フレーム）や失敗時は None を返す。
pub fn decode_gif_frames(path: &Path) -> Option<Vec<(egui::ColorImage, f64)>> {
    decode_gif_frames_cancellable(path, None, None).into_option()
}

pub(crate) fn decode_gif_frames_cancellable(
    path: &Path,
    cancel: Option<&AtomicBool>,
    on_animation_confirmed: Option<&dyn Fn()>,
) -> AnimationDecodeResult {
    decode_gif_frames_cancellable_to(
        path,
        cancel,
        on_animation_confirmed,
        AnimationFrameTarget::Collect,
    )
}

pub(crate) fn decode_gif_frames_cancellable_to(
    path: &Path,
    cancel: Option<&AtomicBool>,
    on_animation_confirmed: Option<&dyn Fn()>,
    target: AnimationFrameTarget<'_>,
) -> AnimationDecodeResult {
    let Ok(file) = std::fs::File::open(path) else {
        return AnimationDecodeResult::NotAnimatedOrFailed;
    };
    let reader = std::io::BufReader::new(file);
    decode_gif_frames_from_reader(reader, cancel, on_animation_confirmed, target)
}

pub fn decode_gif_frames_from_bytes(bytes: &[u8]) -> Option<Vec<(egui::ColorImage, f64)>> {
    decode_gif_frames_from_bytes_cancellable(bytes, None, None).into_option()
}

pub(crate) fn decode_gif_frames_from_bytes_cancellable(
    bytes: &[u8],
    cancel: Option<&AtomicBool>,
    on_animation_confirmed: Option<&dyn Fn()>,
) -> AnimationDecodeResult {
    decode_gif_frames_from_bytes_cancellable_to(
        bytes,
        cancel,
        on_animation_confirmed,
        AnimationFrameTarget::Collect,
    )
}

pub(crate) fn decode_gif_frames_from_bytes_cancellable_to(
    bytes: &[u8],
    cancel: Option<&AtomicBool>,
    on_animation_confirmed: Option<&dyn Fn()>,
    target: AnimationFrameTarget<'_>,
) -> AnimationDecodeResult {
    decode_gif_frames_from_reader(
        std::io::Cursor::new(bytes),
        cancel,
        on_animation_confirmed,
        target,
    )
}

fn decode_gif_frames_from_reader<R>(
    reader: R,
    cancel: Option<&AtomicBool>,
    on_animation_confirmed: Option<&dyn Fn()>,
    target: AnimationFrameTarget<'_>,
) -> AnimationDecodeResult
where
    R: std::io::BufRead + std::io::Seek,
{
    use image::AnimationDecoder;
    use image::codecs::gif::GifDecoder;

    let Ok(decoder) = GifDecoder::new(reader) else {
        return AnimationDecodeResult::NotAnimatedOrFailed;
    };
    decode_animation_frames(
        decoder.into_frames(),
        CanonicalAnimatedFormat::Gif,
        None,
        cancel,
        on_animation_confirmed,
        target,
    )
}

/// APNG をデコードしてアニメーションフレーム列を返す。
/// 静止画（1フレーム）・非 APNG・失敗時は None を返す。
pub fn decode_apng_frames(path: &Path) -> Option<Vec<(egui::ColorImage, f64)>> {
    decode_apng_frames_cancellable(path, None, None).into_option()
}

pub(crate) fn decode_apng_frames_cancellable(
    path: &Path,
    cancel: Option<&AtomicBool>,
    on_animation_confirmed: Option<&dyn Fn()>,
) -> AnimationDecodeResult {
    decode_apng_frames_cancellable_to(
        path,
        cancel,
        on_animation_confirmed,
        AnimationFrameTarget::Collect,
    )
}

pub(crate) fn decode_apng_frames_cancellable_to(
    path: &Path,
    cancel: Option<&AtomicBool>,
    on_animation_confirmed: Option<&dyn Fn()>,
    target: AnimationFrameTarget<'_>,
) -> AnimationDecodeResult {
    let Ok(file) = std::fs::File::open(path) else {
        return AnimationDecodeResult::NotAnimatedOrFailed;
    };
    let reader = std::io::BufReader::new(file);
    decode_apng_frames_from_reader(reader, cancel, on_animation_confirmed, target)
}

pub fn decode_apng_frames_from_bytes(bytes: &[u8]) -> Option<Vec<(egui::ColorImage, f64)>> {
    decode_apng_frames_from_bytes_cancellable(bytes, None, None).into_option()
}

pub(crate) fn decode_apng_frames_from_bytes_cancellable(
    bytes: &[u8],
    cancel: Option<&AtomicBool>,
    on_animation_confirmed: Option<&dyn Fn()>,
) -> AnimationDecodeResult {
    decode_apng_frames_from_bytes_cancellable_to(
        bytes,
        cancel,
        on_animation_confirmed,
        AnimationFrameTarget::Collect,
    )
}

pub(crate) fn decode_apng_frames_from_bytes_cancellable_to(
    bytes: &[u8],
    cancel: Option<&AtomicBool>,
    on_animation_confirmed: Option<&dyn Fn()>,
    target: AnimationFrameTarget<'_>,
) -> AnimationDecodeResult {
    decode_apng_frames_from_reader(
        std::io::Cursor::new(bytes),
        cancel,
        on_animation_confirmed,
        target,
    )
}

fn decode_apng_frames_from_reader<R>(
    mut reader: R,
    cancel: Option<&AtomicBool>,
    on_animation_confirmed: Option<&dyn Fn()>,
    target: AnimationFrameTarget<'_>,
) -> AnimationDecodeResult
where
    R: std::io::BufRead + std::io::Seek,
{
    use image::AnimationDecoder;
    use image::codecs::png::PngDecoder;

    let total_frames = apng_total_frames(&mut reader);
    let Ok(decoder) = PngDecoder::new(reader) else {
        return AnimationDecodeResult::NotAnimatedOrFailed;
    };
    if !matches!(decoder.is_apng(), Ok(true)) {
        return AnimationDecodeResult::NotAnimatedOrFailed;
    }
    AnimationConfirmedCallback(on_animation_confirmed).notify();
    let Ok(decoder) = decoder.apng() else {
        return AnimationDecodeResult::NotAnimatedOrFailed;
    };
    decode_animation_frames(
        decoder.into_frames(),
        CanonicalAnimatedFormat::Apng,
        total_frames,
        cancel,
        None,
        target,
    )
}

/// Animated WebP をデコードしてアニメーションフレーム列を返す。
/// 静止画（1フレーム）・失敗時は None を返す。
pub fn decode_webp_frames(path: &Path) -> Option<Vec<(egui::ColorImage, f64)>> {
    decode_webp_frames_cancellable(path, None, None).into_option()
}

pub(crate) fn decode_webp_frames_cancellable(
    path: &Path,
    cancel: Option<&AtomicBool>,
    on_animation_confirmed: Option<&dyn Fn()>,
) -> AnimationDecodeResult {
    decode_webp_frames_cancellable_to(
        path,
        cancel,
        on_animation_confirmed,
        AnimationFrameTarget::Collect,
    )
}

pub(crate) fn decode_webp_frames_cancellable_to(
    path: &Path,
    cancel: Option<&AtomicBool>,
    on_animation_confirmed: Option<&dyn Fn()>,
    target: AnimationFrameTarget<'_>,
) -> AnimationDecodeResult {
    let Ok(file) = std::fs::File::open(path) else {
        return AnimationDecodeResult::NotAnimatedOrFailed;
    };
    let reader = std::io::BufReader::new(file);
    decode_webp_frames_from_reader(reader, cancel, on_animation_confirmed, target)
}

/// ZIP 内 WebP など、実ファイルパスを持たない入力用。
pub fn decode_webp_frames_from_bytes(bytes: &[u8]) -> Option<Vec<(egui::ColorImage, f64)>> {
    decode_webp_frames_from_bytes_cancellable(bytes, None, None).into_option()
}

pub(crate) fn decode_webp_frames_from_bytes_cancellable(
    bytes: &[u8],
    cancel: Option<&AtomicBool>,
    on_animation_confirmed: Option<&dyn Fn()>,
) -> AnimationDecodeResult {
    decode_webp_frames_from_bytes_cancellable_to(
        bytes,
        cancel,
        on_animation_confirmed,
        AnimationFrameTarget::Collect,
    )
}

pub(crate) fn decode_webp_frames_from_bytes_cancellable_to(
    bytes: &[u8],
    cancel: Option<&AtomicBool>,
    on_animation_confirmed: Option<&dyn Fn()>,
    target: AnimationFrameTarget<'_>,
) -> AnimationDecodeResult {
    decode_webp_frames_from_reader(
        std::io::Cursor::new(bytes),
        cancel,
        on_animation_confirmed,
        target,
    )
}

fn decode_webp_frames_from_reader<R>(
    mut reader: R,
    cancel: Option<&AtomicBool>,
    on_animation_confirmed: Option<&dyn Fn()>,
    target: AnimationFrameTarget<'_>,
) -> AnimationDecodeResult
where
    R: std::io::BufRead + std::io::Seek,
{
    use image::AnimationDecoder;
    use image::codecs::webp::WebPDecoder;

    let background = webp_animation_background_rgba(&mut reader).unwrap_or([0, 0, 0, 0]);
    let total_frames = webp_total_frames(&mut reader);
    let Ok(mut decoder) = WebPDecoder::new(reader) else {
        return AnimationDecodeResult::NotAnimatedOrFailed;
    };
    if !decoder.has_animation() {
        return AnimationDecodeResult::NotAnimatedOrFailed;
    }
    AnimationConfirmedCallback(on_animation_confirmed).notify();
    if decoder
        .set_background_color(image::Rgba(background))
        .is_err()
    {
        return AnimationDecodeResult::NotAnimatedOrFailed;
    }
    decode_animation_frames(
        decoder.into_frames(),
        CanonicalAnimatedFormat::WebP,
        total_frames,
        cancel,
        None,
        target,
    )
}

/// Read metadata from the same input, then return it to the animation decoder.
fn webp_total_frames<R>(reader: &mut R) -> Option<u32>
where
    R: std::io::BufRead + std::io::Seek,
{
    let origin = reader.stream_position().ok()?;
    let count = image_webp::WebPDecoder::new(&mut *reader)
        .ok()
        .map(|decoder| decoder.num_frames());
    reader.seek(std::io::SeekFrom::Start(origin)).ok()?;
    count.filter(|count| *count > 0)
}

fn apng_total_frames<R>(reader: &mut R) -> Option<u32>
where
    R: std::io::BufRead + std::io::Seek,
{
    let origin = reader.stream_position().ok()?;
    // read_info reads through the first IDAT header, without decoding any pixels.
    let count = png::Decoder::new(&mut *reader)
        .read_info()
        .ok()
        .and_then(|decoder| {
            decoder
                .info()
                .animation_control()
                .map(|control| control.num_frames)
        });
    reader.seek(std::io::SeekFrom::Start(origin)).ok()?;
    count.filter(|count| *count > 0)
}

fn webp_animation_background_rgba<R>(reader: &mut R) -> Option<[u8; 4]>
where
    R: std::io::Read + std::io::Seek,
{
    let origin = reader.stream_position().ok()?;
    let parsed = (|| {
        reader.seek(std::io::SeekFrom::Start(origin)).ok()?;

        let mut header = [0u8; 12];
        reader.read_exact(&mut header).ok()?;
        if &header[0..4] != b"RIFF" || &header[8..12] != b"WEBP" {
            return None;
        }
        let riff_size = u32::from_le_bytes(header[4..8].try_into().ok()?) as u64;
        let riff_end = origin.checked_add(8)?.checked_add(riff_size)?;
        let mut pos = origin.checked_add(12)?;

        while pos.checked_add(8)? <= riff_end {
            reader.seek(std::io::SeekFrom::Start(pos)).ok()?;
            let mut chunk_header = [0u8; 8];
            reader.read_exact(&mut chunk_header).ok()?;
            let chunk_size = u32::from_le_bytes(chunk_header[4..8].try_into().ok()?) as u64;
            let payload_start = pos.checked_add(8)?;

            if &chunk_header[0..4] == b"ANIM" && chunk_size >= 6 {
                let mut bgra = [0u8; 4];
                reader.read_exact(&mut bgra).ok()?;
                let [b, g, r, a] = bgra;
                return Some([r, g, b, a]);
            }

            pos = payload_start
                .checked_add(chunk_size)?
                .checked_add(chunk_size & 1)?;
        }
        None
    })();
    let _ = reader.seek(std::io::SeekFrom::Start(origin));
    parsed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn stream_entry(
        ctx: &egui::Context,
        playback: AnimationPlayback,
    ) -> (
        FsCacheEntry,
        std::sync::mpsc::Sender<AnimationStreamMessage>,
        Arc<AtomicBool>,
    ) {
        use crate::fs_page_load_scheduler::{
            FsPageLoadContract, FsPageLoadPriority, FsPageLoadScheduler,
        };
        let ticket = FsPageLoadScheduler::new().request(
            1,
            42,
            FsPageLoadPriority::High,
            FsPageLoadContract::Sequential,
            None,
            0,
        );
        let cancel = ticket.cancel_token();
        let (tx, rx) = std::sync::mpsc::channel();
        let loaded = load_animation_textures(
            ctx,
            42,
            vec![(egui::ColorImage::filled([1, 1], egui::Color32::RED), 0.04)],
        );
        (
            FsCacheEntry::Animated {
                frames: loaded.textures,
                frame_pixels: loaded.frame_pixels,
                current_frame: 0,
                playback,
                stream: Some(AnimationStream {
                    rx,
                    ticket,
                    format: CanonicalAnimatedFormat::WebP,
                    playable: false,
                    total_frames: Some(3),
                    expansion_started_at: Some(Instant::now()),
                    head_created_at: Instant::now(),
                }),
                source_dims: Some([100, 200]),
                load_seq: 123,
            },
            tx,
            cancel,
        )
    }

    #[test]
    fn anim_stream_1082_stage1_messages_preserve_order_and_metadata() {
        let frames = vec![
            (egui::ColorImage::filled([1, 1], egui::Color32::RED), 0.04),
            (egui::ColorImage::filled([1, 1], egui::Color32::GREEN), 0.08),
            (egui::ColorImage::filled([1, 1], egui::Color32::BLUE), 0.12),
        ];
        let FsLoadResult::AnimatedStream {
            first_frame,
            rx,
            format,
            source_dims,
            total_frames,
        } = FsLoadResult::from_animation_frames(
            frames.clone(),
            CanonicalAnimatedFormat::WebP,
            [10, 20],
            Some(3),
        )
        else {
            panic!("expected stream head");
        };
        assert_eq!(first_frame, frames[0]);
        assert_eq!(format, CanonicalAnimatedFormat::WebP);
        assert_eq!(source_dims, [10, 20]);
        assert_eq!(total_frames, Some(3));
        assert!(matches!(rx.try_recv(), Ok(AnimationStreamMessage::Start)));
        for expected in &frames[1..] {
            let Ok(AnimationStreamMessage::Frame(ci, delay)) = rx.try_recv() else {
                panic!("expected ordered frame");
            };
            assert_eq!((&ci, delay), (&expected.0, expected.1));
        }
        assert!(matches!(rx.try_recv(), Ok(AnimationStreamMessage::End)));
        assert!(matches!(rx.try_recv(), Err(TryRecvError::Disconnected)));
    }

    #[test]
    fn anim_stream_1082_poll_consumes_one_message_and_shares_texture_pixels() {
        let ctx = egui::Context::default();
        let (mut entry, tx, cancel) = stream_entry(
            &ctx,
            AnimationPlayback::Playing {
                next_frame_at: -100.0,
            },
        );
        ctx.tex_manager().write().take_delta().clear();
        tx.send(AnimationStreamMessage::Start).unwrap();
        for (color, delay) in [(egui::Color32::GREEN, 0.08), (egui::Color32::BLUE, 0.12)] {
            tx.send(AnimationStreamMessage::Frame(
                egui::ColorImage::filled([1, 1], color),
                delay,
            ))
            .unwrap();
        }
        tx.send(AnimationStreamMessage::End).unwrap();
        assert_eq!(
            entry.poll_animation_stream(&ctx, 42, 10.0),
            AnimationStreamPoll::Started
        );
        let FsCacheEntry::Animated {
            frames,
            playback,
            stream,
            ..
        } = &entry
        else {
            panic!("expected animation");
        };
        assert_eq!(frames.len(), 1);
        assert!(stream.as_ref().unwrap().playable);
        assert!(
            matches!(playback, AnimationPlayback::Playing { next_frame_at } if *next_frame_at == 10.04)
        );

        for (count, color, delay) in [
            (2, egui::Color32::GREEN, 0.08),
            (3, egui::Color32::BLUE, 0.12),
        ] {
            assert_eq!(
                entry.poll_animation_stream(&ctx, 42, 20.0),
                AnimationStreamPoll::Frame
            );
            let FsCacheEntry::Animated {
                frames,
                frame_pixels,
                ..
            } = &entry
            else {
                panic!("expected animation");
            };
            assert_eq!(frames.len(), count);
            assert_eq!(frame_pixels.len(), count);
            let (texture, actual_delay) = &frames[count - 1];
            assert_eq!(texture.name(), format!("fs_42_f{}", count - 1));
            assert_eq!(*actual_delay, delay);
            assert_eq!(frame_pixels[count - 1].pixels, vec![color]);
            let mut delta = ctx.tex_manager().write().take_delta();
            assert_eq!(delta.set.len(), 1);
            let egui::ImageData::Color(upload) = &delta.set[&texture.id()][0].image;
            assert!(Arc::ptr_eq(upload, &frame_pixels[count - 1]));
            delta.clear();
        }
        assert!(matches!(
            entry.poll_animation_stream(&ctx, 42, 30.0),
            AnimationStreamPoll::Completed { frames: 3, .. }
        ));
        assert!(
            matches!(&entry, FsCacheEntry::Animated { stream: None, playback: AnimationPlayback::Playing {next_frame_at}, .. } if *next_frame_at == 10.04)
        );
        drop(entry);
        assert!(!cancel.load(Ordering::Relaxed), "End disarms cancellation");
    }

    #[test]
    fn anim_stream_1082_end_without_start_resets_playing_deadline() {
        let ctx = egui::Context::default();
        let (mut entry, tx, cancel) = stream_entry(
            &ctx,
            AnimationPlayback::Playing {
                next_frame_at: -100.0,
            },
        );
        tx.send(AnimationStreamMessage::End).unwrap();
        assert!(matches!(
            entry.poll_animation_stream(&ctx, 42, 3.0),
            AnimationStreamPoll::Completed { frames: 1, .. }
        ));
        assert!(
            matches!(&entry, FsCacheEntry::Animated { stream: None, playback: AnimationPlayback::Playing {next_frame_at}, .. } if *next_frame_at == 3.04)
        );
        drop(entry);
        assert!(!cancel.load(Ordering::Relaxed));
    }

    #[test]
    fn anim_stream_1082_start_and_end_preserve_pause() {
        let ctx = egui::Context::default();
        for start in [false, true] {
            let (mut entry, tx, _) = stream_entry(&ctx, AnimationPlayback::Paused);
            if start {
                tx.send(AnimationStreamMessage::Start).unwrap();
                assert_eq!(
                    entry.poll_animation_stream(&ctx, 42, 1.0),
                    AnimationStreamPoll::Started
                );
                assert!(matches!(
                    &entry,
                    FsCacheEntry::Animated {
                        playback: AnimationPlayback::Paused,
                        ..
                    }
                ));
            }
            tx.send(AnimationStreamMessage::End).unwrap();
            entry.poll_animation_stream(&ctx, 42, 2.0);
            assert!(matches!(
                &entry,
                FsCacheEntry::Animated {
                    stream: None,
                    playback: AnimationPlayback::Paused,
                    ..
                }
            ));
        }
    }

    #[test]
    fn anim_stream_1082_failed_or_disconnected_retains_first_frame_and_cancels() {
        let ctx = egui::Context::default();
        for send_failed in [false, true] {
            let (mut entry, tx, cancel) = stream_entry(&ctx, AnimationPlayback::Paused);
            tx.send(AnimationStreamMessage::Frame(
                egui::ColorImage::filled([1, 1], egui::Color32::GREEN),
                0.08,
            ))
            .unwrap();
            entry.poll_animation_stream(&ctx, 42, 0.0);
            let FsCacheEntry::Animated {
                frames,
                frame_pixels,
                ..
            } = &entry
            else {
                panic!("expected animation");
            };
            let first_id = frames[0].0.id();
            let first_pixels = Arc::clone(&frame_pixels[0]);
            if send_failed {
                tx.send(AnimationStreamMessage::Failed).unwrap();
            }
            drop(tx);
            assert_eq!(
                entry.poll_animation_stream(&ctx, 42, 1.0),
                AnimationStreamPoll::Failed
            );
            let FsCacheEntry::Static {
                tex,
                pixels,
                source_dims,
                load_seq,
                animation,
                ..
            } = &entry
            else {
                panic!("failure retains static first frame");
            };
            assert_eq!(tex.id(), first_id);
            assert!(Arc::ptr_eq(pixels, &first_pixels));
            assert_eq!(*source_dims, Some([100, 200]));
            assert_eq!(*load_seq, 123);
            assert_eq!(
                *animation,
                StaticAnimationState::PromotionFailed(CanonicalAnimatedFormat::WebP)
            );
            assert!(cancel.load(Ordering::Relaxed));
            assert_eq!(entry.animation_needs_promotion(), None);
        }
    }

    #[test]
    fn anim_stream_1082_demote_or_drop_cancels_only_own_stream() {
        let ctx = egui::Context::default();
        let (mut first, _tx, first_cancel) = stream_entry(&ctx, AnimationPlayback::Paused);
        let (second, _other_tx, second_cancel) = stream_entry(&ctx, AnimationPlayback::Paused);
        assert!(first.demote_animation_stream(false));
        assert!(
            !first.demote_animation_stream(false),
            "demotion is idempotent"
        );
        assert_eq!(
            first.animation_needs_promotion(),
            Some(CanonicalAnimatedFormat::WebP)
        );
        assert!(first_cancel.load(Ordering::Relaxed));
        assert!(!second_cancel.load(Ordering::Relaxed));
        drop(second);
        assert!(second_cancel.load(Ordering::Relaxed));
    }

    #[test]
    fn anim_stream_1082_header_probe_restores_reader_position() {
        let bytes = animated_webp_fixture();
        let mut reader = std::io::Cursor::new(bytes);
        assert_eq!(webp_total_frames(&mut reader), Some(2));
        assert_eq!(reader.position(), 0);
        let AnimationDecodeResult::Frames { stats, .. } =
            decode_webp_frames_from_reader(reader, None, None, AnimationFrameTarget::Collect)
        else {
            panic!("header probe must not consume decode input");
        };
        assert_eq!(stats.total_frames, Some(2));
        let mut invalid = std::io::Cursor::new(b"invalid".as_slice());
        assert_eq!(webp_total_frames(&mut invalid), None);
        assert_eq!(invalid.position(), 0);
        assert_eq!(apng_total_frames(&mut invalid), None);
        assert_eq!(invalid.position(), 0);
    }

    fn assert_decode_stats(result: AnimationDecodeResult) {
        let AnimationDecodeResult::Frames { frames, stats } = result else {
            panic!("expected animated frames with stats");
        };
        assert!(frames.len() >= 2);
        let first = stats.first_frame_at.expect("first frame timestamp");
        let second = stats.second_frame_at.expect("second frame timestamp");
        assert!(first <= second);
        assert_eq!(stats.frame_dims, Some(frames[0].0.size));
        assert!(stats.source_dims.is_some());
    }

    #[test]
    fn animated_webp_decode_records_first_and_second_frame_stats() {
        assert_decode_stats(decode_webp_frames_from_bytes_cancellable(
            &animated_webp_fixture(),
            None,
            None,
        ));
    }

    #[test]
    fn animated_gif_decode_records_first_and_second_frame_stats() {
        let path = Path::new("testimage/rotating_earth.gif");
        if !path.exists() {
            eprintln!("skipping: testimage/rotating_earth.gif not found");
            return;
        }
        assert_decode_stats(decode_gif_frames_cancellable(path, None, None));
    }

    #[test]
    fn load_animation_textures_preserves_names_order_delays_and_pixels() {
        let ctx = egui::Context::default();
        ctx.tex_manager().write().take_delta().clear();
        let frames = vec![
            (
                egui::ColorImage::new([2, 1], vec![egui::Color32::RED, egui::Color32::GREEN]),
                0.04,
            ),
            (
                egui::ColorImage::new(
                    [1, 2],
                    vec![egui::Color32::BLUE, egui::Color32::TRANSPARENT],
                ),
                0.08,
            ),
        ];
        let expected = frames.clone();
        let loaded = load_animation_textures(&ctx, 42, frames);
        assert_eq!(loaded.textures.len(), expected.len());
        assert_eq!(loaded.frame_pixels.len(), expected.len());
        assert_eq!(loaded.stats.frames, expected.len());
        assert_eq!([loaded.stats.w, loaded.stats.h], expected[0].0.size);
        assert_eq!(loaded.stats.bytes, 16);
        assert_eq!(loaded.stats.clone, Duration::ZERO);
        let mut delta = ctx.tex_manager().write().take_delta();
        assert_eq!(delta.set.len(), expected.len());
        for (fi, ((texture, delay), (image, expected_delay))) in
            loaded.textures.iter().zip(&expected).enumerate()
        {
            assert_eq!(texture.name(), format!("fs_42_f{fi}"));
            assert_eq!(texture.size(), image.size);
            assert_eq!(delay, expected_delay);
            assert_eq!(loaded.frame_pixels[fi].as_ref(), image);
            let changes = &delta.set[&texture.id()];
            assert_eq!(changes.len(), 1);
            let change = &changes[0];
            assert_eq!(change.options, egui::TextureOptions::LINEAR);
            let egui::ImageData::Color(upload) = &change.image;
            assert_eq!(upload.as_ref(), image);
            assert!(Arc::ptr_eq(upload, &loaded.frame_pixels[fi]));
        }
        delta.clear();
    }

    #[test]
    fn decode_gif_animated() {
        let path = Path::new("testimage/rotating_earth.gif");
        if !path.exists() {
            eprintln!("skipping: testimage/rotating_earth.gif not found");
            return;
        }
        let frames = decode_gif_frames(path);
        assert!(frames.is_some(), "animated GIF should return Some");
        let frames = frames.unwrap();
        assert!(frames.len() > 1, "animated GIF should have multiple frames");
    }

    #[test]
    fn decode_gif_static_returns_none() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("static_1frame.gif");

        let img = image::RgbaImage::from_pixel(1, 1, image::Rgba([255, 0, 0, 255]));
        img.save(&path).unwrap();

        let result = decode_gif_frames(&path);
        assert!(result.is_none(), "single-frame GIF should return None");
    }

    #[test]
    fn decode_apng_static_png_returns_none() {
        let path = Path::new("testimage/bouncing_ball.png");
        if !path.exists() {
            eprintln!("skipping: testimage/bouncing_ball.png not found");
            return;
        }
        let result = decode_apng_frames(path);
        if let Some(frames) = &result {
            assert!(frames.len() > 1, "if APNG, should have multiple frames");
        }
    }

    #[test]
    fn clamp_rgba_frame_noop_when_within_limit() {
        let buf = image::RgbaImage::from_pixel(1024, 768, image::Rgba([10, 20, 30, 255]));
        let out = clamp_rgba_frame_for_gpu(buf);
        assert_eq!(out.dimensions(), (1024, 768));
    }

    #[test]
    fn clamp_rgba_frame_shrinks_oversized_dims() {
        let limit = crate::app::MAX_TEXTURE_DIM as u32;
        let w = limit + 2048;
        // 巨大バッファを確保すると CI で落ちるため、内部スケールの丸め挙動のみ確認。
        let (ow, oh) = clamped_rgba_frame_dims(w, limit / 2, limit);
        assert!(ow <= limit && oh <= limit, "clamped size should fit limit");
        assert_eq!(ow, limit, "long side should be pinned to limit");
    }

    #[test]
    fn gif_frame_delay_minimum() {
        let path = Path::new("testimage/rotating_earth.gif");
        if !path.exists() {
            eprintln!("skipping: testimage/rotating_earth.gif not found");
            return;
        }
        if let Some(frames) = decode_gif_frames(path) {
            for (i, (_img, delay)) in frames.iter().enumerate() {
                assert!(*delay >= 0.02, "frame {i} delay {delay} should be >= 0.02s");
            }
        }
    }

    fn riff_chunk(fourcc: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + payload.len() + (payload.len() & 1));
        out.extend_from_slice(fourcc);
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(payload);
        if payload.len() & 1 != 0 {
            out.push(0);
        }
        out
    }

    fn u24(n: u32) -> [u8; 3] {
        [n as u8, (n >> 8) as u8, (n >> 16) as u8]
    }

    fn static_webp_image_subchunk_rgba(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
        let mut webp = Vec::new();
        image::codecs::webp::WebPEncoder::new_lossless(&mut webp)
            .encode(rgba, width, height, image::ExtendedColorType::Rgba8)
            .unwrap();

        let mut pos = 12;
        while pos + 8 <= webp.len() {
            let fourcc = &webp[pos..pos + 4];
            let size =
                u32::from_le_bytes([webp[pos + 4], webp[pos + 5], webp[pos + 6], webp[pos + 7]])
                    as usize;
            let end = pos + 8 + size;
            assert!(end <= webp.len(), "encoded WebP chunk should fit");
            if fourcc == b"VP8L" || fourcc == b"VP8 " {
                return webp[pos..end + (size & 1)].to_vec();
            }
            pos = end + (size & 1);
        }
        panic!("encoded WebP should contain VP8L or VP8 chunk");
    }

    fn static_webp_image_subchunk(rgba: [u8; 4]) -> Vec<u8> {
        static_webp_image_subchunk_rgba(1, 1, &rgba)
    }

    fn animated_webp_fixture() -> Vec<u8> {
        let mut chunks = Vec::new();

        let mut vp8x = Vec::new();
        vp8x.push(0b0000_0010); // animation flag
        vp8x.extend_from_slice(&[0, 0, 0]); // reserved
        vp8x.extend_from_slice(&u24(0)); // canvas width - 1
        vp8x.extend_from_slice(&u24(0)); // canvas height - 1
        chunks.extend_from_slice(&riff_chunk(b"VP8X", &vp8x));

        let mut anim = Vec::new();
        anim.extend_from_slice(&[0, 0, 0, 0]); // background color
        anim.extend_from_slice(&0u16.to_le_bytes()); // loop forever
        chunks.extend_from_slice(&riff_chunk(b"ANIM", &anim));

        for (rgba, delay_ms) in [([255, 0, 0, 255], 40u32), ([0, 255, 0, 255], 80u32)] {
            let mut frame = Vec::new();
            frame.extend_from_slice(&u24(0)); // x / 2
            frame.extend_from_slice(&u24(0)); // y / 2
            frame.extend_from_slice(&u24(0)); // width - 1
            frame.extend_from_slice(&u24(0)); // height - 1
            frame.extend_from_slice(&u24(delay_ms));
            frame.push(0); // blend + no dispose
            frame.extend_from_slice(&static_webp_image_subchunk(rgba));
            chunks.extend_from_slice(&riff_chunk(b"ANMF", &frame));
        }

        let mut webp = Vec::new();
        webp.extend_from_slice(b"RIFF");
        webp.extend_from_slice(&((4 + chunks.len()) as u32).to_le_bytes());
        webp.extend_from_slice(b"WEBP");
        webp.extend_from_slice(&chunks);
        webp
    }

    fn animated_webp_dispose_background_fixture() -> Vec<u8> {
        let mut chunks = Vec::new();

        let mut vp8x = Vec::new();
        vp8x.push(0b0001_0010); // alpha + animation flags
        vp8x.extend_from_slice(&[0, 0, 0]); // reserved
        vp8x.extend_from_slice(&u24(3)); // canvas width - 1
        vp8x.extend_from_slice(&u24(1)); // canvas height - 1
        chunks.extend_from_slice(&riff_chunk(b"VP8X", &vp8x));

        let mut anim = Vec::new();
        anim.extend_from_slice(&[0, 0, 0, 0]); // transparent background (BGRA)
        anim.extend_from_slice(&0u16.to_le_bytes()); // loop forever
        chunks.extend_from_slice(&riff_chunk(b"ANIM", &anim));

        {
            let mut append_frame = |x: u32, rgba: [u8; 4], flags: u8| {
                let pixels: Vec<u8> = (0..4).flat_map(|_| rgba).collect();
                let mut frame = Vec::new();
                frame.extend_from_slice(&u24(x / 2));
                frame.extend_from_slice(&u24(0)); // y / 2
                frame.extend_from_slice(&u24(1)); // width - 1
                frame.extend_from_slice(&u24(1)); // height - 1
                frame.extend_from_slice(&u24(40)); // duration
                frame.push(flags);
                frame.extend_from_slice(&static_webp_image_subchunk_rgba(2, 2, &pixels));
                chunks.extend_from_slice(&riff_chunk(b"ANMF", &frame));
            };
            append_frame(0, [255, 0, 0, 255], 0b0000_0011); // no blend + dispose
            append_frame(2, [0, 255, 0, 255], 0b0000_0010); // no blend + no dispose
        }

        let mut webp = Vec::new();
        webp.extend_from_slice(b"RIFF");
        webp.extend_from_slice(&((4 + chunks.len()) as u32).to_le_bytes());
        webp.extend_from_slice(b"WEBP");
        webp.extend_from_slice(&chunks);
        webp
    }

    #[test]
    fn webp_animation_background_is_bgra_in_container() {
        let mut chunks = Vec::new();

        let mut vp8x = Vec::new();
        vp8x.push(0b0001_0010); // alpha + animation flags
        vp8x.extend_from_slice(&[0, 0, 0]);
        vp8x.extend_from_slice(&u24(0));
        vp8x.extend_from_slice(&u24(0));
        chunks.extend_from_slice(&riff_chunk(b"VP8X", &vp8x));

        let mut anim = Vec::new();
        anim.extend_from_slice(&[0x44, 0x33, 0x22, 0x11]); // B, G, R, A
        anim.extend_from_slice(&0u16.to_le_bytes());
        chunks.extend_from_slice(&riff_chunk(b"ANIM", &anim));

        let mut webp = Vec::new();
        webp.extend_from_slice(b"RIFF");
        webp.extend_from_slice(&((4 + chunks.len()) as u32).to_le_bytes());
        webp.extend_from_slice(b"WEBP");
        webp.extend_from_slice(&chunks);

        let mut cursor = std::io::Cursor::new(webp);
        assert_eq!(
            webp_animation_background_rgba(&mut cursor),
            Some([0x22, 0x33, 0x44, 0x11])
        );
        assert_eq!(cursor.position(), 0);
    }

    #[test]
    fn decode_webp_animated_from_bytes() {
        let bytes = animated_webp_fixture();
        let frames = decode_webp_frames_from_bytes(&bytes).expect("animated WebP should decode");
        assert_eq!(frames.len(), 2);
        assert!((frames[0].1 - 0.04).abs() < 0.001);
        assert!((frames[1].1 - 0.08).abs() < 0.001);
        assert_eq!(frames[0].0.size, [1, 1]);
        assert_eq!(frames[1].0.size, [1, 1]);
    }

    #[test]
    fn animated_decode_honors_cancel_at_frame_boundary() {
        let bytes = animated_webp_fixture();
        let cancel = AtomicBool::new(true);
        assert!(matches!(
            decode_webp_frames_from_bytes_cancellable(&bytes, Some(&cancel), None),
            AnimationDecodeResult::Cancelled
        ));
    }

    #[test]
    fn decode_webp_dispose_background_clears_previous_frame() {
        let bytes = animated_webp_dispose_background_fixture();
        let frames = decode_webp_frames_from_bytes(&bytes).expect("animated WebP should decode");
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[1].0.size, [4, 2]);

        let left = frames[1].0.pixels[0];
        let right = frames[1].0.pixels[2];
        assert_eq!(
            left.a(),
            0,
            "disposed previous frame area should be transparent"
        );
        assert_eq!(right.to_srgba_unmultiplied(), [0, 255, 0, 255]);
    }

    #[test]
    fn decode_webp_static_returns_none() {
        let mut webp = Vec::new();
        image::codecs::webp::WebPEncoder::new_lossless(&mut webp)
            .encode(&[255, 0, 0, 255], 1, 1, image::ExtendedColorType::Rgba8)
            .unwrap();
        assert!(decode_webp_frames_from_bytes(&webp).is_none());
    }
}

#[cfg(test)]
#[path = "fs_animation/gpu_tests.rs"]
mod gpu_tests;

#[cfg(test)]
#[path = "fs_animation/stage2_tests.rs"]
mod stage2_tests;
