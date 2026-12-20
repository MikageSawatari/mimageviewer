//! 動画シークバー上のホバープレビュー用サムネイル抽出。
//!
//! ## 設計
//!
//! メインの `decoder` とは **完全に独立** したワーカースレッドが、同じ動画ファイルを
//! 別の [`ffmpeg::format::Input`] で開き、初回 cache miss で長寿命の補助デコーダを
//! 生成する。動画設定で HW decode が有効なら FFmpeg-owned D3D11VA を優先し、
//! 初期化や readback、または `get_format` 起因の `send_packet` 失敗時は SW decode に
//! フォールバックする。要求された `target_secs` の前後の keyframe から 1 枚だけデコードし、`swscale` で
//! `THUMB_W x THUMB_H` の RGBA に変換 → キャッシュに格納する。
//!
//! UI スレッドは [`ThumbnailWorker::request`] で「この target_secs のサムネが欲しい」
//! と許容秒数を通知し、[`ThumbnailWorker::nearest`] で結果を受け取る。worker は busy なら新しい
//! request で **古い request を捨てて最新だけ処理** する (drain semantics)。
//!
//! ## キャッシュキー
//!
//! 実際に得られた frame の PTS をキーにした `BTreeMap` を使う。要求ごとの許容秒数で
//! range 検索するため、粗い Remote 要求が exact な marker 要求を汚染しない。
//!
//! ## メモリ
//!
//! The cache has no fixed entry-count cap. A `VideoPlayer` owns one worker, so
//! generated thumbnails live only while that video player is alive and are
//! released together with it. For scale, 400 thumbnails at 320x180 RGBA are
//! about 92 MB.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use crossbeam_channel::{Sender, bounded};

/// サムネ画像のピクセルサイズ (16:9)。HUD で表示する際は egui 側で更にスケールできる。
/// Phase 5.2 で 160x90 → 320x180 に 2x 拡大 (見た目改善)。
pub const THUMB_W: u32 = 320;
pub const THUMB_H: u32 = 180;
const EXACT_FRAME_EPSILON_SECS: f64 = 1.0e-6;
const PTS_KEY_UNITS_PER_SECOND: f64 = 1_000_000_000.0;

/// 1 件のサムネイル (RGBA、`THUMB_W x THUMB_H` 固定とは限らないので w/h を持つ)。
#[derive(Clone)]
pub struct Thumbnail {
    /// 実際にデコードできた frame の PTS (秒)。要求時刻ではなく実フレーム時刻なので、
    /// UI 側はこれを使って「目標位置と合っているか」を正しく判定できる。
    pub target_secs: f64,
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<Vec<u8>>,
}

/// サムネイルキャッシュ + 最新リクエスト追跡。worker と UI で共有する。
struct ThumbnailState {
    cache: BTreeMap<i64, Thumbnail>,
    resolved_requests: HashMap<ThumbnailRequestKey, i64>,
    attempted_requests: HashSet<ThumbnailRequestKey>,
}

impl ThumbnailState {
    fn new() -> Self {
        Self {
            cache: BTreeMap::new(),
            resolved_requests: HashMap::new(),
            attempted_requests: HashSet::new(),
        }
    }

    fn get_nearest(&self, target_secs: f64, tolerance_secs: f64) -> Option<(i64, Thumbnail)> {
        if !valid_target_and_tolerance(target_secs, tolerance_secs) {
            return None;
        }

        let tolerance_secs = if tolerance_secs == 0.0 {
            EXACT_FRAME_EPSILON_SECS
        } else {
            tolerance_secs
        };
        let target_key = pts_key(target_secs);
        let min_key = pts_key((target_secs - tolerance_secs).max(0.0)).saturating_sub(1);
        let max_key = pts_key(target_secs + tolerance_secs).saturating_add(1);

        // 時間軸を進めたときに表示時刻が戻りにくいよう、許容範囲内に過去側が
        // 1 枚でもあれば、target に最も近い過去側を優先する。
        if let Some((key, thumbnail)) = self
            .cache
            .range(min_key..=target_key.saturating_add(1))
            .rev()
            .find(|(_, thumbnail)| {
                thumbnail.target_secs <= target_secs
                    && is_within_tolerance(target_secs, thumbnail.target_secs, tolerance_secs)
            })
        {
            return Some((*key, thumbnail.clone()));
        }

        self.cache
            .range(target_key.saturating_sub(1)..=max_key)
            .find(|(_, thumbnail)| {
                thumbnail.target_secs >= target_secs
                    && is_within_tolerance(target_secs, thumbnail.target_secs, tolerance_secs)
            })
            .map(|(key, thumbnail)| (*key, thumbnail.clone()))
    }

    fn lookup(&mut self, request: ThumbnailRequest) -> Option<Thumbnail> {
        let request_key = request.key();
        if let Some(cache_key) = self.resolved_requests.get(&request_key).copied() {
            if let Some(thumbnail) = self.cache.get(&cache_key) {
                return Some(thumbnail.clone());
            }
            self.resolved_requests.remove(&request_key);
        }

        let (cache_key, thumbnail) = self.get_nearest(
            request.target_secs,
            if request.tolerance_secs == 0.0 {
                0.0
            } else {
                request.lookup_tolerance_secs
            },
        )?;
        self.resolved_requests.insert(request_key, cache_key);
        Some(thumbnail)
    }

    fn insert_for_request(&mut self, request: ThumbnailRequest, thumbnail: Thumbnail) {
        let cache_key = pts_key(thumbnail.target_secs);
        self.cache.insert(cache_key, thumbnail);
        self.resolved_requests.insert(request.key(), cache_key);
        self.attempted_requests.insert(request.key());
    }

    fn mark_attempted(&mut self, request: ThumbnailRequest) {
        self.attempted_requests.insert(request.key());
    }

    fn was_attempted(&self, request: ThumbnailRequest) -> bool {
        self.attempted_requests.contains(&request.key())
    }
}

fn pts_key(secs: f64) -> i64 {
    (secs.max(0.0) * PTS_KEY_UNITS_PER_SECOND).round() as i64
}

fn valid_target_and_tolerance(target_secs: f64, tolerance_secs: f64) -> bool {
    target_secs.is_finite()
        && target_secs >= 0.0
        && tolerance_secs.is_finite()
        && tolerance_secs >= 0.0
}

pub(crate) fn is_within_tolerance(target_secs: f64, actual_secs: f64, tolerance_secs: f64) -> bool {
    valid_target_and_tolerance(target_secs, tolerance_secs)
        && actual_secs.is_finite()
        && actual_secs >= 0.0
        && (actual_secs - target_secs).abs() <= tolerance_secs
}

/// 設定値とシークバー 1 物理 px 相当の秒数から、要求ごとの実効許容を求める。
pub(crate) fn effective_tolerance_from_physical_pixels(
    setting_secs: f64,
    duration_secs: f64,
    bar_width_points: f64,
    pixels_per_point: f64,
) -> f64 {
    let setting_secs = if setting_secs.is_finite() {
        setting_secs.clamp(0.0, 30.0)
    } else {
        1.0
    };
    let physical_width = bar_width_points * pixels_per_point;
    let seconds_per_pixel = if duration_secs.is_finite()
        && duration_secs > 0.0
        && physical_width.is_finite()
        && physical_width > 0.0
    {
        duration_secs / physical_width
    } else {
        0.0
    };
    setting_secs.max(seconds_per_pixel)
}

/// 0.0 要求だけは同一フレームとみなせる幅を cache reuse に認める。
pub(crate) fn cache_lookup_tolerance(tolerance_secs: f64, _avg_fps: f64) -> f64 {
    if tolerance_secs == 0.0 {
        EXACT_FRAME_EPSILON_SECS
    } else {
        tolerance_secs
    }
}

fn choose_decoded_frame<T>(reached: Option<T>, last: Option<T>) -> Option<T> {
    reached.or(last)
}

fn decoded_frame_is_allowed(request: ThumbnailRequest, pts: f64) -> bool {
    request.tolerance_secs == 0.0
        || is_within_tolerance(request.target_secs, pts, request.lookup_tolerance_secs)
}

fn decode_reached_target(pts_secs: f64, target_secs: f64, tolerance_secs: f64) -> bool {
    pts_secs
        >= target_secs
            - if tolerance_secs == 0.0 {
                EXACT_FRAME_EPSILON_SECS
            } else {
                0.0
            }
}

/// backward seek で着地した frame をそのまま採用できるかを決める純関数。
pub(crate) fn should_adopt_seek_keyframe(
    target_secs: f64,
    keyframe_secs: f64,
    tolerance_secs: f64,
) -> bool {
    valid_target_and_tolerance(target_secs, tolerance_secs)
        && keyframe_secs.is_finite()
        && keyframe_secs >= 0.0
        && keyframe_secs <= target_secs
        && target_secs - keyframe_secs <= tolerance_secs
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ThumbnailRequest {
    target_secs: f64,
    /// backward seek の着地点を採用してよい距離。利用者の要求をそのまま保持する。
    tolerance_secs: f64,
    /// cache hit と seeking indicator に使う距離。要求が 0.0 の場合は丸め誤差 1µs だけを認める。
    lookup_tolerance_secs: f64,
}

impl ThumbnailRequest {
    fn new(target_secs: f64, tolerance_secs: f64, lookup_tolerance_secs: f64) -> Option<Self> {
        if !valid_target_and_tolerance(target_secs, tolerance_secs)
            || !valid_target_and_tolerance(target_secs, lookup_tolerance_secs)
            || lookup_tolerance_secs < tolerance_secs
        {
            return None;
        }
        Some(Self {
            target_secs,
            tolerance_secs,
            lookup_tolerance_secs,
        })
    }

    fn key(self) -> ThumbnailRequestKey {
        ThumbnailRequestKey {
            target_bits: self.target_secs.to_bits(),
            tolerance_bits: self.tolerance_secs.to_bits(),
            lookup_tolerance_bits: self.lookup_tolerance_secs.to_bits(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct ThumbnailRequestKey {
    target_bits: u64,
    tolerance_bits: u64,
    lookup_tolerance_bits: u64,
}

#[derive(Default)]
struct ThumbnailRequestState {
    pending: Option<ThumbnailRequest>,
    in_flight: Option<ThumbnailRequest>,
}

impl ThumbnailRequestState {
    fn enqueue_latest(&mut self, request: ThumbnailRequest) -> bool {
        if self.pending == Some(request) {
            return false;
        }
        if self.in_flight == Some(request) {
            self.pending = None;
            return false;
        }
        self.pending = Some(request);
        true
    }

    fn take_pending(&mut self) -> Option<ThumbnailRequest> {
        let request = self.pending.take()?;
        self.in_flight = Some(request);
        Some(request)
    }

    fn supersedes(&self, request: ThumbnailRequest) -> bool {
        self.pending.is_some_and(|pending| pending != request)
    }

    fn finish(&mut self, request: ThumbnailRequest) {
        if self.in_flight == Some(request) {
            self.in_flight = None;
        }
    }
}

/// VideoPlayer 1 つにつき 1 つ作る。Drop で worker thread が停止する。
pub struct ThumbnailWorker {
    /// target と要求ごとの許容を一体で所有する latest-wins state。
    requests: Arc<Mutex<ThumbnailRequestState>>,
    /// 起床通知 (内容は使わない、capacity 1 の signal だけ)。
    wake_tx: Sender<()>,
    state: Arc<Mutex<ThumbnailState>>,
    cancel: Arc<AtomicBool>,
    /// `Drop` で `cancel = true` + thread.join。`Option` は drop 順序のため。
    thread: Option<std::thread::JoinHandle<()>>,
}

impl ThumbnailWorker {
    /// 動画ファイルパスを渡してワーカーを起動。
    /// 内部で `ffmpeg::format::input` を別途開くので、メインデコーダの状態には影響しない。
    /// 失敗しても `Some(worker)` を返し、worker thread 内で諦めて即終了する
    /// (UI 側はサムネが返らないだけ)。
    pub(crate) fn spawn(
        path: PathBuf,
        hw_decode: bool,
        ui_wake: Arc<crate::video::VideoUiWake>,
    ) -> Self {
        let (wake_tx, wake_rx) = bounded::<()>(1);
        let requests = Arc::new(Mutex::new(ThumbnailRequestState::default()));
        let state = Arc::new(Mutex::new(ThumbnailState::new()));
        let cancel = Arc::new(AtomicBool::new(false));

        let worker_requests = requests.clone();
        let worker_state = state.clone();
        let worker_cancel = cancel.clone();
        let worker_ui_wake = Arc::clone(&ui_wake);
        let thread = std::thread::Builder::new()
            .name("video-thumb".into())
            .spawn(move || {
                run_worker(
                    path,
                    hw_decode,
                    wake_rx,
                    worker_requests,
                    worker_state,
                    worker_cancel,
                    worker_ui_wake,
                );
            })
            .ok();

        Self {
            requests,
            wake_tx,
            state,
            cancel,
            thread,
        }
    }

    #[cfg(test)]
    pub(crate) fn idle_for_marker_test() -> Self {
        Self {
            requests: Arc::new(Mutex::new(ThumbnailRequestState::default())),
            wake_tx: bounded(1).0,
            state: Arc::new(Mutex::new(ThumbnailState::new())),
            cancel: Arc::new(AtomicBool::new(false)),
            thread: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn pending_target_for_test(&self) -> Option<f64> {
        self.requests
            .lock()
            .unwrap()
            .pending
            .map(|request| request.target_secs)
    }

    #[cfg(test)]
    pub(crate) fn settle_for_marker_test(&self, target: f64, tolerance: f64, actual: Option<f64>) {
        let request =
            ThumbnailRequest::new(target, tolerance, cache_lookup_tolerance(tolerance, 30.0))
                .unwrap();
        let mut state = self.state.lock().unwrap();
        if let Some(actual) = actual {
            state.insert_for_request(
                request,
                Thumbnail {
                    target_secs: actual,
                    width: 1,
                    height: 1,
                    rgba: Arc::new(vec![0, 0, 0, 255]),
                },
            );
        } else {
            state.mark_attempted(request);
        }
    }

    /// 「この `target_secs` のサムネが欲しい」と要求ごとの許容付きで通知する。
    /// 上書きセマンティクスなので、マウス連続移動でも最新の要求だけが残る。
    pub fn request(&self, target_secs: f64, tolerance_secs: f64, lookup_tolerance_secs: f64) {
        let Some(request) =
            ThumbnailRequest::new(target_secs, tolerance_secs, lookup_tolerance_secs)
        else {
            return;
        };
        {
            let mut state = self.state.lock().unwrap();
            if state.lookup(request).is_some() || state.was_attempted(request) {
                return;
            }
        }
        if self.requests.lock().unwrap().enqueue_latest(request) {
            let _ = self.wake_tx.try_send(());
        }
    }

    /// 実 PTS cache を要求ごとの許容範囲で検索する。過去側を優先し、同じ要求について
    /// 一度選んだ picture は後から別 consumer が cache を増やしても差し替えない。
    pub fn is_settled(
        &self,
        target_secs: f64,
        tolerance_secs: f64,
        lookup_tolerance_secs: f64,
    ) -> bool {
        let Some(request) =
            ThumbnailRequest::new(target_secs, tolerance_secs, lookup_tolerance_secs)
        else {
            return true;
        };
        let mut state = self.state.lock().unwrap();
        state.lookup(request).is_some() || state.was_attempted(request)
    }

    pub fn nearest(
        &self,
        target_secs: f64,
        tolerance_secs: f64,
        lookup_tolerance_secs: f64,
    ) -> Option<Thumbnail> {
        let request = ThumbnailRequest::new(target_secs, tolerance_secs, lookup_tolerance_secs)?;
        self.state.lock().unwrap().lookup(request)
    }
}

impl Drop for ThumbnailWorker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        // UI スレッドで join すると、動画間ホイール移動や S-mode の動画切替時に
        // ffmpeg seek/decode 中の worker を数十〜数百 ms 待つことがある。worker は
        // Arc 所有の状態だけを触り、cancel/wake 切断で自力終了できるため detach する。
        let _ = self.thread.take();
    }
}

enum DecodeOutcome {
    Ready(Thumbnail),
    Superseded,
    NoFrame,
}

struct SeekThumbnailDecoder {
    input: ffmpeg_the_third::format::context::Input,
    timeline: crate::video::media_timeline::MediaTimeline,
    stream_idx: usize,
    tb_num: f64,
    tb_den: f64,
    src_w: u32,
    src_h: u32,
    scaled_w: u32,
    scaled_h: u32,
    dst_w: u32,
    dst_h: u32,
    orientation: crate::video::display_metadata::VideoOrientation,
    scaler: Option<ffmpeg_the_third::software::scaling::Context>,
    scaler_src_fmt: Option<ffmpeg_the_third::format::Pixel>,
    decoder: crate::video::decoder::AuxVideoDecoder,
}

impl SeekThumbnailDecoder {
    fn open(path: &Path, hw_preferred: bool) -> Result<Self, String> {
        use ffmpeg::media::Type as MediaType;
        use ffmpeg_the_third as ffmpeg;

        ffmpeg::init().map_err(|e| format!("ffmpeg init failed: {e}"))?;
        let input = ffmpeg::format::input(path).map_err(|e| format!("open input failed: {e}"))?;
        let timeline = crate::video::media_timeline::MediaTimeline::from_input(&input);
        let video_stream = input
            .streams()
            .best(MediaType::Video)
            .ok_or_else(|| "video stream not found".to_string())?;
        let stream_idx = video_stream.index();
        let time_base = video_stream.time_base();
        let tb_num = time_base.numerator() as f64;
        let tb_den = time_base.denominator() as f64;
        let orientation = crate::video::display_metadata::orientation_from_stream(&video_stream);
        let params_ref = video_stream.parameters();
        let sar = params_ref.sample_aspect_ratio();
        let (sar_num, sar_den) =
            crate::video::decoder::normalize_sar(sar.numerator(), sar.denominator());
        let params = crate::video::decoder::clone_codec_parameters(&params_ref)?;
        let codec_id = params.id();

        let decoder = crate::video::decoder::open_aux_video_decoder_with_fallback(
            &params,
            codec_id,
            hw_preferred,
            "video-thumb",
        )?;
        let src_w = decoder.width();
        let src_h = decoder.height();
        let (dst_w, dst_h) = crate::video::display_metadata::fit_display_within(
            src_w,
            src_h,
            sar_num,
            sar_den,
            orientation,
            THUMB_W,
            THUMB_H,
        );
        let (scaled_w, scaled_h) = if orientation.swaps_axes() {
            (dst_h, dst_w)
        } else {
            (dst_w, dst_h)
        };
        crate::logger::log(format!(
            "video-thumb: decoder ready codec={} decoder={} decode_path={} d3d11va_supported={} d3d11va_config={} src_size={}x{} scale_size={}x{} display_size={}x{} orientation={:?}",
            codec_id.name(),
            decoder.decoder_name(),
            if decoder.hw_decode_active() {
                "hw_d3d11va"
            } else {
                "sw"
            },
            decoder.d3d11va_supported(),
            decoder.d3d11va_config(),
            src_w,
            src_h,
            scaled_w,
            scaled_h,
            dst_w,
            dst_h,
            orientation,
        ));

        Ok(Self {
            input,
            timeline,
            stream_idx,
            tb_num,
            tb_den,
            src_w,
            src_h,
            scaled_w,
            scaled_h,
            dst_w,
            dst_h,
            orientation,
            scaler: None,
            scaler_src_fmt: None,
            decoder,
        })
    }

    fn hw_decode_active(&self) -> bool {
        self.decoder.hw_decode_active()
    }

    fn decode_path(&self) -> &'static str {
        if self.hw_decode_active() {
            "hw_d3d11va"
        } else {
            "sw"
        }
    }

    fn decode_thumbnail(
        &mut self,
        request: ThumbnailRequest,
        requests: &Mutex<ThumbnailRequestState>,
        cancel: &AtomicBool,
    ) -> Result<DecodeOutcome, String> {
        use ffmpeg::format::Pixel;
        use ffmpeg::software::scaling::{Context as ScaleContext, Flags as ScaleFlags};
        use ffmpeg::util::frame::video::Video;
        use ffmpeg_the_third as ffmpeg;

        let target_secs = request.target_secs;
        let target_pts = self.timeline.media_to_av_time_base(target_secs);
        let is_cancelled =
            || cancel.load(Ordering::Acquire) || requests.lock().unwrap().supersedes(request);
        // Request-local ownership drops held packets on every completion/cancel/error path.
        let mut reader = crate::video::keyframe_seek::PacketReader::default();
        match reader.seek(
            &mut self.input,
            -1,
            target_pts,
            Some(self.stream_idx),
            is_cancelled,
        ) {
            Ok(crate::video::keyframe_seek::SeekOutcome::Aborted) => {
                return Ok(DecodeOutcome::Superseded);
            }
            Err(_) => return Ok(DecodeOutcome::NoFrame),
            Ok(_) => {}
        }
        self.decoder.decoder_mut().flush();

        let mut got_frame: Option<Video> = None;
        let mut last_frame: Option<Video> = None;
        let mut landed_frame_checked = false;
        let hw_decode_active = self.hw_decode_active();

        // backward seek 後の keyframe から target_secs に到達する frame まで decode
        // し続ける。長い GOP でも正しい時刻に近いサムネを返すため decode 数に
        // 固定上限は置かず、cancel と新 request による supersede で止める。
        loop {
            if is_cancelled() {
                return Ok(DecodeOutcome::Superseded);
            }
            let item = reader.next(&mut self.input);
            if is_cancelled() {
                return Ok(DecodeOutcome::Superseded);
            }
            let draining = match item {
                Some(Ok((stream_idx, packet))) => {
                    if stream_idx != self.stream_idx {
                        continue;
                    }
                    if let Err(e) = self.decoder.decoder_mut().send_packet(&packet) {
                        if hw_decode_active {
                            return Err(format!("HW send_packet failed: {e}"));
                        }
                        continue;
                    }
                    false
                }
                Some(Err(_)) => break,
                None => {
                    self.decoder
                        .decoder_mut()
                        .send_eof()
                        .map_err(|e| format!("thumbnail decoder drain failed: {e}"))?;
                    true
                }
            };
            let mut frame = Video::empty();
            while self.decoder.decoder_mut().receive_frame(&mut frame).is_ok() {
                if is_cancelled() {
                    return Ok(DecodeOutcome::Superseded);
                }
                let Some(ts) = crate::video::decoder::video_frame_timestamp(&frame) else {
                    got_frame = Some(frame);
                    break;
                };
                let pts_secs = self
                    .timeline
                    .raw_to_media_secs(ts as f64 * self.tb_num / self.tb_den);
                if !landed_frame_checked {
                    landed_frame_checked = true;
                    if should_adopt_seek_keyframe(target_secs, pts_secs, request.tolerance_secs) {
                        got_frame = Some(frame);
                        break;
                    }
                }
                if decode_reached_target(pts_secs, target_secs, request.tolerance_secs) {
                    got_frame = Some(frame);
                    break;
                }
                last_frame = Some(frame);
                frame = Video::empty();
            }
            if got_frame.is_some() || draining {
                break;
            }
        }
        if is_cancelled() {
            return Ok(DecodeOutcome::Superseded);
        }

        let Some(frame) = choose_decoded_frame(got_frame, last_frame) else {
            return Ok(DecodeOutcome::NoFrame);
        };
        let frame_pts_secs = crate::video::decoder::video_frame_timestamp(&frame)
            .map(|pts| {
                self.timeline
                    .raw_to_media_secs(pts as f64 * self.tb_num / self.tb_den)
            })
            .unwrap_or(target_secs);
        if !decoded_frame_is_allowed(request, frame_pts_secs) {
            return Ok(DecodeOutcome::NoFrame);
        }

        // HW (D3D11) frame は SW download してから scaler に渡す。SW frame はそのまま。
        let mut sw_holder: Option<Video> = None;
        let frame_for_scaler =
            crate::video::swscale_helpers::prepare_frame_for_swscale(&frame, &mut sw_holder)
                .map_err(|e| e.to_string())?;

        let cur_src_fmt = frame_for_scaler.format();
        if self.scaler.is_none() || self.scaler_src_fmt != Some(cur_src_fmt) {
            crate::logger::log(format!(
                "video-thumb: -> ScaleContext::get src_fmt={cur_src_fmt:?} src_size={}x{} dst_size={}x{}",
                self.src_w, self.src_h, self.scaled_w, self.scaled_h
            ));
            let scaler = ScaleContext::get(
                cur_src_fmt,
                self.src_w,
                self.src_h,
                Pixel::RGBA,
                self.scaled_w,
                self.scaled_h,
                ScaleFlags::BILINEAR,
            )
            .map_err(|e| format!("sws_scale init failed: {e}"))?;
            self.scaler = Some(scaler);
            self.scaler_src_fmt = Some(cur_src_fmt);
            crate::logger::log("video-thumb: <- ScaleContext::get ok");
        }

        let scaler_ref = self.scaler.as_mut().expect("scaler initialized above");
        let mut rgba = Video::empty();
        scaler_ref
            .run(frame_for_scaler, &mut rgba)
            .map_err(|e| format!("sws_scale failed: {e}"))?;

        let stride = rgba.stride(0);
        let needed = (self.scaled_w * 4) as usize;
        let plane = rgba.data(0);
        let buf: Vec<u8> = if stride == needed {
            plane[..needed * self.scaled_h as usize].to_vec()
        } else {
            let mut out = Vec::with_capacity(needed * self.scaled_h as usize);
            for row in 0..self.scaled_h as usize {
                let start = row * stride;
                out.extend_from_slice(&plane[start..start + needed]);
            }
            out
        };

        let (oriented_w, oriented_h, buf) = crate::video::display_metadata::orient_rgba(
            self.scaled_w,
            self.scaled_h,
            &buf,
            self.orientation,
        )?;
        debug_assert_eq!((oriented_w, oriented_h), (self.dst_w, self.dst_h));

        Ok(DecodeOutcome::Ready(Thumbnail {
            target_secs: frame_pts_secs,
            width: oriented_w,
            height: oriented_h,
            rgba: Arc::new(buf),
        }))
    }
}

fn run_worker(
    path: PathBuf,
    hw_decode: bool,
    wake_rx: crossbeam_channel::Receiver<()>,
    requests: Arc<Mutex<ThumbnailRequestState>>,
    state: Arc<Mutex<ThumbnailState>>,
    cancel: Arc<AtomicBool>,
    ui_wake: Arc<crate::video::VideoUiWake>,
) {
    let mut decoder: Option<SeekThumbnailDecoder> = None;
    let mut hw_decode_failed = false;

    while !cancel.load(Ordering::Acquire) {
        let request = requests.lock().unwrap().take_pending();
        let Some(request) = request else {
            // 起床通知を 100ms タイムアウトで待つ。タイムアウトでも cancel を再確認する。
            match wake_rx.recv_timeout(std::time::Duration::from_millis(100)) {
                Ok(()) | Err(crossbeam_channel::RecvTimeoutError::Timeout) => continue,
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
            }
        };
        let target_secs = request.target_secs;

        // キャッシュヒットなら何もしない
        if state.lock().unwrap().lookup(request).is_some() {
            requests.lock().unwrap().finish(request);
            ui_wake.wake();
            continue;
        }

        if decoder.is_none() {
            let use_hw = hw_decode && !hw_decode_failed;
            decoder = match SeekThumbnailDecoder::open(&path, use_hw) {
                Ok(decoder) => Some(decoder),
                Err(e) => {
                    crate::logger::log(format!("video-thumb: decoder open failed: {e}"));
                    ui_wake.wake();
                    return;
                }
            };
        }

        let decode_t0 = std::time::Instant::now();
        let mut decode_path = decoder
            .as_ref()
            .map(|decoder| decoder.decode_path())
            .unwrap_or("unknown")
            .to_string();
        let decode_result = decoder
            .as_mut()
            .expect("decoder opened above")
            .decode_thumbnail(request, &requests, &cancel);
        let outcome = match decode_result {
            Ok(outcome) => outcome,
            Err(e)
                if decoder
                    .as_ref()
                    .is_some_and(|decoder| decoder.hw_decode_active()) =>
            {
                crate::logger::log(format!(
                    "video-thumb: HW decode failed; retrying with SW: {e}"
                ));
                hw_decode_failed = true;
                decoder = None;
                let mut sw_decoder = match SeekThumbnailDecoder::open(&path, false) {
                    Ok(decoder) => decoder,
                    Err(open_err) => {
                        crate::logger::log(format!(
                            "video-thumb: SW fallback open failed: {open_err}"
                        ));
                        state.lock().unwrap().mark_attempted(request);
                        requests.lock().unwrap().finish(request);
                        ui_wake.wake();
                        continue;
                    }
                };
                decode_path = sw_decoder.decode_path().to_string();
                match sw_decoder.decode_thumbnail(request, &requests, &cancel) {
                    Ok(outcome) => {
                        decoder = Some(sw_decoder);
                        outcome
                    }
                    Err(sw_err) => {
                        crate::logger::log(format!("video-thumb: SW fallback failed: {sw_err}"));
                        decoder = Some(sw_decoder);
                        state.lock().unwrap().mark_attempted(request);
                        requests.lock().unwrap().finish(request);
                        ui_wake.wake();
                        continue;
                    }
                }
            }
            Err(e) => {
                crate::logger::log(format!("video-thumb: decode failed: {e}"));
                state.lock().unwrap().mark_attempted(request);
                requests.lock().unwrap().finish(request);
                ui_wake.wake();
                continue;
            }
        };

        let thumb = match outcome {
            DecodeOutcome::Ready(thumb) => thumb,
            DecodeOutcome::NoFrame => {
                state.lock().unwrap().mark_attempted(request);
                requests.lock().unwrap().finish(request);
                ui_wake.wake();
                continue;
            }
            DecodeOutcome::Superseded => {
                requests.lock().unwrap().finish(request);
                continue;
            }
        };
        if crate::perf::is_enabled() {
            let path_key = path.display().to_string();
            crate::perf::event(
                "video_thumb",
                "ready",
                Some(&path_key),
                0,
                &[
                    ("target_secs", serde_json::Value::from(target_secs)),
                    (
                        "tolerance_secs",
                        serde_json::Value::from(request.tolerance_secs),
                    ),
                    ("actual_secs", serde_json::Value::from(thumb.target_secs)),
                    (
                        "decode_ms",
                        serde_json::Value::from(decode_t0.elapsed().as_secs_f64() * 1000.0),
                    ),
                    ("decode_path", serde_json::Value::from(decode_path)),
                ],
            );
        }
        state.lock().unwrap().insert_for_request(request, thumb);
        requests.lock().unwrap().finish(request);
        ui_wake.wake();
    }
    crate::logger::log("video-thumb: terminated");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mpeg_keyframe_seek_thumbnail_matches_frame_oracle_and_drains_eof() {
        use crate::video::keyframe_seek_test_support::{Fixture, WORKER_FIXTURES, assert_frame_id};
        let cancel = AtomicBool::new(false);
        let requests = Mutex::new(ThumbnailRequestState::default());
        for name in WORKER_FIXTURES {
            let fixture = Fixture::load(name);
            let mut decoder = SeekThumbnailDecoder::open(&fixture.path, false).unwrap();
            for target in fixture.targets() {
                // Zero landing tolerance retains the existing first-at/after
                // rule. Lookup tolerance also permits the final frame at EOF.
                let request = request(target, 0.0);
                let expected = fixture.first_at_or_after(target);
                let DecodeOutcome::Ready(image) = decoder
                    .decode_thumbnail(request, &requests, &cancel)
                    .unwrap()
                else {
                    panic!("{name}: missing thumbnail for {target}");
                };
                assert_frame_id(
                    &image.rgba,
                    image.width,
                    image.height,
                    expected.frame_id,
                    &format!("{name} thumbnail target={target}"),
                );
                assert!((image.target_secs - expected.media_secs).abs() < 1.0e-6);
            }
        }
    }

    #[test]
    fn mpeg_keyframe_seek_thumbnail_superseded_request_is_not_adopted() {
        use crate::video::screenshot::timeline_test_support::fixture;
        let mut decoder = SeekThumbnailDecoder::open(&fixture("small-origin.ts"), false).unwrap();
        let cancel = AtomicBool::new(false);
        let old = request(4.5, 0.08);
        let requests = Mutex::new(ThumbnailRequestState::default());
        requests.lock().unwrap().enqueue_latest(request(8.5, 0.08));
        assert!(matches!(
            decoder.decode_thumbnail(old, &requests, &cancel).unwrap(),
            DecodeOutcome::Superseded
        ));
        // The aborted request must not leave a packet prefix for the next seek.
        requests.lock().unwrap().take_pending();
        assert!(matches!(
            decoder
                .decode_thumbnail(request(8.5, 0.08), &requests, &cancel)
                .unwrap(),
            DecodeOutcome::Ready(_)
        ));
    }

    #[test]
    fn timeline_origin_seek_thumbnail_returns_requested_colour() {
        use crate::video::screenshot::timeline_test_support::{
            VIDEO_FIXTURES, assert_colour, fixture,
        };
        let cancel = AtomicBool::new(false);
        let requests = Mutex::new(ThumbnailRequestState::default());
        for &(name, content_start) in VIDEO_FIXTURES {
            let mut decoder = SeekThumbnailDecoder::open(&fixture(name), false).unwrap();
            for second in [0, 4, 11] {
                let target = content_start + second as f64 + 0.5;
                let DecodeOutcome::Ready(image) = decoder
                    .decode_thumbnail(request(target, 0.08), &requests, &cancel)
                    .unwrap()
                else {
                    panic!("{name}: missing thumbnail for {target}");
                };
                assert!(
                    (image.target_secs - target).abs() < 0.08,
                    "{name}: {} != {target}",
                    image.target_secs
                );
                assert_colour(&image.rgba, image.width, image.height, second);
            }
        }
    }

    fn thumbnail(actual_secs: f64) -> Thumbnail {
        Thumbnail {
            target_secs: actual_secs,
            width: 1,
            height: 1,
            rgba: Arc::new(vec![0, 0, 0, 255]),
        }
    }

    fn request(target_secs: f64, tolerance_secs: f64) -> ThumbnailRequest {
        ThumbnailRequest::new(
            target_secs,
            tolerance_secs,
            cache_lookup_tolerance(tolerance_secs, 25.0),
        )
        .unwrap()
    }

    #[test]
    fn consecutive_drag_requests_keep_only_the_latest_pending_target() {
        let mut requests = ThumbnailRequestState::default();
        requests.enqueue_latest(request(1.0, 1.0));
        requests.enqueue_latest(request(8.0, 2.0));
        requests.enqueue_latest(request(21.5, 4.0));

        assert_eq!(requests.take_pending(), Some(request(21.5, 4.0)));
    }

    #[test]
    fn per_request_tolerance_keeps_consumers_separate() {
        let mut state = ThumbnailState::new();
        state.cache.insert(pts_key(84.0), thumbnail(84.0));

        assert!(state.lookup(request(100.0, 1.0)).is_none());
        assert!(state.lookup(request(100.0, 0.0)).is_none());
        assert_eq!(
            state.lookup(request(100.0, 16.0)).unwrap().target_secs,
            84.0
        );
        assert!(state.lookup(request(100.0, 1.0)).is_none());
        assert!(state.lookup(request(100.0, 0.0)).is_none());
    }

    #[test]
    fn range_search_prefers_nearest_frame_at_or_before_target_and_rejects_outside() {
        let mut state = ThumbnailState::new();
        state.cache.insert(pts_key(8.9), thumbnail(8.9));
        state.cache.insert(pts_key(9.4), thumbnail(9.4));
        state.cache.insert(pts_key(10.1), thumbnail(10.1));

        assert_eq!(state.lookup(request(10.0, 1.0)).unwrap().target_secs, 9.4);
        assert!(state.lookup(request(12.0, 1.0)).is_none());
    }

    #[test]
    fn resolved_request_keeps_its_first_picture() {
        let mut state = ThumbnailState::new();
        state.cache.insert(pts_key(96.0), thumbnail(96.0));
        let coarse = request(100.0, 5.0);
        assert_eq!(state.lookup(coarse).unwrap().target_secs, 96.0);

        state.cache.insert(pts_key(99.0), thumbnail(99.0));
        assert_eq!(state.lookup(coarse).unwrap().target_secs, 96.0);
    }

    #[test]
    fn keyframe_adoption_is_decided_from_target_landing_and_tolerance() {
        assert!(should_adopt_seek_keyframe(100.0, 93.0, 7.0));
        assert!(!should_adopt_seek_keyframe(100.0, 92.999, 7.0));
        assert!(!should_adopt_seek_keyframe(100.0, 100.001, 7.0));
        assert!(should_adopt_seek_keyframe(100.0, 100.0, 0.0));
    }

    #[test]
    fn effective_tolerance_uses_physical_bar_pixels() {
        assert_eq!(
            effective_tolerance_from_physical_pixels(0.5, 600.0, 300.0, 2.0),
            1.0
        );
        assert_eq!(
            effective_tolerance_from_physical_pixels(2.0, 600.0, 300.0, 2.0),
            2.0
        );
    }

    #[test]
    fn zero_tolerance_cache_reuse_is_symmetric_and_fps_independent() {
        for delta in [-0.04, 0.04, -0.5, 0.8, -0.000002, 0.000002] {
            let mut state = ThumbnailState::new();
            state.insert_for_request(request(10.0 + delta, 0.0), thumbnail(10.0 + delta));
            if delta == -0.04 || delta == 0.04 {
                assert!(
                    state.get_nearest(10.0, 1.0 / 25.0 + 1.0e-12).is_some(),
                    "old frame-width cache path"
                );
            }
            assert!(state.lookup(request(10.0, 0.0)).is_none(), "{delta}");
        }
        for delta in [0.0, -0.0000005, 0.0000005] {
            let mut state = ThumbnailState::new();
            state.insert_for_request(request(10.0 + delta, 0.0), thumbnail(10.0 + delta));
            assert_eq!(
                state.lookup(request(10.0, 0.0)).unwrap().target_secs,
                10.0 + delta
            );
        }
        for fps in [0.0, 25.0, 1000.0] {
            assert_eq!(cache_lookup_tolerance(0.0, fps), EXACT_FRAME_EPSILON_SECS);
        }
    }

    #[test]
    fn exact_request_retains_decoded_vfr_and_eof_final_frame() {
        for (frames, expected) in [(vec![9.7, 10.8, 11.3], 10.8), (vec![9.0, 9.7], 9.7)] {
            let req = request(10.0, 0.0);
            let reached = frames
                .iter()
                .copied()
                .find(|pts| decode_reached_target(*pts, req.target_secs, req.tolerance_secs));
            let actual = choose_decoded_frame(reached, frames.last().copied()).unwrap();
            assert_eq!(actual, expected);
            assert!(decoded_frame_is_allowed(req, actual));
            let mut state = ThumbnailState::new();
            state.insert_for_request(req, thumbnail(actual));
            assert_eq!(state.lookup(req).unwrap().target_secs, actual);
            assert!(state.lookup(request(10.1, 0.0)).is_none());
        }
    }

    #[test]
    fn exact_decode_reach_absorbs_only_microsecond_rounding() {
        assert!(decode_reached_target(10.0 - 0.0000005, 10.0, 0.0));
        assert!(!decode_reached_target(10.0 - 0.000002, 10.0, 0.0));
        assert!(!decode_reached_target(10.0 - 0.0000005, 10.0, 0.5));
    }

    #[test]
    fn settled_no_frame_does_not_prevent_later_marker_or_pin_resolution() {
        let mut state = ThumbnailState::new();
        let hover = request(10.0, 0.5);
        let marker = request(11.0, 0.0);
        state.mark_attempted(hover);
        state.mark_attempted(request(10.0, 0.0));
        assert!(state.was_attempted(hover));
        assert!(!state.was_attempted(marker));
        state.insert_for_request(marker, thumbnail(11.0));
        assert_eq!(state.lookup(marker).unwrap().target_secs, 11.0);
        assert!(state.was_attempted(marker));
    }

    #[test]
    fn seeking_indicator_match_follows_request_tolerance() {
        assert!(!is_within_tolerance(10.0, 9.2, 0.5));
        assert!(is_within_tolerance(10.0, 9.2, 1.0));
    }

    /// §1.1079 prototype: hover-to-frame latency. One backend per process:
    /// `MIV_HOVER_PROBE_DIR=<videos>` `MIV_HOVER_PROBE_HW=0|1`, `--ignored --nocapture`.
    /// Direct decoder calls (`direct`) and through `ThumbnailWorker` (`worker`, includes
    /// thread hand-off and the eager open). Only successful frames enter percentiles.
    #[test]
    #[ignore]
    fn grid_hover_latency_probe() {
        let Ok(dir) = std::env::var("MIV_HOVER_PROBE_DIR") else {
            eprintln!("MIV_HOVER_PROBE_DIR not set");
            return;
        };
        let hw = std::env::var("MIV_HOVER_PROBE_HW").is_ok_and(|v| v == "1");
        let mut paths: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_file())
            .collect();
        paths.sort();
        const BUCKETS: usize = 16;
        let order: Vec<usize> = (0..BUCKETS).chain([12, 3, 9, 0, 15, 6]).collect();
        let pct = |v: &mut Vec<f64>, q: f64| -> f64 {
            if v.is_empty() {
                return f64::NAN;
            }
            v.sort_by(|a, b| a.partial_cmp(b).unwrap());
            v[((v.len() - 1) as f64 * q).round() as usize]
        };
        for path in paths {
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            // keyframe-only on a fresh Input (cold index), before anything else
            // touches this file in this process.
            {
                let cancel = AtomicBool::new(false);
                let requests = Mutex::new(ThumbnailRequestState::default());
                let t0 = std::time::Instant::now();
                let mut decoder = match SeekThumbnailDecoder::open(&path, hw) {
                    Ok(d) => d,
                    Err(e) => {
                        eprintln!("PROBE cold {name} hw={hw} open failed: {e}");
                        continue;
                    }
                };
                let open_ms = t0.elapsed().as_secs_f64() * 1000.0;
                let duration = decoder.input.duration() as f64 / 1_000_000.0;
                let mut ok_ms = Vec::new();
                let mut fails = 0;
                let mut first_ms = f64::NAN;
                for (n, b) in order.iter().enumerate() {
                    let target = (*b as f64 + 0.5) * duration / BUCKETS as f64;
                    let req = ThumbnailRequest::new(target, target, target + 1.0).unwrap();
                    let t = std::time::Instant::now();
                    let out = decoder.decode_thumbnail(req, &requests, &cancel);
                    let ms = t.elapsed().as_secs_f64() * 1000.0;
                    if matches!(out, Ok(DecodeOutcome::Ready(_))) {
                        if n == 0 {
                            first_ms = ms;
                        } else {
                            ok_ms.push(ms);
                        }
                    } else {
                        fails += 1;
                    }
                }
                eprintln!(
                    "PROBE cold-keyframe {name} hw={hw} open_ms={open_ms:.1} first_ms={first_ms:.1} rest_ok={} fail={fails} p50={:.1} p95={:.1} max={:.1}",
                    ok_ms.len(),
                    pct(&mut ok_ms.clone(), 0.5),
                    pct(&mut ok_ms.clone(), 0.95),
                    pct(&mut ok_ms, 1.0),
                );
            }
            // direct
            let cancel = AtomicBool::new(false);
            let requests = Mutex::new(ThumbnailRequestState::default());
            let t0 = std::time::Instant::now();
            let mut decoder = match SeekThumbnailDecoder::open(&path, hw) {
                Ok(d) => d,
                Err(e) => {
                    eprintln!("PROBE {name} hw={hw} open failed: {e}");
                    continue;
                }
            };
            let open_ms = t0.elapsed().as_secs_f64() * 1000.0;
            let duration = decoder.input.duration() as f64 / 1_000_000.0;
            let tol = duration / BUCKETS as f64 / 2.0;
            let mut ok_ms = Vec::new();
            let mut fails = 0;
            let mut first_ms = f64::NAN;
            for (n, b) in order.iter().enumerate() {
                let target = (*b as f64 + 0.5) * duration / BUCKETS as f64;
                let req = ThumbnailRequest::new(target, tol, tol).unwrap();
                let t = std::time::Instant::now();
                let out = decoder.decode_thumbnail(req, &requests, &cancel);
                let ms = t.elapsed().as_secs_f64() * 1000.0;
                if matches!(out, Ok(DecodeOutcome::Ready(_))) {
                    if n == 0 {
                        first_ms = ms;
                    }
                    ok_ms.push(ms);
                } else {
                    fails += 1;
                }
            }
            let n_ok = ok_ms.len();
            eprintln!(
                "PROBE direct {name} hw={hw} path={} dur={duration:.1}s open_ms={open_ms:.1} first_ms={first_ms:.1} ok={n_ok} fail={fails} p50={:.1} p95={:.1} max={:.1}",
                decoder.decode_path(),
                pct(&mut ok_ms.clone(), 0.5),
                pct(&mut ok_ms.clone(), 0.95),
                pct(&mut ok_ms, 1.0),
            );
            // keyframe-only: adopt whatever keyframe the backward seek lands on
            // (tolerance = target), i.e. seek + one decoded frame per bucket.
            let mut ok_ms = Vec::new();
            let mut fails = 0;
            let mut distinct = std::collections::BTreeSet::new();
            for b in order.iter() {
                let target = (*b as f64 + 0.5) * duration / BUCKETS as f64;
                let req = ThumbnailRequest::new(target, target, target + 1.0).unwrap();
                let t = std::time::Instant::now();
                let out = decoder.decode_thumbnail(req, &requests, &cancel);
                let ms = t.elapsed().as_secs_f64() * 1000.0;
                if let Ok(DecodeOutcome::Ready(img)) = out {
                    distinct.insert(pts_key(img.target_secs));
                    ok_ms.push(ms);
                } else {
                    fails += 1;
                }
            }
            eprintln!(
                "PROBE keyframe {name} hw={hw} ok={} fail={fails} distinct_frames={} p50={:.1} p95={:.1} max={:.1}",
                ok_ms.len(),
                distinct.len(),
                pct(&mut ok_ms.clone(), 0.5),
                pct(&mut ok_ms.clone(), 0.95),
                pct(&mut ok_ms, 1.0),
            );
            drop(decoder);
            // through the worker: spawn -> first request -> nearest() Some
            let wake = Arc::new(crate::video::VideoUiWake::default());
            let t0 = std::time::Instant::now();
            let worker = ThumbnailWorker::spawn(path.clone(), hw, wake);
            let mut ok_ms = Vec::new();
            let mut fails = 0;
            let mut first_ms = f64::NAN;
            for (n, b) in order.iter().enumerate() {
                let target = (*b as f64 + 0.5) * duration / BUCKETS as f64;
                let t = if n == 0 {
                    t0
                } else {
                    std::time::Instant::now()
                };
                worker.request(target, tol, tol);
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
                let mut got = false;
                while std::time::Instant::now() < deadline {
                    if worker.nearest(target, tol, tol).is_some() {
                        got = true;
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                let ms = t.elapsed().as_secs_f64() * 1000.0;
                if got {
                    if n == 0 {
                        first_ms = ms;
                    } else {
                        ok_ms.push(ms);
                    }
                } else {
                    fails += 1;
                }
            }
            eprintln!(
                "PROBE worker {name} hw={hw} first_incl_open_ms={first_ms:.1} next_ok={} fail={fails} p50={:.1} p95={:.1} max={:.1}",
                ok_ms.len(),
                pct(&mut ok_ms.clone(), 0.5),
                pct(&mut ok_ms.clone(), 0.95),
                pct(&mut ok_ms, 1.0),
            );
        }
    }

    /// §1.1079 prototype: does opening and dropping an auxiliary decoder per hover
    /// grow the per-process dedicated GPU counter (PDH) or DXGI local usage?
    /// One backend per process (`MIV_HOVER_PROBE_HW=0|1`). Mirrors hovering 20 cells.
    #[test]
    #[ignore]
    fn grid_hover_open_drop_pdh_probe() {
        let Ok(dir) = std::env::var("MIV_HOVER_PROBE_DIR") else {
            eprintln!("MIV_HOVER_PROBE_DIR not set");
            return;
        };
        let hw = std::env::var("MIV_HOVER_PROBE_HW").is_ok_and(|v| v == "1");
        let mut paths: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_file())
            .collect();
        paths.sort();
        let cancel = AtomicBool::new(false);
        let requests = Mutex::new(ThumbnailRequestState::default());
        let mib = |b: u64| b as f64 / (1024.0 * 1024.0);
        let pdh = || {
            crate::gpu_info::query_current_process_gpu_process_memory_bytes()
                .map(|s| mib(s.dedicated_usage_bytes))
                .unwrap_or(f64::NAN)
        };
        let dxgi = || {
            crate::gpu_info::query_dxgi_video_memory_snapshot()
                .map(|s| mib(s.local_current_usage_bytes))
                .unwrap_or(f64::NAN)
        };
        let (pdh0, dxgi0) = (pdh(), dxgi());
        let mut peak = pdh0;
        let mut ready = 0;
        let mut hw_rounds = 0;
        for round in 0..20 {
            let path = &paths[round % paths.len()];
            let Ok(mut decoder) = SeekThumbnailDecoder::open(path, hw) else {
                eprintln!("PDH_PROBE hw={hw} round={round} open failed");
                continue;
            };
            if decoder.hw_decode_active() {
                hw_rounds += 1;
            }
            let duration = decoder.input.duration() as f64 / 1_000_000.0;
            for b in [2usize, 8, 13] {
                let target = (b as f64 + 0.5) * duration / 16.0;
                let tol = duration / 32.0;
                let req = ThumbnailRequest::new(target, tol, tol).unwrap();
                if matches!(
                    decoder.decode_thumbnail(req, &requests, &cancel),
                    Ok(DecodeOutcome::Ready(_))
                ) {
                    ready += 1;
                }
            }
            peak = peak.max(pdh());
            drop(decoder);
            eprintln!(
                "PDH_PROBE hw={hw} round={round} after_drop pdh_mib={:.1} dxgi_local_mib={:.1}",
                pdh(),
                dxgi()
            );
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
        eprintln!(
            "PDH_PROBE hw={hw} hw_rounds={hw_rounds} ready={ready}/60 pdh_start={pdh0:.1} pdh_peak={peak:.1} pdh_end={:.1} dxgi_start={dxgi0:.1} dxgi_end={:.1}",
            pdh(),
            dxgi()
        );
    }

    /// §1.1079 v5 probe: sequential (playback-like) decode cost for an
    /// in-cell muted preview. Decodes the first `MIV_HOVER_PLAY_SECS` media
    /// seconds as fast as possible, scaling frames to 320x180 RGBA at most
    /// 30 per media second, and reports the real-time factor and CPU seconds
    /// per media second. `MIV_HOVER_PLAY_MODES` = comma list of sw1,sw2,sw4,hw.
    #[test]
    #[ignore]
    fn grid_hover_playback_probe() {
        use ffmpeg::format::Pixel;
        use ffmpeg::software::scaling::{Context as ScaleContext, Flags as ScaleFlags};
        use ffmpeg::util::frame::video::Video;
        use ffmpeg_the_third as ffmpeg;

        fn cpu_secs() -> f64 {
            use windows::Win32::Foundation::FILETIME;
            use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
            let (mut c, mut e, mut k, mut u) = (
                FILETIME::default(),
                FILETIME::default(),
                FILETIME::default(),
                FILETIME::default(),
            );
            unsafe {
                GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u).unwrap();
            }
            let t =
                |f: FILETIME| ((u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime));
            (t(k) + t(u)) as f64 / 10_000_000.0
        }

        let Ok(dir) = std::env::var("MIV_HOVER_PROBE_DIR") else {
            eprintln!("MIV_HOVER_PROBE_DIR not set");
            return;
        };
        let play_secs: f64 = std::env::var("MIV_HOVER_PLAY_SECS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(8.0);
        let modes = std::env::var("MIV_HOVER_PLAY_MODES").unwrap_or_else(|_| "sw1,sw2,sw4".into());
        let mut paths: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_file())
            .collect();
        paths.sort();
        ffmpeg::init().unwrap();
        for mode in modes.split(',') {
            for path in &paths {
                let name = path.file_name().unwrap().to_string_lossy().to_string();
                let cpu0 = cpu_secs();
                let t0 = std::time::Instant::now();
                let mut input = ffmpeg::format::input(path).unwrap();
                let stream = input.streams().best(ffmpeg::media::Type::Video).unwrap();
                let stream_idx = stream.index();
                let tb = stream.time_base();
                let tb = tb.numerator() as f64 / tb.denominator() as f64;
                let params =
                    crate::video::decoder::clone_codec_parameters(&stream.parameters()).unwrap();
                let codec_id = params.id();
                let mut aux = None;
                let mut sw = None;
                if mode == "hw" {
                    aux = Some(
                        crate::video::decoder::open_aux_video_decoder_with_fallback(
                            &params,
                            codec_id,
                            true,
                            "hover-play-probe",
                        )
                        .unwrap(),
                    );
                } else {
                    let n: usize = mode.trim_start_matches("sw").parse().unwrap();
                    let mut ctx = ffmpeg::codec::context::Context::from_parameters(params).unwrap();
                    ctx.set_threading(ffmpeg::codec::threading::Config {
                        kind: ffmpeg::codec::threading::Type::Frame,
                        count: n,
                        ..Default::default()
                    });
                    sw = Some(ctx.decoder().video().unwrap());
                }
                let path_label = match &aux {
                    Some(a) if a.hw_decode_active() => "hw_d3d11va",
                    Some(_) => "sw_fallback",
                    None => "sw",
                };
                let mut scaler: Option<(Pixel, ScaleContext)> = None;
                let mut first_ms = f64::NAN;
                let mut decoded = 0usize;
                let mut scaled = 0usize;
                let mut last_scaled_pts = f64::NEG_INFINITY;
                let mut last_pts = 0.0f64;
                let mut done = false;
                let mut eof_sent = false;
                let mut packets = input.packets();
                while !done {
                    let dec = match (&mut aux, &mut sw) {
                        (Some(a), _) => a.decoder_mut(),
                        (None, Some(d)) => d,
                        _ => unreachable!(),
                    };
                    match packets.next() {
                        Some(Ok((st, packet))) => {
                            if st.index() != stream_idx {
                                continue;
                            }
                            let _ = dec.send_packet(&packet);
                        }
                        _ => {
                            if eof_sent {
                                break;
                            }
                            let _ = dec.send_eof();
                            eof_sent = true;
                        }
                    }
                    let mut frame = Video::empty();
                    while dec.receive_frame(&mut frame).is_ok() {
                        decoded += 1;
                        let pts = crate::video::decoder::video_frame_timestamp(&frame)
                            .map(|p| p as f64 * tb)
                            .unwrap_or(last_pts);
                        last_pts = pts;
                        if pts - last_scaled_pts >= 1.0 / 30.0 - 1e-6 {
                            last_scaled_pts = pts;
                            let mut holder = None;
                            let f = crate::video::swscale_helpers::prepare_frame_for_swscale(
                                &frame,
                                &mut holder,
                            )
                            .unwrap();
                            let fmt = f.format();
                            if scaler.as_ref().map(|s| s.0) != Some(fmt) {
                                scaler = Some((
                                    fmt,
                                    ScaleContext::get(
                                        fmt,
                                        f.width(),
                                        f.height(),
                                        Pixel::RGBA,
                                        THUMB_W,
                                        THUMB_H,
                                        ScaleFlags::BILINEAR,
                                    )
                                    .unwrap(),
                                ));
                            }
                            let mut rgba = Video::empty();
                            scaler.as_mut().unwrap().1.run(f, &mut rgba).unwrap();
                            scaled += 1;
                            if scaled == 1 {
                                first_ms = t0.elapsed().as_secs_f64() * 1000.0;
                            }
                        }
                        if pts >= play_secs {
                            done = true;
                            break;
                        }
                    }
                }
                drop(packets);
                let wall = t0.elapsed().as_secs_f64();
                let cpu = cpu_secs() - cpu0;
                let media = last_pts.max(1e-3);
                eprintln!(
                    "PLAYPROBE mode={mode} {name} path={path_label} first_ms={first_ms:.1} media_s={media:.2} decoded={decoded} scaled={scaled} wall_s={wall:.3} realtime_x={:.2} cpu_s={cpu:.3} cpu_per_media_s={:.3}",
                    media / wall,
                    cpu / media,
                );
            }
        }
    }
}
